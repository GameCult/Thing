//! Keyboard focus, traversal, modal trap, key activations, Slider keys, key scrolling,
//! reveal and `:focus-visible` through `Core::frame` in Pixels (at 1.0 and 1.5) and Cells.

mod support;

use support::*;
use thing_contract::*;
use thing_core::bind::{Binder, Instance};
use thing_core::diagnostic::Code;
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton, WheelUnit};
use thing_core::layout::{LayoutFrame, Metrics, Rect, layout};
use thing_core::port::{Address, Ledger, StateValue};
use thing_core::render::{FillPaint, Placed, RenderInput, RenderOp, ScrollOffsets, Session, render};
use thing_core::resolve::{Limits, resolve};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, FrameOutput, Ports};
use thing_testkit::build::*;
use thing_testkit::fixture::Fixture;
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;
use thing_testkit::state::{self, Item};

const MODES: [(Metrics, f32); 3] = [(Metrics::Pixels, 1.0), (Metrics::Pixels, 1.5), (Metrics::Cells, 1.0)];

fn viewport(metrics: Metrics) -> (f32, f32) {
    match metrics {
        Metrics::Pixels => (800.0, 600.0),
        Metrics::Cells => (80.0, 24.0),
    }
}

fn measure(metrics: Metrics) -> FixedMeasure {
    match metrics {
        Metrics::Pixels => FixedMeasure::pixels(),
        Metrics::Cells => FixedMeasure::cells(),
    }
}

fn mods() -> Modifiers {
    Modifiers::default()
}

fn key(k: Key) -> InputEvent {
    InputEvent::Key { key: k, modifiers: mods(), repeat: false }
}

fn key_repeat(k: Key) -> InputEvent {
    InputEvent::Key { key: k, modifiers: mods(), repeat: true }
}

fn shift_tab() -> InputEvent {
    InputEvent::Key { key: Key::Tab, modifiers: Modifiers { shift: true, ..mods() }, repeat: false }
}

fn down(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerDown { at, button: PointerButton::Primary, modifiers: mods() }
}

fn up(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerUp { at, button: PointerButton::Primary, modifiers: mods() }
}

fn inside(rect: Rect) -> (f32, f32) {
    (rect.x + 0.5, rect.y + 0.5)
}

fn row_id(item: &str, node: &str) -> NodeId {
    NodeId::new(format!("{}{node}", Instance::scope_prefix("rows", item, false)))
}

struct Placement(Vec<Placed>);

fn placement(mut state: MemState, document: &SurfaceDocument, (metrics, scale): (Metrics, f32)) -> Placement {
    state.put(&document.provider_id, document);
    let limits = Limits::default();
    let resolved = resolve(document, &state, &limits).tree.expect("resolves");
    let mut ledger = Ledger::new();
    let mut binder = Binder::new(limits);
    binder.bind(resolved, &mut state, &mut ledger);
    let tree = binder.tree(&document.record_key()).expect("bound");
    let laid = layout(tree, &LayoutFrame { viewport: viewport(metrics), scale, metrics }, &mut measure(metrics)).expect("lays out");
    let theme = Theme::std();
    let input = RenderInput { scale, metrics, viewport: viewport(metrics), scroll: &ScrollOffsets::default(), theme: &theme, session: Session::EMPTY };
    Placement(render(tree, &laid, &input, &mut measure(metrics)).placed)
}

impl Placement {
    fn rect(&self, id: &str) -> Rect {
        self.0.iter().find(|placed| placed.id.as_str() == id).unwrap_or_else(|| panic!("no node {id}")).rect
    }
}

struct Host {
    core: Core,
    state: MemState,
    ids: SeqIds,
    mode: (Metrics, f32),
    now: i64,
}

impl Host {
    fn new(mut state: MemState, document: &SurfaceDocument, mode: (Metrics, f32)) -> Self {
        state.put(&document.provider_id, document);
        let mut core = Core::new(Config::new(mode.0, "renderer.test"), Box::new(measure(mode.0)));
        core.show(document.provider_id.clone(), RecordKey::new(document.record_key()));
        let mut host = Self { core, state, ids: SeqIds::new(), mode, now: 0 };
        host.frame(vec![]);
        host
    }

    fn frame(&mut self, events: Vec<InputEvent>) -> FrameOutput {
        self.now += 1;
        let input = FrameInput { now: Timestamp(self.now), viewport: viewport(self.mode.0), scale: self.mode.1, events };
        self.core.frame(input, Ports { state: &mut self.state, ids: &mut self.ids })
    }
}

fn focus_rings(output: &FrameOutput) -> Vec<Rect> {
    let color = Theme::std().color("thing.focus").unwrap();
    output
        .ir
        .ops
        .iter()
        .filter_map(|cmd| match cmd {
            RenderOp::StrokeRect { rect, fill: FillPaint::Solid(c), .. } if *c == color => Some(*rect),
            _ => None,
        })
        .collect()
}

