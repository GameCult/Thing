//! Hit-testing: which node a point reaches, read from the geometry render placed and nothing else.
//! The point is in the space `Placed` is in (logical px, or cells), so this file applies no scroll or
//! clip of its own: render already did, and `Placed::visible` is what the user could see. `k` (device px
//! per logical px, from `render::device_scale`) only puts point and edges on the device grid layout laid.
//! Paint order is the only layer order: the last placed node under the point wins, overlays are last,
//! and a modal overlay shuts out everything painted before it.

use std::collections::{HashMap, HashSet};

use thing_contract::{CommandRef, CursorIcon, HitMode, Node, PointerHitTarget, WheelUnit};

use super::event::PointerButton;
use super::pointer::{Press, can_scroll_axis};
use super::session::SessionOverlay;
use crate::bind::{Bound, BoundTree, Field, ResolvedColor, common, tooltip_node};
use crate::command::{Commands, compute_local_coords, fin, node_on_pointer, node_on_wheel};
use crate::layout::{LaidNode, LaidTree, Rect};
use crate::render::{FocusView, Placed, Rendered, ScrollOffsets, TooltipView, build_style_map, resolve_node_style};
use crate::theme::Theme;

/// The pointer cursor shape core asks the host to display.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CursorShape {
    #[default]
    Default = 0,
    Pointer = 1,
    Text = 2,
    EwResize = 3,
    NsResize = 4,
    Grab = 5,
    Grabbing = 6,
    Move = 7,
    NotAllowed = 8,
    Crosshair = 9,
    NeswResize = 10,
    NwseResize = 11,
}

impl From<CursorIcon> for CursorShape {
    fn from(icon: CursorIcon) -> Self {
        match icon {
            CursorIcon::Default => Self::Default,
            CursorIcon::Pointer => Self::Pointer,
            CursorIcon::Text => Self::Text,
            CursorIcon::EwResize => Self::EwResize,
            CursorIcon::NsResize => Self::NsResize,
            CursorIcon::Grab => Self::Grab,
            CursorIcon::Grabbing => Self::Grabbing,
            CursorIcon::Move => Self::Move,
            CursorIcon::NotAllowed => Self::NotAllowed,
            CursorIcon::Crosshair => Self::Crosshair,
            CursorIcon::NeswResize => Self::NeswResize,
            CursorIcon::NwseResize => Self::NwseResize,
        }
    }
}

/// Host input-routing and cursor hints derived from the last drawn frame and live input state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostHints {
    pub wants_pointer: bool,
    pub wants_wheel: bool,
    pub wants_pointer_handler: bool,
    pub wants_keyboard: bool,
    pub cursor_shape: CursorShape,
    pub over_surface: bool,
    pub dragging: bool,
    pub drag_over_surface: bool,
}

/// What a press can activate: a control, or a modal's scrim (its dismissal).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Control {
    Button,
    Toggle,
    Slider,
    Select,
    TextInput,
    Scrim,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) node: String,
    pub(crate) control: Control,
}

/// What a `PointerDown` reaches: either a semantic control/scrim (Primary only), a client-owned
/// `DragConfig` source (Primary only), a selectable `TextNode` (Primary only), or an interactive
/// `on_pointer` node (Primary, Middle, or Secondary).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DownHit {
    Control(Target),
    Drag { node: String, button_target: Option<Target> },
    TextSelect { node: String },
    Pointer { node: String, command: String },
}

/// Where a point lands before any node is asked what it takes: the topmost node under it, or the
/// modal overlay (by laid index) when the point reaches nothing inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reach {
    Node(usize),
    Scrim(usize),
}

/// A coordinate on the device grid, held to 1/1024 px. Layout lays whole device pixels, render divides
/// them by the scale, and a pointer is that logical coordinate again: `k` times it is the device pixel
/// only up to the rounding error of dividing and multiplying back, which at a fractional scale is enough to
/// put the first pixel past an edge inside it. The grid is coarser than that error and finer than any
/// pixel, so an edge and a pointer that mean the same device position compare equal.
fn on_device(logical: f32, k: f32) -> f32 {
    const GRID: f32 = 1024.0;
    (logical * k * GRID).round() / GRID
}

/// Half-open on the device grid: a node's right and bottom edges belong to its neighbour.
fn covers(rect: Rect, (x, y): (f32, f32), k: f32) -> bool {
    let (x, y) = (on_device(x, k), on_device(y, k));
    x >= on_device(rect.x, k) && x < on_device(rect.x + rect.w, k) && y >= on_device(rect.y, k) && y < on_device(rect.y + rect.h, k)
}

/// Scrolled logical `Placed` for laid node `node`, if rendered.
pub(super) fn placed_for<'a>(rendered: &'a Rendered, node: &str) -> Option<&'a Placed> {
    rendered.placed.iter().find(|placed| placed.id == node)
}

/// Invert a screen-space logical point into `node`'s local logical space via `Placed::screen_to_local`.
pub(super) fn to_local(rendered: &Rendered, node: &str, screen_pt: (f32, f32)) -> Option<(Rect, (f32, f32))> {
    let placed = placed_for(rendered, node)?;
    let local_pt = placed.screen_to_local?.transform_point(screen_pt);
    (local_pt.0.is_finite() && local_pt.1.is_finite()).then_some((placed.rect, local_pt))
}

/// Exact affine hit-test against `placed`: requires non-empty `visible`, inverse-mapped hit inside
/// `placed.rect`, and inverse-mapped containment in every enclosing `PlacedClip` in `rendered.clips`.
pub(super) fn covers_placed(rendered: &Rendered, placed: &Placed, point: (f32, f32), k: f32) -> bool {
    if placed.visible.is_none() {
        return false;
    }
    let Some(inv_local) = placed.screen_to_local else {
        return false;
    };
    let local_pt = inv_local.transform_point(point);
    if !local_pt.0.is_finite() || !local_pt.1.is_finite() || !covers(placed.rect, local_pt, k) {
        return false;
    }
    let mut cur_clip = placed.clip_id;
    while let Some(cid) = cur_clip {
        let Some(clip) = rendered.clips.get(cid) else {
            return false;
        };
        let Some(inv_clip) = clip.screen_to_clip else {
            return false;
        };
        let clip_pt = inv_clip.transform_point(point);
        if !clip_pt.0.is_finite() || !clip_pt.1.is_finite() || !covers(clip.rect, clip_pt, k) {
            return false;
        }
        cur_clip = clip.parent;
    }
    true
}

