//! VT 输入预处理：剔除上游未实现的序列，并代答 Kitty 图形协议的能力探测。
//!
//! 背景（真机 logcat 证据）：
//! - `kitten icat` 启动时按协议探测可用传输介质（direct / 临时文件 / 共享内存），
//!   探测用的查询命令会到达终端。本环境满足不了其中两项：Android 没有 POSIX
//!   共享内存（上游在 `readSharedMemory` 里直接拒绝）；临时文件介质那条探测把
//!   **路径长度**当成了数据长度声明（`S`），而文件里只有 3 字节，上游按声明
//!   长度读必然读不满（`error.EndOfStream`）。上游把这类「客户端探测失败」记成
//!   `W/kitty_gfx failed to read image file` 与
//!   `W/kitty_gfx erroneous kitty graphics response`。
//! - kitty 收尾时发 `CSI * x`（DECSACE 复位），上游未实现 DECCARA/DECSACE，
//!   记成 `W/stream unimplemented CSI action`。
//!
//! 本层按同一协议自己回答探测（错误应答与上游逐字节一致），并丢弃 DECSACE：
//! 终端行为不变（客户端同样回退到 direct 介质），日志不再被上游的协议探测噪声淹没。
//!
//! 代答只在「能确定上游会给出同一条应答」时才做：控制数据的解析（见
//! [`parse_control_data`]）与判据顺序（见 [`kitty_probe`]）都照抄上游，
//! 其余一律交回上游处理。
//!
//! 本层还标出「清屏」序列（ED2/ED3）的位置：清屏要撤下 Kitty 图像放置，
//! 而撤下必须发生在清屏之前——清屏若走「旧行先滚进回滚再清屏」的路径，
//! 可见放置会随旧行滚进回滚区，此后清屏不再撤下它们。撤下命令由调用方
//! 依据终端里的放置状态生成（见 `kitty::clear_delete_commands`）。
//!
//! 两处（DECSACE 与清屏标记）只在「本块内完整出现」时处理；块尾不完整的 CSI
//! 前缀由 [`FilteredInput::carry`] 扣留到下一块拼回再判（上限
//! [`CSI_CARRY_LIMIT`]），避免清屏序列被读边界切开时漏标。
//!
//! Kitty APC 同理：判定它要读整条控制数据，而探测被 PTY 读边界拆开时上游
//! 会为它记两条警告。故块尾未结束的 APC 前缀由 [`FilteredInput::carry`] 交给
//! 调用方扣留，下一块拼接后重新判定（上限 [`KITTY_CARRY_LIMIT`]，超限即是
//! 从不代答的 direct 大图，直接透传）。
use std::borrow::Cow;

use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD_INDIFFERENT as BASE64;

/// 介质能力：决定本层能否代答某介质的能力探测。
#[derive(Clone, Copy, Debug)]
pub(crate) struct MediaCapabilities<'a> {
    /// 平台是否支持 POSIX 共享内存（Kitty `t=s` 介质）。
    pub(crate) shared_memory: bool,
    /// 终端侧配置的 kitty 临时文件目录（与子进程 `TMPDIR` 同源）。
    pub(crate) temp_dir: Option<&'a std::path::Path>,
}

impl<'a> MediaCapabilities<'a> {
    /// 本平台的能力。
    ///
    /// Android 与 Windows 无 POSIX 共享内存（上游在 `readSharedMemory` 里对这两者
    /// 直接拒绝），其余 Unix 平台按 POSIX 语义可用。
    pub(crate) fn platform(temp_dir: Option<&'a std::path::Path>) -> Self {
        Self {
            shared_memory: !cfg!(any(target_os = "android", target_os = "windows")),
            temp_dir,
        }
    }
}

/// 预处理结果：透传给上游 VT 解析器的字节与需要写回 PTY 的协议应答。
pub(crate) struct FilteredInput<'a> {
    /// 透传给上游的字节；无序列被处理时直接借用输入，不额外拷贝。
    pub(crate) payload: Cow<'a, [u8]>,
    /// 需要写回 PTY 的应答（Kitty 错误应答）。
    pub(crate) responses: Vec<Vec<u8>>,
    /// 本块里的清屏序列及其在 `payload` 中的位置。
    pub(crate) clears: Vec<Clear>,
    /// 块尾未完成的 Kitty APC / CSI / OSC 52 读取候选前缀：读线程 MUST 在下一块前拼回，再交给本层判定。
    ///
    /// 拼回去是判定能力的**前提**而不是优化：探测被 PTY 读边界拆开时，直接透传
    /// 会让上游拿到一条本层没见过的探测——文件打不开的那条由上游记
    /// `W/kitty_gfx failed to open image file` 与 `erroneous kitty graphics response`。
    pub(crate) carry: Cow<'a, [u8]>,
    /// 本块内命中的 OSC 52 读取请求的选择器名（按序）。
    pub(crate) clipboard_reads: Vec<String>,
}

/// 块尾扣留的上限：能力探测只有几十字节，超过这个长度仍未结束的 APC 必是
/// direct 介质的大图（本层从不代答 direct），扣留只会把大图推迟到下一块才显示。
const KITTY_CARRY_LIMIT: usize = 4096;

/// OSC 52 读取请求选择器名的上限：合法选择器只有几个字节，超限直接透传并告警。
const MAX_SELECTION_BYTES: usize = 64;

/// 超长选择器告警的限频间隔（毫秒）。与渲染侧的洪泛告警同档。
const OVERSIZED_SELECTION_WARN_INTERVAL_MS: u64 = 5_000;
static OVERSIZED_SELECTION_WARN_THROTTLE: crate::slow_log::CountedLogThrottle =
    crate::slow_log::CountedLogThrottle::with_interval(OVERSIZED_SELECTION_WARN_INTERVAL_MS);

/// 块尾扣留的 CSI 前缀上限：合法 CSI 的参数远短于此，超长的参数流直接透传，
/// 不为它把整块输出推迟到下一块。
const CSI_CARRY_LIMIT: usize = 64;

/// 清屏序列的种类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClearKind {
    /// ED2：清活动区（kitty 扩展的 `22` 同属此类）。
    Display,
    /// ED3：清回滚区。
    Scrollback,
}

/// 清屏序列在透传载荷中的位置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Clear {
    /// 序列起始下标（`payload` 内的字节偏移）。
    pub(crate) offset: usize,
    /// 清屏种类。
    pub(crate) kind: ClearKind,
}

/// 跨块状态：字符串续扫 + mode 2033 可见性报告。
///
/// 字符串：长字符串透传后过滤器仍须知道下一块在字符串内，否则
/// 字符串内部的伪清屏/伪 OSC 52 读取会被当作真序列。
///
/// 可见性报告（DECSET 2033，kitty visibility reports）：上游实现
/// 了报告但绑定无可见性 setter，其内部标志恒为可见——DECSET/查询
/// 恒答「可能可见」，切走会话也永不报不可见。故单参数形式的
/// `CSI ?2033 h/l`、`CSI ?2033 $p`（DECRQM）、`CSI ?998 n`（单次
/// 查询）由本层接管、不透传上游（透传会让上游再答一份恒可见的
/// 报告，与本层应答打架）。多参数形式（如 `?2033;1004h`）透传
/// 上游：拆开重组会改变其余模式的生效时机，且上游对 2033 的
/// 恒可见应答至多多一份「可能可见」，不误报不可见。
#[derive(Clone, Debug, Default)]
pub(crate) struct FilterState {
    string: Option<StringKind>,
    /// mode 2033 是否已启用（应用 DECSET 后、DECRST/RIS 前）。
    visibility_report_enabled: bool,
    /// 上次已报告的可见性；启用时立即报告当前值并记下，
    /// 此后只在变化时报告（协议语义）。
    last_reported_visible: Option<bool>,
    /// 会话可见性共享标志（宿主写、VT 线程读）；未注入时恒可见。
    visible_flag: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

impl FilterState {
    /// 注入会话可见性共享标志（VT 线程启动时调用一次）。
    pub(crate) fn set_visible_flag(&mut self, flag: std::sync::Arc<std::sync::atomic::AtomicBool>) {
        self.visible_flag = Some(flag);
    }

