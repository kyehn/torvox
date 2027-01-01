//! 脏带：部分渲染的判定、清除实例与上传布局。
use crate::render::Renderer;
use crate::render::context::MIN_VERTEX_BUFFER_SIZE;

/// 本帧可用的部分渲染脏带；`None` 即强制全量重绘（判定表见 `pass::tests`）。
///
/// `incremental` 为真表示本帧确实走了增量构建（只重建了脏行）：此时稀疏带才
/// 与本帧的实例同源。若本帧走了全量重建（换字体、缩放、缓存失效、图集搬迁），
/// 每个单元的图集 UV 与几何都换了，而 `should_render_partial` 只看脏带数量，
/// 于是 partial 路径只重绘脏带、其余行沿用累加器里的旧像素——换字体后整屏仍是
/// 旧字，直到下一次输出把各行碰巧重新变脏。
///
/// 另两项同前：缓存尺寸不符（缩放）或图集代际变化（UV 已搬迁）时稀疏带会让
/// 干净行残留陈旧 UV，同样强制全量。
pub(super) fn partial_frame_bands(
    incremental: bool,
    cache: Option<&crate::render::cell_builder::CachedInstances>,
    rows: u32,
    cols: u32,
    atlas_generation: u64,
    dirty_rows: Option<&[bool]>,
) -> Option<Vec<crate::render::cell_builder::DirtyBand>> {
    if !incremental {
        return None;
    }
    let cache = cache?;
    // 掩码必须与行数对齐：`compute_dirty_bands` 产出的行号会直达
    // `cache.band_slice` → `row_ends[row]`，而 `row_ends` 的长度只由
    // `is_compatible(rows, cols)` 保证与 `rows` 相等，**不**由掩码长度保证。
    // 与 `append_row_instances` 的判定同口径（cell_builder 里那处
    // `dirty_rows.is_some_and(|dirty_flags| dirty_flags.len() >= rows as usize)`）：超长只取前
    // `rows` 项（越界的位本就无所谓），过短则放弃分帧、整屏重画。
    // 少了这一步，一旦有调用方传入更长的掩码，release 构建就会在
    // `row_ends[row]` 上越界 panic，把渲染线程整个带走。
    let mask = dirty_rows?.get(..rows as usize)?;
    if !cache.is_compatible(rows, cols) {
        return None;
    }
    // `atlas_generation` 是构建**前**的代际：构建中发生搬迁时，缓存已按新代际
    // 全量重建（此时 `incremental` 为假，本就不会走到这里）；两者不等即意味着
    // 本帧的干净行实例已不对应当前图集，稀疏带不得使用。
    if cache.built_atlas_generation() != atlas_generation {
        return None;
    }
    Some(
        crate::render::cell_builder::compute_dirty_bands(mask)
            .into_iter()
            .map(|(start_row, end_row_exclusive)| {
                let (instance_start, instance_end) = cache.band_slice(start_row, end_row_exclusive);
                crate::render::cell_builder::DirtyBand {
                    start_row,
                    end_row_exclusive,
                    instance_start,
                    instance_end,
                }
            })
            .collect::<Vec<_>>(),
    )
}

/// 清除实例与真实单元实例在同一顶点缓冲中的字节边界 `(clear_end, draw_end)`：
/// 清除段占 `[0, clear_end)`，真实例占 `[clear_end, draw_end)`。
///
/// 纯函数，判定表见 `pass::tests`。容量必须按 `draw_end` 一次算足：先写清除段、
/// 再为真实例扩容重建缓冲，会把刚落盘的清除段丢掉。
pub(super) fn instance_upload_layout(clear_count: usize, draw_count: usize) -> (u64, u64) {
    let stride = std::mem::size_of::<crate::render::CellInstance>() as u64;
    let clear_end = clear_count as u64 * stride;
    (clear_end, clear_end + draw_count as u64 * stride)
}

