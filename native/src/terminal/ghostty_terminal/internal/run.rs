use std::sync::Arc;

/// 回滚每格字节估算：上游 Cell 约 8 字节，取一倍余量，使当前宽度下行数上限
/// 先触发，同时宽网格下的总格数仍被字节预算箍住。
const SCROLLBACK_BYTES_PER_CELL: usize = 16;

/// 当前列宽下的回滚字节预算：行数预算与字节预算取先到者，字节预算必须随 resize
/// 重算，否则变宽后仍按旧窄列宽算的预算会先触发，回滚行数被悄悄截短。
pub(super) fn scrollback_max_bytes(lines: u32, cols: u16) -> usize {
    (lines as usize)
        .saturating_mul(cols as usize)
        .saturating_mul(SCROLLBACK_BYTES_PER_CELL)
}

use super::super::notification_queue::NotificationQueue;
use super::{
    ANSI_PALETTE_INDICES, BatchState, COMMAND_BATCH_BUDGET, CommandOutcome, CommandState,
    KGP_STORAGE_LIMIT, MAX_CLIPBOARD_PAYLOAD_BYTES, MAX_COMMANDS_PER_BATCH, Ordering, Query,
    QueryContext, RenderExtractors, RunConfig, Terminal, VtEvent, synchronized_output_hold,
    try_send,
};

// ── 上游 VT 回调宿主 ─────────────────────────────────────────

/// 所有上游回调的宿主：持有各回调共享的接收端，与终端同生命周期。
///
/// 回调都在 VT 写入路径上同步执行：不得阻塞、不得 panic。
struct EffectHandlers {
    response_buffer: Arc<parking_lot::Mutex<std::collections::VecDeque<Vec<u8>>>>,
    clipboard_tx: flume::Sender<(String, String)>,
    notification_queue: Arc<NotificationQueue>,
    bell_flag: Arc<std::sync::atomic::AtomicBool>,
    progress_report: Arc<super::super::progress::ProgressReportState>,
    program_status: Arc<super::super::program_status::ProgramStatusState>,
    reset_generation: Arc<std::sync::atomic::AtomicU64>,
    cell_size_px: Arc<(std::sync::atomic::AtomicU32, std::sync::atomic::AtomicU32)>,
    color_scheme_dark: Arc<std::sync::atomic::AtomicBool>,
    render_hold: Arc<std::sync::atomic::AtomicBool>,
    sync_clipboard_read:
        Arc<parking_lot::Mutex<Option<std::sync::mpsc::SyncSender<Option<String>>>>>,
    clipboard_read_tx: flume::Sender<String>,
    truncation_log: crate::slow_log::CountedLogThrottle,
    drop_log: crate::slow_log::CountedLogThrottle,
    unsupported_mime_log: crate::slow_log::CountedLogThrottle,
    invalid_utf8_log: crate::slow_log::CountedLogThrottle,
}

impl libghostty_vt::effect::OnPtyWrite for EffectHandlers {
    /// 终端应答（DECRPM、DSR、DA 等）回写 PTY：只入队，由调用方在 flush 后收割。
    fn on_pty_write<'t>(&mut self, _terminal: &'t Terminal<'_>, data: &'t [u8]) {
        push_vt_response(&self.response_buffer, data.to_vec());
    }
}

/// VT 应答入队的唯一入口：源头封顶，丢最旧并限频告警。
///
/// 不封顶时，一整块洪泛输出（程序循环发 DSR）产生的应答会全部堆在内存里，直到
/// 下一帧才由宿主写回；下游写回队列本就有界且丢最旧，源头同口径只是让丢弃更早
/// 发生，省掉中间那几十 MB。
/// VT 应答缓冲字节预算：条数上限挡不住大应答（OSC 52 应答可达约
/// 1.4MiB），256 条即数百 MiB。字节与条数取先到者，丢最旧。
pub(super) const MAX_VT_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

pub(super) fn push_vt_response(
    buffer: &parking_lot::Mutex<std::collections::VecDeque<Vec<u8>>>,
    data: Vec<u8>,
) {
    static DROP_LOG: crate::slow_log::CountedLogThrottle =
        crate::slow_log::CountedLogThrottle::new();
    let mut guard = buffer.lock();
    let mut total_bytes: usize = guard.iter().map(Vec::len).sum();
    let mut dropped = 0u32;
    while guard.len() >= crate::terminal::pty::MAX_PENDING_VT_RESPONSES
        || total_bytes + data.len() > MAX_VT_RESPONSE_BYTES
    {
        let Some(evicted) = guard.pop_front() else {
            break;
        };
        total_bytes -= evicted.len();
        dropped += 1;
    }
    if dropped > 0
        && let Some(dropped_in_window) = DROP_LOG.record_events(dropped)
    {
        log::warn!(
            "ghostty_terminal: VT response buffer full, dropped {dropped_in_window} responses in window"
        );
    }
    guard.push_back(data);
}

impl libghostty_vt::effect::OnBell for EffectHandlers {
    /// 响铃只置无锁标志，收割方每帧取走复位；原子量恰好满足无阻塞要求。
    fn on_bell(&mut self, _terminal: &Terminal<'_>) {
        self.bell_flag.store(true, Ordering::Release);
    }
}

