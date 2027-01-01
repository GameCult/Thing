//! `RecordStore` through `StatePort` and its own admit, refuse, remove and purge doors: what a
//! store holds, refuses, queues and lists. Contract records are AssetCatalogs (the smallest
//! contract kind); provider state is a one-member array.

use cultcache_rs::{CultCache, CultCacheRegistry, SchemaCatalogEntry, SchemaCatalogMember};
#[cfg(feature = "store")]
use cultcache_rs::SingleFileMessagePackBackingStore;
use thing_contract::*;
use thing_core::port::{
    Address, Change, Entry, Interest, Lookup, Prefix, Record, Refusal, StatePort, StateValue, SubscriptionId,
};
use thing_state::{
    RecordStore, SchemaCatalogError, is_contract, verify_contract_catalog, verify_contract_catalog_entry,
};
#[cfg(feature = "store")]
use thing_state::verify_store_catalog;

const CATALOG: &str = AssetCatalog::SCHEMA_NAME;
const SURFACE: &str = SurfaceDocument::SCHEMA_NAME;
const STATE: &str = "gamecult.thing3.test.v1";
const CLOCK: &str = "2026-01-01T00:00:00Z";

fn address(provider: &str, schema: &str, key: &str) -> Address {
    Address { provider: provider.into(), schema: schema.into(), key: key.into() }
}

fn prefix(provider: &str, schema: &str, key_prefix: &str) -> Prefix {
    Prefix { provider: provider.into(), schema: schema.into(), key_prefix: key_prefix.into() }
}

fn catalog(provider: &str, id: &str) -> AssetCatalog {
    AssetCatalog {
        provider_id: provider.into(),
        catalog_id: Segment::try_new(id).unwrap(),
        version: Version::try_new(1).unwrap(),
        assets: vec![],
    }
}

fn payload(value: &AssetCatalog) -> Vec<u8> {
    let mut cache = CultCache::new();
    ThingContract.register_entries(&mut cache).unwrap();
    cache.prepare_entry("payload", value).unwrap().0.payload
}

fn catalog_at(provider: &str, value: &AssetCatalog) -> Address {
    address(provider, CATALOG, &value.record_key())
}

fn put(store: &mut RecordStore, provider: &str, value: &AssetCatalog) -> Address {
    let at = catalog_at(provider, value);
    store.admit_contract(at.clone(), payload(value), CLOCK, |_| Ok(()));
    at
}

/// A MessagePack array no contract kind decodes.
fn garbage() -> Vec<u8> {
    vec![0xc1]
}

fn rows() -> Vec<SchemaCatalogMember> {
    vec![SchemaCatalogMember {
        slot: 0,
        member_name: "n".into(),
        type_name: "System.Object".into(),
        is_reference: false,
        is_many: false,
        target_schema_name: None,
        is_name: false,
        index_alias: None,
    }]
}

/// The one-member array `[value]`.
fn one(value: u8) -> Vec<u8> {
    vec![0x91, value]
}

fn upsert(address: Address, record: Record) -> Change {
    Change::Upsert(Entry { address, record })
}

fn refused(lookup: &Lookup) -> &Refusal {
    let Lookup::Refused(refusal) = lookup else { panic!("not refused: {lookup:?}") };
    refusal
}

#[test]
fn a_refusing_payload_replaces_a_good_record() {
    let main = catalog("p", "main");
    let mut store = RecordStore::new();
    store.subscribe(Interest::Prefix(prefix("p", CATALOG, "")));
    let at = put(&mut store, "p", &main);
    assert!(matches!(store.read(&at), Lookup::Present(_)));
    store.drain();

    store.admit_contract(at.clone(), garbage(), CLOCK, |_| Ok(()));

    let lookup = store.read(&at);
    let refusal = refused(&lookup).clone();
    assert_eq!(refusal.address, at);
    assert_eq!(refusal.kind, CATALOG);
    assert_eq!(store.drain(), vec![Change::Refused(refusal)]);
    assert_eq!(store.list(&prefix("p", CATALOG, "")).len(), 1, "the old record no longer stands");
}

#[test]
fn a_good_record_replaces_a_refusal() {
    let main = catalog("p", "main");
    let at = catalog_at("p", &main);
    let mut store = RecordStore::new();
    store.admit_contract(at.clone(), garbage(), CLOCK, |_| Ok(()));
    assert!(matches!(store.read(&at), Lookup::Refused(_)));

    put(&mut store, "p", &main);

    assert!(matches!(store.read(&at), Lookup::Present(_)));
    assert_eq!(store.keys(&at.provider, &at.schema), vec![at.key.clone()], "held once, not also refused");
}

