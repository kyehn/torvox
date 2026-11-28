//! 系统字体库的加载与解析。

/// Android 系统字体目录（扫描顺序），含 OEM 放置自定义字体的 `/odm/fonts/` 与
/// `/data/fonts/`（`ASystemFontIterator` 也会枚举这两处）。仅 Android 构建与固定该
/// 列表的宿主测试编译，避免纯宿主构建下成为死代码。
#[cfg(any(target_os = "android", test))]
pub(crate) const FONT_DIRS: &[&str] = &[
    "/system/fonts/",
    "/system/product/fonts/",
    "/system_ext/fonts/",
    "/vendor/fonts/",
    "/product/fonts/",
    "/odm/fonts/",
    "/data/fonts/",
];

/// 按序尝试的 fonts.xml 位置：部分 ROM 只提供 `fonts_fallback.xml`。宿主非测试构建下
/// 两者都不存在，`resolve_fonts_xml_document` 自然返回失败，故无需平台分支。
pub(crate) const FONTS_XML_CANDIDATES: [&str; 2] =
    ["/system/etc/fonts.xml", "/system/etc/fonts_fallback.xml"];

/// AOSP 的等宽族别名：`sans-serif-monospace`/`serif-monospace`（连字符），与真机
/// fonts.xml 一致（见本文件测试里逐条摘录的片段）。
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
fn fonts_xml_document() -> Result<&'static FontsXmlDocument, &'static str> {
    FONTS_XML_DOCUMENT
        .get_or_init(resolve_fonts_xml_document)
        .as_ref()
        .map_err(String::as_str)
}

/// 系统 `fonts.xml` 的缓存文档；不可用时为 `None`（宿主无此文件）。
pub(crate) fn system_fonts_xml_document() -> Option<&'static FontsXmlDocument> {
    fonts_xml_document().ok()
}

/// 系统 `fonts.xml` 的缓存文档：不可用时崩溃退出（DESIGN 字体节）。
#[cfg(target_os = "android")]
fn system_fonts_xml_document_or_fatal() -> &'static FontsXmlDocument {
    match fonts_xml_document() {
        Ok(document) => document,
        Err(reason) => fatal(&format!("无法从系统 fonts.xml 解析等宽字体（{reason}）")),
    }
}

/// 解析系统 `fonts.xml`：取首个可读**且声明了等宽族**的候选文件。
///
/// 候选按 [`FONTS_XML_CANDIDATES`] 顺序尝试。首个可读但未声明等宽族的文件被跳过：
/// 主字体、符号层与区域层 MUST 取自同一份文件，否则两份 fonts.xml 里的同名族会
/// 竞争同一字符（主字体来自 `fonts_fallback.xml`、区域层来自 `fonts.xml` 时最明显）。
fn resolve_fonts_xml_document() -> Result<FontsXmlDocument, String> {
    let mut last_error = String::new();
    for xml_path in FONTS_XML_CANDIDATES {
        let content = match std::fs::read_to_string(xml_path) {
            Ok(content) => content,
            Err(error) => {
                last_error = format!("读取 {xml_path} 失败: {error}");
                continue;
            }
        };
        let document = parse_fonts_xml_document(&content);
        if document.families.monospace.is_empty() {
            last_error = format!("{xml_path} 未声明等宽字体");
            continue;
        }
        log::debug!(
            "FONT_XML: monospace targets={:?}",
            document.families.monospace
        );
        return Ok(document);
    }
    Err(last_error)
}

#[cfg(target_os = "android")]
static CACHED_FONT_DB: std::sync::OnceLock<fontdb::Database> = std::sync::OnceLock::new();

/// GUI 层提供的额外字体路径：由 `set_extra_font_paths()` 写入，供 `family_index()`
/// 枚举列表与 `load_family()` 按需装入使用；渲染常驻字体库不读它（主字体恒为
/// fonts.xml 的 monospace 族，见 `load_font_database`）。
#[cfg(target_os = "android")]
pub(crate) static EXTRA_FONT_PATHS: parking_lot::RwLock<Vec<std::path::PathBuf>> =
    parking_lot::RwLock::new(Vec::new());

