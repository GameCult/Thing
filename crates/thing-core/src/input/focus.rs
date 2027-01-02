//! Keyboard focus: which laid node holds focus, whether its ring shows, and the scoped Tab order.
//! Every focus change passes through `Focus::set`. Focus is keyed by laid `NodeId`, never stored on
//! a node, and cleared on surface switch.

use std::collections::{HashMap, HashSet};

use thing_contract::Node;

use super::hit;
use crate::bind::BoundTree;
use crate::layout::LaidTree;
use crate::render::{FocusView, ScrollOffsets, clamp};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Focus {
    node: Option<String>,
    visible: bool,
    window: bool,
    order: Vec<String>,
    /// Laid node ids in scope from the previous reconcile (used to locate a focused node absent from `order`).
    prev_scope: Vec<String>,
    /// Active modal trap stack `(trap_root, saved_opener)` from outermost to innermost.
    traps: Vec<(String, Option<String>)>,
    /// True after a keyboard or reconcile move until the next `reconcile` brings it into view.
    reveal: bool,
}

impl Default for Focus {
    fn default() -> Self {
        Self {
            node: None,
            visible: false,
            window: true,
            order: Vec::new(),
            prev_scope: Vec::new(),
            traps: Vec::new(),
            reveal: false,
        }
    }
}

impl Focus {
    pub(crate) fn clear(&mut self) {
        self.node = None;
        self.visible = false;
        self.order.clear();
        self.prev_scope.clear();
        self.traps.clear();
        self.reveal = false;
    }

    pub(crate) fn set_window(&mut self, window: bool) {
        self.window = window;
    }

    pub(super) fn node(&self) -> Option<&String> {
        self.node.as_ref()
    }

    pub(super) fn is_visible(&self) -> bool {
        self.visible
    }

    pub(crate) fn needs_reveal(&self) -> bool {
        self.reveal
    }

    #[cfg(test)]
    pub(super) fn order(&self) -> &[String] {
        &self.order
    }

    #[cfg(test)]
    pub(crate) fn traps(&self) -> &[(String, Option<String>)] {
        &self.traps
    }

    pub(crate) fn view(&self) -> Option<FocusView<'_>> {
        self.node.as_ref().map(|node| FocusView { node, visible: self.visible, window: self.window })
    }

    /// The one setter every focus change passes through (pointer down, Tab, reconcile).
    pub(crate) fn set(&mut self, node: Option<String>, visible: bool) {
        self.reveal = visible && node.is_some();
        self.node = node;
        self.visible = visible;
    }

    /// Turn on the focus ring for keyboard editing on an already-focused node.
    pub(crate) fn show_visible(&mut self) {
        if self.node.is_some() {
            self.visible = true;
        }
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

    fn restore_or_first(&mut self, opener: Option<String>, in_scope: impl Fn(&String) -> bool, force_first: bool) {
        if let Some(op) = opener.as_ref().filter(|id| in_scope(id)).cloned() {
            self.set(Some(op), true);
        } else if opener.is_some() || force_first {
            let first = self.order.first().cloned();
            let show = first.is_some();
            self.set(first, show);
        } else {
            self.set(None, false);
        }
    }

    /// Reconcile focus after layout and before render: rebuild the scoped traversal order, handle
    /// trap entry/exit, fall back if the focused id vanished, and reveal the focused rect.
    /// Returns the previously focused node if focus moved or dropped so active composition ends.
    pub(crate) fn reconcile(
        &mut self,
        tree: &BoundTree,
        laid: &LaidTree,
        scroll: &mut ScrollOffsets,
        hidden_by_host: &HashSet<String>,
        session_owner: Option<&str>,
    ) -> Option<String> {
        let before = self.node.clone();
        let index = tree.index();
        let floor = hit::modal_floor(laid, &index, hidden_by_host);
        let trap = floor.checked_sub(1).map(|m| laid.nodes[m].id.clone());
        self.order = compute_order(tree, laid, &index, floor, hidden_by_host);

        let in_laid_scope = |id: &String| laid.nodes[floor..].iter().any(|n| &n.id == id);
        let in_scope = |id: &String| !hidden_by_host.contains(id) && in_laid_scope(id);

        match trap {
            Some(t) => {
                if let Some(pos) = self.traps.iter().position(|(root, _)| root == &t) {
                    if pos + 1 < self.traps.len() {
                        let opener = self.traps.drain(pos + 1..).next().and_then(|(_, op)| op);
                        self.restore_or_first(opener, in_scope, true);
                    }
                } else {
                    self.traps.push((t, self.node.take()));
                    let first = self.order.first().cloned();
                    let show = first.is_some();
                    self.set(first, show);
                }
            }
            None if !self.traps.is_empty() => {
                let opener = self.traps.drain(..).next().and_then(|(_, op)| op);
                self.restore_or_first(opener, in_scope, false);
            }
            None => {}
        }

        let keep_hidden_session_owner =
            |id: &String| session_owner == Some(id.as_str()) && in_laid_scope(id);
        if let Some(current) = self.node.as_ref()
            && !in_scope(current)
            && !keep_hidden_session_owner(current)
        {
            if in_laid_scope(current) && hidden_by_host.contains(current) {
                // Ordinary node hidden by host: clear focus so `wants_keyboard` drops immediately
                // without jumping focus ring onto an unrelated sibling control, while `Tab` stays free.
                self.set(None, false);
            } else {
                let fallback = self.prev_scope.iter().position(|id| id == current).and_then(|pos| {
                    self.prev_scope[..pos]
                        .iter()
                        .rev()
                        .chain(self.prev_scope[pos..].iter().skip(1))
                        .find(|id| self.order.contains(id))
                        .cloned()
                });
                let show = fallback.is_some();
                self.set(fallback, show);
            }
        }

        self.prev_scope = laid.nodes[floor..].iter().map(|n| n.id.clone()).collect();

        if std::mem::take(&mut self.reveal)
            && let Some(id) = &self.node
        {
            reveal_node(laid, floor, id, scroll);
        }

        before.filter(|id| self.node.as_ref() != Some(id))
    }
}

fn compute_order(
    tree: &BoundTree,
    laid: &LaidTree,
    index: &HashMap<&String, &Node>,
    floor: usize,
    hidden_by_host: &HashSet<String>,
) -> Vec<String> {
    let session_ids = tree.session_ids();
    let mut has_focusable = vec![false; laid.nodes.len()];
    let mut stops = Vec::new();
    for i in (floor..laid.nodes.len()).rev() {
        let laid_node = &laid.nodes[i];
        if session_ids.contains(&laid_node.id) || hidden_by_host.contains(&laid_node.id) {
            continue;
        }
        let is_control = index
            .get(&laid_node.id)
            .copied()
            .and_then(hit::control_of)
            .is_some_and(|_| hit::is_enabled(tree, &laid_node.id));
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

pub(super) fn reveal_node(laid: &LaidTree, floor: usize, id: &str, scroll: &mut ScrollOffsets) {
    let Some(pos) = laid.nodes[floor..].iter().position(|n| n.id == id) else { return };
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
