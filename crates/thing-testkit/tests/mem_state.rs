//! MemState as core sees it: through `StatePort`, with its own put and delete as the only
//! writers.

use std::path::PathBuf;

use thing_contract::*;
use thing_core::port::{Address, Change, Entry, Interest, Lookup, Prefix, Record, StatePort, SubscriptionId};
use thing_testkit::build::*;
use thing_testkit::golden;
use thing_testkit::mem_state::{Call, MemState};

const SURFACE: &str = "gamecult.thing.surface";
const COMPOSITION: &str = "gamecult.thing.composition";
const RESULT: &str = "gamecult.thing.command_result.v1";
const CATALOG: &str = "gamecult.thing.asset_catalog.v1";
// A value that must never appear in a refusal; node-unknown-arm.bin carries it.
const CANARY: &str = "CANARY-7f3a91c2";

fn provider(name: &str) -> ProviderId {
    ProviderId::new(name)
}

fn address(provider_name: &str, schema: &str, key: &str) -> Address {
    Address { provider: provider(provider_name), schema: SchemaId::new(schema), key: RecordKey::new(key) }
}

fn prefix(provider_name: &str, schema: &str, key_prefix: &str) -> Prefix {
    Prefix { provider: provider(provider_name), schema: SchemaId::new(schema), key_prefix: key_prefix.into() }
}

fn surface(provider_name: &str, label: &str) -> SurfaceDocument {
    SurfaceDocument {
        provider_id: provider(provider_name),
        label: seg(label),
        version: ver(1),
        title: label.into(),
        root: boxed("root", vec![]),
        commands: vec![],
        shortcuts: vec![],
    }
}

fn composition(publisher: &str, name: &str) -> CompositionDocument {
    CompositionDocument {
        publisher: publisher.into(),
        name: seg(name),
        version: ver(1),
        params: vec![],
        body: boxed("body", vec![]),
    }
}

fn catalog(provider_name: &str, id: &str) -> AssetCatalog {
    AssetCatalog { provider_id: provider(provider_name), catalog_id: seg(id), version: ver(1), assets: vec![] }
}

fn surface_at(provider_name: &str, value: &SurfaceDocument) -> Address {
    address(provider_name, SURFACE, &value.record_key())
}

fn unknown_arm() -> Vec<u8> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../thing-contract/tests/goldens");
    golden::read(&dir, "node-unknown-arm.bin")
}

fn unknown_arm_v2() -> Vec<u8> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../thing-contract/tests/goldens");
    golden::read(&dir, "node-v2-unknown-arm.bin")
}

#[test]
fn port_is_object_safe() {
    let one = surface("provider.a", "one");
    let mut state = MemState::new();
    state.put(&provider("provider.a"), &one);
    let port: &mut dyn StatePort = &mut state;
    let id = port.subscribe(Interest::Record(surface_at("provider.a", &one)));
    assert!(matches!(port.read(&surface_at("provider.a", &one)), Lookup::Present(_)));
    assert_eq!(port.list(&prefix("provider.a", SURFACE, "thing:")).len(), 1);
    port.unsubscribe(id);
    assert!(port.drain().is_empty());
    let boxed: Box<dyn StatePort> = Box::new(MemState::new());
    assert_eq!(boxed.read(&address("provider.a", SURFACE, "k")), Lookup::Absent);
}

#[test]
fn a_refusal_is_not_absence() {
    let main = surface("provider.a", "main");
    let at = surface_at("provider.a", &main);
    assert_eq!(at.key.as_str(), "thing:surface:provider.a.main");
    let mut state = MemState::new();
    state.subscribe(Interest::Prefix(prefix("provider.a", SURFACE, "thing:")));

    state.put_raw(at.clone(), unknown_arm());

    let drained = state.drain();
    assert_eq!(drained.len(), 1, "one change: {drained:?}");
    let Change::Refused(refusal) = &drained[0] else { panic!("not a refusal: {drained:?}") };
    assert_eq!(refusal.address, at);
    assert_eq!(refusal.kind, SchemaId::new(SURFACE));
    assert!(refusal.detail.contains(at.key.as_str()), "the detail names the key: {}", refusal.detail);
    assert!(!refusal.detail.contains(CANARY), "the detail echoed a value: {}", refusal.detail);
    assert_eq!(state.read(&at), Lookup::Refused(refusal.clone()));
    assert_eq!(state.list(&prefix("provider.a", SURFACE, "thing:")), vec![Lookup::Refused(refusal.clone())]);

    // A v2 unknown-arm (arm 15) payload is likewise refused without echoing the CANARY.
    state.put_raw(at.clone(), unknown_arm_v2());
    let drained_v2 = state.drain();
    assert_eq!(drained_v2.len(), 1, "one change for v2 unknown arm: {drained_v2:?}");
    let Change::Refused(refusal_v2) = &drained_v2[0] else { panic!("not a refusal: {drained_v2:?}") };
    assert_eq!(refusal_v2.address, at);
    assert_eq!(refusal_v2.kind, SchemaId::new(SURFACE));
    assert!(refusal_v2.detail.contains(at.key.as_str()), "the detail names the key: {}", refusal_v2.detail);
    assert!(!refusal_v2.detail.contains(CANARY), "the detail echoed a value: {}", refusal_v2.detail);

    // A valid record replaces the refusal; a refusal over a valid record leaves the address
    // refused, not the older record.
    state.put(&provider("provider.a"), &main);
    assert!(matches!(state.read(&at), Lookup::Present(_)));
    state.put_raw(at.clone(), unknown_arm());
    assert!(matches!(state.read(&at), Lookup::Refused(_)));
    assert_eq!(state.list(&prefix("provider.a", SURFACE, "thing:")).len(), 1);
    state.drain();

    // Deleting a refusal is a change; deleting nothing is not.
    state.delete(&at);
    assert_eq!(state.read(&at), Lookup::Absent);
    assert_eq!(state.drain(), vec![Change::Delete(at.clone())]);
    state.delete(&at);
    assert!(state.drain().is_empty());
}

