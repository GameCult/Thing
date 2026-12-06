//! Keyboard routing against the seen frame: Tab traversal, Escape dismissal, key activation on
//! the focused control, Slider stepping and key scrolling through `ScrollOffsets`.

use thing_contract::{InputValue, Node, NumberValue};

use super::chooser;
use super::drafts::current;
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
    let allow_alt_down = modifiers.alt && !modifiers.ctrl && !modifiers.meta && !modifiers.shift && key == Key::Down;
    if modifiers.ctrl || modifiers.meta || (modifiers.alt && !allow_alt_down) {
        return Vec::new();
    }
    let index = seen.tree.index();
    let floor = hit::modal_floor(seen.laid, &index);
    if key == Key::Escape && !modifiers.alt {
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
    if key == Key::Tab && !modifiers.alt {
        *session = None;
        focus.step(modifiers.shift, seen.laid);
        return Vec::new();
    }
    if session.is_some() {
        if modifiers.alt {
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
    if modifiers.alt {
        if matches!(node, Node::Select(_)) && !repeat {
            return chooser::open(session, focused, seen, owners);
        }
        return Vec::new();
    }
    match node {
        Node::Button(_) if matches!(key, Key::Enter | Key::Char(' ')) => {
            if repeat {
                return Vec::new();
            }
            let act = Activation { node: focused, kind: ActivationKind::Press };
            owners.commands.activate(act, seen.tree, owners.drafts, now, owners.ids, owners.port, owners.ledger)
        }
        Node::Toggle(_) if matches!(key, Key::Enter | Key::Char(' ')) => {
            if repeat {
                return Vec::new();
            }
            let act = toggle_activation(seen.tree, owners.drafts, focused);
            owners.commands.activate(act, seen.tree, owners.drafts, now, owners.ids, owners.port, owners.ledger)
        }
        Node::Slider(slider)
            if matches!(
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
        Node::Select(_) if matches!(key, Key::Enter | Key::Char(' ') | Key::Down) => {
            if repeat {
                return Vec::new();
            }
            chooser::open(session, focused, seen, owners)
        }
        Node::TextInput(input) if !input.multiline && key == Key::Enter => {
            if repeat {
                return Vec::new();
            }
            let act = Activation { node: focused, kind: ActivationKind::Submit };
            owners.commands.activate(act, seen.tree, owners.drafts, now, owners.ids, owners.port, owners.ledger)
        }
        _ => {
            let Some((axis, mv)) = scroll_move(key, line_px(seen)) else {
                return Vec::new();
            };
            if let Some(pos) = seen.laid.nodes[floor..].iter().position(|n| n.id == focused) {
                scroll_along(floor + pos, axis, mv, seen.laid, owners.scroll);
            }
            Vec::new()
        }
    }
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
