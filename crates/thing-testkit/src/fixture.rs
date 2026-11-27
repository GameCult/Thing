//! The frozen fixture stores: typed contract documents built here, encoded through CultCache
//! under a pinned clock, committed under `fixtures/`, and loaded back through the same door
//! every consumer uses. `THING_BLESS=1` through `golden::check` is the only writer.

use std::path::PathBuf;

use cultcache_rs::CultCache;
use thing_contract::*;

use crate::build::*;
use crate::{golden, store};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fixture {
    F01SwarmDashboard,
    F09CompositionStack,
    F10Hostile,
}

/// The documents of one fixture, each kind in record-key order.
#[derive(Clone, Debug, PartialEq)]
pub struct FixtureSet {
    pub surfaces: Vec<SurfaceDocument>,
    pub compositions: Vec<CompositionDocument>,
    pub catalogs: Vec<AssetCatalog>,
}

impl FixtureSet {
    fn new(
        mut surfaces: Vec<SurfaceDocument>,
        mut compositions: Vec<CompositionDocument>,
        mut catalogs: Vec<AssetCatalog>,
    ) -> Self {
        surfaces.sort_by_key(SurfaceDocument::record_key);
        compositions.sort_by_key(CompositionDocument::record_key);
        catalogs.sort_by_key(AssetCatalog::record_key);
        Self { surfaces, compositions, catalogs }
    }
}

impl Fixture {
    pub const ALL: [Fixture; 3] = [Fixture::F01SwarmDashboard, Fixture::F09CompositionStack, Fixture::F10Hostile];

    pub fn file_name(self) -> &'static str {
        match self {
            Fixture::F01SwarmDashboard => "f01-swarm-dashboard.surface.cc",
            Fixture::F09CompositionStack => "f09-composition-stack.surface.cc",
            Fixture::F10Hostile => "f10-hostile.surface.cc",
        }
    }

    pub fn dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures")
    }

    /// The documents the builders produce.
    pub fn build(self) -> FixtureSet {
        match self {
            Fixture::F01SwarmDashboard => FixtureSet::new(vec![swarm_dashboard()], vec![], vec![]),
            Fixture::F09CompositionStack => FixtureSet::new(vec![composition_stack()], vec![stack_card()], vec![]),
            Fixture::F10Hostile => FixtureSet::new(hostile(), vec![hostile_dup()], vec![]),
        }
    }

    /// Encode the built documents into a store and bless or compare the committed file; returns
    /// the committed bytes.
    pub fn write(self) -> Vec<u8> {
        let scratch = std::env::temp_dir().join(format!("thing-testkit-{}-{}", std::process::id(), self.file_name()));
        let mut cache = store::create(&scratch);
        let set = self.build();
        for surface in &set.surfaces {
            store::put_pinned(&mut cache, &surface.record_key(), surface);
        }
        for composition in &set.compositions {
            store::put_pinned(&mut cache, &composition.record_key(), composition);
        }
        for catalog in &set.catalogs {
            store::put_pinned(&mut cache, &catalog.record_key(), catalog);
        }
        let bytes = std::fs::read(&scratch).unwrap();
        let _ = std::fs::remove_file(&scratch);
        golden::check(&Self::dir(), self.file_name(), &bytes)
    }


    /// The committed store, opened through the contract. Opening creates a lock file beside the
    /// store, so this opens a copy in a directory of its own (process id and a serial), removed
    /// once the store is read: the fixtures directory is never written.
    pub fn open(self) -> CultCache {
        static OPENS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let serial = OPENS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let work = std::env::temp_dir().join(format!("thing-testkit-open-{}-{serial}", std::process::id()));
        std::fs::create_dir_all(&work).unwrap();
        let copy = work.join(self.file_name());
        std::fs::copy(Self::dir().join(self.file_name()), &copy).unwrap();
        let cache = store::open(&copy);
        let _ = std::fs::remove_dir_all(&work);
        cache
    }

    /// The committed store, decoded through the contract.
    pub fn load(self) -> FixtureSet {
        let cache = self.open();
        FixtureSet::new(cache.get_all().unwrap(), cache.get_all().unwrap(), cache.get_all().unwrap())
    }
}

