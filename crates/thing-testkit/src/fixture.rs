//! The frozen fixture stores: typed contract documents built here, encoded through CultCache
//! under a pinned clock, committed under `fixtures/`, and loaded back through the same door
//! every consumer uses. The bless switch is read in `golden::check` alone.

use std::path::PathBuf;

use cultcache_rs::{CultCache, check_payload_depth};
use thing_contract::*;

use crate::build::*;
use crate::{golden, store};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fixture {
    F01SwarmDashboard,
    F02LoginEffect,
    F03InputTarget,
    F04Form,
    F05ModalOverlay,
    F06ScrollList,
    F07Plot,
    F08EmbedViewport,
    F09CompositionStack,
    F10Hostile,
    F11Deep,
    F12TextEdge,
}

/// The documents of one fixture, each kind in record-key order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FixtureSet {
    pub surfaces: Vec<SurfaceDocument>,
    pub compositions: Vec<CompositionDocument>,
    pub catalogs: Vec<AssetCatalog>,
    pub invocations: Vec<CommandInvocation>,
    pub results: Vec<CommandResult>,
}

impl FixtureSet {
    fn sorted(mut self) -> Self {
        self.surfaces.sort_by_key(SurfaceDocument::record_key);
        self.compositions.sort_by_key(CompositionDocument::record_key);
        self.catalogs.sort_by_key(AssetCatalog::record_key);
        self.invocations.sort_by_key(CommandInvocation::record_key);
        self.results.sort_by_key(CommandResult::record_key);
        self
    }

    fn surfaces(surfaces: Vec<SurfaceDocument>) -> Self {
        Self { surfaces, ..Self::default() }.sorted()
    }

    /// Every document in the set, counted.
    pub fn document_count(&self) -> usize {
        self.surfaces.len() + self.compositions.len() + self.catalogs.len() + self.invocations.len() + self.results.len()
    }
}

impl Fixture {
    pub const ALL: [Fixture; 12] = [
        Fixture::F01SwarmDashboard,
        Fixture::F02LoginEffect,
        Fixture::F03InputTarget,
        Fixture::F04Form,
        Fixture::F05ModalOverlay,
        Fixture::F06ScrollList,
        Fixture::F07Plot,
        Fixture::F08EmbedViewport,
        Fixture::F09CompositionStack,
        Fixture::F10Hostile,
        Fixture::F11Deep,
        Fixture::F12TextEdge,
    ];

