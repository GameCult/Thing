//! The provider state the fixtures bind: test schemas whose Rust field names, PascalCased, are
//! the member names the fixtures read, and the script that fills a `MemState` with each
//! fixture's records. Fixture builders name these schemas by id; none of them is a contract kind.
//!
//! A CultCache store names a record's schema by its entry type, not by `SCHEMA_NAME`, so each type
//! here is registered under its schema id: the id a Bind names is the id the store holds.

use cultcache_rs::{CultSlots, DatabaseEntry};
use serde::{Deserialize, Serialize};
use thing_contract::{ProviderId, RecordKey, SchemaId};
use thing_core::port::Address;

use crate::fixture::Fixture;
use crate::mem_state::MemState;

#[derive(Clone, Debug, PartialEq, DatabaseEntry)]
#[cultcache(type = "gamecult.thing.test.swarm.v1", schema = "gamecult.thing.test.swarm.v1")]
pub struct Swarm {
    #[cultcache(key = 0)]
    pub id: String,
    #[cultcache(key = 1)]
    pub name: String,
    #[cultcache(key = 2)]
    pub load: f64,
}

/// `Swarm`'s twin as today's hand-written crates publish it: the same type, schema and bytes,
/// and no member rows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SwarmWithoutRows {
    pub id: String,
    pub name: String,
    pub load: f64,
}

impl DatabaseEntry for SwarmWithoutRows {
    const TYPE: &'static str = "gamecult.thing.test.swarm.v1";
    const SCHEMA_NAME: &'static str = "gamecult.thing.test.swarm.v1";
}

/// `Swarm` with its load member named Burden: the record a provider that renamed a member holds
/// under the same schema id.
#[derive(Clone, Debug, PartialEq, DatabaseEntry)]
#[cultcache(type = "gamecult.thing.test.swarm.v1", schema = "gamecult.thing.test.swarm.v1")]
pub struct SwarmRenamed {
    #[cultcache(key = 0)]
    pub id: String,
    #[cultcache(key = 1)]
    pub name: String,
    #[cultcache(key = 2)]
    pub burden: f64,
}

/// A nested record: it decodes as a positional list, `[label, weight]`.
#[derive(Clone, Debug, PartialEq, CultSlots)]
pub struct Inner {
    #[cultcache(key = 0)]
    pub label: String,
    #[cultcache(key = 1)]
    pub weight: f64,
}

/// One member of every kind a site can be asked for: text, int, bool, nil, a nested record, a
/// list of text and a stamp.
#[derive(Clone, Debug, PartialEq, DatabaseEntry)]
#[cultcache(type = "gamecult.thing.test.mixed.v1", schema = "gamecult.thing.test.mixed.v1")]
pub struct Mixed {
    #[cultcache(key = 0)]
    pub id: String,
    #[cultcache(key = 1)]
    pub count: i64,
    #[cultcache(key = 2)]
    pub flag: bool,
    #[cultcache(key = 3)]
    pub maybe: Option<String>,
    #[cultcache(key = 4)]
    pub inner: Inner,
    #[cultcache(key = 5)]
    pub tags: Vec<String>,
    #[cultcache(key = 6)]
    pub when: String,
}

/// A committed-store stand-in: the bytes of a store holding `records` under the pinned clock,
/// written by the real cache with `Mixed` registered, for `MemState::load_store`.
pub fn mixed_store(records: &[(&str, Mixed)]) -> Vec<u8> {
    crate::store::bytes(|cache| {
        cache.register_entry_type::<Mixed>().unwrap();
        for (key, record) in records {
            crate::store::put_pinned(cache, key, record);
        }
    })
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry)]
#[cultcache(type = "gamecult.thing.test.target.v1", schema = "gamecult.thing.test.target.v1")]
pub struct Target {
    #[cultcache(key = 0)]
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry)]
#[cultcache(type = "gamecult.thing.test.settings.v1", schema = "gamecult.thing.test.settings.v1")]
pub struct Settings {
    #[cultcache(key = 0)]
    pub enabled: bool,
    #[cultcache(key = 1)]
    pub volume: f64,
    #[cultcache(key = 2)]
    pub theme: String,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry)]
