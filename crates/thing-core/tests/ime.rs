//! Cut 9b-2d: TextInput pointer press/drag/Shift+click, SessionOverlay interaction,
//! FrameOutput.ime (caret rect, ImeWindow 100 kB cluster bounds, zero-extra-shaping),
//! cancel/focus-loss/surface-switch/delete across FixedMeasure, PixelMeasure, and CellMeasure.

mod support;

use std::path::PathBuf;

use support::*;
use thing_contract::*;
use thing_core::bind::Binder;
use thing_core::input::{IME_WINDOW, ImeRequest, InputEvent, Key, Modifiers, PointerButton, WheelUnit};
use thing_core::layout::{LayoutFrame, Measure, Metrics, Rect, TextRequest, layout};
use thing_core::port::Ledger;
use thing_core::render::{Placed, RenderCommand, RenderInput, ScrollOffsets, Session, render};
use thing_core::resolve::{Limits, resolve};
use thing_core::text::{CellMeasure, PixelMeasure};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, FrameOutput, Ports};
use thing_testkit::build::*;
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;
use unicode_segmentation::UnicodeSegmentation;

fn font_bytes(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../Resources/Fonts")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn pixel_measure() -> PixelMeasure {
    let mut m = PixelMeasure::new();
    m.register_font(font_bytes("UbuntuSansMono.ttf"), 400.0, 100.0, 0.0).unwrap();
    m
}

fn viewport(metrics: Metrics) -> (f32, f32) {
    match metrics {
        Metrics::Pixels => (800.0, 600.0),
        Metrics::Cells => (80.0, 24.0),
    }
}

fn mods() -> Modifiers {
    Modifiers::default()
}

fn down(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerDown { at, button: PointerButton::Primary, modifiers: mods() }
}

fn shift_down(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerDown {
        at,
        button: PointerButton::Primary,
        modifiers: Modifiers { shift: true, ..mods() },
    }
}

fn move_to(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerMove { at, modifiers: mods() }
}

fn up(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerUp { at, button: PointerButton::Primary, modifiers: mods() }
}

fn key(k: Key) -> InputEvent {
    InputEvent::Key { key: k, modifiers: mods(), repeat: false }
}

fn key_mod(k: Key, modifiers: Modifiers) -> InputEvent {
    InputEvent::Key { key: k, modifiers, repeat: false }
}

struct Host {
    core: Core,
    state: MemState,
    ids: SeqIds,
    metrics: Metrics,
    scale: f32,
    now: i64,
}

impl Host {
    fn new(mut state: MemState, doc: &SurfaceDocument, metrics: Metrics, scale: f32, measure: Box<dyn Measure>) -> Self {
        state.put(&doc.provider_id, doc);
        let mut core = Core::new(Config::new(metrics, "renderer.test"), measure);
        core.show(doc.provider_id.clone(), RecordKey::new(doc.record_key()));
        let mut host = Self { core, state, ids: SeqIds::new(), metrics, scale, now: 0 };
        host.frame(vec![]);
        host
    }

    fn frame(&mut self, events: Vec<InputEvent>) -> FrameOutput {
        self.now += 1;
        self.core.frame(
            FrameInput { now: Timestamp(self.now), viewport: viewport(self.metrics), scale: self.scale, events },
            Ports { state: &mut self.state, ids: &mut self.ids },
        )
    }
}

fn placed_for(doc: &SurfaceDocument, metrics: Metrics, scale: f32, mut measure: Box<dyn Measure>) -> Vec<Placed> {
    let mut state = MemState::new();
    state.put(&doc.provider_id, doc);
    let limits = Limits::default();
    let resolved = resolve(doc, &state, &limits).tree.expect("resolves");
    let mut ledger = Ledger::new();
    let mut binder = Binder::new(limits);
    binder.bind(resolved, &mut state, &mut ledger);
    let tree = binder.tree(&doc.record_key()).expect("bound");
    let laid = layout(tree, &LayoutFrame { viewport: viewport(metrics), scale, metrics }, measure.as_mut()).expect("lays out");
    let theme = Theme::std();
    let input = RenderInput { scale, metrics, viewport: viewport(metrics), scroll: &ScrollOffsets::default(), theme: &theme, session: Session::EMPTY };
    render(tree, &laid, &input, measure.as_mut()).placed
}

fn placed_node<'a>(placed: &'a [Placed], id: &str) -> &'a Placed {
    placed.iter().find(|p| p.id.as_str() == id).unwrap_or_else(|| panic!("no node {id}"))
}

fn caret_rects(output: &FrameOutput) -> Vec<Rect> {
    let color = Theme::std().colors["thing.caret"].clone();
    output
        .commands
        .iter()
        .filter_map(|cmd| match cmd {
            RenderCommand::FillRect { rect, color: c, .. } if *c == color => Some(*rect),
            _ => None,
        })
        .collect()
}

fn single_input_doc(id: &str, initial: &str, multiline: bool) -> SurfaceDocument {
    let ti = Node::TextInput(TextInputNode {
        common: common(id),
        multiline,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text(initial),
        submit: command("go"),
    });
    surface(indented("root", vec![ti]), vec![decl("go", &[id])])
}

