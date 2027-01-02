//! 字形图集：把光栅化后的字形打包进 GPU 纹理。
use crate::slow_log::CountedLogThrottle;
use swash::scale::{Render, Source, StrikeWith};
use swash::zeno::Transform;

use super::{FontPipeline, GlyphInfo, GlyphKey, GlyphSynthesis};

/// 字形在图集里占的面积（含一像素间隙）：驱逐按面积记账的单位。
fn glyph_allocation_area(width: i32, height: i32) -> usize {
    let width = usize::try_from(width.max(0)).unwrap_or(0).saturating_add(1);
    let height = usize::try_from(height.max(0))
        .unwrap_or(0)
        .saturating_add(1);
    width.saturating_mul(height)
}

/// 下一次重试分配的已释放面积门槛：所需面积的 1 倍、2 倍、4 倍……
///
/// 释放面积达到所需面积只说明总量够，货架式分配器还要一块连续区域：
/// 碎片化时第一次重试可能仍失败，此时继续驱逐到两倍所需面积再试，
/// 而不是逐个驱逐逐个重试（分配尝试要扫货架，逐个重试是平方级）。
/// 门槛同时不得低于「已释放 + 所需」，保证每轮重试之间至少再释放
/// 一份所需面积，驱逐总量有界于对数轮次。
fn eviction_retry_threshold(needed_area: usize, freed_area: usize, previous: usize) -> usize {
    previous
        .saturating_mul(2)
        .max(freed_area.saturating_add(needed_area))
}

/// 「字形放不进图集」告警的限频闸门。
///
/// 该告警是逐帧发生的故障形态：只要屏幕上还有那个放不下的字形，每帧都会走到
/// 这里。逐帧输出会把 logcat 刷成洪水（见 `logcat-hygiene` 规范），故与其他逐帧
/// 诊断同口径限频，并把窗口内的累计次数一并交出。
static OVERSIZED_GLYPH_LOG: CountedLogThrottle = CountedLogThrottle::new();

/// 只给字形号、没有码位而无法做 COLR v1 平台光栅的告警闸门。
static COLR_MISSING_CHARACTER_LOG: CountedLogThrottle = CountedLogThrottle::new();

/// 彩色位图数据截断告警的限频闸门。
///
/// 与「字形放不进图集」同为逐帧故障形态：只要那个畸形字形还在被请求，每帧都会
/// 走到这里。逐帧输出会把 logcat 刷成洪水，故同口径限频并交出窗口内累计次数。
static COLOR_DATA_TRUNCATED_LOG: CountedLogThrottle = CountedLogThrottle::new();

/// 图集每个像素的字节数（RGBA）。
pub(crate) const ATLAS_BYTES_PER_PIXEL: usize = 4;

/// 把一幅字形位图逐行写入图集位图，返回数据是否完整。
///
/// 彩色位图整行 `copy_from_slice`（源与目标同为 RGBA 行）；遮罩位图每像素
/// 只有一个覆盖率字节，须展开成四通道同值，只能逐像素写，但按行切片后
/// 用 `as_chunks_mut` 走，省掉逐像素的下标乘法与边界检查。
/// 超出图集右/下缘的部分钳掉（分配器保证放得下，钳制只防畸形尺寸）。
/// 遮罩源数据不足时缺失像素按 0 写；彩色源数据不足整幅拒绝（调用方已
/// 预检，此处返回 `false` 只是保留旧逐像素路径的失败语义）。
fn write_glyph_rows(
    bitmap: &mut [u8],
    atlas_width: usize,
    atlas_height: usize,
    origin_x: usize,
    origin_y: usize,
    width: usize,
    height: usize,
    data: &[u8],
    is_mask: bool,
) -> bool {
    let copy_width = width.min(atlas_width.saturating_sub(origin_x));
    let copy_height = height.min(atlas_height.saturating_sub(origin_y));
    if copy_width == 0 || copy_height == 0 {
        return true;
    }
    if !is_mask {
        // 最后一行实际读到的末尾：钳掉的列不读，源数据只需覆盖到此处。
        let needed = ((copy_height - 1) * width + copy_width) * ATLAS_BYTES_PER_PIXEL;
        if data.len() < needed {
            return false;
        }
    }
    for row in 0..copy_height {
        let destination_start = ((origin_y + row) * atlas_width + origin_x) * ATLAS_BYTES_PER_PIXEL;
        let destination_end = destination_start + copy_width * ATLAS_BYTES_PER_PIXEL;
        let Some(destination) = bitmap.get_mut(destination_start..destination_end) else {
            return true;
        };
        if is_mask {
            let source_start = row * width;
            let source = data.get(source_start..).unwrap_or(&[]);
            let source = &source[..copy_width.min(source.len())];
            for (pixel, alpha) in destination
                .as_chunks_mut::<ATLAS_BYTES_PER_PIXEL>()
                .0
                .iter_mut()
                .zip(source.iter().copied().chain(std::iter::repeat(0)))
            {
                pixel.fill(alpha);
            }
        } else {
            let source_start = row * width * ATLAS_BYTES_PER_PIXEL;
            destination.copy_from_slice(
                &data[source_start..source_start + copy_width * ATLAS_BYTES_PER_PIXEL],
            );
        }
    }
    true
}

