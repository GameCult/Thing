//! The frame entry: Core::frame equals the stages composed by hand, and keeps its promises
//! about the port, the last good frame and the room it is given.

use thing_contract::*;
use thing_core::bind::Binder;
use thing_core::diagnostic::Code;
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton, WheelUnit};
use thing_core::layout::{LayoutFrame, Rect, layout};
use thing_core::port::{Address, Ledger, StateValue};
use thing_core::render::{FillPaint, RenderInput, RenderIr, RenderOp, ScrollOffsets, Session, TextRunRef, render};
use thing_core::resolve::{Limits, resolve};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, CursorShape, FrameInput, FrameOutput, HostHints, Ports};
use thing_testkit::build::*;
use thing_testkit::fixture::Fixture;
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::{Call, MemState};
use thing_testkit::state::{self, Swarm};

const PROVIDER: &str = "provider.frame";

fn fresh() -> Core {
    Core::new(Config::new("renderer.test"), Box::new(FixedMeasure::pixels()))
}

fn input(viewport: (f32, f32), scale: f32) -> FrameInput {
    FrameInput { now: Timestamp(0), viewport, scale, events: vec![] }
}

fn run(core: &mut Core, state: &mut MemState, input: FrameInput) -> FrameOutput {
    core.frame(input, Ports { state, ids: &mut SeqIds::new() })
}

fn show(core: &mut Core, document: &SurfaceDocument) {
    core.show(document.provider_id.clone(), document.record_key());
}

fn world(fixture: Fixture) -> MemState {
    let mut state = MemState::from_fixture(fixture);
    state::script(fixture, &mut state);
    state
}

/// The IR of the stages composed by hand, as tests/render.rs composes them.
fn staged(document: &SurfaceDocument, state: &mut MemState, viewport: (f32, f32), scale: f32) -> RenderIr {
    let limits = Limits::default();
    let tree = resolve(document, state, &limits).tree.expect("resolves");
    let mut binder = Binder::new(limits);
    binder.bind(tree, state, &mut Ledger::new());
    let bound = binder.tree(&document.record_key()).expect("bound");
    let frame = LayoutFrame { viewport, scale };
    let laid = layout(bound, &frame, &mut FixedMeasure::pixels()).unwrap();
    let scroll = ScrollOffsets::default();
    let theme = Theme::std();
    let input = RenderInput { scale, viewport, scroll: &scroll, theme: &theme, session: Session::EMPTY };
    render(bound, &laid, &input, &mut FixedMeasure::pixels()).ir
}

fn inline(version: i64, root: Node) -> SurfaceDocument {
    SurfaceDocument {
        provider_id: PROVIDER.into(),
        label: seg("main"),
        version: ver(version),
        title: "frame".into(),
        root,
        commands: vec![],
        shortcuts: vec![],
        styles: None,
    }
}

fn say(version: i64, words: &str) -> SurfaceDocument {
    inline(version, boxed("root", vec![text("words", words)]))
}

fn surface_address(document: &SurfaceDocument) -> Address {
    Address {
        provider: document.provider_id.clone(),
        schema: SurfaceDocument::SCHEMA_NAME.into(),
        key: document.record_key(),
    }
}

fn codes(output: &FrameOutput) -> Vec<Code> {
    output.diagnostics.iter().map(|diagnostic| diagnostic.code).collect()
}

fn count(state: &MemState, wanted: impl Fn(&Call) -> bool) -> usize {
    state.calls().iter().filter(|call| wanted(call)).count()
}

#[test]
fn pipeline_equals_the_stages() {
    let swarm = Fixture::F01SwarmDashboard.load().surfaces.remove(0);
    let mut state = world(Fixture::F01SwarmDashboard);
    let mut one = fresh();
    show(&mut one, &swarm);
    let output = run(&mut one, &mut state, input((800.0, 600.0), 1.0));
    let expected = staged(&swarm, &mut world(Fixture::F01SwarmDashboard), (800.0, 600.0), 1.0);
    assert!(!expected.ops.is_empty());
    assert_eq!(output.ir, expected);
    assert_eq!(output.next_wake, None);

    let list = Fixture::F06ScrollList.load().surfaces.remove(0);
    let mut state = world(Fixture::F06ScrollList);
    let mut two = fresh();
    show(&mut two, &list);
    let output = run(&mut two, &mut state, input((800.0, 600.0), 1.5));
    let expected = staged(&list, &mut world(Fixture::F06ScrollList), (800.0, 600.0), 1.5);
    assert!(!expected.ops.is_empty());
    assert_eq!(output.ir, expected);
}

#[test]
fn an_idle_frame_draws_the_same_and_drains_once() {
    let document = Fixture::F01SwarmDashboard.load().surfaces.remove(0);
    let mut state = world(Fixture::F01SwarmDashboard);
    let mut core = fresh();
    show(&mut core, &document);
    let first = run(&mut core, &mut state, input((800.0, 600.0), 1.0));
    assert_eq!(count(&state, |call| *call == Call::Drain), 1);
    let before = state.calls().len();
    let second = run(&mut core, &mut state, input((800.0, 600.0), 1.0));
    assert_eq!(second.ir, first.ir);
    assert_eq!(state.calls()[before..], [Call::Drain]);
}

#[test]
fn show_holds_the_interest_before_it_reads_and_draws_when_published() {
    let document = say(1, "hello");
    let mut state = MemState::new();
    let mut core = fresh();
    show(&mut core, &document);
    let output = run(&mut core, &mut state, input((400.0, 120.0), 1.0));
    assert_eq!(output.ir, RenderIr::default());
    assert_eq!(output.diagnostics, vec![]);
    let address = surface_address(&document);
    let calls = state.calls();
    let subscribe = calls.iter().position(|call| matches!(call, Call::Subscribe(interest) if interest.matches(&address))).expect("subscribed");
    let read = calls.iter().position(|call| *call == Call::Read(address.clone())).expect("read");
    assert!(subscribe < read, "{calls:?}");

    state.put(&document.provider_id, &document);
    let output = run(&mut core, &mut state, input((400.0, 120.0), 1.0));
    assert_eq!(output.ir, staged(&document, &mut MemState::new(), (400.0, 120.0), 1.0));
    assert!(!output.ir.ops.is_empty());
}

#[test]
fn a_republish_replaces_the_picture_and_a_delete_empties_it() {
    let v1 = say(1, "first");
    let v2 = say(2, "second");
    let mut state = MemState::new();
    state.put(&v1.provider_id, &v1);
    let mut core = fresh();
    show(&mut core, &v1);
    let at = (400.0, 120.0);
    let first = run(&mut core, &mut state, input(at, 1.0));
    assert_eq!(first.ir, staged(&v1, &mut MemState::new(), at, 1.0));

    state.put(&v2.provider_id, &v2);
    let second = run(&mut core, &mut state, input(at, 1.0));
    assert_eq!(second.ir, staged(&v2, &mut MemState::new(), at, 1.0));
    assert_ne!(second.ir, first.ir);
    assert_eq!(codes(&second), vec![]);

    // The same record delivered again is not news.
    state.put(&v2.provider_id, &v2);
    let again = run(&mut core, &mut state, input(at, 1.0));
    assert_eq!(codes(&again), vec![]);
    assert_eq!(again.ir, second.ir);

    // A different document at the held version is refused and the held one stays.
    let other = say(2, "impostor");
    state.put(&other.provider_id, &other);
    let stale = run(&mut core, &mut state, input(at, 1.0));
    assert_eq!(codes(&stale), vec![Code::StaleVersionIgnored]);
    assert_eq!(stale.ir, second.ir);

    state.delete(&surface_address(&v2));
    let gone = run(&mut core, &mut state, input(at, 1.0));
    assert_eq!(gone.ir, RenderIr::default());
}

#[test]
fn a_changed_state_record_draws_and_a_late_composition_rebinds() {
    let document = Fixture::F01SwarmDashboard.load().surfaces.remove(0);
    let mut state = world(Fixture::F01SwarmDashboard);
    let mut core = fresh();
    show(&mut core, &document);
    let at = (100.0, 37.0);
    let before = run(&mut core, &mut state, input(at, 1.0));

    let summary = Swarm { id: "summary".into(), name: "Swarm".into(), load: 0.93 };
    state.put_state("provider.swarm", "summary", &summary);
    let after = run(&mut core, &mut state, input(at, 1.0));
    let mut moved = world(Fixture::F01SwarmDashboard);
    moved.put_state("provider.swarm", "summary", &summary);
    assert_eq!(after.ir, staged(&document, &mut moved, at, 1.0));
    assert_ne!(after.ir, before.ir);

    // f09: the surface is published first and its composition after.
    let stack = Fixture::F09CompositionStack.load();
    let surface = stack.surfaces[0].clone();
    let mut state = MemState::new();
    state.put(&surface.provider_id, &surface);
    for (key, record) in state::swarm_records() {
        state.put_state("provider.stack", key, &record);
    }
    let mut late = fresh();
    show(&mut late, &surface);
    let placeholder = run(&mut late, &mut state, input(at, 1.0));
    assert!(codes(&placeholder).contains(&Code::UnresolvedUse), "{:?}", codes(&placeholder));
    for composition in &stack.compositions {
        state.put(&composition.publisher, composition);
    }
    let resolved = run(&mut late, &mut state, input(at, 1.0));
    let mut full = MemState::from_fixture(Fixture::F09CompositionStack);
    for (key, record) in state::swarm_records() {
        full.put_state("provider.stack", key, &record);
    }
    assert_eq!(resolved.ir, staged(&surface, &mut full, at, 1.0));
    assert_ne!(resolved.ir, placeholder.ir);
}

#[test]
fn no_room_draws_nothing_without_a_diagnostic_and_the_next_frame_draws_again() {
    let document = say(1, "room");
    let mut state = MemState::new();
    state.put(&document.provider_id, &document);
    let mut core = fresh();
    show(&mut core, &document);
    let first = run(&mut core, &mut state, input((40.0, 5.0), 1.0));
    assert!(!first.ir.ops.is_empty());
    let cramped = run(&mut core, &mut state, input((0.0, 37.0), 1.0));
    assert_eq!(cramped.ir, RenderIr::default());
    assert_eq!(cramped.diagnostics, vec![]);
    let again = run(&mut core, &mut state, input((40.0, 5.0), 1.0));
    assert_eq!(again.ir, first.ir);
}

#[test]
fn a_layout_past_the_precision_bound_keeps_the_last_good_frame() {
    let good = say(1, "fits");
    // Two boxes side by side that together reach past the bound: neither alone is refused.
    let slab = |id: &str| match boxed(id, vec![]) {
        Node::Box(mut slab) => {
            slab.style.size = size2(px(1_500_000.0), px(10.0));
            Node::Box(slab)
        }
        other => other,
    };
    let mut wide = inline(2, boxed("root", vec![slab("left"), slab("right")]));
    if let Node::Box(root) = &mut wide.root {
        root.style.direction = Direction::Row;
    }
    let mut state = MemState::new();
    state.put(&good.provider_id, &good);
    let mut core = fresh();
    show(&mut core, &good);
    let first = run(&mut core, &mut state, input((800.0, 600.0), 1.0));
    assert!(!first.ir.ops.is_empty());
    state.put(&wide.provider_id, &wide);
    let refused = run(&mut core, &mut state, input((800.0, 600.0), 1.0));
    assert_eq!(refused.ir, first.ir);
    assert_eq!(codes(&refused), vec![Code::LayoutOutOfRange]);
}

fn every_event() -> Vec<InputEvent> {
    let modifiers = Modifiers { shift: true, ctrl: false, alt: true, meta: false };
    let at = (3.5, 2.5);
    vec![
        InputEvent::Key { key: Key::Char('A'), modifiers, repeat: false },
        InputEvent::Key { key: Key::F(5), modifiers: Modifiers::default(), repeat: true },
        InputEvent::Text("hi".into()),
        InputEvent::Compose { text: "か".into(), cursor: Some((0, 3)) },
        InputEvent::PointerDown { at, button: PointerButton::Primary, modifiers },
        InputEvent::PointerMove { at, buttons: 0, modifiers },
        InputEvent::PointerUp { at, button: PointerButton::Primary, modifiers },
        InputEvent::PointerCancel,
        InputEvent::Wheel { at, delta: (0.0, 1.0), unit: WheelUnit::Lines, modifiers },
        InputEvent::Focus(false),
    ]
}

#[test]
fn keys_text_composition_and_focus_change_nothing_yet() {
    let document = Fixture::F06ScrollList.load().surfaces.remove(0);
    let at = (800.0, 600.0);
    let (mut quiet_state, mut busy_state) = (world(Fixture::F06ScrollList), world(Fixture::F06ScrollList));
    let (mut quiet, mut busy) = (fresh(), fresh());
    show(&mut quiet, &document);
    show(&mut busy, &document);
    let plain = run(&mut quiet, &mut quiet_state, input(at, 1.0));
    let mut with_events = input(at, 1.0);
    // The pointer is routed (tests/input.rs); keys, text, composition and focus are the focus cut's.
    with_events.events = every_event().into_iter().filter(|event| !matches!(event, InputEvent::PointerDown { .. } | InputEvent::PointerMove { .. } | InputEvent::PointerUp { .. } | InputEvent::PointerCancel | InputEvent::Wheel { .. })).collect();
    let output = run(&mut busy, &mut busy_state, with_events);
    assert_eq!(output, plain);
    assert_eq!(busy_state.calls(), quiet_state.calls());
}

#[test]
fn showing_another_surface_releases_the_first() {
    let (a, b) = (say(1, "alpha"), {
        let mut b = say(1, "beta");
        b.label = seg("other");
        b
    });
    let mut state = MemState::new();
    state.put(&a.provider_id, &a);
    state.put(&b.provider_id, &b);
    let mut core = fresh();
    let at = (40.0, 5.0);
    show(&mut core, &a);
    let first = run(&mut core, &mut state, input(at, 1.0));
    assert_eq!(count(&state, |call| matches!(call, Call::Unsubscribe(_))), 0);
    show(&mut core, &b);
    let second = run(&mut core, &mut state, input(at, 1.0));
    assert_eq!(count(&state, |call| matches!(call, Call::Unsubscribe(_))), 1);
    assert_eq!(second.ir, staged(&b, &mut MemState::new(), at, 1.0));
    assert_ne!(second.ir, first.ir);
}

/// A random box tree: sizes from a hostile list (zero, negative, NaN, past the bound), scroll and
/// clip boxes, texts.
fn random_node(next: &mut dyn FnMut() -> u64, id: &mut u32, depth: u32) -> Node {
    let sizes = [0.0, 1.0, 7.5, 40.0, 100.0, 5000.0, 1e6, 1e7, -4.0, 1e12];
    *id += 1;
    let name = format!("n{id}");
    if depth == 0 || next() % 4 == 0 {
        return text(&name, &format!("text {id}"));
    }
    let Node::Box(mut node) = boxed(&name, vec![]) else { unreachable!() };
    node.style.size = size2(px(sizes[(next() % 10) as usize]), px(sizes[(next() % 10) as usize]));
    node.style.direction = if next() % 2 == 0 { Direction::Row } else { Direction::Column };
    node.style.overflow = [Overflow::Visible, Overflow::Clip, Overflow::Scroll][(next() % 3) as usize].clone();
    let children = next() % 4;
    node.children = (0..children).map(|_| random_node(next, id, depth - 1)).collect();
    Node::Box(node)
}

/// Fixed seeds for reproducibility, plus `THING_FRAME_SEED` when set; a failure names its seed.
#[test]
fn random_documents_and_inputs_never_panic_and_the_frame_is_deterministic() {
    let mut seeds = vec![0x9E37_79B9_7F4A_7C15u64, 0xD1B5_4A32_D192_ED03, 0x2545_F491_4F6C_DD1D, 7];
    if let Some(extra) = std::env::var("THING_FRAME_SEED").ok().and_then(|v| v.parse().ok()) {
        seeds.push(extra);
    }
    for seed in seeds {
        random_run(seed);
    }
}

