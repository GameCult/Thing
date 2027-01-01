//! Resolve: expansion, refusal and placeholder, the closed diagnostics, `thing.std`, and the
//! f09 golden. `THING_BLESS=1` on `f09_expands` rewrites the golden through `golden::check`.

use std::path::PathBuf;

use thing_contract::*;
use thing_core::diagnostic::Code;
use thing_core::port::{Address, StatePort};
use thing_core::resolve::{Limits, Resolution, resolve, std as thing_std};
use thing_testkit::build::*;
use thing_testkit::fixture::Fixture;
use thing_testkit::golden;
use thing_testkit::mem_state::{Call, MemState};
use thing_testkit::store;

const PUB: &str = "pub.t";

/// Room for a test that clones, prints or compares a deep Node: the contract's derived Clone, Debug
/// and PartialEq cost about 12 KiB of debug stack per level, so a 256-level tree overflows a default
/// thread outside resolve (reported as thing2:cut_report:cut-bind-pin.h1). The tests that run resolve
/// itself on a default thread do not use this.
fn with_room(work: impl FnOnce()) {
    stacker::grow(64 * 1024 * 1024, work);
}

fn surface(root: Node, commands: &[&str]) -> SurfaceDocument {
    SurfaceDocument {
        provider_id: "provider.t".into(),
        label: seg("main"),
        version: ver(1),
        title: "t".into(),
        root,
        commands: commands
            .iter()
            .map(|id| CommandDecl {
                id: (*id).into(),
                payload_schema: "gamecult.thing3.test.cmd.v1".into(),
                captures: vec![],
                confirm: None,
            })
            .collect(),
            shortcuts: vec![],
            styles: None,
    }
}

fn composition(name: &str, params: &[(&str, ParamKind)], body: Node) -> CompositionDocument {
    CompositionDocument {
        publisher: PUB.into(),
        name: seg(name),
        version: ver(1),
        params: params.iter().map(|(name, kind)| ParamDecl { name: (*name).into(), kind: kind.clone() }).collect(),
        body,
    }
}

fn reference(name: &str) -> CompositionRef {
    CompositionRef { publisher: PUB.into(), name: seg(name), version: ver(1) }
}

fn use_of(id: &str, name: &str, args: Vec<Arg>) -> Node {
    Node::Use(UseNode { common: common(id), composition: reference(name), args })
}

fn text_arg(name: &str, value: &str) -> Arg {
    Arg { name: name.into(), value: Box::new(ArgValue::Text(TextArg { value: value.into() })) }
}

fn slot_arg(name: &str, nodes: Vec<Node>) -> Arg {
    Arg { name: name.into(), value: Box::new(ArgValue::Slot(SlotArg { nodes })) }
}

fn command_arg(name: &str, id: &str) -> Arg {
    Arg { name: name.into(), value: Box::new(ArgValue::Command(CommandArg { command: command(id) })) }
}

fn param_text(id: &str, name: &str) -> Node {
    Node::Text(TextNode {
        common: common(id),
        content: ValString::Param(param(name)),
        style_token: "body".into(),
        wrap: false,
        max_lines: None,
        selectable: false,
        axes: vec![],
        features: vec![],
        palette: None,
        ellipsis: None,
        spans: None,
    })
}

fn button(id: &str, on_activate: CommandRef) -> Node {
    Node::Button(ButtonNode { common: common(id), content: vec![], on_activate, enabled: lit_bool(true), active: None, tooltip_node: None, arg: None })
}

fn slot(name: &str) -> Node {
    Node::Slot(SlotNode { param: param(name) })
}

fn repeat(id: &str, template: Node) -> Node {
    Node::Repeat(RepeatNode {
        common: common(id),
        collection: CollectionSource::Records(RecordsSource {
            provider: None,
            schema: "gamecult.thing3.test.row.v1".into(),
            key_prefix: "row-".into(),
        }),
        key_member: path(&["id"]),
        template: std::boxed::Box::new(template),
    })
}

fn state_with(compositions: &[CompositionDocument]) -> MemState {
    let mut state = MemState::new();
    for composition in compositions {
        state.put(PUB, composition);
    }
    state
}

fn run(document: &SurfaceDocument, state: &MemState) -> Resolution {
    resolve(document, state, &Limits::default())
}

fn comp_address(name: &str) -> Address {
    Address {
        provider: PUB.into(),
        schema: CompositionDocument::SCHEMA_NAME.into(),
        key: reference(name).record_key(),
    }
}

fn kids(node: &Node) -> &[Node] {
    match node {
        Node::Box(b) => &b.children,
        Node::Button(b) => &b.content,
        Node::Overlay(o) => &o.children,
        Node::Repeat(r) => std::slice::from_ref(&*r.template),
        _ => &[],
    }
}

fn id_of(node: &Node) -> &str {
    match node {
        Node::Box(n) => n.common.id.as_str(),
        Node::Text(n) => n.common.id.as_str(),
        Node::Image(n) => n.common.id.as_str(),
        Node::Button(n) => n.common.id.as_str(),
        Node::Toggle(n) => n.common.id.as_str(),
        Node::Slider(n) => n.common.id.as_str(),
        Node::TextInput(n) => n.common.id.as_str(),
        Node::Select(n) => n.common.id.as_str(),
        Node::Repeat(n) => n.common.id.as_str(),
        Node::Overlay(n) => n.common.id.as_str(),
        Node::Plot(n) => n.common.id.as_str(),
        Node::Embed(n) => n.common.id.as_str(),
        Node::Use(n) => n.common.id.as_str(),
        Node::Path(n) => n.common.id.as_str(),
        Node::Slot(_) => "<slot>",
    }
}

fn ids(node: &Node, out: &mut Vec<String>) {
    out.push(id_of(node).to_string());
    kids(node).iter().for_each(|child| ids(child, out));
}

fn all_ids(resolution: &Resolution) -> Vec<String> {
    let mut out = Vec::new();
    ids(&resolution.tree.as_ref().expect("a tree").document().root, &mut out);
    out
}

fn find<'a>(node: &'a Node, id: &str) -> Option<&'a Node> {
    if id_of(node) == id {
        return Some(node);
    }
    kids(node).iter().find_map(|child| find(child, id))
}

fn node_of<'a>(resolution: &'a Resolution, id: &str) -> &'a Node {
    find(&resolution.tree.as_ref().expect("a tree").document().root, id).unwrap_or_else(|| panic!("no node {id}"))
}

/// The one diagnostic, with its code, node and a word its detail must carry.
fn only(resolution: &Resolution, code: Code, node: Option<&str>, detail: &str) {
    assert_eq!(resolution.diagnostics.len(), 1, "{:?}", resolution.diagnostics);
    let found = &resolution.diagnostics[0];
    assert_eq!(found.code, code, "{found:?}");
    assert_eq!(found.node.as_deref(), node, "{found:?}");
    assert!(found.detail.contains(detail), "{found:?} lacks '{detail}'");
}

fn fixture_resolution(fixture: Fixture, label: &str) -> Resolution {
    let (set, state) = (fixture.load(), MemState::from_fixture(fixture));
    let document = set.surfaces.iter().find(|surface| surface.label.as_str() == label).unwrap();
    run(document, &state)
}

#[test]
fn f09_expands() {
    with_room(f09_expands_body);
}

fn f09_expands_body() {
    let set = Fixture::F09CompositionStack.load();
    let state = MemState::from_fixture(Fixture::F09CompositionStack);
    let resolution = run(&set.surfaces[0], &state);
    assert_eq!(resolution.diagnostics, vec![]);
    let document = resolution.tree.as_ref().unwrap().document();

    // The std Use expands under its id; the outer card's root is the Use.
    let Node::Box(stat) = node_of(&resolution, "std-stat") else { panic!("std-stat is not a Box") };
    assert_eq!(stat.children.len(), 2);
    assert!(find(&document.root, "std-stat/stat-label").is_some());
    let Node::Box(outer) = node_of(&resolution, "outer-card") else { panic!("outer-card is not a Box") };
    assert_eq!(outer.common.visible, lit_bool(true));
    let Node::Text(title) = node_of(&resolution, "outer-card/card-title") else { panic!("not a Text") };
    assert_eq!(title.content, lit_text("Card"));
    let Node::Button(act) = node_of(&resolution, "outer-card/card-act") else { panic!("not a Button") };
    assert_eq!(act.on_activate, command("open"));
    assert_eq!(act.enabled, lit_bool(true));
    let Node::Repeat(rows) = node_of(&resolution, "outer-card/card-rows") else { panic!("not a Repeat") };
    let CollectionSource::Records(records) = &rows.collection else { panic!("not Records") };
    assert_eq!(records.provider.as_deref(), Some("provider.stack"));

    // The slot argument is the caller's inner card, placed after the button, keeping its ids.
    let ids = all_ids(&resolution);
    let at = |id: &str| ids.iter().position(|found| found == id).unwrap_or_else(|| panic!("no {id} in {ids:?}"));
    assert!(at("outer-card/card-act") < at("inner-card"));
    assert!(at("inner-card") < at("inner-card/card-title") && at("inner-card/card-title") < at("inner-note"));

    // No Param, no Slot, no absent provider survives.
    let debug = format!("{document:#?}");
    assert!(!debug.contains("Param(") && !debug.contains("Slot("), "a Param or Slot remains");
    assert!(!debug.contains("provider: None"));

    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens");
    let bytes = store::bytes(|cache| store::put_pinned(cache, &document.record_key(), document));
    golden::check_with_text(&dir, "resolve-f09-composition-stack", &bytes, &format!("{document:#?}\n"));
}

