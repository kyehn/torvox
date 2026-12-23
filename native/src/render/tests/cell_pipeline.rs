use super::*;

#[test]
fn blend_highlight_semi_transparent() {
    let base = [0.0, 0.0, 0.0, 1.0];
    let hl = [255, 255, 255, 128];
    let blended = blend_highlight(base, hl);
    assert!((blended[0] - 0.5).abs() < 0.01);
    assert!((blended[1] - 0.5).abs() < 0.01);
    assert!((blended[2] - 0.5).abs() < 0.01);
    assert!((blended[3] - 1.0).abs() < 0.01);
}

#[test]
fn search_highlight_blends_on_non_cursor_cell() {
    use crate::terminal::ghostty_terminal::CellData;
    let mut font_pipeline = ascii_font();
    let (cell_width, cell_height) = font_pipeline.cell_metrics();
    let cell_data = vec![CellData {
        background: [0.0, 0.0, 0.0, 1.0],
        ..test_cell_data('X' as u32, 0, 0)
    }];
    let cursor = test_cell_cursor(false);
    let highlights = vec![SearchHighlight {
        row: 0,
        start_col: 0,
        end_col_exclusive: 1,
        color: [255, 0, 0, 128],
    }];
    let instances = build_instances(
        &cell_data,
        test_config(1, 1, cell_width, cell_height, cursor, &highlights),
        &mut font_pipeline,
    );
    let instances = main_instances(&instances);
    assert_eq!(instances.len(), 1);
    let cell = &instances[0];
    assert!(
        cell.background[0] > 0.4,
        "highlighted cell background should have red tint from blending: {:?}",
        cell.background
    );
}

#[test]
fn cursor_cell_not_affected_by_search_highlight() {
    use crate::terminal::ghostty_terminal::CellData;
    let mut font_pipeline = ascii_font();
    let (cell_width, cell_height) = font_pipeline.cell_metrics();
    let cell_data = vec![CellData {
        foreground: [0.0, 1.0, 0.0, 1.0],
        background: [0.0, 0.0, 0.0, 1.0],
        underline_color: [0.0, 1.0, 0.0, 1.0],
        ..test_cell_data('A' as u32, 0, 0)
    }];
    let cursor = CellCursor {
        color: [0.5, 0.5, 1.0, 1.0],
        ..test_cell_cursor(true)
    };
    let highlights = vec![SearchHighlight {
        row: 0,
        start_col: 0,
        end_col_exclusive: 1,
        color: [200, 0, 0, 200],
    }];
    let instances = build_instances(
        &cell_data,
        test_config(1, 1, cell_width, cell_height, cursor, &highlights),
        &mut font_pipeline,
    );
    let instances = main_instances(&instances);
    assert_eq!(instances.len(), 1);
    let cell = &instances[0];
    assert!(
        f32_arrays_equal(&cell.background, &[0.5, 0.5, 1.0, 1.0]),
        "cursor cell background should be the opaque cursor color, not highlight color"
    );
}

// ── Search highlight helpers and tests ───────────────────────────

#[test]
fn search_highlight_current_match_inverts_foreground_background() {
    // Current match: alpha >= 128 triggers foreground/background swap
    let highlights = vec![SearchHighlight {
        row: 0,
        start_col: 2,
        end_col_exclusive: 5,
        color: [200, 100, 50, 160], // current match: alpha >= 128
    }];
    let by_row = group_highlights_by_row(&highlights);
    let hl = cell_highlight(0, 3, &by_row);
    assert!(hl.is_some(), "cell (0,3) should have highlight");
    let color = hl.expect("cell must have highlight");
    assert_eq!(color[3], 160, "alpha should be preserved");
}

#[test]
fn search_highlight_other_match_no_invert() {
    // Other match: alpha < 128 should NOT swap foreground and background
    let highlights = vec![SearchHighlight {
        row: 0,
        start_col: 2,
        end_col_exclusive: 5,
        color: [100, 150, 200, 64], // other match: alpha < 128
    }];
    let by_row = group_highlights_by_row(&highlights);
    let hl = cell_highlight(0, 3, &by_row);
    assert!(hl.is_some(), "cell (0,3) should have highlight");
    let color = hl.expect("cell must have highlight");
    assert_eq!(color[3], 64, "alpha should be preserved");
}

#[test]
fn search_highlight_outside_range_not_found() {
    let highlights = vec![SearchHighlight {
        row: 0,
        start_col: 2,
        end_col_exclusive: 5,
        color: [200, 100, 50, 160],
    }];
    let by_row = group_highlights_by_row(&highlights);
    // Before start
    assert!(cell_highlight(0, 1, &by_row).is_none());
    // After end (end_col_exclusive)
    assert!(cell_highlight(0, 5, &by_row).is_none());
    // Wrong row
    assert!(cell_highlight(1, 3, &by_row).is_none());
}

#[test]
fn search_highlight_zero_alpha_no_invert() {
    let highlights = vec![SearchHighlight {
        row: 0,
        start_col: 0,
        end_col_exclusive: 10,
        color: [100, 150, 200, 0], // fully transparent
    }];
    let by_row = group_highlights_by_row(&highlights);
    let hl = cell_highlight(0, 5, &by_row);
    assert!(hl.is_some(), "should find highlight at row 0 col 5");
    assert_eq!(hl.expect("must have highlight")[3], 0);
}

#[test]
fn search_highlight_multiple_matches_same_row() {
    let highlights = vec![
        SearchHighlight {
            row: 0,
            start_col: 0,
            end_col_exclusive: 3,
            color: [200, 100, 50, 64], // other match
        },
        SearchHighlight {
            row: 0,
            start_col: 10,
            end_col_exclusive: 15,
            color: [200, 100, 50, 160], // current match
        },
    ];
    let by_row = group_highlights_by_row(&highlights);

    // First highlight (other match)
    let hl = cell_highlight(0, 1, &by_row);
    assert!(hl.is_some(), "cell (0,1) should have other match highlight");
    assert_eq!(
        hl.expect("other match must have highlight")[3],
        64,
        "other match alpha should be 64"
    );

    // Between highlights — no highlight
    assert!(
        cell_highlight(0, 5, &by_row).is_none(),
        "cell (0,5) should not be highlighted"
    );

    // Second highlight (current match)
    let hl = cell_highlight(0, 12, &by_row);
    assert!(
        hl.is_some(),
        "cell (0,12) should have current match highlight"
    );
    assert_eq!(
        hl.expect("current match must have highlight")[3],
        160,
        "current match alpha should be 160"
    );
}

// ── 生产取值钉 ──────────────────────────────────────────────────
//
// 搜索高亮的两个 alpha 常量（`cell_builder::SEARCH_HIGHLIGHT_*_ALPHA`）同时决定
// 代码里的字面量与「当前/其余命中」的观感差异：
//   - 当前命中 → 255（完全不透明）
//   - 其余命中 → 160（≥ 128，同样反色，只按不透明度淡出）
// 以下用例把渲染结果钉在这些取值上：改常量必须一并改这里的期望值。

#[test]
fn search_highlight_current_match_alpha_matches_production() {
    use crate::render::cell_builder::apply_search_highlight;

    // Production anchor: SEARCH_HIGHLIGHT_CURRENT_ALPHA = 255.
    let hl: [u8; 4] = [255, 200, 0, 255];

    let original_foreground: [f32; 4] = [1.0, 1.0, 1.0, 1.0]; // white text
    let original_background: [f32; 4] = [0.0, 0.0, 0.0, 1.0]; // black background
    let mut foreground = original_foreground;
    let mut background = original_background;

    apply_search_highlight(&mut foreground, &mut background, hl);

    // alpha >= 128 must swap foreground/background (inverse video): foreground becomes the
    // ORIGINAL background...
    assert!(
        f32_arrays_equal(&foreground, &original_background),
        "alpha=255 must swap foreground/background; foreground should become the original background: {foreground:?}"
    );
    // ...and the swapped background is fully covered by the opaque
    // highlight color.
    let expected_background = blend_highlight(original_background, hl);
    assert!(
        f32_arrays_equal(&background, &expected_background),
        "background should be highlight blended over the swapped background: {background:?}"
    );
    assert!(
        f32_arrays_equal(&background, &[1.0, 200.0 / 255.0, 0.0, 1.0]),
        "opaque highlight must fully replace the background: {background:?}"
    );
}

