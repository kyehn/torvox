//! GPU 渲染管线：wgpu 实例管理、图集与字形渲染，无 CPU/Canvas 回退路径。
//! [`font`] 负责整形与光栅化，`pipeline` 构建管线，`pass` 驱动逐帧渲染。
//!
//! 图集纹理由普通字形与彩色位图共用 `Rgba8Unorm`：普通字形把同一覆盖率写进
//! 全部四个通道，着色器按 `texel.r` 取遮罩；彩色位图保留原始 RGBA，着色器按
//! `texel.rgb` 与 `texel.a` 做 alpha 合成。格式不是 sRGB，采样时不做 gamma 转换。

// ── 子模块 ──────────────────────────────────────────────────────────────
/// 字形管线：字体选择、光栅化、整形与图集缓存。
pub mod font;
pub mod kitty;

pub mod cell_builder;
pub mod context;
mod pass;
mod pipeline;
// 离屏渲染验证路径：程序化几何与带深度附件的
// LOD 网格仅供 crate 内测试，2D 终端渲染不需要深度附件，故不进正常构建。
// `pub(crate)` 即边界：本仓不定义 crate features（见 `STYLE.md`），故没有、
// 也不该有对外的开关能把这条路径编译进集成测试。
pub(crate) mod wgpu_backend;

#[cfg(test)]
mod tests;

// ── 再导出 ──────────────────────────────────────────────────────────────
pub use cell_builder::CellCursor;
#[cfg(test)]
pub(crate) use cell_builder::{SearchHighlight, blend_highlight, cell_highlight};
pub use context::Renderer;
pub use context::apply_scroll_px_offset;
pub use context::orthographic_projection;
pub use pipeline::GpuUniforms;
#[cfg(test)]
pub(crate) use pipeline::QUAD_CORNERS;

/// 测试计数器 `thread_local!` 的初始化值。
///
/// 刻意走非常量函数：clippy 在 aarch64-linux-android 目标上把 `thread_local!`
/// 的 const 初始化误判为「可改成 const」（host 目标不报），而本仓禁止在生产
/// 代码里写 `#[allow]`——非常量初始化即让该 lint 不再插手。
///
/// 渲染侧的几个计数器（预热遍、UV 归一化）共用此处，避免同一段理由与同一个
/// 变通在每处各写一遍。
#[cfg(test)]
pub(crate) fn test_counter_initial() -> u64 {
    0
}

/// 串行化 GPU 基准：软件 Vulkan（Mesa Lavapipe）下每个测试各自建设备，
/// 并行争抢 CPU 会使吞吐阈值抖动，故整段基准持有锁，保证一次只跑一个。
#[cfg(test)]
pub(crate) static GPU_BENCH_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

// ── 公开常量 ────────────────────────────────────────────────────────────
/// 渲染缩放系数：1.0 = 一像素一像素（密度由 surface 自身承担）。
pub const RENDER_SCALE: f32 = 1.0;

// ── 错误类型 ────────────────────────────────────────────────────────────
use thiserror::Error;

#[derive(Debug, Error)]
/// GPU 初始化或运行期失败。
///
/// `NoAdapter`/`DeviceRequest` 属初始化期不可恢复，`Surface` 属运行期可自愈。
pub enum GpuError {
    #[error("wgpu request adapter failed: {0}")]
    /// 系统没有可用的 GPU 适配器（初始化期不可恢复），携带底层原因。
    ///
    /// 原因 MUST 透传：适配器请求失败的根因（无可用后端、Vulkan 实例创建失败、
    /// 设备不支持所需能力）只在上游错误里。丢掉它就只剩「没有适配器」，而真机上
    /// 驱动缺失、权限受限与后端不可用三种情况在日志里再也分不开。
    NoAdapter(String),
    #[error("wgpu request device failed: {0}")]
    /// 请求 GPU 设备失败，携带底层原因。
    DeviceRequest(String),
    #[error("surface creation failed: {0}")]
    /// 创建可呈现 surface 失败，携带底层原因。
    Surface(String),
    /// 本帧没有可呈现的纹理：渲染暂停、surface 尚未挂载、平台收走了原生窗口
    /// （`BufferQueue` 被遗弃），或交换链尺寸需要重配。
    ///
    /// 属**可恢复**路径：宿主换新窗口重挂载后即恢复（见 `render-stability`
    /// 规范「渲染 surface 失效后自愈」），故日志级别低于 error——
    /// 详见 [`GpuError::is_recoverable`]。
    #[error("surface unavailable: {0}")]
    SurfaceUnavailable(String),
    /// 仅测试回读脚手架（`render_to_buffer`）构造，生产路径不产生。
    #[cfg(test)]
    #[error("buffer readback failed: {0}")]
    Readback(String),
}