#[test]
fn an_undeclared_command_refuses_the_whole_document() {
    let resolution = fixture_resolution(Fixture::F10Hostile, "undeclared-command");
    assert!(resolution.tree.is_none());
    only(&resolution, Code::UndeclaredCommand, Some("go"), "missing");

    // A command passed through a Command argument is judged where it lands.
    let body = composition("c", &[("act", ParamKind::Command)], button("b", CommandRef::Param(param("act"))));
    let document = surface(boxed("root", vec![use_of("u", "c", vec![command_arg("act", "nope")])]), &["real"]);
    let resolution = run(&document, &state_with(&[body]));
    assert!(resolution.tree.is_none());
    only(&resolution, Code::UndeclaredCommand, Some("u"), "nope");
}

#[test]
fn a_duplicate_id_after_expansion_refuses_the_whole_document() {
    let resolution = fixture_resolution(Fixture::F10Hostile, "duplicate-id");
    assert!(resolution.tree.is_none());
    only(&resolution, Code::DuplicateNodeId, Some("dup-use/shared-id"), "twice");
}

#[test]
fn an_unresolved_use_is_a_placeholder_and_a_read() {
    let resolution = fixture_resolution(Fixture::F10Hostile, "unresolved-use");
    only(&resolution, Code::UnresolvedUse, Some("ghost-use"), "ghost");
    let Node::Use(ghost) = node_of(&resolution, "ghost-use") else { panic!("not a Use leaf") };
    assert!(ghost.args.is_empty());
    let wanted = Address {
        provider: "provider.hostile".into(),
        schema: CompositionDocument::SCHEMA_NAME.into(),
        key: ghost.composition.record_key(),
    };
    assert!(resolution.reads.contains(&wanted));
}

#[test]
fn a_refused_composition_is_not_absence() {
    let mut state = MemState::new();
    let bytes = store::payload(&surface(boxed("root", vec![]), &[]));
    state.put_raw(comp_address("c"), bytes);
    let document = surface(boxed("root", vec![use_of("u", "c", vec![])]), &[]);
    let resolution = run(&document, &state);
    assert!(resolution.tree.is_some());
    only(&resolution, Code::DecodeRefused, Some("u"), "pub.t.c.v1");
    assert!(resolution.reads.contains(&comp_address("c")));
}

#[test]
fn the_composition_record_must_be_the_one_the_use_names() {
    // Version 2's bytes sit at version 1's address; and a different name likewise.
    let mut v2 = composition("c", &[], boxed("c-root", vec![]));
    v2.version = ver(2);
    let other = composition("other", &[], boxed("c-root", vec![]));
    for wrong in [v2, other] {
        let mut state = MemState::new();
        state.put_raw(comp_address("c"), store::payload(&wrong));
        let resolution = run(&surface(boxed("root", vec![use_of("u", "c", vec![])]), &[]), &state);
        only(&resolution, Code::CompositionInvalid, Some("u"), "differs");
    }
}

#[test]
fn cycles_and_depth_end_in_a_placeholder() {
    let a = composition("a", &[], boxed("a-root", vec![use_of("to-b", "b", vec![])]));
    let b = composition("b", &[], boxed("b-root", vec![use_of("to-a", "a", vec![])]));
    let resolution = run(&surface(boxed("root", vec![use_of("u", "a", vec![])]), &[]), &state_with(&[a, b]));
    only(&resolution, Code::CompositionCycle, Some("u/to-b/to-a"), "itself");
    assert!(matches!(node_of(&resolution, "u/to-b/to-a"), Node::Use(leaf) if leaf.args.is_empty()));

    // A chain of 33 compositions: the 33rd Use is over the limit.
    let chain: Vec<CompositionDocument> = (1..=33)
        .map(|n| {
            let inner = if n < 33 { vec![use_of("next", &format!("c{}", n + 1), vec![])] } else { vec![] };
            composition(&format!("c{n}"), &[], boxed("body", inner))
        })
        .collect();
    let resolution = run(&surface(boxed("root", vec![use_of("u", "c1", vec![])]), &[]), &state_with(&chain));
    assert!(resolution.tree.is_some());
    assert_eq!(resolution.diagnostics.len(), 1);
    assert_eq!(resolution.diagnostics[0].code, Code::CompositionCycle);
    assert!(resolution.diagnostics[0].detail.contains("deep"));
}

fn limited(max_nodes: usize) -> Limits {
    Limits { max_nodes, ..Limits::default() }
}

fn refused_for_limit(resolution: &Resolution) {
    assert!(resolution.tree.is_none(), "{:?}", resolution.diagnostics);
    assert!(resolution.diagnostics.iter().any(|found| found.code == Code::ExpansionLimit), "{:?}", resolution.diagnostics);
}

#[test]
fn the_node_limit_is_exact_and_stops_a_doubling_expansion() {
    // Exactly the limit is taken, one over is refused.
    let flat = surface(boxed("root", (0..9).map(|n| text(&format!("t{n}"), "x")).collect()), &[]);
    let at_limit = resolve(&flat, &MemState::new(), &limited(10));
    assert_eq!(at_limit.diagnostics, vec![]);
    assert!(at_limit.tree.is_some());
    refused_for_limit(&resolve(&flat, &MemState::new(), &limited(9)));

    // A composition using the previous one twice, 30 levels: 2^30 nodes, which only an early stop
    // survives. The small limit keeps the work small; the refusal is the assertion.
    let mut chain = vec![composition("c0", &[], boxed("body", vec![]))];
    for n in 1..=30 {
        let below = format!("c{}", n - 1);
        let body = boxed("body", vec![use_of("l", &below, vec![]), use_of("r", &below, vec![])]);
        chain.push(composition(&format!("c{n}"), &[], body));
    }
    let document = surface(boxed("root", vec![use_of("u", "c30", vec![])]), &[]);
    refused_for_limit(&resolve(&document, &state_with(&chain), &limited(100)));

    // Seven levels are 255 nodes: over 100, under the default.
    let seven = surface(boxed("root", vec![use_of("u", "c7", vec![])]), &[]);
    refused_for_limit(&resolve(&seven, &state_with(&chain), &limited(100)));
    assert!(resolve(&seven, &state_with(&chain), &Limits::default()).tree.is_some());
}

#[test]
fn a_slot_placed_twice_per_level_is_counted_when_it_is_spliced() {
    // Each level places its slot twice around the level below: every level's expansion is counted
    // once, so only the splice count sees the doubling.
    let doubling = composition("c", &[("body", ParamKind::Slot)], boxed("b", vec![slot("body"), slot("body")]));
    let mut nested = text("leaf", "x");
    for level in 0..12 {
        nested = use_of(&format!("u{level}"), "c", vec![slot_arg("body", vec![nested])]);
    }
    let document = surface(boxed("root", vec![nested]), &[]);
    refused_for_limit(&resolve(&document, &state_with(&[doubling]), &limited(1000)));
}

#[test]
fn a_tree_deeper_than_the_limit_is_refused() {
    with_room(a_tree_deeper_than_the_limit_is_refused_body);
}

fn a_tree_deeper_than_the_limit_is_refused_body() {
    let mut deep = boxed("leaf", vec![]);
    for level in 0..257 {
        deep = boxed(&format!("level-{level}"), vec![deep]);
    }
    refused_for_limit(&run(&surface(deep, &[]), &MemState::new()));

    // A slot's nodes stand deeper in the body than they did in the caller: expand sees 60 and 200
    // levels, the finished tree about 265. (The body is a stored record, whose own nesting is bounded.)
    let chain = |levels: usize, inner: Vec<Node>, tag: &str| {
        let mut node = boxed(&format!("{tag}-bottom"), inner);
        for level in 0..levels {
            node = boxed(&format!("{tag}-{level}"), vec![node]);
        }
        node
    };
    let body = composition("c", &[("body", ParamKind::Slot)], chain(60, vec![slot("body")], "b"));
    let argument = slot_arg("body", vec![chain(200, vec![], "a")]);
    let document = surface(boxed("root", vec![use_of("u", "c", vec![argument])]), &[]);
    let resolution = run(&document, &state_with(&[body]));
    refused_for_limit(&resolution);
    assert!(resolution.diagnostics.iter().any(|found| found.detail.contains("deeper")));
}

