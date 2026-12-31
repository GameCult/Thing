//! Render: a `BoundTree`, its `LaidTree`, the scroll offsets and a theme become the closed command
//! list and the placed geometry hit-test, IME and accessibility read. A pure function: it reads
//! no port, no clock and no state, and equal inputs give an equal `Rendered`.
//!
//! This is the one place device px become logical px (divided by the scale) and scroll offsets
//! apply. Paint order is `LaidTree` order, which layout owns; render only looks nodes up.

mod ir;
mod leaf;
mod plot;
mod scroll;
mod stroke;

use std::collections::HashMap;

use thing_contract::{Anchor, BoxNode, ColorVal, Node, Rgba, ValFiniteF64, ValOpacity};

pub use ir::{
    Affine2D, CornerRadii, DropShadow, FillPaint, Gradient, GradientKind, GradientStop, IrIndex,
    IrSpan, PathOp, RenderIr, RenderIrError, RenderOp, StrokeCap, StrokeJoin, StrokeStyle,
    TextRunRef, balanced, validate,
};
pub use scroll::{ScrollOffsets, clamp};
pub use stroke::expand_stroke;

use crate::bind::{Bound, BoundTree, Field, ResolvedVal, common};
use crate::command::NodeStates;
use crate::diagnostic::{Code, Diagnostic};
use crate::input::Drafts;
use crate::layout::{LaidControl, LaidTree, MAX_DEVICE, Measure, Rect};
use crate::theme::{Theme, fallback};

/// What a frame is drawn with. `viewport` is what layout was given (logical px).
#[derive(Clone, Copy, Debug)]
pub struct RenderInput<'a> {
    pub scale: f32,
    pub viewport: (f32, f32),
    pub scroll: &'a ScrollOffsets,
    pub theme: &'a Theme,
    pub session: Session<'a>,
}

/// What render draws of keyboard focus: the focused laid node, whether its ring shows, and
/// whether the host window has focus (so pointer-focused inputs draw a caret without a focus ring).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusView<'a> {
    pub node: &'a String,
    pub visible: bool,
    pub window: bool,
}

/// What the user has done that the documents and state do not say: the drafts that draw over bound
/// values, the node states (busy, marked) commands derived, and the keyboard focus ring.
/// `Session::EMPTY` is a surface nobody has touched; a frame drawn with it is the frame the bound tree alone gives.
#[derive(Clone, Copy, Debug)]
pub struct Session<'a> {
    pub drafts: Option<&'a Drafts>,
    pub states: Option<&'a NodeStates>,
    pub focus: Option<FocusView<'a>>,
}

impl Session<'static> {
    pub const EMPTY: Session<'static> = Session { drafts: None, states: None, focus: None };
}

impl<'a> Session<'a> {
    pub fn new(drafts: &'a Drafts, states: &'a NodeStates) -> Self {
        Self { drafts: Some(drafts), states: Some(states), focus: None }
    }

    pub fn with_focus(mut self, focus: Option<FocusView<'a>>) -> Self {
        self.focus = focus;
        self
    }
}

/// A laid node as it is on screen. `rect` is the scrolled border box in logical px (cells);
/// `visible` is `rect` cut by the clips open around it, `None` when nothing of it shows;
/// `content` is a laid control's logical content box (`None` for non-controls and Slider).
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub id: String,
    pub rect: Rect,
    pub visible: Option<Rect>,
    pub content: Option<Rect>,
}

/// The frame: IR in paint order, `placed` in the same order, and the diagnostics of the
/// frame (layout's, then render's).
#[derive(Clone, Debug, PartialEq)]
pub struct Rendered {
    pub ir: RenderIr,
    pub placed: Vec<Placed>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Device px per logical px: `scale` when it is finite and positive, else 1.
/// The one owner of the rule: render divides by it, and input multiplies by it.
pub(crate) fn device_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 { scale } else { 1.0 }
}

pub fn render(tree: &BoundTree, laid: &LaidTree, input: &RenderInput, text: &mut dyn Measure) -> Rendered {
    let nodes = tree.index();
    let k = device_scale(input.scale);
    let mut ids = HashMap::new();
    for (i, node) in laid.nodes.iter().enumerate() {
        ids.entry(&node.id).or_insert(i);
    }
    let mut painter = Painter {
        tree,
        laid,
        input,
        nodes,
        ids,
        k,
        shift: Vec::with_capacity(laid.nodes.len()),
        inner: Vec::with_capacity(laid.nodes.len()),
        effective_opacity: Vec::with_capacity(laid.nodes.len()),
        pushed: vec![(false, false, false); laid.nodes.len()],
        stack: Vec::new(),
        clips: Vec::new(),
        out: Rendered { ir: RenderIr::default(), placed: Vec::new(), diagnostics: laid.diagnostics.clone() },
    };
    for i in 0..laid.nodes.len() {
        painter.enter(i, text);
    }
    while let Some(top) = painter.stack.pop() {
        painter.close(top);
    }
    painter.out
}

