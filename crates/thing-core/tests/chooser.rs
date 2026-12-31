//! Select chooser through `Core::frame` in Pixels (at 1.0 and 1.5) and Cells:
//! pointer open/choose, keyboard navigation and reveal, light dismiss and wheel containment,
//! disabled/busy/confirming/option refusals, surface/owner/focus close, and multi-mode rendering.

mod support;

use support::*;
use thing_contract::*;
use thing_core::bind::Binder;
use thing_core::command::{Activation, ActivationKind};
use thing_core::diagnostic::Code;
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton, WheelUnit};
use thing_core::layout::{LayoutFrame, Metrics, Rect, layout};
use thing_core::port::Ledger;
use thing_core::render::{FillPaint, Placed, RenderInput, RenderOp, ScrollOffsets, Session, TextRunRef, balanced, render};
use thing_core::resolve::{Limits, resolve};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, FrameOutput, Ports};
use thing_testkit::build::*;
use thing_testkit::fixture::Fixture;
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;
use thing_testkit::state;

const MODES: [(Metrics, f32); 3] = [(Metrics::Pixels, 1.0), (Metrics::Pixels, 1.5), (Metrics::Cells, 1.0)];

fn viewport(metrics: Metrics) -> (f32, f32) {
    match metrics {
        Metrics::Pixels => (800.0, 600.0),
        Metrics::Cells => (100.0, 37.0),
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

fn alt_down() -> InputEvent {
    InputEvent::Key { key: Key::Down, modifiers: Modifiers { alt: true, ..mods() }, repeat: false }
}

fn tab(shift: bool) -> InputEvent {
    InputEvent::Key { key: Key::Tab, modifiers: Modifiers { shift, ..mods() }, repeat: false }
}

fn down(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerDown { at, button: PointerButton::Primary, modifiers: mods() }
}

fn up(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerUp { at, button: PointerButton::Primary, modifiers: mods() }
}

fn wheel(at: (f32, f32), delta: (f32, f32)) -> InputEvent {
    InputEvent::Wheel { at, delta, unit: WheelUnit::Lines, modifiers: mods() }
}

fn inside(rect: Rect) -> (f32, f32) {
    (rect.x + 0.5, rect.y + 0.5)
}

fn placement(mut state: MemState, document: &SurfaceDocument, (metrics, scale): (Metrics, f32)) -> Vec<Placed> {
    state.put(&document.provider_id, document);
    let limits = Limits::default();
    let resolved = resolve(document, &state, &limits).tree.expect("resolves");
    let mut binder = Binder::new(limits);
    binder.bind(resolved, &mut state, &mut Ledger::new());
    let tree = binder.tree(&document.record_key()).expect("bound");
    let vp = viewport(metrics);
    let laid = layout(tree, &LayoutFrame { viewport: vp, scale, metrics }, &mut measure(metrics)).expect("lays out");
    let theme = Theme::std();
    let input = RenderInput { scale, metrics, viewport: vp, scroll: &ScrollOffsets::default(), theme: &theme, session: Session::EMPTY };
    render(tree, &laid, &input, &mut measure(metrics)).placed
}

fn placed_rect(placed: &[Placed], id: &str) -> Rect {
    placed.iter().find(|p| p.id.as_str() == id).unwrap_or_else(|| panic!("no node {id}")).rect
}

struct Host {
    core: Core,
    state: MemState,
    ids: SeqIds,
    mode: (Metrics, f32),
    vp: (f32, f32),
    now: i64,
}

impl Host {
    fn new(mut state: MemState, document: &SurfaceDocument, mode: (Metrics, f32)) -> Self {
        state.put(&document.provider_id, document);
        let mut core = Core::new(Config::new(mode.0, "renderer.test"), Box::new(measure(mode.0)));
        core.show(document.provider_id.clone(), RecordKey::new(document.record_key()));
        let mut host = Self { core, state, ids: SeqIds::new(), mode, vp: viewport(mode.0), now: 0 };
        host.frame(vec![]);
        host
    }

    fn frame(&mut self, events: Vec<InputEvent>) -> FrameOutput {
        self.now += 1;
        let input = FrameInput { now: Timestamp(self.now), viewport: self.vp, scale: self.mode.1, events };
        self.core.frame(input, Ports { state: &mut self.state, ids: &mut self.ids })
    }

    fn click(&mut self, at: (f32, f32)) -> FrameOutput {
        self.frame(vec![down(at), up(at)])
    }
}

fn drawn_texts(output: &FrameOutput) -> Vec<(f32, f32, String)> {
    output
        .ir
        .ops
        .iter()
        .filter_map(|cmd| match cmd {
            RenderOp::Text { origin, run: TextRunRef::Glyphs { glyphs, .. }, .. } => {
                let s: String = output
                    .ir
                    .glyphs(*glyphs)
                    .unwrap()
                    .iter()
                    .filter_map(|g| char::from_u32(g.id))
                    .collect();
                Some((origin.0, origin.1, s))
            }
            RenderOp::Text { origin, run: TextRunRef::Cells { text, .. }, .. } => {
                Some((origin.0, origin.1, output.ir.cell_text(*text).unwrap().as_str().to_string()))
            }
            _ => None,
        })
        .collect()
}

fn selection_rects(output: &FrameOutput) -> Vec<Rect> {
    let color = Theme::std().color("thing.selection").unwrap();
    output
        .ir
        .ops
        .iter()
        .filter_map(|cmd| match cmd {
            RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == color => Some(*rect),
            _ => None,
        })
        .collect()
}

fn surface_fills(output: &FrameOutput) -> Vec<Rect> {
    let color = Theme::std().color("thing.surface").unwrap();
    output
        .ir
        .ops
        .iter()
        .filter_map(|cmd| match cmd {
            RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == color => Some(*rect),
            _ => None,
        })
        .collect()
}

fn select_node(id: &str, options: Vec<(&str, &str)>, cmd: &str) -> Node {
    Node::Select(SelectNode {
        common: common(id),
        options: OptionList::Literal(LiteralOptions {
            options: options
                .into_iter()
                .map(|(value, label)| SelectOption { value: value.into(), label: label.into() })
                .collect(),
        }),
        value: record_bind(path(&["Choice"]), None),
        on_change: command(cmd),
    })
}

fn f04_options() -> Vec<SelectOption> {
    let doc = Fixture::F04Form.load().surfaces.remove(0);
    let Node::Box(root) = doc.root else { panic!("box root") };
    root.children
        .into_iter()
        .find_map(|n| match n {
            Node::Select(s) => match s.options {
                OptionList::Literal(lit) => Some(lit.options),
                _ => None,
            },
            _ => None,
        })
        .expect("f04 select options")
}

// ----- 1. Open and choose by pointer ------------------------------------------------------

#[test]
fn open_and_choose_by_pointer_on_f04() {
    let options = f04_options();
    assert!(options.len() >= 2);
    for mode in MODES {
        let fixture = Fixture::F04Form;
        let mut state = MemState::from_fixture(fixture);
        state::script(fixture, &mut state);
        let mut seen = MemState::from_fixture(fixture);
        state::script(fixture, &mut seen);
        let doc = fixture.load().surfaces.remove(0);
        let select_rect = placed_rect(&placement(seen, &doc, mode), "theme");

        let mut host = Host::new(state, &doc, mode);
        // Closed initially: no selection fill or surface popup.
        let closed = host.frame(vec![]);
        assert!(selection_rects(&closed).is_empty(), "{mode:?}");
        assert!(surface_fills(&closed).is_empty(), "{mode:?}");

        // Press-release on Select opens its chooser over the Select.
        let opened = host.click(inside(select_rect));
        assert!(opened.diagnostics.is_empty(), "{mode:?}: {:?}", opened.diagnostics);
        assert!(opened.outbound.is_empty(), "{mode:?}");
        assert!(balanced(&opened.ir), "{mode:?}");
        assert_eq!(surface_fills(&opened).len(), 1, "{mode:?}: popup list surface");
        let list_rect = surface_fills(&opened)[0];
        assert!((list_rect.x - select_rect.x).abs() < 1e-3 && (list_rect.y - select_rect.y).abs() < 1e-3, "{mode:?}: list opens over Select");
        assert!((list_rect.w - select_rect.w).abs() < 1e-3, "{mode:?}: list matches Select width");

        // All option labels are rendered; the current value ("dark" -> "Dark") has trailing " *" and highlight fill.
        let sel = selection_rects(&opened);
        assert_eq!(sel.len(), 1, "{mode:?}");
        let texts = drawn_texts(&opened);
        assert!(texts.iter().any(|(_, _, t)| t == "Dark *"), "{mode:?}: {texts:?}");
        for opt in &options {
            if opt.value != "dark" {
                assert!(texts.iter().any(|(_, _, t)| t == &opt.label), "{mode:?}: missing {} in {texts:?}", opt.label);
            }
        }

        // Choose a different option by press-release on its row.
        let target_opt = options.iter().find(|o| o.value != "dark").unwrap();
        let row_pos = texts
            .iter()
            .rev()
            .find(|(_, _, t)| t == &target_opt.label)
            .map(|(x, y, _)| (*x + 0.5, *y + 0.5))
            .expect("target row text");
        let chosen = host.click(row_pos);
        assert!(chosen.diagnostics.is_empty(), "{mode:?}: {:?}", chosen.diagnostics);
        assert_eq!(chosen.outbound.len(), 1, "{mode:?}");
        assert!(
            chosen.outbound[0]
                .captured
                .iter()
                .any(|c| c.node == nid("theme") && c.value == InputValue::Choice(ChoiceValue { value: target_opt.value.clone() })),
            "{mode:?}: {:?}",
            chosen.outbound[0].captured
        );
        assert!(surface_fills(&chosen).is_empty(), "{mode:?}: chooser closes after choice");
        assert!(selection_rects(&chosen).is_empty(), "{mode:?}");

        // Closed Select now shows the new label through the draft.
        let after_texts = drawn_texts(&chosen);
        assert!(after_texts.iter().any(|(_, _, t)| t == &target_opt.label), "{mode:?}: {after_texts:?}");
    }
}

#[test]
fn opening_another_select_replaces_any_prior_session_and_drag_off_row_does_not_choose() {
    let doc = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![
                select_node("s1", vec![("a", "Alpha"), ("b", "Beta")], "pick"),
                select_node("s2", vec![("x", "Xray"), ("y", "Yankee")], "pick"),
            ],
        ),
        vec![decl("pick", &["s1"])],
    );
    let mode = MODES[0];
    let placed = placement(MemState::new(), &doc, mode);
    let r1 = placed_rect(&placed, "s1");
    let mut host = Host::new(MemState::new(), &doc, mode);

    // Open s1.
    let out1 = host.click(inside(r1));
    let t1 = drawn_texts(&out1);
    assert!(t1.iter().any(|(_, _, t)| t == "Alpha"), "{t1:?}");

    // Down on row 1 ("Beta"), drag/release outside onto row 0 ("Alpha"): must not choose or close.
    let beta = t1.iter().rev().find(|(_, _, t)| t == "Beta").map(|(x, y, _)| (*x + 0.5, *y + 0.5)).unwrap();
    let alpha = t1.iter().rev().find(|(_, _, t)| t == "Alpha").map(|(x, y, _)| (*x + 0.5, *y + 0.5)).unwrap();
    let drag_out = host.frame(vec![down(beta), up(alpha)]);
    assert!(drag_out.outbound.is_empty());
    assert_eq!(surface_fills(&drag_out).len(), 1, "still open");

    // Down moved highlight to row 1 ("Beta").
    let sel_y = selection_rects(&drag_out)[0].y;
    assert!((sel_y - beta.1).abs() < 4.0, "highlight moved to Beta on down");

    // Escape closes s1, Tab moves to s2, Enter opens s2.
    host.frame(vec![key(Key::Escape), tab(false), key(Key::Enter)]);
    let out2 = host.frame(vec![]);
    let t2 = drawn_texts(&out2);
    assert!(t2.iter().any(|(_, _, t)| t == "Xray"));
    assert!(!t2.iter().any(|(_, _, t)| t == "Alpha"));
}

