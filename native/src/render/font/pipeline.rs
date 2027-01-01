//! FontPipeline：字体加载、字形光栅化与图集管理。

use cosmic_text::FontSystem;
#[cfg(target_os = "android")]
use unicode_properties::UnicodeEmoji;

use super::{
    ASCII_UPPER_BOUND, ATLAS_BYTES_PER_PIXEL, CJK_IDEOGRAPHIC_START, GlyphInfo, GlyphKey,
    GlyphSynthesis, NERD_FONT_PRIVATE_USE_END, NERD_FONT_PRIVATE_USE_START,
};

mod families;

/// 叠加字形（字素簇延续部分）绘制在基础单元四边形之上的位置与配色。
/// 整个 `FontInfo` 系列仅承载数据，全部显示格式由 Kotlin 的字符串资源完成。
pub(crate) struct OverlayQuad {
    pub origin: [f32; 2],
    pub size: [f32; 2],
    pub foreground: [f32; 4],
    pub background: [f32; 4],
    pub deco: [f32; 4],
    pub flags: u32,
}

/// 字体管线的对外快照：当前生效的字体与回退状态。
pub struct FontInfo {
    /// 已选定的主字体；`None` 表示尚未选定（此时由系统等宽字体兜底）。
    pub active: Option<FontInfoActive>,
    /// CJK 回退状态：是否已找到可用回退族。
    pub cjk_state: CjkFallbackState,
    /// [`CjkFallbackState::Fallback`] 时列出的 CJK 回退族名。
    pub cjk_families: Vec<String>,
    /// 除主字体与 `cjk_families` 之外实际供出过字形的族名（符号族、区域族等）。
    pub other_families: Vec<String>,
    /// 单元格宽（像素）。
    pub cell_width_px: f32,
    /// 单元格高（像素）。
    pub cell_height_px: f32,
    /// 逻辑字号（sp，Kotlin 侧传入 setFontSizeInPlace 的值）。
    /// 设备像素 = `font_size` * `raster_scale`——`raster_scale` 本身已是「显示密度 ×
    /// 系统字体缩放」，不再另乘 density。
    pub font_size: f32,
}

/// CJK 回退状态。
///
/// 跨语言时按下表的判别序号传递（见 [`crate::android`] 的 `getFontInfo` 打包），
/// 故两侧各有一份枚举而没有互相比对的字符串字面量。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum CjkFallbackState {
    /// CJK 语言环境、主字体不覆盖该语言的代表字符，且未能解析到任何 CJK 回退族。
    None = 0,
    /// 主字体不含 CJK，已列出回退族名。
    Fallback = 1,
    /// 主字体已覆盖本 locale 的 CJK 代表字符：按设计不装语言回退族。
    SkippedPrimaryCovers = 2,
    /// 系统语言不是 CJK：按平台语义不装 `lang` 语言回退族。
    SkippedNonCjkLocale = 3,
    /// 系统语言尚未知：无从判断是否需要语言回退族。
    SkippedLocaleUnknown = 4,
}

/// CJK 回退层为何缺席。
///
/// 「按设计不装」与「装了但没找到」是两件事，设置页的提示必须分开：
/// 前者是正常状态（不该报缺失），后者才是真问题。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CjkFallbackSkipReason {
    /// 系统语言尚未知。
    LocaleUnknown,
    /// 系统语言不是 CJK：平台只为 CJK 语言声明 `lang` 回退族。
    NonCjkLocale,
    /// 主字体已覆盖本 locale 的 CJK 代表字符。
    PrimaryCovers,
}

impl CjkFallbackSkipReason {
    /// 该原因对应的上报状态。
    pub(crate) fn state(self) -> CjkFallbackState {
        match self {
            Self::LocaleUnknown => CjkFallbackState::SkippedLocaleUnknown,
            Self::NonCjkLocale => CjkFallbackState::SkippedNonCjkLocale,
            Self::PrimaryCovers => CjkFallbackState::SkippedPrimaryCovers,
        }
    }
}

#[derive(Clone, Debug)]
/// 当前生效的主字体信息。
pub struct FontInfoActive {
    /// 主字体的族名。
    pub name: String,
    /// 主字体是否等宽。
    pub monospaced: bool,
}