#[test]
fn argument_and_body_faults_each_leave_a_placeholder_naming_the_case() {
    let text_body = || boxed("b", vec![param_text("t", "x")]);
    let t = || [("x", ParamKind::Text)];
    let cases: Vec<(&str, CompositionDocument, Vec<Arg>, &str)> = vec![
        ("missing argument", composition("c", &t(), text_body()), vec![], "has no argument"),
        (
            "extra argument",
            composition("c", &t(), text_body()),
            vec![text_arg("x", "a"), text_arg("y", "b")],
            "names no param",
        ),
        ("duplicate argument", composition("c", &t(), text_body()), vec![text_arg("x", "a"), text_arg("x", "b")], "twice"),
        (
            "duplicate param",
            composition("c", &[("x", ParamKind::Text), ("x", ParamKind::Text)], text_body()),
            vec![text_arg("x", "a")],
            "declares param 'x' twice",
        ),
        (
            "arm differs from kind",
            composition("c", &t(), text_body()),
            vec![Arg { name: "x".into(), value: Box::new(ArgValue::Number(NumberArg { value: fin(1.0) })) }],
            "is a Number but the param is a Text",
        ),
        ("param names nothing", composition("c", &t(), boxed("b", vec![param_text("t", "zz")])), vec![text_arg("x", "a")], "does not declare"),
        (
            "param of the wrong kind",
            composition("c", &[("x", ParamKind::Number)], boxed("b", vec![param_text("t", "x")])),
            vec![Arg { name: "x".into(), value: Box::new(ArgValue::Number(NumberArg { value: fin(1.0) })) }],
            "used as text",
        ),
        (
            "literal command in a body",
            composition("c", &[], boxed("b", vec![button("go", command("real"))])),
            vec![],
            "composition takes its commands",
        ),
        (
            "root visibility",
            composition("c", &[], Node::Box(BoxNode { common: NodeCommon { visible: lit_bool(false), ..common("b") }, ..match boxed("b", vec![]) { Node::Box(b) => b, _ => unreachable!() } })),
            vec![],
            "visible",
        ),
    ];
    for (name, composition, args, detail) in cases {
        let document = surface(boxed("root", vec![use_of("u", "c", args)]), &["real"]);
        let resolution = run(&document, &state_with(&[composition]));
        assert!(resolution.tree.is_some(), "{name}");
        only(&resolution, Code::CompositionInvalid, Some("u"), detail);
        assert!(matches!(node_of(&resolution, "u"), Node::Use(leaf) if leaf.args.is_empty()), "{name}");
    }
}

#[test]
fn a_param_outside_a_composition_refuses_the_whole_document() {
    let resolution = run(&surface(boxed("root", vec![param_text("t", "x")]), &[]), &MemState::new());
    assert!(resolution.tree.is_none());
    only(&resolution, Code::UnboundParam, Some("t"), "param 'x'");
    let resolution = run(&surface(boxed("root", vec![button("b", CommandRef::Param(param("x")))]), &[]), &MemState::new());
    only(&resolution, Code::UnboundParam, Some("b"), "param 'x'");
}

#[test]
fn ids_survive_a_republish_and_follow_sibling_order() {
    let set = Fixture::F09CompositionStack.load();
    let state = MemState::from_fixture(Fixture::F09CompositionStack);
    let one = run(&set.surfaces[0], &state);
    let mut republished = set.surfaces[0].clone();
    republished.version = ver(2);
    assert_eq!(all_ids(&run(&republished, &state)), all_ids(&one));

    // Swapping two siblings moves their ids and renames none.
    let Node::Box(root) = &mut republished.root else { unreachable!() };
    root.children.swap(0, 1);
    let swapped = all_ids(&run(&republished, &state));
    assert_ne!(swapped, all_ids(&one));
    let (mut left, mut right) = (swapped, all_ids(&one));
    left.sort();
    right.sort();
    assert_eq!(left, right);
}

#[test]
fn thing_std_is_compiled_in_and_never_read() {
    // A provider's own `thing.std` stat is never asked for, so it cannot shadow core's.
    let mut state = MemState::new();
    let shadow = CompositionDocument {
        publisher: thing_std::PUBLISHER.into(),
        name: seg("stat"),
        version: ver(1),
        params: vec![],
        body: boxed("shadow", vec![]),
    };
    state.put(thing_std::PUBLISHER, &shadow);
    let used = Node::Use(UseNode {
        common: common("s"),
        composition: CompositionRef { publisher: thing_std::PUBLISHER.into(), name: seg("stat"), version: ver(1) },
        args: vec![
            text_arg("label", "L"),
            Arg { name: "value".into(), value: Box::new(ArgValue::Bind(item_bind(path(&["v"])))) },
        ],
    });
    let resolution = run(&surface(boxed("root", vec![used]), &[]), &state);
    assert_eq!(resolution.diagnostics, vec![]);
    assert!(find(&resolution.tree.as_ref().unwrap().document().root, "s/stat-label").is_some());
    assert!(resolution.reads.is_empty());
    let touched = |call: &Call| matches!(call, Call::Read(address) if address.provider.as_str() == thing_std::PUBLISHER);
    assert!(!state.calls().iter().any(touched));

    // A std name nobody compiled in is unresolved, and still not read.
    let ghost = Node::Use(UseNode {
        common: common("g"),
        composition: CompositionRef { publisher: thing_std::PUBLISHER.into(), name: seg("nope"), version: ver(1) },
        args: vec![],
    });
    let resolution = run(&surface(boxed("root", vec![ghost]), &[]), &state);
    only(&resolution, Code::UnresolvedUse, Some("g"), "nope");
    assert!(resolution.reads.is_empty());
}

#[test]
fn every_std_composition_expands_with_literal_shaped_arguments() {
    for composition in thing_std::all() {
        let args: Vec<Arg> = composition
            .params
            .iter()
            .map(|decl| {
                let value = match decl.kind {
                    ParamKind::Text => ArgValue::Text(TextArg { value: "x".into() }),
                    ParamKind::Number => ArgValue::Number(NumberArg { value: fin(1.0) }),
                    ParamKind::Bool => ArgValue::Bool(BoolArg { value: true }),
                    ParamKind::Bind => ArgValue::Bind(item_bind(path(&["v"]))),
                    ParamKind::Collection => ArgValue::Collection(CollectionArg {
                        source: CollectionSource::Member(item_bind(path(&["v"]))),
                    }),
                    ParamKind::Command => ArgValue::Command(CommandArg { command: command("real") }),
                    ParamKind::Slot => ArgValue::Slot(SlotArg { nodes: vec![text("note", "n")] }),
                    ParamKind::Color => ArgValue::Color(ColorArg { value: ColorRef::Rgba(rgba_u8(255, 255, 255, 255)) }),
                    ParamKind::Dimension => ArgValue::Dimension(DimensionArg { value: px(10.0) }),
                    ParamKind::Opacity => ArgValue::Opacity(OpacityArg { value: opacity(1.0) }),
                };
                Arg { name: decl.name.clone(), value: Box::new(value) }
            })
            .collect();
        let used = Node::Use(UseNode {
            common: common("u"),
            composition: CompositionRef { publisher: composition.publisher.clone(), name: composition.name.clone(), version: composition.version },
            args,
        });
        let resolution = run(&surface(boxed("root", vec![used]), &["real"]), &MemState::new());
        assert_eq!(resolution.diagnostics, vec![], "{}", composition.name.as_str());
        let debug = format!("{:?}", resolution.tree.unwrap().document());
        assert!(!debug.contains("Param(") && !debug.contains("Slot("), "{}", composition.name.as_str());
    }
}

#[test]
fn every_fixture_resolves_without_panic_to_nothing_or_unique_ids() {
    for fixture in Fixture::ALL {
        let (set, state) = (fixture.load(), MemState::from_fixture(fixture));
        for document in &set.surfaces {
            let resolution = run(document, &state);
            if resolution.tree.is_some() {
                let mut found = all_ids(&resolution);
                let before = found.len();
                found.sort();
                found.dedup();
                assert_eq!(found.len(), before, "{} {}", fixture.file_name(), document.label.as_str());
            }
        }
    }
}

#[test]
fn slot_arguments_are_spliced_where_the_body_places_them() {
    // A body that places its slot twice repeats the caller's ids.
    let twice = composition("c", &[("body", ParamKind::Slot)], boxed("b", vec![slot("body"), slot("body")]));
    let document = surface(boxed("root", vec![use_of("u", "c", vec![slot_arg("body", vec![text("note", "n")])])]), &[]);
    let resolution = run(&document, &state_with(&[twice]));
    assert!(resolution.tree.is_none());
    only(&resolution, Code::DuplicateNodeId, Some("note"), "twice");

    // A body passes its own slot argument on to a composition it uses.
    let inner = composition("inner", &[("body", ParamKind::Slot)], boxed("ib", vec![slot("body")]));
    let outer = composition(
        "outer",
        &[("body", ParamKind::Slot)],
        boxed("ob", vec![use_of("in", "inner", vec![slot_arg("body", vec![slot("body")])])]),
    );
    let document = surface(boxed("root", vec![use_of("u", "outer", vec![slot_arg("body", vec![text("note", "n")])])]), &[]);
    let resolution = run(&document, &state_with(&[inner, outer]));
    assert_eq!(resolution.diagnostics, vec![]);
    assert_eq!(all_ids(&resolution), ["root", "u", "u/in", "note"]);
}

