//! A provider record's value as core sees it. Core holds no bytes and no reader of them: a state
//! port implementation decodes a record with its schema's member names (the `thing-state` crate)
//! and hands core this tree.

/// A provider record's value: closed, ordered and named, with no case folding.
#[derive(Clone, Debug, PartialEq)]
pub enum StateValue {
    Nil,
    Bool(bool),
    Int(i128),
    Float(f64),
    Text(String),
    Bytes(Vec<u8>),
    List(Vec<StateValue>),
    Record(Vec<(String, StateValue)>),
}

impl StateValue {
    /// The member of a `Record` by exact name; `None` for any other shape or a missing name.
    pub fn member(&self, name: &str) -> Option<&StateValue> {
        match self {
            StateValue::Record(members) => members.iter().find(|(member, _)| member == name).map(|(_, value)| value),
            _ => None,
        }
    }
}
