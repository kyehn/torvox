//! 字体族的选择、列举与上报。
//!
//! 与 [`super`]（管线本体：图集、光栅化、字形解析）分开的原因：这一组方法
//! 都在**冷路径**上——设置改动、字体列表打开、UI 查询——而管线的其余部分在
//! 每帧的热路径上。两者的变更节奏与关注点都不同，合在一个文件里时，调节
//! 渲染路径的人要在字体族逻辑里翻找。

use super::{CjkFallbackState, FontInfo, FontInfoActive, FontPipeline};
use crate::render::font::font_db;

/// 该面是否族内的常规面（非粗、非斜）。
///
/// 判据与 [`super::face_has_style`] 同源方向相反：那边问「这个面能不能顶替请求的
/// 粗/斜样式」，这边问「这个面能不能当不做任何样式时的基面」。两者都只看面自己的
/// 字重与倾斜，不看族内还有谁。
fn is_regular_face(face: &fontdb::FaceInfo) -> bool {
    face.weight < fontdb::Weight::BOLD && face.style == fontdb::Style::Normal
}

/// 从同一个字体文件装入的面里选出族基面，返回它在 `faces` 中的位置。
///
/// 基面是**全部无样式文本**的出字入口（`font_id` → `glyph_information`），故优先
/// 常规面：一个文件里按顺序躺着 `Bold`/`Italic`/`Regular` 时取首面，会让整屏正文
/// 直接按那个样式画——用户只是选了字体文件，并没有要求整屏加粗或倾斜。没有常规面
/// 的文件（只有 `Bold` 的变体包）仍取首个有族名的面，否则它根本选不中。
///
/// 返回位置而非面：`fontdb::ID` 在测试里造不出互异值，位置是唯一可区分的身份。
fn pick_primary_face(faces: &[&fontdb::FaceInfo]) -> Option<usize> {
    let mut first_named = None;
    for (position, face) in faces.iter().enumerate() {
        if face.families.is_empty() {
            // 无族名的面（TTC 里的无名子集）不能作基面：按族名选中时无从匹配。
            continue;
        }
        if is_regular_face(face) {
            return Some(position);
        }
        first_named.get_or_insert(position);
    }
    first_named
}

