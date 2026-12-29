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

use std::collections::HashMap;

use thing_contract::{Anchor, BoxNode, ColorRef, Node, NodeId, Rgba};

pub use ir::{
    Affine2D, CornerRadii, DropShadow, FillPaint, Gradient, GradientKind, GradientStop, IrIndex,
    IrSpan, PathOp, RenderIr, RenderIrError, RenderOp, StrokeCap, StrokeJoin, StrokeStyle,
    TextRunRef, balanced, validate,
};
pub use scroll::{ScrollOffsets, clamp};

use crate::bind::{Bound, BoundTree, Field};
use crate::command::NodeStates;
use crate::diagnostic::{Code, Diagnostic};
use crate::input::Drafts;
use crate::layout::{ControlForm, LaidControl, LaidNode, LaidTree, MAX_DEVICE, Measure, Metrics, Rect};
use crate::theme::{Theme, fallback};

/// What a frame is drawn with. `viewport` is what layout was given (logical px or cells).
#[derive(Clone, Copy, Debug)]
pub struct RenderInput<'a> {
    pub scale: f32,
    pub metrics: Metrics,
    pub viewport: (f32, f32),
    pub scroll: &'a ScrollOffsets,
    pub theme: &'a Theme,
    pub session: Session<'a>,
}

/// What render draws of keyboard focus: the focused laid node, whether its ring shows, and
/// whether the host window has focus (so pointer-focused inputs draw a caret without a focus ring).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusView<'a> {
    pub node: &'a NodeId,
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
    pub id: NodeId,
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

/// Device px per logical px: the scale in Pixels when it is finite and positive, else 1; always 1 in
/// Cells. The one owner of the rule: render divides by it, and input multiplies by it.
pub(crate) fn device_scale(metrics: Metrics, scale: f32) -> f32 {
    match metrics {
        Metrics::Pixels if scale.is_finite() && scale > 0.0 => scale,
        _ => 1.0,
    }
}