// ----- 2. Keys: open, highlight move, reveal, choose, Escape/Tab, key scope ---------------

#[test]
fn keys_open_move_highlight_choose_and_close_without_activating() {
    let doc = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![
                select_node("pick", vec![("a", "Alpha"), ("b", "Beta"), ("c", "Gamma")], "choose"),
                button("next", "other", 160.0, 32.0),
            ],
        ),
        vec![decl("choose", &["pick"]), decl("other", &[])],
    );
    for mode in MODES {
        for open_key in [key(Key::Enter), key(Key::Char(' ')), key(Key::Down), alt_down()] {
            let mut host = Host::new(MemState::new(), &doc, mode);
            // Focus "pick".
            host.frame(vec![tab(false)]);
            // Non-trigger keys, repeat, and disallowed modifier combos must not open.
            for bad in [
                key_repeat(Key::Enter),
                key(Key::Left),
                key(Key::Up),
                key(Key::Char('a')),
                InputEvent::Key { key: Key::Enter, modifiers: Modifiers { alt: true, ..mods() }, repeat: false },
                InputEvent::Key { key: Key::Up, modifiers: Modifiers { alt: true, ..mods() }, repeat: false },
                InputEvent::Key { key: Key::Down, modifiers: Modifiers { alt: true, shift: true, ..mods() }, repeat: false },
                InputEvent::Key { key: Key::Down, modifiers: Modifiers { alt: true, ctrl: true, ..mods() }, repeat: false },
                InputEvent::Key { key: Key::Down, modifiers: Modifiers { alt: true, meta: true, ..mods() }, repeat: false },
            ] {
                let rep = host.frame(vec![bad.clone()]);
                assert!(surface_fills(&rep).is_empty(), "{mode:?} {bad:?}");
            }

            // Open with each trigger key.
            let opened = host.frame(vec![open_key.clone()]);
            assert_eq!(surface_fills(&opened).len(), 1, "{mode:?} {open_key:?}");
            assert!(opened.outbound.is_empty(), "{mode:?}");
            // Alt+Down while already open stays inside chooser scope and leaves it open.
            let alt_open = host.frame(vec![alt_down()]);
            assert_eq!(surface_fills(&alt_open).len(), 1, "{mode:?}");
            assert!(alt_open.outbound.is_empty(), "{mode:?}");

            // Escape closes without choosing.
            let esc = host.frame(vec![key(Key::Escape)]);
            assert!(surface_fills(&esc).is_empty(), "{mode:?}");
            assert!(esc.outbound.is_empty(), "{mode:?}");

            // Re-open, move End, Home, Down, Down, Up -> Space chooses "Beta".
            host.frame(vec![open_key.clone()]);
            let moved_end = host.frame(vec![key(Key::End)]);
            let end_sel = selection_rects(&moved_end)[0];
            let moved_home = host.frame(vec![key(Key::Home)]);
            let home_sel = selection_rects(&moved_home)[0];
            assert!(end_sel.y > home_sel.y, "{mode:?}: End moves below Home");

            host.frame(vec![key(Key::Down), key(Key::Down), key(Key::Up)]);
            // Repeat Enter must not choose.
            let rep_choose = host.frame(vec![key_repeat(Key::Enter)]);
            assert_eq!(surface_fills(&rep_choose).len(), 1, "{mode:?}: repeat Enter does not choose");
            assert!(rep_choose.outbound.is_empty(), "{mode:?}");

            let chosen = host.frame(vec![key(Key::Char(' '))]);
            assert_eq!(chosen.outbound.len(), 1, "{mode:?}");
            assert_eq!(chosen.outbound[0].captured[0].value, InputValue::Choice(ChoiceValue { value: "b".into() }), "{mode:?}");
            assert!(surface_fills(&chosen).is_empty(), "{mode:?}");

            // Re-open, highlight Gamma, then Tab closes without choosing and traverses to "next".
            host.frame(vec![open_key]);
            host.frame(vec![key(Key::End)]);
            let tabbed = host.frame(vec![tab(false)]);
            assert!(surface_fills(&tabbed).is_empty(), "{mode:?}");
            assert!(tabbed.outbound.is_empty(), "{mode:?}");
            // Pressing Enter now activates "next" (proving focus moved to "next").
            let next_act = host.frame(vec![key(Key::Enter)]);
            assert_eq!(next_act.outbound[0].command, CommandId::new("other"), "{mode:?}");
        }
    }
}