impl FontPipeline {
    /// 选定主字体。
    ///
    /// 设备上 `fonts.xml` 是唯一来源（DESIGN 字体节：不得使用任何硬编码字体名）：
    /// 缺失或无法解析由 [`font_db::resolve_system_monospace_files`] 崩溃退出；声明的等宽
    /// 字体未加载或未匹配时按 [`font_db::select_primary_face`] 的降级梯次选择，
    /// 仅当库内没有任何可用面才崩溃退出——该情形是字体文件装入失败，不是
    /// `fonts.xml` 的问题，故原因文案不得归因 `fonts.xml`。
    pub(super) fn find_monospace_font(&mut self) {
        #[cfg(test)]
        {
            self.system_monospace_resolutions += 1;
        }
        #[cfg(target_os = "android")]
        {
            // 取族内首个作匹配目标：库已装入整族，首个缺失时由下面的降级梯次接管。
            let target_filename = font_db::resolve_system_monospace_files()
                .first()
                .map_or_else(
                    || font_db::fatal("fonts.xml 等宽族解析为空（解析阶段已退出，此处不可达）"),
                    String::as_str,
                );
            match font_db::select_primary_face(self.font_system.db(), target_filename) {
                Some(face_id) => {
                    self.font_id = Some(face_id);
                    self.font_is_system_monospace = true;
                }
                None => {
                    font_db::fatal("fonts.xml 声明的字体文件无一能装入字体库（缺失、损坏或不可读）")
                }
            }
        }

        // 宿主（单元测试与基准）没有系统 fonts.xml：取 fontdb 首个「能当终端字体用」
        // 的等宽面。除等宽外还要覆盖拉丁：宿主环境里 Noto Color Emoji 之类的符号面
        // 也自称等宽（且不覆盖 CJK），按枚举顺序先撞上它就会把整条管线钉在 emoji
        // 上——单元格度量按方形 emoji 算，ASCII 只有零星十来个有字形，六个字体用例
        // 随宿主字体安装顺序时红时绿。判据用字形能力探测（charmap），不是字体名。
        // 优先选自身不覆盖 CJK 的面 —— 否则 `find_cjk_fallback_fonts` 会判定
        // 「主字体已支持 CJK」而整层跳过，单元测试就再也验证不到 CJK 回退链路。
        // 全部等宽面都覆盖 CJK 时退回首面。设备上走上面的 fonts.xml 分支，本段不编译。
        #[cfg(not(target_os = "android"))]
        {
            let font_database = self.font_system.db();
            let covers_cjk = |face_id| {
                font_db::face_covers(
                    font_database,
                    face_id,
                    font_db::cjk_coverage_probe_char(&self.system_locale),
                )
            };
            let usable_monospace = |face: &&fontdb::FaceInfo| {
                face.monospaced
                    && font_db::face_covers_latin(font_database, face.id)
                    && !covers_cjk(face.id)
            };
            // 取面口径与设备侧同源（`font_db::pick_upright_or_first`）：正体优先，
            // 否则取首个可用等宽面。fontdb 按字体目录枚举顺序给面，Liberation Mono
            // 之类把 Italic 面排在 Regular 前面，取首面会把整条管线钉在斜体基底上
            // ——`resolve_style_face` 随后判「基底面已带斜体」而不再合成，斜体整段
            // 直立，ASCII 预热又已缓存这些字形。回归用例
            // `italic_d_rasterizes_distinct_from_regular` 与
            // `first_build_leaves_pending_dirty_rect_covering_all_glyphs` 钉住该前提。
            let face = font_db::pick_upright_or_first(
                font_database.faces().filter(|face| usable_monospace(face)),
            )
            .or_else(|| {
                font_database.faces().find(|face| {
                    face.monospaced && font_db::face_covers_latin(font_database, face.id)
                })
            })
            .or_else(|| font_database.faces().find(|face| face.monospaced));

            if let Some(face) = face {
                let name = face.families.first().map_or("", |(name, _)| name);
                log::debug!("FONT_SELECT: host monospace id={:?} name='{name}'", face.id);
                self.font_id = Some(face.id);
                self.font_is_system_monospace = true;
            }
        }
    }

