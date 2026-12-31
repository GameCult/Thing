//! End-to-end integration tests running `ProviderSurface` + `wire` through `Core::frame`
//! (Resolver, Binder, layout, Theme::std() render, Commands::activate/mint, and CommandResult).

use thing_contract::authoring::{
    __cultcache::{SchemaCatalogMember, SlotRecord},
    __serde::{
        Deserialize, Deserializer, Serialize, Serializer,
        de::{self, SeqAccess, Visitor},
        ser::SerializeTuple,
    },
    ColorToken, ProviderSurface, Reply, StateHandle, TextToken, px, size2,
};
use thing_contract::{
    BoolValue, BoxStyle, ChoiceValue, CommandResult, Count, DatabaseEntry, InputValue, Node, NodeId, NumberFormat,
    Outcome, Paint, ProviderId, RecordKey, SchemaId, Segment, SurfaceDocument, ThingChoice, ThingFields, Version,
    wire,
};
use thing_core::bind::Binder;
use thing_core::command::{Activation, ActivationKind};
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton};
use thing_core::layout::{LayoutFrame, Metrics, Rect, layout};
use thing_core::port::{Address, Ledger};
use thing_core::render::{CornerRadii, FillPaint, RenderOp, TextRunRef};
use thing_core::resolve::{Limits, resolve};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;

#[derive(Clone, Copy, Debug, PartialEq, Eq, ThingChoice)]
enum ShipMode {
    #[thing(wire = "docked", label = "Docked")]
    Docked,
    #[thing(wire = "warp", label = "Warp")]
    Warp,
}

#[derive(Clone, Debug, PartialEq, ThingFields)]
struct CrewItem {
    #[cultcache(key = 0)]
    key: String,
    #[cultcache(key = 1)]
    label: String,
}

impl SlotRecord for CrewItem {
    fn __slots_array() {}
}

impl Serialize for CrewItem {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut tuple = serializer.serialize_tuple(2)?;
        tuple.serialize_element(&self.key)?;
        tuple.serialize_element(&self.label)?;
        tuple.end()
    }
}

impl<'de> Deserialize<'de> for CrewItem {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = CrewItem;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("CrewItem slots")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let key = seq.next_element()?.ok_or_else(|| de::Error::missing_field("key"))?;
                let label = seq.next_element()?.ok_or_else(|| de::Error::missing_field("label"))?;
                Ok(CrewItem { key, label })
            }
        }
        deserializer.deserialize_tuple(2, V)
    }
}

#[derive(Clone, Debug, PartialEq, ThingFields)]
#[cultcache(type = "test.e2e.ship.v1")]
struct ShipProfile {
    #[cultcache(key = 0)]
    #[thing(label = "Ship Name", order = 1)]
    name: String,

    #[cultcache(key = 1)]
    #[thing(label = "Crew Limit", order = 2)]
    crew_limit: i64,

    #[cultcache(key = 2)]
    #[thing(label = "Armed", order = 3)]
    armed: bool,

    #[cultcache(key = 3)]
    #[thing(label = "Mode", choice, order = 4)]
    mode: ShipMode,

    #[cultcache(key = 4)]
    #[thing(label = "Registry", readonly, order = 5)]
    registry: String,

    #[cultcache(key = 5)]
    #[thing(hidden)]
    secret: String,

    #[cultcache(key = 6)]
    #[thing(no_inspect)]
    crew: Vec<CrewItem>,
}

impl Serialize for ShipProfile {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut tuple = serializer.serialize_tuple(7)?;
        tuple.serialize_element(&self.name)?;
        tuple.serialize_element(&self.crew_limit)?;
        tuple.serialize_element(&self.armed)?;
        tuple.serialize_element(&self.mode)?;
        tuple.serialize_element(&self.registry)?;
        tuple.serialize_element(&self.secret)?;
        tuple.serialize_element(&self.crew)?;
        tuple.end()
    }
}

impl<'de> Deserialize<'de> for ShipProfile {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ShipProfile;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("ShipProfile slots")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                Ok(ShipProfile {
                    name: seq.next_element()?.ok_or_else(|| de::Error::missing_field("name"))?,
                    crew_limit: seq.next_element()?.ok_or_else(|| de::Error::missing_field("crew_limit"))?,
                    armed: seq.next_element()?.ok_or_else(|| de::Error::missing_field("armed"))?,
                    mode: seq.next_element()?.ok_or_else(|| de::Error::missing_field("mode"))?,
                    registry: seq.next_element()?.ok_or_else(|| de::Error::missing_field("registry"))?,
                    secret: seq.next_element()?.ok_or_else(|| de::Error::missing_field("secret"))?,
                    crew: seq.next_element()?.ok_or_else(|| de::Error::missing_field("crew"))?,
                })
            }
        }
        deserializer.deserialize_tuple(7, V)
    }
}

impl DatabaseEntry for ShipProfile {
    const TYPE: &'static str = "test.e2e.ship.v1";
    const SCHEMA_NAME: &'static str = "test.e2e.ship.v1";

    fn schema_members() -> Vec<SchemaCatalogMember> {
        let row = |slot, member_name: &str, type_name: &str| SchemaCatalogMember {
            slot,
            member_name: member_name.to_string(),
            type_name: type_name.to_string(),
            is_reference: false,
            is_many: false,
            target_schema_name: None,
            is_name: false,
            index_alias: None,
        };
        vec![
            row(0, "Name", "System.String"),
            row(1, "CrewLimit", "System.Int64"),
            row(2, "Armed", "System.Boolean"),
            row(3, "Mode", "System.String"),
            row(4, "Registry", "System.String"),
            row(5, "Secret", "System.String"),
            row(6, "Crew", "System.Collections.Generic.List<System.Object>"),
        ]
    }
}

#[derive(Default)]
struct ShipCtx {
    saves: Vec<(String, i64, bool, ShipMode)>,
    boosts: Vec<String>,
    edits: Vec<ShipProfileEdit>,
}

fn provider() -> ProviderId {
    ProviderId::new("provider.e2e")
}

fn seg(s: &str) -> Segment {
    Segment::new(s).unwrap()
}

fn ver(v: i64) -> Version {
    Version::new(v).unwrap()
}

fn find_rect(document: &SurfaceDocument, state: &mut MemState, viewport: (f32, f32), node_id: &NodeId) -> Rect {
    let limits = Limits::default();
    let tree = resolve(document, state, &limits).tree.expect("resolves");
    let mut binder = Binder::new(limits);
    binder.bind(tree, state, &mut Ledger::new());
    let bound = binder.tree(&document.record_key()).expect("bound");
    let frame = LayoutFrame { viewport, scale: 1.0, metrics: Metrics::Cells };
    let laid = layout(bound, &frame, &mut FixedMeasure::cells()).expect("layout");
    laid.nodes
        .iter()
        .find(|n| &n.id == node_id)
        .unwrap_or_else(|| panic!("node {} not found in laid tree", node_id.as_str()))
        .rect
}

