//! 输入本地编码：键鼠/粘贴/焦点事件不走 VT 查询队列。
//!
//! 旧路径每次击键、鼠标移动都向 VT 线程发一条查询并等应答：VT 正刷输出时
//! UI 线程被按满查询超时，输入延迟随输出负载涨。编码真正需要的只是终端
//! 模式（DECCKM、kitty 键盘标志、鼠标跟踪/格式等），故 VT 线程在每批命令
//! 后把模式打包成一个原子快照发布（见 `internal::input_publish`），输入
//! 线程持本地上游编码器、按快照设选项后当场编码，零往返。
//!
//! 代价是模式可见性滞后至多一批 VT 命令：应用刚开 DECCKM、用户在同一批
//! 输出处理完之前按键，仍按旧模式编码。这与既有的备用屏/鼠标跟踪镜像
//! 同一取舍（那两个标志早已如此），且帧发布与快照发布同批，看到新画面的
//! 用户按键必然已按新模式编码。
//!
//! 鼠标编码器状态（同格 motion 去重、any-button）留在本地编码器里跨事件
//! 复用，与旧 VT 侧编码器语义一致；快照未变时不重设选项，避免清掉去重状态。

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use libghostty_vt::key::{self, Mods};
use libghostty_vt::mouse;
use libghostty_vt::paste;

use super::commands::PasteMode;

/// 快照位布局（单个 `AtomicU64` 原子发布，读方不会看到半新半旧的模式组合）。
mod bits {
    pub(super) const KITTY_FLAGS: u32 = 0; // 8 位
    pub(super) const CURSOR_KEY_APPLICATION: u32 = 8;
    pub(super) const KEYPAD_KEY_APPLICATION: u32 = 9;
    pub(super) const IGNORE_KEYPAD_WITH_NUMLOCK: u32 = 10;
    pub(super) const ALT_ESC_PREFIX: u32 = 11;
    pub(super) const BACKARROW_KEY_MODE: u32 = 12;
    pub(super) const MODIFY_OTHER_KEYS_STATE_2: u32 = 13;
    pub(super) const BRACKETED_PASTE: u32 = 14;
    pub(super) const FOCUS_EVENT: u32 = 15;
    pub(super) const MOUSE_TRACKING: u32 = 16; // 3 位，TrackingMode 原始值
    pub(super) const MOUSE_FORMAT: u32 = 19; // 3 位，Format 原始值
    pub(super) const COLS: u32 = 22; // 16 位
    pub(super) const ROWS: u32 = 38; // 16 位
    pub(super) const PUBLISHED: u32 = 54;
    pub(super) const PASTE_EVENTS: u32 = 55; // DECSET 5522
}

/// VT 线程发布的输入编码模式快照。字段与上游编码器选项一一对应：
/// 键编码器选项 + 鼠标跟踪/格式 + 粘贴/焦点模式 + 网格尺寸（鼠标像素→
/// 单元映射用）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct InputEncodingSnapshot {
    pub(crate) kitty_flags: u8,
    pub(crate) cursor_key_application: bool,
    pub(crate) keypad_key_application: bool,
    pub(crate) ignore_keypad_with_numlock: bool,
    pub(crate) alt_esc_prefix: bool,
    pub(crate) backarrow_key_mode: bool,
    pub(crate) modify_other_keys_state_2: bool,
    pub(crate) bracketed_paste: bool,
    /// DECSET 5522 paste events：粘贴须经 VT 线程发 paste event，
    /// 本地编码发不出（见 `GhosttyTerminal::paste_clipboard_event`）。
    pub(crate) paste_events: bool,
    pub(crate) focus_event: bool,
    /// `mouse::TrackingMode` 原始值（0=None … 4=Any）。
    pub(crate) mouse_tracking: u8,
    /// `mouse::Format` 原始值（0=X10 … 4=SgrPixels）。
    pub(crate) mouse_format: u8,
    pub(crate) cols: u16,
    pub(crate) rows: u16,
}

