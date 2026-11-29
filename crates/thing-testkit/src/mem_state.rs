//! `MemState`: an in-memory `StatePort`. Each provider's records live in a CultCache with the
//! contract registered, so a typed value and a raw payload meet one decode door. A payload the
//! contract refuses is never stored: the address becomes refused, and stays refused until a
//! record or a delete replaces it.
//!
//! A provider's own state (any schema outside the contract) is held per (provider, key), one record
//! per key as CultCache holds them, already decoded by `thing_state::decode` with
//! the schema's catalog member rows. A payload that decode refuses is held as a refusal.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use cultcache_rs::{
    CacheBackingStore, CultCache, CultCacheEnvelope, DatabaseEntry, SchemaCatalogMember, SingleFileMessagePackBackingStore,
    resolve_schema_entry,
};
use thing_contract::*;
use thing_state::decode;
use thing_core::port::{
    Address, Change, Entry, Interest, Lookup, Prefix, Record, Refusal, StatePort, StateValue, SubscriptionId,
};

use crate::store;

/// A contract kind the port carries.
pub trait StateKind: DatabaseEntry {
    fn record_key(&self) -> String;
    fn into_record(self) -> Record;
}

macro_rules! state_kinds {
    ($($kind:ident => $arm:ident),* $(,)?) => {
        $(impl StateKind for $kind {
            fn record_key(&self) -> String {
                $kind::record_key(self)
            }
            fn into_record(self) -> Record {
                Record::$arm(self)
            }
        })*
    };
}

state_kinds!(
    SurfaceDocument => Surface,
    CompositionDocument => Composition,
    CommandResult => Result,
    AssetCatalog => Catalog,
);

/// Run `$body` with `$t` bound to the contract kind whose schema is `$schema`, or `$none` for
/// a schema the port does not carry.
macro_rules! by_schema {
    ($schema:expr, $t:ident => $body:expr, else $none:expr) => {
        match $schema {
            SurfaceDocument::SCHEMA_NAME => {
                type $t = SurfaceDocument;
                $body
            }
            CompositionDocument::SCHEMA_NAME => {
                type $t = CompositionDocument;
                $body
            }
            CommandResult::SCHEMA_NAME => {
                type $t = CommandResult;
                $body
            }
            AssetCatalog::SCHEMA_NAME => {
                type $t = AssetCatalog;
                $body
            }
            _ => $none,
        }
    };
}

/// One call the port received.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    Read(Address),
    List(Prefix),
    Subscribe(Interest),
    Unsubscribe(SubscriptionId),
    Drain,
}

/// What a provider key holds of provider state.
#[derive(Clone)]
enum Held {
    Value { schema: SchemaId, value: StateValue },
    Refused(Refusal),
}

impl Held {
    fn schema(&self) -> &SchemaId {
        match self {
            Held::Value { schema, .. } => schema,
            Held::Refused(refusal) => &refusal.kind,
        }
    }
}

/// The schema id of the contract kind whose CultCache entry type is `entry_type`.
fn contract_schema(entry_type: &str) -> Option<&'static str> {
    [
        (SurfaceDocument::TYPE, SurfaceDocument::SCHEMA_NAME),
        (CompositionDocument::TYPE, CompositionDocument::SCHEMA_NAME),
        (CommandResult::TYPE, CommandResult::SCHEMA_NAME),
        (AssetCatalog::TYPE, AssetCatalog::SCHEMA_NAME),
    ]
    .into_iter()
    .find_map(|(entry, schema)| (entry == entry_type).then_some(schema))
}

fn is_contract(schema: &SchemaId) -> bool {
    by_schema!(schema.as_str(), _T => true, else false)
}

pub struct MemState {
    providers: HashMap<String, CultCache>,
    state: HashMap<(String, String), Held>,
    refused: HashMap<Address, Refusal>,
    interests: Vec<(SubscriptionId, Interest)>,
    next_subscription: u64,
    queue: Vec<Change>,
    calls: RefCell<Vec<Call>>,
}

