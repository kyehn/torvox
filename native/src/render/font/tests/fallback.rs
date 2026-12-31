use std::fmt::Write;

use super::*;
use crate::render::font::cjk::MAX_CJK_FALLBACK_FONTS;
use crate::render::font::font_db;

/// 回归钉：样式面判定须随 `clear_identity_caches` 一并失效。
///
/// 「这个族有没有粗/斜面」的结论存在 `style_face_cache` 里，而
/// `set_system_locale` 恰恰会在清缓存之后**补装整个 TTC**（含全套字重与样式）。
/// 只清正缓存的话，补装前算出的「无粗面」会活过那次补装：主字体没变、key 不变、
/// LRU 也不会自然淘汰，于是 `bold=true` 一直走合成加粗而不是真粗面。
#[test]
fn style_face_verdict_is_invalidated_by_clear_identity_caches() {
    let mut pipeline = FontPipeline::new(512, 512, 14.0);
    // 以真实路径填充判定缓存（`resolve_style_face` 在里面记账）。
    let _ = pipeline.glyph_information_styled('A', true, false);
    assert!(
        !pipeline.caches.style_face_cache.is_empty(),
        "前置条件：样式面判定应已被缓存"
    );

    // 换 locale：这正是会补装区域回退面的那条路径。
    pipeline.set_system_locale("zh-CN");
    assert!(
        pipeline.caches.style_face_cache.is_empty(),
        "补装字面后旧的「有无粗面」结论必须作废，否则补装进来的真粗面永不被使用"
    );

    // 换字体同样要作废（另一条调用 `clear_identity_caches` 的路径）。
    // 必须换成**真正不同的族**：`set_font_family` 在解析结果与当前字面相同时是
    // 刻意不去失效的空操作（见其 KDoc），换回同一族本就不该清缓存。
    let _ = pipeline.glyph_information_styled('A', true, false);
    assert!(
        !pipeline.caches.style_face_cache.is_empty(),
        "前置条件：判定重新被缓存"
    );
    let primary_id = pipeline.font_id.expect("管线应有主字体");
    let current_family = pipeline
        .font_system
        .db()
        .face(primary_id)
        .and_then(|face| face.families.first().map(|(name, _)| name.clone()))
        .expect("主字体须给出族名");
    let other = pipeline
        .list_monospace_fonts()
        .into_iter()
        .find(|name| *name != current_family)
        .expect("宿主应有第二个等宽族（run inside nix develop）");
    assert!(pipeline.set_font_family(&other, &[]), "切到 {other} 应成功");
    assert!(
        pipeline.caches.style_face_cache.is_empty(),
        "换主字体同样必须作废样式面判定"
    );
}

/// 回归钉：解析不出的码位只扫一次全库，之后命中负缓存直接跳过。
///
/// `find_glyph_anywhere` 要遍历 fontdb 全部 face 并逐个 `with_face_data` 解压，
/// 设备未装的罕见汉字每帧一次是实打实的开销。判别力：断言第一次解析后负缓存
/// 即有该码位，且它与 `cjk_glyph_cache` 同批失效——换字体后必须重新扫，
/// 否则「新增字体后仍判找不到」会让新字永久不显示。
#[test]
fn unresolvable_codepoint_is_scanned_once_then_cached() {
    let mut pipeline = FontPipeline::new(512, 512, 14.0);
    // U+10FFFD（私用平面）无任何字体覆盖，稳定落在「扫描失败」这一支。
    let rare = char::from_u32(0x10_FFFD).expect("valid private-use codepoint");
    pipeline.glyph_information(rare);
    assert!(
        pipeline.caches.unresolvable_glyphs.contains(&rare),
        "扫描失败后必须记入负缓存，否则每帧重扫全库"
    );
    // 同批失效：换字号走 clear_identity_caches，负缓存随之清空。
    pipeline.set_font_size_in_place(16.0);
    assert!(
        !pipeline.caches.unresolvable_glyphs.contains(&rare),
        "负缓存须与 cjk_glyph_cache 同批失效，否则新字体装入后仍判找不到"
    );

    // 缩放同样在失效面上：扫描的接受判据是「**当前光栅尺寸**下 swash 描得出图」
    // （`find_glyph_anywhere` 要求 `width > 0 && height > 0`，而换尺寸会换掉
    // 候选面上的 bitmap strike 与矢量轮廓）。结论绑在尺寸上却不同步失效时，
    // 缩放后个别码位永久显示 .notdef，直到换字体/字号/locale 才恢复——而
    // `glyph_cache` 与 `atlas_generation` 都已换代，症状与缓存不一致极易误判。
    pipeline.glyph_information(rare);
    assert!(
        pipeline.caches.unresolvable_glyphs.contains(&rare),
        "前置：重新落入负缓存"
    );
    pipeline.set_raster_scale(2.0);
    assert!(
        !pipeline.caches.unresolvable_glyphs.contains(&rare),
        "负缓存绑定当前光栅尺寸，改缩放必须随之失效"
    );
}