    /// 当前可见性：未注入标志时恒为可见（保守语义：未知报可能可见）。
    fn visible_now(&self) -> bool {
        self.visible_flag
            .as_ref()
            .is_none_or(|flag| flag.load(std::sync::atomic::Ordering::Acquire))
    }

    /// 可见性报告字节：`CSI ?999;1n` 可能可见 / `CSI ?999;2n` 确定不可见。
    fn visibility_report(visible: bool) -> Vec<u8> {
        if visible {
            b"\x1b[?999;1n".to_vec()
        } else {
            b"\x1b[?999;2n".to_vec()
        }
    }

    /// 启用报告并立即报告当前可见性（DECSET 2033 语义）。
    fn enable_visibility_report(&mut self) -> Vec<u8> {
        self.visibility_report_enabled = true;
        let visible = self.visible_now();
        self.last_reported_visible = Some(visible);
        Self::visibility_report(visible)
    }

    /// 停用报告（DECRST 2033 / RIS）：此后变化不再报告。
    pub(crate) fn disable_visibility_report(&mut self) {
        self.visibility_report_enabled = false;
        self.last_reported_visible = None;
    }

    /// DECRQM 应答：`CSI ?2033;1$y` 已启用 / `;2$y` 未启用。
    fn visibility_decrqm(&self) -> Vec<u8> {
        if self.visibility_report_enabled {
            b"\x1b[?2033;1$y".to_vec()
        } else {
            b"\x1b[?2033;2$y".to_vec()
        }
    }

    /// 可见性变化时取走待发报告：已启用且与上次报告不同才有。
    /// VT 线程在可见性变化命令/批尾调用，应答经应答缓冲回写。
    pub(crate) fn take_visibility_change_report(&mut self) -> Option<Vec<u8>> {
        if !self.visibility_report_enabled {
            return None;
        }
        let visible = self.visible_now();
        if self.last_reported_visible == Some(visible) {
            return None;
        }
        self.last_reported_visible = Some(visible);
        Some(Self::visibility_report(visible))
    }

    /// RIS/会话重置：清字符串与报告启用态，保留可见性标志句柄
    /// （标志是会话级事实，不随终端重置消失）。
    pub(crate) fn reset(&mut self) {
        self.string = None;
        self.disable_visibility_report();
    }
}

/// 字符串序列种类（终止符口径与上游解析表一致）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StringKind {
    /// OSC：BEL 或 ST 结束，高字节（含 C1）是数据。
    Osc,
    /// DCS 头部（终字节之前）：C1 引入符中止并开启新序列。
    DcsHeader,
    /// DCS 载荷：高字节（含 0x9C）是数据，只有 ST/CAN/SUB/ESC 中止。
    DcsPassthrough,
    /// APC/PM/SOS：0x9C 是 ST，C1 引入符中止，0x98/0x9E/0x9F 自转移。
    ApcSosPm,
}

/// 字符串扫描结果。
enum StringScan {
    /// 完整结束：整段结束位置（含终止符）。
    Complete(usize),
    /// 被中止：中止字节位置与是否为 C1 引入符（其后按新序列扫描）。
    Aborted(usize, bool),
    /// 本块内未结束：结束时的字符串种类（DCS 头部可能已转入载荷）。
    Unterminated(StringKind),
}

/// 按上游解析表扫描字符串内容（`start` 为内容起点）。
fn scan_string(data: &[u8], start: usize, kind: StringKind) -> StringScan {
    let mut kind = kind;
    let mut index = start;
    while index < data.len() {
        let byte = data[index];
        match kind {
            StringKind::Osc => match byte {
                0x07 => return StringScan::Complete(index + 1),
                0x1b if data.get(index + 1).copied() == Some(0x5c) => {
                    return StringScan::Complete(index + 2);
                }
                0x1b | 0x18 | 0x1a => return StringScan::Aborted(index, false),
                _ => index += 1,
            },
            StringKind::DcsPassthrough => match byte {
                0x1b if data.get(index + 1).copied() == Some(0x5c) => {
                    return StringScan::Complete(index + 2);
                }
                0x1b | 0x18 | 0x1a => return StringScan::Aborted(index, false),
                _ => index += 1,
            },
            StringKind::DcsHeader => match byte {
                0x1b | 0x18 | 0x1a => return StringScan::Aborted(index, false),
                0x80..=0x9f => return StringScan::Aborted(index, true),
                0x40..=0x7e => {
                    kind = StringKind::DcsPassthrough;
                    index += 1;
                }
                _ => index += 1,
            },
            StringKind::ApcSosPm => match byte {
                0x9c => return StringScan::Complete(index + 1),
                0x1b if data.get(index + 1).copied() == Some(0x5c) => {
                    return StringScan::Complete(index + 2);
                }
                0x1b | 0x18 | 0x1a => return StringScan::Aborted(index, false),
                // SOS/PM/APC 引入符在字符串内自转移：字节被上游丢弃，
                // 字符串继续。
                0x98 | 0x9e | 0x9f => index += 1,
                0x80..=0x9f => return StringScan::Aborted(index, true),
                _ => index += 1,
            },
        }
    }
    StringScan::Unterminated(kind)
}

/// C1 引入符：只在非 ground 状态（字符串/CSI/escape 中止处）才是序列
/// 开头；ground 处的裸 C1 字节上游按 UTF-8 替换字符处理，不是引入符。
fn is_c1_introducer(byte: u8) -> bool {
    matches!(byte, 0x90 | 0x98 | 0x9b | 0x9d | 0x9e | 0x9f)
}

/// 透传载荷的惰性构建器：无序列被丢弃/扣留时整块借用输入，零拷贝。
///
/// 扫描产出的每段透传字节都是输入的连续区间，且按序到达。只要区间与
/// 已确认前缀相接，就只需推进 `flushed` 游标；出现缺口（DECSACE/OSC 52
/// 读取/Kitty 代答被丢弃）时才物化为 `Vec`，把已确认前缀与后续区间
/// `extend_from_slice` 拼入。此前只要块内含 ESC 就整块逐字节拷贝——
/// SGR 密集的输出（语法高亮、进度条）每块都付一整份拷贝。
struct PayloadBuilder<'a> {
    data: &'a [u8],
    /// 已确认透传的输入前缀长度（`owned` 为 `None` 时载荷即 `data[..flushed]`）。
    flushed: usize,
    owned: Option<Vec<u8>>,
}

impl<'a> PayloadBuilder<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            flushed: 0,
            owned: None,
        }
    }

    fn len(&self) -> usize {
        self.owned.as_ref().map_or(self.flushed, Vec::len)
    }

    /// 追加输入区间 `data[start..end]` 到载荷。
    fn append(&mut self, start: usize, end: usize) {
        debug_assert!(start <= end && end <= self.data.len());
        if let Some(owned) = &mut self.owned {
            owned.extend_from_slice(&self.data[start..end]);
        } else if start == self.flushed {
            self.flushed = end;
        } else {
            // 缺口 = 有序列被丢弃：物化已确认前缀，此后走 Vec 拼接。
            let mut owned = Vec::with_capacity(self.data.len());
            owned.extend_from_slice(&self.data[..self.flushed]);
            owned.extend_from_slice(&self.data[start..end]);
            self.owned = Some(owned);
        }
    }

    fn last(&self) -> Option<u8> {
        match &self.owned {
            Some(owned) => owned.last().copied(),
            None => self.flushed.checked_sub(1).map(|index| self.data[index]),
        }
    }

    fn pop(&mut self) -> Option<u8> {
        if let Some(owned) = &mut self.owned {
            return owned.pop();
        }
        let index = self.flushed.checked_sub(1)?;
        self.flushed = index;
        Some(self.data[index])
    }

    fn finish(self) -> Cow<'a, [u8]> {
        match self.owned {
            Some(owned) => Cow::Owned(owned),
            None => Cow::Borrowed(&self.data[..self.flushed]),
        }
    }
}

