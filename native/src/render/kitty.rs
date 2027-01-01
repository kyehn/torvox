//! Kitty 图像放置的图集组装与 GPU 实例构建。
//!
//! VT 线程采集[`KittyPlacementFrame`]（含 RGBA8 像素与视口几何），本模块在渲染线程完成两步：
//! 1. 横条带图集打包：各源子矩形并排写入单张 RGBA 图集（单图全图常见情形零拷贝借用）。
//! 2. 实例构建：视口网格坐标映射为像素 quad（与单元格 quad 同约定：左上原点，Y 向下），
//!    UV 归一化到图集尺寸（KGP 着色器直接采样 UV，不做像素换算）。

use std::borrow::Cow;

use crate::render::KittyGraphicsInstance;
use crate::terminal::ghostty_terminal::KittyPlacementFrame;

/// 图集条目：像素来源及其在图集中的矩形（实例 UV 归一化用）。
///
/// 派生比较供复用路径逐条目比对：图像 id、源子矩形、图集落点与尺寸全部一致，
/// 才说明已上传像素仍与新 UV 一一对应。
#[derive(PartialEq, Eq)]
pub(crate) struct AtlasEntry {
    image_id: u32,
    source_x: u32,
    source_y: u32,
    atlas_x: u32,
    atlas_y: u32,
    /// 条目在图集内的像素宽高（源子矩形钳制后的尺寸）。
    width: u32,
    height: u32,
}

/// 图集字节预算：取图像存储上限（`KGP_STORAGE_LIMIT`）。
///
/// 图集是图像像素的**重排副本**：条带布局把每个放置的源矩形并排铺开，同一幅图像
/// 被放置 N 次就在图集里铺 N 份，故图集可以远大于图像存储。PTY 同时控制图像尺寸
/// 与放置数量，两者相乘即可把图集撑到数十 GB——先分配、再由 GPU 侧尺寸检查拒绝
/// 为时已晚：分配失败会让进程 abort，且没有任何日志。故预算必须在分配**之前**。
///
/// 预算约束的是**新分配**：单图整幅走零拷贝借用（不分配新缓冲），故不受此预算
/// 约束（见 [`AtlasPlan::Borrowed`]）。
const MAX_ATLAS_BYTES: usize = crate::terminal::ghostty_terminal::KGP_STORAGE_LIMIT as usize;

/// 图集布局：图集尺寸与条目表。
///
/// 条目表与 frames 等长：有效放置为图集内偏移，无效放置为 None。
struct AtlasLayout {
    width: u32,
    height: u32,
    entries: Vec<Option<AtlasEntry>>,
}

/// Shelf 布局：各有效放置的钳制源矩形与图集偏移（行宽将越限时换行，详见
/// [`layout_strip`]）。
/// 单个无效帧被跳过而非拖垮整张图集；无有效帧时返回 None。
struct StripLayout {
    layout: AtlasLayout,
    /// 与 frames 等长：有效帧为钳制源矩形，无效帧为零矩形。
    clamped: Vec<(u32, u32, u32, u32)>,
}

/// 图集方案：像素来源 + 布局。
///
/// 打包路径与复用路径共用同一份方案，故二者的判据永不分叉。
enum AtlasPlan<'a> {
    /// 单图整幅：图集即该帧的像素本身，借用即可（零分配）。
    Borrowed {
        pixels: &'a [u8],
        layout: AtlasLayout,
    },
    /// Shelf 布局：各源矩形按行排布（行宽将越限时换行），需新分配图集缓冲。
    Strip(StripLayout),
}

impl AtlasPlan<'_> {
    /// 图集布局（尺寸 + 条目表）。
    fn layout(&self) -> &AtlasLayout {
        match self {
            AtlasPlan::Borrowed { layout, .. } => layout,
            AtlasPlan::Strip(strip) => &strip.layout,
        }
    }
}

