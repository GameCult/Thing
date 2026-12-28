// Eric Lengyel's Slug quadratic-Bezier GPU text rendering algorithm
// (US Patent 10,373,352, dedicated to the public domain 2026-03-17),
// paired with SDF rounded-rect/capsule instancing and rounded clip-stack evaluation.

struct Globals {
    viewport: vec2<f32>,
    is_srgb: u32,
    _pad: u32,
};

struct ClipEntry {
    rect: vec4<f32>,
    radius: f32,
    parent: i32,
    _pad0: u32,
    _pad1: u32,
};

struct ShapeInstance {
    rect: vec4<f32>,
    color: vec4<f32>,
    param0: f32,
    param1: f32,
    kind: u32,
    clip_idx: i32,
};

struct Curve {
    p0: vec2<f32>,
    p1: vec2<f32>,
    p2: vec2<f32>,
    max_xy: vec2<f32>,
};

struct Band {
    offset: u32,
    count: u32,
};

struct GlyphMeta {
    bbox: vec4<f32>,
    h_band_offset: u32,
    h_band_count: u32,
    v_band_offset: u32,
    v_band_count: u32,
};

struct GlyphInstance {
    origin_dev: vec2<f32>,
    scale_dev: f32,
    meta_idx: u32,
    color: vec4<f32>,
    clip_idx: i32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

struct ImageInstance {
    rect: vec4<f32>,
    clip_idx: i32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var<storage, read> clips: array<ClipEntry>;
@group(0) @binding(2) var<storage, read> shapes: array<ShapeInstance>;
@group(0) @binding(3) var<storage, read> curves: array<Curve>;
@group(0) @binding(4) var<storage, read> bands: array<Band>;
@group(0) @binding(5) var<storage, read> band_indices: array<u32>;
@group(0) @binding(6) var<storage, read> glyph_metas: array<GlyphMeta>;
@group(0) @binding(7) var<storage, read> glyphs: array<GlyphInstance>;
@group(0) @binding(8) var<storage, read> images: array<ImageInstance>;
@group(1) @binding(0) var img_tex: texture_2d<f32>;
@group(1) @binding(1) var img_sampler: sampler;

fn srgb_channel_to_linear(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn convert_color(c: vec4<f32>) -> vec4<f32> {
    if (globals.is_srgb != 0u) {
        return vec4<f32>(
            srgb_channel_to_linear(c.r),
            srgb_channel_to_linear(c.g),
            srgb_channel_to_linear(c.b),
            c.a,
        );
    }
    return c;
}

fn dev_to_ndc(pos: vec2<f32>) -> vec4<f32> {
    let x = (pos.x / globals.viewport.x) * 2.0 - 1.0;
    let y = 1.0 - (pos.y / globals.viewport.y) * 2.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

fn sd_round_rect(p: vec2<f32>, rect: vec4<f32>, r_in: f32) -> f32 {
    let half_size = rect.zw * 0.5;
    let center = rect.xy + half_size;
    let r = min(max(r_in, 0.0), min(half_size.x, half_size.y));
    let q = abs(p - center) - half_size + vec2<f32>(r, r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0, 0.0))) - r;
}

fn sd_capsule(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let denom = dot(ba, ba);
    var h = 0.0;
    if (denom > 1e-6) {
        h = clamp(dot(pa, ba) / denom, 0.0, 1.0);
    }
    return length(pa - ba * h) - r;
}

fn eval_clip_alpha(frag_xy: vec2<f32>, clip_idx_in: i32) -> f32 {
    var idx = clip_idx_in;
    var mask = 1.0;
    for (var step = 0u; step < 256u; step = step + 1u) {
        if (idx < 0) {
            break;
        }
        let c = clips[u32(idx)];
        let d = sd_round_rect(frag_xy, c.rect, c.radius);
        mask = min(mask, clamp(0.5 - d, 0.0, 1.0));
        if (mask <= 0.0) {
            return 0.0;
        }
        idx = c.parent;
    }
    return mask;
}

fn quad_corner(vid: u32) -> vec2<f32> {
    let x = f32(vid & 1u);
    let y = f32((vid >> 1u) & 1u);
    return vec2<f32>(x, y);
}

// ---------- SDF Shape Pipeline (FillRect / StrokeRect / Capsule) ----------

struct ShapeOut {
    @builtin(position) frag_pos: vec4<f32>,
    @location(0) @interpolate(flat) inst_idx: u32,
};

@vertex
fn vs_shape(
    @builtin(vertex_index) vid: u32,
    @builtin(instance_index) iid: u32,
) -> ShapeOut {
    let inst = shapes[iid];
    let uv = quad_corner(vid);
    var bmin = vec2<f32>(0.0, 0.0);
    var bmax = vec2<f32>(0.0, 0.0);
    if (inst.kind == 2u) {
        let pad = inst.param0 + 1.5;
        bmin = min(inst.rect.xy, inst.rect.zw) - vec2<f32>(pad, pad);
        bmax = max(inst.rect.xy, inst.rect.zw) + vec2<f32>(pad, pad);
    } else {
        let pad = 1.5 + select(0.0, inst.param1 * 0.5, inst.kind == 1u);
        bmin = inst.rect.xy - vec2<f32>(pad, pad);
        bmax = inst.rect.xy + inst.rect.zw + vec2<f32>(pad, pad);
    }
    let pos = mix(bmin, bmax, uv);
    var out: ShapeOut;
    out.frag_pos = dev_to_ndc(pos);
    out.inst_idx = iid;
    return out;
}

@fragment
fn fs_shape(in: ShapeOut) -> @location(0) vec4<f32> {
    let inst = shapes[in.inst_idx];
    let p = in.frag_pos.xy;
    var cov = 0.0;
    if (inst.kind == 0u) {
        let d = sd_round_rect(p, inst.rect, inst.param0);
        cov = clamp(0.5 - d, 0.0, 1.0);
    } else if (inst.kind == 1u) {
        let d = sd_round_rect(p, inst.rect, inst.param0);
        let half_w = inst.param1 * 0.5;
        cov = clamp(0.5 - (abs(d) - half_w), 0.0, 1.0);
    } else {
        let d = sd_capsule(p, inst.rect.xy, inst.rect.zw, inst.param0);
        cov = clamp(0.5 - d, 0.0, 1.0);
    }
    let clip_cov = eval_clip_alpha(p, inst.clip_idx);
    let col = convert_color(inst.color);
    let a = col.a * cov * clip_cov;
    if (a <= 0.0) {
        discard;
    }
    return vec4<f32>(col.rgb * a, a);
}

// ---------- Slug Quadratic-Bezier Glyph Pipeline ----------

struct GlyphOut {
    @builtin(position) frag_pos: vec4<f32>,
    @location(0) sample_font: vec2<f32>,
    @location(1) @interpolate(flat) meta_idx: u32,
    @location(2) @interpolate(flat) scale_dev: f32,
    @location(3) @interpolate(flat) color: vec4<f32>,
    @location(4) @interpolate(flat) clip_idx: i32,
};

@vertex
fn vs_glyph(
    @builtin(vertex_index) vid: u32,
    @builtin(instance_index) iid: u32,
) -> GlyphOut {
    let inst = glyphs[iid];
    let gmeta = glyph_metas[inst.meta_idx];
    let uv = quad_corner(vid);

    // Dynamic vertex-shader dilation >= 0.5 device px (0.75 device px pad).
    let scale_safe = max(inst.scale_dev, 1e-6);
    let pad_em = 0.75 / scale_safe;
    let fmin = gmeta.bbox.xy - vec2<f32>(pad_em, pad_em);
    let fmax = gmeta.bbox.zw + vec2<f32>(pad_em, pad_em);
    let sample_font = mix(fmin, fmax, uv);
    let pos_dev = vec2<f32>(
        inst.origin_dev.x + sample_font.x * inst.scale_dev,
        inst.origin_dev.y - sample_font.y * inst.scale_dev,
    );

    var out: GlyphOut;
    out.frag_pos = dev_to_ndc(pos_dev);
    out.sample_font = sample_font;
    out.meta_idx = inst.meta_idx;
    out.scale_dev = inst.scale_dev;
    out.color = inst.color;
    out.clip_idx = inst.clip_idx;
    return out;
}

fn solve_horiz_curve(q0: vec2<f32>, q1: vec2<f32>, q2: vec2<f32>, scale_dev: f32) -> f32 {
    let code = u32(q0.y > 0.0) | (u32(q1.y > 0.0) << 1u) | (u32(q2.y > 0.0) << 2u);
    let shift = (0x2E74u >> (code * 2u)) & 3u;
    if (shift == 0u) {
        return 0.0;
    }

    let a = q0 - 2.0 * q1 + q2;
    let b = q0 - q1;
    let c = q0;

    var t1 = 0.0;
    var t2 = 0.0;
    if (abs(a.y) < 1e-5) {
        if (abs(b.y) > 1e-6) {
            let t = c.y / (2.0 * b.y);
            t1 = t;
            t2 = t;
        } else {
            return 0.0;
        }
    } else {
        let disc = max(b.y * b.y - a.y * c.y, 0.0);
        let sq = sqrt(disc);
        if (b.y >= 0.0) {
            t1 = c.y / max(b.y + sq, 1e-12);
            t2 = (b.y + sq) / a.y;
        } else {
            t1 = (b.y - sq) / a.y;
            t2 = c.y / min(b.y - sq, -1e-12);
        }
    }

    var cov = 0.0;
    if ((shift & 1u) != 0u) {
        let x1 = (a.x * t1 - 2.0 * b.x) * t1 + c.x;
        cov = cov + clamp(x1 * scale_dev + 0.5, 0.0, 1.0);
    }
    if ((shift & 2u) != 0u) {
        let x2 = (a.x * t2 - 2.0 * b.x) * t2 + c.x;
        cov = cov - clamp(x2 * scale_dev + 0.5, 0.0, 1.0);
    }
    return cov;
}

@fragment
fn fs_glyph(in: GlyphOut) -> @location(0) vec4<f32> {
    let gmeta = glyph_metas[in.meta_idx];
    let s = in.sample_font;
    let bmin = gmeta.bbox.xy;
    let bsize = max(gmeta.bbox.zw - bmin, vec2<f32>(1e-5, 1e-5));
    let aa_em = 0.55 / max(in.scale_dev, 1e-6);

    var xcov = 0.0;
    if (gmeta.h_band_count > 0u) {
        let hb_f = clamp((s.y - bmin.y) / bsize.y * f32(gmeta.h_band_count), 0.0, f32(gmeta.h_band_count) - 1.0);
        let hb = bands[gmeta.h_band_offset + u32(hb_f)];
        let early_x = s.x - aa_em;
        for (var i = 0u; i < hb.count; i = i + 1u) {
            let curve = curves[band_indices[hb.offset + i]];
            if (curve.max_xy.x < early_x) {
                break;
            }
            xcov = xcov + solve_horiz_curve(curve.p0 - s, curve.p1 - s, curve.p2 - s, in.scale_dev);
        }
    }

    var ycov = 0.0;
    if (gmeta.v_band_count > 0u) {
        let vb_f = clamp((s.x - bmin.x) / bsize.x * f32(gmeta.v_band_count), 0.0, f32(gmeta.v_band_count) - 1.0);
        let vb = bands[gmeta.v_band_offset + u32(vb_f)];
        let early_y = s.y - aa_em;
        for (var i = 0u; i < vb.count; i = i + 1u) {
            let curve = curves[band_indices[vb.offset + i]];
            if (curve.max_xy.y < early_y) {
                break;
            }
            // Swap x/y to reuse horizontal ray solver as vertical +y ray.
            let q0 = vec2<f32>(curve.p0.y - s.y, curve.p0.x - s.x);
            let q1 = vec2<f32>(curve.p1.y - s.y, curve.p1.x - s.x);
            let q2 = vec2<f32>(curve.p2.y - s.y, curve.p2.x - s.x);
            ycov = ycov + solve_horiz_curve(q0, q1, q2, in.scale_dev);
        }
    }

    let ax = clamp(abs(xcov), 0.0, 1.0);
    let ay = clamp(abs(ycov), 0.0, 1.0);
    let wx = 1.0 - abs(ax * 2.0 - 1.0);
    let wy = 1.0 - abs(ay * 2.0 - 1.0);
    let wsum = wx + wy;
    let cov = select(0.5 * (ax + ay), (ax * wx + ay * wy) / wsum, wsum > 1e-4);

    let clip_cov = eval_clip_alpha(in.frag_pos.xy, in.clip_idx);
    let col = convert_color(in.color);
    let a = col.a * cov * clip_cov;
    if (a <= 0.0) {
        discard;
    }
    return vec4<f32>(col.rgb * a, a);
}

// ---------- Polygon Triangle Pipeline ----------

struct PolyIn {
    @location(0) pos_dev: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) clip_idx: i32,
};

struct PolyOut {
    @builtin(position) frag_pos: vec4<f32>,
    @location(0) @interpolate(flat) color: vec4<f32>,
    @location(1) @interpolate(flat) clip_idx: i32,
};

@vertex
fn vs_poly(in: PolyIn) -> PolyOut {
    var out: PolyOut;
    out.frag_pos = dev_to_ndc(in.pos_dev);
    out.color = in.color;
    out.clip_idx = in.clip_idx;
    return out;
}

@fragment
fn fs_poly(in: PolyOut) -> @location(0) vec4<f32> {
    let clip_cov = eval_clip_alpha(in.frag_pos.xy, in.clip_idx);
    let col = convert_color(in.color);
    let a = col.a * clip_cov;
    if (a <= 0.0) {
        discard;
    }
    return vec4<f32>(col.rgb * a, a);
}

// ---------- Image Quad Pipeline ----------

struct ImageOut {
    @builtin(position) frag_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) clip_idx: i32,
};

@vertex
fn vs_image(
    @builtin(vertex_index) vid: u32,
    @builtin(instance_index) iid: u32,
) -> ImageOut {
    let inst = images[iid];
    let uv = quad_corner(vid);
    let pos = inst.rect.xy + inst.rect.zw * uv;
    var out: ImageOut;
    out.frag_pos = dev_to_ndc(pos);
    out.uv = uv;
    out.clip_idx = inst.clip_idx;
    return out;
}

@fragment
fn fs_image(in: ImageOut) -> @location(0) vec4<f32> {
    let texel = textureSample(img_tex, img_sampler, in.uv);
    let clip_cov = eval_clip_alpha(in.frag_pos.xy, in.clip_idx);
    let col = convert_color(texel);
    let a = col.a * clip_cov;
    if (a <= 0.0) {
        discard;
    }
    return vec4<f32>(col.rgb * a, a);
}