fn assert_rect_close(a: Rect, b: Rect, ctx: &str) {
    assert!(
        (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3 && (a.w - b.w).abs() < 1e-3 && (a.h - b.h).abs() < 1e-3,
        "{ctx}: {a:?} != {b:?}"
    );
}

#[test]
fn press_places_caret_across_fixed_pixel_and_cell_measures() {
    let samples = [
        ("Fixed@1.0", Metrics::Pixels, 1.0_f32, Box::new(FixedMeasure::pixels()) as Box<dyn Measure>, Box::new(FixedMeasure::pixels()) as Box<dyn Measure>),
        ("Fixed@1.5", Metrics::Pixels, 1.5_f32, Box::new(FixedMeasure::pixels()), Box::new(FixedMeasure::pixels())),
        ("Pixel@1.0", Metrics::Pixels, 1.0_f32, Box::new(pixel_measure()), Box::new(pixel_measure())),
        ("Pixel@1.5", Metrics::Pixels, 1.5_f32, Box::new(pixel_measure()), Box::new(pixel_measure())),
        ("Cells", Metrics::Cells, 1.0_f32, Box::new(CellMeasure), Box::new(CellMeasure)),
    ];

    let text = "a漢e\u{0301}z";
    for (label, metrics, scale, layout_m, host_m) in samples {
        let doc = single_input_doc("field", text, false);
        let placed = placed_for(&doc, metrics, scale, layout_m);
        let p = placed_node(&placed, "field");
        let content = p.content.expect("content");

        // Compute stop x positions using the same Measure as Core
        let mut stop_m: Box<dyn Measure> = match label {
            "Fixed@1.0" | "Fixed@1.5" => Box::new(FixedMeasure::pixels()),
            "Pixel@1.0" | "Pixel@1.5" => Box::new(pixel_measure()),
            _ => Box::new(CellMeasure),
        };
        stop_m.set_theme(&Theme::std());
        let id = NodeId::new("field");
        let tl = stop_m.text(
            &TextRequest { node: &id, text, style_token: "thing.text", wrap: false, max_lines: Some(1), geometry: true },
            content.w,
        );
        let stops = &tl.lines[0].stops;
        // Pick the middle stop after "a漢" (byte 4: 'a'=1, '漢'=3 -> 4)
        let target_byte = 4_u32;
        let stop = stops.iter().find(|s| s.byte == target_byte).expect("stop at byte 4");
        let mid_y = content.y + tl.lines[0].height * 0.5;

        let mut host = Host::new(MemState::new(), &doc, metrics, scale, host_m);
        let clicked = host.frame(vec![down((content.x + stop.x, mid_y)), up((content.x + stop.x, mid_y))]);
        let ime = clicked.ime.as_ref().expect("ime after click");
        assert_eq!(ime.window.selection, (target_byte, target_byte), "{label}");
        assert_eq!(caret_rects(&clicked), vec![ime.caret], "{label}");

        // Typing inserts at the clicked cluster boundary
        host.frame(vec![InputEvent::Text("!".into())]);
        let sub = host.frame(vec![key(Key::Enter)]);
        assert_eq!(sub.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "a漢!e\u{0301}z".into() }), "{label}");
    }
}

#[test]
fn multiline_press_selects_correct_line() {
    let doc = single_input_doc("field", "first\nsecond", true);
    for (metrics, scale, m1, m2) in [
        (Metrics::Pixels, 1.0_f32, Box::new(pixel_measure()) as Box<dyn Measure>, Box::new(pixel_measure()) as Box<dyn Measure>),
        (Metrics::Cells, 1.0_f32, Box::new(CellMeasure) as Box<dyn Measure>, Box::new(CellMeasure) as Box<dyn Measure>),
    ] {
        let placed = placed_for(&doc, metrics, scale, m1);
        let content = placed_node(&placed, "field").content.expect("content");
        let mut m = if metrics == Metrics::Cells { Box::new(CellMeasure) as Box<dyn Measure> } else { Box::new(pixel_measure()) };
        m.set_theme(&Theme::std());
        let id = NodeId::new("field");
        let tl = m.text(&TextRequest { node: &id, text: "first\nsecond", style_token: "thing.text", wrap: true, max_lines: None, geometry: true }, content.w);
        assert!(tl.lines.len() >= 2);
        let line1 = &tl.lines[1];
        let stop = line1.stops.iter().find(|s| s.byte == 8).expect("byte 8 on line 1");
        let click_pt = (content.x + stop.x, content.y + line1.y + line1.height * 0.5);

        let mut host = Host::new(MemState::new(), &doc, metrics, scale, m2);
        let out = host.frame(vec![down(click_pt), up(click_pt)]);
        let ime = out.ime.expect("ime");
        assert!(ime.multiline);
        assert_eq!(ime.window.selection, (8, 8));
    }
}