#[test]
fn accept_sees_the_decoded_record_and_may_pass_it() {
    let main = catalog("p", "main");
    let at = catalog_at("p", &main);
    let mut store = RecordStore::new();
    store.subscribe(Interest::Record(at.clone()));
    let mut seen = None;
    store.admit_contract(at.clone(), payload(&main), CLOCK, |record| {
        seen = Some(record.clone());
        Ok(())
    });
    assert_eq!(seen, Some(Record::Catalog(main.clone())));
    assert_eq!(store.drain(), vec![upsert(at, Record::Catalog(main))]);
}

#[test]
fn accept_refuses_after_decode() {
    let main = catalog("p", "main");
    let at = catalog_at("p", &main);
    let mut store = RecordStore::new();
    store.subscribe(Interest::Record(at.clone()));
    put(&mut store, "p", &main);
    store.drain();

    store.admit_contract(at.clone(), payload(&main), CLOCK, |_| Err("filed under another route".into()));

    let lookup = store.read(&at);
    assert_eq!(refused(&lookup).detail, "filed under another route");
    let drained = store.drain();
    assert_eq!(drained.len(), 1, "{drained:?}");
    assert!(matches!(&drained[0], Change::Refused(refusal) if refusal.detail == "filed under another route"));

    // A first-time record accept refuses is never held.
    let other = catalog("p", "other");
    let other_at = catalog_at("p", &other);
    store.admit_contract(other_at.clone(), payload(&other), CLOCK, |_| Err("no".into()));
    assert!(matches!(store.read(&other_at), Lookup::Refused(_)));
    assert_eq!(store.list(&prefix("p", CATALOG, "")).len(), 2);
}

#[test]
fn a_schema_that_is_not_a_contract_kind_is_refused_at_the_contract_door() {
    let mut store = RecordStore::new();
    let at = address("p", STATE, "row");
    store.admit_contract(at.clone(), one(1), CLOCK, |_| Ok(()));
    let lookup = store.read(&at);
    assert!(refused(&lookup).detail.contains(STATE));
    assert!(!is_contract(STATE));
    assert!(is_contract(SURFACE));
}

#[test]
fn provider_state_decodes_with_rows_and_refuses_without() {
    let mut store = RecordStore::new();
    store.subscribe(Interest::Prefix(prefix("p", STATE, "")));
    let good = address("p", STATE, "good");
    let bad = address("p", STATE, "bad");
    store.admit_state(good.clone(), one(7), &rows());
    store.admit_state(bad.clone(), one(7), &[]);

    let value = StateValue::Record(vec![("n".into(), StateValue::Int(7.into()))]);
    let record = Record::State { schema: STATE.into(), value };
    assert_eq!(store.read(&good), Lookup::Present(Entry { address: good.clone(), record: record.clone() }));
    let lookup = store.read(&bad);
    assert!(refused(&lookup).detail.starts_with(STATE), "{}", refused(&lookup).detail);
    let drained = store.drain();
    assert_eq!(drained.len(), 2, "{drained:?}");
    assert_eq!(drained[0], upsert(good.clone(), record));
    assert!(matches!(&drained[1], Change::Refused(refusal) if refusal.address == bad));

    // A refusal replaces the good record under the key.
    store.admit_state(good.clone(), vec![0xc1], &rows());
    assert!(matches!(store.read(&good), Lookup::Refused(_)));
    // The same key under another provider is another slot.
    assert_eq!(store.read(&address("q", STATE, "good")), Lookup::Absent);
}

#[test]
fn a_contract_schema_is_refused_at_the_state_doors() {
    let mut store = RecordStore::new();
    let at = address("p", CATALOG, "k");
    store.admit_state(at.clone(), one(1), &rows());
    assert!(refused(&store.read(&at)).detail.contains("contract kind"));
    let other = address("p", CATALOG, "j");
    store.admit_value(other.clone(), StateValue::Nil);
    assert!(refused(&store.read(&other)).detail.contains("contract kind"));
}

#[test]
fn admit_value_bypasses_the_decode_and_other_schemas_are_absent() {
    let mut store = RecordStore::new();
    let at = address("p", STATE, "row");
    store.admit_value(at.clone(), StateValue::Bytes(vec![1, 2].into()));
    let Lookup::Present(entry) = store.read(&at) else { panic!("present") };
    assert!(matches!(entry.record, Record::State { schema, .. } if schema == STATE));
    let asked = address("p", "gamecult.thing3.other.v1", "row");
    assert_eq!(store.read(&asked), Lookup::Absent);
}

