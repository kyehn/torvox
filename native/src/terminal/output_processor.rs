//! PTY 输出预处理：字节透传到 VT 引擎，仅拦截上游明确不支持的
//! OSC 52 读取请求（`ESC ] 52 ; <selection> ; ?`，上游直接忽略，FR-036）。
//!
//! OSC 7/8/52 写入一律直达 Ghostty：工作目录、剪贴板写入、超链接状态
//! 以 Ghostty 为单一来源（上游回调与查询 API），本仓不再自建 OSC 解析器。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// 超长选择器告警的限频间隔（毫秒）。与渲染侧的洪泛告警同档。
const OVERSIZED_SELECTION_WARN_INTERVAL_MS: u64 = 5_000;
static OVERSIZED_SELECTION_WARN_THROTTLE: crate::slow_log::CountedLogThrottle =
    crate::slow_log::CountedLogThrottle::with_interval(OVERSIZED_SELECTION_WARN_INTERVAL_MS);

/// 限频版告警：同一条诊断每 5s 最多记一次，行内带上窗口内累计的次数。
///
/// 返回窗口内累计的条数：限频吞掉的是条数不是次数，计数须随那一行一并交出，
/// 返回值让用例能钉住「窗口内累计数不丢」。
fn warn_oversized_selection_throttled(
    oversized_selection_log: &crate::slow_log::CountedLogThrottle,
) -> Option<u32> {
    let oversized_selections = oversized_selection_log.record()?;
    log::warn!(
        "osc52: selection name exceeds {MAX_SCAN_BYTES} bytes, \
         read request passed through unanswered \
         (oversized_selections={oversized_selections} in window)"
    );
    Some(oversized_selections)
}

#[derive(Debug, Default)]
/// 一段 PTY 输出的处理结果。
pub struct OutputSnapshot {
    /// 过滤掉 OSC 52 读取请求选择器名后的净输出字节。
    pub filtered: Vec<u8>,
    /// 本块内命中的 OSC 52 读取请求的选择器名（按序）。
    /// 单槽 last-wins 会让被挤掉的请求永不作答、远端挂起直到超时，
    /// 故保留全部；消费侧（会话队列 → 注册表上限）负责有界。
    pub clipboard_reads: Vec<String>,
}

/// PTY 输出处理器：扫描 OSC 52 读取请求并旁路标记新输出。
pub struct OutputProcessor {
    scan: ReadScan,
    /// `new_output` 标志：[`Self::process`] 摄入
    /// 非空 PTY 块时置位，渲染线程经共享句柄读清（见 [`Self::new_output_flag`]）。
    /// 与 `dirty` 标志相互独立：新输出可把视口复位到底部，而 dirty（选区/高亮/字号
    /// 变化）只能触发重绘，绝不滚动复位。
    ///
    /// 用 `Arc` 共享给会话注册表：渲染线程每帧读它时不能去抢会话锁——PTY 洪流
    /// 下会话锁可能被 VT 解析按住数十毫秒，正是滚动掉帧的来源。
    new_output: Arc<AtomicBool>,
}

impl Default for OutputProcessor {
    fn default() -> Self {
        Self::new()
    }
}

impl OutputProcessor {
    /// 创建处理器：扫描状态归位，新输出标志为假。
    #[must_use]
    pub fn new() -> Self {
        Self {
            scan: ReadScan::default(),
            new_output: Arc::new(AtomicBool::new(false)),
        }
    }

    /// 会话注册表持有的共享标志：渲染线程每帧读它，不需要会话锁。
    #[must_use]
    pub fn new_output_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.new_output)
    }

    /// 取走并清除「新输出」标志。
    #[must_use]
    pub fn take_new_output(&self) -> bool {
        self.new_output.swap(false, Ordering::AcqRel)
    }

    /// 丢弃暂存中的扫描状态，回到「下一个字节按地面态处理」。
    ///
    /// RIS 全重置后必须调用：扫描器是 VT 之外的**第二份**解析状态，终端被重置而
    /// 扫描器停在 `Selection` 上时，重置后的前 `MAX_SCAN_BYTES` 个字节会被当作仍在
    /// 读取请求的选择器名吞掉——用户按“重置终端”后头半行输入凭空消失，缓冲区随后
    /// 溢出并报一条与本次重置毫无关系的「选择器名过长」。
    pub fn reset(&mut self) {
        self.scan = ReadScan::default();
    }

    /// 处理一块 PTY 输出：返回过滤后的字节与其中的剪贴板读取请求。
    pub fn process(&mut self, data: &[u8]) -> OutputSnapshot {
        // PTY 摄入即置 `new_output`（旁路标志而非入队事件）。空块不算输出。
        if !data.is_empty() {
            self.new_output.store(true, Ordering::Release);
        }
        let mut snapshot = OutputSnapshot::default();
        snapshot.filtered.reserve(data.len());
        for &byte in data {
            self.scan.step(byte, &mut snapshot);
        }
        snapshot
    }
}

