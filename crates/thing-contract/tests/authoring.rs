//! Unit and integration tests for `thing_contract::authoring`, `thing_contract::wire`,
//! `#[derive(ThingFields)]`, and `#[derive(ThingChoice)]`.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cultcache_rs::{CultSlots, CultTypeName, DatabaseEntry};
use thing_contract::authoring::{
    ButtonOptions, ColorToken, CommandHandle, FieldStep, NodeEvents, PointerHandle, ProviderSurface, Reply,
    StateHandle, TextToken, ThingChoice, WheelHandle, arg_bind, arg_bind_formatted, arg_bool, arg_collection,
    arg_command, arg_number, arg_slot, arg_text, auto, border_fill, border_solid, content, drop_shadow, edges,
    edges_xy, font_axis, font_feature, fr, linear_gradient, pct, px, radial_gradient, rgba, size2, solid_fill,
};
use thing_contract::{
    Anchor, AssetCatalog, AssetEntry, BoxStyle, CapturedInput, CharKey, ChoiceValue, CommandId, CommandInvocation,
    CommandRef, CommandResult, CompositionDocument, CompositionRef, Count, Effect, Format, FunctionKey, ImageFit,
    InputKind, InputValue, KeyModifiers, MemberName, MemberPath, MemberStep, Node, NodeId, NumberFormat, NumberValue,
    OptionList, Outcome, Paint, ParamDecl, ParamKind, PathLineTo, PathMoveTo, PathOp, PlotMark, PointerButton,
    PointerEventPayload, PointerPhase, ProviderId, RecordPayload, Role, SchemaId, Segment, Seq, ShortcutKey,
    SurfaceDocument, TextSource, TextValue, ThingChoice as DeriveThingChoice, ThingFields as DeriveThingFields,
    Version, WheelEventPayload, WheelUnit, wire,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, DeriveThingChoice)]
enum JobStatus {
    #[thing(wire = "pending", label = "Pending")]
    Pending,
    #[thing(wire = "active", label = "Active")]
    Active,
    InProgress,
}

#[derive(Clone, Debug, PartialEq, CultSlots, DeriveThingFields)]
struct SlotItem {
    #[cultcache(key = 0)]
    #[thing(label = "Item Key")]
    item_key: String,

    #[cultcache(key = 2)]
    #[thing(label = "Score", range = 0.0..=10.0, step = 0.5)]
    score: f64,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry, DeriveThingFields)]
#[cultcache(type = "test.authoring.doc.v1", schema = "test.authoring.doc.v1")]
struct AuthoringDoc {
    #[cultcache(key = 0)]
    #[thing(label = "Display Name", placeholder = "Name...", order = 2)]
    display_name: String,

    #[cultcache(key = 1)]
    #[thing(label = "Retry Count", order = 1)]
    retry_count: i64,

    #[cultcache(key = 2)]
    #[thing(label = "Enabled", order = 3)]
    enabled: bool,

    #[cultcache(key = 3)]
    #[thing(label = "Status", choice, order = 4)]
    status: JobStatus,

    #[cultcache(key = 4)]
    #[thing(label = "Readonly Note", readonly, order = 5)]
    readonly_note: String,

    #[cultcache(key = 5)]
    #[thing(label = "Readonly Total", readonly, order = 6)]
    readonly_total: i64,

    #[cultcache(key = 6)]
    #[thing(label = "Readonly Flag", readonly, order = 7)]
    readonly_flag: bool,

    #[cultcache(key = 7)]
    #[thing(hidden)]
    secret_field: String,

    #[cultcache(key = 8)]
    #[thing(no_inspect)]
    items: Vec<SlotItem>,

    #[cultcache(key = 9)]
    #[thing(no_inspect)]
    series: Vec<f64>,

    #[cultcache(key = 10)]
    #[thing(no_inspect)]
    nested: SlotItem,

    #[cultcache(key = 11)]
    #[thing(label = "Raw Type", multiline)]
    r#type: String,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry, DeriveThingFields)]
#[cultcache(type = "test.authoring.noinspect.v1", schema = "test.authoring.noinspect.v1")]
#[thing(no_inspect)]
struct NoInspectDoc {
    #[cultcache(key = 0)]
    opaque: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry)]
#[cultcache(type = "test.authoring.bad_type", schema = "test.authoring.bad_schema.v1")]
struct MismatchedSchemaDoc {
    #[cultcache(key = 0)]
    val: String,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry, DeriveThingFields)]
#[cultcache(type = "test.authoring.nested_item.v1", schema = "test.authoring.nested_item.v1")]
struct NestedGroup {
    #[cultcache(key = 0)]
    group_id: String,
    #[cultcache(key = 1)]
    #[thing(no_inspect)]
    children: Vec<SlotItem>,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry, DeriveThingFields)]
#[cultcache(type = "test.authoring.all_inputs.v1", schema = "test.authoring.all_inputs.v1")]
struct AllInputsDoc {
    #[cultcache(key = 0)]
    text: String,
    #[cultcache(key = 1)]
    opt_text: Option<String>,
    #[cultcache(key = 2)]
    seg: Segment,
    #[cultcache(key = 3)]
    count: Count,
    #[cultcache(key = 4)]
    ver: Version,
    #[cultcache(key = 5)]
    seq: Seq,
    #[cultcache(key = 6)]
    #[thing(range = 0.0..=10.0)]
    small_u8: u8,
    #[cultcache(key = 7)]
    float_32: f32,
    #[cultcache(key = 8)]
    #[thing(range = 0.0..=10.0)]
    float_64: f64,
    #[cultcache(key = 9)]
    timestamp_secs: i64,
    #[cultcache(key = 10)]
    #[thing(readonly)]
    ro_opt_text: Option<String>,
    #[cultcache(key = 11)]
    #[thing(readonly)]
    ro_seg: Segment,
}

fn provider() -> ProviderId {
    ProviderId::new("provider.authoring")
}

fn ver(v: i64) -> Version {
    Version::new(v).unwrap()
}

fn seg(s: &str) -> Segment {
    Segment::new(s).unwrap()
}

fn make_invocation(
    surface: &SurfaceDocument,
    version: Version,
    command: &CommandId,
    captured: Vec<CapturedInput>,
    items: Vec<String>,
) -> CommandInvocation {
    CommandInvocation {
        invocation_id: "00000000-0000-4000-8000-000000000001".to_string(),
        surface_key: surface.record_key(),
        surface_version: version,
        command: command.clone(),
        payload: RecordPayload { schema: SchemaId::new("gamecult.thing.empty.v1"), bytes: vec![0x90] },
        captured,
        client: "test.client".to_string(),
        issued_at: "2026-12-09T00:00:00Z".to_string(),
        delegation: None,
        source: NodeId::new("src"),
        items,
    }
}

fn collect_nodes(node: &Node, out: &mut Vec<Node>) {
    out.push(node.clone());
    match node {
        Node::Box(b) => {
            for c in &b.children {
                collect_nodes(c, out);
            }
        }
        Node::Button(b) => {
            for c in &b.content {
                collect_nodes(c, out);
            }
        }
        Node::Overlay(o) => {
            for c in &o.children {
                collect_nodes(c, out);
            }
        }
        Node::Repeat(r) => collect_nodes(&r.template, out),
        _ => {}
    }
}

mod authoring_tests {
    use super::*;

#[test]
fn derive_pascal_case_parity_with_cultcache() {
    let members = AuthoringDoc::schema_members();
    let expected = [
        (0, AuthoringDoc::DISPLAY_NAME.step, "DisplayName"),
        (1, AuthoringDoc::RETRY_COUNT.step, "RetryCount"),
        (2, AuthoringDoc::ENABLED.step, "Enabled"),
        (3, AuthoringDoc::STATUS.step, "Status"),
        (4, AuthoringDoc::READONLY_NOTE.step, "ReadonlyNote"),
        (5, AuthoringDoc::READONLY_TOTAL.step, "ReadonlyTotal"),
        (6, AuthoringDoc::READONLY_FLAG.step, "ReadonlyFlag"),
        (7, AuthoringDoc::SECRET_FIELD.step, "SecretField"),
        (8, AuthoringDoc::ITEMS.step, "Items"),
        (9, AuthoringDoc::SERIES.step, "Series"),
        (10, AuthoringDoc::NESTED.step, "Nested"),
        (11, AuthoringDoc::TYPE.step, "Type"),
    ];
    assert_eq!(members.len(), expected.len());
    for (idx, step, name) in expected {
        assert_eq!(members[idx].member_name, name);
        assert_eq!(step, FieldStep::Name(name));
    }

    assert_eq!(SlotItem::ITEM_KEY.step, FieldStep::Index(0));
    assert_eq!(SlotItem::SCORE.step, FieldStep::Index(2));
    assert_eq!(SlotItem::SCORE.meta.range, Some((0.0, 10.0)));
    assert_eq!(SlotItem::SCORE.meta.step, Some(0.5));
    assert_eq!(AuthoringDoc::TYPE.meta.multiline, true);
    assert_eq!(AuthoringDoc::DISPLAY_NAME.meta.placeholder, Some("Name..."));
    assert_eq!(AuthoringDoc::SECRET_FIELD.meta.hidden, true);
    assert_eq!(NoInspectDoc::OPAQUE.step, FieldStep::Name("Opaque"));

    // Chained nested CultSlots binding + meta/slug checks
    let state = StateHandle::<AuthoringDoc>::new("main");
    let display_bound = state.field(AuthoringDoc::DISPLAY_NAME);
    assert_eq!(display_bound.meta().unwrap().label, "Display Name");
    let nested_bound = state.field(AuthoringDoc::NESTED).field(SlotItem::SCORE);
    assert_eq!(nested_bound.meta().unwrap().label, "Score");
    let nested_bind = nested_bound.clone().into_bind(None);
    assert_eq!(
        nested_bind.member,
        MemberPath {
            steps: vec![
                MemberStep::Name(MemberName { name: "Nested".into() }),
                MemberStep::Index(thing_contract::MemberIndex { index: Count::new(2).unwrap() }),
            ]
        }
    );

    // Verify BoundValue::slug shapes deterministic readable NodeIds
    let slug_surface = ProviderSurface::<()>::build(provider(), seg("slug"), ver(1), "Slug", |ui| {
        ui.field(display_bound);
        ui.field(nested_bound);
    });
    let mut slug_nodes = Vec::new();
    collect_nodes(&slug_surface.document().root, &mut slug_nodes);
    assert!(slug_nodes.iter().any(|n| matches!(n, Node::TextInput(t) if t.common.id.as_str().contains("DisplayName"))));
    assert!(slug_nodes.iter().any(|n| matches!(n, Node::Slider(s) if s.common.id.as_str().contains("Nested_s2"))));
}

#[test]
fn thing_choice_roundtrip_and_catalog() {
    assert_eq!(JobStatus::cult_type_name(), "System.String");
    assert_eq!(JobStatus::ALL, &[JobStatus::Pending, JobStatus::Active, JobStatus::InProgress]);
    assert_eq!(JobStatus::Pending.as_wire(), "pending");
    assert_eq!(JobStatus::Active.as_wire(), "active");
    assert_eq!(JobStatus::InProgress.as_wire(), "in_progress");
    assert_eq!(JobStatus::InProgress.label(), "In Progress");
    assert_eq!(JobStatus::from_wire("active"), Some(JobStatus::Active));
    assert_eq!(JobStatus::from_wire("unknown"), None);

    let opts = JobStatus::options();
    assert_eq!(opts.len(), 3);
    assert_eq!(opts[2].value, "in_progress");
    assert_eq!(opts[2].label, "In Progress");

    let encoded = rmp_serde::to_vec(&JobStatus::InProgress).unwrap();
    let decoded: JobStatus = rmp_serde::from_slice(&encoded).unwrap();
    assert_eq!(decoded, JobStatus::InProgress);
    let wire_str: String = rmp_serde::from_slice(&encoded).unwrap();
    assert_eq!(wire_str, "in_progress");
    assert!(rmp_serde::from_slice::<JobStatus>(&rmp_serde::to_vec("bogus").unwrap()).is_err());

    let members = wire::schema_members::<AuthoringDoc>();
    let status_member = members.iter().find(|m| m.member_name == "Status").unwrap();
    assert_eq!(status_member.type_name, "System.String");
}

#[test]
fn stale_version_and_wrong_key_rejected_before_dispatch() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = Arc::clone(&calls);
    let mut btn_cmd = None;
    let surface = ProviderSurface::<()>::build(provider(), seg("main"), ver(2), "Versioned", |ui| {
        btn_cmd = Some(ui.button("Run", move |_ctx| {
            calls_ref.fetch_add(1, Ordering::SeqCst);
            Reply::ok()
        }));
    });
    let cmd = btn_cmd.unwrap().id().clone();