fn rect_approx(a: Rect, b: Rect) -> bool {
    (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3 && (a.w - b.w).abs() < 1e-3 && (a.h - b.h).abs() < 1e-3
}

fn feed(n: usize) -> MemState {
    let mut state = MemState::new();
    for i in 0..n {
        let id = format!("item-{i:04}");
        state.put_state(&ProviderId::new(FEED), &id, &Item { id: id.clone(), title: id.clone() });
    }
    state
}

fn complete_latest(host: &mut Host, invocation: &CommandInvocation) {
    let provider = ProviderId::new(PROVIDER);
    let result = CommandResult::completed(invocation, seq(1), None, false, None);
    host.state.put(&provider, &result);
    host.frame(vec![]);
}

#[test]
fn traversal_order_f04_and_disabled_vs_busy() {
    for mode in MODES {
        let fixture = Fixture::F04Form;
        let mut state = MemState::from_fixture(fixture);
        state::script(fixture, &mut state);
        let document = fixture.load().surfaces.remove(0);
        let mut rig_state = MemState::from_fixture(fixture);
        state::script(fixture, &mut rig_state);
        let rig = placement(rig_state, &document, mode);
        let expected = [rig.rect("enabled"), rig.rect("volume"), rig.rect("theme"), rig.rect("port")];

        let mut host = Host::new(state, &document, mode);
        // Initially no focus ring on a surface without a modal.
        assert_eq!(focus_rings(&host.frame(vec![])), vec![], "{mode:?}");

        // Tab walks enabled -> volume -> theme -> port -> wraps to enabled.
        for rect in expected.iter().chain(std::iter::once(&expected[0])) {
            let out = host.frame(vec![key(Key::Tab)]);
            let rings = focus_rings(&out);
            assert_eq!(rings.len(), 1, "{mode:?}");
            assert!(rect_approx(rings[0], *rect), "{mode:?}: got {:?}, expected {:?}", rings[0], rect);
        }

        // Shift+Tab reverses back to port -> theme -> volume -> enabled.
        for rect in expected.iter().rev() {
            let out = host.frame(vec![shift_tab()]);
            let rings = focus_rings(&out);
            assert_eq!(rings.len(), 1, "{mode:?}");
            assert!(rect_approx(rings[0], *rect), "{mode:?}: got {:?}, expected {:?}", rings[0], rect);
        }
    }

    // Disabled Button is skipped; busy Button is not skipped; newly disabled focused Button stays until next Tab.
    let mut b_disabled = button("b", "go", 160.0, 48.0);
    if let Node::Button(btn) = &mut b_disabled {
        btn.enabled = BoolSource::Bound(Bind {
            source: StateSource::Record(StateRef {
                provider: Some(ProviderId::new(PROVIDER)),
                schema: SchemaId::new("gamecult.thing.test.flag.v1"),
                key: RecordKey::new("flag"),
            }),
            member: path(&["Enabled"]),
            format: None,
        });
    }
    let doc = surface(
        indented("root", vec![button("a", "go", 160.0, 48.0), b_disabled, button("c", "go", 160.0, 48.0)]),
        vec![decl("go", &[])],
    );
    let addr = Address {
        provider: ProviderId::new(PROVIDER),
        schema: SchemaId::new("gamecult.thing.test.flag.v1"),
        key: RecordKey::new("flag"),
    };
    let put_enabled = |state: &mut MemState, enabled: bool| {
        state.put_value(addr.clone(), StateValue::Record(vec![("Enabled".into(), StateValue::Bool(enabled))]));
    };
    let mut rig_state = MemState::new();
    put_enabled(&mut rig_state, false);
    let rig = placement(rig_state, &doc, MODES[0]);
    let mut state = MemState::new();
    put_enabled(&mut state, false);
    let mut host = Host::new(state, &doc, MODES[0]);

    // Focus a (and make a busy by activating it), then Tab skips disabled b and reaches c.
    let out_a = host.frame(vec![key(Key::Tab), key(Key::Enter)]);
    assert_eq!(out_a.outbound.len(), 1);
    assert!(rect_approx(focus_rings(&out_a)[0], rig.rect("a")));
    // Next Tab goes straight to c (skipping disabled b), and Tab again wraps to busy a (not skipped!).
    assert!(rect_approx(focus_rings(&host.frame(vec![key(Key::Tab)]))[0], rig.rect("c")));
    assert!(rect_approx(focus_rings(&host.frame(vec![key(Key::Tab)]))[0], rig.rect("a")));

    // Enable b, Tab to b, then disable b: b keeps focus until next Tab, then Tab lands on c.
    put_enabled(&mut host.state, true);
    host.frame(vec![]);
    let out_b = host.frame(vec![key(Key::Tab)]);
    assert!(rect_approx(focus_rings(&out_b)[0], rig.rect("b")));
    put_enabled(&mut host.state, false);
    let still_b = host.frame(vec![]);
    assert!(rect_approx(focus_rings(&still_b)[0], rig.rect("b")));
    let disabled_press = host.frame(vec![key(Key::Enter), key(Key::Char(' '))]);
    assert!(disabled_press.outbound.is_empty());
    assert!(disabled_press.diagnostics.is_empty());
    let next_c = host.frame(vec![key(Key::Tab)]);
    assert!(rect_approx(focus_rings(&next_c)[0], rig.rect("c")));
}

#[test]
fn modal_trap_f05_opener_restore_and_escape() {
    for mode in MODES {
        let fixture = Fixture::F05ModalOverlay;
        let state = MemState::from_fixture(fixture);
        let document = fixture.load().surfaces.remove(0);
        let rig = placement(MemState::from_fixture(fixture), &document, mode);
        let mut host = Host::new(state, &document, mode);

        // Modal is open on first frame: first focusable (confirm) takes focus.
        let initial = host.frame(vec![]);
        assert_eq!(focus_rings(&initial).len(), 1, "{mode:?}");
        assert!(rect_approx(focus_rings(&initial)[0], rig.rect("confirm")), "{mode:?}");

        // Tab cycles inside the modal only: confirm -> cancel -> confirm.
        assert!(rect_approx(focus_rings(&host.frame(vec![key(Key::Tab)]))[0], rig.rect("cancel")), "{mode:?}");
        assert!(rect_approx(focus_rings(&host.frame(vec![key(Key::Tab)]))[0], rig.rect("confirm")), "{mode:?}");

        // Escape mints dismiss whatever has focus inside the modal.
        let esc = host.frame(vec![key(Key::Escape)]);
        assert_eq!(esc.outbound.len(), 1, "{mode:?}");
        assert_eq!(esc.outbound[0].command.as_str(), "dismiss", "{mode:?}");
    }

    // Modal opening from a focused background button saves opener, traps focus, and closing returns to opener.
    let mut modal_open = overlay("modal", true, vec![column("dialog", Some((160.0, 96.0)), Overflow::Visible, vec![button("confirm", "confirm", 160.0, 48.0)])]);
    if let Node::Overlay(o) = &mut modal_open {
        o.common.visible = BoolSource::Bound(Bind {
            source: StateSource::Record(StateRef {
                provider: Some(ProviderId::new(PROVIDER)),
                schema: SchemaId::new("gamecult.thing.test.modal.v1"),
                key: RecordKey::new("open"),
            }),
            member: path(&["Open"]),
            format: None,
        });
    }
    let doc = surface(
        column("root", None, Overflow::Visible, vec![button("behind", "behind", 160.0, 48.0), button("other", "other", 160.0, 48.0), modal_open]),
        vec![decl("behind", &[]), decl("other", &[]), decl("confirm", &[]), decl("dismiss", &[])],
    );
    let addr = Address {
        provider: ProviderId::new(PROVIDER),
        schema: SchemaId::new("gamecult.thing.test.modal.v1"),
        key: RecordKey::new("open"),
    };
    let set_open = |state: &mut MemState, open: bool| {
        state.put_value(addr.clone(), StateValue::Record(vec![("Open".into(), StateValue::Bool(open))]));
    };
    let mut open_state = MemState::new();
    set_open(&mut open_state, true);
    let rig_open = placement(open_state, &doc, MODES[0]);
    let mut closed_state = MemState::new();
    set_open(&mut closed_state, false);
    let rig_closed = placement(closed_state, &doc, MODES[0]);
    let mut state = MemState::new();
    set_open(&mut state, false);

    let mut host = Host::new(state, &doc, MODES[0]);
    // Focus "other" (second Tab).
    host.frame(vec![key(Key::Tab)]);
    let at_other = host.frame(vec![key(Key::Tab)]);
    assert!(rect_approx(focus_rings(&at_other)[0], rig_closed.rect("other")));

    // Open modal: focus enters modal's confirm.
    set_open(&mut host.state, true);
    let opened = host.frame(vec![]);
    assert!(rect_approx(focus_rings(&opened)[0], rig_open.rect("confirm")));

    // Close modal: focus returns to opener ("other").
    set_open(&mut host.state, false);
    let closed = host.frame(vec![]);
    assert!(rect_approx(focus_rings(&closed)[0], rig_closed.rect("other")));

    // A modal with NO focusable content has no focus ring, yet Escape still mints dismiss.
    let empty_modal = surface(
        column("root", None, Overflow::Visible, vec![overlay("modal", true, vec![fixed("info", 160.0, 48.0)])]),
        vec![decl("dismiss", &[])],
    );
    let mut empty_host = Host::new(MemState::new(), &empty_modal, MODES[0]);
    assert_eq!(focus_rings(&empty_host.frame(vec![])), vec![]);
    let esc = empty_host.frame(vec![key(Key::Escape)]);
    assert_eq!(esc.outbound.len(), 1);
    assert_eq!(esc.outbound[0].command.as_str(), "dismiss");

    // A modal whose direct child (index == floor) is a scroll pane reveals rows inside it and scrolls on Down.
    let modal_rows = Node::Repeat(RepeatNode {
        common: common("rows"),
        collection: CollectionSource::Records(RecordsSource {
            provider: Some(ProviderId::new(FEED)),
            schema: SchemaId::new("gamecult.thing.test.item.v1"),
            key_prefix: "item-".into(),
        }),
        key_member: path(&["Id"]),
        template: std::boxed::Box::new(button("row", "pick", 160.0, 48.0)),
    });
    let scroll_modal = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![
                button("behind", "behind", 160.0, 48.0),
                overlay("modal", true, vec![column("mpane", Some((160.0, 96.0)), Overflow::Scroll, vec![modal_rows])]),
            ],
        ),
        vec![decl("behind", &[]), decl("pick", &[]), decl("dismiss", &[])],
    );
    let m_rig = placement(feed(6), &scroll_modal, MODES[0]);
    let mpane_rect = m_rig.rect("mpane");
    let mut m_host = Host::new(feed(6), &scroll_modal, MODES[0]);
    // Wheel down on modal's pane, then Down key from row 0 scrolls the pane, then Shift+Tab reveals row 5 inside pane.
    let before_m = m_host.frame(vec![]);
    let after_m_down = m_host.frame(vec![key(Key::Down)]);
    assert_ne!(before_m.ir, after_m_down.ir);
    // Reset to top via Home, then Shift+Tab wraps to row 5 (scrolled out below), revealing it inside mpane.
    m_host.frame(vec![key(Key::Home)]);
    let revealed_m = m_host.frame(vec![shift_tab()]);
    let m_ring = focus_rings(&revealed_m)[0];
    assert!(m_ring.y >= mpane_rect.y - 1e-3 && m_ring.y + m_ring.h <= mpane_rect.y + mpane_rect.h + 1e-3);
}

