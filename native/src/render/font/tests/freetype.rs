use super::*;
use ::freetype as freetype_reference;
use freetype_reference::{Library, RenderMode, face::LoadFlag};
use std::path::Path;

const LOGICAL_FONT_SIZE: f32 = 32.0;
const REFERENCE_BOLD_STRENGTH_EM: f32 = 0.04;
const REFERENCE_ITALIC_SHEAR: f32 = 0.2126;
const MAX_INK_DIFFERENCE_RATIO: f64 = 0.005;
const MAX_NORMALIZED_ABSOLUTE_ERROR: f64 = 0.01;
const MIN_INK_IOU: f64 = 0.95;

struct RasterizedGlyph {
    width: usize,
    height: usize,
    left: i32,
    top: i32,
    coverage: Vec<u8>,
}

fn freetype_glyph(
    font_path: &Path,
    face_index: u32,
    character: char,
    synthesis: GlyphSynthesis,
    raster_size: f32,
    hint: bool,
) -> RasterizedGlyph {
    let library = Library::init().expect("初始化 FreeType");
    let mut face = library
        .new_face(font_path, face_index as isize)
        .expect("FreeType 打开被测字体面");
    face.set_char_size(raster_size as isize * 64, 0, 72, 72)
        .expect("FreeType 设置光栅尺寸");
    let mut load_flags = LoadFlag::NO_BITMAP | LoadFlag::TARGET_NORMAL;
    if !hint {
        load_flags |= LoadFlag::NO_HINTING;
    }
    face.load_char(character as usize, load_flags)
        .expect("FreeType 加载轮廓字形");

    unsafe {
        // SAFETY：load_char 成功后 glyph 槽归 face 独占；此处仅在 render_glyph 前修改其轮廓。
        let glyph_slot = &mut *face.raw_mut().glyph;
        assert_eq!(
            glyph_slot.format,
            freetype_reference::ffi::FT_GLYPH_FORMAT_OUTLINE,
            "FreeType 必须加载轮廓而非嵌入位图"
        );
        if matches!(synthesis, GlyphSynthesis::Bold | GlyphSynthesis::BoldItalic) {
            // FreeType 在 FT_Outline_EmboldenXY 内将强度减半；Swash 的对应移植不减半。
            let strength = (raster_size * REFERENCE_BOLD_STRENGTH_EM * 128.0).round() as i64;
            let error =
                freetype_reference::ffi::FT_Outline_Embolden(&mut glyph_slot.outline, strength);
            assert_eq!(
                error,
                freetype_reference::ffi::FT_Err_Ok,
                "FreeType 合成粗体"
            );
        }
        if matches!(
            synthesis,
            GlyphSynthesis::Italic | GlyphSynthesis::BoldItalic
        ) {
            let matrix = freetype_reference::Matrix {
                xx: 1 << 16,
                xy: (REFERENCE_ITALIC_SHEAR * 65_536.0).round() as i64,
                yx: 0,
                yy: 1 << 16,
            };
            freetype_reference::ffi::FT_Outline_Transform(&glyph_slot.outline, &matrix);
        }
    }

    face.glyph()
        .render_glyph(RenderMode::Normal)
        .expect("FreeType 光栅化字形");
    let bitmap = face.glyph().bitmap();
    assert_eq!(
        bitmap.pixel_mode().expect("FreeType 像素格式"),
        freetype_reference::bitmap::PixelMode::Gray,
        "参照位图必须是 8 位灰度覆盖"
    );
    let width = bitmap.width() as usize;
    let height = bitmap.rows() as usize;
    let pitch = bitmap.pitch();
    assert!(pitch >= 0, "FreeType 渲染位图应按行向下排列");
    let pitch = pitch as usize;
    let buffer = bitmap.buffer();
    let coverage = (0..height)
        .flat_map(|row| {
            let start = row * pitch;
            buffer[start..start + width].to_vec()
        })
        .collect();
    RasterizedGlyph {
        width,
        height,
        left: face.glyph().bitmap_left(),
        top: face.glyph().bitmap_top(),
        coverage,
    }
}

fn pipeline_glyph(
    pipeline: &mut FontPipeline,
    character: char,
    synthesis: GlyphSynthesis,
) -> RasterizedGlyph {
    let font_id = pipeline.font_id.expect("被测常规字体面");
    let glyph_id = pipeline
        .face_glyph_id(font_id, character)
        .filter(|&glyph_id| glyph_id != 0)
        .unwrap_or_else(|| panic!("被测字体必须覆盖 {character:?}"));
    let info = pipeline
        .glyph_information_from_font_with_synthesis(font_id, character, glyph_id, synthesis)
        .unwrap_or_else(|| panic!("光栅化 {character:?} {synthesis:?}"));
    RasterizedGlyph {
        width: info.width as usize,
        height: info.height as usize,
        left: info.placement.left,
        top: info.placement.top,
        coverage: glyph_region_alpha(
            &info,
            pipeline.atlas_bitmap(),
            pipeline.atlas_width as usize,
        ),
    }
}