    /// 选定主字面；字族不在库中返回 false。
    ///
    /// `family_files` 是该族的字体文件定位串：字族不在渲染字体库中时按需装入它们。
    /// 列表由调用方解析并给出——解析要走族索引（首次构建真机实测 127ms），而管线
    /// 住在渲染状态里，它自己解析就等于在渲染状态锁内解析，渲染线程会被冻结同样
    /// 时长。宿主构建的字体库已含系统全部字体，无需装入，故传空切片。
    ///
    /// 解析结果与当前字面相同时是空操作：Kotlin 的设置应用、字体应用与会话
    /// 状态发射三条路径都会对同一字族反复调用（真机每次改字号后紧跟两次），
    /// 无条件清图集会让每次调用都整库重光栅并重探回退层。
    pub fn set_font_family(&mut self, family_name: &str, family_files: &[String]) -> bool {
        let previous = self.font_id;
        if family_name.is_empty() {
            // 已经是系统等宽面时是空操作：重复下发系统等宽字族是常态
            // （设置应用、字体应用与会话状态发射三条路径都会下发），重扫库得到的
            // 还是同一个面，重扫只会让同一条选择日志反复出现在 logcat 里。
            if !self.font_is_system_monospace {
                self.find_monospace_font();
            }
        } else {
            // 用户选文件装入的族用它记住的面：同一路径的字体文件被替换后旧面
            // 仍在库里，扫库取首个会选回旧面。
            let mut face_id = self.user_font_face(family_name);
            if face_id.is_none() {
                // 库内没有该族时按需装入：渲染侧只常驻 3 个族（见 font_db::load_font_database），
                // 设置页选中的其余族要到这里才真正加载。
                #[cfg(target_os = "android")]
                if !family_files.is_empty()
                    && Self::find_font_by_name(self.font_system.db(), family_name).is_none()
                {
                    let loaded =
                        font_db::load_family_files(self.font_system.db_mut(), family_files);
                    log::debug!("FONT_SELECT: 按需装入族 '{family_name}': {loaded}");
                }
                // 宿主构建不按需装入：字体库已含系统全部字体，族文件列表恒为空
                // （见 font_db::family_files）。
                #[cfg(not(target_os = "android"))]
                let _ = family_files;
                face_id = Self::find_font_by_name(self.font_system.db(), family_name);
            }
            let Some(id) = face_id else {
                // 用户选中的族未安装（或族名拼错）：保留当前字面并出声，否则界面显示
                // 已选中、字形却仍是旧的，只剩「设置没生效」这一个可观察事实。
                log::warn!("字体族 '{family_name}' 不在渲染字体库中，保持当前字面");
                return false;
            };
            // 解析结果只在字面真的换了时记：同一字族的重复下发是常态
            // （设置应用、字体应用与会话状态发射三条路径都会下发），逐次记
            // 「已解析为字面」只会刷屏，且每次都不带新信息。
            if previous != Some(id) {
                log::debug!("字体族 '{family_name}' 已解析为字面 {id:?}");
            }
            self.font_id = Some(id);
            self.font_is_system_monospace = false;
        }
        if self.font_id != previous {
            self.clear_identity_caches();
            self.caches.glyph_cache.clear();
            self.reset_atlas();
            self.rediscover_fallback_fonts();
        }
        self.refresh_font_metrics();
        true
    }

    /// 字族是否已在渲染字体库中：命中则选中它无需族文件。
    ///
    /// 空族名表示「系统等宽字体」，恒在库内。判定口径与 [`Self::set_font_family`]
    /// 的取面顺序一致（用户选文件装入的面优先，其次按族名扫库）：两者若分叉，
    /// 会出现「判定为常驻却选不中」。
    pub fn family_resident(&self, family_name: &str) -> bool {
        if family_name.is_empty() {
            return true;
        }
        self.user_font_face(family_name).is_some()
            || Self::find_font_by_name(self.font_system.db(), family_name).is_some()
    }

    #[cfg(test)]
    /// 当前主字体所属的族名；未选定字体时为 None。
    pub fn current_font_family_name(&self) -> Option<String> {
        let font_id = self.font_id?;
        let font_database = self.font_system.db();
        let face_info = font_database.face(font_id)?;
        let family = face_info.families.first()?;
        Some(family.0.clone())
    }

    /// 主字体族名；未选定字体时回退到系统等宽字体名。
    pub fn default_font_name(&self) -> String {
        if let Some(id) = self.font_id
            && let Some(name) = self
                .font_system
                .db()
                .face(id)
                .and_then(|family| family.families.first().map(|(name, _)| name.clone()))
        {
            return name;
        }
        self.system_monospace_name()
    }

    /// 系统库中第一个等宽字体的族名；没有等宽字体时为空串。
    pub fn system_monospace_name(&self) -> String {
        self.font_system
            .db()
            .faces()
            .find(|face| face.monospaced)
            .and_then(|face| face.families.first().map(|(name, _)| name.clone()))
            .unwrap_or_default()
    }