impl Default for MemState {
    fn default() -> Self {
        Self::new()
    }
}

impl MemState {
    pub fn new() -> Self {
        Self {
            providers: HashMap::new(),
            state: HashMap::new(),
            refused: HashMap::new(),
            interests: Vec::new(),
            next_subscription: 0,
            queue: Vec::new(),
            calls: RefCell::new(Vec::new()),
        }
    }

    /// A state holding every document of a fixture, each under the provider that publishes it. Invocations
    /// and results are skipped: they are timeline data, not initial state. A test takes them from
    /// `Fixture::load` and puts each result with `put` at its scripted step, after core minted its
    /// invocation, and compares that invocation with the fixture's (the fixture is the expected output).
    pub fn from_fixture(fixture: crate::fixture::Fixture) -> Self {
        let set = fixture.load();
        let mut state = Self::new();
        for surface in &set.surfaces {
            state.put(&surface.provider_id, surface);
        }
        for composition in &set.compositions {
            state.put(&ProviderId::new(composition.publisher.clone()), composition);
        }
        for catalog in &set.catalogs {
            state.put(&catalog.provider_id, catalog);
        }
        state
    }

    /// Store a record under its record key at `provider`.
    pub fn put<T: StateKind>(&mut self, provider: &ProviderId, value: &T) {
        let address = Address {
            provider: provider.clone(),
            schema: SchemaId::new(T::SCHEMA_NAME),
            key: RecordKey::new(value.record_key()),
        };
        let outcome = self.cache(provider).put(address.key.as_str(), value);
        self.admit::<T>(address, outcome);
    }

    /// Store a payload under `address`; the address's schema names the contract kind. A payload
    /// the contract refuses makes the address refused.
    pub fn put_raw(&mut self, address: Address, payload: Vec<u8>) {
        by_schema!(address.schema.as_str(), T => {
            let envelope = CultCacheEnvelope {
                key: address.key.as_str().into(),
                r#type: T::TYPE.into(),
                payload,
                stored_at: store::PINNED_CLOCK.into(),
                schema_id: Some(T::SCHEMA_NAME.into()),
            };
            let outcome = self.cache(&address.provider).put_envelope::<T>(envelope);
            self.admit::<T>(address, outcome);
        }, else panic!("no contract record kind has schema {}", address.schema.as_str()))
    }

    /// Store provider state `value` under `key` at `provider`: the type's own schema and member
    /// rows decode it, as a store written by this type would.
    pub fn put_state<T: DatabaseEntry>(&mut self, provider: &ProviderId, key: &str, value: &T) {
        assert_eq!(
            T::TYPE,
            T::SCHEMA_NAME,
            "a provider state type must be registered with its entry type equal to its schema id"
        );
        let mut cache = CultCache::new();
        cache.register_entry_type::<T>().unwrap();
        let payload = cache.prepare_entry(key, value).unwrap().0.payload;
        let address = Address { provider: provider.clone(), schema: SchemaId::new(T::SCHEMA_NAME), key: RecordKey::new(key) };
        self.put_state_raw(address, payload, &T::schema_members());
    }

    /// Store an already-decoded provider-state `value` under `address`, as a port that decoded it
    /// would hand it over: for the kinds a typed record cannot hold (bytes, a float where an int is
    /// asked), which the tests of a reader feed through the one door.
    pub fn put_value(&mut self, address: Address, value: StateValue) {
        assert!(!is_contract(&address.schema), "{} is a contract kind: put", address.schema.as_str());
        let slot = (address.provider.as_str().to_string(), address.key.as_str().to_string());
        let schema = address.schema.clone();
        self.state.insert(slot, Held::Value { schema: schema.clone(), value: value.clone() });
        self.queue(Change::Upsert(Entry { address, record: Record::State { schema, value } }));
    }

