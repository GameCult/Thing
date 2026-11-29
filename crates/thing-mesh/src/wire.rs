//! The wire's vocabulary and the admission of what it delivers, as pure functions over a
//! `RecordStore`: no socket, no thread.

use cultcache_rs::SchemaCatalogMember;
use cultmesh_rs::{MemberRows, RecordWithRows, RowChange};
use cultnet_rs::{CultNetSchemaMember, DatabaseChangeKind, Selection};
use std::collections::HashSet;
use thing_contract::{ProviderId, RecordKey, SchemaId};
use thing_core::port::{Address, Record};
use thing_state::{RecordStore, is_contract};

/// What one wire subscription asks of a peer: every record of `schema`, whole. The projection must
/// be `document`: the default `header` carries no payload and no document would be delivered.
pub(crate) fn selection(schema: &str) -> Selection {
    Selection {
        schemas: Some(vec![schema.to_string()]),
        keys: None,
        fields: None,
        cites: None,
        cited: None,
        projection: "document".into(),
        descending: false,
        limit: None,
        cursor: None,
    }
}

fn address(provider: &ProviderId, schema: &SchemaId, key: &str) -> Address {
    Address { provider: provider.clone(), schema: schema.clone(), key: RecordKey::new(key) }
}

/// A snapshot is the provider's whole answer for `schema`: every record is admitted, and every key
/// the store holds that the snapshot did not name is removed, as a relist would delete it.
pub(crate) fn admit_snapshot(store: &mut RecordStore, provider: &ProviderId, schema: &SchemaId, documents: Vec<RecordWithRows>) {
    let named: HashSet<String> = documents.iter().map(|record| record.document.record_key.clone()).collect();
    for record in documents {
        admit_record(store, provider, schema, record);
    }
    for key in store.keys(provider, schema) {
        if !named.contains(key.as_str()) {
            store.remove(&address(provider, schema, key.as_str()));
        }
    }
}

pub(crate) fn admit_change(store: &mut RecordStore, provider: &ProviderId, schema: &SchemaId, change: RowChange) {
    let at = address(provider, schema, &change.record_key);
    match (change.kind, change.record) {
        (DatabaseChangeKind::Removed, _) if change.schema_id == schema.as_str() => store.remove(&at),
        (DatabaseChangeKind::Removed, _) => store.refuse(at, "a removal names another schema than the wire's".into()),
        (_, Some(record)) if record.document.record_key != change.record_key => {
            store.refuse(at, format!("{}: the change names another key than its document's", schema.as_str()))
        }
        (_, Some(record)) => admit_record(store, provider, schema, record),
        (_, None) => store.refuse(at, "the change carries no document".into()),
    }
}

fn admit_record(store: &mut RecordStore, provider: &ProviderId, schema: &SchemaId, record: RecordWithRows) {
    let RecordWithRows { document, members } = record;
    let at = address(provider, schema, &document.record_key);
    if document.payload_encoding != "messagepack" {
        return store.refuse(at, format!("{}: the payload encoding is not messagepack", schema.as_str()));
    }
    if document.schema_id != schema.as_str() {
        return store.refuse(at, format!("{}: the peer answered another schema", schema.as_str()));
    }
    if is_contract(schema) {
        let wire_key = document.record_key;
        let route = provider.clone();
        store.admit_contract(at, document.payload, &document.stored_at, move |record| {
            let (own_key, owner) = match record {
                Record::Surface(value) => (value.record_key(), Some(value.provider_id.as_str().to_string())),
                Record::Composition(value) => (value.record_key(), Some(value.publisher.clone())),
                Record::Catalog(value) => (value.record_key(), Some(value.provider_id.as_str().to_string())),
                Record::Result(value) => (value.record_key(), None),
                Record::State { .. } => unreachable!("a contract kind decodes to a contract record"),
            };
            if own_key != wire_key {
                return Err("the record's own key differs from the key it was filed under".into());
            }
            match owner {
                Some(owner) if owner != route.as_str() => Err("the record names another provider than the route's".into()),
                _ => Ok(()),
            }
        });
        return;
    }
    match members {
        MemberRows::Served(rows) => store.admit_state(at, document.payload, &catalog_rows(&rows)),
        MemberRows::NoMembers(reason) => store.refuse(at, format!("{}: {reason}", schema.as_str())),
    }
}

