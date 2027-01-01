pub mod atlas;
pub mod cjk;
#[cfg(target_os = "android")]
pub mod colr;
pub mod font_db;
pub mod glyph_cache;
pub mod pipeline;
pub mod rasterization;
pub mod shaping;

/// 字形缓存条目上限：超出后按 LRU 淘汰。
pub const GLYPH_CACHE_CAPACITY: usize = 10_000;

/// 查表备忘条目上限：一屏的不同字形数远少于此，满则整表作废。
///
/// 备忘按「屏幕上出现过的不同字符」增长（与 LRU 字形缓存同源但更小），
/// 长会话里罕见字符会不断累积，故设上限：满则整表清空（下一帧重新填），
/// 免得备忘本身成为无界增长点。
pub(crate) const GLYPH_MEMO_CAPACITY: usize = 4_096;

/// 整形跨度缓存容量：整簇字形按 (文本, 字号, 面) 缓存，一屏通常远少于此。
pub(crate) const SHAPE_CACHE_CAPACITY: usize = 1024;

/// 同族样式面解析缓存容量：键为 (字体, 粗, 斜) 三元组，组合数天然很小。
pub(crate) const STYLE_FACE_CACHE_CAPACITY: usize = 64;

/// 「面 → 字形号」缓存容量：键为 (面, 码位)，规模随**屏幕上出现过的不同字符**增长，
/// 与上一项的三元组不同源。一屏 40×20 就有 800 个不同码位，64 条会被立刻穿透，
/// 而每次穿透都要重入 `with_face_data` 并重建 charmap（字体解压）。
///
/// 主字体解析、样式面与 CJK 回退链共用此缓存：三者查的是同一件事（某个面能否
/// 解析某个码位），合成运行（粗体/斜体）又会逐帧重走回退链，不入缓存则每帧每字
/// 都重建一次 charmap。故规模由「不同字符 × 参与解析的面数」决定，取值须同时
/// 容得下主字体那一组与回退链那一组——CJK 密集输出时两组会互相挤占。
pub(crate) const FACE_GLYPH_ID_CACHE_CAPACITY: usize = 8_192;

/// 轮廓来源探测缓存容量：键带光栅尺寸，覆盖常用字号×字形组合。
pub(crate) const OUTLINE_CACHE_CAPACITY: usize = 10_000;

/// 「无面能解析此码位」负缓存容量：设备不装的罕见汉字只以两种形态出现——整段输出
/// 或 `cat` 出来，数量有界，故容量取小值即可（它只在命中时省下一次全库扫描）。
pub(crate) const UNRESOLVABLE_CACHE_CAPACITY: usize = 512;

/// 「此字形确定光栅不出图」负缓存容量：与上一项同为罕见失败集合，
/// 只在命中时省下一次重复光栅化（含 COLR 平台往返）。
pub(crate) const FAILED_GLYPH_CACHE_CAPACITY: usize = 512;

/// CJK 表意文字的起始码位（U+2E80），用于判定是否尝试 CJK 回退字体查询。
pub(crate) const CJK_IDEOGRAPHIC_START: u32 = 0x2E80;

/// Nerd Font 私用区（U+E000–U+F8FF）：这些码位只在加载 Nerd Font 后才有字形，
/// 查字形缓存前必须跳过，否则会命中主字体写入的 .notdef（豆腐块）。
pub(crate) const NERD_FONT_PRIVATE_USE_START: u32 = 0xE000;
pub(crate) const NERD_FONT_PRIVATE_USE_END: u32 = 0xF8FF;

/// ASCII 上界（不含）：`ascii_glyph_ids` 定长表按下标直查，表长即此值。
pub(crate) const ASCII_UPPER_BOUND: u32 = 0x80;

/// 字形合成模式：字体缺少匹配的粗/斜体字面时如何呈现字形。
/// 在光栅化后的 alpha 遮罩上后处理像素——粗体加粗，斜体剪切。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GlyphSynthesis {
    #[default]
    /// 不合成：直接使用字体自带的字面。
    None,
    /// 合成粗体：字面缺粗体时在光栅遮罩上加粗。
    Bold,
    /// 合成斜体：字面缺斜体时在光栅遮罩上剪切。
    Italic,
    /// 同时合成粗体与斜体。
    BoldItalic,
}

impl GlyphSynthesis {
    /// 打包进字形缓存键的位值（3 位足够）。
    pub(crate) fn bits(self) -> u8 {
        match self {
            GlyphSynthesis::None => 0,
            GlyphSynthesis::Bold => 1,
            GlyphSynthesis::Italic => 2,
            GlyphSynthesis::BoldItalic => 3,
        }
    }