/// 待上传脏矩形的数量上限：超过后折叠成单个包围盒。
///
/// 每个矩形一次 `write_texture`：矩形太碎时逐个上传的固定开销反超省下的
/// 字节。32 远超一帧新字形的通常数量（整行新字形在登记时已按相邻合并），
/// 折叠只发生在图集重建/管线重建这类整批落位的场合。
const MAX_DIRTY_RECTS: usize = 32;

/// 两个脏矩形的包围盒。
fn dirty_rect_bounds(
    first: (u32, u32, u32, u32),
    second: (u32, u32, u32, u32),
) -> (u32, u32, u32, u32) {
    let min_x = first.0.min(second.0);
    let min_y = first.1.min(second.1);
    let max_x = (first.0 + first.2).max(second.0 + second.2);
    let max_y = (first.1 + first.3).max(second.1 + second.3);
    (min_x, min_y, max_x - min_x, max_y - min_y)
}

/// 两矩形是否相交或仅隔一像素间隙（字形分配的固定间隙）：此时合并上传
/// 不多传像素（间隙列本就是位图内容），却省一次 `write_texture`。
fn dirty_rects_touch(first: (u32, u32, u32, u32), second: (u32, u32, u32, u32)) -> bool {
    first.0 <= second.0 + second.2 + 1
        && second.0 <= first.0 + first.2 + 1
        && first.1 <= second.1 + second.3 + 1
        && second.1 <= first.1 + first.3 + 1
}

/// 把一个脏矩形并入列表：与相触的已有矩形合并（合并后可能再与别的相触，
/// 须迭代到稳定）；无相触且未达上限时追加；达上限则全部折叠为包围盒。
fn merge_dirty_rect(rects: &mut Vec<(u32, u32, u32, u32)>, mut rect: (u32, u32, u32, u32)) {
    if rect.2 == 0 || rect.3 == 0 {
        return;
    }
    let mut index = 0;
    while index < rects.len() {
        if dirty_rects_touch(rects[index], rect) {
            rect = dirty_rect_bounds(rects.swap_remove(index), rect);
            index = 0;
        } else {
            index += 1;
        }
    }
    if rects.len() >= MAX_DIRTY_RECTS {
        for existing in rects.drain(..) {
            rect = dirty_rect_bounds(existing, rect);
        }
    }
    rects.push(rect);
}

/// 斜体剪切斜率：tan(12°)，合成斜体的经典角度。
const ITALIC_SHEAR: f32 = 0.2126;

/// 伪粗体强度（占 em 尺寸的像素比例），4% 与常见渲染器默认一致（FreeType 约 4.5%）。
const BOLD_STRENGTH_EM: f32 = 0.04;

impl FontPipeline {
    pub(crate) fn glyph_information_from_font(
        &mut self,
        font_id: fontdb::ID,
        ch: char,
        glyph_id: swash::GlyphId,
    ) -> Option<GlyphInfo> {
        self.glyph_information_from_font_with_synthesis(font_id, ch, glyph_id, GlyphSynthesis::None)
    }