/// 过滤一帧 VT 输入字节（无跨块状态版，仅测试用）。
#[cfg(test)]
pub(crate) fn filter_input<'a>(
    data: &'a [u8],
    capabilities: MediaCapabilities<'_>,
) -> FilteredInput<'a> {
    filter_input_stateful(data, capabilities, &mut FilterState::default())
}

/// 过滤一帧 VT 输入字节，跨块保持字符串状态。
///
/// 逐字节扫描：CSI 的 DECSACE 丢弃、ED2/ED3 标记清屏、OSC 52 读取
/// 拦截、Kitty APC 能力探测代答；其余字符串序列整段透传且内部不扫描。
/// 字符串被读边界切开时（ST 切分、长字符串跨块），靠 [`FilterState`]
/// 与 carry 拼回判定：已透传的长字符串下一块先按字符串续扫，块尾裸
/// ESC 由 carry 扣留拼回（`ESC` + `\` 即 ST 切分）。
pub(crate) fn filter_input_stateful<'a>(
    data: &'a [u8],
    capabilities: MediaCapabilities<'_>,
    state: &mut FilterState,
) -> FilteredInput<'a> {
    if state.string.is_none() && !data.contains(&0x1b) {
        return FilteredInput {
            payload: Cow::Borrowed(data),
            responses: Vec::new(),
            clears: Vec::new(),
            carry: Cow::Borrowed(&[][..]),
            clipboard_reads: Vec::new(),
        };
    }
    let mut payload = PayloadBuilder::new(data);
    let mut responses: Vec<Vec<u8>> = Vec::new();
    let mut clears: Vec<Clear> = Vec::new();
    let mut clipboard_reads: Vec<String> = Vec::new();
    let mut carry: Cow<'a, [u8]> = Cow::Borrowed(&[][..]);
    let mut index = 0usize;
    // 下一字节是 C1 引入符（刚从非 ground 状态中止过来）。
    let mut c1_active = false;

    // 跨块续扫：上一块透传了未结束的字符串，本块先按字符串内容扫描，
    // 终止/中止之后才恢复 ground 扫描。
    if let Some(kind) = state.string.take() {
        match scan_string(data, 0, kind) {
            StringScan::Complete(end) => {
                payload.append(0, end);
                index = end;
            }
            StringScan::Aborted(abort, is_c1) => {
                payload.append(0, abort);
                index = abort;
                c1_active = is_c1;
            }
            StringScan::Unterminated(kind) => {
                payload.append(0, data.len());
                state.string = Some(kind);
                index = data.len();
            }
        }
    }

    while index < data.len() {
        let byte = data[index];
        if c1_active && is_c1_introducer(byte) {
            c1_active = false;
            index = handle_c1_sequence(
                data,
                index,
                capabilities,
                state,
                &mut payload,
                &mut responses,
                &mut clears,
                &mut clipboard_reads,
                &mut carry,
                &mut c1_active,
            );
            continue;
        }
        c1_active = false;
        if byte != 0x1b {
            // 普通字节整段 span 追加：逐字节 push 在长文本块上是逐字节
            // 边界检查与长度更新，span 只推进游标（或一次 memcpy）。
            let run_end = data[index..]
                .iter()
                .position(|&candidate| candidate == 0x1b)
                .map_or(data.len(), |offset| index + offset);
            payload.append(index, run_end);
            index = run_end;
            continue;
        }
        match data.get(index + 1).copied() {
            None => {
                carry = carry_trailing_escapes(&mut payload, data, index);
                index = data.len();
            }
            Some(b'[') => {
                index = handle_csi(
                    data,
                    index,
                    2,
                    state,
                    &mut payload,
                    &mut responses,
                    &mut clears,
                    &mut carry,
                    &mut c1_active,
                );
            }
            Some(b']') => {
                index = handle_osc(
                    data,
                    index,
                    2,
                    state,
                    &mut payload,
                    &mut clipboard_reads,
                    &mut carry,
                );
            }
            Some(b'_') if data.get(index + 2).copied() == Some(b'G') => {
                index = handle_kitty_apc(
                    data,
                    index,
                    3,
                    capabilities,
                    state,
                    &mut payload,
                    &mut responses,
                    &mut carry,
                    &mut c1_active,
                );
            }
            Some(introducer @ (b'_' | b'P' | b'^' | b'X')) => {
                let kind = if introducer == b'P' {
                    StringKind::DcsHeader
                } else {
                    StringKind::ApcSosPm
                };
                index = handle_string(
                    data,
                    index,
                    2,
                    kind,
                    state,
                    &mut payload,
                    &mut carry,
                    &mut c1_active,
                );
            }
            Some(0x1b) => {
                payload.append(index, index + 1);
                index += 1;
            }
            Some(next) if is_c1_introducer(next) => {
                // escape 态的 C1 引入符开启新序列（上游 anywhere 转移）。
                payload.append(index, index + 1);
                index += 1;
                c1_active = true;
            }
            Some(b'c') => {
                // RIS 全重置：上游重置全部模式，本层的 2033 启用态
                // 同步停用，否则重置后仍报可见性变化。
                state.disable_visibility_report();
                payload.append(index, index + 2);
                index += 2;
            }
            Some(_) => {
                payload.append(index, index + 2);
                index += 2;
            }
        }
    }
    FilteredInput {
        payload: payload.finish(),
        responses,
        clears,
        carry,
        clipboard_reads,
    }
}

/// 处理 C1 引入的序列，返回下一扫描位置。
#[allow(clippy::too_many_arguments)]
fn handle_c1_sequence<'a>(
    data: &'a [u8],
    index: usize,
    capabilities: MediaCapabilities<'_>,
    state: &mut FilterState,
    payload: &mut PayloadBuilder<'a>,
    responses: &mut Vec<Vec<u8>>,
    clears: &mut Vec<Clear>,
    clipboard_reads: &mut Vec<String>,
    carry: &mut Cow<'a, [u8]>,
    c1_active: &mut bool,
) -> usize {
    match data[index] {
        0x9b => handle_csi(
            data, index, 1, state, payload, responses, clears, carry, c1_active,
        ),
        0x9d => handle_osc(data, index, 1, state, payload, clipboard_reads, carry),
        0x9f if data.get(index + 1).copied() == Some(b'G') => handle_kitty_apc(
            data,
            index,
            2,
            capabilities,
            state,
            payload,
            responses,
            carry,
            c1_active,
        ),
        0x90 => handle_string(
            data,
            index,
            1,
            StringKind::DcsHeader,
            state,
            payload,
            carry,
            c1_active,
        ),
        _ => handle_string(
            data,
            index,
            1,
            StringKind::ApcSosPm,
            state,
            payload,
            carry,
            c1_active,
        ),
    }
}