/// 字体管线：字体库、整形、光栅化与图集分配的单一入口。
pub struct FontPipeline {
    pub(crate) font_system: FontSystem,
    pub(crate) scaler_context: swash::scale::ScaleContext,
    pub(crate) atlas: etagere::AtlasAllocator,
    pub(crate) caches: super::glyph_cache::GlyphCache,
    pub(crate) atlas_bitmap: Vec<u8>,
    pub(crate) atlas_width: u32,
    pub(crate) atlas_height: u32,
    pub(crate) font_id: Option<fontdb::ID>,
    /// 当前主字体是否就是系统等宽面。
    ///
    /// 重复下发系统等宽字族（设置应用、字体应用与会话状态发射三条路径）是常态：
    /// 库内唯一来源的声明族重扫一次得到的是同一个面，故已是系统等宽面时
    /// 再选系统等宽面是空操作——不重扫库，也不重复记录「选中了哪个面」。
    pub(crate) font_is_system_monospace: bool,
    pub(crate) cjk_fallback_ids: Vec<fontdb::ID>,
    /// CJK 回退层按设计缺席的原因；`None` 表示「不是按设计缺席」——
    /// 要么已装上回退族，要么确实找不到（那是真问题，由状态 `None` 上报）。
    pub(crate) cjk_fallback_skip_reason: Option<CjkFallbackSkipReason>,
    pub(crate) font_size: f32,
    /// 主字体单元格度量缓存。`fontdb::with_face_data` 每次都会重新 mmap 字体文件，
    /// 而渲染循环每帧要读多次；缓存后只在字体族或字号变化时重算。
    pub(crate) cell_width: f32,
    pub(crate) cell_height: f32,
    /// 基线上伸/下伸像素高度缓存：与单元格度量同源（同一面、同一份字体表），
    /// 同样只在字体族或字号变化时重算。字形定位每条脏带都要读上伸部。
    pub(crate) ascent_px: f32,
    pub(crate) descent_px: f32,
    pub(crate) raster_scale: f32,
    pub(crate) atlas_generation: u64,
    /// 回退层代际：cjk/symbol/nerd/emoji 任一层重发现即递增。
    /// 整形缓存键携带此代际，回退字体变化时旧整形结果自动失配，
    /// 不依赖显式清缓存（清缓存只处理字号/字体/尺寸维度）。
    pub(crate) fallback_generation: u64,
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub(crate) emoji_faces_checked: bool,
    /// 待上传的图集脏矩形 `(x, y, w, h)` 列表：相邻矩形在登记时合并，
    /// 上限见 `font::atlas` 的合并逻辑。单包围盒会把相距很远的两个新字形
    /// 之间的整片图集一并上传。
    pub(crate) dirty_rects: Vec<(u32, u32, u32, u32)>,
    system_locale: String,
    pub(crate) shaping_buffer: Option<cosmic_text::Buffer>,
    /// 族名（小写）→ 用户选文件装入并选中的面。
    ///
    /// fontdb 的库只增不删：同一路径的字体文件被替换后旧面仍留在库里，
    /// 按族名扫库取首个会选回旧面（用户看到「换了字体却不生效」）。
    pub(crate) user_font_faces: std::collections::HashMap<String, fontdb::ID>,
    /// 全库扫描次数（仅测试用）：`find_glyph_anywhere` 要遍历库里每个面并逐个
    /// `with_face_data` 重建 charmap，是毫秒级开销。回归钉要能「数」它，
    /// 否则只能断言缓存里有某个键——那只证明「记了」，证不了「没重扫」。
    #[cfg(test)]
    pub(crate) scan_count: u64,
    /// 系统等宽面解析次数（仅测试用）：解析要扫库并记录选中了哪个面，
    /// 重复下发同一字族时不得再解析——否则 logcat 里同一条选择日志反复出现。
    #[cfg(test)]
    pub(crate) system_monospace_resolutions: u64,
    /// 度量路径的开面次数（仅测试用）：读格宽/行高/上伸/下伸必须命中缓存，
    /// 不得逐次重入 `fontdb::with_face_data` 重新解析字体表。
    #[cfg(test)]
    pub(crate) metric_face_opens: u64,
    /// 字形 LRU 查表次数（仅测试用）：查表备忘要把一屏的查表次数从「单元数」
    /// 降到「不同字形数」，回归钉要能「数」它。
    #[cfg(test)]
    pub(crate) glyph_cache_lookups: u64,
    /// 图集重建是否正在进行。
    ///
    /// 重建要逐个把缓存字形重新入图，入图又可能分配失败再次请求重建：没有闸门时
    /// 就会递归，深度可达缓存字形数（栈溢出）。重入的那次直接跳过，该字形本次
    /// 不放图集，下次请求时再试。
    pub(crate) rebuilding_atlas: std::cell::Cell<bool>,
}

/// 字形位图在单元格内的竖向定位：返回 `(bearing_y, raw_bearing_y)`。
///
/// 两处消费必须逐字段一致：主字形路径（`cell_builder` 的 `append_row_instances`）与
/// 叠加层（本文件的 `shaped_overlay_instance`）各自算一遍，分叉会让组合记号/ZWJ 表情
/// 与它的基字形错开——而这类偏移没有任何既有用例覆盖（整形的用例断言的是 advance，
/// 不是 bearing）。故收成一处，由两边各自调用。
///
/// - `bearing_y`：常规取「基线减放置顶部」；位图高于单元格时退化为竖向居中。
///   CJK 回退面常出现 `placement.top > ascent`，此时 `bearing_y` 为负，正是设计意图。
/// - `raw_bearing_y`：未作居中回退的原值。Bar/Underline 光标标记靠它对齐字形盒顶边。
///
/// 单位统一为物理像素：`glyph_h_px` 已含光栅缩放，`ascent_px * raster_scale` 同。
pub(crate) fn glyph_bearing_y(
    ascent_px: f32,
    raster_scale: f32,
    placement_top: f32,
    glyph_h_px: f32,
    cell_h_px: f32,
) -> (f32, f32) {
    let raw_bearing_y = ascent_px * raster_scale - placement_top;
    let bearing_y = if glyph_h_px > cell_h_px {
        (cell_h_px - glyph_h_px) / 2.0
    } else {
        raw_bearing_y
    };
    (bearing_y, raw_bearing_y)
}

/// 回归钉：bearing 判定的两条分支与 raw 值须各自正确。
///
/// 主字形路径与叠加层都调它：错一分，组合记号/ZWJ 表情会与基字形错开，
/// 而整形的用例断言的是 advance 不是 bearing，故此处显式钉住三个性质——
/// ① 位图不高于单元格时用基线减 top；② 高于单元格时退化为居中（可为负）；
/// ③ raw 值永不做居中回退（Bar/Underline 光标标记靠它对齐字形盒顶边）。
#[test]
fn glyph_bearing_y_matches_the_centering_fallback_contract() {
    // ① 常规：ascent 14px、scale 1、top 3 → 11。
    assert_eq!(glyph_bearing_y(14.0, 1.0, 3.0, 10.0, 20.0).0, 11.0);
    // ② 高于单元格：以 30px 高的位图进 20px 单元格 → (20-30)/2 = -5。
    let (bearing, raw) = glyph_bearing_y(14.0, 1.0, 3.0, 30.0, 20.0);
    assert_eq!(
        (bearing, raw),
        (-5.0, 11.0),
        "居中回退须与 raw 值分道：方块光标要的是 raw"
    );
    // ③ CJK 回退面 top > ascent：raw 为负，仍不触发居中（位图不高于单元）。
    let (cjk_bearing, cjk_raw) = glyph_bearing_y(14.0, 1.0, 20.0, 12.0, 20.0);
    assert_eq!((cjk_bearing, cjk_raw), (-6.0, -6.0));
}