const SWARM: &str = "provider.swarm";
const SWARM_SCHEMA: &str = "gamecult.thing.test.swarm.v1";

fn swarm_ref(key: &str) -> StateSource {
    StateSource::Record(StateRef {
        provider: Some(ProviderId::new(SWARM)),
        schema: SchemaId::new(SWARM_SCHEMA),
        key: RecordKey::new(key),
    })
}

fn swarm_dashboard() -> SurfaceDocument {
    let load = Bind {
        source: swarm_ref("summary"),
        member: path(&["load"]),
        format: Some(Format::Number(NumberFormat { precision: count(1), percent: true, unit: None })),
    };
    let load_text = Node::Text(TextNode {
        common: common("load"),
        content: TextSource::Bound(load),
        style_token: "title".into(),
        wrap: false,
        max_lines: Some(count(1)),
        selectable: false,
    });
    let minds = Node::Repeat(RepeatNode {
        common: common("minds"),
        collection: CollectionSource::Records(RecordsSource {
            provider: Some(ProviderId::new(SWARM)),
            schema: SchemaId::new(SWARM_SCHEMA),
            key_prefix: "mind-".into(),
        }),
        key_member: path(&["id"]),
        template: std::boxed::Box::new(Node::Text(TextNode {
            common: common("mind-name"),
            content: TextSource::Bound(item_bind(path(&["name"]))),
            style_token: "body".into(),
            wrap: false,
            max_lines: Some(count(1)),
            selectable: true,
        })),
    });
    let restart = Node::Button(ButtonNode {
        common: common("restart"),
        content: vec![text("restart-label", "Restart")],
        on_activate: command("restart"),
        enabled: lit_bool(true),
    });
    let mut grid = style();
    grid.display = Display::Grid;
    grid.grid_columns = vec![Dimension::Percent(Scalar { value: 50.0 }), Dimension::Percent(Scalar { value: 50.0 })];
    grid.grid_rows = vec![Dimension::Auto, Dimension::Auto];
    let root = Node::Box(BoxNode {
        common: common("root"),
        style: grid,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![load_text, minds, restart],
    });
    SurfaceDocument {
        provider_id: ProviderId::new(SWARM),
        label: seg("dashboard"),
        version: ver(1),
        title: "Swarm".into(),
        root,
        commands: vec![CommandDecl {
            id: CommandId::new("restart"),
            payload_schema: SchemaId::new("gamecult.thing.test.restart.v1"),
            captures: vec![],
            confirm: Some("Restart the swarm?".into()),
        }],
    }
}

const STACK: &str = "provider.stack";

/// A Use of the publisher's card with one argument of each arm and the given slot children.
fn card_use(id: &str, slot: Vec<Node>) -> Node {
    let source = Bind { source: swarm_ref("summary"), member: path(&["load"]), format: None };
    let rows = CollectionSource::Records(RecordsSource {
        provider: None,
        schema: SchemaId::new(SWARM_SCHEMA),
        key_prefix: "mind-".into(),
    });
    let args = vec![
        Arg { name: "title".into(), value: ArgValue::Text(TextArg { value: "Card".into() }) },
        Arg { name: "count".into(), value: ArgValue::Number(NumberArg { value: 3.0 }) },
        Arg { name: "on".into(), value: ArgValue::Bool(BoolArg { value: true }) },
        Arg { name: "source".into(), value: ArgValue::Bind(source) },
        Arg { name: "rows".into(), value: ArgValue::Collection(CollectionArg { source: rows }) },
        Arg { name: "act".into(), value: ArgValue::Command(CommandArg { command: command("open") }) },
        Arg { name: "body".into(), value: ArgValue::Slot(SlotArg { nodes: slot }) },
    ];
    Node::Use(UseNode {
        common: common(id),
        composition: CompositionRef { publisher: STACK.into(), name: seg("card"), version: ver(1) },
        args,
    })
}

fn composition_stack() -> SurfaceDocument {
    // Two levels: the outer card's slot holds a second card.
    let inner = card_use("inner-card", vec![text("inner-note", "nested")]);
    let outer = card_use("outer-card", vec![inner]);
    SurfaceDocument {
        provider_id: ProviderId::new(STACK),
        label: seg("stack"),
        version: ver(1),
        title: "Stack".into(),
        root: boxed("root", vec![outer]),
        commands: vec![CommandDecl {
            id: CommandId::new("open"),
            payload_schema: SchemaId::new("gamecult.thing.test.open.v1"),
            captures: vec![],
            confirm: None,
        }],
    }
}