/// Shelf 布局：各有效放置的钳制源矩形与图集偏移（与 frames 等长，无效帧占位零矩形）。
///
/// 条目自左向右排，当前行宽度将超过 `max_side` 时换到新行：单行宽度等于全部放置
/// 宽度之和，放置一多即越过设备纹理边长上限而整张图集被丢；换行后只要总高仍在上
/// 限内即可容纳多得多的放置。自身宽于上限的条目任何行都放不下，原样铺出并由
/// [`check_atlas`] 按设备上限拒绝。行内条目仍紧挨着排：采样越界由着色器按条目
/// 钳制（见 `kitty_graphics.wgsl` 的「按条目 clamp-to-edge」），图集里不必再为每个
/// 条目留沟槽像素。
fn layout_strip(frames: &[KittyPlacementFrame], max_side: u32) -> Option<StripLayout> {
    let mut entries: Vec<Option<AtlasEntry>> = Vec::with_capacity(frames.len());
    let mut clamped: Vec<(u32, u32, u32, u32)> = Vec::with_capacity(frames.len());
    // 最宽一行的宽度（即图集宽）、当前行光标 x/y 与当前行高。
    let mut atlas_width: u32 = 0;
    let mut cursor_x: u32 = 0;
    let mut cursor_y: u32 = 0;
    let mut row_height: u32 = 0;
    for frame in frames {
        let rect = clamp_source(frame, frame.image_width, frame.image_height);
        if rect.2 == 0 || rect.3 == 0 {
            entries.push(None);
            clamped.push((0, 0, 0, 0));
            continue;
        }
        // 当前行放不下本条目且本条目自身不宽于上限时换行。`cursor_x > max_side -
        // rect.2` 与 `cursor_x + rect.2 > max_side` 等价，但前者在 rect.2 ≤ max_side
        // 下不会溢出。
        if cursor_x > 0 && rect.2 <= max_side && cursor_x > max_side - rect.2 {
            let Some(next_y) = cursor_y.checked_add(row_height) else {
                log::error!("kitty: atlas height overflows u32; dropping image");
                return None;
            };
            cursor_y = next_y;
            cursor_x = 0;
            row_height = 0;
        }
        entries.push(Some(AtlasEntry {
            image_id: frame.image_id,
            source_x: rect.0,
            source_y: rect.1,
            atlas_x: cursor_x,
            atlas_y: cursor_y,
            width: rect.2,
            height: rect.3,
        }));
        clamped.push(rect);
        // 受检加法：饱和会把「超限」变成一个看似正常的巨大宽度，最终以分配器
        // abort 收场（PTY 可控的图像尺寸与放置数量即可触发）。
        let Some(next_x) = cursor_x.checked_add(rect.2) else {
            log::error!("kitty: atlas width overflows u32; dropping image");
            return None;
        };
        cursor_x = next_x;
        row_height = row_height.max(rect.3);
        atlas_width = atlas_width.max(cursor_x);
    }
    // 图集总高 = 末行起点 y + 末行高。
    let Some(atlas_height) = cursor_y.checked_add(row_height) else {
        log::error!("kitty: atlas height overflows u32; dropping image");
        return None;
    };
    if atlas_width == 0 || atlas_height == 0 {
        return None;
    }
    Some(StripLayout {
        layout: AtlasLayout {
            width: atlas_width,
            height: atlas_height,
            entries,
        },
        clamped,
    })
}

/// 计算图集方案（打包路径与复用路径共用）。
///
/// 单图整幅时图集即该帧像素，零拷贝借用即可；其余情形为 shelf 布局（需 `max_side`
/// 以便在行宽将越限时换行）。
fn plan_atlas(frames: &[KittyPlacementFrame], max_side: u32) -> Option<AtlasPlan<'_>> {
    if let [frame] = frames {
        let (clamped_x, clamped_y, clamped_width, clamped_height) =
            clamp_source(frame, frame.image_width, frame.image_height);
        if clamped_width == 0 || clamped_height == 0 {
            return None;
        }
        if clamped_x == 0
            && clamped_y == 0
            && clamped_width == frame.image_width
            && clamped_height == frame.image_height
        {
            return Some(AtlasPlan::Borrowed {
                pixels: frame.image_rgba.as_ref(),
                layout: AtlasLayout {
                    width: frame.image_width,
                    height: frame.image_height,
                    entries: vec![Some(AtlasEntry {
                        image_id: frame.image_id,
                        source_x: 0,
                        source_y: 0,
                        atlas_x: 0,
                        atlas_y: 0,
                        width: frame.image_width,
                        height: frame.image_height,
                    })],
                },
            });
        }
    }
    Some(AtlasPlan::Strip(layout_strip(frames, max_side)?))
}

/// 打包产物：（图集 RGBA，宽，高，与 frames 等长的条目表）。
///
/// 单图全图时图集即该帧的像素本身，零拷贝借用即可；横条带布局才需新分配。
/// 调用方只读（见 [`pack_and_build`] 与 `repack_kitty_atlas`），故借用可行。
type PackedAtlas<'a> = (Cow<'a, [u8]>, u32, u32, Vec<Option<AtlasEntry>>);

/// 图集被拒的原因（供打包路径记可归因的日志）。
enum AtlasRejection {
    /// 尺寸超出设备纹理边长上限：这张纹理 GPU 装不下。
    DeviceLimit,
    /// 字节数溢出或超出预算：分配图集缓冲会撑爆内存。
    Budget,
}

