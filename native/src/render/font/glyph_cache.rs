//! 字形的 LRU 缓存：glyph id 与整形结果。独立于 `FontPipeline` 以便单独测试淘汰策略。
use std::num::NonZeroUsize;

use super::{
    ASCII_UPPER_BOUND, FACE_GLYPH_ID_CACHE_CAPACITY, FAILED_GLYPH_CACHE_CAPACITY,
    GLYPH_CACHE_CAPACITY, GLYPH_MEMO_CAPACITY, GlyphDraw, GlyphInfo, GlyphKey,
    OUTLINE_CACHE_CAPACITY, SHAPE_CACHE_CAPACITY, STYLE_FACE_CACHE_CAPACITY,
    UNRESOLVABLE_CACHE_CAPACITY,
};
use foldhash::fast::RandomState;
use lru::LruCache;
use std::collections::HashMap;

/// 内联键文本容量：字素簇上限 `MAX_GRAPHEME_CLUSTERS` 个码位、每码位至多 4 字节。
pub const SHAPE_TEXT_INLINE_CAPACITY: usize =
    crate::terminal::ghostty_terminal::MAX_GRAPHEME_CLUSTERS * 4;

/// 容量必须能放进 `ShapeText::Inline` 的 `len: u8`。
///
/// `ShapeText::new` 用 `u8::try_from(..).expect(..)` 记录长度：没有这条编译期断言，
/// 日后把 `MAX_GRAPHEME_CLUSTERS` 调过 63 就会在整形热路径上每单元 panic 一次。
const _: () = assert!(SHAPE_TEXT_INLINE_CAPACITY <= u8::MAX as usize);

/// 整形缓存键里的文本。
///
/// 生产路径只整形字素簇（不超过 [`SHAPE_TEXT_INLINE_CAPACITY`] 字节），内联进键
/// 可让逐单元缓存命中不做堆分配——此前每次查找都 `text.to_string()`，组合簇满屏
/// 时是每帧数百次分配的主体之一。直接整形长句（测试、基准）退回堆分配。
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum ShapeText {
    /// 内联文本；`len` 为有效字节数。
    Inline {
        bytes: [u8; SHAPE_TEXT_INLINE_CAPACITY],
        len: u8,
    },
    /// 超过内联容量的文本。
    Heap(Box<str>),
}

impl ShapeText {
    /// 从文本构造键内文本：短文本内联，长文本堆存。
    #[must_use]
    pub fn new(text: &str) -> Self {
        if text.len() <= SHAPE_TEXT_INLINE_CAPACITY {
            let mut bytes = [0u8; SHAPE_TEXT_INLINE_CAPACITY];
            bytes[..text.len()].copy_from_slice(text.as_bytes());
            Self::Inline {
                bytes,
                len: u8::try_from(text.len()).expect("内联容量不超过 u8::MAX"),
            }
        } else {
            Self::Heap(text.into())
        }
    }