/// OSC 52 读取请求扫描器：只在地面态识别 `ESC ] 5 2 ; <selection> ; ?`（BEL 或 ST
/// 结束），命中时吞掉整段序列并报告选择器；其余字节原样透传。
///
/// 它同时跟踪最小 VT 字符串状态：DCS/APC/SOS/PM 载荷与普通 OSC 里的伪
/// `ESC ] 52 ; … ; ?` 不是真正的读取请求，绝不能拦截（那会从程序的数据流里偷走字节）。
/// 跨 `process()` 调用保持状态，以覆盖分块到达的序列。
#[derive(Debug, Default)]
struct ReadScan {
    state: ReadState,
    /// 候选序列已暂存、尚未定性的字节：命中则丢弃，否则原样吐出。
    buf: Vec<u8>,
}

#[derive(Debug, Default, PartialEq, Eq)]
enum ReadState {
    #[default]
    Ground,
    /// ESC 之后，序列类型未定。
    Escape,
    /// ESC + 中间字节（0x20..=0x2F）。
    EscapeIntermediate,
    /// CSI：直到 0x40..=0x7E 的终止字节。
    Csi,
    /// OSC 且命令号是 52 的候选：等待 `5`。
    OscStart,
    Osc52ExpectTwo,
    Osc52ExpectSemicolon,
    OscSelection,
    OscQuestion,
    OscQuestionEnd,
    OscQuestionSt,
    /// 普通 OSC 字符串：BEL 或 ST 结束。
    OscString,
    /// OSC 字符串内的 ESC：下一字节为 `\` 时结束。
    OscStringEscape,
    /// DCS/APC/SOS/PM 字符串：只有 ST 结束。
    ControlString,
    /// 控制字符串内的 ESC。
    ControlStringEscape,
}

/// 扫描暂存上限：合法读取请求远小于此值，超限直接透传（防病态输入积压）。
const MAX_SCAN_BYTES: usize = 64;

/// 选择器名字节：xterm 的 OSC 52 选择器是单词字符（`c` / `p` / `s`），协议未定义其他取值。
fn is_selection_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'?'
}

impl ReadScan {
    fn step(&mut self, byte: u8, snapshot: &mut OutputSnapshot) {
        // CAN/SUB 中止任何转义序列或字符串：已暂存的候选字节原样吐出。
        if matches!(byte, 0x18 | 0x1A) && self.state != ReadState::Ground {
            self.drain(&mut snapshot.filtered);
            snapshot.filtered.push(byte);
            return;
        }
        match self.state {
            ReadState::Ground => self.step_ground(byte, snapshot),
            ReadState::Escape => self.step_escape(byte, snapshot),
            ReadState::EscapeIntermediate => self.step_escape_intermediate(byte, snapshot),
            ReadState::Csi => self.step_csi(byte, snapshot),
            ReadState::OscStart => self.step_osc_start(byte, snapshot),
            ReadState::Osc52ExpectTwo => self.step_osc52_expect_two(byte, snapshot),
            ReadState::Osc52ExpectSemicolon => self.step_osc52_expect_semicolon(byte, snapshot),
            ReadState::OscSelection => self.step_osc_selection(byte, snapshot),
            ReadState::OscQuestion => self.step_osc_question(byte, snapshot),
            ReadState::OscQuestionEnd => self.step_osc_question_end(byte, snapshot),
            ReadState::OscQuestionSt => self.step_osc_question_st(byte, snapshot),
            ReadState::OscString => self.step_osc_string(byte, snapshot),
            ReadState::OscStringEscape => self.step_osc_string_escape(byte, snapshot),
            ReadState::ControlString => self.step_control_string(byte, snapshot),
            ReadState::ControlStringEscape => self.step_control_string_escape(byte, snapshot),
        }
    }

    fn step_ground(&mut self, byte: u8, snapshot: &mut OutputSnapshot) {
        if byte == 0x1B {
            self.buf.push(byte);
            self.state = ReadState::Escape;
        } else {
            snapshot.filtered.push(byte);
        }
    }