fn random_run(mut seed: u64) {
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let rooms = [(100.0, 37.0), (0.0, 0.0), (-5.0, 10.0), (f32::NAN, 4.0), (f32::INFINITY, 4.0), (800.0, 600.0), (1e9, 1e9), (1.0, 1.0)];
    let scales = [1.0, 1.5, 0.0, -1.0, f32::NAN, f32::INFINITY, 1e6, 2.0];
    let (mut left, mut right) = (fresh(), fresh());
    let (mut left_state, mut right_state) = (MemState::new(), MemState::new());
    let mut shown = false;
    for round in 0..200i64 {
        if next() % 9 != 0 {
            let mut id = 0;
            let document = inline(round + 1, random_node(&mut next, &mut id, 4));
            if !shown {
                show(&mut left, &document);
                show(&mut right, &document);
                shown = true;
            }
            left_state.put(&document.provider_id, &document);
            right_state.put(&document.provider_id, &document);
        } else if shown {
            let address = surface_address(&inline(1, boxed("root", vec![])));
            left_state.delete(&address);
            right_state.delete(&address);
        }
        let room = rooms[(next() % 8) as usize];
        let scale = scales[(next() % 8) as usize];
        let events = every_event().into_iter().take((next() % 11) as usize).collect::<Vec<_>>();
        let frame = FrameInput { now: Timestamp(round), viewport: room, scale, events };
        let one = run(&mut left, &mut left_state, frame.clone());
        let two = run(&mut right, &mut right_state, frame);
        assert_eq!(one, two, "seed {seed} round {round} at {room:?} scale {scale}");
    }
}

fn wide(version: i64) -> SurfaceDocument {
    let slab = |id: &str| match boxed(id, vec![]) {
        Node::Box(mut slab) => {
            slab.style.size = size2(px(1_500_000.0), px(10.0));
            Node::Box(slab)
        }
        other => other,
    };
    let mut document = inline(version, boxed("root", vec![slab("left"), slab("right")]));
    if let Node::Box(root) = &mut document.root {
        root.style.direction = Direction::Row;
    }
    document
}

#[test]
fn the_last_good_frame_is_cleared_by_a_delete_and_a_switch_and_kept_through_a_frame_error() {
    let at = (800.0, 600.0);
    let good = say(1, "fits");
    // Kept through a room with no size: a refused layout afterwards still shows it.
    let mut state = MemState::new();
    state.put(&good.provider_id, &good);
    let mut one = fresh();
    show(&mut one, &good);
    let first = run(&mut one, &mut state, input(at, 1.0));
    run(&mut one, &mut state, input((f32::NAN, 600.0), 1.0));
    state.put(&good.provider_id, &wide(2));
    let held = run(&mut one, &mut state, input(at, 1.0));
    assert_eq!(held.ir, first.ir);
    assert_eq!(codes(&held), vec![Code::LayoutOutOfRange]);

    // Cleared by a delete: what comes after has no frame to fall back on.
    let mut state = MemState::new();
    state.put(&good.provider_id, &good);
    let mut two = fresh();
    show(&mut two, &good);
    run(&mut two, &mut state, input(at, 1.0));
    state.delete(&surface_address(&good));
    assert_eq!(run(&mut two, &mut state, input(at, 1.0)).ir, RenderIr::default());
    // The tombstone keeps the version: the same document again, and a different one at it, change nothing shown.
    state.put(&good.provider_id, &good);
    let replay = run(&mut two, &mut state, input(at, 1.0));
    assert_eq!((codes(&replay), replay.ir), (vec![], RenderIr::default()));
    state.put(&good.provider_id, &say(1, "other"));
    let refused = run(&mut two, &mut state, input(at, 1.0));
    assert_eq!((codes(&refused), refused.ir), (vec![Code::StaleVersionIgnored], RenderIr::default()));
    state.put(&good.provider_id, &wide(2));
    let out = run(&mut two, &mut state, input(at, 1.0));
    assert_eq!((codes(&out), out.ir), (vec![Code::LayoutOutOfRange], RenderIr::default()));

    // Cleared by a switch.
    let other = {
        let mut other = wide(1);
        other.label = seg("other");
        other
    };
    let mut state = MemState::new();
    state.put(&good.provider_id, &good);
    state.put(&other.provider_id, &other);
    let mut three = fresh();
    show(&mut three, &good);
    run(&mut three, &mut state, input(at, 1.0));
    show(&mut three, &other);
    let switched = run(&mut three, &mut state, input(at, 1.0));
    assert_eq!((codes(&switched), switched.ir), (vec![Code::LayoutOutOfRange], RenderIr::default()));
}

#[test]
fn a_switch_leaves_the_old_surface_holding_no_interest() {
    let swarm = Fixture::F01SwarmDashboard.load().surfaces.remove(0);
    let other = say(1, "elsewhere");
    let mut state = world(Fixture::F01SwarmDashboard);
    state.put(&other.provider_id, &other);
    let mut core = fresh();
    let at = (100.0, 37.0);
    show(&mut core, &swarm);
    run(&mut core, &mut state, input(at, 1.0));
    let subscribed = count(&state, |call| matches!(call, Call::Subscribe(_)));
    assert!(subscribed > 1, "f01 binds provider state, so more than its own record is held");
    show(&mut core, &other);
    run(&mut core, &mut state, input(at, 1.0));
    let subscribes = count(&state, |call| matches!(call, Call::Subscribe(_)));
    let unsubscribes = count(&state, |call| matches!(call, Call::Unsubscribe(_)));
    assert_eq!(subscribes - unsubscribes, 1, "only the shown surface's own record is held");
    // A record the old surface read now changes nothing and costs no read.
    let summary = Swarm { id: "summary".into(), name: "Swarm".into(), load: 0.5 };
    state.put_state("provider.swarm", "summary", &summary);
    let before = state.calls().len();
    run(&mut core, &mut state, input(at, 1.0));
    assert_eq!(state.calls()[before..], [Call::Drain]);
}

fn sized_box(id: &str, w: f64, h: f64, paint: Paint, overflow: Overflow, children: Vec<Node>) -> Node {
    let mut s = style();
    s.size = Size2 { width: px(w), height: px(h) };
    s.margin = edges(px(0.0));
    s.padding = edges(px(0.0));
    s.gap = size2(px(0.0), px(0.0));
    s.grow = non_neg(0.0);
    s.align_items = ItemAlign::Start;
    s.justify_content = ContentAlign::Start;
    s.overflow = overflow;
    Node::Box(BoxNode {
        common: common(id),
        style: s,
        paint,
        role: Role::Group,
        children,
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    })
}

#[test]
fn clear_surface_drops_shown_interest_and_last_frame() {
    let doc = say(1, "hello");
    let mut state = MemState::new();
    state.put(&doc.provider_id, &doc);
    let mut core = fresh();

    // Before first draw, host_hints is default.
    assert_eq!(core.host_hints(Some((10.0, 10.0))), HostHints::default());

    show(&mut core, &doc);
    let first = run(&mut core, &mut state, input((200.0, 120.0), 1.0));
    assert!(!first.ir.ops.is_empty());

    core.clear_surface();
    let cleared = run(&mut core, &mut state, input((200.0, 120.0), 1.0));
    assert!(cleared.ir.ops.is_empty());
    assert_eq!(core.host_hints(Some((10.0, 10.0))), HostHints::default());

    // Subsequent updates to the cleared surface no longer trigger reads.
    state.put(&doc.provider_id, &say(2, "updated"));
    let before = state.calls().len();
    let idle = run(&mut core, &mut state, input((200.0, 120.0), 1.0));
    assert!(idle.ir.ops.is_empty());
    assert_eq!(state.calls()[before..], [Call::Drain]);
}