    // Stale version (1 != 2)
    let stale_inv = make_invocation(surface.document(), ver(1), &cmd, vec![], vec![]);
    let (_, stale_bytes) = wire::encode_invocation(&stale_inv).unwrap();
    let (_, res_bytes) = surface.handle_wire(&stale_bytes).unwrap();
    let res = wire::decode_result(&res_bytes).unwrap();
    assert!(matches!(res.outcome(), Outcome::Failed(_)));
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // Future version (3 != 2)
    let future_inv = make_invocation(surface.document(), ver(3), &cmd, vec![], vec![]);
    let future_res = surface.handle(&future_inv);
    assert!(matches!(future_res.outcome(), Outcome::Failed(_)));
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // Wrong surface_key
    let mut wrong_key_inv = make_invocation(surface.document(), ver(2), &cmd, vec![], vec![]);
    wrong_key_inv.surface_key = "thing:surface:other.main".into();
    assert!(matches!(surface.handle(&wrong_key_inv).outcome(), Outcome::Failed(_)));
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // Unknown command
    let unknown_inv = make_invocation(surface.document(), ver(2), &CommandId::new("nope"), vec![], vec![]);
    assert!(matches!(surface.handle(&unknown_inv).outcome(), Outcome::Failed(_)));
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // Valid version succeeds
    let ok_inv = make_invocation(surface.document(), ver(2), &cmd, vec![], vec![]);
    let (_, ok_bytes) = wire::encode_invocation(&ok_inv).unwrap();
    let (_, ok_res_bytes) = surface.handle_wire(&ok_bytes).unwrap();
    let ok_res = wire::decode_result(&ok_res_bytes).unwrap();
    assert!(matches!(ok_res.outcome(), Outcome::Completed(_)));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn lazy_draft_command_and_labeled_control_ids() {
    // No passive fields -> no __thing.draft command
    let no_passive = ProviderSurface::<()>::build(provider(), seg("readonly"), ver(1), "RO", |ui| {
        ui.text("Static");
        ui.button("Ping", |_| Reply::ok());
    });
    assert!(!no_passive.document().commands.iter().any(|c| c.id.as_str() == "__thing.draft"));

    // Multiple passive fields -> exactly one __thing.draft command
    let state = StateHandle::<AuthoringDoc>::new("main");
    let mut submit_cmd = None;
    let mut name_handle = None;
    let mut retry_handle = None;
    let mut status_handle = None;
    let mut flag_handle = None;

    let surface = ProviderSurface::<()>::build(provider(), seg("form"), ver(1), "Form", |ui| {
        let h_name = ui.field_labeled(state.field(AuthoringDoc::DISPLAY_NAME));
        let h_retry = ui.field_with_label("Retries", state.field(AuthoringDoc::RETRY_COUNT));
        let h_status = ui.select_as::<JobStatus>(state.field(AuthoringDoc::DISPLAY_NAME));
        let h_flag = ui.field(state.field(AuthoringDoc::ENABLED));

        name_handle = Some(h_name);
        retry_handle = Some(h_retry);
        status_handle = Some(h_status);
        flag_handle = Some(h_flag);

        // InputHandle is Copy: reuse h_name across two buttons
        ui.button_capturing("Preview", h_name, move |_, name| {
            if name.is_empty() { Reply::deny_node(h_name, "empty") } else { Reply::ok() }
        });
        submit_cmd = Some(ui.button_capturing(
            "Submit",
            (h_name, h_status, h_flag, h_retry),
            |_, (_n, _s, _f, _r)| Reply::ok(),
        ));
    });

    let draft_decls: Vec<_> =
        surface.document().commands.iter().filter(|c| c.id.as_str() == "__thing.draft").collect();
    assert_eq!(draft_decls.len(), 1);

    // Invoking __thing.draft returns Completed with clear_drafts = false
    let draft_inv = make_invocation(surface.document(), ver(1), &CommandId::new("__thing.draft"), vec![], vec![]);
    let draft_res = surface.handle(&draft_inv);
    assert_eq!(
        draft_res.outcome(),
        &Outcome::Completed(thing_contract::CompletedOutcome {
            source_version: None,
            clear_drafts: false,
            effect: None,
        })
    );

    // Verify InputHandle targeted the actual control NodeIds (not wrapper BoxNodes) and zero duplicate NodeIds
    let mut all_nodes = Vec::new();
    collect_nodes(&surface.document().root, &mut all_nodes);
    let mut seen_ids = HashSet::new();
    for node in &all_nodes {
        let id = match node {
            Node::Box(n) => &n.common.id,
            Node::Text(n) => &n.common.id,
            Node::Button(n) => &n.common.id,
            Node::Toggle(n) => &n.common.id,
            Node::Slider(n) => &n.common.id,
            Node::TextInput(n) => &n.common.id,
            Node::Select(n) => &n.common.id,
            Node::Repeat(n) => &n.common.id,
            Node::Overlay(n) => &n.common.id,
            Node::Image(n) => &n.common.id,
            Node::Plot(n) => &n.common.id,
            Node::Embed(n) => &n.common.id,
            Node::Use(n) => &n.common.id,
            Node::Path(n) => &n.common.id,
            Node::Slot(_) => continue,
        };
        assert!(seen_ids.insert(id.clone()), "duplicate node id {}", id.as_str());
    }

    // Verify field_labeled / field_with_label BoxStyle (direction: Row, gap: 8x0) and InputHandle target
    let Node::Box(root_form) = &surface.document().root else { panic!("expected root Box") };
    for row_idx in [0usize, 1usize] {
        let Node::Box(row_box) = &root_form.children[row_idx] else { panic!("expected field_row Box") };
        assert_eq!(row_box.style.direction, thing_contract::Direction::Row);
        assert_eq!(row_box.style.gap, size2(px(8.0), px(0.0)));
    }

    let submit_decl =
        surface.document().commands.iter().find(|c| &c.id == submit_cmd.as_ref().unwrap().id()).unwrap();
    assert_eq!(submit_decl.captures.len(), 4);
    for cap_id in &submit_decl.captures {
        let node = all_nodes.iter().find(|n| match n {
            Node::TextInput(t) => &t.common.id == cap_id,
            Node::Select(s) => &s.common.id == cap_id,
            Node::Toggle(t) => &t.common.id == cap_id,
            _ => false,
        });
        assert!(node.is_some(), "capture {} must be an input node, not a Box", cap_id.as_str());
    }

    // Numeric TextInput initial bind carries Format::Number(0, false, None)
    let retry_node_id = &submit_decl.captures[3];
    let retry_node = all_nodes
        .iter()
        .find_map(|n| match n {
            Node::TextInput(t) if &t.common.id == retry_node_id => Some(t),
            _ => None,
        })
        .unwrap();
    assert_eq!(retry_node.input_kind, InputKind::Number);
    match &retry_node.initial {
        TextSource::Bound(bind) => {
            assert_eq!(bind.format, Some(Format::Number(NumberFormat::fixed(0))));
        }
        other => panic!("expected Bound initial, got {other:?}"),
    }
}

#[test]
fn capture_tuple_variants_and_domain_denials() {
    let state = StateHandle::<AllInputsDoc>::new("doc");
    let mut cmd_1 = None;
    let mut cmd_2 = None;
    let mut cmd_3 = None;
    let mut cmd_4 = None;
    let mut cmd_choice = None;
    let mut h_seg = None;
    let mut h_cnt = None;
    let mut h_u8 = None;
    let mut h_f32 = None;

    let surface = ProviderSurface::<Vec<String>>::build(provider(), seg("caps"), ver(1), "Caps", |ui| {
        let text_h = ui.field(state.field(AllInputsDoc::TEXT));
        let seg_h = ui.field(state.field(AllInputsDoc::SEG));
        let cnt_h = ui.field(state.field(AllInputsDoc::COUNT));
        let u8_h = ui.field(state.field(AllInputsDoc::SMALL_U8));
        let f32_h = ui.field(state.field(AllInputsDoc::FLOAT_32));
        let opt_h = ui.field(state.field(AllInputsDoc::OPT_TEXT));
        let seq_h = ui.field(state.field(AllInputsDoc::SEQ));
        let ver_h = ui.field(state.field(AllInputsDoc::VER));
        let f64_h = ui.field(state.field(AllInputsDoc::FLOAT_64));

        h_seg = Some(seg_h);
        h_cnt = Some(cnt_h);
        h_u8 = Some(u8_h);
        h_f32 = Some(f32_h);

        cmd_choice = Some(ui.button_capturing("ChoiceText", (text_h,), |ctx, (t,)| {
            ctx.push(format!("choice:{t}"));
            Reply::ok()
        }));
        cmd_1 = Some(ui.button_capturing("One", (seg_h,), |ctx, (s,)| {
            ctx.push(format!("1:{}", s.as_str()));
            Reply::ok()
        }));
        cmd_2 = Some(ui.button_capturing("Two", (cnt_h, ver_h), |ctx, (c, v)| {
            ctx.push(format!("2:{}:{}", c.get(), v.get()));
            Reply::ok()
        }));
        cmd_3 = Some(ui.button_capturing("Three", (seq_h, u8_h, opt_h), |ctx, (sq, b, o)| {
            ctx.push(format!("3:{}:{b}:{o:?}", sq.get()));
            Reply::ok()
        }));
        cmd_4 = Some(ui.button_capturing("Four", (seg_h, cnt_h, f32_h, f64_h), |ctx, (s, c, x, y)| {
            ctx.push(format!("4:{}:{}:{x}:{y}", s.as_str(), c.get()));
            Reply::completed(ver(5)).keep_drafts()
        }));
        ui.inspect_readonly(&state);
    });

    let Node::Box(caps_root) = &surface.document().root else { panic!("expected root Box") };
    assert!(matches!(&caps_root.children[3], Node::Slider(s) if s.step == 1.0));
    assert!(matches!(&caps_root.children[8], Node::Slider(s) if s.step == 0.1));
    let Node::Box(insp_all) = caps_root.children.last().unwrap() else { panic!("expected inspect Box") };
    let insp_labels: Vec<&str> = insp_all
        .children
        .iter()
        .map(|row| match row {
            Node::Box(b) => match &b.children[0] {
                Node::Text(t) => match &t.content {
                    TextSource::Literal(l) => l.value.as_str(),
                    _ => panic!("expected literal label"),
                },
                _ => panic!("expected label Text"),
            },
            _ => panic!("expected row Box"),
        })
        .collect();
    assert_eq!(
        insp_labels,
        vec![
            "Text",
            "Opt Text",
            "Seg",
            "Count",
            "Ver",
            "Seq",
            "Small U8",
            "Float 32",
            "Float 64",
            "Timestamp Secs",
            "Ro Opt Text",
            "Ro Seg",
        ]
    );

    let decl = |h: &Option<thing_contract::authoring::CommandHandle>| {
        let id = h.as_ref().unwrap().id();
        surface.document().commands.iter().find(|c| &c.id == id).unwrap().clone()
    };

    let d_choice = decl(&cmd_choice);
    let d1 = decl(&cmd_1);
    let d2 = decl(&cmd_2);
    let d3 = decl(&cmd_3);
    let d4 = decl(&cmd_4);

    let mut ctx = Vec::new();
    let inv_choice = make_invocation(
        surface.document(),
        ver(1),
        &d_choice.id,
        vec![CapturedInput {
            node: d_choice.captures[0].clone(),
            value: InputValue::Choice(ChoiceValue { value: "picked".into() }),
        }],
        vec![],
    );
    assert!(matches!(surface.handle_invocation(&mut ctx, &inv_choice).outcome(), Outcome::Completed(_)));
    assert_eq!(ctx.pop().unwrap(), "choice:picked");
    // 1-tuple ok
    let inv1 = make_invocation(
        surface.document(),
        ver(1),
        &d1.id,
        vec![CapturedInput { node: d1.captures[0].clone(), value: InputValue::Text(TextValue { value: "main".into() }) }],
        vec![],
    );
    assert!(matches!(surface.handle_invocation(&mut ctx, &inv1).outcome(), Outcome::Completed(_)));
    assert_eq!(ctx, vec!["1:main"]);

    // 1-tuple invalid Segment ("a.b") -> Denied on node without calling closure
    let inv1_bad = make_invocation(
        surface.document(),
        ver(1),
        &d1.id,
        vec![CapturedInput { node: d1.captures[0].clone(), value: InputValue::Text(TextValue { value: "a.b".into() }) }],
        vec![],
    );
    match surface.handle_invocation(&mut ctx, &inv1_bad).outcome() {
        Outcome::Denied(d) => assert_eq!(d.node.as_ref(), Some(&d1.captures[0])),
        other => panic!("expected Denied, got {other:?}"),
    }
    assert_eq!(ctx.len(), 1);

    // 2-tuple ok & negative Count denied
    let inv2 = make_invocation(
        surface.document(),
        ver(1),
        &d2.id,
        vec![
            CapturedInput { node: d2.captures[0].clone(), value: InputValue::Number(NumberValue { value: 7.0 }) },
            CapturedInput { node: d2.captures[1].clone(), value: InputValue::Number(NumberValue { value: 2.0 }) },
        ],
        vec![],
    );
    assert!(matches!(surface.handle_invocation(&mut ctx, &inv2).outcome(), Outcome::Completed(_)));
    assert_eq!(ctx.last().unwrap(), "2:7:2");

    let inv2_bad = make_invocation(
        surface.document(),
        ver(1),
        &d2.id,
        vec![
            CapturedInput { node: d2.captures[0].clone(), value: InputValue::Number(NumberValue { value: -1.0 }) },
            CapturedInput { node: d2.captures[1].clone(), value: InputValue::Number(NumberValue { value: 2.0 }) },
        ],
        vec![],
    );
    match surface.handle_invocation(&mut ctx, &inv2_bad).outcome() {
        Outcome::Denied(d) => assert_eq!(d.node.as_ref(), Some(&d2.captures[0])),
        other => panic!("expected Denied, got {other:?}"),
    }

    // 3-tuple ok (empty Option<String> -> None) & u8 overflow denied
    let inv3 = make_invocation(
        surface.document(),
        ver(1),
        &d3.id,
        vec![
            CapturedInput { node: d3.captures[0].clone(), value: InputValue::Number(NumberValue { value: 3.0 }) },
            CapturedInput { node: d3.captures[1].clone(), value: InputValue::Number(NumberValue { value: 42.0 }) },
            CapturedInput { node: d3.captures[2].clone(), value: InputValue::Text(TextValue { value: "".into() }) },
        ],
        vec![],
    );
    assert!(matches!(surface.handle_invocation(&mut ctx, &inv3).outcome(), Outcome::Completed(_)));
    assert_eq!(ctx.last().unwrap(), "3:3:42:None");

    let inv3_some = make_invocation(
        surface.document(),
        ver(1),
        &d3.id,
        vec![
            CapturedInput { node: d3.captures[0].clone(), value: InputValue::Number(NumberValue { value: 3.0 }) },
            CapturedInput { node: d3.captures[1].clone(), value: InputValue::Number(NumberValue { value: 42.0 }) },
            CapturedInput { node: d3.captures[2].clone(), value: InputValue::Text(TextValue { value: "hello".into() }) },
        ],
        vec![],
    );
    assert!(matches!(surface.handle_invocation(&mut ctx, &inv3_some).outcome(), Outcome::Completed(_)));
    assert_eq!(ctx.last().unwrap(), "3:3:42:Some(\"hello\")");

    let inv3_bad = make_invocation(
        surface.document(),
        ver(1),
        &d3.id,
        vec![
            CapturedInput { node: d3.captures[0].clone(), value: InputValue::Number(NumberValue { value: 3.0 }) },
            CapturedInput { node: d3.captures[1].clone(), value: InputValue::Number(NumberValue { value: 300.0 }) },
            CapturedInput { node: d3.captures[2].clone(), value: InputValue::Text(TextValue { value: "x".into() }) },
        ],
        vec![],
    );
    assert!(matches!(surface.handle_invocation(&mut ctx, &inv3_bad).outcome(), Outcome::Denied(_)));

    // 4-tuple ok & non-finite f32 denied
    let inv4 = make_invocation(
        surface.document(),
        ver(1),
        &d4.id,
        vec![
            CapturedInput { node: d4.captures[0].clone(), value: InputValue::Text(TextValue { value: "ok".into() }) },
            CapturedInput { node: d4.captures[1].clone(), value: InputValue::Number(NumberValue { value: 4.0 }) },
            CapturedInput { node: d4.captures[2].clone(), value: InputValue::Number(NumberValue { value: 1.5 }) },
            CapturedInput { node: d4.captures[3].clone(), value: InputValue::Number(NumberValue { value: 2.25 }) },
        ],
        vec![],
    );
    match surface.handle_invocation(&mut ctx, &inv4).outcome() {
        Outcome::Completed(c) => {
            assert_eq!(c.source_version, Some(ver(5)));
            assert!(!c.clear_drafts);
        }
        other => panic!("expected Completed, got {other:?}"),
    }

    let inv4_text = make_invocation(
        surface.document(),
        ver(1),
        &d4.id,
        vec![
            CapturedInput { node: d4.captures[0].clone(), value: InputValue::Text(TextValue { value: "ok".into() }) },
            CapturedInput { node: d4.captures[1].clone(), value: InputValue::Number(NumberValue { value: 4.0 }) },
            CapturedInput { node: d4.captures[2].clone(), value: InputValue::Text(TextValue { value: " 1.5 ".into() }) },
            CapturedInput { node: d4.captures[3].clone(), value: InputValue::Text(TextValue { value: "2.25".into() }) },
        ],
        vec![],
    );
    assert!(matches!(surface.handle_invocation(&mut ctx, &inv4_text).outcome(), Outcome::Completed(_)));
    assert_eq!(ctx.last().unwrap(), "4:ok:4:1.5:2.25");

    let inv4_nan = make_invocation(
        surface.document(),
        ver(1),
        &d4.id,
        vec![
            CapturedInput { node: d4.captures[0].clone(), value: InputValue::Text(TextValue { value: "ok".into() }) },
            CapturedInput { node: d4.captures[1].clone(), value: InputValue::Number(NumberValue { value: 4.0 }) },
            CapturedInput { node: d4.captures[2].clone(), value: InputValue::Number(NumberValue { value: f64::NAN }) },
            CapturedInput { node: d4.captures[3].clone(), value: InputValue::Number(NumberValue { value: 2.25 }) },
        ],
        vec![],
    );
    assert!(matches!(surface.handle_invocation(&mut ctx, &inv4_nan).outcome(), Outcome::Denied(_)));

    let _ = (h_seg, h_cnt, h_u8, h_f32);
}

#[test]
fn repeat_key_and_nested_repeat_scope_unpacking() {
    let items_col = StateHandle::<AuthoringDoc>::new("main").collection(AuthoringDoc::ITEMS);
    let groups_col = StateHandle::<NestedGroup>::records();
    let mut one_btn = None;
    let mut one_change = None;
    let mut nested_btn = None;
    let mut nested_modal_cmd = None;

    let surface = ProviderSurface::<Vec<String>>::build(provider(), seg("rep"), ver(1), "Rep", |ui| {
        // 1-node Repeat unwrapping
        ui.repeat(&items_col, SlotItem::ITEM_KEY, |ui, item| {
            one_btn = Some(ui.button("Select", |ctx, key| {
                ctx.push(format!("one:{key}"));
                Reply::ok()
            }));
            let _ = item;
        });

        // Multi-node Repeat wraps in Role::ListItem BoxNode + RepeatOneScope handlers
        ui.repeat(items_col, SlotItem::ITEM_KEY, |ui, item| {
            ui.text(item.field(SlotItem::ITEM_KEY));
            let h_key = ui.field(item.field(SlotItem::ITEM_KEY));
            ui.button_capturing("SaveItem", h_key, |ctx, key, new_key| {
                ctx.push(format!("save_item:{key}:{new_key}"));
                Reply::ok()
            });
            ui.inspect(&item, |ctx, key, edit| {
                ctx.push(format!("inspect_one:{key}:{edit:?}"));
                Reply::ok()
            });
            ui.modal(
                |ctx, key| {
                    ctx.push(format!("modal_one:{key}"));
                    Reply::ok()
                },
                |ui| ui.text("OneModal"),
            );
            ui.field_on_change(item.field(SlotItem::SCORE), |ctx, key, val| {
                ctx.push(format!("score:{key}:{val}"));
                Reply::ok()
            });
            one_change = Some(ui.field_on_change(item.field(SlotItem::ITEM_KEY), |ctx, key, val| {
                ctx.push(format!("rename:{key}:{val}"));
                Reply::ok()
            }));
        });

        // Nested Repeat -> RepeatManyScope (&[String])
        ui.repeat(groups_col, NestedGroup::GROUP_ID, |ui, group| {
            ui.repeat(group.collection(NestedGroup::CHILDREN), SlotItem::ITEM_KEY, |ui, child| {
                ui.text(child.field(SlotItem::ITEM_KEY));
                let h_score = ui.field(child.field(SlotItem::SCORE));
                nested_btn = Some(ui.button("Act", |ctx, keys| {
                    ctx.push(format!("many:{}", keys.join("/")));
                    Reply::ok()
                }));
                ui.button_capturing("SaveChild", h_score, |ctx, keys, val| {
                    ctx.push(format!("many_cap:{}:{val}", keys.join("/")));
                    Reply::ok()
                });
                ui.field_on_change(child.field(SlotItem::ITEM_KEY), |ctx, keys, val| {
                    ctx.push(format!("many_chg:{}:{val}", keys.join("/")));
                    Reply::ok()
                });
                ui.inspect(&child, |ctx, keys, edit| {
                    ctx.push(format!("many_insp:{}:{edit:?}", keys.join("/")));
                    Reply::ok()
                });
                ui.command("many_cmd", |ctx, keys| {
                    ctx.push(format!("many_cmd:{}", keys.join("/")));
                    Reply::ok()
                });
                ui.modal(
                    |ctx, keys| {
                        ctx.push(format!("modal:{}", keys.join("/")));
                        Reply::ok()
                    },
                    |ui| ui.text("Inside"),
                );
            });
            nested_modal_cmd = Some(ui.command("item_resume", |ctx, key| {
                ctx.push(format!("resume:{key}"));
                Reply::ok()
            }));
        });
    });

    // Check 1-node unwrap vs multi-node ListItem wrap
    let Node::Box(root) = &surface.document().root else { panic!("expected root Box") };
    let Node::Repeat(r1) = &root.children[0] else { panic!("expected Repeat 1") };
    assert!(matches!(&*r1.template, Node::Button(_)), "1-node repeat must unwrap directly");
    let Node::Repeat(r2) = &root.children[1] else { panic!("expected Repeat 2") };
    match &*r2.template {
        Node::Box(b) => assert_eq!(b.role, Role::ListItem),
        other => panic!("multi-node repeat must wrap in ListItem Box, got {other:?}"),
    }

    let mut ctx = Vec::new();
    let inv_one = make_invocation(
        surface.document(),
        ver(1),
        one_btn.as_ref().unwrap().id(),
        vec![],
        vec!["row_a".into()],
    );
    assert!(matches!(surface.handle_invocation(&mut ctx, &inv_one).outcome(), Outcome::Completed(_)));
    assert_eq!(ctx.last().unwrap(), "one:row_a");

    // Wrong item key count in RepeatOneScope fails cleanly without invoking closure
    let inv_bad_items = make_invocation(surface.document(), ver(1), one_btn.as_ref().unwrap().id(), vec![], vec![]);
    assert!(matches!(surface.handle_invocation(&mut ctx, &inv_bad_items).outcome(), Outcome::Failed(_)));
    let inv_bad_cmd = make_invocation(
        surface.document(),
        ver(1),
        nested_modal_cmd.as_ref().unwrap().id(),
        vec![],
        vec!["a".into(), "b".into()],
    );
    assert!(matches!(surface.handle_invocation(&mut ctx, &inv_bad_cmd).outcome(), Outcome::Failed(_)));
    let one_change_cmd = match &*r2.template {
        Node::Box(b) => match b.children.last() {
            Some(Node::TextInput(ti)) => match &ti.submit {
                CommandRef::Id(cid) => cid.id.clone(),
                other => panic!("expected CommandRef::Id on field_on_change, got {other:?}"),
            },
            other => panic!("expected TextInput as last child, got {other:?}"),
        },
        other => panic!("expected ListItem Box, got {other:?}"),
    };
    let inv_bad_chg = make_invocation(surface.document(), ver(1), &one_change_cmd, vec![], vec![]);
    assert!(matches!(surface.handle_invocation(&mut ctx, &inv_bad_chg).outcome(), Outcome::Failed(_)));
    // Missing captured input on RepeatOneScope::field_on_change yields Denied(node: Some(..))
    let inv_missing_chg = make_invocation(surface.document(), ver(1), &one_change_cmd, vec![], vec!["r1".into()]);
    assert!(matches!(
        surface.handle_invocation(&mut ctx, &inv_missing_chg).outcome(),
        Outcome::Denied(d) if d.node.is_some()
    ));

    let inv_many = make_invocation(
        surface.document(),
        ver(1),
        nested_btn.as_ref().unwrap().id(),
        vec![],
        vec!["grp_1".into(), "child_2".into()],
    );
    assert!(matches!(surface.handle_invocation(&mut ctx, &inv_many).outcome(), Outcome::Completed(_)));
    assert_eq!(ctx.last().unwrap(), "many:grp_1/child_2");

    let inv_resume = make_invocation(
        surface.document(),
        ver(1),
        nested_modal_cmd.as_ref().unwrap().id(),
        vec![],
        vec!["grp_1".into()],
    );
    assert!(matches!(surface.handle_invocation(&mut ctx, &inv_resume).outcome(), Outcome::Completed(_)));
    assert_eq!(ctx.last().unwrap(), "resume:grp_1");

    // Dispatch all RepeatOneScope and RepeatManyScope commands declared on the surface.
    // Commands declared between nested_btn ("Act") and nested_modal_cmd ("item_resume") belong to RepeatManyScope.
    let act_id = nested_btn.as_ref().unwrap().id().clone();
    let resume_id = nested_modal_cmd.as_ref().unwrap().id().clone();
    let mut in_many = false;
    for decl in &surface.document().commands {
        if decl.id.as_str() == "__thing.draft" {
            continue;
        }
        if decl.id == act_id {
            in_many = true;
        } else if decl.id == resume_id {
            in_many = false;
        }
        let items = if in_many {
            vec!["g1".into(), "c1".into()]
        } else {
            vec!["r1".into()]
        };
        let captured = decl
            .captures
            .iter()
            .map(|n| CapturedInput {
                node: n.clone(),
                value: if n.as_str().contains("s2") || n.as_str().contains("score") {
                    InputValue::Number(NumberValue { value: 3.5 })
                } else {
                    InputValue::Text(TextValue { value: "v".into() })
                },
            })
            .collect();
        let inv = make_invocation(surface.document(), ver(1), &decl.id, captured, items);
        let res = surface.handle_invocation(&mut ctx, &inv);
        assert!(matches!(res.outcome(), Outcome::Completed(_)), "command {} failed: {:?}", decl.id.as_str(), res.outcome());
    }
    assert!(ctx.iter().any(|s| s.starts_with("save_item:r1:v")));
    assert!(ctx.iter().any(|s| s.starts_with("inspect_one:r1:")));
    assert!(ctx.iter().any(|s| s.starts_with("modal_one:r1")));
    assert!(ctx.iter().any(|s| s.starts_with("rename:r1:v")));
    assert!(ctx.iter().any(|s| s.starts_with("many_cap:g1/c1:3.5")));
    assert!(ctx.iter().any(|s| s.starts_with("many_chg:g1/c1:v")));
    assert!(ctx.iter().any(|s| s.starts_with("many_insp:g1/c1:")));
    assert!(ctx.iter().any(|s| s.starts_with("many_cmd:g1/c1")));
    assert!(ctx.iter().any(|s| s.starts_with("modal:g1/c1")));
    assert!(one_change.is_some());
}

#[test]
fn inspect_ordering_metadata_and_edits() {
    let state = StateHandle::<AuthoringDoc>::new("main");
    let nested = state.field(AuthoringDoc::NESTED);
    let surface = ProviderSurface::<Vec<AuthoringDocEdit>>::build(provider(), seg("insp"), ver(1), "Inspect", |ui| {
        ui.inspect(&state, |ctx, edit| {
            ctx.push(edit);
            Reply::ok()
        });
        ui.inspect_readonly(&nested);
        let nested_ref = &nested;
        ui.inspect_readonly(&nested_ref);
    });

    // Find the first inspect Box and verify order: retry_count (order 1), display_name (order 2),
    // enabled (order 3), status (order 4), readonly_note (order 5), readonly_total (order 6),
    // readonly_flag (order 7), r#type (default order 11). secret_field & no_inspect fields excluded!
    let Node::Box(root) = &surface.document().root else { panic!("expected root Box") };
    let Node::Box(insp) = &root.children[0] else { panic!("expected inspect Box") };
    assert_eq!(insp.style.gap, size2(px(0.0), px(4.0)));
    assert_eq!(insp.children.len(), 8);
    let Node::Box(ro_insp) = &root.children[1] else { panic!("expected readonly inspect Box") };
    assert_eq!(ro_insp.style.gap, size2(px(0.0), px(4.0)));
    assert_eq!(ro_insp.children.len(), 2);
    let Node::Box(ro_row_0) = &ro_insp.children[0] else { panic!("expected ro_row_0 Box") };
    assert_eq!(ro_row_0.style.direction, thing_contract::Direction::Row);
    assert_eq!(ro_row_0.style.gap, size2(px(8.0), px(0.0)));
    assert!(matches!(
        &ro_row_0.children[1],
        Node::Text(t) if matches!(
            &t.content,
            TextSource::Bound(b) if b.member.steps.len() == 2
                && matches!(&b.member.steps[0], MemberStep::Name(n) if n.name == "Nested")
        )
    ));
    let Node::Box(ro_row_1) = &ro_insp.children[1] else { panic!("expected ro_row_1 Box") };
    assert!(matches!(
        &ro_row_1.children[1],
        Node::Text(t) if matches!(
            &t.content,
            TextSource::Bound(b) if b.member.steps.len() == 2
                && b.format == Some(Format::Number(NumberFormat::fixed(2)))
        )
    ));
    let Node::Box(ro_insp_val) = &root.children[2] else { panic!("expected ref readonly inspect Box") };
    let Node::Box(ro_val_0) = &ro_insp_val.children[0] else { panic!("expected ro_val_0 Box") };
    assert!(matches!(
        &ro_val_0.children[1],
        Node::Text(t) if matches!(
            &t.content,
            TextSource::Bound(b) if b.member.steps.len() == 2
                && matches!(&b.member.steps[0], MemberStep::Name(n) if n.name == "Nested")
        )
    ));
    assert!(
        !surface.document().commands.iter().any(|c| c.id.as_str() == "__thing.draft"),
        "inspect and inspect_readonly must not register __thing.draft"
    );
    let Node::Box(ro_note_row) = &insp.children[4] else { panic!("expected Readonly Note row Box") };
    assert_eq!(ro_note_row.style.direction, thing_contract::Direction::Row);
    assert_eq!(ro_note_row.style.gap, size2(px(8.0), px(0.0)));
    assert!(matches!(
        &ro_note_row.children[1],
        Node::Text(t) if t.style_token == "body" && t.wrap && t.selectable && t.max_lines.is_none()
    ));
    let Node::Box(ro_flag_row) = &insp.children[6] else { panic!("expected Readonly Flag row Box") };
    assert!(matches!(
        &ro_flag_row.children[1],
        Node::Text(t) if t.content == TextSource::Literal(thing_contract::TextLiteral { value: "[bool]".into() })
            && t.style_token == TextToken::Placeholder.as_str()
            && t.common.visible == thing_contract::BoolSource::Literal(thing_contract::BoolLiteral { value: true })
    ));

    let labels: Vec<&str> = insp
        .children
        .iter()
        .map(|row| match row {
            Node::Box(b) => match &b.children[0] {
                Node::Text(t) => match &t.content {
                    TextSource::Literal(l) => l.value.as_str(),
                    _ => panic!("expected literal label"),
                },
                _ => panic!("expected label Text"),
            },
            _ => panic!("expected row Box"),
        })
        .collect();
    assert_eq!(
        labels,
        vec![
            "Retry Count",
            "Display Name",
            "Enabled",
            "Status",
            "Readonly Note",
            "Readonly Total",
            "Readonly Flag",
            "Raw Type",
        ]
    );

    // Trigger an inspect edit on Status (SelectNode) and Retry Count (TextInput Number)
    let row_control = |row_idx: usize| -> &Node {
        let Node::Box(row) = &insp.children[row_idx] else { panic!("row Box") };
        &row.children[1]
    };

    let Node::TextInput(retry_ctrl) = row_control(0) else { panic!("expected TextInput") };
    let CommandRef::Id(retry_cmd) = &retry_ctrl.submit else { panic!("expected cmd") };
    let Node::Select(status_ctrl) = row_control(3) else { panic!("expected Select") };
    let CommandRef::Id(status_cmd) = &status_ctrl.on_change else { panic!("expected cmd") };
    assert!(matches!(&status_ctrl.options, OptionList::Literal(opts) if opts.options.len() == 3));

    let mut edits = Vec::new();
    let inv_retry = make_invocation(
        surface.document(),
        ver(1),
        &retry_cmd.id,
        vec![CapturedInput {
            node: retry_ctrl.common.id.clone(),
            value: InputValue::Number(NumberValue { value: 42.0 }),
        }],
        vec![],
    );
    assert!(matches!(surface.handle_invocation(&mut edits, &inv_retry).outcome(), Outcome::Completed(_)));

    let inv_status = make_invocation(
        surface.document(),
        ver(1),
        &status_cmd.id,
        vec![CapturedInput {
            node: status_ctrl.common.id.clone(),
            value: InputValue::Choice(ChoiceValue { value: "in_progress".into() }),
        }],
        vec![],
    );
    assert!(matches!(surface.handle_invocation(&mut edits, &inv_status).outcome(), Outcome::Completed(_)));
    assert_eq!(edits, vec![AuthoringDocEdit::RetryCount(42), AuthoringDocEdit::Status(JobStatus::InProgress)]);

    // Invalid choice in inspect is denied
    let inv_bad_status = make_invocation(
        surface.document(),
        ver(1),
        &status_cmd.id,
        vec![CapturedInput {
            node: status_ctrl.common.id.clone(),
            value: InputValue::Choice(ChoiceValue { value: "invalid_arm".into() }),
        }],
        vec![],
    );
    assert!(matches!(surface.handle_invocation(&mut edits, &inv_bad_status).outcome(), Outcome::Denied(_)));

    // Missing captured input in inspect denies at the target control node
    let inv_missing_retry = make_invocation(surface.document(), ver(1), &retry_cmd.id, vec![], vec![]);
    assert!(matches!(
        surface.handle_invocation(&mut edits, &inv_missing_retry).outcome(),
        Outcome::Denied(d) if d.node.as_ref() == Some(&retry_ctrl.common.id)
    ));
}

#[test]
fn layout_containers_leaves_reply_and_wire_helpers() {
    let state = StateHandle::<AuthoringDoc>::new("main");
    let all_state = StateHandle::<AllInputsDoc>::new("all");
    let items_col = StateHandle::<NestedGroup>::records_from(provider(), "slot:").with_prefix("slot:a");
    let mut ext_cmd = None;
    let mut resume_cmd = None;
    let mut deny_cmd = None;

    let surface = ProviderSurface::<()>::build(provider(), seg("full"), ver(1), "Full", |ui| {
        let r = ui.command("resume_here", |_| Reply::ok());
        resume_cmd = Some(r.clone());

        ui.column(|ui| {
            ui.row(|ui| {
                ui.title("Dashboard");
                ui.text(state.field(AuthoringDoc::DISPLAY_NAME).affix("[", "]"));
                ui.text(state.field(AuthoringDoc::RETRY_COUNT).format(NumberFormat::fixed(0).with_unit("x")));
                ui.text(all_state.field(AllInputsDoc::FLOAT_64).format(NumberFormat::percent(1)));
                ui.text(all_state.field(AllInputsDoc::TIMESTAMP_SECS).duration());
                ui.text(state.field(AuthoringDoc::DISPLAY_NAME).timestamp());
            });
            ui.row_styled(
                BoxStyle { gap: size2(px(12.0), px(0.0)), padding: edges_xy(px(8.0), px(4.0)), ..BoxStyle::default() },
                Default::default(),
                |ui| {
                    ui.text_styled("Styled", TextToken::Text, false, Some(Count::new(1).unwrap()), true);
                },
            );
            ui.column_styled(
                BoxStyle { size: size2(pct(100.0), content()), margin: edges(auto()), ..BoxStyle::default() },
                thing_contract::Paint {
                    background: Some(thing_contract::FillPaint::Solid(thing_contract::SolidFill {
                        color: rgba(10, 20, 30, 255),
                    })),
                    ..Default::default()
                },
                |ui| {
                    ui.card(|ui| {
                        ui.section("Metrics", |ui| {
                            ui.plot(state.field(AuthoringDoc::SERIES), PlotMark::Line);
                            ui.plot_bounds(
                                state.field(AuthoringDoc::SERIES),
                                PlotMark::Bar,
                                Some(0.0),
                                Some(10.0),
                                Some(0.0),
                                Some(100.0),
                            );
                        });
                    });
                },
            );
            ui.grid(vec![fr(1.0), px(120.0)], vec![content()], |ui| {
                ui.image("icons", "ship", ImageFit::Contain, "Ship");
                ui.embed("scene3d", "main", 320.0, 240.0);
            });
            ui.scroll(|ui| {
                let slot_nodes = ui.slot_nodes(|ui| ui.text("Slotted"));
                ui.use_composition(
                    CompositionRef { publisher: "thing.std".into(), name: seg("card"), version: ver(1) },
                    vec![
                        arg_text("title", "Card"),
                        arg_number("n", 1.0),
                        arg_bool("b", true),
                        arg_bind("bind", state.field(AuthoringDoc::DISPLAY_NAME)),
                        arg_bind_formatted("fmt", state.field(AuthoringDoc::RETRY_COUNT).format(NumberFormat::fixed(0))),
                        arg_collection("col", &items_col),
                        arg_command("cmd", &r),
                        arg_slot("body", slot_nodes),
                    ],
                );
            });
            let r_ext = r.clone();
            ext_cmd = Some(ui.button_with(
                ButtonOptions::new("Open")
                    .confirm("Continue?")
                    .enabled(state.field(AuthoringDoc::ENABLED))
                    .visible(true)
                    .a11y_label("Open external")
                    .style_token(TextToken::Body),
                (),
                move |_, ()| Reply::open_external("https://example.com", &r_ext),
            ));
            let h = ui.field(state.field(AuthoringDoc::DISPLAY_NAME));
            deny_cmd = Some(ui.button("DenyNode", move |_| Reply::deny_node(h, "bad input")));
            ui.overlay(Anchor::Viewport, false, &r, |ui| ui.text("Toast"));
            ui.modal(|_| Reply::open_surface("thing:surface:other.main"), |ui| ui.text("Modal"));
        });
    });

    assert_eq!(ColorToken::ALL.len(), 15);
    assert_eq!(
        ColorToken::ALL.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
        vec![
            "thing.surface",
            "thing.error",
            "thing.placeholder",
            "thing.scrim",
            "thing.scrollbar.thumb",
            "thing.control.fill",
            "thing.control.border",
            "thing.control.accent",
            "thing.control.text",
            "thing.control.disabled",
            "thing.plot.mark",
            "thing.focus",
            "thing.selection",
            "thing.caret",
            "thing.composition",
        ]
    );
    assert_eq!(
        thing_contract::ColorRef::from(ColorToken::Error),
        thing_contract::ColorRef::Token(thing_contract::ThemeToken { name: "thing.error".into() })
    );
    assert_eq!(TextToken::ALL.len(), 4);
    assert_eq!(
        TextToken::ALL.iter().map(|t| t.as_str()).collect::<Vec<_>>(),
        vec!["title", "body", "thing.text", "thing.text.placeholder"]
    );
    let nf_fixed = NumberFormat::fixed(2).with_unit("ms");
    assert_eq!(nf_fixed.precision, Count::new(2).unwrap());
    assert!(!nf_fixed.percent);
    assert_eq!(nf_fixed.unit.as_deref(), Some("ms"));
    let nf_pct = NumberFormat::percent(1);
    assert_eq!(nf_pct.precision, Count::new(1).unwrap());
    assert!(nf_pct.percent);
    assert_eq!(nf_pct.unit, None);

    // Verify units, defaults, and node fields in surface tree
    let e_xy = edges_xy(px(8.0), px(4.0));
    assert_eq!(e_xy.left, px(8.0));
    assert_eq!(e_xy.right, px(8.0));
    assert_eq!(e_xy.top, px(4.0));
    assert_eq!(e_xy.bottom, px(4.0));
    assert_eq!(thing_contract::Edges::default(), edges(px(0.0)));
    assert_eq!(thing_contract::Size2::default(), size2(auto(), auto()));
    assert_eq!(thing_contract::Paint::default().radii, thing_contract::CornerRadii::ZERO);
    let bs = BoxStyle::default();
    assert_eq!(bs.shrink, 1.0);
    assert_eq!(bs.grow, 0.0);
    assert_eq!(bs.grid_auto_flow, thing_contract::GridAutoFlow::Row);
    assert_eq!(bs.grid_auto_rows, auto());
    assert_eq!(bs.grid_auto_fill_min, auto());
    assert_eq!(bs.grid_column_span.get(), 0);
    assert_eq!(bs.grid_row_span.get(), 0);
    let built_style = BoxStyle::default()
        .grid_auto_flow(thing_contract::GridAutoFlow::RowDense)
        .grid_auto_rows(px(140.0))
        .grid_auto_fill_min(px(220.0))
        .span(2, 3);
    assert_eq!(built_style.grid_auto_flow, thing_contract::GridAutoFlow::RowDense);
    assert_eq!(built_style.grid_auto_rows, px(140.0));
    assert_eq!(built_style.grid_auto_fill_min, px(220.0));
    assert_eq!(built_style.grid_column_span.get(), 2);
    assert_eq!(built_style.grid_row_span.get(), 3);
    assert_eq!(pct(50.0), thing_contract::Dimension::Percent(thing_contract::Scalar { value: 50.0 }));
    assert_eq!(fr(2.0), thing_contract::Dimension::Fr(thing_contract::Scalar { value: 2.0 }));
    assert_eq!(rgba(1, 2, 3, 4), thing_contract::ColorRef::Rgba(thing_contract::Rgba { r: 1, g: 2, b: 3, a: 4 }));

    let custom_state = StateHandle::<AuthoringDoc>::from_provider(provider(), "k1");
    assert_eq!(custom_state.provider(), Some(&provider()));
    assert_eq!(custom_state.schema().as_str(), AuthoringDoc::SCHEMA_NAME);
    assert_eq!(custom_state.key().as_str(), "k1");
    let raw_state = StateHandle::<AuthoringDoc>::with_schema(
        Some(provider()),
        SchemaId::new("custom.schema"),
        thing_contract::RecordKey::new("rk"),
    );
    assert_eq!(raw_state.schema().as_str(), "custom.schema");
    assert_eq!(raw_state.key().as_str(), "rk");
    assert!(matches!(
        items_col.clone().from_provider(provider()).into_source(),
        thing_contract::CollectionSource::Records(r) if r.provider == Some(provider()) && r.key_prefix == "slot:a"
    ));

    // Inspect all container/leaf/button properties to kill structural and style mutants
    let mut all_nodes = Vec::new();
    collect_nodes(&surface.document().root, &mut all_nodes);
    assert!(all_nodes.iter().any(|n| matches!(n, Node::Text(t) if t.style_token == "title")));
    assert!(all_nodes.iter().any(|n| matches!(
        n,
        Node::Text(t) if t.style_token == "thing.text" && !t.wrap && t.max_lines == Some(Count::new(1).unwrap()) && t.selectable
    )));
    assert!(all_nodes.iter().any(|n| matches!(n, Node::Plot(p) if p.mark == PlotMark::Line && p.y_max.is_none())));
    assert!(all_nodes.iter().any(|n| matches!(n, Node::Plot(p) if p.mark == PlotMark::Bar && p.x_min == Some(0.0) && p.x_max == Some(10.0) && p.y_min == Some(0.0) && p.y_max == Some(100.0))));
    assert!(all_nodes.iter().any(|n| matches!(n, Node::Image(i) if i.catalog == "icons" && i.asset == "ship" && i.fit == ImageFit::Contain)));
    assert!(all_nodes.iter().any(|n| matches!(n, Node::Embed(e) if e.slot_kind == "scene3d" && e.slot_id == "main" && e.width == 320.0 && e.height == 240.0)));
    assert!(all_nodes.iter().any(|n| matches!(
        n,
        Node::Use(u) if u.args.len() == 8
            && matches!(&u.args[7].value, thing_contract::ArgValue::Slot(s) if s.nodes.len() == 1)
    )));
    let Node::Box(full_root) = &surface.document().root else { panic!("expected full_root Box") };
    assert_eq!(full_root.style.direction, thing_contract::Direction::Column);
    assert_eq!(full_root.style.gap, size2(px(0.0), px(4.0)));
    assert!(all_nodes.iter().any(|n| matches!(n, Node::Overlay(o) if o.modal)));
    assert!(all_nodes.iter().any(|n| matches!(n, Node::Overlay(o) if !o.modal && o.anchor == Anchor::Viewport)));
    assert!(all_nodes.iter().any(|n| matches!(n, Node::Box(b) if b.style.overflow == thing_contract::Overflow::Scroll)));
    assert!(all_nodes.iter().any(|n| matches!(
        n,
        Node::Box(b) if b.style.display == thing_contract::Display::Grid && b.style.grid_columns.len() == 2 && b.style.grid_rows.len() == 1 && b.style.gap == size2(px(8.0), px(8.0))
    )));
    assert!(all_nodes.iter().any(|n| matches!(
        n,
        Node::Box(b) if b.style.direction == thing_contract::Direction::Row && b.style.gap == size2(px(8.0), px(0.0))
    )));
    assert!(all_nodes.iter().any(|n| matches!(
        n,
        Node::Box(b) if b.style.direction == thing_contract::Direction::Row && b.style.padding == edges_xy(px(8.0), px(4.0))
    )));
    assert!(all_nodes.iter().any(|n| matches!(
        n,
        Node::Box(b) if b.style.direction == thing_contract::Direction::Column && b.style.gap == size2(px(0.0), px(4.0))
    )));
    assert!(all_nodes.iter().any(|n| matches!(
        n,
        Node::Box(b) if b.style.direction == thing_contract::Direction::Column
            && b.paint.background == Some(thing_contract::FillPaint::Solid(thing_contract::SolidFill { color: rgba(10, 20, 30, 255) }))
    )));
    assert!(all_nodes.iter().any(|n| matches!(
        n,
        Node::Box(b) if b.role == Role::Region
            && b.style.padding == edges(px(8.0))
            && b.style.gap == size2(px(0.0), px(4.0))
            && b.paint.radii == thing_contract::CornerRadii::uniform(4.0)
            && b.paint.border.is_some()
    )));
    assert!(all_nodes.iter().any(|n| matches!(
        n,
        Node::Box(b) if b.role == Role::Region
            && b.paint.radii == thing_contract::CornerRadii::ZERO
            && b.style.padding == edges(px(0.0))
            && b.style.gap == size2(px(0.0), px(4.0))
            && matches!(b.children.first(), Some(Node::Text(t)) if t.style_token == "title")
    )));
    assert_eq!(resume_cmd.as_ref().unwrap().id().as_str(), "cmd.0.resume_here");
    assert!(all_nodes.iter().any(|n| matches!(
        n,
        Node::Button(b) if b.common.a11y_label.is_some() && !matches!(b.enabled, thing_contract::BoolSource::Literal(_))
    )));
    let ext_decl = surface.document().commands.iter().find(|c| &c.id == ext_cmd.as_ref().unwrap().id()).unwrap();
    assert_eq!(ext_decl.confirm.as_deref(), Some("Continue?"));

    // Reply::open_external & Reply::deny_node & pending/fail/deny
    let ext_inv = make_invocation(surface.document(), ver(1), ext_cmd.unwrap().id(), vec![], vec![]);
    match surface.handle(&ext_inv).outcome() {
        Outcome::Completed(c) => match &c.effect {
            Some(Effect::OpenExternal(e)) => {
                assert_eq!(e.url, "https://example.com");
                assert_eq!(e.resume, resume_cmd.unwrap().as_ref());
            }
            other => panic!("expected OpenExternal, got {other:?}"),
        },
        other => panic!("expected Completed, got {other:?}"),
    }

    let deny_inv = make_invocation(surface.document(), ver(1), deny_cmd.unwrap().id(), vec![], vec![]);
    match surface.handle(&deny_inv).outcome() {
        Outcome::Denied(d) => {
            assert_eq!(d.reason, "bad input");
            assert!(d.node.is_some());
        }
        other => panic!("expected Denied, got {other:?}"),
    }

    let modal_dismiss_id = all_nodes.iter().find_map(|n| match n {
        Node::Overlay(o) if o.modal => match &o.dismiss {
            CommandRef::Id(id) => Some(id.id.clone()),
            _ => None,
        },
        _ => None,
    }).expect("expected modal Overlay with dismiss command");
    assert!(matches!(
        surface.handle(&make_invocation(surface.document(), ver(1), &modal_dismiss_id, vec![], vec![])).outcome(),
        Outcome::Completed(c) if matches!(&c.effect, Some(Effect::OpenSurface(s)) if s.key == "thing:surface:other.main")
    ));

    // Cross-surface InputHandle in Reply::deny_node safely resolves to node: None (even with interned nodes!)
    let mut foreign_handle = None;
    let _other = ProviderSurface::<()>::build(provider(), seg("other_h"), ver(1), "Other", |ui| {
        foreign_handle = Some(ui.field(StateHandle::<AuthoringDoc>::new("main").field(AuthoringDoc::DISPLAY_NAME)));
    });
    let fh = foreign_handle.unwrap();
    let mut dash_cmd = None;
    let cross_surface = ProviderSurface::<()>::build(provider(), seg("cross_h"), ver(1), "Cross", |ui| {
        let _local = ui.field(StateHandle::<AuthoringDoc>::new("main").field(AuthoringDoc::DISPLAY_NAME));
        dash_cmd = Some(ui.command("my-cmd_1!", |_| Reply::ok()));
        ui.button("Cross-Deny_1!", move |_| Reply::deny_node(fh, "foreign"));
    });
    assert_eq!(dash_cmd.unwrap().id().as_str(), "cmd.0.my-cmd_1_");
    let mut cross_nodes = Vec::new();
    collect_nodes(&cross_surface.document().root, &mut cross_nodes);
    assert!(cross_nodes.iter().any(|n| matches!(
        n,
        Node::Button(b) if b.common.id.as_str() == "root/btn_Cross-Deny_1_.1"
    )));
    let cross_cmd = cross_surface.document().commands[1].id.clone();
    assert!(matches!(
        cross_surface.handle(&make_invocation(cross_surface.document(), ver(1), &cross_cmd, vec![], vec![])).outcome(),
        Outcome::Denied(d) if d.reason == "foreign" && d.node.is_none()
    ));

    // Extra Reply variants (pending, fail, deny, deny_at, open_surface, with_source_version, clear_drafts)
    let r_surface = ProviderSurface::<()>::build(provider(), seg("replies"), ver(1), "Replies", |ui| {
        let p = ui.button("Pending", |_| Reply::pending("working"));
        let f = ui.button("Fail", |_| Reply::fail("broken"));
        let d = ui.button("Deny", |_| Reply::deny("nope"));
        let da = ui.button("DenyAt", |_| Reply::deny_at(NodeId::new("target_x"), "at node"));
        let o = ui.button("OpenSurf", |_| Reply::open_surface("thing:surface:p.s"));
        let v = ui.button("Ver", |_| Reply::ok().with_source_version(ver(9)).clear_drafts(false));
        let _ = (p, f, d, da, o, v);
    });
    assert_eq!(r_surface.version(), ver(1));
    assert_eq!(r_surface.surface_key(), "thing:surface:provider.authoring.replies");
    let r_cmds: Vec<_> = r_surface.document().commands.iter().map(|c| c.id.clone()).collect();
    assert!(matches!(
        r_surface.handle(&make_invocation(r_surface.document(), ver(1), &r_cmds[0], vec![], vec![])).outcome(),
        Outcome::Pending(p) if p.message == "working"
    ));
    assert!(matches!(
        r_surface.handle(&make_invocation(r_surface.document(), ver(1), &r_cmds[1], vec![], vec![])).outcome(),
        Outcome::Failed(f) if f.reason == "broken"
    ));
    assert!(matches!(
        r_surface.handle(&make_invocation(r_surface.document(), ver(1), &r_cmds[2], vec![], vec![])).outcome(),
        Outcome::Denied(d) if d.reason == "nope" && d.node.is_none()
    ));
    assert!(matches!(
        r_surface.handle(&make_invocation(r_surface.document(), ver(1), &r_cmds[3], vec![], vec![])).outcome(),
        Outcome::Denied(d) if d.reason == "at node" && d.node == Some(NodeId::new("target_x"))
    ));
    assert!(matches!(
        r_surface.handle(&make_invocation(r_surface.document(), ver(1), &r_cmds[4], vec![], vec![])).outcome(),
        Outcome::Completed(c) if matches!(&c.effect, Some(Effect::OpenSurface(s)) if s.key == "thing:surface:p.s")
    ));
    assert!(matches!(
        r_surface.handle(&make_invocation(r_surface.document(), ver(1), &r_cmds[5], vec![], vec![])).outcome(),
        Outcome::Completed(c) if c.source_version == Some(ver(9)) && !c.clear_drafts
    ));
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry, DeriveThingFields)]
#[cultcache(schema = "test.attr_order.schema_first.v1", global, type = "test.attr_order.schema_first.v1",)]
struct SchemaFirstDoc {
    #[cultcache(index = "title_idx", key = 0)]
    title: String,
}