/// 合成运行同样须记入「解析不出」的负缓存。
///
/// `find_glyph_anywhere` 只回答「库里有哪个面能解析此码位」，与样式无关：
/// 合成扫不出结果时同样扫不出。不记入则粗体/斜体文本里的罕见码位每帧都要
/// 遍历 fontdb 全部 face 重扫一次——正是负缓存当初要消掉的开销。
#[test]
fn unresolvable_codepoint_is_cached_for_synthesized_runs() {
    let mut pipeline = FontPipeline::new(512, 512, 14.0);
    // U+10FFFD（私用平面）无任何字体覆盖，稳定落在「扫描失败」这一支。
    let rare = char::from_u32(0x10_FFFD).expect("valid private-use codepoint");
    pipeline.glyph_information_styled(rare, true, false);
    assert!(
        pipeline.caches.unresolvable_glyphs.contains(&rare),
        "合成运行同样须记入负缓存，否则粗体罕见码位每帧重扫全库"
    );
}

/// 回退链上的「面 → 字形号」查表必须走缓存。
///
/// 合成运行逐帧重走回退链（`cjk_glyph_cache` 被合成路径跳过），查表不入缓存
/// 则每帧每字都重入 `with_face_data` 重建 charmap——字体文件重新 mmap，
/// 粗体 CJK 文本越常见越慢。
#[test]
fn fallback_chain_face_lookup_is_cached() {
    let mut pipeline = FontPipeline::new(1024, 1024, 14.0);
    assert!(
        try_load_cjk_fonts(pipeline.font_system.db_mut()),
        "宿主须装入覆盖「中」的面（nix develop 的 Noto CJK）"
    );
    // 主字体取一个不覆盖「中」的面、回退层取一个覆盖的面，使解析必然走到回退链。
    // 宿主没有 fonts.xml，回退层须手工装填（安卓上由 fonts.xml 决定）。
    let (primary_face, fallback_face) = {
        let font_database = pipeline.font_system.db();
        let fallback_face = font_database
            .faces()
            .find(|face| font_db::face_covers(font_database, face.id, '中'))
            .map(|face| face.id)
            .expect("宿主须装入覆盖「中」的面");
        let primary_face = font_database
            .faces()
            .find(|face| {
                face.id != fallback_face && !font_db::face_covers(font_database, face.id, '中')
            })
            .map(|face| face.id)
            .expect("宿主须有至少一个不覆盖「中」的面");
        (primary_face, fallback_face)
    };
    pipeline.font_id = Some(primary_face);
    pipeline.cjk_fallback_ids = vec![fallback_face];

    pipeline.glyph_information_styled('中', true, false);
    assert!(
        pipeline
            .caches
            .face_glyph_id_cache
            .contains(&(fallback_face, '中' as u32)),
        "回退链上的查表必须留下 (面, 码位) 条目，否则每帧重建 charmap"
    );
}

/// 断言码位不由主字体解析，而是由回退面解析出真实字形（非 `.notdef`）。
fn assert_resolved_via_fallback_face(
    pipeline: &mut FontPipeline,
    character: char,
    primary: fontdb::ID,
) -> GlyphInfo {
    let info = pipeline
        .glyph_information(character)
        .expect("码位必须解析出字形");
    assert!(
        info.width > 0 && info.height > 0,
        "{character:?} 必须光栅化出非空位图，实得 {info:?}"
    );
    let resolved = pipeline
        .caches
        .cjk_glyph_cache
        .get(&character)
        .copied()
        .expect("解析结果必须入缓存");
    assert_ne!(
        resolved.0, primary,
        "{character:?} 必须由回退面解析，而非主字体"
    );
    assert_ne!(
        resolved.1, 0,
        "{character:?} 必须解析到真实字形，而非 .notdef"
    );
    info
}

#[test]
fn symbol_glyph_resolves_via_database_scan() {
    // U+25B6 (▶) 不在 Liberation Mono 中，却在宿主的 DejaVu Sans 中。
    // 以 Liberation Mono 为主字体时，分层链末端是全数据库扫描（spec d7），
    // 必须在非主字体中解析出该字形。
    let mut pipeline = FontPipeline::new(512, 512, 14.0);
    let names = pipeline.list_monospace_fonts();
    assert!(
        names.iter().any(|name| name.contains("Liberation")),
        "Liberation Mono must be present (run inside nix develop)"
    );
    assert!(
        pipeline.set_font_family("Liberation Mono", &[]),
        "switch to Liberation Mono"
    );
    let primary = pipeline.font_id.expect("primary font");
    let info = assert_resolved_via_fallback_face(&mut pipeline, '▶', primary);
    // 同一符号再次解析必须稳定一致：缓存读路径不得丢失解析或引入毒化。
    let reread = pipeline
        .glyph_information('▶')
        .expect("symbol glyph reread");
    assert_eq!(
        reread.width, info.width,
        "symbol reread must match first resolution"
    );
}

