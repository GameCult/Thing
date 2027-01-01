//! Pure-Rust vector stroke expander lowering [`PathOp`] contours to consistently
//! wound filled [`PathOp`] contours (**CCW in Y-up**, `A -> D -> C -> B` in Y-down).

use super::ir::{PathOp, StrokeCap, StrokeJoin, StrokeStyle};

/// Cubic Bezier quarter-circle constant: `(4/3) * tan(pi/8)`.
const KAPPA: f32 = 0.55228475;
const MAX_FLATTEN_DEPTH: usize = 10;
const EPS_SQ: f32 = 1e-12;
const DIR_EPS: f32 = 1e-6;

type Pt = (f32, f32);

#[inline]
fn is_finite_pt(p: Pt) -> bool {
    p.0.is_finite() && p.1.is_finite()
}

#[inline]
fn dist_sq(a: Pt, b: Pt) -> f32 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    dx * dx + dy * dy
}

#[inline]
fn add(a: Pt, b: Pt) -> Pt {
    (a.0 + b.0, a.1 + b.1)
}

#[inline]
fn sub(a: Pt, b: Pt) -> Pt {
    (a.0 - b.0, a.1 - b.1)
}

#[inline]
fn scale(v: Pt, s: f32) -> Pt {
    (v.0 * s, v.1 * s)
}