    /// 按优先级返回 CJK 回退族名（顺序同按 `effective_priority` 排序的
    /// `cjk_fallback_ids`），去重保留首次出现。
    ///
    /// 报**真实族名**：设置页把它当「设备上装了哪些回退字体」显示，用户按名去找，
    /// 归一化成一个并不存在的名字（如把 `Noto Sans CJK SC`/`TC`/`JP` 合成
    /// "Noto Sans CJK"）既对不上用户按名查找的结果，也与本函数 `KDoc` 承诺的
    /// 「首元素即实际渲染命中者」相悖。不按字母排序：首元素必须是渲染真正命中的族。
    pub fn cjk_fallback_names(&self) -> Vec<String> {
        let font_database = self.font_system.db();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut ordered: Vec<String> = Vec::new();
        for &id in &self.cjk_fallback_ids {
            if let Some(face) = font_database.face(id)
                && let Some((name, _)) = face.families.first()
                && seen.insert(name.to_lowercase())
            {
                ordered.push(name.clone());
            }
        }
        ordered
    }

    /// 主字体是否覆盖本 locale 的 CJK 代表字符。与回退层取舍同源，见
    /// [`Self::primary_covers_cjk_probe`]——两处若各判一次，
    /// 上报的状态可能与渲染器实际是否装了回退层相反。
    fn primary_supports_cjk(&self) -> bool {
        self.primary_covers_cjk_probe()
    }

    /// 实际供出字形的面里，除主字体与 [`Self::cjk_fallback_names`] 之外的族名。
    ///
    /// 按 [`super::super::glyph_cache::GlyphCache::used_faces`] 的首次命中顺序去重保留：
    /// 第一个供出字形的面就是渲染真正落到它上面的那个族，顺序有信息量。主字体
    /// （含其粗/斜面，同族）与已单独上报的 CJK 回退族都不在此列，避免设置页同一行
    /// 显示两遍。
    fn other_used_family_names(&self) -> Vec<String> {
        let font_database = self.font_system.db();
        let primary_family = self
            .font_id
            .and_then(|id| font_database.face(id))
            .and_then(|face| face.families.first().map(|(name, _)| name.as_str()));
        let cjk_families = self.cjk_fallback_names();
        let mut seen: std::collections::HashSet<String> = cjk_families
            .iter()
            .map(|name| name.to_lowercase())
            .collect();
        let mut ordered = Vec::new();
        for &id in &self.caches.used_faces {
            let Some(name) = font_database
                .face(id)
                .and_then(|face| face.families.first().map(|(name, _)| name.clone()))
            else {
                continue;
            };
            if primary_family.is_some_and(|primary| primary.eq_ignore_ascii_case(&name))
                || !seen.insert(name.to_lowercase())
            {
                continue;
            }
            ordered.push(name);
        }
        ordered
    }

    /// 供 UI 层（JNI）使用的结构化字体信息，仅承载数据，
    /// 显示字符串一律放在 Kotlin 资源里以便本地化。
    pub fn font_info(&self) -> FontInfo {
        let font_database = self.font_system.db();
        let active = self
            .font_id
            .and_then(|id| font_database.face(id))
            .map(|face| {
                let name = face.families.first().map_or("unknown", |(n, _)| n.as_str());
                FontInfoActive {
                    name: name.to_string(),
                    monospaced: face.monospaced,
                }
            });
        let cjk = self.cjk_fallback_names();
        let (cjk_state, cjk_families) = if !cjk.is_empty() {
            (CjkFallbackState::Fallback, cjk)
        } else if let Some(reason) = self.cjk_fallback_skip_reason {
            // 按设计不装：不是缺失，不该报「未检测到」。
            (reason.state(), Vec::new())
        } else if self.primary_supports_cjk() {
            (CjkFallbackState::SkippedPrimaryCovers, Vec::new())
        } else {
            (CjkFallbackState::None, Vec::new())
        };
        // 上报物理像素：`cell_metrics` 给的是逻辑像素，而单元四边形按
        // `cell_metrics × raster_scale` 布置（见 `pass.rs`）。两者不同尺度时，
        // 设置页按物理像素显示的「单元格」就会与实际渲染差一个密度倍数。
        let (cw, ch) = self.cell_metrics();
        let raster_scale = self.get_raster_scale();
        FontInfo {
            active,
            cjk_state,
            cjk_families,
            other_families: self.other_used_family_names(),
            cell_width_px: cw * raster_scale,
            cell_height_px: ch * raster_scale,
            font_size: self.font_size,
        }
    }