impl libghostty_vt::effect::OnProgressReport for EffectHandlers {
    /// OSC 9;4 进度：只保留最近值，宿主每帧取走；上游省略百分比的 set 视为不确定。
    fn on_progress_report<'t>(
        &mut self,
        _terminal: &'t Terminal<'_>,
        report: libghostty_vt::effect::ProgressReport<'t>,
    ) {
        // 非法状态由程序输出驱动，可逐字节洪泛：告警按窗口汇总。
        static PROGRESS_STATE_WARN: crate::slow_log::CountedLogThrottle =
            crate::slow_log::CountedLogThrottle::new();
        let Ok(reported) = report.state() else {
            if let Some(count) = PROGRESS_STATE_WARN.record() {
                log::warn!(
                    "ghostty_terminal: OSC 9;4 progress reported an unknown state ({count} in window)"
                );
            }
            return;
        };
        let state = match reported {
            libghostty_vt::effect::ProgressState::Remove => super::super::ProgressState::Remove,
            libghostty_vt::effect::ProgressState::Set => super::super::ProgressState::Set,
            libghostty_vt::effect::ProgressState::Error => super::super::ProgressState::Error,
            libghostty_vt::effect::ProgressState::Indeterminate => {
                super::super::ProgressState::Indeterminate
            }
            libghostty_vt::effect::ProgressState::Pause => super::super::ProgressState::Pause,
            _ => {
                if let Some(count) = PROGRESS_STATE_WARN.record() {
                    log::warn!(
                        "ghostty_terminal: OSC 9;4 progress state missing from this binding ({count} in window)"
                    );
                }
                return;
            }
        };
        // 上游已把百分比钳制到 0..=100；Remove/Indeterminate 不携带数值。
        let progress = match state {
            super::super::ProgressState::Remove | super::super::ProgressState::Indeterminate => {
                None
            }
            _ => report.progress(),
        };
        let update = super::super::ProgressUpdate { state, progress };
        self.progress_report.record(update);
    }
}

impl libghostty_vt::effect::OnClipboardWrite for EffectHandlers {
    fn on_clipboard_write<'t>(
        &mut self,
        _terminal: &'t Terminal<'_>,
        write: libghostty_vt::effect::ClipboardWrite<'t>,
    ) -> libghostty_vt::effect::Replied {
        // 选择器字母沿用 xterm 约定（Kotlin 侧原样透传）：c=剪贴板、p=主选区、s=次选区。
        let selection = match write.location() {
            libghostty_vt::effect::ClipboardLocation::Standard => "c",
            libghostty_vt::effect::ClipboardLocation::Primary => "p",
            libghostty_vt::effect::ClipboardLocation::Selection => "s",
        }
        .to_string();
        // 同一逻辑值可带多份 MIME 表示（OSC 5522）：纯文本剪贴板优先取精确的
        // `text/plain`，其次才接受其它 `text/*`。二进制表示（image/png 等）按
        // lossy 转码写进剪贴板只会把乱码交给用户，明确拒绝。
        let mut any_contents = false;
        let mut plain: Option<&[u8]> = None;
        let mut other_text: Option<&[u8]> = None;
        for content in write.contents() {
            any_contents = true;
            // 按主类型判定：`text/plain;charset=utf-8` 同样是纯文本，
            // 只认裸 `text/plain` 会让排在前面的 text/html 抢先。
            let main_type = content
                .mime
                .split(|byte| *byte == b';')
                .next()
                .unwrap_or(content.mime);
            let main_type = main_type.trim_ascii();
            if main_type.eq_ignore_ascii_case(b"text/plain") {
                plain = Some(content.data);
                break;
            }
            if other_text.is_none()
                && main_type.len() > 5
                && main_type[..5].eq_ignore_ascii_case(b"text/")
            {
                other_text = Some(content.data);
            }
        }
        let payload = match plain.or(other_text) {
            Some(data) => data,
            // 空 contents 表示清空目标剪贴板。
            None if !any_contents => &[],
            None => {
                warn_clipboard_unsupported_mime(&self.unsupported_mime_log);
                return write
                    .reply(Err(libghostty_vt::effect::ClipboardWriteError::Unsupported))
                    .finish();
            }
        };
        // OSC 52 的负载由被测程序任意大，而下游是 `String` 事件、事件队列与
        // Kotlin 侧剪贴板：一份几十 MB 的负载会一路复制到 UI 线程并撑爆内存。
        // 上限取「远超任何真实剪贴板内容、又不至于拖垮进程」的量级，并在
        // 截断时显式记录——静默截断只会让用户拿到半个剪贴板却不知为何。
        let (payload, truncated) = truncate_clipboard_payload(payload);
        // 非 UTF-8 字节按 lossy 写进剪贴板只会把乱码交给用户并覆盖原内容，
        // 明确按 InvalidData 拒绝，与二进制 MIME 同口径。
        if std::str::from_utf8(payload).is_err() {
            warn_clipboard_invalid_utf8(&self.invalid_utf8_log);
            return write
                .reply(Err(libghostty_vt::effect::ClipboardWriteError::InvalidData))
                .finish();
        }
        let text = String::from_utf8_lossy(payload).into_owned();
        if truncated {
            warn_payload_truncated(&self.truncation_log);
        }
        // 通道满（`bounded(16)`）且消费侧（渲染暂停时停调）跟不上时丢弃——
        // 阻塞 VT 线程更糟。丢则记日志并回 `Busy`，不静默。
        if self.clipboard_tx.try_send((selection, text)).is_err() {
            warn_clipboard_dropped(&self.drop_log);
            write
                .reply(Err(libghostty_vt::effect::ClipboardWriteError::Busy))
                .finish()
        } else {
            write.reply(Ok(())).finish()
        }
    }
}

impl libghostty_vt::effect::OnColorScheme for EffectHandlers {
    /// CSI ?996：按当前主题（合并后背景亮度）应答深/浅。
    fn on_color_scheme(
        &mut self,
        _terminal: &Terminal<'_>,
    ) -> Option<libghostty_vt::report::ColorScheme> {
        Some(if self.color_scheme_dark.load(Ordering::Acquire) {
            libghostty_vt::report::ColorScheme::Dark
        } else {
            libghostty_vt::report::ColorScheme::Light
        })
    }
}