#[test]
fn search_highlight_other_match_alpha_matches_production() {
    use crate::render::cell_builder::apply_search_highlight;

    // Production anchor: SEARCH_HIGHLIGHT_OTHER_ALPHA = 160,
    // at or above the 128 swap threshold (all matches invert).
    let hl: [u8; 4] = [100, 150, 200, 160];

    let original_foreground: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
    let original_background: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
    let mut foreground = original_foreground;
    let mut background = original_background;

    apply_search_highlight(&mut foreground, &mut background, hl);

    // alpha >= 128 must swap (inverse video): foreground becomes the original background.
    assert!(
        f32_arrays_equal(&foreground, &original_background),
        "alpha=160 must swap foreground/background like every match: {foreground:?}"
    );
    // 底色从**原背景**混向高亮色，故 160 与 255 的底色必然不同；若拿交换后的
    // 背景（此时是原前景色）当基准，同色系的高亮会把 alpha 整个吃掉。
    let expected_background = blend_highlight(original_background, hl);
    assert!(
        f32_arrays_equal(&background, &expected_background),
        "background should be the highlight blended over the original background: {background:?}"
    );
    assert!(
        !f32_arrays_equal(&background, &original_background),
        "the alpha=160 blend must visibly change the background"
    );
}

/// 高亮色等于原前景色（默认主题无 `[colors.selection]`，选区色回退到前景）时，
/// 当前命中与其余命中 MUST 仍可区分。
///
/// 判别力：用交换后的背景做混合基准时，`blend(前景, 前景)` 与 alpha 无关，
/// 255 与 160 渲染成同一块像素——这正是用户报障的「两种高亮颜色应该不同」。
#[test]
fn other_match_stays_distinct_when_highlight_equals_foreground() {
    use crate::render::cell_builder::apply_search_highlight;

    let foreground_color: [f32; 4] = [
        0xF8 as f32 / 255.0,
        0xF8 as f32 / 255.0,
        0xF2 as f32 / 255.0,
        1.0,
    ];
    let background_color: [f32; 4] = [
        0x21 as f32 / 255.0,
        0x21 as f32 / 255.0,
        0x21 as f32 / 255.0,
        1.0,
    ];
    let highlight: [u8; 4] = [0xF8, 0xF8, 0xF2, 160];

    let mut current_foreground = foreground_color;
    let mut current_background = background_color;
    apply_search_highlight(
        &mut current_foreground,
        &mut current_background,
        [0xF8, 0xF8, 0xF2, 255],
    );

    let mut other_foreground = foreground_color;
    let mut other_background = background_color;
    apply_search_highlight(&mut other_foreground, &mut other_background, highlight);

    assert!(
        !f32_arrays_equal(&other_background, &current_background),
        "其余命中的底色必须与当前命中不同：other={other_background:?} current={current_background:?}"
    );
    assert!(
        !f32_arrays_equal(&other_background, &background_color),
        "其余命中必须与未高亮的背景不同：other={other_background:?}"
    );
    assert!(
        f32_arrays_equal(&other_foreground, &background_color),
        "其余命中的文字取原背景色：{other_foreground:?}"
    );
}

#[test]
fn selection_intersect_current_match_double_swap() {
    // Covers the highlight-on-terminal-selection path: the VT thread bakes
    // the tracked-selection inverse video into CellData (foreground/background pre-swapped
    // here), then apply_search_highlight runs on top. A current-match
    // highlight (production alpha 255 >= 128 from
    // SearchHighlightColors.CURRENT_MATCH_ALPHA) swaps AGAIN, so the two
    // swaps cancel — the cell keeps its original foreground while the
    // background becomes the fully-opaque highlight color.
    use crate::terminal::ghostty_terminal::CellData;
    let mut font_pipeline = ascii_font();
    let (cell_width, cell_height) = font_pipeline.cell_metrics();
    // Terminal-baked selection: white-on-black becomes black-on-white.
    let cell_data = vec![CellData {
        foreground: [0.0, 0.0, 0.0, 1.0],
        background: [1.0, 1.0, 1.0, 1.0],
        underline_color: [0.0, 0.0, 0.0, 1.0],
        ..test_cell_data('X' as u32, 0, 0)
    }];
    let cursor = test_cell_cursor(false);
    let highlights = vec![SearchHighlight {
        row: 0,
        start_col: 0,
        end_col_exclusive: 1,
        color: [255, 200, 0, 255], // CURRENT_MATCH_ALPHA = 255 >= 128
    }];
    let instances = build_instances(
        &cell_data,
        test_config(1, 1, cell_width, cell_height, cursor, &highlights),
        &mut font_pipeline,
    );
    let instances = main_instances(&instances);
    assert_eq!(instances.len(), 1);
    let cell = &instances[0];
    // Double swap cancels: the text keeps its ORIGINAL foreground...
    assert!(
        f32_arrays_equal(&cell.foreground, &[1.0, 1.0, 1.0, 1.0]),
        "selection swap + highlight swap must cancel; foreground keeps original: {:?}",
        cell.foreground
    );
    // ...and the background is fully covered by the opaque highlight.
    assert!(
        f32_arrays_equal(&cell.background, &[1.0, 200.0 / 255.0, 0.0, 1.0]),
        "background should be the fully-opaque highlight color: {:?}",
        cell.background
    );
}

// ── Cursor shape tests ──

#[test]
fn cursor_geometry_anchored_to_cell_box() {
    // spec cursor-rendering「方块光标按整格几何」「光标标记锚在单元盒」：光标几何只由
    // 单元盒决定，与格内字形（空单元格取参考位图、文本格取该字形位图）无关。
    // 跟随位图会让同一个光标随内容变高变矮、降部字形还会把它带出行界。
    for style in [CursorStyle::Block, CursorStyle::Bar, CursorStyle::Underline] {
        for codepoint in [0x20, 'g' as u32, 'M' as u32] {
            let mut font_pipeline = ascii_font();
            let (cell_width, cell_height) = font_pipeline.cell_metrics();
            let instances = build_cursor_probe_instance(
                codepoint,
                [1.0, 1.0, 1.0, 1.0],
                [0.0, 0.0, 0.0, 1.0],
                0,
                true,
                &mut font_pipeline,
                style,
            );
            // 文本格上的 Bar/Underline 会在字形之后追加标记四边形，取最后一个。
            let cell = instances.last().expect("cursor must produce an instance");
            let (left, top) = (cell.quad_origin[0], cell.quad_origin[1]);
            let (width, height) = (cell.quad_size[0], cell.quad_size[1]);
            assert!(
                f32_eq(left, 0.0),
                "{style:?}/{codepoint:#x}: 光标左边界应为单元左边界 0，实得 {left}"
            );
            match style {
                CursorStyle::Block => {
                    assert!(
                        f32_eq(top, 0.0)
                            && f32_eq(width, cell_width)
                            && f32_eq(height, cell_height),
                        "{style:?}/{codepoint:#x}: 方块光标应为整格 {cell_width}×{cell_height}，实得 [{left},{top}]+[{width},{height}]"
                    );
                }
                CursorStyle::Bar => {
                    assert!(
                        f32_eq(top, 0.0) && f32_eq(top + height, cell_height),
                        "{style:?}/{codepoint:#x}: 竖线应纵向铺满单元 [0,{cell_height}]，实得 [{top},{}]",
                        top + height
                    );
                    assert!(
                        width > 0.0 && width < cell_width,
                        "{style:?}/{codepoint:#x}: 竖线宽度应窄于单元 {cell_width}，实得 {width}"
                    );
                }
                CursorStyle::Underline => {
                    assert!(
                        top > 0.0 && f32_eq(top + height, cell_height),
                        "{style:?}/{codepoint:#x}: 下划线底边应为单元底边 {cell_height}，实得 [{top},{}]",
                        top + height
                    );
                    assert!(
                        f32_eq(width, cell_width),
                        "{style:?}/{codepoint:#x}: 下划线宽度应为整格 {cell_width}，实得 {width}"
                    );
                }
            }
        }
    }
}

