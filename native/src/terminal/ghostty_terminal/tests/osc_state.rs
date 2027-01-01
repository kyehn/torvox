//! OSC 10 / 11 / 12 与明暗上报：程序探测终端状态的出口。
//!
//! 断言对象是本仓的接线（主题色是否真的成为应答来源），不是上游解析器本身。

use super::*;

fn theme() -> &'static crate::terminal::theme::Theme {
    crate::terminal::theme::default_dark()
}

/// 从 `rgb:RRRR/GGGG/BBBB` 应答里取三通道字节。xterm 允许每通道 1–4 位十六进制，
/// 按位宽缩放；测试只依赖「归一化后的颜色」，不锁定上游的位数写法。
fn parse_rgb_reply(reply: &str) -> Option<[u8; 3]> {
    let rest = reply.split("rgb:").nth(1)?;
    let mut channels = [0u8; 3];
    for (index, part) in rest.split('/').take(3).enumerate() {
        let digits = part.trim_end_matches(|character: char| !character.is_ascii_hexdigit());
        let value = u32::from_str_radix(digits, 16).ok()?;
        let max = (1u32 << (4 * digits.len() as u32)) - 1;
        channels[index] = ((value * 255 + max / 2) / max) as u8;
    }
    Some(channels)
}

fn query(terminal_under_test: &mut GhosttyTerminal, request: &[u8]) -> String {
    terminal_under_test.vt_write(request);
    terminal_under_test.flush();
    let responses = terminal_under_test.drain_pty_write_responses();
    String::from_utf8_lossy(&responses.concat()).into_owned()
}

/// OSC 11（背景）查询必须以主题背景作答：这是程序判断深浅色的依据。
#[test]
fn osc11_reports_theme_background() {
    let mut terminal_under_test = terminal();
    let reply = query(&mut terminal_under_test, b"\x1b]11;?\x07");
    let background = theme().palette.background;
    let channels = parse_rgb_reply(&reply)
        .unwrap_or_else(|| panic!("OSC 11 reply must carry an rgb colour, got {reply:?}"));
    assert_eq!(
        channels,
        [background.r, background.g, background.b],
        "OSC 11 must report the theme background, got {reply:?}"
    );
}

/// OSC 10（前景）查询同理。
#[test]
fn osc10_reports_theme_foreground() {
    let mut terminal_under_test = terminal();
    let reply = query(&mut terminal_under_test, b"\x1b]10;?\x07");
    let foreground = theme().palette.foreground;
    let channels = parse_rgb_reply(&reply)
        .unwrap_or_else(|| panic!("OSC 10 reply must carry an rgb colour, got {reply:?}"));
    assert_eq!(
        channels,
        [foreground.r, foreground.g, foreground.b],
        "OSC 10 must report the theme foreground, got {reply:?}"
    );
}

/// OSC 12（光标）查询必须报主题光标色，而不是终端内建默认色。
#[test]
fn osc12_reports_theme_cursor() {
    let mut terminal_under_test = terminal();
    let reply = query(&mut terminal_under_test, b"\x1b]12;?\x07");
    let cursor = theme().palette.cursor;
    let channels = parse_rgb_reply(&reply)
        .unwrap_or_else(|| panic!("OSC 12 reply must carry an rgb colour, got {reply:?}"));
    assert_eq!(
        channels,
        [cursor.r, cursor.g, cursor.b],
        "OSC 12 must report the theme cursor, got {reply:?}"
    );
}

/// 程序用 OSC 10/11 覆写颜色后又查询，必须读回覆写值（默认色只是缺省）。
#[test]
fn osc11_override_wins_over_theme() {
    let mut terminal_under_test = terminal();
    let _ = query(&mut terminal_under_test, b"\x1b]11;#123456\x07");
    let reply = query(&mut terminal_under_test, b"\x1b]11;?\x07");
    let channels = parse_rgb_reply(&reply)
        .unwrap_or_else(|| panic!("OSC 11 reply must carry an rgb colour, got {reply:?}"));
    assert_eq!(
        channels,
        [0x12, 0x34, 0x56],
        "override must be reported back: {reply:?}"
    );
}

/// 模式 2031 开启后，主题由深变浅必须主动推 `CSI ? 997 ; 2 n`。
///
/// 这是 shell/编辑器跟随系统明暗的唯一途径：它们不会轮询，只监听这条上报。
#[test]
fn theme_brightness_change_is_reported_when_mode_2031_is_set() {
    let mut terminal_under_test = terminal();
    let _ = query(&mut terminal_under_test, b"\x1b[?2031h");
    terminal_under_test.set_theme(crate::terminal::theme::default_light());
    terminal_under_test.flush();
    let report = String::from_utf8_lossy(&terminal_under_test.drain_pty_write_responses().concat())
        .into_owned();
    assert!(
        report.contains("\x1b[?997;2n"),
        "light theme must be reported as light (997;2), got {report:?}"
    );
}