#[test]
fn a_slot_stands_only_in_a_child_list_of_a_composition_body() {
    // Outside any composition: the surface root, a surface's child list, under a non-body node,
    // and in a slot argument of a surface-level Use.
    let unbound = [
        ("the surface root", slot("body")),
        ("a surface child list", boxed("root", vec![slot("body")])),
        ("under a Repeat template", boxed("root", vec![repeat("rows", boxed("row", vec![slot("body")]))])),
        ("a surface-level slot argument", boxed("root", vec![use_of("u", "c", vec![slot_arg("body", vec![slot("body")])])])),
    ];
    let c = composition("c", &[("body", ParamKind::Slot)], boxed("b", vec![slot("body")]));
    let state = state_with(std::slice::from_ref(&c));
    for (place, root) in unbound {
        let resolution = run(&surface(root, &[]), &state);
        assert!(resolution.tree.is_none(), "{place}");
        assert!(resolution.diagnostics.iter().all(|found| found.code == Code::UnboundParam), "{place}");
        assert!(!resolution.diagnostics.is_empty(), "{place}");
    }

    // In a body, anywhere but a child list: the template of a Repeat, or the body root.
    let template = composition("t", &[("body", ParamKind::Slot)], boxed("b", vec![repeat("rows", slot("body"))]));
    let root_slot = composition("r", &[("body", ParamKind::Slot)], slot("body"));
    for (name, bad) in [("t", template), ("r", root_slot)] {
        let document = surface(boxed("root", vec![use_of("u", name, vec![slot_arg("body", vec![text("note", "n")])])]), &[]);
        let resolution = run(&document, &state_with(&[bad]));
        assert!(resolution.tree.is_some(), "{name}");
        only(&resolution, Code::CompositionInvalid, Some("u"), "child list");
    }
}

#[test]
fn resolve_reads_only_through_read() {
    let set = Fixture::F09CompositionStack.load();
    let state = MemState::from_fixture(Fixture::F09CompositionStack);
    run(&set.surfaces[0], &state);
    assert!(state.calls().iter().all(|call| matches!(call, Call::Read(_))));
    let _: &dyn StatePort = &state;
}

#[test]
fn an_anchor_in_a_body_follows_the_expanded_ids() {
    let overlay = |anchor: &str| {
        Node::Overlay(OverlayNode {
            common: common("pop"),
            anchor: Anchor::Node(AnchorNode { node: nid(anchor) }),
            modal: false,
            dismiss: CommandRef::Param(param("dismiss")),
            children: vec![],
        })
    };
    let body = boxed("b", vec![text("target", "t"), overlay("target"), {
        let Node::Overlay(root_anchored) = overlay("b") else { unreachable!() };
        Node::Overlay(OverlayNode { common: common("pop-root"), ..root_anchored })
    }]);
    let document = surface(boxed("root", vec![use_of("u", "c", vec![command_arg("dismiss", "real")])]), &["real"]);
    let resolution = run(&document, &state_with(&[composition("c", &[("dismiss", ParamKind::Command)], body)]));
    assert_eq!(resolution.diagnostics, vec![]);
    for (id, target) in [("u/pop", "u/target"), ("u/pop-root", "u")] {
        let Node::Overlay(found) = node_of(&resolution, id) else { panic!("not an Overlay") };
        assert_eq!(found.anchor, Anchor::Node(AnchorNode { node: nid(target) }), "{id}");
    }
}

fn root_common_of(resolution: &Resolution, id: &str) -> NodeCommon {
    let Node::Box(found) = node_of(resolution, id) else { panic!("not a Box") };
    found.common.clone()
}

#[test]
fn the_expanded_root_takes_the_uses_visibility_and_label() {
    let flag = |provider: Option<&str>| Bind {
        source: StateSource::Record(StateRef {
            provider: provider.map(str::to_string),
            schema: "gamecult.thing3.test.flag.v1".into(),
            key: "shown".into(),
        }),
        member: path(&["on"]),
        format: None,
        transform: None,
    };
    let labelled = |label: Option<ValString>| {
        let Node::Box(mut root) = boxed("b", vec![]) else { unreachable!() };
        root.common.a11y_label = label;
        Node::Box(root)
    };
    let used = |visible: ValBool, label: Option<ValString>, args: Vec<Arg>| {
        Node::Use(UseNode {
            common: NodeCommon {
                id: nid("u"),
                visible,
                opacity: lit_opacity(1.0),
                a11y_label: label,
                tooltip: None,
                hit_mode: thing_contract::HitMode::Auto,
                cursor: CursorIcon::Default,
                states: None,
                translate: None,
                z_order: None,
                drag: None,
                selected: None,
                style_class: None,
            },
            composition: reference("c"),
            args,
        })
    };
    let run_one = |body: Node, params: &[(&str, ParamKind)], used: Node| {
        run(&surface(boxed("root", vec![used]), &[]), &state_with(&[composition("c", params, body)]))
    };

    // The Use's bound visibility and its label win over the body root's label.
    let resolution = run_one(
        labelled(Some(lit_text("body label"))),
        &[],
        used(ValBool::Bind(flag(None)), Some(lit_text("use label")), vec![]),
    );
    assert_eq!(resolution.diagnostics, vec![]);
    let common = root_common_of(&resolution, "u");
    assert_eq!(common.visible, ValBool::Bind(flag(Some("provider.t"))));
    assert_eq!(common.a11y_label, Some(lit_text("use label")));

    // Without a Use label the body root's own label stands, a Param of it substituted.
    let resolution = run_one(
        labelled(Some(ValString::Param(param("lbl")))),
        &[("lbl", ParamKind::Text)],
        used(lit_bool(true), None, vec![text_arg("lbl", "from arg")]),
    );
    assert_eq!(root_common_of(&resolution, "u").a11y_label, Some(lit_text("from arg")));
    let resolution = run_one(labelled(None), &[], used(lit_bool(true), None, vec![]));
    assert_eq!(root_common_of(&resolution, "u").a11y_label, None);

    // A literal false on the Use hides the expansion.
    let resolution = run_one(labelled(None), &[], used(lit_bool(false), None, vec![]));
    assert_eq!(root_common_of(&resolution, "u").visible, lit_bool(false));
}

#[test]
fn a_param_left_in_any_position_outside_a_composition_refuses() {
    let slider = Node::Slider(SliderNode {
        common: common("s"),
        min: fin(0.0),
        max: fin(1.0),
        step: non_neg(0.1),
        value: ValFiniteF64::Param(param("n")),
        commit: command("real"),
        on_scrub: None,
        enabled: None,
    });
    let enabled = Node::Button(ButtonNode {
        common: common("b"),
        content: vec![],
        on_activate: command("real"),
        enabled: ValBool::Param(param("on")),
        active: None,
        tooltip_node: None,
        arg: None,
    });
    let Node::Repeat(mut rows) = repeat("r", text("row", "x")) else { unreachable!() };
    rows.collection = CollectionSource::Param(param("rows"));
    let Node::Text(mut shown) = text("t", "x") else { unreachable!() };
    shown.common.visible = ValBool::Param(param("v"));
    let cases = [("number", slider), ("bool", enabled), ("collection", Node::Repeat(rows)), ("visible", Node::Text(shown))];
    for (name, node) in cases {
        let resolution = run(&surface(boxed("root", vec![node]), &["real"]), &MemState::new());
        assert!(resolution.tree.is_none(), "{name}");
        assert_eq!(resolution.diagnostics.len(), 1, "{name}");
        assert_eq!(resolution.diagnostics[0].code, Code::UnboundParam, "{name}");
    }
}

#[test]
fn an_absent_provider_is_the_surfaces_in_select_and_plot_too() {
    let bind = |key: &str| Bind {
        source: StateSource::Record(StateRef {
            provider: None,
            schema: "gamecult.thing3.test.row.v1".into(),
            key: key.into(),
        }),
        member: path(&["v"]),
        format: None,
        transform: None,
    };
    let select = Node::Select(SelectNode {
        common: common("sel"),
        options: OptionList::Bound(BoundOptions {
            collection: CollectionSource::Records(RecordsSource {
                provider: None,
                schema: "gamecult.thing3.test.row.v1".into(),
                key_prefix: "row-".into(),
            }),
            value_member: path(&["id"]),
            label_member: path(&["name"]),
        }),
        value: bind("a"),
        on_change: command("real"),
        enabled: None,
    });
    let plot = Node::Plot(PlotNode {
        common: common("plot"),
        series: bind("b"),
        mark: PlotMark::Line,
        x_min: None,
        x_max: None,
        y_min: None,
        y_max: None,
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
    });
    let resolution = run(&surface(boxed("root", vec![select, plot]), &["real"]), &MemState::new());
    assert_eq!(resolution.diagnostics, vec![]);
    let debug = format!("{:?}", resolution.tree.unwrap().document());
    assert!(!debug.contains("provider: None"));
    // The surface's own provider id, then the options collection, the select value and the series.
    assert_eq!(debug.matches("provider.t").count(), 4);
}