    /// 键内文本的字符串视图。
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Inline { bytes, len } => {
                // 内联缓冲只由 `&str` 写入，切片必是合法 UTF-8。
                std::str::from_utf8(&bytes[..usize::from(*len)]).expect("内联文本来自 &str")
            }
            Self::Heap(text) => text,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
/// 整形结果缓存键：同一键对应同一份整形输出。
pub struct ShapeKey {
    /// 被整形的文本。
    pub text: ShapeText,
    /// 逻辑字号的精确位模式（不截断）。
    pub font_size_bits: u32,
    /// 光栅缩放的精确位模式（不截断）。
    pub raster_scale_bits: u32,
    /// 主字体 id；`None` 表示尚未选定字体。
    pub font_id: Option<fontdb::ID>,
    /// 回退代际：回退链变化后旧条目全部失效。
    pub fallback_generation: u64,
    /// 是否粗体。
    pub bold: bool,
    /// 是否斜体。
    pub italic: bool,
}
/// 各级 LRU 的统一类型：foldhash 替代默认 SipHash（键全是内部值，
/// 无哈希洪泛面；逐单元查表是发射段主成本之一）。
pub type FoldLruCache<K, V> = LruCache<K, V, RandomState>;

/// 建一个有界但不预分配的 LRU：`LruCache::new/with_hasher` 按容量
/// 预分配哈希表（各级容量合计三万余条，管线一建就付），而实际工作集
/// 远小于上限。先 unbounded 建空表再 `resize` 设上限：增长方向的
/// resize 不预留，表随实际条目几何增长。
fn bounded_lru<K: std::hash::Hash + Eq, V>(capacity: NonZeroUsize) -> FoldLruCache<K, V> {
    let mut cache = LruCache::unbounded_with_hasher(RandomState::default());
    cache.resize(capacity);
    cache
}

/// 字体管线的各级缓存。
pub struct GlyphCache {
    /// 字形缓存：光栅化结果 → 图集位置与度量。
    pub glyph_cache: FoldLruCache<GlyphKey, GlyphInfo>,
    /// 整形缓存：文本 → 逐字形的推进量与偏移。
    pub shape_cache: FoldLruCache<ShapeKey, std::sync::Arc<[super::ShapedGlyphInfo]>>,
    /// ASCII 快速路径：预分配的 ' '..'~' 字形 id 数组。
    pub ascii_glyph_ids: [Option<swash::GlyphId>; ASCII_UPPER_BOUND as usize],
    /// CJK 字形解析（字符 → 最终 `font_id` + `glyph_id`）。
    pub cjk_glyph_cache: FoldLruCache<char, (fontdb::ID, swash::GlyphId)>,
    /// 同族样式面解析（基础字体、bold、italic）→ 胜出面 id，需合成时为 None。
    /// 缓存可避免逐帧逐单元重跑 fontdb 的族/字重/样式查询：实测样式字形查询
    /// 约 20µs/单元，普通文本仅 0.2µs。
    pub style_face_cache: FoldLruCache<(fontdb::ID, bool, bool), Option<fontdb::ID>>,
    /// charmap 查询（面, 码点 → glyph id），避免逐帧重入 `with_face_data`
    /// （字体解压与 charmap 构建）。
    ///
    /// 样式面与 CJK 回退链共用：两者查的是同一件事（某个面能否解析某个码位），
    /// 键与值都相同，故不入两处。合成运行（粗体/斜体）逐帧重走回退链，
    /// 不入缓存则每帧每字都要重建一次 charmap。
    pub face_glyph_id_cache: FoldLruCache<(fontdb::ID, u32), swash::GlyphId>,
    /// 轮廓来源缓存（font id, glyph id, 光栅尺寸 → 是否轮廓）。
    /// swash scaler 构建 + Render 约 20µs/次，缓存后 CJK 解析降至约 0.2µs，
    /// 首屏构建次数从 400 降到约 3。键必须带光栅尺寸：embedded bitmap 只在
    /// 特定尺寸存在，同样 (font, gid) 在不同字号/缩放下结论可能相反。
    pub outline_cache: FoldLruCache<(fontdb::ID, swash::GlyphId, u32), bool>,
    /// 「库内无面能解析此码位」的负缓存：值恒为 `()`，只用作集合。
    ///
    /// 链条走到全库扫描仍找不到时记入，此后跳过一次「遍历 fontdb 全部 face 并逐个
    /// `with_face_data` 解压」的扫描——罕见汉字每帧一次是实打实的开销。
    ///
    /// 与 [`Self::cjk_glyph_cache`] 同批失效（`clear_identity_caches`，即换字体/
    /// 换 locale/换字号三处），故新增字体后不会留下永久误判。
    pub unresolvable_glyphs: FoldLruCache<char, ()>,
    /// 「此字形确定光栅不出图」的负缓存：键为字形键加码位，值恒为 `()`。
    ///
    /// 光栅化失败分两类：由（面、字形号、光栅尺寸、合成模式、码位）完全
    /// 决定者（零尺寸、超图集、彩色数据截断、COLR 平台无输出）每帧重试
    /// 只会得到同一结果，却要重付 swash 光栅化乃至 COLR 的 JNI 往返；
    /// 与图集状态有关者（分配失败）则可能下一帧就成功，MUST NOT 记入。
    /// 码位必须进键：COLR 平台光栅按码位请求，同一字形号配不同码位
    /// 结论可能相反。失效与 `unresolvable_glyphs` 同批（换字体/换 locale/
    /// 换字号/换缩放/装入字体文件），库里多了新面时旧结论不成立。
    pub failed_glyphs: FoldLruCache<(GlyphKey, char), ()>,
    /// 实际供出过字形的面，按首次命中顺序去重。`FontPipeline::font_info` 据此上报
    /// 「其他被使用字体」——符号族经全库扫描参与渲染，却不在 `cjk_fallback_ids` 里，
    /// 只按回退层上报会让实际渲染所用的面全部隐形。
    ///
    /// 与 `cjk_glyph_cache` 同批失效：换字体/换 locale/换字号后旧结论不再成立。
    /// 元素个数等于「当前库里有面的族数」，设备上常驻 3 个族（见 `FontPipeline::new`），
    /// 用户换族与 locale 补装各自追加，故线性查找的成本可忽略。
    pub used_faces: Vec<fontdb::ID>,
    /// 字形查表备忘：`(码位, 粗, 斜) → 发射记录`。
    ///
    /// 发射遍逐单元取字形，同一个字形在一屏里出现几十次；每次都走 LRU 查表
    /// （实测 ASCII 10ns、CJK 19ns）是发射段的主要成本。备忘表把一屏的
    /// 查表次数从「单元数」降到「不同字形数」，并把 UV 归一化一并做掉
    /// （逐单元现算 UV 要四次浮点除法）。
    ///
    /// 按图集代际作废：驱逐与重建会搬迁字形，旧 UV 不得再用；字面来源变化
    /// （换字体族、换 locale、装入字体文件）另行清空。
    pub glyph_memo: GlyphMemo,
}

/// 字形查表备忘：`(码位, 粗, 斜) → 发射记录`，按图集代际作废。
///
/// 键的位布局与预热遍的去重键一致：Unicode 标量值占低 21 位（上限 U+10FFFF），
/// 粗/斜各占 1 位。
/// ASCII 直查表大小：128 个码位 × 粗/斜四种组合。
const ASCII_MEMO_SLOTS: usize = 128 * 4;

pub struct GlyphMemo {
    /// 备忘表建立时的图集代际；与当前代际不符即整表作废。
    generation: u64,
    entries: HashMap<u32, GlyphDraw, RandomState>,
    /// ASCII 发射记录直查表：终端文本绝大多数是 ASCII，逐单元哈希查表
    /// （预热去重一次、发射备忘一次）是双倍白付；直查只需一次下标计算。
    /// 下标 = 码位 | 粗<<7 | 斜<<8，与 [`Self::key`] 的粗斜位同义。
    ascii: Box<[Option<GlyphDraw>; ASCII_MEMO_SLOTS]>,
}

impl Default for GlyphMemo {
    fn default() -> Self {
        Self {
            generation: 0,
            entries: HashMap::default(),
            ascii: Box::new([None; ASCII_MEMO_SLOTS]),
        }
    }
}

impl std::fmt::Debug for GlyphMemo {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GlyphMemo")
            .field("generation", &self.generation)
            .field("entries", &self.entries.len())
            .field(
                "ascii_filled",
                &self.ascii.iter().filter(|slot| slot.is_some()).count(),
            )
            .finish()
    }
}