#[test]
fn provider_state_keys_by_provider_schema_and_key_without_cross_schema_clobber() {
    let schema_a = "gamecult.thing3.test.alpha.v1";
    let schema_b = "gamecult.thing3.test.beta.v1";
    let schema_c = "gamecult.thing3.test.gamma.v1";
    let addr_a = address("p", schema_a, "main");
    let addr_b = address("p", schema_b, "main");
    let addr_c = address("p", schema_c, "main");

    let mut store = RecordStore::new();
    store.subscribe(Interest::Prefix(prefix("p", schema_a, "")));
    store.subscribe(Interest::Prefix(prefix("p", schema_b, "")));
    store.register_schema(schema_a.into(), rows()).unwrap();
    store.register_schema(schema_b.into(), rows()).unwrap();

    store.admit_registered_state_checked(addr_a.clone(), one(11)).unwrap();
    store.admit_registered_state_checked(addr_b.clone(), one(22)).unwrap();

    let expected_a = Record::State {
        schema: schema_a.into(),
        value: StateValue::Record(vec![("n".into(), StateValue::Int(11.into()))]),
    };
    let expected_b = Record::State {
        schema: schema_b.into(),
        value: StateValue::Record(vec![("n".into(), StateValue::Int(22.into()))]),
    };

    assert_eq!(store.read(&addr_a), Lookup::Present(Entry { address: addr_a.clone(), record: expected_a }));
    assert_eq!(store.read(&addr_b), Lookup::Present(Entry { address: addr_b.clone(), record: expected_b.clone() }));
    assert_eq!(store.read(&addr_c), Lookup::Absent);
    assert_eq!(store.keys("p", schema_a), vec!["main"]);
    assert_eq!(store.keys("p", schema_b), vec!["main"]);

    store.remove(&addr_a);
    assert_eq!(store.read(&addr_a), Lookup::Absent);
    assert_eq!(store.read(&addr_b), Lookup::Present(Entry { address: addr_b, record: expected_b }));
}

#[test]
fn refuse_holds_what_a_transport_states() {
    let mut store = RecordStore::new();
    store.subscribe(Interest::Prefix(prefix("p", STATE, "")));
    let at = address("p", STATE, "row");
    store.admit_state(at.clone(), one(1), &rows());
    store.drain();
    store.refuse(at.clone(), "no member rows".into());
    let lookup = store.read(&at);
    assert_eq!(refused(&lookup).detail, "no member rows");
    assert_eq!(refused(&lookup).kind, STATE);
    assert_eq!(store.drain(), vec![Change::Refused(refused(&lookup).clone())]);
}

#[test]
fn remove_is_a_change_only_when_something_is_held() {
    let main = catalog("p", "main");
    let mut store = RecordStore::new();
    store.subscribe(Interest::Prefix(prefix("p", CATALOG, "")));
    store.subscribe(Interest::Prefix(prefix("p", STATE, "")));
    let at = put(&mut store, "p", &main);
    let state_at = address("p", STATE, "row");
    store.admit_state(state_at.clone(), one(1), &rows());
    store.drain();

    store.remove(&at);
    store.remove(&state_at);
    assert_eq!(store.read(&at), Lookup::Absent);
    assert_eq!(store.read(&state_at), Lookup::Absent);
    assert_eq!(store.drain(), vec![Change::Delete(at.clone()), Change::Delete(state_at.clone())]);

    store.remove(&at);
    store.remove(&state_at);
    store.remove(&address("nobody", CATALOG, "k"));
    assert!(store.drain().is_empty());

    // A refusal is removable; the state slot answers only for its own schema.
    store.admit_contract(at.clone(), garbage(), CLOCK, |_| Ok(()));
    store.drain();
    store.remove(&at);
    assert_eq!(store.drain(), vec![Change::Delete(at)]);
    store.admit_state(state_at.clone(), one(1), &rows());
    store.drain();
    store.remove(&address("p", "gamecult.thing3.other.v1", "row"));
    assert!(store.drain().is_empty());
    assert!(matches!(store.read(&state_at), Lookup::Present(_)));
}

