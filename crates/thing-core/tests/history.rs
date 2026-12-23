//! Cut 9b-3: TextInput undo/redo, coalescing runs, 100-entry history bounds, lifecycle clearing,
//! clipboard copy/cut/paste, DOM 229 compose guard, and scrolled view/IME parity across Pixels and Cells.

mod support;

use support::*;
use thing_contract::*;
use thing_core::bind::Binder;
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton};
use thing_core::layout::{LayoutFrame, Measure, Metrics, Rect, layout};
use thing_core::port::{Address, Ledger};
use thing_core::render::{FillPaint, Placed, RenderInput, RenderOp, ScrollOffsets, Session, render};
use thing_core::resolve::{Limits, resolve};
use thing_core::text::CellMeasure;
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, FrameOutput, Ports};
use thing_testkit::build::*;
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;

const MODES: [(Metrics, f32); 3] = [(Metrics::Pixels, 1.0), (Metrics::Pixels, 1.5), (Metrics::Cells, 1.0)];

fn viewport(metrics: Metrics) -> (f32, f32) {
    match metrics {
        Metrics::Pixels => (800.0, 600.0),
        Metrics::Cells => (80.0, 24.0),
    }
}

fn measure(metrics: Metrics) -> Box<dyn Measure> {
    match metrics {
        Metrics::Pixels => Box::new(FixedMeasure::pixels()),
        Metrics::Cells => Box::new(CellMeasure),
    }
}

fn mods() -> Modifiers {
    Modifiers::default()
}

fn ctrl() -> Modifiers {
    Modifiers { ctrl: true, ..mods() }
}

fn meta() -> Modifiers {
    Modifiers { meta: true, ..mods() }
}

fn ctrl_shift() -> Modifiers {
    Modifiers { ctrl: true, shift: true, ..mods() }
}

fn ctrl_alt() -> Modifiers {
    Modifiers { ctrl: true, alt: true, ..mods() }
}

fn key(k: Key) -> InputEvent {
    InputEvent::Key { key: k, modifiers: mods(), repeat: false }
}

fn key_mod(k: Key, modifiers: Modifiers) -> InputEvent {
    InputEvent::Key { key: k, modifiers, repeat: false }
}

fn down(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerDown { at, button: PointerButton::Primary, modifiers: mods() }
}

fn move_to(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerMove { at, modifiers: mods() }
}

fn up(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerUp { at, button: PointerButton::Primary, modifiers: mods() }
}

fn type_char(c: char) -> [InputEvent; 2] {
    [key(Key::Char(c)), InputEvent::Text(c.to_string())]
}

