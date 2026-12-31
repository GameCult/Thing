//! Hit-testing: which node a point reaches, read from the geometry render placed and nothing else.
//! The point is in the space `Placed` is in (logical px, or cells), so this file applies no scroll or
//! clip of its own: render already did, and `Placed::visible` is what the user could see. `k` (device px
//! per logical px, from `render::device_scale`) only puts point and edges on the device grid layout laid.
//! Paint order is the only layer order: the last placed node under the point wins, overlays are last,
//! and a modal overlay shuts out everything painted before it.

use std::collections::{HashMap, HashSet};

use thing_contract::{CommandId, CommandRef, HitMode, Node, NodeId, PointerHitTarget, WheelUnit};

use super::event::PointerButton;
use super::pointer::{Press, can_scroll_axis};
use super::session::SessionOverlay;
use crate::bind::{Bound, BoundTree, Field, common};
use crate::command::{Commands, compute_local_coords, node_on_pointer, node_on_wheel};
use crate::layout::{LaidNode, LaidTree, Metrics, Rect};
use crate::render::{FocusView, Rendered, ScrollOffsets};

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
}

/// What a press can activate: a control, or a modal's scrim (its dismissal).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Control {
    Button,
    Toggle,
    Slider,
    Select,
    TextInput,
    Scrim,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Target {
    pub(super) node: NodeId,
    pub(super) control: Control,
}

/// What a `PointerDown` reaches: either a semantic control/scrim (Primary only) or an
/// interactive `on_pointer` node (Primary, Middle, or Secondary).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum DownHit {
    Control(Target),
    Pointer { node: NodeId, command: CommandId },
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

/// Scrolled logical `Placed::rect` for laid node `node`, if rendered.
pub(super) fn placed_rect(rendered: &Rendered, node: &NodeId) -> Option<Rect> {
    rendered.placed.iter().find(|placed| &placed.id == node).map(|placed| placed.rect)
}