impl libghostty_vt::effect::OnRenderHold for EffectHandlers {
    /// mode 2026 保持镜像：发布路径据此不发中间帧，超时释放仍由发布侧判定。
    fn on_render_hold(&mut self, _terminal: &Terminal<'_>, held: bool) {
        self.render_hold.store(held, Ordering::Release);
    }
}

impl libghostty_vt::effect::OnClipboardRead for EffectHandlers {
    /// OSC 5522 读：同步回调契约。登记单槽并经既有读请求通道请宿主答复，
    /// 有界等待 2s；超时/忙/宿主失败分别回 Busy/Busy/IoError，不阻塞无界。
    /// 只服务 text/plain（Android 纯文本剪贴板）；targets 列表只报 text/plain。
    fn on_clipboard_read<'t>(
        &mut self,
        _terminal: &'t Terminal<'_>,
        read: libghostty_vt::effect::ClipboardRead<'t>,
    ) -> libghostty_vt::effect::Replied {
        use libghostty_vt::effect::{ClipboardMime, ClipboardReadError, ClipboardReplyContent};
        let wants_text = read.mimes().any(|mime| {
            mime.split(|byte| *byte == b';')
                .next()
                .unwrap_or(mime)
                .trim_ascii()
                .eq_ignore_ascii_case(b"text/plain")
        });
        if read.list() && read.mimes().len() == 0 {
            let available = [ClipboardMime::new(b"text/plain")];
            return read
                .reply(Ok(&[]))
                .with_available_mimes(&available)
                .finish();
        }
        if !wants_text {
            return read.reply(Err(ClipboardReadError::Unsupported)).finish();
        }
        let (sender, receiver) = std::sync::mpsc::sync_channel::<Option<String>>(1);
        {
            let mut slot = self.sync_clipboard_read.lock();
            if slot.is_some() {
                return read.reply(Err(ClipboardReadError::Busy)).finish();
            }
            *slot = Some(sender);
        }
        let selection = match read.location() {
            libghostty_vt::effect::ClipboardLocation::Primary => "p",
            libghostty_vt::effect::ClipboardLocation::Selection => "s",
            _ => "c",
        };
        if self
            .clipboard_read_tx
            .try_send(selection.to_string())
            .is_err()
        {
            self.sync_clipboard_read.lock().take();
            return read.reply(Err(ClipboardReadError::Busy)).finish();
        }
        let answer = receiver.recv_timeout(std::time::Duration::from_secs(2));
        self.sync_clipboard_read.lock().take();
        match answer {
            Ok(Some(text)) => {
                let (payload, _truncated) = truncate_clipboard_payload(text.as_bytes());
                let contents = [ClipboardReplyContent::new(b"text/plain", payload)];
                let available = [ClipboardMime::new(b"text/plain")];
                read.reply(Ok(&contents))
                    .with_available_mimes(&available)
                    .finish()
            }
            Ok(None) => read.reply(Err(ClipboardReadError::IoError)).finish(),
            Err(_) => read.reply(Err(ClipboardReadError::Busy)).finish(),
        }
    }
}

impl libghostty_vt::effect::OnDesktopNotification for EffectHandlers {
    /// OSC 9 / OSC 777 负载是程序给出的原始字节（上游文档写明不保证 UTF-8），
    /// 按替换字符口径解码：保留可读内容，又不让一条通知带崩进程。
    /// 队列满时丢最旧的一条并限频告警，绝不阻塞 VT 线程。
    fn on_desktop_notification<'t>(
        &mut self,
        _terminal: &'t Terminal<'_>,
        notification: libghostty_vt::effect::DesktopNotification<'t>,
    ) {
        let title = String::from_utf8_lossy(notification.title()).into_owned();
        let body = String::from_utf8_lossy(notification.body()).into_owned();
        self.notification_queue.push((title, body));
    }
}

impl libghostty_vt::effect::OnProgramStatus for EffectHandlers {
    /// OSC 7501 程序状态：复制回调期字符串进记录集，快照由宿主收割。
    /// 未知状态/种类（新版上游）只记限频日志并丢弃，绝不 panic。
    fn on_program_status<'t>(
        &mut self,
        _terminal: &'t Terminal<'_>,
        report: libghostty_vt::effect::ProgramStatus<'t>,
    ) {
        use libghostty_vt::effect::{ProgramStatusKind, ProgramStatusState};
        static UNKNOWN_STATE_WARN: crate::slow_log::CountedLogThrottle =
            crate::slow_log::CountedLogThrottle::new();
        let state = match report.state() {
            Ok(ProgramStatusState::Idle) => "idle",
            Ok(ProgramStatusState::Working) => "working",
            Ok(ProgramStatusState::Done) => "done",
            Ok(ProgramStatusState::Blocked) => "blocked",
            Ok(ProgramStatusState::Error) => "error",
            Ok(ProgramStatusState::Clear) => "clear",
            _ => {
                if let Some(count) = UNKNOWN_STATE_WARN.record() {
                    log::warn!(
                        "ghostty_terminal: OSC 7501 unknown state dropped ({count} in window)"
                    );
                }
                return;
            }
        };
        let kind = match report.kind() {
            Ok(ProgramStatusKind::Permission) => Some("permission"),
            Ok(ProgramStatusKind::Question) => Some("question"),
            Ok(ProgramStatusKind::Auth) => Some("auth"),
            // None 与未知种类同口径：种类缺失不影响状态本身。
            _ => None,
        };
        self.program_status
            .record(super::super::program_status::ProgramStatusReport {
                state,
                kind,
                progress: report.progress(),
                id: String::from_utf8_lossy(report.id()).into_owned(),
                app: String::from_utf8_lossy(report.app()).into_owned(),
                title: String::from_utf8_lossy(report.title()).into_owned(),
                message: String::from_utf8_lossy(report.message()).into_owned(),
            });
    }
}