fn click_events(rect: Rect) -> Vec<InputEvent> {
    let at = (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
    let modifiers = Modifiers::default();
    vec![
        InputEvent::PointerDown { at, button: PointerButton::Primary, modifiers },
        InputEvent::PointerUp { at, button: PointerButton::Primary, modifiers },
    ]
}

fn ctrl_a() -> InputEvent {
    InputEvent::Key {
        key: Key::Char('a'),
        modifiers: Modifiers { ctrl: true, ..Modifiers::default() },
        repeat: false,
    }
}

#[test]
fn theme_tokens_resolve_in_theme_std() {
    let theme = Theme::std();
    for &color in ColorToken::ALL {
        assert!(
            theme.resolve(&color.into_color_ref()).is_some(),
            "ColorToken {:?} ({}) missing from Theme::std()",
            color,
            color.as_str()
        );
    }
    for &text in TextToken::ALL {
        assert!(
            theme.text.contains_key(text.as_str()),
            "TextToken {:?} ({}) missing from Theme::std()",
            text,
            text.as_str()
        );
    }

    let surface = ProviderSurface::<()>::build(provider(), seg("tokens"), ver(1), "Tokens", |ui| {
        ui.column(|ui| {
            for &color in ColorToken::ALL {
                let paint = Paint {
                    background: Some(thing_contract::FillPaint::Solid(thing_contract::SolidFill {
                        color: color.into_color_ref(),
                    })),
                    border: Some(thing_contract::Border {
                        fill: thing_contract::FillPaint::Solid(thing_contract::SolidFill {
                            color: color.into_color_ref(),
                        }),
                        width: 1.0,
                    }),
                    radii: thing_contract::CornerRadii::uniform(2.0),
                    shadow: None,
                };
                ui.row_styled(
                    BoxStyle { size: size2(px(32.0), px(16.0)), ..BoxStyle::default() },
                    paint,
                    |_| {},
                );
            }
            for &tok in TextToken::ALL {
                ui.text_styled("sample", tok, false, Some(Count::new(1).unwrap()), false);
            }
        });
    });

    let (surf_key, surf_bytes) = surface.encode_surface().unwrap();
    let mut state = MemState::new();
    state.put_raw(
        Address {
            provider: provider(),
            schema: SchemaId::new(SurfaceDocument::SCHEMA_NAME),
            key: RecordKey::new(surf_key),
        },
        surf_bytes,
    );

    let mut core = Core::new(Config::new(Metrics::Pixels, "renderer.e2e"), Box::new(FixedMeasure::pixels()));
    let mut ids = SeqIds::new();
    core.show(provider(), RecordKey::new(surface.surface_key()));
    let out = core.frame(
        FrameInput { now: Timestamp(1), viewport: (800.0, 600.0), scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(out.diagnostics, vec![]);
    assert!(!out.ir.ops.is_empty());
}

#[test]
fn e2e_core_frame_wire_roundtrip() {
    let state_handle = StateHandle::<ShipProfile>::new("main");
    let mut h_name = None;
    let mut h_limit = None;
    let mut h_armed = None;
    let mut h_mode = None;
    let mut save_cmd = None;
    let mut boost_cmd = None;

    let surface = ProviderSurface::<ShipCtx>::build(provider(), seg("ship"), ver(1), "Ship Console", |ui| {
        ui.column(|ui| {
            ui.title(state_handle.field(ShipProfile::NAME));
            ui.text(state_handle.field(ShipProfile::CREW_LIMIT).format(NumberFormat::fixed(0)));

            let n = ui.field_labeled(state_handle.field(ShipProfile::NAME));
            let l = ui.field_labeled(state_handle.field(ShipProfile::CREW_LIMIT));
            let a = ui.field_labeled(state_handle.field(ShipProfile::ARMED));
            let m = ui.field_labeled(state_handle.field(ShipProfile::MODE));
            h_name = Some(n);
            h_limit = Some(l);
            h_armed = Some(a);
            h_mode = Some(m);

            save_cmd = Some(ui.button_capturing("Save", (n, l, a, m), move |ctx, (name, limit, armed, mode)| {
                if limit <= 0 {
                    return Reply::deny_node(l, "crew limit must be positive");
                }
                ctx.saves.push((name, limit, armed, mode));
                Reply::completed(ver(2))
            }));

            ui.repeat(state_handle.collection(ShipProfile::CREW), CrewItem::KEY, |ui, crew| {
                ui.row(|ui| {
                    ui.text(crew.field(CrewItem::LABEL));
                    boost_cmd = Some(ui.button("Boost", |ctx, key| {
                        ctx.boosts.push(key.to_string());
                        Reply::ok()
                    }));
                });
            });

            ui.inspect(&state_handle, |ctx, edit| {
                ctx.edits.push(edit);
                Reply::ok()
            });
        });
    });

    let mut ship = ShipProfile {
        name: "Defiant".into(),
        crew_limit: 5,
        armed: false,
        mode: ShipMode::Docked,
        registry: "NX-74205".into(),
        secret: "classified".into(),
        crew: vec![CrewItem { key: "c1".into(), label: "Kira".into() }],
    };

    let mut mem = MemState::new();
    let (surf_key, surf_bytes) = surface.encode_surface().unwrap();
    mem.put_raw(
        Address {
            provider: provider(),
            schema: SchemaId::new(SurfaceDocument::SCHEMA_NAME),
            key: RecordKey::new(surf_key),
        },
        surf_bytes,
    );
    let (state_key, state_bytes) = wire::encode_state("main", &ship).unwrap();
    mem.put_state_raw(
        Address {
            provider: provider(),
            schema: SchemaId::new(ShipProfile::SCHEMA_NAME),
            key: RecordKey::new(state_key),
        },
        state_bytes,
        &wire::schema_members::<ShipProfile>(),
    );

    let viewport = (120.0, 60.0);
    let mut core = Core::new(Config::new(Metrics::Cells, "renderer.e2e"), Box::new(FixedMeasure::cells()));
    let mut ids = SeqIds::new();
    core.show(provider(), RecordKey::new(surface.surface_key()));

    let mut tick = 10i64;
    let frame_initial = core.frame(
        FrameInput { now: Timestamp(tick), viewport, scale: 1.0, events: vec![] },
        Ports { state: &mut mem, ids: &mut ids },
    );
    assert_eq!(frame_initial.diagnostics, vec![]);
    assert!(!frame_initial.ir.ops.is_empty());

    // Look up declared node IDs from surface command decls
    let save_id = save_cmd.unwrap().id().clone();
    let save_decl = surface.document().commands.iter().find(|c| c.id == save_id).unwrap();
    let name_node = save_decl.captures[0].clone();
    let limit_node = save_decl.captures[1].clone();
    let armed_node = save_decl.captures[2].clone();
    let mode_node = save_decl.captures[3].clone();

    let save_btn_id = match &surface.document().root {
        Node::Box(root) => root
            .children
            .iter()
            .find_map(|n| match n {
                Node::Button(b) if matches!(&b.on_activate, thing_contract::CommandRef::Id(r) if r.id == save_id) => {
                    Some(b.common.id.clone())
                }
                _ => None,
            })
            .unwrap(),
        _ => panic!("expected root Box"),
    };

    // Edit passive TextInputs via pointer click + Ctrl+A + InputEvent::Text
    let name_rect = find_rect(surface.document(), &mut mem, viewport, &name_node);
    let mut ev_name = click_events(name_rect);
    ev_name.push(ctrl_a());
    ev_name.push(InputEvent::Text("Enterprise".into()));
    tick += 10;
    let f1 = core.frame(
        FrameInput { now: Timestamp(tick), viewport, scale: 1.0, events: ev_name },
        Ports { state: &mut mem, ids: &mut ids },
    );
    assert_eq!(f1.diagnostics, vec![]);

    let limit_rect = find_rect(surface.document(), &mut mem, viewport, &limit_node);
    let mut ev_limit = click_events(limit_rect);
    ev_limit.push(ctrl_a());
    ev_limit.push(InputEvent::Text("12".into()));
    tick += 10;
    let f2 = core.frame(
        FrameInput { now: Timestamp(tick), viewport, scale: 1.0, events: ev_limit },
        Ports { state: &mut mem, ids: &mut ids },
    );
    assert_eq!(f2.diagnostics, vec![]);

    // Toggle & Select via Core::activate (fires __thing.draft with clear_drafts: false)
    tick += 10;
    core.activate(
        Activation { node: armed_node, kind: ActivationKind::Change(InputValue::Bool(BoolValue { value: true })) },
        Timestamp(tick),
        Ports { state: &mut mem, ids: &mut ids },
    );
    core.activate(
        Activation { node: mode_node, kind: ActivationKind::Change(InputValue::Choice(ChoiceValue { value: "warp".into() })) },
        Timestamp(tick),
        Ports { state: &mut mem, ids: &mut ids },
    );
    let f3 = core.frame(
        FrameInput { now: Timestamp(tick), viewport, scale: 1.0, events: vec![] },
        Ports { state: &mut mem, ids: &mut ids },
    );
    assert_eq!(f3.diagnostics, vec![]);
    assert_eq!(f3.outbound.len(), 2);

    // Handle the two __thing.draft invocations through ProviderSurface wire path
    let mut ctx = ShipCtx::default();
    for inv in &f3.outbound {
        assert_eq!(inv.command.as_str(), "__thing.draft");
        let (_, inv_bytes) = wire::encode_invocation(inv).unwrap();
        let (res_key, res_bytes) = surface.handle_invocation_wire(&mut ctx, &inv_bytes).unwrap();
        let decoded = wire::decode_result(&res_bytes).unwrap();
        assert!(matches!(decoded.outcome(), Outcome::Completed(c) if !c.clear_drafts));
        mem.put_raw(
            Address {
                provider: provider(),
                schema: SchemaId::new(CommandResult::SCHEMA_NAME),
                key: RecordKey::new(res_key),
            },
            res_bytes,
        );
    }

    // Now press Save!
    tick += 10;
    core.activate(
        Activation { node: save_btn_id.clone(), kind: ActivationKind::Press },
        Timestamp(tick),
        Ports { state: &mut mem, ids: &mut ids },
    );
    let f4 = core.frame(
        FrameInput { now: Timestamp(tick), viewport, scale: 1.0, events: vec![] },
        Ports { state: &mut mem, ids: &mut ids },
    );
    assert_eq!(f4.diagnostics, vec![]);
    assert_eq!(f4.outbound.len(), 1);

    let save_inv = &f4.outbound[0];
    let (_, save_inv_bytes) = wire::encode_invocation(save_inv).unwrap();
    let (save_res_key, save_res_bytes) = surface.handle_invocation_wire(&mut ctx, &save_inv_bytes).unwrap();
    let save_res = wire::decode_result(&save_res_bytes).unwrap();
    assert!(matches!(save_res.outcome(), Outcome::Completed(c) if c.clear_drafts && c.source_version == Some(ver(2))));
    assert_eq!(ctx.saves, vec![("Enterprise".into(), 12, true, ShipMode::Warp)]);

    // Publish updated ShipProfile and CommandResult -> core clears drafts and renders updated state!
    ship.name = "Enterprise".into();
    ship.crew_limit = 12;
    ship.armed = true;
    ship.mode = ShipMode::Warp;
    let (sk2, sb2) = wire::encode_state("main", &ship).unwrap();
    mem.put_state_raw(
        Address { provider: provider(), schema: SchemaId::new(ShipProfile::SCHEMA_NAME), key: RecordKey::new(sk2) },
        sb2,
        &wire::schema_members::<ShipProfile>(),
    );
    mem.put_raw(
        Address {
            provider: provider(),
            schema: SchemaId::new(CommandResult::SCHEMA_NAME),
            key: RecordKey::new(save_res_key),
        },
        save_res_bytes,
    );

    tick += 10;
    let f5 = core.frame(
        FrameInput { now: Timestamp(tick), viewport, scale: 1.0, events: vec![] },
        Ports { state: &mut mem, ids: &mut ids },
    );
    assert_eq!(f5.diagnostics, vec![]);
    // Verify title rendered updated state ("Enterprise"), confirming drafts cleared and new state bound
    assert!(f5.ir.ops.iter().any(|cmd| matches!(
        cmd,
        RenderOp::Text { run: TextRunRef::Cells { text, .. }, .. }
            if f5.ir.cell_text(*text).is_some_and(|t| t.as_str() == "Enterprise")
    )));

    // Now test Mark::Denied: type "-5" into limit_node and press Save!
    let mut ev_bad = click_events(limit_rect);
    ev_bad.push(ctrl_a());
    ev_bad.push(InputEvent::Text("-5".into()));
    tick += 10;
    core.frame(
        FrameInput { now: Timestamp(tick), viewport, scale: 1.0, events: ev_bad },
        Ports { state: &mut mem, ids: &mut ids },
    );
    tick += 10;
    core.activate(
        Activation { node: save_btn_id, kind: ActivationKind::Press },
        Timestamp(tick),
        Ports { state: &mut mem, ids: &mut ids },
    );
    let f6 = core.frame(
        FrameInput { now: Timestamp(tick), viewport, scale: 1.0, events: vec![] },
        Ports { state: &mut mem, ids: &mut ids },
    );
    assert_eq!(f6.outbound.len(), 1);

    let (_, bad_inv_bytes) = wire::encode_invocation(&f6.outbound[0]).unwrap();
    let (bad_res_key, bad_res_bytes) = surface.handle_invocation_wire(&mut ctx, &bad_inv_bytes).unwrap();
    let bad_res = wire::decode_result(&bad_res_bytes).unwrap();
    match bad_res.outcome() {
        Outcome::Denied(d) => assert_eq!(d.node.as_ref(), Some(&limit_node)),
        other => panic!("expected Denied, got {other:?}"),
    }

    mem.put_raw(
        Address {
            provider: provider(),
            schema: SchemaId::new(CommandResult::SCHEMA_NAME),
            key: RecordKey::new(bad_res_key),
        },
        bad_res_bytes,
    );
    tick += 10;
    let f7 = core.frame(
        FrameInput { now: Timestamp(tick), viewport, scale: 1.0, events: vec![] },
        Ports { state: &mut mem, ids: &mut ids },
    );
    assert_eq!(f7.diagnostics, vec![]);
    let err_color = Theme::std().color("thing.error").unwrap();
    assert!(
        f7.ir.ops.iter().any(|c| matches!(c, RenderOp::StrokeRect { fill: FillPaint::Solid(color), .. } if *color == err_color)),
        "Mark::Denied must draw an error stroke rect on the denied input node"
    );

    // Also exercise Repeat Boost button through Core::activate -> Core::frame -> handle_invocation_wire!
    let boost_decl_id = boost_cmd.unwrap().id().clone();
    let repeat_box_btn_id = find_repeat_button_id(surface.document(), &boost_decl_id, "c1");
    tick += 10;
    core.activate(
        Activation { node: repeat_box_btn_id, kind: ActivationKind::Press },
        Timestamp(tick),
        Ports { state: &mut mem, ids: &mut ids },
    );
    let f8 = core.frame(
        FrameInput { now: Timestamp(tick), viewport, scale: 1.0, events: vec![] },
        Ports { state: &mut mem, ids: &mut ids },
    );
    assert_eq!(f8.outbound.len(), 1);
    let (_, rep_inv_bytes) = wire::encode_invocation(&f8.outbound[0]).unwrap();
    let (_, rep_res_bytes) = surface.handle_invocation_wire(&mut ctx, &rep_inv_bytes).unwrap();
    assert!(matches!(wire::decode_result(&rep_res_bytes).unwrap().outcome(), Outcome::Completed(_)));
    assert_eq!(ctx.boosts, vec!["c1"]);
}

fn find_repeat_button_id(doc: &SurfaceDocument, cmd_id: &thing_contract::CommandId, item_key: &str) -> NodeId {
    let Node::Box(root) = &doc.root else { panic!("expected root Box") };
    let repeat = root
        .children
        .iter()
        .find_map(|n| match n {
            Node::Repeat(r) => Some(r),
            _ => None,
        })
        .expect("repeat node");
    let Node::Box(row) = &*repeat.template else { panic!("expected row box") };
    let btn = row
        .children
        .iter()
        .find_map(|n| match n {
            Node::Button(b) if matches!(&b.on_activate, thing_contract::CommandRef::Id(r) if &r.id == cmd_id) => {
                Some(b)
            }
            _ => None,
        })
        .expect("boost button in template");
    let prefix = thing_core::bind::Instance::scope_prefix(repeat.common.id.as_str(), item_key, false);
    NodeId::new(format!("{prefix}{}", btn.common.id.as_str()))
}

#[derive(Clone, Debug, PartialEq, ThingFields)]
struct BytesFirstSlot {
    #[cultcache(default, key = 0)]
    label: String,
    #[cultcache(bytes, key = 1)]
    tag: String,
}

impl SlotRecord for BytesFirstSlot {
    fn __slots_array() {}
}

impl Serialize for BytesFirstSlot {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut tuple = serializer.serialize_tuple(2)?;
        tuple.serialize_element(&self.label)?;
        tuple.serialize_element(&self.tag)?;
        tuple.end()
    }
}

impl<'de> Deserialize<'de> for BytesFirstSlot {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = BytesFirstSlot;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("BytesFirstSlot") }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                Ok(BytesFirstSlot {
                    label: seq.next_element()?.ok_or_else(|| de::Error::missing_field("label"))?,
                    tag: seq.next_element()?.ok_or_else(|| de::Error::missing_field("tag"))?,
                })
            }
        }
        deserializer.deserialize_tuple(2, V)
    }
}