#[test]
fn host_hints_cover_idle_hover_controls_focus_press_session_and_modal() {
    let modal_flag = ValBool::Bind(Bind {
        source: StateSource::Record(StateRef {
            provider: Some(PROVIDER.into()),
            schema: "gamecult.thing3.test.flag.v1".into(),
            key: "modal".into(),
        }),
        member: path(&["Open"]),
        format: None,
        transform: None,
    });
    let painted = Paint {
        background: Some(solid(ColorVal::Rgba(rgba_u8(20, 20, 30, 255)))),
        border: None,
        radii: radii(0.0),
        shadow: None,
    };
    let mut root_style = style();
    root_style.size = Size2 { width: px(400.0), height: px(400.0) };
    root_style.margin = edges(px(0.0));
    root_style.padding = edges(px(0.0));
    root_style.gap = size2(px(0.0), px(0.0));
    root_style.align_items = ItemAlign::Start;
    root_style.justify_content = ContentAlign::Start;
    let root = Node::Box(BoxNode {
        common: common("root"),
        style: root_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![
            sized_box("panel", 100.0, 20.0, painted, Overflow::Visible, vec![]),
            Node::Button(ButtonNode {
                common: common("btn-ok"),
                content: vec![text("btn-ok-txt", "OK")],
                on_activate: command("go"),
                enabled: lit_bool(true),
                active: None,
                tooltip_node: None,
                arg: None,
            }),
            Node::Button(ButtonNode {
                common: common("btn-dis"),
                content: vec![text("btn-dis-txt", "NO")],
                on_activate: command("go"),
                enabled: lit_bool(false),
                active: None,
                tooltip_node: None,
                arg: None,
            }),
            Node::TextInput(TextInputNode {
                common: common("ti"),
                input_kind: InputKind::Text,
                placeholder: lit_text(""),
                initial: lit_text("abc"),
                multiline: false,
                submit: command("go"),
                on_change: None,
                enabled: None,
                read_only: None,
                max_length: None,
            }),
            Node::Toggle(ToggleNode {
                common: common("tog"),
                checked: lit_bool(false),
                on_change: command("toggle"),
                enabled: None,
            }),
            Node::Slider(SliderNode {
                common: common("sld"),
                min: fin(0.0),
                max: fin(10.0),
                step: non_neg(1.0),
                value: val_f64(5.0),
                commit: command("slide"),
                on_scrub: None,
                enabled: None,
            }),
            Node::Select(SelectNode {
                common: common("sel"),
                options: OptionList::Literal(LiteralOptions {
                    options: vec![
                        SelectOption { value: "a".into(), label: "Alpha".into() },
                        SelectOption { value: "b".into(), label: "Beta".into() },
                    ],
                }),
                value: record_bind(path(&["Choice"]), None),
                on_change: command("pick"),
                enabled: None,
            }),
            sized_box(
                "scroller",
                100.0,
                20.0,
                plain_paint(),
                Overflow::Scroll,
                vec![sized_box("scroll-inner", 100.0, 60.0, plain_paint(), Overflow::Visible, vec![])],
            ),
            Node::Text(TextNode {
                common: common("sel-text"),
                content: lit_text("copy me"),
                style_token: "body".into(),
                wrap: false,
                max_lines: None,
                selectable: true,
                axes: vec![],
                features: vec![],
                palette: None,
                ellipsis: None,
                spans: None,
            }),
            Node::Text(TextNode {
                common: common("plain-text"),
                content: lit_text("plain"),
                style_token: "body".into(),
                wrap: false,
                max_lines: None,
                selectable: false,
                axes: vec![],
                features: vec![],
                palette: None,
                ellipsis: None,
                spans: None,
            }),
            sized_box(
                "scroller-fit",
                100.0,
                20.0,
                plain_paint(),
                Overflow::Scroll,
                vec![sized_box("scroll-fit-inner", 50.0, 10.0, plain_paint(), Overflow::Visible, vec![])],
            ),
            sized_box(
                "scroller-x",
                100.0,
                20.0,
                plain_paint(),
                Overflow::Scroll,
                vec![sized_box("scroll-x-inner", 200.0, 10.0, plain_paint(), Overflow::Visible, vec![])],
            ),
            Node::Embed(EmbedNode {
                common: common("emb"),
                slot_kind: "canvas".into(),
                slot_id: "c1".into(),
                width: non_neg(40.0),
                height: non_neg(20.0),
            }),
            Node::Overlay(OverlayNode {
                common: NodeCommon { visible: modal_flag, ..common("modal") },
                anchor: Anchor::Viewport,
                modal: true,
                dismiss: command("dismiss"),
                children: vec![Node::Button(ButtonNode {
                    common: common("modal-btn"),
                    content: vec![text("modal-btn-txt", "Close")],
                    on_activate: command("go"),
                    enabled: lit_bool(true),
                    active: None,
                    tooltip_node: None,
                    arg: None,
                })],
            }),
        ],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });

    let decl = |id: &str| CommandDecl {
        id: id.into(),
        payload_schema: format!("gamecult.thing3.test.{id}.v1"),
        captures: vec![],
        confirm: None,
    };
    let doc = SurfaceDocument {
        provider_id: PROVIDER.into(),
        label: seg("hints"),
        version: ver(1),
        title: "hints".into(),
        root,
        commands: vec![decl("go"), decl("toggle"), decl("slide"), decl("pick"), decl("dismiss")],
        shortcuts: vec![],
        styles: None,
    };

    let flag_addr = Address {
        provider: PROVIDER.into(),
        schema: "gamecult.thing3.test.flag.v1".into(),
        key: "modal".into(),
    };

    let mut state = MemState::new();
    state.put(&doc.provider_id, &doc);
    state.put_value(flag_addr.clone(), StateValue::Record(vec![("Open".into(), StateValue::Bool(false))]));

    let mut core = fresh();
    show(&mut core, &doc);

    // Pre-first-frame PointerMove is tracked even before Core::last exists.
    let pre = FrameInput {
        now: Timestamp(1),
        viewport: (400.0, 400.0),
        scale: 1.0,
        events: vec![InputEvent::PointerMove { at: (50.0, 10.0), buttons: 0, modifiers: Modifiers::default() }],
    };
    let first = run(&mut core, &mut state, pre);

    // Extract laid rects directly from rendered FillRect/StrokeRect/Text ops.
    let fills: Vec<_> = first
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::FillRect { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect();
    let strokes: Vec<_> = first
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::StrokeRect { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect();
    let texts: Vec<_> = first
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::Text { origin, .. } => Some(*origin),
            _ => None,
        })
        .collect();
    let panel_rect = fills[0];
    let btn_ok_rect = strokes[0];
    let btn_dis_rect = strokes[1];
    let ti_rect = strokes[2];
    let tog_rect = strokes[3];
    let sld_rect = thing_core::layout::Rect { x: fills[4].x, y: fills[5].y, w: fills[4].w, h: fills[5].h };
    let sel_rect = strokes[4];
    let scroller_pt = (20.0, sel_rect.y + sel_rect.h + 10.0);
    let sel_text_origin = texts[texts.len() - 2];
    let plain_text_origin = texts[texts.len() - 1];
    let emb_rect = first
        .ir
        .ops
        .iter()
        .find_map(|c| match c {
            RenderOp::Embed { rect, .. } => Some(*rect),
            _ => None,
        })
        .expect("embed command");
    let scroller_x_pt = (20.0, emb_rect.y - 10.0);
    let scroller_fit_pt = (20.0, emb_rect.y - 30.0);

    // (50, 10) is inside the painted panel.
    assert_eq!(
        core.host_hints(None),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Default, over_surface: true, dragging: false, drag_over_surface: false }
    );
    let _ = panel_rect;

    // Transparent root area (300, 300) passes through.
    assert_eq!(
        core.host_hints(Some((300.0, 300.0))),
        HostHints { wants_pointer: false, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Default, over_surface: false, dragging: false, drag_over_surface: false }
    );
    // Non-selectable text over transparent root passes through.
    assert_eq!(
        core.host_hints(Some((plain_text_origin.0 + 4.0, plain_text_origin.1 + 4.0))),
        HostHints { wants_pointer: false, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Default, over_surface: false, dragging: false, drag_over_surface: false }
    );
    // Selectable text wants pointer and shows Text cursor.
    assert_eq!(
        core.host_hints(Some((sel_text_origin.0 + 4.0, sel_text_origin.1 + 4.0))),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Text, over_surface: true, dragging: false, drag_over_surface: false }
    );
    // Scrollable transparent box wants pointer and wheel.
    assert_eq!(
        core.host_hints(Some(scroller_pt)),
        HostHints { wants_pointer: true, wants_wheel: true, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Default, over_surface: true, dragging: false, drag_over_surface: false }
    );
    // Non-overflowing scroll box (max_scroll == (0, 0)) passes through; horizontal-only overflow wants pointer and wheel.
    assert_eq!(
        core.host_hints(Some(scroller_fit_pt)),
        HostHints { wants_pointer: false, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Default, over_surface: false, dragging: false, drag_over_surface: false }
    );
    assert_eq!(
        core.host_hints(Some(scroller_x_pt)),
        HostHints { wants_pointer: true, wants_wheel: true, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Default, over_surface: true, dragging: false, drag_over_surface: false }
    );
    // Embed leaf wants pointer.
    assert_eq!(
        core.host_hints(Some((emb_rect.x + 4.0, emb_rect.y + 4.0))),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Default, over_surface: true, dragging: false, drag_over_surface: false }
    );

    // Controls: enabled Button -> Pointer, disabled Button -> Default, TextInput -> Text, Toggle/Slider/Select -> Pointer.
    let mid = |r: thing_core::layout::Rect| (r.x + r.w * 0.5, r.y + r.h * 0.5);
    let btn_ok_pt = mid(btn_ok_rect);
    let btn_dis_pt = mid(btn_dis_rect);
    let ti_pt = mid(ti_rect);
    let tog_pt = mid(tog_rect);
    let sld_pt = mid(sld_rect);
    let sel_pt = mid(sel_rect);
    assert_eq!(
        core.host_hints(Some(btn_ok_pt)),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Pointer, over_surface: true, dragging: false, drag_over_surface: false }
    );
    assert_eq!(
        core.host_hints(Some(btn_dis_pt)),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Default, over_surface: true, dragging: false, drag_over_surface: false }
    );
    assert_eq!(
        core.host_hints(Some(ti_pt)),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Text, over_surface: true, dragging: false, drag_over_surface: false }
    );
    assert_eq!(
        core.host_hints(Some(tog_pt)),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Pointer, over_surface: true, dragging: false, drag_over_surface: false }
    );
    assert_eq!(
        core.host_hints(Some(sld_pt)),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Pointer, over_surface: true, dragging: false, drag_over_surface: false }
    );
    assert_eq!(
        core.host_hints(Some(sel_pt)),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Pointer, over_surface: true, dragging: false, drag_over_surface: false }
    );

    // PointerDown on enabled Button sets Press::Target and focus.visible=false -> wants_keyboard stays false.
    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(2),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![InputEvent::PointerDown { at: btn_ok_pt, button: PointerButton::Primary, modifiers: Modifiers::default() }],
        },
    );
    assert_eq!(
        core.host_hints(Some((300.0, 300.0))),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Pointer, over_surface: false, dragging: false, drag_over_surface: false }
    );
    // PointerUp activates btn-ok -> now busy! CursorShape on btn-ok becomes Default while busy.
    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(3),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![InputEvent::PointerUp { at: btn_ok_pt, button: PointerButton::Primary, modifiers: Modifiers::default() }],
        },
    );
    assert_eq!(
        core.host_hints(Some(btn_ok_pt)),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Default, over_surface: true, dragging: false, drag_over_surface: false }
    );

    // Tab sets focus.visible=true -> wants_keyboard becomes true even on non-TextInput focus.
    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(4),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![InputEvent::Key { key: Key::Tab, modifiers: Modifiers::default(), repeat: false }],
        },
    );
    assert!(core.host_hints(Some((300.0, 300.0))).wants_keyboard);

    // Clicking TextInput keeps focus.visible=false yet wants_keyboard=true, and active Press::Select gives Text cursor.
    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(5),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![InputEvent::PointerDown { at: ti_pt, button: PointerButton::Primary, modifiers: Modifiers::default() }],
        },
    );
    assert_eq!(
        core.host_hints(Some((300.0, 300.0))),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: true, cursor_shape: CursorShape::Text, over_surface: false, dragging: false, drag_over_surface: false }
    );
    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(6),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![InputEvent::PointerCancel],
        },
    );
    // PointerCancel cleared tracked pointer_at -> None -> wants_pointer=false, wants_keyboard=true (TextInput focused).
    assert_eq!(
        core.host_hints(None),
        HostHints { wants_pointer: false, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: true, cursor_shape: CursorShape::Default, over_surface: false, dragging: false, drag_over_surface: false }
    );

    // Active Slider drag -> (true, Pointer).
    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(7),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![InputEvent::PointerDown { at: sld_pt, button: PointerButton::Primary, modifiers: Modifiers::default() }],
        },
    );
    assert_eq!(
        core.host_hints(Some((300.0, 300.0))),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Pointer, over_surface: false, dragging: false, drag_over_surface: false }
    );
    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(8),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![InputEvent::PointerCancel],
        },
    );

    // Open Select chooser session overlay -> wants_pointer=true, wants_keyboard=true, Pointer on row else Default.
    let session_out = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(9),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: sel_pt, button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: sel_pt, button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    let sel_color = Theme::std().color("thing.selection").unwrap();
    let row0 = session_out
        .ir
        .ops
        .iter()
        .find_map(|c| match c {
            RenderOp::FillRect { rect, fill: FillPaint::Solid(color), .. } if *color == sel_color => Some(*rect),
            _ => None,
        })
        .expect("highlighted session row");
    assert_eq!(
        core.host_hints(Some((row0.x + 4.0, row0.y + 4.0))),
        HostHints { wants_pointer: true, wants_wheel: true, wants_pointer_handler: false, wants_keyboard: true, cursor_shape: CursorShape::Pointer, over_surface: true, dragging: false, drag_over_surface: false }
    );
    // Hovering on the session list's 1px top border (inside session, not on a row) gives Default cursor and wants_wheel=true.
    assert_eq!(
        core.host_hints(Some((row0.x + 4.0, row0.y - 0.5))),
        HostHints { wants_pointer: true, wants_wheel: true, wants_pointer_handler: false, wants_keyboard: true, cursor_shape: CursorShape::Default, over_surface: true, dragging: false, drag_over_surface: false }
    );
    assert_eq!(
        core.host_hints(Some((300.0, 300.0))),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: true, cursor_shape: CursorShape::Default, over_surface: false, dragging: false, drag_over_surface: false }
    );

    // Modal overlay open: clear pointer_at first so point=None exercises the None branch with modal_floor > 0.
    state.put_value(flag_addr, StateValue::Record(vec![("Open".into(), StateValue::Bool(true))]));
    let modal_out = run(
        &mut core,
        &mut state,
        FrameInput { now: Timestamp(10), viewport: (400.0, 400.0), scale: 1.0, events: vec![InputEvent::PointerCancel] },
    );
    let modal_btn = modal_out
        .ir
        .ops
        .iter()
        .rev()
        .find_map(|c| match c {
            RenderOp::FillRect { rect, .. } => Some(*rect),
            _ => None,
        })
        .expect("modal button fill");
    assert_eq!(
        core.host_hints(None),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: true, cursor_shape: CursorShape::Default, over_surface: false, dragging: false, drag_over_surface: false }
    );
    assert_eq!(
        core.host_hints(Some((300.0, 300.0))),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: true, cursor_shape: CursorShape::Default, over_surface: true, dragging: false, drag_over_surface: false }
    );
    assert_eq!(
        core.host_hints(Some((modal_btn.x + 4.0, modal_btn.y + 4.0))),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: true, cursor_shape: CursorShape::Pointer, over_surface: true, dragging: false, drag_over_surface: false }
    );
    // Clicking modal button sets focus.visible=false on a Button; modal_floor > 0 still keeps wants_keyboard=true.
    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(11),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: (modal_btn.x + 4.0, modal_btn.y + 4.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: (modal_btn.x + 4.0, modal_btn.y + 4.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    assert!(core.host_hints(Some((300.0, 300.0))).wants_keyboard);
}

#[test]
fn host_hints_handle_borders_media_busy_controls_and_frame_errors() {
    let border_paint = |width: f64| Paint {
        background: None,
        border: Some(Border { fill: solid(ColorVal::Rgba(rgba_u8(200, 120, 40, 255))), width: val_f64(width) }),
        radii: radii(0.0),
        shadow: None,
    };
    assert!(FiniteF64::try_new(f64::NAN).is_err());
    let series_addr = Address {
        provider: PROVIDER.into(),
        schema: "gamecult.thing3.test.series.v1".into(),
        key: "s1".into(),
    };
    let series_bind = Bind {
        source: StateSource::Record(StateRef {
            provider: Some(PROVIDER.into()),
            schema: "gamecult.thing3.test.series.v1".into(),
            key: "s1".into(),
        }),
        member: path(&["Series"]),
        format: None,
        transform: None,
    };
    let mut root_style = style();
    root_style.size = Size2 { width: px(400.0), height: px(500.0) };
    root_style.margin = edges(px(0.0));
    root_style.padding = edges(px(0.0));
    root_style.gap = size2(px(0.0), px(0.0));
    root_style.align_items = ItemAlign::Start;
    root_style.justify_content = ContentAlign::Start;

    let root = Node::Box(BoxNode {
        common: common("root"),
        style: root_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![
            sized_box("b-vis", 100.0, 20.0, border_paint(1.0), Overflow::Visible, vec![]),
            sized_box("b-zero", 100.0, 20.0, border_paint(0.0), Overflow::Visible, vec![]),
            sized_box("b-neg", 100.0, 20.0, border_paint(-1.0), Overflow::Visible, vec![]),
            sized_box("b-huge", 100.0, 20.0, border_paint(2_097_153.0), Overflow::Visible, vec![]),
            Node::Image(ImageNode {
                common: common("img"),
                catalog: "icons".into(),
                asset: "logo".into(),
                fit: ImageFit::Unscaled,
                alt: lit_text("Logo"),
                tooltip_node: None,
            }),
            Node::Plot(PlotNode {
                common: common("plot"),
                series: series_bind,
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
            }),
            Node::Use(UseNode {
                common: common("missing-use"),
                composition: CompositionRef { publisher: "nobody".into(), name: seg("absent"), version: ver(1) },
                args: vec![],
            }),
            Node::Toggle(ToggleNode {
                common: common("tog"),
                checked: lit_bool(false),
                on_change: command("toggle"),
                enabled: None,
            }),
            Node::Slider(SliderNode {
                common: common("sld"),
                min: fin(0.0),
                max: fin(10.0),
                step: non_neg(1.0),
                value: val_f64(5.0),
                commit: command("slide"),
                on_scrub: None,
                enabled: None,
            }),
            Node::Select(SelectNode {
                common: common("sel"),
                options: OptionList::Literal(LiteralOptions {
                    options: vec![
                        SelectOption { value: "a".into(), label: "Alpha".into() },
                        SelectOption { value: "b".into(), label: "Beta".into() },
                    ],
                }),
                value: record_bind(path(&["Choice"]), None),
                on_change: command("pick"),
                enabled: None,
            }),
        ],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let decl = |id: &str| CommandDecl {
        id: id.into(),
        payload_schema: format!("gamecult.thing3.test.{id}.v1"),
        captures: vec![],
        confirm: None,
    };
    let doc = SurfaceDocument {
        provider_id: PROVIDER.into(),
        label: seg("cov"),
        version: ver(1),
        title: "cov".into(),
        root,
        commands: vec![decl("toggle"), decl("slide"), decl("pick")],
        shortcuts: vec![],
        styles: None,
    };
    let catalog = AssetCatalog {
        provider_id: PROVIDER.into(),
        catalog_id: seg("icons"),
        version: ver(1),
        assets: vec![AssetEntry {
            id: "logo".into(),
            media_type: "image/png".into(),
            uri: "asset://logo.png".into(),
            width: thing_testkit::build::count(32),
            height: thing_testkit::build::count(24),
        }],
    };
    let mut state = MemState::new();
    state.put(&doc.provider_id, &doc);
    state.put(&catalog.provider_id, &catalog);
    state.put_value(
        series_addr,
        StateValue::Record(vec![("Series".into(), StateValue::List(vec![StateValue::Float(1.0), StateValue::Float(2.0)]))]),
    );

    let mut core = fresh();
    show(&mut core, &doc);
    let out = run(&mut core, &mut state, input((400.0, 500.0), 1.0));

    let img_rect = out
        .ir
        .ops
        .iter()
        .find_map(|c| match c {
            RenderOp::Image { rect, .. } => Some(*rect),
            _ => None,
        })
        .expect("image command");
    let poly_pt = out
        .ir
        .ops
        .iter()
        .find_map(|c| match c {
            RenderOp::Path { ops, stroke: Some(_), .. } => {
                let path_ops = out.ir.path_ops(*ops).unwrap();
                let (x0, y0) = match path_ops[0] {
                    thing_core::render::PathOp::MoveTo { x, y } => (x, y),
                    _ => return None,
                };
                let (x1, y1) = match path_ops[1] {
                    thing_core::render::PathOp::LineTo { x, y } => (x, y),
                    _ => return None,
                };
                Some(((x0 + x1) * 0.5, (y0 + y1) * 0.5))
            }
            _ => None,
        })
        .expect("plot crest path");
    let strokes: Vec<_> = out
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::StrokeRect { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect();
    // StrokeRect order: [0]=b-vis, [1]=missing-use, [2]=tog, [3]=sel; Slider uses FillRects after b-vis/img/plot.
    let vis_rect = strokes[0];
    let use_rect = strokes[1];
    let tog_rect = strokes[2];
    let sel_rect = strokes[3];
    let sld_pt = (20.0, (tog_rect.y + tog_rect.h + sel_rect.y) * 0.5);
    let mid = |r: thing_core::layout::Rect| (r.x + r.w * 0.5, r.y + r.h * 0.5);

    // Border-only Box: width 1.0 wants pointer; width 0.0 / -1.0 / NaN / >MAX_DEVICE pass through.
    assert_eq!(
        core.host_hints(Some(mid(vis_rect))),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Default, over_surface: true, dragging: false, drag_over_surface: false }
    );
    for (idx, label) in [(1, "zero"), (2, "neg"), (3, "huge")] {
        let y = 20.0 * idx as f32 + 10.0;
        assert_eq!(
            core.host_hints(Some((20.0, y))),
            HostHints { wants_pointer: false, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Default, over_surface: false, dragging: false, drag_over_surface: false },
            "border box {label} at y={y} must pass through"
        );
    }

    // Individual media/placeholder arms: Image, Plot, and Use each report wants_pointer=true.
    assert_eq!(
        core.host_hints(Some(mid(img_rect))),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Default, over_surface: true, dragging: false, drag_over_surface: false }
    );
    assert_eq!(
        core.host_hints(Some(poly_pt)),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Default, over_surface: true, dragging: false, drag_over_surface: false }
    );
    assert_eq!(
        core.host_hints(Some(mid(use_rect))),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Default, over_surface: true, dragging: false, drag_over_surface: false }
    );

    // Toggle, Slider, and Select start non-busy (Pointer) and drop to Default while busy.
    let tog_pt = mid(tog_rect);
    let sel_pt = mid(sel_rect);
    assert_eq!(core.host_hints(Some(tog_pt)).cursor_shape, CursorShape::Pointer);
    assert_eq!(core.host_hints(Some(sld_pt)).cursor_shape, CursorShape::Pointer);
    assert_eq!(core.host_hints(Some(sel_pt)).cursor_shape, CursorShape::Pointer);

    // Activate Toggle -> busy.
    let tog_act = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(2),
            viewport: (400.0, 500.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: tog_pt, button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: tog_pt, button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    assert_eq!(tog_act.outbound.len(), 1);
    assert_eq!(
        core.host_hints(Some(tog_pt)),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Default, over_surface: true, dragging: false, drag_over_surface: false }
    );

    // Drag & release Slider -> busy.
    let sld_act = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(3),
            viewport: (400.0, 500.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: sld_pt, button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerMove { at: (sld_pt.0 + 30.0, sld_pt.1), buttons: 0, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: (sld_pt.0 + 30.0, sld_pt.1), button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    assert_eq!(sld_act.outbound.len(), 1);
    assert_eq!(
        core.host_hints(Some(sld_pt)),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Default, over_surface: true, dragging: false, drag_over_surface: false }
    );

    // Open Select and pick row 0 -> busy.
    let sel_open = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(4),
            viewport: (400.0, 500.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: sel_pt, button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: sel_pt, button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    let sel_color = Theme::std().color("thing.selection").unwrap();
    let row0 = sel_open
        .ir
        .ops
        .iter()
        .find_map(|c| match c {
            RenderOp::FillRect { rect, fill: FillPaint::Solid(color), .. } if *color == sel_color => Some(*rect),
            _ => None,
        })
        .expect("session row");
    let sel_act = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(5),
            viewport: (400.0, 500.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: mid(row0), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: mid(row0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    assert_eq!(sel_act.outbound.len(), 1);
    assert_eq!(
        core.host_hints(Some(sel_pt)),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Default, over_surface: true, dragging: false, drag_over_surface: false }
    );
}

#[test]
fn host_hints_reset_on_frame_error_and_recover() {
    let btn = Node::Button(ButtonNode {
        common: common("btn"),
        content: vec![text("btn-txt", "OK")],
        on_activate: command("go"),
        enabled: lit_bool(true),
        active: None,
        tooltip_node: None,
        arg: None,
    });
    let modal = Node::Overlay(OverlayNode {
        common: common("modal"),
        anchor: Anchor::Viewport,
        modal: true,
        dismiss: command("go"),
        children: vec![btn],
    });
    let mut root_style = style();
    root_style.size = Size2 { width: px(400.0), height: px(300.0) };
    let doc = SurfaceDocument {
        provider_id: PROVIDER.into(),
        label: seg("err"),
        version: ver(1),
        title: "err".into(),
        root: Node::Box(BoxNode { common: common("root"), style: root_style, paint: plain_paint(), role: Role::Group, children: vec![modal.clone()], on_pointer: None, on_wheel: None, tooltip_node: None }),
        commands: vec![CommandDecl {
            id: "go".into(),
            payload_schema: "gamecult.thing3.test.go.v1".into(),
            captures: vec![],
            confirm: None,
        }],
        shortcuts: vec![],
        styles: None,
    };
    let mut state = MemState::new();
    state.put(&doc.provider_id, &doc);
    let mut core = fresh();
    show(&mut core, &doc);

    let first = run(&mut core, &mut state, input((400.0, 300.0), 1.0));
    assert!(!first.ir.ops.is_empty());
    let btn_rect = first
        .ir
        .ops
        .iter()
        .find_map(|c| match c {
            RenderOp::StrokeRect { rect, .. } => Some(*rect),
            _ => None,
        })
        .expect("modal button stroke");
    let btn_pt = (btn_rect.x + btn_rect.w * 0.5, btn_rect.y + btn_rect.h * 0.5);
    assert_eq!(
        core.host_hints(Some(btn_pt)),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: true, cursor_shape: CursorShape::Pointer, over_surface: true, dragging: false, drag_over_surface: false }
    );

    // Every LayoutError::Frame case draws 0 commands and resets host_hints to default.
    for (viewport, scale) in [((0.0, 300.0), 1.0), ((400.0, 0.0), 1.0), ((400.0, 300.0), 0.0), ((400.0, 300.0), 2048.0)] {
        let out = run(&mut core, &mut state, input(viewport, scale));
        assert!(out.ir.ops.is_empty());
        assert_eq!(core.host_hints(None), HostHints::default());
        assert_eq!(core.host_hints(Some(btn_pt)), HostHints::default());
    }

    // Valid viewport restores commands and hints cleanly.
    let recovered = run(&mut core, &mut state, input((400.0, 300.0), 1.0));
    assert_eq!(recovered.ir, first.ir);
    assert_eq!(
        core.host_hints(Some(btn_pt)),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: true, cursor_shape: CursorShape::Pointer, over_surface: true, dragging: false, drag_over_surface: false }
    );

    // Frame error followed by LayoutOutOfRange falls back to drawing the last good frame and keeps matching hints.
    let err_out = run(&mut core, &mut state, input((0.0, 300.0), 1.0));
    assert!(err_out.ir.ops.is_empty());
    assert_eq!(core.host_hints(Some(btn_pt)), HostHints::default());

    let mut huge_doc = wide(2);
    huge_doc.label = seg("err");
    huge_doc.commands = doc.commands.clone();
    if let Node::Box(root) = &mut huge_doc.root {
        root.children.insert(0, modal);
    }
    state.put(&doc.provider_id, &huge_doc);
    let fallback = run(&mut core, &mut state, input((400.0, 300.0), 1.0));
    assert_eq!(fallback.ir, first.ir);
    assert_eq!(codes(&fallback), vec![Code::LayoutOutOfRange]);
    assert_eq!(
        core.host_hints(Some(btn_pt)),
        HostHints { wants_pointer: true, wants_wheel: false, wants_pointer_handler: false, wants_keyboard: true, cursor_shape: CursorShape::Pointer, over_surface: true, dragging: false, drag_over_surface: false }
    );
}

#[test]
fn clear_focus_preserves_modal_trap_ends_compose_restores_slider_and_blocks_ghost_session_hits() {
    let modal_flag = ValBool::Bind(Bind {
        source: StateSource::Record(StateRef {
            provider: Some(PROVIDER.into()),
            schema: "gamecult.thing3.test.flag.v1".into(),
            key: "modal".into(),
        }),
        member: path(&["Open"]),
        format: None,
        transform: None,
    });
    let flag_addr = Address {
        provider: PROVIDER.into(),
        schema: "gamecult.thing3.test.flag.v1".into(),
        key: "modal".into(),
    };
    let mut root_style = style();
    root_style.size = Size2 { width: px(400.0), height: px(400.0) };
    root_style.margin = edges(px(0.0));
    root_style.padding = edges(px(0.0));
    root_style.gap = size2(px(0.0), px(0.0));
    root_style.align_items = ItemAlign::Start;
    root_style.justify_content = ContentAlign::Start;

    let doc = SurfaceDocument {
        provider_id: PROVIDER.into(),
        label: seg("blur"),
        version: ver(1),
        title: "blur".into(),
        root: Node::Box(BoxNode {
            common: common("root"),
            style: root_style,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![
                Node::Select(SelectNode {
                    common: common("sel"),
                    options: OptionList::Literal(LiteralOptions {
                        options: vec![
                            SelectOption { value: "a".into(), label: "Alpha".into() },
                            SelectOption { value: "b".into(), label: "Beta".into() },
                            SelectOption { value: "c".into(), label: "Gamma".into() },
                        ],
                    }),
                    value: record_bind(path(&["Choice"]), None),
                    on_change: command("pick"),
                    enabled: None,
                }),
                sized_box(
                    "under-scroll",
                    160.0,
                    32.0,
                    plain_paint(),
                    Overflow::Scroll,
                    vec![
                        Node::Button(ButtonNode {
                            common: common("under-btn"),
                            content: vec![text("under-btn-txt", "Under")],
                            on_activate: command("under"),
                            enabled: lit_bool(true),
                            active: None,
                            tooltip_node: None,
                            arg: None,
                        }),
                        sized_box("under-spacer", 160.0, 120.0, plain_paint(), Overflow::Visible, vec![]),
                    ],
                ),
                Node::Slider(SliderNode {
                    common: common("sld"),
                    min: fin(0.0),
                    max: fin(10.0),
                    step: non_neg(1.0),
                    value: val_f64(5.0),
                    commit: command("slide"),
                    on_scrub: None,
                    enabled: None,
                }),
                Node::TextInput(TextInputNode {
                    common: common("ti"),
                    input_kind: InputKind::Text,
                    placeholder: lit_text(""),
                    initial: lit_text("abc"),
                    multiline: false,
                    submit: command("submit"),
                    on_change: None,
                    enabled: None,
                    read_only: None,
                    max_length: None,
                }),
                Node::Button(ButtonNode {
                    common: common("opener"),
                    content: vec![text("opener-txt", "Open")],
                    on_activate: command("open"),
                    enabled: lit_bool(true),
                    active: None,
                    tooltip_node: None,
                    arg: None,
                }),
                Node::Overlay(OverlayNode {
                    common: NodeCommon { visible: modal_flag, ..common("modal") },
                    anchor: Anchor::Viewport,
                    modal: true,
                    dismiss: command("dismiss"),
                    children: vec![Node::Button(ButtonNode {
                        common: common("modal-btn"),
                        content: vec![text("modal-btn-txt", "ModalBtn")],
                        on_activate: command("modal_cmd"),
                        enabled: lit_bool(true),
                        active: None,
                        tooltip_node: None,
                        arg: None,
                    })],
                }),
            ],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        }),
        commands: vec!["pick", "under", "slide", "submit", "open", "dismiss", "modal_cmd"]
            .into_iter()
            .map(|id| CommandDecl {
                id: id.into(),
                payload_schema: format!("gamecult.thing3.test.{id}.v1"),
                captures: vec![nid("ti"), nid("sld")],
                confirm: None,
            })
            .collect(),
            shortcuts: vec![],
            styles: None,
    };

    let mut state = MemState::new();
    state.put(&doc.provider_id, &doc);
    state.put_value(flag_addr.clone(), StateValue::Record(vec![("Open".into(), StateValue::Bool(false))]));
    let mut core = fresh();
    show(&mut core, &doc);

    let first = run(&mut core, &mut state, input((400.0, 400.0), 1.0));
    let strokes: Vec<_> = first
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::StrokeRect { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect();
    let fills: Vec<_> = first
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::FillRect { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect();
    // strokes: [0]=sel, [1]=under-btn, [2]=ti, [3]=opener
    let sel_rect = strokes[0];
    let under_btn_rect = strokes[1];
    let ti_rect = strokes[2];
    let opener_rect = strokes[3];
    // sld track is fills[0] (root/scroll/spacer are plain_paint), knob is fills[1]
    let sld_rect = Rect { x: fills[0].x, y: fills[1].y, w: fills[0].w, h: fills[1].h };
    let mid = |r: Rect| (r.x + r.w * 0.5, r.y + r.h * 0.5);

    // 1. Open Select overlay over under-scroll / under-btn, then clear_focus() -> zero ghost overlay hits.
    let opened = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(1),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: mid(sel_rect), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: mid(sel_rect), button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    let sel_color = Theme::std().color("thing.selection").unwrap();
    let row0 = opened
        .ir
        .ops
        .iter()
        .find_map(|c| match c {
            RenderOp::FillRect { rect, fill: FillPaint::Solid(color), .. } if *color == sel_color => Some(*rect),
            _ => None,
        })
        .expect("session row0");
    let row_pt = mid(under_btn_rect);
    assert!(row_pt.0 >= row0.x && row_pt.0 < row0.x + row0.w);
    assert_eq!(
        core.host_hints(Some(row_pt)),
        HostHints { wants_pointer: true, wants_wheel: true, wants_pointer_handler: false, wants_keyboard: true, cursor_shape: CursorShape::Pointer, over_surface: true, dragging: false, drag_over_surface: false }
    );

    core.clear_focus();
    // Immediately before next frame(): ghost overlay is ignored, wants_keyboard is false, and host_hints sees under-btn inside under-scroll.
    assert_eq!(
        core.host_hints(Some(row_pt)),
        HostHints { wants_pointer: true, wants_wheel: true, wants_pointer_handler: false, wants_keyboard: false, cursor_shape: CursorShape::Pointer, over_surface: true, dragging: false, drag_over_surface: false }
    );
    // Clicking row_pt on the next frame activates "under" (not "pick"), and wheel scrolls "under-scroll" (not ghost overlay).
    let after_blur = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(2),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![
                InputEvent::Wheel { at: row_pt, delta: (0.0, 20.0), unit: WheelUnit::Units, modifiers: Modifiers::default() },
                InputEvent::PointerDown { at: row_pt, button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: row_pt, button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    assert_eq!(after_blur.outbound.len(), 1);
    assert_eq!(after_blur.outbound[0].command, "under");
    let scrolled_under_btn = after_blur
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::StrokeRect { rect, .. } => Some(*rect),
            _ => None,
        })
        .nth(1)
        .unwrap();
    assert!(scrolled_under_btn.y < under_btn_rect.y, "wheel must scroll underlying scroller");

    // 2. Slider drag + clear_focus() restores prior value and cancels commit.
    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(3),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: mid(sld_rect), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerMove { at: (sld_rect.x + sld_rect.w * 0.9, mid(sld_rect).1), buttons: 0, modifiers: Modifiers::default() },
            ],
        },
    );
    core.clear_focus();
    let sld_up = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(4),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![InputEvent::PointerUp { at: (sld_rect.x + sld_rect.w * 0.9, mid(sld_rect).1), button: PointerButton::Primary, modifiers: Modifiers::default() }],
        },
    );
    assert!(sld_up.outbound.is_empty());
    let restored_knob = sld_up
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::FillRect { rect, .. } => Some(*rect),
            _ => None,
        })
        .nth(1)
        .unwrap();
    assert!((restored_knob.x - fills[1].x).abs() < 1e-3);

    // 3. IME compose + clear_focus() ends compose without committing preedit.
    let focused_ti = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(5),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: mid(ti_rect), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: mid(ti_rect), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::Compose { text: "pre".into(), cursor: Some((0, 3)) },
            ],
        },
    );
    assert!(focused_ti.ime.is_some());
    assert!(core.host_hints(None).wants_keyboard);
    core.clear_focus();
    assert!(!core.host_hints(None).wants_keyboard);
    let after_compose_blur = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(6),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![InputEvent::Text("X".into())],
        },
    );
    assert!(after_compose_blur.ime.is_none());
    let texts: Vec<_> = after_compose_blur
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::Text { run: TextRunRef::Glyphs { glyphs, .. }, .. } => Some(after_compose_blur.ir.glyphs(*glyphs).unwrap().len()),
            _ => None,
        })
        .collect();
    // "abc" has 3 glyphs (not "abcpre" or "abcX").
    assert!(texts.contains(&3));

    // 4. Modal trap preserved across clear_focus() + wants_keyboard true with modal + opener restored on close.
    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(7),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: mid(opener_rect), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerCancel,
            ],
        },
    );
    state.put_value(flag_addr.clone(), StateValue::Record(vec![("Open".into(), StateValue::Bool(true))]));
    run(&mut core, &mut state, input((400.0, 400.0), 1.0));
    assert!(core.host_hints(None).wants_keyboard);

    core.clear_focus();
    // Modal floor > 0 keeps wants_keyboard true even while focus is cleared.
    assert!(core.host_hints(None).wants_keyboard);

    // Closing modal restores saved opener focus.
    state.put_value(flag_addr, StateValue::Record(vec![("Open".into(), StateValue::Bool(false))]));
    run(&mut core, &mut state, input((400.0, 400.0), 1.0));
    let activate_opener = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(8),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![InputEvent::Key { key: Key::Enter, modifiers: Modifiers::default(), repeat: false }],
        },
    );
    assert_eq!(activate_opener.outbound.len(), 1);
    assert_eq!(activate_opener.outbound[0].command, "open");
}