impl GpuError {
    /// 该错误是否属于「本帧没画出来、但下一帧或换窗口后即可恢复」的一类。
    ///
    /// 判据是**类型**而非文案：只有 [`GpuError::SurfaceUnavailable`] 是可恢复的，
    /// 其余（管线缺失、单元转换失败、attach 失败……）都是真异常。
    ///
    /// 用途：日志分级。可恢复的一类按 debug 记（逐帧可能重复，不能淹掉
    /// W/E 闸门），真异常仍按 error 记。宿主侧另有「瞬时渲染错误」的限频汇总，
    /// 两者分工：本处给细节，宿主给频率。
    #[must_use]
    pub fn is_recoverable(&self) -> bool {
        matches!(self, GpuError::SurfaceUnavailable(_))
    }
}

// ── GPU 实例类型 ────────────────────────────────────────────────────────

/// 实例标志：只画墨迹，不铺底色。
///
/// 字形位图宽于单元格时，溢出部分由独立的补充四边形绘制；该四边形落在邻格里，
/// 铺自己的底色会把本格的背景染到邻格，故用此位让着色器跳过背景、只输出墨迹。
///
/// 位号取 23：高位与终端样式位（低位）拉开距离，互不挤占。
pub const INSTANCE_INK_ONLY: u32 = 1 << 23;

/// 实例标志：该四边形的底色等于终端默认背景（只由 Clear 铺底提供）。
pub const INSTANCE_DEFAULT_BACKGROUND: u32 = 1 << 22;

/// 实例标志：光标、选区（反选）或搜索高亮格的底色。普通负层图像不得盖住它，
/// 必须在普通负层之后、文字之前再铺一遍。
pub const INSTANCE_ELEVATED_BACKGROUND: u32 = 1 << 21;

/// 实例标志：图集内容是带独立 RGBA 的彩色位图，而非单色覆盖率遮罩。
/// 取尚空闲的 bit 10，避免挤占终端样式位与 `INSTANCE_INK_ONLY`。
pub const INSTANCE_COLOR_BITMAP: u32 = 1 << 10;

/// 实例标志：彩色位图使用预乘 alpha（COLR），而非独立 RGB 与 alpha（CBDT/CBLC）。
pub const INSTANCE_PREMULTIPLIED_ALPHA: u32 = 1 << 11;

/// 把浮点 RGBA 打包成一个 `u32`（每通道 8 位，R 在低字节）。
///
/// 与 WGSL `unpack4x8unorm` 同序。终端颜色源头是 8 位通道
/// （`byte_to_float`），混合/暗淡/光标 alpha 产生的中间值打包时
/// 四舍五入到最近的 1/255——与最终 8 位帧缓冲的量化同级，
/// 不可见。三组颜色由此从 48 字节压到 12 字节。
#[must_use]
pub fn pack_color(color: [f32; 4]) -> u32 {
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u32;
    channel(color[0])
        | (channel(color[1]) << 8)
        | (channel(color[2]) << 16)
        | (channel(color[3]) << 24)
}

/// [`pack_color`] 的逆：打包色还原为浮点 RGBA（测试与 CPU 侧判读用）。
#[must_use]
pub fn unpack_color(packed: u32) -> [f32; 4] {
    [
        (packed & 0xff) as f32 / 255.0,
        ((packed >> 8) & 0xff) as f32 / 255.0,
        ((packed >> 16) & 0xff) as f32 / 255.0,
        ((packed >> 24) & 0xff) as f32 / 255.0,
    ]
}

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
/// 单个终端单元的 GPU 实例：顶点着色器按此把单元四边形与图集字形画出来。
///
/// 56 字节：三组颜色与标志各打包为一个 `u32`（见 [`pack_color`]），
/// 此前 `[f32; 4]`×3 + f32 标志共 92 字节。整屏实例每帧上传，
/// 步长即带宽；几何/UV/bearing 保持 f32（亚像素精度不可量化）。
pub struct CellInstance {
    /// 单元四边形左下角（像素坐标）。
    pub quad_origin: [f32; 2],
    /// 字形在图集内的左上角（UV 归一化坐标）。
    pub atlas_offset: [f32; 2],
    /// 字形在图集内的宽高（UV 归一化尺寸）。
    pub atlas_size: [f32; 2],
    /// 前景色（[`pack_color`] 打包）。
    pub foreground: u32,
    /// 背景色（[`pack_color`] 打包）。
    pub background: u32,
    /// SGR 58 下划线/装饰色（[`pack_color`] 打包），上游回退到前景色。
    pub underline_color: u32,
    /// 单元四边形的宽高（像素）。
    pub quad_size: [f32; 2],
    /// 打包的样式标志（位定义见 `cell_flags`；另有 `INSTANCE_INK_ONLY`）。
    pub flags: u32,
    /// 字形相对单元原点的基线偏移 [x, y]（像素）。
    pub bearing: [f32; 2],
}

impl CellInstance {
    /// 前景色浮点视图（打包值的还原）。
    #[must_use]
    pub fn foreground_color(&self) -> [f32; 4] {
        unpack_color(self.foreground)
    }