#[derive(Clone, Debug, PartialEq, ThingFields)]
#[cultcache(schema = "test.e2e.schema_first.v1", type = "test.e2e.schema_first.v1")]
struct SchemaFirstDoc {
    #[cultcache(index = "title_idx", key = 0)]
    title: String,
    #[cultcache(key = 1)]
    active: bool,
    #[cultcache(key = 2)]
    fine: f64,
    #[cultcache(key = 3)]
    fine_32: f32,
    #[cultcache(key = 4)]
    #[thing(precision = 4)]
    fine_attr_32: f32,
    #[cultcache(key = 5)]
    #[thing(no_inspect)]
    slot: BytesFirstSlot,
}

impl Serialize for SchemaFirstDoc {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut tuple = serializer.serialize_tuple(6)?;
        tuple.serialize_element(&self.title)?;
        tuple.serialize_element(&self.active)?;
        tuple.serialize_element(&self.fine)?;
        tuple.serialize_element(&self.fine_32)?;
        tuple.serialize_element(&self.fine_attr_32)?;
        tuple.serialize_element(&self.slot)?;
        tuple.end()
    }
}

impl<'de> Deserialize<'de> for SchemaFirstDoc {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = SchemaFirstDoc;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("SchemaFirstDoc") }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                Ok(SchemaFirstDoc {
                    title: seq.next_element()?.ok_or_else(|| de::Error::missing_field("title"))?,
                    active: seq.next_element()?.ok_or_else(|| de::Error::missing_field("active"))?,
                    fine: seq.next_element()?.ok_or_else(|| de::Error::missing_field("fine"))?,
                    fine_32: seq.next_element()?.ok_or_else(|| de::Error::missing_field("fine_32"))?,
                    fine_attr_32: seq.next_element()?.ok_or_else(|| de::Error::missing_field("fine_attr_32"))?,
                    slot: seq.next_element()?.ok_or_else(|| de::Error::missing_field("slot"))?,
                })
            }
        }
        deserializer.deserialize_tuple(6, V)
    }
}