/// 整份替换 GUI 层提供的额外字体路径。
///
/// 与 [`add_extra_font_path`] 的区别：此处是「设置」语义（宿主重新扫描字体目录后
/// 全量替换，列表里已不存在的路径随之消失），而非逐条追加。
#[cfg(target_os = "android")]
pub fn set_extra_font_paths(paths: Vec<std::path::PathBuf>) {
    let mut extra = EXTRA_FONT_PATHS.write();
    *extra = paths;
    log::debug!("FONT_LOAD: set {} extra font paths", extra.len());
}

/// 追加单条额外字体路径（已存在则跳过）：`loadFontFile` 探测不得覆盖用户目录。
#[cfg(target_os = "android")]
pub fn add_extra_font_path(path: std::path::PathBuf) {
    let mut extra = EXTRA_FONT_PATHS.write();
    if !extra.contains(&path) {
        extra.push(path);
    }
    log::debug!("FONT_LOAD: {} extra font paths", extra.len());
}

/// 渲染侧的精简字体库：只装 fonts.xml 的 monospace 族（主字体）+ **一个符号族** +
/// **一个区域族**。
///
/// 主字体恒为 fonts.xml 的 monospace 族（DESIGN：主字体为空时取 fonts.xml 的
/// monospace 字体）：用户 `~/.termux/font.{ttf,ttc,otf}` 覆盖经 Kotlin 探测后由
/// `setFontFamily` 按需装入，`~/.termux/fonts` 投放字体只进字体列表、选中时经
/// `load_family` 装入，两者都不在建库时常驻——否则投放字体会抢占 fonts.xml 等宽
/// 主字体令其选择失败（启动 abort），且建库结果依赖 `setExtraFontPaths` 时序。
///
/// DESIGN 字体节要求「遵循 Android 系统 fonts.xml」，而终端实际只用得上这几族：
/// 符号层承载 ▶ ⏵ ♥ ★，区域层承载当前语言的 CJK，其余 200 余个族是
/// WebView/UI 用字，渲染路径永不触及，故不加载。例外见 `widen_to_declared_set`。
#[cfg(target_os = "android")]
pub(crate) fn load_font_database() -> fontdb::Database {
    let font_database = CACHED_FONT_DB.get_or_init(|| {
        let mut font_database = fontdb::Database::new();

        // 主字体、符号层与区域层取自同一份 fonts.xml：该文件缺失或不可解析时
        // `system_fonts_xml_document_or_fatal` 崩溃退出（DESIGN 字体节）。
        let document = system_fonts_xml_document_or_fatal();

        // 主字体：fonts.xml 的 monospace 族**整族**。只装族内首个时，该文件一旦不可用
        // 就再无任何面可降级，等于把「某个字体文件缺失」升级成崩溃。
        let mut paths = resolve_font_files(&document.families.monospace);

        // 一个符号族 + 一个区域族：符号缺失只是 ▶ ⏵ ♥ ★ 变豆腐块，区域缺失只是 CJK
        // 变豆腐块，都不该让应用不可用。
        paths.extend(resolve_font_files(&document.symbol_files));
        paths.extend(resolve_font_files(&locale_fallback_files(
            &document.families,
            &current_locale(),
        )));

        // 三族合成一份清单后统一装入：`load_files` 的去重是单次调用内的，同一文件
        // 被两个族声明时（用户投放字体与系统字体同名）只有合成后才不会重复装入。
        let mut loaded = load_files(&mut font_database, &paths);

        if !db_has_monospaced(&font_database) {
            loaded += widen_to_declared_set(&mut font_database, &document.declared_files);
        }

        log::debug!(
            "FONT_LOAD: loaded {loaded} font files, {} faces",
            font_database.faces().count()
        );
        // 建库后立即共享：下一个字符的解析与光栅化就不必再映射整个 CJK 字体文件。
        share_face_data_under(&mut font_database, FONT_DIRS);
        font_database
    });
    font_database.clone()
}

/// 库内是否已有任一等宽面：主字体选择梯次的建库侧不变量——最小常驻集不含
/// 等宽面时必须放宽装库，否则 `select_primary_face` 无从选择。
#[cfg(any(target_os = "android", test))]
pub(crate) fn db_has_monospaced(font_database: &fontdb::Database) -> bool {
    font_database.faces().any(|face| face.monospaced)
}