impl GlyphMemo {
    /// 备忘表的键：码位 + 粗斜位。
    pub(crate) fn key(ch: char, bold: bool, italic: bool) -> u32 {
        ch as u32 | if bold { 1 << 21 } else { 0 } | if italic { 1 << 22 } else { 0 }
    }

    /// ASCII 键在直查表中的下标；非 ASCII 返回 `None` 走哈希表。
    fn ascii_slot(key: u32) -> Option<usize> {
        let codepoint = key & ((1 << 21) - 1);
        if codepoint >= 128 {
            return None;
        }
        let bold = (key >> 21) & 1;
        let italic = (key >> 22) & 1;
        Some((codepoint | (bold << 7) | (italic << 8)) as usize)
    }

    /// 取备忘条目；代际不符即整表作废后返回 `None`。
    ///
    /// 代际推进意味着图集内容被搬迁（驱逐或重建），备忘里的图集坐标全部作废。
    pub(crate) fn get(&mut self, generation: u64, key: u32) -> Option<GlyphDraw> {
        if self.generation != generation {
            self.clear(generation);
            return None;
        }
        match Self::ascii_slot(key) {
            Some(slot) => self.ascii[slot],
            None => self.entries.get(&key).copied(),
        }
    }

    /// 记入备忘条目。
    ///
    /// 容量满则整表作废：备忘按「屏幕上出现过的不同字符」增长，长会话里罕见
    /// 字符会不断累积，故不能让它无界增长。
    pub(crate) fn put(&mut self, generation: u64, key: u32, draw: &GlyphDraw) {
        if self.generation != generation {
            self.clear(generation);
        }
        if let Some(slot) = Self::ascii_slot(key) {
            self.ascii[slot] = Some(*draw);
            return;
        }
        if self.entries.len() >= GLYPH_MEMO_CAPACITY {
            self.clear(generation);
        }
        self.entries.insert(key, *draw);
    }

    /// 清空备忘表（字面来源变化时调用）。
    pub(crate) fn clear(&mut self, generation: u64) {
        self.entries.clear();
        self.ascii.fill(None);
        self.generation = generation;
    }
}

