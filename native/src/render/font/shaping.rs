//! 文本整形：接入 cosmic-text 以支持单码位整形与复杂文种叠加（按格渲染，不跨单元连字）。
use std::sync::Arc;

use super::{
    FontPipeline, ShapedGlyphInfo,
    glyph_cache::{ShapeKey, ShapeText},
};
use unicode_script::{Script, UnicodeScript};

/// 需要挂 CJK 回退族的文字：判定走 UAX #24 `Script` 属性而非硬编码码点区间，
/// 随 `unicode-script` 的 Unicode 版本更新自动跟进（如扩展 G/H 区）。
/// 兼容/半角符号区（U+3000..U+303F CJK 符号标点、U+FF00..U+FFEF 半角全角形）
/// 的 `Script` 多为 `Common` 而非 `Han`，仍沿用旧区间语义保留。
fn needs_cjk_fallback(character: char) -> bool {
    matches!(
        character.script(),
        Script::Han
            | Script::Hiragana
            | Script::Katakana
            | Script::Hangul
            | Script::Bopomofo
            | Script::Yi
            | Script::Tangut
            | Script::Khitan_Small_Script
            | Script::Nushu
    ) || matches!(
        character as u32,
        0x3000..=0x303F | 0xFF00..=0xFFEF
    )
}

/// 含 VS16（U+FE0F）的簇的字节区间：从基础字符起，到变体选择符结束。
///
/// 变体选择符单独成区没有意义——它修饰的是前一个字符，两者必须落在同一 span。
fn emoji_presentation_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut previous_start = 0;
    for (index, character) in text.char_indices() {
        if character == '\u{FE0F}' {
            ranges.push(previous_start..index + character.len_utf8());
        }
        previous_start = index;
    }
    ranges
}

/// 不占字形位的字符：ZWJ/ZWNJ、变体选择符与 emoji 肤色修饰符。
///
/// 前两者连接/修饰相邻字符；肤色修饰符（U+1F3FB..U+1F3FF）修饰前一个 emoji，
/// 多数字体把它并进基础字形。若把它当作独立字形位，紧跟其后的第二个 emoji
/// 就会拿到修饰符的字符，COLR 平台光栅遂把第二个 emoji 画成肤色修饰符。
fn is_glyph_joiner(character: char) -> bool {
    matches!(character, '\u{200C}' | '\u{200D}' | '\u{FE0E}' | '\u{FE0F}')
        || matches!(character as u32, 0x1F3FB..=0x1F3FF)
}

/// 一个簇的可见字符（连接符不占字形位），供逐字形归属源字符。
fn cluster_visible_characters(cluster: &str) -> impl Iterator<Item = char> + '_ {
    cluster
        .chars()
        .filter(|character| !is_glyph_joiner(*character))
}

/// cosmic-text Metrics 的行高倍数。
const DEFAULT_LINE_HEIGHT_RATIO: f32 = 1.2;

/// 等效无限的整形缓冲宽度。
const INFINITE_BUFFER_WIDTH: f32 = 999_999.0;

impl FontPipeline {
    /// 按当前样式整形一段文本，返回逐字形的推进量与位图偏移。
    ///
    /// 不带样式变体时等价于 `shape_run_styled(text, false, false)`。
    pub fn shape_run(&mut self, text: &str) -> Arc<[ShapedGlyphInfo]> {
        self.shape_run_styled(text, false, false)
    }