impl libghostty_vt::effect::OnSemanticPrompt for EffectHandlers {
    /// 新主提示符：上一条命令的 working/blocked 记录失效。
    /// 无条件注册（不随 OSC 133 开关）：7501 失效依赖提示符信号，
    /// 且本回调不改变任何显示行为。右/续行/次提示符不失效。
    fn on_semantic_prompt<'t>(
        &mut self,
        _terminal: &'t Terminal<'_>,
        report: libghostty_vt::effect::SemanticPrompt<'t>,
    ) {
        use libghostty_vt::effect::{PromptKind, SemanticPromptKind};
        if matches!(report.kind(), Ok(SemanticPromptKind::PromptStart))
            && matches!(report.prompt_kind(), Ok(PromptKind::Primary))
        {
            self.program_status.expire_transient();
        }
    }
}

impl libghostty_vt::effect::OnReset for EffectHandlers {
    /// RIS 全重置：程序状态与进度已被上游先行回调清除，这里再清一遍
    /// 兜底，并推进重置代数使 VT 线程失效搜索状态。
    fn on_reset(&mut self, _terminal: &Terminal<'_>) {
        self.program_status.clear_all();
        self.progress_report.record(super::super::ProgressUpdate {
            state: super::super::ProgressState::Remove,
            progress: None,
        });
        self.reset_generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    }
}

impl libghostty_vt::effect::OnSize for EffectHandlers {
    /// XTWINOPS 尺寸查询（CSI 14/16/18t）：行列取终端实时值，单元格像素取本层
    /// 回填的共享几何（Resize 填默认，SetCellPixelSize 填真实字形度量）。
    fn on_size(
        &mut self,
        terminal: &Terminal<'_>,
    ) -> Option<libghostty_vt::report::SizeReportSize> {
        let (Ok(rows), Ok(cols)) = (terminal.rows(), terminal.cols()) else {
            return None;
        };
        Some(libghostty_vt::report::SizeReportSize {
            rows,
            columns: cols,
            cell_width: self.cell_size_px.0.load(Ordering::Acquire),
            cell_height: self.cell_size_px.1.load(Ordering::Acquire),
        })
    }
}

// ── VT 线程主循环 ────────────────────────────────────────────