#[test]
fn reset_drafts_isolates_surfaces_closes_chooser_and_prevents_drag_resurrection() {
    let make_doc = |label: &str| {
        let mut root_style = style();
        root_style.size = Size2 { width: px(400.0), height: px(300.0) };
        root_style.margin = edges(px(0.0));
        root_style.padding = edges(px(0.0));
        root_style.gap = size2(px(0.0), px(0.0));
        root_style.align_items = ItemAlign::Start;
        root_style.justify_content = ContentAlign::Start;
        SurfaceDocument {
            provider_id: PROVIDER.into(),
            label: seg(label),
            version: ver(1),
            title: label.into(),
            root: Node::Box(BoxNode {
                common: common("root"),
                style: root_style,
                paint: plain_paint(),
                role: Role::Group,
                children: vec![
                    Node::TextInput(TextInputNode {
                        common: common("ti"),
                        input_kind: InputKind::Text,
                        placeholder: lit_text(""),
                        initial: lit_text("init"),
                        multiline: false,
                        submit: command("submit"),
                        on_change: None,
                        enabled: None,
                        read_only: None,
                        max_length: None,
                    }),
                    Node::Slider(SliderNode {
                        common: common("sld"),
                        min: fin(0.0),
                        max: fin(10.0),
                        step: non_neg(1.0),
                        value: val_f64(5.0),
                        commit: command("slide"),
                        on_scrub: None,
                        enabled: None,
                    }),
                    Node::Select(SelectNode {
                        common: common("sel"),
                        options: OptionList::Literal(LiteralOptions {
                            options: vec![SelectOption { value: "a".into(), label: "Alpha".into() }],
                        }),
                        value: record_bind(path(&["Choice"]), None),
                        on_change: command("pick"),
                        enabled: None,
                    }),
                    Node::Button(ButtonNode {
                        common: common("check"),
                        content: vec![text("check-txt", "Check")],
                        on_activate: command("check"),
                        enabled: lit_bool(true),
                        active: None,
                        tooltip_node: None,
                        arg: None,
                    }),
                ],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            commands: vec!["submit", "slide", "pick", "check"]
                .into_iter()
                .map(|id| CommandDecl {
                    id: id.into(),
                    payload_schema: format!("gamecult.thing3.test.{id}.v1"),
                    captures: vec![nid("ti")],
                    confirm: None,
                })
                .collect(),
                shortcuts: vec![],
                styles: None,
        }
    };
    let doc_a = make_doc("reset-a");
    let doc_b = make_doc("reset-b");
    let mut state = MemState::new();
    state.put(&doc_a.provider_id, &doc_a);
    state.put(&doc_b.provider_id, &doc_b);
    let mut core = fresh();
    let mid = |r: Rect| (r.x + r.w * 0.5, r.y + r.h * 0.5);

    // Put draft on doc_b ("initB").
    show(&mut core, &doc_b);
    let fb = run(&mut core, &mut state, input((400.0, 300.0), 1.0));
    let ti_b = fb.ir.ops.iter().find_map(|c| match c { RenderOp::StrokeRect { rect, .. } => Some(*rect), _ => None }).unwrap();
    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(1),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: mid(ti_b), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: mid(ti_b), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::Text("B".into()),
            ],
        },
    );

    // Switch to doc_a, edit ti-a ("initA") and open sel chooser.
    show(&mut core, &doc_a);
    let fa = run(&mut core, &mut state, input((400.0, 300.0), 1.0));
    let strokes: Vec<_> = fa.ir.ops.iter().filter_map(|c| match c { RenderOp::StrokeRect { rect, .. } => Some(*rect), _ => None }).collect();
    let fills: Vec<_> = fa.ir.ops.iter().filter_map(|c| match c { RenderOp::FillRect { rect, .. } => Some(*rect), _ => None }).collect();
    let (ti_a, sel_a, check_a) = (strokes[0], strokes[1], strokes[2]);
    let sld_a = Rect { x: fills[0].x, y: fills[1].y, w: fills[0].w, h: fills[1].h };

    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(2),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: mid(ti_a), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: mid(ti_a), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::Text("A".into()),
                InputEvent::PointerDown { at: mid(sel_a), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: mid(sel_a), button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    assert!(core.host_hints(None).wants_keyboard);

    // Purging doc_b leaves doc_a's open chooser and draft untouched.
    core.reset_drafts(Some(&doc_b.record_key()));
    assert!(core.host_hints(None).wants_keyboard);

    // Purging doc_a closes doc_a's chooser immediately and discards ti-a's draft.
    core.reset_drafts(Some(&doc_a.record_key()));
    assert!(!core.host_hints(None).wants_keyboard);
    let sub_a = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(3),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: mid(ti_a), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: mid(ti_a), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::Key { key: Key::Enter, modifiers: Modifiers::default(), repeat: false },
            ],
        },
    );
    assert_eq!(sub_a.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "init".into() }));

    // Mid-drag reset_drafts must NOT resurrect Slider prior on PointerCancel or PointerUp.
    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(4),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: mid(sld_a), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerMove { at: (sld_a.x + sld_a.w * 0.9, mid(sld_a).1), buttons: 0, modifiers: Modifiers::default() },
            ],
        },
    );
    core.reset_drafts(Some(&doc_a.record_key()));
    let after_cancel = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(5),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![InputEvent::PointerCancel],
        },
    );
    assert!(after_cancel.outbound.is_empty());
    let knob_after = after_cancel.ir.ops.iter().filter_map(|c| match c { RenderOp::FillRect { rect, .. } => Some(*rect), _ => None }).nth(1).unwrap();
    assert!((knob_after.x - fills[1].x).abs() < 1e-3);

    // Edit doc_a again, then reset_drafts(None) purges all surfaces.
    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(6),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: mid(ti_a), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: mid(ti_a), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::Text("Z".into()),
            ],
        },
    );
    core.reset_drafts(None);
    let sub_a2 = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(7),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: mid(check_a), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: mid(check_a), button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    assert_eq!(sub_a2.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "init".into() }));

    show(&mut core, &doc_b);
    run(&mut core, &mut state, input((400.0, 300.0), 1.0));
    let sub_b = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(8),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: mid(ti_b), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: mid(ti_b), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::Key { key: Key::Enter, modifiers: Modifiers::default(), repeat: false },
            ],
        },
    );
    assert_eq!(sub_b.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "init".into() }));
}