/// 图集可服务性判定——判据的唯一实现点。
///
/// 打包路径与复用路径共用：一方认为可打包、另一方拒绝时，复用路径会拿这份布局
/// 与已上传图集（永远是 0）比对，于是每帧重试打包、每帧刷一条警告，图像却永远
/// 不会出现。故尺寸与预算两项判据都只有这一处实现。
///
/// 返回 `Ok(需分配的字节数)`：条带布局要分配的图集缓冲长度（跨步 `width * 4`
/// 乘 `height`，受检算术，溢出即拒绝）；零拷贝借用路径不分配新缓冲，故为 0。
/// 复用路径只判成败、不取字节数。
fn check_atlas(plan: &AtlasPlan<'_>, max_side: u32) -> Result<usize, AtlasRejection> {
    let layout = plan.layout();
    // 设备上限：纹理装不下时 GPU 侧只会逐帧报校验错误。先在此判掉，复用路径便
    // 不会拿这份布局与已上传图集（永远是 0）比对后逐帧重试打包。
    if layout.width > max_side || layout.height > max_side {
        return Err(AtlasRejection::DeviceLimit);
    }
    let strip = match plan {
        // 单图整幅：不分配新缓冲，故字节预算（约束的是新分配）不适用——图像像素
        // 缓冲已由上游存储上限约束，超预算也无妨，不该整幅拒掉。
        AtlasPlan::Borrowed { .. } => return Ok(0),
        AtlasPlan::Strip(strip) => strip,
    };
    let stride = strip
        .layout
        .width
        .checked_mul(4)
        .ok_or(AtlasRejection::Budget)?;
    let bytes = (stride as usize)
        .checked_mul(strip.layout.height as usize)
        .ok_or(AtlasRejection::Budget)?;
    if bytes > MAX_ATLAS_BYTES {
        return Err(AtlasRejection::Budget);
    }
    Ok(bytes)
}

/// 组装图集：源矩形钳制到图像边界；无有效帧返回 None（调用方清空实例与图集）。
/// 输入总量由上游存储上限约束（`KGP_STORAGE_LIMIT`=64MiB，见 `types.rs`）；
/// 横条带布局存在矩形空洞，故输出像素数可大于输入面积和——图集字节数用受检算术
/// 计算，超出预算（[`MAX_ATLAS_BYTES`]）时明确记日志后放弃该图集，绝不先分配。
/// 单图整幅走零拷贝借用，不分配新缓冲，故不受字节预算约束。
fn pack_atlas(frames: &[KittyPlacementFrame], max_side: u32) -> Option<PackedAtlas<'_>> {
    let plan = plan_atlas(frames, max_side)?;
    // 预算检查必须在分配**之前**：条带布局下同一幅图像被放置 N 次就会在图集里
    // 铺 N 份，PTY 控住图像尺寸与放置数量即可让图集达到数十 GB。分配失败会让
    // 进程 abort（无日志），且这份缓冲注定传不上 GPU。
    let bytes = match check_atlas(&plan, max_side) {
        Ok(bytes) => bytes,
        Err(rejection) => {
            let layout = plan.layout();
            match rejection {
                AtlasRejection::DeviceLimit => log::warn!(
                    "kitty: atlas {}x{} exceeds the device texture limit {max_side}; dropping image",
                    layout.width,
                    layout.height
                ),
                AtlasRejection::Budget => log::warn!(
                    "kitty: atlas {}x{} overflows or exceeds the {MAX_ATLAS_BYTES}-byte budget; dropping image",
                    layout.width,
                    layout.height
                ),
            }
            return None;
        }
    };
    match plan {
        // 单图整幅：图集与帧像素同一份，借用即可（KGP 上限 64MiB，克隆即翻倍峰值）。
        AtlasPlan::Borrowed { pixels, layout } => Some((
            Cow::Borrowed(pixels),
            layout.width,
            layout.height,
            layout.entries,
        )),
        AtlasPlan::Strip(strip) => {
            let AtlasLayout {
                width,
                height,
                entries,
            } = strip.layout;
            let mut atlas = vec![0u8; bytes];
            for (index, frame) in frames.iter().enumerate() {
                let (Some(entry), (source_x, source_y, source_width, source_height)) =
                    (&entries[index], strip.clamped[index])
                else {
                    continue;
                };
                copy_sub_rect(
                    frame.image_rgba.as_ref(),
                    frame.image_width,
                    &mut atlas,
                    width,
                    entry.atlas_x,
                    entry.atlas_y,
                    source_x,
                    source_y,
                    source_width,
                    source_height,
                );
            }
            Some((Cow::Owned(atlas), width, height, entries))
        }
    }
}

/// 源矩形钳制到图像边界（防御上游行为漂移，避免越界 panic）。
fn clamp_source(
    frame: &KittyPlacementFrame,
    image_width: u32,
    image_height: u32,
) -> (u32, u32, u32, u32) {
    let source_x = frame.source_x.min(image_width);
    let source_y = frame.source_y.min(image_height);
    let source_width = frame.source_width.min(image_width.saturating_sub(source_x));
    let source_height = frame
        .source_height
        .min(image_height.saturating_sub(source_y));
    (source_x, source_y, source_width, source_height)
}

