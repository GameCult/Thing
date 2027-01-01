//! Render: a `BoundTree`, its `LaidTree`, the scroll offsets and a theme become the closed command
//! list and the placed geometry hit-test, IME and accessibility read. A pure function: it reads
//! no port, no clock and no state, and equal inputs give an equal `Rendered`.
//!
//! This is the one place device px become logical px (divided by the scale) and scroll offsets
//! apply. Paint order is `LaidTree` order, which layout owns; render only looks nodes up.

mod ir;
mod leaf;
pub(crate) mod plot;
mod scroll;
mod stroke;

use std::collections::{HashMap, HashSet};

use thing_contract::{Anchor, BoxNode, Channel, ColorVal, Node, Rgba, ValFiniteF64, ValOpacity};

pub(crate) use leaf::build_text_request;
pub use ir::{
    Affine2D, CornerRadii, DropShadow, FillPaint, Gradient, GradientKind, GradientStop, IrIndex,
    IrSpan, PathOp, RenderIr, RenderIrError, RenderOp, StrokeCap, StrokeJoin, StrokeStyle,
    TextRunRef, balanced, validate,
};
pub use scroll::{ScrollbarBar, ScrollbarGeometry, ScrollOffsets, clamp, scrollbar_drag_offset, scrollbar_geometry};
pub use stroke::expand_stroke;

use crate::bind::{Bound, BoundTree, Field, ResolvedColor, ResolvedVal, common};
use crate::command::NodeStates;
use crate::diagnostic::{Code, Diagnostic};
use crate::frame::NodeTransformOverride;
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

/// Default opacity applied to the client-owned drag ghost when `DragConfig.ghost_opacity` is `None`.
pub(crate) const DEFAULT_GHOST_OPACITY: f32 = 0.85;

/// Snapshot of the active drag ghost passed into `render` for the dedicated post-overlay ghost pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragGhostView<'a> {
    pub source_node: &'a str,
    pub cursor_at: (f32, f32),
    pub grab_offset: (f32, f32),
    pub over_surface: bool,
    pub ghost_opacity: f32,
    pub hide_off_surface: bool,
}

/// Active tooltip payload passed into `render` for the post-overlay tooltip pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TooltipView<'a> {
    Text { anchor: &'a str, text: &'a str },
    Node { anchor: &'a str, node: &'a Node },
}

/// What the user has done that the documents and state do not say: the drafts that draw over bound
/// values, the node states (busy, marked) commands derived, and the keyboard focus ring.
/// `Session::EMPTY` is a surface nobody has touched; a frame drawn with it is the frame the bound tree alone gives.
#[derive(Clone, Copy, Debug)]
pub struct Session<'a> {
    pub drafts: Option<&'a Drafts>,
    pub states: Option<&'a NodeStates>,
    pub focus: Option<FocusView<'a>>,
    pub hovered: &'a [String],
    pub drag_over: &'a [String],
    pub dragging: Option<&'a str>,
    pub pressed: Option<&'a str>,
    pub tooltip: Option<TooltipView<'a>>,
    pub tooltip_laid: Option<&'a LaidTree>,
    pub tooltip_anchor_x: Option<f32>,
    pub drag_ghost: Option<DragGhostView<'a>>,
    pub host_transforms: Option<&'a HashMap<String, NodeTransformOverride>>,
    pub text_selection: Option<(&'a str, usize, usize)>,
}

impl Session<'static> {
    pub const EMPTY: Session<'static> = Session {
        drafts: None,
        states: None,
        focus: None,
        hovered: &[],
        drag_over: &[],
        dragging: None,
        pressed: None,
        tooltip: None,
        tooltip_laid: None,
        tooltip_anchor_x: None,
        drag_ghost: None,
        host_transforms: None,
        text_selection: None,
    };
}

impl<'a> Session<'a> {
    pub fn new(drafts: &'a Drafts, states: &'a NodeStates) -> Self {
        Self {
            drafts: Some(drafts),
            states: Some(states),
            focus: None,
            hovered: &[],
            drag_over: &[],
            dragging: None,
            pressed: None,
            tooltip: None,
            tooltip_laid: None,
            tooltip_anchor_x: None,
            drag_ghost: None,
            host_transforms: None,
            text_selection: None,
        }
    }

    pub fn with_focus(mut self, focus: Option<FocusView<'a>>) -> Self {
        self.focus = focus;
        self
    }

    pub fn with_hovered(mut self, hovered: &'a [String]) -> Self {
        self.hovered = hovered;
        self
    }

    pub fn with_drag_over(mut self, drag_over: &'a [String]) -> Self {
        self.drag_over = drag_over;
        self
    }

    pub fn with_dragging(mut self, dragging: Option<&'a str>) -> Self {
        self.dragging = dragging;
        self
    }

    pub fn with_pressed(mut self, pressed: Option<&'a str>) -> Self {
        self.pressed = pressed;
        self
    }

    pub fn with_tooltip(mut self, tooltip: Option<TooltipView<'a>>) -> Self {
        self.tooltip = tooltip;
        self
    }

    pub fn with_tooltip_laid(mut self, tooltip_laid: Option<&'a LaidTree>) -> Self {
        self.tooltip_laid = tooltip_laid;
        self
    }

    pub fn with_tooltip_anchor_x(mut self, tooltip_anchor_x: Option<f32>) -> Self {
        self.tooltip_anchor_x = tooltip_anchor_x;
        self
    }

    pub fn with_drag_ghost(mut self, drag_ghost: Option<DragGhostView<'a>>) -> Self {
        self.drag_ghost = drag_ghost;
        self
    }

    pub fn with_host_transforms(
        mut self,
        host_transforms: Option<&'a HashMap<String, NodeTransformOverride>>,
    ) -> Self {
        self.host_transforms = host_transforms;
        self
    }

    pub fn with_text_selection(
        mut self,
        text_selection: Option<(&'a str, usize, usize)>,
    ) -> Self {
        self.text_selection = text_selection;
        self
    }
}

/// A clip box pushed during rendering, paired with the inverse of the active world transform
/// so hit-testing can invert screen points into this clip's own coordinate space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedClip {
    pub rect: Rect,
    pub screen_to_clip: Option<Affine2D>,
    pub parent: Option<usize>,
}

/// A laid node as it is on screen. `rect` is the scrolled border box in node-local logical px;
/// `visible` is `rect` cut by the clips open around it (in node-local logical px), `None` when
/// nothing of it shows; `content` is a laid control's node-local logical content box (`None` for
/// non-controls and Slider); `laid_index` is this node's index in `LaidTree.nodes`.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub id: String,
    pub rect: Rect,
    pub visible: Option<Rect>,
    pub content: Option<Rect>,
    pub laid_index: usize,
    pub local_to_screen: Affine2D,
    pub screen_to_local: Option<Affine2D>,
    pub clip_id: Option<usize>,
}

/// The frame: IR in paint order, `placed` in the same order, the diagnostics of the
/// frame (layout's, then render's), the set of node ids hidden by host transforms, and
/// the clip table referenced by `Placed::clip_id`.
#[derive(Clone, Debug, PartialEq)]
pub struct Rendered {
    pub ir: RenderIr,
    pub placed: Vec<Placed>,
    pub diagnostics: Vec<Diagnostic>,
    pub hidden_by_host: HashSet<String>,
    pub clips: Vec<PlacedClip>,
}

/// Screen/target-space axis-aligned bounding box of `r` transformed by `m`.
pub(crate) fn transform_rect_aabb(r: Rect, m: Affine2D) -> Option<Rect> {
    if m == Affine2D::IDENTITY {
        return Some(r);
    }
    let corners = [
        m.transform_point((r.x, r.y)),
        m.transform_point((r.x + r.w, r.y)),
        m.transform_point((r.x, r.y + r.h)),
        m.transform_point((r.x + r.w, r.y + r.h)),
    ];
    let min_x = corners.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let min_y = corners.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let max_x = corners.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
    let max_y = corners.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
    (min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite()).then_some(Rect {
        x: min_x,
        y: min_y,
        w: (max_x - min_x).max(0.0),
        h: (max_y - min_y).max(0.0),
    })
}

/// Deterministically scope a caller-supplied `PathNode.cache_key` to its owning surface key
/// via FNV-1a 64-bit so identical caller keys on different surfaces or providers cannot collide
/// in a shared GPU path atlas.
pub fn scope_path_cache_key(surface_key: &str, cache_key: i64) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;
    for &b in surface_key.as_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(PRIME);
    }
    hash ^= 0xff;
    hash = hash.wrapping_mul(PRIME);
    for b in cache_key.to_le_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

/// Device px per logical px: `scale` when it is finite and positive, else 1.
/// The one owner of the rule: render divides by it, and input multiplies by it.
pub(crate) fn device_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 { scale } else { 1.0 }
}

pub fn render(tree: &BoundTree, laid: &LaidTree, input: &RenderInput, text: &mut dyn Measure) -> Rendered {
    let nodes = tree.index();
    let style_map = build_style_map(tree.resolved().document().styles.as_deref());
    let k = device_scale(input.scale);
    let mut ids = HashMap::new();
    for (i, node) in laid.nodes.iter().enumerate() {
        ids.entry(&node.id).or_insert(i);
    }
    let count = laid.nodes.len();
    let hidden_idx = compute_hidden_by_host(laid, &nodes, &ids, input.session.host_transforms);
    let mut painter = Painter {
        tree,
        laid,
        input,
        nodes: &nodes,
        style_map: &style_map,
        ids,
        k,
        hidden_idx,
        node_shift: vec![(0.0, 0.0); count],
        inner: vec![(0.0, 0.0); count],
        world: vec![Affine2D::IDENTITY; count],
        local_transform: vec![None; count],
        effective_opacity: vec![1.0; count],
        inherited_text_color: vec![None; count],
        pushed: vec![(false, false, false, false); count],
        stack: Vec::new(),
        clip_frames: Vec::new(),
        current_clip_id: None,
        ghost_mode: false,
        emit_placed: true,
        root_shift: (0.0, 0.0),
        out: Rendered {
            ir: RenderIr::default(),
            placed: Vec::with_capacity(count),
            diagnostics: laid.diagnostics.clone(),
            hidden_by_host: HashSet::new(),
            clips: Vec::new(),
        },
    };
    let paint_order = painter.build_paint_order();
    for &i in &paint_order {
        painter.enter(i, text);
    }
    while let Some(top) = painter.stack.pop() {
        painter.close(top);
    }
    painter.draw_drag_ghost(&paint_order, text);
    painter.draw_tooltip(text);
    painter.out
}