impl super::GhosttyTerminal {
    pub(crate) fn run(config: RunConfig) {
        let vt_ready = config.vt_ready.clone();
        // 把整个函数体包进 `catch_unwind`，任何意外的 FFI panic
        // （例如来自 Ghostty 的 C 代码）只记日志，不会静默杀掉线程。
        // 此处用 `AssertUnwindSafe` 是安全的，因为：
        // - Terminal 因内部 C 指针而是 `!UnwindSafe`，但其 Drop
        //   实现会在 unwind 时调用 `ghostty_terminal_free`。
        // - panic 后线程总是退出，不存在二次使用。
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Self::run_inner(config)));
        let startup_error = match result {
            Ok(Ok(())) => None,
            Ok(Err(error)) => {
                log::error!("ghostty_terminal: VT thread failed: {error}");
                Some(error)
            }
            Err(panic) => {
                let message = crate::panic_text(panic.as_ref());
                log::error!("ghostty_terminal: VT thread panicked: {message}");
                Some(format!("VT thread panicked: {message}"))
            }
        };
        if let Some(error) = startup_error {
            let _ = vt_ready.send(Err(error));
        }
    }

    /// 内层 run 循环（拆出来供 `catch_unwind` 调用）。
    pub(crate) fn run_inner(config: RunConfig) -> Result<(), String> {
        let mut terminal = Self::configure_terminal(&config)?;
        let mut query_context =
            QueryContext::new().map_err(|error| format!("key encoder unavailable: {error}"))?;

        // 逐帧渲染迭代器与其行缓存：与终端同生命周期，不逐帧新建。上游 `RenderState`
        // 跨帧持有上次快照状态，逐帧新建会使 `rows = 0` 初值把每次 `update` 判为
        // 「维度变化 → 全量重建」，行级脏标记恒为全脏（实测命中率 0%）。
        // 创建失败即终止 VT 线程：缺了它们既取不到网格也读不到光标，
        // 以「本帧返回空网格」延后只会在第一次渲染时静默降级。
        let mut extractors =
            RenderExtractors::new().ok_or_else(|| "render extractors unavailable".to_owned())?;
        // 测试构建：换成该终端实例自己的计数句柄，使并行用例互不污染。
        #[cfg(test)]
        {
            extractors.cache_stats = config.cache_stats.clone();
        }

        // 初始主题：libghostty-vt 不处理 OSC 10/11 默认色转义（默认值归内嵌方所有，
        // OSC 4 调色板覆盖由上游处理），故走原生 setter。否则终端会保留内置的
        // xterm 调色板，主题颜色永远进不到网格里。
        Self::apply_theme(&mut terminal, &config.theme.palette);

        let mut state = CommandState::new(&config.theme.palette);
        // 初始化全部成功后才向构造方握手；任一失败经 run 的返回值把具体原因
        // 发回构造方，绝不交出降级句柄。
        if config.vt_ready.send(Ok(())).is_err() {
            return Ok(());
        }
        // 查询通道是否仍在参与等待：通道断开后 `flume::Selector` 对它恒为就绪，
        // 继续监听会变成忙等（发送端随会话一起销毁）。
        let mut query_channel_open = true;

        'vt_loop: loop {
            // 回到等待即空闲：清掉忙标记。挂起判定看的是「有工作在途却久不返回」，
            // 故空闲等待期间必须为 0，否则空闲会话会被判成 VT 层挂起。
            config.vt_busy_since_nanos.store(0, Ordering::Release);
            // 本轮已从通道取出的查询：查询就绪时它已离开通道，必须一并处理。
            let mut taken_query = None;
            // 上轮预算外留下的查询已离开通道：不等待节拍，立即继续排空。
            let mut pending = if !query_context.pending_queries.is_empty() {
                None
            } else {
                match Self::wait_for_event(&config, query_channel_open) {
                    Err(flume::select::SelectError::Timeout) => None,
                    Ok(VtEvent::Command(Ok(command))) => Some(command),
                    Ok(VtEvent::Command(Err(_))) => break,
                    Ok(VtEvent::Query(Ok(query))) => {
                        taken_query = Some(query);
                        None
                    }
                    Ok(VtEvent::Query(Err(_))) => {
                        // 查询通道断开（会话销毁）：此后只等命令通道。
                        query_channel_open = false;
                        continue;
                    }
                }
            };
            // 有工作在途：记下起点。VT 线程若卡在这段里不再返回，起点停在原地，
            // 宿主据此判出「VT 层挂起」；线程回到等待时由循环顶部清零。
            config
                .vt_busy_since_nanos
                .store(crate::monotonic_nanos(), Ordering::Release);
            // 无命令就绪：要么节拍到点，要么有查询到达。命令与查询同属一条逻辑
            // 队列，故先取走已入队的命令——有命令就走命令批处理（批尾统一应答
            // 查询，查询因而能看到命令的效果），没有命令才直接应答查询。
            if pending.is_none() {
                pending = config.command_receiver.try_recv().ok();
            }
            if pending.is_none() {
                Self::respond_queries_and_publish(
                    &config,
                    taken_query,
                    &mut terminal,
                    &mut extractors,
                    &mut query_context,
                    &mut state,
                );
                continue;
            }
            // 整批命令处理完只做一次 cell-data 构建。poll_pty_output 每个渲染帧
            // 最多喂入 MAX_CHUNKS_PER_FRAME 条 Write 命令；若每条 Write 之后
            // 都重建整个网格（每次遍历 ~2444 次 Ghostty FFI 调用），SwiftShader
            // 上持续输出的渲染会被压到 ~6 fps——N 次构建里有 N−1 次在渲染线程
            // 看到之前就被覆盖了。中间状态有意合并——渲染线程只会消费最新状态。
            //
            // `grid_dirty` 仍由每条改动型命令就地置位（而非推迟到批尾）：
            // 同批到达的 TakeSnapshot 必须能观察到 FIFO 序上排在它之前的写入，
            // 并重建而不是提供陈旧缓存。
            let mut batch = BatchState::default();
            let mut batch_size = 0u64;
            let batch_started = std::time::Instant::now();
            'batch: while let Some(command) = pending.take() {
                batch_size += 1;
                match Self::apply_command(
                    command,
                    &config,
                    &mut terminal,
                    &mut extractors,
                    &mut state,
                    &mut batch,
                ) {
                    CommandOutcome::Continue => {}
                    CommandOutcome::EndBatch => break 'batch,
                    CommandOutcome::Terminate => {
                        // 线程就此退出：忙标记必须清零，否则宿主读到的是一个
                        // 永不前进的起点，把已结束的会话判成 VT 层挂起。
                        config.vt_busy_since_nanos.store(0, Ordering::Release);
                        break 'vt_loop;
                    }
                }
                // 批有两道界（见 `MAX_COMMANDS_PER_BATCH` 与 `COMMAND_BATCH_BUDGET`）：
                // 批尾是唯一的帧发布点与查询应答点，批若只等命令通道排空，持续输出
                // 下通道恒非空——帧与查询被无限期推迟：屏幕停在旧帧（剩余输出不可见），
                // 查询逐个超时。
                //
                // 判据放在取下一条命令之前：先取再断批会把那条已出队的命令丢在
                // 半路（命令随之消失，终端少了一段输出）。
                if batch_size >= MAX_COMMANDS_PER_BATCH
                    || batch_started.elapsed() >= COMMAND_BATCH_BUDGET
                {
                    break 'batch;
                }
                pending = config.command_receiver.try_recv().ok();
            }
            #[cfg(test)]
            config.batch_stats.record(batch_size);
            Self::finish_command_batch(
                &config,
                taken_query,
                &mut terminal,
                &mut extractors,
                &mut query_context,
                &mut state,
                &mut batch,
            );
        }
        Ok(())
    }

    /// 等待命令或查询就绪；超时返回 `Err`。
    ///
    /// 同时等待命令与查询：任一就绪即醒。查询必须即时应答——只按空闲节拍
    /// 轮转查询通道时，无命令在途的终端上每次查询都要等满一个节拍
    /// （`VT_IDLE_TICK_MS`），渲染线程的 kitty 放置查询每等满一节拍
    /// 就丢掉一帧（真机实测 ~54ms 的慢帧即此）。节拍只负责周期职责。
    fn wait_for_event(
        config: &RunConfig,
        query_channel_open: bool,
    ) -> Result<VtEvent, flume::select::SelectError> {
        let timeout = std::time::Duration::from_millis(super::super::types::VT_IDLE_TICK_MS);
        let selector = flume::Selector::new().recv(&config.command_receiver, VtEvent::Command);
        let selector = if query_channel_open {
            selector.recv(&config.query_receiver, VtEvent::Query)
        } else {
            selector
        };
        selector.wait_timeout(timeout)
    }

    /// 批尾：应答查询、补推积压的帧，最后释放 flush 应答。
    fn finish_command_batch<'term>(
        config: &RunConfig,
        taken_query: Option<Query>,
        terminal: &mut Terminal<'_>,
        extractors: &mut RenderExtractors<'term>,
        query_context: &mut QueryContext<'term>,
        state: &mut CommandState,
        batch: &mut BatchState,
    ) {
        // 整批处理完后排空待处理查询，让它们看到完全更新后的终端状态。
        // 本轮等待时已取出的那条查询（`taken_query`）也在这里一并应答：
        // 它已离开通道，不带上就会被丢弃、查询方只能等到超时。
        Self::respond_queries_and_publish(
            config,
            taken_query,
            terminal,
            extractors,
            query_context,
            state,
        );
        // flush 应答只在上面的构建之后释放，保持 `flush()` 原有的
        // 逐命令顺序保证。
        for ack in batch.acks.drain(..) {
            try_send(&ack, (), "command channel send failed");
        }
    }

    /// 应答查询并补推积压的帧。空闲节拍与批尾共用：两者都先排空查询，
    /// 查询内安装选区视同 `Command::SetSelection` 失效行缓存，再按
    /// `cell_data_dirty` 决定是否构建一帧。
    fn respond_queries_and_publish<'term>(
        config: &RunConfig,
        taken_query: Option<Query>,
        terminal: &mut Terminal<'_>,
        extractors: &mut RenderExtractors<'term>,
        query_context: &mut QueryContext<'term>,
        state: &mut CommandState,
    ) {
        let selection_installed = Self::drain_queries(
            &config.query_receiver,
            taken_query,
            terminal,
            state,
            extractors,
            query_context,
            &config.reset_generation,
        );
        if selection_installed {
            state.last_cell_data_push = None;
            state.grid_dirty = true;
            extractors.invalidate_row_cache();
            state.cell_data_dirty = true;
        }
        if state.cell_data_dirty {
            Self::publish_cell_data(config, terminal, extractors, state);
        }
    }

    /// 构建并推送一帧 CellData（自动推送路径）。
    ///
    /// 同步更新（模式 2026）保持中不发布中间帧：渲染线程继续显示进入保持前
    /// 的那一帧，ESU 的写入重新置脏并在批尾发布最终帧。
    ///
    /// 帧是全量快照，后到的覆盖先到的：这里不因「上一帧尚未被取走」而跳过构建——
    /// 跳过后最新状态会滞留到下一批甚至下一次节拍才送达，渲染线程先取到的仍是
    /// 旧帧。抽取成本由「每批至多构建一帧」约束，而不是由丢弃最新帧约束。
    fn publish_cell_data<'alloc>(
        config: &RunConfig,
        terminal: &mut Terminal<'_>,
        extractors: &mut RenderExtractors<'alloc>,
        state: &mut CommandState,
    ) {
        if synchronized_output_hold(
            terminal,
            &mut state.synchronized_output_held_since,
            &config.render_hold,
        ) {
            return;
        }
        Self::refresh_cell_data(
            config,
            terminal,
            state.default_foreground,
            state.default_background,
            &mut state.last_cell_data_push,
            extractors,
        );
        state.cell_data_dirty = false;
    }

    /// 安装上游 VT 回调宿主。
    ///
    /// libghostty-vt 0.2.1 起回调改为「注册一个宿主类型 + 逐项登记 trait」，
    /// 宿主与终端同生命周期。所有回调都在 VT 写入路径上同步执行，不得阻塞、
    /// 不得 panic（上游 trampoline 不在 unwind 边界内，panic 会带走整个进程）。
    fn install_effects(
        terminal: &mut Terminal<'_>,
        config: &RunConfig,
    ) -> Result<(), libghostty_vt::Error> {
        let effects = terminal.register_effects(EffectHandlers {
            response_buffer: Arc::clone(&config.response_buffer),
            clipboard_tx: config.clipboard_tx.clone(),
            notification_queue: Arc::clone(&config.notification_queue),
            bell_flag: Arc::clone(&config.bell_flag),
            progress_report: Arc::clone(&config.progress_report),
            program_status: Arc::clone(&config.program_status),
            reset_generation: Arc::clone(&config.reset_generation),
            cell_size_px: Arc::clone(&config.cell_size_px),
            color_scheme_dark: Arc::clone(&config.color_scheme_dark),
            render_hold: Arc::clone(&config.render_hold),
            sync_clipboard_read: Arc::clone(&config.sync_clipboard_read),
            clipboard_read_tx: config.clipboard_read_tx.clone(),
            // 两类诊断各持一把带计数的闸门：它们是不同的事（负载被截断、写入被丢弃），
            // 共用一把会让先到的诊断吞掉后到的次数。两者都在可被程序洪泛的路径上，
            // 逐条告警会把 logcat 刷满，而窗口内发生了多少次正是排障要的形状。
            truncation_log: crate::slow_log::CountedLogThrottle::new(),
            drop_log: crate::slow_log::CountedLogThrottle::new(),
            unsupported_mime_log: crate::slow_log::CountedLogThrottle::new(),
            invalid_utf8_log: crate::slow_log::CountedLogThrottle::new(),
        })?;
        // 链式登记：任一项失败即整体失败，宿主本身仍留在终端里，
        // 已登记的回调照常工作（与逐项注册时代语义一致）。
        effects
            .with_on_pty_write()?
            .with_on_bell()?
            .with_on_progress_report()?
            .with_on_clipboard_write()?
            .with_on_desktop_notification()?
            .with_on_program_status()?
            .with_on_semantic_prompt()?
            .with_on_reset()?
            .with_on_size()?
            .with_on_color_scheme()?
            .with_on_render_hold()?
            .with_on_clipboard_read()?;
        Ok(())
    }

    /// 创建上游终端实例并注册应答回调：回滚上限、Kitty 介质、PTY 回写、
    /// OSC 52 写回、OSC 9/777 通知与 XTWINOPS 尺寸。
    ///
    /// 返回 `Err` 表示终端实例或关键配置失败：调用方据此退出 VT 线程，构造方
    /// 收到具体原因并返回错误，不交出缺少预算或回调的降级句柄。
    pub(crate) fn configure_terminal(config: &RunConfig) -> Result<Terminal<'_>, String> {
        let mut terminal = Terminal::new(config.cols, config.rows)
            .map_err(|error| format!("Terminal::new failed: {error}"))?;
        // 回滚内存同时受字节预算与行数预算约束（上游取先到者）。默认字节预算
        // （10 000 字节，按页向上取整）会先于行数触发，把回滚拦腰截断；完全不设
        // 预算又让宽网格下的总格数无上限。按「行数 × 当前列数 × 每格估算」给预算：
        // 当前宽度下行数是有效上限，网格变宽后字节预算先行，总格数始终有界。
        let scrollback_bytes = scrollback_max_bytes(config.scrollback_lines, config.cols);
        terminal
            .set_scrollback_max_bytes(Some(scrollback_bytes))
            .map_err(|error| format!("set_scrollback_max_bytes failed: {error}"))?;
        terminal
            .set_scrollback_max_lines(Some(config.scrollback_lines as usize))
            .map_err(|error| format!("set_scrollback_max_lines failed: {error}"))?;
        // 初始化 Kitty Graphics Protocol（KGP）支持
        terminal
            .set_kitty_image_storage_limit(Some(KGP_STORAGE_LIMIT))
            .map_err(|error| format!("set_kitty_image_storage_limit failed: {error}"))?;
        // 默认仅启用 direct 介质；kitten icat / yazi 等客户端会使用 file / shared memory /
        // temp file 介质传输大图，不启用会导致 "EINVAL: unsupported medium"，图像无法显示。
        terminal
            .allow_kitty_image_from_file(true)
            .map_err(|error| format!("allow_kitty_image_from_file failed: {error}"))?;
        terminal
            .allow_kitty_image_from_shared_mem(true)
            .map_err(|error| format!("allow_kitty_image_from_shared_mem failed: {error}"))?;
        terminal
            .set_kitty_image_temp_file_dir(config.kitty_temp_dir.as_deref())
            .map_err(|error| format!("set_kitty_image_temp_file_dir failed: {error}"))?;
        // 应答回写、剪贴板、通知、响铃与 XTWINOPS 尺寸全部走同一个回调宿主。
        Self::install_effects(&mut terminal, config)
            .map_err(|error| format!("effect handler registration failed: {error}"))?;
        Ok(terminal)
    }

    /// 用原生主题 API 设置默认背景/前景色与 16 色 ANSI 调色板。
    /// libghostty-vt 不处理 OSC 10/11 默认色转义（默认值归内嵌方所有，
    /// OSC 4 调色板覆盖由上游处理），故内嵌方必须直接推送主题色；
    /// 否则终端会保留内置的 xterm 调色板。
    pub(crate) fn apply_theme(
        terminal: &mut libghostty_vt::terminal::Terminal<'_>,
        palette: &crate::terminal::theme::Palette,
    ) {
        if terminal
            .set_default_bg_color(Some(palette.background))
            .is_err()
        {
            log::error!("ghostty_terminal: apply_theme failed to set background color");
        }
        if terminal
            .set_default_fg_color(Some(palette.foreground))
            .is_err()
        {
            log::error!("ghostty_terminal: apply_theme failed to set foreground color");
        }
        // 光标色也是 OSC 12 查询的应答来源：不推会让 `printf '\e]12;?\a'`
        // 拿到内建默认色而非主题色，程序按错的底色决定光标对比度。
        if terminal
            .set_default_cursor_color(Some(palette.cursor))
            .is_err()
        {
            log::error!("ghostty_terminal: apply_theme failed to set cursor color");
        }
        match terminal.default_color_palette() {
            Ok(mut colors) => {
                for (index, color) in ANSI_PALETTE_INDICES.iter().zip(palette.ansi.iter()) {
                    colors.set(*index, *color);
                }
                if terminal.set_default_color_palette(Some(colors)).is_err() {
                    log::error!("ghostty_terminal: apply_theme failed to set ANSI palette");
                }
            }
            Err(error) => {
                log::error!("ghostty_terminal: apply_theme failed to read ANSI palette: {error}");
            }
        }
    }

    /// 把 `StyleColor` 解析到终端**生效的** 256 色调色板（默认色加上 OSC 4
    /// 覆盖）；未设置或读不到时回退到 `default`。取代了历史上的静态
    /// 16 色表 + xterm 公式，后者会静默忽略 OSC 4 改色。
    pub(crate) fn resolve_style_color(
        terminal: &Terminal<'_>,
        color: libghostty_vt::style::StyleColor,
        default: [f32; 4],
    ) -> [f32; 4] {
        match color {
            libghostty_vt::style::StyleColor::Rgb(rgb) => Self::color_to_float(rgb),
            libghostty_vt::style::StyleColor::Palette(idx) => terminal
                .color_palette()
                .map_or(default, |palette| Self::color_to_float(palette.get(idx))),
            libghostty_vt::style::StyleColor::None => default,
        }
    }

    pub(crate) fn color_to_float(color: libghostty_vt::color::Rgb) -> [f32; 4] {
        [
            Self::byte_to_float(color.r),
            Self::byte_to_float(color.g),
            Self::byte_to_float(color.b),
            1.0,
        ]
    }

    pub(crate) fn byte_to_float(value: u8) -> f32 {
        f32::from(value) / 255.0
    }
}