#[test]
fn scrollable_chooser_reveals_highlight_on_keys_and_alt_down_does_not_leak() {
    // 15 options in a small viewport so the chooser overflows and scrolls.
    let opts: Vec<_> = (0..15).map(|i| (format!("v{i}"), format!("Opt {i:02}"))).collect();
    let opt_refs: Vec<_> = opts.iter().map(|(v, l)| (v.as_str(), l.as_str())).collect();
    let slider = Node::Slider(SliderNode {
        common: common("level"),
        min: 0.0,
        max: 100.0,
        step: 10.0,
        value: lit_number(0.0),
        commit: command("set"),
    });
    let doc = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![
                slider,
                select_node("pick", opt_refs, "choose"),
            ],
        ),
        vec![decl("set", &["level"]), decl("choose", &["pick"])],
    );
    for mode in MODES {
        let mut host = Host::new(MemState::new(), &doc, mode);
        host.vp = match mode.0 {
            Metrics::Pixels => (400.0, 120.0),
            Metrics::Cells => (40.0, 8.0),
        };
        host.frame(vec![]);

        // Focus slider "level": Alt+Down must NOT step the slider.
        let stepped = host.frame(vec![tab(false), alt_down()]);
        assert!(stepped.outbound.is_empty(), "{mode:?}: Alt+Down must not step slider");

        // Tab to "pick" and open chooser: list overflows viewport room so it has a scrollbar thumb.
        let thumb_color = Theme::std().color("thing.scrollbar.thumb").unwrap();
        let opened = host.frame(vec![tab(false), key(Key::Enter)]);
        assert!(opened.ir.ops.iter().any(|c| matches!(c, RenderOp::FillRect { fill: FillPaint::Solid(color), .. } if *color == thumb_color)), "{mode:?}: chooser scrolls");

        // End jumps to Opt 14 and reveals it into the visible list rect.
        let at_end = host.frame(vec![key(Key::End)]);
        let list_rect = surface_fills(&at_end)[0];
        let texts_end = drawn_texts(&at_end);
        let opt14 = texts_end.iter().find(|(_, _, t)| t == "Opt 14").expect("Opt 14 drawn");
        assert!(opt14.1 >= list_rect.y && opt14.1 < list_rect.y + list_rect.h, "{mode:?}: Opt 14 revealed in {list_rect:?}: {opt14:?}");

        // PageUp moves back by one visible page (> 1 row) and keeps highlight inside list_rect.
        let page_up = host.frame(vec![key(Key::PageUp)]);
        let sel_after_pgup = selection_rects(&page_up)[0];
        assert!(sel_after_pgup.y >= list_rect.y && sel_after_pgup.y + sel_after_pgup.h <= list_rect.y + list_rect.h, "{mode:?}");
        let pgup_chosen = host.frame(vec![key(Key::Enter)]);
        let InputValue::Choice(ChoiceValue { value: pgup_val }) = &pgup_chosen.outbound[0].captured[0].value else {
            panic!("expected choice");
        };
        let pgup_idx: usize = pgup_val.strip_prefix('v').unwrap().parse().unwrap();
        let expected_page = match mode.0 {
            Metrics::Pixels => 6,
            Metrics::Cells => 5,
        };
        assert_eq!(pgup_idx, 14 - expected_page, "{mode:?}: PageUp from 14 by {expected_page}");

        // Complete the invocation (keeping draft) so "pick" is idle again; reopening immediately
        // reveals the pre-selected row (which is past the first page when scroll starts at 0).
        let res = CommandResult::completed(&pgup_chosen.outbound[0], seq(1), None, false, None);
        host.state.put(&ProviderId::new(PROVIDER), &res);
        host.frame(vec![]);
        let reopened = host.frame(vec![key(Key::Enter)]);
        assert_eq!(surface_fills(&reopened).len(), 1, "{mode:?}: reopened after completion");
        let expected_label = format!("Opt {pgup_idx:02} *");
        let pre_row = drawn_texts(&reopened).into_iter().find(|(_, _, t)| t == &expected_label).expect("pre-selected revealed");
        assert!(pre_row.1 >= list_rect.y && pre_row.1 < list_rect.y + list_rect.h, "{mode:?}: {pre_row:?}");

        host.frame(vec![key(Key::Home), key(Key::Down), key(Key::PageDown)]);
        let pgdn_chosen = host.frame(vec![key(Key::Enter)]);
        let expected_pgdn = format!("v{}", 1 + expected_page);
        assert_eq!(pgdn_chosen.outbound[0].captured[0].value, InputValue::Choice(ChoiceValue { value: expected_pgdn }), "{mode:?}");
    }
}