    /// 样式感知字形查询：请求合成 bold/italic 而主字体无匹配面时对 alpha 遮罩做后处理
    /// （bold 加粗、italic 剪切）；若存在匹配面（如 Roboto-Bold.ttf），调用方先用
    /// [`FontPipeline::resolve_style_face`] 解析出该面并传 [`GlyphSynthesis::None`]。
    ///
    /// 本函数是字形真正出图的唯一收口，故在此登记供出字形的面（供 `font_info`
    /// 上报「其他被使用字体」）；登记只在返回 `Some` 的两条路径上发生。
    pub(crate) fn glyph_information_from_font_with_synthesis(
        &mut self,
        font_id: fontdb::ID,
        character: char,
        glyph_id: swash::GlyphId,
        synthesis: GlyphSynthesis,
    ) -> Option<GlyphInfo> {
        if let Some(info) = self.lookup_glyph(font_id, glyph_id, synthesis) {
            self.caches.note_used_face(font_id);
            return Some(info);
        }

        let key = GlyphKey {
            font_id,
            glyph_id,
            raster_size_bits: super::raster_size_key(self.font_size * self.raster_scale),
            synthesis: synthesis.bits(),
        };

        // 确定性失败负缓存：同一（面、字形号、光栅尺寸、合成模式、码位）
        // 此前已确定光栅不出图时直接返回，不再重付光栅化与 COLR 往返。
        // 只记确定性失败（见 GlyphCache::failed_glyphs），分配失败不记。
        if self.caches.failed_glyphs.get(&(key, character)).is_some() {
            return None;
        }

        let font_database = self.font_system.db();
        let font_size = self.font_size;
        let raster_size = font_size * self.raster_scale;
        // 外层 None = 读字体表失败（向上抛）；内层 None = 光栅无输出，此时返回
        // None 让上层回退链继续试下一层字体。不得缓存零尺寸占位——零尺寸 Some
        // 入库后毒化后续所有帧（快路直接命中返回空白，整批同字形持续消失）。
        let image = font_database.with_face_data(font_id, |font_data, face_index| {
            let font_ref = swash::FontRef::from_index(font_data, face_index as usize)?;
            // 可变字体优先走 `wght`/`ital` 轴（真字重/真倾斜）；字体未声明该轴
            // 时才退回轮廓级合成。轴必须在 builder 之前设定才生效。
            let variations = super::variation_settings(&font_ref, synthesis);
            let mut scaler = self
                .scaler_context
                .builder(font_ref)
                .size(raster_size)
                // Hinting 把 TrueType 竖干对齐到像素网格；raster_scale > 1（设备密度）时
                // 位图已足够大，hinting 只会扭曲字形（模拟器 OCR 在 124px hinting 位图上
                // 失败），故仅在 1:1 渲染时启用。
                .hint(self.raster_scale <= 1.01)
                .variations(variations.clone())
                .build();
            // 与上游推荐一致，依次尝试彩色轮廓、彩色位图与单色轮廓。
            // COLR 输出预乘 RGBA，CBDT/CBLC 输出非预乘 RGBA，由 GlyphInfo 分开记录。
            let mut render = Render::new(&[
                Source::ColorOutline(0),
                Source::ColorBitmap(StrikeWith::BestFit),
                Source::Outline,
            ]);
            // 轮廓级合成（swash 原生）：bold 用 embolden()，italic 用仿射剪切，
            // 在光栅化时应用以保留抗锯齿质量。已由轴表达的部分不重复合成；
            // `wght` 轴上限不足 700 时轴本身达不到粗体，仍需轮廓级加粗。
            let axis_has = |tag: &[u8; 4]| {
                variations
                    .iter()
                    .any(|setting| setting.tag == swash::tag_from_bytes(tag))
            };
            let wght_reaches_bold = variations.iter().any(|setting| {
                setting.tag == swash::tag_from_bytes(b"wght")
                    && setting.value >= super::VARIATION_WEIGHT_BOLD
            });
            if matches!(synthesis, GlyphSynthesis::Bold | GlyphSynthesis::BoldItalic)
                && !wght_reaches_bold
            {
                render.embolden(raster_size * BOLD_STRENGTH_EM);
            }
            if matches!(
                synthesis,
                GlyphSynthesis::Italic | GlyphSynthesis::BoldItalic
            ) && !axis_has(b"ital")
            {
                // 剪切 x' = x + y * slope（顶部行向右倾）。
                render.transform(Some(Transform::new(1.0, 0.0, ITALIC_SHEAR, 1.0, 0.0, 0.0)));
            }
            let colr_v1 = font_ref
                .table(swash::tag_from_bytes(b"COLR"))
                .is_some_and(|table| table.starts_with(&[0, 1]));
            Some((render.render(&mut scaler, glyph_id), colr_v1))
        });
        // 读不到面数据（或面索引无效）由面本身决定：记负缓存，
        // 否则该字形每帧都要重入 with_face_data 解压字体。
        let Some(Some((image, colr_v1))) = image else {
            self.caches.failed_glyphs.put((key, character), ());
            return None;
        };
        let image = if colr_v1
            && image
                .as_ref()
                .is_none_or(|image| image.placement.width == 0 || image.placement.height == 0)
        {
            // 平台补充光栅按**码位**请求；没有码位（纯字形号直查）时不能拿
            // U+0000 去问，否则会得到一个毫不相干的字形。此时保持空图，
            // 该字形本帧不画，可查、不冒充。
            if character == '\0' {
                if let Some(count) = COLR_MISSING_CHARACTER_LOG.record() {
                    log::warn!(
                        "COLR v1: 字形需要码位才能补充光栅，但请求只给了字形号（{count} 次）"
                    );
                }
                image
            } else {
                #[cfg(target_os = "android")]
                {
                    // 平台光栅无输出由（字体文件、码位、尺寸）决定：
                    // 记负缓存，否则每帧都要重付一次 JNI 往返。
                    let Some(colr_image) = self.rasterize_colr_v1(font_id, character, raster_size)
                    else {
                        self.caches.failed_glyphs.put((key, character), ());
                        return None;
                    };
                    Some(colr_image)
                }
                #[cfg(not(target_os = "android"))]
                {
                    image
                }
            }
        } else {
            image
        };
        let Some(image) = image else {
            self.caches.failed_glyphs.put((key, character), ());
            return None;
        };

        let width = image.placement.width as i32;
        let height = image.placement.height as i32;

        if width == 0 || height == 0 {
            self.caches.failed_glyphs.put((key, character), ());
            return None;
        }

        // 字形本身比整张空图集还大：它永远放不进去（分配的是 width+1 × height+1，
        // 两边各留一像素间隙）。此时驱逐缓存与重建图集都救不了它——重建只会把同样
        // 放不下的字形再放一次。提前短路：否则这条路径会逐帧驱逐四分之一缓存并
        // 重光栅化全部缓存字形，表现为「终端越用越慢」，而根因只有一个字形。
        if width + 1 > self.atlas_width as i32 || height + 1 > self.atlas_height as i32 {
            if let Some(count) = OVERSIZED_GLYPH_LOG.record() {
                log::warn!(
                    "ATLAS_OVERSIZED_GLYPH: 字形 {width}x{height} 放不进图集 {}x{}（{count} 次），该字形不渲染",
                    self.atlas_width,
                    self.atlas_height
                );
            }
            self.caches.failed_glyphs.put((key, character), ());
            return None;
        }

        let allocation = if let Some(allocation) =
            self.atlas.allocate(etagere::size2(width + 1, height + 1))
        {
            allocation
        } else {
            // 按面积驱逐：从 LRU 端逐个释放，直到释放面积达到所需面积
            // 才重试分配，碎片化导致重试失败时按倍增门槛继续释放
            // （见 eviction_retry_threshold）。按条目数比例驱逐与所需
            // 面积无关：小字形白驱逐一整批，大字形驱逐满额仍不够、
            // 只能整图重建重光栅全部缓存。驱逐 LRU 条目只在它们被
            // 再次用到时才付重光栅代价，比整图重建便宜。
            let needed_area = glyph_allocation_area(width, height);
            let mut freed_area = 0usize;
            let mut next_retry_area = needed_area;
            let mut evicted_any = false;
            let mut retry_allocation = None;
            while let Some((_, entry)) = self.caches.glyph_cache.pop_lru() {
                if let Some(allocated_id) = entry.allocation_id {
                    self.atlas.deallocate(allocated_id);
                    evicted_any = true;
                    freed_area =
                        freed_area.saturating_add(glyph_allocation_area(entry.width, entry.height));
                }
                if freed_area >= next_retry_area {
                    retry_allocation = self.atlas.allocate(etagere::size2(width + 1, height + 1));
                    if retry_allocation.is_some() {
                        break;
                    }
                    next_retry_area =
                        eviction_retry_threshold(needed_area, freed_area, next_retry_area);
                }
            }
            // 缓存已驱逐殆尽或释放面积未达门槛：最后再试一次分配。
            // 仍失败说明图集里还有字形缓存之外的占用或碎片化到无连续
            // 区域，此时才整图重建（分配失败与图集状态有关，不记负缓存）。
            if retry_allocation.is_none() && evicted_any {
                retry_allocation = self.atlas.allocate(etagere::size2(width + 1, height + 1));
            }
            if evicted_any {
                self.atlas_generation = self.atlas_generation.wrapping_add(1);
            }
            if let Some(retry_allocation) = retry_allocation {
                retry_allocation
            } else {
                log::warn!(
                    "ATLAS_REBUILD: atlas full ({}x{}), rebuilding with {} cached glyphs",
                    self.atlas_width,
                    self.atlas_height,
                    self.caches.glyph_cache.len(),
                );
                self.rebuild_atlas();
                self.atlas.allocate(etagere::size2(width + 1, height + 1))?
            }
        };
        let rect = allocation.rectangle;
        let allocation_id = Some(allocation.id);
        let origin_x = rect.min.x as u32;
        let origin_y = rect.min.y as u32;

        // 彩色位图的数据必须覆盖整个 placement（width*height*ATLAS_BYTES_PER_PIXEL 字节）；
        // 截断说明字体/图像数据畸形（用户可投放任意字体文件）。必须在返回 None 前回收
        // 本次分配：该条目不会进入字形缓存，没有任何驱逐路径会再回收它，区域将成为
        // 图集里的永久死区——畸形字形每次被请求都泄漏一块，图集被一点点吃满后每帧
        // 都要整张重建，正是驱逐路径注释担心的「越用越慢」故障形态。
        if matches!(image.content, swash::scale::image::Content::Color)
            && image.data.len()
                < (width as usize)
                    .saturating_mul(height as usize)
                    .saturating_mul(ATLAS_BYTES_PER_PIXEL)
        {
            self.atlas.deallocate(allocation.id);
            if let Some(count) = COLOR_DATA_TRUNCATED_LOG.record() {
                log::warn!(
                    "ATLAS_COLOR_DATA_TRUNCATED: 彩色字形 {width}x{height} 数据仅 {} 字节，已回收分配（{count} 次）",
                    image.data.len()
                );
            }
            self.caches.failed_glyphs.put((key, character), ());
            return None;
        }

        if width > 0 && height > 0 {
            merge_dirty_rect(
                &mut self.dirty_rects,
                (origin_x, origin_y, width as u32, height as u32),
            );
        }

        // 普通字形写覆盖率遮罩；彩色位图保留完整 RGBA。着色器据 GlyphInfo.is_color
        // 分别执行「前景/背景混合」与「彩色字形 alpha 合成」，不得把 RGB 压成灰度。
        let is_color = matches!(image.content, swash::scale::image::Content::Color);
        let is_mask = !is_color;
        let premultiplied_alpha = matches!(image.source, Source::ColorOutline(_));
        if width > 0
            && height > 0
            && !write_glyph_rows(
                &mut self.atlas_bitmap,
                self.atlas_width as usize,
                self.atlas_height as usize,
                origin_x as usize,
                origin_y as usize,
                width as usize,
                height as usize,
                &image.data,
                is_mask,
            )
        {
            return None;
        }

        let info = GlyphInfo {
            atlas_x: origin_x as i32,
            atlas_y: origin_y as i32,
            width,
            height,
            placement: image.placement,
            allocation_id,
            is_color,
            premultiplied_alpha,
            character,
        };

        // LRU 缓存写满时 `lru` 会自行淘汰最久未用的条目并把它交还：那条目的
        // 图集分配必须在此回收，否则分配器里留下一块永远占着的死区——图集被
        // 死区一点点吃满后，每来一个新字形都要重建整张图集（重光栅化全部缓存
        // 字形），终端表现为「越用越慢」。回收会改写该区域的像素，故代际必须
        // 推进：仍引用旧 UV 的实例缓存否则会采样到别人的像素。
        //
        // 用 `push` 而非 `put`：容量淘汰时只有 `push` 会把被淘汰的条目交还，
        // `put` 静默丢弃（它只在「键已存在」时返回旧值）。

        if let Some((_, evicted)) = self.caches.glyph_cache.push(key, info.clone())
            && let Some(evicted_allocation_id) = evicted.allocation_id
        {
            self.atlas.deallocate(evicted_allocation_id);
            self.atlas_generation = self.atlas_generation.wrapping_add(1);
        }
        self.caches.note_used_face(font_id);
        // 注意：此处不推进 atlas_generation。新分配只占用空闲区，已有 UV 不变；
        // 代际只在驱逐/重建（真正搬迁 UV）时推进，否则每帧新字形都会误杀增量实例缓存。
        Some(info)
    }