    /// 按单元的粗体/斜体选择同族字面；字形缓存键包含这两个维度。
    ///
    /// 返回共享切片：缓存命中时只克隆 `Arc`，不再逐单元复制字形数组。
    pub fn shape_run_styled(
        &mut self,
        text: &str,
        bold: bool,
        italic: bool,
    ) -> Arc<[ShapedGlyphInfo]> {
        if text.is_empty() {
            return Arc::from([]);
        }
        // VS16（U+FE0F）要求 emoji 呈现：主字体常带单色字形，整形不会为变体
        // 选择符换字体，故含 VS16 的簇必须显式挂上 emoji 族。
        let emoji_ranges = emoji_presentation_ranges(text);
        #[cfg(target_os = "android")]
        if !emoji_ranges.is_empty() && !self.emoji_faces_checked && {
            self.emoji_faces_checked = true;
            super::font_db::load_emoji_faces(self.font_system.db_mut())
        } {
            // 新字面让回退代际推进：旧整形缓存随之失配（键含代际）。
            self.fallback_generation = self.fallback_generation.wrapping_add(1);
            self.clear_identity_caches();
        }
        // 整形结果依赖字号/字体/光栅缩放/回退层：单文本键在任一维度
        // 变化时串味（旧字号的 glyph_id 与 x 偏移被复用，“d 像 a”类错字）。
        let shape_key = ShapeKey {
            text: ShapeText::new(text),
            font_size_bits: self.font_size.to_bits(),
            raster_scale_bits: self.raster_scale.to_bits(),
            font_id: self.font_id,
            fallback_generation: self.fallback_generation,
            bold,
            italic,
        };
        if let Some(cached) = self.caches.shape_cache.get(&shape_key) {
            return Arc::clone(cached);
        }

        // 布局单位必须是**光栅像素**：`x_offset`/`y_offset` 被 cell_builder 直接加到
        // 四边形原点上，而原点是 `cell_metrics() * raster_scale` 得来的物理像素。
        // 用逻辑字号整形会让高密度屏上的组合标记/ZWJ 叠加层偏移一个 raster_scale 倍。
        // 缓存键本就含 raster_scale，键值语义与此处一致。
        let raster_size = self.font_size * self.raster_scale;
        let metrics =
            cosmic_text::Metrics::new(raster_size, raster_size * DEFAULT_LINE_HEIGHT_RATIO);
        let mut buffer = self.shaping_buffer.take().unwrap_or_else(|| {
            let mut reused_buffer = cosmic_text::Buffer::new_empty(metrics);
            reused_buffer.set_size(Some(INFINITE_BUFFER_WIDTH), None);
            reused_buffer
        });
        buffer.set_metrics(metrics);
        buffer.set_size(Some(INFINITE_BUFFER_WIDTH), None);

        let family_name = self.default_font_name();
        let family = if family_name.is_empty() {
            cosmic_text::Family::Monospace
        } else {
            cosmic_text::Family::Name(&family_name)
        };
        let weight = if bold {
            cosmic_text::Weight::BOLD
        } else {
            cosmic_text::Weight::NORMAL
        };
        let style = if italic {
            cosmic_text::Style::Italic
        } else {
            cosmic_text::Style::Normal
        };
        let attrs = cosmic_text::Attrs::new()
            .family(family)
            .weight(weight)
            .style(style);

        buffer.set_text(text, &attrs, cosmic_text::Shaping::Advanced, None);
        let emoji_families = if emoji_ranges.is_empty() {
            Vec::new()
        } else {
            super::font_db::emoji_family_names(self.font_system.db())
        };
        if !self.cjk_fallback_ids.is_empty() || !emoji_families.is_empty() {
            // 只对真正的 CJK 段挂回退族：整段 0..len 会让 "hello中文" 的拉丁
            // 部分也走回退整形（多花开销且 IME 命中不了缓存）。
            let mut cjk_ranges: Vec<std::ops::Range<usize>> = Vec::new();
            if !self.cjk_fallback_ids.is_empty() {
                let mut start: Option<usize> = None;
                for (byte_index, character) in text.char_indices() {
                    let is_cjk = needs_cjk_fallback(character);
                    if is_cjk {
                        if start.is_none() {
                            start = Some(byte_index);
                        }
                    } else if let Some(range_start) = start.take() {
                        cjk_ranges.push(range_start..byte_index);
                    }
                }
                if let Some(range_start) = start {
                    cjk_ranges.push(range_start..text.len());
                }
            }
            if !cjk_ranges.is_empty() || !emoji_families.is_empty() {
                let font_database = self.font_system.db();
                let mut list = cosmic_text::AttrsList::new(&attrs);
                // 倒序挂 span：AttrsList 的重叠区间后者覆盖前者，而光栅侧的回退链
                // （pipeline.rs 的 FALLBACK_HIT）是首个命中即返回。正序会让整形挑中
                // 优先级最低的那个族，与实际光栅的字体不同——叠加层于是按错误的
                // 字形度量定位。倒序后整形侧同样是「首个命中」。
                for &fallback_id in self.cjk_fallback_ids.iter().rev() {
                    if let Some(face) = font_database.face(fallback_id)
                        && let Some((fallback_name, _)) = face.families.first()
                    {
                        for range in &cjk_ranges {
                            list.add_span(
                                range.clone(),
                                &cosmic_text::Attrs::new()
                                    .family(cosmic_text::Family::Name(fallback_name))
                                    .weight(weight)
                                    .style(style),
                            );
                        }
                    }
                }
                // emoji span 最后挂：与 CJK 段重叠时（如 emoji 落在 CJK 区间内）
                // 后者覆盖前者，emoji 呈现优先。
                for family_name in &emoji_families {
                    for range in &emoji_ranges {
                        list.add_span(
                            range.clone(),
                            &cosmic_text::Attrs::new()
                                .family(cosmic_text::Family::Name(family_name))
                                .weight(weight)
                                .style(style),
                        );
                    }
                }
                for line in &mut buffer.lines {
                    line.set_attrs_list(list.clone());
                }
            }
        }
        buffer.shape_until_scroll(&mut self.font_system, false);

        let mut result: Vec<ShapedGlyphInfo> = Vec::new();
        for run in buffer.layout_runs() {
            let mut cluster_range: Option<(usize, usize)> = None;
            let mut visible_characters: Vec<char> = Vec::new();
            let mut index_in_cluster = 0usize;
            for glyph in run.glyphs.iter() {
                if cluster_range != Some((glyph.start, glyph.end)) {
                    cluster_range = Some((glyph.start, glyph.end));
                    visible_characters =
                        cluster_visible_characters(text.get(glyph.start..glyph.end).unwrap_or(""))
                            .collect();
                    index_in_cluster = 0;
                }
                let character = visible_characters.get(index_in_cluster).copied();
                index_in_cluster += 1;
                result.push(ShapedGlyphInfo {
                    character,
                    glyph_id: glyph.glyph_id,
                    font_id: glyph.font_id,
                    pen_x: glyph.x,
                    advance_width: glyph.w,
                    // 上游 offset 以字号为单位，物理位置为 `x + font_size * x_offset`；
                    // 下游直接加到物理像素原点，故在此一次性换算。
                    x_offset: glyph.x + glyph.x_offset * glyph.font_size,
                    // 上游物理坐标为 `y - font_size * y_offset`。
                    y_offset: -glyph.y_offset * glyph.font_size,
                });
            }
        }
        let result: Arc<[ShapedGlyphInfo]> = result.into();

        self.shaping_buffer = Some(buffer);
        self.caches.shape_cache.put(shape_key, Arc::clone(&result));
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small_pipeline() -> FontPipeline {
        FontPipeline::new(512, 512, 12.0)
    }

    fn advance(glyphs: &[ShapedGlyphInfo]) -> f32 {
        glyphs.iter().map(|glyph| glyph.advance_width).sum()
    }

    #[test]
    fn empty_text_shapes_to_nothing() {
        let mut pipeline = small_pipeline();
        assert!(pipeline.shape_run("").is_empty());
    }

    #[test]
    fn ascii_text_produces_glyphs() {
        let mut pipeline = small_pipeline();
        let glyphs = pipeline.shape_run("Hello");
        assert!(!glyphs.is_empty(), "ASCII 'Hello' must shape to glyphs");
        let mut prev_x = 0.0f32;
        for glyph in glyphs.iter() {
            assert!(glyph.pen_x >= prev_x, "glyph x must not go backwards");
            prev_x = glyph.pen_x;
        }
    }

    /// 整形输出（推进宽度与叠加层偏移）必须是**光栅像素**：`cell_builder` 把
    /// `x_offset`/`y_offset` 直接加到 `cell_metrics() * raster_scale` 得来的
    /// 物理像素原点上。用逻辑字号整形会让高密度屏上的组合标记/ZWJ 叠加层
    /// 偏移一个 `raster_scale` 倍。缓存键含 `raster_scale`，键值语义与此处一致。
    #[test]
    fn shaping_advances_in_raster_pixels() {
        let mut pipeline = small_pipeline();
        pipeline.set_raster_scale(1.0);
        let at_one = advance(&pipeline.shape_run("Hello"));
        pipeline.set_raster_scale(2.0);
        let at_two = advance(&pipeline.shape_run("Hello"));
        assert!(at_one > 0.0, "baseline advance must be non-zero");
        assert!(
            (at_two - 2.0 * at_one).abs() < 0.5 * at_one,
            "advance must double with raster_scale (1x={at_one}, 2x={at_two})",
        );
    }

    #[test]
    fn shaping_results_are_cached() {
        let mut pipeline = small_pipeline();
        let first = pipeline.shape_run("cache me");
        assert!(!first.is_empty());
        let second = pipeline.shape_run("cache me");
        assert_eq!(first, second, "cached shape must equal first shape");
    }

    #[test]
    fn combining_cluster_shapes_to_positioned_glyphs() {
        let mut pipeline = small_pipeline();
        // 组合字符簇须能整形并进入整形缓存（渲染簇路径依赖此）。
        let cluster = "e\u{301}";
        let glyphs = pipeline.shape_run(cluster);
        assert!(!glyphs.is_empty(), "combining cluster must shape to glyphs");
        let cached = pipeline.shape_run(cluster);
        assert_eq!(glyphs, cached, "cluster shape must come from cache");
    }

    /// 连接符不占字形位：ZWJ 序列的第二个字形归属第二个 emoji，而不是基础字符。
    #[test]
    fn cluster_characters_skip_joiners() {
        assert_eq!(
            cluster_visible_characters("👩\u{200D}💻").collect::<Vec<_>>(),
            vec!['👩', '💻']
        );
        assert_eq!(
            cluster_visible_characters("\u{2764}\u{FE0F}").collect::<Vec<_>>(),
            vec!['\u{2764}']
        );
        assert_eq!(
            cluster_visible_characters("e\u{301}").collect::<Vec<_>>(),
            vec!['e', '\u{301}']
        );
        // 肤色修饰符修饰前一个 emoji，不占字形位：否则第二个 emoji 会拿到它。
        assert_eq!(
            cluster_visible_characters("👩🏽‍💻").collect::<Vec<_>>(),
            vec!['👩', '💻']
        );
        assert_eq!(
            cluster_visible_characters("👍🏽").collect::<Vec<_>>(),
            vec!['👍']
        );
    }

    /// 多字形簇的后续字形带累计水平位置；叠加层只加字面偏移会全部叠回起点。
    #[test]
    fn multi_glyph_cluster_preserves_advance_position() {
        let mut pipeline = small_pipeline();
        let glyphs = pipeline.shape_run("👩‍👩");
        assert!(
            glyphs.len() > 1,
            "ZWJ 序列必须整形为多个字形，实际 {} 个",
            glyphs.len()
        );
        assert!(
            glyphs[1].x_offset >= glyphs[0].advance_width,
            "后续字形必须落在首字形推进之后，实际 x_offset={} w={}",
            glyphs[1].x_offset,
            glyphs[0].advance_width
        );
        assert_eq!(
            glyphs[1].character,
            Some('👩'),
            "第二个字形必须归属簇内第二个可见字符，而不是缺省成基础字符的 NUL"
        );
    }

    /// 中英混排必须逐字成字形，且笔位按文本顺序前进。
    ///
    /// 判据不是「没 panic」也不是「有字形」——那两样都放得过宽：整形器把三个
    /// 字符塞进一个字形、或把中文字形排到拉丁字形之前，屏幕上都是乱码。这里
    /// 钉的是**逐字对应**与**笔位单调**：字形个数等于字符数，笔位严格递增，
    /// 且中文字形的推进量不得窄于拉丁字形（终端里 CJK 占两格）。
    #[test]
    fn cjk_mixed_text_shapes_one_glyph_per_character() {
        let mut pipeline = small_pipeline();
        let glyphs = pipeline.shape_run("A中B");
        assert_eq!(
            glyphs.len(),
            3,
            "「A中B」必须整形成三个字形，实际 {} 个",
            glyphs.len()
        );
        assert!(
            glyphs[0].pen_x.abs() < 0.001,
            "首个字形的笔位必须从 0 起，实际 {}",
            glyphs[0].pen_x
        );
        for pair in glyphs.windows(2) {
            assert!(
                pair[1].pen_x >= pair[0].pen_x + pair[0].advance_width,
                "后一个字形必须落在前一字形推进之后：pen_x={}，前一推进={}",
                pair[1].pen_x,
                pair[0].advance_width
            );
        }
        assert!(
            glyphs[1].advance_width > glyphs[0].advance_width,
            "中文字形推进量 {} 必须宽于拉丁字形的 {}",
            glyphs[1].advance_width,
            glyphs[0].advance_width
        );
    }

    #[test]
    fn cjk_fallback_covers_cjk_scripts_not_just_legacy_ranges() {
        // 旧硬编码区间漏掉扩展区：库判定须覆盖，拉丁须排除，
        // 兼容符号区沿用旧语义保留。
        for character in [
            '中', 'あ', 'ア', '한', 'ㄅ', 'ꆈ', '𠀋', '𗀀', '𘬀', '𛅰', '々', 'Ａ',
        ] {
            assert!(
                needs_cjk_fallback(character),
                "{character:?} (U+{:04X}) must need CJK fallback",
                character as u32
            );
        }
        for character in ['A', 'é', ' ', 'α'] {
            assert!(
                !needs_cjk_fallback(character),
                "{character:?} must not need CJK fallback"
            );
        }
    }

    #[test]
    fn shape_cache_invalidated_by_font_size_change() {
        const SAMPLE_TEXT: &str = "Hello";
        const SCALED_FONT_SIZE: f32 = 28.0;
        let mut pipeline = small_pipeline();
        let before = pipeline.shape_run(SAMPLE_TEXT);
        assert!(!before.is_empty(), "baseline shape must produce glyphs");
        pipeline.set_font_size_in_place(SCALED_FONT_SIZE);
        let after = pipeline.shape_run(SAMPLE_TEXT);
        assert!(!after.is_empty(), "resized shape must produce glyphs");
        assert!(
            advance(&after) > advance(&before),
            "larger font must advance wider (before={}, after={})",
            advance(&before),
            advance(&after)
        );
        let cached = pipeline.shape_run(SAMPLE_TEXT);
        assert_eq!(after, cached, "resized shape must come from cache");
    }

    #[test]
    fn shape_cache_key_distinguishes_font_size() {
        // 同文本不同字号必须命中不同缓存条目：单文本键在字号切换
        // 时串味（旧字号的 glyph_id 与 x 偏移被复用，“d 像 a”类错字）。
        // set_font_size_in_place 本来就清缓存；这里验证键本身携带维度，
        // 即使不清缓存也不会串味。
        let mut pipeline = small_pipeline();
        let before = pipeline.shape_run("Hello");
        assert!(!before.is_empty());
        let key_small = ShapeKey {
            text: ShapeText::new("Hello"),
            font_size_bits: pipeline.font_size.to_bits(),
            raster_scale_bits: pipeline.raster_scale.to_bits(),
            font_id: pipeline.font_id,
            fallback_generation: pipeline.fallback_generation,
            bold: false,
            italic: false,
        };
        pipeline.font_size = 28.0;
        let key_large = ShapeKey {
            text: ShapeText::new("Hello"),
            font_size_bits: pipeline.font_size.to_bits(),
            raster_scale_bits: pipeline.raster_scale.to_bits(),
            font_id: pipeline.font_id,
            fallback_generation: pipeline.fallback_generation,
            bold: false,
            italic: false,
        };
        assert_ne!(key_small, key_large, "shape key must distinguish font size");
        let after = pipeline.shape_run("Hello");
        assert!(
            advance(&after) > advance(&before),
            "larger font must advance wider without reusing stale shaping"
        );
        assert_eq!(
            pipeline.caches.shape_cache.len(),
            2,
            "both sizes must coexist as distinct entries when the cache is not cleared"
        );
        let _ = key_small;
    }

    /// 同一簇的常规、粗体、斜体整形不得共用缓存条目。
    #[test]
    fn shape_cache_key_distinguishes_style() {
        let mut pipeline = small_pipeline();
        let _ = pipeline.shape_run_styled("e\u{301}", false, false);
        let _ = pipeline.shape_run_styled("e\u{301}", true, false);
        let _ = pipeline.shape_run_styled("e\u{301}", false, true);
        let styles: Vec<(bool, bool)> = pipeline
            .caches
            .shape_cache
            .iter()
            .filter(|(key, _)| key.text.as_str() == "e\u{301}")
            .map(|(key, _)| (key.bold, key.italic))
            .collect();
        assert_eq!(styles.len(), 3, "三种样式必须各占一条缓存");
        assert!(styles.contains(&(false, false)));
        assert!(styles.contains(&(true, false)));
        assert!(styles.contains(&(false, true)));
    }

    /// VS16 区间从基础字符起算，覆盖变体选择符本身。
    #[test]
    fn emoji_presentation_ranges_group_the_base_with_vs16() {
        assert_eq!(emoji_presentation_ranges("a\u{FE0F}b"), vec![0..4]);
        assert_eq!(
            emoji_presentation_ranges("\u{2764}\u{FE0F}x\u{2600}\u{FE0F}"),
            vec![0..6, 7..13]
        );
        assert!(emoji_presentation_ranges("no selector").is_empty());
    }
}