/// 处理 CSI（`prefix_len` 为引入符长度：ESC [ 为 2，C1 为 1）。
#[allow(clippy::too_many_arguments)]
fn handle_csi<'a>(
    data: &'a [u8],
    index: usize,
    prefix_len: usize,
    state: &mut FilterState,
    payload: &mut PayloadBuilder<'a>,
    responses: &mut Vec<Vec<u8>>,
    clears: &mut Vec<Clear>,
    carry: &mut Cow<'a, [u8]>,
    c1_active: &mut bool,
) -> usize {
    match parse_csi(data, index, prefix_len) {
        CsiParse::Complete(end, kind) => {
            // mode 2033 三种形式由本层接管、不透传（见 FilterState）。
            match kind {
                CsiKind::VisibilityEnable => {
                    responses.push(state.enable_visibility_report());
                    return end;
                }
                CsiKind::VisibilityDisable => {
                    state.disable_visibility_report();
                    return end;
                }
                CsiKind::VisibilityDecrqm => {
                    responses.push(state.visibility_decrqm());
                    return end;
                }
                CsiKind::VisibilityQuery => {
                    responses.push(FilterState::visibility_report(state.visible_now()));
                    return end;
                }
                CsiKind::EraseDisplay => clears.push(Clear {
                    offset: payload.len(),
                    kind: ClearKind::Display,
                }),
                CsiKind::EraseScrollback => clears.push(Clear {
                    offset: payload.len(),
                    kind: ClearKind::Scrollback,
                }),
                CsiKind::Pass | CsiKind::Decsace => {}
            }
            if kind != CsiKind::Decsace {
                payload.append(index, end);
            }
            end
        }
        CsiParse::Incomplete => {
            if data.len() - index <= CSI_CARRY_LIMIT {
                *carry = Cow::Borrowed(&data[index..]);
                data.len()
            } else {
                payload.append(index, data.len());
                data.len()
            }
        }
        CsiParse::Aborted(abort) => {
            payload.append(index, abort);
            *c1_active = is_c1_introducer(data[abort]);
            abort
        }
    }
}

/// 处理 OSC（`prefix_len` 为引入符长度）。
fn handle_osc<'a>(
    data: &'a [u8],
    index: usize,
    prefix_len: usize,
    state: &mut FilterState,
    payload: &mut PayloadBuilder<'a>,
    clipboard_reads: &mut Vec<String>,
    carry: &mut Cow<'a, [u8]>,
) -> usize {
    let content_start = index + prefix_len;
    match find_osc_end(data, content_start) {
        OscEnd::Terminated(content_end, end) => {
            match osc52_read_selection(&data[content_start..content_end]) {
                Some(selection) => {
                    clipboard_reads.push(String::from_utf8_lossy(selection).into_owned());
                    while payload.last() == Some(0x1b) {
                        payload.pop();
                    }
                }
                None => payload.append(index, end),
            }
            end
        }
        OscEnd::Aborted(abort) => {
            payload.append(index, abort);
            abort
        }
        OscEnd::Unterminated => {
            if is_osc52_read_prefix(&data[content_start..]) {
                // 前置连续 ESC 只留最后一个参与判定（理由见
                // `carry_trailing_escapes`）：其余折叠掉，carry 不随
                // ESC 连发长度增长；若最终判为读取请求并被吞，前置
                // ESC 也不会残留在载荷里把后续字节变成转义序列。
                let mut delayed = Vec::new();
                if payload.last() == Some(0x1b) {
                    while payload.last() == Some(0x1b) {
                        payload.pop();
                    }
                    delayed.push(0x1b);
                }
                delayed.extend_from_slice(&data[index..]);
                *carry = Cow::Owned(delayed);
            } else {
                payload.append(index, data.len());
                state.string = Some(StringKind::Osc);
            }
            data.len()
        }
    }
}

/// 处理 Kitty APC（`prefix_len` 为引入符加 `G` 的长度）。
#[allow(clippy::too_many_arguments)]
fn handle_kitty_apc<'a>(
    data: &'a [u8],
    index: usize,
    prefix_len: usize,
    capabilities: MediaCapabilities<'_>,
    state: &mut FilterState,
    payload: &mut PayloadBuilder<'a>,
    responses: &mut Vec<Vec<u8>>,
    carry: &mut Cow<'a, [u8]>,
    c1_active: &mut bool,
) -> usize {
    match find_kitty_apc(data, index, prefix_len) {
        KittyApc::Complete(content, end) => {
            match kitty_probe(&data[content.0..content.1], capabilities) {
                KittyProbe::Pass => payload.append(index, end),
                KittyProbe::Answer(response) => {
                    if let Some(response) = response {
                        responses.push(response);
                    }
                }
            }
            end
        }
        KittyApc::Aborted(abort) => {
            payload.append(index, abort);
            *c1_active = is_c1_introducer(data[abort]);
            abort
        }
        KittyApc::Unterminated => {
            if data.len() - index <= KITTY_CARRY_LIMIT {
                *carry = Cow::Borrowed(&data[index..]);
            } else {
                payload.append(index, data.len());
                state.string = Some(StringKind::ApcSosPm);
            }
            data.len()
        }
    }
}

/// 处理通用字符串序列（DCS/APC/PM/SOS）。
#[allow(clippy::too_many_arguments)]
fn handle_string<'a>(
    data: &'a [u8],
    index: usize,
    prefix_len: usize,
    kind: StringKind,
    state: &mut FilterState,
    payload: &mut PayloadBuilder<'a>,
    carry: &mut Cow<'a, [u8]>,
    c1_active: &mut bool,
) -> usize {
    match scan_string(data, index + prefix_len, kind) {
        StringScan::Complete(end) => {
            payload.append(index, end);
            end
        }
        StringScan::Aborted(abort, is_c1) => {
            payload.append(index, abort);
            *c1_active = is_c1;
            abort
        }
        StringScan::Unterminated(kind) => {
            if data.len() - index <= prefix_len {
                // 只剩引入符：下一块可能正是后半，一并扣留。
                *carry = Cow::Borrowed(&data[index..]);
            } else {
                payload.append(index, data.len());
                state.string = Some(kind);
            }
            data.len()
        }
    }
}

/// 块尾的 ESC 连发：只扣留最后一个 ESC 参与下一块的判定。
///
/// 上游解析器里连续 ESC 逐个重启 escape 状态，只有最后一个能与下一块
/// 的首字节拼成序列；前面的 ESC 是已被中止的空转义，折叠掉与原样
/// 透传语义等价。全部扣留则 carry 随连发长度无界增长（每块全是 ESC
/// 时跨块累积）；把前面的 ESC 先发进载荷也不行——下一块若是被本层
/// 吞掉的序列（OSC 52 读取、DECSACE），已发出的 ESC 会把其后字节
/// 变成转义序列。故只保留最后一个，其余折叠。
fn carry_trailing_escapes<'a>(
    payload: &mut PayloadBuilder<'a>,
    data: &'a [u8],
    index: usize,
) -> Cow<'a, [u8]> {
    while payload.last() == Some(0x1b) {
        payload.pop();
    }
    Cow::Borrowed(&data[index..])
}

/// CSI 序列的种类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CsiKind {
    /// 普通序列：原样透传。
    Pass,
    /// DECSACE（`CSI * x`）：上游未实现，丢弃。
    Decsace,
    /// ED2：清活动区。
    EraseDisplay,
    /// ED3：清回滚区。
    EraseScrollback,
    /// `CSI ?2033h`：启用可见性报告（本层接管）。
    VisibilityEnable,
    /// `CSI ?2033l`：停用可见性报告（本层接管）。
    VisibilityDisable,
    /// `CSI ?2033$p`：DECRQM 查询 2033（本层接管）。
    VisibilityDecrqm,
    /// `CSI ?998n`：单次可见性查询（本层接管）。
    VisibilityQuery,
}

