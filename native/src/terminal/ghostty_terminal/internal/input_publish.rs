//! 输入编码快照发布：VT 线程把终端模式打包进原子量，供输入线程本地编码。
//!
//! 多数模式可直接读（DECSET 位、kitty 键盘标志、网格尺寸）。两项没有
//! 安全读口，只能用上游编码器当探针反推：
//! - modifyOtherKeys 状态 2：安全包装未暴露终端 getter；以 Ctrl+Enter
//!   试编码，产出 `CSI 27;5;13~` 即已启用。kitty 键盘标志同时启用时
//!   编码器走 kitty 形态、本项取值不影响输出，探针判否无害。
//! - 鼠标跟踪模式与输出格式的优先序：多个 DECSET 同时置位时谁胜出是
//!   上游内部规则，本地按位猜优先序迟早与上游漂移；试编码 press /
//!   motion / release 三个事件即可无歧义反推当前生效的组合。
//!
//! 发布时机：每批命令处理后、查询应答与帧发布之前（见 run 循环），且
//! 只在内容代数变化时重探——模式只能被 VT 写入改变，代数不变则快照不变。

use std::sync::atomic::{AtomicU64, Ordering};

use libghostty_vt::key::{self, Mods};
use libghostty_vt::mode::Mode;
use libghostty_vt::mouse;

use super::{Encoders, Terminal, grid_cols, grid_rows};
use crate::terminal::ghostty_terminal::input_encoding::InputEncodingSnapshot;

/// 把当前终端模式打包发布到 `snapshot`。`encoders` 是 VT 线程的探针编码器
/// （真实输入编码已移到输入线程本地，见 `input_encoding`）。
pub(crate) fn publish_input_encoding(
    terminal: &Terminal<'_>,
    encoders: &mut Encoders<'_>,
    snapshot: &AtomicU64,
) {
    let mode = |mode: Mode| match terminal.mode(mode) {
        Ok(enabled) => enabled,
        Err(error) => {
            log::error!("input_publish: mode query failed: {error}");
            false
        }
    };
    let (mouse_tracking, mouse_format) = probe_mouse(encoders, terminal);
    let packed = InputEncodingSnapshot {
        kitty_flags: terminal
            .kitty_keyboard_flags()
            .map(|flags| flags.bits())
            .unwrap_or(0),
        cursor_key_application: mode(Mode::DECCKM),
        keypad_key_application: mode(Mode::KEYPAD_KEYS),
        ignore_keypad_with_numlock: mode(Mode::NUMLOCK_KEYPAD),
        // 1036（Meta 加 ESC 前缀）与 1039（Alt 发 ESC）同义合并：
        // 上游编码器只有一个 alt_esc_prefix 选项。
        alt_esc_prefix: mode(Mode::ALT_ESC_PREFIX) || mode(Mode::ALT_SENDS_ESC),
        backarrow_key_mode: mode(Mode::BACKARROW_KEY_MODE),
        modify_other_keys_state_2: probe_modify_other_keys(encoders, terminal),
        bracketed_paste: mode(Mode::BRACKETED_PASTE),
        paste_events: mode(Mode::PASTE_EVENTS),
        focus_event: mode(Mode::FOCUS_EVENT),
        mouse_tracking,
        mouse_format,
        cols: grid_cols(terminal).min(u32::from(u16::MAX)) as u16,
        rows: grid_rows(terminal).min(u32::from(u16::MAX)) as u16,
    }
    .pack();
    snapshot.store(packed, Ordering::Release);
}

/// Ctrl+A 试编码反推 modifyOtherKeys 状态 2。
///
/// 不能用 Ctrl+Enter 探测：功能键表对 Ctrl+Enter 无论状态 2 是否开启都发
/// `CSI 27;5;13~`，会让快照误判为开启并污染所有可打印键。Ctrl+A 在状态 2
/// 关闭时折叠成 `0x01`，开启时才变成 `CSI 27;5;97~`。
fn probe_modify_other_keys(encoders: &mut Encoders<'_>, terminal: &Terminal<'_>) -> bool {
    let (encoder, event) = &mut encoders.key;
    encoder.set_options_from_terminal(terminal);
    event
        .set_action(key::Action::Press)
        .set_key(key::Key::A)
        .set_mods(Mods::CTRL)
        .set_consumed_mods(Mods::empty())
        .set_utf8(Some("a"))
        .set_unshifted_codepoint('a');
    let mut output = Vec::new();
    if encoder.encode_to_vec(event, &mut output).is_err() {
        return false;
    }
    output
        .windows(b"27;5;97".len())
        .any(|window| window == b"27;5;97")
}