#[test]
fn cursor_not_rendered_when_visible_false() {
    let mut font_pipeline = ascii_font();
    let instances = build_hidden_cursor_probe_instance(0x20, &mut font_pipeline);
    assert_eq!(instances.len(), 1);
    let cell = &instances[0];
    // 非光标位置的空白格用默认背景色，而非（不透明的）光标色
    assert!(
        !f32_arrays_equal(&cell.background, &[1.0, 1.0, 1.0, 1.0]),
        "cursor cell should not be filled with the cursor color when cursor_visible=false"
    );
}

#[test]
fn cursor_at_origin() {
    let mut font_pipeline = ascii_font();
    let instances = build_cursor_probe_instance(
        'A' as u32,
        [1.0, 1.0, 1.0, 1.0],
        [0.0, 0.0, 0.0, 1.0],
        0,
        true,
        &mut font_pipeline,
        CursorStyle::Block,
    );
    let instances = main_instances(&instances);
    assert_eq!(
        instances.len(),
        1,
        "cursor at (0,0) must produce an instance"
    );
    let cell = &instances[0];
    assert!(
        f32_arrays_equal(&cell.background, &[1.0, 1.0, 1.0, 1.0]),
        "cursor at origin must be filled with the opaque cursor color"
    );
}

#[test]
fn cursor_with_text_and_block_style() {
    let mut font_pipeline = ascii_font();
    let instances = build_cursor_probe_instance(
        'X' as u32,
        [0.0, 1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        0,
        true,
        &mut font_pipeline,
        CursorStyle::Block,
    );
    let instances = main_instances(&instances);
    assert_eq!(instances.len(), 1);
    let cell = &instances[0];
    // 整格反色（termux `invertCursorTextColor`）：文字取原格背景色，背景取光标色。
    assert!(
        f32_arrays_equal(&cell.foreground, &[0.0, 0.0, 1.0, 1.0]),
        "block cursor on text: foreground must become the cell background color"
    );
    assert!(
        f32_arrays_equal(&cell.background, &[1.0, 1.0, 1.0, 1.0]),
        "block cursor on text: background must be the opaque cursor color"
    );
}

#[test]
fn cursor_color_custom_values() {
    use crate::terminal::ghostty_terminal::CellData;
    let mut font_pipeline = ascii_font();
    let (cell_width, cell_height) = font_pipeline.cell_metrics();
    let cell_data = vec![CellData {
        background: [0.0, 0.0, 0.0, 1.0],
        ..test_cell_data(0x20, 0, 0)
    }];
    let cursor = CellCursor {
        color: [0.5, 0.3, 0.8, 1.0],
        ..test_cell_cursor(true)
    };
    let instances = build_instances(
        &cell_data,
        test_config(1, 1, cell_width, cell_height, cursor, &[]),
        &mut font_pipeline,
    );
    assert_eq!(instances.len(), 1);
    let cell = &instances[0];
    assert!(
        f32_arrays_equal(&cell.background, &[0.5, 0.3, 0.8, 1.0]),
        "custom cursor color must fill the block cursor cell opaquely"
    );
    assert!(
        f32_arrays_equal(&cell.foreground, &[0.0, 0.0, 0.0, 1.0]),
        "block cursor text must take the cell background color"
    );
}

#[test]
fn render_paused_skips_frame() {
    let mut context = Renderer::new_with_no_surface();
    assert!(!context.render_paused, "should start unpaused");
    // 未配置 surface 时，未暂停状态下渲染必须失败
    assert!(
        context
            .render_frame_with_plan(
                &[],
                &[],
                false,
                &crate::render::cell_builder::FramePatch::default()
            )
            .is_err(),
        "expected error when not paused and no surface"
    );
    // When paused, render reports not-presented (Err) so the caller
    // does not advance last_frame: a consumed-but-never-presented New
    // frame would otherwise be lost forever (IME pause swallows output).
    context.set_render_paused(true);
    assert!(
        context
            .render_frame_with_plan(
                &[],
                &[],
                false,
                &crate::render::cell_builder::FramePatch::default()
            )
            .is_err(),
        "expected err when paused (frame not presented)"
    );
}

#[test]
fn render_paused_toggle_resumes_rendering() {
    let mut context = Renderer::new_with_no_surface();
    // Pause then unpause
    context.set_render_paused(true);
    assert!(
        context
            .render_frame_with_plan(
                &[],
                &[],
                false,
                &crate::render::cell_builder::FramePatch::default()
            )
            .is_err(),
        "paused reports not-presented"
    );
    context.set_render_paused(false);
    assert!(
        context
            .render_frame_with_plan(
                &[],
                &[],
                false,
                &crate::render::cell_builder::FramePatch::default()
            )
            .is_err(),
        "unpaused fails without surface (correct behavior)"
    );
}

#[test]
fn render_paused_remains_paused_after_multiple_frames() {
    let mut context = Renderer::new_with_no_surface();
    context.set_render_paused(true);
    for _ in 0..10 {
        assert!(
            context
                .render_frame_with_plan(
                    &[],
                    &[],
                    false,
                    &crate::render::cell_builder::FramePatch::default()
                )
                .is_err(),
            "paused render must stay not-presented across multiple frames"
        );
    }
}

#[test]
fn new_with_no_surface_starts_unpaused() {
    let context = Renderer::new_with_no_surface();
    assert!(!context.render_paused, "new context must start unpaused");
}

#[test]
fn set_render_paused_idempotent() {
    let mut context = Renderer::new_with_no_surface();
    context.set_render_paused(true);
    context.set_render_paused(true);
    assert!(
        context
            .render_frame_with_plan(
                &[],
                &[],
                false,
                &crate::render::cell_builder::FramePatch::default()
            )
            .is_err(),
        "double-pause still not-presented"
    );
}
// ══════════════════════════════════════════════════════════════════════════
// GPU Pipeline Benchmarks  (wgpu command encoding, submit)
// ══════════════════════════════════════════════════════════════════════════

/// Benchmark wgpu command encoding overhead: create encoder, begin render pass,
/// draw instances, end pass, submit. This tests the CPU-side graphics command
/// path that happens every frame.
#[test]
fn bench_gpu_command_encoding_overhead() {
    use std::time::Instant;

    let _serial = GPU_BENCH_LOCK.lock();
    let renderer = Renderer::new_with_no_surface();
    let device = &renderer.device;
    let queue = &renderer.queue;

    // 构造最小的离屏渲染目标
    let (_texture, view) = bench_render_target(device);

    let iteration_count = 500;
    let start = Instant::now();
    for _ in 0..iteration_count {
        submit_clear_pass(device, queue, &view);
    }
    let elapsed = start.elapsed();
    let submissions_per_sec = f64::from(iteration_count) / elapsed.as_secs_f64();
    println!(
        "GPU command encoding + submit: {:.0} submissions/sec ({:.1}ms per submission)",
        submissions_per_sec,
        elapsed.as_millis() as f64 / f64::from(iteration_count),
    );
    assert!(
        submissions_per_sec > 100.0,
        "Command encoding too slow: {submissions_per_sec:.0} frames/sec (need >100)",
    );
}

/// Benchmark full GPU pipeline throughput for rendering a screen of `CellInstances`:
/// buffer upload + command encoding + submit + poll. This mirrors the actual
/// `render_frame_with_plan()` path without requiring a swapchain surface.
#[test]
fn bench_gpu_full_submit_throughput() {
    use std::time::Instant;

    let _serial = GPU_BENCH_LOCK.lock();
    let renderer = Renderer::new_with_no_surface();
    let device = &renderer.device;
    let queue = &renderer.queue;

    // Create off-screen target
    let (_texture, view) = bench_render_target(device);

    // Staging buffer + instance data
    let instance_data: Vec<CellInstance> = (0..1920)
        .map(|instance_index| CellInstance {
            quad_origin: [
                instance_index as f32 % 80.0 * 10.0,
                instance_index as f32 / 80.0 * 20.0,
            ],
            atlas_offset: [0.0, 0.0],
            atlas_size: [0.0, 0.0],
            foreground: [0.9, 0.9, 0.9, 1.0],
            background: [0.1, 0.1, 0.1, 1.0],
            underline_color: [0.9, 0.9, 0.9, 1.0],
            quad_size: [10.0, 20.0],
            flags: 0.0,
            bearing: [0.0, 0.0],
        })
        .collect();
    let bytes = bytemuck::cast_slice(&instance_data);
    let buf_size = bytes.len() as u64;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Bench VBO"),
        size: buf_size,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let iteration_count = 200;
    let start = Instant::now();
    for _ in 0..iteration_count {
        queue.write_buffer(&buffer, 0, bytes);
        submit_clear_pass(device, queue, &view);
    }
    // 排空已提交的全部工作
    let _ = device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: Some(std::time::Duration::from_secs(2)),
    });
    let elapsed = start.elapsed();
    let fps = f64::from(iteration_count) / elapsed.as_secs_f64();
    let mb_per_sec =
        f64::from(iteration_count) * bytes.len() as f64 / 1_048_576.0 / elapsed.as_secs_f64();
    println!(
        "GPU full submit: {:.0} frames/sec ({:.1}ms per frame, {:.0} MB/s upload)",
        fps,
        elapsed.as_millis() as f64 / f64::from(iteration_count),
        mb_per_sec,
    );
    // Headless wgpu (Mesa Lavapipe) varies widely; set a conservative threshold
    assert!(
        fps > 30.0,
        "GPU full submit too slow: {fps:.0} fps (need >30)",
    );
}