/// Whether `idx` or any ancestor in `laid` sets `HitMode::Ignore`. Non-overridable pointer-only
/// cascade: a child cannot re-enable pointer hits beneath an ignored ancestor.
pub(super) fn in_ignored_subtree(laid: &LaidTree, index: &HashMap<&String, &Node>, idx: usize) -> bool {
    let mut cur = Some(idx);
    while let Some(i) = cur {
        let Some(laid_node) = laid.nodes.get(i) else {
            break;
        };
        if index.get(&laid_node.id).copied().and_then(common).is_some_and(|c| c.hit_mode == HitMode::Ignore) {
            return true;
        }
        cur = laid_node.parent.map(|p| p as usize);
    }
    false
}

fn color_val_is_visible(
    tree: &BoundTree,
    theme: &Theme,
    node_id: &str,
    color: &thing_contract::ColorVal,
) -> bool {
    match tree.resolve_color(node_id, color) {
        Ok(ResolvedColor::Rgba(rgba)) => rgba.a.get() > 0,
        Ok(ResolvedColor::Absent) => false,
        Ok(ResolvedColor::Error) => true,
        Err(token) => theme.color(token).map_or(true, |c| c.a.get() > 0),
    }
}

fn color_ref_is_visible(theme: &Theme, color: &thing_contract::ColorRef) -> bool {
    theme.resolve(color).map_or(true, |c| c.a.get() > 0)
}

fn fill_is_visible(
    tree: &BoundTree,
    theme: &Theme,
    node_id: &str,
    box_rect: Rect,
    fill: &thing_contract::FillPaint,
) -> bool {
    match fill {
        thing_contract::FillPaint::Solid(solid) => color_val_is_visible(tree, theme, node_id, &solid.color),
        thing_contract::FillPaint::Gradient(grad) => {
            crate::render::gradient_is_valid(
                &grad.gradient_kind,
                box_rect,
                grad.stops.iter().map(|s| s.offset.get()),
            ) && grad.stops.iter().any(|stop| color_val_is_visible(tree, theme, node_id, &stop.color))
        }
    }
}

fn static_fill_is_visible(theme: &Theme, box_rect: Rect, fill: &thing_contract::StaticFillPaint) -> bool {
    match fill {
        thing_contract::StaticFillPaint::Solid(solid) => color_ref_is_visible(theme, &solid.color),
        thing_contract::StaticFillPaint::Gradient(grad) => {
            crate::render::gradient_is_valid(
                &grad.gradient_kind,
                box_rect,
                grad.stops.iter().map(|s| s.offset.get()),
            ) && grad.stops.iter().any(|stop| color_ref_is_visible(theme, &stop.color))
        }
    }
}

fn fill_paint_is_valid(fill: &thing_contract::FillPaint, path_box: Rect) -> bool {
    match fill {
        thing_contract::FillPaint::Solid(_) => true,
        thing_contract::FillPaint::Gradient(grad) => crate::render::gradient_is_valid(
            &grad.gradient_kind,
            path_box,
            grad.stops.iter().map(|s| s.offset.get()),
        ),
    }
}

fn static_fill_paint_is_valid(fill: &thing_contract::StaticFillPaint, path_box: Rect) -> bool {
    match fill {
        thing_contract::StaticFillPaint::Solid(_) => true,
        thing_contract::StaticFillPaint::Gradient(grad) => crate::render::gradient_is_valid(
            &grad.gradient_kind,
            path_box,
            grad.stops.iter().map(|s| s.offset.get()),
        ),
    }
}

fn fill_or_class_valid(
    inline: Option<&thing_contract::FillPaint>,
    class_fallback: Option<&thing_contract::StaticFillPaint>,
    path_box: Rect,
) -> bool {
    match inline {
        Some(fill) => fill_paint_is_valid(fill, path_box),
        None => class_fallback.is_none_or(|fill| static_fill_paint_is_valid(fill, path_box)),
    }
}

fn path_op_is_pre_expanded(op: &thing_contract::PathOp) -> bool {
    match op {
        thing_contract::PathOp::Line(l) => l.cap != thing_contract::StrokeCap::Round,
        thing_contract::PathOp::Arc(_) => true,
        thing_contract::PathOp::Rect(r) => r.stroke_width.is_some(),
        thing_contract::PathOp::Circle(c) => c.stroke_width.is_some(),
        thing_contract::PathOp::RoundedRect(rr) => rr.stroke_width.is_some(),
        _ => false,
    }
}

fn fill_or_class_visible(
    tree: &BoundTree,
    theme: &Theme,
    node_id: &str,
    box_rect: Rect,
    inline: Option<&thing_contract::FillPaint>,
    class_fallback: Option<&thing_contract::StaticFillPaint>,
) -> bool {
    match inline {
        Some(fill) => fill_is_visible(tree, theme, node_id, box_rect, fill),
        None => class_fallback.is_some_and(|fill| static_fill_is_visible(theme, box_rect, fill)),
    }
}

fn border_is_visible(
    tree: &BoundTree,
    theme: &Theme,
    node_id: &str,
    box_rect: Rect,
    border: Option<&thing_contract::Border>,
    class_base: Option<&thing_contract::StyleOverride>,
    k: f32,
) -> bool {
    match border.and_then(|b| crate::render::border_stroke(tree, node_id, b, k)) {
        Some((fill, _)) => fill_is_visible(tree, theme, node_id, box_rect, fill),
        None => class_base.and_then(|cb| cb.border.as_ref()).is_some_and(|sb| {
            let w = sb.width.get();
            let width = w as f32;
            w.is_finite()
                && width.is_finite()
                && width > 0.0
                && width * k <= crate::layout::MAX_DEVICE
                && static_fill_is_visible(theme, box_rect, &sb.fill)
        }),
    }
}

