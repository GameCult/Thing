//! The reference host: one fixture surface drawn live in the terminal.
//!
//!     cargo run -p thing-tui --example fixture -- f01-swarm-dashboard
//!
//! Quit with Ctrl+Q, or Ctrl+C when nothing is selected to copy. The loop is the host's, and so is the clock: the host reads the time,
//! the terminal size and the terminal's events, lends core its state port and ids, and draws what
//! core hands back through `paint`, `diff` and `Terminal`. Core awaits nothing and reads no clock.
//! Core routes the pointer and keyboard: a click or key on a Button mints its command, a wheel or
//! key scrolls, a drag or key on a Slider writes its draft, Tab moves focus. A resize is read as the next frame's viewport.

use std::io;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crossterm::event;
use thing_contract::RecordKey;
use thing_core::input::{InputEvent, Key};
use thing_core::layout::Metrics;
use thing_core::text::CellMeasure;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_testkit::fixture::Fixture;
use thing_testkit::ids::SeqIds;
use thing_testkit::mem_state::MemState;
use thing_testkit::state;
use thing_tui::{Screen, Terminal, diff, paint, translate};

fn stem(fixture: Fixture) -> String {
    fixture.file_name().trim_end_matches(".surface.cc").to_string()
}

fn now() -> Timestamp {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    Timestamp(i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
}

/// The host's unconditional key for leaving; core has no notion of quitting.
fn quits(events: &[InputEvent]) -> bool {
    events
        .iter()
        .any(|event| matches!(event, InputEvent::Key { key: Key::Char('q' | 'Q'), modifiers, .. } if modifiers.ctrl && !modifiers.alt))
}

fn ctrl_c(events: &[InputEvent]) -> bool {
    events.iter().any(|event| {
        matches!(event, InputEvent::Key { key: Key::Char('c' | 'C'), modifiers, .. } if modifiers.ctrl && !modifiers.alt && !modifiers.shift)
    })
}

fn main() -> io::Result<()> {
    let name = std::env::args().nth(1).unwrap_or_else(|| "f01-swarm-dashboard".to_string());
    let Some(fixture) = Fixture::ALL.into_iter().find(|fixture| stem(*fixture) == name) else {
        let known: Vec<String> = Fixture::ALL.into_iter().map(stem).collect();
        eprintln!("unknown fixture {name:?}; one of: {}", known.join(", "));
        std::process::exit(2);
    };
    let set = fixture.load();
    let Some(surface) = set.surfaces.first() else {
        eprintln!("{name} holds no surface");
        std::process::exit(2);
    };
    let mut mem = MemState::from_fixture(fixture);
    state::script(fixture, &mut mem);
    let mut ids = SeqIds::new();

    let mut core = Core::new(Config::new(Metrics::Cells, "renderer.tui"), Box::new(CellMeasure));
    core.show(surface.provider_id.clone(), RecordKey::new(surface.record_key()));

    let mut terminal = Terminal::stdout()?;
    let mut prev = Screen::new(0, 0);
    let mut events: Vec<InputEvent> = Vec::new();
    let mut next_wake: Option<Timestamp> = None;
    let mut first = true;
    loop {
        if !first {
            // Sleep until the next terminal event or core's wake time, whichever is first.
            let timeout = next_wake.map(|at| Duration::from_millis(u64::try_from((at.0 - now().0).max(0)).unwrap_or(0)));
            let mut ready = match timeout {
                Some(timeout) => event::poll(timeout)?,
                None => true,
            };
            while ready {
                events.extend(translate(&event::read()?));
                ready = event::poll(Duration::ZERO)?;
            }
            if quits(&events) {
                return Ok(());
            }
        }
        first = false;

        let frame_events = std::mem::take(&mut events);
        let has_ctrl_c = ctrl_c(&frame_events);
        let (cols, rows) = crossterm::terminal::size()?;
        let output = core.frame(
            FrameInput { now: now(), viewport: (f32::from(cols), f32::from(rows)), scale: 1.0, events: frame_events },
            Ports { state: &mut mem, ids: &mut ids },
        );
        if let Some(text) = &output.clipboard {
            terminal.copy(text)?;
        } else if has_ctrl_c {
            return Ok(());
        }
        let mut next = Screen::new(usize::from(cols), usize::from(rows));
        paint(&output.commands, &mut next);
        terminal.draw(&diff(&prev, &next))?;
        let cursor = output.ime.and_then(|ime| {
            let (x, y) = (ime.caret.x, ime.caret.y);
            if x.is_finite() && y.is_finite() && x >= 0.0 && y >= 0.0 && x < f32::from(cols) && y < f32::from(rows) {
                Some((x as u16, y as u16))
            } else {
                None
            }
        });
        terminal.set_cursor(cursor)?;
        prev = next;
        next_wake = output.next_wake;
    }
}
