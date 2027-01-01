//! 命令下发：把 VT 写入与状态变更经命令通道交给 VT 线程执行。

use std::sync::atomic::Ordering;

use super::super::GhosttyTerminal;
use super::super::commands::{Command, ViewportTarget};
use super::super::types::CursorStyle;
use super::sanitize_vt_input;

/// 单条 `Command::Write` 的字节上限：命令通道字节上界 = 容量 × 分片，
/// 不被单块大载荷撑爆。`vt_write` 与 PTY 输出路径共用同一分片判据。
const WRITE_CHUNK_BYTES: usize = 64 * 1024;

/// 切出首个分片与余下部分；空输入切出空分片（调用方仍发一条空写，
/// 与分片前的行为一致）。
fn write_chunk(data: &[u8]) -> (&[u8], &[u8]) {
    data.split_at(data.len().min(WRITE_CHUNK_BYTES))
}

impl GhosttyTerminal {
    /// 命令入队失败时的统一告警。
    ///
    /// 命令通道有界（容量见 [`COMMAND_CHANNEL_CAPACITY`]），VT 线程忙于长命令时
    /// 入队会失败。这是真实异常——被丢弃的命令不会重放——但逐次告警会把 logcat
    /// 刷成洪水（实测一次输出高峰刷出两万余行，淹没其余诊断），故按 500ms 窗口
    /// 限频，并带上窗口内累计丢弃次数：限频吞掉的是条数，不是次数。
    pub(super) fn warn_command_dropped(
        &self,
        operation: &str,
        error: &flume::TrySendError<Command>,
    ) {
        if let Some(count) = self.cmd_drop_log.record_events(1) {
            log::warn!(
                "ghostty_terminal: 命令通道已满，丢弃 {count} 次命令（最近一次 {operation}: {error}）"
            );
        }
    }

    /// 把字节送入 VT 解析：先做输入清洗，再分片直透（不追加闭合序列）。
    pub fn vt_write(&mut self, data: &[u8]) {
        let sanitized = sanitize_vt_input(data);
        // 64KiB 分片直透：单条命令不设上限时，一块大输入独占命令通道
        // 字节预算且 VT 线程单批处理时长无界；分片后通道上界 =
        // 容量 × 分片（与 PTY 输出路径同口径）。上游解析器在同一
        // Terminal 对象上跨调用保持状态，输入过滤器的 carry 拼回
        // 跨分片序列，此处不得追加 ST/SGR 提前闭合（会截断合法跨块
        // OSC 并洗掉颜色）。用 try_send：VT 线程卡住时不得无限期
        // 阻塞调用方（与 pty_write 同策略）；中途入队失败则余下
        // 分片一并丢弃并告警一次，不留半截序列继续入队。
        let mut rest = sanitized.as_slice();
        loop {
            let (chunk, tail) = write_chunk(rest);
            if let Err(error) = self.cmd_tx.try_send(Command::Write(chunk.to_vec())) {
                self.warn_command_dropped("vt_write", &error);
                break;
            }
            if tail.is_empty() {
                break;
            }
            rest = tail;
        }
    }

