//! Drafts: the one owner of every input node's uncommitted value, keyed (surface key, laid node id).
//! A value enters when the user changes an input and leaves when a result clears it or a republish
//! removes its node. Nothing else in core, and no host, keeps a second copy.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};

use thing_contract::{InputValue, NodeId};

use crate::bind::{Bound, BoundTree, Field};

/// Maximum number of undo (and redo) snapshots kept per `TextInput` row.
pub(crate) const HISTORY_LIMIT: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub(crate) value: Option<String>,
    pub(crate) anchor: u32,
    pub(crate) focus: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunKind {
    Insert,
    Backspace,
    Delete,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct History {
    pub(crate) undo: VecDeque<Snapshot>,
    pub(crate) redo: VecDeque<Snapshot>,
    pub(crate) run: Option<RunKind>,
}

impl History {
    pub(crate) fn push_undo(&mut self, snap: Snapshot) {
        self.undo.push_back(snap);
        if self.undo.len() > HISTORY_LIMIT {
            self.undo.pop_front();
        }
    }

    pub(crate) fn push_redo(&mut self, snap: Snapshot) {
        self.redo.push_back(snap);
        if self.redo.len() > HISTORY_LIMIT {
            self.redo.pop_front();
        }
    }

    pub(crate) fn break_run(&mut self) {
        self.run = None;
    }

    pub(crate) fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.run = None;
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Compose {
    pub(crate) text: String,
    pub(crate) cursor: Option<(u32, u32)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Edit {
    pub(crate) anchor: u32,
    pub(crate) focus: u32,
    pub(crate) compose: Option<Compose>,
    pub(crate) view: (f32, f32),
    pub(crate) goal_x: Option<f32>,
    pub(crate) history: History,
}

impl Edit {
    pub(crate) fn at_end(text: &str) -> Self {
        let end = text.len() as u32;
        Self { anchor: end, focus: end, compose: None, view: (0.0, 0.0), goal_x: None, history: History::default() }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Row {
    value: Option<InputValue>,
    edit: Option<Edit>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drafts {
    rows: HashMap<(String, NodeId), Row>,
}

impl Drafts {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, surface: &str, node: &NodeId, value: InputValue) {
        self.rows.entry((surface.to_string(), node.clone())).or_default().value = Some(value);
    }

    pub fn get(&self, surface: &str, node: &NodeId) -> Option<&InputValue> {
        self.rows.get(&(surface.to_string(), node.clone())).and_then(|row| row.value.as_ref())
    }

    /// Put `node`'s draft back to an earlier value (from a cancelled press, undo, or redo): `None` leaves it with none.
    pub fn restore(&mut self, surface: &str, node: &NodeId, prior: Option<InputValue>) {
        let key = (surface.to_string(), node.clone());
        match prior {
            Some(value) => {
                self.rows.entry(key).or_default().value = Some(value);
            }
            None => {
                if let Some(row) = self.rows.get_mut(&key) {
                    row.value = None;
                    if row.edit.is_none() {
                        self.rows.remove(&key);
                    }
                }
            }
        }
    }

    /// Drop each draft in `held` that the table still holds with that value. A draft edited since it
    /// was held is newer than what was sent, and stays; a node with no draft is untouched.
    /// Clearing a matching draft also clears its edit history so undo cannot resurrect sent state.
    pub fn clear_held(&mut self, surface: &str, held: &[(NodeId, InputValue)]) {
        for (node, value) in held {
            let key = (surface.to_string(), node.clone());
            if let Some(row) = self.rows.get_mut(&key)
                && row.value.as_ref() == Some(value)
            {
                row.value = None;
                if let Some(edit) = &mut row.edit {
                    edit.history.clear();
                }
                if row.edit.is_none() {
                    self.rows.remove(&key);
                }
            }
        }
    }

    /// Keep only the drafts of `surface` whose node is in `live` (the ids of the republished tree);
    /// other surfaces' drafts stay.
    pub fn retain(&mut self, surface: &str, live: &HashSet<NodeId>) {
        self.rows.retain(|(held, node), _| held != surface || live.contains(node));
    }

    /// Drop all drafts and edit buffers across every surface.
    pub fn clear(&mut self) {
        self.rows.clear();
    }

    /// Drop `Edit` (and its history) on any row of `surface` where `keep(node)` is false (e.g. a
    /// node whose kind changed away from `TextInput`), removing the row if no draft value remains.
    pub(crate) fn retain_edits(&mut self, surface: &str, mut keep: impl FnMut(&NodeId) -> bool) {
        self.rows.retain(|(held, node), row| {
            if held != surface || keep(node) {
                return true;
            }
            row.edit = None;
            row.value.is_some()
        });
    }

    pub fn len(&self) -> usize {
        self.rows.values().filter(|row| row.value.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(crate) fn edit(&self, surface: &str, node: &NodeId) -> Option<&Edit> {
        self.rows.get(&(surface.to_string(), node.clone())).and_then(|row| row.edit.as_ref())
    }

    pub(crate) fn edit_mut(&mut self, surface: &str, node: &NodeId) -> Option<&mut Edit> {
        self.rows.get_mut(&(surface.to_string(), node.clone())).and_then(|row| row.edit.as_mut())
    }

    pub(crate) fn set_edit(&mut self, surface: &str, node: &NodeId, edit: Option<Edit>) {
        let key = (surface.to_string(), node.clone());
        match edit {
            Some(edit) => {
                self.rows.entry(key).or_default().edit = Some(edit);
            }
            None => {
                if let Some(row) = self.rows.get_mut(&key) {
                    row.edit = None;
                    if row.value.is_none() {
                        self.rows.remove(&key);
                    }
                }
            }
        }
    }

    pub(crate) fn end_compose(&mut self, surface: &str, node: &NodeId) {
        if let Some(edit) = self.edit_mut(surface, node) {
            edit.compose = None;
            edit.history.break_run();
        }
    }
}

/// What a node's site currently shows: the draft over the bound value. The one place that rule is
/// written, read by render (through its `Session`) and by pointer input (a Toggle flips what is shown).
/// Only a draft of the site's own kind counts: a Number draft in a TextInput shows as its number.
pub fn current<'a>(tree: &'a BoundTree, drafts: Option<&'a Drafts>, node: &NodeId, field: Field) -> Option<Cow<'a, Bound>> {
    let draft = drafts.and_then(|drafts| drafts.get(&tree.resolved().document().record_key(), node));
    let shown = match (field, draft) {
        (Field::Checked, Some(InputValue::Bool(held))) => Some(Bound::Bool(held.value)),
        (Field::Value, Some(InputValue::Number(held))) => Some(Bound::Number(held.value)),
        (Field::Selected, Some(InputValue::Choice(held))) => Some(Bound::Text(held.value.clone())),
        (Field::Initial, Some(InputValue::Text(held))) => Some(Bound::Text(held.value.clone())),
        (Field::Initial, Some(InputValue::Number(held))) => Some(Bound::Text(held.value.to_string())),
        _ => None,
    };
    match shown {
        Some(bound) => Some(Cow::Owned(bound)),
        None => tree.value(node, field).map(Cow::Borrowed),
    }
}