fn assert_matches_freetype(
    character: char,
    synthesis: GlyphSynthesis,
    actual: &RasterizedGlyph,
    reference: &RasterizedGlyph,
) {
    for (metric, actual_value, reference_value) in [
        ("width", actual.width as i32, reference.width as i32),
        ("height", actual.height as i32, reference.height as i32),
        ("left", actual.left, reference.left),
        ("top", actual.top, reference.top),
    ] {
        assert_eq!(
            actual_value, reference_value,
            "{character:?} {synthesis:?} {metric}: actual={actual_value}, FreeType={reference_value}"
        );
    }

    let left = actual.left.min(reference.left);
    let right = (actual.left + actual.width as i32).max(reference.left + reference.width as i32);
    let top = actual.top.max(reference.top);
    let bottom = (actual.top - actual.height as i32).min(reference.top - reference.height as i32);
    let canvas_width = (right - left) as usize;
    let canvas_height = (top - bottom) as usize;
    let mut actual_canvas = vec![0_u8; canvas_width * canvas_height];
    let mut reference_canvas = vec![0_u8; canvas_width * canvas_height];
    for (glyph, canvas) in [
        (actual, &mut actual_canvas),
        (reference, &mut reference_canvas),
    ] {
        let origin_x = (glyph.left - left) as usize;
        let origin_y = (top - glyph.top) as usize;
        for row in 0..glyph.height {
            let destination = (origin_y + row) * canvas_width + origin_x;
            let source = row * glyph.width;
            canvas[destination..destination + glyph.width]
                .copy_from_slice(&glyph.coverage[source..source + glyph.width]);
        }
    }

    let actual_ink: u64 = actual_canvas.iter().map(|&value| u64::from(value)).sum();
    let reference_ink: u64 = reference_canvas.iter().map(|&value| u64::from(value)).sum();
    assert!(reference_ink > 0, "FreeType 参照字形必须有墨");
    let ink_difference_ratio =
        (actual_ink as f64 - reference_ink as f64).abs() / reference_ink as f64;
    let absolute_error: u64 = actual_canvas
        .iter()
        .zip(&reference_canvas)
        .map(|(&actual_value, &reference_value)| u64::from(actual_value.abs_diff(reference_value)))
        .sum();
    let combined_ink: u64 = actual_canvas
        .iter()
        .zip(&reference_canvas)
        .map(|(&actual_value, &reference_value)| u64::from(actual_value.max(reference_value)))
        .sum();
    let normalized_absolute_error = absolute_error as f64 / combined_ink as f64;
    let (intersection, union) = actual_canvas.iter().zip(&reference_canvas).fold(
        (0_u64, 0_u64),
        |(intersection, union), (&actual_value, &reference_value)| {
            (
                intersection + u64::from(actual_value >= 128 && reference_value >= 128),
                union + u64::from(actual_value >= 128 || reference_value >= 128),
            )
        },
    );
    let ink_iou = intersection as f64 / union as f64;
    assert!(
        ink_difference_ratio <= MAX_INK_DIFFERENCE_RATIO,
        "{character:?} {synthesis:?} 墨量差异 {ink_difference_ratio:.4} 超过 {MAX_INK_DIFFERENCE_RATIO}: actual={actual_ink}, FreeType={reference_ink}"
    );
    assert!(
        normalized_absolute_error <= MAX_NORMALIZED_ABSOLUTE_ERROR,
        "{character:?} {synthesis:?} 灰度误差 {normalized_absolute_error:.4} 超过 {MAX_NORMALIZED_ABSOLUTE_ERROR}"
    );
    assert!(
        ink_iou >= MIN_INK_IOU,
        "{character:?} {synthesis:?} 墨迹 IoU {ink_iou:.4} 低于 {MIN_INK_IOU}"
    );
}

fn compare_with_freetype(character: char, raster_scale: f32) {
    // 与生产路径同一口径：1:1 开启 hinting，高密度关闭；FreeType 同步设置。
    let font_path = find_test_font();
    let mut font_database = fontdb::Database::new();
    font_database
        .load_font_file(&font_path)
        .expect("加载隔离的常规字体面");
    let mut pipeline = FontPipeline::with_database(
        1024,
        1024,
        LOGICAL_FONT_SIZE,
        font_database,
        crate::render::font::glyph_cache::GlyphCache::new(),
    );
    pipeline.set_raster_scale(raster_scale);
    let font_id = pipeline.font_id.expect("隔离字体库的主字体");
    let face_index = pipeline
        .font_system
        .db()
        .face(font_id)
        .expect("主字体面")
        .index;
    for synthesis in [
        GlyphSynthesis::None,
        GlyphSynthesis::Bold,
        GlyphSynthesis::Italic,
        GlyphSynthesis::BoldItalic,
    ] {
        let actual = pipeline_glyph(&mut pipeline, character, synthesis);
        let reference = freetype_glyph(
            &font_path,
            face_index,
            character,
            synthesis,
            LOGICAL_FONT_SIZE * raster_scale,
            raster_scale <= 1.01,
        );
        assert_matches_freetype(character, synthesis, &actual, &reference);
    }
}

#[test]
fn latin_synthesis_matches_freetype() {
    compare_with_freetype('A', 2.0);
}

#[test]
fn cjk_synthesis_matches_freetype() {
    compare_with_freetype('中', 2.0);
}

#[test]
fn latin_synthesis_matches_freetype_with_hinting() {
    compare_with_freetype('A', 1.0);
}

#[test]
fn cjk_synthesis_matches_freetype_with_hinting() {
    compare_with_freetype('中', 1.0);
}