#[derive(Default)]
pub(crate) struct MergedOverride<'a> {
    pub background: Option<&'a thing_contract::StaticFillPaint>,
    pub border: Option<&'a thing_contract::StaticBorder>,
    pub radii: Option<&'a thing_contract::StaticCornerRadii>,
    pub shadow: Option<&'a thing_contract::StaticDropShadow>,
    pub opacity: Option<f32>,
    pub opacity_invalid: bool,
    pub text_color: Option<&'a thing_contract::ColorRef>,
    pub path_fill: Option<&'a thing_contract::StaticFillPaint>,
    pub path_stroke_paint: Option<&'a thing_contract::StaticFillPaint>,
    pub cursor: Option<thing_contract::CursorIcon>,
}

pub(crate) fn build_style_map<'a>(
    styles: Option<&'a [thing_contract::StyleClass]>,
) -> HashMap<&'a str, &'a thing_contract::StyleClass> {
    let mut map = HashMap::new();
    if let Some(styles) = styles {
        for sc in styles {
            if !sc.name.is_empty() {
                map.entry(sc.name.as_str()).or_insert(sc);
            }
        }
    }
    map
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_node_style<'a>(
    style_map: &HashMap<&'a str, &'a thing_contract::StyleClass>,
    id: &str,
    common: Option<&'a thing_contract::NodeCommon>,
    tree: &BoundTree,
    focus: Option<FocusView<'_>>,
    hovered: &[String],
    drag_over: &[String],
    dragging: Option<&str>,
    pressed: Option<&str>,
    hover_probe: bool,
    busy: bool,
) -> (Option<&'a thing_contract::StyleOverride>, MergedOverride<'a>) {
    let style_class = common
        .and_then(|c| c.style_class.as_deref())
        .and_then(|name| style_map.get(name).copied());
    let class_base = style_class.and_then(|sc| sc.base.as_ref());
    let class_states = style_class.and_then(|sc| sc.states.as_ref());
    let inline_states = common.and_then(|c| c.states.as_ref());

    let mut out = MergedOverride::default();
    if class_states.is_none() && inline_states.is_none() {
        return (class_base, out);
    }

    let is_focused = focus.is_some_and(|f| f.window && f.node == id);
    let is_hovered = hover_probe || hovered.iter().any(|h| h == id);
    let is_selected = tree.value(id, Field::NodeSelected) == Some(&Bound::Bool(true));
    let is_active = pressed.is_some_and(|p| p == id);
    let is_dragging = dragging.is_some_and(|d| d == id);
    let is_drag_over = drag_over.iter().any(|d| d == id);
    let is_disabled = tree.value(id, Field::Enabled) == Some(&Bound::Bool(false)) || busy;

    let apply = |ov: &'a thing_contract::StyleOverride, out: &mut MergedOverride<'a>| {
        if let Some(v) = &ov.background {
            out.background = Some(v);
        }
        if let Some(v) = &ov.border {
            out.border = Some(v);
        }
        if let Some(v) = &ov.radii {
            out.radii = Some(v);
        }
        if let Some(v) = &ov.shadow {
            out.shadow = Some(v);
        }
        if let Some(v) = ov.opacity {
            let raw = v.get();
            let f = raw as f32;
            if raw.is_finite() && f.is_finite() && (0.0..=1.0).contains(&raw) {
                out.opacity = Some(if f == 0.0 { 0.0 } else { f });
                out.opacity_invalid = false;
            } else {
                out.opacity_invalid = true;
            }
        }
        if let Some(v) = &ov.text_color {
            out.text_color = Some(v);
        }
        if let Some(v) = &ov.path_fill {
            out.path_fill = Some(v);
        }
        if let Some(v) = &ov.path_stroke_paint {
            out.path_stroke_paint = Some(v);
        }
        if let Some(v) = ov.cursor {
            out.cursor = Some(v);
        }
    };

    if is_focused {
        if let Some(ov) = class_states.and_then(|s| s.focus.as_ref()) {
            apply(ov, &mut out);
        }
        if let Some(ov) = inline_states.and_then(|s| s.focus.as_ref()) {
            apply(ov, &mut out);
        }
    }
    if is_hovered {
        if let Some(ov) = class_states.and_then(|s| s.hover.as_ref()) {
            apply(ov, &mut out);
        }
        if let Some(ov) = inline_states.and_then(|s| s.hover.as_ref()) {
            apply(ov, &mut out);
        }
    }
    if is_selected {
        if let Some(ov) = class_states.and_then(|s| s.selected.as_ref()) {
            apply(ov, &mut out);
        }
        if let Some(ov) = inline_states.and_then(|s| s.selected.as_ref()) {
            apply(ov, &mut out);
        }
    }
    if is_active {
        if let Some(ov) = class_states.and_then(|s| s.active.as_ref()) {
            apply(ov, &mut out);
        }
        if let Some(ov) = inline_states.and_then(|s| s.active.as_ref()) {
            apply(ov, &mut out);
        }
    }
    if is_dragging {
        if let Some(ov) = class_states.and_then(|s| s.dragging.as_ref()) {
            apply(ov, &mut out);
        }
        if let Some(ov) = inline_states.and_then(|s| s.dragging.as_ref()) {
            apply(ov, &mut out);
        }
    }
    if is_drag_over {
        if let Some(ov) = class_states.and_then(|s| s.drag_over.as_ref()) {
            apply(ov, &mut out);
        }
        if let Some(ov) = inline_states.and_then(|s| s.drag_over.as_ref()) {
            apply(ov, &mut out);
        }
    }
    if is_disabled {
        out.cursor = None;
        if let Some(ov) = class_states.and_then(|s| s.disabled.as_ref()) {
            apply(ov, &mut out);
        }
        if let Some(ov) = inline_states.and_then(|s| s.disabled.as_ref()) {
            apply(ov, &mut out);
        }
    }
    (class_base, out)
}

fn is_default_radii(r: &thing_contract::CornerRadii) -> bool {
    let is_zero = |v: &ValFiniteF64| matches!(v, ValFiniteF64::Const(c) if c.value.get() == 0.0);
    is_zero(&r.tl) && is_zero(&r.tr) && is_zero(&r.br) && is_zero(&r.bl)
}

struct Painter<'a, 'p> {
    tree: &'a BoundTree,
    laid: &'p LaidTree,
    input: &'a RenderInput<'a>,
    nodes: &'p HashMap<&'a String, &'a Node>,
    style_map: &'p HashMap<&'a str, &'a thing_contract::StyleClass>,
    ids: HashMap<&'p String, usize>,
    k: f32,
    hidden_idx: Vec<bool>,
    /// Per laid node (indexed by `laid_idx`): the node's own translated shift
    /// (`parent_inner + translate`) and the child shift (`node_shift - scroll`).
    node_shift: Vec<(f32, f32)>,
    inner: Vec<(f32, f32)>,
    /// Per laid node: composed `local_to_screen` affine transform.
    world: Vec<Affine2D>,
    /// Per laid node: own `local_matrix` when `has_rot_or_scale` is true (used by descendants in drag ghost).
    local_transform: Vec<Option<Affine2D>>,
    /// Per laid node so far: effective composed opacity in [0.0, 1.0].
    effective_opacity: Vec<f32>,
    /// Per laid node so far: inherited text color override (if any).
    inherited_text_color: Vec<Option<Rgba>>,
    /// Per laid node: (transform_pushed_to_ir, opacity_pushed_to_ir, clip_pushed, clip_pushed_to_ir).
    pushed: Vec<(bool, bool, bool, bool)>,
    /// The open nodes, a chain of ancestors; and the scrolled padding boxes + world transforms of open clips.
    stack: Vec<usize>,
    clip_frames: Vec<(Option<usize>, Rect, Affine2D)>,
    current_clip_id: Option<usize>,
    ghost_mode: bool,
    emit_placed: bool,
    root_shift: (f32, f32),
    out: Rendered,
}

