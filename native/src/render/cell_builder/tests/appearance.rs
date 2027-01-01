use super::*;
use crate::render::{INSTANCE_DEFAULT_BACKGROUND, INSTANCE_ELEVATED_BACKGROUND};

/// 无反显/高亮时，普通单元保持自身颜色。
#[test]
fn plain_cell_keeps_colors() {
    let cells = vec![cell_data(
        0,
        0,
        'A',
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        0,
    )];
    let instances = build(&cells, CellCursor::default(), &[]);
    assert_eq!(instances.len(), 1);
    assert_eq!(instances[0].foreground_color(), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(instances[0].background_color(), [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(instances[0].flags, 0.0);
}

/// SGR 7 反显交换前景与背景。
#[test]
fn reverse_swaps_foreground_background() {
    let cells = vec![cell_data(
        0,
        0,
        'A',
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        1 << cell_flags::REVERSE,
    )];
    let instances = build(&cells, CellCursor::default(), &[]);
    assert_eq!(instances[0].foreground_color(), [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(instances[0].background_color(), [1.0, 0.0, 0.0, 1.0]);
}

/// SGR 1/3 bold+italic 标志传到 GPU 实例（shader 样式位）。
#[test]
fn bold_italic_flags_reach_instance() {
    let flags = (1 << cell_flags::BOLD) | (1 << cell_flags::ITALIC);
    let cells = vec![cell_data(
        0,
        0,
        'I',
        [1.0, 1.0, 1.0, 1.0],
        [0.0, 0.0, 0.0, 1.0],
        flags,
    )];
    let instances = build(&cells, CellCursor::default(), &[]);
    assert_eq!(
        instances[0].flags, flags as f32,
        "bold+italic flags must reach the instance"
    );
    assert!(
        instances[0].atlas_size[0] > 0.0 && instances[0].atlas_size[1] > 0.0,
        "styled cell must carry a real atlas quad, not a blank fallback"
    );
}

/// 负左边距字形向左溢出时同样生成只画墨迹的溢出四边形。
#[test]
fn left_overhanging_glyph_gets_ink_only_overflow_quad() {
    let font_pipeline = crate::render::font::FontPipeline::new(1024, 1024, 14.0);
    let (cell_width, cell_height) = font_pipeline.cell_metrics();
    let instance = crate::render::CellInstance {
        quad_origin: [cell_width, 0.0],
        atlas_offset: [0.0, 0.0],
        atlas_size: [16.0 / 1024.0, 16.0 / 1024.0],
        foreground: crate::render::pack_color([1.0; 4]),
        background: 0,
        underline_color: 0,
        quad_size: [cell_width, cell_height],
        flags: 0,
        bearing: [-4.0, 0.0],
    };
    let mut overflows = Vec::new();
    font_pipeline.glyph_overflow_instances(&instance, &mut overflows);
    let left = overflows
        .iter()
        .find(|quad| quad.quad_origin[0] < cell_width)
        .expect("left overflow quad");
    assert_eq!(left.quad_origin[0], cell_width - 4.0);
    assert_eq!(left.quad_size[0], 4.0);
    assert_eq!(left.bearing[0], 0.0);
    assert_eq!(left.background, 0);
    assert_ne!(left.flags & crate::render::INSTANCE_INK_ONLY, 0);
}

/// 合成粗体比单元格宽时：本格四边形保持单元格几何，溢出墨迹由行末的补充四边形承载。
#[test]
fn synthetic_bold_glyph_is_not_clipped_by_cell_width() {
    let cells = vec![cell_data(
        0,
        0,
        'A',
        [1.0; 4],
        [0.0; 4],
        1 << cell_flags::BOLD,
    )];
    let mut font_pipeline = crate::render::font::FontPipeline::new(1024, 1024, 14.0);
    let (cell_width, cell_height) = font_pipeline.cell_metrics();
    let mut cache = CachedInstances::new(1, 1);
    let result = cache.rebuild(
        &cells,
        CellInstanceConfig {
            rows: 1,
            cols: 1,
            grid_cell_width: cell_width,
            grid_cell_height: cell_height,
            cursor: CellCursor::default(),
            search_highlights: &[],
            default_background: [0.0; 4],
        },
        &mut font_pipeline,
        None,
    );
    assert!(result.is_some(), "build should succeed");
    let instances = cache.instances();
    assert_eq!(
        instances.len(),
        2,
        "溢出部分必须单独成一个补充四边形，排在本格之后"
    );
    let glyph_instance = instances[0];
    let overflow = instances[1];
    let glyph_width = glyph_instance.atlas_size[0] * font_pipeline.atlas_width as f32;
    assert!(
        glyph_width > cell_width,
        "test requires an overflowing synthetic bold glyph, got {glyph_width} <= {cell_width}",
    );
    assert_eq!(
        glyph_instance.quad_size[0], cell_width,
        "加宽本格四边形会把本格底色铺到邻格",
    );
    // 溢出四边形覆盖位图超出单元格的部分，且只画墨迹（不铺底色）。
    assert_eq!(overflow.quad_origin[0], cell_width);
    assert_eq!(
        overflow.quad_size[0],
        glyph_instance.bearing[0] + glyph_width - cell_width,
        "溢出四边形必须盖住位图越过单元格右缘的部分",
    );
    assert_eq!(
        overflow.background, 0,
        "溢出部分落在邻格里，不得铺本格的底色",
    );
    assert_ne!(
        overflow.flags & crate::render::INSTANCE_INK_ONLY,
        0,
        "溢出四边形必须只画墨迹",
    );

    let glyph = font_pipeline
        .glyph_information_styled('A', true, false)
        .expect("synthetic bold A");
    let overlay = font_pipeline.shaped_overlay_instance(
        &glyph,
        crate::render::font::OverlayQuad {
            origin: [0.0; 2],
            size: [cell_width, cell_height],
            foreground: [1.0; 4],
            background: [0.0; 4],
            deco: [0.0; 4],
            flags: 0,
        },
        cell_height,
    );
    assert_eq!(
        overlay.quad_size[0], cell_width,
        "加宽叠加四边形会把叠加层底色铺到邻格",
    );
    assert_ne!(
        overlay.flags & crate::render::INSTANCE_INK_ONLY,
        0,
        "叠加层只画墨迹，不得铺底色盖住主体字形",
    );
    let mut overlay_overflows = Vec::new();
    font_pipeline.glyph_overflow_instances(&overlay, &mut overlay_overflows);
    let overlay_overflow = overlay_overflows
        .first()
        .copied()
        .expect("叠加字形的溢出部分同样要有补充四边形");
    assert_eq!(overlay_overflow.quad_origin[0], cell_width);
    assert_eq!(
        overlay_overflow.quad_size[0],
        overlay.bearing[0] + glyph.width as f32 - cell_width,
        "叠加字形的溢出四边形必须盖住位图越过单元格右缘的部分",
    );
}

/// SGR 8 隐藏单元只保留背景，不生成字形或文字装饰。
#[test]
fn concealed_cell_emits_background_without_glyph() {
    let cells = vec![
        cell_data(0, 0, 'A', [1.0; 4], [0.0; 4], 0),
        cell_data(
            0,
            1,
            'H',
            [1.0; 4],
            [0.25, 0.5, 0.75, 1.0],
            (1 << 9) | (1 << cell_flags::UNDERLINE),
        ),
    ];
    let instances = build(&cells, CellCursor::default(), &[]);
    let concealed = instances
        .iter()
        .find(|instance| instance.quad_origin[0] > 0.0)
        .expect("concealed cell must keep its background quad");
    assert_eq!(concealed.atlas_size, [0.0; 2]);
    assert_eq!(
        concealed.background_color(),
        [64.0 / 255.0, 128.0 / 255.0, 191.0 / 255.0, 1.0]
    );
    assert_eq!(concealed.flags, 0.0, "hidden text must emit no decorations");
}

/// SGR 58 下划线颜色传到 GPU 实例，供 shader 装饰遍使用。
#[test]
fn underline_color_reaches_instance() {
    let mut decorated = cell_data(
        0,
        0,
        'U',
        [1.0, 1.0, 1.0, 1.0],
        [0.0, 0.0, 0.0, 1.0],
        (1 << cell_flags::UNDERLINE) | (1 << cell_flags::UNDERLINE_COLOR_EXPLICIT),
    );
    decorated.underline_color =
        crate::terminal::ghostty_terminal::pack_cell_color([1.0, 0.0, 0.0, 1.0]);
    let instances = build(&[decorated], CellCursor::default(), &[]);
    assert_eq!(
        instances[0].underline_color_value(),
        [1.0, 0.0, 0.0, 1.0],
        "SGR 58 color must reach the instance deco channel"
    );
}

/// alpha >= 128 的搜索高亮先交换前景/背景，再混合背景。
#[test]
fn search_highlight_swaps_and_blends() {
    let cells = vec![cell_data(
        2,
        3,
        'D',
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        0,
    )];
    let hl = SearchHighlight {
        row: 2,
        start_col: 3,
        end_col_exclusive: 4,
        color: [0xFF, 0xFF, 0x00, 0xFF], // 不透明黄
    };
    let instances = build(&cells, CellCursor::default(), &[hl]);
    // alpha >= 128 → 交换前景/背景，随后 background = blend(background, yellow, alpha=1) = yellow。
    assert_eq!(
        instances[0].foreground_color(),
        [0.0, 0.0, 1.0, 1.0],
        "highlight swaps foreground→background"
    );
    assert_eq!(
        instances[0].background_color(),
        [1.0, 1.0, 0.0, 1.0],
        "blend with opaque yellow"
    );
}

/// alpha 低于 128 的高亮只混合、不交换。
#[test]
fn search_highlight_blends_without_swap() {
    let cells = vec![cell_data(
        0,
        0,
        'E',
        [0.0, 0.0, 0.0, 1.0],
        [1.0, 1.0, 1.0, 1.0],
        0,
    )];
    let hl = SearchHighlight {
        row: 0,
        start_col: 0,
        end_col_exclusive: 1,
        color: [0xFF, 0x00, 0x00, 0x7F], // alpha ~0.5 的红（低于 128 交换阈值）
    };
    let instances = build(&cells, CellCursor::default(), &[hl]);
    assert_eq!(
        instances[0].foreground_color(),
        [0.0, 0.0, 0.0, 1.0],
        "foreground unchanged below alpha 128"
    );
    // background = white * (1-a) + red * a，其中 a = 0x7F/255
    let alpha = GhosttyTerminal::byte_to_float(0x7F);
    let expected = 1.0 - alpha;
    assert!(
        (instances[0].background_color()[0] - 1.0).abs() < 1e-5,
        "red channel keeps base white"
    );
    assert!((instances[0].background_color()[1] - expected).abs() < 1e-5);
    assert!((instances[0].background_color()[2] - expected).abs() < 1e-5);
}

/// 方块光标整格反色（termux `invertCursorTextColor`）：
/// 背景取不透明光标色，文字取原格背景色，二者不得同色。
#[test]
fn block_cursor_paints_background_keeps_foreground() {
    let cells = vec![cell_data(
        5,
        5,
        'F',
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        0,
    )];
    let cursor = CellCursor {
        row: 5,
        col: 5,
        visible: true,
        style: CursorStyle::Block,
        color: [0.0, 1.0, 0.0, 1.0],
    };
    let instances = build(&cells, cursor, &[]);
    assert_eq!(
        instances[0].foreground_color(),
        [0.0, 0.0, 1.0, 1.0],
        "block cursor text takes the cell background color (inverted)"
    );
    assert_eq!(
        instances[0].background_color(),
        [0.0, 1.0, 0.0, 1.0],
        "block cursor background is the opaque cursor color"
    );
}

/// 方块光标恒为整格矩形（spec cursor-rendering「方块光标按整格几何」）：
/// 不随格内字形变高变矮，也不越过行界。
#[test]
fn block_cursor_quad_is_the_whole_cell() {
    const FG: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
    const BG: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

    let cell_width = 1024.0 / 80.0;
    let cell_height = 1024.0 / 24.0;
    let cursor = CellCursor {
        row: 0,
        col: 0,
        visible: true,
        style: CursorStyle::Block,
        color: [0.0, 1.0, 0.0, 1.0],
    };
    let cases = [
        ("空白", cell_data(0, 0, ' ', FG, BG, 0), 1u32),
        ("码点 0", cell_data(0, 0, '\0', FG, BG, 0), 1),
        ("升部", cell_data(0, 0, 'b', FG, BG, 0), 1),
        ("降部", cell_data(0, 0, 'g', FG, BG, 0), 1),
        ("宽字符", cell_data(0, 0, '中', FG, BG, 0), 2),
    ];
    for (name, mut cell, width) in cases {
        cell.width = width;
        let instances = build(&[cell], cursor, &[]);
        assert_eq!(
            instances[0].quad_origin,
            [0.0, 0.0],
            "{name}: 光标盒顶边即单元顶边"
        );
        assert_eq!(
            instances[0].quad_size,
            [cell_width * width as f32, cell_height],
            "{name}: 光标盒必须等于整格"
        );
    }
}

/// 双宽单元的字形位图在 2 格盒内水平居中，而不是贴着左边缘。
///
/// 判别力：回退字形的位图通常比两格窄，贴左时左边距等于字体自带的 left side
/// bearing（CJK 常为 0）；居中是 `(盒宽 - 位图宽) / 2`。两条断言都要有：
/// 只断言「不等于原左边距」会在位图恰好居中时误判，只断言居中值则说明不了
/// 旧行为被改掉。
#[test]
fn wide_cell_centers_the_glyph_bitmap() {
    const FG: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
    const BG: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
    let cell_width = 1024.0 / 80.0;
    let mut font_pipeline = crate::render::font::FontPipeline::new(1024, 1024, 14.0);
    let glyph = font_pipeline
        .glyph_information('中')
        .expect("CJK 字形必须可解析");
    let mut cache = CachedInstances::new(24, 80);
    let mut cell = cell_data(0, 0, '中', FG, BG, 0);
    cell.width = 2;
    let built = cache.rebuild(
        &[cell],
        CellInstanceConfig {
            rows: 24,
            cols: 80,
            grid_cell_width: cell_width,
            grid_cell_height: 1024.0 / 24.0,
            cursor: CellCursor::default(),
            search_highlights: &[],
            default_background: [0.0; 4],
        },
        &mut font_pipeline,
        None,
    );
    assert!(built.is_some(), "build should succeed");
    let instance = cache
        .instances()
        .iter()
        .find(|instance| instance.atlas_size[0] > 0.0)
        .expect("宽字符必须发出字形实例");
    let expected = (cell_width * 2.0 - glyph.width as f32) / 2.0;
    assert!(
        (instance.bearing[0] - expected).abs() < 0.01,
        "双宽字形必须居中：bearing={} expected={expected}",
        instance.bearing[0]
    );
}

/// 单宽单元不得被居中逻辑影响：左边距仍是字体自带的 left side bearing。
#[test]
fn narrow_cell_keeps_the_font_side_bearing() {
    const FG: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
    const BG: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
    let mut font_pipeline = crate::render::font::FontPipeline::new(1024, 1024, 14.0);
    let glyph = font_pipeline.glyph_information('H').expect("H 必须可解析");
    let mut cache = CachedInstances::new(24, 80);
    let built = cache.rebuild(
        &[cell_data(0, 0, 'H', FG, BG, 0)],
        CellInstanceConfig {
            rows: 24,
            cols: 80,
            grid_cell_width: 1024.0 / 80.0,
            grid_cell_height: 1024.0 / 24.0,
            cursor: CellCursor::default(),
            search_highlights: &[],
            default_background: [0.0; 4],
        },
        &mut font_pipeline,
        None,
    );
    assert!(built.is_some(), "build should succeed");
    let instance = cache
        .instances()
        .iter()
        .find(|instance| instance.atlas_size[0] > 0.0)
        .expect("H 必须发出字形实例");
    assert!(
        (instance.bearing[0] - glyph.placement.left as f32).abs() < 0.01,
        "单宽字形的左边距必须原样保留"
    );
}

/// 空单元格（空格）只发背景四边形，绝不发字形实例。
#[test]
fn empty_cell_emits_background_quad() {
    let cells = vec![cell_data(
        0,
        0,
        ' ',
        [0.9, 0.9, 0.9, 1.0],
        [0.1, 0.1, 0.1, 1.0],
        0,
    )];
    let instances = build(&cells, CellCursor::default(), &[]);
    assert_eq!(instances.len(), 1);
    assert_eq!(
        instances[0].atlas_size, [0.0; 2],
        "no glyph UVs for a space"
    );
    assert_eq!(
        instances[0].background_color(),
        crate::render::pack_color([0.1, 0.1, 0.1, 1.0])
    );
}

/// 竖线光标在空单元格必须是左侧细竖条，而非整格方块。
#[test]
fn bar_cursor_on_empty_cell_is_thin_vertical() {
    let cursor = CellCursor {
        row: 0,
        col: 5,
        visible: true,
        style: crate::terminal::ghostty_terminal::CursorStyle::Bar,
        color: [1.0, 1.0, 1.0, 1.0],
    };
    let cells = vec![cell_data(0, 5, '\0', [1.0; 4], [0.0; 4], 0)];
    let instances = build(&cells, cursor, &[]);
    assert_eq!(instances.len(), 1, "empty bar cursor emits one quad");
    let cell_width = 1024.0 / 80.0;
    let cell_height = 1024.0 / 24.0;
    let width = instances[0].quad_size[0];
    let height = instances[0].quad_size[1];
    let origin_y = instances[0].quad_origin[1];
    assert!(
        width <= cell_width * 0.5,
        "bar width {width} must stay thin within cell {cell_width}"
    );
    assert!(
        width >= CURSOR_MARKER_MINIMUM_THICKNESS - 0.01,
        "bar width {width} must stay visible"
    );
    assert!(
        height >= CURSOR_MARKER_MINIMUM_THICKNESS - 0.01,
        "bar height {height} must stay visible"
    );
    assert!(
        origin_y >= 0.0 && origin_y + height <= cell_height + 0.5,
        "bar spans y [{origin_y}, {}] but row 0 ends at {cell_height}",
        origin_y + height
    );
    assert!(
        (instances[0].quad_origin[0] - 5.0 * cell_width).abs() <= 0.5,
        "bar must sit at the cell left edge"
    );
}
/// 下划线光标在空单元格必须是底部细横条，而非整格方块。
#[test]
fn underline_cursor_on_empty_cell_is_thin_horizontal() {
    let cursor = CellCursor {
        row: 0,
        col: 7,
        visible: true,
        style: crate::terminal::ghostty_terminal::CursorStyle::Underline,
        color: [1.0, 1.0, 1.0, 1.0],
    };
    let cells = vec![cell_data(0, 7, '\0', [1.0; 4], [0.0; 4], 0)];
    let instances = build(&cells, cursor, &[]);
    assert_eq!(instances.len(), 1, "empty underline cursor emits one quad");
    let cell_width = 1024.0 / 80.0;
    let cell_height = 1024.0 / 24.0;
    let width = instances[0].quad_size[0];
    let height = instances[0].quad_size[1];
    assert!(
        (width - cell_width).abs() <= 0.5,
        "underline width {width} must span the cell {cell_width}"
    );
    assert!(
        height <= cell_height * 0.5,
        "underline height {height} must stay thin within cell {cell_height}"
    );
    let bottom = instances[0].quad_origin[1] + height;
    assert!(
        bottom <= cell_height + 0.5,
        "underline bottom {bottom} must stay inside row 0 ({cell_height})"
    );
}
/// 非默认底色（选区/SGR 48）或带装饰的空白格 + 细光标：标记之外必须另铺
/// 整格四边形，否则全量帧的 Clear 会把格内底色与下划线抹掉、只留细条。
#[test]
fn thin_cursor_on_tinted_blank_cell_keeps_cell_background() {
    let cursor = CellCursor {
        row: 0,
        col: 3,
        visible: true,
        style: crate::terminal::ghostty_terminal::CursorStyle::Bar,
        color: [1.0, 1.0, 1.0, 1.0],
    };
    let tint = [0.2, 0.4, 0.6, 1.0];
    let flags = 1 << cell_flags::UNDERLINE;
    let cells = vec![cell_data(0, 3, ' ', [1.0; 4], tint, flags)];
    let instances = build(&cells, cursor, &[]);
    assert_eq!(
        instances.len(),
        2,
        "tinted blank cell needs a full-cell quad plus the bar marker"
    );
    let cell_width = 1024.0 / 80.0;
    let cell_height = 1024.0 / 24.0;
    assert_eq!(
        instances[0].background_color(),
        crate::render::pack_color(tint),
        "cell tint must survive"
    );
    assert_eq!(instances[0].quad_size, [cell_width, cell_height]);
    assert_eq!(
        instances[0].flags & 0xFFFF,
        flags,
        "decoration must survive"
    );
    assert_ne!(
        instances[0].flags & crate::render::INSTANCE_ELEVATED_BACKGROUND,
        0,
        "光标所在格底色必须在普通负层图像之上重铺"
    );
    assert!(
        instances[1].quad_size[0] < cell_width * 0.5,
        "second quad is the thin bar marker"
    );
}

/// 默认底色与光标/选区/高亮底色须分别打上游层位，供拆层通道决定丢弃。
#[test]
fn layer_flags_distinguish_default_and_elevated_backgrounds() {
    let black = [0.0; 4];
    let cells = vec![
        cell_data(0, 0, 'A', [1.0; 4], black, 0),
        cell_data(0, 1, 'B', [1.0; 4], black, 1 << cell_flags::SELECTED),
        cell_data(0, 2, 'C', [1.0; 4], [0.2, 0.3, 0.4, 1.0], 0),
    ];
    let instances = build(&cells, CellCursor::default(), &[]);
    assert_eq!(instances.len(), 3);
    assert_ne!(
        instances[0].flags & INSTANCE_DEFAULT_BACKGROUND,
        0,
        "普通文本格默认底色必须标记"
    );
    assert_eq!(instances[0].flags & INSTANCE_ELEVATED_BACKGROUND, 0);
    assert_ne!(instances[1].flags & INSTANCE_DEFAULT_BACKGROUND, 0);
    assert_ne!(
        instances[1].flags & INSTANCE_ELEVATED_BACKGROUND,
        0,
        "选区反选格底色必须标记为高亮层"
    );
    assert_eq!(instances[2].flags & INSTANCE_DEFAULT_BACKGROUND, 0);
    assert_eq!(instances[2].flags & INSTANCE_ELEVATED_BACKGROUND, 0);
}

/// 空白网格不再为每格发射背景四边形，实例数只随有效字符增长。
#[test]
fn blank_default_cells_do_not_emit_instances() {
    let mut cells = vec![cell_data(0, 0, 'A', [1.0; 4], [0.0; 4], 0)];
    for col in 1..80 {
        cells.push(cell_data(0, col, '\0', [1.0; 4], [0.0; 4], 0));
    }
    let instances = build(&cells, CellCursor::default(), &[]);
    assert_eq!(
        instances.len(),
        1,
        "only the glyph cell should emit an instance"
    );
}

/// 空白格只有与清除色一致且无光标/装饰时才可省略背景四边形。
#[test]
fn blank_cell_quad_skipped_only_when_clear_color_and_undecorated() {
    let background = [0.1, 0.2, 0.3, 1.0];
    assert!(!blank_cell_needs_quad(0, false, background, background));
    assert!(blank_cell_needs_quad(0, true, background, background));
    assert!(blank_cell_needs_quad(
        1 << cell_flags::UNDERLINE,
        false,
        background,
        background
    ));
    assert!(blank_cell_needs_quad(
        0,
        false,
        [0.1, 0.2, 0.4, 1.0],
        background
    ));
}

/// 非空单元格竖线光标：字形保持原文色并追加一枚标记。
#[test]
fn bar_cursor_on_glyph_cell_emits_glyph_plus_marker() {
    let cursor = CellCursor {
        row: 0,
        col: 0,
        visible: true,
        style: crate::terminal::ghostty_terminal::CursorStyle::Bar,
        color: [1.0, 1.0, 1.0, 1.0],
    };
    let cells = vec![cell_data(
        0,
        0,
        'A',
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 0.0, 1.0],
        0,
    )];
    let instances = build(&cells, cursor, &[]);
    assert_eq!(
        instances.len(),
        2,
        "bar cursor on a glyph emits the glyph plus one marker"
    );
    assert_eq!(
        instances[0].foreground_color(),
        [1.0, 0.0, 0.0, 1.0],
        "glyph keeps its own foreground under a bar cursor"
    );
    assert_eq!(
        instances[0].background_color(),
        [0.0, 0.0, 0.0, 1.0],
        "glyph keeps its own background under a bar cursor"
    );
    assert_eq!(
        instances[1].atlas_size,
        [0.0, 0.0],
        "marker is a solid color quad without glyph content"
    );
    assert!(
        instances[1].quad_size[0] <= instances[0].quad_size[0] * 0.5,
        "marker must stay thin relative to the glyph quad"
    );
}

/// 缺字形文本格也必须保留细光标，不能只画单元格背景。
#[test]
fn thin_cursor_survives_missing_glyph() {
    for style in [
        crate::terminal::ghostty_terminal::CursorStyle::Bar,
        crate::terminal::ghostty_terminal::CursorStyle::Underline,
    ] {
        let mut font_pipeline = crate::render::font::FontPipeline::new(1024, 1024, 14.0);
        font_pipeline.font_id = None;
        let mut cache = CachedInstances::new(24, 80);
        let result = cache.rebuild(
            &[cell_data(0, 0, 'A', [1.0; 4], [0.0; 4], 0)],
            CellInstanceConfig {
                rows: 24,
                cols: 80,
                grid_cell_width: 1024.0 / 80.0,
                grid_cell_height: 1024.0 / 24.0,
                cursor: CellCursor {
                    row: 0,
                    col: 0,
                    visible: true,
                    style,
                    color: [1.0, 1.0, 1.0, 1.0],
                },
                search_highlights: &[],
                default_background: [0.0; 4],
            },
            &mut font_pipeline,
            None,
        );
        assert!(result.is_some());
        assert_eq!(
            cache.instances().len(),
            2,
            "{style:?} 缺字形时须有背景与光标两枚四边形"
        );
        assert_eq!(cache.instances()[0].atlas_size, [0.0; 2]);
        assert_eq!(cache.instances()[1].atlas_size, [0.0; 2]);
        assert_eq!(
            cache.instances()[1].background,
            crate::render::pack_color([1.0, 1.0, 1.0, CURSOR_MARKER_ALPHA_SCALE]),
            "{style:?} 缺字形时第二枚四边形必须是光标标记"
        );
    }
}

// ── 颜色解析（resolve_cell_colors）：规则与顺序的直接断言 ──────────────
//
// 上面一组用例经完整构建断言实例颜色（覆盖端到端），这一组直接钉解析规则本身：
// 四条规则的**顺序**是行为的一部分，端到端用例分散在不同构造里，顺序被改动时
// 只会有一部分变红；这里每条规则一条断言，改顺序即定位到具体一步。

use crate::render::cell_builder::emit::resolve_cell_colors;

fn resolve_cell(
    foreground: [f32; 4],
    background: [f32; 4],
    flags: u32,
    cursor: CellCursor,
    is_cursor: bool,
    highlight: Option<[u8; 4]>,
) -> crate::render::cell_builder::emit::ResolvedCellColors {
    let cell = cell_data(0, 0, 'A', foreground, background, flags);
    resolve_cell_colors(&cell, cursor, is_cursor, highlight)
}

/// 无反显/高亮/光标时颜色原样透出。
#[test]
fn resolve_plain_cell_keeps_colors() {
    let resolved = resolve_cell(
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        0,
        CellCursor::default(),
        false,
        None,
    );
    assert_eq!(resolved.foreground, [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(resolved.background, [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(resolved.flags, 0);
    assert!(!resolved.concealed);
}

/// SGR 7 反显交换前景与背景。
#[test]
fn resolve_reverse_swaps_colors() {
    let resolved = resolve_cell(
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        1 << cell_flags::REVERSE,
        CellCursor::default(),
        false,
        None,
    );
    assert_eq!(resolved.foreground, [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(resolved.background, [1.0, 0.0, 0.0, 1.0]);
}

/// SGR 8 隐藏清零属性位（着色器据此不画前景装饰），但保留背景。
#[test]
fn resolve_conceal_zeroes_flags_and_keeps_background() {
    let resolved = resolve_cell(
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        1 << cell_flags::CONCEAL,
        CellCursor::default(),
        false,
        None,
    );
    assert!(resolved.concealed);
    assert_eq!(resolved.flags, 0, "隐藏单元不得把属性位送给着色器");
    assert_eq!(
        resolved.background,
        [0.0, 0.0, 1.0, 1.0],
        "隐藏单元仍保留底色"
    );
}

/// 方块光标的文字色取**反显与高亮之后**的背景，而不是单元原始底色。
///
/// 判别力：取原始底色时，高亮格的光标文字会变成另一种颜色（与同格其余文字
/// 不一致），而这类格子在端到端用例里恰好没被构造。
#[test]
fn resolve_block_cursor_text_uses_resolved_background() {
    let cursor = CellCursor {
        row: 0,
        col: 0,
        visible: true,
        style: CursorStyle::Block,
        color: [0.0, 1.0, 0.0, 1.0],
    };
    let resolved = resolve_cell(
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        1 << cell_flags::REVERSE,
        cursor,
        true,
        None,
    );
    // 反显后背景是原前景色；方块光标把它当文字色。
    assert_eq!(
        resolved.background,
        [0.0, 1.0, 0.0, 1.0],
        "方块光标底色取光标色"
    );
    assert_eq!(
        resolved.foreground,
        [1.0, 0.0, 0.0, 1.0],
        "文字色取反显后的目标底色，而非单元原始背景"
    );
}

/// 细光标（竖线/下划线）不参与反色：颜色与无光标时一致。
#[test]
fn resolve_thin_cursor_keeps_colors() {
    let cursor = CellCursor {
        row: 0,
        col: 0,
        visible: true,
        style: CursorStyle::Bar,
        color: [0.0, 1.0, 0.0, 1.0],
    };
    let resolved = resolve_cell(
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        0,
        cursor,
        true,
        None,
    );
    assert_eq!(resolved.foreground, [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(resolved.background, [0.0, 0.0, 1.0, 1.0]);
}

/// 搜索高亮的混合基准是**反显之后**的背景：先混合再反色会让当前命中与其余
/// 命中渲染成同一块颜色。
#[test]
fn resolve_highlight_blends_on_resolved_background() {
    // alpha 低于交换阈值：只混合不换色。
    let highlight = Some([255, 255, 0, 64]);
    let resolved = resolve_cell(
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        0,
        CellCursor::default(),
        false,
        highlight,
    );
    let alpha = crate::terminal::ghostty_terminal::GhosttyTerminal::byte_to_float(64);
    assert!(
        (resolved.background[2] - (1.0 - alpha)).abs() < 1e-6,
        "底色应朝高亮色混合"
    );
    assert!((resolved.background[0] - alpha).abs() < 1e-6);
    assert_eq!(resolved.foreground, [1.0, 0.0, 0.0, 1.0], "低 alpha 不换色");
}

/// SGR 2 只压暗文字，背景保持不变。
#[test]
fn resolve_faint_dims_foreground_only() {
    let resolved = resolve_cell(
        [1.0, 0.8, 0.4, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        1 << cell_flags::FAINT,
        CellCursor::default(),
        false,
        None,
    );
    assert_eq!(resolved.foreground, [0.5, 0.4, 0.2, 1.0]);
    assert_eq!(
        resolved.background,
        [0.0, 0.0, 1.0, 1.0],
        "暗淡不得改变背景"
    );
    assert_eq!(
        resolved.underline_color, resolved.foreground,
        "默认下划线色随文字一起变暗"
    );
}

/// 反显格的默认下划线色跟随交换后的前景，而不是停在原前景上。
#[test]
fn resolve_reverse_default_underline_follows_foreground() {
    let resolved = resolve_cell(
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        1 << cell_flags::REVERSE,
        CellCursor::default(),
        false,
        None,
    );
    assert_eq!(resolved.foreground, [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(
        resolved.underline_color, resolved.foreground,
        "反显后默认下划线色必须与文字同色"
    );
}

/// 显式 SGR 58 下划线色独立于前景，反显与暗淡都不改它。
#[test]
fn resolve_explicit_underline_color_survives_reverse_and_faint() {
    let mut cell = cell_data(
        0,
        0,
        'A',
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        (1 << cell_flags::REVERSE)
            | (1 << cell_flags::FAINT)
            | (1 << cell_flags::UNDERLINE_COLOR_EXPLICIT),
    );
    cell.underline_color = crate::terminal::ghostty_terminal::pack_cell_color([0.0, 1.0, 0.0, 1.0]);
    let resolved = resolve_cell_colors(&cell, CellCursor::default(), false, None);
    assert_eq!(resolved.underline_color, [0.0, 1.0, 0.0, 1.0]);
}

/// 显式 SGR 58 与前景恰好同色时仍不得退化成「跟随前景」。
///
/// 判别力：只按颜色等值判断时，反显会把下划线色一起换成交换后的前景色，
/// 程序显式指定的颜色被静默改写。
#[test]
fn resolve_explicit_underline_color_equal_to_foreground_survives_reverse() {
    let mut cell = cell_data(
        0,
        0,
        'A',
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        (1 << cell_flags::REVERSE) | (1 << cell_flags::UNDERLINE_COLOR_EXPLICIT),
    );
    cell.underline_color = crate::terminal::ghostty_terminal::pack_cell_color([1.0, 0.0, 0.0, 1.0]);
    let resolved = resolve_cell_colors(&cell, CellCursor::default(), false, None);
    assert_eq!(resolved.foreground, [0.0, 0.0, 1.0, 1.0], "反显交换前景");
    assert_eq!(
        resolved.underline_color,
        [1.0, 0.0, 0.0, 1.0],
        "显式下划线色不得被等值启发式改写"
    );
}