#[test]
fn purge_is_silent() {
    let mut store = RecordStore::new();
    store.subscribe(Interest::Prefix(prefix("p", CATALOG, "")));
    store.subscribe(Interest::Prefix(prefix("p", STATE, "")));
    let main = catalog("p", "main");
    let main_at = put(&mut store, "p", &main);
    let bad_at = address("p", CATALOG, "thing:asset_catalog:p.bad");
    store.admit_contract(bad_at.clone(), garbage(), CLOCK, |_| Ok(()));
    let theirs = catalog("q", "main");
    let theirs_at = put(&mut store, "q", &theirs);
    let state_at = address("p", STATE, "row");
    store.admit_state(state_at.clone(), one(1), &rows());
    // The same provider's other schemas and the same schema at another provider.
    let other_state = address("p", "gamecult.thing3.other.v1", "other-row");
    store.admit_state(other_state.clone(), one(1), &rows());
    let theirs_state = address("q", STATE, "row");
    store.admit_state(theirs_state.clone(), one(1), &rows());
    let surface_refused = address("p", SURFACE, "thing:surface:p.bad");
    store.admit_contract(surface_refused.clone(), garbage(), CLOCK, |_| Ok(()));
    let theirs_refused = address("q", CATALOG, "thing:asset_catalog:q.bad");
    store.admit_contract(theirs_refused.clone(), garbage(), CLOCK, |_| Ok(()));
    store.drain();

    store.purge("p", CATALOG);

    assert_eq!(store.read(&main_at), Lookup::Absent);
    assert_eq!(store.read(&bad_at), Lookup::Absent);
    assert!(matches!(store.read(&theirs_at), Lookup::Present(_)), "another provider stays");
    assert!(matches!(store.read(&state_at), Lookup::Present(_)), "another schema stays");
    assert!(matches!(store.read(&surface_refused), Lookup::Refused(_)), "another contract schema's refusal stays");
    assert!(matches!(store.read(&theirs_refused), Lookup::Refused(_)), "another provider's refusal stays");
    assert!(store.drain().is_empty(), "the consumer letting go is not the provider deleting");

    store.purge("p", STATE);
    assert_eq!(store.read(&state_at), Lookup::Absent);
    assert!(matches!(store.read(&other_state), Lookup::Present(_)), "the provider's other state schema stays");
    assert!(matches!(store.read(&theirs_state), Lookup::Present(_)), "another provider's state stays");
    assert!(store.drain().is_empty());
    // Purging what is not held, or a provider never seen, is nothing.
    store.purge("nobody", CATALOG);
    store.purge("p", SURFACE);
}

#[test]
fn keys_includes_refusals() {
    let mut store = RecordStore::new();
    let held = put(&mut store, "p", &catalog("p", "b"));
    let bad = address("p", CATALOG, "thing:asset_catalog:p.a");
    store.admit_contract(bad.clone(), garbage(), CLOCK, |_| Ok(()));
    put(&mut store, "q", &catalog("q", "c")); // another provider
    let state_at = address("p", STATE, "row");
    store.admit_state(state_at.clone(), one(1), &rows());
    store.admit_state(address("p", STATE, "bad"), one(1), &[]);
    store.admit_state(address("q", STATE, "elsewhere"), one(1), &rows()); // another provider
    store.admit_state(address("p", "gamecult.thing3.other.v1", "other-schema"), one(1), &rows()); // another schema

    let provider = "p";
    assert_eq!(store.keys(provider, CATALOG), vec![bad.key, held.key]);
    assert_eq!(store.keys(provider, STATE), vec!["bad".to_string(), "row".to_string()]);
    assert!(store.keys(provider, SURFACE).is_empty());
    assert!(store.keys("nobody", CATALOG).is_empty());
}

