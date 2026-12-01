//! 系统 `fonts.xml` 的读取、进程级缓存与解析。

/// 系统字体声明文件。DESIGN 要求缺失或不可解析时直接崩溃，不尝试其它文件。
const FONTS_XML_PATH: &str = "/system/etc/fonts.xml";

/// AOSP 的等宽族别名：`sans-serif-monospace`/`serif-monospace`（连字符），与真机
/// fonts.xml 一致（见 `font_db` 测试里逐条摘录的片段）。
const MONOSPACE_FAMILY_NAMES: [&str; 3] = ["monospace", "sans-serif-monospace", "serif-monospace"];

/// `fonts.xml` 的族结构。
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct FontsXmlFamilies {
    /// 等宽族声明的字体文件名（按文档顺序）。
    pub(crate) monospace: Vec<String>,
    /// 语言回退块 `(lang, [(文件名, ttc_index)])`（按文档顺序）。
    pub(crate) lang_fallbacks: Vec<(String, Vec<(String, u32)>)>,
}

/// `fonts.xml` 的解析产物：一次 XML 解析得到的全部视图。
///
/// 族结构、符号层、声明文件集与别名表都从同一棵 DOM 派生：各写一份遍历时任何
/// 一处增删过滤条件都会静默分叉，而分叉只体现在真机字体缺失上。
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct FontsXmlDocument {
    /// 等宽族与语言回退块。
    pub(crate) families: FontsXmlFamilies,
    /// 符号层（既无 `name` 也无 `lang` 的族）的字体文件名。
    pub(crate) symbol_files: Vec<String>,
    /// 全部族声明的字体文件名（按文档顺序，不去重）。
    pub(crate) declared_files: Vec<String>,
    /// `(alias, filenames)` 对（按文档顺序）。
    pub(crate) aliases: Vec<(String, Vec<String>)>,
}

/// 进程级缓存的系统 `fonts.xml` 文档。
///
/// `font-selection` 规范要求「`fonts.xml` 只被读盘解析一次」。它在进程存活期间
/// 不变，而建库、区域回退补装、CJK 回退发现、字体列表四条路径都要它：每次重读
/// 都从 `/system/etc` 拉一份整份 XML 进内存并重新解析，真机一次启动即 24 次解析，
/// 日志里尽是同一条 `skip fallbackFor` 噪声。
static FONTS_XML_DOCUMENT: std::sync::OnceLock<Result<FontsXmlDocument, String>> =
    std::sync::OnceLock::new();

/// 系统 `fonts.xml` 的缓存条目：文档或失败原因。
pub(super) fn fonts_xml_document() -> Result<&'static FontsXmlDocument, &'static str> {
    FONTS_XML_DOCUMENT
        .get_or_init(resolve_fonts_xml_document)
        .as_ref()
        .map_err(String::as_str)
}

/// 系统 `fonts.xml` 的缓存文档；不可用时为 `None`（宿主无此文件）。
pub(crate) fn system_fonts_xml_document() -> Option<&'static FontsXmlDocument> {
    fonts_xml_document().ok()
}

/// 解析系统 `fonts.xml`。文件缺失、不可解析或未声明等宽族都返回错误，
/// 由调用方按 DESIGN 崩溃退出，不回退到其它文件。
fn resolve_fonts_xml_document() -> Result<FontsXmlDocument, String> {
    let content = std::fs::read_to_string(FONTS_XML_PATH)
        .map_err(|error| format!("读取 {FONTS_XML_PATH} 失败: {error}"))?;
    let document = parse_fonts_xml_document(&content);
    if document.families.monospace.is_empty() {
        return Err(format!("{FONTS_XML_PATH} 未声明等宽字体"));
    }
    log::debug!(
        "FONT_XML: monospace targets={:?}",
        document.families.monospace
    );
    Ok(document)
}