#[inline]
fn lerp(a: Pt, b: Pt, t: f32) -> Pt {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

#[inline]
fn dot(a: Pt, b: Pt) -> f32 {
    a.0 * b.0 + a.1 * b.1
}

#[inline]
fn cross(a: Pt, b: Pt) -> f32 {
    a.0 * b.1 - a.1 * b.0
}

#[inline]
fn normalize(v: Pt) -> Option<Pt> {
    let len_sq = v.0 * v.0 + v.1 * v.1;
    if !len_sq.is_finite() || len_sq <= EPS_SQ {
        return None;
    }
    let inv = 1.0 / len_sq.sqrt();
    if !inv.is_finite() {
        return None;
    }
    Some((v.0 * inv, v.1 * inv))
}

fn flatten_quad(p0: Pt, p1: Pt, p2: Pt, tol_sq: f32, depth: usize, out: &mut Vec<Pt>) {
    if depth >= MAX_FLATTEN_DEPTH {
        push_dedup(out, p2);
        return;
    }
    let mid = lerp(p0, p2, 0.5);
    // Max deviation of a quadratic Bezier from chord p0..p2 is <= 0.5 * ||p1 - mid||.
    if 0.25 * dist_sq(p1, mid) <= tol_sq {
        push_dedup(out, p2);
        return;
    }
    let q0 = lerp(p0, p1, 0.5);
    let q1 = lerp(p1, p2, 0.5);
    let m = lerp(q0, q1, 0.5);
    flatten_quad(p0, q0, m, tol_sq, depth + 1, out);
    flatten_quad(m, q1, p2, tol_sq, depth + 1, out);
}

fn flatten_cubic(p0: Pt, p1: Pt, p2: Pt, p3: Pt, tol_sq: f32, depth: usize, out: &mut Vec<Pt>) {
    if depth >= MAX_FLATTEN_DEPTH {
        push_dedup(out, p3);
        return;
    }
    let e1 = dist_sq(p1, lerp(p0, p3, 1.0 / 3.0));
    let e2 = dist_sq(p2, lerp(p0, p3, 2.0 / 3.0));
    // Max deviation of a cubic Bezier from chord p0..p3 is <= 0.75 * max(||e1||, ||e2||).
    if 0.5625 * e1.max(e2) <= tol_sq {
        push_dedup(out, p3);
        return;
    }
    let a0 = lerp(p0, p1, 0.5);
    let a1 = lerp(p1, p2, 0.5);
    let a2 = lerp(p2, p3, 0.5);
    let b0 = lerp(a0, a1, 0.5);
    let b1 = lerp(a1, a2, 0.5);
    let m = lerp(b0, b1, 0.5);
    flatten_cubic(p0, a0, b0, m, tol_sq, depth + 1, out);
    flatten_cubic(m, b1, a2, p3, tol_sq, depth + 1, out);
}

#[inline]
fn push_dedup(pts: &mut Vec<Pt>, p: Pt) {
    if let Some(&last) = pts.last()
        && dist_sq(last, p) <= EPS_SQ
    {
        return;
    }
    pts.push(p);
}

/// Emit quad `A -> D -> C -> B -> Close` in Y-down (CCW in Y-up).
#[inline]
fn push_ccw_quad(out: &mut Vec<PathOp>, a: Pt, b: Pt, c: Pt, d: Pt) {
    out.push(PathOp::MoveTo { x: a.0, y: a.1 });
    out.push(PathOp::LineTo { x: d.0, y: d.1 });
    out.push(PathOp::LineTo { x: c.0, y: c.1 });
    out.push(PathOp::LineTo { x: b.0, y: b.1 });
    out.push(PathOp::Close);
}

#[inline]
fn push_square_dot(out: &mut Vec<PathOp>, p: Pt, hw: f32) {
    push_ccw_quad(
        out,
        (p.0 - hw, p.1 - hw),
        (p.0 + hw, p.1 - hw),
        (p.0 + hw, p.1 + hw),
        (p.0 - hw, p.1 + hw),
    );
}

#[inline]
fn push_round_dot(out: &mut Vec<PathOp>, p: Pt, hw: f32) {
    let k = hw * KAPPA;
    out.push(PathOp::MoveTo { x: p.0, y: p.1 - hw });
    out.push(PathOp::CubicTo {
        c1x: p.0 - k,
        c1y: p.1 - hw,
        c2x: p.0 - hw,
        c2y: p.1 - k,
        x: p.0 - hw,
        y: p.1,
    });
    out.push(PathOp::CubicTo {
        c1x: p.0 - hw,
        c1y: p.1 + k,
        c2x: p.0 - k,
        c2y: p.1 + hw,
        x: p.0,
        y: p.1 + hw,
    });
    out.push(PathOp::CubicTo {
        c1x: p.0 + k,
        c1y: p.1 + hw,
        c2x: p.0 + hw,
        c2y: p.1 + k,
        x: p.0 + hw,
        y: p.1,
    });
    out.push(PathOp::CubicTo {
        c1x: p.0 + hw,
        c1y: p.1 - k,
        c2x: p.0 + k,
        c2y: p.1 - hw,
        x: p.0,
        y: p.1 - hw,
    });
    out.push(PathOp::Close);
}

/// Emit 2-cubic semicircle from `u0` through `um` to `u1` with `u0 x um < 0` in Y-down (CCW in Y-up).
#[inline]
fn push_semicircle(out: &mut Vec<PathOp>, center: Pt, u0: Pt, um: Pt, u1: Pt, hw: f32) {
    let p0 = add(center, scale(u0, hw));
    let pm = add(center, scale(um, hw));
    let p1 = add(center, scale(u1, hw));
    let k = hw * KAPPA;
    let c1a = add(p0, scale(um, k));
    let c2a = add(pm, scale(u0, k));
    let c1b = add(pm, scale(u1, k));
    let c2b = add(p1, scale(um, k));
    out.push(PathOp::MoveTo { x: p0.0, y: p0.1 });
    out.push(PathOp::CubicTo {
        c1x: c1a.0,
        c1y: c1a.1,
        c2x: c2a.0,
        c2y: c2a.1,
        x: pm.0,
        y: pm.1,
    });
    out.push(PathOp::CubicTo {
        c1x: c1b.0,
        c1y: c1b.1,
        c2x: c2b.0,
        c2y: c2b.1,
        x: p1.0,
        y: p1.1,
    });
    out.push(PathOp::Close);
}

#[inline]
fn push_cap(out: &mut Vec<PathOp>, endpoint: Pt, outward: Pt, cap: StrokeCap, hw: f32) {
    // `n_out = (-outward.1, outward.0)`: for end cap (`outward = t`), `u_start = n_out`, `u_end = -n_out`.
    let n = (-outward.1, outward.0);
    match cap {
        StrokeCap::Butt => {}
        StrokeCap::Square => {
            let a = sub(endpoint, scale(n, hw));
            let d = add(endpoint, scale(n, hw));
            let b = add(a, scale(outward, hw));
            let c = add(d, scale(outward, hw));
            push_ccw_quad(out, a, b, c, d);
        }
        StrokeCap::Round => {
            push_semicircle(out, endpoint, n, outward, (-n.0, -n.1), hw);
        }
    }
}

/// Rotate unit vector `v` by `-angle` in Y-down (CCW in Y-up).
#[inline]
fn rotate_ccw_yup(v: Pt, angle: f32) -> Pt {
    let (s, c) = angle.sin_cos();
    (v.0 * c + v.1 * s, -v.0 * s + v.1 * c)
}

/// Append circular arc around `center` with `radius` from unit vector `u_start` through
/// `sweep` radians in CCW Y-up, ending at `u_end`.
fn push_ccw_arc_cubics(
    out: &mut Vec<PathOp>,
    center: Pt,
    radius: f32,
    u_start: Pt,
    u_end: Pt,
    sweep: f32,
) {
    if radius <= DIR_EPS || sweep <= DIR_EPS {
        return;
    }
    let n_segs = (sweep / std::f32::consts::FRAC_PI_2).ceil().clamp(1.0, 4.0) as usize;
    let seg_sweep = sweep / (n_segs as f32);
    let k = radius * (4.0 / 3.0) * (seg_sweep * 0.25).tan();
    let mut prev_u = u_start;
    let mut prev_pt = add(center, scale(prev_u, radius));
    for i in 1..=n_segs {
        let next_u = if i == n_segs {
            u_end
        } else {
            rotate_ccw_yup(u_start, (i as f32) * seg_sweep)
        };
        let next_pt = add(center, scale(next_u, radius));
        let c1 = add(prev_pt, scale((prev_u.1, -prev_u.0), k));
        let c2 = add(next_pt, scale((-next_u.1, next_u.0), k));
        out.push(PathOp::CubicTo {
            c1x: c1.0,
            c1y: c1.1,
            c2x: c2.0,
            c2y: c2.1,
            x: next_pt.0,
            y: next_pt.1,
        });
        prev_u = next_u;
        prev_pt = next_pt;
    }
}

/// Expand a round-capped tapered line segment `(x0, y0, w0) -> (x1, y1, w1)` into **one**
/// closed CCW-in-Y-up contour using exact outer bitangent angles.
pub(crate) fn expand_tapered_line(
    x0: f32,
    y0: f32,
    w0: f32,
    x1: f32,
    y1: f32,
    w1: f32,
) -> Vec<PathOp> {
    if !x0.is_finite()
        || !y0.is_finite()
        || !w0.is_finite()
        || w0 < 0.0
        || !x1.is_finite()
        || !y1.is_finite()
        || !w1.is_finite()
        || w1 < 0.0
    {
        return Vec::new();
    }
    let r0 = w0 * 0.5;
    let r1 = w1 * 0.5;
    let r_max = r0.max(r1);
    if r_max <= DIR_EPS {
        return Vec::new();
    }
    let p0 = (x0, y0);
    let p1 = (x1, y1);
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len = dx.hypot(dy);
    let mut out = Vec::new();
    if !len.is_finite() || len <= DIR_EPS || (r0 - r1).abs() >= len {
        let center = if r0 >= r1 { p0 } else { p1 };
        push_round_dot(&mut out, center, r_max);
        return out;
    }

    let sin_a = ((r0 - r1) / len).clamp(-1.0, 1.0);
    let cos_a = (1.0 - sin_a * sin_a).max(0.0).sqrt();
    let u = (dx / len, dy / len);
    let n = (-u.1, u.0);
    let n_a = add(scale(u, sin_a), scale(n, cos_a));
    let n_b = sub(scale(u, sin_a), scale(n, cos_a));

    let phi = sin_a.acos();
    let sweep_p1 = 2.0 * phi;
    let sweep_p0 = std::f32::consts::TAU - sweep_p1;

    let start_p0 = add(p0, scale(n_a, r0));
    let start_p1 = add(p1, scale(n_a, r1));
    let end_p0 = add(p0, scale(n_b, r0));

    out.push(PathOp::MoveTo { x: start_p0.0, y: start_p0.1 });
    out.push(PathOp::LineTo { x: start_p1.0, y: start_p1.1 });
    push_ccw_arc_cubics(&mut out, p1, r1, n_a, n_b, sweep_p1);
    out.push(PathOp::LineTo { x: end_p0.0, y: end_p0.1 });
    push_ccw_arc_cubics(&mut out, p0, r0, n_b, n_a, sweep_p0);
    out.push(PathOp::Close);
    out
}

/// Emit a join between incoming unit tangent `t0` and outgoing unit tangent `t1` at `p`.
fn push_join(
    out: &mut Vec<PathOp>,
    p: Pt,
    t0: Pt,
    t1: Pt,
    join: StrokeJoin,
    miter_limit: f32,
    hw: f32,
) {
    let n0 = (-t0.1, t0.0);
    let n1 = (-t1.1, t1.0);
    let c = cross(t0, t1);
    let d = dot(t0, t1).clamp(-1.0, 1.0);

    if c.abs() <= DIR_EPS {
        if d < 0.0 && join == StrokeJoin::Round {
            // 180-degree reversal: emit semicircle facing incoming direction `t0`.
            push_semicircle(out, p, n0, t0, (-n0.0, -n0.1), hw);
        }
        return;
    }

    // Choose outer unit normals `u_start`, `u_end` so `cross(u_start, u_end) < 0` in Y-down.
    let (u_start, u_end) = if c > 0.0 {
        ((-n1.0, -n1.1), (-n0.0, -n0.1))
    } else {
        (n0, n1)
    };
    let v_start = add(p, scale(u_start, hw));
    let v_end = add(p, scale(u_end, hw));

    match join {
        StrokeJoin::Bevel => {
            out.push(PathOp::MoveTo { x: p.0, y: p.1 });
            out.push(PathOp::LineTo { x: v_start.0, y: v_start.1 });
            out.push(PathOp::LineTo { x: v_end.0, y: v_end.1 });
            out.push(PathOp::Close);
        }
        StrokeJoin::Miter => {
            let denom = 1.0 + d;
            let fits_limit = denom > DIR_EPS && (2.0 / denom).sqrt() <= miter_limit;
            if fits_limit {
                let miter_off = scale(add(u_start, u_end), hw / denom);
                let miter_pt = add(p, miter_off);
                out.push(PathOp::MoveTo { x: p.0, y: p.1 });
                out.push(PathOp::LineTo { x: v_start.0, y: v_start.1 });
                out.push(PathOp::LineTo { x: miter_pt.0, y: miter_pt.1 });
                out.push(PathOp::LineTo { x: v_end.0, y: v_end.1 });
                out.push(PathOp::Close);
            } else {
                out.push(PathOp::MoveTo { x: p.0, y: p.1 });
                out.push(PathOp::LineTo { x: v_start.0, y: v_start.1 });
                out.push(PathOp::LineTo { x: v_end.0, y: v_end.1 });
                out.push(PathOp::Close);
            }
        }
        StrokeJoin::Round => {
            let theta = d.acos();
            let Some(u_mid) = normalize(add(u_start, u_end)) else {
                push_semicircle(out, p, n0, t0, (-n0.0, -n0.1), hw);
                return;
            };
            let half_step = theta * 0.5;
            let alpha = (4.0 / 3.0) * (half_step * 0.25).tan();
            let k = hw * alpha;

            let p_mid = add(p, scale(u_mid, hw));
            // For ua x ub < 0 in Y-down, forward tangent at ua is (ua.1, -ua.0)
            // and backward tangent at ub is (-ub.1, ub.0).
            let c1a = add(v_start, scale((u_start.1, -u_start.0), k));
            let c2a = add(p_mid, scale((-u_mid.1, u_mid.0), k));
            let c1b = add(p_mid, scale((u_mid.1, -u_mid.0), k));
            let c2b = add(v_end, scale((-u_end.1, u_end.0), k));

            out.push(PathOp::MoveTo { x: p.0, y: p.1 });
            out.push(PathOp::LineTo { x: v_start.0, y: v_start.1 });
            out.push(PathOp::CubicTo {
                c1x: c1a.0,
                c1y: c1a.1,
                c2x: c2a.0,
                c2y: c2a.1,
                x: p_mid.0,
                y: p_mid.1,
            });
            out.push(PathOp::CubicTo {
                c1x: c1b.0,
                c1y: c1b.1,
                c2x: c2b.0,
                c2y: c2b.1,
                x: v_end.0,
                y: v_end.1,
            });
            out.push(PathOp::Close);
        }
    }
}

fn expand_polyline(
    out: &mut Vec<PathOp>,
    pts: &mut Vec<Pt>,
    closed: bool,
    stroke: StrokeStyle,
    miter_limit: f32,
) {
    if pts.is_empty() {
        return;
    }
    if closed && pts.len() > 1 && dist_sq(pts[0], pts[pts.len() - 1]) <= EPS_SQ {
        pts.pop();
    }
    let hw = stroke.width * 0.5;
    if pts.len() == 1 {
        let p = pts[0];
        match stroke.cap {
            StrokeCap::Butt => {}
            StrokeCap::Square => push_square_dot(out, p, hw),
            StrokeCap::Round => push_round_dot(out, p, hw),
        }
        return;
    }

    let seg_count = if closed { pts.len() } else { pts.len() - 1 };
    let mut dirs: Vec<Option<Pt>> = Vec::with_capacity(seg_count);
    for i in 0..seg_count {
        let p0 = pts[i];
        let p1 = pts[(i + 1) % pts.len()];
        let dir = normalize(sub(p1, p0));
        if let Some(t) = dir {
            let n = (-t.1, t.0);
            let a = sub(p0, scale(n, hw));
            let b = sub(p1, scale(n, hw));
            let c = add(p1, scale(n, hw));
            let d = add(p0, scale(n, hw));
            push_ccw_quad(out, a, b, c, d);
        }
        dirs.push(dir);
    }

    if closed {
        for i in 0..seg_count {
            let prev = (i + seg_count - 1) % seg_count;
            if let (Some(t0), Some(t1)) = (dirs[prev], dirs[i]) {
                push_join(out, pts[i], t0, t1, stroke.join, miter_limit, hw);
            }
        }
    } else {
        if let Some(t0) = dirs.first().copied().flatten() {
            push_cap(out, pts[0], (-t0.0, -t0.1), stroke.cap, hw);
        }
        for i in 1..seg_count {
            if let (Some(t0), Some(t1)) = (dirs[i - 1], dirs[i]) {
                push_join(out, pts[i], t0, t1, stroke.join, miter_limit, hw);
            }
        }
        if let Some(t_last) = dirs.last().copied().flatten() {
            push_cap(out, pts[pts.len() - 1], t_last, stroke.cap, hw);
        }
    }
}

/// Expand raw outline [`PathOp`]s with `stroke` into filled contours wound **CCW in Y-up**.
///
/// Analytic `Circle` and `RoundedRect` with `stroke_width: None` are promoted to
/// `stroke_width: Some(stroke.width)`; `Rect { stroke_width: None }` is lowered as a 4-point
/// closed contour so `stroke.join` and `stroke.miter_limit` apply.
pub fn expand_stroke(ops: &[PathOp], stroke: StrokeStyle) -> Vec<PathOp> {
    if ops.is_empty() || !stroke.width.is_finite() || stroke.width <= 0.0 {
        return Vec::new();
    }
    let hw = stroke.width * 0.5;
    let tol = (hw * 0.05).max(1e-4);
    let tol_sq = tol * tol;
    let miter_limit = if stroke.miter_limit.is_finite() {
        stroke.miter_limit.max(1.0)
    } else {
        1.0
    };

    let mut out = Vec::new();
    let mut active_pts: Vec<Pt> = Vec::new();
    let mut current_pt: Option<Pt> = None;

    let flush_open = |out: &mut Vec<PathOp>, pts: &mut Vec<Pt>| {
        if !pts.is_empty() {
            expand_polyline(out, pts, false, stroke, miter_limit);
            pts.clear();
        }
    };

    for &op in ops {
        match op {
            PathOp::MoveTo { x, y } => {
                flush_open(&mut out, &mut active_pts);
                let p = (x, y);
                if is_finite_pt(p) {
                    active_pts.push(p);
                    current_pt = Some(p);
                } else {
                    current_pt = None;
                }
            }
            PathOp::LineTo { x, y } => {
                let p = (x, y);
                if !is_finite_pt(p) {
                    continue;
                }
                if active_pts.is_empty() {
                    if let Some(cur) = current_pt {
                        active_pts.push(cur);
                    }
                }
                push_dedup(&mut active_pts, p);
                current_pt = Some(p);
            }
            PathOp::QuadTo { cx, cy, x, y } => {
                let (c, p) = ((cx, cy), (x, y));
                if !is_finite_pt(c) || !is_finite_pt(p) {
                    continue;
                }
                let Some(p0) = current_pt else { continue };
                if active_pts.is_empty() {
                    active_pts.push(p0);
                }
                flatten_quad(p0, c, p, tol_sq, 0, &mut active_pts);
                current_pt = Some(p);
            }
            PathOp::CubicTo { c1x, c1y, c2x, c2y, x, y } => {
                let (c1, c2, p) = ((c1x, c1y), (c2x, c2y), (x, y));
                if !is_finite_pt(c1) || !is_finite_pt(c2) || !is_finite_pt(p) {
                    continue;
                }
                let Some(p0) = current_pt else { continue };
                if active_pts.is_empty() {
                    active_pts.push(p0);
                }
                flatten_cubic(p0, c1, c2, p, tol_sq, 0, &mut active_pts);
                current_pt = Some(p);
            }
            PathOp::Close => {
                if !active_pts.is_empty() {
                    let first = active_pts[0];
                    expand_polyline(&mut out, &mut active_pts, true, stroke, miter_limit);
                    active_pts.clear();
                    current_pt = Some(first);
                }
            }
            PathOp::Rect { mut x, mut y, mut w, mut h, stroke_width: None } => {
                flush_open(&mut out, &mut active_pts);
                current_pt = None;
                if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
                    continue;
                }
                if w < 0.0 {
                    x += w;
                    w = -w;
                }
                if h < 0.0 {
                    y += h;
                    h = -h;
                }
                let mut rect_pts = Vec::with_capacity(4);
                push_dedup(&mut rect_pts, (x, y));
                push_dedup(&mut rect_pts, (x + w, y));
                push_dedup(&mut rect_pts, (x + w, y + h));
                push_dedup(&mut rect_pts, (x, y + h));
                expand_polyline(&mut out, &mut rect_pts, true, stroke, miter_limit);
            }
            PathOp::Circle { cx, cy, r, stroke_width: None } => {
                flush_open(&mut out, &mut active_pts);
                current_pt = None;
                if cx.is_finite() && cy.is_finite() && r.is_finite() && r > 0.0 {
                    out.push(PathOp::Circle {
                        cx,
                        cy,
                        r,
                        stroke_width: Some(stroke.width),
                    });
                }
            }
            PathOp::RoundedRect { mut x, mut y, mut w, mut h, radii, stroke_width: None } => {
                flush_open(&mut out, &mut active_pts);
                current_pt = None;
                if !x.is_finite()
                    || !y.is_finite()
                    || !w.is_finite()
                    || !h.is_finite()
                    || !radii.tl.is_finite()
                    || !radii.tr.is_finite()
                    || !radii.br.is_finite()
                    || !radii.bl.is_finite()
                {
                    continue;
                }
                if w < 0.0 {
                    x += w;
                    w = -w;
                }
                if h < 0.0 {
                    y += h;
                    h = -h;
                }
                out.push(PathOp::RoundedRect {
                    x,
                    y,
                    w,
                    h,
                    radii,
                    stroke_width: Some(stroke.width),
                });
            }
            pre_expanded => {
                flush_open(&mut out, &mut active_pts);
                current_pt = None;
                out.push(pre_expanded);
            }
        }
    }

    flush_open(&mut out, &mut active_pts);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::CornerRadii;

    fn contour_signed_areas_ydown(ops: &[PathOp]) -> Vec<f64> {
        let mut areas = Vec::new();
        let mut poly: Vec<(f64, f64)> = Vec::new();
        let mut cur = (0.0f64, 0.0f64);
        let sample_cubic = |poly: &mut Vec<(f64, f64)>, p0: (f64, f64), c1: (f64, f64), c2: (f64, f64), p3: (f64, f64)| {
            for i in 1..=8 {
                let t = i as f64 / 8.0;
                let u = 1.0 - t;
                let x = u * u * u * p0.0 + 3.0 * u * u * t * c1.0 + 3.0 * u * t * t * c2.0 + t * t * t * p3.0;
                let y = u * u * u * p0.1 + 3.0 * u * u * t * c1.1 + 3.0 * u * t * t * c2.1 + t * t * t * p3.1;
                poly.push((x, y));
            }
        };
        for &op in ops {
            match op {
                PathOp::MoveTo { x, y } => {
                    poly.clear();
                    cur = (f64::from(x), f64::from(y));
                    poly.push(cur);
                }
                PathOp::LineTo { x, y } => {
                    cur = (f64::from(x), f64::from(y));
                    poly.push(cur);
                }
                PathOp::CubicTo { c1x, c1y, c2x, c2y, x, y } => {
                    let p3 = (f64::from(x), f64::from(y));
                    sample_cubic(
                        &mut poly,
                        cur,
                        (f64::from(c1x), f64::from(c1y)),
                        (f64::from(c2x), f64::from(c2y)),
                        p3,
                    );
                    cur = p3;
                }
                PathOp::Close => {
                    if poly.len() >= 3 {
                        let mut sum = 0.0;
                        for i in 0..poly.len() {
                            let a = poly[i];
                            let b = poly[(i + 1) % poly.len()];
                            sum += a.0 * b.1 - b.0 * a.1;
                        }
                        areas.push(0.5 * sum);
                    }
                    poly.clear();
                }
                _ => {}
            }
        }
        areas
    }

    fn bounds_of(ops: &[PathOp]) -> (f32, f32, f32, f32) {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut add_pt = |x: f32, y: f32| {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        };
        for &op in ops {
            match op {
                PathOp::MoveTo { x, y } | PathOp::LineTo { x, y } => add_pt(x, y),
                PathOp::CubicTo { c1x, c1y, c2x, c2y, x, y } => {
                    add_pt(c1x, c1y);
                    add_pt(c2x, c2y);
                    add_pt(x, y);
                }
                _ => {}
            }
        }
        (min_x, min_y, max_x, max_y)
    }

    #[test]
    fn zero_panic_on_empty_nonpositive_nan_and_collinear() {
        let line = [PathOp::MoveTo { x: 0.0, y: 0.0 }, PathOp::LineTo { x: 10.0, y: 0.0 }];
        assert!(expand_stroke(&[], StrokeStyle::default()).is_empty());
        assert!(expand_stroke(&line, StrokeStyle { width: 0.0, ..Default::default() }).is_empty());
        assert!(expand_stroke(&line, StrokeStyle { width: -2.0, ..Default::default() }).is_empty());
        assert!(expand_stroke(&line, StrokeStyle { width: f32::NAN, ..Default::default() }).is_empty());

        let with_nan = [
            PathOp::MoveTo { x: 0.0, y: 0.0 },
            PathOp::LineTo { x: f32::NAN, y: 5.0 },
            PathOp::LineTo { x: 10.0, y: 0.0 },
        ];
        let out_nan = expand_stroke(&with_nan, StrokeStyle { width: 2.0, ..Default::default() });
        assert!(!out_nan.is_empty());

        let collinear = [
            PathOp::MoveTo { x: 0.0, y: 0.0 },
            PathOp::LineTo { x: 5.0, y: 0.0 },
            PathOp::LineTo { x: 10.0, y: 0.0 },
        ];
        let out_col = expand_stroke(&collinear, StrokeStyle { width: 2.0, ..Default::default() });
        let areas = contour_signed_areas_ydown(&out_col);
        assert_eq!(areas.len(), 2);
        assert!(areas.iter().all(|&a| a < 0.0));
    }

    #[test]
    fn open_polyline_caps_butt_square_round() {
        let line = [PathOp::MoveTo { x: 10.0, y: 20.0 }, PathOp::LineTo { x: 30.0, y: 20.0 }];

        let butt = expand_stroke(
            &line,
            StrokeStyle { width: 4.0, cap: StrokeCap::Butt, join: StrokeJoin::Miter, miter_limit: 4.0 },
        );
        assert_eq!(bounds_of(&butt), (10.0, 18.0, 30.0, 22.0));
        assert!(contour_signed_areas_ydown(&butt).iter().all(|&a| a < 0.0));

        let square = expand_stroke(
            &line,
            StrokeStyle { width: 4.0, cap: StrokeCap::Square, join: StrokeJoin::Miter, miter_limit: 4.0 },
        );
        assert_eq!(bounds_of(&square), (8.0, 18.0, 32.0, 22.0));
        let sq_areas = contour_signed_areas_ydown(&square);
        assert_eq!(sq_areas.len(), 3);
        assert!(sq_areas.iter().all(|&a| a < 0.0));

        let round = expand_stroke(
            &line,
            StrokeStyle { width: 4.0, cap: StrokeCap::Round, join: StrokeJoin::Miter, miter_limit: 4.0 },
        );
        assert_eq!(bounds_of(&round), (8.0, 18.0, 32.0, 22.0));
        assert!(round.iter().any(|op| matches!(op, PathOp::CubicTo { .. })));
        let rd_areas = contour_signed_areas_ydown(&round);
        assert_eq!(rd_areas.len(), 3);
        assert!(rd_areas.iter().all(|&a| a < 0.0));
    }

    #[test]
    fn closed_triangle_and_acute_miter_limit_clip_to_bevel() {
        let tri = [
            PathOp::MoveTo { x: 0.0, y: 0.0 },
            PathOp::LineTo { x: 40.0, y: 0.0 },
            PathOp::LineTo { x: 20.0, y: 30.0 },
            PathOp::Close,
        ];
        let stroked_tri = expand_stroke(
            &tri,
            StrokeStyle { width: 4.0, cap: StrokeCap::Butt, join: StrokeJoin::Miter, miter_limit: 4.0 },
        );
        let tri_areas = contour_signed_areas_ydown(&stroked_tri);
        assert_eq!(tri_areas.len(), 6, "3 quads + 3 wraparound joins");
        assert!(tri_areas.iter().all(|&a| a < 0.0));

        // Very sharp acute angle (~11.4 deg) -> miter ratio ~10.0 > miter_limit 4.0 -> clips to bevel.
        let acute = [
            PathOp::MoveTo { x: 0.0, y: 0.0 },
            PathOp::LineTo { x: 50.0, y: 0.0 },
            PathOp::LineTo { x: 0.0, y: 10.0 },
        ];
        let mitered = expand_stroke(
            &acute,
            StrokeStyle { width: 4.0, cap: StrokeCap::Butt, join: StrokeJoin::Miter, miter_limit: 4.0 },
        );
        let beveled = expand_stroke(
            &acute,
            StrokeStyle { width: 4.0, cap: StrokeCap::Butt, join: StrokeJoin::Bevel, miter_limit: 4.0 },
        );
        assert_eq!(mitered, beveled, "exceeding miter_limit must clip cleanly to bevel");

        let unclipped = expand_stroke(
            &acute,
            StrokeStyle { width: 4.0, cap: StrokeCap::Butt, join: StrokeJoin::Miter, miter_limit: 20.0 },
        );
        assert_ne!(unclipped, beveled);
        assert!(bounds_of(&unclipped).2 > bounds_of(&beveled).2);

        // 180-degree reversal with Round join emits semicircle cap.
        let reversal = [
            PathOp::MoveTo { x: 0.0, y: 0.0 },
            PathOp::LineTo { x: 20.0, y: 0.0 },
            PathOp::LineTo { x: 0.0, y: 0.0 },
        ];
        let rev_round = expand_stroke(
            &reversal,
            StrokeStyle { width: 4.0, cap: StrokeCap::Butt, join: StrokeJoin::Round, miter_limit: 4.0 },
        );
        assert!(rev_round.iter().any(|op| matches!(op, PathOp::CubicTo { .. })));
        assert!((bounds_of(&rev_round).2 - 22.0).abs() < 1e-4);
        assert!(contour_signed_areas_ydown(&rev_round).iter().all(|&a| a < 0.0));
    }

    #[test]
    fn quad_and_cubic_flattening_bounds_and_winding() {
        let quad = [
            PathOp::MoveTo { x: 0.0, y: 0.0 },
            PathOp::QuadTo { cx: 20.0, cy: 40.0, x: 40.0, y: 0.0 },
        ];
        let out_q = expand_stroke(&quad, StrokeStyle { width: 2.0, ..Default::default() });
        assert!(out_q.len() > 20, "QuadTo must subdivide into smooth polyline");
        assert!(contour_signed_areas_ydown(&out_q).iter().all(|&a| a < 0.0));

        let cubic = [
            PathOp::MoveTo { x: 0.0, y: 20.0 },
            PathOp::CubicTo { c1x: 10.0, c1y: 0.0, c2x: 30.0, c2y: 40.0, x: 40.0, y: 20.0 },
        ];
        let out_c = expand_stroke(
            &cubic,
            StrokeStyle { width: 4.0, cap: StrokeCap::Round, join: StrokeJoin::Round, miter_limit: 4.0 },
        );
        assert!(out_c.len() > 20, "CubicTo must subdivide into smooth polyline");
        let b = bounds_of(&out_c);
        assert!(b.0 <= -2.0 + 1e-4 && b.2 >= 42.0 - 1e-4);
        assert!(contour_signed_areas_ydown(&out_c).iter().all(|&a| a < 0.0));
    }

    #[test]
    fn degenerate_dot_emits_cap_shape_for_round_and_square_only() {
        let dot = [PathOp::MoveTo { x: 10.0, y: 15.0 }, PathOp::LineTo { x: 10.0, y: 15.0 }];
        assert!(expand_stroke(&dot, StrokeStyle { width: 6.0, cap: StrokeCap::Butt, ..Default::default() }).is_empty());

        let sq = expand_stroke(&dot, StrokeStyle { width: 6.0, cap: StrokeCap::Square, ..Default::default() });
        assert_eq!(bounds_of(&sq), (7.0, 12.0, 13.0, 18.0));
        let sq_areas = contour_signed_areas_ydown(&sq);
        assert_eq!(sq_areas.len(), 1);
        assert!(sq_areas[0] < 0.0);

        let rd = expand_stroke(&dot, StrokeStyle { width: 6.0, cap: StrokeCap::Round, ..Default::default() });
        assert_eq!(bounds_of(&rd), (7.0, 12.0, 13.0, 18.0));
        let rd_areas = contour_signed_areas_ydown(&rd);
        assert_eq!(rd_areas.len(), 1);
        assert!(rd_areas[0] < 0.0);
    }

    #[test]
    fn self_intersecting_figure_eight_contours_share_one_nonzero_winding_sign() {
        let fig8 = [
            PathOp::MoveTo { x: 0.0, y: 0.0 },
            PathOp::LineTo { x: 40.0, y: 40.0 },
            PathOp::LineTo { x: 40.0, y: 0.0 },
            PathOp::LineTo { x: 0.0, y: 40.0 },
            PathOp::Close,
        ];
        let expanded = expand_stroke(
            &fig8,
            StrokeStyle { width: 4.0, cap: StrokeCap::Butt, join: StrokeJoin::Round, miter_limit: 4.0 },
        );
        let areas = contour_signed_areas_ydown(&expanded);
        assert_eq!(areas.len(), 8, "4 segments + 4 joins");
        assert!(areas.iter().all(|&a| a < -1e-4), "every contour must share negative Y-down (CCW Y-up) area: {areas:?}");
    }

    #[test]
    fn analytic_rect_circle_and_rounded_rect_lowering() {
        let stroke = StrokeStyle { width: 3.0, cap: StrokeCap::Butt, join: StrokeJoin::Bevel, miter_limit: 4.0 };
        let rect_out = expand_stroke(
            &[PathOp::Rect { x: 10.0, y: 20.0, w: 30.0, h: 40.0, stroke_width: None }],
            stroke,
        );
        assert!(rect_out.iter().all(|op| !matches!(op, PathOp::Rect { .. })));
        let areas = contour_signed_areas_ydown(&rect_out);
        assert_eq!(areas.len(), 8, "4 edges + 4 bevel joins");
        assert!(areas.iter().all(|&a| a < 0.0));

        let shapes = expand_stroke(
            &[
                PathOp::Circle { cx: 12.0, cy: 14.0, r: 8.0, stroke_width: None },
                PathOp::RoundedRect {
                    x: 2.0,
                    y: 4.0,
                    w: 20.0,
                    h: 10.0,
                    radii: CornerRadii::uniform(3.0),
                    stroke_width: None,
                },
            ],
            stroke,
        );
        assert_eq!(
            shapes,
            vec![
                PathOp::Circle { cx: 12.0, cy: 14.0, r: 8.0, stroke_width: Some(3.0) },
                PathOp::RoundedRect {
                    x: 2.0,
                    y: 4.0,
                    w: 20.0,
                    h: 10.0,
                    radii: CornerRadii::uniform(3.0),
                    stroke_width: Some(3.0),
                },
            ]
        );
    }

    fn all_coords_finite(ops: &[PathOp]) -> bool {
        ops.iter().all(|op| match *op {
            PathOp::MoveTo { x, y } | PathOp::LineTo { x, y } => x.is_finite() && y.is_finite(),
            PathOp::CubicTo { c1x, c1y, c2x, c2y, x, y } => {
                c1x.is_finite() && c1y.is_finite() && c2x.is_finite() && c2y.is_finite() && x.is_finite() && y.is_finite()
            }
            PathOp::Close => true,
            _ => false,
        })
    }

    fn sampled_bounds_of(ops: &[PathOp]) -> (f32, f32, f32, f32) {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut cur = (0.0f32, 0.0f32);
        let mut add_pt = |x: f32, y: f32| {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        };
        for &op in ops {
            match op {
                PathOp::MoveTo { x, y } | PathOp::LineTo { x, y } => {
                    cur = (x, y);
                    add_pt(x, y);
                }
                PathOp::CubicTo { c1x, c1y, c2x, c2y, x, y } => {
                    for i in 1..=16 {
                        let t = i as f32 / 16.0;
                        let u = 1.0 - t;
                        let px = u * u * u * cur.0 + 3.0 * u * u * t * c1x + 3.0 * u * t * t * c2x + t * t * t * x;
                        let py = u * u * u * cur.1 + 3.0 * u * u * t * c1y + 3.0 * u * t * t * c2y + t * t * t * y;
                        add_pt(px, py);
                    }
                    cur = (x, y);
                }
                _ => {}
            }
        }
        (min_x, min_y, max_x, max_y)
    }

    #[test]
    fn tapered_round_line_emits_single_closed_ccw_capsule() {
        // Uniform capsule
        let uniform = expand_tapered_line(10.0, 20.0, 4.0, 30.0, 20.0, 4.0);
        assert!(all_coords_finite(&uniform));
        assert_eq!(uniform.iter().filter(|op| matches!(op, PathOp::MoveTo { .. })).count(), 1);
        assert_eq!(uniform.iter().filter(|op| matches!(op, PathOp::Close)).count(), 1);
        let b = sampled_bounds_of(&uniform);
        assert!((b.0 - 8.0).abs() < 1e-3 && (b.1 - 18.0).abs() < 1e-3);
        assert!((b.2 - 32.0).abs() < 1e-3 && (b.3 - 22.0).abs() < 1e-3);
        let areas = contour_signed_areas_ydown(&uniform);
        assert_eq!(areas.len(), 1);
        assert!(areas[0] < -1.0, "expected CCW Y-up (negative Y-down area): {areas:?}");

        // Tapered r0 > r1 (sweep > pi around p0 -> 3+ cubic segments)
        let tapered_big_start = expand_tapered_line(0.0, 0.0, 12.0, 10.0, 0.0, 2.0);
        assert!(all_coords_finite(&tapered_big_start));
        assert_eq!(tapered_big_start.iter().filter(|op| matches!(op, PathOp::MoveTo { .. })).count(), 1);
        let areas_bs = contour_signed_areas_ydown(&tapered_big_start);
        assert_eq!(areas_bs.len(), 1);
        assert!(areas_bs[0] < -1.0);
        let b_bs = sampled_bounds_of(&tapered_big_start);
        assert!((b_bs.0 - (-6.0)).abs() < 1e-2 && (b_bs.1 - (-6.0)).abs() < 1e-2, "got {b_bs:?}");
        assert!((b_bs.2 - 11.0).abs() < 1e-2 && (b_bs.3 - 6.0).abs() < 1e-2, "got {b_bs:?}");

        // Tapered r0 < r1 (sweep > pi around p1 -> 3+ cubic segments)
        let tapered_big_end = expand_tapered_line(0.0, 0.0, 2.0, 10.0, 0.0, 12.0);
        assert!(all_coords_finite(&tapered_big_end));
        assert_eq!(tapered_big_end.iter().filter(|op| matches!(op, PathOp::MoveTo { .. })).count(), 1);
        let areas_be = contour_signed_areas_ydown(&tapered_big_end);
        assert_eq!(areas_be.len(), 1);
        assert!(areas_be[0] < -1.0);
        let b_be = sampled_bounds_of(&tapered_big_end);
        assert!((b_be.0 - (-1.0)).abs() < 1e-2 && (b_be.1 - (-6.0)).abs() < 1e-2, "got {b_be:?}");
        assert!((b_be.2 - 16.0).abs() < 1e-2 && (b_be.3 - 6.0).abs() < 1e-2, "got {b_be:?}");

        // |r0 - r1| >= len collapses cleanly to larger circle
        let contained = expand_tapered_line(0.0, 0.0, 4.0, 3.0, 0.0, 12.0);
        assert!(all_coords_finite(&contained));
        let areas_ct = contour_signed_areas_ydown(&contained);
        assert_eq!(areas_ct.len(), 1);
        assert!(areas_ct[0] < -1.0);
        let b_ct = sampled_bounds_of(&contained);
        assert!((b_ct.0 - (-3.0)).abs() < 1e-2 && (b_ct.2 - 9.0).abs() < 1e-2, "got {b_ct:?}");

        // Zero-length collapses cleanly to dot
        let zero_len = expand_tapered_line(5.0, 7.0, 6.0, 5.0, 7.0, 2.0);
        assert!(all_coords_finite(&zero_len));
        let areas_zl = contour_signed_areas_ydown(&zero_len);
        assert_eq!(areas_zl.len(), 1);
        assert!(areas_zl[0] < -1.0);
        assert_eq!(sampled_bounds_of(&zero_len), (2.0, 4.0, 8.0, 10.0));

        // Zero-width returns empty
        assert!(expand_tapered_line(0.0, 0.0, 0.0, 10.0, 0.0, 0.0).is_empty());
    }
}
