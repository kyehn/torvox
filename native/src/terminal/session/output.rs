//! 输出收割：PTY 输出处理、VT 副作用与剪贴板应答。
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::{Session, SessionError};

use crate::terminal::MAX_CLIPBOARD_PAYLOAD_BYTES;

/// 待上报 OSC 52 剪贴板写入的上限。渲染暂停期间（设置页/输入法弹出）`poll_clipboard`
/// 停调，而程序可继续发 OSC 52；超出即丢最旧，使内存不随「上游发得多快」增长。
pub(super) const MAX_CLIPBOARD_TEXT_QUEUE: usize = 8;
/// 待上报剪贴板写入的字节上限：每条可达 1MiB，只限条数仍可堆 8MiB。
pub(super) const MAX_CLIPBOARD_TEXT_BYTES: usize = 2 * 1024 * 1024;
/// 待回写 VT 应答的字节上限（与 VT 应答缓冲同口径）。
pub(super) const MAX_PENDING_PTY_WRITE_BYTES: usize = 4 * 1024 * 1024;

/// 待处理 OSC 52 读取请求的上限。渲染暂停时 `handle_clipboard_reads` 不排空
/// 该队列，而远端可连续发 `\e]52;c;?\a`；无上限时内存随请求数无限增长。
/// 超限丢最旧并限频告警：请求-响应语义下未消费的旧请求不会回头读。
pub(super) const MAX_PENDING_CLIPBOARD_READS: usize = 256;
static CLIPBOARD_READ_DROP_LOG: crate::slow_log::CountedLogThrottle =
    crate::slow_log::CountedLogThrottle::new();

/// 裁掉超量的队列元素，返回窗口内累计丢弃条数（限频时 `None`）。
///
/// 剪贴板读取请求与 VT 应答各有独立上限，裁剪语义却完全相同：超出上限丢最旧，
/// 丢弃条数交给限频闸门。写成泛型后两条路径的「丢最旧、计数不丢」只有一份实现。
fn drop_excess_queue<T>(
    queue: &mut VecDeque<T>,
    limit: usize,
    drop_log: &crate::slow_log::CountedLogThrottle,
) -> Option<u32> {
    let overflow = queue.len().saturating_sub(limit);
    if overflow == 0 {
        return None;
    }
    queue.drain(..overflow);
    drop_log.record_events(u32::try_from(overflow).unwrap_or(u32::MAX))
}

/// 裁掉超量的剪贴板读取请求，返回窗口内累计丢弃条数（限频时 `None`）。
pub(super) fn drop_excess_clipboard_reads(
    queue: &mut VecDeque<String>,
    drop_log: &crate::slow_log::CountedLogThrottle,
) -> Option<u32> {
    drop_excess_queue(queue, MAX_PENDING_CLIPBOARD_READS, drop_log)
}

/// 单帧最多回写多少条 VT 应答。
///
/// 上界而非下界：正常终端一帧内至多一两条（DSR 一次、DA 一次），而病态输出
/// （`printf '\033[6n'` 循环）一帧能产生上万条。写完即止，剩余的留在
/// [`Session::pty_write_back_queue`] 下帧续写。它与
/// `WRITE_BACK_TIMEOUT` 的墙钟闸各管一件事：条数封顶内存与单帧工作量，
/// 墙钟封顶**持会话锁**的时间——主端满时每条都会等满排空期限，只靠条数封顶
/// 仍能按住渲染与看门狗近一秒。
pub(super) const MAX_PTY_WRITES_PER_FRAME: usize = 16;

/// 待回写 VT 应答的队列上限。
///
/// 与 VT 引擎应答缓冲的源头封顶共用同一个常量（见
/// [`crate::terminal::pty::MAX_PENDING_VT_RESPONSES`]）。
pub(super) const MAX_PENDING_PTY_WRITES: usize = crate::terminal::pty::MAX_PENDING_VT_RESPONSES;