#[derive(Clone, Debug, PartialEq, CultSlots, DeriveThingFields)]
struct DefaultFirstSlot {
    #[cultcache(default, key = 0)]
    first: String,
    #[cultcache(bytes, key = 2)]
    #[thing(no_inspect)]
    second: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry, DeriveThingFields)]
#[cultcache(type = "test.inspect_vis.v1", schema = "test.inspect_vis.v1")]
struct InspectVisDoc {
    #[cultcache(key = 0)]
    name: String,
    #[cultcache(key = 1)]
    #[thing(no_inspect)]
    skipped: String,
    #[cultcache(key = 2)]
    #[thing(hidden)]
    secret: String,
    #[cultcache(key = 3)]
    #[thing(readonly)]
    ro: String,
}

#[derive(Clone, Debug, PartialEq, CultSlots, DeriveThingFields)]
struct DeepLeaf {
    #[cultcache(key = 0)]
    leaf_id: String,
}

#[derive(Clone, Debug, PartialEq, CultSlots, DeriveThingFields)]
struct DeepMid {
    #[cultcache(key = 0)]
    mid_id: String,
    #[cultcache(key = 1)]
    #[thing(no_inspect)]
    leaves: Vec<DeepLeaf>,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry, DeriveThingFields)]
#[cultcache(type = "test.deep_repeat.v1", schema = "test.deep_repeat.v1")]
struct DeepRoot {
    #[cultcache(key = 0)]
    root_id: String,
    #[cultcache(key = 1)]
    #[thing(no_inspect)]
    mids: Vec<DeepMid>,
}