pub fn render(tree: &BoundTree, laid: &LaidTree, input: &RenderInput, text: &mut dyn Measure) -> Rendered {
    let nodes = tree.index();
    let k = device_scale(input.metrics, input.scale);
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
    nodes: HashMap<&'a NodeId, &'a Node>,
    ids: HashMap<&'a NodeId, usize>,
    k: f32,
    /// Per laid node so far: the device translation it is drawn under, and the one its children
    /// are drawn under (that minus its own clamped offset).
    shift: Vec<(f32, f32)>,
    inner: Vec<(f32, f32)>,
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

/// Whether layout states the node a `Compact` control, whose content is clipped to its rect.
fn is_compact(node: &LaidNode) -> bool {
    node.control.is_some_and(|c| c.form == ControlForm::Compact)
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

impl<'a> Painter<'a> {
    fn logical(&self, rect: Rect, shift: (f32, f32)) -> Rect {
        let k = self.k;
        Rect { x: (rect.x + shift.0) / k, y: (rect.y + shift.1) / k, w: rect.w / k, h: rect.h / k }
    }

    pub(super) fn fault(&mut self, node: &NodeId, token: &str) -> Rgba {
        self.out.diagnostics.push(Diagnostic {
            code: Code::ThemeTokenUnknown,
            surface: self.tree.resolved().document().record_key(),
            node: Some(node.clone()),
            detail: token.to_string(),
        });
        fallback()
    }

    fn color(&mut self, node: &NodeId, color: &ColorRef) -> Rgba {
        match (self.input.theme.resolve(color), color) {
            (Some(rgba), _) => rgba,
            (None, ColorRef::Token(token)) => self.fault(node, &token.name),
            (None, ColorRef::Rgba(literal)) => literal.clone(),
        }
    }

    pub(super) fn named(&mut self, node: &NodeId, name: &str) -> Rgba {
        match self.input.theme.color(name) {
            Some(rgba) => rgba,
            None => self.fault(node, name),
        }
    }

    pub(super) fn style_invalid(&mut self, node: &NodeId, detail: &str) {
        self.out.diagnostics.push(Diagnostic {
            code: Code::StyleValueInvalid,
            surface: self.tree.resolved().document().record_key(),
            node: Some(node.clone()),
            detail: detail.to_string(),
        });
    }

    fn lower_radii(&mut self, id: &NodeId, r: &thing_contract::CornerRadii) -> CornerRadii {
        let mut invalid = false;
        let mut corner = |v: f64| -> f32 {
            let f = v as f32;
            if v.is_finite() && f.is_finite() && f >= 0.0 {
                if f == 0.0 { 0.0 } else { f }
            } else {
                invalid = true;
                0.0
            }
        };
        let out = CornerRadii {
            tl: corner(r.tl),
            tr: corner(r.tr),
            br: corner(r.br),
            bl: corner(r.bl),
        };
        if invalid {
            self.style_invalid(id, "radii");
        }
        out
    }

    fn prepare_fill(&mut self, id: &NodeId, fill: &thing_contract::FillPaint) -> Option<PreparedFill> {
        match fill {
            thing_contract::FillPaint::Solid(s) => Some(PreparedFill::Solid(self.color(id, &s.color))),
            thing_contract::FillPaint::Gradient(g) => {
                let kind = match g.gradient_kind {
                    thing_contract::GradientKind::Linear(l) => {
                        let sx = l.start_x as f32;
                        let sy = l.start_y as f32;
                        let ex = l.end_x as f32;
                        let ey = l.end_y as f32;
                        if !l.start_x.is_finite()
                            || !l.start_y.is_finite()
                            || !l.end_x.is_finite()
                            || !l.end_y.is_finite()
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
                        let cx = r.cx as f32;
                        let cy = r.cy as f32;
                        let radius = r.radius as f32;
                        if !r.cx.is_finite()
                            || !r.cy.is_finite()
                            || !r.radius.is_finite()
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
                    let off = stop.offset as f32;
                    if !stop.offset.is_finite()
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

    fn lower_fill(&mut self, id: &NodeId, fill: &thing_contract::FillPaint) -> Option<FillPaint> {
        let prepared = self.prepare_fill(id, fill)?;
        Some(self.commit_fill(prepared))
    }

    fn lower_shadow(&mut self, id: &NodeId, shadow: &thing_contract::DropShadow) -> Option<DropShadow> {
        let ox = shadow.offset_x as f32;
        let oy = shadow.offset_y as f32;
        let blur = shadow.blur_px as f32;
        if !shadow.offset_x.is_finite()
            || !shadow.offset_y.is_finite()
            || !shadow.blur_px.is_finite()
            || !ox.is_finite()
            || !oy.is_finite()
            || !blur.is_finite()
            || blur < 0.0
        {
            self.style_invalid(id, "shadow");
            return None;
        }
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

        let mut ops = Vec::with_capacity(p.ops.len());
        for op in &p.ops {
            let converted = match *op {
                thing_contract::PathOp::MoveTo(m) => {
                    let (x, y) = (m.x as f32, m.y as f32);
                    if !m.x.is_finite() || !m.y.is_finite() || !x.is_finite() || !y.is_finite() {
                        self.style_invalid(id, "path");
                        return;
                    }
                    PathOp::MoveTo { x, y }
                }
                thing_contract::PathOp::LineTo(l) => {
                    let (x, y) = (l.x as f32, l.y as f32);
                    if !l.x.is_finite() || !l.y.is_finite() || !x.is_finite() || !y.is_finite() {
                        self.style_invalid(id, "path");
                        return;
                    }
                    PathOp::LineTo { x, y }
                }
                thing_contract::PathOp::QuadTo(q) => {
                    let (cx, cy, x, y) = (q.cx as f32, q.cy as f32, q.x as f32, q.y as f32);
                    if !q.cx.is_finite()
                        || !q.cy.is_finite()
                        || !q.x.is_finite()
                        || !q.y.is_finite()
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
                    let (c1x, c1y, c2x, c2y, x, y) =
                        (c.c1x as f32, c.c1y as f32, c.c2x as f32, c.c2y as f32, c.x as f32, c.y as f32);
                    if !c.c1x.is_finite()
                        || !c.c1y.is_finite()
                        || !c.c2x.is_finite()
                        || !c.c2y.is_finite()
                        || !c.x.is_finite()
                        || !c.y.is_finite()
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
                    let (x0, y0, w0, x1, y1, w1) =
                        (l.x0 as f32, l.y0 as f32, l.w0 as f32, l.x1 as f32, l.y1 as f32, l.w1 as f32);
                    if !l.x0.is_finite()
                        || !l.y0.is_finite()
                        || !l.w0.is_finite()
                        || !l.x1.is_finite()
                        || !l.y1.is_finite()
                        || !l.w1.is_finite()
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
                    let (x, y, w, h) = (r.x as f32, r.y as f32, r.w as f32, r.h as f32);
                    let sw = r.stroke_width.map(|v| (v, v as f32));
                    if !r.x.is_finite()
                        || !r.y.is_finite()
                        || !r.w.is_finite()
                        || !r.h.is_finite()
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
                    let (cx, cy, r) = (c.cx as f32, c.cy as f32, c.r as f32);
                    let sw = c.stroke_width.map(|v| (v, v as f32));
                    if !c.cx.is_finite()
                        || !c.cy.is_finite()
                        || !c.r.is_finite()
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
                    let (x, y, w, h) = (rr.x as f32, rr.y as f32, rr.w as f32, rr.h as f32);
                    let (tl, tr, br, bl) =
                        (rr.radii.tl as f32, rr.radii.tr as f32, rr.radii.br as f32, rr.radii.bl as f32);
                    let sw = rr.stroke_width.map(|v| (v, v as f32));
                    if !rr.x.is_finite()
                        || !rr.y.is_finite()
                        || !rr.w.is_finite()
                        || !rr.h.is_finite()
                        || !rr.radii.tl.is_finite()
                        || !rr.radii.tr.is_finite()
                        || !rr.radii.br.is_finite()
                        || !rr.radii.bl.is_finite()
                        || !x.is_finite()
                        || !y.is_finite()
                        || !w.is_finite()
                        || w < 0.0
                        || !h.is_finite()
                        || h < 0.0
                        || !tl.is_finite()
                        || tl < 0.0
                        || !tr.is_finite()
                        || tr < 0.0
                        || !br.is_finite()
                        || br < 0.0
                        || !bl.is_finite()
                        || bl < 0.0
                        || sw.is_some_and(|(d, f)| !d.is_finite() || !f.is_finite() || f <= 0.0)
                    {
                        self.style_invalid(id, "path");
                        return;
                    }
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
                    let (cx, cy, radius, start_rad, end_rad, stroke_width) = (
                        a.cx as f32,
                        a.cy as f32,
                        a.radius as f32,
                        a.start_rad as f32,
                        a.end_rad as f32,
                        a.stroke_width as f32,
                    );
                    if !a.cx.is_finite()
                        || !a.cy.is_finite()
                        || !a.radius.is_finite()
                        || !a.start_rad.is_finite()
                        || !a.end_rad.is_finite()
                        || !a.stroke_width.is_finite()
                        || !cx.is_finite()
                        || !cy.is_finite()
                        || !start_rad.is_finite()
                        || !end_rad.is_finite()
                        || !radius.is_finite()
                        || radius <= 0.0
                        || !stroke_width.is_finite()
                        || stroke_width <= 0.0
                    {
                        self.style_invalid(id, "path");
                        return;
                    }
                    PathOp::Arc { cx, cy, radius, start_rad, end_rad, stroke_width }
                }
            };
            ops.push(converted);
        }

        let stroke = match p.stroke {
            None => None,
            Some(s) => {
                let width = s.width as f32;
                let miter_limit = s.miter_limit as f32;
                if !s.width.is_finite()
                    || !s.miter_limit.is_finite()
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
        let ops_span = self.out.ir.push_path_ops(&ops);
        self.out.ir.push_op(RenderOp::Path {
            origin,
            ops: ops_span,
            cache_key: p.cache_key.map(|k| k as u64),
            fill,
            stroke,
            shadow,
        });
    }

    /// The border a Box draws: its fill and width, when it has a legal width.
    fn border(&self, b: &'a BoxNode) -> Option<(&'a thing_contract::FillPaint, f32)> {
        border_stroke(b.paint.border.as_ref()?, self.k)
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

        let rect = self.logical(laid.rect, shift);
        let visible = self.clips.iter().try_fold(rect, |seen, clip| meet(seen, *clip));
        let control = laid.control.map(|c| LaidControl { content: self.logical(c.content, shift), ..c });
        self.out.placed.push(Placed { id: laid.id.clone(), rect, visible, content: control.map(|c| c.content) });
        self.stack.push(i);
        let Some(node) = node else { return };
        let box_radii = self.paint(node, rect, control, text);
        // A fault commands left on the node shows over its own paint, under what is inside it.
        if self.input.session.states.is_some_and(|states| states.get(&laid.id).mark.is_some()) {
            let color = self.named(&laid.id, "thing.error");
            let radii = control_ring_radius(node, self.input.metrics);
            self.out.ir.push_op(RenderOp::StrokeRect {
                rect,
                radii,
                width: 1.0,
                fill: FillPaint::Solid(color),
                shadow: None,
            });
        }
        // Focus ring: after its own paint (and mark ring), before its children and own clip.
        if self.input.session.focus.is_some_and(|focus| focus.visible && focus.window && focus.node == &laid.id) {
            let ring = match (laid.max_scroll, laid.clip) {
                (Some(_), Some(padding)) => self.logical(padding, shift),
                _ => rect,
            };
            let color = self.named(&laid.id, "thing.focus");
            let radii = control_ring_radius(node, self.input.metrics);
            self.out.ir.push_op(RenderOp::StrokeRect {
                rect: ring,
                radii,
                width: 1.0,
                fill: FillPaint::Solid(color),
                shadow: None,
            });
        }
        if let (Some(padding), Node::Box(b)) = (laid.clip, node) {
            let clip = self.logical(padding, shift);
            let border = self.border(b).map_or(0.0, |(_, width)| width);
            let radii = box_radii.unwrap_or(CornerRadii::ZERO).inset(border);
            self.out.ir.push_op(RenderOp::ClipPush { rect: clip, radii });
            self.clips.push(clip);
        } else if is_compact(laid) {
            // A Compact control's content may run past its last row: cut it to the rect the form states.
            self.out.ir.push_op(RenderOp::ClipPush { rect, radii: CornerRadii::ZERO });
            self.clips.push(rect);
        }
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
            // A control layout states no form for has nothing to draw as.
            Node::Button(n) => match control {
                Some(c) => self.button(n, rect, c),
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

    /// Close an open node: its clip, then its scrollbars (which the clip does not cut).
    fn close(&mut self, i: usize) {
        let laid = self.laid;
        let node = &laid.nodes[i];
        let Some(padding) = node.clip else {
            if is_compact(node) {
                self.clips.pop();
                self.out.ir.push_op(RenderOp::ClipPop);
            }
            return;
        };
        self.clips.pop();
        self.out.ir.push_op(RenderOp::ClipPop);
        let Some(max) = node.max_scroll else { return };
        let offset = self.input.scroll.of(node);
        let thickness = match self.input.metrics {
            Metrics::Cells => 1.0,
            Metrics::Pixels => self.input.theme.scrollbar.max(0.0),
        } * self.k;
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

fn control_ring_radius(node: &Node, metrics: Metrics) -> CornerRadii {
    if metrics == Metrics::Pixels && matches!(node, Node::Button(_)) {
        CornerRadii::uniform(4.0)
    } else {
        CornerRadii::ZERO
    }
}

/// The border a Box draws: its fill and width, when it has a legal width.
pub(crate) fn border_stroke(border: &thing_contract::Border, k: f32) -> Option<(&thing_contract::FillPaint, f32)> {
    let width = border.width as f32;
    (width.is_finite() && width > 0.0 && width * k <= MAX_DEVICE).then_some((&border.fill, width))
}

#[cfg(test)]
mod tests {
    use thing_contract::{Border, ColorRef, FillPaint, Rgba, SolidFill};

    use super::*;

    fn border(width: f64) -> Border {
        Border {
            fill: FillPaint::Solid(SolidFill { color: ColorRef::Rgba(Rgba { r: 1, g: 2, b: 3, a: 255 }) }),
            width,
        }
    }

    #[test]
    fn border_stroke_checks_finite_positive_and_max_device() {
        assert!(border_stroke(&border(0.0), 1.0).is_none());
        assert!(border_stroke(&border(-1.0), 1.0).is_none());
        assert!(border_stroke(&border(f64::NAN), 1.0).is_none());
        assert!(border_stroke(&border(MAX_DEVICE as f64), 1.0).is_some());
        assert!(border_stroke(&border(MAX_DEVICE as f64 + 1.0), 1.0).is_none());
        assert!(border_stroke(&border(MAX_DEVICE as f64 * 0.6), 2.0).is_none());
        assert!(border_stroke(&border(1.0), 2.0).is_some());
    }
}
