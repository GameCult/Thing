//! Keyboard routing against the seen frame: Option C 9-step precedence covering IME compose,
//! confirmation gating, session chooser, modal Escape dismissal, Tab traversal, TextInput editing,
//! surface-level keyboard shortcuts, focused control activation, Slider stepping, and key scrolling.

use thing_contract::{
    CharKey, CommandRef, DragEventPayload, DragPhase, FunctionKey, FunctionKeyNumber, InputKind,
    InputValue, Node, NumberValue, ShortcutKey, ShortcutKeyChar, TextInputNode,
};

use super::chooser;
use super::drafts::current;
use super::edit::{self, Dir, Op, Unit, VisualMove};
use super::event::{Key, Modifiers};
use super::focus::Focus;
use super::hit;
use super::pointer::{
    ClickStreak, Owners, Press, ScrollMove, Seen, StaticTextSelection, line_px, notify_text_change,
    scroll_along, snap_slider, to_contract_modifiers, toggle_activation,
};
use super::session::SessionOverlay;
use crate::bind::{Bound, Field};
use crate::command::{Activation, ActivationKind, StreamKind, fin, sanitize_surface_coords};
use crate::diagnostic::Diagnostic;
use crate::resolve::canonical_shortcut_key;
use crate::time::Timestamp;

fn to_shortcut_key(key: Key) -> Option<ShortcutKey> {
    match key {
        Key::Char(' ') => Some(ShortcutKey::Space),
        Key::Char(c) => CharKey::try_new(c.to_ascii_lowercase().to_string()).ok().map(|ch| ShortcutKey::Char(ShortcutKeyChar { ch })),
        Key::Enter => Some(ShortcutKey::Enter),
        Key::Tab => Some(ShortcutKey::Tab),
        Key::Backspace => Some(ShortcutKey::Backspace),
        Key::Delete => Some(ShortcutKey::Delete),
        Key::Escape => Some(ShortcutKey::Escape),
        Key::Left => Some(ShortcutKey::Left),
        Key::Right => Some(ShortcutKey::Right),
        Key::Up => Some(ShortcutKey::Up),
        Key::Down => Some(ShortcutKey::Down),
        Key::Home => Some(ShortcutKey::Home),
        Key::End => Some(ShortcutKey::End),
        Key::PageUp => Some(ShortcutKey::PageUp),
        Key::PageDown => Some(ShortcutKey::PageDown),
        Key::Insert => Some(ShortcutKey::Insert),
        Key::F(n) => FunctionKeyNumber::try_new(i32::from(n)).ok().map(|number| ShortcutKey::F(FunctionKey { number })),
    }
}

fn try_shortcut(
    key: Key,
    modifiers: Modifiers,
    repeat: bool,
    seen: &Seen<'_>,
    owners: &mut Owners<'_>,
    now: Timestamp,
) -> Option<Vec<Diagnostic>> {
    let target_key = to_shortcut_key(key)?;
    let target_mods = to_contract_modifiers(modifiers);
    let shortcut = seen
        .tree
        .resolved()
        .document()
        .shortcuts
        .iter()
        .find(|s| s.modifiers == target_mods && canonical_shortcut_key(&s.key) == target_key)?;
    if repeat && !shortcut.allow_repeat {
        return Some(Vec::new());
    }
    Some(owners.commands.activate_shortcut(
        &shortcut.command,
        seen.tree,
        owners.drafts,
        now,
        owners.ids,
        owners.port,
        owners.ledger,
    ))
}