impl InputEncodingSnapshot {
    pub(crate) fn pack(self) -> u64 {
        let flag = |value: bool, shift: u32| u64::from(value) << shift;
        u64::from(self.kitty_flags) << bits::KITTY_FLAGS
            | flag(self.cursor_key_application, bits::CURSOR_KEY_APPLICATION)
            | flag(self.keypad_key_application, bits::KEYPAD_KEY_APPLICATION)
            | flag(
                self.ignore_keypad_with_numlock,
                bits::IGNORE_KEYPAD_WITH_NUMLOCK,
            )
            | flag(self.alt_esc_prefix, bits::ALT_ESC_PREFIX)
            | flag(self.backarrow_key_mode, bits::BACKARROW_KEY_MODE)
            | flag(
                self.modify_other_keys_state_2,
                bits::MODIFY_OTHER_KEYS_STATE_2,
            )
            | flag(self.bracketed_paste, bits::BRACKETED_PASTE)
            | flag(self.paste_events, bits::PASTE_EVENTS)
            | flag(self.focus_event, bits::FOCUS_EVENT)
            | u64::from(self.mouse_tracking & 0b111) << bits::MOUSE_TRACKING
            | u64::from(self.mouse_format & 0b111) << bits::MOUSE_FORMAT
            | u64::from(self.cols) << bits::COLS
            | u64::from(self.rows) << bits::ROWS
            | 1 << bits::PUBLISHED
    }

    pub(crate) fn unpack(packed: u64) -> Self {
        let flag = |shift: u32| packed >> shift & 1 == 1;
        Self {
            kitty_flags: (packed >> bits::KITTY_FLAGS) as u8,
            cursor_key_application: flag(bits::CURSOR_KEY_APPLICATION),
            keypad_key_application: flag(bits::KEYPAD_KEY_APPLICATION),
            ignore_keypad_with_numlock: flag(bits::IGNORE_KEYPAD_WITH_NUMLOCK),
            alt_esc_prefix: flag(bits::ALT_ESC_PREFIX),
            backarrow_key_mode: flag(bits::BACKARROW_KEY_MODE),
            modify_other_keys_state_2: flag(bits::MODIFY_OTHER_KEYS_STATE_2),
            bracketed_paste: flag(bits::BRACKETED_PASTE),
            paste_events: flag(bits::PASTE_EVENTS),
            focus_event: flag(bits::FOCUS_EVENT),
            mouse_tracking: ((packed >> bits::MOUSE_TRACKING) & 0b111) as u8,
            mouse_format: ((packed >> bits::MOUSE_FORMAT) & 0b111) as u8,
            cols: (packed >> bits::COLS) as u16,
            rows: (packed >> bits::ROWS) as u16,
        }
    }

    fn tracking_mode(self) -> mouse::TrackingMode {
        match self.mouse_tracking {
            1 => mouse::TrackingMode::X10,
            2 => mouse::TrackingMode::Normal,
            3 => mouse::TrackingMode::Button,
            4 => mouse::TrackingMode::Any,
            _ => mouse::TrackingMode::None,
        }
    }

    fn mouse_format(self) -> mouse::Format {
        match self.mouse_format {
            1 => mouse::Format::Utf8,
            2 => mouse::Format::Sgr,
            3 => mouse::Format::Urxvt,
            4 => mouse::Format::SgrPixels,
            _ => mouse::Format::X10,
        }
    }
}

/// 鼠标事件里的按钮编号 → 上游按钮。1/2 为右键/中键，3/4 为滚轮上/下，
/// 其余（含 0）按左键处理：与 Android 的 `BUTTON_PRIMARY` 约定一致。
pub(crate) fn mouse_button(button: u8) -> mouse::Button {
    match button {
        1 => mouse::Button::Right,
        2 => mouse::Button::Middle,
        3 => mouse::Button::Four,
        4 => mouse::Button::Five,
        _ => mouse::Button::Left,
    }
}

/// 本地输入编码器：每会话一份，输入线程独占（经互斥锁共享句柄）。
///
/// 键编码器分配失败在构造时即报错（没有键编码器等于收不到任何按键，
/// 不可降级）；鼠标编码器失败只降级鼠标（事件被丢弃），与旧 VT 侧一致，
/// 且每次事件重试分配。
pub(crate) struct LocalInputEncoder {
    snapshot: Arc<AtomicU64>,
    key_encoder: key::Encoder<'static>,
    key_event: key::Event<'static>,
    mouse: Option<(mouse::Encoder<'static>, mouse::Event<'static>)>,
    /// 已应用到编码器的快照打包值；未变时不重设选项（保住鼠标同格去重状态）。
    applied: u64,
}

