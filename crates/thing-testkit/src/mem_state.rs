//! `MemState`: an in-memory `StatePort`, the test front of `thing_state::RecordStore`. The store
//! owns every record, refusal, interest and queued change; `MemState` feeds it typed values,
//! payloads and fixtures, and logs each port call it receives.
//!
//! A typed value is encoded with the contract and admitted through the store's one decode door,
//! the door a raw payload meets. A payload the contract refuses is never stored: the address
//! becomes refused, and stays refused until a record or a delete replaces it. A provider's own
//! state (any schema outside the contract) is decoded with the schema's catalog member rows;
//! `put_value` alone bypasses that decode, for the kinds a typed record cannot hold.

use std::cell::RefCell;
use std::path::Path;

use cultcache_rs::{CacheBackingStore, CultCache, DatabaseEntry, SchemaCatalogMember, SingleFileMessagePackBackingStore, resolve_schema_entry};
use thing_contract::*;
use thing_core::port::{Address, Change, Interest, Lookup, Prefix, StatePort, StateValue, SubscriptionId};
use thing_state::{RecordStore, is_contract, verify_contract_catalog_entry};

use crate::store;

/// A contract kind the port carries.
pub trait StateKind: DatabaseEntry {
    fn record_key(&self) -> String;
}

macro_rules! state_kinds {
    ($($kind:ident),* $(,)?) => {
        $(impl StateKind for $kind {
            fn record_key(&self) -> String {
                $kind::record_key(self)
            }
        })*
    };
}

state_kinds!(SurfaceDocument, CompositionDocument, CommandResult, AssetCatalog);

/// One call the port received.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    Read(Address),
    List(Prefix),
    Subscribe(Interest),
    Unsubscribe(SubscriptionId),
    Drain,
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

pub struct MemState {
    store: RecordStore,
    calls: RefCell<Vec<Call>>,
}

impl Default for MemState {
    fn default() -> Self {
        Self::new()
    }
}

impl MemState {
    pub fn new() -> Self {
        Self { store: RecordStore::new(), calls: RefCell::new(Vec::new()) }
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
        self.put_raw(address, store::payload(value));
    }

    /// Store a payload under `address`; the address's schema names the contract kind. A payload
    /// the contract refuses makes the address refused.
    pub fn put_raw(&mut self, address: Address, payload: Vec<u8>) {
        assert!(is_contract(&address.schema), "no contract record kind has schema {}", address.schema.as_str());
        self.store.admit_contract(address, payload, store::PINNED_CLOCK, |_| Ok(()));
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
    /// asked), which the tests of a reader feed through the one door. It bypasses the decode.
    pub fn put_value(&mut self, address: Address, value: StateValue) {
        assert!(!is_contract(&address.schema), "{} is a contract kind: put", address.schema.as_str());
        self.store.admit_value(address, value);
    }

    /// Store a provider-state payload under `address`, decoded with the schema's member `rows`.
    /// A payload decode refuses makes the key refused, replacing any record it held.
    pub fn put_state_raw(&mut self, address: Address, payload: Vec<u8>, rows: &[SchemaCatalogMember]) {
        assert!(!is_contract(&address.schema), "{} is a contract kind: put_raw", address.schema.as_str());
        self.store.admit_state(address, payload, rows);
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
                let address = Address { provider: provider.clone(), schema: SchemaId::new(schema), key };
                match verify_contract_catalog_entry(&catalog, &envelope.r#type, envelope.schema_id.as_deref()) {
                    Ok(()) => self.put_raw(address, envelope.payload),
                    Err(detail) => self.store.refuse(address, detail),
                }
            } else {
                let schema = envelope.schema_id.clone().unwrap_or_else(|| envelope.r#type.clone());
                let address = Address { provider: provider.clone(), schema: SchemaId::new(&schema), key };
                if let Err(detail) =
                    verify_contract_catalog_entry(&catalog, &envelope.r#type, envelope.schema_id.as_deref())
                {
                    self.store.refuse(address, detail);
                    continue;
                }
                let rows = resolve_schema_entry(&catalog, &schema).map(|entry| entry.members.clone());
                self.put_state_raw(address, envelope.payload, &rows.unwrap_or_default());
            }
        }
    }

    /// Remove the record or the refusal at `address`; removing nothing is not a change.
    pub fn delete(&mut self, address: &Address) {
        self.store.remove(address);
    }

    /// Every call the port received, in order.
    pub fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }
}

impl StatePort for MemState {
    fn read(&self, address: &Address) -> Lookup {
        self.calls.borrow_mut().push(Call::Read(address.clone()));
        self.store.read(address)
    }

    fn list(&self, prefix: &Prefix) -> Vec<Lookup> {
        self.calls.borrow_mut().push(Call::List(prefix.clone()));
        self.store.list(prefix)
    }

    fn subscribe(&mut self, interest: Interest) -> SubscriptionId {
        self.calls.borrow_mut().push(Call::Subscribe(interest.clone()));
        self.store.subscribe(interest)
    }

    fn unsubscribe(&mut self, id: SubscriptionId) {
        self.calls.borrow_mut().push(Call::Unsubscribe(id));
        self.store.unsubscribe(id);
    }

    fn drain(&mut self) -> Vec<Change> {
        self.calls.borrow_mut().push(Call::Drain);
        self.store.drain()
    }
}
