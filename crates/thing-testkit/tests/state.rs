//! Provider state through MemState: decoded by name from a Rust-written store, refused from a
//! store that published no member rows, and held one record per key as CultCache holds them.

use cultcache_rs::DatabaseEntry;
use thing_contract::{ProviderId, SchemaId};
use thing_state::StateDecodeError;
use thing_core::port::{Address, Change, Entry, Interest, Lookup, Prefix, Record, StatePort, StateValue};
use thing_testkit::fixture::Fixture;
use thing_testkit::mem_state::MemState;
use thing_testkit::state::*;

use StateValue::*;

const SWARM_SCHEMA: &str = "gamecult.thing.test.swarm.v1";
const NOWHERE: &str = "gamecult.thing.test.nowhere.v1";
const PROVIDER: &str = "provider.swarm";

fn at(schema: &str, key: &str) -> Address {
    address(PROVIDER, schema, key)
}

fn prefix(schema: &str, key_prefix: &str) -> Prefix {
    Prefix { provider: ProviderId::new(PROVIDER), schema: SchemaId::new(schema), key_prefix: key_prefix.into() }
}

fn loaded(file: &str) -> MemState {
    let mut state = MemState::new();
    state.load_store(&ProviderId::new(PROVIDER), &Fixture::dir().join(file));
    state
}

fn swarm_value(id: &str, name: &str, load: f64) -> StateValue {
    Record(vec![("Id".into(), Text(id.into())), ("Name".into(), Text(name.into())), ("Load".into(), Float(load))])
}

#[test]
fn the_committed_stores_are_what_the_crate_writes() {
    assert!(!write_swarm_store().is_empty());
    assert!(!write_swarm_store_members_empty().is_empty());
}