/// 记一次 OSC 52 负载截断；闸门放行时输出窗口内累计的截断次数，返回该次数。
///
/// 返回 `None` 表示本次被限频压住：次数仍攒在闸门里，下次放行时一并交出——
/// 限频吞掉的是条数，不是次数。
pub(super) fn warn_payload_truncated(
    truncation_log: &crate::slow_log::CountedLogThrottle,
) -> Option<u32> {
    let count = truncation_log.record()?;
    log::warn!(
        "OSC 52 clipboard payload truncated to {MAX_CLIPBOARD_PAYLOAD_BYTES} bytes; \
         truncated {count} payloads in window"
    );
    Some(count)
}

/// 记一次剪贴板写入被拒（没有任何文本 MIME 表示）；闸门放行时输出窗口内累计的次数。
pub(super) fn warn_clipboard_unsupported_mime(
    unsupported_log: &crate::slow_log::CountedLogThrottle,
) -> Option<u32> {
    let count = unsupported_log.record()?;
    log::warn!(
        "clipboard write rejected: no text MIME representation; rejected {count} writes in window"
    );
    Some(count)
}

/// 记一次剪贴板写入因非 UTF-8 文本被拒；闸门放行时输出窗口内累计的次数。
pub(super) fn warn_clipboard_invalid_utf8(
    invalid_log: &crate::slow_log::CountedLogThrottle,
) -> Option<u32> {
    let count = invalid_log.record()?;
    log::warn!(
        "clipboard write rejected: text payload is not valid UTF-8; rejected {count} writes in window"
    );
    Some(count)
}