    /// COLR v1 的平台补充光栅；只接受单面字体，避免 Typeface 误选 TTC 的首面。
    #[cfg(target_os = "android")]
    fn rasterize_colr_v1(
        &self,
        font_id: fontdb::ID,
        character: char,
        raster_size: f32,
    ) -> Option<swash::scale::image::Image> {
        let face = self.font_system.db().face(font_id)?;
        if face.index != 0 {
            log::error!("COLR v1: Typeface 无法指定 TTC 面索引 {}", face.index);
            return None;
        }
        let font_path = super::font_db::face_source_path(face)?.to_str()?;
        super::colr::rasterize_colr_v1(font_path, face.index, character, raster_size)
    }

    /// 清空图集存储：重建分配器并把位图清零。
    ///
    /// 驱逐后的重建（[Self::rebuild_atlas]）与字号/字体变化后的重置（`reset_atlas`）
    /// 都要从一张空白图集重新落位字形：分配器里的旧布局与位图里的旧像素必须同时
    /// 作废。两处各写一份时，只重建分配器而忘了清位图，新字形会与旧像素叠加。
    pub(super) fn reset_atlas_storage(&mut self) {
        self.atlas = etagere::AtlasAllocator::new(etagere::size2(
            self.atlas_width as i32,
            self.atlas_height as i32,
        ));
        self.atlas_bitmap.fill(0);
    }