/// 丢弃超量的 VT 应答：队列超出上限时丢最旧，并把丢弃条数记入限频闸门。
///
/// 返回窗口内累计丢弃条数：闸门放行时为 `Some`，窗口内为 `None`——此时计数
/// 仍攒在闸门里，下次放行时一并交出，不因限频而丢失。
pub(super) fn drop_excess_pty_responses(
    queue: &mut VecDeque<Vec<u8>>,
    drop_log: &crate::slow_log::CountedLogThrottle,
) -> Option<u32> {
    let mut dropped = drop_excess_queue(queue, MAX_PENDING_PTY_WRITES, drop_log);
    // 字节预算：条数内的大应答（OSC 52 量级）同样丢最旧。
    let mut total: usize = queue.iter().map(Vec::len).sum();
    let mut byte_dropped = 0u32;
    while total > MAX_PENDING_PTY_WRITE_BYTES && queue.len() > 1 {
        let Some(oldest) = queue.pop_front() else {
            break;
        };
        total -= oldest.len();
        byte_dropped += 1;
    }
    if byte_dropped > 0
        && let Some(count) = drop_log.record_events(byte_dropped)
    {
        dropped = Some(dropped.unwrap_or(0) + count);
    }
    dropped
}

/// OSC 52 读取应答被截断的告警闸门（窗口内累计次数）。
///
/// 应答可被程序洪泛（远端反复发读请求），逐条记 warn 会把 logcat 刷成洪水；
/// 窗口汇总既限频又不丢计数。
static CLIPBOARD_ANSWER_TRUNCATION_LOG: crate::slow_log::CountedLogThrottle =
    crate::slow_log::CountedLogThrottle::new();

/// 记一次 OSC 52 读取应答的负载截断；闸门放行时输出窗口内累计的截断次数。
///
/// 返回 `None` 表示本次被限频压住：次数仍攒在闸门里，下次放行时一并交出——
/// 限频吞掉的是条数，不是次数。
///
/// 截断是「有损但可见」的降级：远端拿到的是被截短的剪贴板内容（比整份丢弃好——
/// 丢弃等于让子应用永远等不到回答），而用户侧能从日志看出剪贴板没被完整送达。
pub(super) fn warn_clipboard_answer_truncated(
    truncation_log: &crate::slow_log::CountedLogThrottle,
) -> Option<u32> {
    let count = truncation_log.record()?;
    log::warn!(
        "osc52: read answer payload truncated to {MAX_CLIPBOARD_PAYLOAD_BYTES} bytes; \
         truncated {count} answers in window"
    );
    Some(count)
}

impl Session {
    /// 活跃会话单帧转发输出的字节预算：帧预算与块大小解耦——固定块数
    /// 时小块饿死吞吐、大块冲垮帧时。至少转发一块，通道满仍背压。
    const MAX_OUTPUT_BYTES_PER_FRAME: usize = 256 * 1024;
    /// 活跃会话单帧转发输出的时间预算（持会话锁期间）。
    const MAX_OUTPUT_TIME_PER_FRAME: std::time::Duration = std::time::Duration::from_millis(2);

    /// 处理来自 PTY 读取线程的终端输出：读取 VT 输出、更新终端状态并排空回写应答。
    /// 处理过任何 VT 数据时返回 true。
    /// 后台会话预算：64KiB/1ms 字节+时间封顶（与活跃路径同口径），
    /// 不再按块数——块大小变化时吞吐随之漂移。
    pub(crate) fn poll_pty_output(&mut self) -> bool {
        self.poll_pty_output_budgeted(None, 64 * 1024, std::time::Duration::from_millis(1))
    }