impl FontPipeline {
    /// 新建字体管线：按给定图集尺寸与逻辑字号初始化。
    #[must_use]
    pub fn new(atlas_width: i32, atlas_height: i32, font_size: f32) -> Self {
        // 渲染侧只常驻 3 个族（fonts.xml 等宽主字体 + 一个符号族 + 一个区域族），
        // 用户投放字体选中时按需装入（见 font_db::load_font_database）。
        #[cfg(target_os = "android")]
        let font_database = super::font_db::load_font_database();

        #[cfg(not(target_os = "android"))]
        let font_database = {
            let mut font_database = fontdb::Database::new();
            font_database.load_system_fonts();
            font_database
        };

        Self::with_database(
            atlas_width,
            atlas_height,
            font_size,
            font_database,
            super::glyph_cache::GlyphCache::new(),
        )
    }

    /// 以给定字体库与缓存构造管线。
    ///
    /// 生产路径用系统字体集（见 [`FontPipeline::new`]）；测试用隔离字体库——
    /// 宿主字体集随机器变化，「族内有没有斜面」这类前提断言会时真时假。
    /// 缓存也由调用方给出：字形缓存的淘汰路径要覆盖时，测试需要把容量调小。
    pub(super) fn with_database(
        atlas_width: i32,
        atlas_height: i32,
        font_size: f32,
        font_database: fontdb::Database,
        caches: super::glyph_cache::GlyphCache,
    ) -> Self {
        let font_system = FontSystem::new_with_locale_and_db(String::new(), font_database);

        let scaler_context = swash::scale::ScaleContext::new();
        let atlas = etagere::AtlasAllocator::new(etagere::size2(atlas_width, atlas_height));
        let atlas_bitmap = vec![0u8; (atlas_width * atlas_height * 4) as usize];

        let mut pipeline = Self {
            font_system,
            scaler_context,
            atlas,
            caches,
            atlas_bitmap,
            atlas_width: atlas_width as u32,
            atlas_height: atlas_height as u32,
            font_id: None,
            font_is_system_monospace: false,
            cjk_fallback_ids: Vec::new(),
            cjk_fallback_skip_reason: None,
            font_size,
            cell_width: 0.0,
            cell_height: 0.0,
            ascent_px: 0.0,
            descent_px: 0.0,
            atlas_generation: 0,
            fallback_generation: 0,
            emoji_faces_checked: false,
            dirty_rects: Vec::new(),
            system_locale: String::new(),
            shaping_buffer: None,
            raster_scale: 1.0,
            user_font_faces: std::collections::HashMap::new(),
            #[cfg(test)]
            scan_count: 0,
            #[cfg(test)]
            system_monospace_resolutions: 0,
            #[cfg(test)]
            metric_face_opens: 0,
            #[cfg(test)]
            glyph_cache_lookups: 0,
            rebuilding_atlas: std::cell::Cell::new(false),
        };

        if pipeline.font_id.is_none() {
            pipeline.find_monospace_font();
        }
        pipeline.refresh_font_metrics();
        // 初始 locale 取进程级值并走 `set_system_locale`（而不是只赋值）：重建管线
        // （`loadFontFile` / `setExtraFontPaths` 替换整条管线）与首次创建共用同一条
        // 「locale 到达」路径——区域回退族补装 + 回退层发现。少了它，重建后的管线
        // 从 "" 起步：探测字符缺失、主字体覆盖 CJK 也被报成「未检测到 CJK 备用字体」，
        // 且必须等下一次 locale 事件（`setSystemLocale`）才恢复，用户看到的是
        // 「设置页显示错误、过一会儿又对」。
        let initial_locale = Self::initial_system_locale();
        if !initial_locale.is_empty() {
            pipeline.set_system_locale(&initial_locale);
        }
        pipeline.rasterize_ascii();
        pipeline
    }

    /// 管线创建时的初始 locale：Android 取进程级值（JNI `setSystemLocale` 写入，
    /// [`super::font_db::current_locale`]），其余目标为空串（locale 由调用方显式设置）。
    fn initial_system_locale() -> String {
        #[cfg(target_os = "android")]
        {
            super::font_db::current_locale()
        }
        #[cfg(not(target_os = "android"))]
        {
            String::new()
        }
    }

    /// 重建字形图集：重置分配器、清位图、递增代次并重光栅化 ASCII。
    /// 字号、光栅缩放或字体族变化后调用。
    fn reset_atlas(&mut self) {
        self.reset_atlas_storage();
        self.atlas_generation = self.atlas_generation.wrapping_add(1);
        // 位图已清空，只有重新光栅化的字形才有像素：脏区交给 rasterize_ascii 逐个
        // 登记即可，不必整幅重传（整幅是 2048×2048×4B = 16MB）。
        self.dirty_rects.clear();
        self.rasterize_ascii();
    }

    /// 清空整形/字形标识缓存。字体族或语言变化使码位到字形号的映射失效后调用。
    pub(super) fn clear_identity_caches(&mut self) {
        self.caches.shape_cache.clear();
        self.caches.cjk_glyph_cache.clear();
        // 负缓存与 cjk_glyph_cache 同批失效：二者都依赖「当前库有哪些面」，换字体、
        // 换 locale（会补装区域回退面）、换字号都必须让「找不到」这一结论重来。
        self.caches.unresolvable_glyphs.clear();
        // 确定性光栅失败同样依赖「当前库有哪些面」：装入新面后同一字形
        // 可能出图，旧失败结论必须同批作废。
        self.caches.failed_glyphs.clear();
        // 样式面判定必须一并失效：它的值形如 `Some(face_id)` / `None`（这个族有没有
        // 粗/斜面），而 `set_system_locale` 在同一路径上经
        // `load_region_fallback_faces` **补装整个 TTC**（含全套字重与样式）。
        // 只清正缓存会让补装前算出的「无粗面」结论活过那次补装：主字体没变、
        // key 不变，LRU 也不会自然淘汰，于是 `bold=true` 一直走合成加粗而非真粗面。
        self.caches.style_face_cache.clear();
        self.caches.used_faces.clear();
        self.caches.ascii_glyph_ids = [None; ASCII_UPPER_BOUND as usize];
        // 查表备忘同样依赖「当前码位由哪个面解析」：换字体、换 locale、换字号
        // 后同一个码位可能落到别的面上，备忘里的字形不得再用。
        self.caches.glyph_memo.clear(self.atlas_generation);
    }