impl DatabaseEntry for SchemaFirstDoc {
    const TYPE: &'static str = "test.e2e.schema_first.v1";
    const SCHEMA_NAME: &'static str = "test.e2e.schema_first.v1";

    fn schema_members() -> Vec<SchemaCatalogMember> {
        let row = |slot, member_name: &str, type_name: &str| SchemaCatalogMember {
            slot,
            member_name: member_name.to_string(),
            type_name: type_name.to_string(),
            is_reference: false,
            is_many: false,
            target_schema_name: None,
            is_name: false,
            index_alias: None,
        };
        vec![
            row(0, "Title", "System.String"),
            row(1, "Active", "System.Boolean"),
            row(2, "Fine", "System.Double"),
            row(3, "Fine32", "System.Single"),
            row(4, "FineAttr32", "System.Single"),
            row(5, "Slot", "BytesFirstSlot"),
        ]
    }
}

#[derive(Clone, Debug, PartialEq, ThingFields)]
#[cultcache(type = "test.e2e.readonly_bool.v1", schema = "test.e2e.readonly_bool.v1")]
struct ReadonlyFlagsDoc {
    #[cultcache(key = 0)]
    #[thing(readonly)]
    title: String,
    #[cultcache(key = 1)]
    #[thing(readonly)]
    flag_true: bool,
    #[cultcache(key = 2)]
    #[thing(readonly)]
    flag_false: bool,
}