/// Unified visual/interactive surface-claim predicate shared by `reach()`, `pointer_hit()`, and
/// idle `HostHints::wants_pointer` / `HostHints::over_surface`.
pub(super) fn node_claims_surface(
    tree: &BoundTree,
    theme: &Theme,
    style_map: &HashMap<&str, &thing_contract::StyleClass>,
    laid_node: &LaidNode,
    box_rect: Rect,
    node: &Node,
    k: f32,
) -> bool {
    if laid_node.max_scroll.is_some_and(|m| m.0 > 0.0 || m.1 > 0.0) {
        return true;
    }
    let class_base = common(node)
        .and_then(|c| c.style_class.as_deref())
        .and_then(|name| style_map.get(name))
        .and_then(|sc| sc.base.as_ref());
    if common(node).is_some_and(|c| {
        c.hit_mode == HitMode::DropTarget
            || c.tooltip.is_some()
            || c.drag.is_some()
            || c.cursor != CursorIcon::Default
    }) || class_base.is_some_and(|cb| cb.cursor.is_some_and(|cur| cur != CursorIcon::Default))
        || tooltip_node(node).is_some()
    {
        return true;
    }
    control_of(node).is_some()
        || node_on_pointer(node).is_some()
        || node_on_wheel(node).is_some()
        || match node {
            Node::Box(b) => {
                let bg_visible = fill_or_class_visible(
                    tree,
                    theme,
                    &laid_node.id,
                    box_rect,
                    b.paint.background.as_ref(),
                    class_base.and_then(|cb| cb.background.as_ref()),
                );
                bg_visible || border_is_visible(tree, theme, &laid_node.id, box_rect, b.paint.border.as_ref(), class_base, k)
            }
            Node::Image(_) | Node::Plot(_) | Node::Embed(_) | Node::Use(_) => true,
            Node::Path(p) => {
                let path_box = Rect {
                    x: 0.0,
                    y: 0.0,
                    w: (p.width.get() as f32).max(0.0),
                    h: (p.height.get() as f32).max(0.0),
                };
                if let Some(s) = p.stroke.as_ref() {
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
                        return false;
                    }
                    if !fill_or_class_valid(
                        p.stroke_paint.as_ref(),
                        class_base.and_then(|cb| cb.path_stroke_paint.as_ref()),
                        path_box,
                    ) {
                        return false;
                    }
                }
                if !fill_or_class_valid(
                    p.fill.as_ref(),
                    class_base.and_then(|cb| cb.path_fill.as_ref()),
                    path_box,
                ) {
                    return false;
                }
                let fill_visible = fill_or_class_visible(
                    tree,
                    theme,
                    &laid_node.id,
                    path_box,
                    p.fill.as_ref(),
                    class_base.and_then(|cb| cb.path_fill.as_ref()),
                );
                let stroke_visible = p.stroke.is_some()
                    && fill_or_class_visible(
                        tree,
                        theme,
                        &laid_node.id,
                        path_box,
                        p.stroke_paint.as_ref(),
                        class_base.and_then(|cb| cb.path_stroke_paint.as_ref()),
                    );
                if p.stroke.is_some() && !p.ops.is_empty() && p.ops.iter().all(path_op_is_pre_expanded) {
                    let has_stroke_paint = p.stroke_paint.is_some()
                        || class_base.is_some_and(|cb| cb.path_stroke_paint.is_some());
                    if has_stroke_paint {
                        stroke_visible
                    } else {
                        fill_visible
                    }
                } else {
                    fill_visible || stroke_visible
                }
            }
            Node::Text(t) => t.selectable,
            _ => false,
        }
}

