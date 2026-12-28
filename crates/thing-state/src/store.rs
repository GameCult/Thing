//! `RecordStore`: the one place a `StatePort` implementation's records, refusals, interests and
//! queued changes live. The implementation owns only where bytes come from (a test script, a
//! wire) and feeds them through `admit_contract`, `admit_state`, `refuse` and `remove`; the store
//! owns every decision after that.
//!
//! A contract kind's records live per provider in a CultCache with the contract registered, so a
//! typed value and a raw payload meet one decode door. A payload that door refuses is never
//! stored: the address becomes refused, and stays refused until a record or a removal replaces
//! it. A provider's own state (any schema outside the contract) is held per (provider, key), one
//! record per key as CultCache holds them, already decoded by [`decode`] with the schema's catalog
//! member rows; a payload `decode` refuses is held as a refusal.

use std::collections::{HashMap, HashSet};
use std::fmt;

use cultcache_rs::{CultCache, CultCacheEnvelope, CultCacheRegistry, DatabaseEntry, SchemaCatalogMember};
use thing_contract::{
    AssetCatalog, CommandResult, CompositionDocument, ProviderId, RecordKey, SchemaId, SurfaceDocument, ThingContract,
};
use thing_core::port::{
    Address, Change, Entry, Interest, Lookup, Prefix, Record, Refusal, StatePort, StateValue, SubscriptionId,
};

use crate::decode;

/// A contract kind a store carries, and the record it becomes.
trait ContractKind: DatabaseEntry {
    fn into_record(self) -> Record;
}

macro_rules! contract_kinds {
    ($($kind:ident => $arm:ident),* $(,)?) => {
        $(impl ContractKind for $kind {
            fn into_record(self) -> Record {
                Record::$arm(self)
            }
        })*
    };
}

contract_kinds!(
    SurfaceDocument => Surface,
    CompositionDocument => Composition,
    CommandResult => Result,
    AssetCatalog => Catalog,
);

/// Run `$body` with `$t` bound to the contract kind whose schema is `$schema`, or `$none` for
/// a schema the store does not carry as a contract kind.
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

/// Whether `schema` names a contract kind: one `admit_contract` decodes by type. Any other schema
/// is provider state, which arrives through `admit_state` with its member rows.
pub fn is_contract(schema: &SchemaId) -> bool {
    by_schema!(schema.as_str(), _T => true, else false)
}

/// Why [`RecordStore::register_schema`] refused a schema catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SchemaCatalogError {
    EmptySchemaId,
    ContractSchema,
    EmptyMembers,
    EmptyMemberName { slot: u32 },
    DuplicateSlot { slot: u32 },
    DuplicateMemberName { name: String },
}

impl fmt::Display for SchemaCatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptySchemaId => f.write_str("schema id cannot be empty"),
            Self::ContractSchema => f.write_str("contract schemas cannot be registered as provider state"),
            Self::EmptyMembers => f.write_str("schema catalog must declare at least one member"),
            Self::EmptyMemberName { slot } => write!(f, "member at slot {slot} has an empty name"),
            Self::DuplicateSlot { slot } => write!(f, "duplicate schema slot {slot}"),
            Self::DuplicateMemberName { name } => write!(f, "duplicate schema member name {name:?}"),
        }
    }
}

impl std::error::Error for SchemaCatalogError {}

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

#[derive(Default)]
pub struct RecordStore {
    providers: HashMap<String, CultCache>,
    schemas: HashMap<SchemaId, Vec<SchemaCatalogMember>>,
    state: HashMap<(String, String), Held>,
    refused: HashMap<Address, Refusal>,
    interests: Vec<(SubscriptionId, Interest)>,
    next_subscription: u64,
    queue: Vec<Change>,
}