#[test]
fn changes_drain_in_mutation_order_for_live_interests() {
    let provider_a = provider("provider.a");
    let one = surface("provider.a", "one");
    let two = surface("provider.a", "two");
    let panel = composition("provider.a", "panel");
    let other = composition("provider.a", "other");
    let icons = catalog("provider.a", "icons");
    let one_at = surface_at("provider.a", &one);
    let panel_at = address("provider.a", COMPOSITION, &panel.record_key());

    let mut state = MemState::new();
    let ids: Vec<SubscriptionId> = vec![
        state.subscribe(Interest::Record(one_at.clone())),
        state.subscribe(Interest::Record(panel_at.clone())),
        state.subscribe(Interest::Prefix(prefix("provider.a", SURFACE, "thing:"))),
    ];

    state.put(&provider_a, &one); // matches two interests and drains once
    state.put(&provider_a, &panel);
    state.put(&provider_a, &icons); // another schema under the same provider
    state.put(&provider_a, &other); // a composition nobody asked for
    // The same key and schema under another provider.
    state.put_raw(address("provider.b", SURFACE, &two.record_key()), rmp_serde::to_vec(&two).unwrap());
    state.put(&provider_a, &two);
    state.delete(&one_at);

    let entry = |address: Address, record: Record| Change::Upsert(Entry { address, record });
    assert_eq!(
        state.drain(),
        vec![
            entry(one_at.clone(), Record::Surface(one.clone())),
            entry(panel_at, Record::Composition(panel)),
            entry(surface_at("provider.a", &two), Record::Surface(two.clone())),
            Change::Delete(one_at),
        ]
    );
    assert!(state.drain().is_empty(), "each change drains once");

    for id in ids {
        state.unsubscribe(id);
    }
    state.put(&provider_a, &one);
    assert!(state.drain().is_empty());
}

#[test]
fn without_a_live_interest_nothing_queues() {
    let mut state = MemState::new();
    state.put_raw(address("provider.a", SURFACE, "thing:surface:provider.a.main"), unknown_arm());
    state.put(&provider("provider.a"), &surface("provider.a", "one"));
    assert!(state.drain().is_empty());
}