fn stack_card() -> CompositionDocument {
    let title = Node::Text(TextNode {
        common: common("card-title"),
        content: TextSource::Param(param("title")),
        style_token: "title".into(),
        wrap: true,
        max_lines: None,
        selectable: false,
    });
    let rows = Node::Repeat(RepeatNode {
        common: common("card-rows"),
        collection: CollectionSource::Param(param("rows")),
        key_member: path(&["id"]),
        template: std::boxed::Box::new(Node::Text(TextNode {
            common: common("card-row"),
            content: TextSource::Bound(item_bind(path(&["name"]))),
            style_token: "body".into(),
            wrap: false,
            max_lines: None,
            selectable: false,
        })),
    });
    let act = Node::Button(ButtonNode {
        common: common("card-act"),
        content: vec![text("card-act-label", "Open")],
        on_activate: CommandRef::Param(param("act")),
        enabled: BoolSource::Param(param("on")),
    });
    CompositionDocument {
        publisher: STACK.into(),
        name: seg("card"),
        version: ver(1),
        params: [
            ("title", ParamKind::Text),
            ("count", ParamKind::Number),
            ("on", ParamKind::Bool),
            ("source", ParamKind::Bind),
            ("rows", ParamKind::Collection),
            ("act", ParamKind::Command),
            ("body", ParamKind::Slot),
        ]
        .into_iter()
        .map(|(name, kind)| ParamDecl { name: name.into(), kind })
        .collect(),
        body: boxed("card-root", vec![title, rows, act]),
    }
}

const HOSTILE: &str = "provider.hostile";

fn hostile_use(id: &str, name: &str) -> Node {
    Node::Use(UseNode {
        common: common(id),
        composition: CompositionRef { publisher: HOSTILE.into(), name: seg(name), version: ver(1) },
        args: vec![],
    })
}

fn hostile_surface(label: &str, children: Vec<Node>) -> SurfaceDocument {
    SurfaceDocument {
        provider_id: ProviderId::new(HOSTILE),
        label: seg(label),
        version: ver(1),
        title: label.into(),
        root: boxed("root", children),
        commands: vec![],
    }
}

/// Four surfaces the resolver must refuse or flag, one hostile shape each. A surface whose
/// bytes the contract itself refuses (an unknown union arm) cannot live in a store, so that
/// case is the committed `node-unknown-arm.bin` golden, fed to a fake by the test.
fn hostile() -> Vec<SurfaceDocument> {
    let undeclared = Node::Button(ButtonNode {
        common: common("go"),
        content: vec![text("go-label", "Go")],
        on_activate: command("missing"),
        enabled: lit_bool(true),
    });
    let mismatched = Node::Text(TextNode {
        common: common("mismatch"),
        content: TextSource::Bound(Bind {
            source: StateSource::Record(StateRef {
                provider: Some(ProviderId::new(HOSTILE)),
                schema: SchemaId::new("gamecult.thing.test.nowhere.v1"),
                key: RecordKey::new("row-1"),
            }),
            member: path(&["name"]),
            format: None,
        }),
        style_token: "body".into(),
        wrap: false,
        max_lines: None,
        selectable: false,
    });
    vec![
        hostile_surface("undeclared-command", vec![undeclared]),
        // The composition `dup` emits `shared-id`, which the surface also uses.
        hostile_surface("duplicate-id", vec![hostile_use("dup-use", "dup"), text("shared-id", "also here")]),
        // No composition `ghost` exists anywhere.
        hostile_surface("unresolved-use", vec![hostile_use("ghost-use", "ghost")]),
        hostile_surface("schema-mismatch", vec![mismatched]),
    ]
}

/// The one composition a hostile surface needs: the duplicate-id case cannot expand without it.
fn hostile_dup() -> CompositionDocument {
    CompositionDocument {
        publisher: HOSTILE.into(),
        name: seg("dup"),
        version: ver(1),
        params: vec![],
        body: boxed("dup-root", vec![text("shared-id", "from the composition")]),
    }
}