impl RecordStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Store the contract-kind payload under `address`; the address's schema names the kind. A
    /// payload the contract refuses, or one `accept` refuses once decoded, makes the address
    /// refused and replaces any record it held. `accept` is how a transport refuses a record it
    /// could decode but must not take (filed under another provider's route, or under a key other
    /// than its own); it sees the decoded record and answers the refusal's detail. A schema that
    /// is not a contract kind makes the address refused too.
    pub fn admit_contract(
        &mut self,
        address: Address,
        payload: Vec<u8>,
        stored_at: &str,
        accept: impl FnOnce(&Record) -> Result<(), String>,
    ) {
        by_schema!(address.schema.as_str(), T => {
            let envelope = CultCacheEnvelope {
                key: address.key.as_str().into(),
                r#type: T::TYPE.into(),
                payload,
                stored_at: stored_at.into(),
                schema_id: Some(T::SCHEMA_NAME.into()),
            };
            let outcome = self.cache(&address.provider).put_envelope::<T>(envelope).map_err(|error| format!("{error:#}"));
            let outcome = outcome.and_then(|value| {
                let record = value.into_record();
                accept(&record).map(|()| record)
            });
            match outcome {
                Ok(record) => {
                    self.refused.remove(&address);
                    self.queue(Change::Upsert(Entry { address, record }));
                }
                Err(detail) => self.refuse(address, detail),
            }
        }, else {
            let detail = format!("{} is not a contract kind", address.schema.as_str());
            self.refuse(address, detail)
        })
    }

    /// Register the catalog member rows for a provider-state schema so subsequent
    /// [`admit_registered_state`](Self::admit_registered_state) calls decode payloads with them.
    ///
    /// Rejects empty schema ids, contract schemas, empty member lists, empty member names,
    /// duplicate slot indices, and duplicate member names. Re-registering an existing schema
    /// with a changed member list evicts stale state records under that schema (queueing
    /// `Change::Delete` for matching interests) and returns `Ok(true)`.
    pub fn register_schema(
        &mut self,
        schema: SchemaId,
        members: Vec<SchemaCatalogMember>,
    ) -> Result<bool, SchemaCatalogError> {
        if schema.as_str().is_empty() {
            return Err(SchemaCatalogError::EmptySchemaId);
        }
        if is_contract(&schema) {
            return Err(SchemaCatalogError::ContractSchema);
        }
        if members.is_empty() {
            return Err(SchemaCatalogError::EmptyMembers);
        }
        let mut seen_slots = HashSet::with_capacity(members.len());
        let mut seen_names = HashSet::with_capacity(members.len());
        for member in &members {
            if member.member_name.is_empty() {
                return Err(SchemaCatalogError::EmptyMemberName { slot: member.slot });
            }
            if !seen_slots.insert(member.slot) {
                return Err(SchemaCatalogError::DuplicateSlot { slot: member.slot });
            }
            if !seen_names.insert(member.member_name.as_str()) {
                return Err(SchemaCatalogError::DuplicateMemberName { name: member.member_name.clone() });
            }
        }
        let changed = self.schemas.get(&schema).is_some_and(|old| old != &members);
        self.schemas.insert(schema.clone(), members);
        if !changed {
            return Ok(false);
        }
        let mut removed = Vec::new();
        self.state.retain(|(provider, key), held| {
            if held.schema() == &schema {
                removed.push(Address {
                    provider: ProviderId::new(provider),
                    schema: schema.clone(),
                    key: RecordKey::new(key),
                });
                false
            } else {
                true
            }
        });
        let evicted = !removed.is_empty();
        for address in removed {
            self.queue(Change::Delete(address));
        }
        Ok(evicted)
    }

    /// Store a provider-state payload under `address` using the member rows previously registered
    /// for `address.schema` via [`register_schema`](Self::register_schema). Missing schemas pass
    /// `&[]` to [`admit_state`](Self::admit_state), which refuses with `NoMembers`.
    pub fn admit_registered_state(&mut self, address: Address, payload: Vec<u8>) {
        let rows = self.schemas.get(&address.schema).cloned().unwrap_or_default();
        self.admit_state(address, payload, &rows);
    }

    /// Store a provider-state payload under `address`, decoded with the schema's member `rows`.
    /// A payload `decode` refuses makes the key refused, replacing any record it held.
    pub fn admit_state(&mut self, address: Address, payload: Vec<u8>, rows: &[SchemaCatalogMember]) {
        match decode(&payload, rows) {
            Ok(value) => self.admit_value(address, value),
            Err(error) => {
                let detail = format!("{}: {error}", address.schema.as_str());
                self.refuse(address, detail);
            }
        }
    }

    /// Store an already-decoded provider-state `value` under `address`, as a port that decoded it
    /// would hand it over. This bypasses the decode door and is for tests: it holds kinds a typed
    /// record cannot (bytes, a float where an int is asked) that a reader's tests feed in. A
    /// contract-kind schema makes the address refused.
    pub fn admit_value(&mut self, address: Address, value: StateValue) {
        if is_contract(&address.schema) {
            let detail = format!("{} is a contract kind", address.schema.as_str());
            return self.refuse(address, detail);
        }
        let schema = address.schema.clone();
        self.state.insert(state_slot(&address), Held::Value { schema: schema.clone(), value: value.clone() });
        self.queue(Change::Upsert(Entry { address, record: Record::State { schema, value } }));
    }

    /// Hold `address` as refused with `detail`, replacing any record or refusal it held, for what
    /// a transport cannot give the store (no member rows, a wrong schema).
    pub fn refuse(&mut self, address: Address, detail: String) {
        let refusal = Refusal { kind: address.schema.clone(), address: address.clone(), detail };
        if is_contract(&address.schema) {
            // An older valid record under the address no longer stands.
            by_schema!(address.schema.as_str(), T => {
                if let Some(cache) = self.providers.get_mut(address.provider.as_str()) {
                    cache.delete::<T>(address.key.as_str()).unwrap();
                }
            }, else ());
            self.refused.insert(address, refusal.clone());
        } else {
            self.state.insert(state_slot(&address), Held::Refused(refusal.clone()));
        }
        self.queue(Change::Refused(refusal));
    }

    /// Remove the record or the refusal at `address`; removing nothing is not a change.
    pub fn remove(&mut self, address: &Address) {
        if !is_contract(&address.schema) {
            let slot = state_slot(address);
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

    /// Drop every record and refusal of `provider`'s `schema`, queueing nothing: the consumer let
    /// go of them, which is not the provider deleting them. Another schema and another provider
    /// are untouched.
    pub fn purge(&mut self, provider: &ProviderId, schema: &SchemaId) {
        if !is_contract(schema) {
            self.state.retain(|(held_provider, _), held| held_provider != provider.as_str() || held.schema() != schema);
            return;
        }
        self.refused.retain(|address, _| &address.provider != provider || &address.schema != schema);
        by_schema!(schema.as_str(), T => {
            if let Some(cache) = self.providers.get_mut(provider.as_str()) {
                for (key, _) in cache.get_all_with_keys::<T>().expect("stored records decode") {
                    cache.delete::<T>(&key).unwrap();
                }
            }
        }, else ());
    }

    /// The keys held under `provider`'s `schema`, refusals included, in key order.
    pub fn keys(&self, provider: &ProviderId, schema: &SchemaId) -> Vec<RecordKey> {
        let mut keys: Vec<String> = if is_contract(schema) {
            let mut keys: Vec<String> = self
                .refused
                .keys()
                .filter(|address| &address.provider == provider && &address.schema == schema)
                .map(|address| address.key.as_str().to_string())
                .collect();
            by_schema!(schema.as_str(), T => {
                if let Some(cache) = self.providers.get(provider.as_str()) {
                    keys.extend(cache.get_all_with_keys::<T>().expect("stored records decode").into_iter().map(|(key, _)| key));
                }
            }, else ());
            keys
        } else {
            self.state
                .iter()
                .filter(|((held_provider, _), held)| held_provider == provider.as_str() && held.schema() == schema)
                .map(|((_, key), _)| key.clone())
                .collect()
        };
        keys.sort();
        keys.into_iter().map(RecordKey::new).collect()
    }

    /// The interests live now, in subscription order.
    pub fn interests(&self) -> impl Iterator<Item = &Interest> {
        self.interests.iter().map(|(_, interest)| interest)
    }

    fn cache(&mut self, provider: &ProviderId) -> &mut CultCache {
        self.providers.entry(provider.as_str().to_string()).or_insert_with(|| {
            let mut cache = CultCache::new();
            ThingContract.register_entries(&mut cache).unwrap();
            cache
        })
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

fn state_slot(address: &Address) -> (String, String) {
    (address.provider.as_str().to_string(), address.key.as_str().to_string())
}

impl StatePort for RecordStore {
    fn read(&self, address: &Address) -> Lookup {
        if !is_contract(&address.schema) {
            return match self.state.get(&state_slot(address)) {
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
        let id = SubscriptionId(self.next_subscription);
        self.next_subscription += 1;
        self.interests.push((id, interest));
        id
    }

    fn unsubscribe(&mut self, id: SubscriptionId) {
        self.interests.retain(|(live, _)| *live != id);
    }

    fn drain(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.queue)
    }
}
