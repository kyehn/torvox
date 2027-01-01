struct Uniforms {
    projection: mat4x4<f32>,
    atlas_size: vec2<f32>,
    // std140 trailing padding to a 16-byte multiple: 76 -> 80 bytes.
    _padding: vec2<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(0) @binding(1) var atlas_texture: texture_2d<f32>;
@group(0) @binding(2) var atlas_sampler: sampler;

// 实例标志「只画墨迹」与「彩色位图」（与 render 模块常量同源）。
const INK_ONLY_FLAG: u32 = 8388608u;
const COLOR_BITMAP_FLAG: u32 = 1024u;
const PREMULTIPLIED_ALPHA_FLAG: u32 = 2048u;
// 与 render 模块同名常量一致：底色等于默认背景 / 光标、选区或搜索高亮格。
const DEFAULT_BG_FLAG: u32 = 4194304u;
const ELEVATED_BG_FLAG: u32 = 2097152u;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) cell_uv: vec2<f32>,
    @location(1) foreground: vec4<f32>,
    @location(2) background: vec4<f32>,
    @location(10) deco_color: vec4<f32>,
    @location(3) has_glyph: f32,
    @location(4) bearing: vec2<f32>,
    @location(5) glyph_size_px: vec2<f32>,
    @location(6) quad_size: vec2<f32>,
    @location(7) uv_offset: vec2<f32>,
    @location(9) flags: f32,
};

@vertex
fn vs_main(
    @location(0) offset: vec2<f32>,
    @location(1) quad_origin: vec2<f32>,
    @location(2) uv_offset: vec2<f32>,
    @location(3) uv_size: vec2<f32>,
    // 颜色与标志打包为 u32 传入（实例步长 92 -> 56 字节），此处解包。
    @location(4) foreground: u32,
    @location(5) background: u32,
    @location(10) deco_color: u32,
    @location(6) quad_size: vec2<f32>,
    @location(7) flags: u32,
    @location(8) bearing: vec2<f32>,
) -> VertexOutput {
    let half_quad = quad_size * 0.5;
    let world_pos = quad_origin + half_quad + offset * half_quad;
    let clip_pos = uniforms.projection * vec4<f32>(world_pos, 0.0, 1.0);

    var output: VertexOutput;
    output.position = clip_pos;
    let uv_corner = offset * 0.5 + vec2<f32>(0.5);
    output.cell_uv = uv_corner;
    output.foreground = unpack4x8unorm(foreground);
    output.background = unpack4x8unorm(background);
    output.deco_color = unpack4x8unorm(deco_color);
    output.has_glyph = f32(uv_size.x * uv_size.y > 0.0);
    output.bearing = bearing;
    output.glyph_size_px = uv_size * uniforms.atlas_size;
    output.quad_size = quad_size;
    output.uv_offset = uv_offset;
    // 标志位最高 23 位，f32 精确表示；片元侧 u32(flags) 还原无损。
    output.flags = f32(flags);
    return output;
}

/// 字形墨迹（不铺底色）：无字形或落在字形位图外时返回全透明。
fn glyph_ink(
    cell_uv: vec2<f32>,
    foreground: vec4<f32>,
    bearing: vec2<f32>,
    glyph_size_px: vec2<f32>,
    quad_size: vec2<f32>,
    uv_offset: vec2<f32>,
    color_bitmap: bool,
    premultiplied_alpha: bool,
) -> vec4<f32> {
    let cell_px = cell_uv * quad_size;
    let glyph_px = vec2<f32>(cell_px.x - bearing.x, cell_px.y - bearing.y);
    let in_glyph = all(glyph_px >= vec2<f32>(0.0)) && all(glyph_px < glyph_size_px);
    if !in_glyph {
        return vec4<f32>(0.0);
    }
    let corrected_uv = uv_offset + glyph_px / uniforms.atlas_size;
    let texel = textureSampleLevel(atlas_texture, atlas_sampler, corrected_uv, 0.0);
    if color_bitmap {
        let ink_rgb = select(texel.rgb * texel.a, texel.rgb, premultiplied_alpha);
        return vec4<f32>(ink_rgb / max(texel.a, 1e-6), texel.a);
    }
    return vec4<f32>(foreground.rgb, foreground.a * texel.r);
}