struct Painter<'a> {
    tree: &'a BoundTree,
    laid: &'a LaidTree,
    input: &'a RenderInput<'a>,
    nodes: HashMap<&'a String, &'a Node>,
    ids: HashMap<&'a String, usize>,
    k: f32,
    /// Per laid node so far: the device translation it is drawn under, and the one its children
    /// are drawn under (that minus its own clamped offset).
    shift: Vec<(f32, f32)>,
    inner: Vec<(f32, f32)>,
    /// Per laid node so far: effective composed opacity in [0.0, 1.0].
    effective_opacity: Vec<f32>,
    /// Per laid node: (opacity_pushed_to_ir, clip_pushed_to_clips, clip_pushed_to_ir).
    pushed: Vec<(bool, bool, bool)>,
    /// The open nodes, a chain of ancestors; and the scrolled padding boxes of the open clips.
    stack: Vec<usize>,
    clips: Vec<Rect>,
    out: Rendered,
}

fn meet(a: Rect, b: Rect) -> Option<Rect> {
    let (x0, y0) = (a.x.max(b.x), a.y.max(b.y));
    let (x1, y1) = ((a.x + a.w).min(b.x + b.w), (a.y + a.h).min(b.y + b.h));
    (x1 >= x0 && y1 >= y0).then_some(Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
}

fn lower_stroke_cap(cap: thing_contract::StrokeCap) -> StrokeCap {
    match cap {
        thing_contract::StrokeCap::Butt => StrokeCap::Butt,
        thing_contract::StrokeCap::Square => StrokeCap::Square,
        thing_contract::StrokeCap::Round => StrokeCap::Round,
    }
}

fn lower_stroke_join(join: thing_contract::StrokeJoin) -> StrokeJoin {
    match join {
        thing_contract::StrokeJoin::Miter => StrokeJoin::Miter,
        thing_contract::StrokeJoin::Round => StrokeJoin::Round,
        thing_contract::StrokeJoin::Bevel => StrokeJoin::Bevel,
    }
}

enum PreparedFill {
    Solid(Rgba),
    Gradient(GradientKind, Vec<GradientStop>),
}

/// A thumb along one axis: the track starts at `start` and is `track` long, the content reaches
/// `max` past it, and the view is `offset` in. Returns the thumb's start and length.
fn thumb_span(start: f32, track: f32, max: f32, offset: f32) -> (f32, f32) {
    let length = track * track / (track + max);
    (start + (track - length) * offset / max, length)
}

fn is_reactive_f64(v: &ValFiniteF64) -> bool {
    !matches!(v, ValFiniteF64::Const(_))
}

fn path_ops_has_reactive_val(ops: &[thing_contract::PathOp]) -> bool {
    ops.iter().any(|op| match op {
        thing_contract::PathOp::RoundedRect(rr) => {
            is_reactive_f64(&rr.radii.tl)
                || is_reactive_f64(&rr.radii.tr)
                || is_reactive_f64(&rr.radii.br)
                || is_reactive_f64(&rr.radii.bl)
        }
        thing_contract::PathOp::Arc(a) => {
            is_reactive_f64(&a.end_rad) || a.stroke_width.as_ref().is_some_and(is_reactive_f64)
        }
        _ => false,
    })
}

enum ValCheck {
    Ok(f32),
    Invalid,
    Missing,
}

impl<'a> Painter<'a> {
    fn logical(&self, rect: Rect, shift: (f32, f32)) -> Rect {
        let k = self.k;
        Rect { x: (rect.x + shift.0) / k, y: (rect.y + shift.1) / k, w: rect.w / k, h: rect.h / k }
    }

    pub(super) fn fault(&mut self, node: &str, token: &str) -> Rgba {
        self.out.diagnostics.push(Diagnostic {
            code: Code::ThemeTokenUnknown,
            surface: self.tree.resolved().document().record_key(),
            node: Some(node.to_string()),
            detail: token.to_string(),
        });
        fallback()
    }

    fn color(&mut self, node: &str, color: &ColorVal) -> Rgba {
        match self.tree.resolve_color(node, color) {
            Ok(Some(rgba)) => rgba,
            Ok(None) => fallback(),
            Err(token) => match self.input.theme.color(token) {
                Some(rgba) => rgba,
                None => self.fault(node, token),
            },
        }
    }

    pub(super) fn named(&mut self, node: &str, name: &str) -> Rgba {
        match self.input.theme.color(name) {
            Some(rgba) => rgba,
            None => self.fault(node, name),
        }
    }

    pub(super) fn style_invalid(&mut self, node: &str, detail: &str) {
        self.out.diagnostics.push(Diagnostic {
            code: Code::StyleValueInvalid,
            surface: self.tree.resolved().document().record_key(),
            node: Some(node.to_string()),
            detail: detail.to_string(),
        });
    }

    fn check_val_f64(&self, id: &str, val: &ValFiniteF64, negative: bool, positive_only: bool) -> ValCheck {
        match self.tree.resolve_f64(id, val) {
            ResolvedVal::Missing => ValCheck::Missing,
            ResolvedVal::Value(v) => {
                let f = v as f32;
                let ok_sign = if positive_only { f > 0.0 } else if negative { true } else { f >= 0.0 };
                if v.is_finite() && f.is_finite() && ok_sign {
                    ValCheck::Ok(if f == 0.0 { 0.0 } else { f })
                } else {
                    ValCheck::Invalid
                }
            }
        }
    }

    fn lower_radii(&mut self, id: &str, r: &thing_contract::CornerRadii) -> CornerRadii {
        let mut invalid = false;
        let mut corner = |v: &ValFiniteF64| -> f32 {
            match self.check_val_f64(id, v, false, false) {
                ValCheck::Ok(f) => f,
                ValCheck::Invalid => {
                    invalid = true;
                    0.0
                }
                ValCheck::Missing => 0.0,
            }
        };
        let out = CornerRadii {
            tl: corner(&r.tl),
            tr: corner(&r.tr),
            br: corner(&r.br),
            bl: corner(&r.bl),
        };
        if invalid {
            self.style_invalid(id, "radii");
        }
        out
    }

    fn prepare_fill(&mut self, id: &str, fill: &thing_contract::FillPaint) -> Option<PreparedFill> {
        match fill {
            thing_contract::FillPaint::Solid(s) => Some(PreparedFill::Solid(self.color(id, &s.color))),
            thing_contract::FillPaint::Gradient(g) => {
                let kind = match g.gradient_kind {
                    thing_contract::GradientKind::Linear(l) => {
                        let (dsx, dsy, dex, dey) = (l.start_x.get(), l.start_y.get(), l.end_x.get(), l.end_y.get());
                        let (sx, sy, ex, ey) = (dsx as f32, dsy as f32, dex as f32, dey as f32);
                        if !dsx.is_finite()
                            || !dsy.is_finite()
                            || !dex.is_finite()
                            || !dey.is_finite()
                            || !sx.is_finite()
                            || !sy.is_finite()
                            || !ex.is_finite()
                            || !ey.is_finite()
                        {
                            self.style_invalid(id, "gradient");
                            return None;
                        }
                        GradientKind::Linear { start: (sx, sy), end: (ex, ey) }
                    }
                    thing_contract::GradientKind::Radial(r) => {
                        let (dcx, dcy, drad) = (r.cx.get(), r.cy.get(), r.radius.get());
                        let (cx, cy, radius) = (dcx as f32, dcy as f32, drad as f32);
                        if !dcx.is_finite()
                            || !dcy.is_finite()
                            || !drad.is_finite()
                            || !cx.is_finite()
                            || !cy.is_finite()
                            || !radius.is_finite()
                            || radius <= 0.0
                        {
                            self.style_invalid(id, "gradient");
                            return None;
                        }
                        GradientKind::Radial { center: (cx, cy), radius }
                    }
                };
                if g.stops.is_empty() {
                    self.style_invalid(id, "gradient");
                    return None;
                }
                let mut offsets = Vec::with_capacity(g.stops.len());
                let mut prev: Option<f32> = None;
                for stop in &g.stops {
                    let doff = stop.offset.get();
                    let off = doff as f32;
                    if !doff.is_finite()
                        || !off.is_finite()
                        || !(0.0..=1.0).contains(&off)
                        || prev.is_some_and(|p| off < p)
                    {
                        self.style_invalid(id, "gradient");
                        return None;
                    }
                    prev = Some(off);
                    offsets.push(off);
                }
                let stops = g
                    .stops
                    .iter()
                    .zip(offsets)
                    .map(|(stop, offset)| GradientStop {
                        offset,
                        color: self.color(id, &stop.color),
                    })
                    .collect();
                Some(PreparedFill::Gradient(kind, stops))
            }
        }
    }

    fn commit_fill(&mut self, prepared: PreparedFill) -> FillPaint {
        match prepared {
            PreparedFill::Solid(c) => FillPaint::Solid(c),
            PreparedFill::Gradient(kind, stops) => {
                let stops_span = self.out.ir.push_stops(&stops);
                let grad_idx = self.out.ir.push_gradient(Gradient { kind, stops: stops_span });
                FillPaint::Gradient(grad_idx)
            }
        }
    }

    fn lower_fill(&mut self, id: &str, fill: &thing_contract::FillPaint) -> Option<FillPaint> {
        let prepared = self.prepare_fill(id, fill)?;
        Some(self.commit_fill(prepared))
    }

    fn lower_shadow(&mut self, id: &str, shadow: &thing_contract::DropShadow) -> Option<DropShadow> {
        let ox = match self.check_val_f64(id, &shadow.offset_x, true, false) {
            ValCheck::Ok(v) => v,
            ValCheck::Invalid => {
                self.style_invalid(id, "shadow");
                return None;
            }
            ValCheck::Missing => return None,
        };
        let oy = match self.check_val_f64(id, &shadow.offset_y, true, false) {
            ValCheck::Ok(v) => v,
            ValCheck::Invalid => {
                self.style_invalid(id, "shadow");
                return None;
            }
            ValCheck::Missing => return None,
        };
        let blur = match self.check_val_f64(id, &shadow.blur_px, false, false) {
            ValCheck::Ok(v) => v,
            ValCheck::Invalid => {
                self.style_invalid(id, "shadow");
                return None;
            }
            ValCheck::Missing => return None,
        };
        let color = self.color(id, &shadow.color);
        Some(DropShadow { offset: (ox, oy), blur_px: blur, color })
    }

    fn lower_path(&mut self, p: &thing_contract::PathNode, rect: Rect) {
        let id = &p.common.id;
        let origin = (rect.x, rect.y);
        if !origin.0.is_finite() || !origin.1.is_finite() {
            self.style_invalid(id, "path");
            return;
        }

        // Static-atlas poison guard: check reactive PathOp fields BEFORE resolving to f32.
        let cache_key = if p.cache_key.is_some() && path_ops_has_reactive_val(&p.ops) {
            self.style_invalid(id, "cache_key");
            None
        } else {
            p.cache_key.map(|k| k as u64)
        };

        let mut ops = Vec::with_capacity(p.ops.len());
        for op in &p.ops {
            let converted = match op {
                thing_contract::PathOp::MoveTo(m) => {
                    let (dx, dy) = (m.x.get(), m.y.get());
                    let (x, y) = (dx as f32, dy as f32);
                    if !dx.is_finite() || !dy.is_finite() || !x.is_finite() || !y.is_finite() {
                        self.style_invalid(id, "path");
                        return;
                    }
                    PathOp::MoveTo { x, y }
                }
                thing_contract::PathOp::LineTo(l) => {
                    let (dx, dy) = (l.x.get(), l.y.get());
                    let (x, y) = (dx as f32, dy as f32);
                    if !dx.is_finite() || !dy.is_finite() || !x.is_finite() || !y.is_finite() {
                        self.style_invalid(id, "path");
                        return;
                    }
                    PathOp::LineTo { x, y }
                }
                thing_contract::PathOp::QuadTo(q) => {
                    let (dcx, dcy, dx, dy) = (q.cx.get(), q.cy.get(), q.x.get(), q.y.get());
                    let (cx, cy, x, y) = (dcx as f32, dcy as f32, dx as f32, dy as f32);
                    if !dcx.is_finite()
                        || !dcy.is_finite()
                        || !dx.is_finite()
                        || !dy.is_finite()
                        || !cx.is_finite()
                        || !cy.is_finite()
                        || !x.is_finite()
                        || !y.is_finite()
                    {
                        self.style_invalid(id, "path");
                        return;
                    }
                    PathOp::QuadTo { cx, cy, x, y }
                }
                thing_contract::PathOp::CubicTo(c) => {
                    let (dc1x, dc1y, dc2x, dc2y, dx, dy) =
                        (c.c1x.get(), c.c1y.get(), c.c2x.get(), c.c2y.get(), c.x.get(), c.y.get());
                    let (c1x, c1y, c2x, c2y, x, y) =
                        (dc1x as f32, dc1y as f32, dc2x as f32, dc2y as f32, dx as f32, dy as f32);
                    if !dc1x.is_finite()
                        || !dc1y.is_finite()
                        || !dc2x.is_finite()
                        || !dc2y.is_finite()
                        || !dx.is_finite()
                        || !dy.is_finite()
                        || !c1x.is_finite()
                        || !c1y.is_finite()
                        || !c2x.is_finite()
                        || !c2y.is_finite()
                        || !x.is_finite()
                        || !y.is_finite()
                    {
                        self.style_invalid(id, "path");
                        return;
                    }
                    PathOp::CubicTo { c1x, c1y, c2x, c2y, x, y }
                }
                thing_contract::PathOp::Close => PathOp::Close,
                thing_contract::PathOp::Line(l) => {
                    let (dx0, dy0, dw0, dx1, dy1, dw1) =
                        (l.x0.get(), l.y0.get(), l.w0.get(), l.x1.get(), l.y1.get(), l.w1.get());
                    let (x0, y0, w0, x1, y1, w1) =
                        (dx0 as f32, dy0 as f32, dw0 as f32, dx1 as f32, dy1 as f32, dw1 as f32);
                    if !dx0.is_finite()
                        || !dy0.is_finite()
                        || !dw0.is_finite()
                        || !dx1.is_finite()
                        || !dy1.is_finite()
                        || !dw1.is_finite()
                        || !x0.is_finite()
                        || !y0.is_finite()
                        || !x1.is_finite()
                        || !y1.is_finite()
                        || !w0.is_finite()
                        || w0 < 0.0
                        || !w1.is_finite()
                        || w1 < 0.0
                        || l.cap == thing_contract::StrokeCap::Round
                    {
                        self.style_invalid(id, "path");
                        return;
                    }
                    PathOp::Line { x0, y0, w0, x1, y1, w1, cap: lower_stroke_cap(l.cap) }
                }
                thing_contract::PathOp::Rect(r) => {
                    let (dx, dy, dw, dh) = (r.x.get(), r.y.get(), r.w.get(), r.h.get());
                    let (x, y, w, h) = (dx as f32, dy as f32, dw as f32, dh as f32);
                    let sw = r.stroke_width.map(|v| (v.get(), v.get() as f32));
                    if !dx.is_finite()
                        || !dy.is_finite()
                        || !dw.is_finite()
                        || !dh.is_finite()
                        || !x.is_finite()
                        || !y.is_finite()
                        || !w.is_finite()
                        || w < 0.0
                        || !h.is_finite()
                        || h < 0.0
                        || sw.is_some_and(|(d, f)| !d.is_finite() || !f.is_finite() || f <= 0.0)
                    {
                        self.style_invalid(id, "path");
                        return;
                    }
                    PathOp::Rect { x, y, w, h, stroke_width: sw.map(|(_, f)| f) }
                }
                thing_contract::PathOp::Circle(c) => {
                    let (dcx, dcy, dr) = (c.cx.get(), c.cy.get(), c.r.get());
                    let (cx, cy, r) = (dcx as f32, dcy as f32, dr as f32);
                    let sw = c.stroke_width.map(|v| (v.get(), v.get() as f32));
                    if !dcx.is_finite()
                        || !dcy.is_finite()
                        || !dr.is_finite()
                        || !cx.is_finite()
                        || !cy.is_finite()
                        || !r.is_finite()
                        || r <= 0.0
                        || sw.is_some_and(|(d, f)| !d.is_finite() || !f.is_finite() || f <= 0.0)
                    {
                        self.style_invalid(id, "path");
                        return;
                    }
                    PathOp::Circle { cx, cy, r, stroke_width: sw.map(|(_, f)| f) }
                }
                thing_contract::PathOp::RoundedRect(rr) => {
                    let (dx, dy, dw, dh) = (rr.x.get(), rr.y.get(), rr.w.get(), rr.h.get());
                    let (x, y, w, h) = (dx as f32, dy as f32, dw as f32, dh as f32);
                    let sw = rr.stroke_width.map(|v| (v.get(), v.get() as f32));
                    if !dx.is_finite()
                        || !dy.is_finite()
                        || !dw.is_finite()
                        || !dh.is_finite()
                        || !x.is_finite()
                        || !y.is_finite()
                        || !w.is_finite()
                        || w < 0.0
                        || !h.is_finite()
                        || h < 0.0
                        || sw.is_some_and(|(d, f)| !d.is_finite() || !f.is_finite() || f <= 0.0)
                    {
                        self.style_invalid(id, "path");
                        return;
                    }
                    let mut corner = |v: &ValFiniteF64| -> Option<f32> {
                        match self.check_val_f64(id, v, false, false) {
                            ValCheck::Ok(f) => Some(f),
                            ValCheck::Invalid => {
                                self.style_invalid(id, "path");
                                None
                            }
                            ValCheck::Missing => None,
                        }
                    };
                    let (Some(tl), Some(tr), Some(br), Some(bl)) = (
                        corner(&rr.radii.tl),
                        corner(&rr.radii.tr),
                        corner(&rr.radii.br),
                        corner(&rr.radii.bl),
                    ) else {
                        return;
                    };
                    PathOp::RoundedRect {
                        x,
                        y,
                        w,
                        h,
                        radii: CornerRadii { tl, tr, br, bl },
                        stroke_width: sw.map(|(_, f)| f),
                    }
                }
                thing_contract::PathOp::Arc(a) => {
                    let (dcx, dcy, dradius, dstart) =
                        (a.cx.get(), a.cy.get(), a.radius.get(), a.start_rad.get());
                    let (cx, cy, radius, start_rad) =
                        (dcx as f32, dcy as f32, dradius as f32, dstart as f32);
                    if !dcx.is_finite()
                        || !dcy.is_finite()
                        || !dradius.is_finite()
                        || !dstart.is_finite()
                        || !cx.is_finite()
                        || !cy.is_finite()
                        || !start_rad.is_finite()
                        || !radius.is_finite()
                        || radius <= 0.0
                    {
                        self.style_invalid(id, "path");
                        return;
                    }
                    let end_rad = match self.check_val_f64(id, &a.end_rad, true, false) {
                        ValCheck::Ok(v) => v,
                        ValCheck::Invalid => {
                            self.style_invalid(id, "path");
                            return;
                        }
                        ValCheck::Missing => return,
                    };
                    let stroke_width = match &a.stroke_width {
                        None => {
                            self.style_invalid(id, "path");
                            return;
                        }
                        Some(sw_val) => match self.check_val_f64(id, sw_val, false, true) {
                            ValCheck::Ok(v) => v,
                            ValCheck::Invalid => {
                                self.style_invalid(id, "path");
                                return;
                            }
                            ValCheck::Missing => return,
                        },
                    };
                    PathOp::Arc { cx, cy, radius, start_rad, end_rad, stroke_width }
                }
            };
            ops.push(converted);
        }

        let mut stroke = match p.stroke {
            None => None,
            Some(s) => {
                let (dw, dm) = (s.width.get(), s.miter_limit.get());
                let width = dw as f32;
                let miter_limit = dm as f32;
                if !dw.is_finite()
                    || !dm.is_finite()
                    || !width.is_finite()
                    || width <= 0.0
                    || !miter_limit.is_finite()
                    || miter_limit < 1.0
                    || ops.iter().any(PathOp::is_pre_expanded)
                {
                    self.style_invalid(id, "path");
                    return;
                }
                Some(StrokeStyle {
                    width,
                    cap: lower_stroke_cap(s.cap),
                    join: lower_stroke_join(s.join),
                    miter_limit,
                })
            }
        };

        let prepared_stroke_paint = if stroke.is_some() {
            match &p.stroke_paint {
                None => {
                    self.style_invalid(id, "stroke_paint");
                    stroke = None;
                    None
                }
                Some(sp) => match self.prepare_fill(id, sp) {
                    Some(pf) => Some(pf),
                    None => return,
                },
            }
        } else {
            None
        };

        let prepared_fill = match &p.fill {
            None => None,
            Some(f) => match self.prepare_fill(id, f) {
                Some(pf) => Some(pf),
                None => return,
            },
        };

        let shadow = p
            .shadow
            .as_ref()
            .and_then(|s| self.lower_shadow(id, s))
            .map(|s| self.out.ir.push_shadow(s));
        let fill = prepared_fill.map(|pf| self.commit_fill(pf));
        let stroke_paint = prepared_stroke_paint.map(|pf| self.commit_fill(pf));
        let ops_span = self.out.ir.push_path_ops(&ops);
        self.out.ir.push_op(RenderOp::Path {
            origin,
            ops: ops_span,
            cache_key,
            fill,
            stroke,
            stroke_paint,
            shadow,
        });
    }

    /// The border a Box draws: its fill and width, when it has a legal width.
    fn border(&self, b: &'a BoxNode) -> Option<(&'a thing_contract::FillPaint, f32)> {
        border_stroke(self.tree, &b.common.id, b.paint.border.as_ref()?, self.k)
    }

    fn resolve_own_opacity(&mut self, id: &str, op: &ValOpacity) -> f32 {
        match self.tree.resolve_opacity(id, op) {
            ResolvedVal::Missing => 1.0,
            ResolvedVal::Value(v) => {
                let f = v as f32;
                if v.is_finite() && f.is_finite() && (0.0..=1.0).contains(&v) {
                    if f == 0.0 { 0.0 } else { f }
                } else {
                    self.style_invalid(id, "opacity");
                    1.0
                }
            }
        }
    }

    fn enter(&mut self, i: usize, text: &mut dyn Measure) {
        let tree = self.laid;
        let laid = &tree.nodes[i];
        let parent = laid.parent.map(|p| p as usize);
        while let Some(&top) = self.stack.last() {
            if Some(top) == parent {
                break;
            }
            self.stack.pop();
            self.close(top);
        }
        let node = self.nodes.get(&laid.id).copied();
        let shift = match (parent, node) {
            (Some(p), _) => self.inner[p],
            // An overlay root is carried by what its anchor is carried by, never by the anchor's own scroll.
            (None, Some(Node::Overlay(o))) => match &o.anchor {
                Anchor::Node(anchor) => match self.ids.get(&anchor.node) {
                    Some(&a) if a < i => self.shift[a],
                    _ => (0.0, 0.0),
                },
                Anchor::Viewport => (0.0, 0.0),
            },
            (None, _) => (0.0, 0.0),
        };
        let own = self.input.scroll.of(laid);
        self.shift.push(shift);
        self.inner.push((shift.0 - own.0, shift.1 - own.1));

        let parent_opacity = parent.map_or(1.0, |p| self.effective_opacity[p]);
        let own_opacity = node
            .and_then(common)
            .map_or(1.0, |c| self.resolve_own_opacity(&laid.id, &c.opacity));
        let effective = (parent_opacity * own_opacity).clamp(0.0, 1.0);
        self.effective_opacity.push(effective);

        let rect = self.logical(laid.rect, shift);
        let visible = self.clips.iter().try_fold(rect, |seen, clip| meet(seen, *clip));
        let control = laid.control.map(|c| LaidControl { content: self.logical(c.content, shift) });
        self.out.placed.push(Placed { id: laid.id.clone(), rect, visible, content: control.map(|c| c.content) });
        self.stack.push(i);
        let Some(node) = node else { return };

        if effective == 0.0 {
            // Effective opacity 0.0 skips drawing the node and its descendants, while still
            // tracking clip boxes on `self.clips` so `Placed::visible` stays accurate for hit.rs.
            if let (Some(padding), Node::Box(_)) = (laid.clip, node) {
                let clip = self.logical(padding, shift);
                self.clips.push(clip);
                self.pushed[i] = (false, true, false);
            }
            return;
        }

        let op_pushed = if own_opacity < 1.0 {
            self.out.ir.push_op(RenderOp::OpacityPush { alpha: own_opacity });
            true
        } else {
            false
        };

        let box_radii = self.paint(node, rect, control, text);
        // A fault commands left on the node shows over its own paint, under what is inside it.
        if self.input.session.states.is_some_and(|states| states.get(&laid.id).mark.is_some()) {
            let color = self.named(&laid.id, "thing.error");
            let radii = control_ring_radius(node);
            self.out.ir.push_op(RenderOp::StrokeRect {
                rect,
                radii,
                width: 1.0,
                fill: FillPaint::Solid(color),
                shadow: None,
            });
        }
        // Focus ring: after its own paint (and mark ring), before its children and own clip.
        if self.input.session.focus.is_some_and(|focus| focus.visible && focus.window && &focus.node == &&laid.id) {
            let ring = match (laid.max_scroll, laid.clip) {
                (Some(_), Some(padding)) => self.logical(padding, shift),
                _ => rect,
            };
            let color = self.named(&laid.id, "thing.focus");
            let radii = control_ring_radius(node);
            self.out.ir.push_op(RenderOp::StrokeRect {
                rect: ring,
                radii,
                width: 1.0,
                fill: FillPaint::Solid(color),
                shadow: None,
            });
        }
        let (clip_pushed, ir_clip_pushed) = if let (Some(padding), Node::Box(b)) = (laid.clip, node) {
            let clip = self.logical(padding, shift);
            let border = self.border(b).map_or(0.0, |(_, width)| width);
            let radii = box_radii.unwrap_or(CornerRadii::ZERO).inset(border);
            self.out.ir.push_op(RenderOp::ClipPush { rect: clip, radii });
            self.clips.push(clip);
            (true, true)
        } else {
            (false, false)
        };
        self.pushed[i] = (op_pushed, clip_pushed, ir_clip_pushed);
    }

    fn paint(&mut self, node: &'a Node, rect: Rect, control: Option<LaidControl>, text: &mut dyn Measure) -> Option<CornerRadii> {
        match node {
            Node::Box(b) => {
                let id = &b.common.id;
                let radii = self.lower_radii(id, &b.paint.radii);
                let bg = b.paint.background.as_ref().and_then(|f| self.lower_fill(id, f));
                let border = self.border(b).and_then(|(f, w)| self.lower_fill(id, f).map(|lf| (lf, w)));
                let shadow = b.paint.shadow.as_ref().and_then(|s| self.lower_shadow(id, s));
                let shadow_idx = if bg.is_some() || border.is_some() {
                    shadow.map(|s| self.out.ir.push_shadow(s))
                } else {
                    None
                };
                if let Some(fill) = bg {
                    self.out.ir.push_op(RenderOp::FillRect {
                        rect,
                        radii,
                        fill,
                        shadow: shadow_idx,
                    });
                }
                if let Some((fill, width)) = border {
                    self.out.ir.push_op(RenderOp::StrokeRect {
                        rect,
                        radii,
                        width,
                        fill,
                        shadow: if bg.is_none() { shadow_idx } else { None },
                    });
                }
                return Some(radii);
            }
            Node::Path(p) => self.lower_path(p, rect),
            Node::Overlay(o) if o.modal => {
                let color = self.named(&o.common.id, "thing.scrim");
                let (w, h) = self.input.viewport;
                self.out.ir.push_op(RenderOp::FillRect {
                    rect: Rect { x: 0.0, y: 0.0, w, h },
                    radii: CornerRadii::ZERO,
                    fill: FillPaint::Solid(color),
                    shadow: None,
                });
            }
            Node::Embed(e) => {
                let slot_kind = self.out.ir.push_str(&e.slot_kind);
                let slot_id = self.out.ir.push_str(&e.slot_id);
                self.out.ir.push_op(RenderOp::Embed { rect, slot_kind, slot_id });
            }
            Node::Use(u) => self.placeholder(&u.common.id, rect),
            Node::Text(n) => {
                let tree = self.tree;
                match tree.value(&n.common.id, Field::Content) {
                    Some(Bound::Text(content)) => {
                        let max_lines = n.max_lines.map(|lines| lines.get().max(0) as u32);
                        let overrides = tree.text_overrides(&n.common.id);
                        self.draw_text(
                            &n.common.id,
                            content,
                            &n.style_token,
                            n.wrap,
                            max_lines,
                            rect,
                            f32::INFINITY,
                            text,
                            overrides.map_or(&[], |o| o.axes.as_slice()),
                            overrides.map_or(&[], |o| o.features.as_slice()),
                            overrides.and_then(|o| o.palette),
                            overrides.is_some_and(|o| o.had_invalid),
                        );
                    }
                    Some(Bound::Error(_)) => {
                        let color = self.named(&n.common.id, "thing.error");
                        self.out.ir.push_op(RenderOp::StrokeRect {
                            rect,
                            radii: CornerRadii::ZERO,
                            width: 1.0,
                            fill: FillPaint::Solid(color),
                            shadow: None,
                        });
                    }
                    _ => {}
                }
            }
            // A control layout states no box for has nothing to draw as.
            Node::Button(n) => match control {
                Some(_) => self.button(n, rect),
                None => self.placeholder(&n.common.id, rect),
            },
            Node::Toggle(n) => match control {
                Some(c) => self.toggle(n, rect, c),
                None => self.placeholder(&n.common.id, rect),
            },
            Node::Slider(n) => self.slider(n, rect),
            Node::Select(n) => match control {
                Some(c) => self.select(n, rect, c, text),
                None => self.placeholder(&n.common.id, rect),
            },
            Node::TextInput(n) => match control {
                Some(c) => self.text_input(n, rect, c, text),
                None => self.placeholder(&n.common.id, rect),
            },
            Node::Image(n) => self.image(n, rect, text),
            Node::Plot(n) => self.plot(n, rect),
            Node::Overlay(_) | Node::Repeat(_) | Node::Slot(_) => {}
        }
        None
    }

    /// Close an open node: its clip, its scrollbars (which the clip does not cut), then its opacity push.
    fn close(&mut self, i: usize) {
        let (op_pushed, clip_pushed, ir_clip_pushed) = self.pushed[i];
        if clip_pushed {
            self.clips.pop();
        }
        if ir_clip_pushed {
            self.out.ir.push_op(RenderOp::ClipPop);
            let laid = self.laid;
            let node = &laid.nodes[i];
            if let (Some(padding), Some(max)) = (node.clip, node.max_scroll) {
                let offset = self.input.scroll.of(node);
                let thickness = self.input.theme.scrollbar.max(0.0) * self.k;
                let shift = self.shift[i];
                let thumb = self.named(&node.id, "thing.scrollbar.thumb");
                if max.1 > 0.0 && padding.w > 0.0 && padding.h > 0.0 {
                    let (y, h) = thumb_span(padding.y, padding.h, max.1, offset.1);
                    let rect = self.logical(Rect { x: padding.x + padding.w - thickness, y, w: thickness, h }, shift);
                    if rect.w > 0.0 && rect.h > 0.0 {
                        self.out.ir.push_op(RenderOp::FillRect {
                            rect,
                            radii: CornerRadii::ZERO,
                            fill: FillPaint::Solid(thumb),
                            shadow: None,
                        });
                    }
                }
                if max.0 > 0.0 && padding.w > 0.0 && padding.h > 0.0 {
                    let (x, w) = thumb_span(padding.x, padding.w, max.0, offset.0);
                    let rect = self.logical(Rect { x, y: padding.y + padding.h - thickness, w, h: thickness }, shift);
                    if rect.w > 0.0 && rect.h > 0.0 {
                        self.out.ir.push_op(RenderOp::FillRect {
                            rect,
                            radii: CornerRadii::ZERO,
                            fill: FillPaint::Solid(thumb),
                            shadow: None,
                        });
                    }
                }
            }
        }
        if op_pushed {
            self.out.ir.push_op(RenderOp::OpacityPop);
        }
    }
}

fn control_ring_radius(node: &Node) -> CornerRadii {
    if matches!(node, Node::Button(_)) {
        CornerRadii::uniform(4.0)
    } else {
        CornerRadii::ZERO
    }
}

/// The border a Box draws: its fill and width, when it has a legal width.
pub(crate) fn border_stroke<'a>(
    tree: &BoundTree,
    id: &str,
    border: &'a thing_contract::Border,
    k: f32,
) -> Option<(&'a thing_contract::FillPaint, f32)> {
    let ResolvedVal::Value(w) = tree.resolve_f64(id, &border.width) else {
        return None;
    };
    let width = w as f32;
    (w.is_finite() && width.is_finite() && width > 0.0 && width * k <= MAX_DEVICE).then_some((&border.fill, width))
}

