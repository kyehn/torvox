use super::*;

use crate::terminal::ghostty_terminal::{GhosttyTerminal, cell_flags};
use libghostty_vt::style::{Style, StyleColor, Underline};

#[test]
pub(crate) fn byte_to_float_scales_255() {
    assert_eq!(GhosttyTerminal::byte_to_float(0), 0.0);
    assert_eq!(GhosttyTerminal::byte_to_float(255), 1.0);
    assert!((GhosttyTerminal::byte_to_float(128) - 128.0 / 255.0).abs() < 1e-6);
}

#[test]
pub(crate) fn byte_color_to_float_includes_opaque_alpha() {
    let color = GhosttyTerminal::color_to_float(libghostty_vt::color::Rgb {
        r: 13,
        g: 188,
        b: 121,
    });
    assert!((color[0] - 13.0 / 255.0).abs() < 1e-6);
    assert!((color[1] - 188.0 / 255.0).abs() < 1e-6);
    assert!((color[2] - 121.0 / 255.0).abs() < 1e-6);
    assert_eq!(color[3], 1.0, "alpha must be opaque");
}

/// OSC 4 调色板覆盖必须生效：有效调色板（含覆盖）而非静态表决定渲染色。
#[test]
pub(crate) fn osc4_palette_override_reaches_dumped_grid() {
    let mut terminal = GhosttyTerminal::new(5, 20, 100).expect("terminal");
    // 调色板索引 1 改为纯绿，再以红色（索引 1）写字：看到的必须是绿色。
    terminal.vt_write(b"\x1b]4;1;#00ff00\x07\x1b[31mX");
    terminal.flush();
    let dumped = terminal.dump_grid();
    let cell = &dumped.visible[0];
    assert_eq!(cell.codepoint, 'X' as u32);
    assert_eq!(
        cell.foreground,
        GhosttyTerminal::color_to_float(libghostty_vt::color::Rgb { r: 0, g: 255, b: 0 }),
        "OSC 4 override must win over the static palette"
    );
}

/// SGR 58 下划线色进入快照（未设置时回退前景）。
#[test]
pub(crate) fn sgr58_underline_color_reaches_dumped_grid() {
    let mut terminal = GhosttyTerminal::new(5, 20, 100).expect("terminal");
    terminal.vt_write(b"\x1b[4m\x1b[58;2;255;0;0mU");
    terminal.flush();
    let dumped = terminal.dump_grid();
    let cell = &dumped.visible[0];
    assert!(cell.underline, "SGR 4 must set underline");
    assert_eq!(
        cell.underline_color,
        GhosttyTerminal::color_to_float(libghostty_vt::color::Rgb { r: 255, g: 0, b: 0 }),
        "SGR 58 must set the underline color"
    );
}

#[test]
pub(crate) fn underline_color_falls_back_to_foreground() {
    let mut terminal = GhosttyTerminal::new(5, 20, 100).expect("terminal");
    terminal.vt_write(b"\x1b[4m\x1b[31mV");
    terminal.flush();
    let dumped = terminal.dump_grid();
    let cell = &dumped.visible[0];
    assert!(cell.underline);
    assert_eq!(
        cell.underline_color, cell.foreground,
        "unset SGR 58 must fall back to the resolved foreground"
    );
}

/// SGR 53 上划线进入快照（与 SGR 58 用例对称的端到端覆盖）。
#[test]
pub(crate) fn sgr53_overline_reaches_dumped_grid() {
    let mut terminal = GhosttyTerminal::new(5, 20, 100).expect("terminal");
    terminal.vt_write(b"\x1b[53mO");
    terminal.flush();
    let dumped = terminal.dump_grid();
    let cell = &dumped.visible[0];
    assert!(cell.overline, "SGR 53 must set overline");
}

/// SGR 3 斜体进入快照：斜体缺失首先排除 VT 层，回应对“斜体无法显示”。
#[test]
pub(crate) fn sgr3_italic_reaches_dumped_grid() {
    let mut terminal = GhosttyTerminal::new(5, 20, 100).expect("terminal");
    terminal.vt_write(b"\x1b[3mI");
    terminal.flush();
    let dumped = terminal.dump_grid();
    let cell = &dumped.visible[0];
    assert_eq!(cell.codepoint, 'I' as u32);
    assert!(cell.italic, "SGR 3 must set italic");
}