    /// 背景色浮点视图（打包值的还原）。
    #[must_use]
    pub fn background_color(&self) -> [f32; 4] {
        unpack_color(self.background)
    }

    /// 下划线/装饰色浮点视图（打包值的还原）。
    #[must_use]
    pub fn underline_color_value(&self) -> [f32; 4] {
        unpack_color(self.underline_color)
    }

    /// 顶点属性布局：9 个属性槽，与 `cell.wgsl` 的输入一一对应。
    /// 颜色与标志是 `Uint32`，顶点着色器内解包（`unpack4x8unorm`）。
    pub const ATTRIBS: [wgpu::VertexAttribute; 9] = wgpu::vertex_attr_array![
        1 => Float32x2,
        2 => Float32x2,
        3 => Float32x2,
        4 => Uint32,
        5 => Uint32,
        10 => Uint32,
        6 => Float32x2,
        7 => Uint32,
        8 => Float32x2,
    ];

    /// 顶点缓冲布局：逐实例步进，步长为 `CellInstance` 的大小。
    #[must_use]
    pub fn buffer_layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<CellInstance>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBS,
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
/// 单个 Kitty 图像放置的 GPU 实例。
pub struct KittyGraphicsInstance {
    /// 放置四边形左下角（像素坐标）。
    pub quad_origin: [f32; 2],
    /// 放置四边形的宽高（像素）。
    pub quad_size: [f32; 2],
    /// 图像在图集内的左上角（像素坐标）。
    pub atlas_offset: [f32; 2],
    /// 图像在图集内的宽高（像素）。
    pub atlas_region: [f32; 2],
    /// 放置的整体透明度。
    pub alpha: f32,
    /// 层叠次序（kitty z-index），CPU 侧决定绘制顺序，着色器不读：它同时是填充
    /// 字段，把实例步长凑成 40 字节（8 的倍数，36 → 40）。负值画在文字之下。
    pub layer: f32,
}

impl KittyGraphicsInstance {
    /// 按给定几何构造放置实例。
    #[must_use]
    pub fn new(
        quad_origin: [f32; 2],
        quad_size: [f32; 2],
        atlas_offset: [f32; 2],
        atlas_region: [f32; 2],
        alpha: f32,
    ) -> Self {
        Self {
            quad_origin,
            quad_size,
            atlas_offset,
            atlas_region,
            alpha,
            layer: 0.0,
        }
    }

    /// 带上层叠次序（见 [`Self::layer`]）。
    #[must_use]
    pub fn with_layer(mut self, layer: i32) -> Self {
        self.layer = layer as f32;
        self
    }

    /// 顶点属性布局：5 个属性槽，与 `kitty.wgsl` 的输入一一对应。
    pub const ATTRIBS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
        1 => Float32x2,
        2 => Float32x2,
        3 => Float32x2,
        4 => Float32x2,
        5 => Float32,
    ];

    /// 顶点缓冲布局：逐实例步进，步长为 `KittyGraphicsInstance` 的大小。
    #[must_use]
    pub fn buffer_layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<KittyGraphicsInstance>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBS,
        }
    }

    /// 分层边界 `(under_text, deep_under_text)`：上游放置列表已按层升序，负层实例恰是前缀。
    /// `under_text` 为 `layer < 0` 的实例数（画在文字之下）；`deep_under_text` 为
    /// `layer < INT32_MIN/2` 的实例数（更画在单元底色之下，其余负层夹在底色与文字之间）。
    /// 生产帧与回读脚手架共用，绘制顺序（负层先于文字）只此一份。
    #[must_use]
    pub fn layer_boundaries(instances: &[Self]) -> (u32, u32) {
        let under_text = instances
            .iter()
            .take_while(|instance| instance.layer < 0.0)
            .count() as u32;
        let deep_under_text = instances
            .iter()
            .take_while(|instance| instance.layer < (i32::MIN / 2) as f32)
            .count() as u32;
        (under_text, deep_under_text)
    }
}

#[cfg(test)]
mod gpu_error_recoverability {
    use super::GpuError;

    /// 本帧没有可呈现的纹理属可恢复一类：宿主换新窗口重挂载后即恢复，
    /// 不得按 error 记（否则每次切后台都刷一条 E 级，淹没真缺陷）。
    #[test]
    fn surface_unavailable_is_recoverable() {
        assert!(GpuError::SurfaceUnavailable("begin_frame failed".into()).is_recoverable());
    }

    /// 其余错误都是真异常：管线缺失、单元转换失败、attach 失败、适配器缺失。
    #[test]
    fn other_errors_are_not_recoverable() {
        assert!(!GpuError::Surface("No render pipeline".into()).is_recoverable());
        assert!(!GpuError::NoAdapter("no suitable backend".into()).is_recoverable());
        assert!(!GpuError::DeviceRequest("no device".into()).is_recoverable());
    }
}