/// 下划线/删除线/上划线等文字装饰：与文字同层，必须压在夹在中间的图像之上。
fn decorations(
    cell_uv: vec2<f32>,
    color_in: vec4<f32>,
    deco_color: vec4<f32>,
    quad_size: vec2<f32>,
    flags: f32,
) -> vec4<f32> {
    var color = color_in;
    let f = u32(flags);
    // 装饰线厚度取格高 6%，且不薄于 1 物理像素（小字号下 6% 不足半像素会消失）。
    let deco_thickness = max(0.06, 1.0 / max(quad_size.y, 1.0));
    if (f & 64u) != 0u && cell_uv.y < deco_thickness {
        color = deco_color;
    }
    if (f & 32u) != 0u && abs(cell_uv.y - 0.5) < deco_thickness * 0.5 {
        color = deco_color;
    }
    if (f & 8u) != 0u {
        let x_px = cell_uv.x * quad_size.x;
        if (f & 4096u) != 0u {
            // 波浪下划线：沿 x 的周期波，幅度约一个线厚。
            let wave_y = 0.90 + 0.035 * sin(x_px * 0.5);
            if abs(cell_uv.y - wave_y) < deco_thickness * 0.4 {
                color = deco_color;
            }
        } else if (f & 8192u) != 0u {
            // 点状下划线：短周期圆点（占空比 50%）。
            let period = max(quad_size.y * 0.25, 2.0);
            if fract(x_px / period) < 0.5 && cell_uv.y > 1.0 - deco_thickness {
                color = deco_color;
            }
        } else if (f & 16384u) != 0u {
            // 虚线下划线：长周期短横（占空比 60%）。
            let period = max(quad_size.y * 0.5, 4.0);
            if fract(x_px / period) < 0.6 && cell_uv.y > 1.0 - deco_thickness {
                color = deco_color;
            }
        } else if (f & 256u) != 0u {
            // 双下划线：两条分开的细线（82% 与 94%），每条至少半像素，
            // 避免小字号下两条合并成一条粗带。
            let line = max(deco_thickness * 0.35, 0.5 / max(quad_size.y, 1.0));
            if abs(cell_uv.y - 0.82) < line || abs(cell_uv.y - 0.94) < line {
                color = deco_color;
            }
        } else if cell_uv.y > 1.0 - deco_thickness {
            color = deco_color;
        }
    }
    return color;
}

@fragment
fn fs_main(
    @location(0) cell_uv: vec2<f32>,
    @location(1) foreground: vec4<f32>,
    @location(2) background: vec4<f32>,
    @location(10) deco_color: vec4<f32>,
    @location(3) has_glyph: f32,
    @location(4) bearing: vec2<f32>,
    @location(5) glyph_size_px: vec2<f32>,
    @location(6) quad_size: vec2<f32>,
    @location(7) uv_offset: vec2<f32>,
    @location(9) flags: f32,
) -> @location(0) vec4<f32> {
    var color: vec4<f32>;
    // 只画墨迹的补充四边形：字形位图宽于单元格时，溢出部分落在邻格里，
    // 既不能铺本格底色，也不能画文字装饰（那是本格的）。
    let ink_only = (u32(flags) & INK_ONLY_FLAG) != 0u;
    let color_bitmap = (u32(flags) & COLOR_BITMAP_FLAG) != 0u;
    let premultiplied_alpha = (u32(flags) & PREMULTIPLIED_ALPHA_FLAG) != 0u;
    if has_glyph > 0.5 {
        // World-space cell pixel coordinates in PHYSICAL surface pixels:
        // quad_size is already physical (surface/rows), so multiplying by
        // raster_scale again would shrink the glyph to font_size logical
        // pixels (glyphs rendered 25px instead of 66px at 420dpi).
        let cell_px = cell_uv * quad_size;
        // X: sample the atlas bitmap at its natural physical size. The quad
        // spans cell_w × cell_span physical px; the rasterized bitmap
        // (glyph_size_px, generated at font_size × raster_scale) sits at
        // bearing.x and is clipped by the in_glyph check below. Scaling by
        // (advance / quad_size) would be 1.0 only for monospace Latin
        // (advance == cell width); CJK quads (2 cells ≈ 44px) exceed the
        // ~37px advance, which stretched every CJK glyph ~1.19× horizontally
        // (发虚, 与英文宽度不协调). 1:1 sampling keeps glyphs exactly at raster
        // size — the per-glyph advance is therefore not uploaded at all.
        let scaled_x = cell_px.x;
        // Y: use natural font metrics. bearing.y positions the glyph relative to
        // the cell top (ascent_px - placement.top). For CJK fallback glyphs where
        // placement.top > ascent_px, bearing.y is negative — the glyph extends
        // above the cell and the in_glyph check clips it naturally.
        // This matches Kitty/Ghostty: glyphs are NOT scaled vertically;
        // oversized glyphs are clipped symmetrically via bearing offset.
        let glyph_px = vec2<f32>(scaled_x - bearing.x, cell_px.y - bearing.y);
        let in_glyph = all(glyph_px >= vec2<f32>(0.0)) && all(glyph_px < glyph_size_px);
        if in_glyph {
            let corrected_uv = uv_offset + glyph_px / uniforms.atlas_size;
            // 显式 LOD 0：这里处于按片元位置分支的非一致控制流中，WGSL 不允许
            // 隐式求导的 textureSample；图集没有 mip 链，取 0 级与采样完全等价。
            let texel = textureSampleLevel(atlas_texture, atlas_sampler, corrected_uv, 0.0);
            if color_bitmap {
                // 彩色位图带独立 RGBA，不能用终端前景色替换 RGB。
                // 预乘像素（COLR）RGB 已乘过 alpha，直接作墨迹；非预乘（CBDT/CBLC）
                // 需先乘 alpha。两者都按 over 合成后再除以合成 alpha 回到非预乘：
                // 下游 ALPHA_BLENDING 会再乘一次 src.a，不除则背景透明（如只画墨迹的
                // 溢出四边形）时墨迹被二次乘 alpha 而偏暗。背景不透明时 out_alpha = 1，
                // 与直接合成逐项一致。
                let ink_rgb = select(texel.rgb * texel.a, texel.rgb, premultiplied_alpha);
                if ink_only {
                    // 叠加层（组合记号、ZWJ 表情、COLR 层）只画墨迹：不得铺底色，
                    // 否则整格背景会盖住下面已绘制的主体字形。
                    color = vec4<f32>(ink_rgb / max(texel.a, 1e-6), texel.a);
                } else {
                    let out_alpha = background.a + texel.a * (1.0 - background.a);
                    let premult_rgb = background.rgb * background.a * (1.0 - texel.a) + ink_rgb;
                    color = vec4<f32>(premult_rgb / max(out_alpha, 1e-6), out_alpha);
                }
            } else if ink_only {
                // 墨迹直接叠在已有像素上（邻格背景已在画面里）。
                color = vec4<f32>(foreground.rgb, foreground.a * texel.r);
            } else {
                color = mix(background, foreground, texel.r);
            }
        } else if ink_only {
            color = vec4<f32>(0.0);
        } else {
            color = background;
        }
    } else {
        color = background;
    }

    // 装饰线属于文字层：只画墨迹的补充四边形不得再画一遍。
    if !ink_only {
        color = decorations(cell_uv, color, deco_color, quad_size, flags);
    }

    // SGR 2 暗淡已在单元解析处只压暗前景与跟随前景的装饰线，背景不参与。
    return color;
}