#[test]
fn duplicate_ids_are_found_under_every_container_and_on_a_placeholder() {
    let overlay = |child: Node| {
        Node::Overlay(OverlayNode {
            common: common("pop"),
            anchor: Anchor::Viewport,
            modal: false,
            dismiss: command("real"),
            children: vec![child],
        })
    };
    let button = Node::Button(ButtonNode {
        common: common("btn"),
        content: vec![text("d", "x")],
        on_activate: command("real"),
        enabled: lit_bool(true),
        active: None,
        tooltip_node: None,
        arg: None,
    });
    let cases = [
        ("repeat template", repeat("rows", text("d", "x"))),
        ("overlay children", overlay(text("d", "x"))),
        ("button content", button),
        ("a placeholder's id", use_of("d", "ghost", vec![])),
    ];
    for (name, other) in cases {
        let document = surface(boxed("root", vec![text("d", "first"), other]), &["real"]);
        let resolution = run(&document, &MemState::new());
        assert!(resolution.tree.is_none(), "{name}");
        let duplicates: Vec<_> =
            resolution.diagnostics.iter().filter(|found| found.code == Code::DuplicateNodeId).collect();
        assert_eq!(duplicates.len(), 1, "{name}: {:?}", resolution.diagnostics);
        assert_eq!(duplicates[0].node.as_deref(), Some("d"), "{name}");
    }
}

#[test]
fn a_failed_body_leaves_only_its_own_diagnostic() {
    // The ghost Use in the body is reported by the expansion, then the body fails on its Param:
    // the whole body is replaced, so its partial diagnostics go with it.
    let body = composition("c", &[], boxed("b", vec![use_of("ghost-use", "ghost", vec![]), param_text("t", "zz")]));
    let resolution = run(&surface(boxed("root", vec![use_of("u", "c", vec![])]), &[]), &state_with(&[body]));
    only(&resolution, Code::CompositionInvalid, Some("u"), "does not declare");
}

#[test]
fn a_std_reference_is_pinned_to_its_version() {
    let v2 = Node::Use(UseNode {
        common: common("s"),
        composition: CompositionRef { publisher: thing_std::PUBLISHER.into(), name: seg("stat"), version: ver(2) },
        args: vec![],
    });
    let resolution = run(&surface(boxed("root", vec![v2]), &[]), &MemState::new());
    only(&resolution, Code::UnresolvedUse, Some("s"), "stat");
}

#[test]
fn diagnostics_and_reads_come_out_in_a_defined_order() {
    // Expansion faults first, in expansion order, then the finished tree's; reads sorted by key.
    let names = ["n3", "n9", "n0", "n7", "n1", "n8", "n5", "n2", "n6", "n4"];
    let mut children = vec![text("d", "x")];
    children.extend(names.iter().map(|name| use_of(&format!("g-{name}"), name, vec![])));
    children.push(text("d", "y"));
    let resolution = run(&surface(boxed("root", children), &[]), &MemState::new());
    let seen: Vec<_> =
        resolution.diagnostics.iter().map(|found| (found.code, found.node.as_deref())).collect();
    let mut expected: Vec<_> = names.iter().map(|_| Code::UnresolvedUse).collect();
    expected.push(Code::DuplicateNodeId);
    assert_eq!(seen.iter().map(|(code, _)| *code).collect::<Vec<_>>(), expected);
    assert_eq!(seen[0].1, Some("g-n3"));
    assert_eq!(seen.last().unwrap().1, Some("d"));
    let mut sorted: Vec<_> = (0..10).map(|n| comp_address(&format!("n{n}"))).collect();
    sorted.sort_by_key(|address| address.key.as_str().to_string());
    assert_eq!(resolution.reads, sorted);
}

/// A chain of `levels` nodes, the first the root: Boxes, or Repeats whose template is the next.
fn chain(levels: usize, repeats: bool) -> Node {
    let mut node = text("bottom", "x");
    for level in 1..levels {
        let id = format!("level-{level}");
        node = if repeats { repeat(&id, node) } else { boxed(&id, vec![node]) };
    }
    node
}

#[test]
fn the_depth_rule_is_judged_on_the_finished_tree_through_box_and_repeat() {
    for repeats in [false, true] {
        let at_limit = run(&surface(chain(256, repeats), &[]), &MemState::new());
        assert_eq!(at_limit.diagnostics, vec![], "repeats={repeats}");
        assert!(at_limit.tree.is_some());
        let over = run(&surface(chain(257, repeats), &[]), &MemState::new());
        refused_for_limit(&over);
        assert!(over.diagnostics.iter().any(|found| found.detail.contains("deeper")), "repeats={repeats}");
    }
}

#[test]
fn an_unplaced_slot_argument_does_not_count_toward_the_depth_rule() {
    let ignoring = composition("c", &[("body", ParamKind::Slot)], boxed("b", vec![]));
    let mut deep = text("leaf", "x");
    for level in 0..300 {
        deep = boxed(&format!("a-{level}"), vec![deep]);
    }
    let document = surface(boxed("root", vec![use_of("u", "c", vec![slot_arg("body", vec![deep])])]), &[]);
    let resolution = run(&document, &state_with(&[ignoring]));
    assert_eq!(resolution.diagnostics, vec![]);
    assert_eq!(all_ids(&resolution), ["root", "u"]);
}

/// Runs `work` on a thread with the default stack: resolve grows its own, so no caller sizes one.
fn on_default_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::spawn(work).join().unwrap()
}

/// The way a chain nests: the child list or position through which each level holds the next.
#[derive(Clone, Copy, Debug)]
enum Through {
    BoxChildren,
    RepeatTemplate,
    ButtonContent,
    OverlayChildren,
    SlotArgument,
}

/// A chain of `levels` nodes, the first the root, each holding the next through `through`; a slot
/// argument chain is Uses (the body composition is `c`), so its levels are Uses over a Text leaf.
fn nested(levels: usize, through: Through) -> Node {
    let mut node = text("bottom", "x");
    for level in 1..levels {
        let id = format!("level-{level}");
        node = match through {
            Through::BoxChildren => boxed(&id, vec![node]),
            Through::RepeatTemplate => repeat(&id, node),
            Through::ButtonContent => {
                let Node::Button(button) = button(&id, command("go")) else { unreachable!() };
                Node::Button(ButtonNode { content: vec![node], ..button })
            }
            Through::OverlayChildren => Node::Overlay(OverlayNode {
                common: common(&id),
                anchor: Anchor::Viewport,
                modal: false,
                dismiss: command("go"),
                children: vec![node],
            }),
            Through::SlotArgument => use_of(&id, "c", vec![slot_arg("body", vec![node])]),
        };
    }
    node
}

fn resolve_nested(levels: usize, through: Through) -> Resolution {
    on_default_thread(move || {
        let state = state_with(&[composition("c", &[("body", ParamKind::Slot)], boxed("b", vec![slot("body")]))]);
        run(&surface(nested(levels, through), &["go"]), &state)
    })
}

fn too_deep_to_resolve(resolution: &Resolution) -> bool {
    resolution.diagnostics.iter().any(|found| found.code == Code::TooDeepToResolve)
}

#[test]
fn input_too_deep_to_recurse_into_is_refused_with_its_own_code() {
    let resolution = resolve_nested(1100, Through::BoxChildren);
    assert!(resolution.tree.is_none());
    assert_eq!(resolution.diagnostics.len(), 1, "{:?}", resolution.diagnostics);
    assert_eq!(resolution.diagnostics[0].code, Code::TooDeepToResolve);
}

#[test]
fn a_chain_past_the_depth_rule_and_within_the_stack_bound_resolves_then_is_refused_for_depth() {
    let resolution = resolve_nested(1000, Through::BoxChildren);
    refused_for_limit(&resolution);
    assert!(!too_deep_to_resolve(&resolution), "{:?}", resolution.diagnostics);
}

/// The bound is reached without overflow (the splice's clone and every drop run on the same default
/// thread), and one level past it is `TooDeepToResolve`, whichever way the levels nest.
fn stack_bound_counts(through: Through) {
    let at_bound = resolve_nested(1024, through);
    assert!(!too_deep_to_resolve(&at_bound), "{through:?}: {:?}", at_bound.diagnostics);
    let past = resolve_nested(1025, through);
    assert!(past.tree.is_none(), "{through:?}");
    assert!(too_deep_to_resolve(&past), "{through:?}: {:?}", past.diagnostics);
}

#[test]
fn the_stack_bound_is_inclusive() {
    // 1,024 levels is the deepest the expander recurses into; the depth rule refuses it later.
    let at_bound = resolve_nested(1024, Through::BoxChildren);
    refused_for_limit(&at_bound);
    assert!(!too_deep_to_resolve(&at_bound), "{:?}", at_bound.diagnostics);
}

#[test]
fn the_stack_bound_counts_box_children() {
    stack_bound_counts(Through::BoxChildren);
}

#[test]
fn the_stack_bound_counts_a_repeat_template() {
    stack_bound_counts(Through::RepeatTemplate);
}

#[test]
fn the_stack_bound_counts_button_content() {
    stack_bound_counts(Through::ButtonContent);
}

#[test]
fn the_stack_bound_counts_overlay_children() {
    stack_bound_counts(Through::OverlayChildren);
}

#[test]
fn the_stack_bound_counts_a_slot_argument() {
    stack_bound_counts(Through::SlotArgument);
}

#[test]
fn a_slot_naming_a_param_of_another_kind_is_invalid() {
    let body = composition("c", &[("x", ParamKind::Text)], boxed("b", vec![slot("x")]));
    let document = surface(boxed("root", vec![use_of("u", "c", vec![text_arg("x", "t")])]), &[]);
    let resolution = run(&document, &state_with(&[body]));
    only(&resolution, Code::CompositionInvalid, Some("u"), "used as a slot");
}

