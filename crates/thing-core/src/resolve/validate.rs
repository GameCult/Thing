//! The one pass over the finished tree: ids unique, and the tree within its depth limit (a slot's
//! nodes are placed deeper than expand saw them). Commands, Params and Slots are judged where they
//! land and the node count is expand's alone (it must stop before it builds a tree it would refuse).

use std::collections::{HashMap, HashSet};

use thing_contract::{
    CommandDecl, CommandRef, DragEventPayload, HitMode, KeyModifiers, Node, PointerEventPayload,
    ShortcutDecl, ShortcutKey, StyleClass, WheelEventPayload,
};

use super::{Limits, canonical_shortcut_key};
use crate::bind::{common, tooltip_node};
use crate::diagnostic::{Code, Diagnostic};

fn is_interaction_schema(schema: &str) -> bool {
    schema == PointerEventPayload::SCHEMA_NAME
        || schema == WheelEventPayload::SCHEMA_NAME
        || schema == DragEventPayload::SCHEMA_NAME
}

fn drag_allows_node(node: &Node) -> bool {
    matches!(node, Node::Box(_) | Node::Image(_) | Node::Path(_) | Node::Button(_))
}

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

fn id(node: &Node) -> Option<&str> {
    Some(match node {
        Node::Box(n) => &n.common.id,
        Node::Text(n) => &n.common.id,
        Node::Image(n) => &n.common.id,
        Node::Button(n) => &n.common.id,
        Node::Toggle(n) => &n.common.id,
        Node::Slider(n) => &n.common.id,
        Node::TextInput(n) => &n.common.id,
        Node::Select(n) => &n.common.id,
        Node::Repeat(n) => &n.common.id,
        Node::Overlay(n) => &n.common.id,
        Node::Plot(n) => &n.common.id,
        Node::Embed(n) => &n.common.id,
        Node::Use(n) => &n.common.id,
        Node::Path(n) => &n.common.id,
        Node::Slot(_) => return None,
    })
}

fn pointer_wheel_refs(node: &Node) -> (Option<&CommandRef>, Option<&CommandRef>) {
    match node {
        Node::Box(n) => (n.on_pointer.as_ref(), n.on_wheel.as_ref()),
        Node::Path(n) => (n.on_pointer.as_ref(), n.on_wheel.as_ref()),
        Node::Plot(n) => (n.on_pointer.as_ref(), n.on_wheel.as_ref()),
        _ => (None, None),
    }
}

fn control_command_ref(node: &Node) -> Option<&CommandRef> {
    match node {
        Node::Button(n) => Some(&n.on_activate),
        Node::Toggle(n) => Some(&n.on_change),
        Node::Slider(n) => Some(&n.commit),
        Node::TextInput(n) => Some(&n.submit),
        Node::Select(n) => Some(&n.on_change),
        Node::Overlay(n) => Some(&n.dismiss),
        _ => None,
    }
}

fn live_command_ref(node: &Node) -> Option<(&'static str, &CommandRef)> {
    match node {
        Node::TextInput(n) => n.on_change.as_ref().map(|c| ("on_change", c)),
        Node::Slider(n) => n.on_scrub.as_ref().map(|c| ("on_scrub", c)),
        _ => None,
    }
}

/// Nodes in the subtree, the node itself included.
pub(super) fn size(node: &Node) -> usize {
    super::grow(|| {
        1 + children(node).iter().map(size).sum::<usize>() + tooltip_node(node).map_or(0, size)
    })
}