/// 部分帧的实例上传计划：每个脏带一段 `(字节偏移, 实例区间)`。
///
/// 部分帧只上传脏带覆盖的实例：干净行的槽位本帧不被绘制（绘制只覆盖脏带切片），
/// 槽位里留着上一帧的内容即可。字节偏移 = 清除段末尾 + 实例序号 × 步长，与绘制
/// 时用的槽位序号同一坐标系。全量帧不走本函数（整份上传）。
pub(super) fn partial_instance_uploads(
    bands: &[crate::render::cell_builder::DirtyBand],
    instance_count: usize,
    clear_end: u64,
) -> Vec<(u64, std::ops::Range<usize>)> {
    let stride = std::mem::size_of::<crate::render::CellInstance>() as u64;
    bands
        .iter()
        .filter_map(|band| {
            let start = band.instance_start.min(instance_count);
            let end = band.instance_end.min(instance_count);
            if end <= start {
                return None;
            }
            Some((clear_end + start as u64 * stride, start..end))
        })
        .collect()
}

/// 部分帧脏带拷贝对交换链图像年龄的**假设上限**（帧）。
///
/// wgpu 不暴露图像年龄（无 EGL `buffer age` / Vulkan 等价物），故部分拷贝
/// 只能建立在假设上：本帧取到的图像至多是 4 帧前呈现的那张
/// （`desired_maximum_frame_latency = 2`、Android BufferQueue 常规 3–4 张
/// 缓冲）。年龄为 `a` 时，图像内容与累加器之差恰是最近 `a` 帧损伤的并集
/// （本帧 + 前 `a - 1` 帧），拷该并集即可补齐；只拷本帧脏带会让其余区域
/// 停留在那张图像的旧内容。
///
/// 假设不成立或无从建立时一律整幅拷贝（保守回退，见
/// [`presented_copy_ranges`] 与 `Renderer::invalidate_swapchain_age`）：
/// 年龄未知（首帧、切后台、surface 重挂/重配、取纹理失败、额外呈现、
/// 提交失败、滚动大跳变后）、年龄超限（> 4）、或已呈现历史不足以证明
/// 取到的图像已被写过。最后一项是差一陷阱：历史只有 3 帧时，年龄 4 的
/// 图像可能是从未写过的未定义图像（或失效前的旧图像），并集补不齐——
/// 必须先有 4 次已呈现帧把轮换中的每张图像都整幅写过一次，才允许
/// 部分拷贝。故历史保留 4 帧，其中最旧一帧只作「已写过」的证明，
/// 并集实际取最近 3 帧 + 本帧。
pub(super) const MAX_ASSUMED_SWAPCHAIN_AGE_FRAMES: usize = 4;

/// 脏带对应的整宽拷贝行区间 `(top, bottom)`：与清除实例同一像素规则，
/// 并按视口滚动偏移平移到屏幕空间（累加器像素即屏幕空间）。
pub(super) fn band_copy_ranges(
    bands: &[crate::render::cell_builder::DirtyBand],
    cell_height_px: f32,
    viewport_scroll_px: f32,
    config_height: u32,
) -> Vec<(u32, u32)> {
    if cell_height_px <= 0.0 || config_height == 0 {
        return Vec::new();
    }
    let shift = viewport_scroll_px.round() as i64;
    let ranges: Vec<(u32, u32)> = bands
        .iter()
        .map(|band| {
            let (top, bottom) = Renderer::band_clear_pixel_range(
                band.start_row,
                band.end_row_exclusive,
                cell_height_px,
                config_height,
            );
            // 上下各扩一像素：滚动偏移是亚像素值，投影平移后的光栅行可比
            // 取整平移多出一行，漏拷即在带边留一线旧像素。
            (
                (i64::from(top) + shift - 1).clamp(0, i64::from(config_height)) as u32,
                (i64::from(bottom) + shift + 1).clamp(0, i64::from(config_height)) as u32,
            )
        })
        .collect();
    merge_copy_ranges(&ranges)
}

/// 合并重叠或相接的拷贝行区间，丢弃空区间。
pub(super) fn merge_copy_ranges(ranges: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let mut sorted: Vec<(u32, u32)> = ranges
        .iter()
        .copied()
        .filter(|(top, bottom)| bottom > top)
        .collect();
    sorted.sort_unstable();
    let mut merged: Vec<(u32, u32)> = Vec::with_capacity(sorted.len());
    for (top, bottom) in sorted {
        match merged.last_mut() {
            Some((_, last_bottom)) if top <= *last_bottom => {
                *last_bottom = (*last_bottom).max(bottom);
            }
            _ => merged.push((top, bottom)),
        }
    }
    merged
}

