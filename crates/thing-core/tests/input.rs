//! Pointer input through `Core::frame`, the one way a host reaches it: a click lands on the node the
//! user saw drawn, in the frame the user saw it, and mints through the one activation primitive. The
//! routes themselves (hit-testing, press state, the wheel) are tested in the crate, where they are visible.
//! Every test derives its points from the geometry render placed. Ordering is forced: a test that
//! depends on an order puts the events in one frame or in two, and says which.

mod support;

use support::*;
use thing_contract::*;
use thing_core::bind::{Binder, Instance};
use thing_core::input::{InputEvent, Modifiers, PointerButton, WheelUnit};
use thing_core::layout::{LayoutFrame, Metrics, Rect, layout};
use thing_core::port::Ledger;
use thing_core::render::{Placed, RenderInput, ScrollOffsets, Session, render};
use thing_core::resolve::{Limits, resolve};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, FrameOutput, Ports};
use thing_testkit::build::*;
use thing_testkit::fixture::Fixture;
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;
use thing_testkit::state::{self, Item, Settings};

/// Pixels at two scales, and Cells: the modes the pointer must agree with the laid geometry in.
const MODES: [(Metrics, f32); 3] = [(Metrics::Pixels, 1.0), (Metrics::Pixels, 1.5), (Metrics::Cells, 1.0)];

fn viewport(metrics: Metrics) -> (f32, f32) {
    match metrics {
        Metrics::Pixels => (400.0, 320.0),
        Metrics::Cells => (50.0, 20.0),
    }
}

fn measure(metrics: Metrics) -> FixedMeasure {
    match metrics {
        Metrics::Pixels => FixedMeasure::pixels(),
        Metrics::Cells => FixedMeasure::cells(),
    }
}

fn row_id(item: &str, node: &str) -> NodeId {
    NodeId::new(format!("{}{node}", Instance::scope_prefix("rows", item, false)))
}

fn feed() -> MemState {
    let mut state = MemState::new();
    for n in 0..20 {
        let id = format!("item-{n:04}");
        state.put_state(&ProviderId::new(FEED), &id, &Item { id: id.clone(), title: id.clone() });
    }
    state
}

fn mods() -> Modifiers {
    Modifiers::default()
}

fn down(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerDown { at, button: PointerButton::Primary, modifiers: mods() }
}

fn up(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerUp { at, button: PointerButton::Primary, modifiers: mods() }
}

fn wheel(at: (f32, f32), delta: (f32, f32), unit: WheelUnit) -> InputEvent {
    InputEvent::Wheel { at, delta, unit, modifiers: mods() }
}

/// The top-left cell (or, in Pixels, the half-pixel) of a rect: a point that is inside it in every mode.
fn inside(rect: Rect) -> (f32, f32) {
    (rect.x + 0.5, rect.y + 0.5)
}

fn commands_of(invocations: &[CommandInvocation]) -> Vec<&str> {
    invocations.iter().map(|invocation| invocation.command.as_str()).collect()
}

/// What render placed for `document` at rest: where the host will click, from the public stages.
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

// ----- through Core::frame -----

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

#[test]
fn core_frame_routes_a_click_to_the_one_activation_primitive() {
    for mode in MODES {
        let document = modal_surface();
        let rig = placement(MemState::new(), &document, mode);
        let mut host = Host::new(MemState::new(), &document, mode);
        let output = host.frame(vec![down(inside(rig.rect("confirm"))), up(inside(rig.rect("confirm")))]);
        assert_eq!(commands_of(&output.outbound), ["confirm"], "{mode:?}");
        assert_eq!(output.outbound[0].source.as_str(), "confirm");
        // The next frame mints nothing more, and draws the pressed button busy (disabled).
        let next = host.frame(vec![]);
        assert!(next.outbound.is_empty());
        let disabled = Theme::std().colors["thing.control.disabled"].clone();
        assert!(next.ir.ops.iter().any(|c| matches!(c, thing_core::render::RenderOp::FillRect { fill: thing_core::render::FillPaint::Solid(color), .. } if *color == disabled)), "{mode:?}");
    }
}

#[test]
fn events_in_one_frame_act_on_the_frame_the_user_saw_and_the_next_frame_draws_their_result() {
    for mode in MODES {
        let document = rows_surface();
        let rig = placement(feed(), &document, mode);
        let (r0, r1) = (rig.rect(row_id("item-0000", "row").as_str()), rig.rect(row_id("item-0001", "row").as_str()));
        let step = r1.y - r0.y;
        let mut host = Host::new(feed(), &document, mode);
        let pane = inside(rig.rect("pane"));
        // One frame: the wheel scrolls a row, then the click lands where row 0 was drawn when the frame began.
        let first = host.frame(vec![wheel(pane, (0.0, step), WheelUnit::Units), down(inside(r0)), up(inside(r0))]);
        assert_eq!(first.outbound[0].items, vec!["item-0000".to_string()], "{mode:?}: the click is judged against the kept frame");
        // The wheel did take effect: the same click one frame later reaches row 1.
        let second = host.frame(vec![down(inside(r0)), up(inside(r0))]);
        assert_eq!(second.outbound[0].items, vec!["item-0001".to_string()], "{mode:?}");
        // And the scrolled frame was drawn differently from the unscrolled one.
        assert_ne!(first.ir, second.ir, "{mode:?}");
    }
}

#[test]
fn a_click_is_judged_against_the_values_the_user_saw_not_the_ones_the_provider_wrote_in_the_same_frame() {
    for mode in MODES {
        let fixture = Fixture::F04Form;
        let mut state = MemState::from_fixture(fixture);
        state::script(fixture, &mut state);
        let document = fixture.load().surfaces.remove(0);
        let mut seen = MemState::from_fixture(fixture);
        state::script(fixture, &mut seen);
        let toggle = inside(placement(seen, &document, mode).rect("enabled"));
        let mut host = Host::new(state, &document, mode);
        // The user saw `enabled` checked. In the frame they click it the provider writes it unchecked.
        host.state.put_state(&ProviderId::new("provider.settings"), "current", &Settings { enabled: false, volume: 40.0, theme: "dark".into() });
        let output = host.frame(vec![down(toggle), up(toggle)]);
        assert_eq!(output.outbound.len(), 1, "{mode:?}");
        assert_eq!(output.outbound[0].captured[0].value, InputValue::Bool(BoolValue { value: false }), "{mode:?}: they unchecked what they saw checked");
    }
}

#[test]
fn a_surface_left_mid_press_drops_the_press_and_a_stray_up_does_nothing() {
    let (one, mut two) = (controls_surface(), controls_surface());
    two.label = seg("other");
    let mode = MODES[0];
    let rig = placement(MemState::new(), &one, mode);
    let mut state = MemState::new();
    state.put(&one.provider_id, &one);
    state.put(&two.provider_id, &two);
    let mut host = Host::new(state, &one, mode);
    let track = rig.rect("level");
    host.frame(vec![down((track.x + 0.5 * track.w, track.y + 0.5))]);
    host.core.show(two.provider_id.clone(), RecordKey::new(two.record_key()));
    host.frame(vec![]);
    let output = host.frame(vec![up((track.x + 0.5 * track.w, track.y + 0.5))]);
    assert!(output.outbound.is_empty());
}