#[test]
fn focus_survives_republish_and_repeat_reorder_and_falls_back_on_removal() {
    // Keyed Repeat: focus on item-0001 survives reorder, and falls back to preceding then next on removal.
    let doc = rows_surface();
    let mut host = Host::new(feed(4), &doc, MODES[0]);
    // Tab to item-0000, then Tab to item-0001.
    host.frame(vec![key(Key::Tab)]);
    host.frame(vec![key(Key::Tab)]);
    // Reorder by inserting item-0000a before item-0001, and republish: focus keeps item-0001.
    host.state.put_state(&ProviderId::new(FEED), "item-0000a", &Item { id: "item-0000a".into(), title: "item-0000a".into() });
    host.state.put(&doc.provider_id, &doc);
    assert_eq!(focus_rings(&host.frame(vec![])).len(), 1);
    // Activating Enter fires on item-0001.
    let out1 = host.frame(vec![key(Key::Enter)]);
    assert_eq!(out1.outbound[0].items, vec!["item-0001"]);
    complete_latest(&mut host, &out1.outbound[0]);

    // Remove item-0001: fallback must move to nearest preceding focusable (item-0000a).
    host.state.delete(&Address {
        provider: ProviderId::new(FEED),
        schema: SchemaId::new("gamecult.thing.test.item.v1"),
        key: RecordKey::new("item-0001"),
    });
    host.frame(vec![]);
    let after_del_1 = host.frame(vec![key(Key::Enter)]);
    assert_eq!(after_del_1.outbound[0].items, vec!["item-0000a"]);
    complete_latest(&mut host, &after_del_1.outbound[0]);

    // Tab to item-0002 (after item-0000a), then delete both item-0000a and item-0002:
    // fallback must move to nearest preceding surviving stop (item-0000), not forward to item-0003.
    host.frame(vec![key(Key::Tab)]);
    host.state.delete(&Address {
        provider: ProviderId::new(FEED),
        schema: SchemaId::new("gamecult.thing.test.item.v1"),
        key: RecordKey::new("item-0000a"),
    });
    host.state.delete(&Address {
        provider: ProviderId::new(FEED),
        schema: SchemaId::new("gamecult.thing.test.item.v1"),
        key: RecordKey::new("item-0002"),
    });
    host.frame(vec![]);
    let after_del_2 = host.frame(vec![key(Key::Enter)]);
    assert_eq!(after_del_2.outbound[0].items, vec!["item-0000"]);
    complete_latest(&mut host, &after_del_2.outbound[0]);

    // Remove item-0000 (first in order, pos == 0): fallback must move to next (item-0003).
    host.state.delete(&Address {
        provider: ProviderId::new(FEED),
        schema: SchemaId::new("gamecult.thing.test.item.v1"),
        key: RecordKey::new("item-0000"),
    });
    host.frame(vec![]);
    let after_del_0 = host.frame(vec![key(Key::Enter)]);
    assert_eq!(after_del_0.outbound[0].items, vec!["item-0003"]);

    // Surface switch clears focus even when the new surface shares the same node id ("a").
    let first = controls_surface();
    let mut second = controls_surface();
    second.label = seg("second");
    let mut sw_state = MemState::new();
    sw_state.put(&second.provider_id, &second);
    let mut sw_host = Host::new(sw_state, &first, MODES[0]);
    assert_eq!(focus_rings(&sw_host.frame(vec![key(Key::Tab)])).len(), 1);
    sw_host.core.show(second.provider_id.clone(), RecordKey::new(second.record_key()));
    let switched = sw_host.frame(vec![]);
    assert_eq!(focus_rings(&switched), vec![]);
}