/// 记一次 OSC 52 写入被丢弃（消费侧跟不上）；闸门放行时输出窗口内累计的丢弃次数，
/// 返回该次数。
///
/// 返回 `None` 表示本次被限频压住：次数仍攒在闸门里，下次放行时一并交出。
pub(super) fn warn_clipboard_dropped(
    drop_log: &crate::slow_log::CountedLogThrottle,
) -> Option<u32> {
    let count = drop_log.record()?;
    log::warn!("OSC 52 clipboard dropped: channel full; dropped {count} writes in window");
    Some(count)
}

/// OSC 52 负载截断：定义在终端层，写入方向（终端 → 宿主）与读取方向
/// （宿主 → 远端）共用同一份上限与同一个字符边界切点。
pub(super) use crate::terminal::truncate_clipboard_payload;

#[cfg(test)]
mod tests {
    use super::super::dispatch::MAX_QUERIES_PER_DRAIN;
    use super::super::{CommandState, GhosttyTerminal, Query, QueryContext, RenderExtractors};
    use super::push_vt_response;
    use libghostty_vt::Terminal;
    use parking_lot::Mutex;
    use std::collections::VecDeque;

    /// 查询排空必须有单批预算：积压超过预算时只处理前一批，余下留给下一轮循环，
    /// 不能把 VT 线程卡在逐条扫描整屏的查询里。
    #[test]
    fn query_drain_respects_per_batch_budget() {
        let (tx, rx) = flume::bounded::<Query>(MAX_QUERIES_PER_DRAIN + 5);
        let mut replies = Vec::new();
        for _ in 0..(MAX_QUERIES_PER_DRAIN + 5) {
            let (reply_tx, reply_rx) = flume::bounded(1);
            replies.push(reply_rx);
            tx.try_send(Query::Rows(reply_tx)).expect("查询入队");
        }
        drop(tx);
        let mut terminal = Terminal::new(10, 3).expect("终端创建");
        let mut state = CommandState::new(&crate::terminal::theme::all()[0].palette);
        let mut extractors = RenderExtractors::new().expect("抽取器创建");
        let mut query_context = QueryContext::new().expect("查询上下文创建");
        let reset_generation = std::sync::atomic::AtomicU64::new(0);
        GhosttyTerminal::drain_queries(
            &rx,
            None,
            &mut terminal,
            &mut state,
            &mut extractors,
            &mut query_context,
            &reset_generation,
        );
        assert_eq!(rx.len(), 5, "单批只应处理预算内的查询");
        GhosttyTerminal::drain_queries(
            &rx,
            None,
            &mut terminal,
            &mut state,
            &mut extractors,
            &mut query_context,
            &reset_generation,
        );
        assert!(rx.is_empty(), "下一批处理剩余查询");
    }