/// 底色通道（图像夹层）：只铺普通非默认底色，把默认底色留给 Clear 与深负层图像。
@fragment
fn fs_background(
    @location(0) cell_uv: vec2<f32>,
    @location(1) foreground: vec4<f32>,
    @location(2) background: vec4<f32>,
    @location(10) deco_color: vec4<f32>,
    @location(3) has_glyph: f32,
    @location(4) bearing: vec2<f32>,
    @location(5) glyph_size_px: vec2<f32>,
    @location(6) quad_size: vec2<f32>,
    @location(7) uv_offset: vec2<f32>,
    @location(9) flags: f32,
) -> @location(0) vec4<f32> {
    // 只画墨迹的补充四边形没有自己的底色：溢出/叠加层的底色归主体字形。
    // 默认底色已由清除铺出（深负层图像须在默认底色之上、非默认底色之下）；
    // 光标/选区/搜索高亮底在普通负层图像之上单独再铺一遍。
    let f = u32(flags);
    if (f & (INK_ONLY_FLAG | DEFAULT_BG_FLAG | ELEVATED_BG_FLAG)) != 0u {
        discard;
    }
    return background;
}

/// 底色叠加层：只铺光标/选区/搜索高亮格的底色，盖在普通负层图像之上、文字之下。
/// （不能输出透明顶掉图像，故不匹配的实例必须 discard。）
@fragment
fn fs_background_elevated(
    @location(0) cell_uv: vec2<f32>,
    @location(1) foreground: vec4<f32>,
    @location(2) background: vec4<f32>,
    @location(10) deco_color: vec4<f32>,
    @location(3) has_glyph: f32,
    @location(4) bearing: vec2<f32>,
    @location(5) glyph_size_px: vec2<f32>,
    @location(6) quad_size: vec2<f32>,
    @location(7) uv_offset: vec2<f32>,
    @location(9) flags: f32,
) -> @location(0) vec4<f32> {
    let f = u32(flags);
    if (f & INK_ONLY_FLAG) != 0u || (f & ELEVATED_BG_FLAG) == 0u {
        discard;
    }
    return background;
}

/// 墨迹通道：底色已铺、负 z 图像已夹在中间，这里只补文字墨迹与装饰线。
@fragment
fn fs_ink(
    @location(0) cell_uv: vec2<f32>,
    @location(1) foreground: vec4<f32>,
    @location(2) background: vec4<f32>,
    @location(10) deco_color: vec4<f32>,
    @location(3) has_glyph: f32,
    @location(4) bearing: vec2<f32>,
    @location(5) glyph_size_px: vec2<f32>,
    @location(6) quad_size: vec2<f32>,
    @location(7) uv_offset: vec2<f32>,
    @location(9) flags: f32,
) -> @location(0) vec4<f32> {
    let f = u32(flags);
    var color = vec4<f32>(0.0);
    if has_glyph > 0.5 {
        color = glyph_ink(
            cell_uv,
            foreground,
            bearing,
            glyph_size_px,
            quad_size,
            uv_offset,
            (f & COLOR_BITMAP_FLAG) != 0u,
            (f & PREMULTIPLIED_ALPHA_FLAG) != 0u,
        );
    }
    // 溢出/叠加层四边形不画装饰：装饰属于主体字形所在格。
    if (f & INK_ONLY_FLAG) == 0u {
        color = decorations(cell_uv, color, deco_color, quad_size, flags);
    }
    return color;
}