impl Default for GlyphCache {
    fn default() -> Self {
        Self::new()
    }
}

impl GlyphCache {
    /// 创建空缓存：各 LRU 只设容量上限，不预分配（见 `bounded_lru`）。
    #[must_use]
    pub fn new() -> Self {
        Self::with_glyph_capacity(GLYPH_CACHE_CAPACITY)
    }

    /// 指定字形缓存容量的构造：其余各级缓存仍取各自的常量。
    ///
    /// 字形缓存写满后，`lru` 自行淘汰最久未用的条目并把它交还给调用方；
    /// 那条目的图集分配必须由调用方回收（见 `atlas.rs` 的写入路径），否则
    /// 图集空间被死区一点点吃满。故测试需要能把容量调到很小，才能在十几次
    /// 写入内覆盖这条淘汰路径。
    #[must_use]
    pub(crate) fn with_glyph_capacity(glyph_capacity: usize) -> Self {
        let cache_cap = NonZeroUsize::new(glyph_capacity).expect("字形缓存容量须为正");
        let cjk_cache_cap =
            NonZeroUsize::new(GLYPH_CACHE_CAPACITY).expect("GLYPH_CACHE_CAPACITY > 0");
        let shape_cache_cap =
            NonZeroUsize::new(SHAPE_CACHE_CAPACITY).expect("SHAPE_CACHE_CAPACITY > 0");
        let style_face_cache_cap =
            NonZeroUsize::new(STYLE_FACE_CACHE_CAPACITY).expect("STYLE_FACE_CACHE_CAPACITY > 0");
        let face_glyph_id_cap = NonZeroUsize::new(FACE_GLYPH_ID_CACHE_CAPACITY)
            .expect("FACE_GLYPH_ID_CACHE_CAPACITY > 0");
        let outline_cache_cap =
            NonZeroUsize::new(OUTLINE_CACHE_CAPACITY).expect("OUTLINE_CACHE_CAPACITY > 0");
        let unresolvable_cap = NonZeroUsize::new(UNRESOLVABLE_CACHE_CAPACITY)
            .expect("UNRESOLVABLE_CACHE_CAPACITY > 0");
        let failed_glyph_cap = NonZeroUsize::new(FAILED_GLYPH_CACHE_CAPACITY)
            .expect("FAILED_GLYPH_CACHE_CAPACITY > 0");
        Self {
            glyph_cache: bounded_lru(cache_cap),
            shape_cache: bounded_lru(shape_cache_cap),
            ascii_glyph_ids: [None; ASCII_UPPER_BOUND as usize],
            cjk_glyph_cache: bounded_lru(cjk_cache_cap),
            style_face_cache: bounded_lru(style_face_cache_cap),
            face_glyph_id_cache: bounded_lru(face_glyph_id_cap),
            outline_cache: bounded_lru(outline_cache_cap),
            unresolvable_glyphs: bounded_lru(unresolvable_cap),
            failed_glyphs: bounded_lru(failed_glyph_cap),
            used_faces: Vec::new(),
            glyph_memo: GlyphMemo::default(),
        }
    }