/// First laid index reachable under the last visible modal overlay (`0` when none); `floor.checked_sub(1)`
/// is that overlay root's own index. Pointer hit-testing and keyboard focus share this one floor.
/// Skips any modal overlay whose `hit_mode == HitMode::Ignore` or that is hidden by `host_transforms`.
pub(crate) fn modal_floor(
    laid: &LaidTree,
    index: &HashMap<&String, &Node>,
    hidden_by_host: &HashSet<String>,
) -> usize {
    laid.nodes
        .iter()
        .rposition(|node| {
            node.parent.is_none()
                && !hidden_by_host.contains(&node.id)
                && matches!(
                    index.get(&node.id),
                    Some(Node::Overlay(overlay)) if overlay.modal && overlay.common.hit_mode != HitMode::Ignore
                )
        })
        .map_or(0, |m| m + 1)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn reach(
    rendered: &Rendered,
    laid: &LaidTree,
    tree: &BoundTree,
    theme: &Theme,
    index: &HashMap<&String, &Node>,
    ignore: Option<&HashSet<&String>>,
    point: (f32, f32),
    k: f32,
) -> Option<Reach> {
    if !point.0.is_finite() || !point.1.is_finite() {
        return None;
    }
    let floor = modal_floor(laid, index, &rendered.hidden_by_host);
    let modal = floor.checked_sub(1);
    // A non-modal overlay's root is only where its content is anchored: it is the viewport or the
    // anchor's rect, not something drawn, so a press that misses the content goes on through it.
    let transparent = |i: usize| laid.nodes[i].parent.is_none() && matches!(index.get(&laid.nodes[i].id), Some(Node::Overlay(_)));
    let ignored = |i: usize| ignore.is_some_and(|set| set.contains(&laid.nodes[i].id));
    let style_map = crate::render::build_style_map(tree.resolved().document().styles.as_deref());
    let top = rendered
        .placed
        .iter()
        .rev()
        .find(|placed| {
            let i = placed.laid_index;
            i >= floor
                && !ignored(i)
                && !transparent(i)
                && !rendered.hidden_by_host.contains(&placed.id)
                && covers_placed(rendered, placed, point, k)
                && !in_ignored_subtree(laid, index, i)
                && index.get(&laid.nodes[i].id).copied().is_some_and(|node| node_claims_surface(tree, theme, &style_map, &laid.nodes[i], placed.rect, node, k))
        });
    match (top, modal) {
        (Some(placed), _) => Some(Reach::Node(placed.laid_index)),
        (None, Some(m)) => Some(Reach::Scrim(m)),
        (None, None) => None,
    }
}

pub(super) fn control_of(node: &Node) -> Option<Control> {
    match node {
        Node::Button(_) => Some(Control::Button),
        Node::Toggle(_) => Some(Control::Toggle),
        Node::Slider(_) => Some(Control::Slider),
        Node::Select(_) => Some(Control::Select),
        Node::TextInput(_) => Some(Control::TextInput),
        _ => None,
    }
}

fn nearest_control(laid: &LaidTree, index: &HashMap<&String, &Node>, start: usize) -> Option<Target> {
    let mut at = Some(start);
    while let Some(i) = at {
        let laid_node = laid.nodes.get(i)?;
        if let Some(control) = index.get(&laid_node.id).copied().and_then(control_of) {
            return Some(Target { node: laid_node.id.clone(), control });
        }
        at = laid_node.parent.map(|parent| parent as usize);
    }
    None
}

/// The node `point` activates: the nearest activatable node at or above the topmost one under it
/// (a Button's label hits the Button), or a modal's scrim. A point on a Box, on text outside a
/// control or on a non-modal overlay's root targets nothing.
#[allow(clippy::too_many_arguments)]
pub(super) fn target(
    rendered: &Rendered,
    laid: &LaidTree,
    tree: &BoundTree,
    theme: &Theme,
    index: &HashMap<&String, &Node>,
    ignore: Option<&HashSet<&String>>,
    point: (f32, f32),
    k: f32,
) -> Option<Target> {
    match reach(rendered, laid, tree, theme, index, ignore, point, k)? {
        Reach::Scrim(m) => Some(Target { node: laid.nodes[m].id.clone(), control: Control::Scrim }),
        Reach::Node(i) => nearest_control(laid, index, i),
    }
}

fn has_ancestor_control(
    laid: &LaidTree,
    index: &HashMap<&String, &Node>,
    start: usize,
    floor: usize,
) -> bool {
    let mut cur = laid.nodes.get(start).and_then(|n| n.parent).map(|p| p as usize);
    while let Some(idx) = cur {
        if idx < floor {
            break;
        }
        let Some(laid_node) = laid.nodes.get(idx) else {
            break;
        };
        if index.get(&laid_node.id).copied().and_then(control_of).is_some() {
            return true;
        }
        cur = laid_node.parent.map(|p| p as usize);
    }
    false
}

/// Resolve a `PointerDown` at `point` for `button`, respecting `modal_floor` and `Control::Scrim`.
/// - `Primary`: stops at the nearest `Control` OR `on_pointer` node (inner `Button` beats enclosing
///   `Box.on_pointer`); hits `Control::Scrim` outside a modal.
/// - `Middle` / `Secondary`: skips non-handling `Control`s (never skipping `Control::Scrim` or
///   crossing `modal_floor`) to reach the nearest `on_pointer` node.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_down_hit(
    rendered: &Rendered,
    laid: &LaidTree,
    tree: &BoundTree,
    theme: &Theme,
    index: &HashMap<&String, &Node>,
    ignore: Option<&HashSet<&String>>,
    point: (f32, f32),
    button: PointerButton,
    k: f32,
    commands: Option<(&Commands, &str)>,
) -> Option<DownHit> {
    let floor = modal_floor(laid, index, &rendered.hidden_by_host);
    match reach(rendered, laid, tree, theme, index, ignore, point, k)? {
        Reach::Scrim(m) => match button {
            PointerButton::Primary => Some(DownHit::Control(Target { node: laid.nodes[m].id.clone(), control: Control::Scrim })),
            PointerButton::Middle | PointerButton::Secondary => None,
        },
        Reach::Node(i) => {
            let mut cur = Some(i);
            while let Some(idx) = cur {
                if idx < floor {
                    break;
                }
                let laid_node = laid.nodes.get(idx)?;
                if let Some(node) = index.get(&laid_node.id).copied() {
                    if button == PointerButton::Primary {
                        if common(node).is_some_and(|c| c.drag.is_some()) {
                            let is_button = control_of(node) == Some(Control::Button);
                            if is_button
                                && (!is_enabled_control(tree, &laid_node.id, node)
                                    || commands.is_some_and(|(cmds, surf)| cmds.busy(surf, &laid_node.id)))
                            {
                                return Some(DownHit::Control(Target {
                                    node: laid_node.id.clone(),
                                    control: Control::Button,
                                }));
                            }
                            let button_target =
                                is_button.then(|| Target { node: laid_node.id.clone(), control: Control::Button });
                            return Some(DownHit::Drag { node: laid_node.id.clone(), button_target });
                        }
                        if idx == i
                            && matches!(node, Node::Text(t) if t.selectable)
                            && !has_ancestor_control(laid, index, idx, floor)
                        {
                            return Some(DownHit::TextSelect { node: laid_node.id.clone() });
                        }
                        if let Some(control) = control_of(node) {
                            return Some(DownHit::Control(Target { node: laid_node.id.clone(), control }));
                        }
                    }
                    if let Some(CommandRef::Id(cmd)) = node_on_pointer(node) {
                        return Some(DownHit::Pointer { node: laid_node.id.clone(), command: cmd.id.clone() });
                    }
                }
                cur = laid_node.parent.map(|parent| parent as usize);
            }
            None
        }
    }
}

pub(crate) fn is_enabled(tree: &BoundTree, id: &str) -> bool {
    tree.value(id, Field::Enabled) != Some(&Bound::Bool(false))
}

fn is_enabled_control(tree: &BoundTree, id: &str, node: &Node) -> bool {
    control_of(node).is_some() && is_enabled(tree, id)
}

/// Single unified surface-presence and drop-target hit query at logical coordinates `at`.
pub(crate) fn session_visible(session: Option<&SessionOverlay>, rendered: &Rendered) -> bool {
    session.is_some_and(|s| {
        !rendered.hidden_by_host.contains(&s.owner)
            && !rendered.hidden_by_host.contains(&s.overlay_id())
    })
}

