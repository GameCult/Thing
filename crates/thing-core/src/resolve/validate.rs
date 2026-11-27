//! The one pass over the finished tree: ids unique, and the tree within its depth limit (a slot's
//! nodes are placed deeper than expand saw them). Commands, Params and Slots are judged where they
//! land and the node count is expand's alone (it must stop before it builds a tree it would refuse).

use std::collections::HashSet;

use thing_contract::{Node, NodeId};

use super::Limits;
use crate::diagnostic::{Code, Diagnostic};

/// The child nodes of a node, in order.
fn children(node: &Node) -> &[Node] {
    match node {
        Node::Box(b) => &b.children,
        Node::Button(b) => &b.content,
        Node::Overlay(o) => &o.children,
        Node::Repeat(r) => std::slice::from_ref(&*r.template),
        _ => &[],
    }
}

fn id(node: &Node) -> Option<&NodeId> {
    match node {
        Node::Box(n) => Some(&n.common.id),
        Node::Text(n) => Some(&n.common.id),
        Node::Image(n) => Some(&n.common.id),
        Node::Button(n) => Some(&n.common.id),
        Node::Toggle(n) => Some(&n.common.id),
        Node::Slider(n) => Some(&n.common.id),
        Node::TextInput(n) => Some(&n.common.id),
        Node::Select(n) => Some(&n.common.id),
        Node::Repeat(n) => Some(&n.common.id),
        Node::Overlay(n) => Some(&n.common.id),
        Node::Plot(n) => Some(&n.common.id),
        Node::Embed(n) => Some(&n.common.id),
        Node::Use(n) => Some(&n.common.id),
        Node::Slot(_) => None,
    }
}

/// Nodes in the subtree, the node itself included.
pub(super) fn size(node: &Node) -> usize {
    1 + children(node).iter().map(size).sum::<usize>()
}

/// Faults of the finished tree, in pre-order: duplicate ids, then depth. A tree deeper than the limit is not walked further.
pub(super) fn check(root: &Node, limits: &Limits, surface: &str) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    let fault = |code, node: Option<&NodeId>, detail: String| Diagnostic {
        code,
        surface: surface.to_string(),
        node: node.cloned(),
        detail,
    };
    let mut seen: HashSet<&NodeId> = HashSet::new();
    let mut too_deep = false;
    let mut stack = vec![(root, 1usize)];
    while let Some((node, depth)) = stack.pop() {
        if depth > limits.max_tree_depth {
            too_deep = true;
            continue;
        }
        if let Some(id) = id(node) {
            if !seen.insert(id) {
                found.push(fault(Code::DuplicateNodeId, Some(id), format!("node id '{}' occurs twice", id.as_str())));
            }
        }
        stack.extend(children(node).iter().rev().map(|child| (child, depth + 1)));
    }
    if too_deep {
        found.push(fault(Code::ExpansionLimit, None, format!("the tree is deeper than {} levels", limits.max_tree_depth)));
    }
    found
}