    /// 投递 PTY 输出载荷；通道满时原样交还调用方重试。
    ///
    /// 载荷必须直透上游：LF 只下移不回列（程序关闭 OPOST/切 raw 时的语义）与
    /// OSC/APC/DCS 载荷内的字节由 libghostty 按终端模式解析。会话路径 MUST 用它
    /// 而非 [`Self::try_pty_write`]，重试时原样入队，不得再次改写。
    pub fn resend_pty_write(&mut self, buffer: Vec<u8>) -> Result<(), Vec<u8>> {
        let mut rest = buffer.as_slice();
        while !rest.is_empty() {
            let (chunk, tail) = write_chunk(rest);
            match self.cmd_tx.try_send(Command::Write(chunk.to_vec())) {
                Ok(()) => rest = tail,
                Err(flume::TrySendError::Full(Command::Write(_))) => {
                    return Err(rest.to_vec());
                }
                Err(flume::TrySendError::Full(_)) => {
                    log::error!(
                        "ghostty_terminal: pty_write: 命令通道已满，未知消息类型，按断开处理"
                    );
                    return Ok(());
                }
                Err(flume::TrySendError::Disconnected(_)) => {
                    log::error!("ghostty_terminal: pty_write: VT command channel disconnected");
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// 入队一段 PTY 输出；通道满时把**原始载荷**原样交还给调用方。
    ///
    /// 这是 PTY → VT 链路的背压点。调用方（会话的输出收割）把交还的块留到下一帧
    /// 重试，并停止继续从 PTY 通道取数据——有界通道逐级向上游传递压力，子进程最终
    /// 因 PTY 缓冲写满而阻塞。绝不丢字节：终端状态与 PTY 流必须逐字节一致，
    /// 丢一块就是屏幕内容与真实输出永久分叉（旧实现如此，且每丢一块刷一行日志）。
    ///
    /// 不做任何字节改写：内核 ONLCR 已把普通输出的 LF 展开为 CRLF；程序关闭
    /// OPOST/切 raw 时 LF 要保留「只下移不回列」语义，模式 20（LNM）由上游按
    /// 终端状态处理。OSC/APC/DCS 载荷内的 LF、NUL 同样是载荷字节，提前改写会
    /// 破坏协议内容。
    ///
    /// 返回 `Ok(())` 表示已被 VT 线程接收（或通道已断开，重试无意义）。
    pub fn try_pty_write(&mut self, data: &[u8]) -> Result<(), Vec<u8>> {
        self.resend_pty_write(data.to_vec())
    }

    /// 写入 PTY 输出（无重试槽的调用方）。
    ///
    /// 会话路径 MUST 用 [`Self::try_pty_write`] 把未送达的块留待下一帧重试；本方法
    /// 供测试与一次性馈入使用，通道满时按窗口累计告警后丢弃——逐次告警会在输出
    /// 高峰刷出数万行（见 `logcat-hygiene`）。
    pub fn pty_write(&mut self, data: &[u8]) {
        if self.try_pty_write(data).is_err()
            && let Some(count) = self.cmd_drop_log.record_events(1)
        {
            log::warn!(
                "ghostty_terminal: 命令通道已满，丢弃 {count} 次 pty_write（调用方未提供重试槽）"
            );
        }
    }

    /// 换主题，主题原样下发（无 `colors.properties` 覆盖）。
    pub fn set_theme(&self, theme: &'static crate::terminal::theme::Theme) {
        self.set_theme_palette(theme.name, theme.palette.clone());
    }

    /// 下发**已合并**的调色板。
    ///
    /// 合并（主题 + `colors.properties` 覆盖）在下发前完成：命令只携带一份调色板，
    /// 终端默认色、ANSI 调色板、光标色与搜索高亮色都从它取，不存在第二份颜色副本。
    pub fn set_theme_palette(&self, name: &'static str, palette: crate::terminal::theme::Palette) {
        // try_send：与 resize 同非阻塞策略。
        if let Err(error) = self.cmd_tx.try_send(Command::SetTheme { name, palette }) {
            self.warn_command_dropped("set_theme", &error);
        }
    }

    /// 设置默认光标样式（`termux.properties` 的 `terminal-cursor-style`）。
    ///
    /// 只是默认值：程序用 DECSCUSR 指定过样式时以程序为准。
    pub fn set_cursor_style(&self, style: CursorStyle) {
        if let Err(error) = self.cmd_tx.try_send(Command::SetCursorStyle(style)) {
            self.warn_command_dropped("set_cursor_style", &error);
        }
    }

    /// 下发视口滚动命令。成功返回 true。
    ///
    /// 每次下发分配一个请求序号（进程级单调递增）：VT 处理命令后把序号随帧回传，
    /// 渲染侧据此判断收到的帧是否早于在途的滚动命令——在途期间到达的旧视口帧
    /// 不得呈现（旧视口配新余量会让内容先上跳半行再下跳整行）。
    pub fn scroll_viewport(&self, target: ViewportTarget) -> bool {
        let request_id = super::super::commands::next_scroll_request_id();
        if let Err(error) = self
            .cmd_tx
            .try_send(Command::ScrollViewport { target, request_id })
        {
            self.warn_command_dropped("scroll_viewport", &error);
            return false;
        }
        // 只在确认送达后推进「最新请求序号」：未送达的序号不得让渲染侧把
        // 后续的帧判成陈旧（那会让滚动后的帧永远不被呈现）。
        self.latest_scroll_request_id
            .store(request_id, Ordering::Release);
        true
    }

    /// 最近一次**已送达**的滚动请求序号（0 = 从未下发过滚动命令）。
    ///
    /// 渲染侧拿它与帧携带的「VT 已处理的最后一个序号」比较：帧的序号更小即
    /// 说明该帧早于在途的滚动命令。
    pub fn latest_scroll_request_id(&self) -> u64 {
        self.latest_scroll_request_id.load(Ordering::Acquire)
    }

    /// VT 线程接受 resize 命令时为 true。为 false 表示网格**未**缩放（调用方的
    /// `pty.resize` 可能已更新 PTY）；调用方不得缓存新尺寸，以便下次 resize 事件重试。
    pub fn resize(&mut self, rows: u32, cols: u32) -> bool {
        // 用 try_send 而非 send：VT 线程卡住时不得阻塞调用方（switchSession 在此调用
        // 期间持有 Kotlin sessionLock）。注意：被丢弃的 resize **不会重放**——PTY/网格
        // 保持旧尺寸直到下次 resize 事件（输入法变化、旋转、设置变更、切换会话）。
        if let Err(error) = self.cmd_tx.try_send(Command::Resize { rows, cols }) {
            self.warn_command_dropped("resize", &error);
            return false;
        }
        true
    }

    /// 上一次入队的 resize 是否在 VT 线程上真的失败过（网格仍是旧尺寸）。
    /// 调用方据此让下一次 resize 事件重试，而非按「尺寸未变」短路。
    pub fn resize_failed(&self) -> bool {
        self.resize_failed.load(Ordering::Acquire)
    }

    /// 测试钩子：直接置位/清除 [`Self::resize_failed`]。
    pub fn set_resize_failed_for_test(&self, failed: bool) {
        self.resize_failed.store(failed, Ordering::Release);
    }

    /// 更新单元格像素尺寸：Kitty 图像几何与鼠标像素映射依赖它。
    /// 返回命令是否成功入队；失败时调用方不得把新尺寸视为已同步。
    pub fn set_cell_pixel_size(&self, cell_width: u32, cell_height: u32) -> bool {
        if let Err(error) = self.cmd_tx.try_send(Command::SetCellPixelSize {
            cell_width,
            cell_height,
        }) {
            self.warn_command_dropped("set_cell_pixel_size", &error);
            return false;
        }
        true
    }

    /// 请求 RIS 全重置：恢复初始状态并清空回滚。
    pub fn reset(&self) {
        if let Err(error) = self.cmd_tx.try_send(Command::Reset) {
            self.warn_command_dropped("reset", &error);
        }
    }

    /// 请求按当前状态重推一帧 CellData，不作任何状态改变。内容去重对显式请求不适用，
    /// 故去重基线在 VT 线程上被失效，帧必定到达（邮箱只留最新帧，重推覆盖旧帧）。
    pub fn request_repaint(&self) {
        if let Err(error) = self.cmd_tx.try_send(Command::Repaint) {
            self.warn_command_dropped("request_repaint", &error);
        }
    }

    /// 安装终端持有的线性活动选区（跟踪引用，随滚动/输出/重排跟随文本）。
    /// 坐标为绝对网格行（0 = 回滚顶部）与列。
    /// `try_send` 非阻塞：VT 线程卡住时丢弃而非阻塞调用方（与 resize 同策略）。
    pub fn set_selection(&self, start: (u32, u32), end: (u32, u32)) {
        if let Err(error) = self.cmd_tx.try_send(Command::SetSelection { start, end }) {
            self.warn_command_dropped("set_selection", &error);
        }
    }

    /// 记录会话可见性（mode 2033 报告数据源）并唤醒 VT 线程。
    ///
    /// 只在确知时调用：切走会话 = 确知不可见，切入/获焦 = 确知可见。
    /// 失焦不调用（分屏时失焦仍可见，协议要求未知报「可能可见」）。
    /// 值未变不发命令，免得焦点抖动灌满命令通道。
    pub fn set_visible(&self, visible: bool) {
        if self.visible.swap(visible, Ordering::AcqRel) != visible {
            if let Err(error) = self.cmd_tx.try_send(Command::VisibilityChanged) {
                self.warn_command_dropped("set_visible", &error);
            }
        }
    }

    /// mode 5522（paste events）当前是否启用：读输入编码快照，
    /// 本地判定不等 VT 应答（至多滞后一批命令，与 2004 同口径）。
    #[must_use]
    pub fn paste_events_enabled(&self) -> bool {
        super::super::input_encoding::InputEncodingSnapshot::unpack(
            self.input_snapshot.load(Ordering::Acquire),
        )
        .paste_events
    }

    /// 剪贴板粘贴走 VT 线程的上游 `Terminal::paste`（mode 5522）。
    ///
    /// 5522 开时上游发 paste event 并登记一次性读授权，应用随后经
    /// OSC 5522 读剪贴板；本地编码路径发不出事件、也登记不了授权，
    /// 此前 DECRQM 应答「5522 可设置」与粘贴行为不一致。返回命令
    /// 是否入队；输出经应答缓冲逐帧回写（紧随的击键可能超车，与
    /// 既有 VT 应答同性质）。
    pub fn paste_clipboard_event(&self, data: Vec<u8>) -> bool {
        if let Err(error) = self.cmd_tx.try_send(Command::PasteClipboard(data)) {
            self.warn_command_dropped("paste_clipboard_event", &error);
            return false;
        }
        true
    }

    /// 清除当前选区。
    pub fn clear_selection(&self) {
        if let Err(error) = self.cmd_tx.try_send(Command::ClearSelection) {
            self.warn_command_dropped("clear_selection", &error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{WRITE_CHUNK_BYTES, write_chunk};

    /// 分片判据：每片至多 64KiB、拼接还原原文、空输入切出空片。
    #[test]
    fn write_chunks_are_bounded_and_lossless() {
        for len in [
            0,
            1,
            WRITE_CHUNK_BYTES - 1,
            WRITE_CHUNK_BYTES,
            WRITE_CHUNK_BYTES + 1,
            WRITE_CHUNK_BYTES * 3 + 7,
        ] {
            let data = vec![b'x'; len];
            let mut rest = data.as_slice();
            let mut chunks = Vec::new();
            loop {
                let (chunk, tail) = write_chunk(rest);
                assert!(
                    chunk.len() <= WRITE_CHUNK_BYTES,
                    "分片超上限: {}",
                    chunk.len()
                );
                chunks.extend_from_slice(chunk);
                if tail.is_empty() {
                    break;
                }
                rest = tail;
            }
            assert_eq!(chunks, data, "分片拼接必须还原原文 (len={len})");
        }
    }
}
