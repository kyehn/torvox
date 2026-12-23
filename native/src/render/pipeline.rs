//! GPU 渲染管线：着色器编译、绑定组与绘制调用。
use crate::render::Renderer;

pub(crate) const QUAD_VERTEX_COUNT: u32 = 6;

/// 终端单元着色器源码，管线创建与着色器校验测试共用。
pub(crate) const CELL_SHADER: &str = include_str!("../../shaders/cell.wgsl");

/// Kitty 图形协议着色器源码，管线创建与着色器校验测试共用。
pub(crate) const KGP_SHADER: &str = include_str!("../../shaders/kitty_graphics.wgsl");

pub(crate) const QUAD_CORNERS: &[[f32; 2]; 6] = &[
    [-1.0, -1.0],
    [1.0, -1.0],
    [-1.0, 1.0],
    [-1.0, 1.0],
    [1.0, -1.0],
    [1.0, 1.0],
];

pub(crate) fn quad_corner_buffer_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<[f32; 2]>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 0,
            shader_location: 0,
        }],
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
/// 着色器 uniform 缓冲的内容：投影矩阵与图集尺寸。
pub struct GpuUniforms {
    /// 正交投影矩阵（列主序，与 wgpu 的 `Matrix4` 内存布局一致）。
    pub projection: [[f32; 4]; 4],
    /// 字形图集尺寸（像素）：着色器用它把图集 UV 换算成像素偏移。
    pub atlas_size: [f32; 2],
    /// std140 尾部对齐：着色器侧把结构体大小取整到 16 的倍数（76 → 80），故本侧
    /// 也必须凑够 80 字节，否则 wgpu 以「绑定小于 `min_binding_size`」拒绝整个管线，
    /// 实例绘制全被丢弃、字形渲染结果全为 0。
    ///
    /// 这里曾有一个 `raster_scale` 字段：着色器读到它却从不使用（字形按 1:1 采样，
    /// 再乘一次会把字形缩回逻辑像素），写入它只是每帧多传一个从不参与运算的数。
    pub(crate) _padding: [f32; 2],
}

impl GpuUniforms {
    /// 构造 uniform 内容：投影矩阵 + 图集尺寸，尾部按 std140 规则补齐对齐。
    ///
    /// 尾部填充只能由本构造器写入：它必须与着色器侧的 std140 布局同步，
    /// 散落在各调用点的结构体字面量迟早会写出对不上的尺寸。
    #[must_use]
    pub fn new(projection: [[f32; 4]; 4], atlas_size: [f32; 2]) -> Self {
        Self {
            projection,
            atlas_size,
            _padding: [0.0; 2],
        }
    }
}