// SAFETY: 本类型只经 `Arc<Mutex<LocalInputEncoder>>`（`InputEncoderHandle`）共享，
// 全部方法调用都在互斥锁内串行；libghostty-vt 的编码器 `Object` 仅因裸指针包装
// 未实现 `Send`，其内部无线程局部状态，也无跨线程共享引用。故所有权在线程间
// 转移是安全的（同一时刻只有一个线程使用它）。
unsafe impl Send for LocalInputEncoder {}

impl LocalInputEncoder {
    pub(crate) fn new(snapshot: Arc<AtomicU64>) -> Result<Self, libghostty_vt::Error> {
        Ok(Self {
            snapshot,
            key_encoder: key::Encoder::new()?,
            key_event: key::Event::new()?,
            mouse: Self::new_mouse_encoder(),
            applied: u64::MAX,
        })
    }

    fn new_mouse_encoder() -> Option<(mouse::Encoder<'static>, mouse::Event<'static>)> {
        match (mouse::Encoder::new(), mouse::Event::new()) {
            (Ok(mut encoder), Ok(event)) => {
                // 同格 motion 不产出，与 xterm/Ghostty 一致，避免触摸拖动刷满 PTY。
                encoder.set_track_last_cell(true);
                Some((encoder, event))
            }
            (Err(error), _) | (_, Err(error)) => {
                log::warn!("input_encoding: mouse encoder unavailable: {error}");
                None
            }
        }
    }

    /// 读最新快照并在变化时同步编码器选项，返回当前快照。
    fn sync(&mut self) -> InputEncodingSnapshot {
        let packed = self.snapshot.load(Ordering::Acquire);
        let snapshot = InputEncodingSnapshot::unpack(packed);
        if packed == self.applied {
            return snapshot;
        }
        self.applied = packed;
        self.key_encoder
            .set_cursor_key_application(snapshot.cursor_key_application)
            .set_keypad_key_application(snapshot.keypad_key_application)
            .set_ignore_keypad_with_numlock(snapshot.ignore_keypad_with_numlock)
            .set_alt_esc_prefix(snapshot.alt_esc_prefix)
            .set_backarrow_key_mode(snapshot.backarrow_key_mode)
            .set_modify_other_keys_state_2(snapshot.modify_other_keys_state_2)
            .set_kitty_flags(key::KittyKeyFlags::from_bits_retain(snapshot.kitty_flags));
        if let Some((encoder, _event)) = self.mouse.as_mut() {
            encoder
                .set_tracking_mode(snapshot.tracking_mode())
                .set_format(snapshot.mouse_format());
        }
        snapshot
    }

    /// 按键事件 → 终端转义序列。字段逐个无条件覆写（事件对象跨键复用，
    /// 漏写即以上一键的值充当本次输入）。
    pub(crate) fn encode_key(
        &mut self,
        key_value: key::Key,
        action: key::Action,
        modifiers: u16,
        text: Option<char>,
        unshifted: Option<char>,
    ) -> Vec<u8> {
        self.sync();
        let mods = Mods::from_bits_retain(modifiers);
        self.key_event
            .set_action(action)
            .set_key(key_value)
            .set_mods(mods)
            // Shift 已体现在文本里（Shift+A 的 `A`）：不标已消费会再叠一层。
            .set_consumed_mods(if text.is_some() {
                mods & Mods::SHIFT
            } else {
                Mods::empty()
            })
            .set_utf8(text.map(String::from))
            // 无清零入口，缺省显式写 0（上游以 0 表示「未提供」）。
            .set_unshifted_codepoint(unshifted.unwrap_or('\0'));
        let mut response = Vec::new();
        if let Err(error) = self
            .key_encoder
            .encode_to_vec(&self.key_event, &mut response)
        {
            log::warn!("input_encoding: key encode failed: {error}");
        }
        response
    }