#[allow(clippy::too_many_arguments)]
fn try_control_key(
    node: &Node,
    focused: &str,
    session: &mut Option<SessionOverlay>,
    key: Key,
    modifiers: Modifiers,
    repeat: bool,
    seen: &Seen<'_>,
    owners: &mut Owners<'_>,
    now: Timestamp,
) -> Option<Vec<Diagnostic>> {
    let has_cmd_mod = modifiers.ctrl || modifiers.alt || modifiers.meta;
    match node {
        Node::Button(_) if !has_cmd_mod && matches!(key, Key::Enter | Key::Char(' ')) => {
            if repeat || !hit::is_enabled(seen.tree, focused) {
                return Some(Vec::new());
            }
            let act = Activation { node: focused.to_string(), kind: ActivationKind::Press };
            Some(owners.commands.activate(act, seen.tree, owners.drafts, now, owners.ids, owners.port, owners.ledger))
        }
        Node::Toggle(_) if !has_cmd_mod && matches!(key, Key::Enter | Key::Char(' ')) => {
            if repeat || !hit::is_enabled(seen.tree, focused) {
                return Some(Vec::new());
            }
            let act = toggle_activation(seen.tree, owners.drafts, focused.to_string());
            Some(owners.commands.activate(act, seen.tree, owners.drafts, now, owners.ids, owners.port, owners.ledger))
        }
        Node::Slider(slider)
            if !has_cmd_mod
                && matches!(
                    key,
                    Key::Left | Key::Right | Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Home | Key::End
                ) =>
        {
            if repeat || !hit::is_enabled(seen.tree, focused) {
                return Some(Vec::new());
            }
            let min = slider.min.get();
            let max = slider.max.get();
            let raw_step = slider.step.get();
            let step = if raw_step > 0.0 {
                raw_step
            } else {
                (max - min) / 100.0
            };
            let base = match current(seen.tree, Some(owners.drafts), focused, Field::Value).as_deref() {
                Some(Bound::Number(v)) if v.is_finite() => *v,
                _ => min,
            };
            let raw = match key {
                Key::Left | Key::Down => base - step,
                Key::Right | Key::Up => base + step,
                Key::PageDown => base - 10.0 * step,
                Key::PageUp => base + 10.0 * step,
                Key::Home => min,
                Key::End => max,
                _ => unreachable!(),
            };
            let Some(value) = snap_slider(slider, raw) else {
                return Some(Vec::new());
            };
            let act = Activation { node: focused.to_string(), kind: ActivationKind::Change(InputValue::Number(NumberValue { value: fin(value) })) };
            Some(owners.commands.activate(act, seen.tree, owners.drafts, now, owners.ids, owners.port, owners.ledger))
        }
        Node::Select(_)
            if !modifiers.ctrl
                && !modifiers.meta
                && ((!modifiers.alt && matches!(key, Key::Enter | Key::Char(' ') | Key::Down))
                    || (modifiers.alt && !modifiers.shift && key == Key::Down)) =>
        {
            if repeat || !hit::is_enabled(seen.tree, focused) {
                return Some(Vec::new());
            }
            Some(chooser::open(session, focused.to_string(), seen, owners))
        }
        _ => None,
    }
}