    /// Store a provider-state payload under `address`, decoded with the schema's member `rows`.
    /// A payload decode refuses makes the key refused, replacing any record it held.
    pub fn put_state_raw(&mut self, address: Address, payload: Vec<u8>, rows: &[SchemaCatalogMember]) {
        assert!(!is_contract(&address.schema), "{} is a contract kind: put_raw", address.schema.as_str());
        let slot = (address.provider.as_str().to_string(), address.key.as_str().to_string());
        match decode(&payload, rows) {
            Ok(value) => {
                let schema = address.schema.clone();
                self.state.insert(slot, Held::Value { schema: schema.clone(), value: value.clone() });
                self.queue(Change::Upsert(Entry { address, record: Record::State { schema, value } }));
            }
            Err(error) => {
                let detail = format!("{}: {error}", address.schema.as_str());
                let refusal = Refusal { kind: address.schema.clone(), address, detail };
                self.state.insert(slot, Held::Refused(refusal.clone()));
                self.queue(Change::Refused(refusal));
            }
        }
    }

    /// Read a single-file store, routing each record: a contract kind to `put_raw`, anything else
    /// to `put_state_raw` with the member rows the store's own catalog publishes for its schema.
    /// The store is read from a copy, so the file and its directory are never written.
    pub fn load_store(&mut self, provider: &ProviderId, path: &Path) {
        let work = store::scratch_dir("load");
        let copy = work.join("store.cc");
        std::fs::copy(path, &copy).unwrap();
        let backing = SingleFileMessagePackBackingStore::new(&copy);
        let catalog = backing.pull_schema_catalog().unwrap();
        let mut envelopes = backing.pull_all().unwrap();
        drop(backing);
        let _ = std::fs::remove_dir_all(&work);
        envelopes.sort_by(|a, b| a.key.cmp(&b.key));
        for envelope in envelopes {
            // A store names a record's schema by its entry type: a contract kind's type maps to
            // its schema id, and any other type is the schema id of provider state.
            let key = RecordKey::new(envelope.key);
            if let Some(schema) = contract_schema(&envelope.r#type) {
                self.put_raw(Address { provider: provider.clone(), schema: SchemaId::new(schema), key }, envelope.payload);
            } else {
                let schema = envelope.schema_id.unwrap_or(envelope.r#type);
                let rows = resolve_schema_entry(&catalog, &schema).map(|entry| entry.members.clone());
                let address = Address { provider: provider.clone(), schema: SchemaId::new(schema), key };
                self.put_state_raw(address, envelope.payload, &rows.unwrap_or_default());
            }
        }
    }

    /// Remove the record or the refusal at `address`; removing nothing is not a change.
    pub fn delete(&mut self, address: &Address) {
        if !is_contract(&address.schema) {
            let slot = (address.provider.as_str().to_string(), address.key.as_str().to_string());
            if self.state.get(&slot).is_some_and(|held| held.schema() == &address.schema) {
                self.state.remove(&slot);
                self.queue(Change::Delete(address.clone()));
            }
            return;
        }
        let refused = self.refused.remove(address).is_some();
        let stored = by_schema!(address.schema.as_str(), T => {
            match self.providers.get_mut(address.provider.as_str()) {
                Some(cache) => cache.delete::<T>(address.key.as_str()).unwrap(),
                None => false,
            }
        }, else false);
        if refused || stored {
            self.queue(Change::Delete(address.clone()));
        }
    }

    /// Every call the port received, in order.
    pub fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }

    fn cache(&mut self, provider: &ProviderId) -> &mut CultCache {
        self.providers.entry(provider.as_str().to_string()).or_insert_with(store::memory)
    }

    fn admit<T: StateKind>(&mut self, address: Address, outcome: anyhow::Result<T>) {
        match outcome {
            Ok(value) => {
                self.refused.remove(&address);
                self.queue(Change::Upsert(Entry { address, record: value.into_record() }));
            }
            Err(error) => {
                // The address is now refused: an older valid record under it no longer stands.
                self.cache(&address.provider).delete::<T>(address.key.as_str()).unwrap();
                let refusal =
                    Refusal { address: address.clone(), kind: address.schema.clone(), detail: format!("{error:#}") };
                self.refused.insert(address, refusal.clone());
                self.queue(Change::Refused(refusal));
            }
        }
    }