#[test]
fn overflow_boundary_in_pixels_and_cells_respects_room_below() {
    let make_doc = |count: usize, with_spacer: bool| {
        let opts: Vec<_> = (0..count).map(|i| (format!("v{i}"), format!("Opt {i}"))).collect();
        let opt_refs: Vec<_> = opts.iter().map(|(v, l)| (v.as_str(), l.as_str())).collect();
        let mut children = Vec::new();
        if with_spacer {
            children.push(fixed("spacer", 160.0, 80.0));
        }
        children.push(select_node("pick", opt_refs, "choose"));
        surface(column("root", None, Overflow::Visible, children), vec![decl("choose", &["pick"])])
    };
    let has_clip = |out: &FrameOutput| out.ir.ops.iter().any(|c| matches!(c, RenderOp::ClipPush { .. }));
    let has_thumb = |out: &FrameOutput| {
        let thumb = Theme::std().color("thing.scrollbar.thumb").unwrap();
        out.ir.ops.iter().any(|c| matches!(c, RenderOp::FillRect { fill: FillPaint::Solid(color), .. } if *color == thumb))
    };

    // Pixels: viewport height 160, 80px spacer above pick => room_below = 80px.
    // 4 rows = 66px <= 80px (no scroll); 6 rows = 98px > 80px (scrolls; 160+80 would not).
    for (count, expect_scroll) in [(4, false), (6, true)] {
        let doc = make_doc(count, true);
        let mut host = Host::new(MemState::new(), &doc, MODES[0]);
        host.vp = (400.0, 160.0);
        host.frame(vec![]);
        let opened = host.frame(vec![tab(false), key(Key::Enter)]);
        assert_eq!(has_thumb(&opened), expect_scroll, "pixels count={count}");
        assert_eq!(has_clip(&opened), expect_scroll, "pixels clip count={count}");
    }

    // Cells: viewport height 5 cells (80px), pick at y=0 => room = 5 cells.
    // 3 rows + 2 border = 5 cells (exact fit, no clip/scroll); 4 rows + 2 border = 6 cells > 5 (scrolls).
    for (count, expect_scroll) in [(3, false), (4, true)] {
        let doc = make_doc(count, false);
        let mut host = Host::new(MemState::new(), &doc, MODES[2]);
        host.vp = (40.0, 5.0);
        host.frame(vec![]);
        let opened = host.frame(vec![tab(false), key(Key::Enter)]);
        assert_eq!(has_thumb(&opened), expect_scroll, "cells thumb count={count}");
        assert_eq!(has_clip(&opened), expect_scroll, "cells clip count={count}");
    }
}

