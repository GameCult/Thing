//! The Mesh as core's state port, against a scripted peer: what is asked of the wire, and what a
//! frame draws from what comes back.

mod support;

use cultcache_rs::DatabaseEntry;
use cultnet_rs::{CultNetMessage, CultNetSchemaMember, DatabaseChangeKind};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use support::*;
use thing_contract::{RecordKey, SurfaceDocument};
use thing_core::layout::Metrics;
use thing_core::port::{Interest, Lookup, StatePort};
use thing_core::text::CellMeasure;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_testkit::fixture::Fixture;
use thing_testkit::ids::SeqIds;
use thing_testkit::mem_state::MemState;
use thing_testkit::state::{self, Swarm};
use thing_testkit::store;

const SWARM_SCHEMA: &str = "gamecult.thing.test.swarm.v1";

type Served = HashMap<String, Vec<cultnet_rs::SelectionDocumentRecord>>;

/// Answers a peer's subscribes and catalog requests from `served` until `done`.
fn serve(peer: &Peer, served: &Served, rows: &[CultNetSchemaMember], done: &AtomicBool) {
    while !done.load(Ordering::SeqCst) {
        let Ok(message) = peer.received.recv_timeout(Duration::from_millis(20)) else { continue };
        match message {
            CultNetMessage::DatabaseSubscribeV1 { message_id, subscription_id, .. } => {
                peer.send(&snapshot(&message_id, served.get(&subscription_id).cloned().unwrap_or_default()));
            }
            CultNetMessage::SchemaCatalogRequest { message_id, schema_ids, .. } => {
                let schemas = schema_ids
                    .unwrap_or_default()
                    .into_iter()
                    .map(|schema_id| cultnet_rs::CultNetSchemaDescriptor {
                        schema_id,
                        kind: cultnet_rs::CultNetSchemaKind::DocumentPayload,
                        schema_version: None,
                        document_type: None,
                        title: None,
                        wire_contracts: vec![cultnet_rs::CultNetWireContract::CultNetSchemaV0],
                        content_hash: HASH.into(),
                        schema_json: None,
                        members: Some(rows.to_vec()),
                    })
                    .collect();
                peer.send(&CultNetMessage::SchemaCatalogResponse { message_id, schemas });
            }
            _ => {}
        }
    }
}

struct Stop<'a>(&'a AtomicBool);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn swarm_rows() -> Vec<CultNetSchemaMember> {
    Swarm::schema_members().iter().map(|row| member(row.slot, &row.member_name)).collect()
}

#[test]
fn a_frame_over_the_mesh_draws_what_a_frame_over_the_same_records_in_memory_draws() {
    let fixture = Fixture::F01SwarmDashboard;
    let set = fixture.load();
    let surface = &set.surfaces[0];
    let state_provider = "provider.swarm";

    // Every record of the fixture, served by the provider that publishes it.
    let mut served: HashMap<String, Served> = HashMap::new();
    let mut put = |provider: &str, schema: &str, document| served.entry(provider.into()).or_default().entry(schema.into()).or_default().push(document);
    for value in &set.surfaces {
        put(value.provider_id.as_str(), SurfaceDocument::SCHEMA_NAME, doc(SurfaceDocument::SCHEMA_NAME, &value.record_key(), store::payload(value), None));
    }
    for value in &set.compositions {
        let schema = thing_contract::CompositionDocument::SCHEMA_NAME;
        put(&value.publisher, schema, doc(schema, &value.record_key(), store::payload(value), None));
    }
    for value in &set.catalogs {
        put(value.provider_id.as_str(), CATALOG, catalog_doc(value));
    }
    for (key, swarm) in state::swarm_records() {
        let mut cache = cultcache_rs::CultCache::new();
        cache.register_entry_type::<Swarm>().unwrap();
        let payload = cache.prepare_entry(key, &swarm).unwrap().0.payload;
        put(state_provider, SWARM_SCHEMA, doc(SWARM_SCHEMA, key, payload, Some(HASH)));
    }

    let mut expected_state = MemState::from_fixture(fixture);
    state::script(fixture, &mut expected_state);
    let mut expected_core = Core::new(Config::new(Metrics::Cells, "renderer.tui"), Box::new(CellMeasure));
    expected_core.show(surface.provider_id.clone(), RecordKey::new(surface.record_key()));
    let input = || FrameInput { now: Timestamp(1_000), viewport: (100.0, 37.0), scale: 1.0, events: Vec::new() };
    let mut ids = SeqIds::new();
    let expected = expected_core.frame(input(), Ports { state: &mut expected_state, ids: &mut ids }).commands;
    assert!(!expected.is_empty());

    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        // The serve threads stop when this scope body ends, however it ends: a failed assertion in it
        // must not leave them spinning, or the scope never joins and the test hangs instead of failing.
        let _stop = Stop(&done);
        let mut host = Harness::new(options());
        for (provider, served) in &served {
            let peer = Peer::start();
            host.mesh.set_route(&support::provider(provider), route(&peer));
            let done = &done;
            scope.spawn(move || serve(&peer, served, &swarm_rows(), done));
        }
        let mut core = Core::new(Config::new(Metrics::Cells, "renderer.tui"), Box::new(CellMeasure));
        core.show(surface.provider_id.clone(), RecordKey::new(surface.record_key()));
        let mut ids = SeqIds::new();
        loop {
            let drawn = core.frame(input(), Ports { state: &mut host.mesh, ids: &mut ids }).commands;
            if drawn == expected {
                break;
            }
            host.wait_wake();
        }
        // The provider's state reads as the in-memory store reads it, by member names from the served rows.
        let at = address(state_provider, SWARM_SCHEMA, "summary");
        assert!(matches!(host.mesh.read(&at), Lookup::Present(_)));
        assert_eq!(host.mesh.read(&at), expected_state.read(&at));
        assert!(host.mesh.synced(&support::provider(state_provider), &at.schema));
    });
}

