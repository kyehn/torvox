//! 帧提交：实例上传、脏带合成与呈现。
use super::acquire::ACQUIRE_TIMEOUT;
use super::bands::{
    band_copy_ranges, ensure_instance_capacity, instance_upload_layout, partial_frame_bands,
    partial_instance_uploads, presented_copy_ranges,
};
use crate::render::GpuError;
use crate::render::Renderer;
use crate::render::context::MIN_VERTEX_BUFFER_SIZE;
use crate::render::pipeline::QUAD_VERTEX_COUNT;
use crate::slow_log::CountedLogThrottle;

/// 渲染分段慢帧诊断的限频闸门。
///
/// 静态而非渲染态字段：渲染态是**全局单例**（`RENDER_STATE`），挂在它上面与静态
/// 等价，却要多改构造路径。此处每类诊断一个闸门，互不吞掉。
static SLOW_RENDER_PHASE_THROTTLE: CountedLogThrottle = CountedLogThrottle::new();
/// 单元构建慢帧诊断的限频闸门（与渲染分段各自限频）。
static SLOW_CELL_BUILD_THROTTLE: CountedLogThrottle = CountedLogThrottle::new();

/// 实例缓冲扩容后的尺寸：自当前尺寸起翻倍直至容纳 `needed_size`。
///
/// 调用方保证 `current_size < needed_size`。翻倍上限不另设：当前尺寸
/// 小于需求时翻倍至多超出需求一倍，浪费有界；需求本身跳增时
/// （切大屏）直接落到需求量级，不逐档重建。
pub(super) fn instance_buffer_grown_size(current_size: u64, needed_size: u64) -> u64 {
    let mut size = current_size.max(1);
    while size < needed_size {
        size = size.saturating_mul(2);
    }
    size
}
/// 绘制一段 Kitty 图集实例。
///
/// 生产帧与回读脚手架共用：文字之下的负层与文字之上的其余层只是区间不同，
/// 分成两份实现时绘制顺序（尤其是负层必须先于文字）会在其中一条路径里悄悄丢失。
pub(super) fn draw_kgp_range(
    render_pass: &mut wgpu::RenderPass<'_>,
    pipeline: &wgpu::RenderPipeline,
    bind_group: &wgpu::BindGroup,
    quad_vertex_buffer: &wgpu::Buffer,
    kgp_instance_buffer: Option<&wgpu::Buffer>,
    range: std::ops::Range<u32>,
) {
    if range.is_empty() {
        return;
    }
    render_pass.set_pipeline(pipeline);
    render_pass.set_bind_group(0, bind_group, &[]);
    render_pass.set_vertex_buffer(0, quad_vertex_buffer.slice(..));
    if let Some(instance_buffer) = kgp_instance_buffer {
        render_pass.set_vertex_buffer(1, instance_buffer.slice(..));
    }
    render_pass.draw(0..QUAD_VERTEX_COUNT, range);
}