#[cfg(test)]
mod tests {
    use thing_contract::{
        Border, Channel, ColorVal, FillPaint, FiniteF64, Node, NodeCommon, Opacity, Rgba, SolidFill,
        SurfaceDocument, ValBool, ValBoolConst, ValFiniteF64, ValFiniteF64Const, ValOpacity, ValOpacityConst,
        Version, Segment, CursorIcon, HitMode,
    };

    use super::*;
    use crate::port::{Address, Interest, Lookup, StatePort, SubscriptionId};
    use crate::resolve::{Limits, resolve};

    struct EmptyPort;
    impl StatePort for EmptyPort {
        fn read(&self, _: &Address) -> Lookup { Lookup::Absent }
        fn list(&self, _: &crate::port::Prefix) -> Vec<Lookup> { vec![] }
        fn subscribe(&mut self, _: Interest) -> SubscriptionId { SubscriptionId(0) }
        fn unsubscribe(&mut self, _: SubscriptionId) {}
        fn drain(&mut self) -> Vec<crate::port::Change> { vec![] }
    }

    fn border(width: f64) -> Border {
        Border {
            fill: FillPaint::Solid(SolidFill {
                color: ColorVal::Rgba(Rgba {
                    r: Channel::try_new(1).unwrap(),
                    g: Channel::try_new(2).unwrap(),
                    b: Channel::try_new(3).unwrap(),
                    a: Channel::try_new(255).unwrap(),
                }),
            }),
            width: ValFiniteF64::Const(ValFiniteF64Const { value: FiniteF64::try_new(width).unwrap() }),
        }
    }