#[test]
fn list_returns_one_provider_and_schema_in_key_order_with_refusals() {
    let mut store = RecordStore::new();
    let b = put(&mut store, "p", &catalog("p", "b"));
    let a = address("p", CATALOG, "thing:asset_catalog:p.a");
    store.admit_contract(a.clone(), garbage(), CLOCK, |_| Ok(()));
    let c = put(&mut store, "p", &catalog("p", "c"));
    put(&mut store, "q", &catalog("q", "a")); // another provider, same schema
    store.admit_state(address("p", STATE, "thing:asset_catalog:p.0"), one(1), &rows()); // another schema, same provider
    store.admit_contract(address("p", SURFACE, "thing:asset_catalog:p.z"), garbage(), CLOCK, |_| Ok(())); // a refusal of another schema

    let listed = store.list(&prefix("p", CATALOG, "thing:"));
    let keys: Vec<&str> = listed
        .iter()
        .map(|lookup| match lookup {
            Lookup::Present(entry) => entry.address.key.as_str(),
            Lookup::Refused(refusal) => refusal.address.key.as_str(),
            Lookup::Absent => panic!("absent in a list"),
        })
        .collect();
    assert_eq!(keys, vec![a.key.as_str(), b.key.as_str(), c.key.as_str()]);
    assert!(matches!(listed[0], Lookup::Refused(_)));
    assert!(listed.iter().all(|lookup| match lookup {
        Lookup::Present(entry) => entry.address.provider.as_str() == "p" && entry.address.schema.as_str() == CATALOG,
        Lookup::Refused(refusal) => refusal.address.provider.as_str() == "p" && refusal.kind.as_str() == CATALOG,
        Lookup::Absent => false,
    }));

    // The key prefix narrows; provider state obeys the same rule.
    assert_eq!(store.list(&prefix("p", CATALOG, "thing:asset_catalog:p.b")).len(), 1);
    store.admit_state(address("p", STATE, "row-2"), one(2), &rows());
    store.admit_state(address("p", STATE, "row-1"), one(1), &rows());
    store.admit_state(address("p", STATE, "other"), one(3), &[]);
    store.admit_state(address("q", STATE, "row-0"), one(0), &rows());
    store.admit_state(address("p", "gamecult.thing3.other.v1", "row-bad"), one(0), &[]); // another schema's refusal
    let state: Vec<Lookup> = store.list(&prefix("p", STATE, "row-"));
    assert_eq!(state.len(), 2);
    assert!(matches!(&state[0], Lookup::Present(entry) if entry.address.key.as_str() == "row-1"));
    assert!(matches!(&state[1], Lookup::Present(entry) if entry.address.key.as_str() == "row-2"));
    let all = store.list(&prefix("p", STATE, ""));
    assert_eq!(all.len(), 4, "a refusal is listed with its schema's records");
    assert!(matches!(&all[0], Lookup::Refused(refusal) if refusal.address.key.as_str() == "other"));
}

#[test]
fn changes_queue_only_under_a_matching_interest_and_unsubscribing_recalls_nothing() {
    let mut store = RecordStore::new();
    put(&mut store, "p", &catalog("p", "unwatched"));
    assert!(store.drain().is_empty());

    let ids: Vec<SubscriptionId> = vec![
        store.subscribe(Interest::Prefix(prefix("p", CATALOG, "thing:"))),
        store.subscribe(Interest::Record(catalog_at("p", &catalog("p", "one")))),
    ];
    assert_eq!(ids[0], SubscriptionId(0));
    assert_eq!(ids[1], SubscriptionId(1));
    assert_eq!(store.interests().count(), 2);
    let one_at = put(&mut store, "p", &catalog("p", "one")); // matches both interests and queues once
    put(&mut store, "q", &catalog("q", "one")); // no interest
    store.unsubscribe(ids[0]);
    store.unsubscribe(ids[1]);
    assert_eq!(store.interests().count(), 0);
    assert_eq!(store.drain(), vec![upsert(one_at, Record::Catalog(catalog("p", "one")))]);
    assert!(store.drain().is_empty(), "each change drains once");
    put(&mut store, "p", &catalog("p", "two"));
    assert!(store.drain().is_empty());
    let id = store.subscribe(Interest::Prefix(prefix("p", CATALOG, "")));
    assert_eq!(id, SubscriptionId(2), "ids are never reused");
}

#[test]
fn registered_schema_decodes_admit_registered_state_and_missing_schema_refuses() {
    let mut store = RecordStore::new();
    let unregistered = address("p", "gamecult.thing3.unregistered.v1", "row-1");
    store.admit_registered_state(unregistered.clone(), one(9));
    let lookup = store.read(&unregistered);
    assert!(refused(&lookup).detail.starts_with("gamecult.thing3.unregistered.v1"));

    assert!(!store.register_schema(STATE.into(), rows()).unwrap());
    let registered = address("p", STATE, "row-2");
    store.admit_registered_state(registered.clone(), one(42));
    let expected = Record::State {
        schema: STATE.into(),
        value: StateValue::Record(vec![("n".into(), StateValue::Int(42.into()))]),
    };
    assert_eq!(store.read(&registered), Lookup::Present(Entry { address: registered, record: expected }));
}

fn member(slot: u32, name: &str) -> SchemaCatalogMember {
    SchemaCatalogMember {
        slot,
        member_name: name.into(),
        type_name: "System.Object".into(),
        is_reference: false,
        is_many: false,
        target_schema_name: None,
        is_name: false,
        index_alias: None,
    }
}

