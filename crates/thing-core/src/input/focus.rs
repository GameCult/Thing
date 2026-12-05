//! Keyboard focus: which laid node holds focus, whether its ring shows, and the scoped Tab order.
//! Every focus change passes through `Focus::set`. Focus is keyed by laid `NodeId`, never stored on
//! a node, and cleared on surface switch.

use std::collections::HashMap;

use thing_contract::{Node, NodeId};

use super::hit::{self, Control};
use crate::bind::{Bound, BoundTree, Field};
use crate::layout::LaidTree;
use crate::render::{FocusView, ScrollOffsets, clamp};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Focus {
    node: Option<NodeId>,
    visible: bool,
    window: bool,
    opener: Option<NodeId>,
    order: Vec<NodeId>,
    /// Active overlay trap root from the previous reconcile (`None` when the whole surface is in scope).
    trap: Option<NodeId>,
    /// True after a keyboard or reconcile move until the next `reconcile` brings it into view.
    reveal: bool,
}

impl Default for Focus {
    fn default() -> Self {
        Self {
            node: None,
            visible: false,
            window: true,
            opener: None,
            order: Vec::new(),
            trap: None,
            reveal: false,
        }
    }
}

impl Focus {
    pub(crate) fn clear(&mut self) {
        self.node = None;
        self.visible = false;
        self.opener = None;
        self.order.clear();
        self.trap = None;
        self.reveal = false;
    }

    pub(crate) fn set_window(&mut self, window: bool) {
        self.window = window;
    }

    pub(super) fn node(&self) -> Option<&NodeId> {
        self.node.as_ref()
    }

    #[cfg(test)]
    pub(super) fn order(&self) -> &[NodeId] {
        &self.order
    }

    pub(crate) fn view(&self) -> Option<FocusView<'_>> {
        self.node.as_ref().map(|node| FocusView { node, visible: self.visible && self.window })
    }

    /// The one setter every focus change passes through (pointer down, Tab, reconcile).
    pub(crate) fn set(&mut self, node: Option<NodeId>, visible: bool) {
        self.reveal = visible && node.is_some();
        self.node = node;
        self.visible = visible;
    }

    /// Move focus one stop forward or backward in the current traversal order, wrapping at the ends.
    pub(super) fn step(&mut self, backward: bool, laid: &LaidTree) {
        if self.order.is_empty() {
            self.set(None, false);
            return;
        }
        let len = self.order.len();
        let next = match self.node.as_ref().and_then(|id| self.order.iter().position(|stop| stop == id)) {
            Some(pos) => {
                let idx = if backward { (pos + len - 1) % len } else { (pos + 1) % len };
                self.order[idx].clone()
            }
            None => {
                // Focused id is absent or a Button disabled after last draw: step from its laid position.
                let laid_pos = self.node.as_ref().and_then(|id| laid.nodes.iter().position(|n| &n.id == id));
                match laid_pos {
                    Some(k) if !backward => self
                        .order
                        .iter()
                        .find(|id| laid.nodes.iter().position(|n| &n.id == *id).is_some_and(|p| p > k))
                        .unwrap_or(&self.order[0])
                        .clone(),
                    Some(k) => self
                        .order
                        .iter()
                        .rev()
                        .find(|id| laid.nodes.iter().position(|n| &n.id == *id).is_some_and(|p| p < k))
                        .unwrap_or(&self.order[len - 1])
                        .clone(),
                    None if backward => self.order[len - 1].clone(),
                    None => self.order[0].clone(),
                }
            }
        };
        self.set(Some(next), true);
    }

    /// Reconcile focus after layout and before render: rebuild the scoped traversal order, handle
    /// trap entry/exit, fall back if the focused id vanished, and reveal the focused rect.
    pub(crate) fn reconcile(&mut self, tree: &BoundTree, laid: &LaidTree, scroll: &mut ScrollOffsets) {
        let index = tree.index();
        let floor = hit::modal_floor(laid, &index);
        let trap = floor.checked_sub(1).map(|m| laid.nodes[m].id.clone());
        let order = compute_order(tree, laid, &index, floor);
        let prev_order = std::mem::replace(&mut self.order, order);

        let in_scope = |id: &NodeId| laid.nodes[floor..].iter().any(|n| &n.id == id);

        if trap.is_some() && trap != self.trap {
            if self.node.as_ref().is_none_or(|id| !in_scope(id)) {
                self.opener = self.node.take();
                let first = self.order.first().cloned();
                let show = first.is_some();
                self.set(first, show);
            }
        } else if trap.is_none() && self.trap.is_some()
            && let Some(op) = self.opener.take()
            && in_scope(&op)
        {
            self.set(Some(op), true);
        }
        self.trap = trap;

        if let Some(current) = self.node.as_ref()
            && !in_scope(current)
        {
            let fallback = prev_order.iter().position(|id| id == current).and_then(|pos| {
                prev_order[..pos]
                    .iter()
                    .rev()
                    .chain(prev_order[pos + 1..].iter())
                    .find(|id| self.order.contains(id))
                    .cloned()
            });
            let show = fallback.is_some();
            self.set(fallback, show);
        }

        if std::mem::take(&mut self.reveal)
            && let Some(id) = &self.node
        {
            reveal_node(laid, floor, id, scroll);
        }
    }
}