/// Benchmark the interaction between `FontPipeline` atlas and wgpu texture upload.
/// Measures the cost of creating + uploading a new atlas texture after glyph
/// cache warmup — this happens when new glyphs are encountered.
#[test]
fn bench_gpu_atlas_texture_upload() {
    use std::hint::black_box;
    use std::time::Instant;

    let _serial = GPU_BENCH_LOCK.lock();
    let renderer = Renderer::new_with_no_surface();
    let device = &renderer.device;
    let queue = &renderer.queue;

    let iteration_count = 100;
    let start = Instant::now();
    for _ in 0..iteration_count {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Atlas Bench"),
            size: wgpu::Extent3d {
                width: 1024,
                height: 1024,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        // Simulate uploading atlas data (background thread rasterized into Vec<u8>)
        let atlas_data = vec![0u8; 1024 * 1024 * 4];
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &atlas_data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(1024 * 4),
                rows_per_image: Some(1024),
            },
            wgpu::Extent3d {
                width: 1024,
                height: 1024,
                depth_or_array_layers: 1,
            },
        );
        black_box(tex);
    }
    let elapsed = start.elapsed();
    let uploads_per_sec = f64::from(iteration_count) / elapsed.as_secs_f64();
    println!(
        "GPU atlas texture upload: {:.0} uploads/sec ({:.1}ms per 1024×1024 RGBA)",
        uploads_per_sec,
        elapsed.as_millis() as f64 / f64::from(iteration_count),
    );
    // Lavapipe may be slow; threshold is set conservatively
    assert!(
        uploads_per_sec > 5.0,
        "Atlas upload too slow: {uploads_per_sec:.0} uploads/sec (need >5)",
    );
}

#[test]
fn all_static_pipelines_create_without_validation_errors() {
    // 每条生产用着色器管线都必须在开发环境提供的 wgpu 后端
    // （Mesa Lavapipe 软件 Vulkan）上编译通过。WGSL 编译错误正是在管线
    // 创建时暴露；下方的渲染用例已覆盖单元路径，本用例守护较少被走到的
    // KGP 管线。
    let Some((_instance, _adapter, device, _queue)) = create_test_device() else {
        panic!("requires GPU adapter but none available");
    };
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let oom_scope = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);

    let _ = crate::render::Renderer::create_cell_pipelines(&device, format);
    let _ = crate::render::Renderer::create_kgp_pipeline(&device, format);

    for (label, error) in [
        ("out-of-memory", pollster::block_on(oom_scope.pop())),
        ("validation", pollster::block_on(validation_scope.pop())),
    ] {
        assert!(
            error.is_none(),
            "pipeline creation raised {label} error: {error:?}"
        );
    }
}

// ── Context setter coverage (pure logic, no surface needed) ─────────────

/// 护栏：`write_texture` 在数据短于 `4 * width * height` 时 panic，而这份数据经 JNI
/// 跨越 FFI。少给一个字节曾足以让渲染线程被带走（表现为会话静默冻结而非崩溃）。
#[test]
fn kgp_atlas_short_payload_is_rejected_instead_of_panicking() {
    let mut context = Renderer::new_with_no_surface();
    let (width, height) = (4u32, 4u32);
    let short_by_one = vec![0u8; (width as usize) * 4 * (height as usize) - 1];
    context.set_kgp_atlas(&short_by_one, width, height);
    assert!(
        context.kgp_atlas_width == 0,
        "a short payload must not install an atlas"
    );
    // 恰好够长则接受。
    let exact = vec![0u8; (width as usize) * 4 * (height as usize)];
    context.set_kgp_atlas(&exact, width, height);
    assert_eq!(context.kgp_atlas_width, width);
    assert_eq!(context.kgp_atlas_height, height);
}

/// 同尺寸换图集复用纹理：只重写像素，不重建 GPU 图像、不作废绑定组。
///
/// 判别力：每次都新建纹理时，图像频繁变化的 TUI（预览滚动、动画）会持续分配
/// 并销毁整幅图集纹理；尺寸变化则必须重建（旧纹理装不下新布局）。
#[test]
fn kgp_atlas_reuses_the_texture_for_the_same_size() {
    let mut context = Renderer::new_with_no_surface();
    let (width, height) = (4u32, 4u32);
    let payload = vec![0u8; (width as usize) * 4 * (height as usize)];
    assert!(context.set_kgp_atlas(&payload, width, height));
    let first = context.kgp_texture.clone().expect("first atlas texture");

    assert!(context.set_kgp_atlas(&payload, width, height));
    assert_eq!(
        context.kgp_texture.as_ref(),
        Some(&first),
        "同尺寸必须复用纹理"
    );

    let wider = vec![0u8; ((width + 1) as usize) * 4 * (height as usize)];
    assert!(context.set_kgp_atlas(&wider, width + 1, height));
    assert_ne!(
        context.kgp_texture.as_ref(),
        Some(&first),
        "尺寸变化必须重建纹理"
    );
}

#[test]
fn kgp_atlas_zero_size_clears_texture() {
    let mut context = Renderer::new_with_no_surface();
    // Zero-size upload must clear any prior atlas instead of panicking.
    context.set_kgp_atlas(&[], 0, 0);
    assert!(context.kgp_texture.is_none());
    assert!(context.kgp_bind_group.is_none());
    assert_eq!(context.kgp_atlas_width, 0);
    assert_eq!(context.kgp_atlas_height, 0);
}