// ----- 3. Light dismiss and wheel containment ---------------------------------------------

#[test]
fn light_dismiss_does_not_click_through_and_wheel_never_scrolls_page() {
    let opts: Vec<_> = (0..12).map(|i| (format!("v{i}"), format!("Row {i:02}"))).collect();
    let opt_refs: Vec<_> = opts.iter().map(|(v, l)| (v.as_str(), l.as_str())).collect();
    let doc = surface(
        column(
            "pane",
            Some((300.0, 140.0)),
            Overflow::Scroll,
            vec![
                select_node("pick", opt_refs, "choose"),
                button("below", "below", 160.0, 32.0),
                fixed("spacer", 160.0, 400.0),
            ],
        ),
        vec![decl("choose", &["pick"]), decl("below", &[])],
    );
    for mode in MODES {
        let placed = placement(MemState::new(), &doc, mode);
        let select_rect = placed_rect(&placed, "pick");
        let below_rect = placed_rect(&placed, "below");

        let mut host = Host::new(MemState::new(), &doc, mode);
        host.vp = match mode.0 {
            Metrics::Pixels => (400.0, 140.0),
            Metrics::Cells => (50.0, 9.0),
        };
        let baseline = host.frame(vec![]);
        let below_y_before = drawn_texts(&baseline).into_iter().find(|(_, _, t)| t == "below").map(|(_, y, _)| y);

        // Open chooser.
        let opened = host.click(inside(select_rect));
        let list_rect = surface_fills(&opened)[0];
        let opt0_before = drawn_texts(&opened).into_iter().find(|(_, _, t)| t == "Row 00").map(|(_, y, _)| y);

        // Wheel over the open chooser scrolls the list, never the page beneath.
        let wheeled = host.frame(vec![wheel(inside(list_rect), (0.0, 3.0))]);
        let opt0_after = drawn_texts(&wheeled).into_iter().find(|(_, _, t)| t == "Row 00").map(|(_, y, _)| y);
        assert_ne!(opt0_before, opt0_after, "{mode:?}: chooser list scrolled");
        let below_y_after = drawn_texts(&wheeled).into_iter().find(|(_, _, t)| t == "below").map(|(_, y, _)| y);
        assert_eq!(below_y_before, below_y_after, "{mode:?}: page beneath must not scroll");

        // Wheel outside the chooser while open also must not scroll the page beneath.
        let wheel_outside = host.frame(vec![wheel((below_rect.x + below_rect.w - 1.0, below_rect.y + 0.5), (0.0, 3.0))]);
        let below_y_after_out = drawn_texts(&wheel_outside).into_iter().find(|(_, _, t)| t == "below").map(|(_, y, _)| y);
        assert_eq!(below_y_before, below_y_after_out, "{mode:?}: wheel outside chooser must not scroll page");

        // Click outside on "below" button (to the right of list? Make sure point is outside list_rect).
        // Put the click near the bottom-right corner of the viewport, outside list_rect.
        let outside_pt = (list_rect.x + list_rect.w + 5.0, list_rect.y + list_rect.h - 1.0);
        let dismissed = host.click(outside_pt);
        assert!(surface_fills(&dismissed).is_empty(), "{mode:?}: light dismiss closed chooser");
        assert!(dismissed.outbound.is_empty(), "{mode:?}: light dismiss activates nothing beneath");
    }
}