/// 面的 charmap 是否覆盖 `probe`。
///
/// 「这个面支不支持 CJK」的全部判定都走此处：主字体是否覆盖 locale 代表字符
/// （决定装不装 CJK 回退层、并向 UI 上报同一状态）与宿主选字体时避开已覆盖 CJK
/// 的面。各写一份时，两处可能给出相反结论——UI 报「跳过回退」而渲染器其实装了。
pub(crate) fn face_covers(
    font_database: &fontdb::Database,
    face_id: fontdb::ID,
    probe: char,
) -> bool {
    font_database
        .with_face_data(face_id, |font_data, face_index| {
            swash::FontRef::from_index(font_data, face_index as usize)
                .map(|font| font.charmap().map(probe) != 0)
        })
        .flatten()
        .unwrap_or(false)
}

/// 本 locale 的 CJK 代表字符：CJK 字体按 locale 分片（CN 字体未必覆盖谚文音节），
/// 故韩语用谚文、其余用汉字，不要求中/日/가同时存在，否则会拒绝匹配的主字体。
/// 非 CJK locale 返回 `None`。
pub(crate) fn cjk_probe_char(system_locale: &str) -> Option<char> {
    locale_cjk_variant(system_locale).map(|variant| if variant == "kr" { '가' } else { '中' })
}

/// 「主字体是否覆盖 CJK」的探测字符：locale 有 CJK 分片时用其代表字符，
/// 否则退到通用汉字。
///
/// 与 [`cjk_probe_char`] 的区别就是这层回退：`None` 表达的是「本 locale 没有分片
/// 代表字符」，不是「主字体不支持 CJK」。用它回答后者，会让自带全套汉字的字体在
/// `en-US`/`de-DE` 下被报成「未检测到 CJK 备用字体」——一个本无需回退的主字体，
/// 却在设置页看到明确错误提示。是否**装**回退层仍按 locale 是否为 CJK 判定
/// （见 `cjk::find_cjk_fallback_fonts`），两件事各有一处判据。
pub(crate) fn cjk_coverage_probe_char(system_locale: &str) -> char {
    cjk_probe_char(system_locale).unwrap_or('中')
}

/// OEM 精简 ROM 可能声明了等宽字体却不提供文件（或文件损坏），使最小常驻集
/// 没有任何等宽面：放宽装入 fonts.xml 全量声明文件（跳过已在库中的），保证
/// 库内至少有一个可用面，返回新装入的文件数。健康设备永不进入此路径。
#[cfg(target_os = "android")]
fn widen_to_declared_set(font_database: &mut fontdb::Database, declared_files: &[String]) -> u32 {
    let mut loaded = 0u32;
    for path in resolve_font_files(declared_files) {
        let Some(filename) = path
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_string)
        else {
            continue;
        };
        if font_file_is_loaded(font_database, &filename) {
            continue;
        }
        loaded += load_files(font_database, std::slice::from_ref(&path));
    }
    log::error!("FONT_LOAD: fonts.xml 等宽字体不可用，放宽到全量声明集（+{loaded} 文件）");
    loaded
}

/// 按需装入一个字体族的文件：设置页选中但尚未装入的族走这里。
///
/// 族文件列表由调用方给出（`family_files`）：解析它可能触发族索引构建（真机实测
/// 127ms），MUST 在渲染状态锁外完成，故「解析」与「装入」分成两个函数——装入改的
/// 是渲染字体库，只能在锁内做。
#[cfg(target_os = "android")]
pub(crate) fn load_family_files(font_database: &mut fontdb::Database, files: &[String]) -> bool {
    let loaded = load_files(font_database, &resolve_font_files(files));
    if loaded > 0 {
        share_face_data_under(font_database, FONT_DIRS);
    }
    loaded > 0
}

/// 字体族索引项：`display_name` 是展示用原始族名，`files` 是字体文件定位串。
/// 系统族存 `fonts.xml` 里的裸文件名（加载时经平台字体目录表解析）；用户投放族存
/// 绝对路径——它不在任何字体目录内，只留文件名会在按需装入时解析到别的文件或解析不到。
#[cfg(target_os = "android")]
pub(crate) struct FamilyEntry {
    pub display_name: String,
    pub files: Vec<String>,
}