fn focus_rings(output: &FrameOutput) -> Vec<Rect> {
    let color = Theme::std().colors["thing.focus"];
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

fn drawn_texts(output: &FrameOutput) -> Vec<String> {
    output
        .ir
        .ops
        .iter()
        .filter_map(|cmd| match cmd {
            RenderOp::Text { run, .. } => Some(match run {
                thing_core::render::TextRunRef::Cells { text, .. } => output.ir.cell_text(*text).unwrap().as_str().to_string(),
                thing_core::render::TextRunRef::Glyphs { glyphs, .. } => output
                    .ir
                    .glyphs(*glyphs)
                    .unwrap()
                    .iter()
                    .filter_map(|g| char::from_u32(g.id))
                    .collect(),
            }),
            _ => None,
        })
        .collect()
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
    fn new(mut state: MemState, doc: &SurfaceDocument, (metrics, scale): (Metrics, f32)) -> Self {
        state.put(&doc.provider_id, doc);
        let mut core = Core::new(Config::new(metrics, "renderer.test"), measure(metrics));
        core.show(doc.provider_id.clone(), RecordKey::new(doc.record_key()));
        let mut host = Self { core, state, ids: SeqIds::new(), metrics, scale, now: 0 };
        host.frame(vec![]);
        host
    }

    fn frame(&mut self, events: Vec<InputEvent>) -> FrameOutput {
        self.now += 1;
        let input = FrameInput { now: Timestamp(self.now), viewport: viewport(self.metrics), scale: self.scale, events };
        self.core.frame(input, Ports { state: &mut self.state, ids: &mut self.ids })
    }

    fn frame_vp(&mut self, vp: (f32, f32), events: Vec<InputEvent>) -> FrameOutput {
        self.now += 1;
        let input = FrameInput { now: Timestamp(self.now), viewport: vp, scale: self.scale, events };
        self.core.frame(input, Ports { state: &mut self.state, ids: &mut self.ids })
    }
}

fn placement(mut state: MemState, document: &SurfaceDocument, (metrics, scale): (Metrics, f32)) -> Vec<Placed> {
    state.put(&document.provider_id, document);
    let limits = Limits::default();
    let resolved = resolve(document, &state, &limits).tree.expect("resolves");
    let mut ledger = Ledger::new();
    let mut binder = Binder::new(limits);
    binder.bind(resolved, &mut state, &mut ledger);
    let tree = binder.tree(&document.record_key()).expect("bound");
    let laid = layout(tree, &LayoutFrame { viewport: viewport(metrics), scale, metrics }, measure(metrics).as_mut()).expect("lays out");
    let theme = Theme::std();
    let input = RenderInput { scale, metrics, viewport: viewport(metrics), scroll: &ScrollOffsets::default(), theme: &theme, session: Session::EMPTY };
    render(tree, &laid, &input, measure(metrics).as_mut()).placed
}

fn rect_of(placed: &[Placed], id: &str) -> Rect {
    placed.iter().find(|p| p.id.as_str() == id).unwrap_or_else(|| panic!("no node {id}")).rect
}

fn complete_latest(host: &mut Host, sent: &CommandInvocation, clear_drafts: bool) {
    let result = CommandResult::completed(sent, seq(1), None, clear_drafts, None);
    host.state.put(&ProviderId::new(PROVIDER), &result);
}

fn text_input(id: &str, initial: &str, multiline: bool, input_kind: InputKind) -> Node {
    Node::TextInput(TextInputNode {
        common: common(id),
        multiline,
        input_kind,
        placeholder: lit_text(""),
        initial: lit_text(initial),
        submit: command("go"),
    })
}

fn single_input_doc(id: &str, initial: &str, multiline: bool, input_kind: InputKind) -> SurfaceDocument {
    surface(indented("root", vec![text_input(id, initial, multiline, input_kind)]), vec![decl("go", &[id])])
}

fn two_inputs_doc(first_init: &str, second_init: &str) -> SurfaceDocument {
    surface(
        indented("root", vec![text_input("first", first_init, false, InputKind::Text), text_input("second", second_init, false, InputKind::Text)]),
        vec![decl("go", &["first"])],
    )
}

#[test]
fn undo_redo_and_coalescing() {
    let zwj = "👨\u{200d}👩\u{200d}👧";
    let cjk = "漢";
    let comb = "e\u{0301}";

    for mode in MODES {
        let doc = two_inputs_doc("init", "other");
        let placed = placement(MemState::new(), &doc, mode);
        let rect_first = rect_of(&placed, "first");
        let mut host = Host::new(MemState::new(), &doc, mode);

        // 1. Single-cluster typing coalesces into one undo step
        host.frame(vec![key(Key::Tab)]);
        let mut typing = Vec::new();
        for c in ['a', 'b', 'c'] {
            typing.extend(type_char(c));
        }
        let out = host.frame(typing);
        assert_eq!(drawn_texts(&out), vec!["initabc".to_string(), "other".to_string()], "{mode:?}");

        // Ctrl+Z undoes the whole coalesced typing run and restores None (falling back to Initial even if Initial republishes)
        let undone = host.frame(vec![key_mod(Key::Char('z'), ctrl())]);
        assert_eq!(drawn_texts(&undone), vec!["init".to_string(), "other".to_string()], "{mode:?}");

        let mut doc_v2 = two_inputs_doc("BASE", "other");
        doc_v2.version = ver(2);
        host.state.put(&doc_v2.provider_id, &doc_v2);
        let after_repub = host.frame(vec![]);
        assert_eq!(drawn_texts(&after_repub), vec!["BASE".to_string(), "other".to_string()], "no draft kept after undo past first edit {mode:?}");

        // Ctrl+Y and Ctrl+Shift+Z replay redo; typing new text clears redo
        let redone = host.frame(vec![key_mod(Key::Char('y'), ctrl())]);
        assert_eq!(drawn_texts(&redone), vec!["initabc".to_string(), "other".to_string()], "{mode:?}");
        host.frame(vec![key_mod(Key::Char('z'), ctrl())]);
        let redone_shift = host.frame(vec![key_mod(Key::Char('Z'), ctrl_shift())]);
        assert_eq!(drawn_texts(&redone_shift), vec!["initabc".to_string(), "other".to_string()], "{mode:?}");

        host.frame(vec![key_mod(Key::Char('z'), ctrl())]);
        host.frame(vec![InputEvent::Text("!".into())]);
        let no_redo = host.frame(vec![key_mod(Key::Char('y'), ctrl())]);
        assert_eq!(drawn_texts(&no_redo), vec!["BASE!".to_string(), "other".to_string()], "new edit clears redo {mode:?}");

        // 2. Backspace run coalesces; Delete run coalesces; op change, arrows, Home/End, click/drag, Tab, Submit break runs
        let doc_clean = two_inputs_doc("abcdef", "other");
        let mut h2 = Host::new(MemState::new(), &doc_clean, mode);
        h2.frame(vec![key(Key::Tab)]);
        // Two single-cluster backspaces -> "abcd" (1 undo step)
        h2.frame(vec![key(Key::Backspace), key(Key::Backspace)]);
        // Arrow Left breaks Backspace run; two Deletes -> "ab" (actually Move Left twice to index 2, then Delete twice -> "ab")
        h2.frame(vec![key(Key::Left), key(Key::Left), key(Key::Delete), key(Key::Delete)]);
        // Typing 'X' breaks Delete run; Home breaks Insert run; typing 'Y' is a new step; Tab away & back breaks run; typing 'Z' is a new step
        h2.frame(vec![InputEvent::Text("X".into()), key(Key::Home), InputEvent::Text("Y".into())]);
        h2.frame(vec![key(Key::Tab), key_mod(Key::Tab, Modifiers { shift: true, ..mods() }), InputEvent::Text("Z".into())]);
        assert_eq!(drawn_texts(&h2.frame(vec![])), vec!["YZabX".to_string(), "other".to_string()], "{mode:?}");

        // Submit breaks run
        let sub = h2.frame(vec![key(Key::Enter)]);
        assert_eq!(sub.outbound.len(), 1);
        complete_latest(&mut h2, &sub.outbound[0], false);
        h2.frame(vec![]);
        h2.frame(vec![InputEvent::Text("Q".into())]);
        assert_eq!(drawn_texts(&h2.frame(vec![])), vec!["YZQabX".to_string(), "other".to_string()], "{mode:?}");

        // Pointer click & drag preserve Edit.history and break run
        let click_mid = (rect_first.x + rect_first.w * 0.5, rect_first.y + rect_first.h * 0.5);
        h2.frame(vec![down(click_mid), move_to((rect_first.x + 1.0, click_mid.1)), up((rect_first.x + 1.0, click_mid.1))]);

        // Selection-replace Backspace/Delete do NOT coalesce with subsequent Backspace/Delete
        h2.frame(vec![
            key(Key::Home),
            key(Key::Right),
            key_mod(Key::Right, Modifiers { shift: true, ..mods() }),
            key(Key::Backspace),
            key(Key::Backspace),
        ]);
        assert_eq!(drawn_texts(&h2.frame(vec![]))[0], "QabX", "{mode:?}");
        assert_eq!(drawn_texts(&h2.frame(vec![key_mod(Key::Char('z'), ctrl())]))[0], "YQabX", "{mode:?}");
        assert_eq!(drawn_texts(&h2.frame(vec![key_mod(Key::Char('z'), ctrl())]))[0], "YZQabX", "{mode:?}");

        // Unwind step by step through each broken run
        assert_eq!(drawn_texts(&h2.frame(vec![key_mod(Key::Char('z'), ctrl())]))[0], "YZabX", "{mode:?}");
        assert_eq!(drawn_texts(&h2.frame(vec![key_mod(Key::Char('z'), ctrl())]))[0], "YabX", "{mode:?}");
        assert_eq!(drawn_texts(&h2.frame(vec![key_mod(Key::Char('z'), ctrl())]))[0], "abX", "{mode:?}");
        assert_eq!(drawn_texts(&h2.frame(vec![key_mod(Key::Char('z'), ctrl())]))[0], "ab", "{mode:?}");
        assert_eq!(drawn_texts(&h2.frame(vec![key_mod(Key::Char('z'), ctrl())]))[0], "abcd", "{mode:?}");
        assert_eq!(drawn_texts(&h2.frame(vec![key_mod(Key::Char('z'), ctrl())]))[0], "abcdef", "{mode:?}");

        // 3. Multi-byte ZWJ/CJK/combining undo, redo, and bound Initial shrinkage clamp cleanly
        let doc_mb = single_input_doc("field", &format!("ab{zwj}"), false, InputKind::Text);
        let mut h3 = Host::new(MemState::new(), &doc_mb, mode);
        h3.frame(vec![key(Key::Tab)]);
        h3.frame(vec![InputEvent::Text(cjk.into()), InputEvent::Text(comb.into())]);
        let expected_added = format!("ab{zwj}{cjk}{comb}");
        assert_eq!(drawn_texts(&h3.frame(vec![])), vec![expected_added.clone()], "{mode:?}");

        // Shrink Initial underneath while draft exists, then undo past first edit -> clamps caret without panic
        let mut doc_shrunk = single_input_doc("field", "x", false, InputKind::Text);
        doc_shrunk.version = ver(2);
        h3.state.put(&doc_shrunk.provider_id, &doc_shrunk);
        h3.frame(vec![]);
        let u_mb = h3.frame(vec![key_mod(Key::Char('z'), ctrl())]);
        assert_eq!(drawn_texts(&u_mb), vec!["x".to_string()], "{mode:?}");
        let r_mb = h3.frame(vec![key_mod(Key::Char('y'), ctrl())]);
        assert_eq!(drawn_texts(&r_mb), vec![expected_added], "{mode:?}");

        // Mid-UTF-8 / mid-grapheme shrinkage before undo past first edit clamps anchor/focus safely;
        // regrowing Initial afterward must preserve the clamped offsets instead of keeping stale (2, 4)
        let doc_mb_long = single_input_doc("field", "abcdef", false, InputKind::Text);
        let mut h4 = Host::new(MemState::new(), &doc_mb_long, mode);
        h4.frame(vec![key(Key::Tab)]);
        h4.frame(vec![
            key(Key::Home),
            key(Key::Right),
            key(Key::Right),
            key_mod(Key::Right, Modifiers { shift: true, ..mods() }),
            key_mod(Key::Right, Modifiers { shift: true, ..mods() }),
            InputEvent::Text("x".into()),
        ]);
        let mut doc_emoji = single_input_doc("field", "a😀z", false, InputKind::Text);
        doc_emoji.version = ver(2);
        h4.state.put(&doc_emoji.provider_id, &doc_emoji);
        h4.frame(vec![]);
        let u_emoji = h4.frame(vec![key_mod(Key::Char('z'), ctrl())]);
        assert_eq!(drawn_texts(&u_emoji), vec!["a😀z".to_string()], "{mode:?}");
        let mut doc_regrown = single_input_doc("field", "abcdef", false, InputKind::Text);
        doc_regrown.version = ver(3);
        h4.state.put(&doc_regrown.provider_id, &doc_regrown);
        h4.frame(vec![]);
        let typed_emoji_clamped = h4.frame(vec![InputEvent::Text("!".into())]);
        assert_eq!(drawn_texts(&typed_emoji_clamped), vec!["a!bcdef".to_string()], "{mode:?}");
    }
}

#[test]
fn history_bounds_and_lifecycle() {
    // 1. 101 separate edits retain 100 entries (oldest dropped, 100th undo stops at entry 1)
    let doc = single_input_doc("field", "base", false, InputKind::Text);
    let mut host = Host::new(MemState::new(), &doc, MODES[0]);
    host.frame(vec![key(Key::Tab)]);
    for i in 0..101 {
        // Multi-char insert (2+ chars) does not coalesce
        host.frame(vec![InputEvent::Text(format!("-{i:03}"))]);
    }
    let mut last_drawn = String::new();
    for _ in 0..105 {
        let out = host.frame(vec![key_mod(Key::Char('z'), ctrl())]);
        last_drawn = drawn_texts(&out).into_iter().next().unwrap();
    }
    assert_eq!(last_drawn, "base-000", "100th undo stops at entry 1 because entry 0 ('base') was dropped");

    // 2. Completed clear_drafts clears Drafts value and Edit.history, while newer pending edit keeps both
    let mut h_clear = Host::new(MemState::new(), &doc, MODES[0]);
    h_clear.frame(vec![key(Key::Tab), InputEvent::Text("v1".into())]);
    let sub1 = h_clear.frame(vec![key(Key::Enter)]);
    assert_eq!(sub1.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "basev1".into() }));
    // Newer edit while pending:
    h_clear.frame(vec![key(Key::Left), InputEvent::Text("2".into())]);
    complete_latest(&mut h_clear, &sub1.outbound[0], true);
    let kept = h_clear.frame(vec![]);
    assert_eq!(drawn_texts(&kept), vec!["basev21".to_string()]);
    // Undo of newer edit still works because clear_held did not match
    let undone_newer = h_clear.frame(vec![key_mod(Key::Char('z'), ctrl())]);
    assert_eq!(drawn_texts(&undone_newer), vec!["basev1".to_string()]);

    // Now submit matching draft and complete with clear_drafts: true -> clears draft AND history
    let sub2 = h_clear.frame(vec![key(Key::Enter)]);
    complete_latest(&mut h_clear, &sub2.outbound[0], true);
    let cleared = h_clear.frame(vec![]);
    assert_eq!(drawn_texts(&cleared), vec!["base".to_string()]);
    let after_undo = h_clear.frame(vec![key_mod(Key::Char('z'), ctrl())]);
    assert_eq!(drawn_texts(&after_undo), vec!["base".to_string()], "history cleared on matching clear_drafts");

    // 3. Surface Change::Delete and republish node removal drop Edit.history
    let mut h_del = Host::new(MemState::new(), &doc, MODES[0]);
    h_del.frame(vec![key(Key::Tab), InputEvent::Text("edit".into())]);
    let surf_addr = Address {
        provider: doc.provider_id.clone(),
        schema: SchemaId::new(SurfaceDocument::SCHEMA_NAME),
        key: RecordKey::new(doc.record_key()),
    };
    h_del.state.delete(&surf_addr);
    h_del.frame(vec![]);
    let mut doc_reborn = single_input_doc("field", "fresh", false, InputKind::Text);
    doc_reborn.version = ver(2);
    h_del.state.put(&doc_reborn.provider_id, &doc_reborn);
    h_del.frame(vec![]);
    let after_del_undo = h_del.frame(vec![key(Key::Tab), key_mod(Key::Char('z'), ctrl())]);
    assert_eq!(drawn_texts(&after_del_undo), vec!["fresh".to_string()]);

    let mut gone = surface(indented("root", vec![button("only", "go", 120.0, 40.0)]), vec![decl("go", &[])]);
    gone.version = ver(3);
    h_del.state.put(&gone.provider_id, &gone);
    h_del.frame(vec![]);
    let mut back = single_input_doc("field", "readded", false, InputKind::Text);
    back.version = ver(4);
    h_del.state.put(&back.provider_id, &back);
    h_del.frame(vec![]);
    // Edit before removal was already absent; verify removing a node drops its history cleanly
    h_del.frame(vec![key(Key::Tab), InputEvent::Text("12".into())]);
    let mut gone2 = gone.clone();
    gone2.version = ver(5);
    h_del.state.put(&gone2.provider_id, &gone2);
    h_del.frame(vec![]);
    let mut back2 = single_input_doc("field", "readded", false, InputKind::Text);
    back2.version = ver(6);
    h_del.state.put(&back2.provider_id, &back2);
    h_del.frame(vec![]);
    let after_remove_undo = h_del.frame(vec![key(Key::Tab), key_mod(Key::Char('z'), ctrl())]);
    assert_eq!(drawn_texts(&after_remove_undo), vec!["readded".to_string()]);

    // 4. TextInput -> non-TextInput kind change (focused, unfocused, focus-evicted) drops Edit.history
    let two = two_inputs_doc("a", "b");
    let mut h_kind = Host::new(MemState::new(), &two, MODES[0]);
    // Edit both `first` and `second`, leave focus on `first` (so `second` is unfocused)
    h_kind.frame(vec![key(Key::Tab), InputEvent::Text("1".into())]);
    h_kind.frame(vec![key(Key::Tab), InputEvent::Text("2".into())]);
    h_kind.frame(vec![key_mod(Key::Tab, Modifiers { shift: true, ..mods() })]);

    // Turn `first` (focused) into disabled Button (evicts focus) AND `second` (unfocused) into Text
    let mut disabled_btn = button("first", "go", 120.0, 40.0);
    if let Node::Button(b) = &mut disabled_btn {
        b.enabled = lit_bool(false);
    }
    let mut kind_changed = surface(
        indented("root", vec![disabled_btn, text("second", "b")]),
        vec![decl("go", &[])],
    );
    kind_changed.version = ver(2);
    h_kind.state.put(&kind_changed.provider_id, &kind_changed);
    h_kind.frame(vec![]);

    // Turn both back into TextInputs: history on both must be gone (Ctrl+Z does not undo "1" or "2")
    let mut restored_two = two_inputs_doc("a", "b");
    restored_two.version = ver(3);
    h_kind.state.put(&restored_two.provider_id, &restored_two);
    h_kind.frame(vec![]);
    let u_first = h_kind.frame(vec![key(Key::Tab), key_mod(Key::Char('z'), ctrl())]);
    assert_eq!(drawn_texts(&u_first)[0], "a1", "focused/evicted kind change dropped Edit.history");
    let u_second = h_kind.frame(vec![key(Key::Tab), key_mod(Key::Char('z'), ctrl())]);
    assert_eq!(drawn_texts(&u_second)[1], "b2", "unfocused kind change dropped Edit.history");

    // 5. Number-kind TextInput undo restores prior valid number so Submit succeeds
    let num_doc = single_input_doc("field", "42", false, InputKind::Number);
    let mut h_num = Host::new(MemState::new(), &num_doc, MODES[0]);
    h_num.frame(vec![key(Key::Tab), InputEvent::Text("bad".into())]);
    let refused = h_num.frame(vec![key(Key::Enter)]);
    assert!(refused.outbound.is_empty());
    h_num.frame(vec![key_mod(Key::Char('z'), ctrl())]);
    let ok = h_num.frame(vec![key(Key::Enter)]);
    assert_eq!(ok.outbound.len(), 1);
    assert_eq!(ok.outbound[0].captured[0].value, InputValue::Number(NumberValue { value: 42.0 }));
}