/// XTWINOPS 14t 的单元格几何必须取真实字形度量：resize 重调网格不改变字号，
/// 不得把几何重置回默认 8×16（否则图像放置与鼠标像素映射在大字号下错位）。
#[test]
fn resize_keeps_the_cell_pixel_size_for_size_reports() {
    let mut terminal_under_test = terminal();
    assert!(
        terminal_under_test.set_cell_pixel_size(10, 20),
        "几何设置必须入队"
    );
    assert!(terminal_under_test.resize(30, 100), "网格调整必须入队");
    terminal_under_test.flush();

    let reply = query(&mut terminal_under_test, b"\x1b[14t");

    assert!(
        reply.contains("4;600;1000"),
        "14t 应答必须是 30 行 × 20 像素与 100 列 × 10 像素，实际 {reply:?}"
    );
}

/// 明暗未变的换主题不得再发 2031 上报：重复通知会被程序当成一次变化，
/// 触发多余的重查/重绘。
#[test]
fn same_brightness_theme_change_is_not_reported_twice() {
    let mut terminal_under_test = terminal();
    let _ = query(&mut terminal_under_test, b"\x1b[?2031h");
    terminal_under_test.set_theme(crate::terminal::theme::default_light());
    terminal_under_test.flush();
    let first = String::from_utf8_lossy(&terminal_under_test.drain_pty_write_responses().concat())
        .into_owned();
    assert!(
        first.contains("\x1b[?997;2n"),
        "首次明暗变化必须上报，实际 {first:?}"
    );

    terminal_under_test.set_theme(crate::terminal::theme::default_light());
    terminal_under_test.flush();
    let second = String::from_utf8_lossy(&terminal_under_test.drain_pty_write_responses().concat())
        .into_owned();
    assert!(second.is_empty(), "明暗未变不得重复上报，实际 {second:?}");
}

/// kitty `get-colors` 查询：调色板来自渲染快照（主题与 `colors.properties` 覆盖
/// 合并后的单一来源），而不是 Kotlin 侧另存的副本。
#[test]
fn colors_query_reports_the_effective_palette() {
    let terminal_under_test = terminal();
    let colors = terminal_under_test
        .colors()
        .expect("colors query must answer");
    let palette = &theme().palette;
    let expected_background = format!(
        "background #{:02x}{:02x}{:02x}",
        palette.background.r, palette.background.g, palette.background.b
    );
    assert!(
        colors.lines().any(|line| line == expected_background),
        "background line {expected_background:?} missing from {colors:?}"
    );
    assert!(colors.lines().any(|line| line.starts_with("foreground #")));
    assert!(
        colors.lines().any(|line| line.starts_with("cursor #")),
        "默认主题有光标色，必须上报"
    );
    assert_eq!(
        colors
            .lines()
            .filter(|line| line.starts_with("color"))
            .count(),
        256,
        "256 色全量输出，客户端据同名键读取"
    );
}

/// `get-colors --configured` 取配置调色板：忽略运行期 OSC 4/10/11 覆写。
#[test]
fn configured_colors_ignore_runtime_osc_overrides() {
    let mut terminal_under_test = terminal();
    let configured_before = terminal_under_test
        .configured_colors()
        .expect("configured colors query must answer");
    let _ = query(&mut terminal_under_test, b"\x1b]11;#123456\x07");
    let _ = query(&mut terminal_under_test, b"\x1b]4;1;#abcdef\x07");
    let effective = terminal_under_test
        .colors()
        .expect("effective colors query must answer");
    assert!(
        effective.lines().any(|line| line == "background #123456"),
        "OSC 11 覆写必须反映在实际调色板: {effective:?}"
    );
    assert!(
        effective.lines().any(|line| line == "color1 #abcdef"),
        "OSC 4 覆写必须反映在实际调色板: {effective:?}"
    );
    let configured_after = terminal_under_test
        .configured_colors()
        .expect("configured colors query must answer");
    assert_eq!(
        configured_before, configured_after,
        "configured=true 必须忽略运行期 OSC 覆写"
    );
}

/// XTVERSION（CSI > q）必须报 Torvox 而非上游默认的 libghostty：
/// 程序据此识别终端并按行为差异分支。
#[test]
fn xtversion_reports_torvox() {
    let mut terminal_under_test = terminal();
    let reply = query(&mut terminal_under_test, b"\x1b[>q");
    assert!(
        reply.contains("Torvox"),
        "XTVERSION 应答必须含 Torvox，实际 {reply:?}"
    );
    assert!(
        !reply.contains("libghostty"),
        "XTVERSION 不得报上游库名，实际 {reply:?}"
    );
}