/// SGR 31 红色前景进入快照：颜色缺失首先排除 VT 层，回应对“颜色只显示背景”。
#[test]
pub(crate) fn sgr31_red_foreground_reaches_dumped_grid() {
    let mut terminal = GhosttyTerminal::new(5, 20, 100).expect("terminal");
    terminal.vt_write(b"\x1b[31mR");
    terminal.flush();
    let dumped = terminal.dump_grid();
    let cell = &dumped.visible[0];
    assert_eq!(cell.codepoint, 'R' as u32);
    // 默认主题调色板索引 1，非纯红：断言有效调色板色即证明链路。
    // 色值取自默认调色板单源，不手写。
    assert_eq!(
        cell.foreground,
        GhosttyTerminal::color_to_float(crate::terminal::theme::default_dark().palette.ansi[1]),
        "SGR 31 must resolve to palette index 1"
    );
}

pub(crate) fn style_with_flags() -> Style {
    Style {
        bold: true,
        italic: true,
        faint: true,
        blink: false,
        inverse: true,
        invisible: false,
        strikethrough: true,
        overline: true,
        underline: Underline::Double,
        fg_color: StyleColor::None,
        bg_color: StyleColor::None,
        underline_color: StyleColor::None,
    }
}

#[test]
pub(crate) fn pack_style_flags_sets_expected_bits() {
    let flags = GhosttyTerminal::pack_style_flags(&style_with_flags());
    assert_ne!(flags & (1 << cell_flags::BOLD), 0, "bold bit");
    assert_ne!(flags & (1 << cell_flags::ITALIC), 0, "italic bit");
    assert_ne!(flags & (1 << cell_flags::REVERSE), 0, "reverse bit");
    assert_ne!(flags & (1 << cell_flags::UNDERLINE), 0, "underline bit");
    assert_ne!(
        flags & (1 << cell_flags::DOUBLE_UNDERLINE),
        0,
        "double underline bit"
    );
    assert_ne!(
        flags & (1 << cell_flags::STRIKETHROUGH),
        0,
        "strikethrough bit"
    );
    assert_ne!(flags & (1 << cell_flags::OVERLINE), 0, "overline bit");
    assert_ne!(flags & (1 << cell_flags::FAINT), 0, "faint bit");
    assert_eq!(
        flags & (1 << cell_flags::CONCEAL),
        0,
        "conceal bit stays clear for a visible style"
    );
    let concealed = Style {
        invisible: true,
        ..Default::default()
    };
    assert_eq!(
        GhosttyTerminal::pack_style_flags(&concealed),
        1 << cell_flags::CONCEAL
    );
}

#[test]
pub(crate) fn pack_style_flags_marks_an_explicit_underline_color() {
    // 显式 SGR 58 与「未设置、沿用前景」必须可区分：二者颜色可以恰好相等。
    let plain = Style::default();
    assert_eq!(
        GhosttyTerminal::pack_style_flags(&plain) & (1 << cell_flags::UNDERLINE_COLOR_EXPLICIT),
        0
    );
    let explicit = Style {
        underline_color: StyleColor::Palette(1u8.into()),
        ..Default::default()
    };
    assert_ne!(
        GhosttyTerminal::pack_style_flags(&explicit) & (1 << cell_flags::UNDERLINE_COLOR_EXPLICIT),
        0,
        "显式下划线色必须置位"
    );
}

#[test]
pub(crate) fn pack_style_flags_double_underline_sets_underline_too() {
    // 双下划线必须同时置上普通下划线位，着色器的高亮路径才会
    // 把该单元当作带下划线处理。
    let flags = GhosttyTerminal::pack_style_flags(&style_with_flags());
    let both = (1 << cell_flags::UNDERLINE) | (1 << cell_flags::DOUBLE_UNDERLINE);
    assert_eq!(flags & both, both);
}

#[test]
pub(crate) fn pack_style_flags_default_style_is_zero() {
    let flags = GhosttyTerminal::pack_style_flags(&Style::default());
    assert_eq!(flags, 0);
}

#[test]
pub(crate) fn pack_style_flags_plain_underline_sets_only_underline_bit() {
    let style = Style {
        underline: Underline::Single,
        ..Default::default()
    };
    let flags = GhosttyTerminal::pack_style_flags(&style);
    assert_eq!(flags, 1 << cell_flags::UNDERLINE);
}

