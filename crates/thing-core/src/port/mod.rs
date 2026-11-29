//! What core may ask of state. The port reads and queues changes; nothing in it writes, and
//! it never awaits: core drains queued changes inside its frame.

pub mod ledger;
pub mod state;

pub use ledger::Ledger;
pub use state::StateValue;

use thing_contract::{AssetCatalog, CommandResult, CompositionDocument, ProviderId, RecordKey, SchemaId, SurfaceDocument};

/// One record: the provider that holds it, its schema and its key.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Address {
    pub provider: ProviderId,
    pub schema: SchemaId,
    pub key: RecordKey,
}

/// Every record of one provider and schema whose key starts with `key_prefix`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Prefix {
    pub provider: ProviderId,
    pub schema: SchemaId,
    pub key_prefix: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Interest {
    Record(Address),
    Prefix(Prefix),
}

impl Prefix {
    pub fn matches(&self, address: &Address) -> bool {
        self.provider == address.provider
            && self.schema == address.schema
            && address.key.as_str().starts_with(&self.key_prefix)
    }
}

impl Interest {
    /// Whether a change at `address` is of interest.
    pub fn matches(&self, address: &Address) -> bool {
        match self {
            Interest::Record(record) => record == address,
            Interest::Prefix(prefix) => prefix.matches(address),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SubscriptionId(pub u64);

/// A record the port carries, decoded: a contract kind, or a provider's state by its schema's
/// member names. `State::schema` is the schema the record is stored under, which is not the
/// one asked for when the key holds a record of another.
#[derive(Clone, Debug, PartialEq)]
pub enum Record {
    Surface(SurfaceDocument),
    Composition(CompositionDocument),
    Result(CommandResult),
    Catalog(AssetCatalog),
    State { schema: SchemaId, value: StateValue },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub address: Address,
    pub record: Record,
}

/// A record the contract refused. `detail` is the decoder's message, which never carries a
/// value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub address: Address,
    pub kind: SchemaId,
    pub detail: String,
}

/// The answer for one address. A refusal is never absence.
#[derive(Clone, Debug, PartialEq)]
pub enum Lookup {
    Present(Entry),
    Absent,
    Refused(Refusal),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Upsert(Entry),
    Delete(Address),
    Refused(Refusal),
}

/// Core's view of state. Object safe, and no method writes.
pub trait StatePort {
    fn read(&self, address: &Address) -> Lookup;

    /// One lookup per record under the prefix, in key order, refusals included. Every lookup is of
    /// the prefix's one provider and schema: a record of another schema is never listed (the
    /// `Binder` relies on this; its own other-schema refusal is only a guard).
    fn list(&self, prefix: &Prefix) -> Vec<Lookup>;

    fn subscribe(&mut self, interest: Interest) -> SubscriptionId;

    fn unsubscribe(&mut self, id: SubscriptionId);

    /// Every change since the last drain that some interest matched when it happened, in mutation
    /// order (unsubscribing does not recall changes already queued),
    /// each once.
    fn drain(&mut self) -> Vec<Change>;
}

/// Where core gets the 16 random bytes of an invocation id. Core sets the UUID version and
/// variant bits itself, so a source need only be unpredictable; a test source is a script or a counter.
pub trait IdSource {
    fn fill(&mut self, bytes: &mut [u8; 16]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(provider: &str, schema: &str, key: &str) -> Address {
        Address { provider: ProviderId::new(provider), schema: SchemaId::new(schema), key: RecordKey::new(key) }
    }

    fn prefix(provider: &str, schema: &str, key_prefix: &str) -> Prefix {
        Prefix { provider: ProviderId::new(provider), schema: SchemaId::new(schema), key_prefix: key_prefix.into() }
    }

    #[test]
    fn a_prefix_matches_provider_schema_and_key_prefix_together() {
        let under = prefix("p", "s", "row-");
        assert!(under.matches(&address("p", "s", "row-1")));
        assert!(under.matches(&address("p", "s", "row-")));
        assert!(!under.matches(&address("q", "s", "row-1")));
        assert!(!under.matches(&address("p", "t", "row-1")));
        assert!(!under.matches(&address("p", "s", "col-1")));
        assert!(!under.matches(&address("p", "s", "ro")));
    }

    #[test]
    fn a_record_interest_matches_only_its_address() {
        let interest = Interest::Record(address("p", "s", "k"));
        assert!(interest.matches(&address("p", "s", "k")));
        assert!(!interest.matches(&address("p", "s", "k2")));
        assert!(!interest.matches(&address("q", "s", "k")));
        assert!(Interest::Prefix(prefix("p", "s", "k")).matches(&address("p", "s", "k2")));
        assert!(!Interest::Prefix(prefix("p", "s", "k")).matches(&address("p", "s", "j")));
    }
}