fn catalog_rows(rows: &[CultNetSchemaMember]) -> Vec<SchemaCatalogMember> {
    rows.iter()
        .map(|row| SchemaCatalogMember {
            slot: row.slot,
            member_name: row.name.clone(),
            type_name: row.type_name.clone(),
            is_reference: row.is_reference,
            is_many: row.is_many,
            target_schema_name: row.target_schema_name.clone(),
            is_name: row.is_name,
            index_alias: row.index_alias.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cultmesh_rs::NoMembersReason;
    use cultnet_rs::SelectionDocumentRecord;
    use thing_contract::{AssetCatalog, Segment, Version};
    use thing_core::port::{Change, Entry, Interest, Lookup, Prefix, StatePort};
    use thing_testkit::store;

    const CATALOG: &str = "gamecult.thing.asset_catalog.v1";
    const STATE: &str = "gamecult.thing.test.v1";
    const OTHER: &str = "gamecult.thing.other.v1";

    fn provider(name: &str) -> ProviderId {
        ProviderId::new(name)
    }

    fn schema(name: &str) -> SchemaId {
        SchemaId::new(name)
    }

    fn prefix(provider: &str, schema_id: &str) -> Prefix {
        Prefix { provider: ProviderId::new(provider), schema: SchemaId::new(schema_id), key_prefix: String::new() }
    }

    fn at(provider: &str, schema_id: &str, key: &str) -> Address {
        address(&ProviderId::new(provider), &SchemaId::new(schema_id), key)
    }

    fn catalog(owner: &str, id: &str) -> AssetCatalog {
        AssetCatalog {
            provider_id: ProviderId::new(owner),
            catalog_id: Segment::new(id).unwrap(),
            version: Version::new(1).unwrap(),
            assets: vec![],
        }
    }

    fn document(schema_id: &str, key: &str, payload: Vec<u8>) -> SelectionDocumentRecord {
        SelectionDocumentRecord {
            schema_id: schema_id.into(),
            schema_name: None,
            schema_version: None,
            schema_content_hash: None,
            record_key: key.into(),
            stored_at: "2026-01-01T00:00:00Z".into(),
            payload_encoding: "messagepack".into(),
            payload,
            source_runtime_id: None,
            source_agent_id: None,
            source_role: None,
            tags: None,
        }
    }

    fn rows() -> MemberRows {
        let row = CultNetSchemaMember {
            slot: 0,
            name: "n".into(),
            type_name: "System.Object".into(),
            is_reference: false,
            is_many: false,
            target_schema_name: None,
            is_name: true,
            index_alias: None,
        };
        MemberRows::Served(vec![row].into())
    }

    fn no_rows() -> MemberRows {
        MemberRows::NoMembers(NoMembersReason::MembersAbsent)
    }

    fn with(document: SelectionDocumentRecord, members: MemberRows) -> RecordWithRows {
        RecordWithRows { document, members }
    }

    fn state(key: &str, n: u8) -> RecordWithRows {
        with(document(STATE, key, vec![0x91, n]), rows())
    }

    fn watching(provider_name: &str, schema_id: &str) -> RecordStore {
        let mut store = RecordStore::new();
        store.subscribe(Interest::Prefix(prefix(provider_name, schema_id)));
        store
    }

    fn refused(lookup: Lookup) -> thing_core::port::Refusal {
        let Lookup::Refused(refusal) = lookup else { panic!("not refused: {lookup:?}") };
        refusal
    }

    #[test]
    fn the_selection_asks_for_documents_of_one_schema() {
        let selection = selection(STATE);
        assert_eq!(selection.schemas, Some(vec![STATE.to_string()]));
        assert_eq!(selection.projection, "document");
        assert!(!selection.descending && selection.keys.is_none() && selection.limit.is_none());
    }

    #[test]
    fn state_without_member_rows_is_refused_naming_the_reason_and_a_contract_record_is_still_admitted() {
        let mut store = watching("p", STATE);
        store.subscribe(Interest::Prefix(prefix("p", CATALOG)));
        let held = at("p", STATE, "row");
        admit_snapshot(&mut store, &provider("p"), &schema(STATE), vec![with(document(STATE, "row", vec![0x91, 1]), no_rows())]);
        let refusal = refused(store.read(&held));
        assert!(refusal.detail.contains(&NoMembersReason::MembersAbsent.to_string()), "{}", refusal.detail);
        assert_eq!(store.drain(), vec![Change::Refused(refusal)]);

        let value = catalog("p", "main");
        let key = value.record_key();
        let wire = with(document(CATALOG, &key, store::payload(&value)), no_rows());
        admit_snapshot(&mut store, &provider("p"), &schema(CATALOG), vec![wire]);
        let Lookup::Present(Entry { record, .. }) = store.read(&at("p", CATALOG, &key)) else { panic!("not admitted") };
        assert_eq!(record, Record::Catalog(value));
    }

    #[test]
    fn a_hostile_payload_is_refused_never_absent_and_its_text_stays_out_of_the_refusal() {
        let mut store = watching("p", CATALOG);
        let canary = "CANARY-7f3a";
        let mut payload = vec![0x91, 0xa0 | canary.len() as u8];
        payload.extend_from_slice(canary.as_bytes());
        let key = catalog("p", "main").record_key();
        admit_snapshot(&mut store, &provider("p"), &schema(CATALOG), vec![with(document(CATALOG, &key, payload), no_rows())]);
        let refusal = refused(store.read(&at("p", CATALOG, &key)));
        assert!(!refusal.detail.contains(canary));
        assert_eq!(store.drain(), vec![Change::Refused(refusal)]);
    }

    #[test]
    fn a_record_the_route_does_not_own_filed_under_another_key_or_schema_or_encoding_is_refused() {
        let mut store = watching("p", CATALOG);
        let own = catalog("p", "main");
        let other_owner = catalog("q", "main");
        let mut json = document(CATALOG, "thing:asset_catalog:p.json", store::payload(&own));
        json.payload_encoding = "json".into();
        let records = vec![
            with(document(CATALOG, &own.record_key(), store::payload(&own)), no_rows()),
            with(document(CATALOG, &other_owner.record_key(), store::payload(&other_owner)), no_rows()),
            with(document(CATALOG, "thing:asset_catalog:p.wrong-key", store::payload(&own)), no_rows()),
            with(document(OTHER, "thing:asset_catalog:p.elsewhere", store::payload(&own)), no_rows()),
            with(json, no_rows()),
        ];
        admit_snapshot(&mut store, &provider("p"), &schema(CATALOG), records);
        assert!(matches!(store.read(&at("p", CATALOG, &own.record_key())), Lookup::Present(_)), "the control is admitted");
        for key in [other_owner.record_key().as_str(), "thing:asset_catalog:p.wrong-key", "thing:asset_catalog:p.elsewhere", "thing:asset_catalog:p.json"] {
            refused(store.read(&at("p", CATALOG, key)));
        }
    }

    #[test]
    fn a_snapshot_replaces_what_the_provider_held_and_a_removal_of_nothing_queues_nothing() {
        let mut store = watching("p", STATE);
        let (p, s) = (provider("p"), schema(STATE));
        admit_snapshot(&mut store, &p, &s, vec![state("a", 1), state("b", 2)]);
        store.drain();

        admit_snapshot(&mut store, &p, &s, vec![state("a", 1)]);
        let changes = store.drain();
        assert_eq!(changes.len(), 2);
        assert!(matches!(&changes[0], Change::Upsert(entry) if entry.address == at("p", STATE, "a")), "the named key is replayed");
        assert_eq!(changes[1], Change::Delete(at("p", STATE, "b")), "the key the snapshot lacks is deleted");

        let removal = |key: &str, schema_id: &str| RowChange {
            kind: DatabaseChangeKind::Removed,
            record_key: key.into(),
            schema_id: schema_id.into(),
            record: None,
        };
        admit_change(&mut store, &p, &s, removal("a", STATE));
        admit_change(&mut store, &p, &s, removal("a", STATE));
        assert_eq!(store.drain(), vec![Change::Delete(at("p", STATE, "a"))]);

        // A removal naming another schema than the wire's, and an addition with no document, are refused.
        admit_change(&mut store, &p, &s, removal("c", OTHER));
        let addition = RowChange { kind: DatabaseChangeKind::Added, record_key: "d".into(), schema_id: STATE.into(), record: None };
        admit_change(&mut store, &p, &s, addition);
        assert_eq!(store.drain().len(), 2);
        refused(store.read(&at("p", STATE, "c")));
        refused(store.read(&at("p", STATE, "d")));
    }

    #[test]
    fn a_change_whose_envelope_key_differs_from_its_documents_is_refused_not_admitted_under_the_document_key() {
        let mut store = watching("p", STATE);
        store.subscribe(Interest::Prefix(prefix("p", STATE)));
        let (p, s) = (provider("p"), schema(STATE));
        let addition = |envelope: &str| RowChange {
            kind: DatabaseChangeKind::Added,
            record_key: envelope.into(),
            schema_id: STATE.into(),
            record: Some(state("b", 1)),
        };
        admit_change(&mut store, &p, &s, addition("a"));
        let refusal = refused(store.read(&at("p", STATE, "a")));
        assert!(refusal.detail.contains("another key"), "{}", refusal.detail);
        assert_eq!(store.read(&at("p", STATE, "b")), Lookup::Absent, "the document was not filed under its own key");
        assert_eq!(store.drain(), vec![Change::Refused(refusal)]);

        // The same document under its own key is admitted.
        admit_change(&mut store, &p, &s, addition("b"));
        assert!(matches!(store.read(&at("p", STATE, "b")), Lookup::Present(_)));
    }

    #[test]
    fn a_list_answers_one_provider_and_schema_in_key_order_with_refusals_when_two_of_each_are_held() {
        let mut store = RecordStore::new();
        for (provider_name, schema_id) in [("p", STATE), ("p", OTHER), ("q", STATE)] {
            let wire = (ProviderId::new(provider_name), SchemaId::new(schema_id));
            let record = |key: &str| with(document(schema_id, key, vec![0x91, 1]), rows());
            admit_snapshot(&mut store, &wire.0, &wire.1, vec![record("b"), record("a")]);
        }
        let bad = with(document(STATE, "ab", vec![0xc1]), rows());
        let addition = RowChange { kind: DatabaseChangeKind::Added, record_key: "ab".into(), schema_id: STATE.into(), record: Some(bad) };
        admit_change(&mut store, &provider("p"), &schema(STATE), addition);

        let listed = store.list(&prefix("p", STATE));
        let keys: Vec<&str> = listed
            .iter()
            .map(|lookup| match lookup {
                Lookup::Present(entry) => entry.address.key.as_str(),
                Lookup::Refused(refusal) => refusal.address.key.as_str(),
                Lookup::Absent => panic!("a list never answers absent"),
            })
            .collect();
        assert_eq!(keys, ["a", "ab", "b"]);
        assert!(matches!(listed[1], Lookup::Refused(_)));
    }
}