/// 试编码反推当前生效的鼠标跟踪模式与输出格式（原始值，见快照布局）。
///
/// 探针位置选大列号（301 列）：X10 格式单字节坐标在此溢出钳制、
/// UTF-8 格式产出多字节，两者靠长度即可区分；SGR 与 SGR-Pixels 靠
/// 坐标是单元还是像素区分。各探针事件落在不同格，避免同格 motion
/// 去重把「已上报」误判成「未启用」。
fn probe_mouse(encoders: &mut Encoders<'_>, terminal: &Terminal<'_>) -> (u8, u8) {
    let Some((encoder, event)) = encoders.mouse.as_mut() else {
        // 鼠标编码器不可用时按 DECSET 位以 xterm 常见优先序兜底：
        // 本地编码器同样大概率不可用，此值只决定镜像口径。
        return fallback_mouse_modes(terminal);
    };
    encoder.set_options_from_terminal(terminal);
    if encoder
        .set_size(mouse::EncoderSize {
            screen_width: 10_000,
            screen_height: 10_000,
            cell_width: 10,
            cell_height: 10,
            padding_top: 0,
            padding_bottom: 0,
            padding_right: 0,
            padding_left: 0,
        })
        .is_err()
    {
        return fallback_mouse_modes(terminal);
    }
    let mut probe = |action: mouse::Action,
                     button: Option<mouse::Button>,
                     any_button_pressed: bool,
                     position: (f32, f32)|
     -> Vec<u8> {
        encoder.set_any_button_pressed(any_button_pressed);
        event.set_position(mouse::Position {
            x: position.0,
            y: position.1,
        });
        event.set_action(action);
        event.set_button(button);
        event.set_mods(Mods::empty());
        let mut output = Vec::new();
        let _ = encoder.encode_to_vec(event, &mut output);
        output
    };
    let press = probe(
        mouse::Action::Press,
        Some(mouse::Button::Left),
        true,
        (3005.0, 405.0),
    );
    if press.is_empty() {
        encoder.reset();
        return (0, 0);
    }
    let format = classify_mouse_format(&press);
    let motion_no_button = probe(mouse::Action::Motion, None, false, (3015.0, 405.0));
    let tracking = if !motion_no_button.is_empty() {
        4 // Any
    } else if !probe(
        mouse::Action::Motion,
        Some(mouse::Button::Left),
        true,
        (3025.0, 405.0),
    )
    .is_empty()
    {
        3 // Button
    } else if !probe(
        mouse::Action::Release,
        Some(mouse::Button::Left),
        false,
        (3035.0, 405.0),
    )
    .is_empty()
    {
        2 // Normal
    } else {
        1 // X10：只报 press
    };
    encoder.reset();
    (tracking, format)
}

/// press 探针字节 → 输出格式原始值（0=X10、1=UTF8、2=SGR、3=URXVT、4=SGR-Pixels）。
fn classify_mouse_format(press: &[u8]) -> u8 {
    if press.starts_with(b"\x1b[<") {
        // SGR 与 SGR-Pixels 同为 CSI < b ; x ; y M，探针像素 x=3005、
        // 单元 x=301：第二个数 >1000 即像素坐标。
        let text = String::from_utf8_lossy(press);
        let coordinate = text
            .trim_start_matches("\x1b[<")
            .split(';')
            .nth(1)
            .and_then(|field| field.parse::<u32>().ok())
            .unwrap_or_default();
        if coordinate > 1000 { 4 } else { 2 }
    } else if press.starts_with(b"\x1b[M") {
        // X10 恒为 ESC[M + 3 单字节；UTF-8 在大列号下坐标多字节、总长更长。
        if press.len() > 6 { 1 } else { 0 }
    } else {
        // URXVT：CSI b ; x ; y M（无 < 前缀）。
        3
    }
}

/// 编码器不可用时的 DECSET 位兜底（优先序：Any>Button>Normal>X10，
/// SGR-Pixels>SGR>URXVT>UTF8>X10）。
fn fallback_mouse_modes(terminal: &Terminal<'_>) -> (u8, u8) {
    let mode = |mode: Mode| terminal.mode(mode).unwrap_or(false);
    let tracking = if mode(Mode::ANY_MOUSE) {
        4
    } else if mode(Mode::BUTTON_MOUSE) {
        3
    } else if mode(Mode::NORMAL_MOUSE) {
        2
    } else if mode(Mode::X10_MOUSE) {
        1
    } else {
        0
    };
    let format = if mode(Mode::SGR_PIXELS_MOUSE) {
        4
    } else if mode(Mode::SGR_MOUSE) {
        2
    } else if mode(Mode::URXVT_MOUSE) {
        3
    } else if mode(Mode::UTF8_MOUSE) {
        1
    } else {
        0
    };
    (tracking, format)
}

#[cfg(test)]
mod tests {
    use super::classify_mouse_format;

    #[test]
    fn classify_mouse_format_distinguishes_all_formats() {
        assert_eq!(classify_mouse_format(b"\x1b[<0;301;41M"), 2);
        assert_eq!(classify_mouse_format(b"\x1b[<0;3005;405M"), 4);
        assert_eq!(classify_mouse_format(b"\x1b[32;301;41M"), 3);
        assert_eq!(classify_mouse_format(b"\x1b[M \xffI"), 0);
        // UTF-8：列坐标 333 编码为两字节，总长 7。
        assert_eq!(classify_mouse_format(b"\x1b[M \xc5\x8dI"), 1);
    }
}