/// Faults of the finished tree, in pre-order: duplicate ids, interaction handler contracts,
/// then depth, then each command capture that is not an input node, then surface shortcuts.
/// A tree deeper than the limit is not walked further.
pub(super) fn check(
    root: &Node,
    commands: &[CommandDecl],
    shortcuts: &[ShortcutDecl],
    styles: Option<&[StyleClass]>,
    limits: &Limits,
    surface: &str,
) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    let fault = |code, node: Option<&str>, detail: String| Diagnostic {
        code,
        surface: surface.to_string(),
        node: node.map(str::to_string),
        detail,
    };
    let mut style_names: HashSet<&str> = HashSet::new();
    if let Some(styles) = styles {
        for sc in styles {
            if sc.name.is_empty() {
                found.push(fault(
                    Code::StyleValueInvalid,
                    None,
                    "style_class name must not be empty".into(),
                ));
            } else if !style_names.insert(sc.name.as_str()) {
                found.push(fault(
                    Code::StyleValueInvalid,
                    None,
                    format!("duplicate style_class '{}'", sc.name),
                ));
            }
        }
    }
    let decls: HashMap<&str, &CommandDecl> = commands.iter().map(|decl| (decl.id.as_str(), decl)).collect();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut inputs: HashSet<&str> = HashSet::new();
    let mut too_deep = false;
    let mut stack = vec![(root, 1usize, false, false)];
    while let Some((node, depth, in_ignored, in_tooltip)) = stack.pop() {
        if depth > limits.max_tree_depth {
            too_deep = true;
            continue;
        }
        let node_id = id(node);
        if let Some(id) = node_id {
            if matches!(node, Node::Toggle(_) | Node::Slider(_) | Node::Select(_) | Node::TextInput(_)) {
                inputs.insert(id);
            }
            if !seen.insert(id) {
                found.push(fault(Code::DuplicateNodeId, Some(id), format!("node id '{id}' occurs twice")));
            }
            if let Some(class_name) = common(node).and_then(|c| c.style_class.as_deref())
                && (class_name.is_empty() || !style_names.contains(class_name))
            {
                found.push(fault(
                    Code::StyleValueInvalid,
                    Some(id),
                    format!("unknown style_class '{class_name}'"),
                ));
            }
        }
        let (on_pointer, on_wheel) = pointer_wheel_refs(node);
        if in_tooltip {
            if matches!(
                node,
                Node::Button(_) | Node::Toggle(_) | Node::Slider(_) | Node::TextInput(_) | Node::Select(_)
            ) {
                found.push(fault(
                    Code::InvalidInteraction,
                    node_id,
                    "interactive control is not allowed inside tooltip_node".into(),
                ));
            }
            if matches!(node, Node::Overlay(_)) {
                found.push(fault(
                    Code::InvalidInteraction,
                    node_id,
                    "overlay is not allowed inside tooltip_node".into(),
                ));
            }
            if on_pointer.is_some() || on_wheel.is_some() {
                found.push(fault(
                    Code::InvalidInteraction,
                    node_id,
                    "on_pointer and on_wheel are not allowed inside tooltip_node".into(),
                ));
            }
            if common(node).is_some_and(|c| c.drag.is_some()) {
                found.push(fault(
                    Code::InvalidInteraction,
                    node_id,
                    "drag is not allowed inside tooltip_node".into(),
                ));
            }
            if tooltip_node(node).is_some() {
                found.push(fault(
                    Code::InvalidInteraction,
                    node_id,
                    "nested tooltip_node is not allowed inside tooltip_node".into(),
                ));
            }
        }
        match node {
            Node::Repeat(repeat) if repeat.common.hit_mode != HitMode::Auto => {
                found.push(fault(
                    Code::InvalidInteraction,
                    node_id,
                    "Repeat must not set hit_mode; put hit_mode on the template root instead".into(),
                ));
            }
            Node::Overlay(overlay) => {
                if overlay.common.hit_mode == HitMode::DropTarget {
                    found.push(fault(
                        Code::InvalidInteraction,
                        node_id,
                        "overlay must not set hit_mode to DropTarget; put DropTarget on a child panel instead".into(),
                    ));
                }
                if overlay.modal && overlay.common.hit_mode == HitMode::Ignore {
                    found.push(fault(
                        Code::InvalidInteraction,
                        node_id,
                        "modal overlay must not set hit_mode to Ignore".into(),
                    ));
                }
                if in_ignored {
                    found.push(fault(
                        Code::InvalidInteraction,
                        node_id,
                        "overlay must not be nested inside an ancestor with hit_mode Ignore".into(),
                    ));
                }
            }
            _ => {}
        }
        if let Some(CommandRef::Id(cmd)) = on_pointer
            && let Some(decl) = decls.get(cmd.id.as_str())
        {
            if decl.confirm.is_some() {
                found.push(fault(
                    Code::InvalidInteraction,
                    node_id,
                    format!("on_pointer command '{}' must not declare confirm", cmd.id),
                ));
            }
            if decl.payload_schema != PointerEventPayload::SCHEMA_NAME {
                found.push(fault(
                    Code::InvalidInteraction,
                    node_id,
                    format!(
                        "on_pointer command '{}' must use payload schema '{}', got '{}'",
                        cmd.id,
                        PointerEventPayload::SCHEMA_NAME,
                        decl.payload_schema,
                    ),
                ));
            }
        }
        if let Some(CommandRef::Id(cmd)) = on_wheel
            && let Some(decl) = decls.get(cmd.id.as_str())
        {
            if decl.confirm.is_some() {
                found.push(fault(
                    Code::InvalidInteraction,
                    node_id,
                    format!("on_wheel command '{}' must not declare confirm", cmd.id),
                ));
            }
            if decl.payload_schema != WheelEventPayload::SCHEMA_NAME {
                found.push(fault(
                    Code::InvalidInteraction,
                    node_id,
                    format!(
                        "on_wheel command '{}' must use payload schema '{}', got '{}'",
                        cmd.id,
                        WheelEventPayload::SCHEMA_NAME,
                        decl.payload_schema,
                    ),
                ));
            }
        }
        if let Some(CommandRef::Id(cmd)) = control_command_ref(node)
            && let Some(decl) = decls.get(cmd.id.as_str())
            && is_interaction_schema(&decl.payload_schema)
        {
            found.push(fault(
                Code::InvalidInteraction,
                node_id,
                format!(
                    "command '{}' uses interaction payload schema '{}' on a non-pointer/wheel site",
                    cmd.id,
                    decl.payload_schema,
                ),
            ));
        }
        if let Some((slot, CommandRef::Id(cmd))) = live_command_ref(node)
            && let Some(decl) = decls.get(cmd.id.as_str())
        {
            if decl.confirm.is_some() {
                found.push(fault(
                    Code::InvalidInteraction,
                    node_id,
                    format!("{slot} command '{}' must not declare confirm", cmd.id),
                ));
            }
            if is_interaction_schema(&decl.payload_schema) {
                found.push(fault(
                    Code::InvalidInteraction,
                    node_id,
                    format!(
                        "{slot} command '{}' must not use interaction payload schema '{}'",
                        cmd.id,
                        decl.payload_schema,
                    ),
                ));
            }
        }
        if let Some(c) = common(node)
            && let Some(drag) = &c.drag
        {
            if !drag_allows_node(node) {
                found.push(fault(
                    Code::InvalidInteraction,
                    node_id,
                    "drag is only allowed on Box, Image, Path, and Button".into(),
                ));
            }
            if on_pointer.is_some() {
                found.push(fault(
                    Code::InvalidInteraction,
                    node_id,
                    "drag must not be combined with on_pointer on the same node".into(),
                ));
            }
            if in_ignored || c.hit_mode == HitMode::Ignore {
                found.push(fault(
                    Code::InvalidInteraction,
                    node_id,
                    "drag must not be placed on or inside a HitMode::Ignore subtree".into(),
                ));
            }
            for (slot, cmd_ref) in [
                ("on_drag_start", drag.on_drag_start.as_ref()),
                ("on_drop", Some(&drag.on_drop)),
                ("on_cancel", drag.on_cancel.as_ref()),
            ] {
                if let Some(CommandRef::Id(cmd)) = cmd_ref
                    && let Some(decl) = decls.get(cmd.id.as_str())
                {
                    if decl.confirm.is_some() {
                        found.push(fault(
                            Code::InvalidInteraction,
                            node_id,
                            format!("drag.{slot} command '{}' must not declare confirm", cmd.id),
                        ));
                    }
                    if decl.payload_schema != DragEventPayload::SCHEMA_NAME {
                        found.push(fault(
                            Code::InvalidInteraction,
                            node_id,
                            format!(
                                "drag.{slot} command '{}' must use payload schema '{}', got '{}'",
                                cmd.id,
                                DragEventPayload::SCHEMA_NAME,
                                decl.payload_schema,
                            ),
                        ));
                    }
                }
            }
        }
        let child_ignored = in_ignored
            || (!matches!(node, Node::Repeat(_)) && common(node).is_some_and(|c| c.hit_mode == HitMode::Ignore));
        if let Some(tip) = tooltip_node(node) {
            stack.push((tip, depth + 1, child_ignored, true));
        }
        stack.extend(children(node).iter().rev().map(|child| (child, depth + 1, child_ignored, in_tooltip)));
    }
    if too_deep {
        found.push(fault(Code::ExpansionLimit, None, format!("the tree is deeper than {} levels", limits.max_tree_depth)));
    }
    for capture in commands.iter().flat_map(|decl| &decl.captures) {
        if !inputs.contains(capture.as_str()) {
            found.push(fault(Code::CaptureUndeclared, Some(capture), format!("capture '{}' is not an input node of the surface", capture)));
        }
    }
    let mut seen_shortcuts: HashSet<(ShortcutKey, KeyModifiers)> = HashSet::new();
    for shortcut in shortcuts {
        if matches!(shortcut.key, ShortcutKey::Tab)
            && !shortcut.modifiers.ctrl
            && !shortcut.modifiers.alt
            && !shortcut.modifiers.meta
        {
            found.push(fault(
                Code::InvalidInteraction,
                None,
                "unmodified Tab and Shift+Tab are reserved for focus traversal".into(),
            ));
        }
        let key = (canonical_shortcut_key(&shortcut.key), shortcut.modifiers);
        if !seen_shortcuts.insert(key) {
            found.push(fault(
                Code::DuplicateShortcut,
                None,
                format!("duplicate shortcut for command '{}'", shortcut.command),
            ));
        }
        match decls.get(shortcut.command.as_str()) {
            None => found.push(fault(
                Code::UndeclaredCommand,
                None,
                format!("shortcut command '{}' is not declared", shortcut.command),
            )),
            Some(decl) if is_interaction_schema(&decl.payload_schema) => found.push(fault(
                Code::InvalidInteraction,
                None,
                format!(
                    "shortcut command '{}' must not use interaction payload schema '{}'",
                    shortcut.command,
                    decl.payload_schema,
                ),
            )),
            Some(_) => {}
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
