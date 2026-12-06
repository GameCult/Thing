//! Select chooser lifecycle: opening, keyboard highlight navigation, choosing through
//! `ActivationKind::Change(Choice)`, and revealing the highlighted row into `ScrollOffsets`.

use thing_contract::{ChoiceValue, InputValue, NodeId};

use super::drafts::current;
use super::event::Key;
use super::focus;
use super::pointer::{Owners, Seen};
use super::session::SessionOverlay;
use crate::bind::{Bound, Field};
use crate::command::{Activation, ActivationKind};
use crate::diagnostic::Diagnostic;
use crate::layout::LaidTree;
use crate::render::ScrollOffsets;
use crate::time::Timestamp;

/// Open a Select chooser on `select` when not refused and `Field::Options` is non-empty.
/// Replaces any open session overlay.
pub(super) fn open(
    session: &mut Option<SessionOverlay>,
    select: NodeId,
    seen: &Seen<'_>,
    owners: &mut Owners<'_>,
) -> Vec<Diagnostic> {
    if owners.commands.refuses_change(seen.tree, &select).is_some() {
        return Vec::new();
    }
    let Some(Bound::Options(options)) = seen.tree.value(&select, Field::Options) else {
        return Vec::new();
    };
    if options.is_empty() {
        return Vec::new();
    }
    let selected = match current(seen.tree, Some(owners.drafts), &select, Field::Selected).as_deref() {
        Some(Bound::Text(value)) => options.iter().position(|option| &option.value == value),
        _ => None,
    };
    let rows = options.iter().map(|option| (option.value.clone(), option.label.clone())).collect();
    owners.scroll.set(SessionOverlay::list_id_for(&select), (0.0, 0.0));
    *session = Some(SessionOverlay::select_with(select, rows, selected));
    Vec::new()
}

/// Handle a key while the Select chooser is open. Every key stays within the chooser scope.
pub(super) fn key(
    session: &mut Option<SessionOverlay>,
    key: Key,
    repeat: bool,
    seen: &Seen<'_>,
    owners: &mut Owners<'_>,
    now: Timestamp,
) -> Vec<Diagnostic> {
    let Some(active) = session.as_mut() else {
        return Vec::new();
    };
    if active.rows.is_empty() {
        return Vec::new();
    }
    let last = active.rows.len() - 1;
    match key {
        Key::Up => {
            active.highlight = active.highlight.saturating_sub(1);
            active.reveal = true;
        }
        Key::Down => {
            active.highlight = (active.highlight + 1).min(last);
            active.reveal = true;
        }
        Key::Home => {
            active.highlight = 0;
            active.reveal = true;
        }
        Key::End => {
            active.highlight = last;
            active.reveal = true;
        }
        Key::PageUp => {
            let page = page_rows(active, seen.laid);
            active.highlight = active.highlight.saturating_sub(page);
            active.reveal = true;
        }
        Key::PageDown => {
            let page = page_rows(active, seen.laid);
            active.highlight = (active.highlight + page).min(last);
            active.reveal = true;
        }
        Key::Enter | Key::Char(' ') => {
            if repeat {
                return Vec::new();
            }
            let Some((_, row)) = active.rows.get(active.highlight) else {
                return Vec::new();
            };
            let act = Activation {
                node: active.owner.clone(),
                kind: ActivationKind::Change(InputValue::Choice(ChoiceValue { value: row.value.clone() })),
            };
            *session = None;
            return owners.commands.activate(act, seen.tree, owners.drafts, now, owners.ids, owners.port, owners.ledger);
        }
        _ => {}
    }
    Vec::new()
}

/// Reveal the highlighted row inside the chooser list's `ScrollOffsets` when flagged.
pub(super) fn reveal(session: &mut SessionOverlay, laid: &LaidTree, scroll: &mut ScrollOffsets) {
    if std::mem::take(&mut session.reveal)
        && let Some((row_id, _)) = session.rows.get(session.highlight)
    {
        focus::reveal_node(laid, 0, row_id, scroll);
    }
}

fn page_rows(session: &SessionOverlay, laid: &LaidTree) -> usize {
    let list_id = SessionOverlay::list_id_for(&session.owner);
    let Some(list) = laid.nodes.iter().find(|n| n.id == list_id) else {
        return 1;
    };
    let visible_h = list.clip.map_or(list.rect.h, |clip| clip.h);
    let Some((row0_id, _)) = session.rows.first() else {
        return 1;
    };
    let Some(row0) = laid.nodes.iter().find(|n| &n.id == row0_id) else {
        return 1;
    };
    if row0.rect.h > 0.0 && visible_h > 0.0 {
        (visible_h / row0.rect.h).floor().max(1.0) as usize
    } else {
        1
    }
}