/// 超出设备上限的图集尺寸必须被拒绝，而不是装一个无效纹理。
///
/// `create_texture` 对超限尺寸返回无效句柄，装上去图像永远不出现，只有逐帧的
/// wgpu 校验错误——而尺寸来自 kitty 帧宽累加，属远端可控输入。
#[test]
fn kitty_atlas_beyond_the_device_limit_is_rejected() {
    let mut context = Renderer::new_with_no_surface();
    // 只把**一个**轴撑到超限，另一轴取 1：载荷于是只有 64KB 量级，
    // 「长度不足」那条早退不会替尺寸检查兜底——否则去掉尺寸检查本用例照样全绿。
    let oversized = context.device.limits().max_texture_dimension_2d + 1;
    let payload = vec![0u8; oversized as usize * 4];
    context.set_kgp_atlas(&payload, oversized, 1);
    assert!(
        context.kgp_texture.is_none(),
        "超限图集不得装入（{oversized} > 设备上限）"
    );
    assert_eq!(context.kgp_atlas_width, 0);
}

/// 换 Kitty 图集必须让下一帧全量重绘。
///
/// 漏掉时后果只在**清空**分支现形：图像消失后 `kgp_instances` 为空，
/// `should_render_partial_frame` 重新放行部分帧，而图像原先压住的那些行若并不脏
/// （kitty 图常叠在空白单元格上），此后每帧只画脏带——图像像素永久残留在屏幕上。
#[test]
fn replacing_the_kitty_atlas_invalidates_the_accumulator() {
    let mut context = Renderer::new_with_no_surface();
    let (width, height) = (4u32, 4u32);
    context.set_kgp_atlas(
        &vec![0u8; (width as usize) * 4 * (height as usize)],
        width,
        height,
    );
    context.frame_invalidated = false;

    // 换图集：新图集的 UV 布局与旧图集无关，未重绘的行留的是上一张图的残片。
    context.set_kgp_atlas(&[], 0, 0);
    assert!(
        context.frame_invalidated,
        "清空图集后下一帧必须全量重绘，否则旧图像像素永久残留"
    );

    context.frame_invalidated = false;
    context.set_kgp_atlas(
        &vec![0u8; (width as usize) * 4 * (height as usize)],
        width,
        height,
    );
    assert!(
        context.frame_invalidated,
        "换图集后下一帧必须全量重绘，否则留下上一张图的残片"
    );
}

/// Kitty 放置帧：整幅同色，`pixel_*` 决定显示尺寸（与源尺寸不等即缩放）。
fn kitty_frame(
    viewport_col: i32,
    source_width: u32,
    source_height: u32,
    pixel_width: u32,
    pixel_height: u32,
    rgba: [u8; 4],
) -> crate::terminal::ghostty_terminal::KittyPlacementFrame {
    crate::terminal::ghostty_terminal::KittyPlacementFrame {
        image_id: 1,
        viewport_col,
        viewport_row: 0,
        pixel_width,
        pixel_height,
        source_x: 0,
        source_y: 0,
        source_width,
        source_height,
        cell_offset_x: 0,
        cell_offset_y: 0,
        layer: 0,
        image_width: source_width,
        image_height: source_height,
        image_rgba: rgba.repeat((source_width * source_height) as usize).into(),
    }
}

/// Kitty 图像的层叠次序必须生效：负层画在文字之下（但仍压在单元底色之上），
/// 层 0 画在文字之上。
///
/// 判别力：同一幅不透明红色图像盖住整个单元、单元底色不透明（真实终端情形，
/// 透明底会让图像直接透出来而掩盖缺陷）时，层 0 会把 'A' 完全盖掉；负层则必须
/// 先铺底色、再画图像、最后补文字墨迹：留下非图像色的墨迹像素，且图像本身仍可见。
#[test]
fn kitty_images_with_a_negative_layer_are_drawn_under_text() {
    let Some((_instance, _adapter, device, queue)) = create_test_device() else {
        panic!("requires GPU adapter but none available");
    };
    let mut context = setup_test_gpu_context(device, queue);
    // 图集尺寸与测试上下文创建的纹理一致（256x256）。
    let mut font_pipeline = crate::render::font::FontPipeline::new(256, 256, 14.0);
    font_pipeline.rasterize_ascii();
    let (cell_width, cell_height) = font_pipeline.cell_metrics();
    let mut text = build_single_cell_instance('A', cell_width, cell_height, &mut font_pipeline);
    // 真实终端底色不透明：透明底会让图像直接透出来，掩盖「底色盖住负层图像」的缺陷。
    for instance in &mut text {
        instance.background = [0.0, 0.0, 0.0, 1.0];
    }
    let (atlas_width, atlas_height) = font_pipeline.atlas_dimensions();
    context.upload_atlas(
        font_pipeline.atlas_bitmap(),
        atlas_width,
        atlas_height,
        None,
    );

    fn render_with_layer(
        context: &mut crate::render::Renderer,
        text: &[crate::render::CellInstance],
        layer: i32,
        cell_width: f32,
        cell_height: f32,
    ) -> Vec<u8> {
        let mut image = kitty_frame(
            0,
            1,
            1,
            cell_width as u32,
            cell_height as u32,
            [255, 0, 0, 255],
        );
        image.layer = layer;
        let images = [image];
        let (atlas, atlas_width, atlas_height, _entries, instances) =
            crate::render::kitty::pack_and_build(
                &images,
                cell_width,
                cell_height,
                context.max_texture_side(),
            )
            .expect("atlas");
        assert!(
            context.set_kgp_atlas(&atlas, atlas_width, atlas_height),
            "图集必须装载成功"
        );

        context
            .render_to_buffer(text, &instances)
            .expect("readback")
    }

    let over_text = render_with_layer(&mut context, &text, 0, cell_width, cell_height);
    let under_text = render_with_layer(&mut context, &text, -1, cell_width, cell_height);
    let width = cell_width as u32;
    let height = cell_height as u32;
    let sample = |frame: &[u8], x: u32, y: u32| -> [u8; 4] {
        let index = ((y * 50 + x) * 4) as usize;
        [
            frame[index],
            frame[index + 1],
            frame[index + 2],
            frame[index + 3],
        ]
    };

    // 层 0 的图像盖住整格：处处都是图像色（取一个角作参照，与像素格式无关）。
    let image_color = sample(&over_text, 0, 0);
    for y in 0..height {
        for x in 0..width {
            assert_eq!(
                sample(&over_text, x, y),
                image_color,
                "层 0 的图像必须盖住文字 ({x},{y})"
            );
        }
    }
    let mut ink_pixels = 0;
    let mut image_pixels = 0;
    for y in 0..height {
        for x in 0..width {
            if sample(&under_text, x, y) == image_color {
                image_pixels += 1;
            } else {
                ink_pixels += 1;
            }
        }
    }
    assert!(ink_pixels > 0, "负层图像先画，文字墨迹必须留在其上");
    assert!(image_pixels > 0, "图像本身仍必须可见");
}

