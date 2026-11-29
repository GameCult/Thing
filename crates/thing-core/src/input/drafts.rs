//! Drafts: the one owner of every input node's uncommitted value, keyed (surface key, laid node id).
//! A value enters when the user changes an input and leaves when a result clears it or a republish
//! removes its node. Nothing else in core, and no host, keeps a second copy.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use thing_contract::{InputValue, NodeId};

use crate::bind::{Bound, BoundTree, Field};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drafts {
    values: HashMap<(String, NodeId), InputValue>,
}

impl Drafts {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, surface: &str, node: &NodeId, value: InputValue) {
        self.values.insert((surface.to_string(), node.clone()), value);
    }

    pub fn get(&self, surface: &str, node: &NodeId) -> Option<&InputValue> {
        self.values.get(&(surface.to_string(), node.clone()))
    }

    /// Put `node`'s draft back to what it was before a press wrote it: `None` leaves it with none.
    pub fn restore(&mut self, surface: &str, node: &NodeId, prior: Option<InputValue>) {
        let key = (surface.to_string(), node.clone());
        match prior {
            Some(value) => self.values.insert(key, value),
            None => self.values.remove(&key),
        };
    }

    /// Drop each draft in `held` that the table still holds with that value. A draft edited since it
    /// was held is newer than what was sent, and stays; a node with no draft is untouched.
    pub fn clear_held(&mut self, surface: &str, held: &[(NodeId, InputValue)]) {
        for (node, value) in held {
            let key = (surface.to_string(), node.clone());
            if self.values.get(&key) == Some(value) {
                self.values.remove(&key);
            }
        }
    }

    /// Keep only the drafts of `surface` whose node is in `live` (the ids of the republished tree);
    /// other surfaces' drafts stay.
    pub fn retain(&mut self, surface: &str, live: &HashSet<NodeId>) {
        self.values.retain(|(held, node), _| held != surface || live.contains(node));
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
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