#[test]
fn composition_bool_param_expands_into_button_active_and_unbound_refuses() {
    let body_btn = Node::Button(ButtonNode {
        common: common("act-btn"),
        content: vec![text("act-lbl", "Filter")],
        on_activate: CommandRef::Param(param("act")),
        enabled: lit_bool(true),
        active: Some(ValBool::Param(param("selected"))),
        tooltip_node: None,
        arg: None,
    });
    let body_plot = Node::Plot(PlotNode {
        common: common("sized-plot"),
        series: Bind {
            source: StateSource::Record(StateRef {
                provider: None,
                schema: "gamecult.thing3.test.row.v1".into(),
                key: "p".into(),
            }),
            member: path(&["v"]),
            format: None,
            transform: None,
        },
        mark: PlotMark::Line,
        x_min: None,
        x_max: None,
        y_min: None,
        y_max: None,
        width: Some(pct(100.0)),
        height: Some(px(120.0)),
        on_pointer: None,
        on_wheel: None,
        stroke_paint: None,
        fill_paint: None,
        stroke_width: None,
        glow: None,
        guide_color: None,
        peak_marker: None,
        extra_series: None,
    });
    let comp = composition(
        "filter-card",
        &[("act", ParamKind::Command), ("selected", ParamKind::Bool)],
        boxed("card-root", vec![body_btn, body_plot]),
    );
    let doc = surface(
        boxed(
            "root",
            vec![use_of(
                "u",
                "filter-card",
                vec![
                    command_arg("act", "go"),
                    Arg { name: "selected".into(), value: Box::new(ArgValue::Bool(BoolArg { value: true })) },
                ],
            )],
        ),
        &["go"],
    );
    let resolution = run(&doc, &state_with(&[comp]));
    assert!(resolution.diagnostics.is_empty(), "{:?}", resolution.diagnostics);
    let expanded = resolution.tree.expect("resolved tree");
    let Node::Box(root) = &expanded.document().root else { unreachable!() };
    let Node::Box(u_box) = &root.children[0] else { unreachable!() };
    let Node::Button(btn) = &u_box.children[0] else { unreachable!() };
    assert_eq!(btn.active, Some(lit_bool(true)));
    let Node::Plot(plot) = &u_box.children[1] else { unreachable!() };
    assert_eq!(plot.width, Some(pct(100.0)));
    assert_eq!(plot.height, Some(px(120.0)));

    // ParamKind::Bind also expands cleanly into ButtonNode.active, qualifying absent provider.
    let comp_bind = composition(
        "bind-card",
        &[("act", ParamKind::Command), ("selected", ParamKind::Bind)],
        boxed(
            "card-root",
            vec![Node::Button(ButtonNode {
                common: common("act-btn"),
                content: vec![text("act-lbl", "Filter")],
                on_activate: CommandRef::Param(param("act")),
                enabled: lit_bool(true),
                active: Some(ValBool::Param(param("selected"))),
                tooltip_node: None,
                arg: None,
            })],
        ),
    );
    let active_bind_arg = Bind {
        source: StateSource::Record(StateRef {
            provider: None,
            schema: "gamecult.thing3.test.row.v1".into(),
            key: "flag".into(),
        }),
        member: path(&["Active"]),
        format: None,
        transform: None,
    };
    let doc_bind = surface(
        boxed(
            "root",
            vec![use_of(
                "u",
                "bind-card",
                vec![
                    command_arg("act", "go"),
                    Arg { name: "selected".into(), value: Box::new(ArgValue::Bind(active_bind_arg)) },
                ],
            )],
        ),
        &["go"],
    );
    let res_bind = run(&doc_bind, &state_with(&[comp_bind]));
    assert!(res_bind.diagnostics.is_empty(), "{:?}", res_bind.diagnostics);
    let expanded_bind = res_bind.tree.expect("resolved bind tree");
    let Node::Box(root_b) = &expanded_bind.document().root else { unreachable!() };
    let Node::Box(u_box_b) = &root_b.children[0] else { unreachable!() };
    let Node::Button(btn_b) = &u_box_b.children[0] else { unreachable!() };
    assert_eq!(
        btn_b.active,
        Some(ValBool::Bind(Bind {
            source: StateSource::Record(StateRef {
                provider: Some("provider.t".into()),
                schema: "gamecult.thing3.test.row.v1".into(),
                key: "flag".into(),
            }),
            member: path(&["Active"]),
            format: None,
            transform: None,
        }))
    );

    // Unbound Param in ButtonNode.active outside a composition refuses with UnboundParam.
    let unbound_btn = Node::Button(ButtonNode {
        common: common("unbound-active"),
        content: vec![],
        on_activate: command("go"),
        enabled: lit_bool(true),
        active: Some(ValBool::Param(param("selected"))),
        tooltip_node: None,
        arg: None,
    });
    let bad_doc = surface(boxed("root", vec![unbound_btn]), &["go"]);
    let bad_res = run(&bad_doc, &MemState::new());
    assert!(bad_res.tree.is_none());
    assert_eq!(bad_res.diagnostics.len(), 1);
    assert_eq!(bad_res.diagnostics[0].code, Code::UnboundParam);
}

// ----- interactive v3 (on_pointer, on_wheel, shortcuts) -----

fn cmd_decl(id: &str, schema: &str, confirm: Option<&str>) -> CommandDecl {
    CommandDecl {
        id: id.into(),
        payload_schema: schema.into(),
        captures: vec![],
        confirm: confirm.map(Into::into),
    }
}

fn ptr_decl(id: &str) -> CommandDecl {
    cmd_decl(id, PointerEventPayload::SCHEMA_NAME, None)
}

fn wheel_decl(id: &str) -> CommandDecl {
    cmd_decl(id, WheelEventPayload::SCHEMA_NAME, None)
}

fn custom_decl(id: &str, confirm: Option<&str>) -> CommandDecl {
    cmd_decl(id, "gamecult.thing3.test.cmd.v1", confirm)
}

fn interactive_doc(root: Node, commands: Vec<CommandDecl>, shortcuts: Vec<ShortcutDecl>) -> SurfaceDocument {
    SurfaceDocument {
        provider_id: "provider.t".into(),
        label: seg("main"),
        version: ver(1),
        title: "t".into(),
        root,
        commands,
        shortcuts,
        styles: None,
    }
}

fn interactive_box(id: &str, on_pointer: Option<CommandRef>, on_wheel: Option<CommandRef>, children: Vec<Node>) -> Node {
    Node::Box(BoxNode {
        common: common(id),
        style: style(),
        paint: plain_paint(),
        role: Role::Group,
        children,
        on_pointer,
        on_wheel,
        tooltip_node: None,
    })
}

fn interactive_path(id: &str, on_pointer: Option<CommandRef>, on_wheel: Option<CommandRef>) -> Node {
    Node::Path(PathNode {
        common: common(id),
        width: non_neg(100.0),
        height: non_neg(100.0),
        ops: vec![],
        cache_key: None,
        fill: None,
        stroke: None,
        stroke_paint: None,
        shadow: None,
        on_pointer,
        on_wheel,
        tooltip_node: None,
    })
}

fn interactive_plot(id: &str, on_pointer: Option<CommandRef>, on_wheel: Option<CommandRef>) -> Node {
    Node::Plot(PlotNode {
        common: common(id),
        series: Bind {
            source: StateSource::Record(StateRef {
                provider: None,
                schema: "gamecult.thing3.test.series.v1".into(),
                key: "s1".into(),
            }),
            member: path(&["Values"]),
            format: None,
            transform: None,
        },
        mark: PlotMark::Line,
        x_min: None,
        x_max: None,
        y_min: None,
        y_max: None,
        width: None,
        height: None,
        on_pointer,
        on_wheel,
        stroke_paint: None,
        fill_paint: None,
        stroke_width: None,
        glow: None,
        guide_color: None,
        peak_marker: None,
        extra_series: None,
    })
}

#[test]
fn interactive_diagnostic_codes_refuse_document() {
    assert!(Code::InvalidInteraction.refuses_document());
    assert!(Code::DuplicateShortcut.refuses_document());
}