    /// 重新发现 CJK 回退层并重光栅化 ASCII。任何可能改变可用回退字体的
    /// 字体变更后调用。
    fn rediscover_fallback_fonts(&mut self) {
        self.fallback_generation = self.fallback_generation.wrapping_add(1);
        self.cjk_fallback_ids.clear();
        let system_locale = self.system_locale.clone();
        self.find_cjk_fallback_fonts(&system_locale);
    }

    /// 当前系统 locale（CJK 判定按它分片，见 `cjk_probe_char`）。
    pub(crate) fn system_locale(&self) -> &str {
        &self.system_locale
    }

    /// 设置系统区域（locale）：决定 CJK 回退链的优先级。
    ///
    /// 变更会清空身份缓存并推进回退代际，否则整形缓存会继续按旧回退 span 摆字。
    pub fn set_system_locale(&mut self, locale: &str) {
        self.clear_identity_caches();
        self.system_locale = locale.to_string();
        self.cjk_fallback_ids.clear();
        // 回退层变化必须推进代际，否则整形缓存按旧回退 span 摆字
        //（中文字形错位/用了错误 locale 变体）。
        self.fallback_generation = self.fallback_generation.wrapping_add(1);
        // 区域回退族在 locale 到达后补装：字体库在管线创建时已定型，而 spawn 前的
        // locale 调用被 `Bridge.onSession` 的 `sessionId == 0` 守卫丢弃，重建整个
        // 库又会因 `fontdb::ID` 重排而废掉主字体，故只增补缺失的面。
        #[cfg(target_os = "android")]
        super::font_db::load_region_fallback_faces(self.font_system.db_mut(), locale);
        self.find_cjk_fallback_fonts(&self.system_locale.clone());
    }

    /// 就地改字号并重建图集：返回新的单元格宽高。
    ///
    /// 字号变化会让旧的光栅尺寸与字形 id 失效，故一并清缓存。
    pub fn set_font_size_in_place(&mut self, new_size: f32) -> (f32, f32) {
        self.font_size = new_size;
        // 字形身份缓存必须同步失效：ascii_glyph_ids 存的是旧尺寸光栅化
        // 前解析的字形 id，若不清零，d 等字符会命中旧 id 对应的错误位图
        //（“d 在某些区域像 a”类字形混淆）。glyph_cache 以 (font, gid,
        // 尺寸) 为键，清 glyph_cache 不清 ascii 表仍会查到脏 id。
        self.clear_identity_caches();
        self.caches.glyph_cache.clear();
        self.reset_atlas();
        self.refresh_font_metrics();
        let (cw, ch) = self.cell_metrics();
        log::debug!("FONT_SIZE_IN_PLACE: size={new_size} cell={cw:.1}x{ch:.1}");
        (cw, ch)
    }

    /// 设置光栅缩放（显示密度 × 系统字体缩放）：非有限或非正值回退为 1.0。
    pub fn set_raster_scale(&mut self, scale: f32) {
        let scale = if scale > 0.0 && scale.is_finite() {
            scale
        } else {
            1.0
        };
        if (scale - self.raster_scale).abs() < 1e-3 {
            return;
        }
        self.raster_scale = scale;
        self.caches.shape_cache.clear();
        self.caches.glyph_cache.clear();
        // 负缓存的成立条件是「当前光栅尺寸下全库扫描描得出图」，故与光栅尺寸同批失效。
        self.caches.unresolvable_glyphs.clear();
        self.caches.failed_glyphs.clear();
        self.reset_atlas();
        log::debug!("RASTER_SCALE: scale={scale:.3}");
    }

    /// 当前光栅缩放，至少为 `f32::EPSILON`（避免下游除零）。
    pub fn get_raster_scale(&self) -> f32 {
        self.raster_scale.max(f32::EPSILON)
    }

    /// 为字素簇延续码位（组合标记、emoji ZWJ 组件等）构造叠加四边形。
    /// 叠加与基础实例共享原点、尺寸与配色，UV 与基线偏移同样取自字形度量，
    /// 区别只在于叠加永远前进 0 个单元格。
    pub(crate) fn overlay_glyph_instance(
        &mut self,
        codepoint: u32,
        quad: super::OverlayQuad,
        cell_height: f32,
    ) -> Option<crate::render::CellInstance> {
        let mark_character = char::from_u32(codepoint)?;
        let info = self.glyph_information(mark_character)?;
        Some(self.shaped_overlay_instance(&info, quad, cell_height))
    }

    /// 由字形信息算出发射遍直接可用的记录（UV 已按图集尺寸归一化）。
    ///
    /// 图集尺寸由管线自身持有（UV 归一化的唯一权威），故归一化只在此处发生：
    /// 逐单元现算 UV 要四次浮点除法，而同一字形在一屏里出现几十次。
    pub(crate) fn glyph_draw(&self, info: &super::GlyphInfo) -> super::GlyphDraw {
        let (atlas_offset, atlas_size, bearing_x) =
            info.atlas_uv(self.atlas_width as f32, self.atlas_height as f32);
        super::GlyphDraw {
            atlas_offset,
            atlas_size,
            bearing_x,
            placement_top: info.placement.top as f32,
            width_px: info.width as f32,
            height_px: info.height as f32,
            is_color: info.is_color,
            premultiplied_alpha: info.premultiplied_alpha,
        }
    }

    /// 由已光栅化的整形字形构造叠加四边形（簇整形路径）：计算同上，
    /// 另需调用方事先把整形器位置烘进四边形原点。
    pub(crate) fn shaped_overlay_instance(
        &self,
        info: &super::GlyphInfo,
        quad: super::OverlayQuad,
        cell_height: f32,
    ) -> crate::render::CellInstance {
        let raster_scale = self.raster_scale;
        let ascent_pixels = self.ascent_pixels();
        let draw = self.glyph_draw(info);
        // 物理像素对物理像素：与主字形路径共用同一个判定（height 已含光栅缩放）。
        // 叠加层只需要 bearing_y；raw 值方块光标才用，故显式忽略。
        let (bearing_y, _) = glyph_bearing_y(
            ascent_pixels,
            raster_scale,
            draw.placement_top,
            draw.height_px,
            cell_height,
        );
        crate::render::CellInstance {
            quad_origin: quad.origin,
            atlas_offset: draw.atlas_offset,
            atlas_size: draw.atlas_size,
            foreground: crate::render::pack_color(quad.foreground),
            background: crate::render::pack_color(quad.background),
            underline_color: crate::render::pack_color(quad.deco),
            quad_size: quad.size,
            // 叠加层只画墨迹：铺格底色或重复画装饰线会盖住主体字形。
            flags: quad.flags | draw.instance_flags() | crate::render::INSTANCE_INK_ONLY,
            bearing: [draw.bearing_x, bearing_y],
        }
    }