    /// 整理图集：把缓存字形的位图矩形从旧位图复制到新分配位置。
    ///
    /// 字体与光栅尺寸未变时重光栅化只会得到同一份像素，却要逐字形重付
    /// swash 光栅（COLR 字形还要一次平台往返）；复制矩形是纯内存搬运，
    /// 且像素逐字节不变。放不进新布局的字形直接丢弃，下次被请求时再
    /// 光栅化（同驱逐）。
    pub(super) fn rebuild_atlas(&mut self) {
        // 重入闸门：复制路径本身不再入图、不会嵌套，但闸门同时是
        // 「重建进行中」的状态位，保留原语义。
        if self.rebuilding_atlas.replace(true) {
            log::warn!("ATLAS_REBUILD: reentrant rebuild skipped");
            return;
        }
        // 迭代序即 LRU 序（最久未用在前）：落位顺序与回填顺序分开，
        // 回填必须按原 LRU 序，否则一次整理会把最久未用的字形刷成最新。
        let entries: Vec<(GlyphKey, GlyphInfo)> = self
            .caches
            .glyph_cache
            .iter()
            .map(|(&key, info)| (key, info.clone()))
            .collect();
        let mut placement_order: Vec<usize> = (0..entries.len()).collect();
        // 按尺寸降序落位：货架式分配器对顺序敏感，大字形先落位能少出碎片。
        // 旧顺序是 HashMap 迭代序，同一组字形换个顺序重建就可能放不下，
        // 于是一次「整理」反而丢掉本来常驻的字形。
        placement_order.sort_by_key(|&index| {
            let info = &entries[index].1;
            (
                std::cmp::Reverse(info.height),
                std::cmp::Reverse(info.width),
            )
        });
        let old_bitmap = std::mem::take(&mut self.atlas_bitmap);
        self.atlas = etagere::AtlasAllocator::new(etagere::size2(
            self.atlas_width as i32,
            self.atlas_height as i32,
        ));
        self.atlas_bitmap = vec![0; old_bitmap.len()];
        self.caches.glyph_cache.clear();
        // 旧脏区指向旧布局，作废；新脏区由每个复制落位的矩形登记
        // （相邻合并、上限折叠），而不是整幅图集（2048×2048×4B = 16MB 的白传）。
        self.dirty_rects.clear();
        let atlas_width = self.atlas_width as usize;
        let atlas_height = self.atlas_height as usize;
        let mut relocated: Vec<Option<GlyphInfo>> = vec![None; entries.len()];
        let mut dropped_count = 0usize;
        for index in placement_order {
            let old_info = &entries[index].1;
            if old_info.width <= 0 || old_info.height <= 0 {
                dropped_count += 1;
                continue;
            }
            let Some(allocation) = self
                .atlas
                .allocate(etagere::size2(old_info.width + 1, old_info.height + 1))
            else {
                dropped_count += 1;
                continue;
            };
            let destination_x = allocation.rectangle.min.x as usize;
            let destination_y = allocation.rectangle.min.y as usize;
            let glyph_width = old_info.width as usize;
            let glyph_height = old_info.height as usize;
            // 源矩形钳到图集内：缓存条目本应恒在界内，钳制只防畸形条目
            // 把复制带出位图（越界即 panic，渲染线程整条带走）。
            let source_x = usize::try_from(old_info.atlas_x).unwrap_or(usize::MAX);
            let source_y = usize::try_from(old_info.atlas_y).unwrap_or(usize::MAX);
            if source_x >= atlas_width || source_y >= atlas_height {
                self.atlas.deallocate(allocation.id);
                dropped_count += 1;
                continue;
            }
            let copy_width = glyph_width.min(atlas_width.saturating_sub(source_x));
            let copy_height = glyph_height.min(atlas_height.saturating_sub(source_y));
            for row in 0..copy_height {
                let source_offset =
                    ((source_y + row) * atlas_width + source_x) * ATLAS_BYTES_PER_PIXEL;
                let destination_offset =
                    ((destination_y + row) * atlas_width + destination_x) * ATLAS_BYTES_PER_PIXEL;
                let row_bytes = copy_width * ATLAS_BYTES_PER_PIXEL;
                if source_offset + row_bytes <= old_bitmap.len()
                    && destination_offset + row_bytes <= self.atlas_bitmap.len()
                {
                    self.atlas_bitmap[destination_offset..destination_offset + row_bytes]
                        .copy_from_slice(&old_bitmap[source_offset..source_offset + row_bytes]);
                }
            }
            merge_dirty_rect(
                &mut self.dirty_rects,
                (
                    destination_x as u32,
                    destination_y as u32,
                    glyph_width as u32,
                    glyph_height as u32,
                ),
            );
            relocated[index] = Some(GlyphInfo {
                atlas_x: destination_x as i32,
                atlas_y: destination_y as i32,
                allocation_id: Some(allocation.id),
                ..old_info.clone()
            });
        }
        if dropped_count > 0 {
            log::warn!(
                "ATLAS_REBUILD: {dropped_count} cached glyphs did not fit the rebuilt atlas and were dropped"
            );
        }
        for ((key, _), info) in entries.into_iter().zip(relocated) {
            if let Some(info) = info {
                self.caches.glyph_cache.put(key, info);
            }
        }
        // 与上面驱逐路径同为 wrapping_add：代际是「能否复用已缓存 UV」的闸门，
        // 判据是 `!=`。saturating_add 一旦停在 u64::MAX 就不再变化，于是上一代的
        // 代际会与它判为相等、缓存里的旧 UV 被当成仍然有效；回绕则永不与前一值相同。
        self.atlas_generation = self.atlas_generation.wrapping_add(1);
        self.rebuilding_atlas.set(false);
    }