    #[test]
    fn border_stroke_checks_finite_positive_and_max_device() {
        let doc = SurfaceDocument {
            provider_id: "p".into(),
            label: Segment::try_new("s").unwrap(),
            version: Version::try_new(1).unwrap(),
            title: "t".into(),
            root: Node::Text(thing_contract::TextNode {
                common: NodeCommon {
                    id: "root".into(),
                    visible: ValBool::Const(ValBoolConst { value: true }),
                    opacity: ValOpacity::Const(ValOpacityConst { value: Opacity::try_new(1.0).unwrap() }),
                    a11y_label: None,
                    tooltip: None,
                    hit_mode: HitMode::Auto,
                    cursor: CursorIcon::Default,
                    states: None,
                },
                content: thing_contract::ValString::Const(thing_contract::ValStringConst { value: "x".into() }),
                style_token: "body".into(),
                wrap: false,
                max_lines: None,
                selectable: false,
                axes: vec![],
                features: vec![],
                palette: None,
            }),
            commands: vec![],
            shortcuts: vec![],
        };
        let port = EmptyPort;
        let res = resolve(&doc, &port, &Limits::default());
        let mut binder = crate::bind::Binder::new(Limits::default());
        let mut port = EmptyPort;
        let mut ledger = crate::port::Ledger::new();
        binder.bind(res.tree.unwrap(), &mut port, &mut ledger);
        let tree = binder.tree(&doc.record_key()).unwrap();

        assert!(border_stroke(tree, "root", &border(0.0), 1.0).is_none());
        assert!(border_stroke(tree, "root", &border(-1.0), 1.0).is_none());
        assert!(border_stroke(tree, "root", &border(MAX_DEVICE as f64), 1.0).is_some());
        assert!(border_stroke(tree, "root", &border(MAX_DEVICE as f64 + 1.0), 1.0).is_none());
        assert!(border_stroke(tree, "root", &border(MAX_DEVICE as f64 * 0.6), 2.0).is_none());
        assert!(border_stroke(tree, "root", &border(1.0), 2.0).is_some());
    }
}