    /// 字体列表：设备上取进程级族索引，宿主构建列出库内全部等宽族。
    ///
    /// 设备上的渲染侧只常驻 3 个族（见 `new`：主字体 + 符号族 + 区域族），列表却
    /// 必须完整，故那里才触发那次全量枚举。族索引与渲染状态无关：生产路径取列表
    /// 时 MUST 在渲染状态锁外调用 `font_db::family_display_names`（首次构建
    /// 真机实测 127ms，持锁取会把渲染线程冻结同样时长）。
    pub fn list_monospace_fonts(&self) -> Vec<String> {
        #[cfg(target_os = "android")]
        {
            font_db::family_display_names()
        }
        #[cfg(not(target_os = "android"))]
        {
            let font_database = self.font_system.db();
            let mut fonts = Vec::new();
            for face in font_database.faces() {
                if !face.monospaced {
                    continue;
                }
                for (family, _) in &face.families {
                    let name = family.clone();
                    if !fonts.contains(&name) {
                        fonts.push(name);
                    }
                }
            }
            fonts.sort();
            fonts
        }
    }

    fn find_font_by_name(
        font_database: &fontdb::Database,
        family_name: &str,
    ) -> Option<fontdb::ID> {
        // 同一族跨多个文件时取面 MUST 正体优先：族文件顺序对用户投放字体是
        // `read_dir` 顺序（非字典序），Bold/Italic 排在 Regular 前面时取首面会把
        // 整屏无样式正文画成那个样式，且样式请求因「基面已带样式」不再合成。
        // 与 `pick_primary_face`（文件内取面）同一口径。
        let exact = font_database.faces().filter(|face| {
            face.families
                .iter()
                .any(|(family, _)| family.eq_ignore_ascii_case(family_name))
        });
        if let Some(face) = font_db::pick_upright_or_first(exact) {
            return Some(face.id);
        }
        // fonts.xml 别名（如 sans-serif）精确优先于模糊匹配：别名指向的
        // 文件名在已加载库中直接定位，不加载新文件，避免模糊命中错误字形。
        #[cfg(target_os = "android")]
        if let Some(id) = Self::find_font_by_alias(font_database, family_name) {
            return Some(id);
        }
        let cleaned = family_name.replace(['_', '-'], " ").trim().to_lowercase();
        // 归一后为空（名字只有分隔符或空白）时到此为止：`contains("")` 恒真，
        // 继续下去会把这个坏名字匹配到库内**任意**字族，「找不到该族」于是被
        // 报成成功，设置页显示选中的是一个用户根本没选过的字体。
        if cleaned.is_empty() {
            return None;
        }
        // 模糊匹配同样 MUST 正体优先：族内面序不可控（用户投放的族文件按
        // `read_dir` 顺序装库），首个命中不能当成答案。取到粗/斜面会让整屏无样式
        // 正文按那个样式画，且样式请求因「基面已带样式」不再合成——与精确匹配
        // 分支同一根因（见 [`Self::find_font_by_name`] 的起始注释）。
        let cleaned_nospace: String = cleaned
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect();
        if let Some(face) = font_db::pick_upright_or_first(font_database.faces().filter(|face| {
            face.families.iter().any(|(family, _)| {
                let fam_lower = family.to_lowercase();
                fam_lower == cleaned || fam_lower.contains(&cleaned)
            })
        })) {
            return Some(face.id);
        }
        if let Some(face) = font_db::pick_upright_or_first(font_database.faces().filter(|face| {
            face.families.iter().any(|(family, _)| {
                family
                    .to_lowercase()
                    .chars()
                    .filter(|character| !character.is_whitespace())
                    .eq(cleaned_nospace.chars())
            })
        })) {
            return Some(face.id);
        }
        if family_name.eq_ignore_ascii_case("monospace") {
            return font_db::pick_upright_or_first(
                font_database.faces().filter(|face| face.monospaced),
            )
            .map(|face| face.id);
        }
        None
    }