#[test]
fn cultcache_attr_order_and_exhaustive_edit_variants() {
    assert_eq!(SchemaFirstDoc::TITLE.step, FieldStep::Name("Title"));
    assert_eq!(DefaultFirstSlot::FIRST.step, FieldStep::Index(0));
    assert_eq!(DefaultFirstSlot::SECOND.step, FieldStep::Index(2));

    let state = StateHandle::<InspectVisDoc>::new("vis");
    let mut edits = Vec::new();
    let surface = ProviderSurface::<Vec<String>>::build(provider(), seg("vis"), ver(1), "Vis", |ui| {
        ui.inspect(&state, |ctx, edit| {
            // Exhaustive match proves no_inspect, hidden, and readonly never generate Edit variants.
            match edit {
                InspectVisDocEdit::Name(v) => ctx.push(v),
            }
            Reply::ok()
        });
    });
    let cmd_id = surface.document().commands[0].id.clone();
    let Node::Box(insp) = &surface.document().root else { panic!("inspect box") };
    let Node::Box(row0) = &insp.children[0] else { panic!("row0") };
    let Node::TextInput(ti) = &row0.children[1] else { panic!("TextInput") };
    let inv = make_invocation(
        surface.document(),
        ver(1),
        &cmd_id,
        vec![CapturedInput { node: ti.common.id.clone(), value: InputValue::Text(TextValue { value: "ok".into() }) }],
        vec![],
    );
    assert!(matches!(surface.handle_invocation(&mut edits, &inv).outcome(), Outcome::Completed(_)));
    assert_eq!(edits, vec!["ok"]);
}