#[test]
fn a_rust_written_store_reads_by_the_names_it_published() {
    let state = loaded(SWARM_STORE);
    let found = state.read(&at(SWARM_SCHEMA, "summary"));
    let Lookup::Present(entry) = found else { panic!("{found:?}") };
    assert_eq!(entry.address, at(SWARM_SCHEMA, "summary"));
    assert_eq!(
        entry.record,
        Record::State { schema: SchemaId::new(SWARM_SCHEMA), value: swarm_value("summary", "Swarm", 0.42) }
    );
    let Record::State { value, .. } = entry.record else { unreachable!() };
    assert_eq!(value.member("Load"), Some(&Float(0.42)));
    assert_eq!(state.read(&at(SWARM_SCHEMA, "unused")), Lookup::Absent);
    let listed = state.list(&prefix(SWARM_SCHEMA, "mind-"));
    let keys: Vec<_> = listed
        .iter()
        .map(|lookup| match lookup {
            Lookup::Present(entry) => entry.address.key.as_str().to_string(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(keys, ["mind-1", "mind-2", "mind-3"]);
}

#[test]
fn a_store_with_no_member_rows_is_refused_never_read_positionally() {
    let state = loaded(SWARM_STORE_MEMBERS_EMPTY);
    for key in ["summary", "mind-1", "mind-2", "mind-3"] {
        let found = state.read(&at(SWARM_SCHEMA, key));
        let Lookup::Refused(refusal) = found else { panic!("{key}: {found:?}") };
        assert_eq!(refusal.kind, SchemaId::new(SWARM_SCHEMA));
        assert!(refusal.detail.contains(SWARM_SCHEMA), "{}", refusal.detail);
        assert!(refusal.detail.contains(&StateDecodeError::NoMembers.to_string()), "{}", refusal.detail);
    }
    let listed = state.list(&prefix(SWARM_SCHEMA, "mind-"));
    assert_eq!(listed.len(), 3);
    assert!(listed.iter().all(|lookup| matches!(lookup, Lookup::Refused(_))), "{listed:?}");
}

#[test]
fn a_script_and_a_store_hold_the_same_records() {
    let mut scripted = MemState::new();
    script(Fixture::F01SwarmDashboard, &mut scripted);
    let stored = loaded(SWARM_STORE);
    for key in ["summary", "mind-1", "mind-2", "mind-3"] {
        assert_eq!(scripted.read(&at(SWARM_SCHEMA, key)), stored.read(&at(SWARM_SCHEMA, key)), "{key}");
    }
}

#[test]
fn another_schema_at_the_key_answers_absent() {
    let mut state = MemState::new();
    script(Fixture::F10Hostile, &mut state);
    // The swarm is held under its own schema: a state record is addressed by provider, schema and key.
    let held = address("provider.hostile", SWARM_SCHEMA, "row-1");
    let Lookup::Present(entry) = state.read(&held) else { panic!("absent") };
    let Record::State { schema, .. } = entry.record else { panic!("not state") };
    assert_eq!(schema, SchemaId::new(SWARM_SCHEMA));
    assert_eq!(state.read(&address("provider.hostile", NOWHERE, "row-1")), Lookup::Absent);
    assert_eq!(state.read(&address("provider.hostile", NOWHERE, "row-2")), Lookup::Absent);
    // A list names only the records of the schema asked for.
    let none = state.list(&Prefix {
        provider: ProviderId::new("provider.hostile"),
        schema: SchemaId::new(NOWHERE),
        key_prefix: String::new(),
    });
    assert!(none.is_empty());
}

#[test]
fn every_state_script_fills_the_provider_its_fixture_binds() {
    let mut feed = MemState::new();
    script(Fixture::F06ScrollList, &mut feed);
    let items = feed.list(&Prefix {
        provider: ProviderId::new("provider.feed"),
        schema: SchemaId::new("gamecult.thing.test.item.v1"),
        key_prefix: "item-".into(),
    });
    assert_eq!(items.len(), 1000);
    let Lookup::Present(first) = &items[0] else { panic!() };
    assert_eq!(first.address.key.as_str(), "item-0000");
    for (fixture, provider, schema, key, member) in [
        (Fixture::F03InputTarget, "provider.muninn", "target", "cursor", "Label"),
        (Fixture::F04Form, "provider.settings", "settings", "current", "Volume"),
        (Fixture::F07Plot, "provider.market", "series", "prices", "Values"),
    ] {
        let mut state = MemState::new();
        script(fixture, &mut state);
        let found = state.read(&address(provider, &format!("gamecult.thing.test.{schema}.v1"), key));
        let Lookup::Present(Entry { record: Record::State { value, .. }, .. }) = found else {
            panic!("{schema}: {found:?}")
        };
        assert!(value.member(member).is_some(), "{schema}.{member}");
    }
}

#[test]
fn a_refused_put_replaces_an_older_good_record() {
    let mut state = MemState::new();
    let key = at(SWARM_SCHEMA, "summary");
    state.subscribe(Interest::Record(key.clone()));
    let swarm = Swarm { id: "summary".into(), name: "Swarm".into(), load: 0.5 };
    state.put_state(&ProviderId::new(PROVIDER), "summary", &swarm);
    assert!(matches!(state.read(&key), Lookup::Present(_)));
    state.put_state_raw(key.clone(), vec![0xc1], &Swarm::schema_members());
    let Lookup::Refused(refusal) = state.read(&key) else { panic!("not refused") };
    assert_eq!(refusal.address, key);
    // A refusal belongs to its own schema's address, not to every schema at that key.
    assert_eq!(state.read(&at(NOWHERE, "summary")), Lookup::Absent);
    let changes = state.drain();
    assert!(matches!(changes.as_slice(), [Change::Upsert(_), Change::Refused(_)]), "{changes:?}");
    // A good record replaces the refusal.
    state.put_state(&ProviderId::new(PROVIDER), "summary", &swarm);
    assert!(matches!(state.read(&key), Lookup::Present(_)));
}

#[test]
fn delete_queues_only_under_a_matching_interest_and_only_for_what_was_held() {
    let mut state = MemState::new();
    let key = at(SWARM_SCHEMA, "summary");
    state.subscribe(Interest::Prefix(prefix(SWARM_SCHEMA, "sum")));
    let swarm = Swarm { id: "s".into(), name: "n".into(), load: 0.0 };
    state.put_state(&ProviderId::new(PROVIDER), "summary", &swarm);
    state.put_state(&ProviderId::new(PROVIDER), "mind-1", &swarm);
    state.delete(&at(NOWHERE, "summary")); // another schema's address: nothing held there
    assert!(matches!(state.read(&key), Lookup::Present(_)));
    state.delete(&key);
    state.delete(&key); // already gone
    state.delete(&at(SWARM_SCHEMA, "mind-1")); // held, but no interest
    assert_eq!(state.read(&key), Lookup::Absent);
    assert_eq!(state.read(&at(SWARM_SCHEMA, "mind-1")), Lookup::Absent);
    let changes = state.drain();
    assert!(
        matches!(changes.as_slice(), [Change::Upsert(_), Change::Delete(deleted)] if *deleted == key),
        "{changes:?}"
    );
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry)]
#[cultcache(type = "gamecult.thing.test.other", schema = "gamecult.thing.test.other.v1")]
struct TypeIsNotTheSchemaId {
    #[cultcache(key = 0)]
    id: String,
}

#[test]
#[should_panic(expected = "entry type equal to its schema id")]
fn put_state_refuses_a_type_that_is_not_its_schema_id() {
    MemState::new().put_state(&ProviderId::new(PROVIDER), "k", &TypeIsNotTheSchemaId { id: "x".into() });
}

#[test]
#[should_panic(expected = "is a contract kind")]
fn put_state_raw_refuses_a_contract_schema() {
    let mut state = MemState::new();
    state.put_state_raw(at("gamecult.thing.surface.v1", "k"), vec![0x90], &Swarm::schema_members());
}

#[test]
fn load_store_names_a_record_by_its_schema_id_when_it_has_one() {
    // The schema id the store carries is the record's schema, whatever its entry type is called.
    let dir = std::env::temp_dir().join(format!("thing-state-alias-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("alias.cc");
    let bytes = thing_testkit::store::bytes(|cache| {
        cache.register_entry_type::<Swarm>().unwrap();
        let swarm = Swarm { id: "a".into(), name: "n".into(), load: 1.0 };
        let (mut envelope, _) = cache.prepare_entry("k", &swarm).unwrap();
        envelope.stored_at = thing_testkit::store::PINNED_CLOCK.into();
        envelope.schema_id = Some("gamecult.thing.test.alias.v1".into());
        cache.put_envelope::<Swarm>(envelope).unwrap();
    });
    std::fs::write(&path, bytes).unwrap();
    let mut state = MemState::new();
    state.load_store(&ProviderId::new(PROVIDER), &path);
    let _ = std::fs::remove_dir_all(&dir);
    // No member rows are published under the alias, so the record is refused under it; read
    // by its entry type it would have decoded.
    let found = state.read(&at("gamecult.thing.test.alias.v1", "k"));
    let Lookup::Refused(refusal) = found else { panic!("{found:?}") };
    assert_eq!(refusal.kind, SchemaId::new("gamecult.thing.test.alias.v1"));
}

#[test]
fn load_store_falls_back_to_the_entry_type_when_an_envelope_has_no_schema_id() {
    // A legacy envelope array carries no schema id and no catalog: a record's schema is then its
    // entry type, which is the id a provider's state type is registered under. With no member
    // rows the record is refused, and refused under that schema.
    let dir = std::env::temp_dir().join(format!("thing-state-noschema-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("noschema.cc");
    let mut cache = thing_testkit::store::memory();
    cache.register_entry_type::<Swarm>().unwrap();
    let swarm = Swarm { id: "a".into(), name: "n".into(), load: 1.0 };
    let (mut envelope, _) = cache.prepare_entry("k", &swarm).unwrap();
    envelope.stored_at = thing_testkit::store::PINNED_CLOCK.into();
    envelope.schema_id = None;
    std::fs::write(&path, rmp_serde::to_vec_named(&vec![envelope]).unwrap()).unwrap();
    let mut state = MemState::new();
    state.load_store(&ProviderId::new(PROVIDER), &path);
    let _ = std::fs::remove_dir_all(&dir);
    let found = state.read(&at(SWARM_SCHEMA, "k"));
    let Lookup::Refused(refusal) = found else { panic!("{found:?}") };
    assert_eq!(refusal.kind, SchemaId::new(SWARM_SCHEMA));
    assert_eq!(refusal.address, at(SWARM_SCHEMA, "k"));
}