    /// 图集代际：图集内容每次变化即推进，供增量上传门控。
    pub fn atlas_generation(&self) -> u64 {
        self.atlas_generation
    }

    /// 取走本次的脏矩形列表 `(x, y, w, h)`；无脏区时为空。
    pub fn take_dirty_rects(&mut self) -> Vec<(u32, u32, u32, u32)> {
        std::mem::take(&mut self.dirty_rects)
    }

    /// 把脏区重置为「全部已缓存字形的矩形」（下次只上传这些块）。
    ///
    /// 管线重建后 GPU 侧的图集纹理是新建的空纹理，CPU 侧的字形像素却还在：此时
    /// 必须把这些像素重新传上去，否则终端只剩背景、无文字。按整幅图集上传是
    /// 2048×2048×4B = 16MB，而实际用到的字形通常只占图集的一小块（ASCII 一百来个
    /// 字形约几十 KB）。逐字形登记、相邻合并、超上限折叠为包围盒，
    /// 不把字形之间的空地一并传上去。
    ///
    /// 返回是否需要上传：无缓存字形时图集本来就是空的，没有像素可传。
    pub fn reset_dirty_rect_to_cached_glyphs(&mut self) -> bool {
        self.dirty_rects.clear();
        for (_, info) in &self.caches.glyph_cache {
            if info.width <= 0 || info.height <= 0 {
                continue;
            }
            let (Ok(atlas_x), Ok(atlas_y)) =
                (u32::try_from(info.atlas_x), u32::try_from(info.atlas_y))
            else {
                continue;
            };
            merge_dirty_rect(
                &mut self.dirty_rects,
                (atlas_x, atlas_y, info.width as u32, info.height as u32),
            );
        }
        !self.dirty_rects.is_empty()
    }