    fn poll_pty_output_budgeted(
        &mut self,
        max_chunks: Option<u32>,
        max_bytes: usize,
        max_time: std::time::Duration,
    ) -> bool {
        let deadline = std::time::Instant::now() + max_time;
        // 先补投上一帧因 VT 命令通道满而留下的块。VT 命令通道是 FIFO，跳过去先送
        // 新块会让终端按错误顺序解析同一段 PTY 流（例如把 CSI 的后半截当前半截）。
        let mut processed = false;
        if let Some(pending) = self.pending_pty_output.take() {
            match self.terminal.resend_pty_write(pending) {
                Ok(()) => processed = true,
                Err(pending) => {
                    // 通道仍满：继续等，不再取新块。
                    self.pending_pty_output = Some(pending);
                    self.harvest_vt_side_effects();
                    return processed;
                }
            }
        }
        let mut count = 0u32;
        let mut forwarded_bytes = 0usize;
        while let Ok(data) = self.output_rx.try_recv() {
            forwarded_bytes += data.len();
            if !data.is_empty() {
                self.new_output.store(true, Ordering::Release);
            }
            // 直接把 `data` 的所有权移交给命令通道：`try_pty_write(&data)` 会在内部
            // 再 `to_vec()` 一次，等于每块多付一次 8KiB 拷贝与分配。`resend_pty_write`
            // 正是 `try_pty_write` 的实现，收 `Vec<u8>` 原值，通道满时原样交还。
            if let Err(pending) = self.terminal.resend_pty_write(data) {
                // 通道满不是「可以丢一块」的异常：VT 线程只是暂时忙于长命令。
                // 把块留到下一帧并停止取新数据，压力经有界 output 通道传回 PTY，
                // 子进程随之被内核阻塞。丢字节会让屏幕与真实输出永久分叉。
                self.pending_pty_output = Some(pending);
                self.harvest_vt_side_effects();
                return true;
            }
            processed = true;
            count += 1;
            // 限制每帧处理量，避免单次渲染调用长时间持有会话锁。剩余块在下一渲染帧处理，
            // 无正确性代价——VT 线程按 FIFO 处理命令。活跃路径按字节+时间
            // 预算，后台路径仍按块数，避免饿死活跃会话。
            if max_chunks.is_some_and(|limit| count >= limit)
                || forwarded_bytes >= max_bytes
                || std::time::Instant::now() >= deadline
            {
                log::trace!(
                    "poll_pty_output: hit frame budget after {count} chunks, {} remain",
                    self.output_rx.len(),
                );
                // 即使走到封顶路径也排空回写应答：输出洪水不得饿死 DECRPM/DSR/DA 应答，
                // 否则子应用会无限期等待。
                self.harvest_vt_side_effects();
                return true;
            }
        }
        if count > 0 {
            log::trace!("poll_pty_output: processed {count} chunks");
        }
        // 本帧没有新输出时同样收割：VT 线程可能仍在处理此前投递的命令，其回调事件
        // （OSC 52 写入）与回写应答此刻可能刚好就绪。不收割则这些副作用要等到下一批
        // 输出到来才上报——终端安静时（恰恰是用户复制完内容的那一刻）永远不发生。
        self.harvest_vt_side_effects();
        processed
    }

    /// 收割 VT 侧的副作用：回调事件（OSC 52 写入）与 PTY 回写应答（DECRPM/DSR/DA）。
    ///
    /// 两者都是非阻塞取（`try_recv` 与加锁后 `take`），故**不**以 VT 线程的 flush ack
    /// 为条件。原实现把收割挂在 `flush_with_timeout(Duration::ZERO)` 的成功分支上，
    /// 而零期限的 `recv_timeout` 要在 ack 已被 VT 线程送出的一瞬才可能命中，实测 32 次
    /// 连续尝试 0 次成功（`zero_timeout_flush_observes_the_ack`）——于是这条分支实际是
    /// 死代码：OSC 52 写入永远不收割（用户复制内容后剪贴板不更新），
    /// DECRPM/DSR/DA 应答也永不写回 PTY（子应用无限期等待设备状态查询）。
    ///
    /// 丢弃 flush 的代价是无 Synchronization：VT 线程尚未处理完时取到空，下次取到。
    /// 收割是每帧重复的拉取式操作，事件不会因此丢失，只是可能晚一帧。
    fn harvest_vt_side_effects(&mut self) {
        self.drain_callback_events();
        self.drain_pty_write_back();
    }