/// 解析一帧内的 CSI 序列：`ESC [` + 参数字节 + 中间字节 + 终字节。
///
/// 返回（序列结束位置，序列种类）；序列在本块内没有终字节（不完整）时返回 `None`，
/// 由调用方原样透传剩余字节。前缀之后出现数字或分隔符的序列上游整条忽略，这里
/// 仍要返回它的结束位置（`Pass`）——否则整块扫描会在这里停下，同块其后的清屏
/// 标记与 Kitty 探测全部漏判。
///
/// 字节划分与上游一致：数字与分号是参数，子参数（`:`）同属参数分隔，
/// 私有前缀（`?`）与 `0x20..=0x2F` 是中间字节。
/// CSI 解析结果。
enum CsiParse {
    /// 完整序列：结束位置与种类。
    Complete(usize, CsiKind),
    /// 本块内未结束（参数/中间字节到块尾）。
    Incomplete,
    /// 被 ESC/CAN/SUB/C1 中止：中止字节位置，留给下一轮扫描。
    Aborted(usize),
}

fn parse_csi(data: &[u8], start: usize, prefix_len: usize) -> CsiParse {
    let mut index = start + prefix_len;
    // 参数：分号隔开的若干个数字，值只关心「只有一个参数」的情形。
    let mut separators = 0usize;
    let mut has_param_bytes = false;
    let mut param_value = 0u32;
    // 中间字节：私有前缀与 `0x20..=0x2F`。
    let mut intermediate_count = 0usize;
    let mut only_star = true;
    let mut has_question = false;
    let mut has_dollar = false;
    // 上游在中间字节之后只收中间字节，出现数字或分隔符即整条忽略。
    let mut after_intermediate = false;
    let mut ignored_by_upstream = false;
    while index < data.len() {
        let byte = data[index];
        match byte {
            0x30..=0x39 => {
                if after_intermediate {
                    ignored_by_upstream = true;
                }
                if !has_param_bytes && separators == 0 {
                    param_value = 0;
                }
                // 饱和累加：参数来自终端输出，位数不受限。裸算在 debug 构建下溢出即
                // panic（debug 构建正是用户安装的形态），release 下绕成另一个值。
                // 饱和后参数停在 u32::MAX，既不匹配任何清屏参数（原样透传），也不会
                // 让整帧解析崩掉。
                param_value = param_value
                    .saturating_mul(10)
                    .saturating_add(u32::from(byte - b'0'));
                has_param_bytes = true;
            }
            // 分号与子参数（`:`）：多参数序列不可能是清屏/DECSACE，
            // 故只记分隔、不参与匹配。SGR 的真彩色常用 `38:2::r:g:b`。
            0x3b | 0x3a => {
                if after_intermediate {
                    ignored_by_upstream = true;
                }
                separators += 1;
                param_value = 0;
            }
            0x3c..=0x3f => {
                // 私有前缀：上游按中间字节收，且不打断参数。
                intermediate_count += 1;
                only_star = false;
                if byte == b'?' {
                    has_question = true;
                }
            }
            0x20..=0x2f => {
                intermediate_count += 1;
                if byte != b'*' {
                    only_star = false;
                }
                if byte == b'$' {
                    has_dollar = true;
                }
                after_intermediate = true;
            }
            _ => break,
        }
        index += 1;
    }
    let Some(final_byte) = data.get(index).copied() else {
        return CsiParse::Incomplete;
    };
    if !matches!(final_byte, 0x40..=0x7e) {
        // ESC/CAN/SUB/C1 中止 CSI 并开启新序列；其余字节（C0 执行等）
        // 上游留在 CSI 内，本层从该字节起恢复扫描，不吞掉整块。
        return CsiParse::Aborted(index);
    }
    if ignored_by_upstream {
        return CsiParse::Complete(index + 1, CsiKind::Pass);
    }
    // DECSACE：`CSI <参数> * x`，中间字节只有 `*`（kitty 的 `CSI 2*x` 与
    // `CSI *x` 都落在这里）。
    if final_byte == b'x' && intermediate_count == 1 && only_star {
        return CsiParse::Complete(index + 1, CsiKind::Decsace);
    }
    // 清屏：终字节 `J`，参数是擦除模式，中间字节只能是私有前缀 `?`
    // （`CSI ? 2 J` 是受保护的清屏，上游同样清活动区与图像放置）。
    let private_only = intermediate_count == 0 || (intermediate_count == 1 && has_question);
    if final_byte == b'J' && private_only && separators == 0 {
        let param_count = usize::from(has_param_bytes);
        if param_count == 1 {
            match param_value {
                2 | 22 => return CsiParse::Complete(index + 1, CsiKind::EraseDisplay),
                3 => return CsiParse::Complete(index + 1, CsiKind::EraseScrollback),
                _ => {}
            }
        }
    }
    // mode 2033 单参数形式（本层接管，见 FilterState）：私有前缀
    // 只有 `?`（DECRQM 另带 `$` 中间字节），参数恰为 2033 / 998。
    if separators == 0 && has_param_bytes && has_question {
        match (param_value, final_byte) {
            (2033, b'h') if intermediate_count == 1 => {
                return CsiParse::Complete(index + 1, CsiKind::VisibilityEnable);
            }
            (2033, b'l') if intermediate_count == 1 => {
                return CsiParse::Complete(index + 1, CsiKind::VisibilityDisable);
            }
            (2033, b'p') if intermediate_count == 2 && has_dollar => {
                return CsiParse::Complete(index + 1, CsiKind::VisibilityDecrqm);
            }
            (998, b'n') if intermediate_count == 1 => {
                return CsiParse::Complete(index + 1, CsiKind::VisibilityQuery);
            }
            _ => {}
        }
    }
    CsiParse::Complete(index + 1, CsiKind::Pass)
}

/// OSC 字符串的结束判定结果。
enum OscEnd {
    /// 完整结束：内容结束位置（不含终止符）与整段结束位置。
    Terminated(usize, usize),
    /// 被裸 ESC / CAN / SUB 中止：中止字节的位置，该字节起留给下一轮扫描。
    Aborted(usize),
    /// 本块内没有结束。
    Unterminated,
}

/// 找到 OSC 字符串的结束：BEL 或 ST 算完整终止，裸 ESC / CAN / SUB 算中止。
fn find_osc_end(data: &[u8], start: usize) -> OscEnd {
    let mut index = start;
    while index < data.len() {
        match data[index] {
            0x07 => return OscEnd::Terminated(index, index + 1),
            0x1b if data.get(index + 1).copied() == Some(0x5c) => {
                return OscEnd::Terminated(index, index + 2);
            }
            0x1b | 0x18 | 0x1a => return OscEnd::Aborted(index),
            _ => index += 1,
        }
    }
    OscEnd::Unterminated
}

/// 选择器名字节：xterm 的 OSC 52 选择器是单词字符（`c` / `p` / `s`），协议未定义其他取值。
fn is_selection_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'?'
}

/// OSC 内容若是完整的 52 读取请求，返回选择器名；否则 `None`。
fn osc52_read_selection(content: &[u8]) -> Option<&[u8]> {
    let rest = content.strip_prefix(b"52;")?;
    let semicolon = rest.iter().position(|&byte| byte == b';')?;
    let selection = &rest[..semicolon];
    if selection.len() > MAX_SELECTION_BYTES
        || !selection.iter().all(|&byte| is_selection_byte(byte))
    {
        if selection.len() > MAX_SELECTION_BYTES {
            warn_oversized_selection();
        }
        return None;
    }
    if &rest[semicolon + 1..] == b"?" {
        Some(selection)
    } else {
        None
    }
}