/// Returns `(over_surface, target)`.
pub(crate) fn pointer_hit(
    rendered: &Rendered,
    laid: &LaidTree,
    tree: &BoundTree,
    theme: &Theme,
    k: f32,
    at: (f32, f32),
    session: Option<&SessionOverlay>,
) -> (bool, Option<PointerHitTarget>) {
    if !at.0.is_finite() || !at.1.is_finite() {
        return (false, None);
    }
    let index = tree.index();
    let session_ids = tree.session_ids();
    if session_visible(session, rendered)
        && !session_ids.is_empty()
        && let Some(Reach::Node(i)) = reach(rendered, laid, tree, theme, &index, None, at, k)
        && session_ids.contains(&laid.nodes[i].id)
    {
        return (true, None);
    }
    let floor = modal_floor(laid, &index, &rendered.hidden_by_host);
    match reach(rendered, laid, tree, theme, &index, Some(&session_ids), at, k) {
        None => (false, None),
        Some(Reach::Scrim(_)) => (true, None),
        Some(Reach::Node(i)) => {
            let mut cur = Some(i);
            while let Some(idx) = cur {
                if idx < floor {
                    break;
                }
                let Some(laid_node) = laid.nodes.get(idx) else {
                    break;
                };
                if let Some(node) = index.get(&laid_node.id).copied() {
                    let is_target = node_on_pointer(node).is_some()
                        || common(node).is_some_and(|c| c.hit_mode == HitMode::DropTarget)
                        || is_enabled_control(tree, &laid_node.id, node);
                    if is_target {
                        let target = tree.locate(&laid_node.id).and_then(|located| {
                            let (rect, local_at) = to_local(rendered, &laid_node.id, at)?;
                            let (x, y, local_x, local_y, width, height) = compute_local_coords(local_at, rect);
                            Some(PointerHitTarget {
                                node: located.declared,
                                items: located.items,
                                x: fin(x),
                                y: fin(y),
                                local_x: fin(local_x),
                                local_y: fin(local_y),
                                width: fin(width),
                                height: fin(height),
                            })
                        });
                        return (true, target);
                    }
                }
                cur = laid_node.parent.map(|p| p as usize);
            }
            (true, None)
        }
    }
}

/// Whether `PointerDown(at, button)` would enter `Press::Pointer` (not a `Control`, `Scrim`,
/// `SessionOverlay`, or blocked by `confirming`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn would_start_pointer_press(
    rendered: &Rendered,
    laid: &LaidTree,
    tree: &BoundTree,
    theme: &Theme,
    k: f32,
    at: (f32, f32),
    button: PointerButton,
    session: Option<&SessionOverlay>,
    confirming: bool,
) -> bool {
    if confirming || session_visible(session, rendered) {
        return false;
    }
    let index = tree.index();
    let ignored = tree.session_ids();
    matches!(
        resolve_down_hit(rendered, laid, tree, theme, &index, Some(&ignored), at, button, k, None),
        Some(DownHit::Pointer { .. })
    )
}

/// Verify that `target_laid_node` is still the live `on_wheel` target at `at` against the freshly
/// drawn frame, re-running `reach` (`Placed::visible` + `modal_floor` + `covers(..., k)`) and
/// walking ancestors identically to immediate `Wheel` (stopping at nearest `on_wheel`, an inner
/// `Overflow::Scroll` with remaining travel on the wheel's axis, or `modal_floor`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn wheel_hits_node(
    rendered: &Rendered,
    laid: &LaidTree,
    tree: &BoundTree,
    theme: &Theme,
    scroll: &ScrollOffsets,
    k: f32,
    line: f32,
    at: (f32, f32),
    delta_x: f64,
    delta_y: f64,
    unit: WheelUnit,
    target_laid_node: &str,
    session: Option<&SessionOverlay>,
) -> bool {
    let index = tree.index();
    let floor = modal_floor(laid, &index, &rendered.hidden_by_host);
    let session_vis = session_visible(session, rendered);
    let ignored = (!session_vis).then(|| tree.session_ids());
    let Some(Reach::Node(start)) = reach(rendered, laid, tree, theme, &index, ignored.as_ref(), at, k) else {
        return false;
    };
    if session_vis
        && let Some(session) = session
        && !session.contains(laid, start)
    {
        return false;
    }
    let mut cur = Some(start);
    while let Some(idx) = cur {
        if idx < floor {
            break;
        }
        let Some(laid_node) = laid.nodes.get(idx) else {
            break;
        };
        if let Some(node) = index.get(&laid_node.id).copied()
            && matches!(node_on_wheel(node), Some(CommandRef::Id(_)))
        {
            return laid_node.id == target_laid_node;
        }
        if can_scroll_axis(laid, scroll, idx, delta_x, delta_y, unit, k, line) {
            return false;
        }
        cur = laid_node.parent.map(|parent| parent as usize);
    }
    false
}

/// Whether a wheel event at logical coordinates `(x, y)` with delta `(dx, dy)` would be consumed
/// by Thing: true when an open `SessionOverlay` covers `(x, y)`, when any ancestor at or above
/// `modal_floor` declares `on_wheel`, or when any scrollable ancestor has remaining scroll travel
/// in the wheel delta direction (`dy < 0` up / `dy > 0` down, `dx < 0` left / `dx > 0` right).
#[allow(clippy::too_many_arguments)]
pub(crate) fn wants_wheel_delta(
    rendered: &Rendered,
    laid: &LaidTree,
    tree: &BoundTree,
    theme: &Theme,
    scroll: &ScrollOffsets,
    k: f32,
    at: (f32, f32),
    dx: f32,
    dy: f32,
    session: Option<&SessionOverlay>,
) -> bool {
    if !at.0.is_finite()
        || !at.1.is_finite()
        || !dx.is_finite()
        || !dy.is_finite()
        || (dx == 0.0 && dy == 0.0)
    {
        return false;
    }
    let index = tree.index();
    let floor = modal_floor(laid, &index, &rendered.hidden_by_host);
    if session_visible(session, rendered) {
        let Some(session) = session else {
            unreachable!();
        };
        return matches!(
            reach(rendered, laid, tree, theme, &index, None, at, k),
            Some(Reach::Node(i)) if session.contains(laid, i)
        );
    }
    let Some(Reach::Node(start)) = reach(rendered, laid, tree, theme, &index, Some(&tree.session_ids()), at, k) else {
        return false;
    };
    let mut cur = Some(start);
    while let Some(idx) = cur {
        if idx < floor {
            break;
        }
        let Some(laid_node) = laid.nodes.get(idx) else {
            break;
        };
        if let Some(node) = index.get(&laid_node.id).copied()
            && matches!(node_on_wheel(node), Some(CommandRef::Id(_)))
        {
            return true;
        }
        if let Some(max) = laid_node.max_scroll {
            let cur_scroll = scroll.of(laid_node);
            let can_x = (dx < 0.0 && cur_scroll.0 > 0.5)
                || (dx > 0.0 && max.0.is_finite() && cur_scroll.0 + 0.5 < max.0);
            let can_y = (dy < 0.0 && cur_scroll.1 > 0.5)
                || (dy > 0.0 && max.1.is_finite() && cur_scroll.1 + 0.5 < max.1);
            if can_x || can_y {
                return true;
            }
        }
        cur = laid_node.parent.map(|parent| parent as usize);
    }
    false
}

