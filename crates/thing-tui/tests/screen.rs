//! Screen goldens: every fixture, unedited, through resolve, bind, layout and render in Cells,
//! painted onto a 100x37 screen. A Px length of a fixture is a Px length in Cells too: it converts
//! at the cell metric (ruling cells-px-metric). The composition is test-only: the shipped crate
//! composes nothing.
//! `THING_BLESS=1` rewrites the goldens through the testkit's one door.

mod common;

use std::path::PathBuf;

use common::well_formed;
use thing_contract::{RecordKey, SurfaceDocument};
use thing_core::bind::Binder;
use thing_core::diagnostic::Code;
use thing_core::input::{InputEvent, Key, Modifiers};
use thing_core::layout::{LayoutFrame, Metrics, layout};
use thing_core::port::Ledger;
use thing_core::render::{RenderInput, ScrollOffsets, Session, render};
use thing_core::resolve::{Limits, resolve};
use thing_core::text::CellMeasure;
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_testkit::fixture::Fixture;
use thing_testkit::golden;
use thing_testkit::ids::SeqIds;
use thing_testkit::mem_state::MemState;
use thing_testkit::state;
use thing_tui::{Painted, Screen, paint};

const COLS: usize = 100;
const ROWS: usize = 37;

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens")
}

fn screen_of(state: &mut MemState, document: &SurfaceDocument) -> Result<(Screen, Painted), Code> {
    let limits = Limits::default();
    let resolution = resolve(document, state, &limits);
    let Some(tree) = resolution.tree else {
        return Err(resolution.diagnostics.iter().find(|d| d.code.refuses_document()).map(|d| d.code).expect("a refusal"));
    };
    let mut binder = Binder::new(limits);
    binder.bind(tree, state, &mut Ledger::new());
    let tree = binder.tree(&document.record_key()).expect("bound").clone();
    let frame = LayoutFrame { viewport: (COLS as f32, ROWS as f32), scale: 1.0, metrics: Metrics::Cells };
    let laid = layout(&tree, &frame, &mut CellMeasure).unwrap();
    let scroll = ScrollOffsets::default();
    let theme = Theme::std();
    let input = RenderInput { scale: 1.0, metrics: Metrics::Cells, viewport: frame.viewport, scroll: &scroll, theme: &theme, session: Session::EMPTY };
    let rendered = render(&tree, &laid, &input, &mut CellMeasure);
    let mut screen = Screen::new(COLS, ROWS);
    let painted = paint(&rendered.commands, &mut screen);
    Ok((screen, painted))
}

fn stem(fixture: Fixture) -> String {
    fixture.file_name().trim_end_matches(".surface.cc").to_string()
}

fn golden_text(fixture: Fixture) -> String {
    let set = fixture.load();
    let mut state = MemState::from_fixture(fixture);
    state::script(fixture, &mut state);
    let mut out = String::new();
    for document in &set.surfaces {
        match screen_of(&mut state, document) {
            Ok((screen, painted)) => {
                well_formed(&screen);
                out += &format!("surface {} {COLS}x{ROWS}\n{}", document.record_key(), screen.dump());
                for (rect, kind, id) in &painted.embeds {
                    out += &format!("embed {} {} {} {} {kind:?} {id:?}\n", rect.x, rect.y, rect.w, rect.h);
                }
            }
            Err(code) => out += &format!("surface {} refused {code:?}\n", document.record_key()),
        }
    }
    out
}

#[test]
fn goldens() {
    // f11 is a chain of Boxes with no paint: its screen is blank in every mode, so a golden of it pins
    // nothing. Its nesting in Cells is a layout fact, asserted in thing-core tests/layout.rs.
    for fixture in Fixture::ALL.into_iter().filter(|fixture| !matches!(fixture, Fixture::F11Deep)) {
        golden::check(&golden_dir(), &format!("screen-{}-cells.txt", stem(fixture)), golden_text(fixture).as_bytes());
    }
}

/// The substitutes the table promises show up on the screens that carry them.
#[test]
fn image_and_embed_are_on_screen() {
    let glyphs = |fixture| golden_text(fixture).lines().take(ROWS + 1).collect::<String>();
    let f03 = glyphs(Fixture::F03InputTarget);
    assert!(f03.contains('\u{2591}') && f03.contains("The board"), "f03 draws its Image as a shaded block with its alt");
    assert!(golden_text(Fixture::F08EmbedViewport).contains("\nembed "), "f08 reports its Embed to the host");
}

#[test]
fn f04_chooser_screen_golden() {
    let fixture = Fixture::F04Form;
    let set = fixture.load();
    let mut state = MemState::from_fixture(fixture);
    state::script(fixture, &mut state);
    let document = &set.surfaces[0];
    state.put(&document.provider_id, document);

    let mut core = Core::new(Config::new(Metrics::Cells, "renderer.test"), Box::new(CellMeasure));
    core.show(document.provider_id.clone(), RecordKey::new(document.record_key()));
    let mut ids = SeqIds::new();
    core.frame(
        FrameInput { now: Timestamp(1), viewport: (COLS as f32, ROWS as f32), scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut ids },
    );

    let key = |k| InputEvent::Key { key: k, modifiers: Modifiers::default(), repeat: false };
    let out = core.frame(
        FrameInput {
            now: Timestamp(2),
            viewport: (COLS as f32, ROWS as f32),
            scale: 1.0,
            events: vec![key(Key::Tab), key(Key::Tab), key(Key::Tab), key(Key::Enter)],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);

    let mut screen = Screen::new(COLS, ROWS);
    let _painted = paint(&out.commands, &mut screen);
    well_formed(&screen);
    let text = format!("surface {} {COLS}x{ROWS}\n{}", document.record_key(), screen.dump());
    golden::check(&golden_dir(), "screen-f04-form-chooser-cells.txt", text.as_bytes());
}
