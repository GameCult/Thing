//! The one pass over the finished tree: ids unique, and the tree within its depth limit (a slot's
//! nodes are placed deeper than expand saw them). Commands, Params and Slots are judged where they
//! land and the node count is expand's alone (it must stop before it builds a tree it would refuse).

use std::collections::HashSet;

use thing_contract::{CommandDecl, Node, NodeId};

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
        Node::Path(n) => Some(&n.common.id),
        Node::Slot(_) => None,
    }
}

/// Nodes in the subtree, the node itself included.
pub(super) fn size(node: &Node) -> usize {
    super::grow(|| 1 + children(node).iter().map(size).sum::<usize>())
}

/// Faults of the finished tree, in pre-order: duplicate ids, then depth, then each command capture that is not an input node. A tree deeper than the limit is not walked further.
pub(super) fn check(root: &Node, commands: &[CommandDecl], limits: &Limits, surface: &str) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    let fault = |code, node: Option<&NodeId>, detail: String| Diagnostic {
        code,
        surface: surface.to_string(),
        node: node.cloned(),
        detail,
    };
    let mut seen: HashSet<&NodeId> = HashSet::new();
    let mut inputs: HashSet<&NodeId> = HashSet::new();
    let mut too_deep = false;
    let mut stack = vec![(root, 1usize)];
    while let Some((node, depth)) = stack.pop() {
        if depth > limits.max_tree_depth {
            too_deep = true;
            continue;
        }
        if let Some(id) = id(node) {
            if matches!(node, Node::Toggle(_) | Node::Slider(_) | Node::Select(_) | Node::TextInput(_)) {
                inputs.insert(id);
            }
            if !seen.insert(id) {
                found.push(fault(Code::DuplicateNodeId, Some(id), format!("node id '{}' occurs twice", id.as_str())));
            }
        }
        stack.extend(children(node).iter().rev().map(|child| (child, depth + 1)));
    }
    if too_deep {
        found.push(fault(Code::ExpansionLimit, None, format!("the tree is deeper than {} levels", limits.max_tree_depth)));
    }
    for capture in commands.iter().flat_map(|decl| &decl.captures) {
        if !inputs.contains(capture) {
            found.push(fault(Code::CaptureUndeclared, Some(capture), format!("capture '{}' is not an input node of the surface", capture.as_str())));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use thing_testkit::build::{boxed, text};

    use super::*;

    /// Runs `work` with about `left` bytes of stack remaining: the stack is burned first, so a recursion
    /// that does not grow its own runs out inside it.
    #[inline(never)]
    fn with_stack_left(left: usize, work: &mut dyn FnMut()) {
        if stacker::remaining_stack().expect("the thread's stack limit is known") > left {
            let burn = [0u8; 4096];
            std::hint::black_box(&burn);
            with_stack_left(left, work);
            std::hint::black_box(&burn);
        } else {
            work();
        }
    }

    #[test]
    fn size_of_a_deep_subtree_grows_its_own_stack() {
        // expand counts a slot argument with `size` after the argument was expanded, from wherever the
        // stack stands; a 1,000-level argument must not run it out.
        let mut deep = text("bottom", "x");
        for level in 1..1000 {
            deep = boxed(&format!("level-{level}"), vec![deep]);
        }
        let mut counted = 0;
        with_stack_left(100 * 1024, &mut || counted = size(&deep));
        assert_eq!(counted, 1000);
        // Dropping a tree this deep needs the room the test thread has outside `with_stack_left`.
    }
}