    fn queue(&mut self, change: Change) {
        let address = match &change {
            Change::Upsert(entry) => &entry.address,
            Change::Delete(address) => address,
            Change::Refused(refusal) => &refusal.address,
        };
        if self.interests.iter().any(|(_, interest)| interest.matches(address)) {
            self.queue.push(change);
        }
    }
}

impl StatePort for MemState {
    fn read(&self, address: &Address) -> Lookup {
        self.calls.borrow_mut().push(Call::Read(address.clone()));
        if !is_contract(&address.schema) {
            return match self.state.get(&(address.provider.as_str().to_string(), address.key.as_str().to_string())) {
                Some(Held::Value { schema, value }) => Lookup::Present(Entry {
                    address: address.clone(),
                    record: Record::State { schema: schema.clone(), value: value.clone() },
                }),
                Some(Held::Refused(refusal)) => Lookup::Refused(refusal.clone()),
                None => Lookup::Absent,
            };
        }
        if let Some(refusal) = self.refused.get(address) {
            return Lookup::Refused(refusal.clone());
        }
        by_schema!(address.schema.as_str(), T => {
            let stored = self.providers.get(address.provider.as_str());
            match stored.and_then(|cache| cache.get::<T>(address.key.as_str()).expect("stored records decode")) {
                Some(value) => Lookup::Present(Entry { address: address.clone(), record: value.into_record() }),
                None => Lookup::Absent,
            }
        }, else unreachable!("is_contract admitted the schema"))
    }

    fn list(&self, prefix: &Prefix) -> Vec<Lookup> {
        self.calls.borrow_mut().push(Call::List(prefix.clone()));
        let at = |key: &str| Address {
            provider: prefix.provider.clone(),
            schema: prefix.schema.clone(),
            key: RecordKey::new(key),
        };
        let mut found: Vec<(String, Lookup)> = self
            .refused
            .values()
            .filter(|refusal| prefix.matches(&refusal.address))
            .map(|refusal| (refusal.address.key.as_str().to_string(), Lookup::Refused(refusal.clone())))
            .collect();
        if !is_contract(&prefix.schema) {
            for ((provider, key), held) in &self.state {
                if provider != prefix.provider.as_str() || !key.starts_with(&prefix.key_prefix) {
                    continue;
                }
                match held {
                    Held::Value { schema, value } if schema == &prefix.schema => {
                        let record = Record::State { schema: schema.clone(), value: value.clone() };
                        found.push((key.clone(), Lookup::Present(Entry { address: at(key), record })));
                    }
                    Held::Refused(refusal) if refusal.kind == prefix.schema => {
                        found.push((key.clone(), Lookup::Refused(refusal.clone())));
                    }
                    _ => {}
                }
            }
        } else {
            by_schema!(prefix.schema.as_str(), T => {
            if let Some(cache) = self.providers.get(prefix.provider.as_str()) {
                for (key, value) in cache.get_all_with_keys::<T>().expect("stored records decode") {
                    if key.starts_with(&prefix.key_prefix) {
                        let entry = Entry { address: at(&key), record: value.into_record() };
                        found.push((key, Lookup::Present(entry)));
                    }
                }
            }
        }, else unreachable!("is_contract admitted the schema"));
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found.into_iter().map(|(_, lookup)| lookup).collect()
    }

    fn subscribe(&mut self, interest: Interest) -> SubscriptionId {
        self.calls.borrow_mut().push(Call::Subscribe(interest.clone()));
        let id = SubscriptionId(self.next_subscription);
        self.next_subscription += 1;
        self.interests.push((id, interest));
        id
    }

    fn unsubscribe(&mut self, id: SubscriptionId) {
        self.calls.borrow_mut().push(Call::Unsubscribe(id));
        self.interests.retain(|(live, _)| *live != id);
    }

    fn drain(&mut self) -> Vec<Change> {
        self.calls.borrow_mut().push(Call::Drain);
        std::mem::take(&mut self.queue)
    }
}