#[test]
fn register_schema_validates_catalog_and_evicts_stale_state_on_change() {
    let mut store = RecordStore::new();
    store.subscribe(Interest::Prefix(prefix("p", STATE, "")));

    assert_eq!(
        store.register_schema("".into(), vec![member(0, "a")]),
        Err(SchemaCatalogError::EmptySchemaId)
    );
    assert_eq!(
        store.register_schema(SURFACE.into(), vec![member(0, "a")]),
        Err(SchemaCatalogError::ContractSchema)
    );
    assert_eq!(
        store.register_schema(STATE.into(), vec![]),
        Err(SchemaCatalogError::EmptyMembers)
    );
    assert_eq!(
        store.register_schema(STATE.into(), vec![member(0, "")]),
        Err(SchemaCatalogError::EmptyMemberName { slot: 0 })
    );
    assert_eq!(
        store.register_schema(STATE.into(), vec![member(0, "a"), member(0, "b")]),
        Err(SchemaCatalogError::DuplicateSlot { slot: 0 })
    );
    assert_eq!(
        store.register_schema(STATE.into(), vec![member(0, "dup"), member(1, "dup")]),
        Err(SchemaCatalogError::DuplicateMemberName { name: "dup".into() })
    );

    assert!(!store.register_schema(STATE.into(), vec![member(0, "old_name")]).unwrap());
    let at = address("p", STATE, "row-1");
    let other = address("p", "gamecult.thing3.other.v1", "row-other");
    store.admit_registered_state(at.clone(), one(7));
    store.admit_value(other.clone(), StateValue::Int(1.into()));
    store.drain();

    // Identical re-registration keeps valid records untouched.
    assert!(!store.register_schema(STATE.into(), vec![member(0, "old_name")]).unwrap());
    assert!(matches!(store.read(&at), Lookup::Present(_)));

    // Invalid re-registration fails without clearing the existing schema or record.
    assert_eq!(
        store.register_schema(STATE.into(), vec![member(0, "a"), member(0, "b")]),
        Err(SchemaCatalogError::DuplicateSlot { slot: 0 })
    );
    assert!(matches!(store.read(&at), Lookup::Present(_)));

    // Changed schema evicts stale records for that schema and queues Delete, leaving other schemas alone.
    assert!(store.register_schema(STATE.into(), vec![member(0, "new_name")]).unwrap());
    assert_eq!(store.read(&at), Lookup::Absent);
    assert_eq!(store.drain(), vec![Change::Delete(at.clone())]);
    assert!(matches!(store.read(&other), Lookup::Present(_)));

    // Subsequent admission uses the new member names.
    store.admit_registered_state(at.clone(), one(99));
    let expected = Record::State {
        schema: STATE.into(),
        value: StateValue::Record(vec![("new_name".into(), StateValue::Int(99.into()))]),
    };
    assert_eq!(store.read(&at), Lookup::Present(Entry { address: at, record: expected }));

    // Verify Error + Display impls produce non-empty descriptions.
    let errs = [
        SchemaCatalogError::EmptySchemaId,
        SchemaCatalogError::ContractSchema,
        SchemaCatalogError::EmptyMembers,
        SchemaCatalogError::EmptyMemberName { slot: 1 },
        SchemaCatalogError::DuplicateSlot { slot: 2 },
        SchemaCatalogError::DuplicateMemberName { name: "x".into() },
    ];
    for err in errs {
        let e: &dyn std::error::Error = &err;
        assert!(!e.to_string().is_empty());
    }
}