/// 汉字必须由回退面解析出真实字形：等宽西文主字体不覆盖它，
/// 解析结果若是主字体的 `.notdef`，屏幕上就是豆腐块。
///
/// 「双格宽」不由字体层决定：单元宽度取自上游 VT 的宽度表，本仓只按该宽度
/// 推进列号（终端层 `cell_iterator_cjk_double_width` 钉住）。字形位图的墨迹
/// 宽度是字体自身度量，与单元宽度无关，故不得拿它与 ASCII 位图宽度作比较。
#[test]
fn han_resolves_via_fallback_face_to_a_real_glyph() {
    let mut pipeline = FontPipeline::new(512, 512, 14.0);
    assert!(
        try_load_cjk_fonts(pipeline.font_system.db_mut()),
        "宿主须装入覆盖「世」的面（nix develop 的 Noto CJK）"
    );
    assert!(
        pipeline.set_font_family("Liberation Mono", &[]),
        "switch to Liberation Mono"
    );
    let primary = pipeline.font_id.expect("primary font");
    assert_resolved_via_fallback_face(&mut pipeline, '世', primary);
}

/// `.notdef` 入缓存后不得短路回退链（spec d7 场景 3 的次序变体）。
///
/// 主字体未覆盖的码位最终会止于 `.notdef`，而 `.notdef` 是一个非空的空心方框，
/// 于是它会被当作正常字形写进字形缓存。此后**任何**主字体未覆盖的码位都会在
/// 快径上命中这条缓存并直接返回豆腐块，跳过 CJK 回退层与全库扫描——同一屏幕上
/// 「先出现的未知码位」会决定后续所有未知码位的命运。故快径必须与回退支路
/// 一样先排除字形号 0。
#[test]
fn cached_notdef_does_not_shortcut_the_fallback_chain() {
    let mut pipeline = FontPipeline::new(512, 512, 14.0);
    assert!(
        pipeline
            .list_monospace_fonts()
            .iter()
            .any(|name| name.contains("Liberation")),
        "Liberation Mono must be present (run inside nix develop)"
    );
    assert!(
        pipeline.set_font_family("Liberation Mono", &[]),
        "switch to Liberation Mono"
    );
    // 毒化：先查一个宿主任何字体都没有的码位，让 `.notdef` 进字形缓存。
    let rare = char::from_u32(0x10_FFFD).expect("valid private-use codepoint");
    let notdef = pipeline
        .glyph_information(rare)
        .expect(".notdef must still produce a glyph");
    assert!(
        notdef.width > 0 && notdef.height > 0,
        "前提：.notdef 可光栅化且非空（实得 {notdef:?}），否则本用例无从验证"
    );
    // 随后查询一个必须由回退面解析的符号：若被 `.notdef` 短路，这里会是豆腐块。
    pipeline
        .glyph_information('\u{25B6}')
        .expect("symbol glyph");
    let resolved = pipeline
        .caches
        .cjk_glyph_cache
        .get(&'\u{25B6}')
        .expect("symbol must be cached");
    assert_ne!(
        resolved.1, 0,
        "先查过未知码位后，符号仍须由回退面解析出真实字形，不能被缓存的 .notdef 短路"
    );
}

/// 没有任何字形的码位必须落到同一个 .notdef 方框。
///
/// 判据不是「没 panic」也不是「解析出了字形」：回退链若误命中某个含 PUA 的
/// 宿主字体，用户看到的是来历不明的图形；若把 .notdef 画成空白，则是一个
/// 看不见的空格。真正的契约是「所有无字形码位渲染出**同一个** .notdef 方框」，
/// 故这里比对两个不同码位的位图内容。
///
/// 取 U+FFFE / U+FFFF 这两个 Unicode 永久保留的非字符码位，而不是私有区：
/// 非字符按定义永不分配，任何字体都不得为它们提供字形；私有区在装了
/// Nerd Font 的宿主上是有字形的，用它做断言会把「宿主装了字体」误报成回归。
#[test]
fn unmapped_code_points_render_the_same_notdef_box() {
    let mut pipeline = FontPipeline::new(512, 512, 14.0);
    let first = pipeline
        .glyph_information('\u{fffe}')
        .expect(".notdef 回退必须给出一个字形");
    let second = pipeline
        .glyph_information('\u{ffff}')
        .expect(".notdef 回退必须给出一个字形");
    assert!(
        atlas_region_has_ink(&pipeline, &first),
        ".notdef 方框必须有墨（空白方框在终端上就是一个看不见的空格）"
    );
    assert_eq!(
        atlas_region_coverage(&pipeline, &first),
        atlas_region_coverage(&pipeline, &second),
        "两个都不存在的码位必须渲染出同一个 .notdef 方框"
    );
}

