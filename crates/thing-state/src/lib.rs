//! The one by-name decode of a provider record, and the store that holds what it admits. A state
//! port implementation (`MemState` now, thing-mesh next) calls `decode` with the record's payload
//! and the catalog member rows of its schema; core never sees bytes. The catalog names only a
//! document's top-level members, so below that level a payload decodes by its own shape.
//!
//! [`RecordStore`] is the one place a `StatePort` implementation's records, refusals, interests
//! and queued changes live, fed by the implementation's own source (a test script or a wire).
//! `RecordStore::admit_value` bypasses the decode door and is for tests only.
//!
//! Registration contract: a provider's state record type must be registered with its entry type
//! equal to its schema id (`TYPE == SCHEMA_NAME`). A CultCache store names a record's schema by
//! its entry type, so the id a `Bind` names is the id the store holds only when the two are one
//! string; the member rows a reader finds are the rows published under that id.

mod store;

pub use store::{
    RecordStore, SchemaCatalogError, StateAdmitError, is_contract, verify_contract_catalog,
    verify_contract_catalog_entry, verify_contract_version,
};
#[cfg(feature = "store")]
pub use store::verify_store_catalog;

use std::cell::RefCell;
use std::collections::HashSet;
use std::fmt;
use std::io::Cursor;

use cultcache_rs::{SchemaCatalogMember, check_payload_depth};
use thing_core::port::StateValue;
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};

/// Why a payload is not a `StateValue`. Display names slots, counts and positions, never a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StateDecodeError {
    /// The schema published no member rows: a reader cannot name what the writer did not publish.
    NoMembers,
    NotARecord,
    TrailingBytes { count: usize },
    TooDeep,
    UndescribedSlot { slot: usize },
    DuplicateKey { position: usize },
    Extension,
    Malformed,
}

impl fmt::Display for StateDecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoMembers => f.write_str("the schema published no member rows, so its members cannot be named"),
            Self::NotARecord => f.write_str("the payload is not one MessagePack array"),
            Self::TrailingBytes { count } => write!(f, "{count} bytes follow the record"),
            Self::TooDeep => f.write_str("the payload nests deeper than CultCache admits"),
            Self::UndescribedSlot { slot } => write!(f, "slot {slot} holds a value no member row names"),
            Self::DuplicateKey { position } => write!(f, "the map repeats a key at entry {position}"),
            Self::Extension => f.write_str("the payload holds a MessagePack extension value"),
            Self::Malformed => f.write_str("the payload is not well-formed MessagePack"),
        }
    }
}

impl std::error::Error for StateDecodeError {}

/// Decode `payload`, one MessagePack array, into a `StateValue::Record` of the rows' member
/// names in slot order. A row whose slot lies past the array's end is `Nil`; a non-nil element at
/// a slot no row names is refused. An empty row list is refused.
pub fn decode(payload: &[u8], members: &[SchemaCatalogMember]) -> Result<StateValue, StateDecodeError> {
    if members.is_empty() {
        return Err(StateDecodeError::NoMembers);
    }
    check_payload_depth(payload).map_err(|_| StateDecodeError::TooDeep)?;
    let failure = RefCell::new(None);
    let mut reader = rmp_serde::Deserializer::new(Cursor::new(payload));
    let value = match (Shape { failure: &failure }).deserialize(&mut reader) {
        Ok(value) => value,
        Err(_) => return Err(failure.into_inner().unwrap_or(StateDecodeError::Malformed)),
    };
    let StateValue::List(elements) = value else { return Err(StateDecodeError::NotARecord) };
    let count = payload.len() - reader.position() as usize;
    if count != 0 {
        return Err(StateDecodeError::TrailingBytes { count });
    }
    let described: HashSet<usize> = members.iter().map(|row| row.slot as usize).collect();
    if let Some(slot) =
        elements.iter().enumerate().position(|(slot, value)| !described.contains(&slot) && *value != StateValue::Nil)
    {
        return Err(StateDecodeError::UndescribedSlot { slot });
    }
    let mut rows: Vec<&SchemaCatalogMember> = members.iter().collect();
    rows.sort_by_key(|row| row.slot);
    Ok(StateValue::Record(
        rows.into_iter()
            .map(|row| (row.member_name.clone(), elements.get(row.slot as usize).cloned().unwrap_or(StateValue::Nil)))
            .collect(),
    ))
}

/// The shape of a payload below the catalog's reach. A semantic refusal is parked in `failure`
/// and surfaces as the serde error that unwinds the walk.
#[derive(Clone, Copy)]
struct Shape<'a> {
    failure: &'a RefCell<Option<StateDecodeError>>,
}

impl Shape<'_> {
    fn refuse<E: de::Error>(&self, error: StateDecodeError) -> E {
        self.failure.borrow_mut().get_or_insert(error);
        E::custom("refused")
    }
}

impl<'de> DeserializeSeed<'de> for Shape<'_> {
    type Value = StateValue;

    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<StateValue, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Shape<'_> {
    type Value = StateValue;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a MessagePack value")
    }

    fn visit_unit<E: de::Error>(self) -> Result<StateValue, E> {
        Ok(StateValue::Nil)
    }

    fn visit_none<E: de::Error>(self) -> Result<StateValue, E> {
        Ok(StateValue::Nil)
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<StateValue, E> {
        Ok(StateValue::Bool(value))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<StateValue, E> {
        Ok(StateValue::Int(value.into()))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<StateValue, E> {
        Ok(StateValue::Int(value.into()))
    }

    fn visit_f32<E: de::Error>(self, value: f32) -> Result<StateValue, E> {
        Ok(StateValue::Float(value.into()))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<StateValue, E> {
        Ok(StateValue::Float(value))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<StateValue, E> {
        Ok(StateValue::Text(value.into()))
    }

    fn visit_bytes<E: de::Error>(self, value: &[u8]) -> Result<StateValue, E> {
        Ok(StateValue::Bytes(value.into()))
    }

    fn visit_newtype_struct<D: de::Deserializer<'de>>(self, _: D) -> Result<StateValue, D::Error> {
        // rmp-serde presents an extension value as a newtype struct.
        Err(self.refuse(StateDecodeError::Extension))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<StateValue, A::Error> {
        let mut elements = Vec::new();
        while let Some(element) = seq.next_element_seed(self)? {
            elements.push(element);
        }
        Ok(StateValue::List(elements))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<StateValue, A::Error> {
        let mut entries: Vec<(StateValue, StateValue)> = Vec::new();
        while let Some(key) = map.next_key_seed(self)? {
            let value = map.next_value_seed(self)?;
            entries.push((key, value));
        }
        if entries.iter().all(|(key, _)| matches!(key, StateValue::Text(_))) {
            let mut seen = HashSet::new();
            let mut members = Vec::with_capacity(entries.len());
            for (position, (key, value)) in entries.into_iter().enumerate() {
                let StateValue::Text(name) = key else { unreachable!("every key is text") };
                if !seen.insert(name.clone()) {
                    return Err(self.refuse(StateDecodeError::DuplicateKey { position }));
                }
                members.push((name, value));
            }
            Ok(StateValue::Record(members))
        } else {
            Ok(StateValue::List(entries.into_iter().map(|(key, value)| StateValue::List(vec![key, value])).collect()))
        }
    }
}
