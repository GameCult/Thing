//! Drafts: the one owner of every input node's uncommitted value, keyed (surface key, laid node id).
//! A value enters when the user changes an input and leaves when a result clears it or a republish
//! removes its node. Nothing else in core, and no host, keeps a second copy.

use std::collections::{HashMap, HashSet};

use thing_contract::{InputValue, NodeId};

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