#[test]
fn verify_contract_catalog_gates_thing3_contracts() {
    let entry = |schema_id: &str, schema_version: &str| SchemaCatalogEntry {
        schema_id: schema_id.into(),
        schema_name: schema_id.into(),
        schema_version: schema_version.into(),
        content_hash: schema_id.into(),
        compatible_schema_ids: vec![],
        members: vec![],
    };

    // Absent catalog entry fails closed.
    assert!(verify_contract_catalog(&[], SurfaceDocument::SCHEMA_NAME).is_err());
    assert!(verify_contract_catalog(&[], CompositionDocument::SCHEMA_NAME).is_err());

    // Wrong versions fail closed.
    let stale = vec![
        entry(SurfaceDocument::TYPE, "gamecult.thing.surface.v3"),
        entry(CompositionDocument::TYPE, "gamecult.thing.composition.v3"),
    ];
    let err_s = verify_contract_catalog(&stale, SurfaceDocument::SCHEMA_NAME).unwrap_err();
    assert!(err_s.contains("gamecult.thing.surface.v3") && err_s.contains("gamecult.thing3.surface.v1"), "{err_s}");
    let err_c = verify_contract_catalog(&stale, CompositionDocument::SCHEMA_NAME).unwrap_err();
    assert!(err_c.contains("gamecult.thing.composition.v3") && err_c.contains("gamecult.thing3.composition.v1"), "{err_c}");

    // Thing 3 v1 catalog entries pass.
    let v1 = vec![
        entry(SurfaceDocument::TYPE, "gamecult.thing3.surface.v1"),
        entry(CompositionDocument::TYPE, "gamecult.thing3.composition.v1"),
    ];
    assert_eq!(verify_contract_catalog(&v1, SurfaceDocument::SCHEMA_NAME), Ok(()));
    assert_eq!(verify_contract_catalog(&v1, CompositionDocument::SCHEMA_NAME), Ok(()));

    // All 5 contract kinds match by TYPE and SCHEMA_NAME and reject spoofed/empty schemaVersion.
    let s_ver = SurfaceDocument::schema_version();
    let c_ver = CompositionDocument::schema_version();
    let i_ver = CommandInvocation::schema_version();
    let r_ver = CommandResult::schema_version();
    let a_ver = AssetCatalog::schema_version();
    let valid_all = vec![
        entry(SurfaceDocument::TYPE, &s_ver),
        entry(CompositionDocument::TYPE, &c_ver),
        entry(CommandInvocation::TYPE, &i_ver),
        entry(CommandResult::TYPE, &r_ver),
        entry(AssetCatalog::TYPE, &a_ver),
    ];
    for key in [
        SurfaceDocument::TYPE,
        SurfaceDocument::SCHEMA_NAME,
        CompositionDocument::TYPE,
        CompositionDocument::SCHEMA_NAME,
        CommandInvocation::TYPE,
        CommandInvocation::SCHEMA_NAME,
        CommandResult::TYPE,
        CommandResult::SCHEMA_NAME,
        AssetCatalog::TYPE,
        AssetCatalog::SCHEMA_NAME,
    ] {
        assert_eq!(verify_contract_catalog(&valid_all, key), Ok(()), "valid {key}");
    }

    for bad_ver in ["v99", "", "wrong.version", "gamecult.thing3.surface.v2"] {
        let bad_all = vec![
            entry(SurfaceDocument::TYPE, bad_ver),
            entry(CompositionDocument::TYPE, bad_ver),
            entry(CommandInvocation::TYPE, bad_ver),
            entry(CommandResult::TYPE, bad_ver),
            entry(AssetCatalog::TYPE, bad_ver),
        ];
        for key in [
            SurfaceDocument::TYPE,
            SurfaceDocument::SCHEMA_NAME,
            CompositionDocument::TYPE,
            CompositionDocument::SCHEMA_NAME,
            CommandInvocation::TYPE,
            CommandInvocation::SCHEMA_NAME,
            CommandResult::TYPE,
            CommandResult::SCHEMA_NAME,
            AssetCatalog::TYPE,
            AssetCatalog::SCHEMA_NAME,
        ] {
            let err = verify_contract_catalog(&bad_all, key).unwrap_err();
            assert!(err.contains("schemaVersion mismatch"), "{key} ({bad_ver}): {err}");
        }
    }

    // C#-style sha256:... content-addressed catalog entries resolve via schema_name == T::TYPE.
    let sha_entry = |schema_id: &str, schema_name: &str, schema_version: &str| SchemaCatalogEntry {
        schema_id: schema_id.into(),
        schema_name: schema_name.into(),
        schema_version: schema_version.into(),
        content_hash: schema_id.into(),
        compatible_schema_ids: vec![],
        members: vec![],
    };
    let sha_v1 = vec![sha_entry(
        "sha256:0123456789abcdef",
        SurfaceDocument::TYPE,
        "gamecult.thing3.surface.v1",
    )];
    assert_eq!(verify_contract_catalog(&sha_v1, SurfaceDocument::TYPE), Ok(()));
    assert_eq!(
        verify_contract_catalog_entry(&sha_v1, SurfaceDocument::TYPE, Some("sha256:0123456789abcdef")),
        Ok(())
    );
    let sha_bad = vec![sha_entry(
        "sha256:fedcba9876543210",
        SurfaceDocument::TYPE,
        "gamecult.thing.surface.v3",
    )];
    assert!(verify_contract_catalog(&sha_bad, SurfaceDocument::TYPE).is_err());
    assert!(
        verify_contract_catalog_entry(&sha_bad, SurfaceDocument::TYPE, Some("sha256:fedcba9876543210"))
            .unwrap_err()
            .contains("gamecult.thing.surface.v3")
    );
}

