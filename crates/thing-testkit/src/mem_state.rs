//! `MemState`: an in-memory `StatePort`. Each provider's records live in a CultCache with the
//! contract registered, so a typed value and a raw payload meet one decode door. A payload the
//! contract refuses is never stored: the address becomes refused, and stays refused until a
//! record or a delete replaces it.

use std::cell::RefCell;
use std::collections::HashMap;

use cultcache_rs::{CultCache, CultCacheEnvelope, DatabaseEntry};
use thing_contract::*;
use thing_core::port::{Address, Change, Entry, Interest, Lookup, Prefix, Record, Refusal, StatePort, SubscriptionId};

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

pub struct MemState {
    providers: HashMap<String, CultCache>,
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
            refused: HashMap::new(),
            interests: Vec::new(),
            next_subscription: 0,
            queue: Vec::new(),
            calls: RefCell::new(Vec::new()),
        }
    }

    /// A state holding every document of a fixture, each under the provider that publishes it.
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

    /// Remove the record or the refusal at `address`; removing nothing is not a change.
    pub fn delete(&mut self, address: &Address) {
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
        if let Some(refusal) = self.refused.get(address) {
            return Lookup::Refused(refusal.clone());
        }
        by_schema!(address.schema.as_str(), T => {
            let stored = self.providers.get(address.provider.as_str());
            match stored.and_then(|cache| cache.get::<T>(address.key.as_str()).expect("stored records decode")) {
                Some(value) => Lookup::Present(Entry { address: address.clone(), record: value.into_record() }),
                None => Lookup::Absent,
            }
        // A schema outside the four contract arms reads Absent. Cut 4 replaces this with the provider-state
        // answer once thing2:question:provider-state-value is ruled.
        }, else Lookup::Absent)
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
        by_schema!(prefix.schema.as_str(), T => {
            if let Some(cache) = self.providers.get(prefix.provider.as_str()) {
                for (key, value) in cache.get_all_with_keys::<T>().expect("stored records decode") {
                    if key.starts_with(&prefix.key_prefix) {
                        let entry = Entry { address: at(&key), record: value.into_record() };
                        found.push((key, Lookup::Present(entry)));
                    }
                }
            }
        }, else ());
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