#[test]
pub(crate) fn pack_style_flags_curly_dashed_dotted_keep_underline_without_double() {
    // 对标上游下划线样式回归：Curly/Dashed/Dotted 必须保留下划线，
    // 且不得误置双下划线位。
    for underline in [Underline::Curly, Underline::Dashed, Underline::Dotted] {
        let style = Style {
            underline,
            ..Default::default()
        };
        let flags = GhosttyTerminal::pack_style_flags(&style);
        assert_eq!(
            flags & (1 << cell_flags::UNDERLINE),
            1 << cell_flags::UNDERLINE,
            "underline bit must survive"
        );
        assert_eq!(
            flags & (1 << cell_flags::DOUBLE_UNDERLINE),
            0,
            "double bit must stay clear"
        );
    }
    for (underline, bit) in [
        (Underline::Curly, cell_flags::CURLY_UNDERLINE),
        (Underline::Dotted, cell_flags::DOTTED_UNDERLINE),
        (Underline::Dashed, cell_flags::DASHED_UNDERLINE),
    ] {
        let style = Style {
            underline,
            ..Default::default()
        };
        assert_eq!(
            GhosttyTerminal::pack_style_flags(&style) & (1 << bit),
            1 << bit,
            "{underline:?} must map to its own decoration bit"
        );
    }
}

/// 未超上限的 OSC 52 负载原样交付。
#[test]
pub(crate) fn clipboard_payload_under_the_cap_is_untouched() {
    let payload = b"hello";
    let (cut, truncated) = super::run::truncate_clipboard_payload(payload);
    assert!(!truncated);
    assert_eq!(cut, payload);
}

/// 恰好等于上限也不算截断：边界是「大于上限」而非「大于等于」。
#[test]
pub(crate) fn clipboard_payload_at_the_cap_is_untouched() {
    let payload = vec![b'a'; MAX_CLIPBOARD_PAYLOAD_BYTES];
    let (cut, truncated) = super::run::truncate_clipboard_payload(&payload);
    assert!(!truncated);
    assert_eq!(cut.len(), MAX_CLIPBOARD_PAYLOAD_BYTES);
}

/// 截断必须落在字符边界：切在多字节序列中间时，`from_utf8_lossy` 会补一个 U+FFFD，
/// 用户拿到的剪贴板末尾就凭空多一个替换符。
#[test]
pub(crate) fn clipboard_payload_truncates_on_a_char_boundary() {
    // 4 字节字符的起始位置刻意让上限落在它的第 3 个字节上（续字节）。
    let mut payload = vec![b'a'; MAX_CLIPBOARD_PAYLOAD_BYTES - 2];
    payload.extend_from_slice("😀".as_bytes());
    let (cut, truncated) = super::run::truncate_clipboard_payload(&payload);
    assert!(truncated);
    assert_eq!(
        cut.len(),
        MAX_CLIPBOARD_PAYLOAD_BYTES - 2,
        "必须退到字符起始处，不得切在续字节上"
    );
    assert!(
        !String::from_utf8_lossy(cut).contains('\u{FFFD}'),
        "截断结果不得含替换符"
    );
}

/// 回归钉：OSC 52 的两类告警必须按窗口汇总，并带上窗口内累计的次数。
///
/// 两者都在可被程序洪泛的路径上：负载截断随每次超限的 OSC 52 写入发生，写入丢弃
/// 随每次通道满发生。旧实现逐条记一行，程序洪泛时会把 logcat 刷满；而只限频不
/// 计数则让「刷了多少」不可见。
#[test]
pub(crate) fn osc52_diagnostics_are_aggregated_per_window() {
    let truncation_log = crate::slow_log::CountedLogThrottle::new();
    assert_eq!(
        super::run::warn_payload_truncated(&truncation_log),
        Some(1),
        "首条必须可见，且带上窗口内累计的截断次数"
    );
    assert_eq!(
        super::run::warn_payload_truncated(&truncation_log),
        None,
        "窗口内的再次截断不得再输出一行"
    );
    assert_eq!(
        truncation_log.pending_count(),
        1,
        "窗口内截断的次数须攒着下次一并交出，不得丢弃"
    );

    let drop_log = crate::slow_log::CountedLogThrottle::new();
    assert_eq!(
        super::run::warn_clipboard_dropped(&drop_log),
        Some(1),
        "首条必须可见，且带上窗口内累计的丢弃次数"
    );
    assert_eq!(
        super::run::warn_clipboard_dropped(&drop_log),
        None,
        "窗口内的再次丢弃不得再输出一行"
    );
    assert_eq!(
        drop_log.pending_count(),
        1,
        "窗口内丢弃的次数须攒着下次一并交出，不得丢弃"
    );
}