    /// 鼠标事件 → 终端转义序列；上报未启用或编码失败返回空。
    pub(crate) fn encode_mouse(
        &mut self,
        position: (f32, f32),
        action: u8,
        button: u8,
        modifiers: u16,
        cell_width: f32,
        cell_height: f32,
    ) -> Vec<u8> {
        let mut response = Vec::new();
        self.encode_mouse_into(
            &mut response,
            position,
            match action {
                1 => mouse::Action::Release,
                2 => mouse::Action::Motion,
                _ => mouse::Action::Press,
            },
            Some(mouse_button(button)),
            modifiers,
            cell_width,
            cell_height,
        );
        response
    }

    /// `repeat` 档滚轮一次编码（每档 press+release），PTY 只写一次。
    pub(crate) fn encode_mouse_wheel(
        &mut self,
        position: (f32, f32),
        button: u8,
        modifiers: u16,
        cell_width: f32,
        cell_height: f32,
        repeat: u32,
    ) -> Vec<u8> {
        let mut response = Vec::new();
        let wheel = Some(mouse_button(button));
        for _ in 0..repeat.max(1) {
            self.encode_mouse_into(
                &mut response,
                position,
                mouse::Action::Press,
                wheel,
                modifiers,
                cell_width,
                cell_height,
            );
            self.encode_mouse_into(
                &mut response,
                position,
                mouse::Action::Release,
                wheel,
                modifiers,
                cell_width,
                cell_height,
            );
        }
        response
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_mouse_into(
        &mut self,
        out: &mut Vec<u8>,
        position: (f32, f32),
        action: mouse::Action,
        button: Option<mouse::Button>,
        modifiers: u16,
        cell_width: f32,
        cell_height: f32,
    ) {
        let snapshot = self.sync();
        if self.mouse.is_none() {
            self.mouse = Self::new_mouse_encoder();
            if self.mouse.is_some() {
                // 新编码器还没吃过当前快照选项：强制下次 sync 重设，
                // 本次直接按快照设置。
                self.applied = u64::MAX;
                self.sync();
            }
        }
        let Some((encoder, event)) = self.mouse.as_mut() else {
            return;
        };
        // 视口外 motion 只在有键按下时上报：按下/移动恒有接触，释放后无接触。
        encoder.set_any_button_pressed(!matches!(action, mouse::Action::Release));
        // 尺寸写不进编码器时事件不可用：编码器仍持旧尺寸，坐标会按过期网格换算。
        if let Err(error) = encoder.set_size(mouse::EncoderSize {
            screen_width: u32::from(snapshot.cols).saturating_mul(cell_width.max(1.0) as u32),
            screen_height: u32::from(snapshot.rows).saturating_mul(cell_height.max(1.0) as u32),
            cell_width: cell_width.max(1.0) as u32,
            cell_height: cell_height.max(1.0) as u32,
            padding_top: 0,
            padding_bottom: 0,
            padding_right: 0,
            padding_left: 0,
        }) {
            log::error!("input_encoding: mouse encoder size rejected: {error}");
            return;
        }
        event.set_position(mouse::Position {
            x: position.0,
            y: position.1,
        });
        event.set_action(action);
        event.set_button(button);
        event.set_mods(Mods::from_bits_retain(modifiers));
        if let Err(error) = encoder.encode_to_vec(event, out) {
            log::warn!("input_encoding: mouse encode failed: {error}");
        }
    }

    /// 粘贴字节 → PTY 写入字节。`Live` 取快照的模式 2004，`Bracketed`
    /// 强制包裹，`TextAuto` 仅模式启用时包裹、否则原样透传。
    pub(crate) fn encode_paste(&mut self, data: &[u8], mode: PasteMode) -> Vec<u8> {
        let snapshot = self.sync();
        let bracketed = match mode {
            PasteMode::Bracketed => true,
            _ => snapshot.bracketed_paste,
        };
        if mode == PasteMode::TextAuto && !bracketed {
            return data.to_vec();
        }
        encode_paste_data(data.to_vec(), bracketed)
    }

    /// DECSET 1004 焦点上报序列；未启用返回 `None`。
    pub(crate) fn focus_event_bytes(&mut self, focused: bool) -> Option<[u8; 3]> {
        if !self.sync().focus_event {
            return None;
        }
        use libghostty_vt::focus::Event;
        let event = if focused { Event::Gained } else { Event::Lost };
        let mut payload = [0; 3];
        let written = event
            .encode(&mut payload)
            .expect("焦点事件编码器必须接受三字节缓冲");
        assert_eq!(
            written,
            payload.len(),
            "焦点事件编码长度必须恰好填满三字节缓冲"
        );
        Some(payload)
    }
}

/// 上游 `paste::encode` 的容量重试包装：输出缓冲按需扩容，失败返回空。
pub(crate) fn encode_paste_data(mut data: Vec<u8>, bracketed: bool) -> Vec<u8> {
    let mut output = vec![0u8; data.len() + 16];
    loop {
        match paste::encode(&mut data, bracketed, &mut output) {
            Ok(written) => {
                output.truncate(written);
                return output;
            }
            Err(libghostty_vt::Error::OutOfSpace { required }) => {
                let grown = if required > output.len() {
                    required
                } else {
                    output.len().saturating_mul(2)
                };
                output.resize(grown, 0);
            }
            Err(error) => {
                log::warn!("input_encoding: paste encode failed: {error}");
                return Vec::new();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{InputEncodingSnapshot, LocalInputEncoder};
    use libghostty_vt::key::{self, Mods};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn encoder_with(snapshot: InputEncodingSnapshot) -> LocalInputEncoder {
        LocalInputEncoder::new(Arc::new(AtomicU64::new(snapshot.pack())))
            .expect("local encoder create")
    }

    #[test]
    fn snapshot_pack_unpack_round_trips() {
        let snapshot = InputEncodingSnapshot {
            kitty_flags: 0b101,
            cursor_key_application: true,
            keypad_key_application: false,
            ignore_keypad_with_numlock: true,
            alt_esc_prefix: true,
            backarrow_key_mode: false,
            modify_other_keys_state_2: true,
            bracketed_paste: true,
            paste_events: true,
            focus_event: false,
            mouse_tracking: 4,
            mouse_format: 2,
            cols: 132,
            rows: 43,
        };
        assert_eq!(InputEncodingSnapshot::unpack(snapshot.pack()), snapshot);
    }

    #[test]
    fn key_encoding_follows_snapshot_without_vt_thread() {
        // DECCKM 关：方向键 CSI；开：SS3。只改原子快照即可切换，
        // 证明编码不依赖 VT 线程应答。
        let shared = Arc::new(AtomicU64::new(
            InputEncodingSnapshot {
                cols: 80,
                rows: 24,
                ..Default::default()
            }
            .pack(),
        ));
        let mut encoder =
            LocalInputEncoder::new(Arc::clone(&shared)).expect("local encoder create");
        assert_eq!(
            encoder.encode_key(key::Key::ArrowUp, key::Action::Press, 0, None, None),
            b"\x1b[A"
        );
        shared.store(
            InputEncodingSnapshot {
                cursor_key_application: true,
                cols: 80,
                rows: 24,
                ..Default::default()
            }
            .pack(),
            Ordering::Release,
        );
        assert_eq!(
            encoder.encode_key(key::Key::ArrowUp, key::Action::Press, 0, None, None),
            b"\x1bOA"
        );
    }

    #[test]
    fn mouse_and_paste_and_focus_follow_snapshot() {
        let mut encoder = encoder_with(InputEncodingSnapshot {
            mouse_tracking: 2,
            mouse_format: 2,
            bracketed_paste: true,
            focus_event: true,
            cols: 80,
            rows: 24,
            ..Default::default()
        });
        assert_eq!(
            encoder.encode_mouse((35.0, 45.0), 0, 0, Mods::empty().bits(), 10.0, 20.0),
            b"\x1b[<0;4;3M"
        );
        assert_eq!(
            encoder.encode_paste(b"a\nb", super::PasteMode::Live),
            b"\x1b[200~a\nb\x1b[201~"
        );
        assert_eq!(encoder.focus_event_bytes(true), Some(*b"\x1b[I"));
    }

    #[test]
    fn mouse_silent_when_tracking_off() {
        let mut encoder = encoder_with(InputEncodingSnapshot {
            cols: 80,
            rows: 24,
            ..Default::default()
        });
        assert!(
            encoder
                .encode_mouse((35.0, 45.0), 0, 0, 0, 10.0, 20.0)
                .is_empty()
        );
        assert_eq!(encoder.focus_event_bytes(true), None);
    }
}
