//! COLR v1 的平台补充光栅接口：由 Android 在装载时注册，渲染层不反向依赖 Android。
use std::sync::OnceLock;

static COLR_V1_RASTERIZER: OnceLock<
    fn(&str, u32, char, f32) -> Option<swash::scale::image::Image>,
> = OnceLock::new();

/// 注册平台的 COLR v1 光栅实现；只由 Android 的 `JNI_OnLoad` 调用一次。
pub(crate) fn install_colr_v1_rasterizer(
    rasterizer: fn(&str, u32, char, f32) -> Option<swash::scale::image::Image>,
) {
    let _ = COLR_V1_RASTERIZER.set(rasterizer);
}

/// 经已注册的实现补充一个 COLR v1 字形；未注册平台时无可用实现。
pub(crate) fn rasterize_colr_v1(
    font_path: &str,
    face_index: u32,
    code_point: char,
    raster_size: f32,
) -> Option<swash::scale::image::Image> {
    COLR_V1_RASTERIZER.get()?(font_path, face_index, code_point, raster_size)
}