#[cultcache(type = "gamecult.thing.test.item.v1", schema = "gamecult.thing.test.item.v1")]
pub struct Item {
    #[cultcache(key = 0)]
    pub id: String,
    #[cultcache(key = 1)]
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry)]
#[cultcache(type = "gamecult.thing.test.series.v1", schema = "gamecult.thing.test.series.v1")]
pub struct Series {
    #[cultcache(key = 0)]
    pub values: Vec<f64>,
}

/// The swarm records of f01 and, under the hostile provider, f10's: the three minds and the
/// summary.
pub fn swarm_records() -> Vec<(&'static str, Swarm)> {
    let swarm = |id: &str, name: &str, load: f64| Swarm { id: id.into(), name: name.into(), load };
    vec![
        ("summary", swarm("summary", "Swarm", 0.42)),
        ("mind-1", swarm("mind-1", "Eureka", 0.31)),
        ("mind-2", swarm("mind-2", "Libby", 0.57)),
        ("mind-3", swarm("mind-3", "Kiko", 0.08)),
    ]
}

/// Fill `state` with the provider records `fixture`'s surfaces bind. A fixture that binds no
/// provider state adds nothing.
pub fn script(fixture: Fixture, state: &mut MemState) {
    match fixture {
        Fixture::F01SwarmDashboard => {
            let provider = ProviderId::new("provider.swarm");
            for (key, swarm) in swarm_records() {
                state.put_state(&provider, key, &swarm);
            }
        }
        Fixture::F03InputTarget => {
            state.put_state(&ProviderId::new("provider.muninn"), "cursor", &Target { label: "Ready".into() });
        }
        Fixture::F04Form => {
            let settings = Settings { enabled: true, volume: 40.0, theme: "dark".into() };
            state.put_state(&ProviderId::new("provider.settings"), "current", &settings);
        }
        Fixture::F06ScrollList => {
            let provider = ProviderId::new("provider.feed");
            for n in 0..1000 {
                let id = format!("item-{n:04}");
                state.put_state(&provider, &id, &Item { id: id.clone(), title: format!("Item {n}") });
            }
        }
        Fixture::F07Plot => {
            let series = Series { values: vec![3.0, 5.5, 4.25, 8.0, 6.5] };
            state.put_state(&ProviderId::new("provider.market"), "prices", &series);
        }
        Fixture::F10Hostile => {
            // A swarm record where the hostile surface's Bind asks for nowhere.v1.
            let swarm = Swarm { id: "row-1".into(), name: "Elsewhere".into(), load: 0.0 };
            state.put_state(&ProviderId::new("provider.hostile"), "row-1", &swarm);
        }
        _ => {}
    }
}

/// The address of a record of `schema` at `provider` and `key`.
pub fn address(provider: &str, schema: &str, key: &str) -> Address {
    Address { provider: ProviderId::new(provider), schema: SchemaId::new(schema), key: RecordKey::new(key) }
}

/// The committed store of f01's swarm records, written with `Swarm` registered: its schema
/// publishes member rows.
pub const SWARM_STORE: &str = "state-swarm.state.cc";

/// The same records written through `SwarmWithoutRows`: the schema publishes `[]`.
pub const SWARM_STORE_MEMBERS_EMPTY: &str = "state-swarm-members-empty.state.cc";

/// Bless or compare the committed swarm store; returns the committed bytes.
pub fn write_swarm_store() -> Vec<u8> {
    let bytes = crate::store::bytes(|cache| {
        cache.register_entry_type::<Swarm>().unwrap();
        for (key, swarm) in swarm_records() {
            crate::store::put_pinned(cache, key, &swarm);
        }
    });
    crate::golden::check(&Fixture::dir(), SWARM_STORE, &bytes)
}

/// Bless or compare the committed members-`[]` swarm store; returns the committed bytes.
pub fn write_swarm_store_members_empty() -> Vec<u8> {
    let bytes = crate::store::bytes(|cache| {
        cache.register_entry_type::<SwarmWithoutRows>().unwrap();
        for (key, swarm) in swarm_records() {
            let twin = SwarmWithoutRows { id: swarm.id, name: swarm.name, load: swarm.load };
            crate::store::put_pinned(cache, key, &twin);
        }
    });
    crate::golden::check(&Fixture::dir(), SWARM_STORE_MEMBERS_EMPTY, &bytes)
}