    /// 字形缓存条目数。
    pub fn cache_length(&self) -> usize {
        self.caches.glyph_cache.len()
    }

    /// 图集位图（RGBA8 覆盖率）。
    pub fn atlas_bitmap(&self) -> &[u8] {
        &self.atlas_bitmap
    }

    /// 图集尺寸（宽, 高）。
    pub fn atlas_dimensions(&self) -> (u32, u32) {
        (self.atlas_width, self.atlas_height)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_DIRTY_RECTS, eviction_retry_threshold, glyph_allocation_area, merge_dirty_rect,
        write_glyph_rows,
    };

    /// 相隔一像素间隙的字形矩形合并为一，远距矩形各自保留：
    /// 单包围盒会把两者之间的整片图集白传上去。
    #[test]
    fn dirty_rects_merge_only_when_touching() {
        let mut rects = Vec::new();
        merge_dirty_rect(&mut rects, (0, 0, 10, 20));
        merge_dirty_rect(&mut rects, (11, 0, 10, 20));
        assert_eq!(rects, vec![(0, 0, 21, 20)], "一像素间隙须合并");
        merge_dirty_rect(&mut rects, (1000, 1000, 10, 20));
        assert_eq!(rects.len(), 2, "远距矩形不得并入包围盒");
        // 桥接矩形同时相触两者时三者并为一。
        merge_dirty_rect(&mut rects, (22, 0, 977, 20));
        assert_eq!(rects, vec![(1000, 1000, 10, 20), (0, 0, 999, 20)]);
    }