// ----- 4. Refusals: busy, confirming, invalid option --------------------------------------

#[test]
fn busy_confirming_and_invalid_option_refusals() {
    let doc = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![
                select_node("pick", vec![("a", "Alpha"), ("b", "Beta")], "choose"),
                button("ask", "ask", 160.0, 32.0),
            ],
        ),
        vec![
            decl("choose", &["pick"]),
            CommandDecl {
                id: CommandId::new("ask"),
                payload_schema: SchemaId::new("gamecult.thing.test.ask.v1"),
                captures: vec![],
                confirm: Some("Really?".into()),
            },
        ],
    );
    let mode = MODES[0];
    let placed = placement(MemState::new(), &doc, mode);
    let select_rect = placed_rect(&placed, "pick");
    let ask_rect = placed_rect(&placed, "ask");

    let mut host = Host::new(MemState::new(), &doc, mode);

    // 1. Choosing while busy: open, fire an invocation via Core::activate, then click a row.
    let opened = host.click(inside(select_rect));
    assert_eq!(surface_fills(&opened).len(), 1);
    host.core.activate(
        Activation { node: nid("pick"), kind: ActivationKind::Change(InputValue::Choice(ChoiceValue { value: "a".into() })) },
        Timestamp(10),
        Ports { state: &mut host.state, ids: &mut host.ids },
    );
    let busy_frame = host.frame(vec![]);
    assert_eq!(busy_frame.outbound.len(), 1);
    let invocation = busy_frame.outbound[0].clone();

    // Clicking a row while busy yields ActivationBlocked and no new draft.
    let texts = drawn_texts(&busy_frame);
    let beta = texts.iter().rev().find(|(_, _, t)| t == "Beta").map(|(x, y, _)| (*x + 0.5, *y + 0.5)).unwrap();
    let blocked_choose = host.click(beta);
    assert_eq!(blocked_choose.diagnostics.iter().map(|d| d.code).collect::<Vec<_>>(), vec![Code::ActivationBlocked]);
    assert!(blocked_choose.outbound.is_empty());
    // Closed Select still shows Alpha (draft remained "a", not "b").
    assert!(!drawn_texts(&blocked_choose).iter().any(|(_, _, t)| t == "Beta"));

    // Busy Select does not open on click or Enter.
    let busy_click = host.click(inside(select_rect));
    assert!(surface_fills(&busy_click).is_empty());
    let busy_key = host.frame(vec![key(Key::Enter)]);
    assert!(surface_fills(&busy_key).is_empty());

    // Complete invocation so Select is idle again.
    let res = CommandResult::completed(&invocation, seq(1), None, true, None);
    host.state.put(&ProviderId::new(PROVIDER), &res);
    host.frame(vec![]);

    // 2. Confirming blocks opening (pointer and key).
    host.click(inside(ask_rect));
    assert!(host.core.confirming().is_some());
    let conf_click = host.click(inside(select_rect));
    assert!(surface_fills(&conf_click).is_empty());
    let conf_key = host.frame(vec![key(Key::Down)]);
    assert!(surface_fills(&conf_key).is_empty());

    // Confirming while already open: reject/clear confirm, open chooser, trigger confirm via Core::activate, then verify keys are swallowed.
    host.core.confirm(false, Timestamp(20), Ports { state: &mut host.state, ids: &mut host.ids });
    host.frame(vec![]);
    host.click(inside(select_rect));
    host.core.activate(
        Activation { node: nid("ask"), kind: ActivationKind::Press },
        Timestamp(21),
        Ports { state: &mut host.state, ids: &mut host.ids },
    );
    let blocked_by_confirm = host.frame(vec![key(Key::Down), key(Key::Enter)]);
    assert!(blocked_by_confirm.diagnostics.is_empty());
    assert!(blocked_by_confirm.outbound.is_empty());
    assert!(!surface_fills(&blocked_by_confirm).is_empty(), "chooser stays open while confirming swallows keys");
    host.core.confirm(false, Timestamp(22), Ports { state: &mut host.state, ids: &mut host.ids });

    // 3. Value outside declared options is Refused.
    host.core.activate(
        Activation { node: nid("pick"), kind: ActivationKind::Change(InputValue::Choice(ChoiceValue { value: "bogus".into() })) },
        Timestamp(23),
        Ports { state: &mut host.state, ids: &mut host.ids },
    );
    let refused = host.frame(vec![]);
    assert_eq!(refused.diagnostics.iter().map(|d| d.code).collect::<Vec<_>>(), vec![Code::ActivationRefused]);
    assert!(refused.outbound.is_empty());
}