    pub fn file_name(self) -> &'static str {
        match self {
            Fixture::F01SwarmDashboard => "f01-swarm-dashboard.surface.cc",
            Fixture::F02LoginEffect => "f02-login-effect.surface.cc",
            Fixture::F03InputTarget => "f03-input-target.surface.cc",
            Fixture::F04Form => "f04-form.surface.cc",
            Fixture::F05ModalOverlay => "f05-modal-overlay.surface.cc",
            Fixture::F06ScrollList => "f06-scroll-list.surface.cc",
            Fixture::F07Plot => "f07-plot.surface.cc",
            Fixture::F08EmbedViewport => "f08-embed-viewport.surface.cc",
            Fixture::F09CompositionStack => "f09-composition-stack.surface.cc",
            Fixture::F10Hostile => "f10-hostile.surface.cc",
            Fixture::F11Deep => "f11-deep.surface.cc",
            Fixture::F12TextEdge => "f12-text-edge.surface.cc",
        }
    }

    pub fn dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures")
    }

    /// The documents the builders produce.
    pub fn build(self) -> FixtureSet {
        match self {
            Fixture::F01SwarmDashboard => FixtureSet::surfaces(vec![swarm_dashboard()]),
            Fixture::F02LoginEffect => login_effect(),
            Fixture::F03InputTarget => input_target(),
            Fixture::F04Form => form(),
            Fixture::F05ModalOverlay => FixtureSet::surfaces(vec![modal_overlay()]),
            Fixture::F06ScrollList => FixtureSet::surfaces(vec![scroll_list()]),
            Fixture::F07Plot => FixtureSet::surfaces(vec![plot()]),
            Fixture::F08EmbedViewport => FixtureSet::surfaces(vec![embed_viewport()]),
            Fixture::F09CompositionStack => {
                FixtureSet { surfaces: vec![composition_stack()], compositions: vec![stack_card()], ..FixtureSet::default() }
                    .sorted()
            }
            Fixture::F10Hostile => {
                FixtureSet { surfaces: hostile(), compositions: vec![hostile_dup()], ..FixtureSet::default() }.sorted()
            }
            Fixture::F11Deep => FixtureSet::surfaces(vec![deep_surface(deepest_accepted())]),
            Fixture::F12TextEdge => FixtureSet::surfaces(vec![text_edge()]),
        }
    }

    /// The file holding the payload one Box level deeper than f11, which the contract refuses.
    pub const DEEP_REFUSED: &'static str = "f11-deep-refused.bin";

    /// The payload of f11's surface with one more Box level than the bound admits: raw bytes,
    /// since no store can hold them.
    pub fn deep_refused_payload() -> Vec<u8> {
        rmp_serde::to_vec(&deep_surface(deepest_accepted() + 1)).unwrap()
    }

    /// Bless or compare the committed file of the refused payload; returns the committed bytes.
    pub fn write_deep_refused() -> Vec<u8> {
        golden::check(&Self::dir(), Self::DEEP_REFUSED, &Self::deep_refused_payload())
    }

    /// Encode the built documents into a store and bless or compare the committed file; returns
    /// the committed bytes.
    pub fn write(self) -> Vec<u8> {
        let set = self.build();
        let bytes = store::bytes(|cache| {
            for surface in &set.surfaces {
                store::put_pinned(cache, &surface.record_key(), surface);
            }
            for composition in &set.compositions {
                store::put_pinned(cache, &composition.record_key(), composition);
            }
            for catalog in &set.catalogs {
                store::put_pinned(cache, &catalog.record_key(), catalog);
            }
            for invocation in &set.invocations {
                store::put_pinned(cache, &invocation.record_key(), invocation);
            }
            for result in &set.results {
                store::put_pinned(cache, &result.record_key(), result);
            }
        });
        golden::check(&Self::dir(), self.file_name(), &bytes)
    }

    /// The committed store, opened through the contract. Opening creates a lock file beside the
    /// store, so this opens a copy in a directory of its own, removed once the store is read:
    /// the fixtures directory is never written.
    pub fn open(self) -> CultCache {
        let work = store::scratch_dir("open");
        let copy = work.join(self.file_name());
        std::fs::copy(Self::dir().join(self.file_name()), &copy).unwrap();
        let cache = store::open(&copy);
        let _ = std::fs::remove_dir_all(&work);
        cache
    }

    /// The committed store, decoded through the contract.
    pub fn load(self) -> FixtureSet {
        let cache = self.open();
        FixtureSet {
            surfaces: cache.get_all().unwrap(),
            compositions: cache.get_all().unwrap(),
            catalogs: cache.get_all().unwrap(),
            invocations: cache.get_all().unwrap(),
            results: cache.get_all().unwrap(),
        }
        .sorted()
    }
}

const SWARM: &str = "provider.swarm";
const SWARM_SCHEMA: &str = "gamecult.thing3.test.swarm.v1";

fn token(name: &str) -> ColorVal {
    ColorVal::Token(ThemeToken { name: name.into() })
}

fn swarm_ref(key: &str) -> StateSource {
    StateSource::Record(StateRef {
        provider: Some(SWARM.into()),
        schema: SWARM_SCHEMA.into(),
        key: key.into(),
    })
}