    fn step_escape(&mut self, byte: u8, snapshot: &mut OutputSnapshot) {
        match byte {
            b']' => {
                self.buf.push(byte);
                self.state = ReadState::OscStart;
            }
            0x1B => {
                // `ESC ESC` 是 VT 解析器的「重启转义序列」：第二个 ESC 既不终结前导、
                // 也不自成终结符，整段重新从 `Escape` 态开始。保留（而非吐出）前导字节
                // 是必要条件：一旦提前把前导送给 VT，命中后吞掉的后半段会在 VT 侧留下
                // 悬挂的 `ESC`，把紧随其后的普通字节当成转义终结符吃掉。
                if self.buf.len() < MAX_SCAN_BYTES {
                    self.buf.push(byte);
                } else {
                    self.drain(&mut snapshot.filtered);
                    self.buf.push(byte);
                    self.state = ReadState::Escape;
                }
            }
            b'[' => {
                self.drain(&mut snapshot.filtered);
                snapshot.filtered.push(byte);
                self.state = ReadState::Csi;
            }
            b'P' | b'X' | b'^' | b'_' => {
                self.drain(&mut snapshot.filtered);
                snapshot.filtered.push(byte);
                self.state = ReadState::ControlString;
            }
            0x20..=0x2F => {
                self.drain(&mut snapshot.filtered);
                snapshot.filtered.push(byte);
                self.state = ReadState::EscapeIntermediate;
            }
            _ => {
                self.drain(&mut snapshot.filtered);
                snapshot.filtered.push(byte);
            }
        }
    }

    fn step_escape_intermediate(&mut self, byte: u8, snapshot: &mut OutputSnapshot) {
        // 新 ESC 重启序列：必须留在扫描器里，不能先漏给 VT（见 Escape 分支）。
        match byte {
            0x1B => {
                self.buf.push(byte);
                self.state = ReadState::Escape;
            }
            0x30..=0x7E => {
                snapshot.filtered.push(byte);
                self.state = ReadState::Ground;
            }
            _ => snapshot.filtered.push(byte),
        }
    }

    fn step_csi(&mut self, byte: u8, snapshot: &mut OutputSnapshot) {
        match byte {
            0x1B => {
                self.buf.push(byte);
                self.state = ReadState::Escape;
            }
            0x40..=0x7E => {
                snapshot.filtered.push(byte);
                self.state = ReadState::Ground;
            }
            _ => snapshot.filtered.push(byte),
        }
    }

    fn step_osc_start(&mut self, byte: u8, snapshot: &mut OutputSnapshot) {
        self.buf.push(byte);
        if byte == b'5' {
            self.state = ReadState::Osc52ExpectTwo;
        } else {
            self.leave_candidate(byte, &mut snapshot.filtered);
        }
    }

    fn step_osc52_expect_two(&mut self, byte: u8, snapshot: &mut OutputSnapshot) {
        self.buf.push(byte);
        if byte == b'2' {
            self.state = ReadState::Osc52ExpectSemicolon;
        } else {
            self.leave_candidate(byte, &mut snapshot.filtered);
        }
    }

    fn step_osc52_expect_semicolon(&mut self, byte: u8, snapshot: &mut OutputSnapshot) {
        self.buf.push(byte);
        if byte == b';' {
            self.state = ReadState::OscSelection;
        } else {
            self.leave_candidate(byte, &mut snapshot.filtered);
        }
    }

    fn step_osc_selection(&mut self, byte: u8, snapshot: &mut OutputSnapshot) {
        if byte == b';' {
            self.buf.push(byte);
            self.state = ReadState::OscQuestion;
        } else if byte == 0x1B {
            // ESC 中止候选：整段透传并留在 OSC 字符串里，绝不把后续伪序列
            // 当成新的读取请求。
            self.buf.push(byte);
            self.drain(&mut snapshot.filtered);
            self.state = ReadState::OscStringEscape;
        } else if byte == 0x07 || !is_selection_byte(byte) {
            // 选择器名只收字母数字与 `?`（上游 `ClipboardLocation` 也只产出
            // `c`/`p`/`s`）。非读取请求一律原样透传，OSC 继续。
            self.buf.push(byte);
            self.leave_candidate(byte, &mut snapshot.filtered);
        } else if self.buf.len() >= MAX_SCAN_BYTES {
            // 选择器名超上限：序列原样透传给上游，本仓不再应答。
            // 必须出声（限频）：病态远端每几十字节就能触发一次。
            warn_oversized_selection_throttled(&OVERSIZED_SELECTION_WARN_THROTTLE);
            self.buf.push(byte);
            self.leave_candidate(byte, &mut snapshot.filtered);
        } else {
            self.buf.push(byte);
        }
    }