impl Serialize for ReadonlyFlagsDoc {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut tuple = serializer.serialize_tuple(3)?;
        tuple.serialize_element(&self.title)?;
        tuple.serialize_element(&self.flag_true)?;
        tuple.serialize_element(&self.flag_false)?;
        tuple.end()
    }
}

impl<'de> Deserialize<'de> for ReadonlyFlagsDoc {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ReadonlyFlagsDoc;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("ReadonlyFlagsDoc") }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                Ok(ReadonlyFlagsDoc {
                    title: seq.next_element()?.ok_or_else(|| de::Error::missing_field("title"))?,
                    flag_true: seq.next_element()?.ok_or_else(|| de::Error::missing_field("flag_true"))?,
                    flag_false: seq.next_element()?.ok_or_else(|| de::Error::missing_field("flag_false"))?,
                })
            }
        }
        deserializer.deserialize_tuple(3, V)
    }
}

impl DatabaseEntry for ReadonlyFlagsDoc {
    const TYPE: &'static str = "test.e2e.readonly_bool.v1";
    const SCHEMA_NAME: &'static str = "test.e2e.readonly_bool.v1";

    fn schema_members() -> Vec<SchemaCatalogMember> {
        let row = |slot, member_name: &str, type_name: &str| SchemaCatalogMember {
            slot,
            member_name: member_name.to_string(),
            type_name: type_name.to_string(),
            is_reference: false,
            is_many: false,
            target_schema_name: None,
            is_name: false,
            index_alias: None,
        };
        vec![
            row(0, "Title", "System.String"),
            row(1, "FlagTrue", "System.Boolean"),
            row(2, "FlagFalse", "System.Boolean"),
        ]
    }
}

fn setup_surface_in_mem(surface: &ProviderSurface<impl Sized>, mem: &mut MemState) {
    let (surf_key, surf_bytes) = surface.encode_surface().unwrap();
    mem.put_raw(
        Address { provider: provider(), schema: SchemaId::new(SurfaceDocument::SCHEMA_NAME), key: RecordKey::new(surf_key) },
        surf_bytes,
    );
}

fn has_toggle_node(node: &Node) -> bool {
    match node {
        Node::Toggle(_) => true,
        Node::Box(b) => b.children.iter().any(has_toggle_node),
        Node::Button(b) => b.content.iter().any(has_toggle_node),
        Node::Overlay(o) => o.children.iter().any(has_toggle_node),
        Node::Repeat(r) => has_toggle_node(&r.template),
        _ => false,
    }
}

#[test]
fn e2e_cultcache_attr_order_and_inspect_readonly_reject_edits() {
    let sf = StateHandle::<SchemaFirstDoc>::new("sf");
    let ro_doc = StateHandle::<ReadonlyFlagsDoc>::new("ro");
    let missing_ro_doc = StateHandle::<ReadonlyFlagsDoc>::new("missing");

    let surface = ProviderSurface::<()>::build(provider(), seg("ro_probe"), ver(1), "Readonly Probe", |ui| {
        ui.column(|ui| {
            ui.text(sf.field(SchemaFirstDoc::TITLE));
            ui.text(sf.field(SchemaFirstDoc::SLOT).field(BytesFirstSlot::LABEL));
            ui.inspect_readonly(&sf);
            ui.inspect_readonly(&sf.field(SchemaFirstDoc::SLOT));
            ui.inspect(&ro_doc, |_, _| Reply::ok());
            ui.inspect_readonly(&missing_ro_doc);
        });
    });

    assert!(
        !surface.document().commands.iter().any(|c| c.id.as_str() == "__thing.draft"),
        "inspect_readonly and readonly inspect fields must emit zero __thing.draft commands"
    );
    assert!(
        !has_toggle_node(&surface.document().root),
        "readonly bool inspect must emit zero ToggleNodes"
    );

    let mut mem = MemState::new();
    setup_surface_in_mem(&surface, &mut mem);
    let sf_val = SchemaFirstDoc {
        title: "Alpha".into(),
        active: false,
        fine: 1.5,
        fine_32: 1.5,
        fine_attr_32: 0.5678,
        slot: BytesFirstSlot { label: "SlotLabel".into(), tag: "t1".into() },
    };
    let (sk, sb) = wire::encode_state("sf", &sf_val).unwrap();
    mem.put_state_raw(
        Address { provider: provider(), schema: SchemaId::new(SchemaFirstDoc::SCHEMA_NAME), key: RecordKey::new(sk) },
        sb,
        &wire::schema_members::<SchemaFirstDoc>(),
    );
    let ro_val = ReadonlyFlagsDoc { title: "Locked".into(), flag_true: true, flag_false: false };
    let (rk, rb) = wire::encode_state("ro", &ro_val).unwrap();
    mem.put_state_raw(
        Address { provider: provider(), schema: SchemaId::new(ReadonlyFlagsDoc::SCHEMA_NAME), key: RecordKey::new(rk) },
        rb,
        &wire::schema_members::<ReadonlyFlagsDoc>(),
    );
    // Intentionally leave `missing_ro_doc` ("missing") absent from MemState.

    let viewport = (120.0, 60.0);
    let mut core = Core::new(Config::new(Metrics::Cells, "renderer.e2e"), Box::new(FixedMeasure::cells()));
    let mut ids = SeqIds::new();
    core.show(provider(), RecordKey::new(surface.surface_key()));

    let f0 = core.frame(FrameInput { now: Timestamp(10), viewport, scale: 1.0, events: vec![] }, Ports { state: &mut mem, ids: &mut ids });
    assert_eq!(f0.diagnostics, vec![]);
    let rendered_texts: Vec<&str> = f0
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::Text { run: TextRunRef::Cells { text, .. }, .. } => f0.ir.cell_text(*text).map(|t| t.as_str()),
            _ => None,
        })
        .collect();
    assert!(rendered_texts.contains(&"Alpha"));
    assert!(rendered_texts.contains(&"SlotLabel"));
    assert!(rendered_texts.contains(&"1.50"), "expected default float 1.50, got {rendered_texts:?}");
    assert!(rendered_texts.contains(&"0.5678"), "expected #[thing(precision = 4)] 0.5678, got {rendered_texts:?}");
    assert!(
        !rendered_texts.iter().any(|t| t.contains("1.5000000")),
        "default float precision must not pad trailing zeros: {rendered_texts:?}"
    );
    assert_eq!(
        rendered_texts.iter().filter(|&&t| t == "[bool]").count(),
        5,
        "active(false), ro flag_true, ro flag_false, and missing flag_true/flag_false must all render [bool]: {rendered_texts:?}"
    );
    assert!(
        !rendered_texts.contains(&"true"),
        "readonly bool must never emit literal \"true\" (especially on absent/false): {rendered_texts:?}"
    );

    // Attempt to click and type into a readonly inspect text row: must emit zero commands!
    let Node::Box(col) = &surface.document().root else { panic!("col") };
    let Node::Box(ro_insp) = &col.children[2] else { panic!("inspect_readonly box") };
    let Node::Box(ro_row_0) = &ro_insp.children[0] else { panic!("ro_row_0") };
    let Node::Text(ro_title_node) = &ro_row_0.children[1] else { panic!("expected Text readout, not TextInput") };
    let ro_rect = find_rect(surface.document(), &mut mem, viewport, &ro_title_node.common.id);
    let mut events = click_events(ro_rect);
    events.push(InputEvent::Text("_MUTATED".into()));
    events.push(InputEvent::Key { key: Key::Enter, modifiers: Modifiers::default(), repeat: false });
    let f1 = core.frame(FrameInput { now: Timestamp(20), viewport, scale: 1.0, events }, Ports { state: &mut mem, ids: &mut ids });
    assert_eq!(f1.diagnostics, vec![]);
    assert!(f1.outbound.is_empty(), "readonly inspect must accept no edits or commands");
}