    /// 经 `fonts.xml` 别名定位已加载字体：别名→文件名→库中同名源文件。
    /// 只做精确查找，不加载新文件。
    #[cfg(target_os = "android")]
    fn find_font_by_alias(
        font_database: &fontdb::Database,
        family_name: &str,
    ) -> Option<fontdb::ID> {
        for (alias, filenames) in font_db::fonts_xml_aliases() {
            if !alias.eq_ignore_ascii_case(family_name) {
                continue;
            }
            for filename in filenames {
                for face in font_database.faces() {
                    let path = match &face.source {
                        fontdb::Source::File(path) => path,
                        fontdb::Source::SharedFile(path, _) => path,
                        fontdb::Source::Binary(_) => continue,
                    };
                    if path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.eq_ignore_ascii_case(filename))
                    {
                        return Some(face.id);
                    }
                }
            }
        }
        None
    }

    /// 装入字体文件到当前字体库，返回作为族基面的那个面的族名。
    ///
    /// 该面被记住（见 `user_font_faces`）：按族名选中时用它，
    /// 而不是扫库取首个——同一路径的文件被替换后旧面仍在库里。
    ///
    /// 族名取自**有族名的**面：TTC 的首面可能没有族名（无名子集），
    /// 按首面取族名会得到空串，用户选字体时无从匹配。多个有族名的面时
    /// 取常规面（见 `pick_primary_face`）——基面是全部无样式文本的出字入口。
    pub fn load_font_file(&mut self, path: &std::path::Path) -> Option<String> {
        let font_database = self.font_system.db_mut();
        let source = fontdb::Source::File(path.into());
        let ids = font_database.load_font_source(source);
        let loaded: Vec<&fontdb::FaceInfo> = ids
            .iter()
            .filter_map(|face_id| font_database.face(*face_id))
            .collect();
        let face = *loaded.get(pick_primary_face(&loaded)?)?;
        let family = face.families.first()?.0.clone();
        self.user_font_faces.insert(family.to_lowercase(), face.id);
        // 库里多了新面：「此码位无面能解析」的负缓存可能已不成立。负缓存会让
        // 全库扫描整条跳过（`find_glyph_anywhere`），于是刚装入的字体提供的
        // 字形永远出不来——用户装完字体看到的仍是豆腐块。负缓存与
        // `cjk_glyph_cache` 同批失效的其余三条路径（换字体 / 换 locale / 换字号）
        // 都经 `clear_identity_caches`，装入字体文件这条不经，故在此单独清。
        self.caches.unresolvable_glyphs.clear();
        // 样式面判定同样取自库内容：装入的文件可能给当前族补上真粗/斜面，而
        // 「此族无匹配面」的结论按 (face, bold, italic) 缓存且不会自然淘汰。
        self.caches.style_face_cache.clear();
        // 查表备忘记的是「这个码位由哪个面解析」：库里多了新面后同一个码位可能
        // 落到新面上，备忘里的字形不得再用。
        self.caches.glyph_memo.clear(self.atlas_generation);
        Some(family)
    }

    /// 用户选文件装入的族对应的面。
    ///
    /// 面 id 是库内序号（slotmap 键）：库被整体替换后旧 id 指向别的面或失效，
    /// 故取用前确认它仍在库里。
    fn user_font_face(&self, family_name: &str) -> Option<fontdb::ID> {
        let face_id = *self.user_font_faces.get(&family_name.to_lowercase())?;
        self.font_system
            .db()
            .face(face_id)
            .is_some()
            .then_some(face_id)
    }

    #[cfg(test)]
    /// 是否已选定可用字体。
    pub fn has_font(&self) -> bool {
        self.font_id.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::{FontPipeline, is_regular_face, pick_primary_face};

    /// 构造样本面：只提供判据用得到的字段（与 `face_has_style` 的测试同款）。
    ///
    /// `family` 为 `None` 表示 TTC 里的无名子集。
    fn face(weight: u16, style: fontdb::Style, family: Option<&str>) -> fontdb::FaceInfo {
        fontdb::FaceInfo {
            id: fontdb::ID::default(),
            source: fontdb::Source::Binary(std::sync::Arc::new(Vec::<u8>::new())),
            index: 0,
            families: family.map_or_default(|name| {
                vec![(name.to_string(), fontdb::Language::English_UnitedStates)]
            }),
            post_script_name: String::new(),
            style,
            weight: fontdb::Weight(weight),
            stretch: fontdb::Stretch::Normal,
            monospaced: true,
        }
    }

    #[test]
    fn regular_face_is_neither_bold_nor_slanted() {
        assert!(is_regular_face(&face(
            400,
            fontdb::Style::Normal,
            Some("Demo")
        )));
        assert!(is_regular_face(&face(
            300,
            fontdb::Style::Normal,
            Some("Demo")
        )));
        // 半粗（600）仍算常规：`Weight::BOLD` 是 700，与 `face_has_style` 同一阈值。
        assert!(is_regular_face(&face(
            600,
            fontdb::Style::Normal,
            Some("Demo")
        )));
        assert!(!is_regular_face(&face(
            700,
            fontdb::Style::Normal,
            Some("Demo")
        )));
        assert!(!is_regular_face(&face(
            400,
            fontdb::Style::Italic,
            Some("Demo")
        )));
        assert!(!is_regular_face(&face(
            400,
            fontdb::Style::Oblique,
            Some("Demo")
        )));
    }

    /// 文件里先躺着粗/斜面时，基面 MUST 仍取常规面。
    ///
    /// 取到粗面的表现是「用户只选了个字体文件，整屏正文变成粗体」——基面是全部
    /// 无样式文本的出字入口，它的样式就是正文的样式。
    #[test]
    fn primary_face_prefers_the_regular_face_over_a_leading_bold_one() {
        let bold = face(700, fontdb::Style::Normal, Some("Demo"));
        let italic = face(400, fontdb::Style::Italic, Some("Demo"));
        let regular = face(400, fontdb::Style::Normal, Some("Demo"));
        let faces = [&bold, &italic, &regular];
        assert_eq!(pick_primary_face(&faces), Some(2));
    }

    /// 没有常规面的文件（只有粗体的变体包）仍要能选中：退回首个有族名的面。
    #[test]
    fn primary_face_falls_back_to_the_first_named_face() {
        let bold = face(700, fontdb::Style::Normal, Some("Demo"));
        let black = face(900, fontdb::Style::Normal, Some("Demo"));
        let faces = [&bold, &black];
        assert_eq!(pick_primary_face(&faces), Some(0));
    }

    /// 无名面不能作基面：按族名选中时无从匹配，选出来的族名是空串。
    #[test]
    fn primary_face_skips_faces_without_a_family() {
        let nameless = face(400, fontdb::Style::Normal, None);
        let regular = face(400, fontdb::Style::Normal, Some("Demo"));
        let faces = [&nameless, &regular];
        assert_eq!(pick_primary_face(&faces), Some(1));
        assert_eq!(pick_primary_face(&[&nameless]), None);
    }

    /// 同一族跨多个文件、且装入顺序把粗/斜面排在前面时，按族名选中 MUST 落到正体面。
    ///
    /// 用户投放字体的族文件顺序来自 `read_dir`（非字典序）；取到粗/斜面会让整屏
    /// 无样式正文按那个样式画，且样式请求不再合成——与主字体取面同一根因。
    #[test]
    fn family_name_selection_prefers_the_regular_face() {
        let pipeline = FontPipeline::new(64, 64, 14.0);
        let source_database = pipeline.font_system.db();
        let file_of = |face: &fontdb::FaceInfo| match &face.source {
            fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _) => path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| {
                    extension.eq_ignore_ascii_case("ttf") || extension.eq_ignore_ascii_case("otf")
                })
                .then(|| path.clone()),
            fontdb::Source::Binary(_) => None,
        };
        let is_regular = |face: &fontdb::FaceInfo| {
            face.style == fontdb::Style::Normal && face.weight == fontdb::Weight::NORMAL
        };
        let mut sample = None;
        for regular in source_database.faces().filter(|face| is_regular(face)) {
            let Some((family, _)) = regular.families.first() else {
                continue;
            };
            let Some(regular_path) = file_of(regular) else {
                continue;
            };
            let styled_path = source_database
                .faces()
                .filter(|face| !is_regular(face))
                .filter(|face| face.families.iter().any(|(name, _)| name == family))
                .filter_map(file_of)
                .find(|path| *path != regular_path);
            if let Some(styled_path) = styled_path {
                sample = Some((family.clone(), regular_path, styled_path));
                break;
            }
        }
        let Some((family, regular_path, styled_path)) = sample else {
            panic!("开发环境固定了系统字体集，其中必有同族的正体与粗/斜面文件");
        };
        // 先装粗/斜面再装正体：库内面序就是「坏顺序」，正是用户投放族可能出现的顺序。
        let mut database = fontdb::Database::new();
        database
            .load_font_file(&styled_path)
            .expect("系统字体可装入");
        database
            .load_font_file(&regular_path)
            .expect("系统字体可装入");
        let selected =
            FontPipeline::find_font_by_name(&database, &family).expect("刚装入的族必须能按名选中");
        let face = database.face(selected).expect("选中的面在库内");
        assert!(
            is_regular(face),
            "族 {family} 的基面必须是正体面，实际 weight={:?} style={:?}",
            face.weight,
            face.style
        );
        // 归一化模糊匹配是另一条分支（精确族名不命中时才走到）：查询串把分隔符
        // 换掉即触发。库内面序同样是「粗/斜在前」，模糊分支若取首个命中，结果
        // 仍是粗/斜面——上面钉住的缺陷只是换了个入口。
        if family.contains(' ') {
            let normalized_query = family.replace(' ', "_");
            let selected = FontPipeline::find_font_by_name(&database, &normalized_query)
                .expect("分隔符归一后的族名必须仍能选中该族");
            let face = database.face(selected).expect("选中的面在库内");
            assert!(
                is_regular(face),
                "族 {family} 的模糊匹配基面必须是正体面，实际 weight={:?} style={:?}",
                face.weight,
                face.style
            );
        }
    }

    /// 只有分隔符/空白的族名 MUST NOT 匹配到任何面。
    ///
    /// 归一化后它是空串，而 `contains("")` 恒真：不加这道闸，`set_font_family("-")`
    /// 会把库内首个面当成命中并返回成功，设置页据此显示一个用户没选过的字体。
    #[test]
    fn separator_only_family_name_matches_nothing() {
        let pipeline = FontPipeline::new(512, 512, 14.0);
        let font_database = pipeline.font_system.db();
        assert!(
            font_database.faces().next().is_some(),
            "环境须装有字体，否则本用例没有判别力"
        );
        for name in ["-", "_", " ", "--__"] {
            assert_eq!(
                FontPipeline::find_font_by_name(font_database, name),
                None,
                "族名 {name:?} 归一后为空，不得匹配到任何面"
            );
        }
    }
}