/// 深负层（z < INT32_MIN/2）在默认底色之上、非默认底色之下：
/// 普通文本格的默认底色不得盖住它。判别力：未给默认底色单元格打标时，
/// 底色通道会整格铺不透明默认底色，红色图像像素为 0。
#[test]
fn kitty_deep_negative_image_shows_through_default_background_cells() {
    let Some((_instance, _adapter, device, queue)) = create_test_device() else {
        panic!("requires GPU adapter but none available");
    };
    let mut context = setup_test_gpu_context(device, queue);
    context.set_background_color(libghostty_vt::color::Rgb { r: 0, g: 0, b: 0 });
    let mut font_pipeline = crate::render::font::FontPipeline::new(256, 256, 14.0);
    font_pipeline.rasterize_ascii();
    let (cell_width, cell_height) = font_pipeline.cell_metrics();
    let default_bg = [0.0, 0.0, 0.0, 1.0];
    let cells = vec![crate::terminal::ghostty_terminal::CellData {
        codepoint: 'A' as u32,
        width: 1,
        grapheme_extra: [0; 7],
        foreground: [1.0; 4],
        background: default_bg,
        underline_color: [1.0; 4],
        flags: 0,
        row: 0,
        col: 0,
    }];
    let mut cache = cell_builder::CachedInstances::new(1, 1);
    let config = cell_builder::CellInstanceConfig {
        rows: 1,
        cols: 1,
        grid_cell_width: cell_width,
        grid_cell_height: cell_height,
        cursor: test_cell_cursor(false),
        search_highlights: &[],
        default_background: default_bg,
    };
    assert!(
        cache
            .rebuild(&cells, config, &mut font_pipeline, None)
            .is_some()
    );
    let text = cache.instances().to_vec();
    let (atlas_width, atlas_height) = font_pipeline.atlas_dimensions();
    context.upload_atlas(
        font_pipeline.atlas_bitmap(),
        atlas_width,
        atlas_height,
        None,
    );

    let mut image = kitty_frame(
        0,
        1,
        1,
        cell_width as u32,
        cell_height as u32,
        [255, 0, 0, 255],
    );
    image.layer = i32::MIN;
    let images = [image];
    let (atlas, atlas_width, atlas_height, _entries, instances) =
        crate::render::kitty::pack_and_build(
            &images,
            cell_width,
            cell_height,
            context.max_texture_side(),
        )
        .expect("atlas");
    assert!(context.set_kgp_atlas(&atlas, atlas_width, atlas_height));
    let frame = context
        .render_to_buffer(&text, &instances)
        .expect("readback");
    let sample = |x: u32, y: u32| -> [u8; 4] {
        let index = ((y * 50 + x) * 4) as usize;
        [
            frame[index],
            frame[index + 1],
            frame[index + 2],
            frame[index + 3],
        ]
    };
    let image_color = sample(0, 0);
    let mut ink_pixels = 0;
    let mut image_pixels = 0;
    for y in 0..cell_height as u32 {
        for x in 0..cell_width as u32 {
            if sample(x, y) == image_color {
                image_pixels += 1;
            } else {
                ink_pixels += 1;
            }
        }
    }
    assert!(image_pixels > 0, "深负层图像必须从默认底色格中透出");
    assert!(ink_pixels > 0, "文字墨迹须画在深负层图像之上");
}

/// 普通负层图像不得盖住光标/选区/搜索高亮的底色。
/// 判别力：未重铺高亮底色时，负层红色图像盖满光标格，绿色像素为 0。
#[test]
fn kitty_negative_layer_does_not_cover_cursor_background() {
    let Some((_instance, _adapter, device, queue)) = create_test_device() else {
        panic!("requires GPU adapter but none available");
    };
    let mut context = setup_test_gpu_context(device, queue);
    context.set_background_color(libghostty_vt::color::Rgb { r: 0, g: 0, b: 0 });
    let mut font_pipeline = crate::render::font::FontPipeline::new(256, 256, 14.0);
    font_pipeline.rasterize_ascii();
    let (cell_width, cell_height) = font_pipeline.cell_metrics();
    let default_bg = [0.0, 0.0, 0.0, 1.0];
    let cells = vec![crate::terminal::ghostty_terminal::CellData {
        codepoint: ' ' as u32,
        width: 1,
        grapheme_extra: [0; 7],
        foreground: [1.0; 4],
        background: default_bg,
        underline_color: [1.0; 4],
        flags: 0,
        row: 0,
        col: 0,
    }];
    let cursor = CellCursor {
        visible: true,
        color: [0.0, 1.0, 0.0, 1.0],
        ..test_cell_cursor(true)
    };
    let mut cache = cell_builder::CachedInstances::new(1, 1);
    let config = cell_builder::CellInstanceConfig {
        rows: 1,
        cols: 1,
        grid_cell_width: cell_width,
        grid_cell_height: cell_height,
        cursor,
        search_highlights: &[],
        default_background: default_bg,
    };
    assert!(
        cache
            .rebuild(&cells, config, &mut font_pipeline, None)
            .is_some()
    );
    let text = cache.instances().to_vec();
    let (atlas_width, atlas_height) = font_pipeline.atlas_dimensions();
    context.upload_atlas(
        font_pipeline.atlas_bitmap(),
        atlas_width,
        atlas_height,
        None,
    );

    let mut image = kitty_frame(
        0,
        1,
        1,
        cell_width as u32,
        cell_height as u32,
        [255, 0, 0, 255],
    );
    image.layer = -1;
    let images = [image];
    let (atlas, atlas_width, atlas_height, _entries, instances) =
        crate::render::kitty::pack_and_build(
            &images,
            cell_width,
            cell_height,
            context.max_texture_side(),
        )
        .expect("atlas");
    assert!(context.set_kgp_atlas(&atlas, atlas_width, atlas_height));
    let frame = context
        .render_to_buffer(&text, &instances)
        .expect("readback");
    let sample = |x: u32, y: u32| -> [u8; 4] {
        let index = ((y * 50 + x) * 4) as usize;
        [
            frame[index],
            frame[index + 1],
            frame[index + 2],
            frame[index + 3],
        ]
    };
    let cursor_color = sample(0, 0);
    assert_ne!(
        cursor_color,
        [255, 0, 0, 255],
        "负层图像不得盖住方块光标底色"
    );
    assert!(
        cursor_color[1] > 200 && cursor_color[0] < 50,
        "方块光标格应保持绿色: {cursor_color:?}"
    );
}

/// 图集里的相邻条目不得互相串色。
///
/// 多幅图像并排写进同一张图集，采样器却是双线性：纹素坐标一旦越过条目边界，
/// 过滤就会取到**邻条目**的纹素。放大显示时（显示尺寸大于源矩形）左缘会混入
/// 前一幅图的颜色；条目比图集矮时底缘会混入图集里的透明行，图像于是出现一道
/// 彩边或一条发虚的半透明边。
#[test]
fn kitty_atlas_entries_do_not_bleed_into_each_other() {
    let Some((_instance, _adapter, device, queue)) = create_test_device() else {
        panic!("requires GPU adapter but none available");
    };
    let mut context = setup_test_gpu_context(device, queue);
    // 红图 1x3 在左（1:1 显示），绿图 2x2 在右且比图集矮（放大到 4x4 显示）：
    // 绿图左缘紧邻红图所在列，底缘下方是图集里的透明行。
    let frames = vec![
        kitty_frame(0, 1, 3, 1, 3, [255, 0, 0, 255]),
        kitty_frame(2, 2, 2, 4, 4, [0, 255, 0, 255]),
    ];
    let max_side = context.max_texture_side();
    let (atlas, atlas_width, atlas_height, _entries, instances) =
        crate::render::kitty::pack_and_build(&frames, 8.0, 8.0, max_side).expect("atlas");
    assert!(
        context.set_kgp_atlas(&atlas, atlas_width, atlas_height),
        "图集必须装载成功"
    );

    let frame = context.render_to_buffer(&[], &instances).expect("readback");
    let pixel_at = |pixel_x: u32, pixel_y: u32| -> [u8; 4] {
        let index = ((pixel_y * 50 + pixel_x) * 4) as usize;
        [
            frame[index],
            frame[index + 1],
            frame[index + 2],
            frame[index + 3],
        ]
    };
    // 绿图绘制在第 2 列（8 像素一格）起、共 4x4 像素。
    for pixel_y in 0..4 {
        for pixel_x in 16..20 {
            assert_eq!(
                pixel_at(pixel_x, pixel_y),
                [0, 255, 0, 255],
                "绿图 ({pixel_x},{pixel_y}) 混入了邻条目的像素"
            );
        }
    }
    // 红图 1:1 显示，同样不得被图集边界影响。
    for pixel_y in 0..3 {
        assert_eq!(
            pixel_at(0, pixel_y),
            [255, 0, 0, 255],
            "红图 (0,{pixel_y}) 混入了图集边界的像素"
        );
    }
}