#[test]
fn e2e_unedited_float_capture_and_reply_effects() {
    let sf_default = StateHandle::<SchemaFirstDoc>::new("sf_default");
    let sf_prec = StateHandle::<SchemaFirstDoc>::new("sf_prec");
    let mut default_cap_cmd = None;
    let mut prec_cap_cmd = None;
    let mut surf_cmd = None;
    let mut ext_cmd = None;
    let mut resume_cmd = None;

    #[derive(Default)]
    struct Ctx {
        default_captured: Vec<(f64, f32)>,
        prec_captured: Vec<(f64, f32)>,
        resumed: usize,
    }

    let surface = ProviderSurface::<Ctx>::build(provider(), seg("float_fx"), ver(1), "FloatAndFx", |ui| {
        ui.column(|ui| {
            let def64_h = ui.field(sf_default.field(SchemaFirstDoc::FINE));
            let def32_h = ui.field(sf_default.field(SchemaFirstDoc::FINE_32));
            default_cap_cmd = Some(ui.button_capturing("CaptureDefault", (def64_h, def32_h), |ctx, (v64, v32)| {
                ctx.default_captured.push((v64, v32));
                Reply::ok()
            }));
            let f64_h = ui.field(sf_prec.field(SchemaFirstDoc::FINE).precision(4));
            let f32_h = ui.field(sf_prec.field(SchemaFirstDoc::FINE_ATTR_32));
            prec_cap_cmd = Some(ui.button_capturing("CapturePrec", (f64_h, f32_h), |ctx, (v64, v32)| {
                ctx.prec_captured.push((v64, v32));
                Reply::ok()
            }));
            let res = ui.command("resume", |ctx| {
                ctx.resumed += 1;
                Reply::ok()
            });
            resume_cmd = Some(res.clone());
            surf_cmd = Some(ui.button("OpenSurf", |_| Reply::open_surface("thing:surface:provider.e2e.next")));
            ext_cmd = Some(ui.button("OpenExt", move |_| Reply::open_external("https://example.com/auth", &res)));
        });
    });

    let mut mem = MemState::new();
    setup_surface_in_mem(&surface, &mut mem);
    let default_val = SchemaFirstDoc {
        title: "D".into(),
        active: false,
        fine: 1.5,
        fine_32: 1.5,
        fine_attr_32: 1.5,
        slot: BytesFirstSlot { label: "L".into(), tag: "t".into() },
    };
    let (dk, db) = wire::encode_state("sf_default", &default_val).unwrap();
    mem.put_state_raw(
        Address { provider: provider(), schema: SchemaId::new(SchemaFirstDoc::SCHEMA_NAME), key: RecordKey::new(dk) },
        db,
        &wire::schema_members::<SchemaFirstDoc>(),
    );
    let prec_val = SchemaFirstDoc {
        title: "P".into(),
        active: false,
        fine: 0.1234,
        fine_32: 0.5678,
        fine_attr_32: 0.5678,
        slot: BytesFirstSlot { label: "L".into(), tag: "t".into() },
    };
    let (pk, pb) = wire::encode_state("sf_prec", &prec_val).unwrap();
    mem.put_state_raw(
        Address { provider: provider(), schema: SchemaId::new(SchemaFirstDoc::SCHEMA_NAME), key: RecordKey::new(pk) },
        pb,
        &wire::schema_members::<SchemaFirstDoc>(),
    );

    let viewport = (120.0, 60.0);
    let mut core = Core::new(Config::new(Metrics::Cells, "renderer.e2e"), Box::new(FixedMeasure::cells()));
    let mut ids = SeqIds::new();
    core.show(provider(), RecordKey::new(surface.surface_key()));
    let f0 = core.frame(FrameInput { now: Timestamp(10), viewport, scale: 1.0, events: vec![] }, Ports { state: &mut mem, ids: &mut ids });
    assert_eq!(f0.diagnostics, vec![]);
    let rendered_texts: Vec<&str> = f0
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::Text { run: TextRunRef::Cells { text, .. }, .. } => f0.ir.cell_text(*text).map(|t| t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        rendered_texts.iter().filter(|&&t| t == "1.50").count(),
        2,
        "default f64/f32 1.5 must render as \"1.50\": {rendered_texts:?}"
    );
    assert!(
        !rendered_texts.iter().any(|t| t.contains("1.5000000")),
        "default float precision must not pad trailing zeros: {rendered_texts:?}"
    );
    assert!(rendered_texts.contains(&"0.1234"), "expected .precision(4) 0.1234, got {rendered_texts:?}");
    assert!(rendered_texts.contains(&"0.5678"), "expected #[thing(precision = 4)] 0.5678, got {rendered_texts:?}");

    let Node::Box(root) = &surface.document().root else { panic!("root") };
    let find_btn = |cmd_id: &thing_contract::CommandId| -> NodeId {
        root.children
            .iter()
            .find_map(|n| match n {
                Node::Button(b) if matches!(&b.on_activate, thing_contract::CommandRef::Id(r) if &r.id == cmd_id) => {
                    Some(b.common.id.clone())
                }
                _ => None,
            })
            .unwrap()
    };

    let mut ctx = Ctx::default();
    for (ts, btn_cmd) in [(20, default_cap_cmd.unwrap()), (25, prec_cap_cmd.unwrap())] {
        core.activate(
            Activation { node: find_btn(btn_cmd.id()), kind: ActivationKind::Press },
            Timestamp(ts),
            Ports { state: &mut mem, ids: &mut ids },
        );
        let f = core.frame(FrameInput { now: Timestamp(ts), viewport, scale: 1.0, events: vec![] }, Ports { state: &mut mem, ids: &mut ids });
        assert_eq!(f.outbound.len(), 1);
        let (_, cap_inv_bytes) = wire::encode_invocation(&f.outbound[0]).unwrap();
        let (rk, cap_res_bytes) = surface.handle_invocation_wire(&mut ctx, &cap_inv_bytes).unwrap();
        assert!(matches!(wire::decode_result(&cap_res_bytes).unwrap().outcome(), Outcome::Completed(_)));
        mem.put_raw(
            Address { provider: provider(), schema: SchemaId::new(CommandResult::SCHEMA_NAME), key: RecordKey::new(rk) },
            cap_res_bytes,
        );
    }
    assert_eq!(ctx.default_captured.len(), 1);
    assert!((ctx.default_captured[0].0 - 1.5).abs() < 1e-12, "expected 1.5, got {}", ctx.default_captured[0].0);
    assert!((ctx.default_captured[0].1 - 1.5).abs() < 1e-6, "expected 1.5, got {}", ctx.default_captured[0].1);
    assert_eq!(ctx.prec_captured.len(), 1);
    assert!((ctx.prec_captured[0].0 - 0.1234).abs() < 1e-12, "expected 0.1234, got {}", ctx.prec_captured[0].0);
    assert!((ctx.prec_captured[0].1 - 0.5678).abs() < 1e-6, "expected 0.5678, got {}", ctx.prec_captured[0].1);

    // Trigger OpenSurface and OpenExternal through Core::frame -> zero MalformedResult diagnostics, real HostEffects!
    let mut all_effects = Vec::new();
    for (idx, btn_id) in [find_btn(surf_cmd.unwrap().id()), find_btn(ext_cmd.unwrap().id())].into_iter().enumerate() {
        let ts = Timestamp(30 + idx as i64 * 10);
        core.activate(Activation { node: btn_id, kind: ActivationKind::Press }, ts, Ports { state: &mut mem, ids: &mut ids });
        let f = core.frame(FrameInput { now: ts, viewport, scale: 1.0, events: vec![] }, Ports { state: &mut mem, ids: &mut ids });
        assert_eq!(f.diagnostics, vec![]);
        all_effects.extend(f.effects);
        assert_eq!(f.outbound.len(), 1);
        let (_, ib) = wire::encode_invocation(&f.outbound[0]).unwrap();
        let (rk, rb) = surface.handle_invocation_wire(&mut ctx, &ib).unwrap();
        mem.put_raw(
            Address { provider: provider(), schema: SchemaId::new(CommandResult::SCHEMA_NAME), key: RecordKey::new(rk) },
            rb,
        );
    }
    let f3 = core.frame(FrameInput { now: Timestamp(50), viewport, scale: 1.0, events: vec![] }, Ports { state: &mut mem, ids: &mut ids });
    assert_eq!(f3.diagnostics, vec![]);
    all_effects.extend(f3.effects);
    assert_eq!(all_effects.len(), 2);
    assert!(all_effects.iter().any(|e| matches!(e, thing_core::command::HostEffect::OpenSurface { key } if key == "thing:surface:provider.e2e.next")));
    assert!(all_effects.iter().any(|e| matches!(
        e,
        thing_core::command::HostEffect::OpenExternal { url, resume }
            if url == "https://example.com/auth" && &resume.command == resume_cmd.as_ref().unwrap().id()
    )));
}

