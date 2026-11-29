//! The live path with the writer replaced: f01 through `Core::frame`, `paint` and `diff`, the same
//! three calls the reference host makes each frame. The screen it reaches is cut 8a's golden.

use std::path::PathBuf;

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use thing_contract::RecordKey;
use thing_core::input::InputEvent;
use thing_core::layout::Metrics;
use thing_core::text::CellMeasure;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_testkit::fixture::Fixture;
use thing_testkit::golden;
use thing_testkit::ids::SeqIds;
use thing_testkit::mem_state::MemState;
use thing_testkit::state;
use thing_tui::{Op, Screen, diff, paint, translate};

struct Host {
    core: Core,
    state: MemState,
    ids: SeqIds,
    shown: Screen,
    key: String,
}

impl Host {
    fn new(fixture: Fixture) -> Self {
        let set = fixture.load();
        let surface = &set.surfaces[0];
        let mut state = MemState::from_fixture(fixture);
        state::script(fixture, &mut state);
        let mut core = Core::new(Config::new(Metrics::Cells, "renderer.tui"), Box::new(CellMeasure));
        let key = surface.record_key();
        core.show(surface.provider_id.clone(), RecordKey::new(key.clone()));
        Self { core, state, ids: SeqIds::new(), shown: Screen::new(0, 0), key }
    }

    /// One frame as the host runs it: the ops that take the terminal from what it shows to the frame.
    fn frame(&mut self, now: i64, size: (usize, usize), events: Vec<InputEvent>) -> Vec<Op> {
        let output = self.core.frame(
            FrameInput { now: Timestamp(now), viewport: (size.0 as f32, size.1 as f32), scale: 1.0, events },
            Ports { state: &mut self.state, ids: &mut self.ids },
        );
        let mut next = Screen::new(size.0, size.1);
        paint(&output.commands, &mut next);
        let ops = diff(&self.shown, &next);
        self.shown = next;
        ops
    }

    fn text(&self) -> String {
        format!("surface {} {}x{}\n{}", self.key, self.shown.cols, self.shown.rows, self.shown.dump())
    }
}

fn goldens() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens")
}

#[test]
fn f01_through_the_frame_is_cut_8as_screen_golden() {
    let mut host = Host::new(Fixture::F01SwarmDashboard);
    let ops = host.frame(1_000, (100, 37), Vec::new());
    assert!(!ops.is_empty(), "the first frame paints");
    let golden = golden::read(&goldens(), "screen-f01-swarm-dashboard-cells.txt");
    assert_eq!(host.text().as_bytes(), golden.as_slice());
}

#[test]
fn a_second_frame_with_nothing_new_draws_nothing() {
    let mut host = Host::new(Fixture::F01SwarmDashboard);
    host.frame(1_000, (100, 37), Vec::new());
    assert_eq!(host.frame(1_016, (100, 37), Vec::new()), Vec::new());
}

/// The size read at a frame is that frame's viewport: after a resize the screen is the one a host
/// that started at the new size draws, and the diff repaints rather than patches.
#[test]
fn a_resize_is_the_next_frames_viewport() {
    let mut host = Host::new(Fixture::F01SwarmDashboard);
    host.frame(1_000, (100, 37), Vec::new());
    let ops = host.frame(1_016, (80, 24), Vec::new());
    assert_eq!((host.shown.cols, host.shown.rows), (80, 24));
    assert!(!ops.is_empty());

    let mut fresh = Host::new(Fixture::F01SwarmDashboard);
    fresh.frame(1_000, (80, 24), Vec::new());
    assert_eq!(host.text(), fresh.text());

    // And back: the viewport is read each frame, never kept from the last.
    host.frame(1_032, (100, 37), Vec::new());
    let golden = golden::read(&goldens(), "screen-f01-swarm-dashboard-cells.txt");
    assert_eq!(host.text().as_bytes(), golden.as_slice());
}

/// What it can observe today: a frame handed translated key events draws the screen it draws without
/// them, because `Core::frame` routes no keys yet (the focus cut's). The order translate gives is
/// pinned in tests/input.rs; the pointer's effect is core's tests/input.rs.
#[test]
fn a_frame_carrying_key_events_draws_the_same_screen_while_core_routes_no_keys() {
    let burst = [
        Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
        Event::Resize(100, 37),
        Event::Key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE)),
    ];
    let events: Vec<InputEvent> = burst.iter().flat_map(translate).collect();
    let mut host = Host::new(Fixture::F01SwarmDashboard);
    host.frame(1_000, (100, 37), events);
    let golden = golden::read(&goldens(), "screen-f01-swarm-dashboard-cells.txt");
    assert_eq!(host.text().as_bytes(), golden.as_slice());
}
