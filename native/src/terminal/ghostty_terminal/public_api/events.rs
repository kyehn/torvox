//! 回调事件收割：取走 VT 线程侧产生的剪贴板、通知与响铃事件。

use super::super::GhosttyTerminal;

impl GhosttyTerminal {
    /// 取走待回写 PTY 的应答字节块（VT 线程已产生、宿主尚未写回的部分）。
    pub fn drain_pty_write_responses(&self) -> Vec<Vec<u8>> {
        self.pty_write_responses.lock().drain(..).collect()
    }

    /// 取走一个待上报的剪贴板事件 `(选择器名, 文本)`；无事件时为 None。
    pub fn poll_clipboard_event(&self) -> Option<(String, String)> {
        self.clipboard_rx.try_recv().ok()
    }

    /// 取走全部待上报的 OSC 52 读取请求（选择器名，按序）。
    pub fn drain_clipboard_read_events(&self) -> Vec<String> {
        let mut selections = Vec::new();
        while let Ok(selection) = self.clipboard_read_rx.try_recv() {
            selections.push(selection);
        }
        selections
    }

    /// 取走一个待上报的桌面通知 `(标题, 正文)`；无事件时为 None。
    ///
    /// OSC 9 不带标题，故标题常为空串；OSC 777 的 `notify` 形式带标题。
    pub fn poll_notification_event(&self) -> Option<(String, String)> {
        self.notification_queue.pop()
    }

    /// 取走最近一次 OSC 9;4 进度上报；无待处理更新时为 None。
    pub fn poll_progress_event(&self) -> Option<super::super::ProgressUpdate> {
        self.progress_report.take()
    }

    /// 清除进度锁存并排入一条 Remove 上报（会话 reset 用）。
    pub(crate) fn clear_progress(&self) {
        self.progress_report.record(super::super::ProgressUpdate {
            state: super::super::ProgressState::Remove,
            progress: None,
        });
    }

    /// 取走待上报的 OSC 7501 程序状态全量快照；无变化时为 `None`，
    /// 空表表示状态已清除（须上报以撤下宿主指示点）。
    pub fn take_program_status_snapshot(&self) -> Option<Vec<crate::event::ProgramStatusRecord>> {
        self.program_status.take_snapshot()
    }

    /// 进程退出时失效 `working`/`blocked` 记录（`done`/`error` 保留）。
    pub(crate) fn expire_program_status_transient(&self) {
        self.program_status.expire_transient();
    }

    /// 会话重置时清除全部程序状态并排入空快照。
    pub(crate) fn clear_program_status(&self) {
        self.program_status.clear_all();
    }

    /// 取走响铃标志：自上次取走后终端收到过 BEL 返回 `true`，同时复位。
    /// 收割方每帧调用一次，取走即消费——重复取不会重放。
    pub(crate) fn take_bell(&self) -> bool {
        self.bell_flag
            .swap(false, std::sync::atomic::Ordering::AcqRel)
    }
}