#[test]
fn clipboard_and_paste() {
    for mode in MODES {
        let doc = two_inputs_doc("hello world", "second");
        let placed = placement(MemState::new(), &doc, mode);
        let rect_first = rect_of(&placed, "first");
        let mut host = Host::new(MemState::new(), &doc, mode);

        // Pointer-focus first with empty selection: Ctrl+C / Ctrl+Insert / Ctrl+X return None without
        // showing focus ring or populating FrameOutput.clipboard
        let click_at = (rect_first.x + rect_first.w * 0.5, rect_first.y + rect_first.h * 0.5);
        host.frame(vec![down(click_at), up(click_at)]);
        for empty_key in [
            key_mod(Key::Char('c'), ctrl()),
            key_mod(Key::Insert, ctrl()),
            key_mod(Key::Char('x'), ctrl()),
        ] {
            let out = host.frame(vec![empty_key]);
            assert_eq!(out.clipboard, None, "{mode:?}");
            assert!(focus_rings(&out).is_empty(), "empty copy/cut must not show focus ring {mode:?}");
            assert_eq!(drawn_texts(&out)[0], "hello world", "{mode:?}");
        }

        // Select "world" via Ctrl+Shift+Left and copy with Ctrl+C and Ctrl+Insert (does not alter text or history)
        host.frame(vec![key(Key::End), key_mod(Key::Left, ctrl_shift())]);
        let copy_c = host.frame(vec![key_mod(Key::Char('c'), ctrl())]);
        assert_eq!(copy_c.clipboard.as_deref(), Some("world"), "{mode:?}");
        assert_eq!(drawn_texts(&copy_c)[0], "hello world", "{mode:?}");

        // Next frame has clipboard == None (nothing cached across frames)
        let next_frame = host.frame(vec![]);
        assert_eq!(next_frame.clipboard, None, "{mode:?}");

        let copy_ins = host.frame(vec![key_mod(Key::Insert, meta())]);
        assert_eq!(copy_ins.clipboard.as_deref(), Some("world"), "{mode:?}");

        // Multiple copies in same frame: last non-empty wins; trailing empty-selection Ctrl+C does NOT overwrite!
        let same_frame = host.frame(vec![
            key_mod(Key::Char('c'), ctrl()),
            key(Key::Home),
            key_mod(Key::Right, ctrl_shift()),
            key_mod(Key::Char('c'), ctrl()),
            key(Key::Right),
            key_mod(Key::Char('c'), ctrl()),
        ]);
        assert_eq!(same_frame.clipboard.as_deref(), Some("hello"), "{mode:?}");

        // Ctrl+Alt (AltGr) chords do NOT trigger copy, cut, undo, or redo
        let altgr = host.frame(vec![
            key_mod(Key::Char('a'), ctrl()),
            key_mod(Key::Char('c'), ctrl_alt()),
            key_mod(Key::Char('x'), ctrl_alt()),
            key_mod(Key::Char('z'), ctrl_alt()),
            key_mod(Key::Char('y'), ctrl_alt()),
            key_mod(Key::Insert, ctrl_alt()),
        ]);
        assert_eq!(altgr.clipboard, None, "{mode:?}");
        assert_eq!(drawn_texts(&altgr)[0], "hello world", "{mode:?}");

        // Ctrl+X cuts selection in one non-coalescing undo step
        let cut_out = host.frame(vec![
            key(Key::End),
            key_mod(Key::Left, ctrl_shift()),
            key_mod(Key::Char('x'), ctrl()),
        ]);
        assert_eq!(cut_out.clipboard.as_deref(), Some("world"), "{mode:?}");
        assert_eq!(drawn_texts(&cut_out)[0], "hello ", "{mode:?}");

        // Typing after cut does NOT coalesce into cut; Ctrl+Z undoes typing first, then undoes cut
        host.frame(vec![InputEvent::Text("!".into())]);
        assert_eq!(drawn_texts(&host.frame(vec![]))[0], "hello !", "{mode:?}");
        assert_eq!(drawn_texts(&host.frame(vec![key_mod(Key::Char('z'), ctrl())]))[0], "hello ", "{mode:?}");
        let after_undo_cut = host.frame(vec![key_mod(Key::Char('z'), ctrl())]);
        assert_eq!(drawn_texts(&after_undo_cut)[0], "hello world", "{mode:?}");
        assert_eq!(after_undo_cut.clipboard, None, "{mode:?}");

        // Delete immediately after Ctrl+X (no cursor move in between) must NOT coalesce into cut
        let cut_prefix = host.frame(vec![
            key(Key::Home),
            key_mod(Key::Right, ctrl_shift()),
            key_mod(Key::Char('x'), ctrl()),
        ]);
        assert_eq!(cut_prefix.clipboard.as_deref(), Some("hello"), "{mode:?}");
        assert_eq!(drawn_texts(&cut_prefix)[0], " world", "{mode:?}");
        let del_after_cut = host.frame(vec![key(Key::Delete)]);
        assert_eq!(drawn_texts(&del_after_cut)[0], "world", "{mode:?}");
        assert_eq!(drawn_texts(&host.frame(vec![key_mod(Key::Char('z'), ctrl())]))[0], " world", "Delete after Ctrl+X must be its own undo step {mode:?}");
        assert_eq!(drawn_texts(&host.frame(vec![key_mod(Key::Char('z'), ctrl())]))[0], "hello world", "{mode:?}");

        // Ctrl+V and Shift+Insert Key events do nothing; InputEvent::Text paste inserts sanitized text in one undo step
        let key_paste = host.frame(vec![
            key(Key::End),
            key_mod(Key::Char('v'), ctrl()),
            key_mod(Key::Insert, Modifiers { shift: true, ..mods() }),
        ]);
        assert_eq!(drawn_texts(&key_paste)[0], "hello world", "{mode:?}");

        let pasted = host.frame(vec![InputEvent::Text("\r\n!\x1b?".into())]);
        assert_eq!(drawn_texts(&pasted)[0], "hello world!?", "{mode:?}");
        let undo_paste = host.frame(vec![key_mod(Key::Char('z'), ctrl())]);
        assert_eq!(drawn_texts(&undo_paste)[0], "hello world", "{mode:?}");
    }
}