/// Whether `idx` or any ancestor in `laid` sets `HitMode::Ignore`. Non-overridable pointer-only
/// cascade: a child cannot re-enable pointer hits beneath an ignored ancestor.
pub(super) fn in_ignored_subtree(laid: &LaidTree, index: &HashMap<&NodeId, &Node>, idx: usize) -> bool {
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

/// Unified visual/interactive surface-claim predicate shared by `reach()`, `pointer_hit()`, and
/// idle `HostHints::wants_pointer` / `HostHints::over_surface`.
fn node_claims_surface(laid_node: &LaidNode, node: &Node, k: f32) -> bool {
    if laid_node.max_scroll.is_some_and(|m| m.0 > 0.0 || m.1 > 0.0) {
        return true;
    }
    if common(node).is_some_and(|c| c.hit_mode == HitMode::DropTarget) {
        return true;
    }
    control_of(node).is_some()
        || node_on_pointer(node).is_some()
        || node_on_wheel(node).is_some()
        || match node {
            Node::Box(b) => {
                b.paint.background.is_some()
                    || b.paint.border.as_ref().and_then(|border| crate::render::border_stroke(border, k)).is_some()
            }
            Node::Image(_) | Node::Plot(_) | Node::Embed(_) | Node::Use(_) => true,
            Node::Path(p) => p.fill.is_some() || p.stroke.is_some(),
            Node::Text(t) => t.selectable,
            _ => false,
        }
}

/// Whether `start` or any ancestor down to `floor` satisfies `node_claims_surface`.
fn in_claimed_ancestor_chain(
    laid: &LaidTree,
    index: &HashMap<&NodeId, &Node>,
    start: usize,
    floor: usize,
    k: f32,
) -> bool {
    let mut cur = Some(start);
    while let Some(idx) = cur {
        if idx < floor {
            break;
        }
        let Some(laid_node) = laid.nodes.get(idx) else {
            break;
        };
        if index.get(&laid_node.id).copied().is_some_and(|node| node_claims_surface(laid_node, node, k)) {
            return true;
        }
        cur = laid_node.parent.map(|p| p as usize);
    }
    false
}

/// First laid index reachable under the last modal overlay (`0` when none); `floor.checked_sub(1)`
/// is that overlay root's own index. Pointer hit-testing and keyboard focus share this one floor.
/// Skips any modal overlay whose `hit_mode == HitMode::Ignore` (defense-in-depth alongside resolve).
pub(super) fn modal_floor(laid: &LaidTree, index: &HashMap<&NodeId, &Node>) -> usize {
    laid.nodes
        .iter()
        .rposition(|node| {
            node.parent.is_none()
                && matches!(
                    index.get(&node.id),
                    Some(Node::Overlay(overlay)) if overlay.modal && overlay.common.hit_mode != HitMode::Ignore
                )
        })
        .map_or(0, |m| m + 1)
}

pub(super) fn reach(
    rendered: &Rendered,
    laid: &LaidTree,
    index: &HashMap<&NodeId, &Node>,
    ignore: Option<&HashSet<&NodeId>>,
    point: (f32, f32),
    k: f32,
) -> Option<Reach> {
    let floor = modal_floor(laid, index);
    let modal = floor.checked_sub(1);
    // A non-modal overlay's root is only where its content is anchored: it is the viewport or the
    // anchor's rect, not something drawn, so a press that misses the content goes on through it.
    let transparent = |i: usize| laid.nodes[i].parent.is_none() && matches!(index.get(&laid.nodes[i].id), Some(Node::Overlay(_)));
    let ignored = |i: usize| ignore.is_some_and(|set| set.contains(&laid.nodes[i].id));
    let top = rendered
        .placed
        .iter()
        .enumerate()
        .skip(floor)
        .rev()
        .find(|(i, placed)| {
            !ignored(*i)
                && !transparent(*i)
                && placed.visible.is_some_and(|seen| covers(seen, point, k))
                && !in_ignored_subtree(laid, index, *i)
                && in_claimed_ancestor_chain(laid, index, *i, floor, k)
        });
    match (top, modal) {
        (Some((i, _)), _) => Some(Reach::Node(i)),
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

fn nearest_control(laid: &LaidTree, index: &HashMap<&NodeId, &Node>, start: usize) -> Option<Target> {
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
pub(super) fn target(
    rendered: &Rendered,
    laid: &LaidTree,
    index: &HashMap<&NodeId, &Node>,
    ignore: Option<&HashSet<&NodeId>>,
    point: (f32, f32),
    k: f32,
) -> Option<Target> {
    match reach(rendered, laid, index, ignore, point, k)? {
        Reach::Scrim(m) => Some(Target { node: laid.nodes[m].id.clone(), control: Control::Scrim }),
        Reach::Node(i) => nearest_control(laid, index, i),
    }
}

/// Resolve a `PointerDown` at `point` for `button`, respecting `modal_floor` and `Control::Scrim`.
/// - `Primary`: stops at the nearest `Control` OR `on_pointer` node (inner `Button` beats enclosing
///   `Box.on_pointer`); hits `Control::Scrim` outside a modal.
/// - `Middle` / `Secondary`: skips non-handling `Control`s (never skipping `Control::Scrim` or
///   crossing `modal_floor`) to reach the nearest `on_pointer` node.
pub(super) fn resolve_down_hit(
    rendered: &Rendered,
    laid: &LaidTree,
    index: &HashMap<&NodeId, &Node>,
    ignore: Option<&HashSet<&NodeId>>,
    point: (f32, f32),
    button: PointerButton,
    k: f32,
) -> Option<DownHit> {
    let floor = modal_floor(laid, index);
    match reach(rendered, laid, index, ignore, point, k)? {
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
                    if button == PointerButton::Primary
                        && let Some(control) = control_of(node)
                    {
                        return Some(DownHit::Control(Target { node: laid_node.id.clone(), control }));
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

fn is_enabled_control(tree: &BoundTree, id: &NodeId, node: &Node) -> bool {
    match node {
        Node::Button(_) => tree.value(id, Field::Enabled) != Some(&Bound::Bool(false)),
        Node::Toggle(_) | Node::Slider(_) | Node::Select(_) | Node::TextInput(_) => true,
        _ => false,
    }
}

/// Single unified surface-presence and drop-target hit query at logical coordinates `at`.
/// Returns `(over_surface, target)`.
pub(crate) fn pointer_hit(
    rendered: &Rendered,
    laid: &LaidTree,
    tree: &BoundTree,
    k: f32,
    at: (f32, f32),
    session: Option<&SessionOverlay>,
) -> (bool, Option<PointerHitTarget>) {
    if !at.0.is_finite() || !at.1.is_finite() {
        return (false, None);
    }
    let index = tree.index();
    let session_ids = tree.session_ids();
    if session.is_some()
        && !session_ids.is_empty()
        && let Some(Reach::Node(i)) = reach(rendered, laid, &index, None, at, k)
        && session_ids.contains(&laid.nodes[i].id)
    {
        return (true, None);
    }
    let floor = modal_floor(laid, &index);
    match reach(rendered, laid, &index, Some(&session_ids), at, k) {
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
                            let rect = placed_rect(rendered, &laid_node.id)?;
                            let (x, y, local_x, local_y, width, height) = compute_local_coords(at, rect);
                            PointerHitTarget::new(
                                located.declared,
                                located.items,
                                x,
                                y,
                                local_x,
                                local_y,
                                width,
                                height,
                            )
                            .ok()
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
    k: f32,
    at: (f32, f32),
    button: PointerButton,
    session: Option<&SessionOverlay>,
    confirming: bool,
) -> bool {
    if confirming || session.is_some() {
        return false;
    }
    let index = tree.index();
    let ignored = tree.session_ids();
    matches!(
        resolve_down_hit(rendered, laid, &index, Some(&ignored), at, button, k),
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
    scroll: &ScrollOffsets,
    metrics: Metrics,
    k: f32,
    line: f32,
    at: (f32, f32),
    delta_x: f64,
    delta_y: f64,
    unit: WheelUnit,
    target_laid_node: &NodeId,
    session: Option<&SessionOverlay>,
) -> bool {
    let index = tree.index();
    let floor = modal_floor(laid, &index);
    let ignored = session.is_none().then(|| tree.session_ids());
    let Some(Reach::Node(start)) = reach(rendered, laid, &index, ignored.as_ref(), at, k) else {
        return false;
    };
    if let Some(session) = session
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
            return &laid_node.id == target_laid_node;
        }
        if can_scroll_axis(laid, scroll, idx, delta_x, delta_y, unit, metrics, k, line) {
            return false;
        }
        cur = laid_node.parent.map(|parent| parent as usize);
    }
    false
}

fn nearest_cursor(
    laid: &LaidTree,
    index: &HashMap<&NodeId, &Node>,
    start: usize,
    floor: usize,
    tree: &BoundTree,
    surface: &str,
    commands: &Commands,
) -> CursorShape {
    let mut at = Some(start);
    while let Some(idx) = at {
        if idx < floor {
            break;
        }
        let Some(laid_node) = laid.nodes.get(idx) else {
            break;
        };
        if let Some(node) = index.get(&laid_node.id).copied() {
            if let Some(control) = control_of(node) {
                return control_cursor(control, &laid_node.id, tree, surface, commands);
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
    index: &HashMap<&NodeId, &Node>,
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
        if let Some(node) = index.get(&laid_node.id).copied() {
            if node_on_pointer(node).is_some() {
                has_pointer = true;
            }
            if node_on_wheel(node).is_some() {
                has_wheel = true;
            }
            if has_pointer && has_wheel {
                break;
            }
        }
        cur = laid_node.parent.map(|parent| parent as usize);
    }
    (has_pointer, has_wheel)
}

fn control_cursor(control: Control, node: &NodeId, tree: &BoundTree, surface: &str, commands: &Commands) -> CursorShape {
    match control {
        Control::TextInput => CursorShape::Text,
        Control::Button => {
            let enabled = tree.value(node, Field::Enabled) != Some(&Bound::Bool(false));
            if enabled && !commands.busy(surface, node) {
                CursorShape::Pointer
            } else {
                CursorShape::Default
            }
        }
        Control::Toggle | Control::Slider | Control::Select => {
            if !commands.busy(surface, node) {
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
    k: f32,
    point: Option<(f32, f32)>,
    press: Option<&Press>,
    session: Option<&SessionOverlay>,
    focus: Option<FocusView<'_>>,
    surface: &str,
    commands: &Commands,
) -> HostHints {
    let index = tree.index();
    let floor = modal_floor(laid, &index);
    let wants_keyboard = session.is_some()
        || floor > 0
        || !tree.resolved().document().shortcuts.is_empty()
        || focus.is_some_and(|fv| fv.visible || matches!(index.get(fv.node).copied(), Some(Node::TextInput(_))));

    let (point_has_pointer_handler, point_has_wheel) = if session.is_none() {
        match point.and_then(|at| reach(rendered, laid, &index, Some(&tree.session_ids()), at, k)) {
            Some(Reach::Node(i)) => ancestor_interactive_handlers(laid, &index, i, floor),
            _ => (false, false),
        }
    } else {
        (false, false)
    };

    let wants_wheel = point_has_wheel;
    let wants_pointer_handler = matches!(press, Some(Press::Pointer { .. })) || point_has_pointer_handler;

    let over_surface = point.is_some_and(|pt| pointer_hit(rendered, laid, tree, k, pt, session).0);

    let (wants_pointer, cursor_shape) = if let Some(press) = press {
        let cursor = match press {
            Press::Select { .. } => CursorShape::Text,
            Press::Drag { .. } | Press::SessionRow(_) | Press::Pointer { .. } => CursorShape::Pointer,
            Press::Target(t) => control_cursor(t.control, &t.node, tree, surface, commands),
        };
        (true, cursor)
    } else if let Some(session) = session {
        let cursor = match point.and_then(|at| reach(rendered, laid, &index, None, at, k)) {
            Some(Reach::Node(i)) if session.contains(laid, i) && session.row_index(laid, i).is_some() => CursorShape::Pointer,
            _ => CursorShape::Default,
        };
        (true, cursor)
    } else {
        match point {
            None => (floor > 0, CursorShape::Default),
            Some(at) => match reach(rendered, laid, &index, Some(&tree.session_ids()), at, k) {
                None => (false, CursorShape::Default),
                Some(Reach::Scrim(_)) => (true, CursorShape::Default),
                Some(Reach::Node(i)) => {
                    let cursor = nearest_cursor(laid, &index, i, floor, tree, surface, commands);
                    (true, cursor)
                }
            },
        }
    };

    HostHints { wants_pointer, wants_wheel, wants_pointer_handler, wants_keyboard, cursor_shape, over_surface }
}