#[test]
fn activation_keys_button_toggle_text_input_repeat_text_and_confirm_block() {
    // Button: Enter and Space activate once; repeat activates nothing; Key+Text Space activates once; busy is silent.
    let mut doc = controls_surface();
    let confirm_decl = CommandDecl {
        id: CommandId::new("ask"),
        payload_schema: SchemaId::new("gamecult.thing.test.ask.v1"),
        captures: vec![],
        confirm: Some("sure?".into()),
    };
    if let Node::Box(root) = &mut doc.root {
        root.children.push(button("ask-btn", "ask", 160.0, 48.0));
    }
    doc.commands.push(confirm_decl);

    let mut host = Host::new(MemState::new(), &doc, MODES[0]);
    // Tab to "a": Ctrl/Alt/Meta+Enter and non-activation keys do nothing; plain Enter mints once.
    host.frame(vec![key(Key::Tab)]);
    let modified_or_other = host.frame(vec![
        InputEvent::Key { key: Key::Enter, modifiers: Modifiers { ctrl: true, ..mods() }, repeat: false },
        InputEvent::Key { key: Key::Enter, modifiers: Modifiers { alt: true, ..mods() }, repeat: false },
        InputEvent::Key { key: Key::Enter, modifiers: Modifiers { meta: true, ..mods() }, repeat: false },
        key(Key::Char('x')),
    ]);
    assert!(modified_or_other.outbound.is_empty());
    let enter = host.frame(vec![key(Key::Enter)]);
    assert_eq!(enter.outbound.len(), 1);
    assert_eq!(enter.outbound[0].command.as_str(), "go");

    // Busy Button is silent on Enter/Space.
    let busy_press = host.frame(vec![key(Key::Enter), key(Key::Char(' '))]);
    assert!(busy_press.outbound.is_empty());
    assert!(busy_press.diagnostics.is_empty());

    // Tab to "b": repeat Space/Enter mints nothing; Key(' ') + Text(" ") mints once.
    host.frame(vec![key(Key::Tab)]);
    let rep = host.frame(vec![key_repeat(Key::Enter), key_repeat(Key::Char(' '))]);
    assert!(rep.outbound.is_empty());
    let space = host.frame(vec![key(Key::Char(' ')), InputEvent::Text(" ".into())]);
    assert_eq!(space.outbound.len(), 1);
    assert_eq!(space.outbound[0].command.as_str(), "go");

    // Tab to Toggle "flag": non-activating key does nothing; Space flips false -> true; Enter flips true -> false.
    host.frame(vec![key(Key::Tab)]);
    assert!(host.frame(vec![key(Key::Char('x'))]).outbound.is_empty());
    let tog1 = host.frame(vec![key(Key::Char(' ')), InputEvent::Text(" ".into())]);
    assert_eq!(tog1.outbound.len(), 1);
    assert_eq!(tog1.outbound[0].captured[0].value, InputValue::Bool(BoolValue { value: true }));
    complete_latest(&mut host, &tog1.outbound[0]);
    let tog2 = host.frame(vec![key(Key::Enter)]);
    assert_eq!(tog2.outbound.len(), 1);
    assert_eq!(tog2.outbound[0].captured[0].value, InputValue::Bool(BoolValue { value: false }));
    complete_latest(&mut host, &tog2.outbound[0]);

    // Tab to "level": Enter/other key does not activate Slider; Tab to "ask-btn", Enter -> confirms; keys are swallowed while confirming.
    host.frame(vec![key(Key::Tab)]);
    assert!(host.frame(vec![key(Key::Enter), key(Key::Char('x'))]).outbound.is_empty());
    let ask_focused = host.frame(vec![key(Key::Tab)]);
    let ask_ring = focus_rings(&ask_focused);
    assert_eq!(ask_ring.len(), 1);
    assert!(rect_approx(ask_ring[0], placement(MemState::new(), &doc, MODES[0]).rect("ask-btn")));
    let ask = host.frame(vec![key(Key::Enter)]);
    assert!(ask.outbound.is_empty());
    assert!(host.core.confirming().is_some());

    let blocked = host.frame(vec![key(Key::Tab), key(Key::Char(' '))]);
    assert!(blocked.outbound.is_empty());
    assert!(blocked.diagnostics.is_empty());
    assert_eq!(focus_rings(&blocked), ask_ring, "Tab while confirming must keep focus on ask-btn");

    // TextInput single-line submits on Enter; multiline does not.
    let fields_doc = fields_surface();
    let mut tf_host = Host::new(MemState::new(), &fields_doc, MODES[0]);
    let sub = tf_host.frame(vec![key(Key::Tab), key(Key::Enter)]);
    assert_eq!(sub.outbound.len(), 1);
    assert_eq!(sub.outbound[0].command.as_str(), "go");

    let mut multi_doc = fields_surface();
    if let Node::Box(root) = &mut multi_doc.root
        && let Node::TextInput(ti) = &mut root.children[0]
    {
        ti.multiline = true;
    }
    let mut m_host = Host::new(MemState::new(), &multi_doc, MODES[0]);
    let m_sub = m_host.frame(vec![key(Key::Tab), key(Key::Enter)]);
    assert!(m_sub.outbound.is_empty());
}

