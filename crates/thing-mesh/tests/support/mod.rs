//! What the mesh tests share: the scripted peer, the documents it serves, and a harness that waits
//! on the Mesh's own wake instead of sleeping.

#![allow(dead_code, unused_imports)]

pub mod peer;

use cultnet_rs::{
    CultNetMessage, CultNetSchemaDescriptor, CultNetSchemaKind, CultNetSchemaMember, CultNetWireContract, DatabaseChangeKind,
    Selection, SelectionDocumentRecord,
};
pub use peer::{Peer, PeerEvent};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};
use thing_contract::{AssetCatalog, ProviderId, RecordKey, SchemaId, Segment, Version};
use thing_core::port::{Address, Change, Interest, Prefix, StatePort};
use thing_mesh::{Mesh, MeshOptions, Route};
use thing_testkit::store;

pub const CLOCK: &str = "2026-01-01T00:00:00Z";
pub const HASH: &str = "hash-1";
pub const CATALOG: &str = "gamecult.thing.asset_catalog.v1";
pub const STATE: &str = "gamecult.thing.test.v1";
pub const OTHER_STATE: &str = "gamecult.thing.other.v1";

pub fn provider(name: &str) -> ProviderId {
    ProviderId::new(name)
}

pub fn address(provider: &str, schema: &str, key: &str) -> Address {
    Address { provider: ProviderId::new(provider), schema: SchemaId::new(schema), key: RecordKey::new(key) }
}

pub fn prefix(provider: &str, schema: &str) -> Prefix {
    Prefix { provider: ProviderId::new(provider), schema: SchemaId::new(schema), key_prefix: String::new() }
}

/// Options for a test: fast backoff without jitter, a short idle timeout, nothing waited on for long.
pub fn options() -> MeshOptions {
    let mut options = MeshOptions::new("thing-test");
    options.connect_timeout = Duration::from_secs(2);
    options.reconnect_base = Duration::from_millis(20);
    options.reconnect_cap = Duration::from_millis(160);
    options.reconnect_jitter = 0.0;
    options.keepalive_interval = Duration::from_millis(100);
    options.idle_timeout = Duration::from_millis(800);
    options
}

pub fn route(peer: &Peer) -> Option<Route> {
    Some(Route::new(peer.addr))
}

pub fn catalog(provider: &str, id: &str) -> AssetCatalog {
    AssetCatalog {
        provider_id: ProviderId::new(provider),
        catalog_id: Segment::new(id).unwrap(),
        version: Version::new(1).unwrap(),
        assets: vec![],
    }
}

/// A served document. A contract record names no content hash (so no catalog request is made for
/// it); a provider-state record names `HASH`.
pub fn doc(schema: &str, key: &str, payload: Vec<u8>, hash: Option<&str>) -> SelectionDocumentRecord {
    SelectionDocumentRecord {
        schema_id: schema.into(),
        schema_name: None,
        schema_version: None,
        schema_content_hash: hash.map(str::to_string),
        record_key: key.into(),
        stored_at: CLOCK.into(),
        payload_encoding: "messagepack".into(),
        payload,
        source_runtime_id: None,
        source_agent_id: None,
        source_role: None,
        tags: None,
    }
}

/// A catalog served under its own record key.
pub fn catalog_doc(value: &AssetCatalog) -> SelectionDocumentRecord {
    doc(CATALOG, &value.record_key(), store::payload(value), None)
}

/// A provider-state record `[n]` under `schema`.
pub fn state_doc(schema: &str, key: &str, n: u8) -> SelectionDocumentRecord {
    doc(schema, key, vec![0x91, n], Some(HASH))
}

pub fn member(slot: u32, name: &str) -> CultNetSchemaMember {
    CultNetSchemaMember {
        slot,
        name: name.into(),
        type_name: "System.Object".into(),
        is_reference: false,
        is_many: false,
        target_schema_name: None,
        is_name: slot == 0,
        index_alias: None,
    }
}

pub fn snapshot(message_id: &str, documents: Vec<SelectionDocumentRecord>) -> CultNetMessage {
    CultNetMessage::SnapshotResponseRawV1 {
        message_id: message_id.into(),
        matched: documents.len() as u32,
        as_of: 1,
        next: None,
        headers: None,
        documents: Some(documents),
        edges: None,
        shard_id: None,
        shard_epoch: None,
        shard_log_sequence: None,
    }
}

/// One change of a live subscription; `Removed` carries no document.
pub fn change(subscription: &str, kind: DatabaseChangeKind, key: &str, schema: &str, document: Option<SelectionDocumentRecord>) -> CultNetMessage {
    CultNetMessage::DatabaseChangeRaw {
        message_id: format!("change-{key}"),
        subscription_id: subscription.into(),
        change_kind: kind,
        document,
        record_key: Some(key.into()),
        schema_id: Some(schema.into()),
        commit_id: None,
        commit_count: None,
    }
}