#[test]
fn compose_guard_and_view_parity() {
    // 1. DOM 229 guard blocks Ctrl+Z, Ctrl+Y, Ctrl+Shift+Z, Ctrl+C, Ctrl+X, Ctrl+Insert while Compose is active;
    //    IME commit creates one non-coalescing undo step
    let doc = single_input_doc("field", "ab", false, InputKind::Text);
    let mut host = Host::new(MemState::new(), &doc, MODES[0]);
    host.frame(vec![key(Key::Tab)]);
    host.frame(vec![key_mod(Key::Char('a'), ctrl())]); // select "ab"
    host.frame(vec![InputEvent::Compose { text: "か".into(), cursor: None }]);

    let during_compose = host.frame(vec![
        key_mod(Key::Char('c'), ctrl()),
        key_mod(Key::Insert, ctrl()),
        key_mod(Key::Char('x'), ctrl()),
        key_mod(Key::Char('z'), ctrl()),
        key_mod(Key::Char('y'), ctrl()),
        key_mod(Key::Char('Z'), ctrl_shift()),
    ]);
    assert_eq!(during_compose.clipboard, None);
    assert_eq!(drawn_texts(&during_compose), vec!["かab".to_string()]);

    // Single-cluster IME commit while composing creates one non-coalescing undo step
    let committed = host.frame(vec![InputEvent::Text("か".into())]);
    assert_eq!(drawn_texts(&committed), vec!["か".to_string()]);
    // Follow immediately with single-cluster typing "x": must NOT coalesce with IME commit
    let typed = host.frame(vec![InputEvent::Text("x".into())]);
    assert_eq!(drawn_texts(&typed), vec!["かx".to_string()]);
    assert_eq!(drawn_texts(&host.frame(vec![key_mod(Key::Char('z'), ctrl())])), vec!["か".to_string()]);
    assert_eq!(drawn_texts(&host.frame(vec![key_mod(Key::Char('z'), ctrl())])), vec!["ab".to_string()]);

    // 2. Ctrl+Z and Ctrl+X shrinking overflowing text pull back Edit.view and update FrameOutput.ime across Pixels (1.0/1.5) and Cells (CellMeasure),
    //    and scrolling while typing does NOT break the active typing coalescing run!
    for mode in MODES {
        let vp = match mode.0 {
            Metrics::Pixels => (120.0, 200.0),
            Metrics::Cells => (16.0, 10.0),
        };
        let overflow_doc = single_input_doc("field", "", false, InputKind::Text);
        let mut h = Host::new(MemState::new(), &overflow_doc, mode);
        h.frame_vp(vp, vec![key(Key::Tab)]);

        // Type enough single characters one by one to overflow the narrow box and trigger Edit.view scrolling
        let mut last_out = h.frame_vp(vp, vec![]);
        for ch in "abcdefghijklmnopqrstuvwxyz0123456789".chars() {
            last_out = h.frame_vp(vp, type_char(ch).into());
        }
        let ime_long = last_out.ime.clone().expect("focused ime");
        assert!(ime_long.window.text.len() > 30, "{mode:?}");

        // Single Ctrl+Z undoes ALL 36 typed characters at once (Edit.view scroll did NOT fragment the typing run!)
        let after_undo = h.frame_vp(vp, vec![key_mod(Key::Char('z'), ctrl())]);
        assert_eq!(drawn_texts(&after_undo), vec![String::new()], "scroll during typing must not break run {mode:?}");
        let ime_short = after_undo.ime.clone().expect("focused ime after undo");
        assert!(ime_short.caret.x < ime_long.caret.x, "caret pulled back after undo {mode:?}");
        assert_eq!(ime_short.window.text, "", "{mode:?}");

        // Redo then paste long text, select most of it, and Ctrl+X cut: view pulls back & IME updates
        h.frame_vp(vp, vec![key_mod(Key::Char('y'), ctrl())]);
        let before_cut = h.frame_vp(vp, vec![]);
        let ime_before_cut = before_cut.ime.clone().expect("ime before cut");
        let after_cut = h.frame_vp(vp, vec![
            key(Key::Home),
            key_mod(Key::Right, Modifiers { shift: true, ..mods() }),
            key_mod(Key::Right, Modifiers { shift: true, ..mods() }),
            key_mod(Key::End, Modifiers { ctrl: true, shift: true, ..mods() }),
        ]);
        // Now select from index 2 to end? Wait: Ctrl+End with shift moves from current focus (2) to end, keeping anchor at 0?
        // Actually Home -> anchor=0, focus=0; Shift+Right x2 -> anchor=0, focus=2; Shift+Right without Home, or Home -> Right -> Right -> Ctrl+Shift+End:
        let _ = after_cut;
        let cut_res = h.frame_vp(vp, vec![
            key(Key::Home),
            key(Key::Right),
            key(Key::Right),
            key_mod(Key::End, ctrl_shift()),
            key_mod(Key::Char('x'), ctrl()),
        ]);
        assert_eq!(cut_res.clipboard.as_deref(), Some("cdefghijklmnopqrstuvwxyz0123456789"), "{mode:?}");
        assert_eq!(drawn_texts(&cut_res), vec!["ab".to_string()], "{mode:?}");
        let ime_after_cut = cut_res.ime.clone().expect("ime after cut");
        assert!(ime_after_cut.caret.x < ime_before_cut.caret.x, "caret pulled back after cut {mode:?}");
        assert_eq!(ime_after_cut.window.text, "ab", "{mode:?}");
    }
}