#[test]
fn slider_keys_step_page_home_end_snap_clamp_and_busy_block() {
    let doc = lone_slider(20.0, 120.0, 5.0);
    let mut host = Host::new(MemState::new(), &doc, MODES[0]);
    host.frame(vec![key(Key::Tab)]);

    let expect_num = |out: &FrameOutput, val: f64| {
        assert_eq!(out.outbound.len(), 1);
        assert_eq!(out.outbound[0].captured[0].value, InputValue::Number(NumberValue { value: val }));
    };

    // Right: 20 -> 25
    let o1 = host.frame(vec![key(Key::Right)]);
    expect_num(&o1, 25.0);

    // Second key while first is busy yields ActivationBlocked and writes no new draft (still 25).
    let blocked = host.frame(vec![key(Key::Up)]);
    assert!(blocked.outbound.is_empty());
    assert_eq!(blocked.diagnostics.iter().map(|d| d.code).collect::<Vec<_>>(), [Code::ActivationBlocked]);
    complete_latest(&mut host, &o1.outbound[0]);

    // PageUp (+10 steps = +50): 25 -> 75; Up: 75 -> 80; Left: 80 -> 75; Down: 75 -> 70; PageDown (-50): 70 -> 20; Left clamps at 20.
    for (k, v) in [
        (Key::PageUp, 75.0),
        (Key::Up, 80.0),
        (Key::Left, 75.0),
        (Key::Down, 70.0),
        (Key::PageDown, 20.0),
        (Key::Left, 20.0),
        (Key::End, 120.0),
        (Key::Right, 120.0),
        (Key::Home, 20.0),
    ] {
        let out = host.frame(vec![key(k)]);
        expect_num(&out, v);
        complete_latest(&mut host, &out.outbound[0]);
    }

    // step <= 0 falls back to (max - min) / 100.0; non-finite bound value falls back to min.
    let zero_step = lone_slider(20.0, 120.0, 0.0);
    let mut z_host = Host::new(MemState::new(), &zero_step, MODES[0]);
    z_host.frame(vec![key(Key::Tab)]);
    let z_out = z_host.frame(vec![key(Key::Right)]);
    expect_num(&z_out, 21.0);

    let nan_slider = Node::Slider(SliderNode {
        common: common("level"),
        min: 20.0,
        max: 120.0,
        step: 5.0,
        value: NumberSource::Bound(Bind {
            source: StateSource::Record(StateRef {
                provider: Some(ProviderId::new(PROVIDER)),
                schema: SchemaId::new("gamecult.thing.test.nan.v1"),
                key: RecordKey::new("nan"),
            }),
            member: path(&["V"]),
            format: None,
        }),
        commit: command("set"),
    });
    let nan_doc = surface(indented("root", vec![nan_slider]), vec![decl("set", &["level"])]);
    let mut nan_state = MemState::new();
    nan_state.put_value(
        Address {
            provider: ProviderId::new(PROVIDER),
            schema: SchemaId::new("gamecult.thing.test.nan.v1"),
            key: RecordKey::new("nan"),
        },
        StateValue::Record(vec![("V".into(), StateValue::Float(f64::NAN))]),
    );
    let mut n_host = Host::new(nan_state, &nan_doc, MODES[0]);
    n_host.frame(vec![key(Key::Tab)]);
    let n_out = n_host.frame(vec![key(Key::Right)]);
    expect_num(&n_out, 25.0);
}