impl Peer {
    /// The next message, which must be a subscribe: its id, its subscription id and its selection.
    pub fn expect_subscribe(&self) -> (String, String, Selection) {
        match self.next() {
            CultNetMessage::DatabaseSubscribeV1 { message_id, subscription_id, selection, include_snapshot, consumer_runtime_id, .. } => {
                assert!(include_snapshot);
                assert_eq!(consumer_runtime_id.as_deref(), Some("thing-test"));
                (message_id, subscription_id, selection)
            }
            other => panic!("expected a subscribe, got {other:?}"),
        }
    }

    /// Answers the next subscribe with a snapshot of `documents`; returns its subscription id.
    pub fn answer_subscribe(&self, documents: Vec<SelectionDocumentRecord>) -> String {
        let (message_id, subscription, _) = self.expect_subscribe();
        self.send(&snapshot(&message_id, documents));
        subscription
    }

    /// Answers the next schema catalog request with `members` for every schema it names, under `HASH`.
    pub fn serve_rows(&self, members: Option<Vec<CultNetSchemaMember>>) {
        match self.next() {
            CultNetMessage::SchemaCatalogRequest { message_id, include_members, schema_ids, .. } => {
                assert_eq!(include_members, Some(true));
                let schemas = schema_ids
                    .expect("the request names its schemas")
                    .into_iter()
                    .map(|schema_id| CultNetSchemaDescriptor {
                        schema_id,
                        kind: CultNetSchemaKind::DocumentPayload,
                        schema_version: None,
                        document_type: None,
                        title: None,
                        wire_contracts: vec![CultNetWireContract::CultNetSchemaV0],
                        content_hash: HASH.into(),
                        schema_json: None,
                        members: members.clone(),
                    })
                    .collect();
                self.send(&CultNetMessage::SchemaCatalogResponse { message_id, schemas });
            }
            other => panic!("expected a catalog request, got {other:?}"),
        }
    }

    pub fn commit(&self, subscription: &str, kind: DatabaseChangeKind, key: &str, schema: &str, document: Option<SelectionDocumentRecord>) {
        self.send(&change(subscription, kind, key, schema, document));
    }
}

/// How long a test waits for a fact before it fails: no test waits on a thread without a deadline.
pub const PATIENCE: Duration = Duration::from_secs(10);

/// A Mesh and the wake it signals: tests wait on the wake and never sleep to order threads.
pub struct Harness {
    pub mesh: Mesh,
    woke: Receiver<()>,
    wake: Sender<()>,
}

impl Harness {
    pub fn new(options: MeshOptions) -> Self {
        let mesh = Mesh::start(options).unwrap();
        let (wake, woke) = mpsc::channel();
        let host = Self { mesh, woke, wake };
        host.mesh.on_wake({
            let wake = host.wake.clone();
            move || {
                let _ = wake.send(());
            }
        });
        host
    }

    /// Replaces the host's wake callback with `before`, run first, then the harness's own signal.
    pub fn on_wake_first(&self, before: impl Fn() + Send + Sync + 'static) {
        let wake = self.wake.clone();
        self.mesh.on_wake(move || {
            before();
            let _ = wake.send(());
        });
    }

    /// Hold a prefix interest on `provider`'s `schema` and drain once, which asks the link for the wire.
    pub fn want(&mut self, provider: &str, schema: &str) -> thing_core::port::SubscriptionId {
        let id = self.mesh.subscribe(Interest::Prefix(prefix(provider, schema)));
        self.mesh.drain();
        id
    }

    /// Drain, and keep draining on each wake, until `done` accepts the changes drained so far. Fails
    /// when `done` is not satisfied within `PATIENCE`.
    pub fn until(&mut self, mut done: impl FnMut(&Mesh, &[Change]) -> bool) -> Vec<Change> {
        let deadline = Instant::now() + PATIENCE;
        let mut all = Vec::new();
        loop {
            all.extend(self.mesh.drain());
            if done(&self.mesh, &all) {
                return all;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            self.woke.recv_timeout(left.min(Duration::from_secs(5))).expect("the Mesh woke its host before the deadline");
            assert!(Instant::now() < deadline, "the awaited state never came; the host kept being woken");
        }
    }

    /// Wait for the next wake without draining.
    pub fn wait_wake(&self) {
        self.woke.recv_timeout(Duration::from_secs(5)).expect("the Mesh woke its host");
    }
}