fn swarm_dashboard() -> SurfaceDocument {
    let load = Bind {
        source: swarm_ref("summary"),
        member: path(&["Load"]),
        format: Some(Format::Number(NumberFormat { precision: count(1), percent: true, unit: None })),
        transform: None,
    };
    let load_text = Node::Text(TextNode {
        common: common("load"),
        content: ValString::Bind(load),
        style_token: "title".into(),
        wrap: false,
        max_lines: Some(count(1)),
        selectable: false,
        axes: vec![],
        features: vec![],
        palette: None,
        ellipsis: None,
        spans: None,
    });
    let minds = Node::Repeat(RepeatNode {
        common: common("minds"),
        collection: CollectionSource::Records(RecordsSource {
            provider: Some(SWARM.into()),
            schema: SWARM_SCHEMA.into(),
            key_prefix: "mind-".into(),
        }),
        key_member: path(&["Id"]),
        template: std::boxed::Box::new(Node::Text(TextNode {
            common: common("mind-name"),
            content: ValString::Bind(item_bind(path(&["Name"]))),
            style_token: "body".into(),
            wrap: false,
            max_lines: Some(count(1)),
            selectable: true,
            axes: vec![],
            features: vec![],
            palette: None,
            ellipsis: None,
            spans: None,
        })),
    });
    let restart = Node::Button(ButtonNode {
        common: common("restart"),
        content: vec![text("restart-label", "Restart")],
        on_activate: command("restart"),
        enabled: lit_bool(true),
        active: None,
        tooltip_node: None,
        arg: None,
    });
    let mut grid = style();
    grid.display = Display::Grid;
    grid.grid_columns = vec![pct(50.0), pct(50.0)];
    grid.grid_rows = vec![DimensionVal::Auto, DimensionVal::Auto];
    let root = Node::Box(BoxNode {
        common: common("root"),
        style: grid,
        paint: Paint {
            background: Some(solid(token("thing.surface"))),
            border: None,
            radii: radii(8.0),
            shadow: None,
        },
        role: Role::Group,
        children: vec![load_text, minds, restart],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    SurfaceDocument {
        provider_id: SWARM.into(),
        label: seg("dashboard"),
        version: ver(1),
        title: "Swarm".into(),
        root,
        commands: vec![CommandDecl {
            id: "restart".into(),
            payload_schema: "gamecult.thing3.test.restart.v1".into(),
            captures: vec![],
            confirm: Some("Restart the swarm?".into()),
        }],
        shortcuts: vec![],
        styles: None,
    }
}

const STACK: &str = "provider.stack";

/// A Use of the publisher's card with one argument of each arm and the given slot children.
fn card_use(id: &str, slot: Vec<Node>) -> Node {
    let source = Bind { source: swarm_ref("summary"), member: path(&["Load"]), format: None, transform: None };
    let rows = CollectionSource::Records(RecordsSource {
        provider: None,
        schema: SWARM_SCHEMA.into(),
        key_prefix: "mind-".into(),
    });
    let args = vec![
        Arg { name: "title".into(), value: Box::new(ArgValue::Text(TextArg { value: "Card".into() })) },
        Arg { name: "count".into(), value: Box::new(ArgValue::Number(NumberArg { value: fin(3.0) })) },
        Arg { name: "on".into(), value: Box::new(ArgValue::Bool(BoolArg { value: true })) },
        Arg { name: "source".into(), value: Box::new(ArgValue::Bind(source)) },
        Arg { name: "rows".into(), value: Box::new(ArgValue::Collection(CollectionArg { source: rows })) },
        Arg { name: "act".into(), value: Box::new(ArgValue::Command(CommandArg { command: command("open") })) },
        Arg { name: "body".into(), value: Box::new(ArgValue::Slot(SlotArg { nodes: slot })) },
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
    // A compiled-in composition: thing.std is never asked of the port.
    let std_stat = Node::Use(UseNode {
        common: common("std-stat"),
        composition: CompositionRef { publisher: "thing.std".into(), name: seg("stat"), version: ver(1) },
        args: vec![
            Arg { name: "label".into(), value: Box::new(ArgValue::Text(TextArg { value: "Load".into() })) },
            Arg {
                name: "value".into(),
                value: Box::new(ArgValue::Bind(Bind { source: swarm_ref("summary"), member: path(&["Load"]), format: None, transform: None })),
            },
        ],
    });
    SurfaceDocument {
        provider_id: STACK.into(),
        label: seg("stack"),
        version: ver(1),
        title: "Stack".into(),
        root: boxed("root", vec![std_stat, outer]),
        commands: vec![CommandDecl {
            id: "open".into(),
            payload_schema: "gamecult.thing3.test.open.v1".into(),
            captures: vec![],
            confirm: None,
        }],
        shortcuts: vec![],
        styles: None,
    }
}

fn stack_card() -> CompositionDocument {
    let title = Node::Text(TextNode {
        common: common("card-title"),
        content: ValString::Param(param("title")),
        style_token: "title".into(),
        wrap: true,
        max_lines: None,
        selectable: false,
        axes: vec![],
        features: vec![],
        palette: None,
        ellipsis: None,
        spans: None,
    });
    let rows = Node::Repeat(RepeatNode {
        common: common("card-rows"),
        collection: CollectionSource::Param(param("rows")),
        key_member: path(&["Id"]),
        template: std::boxed::Box::new(Node::Text(TextNode {
            common: common("card-row"),
            content: ValString::Bind(item_bind(path(&["Name"]))),
            style_token: "body".into(),
            wrap: false,
            max_lines: None,
            selectable: false,
            axes: vec![],
            features: vec![],
            palette: None,
            ellipsis: None,
            spans: None,
        })),
    });
    let act = Node::Button(ButtonNode {
        common: common("card-act"),
        content: vec![text("card-act-label", "Open")],
        on_activate: CommandRef::Param(param("act")),
        enabled: ValBool::Param(param("on")),
        active: None,
        tooltip_node: None,
        arg: None,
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
        body: boxed("card-root", vec![title, rows, act, Node::Slot(SlotNode { param: param("body") })]),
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
        provider_id: HOSTILE.into(),
        label: seg(label),
        version: ver(1),
        title: label.into(),
        root: boxed("root", children),
        commands: vec![],
        shortcuts: vec![],
        styles: None,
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
        active: None,
        tooltip_node: None,
        arg: None,
    });
    let mismatched = Node::Text(TextNode {
        common: common("mismatch"),
        content: ValString::Bind(Bind {
            source: StateSource::Record(StateRef {
                provider: Some(HOSTILE.into()),
                schema: "gamecult.thing3.test.nowhere.v1".into(),
                key: "row-1".into(),
            }),
            member: path(&["Name"]),
            format: None,
            transform: None,
        }),
        style_token: "body".into(),
        wrap: false,
        max_lines: None,
        selectable: false,
        axes: vec![],
        features: vec![],
        palette: None,
        ellipsis: None,
        spans: None,
    });
    vec![
        hostile_surface("undeclared-command", vec![undeclared]),
        // The composition `dup` emits `shared-id`, which expands to `dup-use/shared-id`; the surface
        // authors that same id beside the Use.
        hostile_surface("duplicate-id", vec![hostile_use("dup-use", "dup"), text("dup-use/shared-id", "also here")]),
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

// The nine fixtures below bind to test schemas only; the state scripts that fill them belong to
// the bind cut, so no provider state record lives in a fixture.

const TEST_SCHEMA_ROOT: &str = "gamecult.thing3.test";

fn decl(id: &str, captures: &[&str], confirm: Option<&str>) -> CommandDecl {
    CommandDecl {
        id: id.into(),
        payload_schema: format!("{TEST_SCHEMA_ROOT}.{id}.v1"),
        captures: captures.iter().map(|node| nid(node)).collect(),
        confirm: confirm.map(Into::into),
    }
}

fn record_member(provider: &str, schema: &str, key: &str, member: &[&str]) -> Bind {
    Bind {
        source: StateSource::Record(StateRef {
            provider: Some(provider.into()),
            schema: format!("{TEST_SCHEMA_ROOT}.{schema}.v1"),
            key: key.into(),
        }),
        member: path(member),
        format: None,
        transform: None,
    }
}

fn surface(provider: &str, label: &str, root: Node, commands: Vec<CommandDecl>) -> SurfaceDocument {
    SurfaceDocument {
        provider_id: provider.into(),
        label: seg(label),
        version: ver(1),
        title: label.into(),
        root,
        commands,
        shortcuts: vec![],
        styles: None,
    }
}

/// An invocation of `command` on `surface`, issued at the pinned clock.
fn invoke(surface: &SurfaceDocument, id: &str, command: &str, source: &str, captured: Vec<CapturedInput>) -> CommandInvocation {
    CommandInvocation {
        invocation_id: id.into(),
        surface_key: surface.record_key(),
        surface_version: surface.version.clone(),
        command: command.into(),
        payload: RecordPayload {
            schema: format!("{TEST_SCHEMA_ROOT}.{command}.v1"),
            // An empty MessagePack array: the payload record has no slots to fill.
            bytes: vec![0x90],
        },
        captured,
        client: "renderer.web".into(),
        issued_at: store::PINNED_CLOCK.into(),
        delegation: None,
        source: nid(source),
        items: Vec::new(),
        arg: None,
    }
}

fn captured(node: &str, value: InputValue) -> CapturedInput {
    CapturedInput { node: nid(node), value }
}

fn text_input(id: &str, kind: InputKind, initial: &str, submit: CommandRef) -> Node {
    Node::TextInput(TextInputNode {
        common: common(id),
        multiline: false,
        input_kind: kind,
        placeholder: lit_text(id),
        initial: lit_text(initial),
        submit,
        on_change: None,
        enabled: None,
        read_only: None,
        max_length: None,
    })
}

fn button(id: &str, label: &str, on_activate: CommandRef) -> Node {
    Node::Button(ButtonNode {
        common: common(id),
        content: vec![text(&format!("{id}-label"), label)],
        on_activate,
        enabled: lit_bool(true),
        active: None,
        tooltip_node: None,
        arg: None,
    })
}

fn login_effect() -> FixtureSet {
    let root = boxed(
        "root",
        vec![
            text_input("username", InputKind::Text, "", command("sign-in")),
            button("sign-in-button", "Sign in", command("sign-in")),
        ],
    );
    let login = surface(
        "provider.login",
        "login",
        root,
        vec![decl("sign-in", &["username"], None), decl("login-resume", &[], None)],
    );
    let invocation = invoke(
        &login,
        "6d1c0f52-7a0e-4b53-8f3d-2a9e4c7b1d10",
        "sign-in",
        "sign-in-button",
        vec![captured("username", InputValue::Text(TextValue { value: "ada".into() }))],
    );
    // The answer arrives in two steps: Pending, then Completed, whose effect sends the user to
    // an external page and names the command that runs when they return.
    let results = vec![
        CommandResult::pending(&invocation, seq(1), "waiting for the identity provider"),
        CommandResult::completed(
            &invocation,
            seq(2),
            None,
            false,
            Some(Effect::OpenExternal(OpenExternalEffect {
                url: "https://login.example.test/authorize".into(),
                resume: command("login-resume"),
            })),
        ),
    ];
    FixtureSet { surfaces: vec![login], invocations: vec![invocation], results, ..FixtureSet::default() }.sorted()
}

fn input_target() -> FixtureSet {
    let provider = "provider.muninn";
    let board = Node::Image(ImageNode {
        common: common("board"),
        catalog: "targets".into(),
        asset: "board".into(),
        fit: ImageFit::Contain,
        alt: lit_text("The board the target sits on"),
        tooltip_node: None,
    });
    let label = Node::Text(TextNode {
        common: common("target-label"),
        content: ValString::Bind(record_member(provider, "target", "cursor", &["Label"])),
        style_token: "body".into(),
        wrap: false,
        max_lines: Some(count(1)),
        selectable: false,
        axes: vec![],
        features: vec![],
        palette: None,
        ellipsis: None,
        spans: None,
    });
    // An absolute Box over the Image: insets from the root's top and left edges, a fixed size.
    let mut over = style();
    over.position = Position::Absolute;
    over.inset = InsetVal { top: Some(px(120.0)), right: None, bottom: None, left: Some(px(200.0)) };
    over.size = size2(px(48.0), px(48.0));
    let target = Node::Box(BoxNode {
        common: common("target"),
        style: over,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![label],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let mut frame = style();
    frame.size = size2(px(640.0), px(360.0));
    let root = Node::Box(BoxNode {
        common: common("root"),
        style: frame,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![board, target],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let catalog = AssetCatalog {
        provider_id: provider.into(),
        catalog_id: seg("targets"),
        version: ver(1),
        assets: vec![AssetEntry {
            id: "board".into(),
            media_type: "image/png".into(),
            uri: "asset://provider.muninn/board.png".into(),
            width: count(640),
            height: count(360),
        }],
    };
    FixtureSet {
        surfaces: vec![surface(provider, "input-target", root, vec![])],
        catalogs: vec![catalog],
        ..FixtureSet::default()
    }
    .sorted()
}

fn form() -> FixtureSet {
    let provider = "provider.settings";
    let toggle = Node::Toggle(ToggleNode {
        common: common("enabled"),
        checked: ValBool::Bind(record_member(provider, "settings", "current", &["Enabled"])),
        on_change: command("save"),
        enabled: None,
    });
    let slider = Node::Slider(SliderNode {
        common: common("volume"),
        min: fin(0.0),
        max: fin(1.0),
        step: non_neg(0.05),
        value: ValFiniteF64::Bind(record_member(provider, "settings", "current", &["Volume"])),
        commit: command("save"),
        on_scrub: None,
        enabled: None,
    });
    let select = Node::Select(SelectNode {
        common: common("theme"),
        options: OptionList::Literal(LiteralOptions {
            options: vec![
                SelectOption { value: "dark".into(), label: "Dark".into() },
                SelectOption { value: "light".into(), label: "Light".into() },
            ],
        }),
        value: record_member(provider, "settings", "current", &["Theme"]),
        on_change: command("save"),
        enabled: None,
    });
    let port = text_input("port", InputKind::Number, "8080", command("save"));
    let root = boxed("root", vec![toggle, slider, select, port]);
    let form = surface(provider, "form", root, vec![decl("save", &["enabled", "volume", "theme", "port"], None)]);
    let invocation = invoke(
        &form,
        "0b7e44aa-31c9-4e0d-a6f2-95d8c3e1b277",
        "save",
        "enabled",
        vec![
            captured("enabled", InputValue::Bool(BoolValue { value: true })),
            captured("volume", InputValue::Number(NumberValue { value: fin(0.75) })),
            captured("theme", InputValue::Choice(ChoiceValue { value: "dark".into() })),
            captured("port", InputValue::Number(NumberValue { value: fin(8080.0) })),
        ],
    );
    // The save succeeds and clears the drafts the invocation captured.
    let result = CommandResult::completed(&invocation, seq(1), Some(ver(2)), true, None);
    FixtureSet { surfaces: vec![form], invocations: vec![invocation], results: vec![result], ..FixtureSet::default() }
        .sorted()
}

fn modal_overlay() -> SurfaceDocument {
    let dialog = Node::Box(BoxNode {
        common: common("dialog"),
        style: style(),
        paint: Paint {
            background: Some(solid(ColorVal::Rgba(rgba_u8(0x2c, 0x2c, 0x3e, 0xff)))),
            border: None,
            radii: radii(6.0),
            shadow: None,
        },
        role: Role::Dialog,
        children: vec![
            text("dialog-title", "Delete the archive?"),
            button("confirm", "Delete", command("confirm")),
            button("cancel", "Cancel", command("dismiss")),
        ],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let overlay = Node::Overlay(OverlayNode {
        common: common("confirm-overlay"),
        anchor: Anchor::Viewport,
        modal: true,
        dismiss: command("dismiss"),
        children: vec![dialog],
    });
    surface(
        "provider.dialog",
        "modal",
        boxed("root", vec![text("page-text", "The archive holds 12 items."), overlay]),
        vec![decl("confirm", &[], Some("Delete the archive?")), decl("dismiss", &[], None)],
    )
}

fn scroll_list() -> SurfaceDocument {
    let provider = "provider.feed";
    let row = Node::Box(BoxNode {
        common: common("item-row"),
        style: style(),
        paint: plain_paint(),
        role: Role::ListItem,
        children: vec![Node::Text(TextNode {
            common: common("item-title"),
            content: ValString::Bind(item_bind(path(&["Title"]))),
            style_token: "body".into(),
            wrap: false,
            max_lines: Some(count(1)),
            selectable: false,
            axes: vec![],
            features: vec![],
            palette: None,
            ellipsis: None,
            spans: None,
        })],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let items = Node::Repeat(RepeatNode {
        common: common("items"),
        collection: CollectionSource::Records(RecordsSource {
            provider: Some(provider.into()),
            schema: format!("{TEST_SCHEMA_ROOT}.item.v1"),
            key_prefix: "item-".into(),
        }),
        key_member: path(&["Id"]),
        template: std::boxed::Box::new(row),
    });
    let mut list = style();
    list.overflow = Overflow::Scroll;
    list.size = size2(pct(100.0), px(400.0));
    let root = Node::Box(BoxNode {
        common: common("root"),
        style: list,
        paint: plain_paint(),
        role: Role::List,
        children: vec![items],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    surface(provider, "scroll-list", root, vec![])
}

fn plot() -> SurfaceDocument {
    let provider = "provider.market";
    let series = || record_member(provider, "series", "prices", &["Values"]);
    let mark = |id: &str, mark: PlotMark, x: (Option<f64>, Option<f64>), y: (Option<f64>, Option<f64>)| {
        Node::Plot(PlotNode {
            common: common(id),
            series: series(),
            mark,
            x_min: x.0.map(fin),
            x_max: x.1.map(fin),
            y_min: y.0.map(fin),
            y_max: y.1.map(fin),
            width: None,
            height: None,
            on_pointer: None,
            on_wheel: None,
            stroke_paint: None,
            fill_paint: None,
            stroke_width: None,
            glow: None,
            guide_color: None,
            peak_marker: None,
            extra_series: None,
        })
    };
    let root = boxed(
        "root",
        vec![
            mark("line", PlotMark::Line, (None, None), (None, None)),
            mark("bar", PlotMark::Bar, (None, None), (Some(0.0), None)),
            mark("area", PlotMark::Area, (Some(0.0), Some(99.0)), (Some(-1.0), Some(1.0))),
        ],
    );
    surface(provider, "plot", root, vec![])
}

fn embed_viewport() -> SurfaceDocument {
    let embed = Node::Embed(EmbedNode {
        common: common("viewport"),
        slot_kind: "viewport.world".into(),
        slot_id: "main".into(),
        width: non_neg(320.0),
        height: non_neg(180.0),
    });
    let mut row = style();
    row.direction = Direction::Row;
    let root = Node::Box(BoxNode {
        common: common("root"),
        style: row,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![text("before", "before"), embed, text("after", "after")],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    surface("provider.viewport", "embed-viewport", root, vec![])
}

/// A chain of `levels` Boxes, each the only child of the last, the innermost empty.
fn deep_surface(levels: usize) -> SurfaceDocument {
    let mut chain = boxed(&format!("deep-{}", levels - 1), vec![]);
    for level in (0..levels - 1).rev() {
        chain = boxed(&format!("deep-{level}"), vec![chain]);
    }
    surface("provider.deep", "deep", chain, vec![])
}

/// The most Box levels whose surface payload CultCache's depth check accepts, found by trying
/// one more level until the check refuses. The bound is CultCache's, never restated here.
fn deepest_accepted() -> usize {
    let mut levels = 1;
    while check_payload_depth(&rmp_serde::to_vec(&deep_surface(levels + 1)).unwrap()).is_ok() {
        levels += 1;
    }
    levels
}

fn text_edge() -> SurfaceDocument {
    let paragraph = "The quick brown fox jumps over the lazy dog while the evening light slides across the \
                     valley, and the long paragraph keeps going so that any reasonable column must break it \
                     across several lines. "
        .repeat(4);
    let samples = [
        // Hebrew and Arabic runs inside a Latin sentence.
        ("bidi", "Hello \u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5e2}\u{5d5}\u{5dc}\u{5dd} and \u{645}\u{631}\u{62d}\u{628}\u{627} \u{628}\u{627}\u{644}\u{639}\u{627}\u{644}\u{645} then 123 end."),
        // Han, kana, hangul and fullwidth Latin: two columns each.
        ("cjk", "\u{65e5}\u{672c}\u{8a9e}\u{30c6}\u{30b9}\u{30c8} \u{4f60}\u{597d}\u{4e16}\u{754c} \u{d55c}\u{ad6d}\u{c5b4} \u{ff21}\u{ff22}\u{ff23}\u{ff11}\u{ff12}\u{ff13}"),
        // Marks that attach to the letter before them.
        ("combining", "e\u{301} a\u{308} n\u{303} o\u{302}\u{323} z\u{35b}\u{34f}\u{300}"),
        // A family, a skin-toned technologist and a flag, each one cluster of joined scalars.
        ("emoji-zwj", "\u{1f469}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466} \u{1f468}\u{1f3fd}\u{200d}\u{1f4bb} \u{1f3f3}\u{fe0f}\u{200d}\u{1f308}"),
        ("long-wrap", paragraph.as_str()),
    ];
    let nodes = samples
        .iter()
        .map(|(id, content)| {
            Node::Text(TextNode {
                common: common(id),
                content: lit_text(content),
                style_token: "body".into(),
                wrap: true,
                max_lines: None,
                selectable: true,
                axes: vec![],
                features: vec![],
                palette: None,
                ellipsis: None,
                spans: None,
            })
        })
        .collect();
    surface("provider.text", "text-edge", boxed("root", nodes), vec![])
}