#[test]
fn emoji_glyph_preserves_color_bitmap_rgba() {
    // 开发环境固定提供 Noto Color Emoji。仅请求 Outline 时会错过彩色位图并退回
    // 单色字形；这里直接检查图集里的真实 RGBA，而不是只断言「有度量」。
    let mut pipeline = FontPipeline::new(512, 512, 14.0);
    let emoji = pipeline
        .glyph_information('😀')
        .expect("彩色 emoji 必须经彩色位图路径出图");
    assert!(emoji.width > 0 && emoji.height > 0);

    let atlas_width = pipeline.atlas_width as usize;
    let bitmap = pipeline.atlas_bitmap();
    let mut has_chromatic_pixel = false;
    let mut has_fractional_alpha = false;
    for row in 0..emoji.height as usize {
        for column in 0..emoji.width as usize {
            let offset =
                ((emoji.atlas_y as usize + row) * atlas_width + emoji.atlas_x as usize + column)
                    * ATLAS_BYTES_PER_PIXEL;
            let pixel = &bitmap[offset..offset + ATLAS_BYTES_PER_PIXEL];
            if pixel[3] > 0 {
                has_chromatic_pixel |= pixel[0] != pixel[1] || pixel[1] != pixel[2];
                has_fractional_alpha |= pixel[3] < 255;
            }
        }
    }
    assert!(
        has_chromatic_pixel,
        "彩色 emoji 的图集像素必须保留 RGB，不得被压成单色遮罩"
    );
    assert!(
        has_fractional_alpha,
        "彩色 emoji 的抗锯齿边缘必须保留独立 alpha"
    );

    let after = pipeline.glyph_information('A');
    assert!(after.is_some(), "彩色 emoji 不得污染后续普通字形");
}

#[test]
fn fallback_names_report_all_layers() {
    // cjk_fallback_names 是仅含 CJK 的视图；分层字段由构造保证全部填充。
    let pipeline = FontPipeline::new(512, 512, 14.0);
    let cjk = pipeline.cjk_fallback_names();
    assert!(
        cjk.iter().all(|name| !name.is_empty()),
        "CJK fallback names must not be empty strings"
    );
}

/// 主字体覆盖 CJK 后回退层必须被清空。
///
/// 回退层只在主字体画不出 CJK 时才有意义：留着它既让每个码位多试几个面，
/// 又让设置页上报的「回退字体」与实际渲染不符。切换主字体即重新发现回退层
/// （`rediscover_fallback_fonts`），这条路径必须把旧回退层清掉。
///
/// 判据是「该面能否解析 CJK 探测字」而不是族名含 "cjk"：宿主里覆盖 CJK 的
/// 等宽族名是 Maple Mono Normal NF CN，按族名子串筛一个都找不到——旧实现用
/// `if let Some` 把「找不到」静默跳过，用例从未真正断言。
#[test]
fn primary_cjk_font_clears_fallback_layer() {
    let mut pipeline = FontPipeline::new(512, 512, 14.0);
    assert!(
        try_load_cjk_fonts(pipeline.font_system.db_mut()),
        "CJK fonts must load (run inside nix develop)"
    );
    pipeline.set_system_locale("zh-CN");
    let probe = font_db::cjk_coverage_probe_char("zh-CN");
    let (cjk_face, fallback_face) = {
        let font_database = pipeline.font_system.db();
        let cjk_face = font_database
            .faces()
            .find(|face| face.monospaced && font_db::face_covers(font_database, face.id, probe))
            .expect("宿主须装入覆盖 CJK 的等宽族（nix develop 的 Maple Mono Normal NF CN）");
        let fallback_face = font_database
            .faces()
            .find(|face| {
                face.id != cjk_face.id && font_db::face_covers(font_database, face.id, probe)
            })
            .expect("宿主须装入第二个覆盖 CJK 的面");
        (cjk_face.id, fallback_face.id)
    };
    // 宿主没有 fonts.xml，回退层须手工装填（安卓上由 fonts.xml 决定）。
    pipeline.cjk_fallback_ids = vec![fallback_face];
    assert!(
        !pipeline.cjk_fallback_names().is_empty(),
        "前置条件：回退层已装填"
    );
    let family = pipeline
        .font_system
        .db()
        .face(cjk_face)
        .and_then(|face| face.families.first().map(|(name, _)| name.clone()))
        .expect("覆盖 CJK 的面须给出族名");
    assert!(
        pipeline.set_font_family(&family, &[]),
        "切到 '{family}' 应成功"
    );
    assert!(
        pipeline.primary_covers_cjk_probe(),
        "主字体须覆盖 CJK 探测字，否则回退层本就不该被清空"
    );
    assert!(
        pipeline.cjk_fallback_names().is_empty(),
        "主字体覆盖 CJK 后回退层必须清空，上报状态与实际渲染才一致"
    );
}