fn is_selectable_text_reachable(
    id: &String,
    seen: &Seen<'_>,
    index: &std::collections::HashMap<&String, &Node>,
    floor: usize,
) -> bool {
    !seen.rendered.hidden_by_host.contains(id)
        && seen
            .laid
            .nodes
            .iter()
            .position(|n| &n.id == id)
            .is_some_and(|pos| pos >= floor && !hit::in_ignored_subtree(seen.laid, index, pos))
        && matches!(index.get(id).copied(), Some(Node::Text(t)) if t.selectable)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn key(
    focus: &mut Focus,
    session: &mut Option<SessionOverlay>,
    press: &mut Option<Press>,
    text_selection: &mut Option<StaticTextSelection>,
    click_streak: &mut Option<ClickStreak>,
    key: Key,
    modifiers: Modifiers,
    repeat: bool,
    seen: &Seen<'_>,
    owners: &mut Owners<'_>,
    now: Timestamp,
) -> Vec<Diagnostic> {
    let surface = seen.tree.resolved().document().record_key();
    let index = seen.tree.index();

    // 1. Active IME compose on focused TextInput -> swallow.
    if let Some(focused) = focus.node()
        && matches!(index.get(focused).copied(), Some(Node::TextInput(_)))
        && owners.drafts.edit(&surface, focused).is_some_and(|e| e.compose.is_some())
    {
        return Vec::new();
    }

    // 2. Command waiting for confirmation -> swallow.
    if owners.commands.confirming().is_some() {
        return Vec::new();
    }

    let has_cmd_mod = modifiers.ctrl || modifiers.alt || modifiers.meta;
    let floor = hit::modal_floor(seen.laid, &index, &seen.rendered.hidden_by_host);

    // 2b. Escape while Slider Press::Drag, Press::PendingDrag, or Press::ItemDrag is active -> cancel
    // drag before dismissing session overlays or modals.
    if !has_cmd_mod && key == Key::Escape {
        match press.as_ref() {
            Some(Press::Drag { .. }) => {
                if !repeat
                    && let Some(Press::Drag { node, prior }) = press.take()
                {
                    owners.drafts.restore(&surface, &node, prior);
                    owners.commands.drop_pending_live(&surface, &node, StreamKind::SliderScrub);
                }
                return Vec::new();
            }
            Some(Press::PendingDrag { .. }) | Some(Press::Scrollbar { .. }) => {
                if !repeat {
                    *press = None;
                }
                return Vec::new();
            }
            Some(Press::ItemDrag { .. }) => {
                if repeat {
                    return Vec::new();
                }
                if let Some(Press::ItemDrag { source_node, cursor_at, payload, drag_cfg, .. }) = press.take()
                    && let Some(CommandRef::Id(cmd)) = &drag_cfg.on_cancel
                {
                    let (sx, sy) = sanitize_surface_coords(cursor_at);
                    let drag_payload = DragEventPayload {
                        phase: DragPhase::Cancel,
                        payload,
                        surface_x: fin(sx),
                        surface_y: fin(sy),
                        over_surface: false,
                        target: None,
                        modifiers: to_contract_modifiers(modifiers),
                    };
                    return owners.commands.activate_drag_discrete(
                        &source_node,
                        &cmd.id,
                        drag_payload,
                        seen.tree,
                        owners.drafts,
                        now,
                        owners.ids,
                        owners.port,
                        owners.ledger,
                    );
                }
                return Vec::new();
            }
            _ => {}
        }
    }

    // 3. Open SessionOverlay -> chooser scope (Escape/Tab close chooser, other keys to chooser::key).
    if session.is_some() {
        if !has_cmd_mod && key == Key::Escape {
            if !repeat {
                *session = None;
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
        if has_cmd_mod {
            return Vec::new();
        }
        return chooser::key(session, key, repeat, seen, owners, now);
    }

    // 3b. Escape while an active, reachable static TextNode selection exists -> clear selection
    // before modal dismissal. Zero-width or unreachable selections clear silently without consuming Escape.
    if !has_cmd_mod && key == Key::Escape && text_selection.is_some() {
        let active_and_reachable = text_selection.as_ref().is_some_and(|sel| {
            sel.anchor != sel.caret && is_selectable_text_reachable(&sel.node_id, seen, &index, floor)
        });
        if !repeat {
            *text_selection = None;
            *click_streak = None;
        }
        if active_and_reachable {
            return Vec::new();
        }
    }

    // 4. Escape with modal open (floor > 0) -> dismiss modal.
    if !has_cmd_mod
        && key == Key::Escape
        && let Some(m) = floor.checked_sub(1)
    {
        if repeat {
            return Vec::new();
        }
        let act = Activation { node: seen.laid.nodes[m].id.clone(), kind: ActivationKind::Press };
        return owners.commands.activate(act, seen.tree, owners.drafts, now, owners.ids, owners.port, owners.ledger);
    }

    // 5. Unmodified Tab / Shift+Tab -> focus traversal.
    if !has_cmd_mod && key == Key::Tab {
        *text_selection = None;
        *click_streak = None;
        let old = focus.node().cloned();
        focus.step(modifiers.shift, seen.laid);
        if let Some(old) = old
            && focus.node() != Some(&old)
        {
            owners.drafts.end_compose(&surface, &old);
        }
        return Vec::new();
    }

    let focused_pair = focus
        .node()
        .cloned()
        .and_then(|id| index.get(&id).copied().map(|node| (id, node)));

    // 6. Focused TextInput: Escape blurs focus; edit first; unconsumed non-AltGr Ctrl/Meta/F-key chord
    // falls through to document.shortcuts ONLY when floor == 0.
    if let Some((focused, Node::TextInput(input))) = focused_pair {
        if !has_cmd_mod && key == Key::Escape {
            if !repeat {
                focus.set(None, false);
                owners.drafts.end_compose(&surface, &focused);
            }
            return Vec::new();
        }
        if let Some(said) = text_input_key(focus, key, modifiers, repeat, input, &focused, seen, owners, now) {
            return said;
        }
        let is_altgr = modifiers.ctrl && modifiers.alt;
        let allowed_chord = !is_altgr && (modifiers.ctrl || modifiers.meta || matches!(key, Key::F(_)));
        if floor == 0
            && allowed_chord
            && let Some(said) = try_shortcut(key, modifiers, repeat, seen, owners, now)
        {
            return said;
        }
        if has_cmd_mod {
            return Vec::new();
        }
        return scroll_focused(key, floor, &focused, seen, owners);
    }

    // 6b. Active selection on a reachable selectable TextNode (when Focus is not on a TextInput).
    if let Some(sel) = text_selection.as_mut()
        && is_selectable_text_reachable(&sel.node_id, seen, &index, floor)
        && let Some(Node::Text(text_node)) = index.get(&sel.node_id).copied()
    {
        let cmd = (modifiers.ctrl || modifiers.meta) && !modifiers.alt;
        if cmd && !modifiers.shift && matches!(key, Key::Char('c' | 'C') | Key::Insert) {
            let (prepared, _) = crate::render::build_text_request(seen.tree, text_node);
            let a = edit::clamp_boundary_usize(&prepared.full_text, sel.anchor);
            let b = edit::clamp_boundary_usize(&prepared.full_text, sel.caret);
            let (lo, hi) = (a.min(b), a.max(b));
            if lo < hi
                && let Some(slice) = prepared.full_text.get(lo..hi)
                && !slice.is_empty()
            {
                *owners.clipboard = Some(slice.to_string());
            }
            return Vec::new();
        }
        if cmd && !modifiers.shift && matches!(key, Key::Char('a' | 'A')) {
            let (prepared, _) = crate::render::build_text_request(seen.tree, text_node);
            sel.anchor = 0;
            sel.caret = prepared.full_text.len();
            return Vec::new();
        }
    }

    // 7. Modal open (floor > 0) -> block document.shortcuts; focused control / scroll inside modal still runs.
    if floor > 0 {
        if let Some((focused, node)) = focused_pair {
            if let Some(said) = try_control_key(node, &focused, session, key, modifiers, repeat, seen, owners, now) {
                return said;
            }
            if !has_cmd_mod {
                return scroll_focused(key, floor, &focused, seen, owners);
            }
        }
        return Vec::new();
    }

    // 8. Non-text control with focus.visible == true: control tries first; unhandled falls through to shortcuts.
    if focus.is_visible() {
        if let Some((focused, node)) = focused_pair {
            if let Some(said) = try_control_key(node, &focused, session, key, modifiers, repeat, seen, owners, now) {
                return said;
            }
            if let Some(said) = try_shortcut(key, modifiers, repeat, seen, owners, now) {
                return said;
            }
            if !has_cmd_mod {
                return scroll_focused(key, floor, &focused, seen, owners);
            }
            return Vec::new();
        }
    }

    // 9. Non-text control with focus.visible == false (or no focused control): shortcuts try first;
    // unhandled falls through to control, then scroll_focused.
    if let Some(said) = try_shortcut(key, modifiers, repeat, seen, owners, now) {
        return said;
    }
    if let Some((focused, node)) = focused_pair {
        if let Some(said) = try_control_key(node, &focused, session, key, modifiers, repeat, seen, owners, now) {
            return said;
        }
        if !has_cmd_mod {
            return scroll_focused(key, floor, &focused, seen, owners);
        }
    }
    Vec::new()
}

#[allow(clippy::too_many_arguments)]
fn text_input_key(
    focus: &mut Focus,
    key: Key,
    modifiers: Modifiers,
    repeat: bool,
    input: &TextInputNode,
    focused: &str,
    seen: &Seen<'_>,
    owners: &mut Owners<'_>,
    now: Timestamp,
) -> Option<Vec<Diagnostic>> {
    if !hit::is_enabled(seen.tree, focused) {
        return Some(Vec::new());
    }
    let multiline = edit::effective_multiline(input);
    let is_password = input.input_kind == InputKind::Password;
    let read_only = input.read_only == Some(true);
    let has_cmd_mod = modifiers.ctrl || modifiers.alt || modifiers.meta;
    let cmd = (modifiers.ctrl || modifiers.meta) && !modifiers.alt;
    let is_submit = if multiline {
        key == Key::Enter && cmd
    } else {
        key == Key::Enter && !has_cmd_mod
    };
    if is_submit {
        focus.show_visible();
        if repeat || read_only {
            return Some(Vec::new());
        }
        edit::break_run(seen.tree, owners.drafts, focused);
        let act = Activation { node: focused.to_string(), kind: ActivationKind::Submit };
        return Some(owners.commands.activate(act, seen.tree, owners.drafts, now, owners.ids, owners.port, owners.ledger));
    }
    if multiline && key == Key::Enter && !has_cmd_mod {
        focus.show_visible();
        if !read_only && edit::apply_on_node(seen.tree, owners.drafts, focused, Op::Insert("\n")) {
            return Some(notify_text_change(focused, input, seen, owners, now));
        }
        return Some(Vec::new());
    }
    if cmd && !modifiers.shift && matches!(key, Key::Char('z' | 'Z')) {
        focus.show_visible();
        if !read_only && edit::undo(seen.tree, owners.drafts, focused) {
            return Some(notify_text_change(focused, input, seen, owners, now));
        }
        return Some(Vec::new());
    }
    if (cmd && !modifiers.shift && matches!(key, Key::Char('y' | 'Y')))
        || (cmd && modifiers.shift && matches!(key, Key::Char('z' | 'Z')))
    {
        focus.show_visible();
        if !read_only && edit::redo(seen.tree, owners.drafts, focused) {
            return Some(notify_text_change(focused, input, seen, owners, now));
        }
        return Some(Vec::new());
    }
    if cmd && !modifiers.shift && matches!(key, Key::Char('c' | 'C') | Key::Insert) {
        if !is_password
            && let Some(copied) = edit::copy(seen.tree, owners.drafts, focused)
        {
            focus.show_visible();
            *owners.clipboard = Some(copied);
        }
        return Some(Vec::new());
    }
    if cmd && !modifiers.shift && matches!(key, Key::Char('x' | 'X')) {
        if !is_password
            && !read_only
            && let Some(cut) = edit::cut(seen.tree, owners.drafts, focused)
        {
            focus.show_visible();
            *owners.clipboard = Some(cut);
            return Some(notify_text_change(focused, input, seen, owners, now));
        }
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
        Key::Backspace if !modifiers.meta => {
            if read_only {
                return Some(Vec::new());
            }
            Op::Backspace { word: modifiers.ctrl || modifiers.alt }
        }
        Key::Delete if !modifiers.meta => {
            if read_only {
                return Some(Vec::new());
            }
            Op::Delete { word: modifiers.ctrl || modifiers.alt }
        }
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
    if edit::apply_on_node(seen.tree, owners.drafts, focused, op) {
        return Some(notify_text_change(focused, input, seen, owners, now));
    }
    Some(Vec::new())
}

fn scroll_focused(key: Key, floor: usize, focused: &str, seen: &Seen<'_>, owners: &mut Owners<'_>) -> Vec<Diagnostic> {
    let Some((axis, mv)) = scroll_move(key, line_px(seen)) else {
        return Vec::new();
    };
    if let Some(pos) = seen.laid.nodes[floor..].iter().position(|n| n.id == focused) {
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