    /// 矩形数达上限后折叠为单个包围盒，`write_texture` 次数有界。
    #[test]
    fn dirty_rects_collapse_at_the_cap() {
        let mut rects = Vec::new();
        for index in 0..MAX_DIRTY_RECTS as u32 {
            merge_dirty_rect(&mut rects, (index * 100, 0, 10, 10));
        }
        assert_eq!(rects.len(), MAX_DIRTY_RECTS);
        merge_dirty_rect(&mut rects, (100_000, 500, 10, 10));
        assert_eq!(rects.len(), 1, "超上限须折叠为包围盒");
        let (origin_x, origin_y, width, height) = rects[0];
        assert_eq!((origin_x, origin_y), (0, 0));
        assert!(width >= 100_010 && height >= 510, "包围盒须覆盖全部矩形");
    }

    /// 面积含一像素间隙：驱逐记账必须与实际分配尺寸（width+1 × height+1）一致，
    /// 否则释放面积系统性少算，门槛永远差一截。
    #[test]
    fn allocation_area_includes_the_one_pixel_gap() {
        assert_eq!(glyph_allocation_area(10, 20), 11 * 21);
        assert_eq!(glyph_allocation_area(0, 0), 1);
    }

    /// 重试门槛倍增且每轮至少再释放一份所需面积：碎片化时不逐个重试，
    /// 驱逐总量也不无界膨胀。
    #[test]
    fn retry_threshold_doubles_and_advances_by_needed_area() {
        // 所需 100：门槛依次 100 → 200 → 400。
        assert_eq!(eviction_retry_threshold(100, 100, 100), 200);
        assert_eq!(eviction_retry_threshold(100, 200, 200), 400);
        // 一次释放远超门槛时，下一门槛至少是已释放加所需，不得原地重试。
        assert_eq!(eviction_retry_threshold(100, 350, 100), 450);
    }

    /// 彩色字形整行拷贝：行间留白（图集宽于字形）不得被源数据串行污染。
    #[test]
    fn color_glyph_rows_copy_without_row_bleed() {
        // 图集 4x2，字形 2x2 落在 (1,0)。
        let mut bitmap = vec![0u8; 4 * 2 * 4];
        let data: Vec<u8> = (1..=16).collect();
        assert!(write_glyph_rows(
            &mut bitmap,
            4,
            2,
            1,
            0,
            2,
            2,
            &data,
            false
        ));
        assert_eq!(&bitmap[4..12], &data[0..8]);
        assert_eq!(&bitmap[20..28], &data[8..16]);
        assert!(bitmap[0..4].iter().all(|&byte| byte == 0));
        assert!(bitmap[12..20].iter().all(|&byte| byte == 0));
    }

    /// 遮罩字形每像素展开为四通道同值；源数据不足的像素按 0 写。
    #[test]
    fn mask_glyph_rows_expand_coverage_and_pad_short_data() {
        let mut bitmap = vec![9u8; 2 * 2 * 4];
        assert!(write_glyph_rows(
            &mut bitmap,
            2,
            2,
            0,
            0,
            2,
            2,
            &[10, 20, 30],
            true
        ));
        assert_eq!(
            bitmap,
            vec![10, 10, 10, 10, 20, 20, 20, 20, 30, 30, 30, 30, 0, 0, 0, 0]
        );
    }

    /// 超出图集右/下缘钳掉；彩色源数据截断整幅拒绝且不写半幅。
    #[test]
    fn glyph_rows_clamp_to_atlas_and_reject_truncated_color() {
        let mut bitmap = vec![0u8; 8];
        let data: Vec<u8> = (1..=24).collect();
        assert!(write_glyph_rows(
            &mut bitmap,
            2,
            1,
            1,
            0,
            3,
            2,
            &data,
            false
        ));
        assert_eq!(&bitmap[4..8], &data[0..4]);
        let mut untouched = vec![7u8; 2 * 2 * 4];
        assert!(!write_glyph_rows(
            &mut untouched,
            2,
            2,
            0,
            0,
            2,
            2,
            &data[..8],
            false
        ));
        assert!(untouched.iter().all(|&byte| byte == 7));
    }
}