/// 解析 `fonts.xml` 原文，得到全部视图。纯函数，便于宿主测试喂入真实设备片段；
/// 无法解析的输入产出空文档。
pub(crate) fn parse_fonts_xml_document(xml: &str) -> FontsXmlDocument {
    let document = match roxmltree::Document::parse(xml) {
        Ok(document) => document,
        Err(error) => {
            log::error!("FONT_XML: 解析失败（{error}）");
            return FontsXmlDocument::default();
        }
    };
    let root = document.root_element();
    if !matches!(root.tag_name().name(), "familyset" | "fontconfig") {
        log::error!("FONT_XML: 根元素不是 familyset/fontconfig");
        return FontsXmlDocument::default();
    }

    let mut families = FontsXmlFamilies::default();
    let mut symbol_files: Vec<String> = Vec::new();
    let mut declared_files: Vec<String> = Vec::new();
    let mut aliases: Vec<(String, Vec<String>)> = Vec::new();
    let mut skipped_fallback_fonts = 0usize;
    let mut skipped_chains: Vec<String> = Vec::new();

    for family in fonts_xml_families_of(&document) {
        let name = family.attribute("name");
        let lang = family.attribute("lang");
        let files = family_font_files(family);
        let (candidates, family_chains) = family_candidate_fonts(family);
        skipped_fallback_fonts += family_chains.len();
        for chain in family_chains {
            if !skipped_chains.contains(&chain) {
                skipped_chains.push(chain);
            }
        }

        // 符号层：既无 `name` 也无 `lang` 的族。实测 emulator（API 35）的
        // `NotoSansSymbols-Regular-Subsetted.ttf` 正声明在这里。
        if name.is_none() && lang.is_none() && !files.is_empty() && symbol_files.is_empty() {
            symbol_files.clone_from(&files);
        }
        declared_files.extend(files.iter().cloned());
        if let Some(alias) = name.map(str::trim).filter(|alias| !alias.is_empty())
            && !files.is_empty()
        {
            aliases.push((alias.to_string(), files.clone()));
        }

        if candidates.is_empty() {
            continue;
        }
        if let Some(name) = name {
            if MONOSPACE_FAMILY_NAMES.contains(&name) {
                families
                    .monospace
                    .extend(candidates.into_iter().map(|(filename, _)| filename));
            }
        } else if let Some(lang) = lang {
            families.lang_fallbacks.push((lang.to_string(), candidates));
        }
    }

    // 被跳过的 `fallbackFor` 字体按链汇总成一行：逐个打印时真机一次启动就是
    // 十几行同形噪声，把真正的诊断挤出可读范围。
    if skipped_fallback_fonts > 0 {
        log::debug!(
            "FONT_XML: 跳过 {skipped_fallback_fonts} 个 fallbackFor 字体（回退链：{}）",
            skipped_chains.join(", ")
        );
    }

    FontsXmlDocument {
        families,
        symbol_files,
        declared_files,
        aliases,
    }
}

/// 一个 `<family>` 下参与终端主链的字体条目 `(文件名, ttc_index)`，以及被跳过的
/// `fallbackFor` 字体所属的回退链。
///
/// `fallbackFor="serif"` 之类是**另一条** fallback 链专用的字体：同一族里常与正文
/// 字体同名同权重并列（如 zh-Hans 的 NotoSerifCJK-Regular.ttc）。终端主链按字体
/// 文件取面，收进来就会让 serif 面与正体竞争同一字符。
///
/// 常规字重（weight=400 或不写）排在族内最前：调用方按序取前若干个，AOSP 把
/// Thin/Light/DemiLight 排在 Regular 之前，直接按文档序取会先拿到超细字重——
/// spec 要求的却是常规字重的那个面。
fn family_candidate_fonts(family: roxmltree::Node<'_, '_>) -> (Vec<(String, u32)>, Vec<String>) {
    let mut regular = Vec::new();
    let mut others = Vec::new();
    let mut skipped_chains = Vec::new();
    for font in family
        .children()
        .filter(|node| node.is_element() && node.tag_name().name() == "font")
    {
        let Some(filename) = font.text().map(str::trim).filter(|text| !text.is_empty()) else {
            continue;
        };
        if let Some(chain) = font.attribute("fallbackFor") {
            skipped_chains.push(chain.to_string());
            continue;
        }
        let index = font
            .attribute("index")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let is_regular = font
            .attribute("weight")
            .and_then(|value| value.parse().ok())
            .unwrap_or(400)
            == 400;
        let entry = (filename.to_string(), index);
        if is_regular {
            regular.push(entry);
        } else {
            others.push(entry);
        }
    }
    // 常规字重排族内最前：把常规项插到其余字重之前。
    others.splice(0..0, regular);
    (others, skipped_chains)
}