#[test]
fn drag_selects_and_reveals_past_bounds_and_shift_click_extends() {
    let text = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let ti = Node::TextInput(TextInputNode {
        common: common("field"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text(text),
        submit: command("go"),
    });
    let mut box_node = column("wrap", Some((100.0, 48.0)), Overflow::Visible, vec![ti]);
    if let Node::Box(b) = &mut box_node {
        b.style.size = size2(px(80.0), px(48.0));
    }
    let doc = surface(indented("root", vec![box_node]), vec![decl("go", &["field"])]);

    let placed = placed_for(&doc, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    let content = placed_node(&placed, "field").content.expect("content");

    // 1. Drag from byte 2 (x = 16) past right edge (content.x + content.w + 80.0) -> selects and reveals
    let mut host = Host::new(MemState::new(), &doc, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    let dragged = host.frame(vec![
        down((content.x + 16.0, content.y + 4.0)),
        move_to((content.x + content.w + 80.0, content.y + 4.0)),
    ]);
    let ime = dragged.ime.as_ref().expect("ime during drag");
    assert!(ime.window.selection.1 > ime.window.selection.0 + 4, "drag must select multiple chars: {:?}", ime.window.selection);
    assert!(ime.caret.x <= content.x + content.w + 1e-3, "reconcile_views must reveal dragged caret inside content: {:?}", ime.caret);

    // 2. PointerUp drops Press::Select without minting; later PointerMove does not change selection
    let released = host.frame(vec![up((content.x + content.w + 80.0, content.y + 4.0))]);
    assert!(released.outbound.is_empty());
    let sel_after_up = released.ime.as_ref().unwrap().window.selection;
    let moved_after_up = host.frame(vec![move_to((content.x + 8.0, content.y + 4.0))]);
    assert_eq!(moved_after_up.ime.as_ref().unwrap().window.selection, sel_after_up);

    // 3. Shift+click while ALREADY focused extends from old anchor (not focus)
    let doc2 = single_input_doc("field", "abcdef", false);
    let p2 = placed_for(&doc2, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    let c2 = placed_node(&p2, "field").content.expect("content");
    let mut host2 = Host::new(MemState::new(), &doc2, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    // Unfocused Shift+click at byte 4 (4 * 8 = 32) collapses to (4, 4)
    let unfocused_shift = host2.frame(vec![shift_down((c2.x + 32.0, c2.y + 4.0)), up((c2.x + 32.0, c2.y + 4.0))]);
    assert_eq!(unfocused_shift.ime.unwrap().window.selection, (4, 4), "unfocused Shift+click must collapse");
    // Focused Shift+click at byte 1 (8 px) extends from anchor 4 -> selection (1, 4)
    let focused_shift = host2.frame(vec![shift_down((c2.x + 8.0, c2.y + 4.0)), up((c2.x + 8.0, c2.y + 4.0))]);
    assert_eq!(focused_shift.ime.unwrap().window.selection, (1, 4), "focused Shift+click must extend from old anchor");
}

#[test]
fn press_on_border_padding_places_at_nearest_end_ends_compose_and_respects_select_overlay() {
    let field = Node::TextInput(TextInputNode {
        common: common("field"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("hello"),
        submit: command("go"),
    });
    let choice = Node::Select(SelectNode {
        common: common("choice"),
        options: OptionList::Literal(LiteralOptions { options: vec![SelectOption { value: "a".into(), label: "Alpha".into() }] }),
        value: record_bind(path(&["Theme"]), None),
        on_change: command("go"),
    });
    let doc = surface(indented("root", vec![field, choice]), vec![decl("go", &["field"])]);
    let placed = placed_for(&doc, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    let p_field = placed_node(&placed, "field");
    let p_choice = placed_node(&placed, "choice");
    let content = p_field.content.expect("content");
    // Ensure border/padding exists outside content
    assert!(p_field.rect.x < content.x && p_field.rect.x + p_field.rect.w > content.x + content.w);

    let mut host = Host::new(MemState::new(), &doc, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    // Click left border/padding -> places at byte 0
    let left_pad = (p_field.rect.x + 1.0, content.y + 4.0);
    let out_left = host.frame(vec![down(left_pad), up(left_pad)]);
    assert_eq!(out_left.ime.unwrap().window.selection, (0, 0));

    // Click right border/padding -> places at end (5)
    let right_pad = (p_field.rect.x + p_field.rect.w - 1.0, content.y + 4.0);
    let out_right = host.frame(vec![down(right_pad), up(right_pad)]);
    assert_eq!(out_right.ime.unwrap().window.selection, (5, 5));

    // Compose then click byte 1 -> ends composition without committing
    host.frame(vec![InputEvent::Compose { text: "か".into(), cursor: None }]);
    let after_click = host.frame(vec![down((content.x + 8.0, content.y + 4.0)), up((content.x + 8.0, content.y + 4.0))]);
    let ime = after_click.ime.unwrap();
    assert_eq!(ime.window.composition, None);
    assert_eq!(ime.window.text, "hello");
    assert_eq!(ime.window.selection, (1, 1));

    // Compose at byte 0 ("あいうhello") then click at byte 4 of "hello" (content.x + 32.0):
    // must end composition BEFORE byte_at so click lands at byte 4, not byte 5 from stale preedit offsets.
    host.frame(vec![down(left_pad), up(left_pad)]);
    host.frame(vec![InputEvent::Compose { text: "あいう".into(), cursor: None }]);
    let after_mid_click = host.frame(vec![down((content.x + 32.0, content.y + 4.0)), up((content.x + 32.0, content.y + 4.0))]);
    let ime2 = after_mid_click.ime.unwrap();
    assert_eq!(ime2.window.composition, None);
    assert_eq!(ime2.window.text, "hello");
    assert_eq!(ime2.window.selection, (4, 4));

    // Open Select chooser, then click inside TextInput -> light-dismisses chooser without placing caret or focusing TextInput
    let choice_mid = (p_choice.rect.x + p_choice.rect.w * 0.5, p_choice.rect.y + p_choice.rect.h * 0.5);
    let opened = host.frame(vec![down(choice_mid), up(choice_mid)]);
    assert_eq!(opened.ime, None, "open Select chooser must have ime = None");
    let dismissed = host.frame(vec![down((content.x + 24.0, content.y + 4.0)), up((content.x + 24.0, content.y + 4.0))]);
    assert_eq!(dismissed.ime, None, "light-dismiss must not click through to place caret on TextInput");
}

#[test]
fn ime_request_lifecycle_and_none_cases() {
    let doc = surface(
        indented(
            "root",
            vec![
                Node::TextInput(TextInputNode {
                    common: common("field"),
                    multiline: false,
                    input_kind: InputKind::Text,
                    placeholder: lit_text("type here"),
                    initial: lit_text(""),
                    submit: command("go"),
                }),
                button("btn", "go", 120.0, 40.0),
            ],
        ),
        vec![decl("go", &["field"])],
    );
    let placed = placed_for(&doc, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    let p_field = placed_node(&placed, "field");
    let content = p_field.content.expect("content");
    let p_btn = placed_node(&placed, "btn");

    // 1. Unshown/unbound core -> ime = None
    let mut unbound = Core::new(Config::new(Metrics::Pixels, "renderer.test"), Box::new(FixedMeasure::pixels()));
    let mut st = MemState::new();
    let mut ids = SeqIds::new();
    let out_unshown = unbound.frame(
        FrameInput { now: Timestamp(1), viewport: (800.0, 600.0), scale: 1.0, events: vec![] },
        Ports { state: &mut st, ids: &mut ids },
    );
    assert_eq!(out_unshown.ime, None);

    let mut host = Host::new(MemState::new(), &doc, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    // 2. Unfocused -> None
    let f0 = host.frame(vec![]);
    assert_eq!(f0.ime, None);

    // 3. Pointer-focused while empty -> Some(ImeRequest) matching painted caret rect
    let f1 = host.frame(vec![down((content.x + 2.0, content.y + 4.0)), up((content.x + 2.0, content.y + 4.0))]);
    let ime1 = f1.ime.as_ref().expect("empty pointer-focused input must emit ImeRequest");
    assert_eq!(ime1.node.as_str(), "field");
    assert!(!ime1.multiline);
    assert_eq!(ime1.window.text, "");
    assert_eq!(ime1.window.selection, (0, 0));
    assert_eq!(caret_rects(&f1).len(), 1);
    assert_rect_close(ime1.caret, caret_rects(&f1)[0], "empty caret parity");

    // 4. Type -> Move -> Select -> Compose -> Commit
    let f2 = host.frame(vec![InputEvent::Text("abc".into())]);
    let ime2 = f2.ime.as_ref().unwrap();
    assert_eq!(ime2.window.text, "abc");
    assert_eq!(ime2.window.selection, (3, 3));
    assert_rect_close(ime2.caret, caret_rects(&f2)[0], "after type");

    let f3 = host.frame(vec![key(Key::Left)]);
    let ime3 = f3.ime.as_ref().unwrap();
    assert_eq!(ime3.window.selection, (2, 2));
    assert_rect_close(ime3.caret, caret_rects(&f3)[0], "after move");

    let f4 = host.frame(vec![key_mod(Key::Left, Modifiers { shift: true, ..mods() })]);
    let ime4 = f4.ime.as_ref().unwrap();
    assert_eq!(ime4.window.selection, (1, 2));
    assert!(caret_rects(&f4).is_empty(), "selection hides painted caret while keeping ImeRequest");

    let f5 = host.frame(vec![InputEvent::Compose { text: "かな".into(), cursor: Some((0, 3)) }]);
    let ime5 = f5.ime.as_ref().unwrap();
    assert_eq!(ime5.window.text, "aかなbc");
    assert_eq!(ime5.window.composition, Some((1, 7)));
    assert_eq!(ime5.window.selection, (7, 8));

    let f6 = host.frame(vec![InputEvent::Text("漢".into())]);
    let ime6 = f6.ime.as_ref().unwrap();
    assert_eq!(ime6.window.text, "a漢c");
    assert_eq!(ime6.window.composition, None);
    assert_eq!(ime6.window.selection, (4, 4));
    assert_rect_close(ime6.caret, caret_rects(&f6)[0], "after commit");

    // 5. LayoutError::Frame (0, 0) -> ime = None
    let err_frame = host.core.frame(
        FrameInput { now: Timestamp(99), viewport: (0.0, 0.0), scale: 1.0, events: vec![] },
        Ports { state: &mut host.state, ids: &mut host.ids },
    );
    assert_eq!(err_frame.ime, None);

    // 6. Focus on non-TextInput (Button) -> ime = None
    let f_btn = host.frame(vec![down((p_btn.rect.x + 4.0, p_btn.rect.y + 4.0)), up((p_btn.rect.x + 4.0, p_btn.rect.y + 4.0))]);
    assert_eq!(f_btn.ime, None);
}

#[test]
fn ime_window_100kb_bounds_zwj_combining_and_ctrl_a() {
    // Construct a >100 kB value packed with multi-byte ZWJ emoji and combining marks using a
    // non-divisor 37-byte unit so span +/- IME_WINDOW straddles multi-byte clusters (pinning
    // ceil_boundary on start and floor_boundary on end).
    let unit = "a👨\u{200d}👩\u{200d}👧\u{200d}👦e\u{0301}漢bcdef";
    assert_eq!(unit.len(), 37);
    let mut big = String::with_capacity(110_000);
    while big.len() < 102_000 {
        big.push_str(unit);
    }
    let full_len = big.len();
    assert!(full_len > 100_000);

    let doc = single_input_doc("field", &big, false);
    let mut host = Host::new(MemState::new(), &doc, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    host.frame(vec![key(Key::Tab)]);

    // Select all -> Ctrl+A spans full text
    let all = host.frame(vec![key_mod(Key::Char('a'), Modifiers { ctrl: true, ..mods() })]);
    let ime_all = all.ime.as_ref().expect("ime on Ctrl+A");
    assert_eq!(ime_all.window.start, 0);
    assert_eq!(ime_all.window.text.len(), full_len);
    assert_eq!(ime_all.window.selection, (0, full_len as u32));

    // Step 135 clusters (15 units = 555 bytes): 555 - 256 = 299 = 8*37 + 3 lands inside 25-byte ZWJ cluster.
    let mut moves = vec![key(Key::Home)];
    for _ in 0..135 {
        moves.push(key(Key::Right));
    }
    let mid = host.frame(moves);
    let ime_mid: ImeRequest = mid.ime.expect("ime in middle");
    let start = ime_mid.window.start as usize;
    let end = start + ime_mid.window.text.len();
    let span_lo = start + ime_mid.window.selection.0 as usize;
    let span_hi = start + ime_mid.window.selection.1 as usize;
    assert!(start > 0, "window must not start at 0 in middle of 100 kB text");
    assert!(
        span_lo - start <= IME_WINDOW && end - span_hi <= IME_WINDOW,
        "window [{start}..{end}] must stay within IME_WINDOW={IME_WINDOW} of [{span_lo}..{span_hi}]"
    );
    assert!(
        ime_mid.window.text.len() <= 2 * IME_WINDOW,
        "collapsed selection window len {} must be <= 2 * IME_WINDOW ({})",
        ime_mid.window.text.len(),
        2 * IME_WINDOW
    );
    assert_eq!(ime_mid.window.text, &big[start..end]);

    // Step 2 more clusters (byte 581): 581 + 256 = 837 = 22*37 + 23 also lands inside 25-byte ZWJ cluster.
    let mid2 = host.frame(vec![key(Key::Right), key(Key::Right)]);
    let ime_mid2 = mid2.ime.expect("ime at byte 581");
    let s2 = ime_mid2.window.start as usize;
    let e2 = s2 + ime_mid2.window.text.len();
    let lo2 = s2 + ime_mid2.window.selection.0 as usize;
    let hi2 = s2 + ime_mid2.window.selection.1 as usize;
    assert!(lo2 - s2 <= IME_WINDOW && e2 - hi2 <= IME_WINDOW);
    assert!(ime_mid2.window.text.len() <= 2 * IME_WINDOW);

    // Verify start and end are exact extended grapheme cluster boundaries of `big`
    let boundaries: std::collections::HashSet<usize> = big
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .chain(std::iter::once(big.len()))
        .collect();
    assert!(boundaries.contains(&start), "window start {start} is not a grapheme boundary");
    assert!(boundaries.contains(&end), "window end {end} is not a grapheme boundary");
    assert!(boundaries.contains(&s2), "window start {s2} is not a grapheme boundary");
    assert!(boundaries.contains(&e2), "window end {e2} is not a grapheme boundary");

    // Selection and composition offsets are valid relative to start
    let (s0, s1) = ime_mid.window.selection;
    assert_eq!(s0, s1);
    assert!((s1 as usize) <= ime_mid.window.text.len());
    assert!(ime_mid.window.text.is_char_boundary(s0 as usize));

    let comp = host.frame(vec![InputEvent::Compose { text: "あいう".into(), cursor: Some((0, 6)) }]);
    let ime_comp = comp.ime.expect("ime composing in middle");
    let (c0, c1) = ime_comp.window.composition.expect("composition range");
    assert_eq!(&ime_comp.window.text[c0 as usize..c1 as usize], "あいう");
    assert!(ime_comp.window.text.len() <= 2 * IME_WINDOW + "あいう".len());

    // End compose and select 2 clusters in the middle (start > 0) -> selection offsets are relative to start
    host.frame(vec![InputEvent::Compose { text: String::new(), cursor: None }]);
    let sel = host.frame(vec![
        key_mod(Key::Right, Modifiers { shift: true, ..mods() }),
        key_mod(Key::Right, Modifiers { shift: true, ..mods() }),
    ]);
    let ime_sel = sel.ime.expect("ime with middle selection");
    assert!(ime_sel.window.start > 0);
    let (sel_lo, sel_hi) = ime_sel.window.selection;
    assert!(sel_hi > sel_lo, "expected non-empty selection in middle: {:?}", ime_sel.window.selection);
    let abs_lo = ime_sel.window.start as usize + sel_lo as usize;
    let abs_hi = ime_sel.window.start as usize + sel_hi as usize;
    assert_eq!(&ime_sel.window.text[sel_lo as usize..sel_hi as usize], &big[abs_lo..abs_hi]);
}

#[test]
fn scrolled_single_and_multiline_click_and_ime_caret_parity() {
    // 1. Single-line horizontally scrolled TextInput: clicking near left edge hits scrolled byte, not byte 2
    let long = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut box_node = column("wrap", Some((80.0, 48.0)), Overflow::Visible, vec![
        Node::TextInput(TextInputNode {
            common: common("field"),
            multiline: false,
            input_kind: InputKind::Text,
            placeholder: lit_text(""),
            initial: lit_text(long),
            submit: command("go"),
        }),
    ]);
    if let Node::Box(b) = &mut box_node {
        b.style.size = size2(px(80.0), px(48.0));
    }
    let doc1 = surface(indented("root", vec![box_node]), vec![decl("go", &["field"])]);
    let p1 = placed_for(&doc1, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    let c1 = placed_node(&p1, "field").content.expect("content");
    let mut h1 = Host::new(MemState::new(), &doc1, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    h1.frame(vec![key(Key::Tab), key(Key::End)]);
    let clicked_scrolled = h1.frame(vec![down((c1.x + 16.0, c1.y + 4.0)), up((c1.x + 16.0, c1.y + 4.0))]);
    let sel_x = clicked_scrolled.ime.expect("ime").window.selection.0;
    assert!(sel_x > 20, "click on horizontally scrolled input must include view.0 (got byte {sel_x})");

    // 2. Multiline vertically scrolled TextInput below a 100px spacer (content.y > 100)
    let lines_text = "L0\nL1\nL2\nL3\nL4\nL5\nL6\nL7\nL8\nL9";
    let ti2 = Node::TextInput(TextInputNode {
        common: common("multi"),
        multiline: true,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text(lines_text),
        submit: command("go"),
    });
    let doc2 = surface(
        indented("root", vec![fixed("spacer", 120.0, 100.0), ti2]),
        vec![decl("go", &["multi"])],
    );
    let p2 = placed_for(&doc2, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    let c2 = placed_node(&p2, "multi").content.expect("content");
    assert!(c2.y > 100.0);

    let mut h2 = Host::new(MemState::new(), &doc2, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    // Click first visible line at view.1 = 0 -> lands on L0 (bytes 0..=2)
    let top_click = h2.frame(vec![down((c2.x + 8.0, c2.y + 8.0)), up((c2.x + 8.0, c2.y + 8.0))]);
    let b_top = top_click.ime.as_ref().unwrap().window.selection.0;
    assert!(b_top <= 2, "unscrolled top-line click must hit L0, got byte {b_top}");

    // Move to end (L9) -> scrolls vertically (view.1 > 0, cbox.y > 0) and ime.caret matches painted caret
    let at_end = h2.frame(vec![key_mod(Key::End, Modifiers { ctrl: true, ..mods() })]);
    let ime_end = at_end.ime.as_ref().expect("ime at L9");
    assert_rect_close(ime_end.caret, caret_rects(&at_end)[0], "scrolled multiline caret parity");

    // Click near top of visible area while scrolled -> hits a middle line (neither L0 nor L9)
    let scrolled_click = h2.frame(vec![down((c2.x + 8.0, c2.y + 8.0)), up((c2.x + 8.0, c2.y + 8.0))]);
    let b_mid = scrolled_click.ime.expect("ime after scrolled click").window.selection.0;
    assert!(
        b_mid > 2 && b_mid < 27,
        "scrolled multiline click must hit middle line (expected 3..27, got {b_mid})"
    );
}

#[test]
fn cancel_focus_loss_surface_switch_and_surface_delete_drop_press_select() {
    let doc = single_input_doc("field", "abcdefghij", false);
    let placed = placed_for(&doc, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    let content = placed_node(&placed, "field").content.expect("content");

    // 1. PointerCancel drops Press::Select so later PointerMove does not select
    let mut host = Host::new(MemState::new(), &doc, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    host.frame(vec![down((content.x + 16.0, content.y + 4.0)), InputEvent::PointerCancel]);
    let after_cancel_move = host.frame(vec![move_to((content.x + 64.0, content.y + 4.0))]);
    assert_eq!(after_cancel_move.ime.unwrap().window.selection, (2, 2));

    // 2. Focus(false) sets ime = None, ends composition, drops Press::Select; Focus(true) restores ime
    host.frame(vec![
        down((content.x + 16.0, content.y + 4.0)),
        InputEvent::Compose { text: "か".into(), cursor: None },
    ]);
    let blurred = host.frame(vec![InputEvent::Focus(false), move_to((content.x + 64.0, content.y + 4.0))]);
    assert_eq!(blurred.ime, None);
    let refocused = host.frame(vec![InputEvent::Focus(true), move_to((content.x + 64.0, content.y + 4.0))]);
    let ime_re = refocused.ime.expect("Focus(true) restores FrameOutput.ime");
    assert_eq!(ime_re.window.composition, None);
    assert_eq!(ime_re.window.text, "abcdefghij");
    assert_eq!(ime_re.window.selection, (2, 2));

    // 3. Surface switch drops Press::Select
    host.frame(vec![down((content.x + 16.0, content.y + 4.0))]);
    let mut other = single_input_doc("other", "zzz", false);
    other.label = seg("other");
    host.state.put(&other.provider_id, &other);
    host.core.show(other.provider_id.clone(), RecordKey::new(other.record_key()));
    host.frame(vec![]);
    host.core.show(doc.provider_id.clone(), RecordKey::new(doc.record_key()));
    host.frame(vec![]);
    let after_switch = host.frame(vec![move_to((content.x + 64.0, content.y + 4.0))]);
    assert_eq!(after_switch.ime, None);

    // 4. Surface delete drops Press::Select
    host.frame(vec![down((content.x + 16.0, content.y + 4.0))]);
    let mut gone = doc.clone();
    gone.version = ver(2);
    // Remove surface record from state port
    let addr = thing_core::port::Address {
        provider: gone.provider_id.clone(),
        schema: SchemaId::new(SurfaceDocument::SCHEMA_NAME),
        key: RecordKey::new(gone.record_key()),
    };
    host.state.delete(&addr);
    let after_del = host.frame(vec![]);
    assert_eq!(after_del.ime, None);
    host.state.put(&doc.provider_id, &doc);
    let back = host.frame(vec![move_to((content.x + 64.0, content.y + 4.0))]);
    assert_eq!(back.ime, None);
}

#[test]
fn press_select_drops_on_modal_trap_tab_departure_and_node_kind_change_or_removal() {
    let field_node = || {
        Node::TextInput(TextInputNode {
            common: common("field"),
            multiline: false,
            input_kind: InputKind::Text,
            placeholder: lit_text(""),
            initial: lit_text("abcdefghij"),
            submit: command("go"),
        })
    };
    let doc = surface(
        indented("root", vec![field_node(), button("btn", "go", 120.0, 40.0)]),
        vec![decl("go", &["field"]), decl("dismiss", &[])],
    );
    let placed = placed_for(&doc, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    let content = placed_node(&placed, "field").content.expect("content");
    let at_2 = (content.x + 16.0, content.y + 4.0);
    let at_8 = (content.x + 64.0, content.y + 4.0);

    let mut host = Host::new(MemState::new(), &doc, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));

    // 1. Modal trap + return: opening modal while dragging must drop Press::Select so return + PointerMove does not drag
    let f_down = host.frame(vec![down(at_2)]);
    assert_eq!(f_down.ime.as_ref().unwrap().window.selection, (2, 2));

    let mut with_modal = doc.clone();
    with_modal.version = ver(2);
    if let Node::Box(root) = &mut with_modal.root {
        let dialog = column("dialog", Some((160.0, 80.0)), Overflow::Visible, vec![button("ok", "go", 120.0, 40.0)]);
        root.children.push(overlay("modal", true, vec![dialog]));
    }
    host.state.put(&with_modal.provider_id, &with_modal);
    let f_modal = host.frame(vec![]);
    assert_eq!(f_modal.ime, None, "modal trap focuses modal button, leaving field");

    let mut closed_modal = doc.clone();
    closed_modal.version = ver(3);
    host.state.put(&closed_modal.provider_id, &closed_modal);
    let f_returned = host.frame(vec![]);
    assert_eq!(f_returned.ime.as_ref().unwrap().window.selection, (2, 2));
    let f_move_after_modal = host.frame(vec![move_to(at_8)]);
    assert_eq!(
        f_move_after_modal.ime.as_ref().unwrap().window.selection,
        (2, 2),
        "PointerMove after modal trap return must not resume stale Press::Select"
    );

    // 2a. Normal multi-frame drag (reconcile runs between PointerDown and PointerMove) keeps Press::Select alive
    host.frame(vec![down(at_2)]);
    let f_multi_frame_drag = host.frame(vec![move_to(at_8)]);
    assert_eq!(
        f_multi_frame_drag.ime.as_ref().unwrap().window.selection,
        (2, 8),
        "multi-frame drag must keep Press::Select across reconcile"
    );
    host.frame(vec![up(at_8)]);

    // 2b. Tab away + Shift+Tab back across frames drops Press::Select
    host.frame(vec![down(at_2)]);
    let f_tab = host.frame(vec![key(Key::Tab)]);
    assert_eq!(f_tab.ime, None);
    let f_back = host.frame(vec![key_mod(Key::Tab, Modifiers { shift: true, ..mods() })]);
    assert_eq!(f_back.ime.as_ref().unwrap().window.selection, (2, 2));
    let f_move_after_tab = host.frame(vec![move_to(at_8)]);
    assert_eq!(
        f_move_after_tab.ime.as_ref().unwrap().window.selection,
        (2, 2),
        "PointerMove after Tab + Shift+Tab across frames must not resume stale Press::Select"
    );

    // 2b. Tab away + Shift+Tab back + PointerMove within a single frame batch drops Press::Select
    let f_same_frame = host.frame(vec![
        down(at_2),
        key(Key::Tab),
        key_mod(Key::Tab, Modifiers { shift: true, ..mods() }),
        move_to(at_8),
    ]);
    assert_eq!(
        f_same_frame.ime.as_ref().unwrap().window.selection,
        (2, 2),
        "same-frame Tab + Shift+Tab + PointerMove must drop Press::Select immediately on Tab"
    );

    // 3. Node kind change (`field` becomes Button) -> restored (`field` becomes TextInput) drops Press::Select
    host.frame(vec![down(at_2)]);
    let mut kind_changed = surface(
        indented("root", vec![button("field", "go", 120.0, 40.0), button("btn", "go", 120.0, 40.0)]),
        vec![decl("go", &[]), decl("dismiss", &[])],
    );
    kind_changed.version = ver(4);
    host.state.put(&kind_changed.provider_id, &kind_changed);
    let f_kind = host.frame(vec![]);
    assert_eq!(f_kind.ime, None);

    let mut kind_restored = doc.clone();
    kind_restored.version = ver(5);
    host.state.put(&kind_restored.provider_id, &kind_restored);
    host.frame(vec![]);
    let f_move_after_kind = host.frame(vec![move_to(at_8)]);
    assert_eq!(
        f_move_after_kind.ime.as_ref().unwrap().window.selection,
        (10, 10),
        "PointerMove after node kind change + restore must not drag from stale anchor"
    );

    // 4. Node removal -> restore -> refocus drops Press::Select
    host.frame(vec![down(at_2)]);
    let mut removed = surface(indented("root", vec![button("btn", "go", 120.0, 40.0)]), vec![decl("go", &[])]);
    removed.version = ver(6);
    host.state.put(&removed.provider_id, &removed);
    let f_removed = host.frame(vec![]);
    assert_eq!(f_removed.ime, None);

    let mut restored = doc.clone();
    restored.version = ver(7);
    host.state.put(&restored.provider_id, &restored);
    host.frame(vec![]);
    host.frame(vec![key(Key::Tab)]);
    let f_move_after_remove = host.frame(vec![move_to(at_8)]);
    assert_eq!(
        f_move_after_remove.ime.as_ref().unwrap().window.selection,
        (10, 10),
        "PointerMove after node removal + restore must not drag from stale anchor"
    );
}

#[test]
fn ime_suppressed_when_clipped_by_ancestor_scroller_or_clip_and_restored_on_scroll_back() {
    // 1. Vertical Overflow::Scroll pane (160x64) with spacer(80) + TextInput("field") + spacer(160) + footer
    let ti = Node::TextInput(TextInputNode {
        common: common("field"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("hello"),
        submit: command("go"),
    });
    let pane = column(
        "pane",
        Some((160.0, 64.0)),
        Overflow::Scroll,
        vec![fixed("top", 160.0, 80.0), ti, fixed("bot", 160.0, 160.0)],
    );
    let doc = surface(
        column("root", None, Overflow::Visible, vec![pane, button("footer", "go", 160.0, 48.0)]),
        vec![decl("go", &["field"])],
    );
    let placed = placed_for(&doc, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    let pane_rect = placed_node(&placed, "pane").rect;
    let pane_mid = (pane_rect.x + pane_rect.w * 0.5, pane_rect.y + pane_rect.h * 0.5);
    let mut host = Host::new(MemState::new(), &doc, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));

    // Tab focuses "field" and auto-scrolls it into "pane" (0..64)
    let focused = host.frame(vec![key(Key::Tab)]);
    let ime_visible = focused.ime.as_ref().expect("focused field inside scroller emits ImeRequest");
    assert!(
        ime_visible.caret.y >= pane_rect.y && ime_visible.caret.y < pane_rect.y + pane_rect.h,
        "focused caret {:?} must be inside pane {:?}",
        ime_visible.caret,
        pane_rect
    );

    // Wheel-scroll "pane" back to top (scroll.y = 0) so "field" sits below pane's clip (placed.visible == None)
    let wheel_up = InputEvent::Wheel {
        at: pane_mid,
        delta: (0.0, -200.0),
        unit: WheelUnit::Units,
        modifiers: mods(),
    };
    let clipped_out = host.frame(vec![wheel_up]);
    assert_eq!(clipped_out.ime, None, "TextInput scrolled completely out of ancestor scroller must emit ime == None");

    // Scroll back into view -> ImeRequest resumes
    let wheel_down = InputEvent::Wheel {
        at: pane_mid,
        delta: (0.0, 80.0),
        unit: WheelUnit::Units,
        modifiers: mods(),
    };
    let back_in = host.frame(vec![wheel_down]);
    assert!(back_in.ime.is_some(), "TextInput scrolled back into ancestor scroller must resume ImeRequest");

    // 2. Partial clip where placed.visible == Some(vis) (top line visible, caret on line 3 clipped below,
    //    plus exact edge-touching y1 == y0 where caret.y == vis.y + vis.h)
    let multi = Node::TextInput(TextInputNode {
        common: common("multi"),
        multiline: true,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("L0\nL1\nL2\nL3"),
        submit: command("go"),
    });
    let mut root_y = column("root", None, Overflow::Visible, vec![column("clip_box", Some((160.0, 200.0)), Overflow::Clip, vec![multi.clone()])]);
    if let Node::Box(b) = &mut root_y {
        b.style.margin = edges(px(0.0));
    }
    let p_y = placed_for(&surface(root_y, vec![decl("go", &["multi"])]), Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    let c_multi = placed_node(&p_y, "multi").content.expect("multi content");
    let edge_h = f64::from(c_multi.y + 16.0);
    let mut clip_box = column("clip_box", Some((160.0, edge_h)), Overflow::Clip, vec![multi]);
    if let Node::Box(b) = &mut clip_box {
        b.style.margin = edges(px(0.0));
    }
    let mut root_clip_y = column("root", None, Overflow::Visible, vec![clip_box]);
    if let Node::Box(b) = &mut root_clip_y {
        b.style.margin = edges(px(0.0));
    }
    let doc_clip_y = surface(root_clip_y, vec![decl("go", &["multi"])]);
    let mut h_y = Host::new(MemState::new(), &doc_clip_y, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    let f_y = h_y.frame(vec![key(Key::Tab)]);
    // Edit::at_end puts caret on L3 (below clip), while top of multi is visible -> ime == None
    assert_eq!(f_y.ime, None, "partially visible TextInput whose caret is clipped below must emit ime == None");
    // Move to L1 (caret.y == c_multi.y + 16.0 == vis.y + vis.h): edge-touching zero-area overlap must also be None
    let f_y_edge = h_y.frame(vec![key_mod(Key::Home, Modifiers { ctrl: true, ..mods() }), key(Key::Down)]);
    assert_eq!(f_y_edge.ime, None, "caret touching bottom clip edge (y1 == y0) must emit ime == None");
    // Move Home -> caret on L0 (overlapping clip) -> ime == Some
    let f_y_home = h_y.frame(vec![key_mod(Key::Home, Modifiers { ctrl: true, ..mods() })]);
    assert!(f_y_home.ime.is_some(), "caret inside partial visible rect must emit ImeRequest");

    // 3. Partial horizontal Overflow::Clip (left part visible, caret at end clipped to the right,
    //    plus exact edge-touching x1 == x0 where caret.x == vis.x + vis.w)
    let wide = Node::TextInput(TextInputNode {
        common: common("wide"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("0123456789ABCDEF"),
        submit: command("go"),
    });
    let mut wide_wrap_probe = column("wide-wrap", Some((160.0, 48.0)), Overflow::Visible, vec![wide.clone()]);
    if let Node::Box(b) = &mut wide_wrap_probe {
        b.style.margin = edges(px(0.0));
    }
    let mut root_x_probe = column("root", None, Overflow::Visible, vec![wide_wrap_probe]);
    if let Node::Box(b) = &mut root_x_probe {
        b.style.margin = edges(px(0.0));
    }
    let p_x = placed_for(&surface(root_x_probe, vec![decl("go", &["wide"])]), Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    let c_wide = placed_node(&p_x, "wide").content.expect("wide content");
    let edge_w = f64::from(c_wide.x + 16.0);
    let mut wide_wrap = column("wide-wrap", Some((160.0, 48.0)), Overflow::Visible, vec![wide]);
    if let Node::Box(b) = &mut wide_wrap {
        b.style.margin = edges(px(0.0));
    }
    let mut clip_x = column("clip_x", Some((edge_w, 48.0)), Overflow::Clip, vec![wide_wrap]);
    if let Node::Box(b) = &mut clip_x {
        b.style.margin = edges(px(0.0));
    }
    let mut root_clip_x = column("root", None, Overflow::Visible, vec![clip_x]);
    if let Node::Box(b) = &mut root_clip_x {
        b.style.margin = edges(px(0.0));
    }
    let doc_clip_x = surface(root_clip_x, vec![decl("go", &["wide"])]);
    let mut h_x = Host::new(MemState::new(), &doc_clip_x, Metrics::Pixels, 1.0, Box::new(FixedMeasure::pixels()));
    let f_x = h_x.frame(vec![key(Key::Tab)]);
    assert_eq!(f_x.ime, None, "partially visible TextInput whose caret is clipped to the right must emit ime == None");
    // Move to byte 2 (caret.x == c_wide.x + 16.0 == vis.x + vis.w): edge-touching zero-area overlap must also be None
    let f_x_edge = h_x.frame(vec![key(Key::Home), key(Key::Right), key(Key::Right)]);
    assert_eq!(f_x_edge.ime, None, "caret touching right clip edge (x1 == x0) must emit ime == None");
    let f_x_home = h_x.frame(vec![key(Key::Home)]);
    assert!(f_x_home.ime.is_some(), "caret at start inside horizontal clip must emit ImeRequest");
}