#[test]
fn the_first_message_is_a_document_projection_subscribe_for_the_schema_alone() {
    let peer = Peer::start();
    let mut host = Harness::new(options());
    host.mesh.set_route(&provider("p"), route(&peer));
    host.want("p", STATE);

    let (_, subscription, selection) = peer.expect_subscribe();
    assert_eq!(subscription, STATE);
    assert_eq!(selection.schemas, Some(vec![STATE.to_string()]));
    assert_eq!(selection.projection, "document");
    assert_eq!((selection.keys, selection.fields, selection.limit, selection.cursor), (None, None, None, None));
}

#[test]
fn one_wire_per_provider_and_schema_and_a_hold_released_in_the_same_drain_sends_nothing() {
    let peer = Peer::start();
    let mut host = Harness::new(options());
    host.mesh.set_route(&provider("p"), route(&peer));

    // Two interests on one wire send one subscribe.
    let record = host.mesh.subscribe(Interest::Record(address("p", STATE, "row")));
    let all = host.mesh.subscribe(Interest::Prefix(prefix("p", STATE)));
    host.mesh.drain();
    let (message_id, subscription, _) = peer.expect_subscribe();
    assert_eq!(subscription, STATE);
    peer.send(&snapshot(&message_id, vec![]));

    // Releasing one keeps the wire; releasing both sends one unsubscribe.
    host.mesh.unsubscribe(record);
    host.mesh.drain();
    host.mesh.unsubscribe(all);
    host.mesh.drain();
    match peer.next() {
        CultNetMessage::DatabaseUnsubscribe { subscription_id, .. } => assert_eq!(subscription_id, STATE),
        other => panic!("expected an unsubscribe, got {other:?}"),
    }
    // That was the last interest of the provider: its session ends too, and the peer takes the next one.
    peer.expect(PeerEvent::Goodbye(b"subscription-closed".to_vec()));
    peer.disconnect();

    // A hold and a release inside one drain send nothing: the next message the peer sees is the
    // subscribe of the wire asked for after it.
    let flip = host.mesh.subscribe(Interest::Prefix(prefix("p", OTHER_STATE)));
    host.mesh.unsubscribe(flip);
    host.mesh.drain();
    host.mesh.subscribe(Interest::Prefix(prefix("p", CATALOG)));
    host.mesh.drain();
    let (_, subscription, _) = peer.expect_subscribe();
    assert_eq!(subscription, CATALOG);
}

#[test]
fn a_commit_adds_updates_and_removes_and_a_removal_of_nothing_queues_nothing() {
    let peer = Peer::start();
    let mut host = Harness::new(options());
    host.mesh.set_route(&provider("p"), route(&peer));
    host.want("p", STATE);
    let subscription = peer.answer_subscribe(vec![]);
    peer.commit(&subscription, DatabaseChangeKind::Added, "row", STATE, Some(state_doc(STATE, "row", 1)));
    peer.serve_rows(Some(vec![member(0, "n")]));

    let at = address("p", STATE, "row");
    let changes = host.until(|mesh, _| matches!(mesh.read(&at), Lookup::Present(_)));
    assert_eq!(changes.len(), 1);

    peer.commit(&subscription, DatabaseChangeKind::Removed, "nothing", STATE, None);
    peer.commit(&subscription, DatabaseChangeKind::Removed, "row", STATE, None);
    let changes = host.until(|mesh, _| mesh.read(&at) == Lookup::Absent);
    assert_eq!(changes, vec![thing_core::port::Change::Delete(at)], "only the removal of what was held is a change");
}