    /// 字形位图超出单元格左右边界时的溢出四边形：只画墨迹，不铺底色。
    ///
    /// 合成粗体/斜体、带负左边距的字形都可能越出单元格。溢出部分落在邻格里：
    /// 铺本格的底色会把邻格染花，被本格几何裁掉则墨迹缺笔（实测合成粗体右侧、
    /// 斜体与负左边距字形左侧被裁）。故溢出部分按左右各拆成只画墨迹的四边形，
    /// 由调用方排在本行其余实例之后绘制。
    pub(crate) fn glyph_overflow_instances(
        &self,
        instance: &crate::render::CellInstance,
        out: &mut Vec<crate::render::CellInstance>,
    ) {
        if instance.atlas_size[0] <= 0.0 || instance.atlas_size[1] <= 0.0 {
            return;
        }
        // 位图宽度（物理像素）：UV 尺寸乘图集像素宽。
        let bitmap_width = instance.atlas_size[0] * self.atlas_width as f32;
        let cell_left = instance.quad_origin[0];
        let cell_right = cell_left + instance.quad_size[0];
        let bitmap_left = cell_left + instance.bearing[0];
        let bitmap_right = bitmap_left + bitmap_width;
        let ink_flags = instance.flags | crate::render::INSTANCE_INK_ONLY;
        if bitmap_left < cell_left {
            out.push(crate::render::CellInstance {
                quad_origin: [bitmap_left, instance.quad_origin[1]],
                atlas_offset: instance.atlas_offset,
                atlas_size: instance.atlas_size,
                foreground: instance.foreground,
                background: 0,
                underline_color: instance.underline_color,
                quad_size: [cell_left - bitmap_left, instance.quad_size[1]],
                flags: ink_flags,
                // 溢出四边形左缘即位图左缘：横向偏移为零。
                bearing: [0.0, instance.bearing[1]],
            });
        }
        if bitmap_right > cell_right {
            out.push(crate::render::CellInstance {
                quad_origin: [cell_right, instance.quad_origin[1]],
                atlas_offset: instance.atlas_offset,
                atlas_size: instance.atlas_size,
                foreground: instance.foreground,
                background: 0,
                underline_color: instance.underline_color,
                quad_size: [bitmap_right - cell_right, instance.quad_size[1]],
                flags: ink_flags,
                // 位图的横向偏移相对溢出四边形左缘：本格左缘在其左侧一个单元宽处。
                bearing: [
                    instance.bearing[0] - instance.quad_size[0],
                    instance.bearing[1],
                ],
            });
        }
    }

    /// 当前逻辑字号（sp）。
    pub fn font_size(&self) -> f32 {
        self.font_size
    }

    /// 在缓存中查已光栅化的字形。
    pub(super) fn lookup_glyph(
        &mut self,
        font_id: fontdb::ID,
        glyph_id: u16,
        synthesis: GlyphSynthesis,
    ) -> Option<GlyphInfo> {
        // LRU 查表次数（仅测试用）：查表备忘要把一屏的查表次数从「单元数」
        // 降到「不同字形数」，回归钉要能「数」它。
        #[cfg(test)]
        {
            self.glyph_cache_lookups += 1;
        }
        let key = GlyphKey {
            font_id,
            glyph_id,
            raster_size_bits: super::raster_size_key(self.font_size * self.raster_scale),
            synthesis: synthesis.bits(),
        };
        self.caches.glyph_cache.get(&key).cloned()
    }

    /// 主字体的私用区字形是否真的出图（而不是映射到 `.notdef` 的豆腐块）。
    ///
    /// 私用区字形号非 0 不代表有真字形：不少字体把整个私用区映射到一个与
    /// `.notdef` 同形的占位字形。这里把两者光栅化后逐像素比较，相同即豆腐块——
    /// 只有真字形才值得跳过回退链的全库扫描。
    ///
    /// `.notdef` 自身无位图（宽或高为 0）时，任何能出图的私用区字形都不是豆腐块。
    fn private_use_glyph_is_real(
        &mut self,
        font_id: fontdb::ID,
        character: char,
        glyph_id: swash::GlyphId,
        synthesis: GlyphSynthesis,
    ) -> bool {
        if self
            .glyph_information_from_font_with_synthesis(font_id, character, glyph_id, synthesis)
            .is_none()
        {
            return false;
        }
        if self
            .glyph_information_from_font_with_synthesis(font_id, '\0', 0, synthesis)
            .is_none()
        {
            return true;
        }
        // 两次光栅化之间可能触发图集重建或 LRU 驱逐；坐标以最终缓存为准，
        // 任一被驱逐就退回扫描（保守：宁可多扫，不可把豆腐块当真字形）。
        let (Some(glyph), Some(notdef)) = (
            self.lookup_glyph(font_id, glyph_id, synthesis),
            self.lookup_glyph(font_id, 0, synthesis),
        ) else {
            return false;
        };
        !bitmaps_equal(
            self.atlas_bitmap(),
            self.atlas_width as usize,
            &glyph,
            &notdef,
        )
    }

    /// 取字符的字形信息：先查缓存，未命中则光栅化并入图集。
    pub fn glyph_information(&mut self, ch: char) -> Option<GlyphInfo> {
        self.glyph_information_with_synthesis(ch, GlyphSynthesis::None)
    }