/// 族名 → 字体文件。**只在设置页显示字体列表时构建**，渲染路径永不触发：
/// 族名存在字体的 name 表里，只能读完全部声明文件才能得到，实测约 4ms。
/// 按 fonts.xml 文档顺序返回，`~/.termux/fonts` 投放字体追加在后；精确去重，
/// 不排序、不归并（外部库 name 表为准）。
#[cfg(target_os = "android")]
pub(crate) fn family_index() -> &'static Vec<FamilyEntry> {
    static INDEX: std::sync::OnceLock<Vec<FamilyEntry>> = std::sync::OnceLock::new();
    INDEX.get_or_init(|| {
        let mut ordered_names: Vec<String> = Vec::new();
        let mut display_to_files: std::collections::HashMap<String, Vec<String>> =
            Default::default();
        let mut push_family = |family: String, file_label: String| {
            let files = display_to_files.entry(family.clone()).or_insert_with(|| {
                ordered_names.push(family.clone());
                Vec::new()
            });
            if !files.contains(&file_label) {
                files.push(file_label);
            }
        };
        if let Some(document) = system_fonts_xml_document() {
            for filename in &document.declared_files {
                let Some(path) = resolve_font_path(filename) else {
                    continue;
                };
                let mut font_database = fontdb::Database::new();
                if font_database.load_font_file(&path).is_err() {
                    continue;
                }
                for face in font_database.faces() {
                    for (family, _) in &face.families {
                        push_family(family.clone(), filename.clone());
                    }
                }
            }
        }
        for path in user_font_files() {
            let mut font_database = fontdb::Database::new();
            if font_database.load_font_file(&path).is_err() {
                continue;
            }
            // 用户投放字体存绝对路径：它不在任何 FONT_DIRS 内，按裸文件名解析只会
            // 落空（同名系统字体时更会装错文件），使 `font.ttf` 永远选不中。
            let label = path.to_string_lossy().into_owned();
            for face in font_database.faces() {
                for (family, _) in &face.families {
                    push_family(family.clone(), label.clone());
                }
            }
        }
        let entries: Vec<FamilyEntry> = ordered_names
            .into_iter()
            .filter_map(|display_name| {
                display_to_files
                    .remove(&display_name)
                    .map(|files| FamilyEntry {
                        display_name,
                        files,
                    })
            })
            .collect();
        log::debug!("FONT_INDEX: {} families indexed", entries.len());
        entries
    })
}

/// 字体族列表的展示名：族索引的显示名，按 `fonts.xml` 文档顺序。
///
/// 进程级缓存，与渲染状态无关：调用方 MUST 在渲染状态锁外取——首次构建索引要读完
/// 全部声明字体文件（真机实测 127ms），持锁取会把渲染线程冻结同样时长。
#[cfg(target_os = "android")]
pub(crate) fn family_display_names() -> Vec<String> {
    family_index()
        .iter()
        .map(|entry| entry.display_name.clone())
        .collect()
}

/// 按族名（忽略大小写）取其字体文件。宿主构建的字体库已含系统全部字体，没有按需
/// 装入这回事，故恒为 `None`——JNI 层因此不必按平台分叉取族文件。
#[cfg(not(target_os = "android"))]
pub(crate) fn family_files(_family: &str) -> Option<&'static [String]> {
    None
}

/// 按族名（忽略大小写）取其字体文件。
#[cfg(target_os = "android")]
pub(crate) fn family_files(family: &str) -> Option<&'static [String]> {
    family_index()
        .iter()
        .find(|entry| entry.display_name.eq_ignore_ascii_case(family))
        .map(|entry| entry.files.as_slice())
}

/// 当前系统语言（BCP 47），由 JNI `setSystemLocale` 经 `set_current_locale` 写入。
/// locale 归渲染层自有：`load_font_database` 在管线创建前读取，不回读 android 层
///（层方向只许 android → render）。不读进程环境变量：Android 上 `LANG` 是
/// `zh_CN.UTF-8`（下划线），与 fonts.xml 的 `zh-Hans` 标签体系对不上。
///
/// 只作**建库时的提示**：locale 可能晚于建库才到达（spawn 前的调用被
/// `Bridge.onSession` 的 `sessionId == 0` 守卫丢弃），届时由
/// `FontPipeline::set_system_locale` 经 `load_region_fallback_faces` 增补，
/// 两条路径以本值为准。
#[cfg(target_os = "android")]
static CURRENT_LOCALE: parking_lot::RwLock<String> = parking_lot::RwLock::new(String::new());

/// 写入当前系统语言（BCP 47），供管线创建前的区域回退族决策使用。
#[cfg(target_os = "android")]
pub fn set_current_locale(locale: String) {
    *CURRENT_LOCALE.write() = locale;
}

#[cfg(target_os = "android")]
pub(crate) fn current_locale() -> String {
    CURRENT_LOCALE.read().clone()
}

