//! Keyboard routing against the seen frame: Tab traversal, Escape dismissal, key activation on
//! the focused control, Slider stepping and key scrolling through `ScrollOffsets`.

use thing_contract::{InputValue, Node, NodeId, NumberValue};

use super::chooser;
use super::drafts::current;
use super::edit::{self, Dir, Op, Unit, VisualMove};
use super::event::{Key, Modifiers};
use super::focus::Focus;
use super::hit;
use super::pointer::{Owners, ScrollMove, Seen, line_px, scroll_along, snap_slider, toggle_activation};
use super::session::SessionOverlay;
use crate::bind::{Bound, Field};
use crate::command::{Activation, ActivationKind};
use crate::diagnostic::Diagnostic;
use crate::time::Timestamp;

#[allow(clippy::too_many_arguments)]
pub(super) fn key(
    focus: &mut Focus,
    session: &mut Option<SessionOverlay>,
    key: Key,
    modifiers: Modifiers,
    repeat: bool,
    seen: &Seen<'_>,
    owners: &mut Owners<'_>,
    now: Timestamp,
) -> Vec<Diagnostic> {
    let surface = seen.tree.resolved().document().record_key();
    let index = seen.tree.index();
    if let Some(focused) = focus.node()
        && matches!(index.get(focused).copied(), Some(Node::TextInput(_)))
        && owners.drafts.edit(&surface, focused).is_some_and(|e| e.compose.is_some())
    {
        return Vec::new();
    }
    let has_cmd_mod = modifiers.ctrl || modifiers.alt || modifiers.meta;
    let floor = hit::modal_floor(seen.laid, &index);
    if !has_cmd_mod && key == Key::Escape {
        if session.is_some() {
            if !repeat {
                *session = None;
            }
            return Vec::new();
        }
        if let Some(m) = floor.checked_sub(1) {
            if repeat {
                return Vec::new();
            }
            let act = Activation { node: seen.laid.nodes[m].id.clone(), kind: ActivationKind::Press };
            return owners.commands.activate(act, seen.tree, owners.drafts, now, owners.ids, owners.port, owners.ledger);
        }
        return Vec::new();
    }
    if !has_cmd_mod && key == Key::Tab {
        *session = None;
        let old = focus.node().cloned();
        focus.step(modifiers.shift, seen.laid);
        if let Some(old) = old
            && focus.node() != Some(&old)
        {
            owners.drafts.end_compose(&surface, &old);
        }
        return Vec::new();
    }
    if session.is_some() {
        if has_cmd_mod {
            return Vec::new();
        }
        return chooser::key(session, key, repeat, seen, owners, now);
    }
    let Some(focused) = focus.node().cloned() else {
        return Vec::new();
    };
    let Some(node) = index.get(&focused).copied() else {
        return Vec::new();
    };
    match node {
        Node::Button(_) if !has_cmd_mod && matches!(key, Key::Enter | Key::Char(' ')) => {
            if repeat {
                return Vec::new();
            }
            let act = Activation { node: focused, kind: ActivationKind::Press };
            owners.commands.activate(act, seen.tree, owners.drafts, now, owners.ids, owners.port, owners.ledger)
        }
        Node::Toggle(_) if !has_cmd_mod && matches!(key, Key::Enter | Key::Char(' ')) => {
            if repeat {
                return Vec::new();
            }
            let act = toggle_activation(seen.tree, owners.drafts, focused);
            owners.commands.activate(act, seen.tree, owners.drafts, now, owners.ids, owners.port, owners.ledger)
        }
        Node::Slider(slider)
            if !has_cmd_mod
                && matches!(
                    key,
                    Key::Left | Key::Right | Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Home | Key::End
                ) =>
        {
            if repeat {
                return Vec::new();
            }
            let step = if slider.step.is_finite() && slider.step > 0.0 {
                slider.step
            } else {
                (slider.max - slider.min) / 100.0
            };
            let base = match current(seen.tree, Some(owners.drafts), &focused, Field::Value).as_deref() {
                Some(Bound::Number(v)) if v.is_finite() => *v,
                _ => slider.min,
            };
            let raw = match key {
                Key::Left | Key::Down => base - step,
                Key::Right | Key::Up => base + step,
                Key::PageDown => base - 10.0 * step,
                Key::PageUp => base + 10.0 * step,
                Key::Home => slider.min,
                Key::End => slider.max,
                _ => unreachable!(),
            };
            let Some(value) = snap_slider(slider, raw) else {
                return Vec::new();
            };
            let act = Activation { node: focused, kind: ActivationKind::Change(InputValue::Number(NumberValue { value })) };
            owners.commands.activate(act, seen.tree, owners.drafts, now, owners.ids, owners.port, owners.ledger)
        }
        Node::Select(_)
            if !modifiers.ctrl
                && !modifiers.meta
                && ((!modifiers.alt && matches!(key, Key::Enter | Key::Char(' ') | Key::Down))
                    || (modifiers.alt && !modifiers.shift && key == Key::Down)) =>
        {
            if repeat {
                return Vec::new();
            }
            chooser::open(session, focused, seen, owners)
        }
        Node::TextInput(input) => {
            if let Some(said) = text_input_key(focus, key, modifiers, repeat, input.multiline, &focused, seen, owners, now) {
                return said;
            }
            if has_cmd_mod {
                return Vec::new();
            }
            scroll_focused(key, floor, &focused, seen, owners)
        }
        _ => {
            if has_cmd_mod {
                return Vec::new();
            }
            scroll_focused(key, floor, &focused, seen, owners)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn text_input_key(
    focus: &mut Focus,
    key: Key,
    modifiers: Modifiers,
    repeat: bool,
    multiline: bool,
    focused: &NodeId,
    seen: &Seen<'_>,
    owners: &mut Owners<'_>,
    now: Timestamp,
) -> Option<Vec<Diagnostic>> {
    let has_cmd_mod = modifiers.ctrl || modifiers.alt || modifiers.meta;
    let cmd = (modifiers.ctrl || modifiers.meta) && !modifiers.alt;
    let is_submit = if multiline {
        key == Key::Enter && cmd
    } else {
        key == Key::Enter && !has_cmd_mod
    };
    if is_submit {
        focus.show_visible();
        if repeat {
            return Some(Vec::new());
        }
        edit::break_run(seen.tree, owners.drafts, focused);
        let act = Activation { node: focused.clone(), kind: ActivationKind::Submit };
        return Some(owners.commands.activate(act, seen.tree, owners.drafts, now, owners.ids, owners.port, owners.ledger));
    }
    if multiline && key == Key::Enter && !has_cmd_mod {
        focus.show_visible();
        edit::apply_on_node(seen.tree, owners.drafts, focused, Op::Insert("\n"));
        return Some(Vec::new());
    }
    if cmd && !modifiers.shift && matches!(key, Key::Char('z' | 'Z')) {
        focus.show_visible();
        edit::undo(seen.tree, owners.drafts, focused);
        return Some(Vec::new());
    }
    if (cmd && !modifiers.shift && matches!(key, Key::Char('y' | 'Y')))
        || (cmd && modifiers.shift && matches!(key, Key::Char('z' | 'Z')))
    {
        focus.show_visible();
        edit::redo(seen.tree, owners.drafts, focused);
        return Some(Vec::new());
    }
    if cmd && !modifiers.shift && matches!(key, Key::Char('c' | 'C') | Key::Insert) {
        let copied = edit::copy(seen.tree, owners.drafts, focused)?;
        focus.show_visible();
        *owners.clipboard = Some(copied);
        return Some(Vec::new());
    }
    if cmd && !modifiers.shift && matches!(key, Key::Char('x' | 'X')) {
        let cut = edit::cut(seen.tree, owners.drafts, focused)?;
        focus.show_visible();
        *owners.clipboard = Some(cut);
        return Some(Vec::new());
    }
    let visual = match key {
        Key::Home if !modifiers.ctrl && !modifiers.alt && !modifiers.meta => Some(VisualMove::LineEdge(Dir::Backward)),
        Key::End if !modifiers.ctrl && !modifiers.alt && !modifiers.meta => Some(VisualMove::LineEdge(Dir::Forward)),
        Key::Up if multiline && !has_cmd_mod => Some(VisualMove::Lines(-1)),
        Key::Down if multiline && !has_cmd_mod => Some(VisualMove::Lines(1)),
        Key::PageUp if multiline && !has_cmd_mod => Some(VisualMove::Page(-1)),
        Key::PageDown if multiline && !has_cmd_mod => Some(VisualMove::Page(1)),
        _ => None,
    };
    if let Some(mv) = visual {
        focus.show_visible();
        edit::move_visual(seen.tree, seen.rendered, owners.drafts, focused, multiline, mv, modifiers.shift, owners.measure);
        return Some(Vec::new());
    }
    let op = match key {
        Key::Char('a' | 'A') if cmd => Op::SelectAll,
        Key::Backspace if !modifiers.meta => Op::Backspace { word: modifiers.ctrl || modifiers.alt },
        Key::Delete if !modifiers.meta => Op::Delete { word: modifiers.ctrl || modifiers.alt },
        Key::Left if !modifiers.meta => Op::Move {
            unit: if modifiers.ctrl || modifiers.alt { Unit::Word } else { Unit::Cluster },
            dir: Dir::Backward,
            extend: modifiers.shift,
        },
        Key::Right if !modifiers.meta => Op::Move {
            unit: if modifiers.ctrl || modifiers.alt { Unit::Word } else { Unit::Cluster },
            dir: Dir::Forward,
            extend: modifiers.shift,
        },
        Key::Home if modifiers.ctrl && !modifiers.alt && !modifiers.meta => Op::Move {
            unit: Unit::Document,
            dir: Dir::Backward,
            extend: modifiers.shift,
        },
        Key::End if modifiers.ctrl && !modifiers.alt && !modifiers.meta => Op::Move {
            unit: Unit::Document,
            dir: Dir::Forward,
            extend: modifiers.shift,
        },
        _ => return None,
    };
    focus.show_visible();
    edit::apply_on_node(seen.tree, owners.drafts, focused, op);
    Some(Vec::new())
}

fn scroll_focused(key: Key, floor: usize, focused: &NodeId, seen: &Seen<'_>, owners: &mut Owners<'_>) -> Vec<Diagnostic> {
    let Some((axis, mv)) = scroll_move(key, line_px(seen)) else {
        return Vec::new();
    };
    if let Some(pos) = seen.laid.nodes[floor..].iter().position(|n| &n.id == focused) {
        scroll_along(floor + pos, axis, mv, seen.laid, owners.scroll);
    }
    Vec::new()
}

fn scroll_move(key: Key, line: f32) -> Option<(usize, ScrollMove)> {
    match key {
        Key::Up => Some((1, ScrollMove::Delta(-line))),
        Key::Down => Some((1, ScrollMove::Delta(line))),
        Key::Left => Some((0, ScrollMove::Delta(-line))),
        Key::Right => Some((0, ScrollMove::Delta(line))),
        Key::PageUp => Some((1, ScrollMove::Page(-1.0))),
        Key::PageDown => Some((1, ScrollMove::Page(1.0))),
        Key::Home => Some((1, ScrollMove::Start)),
        Key::End => Some((1, ScrollMove::End)),
        _ => None,
    }
}