#[test]
fn widget_manifest_rides_admit_state_and_is_not_contract() {
    assert!(!is_contract(WIDGET_MANIFEST_SCHEMA));

    let mut store = RecordStore::new();
    let addr = address("provider.widgets", WIDGET_MANIFEST_SCHEMA, WIDGET_MANIFEST_KEY);
    store.subscribe(Interest::Record(addr.clone()));

    assert_eq!(
        store.register_schema(WIDGET_MANIFEST_SCHEMA.into(), wire::schema_members::<WidgetManifest>()),
        Ok(false),
        "WidgetManifest must be allowed as provider state, never rejected as ContractSchema"
    );

    let manifest = WidgetManifest::new("provider.widgets", "Widgets")
        .add_widget(
            "main",
            "Main",
            "thing:surface:provider.widgets.main",
            WidgetSpan::s2x1(),
            None,
        )
        .unwrap();
    let bytes = manifest.encode_payload().unwrap();

    // Admit via registered 0x03 AdmitState path: must NOT be refused by store.rs:341-343.
    store.admit_registered_state(addr.clone(), bytes.clone());
    match store.read(&addr) {
        Lookup::Present(entry) => match entry.record {
            Record::State { schema, value } => {
                assert_eq!(schema, WIDGET_MANIFEST_SCHEMA);
                assert_eq!(value.member("ProviderId"), Some(&StateValue::Text("provider.widgets".into())));
            }
            other => panic!("expected Record::State, got {other:?}"),
        },
        other => panic!("expected WidgetManifest Present, got {other:?}"),
    }

    // Also admit directly via admit_state: must succeed cleanly.
    let addr2 = address("provider.widgets2", WIDGET_MANIFEST_SCHEMA, WIDGET_MANIFEST_KEY);
    store.admit_state(addr2.clone(), bytes, &wire::schema_members::<WidgetManifest>());
    assert!(matches!(store.read(&addr2), Lookup::Present(_)));

    // And verify verify_contract_catalog / verify_contract_catalog_entry leaves WidgetManifest untouched.
    assert_eq!(verify_contract_catalog(&[], WIDGET_MANIFEST_SCHEMA), Ok(()));
    assert_eq!(verify_contract_catalog_entry(&[], WIDGET_MANIFEST_SCHEMA, None), Ok(()));
}

#[cfg(feature = "store")]
#[test]
fn verify_store_catalog_validates_thing3_and_rejects_spoofed_sha256_store() {
    let dir = std::env::temp_dir().join(format!("thing-state-verify-store-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let valid_path = dir.join("thing3-valid.cc");
    let mut cache = CultCache::new();
    ThingContract.register_entries(&mut cache).unwrap();
    cache.add_generic_backing_store(SingleFileMessagePackBackingStore::new(&valid_path)).unwrap();
    cache.pull_all_backing_stores().unwrap();
    let cat = catalog("provider.a", "icons");
    let (mut env, _) = cache.prepare_entry(&cat.record_key(), &cat).unwrap();
    env.stored_at = CLOCK.into();
    cache.put_envelope::<AssetCatalog>(env).unwrap();
    drop(cache);

    let valid_backing = SingleFileMessagePackBackingStore::new(&valid_path);
    assert!(verify_store_catalog(&valid_backing).is_ok());
    drop(valid_backing);

    let spoofed_path = dir.join("spoofed.cc");
    type WireCat = (String, String, String, String, String, Vec<String>, Vec<SchemaCatalogMember>);
    type WireRec = (String, String, String, Vec<u8>);
    let wire_store: (String, Vec<WireCat>, Vec<WireRec>) = (
        "cultcache.store.v1".into(),
        vec![(
            "sha256:spoofed".into(),
            SurfaceDocument::TYPE.into(),
            "v99".into(),
            "sha256:spoofed".into(),
            "{}".into(),
            vec![],
            vec![],
        )],
        vec![],
    );
    std::fs::write(&spoofed_path, rmp_serde::to_vec(&wire_store).unwrap()).unwrap();
    let spoofed_backing = SingleFileMessagePackBackingStore::new(&spoofed_path);
    let err = verify_store_catalog(&spoofed_backing).unwrap_err();
    assert!(err.contains("schemaVersion mismatch") && err.contains("v99"), "{err}");
    drop(spoofed_backing);

    let _ = std::fs::remove_dir_all(&dir);
}