/// 合成粗体场景的两个单元：本格是合成粗体 A，邻格是底色由调用方给定的空白格。
///
/// 图集边长取 256，与回读脚手架建立的图集纹理一致（UV 按图集尺寸归一化）。
fn synthetic_bold_row(
    cell_background: [f32; 4],
    neighbor_background: [f32; 4],
    font_pipeline: &mut crate::render::font::FontPipeline,
) -> (Vec<crate::render::CellInstance>, f32, f32) {
    use crate::terminal::ghostty_terminal::{CellData, cell_flags};
    let (cell_width, cell_height) = font_pipeline.cell_metrics();
    let cells = vec![
        CellData {
            flags: 1 << cell_flags::BOLD,
            background: cell_background,
            ..test_cell_data('A' as u32, 0, 0)
        },
        CellData {
            background: neighbor_background,
            ..test_cell_data(' ' as u32, 0, 1)
        },
    ];
    let instances = build_instances(
        &cells,
        test_config(1, 2, cell_width, cell_height, test_cell_cursor(false), &[]),
        font_pipeline,
    );
    (instances, cell_width, cell_height)
}

/// 取出行末那只「只画墨迹」的溢出四边形：合成粗体位图越过单元格右缘时必须有。
fn overflow_instance(instances: &[crate::render::CellInstance]) -> crate::render::CellInstance {
    instances
        .iter()
        .find(|instance| instance.flags as u32 & crate::render::INSTANCE_INK_ONLY != 0)
        .copied()
        .expect("合成粗体溢出单元格时必须补一个只画墨迹的四边形")
}

/// 合成粗体越过单元格右缘的墨迹必须落在邻格之上。
///
/// 邻格的背景四边形后画，会盖住先画的溢出墨迹——合成粗体右侧被裁就是这么来的。
/// 判据取像素差：去掉溢出四边形重画一帧，溢出区域必须出现可见差异，且差异方向是
/// 「红通道变亮」——墨迹是白色，叠在蓝色邻格上只会把红通道提亮；若溢出四边形排在
/// 邻格背景之前，它会被整块盖掉，差异为零。
#[test]
fn synthetic_bold_overflow_ink_is_drawn_over_the_next_cell() {
    let Some((_instance, _adapter, device, queue)) = create_test_device() else {
        panic!("requires GPU adapter but none available");
    };
    let mut context = setup_test_gpu_context(device, queue);
    let mut font_pipeline = crate::render::font::FontPipeline::new(256, 256, 14.0);
    let (instances, cell_width, cell_height) =
        synthetic_bold_row([0.0; 4], [0.0, 0.0, 1.0, 1.0], &mut font_pipeline);
    let (atlas_width, atlas_height) = font_pipeline.atlas_dimensions();
    context.upload_atlas(
        font_pipeline.atlas_bitmap(),
        atlas_width,
        atlas_height,
        None,
    );

    let overflow = overflow_instance(&instances);
    assert!(
        overflow.quad_origin[0] >= cell_width,
        "溢出四边形必须画在本格之外，实际起点 {} 仍在本格内（本格宽 {cell_width}）",
        overflow.quad_origin[0],
    );

    let with_overflow = context.render_to_buffer(&instances, &[]).expect("readback");
    let without_overflow: Vec<crate::render::CellInstance> = instances
        .iter()
        .filter(|instance| instance.flags as u32 & crate::render::INSTANCE_INK_ONLY == 0)
        .copied()
        .collect();
    let without_overflow = context
        .render_to_buffer(&without_overflow, &[])
        .expect("readback");

    // 溢出区域按像素中心取样：只取落在溢出四边形内的像素列。
    let overflow_left = overflow.quad_origin[0].floor() as u32;
    let overflow_right = ((overflow.quad_origin[0] + overflow.quad_size[0]).ceil() as u32).min(50);
    let mut ink_pixels = 0;
    for pixel_y in 0..(cell_height as u32).min(50) {
        for pixel_x in overflow_left..overflow_right {
            let index = ((pixel_y * 50 + pixel_x) * 4) as usize;
            if with_overflow[index] == without_overflow[index] {
                continue;
            }
            ink_pixels += 1;
            assert!(
                with_overflow[index] > without_overflow[index],
                "溢出墨迹把邻格的蓝底压暗了 ({pixel_x},{pixel_y})：有溢出 {:?} 无溢出 {:?}",
                &with_overflow[index..index + 3],
                &without_overflow[index..index + 3],
            );
        }
    }
    assert!(
        ink_pixels > 0,
        "溢出四边形没有产生任何可见像素：合成粗体右侧的墨迹仍被邻格盖住",
    );
}

/// 本格底色不得铺到邻格：加宽本格四边形会把底色染到邻格。
///
/// 邻格是透明底的空白格（不发四边形），画面上就是清除色；本格四边形止于单元格
/// 右缘，溢出部分另由只画墨迹的四边形承载，故邻格区域不得比清除色更红。
#[test]
fn synthetic_bold_cell_background_does_not_bleed_into_the_next_cell() {
    let Some((_instance, _adapter, device, queue)) = create_test_device() else {
        panic!("requires GPU adapter but none available");
    };
    let mut context = setup_test_gpu_context(device, queue);
    let mut font_pipeline = crate::render::font::FontPipeline::new(256, 256, 14.0);
    let (instances, cell_width, cell_height) =
        synthetic_bold_row([1.0, 0.0, 0.0, 1.0], [0.0; 4], &mut font_pipeline);
    let (atlas_width, atlas_height) = font_pipeline.atlas_dimensions();
    context.upload_atlas(
        font_pipeline.atlas_bitmap(),
        atlas_width,
        atlas_height,
        None,
    );
    let frame = context.render_to_buffer(&instances, &[]).expect("readback");

    // 清除色取自两格之外的画面角落。
    let corner = ((49 * 50 + 49) * 4) as usize;
    let clear_red = i32::from(frame[corner]);
    let clear_green = i32::from(frame[corner + 1]);
    // 只扫溢出四边形覆盖到的那些像素列：那正是「加宽本格四边形」会染上底色的地方。
    let overflow = overflow_instance(&instances);
    let bleed_left = overflow.quad_origin[0].floor() as u32;
    let bleed_right = ((overflow.quad_origin[0] + overflow.quad_size[0]).ceil() as u32).min(50);
    assert!(
        bleed_left >= cell_width.floor() as u32,
        "溢出区域必须落在邻格里，实际起点 {bleed_left} 早于邻格起点 {}",
        cell_width.floor() as u32,
    );
    for pixel_y in 0..(cell_height as u32).min(50) {
        for pixel_x in bleed_left..bleed_right {
            let index = ((pixel_y * 50 + pixel_x) * 4) as usize;
            let red = i32::from(frame[index]);
            let green = i32::from(frame[index + 1]);
            assert!(
                red - green <= clear_red - clear_green + 8,
                "本格底色渗到了邻格 ({pixel_x},{pixel_y})：红 {red} 绿 {green}，清除色为红 {clear_red} 绿 {clear_green}",
            );
        }
    }
}

// ══════════════════════════════════════════════════════════════════════
// Dirty-band computation (render-vulkan-performance)
// ══════════════════════════════════════════════════════════════════════

/// 彩色 emoji 必须经真实 WGSL 管线保留 RGB，而不是被终端前景色替换成单色。
#[test]
fn color_emoji_rgba_survives_the_gpu_pipeline() {
    let Some((_instance, _adapter, device, queue)) = create_test_device() else {
        panic!("requires GPU adapter but none available");
    };
    let mut context = setup_test_gpu_context(device, queue);
    let mut font_pipeline = crate::render::font::FontPipeline::new(256, 256, 14.0);
    let (cell_width, cell_height) = font_pipeline.cell_metrics();
    let instances = build_instances(
        &[test_cell_data('😀' as u32, 0, 0)],
        test_config(1, 1, cell_width, cell_height, test_cell_cursor(false), &[]),
        &mut font_pipeline,
    );
    assert!(
        instances
            .iter()
            .any(|instance| instance.flags as u32 & crate::render::INSTANCE_COLOR_BITMAP != 0),
        "彩色 emoji 实例必须携带 RGBA 合成标志"
    );
    let (atlas_width, atlas_height) = font_pipeline.atlas_dimensions();
    context.upload_atlas(
        font_pipeline.atlas_bitmap(),
        atlas_width,
        atlas_height,
        None,
    );

    let frame = context.render_to_buffer(&instances, &[]).expect("readback");
    let chromatic_pixels = frame
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| pixel[3] > 0 && (pixel[0] != pixel[1] || pixel[1] != pixel[2]))
        .count();
    assert!(
        chromatic_pixels > 0,
        "GPU 输出必须包含彩色字形像素，不得把 RGB 压成单色"
    );
}