/// 单颜色附件：整帧写入 `load` 指定的内容后保留。
pub(super) fn store_attachment(
    view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> [Option<wgpu::RenderPassColorAttachment<'_>>; 1] {
    [Some(wgpu::RenderPassColorAttachment {
        view,
        resolve_target: None,
        ops: wgpu::Operations {
            load,
            store: wgpu::StoreOp::Store,
        },
        depth_slice: None,
    })]
}

impl Renderer {
    /// 保留帧可否呈现：累加器里必须有一帧**已渲染**的内容，且尺寸与格式都跟新交换链
    /// 一致（`copy_texture_to_texture` 要求逐项相等），且交换链纹理支持 `COPY_DST`
    /// （拷贝的目的地）。
    ///
    /// 「内容已渲染」与「内容还新鲜」是两回事：暂停期写入的输出让累加器变陈旧
    /// （见 [`Self::frame_invalidated`]),但那正是用户离开时看到的那一帧——warmup 要
    /// 呈现的正是它；而从未渲染过的累加器内容未定义，呈现它等于把未初始化纹理端
    /// 屏幕上。
    pub(super) fn retained_frame_presentable(
        surface_loss_injected: bool,
        content_valid: bool,
        swapchain_copy_supported: bool,
        retained: Option<(u32, u32, wgpu::TextureFormat)>,
        target: (u32, u32, wgpu::TextureFormat),
    ) -> bool {
        !surface_loss_injected
            && content_valid
            && swapchain_copy_supported
            && retained.is_some_and(|size| size == target)
    }
    /// Present one frame immediately (启动黑屏防护、渲染稳定性 spec §4)：
    /// 首个内容帧要等 shell 输出 + 冷启动（SwiftShader 上实测数百毫秒），
    /// 期间交换链一帧未提交，屏幕保持空黑；静默 shell 时甚至永远不会来内容帧。
    /// 由 `attach_surface` 在渲染线程启动前调用（无竞争），用带超时的 acquire
    /// worker 取回当前纹理并提交，让表面立即可见。
    ///
    /// 呈现内容按可用性降级：帧累加器里保有**上一帧**且未失效（同会话销毁重建，
    /// 见 `attach_surface` 的 `resume_last_frame`）时优先呈现它——用户看到的还是
    /// 离开时的画面，而不是 300ms 的纯底色；累加器缺席或已失效（冷启动、尺寸/
    /// 格式变化）才退回背景色清屏。
    pub fn warmup(&mut self) {
        // 新交换链的图像内容未知（至多一张被 warmup 整幅写过）：年龄
        // 假设作废，后续部分帧整幅拷贝直到历史重新攒满。warmup 本身
        // 整幅呈现成功后记为历史第一帧（见函数末尾）。
        self.invalidate_swapchain_age();
        let Some(surface) = self.surface.as_ref() else {
            return;
        };
        let Some(config) = self.surface_config.as_ref() else {
            return;
        };
        // 先复制配置值：函数末尾记历史/判死都要 &mut self，
        // 不能让 config 的借用活到那时。
        let (config_width, config_height, config_format) =
            (config.width, config.height, config.format);
        let acquired = self.acquire_texture(surface, config_width, config_height, ACQUIRE_TIMEOUT);
        // 测试注入下 warmup 只清屏、不呈现缓存帧。注入模拟的是 BufferQueue 被废弃
        // ——渲染循环的帧按 surface 级失败处理（begin_frame 同口径），「无缓冲区」
        // 的稳定态据此成立；但 warmup 的清屏 present 是生产路径「无内容帧期间的
        // 兜底底色」，量测开孔像素的用例（SurfaceLossRecovery）量到的就是它：
        //  - 全跳过（先前的修法）会让开孔连终端底色都没有，透出窗口 windowBackground
        //    （实测 spread=0 medianDeviation=33）；
        //  - 缓存帧照常呈现（更早的修法）会把稳定态填上一帧内容，量到的不是纯底色
        //    （实测 spread=215）。
        // 清屏帧不算「缓冲区恢复」：surfaceBufferPresent 只由渲染循环的 count>0
        // 上报，「无缓冲区」轮询断言不受本帧影响。
        if self.surface_loss_injected {
            log::warn!("surface loss injected for test; warmup presents background clear only");
        }
        let Some(output) = acquired.into_texture() else {
            // 取不到纹理就什么都没呈现：开孔在下一帧渲染出来之前是空的（平台会
            // 露出后方的桌面/上一个应用）。这正是「切后台返回闪一下」的那一段，
            // 故必须出声——静默返回等于把闪烁的原因藏起来。
            log::warn!(
                "warmup: could not acquire a texture; the surface stays empty until the first frame"
            );
            return;
        };
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Warmup Encoder"),
            });
        // 上一帧可复现：累加器里有一帧**已渲染**的内容，尺寸与格式都与新交换链一致
        // （copy 合法）。注入下恒走清屏（见上方注释）：呈现缓存帧会把「无缓冲区」
        // 稳定态填上。
        //
        // 判据取「内容已定义」而非「内容还新鲜」：暂停期写入的输出让累加器变陈旧
        // （`frame_invalidated`），但那正是用户离开时看到的那一帧，要呈现的正是它。
        // 陈旧只影响**下一帧**能否走部分渲染路径，与此处无关。
        let resume = Self::retained_frame_presentable(
            self.surface_loss_injected,
            self.frame_content_valid,
            self.swapchain_copy_supported,
            self.frame_texture
                .as_ref()
                .map(|texture| (texture.width(), texture.height(), texture.format())),
            (config_width, config_height, config_format),
        );
        if resume {
            log::info!(
                "warmup: presenting the retained last frame ({}x{})",
                config_width,
                config_height
            );
            // SAFETY（借用）：累加器与交换链纹理互不重叠，copy 合法。
            if let Some(texture) = self.frame_texture.as_ref() {
                encoder.copy_texture_to_texture(
                    texture.as_image_copy(),
                    output.texture.as_image_copy(),
                    wgpu::Extent3d {
                        width: config_width,
                        height: config_height,
                        depth_or_array_layers: 1,
                    },
                );
            }
        } else {
            log::info!(
                "warmup: no retained frame to present ({}x{}), clearing to the background",
                config_width,
                config_height
            );
            let view = output
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());
            let _render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Warmup Pass"),
                color_attachments: &store_attachment(&view, wgpu::LoadOp::Clear(self.background)),
                depth_stencil_attachment: None,
                ..Default::default()
            });
        }
        crate::render::context::note_gpu_op(crate::render::context::GpuOp::Submit);
        let submitted = self
            .queue
            .submit(std::iter::once(encoder.finish()))
            .is_some();
        if !submitted {
            log::warn!("warmup: queue submission failed; presenting without the clear pass");
            self.mark_surface_invalidated();
        }
        crate::render::context::note_gpu_op(crate::render::context::GpuOp::Present);
        self.queue.present(output);
        if submitted {
            // warmup 整幅写过一张图像：记为已呈现历史第一帧，后续还须
            // 三次整幅拷贝才攒满年龄上限、允许部分拷贝。提交失败时
            // 呈现的可能是未定义内容，不记账且年龄保持未知。
            self.record_presented_damage(vec![(0, config_height)]);
        }
    }
    /// KGP 实例是否需要上传（纯函数，判定表见 `pass::tests`）：脏标志置位、
    /// 实例字节与上次上传不同、或缓冲缺失/容量不足时才传。空实例永不传
    /// （绘制区间为空，缓冲里的旧内容不会被读）。
    pub(super) fn kgp_upload_needed(
        instances_dirty: bool,
        uploaded_instances: &[crate::render::KittyGraphicsInstance],
        kgp_instances: &[crate::render::KittyGraphicsInstance],
        buffer_size: Option<u64>,
    ) -> bool {
        if kgp_instances.is_empty() {
            return false;
        }
        let needed_size = (kgp_instances.len()
            * std::mem::size_of::<crate::render::KittyGraphicsInstance>())
            as u64;
        instances_dirty
            || bytemuck::cast_slice::<crate::render::KittyGraphicsInstance, u8>(uploaded_instances)
                != bytemuck::cast_slice::<crate::render::KittyGraphicsInstance, u8>(kgp_instances)
            || buffer_size.is_none_or(|size| size < needed_size)
    }

    /// 按需上传 KGP 实例：实例未变且缓冲完好时跳过（静止图像不再逐帧
    /// 整段 `write_buffer`）。生产帧与回读共用同一缓冲与脏标志，
    /// 两条路径的缓存结论才不会互相过期。
    pub(super) fn upload_kgp_instances(
        &mut self,
        kgp_instances: &[crate::render::KittyGraphicsInstance],
        label: &str,
    ) {
        if !Self::kgp_upload_needed(
            self.kgp_instances_dirty,
            &self.kgp_uploaded_instances,
            kgp_instances,
            self.kgp_instance_buffer
                .as_ref()
                .map(|buffer| buffer.size()),
        ) {
            // 空实例也清脏：缓冲内容与「无实例」无关，下次非空时由字节
            // 比较（缓存已同步为空）重新判定。
            if self.kgp_uploaded_instances.len() != kgp_instances.len() {
                self.kgp_uploaded_instances.clear();
                self.kgp_uploaded_instances.extend_from_slice(kgp_instances);
            }
            self.kgp_instances_dirty = false;
            return;
        }
        // 先克隆设备/队列句柄，避开与 `&mut self.kgp_instance_buffer` 的借用冲突。
        let device = self.device.clone();
        let queue = self.queue.clone();
        Self::upload_instances(
            &device,
            &queue,
            &mut self.kgp_instance_buffer,
            bytemuck::cast_slice(kgp_instances),
            0,
            label,
        );
        self.kgp_uploaded_instances.clear();
        self.kgp_uploaded_instances.extend_from_slice(kgp_instances);
        self.kgp_instances_dirty = false;
    }

    /// 两类实例共用的上传：容量不足时按需重建，否则原地覆写到 `offset_bytes`。
    pub(super) fn upload_instances(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        instance_buffer: &mut Option<wgpu::Buffer>,
        instance_data: &[u8],
        offset_bytes: u64,
        label: &str,
    ) {
        if instance_data.is_empty() {
            return;
        }
        let needed_size = offset_bytes + instance_data.len() as u64;
        let current_size = instance_buffer.as_ref().map_or(0, |buf| buf.size());
        if current_size < needed_size {
            // 几何增长：按需精确重建时实例数逐帧小步增长（滚动、输出渐增）
            // 每帧都要新建 GPU 缓冲；翻倍使重建次数对数化，浪费至多一倍。
            let grown_size = instance_buffer_grown_size(current_size, needed_size);
            *instance_buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: grown_size.max(MIN_VERTEX_BUFFER_SIZE),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        if let Some(buf) = instance_buffer.as_ref() {
            queue.write_buffer(buf, offset_bytes, instance_data);
        }
    }
    /// 渲染一帧（合并通道/脏带架构说明见 [`Self::render_frame_with_plan`]）。
    pub fn render_frame_with_plan(
        &mut self,
        instances: &[crate::render::CellInstance],
        kgp_instances: &[crate::render::KittyGraphicsInstance],
        kgp_overlay_dirty: bool,
        plan: &crate::render::cell_builder::FramePatch,
    ) -> Result<(), GpuError> {
        let dirty_bands = &plan.bands[..];
        // 暂停期不呈现且必须报“未呈现”：调用方以 Ok 即推进 last_frame，
        // 会把从未上屏的新帧记为已呈现，后续 Idle 误判“已最新”不再补刷
        //（IME 弹出时输入不可见、隐藏后才出现的主因）。
        if self.render_paused {
            return Err(GpuError::SurfaceUnavailable("render paused".to_string()));
        }
        // 未暂停时 surface 与 config 必须可用。
        if self.surface.is_none() || self.surface_config.is_none() {
            return Err(GpuError::SurfaceUnavailable(
                "no surface configured".to_string(),
            ));
        }

        let frame_start = std::time::Instant::now();
        let mut frame_ctx = self
            .begin_frame()
            .ok_or_else(|| GpuError::SurfaceUnavailable("begin_frame failed".to_string()))?;
        let begin_done = std::time::Instant::now();

        let config_width = frame_ctx.config_width;
        let config_height = frame_ctx.config_height;
        // 克隆持有，使其活得比下方对 &mut self 的调用更久。
        let swapchain_view = frame_ctx.view.clone();
        let encoder = &mut frame_ctx.encoder;

        // ── 选定渲染目标（必须早于 `pipeline` 借用 self） ──
        let format = self.pipeline_format;
        let accumulator_view = if self.swapchain_copy_supported {
            self.ensure_frame_texture(config_width, config_height, format)
        } else {
            None
        };

        // 克隆 `Arc` 句柄而非借用 `self.cell_pipeline`：后面还要 `&mut self`
        // （`invalidate_swapchain_age` / `upload_kgp_instances`），持着 `&self`
        // 字段引用会与之冲突。
        let Some(pipeline) = self.cell_pipeline.clone() else {
            // 管线缺失：本帧画不了，但已取到的交换链纹理必须归还——直接丢弃
            // 会让那张图像永不归还（wgpu-hal 的 Vulkan 后端丢弃未呈现纹理时
            // 是空实现），几帧之后交换链便再也拿不到可用图像。
            super::release_acquired_texture(
                &self.device,
                &self.queue,
                frame_ctx.texture,
                self.background,
            );
            // 额外呈现了一张清屏纹理：轮换多走一格，年龄假设作废。
            self.invalidate_swapchain_age();
            return Err(GpuError::Surface("No render pipeline".to_string()));
        };

        log::trace!(
            "render_frame: {} instances, surface={}, pipeline={}, bind_group={}",
            instances.len(),
            self.surface.is_some(),
            self.cell_pipeline.is_some(),
            self.cell_bind_group.is_some(),
        );

        // ── 叠加与部分路径状态（必须早于实例上传：脏带清除实例会拼进上传缓冲） ──
        let kgp_present = !kgp_instances.is_empty();
        // kitty 图像按 z-index 分层：上游放置列表已按层升序，故负层实例恰是前缀。
        // 负层画在文字之下；其中 z < INT32_MIN/2 的更画在单元底色之下（上游文档：
        // 更低的负层才落到非默认底色之下），其余负层夹在底色与文字之间。
        let (under_text, deep_under_text) =
            crate::render::KittyGraphicsInstance::layer_boundaries(kgp_instances);
        // 滚动一致性（scroll-residual）：viewport_scroll_px 只平移当帧新
        // 绘几何，累加器的旧像素不会移动；脏带部分路径以 Load 叠在新内容
        // 上，旧偏移位置与屏幕边缘条带残留旧像素（用户主诉滚动底部残留/
        // 撕裂）。偏移非零或自上一呈现帧发生变化时强制全量自包含重绘
        // （Clear(背景)+全部实例），偏移归零且稳定后恢复部分渲染。
        let scroll_active = Self::is_scroll_offset_active(
            self.viewport_scroll_px,
            self.last_drawn_viewport_scroll_px,
        );
        if Self::is_large_scroll_jump(
            self.viewport_scroll_px,
            self.last_drawn_viewport_scroll_px,
            plan.cell_height_px,
        ) {
            // 滚动大跳变：历史损伤坐标与当前内容错位整行以上。本帧已由
            // 滚动门控全量重绘并整幅拷贝；另作废年龄假设，使后续部分
            // 帧也整幅拷贝直到历史按新坐标重新攒满。
            self.invalidate_swapchain_age();
        }
        // 负层图像与脏带不相交时可走部分帧：图像像素留在累加器、脏带不触碰；
        // 相交时仍全量，保证负层夹在底色与文字之间的层序。
        let under_text_untouched = under_text == 0
            || dirty_bands.iter().all(|band| {
                !Self::kgp_touched_by_band(
                    &kgp_instances[..under_text as usize],
                    band,
                    plan.cell_height_px,
                )
            });
        let partial = under_text_untouched
            && Self::should_render_partial_frame(
                accumulator_view.is_some(),
                self.frame_invalidated,
                dirty_bands.len(),
                kgp_overlay_dirty,
                scroll_active,
            );
        // 脏带清除实例（仅部分帧）：空单元只在有光标时收缩为光标标记，格内其余
        // 区域不被本帧覆盖，故 LoadOp::Load 上的脏带重绘会留下陈旧像素——最明显的
        // 是永不消失的旧光标块（模拟器实证：色块累积在此前每个光标列上）。单元着色
        // 器把 has_glyph=0 四边形直接以背景色填充，故每带一个清除实例即可在重绘
        // 前抹掉陈旧像素，无需额外管线。
        let clear_instances = if partial {
            self.band_clear_instances(
                dirty_bands,
                plan.cell_height_px,
                config_width,
                config_height,
            )
        } else {
            Vec::new()
        };
        let clear_count = clear_instances.len() as u32;
        // 清除段与真实例作为同一缓冲的两段写入（免掉拼接中间 Vec：每个部分帧都要
        // 为几枚清除四边形整份复制约 190KB 实例数组）。容量按两段之和一次算足——
        // 先写清除段再为真实例扩容重建缓冲，会把刚落盘的清除段丢掉。
        let (clear_end, draw_end) = instance_upload_layout(clear_count as usize, instances.len());
        ensure_instance_capacity(
            &self.device,
            &mut self.instance_buffer,
            draw_end,
            "Instance Buffer",
        );
        Self::upload_instances(
            &self.device,
            &self.queue,
            &mut self.instance_buffer,
            bytemuck::cast_slice(&clear_instances[..]),
            0,
            "Instance Buffer",
        );
        // 部分帧只上传脏带覆盖的实例：干净行的槽位本帧不被绘制（绘制只覆盖脏带
        // 切片），留着上一帧的内容即可。整份上传等于每帧把约 120KB 白传给 GPU，
        // 而部分帧实际需要的往往只有一行（不足 1KB）。
        let instance_stride = std::mem::size_of::<crate::render::CellInstance>() as u64;
        let uploaded_bytes = if partial {
            let mut uploaded = 0u64;
            for (offset, range) in partial_instance_uploads(dirty_bands, instances.len(), clear_end)
            {
                uploaded += range.len() as u64 * instance_stride;
                Self::upload_instances(
                    &self.device,
                    &self.queue,
                    &mut self.instance_buffer,
                    bytemuck::cast_slice(&instances[range]),
                    offset,
                    "Instance Buffer",
                );
            }
            uploaded
        } else {
            Self::upload_instances(
                &self.device,
                &self.queue,
                &mut self.instance_buffer,
                bytemuck::cast_slice(instances),
                clear_end,
                "Instance Buffer",
            );
            instances.len() as u64 * instance_stride
        };
        self.upload_kgp_instances(kgp_instances, "KGP Instance Buffer");
        // 有累加器时各通道写入其中（呈现的正是它的内容），否则直接写交换链。
        let view = match accumulator_view.as_ref() {
            Some(acc) => acc,
            None => &swapchain_view,
        };

        // ── 合并主通道：背景 → 单元 → KGP ──────
        // Load 规则：
        // - 部分帧：一律 Load（各脏带叠在上一帧输出之上）
        // - 纯背景：Clear(background)
        let load = if partial {
            wgpu::LoadOp::Load
        } else {
            wgpu::LoadOp::Clear(self.background)
        };
        let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Main Render Pass"),
            color_attachments: &store_attachment(view, load),
            depth_stencil_attachment: None,
            ..Default::default()
        });
        render_pass.set_viewport(
            0.0,
            0.0,
            config_width as f32,
            config_height as f32,
            0.0,
            1.0,
        );
        render_pass.set_scissor_rect(0, 0, config_width, config_height);

        // 深负层图像（z < INT32_MIN/2）：画在单元底色之下（部分帧在负层存在时已被
        // 上面的判定排除）。
        if deep_under_text > 0
            && !partial
            && let (Some(kgp_pipeline), Some(kgp_bind_group)) =
                (&self.kgp_pipeline, &self.kgp_bind_group)
        {
            draw_kgp_range(
                &mut render_pass,
                kgp_pipeline,
                kgp_bind_group,
                &self.quad_vertex_buffer,
                self.kgp_instance_buffer.as_ref(),
                0..deep_under_text,
            );
        }

        // 单元：只画脏带或全画。负层图像存在时拆层：普通底色 → 普通负层 →
        // 光标/选区/高亮底色 → 墨迹，让层序符合 Kitty z-index 与高亮可见性。
        {
            if let Some(bind_group) = &self.cell_bind_group {
                if under_text > 0 && !partial {
                    if let Some(background_pipeline) = &self.cell_background_pipeline
                        && let Some(instance_buffer) = self.instance_buffer.as_ref()
                    {
                        render_pass.set_pipeline(background_pipeline);
                        render_pass.set_bind_group(0, bind_group, &[]);
                        render_pass.set_vertex_buffer(0, self.quad_vertex_buffer.slice(..));
                        render_pass.set_vertex_buffer(1, instance_buffer.slice(..));
                        render_pass.draw(0..QUAD_VERTEX_COUNT, 0..instances.len() as u32);
                    }
                } else {
                    render_pass.set_pipeline(&pipeline);
                    render_pass.set_bind_group(0, bind_group, &[]);

                    if !instances.is_empty() || partial {
                        render_pass.set_vertex_buffer(0, self.quad_vertex_buffer.slice(..));
                        if let Some(ref instance_buffer) = self.instance_buffer {
                            render_pass.set_vertex_buffer(1, instance_buffer.slice(..));
                            if partial {
                                if clear_count > 0 {
                                    render_pass.draw(0..QUAD_VERTEX_COUNT, 0..clear_count);
                                }
                                for band in dirty_bands {
                                    let start = band.instance_start as u32 + clear_count;
                                    let count = (band.instance_end - band.instance_start) as u32;
                                    if count > 0 {
                                        render_pass
                                            .draw(0..QUAD_VERTEX_COUNT, start..start + count);
                                    }
                                }
                            } else {
                                render_pass.draw(0..QUAD_VERTEX_COUNT, 0..instances.len() as u32);
                            }
                        }
                    }
                }
            }
        }

        // 普通负层图像：夹在单元底色与文字之间。
        if under_text > deep_under_text
            && !partial
            && let (Some(kgp_pipeline), Some(kgp_bind_group)) =
                (&self.kgp_pipeline, &self.kgp_bind_group)
        {
            draw_kgp_range(
                &mut render_pass,
                kgp_pipeline,
                kgp_bind_group,
                &self.quad_vertex_buffer,
                self.kgp_instance_buffer.as_ref(),
                deep_under_text..under_text,
            );
        }

        // 光标/选区/搜索高亮底色：在普通负层图像之上、文字墨迹之下重铺，
        // 使普通负层图像不盖住这些交互高亮。
        if under_text > 0
            && !partial
            && let Some(elevated_pipeline) = &self.cell_elevated_background_pipeline
            && let Some(bind_group) = &self.cell_bind_group
            && let Some(instance_buffer) = self.instance_buffer.as_ref()
        {
            render_pass.set_pipeline(elevated_pipeline);
            render_pass.set_bind_group(0, bind_group, &[]);
            render_pass.set_vertex_buffer(0, self.quad_vertex_buffer.slice(..));
            render_pass.set_vertex_buffer(1, instance_buffer.slice(..));
            render_pass.draw(0..QUAD_VERTEX_COUNT, 0..instances.len() as u32);
        }

        // 墨迹通道：把被图像盖住的文字（含装饰线）补回图像之上。
        if under_text > 0
            && !partial
            && let Some(ink_pipeline) = &self.cell_ink_pipeline
            && let Some(bind_group) = &self.cell_bind_group
            && let Some(instance_buffer) = self.instance_buffer.as_ref()
        {
            render_pass.set_pipeline(ink_pipeline);
            render_pass.set_bind_group(0, bind_group, &[]);
            render_pass.set_vertex_buffer(0, self.quad_vertex_buffer.slice(..));
            render_pass.set_vertex_buffer(1, instance_buffer.slice(..));
            render_pass.draw(0..QUAD_VERTEX_COUNT, 0..instances.len() as u32);
        }

        // Kitty 图像：只在**它的像素被本帧擦掉**的那些行上重画。
        //
        // 叠加层是 alpha 混合：同一幅图反复混合到同一片像素上，透明度会逐帧
        // 收敛到不透明（十帧内），半透明图像于是「越用越实」。全量帧整屏重画，
        // 图像像素必被清掉，于是整层重画；部分帧只有与图像相交的脏带被重画，
        // 于是只在那几条带（按像素裁剪）上重画图像，其余像素原样留在累加器里。
        if kgp_present
            && let (Some(kgp_pipeline), Some(kgp_bind_group)) =
                (&self.kgp_pipeline, &self.kgp_bind_group)
        {
            // 负层已先于文字画过，这里只剩文字之上（或层 0）的实例。
            let over_text = under_text..kgp_instances.len() as u32;
            if partial {
                for band in dirty_bands {
                    if !Self::kgp_touched_by_band(kgp_instances, band, plan.cell_height_px) {
                        continue;
                    }
                    let (top, bottom) = Self::band_clear_pixel_range(
                        band.start_row,
                        band.end_row_exclusive,
                        plan.cell_height_px,
                        config_height,
                    );
                    // 投影把几何按 viewport_scroll_px 平移（正值下移），scissor 是
                    // 屏幕空间，必须同量平移，否则稳定非零偏移时裁剪框错位：
                    // 图像一截被擦不重画、另一截重复 alpha 混合。
                    let shift = self.viewport_scroll_px.round() as i64;
                    let top = (i64::from(top) + shift).clamp(0, i64::from(config_height)) as u32;
                    let bottom =
                        (i64::from(bottom) + shift).clamp(0, i64::from(config_height)) as u32;
                    if bottom <= top {
                        continue;
                    }
                    render_pass.set_scissor_rect(0, top, config_width, bottom - top);
                    draw_kgp_range(
                        &mut render_pass,
                        kgp_pipeline,
                        kgp_bind_group,
                        &self.quad_vertex_buffer,
                        self.kgp_instance_buffer.as_ref(),
                        over_text.clone(),
                    );
                }
                render_pass.set_scissor_rect(0, 0, config_width, config_height);
            } else {
                draw_kgp_range(
                    &mut render_pass,
                    kgp_pipeline,
                    kgp_bind_group,
                    &self.quad_vertex_buffer,
                    self.kgp_instance_buffer.as_ref(),
                    over_text,
                );
            }
        }

        drop(render_pass);

        // ── 呈现：拷贝累加器 → 交换链 ─────────────
        // 只在**本帧确实写入了累加器**时拷贝：`swapchain_copy_supported` 为假时
        // 渲染直接写交换链，而 `resume_last_frame` 可能保留了旧 surface 的累加器
        // （格式/尺寸未必与新交换链一致），照拷会触发 wgpu 的 copy 校验失败。
        // 部分帧只拷损伤行区间（本帧脏带 ∪ 历史损伤，见
        // `presented_copy_ranges`），不再整幅拷贝；全量帧整幅。
        let copy_width = config_width.min(frame_ctx.texture.texture.width());
        let copy_height = config_height.min(frame_ctx.texture.texture.height());
        let current_damage = if partial {
            let ranges = band_copy_ranges(
                dirty_bands,
                plan.cell_height_px,
                self.viewport_scroll_px,
                copy_height,
            );
            // 几何未就绪算不出脏带行区间：本帧按整幅损伤记账，
            // 拷贝与历史都不得漏掉这一帧的变化。
            if ranges.is_empty() {
                vec![(0, copy_height)]
            } else {
                ranges
            }
        } else {
            vec![(0, copy_height)]
        };
        if accumulator_view.is_some()
            && let Some(acc_texture) = self.frame_texture.as_ref()
        {
            let copy_ranges = if partial {
                presented_copy_ranges(
                    &current_damage,
                    &self.presented_damage_history,
                    copy_height,
                    self.assumed_swapchain_age(),
                )
            } else {
                vec![(0, copy_height)]
            };
            for (top, bottom) in copy_ranges {
                if bottom <= top || copy_width == 0 {
                    continue;
                }
                let origin = wgpu::Origin3d { x: 0, y: top, z: 0 };
                encoder.copy_texture_to_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: acc_texture,
                        mip_level: 0,
                        origin,
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyTextureInfo {
                        texture: &frame_ctx.texture.texture,
                        mip_level: 0,
                        origin,
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::Extent3d {
                        width: copy_width,
                        height: bottom - top,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
        // 提交 + 呈现
        let encode_done = std::time::Instant::now();
        let encoder = frame_ctx.encoder;
        let texture = frame_ctx.texture;
        crate::render::context::note_gpu_op(crate::render::context::GpuOp::Submit);
        let submitted = self
            .queue
            .submit(std::iter::once(encoder.finish()))
            .is_some();
        if !submitted {
            log::warn!("render_frame: queue submission failed; this frame was not drawn");
        }
        // 帧已完成，累加器内容保持自洽。
        if submitted && accumulator_view.is_some() {
            self.frame_invalidated = false;
            // 累加器里现在有一帧已渲染的内容：它可以被当作「保留帧」呈现。
            self.frame_content_valid = true;
        }
        if submitted {
            // 本帧已按当前偏移呈现：作为下一帧滚动变化判定基准。
            self.last_drawn_viewport_scroll_px = self.viewport_scroll_px;
            // 损伤入历史：部分帧拷贝靠它覆盖交换链图像的年龄。
            self.record_presented_damage(current_damage);
        } else {
            // 未提交却仍须 present 归还图像（见下）：上屏的可能是未定义
            // 内容，累加器也未更新。年龄假设作废且下一帧全量重绘——
            // 部分帧时 `frame_invalidated` 本为假，不显式置位就会让
            // 下一帧在陈旧累加器上继续部分绘制、部分拷贝。
            self.invalidate_swapchain_age();
            self.frame_invalidated = true;
        }
        let submit_done = std::time::Instant::now();
        crate::render::context::note_gpu_op(crate::render::context::GpuOp::Present);
        self.queue.present(texture);
        // 未提交的纹理仍须 present（否则 wgpu-hal 无法归还交换链图像），但错误必须
        // 交还调用方：否则上层会记「已呈现」并把帧缓存当作已上屏的旧帧停住。
        if !submitted {
            return Err(GpuError::SurfaceUnavailable(
                "queue submission failed".to_string(),
            ));
        }
        // 本设备世代真正出过一帧：遮罩回读据此放行（见 `has_presented_frame`）。
        self.has_presented_frame |= submitted;
        let present_done = std::time::Instant::now();

        // 慢帧只记一条，区分 acquire/编码/提交/呈现哪段阻塞；30ms 与 Kotlin 侧
        // SLOW_FRAME 阈值一致，正常帧不产生日志。
        //
        // 限频：持续慢时每帧都超阈值，逐帧记会把 logcat 刷成慢帧洪水
        // （实测软件 Vulkan 上 500ms 窗口内可出数百条），规范要求两次输出间隔
        // 不小于 500ms。本类诊断独占一个闸门，不与单元构建诊断共用计数器。
        let total = present_done.duration_since(frame_start);
        if total
            >= std::time::Duration::from_millis(crate::slow_log::SLOW_FRAME_SAMPLE_THRESHOLD_MS)
            && let Some(slow_frames) = SLOW_RENDER_PHASE_THROTTLE.record()
        {
            let ms = |duration: std::time::Duration| duration.as_secs_f64() * 1000.0;
            let message = format!(
                "SLOW_RENDER_PHASE acquire={:.3}ms encode={:.3}ms submit={:.3}ms present={:.3}ms total={:.3}ms partial={partial} instances={} upload_bytes={uploaded_bytes} slow_frames={slow_frames}",
                ms(begin_done.duration_since(frame_start)),
                ms(encode_done.duration_since(begin_done)),
                ms(submit_done.duration_since(encode_done)),
                ms(present_done.duration_since(submit_done)),
                ms(total),
                instances.len(),
            );
            log::log!(crate::slow_log::slow_frame_log_level(total), "{message}");
        }

        // 呈现诊断按 500ms 窗口汇总：逐帧输出会把 logcat 刷成帧洪水（实测 84s 内
        // 691 行、间隔中位 15ms），规范要求两次输出间隔不小于 500ms。窗口内的
        // 呈现帧数随该行一起交出——限频吞掉的是条数，不是次数。
        if let Some(presented_frames) = self.present_log.record() {
            log::debug!(
                "render_frame: presented {presented_frames} frames (last: {} instances, upload_bytes={uploaded_bytes}, partial={partial}, dirty_bands={})",
                instances.len(),
                dirty_bands.len(),
            );
        }

        Ok(())
    }

    /// 由 `CellData` 渲染一帧：先查图集并定位转成 CellInstance，再提交 GPU。
    ///
    /// `dirty_rows` 为 `Some` 时只重建被标记的行，干净行保留在 `self.cell_cache`；
    /// `None` 强制全量重建。
    // 渲染线程入口：参数由调用帧装配固定，成组改结构体只增间接无收益。
    pub fn render_cell_data(
        &mut self,
        cell_data: &[crate::terminal::ghostty_terminal::CellData],
        rows: u32,
        cols: u32,
        cursor: crate::render::CellCursor,
        font_pipeline: &mut crate::render::font::FontPipeline,
        search_highlights: &[crate::render::cell_builder::SearchHighlight],
        dirty_rows: Option<&[bool]>,
        kgp_instances: &[crate::render::KittyGraphicsInstance],
        kgp_overlay_dirty: bool,
    ) -> Result<(), GpuError> {
        // 四边形几何必须用字体单元格尺寸（逻辑单元格度量 × raster_scale，即 Kotlin
        // 侧算出的 cellWidth/cellHeight），不能用 surface/rows：Kotlin 的网格行数来自
        // 内容区（surface 减去输入法与修饰键栏），故 IME 打开时 surface/rows 会把每个
        // 四边形拉高到整个 surface（2209/14 = 157.8px/字形，实测表现为“行距过大”与
        // “内容溢出且无法滚动”）。用字体单元格时无论屏幕能放下多少行，字形都填满四边形。
        let (font_w, font_h) = font_pipeline.cell_metrics();
        let scale = font_pipeline.get_raster_scale();
        let grid_cell_width = if font_w > 0.0 { font_w * scale } else { 0.0 };
        let grid_cell_height = if font_h > 0.0 { font_h * scale } else { 0.0 };
        // 两条分支的配置完全相同且 `CellInstanceConfig` 是 Copy，构造一次即可，
        // 避免全量/增量两条路径的参数各自演化。
        let config = crate::render::cell_builder::CellInstanceConfig {
            rows,
            cols,
            grid_cell_width,
            grid_cell_height,
            cursor,
            search_highlights,
            default_background: [
                self.background.r as f32,
                self.background.g as f32,
                self.background.b as f32,
                self.background.a as f32,
            ],
        };
        // 行级脏缓存即实例的唯一副本：脏行就地重建、干净行原地保留，
        // 不再每帧把整屏实例复制进缓存、下一帧又复制出来。
        let build_start = std::time::Instant::now();
        let atlas_generation_before_build = font_pipeline.atlas_generation();
        let mut cache = self
            .cell_cache
            .take()
            .unwrap_or_else(|| crate::render::cell_builder::CachedInstances::new(rows, cols));
        // 走哪条路径由构建过程判定并回报（增量 / 全量 / 失败）：
        // 调用方另行推断会在「构建内部降级为全量」时分歧——缓存里已是全量
        // 重建的实例，而推断仍说「增量」，于是拿全量实例去做稀疏上传。
        let built = cache.rebuild(cell_data, config, font_pipeline, dirty_rows);
        let build_done = std::time::Instant::now();

        // 字形首帧完整性：实例构建（`CachedInstances::rebuild_*`）期间新光栅化
        // 的字形只写入了 CPU 侧 atlas_bitmap 并登记脏矩形，尚未到达
        // GPU 纹理。render_inner 的上传发生在实例构建之前（下一帧才轮到
        // 本帧的脏区），若此处不补传，本帧绘制将按空纹理采样，而 Idle
        // 门控又不会为重绘触发额外帧——斜体/新字形首帧缺失直到下次输出。
        // 必须在 encoder submit 之前调用：write_texture 以调用顺序入队，
        // 先于本帧绘制命令执行。
        let dirty_rects = font_pipeline.take_dirty_rects();
        if !dirty_rects.is_empty() {
            let (atlas_w, atlas_h) = font_pipeline.atlas_dimensions();
            self.upload_atlas_rects(font_pipeline.atlas_bitmap(), atlas_w, atlas_h, &dirty_rects);
        }
        let upload_done = std::time::Instant::now();
        let Some(incremental) = built else {
            self.cell_cache = Some(cache);
            return Err(GpuError::Surface("CellData conversion failed".into()));
        };
        // 把行级脏掩码解析成连续的实例切片脏带，供 GPU 脏带路径使用。
        // 仅在确实发生了增量构建时有效：全量重建（首帧、resize、换字体、
        // 掩码过短、整屏全脏、构建中图集搬迁）必须整屏重绘。
        // 代际必须一致：atlas 重建/驱逐搬迁 UV 后实例已全量重建（新 UV），
        // 若 bands 仍稀疏，partial 路径只画 bands，干净行残留 stale UV
        //（`nix --help` 斜体/新字形部分不可见、滑动后部分出现）。
        // 比较构建**前**的代际：构建中发生搬迁时，缓存虽已按新代际全量重建，
        // 累加器里干净行的旧像素仍属于搬迁前的 UV，必须整屏重绘。
        let bands = partial_frame_bands(
            incremental,
            Some(&cache),
            rows,
            cols,
            atlas_generation_before_build,
            dirty_rows,
        );
        let partial = bands.is_some();
        let plan = crate::render::cell_builder::FramePatch {
            bands: bands.unwrap_or_default(),
            cell_height_px: grid_cell_height,
        };
        let instance_count = cache.instances().len();
        let gpu_start = std::time::Instant::now();
        let result =
            self.render_frame_with_plan(cache.instances(), kgp_instances, kgp_overlay_dirty, &plan);
        let gpu_done = std::time::Instant::now();
        self.cell_cache = Some(cache);
        let total = gpu_done.duration_since(build_start);
        if total
            >= std::time::Duration::from_millis(crate::slow_log::SLOW_FRAME_SAMPLE_THRESHOLD_MS)
            && let Some(slow_frames) = SLOW_CELL_BUILD_THROTTLE.record()
        {
            let ms = |duration: std::time::Duration| duration.as_secs_f64() * 1000.0;
            // `cells` 是网格里的单元记录数，`instances` 是真正发射的四边形数：
            // 与清除色同色的空白格不发射，两者差得远。混用会把「空白格被跳过」
            // 误读成「网格全被绘制」。
            //
            // 四段（构建 / 图集上传 / 脏带编排 / GPU）之和恰等于整帧时长：
            // 图集上传夹在构建与脏带编排之间，不单列就会凭空消失——真机上一次新
            // 字形的上传可达数十毫秒，那段时间既不在「构建」里也不在「GPU」里，
            // 定位时只剩两个对不上的数字。
            log::warn!(
                "SLOW_CELL_BUILD build={:.3}ms upload={:.3}ms plan={:.3}ms gpu={:.3}ms total={:.3}ms cells={} instances={} partial={partial} rows={rows} slow_frames={slow_frames}",
                ms(build_done.duration_since(build_start)),
                ms(upload_done.duration_since(build_done)),
                ms(gpu_start.duration_since(upload_done)),
                ms(gpu_done.duration_since(gpu_start)),
                ms(total),
                cell_data.len(),
                instance_count,
            );
        }
        result
    }
}
