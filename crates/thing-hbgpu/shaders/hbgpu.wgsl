// HarfBuzz 15.2.0 GPU text & path shader + Thing 3 SDF rect / gradient / shadow / clip renderer.
// Atlas math and curve/COLR decoding match upstream HarfBuzz 15.2.0 (hb-gpu-vertex.wgsl,
// hb-gpu-fragment.wgsl, hb-gpu-draw-fragment.wgsl, hb-gpu-paint-fragment.wgsl).

const GPU_INSTANCE_FLAG_SHADOW: u32 = 1u;
const GPU_INSTANCE_FLAG_RADIAL_GRADIENT: u32 = 2u;
const GPU_INSTANCE_FLAG_FAUX_BOLD: u32 = 4u;

const HB_GPU_UNITS_PER_EM: f32 = 4.0;
const HB_GPU_INV_UNITS: f32 = 1.0 / 4.0;
const HB_GPU_PAINT_GROUP_DEPTH: i32 = 4;

struct Globals {
    logical_viewport: vec2<f32>,
    phys_viewport: vec2<f32>,
    dpr: f32,
    is_srgb: u32,
    _pad0: u32,
    _pad1: u32,
};

struct GpuClipEntry {
    rect: vec4<f32>,
    radii: vec4<f32>,
    inv_abcd: vec4<f32>,
    inv_txty: vec2<f32>,
    parent: i32,
    _pad: u32,
};

struct GpuInstanceData {
    bounds: vec4<f32>,
    radii: vec4<f32>,
    xform_abcd: vec4<f32>,
    xform_txty: vec2<f32>,
    opacity: f32,
    stroke_width: f32,
    color: vec4<f32>,
    gradient: vec4<f32>,
    shadow_blur_px: f32,
    atlas_offset: u32,
    flags: u32,
    data_offset: u32,
    data_len: u32,
    clip_id: i32,
    _pad0: u32,
    _pad1: u32,
};