/// 回退层上限必须生效：fonts.xml 的 `lang` 回退条目可能很多，全装会让每个
/// 码位多试几个面。截断时保留 xml 顺序的前若干个（首位即实际命中者）。
#[test]
fn cjk_fallback_layer_respects_the_cap() {
    let (font_database, _, _) = cjk_font_db_with_ttc_face();
    // 库中互不相同的 (文件名, index)：fonts.xml 只按这两项精确匹配。
    let mut entries: Vec<(String, u32)> = Vec::new();
    for face in font_database.faces() {
        let Some(path) = crate::render::font::font_db::face_source_path(face) else {
            continue;
        };
        let Some(filename) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let entry = (filename.to_string(), face.index);
        if !entries.contains(&entry) {
            entries.push(entry);
        }
    }
    assert!(
        entries.len() > MAX_CJK_FALLBACK_FONTS,
        "宿主须装入多于 {MAX_CJK_FALLBACK_FONTS} 个可精确匹配的面，实得 {}",
        entries.len()
    );
    let fonts_xml = entries
        .iter()
        .fold(String::new(), |mut fonts_xml, (filename, index)| {
            write!(
                fonts_xml,
                r#"<font weight="400" style="normal" index="{index}">{filename}</font>"#
            )
            .expect("写入 String 不会失败");
            fonts_xml
        });
    let xml = format!(
        r#"<familyset version="23"><family lang="zh-Hans">{fonts_xml}</family></familyset>"#
    );
    let ids = font_db::match_fonts_xml_fallbacks(
        &font_database,
        &crate::render::font::font_db::parse_fonts_xml_document(&xml).families,
        "zh-CN",
        MAX_CJK_FALLBACK_FONTS,
    );
    assert_eq!(
        ids.len(),
        MAX_CJK_FALLBACK_FONTS,
        "回退层必须截断到上限：{ids:?}"
    );
    let first_filename = &entries[0].0;
    let first_index = entries[0].1;
    let expected_first = font_database
        .faces()
        .find(|face| {
            face.index == first_index
                && crate::render::font::font_db::face_source_path(face)
                    .and_then(|path| path.file_name().and_then(|name| name.to_str()))
                    .is_some_and(|name| name == first_filename.as_str())
        })
        .map(|face| face.id)
        .expect("首个条目对应的面必须存在");
    assert_eq!(ids[0], expected_first, "截断必须保留 xml 顺序的前若干个");
}

#[test]
fn fonts_xml_index_match_resolves_exact_face() {
    let (font_database, filename, index) = cjk_font_db_with_ttc_face();
    let xml = format!(
        r#"<familyset version="23"><family lang="zh-Hans"><font weight="400" style="normal" index="{index}">{filename}</font></family></familyset>"#
    );
    let ids = font_db::match_fonts_xml_fallbacks(
        &font_database,
        &crate::render::font::font_db::parse_fonts_xml_document(&xml).families,
        "zh-CN",
        3,
    );
    assert_eq!(ids.len(), 1, "exact (filename, index) hit expected");
    let face = font_database.face(ids[0]).expect("matched face exists");
    assert_eq!(face.index, index, "TTC index must match fonts.xml");
    let matched_name = crate::render::font::font_db::face_source_path(face)
        .expect("matched face must be file-backed")
        .file_name()
        .and_then(|name| name.to_str())
        .expect("file-backed face has a name");
    assert_eq!(matched_name, filename);
}

#[test]
fn fonts_xml_missing_file_falls_back_to_scan() {
    // 文件名未知：无精确命中，调用方改由扫描结果填充。
    let (font_database, _, _) = cjk_font_db_with_ttc_face();
    let xml = r#"<familyset version="23"><family lang="zh-Hans"><font index="2">NoSuchFont-Regular.ttc</font></family></familyset>"#;
    let ids = font_db::match_fonts_xml_fallbacks(
        &font_database,
        &crate::render::font::font_db::parse_fonts_xml_document(xml).families,
        "zh-CN",
        3,
    );
    assert!(
        ids.is_empty(),
        "unknown file must yield no exact hit: {ids:?}"
    );
}

