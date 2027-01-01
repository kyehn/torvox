//! 输入编码：键鼠与粘贴事件在输入线程本地编码，不走 VT 查询队列。
//!
//! 模式取自 VT 线程发布的原子快照（见 `input_encoding`）：击键与鼠标移动
//! 不再等 VT 应答，输出洪流时输入延迟不随之涨。返回 `Option` 只为与旧
//! 查询路径签名兼容，本地编码恒有结果（空 Vec 表示该事件不产生序列）。

use std::sync::Arc;

use libghostty_vt::key;
use parking_lot::Mutex;

use super::super::GhosttyTerminal;
use super::super::input_encoding::LocalInputEncoder;

/// 本地输入编码器共享句柄：可克隆出会话锁外使用。
pub(crate) type InputEncoderHandle = Arc<Mutex<LocalInputEncoder>>;

/// 档数截断告警的限频闸门：截断每发生一次就告警一次会把 logcat 刷成洪水。
static WHEEL_NOTCH_CLAMP_LOG: crate::slow_log::CountedLogThrottle =
    crate::slow_log::CountedLogThrottle::new();

impl GhosttyTerminal {
    /// 单次滚轮编码的档数上限。
    ///
    /// 档数由调用方给出并经 JNI 传入（`repeat` 收窄成 `u32`），上界只由宿主把握。
    /// 编码逐档产出转义序列，无界档数会让输入线程长时间不返回并按档数线性
    /// 堆积应答字节。触摸手势的合法档数是个位数，64 已是数量级的富余。
    pub(crate) const MAX_WHEEL_NOTCHES: u32 = 64;

    /// 本地输入编码器句柄：注册表持一份，编码时不取会话锁。
    pub(crate) fn input_encoder_handle(&self) -> InputEncoderHandle {
        Arc::clone(&self.input_encoder)
    }

    /// 用 Ghostty 鼠标编码器把鼠标事件编码为终端转义序列（本地编码）。
    /// 鼠标上报未启用或编码失败时返回空字节数组，由调用方丢弃该事件。
    pub fn encode_mouse_event(
        &self,
        position: (f32, f32),
        action: u8,
        button: u8,
        modifiers: u16,
        cell_width: f32,
        cell_height: f32,
    ) -> Option<Vec<u8>> {
        Self::encode_mouse_event_on(
            &self.input_encoder,
            position,
            action,
            button,
            modifiers,
            cell_width,
            cell_height,
        )
    }

    /// [`Self::encode_mouse_event`] 的句柄外置版：调用方在注册表内克隆
    /// 编码器句柄，随后在锁外编码。
    pub(crate) fn encode_mouse_event_on(
        encoder: &InputEncoderHandle,
        position: (f32, f32),
        action: u8,
        button: u8,
        modifiers: u16,
        cell_width: f32,
        cell_height: f32,
    ) -> Option<Vec<u8>> {
        Some(encoder.lock().encode_mouse(
            position,
            action,
            button,
            modifiers,
            cell_width,
            cell_height,
        ))
    }

    /// 把 `repeat` 档滚轮编码为一次应答：每档一个 press + release 对。
    /// `button` 3 为向上（更旧）、4 为向下（更新）。鼠标上报未启用时返回空。
    pub fn encode_mouse_wheel(
        &self,
        position: (f32, f32),
        button: u8,
        modifiers: u16,
        cell_width: f32,
        cell_height: f32,
        repeat: u32,
    ) -> Option<Vec<u8>> {
        Self::encode_mouse_wheel_on(
            &self.input_encoder,
            position,
            button,
            modifiers,
            cell_width,
            cell_height,
            repeat,
        )
    }

    /// [`Self::encode_mouse_wheel`] 的句柄外置版。
    pub(crate) fn encode_mouse_wheel_on(
        encoder: &InputEncoderHandle,
        position: (f32, f32),
        button: u8,
        modifiers: u16,
        cell_width: f32,
        cell_height: f32,
        repeat: u32,
    ) -> Option<Vec<u8>> {
        let notches = repeat.clamp(1, Self::MAX_WHEEL_NOTCHES);
        if repeat > Self::MAX_WHEEL_NOTCHES
            && let Some(count) = WHEEL_NOTCH_CLAMP_LOG.record()
        {
            log::warn!(
                "encode_mouse_wheel: 档数 {repeat} 超出上限 {}，已截断（窗口内 {count} 次）",
                Self::MAX_WHEEL_NOTCHES
            );
        }
        Some(encoder.lock().encode_mouse_wheel(
            position,
            button,
            modifiers,
            cell_width,
            cell_height,
            notches,
        ))
    }

    /// 用上游 `key::Encoder` 把按键事件编码为终端转义序列（本地编码）。
    ///
    /// 编码器选项（DECCKM、keypad 应用模式、modifyOtherKeys、kitty 键盘
    /// 协议、backarrow key mode）取自 VT 线程发布的模式快照，至多滞后
    /// 一批 VT 命令（与帧发布同批）。
    pub fn encode_key_event(
        &self,
        key: key::Key,
        action: key::Action,
        modifiers: u16,
        text: Option<char>,
        unshifted: Option<char>,
    ) -> Option<Vec<u8>> {
        Self::encode_key_event_on(&self.input_encoder, key, action, modifiers, text, unshifted)
    }

    /// [`Self::encode_key_event`] 的句柄外置版。
    pub(crate) fn encode_key_event_on(
        encoder: &InputEncoderHandle,
        key: key::Key,
        action: key::Action,
        modifiers: u16,
        text: Option<char>,
        unshifted: Option<char>,
    ) -> Option<Vec<u8>> {
        Some(
            encoder
                .lock()
                .encode_key(key, action, modifiers, text, unshifted),
        )
    }

    /// 用上游 `paste::encode` 把剪贴板文本编码为 PTY 写入字节（本地编码）。
    /// bracketed 标志取自快照的模式 2004。
    pub fn encode_paste(&self, data: &[u8]) -> Option<Vec<u8>> {
        self.encode_paste_with_mode(data, super::super::commands::PasteMode::Live)
    }

    /// 同 [`Self::encode_paste`]，可指定 bracketed 包裹模式（远程控制 `send-text` 用）。
    pub(crate) fn encode_paste_with_mode(
        &self,
        data: &[u8],
        mode: super::super::commands::PasteMode,
    ) -> Option<Vec<u8>> {
        Self::encode_paste_on(&self.input_encoder, data, mode)
    }

    /// [`Self::encode_paste`] 的句柄外置版。
    pub(crate) fn encode_paste_on(
        encoder: &InputEncoderHandle,
        data: &[u8],
        mode: super::super::commands::PasteMode,
    ) -> Option<Vec<u8>> {
        Some(encoder.lock().encode_paste(data, mode))
    }

    /// DECSET 1004 焦点上报序列（本地判定）；未启用返回 `None`。
    pub(crate) fn focus_event_bytes(&self, focused: bool) -> Option<[u8; 3]> {
        self.input_encoder.lock().focus_event_bytes(focused)
    }
}