/// COLR 的预乘 RGBA 不得再次乘 alpha；否则彩色边缘会被人为压暗。
#[test]
fn colr_premultiplied_rgba_is_not_multiplied_twice() {
    let Some((_instance, _adapter, device, queue)) = create_test_device() else {
        panic!("requires GPU adapter but none available");
    };
    let mut context = setup_test_gpu_context(device, queue);
    let mut atlas = vec![0_u8; 256 * 256 * 4];
    atlas[..4].copy_from_slice(&[100, 50, 25, 128]);
    context.upload_atlas(&atlas, 256, 256, None);
    let instance = crate::render::CellInstance {
        quad_origin: [0.0, 0.0],
        atlas_offset: [0.0, 0.0],
        atlas_size: [1.0 / 256.0, 1.0 / 256.0],
        foreground: [1.0; 4],
        background: [0.0, 0.0, 1.0, 1.0],
        underline_color: [1.0; 4],
        quad_size: [1.0, 1.0],
        flags: (crate::render::INSTANCE_COLOR_BITMAP | crate::render::INSTANCE_PREMULTIPLIED_ALPHA)
            as f32,
        bearing: [0.0, 0.0],
    };

    let frame = context
        .render_to_buffer(&[instance], &[])
        .expect("readback");
    assert_eq!(frame[0], 100, "预乘 R 不得再次乘 alpha");
    assert_eq!(frame[1], 50, "预乘 G 不得再次乘 alpha");
    assert!(
        (151..=153).contains(&frame[2]),
        "B 应是 25 + 蓝底 255 × (1 − 128/255)，实际 {}",
        frame[2]
    );
}

/// 只画墨迹的彩色叠加层不得铺自己的底色盖住下面已绘制的主体字形。
#[test]
fn color_overlay_ink_only_keeps_the_base_layer_visible() {
    let Some((_instance, _adapter, device, queue)) = create_test_device() else {
        panic!("requires GPU adapter but none available");
    };
    let mut context = setup_test_gpu_context(device, queue);
    let mut atlas = vec![0_u8; 256 * 256 * 4];
    atlas[..4].copy_from_slice(&[200, 100, 50, 128]);
    context.upload_atlas(&atlas, 256, 256, None);
    let quad = |foreground: [f32; 4], background: [f32; 4], atlas_size: [f32; 2], flags: u32| {
        crate::render::CellInstance {
            quad_origin: [0.0, 0.0],
            atlas_offset: [0.0, 0.0],
            atlas_size,
            foreground,
            background,
            underline_color: [1.0; 4],
            quad_size: [1.0, 1.0],
            flags: flags as f32,
            bearing: [0.0, 0.0],
        }
    };
    let base = quad([1.0; 4], [0.0, 0.0, 1.0, 1.0], [0.0; 2], 0);
    let overlay = quad(
        [1.0; 4],
        [1.0, 0.0, 0.0, 1.0],
        [1.0 / 256.0, 1.0 / 256.0],
        crate::render::INSTANCE_COLOR_BITMAP | crate::render::INSTANCE_INK_ONLY,
    );
    let frame = context
        .render_to_buffer(&[base, overlay], &[])
        .expect("readback");
    let alpha = 128.0 / 255.0;
    let expected = [
        200.0 * alpha,
        100.0 * alpha,
        50.0 * alpha + 255.0 * (1.0 - alpha),
    ];
    for (channel, expected) in expected.into_iter().enumerate() {
        let actual = frame[channel] as f32;
        assert!(
            (actual - expected).abs() <= 2.0,
            "通道 {channel}：期望 {expected:.1}（叠加层墨迹叠在蓝底上），实际 {actual}（红底是否盖住了主体？）",
        );
    }
}

/// 透明底上的彩色合成夹具：上传单像素 atlas，用透明底渲染一个彩色实例。
/// 返回帧字节；清除色从无字形覆盖的画面角落读取，不硬编码。
fn color_over_transparent(atlas_rgba: [u8; 4], flags: u32) -> Vec<u8> {
    let Some((_instance, _adapter, device, queue)) = create_test_device() else {
        panic!("requires GPU adapter but none available");
    };
    let mut context = setup_test_gpu_context(device, queue);
    let mut atlas = vec![0_u8; 256 * 256 * 4];
    atlas[..4].copy_from_slice(&atlas_rgba);
    context.upload_atlas(&atlas, 256, 256, None);
    let instance = crate::render::CellInstance {
        quad_origin: [0.0, 0.0],
        atlas_offset: [0.0, 0.0],
        atlas_size: [1.0 / 256.0, 1.0 / 256.0],
        foreground: [1.0; 4],
        background: [0.0; 4],
        underline_color: [1.0; 4],
        quad_size: [1.0, 1.0],
        flags: flags as f32,
        bearing: [0.0, 0.0],
    };
    context
        .render_to_buffer(&[instance], &[])
        .expect("readback")
}

/// 非预乘彩色位图（CBDT/CBLC）在透明底上不得被二次乘 alpha。
///
/// 只画墨迹的溢出四边形（INSTANCE_INK_ONLY）底色是透明黑。彩色分支若把 over 结果
/// 直接交给 ALPHA_BLENDING，会在透明底上再乘一次 alpha（实测 R 从 117 降到 66）。
#[test]
fn color_bitmap_over_transparent_background_is_not_double_premultiplied() {
    let frame = color_over_transparent([200, 100, 50, 128], crate::render::INSTANCE_COLOR_BITMAP);
    let clear = ((49 * 50 + 49) * 4) as usize;
    let alpha = 128.0 / 255.0;
    for (channel, texel) in [(0_usize, 200_u8), (1, 100), (2, 50)] {
        // 非预乘 over：texel 按 alpha 叠在清除色上，不得再乘一次 alpha。
        let expected = texel as f32 * alpha + frame[clear + channel] as f32 * (1.0 - alpha);
        let actual = frame[channel] as f32;
        assert!(
            (actual - expected).abs() <= 2.0,
            "通道 {channel}：期望 {expected:.1}（over 清除色），实际 {actual}（被二次乘 alpha？）",
        );
    }
}

/// 预乘彩色位图（COLR）在透明底上不得被二次乘 alpha。
///
/// 预乘 texel 的 RGB 已乘过 alpha，over 时直接叠加即可；透明底下若再乘一次 src.a，
/// 墨迹就偏暗（实测 R 从 116 降到 67）。
#[test]
fn colr_premultiplied_over_transparent_background_is_not_double_premultiplied() {
    let frame = color_over_transparent(
        [100, 50, 25, 128],
        crate::render::INSTANCE_COLOR_BITMAP | crate::render::INSTANCE_PREMULTIPLIED_ALPHA,
    );
    let clear = ((49 * 50 + 49) * 4) as usize;
    let alpha = 128.0 / 255.0;
    for (channel, texel) in [(0_usize, 100_u8), (1, 50), (2, 25)] {
        // 预乘 over：texel.rgb 直接叠加，只补清除色的 (1 - alpha) 份。
        let expected = texel as f32 + frame[clear + channel] as f32 * (1.0 - alpha);
        let actual = frame[channel] as f32;
        assert!(
            (actual - expected).abs() <= 2.0,
            "通道 {channel}：期望 {expected:.1}（预乘 over 清除色），实际 {actual}（被二次乘 alpha？）",
        );
    }
}