#[test]
fn key_scroll_and_reveal_in_pixels_and_cells() {
    // 1. f06-scroll-list: scroller with no focusables inside is a stop and takes Down/PageDown/End/Home.
    for mode in MODES {
        let fixture = Fixture::F06ScrollList;
        let mut state = MemState::from_fixture(fixture);
        state::script(fixture, &mut state);
        let document = fixture.load().surfaces.remove(0);
        let mut host = Host::new(state, &document, mode);

        // Before Tab: no focus, Down scrolls nothing.
        let before = host.frame(vec![]);
        let no_focus_down = host.frame(vec![key(Key::Down)]);
        assert_eq!(before.ir, no_focus_down.ir, "{mode:?}");

        // Tab focuses root scroller (only stop), showing its clip ring.
        let tabbed = host.frame(vec![key(Key::Tab)]);
        assert_eq!(focus_rings(&tabbed).len(), 1, "{mode:?}");

        // Down scrolls a line; Up returns to top.
        let after_down = host.frame(vec![key(Key::Down)]);
        assert_ne!(tabbed.ir, after_down.ir, "{mode:?}");
        let back_up = host.frame(vec![key(Key::Up)]);
        assert_eq!(tabbed.ir, back_up.ir, "{mode:?}");

        // PageDown scrolls by clip height; PageUp returns to top.
        let after_pgdn = host.frame(vec![key(Key::PageDown)]);
        assert_ne!(tabbed.ir, after_pgdn.ir, "{mode:?}");
        assert_ne!(after_down.ir, after_pgdn.ir, "{mode:?}");
        let back_pgup = host.frame(vec![key(Key::PageUp)]);
        assert_eq!(tabbed.ir, back_pgup.ir, "{mode:?}");

        // End clamps at max; another Down stays identical.
        let at_end = host.frame(vec![key(Key::End)]);
        let past_end = host.frame(vec![key(Key::Down)]);
        assert_eq!(at_end.ir, past_end.ir, "{mode:?}");

        // Home returns to top (same IR as tabbed).
        let at_home = host.frame(vec![key(Key::Home)]);
        assert_eq!(at_home.ir, tabbed.ir, "{mode:?}");
    }

    // 1b. Bordered horizontal-only scroller: ring strokes its clip rect (padding box, inset from border rect) and Right/Left scroll horizontally.
    let mut hpane = column("hpane", Some((160.0, 80.0)), Overflow::Scroll, vec![fixed("wide", 400.0, 40.0)]);
    if let Node::Box(b) = &mut hpane {
        b.paint.border = Some(Border {
            fill: solid(ColorRef::Rgba(Rgba { r: 74, g: 74, b: 96, a: 255 })),
            width: 4.0,
        });
    }
    let hdoc = surface(column("root", None, Overflow::Visible, vec![hpane]), vec![]);
    let hrig = placement(MemState::new(), &hdoc, MODES[0]);
    let hpane_rect = hrig.rect("hpane");
    let mut h_host = Host::new(MemState::new(), &hdoc, MODES[0]);
    let h_tabbed = h_host.frame(vec![key(Key::Tab)]);
    let h_ring = focus_rings(&h_tabbed)[0];
    assert_eq!(h_ring, Rect { x: hpane_rect.x + 4.0, y: hpane_rect.y + 4.0, w: hpane_rect.w - 8.0, h: hpane_rect.h - 8.0 });
    let h_right = h_host.frame(vec![key(Key::Right)]);
    assert_ne!(h_tabbed.ir, h_right.ir);
    let h_left = h_host.frame(vec![key(Key::Left)]);
    assert_eq!(h_tabbed.ir, h_left.ir);

    // 1c. Nested scrollers with non-zero clip origin: revealing deep button updates inner x/y and preserves valid outer scroll.
    let mut deep_row = column("deep-row", None, Overflow::Visible, vec![fixed("ix", 260.0, 30.0), button("deep", "go", 60.0, 30.0), fixed("ix_tail", 100.0, 30.0)]);
    if let Node::Box(b) = &mut deep_row {
        b.style.direction = Direction::Row;
    }
    let inner_pane = column("inner", Some((200.0, 100.0)), Overflow::Scroll, vec![fixed("iy", 10.0, 200.0), deep_row, fixed("iy_tail", 10.0, 100.0)]);
    let mut outer_pane = column("outer", Some((240.0, 140.0)), Overflow::Scroll, vec![inner_pane, fixed("ospacer", 400.0, 300.0)]);
    if let Node::Box(b) = &mut outer_pane {
        b.style.padding = edges(px(8.0));
    }
    let nested_doc = surface(
        column("root", None, Overflow::Visible, vec![fixed("hdr", 200.0, 20.0), outer_pane]),
        vec![decl("go", &[])],
    );
    let nrig = placement(MemState::new(), &nested_doc, MODES[0]);
    let outer_rect = nrig.rect("outer");
    let inner_rect = nrig.rect("inner");
    let deep_rect = nrig.rect("deep");
    let mut n_host = Host::new(MemState::new(), &nested_doc, MODES[0]);
    let before_wheel = n_host.frame(vec![]);
    let after_wheel = n_host.frame(vec![InputEvent::Wheel {
        at: (outer_rect.x + outer_rect.w - 10.0, outer_rect.y + outer_rect.h - 10.0),
        delta: (10.0, 10.0),
        unit: WheelUnit::Units,
        modifiers: mods(),
    }]);
    assert_ne!(before_wheel.ir, after_wheel.ir);
    let deep_revealed = n_host.frame(vec![key(Key::Tab)]);
    let n_ring = focus_rings(&deep_revealed)[0];
    let inner_dx = (deep_rect.x + deep_rect.w) - (inner_rect.x + inner_rect.w);
    let inner_dy = (deep_rect.y + deep_rect.h) - (inner_rect.y + inner_rect.h);
    let expected = Rect { x: deep_rect.x - inner_dx - 10.0, y: deep_rect.y - inner_dy - 10.0, w: deep_rect.w, h: deep_rect.h };
    assert!(rect_approx(n_ring, expected), "expected deep ring {:?}, got {:?}", expected, n_ring);

    // 1d. PageDown scrolls by clip.h (100), not clip.w (400).
    let marker_color = Rgba { r: 1, g: 2, b: 3, a: 255 };
    let marker = Node::Box(BoxNode {
        common: common("marker"),
        style: BoxStyle { size: size2(px(100.0), px(100.0)), ..style() },
        paint: Paint {
            background: Some(solid(ColorRef::Rgba(marker_color.clone()))),
            border: None,
            radii: radii(0.0),
            shadow: None,
        },
        role: Role::Group,
        children: vec![],
        on_pointer: None,
        on_wheel: None,
    });
    let tall_doc = surface(
        column("root", None, Overflow::Visible, vec![column("tpane", Some((400.0, 100.0)), Overflow::Scroll, vec![fixed("t0", 100.0, 200.0), marker, fixed("t1", 100.0, 700.0)])]),
        vec![],
    );
    let mut t_host = Host::new(MemState::new(), &tall_doc, MODES[0]);
    t_host.frame(vec![key(Key::Tab)]);
    let after_page = t_host.frame(vec![key(Key::PageDown)]);
    let marker_y = after_page.ir.ops.iter().find_map(|c| match c {
        RenderOp::FillRect { rect, fill: FillPaint::Solid(color), .. } if *color == marker_color => Some(rect.y),
        _ => None,
    });
    assert_eq!(marker_y, Some(100.0));

    // 1e. Reveal above clip_start > 0 brings scrolled-above button back to clip_start.
    let top_doc = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![
                fixed("hdr", 200.0, 100.0),
                column("opane", Some((200.0, 100.0)), Overflow::Scroll, vec![button("top_btn", "go", 100.0, 40.0), fixed("tail", 100.0, 300.0)]),
            ],
        ),
        vec![decl("go", &[])],
    );
    let trig = placement(MemState::new(), &top_doc, MODES[0]);
    let opane_rect = trig.rect("opane");
    let top_rect = trig.rect("top_btn");
    let mut top_host = Host::new(MemState::new(), &top_doc, MODES[0]);
    top_host.frame(vec![InputEvent::Wheel { at: inside(opane_rect), delta: (0.0, 150.0), unit: WheelUnit::Units, modifiers: mods() }]);
    let top_revealed = top_host.frame(vec![key(Key::Tab)]);
    assert!(rect_approx(focus_rings(&top_revealed)[0], top_rect));

    // 2. Tab to a row scrolled out brings it fully inside by the least offset.
    for mode in MODES {
        let document = rows_surface();
        let rig = placement(feed(20), &document, mode);
        let pane_rect = rig.rect("pane");
        let r0 = rig.rect(row_id("item-0000", "row").as_str());
        let r1 = rig.rect(row_id("item-0001", "row").as_str());
        let step = r1.y - r0.y;
        let mut host = Host::new(feed(20), &document, mode);

        // Scroll pane down by 5 rows with wheel, then Tab to row 0 (scrolled out above!).
        // Reveal must bring row 0 inside pane at offset 0 (least offset).
        let before_scroll = host.frame(vec![]);
        let scrolled = host.frame(vec![InputEvent::Wheel {
            at: inside(pane_rect),
            delta: (0.0, step * 5.0),
            unit: WheelUnit::Units,
            modifiers: mods(),
        }]);
        assert_ne!(scrolled.ir, before_scroll.ir);

        let revealed = host.frame(vec![key(Key::Tab)]);
        let rings = focus_rings(&revealed);
        assert_eq!(rings.len(), 1, "{mode:?}");
        assert!(rect_approx(rings[0], r0), "{mode:?}: row 0 brought back to top of pane, got {:?}", rings[0]);

        // Now Shift+Tab to "below", then Shift+Tab to row 19 (scrolled out below!):
        // row 19 must be revealed inside pane's clip (its bottom aligned with pane's bottom).
        host.frame(vec![shift_tab()]);
        let last_row = host.frame(vec![shift_tab()]);
        let ring = focus_rings(&last_row)[0];
        assert!(
            ring.y >= pane_rect.y - 1e-3 && ring.y + ring.h <= pane_rect.y + pane_rect.h + 1e-3,
            "{mode:?}: row 19 ring {:?} inside pane {:?}",
            ring,
            pane_rect
        );
    }
}