#[test]
fn repeat_depth_enforced_in_root_one_two_and_three() {
    let mut root_cmd = None;
    let mut one_cmd = None;
    let mut two_cmd = None;
    let mut three_cmd = None;

    let surface = ProviderSurface::<Vec<String>>::build(provider(), seg("depths"), ver(1), "Depths", |ui| {
        root_cmd = Some(ui.button("Root", |ctx| {
            ctx.push("root".into());
            Reply::ok()
        }));
        ui.repeat(StateHandle::<DeepRoot>::records(), DeepRoot::ROOT_ID, |ui, r| {
            one_cmd = Some(ui.button("One", |ctx, k| {
                ctx.push(format!("one:{k}"));
                Reply::ok()
            }));
            ui.repeat(r.collection(DeepRoot::MIDS), DeepMid::MID_ID, |ui, m| {
                two_cmd = Some(ui.button("Two", |ctx, ks| {
                    ctx.push(format!("two:{}", ks.join("/")));
                    Reply::ok()
                }));
                ui.repeat(m.collection(DeepMid::LEAVES), DeepLeaf::LEAF_ID, |ui, _l| {
                    three_cmd = Some(ui.button("Three", |ctx, ks| {
                        ctx.push(format!("three:{}", ks.join("/")));
                        Reply::ok()
                    }));
                });
            });
        });
    });

    let mut calls = Vec::new();
    let check_rejected = |calls: &mut Vec<String>, cmd: &CommandHandle, items: Vec<&str>| {
        let before = calls.len();
        let inv = make_invocation(surface.document(), ver(1), cmd.id(), vec![], items.into_iter().map(Into::into).collect());
        assert!(matches!(surface.handle_invocation(calls, &inv).outcome(), Outcome::Failed(_)));
        assert_eq!(calls.len(), before, "rejected command must not invoke handler");
    };

    let rc = root_cmd.unwrap();
    let oc = one_cmd.unwrap();
    let tc = two_cmd.unwrap();
    let thc = three_cmd.unwrap();

    check_rejected(&mut calls, &rc, vec!["rogue"]);
    check_rejected(&mut calls, &oc, vec![]);
    check_rejected(&mut calls, &oc, vec!["a", "b"]);
    check_rejected(&mut calls, &tc, vec![]);
    check_rejected(&mut calls, &tc, vec!["a"]);
    check_rejected(&mut calls, &tc, vec!["a", "b", "c"]);
    check_rejected(&mut calls, &thc, vec!["a", "b"]);
    check_rejected(&mut calls, &thc, vec!["a", "b", "c", "d"]);

    let ok_three = make_invocation(surface.document(), ver(1), thc.id(), vec![], vec!["r".into(), "m".into(), "l".into()]);
    assert!(matches!(surface.handle_invocation(&mut calls, &ok_three).outcome(), Outcome::Completed(_)));
    assert_eq!(calls, vec!["three:r/m/l"]);
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry, DeriveThingFields)]
#[cultcache(type = "test.authoring.precision.v1", schema = "test.authoring.precision.v1")]
struct PrecisionDoc {
    #[cultcache(key = 0)]
    default_f64: f64,
    #[cultcache(key = 1)]
    #[thing(precision = 4)]
    fine_f64: f64,
    #[cultcache(key = 2)]
    #[thing(readonly, precision = 4)]
    ro_fine_f32: f32,
}