    /// 把待处理的 VT 应答（DECRPM、DSR、DA 等）回写到子 PTY。VT 引擎负责缓冲，子进程在等它们。
    ///
    /// 每帧至多**零等待试写** [`MAX_PTY_WRITES_PER_FRAME`] 条，写不完的
    /// （含失败的那条）留在 [`Self::pty_write_back_queue`] 退避续写。
    /// **首次写失败即停并指数退避**：一次失败已说明子进程此刻不读
    /// stdin，逐帧重试只是逐帧付失败的系统调用；全程持会话锁，
    /// 更不得等主端排空（旧实现每帧最多等 50ms）。
    /// 队列封顶丢最旧——应答是请求-响应语义，子进程不消费就永远不会回头读，
    /// 无限保留只是白占内存；丢弃时记错误，不静默。
    ///
    /// 子进程已退出时不再回写：应答永远无人接收，留着既占内存，又逼出逐帧的
    /// error 告警（详见函数体里的退出分支）。
    pub(super) fn drain_pty_write_back(&mut self) {
        // 子进程已退出：待写的应答永远无人接收（应答是请求-响应语义，读端已消失）。
        // 继续逐帧重试只会每帧记一条 error，把 logcat 刷成洪水；而「子进程已退出」
        // 是正常退化，本就该记 debug。丢弃队列是唯一出路：留着它们既无人收，又
        // 让队列一直占着内存。
        if self.is_exited() {
            // VT 引擎侧的应答缓冲也要抽干：上游回调逐条 push，不抽则它无界增长。
            let dropped =
                self.pty_write_back_queue.len() + self.terminal.drain_pty_write_responses().len();
            self.pty_write_back_queue.clear();
            if dropped > 0 {
                log::debug!("session: 子进程已退出，丢弃 {dropped} 条待写回的 VT 应答");
            }
            return;
        }
        // 新到的应答排在既有队列之后：先前的应答先出去，顺序与引擎产生顺序一致。
        self.pty_write_back_queue
            .extend(self.terminal.drain_pty_write_responses());
        let overflow_reported = drop_excess_pty_responses(
            &mut self.pty_write_back_queue,
            &self.pty_write_back_drop_log,
        );
        // 队列溢出在子进程不读 stdin 时逐帧都命中：逐条输出会把 logcat 刷成
        // error 级洪水，把真正的异常淹没。按窗口汇总，与剪贴板队列溢出同一闸门
        // 语义——一个窗口一行，行里带上窗口内累计丢弃的条数。
        if let Some(dropped_in_window) = overflow_reported {
            log::error!(
                "session: dropped {dropped_in_window} VT responses, child is not reading stdin"
            );
        }
        // 退避期内只收割入队、不试写：子进程不读 stdin 时逐帧试写
        // 只是逐帧付一次注定失败的系统调用。应答晚至退避到期再发，
        // 请求-响应语义下无害（子进程本来就没在读）。
        if self
            .pty_write_back_retry_at
            .is_some_and(|retry_at| std::time::Instant::now() < retry_at)
        {
            return;
        }
        // 零等待试写：全程持会话锁，绝不等主端排空。此前每帧最多等
        // WRITE_BACK_TIMEOUT（50ms），子进程不读 stdin 时渲染与看门狗
        // 每帧被按住 50ms。试写失败即停并退避（见 note_write_back_failure）。
        for _ in 0..MAX_PTY_WRITES_PER_FRAME {
            let Some(response) = self.pty_write_back_queue.pop_front() else {
                // 队列排空：退避清零，下次失败从最小间隔重新开始。
                self.pty_write_back_retry_at = None;
                self.pty_write_back_backoff = std::time::Duration::ZERO;
                return;
            };
            log::trace!("poll_pty_output: pty write-back {} bytes", response.len());
            let Some((written, result)) = self.pty.try_write_counted(&response) else {
                // 写入锁忙（用户输入正占着主端）：整条退回队首，退避重试。
                self.pty_write_back_queue.push_front(response);
                self.note_write_back_failure();
                return;
            };
            if let Err(error) = result {
                // 失败按窗口汇总记错误（子进程不读 stdin 时退避到期
                // 仍会反复命中，逐次记一行会刷成 error 级洪水）。
                if let Some(failed_writes) = self.pty_write_back_fail_log.record_events(1) {
                    log::error!(
                        "session: PTY write-back failed: {error} \
                         (failed_writes={failed_writes} in window)"
                    );
                }
                // 只退回**未写出**的部分：整条退回会让下次把已发出的前缀再发一遍，
                // 子应用于是收到两条 DECRPM/DSR 应答；而全部丢掉又让子应用永远等不到
                // 一个完整回答。
                if written < response.len() {
                    self.pty_write_back_queue
                        .push_front(response[written..].to_vec());
                }
                self.note_write_back_failure();
                return;
            }
        }
    }