    /// 取字符的发射记录，走查表备忘。
    ///
    /// 发射遍逐单元取字形，同一个字形在一屏里出现几十次：每次都走 LRU 查表
    /// （实测 ASCII 10ns、CJK 19ns）是发射段的主要成本。备忘表把一屏的
    /// 查表次数从「单元数」降到「不同字形数」，并把 UV 归一化一并做掉。
    ///
    /// 备忘按图集代际作废（驱逐与重建会搬迁字形），字面来源变化另行清空
    /// （见 [`Self::clear_identity_caches`]）。
    pub(crate) fn glyph_draw_memoized(
        &mut self,
        ch: char,
        bold: bool,
        italic: bool,
    ) -> Option<super::GlyphDraw> {
        let generation = self.atlas_generation;
        let key = super::glyph_cache::GlyphMemo::key(ch, bold, italic);
        if let Some(draw) = self.caches.glyph_memo.get(generation, key) {
            return Some(draw);
        }
        let info = self.glyph_information_styled(ch, bold, italic)?;
        let draw = self.glyph_draw(&info);
        self.caches.glyph_memo.put(generation, key, &draw);
        Some(draw)
    }

    /// 取字符的发射记录：走 LRU 查表并记入查表备忘。
    ///
    /// 预热遍用它：每帧每个不同字形刷一次 LRU 的最近使用次序——本帧工作集若被
    /// 驱逐，发射遍已建的 UV 就会失效。逐单元刷（发射遍原本的形态）在重复字形
    /// 满屏时是发射段的主要成本，故刷次序归预热遍（每帧每字形一次），
    /// 发射遍改走备忘表。
    pub(crate) fn glyph_draw_warm(
        &mut self,
        ch: char,
        bold: bool,
        italic: bool,
    ) -> Option<super::GlyphDraw> {
        let info = self.glyph_information_styled(ch, bold, italic)?;
        let draw = self.glyph_draw(&info);
        let generation = self.atlas_generation;
        let key = super::glyph_cache::GlyphMemo::key(ch, bold, italic);
        self.caches.glyph_memo.put(generation, key, &draw);
        Some(draw)
    }

    /// 在真实样式面上取字形：字形号非 0 且光栅化出非空位图才算命中，
    /// 命中即返回，不做任何合成。
    fn styled_face_glyph(&mut self, style_id: fontdb::ID, ch: char) -> Option<GlyphInfo> {
        let glyph_id = self
            .face_glyph_id(style_id, ch)
            .filter(|&glyph| glyph != 0)?;
        let info = self.glyph_information_from_font_with_synthesis(
            style_id,
            ch,
            glyph_id,
            GlyphSynthesis::None,
        )?;
        (info.width > 0 && info.height > 0).then_some(info)
    }

    /// 优先用同族的真实粗/斜体面（保持字形清晰且可微调），否则对基底面
    /// 做合成（加粗/倾斜）。
    pub fn glyph_information_styled(
        &mut self,
        ch: char,
        bold: bool,
        italic: bool,
    ) -> Option<GlyphInfo> {
        if !bold && !italic {
            return self.glyph_information(ch);
        }
        let primary_font_id = self.font_id?;

        // 同族真实粗/斜体面：命中即用，不合成。
        if let Some(style_id) = self.resolve_style_face(primary_font_id, bold, italic)
            && let Some(info) = self.styled_face_glyph(style_id, ch)
        {
            return Some(info);
        }

        // 2) 退回对基底面（或回退面）做合成。
        let synthesis = match (bold, italic) {
            (true, true) => GlyphSynthesis::BoldItalic,
            (true, false) => GlyphSynthesis::Bold,
            (false, true) => GlyphSynthesis::Italic,
            (false, false) => GlyphSynthesis::None,
        };
        self.glyph_information_with_synthesis(ch, synthesis)
    }

    /// 查找同族内符合请求字重/样式的面，结果记入 `style_face_cache`。
    ///
    /// 取面判据与「返回同一 id 即跳过合成」的契约见
    /// [`super::font_db::select_style_face`]；缓存使 fontdb 查询每个
    /// (字体, 粗, 斜) 组合至多执行一次，而非每帧每个样式单元一次。
    pub(crate) fn resolve_style_face(
        &mut self,
        base_id: fontdb::ID,
        bold: bool,
        italic: bool,
    ) -> Option<fontdb::ID> {
        let key = (base_id, bold, italic);
        if let Some(cached) = self.caches.style_face_cache.get(&key) {
            return *cached;
        }
        let result =
            super::font_db::select_style_face(self.font_system.db(), base_id, bold, italic);
        self.caches.style_face_cache.put(key, result);
        result
    }

    /// 在（可能已加样式的）面上缓存式查 charmap，把 `ch` 映射到字形号，
    /// 避免每次调用都重入 `with_face_data`。
    ///
    /// 样式面与 CJK 回退链共用此查表：两者的口径相同（某个面能否解析某个码位），
    /// 而回退链在合成运行下逐帧重走，不入缓存则每帧每字都重建一次 charmap。
    pub(super) fn face_glyph_id(
        &mut self,
        face_id: fontdb::ID,
        ch: char,
    ) -> Option<swash::GlyphId> {
        let key = (face_id, ch as u32);
        if let Some(&cached) = self.caches.face_glyph_id_cache.get(&key) {
            return Some(cached);
        }
        let gid = super::font_db::face_glyph_id(self.font_system.db(), face_id, ch)?;
        self.caches.face_glyph_id_cache.put(key, gid);
        Some(gid)
    }