#[test]
fn float_text_input_preserves_precision_format() {
    let state = StateHandle::<AllInputsDoc>::new("all");
    let pstate = StateHandle::<PrecisionDoc>::new("p");
    let surface = ProviderSurface::<()>::build(provider(), seg("fprec"), ver(1), "Float", |ui| {
        ui.column(|ui| {
            ui.field(state.field(AllInputsDoc::FLOAT_32));
            ui.field(state.field(AllInputsDoc::FLOAT_32).precision(4));
            ui.field(pstate.field(PrecisionDoc::DEFAULT_F64));
            ui.field(pstate.field(PrecisionDoc::FINE_F64));
            ui.inspect_readonly(&pstate);
        });
    });
    let Node::Box(col) = &surface.document().root else { panic!("col") };
    let Node::TextInput(ti_default_32) = &col.children[0] else { panic!("TextInput 0") };
    assert_eq!(
        ti_default_32.initial,
        TextSource::Bound(thing_contract::Bind {
            source: thing_contract::StateSource::Record(state.record_ref()),
            member: MemberPath { steps: vec![MemberStep::Name(MemberName { name: "Float32".into() })] },
            format: Some(Format::Number(NumberFormat::fixed(2))),
        })
    );
    let Node::TextInput(ti_prec4_32) = &col.children[1] else { panic!("TextInput 1") };
    assert_eq!(
        ti_prec4_32.initial,
        TextSource::Bound(thing_contract::Bind {
            source: thing_contract::StateSource::Record(state.record_ref()),
            member: MemberPath { steps: vec![MemberStep::Name(MemberName { name: "Float32".into() })] },
            format: Some(Format::Number(NumberFormat::fixed(4))),
        })
    );
    let Node::TextInput(ti_default_64) = &col.children[2] else { panic!("TextInput 2") };
    assert!(matches!(
        &ti_default_64.initial,
        TextSource::Bound(b) if b.format == Some(Format::Number(NumberFormat::fixed(2)))
    ));
    let Node::TextInput(ti_attr_64) = &col.children[3] else { panic!("TextInput 3") };
    assert!(matches!(
        &ti_attr_64.initial,
        TextSource::Bound(b) if b.format == Some(Format::Number(NumberFormat::fixed(4)))
    ));
    let Node::Box(insp) = &col.children[4] else { panic!("inspect Box") };
    let Node::Box(row_default) = &insp.children[0] else { panic!("row 0") };
    assert!(matches!(
        &row_default.children[1],
        Node::Text(t) if matches!(&t.content, TextSource::Bound(b) if b.format == Some(Format::Number(NumberFormat::fixed(2))))
    ));
    let Node::Box(row_fine) = &insp.children[1] else { panic!("row 1") };
    assert!(matches!(
        &row_fine.children[1],
        Node::Text(t) if matches!(&t.content, TextSource::Bound(b) if b.format == Some(Format::Number(NumberFormat::fixed(4))))
    ));
    let Node::Box(row_ro_fine) = &insp.children[2] else { panic!("row 2") };
    assert!(matches!(
        &row_ro_fine.children[1],
        Node::Text(t) if matches!(&t.content, TextSource::Bound(b) if b.format == Some(Format::Number(NumberFormat::fixed(4))))
    ));
}

#[test]
#[should_panic(expected = "thing:surface:")]
fn open_surface_rejects_missing_prefix() {
    let _ = Reply::open_surface("bad_no_prefix");
}

#[test]
#[should_panic(expected = "thing:surface:")]
fn open_surface_rejects_empty_suffix() {
    let _ = Reply::open_surface("thing:surface:");
}

#[test]
#[should_panic(expected = "http:// or https://")]
fn open_external_rejects_non_http_scheme() {
    let surface = ProviderSurface::<()>::build(provider(), seg("ext_bad"), ver(1), "Ext", |ui| {
        let r = ui.command("r", |_| Reply::ok());
        ui.button("Go", move |_| Reply::open_external("ftp://bad.host/x", &r));
    });
    let cmd = surface.document().commands[1].id.clone();
    let _ = surface.handle(&make_invocation(surface.document(), ver(1), &cmd, vec![], vec![]));
}

#[test]
#[should_panic(expected = "http:// or https://")]
fn open_external_rejects_whitespace_url() {
    let surface = ProviderSurface::<()>::build(provider(), seg("ext_ws"), ver(1), "Ext", |ui| {
        let r = ui.command("r", |_| Reply::ok());
        let _ = Reply::open_external("https://ok.test/a b", &r);
    });
    let _ = surface;
}

#[test]
fn open_external_accepts_uppercase_https() {
    let surface = ProviderSurface::<()>::build(provider(), seg("ext_ok"), ver(1), "Ext", |ui| {
        let r = ui.command("r", |_| Reply::ok());
        ui.button("Go", move |_| Reply::open_external("HTTPS://Example.test/a?b=c", &r));
    });
    let cmd = surface.document().commands[1].id.clone();
    assert!(matches!(
        surface.handle(&make_invocation(surface.document(), ver(1), &cmd, vec![], vec![])).outcome(),
        Outcome::Completed(c) if matches!(&c.effect, Some(Effect::OpenExternal(e)) if e.url == "HTTPS://Example.test/a?b=c")
    ));
}
}