/// 当前语言对应的区域回退条目 `(文件名, ttc_index)`（简中 → `zh-Hans` 的 `NotoSansCJK`）。
/// 保留 `ttc_index` 供面级匹配使用；按 locale 优先级取首个匹配的 `lang` 块。
#[cfg(any(target_os = "android", test))]
pub(crate) fn locale_fallback_entries(
    families: &FontsXmlFamilies,
    locale: &str,
) -> Vec<(String, u32)> {
    for wanted in locale_fonts_xml_langs(locale) {
        if let Some((_, filenames)) = families
            .lang_fallbacks
            .iter()
            .find(|(lang, _)| lang.split(',').any(|tag| tag == *wanted))
        {
            return filenames.clone();
        }
    }
    Vec::new()
}

/// 当前语言对应的区域回退族文件名（简中 → `zh-Hans` 的 `NotoSansCJK`）。
#[cfg(any(target_os = "android", test))]
pub(crate) fn locale_fallback_files(families: &FontsXmlFamilies, locale: &str) -> Vec<String> {
    locale_fallback_entries(families, locale)
        .into_iter()
        .map(|(filename, _)| filename)
        .collect()
}

/// 面的来源路径：文件面与共享文件面给出路径，内嵌二进制面无路径可循。
///
/// 库内面的三种来源里只有前两种能按文件名定位，故按名查找字体时统一走此函数，
/// 各处各写一份 `match` 会在新增来源类型时漏改。
pub(crate) fn face_source_path(face: &fontdb::FaceInfo) -> Option<&std::path::Path> {
    match &face.source {
        fontdb::Source::File(path) => Some(path.as_path()),
        fontdb::Source::SharedFile(path, _) => Some(path.as_ref()),
        fontdb::Source::Binary(_) => None,
    }
}

/// 把 `dirs` 下的字体面改为同一份共享只读映射。
///
/// `Source::File` 的 `with_face_data` 每次调用都会重新 open + mmap 字体文件：CJK
/// 回退面 32MB，解析字形号与光栅化字形各映射一次，真机实测冷字形集中出现时单帧
/// 慢到 24ms。共享后同一查询只剩一次 `Arc` 取值，且整库只保留一份映射。
///
/// 只处理 `dirs` 下的系统字体：这些分区只读，进程存活期间映射内容不会变化；
/// 用户投放字体可被 `cp` 覆盖（截断），映射后仍可能变短，故不共享。
#[cfg(any(target_os = "android", test))]
pub(crate) fn share_face_data_under(font_database: &mut fontdb::Database, dirs: &[&str]) {
    let total = font_database.faces().count();
    let ids: Vec<fontdb::ID> = font_database
        .faces()
        .filter(|face| {
            face_source_path(face).is_some_and(|path| dirs.iter().any(|dir| path.starts_with(dir)))
        })
        .map(|face| face.id)
        .collect();
    for id in ids.iter().copied() {
        // SAFETY: 系统字体目录只读，映射期间文件内容不变。
        unsafe {
            font_database.make_shared_face_data(id);
        }
    }
    log::debug!("FONT_LOAD: shared {} of {total} face mappings", ids.len());
}

/// 库内是否已有该字体文件。装入一个 TTC 即含其全部面，故按文件名判定即可，
/// 无需逐面比较索引。
#[cfg(any(target_os = "android", test))]
pub(crate) fn font_file_is_loaded(font_database: &fontdb::Database, filename: &str) -> bool {
    font_database.faces().any(|face| {
        face_source_path(face)
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case(filename))
    })
}

/// 区域回退族中库内尚缺的 `(文件名, ttc_index)`。
///
/// 字体库在管线创建时构建，而 locale 由 JNI 在其之后才到达：spawn 前的调用被
/// `Bridge.onSession` 的 `sessionId == 0` 守卫丢弃，随后的重放又晚于库定型。
/// 故区域族必须能在 locale 到达后按本函数的结果补装，而不是指望它建库时就在。
/// 纯函数（库 + 族结构 + locale → 缺失项），便于宿主单测覆盖该时序。
#[cfg(any(target_os = "android", test))]
pub(crate) fn missing_region_fallback_faces(
    font_database: &fontdb::Database,
    families: &FontsXmlFamilies,
    system_locale: &str,
) -> Vec<(String, u32)> {
    let mut missing: Vec<(String, u32)> = Vec::new();
    for (filename, index) in locale_fallback_entries(families, system_locale) {
        // 真机 `zh-Hans` 块把同一 TTC 按 weight 100..900 重复声明九次
        // （对照设备 /system/etc/fonts.xml）。装一个文件即含全部面，
        // 故按文件名去重、只补首个。
        if font_file_is_loaded(font_database, &filename) {
            continue;
        }
        if missing
            .iter()
            .any(|(present, _)| present.eq_ignore_ascii_case(&filename))
        {
            continue;
        }
        missing.push((filename, index));
    }
    missing
}