/// 子矩形复制（RGBA8，逐行 memcpy）。
// 标准 blit 签名（源矩形+目标矩形），单调用点，成组无收益。
fn copy_sub_rect(
    source: &[u8],
    source_width: u32,
    destination: &mut [u8],
    destination_width: u32,
    destination_x: u32,
    destination_y: u32,
    source_x: u32,
    source_y: u32,
    width: u32,
    height: u32,
) {
    let source_stride = source_width as usize * 4;
    let destination_stride = destination_width as usize * 4;
    let row_bytes = width as usize * 4;
    for row in 0..height as usize {
        let source_offset = (source_y as usize + row) * source_stride + source_x as usize * 4;
        let destination_offset =
            (destination_y as usize + row) * destination_stride + destination_x as usize * 4;
        // 越界即图像像素缓冲短于上游声明的尺寸（协议行为漂移）。静默 break 会把图集留成
        // 半截黑条，用户只看到「kitty 协议坏了」而无从归因，故出声后再停。
        let (Some(source_row), Some(destination_row)) = (
            source.get(source_offset..source_offset + row_bytes),
            destination.get_mut(destination_offset..destination_offset + row_bytes),
        ) else {
            log::error!(
                "KGP blit out of range at row {row} (source len {}, destination len {}, row bytes {row_bytes})",
                source.len(),
                destination.len(),
            );
            break;
        };
        destination_row.copy_from_slice(source_row);
    }
}

/// 构建 KGP 实例：视口网格坐标映射为像素 quad，UV 归一化。
/// 屏外剔除由上游 `viewport_visible` 在采集侧完成，本函数仅跳过零尺寸/
/// 零钳制条目；顶部滚出（负行）保留，由 GPU 裁剪（上游 `viewport_pos` 语义）。
/// entries 须与 frames 等长（`layout_entries` 产出，无效帧为 None）。
pub(crate) fn build_kitty_instances(
    frames: &[KittyPlacementFrame],
    atlas_width: u32,
    atlas_height: u32,
    entries: &[Option<AtlasEntry>],
    grid_cell_width: f32,
    grid_cell_height: f32,
) -> Vec<KittyGraphicsInstance> {
    if atlas_width == 0 || atlas_height == 0 || grid_cell_width <= 0.0 || grid_cell_height <= 0.0 {
        return Vec::new();
    }
    let atlas_width_float = atlas_width as f32;
    let atlas_height_float = atlas_height as f32;
    frames
        .iter()
        .zip(entries.iter())
        .filter_map(|(frame, entry)| {
            let entry = entry.as_ref()?;
            if frame.pixel_width == 0 || frame.pixel_height == 0 {
                return None;
            }
            let quad_origin = [
                frame.viewport_col as f32 * grid_cell_width + frame.cell_offset_x as f32,
                frame.viewport_row as f32 * grid_cell_height + frame.cell_offset_y as f32,
            ];
            // UV 区域取条目自身的尺寸：它就是打包时写入图集的源子矩形尺寸，
            // 与图集里的像素严格对应（重算钳制会与打包口径分叉的风险仍在）。
            Some(
                KittyGraphicsInstance::new(
                    quad_origin,
                    [frame.pixel_width as f32, frame.pixel_height as f32],
                    [
                        entry.atlas_x as f32 / atlas_width_float,
                        entry.atlas_y as f32 / atlas_height_float,
                    ],
                    [
                        entry.width as f32 / atlas_width_float,
                        entry.height as f32 / atlas_height_float,
                    ],
                    1.0,
                )
                // 层叠次序随实例带到绘制侧：放置列表已按层升序，负层是前缀。
                .with_layer(frame.layer),
            )
        })
        .collect()
}

/// 无像素拷贝的布局计算（图集未变时滚动/缩放只重建实例）。
/// 返回（图集宽，高，与 frames 等长的条目表）。
/// 与 [`pack_atlas`] 共用判据（[`check_atlas`]）：无法打包的布局也不得进入复用路径。
pub(crate) fn layout_entries(
    frames: &[KittyPlacementFrame],
    max_side: u32,
) -> Option<(u32, u32, Vec<Option<AtlasEntry>>)> {
    let plan = plan_atlas(frames, max_side)?;
    // 复用路径只判成败、不记拒绝日志：逐帧重试时它会把一条诊断刷成日志洪水
    // （打包路径已经记过同一条）。
    if check_atlas(&plan, max_side).is_err() {
        return None;
    }
    let layout = match plan {
        AtlasPlan::Borrowed { layout, .. } => layout,
        AtlasPlan::Strip(strip) => strip.layout,
    };
    Some((layout.width, layout.height, layout.entries))
}

/// 打包产物：（图集 RGBA，宽，高，条目表，实例）。
type AtlasInstances<'a> = (
    Cow<'a, [u8]>,
    u32,
    u32,
    Vec<Option<AtlasEntry>>,
    Vec<KittyGraphicsInstance>,
);