    fn step_osc_question(&mut self, byte: u8, snapshot: &mut OutputSnapshot) {
        self.buf.push(byte);
        if byte == b'?' {
            self.state = ReadState::OscQuestionEnd;
        } else if byte == 0x1B {
            self.drain(&mut snapshot.filtered);
            self.state = ReadState::OscStringEscape;
        } else {
            self.leave_candidate(byte, &mut snapshot.filtered);
        }
    }

    fn step_osc_question_end(&mut self, byte: u8, snapshot: &mut OutputSnapshot) {
        if byte == 0x07 {
            self.emit(snapshot);
        } else if byte == 0x1B {
            self.buf.push(byte);
            self.state = ReadState::OscQuestionSt;
        } else {
            // `?` 后还有负载（如 `??`）：不是读取请求，原样透传。
            self.buf.push(byte);
            self.leave_candidate(byte, &mut snapshot.filtered);
        }
    }

    fn step_osc_question_st(&mut self, byte: u8, snapshot: &mut OutputSnapshot) {
        if byte == b'\\' {
            self.emit(snapshot);
        } else {
            self.buf.push(byte);
            self.leave_candidate(byte, &mut snapshot.filtered);
        }
    }

    fn step_osc_string(&mut self, byte: u8, snapshot: &mut OutputSnapshot) {
        snapshot.filtered.push(byte);
        match byte {
            0x07 => self.state = ReadState::Ground,
            0x1B => self.state = ReadState::OscStringEscape,
            _ => {}
        }
    }

    fn step_osc_string_escape(&mut self, byte: u8, snapshot: &mut OutputSnapshot) {
        snapshot.filtered.push(byte);
        match byte {
            b'\\' => self.state = ReadState::Ground,
            0x1B => {}
            _ => self.state = ReadState::OscString,
        }
    }

    fn step_control_string(&mut self, byte: u8, snapshot: &mut OutputSnapshot) {
        snapshot.filtered.push(byte);
        if byte == 0x1B {
            self.state = ReadState::ControlStringEscape;
        }
    }

    fn step_control_string_escape(&mut self, byte: u8, snapshot: &mut OutputSnapshot) {
        snapshot.filtered.push(byte);
        match byte {
            b'\\' => self.state = ReadState::Ground,
            0x1B => {}
            _ => self.state = ReadState::ControlString,
        }
    }

    /// 候选不成立：把暂存前缀连同本字节原样吐出，并按本字节决定后续字符串状态。
    fn leave_candidate(&mut self, byte: u8, out: &mut Vec<u8>) {
        self.drain(out);
        self.state = match byte {
            0x07 => ReadState::Ground,
            0x1B => ReadState::OscStringEscape,
            _ => ReadState::OscString,
        };
    }