#[test]
fn fonts_xml_duplicate_entries_deduplicated() {
    // 真机形态：zh-Hans 链内同一文件多 weights 同 index 重复出现，
    // 首位命中后后续重复必须去重（真机 Sans index=2 出现 9 次只取 1 个）。
    let (font_database, filename, index) = cjk_font_db_with_ttc_face();
    let xml = format!(
        r#"<familyset version="23"><family lang="zh-Hans"><font weight="100" style="normal" index="{index}">{filename}</font><font weight="400" style="normal" index="{index}">{filename}</font><font weight="900" style="normal" index="{index}">{filename}</font></family></familyset>"#
    );
    let ids = font_db::match_fonts_xml_fallbacks(
        &font_database,
        &crate::render::font::font_db::parse_fonts_xml_document(&xml).families,
        "zh-CN",
        3,
    );
    assert_eq!(
        ids.len(),
        1,
        "repeated (filename, index) entries must deduplicate: {ids:?}"
    );
    let face = font_database.face(ids[0]).expect("matched face exists");
    assert_eq!(face.index, index, "TTC index must match fonts.xml");
}

#[test]
fn fonts_xml_result_order_follows_xml_order() {
    // 真机形态：zh-Hans 链 Sans 在前 Serif 在后，返回顺序必须跟随
    // xml 顺序（首位胜出），而非数据库加载顺序。
    let mut font_database = fontdb::Database::new();
    assert!(
        try_load_cjk_fonts(&mut font_database),
        "CJK fonts must load (run inside nix develop)"
    );
    let mut faces: Vec<(String, u32)> = Vec::new();
    for face in font_database.faces() {
        let path = match &face.source {
            fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _) => path,
            fontdb::Source::Binary(_) => continue,
        };
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let is_ttc = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("ttc"));
        if is_ttc && !faces.iter().any(|(_, index)| *index == face.index) {
            faces.push((name.to_string(), face.index));
        }
        if faces.len() == 2 {
            break;
        }
    }
    assert_eq!(
        faces.len(),
        2,
        "TTC must expose two distinct faces for order test"
    );
    let (first_filename, first_index) = &faces[0];
    let (second_filename, second_index) = &faces[1];
    let xml = format!(
        r#"<familyset version="23"><family lang="zh-Hans"><font weight="400" style="normal" index="{first_index}">{first_filename}</font><font weight="400" style="normal" index="{second_index}">{second_filename}</font></family></familyset>"#
    );
    let ids = font_db::match_fonts_xml_fallbacks(
        &font_database,
        &crate::render::font::font_db::parse_fonts_xml_document(&xml).families,
        "zh-CN",
        3,
    );
    assert_eq!(ids.len(), 2, "both entries must resolve: {ids:?}");
    assert_eq!(
        font_database.face(ids[0]).expect("first face exists").index,
        *first_index,
        "first result must follow the first xml entry"
    );
    assert_eq!(
        font_database
            .face(ids[1])
            .expect("second face exists")
            .index,
        *second_index,
        "second result must follow the second xml entry"
    );
}

#[test]
fn maple_mono_primary_skips_cjk_fallback() {
    // Maple Mono NF CN 自带 CJK 字形：作为主字体时必须直接覆盖 CJK，
    // 不产生回退层（spec：跳过路径）。CJK 与拉丁文走同一缓存，
    // CJK 渲染速度与拉丁文持平（无逐字形回退扫描）。
    let mut maple_db = fontdb::Database::new();
    let font_path = find_maple_mono_font(&mut maple_db)
        .expect("Maple Mono must be present (run inside nix develop)");
    let mut pipeline = FontPipeline::new(512, 512, 14.0);
    let family = pipeline
        .load_font_file(&font_path)
        .expect("maple mono loads");
    assert!(
        pipeline.set_font_family(&family, &[]),
        "maple mono selectable as primary"
    );
    pipeline.set_system_locale("zh-CN");
    assert!(
        pipeline.cjk_fallback_names().is_empty(),
        "CJK-capable primary must skip fallback, got: {:?}",
        pipeline.cjk_fallback_names()
    );
    let latin = pipeline.glyph_information('A').expect("latin resolves");
    let cjk = pipeline.glyph_information('中').expect("CJK resolves");
    assert!(latin.width > 0 && cjk.width > 0);
    // 第二遍必须命中缓存（不再重复回退扫描）。
    let latin_again = pipeline.glyph_information('A').expect("latin cached");
    let cjk_again = pipeline.glyph_information('中').expect("CJK cached");
    assert_eq!(latin.width, latin_again.width);
    assert_eq!(cjk.width, cjk_again.width);
}