    /// 记一次写回失败并推进指数退避：16ms 起、翻倍、500ms 封顶。
    fn note_write_back_failure(&mut self) {
        const MIN_BACKOFF: std::time::Duration = std::time::Duration::from_millis(16);
        const MAX_BACKOFF: std::time::Duration = std::time::Duration::from_millis(500);
        self.pty_write_back_backoff = if self.pty_write_back_backoff.is_zero() {
            MIN_BACKOFF
        } else {
            (self.pty_write_back_backoff * 2).min(MAX_BACKOFF)
        };
        self.pty_write_back_retry_at =
            Some(std::time::Instant::now() + self.pty_write_back_backoff);
    }

    /// 把一条应答排入续写队尾：队满时丢最旧并按窗口汇总记错误。
    ///
    /// 所有把应答推回 `pty_write_back_queue` 的路径共用这一处，避免「把应答排入
    /// 队列却漏掉溢出裁剪」——那样队列就绕过了上限。
    fn enqueue_pty_write_back(&mut self, response: Vec<u8>) {
        self.pty_write_back_queue.push_back(response);
        if let Some(dropped_in_window) = drop_excess_pty_responses(
            &mut self.pty_write_back_queue,
            &self.pty_write_back_drop_log,
        ) {
            log::error!(
                "session: dropped {dropped_in_window} VT responses, child is not reading stdin"
            );
        }
    }

    /// 处理本帧所有可用输出与用户输入；处理过任何 VT 输出时返回 `true`
    /// （调用方应重建显示快照）。
    pub fn process_output(&mut self) -> bool {
        self.poll_pty_output_budgeted(
            None,
            Self::MAX_OUTPUT_BYTES_PER_FRAME,
            Self::MAX_OUTPUT_TIME_PER_FRAME,
        )
    }

    /// 取走 OSC 7501 程序状态全量快照；无变化时为 `None`。
    /// 进程已回收时先使 working/blocked 失效（只做一次）。
    pub fn take_program_status_snapshot(
        &mut self,
    ) -> Option<Vec<crate::event::ProgramStatusRecord>> {
        if self.child_reaped() && !self.program_status_exit_expired {
            self.program_status_exit_expired = true;
            self.terminal.expire_program_status_transient();
        }
        self.terminal.take_program_status_snapshot()
    }