fn safe_shift_add(base: f32, delta: f32) -> (f32, bool) {
    let sum = base + delta;
    if sum.is_finite() {
        (if sum == 0.0 { 0.0 } else { sum }, false)
    } else if base.is_finite() {
        (if base == 0.0 { 0.0 } else { base }, true)
    } else {
        (0.0, true)
    }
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

impl<'a, 'p> Painter<'a, 'p> {
    fn logical(&self, rect: Rect, shift: (f32, f32)) -> Rect {
        let k = self.k;
        Rect { x: (rect.x + shift.0) / k, y: (rect.y + shift.1) / k, w: rect.w / k, h: rect.h / k }
    }

    pub(super) fn fault(&mut self, node: &str, token: &str) -> Rgba {
        if !self.ghost_mode {
            self.out.diagnostics.push(Diagnostic {
                code: Code::ThemeTokenUnknown,
                surface: self.tree.resolved().document().record_key(),
                node: Some(node.to_string()),
                detail: token.to_string(),
            });
        }
        fallback()
    }

    pub(super) fn color(&mut self, node: &str, color: &ColorVal) -> Rgba {
        match self.tree.resolve_color(node, color) {
            Ok(ResolvedColor::Rgba(rgba)) => rgba,
            Ok(ResolvedColor::Absent) => Rgba {
                r: Channel::try_new(0).expect("0"),
                g: Channel::try_new(0).expect("0"),
                b: Channel::try_new(0).expect("0"),
                a: Channel::try_new(0).expect("0"),
            },
            Ok(ResolvedColor::Error) => fallback(),
            Err(token) => match self.input.theme.color(token) {
                Some(rgba) => rgba,
                None => self.fault(node, token),
            },
        }
    }

    pub(super) fn static_color(&mut self, node: &str, color: &thing_contract::ColorRef) -> Rgba {
        match color {
            thing_contract::ColorRef::Rgba(rgba) => *rgba,
            thing_contract::ColorRef::Token(token) => match self.input.theme.color(&token.name) {
                Some(rgba) => rgba,
                None => self.fault(node, &token.name),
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
        if !self.ghost_mode {
            self.out.diagnostics.push(Diagnostic {
                code: Code::StyleValueInvalid,
                surface: self.tree.resolved().document().record_key(),
                node: Some(node.to_string()),
                detail: detail.to_string(),
            });
        }
    }

    pub(super) fn check_val_f64(&self, id: &str, val: &ValFiniteF64, negative: bool, positive_only: bool) -> ValCheck {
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

    fn prepare_gradient_kind_in(
        &mut self,
        id: &str,
        gradient_kind: &thing_contract::GradientKind,
        box_rect: Rect,
    ) -> Option<GradientKind> {
        match lower_gradient_kind(gradient_kind, box_rect) {
            Ok(kind) => Some(kind),
            Err(emit_diag) => {
                if emit_diag {
                    self.style_invalid(id, "gradient");
                }
                None
            }
        }
    }

    fn prepare_fill_in(&mut self, id: &str, fill: &thing_contract::FillPaint, box_rect: Rect) -> Option<PreparedFill> {
        match fill {
            thing_contract::FillPaint::Solid(s) => Some(PreparedFill::Solid(self.color(id, &s.color))),
            thing_contract::FillPaint::Gradient(g) => {
                let kind = self.prepare_gradient_kind_in(id, &g.gradient_kind, box_rect)?;
                let Some(offsets) = validate_gradient_stops(g.stops.iter().map(|s| s.offset.get())) else {
                    self.style_invalid(id, "gradient");
                    return None;
                };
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

    pub(super) fn prepare_static_fill_in(
        &mut self,
        id: &str,
        fill: &thing_contract::StaticFillPaint,
        box_rect: Rect,
    ) -> Option<PreparedFill> {
        match fill {
            thing_contract::StaticFillPaint::Solid(s) => Some(PreparedFill::Solid(self.static_color(id, &s.color))),
            thing_contract::StaticFillPaint::Gradient(g) => {
                let kind = self.prepare_gradient_kind_in(id, &g.gradient_kind, box_rect)?;
                let Some(offsets) = validate_gradient_stops(g.stops.iter().map(|s| s.offset.get())) else {
                    self.style_invalid(id, "gradient");
                    return None;
                };
                let stops = g
                    .stops
                    .iter()
                    .zip(offsets)
                    .map(|(stop, offset)| GradientStop {
                        offset,
                        color: self.static_color(id, &stop.color),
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

    pub(super) fn lower_fill_in(&mut self, id: &str, fill: &thing_contract::FillPaint, box_rect: Rect) -> Option<FillPaint> {
        let prepared = self.prepare_fill_in(id, fill, box_rect)?;
        Some(self.commit_fill(prepared))
    }

    pub(super) fn lower_static_fill_in(
        &mut self,
        id: &str,
        fill: &thing_contract::StaticFillPaint,
        box_rect: Rect,
    ) -> Option<FillPaint> {
        let prepared = self.prepare_static_fill_in(id, fill, box_rect)?;
        Some(self.commit_fill(prepared))
    }

    pub(super) fn lower_static_radii(&mut self, id: &str, r: &thing_contract::StaticCornerRadii) -> CornerRadii {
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
            tl: corner(r.tl.get()),
            tr: corner(r.tr.get()),
            br: corner(r.br.get()),
            bl: corner(r.bl.get()),
        };
        if invalid {
            self.style_invalid(id, "radii");
        }
        out
    }

    pub(super) fn lower_static_border(
        &self,
        b: &'a thing_contract::StaticBorder,
    ) -> Option<(&'a thing_contract::StaticFillPaint, f32)> {
        let w = b.width.get();
        let width = w as f32;
        (w.is_finite() && width.is_finite() && width > 0.0 && width * self.k <= MAX_DEVICE).then_some((&b.fill, width))
    }

    pub(super) fn lower_static_shadow(&mut self, id: &str, s: &thing_contract::StaticDropShadow) -> Option<DropShadow> {
        let (dox, doy, db) = (s.offset_x.get(), s.offset_y.get(), s.blur_px.get());
        let (ox, oy, blur) = (dox as f32, doy as f32, db as f32);
        if !dox.is_finite()
            || !doy.is_finite()
            || !db.is_finite()
            || !ox.is_finite()
            || !oy.is_finite()
            || !blur.is_finite()
            || blur < 0.0
        {
            self.style_invalid(id, "shadow");
            return None;
        }
        let color = self.static_color(id, &s.color);
        Some(DropShadow {
            offset: (if ox == 0.0 { 0.0 } else { ox }, if oy == 0.0 { 0.0 } else { oy }),
            blur_px: if blur == 0.0 { 0.0 } else { blur },
            color,
        })
    }

    pub(super) fn lower_shadow(&mut self, id: &str, shadow: &thing_contract::DropShadow) -> Option<DropShadow> {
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

    fn lower_path(
        &mut self,
        p: &thing_contract::PathNode,
        rect: Rect,
        class_base: Option<&'a thing_contract::StyleOverride>,
        merged: &MergedOverride<'a>,
    ) {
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
            p.cache_key.map(|k| {
                let surface_key = self.tree.resolved().document().record_key();
                scope_path_cache_key(&surface_key, k)
            })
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
                    {
                        self.style_invalid(id, "path");
                        return;
                    }
                    if l.cap == thing_contract::StrokeCap::Round {
                        ops.extend(stroke::expand_tapered_line(x0, y0, w0, x1, y1, w1));
                        continue;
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

        let path_box = Rect {
            x: 0.0,
            y: 0.0,
            w: (p.width.get() as f32).max(0.0),
            h: (p.height.get() as f32).max(0.0),
        };
        let prepared_stroke_paint = if stroke.is_some() {
            if let Some(ssp) = merged.path_stroke_paint {
                match self.prepare_static_fill_in(id, ssp, path_box) {
                    Some(pf) => Some(pf),
                    None => return,
                }
            } else if let Some(sp) = &p.stroke_paint {
                match self.prepare_fill_in(id, sp, path_box) {
                    Some(pf) => Some(pf),
                    None => return,
                }
            } else if let Some(ssp) = class_base.and_then(|cb| cb.path_stroke_paint.as_ref()) {
                match self.prepare_static_fill_in(id, ssp, path_box) {
                    Some(pf) => Some(pf),
                    None => return,
                }
            } else {
                self.style_invalid(id, "stroke_paint");
                stroke = None;
                None
            }
        } else {
            None
        };

        let prepared_fill = if let Some(sf) = merged.path_fill {
            match self.prepare_static_fill_in(id, sf, path_box) {
                Some(pf) => Some(pf),
                None => return,
            }
        } else if let Some(f) = &p.fill {
            match self.prepare_fill_in(id, f, path_box) {
                Some(pf) => Some(pf),
                None => return,
            }
        } else if let Some(sf) = class_base.and_then(|cb| cb.path_fill.as_ref()) {
            match self.prepare_static_fill_in(id, sf, path_box) {
                Some(pf) => Some(pf),
                None => return,
            }
        } else {
            None
        };

        let shadow = if let Some(ss) = merged.shadow {
            self.lower_static_shadow(id, ss).map(|s| self.out.ir.push_shadow(s))
        } else if let Some(s) = &p.shadow {
            self.lower_shadow(id, s).map(|s| self.out.ir.push_shadow(s))
        } else if let Some(ss) = class_base.and_then(|cb| cb.shadow.as_ref()) {
            self.lower_static_shadow(id, ss).map(|s| self.out.ir.push_shadow(s))
        } else {
            None
        };
        if stroke.is_some() && ops.iter().any(PathOp::is_pre_expanded) {
            let mut runs: Vec<(bool, Vec<PathOp>)> = Vec::new();
            for op in ops {
                let pre = op.is_pre_expanded();
                if let Some((last_pre, last_ops)) = runs.last_mut()
                    && *last_pre == pre
                {
                    last_ops.push(op);
                } else {
                    runs.push((pre, vec![op]));
                }
            }
            let has_outline_run = runs.iter().any(|(pre, _)| !*pre);
            let run_cache_key = if runs.len() == 1 { cache_key } else { None };
            let stroke_paint = prepared_stroke_paint.map(|pf| self.commit_fill(pf));
            let fill = if has_outline_run || stroke_paint.is_none() {
                prepared_fill.map(|pf| self.commit_fill(pf))
            } else {
                None
            };
            for (pre, run_ops) in runs {
                let run_span = self.out.ir.push_path_ops(&run_ops);
                if pre {
                    self.out.ir.push_op(RenderOp::Path {
                        origin,
                        ops: run_span,
                        cache_key: run_cache_key,
                        fill: stroke_paint.or(fill),
                        stroke: None,
                        stroke_paint: None,
                        shadow,
                    });
                } else {
                    self.out.ir.push_op(RenderOp::Path {
                        origin,
                        ops: run_span,
                        cache_key: run_cache_key,
                        fill,
                        stroke,
                        stroke_paint,
                        shadow,
                    });
                }
            }
        } else {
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
    }

    /// The border a Box draws: its fill and width, when it has a legal width.
    fn border(&self, b: &'a BoxNode) -> Option<(&'a thing_contract::FillPaint, f32)> {
        border_stroke(self.tree, &b.common.id, b.paint.border.as_ref()?, self.k)
    }

    fn resolve_node_opacity(
        &mut self,
        id: &str,
        common: Option<&thing_contract::NodeCommon>,
        class_base: Option<&'a thing_contract::StyleOverride>,
        override_op: Option<f32>,
    ) -> f32 {
        if let Some(op) = override_op {
            return op;
        }
        let default_opacity = ValOpacity::Const(thing_contract::ValOpacityConst {
            value: thing_contract::Opacity::try_new(1.0).expect("1.0"),
        });
        match common {
            Some(c) if c.opacity != default_opacity => self.resolve_own_opacity(id, &c.opacity),
            _ => match class_base.and_then(|cb| cb.opacity) {
                Some(v) => {
                    let raw = v.get();
                    let f = raw as f32;
                    if raw.is_finite() && f.is_finite() && (0.0..=1.0).contains(&raw) {
                        if f == 0.0 { 0.0 } else { f }
                    } else {
                        self.style_invalid(id, "opacity");
                        1.0
                    }
                }
                None => 1.0,
            },
        }
    }

    fn resolve_node_text_color(
        &mut self,
        id: &str,
        parent_color: Option<Rgba>,
        class_base: Option<&'a thing_contract::StyleOverride>,
        override_color: Option<&'a thing_contract::ColorRef>,
    ) -> Option<Rgba> {
        if let Some(c) = override_color {
            Some(self.static_color(id, c))
        } else if let Some(c) = class_base.and_then(|cb| cb.text_color.as_ref()) {
            Some(self.static_color(id, c))
        } else {
            parent_color
        }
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

    fn resolve_node_style_for(
        &mut self,
        id: &str,
        node: Option<&'a Node>,
    ) -> (Option<&'a thing_contract::StyleOverride>, MergedOverride<'a>) {
        let busy = self.input.session.states.is_some_and(|s| s.get(id).busy);
        let (class_base, merged) = resolve_node_style(
            &self.style_map,
            id,
            node.and_then(common),
            self.tree,
            self.input.session.focus,
            self.input.session.hovered,
            self.input.session.drag_over,
            self.input.session.dragging,
            self.input.session.pressed,
            false,
            busy,
        );
        if merged.opacity_invalid {
            self.style_invalid(id, "opacity");
        }
        (class_base, merged)
    }

    fn resolve_z_order(&mut self, id: &str, node: Option<&'a Node>) -> f64 {
        let Some(z) = node.and_then(common).and_then(|c| c.z_order.as_ref()) else {
            return 0.0;
        };
        match self.tree.resolve_z_order(id, z) {
            ResolvedVal::Missing => 0.0,
            ResolvedVal::Value(v) => {
                if v.is_finite() {
                    if v == 0.0 { 0.0 } else { v }
                } else {
                    self.style_invalid(id, "z_order");
                    0.0
                }
            }
        }
    }

    fn resolve_translate(&mut self, id: &str, tr: &thing_contract::TranslateVal) -> (f32, f32) {
        let (rx, ry) = self.tree.resolve_translate(id, tr);
        let mut invalid = false;
        let mut axis = |v: ResolvedVal<f64>| -> f32 {
            match v {
                ResolvedVal::Missing => 0.0,
                ResolvedVal::Value(d) => {
                    let f = d as f32;
                    let px = f * self.k;
                    if d.is_finite() && f.is_finite() && px.is_finite() {
                        if px == 0.0 { 0.0 } else { px }
                    } else {
                        invalid = true;
                        0.0
                    }
                }
            }
        };
        let x = axis(rx);
        let y = axis(ry);
        if invalid {
            self.style_invalid(id, "translate");
        }
        (x, y)
    }

    /// Build paint order as a pre-order DFS over `LaidTree`, stably sorting siblings sharing the
    /// same parent by `(z_order, laid_index)`. Top-level roots (`parent: None`, i.e. document root
    /// and overlays) keep their original order and never cross modal boundaries.
    fn build_paint_order(&mut self) -> Vec<usize> {
        let count = self.laid.nodes.len();
        let mut roots = Vec::new();
        let mut children_of = vec![Vec::new(); count];
        for (idx, laid_node) in self.laid.nodes.iter().enumerate() {
            match laid_node.parent {
                None => roots.push(idx),
                Some(p) => children_of[p as usize].push(idx),
            }
        }
        for kids in &mut children_of {
            if kids.len() > 1
                && kids.iter().any(|&idx| {
                    let id = &self.laid.nodes[idx].id;
                    self.input
                        .session
                        .host_transforms
                        .is_some_and(|m| m.get(id).is_some_and(|ov| ov.z_order.is_some()))
                        || self
                            .nodes
                            .get(id)
                            .copied()
                            .and_then(common)
                            .is_some_and(|c| c.z_order.is_some())
                })
            {
                let mut keyed: Vec<(usize, f64)> = kids
                    .iter()
                    .map(|&idx| {
                        let id = &self.laid.nodes[idx].id;
                        let node = self.nodes.get(id).copied();
                        let host_z = self
                            .input
                            .session
                            .host_transforms
                            .and_then(|m| m.get(id))
                            .and_then(|ov| ov.z_order);
                        let z = match host_z {
                            Some(z) if z.is_finite() => {
                                if z == 0.0 { 0.0 } else { z }
                            }
                            Some(_) => 0.0,
                            None => self.resolve_z_order(id, node),
                        };
                        (idx, z)
                    })
                    .collect();
                keyed.sort_by(|&(a, za), &(b, zb)| za.total_cmp(&zb).then_with(|| a.cmp(&b)));
                for (dst, (idx, _)) in kids.iter_mut().zip(keyed) {
                    *dst = idx;
                }
            }
        }
        let mut order = Vec::with_capacity(count);
        let mut dfs: Vec<usize> = roots.into_iter().rev().collect();
        while let Some(idx) = dfs.pop() {
            order.push(idx);
            for &child in children_of[idx].iter().rev() {
                dfs.push(child);
            }
        }
        order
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
        let (parent_shift, parent_world, anchor_hidden) = match (parent, node) {
            (Some(p), _) => (self.inner[p], self.world[p], self.hidden_idx[p]),
            // An overlay root is carried by what its anchor is carried by (including translate and affine transform), never by the anchor's own scroll.
            (None, Some(Node::Overlay(o))) => match &o.anchor {
                Anchor::Node(anchor) => match self.ids.get(&anchor.node) {
                    Some(&a) if a < i => {
                        if self.hidden_idx[a] || self.world[a].inverse().is_none() {
                            (self.node_shift[a], Affine2D::IDENTITY, true)
                        } else {
                            (self.node_shift[a], self.world[a], false)
                        }
                    }
                    _ => ((0.0, 0.0), Affine2D::IDENTITY, false),
                },
                Anchor::Viewport => (self.root_shift, Affine2D::IDENTITY, false),
            },
            (None, _) => (self.root_shift, Affine2D::IDENTITY, false),
        };
        if anchor_hidden {
            self.hidden_idx[i] = true;
        }
        let host_ov = self
            .input
            .session
            .host_transforms
            .and_then(|m| m.get(&laid.id))
            .copied();
        let tr = if let Some((tx, ty)) = host_ov.and_then(|ov| ov.translate) {
            let px = tx * self.k;
            let py = ty * self.k;
            if tx.is_finite() && ty.is_finite() && px.is_finite() && py.is_finite() {
                (if px == 0.0 { 0.0 } else { px }, if py == 0.0 { 0.0 } else { py })
            } else {
                (0.0, 0.0)
            }
        } else {
            node.and_then(common)
                .and_then(|c| c.translate.as_ref())
                .map_or((0.0, 0.0), |tr| self.resolve_translate(&laid.id, tr))
        };
        let raw_rot = host_ov.and_then(|ov| ov.rotation_rad).unwrap_or(0.0);
        let (raw_sx, raw_sy) = host_ov.and_then(|ov| ov.scale).unwrap_or((1.0, 1.0));
        let rot = if raw_rot == 0.0 { 0.0 } else { raw_rot };
        let sx = if raw_sx == 0.0 { 0.0 } else { raw_sx };
        let sy = if raw_sy == 0.0 { 0.0 } else { raw_sy };
        let params_finite = rot.is_finite() && sx.is_finite() && sy.is_finite();
        let has_rot_or_scale = params_finite && (rot != 0.0 || sx != 1.0 || sy != 1.0);

        let (node_shift, rect, world_i, own_local_matrix, local_push_matrix) = if has_rot_or_scale {
            let rect = self.logical(laid.rect, parent_shift);
            let tx_log = tr.0 / self.k;
            let ty_log = tr.1 / self.k;
            let (tx_log, ty_log) = if tx_log.is_finite() && ty_log.is_finite() {
                (tx_log, ty_log)
            } else {
                self.style_invalid(&laid.id, "translate");
                (0.0, 0.0)
            };
            let cx = rect.x + rect.w * 0.5;
            let cy = rect.y + rect.h * 0.5;
            let local_matrix = Affine2D::translate(-cx, -cy)
                .then(Affine2D::scale(sx, sy))
                .then(Affine2D::rotate(rot))
                .then(Affine2D::translate(cx + tx_log, cy + ty_log));
            let world_i = local_matrix.then(parent_world);
            let push = if parent.is_none() && parent_world != Affine2D::IDENTITY {
                world_i
            } else {
                local_matrix
            };
            (parent_shift, rect, world_i, Some(local_matrix), Some(push))
        } else {
            let (nx, x_bad) = safe_shift_add(parent_shift.0, tr.0);
            let (ny, y_bad) = safe_shift_add(parent_shift.1, tr.1);
            if x_bad || y_bad {
                self.style_invalid(&laid.id, "translate");
            }
            let node_shift = (nx, ny);
            let rect = self.logical(laid.rect, node_shift);
            let push = (parent.is_none() && parent_world != Affine2D::IDENTITY).then_some(parent_world);
            (node_shift, rect, parent_world, None, push)
        };
        let own = self.input.scroll.of(laid);
        self.node_shift[i] = node_shift;
        self.inner[i] = (safe_shift_add(node_shift.0, -own.0).0, safe_shift_add(node_shift.1, -own.1).0);
        self.world[i] = world_i;
        self.local_transform[i] = own_local_matrix;
        let screen_to_local = if params_finite && world_i.is_finite() {
            world_i.inverse()
        } else {
            None
        };

        if self.hidden_idx[i] || screen_to_local.is_none() {
            self.hidden_idx[i] = true;
            if self.emit_placed {
                self.out.hidden_by_host.insert(laid.id.clone());
                self.out.placed.push(Placed {
                    id: laid.id.clone(),
                    rect,
                    visible: None,
                    content: None,
                    laid_index: i,
                    local_to_screen: world_i,
                    screen_to_local: None,
                    clip_id: self.current_clip_id,
                });
            }
            self.stack.push(i);
            return;
        }

        let (class_base, merged) = self.resolve_node_style_for(&laid.id, node);
        let parent_opacity = parent.map_or(1.0, |p| self.effective_opacity[p]);
        let own_opacity =
            self.resolve_node_opacity(&laid.id, node.and_then(common), class_base, merged.opacity);
        let effective = (parent_opacity * own_opacity).clamp(0.0, 1.0);
        self.effective_opacity[i] = effective;

        let base_inherited = match (parent, node) {
            (_, Some(Node::Overlay(_) | Node::Button(_) | Node::TextInput(_) | Node::Select(_))) | (None, _) => None,
            (Some(p), _) => self.inherited_text_color[p],
        };
        let node_text_color = self.resolve_node_text_color(
            &laid.id,
            base_inherited,
            class_base,
            merged.text_color,
        );
        self.inherited_text_color[i] = node_text_color;

        let visible = if self.clip_frames.is_empty() {
            Some(rect)
        } else if world_i == Affine2D::IDENTITY
            && self.clip_frames.iter().all(|(_, _, cw)| *cw == Affine2D::IDENTITY)
        {
            self.clip_frames.iter().try_fold(rect, |seen, &(_, clip, _)| meet(seen, clip))
        } else {
            self.clip_frames.iter().try_fold(rect, |seen, &(_, clip, clip_world)| {
                if clip_world == world_i {
                    meet(seen, clip)
                } else if let Some(inv_local) = screen_to_local {
                    let clip_to_local = clip_world.then(inv_local);
                    let aabb = transform_rect_aabb(clip, clip_to_local)?;
                    meet(seen, aabb)
                } else {
                    None
                }
            })
        };
        let control = laid.control.map(|c| LaidControl { content: self.logical(c.content, node_shift) });
        if self.emit_placed {
            self.out.placed.push(Placed {
                id: laid.id.clone(),
                rect,
                visible,
                content: control.map(|c| c.content),
                laid_index: i,
                local_to_screen: world_i,
                screen_to_local,
                clip_id: self.current_clip_id,
            });
        }
        self.stack.push(i);
        let Some(node) = node else { return };

        if effective == 0.0 {
            // Effective opacity 0.0 skips drawing the node and its descendants (including TransformPush),
            // while still tracking clip boxes + inverse transforms so opacity-0 rotated hit targets stay exact.
            if let (Some(padding), Node::Box(_)) = (laid.clip, node) {
                let clip = self.logical(padding, node_shift);
                let prev = self.current_clip_id;
                let clip_idx = self.out.clips.len();
                self.out.clips.push(PlacedClip {
                    rect: clip,
                    screen_to_clip: screen_to_local,
                    parent: prev,
                });
                self.clip_frames.push((prev, clip, world_i));
                self.current_clip_id = Some(clip_idx);
                self.pushed[i] = (false, false, true, false);
            }
            return;
        }

        let transform_pushed = if let Some(matrix) = local_push_matrix {
            self.out.ir.push_op(RenderOp::TransformPush { matrix });
            true
        } else {
            false
        };

        let op_pushed = if own_opacity < 1.0 {
            self.out.ir.push_op(RenderOp::OpacityPush { alpha: own_opacity });
            true
        } else {
            false
        };

        let (box_radii, box_border_width) = self.paint(node, rect, control, text, class_base, &merged, node_text_color);
        // A fault commands left on the node shows over its own paint, under what is inside it.
        if self.emit_placed && self.input.session.states.is_some_and(|states| states.get(&laid.id).mark.is_some()) {
            let color = self.named(&laid.id, "thing.error");
            let radii = control_ring_radius(node, rect);
            self.out.ir.push_op(RenderOp::StrokeRect {
                rect,
                radii,
                width: 1.0,
                fill: FillPaint::Solid(color),
                shadow: None,
            });
        }
        // Focus ring: after its own paint (and mark ring), before its children and own clip.
        if self.emit_placed && self.input.session.focus.is_some_and(|focus| focus.visible && focus.window && &focus.node == &&laid.id) {
            let ring = match (laid.max_scroll, laid.clip) {
                (Some(_), Some(padding)) => self.logical(padding, node_shift),
                _ => rect,
            };
            let color = self.named(&laid.id, "thing.focus");
            let radii = control_ring_radius(node, ring);
            self.out.ir.push_op(RenderOp::StrokeRect {
                rect: ring,
                radii,
                width: 1.0,
                fill: FillPaint::Solid(color),
                shadow: None,
            });
        }
        let (clip_pushed, ir_clip_pushed) = if let (Some(padding), Node::Box(_)) = (laid.clip, node) {
            let clip = self.logical(padding, node_shift);
            let radii = box_radii.unwrap_or(CornerRadii::ZERO).inset(box_border_width);
            self.out.ir.push_op(RenderOp::ClipPush { rect: clip, radii });
            let prev = self.current_clip_id;
            let clip_idx = self.out.clips.len();
            self.out.clips.push(PlacedClip {
                rect: clip,
                screen_to_clip: screen_to_local,
                parent: prev,
            });
            self.clip_frames.push((prev, clip, world_i));
            self.current_clip_id = Some(clip_idx);
            (true, true)
        } else {
            (false, false)
        };
        self.pushed[i] = (transform_pushed, op_pushed, clip_pushed, ir_clip_pushed);
    }

    fn paint(
        &mut self,
        node: &'a Node,
        rect: Rect,
        control: Option<LaidControl>,
        text: &mut dyn Measure,
        class_base: Option<&'a thing_contract::StyleOverride>,
        merged: &MergedOverride<'a>,
        node_text_color: Option<Rgba>,
    ) -> (Option<CornerRadii>, f32) {
        match node {
            Node::Box(b) => {
                let id = &b.common.id;
                let radii = if let Some(r) = merged.radii {
                    self.lower_static_radii(id, r)
                } else if !is_default_radii(&b.paint.radii) {
                    self.lower_radii(id, &b.paint.radii)
                } else if let Some(r) = class_base.and_then(|cb| cb.radii.as_ref()) {
                    self.lower_static_radii(id, r)
                } else {
                    CornerRadii::ZERO
                };
                let bg = if let Some(f) = merged.background {
                    self.lower_static_fill_in(id, f, rect)
                } else if let Some(f) = &b.paint.background {
                    self.lower_fill_in(id, f, rect)
                } else if let Some(f) = class_base.and_then(|cb| cb.background.as_ref()) {
                    self.lower_static_fill_in(id, f, rect)
                } else {
                    None
                };
                let border = if let Some(sb) = merged.border {
                    self.lower_static_border(sb).and_then(|(f, w)| self.lower_static_fill_in(id, f, rect).map(|lf| (lf, w)))
                } else if let Some((f, w)) = self.border(b) {
                    self.lower_fill_in(id, f, rect).map(|lf| (lf, w))
                } else if let Some(sb) = class_base.and_then(|cb| cb.border.as_ref()) {
                    self.lower_static_border(sb).and_then(|(f, w)| self.lower_static_fill_in(id, f, rect).map(|lf| (lf, w)))
                } else {
                    None
                };
                let border_width = border.as_ref().map_or(0.0, |(_, w)| *w);
                let shadow = if let Some(ss) = merged.shadow {
                    self.lower_static_shadow(id, ss)
                } else if let Some(s) = &b.paint.shadow {
                    self.lower_shadow(id, s)
                } else if let Some(ss) = class_base.and_then(|cb| cb.shadow.as_ref()) {
                    self.lower_static_shadow(id, ss)
                } else {
                    None
                };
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
                return (Some(radii), border_width);
            }
            Node::Path(p) => self.lower_path(p, rect, class_base, merged),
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
                let overrides = tree.text_overrides(&n.common.id);
                let (prepared, has_error) = leaf::build_text_request(tree, n);
                let sel_range = if self.emit_placed {
                    self.input
                        .session
                        .text_selection
                        .filter(|(id, _, _)| *id == n.common.id.as_str())
                        .and_then(|(_, anchor, caret)| {
                            let a = crate::input::edit::clamp_boundary_usize(&prepared.full_text, anchor);
                            let b = crate::input::edit::clamp_boundary_usize(&prepared.full_text, caret);
                            let (lo, hi) = (a.min(b), a.max(b));
                            (lo < hi).then_some((lo, hi))
                        })
                } else {
                    None
                };
                if let Some(spans) = n.spans.as_ref().filter(|s| !s.is_empty()) {
                    let base_style = self.input.theme.text.get(&n.style_token);
                    let base_color = base_style.map_or_else(fallback, |s| s.color);
                    let base_size = base_style.map_or(16.0, |s| s.size);
                    let base_underline = base_style.is_some_and(|s| s.underline);
                    let default_color = node_text_color.unwrap_or(base_color);
                    let mut resolved_spans = Vec::with_capacity(spans.len());
                    for (idx, sp) in spans.iter().enumerate() {
                        let val = tree.value(&n.common.id, Field::SpanText(idx));
                        let sp_style = sp.style_token.as_deref().and_then(|t| self.input.theme.text.get(t));
                        let sp_default_color = if let Some(tok) = sp.style_token.as_deref() {
                            sp_style.map_or_else(|| self.fault(&n.common.id, tok), |s| s.color)
                        } else {
                            default_color
                        };
                        let sp_color = if matches!(val, Some(Bound::Error(_))) {
                            self.named(&n.common.id, "thing.error")
                        } else if let Some(c) = &sp.color {
                            match tree.resolve_color(&n.common.id, c) {
                                Ok(ResolvedColor::Rgba(rgba)) => rgba,
                                Ok(ResolvedColor::Absent) => sp_default_color,
                                Ok(ResolvedColor::Error) => self.named(&n.common.id, "thing.error"),
                                Err(tok) => self.fault(&n.common.id, tok),
                            }
                        } else {
                            sp_default_color
                        };
                        let sp_underline = sp.underline.unwrap_or_else(|| sp_style.map_or(base_underline, |s| s.underline));
                        let sp_size = sp_style.map_or(base_size, |s| s.size);
                        resolved_spans.push(leaf::ResolvedTextSpan {
                            style_token: sp.style_token.as_deref().unwrap_or(&n.style_token),
                            color: sp_color,
                            underline: sp_underline,
                            size: sp_size,
                        });
                    }
                    self.draw_prepared_text(
                        &n.common.id,
                        &prepared,
                        &resolved_spans,
                        rect,
                        f32::INFINITY,
                        text,
                        overrides.and_then(|o| o.palette),
                        overrides.is_some_and(|o| o.had_invalid),
                        node_text_color,
                        sel_range,
                    );
                } else if has_error {
                    let color = self.named(&n.common.id, "thing.error");
                    self.out.ir.push_op(RenderOp::StrokeRect {
                        rect,
                        radii: CornerRadii::ZERO,
                        width: 1.0,
                        fill: FillPaint::Solid(color),
                        shadow: None,
                    });
                } else if matches!(tree.value(&n.common.id, Field::Content), Some(Bound::Text(_))) {
                    self.draw_prepared_text(
                        &n.common.id,
                        &prepared,
                        &[],
                        rect,
                        f32::INFINITY,
                        text,
                        overrides.and_then(|o| o.palette),
                        overrides.is_some_and(|o| o.had_invalid),
                        node_text_color,
                        sel_range,
                    );
                }
            }
            // A control layout states no box for has nothing to draw as.
            Node::Button(n) => match control {
                Some(_) => self.button(n, rect, class_base, merged),
                None => self.placeholder(&n.common.id, rect),
            },
            Node::Toggle(n) => match control {
                Some(c) => self.toggle(n, rect, c, class_base, merged),
                None => self.placeholder(&n.common.id, rect),
            },
            Node::Slider(n) => self.slider(n, rect, class_base, merged),
            Node::Select(n) => match control {
                Some(c) => self.select(n, rect, c, text, class_base, merged, node_text_color),
                None => self.placeholder(&n.common.id, rect),
            },
            Node::TextInput(n) => match control {
                Some(c) => self.text_input(n, rect, c, text, class_base, merged, node_text_color),
                None => self.placeholder(&n.common.id, rect),
            },
            Node::Image(n) => self.image(n, rect, text),
            Node::Plot(n) => self.plot(n, rect),
            Node::Overlay(_) | Node::Repeat(_) | Node::Slot(_) => {}
        }
        (None, 0.0)
    }

    fn draw_drag_ghost(&mut self, paint_order: &[usize], text: &mut dyn Measure) {
        let Some(ghost) = self.input.session.drag_ghost else {
            return;
        };
        if ghost.hide_off_surface && !ghost.over_surface {
            return;
        }
        if self.out.hidden_by_host.contains(ghost.source_node) {
            return;
        }
        let Some(src_idx) = self.laid.nodes.iter().position(|n| n.id == ghost.source_node) else {
            return;
        };
        let ghost_opacity = if ghost.ghost_opacity.is_finite() {
            ghost.ghost_opacity.clamp(0.0, 1.0)
        } else {
            DEFAULT_GHOST_OPACITY
        };
        if ghost_opacity == 0.0 {
            return;
        }
        let count = self.laid.nodes.len();
        let mut in_subtree = vec![false; count];
        let mut subtree_order = Vec::new();
        for &idx in paint_order {
            if idx == src_idx || self.laid.nodes[idx].parent.is_some_and(|p| in_subtree[p as usize]) {
                in_subtree[idx] = true;
                subtree_order.push(idx);
            }
        }
        if subtree_order.is_empty() {
            return;
        }

        let src_world = self.world[src_idx];
        let any_transformed = src_world != Affine2D::IDENTITY
            || subtree_order.iter().any(|&idx| self.world[idx] != Affine2D::IDENTITY);

        let (ghost_transform, delta) = if any_transformed {
            if src_world.inverse().is_none() {
                return;
            }
            let src_placed_rect = self.logical(self.laid.nodes[src_idx].rect, self.node_shift[src_idx]);
            let Some(src_aabb) = transform_rect_aabb(src_placed_rect, src_world) else {
                return;
            };
            let desired_x = ghost.cursor_at.0 - ghost.grab_offset.0;
            let desired_y = ghost.cursor_at.1 - ghost.grab_offset.1;
            let dx = desired_x - src_aabb.x;
            let dy = desired_y - src_aabb.y;
            if !dx.is_finite() || !dy.is_finite() {
                return;
            }
            let ghost_matrix = src_world.then(Affine2D::translate(dx, dy));
            if !ghost_matrix.is_finite() || ghost_matrix.inverse().is_none() {
                return;
            }
            (Some(ghost_matrix), (0.0, 0.0))
        } else {
            let src_rect = self.laid.nodes[src_idx].rect;
            let (gx, _) = safe_shift_add((ghost.cursor_at.0 - ghost.grab_offset.0) * self.k, -src_rect.x);
            let (gy, _) = safe_shift_add((ghost.cursor_at.1 - ghost.grab_offset.1) * self.k, -src_rect.y);
            let delta = (
                safe_shift_add(gx, -self.node_shift[src_idx].0).0,
                safe_shift_add(gy, -self.node_shift[src_idx].1).0,
            );
            (None, delta)
        };

        let diag_len = self.out.diagnostics.len();
        self.ghost_mode = true;
        if let Some(matrix) = ghost_transform {
            self.out.ir.push_op(RenderOp::TransformPush { matrix });
        }
        if ghost_opacity < 1.0 {
            self.out.ir.push_op(RenderOp::OpacityPush { alpha: ghost_opacity });
        }
        for &i in &subtree_order {
            self.enter_ghost(i, src_idx, delta, text);
        }
        while let Some(top) = self.stack.pop() {
            self.close_ghost(top);
        }
        if ghost_opacity < 1.0 {
            self.out.ir.push_op(RenderOp::OpacityPop);
        }
        if ghost_transform.is_some() {
            self.out.ir.push_op(RenderOp::TransformPop);
        }
        self.ghost_mode = false;
        self.out.diagnostics.truncate(diag_len);
    }

    fn enter_ghost(&mut self, i: usize, src_idx: usize, delta: (f32, f32), text: &mut dyn Measure) {
        let laid = &self.laid.nodes[i];
        let parent = laid.parent.map(|p| p as usize);
        while let Some(&top) = self.stack.last() {
            if Some(top) == parent {
                break;
            }
            self.stack.pop();
            self.close_ghost(top);
        }
        self.pushed[i] = (false, false, false, false);
        if self.hidden_idx.get(i).copied().unwrap_or(false) {
            self.stack.push(i);
            return;
        }
        let node = self.nodes.get(&laid.id).copied();
        let shift = (
            safe_shift_add(self.node_shift[i].0, delta.0).0,
            safe_shift_add(self.node_shift[i].1, delta.1).0,
        );
        let class_base = node
            .and_then(common)
            .and_then(|c| c.style_class.as_deref())
            .and_then(|name| self.style_map.get(name).copied())
            .and_then(|sc| sc.base.as_ref());
        let parent_opacity = if i == src_idx {
            1.0
        } else {
            parent.map_or(1.0, |p| self.effective_opacity[p])
        };
        let own_opacity =
            self.resolve_node_opacity(&laid.id, node.and_then(common), class_base, None);
        let effective = (parent_opacity * own_opacity).clamp(0.0, 1.0);
        self.effective_opacity[i] = effective;

        let base_inherited = match (i == src_idx, parent, node) {
            (true, _, _)
            | (_, _, Some(Node::Overlay(_) | Node::Button(_) | Node::TextInput(_) | Node::Select(_)))
            | (_, None, _) => None,
            (false, Some(p), _) => self.inherited_text_color[p],
        };
        let node_text_color = self.resolve_node_text_color(&laid.id, base_inherited, class_base, None);
        self.inherited_text_color[i] = node_text_color;

        let rect = self.logical(laid.rect, shift);
        let control = laid.control.map(|c| LaidControl { content: self.logical(c.content, shift) });
        self.stack.push(i);
        let Some(node) = node else { return };

        if effective == 0.0 {
            return;
        }

        let transform_pushed = if i != src_idx
            && let Some(matrix) = self.local_transform[i]
        {
            self.out.ir.push_op(RenderOp::TransformPush { matrix });
            true
        } else {
            false
        };

        let op_pushed = if own_opacity < 1.0 {
            self.out.ir.push_op(RenderOp::OpacityPush { alpha: own_opacity });
            true
        } else {
            false
        };

        let merged = MergedOverride::default();
        let (box_radii, box_border_width) = self.paint(node, rect, control, text, class_base, &merged, node_text_color);
        let ir_clip_pushed = if let (Some(padding), Node::Box(_)) = (laid.clip, node) {
            let clip = self.logical(padding, shift);
            let radii = box_radii.unwrap_or(CornerRadii::ZERO).inset(box_border_width);
            self.out.ir.push_op(RenderOp::ClipPush { rect: clip, radii });
            true
        } else {
            false
        };
        self.pushed[i] = (transform_pushed, op_pushed, false, ir_clip_pushed);
    }

    fn close_ghost(&mut self, i: usize) {
        let (transform_pushed, op_pushed, _, ir_clip_pushed) = self.pushed[i];
        if ir_clip_pushed {
            self.out.ir.push_op(RenderOp::ClipPop);
        }
        if op_pushed {
            self.out.ir.push_op(RenderOp::OpacityPop);
        }
        if transform_pushed {
            self.out.ir.push_op(RenderOp::TransformPop);
        }
    }

    fn draw_tooltip(&mut self, text: &mut dyn Measure) {
        let Some(view) = self.input.session.tooltip else {
            return;
        };
        let anchor_id = match view {
            TooltipView::Text { anchor, .. } | TooltipView::Node { anchor, .. } => anchor,
        };
        let Some(anchor_placed) = self.out.placed.iter().find(|p| p.id == anchor_id) else {
            return;
        };
        if anchor_placed.visible.is_none_or(|v| v.w <= 0.0 || v.h <= 0.0) {
            return;
        }
        let Some(anchor_rect) = transform_rect_aabb(anchor_placed.rect, anchor_placed.local_to_screen) else {
            return;
        };
        let tooltip_anchor_x = self.input.session.tooltip_anchor_x;
        let clamp_pos = |w: f32, h: f32| -> (f32, f32) {
            let pad = 4.0_f32;
            let gap = 6.0_f32;
            let (vw, vh) = self.input.viewport;
            let max_x = (vw - w - pad).max(pad);
            let max_y = (vh - h - pad).max(pad);
            let base_x = if anchor_rect.w > w {
                tooltip_anchor_x
                    .filter(|px| px.is_finite())
                    .map_or(anchor_rect.x, |px| {
                        px.clamp(anchor_rect.x, anchor_rect.x + anchor_rect.w - w)
                    })
            } else {
                anchor_rect.x
            };
            let below_y = anchor_rect.y + anchor_rect.h + gap;
            if below_y + h <= vh - pad {
                return (base_x.clamp(pad, max_x), below_y.clamp(pad, max_y));
            }
            let above_y = anchor_rect.y - gap - h;
            if above_y >= pad {
                return (base_x.clamp(pad, max_x), above_y.clamp(pad, max_y));
            }
            let right_x = anchor_rect.x + anchor_rect.w + gap;
            if right_x >= pad && right_x + w <= vw - pad {
                return (right_x.clamp(pad, max_x), anchor_rect.y.clamp(pad, max_y));
            }
            let left_x = anchor_rect.x - gap - w;
            if left_x >= pad && left_x + w <= vw - pad {
                return (left_x.clamp(pad, max_x), anchor_rect.y.clamp(pad, max_y));
            }
            (base_x.clamp(pad, max_x), above_y.clamp(pad, max_y))
        };

        match view {
            TooltipView::Text { text: tip_text, .. } => {
                if tip_text.is_empty() {
                    return;
                }
                let tip_id = format!("{anchor_id}/__tooltip");
                let pad_x = 6.0_f32;
                let pad_y = 4.0_f32;
                let max_box_w = (self.input.viewport.0 - 8.0).max(1.0);
                let max_text_w = (max_box_w - pad_x * 2.0).max(1.0);
                let bound_text = Bound::Text(tip_text.to_string());
                let leaf = crate::layout::Leaf::Text {
                    node: &tip_id,
                    content: &bound_text,
                    style_token: "thing.tooltip.text",
                    wrap: true,
                    max_lines: None,
                    ellipsis: false,
                    axes: &[],
                    features: &[],
                    spans: std::borrow::Cow::Borrowed(&[][..]),
                };
                let constraint = crate::layout::Constraint {
                    known: [None, None],
                    available: [crate::layout::Avail::Definite(max_text_w), crate::layout::Avail::MaxContent],
                };
                let (raw_w, raw_h) = text.measure(&leaf, constraint);
                let tw = if raw_w.is_finite() && raw_w > 0.0 { raw_w.min(max_text_w) } else { 0.0 };
                let th = if raw_h.is_finite() && raw_h > 0.0 { raw_h } else { 0.0 };
                let w = tw + pad_x * 2.0;
                let h = th + pad_y * 2.0;
                let (x, y) = clamp_pos(w, h);
                let box_rect = Rect { x, y, w, h };
                let radii = CornerRadii::uniform(4.0);
                let bg = self.named(&tip_id, "thing.tooltip.bg");
                let border = self.named(&tip_id, "thing.tooltip.border");
                self.out.ir.push_op(RenderOp::FillRect {
                    rect: box_rect,
                    radii,
                    fill: FillPaint::Solid(bg),
                    shadow: None,
                });
                self.out.ir.push_op(RenderOp::StrokeRect {
                    rect: box_rect,
                    radii,
                    width: 1.0,
                    fill: FillPaint::Solid(border),
                    shadow: None,
                });
                let text_rect = Rect { x: x + pad_x, y: y + pad_y, w: (tw + 0.01).min(max_text_w).max(1.0), h: th };
                self.draw_text(
                    &tip_id,
                    tip_text,
                    "thing.tooltip.text",
                    true,
                    None,
                    false,
                    text_rect,
                    th + 1.0,
                    text,
                    &[],
                    &[],
                    None,
                    false,
                    None,
                );
            }
            TooltipView::Node { node: tip_node, .. } => {
                let owned_laid;
                let tip_laid = if let Some(cached) = self.input.session.tooltip_laid {
                    cached
                } else {
                    let frame = crate::layout::LayoutFrame { viewport: self.input.viewport, scale: self.input.scale };
                    owned_laid = match crate::layout::layout_tooltip(self.tree, tip_node, &frame, text) {
                        Ok(laid) => laid,
                        Err(crate::layout::LayoutError::OutOfRange(diag)) => {
                            self.out.diagnostics.push(diag);
                            return;
                        }
                        Err(crate::layout::LayoutError::Frame(_)) => return,
                    };
                    &owned_laid
                };
                self.out.diagnostics.extend(tip_laid.diagnostics.iter().cloned());
                let Some(first) = tip_laid.nodes.first() else {
                    return;
                };
                let mut min_x = first.rect.x;
                let mut min_y = first.rect.y;
                let mut max_x = first.rect.x + first.rect.w;
                let mut max_y = first.rect.y + first.rect.h;
                for n in &tip_laid.nodes {
                    if n.parent.is_none() {
                        min_x = min_x.min(n.rect.x);
                        min_y = min_y.min(n.rect.y);
                        max_x = max_x.max(n.rect.x + n.rect.w);
                        max_y = max_y.max(n.rect.y + n.rect.h);
                    }
                }
                let x0 = min_x / self.k;
                let y0 = min_y / self.k;
                let w = (max_x - min_x) / self.k;
                let h = (max_y - min_y) / self.k;
                let (x, y) = clamp_pos(w, h);
                let root_shift = ((x - x0) * self.k, (y - y0) * self.k);

                let count = tip_laid.nodes.len();
                let mut ids = HashMap::with_capacity(count);
                for (i, n) in tip_laid.nodes.iter().enumerate() {
                    ids.entry(&n.id).or_insert(i);
                }
                let ir = std::mem::take(&mut self.out.ir);
                let mut sub = Painter {
                    tree: self.tree,
                    laid: tip_laid,
                    input: self.input,
                    nodes: self.nodes,
                    style_map: self.style_map,
                    ids,
                    k: self.k,
                    hidden_idx: vec![false; count],
                    node_shift: vec![(0.0, 0.0); count],
                    inner: vec![(0.0, 0.0); count],
                    world: vec![Affine2D::IDENTITY; count],
                    local_transform: vec![None; count],
                    effective_opacity: vec![1.0; count],
                    inherited_text_color: vec![None; count],
                    pushed: vec![(false, false, false, false); count],
                    stack: Vec::new(),
                    clip_frames: Vec::new(),
                    current_clip_id: None,
                    ghost_mode: false,
                    emit_placed: false,
                    root_shift,
                    out: Rendered {
                        ir,
                        placed: Vec::new(),
                        diagnostics: Vec::new(),
                        hidden_by_host: HashSet::new(),
                        clips: Vec::new(),
                    },
                };
                let paint_order = sub.build_paint_order();
                for &i in &paint_order {
                    sub.enter(i, text);
                }
                while let Some(top) = sub.stack.pop() {
                    sub.close(top);
                }
                self.out.ir = sub.out.ir;
                self.out.diagnostics.extend(sub.out.diagnostics);
            }
        }
    }

    /// Close an open node: its clip, its scrollbars (which the clip does not cut), its opacity push,
    /// and its transform push.
    fn close(&mut self, i: usize) {
        let (transform_pushed, op_pushed, clip_pushed, ir_clip_pushed) = self.pushed[i];
        if clip_pushed {
            if let Some((prev, _, _)) = self.clip_frames.pop() {
                self.current_clip_id = prev;
            }
        }
        if ir_clip_pushed {
            self.out.ir.push_op(RenderOp::ClipPop);
            let laid = self.laid;
            let node = &laid.nodes[i];
            if let (Some(padding), Some(max)) = (node.clip, node.max_scroll) {
                let offset = self.input.scroll.of(node);
                let shift = self.node_shift[i];
                let padding_logical = self.logical(padding, shift);
                let thickness = self.input.theme.scrollbar.max(0.0);
                let geom = scrollbar_geometry(
                    padding_logical,
                    (padding.w, padding.h),
                    max,
                    offset,
                    thickness,
                    self.k,
                );
                let thumb = self.named(&node.id, "thing.scrollbar.thumb");
                let thumb_radii = CornerRadii::uniform(thickness * 0.5);
                if let Some(bar) = geom.vertical
                    && bar.thumb_rect.w > 0.0
                    && bar.thumb_rect.h > 0.0
                {
                    self.out.ir.push_op(RenderOp::FillRect {
                        rect: bar.thumb_rect,
                        radii: thumb_radii,
                        fill: FillPaint::Solid(thumb),
                        shadow: None,
                    });
                }
                if let Some(bar) = geom.horizontal
                    && bar.thumb_rect.w > 0.0
                    && bar.thumb_rect.h > 0.0
                {
                    self.out.ir.push_op(RenderOp::FillRect {
                        rect: bar.thumb_rect,
                        radii: thumb_radii,
                        fill: FillPaint::Solid(thumb),
                        shadow: None,
                    });
                }
            }
        }
        if op_pushed {
            self.out.ir.push_op(RenderOp::OpacityPop);
        }
        if transform_pushed {
            self.out.ir.push_op(RenderOp::TransformPop);
        }
    }
}

fn compute_hidden_by_host(
    laid: &LaidTree,
    nodes: &HashMap<&String, &Node>,
    ids: &HashMap<&String, usize>,
    host_transforms: Option<&HashMap<String, NodeTransformOverride>>,
) -> Vec<bool> {
    let count = laid.nodes.len();
    let mut hidden = vec![false; count];
    let Some(ht) = host_transforms else {
        return hidden;
    };
    if ht.is_empty() {
        return hidden;
    }
    let mut world = vec![Affine2D::IDENTITY; count];
    for (i, laid_node) in laid.nodes.iter().enumerate() {
        let node = nodes.get(&laid_node.id).copied();
        let (parent_world, parent_hidden) = match (laid_node.parent, node) {
            (Some(p), _) => (world[p as usize], hidden[p as usize]),
            (None, Some(Node::Overlay(o))) => match &o.anchor {
                Anchor::Node(anchor) => match ids.get(&anchor.node) {
                    Some(&a) if a < i => (world[a], hidden[a]),
                    _ => (Affine2D::IDENTITY, false),
                },
                Anchor::Viewport => (Affine2D::IDENTITY, false),
            },
            (None, _) => (Affine2D::IDENTITY, false),
        };
        let host_ov = ht.get(&laid_node.id).copied();
        let self_hidden = host_ov.and_then(|ov| ov.visible) == Some(false);
        if parent_hidden || self_hidden {
            hidden[i] = true;
            continue;
        }
        let raw_rot = host_ov.and_then(|ov| ov.rotation_rad).unwrap_or(0.0);
        let (raw_sx, raw_sy) = host_ov.and_then(|ov| ov.scale).unwrap_or((1.0, 1.0));
        let (tx, ty) = host_ov.and_then(|ov| ov.translate).unwrap_or((0.0, 0.0));
        let rot = if raw_rot == 0.0 { 0.0 } else { raw_rot };
        let sx = if raw_sx == 0.0 { 0.0 } else { raw_sx };
        let sy = if raw_sy == 0.0 { 0.0 } else { raw_sy };
        if !rot.is_finite() || !sx.is_finite() || !sy.is_finite() || !tx.is_finite() || !ty.is_finite() {
            hidden[i] = true;
            continue;
        }
        let world_i = if rot != 0.0 || sx != 1.0 || sy != 1.0 {
            let cx = laid_node.rect.x + laid_node.rect.w * 0.5;
            let cy = laid_node.rect.y + laid_node.rect.h * 0.5;
            let local = Affine2D::translate(-cx, -cy)
                .then(Affine2D::scale(sx, sy))
                .then(Affine2D::rotate(rot))
                .then(Affine2D::translate(cx + tx, cy + ty));
            local.then(parent_world)
        } else {
            parent_world
        };
        world[i] = world_i;
        if world_i.inverse().is_none() {
            hidden[i] = true;
        }
    }
    loop {
        let mut changed = false;
        for (i, laid_node) in laid.nodes.iter().enumerate() {
            if hidden[i] {
                continue;
            }
            let parent_hidden = laid_node.parent.is_some_and(|p| hidden[p as usize]);
            let overlay_hidden = laid_node.parent.is_none()
                && matches!(
                    nodes.get(&laid_node.id).copied(),
                    Some(Node::Overlay(o))
                        if matches!(&o.anchor, Anchor::Node(a) if ids.get(&a.node).is_some_and(|&ai| hidden[ai]))
                );
            if parent_hidden || overlay_hidden {
                hidden[i] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    hidden
}

pub(crate) fn compute_hidden_by_host_set(
    laid: &LaidTree,
    tree: &BoundTree,
    host_transforms: Option<&HashMap<String, NodeTransformOverride>>,
) -> HashSet<String> {
    let Some(ht) = host_transforms else {
        return HashSet::new();
    };
    if ht.is_empty() {
        return HashSet::new();
    }
    let nodes = tree.index();
    let mut ids = HashMap::with_capacity(laid.nodes.len());
    for (i, node) in laid.nodes.iter().enumerate() {
        ids.entry(&node.id).or_insert(i);
    }
    let hidden = compute_hidden_by_host(laid, &nodes, &ids, Some(ht));
    laid.nodes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| hidden[i].then(|| n.id.clone()))
        .collect()
}

fn control_ring_radius(node: &Node, rect: Rect) -> CornerRadii {
    match node {
        Node::Button(_) => CornerRadii::uniform(4.0),
        Node::Toggle(_) => CornerRadii::uniform((rect.h * 0.5).min(rect.w * 0.5).max(0.0)),
        _ => CornerRadii::ZERO,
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

fn lower_gradient_kind(
    gradient_kind: &thing_contract::GradientKind,
    box_rect: Rect,
) -> Result<GradientKind, bool> {
    match gradient_kind {
        thing_contract::GradientKind::Linear(l) => {
            let (dsx, dsy, dex, dey) = (l.start_x.get(), l.start_y.get(), l.end_x.get(), l.end_y.get());
            if !dsx.is_finite() || !dsy.is_finite() || !dex.is_finite() || !dey.is_finite() {
                return Err(true);
            }
            let units = l.units.unwrap_or(thing_contract::GradientUnits::ObjectBoundingBox);
            let (sx, sy, ex, ey) = match units {
                thing_contract::GradientUnits::ObjectBoundingBox => (
                    box_rect.x + (dsx as f32) * box_rect.w,
                    box_rect.y + (dsy as f32) * box_rect.h,
                    box_rect.x + (dex as f32) * box_rect.w,
                    box_rect.y + (dey as f32) * box_rect.h,
                ),
                thing_contract::GradientUnits::UserSpace => (dsx as f32, dsy as f32, dex as f32, dey as f32),
            };
            if !sx.is_finite() || !sy.is_finite() || !ex.is_finite() || !ey.is_finite() {
                return Err(true);
            }
            Ok(GradientKind::Linear { start: (sx, sy), end: (ex, ey) })
        }
        thing_contract::GradientKind::Radial(r) => {
            let (dcx, dcy, drad) = (r.cx.get(), r.cy.get(), r.radius.get());
            let raw_rad = drad as f32;
            if !dcx.is_finite() || !dcy.is_finite() || !drad.is_finite() || !raw_rad.is_finite() || raw_rad <= 0.0 {
                return Err(true);
            }
            let units = r.units.unwrap_or(thing_contract::GradientUnits::ObjectBoundingBox);
            let (cx, cy, radius) = match units {
                thing_contract::GradientUnits::ObjectBoundingBox => {
                    let scale = box_rect.w.max(box_rect.h);
                    if !scale.is_finite() || scale <= 0.0 {
                        return Err(false);
                    }
                    (
                        box_rect.x + (dcx as f32) * box_rect.w,
                        box_rect.y + (dcy as f32) * box_rect.h,
                        raw_rad * scale,
                    )
                }
                thing_contract::GradientUnits::UserSpace => (dcx as f32, dcy as f32, raw_rad),
            };
            if !cx.is_finite() || !cy.is_finite() || !radius.is_finite() || radius <= 0.0 {
                return Err(true);
            }
            Ok(GradientKind::Radial { center: (cx, cy), radius })
        }
    }
}

fn validate_gradient_stops(offsets: impl IntoIterator<Item = f64>) -> Option<Vec<f32>> {
    let mut out = Vec::new();
    let mut prev: Option<f32> = None;
    for doff in offsets {
        let off = doff as f32;
        if !doff.is_finite() || !off.is_finite() || !(0.0..=1.0).contains(&off) || prev.is_some_and(|p| off < p) {
            return None;
        }
        prev = Some(off);
        out.push(off);
    }
    (!out.is_empty()).then_some(out)
}

/// Whether `render` will draw a gradient (valid coords, radial scale > 0, non-empty monotonic stops in `[0.0, 1.0]`).
pub(crate) fn gradient_is_valid(
    gradient_kind: &thing_contract::GradientKind,
    box_rect: Rect,
    offsets: impl IntoIterator<Item = f64>,
) -> bool {
    lower_gradient_kind(gradient_kind, box_rect).is_ok() && validate_gradient_stops(offsets).is_some()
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
                    translate: None,
                    z_order: None,
                    drag: None,
                    selected: None,
                    style_class: None,
                },
                content: thing_contract::ValString::Const(thing_contract::ValStringConst { value: "x".into() }),
                style_token: "body".into(),
                wrap: false,
                max_lines: None,
                selectable: false,
                axes: vec![],
                features: vec![],
                palette: None,
                ellipsis: None,
                spans: None,
            }),
            commands: vec![],
            shortcuts: vec![],
            styles: None,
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