    /// [`GlyphSynthesis::bits`] 的逆运算：从缓存键还原合成模式。
    /// 未知位模式退回无合成，而不是臆造样式。
    pub(crate) fn from_bits(bits: u8) -> Self {
        match bits {
            1 => GlyphSynthesis::Bold,
            2 => GlyphSynthesis::Italic,
            3 => GlyphSynthesis::BoldItalic,
            _ => GlyphSynthesis::None,
        }
    }
}

/// 可变字体 `wght` 轴的目标取值（与 CSS `font-weight: 700` 同义）。
const VARIATION_WEIGHT_BOLD: f32 = 700.0;
/// 可变字体 `ital` 轴的目标取值（0 = upright，1 = italic）。
const VARIATION_ITALIC_ON: f32 = 1.0;

/// 由 `synthesis` 与字体自身声明的轴，产出要写入 swash 的轴设置。
///
/// fonts.xml 的 39 个 VF 字体（Roboto、NotoSans*-VF、MapleMono NF CN 等）把字重与
/// 倾斜表达为 `wght`/`ital` 轴而非独立文件，而 fontdb 对 VF 只登记默认实例，
/// 其余取值必须显式告知 swash，否则拿到的永远是 Regular 轮廓。
/// 字体没声明该轴时返回空，调用方退回轮廓级加粗/剪切。
///
/// 取值一律 clamp 到字体声明的轴范围：部分 VF 只声明 `wght 100..400`，
/// 越界会经 `avar` 映射到非预期位置。
pub(super) fn variation_settings(
    font_ref: &swash::FontRef<'_>,
    synthesis: GlyphSynthesis,
) -> Vec<swash::Setting<f32>> {
    let mut settings = Vec::new();
    for (requested, tag_bytes, wanted) in [
        (
            matches!(synthesis, GlyphSynthesis::Bold | GlyphSynthesis::BoldItalic),
            b"wght",
            VARIATION_WEIGHT_BOLD,
        ),
        (
            matches!(
                synthesis,
                GlyphSynthesis::Italic | GlyphSynthesis::BoldItalic
            ),
            b"ital",
            VARIATION_ITALIC_ON,
        ),
    ] {
        if !requested {
            continue;
        }
        let tag = swash::tag_from_bytes(tag_bytes);
        // 字体没声明该轴（非 VF）时留空，调用方退回轮廓级加粗/剪切。
        let Some(axis) = font_ref.variations().find(|axis| axis.tag() == tag) else {
            continue;
        };
        settings.push(swash::Setting {
            tag,
            value: wanted.clamp(axis.min_value(), axis.max_value()),
        });
    }
    settings
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
/// 字形缓存键：同一键对应同一份光栅化结果。
pub struct GlyphKey {
    /// 字体库中的字体 id。
    pub font_id: fontdb::ID,
    /// 字体内的字形号。
    pub glyph_id: u16,
    /// 光栅尺寸的精确位模式：不同子像素尺寸必须命中不同缓存条目
    /// （此前 `as u16` 截断使 36.75px 与 36.22px 共用同一键，
    /// 缩放后取到错误尺寸位图，表现为模糊/字形不对）。
    pub raster_size_bits: u32,
    /// 样式：光栅化时的合成模式（0 = none）。可变字体走轴设置时同样按此值
    /// 区分缓存条目——同一字形号在不同 `wght`/`ital` 下轮廓不同。
    pub synthesis: u8,
}

/// 由光栅尺寸派生缓存键分量：精确区分，不截断。
pub(crate) fn raster_size_key(raster_size: f32) -> u32 {
    raster_size.to_bits()
}

#[derive(Debug, Clone)]
/// 已光栅化的字形：图集位置、尺寸与排版信息。
pub struct GlyphInfo {
    /// 此字形对应的 Unicode 码点；COLR v1 的平台补充光栅需要它。
    pub character: char,
    /// 字形位图在图集内的左缘（像素）。
    pub atlas_x: i32,
    /// 字形位图在图集内的上缘（像素）。
    pub atlas_y: i32,
    /// 字形位图宽（像素）。
    pub width: i32,
    /// 字形位图高（像素）。
    pub height: i32,
    /// 排版信息：基线偏移与缩放（swash 的 zeno placement）。
    pub placement: swash::zeno::Placement,
    /// 图集分配器给出的分配 id；淘汰时据此回收空间。
    pub allocation_id: Option<etagere::AllocId>,
    /// 是否为带独立 RGBA 的彩色位图；`false` 表示单色覆盖率遮罩。
    pub is_color: bool,
    /// 彩色像素是否已经预乘 alpha（COLR 为真，CBDT/CBLC 为假）。
    pub premultiplied_alpha: bool,
}

impl GlyphInfo {
    /// 字形在图集里的 UV 偏移、UV 尺寸与左边距（物理像素）。
    ///
    /// 主字形路径（`cell_builder`）与叠加层（`shaped_overlay_instance`）都要这组
    /// 值：各自算一遍时，分叉会让叠加字形贴到图集的错误位置——屏幕上的表现只是
    /// 「组合记号飘在别处」，几乎无从定位。
    #[must_use]
    pub fn atlas_uv(&self, atlas_width: f32, atlas_height: f32) -> ([f32; 2], [f32; 2], f32) {
        #[cfg(test)]
        count_uv_computation();
        (
            [
                self.atlas_x as f32 / atlas_width,
                self.atlas_y as f32 / atlas_height,
            ],
            [
                self.width as f32 / atlas_width,
                self.height as f32 / atlas_height,
            ],
            self.placement.left as f32,
        )
    }
}

#[cfg(test)]
thread_local! {
    /// UV 归一化次数（仅测试用）。
    ///
    /// 线程局部而非全局：Rust 的测试用例并行跑在一个进程里，全局计数会被别的
    /// 用例搅脏，断言就成了随机失败。
    static UV_COMPUTATIONS: std::cell::Cell<u64> =
        std::cell::Cell::new(super::test_counter_initial());
}

/// 记一次 UV 归一化（仅测试用）。
#[cfg(test)]
pub(crate) fn count_uv_computation() {
    UV_COMPUTATIONS.with(|counter| counter.set(counter.get() + 1));
}

/// UV 归一化次数（仅测试用）：本线程累计。
///
/// 回归钉要能「数」它：UV 只随「不同字形数」变化，逐单元现算是发射段的一份
/// 固定开销（每格四次浮点除法）。
#[cfg(test)]
pub(crate) fn uv_computations() -> u64 {
    UV_COMPUTATIONS.with(|counter| counter.get())
}

#[derive(Debug, Clone, Copy)]
/// 发射遍直接可用的字形记录：一个字形画成一个实例所需的全部量。
///
/// 与 [`GlyphInfo`] 的分工：`GlyphInfo` 记的是「字形在图集里的像素位置与尺寸」，
/// `GlyphDraw` 记的是「画它要用的值」——UV 已按图集尺寸归一化，其余是基线偏移的
/// 输入。它是 `Copy`，故逐单元取用时只拷贝这几项，不必克隆整份字形信息
/// （`GlyphInfo` 还带图集分配 id 与整形器位置，逐单元克隆纯属浪费）。
pub struct GlyphDraw {
    /// 图集 UV 偏移（左上角，归一化到 \[0,1\]）。
    pub atlas_offset: [f32; 2],
    /// 图集 UV 尺寸（宽高，归一化到 \[0,1\]）。
    pub atlas_size: [f32; 2],
    /// 字形左边距（物理像素）。
    pub bearing_x: f32,
    /// 字形上边距（物理像素）：基线偏移由此推出。
    pub placement_top: f32,
    /// 字形位图宽（物理像素）。
    pub width_px: f32,
    /// 字形位图高（物理像素）。
    pub height_px: f32,
    /// 是否按彩色位图的 RGBA 合成，而非前景/背景覆盖率混合。
    pub is_color: bool,
    /// 彩色像素是否已经预乘 alpha。
    pub premultiplied_alpha: bool,
}

impl GlyphDraw {
    /// 彩色位图在 GPU 实例中的合成标志；普通字形不附加任何位。
    pub(crate) fn instance_flags(self) -> u32 {
        if !self.is_color {
            return 0;
        }
        crate::render::INSTANCE_COLOR_BITMAP
            | if self.premultiplied_alpha {
                crate::render::INSTANCE_PREMULTIPLIED_ALPHA
            } else {
                0
            }
    }
}

#[derive(Debug, Clone, PartialEq)]
/// 整形后的单个字形：推进量与位图偏移。
pub struct ShapedGlyphInfo {
    /// 该字形对应的簇内字符：连接符（ZWJ/ZWNJ、变体选择符）不占字形位，按字形
    /// 顺序取第 n 个可见字符。无法确定时为 `None`，调用方不得拿簇的基础字符冒充
    /// （COLR v1 平台光栅按码位请求，冒充会把第二个 emoji 画成第一个）。
    pub character: Option<char>,
    /// 字体内的字形号。
    pub glyph_id: u16,
    /// 字体库中的字体 id。
    pub font_id: fontdb::ID,
    /// 当前笔位在文本内的 x 偏移（像素）。
    pub pen_x: f32,
    /// 该字形的推进宽度（像素）。
    pub advance_width: f32,
    /// 位图相对笔位的 x 偏移（像素）。
    pub x_offset: f32,
    /// 位图相对笔位的 y 偏移（像素）。
    pub y_offset: f32,
}

pub(crate) use atlas::ATLAS_BYTES_PER_PIXEL;
#[cfg(target_os = "android")]
pub(crate) use colr::install_colr_v1_rasterizer;
#[cfg(target_os = "android")]
pub use font_db::{add_extra_font_path, set_current_locale, set_extra_font_paths};
pub use pipeline::FontPipeline;
pub(crate) use pipeline::OverlayQuad;

#[cfg(test)]
mod tests;