    fn glyph_information_with_synthesis(
        &mut self,
        ch: char,
        synthesis: GlyphSynthesis,
    ) -> Option<GlyphInfo> {
        let primary_font_id = self.font_id?;
        let has_cjk_fallback = !self.cjk_fallback_ids.is_empty();
        let synthesized = synthesis != GlyphSynthesis::None;
        let code_point = ch as u32;

        // ── 快径：ASCII 且字形号已缓存 ──
        // 字形号 0 一律不走快径：`.notdef` 是非空的空心方框，一旦入缓存，
        // 「主字体没有这个码位」就会被快径当成已解析，整条回退链被跳过。
        if code_point < ASCII_UPPER_BOUND
            && let Some(gid) = self.caches.ascii_glyph_ids[ch as usize]
            && gid != 0
            && let Some(info) = self.lookup_glyph(primary_font_id, gid, synthesis)
        {
            return Some(info);
        }

        // ── 解析结论缓存：已解析过的码位直接用结论 ──
        // 缓存记的是「这个码位由哪个面的哪个字形解析」——**与样式无关**：粗体/斜体
        // 是对光栅化后的遮罩做的后处理，用的还是同一个字形号。故读写都不看粗斜，
        // 光栅化按当前样式现做（`glyph_information_from_font_with_synthesis`）。
        //
        // 也不看「装没装 CJK 回退层」：回退层只是解析途径之一，而这张表记的是
        // **结论**。原先把读取挂在 `has_cjk_fallback` 上，而没装回退层时（设备上
        // 「主字体已覆盖 CJK」即走这条路）全库扫描是唯一出路——扫描结论只写进
        // 这张表、却不被读，于是同一个码位每出现一次就重扫一遍全库。真机实测：
        // 同一个 U+23CE 被扫了 9 次，单帧构建因此多花 128ms。
        //
        // 字形号 0 一律不走：`.notdef` 是非空的空心方框，一旦入缓存，
        // 「主字体没有这个码位」就会被当成已解析，整条回退链被跳过。
        if let Some(&(cached_font_id, cached_glyph_id)) = self.caches.cjk_glyph_cache.get(&ch)
            && cached_glyph_id != 0
            && let Some(info) = self.glyph_information_from_font_with_synthesis(
                cached_font_id,
                ch,
                cached_glyph_id,
                synthesis,
            )
        {
            return Some(info);
        }

        // ── 解析字形号（优先缓存） ──
        // 走 [`Self::face_glyph_id`] 而非另开一张「主字体码位 → 字形号」表：两张表
        // 答的是同一个问题（这一面能否解析这一码位），分家会让「主字体换面」与
        // 「回退链」两条路径的缓存结论各自演化，且白占一份条目。
        let glyph_id = self.face_glyph_id(primary_font_id, ch)?;

        // 缓存 ASCII 字形号供后续快径命中。
        if code_point < ASCII_UPPER_BOUND {
            self.caches.ascii_glyph_ids[ch as usize] = Some(glyph_id);
        }

        // ── 进入开销较大的 CJK 处理前先查 glyph_cache ──
        // 私用区（Nerd Font）字符不走这条快径：缓存里可能是加载 Nerd Font
        // 之前主字体写入的 .notdef（豆腐块）。
        let is_nerd_private_use =
            (NERD_FONT_PRIVATE_USE_START..=NERD_FONT_PRIVATE_USE_END).contains(&code_point);
        // 字形号 0 同理不走：`.notdef` 会带着非空位图进缓存（空心方框），此后
        // 每个主字体未覆盖的码位都在这里命中它并直接返回豆腐块，CJK 回退层与
        // 全库扫描全被跳过——「先出现的未知码位」会决定后续所有未知码位的命运。
        // 这与下面两条回退支路对字形号 0 的处理是同一件事，此处只是先前漏了。
        if !is_nerd_private_use
            && glyph_id != 0
            && let Some(info) = self.lookup_glyph(primary_font_id, glyph_id, synthesis)
        {
            if !synthesized && code_point >= CJK_IDEOGRAPHIC_START {
                self.caches
                    .cjk_glyph_cache
                    .put(ch, (primary_font_id, glyph_id));
            }
            return Some(info);
        }

        // ── 私用区：主字体给出真字形时直接采用 ──────────────────────────────
        // Nerd Font 的图标都在私用区，而私用区字形号非 0 不代表不是豆腐块。
        // 与主字体的 `.notdef` 位图比较：不同即真字形，可跳过回退链与全库扫描。
        // 真机实测：一屏 yazi 图标因每出现一个新图标就扫一遍全库，多花 98ms。
        // 结论与样式无关（同一个字形号，粗斜是光栅化时的后处理），可入解析缓存。
        if is_nerd_private_use
            && glyph_id != 0
            && !self.caches.unresolvable_glyphs.contains(&ch)
            && self.private_use_glyph_is_real(primary_font_id, ch, glyph_id, synthesis)
        {
            let info = self.glyph_information_from_font_with_synthesis(
                primary_font_id,
                ch,
                glyph_id,
                synthesis,
            )?;
            self.caches
                .cjk_glyph_cache
                .put(ch, (primary_font_id, glyph_id));
            return Some(info);
        }

        // ── CJK：先查轮廓再试回退 ──
        // 合成时跳过：轮廓回退面解析的是常规字形，样式运行必须留在基底路径上，
        // 这样合成的加粗/倾斜才能作用到已光栅化的遮罩。
        if !synthesized && glyph_id != 0 && code_point >= CJK_IDEOGRAPHIC_START && has_cjk_fallback
        {
            // cached 版：scaler 构建 + Render 约 20µs/次，不缓存则每字重复探测。
            let is_outline = self.glyph_source_is_outline_cached(primary_font_id, glyph_id);
            if !is_outline && let Some(fallback_info) = self.try_cjk_outline_fallback(ch) {
                return Some(fallback_info);
            }
        }

        // ── 字形号为 0：先走 CJK 回退层，再全库扫描 ──
        // 私用区字符即使主字体映射成功也必须走链：多数字体把 PUA 映射到
        // .notdef（豆腐块），非零字形号并不代表真的有字形。
        if glyph_id == 0 || is_nerd_private_use {
            // emoji 族不属于最小常驻库；只有真正需要时才按 fonts.xml 的 und-Zsye 声明补装。
            // 新字面会让此前的整形与负缓存失效，但已落图集的字形仍可继续使用。
            #[cfg(target_os = "android")]
            if ch.is_emoji_char() && super::font_db::load_emoji_faces(self.font_system.db_mut()) {
                self.fallback_generation = self.fallback_generation.wrapping_add(1);
                self.clear_identity_caches();
            }
            // 先收集 id：链会借用 self 的字段，与循环内的 &mut self 渲染调用冲突。
            let cjk_fallback_ids: Vec<fontdb::ID> = self.cjk_fallback_ids.clone();
            for fallback_id in cjk_fallback_ids {
                // 查表走缓存：合成运行逐帧重走此链，不入缓存则每帧每字都要
                // 重入 `with_face_data` 重建 charmap（字体文件重新 mmap）。
                if let Some(fid) = self.face_glyph_id(fallback_id, ch)
                    && fid != 0
                    && let Some(result) = self.glyph_information_from_font_with_synthesis(
                        fallback_id,
                        ch,
                        fid,
                        synthesis,
                    )
                    && result.width > 0
                    && result.height > 0
                {
                    let font_database = self.font_system.db();
                    let face_name = font_database
                        .face(fallback_id)
                        .and_then(|family| family.families.first())
                        .map_or_else(|| "?".to_string(), |(name, _)| name.clone());
                    log::debug!(
                        "FALLBACK_HIT: ch=U+{:04X} layer='{}' gid={} w={} h={}",
                        ch as u32,
                        face_name,
                        fid,
                        result.width,
                        result.height,
                    );
                    // 结论与样式无关（同一个字形号，粗斜是光栅化时的后处理），
                    // 故合成运行也记：否则粗体文本里的同一个码位每帧都要重走
                    // 整条链。
                    self.caches.cjk_glyph_cache.put(ch, (fallback_id, fid));
                    return Some(result);
                }
            }
            // 链尾的全库扫描（spec d7：以全字体库扫描结束）。
            //
            // 结论必须缓存：`find_glyph_anywhere` 要遍历 fontdb 全部 face 并逐个
            // `with_face_data` 重建 charmap，代价是毫秒级；而没装 CJK 回退层时
            // （设备上「主字体已覆盖 CJK」即走这条路）全库扫描是唯一出路，不缓存
            // 就等于同一个码位每出现一次重扫一次——真机实测 U+23CE 被扫了 9 次，
            // 单帧构建因此多花 128ms。结论写进与样式无关的「解析结论缓存」
            // （见函数开头），故粗体/斜体文本同样不再重扫。
            //
            // 已知解析不出的码位直接跳过扫描：罕见汉字（设备未装对应 CJK 字体）
            // 每次脏行重建都要付一次扫描代价。跳过后照常落到下方主字体回退，由
            // .notdef 出图——与扫描失败时的可见结果完全一致，只是省掉了扫描。
            if !self.caches.unresolvable_glyphs.contains(&ch) {
                match self.find_glyph_anywhere(ch) {
                    None => {
                        // 负缓存与合成无关：`find_glyph_anywhere` 只回答「库里有没有
                        // 面能解析此码位」，与样式无关，合成运行扫不出结果时同样扫不出。
                        // 只有「全库无候选」才记负缓存——候选存在但本帧光栅化/信息
                        // 提取失败属暂时失败，记进去会让该字永久显示豆腐块。
                        self.caches.unresolvable_glyphs.put(ch, ());
                    }
                    Some((scan_id, scan_gid)) => {
                        if let Some(result) = self
                            .glyph_information_from_font_with_synthesis(
                                scan_id, ch, scan_gid, synthesis,
                            )
                            .filter(|result| result.width > 0 && result.height > 0)
                        {
                            self.caches.cjk_glyph_cache.put(ch, (scan_id, scan_gid));
                            return Some(result);
                        }
                    }
                }
            }
        }

        // ── 回退到主字体 ────────────────────────────────────────────────────
        let result = self.glyph_information_from_font_with_synthesis(
            primary_font_id,
            ch,
            glyph_id,
            synthesis,
        )?;
        // 只记真字形：字形号 0 是 .notdef（空心方框），记进去会让后续命中缓存时
        // 直接返回豆腐块，把本该由回退层/全库扫描给出的真字形顶掉。
        // 私用区同样不记：那里的主字体字形多半也是 .notdef，而私用区的正解在
        // 回退链/全库扫描那边（上面的分支已经先走过一遍）。
        if code_point >= CJK_IDEOGRAPHIC_START && glyph_id != 0 && !is_nerd_private_use {
            self.caches
                .cjk_glyph_cache
                .put(ch, (primary_font_id, glyph_id));
        }
        Some(result)
    }