/// 部分帧实际拷贝的行区间：本帧损伤与历史损伤的并集（见
/// [`MAX_ASSUMED_SWAPCHAIN_AGE_FRAMES`]）。
///
/// `assumed_age` 是调用方对本帧图像年龄的断言：`None` = 未知（失效事件
/// 后尚未重新攒满历史），`Some(a)` = 年龄至多 `a` 帧。以下任一成立即
/// 整幅拷贝——宁可多拷，不得把未定义或陈旧像素呈现上屏：
/// - 年龄未知、为 0（平台报 0 即未知）或超过假设上限 4；
/// - 本帧损伤为空（几何未就绪，算不出脏带）；
/// - 历史帧数少于年龄：取到的图像可能从未被写过（未定义），或其内容
///   早于历史窗口，并集补不齐（差一陷阱见常量注释）。
///
/// 历史按旧→新排列，只取最近 `age - 1` 帧与本帧求并集；更旧的条目
/// 仅作已呈现证明，不进并集。
pub(super) fn presented_copy_ranges(
    current_damage: &[(u32, u32)],
    damage_history: &[Vec<(u32, u32)>],
    config_height: u32,
    assumed_age: Option<usize>,
) -> Vec<(u32, u32)> {
    if config_height == 0 {
        return Vec::new();
    }
    let Some(age) = assumed_age.filter(|age| (1..=MAX_ASSUMED_SWAPCHAIN_AGE_FRAMES).contains(age))
    else {
        return vec![(0, config_height)];
    };
    if current_damage.is_empty() || damage_history.len() < age {
        return vec![(0, config_height)];
    }
    let mut ranges: Vec<(u32, u32)> = current_damage.to_vec();
    for frame_damage in &damage_history[damage_history.len() - (age - 1)..] {
        ranges.extend_from_slice(frame_damage);
    }
    merge_copy_ranges(
        &ranges
            .into_iter()
            .map(|(top, bottom)| (top.min(config_height), bottom.min(config_height)))
            .collect::<Vec<_>>(),
    )
}

/// 顶点缓冲容量不足 `required_size` 时按需重建，否则原样保留。
pub(super) fn ensure_instance_capacity(
    device: &wgpu::Device,
    instance_buffer: &mut Option<wgpu::Buffer>,
    required_size: u64,
    label: &str,
) {
    if required_size == 0 {
        return;
    }
    if instance_buffer
        .as_ref()
        .is_some_and(|buffer| buffer.size() >= required_size)
    {
        return;
    }
    *instance_buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: required_size.max(MIN_VERTEX_BUFFER_SIZE),
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    }));
}

impl Renderer {
    /// 脏带部分渲染的判定（纯函数，表驱动单测）。仅当本帧唯一变化是被标记
    /// 脏带的单元实例时成立；累加器失效、或 kitty 叠加层本帧发生变化
    /// （新增/替换/删除图像）都强制全量重绘。
    ///
    /// kitty 图像**存在**本身不再强制全量：图像层是独立的图集，每帧整层重画在
    /// 累加器之上，文本层的脏带互不影响。此前把「有图像」当作必须全量的条件，
    /// 等于让一张静止的图片把整个终端钉在全量帧的代价上（SwiftShader 实测
    /// 全量帧 ~500ms，终端直接掉到 1-2fps，yazi 这类全屏 TUI 更是几乎不可用）。
    pub(super) fn should_render_partial(
        accumulator_ready: bool,
        frame_invalidated: bool,
        band_count: usize,
        kgp_overlay_dirty: bool,
    ) -> bool {
        accumulator_ready && !frame_invalidated && band_count > 0 && !kgp_overlay_dirty
    }