#[test]
fn composition_expands_command_ref_param_on_box_path_plot_and_slot_clone_deep() {
    let comp = composition(
        "interactive-panel",
        &[("ptr", ParamKind::Command), ("whl", ParamKind::Command), ("body", ParamKind::Slot)],
        interactive_box(
            "panel",
            Some(CommandRef::Param(param("ptr"))),
            Some(CommandRef::Param(param("whl"))),
            vec![
                interactive_path("vec", Some(CommandRef::Param(param("ptr"))), Some(CommandRef::Param(param("whl")))),
                interactive_plot("plt", Some(CommandRef::Param(param("ptr"))), Some(CommandRef::Param(param("whl")))),
                slot("body"),
            ],
        ),
    );
    let slot_child = interactive_box(
        "spliced",
        Some(command("ptr")),
        Some(command("whl")),
        vec![interactive_path("spliced-path", Some(command("ptr")), None)],
    );
    let shortcut = ShortcutDecl {
        key: ShortcutKey::Char(ShortcutKeyChar { ch: CharKey::try_new("z").unwrap() }),
        modifiers: KeyModifiers { ctrl: true, ..KeyModifiers::NONE },
        command: "undo".into(),
        allow_repeat: false,
    };
    let doc = interactive_doc(
        boxed(
            "root",
            vec![use_of(
                "u",
                "interactive-panel",
                vec![
                    command_arg("ptr", "ptr"),
                    command_arg("whl", "whl"),
                    slot_arg("body", vec![slot_child]),
                ],
            )],
        ),
        vec![ptr_decl("ptr"), wheel_decl("whl"), custom_decl("undo", Some("Undo last action?"))],
        vec![shortcut.clone()],
    );
    let res = run(&doc, &state_with(&[comp]));
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let tree = res.tree.expect("resolved");
    assert_eq!(tree.document().shortcuts, vec![shortcut]);

    let Node::Box(root) = &tree.document().root else { unreachable!() };
    let Node::Box(panel) = &root.children[0] else { unreachable!() };
    assert_eq!(panel.on_pointer, Some(command("ptr")));
    assert_eq!(panel.on_wheel, Some(command("whl")));

    let Node::Path(vec_node) = &panel.children[0] else { unreachable!() };
    assert_eq!(vec_node.on_pointer, Some(command("ptr")));
    assert_eq!(vec_node.on_wheel, Some(command("whl")));

    let Node::Plot(plt_node) = &panel.children[1] else { unreachable!() };
    assert_eq!(plt_node.on_pointer, Some(command("ptr")));
    assert_eq!(plt_node.on_wheel, Some(command("whl")));

    let Node::Box(spliced) = &panel.children[2] else { unreachable!() };
    assert_eq!(spliced.on_pointer, Some(command("ptr")));
    assert_eq!(spliced.on_wheel, Some(command("whl")));
    let Node::Path(spliced_path) = &spliced.children[0] else { unreachable!() };
    assert_eq!(spliced_path.on_pointer, Some(command("ptr")));
    assert_eq!(spliced_path.on_wheel, None);
}

#[test]
fn undeclared_commands_refused_on_pointer_wheel_and_shortcuts() {
    let cases = vec![
        ("box-ptr", interactive_box("b", Some(command("missing")), None, vec![]), vec![]),
        ("box-whl", interactive_box("b", None, Some(command("missing")), vec![]), vec![]),
        ("path-ptr", interactive_path("p", Some(command("missing")), None), vec![]),
        ("path-whl", interactive_path("p", None, Some(command("missing"))), vec![]),
        ("plot-ptr", interactive_plot("pl", Some(command("missing")), None), vec![]),
        ("plot-whl", interactive_plot("pl", None, Some(command("missing"))), vec![]),
        (
            "shortcut",
            boxed("b", vec![]),
            vec![ShortcutDecl {
                key: ShortcutKey::F(FunctionKey { number: FunctionKeyNumber::try_new(5).unwrap() }),
                modifiers: KeyModifiers::NONE,
                command: "missing".into(),
                allow_repeat: false,
            }],
        ),
    ];
    for (label, node, shortcuts) in cases {
        let doc = interactive_doc(boxed("root", vec![node]), vec![], shortcuts);
        let res = run(&doc, &MemState::new());
        assert!(res.tree.is_none(), "{label}: must refuse document");
        assert!(
            res.diagnostics.iter().any(|d| d.code == Code::UndeclaredCommand),
            "{label}: expected UndeclaredCommand, got {:?}",
            res.diagnostics
        );
    }
}

#[test]
fn on_pointer_and_on_wheel_reject_confirm_and_schema_mismatch() {
    // confirm: Some(_) rejected on on_pointer and on_wheel.
    let ptr_confirm = interactive_doc(
        interactive_box("root", Some(command("p")), None, vec![]),
        vec![cmd_decl("p", PointerEventPayload::SCHEMA_NAME, Some("Confirm?"))],
        vec![],
    );
    let res = run(&ptr_confirm, &MemState::new());
    assert!(res.tree.is_none());
    assert_eq!(res.diagnostics[0].code, Code::InvalidInteraction);

    let wheel_confirm = interactive_doc(
        interactive_plot("root", None, Some(command("w"))),
        vec![cmd_decl("w", WheelEventPayload::SCHEMA_NAME, Some("Confirm?"))],
        vec![],
    );
    let res = run(&wheel_confirm, &MemState::new());
    assert!(res.tree.is_none());
    assert_eq!(res.diagnostics[0].code, Code::InvalidInteraction);

    // Schema mismatch: custom schema on on_pointer, wheel schema on on_pointer, pointer schema on on_wheel.
    let bad_ptr_custom = interactive_doc(
        interactive_path("root", Some(command("p")), None),
        vec![custom_decl("p", None)],
        vec![],
    );
    assert!(run(&bad_ptr_custom, &MemState::new()).diagnostics.iter().any(|d| d.code == Code::InvalidInteraction));

    let bad_ptr_swapped = interactive_doc(
        interactive_box("root", Some(command("w")), None, vec![]),
        vec![wheel_decl("w")],
        vec![],
    );
    let res = run(&bad_ptr_swapped, &MemState::new());
    assert!(res.tree.is_none());
    assert_eq!(res.diagnostics[0].code, Code::InvalidInteraction);

    let bad_wheel_swapped = interactive_doc(
        interactive_path("root", None, Some(command("p"))),
        vec![ptr_decl("p")],
        vec![],
    );
    let res = run(&bad_wheel_swapped, &MemState::new());
    assert!(res.tree.is_none());
    assert_eq!(res.diagnostics[0].code, Code::InvalidInteraction);
}

#[test]
fn non_pointer_wheel_sites_reject_interaction_schemas() {
    for schema in [PointerEventPayload::SCHEMA_NAME, WheelEventPayload::SCHEMA_NAME] {
        let decl = cmd_decl("bad", schema, None);
        let sites: Vec<(&str, Node, Vec<ShortcutDecl>)> = vec![
            ("button", button("b", command("bad")), vec![]),
            (
                "toggle",
                Node::Toggle(ToggleNode { common: common("t"), checked: lit_bool(false), on_change: command("bad"), enabled: None }),
                vec![],
            ),
            (
                "slider",
                Node::Slider(SliderNode {
                    common: common("s"),
                    min: fin(0.0),
                    max: fin(1.0),
                    step: non_neg(0.1),
                    value: val_f64(0.5),
                    commit: command("bad"),
                    on_scrub: None,
                    enabled: None,
                }),
                vec![],
            ),
            (
                "text-input",
                Node::TextInput(TextInputNode {
                    common: common("ti"),
                    multiline: false,
                    input_kind: InputKind::Text,
                    placeholder: lit_text(""),
                    initial: lit_text(""),
                    submit: command("bad"),
                    on_change: None,
                    enabled: None,
                    read_only: None,
                    max_length: None,
                }),
                vec![],
            ),
            (
                "select",
                Node::Select(SelectNode {
                    common: common("sel"),
                    options: OptionList::Literal(LiteralOptions { options: vec![] }),
                    value: record_bind(path(&["Choice"]), None),
                    on_change: command("bad"),
                    enabled: None,
                }),
                vec![],
            ),
            (
                "overlay",
                Node::Overlay(OverlayNode {
                    common: common("ov"),
                    anchor: Anchor::Viewport,
                    modal: false,
                    dismiss: command("bad"),
                    children: vec![],
                }),
                vec![],
            ),
            (
                "shortcut",
                boxed("empty", vec![]),
                vec![ShortcutDecl {
                    key: ShortcutKey::Escape,
                    modifiers: KeyModifiers::NONE,
                    command: "bad".into(),
                    allow_repeat: false,
                }],
            ),
        ];
        for (site, node, shortcuts) in sites {
            let doc = interactive_doc(boxed("root", vec![node]), vec![decl.clone()], shortcuts);
            let res = run(&doc, &MemState::new());
            assert!(res.tree.is_none(), "{site} with {schema}: must refuse");
            assert!(
                res.diagnostics.iter().any(|d| d.code == Code::InvalidInteraction),
                "{site} with {schema}: expected InvalidInteraction, got {:?}",
                res.diagnostics
            );
        }
    }
}