    /// 按字体 id 与字形号取字形信息（供叠加层与上游字形号直查）。
    ///
    /// `character` 是字形所属簇的基础字符：COBRA v1 的平台补充光栅按码位请求，
    /// 丢掉它会让整形字形拿不到彩色光栅，图集重建后也会消失。
    pub fn glyph_information_for_glyph(
        &mut self,
        font_id: fontdb::ID,
        glyph_id: u16,
        character: char,
    ) -> Option<GlyphInfo> {
        self.glyph_information_from_font(font_id, character, glyph_id)
    }
}

/// 两张字形位图是否逐像素相同（两者位于图集内不同位置）。
///
/// 只比较 RGBA 四通道：私用区字形与 `.notdef` 的 shape 相同即视为豆腐块，
/// 位移差异由 `placement` 决定、不影响这个判断。
pub(super) fn bitmaps_equal(
    bitmap: &[u8],
    atlas_width: usize,
    first: &GlyphInfo,
    second: &GlyphInfo,
) -> bool {
    if first.width != second.width
        || first.height != second.height
        || first.width <= 0
        || first.height <= 0
    {
        return false;
    }
    let stride = atlas_width * ATLAS_BYTES_PER_PIXEL;
    for row in 0..first.height as usize {
        let first_row = (first.atlas_y as usize + row) * stride
            + first.atlas_x as usize * ATLAS_BYTES_PER_PIXEL;
        let second_row = (second.atlas_y as usize + row) * stride
            + second.atlas_x as usize * ATLAS_BYTES_PER_PIXEL;
        for column in 0..first.width as usize {
            let first_pixel = first_row + column * ATLAS_BYTES_PER_PIXEL;
            let second_pixel = second_row + column * ATLAS_BYTES_PER_PIXEL;
            let (Some(first_slice), Some(second_slice)) = (
                bitmap.get(first_pixel..first_pixel + ATLAS_BYTES_PER_PIXEL),
                bitmap.get(second_pixel..second_pixel + ATLAS_BYTES_PER_PIXEL),
            ) else {
                return false;
            };
            if first_slice != second_slice {
                return false;
            }
        }
    }
    true
}