/// 未结束的 OSC 内容是否仍可能是 52 读取请求的前缀。
fn is_osc52_read_prefix(content: &[u8]) -> bool {
    if content.len() > MAX_SELECTION_BYTES + 8 {
        return false;
    }
    if !content.starts_with(b"52;") {
        return b"52;".starts_with(content);
    }
    let rest = &content[3..];
    let Some(semicolon) = rest.iter().position(|&byte| byte == b';') else {
        return rest.len() <= MAX_SELECTION_BYTES
            && rest.iter().all(|&byte| is_selection_byte(byte));
    };
    let selection = &rest[..semicolon];
    if selection.len() > MAX_SELECTION_BYTES
        || !selection.iter().all(|&byte| is_selection_byte(byte))
    {
        return false;
    }
    let tail = &rest[semicolon + 1..];
    tail.is_empty() || tail == b"?" || tail == b"?\x1b"
}

/// 超长选择器名的告警限频：同一条诊断每 5s 最多记一次。
fn warn_oversized_selection() {
    if let Some(count) = OVERSIZED_SELECTION_WARN_THROTTLE.record() {
        log::warn!(
            "osc52: selection name exceeds {MAX_SELECTION_BYTES} bytes, \
             read request passed through unanswered ({count} in window)"
        );
    }
}

/// Kitty 图形协议的 APC 段：`ESC _ G <控制数据>;<载荷> ESC \`。
enum KittyApc {
    /// 完整（以 ST 结束）：内容区间与整段结束位置。
    Complete((usize, usize), usize),
    /// 被 ESC/CAN/SUB 中止（上游同样在此终止字符串）：中止字节位置，
    /// 该字节起留给下一轮扫描。
    Aborted(usize),
    /// 本块内没有结束。
    Unterminated,
}

fn find_kitty_apc(data: &[u8], start: usize, prefix_len: usize) -> KittyApc {
    let content_start = start + prefix_len;
    let mut index = content_start;
    while index < data.len() {
        match data[index] {
            // C1 ST 同样完整结束 APC。
            0x9c => return KittyApc::Complete((content_start, index), index + 1),
            0x1b if data.get(index + 1).copied() == Some(0x5c) => {
                return KittyApc::Complete((content_start, index), index + 2);
            }
            // 与上游解析器一致：裸 ESC、CAN、SUB 与 C1 引入符都中止
            // 字符串；SOS/PM/APC 引入符自转移，字符串继续。
            0x98 | 0x9e | 0x9f => index += 1,
            0x1b | 0x18 | 0x1a | 0x80..=0x9f => return KittyApc::Aborted(index),
            _ => index += 1,
        }
    }
    KittyApc::Unterminated
}

/// Kitty 命令是否在本层代答。
enum KittyProbe {
    /// 不是代答范围：交回上游处理。
    Pass,
    /// 本层代答：`None` 表示按静默规则不回包。
    Answer(Option<Vec<u8>>),
}

/// 判定一帧 Kitty APC 是否由本层代答。
///
/// 判据与上游同序：上游先判图像 id 与图像编号互斥，再按动作分流；查询缺图像
/// id 时上游先报 id 缺失（与介质无关），而那条错误的应答没有 id 与编号，上游
/// 压根不编码它，传输才轮到介质。介质不可用时上游回 `EINVAL: unsupported
/// medium`（共享内存）或 `EINVAL: invalid data`（文件），本层按同款错误消息
/// 代答。
///
/// 只代答「本环境无法服务」的介质：直接介质（`t=d`）与能服务的文件介质交回上游
/// 处理；共享内存介质在本平台不可用时按上游的错误消息代答；文件介质打不开、
/// 不是普通文件、或按声明长度读不满时按上游同款的错误消息代答（判据见
/// [`file_medium_verdict`]）。载荷不是合法 base64 时上游在解析阶段就丢弃整条
/// 命令且不回应答，本层同样丢弃。
fn kitty_probe(content: &[u8], capabilities: MediaCapabilities<'_>) -> KittyProbe {
    let Some((control, payload_bytes)) = parse_control_data(content) else {
        // 上游判这条命令无效：它整条丢弃且不回应答。本层交回上游，
        // 行为与没有本层时一致。
        return KittyProbe::Pass;
    };
    // 只有查询与传输两类命令会因介质不可用而失败；其余（显示、删除、动画等）
    // 本层不干预。`a` 的缺省值按上游语义是 `t`：kitty 规范里「查询可用传输介质」
    // 的示例本身就省略 `a`（`ESC_Gi=31,s=10,v=2,t=s;…`），按「无 `a` 即非探测」
    // 放行会让共享内存探测直达上游，由上游记一条 `erroneous kitty graphics response`。
    if !matches!(control.action, None | Some(b'q' | b't' | b'T')) {
        return KittyProbe::Pass;
    }
    // 上游在动作分流之前先判 id 与编号互斥：两者都给时上游回互斥错误，
    // 根本走不到介质判据。
    if control.image_id > 0 && control.image_number > 0 {
        return KittyProbe::Answer(
            control.error_response("EINVAL: image ID and number are mutually exclusive"),
        );
    }
    // 查询要求图像 id，缺省时上游先报 id 缺失（与介质无关）。但那条错误的应答
    // 没有图像 id 与编号，上游压根不编码它——客户端收不到任何字节。
    if control.action == Some(b'q') && control.image_id == 0 {
        return KittyProbe::Answer(None);
    }
    // 特性查询（a=q,e=<action>）：回显本实现对该动作实际支持的非默认键。
    // 不支持：索引色格式 f=8/16、N、放置像素偏移 X/Y；共享内存介质按平台能力。
    if control.action == Some(b'q') && control.feature_action.is_some() {
        return KittyProbe::Answer(control.feature_response(capabilities.shared_memory));
    }
    match control.medium {
        Medium::Direct => KittyProbe::Pass,
        Medium::SharedMemory => {
            if capabilities.shared_memory {
                KittyProbe::Pass
            } else {
                KittyProbe::Answer(control.error_response("EINVAL: unsupported medium"))
            }
        }
        Medium::File | Medium::TempFile => match decode_path(payload_bytes) {
            // 载荷不是合法 base64：上游在解析阶段就判整条命令无效，既不执行也
            // 不回应答。本层同样丢弃，且不留上游那两条协议错误日志。
            None => KittyProbe::Answer(None),
            Some(path) => match file_medium_verdict(&path, &control, &capabilities) {
                FileVerdict::Pass => KittyProbe::Pass,
                FileVerdict::Reject => {
                    KittyProbe::Answer(control.error_response("EINVAL: invalid data"))
                }
            },
        },
    }
}

/// 文件介质本层的判定结果。
enum FileVerdict {
    /// 本层不代答，交回上游处理。
    Pass,
    /// 本层代答，回上游同款的 `EINVAL: invalid data`。
    Reject,
}

/// 文件介质能否由本环境服务。
///
/// 上游的判据（`readFile`）依次是：文件必须能打开；路径不得是 `/proc`、`/sys`、
/// `/dev`（`/dev/shm` 除外）；临时文件介质还要求路径在临时目录内且名字含
/// `tty-graphics-protocol`；文件必须是普通文件；最后按 `S` 从文件里读**恰好**
/// 这么多字节，读不满即 `InvalidData`（`EINVAL: invalid data`）。
///
/// 本层只在**能确定上游会给出同一条错误**时才代答。临时文件介质的两条额外判据
/// 在上游是更具体的错误（「not in temp dir」/「not named correctly」），故本层先
/// 确认路径满足那两条；确认不了就交回上游，由上游给出它自己的那条错误。
///
/// 代答的直接动因是日志卫生：客户端的能力探测故意写一个 3 字节的临时文件，却把
/// **路径长度**当成了数据长度声明（上游按声明长度读，必然读不满），上游为此先记
/// 一条 `failed to read image file` 警告再回错误应答——那是协议探测噪声，不是缺陷。
fn file_medium_verdict(
    path: &str,
    control: &ControlData,
    capabilities: &MediaCapabilities<'_>,
) -> FileVerdict {
    // 打不开：上游在判临时文件之前就回 `InvalidData`。
    let Ok(metadata) = std::fs::metadata(path) else {
        return FileVerdict::Reject;
    };
    // 临时文件介质：上游的两条判据过了才读文件。本层只做确认式判断——确认满足时
    // 上游必然也满足（判据口径与上游一致，见 `is_serviceable_temp_file`）；判断
    // 不了时交回上游，让上游给出它自己的那条错误。
    if control.medium == Medium::TempFile && !is_serviceable_temp_file(path, capabilities) {
        return FileVerdict::Pass;
    }
    // 不是普通文件：上游回 `InvalidData`。
    if !metadata.is_file() {
        return FileVerdict::Reject;
    }
    // `S` 缺省时上游把整个文件读完，此时文件多长都能服务。
    if control.data_size > 0 {
        // `O`（偏移）是上游读文件的起点，故需要的长度是偏移加数据长度。
        let required = u64::from(control.data_size) + u64::from(control.offset);
        if metadata.len() < required {
            return FileVerdict::Reject;
        }
    }
    FileVerdict::Pass
}