    /// 源头封顶必须丢最旧、保留最新：上游洪泛输出时中间缓冲不得无限增长。
    #[test]
    fn response_buffer_drops_oldest_at_cap() {
        let buffer = Mutex::new(VecDeque::new());
        let cap = crate::terminal::pty::MAX_PENDING_VT_RESPONSES;
        for index in 0..(cap + 3) {
            push_vt_response(&buffer, vec![index as u8]);
        }
        let guard = buffer.lock();
        assert_eq!(guard.len(), cap);
        assert_eq!(guard.front(), Some(&vec![3]));
        assert_eq!(guard.back(), Some(&vec![(cap + 2) as u8]));
    }

    /// 字节预算：大应答（OSC 52 量级）不得靠条数上限堆到数百 MiB。
    #[test]
    fn response_buffer_drops_oldest_at_byte_budget() {
        let buffer = Mutex::new(VecDeque::new());
        for _ in 0..8 {
            push_vt_response(&buffer, vec![0u8; 1024 * 1024]);
        }
        let guard = buffer.lock();
        let total: usize = guard.iter().map(Vec::len).sum();
        assert!(
            total <= super::MAX_VT_RESPONSE_BYTES,
            "应答缓冲字节数 {total} 超预算"
        );
        assert_eq!(guard.len(), 4, "8 条 1MiB 应答在 4MiB 预算下只留 4 条");
    }
}