#[test]
fn clear_surface_with_drafts_purges_shown_only_immediately_and_survives_mid_drag_switch() {
    let mut root_style = style();
    root_style.size = Size2 { width: px(400.0), height: px(300.0) };
    root_style.margin = edges(px(0.0));
    root_style.padding = edges(px(0.0));
    root_style.gap = size2(px(0.0), px(0.0));
    root_style.align_items = ItemAlign::Start;
    root_style.justify_content = ContentAlign::Start;
    let doc = SurfaceDocument {
        provider_id: PROVIDER.into(),
        label: seg("clear-drafts"),
        version: ver(1),
        title: "clear-drafts".into(),
        root: Node::Box(BoxNode {
            common: common("root"),
            style: root_style,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![
                Node::TextInput(TextInputNode {
                    common: common("ti"),
                    input_kind: InputKind::Text,
                    placeholder: lit_text(""),
                    initial: lit_text("base"),
                    multiline: false,
                    submit: command("submit"),
                    on_change: None,
                    enabled: None,
                    read_only: None,
                    max_length: None,
                }),
                Node::Slider(SliderNode {
                    common: common("sld"),
                    min: fin(0.0),
                    max: fin(10.0),
                    step: non_neg(1.0),
                    value: val_f64(5.0),
                    commit: command("slide"),
                    on_scrub: None,
                    enabled: None,
                }),
                Node::Button(ButtonNode {
                    common: common("check"),
                    content: vec![text("check-txt", "Check")],
                    on_activate: command("check"),
                    enabled: lit_bool(true),
                    active: None,
                    tooltip_node: None,
                    arg: None,
                }),
            ],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        }),
        commands: vec![
            CommandDecl {
                id: "submit".into(),
                payload_schema: "gamecult.thing3.test.submit.v1".into(),
                captures: vec![nid("ti")],
                confirm: None,
            },
            CommandDecl {
                id: "slide".into(),
                payload_schema: "gamecult.thing3.test.slide.v1".into(),
                captures: vec![nid("sld")],
                confirm: None,
            },
            CommandDecl {
                id: "check".into(),
                payload_schema: "gamecult.thing3.test.check.v1".into(),
                captures: vec![nid("ti")],
                confirm: None,
            },
        ],
        shortcuts: vec![],
        styles: None,
    };
    let mut state = MemState::new();
    state.put(&doc.provider_id, &doc);
    let mut core = fresh();
    let mid = |r: Rect| (r.x + r.w * 0.5, r.y + r.h * 0.5);

    show(&mut core, &doc);
    let f1 = run(&mut core, &mut state, input((400.0, 300.0), 1.0));
    let strokes: Vec<_> = f1.ir.ops.iter().filter_map(|c| match c { RenderOp::StrokeRect { rect, .. } => Some(*rect), _ => None }).collect();
    let (ti_rect, check_rect) = (strokes[0], strokes[1]);
    let fills: Vec<_> = f1.ir.ops.iter().filter_map(|c| match c { RenderOp::FillRect { rect, .. } => Some(*rect), _ => None }).collect();
    let sld_rect = Rect { x: fills[0].x, y: fills[1].y, w: fills[0].w, h: fills[1].h };

    // Edit ti and start a Slider drag.
    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(1),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: mid(ti_rect), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: mid(ti_rect), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::Text("!".into()),
                InputEvent::PointerDown { at: mid(sld_rect), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerMove { at: (sld_rect.x + sld_rect.w * 0.9, mid(sld_rect).1), buttons: 0, modifiers: Modifiers::default() },
            ],
        },
    );

    // clear_surface_with_drafts(true) purges immediately even if show(same) cancels the switch before frame().
    core.clear_surface_with_drafts(true);
    show(&mut core, &doc);
    let f_cancelled = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(2),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![InputEvent::PointerUp { at: (sld_rect.x + sld_rect.w * 0.9, mid(sld_rect).1), button: PointerButton::Primary, modifiers: Modifiers::default() }],
        },
    );
    assert!(f_cancelled.outbound.is_empty(), "mid-drag clear_surface_with_drafts must not commit slider");
    let sub1 = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(3),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: mid(ti_rect), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: mid(ti_rect), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::Key { key: Key::Enter, modifiers: Modifiers::default(), repeat: false },
            ],
        },
    );
    assert_eq!(sub1.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "base".into() }));

    // clear_surface_with_drafts(false) preserves drafts when shown is cleared, and a subsequent
    // clear_surface_with_drafts(true) while shown is None must NOT purge a pending wanted surface.
    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(4),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![InputEvent::Text("KEEP".into())],
        },
    );
    core.clear_surface_with_drafts(false);
    let cleared = run(&mut core, &mut state, input((400.0, 300.0), 1.0));
    assert!(cleared.ir.ops.is_empty());

    // Set wanted = Some(doc) while shown is None, then call clear_surface_with_drafts(true).
    show(&mut core, &doc);
    core.clear_surface_with_drafts(true);
    show(&mut core, &doc);
    run(&mut core, &mut state, input((400.0, 300.0), 1.0));
    let sub2 = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(5),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: mid(check_rect), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: mid(check_rect), button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    assert_eq!(sub2.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "baseKEEP".into() }));
}

#[test]
fn has_active_press_tracks_pointer_press_and_release() {
    let doc = SurfaceDocument {
        provider_id: "provider.a".into(),
        label: seg("press"),
        version: ver(1),
        title: "Press".into(),
        root: boxed(
            "root",
            vec![Node::Button(ButtonNode {
                common: common("btn"),
                content: vec![text("btn-txt", "Press")],
                on_activate: command("go"),
                enabled: lit_bool(true),
                active: None,
                tooltip_node: None,
                arg: None,
            })],
        ),
        commands: vec![CommandDecl {
            id: "go".into(),
            payload_schema: "gamecult.thing3.test.go.v1".into(),
            captures: vec![],
            confirm: None,
        }],
        shortcuts: vec![],
        styles: None,
    };
    let mut state = MemState::new();
    state.put(&doc.provider_id, &doc);
    let mut core = fresh();
    show(&mut core, &doc);
    let first = run(&mut core, &mut state, input((300.0, 200.0), 1.0));
    assert!(!core.has_active_press());
    let btn = first
        .ir
        .ops
        .iter()
        .find_map(|op| match op {
            RenderOp::StrokeRect { rect, .. } => Some(*rect),
            _ => None,
        })
        .expect("btn stroke");
    let center = (btn.x + btn.w * 0.5, btn.y + btn.h * 0.5);

    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(1),
            viewport: (300.0, 200.0),
            scale: 1.0,
            events: vec![InputEvent::PointerDown {
                at: center,
                button: PointerButton::Primary,
                modifiers: Modifiers::default(),
            }],
        },
    );
    assert!(core.has_active_press());

    let released = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(2),
            viewport: (300.0, 200.0),
            scale: 1.0,
            events: vec![InputEvent::PointerUp {
                at: center,
                button: PointerButton::Primary,
                modifiers: Modifiers::default(),
            }],
        },
    );
    assert!(!core.has_active_press());
    assert_eq!(released.outbound.len(), 1);
    assert_eq!(released.outbound[0].command, "go");
}