    /// 会话注册表持有的 `new_output` 共享标志：渲染线程直接读它，
    /// 不抢会话锁（PTY 洪流下锁可能被 VT 解析按住数十毫秒）。
    pub fn new_output_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.new_output)
    }

    /// 备用屏激活的无锁镜像：与 `new_output` 同批上报给宿主，
    /// 同样不经过会话锁。
    pub fn alt_screen_active_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.terminal.alt_screen_active)
    }

    /// 鼠标上报（DECSET 1000/1002/1003）开关的无锁镜像：与备用屏同款——
    /// 触摸拖动的每个事件都要判一次是否把滚轮转发给远端，读原子量才能让
    /// UI 线程完全不碰会话锁（会话锁可被 PTY 写入按住数秒）。
    pub fn mouse_tracking_active_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.terminal.mouse_tracking_active)
    }

    /// VT 线程忙标记的无锁镜像：存「自忙起时刻」的单调纳秒读数，0 = 空闲等待。
    ///
    /// 宿主据此判「VT 层挂起」：读数非零且距今超过阈值即说明 VT 线程卡在命令
    /// 处理里久不返回。空闲会话读数为 0，不会被误判成挂起。
    pub fn vt_busy_since_nanos_flag(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.terminal.vt_busy_since_nanos)
    }

    /// PTY 输出投递忙标记的无锁镜像：存「自忙起时刻」的单调纳秒读数，0 = 未在投递。
    ///
    /// 读数非零且距今超过阈值即说明「输出已读出却交不出去」——归因指向下游
    /// （VT 线程）未消费，而不是读取线程卡死。
    pub fn pty_send_since_nanos_flag(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.pty_send_since_nanos)
    }

    /// 收割 VT 线程经上游回调上报的事件（剪贴板写入）到队列/标志位。
    /// 拉取式：每帧重复调用，VT 线程尚未处理完时取到空、下帧再取（见
    /// `harvest_vt_side_effects` 的说明——本路径不 flush）。
    fn drain_callback_events(&mut self) {
        // 响铃是单槽「发生过」标志：swap 复位即消费，帧内连响折叠成一次
        //（UI 侧按 bell-character 限频执行，折叠恰是期望行为）。
        if self.terminal.take_bell() {
            self.bell_pending = true;
        }
        let mut dropped = 0u32;
        while let Some((_, text)) = self.terminal.poll_clipboard_event() {
            // FIFO 而非单槽：渲染暂停（pollEvent 停调）期间的连续写入必须全部保留，
            // 单槽会让后一次覆盖前一次，用户丢剪贴板内容。
            let mut queue = self.clipboard_text.lock();
            queue.push_back(text);
            // 丢最旧而非拒收最新：队首才是用户已等待最久、即将被上报的那条。
            // 与 clipboard_read 的洪泛削减同口径（见 ffi 的
            // MAX_UNANSWERED_CLIPBOARD_READS_PER_SESSION），只是那边答空串、这边丢弃。
            while queue.len() > MAX_CLIPBOARD_TEXT_QUEUE
                || (queue.len() > 1
                    && queue.iter().map(String::len).sum::<usize>() > MAX_CLIPBOARD_TEXT_BYTES)
            {
                queue.pop_front();
                dropped += 1;
            }
        }
        // OSC 52 读取请求：VT 输入预处理拦截后经通道推送，转入有界队列。
        let reads = self.terminal.drain_clipboard_read_events();
        if !reads.is_empty() {
            let mut guard = self.clipboard_read.lock();
            guard.extend(reads);
            if let Some(dropped_reads) =
                drop_excess_clipboard_reads(&mut guard, &CLIPBOARD_READ_DROP_LOG)
            {
                log::warn!("osc52: dropped {dropped_reads} pending clipboard reads (queue full)");
            }
        }
        // 逐条记没有任何诊断价值（每条都只是同一个「队列满」），却能让病态程序
        // 每秒刷出数十条 logcat——与渲染洪泛、事件队列溢出同款限频：一个窗口一行，
        // 行里带上窗口内累计的丢弃条数，条数不因限频而丢失。
        if let Some(dropped_in_window) = self.clipboard_drop_log.record_events(dropped) {
            log::warn!(
                "clipboard queue overflow (>{MAX_CLIPBOARD_TEXT_QUEUE} pending); dropped {dropped_in_window} oldest writes",
            );
        }
    }

    /// 轮询 OSC 52 转义序列写入的剪贴板文本：每次取走最早的一条。
    pub fn poll_clipboard(&self) -> Option<String> {
        self.clipboard_text.lock().pop_front()
    }

    /// 取走最近一次 OSC 9;4 进度更新；无更新时为 `None`。
    pub fn poll_progress(&self) -> Option<crate::terminal::ghostty_terminal::ProgressUpdate> {
        self.terminal.poll_progress_event()
    }

    /// 取走一条待上报的桌面通知 `(标题, 正文)`；无通知时为 None。
    ///
    /// 通知不入会话队列：它可被程序洪泛，而宿主一次能消费多条，故直接取走终端侧
    /// 的通知队列（`NotificationQueue`：有界，满时丢最旧并限频告警）。
    pub fn poll_notification(&self) -> Option<(String, String)> {
        self.terminal.poll_notification_event()
    }

    /// 取走响铃标志：自上次取走后终端收到过 BEL 返回 `true`，同时复位。
    /// 推送方（`drain_callback_events`）与取走方（`pump_sessions`）都持会话锁，
    /// 单槽布尔即可，无需队列。
    pub fn take_bell(&mut self) -> bool {
        std::mem::take(&mut self.bell_pending)
    }

    /// 取走全部待处理的 OSC 52 剪贴板读取请求（selection 名，按序）。
    /// JNI 层将其转发给宿主应用，并经 [`Session::answer_clipboard_read`] 回传结果。
    /// 交付宿主答复给等待中的 OSC 5522 同步读回调；无等待者返回 false，
    /// 调用方按 OSC 52 路径写回 PTY。
    pub fn fulfill_sync_clipboard_read(&self, answer: Option<String>) -> bool {
        let sender = self.terminal.sync_clipboard_read.lock().take();
        match sender {
            Some(sender) => sender.send(answer).is_ok(),
            None => false,
        }
    }

    pub fn take_clipboard_reads(&self) -> Vec<String> {
        let mut guard = self.clipboard_read.lock();
        guard.drain(..).collect()
    }

    /// 把本帧没来得及回写的请求退回队首，下一帧先答它们。
    ///
    /// `selections` 按原序给出；队首须保持原序，故逐条 `push_front` 时倒序灌入。
    ///
    /// 退回的请求同样受 `MAX_PENDING_CLIPBOARD_READS` 约束：洪泛削减时每帧退回
    /// 的条数与同帧新到达的条数相加，不受限则队列逐帧净增（每帧数百条），直到把
    /// 进程内存吃光——上限正是为挡住这类病态远端。超限丢最旧，与到达路径同一口径。
    pub fn requeue_clipboard_reads(&self, selections: Vec<String>) {
        let mut guard = self.clipboard_read.lock();
        for selection in selections.into_iter().rev() {
            guard.push_front(selection);
        }
        if let Some(dropped) = drop_excess_clipboard_reads(&mut guard, &CLIPBOARD_READ_DROP_LOG) {
            log::warn!("osc52: dropped {dropped} pending clipboard reads (queue full)");
        }
    }

    /// 向 PTY 写入 `ESC ] 52 ; <selection> ; <base64> ESC \\` 应答待处理的 OSC 52
    /// 剪贴板读取请求。selection 为空串（惯例默认 `c`）时原样应答，含义由应用自行解释。
    ///
    /// 写入**零等待试写**：调用点持会话锁，而 `pty_write_order` 互斥量
    /// 此刻可能正被用户输入写入持住（用户输入走 5s 排空期限），主端
    /// 也可能已满。等任一者都会把每帧取同一把锁的渲染与看门狗按住，
    /// 故只试写一次，写不完入队由逐帧收割退避续写。`budget` 保留
    /// 调用方的帧级预算口径（洪泛削减据此决定本帧答多少条），本路径
    /// 实际耗时为一次系统调用量级，不再消费它。
    ///
    /// 未写完的部分退回续写队列（`pty_write_back_queue`），由逐帧收割补齐：应答是
    /// 请求-响应语义，截断在 base64 中间会让子应用永久等不到一个完整回答。
    pub fn answer_clipboard_read(
        &mut self,
        selection: &str,
        text: &str,
        budget: std::time::Duration,
    ) -> Result<(), SessionError> {
        use base64::Engine;
        // 应答负载须有上界：宿主剪贴板文本的长度不受本仓控制（用户可能复制了超大
        // 文本），而应答要整份 base64 编码后写进 PTY——无界负载会同时放大内存占用
        // 与写入量（编码后还要再涨三分之一），写不完的部分还要整条留在续写队列里。
        // 与 OSC 52 写入方向同一上限、同一字符边界切点（`crate::terminal`）。
        let (payload, truncated) = crate::terminal::truncate_clipboard_payload(text.as_bytes());
        if truncated {
            warn_clipboard_answer_truncated(&CLIPBOARD_ANSWER_TRUNCATION_LOG);
        }
        let encoded = base64::engine::general_purpose::STANDARD.encode(payload);
        let mut response = Vec::with_capacity(selection.len() + encoded.len() + 8);
        response.extend_from_slice(b"\x1b]52;");
        response.extend_from_slice(selection.as_bytes());
        response.push(b';');
        response.extend_from_slice(encoded.as_bytes());
        response.push(0x07); // BEL 终止符（兼容 xterm）
        if self.is_exited() {
            return Err(SessionError::Closed);
        }
        // 前面的应答还没写完时不得直写插队：队首可能是上一条只写出一半的序列
        // 尾巴，插进去会把两条转义序列拼坏，也会打乱应答顺序。此时排到队尾
        // （受与逐帧收割相同的上限约束），由逐帧收割按序写出。
        if !self.pty_write_back_queue.is_empty() {
            self.enqueue_pty_write_back(response);
            return Ok(());
        }
        // 零等待试写（同 drain_pty_write_back）：调用点持会话锁，
        // 不等主端排空；写不完入队退避续写。`budget` 保留作调用方
        // 帧级预算的记录口径，本路径实际耗时为一次系统调用量级。
        let _ = budget;
        match self.pty.try_write_counted(&response) {
            Some((_, Ok(()))) => Ok(()),
            Some((written, Err(error))) => {
                // 只退回**未写出**的部分：整条退回会让下一帧把已发出的前缀再发一遍，
                // 子应用于是收到两条应答；而全部丢掉又让子应用永远等不到一个完整回答。
                if written < response.len() {
                    self.enqueue_pty_write_back(response[written..].to_vec());
                    self.note_write_back_failure();
                }
                Err(SessionError::Io(error))
            }
            None => {
                // 未取到写入锁（用户输入正占着主端）：整条退回续写队列，下帧续写。
                // 应答不丢——子应用正等它，丢了就永远等不到。此处也不算失败：
                // 写入只是被推迟，逐帧收割会补上，故只记调试日志。
                log::debug!("session: OSC 52 应答未即时写出（主端写入锁忙），已排入续写队列");
                self.enqueue_pty_write_back(response);
                Ok(())
            }
        }
    }

    /// DECSET 1004 焦点上报：返回待直写子 PTY 的序列，`None` 表示子进程未启用 1004。
    ///
    /// 序列必须**直接**写入子 PTY 而非进入 VT 引擎——引擎的输出流解析器把 `CSI I` 当作
    /// CHT（光标水平制表）、`CSI O` 当作非法 CSI，送入引擎只会把光标移到下一个制表位而非
    /// 通知应用。仅当子进程确实启用了 1004 时才发送（xterm 语义）。模式判定读 VT
    /// 线程发布的输入编码快照（本地判定，不查询 VT、不等应答），至多滞后一批命令。
    ///
    /// 写入刻意留给调用方在**释放会话锁之后**做：主端满时排空上限是 5s，而会话锁每帧被
    /// 渲染与事件收割取得（理由同 [`PtyMaster`](super::PtyMaster)）。
    pub fn focus_event_bytes(&mut self, focused: bool) -> Option<[u8; 3]> {
        self.terminal.focus_event_bytes(focused)
    }

    /// 记录会话可见性（mode 2033）：切走 = 确知不可见，切入/获焦 =
    /// 确知可见。失焦不调用（分屏仍可见，协议保守语义）。
    pub fn set_visible(&self, visible: bool) {
        self.terminal.set_visible(visible);
    }

    /// mode 5522 paste events 是否启用（读输入编码快照）。
    #[must_use]
    pub fn paste_events_enabled(&self) -> bool {
        self.terminal.paste_events_enabled()
    }

    /// 剪贴板粘贴走 VT 线程 paste event（mode 5522）；返回是否入队。
    pub fn paste_clipboard_event(&self, data: Vec<u8>) -> bool {
        self.terminal.paste_clipboard_event(data)
    }
}