/// Resolve the active tooltip payload (`TooltipView::Node` taking precedence over plain `TooltipView::Text`)
/// for a laid node id, returning `None` when neither a visible `tooltip_node` nor a non-empty `tooltip` is present.
pub(crate) fn tooltip_view_for_node<'a>(tree: &'a BoundTree, node: &'a Node, node_id: &str) -> Option<TooltipView<'a>> {
    let c = common(node)?;
    if let Some(tip) = tooltip_node(node) {
        let hidden = common(tip).is_some_and(|tc| tree.value(&tc.id, Field::Visible) == Some(&Bound::Bool(false)));
        if !hidden {
            return Some(TooltipView::Node { anchor: c.id.as_str(), node: tip });
        }
    }
    c.tooltip.as_ref()?;
    match tree.value(node_id, Field::Tooltip) {
        Some(Bound::Text(s)) if !s.is_empty() => Some(TooltipView::Text { anchor: c.id.as_str(), text: s.as_str() }),
        _ => None,
    }
}

pub(crate) fn tooltip_view_for<'a>(tree: &'a BoundTree, node_id: &str) -> Option<TooltipView<'a>> {
    let key = node_id.to_string();
    let node = tree.index().get(&key).copied()?;
    tooltip_view_for_node(tree, node, node_id)
}

/// Collect the hovered ancestor chain, active `:drag_over` `DropTarget` chain, and nearest
/// non-empty tooltipped ancestor node ID at logical point `at` (stopped at `modal_floor`,
/// skipping `HitMode::Ignore` subtrees).
#[allow(clippy::too_many_arguments)]
pub(super) fn hover_state_at(
    rendered: &Rendered,
    laid: &LaidTree,
    tree: &BoundTree,
    theme: &Theme,
    k: f32,
    at: (f32, f32),
    session: Option<&SessionOverlay>,
    want_drag_over: bool,
) -> (Vec<String>, Vec<String>, Option<String>) {
    let index = tree.index();
    let floor = modal_floor(laid, &index, &rendered.hidden_by_host);
    let ignored = (!session_visible(session, rendered)).then(|| tree.session_ids());
    let Some(Reach::Node(start)) = reach(rendered, laid, tree, theme, &index, ignored.as_ref(), at, k) else {
        return (Vec::new(), Vec::new(), None);
    };
    let mut hovered = Vec::new();
    let mut drag_over = Vec::new();
    let mut found_tooltip = None;
    let mut cur = Some(start);
    while let Some(idx) = cur {
        if idx < floor {
            break;
        }
        let Some(laid_node) = laid.nodes.get(idx) else {
            break;
        };
        hovered.push(laid_node.id.clone());
        if let Some(node) = index.get(&laid_node.id).copied()
            && let Some(c) = common(node)
        {
            if want_drag_over && c.hit_mode == HitMode::DropTarget {
                drag_over.push(laid_node.id.clone());
            }
            if found_tooltip.is_none() && tooltip_view_for_node(tree, node, &laid_node.id).is_some() {
                found_tooltip = Some(laid_node.id.clone());
            }
        }
        cur = laid_node.parent.map(|p| p as usize);
    }
    (hovered, drag_over, found_tooltip)
}

#[allow(clippy::too_many_arguments)]
fn nearest_cursor(
    laid: &LaidTree,
    index: &HashMap<&String, &Node>,
    style_map: &HashMap<&str, &thing_contract::StyleClass>,
    start: usize,
    floor: usize,
    tree: &BoundTree,
    surface: &str,
    commands: &Commands,
    hovered: &[String],
    drag_over: &[String],
    dragging: Option<&str>,
    pressed: Option<&str>,
    focus: Option<FocusView<'_>>,
    hover_probe: bool,
) -> CursorShape {
    let mut at = Some(start);
    while let Some(idx) = at {
        if idx < floor {
            break;
        }
        let Some(laid_node) = laid.nodes.get(idx) else {
            break;
        };
        let id = &laid_node.id;
        if let Some(node) = index.get(id).copied() {
            if let Some(c) = common(node) {
                let is_disabled = !is_enabled(tree, id) || commands.busy(surface, id);
                let (class_base, merged) = resolve_node_style(
                    style_map,
                    id,
                    Some(c),
                    tree,
                    focus,
                    hovered,
                    drag_over,
                    dragging,
                    pressed,
                    hover_probe,
                    commands.busy(surface, id),
                );
                if is_disabled {
                    return merged.cursor.map_or(CursorShape::Default, CursorShape::from);
                }
                if let Some(icon) = merged.cursor {
                    return CursorShape::from(icon);
                }
                if c.cursor != CursorIcon::Default {
                    return CursorShape::from(c.cursor);
                }
                if let Some(icon) = class_base.and_then(|cb| cb.cursor) {
                    return CursorShape::from(icon);
                }
            }
            if let Some(control) = control_of(node) {
                return control_cursor(control, id, tree, surface, commands);
            }
            if matches!(node, Node::Text(t) if t.selectable && t.common.drag.is_none())
                && !has_ancestor_control(laid, index, idx, floor)
            {
                return CursorShape::Text;
            }
            if node_on_pointer(node).is_some() {
                return CursorShape::Pointer;
            }
        }
        at = laid_node.parent.map(|parent| parent as usize);
    }
    CursorShape::Default
}

fn ancestor_interactive_handlers(
    laid: &LaidTree,
    index: &HashMap<&String, &Node>,
    start: usize,
    floor: usize,
) -> (bool, bool) {
    let mut has_pointer = false;
    let mut has_wheel = false;
    let mut cur = Some(start);
    while let Some(idx) = cur {
        if idx < floor {
            break;
        }
        let Some(laid_node) = laid.nodes.get(idx) else {
            break;
        };
        if laid_node.max_scroll.is_some_and(|m| (m.0.is_finite() && m.0 > 0.0) || (m.1.is_finite() && m.1 > 0.0)) {
            has_wheel = true;
        }
        if let Some(node) = index.get(&laid_node.id).copied() {
            if node_on_pointer(node).is_some() {
                has_pointer = true;
            }
            if node_on_wheel(node).is_some() {
                has_wheel = true;
            }
        }
        if has_pointer && has_wheel {
            break;
        }
        cur = laid_node.parent.map(|parent| parent as usize);
    }
    (has_pointer, has_wheel)
}