/// 把当前 locale 的区域回退族补装进**活动**字体库，返回新装入的面 id。
///
/// 只增补不重建整个库：`fontdb::ID` 是库内序号，重建会让主字体的 `font_id`
/// 指向另一个面。已在库中的文件跳过，重复调用只有一次比对开销。
#[cfg(target_os = "android")]
pub(crate) fn load_region_fallback_faces(
    font_database: &mut fontdb::Database,
    system_locale: &str,
) -> Vec<fontdb::ID> {
    let Some(document) = system_fonts_xml_document() else {
        log::warn!("FONT_LOAD: fonts.xml 不可读，区域回退族无法补装");
        return Vec::new();
    };
    let missing = missing_region_fallback_faces(font_database, &document.families, system_locale);
    let mut loaded = Vec::new();
    for path in resolve_font_files(
        &missing
            .into_iter()
            .map(|(filename, _)| filename)
            .collect::<Vec<String>>(),
    ) {
        // `load_font_source` 直接返回新面 id，解析失败时为空 vec。
        let ids = font_database.load_font_source(fontdb::Source::File(path));
        if ids.is_empty() {
            log::warn!("FONT_LOAD: 区域回退族装入失败（无法解析）");
        }
        loaded.extend(ids);
    }
    if !loaded.is_empty() {
        // locale 到达晚于建库，补装的区域回退面（真机是 32MB 的 CJK TTC）同样要共享，
        // 否则「建库时共享」只省了符号层与主字体，最贵的那一面仍是逐字符映射。
        share_face_data_under(font_database, FONT_DIRS);
        log::debug!(
            "FONT_LOAD: locale='{system_locale}' 补装 {} 个区域回退族面",
            loaded.len()
        );
    }
    loaded
}

/// 用户投放字体：`~/.termux/font` 目录下的 ttf/ttc/otf。仅供 `family_index()`
/// 枚举列表使用；渲染常驻字体库不装它们（选中时经 `load_family` 按需装入）。
#[cfg(target_os = "android")]
fn user_font_files() -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    for path in EXTRA_FONT_PATHS.read().iter() {
        if path.is_file() {
            files.push(path.clone());
        } else if path.is_dir()
            && let Ok(entries) = std::fs::read_dir(path)
        {
            files.extend(
                entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|file_path| is_font_file(file_path)),
            );
        }
    }
    files
}

/// `fonts.xml` 只给文件名，路径由平台字体目录表解析；解析不到的文件丢弃。
#[cfg(target_os = "android")]
fn resolve_font_files(filenames: &[impl AsRef<str>]) -> Vec<std::path::PathBuf> {
    filenames
        .iter()
        .filter_map(|filename| resolve_font_entry(filename.as_ref()))
        .collect()
}

/// 族索引项的文件定位串 → 实际路径：绝对路径原样使用（用户投放字体不在任何
/// `FONT_DIRS` 内），裸文件名才走平台字体目录表。
///
/// 绝不能对绝对路径也走目录表：用户把字体命名为某个系统字体的文件名时，
/// 会静默装入系统的那一份，用户选的族与实际渲染的不是同一个字体。
#[cfg(any(target_os = "android", test))]
pub(crate) fn resolve_font_entry(entry: &str) -> Option<std::path::PathBuf> {
    let path = std::path::Path::new(entry);
    if path.is_absolute() {
        return path.is_file().then(|| path.to_path_buf());
    }
    resolve_font_path(entry)
}