/// 一站式：打包图集 + 构建实例（FFI 渲染线程入口）。
/// 无可见放置时返回 None（调用方清空实例与图集）。
#[must_use]
pub(crate) fn pack_and_build(
    frames: &[KittyPlacementFrame],
    grid_cell_width: f32,
    grid_cell_height: f32,
    max_side: u32,
) -> Option<AtlasInstances<'_>> {
    let (atlas, atlas_width, atlas_height, entries) = pack_atlas(frames, max_side)?;
    let instances = build_kitty_instances(
        frames,
        atlas_width,
        atlas_height,
        &entries,
        grid_cell_width,
        grid_cell_height,
    );
    Some((atlas, atlas_width, atlas_height, entries, instances))
}

/// 已上传图集能否原样复用：图集尺寸与逐条目像素来源、布局都一致。
///
/// 条目表与 `frames` 等长；图像 id、源子矩形、图集落点或尺寸任一变化都会改变
/// 打包后的像素，必须重传，不能只凭图集总尺寸复用。
pub(crate) fn atlas_layout_reusable(
    uploaded: (u32, u32),
    uploaded_entries: &[Option<AtlasEntry>],
    layout: (u32, u32),
    entries: &[Option<AtlasEntry>],
) -> bool {
    uploaded == layout && uploaded_entries == entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::ghostty_terminal::KittyPlacementFrame;

    /// 设备纹理边长上限（Vulkan 保证的 `maxTextureDimension2D` 最小值）。
    const TEST_MAX_SIDE: u32 = 16384;

    fn test_frame() -> KittyPlacementFrame {
        KittyPlacementFrame {
            image_id: 1,
            viewport_col: 2,
            viewport_row: 3,
            pixel_width: 8,
            pixel_height: 16,
            source_x: 0,
            source_y: 0,
            source_width: 1,
            source_height: 1,
            cell_offset_x: 0,
            cell_offset_y: 0,
            layer: 0,
            image_width: 1,
            image_height: 1,
            image_rgba: vec![255, 0, 0, 255].into(),
        }
    }

    fn green_frame_at(col: i32, row: i32) -> KittyPlacementFrame {
        KittyPlacementFrame {
            image_id: 2,
            viewport_col: col,
            viewport_row: row,
            pixel_width: 4,
            pixel_height: 4,
            source_x: 0,
            source_y: 0,
            source_width: 2,
            source_height: 2,
            cell_offset_x: 0,
            cell_offset_y: 0,
            layer: 1,
            image_width: 2,
            image_height: 2,
            image_rgba: vec![
                0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255,
            ]
            .into(),
        }
    }

    #[test]
    fn single_full_image_packs_without_copy_change() {
        let frames = vec![test_frame()];
        let (atlas, width, height, entries) = pack_atlas(&frames, TEST_MAX_SIDE).expect("atlas");
        assert_eq!((width, height), (1, 1));
        assert_eq!(atlas, vec![255, 0, 0, 255]);
        assert_eq!(entries.len(), 1);
        assert!(entries[0].is_some());
    }

    #[test]
    fn instances_map_viewport_grid_to_pixels_with_normalized_uv() {
        let frames = vec![test_frame()];
        let (atlas, width, height, entries) = pack_atlas(&frames, TEST_MAX_SIDE).expect("atlas");
        let instances = build_kitty_instances(&frames, width, height, &entries, 8.0, 16.0);
        assert_eq!(instances.len(), 1);
        assert_eq!(instances[0].quad_origin, [16.0, 48.0]);
        assert_eq!(instances[0].quad_size, [8.0, 16.0]);
        assert_eq!(instances[0].atlas_offset, [0.0, 0.0]);
        assert_eq!(instances[0].atlas_region, [1.0, 1.0]);
        assert_eq!(atlas.len(), 4);
    }

    /// 层叠次序必须随实例带到绘制侧：上游放置列表按层升序，负层是前缀。
    #[test]
    fn placement_layers_are_carried_into_instances_in_order() {
        let mut under = test_frame();
        under.layer = -1;
        let over = test_frame();
        let (_, _, _, _, instances) =
            pack_and_build(&[under, over], 8.0, 8.0, TEST_MAX_SIDE).expect("atlas");
        assert_eq!(instances.len(), 2);
        assert!(instances[0].layer < 0.0, "负层实例必须排在前面");
        assert_eq!(instances[1].layer, 0.0);
    }

    #[test]
    fn empty_frames_yield_no_atlas() {
        assert!(pack_atlas(&[], TEST_MAX_SIDE).is_none());
        assert!(layout_entries(&[], TEST_MAX_SIDE).is_none());
    }

    /// 指定像素尺寸的放置帧（源子矩形即整幅图）。
    fn frame_of_size(width: u32, height: u32) -> KittyPlacementFrame {
        KittyPlacementFrame {
            image_id: 3,
            viewport_col: 0,
            viewport_row: 0,
            pixel_width: width,
            pixel_height: height,
            source_x: 0,
            source_y: 0,
            source_width: width,
            source_height: height,
            cell_offset_x: 0,
            cell_offset_y: 0,
            layer: 0,
            image_width: width,
            image_height: height,
            image_rgba: vec![128u8; (width * height * 4) as usize].into(),
        }
    }

    /// 条目在图集里紧挨着排，UV 覆盖的正是条目自己的纹素。
    ///
    /// KGP 采样器是双线性，显示尺寸不等于源子矩形时纹素坐标会越过条目边界，
    /// 越界取样由着色器按条目钳制（`kitty_graphics.wgsl` 的「按条目
    /// clamp-to-edge」）。图集里因此不必留沟槽像素：留了只会让图集变宽，
    /// 并让 UV 口径多出一处分叉。
    #[test]
    fn strip_entries_are_packed_side_by_side() {
        let frames = vec![test_frame(), green_frame_at(5, 0)];
        let (atlas, width, height, entries) = pack_atlas(&frames, TEST_MAX_SIDE).expect("atlas");
        // 1 像素的第一张 + 2 像素的第二张，无沟槽。
        assert_eq!((width, height), (3, 2));
        assert_eq!(entries[1].as_ref().map(|entry| entry.atlas_x), Some(1));
        let texel = |pixel_x: u32, pixel_y: u32| {
            let offset = (pixel_y * width + pixel_x) as usize * 4;
            atlas[offset..offset + 4].to_vec()
        };
        assert_eq!(texel(0, 0), vec![255, 0, 0, 255], "第一张图占据首列");
        assert_eq!(texel(1, 0), vec![0, 255, 0, 255], "第二张图紧接第一张");
        assert_eq!(texel(0, 1), vec![0, 0, 0, 0], "未被任何图覆盖的行保持透明");

        let instances = build_kitty_instances(&frames, width, height, &entries, 8.0, 16.0);
        assert_eq!(instances.len(), 2);
        // UV 按子矩形归一化：第二帧偏移 1/3、宽 2/3。
        assert_eq!(instances[1].atlas_offset, [1.0 / 3.0, 0.0]);
        assert_eq!(instances[1].atlas_region, [2.0 / 3.0, 1.0]);
        assert_eq!(instances[1].quad_origin, [40.0, 0.0]);
        assert_eq!(atlas.len(), 3 * 2 * 4);
    }

    /// 多放置宽度之和越过边长上限时必须分行排布，而非整张丢弃。
    ///
    /// 判别力：单行条带下宽 = 全部放置宽之和，7 个宽 3 的条目总宽 21 越过上限 10
    /// 即整张被拒；换行后每行 3 个、共 3 行，总宽 9、总高 6，宽高都在限内，7 个
    /// 条目全部保留。第 4、7 个条目分别落到第二、三行行首。
    #[test]
    fn many_placements_wrap_into_rows_instead_of_dropping() {
        const MAX_SIDE: u32 = 10;
        let frames: Vec<KittyPlacementFrame> = (0..7).map(|_| frame_of_size(3, 2)).collect();
        let (atlas, width, height, entries) =
            pack_atlas(&frames, MAX_SIDE).expect("宽高在限内时不得整张丢弃");
        assert_eq!((width, height), (9, 6), "每行 3 个共 3 行：宽 9、高 6");
        assert!(entries.iter().all(Option::is_some), "7 个条目必须全部保留");
        assert_eq!(
            entries[3].as_ref().map(|e| (e.atlas_x, e.atlas_y)),
            Some((0, 2)),
            "第 4 个条目换到第二行行首"
        );
        assert_eq!(
            entries[6].as_ref().map(|e| (e.atlas_x, e.atlas_y)),
            Some((0, 4)),
            "第 7 个条目换到第三行行首"
        );
        assert_eq!(atlas.len(), (9 * 6 * 4) as usize);
        // 第二行像素必须落在 atlas_y 处，而非全拷到第 0 行。
        let second_row_offset = (2 * width) as usize * 4;
        assert_eq!(
            &atlas[second_row_offset..second_row_offset + 4],
            &[128, 128, 128, 128]
        );
    }

    #[test]
    fn invalid_frame_is_skipped_without_killing_atlas() {
        let mut bad = test_frame();
        bad.source_width = 99;
        bad.source_x = 10;
        let frames = vec![bad, green_frame_at(0, 0)];
        let (atlas, width, height, entries) =
            pack_atlas(&frames, TEST_MAX_SIDE).expect("atlas survives");
        assert_eq!((width, height), (2, 2), "无效帧不占图集空间");
        assert!(entries[0].is_none());
        let instances = build_kitty_instances(&frames, width, height, &entries, 8.0, 16.0);
        assert_eq!(instances.len(), 1);
        assert_eq!(atlas.len(), 2 * 2 * 4);
    }

    /// 图集超出字节预算时必须在分配**之前**被拒绝。
    ///
    /// 判别力：预算检查若放在分配之后，PTY 控住图像尺寸与放置数量即可让图集
    /// 达到数十 GB——分配失败会让进程 abort（无任何日志），画面直接消失且无从
    /// 归因。放置帧只声明尺寸不携带像素，故本用例不需要真的备出那份大缓冲。
    #[test]
    fn oversized_atlas_is_rejected_before_allocation() {
        let mut huge = test_frame();
        // 尺寸刻意留在设备纹理上限内：这样被拒的原因只有字节预算，判别力不与
        // 设备上限那条判据混在一起。
        huge.image_width = 5_000;
        huge.image_height = 2_000;
        huge.source_width = 5_000;
        huge.source_height = 2_000;
        // 同一幅图像放两处：条带布局把它的源矩形并排铺开，图集宽度翻倍。
        let frames = vec![huge.clone(), huge];
        assert!(
            pack_atlas(&frames, TEST_MAX_SIDE).is_none(),
            "超预算的图集必须在分配像素缓冲之前被拒绝"
        );
        // 复用路径必须与打包同判据：放行则会每帧与已上传图集（0）比对失败而重试打包。
        assert!(
            layout_entries(&frames, TEST_MAX_SIDE).is_none(),
            "超预算布局不得进入复用路径"
        );
    }

    /// 设备装不下的图集必须与打包路径同判据地被拒绝。
    ///
    /// 判别力：图集宽度超出设备纹理上限时 GPU 侧只会逐帧报校验错误。若复用路径
    /// 仍放行这份布局，它会拿它与已上传图集（永远是 0）比对失败，于是每帧重试
    /// 打包、每帧刷一条警告，图像却永远不会出现。
    #[test]
    fn atlas_beyond_device_limit_is_rejected_by_both_paths() {
        let mut wide = test_frame();
        wide.image_width = 20_000;
        wide.image_height = 1;
        wide.source_width = 20_000;
        wide.source_height = 1;
        // 单图整幅（零拷贝借用）与条带布局都超设备上限：字节数却只有 160KB，
        // 远在预算内，故被拒的原因只有设备上限。
        let single = vec![wide.clone()];
        assert!(
            pack_atlas(&single, TEST_MAX_SIDE).is_none(),
            "超设备上限的单图必须被拒绝"
        );
        assert!(
            layout_entries(&single, TEST_MAX_SIDE).is_none(),
            "超设备上限的单图不得进入复用路径"
        );
        let pair = vec![wide.clone(), wide];
        assert!(
            pack_atlas(&pair, TEST_MAX_SIDE).is_none(),
            "超设备上限的条带图集必须被拒绝"
        );
        assert!(
            layout_entries(&pair, TEST_MAX_SIDE).is_none(),
            "超设备上限的条带布局不得进入复用路径"
        );
    }

    /// 单图借用路径必须与条带路径、复用路径同判据。
    ///
    /// 单图整幅走零拷贝借用：不分配新缓冲，故不受字节预算约束。
    ///
    /// 判别力：借用分支若照搬条带路径的预算判据，这幅图（宽高都在设备上限内、
    /// 设备装得下）会整幅不显示。复用路径必须同判据：拒绝则图像先出现，放置
    /// 集合一变又消失。
    #[test]
    fn oversized_single_image_is_borrowed_without_budget() {
        let mut huge = test_frame();
        // 尺寸刻意留在设备纹理上限内：这样「被拒」只可能源于字节预算。
        huge.image_width = 8_192;
        huge.image_height = 2_100;
        huge.source_width = 8_192;
        huge.source_height = 2_100;
        let frames = vec![huge];
        let (atlas, width, height, entries) = pack_atlas(&frames, TEST_MAX_SIDE).expect("atlas");
        assert_eq!((width, height), (8_192, 2_100));
        assert!(
            matches!(atlas, Cow::Borrowed(_)),
            "单图整幅必须零拷贝借用，不得因预算而拒"
        );
        assert!(entries[0].is_some());
        let (layout_width, layout_height, layout_entries) =
            layout_entries(&frames, TEST_MAX_SIDE).expect("layout");
        assert_eq!((layout_width, layout_height), (8_192, 2_100));
        assert!(layout_entries[0].is_some());
    }

    #[test]
    fn negative_viewport_row_is_kept_for_gpu_clipping() {
        let frames = vec![green_frame_at(0, -2)];
        let (atlas_width, atlas_height, entries) =
            layout_entries(&frames, TEST_MAX_SIDE).expect("layout");
        let instances =
            build_kitty_instances(&frames, atlas_width, atlas_height, &entries, 8.0, 16.0);
        assert_eq!(instances.len(), 1);
        assert_eq!(instances[0].quad_origin, [0.0, -32.0]);
    }

    /// 复用判据必须逐条目比对：总尺寸相同而条目整体移位时，已上传图集里的像素
    /// 与新的 UV 对不上，必须重打包。
    ///
    /// 判别力：把判据改成只比总尺寸，本条断言立即变红——两组布局都是 3x2。
    #[test]
    fn atlas_reuse_requires_identical_entry_layout() {
        // 1x1 + 2x2 与 2x2 + 1x1 的总宽都是 3，但条目落点分别是 [0,1] 与 [0,2]。
        let first = vec![test_frame(), green_frame_at(0, 0)];
        let second = vec![green_frame_at(0, 0), test_frame()];
        let (width_a, height_a, entries_a) = layout_entries(&first, TEST_MAX_SIDE).expect("layout");
        let (width_b, height_b, entries_b) =
            layout_entries(&second, TEST_MAX_SIDE).expect("layout");
        assert_eq!(
            (width_a, height_a),
            (width_b, height_b),
            "前提：两组布局总尺寸相同，只靠尺寸无法区分"
        );
        assert!(
            !atlas_layout_reusable(
                (width_a, height_a),
                &entries_a,
                (width_b, height_b),
                &entries_b
            ),
            "条目移位后不得复用旧图集"
        );
        assert!(
            atlas_layout_reusable(
                (width_a, height_a),
                &entries_a,
                (width_a, height_a),
                &entries_a
            ),
            "同一布局必须可复用"
        );
    }

    /// 图集布局相同但像素来源改变时，必须重打包而非复用旧像素。
    #[test]
    fn atlas_reuse_requires_identical_pixel_sources() {
        let source_frame = |image_id, source_x| {
            let mut frame = frame_of_size(2, 1);
            frame.image_id = image_id;
            frame.pixel_width = 1;
            frame.source_x = source_x;
            frame.source_width = 1;
            frame
        };
        let first = vec![source_frame(3, 0)];
        let moved_source = vec![source_frame(3, 1)];
        let other_image = vec![source_frame(4, 0)];
        let (width, height, entries) = layout_entries(&first, TEST_MAX_SIDE).expect("layout");
        let (moved_width, moved_height, moved_entries) =
            layout_entries(&moved_source, TEST_MAX_SIDE).expect("layout");
        let (other_width, other_height, other_entries) =
            layout_entries(&other_image, TEST_MAX_SIDE).expect("layout");
        assert_eq!(
            (width, height),
            (moved_width, moved_height),
            "前提：源原点变化不改变图集布局尺寸"
        );
        assert_eq!(
            (width, height),
            (other_width, other_height),
            "前提：换图也不改变图集布局尺寸"
        );
        assert!(
            !atlas_layout_reusable(
                (width, height),
                &entries,
                (moved_width, moved_height),
                &moved_entries
            ),
            "源子矩形原点变化后不得复用旧图集"
        );
        assert!(
            !atlas_layout_reusable(
                (width, height),
                &entries,
                (other_width, other_height),
                &other_entries
            ),
            "图像 id 变化后不得复用旧图集"
        );
    }

    /// 复用判据必须逐条目比对**尺寸**：同一批偏移下条目高度换了（同一幅图换了
    /// 裁剪高度），图集里那一列的像素构成已变，UV 按新尺寸取样就会采到透明区。
    ///
    /// 判别力：把判据改成只比偏移与总尺寸，本条断言立即变红——两组布局都是
    /// 3x2，落点也都是 [0,1]，只有条目高度不同。
    #[test]
    fn atlas_reuse_requires_identical_entry_sizes() {
        let tall_first = vec![frame_of_size(1, 2), frame_of_size(2, 1)];
        let tall_second = vec![frame_of_size(1, 1), frame_of_size(2, 2)];
        let (width_a, height_a, entries_a) =
            layout_entries(&tall_first, TEST_MAX_SIDE).expect("layout");
        let (width_b, height_b, entries_b) =
            layout_entries(&tall_second, TEST_MAX_SIDE).expect("layout");
        assert_eq!(
            (width_a, height_a),
            (width_b, height_b),
            "前提：两组布局总尺寸相同"
        );
        assert_eq!(
            entries_a
                .iter()
                .map(|entry| entry.as_ref().map(|entry| entry.atlas_x))
                .collect::<Vec<_>>(),
            entries_b
                .iter()
                .map(|entry| entry.as_ref().map(|entry| entry.atlas_x))
                .collect::<Vec<_>>(),
            "前提：两组布局的条目落点也相同，只差尺寸"
        );
        assert!(
            !atlas_layout_reusable(
                (width_a, height_a),
                &entries_a,
                (width_b, height_b),
                &entries_b
            ),
            "条目尺寸变化后不得复用旧图集"
        );
    }
}