struct GpuStopData {
    color: vec4<f32>,
    offset: f32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var<storage, read> clips: array<GpuClipEntry>;
@group(0) @binding(2) var<storage, read> instances: array<GpuInstanceData>;
@group(0) @binding(3) var<storage, read> stops: array<GpuStopData>;
@group(0) @binding(4) var<storage, read> hb_gpu_atlas: array<vec4<i32>>;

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

fn quad_corner(vid: u32) -> vec2<f32> {
    let x = f32(vid & 1u);
    let y = f32((vid >> 1u) & 1u);
    return vec2<f32>(x, y);
}

fn apply_affine(abcd: vec4<f32>, txty: vec2<f32>, p: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(
        abcd.x * p.x + abcd.z * p.y + txty.x,
        abcd.y * p.x + abcd.w * p.y + txty.y,
    );
}

fn logical_to_ndc(pos: vec2<f32>) -> vec4<f32> {
    let vp = max(globals.logical_viewport, vec2<f32>(1.0, 1.0));
    let x = (pos.x / vp.x) * 2.0 - 1.0;
    let y = 1.0 - (pos.y / vp.y) * 2.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

fn ortho_logical() -> mat4x4<f32> {
    let vp = max(globals.logical_viewport, vec2<f32>(1.0, 1.0));
    return mat4x4<f32>(
        vec4<f32>(2.0 / vp.x, 0.0, 0.0, 0.0),
        vec4<f32>(0.0, -2.0 / vp.y, 0.0, 0.0),
        vec4<f32>(0.0, 0.0, 1.0, 0.0),
        vec4<f32>(-1.0, 1.0, 0.0, 1.0),
    );
}

fn affine_mat4(abcd: vec4<f32>, txty: vec2<f32>) -> mat4x4<f32> {
    return mat4x4<f32>(
        vec4<f32>(abcd.x, abcd.y, 0.0, 0.0),
        vec4<f32>(abcd.z, abcd.w, 0.0, 0.0),
        vec4<f32>(0.0, 0.0, 1.0, 0.0),
        vec4<f32>(txty.x, txty.y, 0.0, 1.0),
    );
}

fn sd_round_rect_4(p: vec2<f32>, bounds: vec4<f32>, radii_in: vec4<f32>) -> f32 {
    let size = max(bounds.zw - bounds.xy, vec2<f32>(0.0));
    let half_size = size * 0.5;
    let center = bounds.xy + half_size;

    var r = max(radii_in, vec4<f32>(0.0));
    var f = 1.0;
    if (r.x + r.y > size.x && r.x + r.y > 0.0) { f = min(f, size.x / (r.x + r.y)); }
    if (r.w + r.z > size.x && r.w + r.z > 0.0) { f = min(f, size.x / (r.w + r.z)); }
    if (r.x + r.w > size.y && r.x + r.w > 0.0) { f = min(f, size.y / (r.x + r.w)); }
    if (r.y + r.z > size.y && r.y + r.z > 0.0) { f = min(f, size.y / (r.y + r.z)); }
    r = r * f;

    let q = p - center;
    let rx = select(r.xw, r.yz, q.x >= 0.0);
    let rc = select(rx.x, rx.y, q.y >= 0.0);
    let d = abs(q) - half_size + vec2<f32>(rc, rc);
    return min(max(d.x, d.y), 0.0) + length(max(d, vec2<f32>(0.0))) - rc;
}

fn eval_clip_alpha(p_logical: vec2<f32>, clip_id_in: i32) -> f32 {
    var idx = clip_id_in;
    var mask = 1.0;
    for (var step = 0u; step < 256u; step = step + 1u) {
        if (idx < 0) {
            break;
        }
        let c = clips[u32(idx)];
        let p_local = apply_affine(c.inv_abcd, c.inv_txty, p_logical);
        let bounds = vec4<f32>(c.rect.x, c.rect.y, c.rect.x + c.rect.z, c.rect.y + c.rect.w);
        let d = sd_round_rect_4(p_local, bounds, c.radii);
        let inv_scale = max(
            length(vec2<f32>(c.inv_abcd.x, c.inv_abcd.y)),
            length(vec2<f32>(c.inv_abcd.z, c.inv_abcd.w)),
        );
        let px_per_local = globals.dpr / max(inv_scale, 1e-6);
        mask = min(mask, clamp(0.5 - d * px_per_local, 0.0, 1.0));
        if (mask <= 0.0) {
            return 0.0;
        }
        idx = c.parent;
    }
    return mask;
}

fn eval_gradient_premul(p: vec2<f32>, inst: GpuInstanceData) -> vec4<f32> {
    var t: f32 = 0.0;
    if ((inst.flags & GPU_INSTANCE_FLAG_RADIAL_GRADIENT) != 0u) {
        let center = inst.gradient.xy;
        let radius = max(inst.gradient.z, 1e-6);
        t = clamp(length(p - center) / radius, 0.0, 1.0);
    } else {
        let start = inst.gradient.xy;
        let end_pt = inst.gradient.zw;
        let delta = end_pt - start;
        let denom = dot(delta, delta);
        if (denom > 1e-6) {
            t = clamp(dot(p - start, delta) / denom, 0.0, 1.0);
        }
    }

    let base = inst.data_offset;
    let count = inst.data_len;
    if (count == 0u) {
        return vec4<f32>(0.0);
    }
    let s0 = stops[base];
    var col_prev = convert_color(s0.color);
    var p_prev = vec4<f32>(col_prev.rgb * col_prev.a, col_prev.a);
    var off_prev = s0.offset;
    if (t <= off_prev || count == 1u) {
        return p_prev;
    }

    for (var i: u32 = 1u; i < count; i = i + 1u) {
        let s = stops[base + i];
        let col = convert_color(s.color);
        let p_cur = vec4<f32>(col.rgb * col.a, col.a);
        let off = s.offset;
        if (t <= off) {
            let span = off - off_prev;
            var f = 0.0;
            if (span > 1e-6) {
                f = (t - off_prev) / span;
            }
            return mix(p_prev, p_cur, f);
        }
        p_prev = p_cur;
        off_prev = off;
    }
    return p_prev;
}

// ============================================================================
// Upstream HarfBuzz 15.2.0 GPU Functions (hb-gpu-vertex/fragment/paint.wgsl)
// ============================================================================

fn hb_gpu_dilate(
    position: vec2<f32>,
    texcoord: vec2<f32>,
    normal: vec2<f32>,
    jac: vec4<f32>,
    m: mat4x4<f32>,
    viewport: vec2<f32>,
) -> array<vec2<f32>, 2> {
    let n = normalize(normal);

    let clipPos = m * vec4<f32>(position, 0.0, 1.0);
    let clipN = m * vec4<f32>(n, 0.0, 0.0);

    let s = clipPos.w;
    let t = clipN.w;

    let u = (s * clipN.x - t * clipPos.x) * viewport.x;
    let v = (s * clipN.y - t * clipPos.y) * viewport.y;

    let s2 = s * s;
    let st = s * t;
    let uv = u * u + v * v;

    let denom = uv - st * st;
    var d: f32;
    if (abs(denom) > 1.0 / 16777216.0) {
        d = s2 * (st + sqrt(uv)) / denom;
    } else {
        d = 0.0;
    }

    let dPos = d * normal;
    return array<vec2<f32>, 2>(
        position + dPos,
        texcoord + vec2<f32>(dot(dPos, jac.xy), dot(dPos, jac.zw)),
    );
}

fn hb_gpu_fetch(offset: i32) -> vec4<i32> {
    return hb_gpu_atlas[offset];
}

fn _hb_gpu_calc_root_code(y1: f32, y2: f32, y3: f32) -> u32 {
    let i1 = bitcast<u32>(y1) >> 31u;
    let i2 = bitcast<u32>(y2) >> 30u;
    let i3 = bitcast<u32>(y3) >> 29u;

    var shift = (i2 & 2u) | (i1 & ~2u);
    shift = (i3 & 4u) | (shift & ~4u);

    return (0x2E74u >> shift) & 0x0101u;
}

fn _hb_gpu_solve_horiz_poly(a: vec2<f32>, b: vec2<f32>, p1: vec2<f32>) -> vec2<f32> {
    let ra = 1.0 / a.y;
    let rb = 0.5 / b.y;

    let d = sqrt(max(b.y * b.y - a.y * p1.y, 0.0));
    var t1 = (b.y - d) * ra;
    var t2 = (b.y + d) * ra;

    if (a.y == 0.0) {
        t1 = p1.y * rb;
        t2 = t1;
    }

    return vec2<f32>(
        (a.x * t1 - b.x * 2.0) * t1 + p1.x,
        (a.x * t2 - b.x * 2.0) * t2 + p1.x,
    );
}

fn _hb_gpu_calc_coverage(xcov: f32, ycov: f32, xwgt: f32, ywgt: f32) -> f32 {
    let coverage = max(
        abs(xcov * xwgt + ycov * ywgt) / max(xwgt + ywgt, 1.0 / 65536.0),
        min(abs(xcov), abs(ycov)),
    );
    return clamp(coverage, 0.0, 1.0);
}

struct _hb_gpu_glyph_info {
    glyphLoc: i32,
    bandBase: i32,
    bandIndex: vec2<i32>,
    numHBands: i32,
    numVBands: i32,
    scale: vec2<f32>,
};

fn _hb_gpu_decode_glyph(
    renderCoord: vec2<f32>,
    glyphLoc_: u32,
) -> _hb_gpu_glyph_info {
    var gi: _hb_gpu_glyph_info;
    gi.glyphLoc = i32(glyphLoc_);

    let header0 = hb_gpu_fetch(gi.glyphLoc);
    let header1 = hb_gpu_fetch(gi.glyphLoc + 1);
    let ext = vec4<f32>(header0) * HB_GPU_INV_UNITS;
    gi.numHBands = header1.r;
    gi.numVBands = header1.g;
    gi.scale = vec2<f32>(f32(header1.b), f32(header1.a));

    let extSize = ext.zw - ext.xy;
    let bandScale = vec2<f32>(f32(gi.numVBands), f32(gi.numHBands)) / max(extSize, vec2<f32>(1.0 / 65536.0));
    let bandOffset = -ext.xy * bandScale;

    gi.bandIndex = clamp(
        vec2<i32>(renderCoord * bandScale + bandOffset),
        vec2<i32>(0, 0),
        vec2<i32>(gi.numVBands - 1, gi.numHBands - 1),
    );

    gi.bandBase = gi.glyphLoc + 2;
    return gi;
}

fn _hb_gpu_slug_single(
    renderCoord: vec2<f32>,
    pixelsPerEm: vec2<f32>,
    glyphLoc_: u32,
) -> f32 {
    let gi = _hb_gpu_decode_glyph(renderCoord, glyphLoc_);
    let glyphLoc = gi.glyphLoc;
    let bandBase = gi.bandBase;
    let numHBands = gi.numHBands;

    var xcov: f32 = 0.0;
    var xwgt: f32 = 0.0;
    var ycov: f32 = 0.0;
    var ywgt: f32 = 0.0;

    let axis_count: i32 = select(1, 2, pixelsPerEm.x > 0.0);
    for (var axis: i32 = 0; axis < axis_count; axis = axis + 1) {
        let is_v = axis != 0;
        let bandIdx = select(gi.bandIndex.y, numHBands + gi.bandIndex.x, is_v);
        let bandData = hb_gpu_fetch(bandBase + bandIdx);
        let curveCount = bandData.r;
        let split = f32(bandData.a) * HB_GPU_INV_UNITS;
        let rc = select(renderCoord, renderCoord.yx, is_v);
        let ppe = select(pixelsPerEm.x, pixelsPerEm.y, is_v);
        let leftRay = (rc.x < split);
        let dataOffset = select(bandData.g, bandData.b, leftRay) + 32768;

        var acov: f32 = 0.0;
        var awgt: f32 = 0.0;
        for (var ci: i32 = 0; ci < curveCount; ci++) {
            let curveOffset = hb_gpu_fetch(glyphLoc + dataOffset + ci).r + 32768;
            let raw12 = hb_gpu_fetch(glyphLoc + curveOffset);
            let raw3 = hb_gpu_fetch(glyphLoc + curveOffset + 1);

            let q12_raw = vec4<f32>(raw12) * HB_GPU_INV_UNITS;
            let q3_raw = vec2<f32>(vec2<i32>(raw3.r, raw3.g)) * HB_GPU_INV_UNITS;
            let q12 = select(q12_raw, q12_raw.yxwz, is_v);
            let q3 = select(q3_raw, q3_raw.yx, is_v);

            let p12 = q12 - vec4<f32>(rc, rc);
            let p3 = q3 - rc;

            if (leftRay) {
                if (min(min(p12.x, p12.z), p3.x) * ppe > 0.5) { break; }
            } else {
                if (max(max(p12.x, p12.z), p3.x) * ppe < -0.5) { break; }
            }

            let code = _hb_gpu_calc_root_code(p12.y, p12.w, p3.y);
            if (code != 0u) {
                let a = q12.xy - q12.zw * 2.0 + q3;
                let b = q12.xy - q12.zw;
                let r = _hb_gpu_solve_horiz_poly(a, b, p12.xy) * ppe;
                var cov: vec2<f32>;
                if (leftRay) { cov = clamp(vec2<f32>(0.5) - r, vec2<f32>(0.0), vec2<f32>(1.0)); }
                else         { cov = clamp(r + vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(1.0)); }

                let sgn = select(1.0, -1.0, is_v);
                if ((code & 1u) != 0u) {
                    acov += cov.x * sgn;
                    awgt = max(awgt, clamp(1.0 - abs(r.x) * 2.0, 0.0, 1.0));
                }
                if (code > 1u) {
                    acov -= cov.y * sgn;
                    awgt = max(awgt, clamp(1.0 - abs(r.y) * 2.0, 0.0, 1.0));
                }
            }
        }

        if (leftRay) { acov = -acov; }
        if (is_v) {
            ycov = acov;
            ywgt = awgt;
        } else {
            xcov = acov;
            xwgt = awgt;
        }
    }

    return _hb_gpu_calc_coverage(xcov, ycov, xwgt, ywgt);
}

const HB_SLUG_OFFSETS: array<vec2<f32>, 5> = array<vec2<f32>, 5>(
    vec2<f32>( 0.0,        0.0),
    vec2<f32>(-1.0 / 3.0, -1.0 / 3.0),
    vec2<f32>( 1.0 / 3.0, -1.0 / 3.0),
    vec2<f32>(-1.0 / 3.0,  1.0 / 3.0),
    vec2<f32>( 1.0 / 3.0,  1.0 / 3.0),
);

fn _hb_gpu_stop_color(
    stops_base: i32,
    i: i32,
    foreground: vec4<f32>,
    offset: ptr<function, f32>,
) -> vec4<f32> {
    let a = hb_gpu_fetch(stops_base + i * 2);
    *offset = f32(a.r) / 32767.0;
    let b = hb_gpu_fetch(stops_base + i * 2 + 1);
    if ((a.g & 1) != 0) {
        return vec4<f32>(foreground.rgb, foreground.a * (f32(b.a) / 32767.0));
    }
    return convert_color(vec4<f32>(b) / 32767.0);
}

fn _hb_gpu_extend_t(t: f32, extend: i32) -> f32 {
    if (extend == 1) { return t - floor(t); }
    if (extend == 2) {
        let u = t - 2.0 * floor(t * 0.5);
        if (u > 1.0) { return 2.0 - u; }
        return u;
    }
    return clamp(t, 0.0, 1.0);
}

fn _hb_gpu_eval_stops(
    stops_base: i32,
    stop_count: i32,
    t: f32,
    foreground: vec4<f32>,
) -> vec4<f32> {
    var off_prev: f32;
    var col_prev = _hb_gpu_stop_color(stops_base, 0, foreground, &off_prev);
    var res = col_prev;
    if (t > off_prev) {
        for (var i: i32 = 1; i < stop_count; i = i + 1) {
            var off: f32;
            let col = _hb_gpu_stop_color(stops_base, i, foreground, &off);
            if (t <= off) {
                let span = off - off_prev;
                var f: f32 = 0.0;
                if (span > 1e-6) { f = (t - off_prev) / span; }
                let p0 = vec4<f32>(col_prev.rgb * col_prev.a, col_prev.a);
                let p1 = vec4<f32>(col.rgb * col.a, col.a);
                let pm = mix(p0, p1, f);
                if (pm.a > 1e-6) { res = vec4<f32>(pm.rgb / pm.a, pm.a); }
                else             { res = vec4<f32>(0.0); }
                break;
            }
            col_prev = col;
            off_prev = off;
            res = col_prev;
        }
    }
    return res;
}

fn _hb_gpu_apply_minv(m: vec4<i32>, v: vec2<f32>) -> vec2<f32> {
    let mf = vec4<f32>(m) * (1.0 / 1024.0);
    return vec2<f32>(mf.x * v.x + mf.y * v.y, mf.z * v.x + mf.w * v.y);
}

fn _hb_gpu_sample_gradient(
    subtype: i32,
    renderCoord: vec2<f32>,
    grad_base: i32,
    stop_count: i32,
    extend: i32,
    foreground: vec4<f32>,
) -> vec4<f32> {
    var t: f32 = 0.0;
    var stops_offset: i32 = 2;
    var valid: bool = true;

    if (subtype == 0) {
        let t0 = hb_gpu_fetch(grad_base);
        let m = hb_gpu_fetch(grad_base + 1);
        let p0_r = vec2<f32>(f32(t0.r), f32(t0.g));
        let d = vec2<f32>(f32(t0.b), f32(t0.a));
        let denom = dot(d, d);
        if (denom < 1e-6) {
            valid = false;
        } else {
            let p = _hb_gpu_apply_minv(m, renderCoord - p0_r);
            t = dot(p, d) / denom;
        }
    } else if (subtype == 1) {
        stops_offset = 3;
        let t0 = hb_gpu_fetch(grad_base);
        let t1 = hb_gpu_fetch(grad_base + 1);
        let m = hb_gpu_fetch(grad_base + 2);
        let c0_r = vec2<f32>(f32(t0.r), f32(t0.g));
        let cd = vec2<f32>(f32(t0.b), f32(t0.a));
        let r0 = f32(t1.r);
        let r1 = f32(t1.g);
        let dr = r1 - r0;
        let p = _hb_gpu_apply_minv(m, renderCoord - c0_r);
        let A = dot(cd, cd) - dr * dr;
        let B = -2.0 * (dot(p, cd) + r0 * dr);
        let C = dot(p, p) - r0 * r0;
        if (abs(A) > 1e-6) {
            let disc = B * B - 4.0 * A * C;
            if (disc < 0.0) {
                valid = false;
            } else {
                let sq = sqrt(disc);
                let t1r = (-B + sq) / (2.0 * A);
                let t2r = (-B - sq) / (2.0 * A);
                if (r0 + t1r * dr >= 0.0) { t = t1r; } else { t = t2r; }
            }
        } else if (abs(B) < 1e-6) {
            valid = false;
        } else {
            t = -C / B;
        }
    } else if (subtype == 2) {
        let t0 = hb_gpu_fetch(grad_base);
        let m = hb_gpu_fetch(grad_base + 1);
        let c_r = vec2<f32>(f32(t0.r), f32(t0.g));
        let a0 = f32(t0.b) / 16384.0;
        let a1 = f32(t0.a) / 16384.0;
        let span = a1 - a0;
        if (abs(span) < 1e-6) {
            valid = false;
        } else {
            let p = _hb_gpu_apply_minv(m, renderCoord - c_r);
            var ang = atan2(p.y, p.x) / 3.14159265358979;
            if (ang < 0.0) { ang = ang + 2.0; }
            t = (ang - a0) / span;
        }
    } else {
        valid = false;
    }

    if (!valid) {
        return vec4<f32>(0.0);
    }
    return _hb_gpu_eval_stops(grad_base + stops_offset, stop_count, _hb_gpu_extend_t(t, extend), foreground);
}

fn _hb_gpu_composite(src: vec4<f32>, dst: vec4<f32>, mode_in: i32) -> vec4<f32> {
    var r = src + dst * (1.0 - src.a);

    var mode = mode_in;
    if (mode == 14 || mode == 18 || mode == 19) { mode = 23; }
    else if (mode == 17 || mode == 20)          { mode = 13; }

    if      (mode == 0)  { r = vec4<f32>(0.0); }
    else if (mode == 1)  { r = src; }
    else if (mode == 2)  { r = dst; }
    else if (mode == 4)  { r = dst + src * (1.0 - dst.a); }
    else if (mode == 5)  { r = src * dst.a; }
    else if (mode == 6)  { r = dst * src.a; }
    else if (mode == 7)  { r = src * (1.0 - dst.a); }
    else if (mode == 8)  { r = dst * (1.0 - src.a); }
    else if (mode == 9)  { r = src * dst.a + dst * (1.0 - src.a); }
    else if (mode == 10) { r = dst * src.a + src * (1.0 - dst.a); }
    else if (mode == 11) { r = src * (1.0 - dst.a) + dst * (1.0 - src.a); }
    else if (mode == 12) { r = min(src + dst, vec4<f32>(1.0)); }
    else if (mode == 13) {
        r = vec4<f32>(
            src.rgb + dst.rgb - src.rgb * dst.rgb,
            src.a + dst.a - src.a * dst.a,
        );
    } else if (mode == 15) {
        r = vec4<f32>(
            min(src.rgb * dst.a, dst.rgb * src.a)
                + src.rgb * (1.0 - dst.a) + dst.rgb * (1.0 - src.a),
            src.a + dst.a - src.a * dst.a,
        );
    } else if (mode == 16) {
        r = vec4<f32>(
            max(src.rgb * dst.a, dst.rgb * src.a)
                + src.rgb * (1.0 - dst.a) + dst.rgb * (1.0 - src.a),
            src.a + dst.a - src.a * dst.a,
        );
    } else if (mode == 23) {
        r = vec4<f32>(
            src.rgb * (1.0 - dst.a) + dst.rgb * (1.0 - src.a) + src.rgb * dst.rgb,
            src.a + dst.a - src.a * dst.a,
        );
    }
    return r;
}

fn _hb_gpu_slug_clipped(
    renderCoord: vec2<f32>,
    pixelsPerEm: vec2<f32>,
    glyphLoc_: u32,
) -> f32 {
    let header0 = hb_gpu_fetch(i32(glyphLoc_));
    let ext = vec4<f32>(header0) * HB_GPU_INV_UNITS;
    let margin = 2.0 / pixelsPerEm;
    if (any(renderCoord < ext.xy - margin) || any(renderCoord > ext.zw + margin)) {
        return 0.0;
    }
    return _hb_gpu_slug_single(renderCoord, pixelsPerEm, glyphLoc_);
}

fn _hb_gpu_layer_coverage(
    renderCoord: vec2<f32>,
    pixelsPerEm: vec2<f32>,
    base: i32,
    flags: i32,
    clip1_payload: i32,
    clip2_payload: i32,
    clip3_payload: i32,
) -> f32 {
    var clip_count: i32 = 1;
    if ((flags & 0x100) != 0) {
        clip_count = 2;
        if ((flags & 0x200) != 0) {
            clip_count = 3;
        }
    }
    var cov: f32 = 1.0;
    for (var ci: i32 = 0; ci < clip_count; ci = ci + 1) {
        let cp = select(clip1_payload, select(clip2_payload, clip3_payload, ci == 2), ci > 0);
        cov = cov * _hb_gpu_slug_clipped(renderCoord, pixelsPerEm, u32(base + cp));
    }
    return cov;
}

fn hb_gpu_paint_ppe(
    renderCoord: vec2<f32>,
    pixelsPerEm: vec2<f32>,
    glyphLoc_: u32,
    foreground: vec4<f32>,
    coverage: ptr<function, f32>,
) -> vec4<f32> {
    let base = i32(glyphLoc_);
    let h0 = hb_gpu_fetch(base);
    let h2 = hb_gpu_fetch(base + 2);
    let num_ops = h0.r;
    var cursor = base + h2.r;

    var acc = vec4<f32>(0.0);
    var gs0 = vec4<f32>(0.0);
    var gs1 = vec4<f32>(0.0);
    var gs2 = vec4<f32>(0.0);
    var gs3 = vec4<f32>(0.0);
    var sp: i32 = 0;
    *coverage = 0.0;

    for (var i: i32 = 0; i < num_ops; i = i + 1) {
        let op = hb_gpu_fetch(cursor);
        let op_type = op.r;
        let aux = op.g;
        let payload = (op.b << 16) | (op.a & 0xffff);

        if (op_type == 0 || op_type == 1) {
            let op2 = hb_gpu_fetch(cursor + 1);
            let clip2_payload = (op2.r << 16) | (op2.g & 0xffff);
            let clip3_payload = (op2.b << 16) | (op2.a & 0xffff);
            var col = vec4<f32>(0.0);

            if (op_type == 0) {
                let ct = hb_gpu_fetch(cursor + 2);
                if ((aux & 1) != 0) {
                    col = vec4<f32>(foreground.rgb, foreground.a * (f32(ct.a) / 32767.0));
                } else {
                    col = convert_color(vec4<f32>(ct) / 32767.0);
                }
            } else {
                let op3 = hb_gpu_fetch(cursor + 2);
                let grad_payload = (op3.r << 16) | (op3.g & 0xffff);
                let extend = op3.b;
                let stop_count = op3.a;
                let subtype = aux & 0xff;
                col = _hb_gpu_sample_gradient(
                    subtype,
                    renderCoord,
                    base + grad_payload,
                    stop_count,
                    extend,
                    foreground,
                );
            }

            let cov = _hb_gpu_layer_coverage(
                renderCoord,
                pixelsPerEm,
                base,
                aux,
                payload,
                clip2_payload,
                clip3_payload,
            );
            *coverage = max(*coverage, cov);
            let src = vec4<f32>(col.rgb * col.a, col.a) * cov;
            acc = src + acc * (1.0 - src.a);

            cursor = cursor + 3;
        } else if (op_type == 2) {
            if (sp == 0) { gs0 = acc; }
            else if (sp == 1) { gs1 = acc; }
            else if (sp == 2) { gs2 = acc; }
            else if (sp == 3) { gs3 = acc; }
            if (sp < HB_GPU_PAINT_GROUP_DEPTH) {
                sp = sp + 1;
            }
            acc = vec4<f32>(0.0);
            cursor = cursor + 1;
        } else if (op_type == 3) {
            if (sp > 0) {
                sp = sp - 1;
                let src = acc;
                var dst = gs0;
                if (sp == 1) { dst = gs1; }
                else if (sp == 2) { dst = gs2; }
                else if (sp == 3) { dst = gs3; }
                acc = _hb_gpu_composite(src, dst, aux);
            }
            cursor = cursor + 1;
        } else {
            break;
        }
    }

    return acc;
}

// ============================================================================
// Pipeline 1: SolidRect / GradientRect / DropShadow SDF Rects
// ============================================================================

fn erf_approx(x: vec2<f32>) -> vec2<f32> {
    let s = sign(x);
    let a = abs(x);
    let x1 = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    let x2 = x1 * x1;
    return s - s / (x2 * x2);
}

fn erf_approx_scalar(x: f32) -> f32 {
    return erf_approx(vec2<f32>(x, 0.0)).x;
}

fn gaussian_1d(x: f32, sigma: f32) -> f32 {
    let inv_sqrt_2pi = 0.3989422804014327;
    return exp(-(x * x) / (2.0 * sigma * sigma)) * (inv_sqrt_2pi / sigma);
}

fn rounded_box_shadow_x(
    x: f32,
    y: f32,
    sigma: f32,
    corner: f32,
    half_size: vec2<f32>,
) -> f32 {
    let delta = min(half_size.y - corner - abs(y), 0.0);
    let curved = half_size.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
    let inv_sqrt2_sigma = 0.7071067811865476 / sigma;
    let integral = vec2<f32>(0.5)
        + 0.5 * erf_approx((vec2<f32>(x) + vec2<f32>(-curved, curved)) * inv_sqrt2_sigma);
    return max(integral.y - integral.x, 0.0);
}

fn rounded_box_shadow(
    lower: vec2<f32>,
    upper: vec2<f32>,
    point: vec2<f32>,
    sigma: f32,
    corner_in: f32,
) -> f32 {
    let center = (lower + upper) * 0.5;
    let half_size = max((upper - lower) * 0.5, vec2<f32>(0.0));
    let corner = clamp(corner_in, 0.0, min(half_size.x, half_size.y));
    let p = point - center;

    let low = p.y - half_size.y;
    let high = p.y + half_size.y;
    let start = clamp(-3.0 * sigma, low, high);
    let end = clamp(3.0 * sigma, low, high);
    let span = end - start;
    if (span <= 1e-6) {
        return 0.0;
    }

    let steps: i32 = 6;
    let step = span / f32(steps);
    var y = start + step * 0.5;
    var value: f32 = 0.0;
    for (var i: i32 = 0; i < steps; i = i + 1) {
        value = value + rounded_box_shadow_x(p.x, p.y - y, sigma, corner, half_size) * gaussian_1d(y, sigma);
        y = y + step;
    }
    return clamp(value * step, 0.0, 1.0);
}

struct RectOut {
    @builtin(position) frag_pos: vec4<f32>,
    @location(0) local_pos: vec2<f32>,
    @location(1) @interpolate(flat) inst_idx: u32,
    @location(2) logical_pos: vec2<f32>,
};

@vertex
fn vs_rect(
    @builtin(vertex_index) vid: u32,
    @builtin(instance_index) iid: u32,
) -> RectOut {
    let inst = instances[iid];
    let uv = quad_corner(vid);
    let sx = length(vec2<f32>(inst.xform_abcd.x, inst.xform_abcd.y));
    let sy = length(vec2<f32>(inst.xform_abcd.z, inst.xform_abcd.w));
    let min_scale = max(min(sx, sy) * globals.dpr, 1e-4);
    let is_shadow = (inst.flags & GPU_INSTANCE_FLAG_SHADOW) != 0u;
    let shadow_pad = select(0.0, inst.shadow_blur_px * 2.5, is_shadow && inst.shadow_blur_px > 0.0);
    let pad_local = (1.5 / min_scale) + inst.stroke_width * 0.5 + shadow_pad;
    let bmin = inst.bounds.xy - vec2<f32>(pad_local, pad_local);
    let bmax = inst.bounds.zw + vec2<f32>(pad_local, pad_local);
    let pos_local = mix(bmin, bmax, uv);
    let pos_logical = apply_affine(inst.xform_abcd, inst.xform_txty, pos_local);

    var out: RectOut;
    out.frag_pos = logical_to_ndc(pos_logical);
    out.local_pos = pos_local;
    out.inst_idx = iid;
    out.logical_pos = pos_logical;
    return out;
}

@fragment
fn fs_rect(in: RectOut) -> @location(0) vec4<f32> {
    let dx = dpdx(in.local_pos);
    let dy = dpdy(in.local_pos);
    let local_per_px = max(
        length(vec2<f32>(dx.x, dy.x)),
        length(vec2<f32>(dx.y, dy.y)),
    );
    let px_per_local = 1.0 / max(local_per_px, 1e-6);

    let inst = instances[in.inst_idx];
    let is_shadow = (inst.flags & GPU_INSTANCE_FLAG_SHADOW) != 0u;

    var cov: f32;
    if (is_shadow && inst.shadow_blur_px > 0.0) {
        let sigma = max(inst.shadow_blur_px * 0.5, 0.5 / px_per_local);
        if (inst.stroke_width > 0.0) {
            let sd_raw = sd_round_rect_4(in.local_pos, inst.bounds, inst.radii);
            let sd_orig = sd_raw + inst.shadow_blur_px;
            let sw_half = inst.stroke_width * 0.5;
            let inv_sqrt2_sigma = 0.7071067811865476 / sigma;
            let hi = 0.5 + 0.5 * erf_approx_scalar((sd_orig + sw_half) * inv_sqrt2_sigma);
            let lo = 0.5 + 0.5 * erf_approx_scalar((sd_orig - sw_half) * inv_sqrt2_sigma);
            cov = clamp(hi - lo, 0.0, 1.0);
        } else {
            let orig_bounds = vec4<f32>(
                inst.bounds.xy + vec2<f32>(inst.shadow_blur_px),
                inst.bounds.zw - vec2<f32>(inst.shadow_blur_px),
            );
            let orig_radii = max(inst.radii - vec4<f32>(inst.shadow_blur_px), vec4<f32>(0.0));
            let orig_center = (orig_bounds.xy + orig_bounds.zw) * 0.5;
            let q = in.local_pos - orig_center;
            let rx = select(orig_radii.xw, orig_radii.yz, q.x >= 0.0);
            let corner = select(rx.x, rx.y, q.y >= 0.0);
            cov = rounded_box_shadow(orig_bounds.xy, orig_bounds.zw, in.local_pos, sigma, corner);
        }
    } else {
        let sd_raw = sd_round_rect_4(in.local_pos, inst.bounds, inst.radii);
        let sd_orig = select(sd_raw, sd_raw + inst.shadow_blur_px, is_shadow);
        let sd_shape = select(sd_orig, abs(sd_orig) - inst.stroke_width * 0.5, inst.stroke_width > 0.0);
        cov = clamp(0.5 - sd_shape * px_per_local, 0.0, 1.0);
    }

    let clip_cov = eval_clip_alpha(in.logical_pos, inst.clip_id);

    var out_col: vec4<f32>;
    if (inst.data_len > 0u) {
        let premul = eval_gradient_premul(in.local_pos, inst);
        out_col = premul * (cov * clip_cov * inst.opacity);
    } else {
        let col = convert_color(inst.color);
        let a = col.a * cov * clip_cov * inst.opacity;
        out_col = vec4<f32>(col.rgb * a, a);
    }
    if (out_col.a <= 0.0) {
        discard;
    }
    return out_col;
}

// ============================================================================
// Pipeline 2 & 3: HbGpuDraw (Glyphs + Vector Paths) & HbGpuPaint (COLRv1)
// ============================================================================

struct HbGpuOut {
    @builtin(position) frag_pos: vec4<f32>,
    @location(0) render_coord: vec2<f32>,
    @location(1) @interpolate(flat) inst_idx: u32,
    @location(2) logical_pos: vec2<f32>,
};

@vertex
fn vs_hbgpu(
    @builtin(vertex_index) vid: u32,
    @builtin(instance_index) iid: u32,
) -> HbGpuOut {
    let inst = instances[iid];
    let uv = quad_corner(vid);

    var bmin = inst.bounds.xy;
    var bmax = inst.bounds.zw;
    if ((inst.flags & GPU_INSTANCE_FLAG_FAUX_BOLD) != 0u && inst.stroke_width > 0.0) {
        bmin.x = bmin.x - inst.stroke_width * 0.5;
        bmax.x = bmax.x + inst.stroke_width;
    }
    if ((inst.flags & GPU_INSTANCE_FLAG_SHADOW) != 0u && inst.shadow_blur_px > 0.0) {
        let a = inst.xform_abcd.x;
        let b = inst.xform_abcd.y;
        let c = inst.xform_abcd.z;
        let d = inst.xform_abcd.w;
        let det = a * d - b * c;
        if (abs(det) > 1e-12) {
            let inv_det = 1.0 / abs(det);
            let pad_px = ceil(2.5 * inst.shadow_blur_px);
            let blur_em_x = pad_px * length(vec2<f32>(d, c)) * inv_det;
            let blur_em_y = pad_px * length(vec2<f32>(b, a)) * inv_det;
            bmin = bmin - vec2<f32>(blur_em_x, blur_em_y);
            bmax = bmax + vec2<f32>(blur_em_x, blur_em_y);
        }
    }

    let pos_em = mix(bmin, bmax, uv);
    let normal = uv * 2.0 - vec2<f32>(1.0, 1.0);
    let m = ortho_logical() * affine_mat4(inst.xform_abcd, inst.xform_txty);
    let jac = vec4<f32>(1.0, 0.0, 0.0, 1.0);
    let dilated = hb_gpu_dilate(pos_em, pos_em, normal, jac, m, globals.phys_viewport);

    var out: HbGpuOut;
    out.frag_pos = m * vec4<f32>(dilated[0], 0.0, 1.0);
    out.render_coord = dilated[1];
    out.inst_idx = iid;
    out.logical_pos = apply_affine(inst.xform_abcd, inst.xform_txty, dilated[0]);
    return out;
}

// 13-tap isotropic 2D Gaussian kernel (in sigma units):
// 1 center + 4 inner ring taps (r = 0.85*sigma, 45 deg staggered) + 8 outer ring taps (r = 1.75*sigma),
// weighted by normalized exp(-0.5 * r^2 / sigma^2).
const SHADOW_TAPS_13: array<vec3<f32>, 13> = array<vec3<f32>, 13>(
    vec3<f32>( 0.0,         0.0,         0.18124675),
    vec3<f32>( 0.60104076,  0.60104076,  0.12629360),
    vec3<f32>(-0.60104076,  0.60104076,  0.12629360),
    vec3<f32>(-0.60104076, -0.60104076,  0.12629360),
    vec3<f32>( 0.60104076, -0.60104076,  0.12629360),
    vec3<f32>( 1.75,        0.0,         0.03919736),
    vec3<f32>( 1.23743687,  1.23743687,  0.03919736),
    vec3<f32>( 0.0,         1.75,        0.03919736),
    vec3<f32>(-1.23743687,  1.23743687,  0.03919736),
    vec3<f32>(-1.75,        0.0,         0.03919736),
    vec3<f32>(-1.23743687, -1.23743687,  0.03919736),
    vec3<f32>( 0.0,        -1.75,        0.03919736),
    vec3<f32>( 1.23743687, -1.23743687,  0.03919736),
);

// 9-tap isotropic 2D Gaussian kernel (in sigma units):
// 1 center + 8 ring taps (r = 1.25*sigma), weighted by normalized exp(-0.5 * r^2 / sigma^2).
const SHADOW_TAPS_9: array<vec3<f32>, 9> = array<vec3<f32>, 9>(
    vec3<f32>( 0.0,         0.0,         0.21446953),
    vec3<f32>( 1.25,        0.0,         0.09819131),
    vec3<f32>( 0.88388348,  0.88388348,  0.09819131),
    vec3<f32>( 0.0,         1.25,        0.09819131),
    vec3<f32>(-0.88388348,  0.88388348,  0.09819131),
    vec3<f32>(-1.25,        0.0,         0.09819131),
    vec3<f32>(-0.88388348, -0.88388348,  0.09819131),
    vec3<f32>( 0.0,        -1.25,        0.09819131),
    vec3<f32>( 0.88388348, -0.88388348,  0.09819131),
);

@fragment
fn fs_hbgpu_draw(in: HbGpuOut) -> @location(0) vec4<f32> {
    let dpdx_rc = dpdx(in.render_coord);
    let dpdy_rc = dpdy(in.render_coord);
    let ems_per_px = vec2<f32>(
        length(vec2<f32>(dpdx_rc.x, dpdy_rc.x)),
        length(vec2<f32>(dpdx_rc.y, dpdy_rc.y)),
    );
    let pixels_per_em = 1.0 / max(ems_per_px, vec2<f32>(1e-7));

    let inst = instances[in.inst_idx];
    let is_shadow = (inst.flags & GPU_INSTANCE_FLAG_SHADOW) != 0u;

    let do_shadow_blur = is_shadow && inst.shadow_blur_px > 0.0;
    let gi_pp = _hb_gpu_decode_glyph(in.render_coord, inst.atlas_offset);
    let ppem = min(gi_pp.scale.x, gi_pp.scale.y) * min(pixels_per_em.x, pixels_per_em.y);
    let do_msaa = !do_shadow_blur && (ppem < 16.0);
    let tap_count = select(select(1, 5, do_msaa), 13, do_shadow_blur);
    let eval_pixels_per_em = select(
        pixels_per_em,
        pixels_per_em / (1.0 + 0.35 * inst.shadow_blur_px * globals.dpr),
        do_shadow_blur,
    );
    let sigma_phys = max(inst.shadow_blur_px * 0.5, 0.25) * globals.dpr;
    let ems_per_px_msaa = 1.0 / pixels_per_em;
    let msaa_t = select(0.0, smoothstep(16.0, 8.0, ppem), do_msaa);
    let do_faux_bold = !do_shadow_blur && ((inst.flags & GPU_INSTANCE_FLAG_FAUX_BOLD) != 0u) && (inst.stroke_width > 0.0);

    var cov: f32 = 0.0;
    for (var i: i32 = 0; i < tap_count; i = i + 1) {
        var offset_em = vec2<f32>(0.0);
        var tap_w: f32 = 1.0;
        if (do_shadow_blur) {
            let tap = SHADOW_TAPS_13[i];
            offset_em = dpdx_rc * (tap.x * sigma_phys) + dpdy_rc * (tap.y * sigma_phys);
            tap_w = tap.z;
        } else {
            let msaa_idx = min(i, 4);
            offset_em = ems_per_px_msaa * HB_SLUG_OFFSETS[msaa_idx];
            tap_w = select(0.25 * msaa_t, 1.0 - msaa_t, i == 0);
        }
        let sample_rc = in.render_coord + offset_em;
        var tap_cov = _hb_gpu_slug_single(sample_rc, eval_pixels_per_em, inst.atlas_offset);
        if (do_faux_bold) {
            tap_cov = max(
                tap_cov,
                _hb_gpu_slug_single(sample_rc - vec2<f32>(inst.stroke_width, 0.0), eval_pixels_per_em, inst.atlas_offset),
            );
        }
        cov = cov + tap_cov * tap_w;
    }

    let clip_cov = eval_clip_alpha(in.logical_pos, inst.clip_id);

    var out_col: vec4<f32>;
    if (inst.data_len > 0u) {
        let premul = eval_gradient_premul(in.render_coord, inst);
        out_col = premul * (cov * clip_cov * inst.opacity);
    } else {
        let col = convert_color(inst.color);
        let a = col.a * cov * clip_cov * inst.opacity;
        out_col = vec4<f32>(col.rgb * a, a);
    }
    if (out_col.a <= 0.0) {
        discard;
    }
    return out_col;
}

@fragment
fn fs_hbgpu_paint(in: HbGpuOut) -> @location(0) vec4<f32> {
    let dpdx_rc = dpdx(in.render_coord);
    let dpdy_rc = dpdy(in.render_coord);
    let ems_per_px = vec2<f32>(
        length(vec2<f32>(dpdx_rc.x, dpdy_rc.x)),
        length(vec2<f32>(dpdx_rc.y, dpdy_rc.y)),
    );
    let pixels_per_em = 1.0 / max(ems_per_px, vec2<f32>(1e-7));

    let inst = instances[in.inst_idx];
    let is_shadow = (inst.flags & GPU_INSTANCE_FLAG_SHADOW) != 0u;
    let fg = convert_color(inst.color);
    let paint_fg = select(fg, vec4<f32>(1.0), is_shadow);
    let clip_cov = eval_clip_alpha(in.logical_pos, inst.clip_id);

    let do_shadow_blur = is_shadow && inst.shadow_blur_px > 0.0;
    let tap_count = select(1, 9, do_shadow_blur);
    let sigma_phys = max(inst.shadow_blur_px * 0.5, 0.25) * globals.dpr;

    var acc = vec4<f32>(0.0);
    var alpha_sum: f32 = 0.0;
    for (var i: i32 = 0; i < tap_count; i = i + 1) {
        let tap = SHADOW_TAPS_9[i];
        let offset_em = dpdx_rc * (tap.x * sigma_phys) + dpdy_rc * (tap.y * sigma_phys);
        let tap_coord = select(in.render_coord, in.render_coord + offset_em, do_shadow_blur);
        var layer_cov: f32 = 0.0;
        let tap_acc = hb_gpu_paint_ppe(
            tap_coord,
            pixels_per_em,
            inst.atlas_offset,
            paint_fg,
            &layer_cov,
        );
        acc = tap_acc;
        alpha_sum = alpha_sum + tap_acc.a * tap.z;
    }

    var out_col: vec4<f32>;
    if (do_shadow_blur) {
        let a = fg.a * alpha_sum * clip_cov * inst.opacity;
        out_col = vec4<f32>(fg.rgb * a, a);
    } else if (is_shadow) {
        let a = fg.a * acc.a * clip_cov * inst.opacity;
        out_col = vec4<f32>(fg.rgb * a, a);
    } else {
        out_col = acc * (clip_cov * inst.opacity);
    }
    if (out_col.a <= 0.0) {
        discard;
    }
    return out_col;
}

// ============================================================================
// Pipeline 4: Textured Image Quads
// ============================================================================

struct ImageOut {
    @builtin(position) frag_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) inst_idx: u32,
    @location(2) logical_pos: vec2<f32>,
};

@vertex
fn vs_image(
    @builtin(vertex_index) vid: u32,
    @builtin(instance_index) iid: u32,
) -> ImageOut {
    let inst = instances[iid];
    let uv = quad_corner(vid);
    let pos_local = mix(inst.bounds.xy, inst.bounds.zw, uv);
    let pos_logical = apply_affine(inst.xform_abcd, inst.xform_txty, pos_local);

    var out: ImageOut;
    out.frag_pos = logical_to_ndc(pos_logical);
    out.uv = uv;
    out.inst_idx = iid;
    out.logical_pos = pos_logical;
    return out;
}

@fragment
fn fs_image(in: ImageOut) -> @location(0) vec4<f32> {
    let inst = instances[in.inst_idx];
    let texel = textureSample(img_tex, img_sampler, in.uv);
    let clip_cov = eval_clip_alpha(in.logical_pos, inst.clip_id);
    let col = convert_color(texel);
    let a = col.a * clip_cov * inst.opacity;
    if (a <= 0.0) {
        discard;
    }
    return vec4<f32>(col.rgb * a, a);
}