/// 路径是否满足上游对临时文件的两条判据（在临时目录下 + 名字含标记）。
///
/// 上游的「在临时目录下」口径是 `isPathInTempDir`：`/tmp`、`/dev/shm`、配置的
/// 临时目录、以及配置目录的规范化形式，任一命中即可（配置目录可能是符号链接：
/// Android 上 `/data/data` 指向 `/data/user/0`）。上游比的是**打开后文件句柄的
/// 规范化路径**，名字判据也看那条路径；本层照抄——命中时上游必然也命中，两边对
/// 同一条探测给出同一条错误应答；判断不了时交回上游，由上游给出它自己的那条错误。
fn is_serviceable_temp_file(path: &str, capabilities: &MediaCapabilities<'_>) -> bool {
    let Ok(canonical_path) = std::fs::canonicalize(path) else {
        return false;
    };
    let Some(canonical_path) = canonical_path.to_str() else {
        return false;
    };
    if !canonical_path.contains("tty-graphics-protocol") {
        return false;
    }
    if is_path_in_dir("/tmp", canonical_path) || is_path_in_dir("/dev/shm", canonical_path) {
        return true;
    }
    // macOS 上 `/tmp` 是 `/private/tmp` 的符号链接，规范化路径落在那里。
    if cfg!(target_os = "macos") && is_path_in_dir("/private/tmp", canonical_path) {
        return true;
    }
    let Some(temp_dir) = capabilities.temp_dir.and_then(|dir| dir.to_str()) else {
        return false;
    };
    if is_path_in_dir(temp_dir, canonical_path) {
        return true;
    }
    // 配置的临时目录本身可能是符号链接，再比一次它的规范化形式。
    let Ok(canonical_dir) = std::fs::canonicalize(temp_dir) else {
        return false;
    };
    canonical_dir
        .to_str()
        .is_some_and(|canonical_dir| is_path_in_dir(canonical_dir, canonical_path))
}

/// 路径是否位于目录之下（口径与上游 `isPathInDir` 一致）。
fn is_path_in_dir(dir: &str, path: &str) -> bool {
    if dir.is_empty() || !path.starts_with(dir) {
        return false;
    }
    if path.len() == dir.len() || dir.ends_with('/') {
        return true;
    }
    path.as_bytes().get(dir.len()) == Some(&b'/')
}

/// 解出文件介质载荷里的路径：载荷是 base64 编码的路径字节。
///
/// kitty 用无填充的标准 base64 传输（`base64.RawStdEncoding`），彻底等：`BASE64`
/// 同时接受带填充与不带填充的输入。
fn decode_path(payload: &[u8]) -> Option<String> {
    let decoded = BASE64.decode(payload).ok()?;
    String::from_utf8(decoded).ok()
}

/// 传输介质（上游 `Transmission.Medium`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Medium {
    /// `d`：直接，载荷即图像数据。
    Direct,
    /// `f`：文件，载荷是 base64 编码的路径。
    File,
    /// `t`：临时文件，载荷是 base64 编码的路径。
    TempFile,
    /// `s`：共享内存，载荷是 base64 编码的段名。
    SharedMemory,
}

/// Kitty 控制数据里本层关心的键。
struct ControlData {
    /// `a`：动作（`q` 查询 / `t` 传输 / `T` 传输并显示）。缺省时上游按 `t` 处理。
    action: Option<u8>,
    /// `t`：传输介质（默认 `d` 直接）。
    medium: Medium,
    /// `i`：图像 id。
    image_id: u32,
    /// `I`：图像编号。
    image_number: u32,
    /// `p`：放置 id。
    placement_id: u32,
    /// `q`：静默（0 不静默 / 1 静默成功应答 / 2 连失败应答也不回）。
    quiet: u32,
    /// `S`：数据长度（字节）。文件介质下上游按它从文件里读恰好这么多字节。
    data_size: u32,
    /// `O`：文件内的起始偏移（字节）。
    offset: u32,
    /// `e`：特性查询的目标动作（kitty 0.50）。
    feature_action: Option<u8>,
    /// 全部单字节键值对（特性查询回显用）。
    pairs: Vec<(u8, u32)>,
}

/// 控制数据的解析状态（上游 `command.Parser` 的 `State`）。
#[derive(Clone, Copy)]
enum ParseState {
    /// 读键：读到 `=` 进值状态，读到 `;` 进载荷。
    Key,
    /// 忽略键：多字节键与键缓冲溢出都落在这里，此后的键值对全部被忽略。
    KeyIgnore,
    /// 读值：读到 `,` 回键状态，读到 `;` 进载荷。
    Value,
    /// 忽略值：值缓冲溢出落在这里；`,` 回忽略键状态，`;` 进载荷。
    ValueIgnore,
}

/// 上游控制数据缓冲的长度上限（11 字节：32 位整数加一位符号）。
const CONTROL_BUFFER_LIMIT: usize = 11;