#[test]
fn each_kind_reads_back_as_its_own_arm() {
    let provider_a = provider("provider.a");
    let mut state = MemState::new();
    let first = surface("provider.a", "b");
    let invocation = invocation();
    let result = CommandResult::pending(&invocation, seq(1), "working");
    let panel = composition("provider.a", "panel");
    let icons = catalog("provider.a", "icons");
    state.put(&provider_a, &first);
    state.put(&provider_a, &panel);
    state.put(&provider_a, &result);
    state.put(&provider_a, &icons);

    let present = |at: Address, record: Record| Lookup::Present(Entry { address: at, record });
    let first_at = surface_at("provider.a", &first);
    assert_eq!(state.read(&first_at), present(first_at.clone(), Record::Surface(first.clone())));
    let panel_at = address("provider.a", COMPOSITION, &panel.record_key());
    assert_eq!(state.read(&panel_at), present(panel_at.clone(), Record::Composition(panel)));
    let result_at = address("provider.a", RESULT, &result.record_key());
    assert_eq!(state.read(&result_at), present(result_at.clone(), Record::Result(result)));
    let icons_at = address("provider.a", CATALOG, &icons.record_key());
    assert_eq!(state.read(&icons_at), present(icons_at.clone(), Record::Catalog(icons)));

    // A newer record replaces the older; an absent key, another provider and another schema read Absent.
    let mut newer = first.clone();
    newer.title = "newer".into();
    state.put(&provider_a, &newer);
    assert_eq!(state.read(&first_at), present(first_at.clone(), Record::Surface(newer)));
    assert_eq!(state.read(&address("provider.a", SURFACE, "missing")), Lookup::Absent);
    assert_eq!(state.read(&address("provider.b", SURFACE, first_at.key.as_str())), Lookup::Absent);
    assert_eq!(state.read(&address("provider.a", COMPOSITION, first_at.key.as_str())), Lookup::Absent);
    assert_eq!(state.read(&address("provider.a", "gamecult.thing.nowhere.v1", "k")), Lookup::Absent);

    // A list holds the prefix's records in key order and no others.
    let a = surface("provider.a", "a");
    let c = surface("provider.a", "c");
    state.put(&provider_a, &c);
    state.put(&provider_a, &a);
    let keys: Vec<String> = state
        .list(&prefix("provider.a", SURFACE, "thing:surface:provider.a."))
        .into_iter()
        .map(|lookup| match lookup {
            Lookup::Present(entry) => entry.address.key.as_str().to_string(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(keys, ["thing:surface:provider.a.a", "thing:surface:provider.a.b", "thing:surface:provider.a.c"]);
    assert_eq!(state.list(&prefix("provider.a", SURFACE, "thing:surface:provider.a.b")).len(), 1);
    assert!(state.list(&prefix("provider.b", SURFACE, "thing:")).is_empty());
}

#[test]
fn every_call_is_logged_in_order() {
    let at = address("provider.a", SURFACE, "k");
    let under = prefix("provider.a", SURFACE, "p");
    let mut state = MemState::new();
    state.read(&at);
    let id = state.subscribe(Interest::Prefix(under.clone()));
    state.list(&under);
    state.drain();
    state.unsubscribe(id);
    assert_eq!(
        state.calls(),
        vec![
            Call::Read(at.clone()),
            Call::Subscribe(Interest::Prefix(under.clone())),
            Call::List(under),
            Call::Drain,
            Call::Unsubscribe(id),
        ]
    );
    let second = state.subscribe(Interest::Record(at));
    assert_ne!(second, id, "a subscription id is never reused");
}

#[test]
fn unsubscribing_ends_only_that_interest() {
    let provider_a = provider("provider.a");
    let panel = composition("provider.a", "panel");
    let one = surface("provider.a", "one");
    let panel_at = address("provider.a", COMPOSITION, &panel.record_key());
    let mut state = MemState::new();
    let by_record = state.subscribe(Interest::Record(panel_at.clone()));
    let by_prefix = state.subscribe(Interest::Prefix(prefix("provider.a", SURFACE, "thing:")));

    state.unsubscribe(by_prefix);
    state.put(&provider_a, &one);
    state.put(&provider_a, &panel);
    let drained = state.drain();
    assert_eq!(drained.len(), 1, "only the composition interest is live: {drained:?}");
    assert!(matches!(&drained[0], Change::Upsert(entry) if entry.address == panel_at));

    state.unsubscribe(by_record);
    state.put(&provider_a, &panel);
    assert!(state.drain().is_empty());
}

#[test]
fn unsubscribing_keeps_changes_already_queued() {
    let one = surface("provider.a", "one");
    let mut state = MemState::new();
    let id = state.subscribe(Interest::Record(surface_at("provider.a", &one)));
    state.put(&provider("provider.a"), &one);
    state.unsubscribe(id);
    assert_eq!(state.drain().len(), 1, "a change queued while the interest was live is still drained");
}

#[test]
fn a_list_mixes_refused_and_present_in_key_order() {
    let a = surface("provider.a", "a");
    let c = surface("provider.a", "c");
    let b_at = address("provider.a", SURFACE, "thing:surface:provider.a.b");
    let mut state = MemState::new();
    state.put(&provider("provider.a"), &c);
    state.put_raw(b_at.clone(), unknown_arm());
    state.put(&provider("provider.a"), &a);
    let kinds: Vec<(&str, String)> = state
        .list(&prefix("provider.a", SURFACE, "thing:"))
        .into_iter()
        .map(|lookup| match lookup {
            Lookup::Present(entry) => ("present", entry.address.key.as_str().to_string()),
            Lookup::Refused(refusal) => ("refused", refusal.address.key.as_str().to_string()),
            Lookup::Absent => panic!("a list holds no absence"),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            ("present", "thing:surface:provider.a.a".to_string()),
            ("refused", b_at.key.as_str().to_string()),
            ("present", "thing:surface:provider.a.c".to_string()),
        ]
    );
}