#[test]
fn atlas_defrag_recovers_from_full_atlas() {
    let mut pipeline = FontPipeline::new(64, 64, 14.0);
    let mut successes = 0u32;
    for cp in 0x4E00u32..0x4F00u32 {
        if let Some(ch) = char::from_u32(cp)
            && pipeline
                .glyph_information(ch)
                .is_some_and(|glyph_info| glyph_info.width > 0)
        {
            successes += 1;
        }
    }
    assert!(
        successes > 0,
        "should have inserted at least some CJK glyphs"
    );
    let bitmap = pipeline.atlas_bitmap();
    assert!(
        bitmap.iter().any(|&byte| byte != 0),
        "atlas should have content after defrag"
    );
}

/// 重入的重建必须被跳过：重建过程中再次分配失败时，嵌套重建只会重复工作并
/// 可能递归到缓存字形数那么深。
#[test]
fn reentrant_atlas_rebuild_is_skipped() {
    let mut pipeline = FontPipeline::new(64, 64, 14.0);
    assert!(pipeline.glyph_information('A').is_some());
    let generation = pipeline.atlas_generation();

    pipeline.rebuilding_atlas.set(true);
    pipeline.rebuild_atlas();
    pipeline.rebuilding_atlas.set(false);

    assert_eq!(
        generation,
        pipeline.atlas_generation(),
        "重入的重建必须直接返回，不得重置图集或推进代际"
    );
}

/// 回归钉：全库扫描的结论必须被记住——同一个码位只扫一次全库。
///
/// `find_glyph_anywhere` 要遍历 fontdb 全部 face 并逐个 `with_face_data` 重建
/// charmap，是毫秒级开销。没装 CJK 回退层时（设备上「主字体已覆盖 CJK」即走
/// 这条路）全库扫描是唯一出路，而扫描结论原先只写进 `cjk_glyph_cache`——那张表
/// 恰恰在「没装回退层」时不被读，于是同一个码位每出现一次就重扫一次。
/// 真机实测：同一个 U+23CE 被扫了 9 次，单帧构建因此多花 128ms。
///
/// 判别力：数扫描次数（`scan_count`），而不只是看缓存里有没有键——「记了」与
/// 「没重扫」是两回事，后者才是这条回归钉要钉住的行为。
#[test]
fn database_scan_conclusion_is_reused_for_the_same_codepoint() {
    let mut pipeline = FontPipeline::new(512, 512, 14.0);
    assert!(
        pipeline.set_font_family("Liberation Mono", &[]),
        "switch to Liberation Mono"
    );
    // 前置：本用例走的是「全库扫描」这条路——主字体不覆盖该符号，且没有回退层。
    pipeline.cjk_fallback_ids.clear();
    let primary = pipeline.font_id.expect("primary font");
    let symbol = '▶';
    assert!(
        !crate::render::font::font_db::face_covers(pipeline.font_system.db(), primary, symbol),
        "前置：主字体必须不覆盖该符号，否则走不到全库扫描"
    );

    pipeline.glyph_information(symbol);
    assert_eq!(pipeline.scan_count, 1, "第一次解析必须扫一次全库");
    assert!(
        pipeline.caches.cjk_glyph_cache.contains(&symbol),
        "扫描结论必须入解析结论缓存"
    );

    pipeline.glyph_information(symbol);
    assert_eq!(pipeline.scan_count, 1, "同一码位再次解析不得重扫全库");

    // 合成运行（粗体）用的是同一个字形号：结论表与样式无关，同样不得重扫。
    pipeline.glyph_information_styled(symbol, true, false);
    assert_eq!(pipeline.scan_count, 1, "合成运行同样不得重扫全库");
}

/// 回归钉：Nerd Font 主字体里的私用区真字形不得触发全库扫描。
///
/// 私用区字形号非 0 不代表不是豆腐块，原实现因此对每个私用区码位都走回退链
/// 与全库扫描。真机实测：一屏 yazi 图标（Maple Mono NF CN 主字体）因此多花
/// 98ms。判据是主字体字形与 `.notdef` 位图不同——不同即真字形，可直接采用。
#[test]
fn nerd_font_private_use_glyph_skips_database_scan() {
    let mut font_database = fontdb::Database::new();
    let font_path = find_maple_mono_font(&mut font_database)
        .expect("Maple Mono must be present (run inside nix develop)");
    let mut pipeline = FontPipeline::new(512, 512, 14.0);
    let family = pipeline.load_font_file(&font_path).expect("maple loads");
    assert!(pipeline.set_font_family(&family, &[]));
    pipeline.set_system_locale("zh-CN");
    pipeline.scan_count = 0;

    // U+F015（nf-fa-home）在 Maple Mono NF CN 里是真字形。
    let icon = pipeline
        .glyph_information('\u{F015}')
        .expect("Nerd Font icon resolves");
    assert!(icon.width > 0 && icon.height > 0);
    assert_eq!(
        pipeline.scan_count, 0,
        "real private-use glyph must not scan the database"
    );

    // 结论入解析缓存：再次查询不重新光栅化，也不扫描。
    let again = pipeline.glyph_information('\u{F015}').expect("cached");
    assert_eq!((again.width, again.height), (icon.width, icon.height));
    assert_eq!(pipeline.scan_count, 0);

    // 主字体没有的私用区码位仍须走扫描（不能被当成真字形）。
    pipeline.scan_count = 0;
    assert!(pipeline.glyph_information('\u{F8FF}').is_some());
    assert!(
        pipeline.scan_count > 0,
        "unmapped private-use glyph must still scan the database"
    );
}