#[test]
fn focus_visible_pointer_tab_and_window_focus() {
    for mode in MODES {
        let document = controls_surface();
        let rig = placement(MemState::new(), &document, mode);
        let mut host = Host::new(MemState::new(), &document, mode);

        // Pointer down on control "a" focuses it without a ring (visible=false).
        let a_pt = inside(rig.rect("a"));
        let clicked = host.frame(vec![down(a_pt), up(a_pt)]);
        assert_eq!(focus_rings(&clicked), vec![], "{mode:?}");

        // Tab moves from "a" to "b" and shows the focus ring on "b".
        let tabbed = host.frame(vec![key(Key::Tab)]);
        let rings = focus_rings(&tabbed);
        assert_eq!(rings.len(), 1, "{mode:?}");
        assert!(rect_approx(rings[0], rig.rect("b")), "{mode:?}");

        // Focus(false) hides the ring; Focus(true) shows it again.
        let lost = host.frame(vec![InputEvent::Focus(false)]);
        assert_eq!(focus_rings(&lost), vec![], "{mode:?}");
        let gained = host.frame(vec![InputEvent::Focus(true)]);
        assert_eq!(focus_rings(&gained).len(), 1, "{mode:?}");
        assert!(rect_approx(focus_rings(&gained)[0], rig.rect("b")), "{mode:?}");

        // Pointer down on empty space (outside any control) blurs.
        let blurred = host.frame(vec![down((0.5, 0.5)), up((0.5, 0.5))]);
        assert_eq!(focus_rings(&blurred), vec![], "{mode:?}");
        // Next Tab starts at "a" again because focus was cleared.
        let restarted = host.frame(vec![key(Key::Tab)]);
        assert!(rect_approx(focus_rings(&restarted)[0], rig.rect("a")), "{mode:?}");
    }

    // Pointer down on a modal scrim leaves focus intact.
    let doc = modal_surface();
    let mut host = Host::new(MemState::new(), &doc, MODES[0]);
    let before = host.frame(vec![]);
    assert_eq!(focus_rings(&before).len(), 1);
    let scrim_hit = host.frame(vec![down((790.0, 590.0)), up((790.0, 590.0))]);
    assert_eq!(focus_rings(&scrim_hit), focus_rings(&before));

    // Focus(false) cancels an in-progress Slider drag and restores prior draft.
    let slider_doc = lone_slider(0.0, 100.0, 10.0);
    let rig = placement(MemState::new(), &slider_doc, MODES[0]);
    let track = rig.rect("level");
    let mut s_host = Host::new(MemState::new(), &slider_doc, MODES[0]);
    s_host.frame(vec![down((track.x + 0.5 * track.w, track.y + 0.5))]);
    s_host.frame(vec![InputEvent::Focus(false)]);
    let stray_up = s_host.frame(vec![up((track.x + 0.5 * track.w, track.y + 0.5))]);
    assert!(stray_up.outbound.is_empty());
}

fn bound_flag(key: &str, field: &str) -> BoolSource {
    BoolSource::Bound(Bind {
        source: StateSource::Record(StateRef {
            provider: Some(ProviderId::new(PROVIDER)),
            schema: SchemaId::new("gamecult.thing.test.flags.v1"),
            key: RecordKey::new(key),
        }),
        member: path(&[field]),
        format: None,
    })
}

#[test]
fn nested_modal_trap_preserves_outer_opener_and_restores_across_dismissals() {
    let mut other_btn = button("other_btn", "go", 160.0, 48.0);
    let mut main_btn = button("main_btn", "go", 160.0, 48.0);
    if let Node::Button(b) = &mut main_btn {
        b.common.visible = bound_flag("nested", "MainVis");
    }
    let mut m1_a = button("m1_a", "go", 160.0, 48.0);
    if let Node::Button(b) = &mut m1_a {
        b.common.visible = bound_flag("nested", "M1aVis");
    }
    let mut m1_b = button("m1_b", "go", 160.0, 48.0);
    if let Node::Button(b) = &mut m1_b {
        b.common.visible = bound_flag("nested", "M1bVis");
    }
    let mut m2 = overlay(
        "m2",
        true,
        vec![column("m2_dialog", Some((120.0, 60.0)), Overflow::Visible, vec![button("m2_btn", "go", 120.0, 48.0)])],
    );
    if let Node::Overlay(o) = &mut m2 {
        o.common.visible = bound_flag("nested", "M2Open");
    }
    let mut m1 = overlay(
        "m1",
        true,
        vec![column("m1_dialog", Some((160.0, 120.0)), Overflow::Visible, vec![m1_a, m1_b, m2])],
    );
    if let Node::Overlay(o) = &mut m1 {
        o.common.visible = bound_flag("nested", "M1Open");
    }
    // Keep other_btn always visible; make it easy to check its rect.
    if let Node::Button(b) = &mut other_btn {
        b.common.visible = lit_bool(true);
    }

    let doc = surface(
        column("root", None, Overflow::Visible, vec![other_btn, main_btn, m1]),
        vec![decl("go", &[]), decl("dismiss", &[])],
    );
    let addr = Address {
        provider: ProviderId::new(PROVIDER),
        schema: SchemaId::new("gamecult.thing.test.flags.v1"),
        key: RecordKey::new("nested"),
    };
    let set_flags_vis = |state: &mut MemState, m1_open: bool, m2_open: bool, main_vis: bool, m1a_vis: bool, m1b_vis: bool| {
        state.put_value(
            addr.clone(),
            StateValue::Record(vec![
                ("M1Open".into(), StateValue::Bool(m1_open)),
                ("M2Open".into(), StateValue::Bool(m2_open)),
                ("MainVis".into(), StateValue::Bool(main_vis)),
                ("M1aVis".into(), StateValue::Bool(m1a_vis)),
                ("M1bVis".into(), StateValue::Bool(m1b_vis)),
            ]),
        );
    };
    let set_flags = |state: &mut MemState, m1_open: bool, m2_open: bool, main_vis: bool, m1b_vis: bool| {
        set_flags_vis(state, m1_open, m2_open, main_vis, true, m1b_vis);
    };

    let mut s_root = MemState::new();
    set_flags(&mut s_root, false, false, true, true);
    let rig_root = placement(s_root, &doc, MODES[0]);

    let mut s_m1 = MemState::new();
    set_flags(&mut s_m1, true, false, true, true);
    let rig_m1 = placement(s_m1, &doc, MODES[0]);

    let mut s_m2 = MemState::new();
    set_flags(&mut s_m2, true, true, true, true);
    let rig_m2 = placement(s_m2, &doc, MODES[0]);

    let mut state = MemState::new();
    set_flags(&mut state, false, false, true, true);
    let mut host = Host::new(state, &doc, MODES[0]);

    // 1. Focus main_btn (second Tab), open M1 -> m1_a, Tab -> m1_b, open M2 -> m2_btn.
    host.frame(vec![key(Key::Tab)]);
    let at_main = host.frame(vec![key(Key::Tab)]);
    assert!(rect_approx(focus_rings(&at_main)[0], rig_root.rect("main_btn")));

    set_flags(&mut host.state, true, false, true, true);
    let in_m1_a = host.frame(vec![]);
    assert!(rect_approx(focus_rings(&in_m1_a)[0], rig_m1.rect("m1_a")));
    let in_m1_b = host.frame(vec![key(Key::Tab)]);
    assert!(rect_approx(focus_rings(&in_m1_b)[0], rig_m1.rect("m1_b")));

    set_flags(&mut host.state, true, true, true, true);
    let in_m2 = host.frame(vec![]);
    assert!(rect_approx(focus_rings(&in_m2)[0], rig_m2.rect("m2_btn")));

    // 2. Close M2 while M1 remains open: restores m1_b (not m1_a!).
    set_flags(&mut host.state, true, false, true, true);
    let back_m1_b = host.frame(vec![]);
    assert!(rect_approx(focus_rings(&back_m1_b)[0], rig_m1.rect("m1_b")));

    // 3. Close M1: restores main_btn (not None!).
    set_flags(&mut host.state, false, false, true, true);
    let back_main = host.frame(vec![]);
    assert!(rect_approx(focus_rings(&back_main)[0], rig_root.rect("main_btn")));

    // 4. Close outer M1 directly while M2 is open (both close at once): restores main_btn.
    set_flags(&mut host.state, true, false, true, true);
    host.frame(vec![]);
    host.frame(vec![key(Key::Tab)]);
    set_flags(&mut host.state, true, true, true, true);
    assert!(rect_approx(focus_rings(&host.frame(vec![]))[0], rig_m2.rect("m2_btn")));
    set_flags(&mut host.state, false, true, true, true);
    let closed_both = host.frame(vec![]);
    assert!(rect_approx(focus_rings(&closed_both)[0], rig_root.rect("main_btn")));

    // 5. Saved opener vanishes while nested modal is open: falls back to first stop in remaining scope.
    set_flags(&mut host.state, true, false, true, true);
    host.frame(vec![]);
    host.frame(vec![key(Key::Tab)]);
    set_flags(&mut host.state, true, true, true, true);
    host.frame(vec![]);
    // Hide m1_b while M2 is open, then close M2 -> falls back to m1_a.
    set_flags(&mut host.state, true, false, true, false);
    let fallback_m1 = host.frame(vec![]);
    assert!(rect_approx(focus_rings(&fallback_m1)[0], rig_m1.rect("m1_a")));
    // Hide main_btn while M1 is open, then close M1 -> falls back to other_btn.
    set_flags(&mut host.state, false, false, false, false);
    let fallback_root = host.frame(vec![]);
    assert!(rect_approx(focus_rings(&fallback_root)[0], rig_root.rect("other_btn")));

    // 6. Opening modal with no root focus returns to no focus on close; empty M1 gaining a stop while M2 is open focuses M1's first stop on M2 close.
    let mut idle_state = MemState::new();
    set_flags(&mut idle_state, false, false, true, true);
    let mut idle_host = Host::new(idle_state, &doc, MODES[0]);
    assert_eq!(focus_rings(&idle_host.frame(vec![])), vec![]);
    set_flags_vis(&mut idle_host.state, true, false, true, false, false);
    assert_eq!(focus_rings(&idle_host.frame(vec![])), vec![]);
    set_flags_vis(&mut idle_host.state, true, true, true, false, false);
    assert!(rect_approx(focus_rings(&idle_host.frame(vec![]))[0], rig_m2.rect("m2_btn")));
    set_flags_vis(&mut idle_host.state, true, false, true, true, false);
    assert!(rect_approx(focus_rings(&idle_host.frame(vec![]))[0], rig_m1.rect("m1_a")));
    set_flags(&mut idle_host.state, false, false, true, true);
    assert_eq!(focus_rings(&idle_host.frame(vec![])), vec![]);

    // 7. Surface switch while modal is open clears trap stack so new surface doesn't restore stale opener.
    let mut alt = surface(
        column("root", None, Overflow::Visible, vec![button("main_btn", "go", 160.0, 48.0)]),
        vec![decl("go", &[])],
    );
    alt.label = seg("alt");
    idle_host.state.put(&alt.provider_id, &alt);
    set_flags(&mut idle_host.state, false, false, true, true);
    idle_host.frame(vec![key(Key::Tab)]);
    idle_host.frame(vec![key(Key::Tab)]); // main_btn focused
    set_flags(&mut idle_host.state, true, false, true, true);
    idle_host.frame(vec![]); // M1 open with main_btn saved on trap stack
    idle_host.core.show(alt.provider_id.clone(), RecordKey::new(alt.record_key()));
    assert_eq!(focus_rings(&idle_host.frame(vec![])), vec![]);
}

