//! Hit-testing: which node a point reaches, read from the geometry render placed and nothing else.
//! The point is in the space `Placed` is in (logical px, or cells), so this file applies no scroll or
//! clip of its own: render already did, and `Placed::visible` is what the user could see. `k` (device px
//! per logical px, from `render::device_scale`) only puts point and edges on the device grid layout laid.
//! Paint order is the only layer order: the last placed node under the point wins, overlays are last,
//! and a modal overlay shuts out everything painted before it.

use std::collections::{HashMap, HashSet};

use thing_contract::{Node, NodeId};

use super::pointer::Press;
use super::session::SessionOverlay;
use crate::bind::{Bound, BoundTree, Field};
use crate::command::Commands;
use crate::layout::{LaidTree, Rect};
use crate::render::{FocusView, Rendered};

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
    pub wants_keyboard: bool,
    pub cursor_shape: CursorShape,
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

/// First laid index reachable under the last modal overlay (`0` when none); `floor.checked_sub(1)`
/// is that overlay root's own index. Pointer hit-testing and keyboard focus share this one floor.
pub(super) fn modal_floor(laid: &LaidTree, index: &HashMap<&NodeId, &Node>) -> usize {
    laid.nodes
        .iter()
        .rposition(|node| node.parent.is_none() && matches!(index.get(&node.id), Some(Node::Overlay(overlay)) if overlay.modal))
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
        .find(|(i, placed)| !ignored(*i) && !transparent(*i) && placed.visible.is_some_and(|seen| covers(seen, point, k)));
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
pub(crate) fn hints(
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
        || focus.is_some_and(|fv| fv.visible || matches!(index.get(fv.node).copied(), Some(Node::TextInput(_))));

    let (wants_pointer, cursor_shape) = if let Some(press) = press {
        let cursor = match press {
            Press::Select { .. } => CursorShape::Text,
            Press::Drag { .. } | Press::SessionRow(_) => CursorShape::Pointer,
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
                    let mut wants = false;
                    let mut cur = Some(i);
                    while let Some(idx) = cur {
                        if idx < floor {
                            break;
                        }
                        let laid_node = &laid.nodes[idx];
                        let scrollable = laid_node.max_scroll.is_some_and(|m| m.0 > 0.0 || m.1 > 0.0);
                        let node_wants = index.get(&laid_node.id).copied().is_some_and(|node| {
                            control_of(node).is_some()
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
                        });
                        if scrollable || node_wants {
                            wants = true;
                            break;
                        }
                        cur = laid_node.parent.map(|p| p as usize);
                    }
                    let cursor = nearest_control(laid, &index, i)
                        .map_or(CursorShape::Default, |t| control_cursor(t.control, &t.node, tree, surface, commands));
                    (wants, cursor)
                }
            },
        }
    };

    HostHints { wants_pointer, wants_keyboard, cursor_shape }
}