/// 行缓存必须与发布帧共用同一块内存。
///
/// 整网格约 184KB（24×80），缓存另存一份等于每帧多一次整网格分配与拷贝；
/// 内容断言看不出拷贝（克隆出来的内容逐字节相同），只有比对内存身份才判得出来。
#[test]
pub(crate) fn row_cache_shares_the_published_frame() {
    let mut cache = RowCache::new();
    let cell: CellData = bytemuck::Zeroable::zeroed();
    let frame = Arc::new(vec![cell]);
    cache.store(&frame, std::iter::once(0..frame.len()).collect(), 1);
    assert!(
        Arc::ptr_eq(&cache.cells, &frame),
        "行缓存必须持有与发布帧同一块内存，不得是拷贝"
    );
}

/// 平移复用标记：向下滚 delta 行时只有底部 delta 行无旧内容，向上滚反之；
/// 平移量超过行数时整屏都须重抽。
#[test]
pub(crate) fn shift_reusable_marks_only_exposed_rows() {
    assert_eq!(
        RowCache::shift_reusable(2, 5),
        vec![true, true, true, false, false]
    );
    assert_eq!(
        RowCache::shift_reusable(-1, 5),
        vec![false, true, true, true, true]
    );
    assert_eq!(RowCache::shift_reusable(9, 3), vec![false, false, false]);
    assert_eq!(RowCache::shift_reusable(0, 3), vec![true, true, true]);
}

/// 同批写入后取快照，不得吃掉共享渲染状态的脏位导致随后 cell-data 帧漏更新。
///
/// 判别力：`build_snapshot` 若另建 `RenderState`，其 `update` 会消费终端的全局
/// 脏位；`build_cell_data` 随后看不到变化，复用旧行缓存并跳过推送。
#[test]
pub(crate) fn snapshot_shares_render_state_with_cell_data() {
    let mut terminal = Terminal::new(10, 5).expect("terminal");
    let mut extractors = RenderExtractors::new().expect("extractors");
    let alt_screen = Arc::new(AtomicBool::new(false));
    let mouse_tracking = Arc::new(AtomicBool::new(false));
    let mirrors = super::rendering::ScreenMirrors {
        alt_screen: &alt_screen,
        mouse_tracking: &mouse_tracking,
    };
    let foreground = [1.0; 4];
    let background = [0.0, 0.0, 0.0, 1.0];

    // 首帧建立行缓存并清掉初始脏位。
    GhosttyTerminal::build_cell_data(&terminal, foreground, background, &mirrors, &mut extractors)
        .expect("initial cell data");

    // 模拟同批先 Write 再 TakeSnapshot 的同步顺序。
    terminal.vt_write(b"X");
    let snapshot =
        GhosttyTerminal::build_snapshot(&terminal, foreground, background, &mut extractors);
    assert_eq!(
        snapshot.cells[0].codepoint,
        u32::from('X'),
        "快照必须看到同批写入"
    );

    let (cells, _, changed) = GhosttyTerminal::build_cell_data(
        &terminal,
        foreground,
        background,
        &mirrors,
        &mut extractors,
    )
    .expect("cell data after snapshot");
    assert!(changed, "写入后的 cell-data 帧必须判为变化并推送");
    assert!(
        cells
            .iter()
            .any(|cell| cell.row == 0 && cell.col == 0 && cell.codepoint == u32::from('X')),
        "快照后的 cell-data 仍须包含新写入的 X"
    );
}

/// 上游迭代器构造失败必须让 `RenderExtractors::new()` 交出 `None`。
///
/// 判别力：构造失败若被折成「带着空迭代器继续」，VT 线程会以空网格继续渲染，
/// 表现为「终端一直不显示内容」而非「启动即出声」——静默降级比明确失败难查得多。
/// `new_iterator` 是这条契约的唯一实现点，四个上游构造器共用它。
#[test]
pub(crate) fn extractor_construction_failure_is_not_downgraded_to_a_default() {
    assert_eq!(
        super::new_iterator("Probe", || Ok::<u32, String>(7)),
        Some(7),
        "构造成功必须原样交出构造出的值"
    );
    assert_eq!(
        super::new_iterator("Probe", || Err::<u32, String>("boom".to_owned())),
        None,
        "构造失败必须交出 None，不得折成默认值让 VT 线程静默降级"
    );
}