fn compute_order(tree: &BoundTree, laid: &LaidTree, index: &HashMap<&NodeId, &Node>, floor: usize) -> Vec<NodeId> {
    let mut has_focusable = vec![false; laid.nodes.len()];
    let mut stops = Vec::new();
    for i in (floor..laid.nodes.len()).rev() {
        let laid_node = &laid.nodes[i];
        let is_control = index
            .get(&laid_node.id)
            .copied()
            .and_then(hit::control_of)
            .is_some_and(|control| control != Control::Button || tree.value(&laid_node.id, Field::Enabled) != Some(&Bound::Bool(false)));
        let can_scroll = laid_node.max_scroll.is_some_and(|m| m.0 > 0.0 || m.1 > 0.0);
        let is_scroller = can_scroll && !has_focusable[i];
        let focusable = is_control || is_scroller;
        if focusable {
            stops.push(laid_node.id.clone());
        }
        if (focusable || has_focusable[i])
            && let Some(parent) = laid_node.parent.map(|p| p as usize).filter(|&p| p >= floor)
        {
            has_focusable[parent] = true;
        }
    }
    stops.reverse();
    stops
}

fn reveal_axis(start: f32, len: f32, clip_start: f32, clip_len: f32, offset: f32) -> f32 {
    let lo = (start + len) - (clip_start + clip_len);
    let hi = start - clip_start;
    offset.clamp(lo.min(hi), lo.max(hi))
}

fn reveal_node(laid: &LaidTree, floor: usize, id: &NodeId, scroll: &mut ScrollOffsets) {
    let Some(pos) = laid.nodes[floor..].iter().position(|n| &n.id == id) else { return };
    let mut rect = laid.nodes[floor + pos].rect;
    let mut parent = laid.nodes[floor + pos].parent.map(|p| p as usize);
    while let Some(i) = parent {
        if i < floor {
            break;
        }
        let node = &laid.nodes[i];
        if let (Some(max), Some(clip)) = (node.max_scroll, node.clip) {
            let held = scroll.of(node);
            let want = (
                reveal_axis(rect.x, rect.w, clip.x, clip.w, held.0),
                reveal_axis(rect.y, rect.h, clip.y, clip.h, held.1),
            );
            let next = clamp(want, max);
            if next != held {
                scroll.set(node.id.clone(), next);
            }
            rect.x -= next.0;
            rect.y -= next.1;
        }
        parent = node.parent.map(|p| p as usize);
    }
}