#[test]
fn button_default_padding_gives_breathing_room_around_label_in_pixels() {
    let surface = ProviderSurface::<()>::build(provider(), seg("btn-pad-pixels"), ver(1), "BtnPad", |ui| {
        ui.column_styled(
            BoxStyle { align_items: thing_contract::ItemAlign::Start, ..BoxStyle::default() },
            Paint::default(),
            |ui| {
                ui.button("Hide", |_| Reply::ok());
                ui.text("Hide");
            },
        );
        ui.column_styled(
            BoxStyle {
                size: size2(thing_contract::Dimension::Px(thing_contract::Scalar { value: 240.0 }), thing_contract::Dimension::Auto),
                ..BoxStyle::default()
            },
            Paint::default(),
            |ui| {
                ui.button_with(thing_contract::authoring::ButtonOptions::new("Stretched"), (), |_, ()| Reply::ok());
            },
        );
    });

    let (surf_key, surf_bytes) = surface.encode_surface().unwrap();
    let mut mem = MemState::new();
    mem.put_raw(
        Address {
            provider: provider(),
            schema: SchemaId::new(SurfaceDocument::SCHEMA_NAME),
            key: RecordKey::new(surf_key),
        },
        surf_bytes,
    );

    let limits = Limits::default();
    let tree = resolve(surface.document(), &mem, &limits).tree.expect("resolves");
    let mut binder = Binder::new(limits);
    binder.bind(tree, &mut mem, &mut Ledger::new());
    let bound = binder.tree(&surface.document().record_key()).expect("bound");
    let layout_frame = LayoutFrame { viewport: (400.0, 200.0), scale: 1.0, metrics: Metrics::Pixels };
    let mut measure = FixedMeasure::pixels();
    let laid = layout(bound, &layout_frame, &mut measure).expect("layout");
    assert_eq!(laid.diagnostics, vec![]);

    let btn = laid.nodes.iter().find(|n| n.id.as_str().contains("btn_Hide")).expect("btn laid");
    let btn_label = laid.nodes.iter().find(|n| n.id.as_str().contains("btn_label_Hide")).expect("btn label laid");
    let bare_text = laid.nodes.iter().find(|n| n.id.as_str().contains("/text.")).expect("bare text laid");

    assert!((btn.rect.w - (bare_text.rect.w + 16.0)).abs() < 1e-6, "button width {} = label {} + 16px pad", btn.rect.w, bare_text.rect.w);
    assert!((btn.rect.h - (bare_text.rect.h + 8.0)).abs() < 1e-6, "button height {} = label {} + 8px pad", btn.rect.h, bare_text.rect.h);
    assert!(btn_label.rect.x > btn.rect.x, "left breathing room");
    assert!(btn_label.rect.x + btn_label.rect.w < btn.rect.x + btn.rect.w, "right breathing room");
    assert!(btn_label.rect.y > btn.rect.y, "top breathing room");
    assert!(btn_label.rect.y + btn_label.rect.h < btn.rect.y + btn.rect.h, "bottom breathing room");

    // Stretched button in default ItemAlign::Stretch column centers its label horizontally & vertically.
    let stretched = laid.nodes.iter().find(|n| n.id.as_str().contains("btn_Stretched")).expect("stretched btn laid");
    let stretched_label = laid.nodes.iter().find(|n| n.id.as_str().contains("btn_label_Stretched")).expect("stretched label laid");
    assert!((stretched.rect.w - 240.0).abs() < 1e-6, "stretched button fills column width");
    let left_gap = stretched_label.rect.x - stretched.rect.x;
    let right_gap = (stretched.rect.x + stretched.rect.w) - (stretched_label.rect.x + stretched_label.rect.w);
    let top_gap = stretched_label.rect.y - stretched.rect.y;
    let bottom_gap = (stretched.rect.y + stretched.rect.h) - (stretched_label.rect.y + stretched_label.rect.h);
    assert!((left_gap - right_gap).abs() <= 1.0, "horizontal centering: left={left_gap}, right={right_gap}");
    assert!((top_gap - bottom_gap).abs() <= 1.0, "vertical centering: top={top_gap}, bottom={bottom_gap}");

    // Metrics::Cells button has zero extra pixel-padding bloat (1-cell border shell: 2 cells across, 2 rows down).
    let cells_frame = LayoutFrame { viewport: (80.0, 25.0), scale: 1.0, metrics: Metrics::Cells };
    let mut cells_measure = FixedMeasure::cells();
    let laid_cells = layout(bound, &cells_frame, &mut cells_measure).expect("cells layout");
    let cells_btn = laid_cells.nodes.iter().find(|n| n.id.as_str().contains("btn_Hide")).expect("cells btn");
    let cells_btn_label = laid_cells.nodes.iter().find(|n| n.id.as_str().contains("btn_label_Hide")).expect("cells btn label");
    let cells_bare_text = laid_cells.nodes.iter().find(|n| n.id.as_str().contains("/text.")).expect("cells bare text");
    assert_eq!(cells_btn.rect.w, cells_bare_text.rect.w + 2.0, "Cells button width has only 1-cell border each side");
    assert_eq!(cells_btn.rect.h, cells_bare_text.rect.h + 2.0, "Cells button height has only 1-row border top/bottom");
    assert_eq!(cells_btn_label.rect.x, cells_btn.rect.x + 1.0);
    assert_eq!(cells_btn_label.rect.y, cells_btn.rect.y + 1.0);

    let mut core = Core::new(Config::new(Metrics::Pixels, "renderer.e2e"), Box::new(FixedMeasure::pixels()));
    let mut ids = SeqIds::new();
    core.show(provider(), RecordKey::new(surface.surface_key()));
    let frame = core.frame(
        FrameInput { now: Timestamp(1), viewport: (400.0, 200.0), scale: 1.0, events: vec![] },
        Ports { state: &mut mem, ids: &mut ids },
    );
    assert_eq!(frame.diagnostics, vec![]);
    assert!(frame.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { rect, radii, .. } if *rect == btn.rect && *radii == CornerRadii::uniform(4.0))));
    assert!(frame.ir.ops.iter().any(|op| matches!(op, RenderOp::StrokeRect { rect, radii, .. } if *rect == btn.rect && *radii == CornerRadii::uniform(4.0))));
}