    fn drain(&mut self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.buf);
        self.buf.clear();
        self.state = ReadState::Ground;
    }

    /// 命中读取请求：解析选择器并报告，吞掉整段序列。
    fn emit(&mut self, snapshot: &mut OutputSnapshot) {
        // buf 形如 ESC ] 5 2 ; <sel> ; ? [ESC]：取两个 `;` 之间的选择器。
        let mut semis = self
            .buf
            .iter()
            .enumerate()
            .filter_map(
                |(byte_index, &byte)| {
                    if byte == b';' { Some(byte_index) } else { None }
                },
            );
        if let (Some(first), Some(second)) = (semis.next(), semis.next()) {
            let selection = String::from_utf8_lossy(&self.buf[first + 1..second]).into_owned();
            snapshot.clipboard_reads.push(selection);
        }
        self.buf.clear();
        self.state = ReadState::Ground;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// 超长选择器的告警必须按窗口输出，且把窗口内累计的条数一并交出。
    #[test]
    fn oversized_selection_warning_reports_the_window_count() {
        let oversized_selection_log = crate::slow_log::CountedLogThrottle::new();
        assert_eq!(
            warn_oversized_selection_throttled(&oversized_selection_log),
            Some(1),
            "首条必须可见，且带上窗口内累计的条数"
        );
        assert_eq!(
            warn_oversized_selection_throttled(&oversized_selection_log),
            None,
            "窗口内的后续告警不得逐条输出"
        );
        assert_eq!(
            oversized_selection_log.pending_count(),
            1,
            "窗口内被压住的那条告警不得丢失计数"
        );
    }

    #[test]
    fn pty_write_raises_new_output_flag() {
        let mut processor = OutputProcessor::new();
        // 摄入前空闲：标志须为清。
        assert!(!processor.take_new_output());
        // PTY 写入后标志为置。
        let _ = processor.process(b"echo hi\r\n");
        assert!(processor.take_new_output());
        // 单消费者读清：第二次读取为 false。
        assert!(!processor.take_new_output());
    }

    #[test]
    fn new_output_flag_is_shared_with_lock_free_reader() {
        let mut processor = OutputProcessor::new();
        let flag = processor.new_output_flag();
        assert!(!flag.load(Ordering::Acquire));
        let _ = processor.process(b"x");
        assert!(
            flag.swap(false, Ordering::AcqRel),
            "registry-held flag must observe PTY intake"
        );
        assert!(
            !processor.take_new_output(),
            "external swap must clear the processor's own flag"
        );
    }

    /// 一次置位只能被一个消费者取走：渲染线程与诊断线程并发读清时，
    /// 恰好一个拿到 `true`，另一个拿到 `false`，且标志不残留。
    #[test]
    fn new_output_flag_is_consumed_by_exactly_one_consumer() {
        let mut processor = OutputProcessor::new();
        let first = processor.new_output_flag();
        let second = processor.new_output_flag();
        let _ = processor.process(b"output");

        let first_consumer = std::thread::spawn(move || first.swap(false, Ordering::AcqRel));
        let second_consumer = std::thread::spawn(move || second.swap(false, Ordering::AcqRel));
        let taken_by_first = first_consumer.join().unwrap();
        let taken_by_second = second_consumer.join().unwrap();

        assert!(
            taken_by_first ^ taken_by_second,
            "一次置位必须恰好被一个消费者取走：first={taken_by_first} second={taken_by_second}"
        );
        assert!(!processor.take_new_output(), "消费后不得残留置位");
    }

    #[test]
    fn idle_keeps_new_output_flag_clear() {
        let mut processor = OutputProcessor::new();
        let _ = processor.process(b"first chunk");
        assert!(processor.take_new_output());
        // 此后无 PTY 写入：多次读取后标志仍为清。
        assert!(!processor.take_new_output());
        assert!(!processor.take_new_output());
    }

    #[test]
    fn empty_chunk_does_not_raise_new_output_flag() {
        let mut processor = OutputProcessor::new();
        let _ = processor.process(b"");
        assert!(!processor.take_new_output());
    }

    #[test]
    fn default_matches_new_idle_behavior() {
        let mut processor = OutputProcessor::default();
        assert!(!processor.take_new_output());
        let snapshot = processor.process(b"");
        assert_eq!(snapshot.filtered, b"");
        assert!(!processor.take_new_output());
    }

    #[test]
    fn osc52_read_request_stripped_and_reported() {
        let mut processor = OutputProcessor::new();
        let snapshot = processor.process(b"\x1b]52;c;?\x07");
        assert_eq!(snapshot.clipboard_reads.as_slice(), ["c"]);
        assert!(
            snapshot.filtered.is_empty(),
            "read request must not reach the VT parser"
        );
    }

    /// RIS 全重置后扫描器必须归位。
    ///
    /// 扫描器是 VT 之外的第二份解析状态：停在 `Selection` 上时，重置后的前
    /// `MAX_SCAN_BYTES` 个字节会被当成仍在读取请求的选择器名吞掉——用户按
    /// 「重置终端」后头一段输出凭空消失，随后缓冲区溢出并报一条与重置无关的
    /// 「选择器名过长」。
    #[test]
    fn reset_discards_a_half_scanned_read_request() {
        let mut processor = OutputProcessor::new();
        // 只喂序列的前半段：扫描器停在 `Selection` 上。
        assert!(
            processor.process(b"\x1b]52;cl").filtered.is_empty(),
            "前置：未闭合的读取请求尚未吐出任何字节"
        );
        processor.reset();
        let snapshot = processor.process(b"hello");
        assert_eq!(
            snapshot.filtered, b"hello",
            "重置后每个字节都必须按地面态透传"
        );
        assert_eq!(snapshot.clipboard_reads.as_slice(), [] as [String; 0]);
    }

    /// `ESC ESC` 是 VT 解析器的转义序列重启：第二个 ESC 不终结前导，故
    /// `ESC ESC ] 5 2 ; c ; ? BEL` 仍是一个合法的 OSC 52 读取请求，必须照样收割。
    ///
    /// 原实现把它 drain 回地面态，于是该请求既不收割也不应答 —— 远端一直等到超时，
    /// 本仓却没有任何痕迹可查。
    #[test]
    fn doubled_escape_prefix_still_yields_a_read_request() {
        let mut processor = OutputProcessor::new();
        let snapshot = processor.process(b"\x1b\x1b]52;c;?\x07");
        assert_eq!(snapshot.clipboard_reads.as_slice(), ["c"]);
        assert!(
            snapshot.filtered.is_empty(),
            "重复 ESC 也属前导，命中后必须连同它一起吞掉（提前漏给 VT 会留下悬挂 ESC）"
        );
    }

    /// 连发 ESC 不得让暂存无界增长：超限即吐出已暂存字节并重新开始。
    #[test]
    fn repeated_escapes_stay_bounded() {
        let mut processor = OutputProcessor::new();
        let input = vec![0x1b_u8; MAX_SCAN_BYTES * 4];
        let snapshot = processor.process(&input);
        assert_eq!(snapshot.clipboard_reads.as_slice(), [] as [String; 0]);
        assert!(
            input.starts_with(&snapshot.filtered),
            "只允许延迟吐出，不得改动字节"
        );
        assert!(
            input.len() - snapshot.filtered.len() <= MAX_SCAN_BYTES,
            "暂存必须被上限兜住，否则连发的 ESC 会让它无界增长"
        );
    }

    #[test]
    fn osc52_read_request_st_terminator() {
        let mut processor = OutputProcessor::new();
        let snapshot = processor.process(b"\x1b]52;p;?\x1b\\");
        assert_eq!(snapshot.clipboard_reads.as_slice(), ["p"]);
        assert_eq!(snapshot.filtered, b"");
    }

    /// DCS/APC/SOS 载荷里的伪 OSC 52 不是读取请求：扫描器必须跟踪字符串状态，
    /// 否则会从程序的数据流里偷走字节。
    #[test]
    fn pseudo_read_requests_inside_control_strings_are_passed_through() {
        for input in [
            b"\x1bP1;2;3\x1b]52;c;?\x07payload\x1b\\".as_slice(),
            b"\x1b_Gi=1\x1b]52;c;?\x07payload\x1b\\".as_slice(),
            b"\x1b_sos\x1b]52;c;?\x07\x1b\\".as_slice(),
        ] {
            let mut processor = OutputProcessor::new();
            let snapshot = processor.process(input);
            assert_eq!(
                snapshot.clipboard_reads.as_slice(),
                [] as [String; 0],
                "字符串载荷内的伪序列不得被收割: {input:?}"
            );
            assert_eq!(snapshot.filtered, input, "载荷字节必须原样透传: {input:?}");
        }
    }

    /// 普通 OSC（如标题）里的伪读取请求同样不得拦截：OSC 只在 BEL/ST 结束。
    #[test]
    fn pseudo_read_request_inside_another_osc_is_passed_through() {
        let mut processor = OutputProcessor::new();
        let input = b"\x1b]0;title \x1b]52;c;?\x07 after".as_slice();
        let snapshot = processor.process(input);
        assert_eq!(snapshot.clipboard_reads.as_slice(), [] as [String; 0]);
        assert_eq!(snapshot.filtered, input);
    }

    /// 字符串结束后，真正的地面态读取请求仍必须收割。
    #[test]
    fn real_read_request_after_a_control_string_is_still_collected() {
        let mut processor = OutputProcessor::new();
        let snapshot = processor.process(b"\x1bPpayload\x1b\\\x1b]52;c;?\x07");
        assert_eq!(snapshot.clipboard_reads.as_slice(), ["c"]);
        assert_eq!(snapshot.filtered, b"\x1bPpayload\x1b\\");
    }

    /// 同块内多个读请求必须全部保留（按序），单槽 last-wins 会让
    /// 被挤掉的请求永不作答、远端挂起直到超时。
    #[test]
    fn osc52_multiple_read_requests_in_one_block_all_kept() {
        let mut processor = OutputProcessor::new();
        let snapshot = processor.process(b"\x1b]52;c;?\x07text\x1b]52;p;?\x07");
        assert_eq!(snapshot.clipboard_reads.as_slice(), ["c", "p"]);
        assert_eq!(snapshot.filtered, b"text");
    }

    #[test]
    fn osc52_read_request_split_across_chunks() {
        let mut processor = OutputProcessor::new();
        let snapshot = processor.process(b"\x1b]52;c;");
        assert_eq!(snapshot.clipboard_reads.as_slice(), [] as [String; 0]);
        assert_eq!(snapshot.filtered, b"");
        let snapshot = processor.process(b"?\x07");
        assert_eq!(snapshot.clipboard_reads.as_slice(), ["c"]);
        assert_eq!(snapshot.filtered, b"");
    }

    /// 选择器名里的控制字节不得被当作选择器收下。
    ///
    /// 应答是逐字节拼成 `ESC ] 52 ; <sel> ; <base64> BEL` 写回 PTY 的，故收下回车
    /// 就等于把裸回车塞进远端的读应答——shell 行编辑器会把它当成一次回车。协议里
    /// 选择器是单词字符（上游 `ClipboardLocation` 也只产出 `c`/`p`/`s`），故非字母
    /// 数字非 `?` 的字节一律判「不是读取请求」，整段原样透传给上游。
    #[test]
    fn osc52_selection_rejects_control_bytes() {
        for injected in [b'\r', b'\n', 0x0c, 0xff] {
            let mut processor = OutputProcessor::new();
            let mut input = Vec::from(&b"\x1b]52;c"[..]);
            input.push(injected);
            input.extend_from_slice(b";?\x07");
            let snapshot = processor.process(&input);
            assert!(
                snapshot.clipboard_reads.is_empty(),
                "控制字节 {injected:#04x} 不得被当作选择器收下"
            );
            assert_eq!(snapshot.filtered, input, "非读取请求必须整段原样透传给上游");
        }
    }

    /// OSC 序列中遇到 ESC 中止后紧跟的读取请求不得被吞掉而留下未终止前缀：
    /// 前缀已透传给 VT 时再吞读取会让 VT 停在 OSC 里吞掉后续输出。
    /// 整段原样透传（拒绝应答）是保解析状态一致的降级。
    #[test]
    fn esc_aborted_osc_does_not_swallow_following_read() {
        for input in [
            b"\x1b]52;c\x1b]52;c;?\x07After".as_slice(),
            b"\x1b]52;c;?\x1b\x1b]52;c;?\x07After".as_slice(),
        ] {
            let mut processor = OutputProcessor::new();
            let snapshot = processor.process(input);
            assert_eq!(
                snapshot.clipboard_reads.as_slice(),
                [] as [String; 0],
                "ESC 中止后的读取不得被收割：{input:?}"
            );
            assert_eq!(
                snapshot.filtered, input,
                "中止序列与后续输出必须原样透传，不能留下悬挂前缀：{input:?}"
            );
        }
    }

    #[test]
    fn osc52_selection_still_accepts_word_characters() {
        let mut processor = OutputProcessor::new();
        let snapshot = processor.process(b"\x1b]52;c1;?\x07");
        assert_eq!(snapshot.clipboard_reads.as_slice(), ["c1"]);
        assert_eq!(snapshot.filtered, b"");
    }

    #[test]
    fn osc52_write_passes_through() {
        let mut processor = OutputProcessor::new();
        let input = b"\x1b]52;c;SGVsbG8=\x07";
        let snapshot = processor.process(input);
        assert_eq!(snapshot.clipboard_reads.as_slice(), [] as [String; 0]);
        assert_eq!(snapshot.filtered, input);
    }

    #[test]
    fn osc52_oversized_selection_passes_through_unanswered() {
        // 选择器名超上限：整段序列必须原样透传给上游（不吞字节），
        // 但本仓不产生读取请求——远端的粘贴得不到应答。
        let mut processor = OutputProcessor::new();
        let mut input = Vec::from(&b"\x1b]52;"[..]);
        input.extend(std::iter::repeat_n(b'x', MAX_SCAN_BYTES + 8));
        input.extend_from_slice(b";?\x07");
        let snapshot = processor.process(&input);
        assert_eq!(snapshot.clipboard_reads.as_slice(), [] as [String; 0]);
        assert_eq!(snapshot.filtered, input, "超限序列必须整段透传，不得丢字节");
    }

    #[test]
    fn osc7_and_osc8_pass_through() {
        // 工作目录与超链接直达 Ghostty（上游回调/查询处理），不再剥离。
        let mut processor = OutputProcessor::new();
        let input = b"\x1b]7;file:///home/user\x07ab\x1b]8;;https://example.com\x07cd";
        let snapshot = processor.process(input);
        assert_eq!(snapshot.clipboard_reads.as_slice(), [] as [String; 0]);
        assert_eq!(snapshot.filtered, input);
    }

    #[test]
    fn question_with_payload_is_not_a_read() {
        // `?` 后还有负载就不是读取请求，原样透传（上游忽略）。
        let mut processor = OutputProcessor::new();
        let input = b"\x1b]52;c;?abc\x07";
        let snapshot = processor.process(input);
        assert_eq!(snapshot.clipboard_reads.as_slice(), [] as [String; 0]);
        assert_eq!(snapshot.filtered, input);
    }

    #[test]
    fn short_form_without_selection_passes_through() {
        let mut processor = OutputProcessor::new();
        let input = b"\x1b]52;?\x07";
        let snapshot = processor.process(input);
        assert_eq!(snapshot.clipboard_reads.as_slice(), [] as [String; 0]);
        assert_eq!(snapshot.filtered, input);
    }

    #[test]
    fn mixed_text_and_read_request() {
        let mut processor = OutputProcessor::new();
        let snapshot = processor.process(b"before\x1b]52;c;?\x07after");
        assert_eq!(snapshot.filtered, b"beforeafter");
        assert_eq!(snapshot.clipboard_reads.as_slice(), ["c"]);
    }

    #[test]
    fn sgr_sequence_untouched() {
        // 非 OSC 转义（SGR/CSI）在 Esc 状态即吐出，不被吞字节。
        let mut processor = OutputProcessor::new();
        let input = b"\x1b[31mred\x1b[0m";
        let snapshot = processor.process(input);
        assert_eq!(snapshot.clipboard_reads.as_slice(), [] as [String; 0]);
        assert_eq!(snapshot.filtered, input);
    }

    proptest! {
        /// 无 ESC 的任意可打印文本必须原样透传且无读取事件（扫描器不误伤普通输出）。
        #[test]
        fn printable_text_passthrough_identity(text in "\\PC*") {
            let mut processor = OutputProcessor::new();
            let snapshot = processor.process(text.as_bytes());
            prop_assert_eq!(snapshot.filtered, text.as_bytes());
            prop_assert!(snapshot.clipboard_reads.is_empty());
        }

        /// 扫描器只延迟、不销毁：无读取请求时已吐出的字节必须是输入的前缀，
        /// 其余至多是一段仍待定性的尾部转义（悬挂的 ESC 本就该等后续字节）。
        #[test]
        fn passthrough_keeps_input_prefix_without_reads(bytes in any::<Vec<u8>>()) {
            let mut processor = OutputProcessor::new();
            let snapshot = processor.process(&bytes);
            if snapshot.clipboard_reads.is_empty() {
                prop_assert!(bytes.starts_with(&snapshot.filtered));
                // 待定性上限：`ESC ] 5 2 ;` + 选择器 + `; ?` + 终止符。
                prop_assert!(bytes.len() - snapshot.filtered.len() <= MAX_SCAN_BYTES + 3);
            }
        }

        /// 分块边界不得改变结果：PTY 输出按任意大小切块到达，
        /// 跨块序列的识别与吞字节行为必须与整块一致（扫描器跨 `process` 保持状态）。
        #[test]
        fn chunk_split_does_not_change_scan_result(
            bytes in any::<Vec<u8>>(),
            first_split in 0usize..48,
            second_split in 0usize..48,
        ) {
            let mut whole_processor = OutputProcessor::new();
            let whole = whole_processor.process(&bytes);

            let first = first_split.min(bytes.len());
            let second = second_split.clamp(first, bytes.len());
            let mut chunked_processor = OutputProcessor::new();
            let mut filtered = Vec::new();
            let mut clipboard_reads = Vec::new();
            for chunk in [&bytes[..first], &bytes[first..second], &bytes[second..]] {
                let snapshot = chunked_processor.process(chunk);
                filtered.extend_from_slice(&snapshot.filtered);
                clipboard_reads.extend(snapshot.clipboard_reads);
            }
            prop_assert_eq!(filtered, whole.filtered);
            prop_assert_eq!(clipboard_reads, whole.clipboard_reads);
        }
    }
}
