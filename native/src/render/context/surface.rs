use super::Renderer;

#[cfg(any(target_os = "android", test))]
use crate::render::GpuError;

// ── 表面配置、格式与投影 ────────────────────────────────────────────
/// 为给定视口尺寸创建正交投影矩阵。
#[must_use]
pub fn orthographic_projection(width: f32, height: f32) -> [[f32; 4]; 4] {
    [
        [2.0 / width, 0.0, 0.0, 0.0],
        [0.0, -2.0 / height, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [-1.0, 1.0, 0.0, 1.0],
    ]
}

/// 按视口 Y 像素偏移平移正交投影（正值 = 内容下移）。屏幕 Y 向下增长而 NDC Y
/// 向上增长，故偏移从平移行中减去；高度或偏移为 0 时矩阵不变。
#[must_use]
pub fn apply_scroll_px_offset(
    mut proj: [[f32; 4]; 4],
    scroll_px: f32,
    height: f32,
) -> [[f32; 4]; 4] {
    if height > 0.0 && scroll_px != 0.0 {
        proj[3][1] -= scroll_px * 2.0 / height;
    }
    proj
}

/// 顶点缓冲的下限字节数。wgpu 拒绝 0 字节的缓冲，而调用方的空列表提前返回
/// 并不构成该下限的来源——留一个最小值让契约与 wgpu 的要求对齐。
pub const MIN_VERTEX_BUFFER_SIZE: u64 = 64;

/// Android 窗口缓冲格式 `WINDOW_FORMAT_RGBA_8888`（= `AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM`）。
///
/// 与交换链格式一一对应：该格式在 Vulkan 上是 `VK_FORMAT_R8G8B8A8_UNORM`，即
/// wgpu 的 [`wgpu::TextureFormat::Rgba8Unorm`]；宿主侧 `SurfaceHolder` 置的
/// `PixelFormat.RGBA_8888` 是同一件事的 Android 说法。三处必须同格式，否则呈现
/// 的像素布局与渲染写入的布局不一致。
///
/// 挂载路径（`ANativeWindow_setBuffersGeometry`）用它，交换链路径
/// （`Renderer::select_surface_format`）取与之对应的 `Rgba8Unorm`。
pub const WINDOW_FORMAT_RGBA_8888: i32 = 1;

/// 交换链尺寸的唯一计算点：按跨渲染器固定的 `RENDER_SCALE` 缩放，再钳制到
/// `[1, max_texture_dimension_2d]`。
///
/// `attach_surface` 与 `reconfigure_swapchain` 两条挂载路径 MUST 共用本函数。
/// 超限的 surface 交给 `configure` 时，`configure` 无返回值，失败只经
/// `get_current_texture` 的 Lost 状态异步上报——表现为永久黑屏且没有直接错误；
/// 缩放与钳制各写一份则补了钳制的那条路径会给另一条留下这个缺口。
/// 与 `select_surface_format` 同理：唯一调用方仅 Android 存在，故限定为
/// Android 生产构建 + 测试，而非加 `allow(dead_code)`。
#[cfg(any(target_os = "android", test))]
pub(crate) fn surface_extent(width: u32, height: u32, max_texture_dimension_2d: u32) -> (u32, u32) {
    let limit = max_texture_dimension_2d.max(1);
    let scaled = |dim: u32| ((dim as f32 * crate::render::RENDER_SCALE) as u32).clamp(1, limit);
    (scaled(width), scaled(height))
}

impl Renderer {
    /// 从适配器报告的格式里**指名**挑一个能承载颜色的交换链格式。
    ///
    /// 此前是「取第一个非 sRGB 格式」——那等于让设备决定我们会去申请哪种窗口缓冲。
    /// 表面格式列表不全是能承载颜色的格式：驱动可以按任何顺序报告单通道格式，
    /// 旧取法在这种设备上就会选中 R8。渲染进 R8 目标只有灰度一个通道，颜色是错的。
    ///
    /// 旁注（日志里那组 `mali_gralloc` 报错与本节取舍无关，不要据此改选格式）：
    /// 「Requested R8 format is not supported with this allocator」来自平台
    /// `libvulkan` 的 `GetPhysicalDeviceSurfaceFormatsKHR`——它合成候选列表时无条件
    /// 对 `R8_UNORM` 调 `AHardwareBuffer_isSupported`，探测描述符固定为
    /// `1x1x1 / format 0x38 / usage 0xb00`。配置成 `Rgba8Unorm` 时同样出现，
    /// 条目数只随表面格式查询次数变，见 `openspec/specs/logcat-hygiene`。
    ///
    /// 取舍顺序：Rgba8Unorm（与 `SurfaceFlinger` 默认 `RGBA_8888` 原生对应，无需 sRGB 视图）
    /// → 其它非 sRGB 的 RGBA/BGRA 8 位 → sRGB 的 RGBA/BGRA 8 位 → 任意非 sRGB 的
    /// 多通道格式 → 任意多通道格式。**单通道与双通道格式一律不选**：颜色渲染不出来。
    /// 每一档退化都记一条日志，避免「用了个奇怪格式」这件事再次无声发生。
    ///
    /// 首选的 `Rgba8Unorm` 与窗口缓冲格式 [`WINDOW_FORMAT_RGBA_8888`] 一一对应
    /// （`VK_FORMAT_R8G8B8A8_UNORM`）：窗口缓冲格式与交换链格式必须同格式，否则呈现
    /// 的像素布局与写入布局不一致。
    /// 与 `select_present_mode` 同理：唯一调用方 `attach_surface` 仅 Android 存在，
    /// 故限定为 Android 生产构建 + 测试，而非加 `allow(dead_code)`。
    #[cfg(any(target_os = "android", test))]
    pub(crate) fn select_surface_format(
        caps: &wgpu::SurfaceCapabilities,
    ) -> Result<wgpu::TextureFormat, GpuError> {
        let rgba_family = |candidate: &wgpu::TextureFormat| {
            matches!(
                candidate,
                wgpu::TextureFormat::Rgba8Unorm
                    | wgpu::TextureFormat::Bgra8Unorm
                    | wgpu::TextureFormat::Rgba8UnormSrgb
                    | wgpu::TextureFormat::Bgra8UnormSrgb
            )
        };
        // 交换链目标至少要三个分量：R8（1 分量）与 RG8（2 分量）渲染不出颜色。
        let carries_color = |candidate: &wgpu::TextureFormat| candidate.components() >= 3;
        if let Some(format) = caps
            .formats
            .iter()
            .copied()
            .find(|candidate| *candidate == wgpu::TextureFormat::Rgba8Unorm)
        {
            return Ok(format);
        }
        if let Some(format) = caps
            .formats
            .iter()
            .copied()
            .find(|candidate| rgba_family(candidate) && !candidate.has_srgb_suffix())
        {
            log::warn!("attach_surface: 设备未提供 Rgba8Unorm，退到交换链格式 {format:?}");
            return Ok(format);
        }
        // 宁可要 sRGB 的 RGBA8，也不要非 RGBA 族：单通道目标渲染出来只有灰度，
        // gamma 不对只是偏亮/偏暗，颜色正确性远比 gamma 重要。
        if let Some(format) = caps
            .formats
            .iter()
            .copied()
            .find(|candidate| rgba_family(candidate))
        {
            log::warn!(
                "attach_surface: 只有 sRGB 的 RGBA8 可用，交换链退到 {format:?}（gamma 会偏）"
            );
            return Ok(format);
        }
        if let Some(format) = caps
            .formats
            .iter()
            .copied()
            .find(|candidate| !candidate.has_srgb_suffix() && carries_color(candidate))
        {
            log::error!(
                "attach_surface: 适配器只提供非 RGBA8 族格式，交换链退到 {format:?}；\
                 该格式的窗口缓冲若不可分配，画面将无法呈现"
            );
            return Ok(format);
        }
        if let Some(format) = caps
            .formats
            .iter()
            .copied()
            .find(|candidate| carries_color(candidate))
        {
            log::error!(
                "attach_surface: 适配器只提供 sRGB 的非常规格式，交换链退到 {format:?}（gamma 会偏）"
            );
            return Ok(format);
        }
        Err(GpuError::Surface(
            "attach_surface: no color surface format (单通道/双通道格式渲染不出颜色，且可能不可分配)"
                .into(),
        ))
    }

    /// 宿主构建排除了仅 Android 的 `attach_surface` 调用方，本函数在宿主上会成为死代码，
    /// 故限定为 Android 生产构建 + 测试，而非加 `allow(dead_code)`。
    #[cfg(any(target_os = "android", test))]
    pub(crate) fn select_present_mode(caps: &wgpu::SurfaceCapabilities) -> wgpu::PresentMode {
        // 渲染稳定性 spec §3「滚动不得有可见撕裂」：Immediate 无 vsync 直通
        // 扫描线，滚动时必然撕裂，且让渲染线程无界冲刷（真机实测 166fps，
        // 多数帧被显示端丢弃）。优先 Mailbox（vsync 节拍 + 新帧覆盖旧帧、
        // 无背压——滚动终端里「最新帧永远胜出」正是所需取舍，见下方
        // attach_surface 对 desired_maximum_frame_latency=2 的注释），其次
        // Fifo（标准 vsync），再 AutoVsync；Immediate 仅作驱动只支持它时的
        // 最后兜底。
        if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else if caps.present_modes.contains(&wgpu::PresentMode::Fifo) {
            wgpu::PresentMode::Fifo
        } else if caps.present_modes.contains(&wgpu::PresentMode::AutoVsync) {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::Immediate
        }
    }

    /// 按新的像素尺寸重建交换链配置。
    ///
    /// 与「重新挂载 surface」不同：surface 本身还在（切后台再回前台、或宿主只改了
    /// 窗口尺寸），此时只需改交换链尺寸，不必重走 `attach_surface` 的慢路径。尺寸
    /// 未变时直接返回——每次 resize 都重建配置会让驱动重置 present 节拍。
    ///
    /// 重建后强制全量重绘：累加器里的内容属于旧尺寸，对不上新交换链。
    #[cfg(target_os = "android")]
    pub fn reconfigure_swapchain(&mut self, width: u32, height: u32) {
        let (surface, config) = match (self.surface.as_ref(), self.surface_config.as_mut()) {
            (Some(surface), Some(config)) => (surface, config),
            _ => return,
        };
        let (scaled_width, scaled_height) =
            surface_extent(width, height, self.device.limits().max_texture_dimension_2d);
        if config.width == scaled_width && config.height == scaled_height {
            return;
        }
        config.width = scaled_width;
        config.height = scaled_height;
        super::gpu::note_gpu_op(super::gpu::GpuOp::Configure);
        surface.configure(&self.device, config);

        // 累加器内容属于旧尺寸，reconfigure 后强制全量重绘（同 attach 慢路径）。
        // 否则空闲 shell 会永远持有重建后为空的累加器——空闲门控只在
        // `frame_invalidated` 时重绘，导致输入法 resize / 切后台且 surface 保留时黑屏或闪烁。
        self.frame_texture = None;
        self.frame_view = None;
        self.frame_invalidated = true;
        // 旧尺寸的累加器已丢弃：尺寸对不上新交换链，它也不再是「保留帧」。
        self.frame_content_valid = false;

        self.projection_width = scaled_width;
        self.projection_height = scaled_height;

        if let Some(buf) = &self.cell_uniform_buffer {
            let atlas_width = self
                .atlas_texture
                .as_ref()
                .map_or(0, |atlas_texture| atlas_texture.width());
            let atlas_height = self
                .atlas_texture
                .as_ref()
                .map_or(0, |atlas_texture| atlas_texture.height());
            let uniforms = self.cell_uniforms(
                scaled_width as f32,
                scaled_height as f32,
                atlas_width as f32,
                atlas_height as f32,
            );
            self.queue
                .write_buffer(buf, 0, bytemuck::cast_slice(&[uniforms]));
        }

        log::info!(
            "RECONFIGURE_SWAPCHAIN: {}x{} (projection updated)",
            width,
            height
        );
    }
}