#[test]
fn draggable_scrollbars_vertical_horizontal_track_click_cancel_blur_reconcile_escape() {
    let flag_addr = Address {
        provider: PROVIDER.into(),
        schema: "gamecult.thing3.test.flag.v1".into(),
        key: "sb_modal".into(),
    };
    let modal_visible = ValBool::Bind(Bind {
        source: StateSource::Record(StateRef {
            provider: Some(PROVIDER.into()),
            schema: "gamecult.thing3.test.flag.v1".into(),
            key: "sb_modal".into(),
        }),
        member: path(&["Open"]),
        format: None,
        transform: None,
    });
    let scroller = sized_box(
        "pane",
        100.0,
        100.0,
        plain_paint(),
        Overflow::Scroll,
        vec![sized_box("content", 300.0, 300.0, plain_paint(), Overflow::Visible, vec![])],
    );
    let modal = Node::Overlay(OverlayNode {
        common: NodeCommon { visible: modal_visible, ..common("modal") },
        anchor: Anchor::Viewport,
        modal: true,
        dismiss: command("dismiss"),
        children: vec![sized_box("dlg", 40.0, 40.0, plain_paint(), Overflow::Visible, vec![])],
    });
    let doc = SurfaceDocument {
        provider_id: PROVIDER.into(),
        label: seg("scrollbars"),
        version: ver(1),
        title: "Scrollbars".into(),
        root: boxed("root", vec![scroller, modal]),
        commands: vec![CommandDecl {
            id: "dismiss".into(),
            payload_schema: "gamecult.thing3.test.dismiss.v1".into(),
            captures: vec![],
            confirm: None,
        }],
        shortcuts: vec![],
        styles: None,
    };

    let mut state = MemState::new();
    state.put(&doc.provider_id, &doc);
    state.put_value(flag_addr.clone(), StateValue::Record(vec![("Open".into(), StateValue::Bool(false))]));
    let mut core = fresh();
    show(&mut core, &doc);

    let thumb_color = Theme::std().color("thing.scrollbar.thumb").unwrap();
    let thumbs_of = |out: &FrameOutput| -> Vec<Rect> {
        out.ir
            .ops
            .iter()
            .filter_map(|op| match op {
                RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == thumb_color => Some(*rect),
                _ => None,
            })
            .collect()
    };

    let f0 = run(&mut core, &mut state, input((200.0, 200.0), 1.0));
    let t0 = thumbs_of(&f0);
    assert_eq!(t0.len(), 2, "expected vertical + horizontal scrollbar thumbs");
    let v_thumb = t0[0];
    let h_thumb = t0[1];
    let v_start_y = v_thumb.y;
    let h_start_x = h_thumb.x;

    // 1. Grab vertical thumb near its top (v_start_y + 5) and drag down by 30px -> thumb_y moves cleanly by 30px.
    let f1 = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(1),
            viewport: (200.0, 200.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: (v_thumb.x + 2.0, v_start_y + 5.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    assert!(core.has_active_press());
    // Pressing thumb directly must not jump!
    assert!((thumbs_of(&f1)[0].y - v_start_y).abs() < 1e-3);

    let f2 = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(2),
            viewport: (200.0, 200.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerMove { at: (v_thumb.x + 2.0, v_start_y + 35.0), buttons: 1, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: (v_thumb.x + 2.0, v_start_y + 35.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    assert!(!core.has_active_press());
    let v_after = thumbs_of(&f2)[0];
    assert!((v_after.y - (v_start_y + 30.0)).abs() < 1e-3, "expected v_thumb.y == {}, got {}", v_start_y + 30.0, v_after.y);

    // 2. Grab horizontal thumb and drag right by 20px, then cancel with Escape -> stays active until Escape, then cleared.
    let f3 = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(3),
            viewport: (200.0, 200.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: (h_start_x + 5.0, h_thumb.y + 2.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerMove { at: (h_start_x + 25.0, h_thumb.y + 2.0), buttons: 1, modifiers: Modifiers::default() },
            ],
        },
    );
    assert!(core.has_active_press());
    let h_after = thumbs_of(&f3)[1];
    assert!((h_after.x - (h_start_x + 20.0)).abs() < 1e-3, "expected h_thumb.x == {}, got {}", h_start_x + 20.0, h_after.x);

    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(4),
            viewport: (200.0, 200.0),
            scale: 1.0,
            events: vec![InputEvent::Key { key: Key::Escape, modifiers: Modifiers::default(), repeat: false }],
        },
    );
    assert!(!core.has_active_press(), "Escape must cancel Press::Scrollbar");

    // 3. Clicking on vertical track outside thumb centers thumb at click y.
    let f4 = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(5),
            viewport: (200.0, 200.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: (v_thumb.x + 2.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    assert!(core.has_active_press());
    assert!(thumbs_of(&f4)[0].y < v_after.y, "track click above thumb must jump thumb upward");

    // 4. PointerCancel clears Press::Scrollbar; Focus(false) clears Press::Scrollbar.
    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(6),
            viewport: (200.0, 200.0),
            scale: 1.0,
            events: vec![InputEvent::PointerCancel],
        },
    );
    assert!(!core.has_active_press());

    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(7),
            viewport: (200.0, 200.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: (v_thumb.x + 2.0, 80.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::Focus(false),
            ],
        },
    );
    assert!(!core.has_active_press());

    // 5. Mid-drag scale change refreshes live scrollbar geometry so dragging reaches full max_scroll.
    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(8),
            viewport: (200.0, 200.0),
            scale: 1.0,
            events: vec![
                InputEvent::Focus(true),
                InputEvent::PointerDown { at: (v_thumb.x + 2.0, v_start_y + 2.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    assert!(core.has_active_press());
    // Frame at scale 2.0 (re-layouts + updates rendered/laid), then drag to bottom of track.
    run(&mut core, &mut state, input((200.0, 200.0), 2.0));
    let f_scaled = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(9),
            viewport: (200.0, 200.0),
            scale: 2.0,
            events: vec![
                InputEvent::PointerMove { at: (v_thumb.x + 2.0, v_start_y + 100.0), buttons: 1, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: (v_thumb.x + 2.0, v_start_y + 100.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    let scaled_v = thumbs_of(&f_scaled)[0];
    let expected_v_bottom = v_start_y + 100.0 - Theme::std().scrollbar;
    assert!(
        (scaled_v.y + scaled_v.h - expected_v_bottom).abs() < 1e-2,
        "mid-drag scale change must refresh track/max_scroll so thumb reaches bottom: {:?}",
        scaled_v
    );

    // 6. Reconcile cancels Press::Scrollbar when a modal opens over the scroller.
    let f5 = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(10),
            viewport: (200.0, 200.0),
            scale: 2.0,
            events: vec![
                InputEvent::PointerDown { at: (scaled_v.x + 2.0, scaled_v.y + 2.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    let _ = f5;
    assert!(core.has_active_press());
    state.put_value(flag_addr, StateValue::Record(vec![("Open".into(), StateValue::Bool(true))]));
    run(&mut core, &mut state, input((200.0, 200.0), 2.0));
    assert!(!core.has_active_press(), "modal opening must cancel Press::Scrollbar in reconcile");
}

#[test]
fn min_thumb_span_keeps_tall_pane_thumb_grabbable_and_drags_to_bottom() {
    let scroller = sized_box(
        "pane",
        200.0,
        300.0,
        plain_paint(),
        Overflow::Scroll,
        vec![sized_box("content", 100.0, 50_000.0, plain_paint(), Overflow::Visible, vec![])],
    );
    let doc = inline(1, boxed("root", vec![scroller]));
    let mut state = MemState::new();
    state.put(&doc.provider_id, &doc);
    let mut core = fresh();
    show(&mut core, &doc);

    let thumb_color = Theme::std().color("thing.scrollbar.thumb").unwrap();
    let thumbs_of = |out: &FrameOutput| -> Vec<(Rect, thing_core::render::CornerRadii)> {
        out.ir
            .ops
            .iter()
            .filter_map(|op| match op {
                RenderOp::FillRect { rect, radii, fill: FillPaint::Solid(c), .. } if *c == thumb_color => {
                    Some((*rect, *radii))
                }
                _ => None,
            })
            .collect()
    };

    let f0 = run(&mut core, &mut state, input((400.0, 400.0), 1.0));
    let t0 = thumbs_of(&f0);
    assert_eq!(t0.len(), 1, "expected 1 vertical scrollbar thumb");
    let (thumb, radii) = t0[0];
    assert!(thumb.h >= 20.0, "expected MIN_THUMB_SPAN >= 20.0, got {}", thumb.h);
    assert!((thumb.h - 20.0).abs() < 1e-3, "expected clamped thumb span == 20.0, got {}", thumb.h);
    assert_eq!(radii, thing_core::render::CornerRadii::uniform(Theme::std().scrollbar * 0.5));

    // Grab near thumb center and drag half-way down, then all the way to the bottom of the 300px track.
    let grab_x = thumb.x + 2.0;
    let grab_y = thumb.y + 10.0;
    run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(1),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![InputEvent::PointerDown {
                at: (grab_x, grab_y),
                button: PointerButton::Primary,
                modifiers: Modifiers::default(),
            }],
        },
    );
    assert!(core.has_active_press());

    let travel = 300.0 - thumb.h;
    let f_mid = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(2),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![InputEvent::PointerMove {
                at: (grab_x, grab_y + travel * 0.5),
                buttons: 1,
                modifiers: Modifiers::default(),
            }],
        },
    );
    let mid_thumb = thumbs_of(&f_mid)[0].0;
    assert!(
        (mid_thumb.y - (thumb.y + travel * 0.5)).abs() < 1e-2,
        "midpoint drag expected y={}, got {}",
        thumb.y + travel * 0.5,
        mid_thumb.y
    );

    let f_end = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(3),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerMove {
                    at: (grab_x, grab_y + travel),
                    buttons: 1,
                    modifiers: Modifiers::default(),
                },
                InputEvent::PointerUp {
                    at: (grab_x, grab_y + travel),
                    button: PointerButton::Primary,
                    modifiers: Modifiers::default(),
                },
            ],
        },
    );
    assert!(!core.has_active_press());
    let end_thumb = thumbs_of(&f_end)[0].0;
    let track_bottom = thumb.y + 300.0;
    assert!(
        (end_thumb.y + end_thumb.h - track_bottom).abs() < 1e-2,
        "thumb must reach bottom of 300px pane cleanly (expected bottom {track_bottom}): {end_thumb:?}"
    );
}

#[test]
fn select_dynamic_disable_while_open_closes_session_and_clears_overlay_immediately() {
    let flag_addr = Address {
        provider: PROVIDER.into(),
        schema: "gamecult.thing3.test.flag.v1".into(),
        key: "sel_flag".into(),
    };
    let flag_bind = ValBool::Bind(Bind {
        source: StateSource::Record(StateRef {
            provider: None,
            schema: flag_addr.schema.clone(),
            key: flag_addr.key.clone(),
        }),
        member: path(&["Enabled"]),
        format: None,
        transform: None,
    });
    let choice_addr = Address {
        provider: PROVIDER.into(),
        schema: "gamecult.thing3.test.choice.v1".into(),
        key: "sel_choice".into(),
    };
    let choice_bind = Bind {
        source: StateSource::Record(StateRef {
            provider: None,
            schema: choice_addr.schema.clone(),
            key: choice_addr.key.clone(),
        }),
        member: path(&["Choice"]),
        format: None,
        transform: None,
    };
    let doc = SurfaceDocument {
        provider_id: PROVIDER.into(),
        label: seg("sel-dyn-disable"),
        version: ver(1),
        title: "sel-dyn-disable".into(),
        root: boxed(
            "root",
            vec![Node::Select(SelectNode {
                common: common("sel"),
                options: OptionList::Literal(LiteralOptions {
                    options: vec![
                        SelectOption { value: "a".into(), label: "Alpha".into() },
                        SelectOption { value: "b".into(), label: "Beta".into() },
                    ],
                }),
                value: choice_bind,
                on_change: command("pick"),
                enabled: Some(flag_bind),
            })],
        ),
        commands: vec![CommandDecl {
            id: "pick".into(),
            payload_schema: "gamecult.thing3.test.pick.v1".into(),
            captures: vec![],
            confirm: None,
        }],
        shortcuts: vec![],
        styles: None,
    };

    let mut state = MemState::new();
    state.put(&doc.provider_id, &doc);
    state.put_value(flag_addr.clone(), StateValue::Record(vec![("Enabled".into(), StateValue::Bool(true))]));
    state.put_value(choice_addr, StateValue::Record(vec![("Choice".into(), StateValue::Text("a".into()))]));
    let mut core = fresh();
    show(&mut core, &doc);

    let baseline = run(&mut core, &mut state, input((400.0, 300.0), 1.0));
    let sel_rect = baseline
        .ir
        .ops
        .iter()
        .find_map(|op| match op {
            RenderOp::StrokeRect { rect, .. } => Some(*rect),
            _ => None,
        })
        .expect("select border StrokeRect");
    let center = (sel_rect.x + sel_rect.w * 0.5, sel_rect.y + sel_rect.h * 0.5);

    // Click Select to open SessionOverlay dropdown
    let opened = run(
        &mut core,
        &mut state,
        FrameInput {
            now: Timestamp(1),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: center, button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: center, button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    let opened_hints = core.host_hints(Some((390.0, 290.0)));
    assert!(opened_hints.wants_pointer && opened_hints.wants_keyboard, "Select click must open session: {opened_hints:?}");
    assert!(opened.ir.ops.len() > baseline.ir.ops.len(), "open dropdown must emit overlay ops");
    assert!(
        opened.ir.glyphs.len() > baseline.ir.glyphs.len(),
        "open dropdown must render option labels"
    );

    // Reactively flip Field::Enabled true -> false while surface layout stays unchanged (!need_layout)
    state.put_value(flag_addr, StateValue::Record(vec![("Enabled".into(), StateValue::Bool(false))]));
    let disabled = run(
        &mut core,
        &mut state,
        FrameInput { now: Timestamp(2), viewport: (400.0, 300.0), scale: 1.0, events: vec![] },
    );
    let disabled_hints = core.host_hints(Some((390.0, 290.0)));
    assert!(
        !disabled_hints.wants_pointer && !disabled_hints.wants_keyboard,
        "dynamic disable must close Select session: {disabled_hints:?}"
    );
    assert_eq!(
        disabled.ir.ops.len(),
        baseline.ir.ops.len(),
        "dropdown overlay ops must disappear on the exact dynamic-disable frame"
    );
    assert_eq!(
        disabled.ir.glyphs.len(),
        baseline.ir.glyphs.len(),
        "dropdown option text glyphs must disappear on the exact dynamic-disable frame"
    );

    let after = run(
        &mut core,
        &mut state,
        FrameInput { now: Timestamp(3), viewport: (400.0, 300.0), scale: 1.0, events: vec![] },
    );
    assert_eq!(after.ir, disabled.ir);
    assert!(!core.host_hints(Some((390.0, 290.0))).wants_keyboard);
}

#[test]
fn h15c_rotation_and_scale_transforms_hit_scroll_slider_overlay_modal_opacity0_and_zero_relayout() {
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};
    use thing_core::NodeTransformOverride;

    let abs = |x: f64, y: f64, w: f64, h: f64| BoxStyle {
        position: Position::Absolute,
        inset: InsetVal { left: Some(px(x)), top: Some(px(y)), right: None, bottom: None },
        size: size2(px(w), px(h)),
        margin: edges(px(0.0)),
        padding: edges(px(0.0)),
        gap: size2(px(0.0), px(0.0)),
        grow: non_neg(0.0),
        align_items: ItemAlign::Stretch,
        justify_content: ContentAlign::Start,
        ..style()
    };
    let abs_box = |id: &str, x: f64, y: f64, w: f64, h: f64, overflow: Overflow, children: Vec<Node>| {
        Node::Box(BoxNode {
            common: common(id),
            style: BoxStyle { overflow, ..abs(x, y, w, h) },
            paint: plain_paint(),
            role: Role::Group,
            children,
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        })
    };
    let solid_bg = |r: u8, g: u8, b: u8| Paint {
        background: Some(solid(ColorVal::Rgba(rgba_u8(r, g, b, 255)))),
        border: None,
        radii: radii(0.0),
        shadow: None,
    };

    // 1. Button inside sized fill (120x40 at (100, 100))
    let btn_box = abs_box(
        "btn-box",
        100.0,
        100.0,
        120.0,
        40.0,
        Overflow::Visible,
        vec![Node::Button(ButtonNode {
            common: common("btn"),
            content: vec![sized_box("btn-fill", 104.0, 32.0, solid_bg(30, 120, 220), Overflow::Visible, vec![text("btn-lbl", "Go")])],
            on_activate: command("fire"),
            enabled: lit_bool(true),
            active: None,
            tooltip_node: None,
            arg: None,
        })],
    );

    // 2. Nested parent (100x100 at (300, 100)) + child button at (310, 110)
    let child_box = abs_box(
        "child-box",
        10.0,
        10.0,
        40.0,
        20.0,
        Overflow::Visible,
        vec![Node::Button(ButtonNode {
            common: common("child-btn"),
            content: vec![sized_box("child-fill", 24.0, 12.0, solid_bg(50, 200, 90), Overflow::Visible, vec![text("child-lbl", "C")])],
            on_activate: command("fire_child"),
            enabled: lit_bool(true),
            active: None,
            tooltip_node: None,
            arg: None,
        })],
    );
    let nested_parent = abs_box("nested-parent", 300.0, 100.0, 100.0, 100.0, Overflow::Visible, vec![child_box]);

    // 3. Slider inside 100x24 box at (50, 260)
    let sld_box = abs_box(
        "sld-box",
        50.0,
        260.0,
        100.0,
        24.0,
        Overflow::Visible,
        vec![Node::Slider(SliderNode {
            common: common("sld"),
            min: fin(0.0),
            max: fin(10.0),
            step: non_neg(1.0),
            value: val_f64(2.0),
            commit: command("slide"),
            on_scrub: None,
            enabled: None,
        })],
    );

    // 4. Scrollable Box (100x100 at (220, 260), content 300x300)
    let scroller = abs_box(
        "scroller",
        220.0,
        260.0,
        100.0,
        100.0,
        Overflow::Scroll,
        vec![sized_box("scroll-content", 300.0, 300.0, plain_paint(), Overflow::Visible, vec![])],
    );

    // 5. Opacity-0 Button inside box at (400, 260)
    let ghost_btn = abs_box(
        "op0-box",
        400.0,
        260.0,
        80.0,
        30.0,
        Overflow::Visible,
        vec![Node::Button(ButtonNode {
            common: NodeCommon {
                opacity: ValOpacity::Const(ValOpacityConst { value: Opacity::try_new(0.0).unwrap() }),
                ..common("op0-btn")
            },
            content: vec![sized_box("op0-fill", 64.0, 22.0, solid_bg(200, 100, 50), Overflow::Visible, vec![text("op0-lbl", "Ghost")])],
            on_activate: command("fire_op0"),
            enabled: lit_bool(true),
            active: None,
            tooltip_node: None,
            arg: None,
        })],
    );

    // 6. TextInput inside box at (400, 340)
    let ti_box = abs_box(
        "ti-box",
        400.0,
        340.0,
        120.0,
        30.0,
        Overflow::Visible,
        vec![Node::TextInput(TextInputNode {
            common: common("ti"),
            multiline: false,
            input_kind: InputKind::Text,
            placeholder: lit_text(""),
            initial: lit_text("hello"),
            submit: command("submit"),
            on_change: None,
            enabled: None,
            read_only: None,
            max_length: None,
        })],
    );

    // 7. Anchor::Node Overlay anchored to "btn-box" + modal Overlay for singular scale test
    let ov_addr = Address {
        provider: PROVIDER.into(),
        schema: "gamecult.thing3.test.flag.v1".into(),
        key: "ov".into(),
    };
    let ov_visible = ValBool::Bind(Bind {
        source: StateSource::Record(StateRef {
            provider: Some(PROVIDER.into()),
            schema: "gamecult.thing3.test.flag.v1".into(),
            key: "ov".into(),
        }),
        member: path(&["ShowOv"]),
        format: None,
        transform: None,
    });
    let modal_visible = ValBool::Bind(Bind {
        source: StateSource::Record(StateRef {
            provider: Some(PROVIDER.into()),
            schema: "gamecult.thing3.test.flag.v1".into(),
            key: "ov".into(),
        }),
        member: path(&["ShowModal"]),
        format: None,
        transform: None,
    });
    let anchored_overlay = Node::Overlay(OverlayNode {
        common: NodeCommon { visible: ov_visible, ..common("ov") },
        anchor: Anchor::Node(AnchorNode { node: nid("btn-box") }),
        modal: false,
        dismiss: command("dismiss"),
        children: vec![Node::Button(ButtonNode {
            common: common("ov-btn"),
            content: vec![sized_box("ov-fill", 44.0, 22.0, solid_bg(200, 50, 200), Overflow::Visible, vec![text("ov-lbl", "Pop")])],
            on_activate: command("fire_ov"),
            enabled: lit_bool(true),
            active: None,
            tooltip_node: None,
            arg: None,
        })],
    });
    let zero_modal = Node::Overlay(OverlayNode {
        common: NodeCommon { visible: modal_visible, ..common("zero-modal") },
        anchor: Anchor::Viewport,
        modal: true,
        dismiss: command("dismiss"),
        children: vec![sized_box("dlg", 100.0, 100.0, plain_paint(), Overflow::Visible, vec![])],
    });

    let root = abs_box(
        "root",
        0.0,
        0.0,
        600.0,
        500.0,
        Overflow::Visible,
        vec![btn_box, nested_parent, sld_box, scroller, ghost_btn, ti_box, anchored_overlay, zero_modal],
    );
    let doc = SurfaceDocument {
        provider_id: PROVIDER.into(),
        label: seg("h15c"),
        version: ver(1),
        title: "H15c".into(),
        root,
        commands: ["fire", "fire_child", "slide", "fire_op0", "submit", "fire_ov", "dismiss"]
            .into_iter()
            .map(|id| CommandDecl {
                id: id.into(),
                payload_schema: format!("gamecult.thing3.test.{id}.v1"),
                captures: if id == "slide" { vec![nid("sld")] } else { vec![] },
                confirm: None,
            })
            .collect(),
        shortcuts: vec![],
        styles: None,
    };

    let mut state = MemState::new();
    state.put(&doc.provider_id, &doc);
    state.put_value(
        ov_addr.clone(),
        StateValue::Record(vec![
            ("ShowOv".into(), StateValue::Bool(false)),
            ("ShowModal".into(), StateValue::Bool(false)),
        ]),
    );
    let mut core = fresh();
    show(&mut core, &doc);
    let key = doc.record_key();

    // Validation: non-finite rotation_rad / scale rejected cleanly.
    assert!(core.set_node_transforms(&key, &[("btn-box", NodeTransformOverride { rotation_rad: Some(f32::NAN), ..Default::default() })]).is_err());
    assert!(core.set_node_transforms(&key, &[("btn-box", NodeTransformOverride { scale: Some((f32::INFINITY, 1.0)), ..Default::default() })]).is_err());

    let mut ids = SeqIds::new();
    let step = |core: &mut Core, state: &mut MemState, ids: &mut SeqIds, fin: FrameInput| -> FrameOutput {
        core.frame(fin, Ports { state, ids })
    };

    let f0 = step(&mut core, &mut state, &mut ids, input((600.0, 500.0), 1.0));
    assert!(thing_core::render::balanced(&f0.ir));
    let base_layouts = core.layout_count();
    assert_eq!(base_layouts, 1);

    let click_at = |core: &mut Core, state: &mut MemState, ids: &mut SeqIds, t: i64, pt: (f32, f32)| -> FrameOutput {
        let out = core.frame(
            FrameInput {
                now: Timestamp(t),
                viewport: (600.0, 500.0),
                scale: 1.0,
                events: vec![
                    InputEvent::PointerDown { at: pt, button: PointerButton::Primary, modifiers: Modifiers::default() },
                    InputEvent::PointerUp { at: pt, button: PointerButton::Primary, modifiers: Modifiers::default() },
                ],
            },
            Ports { state, ids },
        );
        for inv in &out.outbound {
            state.put(PROVIDER, &CommandResult::completed(inv, Seq::try_new(1).unwrap(), None, false, None));
        }
        out
    };

    // A) 90-degree rotated btn-box: box (100..220, 100..140) -> center (160, 120) -> rotated spans x=[140..180], y=[60..180].
    core.set_node_transforms(
        &key,
        &[("btn-box", NodeTransformOverride { rotation_rad: Some(FRAC_PI_2), ..Default::default() })],
    )
    .unwrap();
    let f_rot90 = step(&mut core, &mut state, &mut ids, input((600.0, 500.0), 1.0));
    assert_eq!(core.layout_count(), base_layouts, "rotation must trigger ZERO Taffy relayout");
    assert!(thing_core::render::balanced(&f_rot90.ir));
    assert!(f_rot90.ir.ops.iter().any(|op| matches!(op, RenderOp::TransformPush { .. })));

    // Old unrotated left edge (110, 120) must MISS; rotated top tip (160, 70) must HIT!
    assert!(click_at(&mut core, &mut state, &mut ids, 1, (110.0, 120.0)).outbound.is_empty());
    let hit_rot90 = click_at(&mut core, &mut state, &mut ids, 2, (160.0, 70.0));
    assert_eq!(hit_rot90.outbound.len(), 1);
    assert_eq!(hit_rot90.outbound[0].command, "fire");

    // B) 45-degree rotated btn-box: local (210, 115) -> screen (199, 152) hits, unrotated corner (105, 105) misses!
    core.set_node_transforms(
        &key,
        &[("btn-box", NodeTransformOverride { rotation_rad: Some(FRAC_PI_4), ..Default::default() })],
    )
    .unwrap();
    step(&mut core, &mut state, &mut ids, input((600.0, 500.0), 1.0));
    assert_eq!(core.layout_count(), base_layouts);
    assert!(click_at(&mut core, &mut state, &mut ids, 3, (105.0, 105.0)).outbound.is_empty());
    assert_eq!(click_at(&mut core, &mut state, &mut ids, 4, (199.0, 152.0)).outbound[0].command, "fire");

    // C) Scale (2.0, 2.0) -> (40..280, 80..160), and negative scale (-1.0, 1.0) with translate (+30, 0).
    core.set_node_transforms(
        &key,
        &[("btn-box", NodeTransformOverride { scale: Some((2.0, 2.0)), ..Default::default() })],
    )
    .unwrap();
    step(&mut core, &mut state, &mut ids, input((600.0, 500.0), 1.0));
    let r5 = click_at(&mut core, &mut state, &mut ids, 5, (55.0, 110.0));
    assert_eq!(r5.outbound.len(), 1, "scale (2,2) click (55,110) failed; diags={:?}, hints={:?}", r5.diagnostics, core.host_hints(Some((55.0, 110.0))));
    assert_eq!(r5.outbound[0].command, "fire");
    assert!(click_at(&mut core, &mut state, &mut ids, 6, (30.0, 110.0)).outbound.is_empty());

    core.set_node_transforms(
        &key,
        &[("btn-box", NodeTransformOverride { translate: Some((30.0, 0.0)), scale: Some((-1.0, 1.0)), ..Default::default() })],
    )
    .unwrap();
    step(&mut core, &mut state, &mut ids, input((600.0, 500.0), 1.0));
    assert!(click_at(&mut core, &mut state, &mut ids, 7, (110.0, 120.0)).outbound.is_empty());
    assert_eq!(click_at(&mut core, &mut state, &mut ids, 8, (240.0, 120.0)).outbound[0].command, "fire");

    // D) Nested parent+child transforms: nested-parent (300..400, 100..200, center=(350, 150)) rotated +90 deg.
    //    child-box in parent local space is (310..350, 110..130), center=(330, 120), scaled (2.0, 1.0) -> local x=[290..370].
    //    Local (365, 120) -> dx=+15, dy=-30 from (350, 150) -> rotated +90 deg -> screen (380, 165)!
    core.set_node_transforms(
        &key,
        &[
            ("nested-parent", NodeTransformOverride { rotation_rad: Some(FRAC_PI_2), ..Default::default() }),
            ("child-box", NodeTransformOverride { scale: Some((2.0, 1.0)), ..Default::default() }),
        ],
    )
    .unwrap();
    step(&mut core, &mut state, &mut ids, input((600.0, 500.0), 1.0));
    assert!(click_at(&mut core, &mut state, &mut ids, 9, (320.0, 120.0)).outbound.is_empty());
    assert_eq!(click_at(&mut core, &mut state, &mut ids, 10, (380.0, 165.0)).outbound[0].command, "fire_child");

    // E) Rotated 90-deg Slider (50..150, 260..284, center=(100, 272)):
    //    Local x=[50..150] maps vertically to y=[222..322] at x=100; y=302 is 80% -> value=8.0!
    core.set_node_transforms(
        &key,
        &[("sld-box", NodeTransformOverride { rotation_rad: Some(FRAC_PI_2), ..Default::default() })],
    )
    .unwrap();
    step(&mut core, &mut state, &mut ids, input((600.0, 500.0), 1.0));
    let sld_out = step(
        &mut core,
        &mut state,
        &mut ids,
        FrameInput {
            now: Timestamp(11),
            viewport: (600.0, 500.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: (100.0, 232.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerMove { at: (100.0, 302.0), buttons: 1, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: (100.0, 302.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    assert_eq!(sld_out.outbound.last().unwrap().command, "slide");
    assert_eq!(sld_out.outbound.last().unwrap().captured[0].value, InputValue::Number(NumberValue { value: fin(8.0) }));

    // F) Rotated 90-deg Scrollbar (220..320, 260..360, center=(270, 310)):
    core.set_node_transforms(
        &key,
        &[("scroller", NodeTransformOverride { rotation_rad: Some(FRAC_PI_2), ..Default::default() })],
    )
    .unwrap();
    let thumb_color = Theme::std().color("thing.scrollbar.thumb").unwrap();
    let f_sc0 = step(&mut core, &mut state, &mut ids, input((600.0, 500.0), 1.0));
    let v_thumb0 = f_sc0.ir.ops.iter().find_map(|op| match op {
        RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == thumb_color => Some(*rect),
        _ => None,
    }).unwrap();
    let to_screen_90 = |lx: f32, ly: f32| -> (f32, f32) {
        (270.0 - (ly - 310.0), 310.0 + (lx - 270.0))
    };
    let grab_screen = to_screen_90(v_thumb0.x + v_thumb0.w * 0.5, v_thumb0.y + 4.0);
    let drag_screen = to_screen_90(v_thumb0.x + v_thumb0.w * 0.5, v_thumb0.y + 34.0);
    let f_sc_down = step(
        &mut core,
        &mut state,
        &mut ids,
        FrameInput {
            now: Timestamp(12),
            viewport: (600.0, 500.0),
            scale: 1.0,
            events: vec![InputEvent::PointerDown { at: grab_screen, button: PointerButton::Primary, modifiers: Modifiers::default() }],
        },
    );
    assert!(core.has_active_press(), "rotated scrollbar thumb must start Press::Scrollbar");
    let v_thumb_down = f_sc_down.ir.ops.iter().find_map(|op| match op {
        RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == thumb_color => Some(*rect),
        _ => None,
    }).unwrap();
    assert!((v_thumb_down.y - v_thumb0.y).abs() < 1e-3, "rotated scrollbar Down must have ZERO jump");
    let f_sc_drag = step(
        &mut core,
        &mut state,
        &mut ids,
        FrameInput {
            now: Timestamp(13),
            viewport: (600.0, 500.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerMove { at: drag_screen, buttons: 1, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: drag_screen, button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
    );
    let v_thumb_after = f_sc_drag.ir.ops.iter().find_map(|op| match op {
        RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == thumb_color => Some(*rect),
        _ => None,
    }).unwrap();
    assert!((v_thumb_after.y - (v_thumb0.y + 30.0)).abs() < 2.0, "rotated scrollbar drag must advance ~30px: {} -> {}", v_thumb0.y, v_thumb_after.y);

    // G) Opacity-0 rotated button (400..480, 260..290, center=(440, 275)) rotated 90 deg:
    //    Local (470, 275) -> screen (440, 305) hits!
    core.clear_node_transforms(Some(&key), None);
    core.set_node_transforms(
        &key,
        &[("op0-btn", NodeTransformOverride { rotation_rad: Some(FRAC_PI_2), ..Default::default() })],
    )
    .unwrap();
    let f_op0 = step(&mut core, &mut state, &mut ids, input((600.0, 500.0), 1.0));
    assert!(!f_op0.ir.ops.iter().any(|op| matches!(op, RenderOp::TransformPush { .. })), "opacity-0 node must skip TransformPush");
    assert_eq!(click_at(&mut core, &mut state, &mut ids, 14, (440.0, 305.0)).outbound[0].command, "fire_op0");
    assert!(click_at(&mut core, &mut state, &mut ids, 15, (410.0, 275.0)).outbound.is_empty());

    // H) Rotated TextInput (400..520, 340..370, center=(460, 355)) rotated 90 deg:
    core.set_node_transforms(
        &key,
        &[("ti-box", NodeTransformOverride { rotation_rad: Some(FRAC_PI_2), ..Default::default() })],
    )
    .unwrap();
    step(&mut core, &mut state, &mut ids, input((600.0, 500.0), 1.0));
    let f_ti = click_at(&mut core, &mut state, &mut ids, 16, (460.0, 310.0));
    let ime = f_ti.ime.as_ref().expect("rotated TextInput must produce ImeRequest");
    assert_eq!(ime.node, "ti");
    assert!(ime.caret.x >= 440.0 && ime.caret.x <= 480.0 && ime.caret.y <= 325.0, "ImeRequest.caret must be rotated screen-space AABB: {:?}", ime.caret);

    assert_eq!(core.layout_count(), base_layouts, "sections A..H host transforms must trigger ZERO Taffy relayout");

    // I) Rotated Anchor::Node overlay: anchor "btn-box" rotated 90 deg -> overlay "ov" emits TransformPush/Pop & ov-btn hits at rotated coords!
    //    Anchor "btn-box" unrotated is (100..220, 100..140). Anchor::Node places overlay at anchor's top-left (100..160, 100..130).
    //    Rotated +90 deg around (160, 120): local (120, 115) -> dx=-40, dy=-5 -> screen (160 + 5, 120 - 40) = (165, 80)!
    state.put_value(
        ov_addr.clone(),
        StateValue::Record(vec![
            ("ShowOv".into(), StateValue::Bool(true)),
            ("ShowModal".into(), StateValue::Bool(false)),
        ]),
    );
    let f_ov_pre = step(&mut core, &mut state, &mut ids, input((600.0, 500.0), 1.0));
    assert!(thing_core::render::balanced(&f_ov_pre.ir));
    let layouts_after_ov_bind = core.layout_count();
    core.clear_node_transforms(Some(&key), None);
    core.set_node_transforms(
        &key,
        &[("btn-box", NodeTransformOverride { rotation_rad: Some(FRAC_PI_2), ..Default::default() })],
    )
    .unwrap();
    let f_ov = step(&mut core, &mut state, &mut ids, input((600.0, 500.0), 1.0));
    assert_eq!(core.layout_count(), layouts_after_ov_bind, "overlay host transform must trigger ZERO relayout");
    assert!(thing_core::render::balanced(&f_ov.ir));
    let push_count = f_ov.ir.ops.iter().filter(|op| matches!(op, RenderOp::TransformPush { .. })).count();
    assert_eq!(push_count, 2, "both anchor and Anchor::Node overlay must emit TransformPush");
    assert_eq!(click_at(&mut core, &mut state, &mut ids, 17, (165.0, 80.0)).outbound[0].command, "fire_ov");

    // J) Singular scale (0.0, 0.0) on modal Overlay must NOT trap background clicks!
    state.put_value(
        ov_addr,
        StateValue::Record(vec![
            ("ShowOv".into(), StateValue::Bool(false)),
            ("ShowModal".into(), StateValue::Bool(true)),
        ]),
    );
    let _ = step(&mut core, &mut state, &mut ids, input((600.0, 500.0), 1.0));
    let layouts_after_modal_bind = core.layout_count();
    core.clear_node_transforms(Some(&key), None);
    core.set_node_transforms(
        &key,
        &[("zero-modal", NodeTransformOverride { scale: Some((0.0, 0.0)), ..Default::default() })],
    )
    .unwrap();
    let f_zm = step(&mut core, &mut state, &mut ids, input((600.0, 500.0), 1.0));
    assert_eq!(core.layout_count(), layouts_after_modal_bind, "singular modal host transform must trigger ZERO relayout");
    assert!(!f_zm.ir.ops.iter().any(|op| matches!(op, RenderOp::TransformPush { .. })));
    assert_eq!(click_at(&mut core, &mut state, &mut ids, 18, (160.0, 120.0)).outbound[0].command, "fire");
}

#[test]
fn h15c_soul_fixes_hidpi_drag_ghost_singular_reconcile_and_select_room_below() {
    use std::f32::consts::FRAC_PI_2;
    use thing_core::NodeTransformOverride;

    let abs = |x: f64, y: f64, w: f64, h: f64| BoxStyle {
        position: Position::Absolute,
        inset: InsetVal { left: Some(px(x)), top: Some(px(y)), right: None, bottom: None },
        size: size2(px(w), px(h)),
        margin: edges(px(0.0)),
        padding: edges(px(0.0)),
        gap: size2(px(0.0), px(0.0)),
        grow: non_neg(0.0),
        align_items: ItemAlign::Stretch,
        justify_content: ContentAlign::Start,
        ..style()
    };
    let abs_box = |id: &str, x: f64, y: f64, w: f64, h: f64, children: Vec<Node>| {
        Node::Box(BoxNode {
            common: common(id),
            style: abs(x, y, w, h),
            paint: plain_paint(),
            role: Role::Group,
            children,
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        })
    };
    let solid_bg = |r: u8, g: u8, b: u8| Paint {
        background: Some(solid(ColorVal::Rgba(rgba_u8(r, g, b, 255)))),
        border: None,
        radii: radii(0.0),
        shadow: None,
    };

    // 1. Button for HiDPI scale=2.0 test: 120x40 at (100, 100), center = (160, 120)
    let btn_box = abs_box(
        "btn-box",
        100.0,
        100.0,
        120.0,
        40.0,
        vec![Node::Button(ButtonNode {
            common: common("btn"),
            content: vec![sized_box("btn-fill", 104.0, 32.0, solid_bg(30, 120, 220), Overflow::Visible, vec![text("btn-lbl", "Go")])],
            on_activate: command("fire"),
            enabled: lit_bool(true),
            active: None,
            tooltip_node: None,
            arg: None,
        })],
    );

    // 2. Draggable card: 80x40 at (100, 100), center = (140, 120)
    let mut card_common = common("drag-card");
    card_common.drag = Some(DragConfig {
        payload: lit_text("item-1"),
        hide_off_surface: false,
        threshold_px: non_neg(4.0),
        on_drop: command("drop"),
        ghost_opacity: None,
        on_drag_start: None,
        on_cancel: None,
    });
    let drag_card = Node::Box(BoxNode {
        common: card_common,
        style: abs(100.0, 100.0, 80.0, 40.0),
        paint: solid_bg(200, 80, 40),
        role: Role::Group,
        children: vec![text("drag-lbl", "Card")],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });

    // 3. TextInput & selectable Text for subnormal singular-scale reconcile test
    let ti_box = abs_box(
        "ti-box",
        320.0,
        40.0,
        120.0,
        30.0,
        vec![Node::TextInput(TextInputNode {
            common: common("ti"),
            multiline: false,
            input_kind: InputKind::Text,
            placeholder: lit_text(""),
            initial: lit_text("abc"),
            submit: command("submit"),
            on_change: None,
            enabled: None,
            read_only: None,
            max_length: None,
        })],
    );
    let sel_txt = match text("sel-txt", "SelectMe") {
        Node::Text(mut t) => {
            t.selectable = true;
            Node::Text(t)
        }
        _ => unreachable!(),
    };
    let sel_txt_box = abs_box("sel-txt-box", 320.0, 90.0, 120.0, 24.0, vec![sel_txt]);

    // 4. Select inside nested parent/wrap for composed-singular reconcile + transformed room_below
    let choice_addr = Address {
        provider: PROVIDER.into(),
        schema: "gamecult.thing3.test.choice.v1".into(),
        key: "choice".into(),
    };
    let choice_bind = Bind {
        source: StateSource::Record(StateRef {
            provider: Some(PROVIDER.into()),
            schema: "gamecult.thing3.test.choice.v1".into(),
            key: "choice".into(),
        }),
        member: path(&["Choice"]),
        format: None,
        transform: None,
    };
    let options = (1..=8)
        .map(|n| SelectOption { value: format!("v{n}"), label: format!("Option {n}") })
        .collect();
    let sel_box = abs_box(
        "sel-parent",
        20.0,
        20.0,
        120.0,
        30.0,
        vec![abs_box(
            "sel-wrap",
            0.0,
            0.0,
            120.0,
            30.0,
            vec![Node::Select(SelectNode {
                common: common("sel"),
                options: OptionList::Literal(LiteralOptions { options }),
                value: choice_bind,
                on_change: command("pick"),
                enabled: None,
            })],
        )],
    );

    let root = abs_box(
        "root",
        0.0,
        0.0,
        600.0,
        300.0,
        vec![btn_box, drag_card, ti_box, sel_txt_box, sel_box],
    );
    let doc = SurfaceDocument {
        provider_id: PROVIDER.into(),
        label: seg("h15c-soul"),
        version: ver(1),
        title: "H15c Soul".into(),
        root,
        commands: vec![
            CommandDecl { id: "fire".into(), payload_schema: "gamecult.thing3.test.fire.v1".into(), captures: vec![], confirm: None },
            CommandDecl { id: "drop".into(), payload_schema: DRAG_EVENT_SCHEMA.into(), captures: vec![], confirm: None },
            CommandDecl { id: "submit".into(), payload_schema: "gamecult.thing3.test.submit.v1".into(), captures: vec![], confirm: None },
            CommandDecl { id: "pick".into(), payload_schema: "gamecult.thing3.test.pick.v1".into(), captures: vec![], confirm: None },
        ],
        shortcuts: vec![],
        styles: None,
    };

    let mut state = MemState::new();
    state.put(&doc.provider_id, &doc);
    state.put_value(choice_addr, StateValue::Record(vec![("Choice".into(), StateValue::Text("v1".into()))]));
    let mut core = fresh();
    show(&mut core, &doc);
    let key = doc.record_key();
    let mut ids = SeqIds::new();

    let step = |core: &mut Core, state: &mut MemState, ids: &mut SeqIds, fin: FrameInput| {
        let out = core.frame(fin, Ports { state, ids });
        for inv in &out.outbound {
            state.put(PROVIDER, &CommandResult::completed(inv, Seq::try_new(1).unwrap(), None, false, None));
        }
        out
    };
    let click = |core: &mut Core, state: &mut MemState, ids: &mut SeqIds, t: i64, scale: f32, at: (f32, f32)| {
        let _ = step(
            core,
            state,
            ids,
            FrameInput {
                now: Timestamp(t * 2),
                viewport: (600.0, 300.0),
                scale,
                events: vec![InputEvent::PointerDown { at, button: PointerButton::Primary, modifiers: Modifiers::default() }],
            },
        );
        step(
            core,
            state,
            ids,
            FrameInput {
                now: Timestamp(t * 2 + 1),
                viewport: (600.0, 300.0),
                scale,
                events: vec![InputEvent::PointerUp { at, button: PointerButton::Primary, modifiers: Modifiers::default() }],
            },
        )
    };

    // Initial layout at HiDPI scale=2.0
    let _ = step(&mut core, &mut state, &mut ids, input((600.0, 300.0), 2.0));
    let layouts_hidpi = core.layout_count();

    // A) HiDPI scale=2.0 rotated (90 deg) + scaled (2.0, 2.0) + translated (40, 20) button hit-test & TransformPush units
    core.set_node_transforms(
        &key,
        &[(
            "btn-box",
            NodeTransformOverride {
                translate: Some((40.0, 20.0)),
                rotation_rad: Some(FRAC_PI_2),
                scale: Some((2.0, 2.0)),
                ..Default::default()
            },
        )],
    )
    .unwrap();
    let f_hidpi = step(&mut core, &mut state, &mut ids, input((600.0, 300.0), 2.0));
    assert_eq!(core.layout_count(), layouts_hidpi, "HiDPI host transform must trigger ZERO relayout");
    let push_m = f_hidpi
        .ir
        .ops
        .iter()
        .find_map(|op| match op {
            RenderOp::TransformPush { matrix } => Some(*matrix),
            _ => None,
        })
        .expect("HiDPI rotated/scaled btn-box emits TransformPush");
    let mapped_center = push_m.transform_point((160.0, 120.0));
    assert!(
        (mapped_center.0 - 200.0).abs() < 1e-3 && (mapped_center.1 - 140.0).abs() < 1e-3,
        "TransformPush must stay in logical px under scale=2.0: got {mapped_center:?}"
    );
    let mapped_corner = push_m.transform_point((100.0, 100.0));
    assert!(
        (mapped_corner.0 - 240.0).abs() < 1e-3 && (mapped_corner.1 - 20.0).abs() < 1e-3,
        "TransformPush corner mismatch at scale=2.0: got {mapped_corner:?}"
    );
    // Logical (230, 30) maps inside rotated+scaled button; old unrotated interior (110, 120) misses.
    assert_eq!(click(&mut core, &mut state, &mut ids, 1, 2.0, (230.0, 30.0)).outbound[0].command, "fire");
    assert!(click(&mut core, &mut state, &mut ids, 2, 2.0, (110.0, 120.0)).outbound.is_empty());

    // B) Rotated (90 deg) & 2x-scaled DragConfig card ghost stays anchored to cursor (0 px detachment)
    core.clear_node_transforms(Some(&key), None);
    core.set_node_transforms(
        &key,
        &[(
            "drag-card",
            NodeTransformOverride {
                rotation_rad: Some(FRAC_PI_2),
                scale: Some((2.0, 2.0)),
                ..Default::default()
            },
        )],
    )
    .unwrap();
    let _ = step(&mut core, &mut state, &mut ids, input((600.0, 300.0), 1.0));
    // Local (110, 110) on drag-card (center (140, 120)) maps under 90deg + 2x scale to (160, 60).
    let grab_at = (160.0f32, 60.0f32);
    let move_to = (280.0f32, 210.0f32);
    let _ = step(
        &mut core,
        &mut state,
        &mut ids,
        FrameInput {
            now: Timestamp(10),
            viewport: (600.0, 300.0),
            scale: 1.0,
            events: vec![InputEvent::PointerDown { at: grab_at, button: PointerButton::Primary, modifiers: Modifiers::default() }],
        },
    );
    let f_drag = step(
        &mut core,
        &mut state,
        &mut ids,
        FrameInput {
            now: Timestamp(11),
            viewport: (600.0, 300.0),
            scale: 1.0,
            events: vec![InputEvent::PointerMove { at: move_to, buttons: 1, modifiers: Modifiers::default() }],
        },
    );
    assert!(core.active_drag().is_some(), "drag ghost must be active past threshold");
    let ghost_matrix = f_drag
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::TransformPush { matrix } => Some(*matrix),
            _ => None,
        })
        .last()
        .expect("transformed drag ghost must emit TransformPush");
    let ghost_grab_pt = ghost_matrix.transform_point((110.0, 110.0));
    assert!(
        (ghost_grab_pt.0 - move_to.0).abs() < 1e-3 && (ghost_grab_pt.1 - move_to.1).abs() < 1e-3,
        "drag ghost detached from cursor: grabbed local (110,110) mapped to {ghost_grab_pt:?}, expected {move_to:?}"
    );
    let _ = step(
        &mut core,
        &mut state,
        &mut ids,
        FrameInput {
            now: Timestamp(12),
            viewport: (600.0, 300.0),
            scale: 1.0,
            events: vec![InputEvent::PointerUp { at: move_to, button: PointerButton::Primary, modifiers: Modifiers::default() }],
        },
    );

    // C) Subnormal & composed singular scales suppress TextInput/Select & permanently clear TextSelection (zero resurrection)
    core.clear_node_transforms(Some(&key), None);
    let f_base = step(&mut core, &mut state, &mut ids, input((600.0, 300.0), 1.0));
    let base_fills = f_base.ir.ops.iter().filter(|op| matches!(op, RenderOp::FillRect { .. })).count();
    let base_clips = f_base.ir.ops.iter().filter(|op| matches!(op, RenderOp::ClipPush { .. })).count();
    let base_glyphs = f_base.ir.glyphs.len();

    // Drag-select selectable Text at (320..440, 90..114) and verify FillRect highlight appears,
    // then subnormal scale (1e-20, 1e-20) permanently clears text_selection (zero resurrection after clear).
    let _ = step(
        &mut core,
        &mut state,
        &mut ids,
        FrameInput {
            now: Timestamp(20),
            viewport: (600.0, 300.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: (322.0, 102.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerMove { at: (395.0, 102.0), buttons: 1, modifiers: Modifiers::default() },
            ],
        },
    );
    let f_selected = step(
        &mut core,
        &mut state,
        &mut ids,
        FrameInput {
            now: Timestamp(21),
            viewport: (600.0, 300.0),
            scale: 1.0,
            events: vec![InputEvent::PointerUp { at: (395.0, 102.0), button: PointerButton::Primary, modifiers: Modifiers::default() }],
        },
    );
    let selected_fills = f_selected.ir.ops.iter().filter(|op| matches!(op, RenderOp::FillRect { .. })).count();
    assert!(selected_fills > base_fills, "selectable Text drag must emit selection FillRect");
    core.set_node_transforms(
        &key,
        &[("sel-txt-box", NodeTransformOverride { scale: Some((1e-20, 1e-20)), ..Default::default() })],
    )
    .unwrap();
    let _ = step(&mut core, &mut state, &mut ids, input((600.0, 300.0), 1.0));
    core.clear_node_transforms(Some(&key), None);
    let f_after_txt_clear = step(&mut core, &mut state, &mut ids, input((600.0, 300.0), 1.0));
    let after_txt_fills = f_after_txt_clear.ir.ops.iter().filter(|op| matches!(op, RenderOp::FillRect { .. })).count();
    assert_eq!(after_txt_fills, base_fills, "clearing subnormal scale must NOT resurrect TextSelection");

    // Focus TextInput and verify subnormal scale (1e-20, 1e-20) suppresses wants_keyboard, IME, and key commits
    let _ = click(&mut core, &mut state, &mut ids, 15, 1.0, (350.0, 55.0));
    assert!(core.host_hints(Some((350.0, 55.0))).wants_keyboard, "TextInput must focus before singular hide");
    core.set_node_transforms(
        &key,
        &[("ti-box", NodeTransformOverride { scale: Some((1e-20, 1e-20)), ..Default::default() })],
    )
    .unwrap();
    let f_ti_sync = step(&mut core, &mut state, &mut ids, input((600.0, 300.0), 1.0));
    assert!(f_ti_sync.ime.is_none(), "subnormal scale (1e-20, 1e-20) must suppress IME");
    assert!(
        !core.host_hints(Some((350.0, 55.0))).wants_keyboard,
        "subnormal scale (1e-20, 1e-20) must suppress wants_keyboard on focused TextInput"
    );
    let f_ti_hidden = step(
        &mut core,
        &mut state,
        &mut ids,
        FrameInput {
            now: Timestamp(32),
            viewport: (600.0, 300.0),
            scale: 1.0,
            events: vec![
                InputEvent::Text("Z".into()),
                InputEvent::Key { key: Key::Enter, modifiers: Modifiers::default(), repeat: false },
            ],
        },
    );
    assert!(f_ti_hidden.ime.is_none(), "subnormal scale (1e-20, 1e-20) must keep IME suppressed");
    assert!(f_ti_hidden.outbound.is_empty(), "subnormal-scaled TextInput must ignore Text/Enter commits");
    core.clear_node_transforms(Some(&key), None);

    // Open Select and hide it via composed singular parent (1e-15) * child (1e-15); note Thing 3 keeps
    // session alive across host_transforms hide while suppressing keyboard/draw/commits until unhidden
    // (per host_hiding_open_select_session_suppresses_keyboard_and_blocks_commit).
    let f_top_open = click(&mut core, &mut state, &mut ids, 18, 1.0, (80.0, 35.0));
    assert!(core.host_hints(Some((80.0, 35.0))).wants_keyboard, "Select must open");
    assert!(f_top_open.ir.glyphs.len() > base_glyphs, "open Select renders option glyphs");
    let top_clips = f_top_open.ir.ops.iter().filter(|op| matches!(op, RenderOp::ClipPush { .. })).count();
    assert_eq!(top_clips, base_clips, "untransformed Select at top has ample room_below and emits no scroll ClipPush");

    core.set_node_transforms(
        &key,
        &[
            ("sel-parent", NodeTransformOverride { scale: Some((1e-15, 1e-15)), ..Default::default() }),
            ("sel-wrap", NodeTransformOverride { scale: Some((1e-15, 1e-15)), ..Default::default() }),
        ],
    )
    .unwrap();
    let f_sel_sync = step(&mut core, &mut state, &mut ids, input((600.0, 300.0), 1.0));
    assert!(
        f_sel_sync.ir.glyphs.len() < base_glyphs,
        "composed singular scale must hide Select and suppress dropdown glyphs (base={base_glyphs}, got={})",
        f_sel_sync.ir.glyphs.len()
    );
    assert!(
        !core.host_hints(Some((80.0, 35.0))).wants_keyboard,
        "composed singular scale (1e-15 * 1e-15) must suppress open Select wants_keyboard"
    );
    let f_sel_hidden = step(
        &mut core,
        &mut state,
        &mut ids,
        FrameInput {
            now: Timestamp(40),
            viewport: (600.0, 300.0),
            scale: 1.0,
            events: vec![
                InputEvent::Key { key: Key::Down, modifiers: Modifiers::default(), repeat: false },
                InputEvent::Key { key: Key::Enter, modifiers: Modifiers::default(), repeat: false },
            ],
        },
    );
    assert_eq!(
        f_sel_hidden.ir.glyphs.len(),
        f_sel_sync.ir.glyphs.len(),
        "composed singular scale must keep Select dropdown suppressed"
    );
    assert!(f_sel_hidden.outbound.is_empty(), "composed singular Select must ignore Down/Enter commits");
    core.clear_node_transforms(Some(&key), None);
    // Light-dismiss Select before D) so we open fresh after moving sel-parent to the bottom.
    let _ = click(&mut core, &mut state, &mut ids, 22, 1.0, (550.0, 10.0));
    assert!(!core.host_hints(Some((550.0, 10.0))).wants_keyboard, "Select light-dismissed cleanly");

    // D) Select dropdown room_below under transformed parent near viewport bottom
    core.set_node_transforms(
        &key,
        &[("sel-parent", NodeTransformOverride { translate: Some((0.0, 200.0)), ..Default::default() })],
    )
    .unwrap();
    let _ = step(&mut core, &mut state, &mut ids, input((600.0, 300.0), 1.0));
    let f_bottom_open = click(&mut core, &mut state, &mut ids, 25, 1.0, (80.0, 235.0));
    assert!(core.host_hints(Some((80.0, 235.0))).wants_keyboard, "translated Select must open at screen coords");
    let bottom_clips = f_bottom_open.ir.ops.iter().filter(|op| matches!(op, RenderOp::ClipPush { .. })).count();
    let bottom_clip_h = f_bottom_open
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::ClipPush { rect, .. } => Some(rect.h),
            _ => None,
        })
        .last()
        .expect("translated open Select dropdown emits ClipPush");
    assert_eq!(bottom_clips, base_clips + 1, "translated Select near bottom must emit scroll ClipPush");
    assert!(
        bottom_clip_h <= 85.0,
        "Select translated near viewport bottom must cap dropdown ClipPush height to screen room_below (got {bottom_clip_h})"
    );
}