#[test]
fn disabled_then_removed_fallback_moves_to_nearest_stop() {
    let mut a = button("a", "go", 160.0, 48.0);
    if let Node::Button(btn) = &mut a {
        btn.enabled = bound_flag("disp", "AEn");
        btn.common.visible = bound_flag("disp", "AVis");
    }
    let mut b = button("b", "go", 160.0, 48.0);
    if let Node::Button(btn) = &mut b {
        btn.enabled = bound_flag("disp", "BEn");
        btn.common.visible = bound_flag("disp", "BVis");
    }
    let doc = surface(
        indented("root", vec![a, b, button("c", "go", 160.0, 48.0)]),
        vec![decl("go", &[])],
    );
    let addr = Address {
        provider: ProviderId::new(PROVIDER),
        schema: SchemaId::new("gamecult.thing.test.flags.v1"),
        key: RecordKey::new("disp"),
    };
    let set_disp = |state: &mut MemState, a_en: bool, a_vis: bool, b_en: bool, b_vis: bool| {
        state.put_value(
            addr.clone(),
            StateValue::Record(vec![
                ("AEn".into(), StateValue::Bool(a_en)),
                ("AVis".into(), StateValue::Bool(a_vis)),
                ("BEn".into(), StateValue::Bool(b_en)),
                ("BVis".into(), StateValue::Bool(b_vis)),
            ]),
        );
    };
    let mut rig_state = MemState::new();
    set_disp(&mut rig_state, true, true, true, true);
    let rig = placement(rig_state, &doc, MODES[0]);

    // Case 1: focus b between a and c, disable b on frame N (stays focused), hide b on frame N+1 -> falls back to a.
    let mut state = MemState::new();
    set_disp(&mut state, true, true, true, true);
    let mut host = Host::new(state, &doc, MODES[0]);
    host.frame(vec![key(Key::Tab)]);
    let at_b = host.frame(vec![key(Key::Tab)]);
    assert!(rect_approx(focus_rings(&at_b)[0], rig.rect("b")));

    set_disp(&mut host.state, true, true, false, true);
    let still_b = host.frame(vec![]);
    assert!(rect_approx(focus_rings(&still_b)[0], rig.rect("b")));

    set_disp(&mut host.state, true, true, false, false);
    let fallback_a = host.frame(vec![]);
    assert!(rect_approx(focus_rings(&fallback_a)[0], rig.rect("a")));

    // Case 2: focus first stop a, disable a on frame N, hide a on frame N+1 -> falls back forward to c (since b is hidden).
    set_disp(&mut host.state, false, true, false, false);
    let still_a = host.frame(vec![]);
    assert!(rect_approx(focus_rings(&still_a)[0], rig.rect("a")));

    let mut rig_c_state = MemState::new();
    set_disp(&mut rig_c_state, false, false, false, false);
    let rig_c = placement(rig_c_state, &doc, MODES[0]);

    set_disp(&mut host.state, false, false, false, false);
    let fallback_c = host.frame(vec![]);
    assert!(rect_approx(focus_rings(&fallback_c)[0], rig_c.rect("c")));
}