#[test]
fn e2e_interactive_authoring_pointer_wheel_and_shortcut_roundtrip() {
    use thing_contract::authoring::NodeEvents;
    use thing_contract::{KeyModifiers, PathLineTo, PathMoveTo, PathOp, PointerPhase, ShortcutKey};
    use thing_core::input::WheelUnit as CoreWheelUnit;

    #[derive(Default)]
    struct InteractiveCtx {
        events: Vec<String>,
    }

    let surface = ProviderSurface::<InteractiveCtx>::build(
        provider(),
        seg("interactive-e2e"),
        ver(1),
        "Interactive E2E",
        |ui| {
            ui.shortcut(ShortcutKey::Space, KeyModifiers::NONE, false, |ctx| {
                ctx.events.push("shortcut:space".to_string());
                Reply::ok()
            });
            let ptr = ui.on_pointer("well_ptr", |ctx, ev| {
                ctx.events.push(format!("ptr:{:?}:{:.0},{:.0}", ev.phase(), ev.local_x(), ev.local_y()));
                Reply::ok()
            });
            let whl = ui.on_wheel("well_whl", |ctx, ev| {
                ctx.events.push(format!("whl:{:.1}", ev.delta_y()));
                Reply::ok()
            });
            ui.column(|ui| {
                ui.box_styled_events(
                    BoxStyle { size: size2(px(200.0), px(80.0)), ..BoxStyle::default() },
                    Paint::default(),
                    NodeEvents::both(&ptr, &whl),
                    |_| {},
                );
                ui.path_events(
                    100.0,
                    40.0,
                    vec![
                        PathOp::MoveTo(PathMoveTo { x: 0.0, y: 0.0 }),
                        PathOp::LineTo(PathLineTo { x: 100.0, y: 40.0 }),
                    ],
                    None,
                    None,
                    None,
                    None,
                    NodeEvents::pointer(&ptr),
                );
            });
        },
    );

    let (surf_key, surf_bytes) = surface.encode_surface().unwrap();
    let mut mem = MemState::new();
    mem.put_raw(
        Address {
            provider: provider(),
            schema: SchemaId::new(SurfaceDocument::SCHEMA_NAME),
            key: RecordKey::new(surf_key),
        },
        surf_bytes,
    );

    let mut core = Core::new(Config::new(Metrics::Pixels, "renderer.e2e"), Box::new(FixedMeasure::pixels()));
    let mut ids = SeqIds::new();
    core.show(provider(), RecordKey::new(surface.surface_key()));

    let f0 = core.frame(
        FrameInput { now: Timestamp(1), viewport: (400.0, 300.0), scale: 1.0, events: vec![] },
        Ports { state: &mut mem, ids: &mut ids },
    );
    assert_eq!(f0.diagnostics, vec![]);

    let f1 = core.frame(
        FrameInput {
            now: Timestamp(10),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: (50.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: (50.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::Wheel { at: (50.0, 20.0), delta: (0.0, -3.5), unit: CoreWheelUnit::Lines, modifiers: Modifiers::default() },
                InputEvent::Key { key: Key::Char(' '), modifiers: Modifiers::default(), repeat: false },
            ],
        },
        Ports { state: &mut mem, ids: &mut ids },
    );
    assert_eq!(f1.diagnostics, vec![]);
    assert_eq!(f1.outbound.len(), 4);

    let mut ctx = InteractiveCtx::default();
    for inv in &f1.outbound {
        let (_, inv_bytes) = wire::encode_invocation(inv).unwrap();
        let (_, res_bytes) = surface.handle_invocation_wire(&mut ctx, &inv_bytes).unwrap();
        let decoded = wire::decode_result(&res_bytes).unwrap();
        assert!(matches!(decoded.outcome(), Outcome::Completed(_)));
    }

    assert_eq!(
        ctx.events,
        vec![
            format!("ptr:{:?}:50,20", PointerPhase::Down),
            format!("ptr:{:?}:50,20", PointerPhase::Up),
            "whl:-3.5".to_string(),
            "shortcut:space".to_string(),
        ]
    );
}