    /// 登记一个实际供出过字形的面。只在字形解析成功后调用（见
    /// `FontPipeline::glyph_information_from_font_with_synthesis`），故列表里
    /// 不会混进「试过但没出图」的面。
    pub fn note_used_face(&mut self, face: fontdb::ID) {
        if !self.used_faces.contains(&face) {
            self.used_faces.push(face);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 有界不预分配：各级容量上限与常量一致（resize 设上限的口径），
    /// 新建时条目为零。容量被改动时淘汰行为随之变化，须显式钉住。
    #[test]
    fn glyph_cache_capacities_match_constants() {
        let glyph_cache = GlyphCache::new();
        assert_eq!(glyph_cache.glyph_cache.cap().get(), GLYPH_CACHE_CAPACITY);
        assert_eq!(
            glyph_cache.outline_cache.cap().get(),
            OUTLINE_CACHE_CAPACITY
        );
        assert_eq!(glyph_cache.shape_cache.cap().get(), SHAPE_CACHE_CAPACITY);
        assert_eq!(
            glyph_cache.cjk_glyph_cache.cap().get(),
            GLYPH_CACHE_CAPACITY
        );
        assert_eq!(
            glyph_cache.face_glyph_id_cache.cap().get(),
            FACE_GLYPH_ID_CACHE_CAPACITY
        );
        assert_eq!(glyph_cache.glyph_cache.len(), 0);
    }

    #[test]
    fn glyph_cache_new_is_empty() {
        let glyph_cache = GlyphCache::new();
        assert!(glyph_cache.glyph_cache.iter().next().is_none());
    }

    /// 模块存在的理由就是淘汰策略：容量一满就必须真的丢掉最久未用的那条，
    /// 否则字形缓存会随输入无界增长（终端内存的主要消耗方）。
    #[test]
    fn outline_cache_drops_the_least_recently_used_entry_at_capacity() {
        let mut glyph_cache = GlyphCache::new();
        let key_for = |raster_size_bits: u32| {
            (
                fontdb::ID::default(),
                swash::GlyphId::from(42u16),
                raster_size_bits,
            )
        };
        for index in 0..OUTLINE_CACHE_CAPACITY {
            glyph_cache.outline_cache.put(key_for(index as u32), true);
            assert_eq!(glyph_cache.outline_cache.len(), index + 1);
        }
        // `get` 刷新最近使用次序（`peek` 不刷新）；压入新条目时被淘汰的应是
        // 「上一步之前最旧」的那条，也就是 size 1（size 0 已被提到最新）。
        assert!(glyph_cache.outline_cache.get(&key_for(0)).is_some());
        glyph_cache.outline_cache.put(key_for(u32::MAX), true);
        assert_eq!(glyph_cache.outline_cache.len(), OUTLINE_CACHE_CAPACITY);
        assert!(
            glyph_cache.outline_cache.peek(&key_for(0)).is_some(),
            "刚被触碰的条目不得被淘汰"
        );
        assert!(
            glyph_cache.outline_cache.peek(&key_for(1)).is_none(),
            "最久未用的条目必须被淘汰"
        );
    }

    #[test]
    fn outline_cache_key_distinguishes_raster_size() {
        // 同一 (font, gid) 在不同光栅尺寸下结论可能相反（bitmap strike
        // 只在特定尺寸存在）：键必须区分尺寸，否则缩放后沿用旧结论。
        let mut glyph_cache = GlyphCache::new();
        let font = fontdb::ID::default();
        let gid = swash::GlyphId::from(42u16);
        glyph_cache.outline_cache.put((font, gid, 100), true);
        glyph_cache.outline_cache.put((font, gid, 200), false);
        assert_eq!(glyph_cache.outline_cache.len(), 2);
        assert_eq!(
            glyph_cache.outline_cache.get(&(font, gid, 100)),
            Some(&true)
        );
        assert_eq!(
            glyph_cache.outline_cache.get(&(font, gid, 200)),
            Some(&false)
        );
    }

    fn memo_draw(marker: f32) -> GlyphDraw {
        GlyphDraw {
            atlas_offset: [marker, 0.0],
            atlas_size: [0.1, 0.1],
            bearing_x: 0.0,
            placement_top: 0.0,
            width_px: 1.0,
            height_px: 1.0,
            is_color: false,
            premultiplied_alpha: false,
        }
    }

    /// ASCII 直查与哈希路径同义：粗斜组合互不串扰，代际变化整表作废，
    /// 非 ASCII 仍走哈希表且不受 ASCII 槽位影响。
    #[test]
    fn glyph_memo_ascii_direct_slots_distinguish_styles_and_generation() {
        let mut memo = GlyphMemo::default();
        memo.put(1, GlyphMemo::key('a', false, false), &memo_draw(1.0));
        memo.put(1, GlyphMemo::key('a', true, false), &memo_draw(2.0));
        memo.put(1, GlyphMemo::key('a', false, true), &memo_draw(3.0));
        memo.put(1, GlyphMemo::key('a', true, true), &memo_draw(4.0));
        memo.put(1, GlyphMemo::key('b', false, false), &memo_draw(5.0));
        memo.put(1, GlyphMemo::key('汉', false, false), &memo_draw(6.0));
        assert_eq!(
            memo.get(1, GlyphMemo::key('a', false, false))
                .map(|draw| draw.atlas_offset[0]),
            Some(1.0)
        );
        assert_eq!(
            memo.get(1, GlyphMemo::key('a', true, true))
                .map(|draw| draw.atlas_offset[0]),
            Some(4.0)
        );
        assert_eq!(
            memo.get(1, GlyphMemo::key('汉', false, false))
                .map(|draw| draw.atlas_offset[0]),
            Some(6.0)
        );
        assert!(memo.get(1, GlyphMemo::key('c', false, false)).is_none());
        // 代际推进：ASCII 与哈希条目一并作废。
        assert!(memo.get(2, GlyphMemo::key('a', false, false)).is_none());
        assert!(memo.get(2, GlyphMemo::key('汉', false, false)).is_none());
    }
}