    /// 滚动一致性门控：视口像素偏移自上一呈现帧发生变化时为 true。
    /// 纹理拷贝无法亚像素平移累加器，偏移一变，脏带部分路径就会把旧像素
    /// 与平移后的新几何混叠（滚动残留/撕裂），必须强制全量重绘。
    pub(super) fn is_scroll_offset_active(
        viewport_scroll_px: f32,
        last_drawn_viewport_scroll_px: f32,
    ) -> bool {
        // 仅当本帧亚行余量**发生变化**时才强制全量：滚动进行中余量每帧都在变，
        // 必须全量避免累加器旧像素与新几何混叠；余量稳定（含手指停住、空闲重绘）
        // 时部分渲染是安全的——内容未动，脏带为空，累加器保持自洽。
        (viewport_scroll_px - last_drawn_viewport_scroll_px).abs() > f32::EPSILON
    }
    /// 部分/全量合成门控：纯函数——脏带部分路径候选与滚动一致性门控的合成。
    /// 滚动激活时一律全量（判定见 `is_scroll_offset_active`），偏移归零且稳定后恢复部分渲染。
    pub(super) fn should_render_partial_frame(
        accumulator_ready: bool,
        frame_invalidated: bool,
        band_count: usize,
        kgp_overlay_dirty: bool,
        scroll_active: bool,
    ) -> bool {
        Self::should_render_partial(
            accumulator_ready,
            frame_invalidated,
            band_count,
            kgp_overlay_dirty,
        ) && !scroll_active
    }

    /// 滚动大跳变判定：视口像素偏移自上一呈现帧跳了至少一整行。
    ///
    /// 亚行余量本应在一行高度内连续变化；跳满一行意味着历史损伤的
    /// 屏幕坐标与当前内容错位整行（或宿主直接重置了偏移），按旧坐标
    /// 求并集会漏拷。单元格高度未知时任何非零变化都按大跳变处理；
    /// 非有限值同理（`set_viewport_scroll_px` 已拒绝非有限输入，
    /// 此处仍保守兜底）。大跳变帧本身已由滚动门控强制全量重绘，
    /// 调用方另须 `invalidate_swapchain_age`，使后续部分帧整幅拷贝
    /// 直到历史重新攒满。
    pub(super) fn is_large_scroll_jump(
        viewport_scroll_px: f32,
        last_drawn_viewport_scroll_px: f32,
        cell_height_px: f32,
    ) -> bool {
        let delta = (viewport_scroll_px - last_drawn_viewport_scroll_px).abs();
        if !delta.is_finite() {
            return true;
        }
        if cell_height_px <= 0.0 || !cell_height_px.is_finite() {
            return delta > f32::EPSILON;
        }
        delta >= cell_height_px
    }

    /// 作废交换链年龄假设：清空损伤历史并标记年龄未知，后续部分帧
    /// 整幅拷贝，直到重新攒满 [`MAX_ASSUMED_SWAPCHAIN_AGE_FRAMES`]
    /// 次已呈现帧（见 [`Self::record_presented_damage`]）。
    ///
    /// 凡是可能让「取到的图像至多 4 帧前呈现且内容已定义」不成立的
    /// 事件都必须走这里：切后台（暂停/恢复、surface 释放/重挂/重配，
    /// 含同尺寸快速重挂——BufferQueue 可能已回收缓冲）、取纹理失败或
    /// 跳过（可能已在工作线程里额外呈现/重配）、提交失败、滚动大跳变、
    /// 累加器重建。漏掉任一处，部分拷贝就可能把未定义或失效前的旧
    /// 像素留在屏幕上。
    pub(crate) fn invalidate_swapchain_age(&mut self) {
        self.presented_damage_history.clear();
        self.swapchain_age_unknown = true;
    }

    /// 记一次已呈现帧的损伤（旧→新，保留最近
    /// [`MAX_ASSUMED_SWAPCHAIN_AGE_FRAMES`] 帧）。
    ///
    /// 只有真正提交并呈现的帧才能记：未提交、被跳过或额外呈现的帧
    /// 不进历史，其出现本身须先 `invalidate_swapchain_age`。历史攒满
    /// 上限帧数即证明轮换中的每张图像都已被写过（失效后的前几帧
    /// 都是整幅拷贝/全量帧），年龄假设重新成立。
    pub(crate) fn record_presented_damage(&mut self, damage: Vec<(u32, u32)>) {
        self.presented_damage_history.push(damage);
        let excess = self
            .presented_damage_history
            .len()
            .saturating_sub(MAX_ASSUMED_SWAPCHAIN_AGE_FRAMES);
        self.presented_damage_history.drain(..excess);
        if self.presented_damage_history.len() >= MAX_ASSUMED_SWAPCHAIN_AGE_FRAMES {
            self.swapchain_age_unknown = false;
        }
    }