/// 按上游 `command.Parser` 的口径解析 Kitty APC 段的内容。
///
/// 返回 `None` 表示上游会判这条命令无效：控制数据的结构或取值不合法时，上游
/// 整条丢弃且不回应答，本层 MUST NOT 代答——交回上游，行为与没有本层时一致。
///
/// 上游的解析口径（本层逐条照抄）：
/// - 键恰好一个字节才算数。键多于一个字节时上游转入「忽略态」，此后**所有**
///   键值对都被忽略（不只是那一对）：`a=q,bogus,t=s,i=6` 里键是 `bogus,t`
///   （上游在键状态里把 `,` 当普通字节收下），整条命令只剩 `a=q` 有效。
/// - 值恰好一个字节且不是数字时取其 ASCII 码；否则按十进制无符号整数解析，
///   解析失败即整条命令无效。
/// - 键或值超过 11 字节时上游的缓冲溢出，同样转入忽略态。
/// - `;` 落在键状态时上游丢弃这个键并开始收载荷；落在忽略态的键状态时被忽略，
///   载荷根本不开始，整条命令无效。
/// - 键在命令末尾没有收尾时整条命令无效；值在末尾收尾则照常解析。
///
/// 返回的载荷是 `;` 之后的部分（上游以 `;` 划分控制数据与载荷）。
fn parse_control_data(content: &[u8]) -> Option<(ControlData, &[u8])> {
    let mut control = ControlData {
        action: None,
        medium: Medium::Direct,
        image_id: 0,
        image_number: 0,
        placement_id: 0,
        quiet: 0,
        data_size: 0,
        offset: 0,
        feature_action: None,
        pairs: Vec::new(),
    };
    let mut state = ParseState::Key;
    let mut key = [0u8; CONTROL_BUFFER_LIMIT];
    let mut key_len = 0usize;
    let mut value = [0u8; CONTROL_BUFFER_LIMIT];
    let mut value_len = 0usize;
    let mut current_key = 0u8;
    let mut index = 0usize;
    while index < content.len() {
        let byte = content[index];
        index += 1;
        match state {
            ParseState::Key => match byte {
                b'=' => {
                    if key_len == 1 {
                        current_key = key[0];
                        state = ParseState::Value;
                    } else {
                        // 多字节键：整对被忽略，且此后的键值对都被忽略。
                        state = ParseState::ValueIgnore;
                    }
                    key_len = 0;
                }
                // `;` 落在键状态：上游丢弃这个键，余下是载荷。
                b';' => return Some((control, &content[index..])),
                _ => {
                    if key_len == CONTROL_BUFFER_LIMIT {
                        // 键缓冲溢出：上游转入忽略态。
                        state = ParseState::KeyIgnore;
                        key_len = 0;
                    } else {
                        key[key_len] = byte;
                        key_len += 1;
                    }
                }
            },
            ParseState::KeyIgnore => {
                if byte == b'=' {
                    state = ParseState::ValueIgnore;
                }
            }
            ParseState::Value => match byte {
                b',' => {
                    finish_value(&mut control, current_key, &value[..value_len])?;
                    value_len = 0;
                    state = ParseState::Key;
                }
                b';' => {
                    finish_value(&mut control, current_key, &value[..value_len])?;
                    return Some((control, &content[index..]));
                }
                _ => {
                    if value_len == CONTROL_BUFFER_LIMIT {
                        // 值缓冲溢出：整对被忽略，且此后的键值对都被忽略。
                        state = ParseState::ValueIgnore;
                        value_len = 0;
                    } else {
                        value[value_len] = byte;
                        value_len += 1;
                    }
                }
            },
            ParseState::ValueIgnore => match byte {
                b',' => state = ParseState::KeyIgnore,
                b';' => return Some((control, &content[index..])),
                _ => {}
            },
        }
    }
    match state {
        // 命令末尾仍停在键状态：上游判整条命令无效。
        ParseState::Key | ParseState::KeyIgnore => None,
        // 值在末尾收尾：上游照常解析它。
        ParseState::Value => {
            finish_value(&mut control, current_key, &value[..value_len])?;
            Some((control, &[]))
        }
        // 被忽略的那一对：上游照常收尾。
        ParseState::ValueIgnore => Some((control, &[])),
    }
}

/// 收尾一个键值对：按上游 `finishValue` 的口径取值并写入控制数据。
///
/// 取值失败即整条命令无效（上游在 `finishValue` 里把解析错误抛给调用方）。
fn finish_value(control: &mut ControlData, key: u8, value: &[u8]) -> Option<()> {
    let number = parse_value(value)?;
    control.pairs.push((key, number));
    match key {
        b'a' => control.action = Some(u8::try_from(number).ok()?),
        b't' => {
            control.medium = match u8::try_from(number).ok()? {
                b'd' => Medium::Direct,
                b'f' => Medium::File,
                b't' => Medium::TempFile,
                b's' => Medium::SharedMemory,
                _ => return None,
            }
        }
        b'i' => control.image_id = number,
        b'I' => control.image_number = number,
        b'p' => control.placement_id = number,
        b'q' => control.quiet = number,
        b'S' => control.data_size = number,
        b'O' => control.offset = number,
        b'e' => control.feature_action = Some(u8::try_from(number).ok()?),
        _ => {}
    }
    Some(())
}

/// 按上游 `finishValue` 的口径解析一个控制值。
///
/// 上游的规则：恰好一个字节且不是数字时取其 ASCII 码；否则按十进制无符号整数
/// 解析，解析失败（空值、非数字、越界）即整条命令无效。
fn parse_value(value: &[u8]) -> Option<u32> {
    if value.len() == 1 && !value[0].is_ascii_digit() {
        return Some(u32::from(value[0]));
    }
    if value.is_empty() {
        return None;
    }
    let mut number = 0u32;
    for &byte in value {
        if !byte.is_ascii_digit() {
            return None;
        }
        number = number
            .checked_mul(10)?
            .checked_add(u32::from(byte - b'0'))?;
    }
    Some(number)
}

impl ControlData {
    /// 特性查询应答：`i=<id>,e=<action>,<支持键>;OK`；未知动作不回 e。
    fn feature_response(&self, shared_memory: bool) -> Option<Vec<u8>> {
        if self.quiet >= 1 || self.image_id == 0 {
            return None;
        }
        let action = self.feature_action?;
        let known = matches!(
            action,
            b'a' | b'c' | b'd' | b'f' | b'p' | b'q' | b't' | b'T'
        );
        let mut response = Vec::with_capacity(64);
        response.extend_from_slice(b"\x1b_Gi=");
        response.extend_from_slice(self.image_id.to_string().as_bytes());
        if known {
            response.extend_from_slice(b",e=");
            response.push(action);
            for (key, value) in &self.pairs {
                let supported = match key {
                    b'a' | b'e' | b'i' | b'q' => false,
                    b'f' => !matches!(*value, 8 | 16),
                    b'N' | b'X' | b'Y' => false,
                    b't' => *value != u32::from(b's') || shared_memory,
                    b'c' | b'd' | b'h' | b'm' | b'n' | b'o' | b'p' | b'r' | b's' | b'v'
                    | b'w' | b'x' | b'y' | b'z' | b'C' | b'H' | b'I' | b'L' | b'O' | b'P'
                    | b'Q' | b'S' | b'U' | b'V' | b'W' | b'Z' => true,
                    _ => false,
                };
                if supported && *value != 0 {
                    response.push(b',');
                    response.push(*key);
                    response.push(b'=');
                    // 单字节非数字值按字符回显（t=d 等），其余十进制。
                    if matches!(key, b't' | b'd' | b'o') && *value < 128 {
                        response.push(*value as u8);
                    } else {
                        response.extend_from_slice(value.to_string().as_bytes());
                    }
                }
            }
        }
        response.extend_from_slice(b";OK\x1b\\");
        Some(response)
    }

    /// 按上游的应答格式生成错误应答；静默规则与上游一致。
    fn error_response(&self, message: &str) -> Option<Vec<u8>> {
        // 静默等级 ≥2 时连失败应答也不回。上游把除 0、1 之外的值一律当
        // 「不回包」（`0 => .no, 1 => .ok, else => .failures`），故 `q=3` 与
        // `q=2` 同样静默——只认 `q=2` 会让本层比上游多回一个错误应答。
        if self.quiet >= 2 {
            return None;
        }
        // 上游在没有图像 id 与图像编号时压根不编码应答。
        if self.image_id == 0 && self.image_number == 0 {
            return None;
        }
        let mut response = Vec::with_capacity(message.len() + 24);
        response.extend_from_slice(b"\x1b_G");
        let mut separated = false;
        if self.image_id > 0 {
            response.extend_from_slice(b"i=");
            response.extend_from_slice(self.image_id.to_string().as_bytes());
            separated = true;
        }
        if self.image_number > 0 {
            if separated {
                response.push(b',');
            }
            response.extend_from_slice(b"I=");
            response.extend_from_slice(self.image_number.to_string().as_bytes());
            separated = true;
        }
        if self.placement_id > 0 {
            if separated {
                response.push(b',');
            }
            response.extend_from_slice(b"p=");
            response.extend_from_slice(self.placement_id.to_string().as_bytes());
        }
        response.push(b';');
        response.extend_from_slice(message.as_bytes());
        response.extend_from_slice(b"\x1b\\");
        Some(response)
    }
}

#[cfg(test)]
mod tests;