/// `fonts.xml` 根下全部 `<family>` 元素（按文档顺序）。
///
/// 全部视图共用同一条遍历链：各写一份时任何一处增删过滤条件都会静默分叉，
/// 而分叉只体现在真机字体缺失上。
fn fonts_xml_families_of<'a, 'input>(
    document: &'a roxmltree::Document<'input>,
) -> impl Iterator<Item = roxmltree::Node<'a, 'input>> {
    document
        .root_element()
        .children()
        .filter(|node| node.is_element() && node.tag_name().name() == "family")
}

/// 一个 `<family>` 下全部非空 `<font>` 文件名（按文档顺序，不去重）。
///
/// 符号层、声明文件集与别名表共用：两处各写一份时任何一处增删过滤条件都会
/// 静默分叉，而分叉只体现在真机字体缺失上。
fn family_font_files(family: roxmltree::Node<'_, '_>) -> Vec<String> {
    family
        .children()
        .filter(|node| node.is_element() && node.tag_name().name() == "font")
        .filter_map(|font| font.text())
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
        .collect()
}

/// 平台 `fonts.xml` 的别名解析结果（与其它视图同源于进程级缓存的那份文档）。
#[cfg(target_os = "android")]
pub(crate) fn fonts_xml_aliases() -> &'static [(String, Vec<String>)] {
    system_fonts_xml_document()
        .map(|document| document.aliases.as_slice())
        .unwrap_or_default()
}

/// 系统 locale → CJK 变体标记（`sc`/`tc`/`jp`/`kr`，非 CJK 为 `None`）。
/// 区域字体只有简繁之分，故其余 `zh` 子标签（如 `zh-SG`）归简中。
pub(crate) fn locale_cjk_variant(locale: &str) -> Option<&'static str> {
    if locale.starts_with("zh-CN") || locale.starts_with("zh-Hans") {
        Some("sc")
    } else if locale.starts_with("zh-TW")
        || locale.starts_with("zh-Hant")
        || locale.starts_with("zh-HK")
    {
        Some("tc")
    } else if locale.starts_with("zh") {
        Some("sc")
    } else if locale.starts_with("ja") {
        Some("jp")
    } else if locale.starts_with("ko") {
        Some("kr")
    } else {
        None
    }
}

/// 把系统 locale 标签映射为按优先级排列的 `fonts.xml` `lang` 候选。
/// AOSP 用 `zh-Hans`/`zh-Hant`，旧版本可能用 `zh-CN`。
pub(crate) fn locale_fonts_xml_langs(locale: &str) -> &'static [&'static str] {
    match locale_cjk_variant(locale) {
        Some("sc") => &["zh-Hans", "zh-CN", "zh", "und-Hani"],
        Some("tc") => &["zh-Hant", "zh-TW", "zh-HK", "zh", "und-Hani"],
        Some("jp") => &["ja"],
        Some("kr") => &["ko"],
        // `font-selection` 规格限定区域字体取「本区域」，故非 CJK 系统语言下候选必须为空：
        // 放开会让英文系统也预装 CJK 族，违反该条。终端里出现非本区域文字即无回退，
        // 属规范现状而非缺陷——改它要先改 `font-selection` 规格（保护文件）。
        _ => &[],
    }
}