// ----- 5. Closing by other causes & empty options -----------------------------------------

#[test]
fn empty_options_never_opens_and_surface_switch_or_removal_closes_cleanly() {
    let doc_empty = surface(
        column("root", None, Overflow::Visible, vec![select_node("empty", vec![], "choose")]),
        vec![decl("choose", &[])],
    );
    let doc_a = surface(
        column("root", None, Overflow::Visible, vec![select_node("pick", vec![("a", "Alpha")], "choose")]),
        vec![decl("choose", &[])],
    );
    let mut doc_b = surface(
        column("root", None, Overflow::Visible, vec![button("other", "choose", 120.0, 32.0)]),
        vec![decl("choose", &[])],
    );
    doc_b.label = seg("other");

    let mode = MODES[0];
    // Empty options never opens on pointer or key.
    let empty_rect = placed_rect(&placement(MemState::new(), &doc_empty, mode), "empty");
    let mut empty_host = Host::new(MemState::new(), &doc_empty, mode);
    assert!(surface_fills(&empty_host.click(inside(empty_rect))).is_empty());
    assert!(surface_fills(&empty_host.frame(vec![key(Key::Enter)])).is_empty());

    // Open on doc_a, then switch to doc_b and back to doc_a: chooser stays closed.
    let pick_rect = placed_rect(&placement(MemState::new(), &doc_a, mode), "pick");
    let mut host = Host::new(MemState::new(), &doc_a, mode);
    host.state.put(&doc_b.provider_id, &doc_b);
    assert_eq!(surface_fills(&host.click(inside(pick_rect))).len(), 1);

    host.core.show(doc_b.provider_id.clone(), RecordKey::new(doc_b.record_key()));
    let switched = host.frame(vec![]);
    assert!(switched.diagnostics.is_empty());
    assert!(surface_fills(&switched).is_empty());

    host.core.show(doc_a.provider_id.clone(), RecordKey::new(doc_a.record_key()));
    let back = host.frame(vec![]);
    assert!(back.diagnostics.is_empty());
    assert!(surface_fills(&back).is_empty());

    // Re-open on doc_a, then republish doc_a without "pick": closes cleanly without diagnostics.
    assert_eq!(surface_fills(&host.click(inside(pick_rect))).len(), 1);
    let mut doc_a_v2 = surface(
        column("root", None, Overflow::Visible, vec![button("only", "choose", 120.0, 32.0)]),
        vec![decl("choose", &[])],
    );
    doc_a_v2.version = ver(2);
    host.state.put(&doc_a_v2.provider_id, &doc_a_v2);
    let removed = host.frame(vec![]);
    assert!(removed.diagnostics.is_empty(), "{:?}", removed.diagnostics);
    assert!(surface_fills(&removed).is_empty());
}

// ----- 6. Multi-mode visual consistency ---------------------------------------------------

#[test]
fn chooser_open_renders_same_list_across_pixels_scales_and_cells() {
    let fixture = Fixture::F04Form;
    let options = f04_options();
    for mode in MODES {
        let mut state = MemState::from_fixture(fixture);
        state::script(fixture, &mut state);
        let doc = fixture.load().surfaces.remove(0);
        let mut host = Host::new(state, &doc, mode);
        let opened = host.frame(vec![tab(false), tab(false), tab(false), key(Key::Enter)]);
        assert!(opened.diagnostics.is_empty(), "{mode:?}: {:?}", opened.diagnostics);
        assert!(balanced(&opened.ir), "{mode:?}");
        assert_eq!(surface_fills(&opened).len(), 1, "{mode:?}");
        assert_eq!(selection_rects(&opened).len(), 1, "{mode:?}");
        let texts = drawn_texts(&opened);
        assert!(texts.iter().any(|(_, _, t)| t == "Dark *"), "{mode:?}: {texts:?}");
        for opt in &options {
            if opt.value != "dark" {
                assert!(texts.iter().any(|(_, _, t)| t == &opt.label), "{mode:?}: {texts:?}");
            }
        }
    }
}