impl Renderer {
    /// cell 与 KGP 管线共用的绑定组布局：0 = uniforms，1 = 采样 RGBA 纹理，
    /// 2 = 过滤采样器。单点构造以防两条文本管线走偏。
    pub(crate) fn text_bind_group_layout(
        device: &wgpu::Device,
        label: &str,
    ) -> wgpu::BindGroupLayout {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(label),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        })
    }

    /// cell 与 KGP 两条文本管线共用的绑定组：uniform、图集纹理视图、采样器。
    /// 绑定顺序必须与 [`Self::text_bind_group_layout`] 一致，故只此一处创建。
    pub(crate) fn create_text_bind_group(
        device: &wgpu::Device,
        label: &str,
        layout: &wgpu::BindGroupLayout,
        uniform_buffer: &wgpu::Buffer,
        texture_view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(texture_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    /// 两条文本管线只差实例顶点布局与混合方式；入口点、图元状态、无深度全部
    /// 一致，单点构造以防走偏。
    fn create_text_pipeline(
        device: &wgpu::Device,
        label: &str,
        bind_group_layout: &wgpu::BindGroupLayout,
        shader: &wgpu::ShaderModule,
        instance_layout: wgpu::VertexBufferLayout<'static>,
        blend: Option<wgpu::BlendState>,
        format: wgpu::TextureFormat,
        fragment_entry: &str,
    ) -> wgpu::RenderPipeline {
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(&format!("{label} Layout")),
            bind_group_layouts: &[Some(bind_group_layout)],
            immediate_size: 0,
        });
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(quad_corner_buffer_layout()), Some(instance_layout)],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some(fragment_entry),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    }

    /// 建立单元的四个通道：正常（底色+文字）、普通底色、叠加底色、墨迹。
    ///
    /// Kitty 图像按 z 层夹在单元色块之间：深负层（z < INT32_MIN/2）在默认底色
    /// 之上、非默认底色之下；普通负层在普通底色之上、光标/选区/搜索高亮底色与
    /// 文字之下。无负层图像时仍只走正常通道。
    pub(crate) fn create_cell_pipelines(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> [wgpu::RenderPipeline; 4] {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Cell Shader"),
            source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Borrowed(CELL_SHADER)),
        });
        let bind_group_layout = Self::text_bind_group_layout(device, "Cell Bind Group Layout");
        // 图集**不是**预乘 alpha：着色器已把覆盖率解算成不透明色
        // （`cell.wgsl` 的 `color = mix(background, foreground, texel.r)`，
        // 两者 alpha 均来自 `color_to_float`，恒为 1.0），故对文字而言混合状态
        // 等价于覆盖写。它真正需要混合的是**半透明**的竖线/下划线光标标记
        // （alpha 0.7，见 `CellCursor::marker_background`）与带 alpha 的主题色。
        // 因此不要因为「文字看起来正常」就拆掉它——细光标标记在依赖它。
        let blend = Some(wgpu::BlendState::ALPHA_BLENDING);
        let pipeline = |label: &str, fragment_entry: &str| {
            Self::create_text_pipeline(
                device,
                label,
                &bind_group_layout,
                &shader,
                crate::render::CellInstance::buffer_layout(),
                blend,
                format,
                fragment_entry,
            )
        };
        [
            pipeline("Cell Pipeline", "fs_main"),
            pipeline("Cell Background Pipeline", "fs_background"),
            pipeline(
                "Cell Elevated Background Pipeline",
                "fs_background_elevated",
            ),
            pipeline("Cell Ink Pipeline", "fs_ink"),
        ]
    }

    pub(crate) fn create_kgp_pipeline(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> wgpu::RenderPipeline {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("KGP Shader"),
            source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Borrowed(KGP_SHADER)),
        });
        let bind_group_layout = Self::text_bind_group_layout(device, "KGP Bind Group Layout");
        Self::create_text_pipeline(
            device,
            "KGP Pipeline",
            &bind_group_layout,
            &shader,
            crate::render::KittyGraphicsInstance::buffer_layout(),
            // KGP 图像可能带 alpha（半透明 PNG）；REPLACE 会在透明区域绘出黑边。
            Some(wgpu::BlendState::ALPHA_BLENDING),
            format,
            "fs_main",
        )
    }

    /// 建立 KGP 文本管线（只编译着色器，不依赖图集纹理）。
    ///
    /// 挂载路径与渲染路径共用：前者把它从首帧里挪走（见 `render-stability` 的
    /// 「管线建立不得发生在渲染循环内」），后者只作兜底。返回是否本次新建，
    /// 兜底路径据此记录耗时。
    pub(crate) fn ensure_kgp_pipeline_created(&mut self) -> bool {
        let format = self
            .surface_config
            .as_ref()
            .map_or(wgpu::TextureFormat::Rgba8Unorm, |surface_config| {
                surface_config.format
            });
        if self.kgp_pipeline.is_some() && self.kgp_pipeline_format == Some(format) {
            return false;
        }
        let started = std::time::Instant::now();
        self.kgp_pipeline = Some(Self::create_kgp_pipeline(&self.device, format));
        self.kgp_pipeline_format = Some(format);
        // 旧管线派生的绑定组不可复用。
        self.kgp_bind_group = None;
        log::info!(
            "ensure_kgp_pipeline: created pipeline format={format:?} elapsed={:.3}ms",
            started.elapsed().as_secs_f64() * 1000.0,
        );
        true
    }

    pub(crate) fn ensure_kgp_pipeline(&mut self, config_width: u32, config_height: u32) {
        // 管线与图集纹理相互独立：即使本次没有图像，也先把着色器编译掉，
        // 首幅 kitty 图像就不会在渲染循环里承担这笔一次性代价。
        self.ensure_kgp_pipeline_created();
        if self.kgp_texture.is_none() {
            return;
        }

        if self.kgp_sampler.is_none() {
            self.kgp_sampler = Some(self.device.create_sampler(&wgpu::SamplerDescriptor {
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }));
        }
        let Some(sampler) = self.kgp_sampler.as_ref() else {
            return;
        };

        if self.kgp_uniform_buffer.is_none() {
            self.kgp_uniform_buffer = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("KGP Uniform Buffer"),
                size: std::mem::size_of::<GpuUniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let Some(uniform_buffer) = self.kgp_uniform_buffer.as_ref() else {
            return;
        };

        let uniforms = self.cell_uniforms(
            config_width as f32,
            config_height as f32,
            self.kgp_atlas_width as f32,
            self.kgp_atlas_height as f32,
        );
        self.queue
            .write_buffer(uniform_buffer, 0, bytemuck::cast_slice(&[uniforms]));

        let Some(texture) = self.kgp_texture.as_ref() else {
            return;
        };
        let Some(pipeline) = self.kgp_pipeline.as_ref() else {
            return;
        };

        // 绑定组只在其依赖的图集纹理变化时重建。
        //
        // 三项依赖里 uniform 内容每帧变（但它是缓冲绑定，不影响绑定组本身），
        // sampler 与 buffer 都在本函数里惰性创建一次；纹理则由 `set_kgp_atlas` 在
        // 新图集到达时替换并把本字段置空。此前无条件重建，等于每帧多一次
        // `create_view` 与 `create_bind_group`——终端图像常驻（ssh -t、htop、动画）
        // 时这就是每帧两次 GPU 对象分配 + 一处驱动内对象表增长。
        if self.kgp_bind_group.is_some() {
            return;
        }
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.kgp_bind_group = Some(Self::create_text_bind_group(
            &self.device,
            "KGP Bind Group",
            &pipeline.get_bind_group_layout(0),
            uniform_buffer,
            &view,
            sampler,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::{CELL_SHADER, KGP_SHADER};
    use wgpu::naga::front::wgsl;
    use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};

    /// 解析、校验与入口点一并断言，使语法错误、语义错误与入口缺失分别可见。
    fn assert_shader(name: &str, source: &str, expected_entry_points: &[&str]) {
        let module = wgsl::parse_str(source)
            .unwrap_or_else(|error| panic!("{name} 解析失败：{}", error.emit_to_string(source)));
        let mut validator = Validator::new(ValidationFlags::all(), Capabilities::default());
        validator
            .validate(&module)
            .unwrap_or_else(|error| panic!("{name} 校验失败：{}", error.emit_to_string(source)));
        let mut declared: Vec<&str> = module
            .entry_points
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        declared.sort_unstable();
        assert_eq!(declared, expected_entry_points, "{name} 入口点不符");
    }

    #[test]
    fn cell_shader_declares_vertex_and_fragment_entry_points() {
        assert_shader(
            "cell.wgsl",
            CELL_SHADER,
            &[
                "fs_background",
                "fs_background_elevated",
                "fs_ink",
                "fs_main",
                "vs_main",
            ],
        );
    }

    #[test]
    fn kgp_shader_declares_vertex_and_fragment_entry_points() {
        assert_shader("kitty_graphics.wgsl", KGP_SHADER, &["fs_main", "vs_main"]);
    }
}