mod wire_tests {
    use super::*;

#[test]
fn wire_helpers_and_type_invariant() {
    let state_handle = StateHandle::<AuthoringDoc>::new("main");
    let surface = ProviderSurface::<()>::build(provider(), seg("wire"), ver(1), "Wire", |ui| {
        ui.text(state_handle.field(AuthoringDoc::DISPLAY_NAME));
        ui.button("Ping", |_| Reply::ok());
    });
    let cmd_id = surface.document().commands[0].id.clone();
    let inv = make_invocation(surface.document(), ver(1), &cmd_id, vec![], vec![]);

    let doc = AuthoringDoc {
        display_name: "Ada".into(),
        retry_count: 2,
        enabled: true,
        status: JobStatus::Active,
        readonly_note: "ro".into(),
        readonly_total: 9,
        readonly_flag: false,
        secret_field: "sec".into(),
        items: vec![SlotItem { item_key: "k1".into(), score: 5.0 }],
        series: vec![1.0, 2.0, 3.0],
        nested: SlotItem { item_key: "nk".into(), score: 1.5 },
        r#type: "multi".into(),
    };
    let (sk, sb) = wire::encode_state("main", &doc).unwrap();
    assert_eq!(sk, "main");
    let decoded_doc: AuthoringDoc = cultcache_rs::decode_payload(&sb).unwrap();
    assert_eq!(decoded_doc, doc);

    let members = wire::schema_members::<AuthoringDoc>();
    assert_eq!(members.len(), 12);
    assert_eq!(members[0].member_name, "DisplayName");

    // Mismatched TYPE != SCHEMA_NAME is refused
    let bad = MismatchedSchemaDoc { val: "x".into() };
    assert!(wire::encode_state("bad", &bad).is_err());

    let (surf_k, surf_b) = surface.encode_surface().unwrap();
    assert_eq!(surf_k, surface.surface_key());
    let decoded_surf: SurfaceDocument = cultcache_rs::decode_payload(&surf_b).unwrap();
    assert_eq!(&decoded_surf, surface.document());

    let comp = CompositionDocument {
        publisher: "provider.authoring".into(),
        name: seg("panel"),
        version: ver(1),
        params: vec![ParamDecl { name: "t".into(), kind: ParamKind::Text }],
        body: Node::Box(thing_contract::BoxNode {
            common: thing_contract::NodeCommon {
                id: thing_contract::NodeId::new("b"),
                visible: thing_contract::BoolSource::Literal(thing_contract::BoolLiteral { value: true }),
                a11y_label: None,
                hit_mode: thing_contract::HitMode::Auto,
            },
            style: BoxStyle::default(),
            paint: Default::default(),
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
        }),
    };
    let (ck, cb) = wire::encode_composition(&comp).unwrap();
    assert_eq!(ck, comp.record_key());
    let decoded_comp: CompositionDocument = cultcache_rs::decode_payload(&cb).unwrap();
    assert_eq!(decoded_comp, comp);

    let cat = AssetCatalog {
        provider_id: provider(),
        catalog_id: seg("icons"),
        version: ver(1),
        assets: vec![AssetEntry {
            id: "ship".into(),
            media_type: "image/png".into(),
            uri: "https://example.com/ship.png".into(),
            width: Count::new(32).unwrap(),
            height: Count::new(32).unwrap(),
        }],
    };
    let (ak, ab) = wire::encode_asset_catalog(&cat).unwrap();
    assert_eq!(ak, cat.record_key());
    let decoded_cat: AssetCatalog = cultcache_rs::decode_payload(&ab).unwrap();
    assert_eq!(decoded_cat, cat);

    let (ik, ib) = wire::encode_invocation(&inv).unwrap();
    assert_eq!(ik, inv.record_key());
    let decoded_inv = wire::decode_invocation(&ib).unwrap();
    assert_eq!(decoded_inv, inv);

    let res = CommandResult::pending(&inv, Seq::FIRST, "working");
    let (rk, rb) = wire::encode_result(&res).unwrap();
    assert_eq!(rk, format!("thing:result:{}.1", inv.invocation_id));
    let decoded_res = wire::decode_result(&rb).unwrap();
    assert_eq!(decoded_res, res);
    assert!(wire::decode_invocation(&[]).is_err());
    assert!(wire::decode_result(&[]).is_err());
}

#[test]
fn bento_and_card_span_authoring_emit_dense_grid_slots() {
    let surface = ProviderSurface::<()>::build(provider(), seg("bento"), ver(1), "Bento", |ui| {
        ui.row(|row| {
            row.column(|sidebar| {
                sidebar.text("Sidebar");
            });
            row.bento_styled(
                BoxStyle {
                    grow: 1.0,
                    grid_auto_fill_min: px(200.0),
                    grid_auto_rows: px(140.0),
                    gap: size2(px(8.0), px(8.0)),
                    ..BoxStyle::default()
                },
                Default::default(),
                |grid| {
                    grid.card(|c| {
                        c.text("1x1");
                    });
                    grid.card_span(2, 1, |c| {
                        c.text("2x1");
                    });
                    grid.bento(220.0, 120.0, 6.0, |nested| {
                        nested.card_span(1, 2, |c| {
                            c.text("1x2");
                        });
                    });
                },
            );
        });
    });

    let Node::Box(row) = &surface.document().root else { panic!("row Box") };
    let Node::Box(bento) = &row.children[1] else { panic!("bento Box") };
    assert_eq!(bento.style.display, thing_contract::Display::Grid);
    assert_eq!(bento.style.grid_auto_flow, thing_contract::GridAutoFlow::RowDense);
    assert_eq!(bento.style.grow, 1.0);
    assert_eq!(bento.style.grid_auto_fill_min, px(200.0));
    assert_eq!(bento.style.grid_auto_rows, px(140.0));

    let Node::Box(c1) = &bento.children[0] else { panic!("c1") };
    assert_eq!(c1.style.grid_column_span.get(), 0);
    assert_eq!(c1.style.grid_row_span.get(), 0);

    let Node::Box(c2) = &bento.children[1] else { panic!("c2") };
    assert_eq!(c2.style.grid_column_span.get(), 2);
    assert_eq!(c2.style.grid_row_span.get(), 1);
    assert_eq!(c2.style.padding, edges(px(8.0)));

    let Node::Box(nested) = &bento.children[2] else { panic!("nested bento") };
    assert_eq!(nested.style.display, thing_contract::Display::Grid);
    assert_eq!(nested.style.grid_auto_flow, thing_contract::GridAutoFlow::RowDense);
    assert_eq!(nested.style.grid_auto_fill_min, px(220.0));
    assert_eq!(nested.style.grid_auto_rows, px(120.0));
    assert_eq!(nested.style.gap, size2(px(6.0), px(6.0)));
    let Node::Box(c3) = &nested.children[0] else { panic!("c3") };
    assert_eq!(c3.style.grid_column_span.get(), 1);
    assert_eq!(c3.style.grid_row_span.get(), 2);

    // bento_styled enforces Display::Grid and GridAutoFlow::RowDense even if overridden.
    let enforced = ProviderSurface::<()>::build(provider(), seg("bento-enforced"), ver(1), "BentoEnforced", |ui| {
        ui.bento_styled(
            BoxStyle {
                display: thing_contract::Display::Flex,
                grid_auto_flow: thing_contract::GridAutoFlow::ColumnDense,
                grid_auto_fill_min: px(200.0),
                ..BoxStyle::default()
            },
            Default::default(),
            |g| g.text("x"),
        );
    });
    let Node::Box(enforced_box) = &enforced.document().root else { panic!("enforced Box") };
    assert_eq!(enforced_box.style.display, thing_contract::Display::Grid);
    assert_eq!(enforced_box.style.grid_auto_flow, thing_contract::GridAutoFlow::RowDense);
}

#[test]
fn authoring_path_and_text_rich_emit_v2_nodes() {
    let surface = ProviderSurface::<()>::build(
        provider(),
        seg("v2"),
        ver(1),
        "V2",
        |ui| {
            ui.path(
                48.0,
                48.0,
                vec![thing_contract::PathOp::Arc(thing_contract::PathArc {
                    cx: 24.0,
                    cy: 24.0,
                    radius: 18.0,
                    start_rad: -std::f64::consts::FRAC_PI_2,
                    end_rad: std::f64::consts::FRAC_PI_2,
                    stroke_width: 4.0,
                })],
                Some(0x1234_5678_9abc_def0_u64 as i64),
                Some(thing_contract::FillPaint::Solid(thing_contract::SolidFill {
                    color: ColorToken::ControlAccent.into_color_ref(),
                })),
                None,
                None,
            );
            ui.text_rich(
                "75%",
                TextToken::Title,
                false,
                Some(Count::new(1).unwrap()),
                false,
                vec![thing_contract::FontAxis {
                    tag: thing_contract::FontTag::new("wght").unwrap(),
                    value: 700.0,
                }],
                vec![thing_contract::FontFeature {
                    tag: thing_contract::FontTag::new("liga").unwrap(),
                    value: Count::new(1).unwrap(),
                    start: Count::new(0).unwrap(),
                    end: None,
                }],
                Some(Count::new(0).unwrap()),
            );
        },
    );
    let Node::Box(root) = &surface.document().root else { panic!("expected root box") };
    assert!(matches!(
        &root.children[0],
        Node::Path(p) if p.width == 48.0 && p.height == 48.0 && p.cache_key == Some(0x1234_5678_9abc_def0_u64 as i64)
    ));
    assert!(matches!(
        &root.children[1],
        Node::Text(t) if t.axes.len() == 1 && t.features.len() == 1 && t.palette == Some(Count::new(0).unwrap())
    ));
}

#[test]
fn authoring_paint_and_typography_helpers_construct_expected_wire_types() {
    let c0 = rgba(56, 189, 248, 255);
    let c1 = rgba(59, 130, 246, 180);

    assert_eq!(
        solid_fill(c0.clone()),
        thing_contract::FillPaint::Solid(thing_contract::SolidFill { color: c0.clone() }),
    );

    let lin = linear_gradient(0.0, 1.0, 100.0, 200.0, vec![(0.0, c0.clone()), (1.0, c1.clone())]);
    assert_eq!(
        lin,
        thing_contract::FillPaint::Gradient(thing_contract::Gradient {
            gradient_kind: thing_contract::GradientKind::Linear(thing_contract::LinearGradient {
                start_x: 0.0,
                start_y: 1.0,
                end_x: 100.0,
                end_y: 200.0,
            }),
            stops: vec![
                thing_contract::GradientStop { offset: 0.0, color: c0.clone() },
                thing_contract::GradientStop { offset: 1.0, color: c1.clone() },
            ],
        }),
    );

    let rad = radial_gradient(50.0, 60.0, 40.0, vec![(0.0, c0.clone()), (1.0, c1.clone())]);
    assert_eq!(
        rad,
        thing_contract::FillPaint::Gradient(thing_contract::Gradient {
            gradient_kind: thing_contract::GradientKind::Radial(thing_contract::RadialGradient {
                cx: 50.0,
                cy: 60.0,
                radius: 40.0,
            }),
            stops: vec![
                thing_contract::GradientStop { offset: 0.0, color: c0.clone() },
                thing_contract::GradientStop { offset: 1.0, color: c1.clone() },
            ],
        }),
    );

    let sh = drop_shadow(0.0, 8.0, 18.0, rgba(0, 0, 0, 145));
    assert_eq!(
        sh,
        thing_contract::DropShadow {
            offset_x: 0.0,
            offset_y: 8.0,
            blur_px: 18.0,
            color: rgba(0, 0, 0, 145),
        },
    );

    assert_eq!(
        border_solid(c0.clone(), 1.5),
        thing_contract::Border { fill: solid_fill(c0.clone()), width: 1.5 },
    );
    assert_eq!(
        border_fill(lin.clone(), 2.0),
        thing_contract::Border { fill: lin, width: 2.0 },
    );

    let ax = font_axis("wght", 700.0);
    assert_eq!(ax.tag.as_str(), "wght");
    assert_eq!(ax.value, 700.0);

    let feat = font_feature("tnum", 1);
    assert_eq!(feat.tag.as_str(), "tnum");
    assert_eq!(feat.value.get(), 1);
    assert_eq!(feat.start.get(), 0);
    assert_eq!(feat.end, None);
}

#[test]
fn plot_sized_and_button_active_authoring() {
    let state = StateHandle::<AuthoringDoc>::new("doc");
    let surface = ProviderSurface::<()>::build(
        ProviderId::new("example.authoring"),
        seg("sized-plot-active-btn"),
        ver(1),
        "SizedPlotActiveBtn",
        |ui| {
            ui.plot_sized(state.field(AuthoringDoc::SERIES), PlotMark::Line, Some(pct(100.0)), Some(px(120.0)));
            ui.plot_bounds_sized(
                state.field(AuthoringDoc::SERIES),
                PlotMark::Bar,
                Some(0.0),
                Some(10.0),
                Some(-5.0),
                Some(5.0),
                Some(px(640.0)),
                None,
            );
            ui.button_with(
                ButtonOptions::new("Live").active(state.field(AuthoringDoc::ENABLED)),
                (),
                |_, ()| Reply::ok(),
            );
            ui.button_with(ButtonOptions::new("StaticActive").active(true), (), |_, ()| Reply::ok());
        },
    );
    let Node::Box(root) = &surface.document().root else { panic!("expected box") };
    let Node::Plot(p1) = &root.children[0] else { panic!("expected plot 1") };
    assert_eq!(p1.width, Some(pct(100.0)));
    assert_eq!(p1.height, Some(px(120.0)));
    let Node::Plot(p2) = &root.children[1] else { panic!("expected plot 2") };
    assert_eq!(p2.width, Some(px(640.0)));
    assert_eq!(p2.height, None);
    let Node::Button(b1) = &root.children[2] else { panic!("expected button 1") };
    assert!(matches!(b1.active, Some(thing_contract::BoolSource::Bound(_))));
    let Node::Button(b2) = &root.children[3] else { panic!("expected button 2") };
    assert_eq!(
        b2.active,
        Some(thing_contract::BoolSource::Literal(thing_contract::BoolLiteral { value: true }))
    );
}

#[test]
fn shortcuts_populate_document_and_dispatch_at_root() {
    #[derive(Default)]
    struct Ctx {
        log: Vec<&'static str>,
    }

    let mut play_cmd = None;
    let mut undo_cmd = None;
    let surface = ProviderSurface::<Ctx>::build(provider(), seg("shortcuts"), ver(1), "Shortcuts", |ui| {
        play_cmd = Some(ui.shortcut(ShortcutKey::Space, KeyModifiers::NONE, false, |ctx| {
            ctx.log.push("play");
            Reply::ok()
        }));
        ui.shortcut(ShortcutKey::Left, KeyModifiers::NONE, true, |ctx| {
            ctx.log.push("nudge");
            Reply::ok()
        });
        undo_cmd = Some(ui.shortcut_confirmed(
            ShortcutKey::Char(CharKey::new("z").unwrap()),
            KeyModifiers { ctrl: true, ..KeyModifiers::NONE },
            false,
            "Undo edit?",
            |ctx| {
                ctx.log.push("undo");
                Reply::ok()
            },
        ));
        ui.shortcut(
            ShortcutKey::F(FunctionKey::from_number(5).unwrap()),
            KeyModifiers { shift: true, ..KeyModifiers::NONE },
            false,
            |ctx| {
                ctx.log.push("f5");
                Reply::ok()
            },
        );
        ui.shortcut(
            ShortcutKey::Tab,
            KeyModifiers { ctrl: true, ..KeyModifiers::NONE },
            false,
            |ctx| {
                ctx.log.push("ctrl-tab");
                Reply::ok()
            },
        );
        ui.text("Timeline");
    });

    let doc = surface.document();
    assert_eq!(doc.shortcuts.len(), 5);
    assert_eq!(doc.shortcuts[0].key, ShortcutKey::Space);
    assert!(!doc.shortcuts[0].allow_repeat);
    assert_eq!(doc.shortcuts[0].command, *play_cmd.as_ref().unwrap().id());
    assert_eq!(doc.shortcuts[1].key, ShortcutKey::Left);
    assert!(doc.shortcuts[1].allow_repeat);
    assert_eq!(doc.shortcuts[2].command, *undo_cmd.as_ref().unwrap().id());
    assert!(doc.shortcuts[2].modifiers.ctrl);

    let undo_decl = doc.commands.iter().find(|c| &c.id == undo_cmd.as_ref().unwrap().id()).unwrap();
    assert_eq!(undo_decl.payload_schema.as_str(), "gamecult.thing.empty.v1");
    assert_eq!(undo_decl.confirm.as_deref(), Some("Undo edit?"));

    let mut ctx = Ctx::default();
    let res = surface.handle_invocation(
        &mut ctx,
        &make_invocation(doc, ver(1), play_cmd.as_ref().unwrap().id(), vec![], vec![]),
    );
    assert!(matches!(res.outcome(), Outcome::Completed(_)));
    assert_eq!(ctx.log, vec!["play"]);

    let bad_depth = surface.handle_invocation(
        &mut ctx,
        &make_invocation(doc, ver(1), play_cmd.as_ref().unwrap().id(), vec![], vec!["row-1".into()]),
    );
    assert!(matches!(bad_depth.outcome(), Outcome::Failed(_)));
}

#[test]
#[should_panic(expected = "Tab")]
fn shortcut_rejects_unmodified_tab() {
    let _ = ProviderSurface::<()>::build(provider(), seg("bad-tab"), ver(1), "BadTab", |ui| {
        ui.shortcut(ShortcutKey::Tab, KeyModifiers::NONE, false, |_| Reply::ok());
        ui.text("x");
    });
}

#[test]
#[should_panic(expected = "Tab")]
fn shortcut_rejects_shift_tab() {
    let _ = ProviderSurface::<()>::build(provider(), seg("bad-shift-tab"), ver(1), "BadShiftTab", |ui| {
        ui.shortcut(
            ShortcutKey::Tab,
            KeyModifiers { shift: true, ..KeyModifiers::NONE },
            false,
            |_| Reply::ok(),
        );
        ui.text("x");
    });
}

#[test]
#[should_panic(expected = "duplicate surface shortcut")]
fn shortcut_rejects_ascii_case_duplicate() {
    let _ = ProviderSurface::<()>::build(provider(), seg("dup-sc"), ver(1), "DupSc", |ui| {
        let mods = KeyModifiers { ctrl: true, ..KeyModifiers::NONE };
        ui.shortcut(ShortcutKey::Char(CharKey::new("z").unwrap()), mods, false, |_| Reply::ok());
        ui.shortcut(ShortcutKey::Char(CharKey::new("Z").unwrap()), mods, false, |_| Reply::ok());
        ui.text("x");
    });
}

#[test]
fn pointer_wheel_events_across_all_three_scopes_and_all_event_builders() {
    #[derive(Default)]
    struct Ctx {
        events: Vec<String>,
    }

    let state = StateHandle::<AuthoringDoc>::new("doc");
    let groups = StateHandle::<NestedGroup>::records();

    let mut root_ptr: Option<PointerHandle> = None;
    let mut root_whl: Option<WheelHandle> = None;
    let mut one_ptr: Option<PointerHandle> = None;
    let mut one_whl: Option<WheelHandle> = None;
    let mut many_ptr: Option<PointerHandle> = None;
    let mut many_whl: Option<WheelHandle> = None;

    let surface = ProviderSurface::<Ctx>::build(provider(), seg("interactive"), ver(1), "Interactive", |ui| {
        let rp = ui.on_pointer("root_ptr", |ctx, ev| {
            ctx.events.push(format!("root:ptr:{:?}:{},{}", ev.phase(), ev.local_x(), ev.local_y()));
            Reply::ok()
        });
        let rw = ui.on_wheel("root_whl", |ctx, ev| {
            ctx.events.push(format!("root:whl:{},{}", ev.delta_x(), ev.delta_y()));
            Reply::ok()
        });

        ui.box_styled_events(BoxStyle::default(), Paint::default(), NodeEvents::both(&rp, &rw), |ui| {
            ui.row_styled_events(BoxStyle::default(), Paint::default(), NodeEvents::pointer(&rp), |ui| {
                ui.text("row");
            });
            ui.column_styled_events(BoxStyle::default(), Paint::default(), NodeEvents::wheel(&rw), |ui| {
                ui.text("col");
            });
            ui.bento_styled_events(BoxStyle::default(), Paint::default(), NodeEvents::both(&rp, &rw), |ui| {
                ui.text("bento");
            });
            ui.path_events(
                120.0,
                40.0,
                vec![
                    PathOp::MoveTo(PathMoveTo { x: 0.0, y: 0.0 }),
                    PathOp::LineTo(PathLineTo { x: 120.0, y: 40.0 }),
                ],
                None,
                None,
                None,
                None,
                NodeEvents::pointer(&rp),
            );
            ui.plot_events(
                state.field(AuthoringDoc::SERIES),
                PlotMark::Line,
                None,
                None,
                None,
                None,
                Some(px(200.0)),
                Some(px(80.0)),
                NodeEvents::both(&rp, &rw),
            );

            ui.repeat(groups, NestedGroup::GROUP_ID, |row, group| {
                let p1 = row.on_pointer("lane_ptr", |ctx, key, ev| {
                    ctx.events.push(format!("one:{key}:ptr:{}", ev.x()));
                    Reply::ok()
                });
                let w1 = row.on_wheel("lane_whl", |ctx, key, ev| {
                    ctx.events.push(format!("one:{key}:whl:{}", ev.delta_y()));
                    Reply::ok()
                });
                row.box_styled_events(BoxStyle::default(), Paint::default(), NodeEvents::both(&p1, &w1), |lane| {
                    lane.repeat(group.collection(NestedGroup::CHILDREN), SlotItem::ITEM_KEY, |cell, _item| {
                        let p2 = cell.on_pointer("cell_ptr", |ctx, keys, ev| {
                            ctx.events.push(format!("many:{}:ptr:{}", keys.join("/"), ev.y()));
                            Reply::ok()
                        });
                        let w2 = cell.on_wheel("cell_whl", |ctx, keys, ev| {
                            ctx.events.push(format!("many:{}:whl:{}", keys.join("/"), ev.delta_x()));
                            Reply::ok()
                        });
                        cell.box_styled_events(BoxStyle::default(), Paint::default(), NodeEvents::both(&p2, &w2), |inner| {
                            inner.text("cell");
                        });
                        many_ptr = Some(p2);
                        many_whl = Some(w2);
                    });
                });
                one_ptr = Some(p1);
                one_whl = Some(w1);
            });
        });

        root_ptr = Some(rp);
        root_whl = Some(rw);
    });

    let doc = surface.document();
    let rp = root_ptr.unwrap();
    let rw = root_whl.unwrap();
    let p1 = one_ptr.unwrap();
    let w1 = one_whl.unwrap();
    let p2 = many_ptr.unwrap();
    let w2 = many_whl.unwrap();

    // Shared root handles produce ONE CommandDecl each even though attached to 6 nodes.
    assert_eq!(doc.commands.iter().filter(|c| &c.id == rp.id()).count(), 1);
    assert_eq!(doc.commands.iter().filter(|c| &c.id == rw.id()).count(), 1);
    for ptr_id in [rp.id(), p1.id(), p2.id()] {
        let decl = doc.commands.iter().find(|c| &c.id == ptr_id).unwrap();
        assert_eq!(decl.payload_schema.as_str(), PointerEventPayload::SCHEMA_NAME);
        assert!(decl.confirm.is_none());
        assert!(decl.captures.is_empty());
    }
    for whl_id in [rw.id(), w1.id(), w2.id()] {
        let decl = doc.commands.iter().find(|c| &c.id == whl_id).unwrap();
        assert_eq!(decl.payload_schema.as_str(), WheelEventPayload::SCHEMA_NAME);
        assert!(decl.confirm.is_none());
        assert!(decl.captures.is_empty());
    }

    // Verify all 6 event-bearing nodes carry the attached CommandRefs.
    let mut all_nodes = Vec::new();
    collect_nodes(&doc.root, &mut all_nodes);
    let path_node = all_nodes.iter().find_map(|n| match n { Node::Path(p) => Some(p), _ => None }).unwrap();
    assert_eq!(path_node.on_pointer, Some(rp.as_ref()));
    assert_eq!(path_node.on_wheel, None);
    let plot_node = all_nodes.iter().find_map(|n| match n { Node::Plot(p) => Some(p), _ => None }).unwrap();
    assert_eq!(plot_node.on_pointer, Some(rp.as_ref()));
    assert_eq!(plot_node.on_wheel, Some(rw.as_ref()));

    let ptr_payload = wire::encode_pointer_event(
        &PointerEventPayload::new(
            PointerPhase::Down,
            PointerButton::Primary,
            12.0,
            34.0,
            5.0,
            6.0,
            200.0,
            80.0,
            KeyModifiers::NONE,
            12.0,
            34.0,
            true,
            None,
        )
        .unwrap(),
    )
    .unwrap();
    let whl_payload = wire::encode_wheel_event(
        &WheelEventPayload::new(12.0, 34.0, 5.0, 6.0, 200.0, 80.0, 1.5, -2.5, WheelUnit::Lines, KeyModifiers::NONE)
            .unwrap(),
    )
    .unwrap();

    let make_ev_inv = |cmd: &CommandId, payload: RecordPayload, items: Vec<String>| {
        let mut inv = make_invocation(doc, ver(1), cmd, vec![], items);
        inv.payload = payload;
        inv
    };

    let mut ctx = Ctx::default();
    assert!(matches!(surface.handle_invocation(&mut ctx, &make_ev_inv(rp.id(), ptr_payload.clone(), vec![])).outcome(), Outcome::Completed(_)));
    assert!(matches!(surface.handle_invocation(&mut ctx, &make_ev_inv(rw.id(), whl_payload.clone(), vec![])).outcome(), Outcome::Completed(_)));
    assert!(matches!(surface.handle_invocation(&mut ctx, &make_ev_inv(p1.id(), ptr_payload.clone(), vec!["g1".into()])).outcome(), Outcome::Completed(_)));
    assert!(matches!(surface.handle_invocation(&mut ctx, &make_ev_inv(w1.id(), whl_payload.clone(), vec!["g1".into()])).outcome(), Outcome::Completed(_)));
    assert!(matches!(surface.handle_invocation(&mut ctx, &make_ev_inv(p2.id(), ptr_payload.clone(), vec!["g1".into(), "c9".into()])).outcome(), Outcome::Completed(_)));
    assert!(matches!(surface.handle_invocation(&mut ctx, &make_ev_inv(w2.id(), whl_payload.clone(), vec!["g1".into(), "c9".into()])).outcome(), Outcome::Completed(_)));

    assert_eq!(
        ctx.events,
        vec![
            "root:ptr:Down:5,6",
            "root:whl:1.5,-2.5",
            "one:g1:ptr:12",
            "one:g1:whl:-2.5",
            "many:g1/c9:ptr:34",
            "many:g1/c9:whl:1.5",
        ]
    );

    // Decode errors fail closed with CommandResult::Failed without invoking handler.
    let before_len = ctx.events.len();
    let wrong_schema = surface.handle_invocation(&mut ctx, &make_ev_inv(rp.id(), whl_payload.clone(), vec![]));
    assert!(matches!(wrong_schema.outcome(), Outcome::Failed(_)));

    let empty_bytes = surface.handle_invocation(
        &mut ctx,
        &make_ev_inv(rp.id(), RecordPayload { schema: SchemaId::new(PointerEventPayload::SCHEMA_NAME), bytes: vec![] }, vec![]),
    );
    assert!(matches!(empty_bytes.outcome(), Outcome::Failed(_)));

    let malformed_bytes = surface.handle_invocation(
        &mut ctx,
        &make_ev_inv(rw.id(), RecordPayload { schema: SchemaId::new(WheelEventPayload::SCHEMA_NAME), bytes: vec![0x9a, 0x01] }, vec![]),
    );
    assert!(matches!(malformed_bytes.outcome(), Outcome::Failed(_)));

    // Non-finite float (NaN) patched into encoded bytes fails closed.
    let mut nan_bytes = ptr_payload.bytes.clone();
    let needle = [0xcb_u8, 0x40, 0x28, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]; // 12.0_f64
    let pos = nan_bytes.windows(needle.len()).position(|w| w == needle).expect("encoded 12.0");
    nan_bytes[pos + 1] = 0x7f;
    nan_bytes[pos + 2] = 0xf8;
    let nan_res = surface.handle_invocation(
        &mut ctx,
        &make_ev_inv(rp.id(), RecordPayload { schema: SchemaId::new(PointerEventPayload::SCHEMA_NAME), bytes: nan_bytes }, vec![]),
    );
    assert!(matches!(nan_res.outcome(), Outcome::Failed(_)));

    let mut trailing = ptr_payload.bytes.clone();
    trailing.push(0x00);
    let trailing_res = surface.handle_invocation(
        &mut ctx,
        &make_ev_inv(rp.id(), RecordPayload { schema: SchemaId::new(PointerEventPayload::SCHEMA_NAME), bytes: trailing }, vec![]),
    );
    assert!(matches!(trailing_res.outcome(), Outcome::Failed(_)));

    assert_eq!(ctx.events.len(), before_len);
}

#[test]
#[should_panic(expected = "different ProviderSurface")]
fn pointer_handle_cannot_be_attached_across_surfaces() {
    let mut foreign: Option<PointerHandle> = None;
    let _ = ProviderSurface::<()>::build(provider(), seg("s1"), ver(1), "S1", |ui| {
        foreign = Some(ui.on_pointer("p", |_, _| Reply::ok()));
        ui.text("a");
    });
    let h = foreign.unwrap();
    let _ = ProviderSurface::<()>::build(provider(), seg("s2"), ver(1), "S2", |ui| {
        ui.box_styled_events(BoxStyle::default(), Paint::default(), NodeEvents::pointer(&h), |ui| {
            ui.text("b");
        });
    });
}

#[test]
#[should_panic(expected = "repeat depth")]
fn pointer_handle_cannot_be_attached_at_mismatched_repeat_depth() {
    let groups = StateHandle::<NestedGroup>::records();
    let _ = ProviderSurface::<()>::build(provider(), seg("bad-depth"), ver(1), "BadDepth", |ui| {
        let root_ptr = ui.on_pointer("p", |_, _| Reply::ok());
        ui.repeat(groups, NestedGroup::GROUP_ID, |row, _| {
            row.box_styled_events(BoxStyle::default(), Paint::default(), NodeEvents::pointer(&root_ptr), |ui| {
                ui.text("item");
            });
        });
    });
}

#[test]
fn authoring_hit_mode_helpers_set_node_common_hit_mode() {
    let surface = ProviderSurface::<()>::build(provider(), seg("hit-modes"), ver(1), "HitModes", |ui| {
        ui.column(|col| {
            col.text("auto");
            col.text("ghost");
            col.hit_mode(thing_contract::HitMode::Ignore);
            col.box_styled_events(BoxStyle::default(), Paint::default(), NodeEvents::none(), |drop| {
                drop.text("drop-label");
            });
            col.hit_mode(thing_contract::HitMode::DropTarget);
            col.button_with(
                ButtonOptions::new("DropBtn").hit_mode(thing_contract::HitMode::DropTarget),
                (),
                |_, ()| Reply::ok(),
            );
        });
    });

    let Node::Box(root) = &surface.document().root else { panic!("expected root box") };
    assert_eq!(root.common.hit_mode, thing_contract::HitMode::Auto);
    assert_eq!(root.children.len(), 4);
    let Node::Text(auto_t) = &root.children[0] else { panic!("expected text") };
    assert_eq!(auto_t.common.hit_mode, thing_contract::HitMode::Auto);
    let Node::Text(ghost_t) = &root.children[1] else { panic!("expected text") };
    assert_eq!(ghost_t.common.hit_mode, thing_contract::HitMode::Ignore);
    let Node::Box(drop_b) = &root.children[2] else { panic!("expected box") };
    assert_eq!(drop_b.common.hit_mode, thing_contract::HitMode::DropTarget);
    let Node::Button(btn) = &root.children[3] else { panic!("expected button") };
    assert_eq!(btn.common.hit_mode, thing_contract::HitMode::DropTarget);
}
}