/// `bitmaps_equal` 只比像素，不比图集位置：不同位置上的同形位图必须判等。
#[test]
fn bitmap_equality_ignores_atlas_position_but_not_pixels() {
    // 2×2 像素的图集：两个 1×1 字形分别落在 (0,0) 与 (1,1)。
    let mut bitmap = vec![0u8; 2 * 2 * ATLAS_BYTES_PER_PIXEL];
    bitmap[0..4].copy_from_slice(&[1, 2, 3, 4]);
    bitmap[(3 * ATLAS_BYTES_PER_PIXEL)..(4 * ATLAS_BYTES_PER_PIXEL)].copy_from_slice(&[1, 2, 3, 4]);
    let placement = swash::zeno::Placement {
        left: 0,
        top: 0,
        width: 1,
        height: 1,
    };
    let first = GlyphInfo {
        atlas_x: 0,
        atlas_y: 0,
        width: 1,
        height: 1,
        placement,
        allocation_id: None,
        is_color: false,
        premultiplied_alpha: false,
        character: 'a',
    };
    let second = GlyphInfo {
        atlas_x: 1,
        atlas_y: 1,
        ..first.clone()
    };
    assert!(super::super::pipeline::bitmaps_equal(
        &bitmap, 2, &first, &second
    ));

    bitmap[(3 * ATLAS_BYTES_PER_PIXEL) + 3] = 9;
    assert!(!super::super::pipeline::bitmaps_equal(
        &bitmap, 2, &first, &second
    ));
}

/// VS16 必须换到 emoji 呈现：主字体里的单色字形会把 emoji 抢走。
///
/// 判别力：没有 span 时 `❤` 与 `❤️` 整形出同一个单色字形、同一个字体 id
/// （实测如此），断言字体 id 不同即钉住「变体选择符真的生效」。
#[test]
fn vs16_switches_to_the_emoji_presentation_font() {
    let mut pipeline = FontPipeline::new(512, 512, 14.0);
    // 主字体显式钉住：宿主等宽面的枚举顺序随文件系统扫描顺序变化，不钉住时
    // 主字体可能落在不覆盖 emoji 基础字符的面（如 Liberation Mono）上。
    // DejaVu Sans Mono 由开发环境的字体集保证存在。
    assert!(
        pipeline.set_font_family("DejaVu Sans Mono", &[]),
        "DejaVu Sans Mono must be present (run inside nix develop)"
    );
    let primary = pipeline.font_id.expect("宿主字体库应有主字体面");
    // 取一个主字体确实覆盖的基础字符：宿主等宽字体不必覆盖全部 emoji 基础字符。
    let base = ['\u{2764}', '\u{2600}', '\u{2699}']
        .into_iter()
        .find(|character| {
            let run = pipeline.shape_run_styled(&character.to_string(), false, false);
            run.len() == 1 && run[0].font_id == primary
        })
        .expect("宿主等宽字体应至少覆盖一个 emoji 基础字符");
    let text_run = pipeline.shape_run_styled(&base.to_string(), false, false);
    let emoji_run = pipeline.shape_run_styled(&format!("{base}\u{FE0F}"), false, false);
    assert_ne!(
        text_run[0].font_id, emoji_run[0].font_id,
        "U+FE0F 必须把 {base:?} 换到 emoji 呈现的字体"
    );
}

/// 整形字形直查必须带上簇的基础字符：COLR v1 的平台补充光栅按码位请求，
/// 丢成 NUL 就光栅不出彩色字形，图集重建后也会消失。
#[test]
fn shaped_glyph_lookup_keeps_the_cluster_character() {
    let mut pipeline = FontPipeline::new(512, 512, 14.0);
    let shaped = pipeline.shape_run_styled("\u{2764}\u{FE0F}", false, false);
    let glyph = shaped.first().expect("VS16 簇必须整形出字形");
    let info = pipeline
        .glyph_information_for_glyph(glyph.font_id, glyph.glyph_id, '\u{2764}')
        .expect("整形字形必须可光栅化");
    assert_eq!(
        info.character, '\u{2764}',
        "COLR v1 平台光栅按码位请求，字符不得丢成 NUL"
    );
}