/// 装入字体文件到字体库，返回实际装入的文件数。
///
/// 同一文件只装一次：`fonts.xml` 的声明单位是「面」而字体库的单位是「文件」，
/// 一个 TTC 装一次即含其全部面。`lang` 块却按字重把同一个 TTC 重复声明多次
/// （真机 `zh-Hans` 块声明九次），不去重则一份 TTC 被 mmap 并解析九次，库内
/// 多出同族同字形的重复面——全库扫描找字形逐面重建 charmap，代价按倍数放大。
///
/// 去重键取**解析后的路径**而非声明里的文件名：同一份文件可能被不同族以不同
/// 文件名声明（用户投放字体与系统字体同名即是一例），按文件名去重会漏。
#[cfg(any(target_os = "android", test))]
fn load_files(font_database: &mut fontdb::Database, paths: &[std::path::PathBuf]) -> u32 {
    let mut count = 0u32;
    let mut seen: Vec<&std::path::Path> = Vec::with_capacity(paths.len());
    for path in paths {
        if seen.contains(&path.as_path()) {
            continue;
        }
        seen.push(path.as_path());
        if let Err(error) = font_database.load_font_file(path) {
            // 只记文件名：完整路径可能带出用户主目录。
            log::warn!(
                "font: failed to load font file {}: {error}",
                path.file_name().unwrap_or_default().to_string_lossy()
            );
        } else {
            count += 1;
        }
    }
    count
}

/// 按平台字体目录表解析 `fonts.xml` 声明的文件名，首个命中即为该字体。
#[cfg(any(target_os = "android", test))]
fn resolve_font_path(filename: &str) -> Option<std::path::PathBuf> {
    FONT_DIRS
        .iter()
        .map(|dir| std::path::Path::new(dir).join(filename))
        .find(|path| path.is_file())
}

/// 字体致命退出的唯一出口（DESIGN.md 习惯节「输出日志并崩溃退出」）：先输出一行
/// `FONT_FATAL` 错误日志，再 `abort`。
///
/// 用 `log` 门面而非直写 `__android_log_write`：层方向禁止 `render` 依赖 `android`
/// （semgrep `no-android-in-render`），而 Android logger 已由 `JNI_OnLoad` 安装
/// （早于任何 JNI 方法），故该行必然落 logcat。`reason` MUST 陈述真实原因，不得归因
/// 到别处——现场通常只剩 strip 过的 tombstone，这一行是唯一的诊断入口。
#[cfg(target_os = "android")]
pub(crate) fn fatal(reason: &str) -> ! {
    log::error!(target: "FONT_FATAL", "{reason}");
    std::process::abort()
}

/// 缓存的等宽字体文件名，按 `fonts.xml` 声明顺序。
///
/// 整族而非首个：族内通常声明多个 `<font>`，只装第一个时它一旦不可用（OEM 改名、
/// 分区迁移、`FONT_DIRS` 未覆盖），库里便没有任何面而崩溃——那不是 fonts.xml
/// 「无法解析」，不该走 [`fatal`]。首个仍是 `find_monospace_font` 的匹配目标。
#[cfg(target_os = "android")]
pub(crate) fn resolve_system_monospace_files() -> &'static [String] {
    &system_fonts_xml_document_or_fatal().families.monospace
}

/// 面是否覆盖基本拉丁（探测字符 'm'，与单元格度量所用字符一致）：终端主字体的
/// 最低可用门槛——emoji 字体（如 Noto Color Emoji Flags）会被 fontdb 标记为等宽
/// 却没有任何拉丁字形，选中它们主字体只剩豆腐块。判定用字形能力探测（charmap），
/// 不是硬编码字体名。
///
/// 设备主字体梯次与宿主（单元测试/基准）的主字体选择共用同一条门槛。
/// 与 [`face_covers`] 同一套探测，只是换了探测字符：两份 `with_face_data` +
/// charmap 的写法会让「查不到面」时的兜底（这里取 `false`）出现第二处口径。
pub(crate) fn face_covers_latin(font_database: &fontdb::Database, face_id: fontdb::ID) -> bool {
    face_covers(font_database, face_id, 'm')
}

/// 候选面组里的取面口径：正体优先（`Normal` 样式 + `NORMAL` 字重），否则取首个。
///
/// 主字体面一旦自带粗体或斜体，`resolve_style_face` 会把「基底面已带样式」判成真，
/// 粗体/斜体请求便不再合成——库内面序把族内 Bold/Oblique 面排在 Regular 之前时，
/// 默认主字体就被钉成粗体或斜体。故每组候选都按同一口径取面。
pub(crate) fn pick_upright_or_first<'a>(
    faces: impl Iterator<Item = &'a fontdb::FaceInfo>,
) -> Option<&'a fontdb::FaceInfo> {
    let mut first = None;
    for face in faces {
        if face.style == fontdb::Style::Normal && face.weight == fontdb::Weight::NORMAL {
            return Some(face);
        }
        first = first.or(Some(face));
    }
    first
}