#[test]
fn shortcuts_reject_duplicates_case_folded_and_unmodified_or_shift_tab_but_allow_modified_tab_and_confirm() {
    let ctrl = KeyModifiers { ctrl: true, ..KeyModifiers::NONE };
    let ctrl_shift = KeyModifiers { ctrl: true, shift: true, ..KeyModifiers::NONE };
    let shift = KeyModifiers { shift: true, ..KeyModifiers::NONE };

    let char_key = |c: &str| ShortcutKey::Char(ShortcutKeyChar { ch: CharKey::try_new(c).unwrap() });

    // Case-folded duplicate: 'z' vs 'Z' with identical modifiers -> DuplicateShortcut.
    let dup_case = interactive_doc(
        boxed("root", vec![]),
        vec![custom_decl("undo", None), custom_decl("other", None)],
        vec![
            ShortcutDecl { key: char_key("z"), modifiers: ctrl, command: "undo".into(), allow_repeat: false },
            ShortcutDecl { key: char_key("Z"), modifiers: ctrl, command: "other".into(), allow_repeat: false },
        ],
    );
    let res = run(&dup_case, &MemState::new());
    assert!(res.tree.is_none());
    assert_eq!(res.diagnostics.iter().map(|d| d.code).collect::<Vec<_>>(), vec![Code::DuplicateShortcut]);

    // Unmodified Tab and Shift+Tab rejected with InvalidInteraction.
    for mods in [KeyModifiers::NONE, shift] {
        let bad_tab = interactive_doc(
            boxed("root", vec![]),
            vec![custom_decl("go", None)],
            vec![ShortcutDecl { key: ShortcutKey::Tab, modifiers: mods, command: "go".into(), allow_repeat: false }],
        );
        let res = run(&bad_tab, &MemState::new());
        assert!(res.tree.is_none(), "mods={mods:?} must refuse");
        assert_eq!(res.diagnostics.iter().map(|d| d.code).collect::<Vec<_>>(), vec![Code::InvalidInteraction]);
    }

    // Distinct modifiers, Ctrl+Tab, Alt+Tab, Meta+Tab, Ctrl+Shift+Tab, and confirm: Some(_) all pass!
    let valid = interactive_doc(
        boxed("root", vec![]),
        vec![custom_decl("undo", Some("Confirm undo?")), custom_decl("redo", None), custom_decl("tab", None)],
        vec![
            ShortcutDecl { key: char_key("z"), modifiers: ctrl, command: "undo".into(), allow_repeat: false },
            ShortcutDecl { key: char_key("z"), modifiers: ctrl_shift, command: "redo".into(), allow_repeat: false },
            ShortcutDecl { key: ShortcutKey::Tab, modifiers: ctrl, command: "tab".into(), allow_repeat: false },
            ShortcutDecl { key: ShortcutKey::Tab, modifiers: KeyModifiers { alt: true, ..KeyModifiers::NONE }, command: "tab".into(), allow_repeat: false },
            ShortcutDecl { key: ShortcutKey::Tab, modifiers: KeyModifiers { meta: true, ..KeyModifiers::NONE }, command: "tab".into(), allow_repeat: false },
            ShortcutDecl { key: ShortcutKey::Tab, modifiers: ctrl_shift, command: "tab".into(), allow_repeat: false },
        ],
    );
    let res = run(&valid, &MemState::new());
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    assert!(res.tree.is_some());
}

#[test]
fn overlay_and_repeat_hit_mode_validation_rules() {
    let make_overlay = |id: &str, modal: bool, hit_mode: HitMode, children: Vec<Node>| {
        Node::Overlay(OverlayNode {
            common: NodeCommon { hit_mode, ..common(id) },
            anchor: Anchor::Viewport,
            modal,
            dismiss: command("dismiss"),
            children,
        })
    };

    // 1. Modal + HitMode::Ignore -> Code::InvalidInteraction.
    let bad_modal_ign = surface(boxed("root", vec![make_overlay("ov", true, HitMode::Ignore, vec![])]), &["dismiss"]);
    let res = run(&bad_modal_ign, &MemState::new());
    assert!(res.tree.is_none());
    only(&res, Code::InvalidInteraction, Some("ov"), "Ignore");

    // 2. Any Overlay (modal or non-modal) + HitMode::DropTarget -> Code::InvalidInteraction.
    for (label, modal) in [("modal-drop-target", true), ("non-modal-drop-target", false)] {
        let bad = surface(boxed("root", vec![make_overlay("ov", modal, HitMode::DropTarget, vec![])]), &["dismiss"]);
        let res = run(&bad, &MemState::new());
        assert!(res.tree.is_none(), "{label}");
        only(&res, Code::InvalidInteraction, Some("ov"), "DropTarget");
    }

    // 3. Repeat with non-Auto HitMode (Ignore or DropTarget) -> Code::InvalidInteraction.
    for mode in [HitMode::Ignore, HitMode::DropTarget] {
        let mut rep = repeat("rows", boxed("row", vec![]));
        if let Node::Repeat(r) = &mut rep {
            r.common.hit_mode = mode;
        }
        let bad = surface(boxed("root", vec![rep]), &[]);
        let res = run(&bad, &MemState::new());
        assert!(res.tree.is_none(), "repeat mode={mode:?}");
        only(&res, Code::InvalidInteraction, Some("rows"), "Repeat");
    }

    // 4. Any Overlay nested inside an ancestor with HitMode::Ignore (direct, transitive, or outer Overlay) -> Code::InvalidInteraction.
    let mut ign_box = boxed("ign", vec![make_overlay("ov", false, HitMode::Auto, vec![])]);
    if let Node::Box(b) = &mut ign_box {
        b.common.hit_mode = HitMode::Ignore;
    }
    let res = run(&surface(boxed("root", vec![ign_box]), &["dismiss"]), &MemState::new());
    assert!(res.tree.is_none());
    only(&res, Code::InvalidInteraction, Some("ov"), "Ignore");

    let mut deep_ign = boxed("ign", vec![boxed("mid", vec![make_overlay("ov", true, HitMode::Auto, vec![])])]);
    if let Node::Box(b) = &mut deep_ign {
        b.common.hit_mode = HitMode::Ignore;
    }
    let res = run(&surface(boxed("root", vec![deep_ign]), &["dismiss"]), &MemState::new());
    assert!(res.tree.is_none());
    only(&res, Code::InvalidInteraction, Some("ov"), "Ignore");

    let nested_ov = make_overlay(
        "outer-ov",
        false,
        HitMode::Ignore,
        vec![make_overlay("inner-ov", false, HitMode::Auto, vec![])],
    );
    let res = run(&surface(boxed("root", vec![nested_ov]), &["dismiss"]), &MemState::new());
    assert!(res.tree.is_none());
    only(&res, Code::InvalidInteraction, Some("inner-ov"), "Ignore");

    // 5. Positive cases: non-modal Ignore, modal Auto with DropTarget child panel, and Repeat(Auto) with template HitMode.
    let mut drop_panel = boxed("panel", vec![]);
    if let Node::Box(b) = &mut drop_panel {
        b.common.hit_mode = HitMode::DropTarget;
    }
    let mut rep_tpl = boxed("row", vec![]);
    if let Node::Box(b) = &mut rep_tpl {
        b.common.hit_mode = HitMode::DropTarget;
    }
    for (label, doc) in [
        ("non-modal-ignore", surface(boxed("root", vec![make_overlay("ov", false, HitMode::Ignore, vec![boxed("hud", vec![])])]), &["dismiss"])),
        ("modal-auto-with-drop-child", surface(boxed("root", vec![make_overlay("ov", true, HitMode::Auto, vec![drop_panel])]), &["dismiss"])),
        ("repeat-auto-template-drop", surface(boxed("root", vec![repeat("rows", rep_tpl)]), &[])),
    ] {
        let res = run(&doc, &MemState::new());
        assert!(res.diagnostics.is_empty(), "{label}: {:?}", res.diagnostics);
        assert!(res.tree.is_some(), "{label}");
    }
}

#[test]
fn use_inherits_hit_mode_onto_body_root_and_refuses_non_auto_body_root() {
    // Valid body: root has HitMode::Auto, non-root child may set HitMode::Ignore / DropTarget.
    let mut child = text("label", "hi");
    if let Node::Text(t) = &mut child {
        t.common.hit_mode = HitMode::Ignore;
    }
    let good_comp = composition("card", &[], boxed("body-root", vec![child]));

    // Nested Use propagates hit_mode through outer Use -> inner Use -> body root.
    let wrapper_comp = composition("wrap", &[], use_of("inner", "card", vec![]));
    let state = state_with(&[good_comp, wrapper_comp]);

    for mode in [HitMode::Auto, HitMode::Ignore, HitMode::DropTarget] {
        let mut u = use_of("u", "wrap", vec![]);
        if let Node::Use(un) = &mut u {
            un.common.hit_mode = mode;
        }
        let doc = surface(boxed("root", vec![u]), &[]);
        let res = run(&doc, &state);
        assert!(res.diagnostics.is_empty(), "mode={mode:?}: {:?}", res.diagnostics);
        let root = &res.tree.as_ref().expect("resolved").document().root;
        let Node::Box(root_box) = root else { panic!("root box") };
        let Node::Box(expanded) = &root_box.children[0] else { panic!("expanded box") };
        assert_eq!(expanded.common.id.as_str(), "u");
        assert_eq!(expanded.common.hit_mode, mode, "Use hit_mode must propagate to expanded body root");
        let Node::Text(inner_child) = &expanded.children[0] else { panic!("inner child") };
        assert_eq!(inner_child.common.hit_mode, HitMode::Ignore, "non-root child preserves its own hit_mode");
    }

    // Body root with HitMode::Ignore or HitMode::DropTarget -> refused as CompositionInvalid.
    for bad_mode in [HitMode::Ignore, HitMode::DropTarget] {
        let mut body = boxed("body-root", vec![]);
        if let Node::Box(b) = &mut body {
            b.common.hit_mode = bad_mode;
        }
        let bad_comp = composition("bad", &[], body);
        let doc = surface(boxed("root", vec![use_of("u", "bad", vec![])]), &[]);
        let res = run(&doc, &state_with(&[bad_comp]));
        only(&res, Code::CompositionInvalid, Some("u"), "hit_mode");
    }
}




