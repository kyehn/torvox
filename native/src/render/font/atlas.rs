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

/// 图集像素内透明通道偏移。
const ATLAS_ALPHA_OFFSET: usize = 3;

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
            let glyph_width = width as u32;
            let glyph_height = height as u32;
            match &mut self.dirty_rect {
                Some((dirty_x, dirty_y, dirty_width, dirty_height)) => {
                    let combined_max_x = (*dirty_x + *dirty_width).max(origin_x + glyph_width);
                    let combined_max_y = (*dirty_y + *dirty_height).max(origin_y + glyph_height);
                    *dirty_x = (*dirty_x).min(origin_x);
                    *dirty_y = (*dirty_y).min(origin_y);
                    *dirty_width = combined_max_x - *dirty_x;
                    *dirty_height = combined_max_y - *dirty_y;
                }
                None => {
                    self.dirty_rect = Some((origin_x, origin_y, glyph_width, glyph_height));
                }
            }
        }

        // 普通字形写覆盖率遮罩；彩色位图保留完整 RGBA。着色器据 GlyphInfo.is_color
        // 分别执行「前景/背景混合」与「彩色字形 alpha 合成」，不得把 RGB 压成灰度。
        let is_color = matches!(image.content, swash::scale::image::Content::Color);
        let is_mask = !is_color;
        let premultiplied_alpha = matches!(image.source, Source::ColorOutline(_));
        let atlas_width_pixels = self.atlas_width as usize;
        let atlas_height_pixels = self.atlas_height as usize;
        for offset_y in 0..height as usize {
            let destination_y = origin_y as usize + offset_y;
            if destination_y >= atlas_height_pixels {
                break;
            }
            for offset_x in 0..width as usize {
                let destination_x = origin_x as usize + offset_x;
                if destination_x >= atlas_width_pixels {
                    break;
                }
                let destination_index =
                    (destination_y * atlas_width_pixels + destination_x) * ATLAS_BYTES_PER_PIXEL;
                let source_index = if is_mask {
                    offset_y * width as usize + offset_x
                } else {
                    (offset_y * width as usize + offset_x) * ATLAS_BYTES_PER_PIXEL
                };
                let alpha = image.data.get(source_index).copied().unwrap_or(0);
                let pixel = if is_mask {
                    [alpha, alpha, alpha, alpha]
                } else {
                    let mut pixel = [0; ATLAS_BYTES_PER_PIXEL];
                    pixel.copy_from_slice(
                        image
                            .data
                            .get(source_index..source_index + ATLAS_BYTES_PER_PIXEL)?,
                    );
                    pixel
                };
                if destination_index + ATLAS_ALPHA_OFFSET >= self.atlas_bitmap.len() {
                    continue;
                }
                self.atlas_bitmap[destination_index..destination_index + ATLAS_BYTES_PER_PIXEL]
                    .copy_from_slice(&pixel);
            }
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

    pub(super) fn rebuild_atlas(&mut self) {
        // 重入闸门：重建期间重新入图若再次分配失败，嵌套重建只会重复同样的
        // 工作并可能递归到缓存字形数那么深。跳过嵌套重建，该字形本次不放图集。
        if self.rebuilding_atlas.replace(true) {
            log::warn!("ATLAS_REBUILD: reentrant rebuild skipped");
            return;
        }
        let mut entries: Vec<(GlyphKey, GlyphInfo)> = self
            .caches
            .glyph_cache
            .iter()
            .map(|(&key, info)| (key, info.clone()))
            .collect();
        // 按尺寸降序重入：货架式分配器对顺序敏感，大字形先落位能少出碎片。
        // 旧顺序是 HashMap 迭代序，同一组字形换个顺序重建就可能放不下，
        // 于是一次「整理」反而丢掉本来常驻的字形。
        entries.sort_by_key(|(_, info)| {
            (
                std::cmp::Reverse(info.height),
                std::cmp::Reverse(info.width),
            )
        });
        self.reset_atlas_storage();
        self.caches.glyph_cache.clear();
        // 重建后逐个字形重新入图集，每次入图都登记脏区：先清掉旧脏区，让脏区正好
        // 等于重新落位的字形包围盒，而不是整幅图集（2048×2048×4B = 16MB 的白传）。
        self.dirty_rect = None;
        for (key, old_info) in &entries {
            let synthesis = GlyphSynthesis::from_bits(key.synthesis);
            self.glyph_information_from_font_with_synthesis(
                key.font_id,
                old_info.character,
                key.glyph_id,
                synthesis,
            );
        }
        // 与上面驱逐路径同为 wrapping_add：代际是「能否复用已缓存 UV」的闸门，
        // 判据是 `!=`。saturating_add 一旦停在 u64::MAX 就不再变化，于是上一代的
        // 代际会与它判为相等、缓存里的旧 UV 被当成仍然有效；回绕则永不与前一值相同。
        self.atlas_generation = self.atlas_generation.wrapping_add(1);
        // 循环里没有提前返回；panic 会中止渲染（不会带着 true 继续跑）。
        self.rebuilding_atlas.set(false);
    }

    /// 图集代际：图集内容每次变化即推进，供增量上传门控。
    pub fn atlas_generation(&self) -> u64 {
        self.atlas_generation
    }

    /// 取走本次的脏区 `(x, y, w, h)`；无脏区时为 None。
    pub fn take_dirty_rect(&mut self) -> Option<(u32, u32, u32, u32)> {
        self.dirty_rect.take()
    }

    /// 把脏区重置为「已缓存字形的包围盒」（下次只上传这一块）。
    ///
    /// 管线重建后 GPU 侧的图集纹理是新建的空纹理，CPU 侧的字形像素却还在：此时
    /// 必须把这些像素重新传上去，否则终端只剩背景、无文字。按整幅图集上传是
    /// 2048×2048×4B = 16MB，而实际用到的字形通常只占图集的一小块（ASCII 一百来个
    /// 字形约几十 KB）。故取缓存字形的包围盒，只把这块传上去。
    ///
    /// 返回是否需要上传：无缓存字形时图集本来就是空的，没有像素可传。
    pub fn reset_dirty_rect_to_cached_glyphs(&mut self) -> bool {
        let Some((min_x, min_y, width, height)) = self.cached_glyph_bounds() else {
            self.dirty_rect = None;
            return false;
        };
        self.dirty_rect = Some((min_x, min_y, width, height));
        true
    }

    /// 已缓存字形在图集内的包围盒 `(x, y, w, h)`；无缓存字形时 None。
    ///
    /// 包围盒而非逐字形上传：图集分配器把字形散落在各处，逐个上传要发很多次
    /// `write_texture`，而一次包围盒上传即可覆盖全部存活字形。
    fn cached_glyph_bounds(&self) -> Option<(u32, u32, u32, u32)> {
        let mut min_x = u32::MAX;
        let mut min_y = u32::MAX;
        let mut max_x = 0u32;
        let mut max_y = 0u32;
        let mut found = false;
        for (_, info) in &self.caches.glyph_cache {
            if info.width <= 0 || info.height <= 0 {
                continue;
            }
            let atlas_x = u32::try_from(info.atlas_x).unwrap_or(0);
            let atlas_y = u32::try_from(info.atlas_y).unwrap_or(0);
            let right = atlas_x.saturating_add(u32::try_from(info.width).unwrap_or(0));
            let bottom = atlas_y.saturating_add(u32::try_from(info.height).unwrap_or(0));
            min_x = min_x.min(atlas_x);
            min_y = min_y.min(atlas_y);
            max_x = max_x.max(right);
            max_y = max_y.max(bottom);
            found = true;
        }
        if !found {
            return None;
        }
        Some((min_x, min_y, max_x - min_x, max_y - min_y))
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
    use super::{eviction_retry_threshold, glyph_allocation_area};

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
}