/// 主字体面选择梯次（fonts.xml 是默认主字体的唯一来源）：
/// 1. 声明的等宽文件按词干匹配——fonts.xml 给文件名、fontdb 给家族名，先用
///    「分隔符归一 + 精确相等」，再退「去空白后精确相等」，覆盖 Droid Sans Mono
///    这类家族名带空格而文件名不带的差异；命中族内有多面时同样正体优先；
/// 2. 库内首个覆盖拉丁的等宽面：声明文件被 OEM 改包装（家族名与词干对不上）或
///    放宽装库后声明文件本就不存在时，仍拿到可用的等宽字体——emoji 这类无拉丁
///    字形的「等宽」面必须跳过；
/// 3. 库内首个覆盖拉丁的面：全库无可用等宽面时的最后手段——单元格度量按该字体
///    计算，终端降级可用胜过启动即崩溃；
/// 4. 库内首个面：连拉丁字体都没有（仅剩符号/emoji 字体）也先让终端与设置页
///    可用，用户仍可在设置中改选字体；
/// 5. 库为空返回 `None`，由调用方按「fonts.xml 不可用」输出日志并崩溃。
#[cfg(any(target_os = "android", test))]
pub(crate) fn select_primary_face(
    font_database: &fontdb::Database,
    target_filename: &str,
) -> Option<fontdb::ID> {
    let stem = std::path::Path::new(target_filename)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    let stem_lower = stem.to_lowercase().replace(['-', '_'], " ");
    let stem_nospace = stem_lower.replace(' ', "");
    let family_lower = |face: &fontdb::FaceInfo| {
        face.families
            .first()
            .map_or("", |(name, _)| name)
            .to_lowercase()
    };
    if let Some(face_id) = pick_upright_or_first(
        font_database
            .faces()
            .filter(|face| face.monospaced)
            .filter(|face| family_lower(face).replace(['-', '_'], " ") == stem_lower),
    )
    .or_else(|| {
        pick_upright_or_first(font_database.faces().filter(|face| {
            face.monospaced
                && family_lower(face)
                    .chars()
                    .filter(|character| !character.is_whitespace())
                    .collect::<String>()
                    == stem_nospace
        }))
    })
    .map(|face| face.id)
    {
        log::debug!("FONT_SELECT: fonts.xml monospace id={face_id:?} stem='{stem}'");
        return Some(face_id);
    }
    // 兜底取面同样先要正体（Normal 样式 + NORMAL 字重）：库内面序由字体目录枚举
    // 顺序决定，族内 Bold/Oblique 面可能排在 Regular 前面，取首面会把默认主字体
    // 钉成粗体或斜体——此后所有斜体请求都被 `resolve_style_face` 判成「基底面已带
    // 斜体」而返回该面字形，斜体整段直立。宿主回退分支（families.rs）同因。
    let usable =
        |face: &fontdb::FaceInfo| face.monospaced && face_covers_latin(font_database, face.id);
    if let Some(face) = pick_upright_or_first(font_database.faces().filter(|face| usable(face))) {
        log::warn!(
            "FONT_SELECT: fonts.xml 声明的等宽字体 {target_filename} 未匹配，改用库内等宽面 '{}'",
            family_lower(face)
        );
        return Some(face.id);
    }
    if let Some(face) = font_database
        .faces()
        .find(|face| face_covers_latin(font_database, face.id))
    {
        log::error!(
            "FONT_SELECT: 库内无可用等宽面，降级使用首个拉丁面 '{}'",
            family_lower(face)
        );
        return Some(face.id);
    }
    if let Some(face) = font_database.faces().next() {
        log::error!(
            "FONT_SELECT: 库内无拉丁字体，降级使用首个可用面 '{}'",
            family_lower(face)
        );
        return Some(face.id);
    }
    None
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

#[cfg(target_os = "android")]
pub(crate) fn is_font_file(entry: &std::path::Path) -> bool {
    entry
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("ttf")
                || ext.eq_ignore_ascii_case("otf")
                || ext.eq_ignore_ascii_case("ttc")
        })
}

#[cfg(test)]
mod tests;