pub(crate) struct ScrollbarHit {
    pub(super) node: String,
    pub(super) bar: crate::render::ScrollbarBar,
    pub(super) on_thumb: bool,
}

pub(super) fn scrollbar_bar_for_node(
    rendered: &Rendered,
    laid: &LaidTree,
    idx: usize,
    scroll: &ScrollOffsets,
    scrollbar_thickness: f32,
    k: f32,
    vertical: bool,
) -> Option<crate::render::ScrollbarBar> {
    let laid_node = laid.nodes.get(idx)?;
    let (Some(padding), Some(max)) = (laid_node.clip, laid_node.max_scroll) else {
        return None;
    };
    let placed = rendered.placed.iter().find(|p| p.laid_index == idx)?;
    let padding_logical = Rect {
        x: placed.rect.x + (padding.x - laid_node.rect.x) / k,
        y: placed.rect.y + (padding.y - laid_node.rect.y) / k,
        w: padding.w / k,
        h: padding.h / k,
    };
    let geom = crate::render::scrollbar_geometry(
        padding_logical,
        (padding.w, padding.h),
        max,
        scroll.of(laid_node),
        scrollbar_thickness,
        k,
    );
    if vertical { geom.vertical } else { geom.horizontal }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn scrollbar_hit_at(
    rendered: &Rendered,
    laid: &LaidTree,
    tree: &BoundTree,
    theme: &Theme,
    scroll: &ScrollOffsets,
    scrollbar_thickness: f32,
    k: f32,
    point: (f32, f32),
    session: Option<&SessionOverlay>,
) -> Option<ScrollbarHit> {
    if !point.0.is_finite() || !point.1.is_finite() || !scrollbar_thickness.is_finite() || scrollbar_thickness <= 0.0 {
        return None;
    }
    let index = tree.index();
    let floor = modal_floor(laid, &index, &rendered.hidden_by_host);
    let session_vis = session_visible(session, rendered);
    let ignored = (!session_vis).then(|| tree.session_ids());
    let start = match reach(rendered, laid, tree, theme, &index, ignored.as_ref(), point, k)? {
        Reach::Node(i) => i,
        Reach::Scrim(_) => return None,
    };
    if session_vis
        && let Some(session) = session
        && !session.contains(laid, start)
    {
        return None;
    }
    let mut cur = Some(start);
    while let Some(idx) = cur {
        if idx < floor {
            break;
        }
        let Some(laid_node) = laid.nodes.get(idx) else {
            break;
        };
        if let (Some(padding), Some(max)) = (laid_node.clip, laid_node.max_scroll)
            && ((max.0.is_finite() && max.0 > 0.0) || (max.1.is_finite() && max.1 > 0.0))
            && let Some(placed) = rendered.placed.iter().find(|p| p.laid_index == idx)
            && covers_placed(rendered, placed, point, k)
            && let Some(inv_local) = placed.screen_to_local
        {
            let local_pt = inv_local.transform_point(point);
            if !local_pt.0.is_finite() || !local_pt.1.is_finite() {
                cur = laid_node.parent.map(|p| p as usize);
                continue;
            }
            let padding_logical = Rect {
                x: placed.rect.x + (padding.x - laid_node.rect.x) / k,
                y: placed.rect.y + (padding.y - laid_node.rect.y) / k,
                w: padding.w / k,
                h: padding.h / k,
            };
            let geom = crate::render::scrollbar_geometry(
                padding_logical,
                (padding.w, padding.h),
                max,
                scroll.of(laid_node),
                scrollbar_thickness,
                k,
            );
            for bar in [geom.horizontal, geom.vertical].into_iter().flatten() {
                if covers(bar.track_rect, local_pt, k) {
                    let on_thumb = covers(bar.thumb_rect, local_pt, k);
                    return Some(ScrollbarHit {
                        node: laid_node.id.clone(),
                        bar,
                        on_thumb,
                    });
                }
            }
        }
        cur = laid_node.parent.map(|p| p as usize);
    }
    None
}

fn control_cursor(control: Control, node: &str, tree: &BoundTree, surface: &str, commands: &Commands) -> CursorShape {
    match control {
        Control::TextInput => {
            if is_enabled(tree, node) {
                CursorShape::Text
            } else {
                CursorShape::Default
            }
        }
        Control::Button | Control::Toggle | Control::Slider | Control::Select => {
            if is_enabled(tree, node) && !commands.busy(surface, node) {
                CursorShape::Pointer
            } else {
                CursorShape::Default
            }
        }
        Control::Scrim => CursorShape::Default,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn hints(
    rendered: &Rendered,
    laid: &LaidTree,
    tree: &BoundTree,
    theme: &Theme,
    k: f32,
    point: Option<(f32, f32)>,
    press: Option<&Press>,
    session: Option<&SessionOverlay>,
    focus: Option<FocusView<'_>>,
    surface: &str,
    commands: &Commands,
    hovered: &[String],
    drag_over: &[String],
    hover_probe: bool,
) -> HostHints {
    let index = tree.index();
    let style_map = build_style_map(tree.resolved().document().styles.as_deref());
    let floor = modal_floor(laid, &index, &rendered.hidden_by_host);
    let session_visible = session_visible(session, rendered);
    let wants_keyboard = session_visible
        || floor > 0
        || focus.is_some_and(|fv| {
            !rendered.hidden_by_host.contains(fv.node)
                && (fv.visible || matches!(index.get(fv.node).copied(), Some(Node::TextInput(_))))
        });

    let (point_has_pointer_handler, point_has_wheel) = if session_visible {
        let Some(session) = session else {
            unreachable!();
        };
        let hits_session = point.is_some_and(|at| {
            matches!(reach(rendered, laid, tree, theme, &index, None, at, k), Some(Reach::Node(i)) if session.contains(laid, i))
        });
        (false, hits_session)
    } else {
        match point.and_then(|at| reach(rendered, laid, tree, theme, &index, Some(&tree.session_ids()), at, k)) {
            Some(Reach::Node(i)) => ancestor_interactive_handlers(laid, &index, i, floor),
            _ => (false, false),
        }
    };

    let wants_wheel = point_has_wheel;
    let wants_pointer_handler = matches!(press, Some(Press::Pointer { .. })) || point_has_pointer_handler;

    let over_surface = point.is_some_and(|pt| pointer_hit(rendered, laid, tree, theme, k, pt, session).0);
    let dragging_node = press.and_then(|p| match p {
        Press::ItemDrag { source_node, .. } => Some(source_node.as_str()),
        _ => None,
    });
    let dragging = dragging_node.is_some();
    let drag_over_surface = dragging && over_surface;

    let pressed_node = press.and_then(|p| match p {
        Press::Target(t) => Some(t.node.as_str()),
        Press::PendingDrag { source_node, .. } => Some(source_node.as_str()),
        Press::Drag { node, .. }
        | Press::Select { node, .. }
        | Press::StaticTextSelect { node, .. }
        | Press::Pointer { node, .. }
        | Press::Scrollbar { node, .. } => Some(node.as_str()),
        Press::SessionRow(row) => Some(row.as_str()),
        Press::ItemDrag { .. } => None,
    });

    let drop_cursor_at = |point: Option<(f32, f32)>| {
        point.and_then(|at| {
            let Reach::Node(i) = reach(rendered, laid, tree, theme, &index, Some(&tree.session_ids()), at, k)? else {
                return None;
            };
            let mut cur = Some(i);
            while let Some(idx) = cur {
                if idx < floor {
                    break;
                }
                let laid_node = laid.nodes.get(idx)?;
                let id = &laid_node.id;
                if drag_over.iter().any(|d| d == id)
                    && let Some(c) = index.get(id).copied().and_then(common)
                    && c.hit_mode == HitMode::DropTarget
                {
                    let is_disabled = !is_enabled(tree, id) || commands.busy(surface, id);
                    if !is_disabled {
                        let (_, merged) = resolve_node_style(
                            &style_map,
                            id,
                            Some(c),
                            tree,
                            focus,
                            hovered,
                            drag_over,
                            dragging_node,
                            pressed_node,
                            hover_probe,
                            commands.busy(surface, id),
                        );
                        if let Some(icon) = merged.cursor {
                            return Some(CursorShape::from(icon));
                        }
                    }
                }
                cur = laid_node.parent.map(|p| p as usize);
            }
            None
        })
    };

    let (wants_pointer, cursor_shape) = if let Some(press) = press {
        let cursor = match press {
            Press::Target(t) if t.control == Control::Scrim => CursorShape::Default,
            Press::SessionRow(_) => CursorShape::Pointer,
            Press::Target(t) => {
                if let Some(pos) = laid.nodes.iter().position(|n| n.id == t.node).filter(|&pos| pos >= floor) {
                    nearest_cursor(laid, &index, &style_map, pos, floor, tree, surface, commands, hovered, drag_over, dragging_node, pressed_node, focus, false)
                } else {
                    control_cursor(t.control, &t.node, tree, surface, commands)
                }
            }
            Press::PendingDrag { source_node, button_target, .. } => {
                if let Some(pos) = laid.nodes.iter().position(|n| &n.id == source_node).filter(|&pos| pos >= floor) {
                    nearest_cursor(laid, &index, &style_map, pos, floor, tree, surface, commands, hovered, drag_over, dragging_node, pressed_node, focus, false)
                } else if let Some(t) = button_target {
                    control_cursor(t.control, &t.node, tree, surface, commands)
                } else {
                    CursorShape::Default
                }
            }
            Press::ItemDrag { source_node, .. } => {
                if let Some(cursor) = drop_cursor_at(point) {
                    cursor
                } else if let Some(pos) = laid.nodes.iter().position(|n| &n.id == source_node).filter(|&pos| pos >= floor) {
                    nearest_cursor(laid, &index, &style_map, pos, floor, tree, surface, commands, hovered, drag_over, dragging_node, pressed_node, focus, false)
                } else {
                    CursorShape::Grabbing
                }
            }
            Press::Select { node, .. } | Press::StaticTextSelect { node, .. } => {
                if let Some(pos) = laid.nodes.iter().position(|n| &n.id == node).filter(|&pos| pos >= floor) {
                    nearest_cursor(laid, &index, &style_map, pos, floor, tree, surface, commands, hovered, drag_over, dragging_node, pressed_node, focus, false)
                } else {
                    CursorShape::Text
                }
            }
            Press::Drag { node, .. } => {
                if let Some(pos) = laid.nodes.iter().position(|n| &n.id == node).filter(|&pos| pos >= floor) {
                    nearest_cursor(laid, &index, &style_map, pos, floor, tree, surface, commands, hovered, drag_over, dragging_node, pressed_node, focus, false)
                } else {
                    CursorShape::Pointer
                }
            }
            Press::Pointer { node, .. } => {
                if let Some(cursor) = drop_cursor_at(point) {
                    cursor
                } else if let Some(pos) = laid.nodes.iter().position(|n| &n.id == node).filter(|&pos| pos >= floor) {
                    nearest_cursor(laid, &index, &style_map, pos, floor, tree, surface, commands, hovered, drag_over, dragging_node, pressed_node, focus, false)
                } else {
                    CursorShape::Pointer
                }
            }
            Press::Scrollbar { .. } => CursorShape::Default,
        };
        (true, cursor)
    } else if session_visible {
        let Some(session) = session else {
            unreachable!();
        };
        let cursor = match point.and_then(|at| reach(rendered, laid, tree, theme, &index, None, at, k)) {
            Some(Reach::Node(i)) if session.contains(laid, i) && session.row_index(laid, i).is_some() => CursorShape::Pointer,
            _ => CursorShape::Default,
        };
        (true, cursor)
    } else {
        match point {
            None => (floor > 0, CursorShape::Default),
            Some(at) => match reach(rendered, laid, tree, theme, &index, Some(&tree.session_ids()), at, k) {
                None => (false, CursorShape::Default),
                Some(Reach::Scrim(_)) => (true, CursorShape::Default),
                Some(Reach::Node(i)) => {
                    let cursor = nearest_cursor(
                        laid,
                        &index,
                        &style_map,
                        i,
                        floor,
                        tree,
                        surface,
                        commands,
                        hovered,
                        drag_over,
                        dragging_node,
                        pressed_node,
                        focus,
                        hover_probe,
                    );
                    (true, cursor)
                }
            },
        }
    };

    HostHints {
        wants_pointer,
        wants_wheel,
        wants_pointer_handler,
        wants_keyboard,
        cursor_shape,
        over_surface,
        dragging,
        drag_over_surface,
    }
}