    /// 本帧可断言的交换链年龄上限：假设成立时为
    /// [`MAX_ASSUMED_SWAPCHAIN_AGE_FRAMES`]，未知时为 `None`
    /// （`presented_copy_ranges` 据此整幅拷贝）。
    pub(crate) fn assumed_swapchain_age(&self) -> Option<usize> {
        if self.swapchain_age_unknown {
            None
        } else {
            Some(MAX_ASSUMED_SWAPCHAIN_AGE_FRAMES)
        }
    }

    /// 脏带是否触及 kitty 图像所在的行。
    ///
    /// 图像四边形按像素定位，脏带按整行重画：只要两者在行上相交，该处的
    /// 图像像素就被清掉（脏带先以背景色清除，再画单元），必须重画图像。
    /// 单元格高度未知（几何尚未就绪）时保守返回 true——宁可多画一次，
    /// 也不留下被擦掉一半的图像。
    pub(super) fn kgp_touched_by_band(
        kgp_instances: &[crate::render::KittyGraphicsInstance],
        band: &crate::render::cell_builder::DirtyBand,
        cell_height_px: f32,
    ) -> bool {
        if cell_height_px <= 0.0 {
            return true;
        }
        kgp_instances.iter().any(|instance| {
            let first_row = (instance.quad_origin[1] / cell_height_px).floor();
            let last_row =
                ((instance.quad_origin[1] + instance.quad_size[1]) / cell_height_px).ceil();
            (band.start_row as f32) < last_row && (band.end_row_exclusive as f32) > first_row
        })
    }

    /// 脏带对应的像素行范围：与单元四边形完全相同的光栅化规则——只覆盖
    /// **像素中心**落在 `[start_row, end_row_exclusive) * cell_height_px` 内的行。
    ///
    /// 向外取整（`floor(start)` / `ceil(end)`）会多覆盖相邻行的边界像素，
    /// 而相邻行在部分帧里通常不在脏带内、本帧不重绘，于是那一像素保留清除色
    /// （主题背景），在选区/搜索高亮这类连续整行着色里表现为行与行之间的
    /// 1px 缝隙（用户报告的「文本选择 不同行间存在空隙」，模拟器实测：
    /// `cell_height=44.625` 时缝隙出现在 44.625 的分数部分 > 0.5 的行边界）。
    pub(super) fn band_clear_pixel_range(
        start_row: usize,
        end_row_exclusive: usize,
        cell_height_px: f32,
        config_height: u32,
    ) -> (u32, u32) {
        let y0 = (start_row as f32 * cell_height_px - 0.5).ceil().max(0.0) as u32;
        let y1 = ((end_row_exclusive as f32 * cell_height_px - 0.5)
            .ceil()
            .max(0.0) as u32)
            .min(config_height);
        (y0, y1)
    }

    /// 每个脏带构造一个纯色实例：`has_glyph=0` 的四边形，单元着色器直接以
    /// `background` 原样填充，覆盖该带的像素矩形（全部列 × 该带的行跨度，
    /// 边界见 [`Self::band_clear_pixel_range`]）。
    pub(super) fn band_clear_instances(
        &self,
        dirty_bands: &[crate::render::cell_builder::DirtyBand],
        cell_height_px: f32,
        config_width: u32,
        config_height: u32,
    ) -> Vec<crate::render::CellInstance> {
        if cell_height_px <= 0.0 || config_width == 0 || config_height == 0 {
            return Vec::new();
        }
        let background = crate::render::pack_color([
            self.background.r as f32,
            self.background.g as f32,
            self.background.b as f32,
            self.background.a as f32,
        ]);
        let mut instances = Vec::with_capacity(dirty_bands.len());
        for band in dirty_bands {
            let (y0, y1) = Self::band_clear_pixel_range(
                band.start_row,
                band.end_row_exclusive,
                cell_height_px,
                config_height,
            );
            if y1 > y0 {
                instances.push(crate::render::CellInstance {
                    quad_origin: [0.0, y0 as f32],
                    atlas_offset: [0.0; 2],
                    atlas_size: [0.0; 2],
                    foreground: background,
                    background,
                    underline_color: background,
                    quad_size: [config_width as f32, (y1 - y0) as f32],
                    flags: 0,
                    bearing: [0.0; 2],
                });
            }
        }
        instances
    }
}
