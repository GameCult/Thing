//! TextInput editing, selection, sanitization, IME composition lifecycle, focus loss,
//! keyboard edit/nav chords, repeat, Submit and pending drafts through `Core::frame`.

mod support;

use support::*;
use thing_contract::*;
use thing_core::bind::Binder;
use thing_core::diagnostic::Code;
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton};
use thing_core::layout::{LayoutFrame, Metrics, Rect, layout};
use thing_core::port::{Address, Ledger};
use thing_core::render::{FillPaint, Placed, RenderInput, RenderOp, ScrollOffsets, Session, TextRunRef, render};
use thing_core::resolve::{Limits, resolve};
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

fn key_mod(k: Key, modifiers: Modifiers) -> InputEvent {
    InputEvent::Key { key: k, modifiers, repeat: false }
}

fn key_rep(k: Key) -> InputEvent {
    InputEvent::Key { key: k, modifiers: mods(), repeat: true }
}

fn down(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerDown { at, button: PointerButton::Primary, modifiers: mods() }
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
                TextRunRef::Cells { text, .. } => output.ir.cell_text(*text).unwrap().as_str().to_string(),
                TextRunRef::Glyphs { glyphs, .. } => output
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

fn single_input_doc(id: &str, initial: &str, multiline: bool, input_kind: InputKind) -> SurfaceDocument {
    let ti = Node::TextInput(TextInputNode {
        common: common(id),
        multiline,
        input_kind,
        placeholder: lit_text("empty"),
        initial: lit_text(initial),
        submit: command("go"),
    });
    surface(indented("root", vec![ti]), vec![decl("go", &[id])])
}

fn two_inputs_and_button_doc() -> SurfaceDocument {
    let first = Node::TextInput(TextInputNode {
        common: common("first"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("one"),
        submit: command("go"),
    });
    let second = Node::TextInput(TextInputNode {
        common: common("second"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("two"),
        submit: command("go"),
    });
    surface(indented("root", vec![first, second, button("btn", "go", 160.0, 48.0)]), vec![decl("go", &["first"]), decl("dismiss", &[])])
}

fn placement(mut state: MemState, document: &SurfaceDocument, (metrics, scale): (Metrics, f32)) -> Vec<Placed> {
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
    render(tree, &laid, &input, &mut measure(metrics)).placed
}

fn rect_of(placed: &[Placed], id: &str) -> Rect {
    placed.iter().find(|p| p.id.as_str() == id).unwrap_or_else(|| panic!("no node {id}")).rect
}

fn first_text_y(output: &FrameOutput) -> f32 {
    output
        .ir
        .ops
        .iter()
        .find_map(|cmd| match cmd {
            RenderOp::Text { origin, .. } => Some(origin.1),
            _ => None,
        })
        .expect("a drawn text")
}

fn complete_latest(host: &mut Host, sent: &CommandInvocation, clear_drafts: bool) {
    let result = CommandResult::completed(sent, seq(1), None, clear_drafts, None);
    host.state.put(&ProviderId::new(PROVIDER), &result);
}

#[test]
fn type_move_select_delete_across_clusters_and_words() {
    let zwj = "👨\u{200d}👩\u{200d}👧";
    let cjk = "漢";
    let comb = "e\u{0301}";
    for mode in MODES {
        let doc = single_input_doc("field", "", false, InputKind::Text);
        let mut host = Host::new(MemState::new(), &doc, mode);
        host.frame(vec![key(Key::Tab)]);

        // Type ZWJ + CJK + combining mark; Backspace removes exactly one cluster at a time
        let typed = format!("{zwj}{cjk}{comb}");
        let out = host.frame(vec![InputEvent::Text(typed.clone())]);
        assert_eq!(drawn_texts(&out), vec![typed.clone()], "{mode:?}");

        let out_bs1 = host.frame(vec![key(Key::Backspace)]);
        assert_eq!(drawn_texts(&out_bs1), vec![format!("{zwj}{cjk}")], "{mode:?}");

        // Move Left past CJK, Delete removes CJK, leaving ZWJ; Backspace at 0 does nothing; Delete at end does nothing
        host.frame(vec![key(Key::Left), key(Key::Delete)]);
        let sub1 = host.frame(vec![key(Key::Enter)]);
        assert_eq!(sub1.outbound[0].captured[0].value, InputValue::Text(TextValue { value: zwj.into() }), "{mode:?}");
        complete_latest(&mut host, &sub1.outbound[0], false);
        host.frame(vec![]);

        // Home then Backspace does nothing; End then Delete does nothing; Shift+Left selects ZWJ and replaces it
        let out_noop = host.frame(vec![key(Key::Home), key(Key::Backspace), key(Key::End), key(Key::Delete)]);
        assert_eq!(drawn_texts(&out_noop), vec![zwj.to_string()], "{mode:?}");

        let out_repl = host.frame(vec![
            key_mod(Key::Left, Modifiers { shift: true, ..mods() }),
            InputEvent::Text("hello, world!".into()),
        ]);
        assert_eq!(drawn_texts(&out_repl), vec!["hello, world!".to_string()], "{mode:?}");

        // Left/Right with a selection collapse to its edge instead of moving past
        // Select "world!" from end (7..13), Left collapses to 7 (before "world!"), Insert "big " -> "hello, big world!"
        let ctrl_left = key_mod(Key::Left, Modifiers { ctrl: true, ..mods() });
        let ctrl_shift_left = key_mod(Key::Left, Modifiers { ctrl: true, shift: true, ..mods() });
        host.frame(vec![
            ctrl_left.clone(),
            key_mod(Key::Right, Modifiers { shift: true, ..mods() }),
            key(Key::Left),
            InputEvent::Text("big ".into()),
        ]);
        let sub2 = host.frame(vec![key(Key::Enter)]);
        assert_eq!(sub2.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "hello, big world!".into() }), "{mode:?}");
        complete_latest(&mut host, &sub2.outbound[0], false);
        host.frame(vec![]);

        // Word move & word delete skip punctuation and spaces: from End, Ctrl+Shift+Left selects "world!", Backspace removes it, Ctrl+Left moves to "big", Alt+Backspace removes "hello, "
        host.frame(vec![key(Key::End), ctrl_shift_left, key(Key::Backspace)]);
        host.frame(vec![ctrl_left, key_mod(Key::Backspace, Modifiers { alt: true, ..mods() })]);
        // Ctrl+Right moves to end of "big", Alt+Right moves to end of " ", Ctrl+Delete & Alt+Delete remove words forward
        host.frame(vec![
            key(Key::Home),
            key_mod(Key::Right, Modifiers { ctrl: true, ..mods() }),
            InputEvent::Text(" foo bar baz".into()),
            key(Key::Home),
            key_mod(Key::Right, Modifiers { alt: true, ..mods() }),
            key_mod(Key::Delete, Modifiers { ctrl: true, ..mods() }),
            key_mod(Key::Delete, Modifiers { alt: true, ..mods() }),
        ]);
        let sub3 = host.frame(vec![key(Key::Enter)]);
        assert_eq!(sub3.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "big baz ".into() }), "{mode:?}");
    }
}

#[test]
fn insert_sanitization_and_number_kind_text_draft() {
    // Single-line strips terminators and drops controls other than tab
    let sl_doc = single_input_doc("field", "", false, InputKind::Text);
    let mut sl_host = Host::new(MemState::new(), &sl_doc, MODES[0]);
    sl_host.frame(vec![key(Key::Tab)]);
    sl_host.frame(vec![InputEvent::Text("a\nb\rc\r\nd\x00\x1b\td".into())]);
    let sl_sub = sl_host.frame(vec![key(Key::Enter)]);
    assert_eq!(sl_sub.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "abcd\td".into() }));

    // Multiline keeps \n, normalizes \r\n and \r, drops controls other than \t and \n
    let ml_doc = single_input_doc("field", "", true, InputKind::Text);
    let mut ml_host = Host::new(MemState::new(), &ml_doc, MODES[0]);
    ml_host.frame(vec![key(Key::Tab)]);
    ml_host.frame(vec![InputEvent::Text("a\r\nb\rc\x00\x07\td".into())]);
    let ml_sub = ml_host.frame(vec![key_mod(Key::Enter, Modifiers { ctrl: true, ..mods() })]);
    assert_eq!(ml_sub.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "a\nb\nc\td".into() }));

    // Number-kind TextInput accepts any text and shows it, while unparsable value produces CaptureUnavailable on Submit
    let num_doc = single_input_doc("num", "12", false, InputKind::Number);
    let mut num_host = Host::new(MemState::new(), &num_doc, MODES[0]);
    num_host.frame(vec![key(Key::Tab)]);
    let typed = num_host.frame(vec![InputEvent::Text("abc".into())]);
    assert_eq!(drawn_texts(&typed), vec!["12abc".to_string()]);
    let bad_sub = num_host.frame(vec![key(Key::Enter)]);
    assert!(bad_sub.outbound.is_empty());
    assert_eq!(bad_sub.diagnostics.len(), 1);
    assert_eq!(bad_sub.diagnostics[0].code, Code::CaptureUnavailable);
    assert_eq!(bad_sub.diagnostics[0].node.as_ref().map(NodeId::as_str), Some("num"));

    // Replacing with a valid number parses and submits
    num_host.frame(vec![key_mod(Key::Char('a'), Modifiers { ctrl: true, ..mods() }), InputEvent::Text("42.5".into())]);
    let ok_sub = num_host.frame(vec![key(Key::Enter)]);
    assert_eq!(ok_sub.outbound[0].captured[0].value, InputValue::Number(NumberValue { value: 42.5 }));
}

#[test]
fn compose_lifecycle_update_cancel_and_selection_replace() {
    let doc = single_input_doc("field", "abcd", false, InputKind::Text);
    let mut host = Host::new(MemState::new(), &doc, MODES[0]);
    host.frame(vec![key(Key::Tab)]);

    // Compose update splices preedit into display without rewriting committed text
    let up1 = host.frame(vec![InputEvent::Compose { text: "k".into(), cursor: Some((1, 1)) }]);
    let up2 = host.frame(vec![InputEvent::Compose { text: "か".into(), cursor: Some((99, 1)) }]); // out-of-range/mid-cluster cursor clamped
    assert_eq!(drawn_texts(&up1), vec!["abcdk".to_string()]);
    assert_eq!(drawn_texts(&up2), vec!["abcdか".to_string()]);

    // Cancel composition with empty text: committed value stays "abcd", keys act again
    host.frame(vec![InputEvent::Compose { text: String::new(), cursor: None }]);
    let sub1 = host.frame(vec![key(Key::Enter)]);
    assert_eq!(sub1.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "abcd".into() }));
    complete_latest(&mut host, &sub1.outbound[0], false);
    host.frame(vec![]);

    // Select "bc" (1..3): start Compose, update Compose, committed text and selection remain untouched until Text commits
    host.frame(vec![
        key(Key::Home),
        key(Key::Right),
        key_mod(Key::Right, Modifiers { shift: true, ..mods() }),
        key_mod(Key::Right, Modifiers { shift: true, ..mods() }),
        InputEvent::Compose { text: "か".into(), cursor: Some((0, 3)) },
    ]);
    let during = host.frame(vec![InputEvent::Compose { text: "漢".into(), cursor: Some((2, 2)) }]);
    assert_eq!(drawn_texts(&during), vec!["a漢bcd".to_string()]);

    // Commit replaces the selection ("bc" -> "漢") -> "a漢d"
    let committed = host.frame(vec![InputEvent::Text("漢".into())]);
    assert_eq!(drawn_texts(&committed), vec!["a漢d".to_string()]);
    let sub2 = host.frame(vec![key(Key::Enter)]);
    assert_eq!(sub2.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "a漢d".into() }));
}

#[test]
fn all_keys_ignored_while_composing_even_inside_modal() {
    let modal_doc = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![
                button("behind", "behind", 160.0, 48.0),
                overlay(
                    "modal",
                    true,
                    vec![
                        Node::TextInput(TextInputNode {
                            common: common("mfield"),
                            multiline: true,
                            input_kind: InputKind::Text,
                            placeholder: lit_text(""),
                            initial: lit_text("xy"),
                            submit: command("go"),
                        }),
                        button("cancel", "cancel", 160.0, 48.0),
                    ],
                ),
            ],
        ),
        vec![decl("behind", &[]), decl("go", &["mfield"]), decl("cancel", &[]), decl("dismiss", &[])],
    );
    let mut host = Host::new(MemState::new(), &modal_doc, MODES[0]);
    // Modal starts focused on mfield; start composition
    host.frame(vec![InputEvent::Compose { text: "あ".into(), cursor: Some((3, 3)) }]);

    // Every Key event must be ignored while composing
    let ignored = host.frame(vec![
        key(Key::Backspace),
        key(Key::Left),
        key(Key::Right),
        key(Key::Home),
        key(Key::End),
        key(Key::Enter),
        key(Key::Escape),
        key(Key::Tab),
        key_mod(Key::Char('a'), Modifiers { ctrl: true, ..mods() }),
        key_mod(Key::Enter, Modifiers { ctrl: true, ..mods() }),
    ]);
    assert!(ignored.outbound.is_empty(), "Escape, Tab, and Ctrl+Enter must not fire while composing");
    assert_eq!(drawn_texts(&ignored), vec!["xyあ".to_string()]);

    // End composition -> now keys act again (Backspace deletes 'y', Ctrl+Enter submits "x")
    host.frame(vec![InputEvent::Compose { text: String::new(), cursor: None }]);
    let after = host.frame(vec![
        key(Key::Backspace),
        key_mod(Key::Enter, Modifiers { ctrl: true, ..mods() }),
    ]);
    assert_eq!(after.outbound.len(), 1);
    assert_eq!(after.outbound[0].command.as_str(), "go");
    assert_eq!(after.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "x".into() }));
}

#[test]
fn repeat_chords_focus_visible_and_key_scroll_fallthrough() {
    let ti = Node::TextInput(TextInputNode {
        common: common("field"),
        multiline: true,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("abcd"),
        submit: command("go"),
    });
    let pane = column("pane", Some((240.0, 120.0)), Overflow::Scroll, vec![ti, fixed("pad", 240.0, 400.0)]);
    let doc = surface(column("root", None, Overflow::Visible, vec![pane]), vec![decl("go", &["field"])]);

    let placed = placement(MemState::new(), &doc, MODES[0]);
    let rect = rect_of(&placed, "field");
    let mut host = Host::new(MemState::new(), &doc, MODES[0]);
    // Click near right edge of TextInput -> caret lands at end, focus ring hidden (visible = false)
    let clicked = host.frame(vec![down((rect.x + rect.w - 4.0, rect.y + 2.0))]);
    assert!(focus_rings(&clicked).is_empty());

    // Edit/nav key turns focus.visible = true; held Backspace/Left/multiline Enter repeat
    let moved = host.frame(vec![key_rep(Key::Left), key_rep(Key::Backspace)]);
    assert_eq!(focus_rings(&moved).len(), 1, "edit key must show focus ring");
    assert_eq!(drawn_texts(&moved), vec!["abd".to_string()]);

    // Held multiline Enter repeats inserting \n
    host.frame(vec![key(Key::End), key_rep(Key::Enter), key_rep(Key::Enter)]);
    // Held Ctrl+Enter Submit ignores repeat (only first non-repeat submits)
    let sub = host.frame(vec![
        key_mod(Key::Enter, Modifiers { ctrl: true, ..mods() }),
        InputEvent::Key { key: Key::Enter, modifiers: Modifiers { ctrl: true, ..mods() }, repeat: true },
    ]);
    assert_eq!(sub.outbound.len(), 1);
    assert_eq!(sub.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "abd\n\n".into() }));
    complete_latest(&mut host, &sub.outbound[0], false);
    host.frame(vec![]);

    // Ctrl+Home / Ctrl+End / Meta+A
    host.frame(vec![
        key_mod(Key::Home, Modifiers { ctrl: true, ..mods() }),
        InputEvent::Text("Z".into()),
        key_mod(Key::End, Modifiers { ctrl: true, ..mods() }),
        InputEvent::Text("W".into()),
    ]);
    let s2 = host.frame(vec![key_mod(Key::Enter, Modifiers { meta: true, ..mods() })]);
    assert_eq!(s2.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "Zabd\n\nW".into() }));
    complete_latest(&mut host, &s2.outbound[0], false);
    host.frame(vec![]);
    host.frame(vec![key_mod(Key::Char('a'), Modifiers { meta: true, ..mods() }), InputEvent::Text("only".into())]);
    let s3 = host.frame(vec![key_mod(Key::Enter, Modifiers { ctrl: true, ..mods() })]);
    assert_eq!(s3.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "only".into() }));

    // Plain Key::Char('a') + Text("a") on non-empty text appends rather than triggering SelectAll; Ctrl/Alt/Meta+Enter on single-line do not submit
    let sl_doc = single_input_doc("field", "xyz", false, InputKind::Text);
    let mut sl_host2 = Host::new(MemState::new(), &sl_doc, MODES[0]);
    sl_host2.frame(vec![key(Key::Tab)]);
    let sl_check = sl_host2.frame(vec![
        key(Key::Char('a')),
        InputEvent::Text("a".into()),
        key_mod(Key::Enter, Modifiers { ctrl: true, ..mods() }),
        key_mod(Key::Enter, Modifiers { alt: true, ..mods() }),
        key_mod(Key::Enter, Modifiers { meta: true, ..mods() }),
        key_mod(Key::Left, Modifiers { meta: true, ..mods() }),
        key_mod(Key::Right, Modifiers { meta: true, ..mods() }),
        key_mod(Key::Backspace, Modifiers { meta: true, ..mods() }),
        key_mod(Key::Delete, Modifiers { meta: true, ..mods() }),
        key_mod(Key::Home, Modifiers { alt: true, ..mods() }),
        key_mod(Key::Home, Modifiers { meta: true, ..mods() }),
        key_mod(Key::End, Modifiers { alt: true, ..mods() }),
        key_mod(Key::End, Modifiers { meta: true, ..mods() }),
    ]);
    assert!(sl_check.outbound.is_empty());
    assert_eq!(drawn_texts(&sl_check), vec!["xyza".to_string()]);
    // Also verify Alt+Home/Meta+Home/Meta+Left did not move caret from end, and Meta+Right/Alt+End/Meta+End/Meta+Delete do not act from Home
    let after_bs = sl_host2.frame(vec![key(Key::Backspace)]);
    assert_eq!(drawn_texts(&after_bs), vec!["xyz".to_string()]);
    let after_home_guards = sl_host2.frame(vec![
        key(Key::Home),
        key_mod(Key::Right, Modifiers { meta: true, ..mods() }),
        key_mod(Key::End, Modifiers { alt: true, ..mods() }),
        key_mod(Key::End, Modifiers { meta: true, ..mods() }),
        key_mod(Key::Home, Modifiers { ctrl: true, alt: true, ..mods() }),
        key_mod(Key::End, Modifiers { ctrl: true, alt: true, ..mods() }),
        key_mod(Key::Delete, Modifiers { meta: true, ..mods() }),
        key(Key::Delete),
    ]);
    assert_eq!(drawn_texts(&after_home_guards), vec!["yz".to_string()]);

    // Ctrl+Alt+Home and Ctrl+Alt+End are ignored even from the middle of text (never execute Document move)
    let mut guard_host = Host::new(MemState::new(), &single_input_doc("field", "abcdef", false, InputKind::Text), MODES[0]);
    guard_host.frame(vec![key(Key::Tab), key(Key::Home), key(Key::Right), key(Key::Right)]);
    let guarded = guard_host.frame(vec![
        key_mod(Key::Home, Modifiers { ctrl: true, alt: true, ..mods() }),
        key_mod(Key::End, Modifiers { ctrl: true, alt: true, ..mods() }),
        InputEvent::Text("X".into()),
    ]);
    assert_eq!(drawn_texts(&guarded), vec!["abXcdef".to_string()]);

    // Multiline consumes Up/Down/PageUp/PageDown without scrolling the enclosing pane
    let ml_before_y = first_text_y(&host.frame(vec![]));
    let ml_after_y = first_text_y(&host.frame(vec![
        key(Key::Up),
        key(Key::Down),
        key(Key::PageUp),
        key(Key::PageDown),
    ]));
    assert_eq!(ml_after_y, ml_before_y, "multiline TextInput must consume vertical nav keys");

    // Alt+Enter on multiline neither submits nor inserts a newline
    let ml_check = host.frame(vec![key_mod(Key::Enter, Modifiers { alt: true, ..mods() })]);
    assert!(ml_check.outbound.is_empty());
    assert_eq!(drawn_texts(&ml_check), vec!["only".to_string()]);

    // Single-line Down / PageDown fall through to key scroll
    let sl_ti = Node::TextInput(TextInputNode {
        common: common("field"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("abcd"),
        submit: command("go"),
    });
    let sl_pane = column("pane", Some((240.0, 120.0)), Overflow::Scroll, vec![sl_ti, fixed("pad", 240.0, 400.0)]);
    let sl_scroll_doc = surface(column("root", None, Overflow::Visible, vec![sl_pane]), vec![decl("go", &["field"])]);
    let mut sl_scroll_host = Host::new(MemState::new(), &sl_scroll_doc, MODES[0]);
    sl_scroll_host.frame(vec![key(Key::Tab)]);
    let before_y = first_text_y(&sl_scroll_host.frame(vec![]));
    let after_y = first_text_y(&sl_scroll_host.frame(vec![key(Key::Down), key(Key::PageDown)]));
    assert!(after_y < before_y, "Down/PageDown on single-line TextInput should scroll enclosing container");
}

#[test]
fn one_insert_per_typed_char_never_from_key_char() {
    let doc = single_input_doc("field", "", false, InputKind::Text);
    let mut host = Host::new(MemState::new(), &doc, MODES[0]);
    host.frame(vec![key(Key::Tab)]);

    // Key::Char alone inserts nothing; Key::Char followed by Text inserts once; Ctrl+B chord inserts nothing
    let out = host.frame(vec![
        key(Key::Char('z')),
        key(Key::Char('a')),
        InputEvent::Text("a".into()),
        key_mod(Key::Char('b'), Modifiers { ctrl: true, ..mods() }),
    ]);
    assert_eq!(drawn_texts(&out), vec!["a".to_string()]);
}

#[test]
fn submit_pending_edit_keeps_newer_draft_and_confirming_blocks_typing_and_keys() {
    let mut doc = single_input_doc("field", "v1", false, InputKind::Text);
    doc.commands[0].confirm = Some("Send?".into());
    let mut host = Host::new(MemState::new(), &doc, MODES[0]);
    host.frame(vec![key(Key::Tab)]);

    // Confirming command: Text and Key are swallowed without mutating drafts or minting.
    let ask = host.frame(vec![key(Key::Enter)]);
    assert!(ask.outbound.is_empty());
    assert!(host.core.confirming().is_some());

    let while_confirming = host.frame(vec![InputEvent::Text("!".into()), key(Key::Enter)]);
    assert!(while_confirming.outbound.is_empty());
    assert!(while_confirming.diagnostics.is_empty());
    assert_eq!(drawn_texts(&while_confirming), vec!["v1".to_string()]);

    // Cancel confirmation and replace with non-confirming doc to test pending edit + clear_held
    host.core.confirm(false, Timestamp(10), Ports { state: &mut host.state, ids: &mut host.ids });
    let mut plain_doc = single_input_doc("field", "v1", false, InputKind::Text);
    plain_doc.version = ver(2);
    host.state.put(&plain_doc.provider_id, &plain_doc);
    host.frame(vec![]);
    let typed = host.frame(vec![InputEvent::Text("!".into())]);
    assert_eq!(drawn_texts(&typed), vec!["v1!".to_string()]);

    // Submit "v1!" -> pending; user types "2" while pending -> Completed(clear_drafts: true) must keep "v1!2"
    let sub = host.frame(vec![key(Key::Enter)]);
    assert_eq!(sub.outbound.len(), 1);
    assert_eq!(sub.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "v1!".into() }));

    let during_pending = host.frame(vec![InputEvent::Text("2".into())]);
    assert_eq!(drawn_texts(&during_pending), vec!["v1!2".to_string()]);

    complete_latest(&mut host, &sub.outbound[0], true);
    let after_complete = host.frame(vec![]);
    assert_eq!(drawn_texts(&after_complete), vec!["v1!2".to_string()]);
}

#[test]
fn republish_node_removal_and_bound_initial_shrink_reclamp_without_panic() {
    let zwj = "👨\u{200d}👩\u{200d}👧";
    let doc1 = single_input_doc("field", &format!("ab{zwj}"), false, InputKind::Text);
    let mut host = Host::new(MemState::new(), &doc1, MODES[0]);
    host.frame(vec![key(Key::Tab)]);
    // Move caret to end of ZWJ (no draft written, edit-only row)
    host.frame(vec![key(Key::End)]);

    // Republish shrinking Initial into mid-ZWJ/shorter text under the stored caret: must re-clamp without panic
    let mut doc2_v2 = single_input_doc("field", &format!("x{zwj}"), false, InputKind::Text);
    doc2_v2.version = ver(2);
    host.state.put(&doc2_v2.provider_id, &doc2_v2);
    let shrunk = host.frame(vec![]);
    assert_eq!(drawn_texts(&shrunk), vec![format!("x{zwj}")]);
    let after_bs = host.frame(vec![key(Key::Backspace)]);
    assert_eq!(drawn_texts(&after_bs), vec!["x".to_string()]);

    // Republish removing the node drops its row (draft + edit); re-adding starts clean from Initial
    let mut gone = surface(indented("root", vec![button("b", "go", 160.0, 48.0)]), vec![decl("go", &[])]);
    gone.version = ver(3);
    host.state.put(&gone.provider_id, &gone);
    host.frame(vec![]);

    let mut back = single_input_doc("field", "fresh", false, InputKind::Text);
    back.version = ver(4);
    host.state.put(&back.provider_id, &back);
    let restored = host.frame(vec![]);
    assert_eq!(drawn_texts(&restored), vec!["fresh".to_string()]);
}

#[test]
fn focus_loss_ends_composition_and_pointer_cancel_keeps_it() {
    // 1. PointerCancel keeps composition; PointerDown moving focus ends it; Focus(false) ends it
    let doc = two_inputs_and_button_doc();
    let placed = placement(MemState::new(), &doc, MODES[0]);
    let rect_first = rect_of(&placed, "first");
    let rect_second = rect_of(&placed, "second");
    let mut host = Host::new(MemState::new(), &doc, MODES[0]);

    // Click first near right edge, start compose, send PointerCancel -> compose MUST remain active (Backspace still ignored)
    host.frame(vec![
        down((rect_first.x + rect_first.w - 4.0, rect_first.y + 2.0)),
        InputEvent::Compose { text: "か".into(), cursor: None },
        InputEvent::PointerCancel,
        key(Key::Backspace),
    ]);
    assert_eq!(drawn_texts(&host.frame(vec![])), vec!["oneか".to_string(), "two".to_string()]);

    // PointerDown moving focus to second ends first's composition without committing; returning to first allows Backspace immediately
    host.frame(vec![
        down((rect_second.x + 2.0, rect_second.y + 2.0)),
        down((rect_first.x + rect_first.w - 4.0, rect_first.y + 2.0)),
        key(Key::Backspace),
    ]);
    assert_eq!(drawn_texts(&host.frame(vec![])), vec!["on".to_string(), "two".to_string()]);

    // Focus(false) ends composition without committing
    host.frame(vec![
        InputEvent::Compose { text: "あ".into(), cursor: None },
        InputEvent::Focus(false),
        InputEvent::Focus(true),
        key(Key::Backspace),
    ]);
    assert_eq!(drawn_texts(&host.frame(vec![])), vec!["o".to_string(), "two".to_string()]);

    // 2. Modal trapping focus ends old node's composition
    host.frame(vec![InputEvent::Compose { text: "あ".into(), cursor: None }]);
    let mut with_modal = two_inputs_and_button_doc();
    with_modal.version = ver(2);
    if let Node::Box(root) = &mut with_modal.root {
        root.children.push(overlay("modal", true, vec![button("ok", "go", 120.0, 40.0)]));
    }
    host.state.put(&with_modal.provider_id, &with_modal);
    host.frame(vec![]); // modal traps focus, ending first's composition
    // Remove modal so focus restores to first; Backspace must act immediately because composition was ended!
    let mut without_modal = two_inputs_and_button_doc();
    without_modal.version = ver(3);
    host.state.put(&without_modal.provider_id, &without_modal);
    host.frame(vec![]);
    let after_modal = host.frame(vec![key(Key::Backspace)]);
    assert_eq!(drawn_texts(&after_modal), vec![String::new(), "two".to_string()]);

    // 3. Surface switch ends old surface's composition without committing
    host.frame(vec![InputEvent::Text("hi".into()), InputEvent::Compose { text: "あ".into(), cursor: None }]);
    let mut other = single_input_doc("other", "zzz", false, InputKind::Text);
    other.label = seg("other");
    host.state.put(&other.provider_id, &other);
    host.core.show(other.provider_id.clone(), RecordKey::new(other.record_key()));
    host.frame(vec![]);
    // Switch back to first surface; focus is cleared, click first and Backspace -> deletes 'i' because compose was ended
    host.core.show(ProviderId::new(PROVIDER), RecordKey::new(two_inputs_and_button_doc().record_key()));
    host.frame(vec![]);
    let back = host.frame(vec![down((rect_first.x + rect_first.w - 4.0, rect_first.y + 2.0)), key(Key::Backspace)]);
    assert_eq!(drawn_texts(&back), vec!["h".to_string(), "two".to_string()]);
}

#[test]
fn prepend_format_ctrl_right_and_ctrl_delete_do_not_stall_or_write_spurious_draft() {
    let doc1 = single_input_doc("field", "a\u{0600}.", false, InputKind::Text);
    let mut host = Host::new(MemState::new(), &doc1, MODES[0]);
    host.frame(vec![key(Key::Tab)]);

    // Home -> Right lands at byte 1 (between "a" and "\u{0600}."); Ctrl+Right must advance past "\u{0600}." to end
    host.frame(vec![
        key(Key::Home),
        key(Key::Right),
        key_mod(Key::Right, Modifiers { ctrl: true, ..mods() }),
        InputEvent::Text("X".into()),
    ]);
    let sub = host.frame(vec![key(Key::Enter)]);
    assert_eq!(sub.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "a\u{0600}.X".into() }));

    // Fresh host: Ctrl+Delete at byte 1 deletes "\u{0600}." leaving "a"; Ctrl+Delete at End writes no spurious draft
    let mut host2 = Host::new(MemState::new(), &doc1, MODES[0]);
    host2.frame(vec![key(Key::Tab)]);
    let del1 = host2.frame(vec![key(Key::Home), key(Key::Right), key_mod(Key::Delete, Modifiers { ctrl: true, ..mods() })]);
    assert_eq!(drawn_texts(&del1), vec!["a".to_string()]);

    let mut host3 = Host::new(MemState::new(), &doc1, MODES[0]);
    host3.frame(vec![key(Key::Tab)]);
    host3.frame(vec![key(Key::End), key_mod(Key::Delete, Modifiers { ctrl: true, ..mods() })]);
    let mut doc2 = single_input_doc("field", "updated", false, InputKind::Text);
    doc2.version = ver(2);
    host3.state.put(&doc2.provider_id, &doc2);
    let repub = host3.frame(vec![]);
    assert_eq!(drawn_texts(&repub), vec!["updated".to_string()]);
}

#[test]
fn node_kind_change_same_id_clears_stale_compose_and_unblocks_keys() {
    let ti = Node::TextInput(TextInputNode {
        common: common("field"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("abc"),
        submit: command("go"),
    });
    let doc1 = surface(
        indented("root", vec![ti, button("b2", "act2", 160.0, 48.0)]),
        vec![decl("go", &["field"]), decl("act2", &[])],
    );
    let mut host = Host::new(MemState::new(), &doc1, MODES[0]);
    host.frame(vec![key(Key::Tab), InputEvent::Compose { text: "あ".into(), cursor: None }]);

    // Confirm compose blocks Enter while node is TextInput
    let blocked = host.frame(vec![key(Key::Enter)]);
    assert!(blocked.outbound.is_empty());

    // Republish v2 replacing TextInput "field" with Button "field" (same NodeId)
    let mut doc2 = surface(
        indented("root", vec![button("field", "act1", 160.0, 48.0), button("b2", "act2", 160.0, 48.0)]),
        vec![decl("act1", &[]), decl("act2", &[])],
    );
    doc2.version = ver(2);
    host.state.put(&doc2.provider_id, &doc2);
    host.frame(vec![]);

    // Enter activates Button "field" immediately; Tab moves to "b2" and Enter activates "act2"
    let act1 = host.frame(vec![key(Key::Enter)]);
    assert_eq!(act1.outbound.len(), 1);
    assert_eq!(act1.outbound[0].command.as_str(), "act1");

    let act2 = host.frame(vec![key(Key::Tab), key(Key::Enter)]);
    assert_eq!(act2.outbound.len(), 1);
    assert_eq!(act2.outbound[0].command.as_str(), "act2");

    // Round-trip: republish v3 turning "field" back into TextInput; stale compose must stay cleared
    let mut doc3 = surface(
        indented(
            "root",
            vec![
                Node::TextInput(TextInputNode {
                    common: common("field"),
                    multiline: false,
                    input_kind: InputKind::Text,
                    placeholder: lit_text(""),
                    initial: lit_text("back"),
                    submit: command("go"),
                }),
                button("b2", "act2", 160.0, 48.0),
            ],
        ),
        vec![decl("go", &["field"]), decl("act2", &[])],
    );
    doc3.version = ver(3);
    host.state.put(&doc3.provider_id, &doc3);
    host.frame(vec![]);
    let bs = host.frame(vec![key(Key::Tab), key(Key::Backspace)]);
    assert_eq!(drawn_texts(&bs), vec!["bac".to_string()]);
}

#[test]
fn surface_delete_and_republish_clears_draft_focus_and_compose() {
    let doc1 = single_input_doc("field", "abc", false, InputKind::Text);
    let mut host = Host::new(MemState::new(), &doc1, MODES[0]);
    host.frame(vec![
        key(Key::Tab),
        InputEvent::Text("xyz".into()),
        InputEvent::Compose { text: "あ".into(), cursor: Some((0, 3)) },
    ]);

    // Delete the shown surface
    let addr = Address {
        provider: doc1.provider_id.clone(),
        schema: SchemaId::new(SurfaceDocument::SCHEMA_NAME),
        key: RecordKey::new(doc1.record_key()),
    };
    host.state.delete(&addr);
    let deleted = host.frame(vec![]);
    assert!(deleted.ir.ops.is_empty());

    // Republish at v2 with fresh Initial: must draw "fresh" (no resurrected draft) and have no focus ring
    let mut doc2 = single_input_doc("field", "fresh", false, InputKind::Text);
    doc2.version = ver(2);
    host.state.put(&doc2.provider_id, &doc2);
    let repub = host.frame(vec![]);
    assert_eq!(drawn_texts(&repub), vec!["fresh".to_string()]);
    assert!(focus_rings(&repub).is_empty(), "focus must be cleared on surface delete");

    // Backspace without focus does nothing; after Tab focuses "field", Backspace deletes 'h' (no stale compose)
    let unfocused_bs = host.frame(vec![key(Key::Backspace)]);
    assert_eq!(drawn_texts(&unfocused_bs), vec!["fresh".to_string()]);

    let after_bs = host.frame(vec![key(Key::Tab), key(Key::Backspace)]);
    assert_eq!(drawn_texts(&after_bs), vec!["fres".to_string()]);
}

fn caret_rects(output: &FrameOutput) -> Vec<Rect> {
    let color = Theme::std().colors["thing.caret"];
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

fn first_text_origin(output: &FrameOutput) -> (f32, f32) {
    output
        .ir
        .ops
        .iter()
        .find_map(|cmd| match cmd {
            RenderOp::Text { origin, .. } => Some(*origin),
            _ => None,
        })
        .expect("a drawn text")
}

fn sized_input_doc(id: &str, initial: &str, multiline: bool, w_px: f64, h_px: f64) -> SurfaceDocument {
    let ti = Node::TextInput(TextInputNode {
        common: common(id),
        multiline,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text(initial),
        submit: command("go"),
    });
    let mut wrap_style = BoxStyle {
        display: Display::Flex,
        direction: Direction::Row,
        size: size2(px(w_px), px(h_px)),
        overflow: Overflow::Visible,
        padding: edges(px(0.0)),
        margin: edges(px(0.0)),
        gap: size2(px(0.0), px(0.0)),
        grow: 0.0,
        align_items: ItemAlign::Stretch,
        justify_content: ContentAlign::Start,
        ..style()
    };
    wrap_style.min_size = size2(px(w_px), px(h_px));
    let wrap = Node::Box(BoxNode {
        common: common(&format!("{id}-wrap")),
        style: wrap_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![ti],
        on_pointer: None,
        on_wheel: None,
    });
    surface(column("root", None, Overflow::Visible, vec![wrap]), vec![decl("go", &[id])])
}

#[test]
fn reveal_keeps_caret_inside_content_rect_across_modes() {
    // 1. Single-line overflowing initial text with NO Edit row yet reveals on the very frame Tab focuses it
    for mode in MODES {
        let (w_px, h_px) = (80.0, 48.0); // 10x3 cells in Cells, 80x48 px in Pixels (at most 25 cells / 200px)
        let long = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
        let doc = sized_input_doc("field", long, false, w_px, h_px);
        let placed = placement(MemState::new(), &doc, mode);
        let content = placed.iter().find(|p| p.id.as_str() == "field").and_then(|p| p.content).expect("content rect");

        let mut host = Host::new(MemState::new(), &doc, mode);
        let out = host.frame(vec![key(Key::Tab)]);
        let carets = caret_rects(&out);
        assert_eq!(carets.len(), 1, "{mode:?}");
        let c = carets[0];
        assert!(c.x >= content.x && c.x + c.w <= content.x + content.w + 1e-4, "{mode:?}: caret {c:?} outside {content:?}");
        let origin = first_text_origin(&out);
        assert!(origin.0 < content.x, "{mode:?}: overflowing text must already shift left on frame 1 (origin={origin:?}, content={content:?})");

        // Moving to Home shifts view back to 0 so origin.0 == content.x
        let at_home = host.frame(vec![key(Key::Home)]);
        let c_home = caret_rects(&at_home)[0];
        assert!((c_home.x - content.x).abs() < 1e-4, "{mode:?}: {c_home:?}");
        assert!((first_text_origin(&at_home).0 - content.x).abs() < 1e-4, "{mode:?}");

        // Typing past right edge scrolls by the least amount; deleting pulls view back
        host.frame(vec![key(Key::End)]);
        let before_del = first_text_origin(&host.frame(vec![InputEvent::Text("K".into())])).0;
        let after_del = first_text_origin(&host.frame(vec![key(Key::Backspace)])).0;
        assert!(after_del > before_del, "{mode:?}: deleting at right edge must pull view back: {before_del} -> {after_del}");
    }

    // 2. Multiline caret on hidden row scrolls vertically inside content rect (Cells & Pixels)
    for mode in MODES {
        let doc = sized_input_doc("ml", "l0\nl1\nl2\nl3\nl4\nl5", true, 200.0, 48.0);
        let placed = placement(MemState::new(), &doc, mode);
        let content = placed.iter().find(|p| p.id.as_str() == "ml").and_then(|p| p.content).expect("content rect");

        let mut host = Host::new(MemState::new(), &doc, mode);
        // Tab focuses ml with caret at end (l5), which is off-screen vertically -> must reveal on frame 1
        let at_end = host.frame(vec![key(Key::Tab)]);
        let c_end = caret_rects(&at_end)[0];
        assert!(c_end.y >= content.y && c_end.y + c_end.h <= content.y + content.h + 1e-4, "{mode:?}: {c_end:?} outside {content:?}");

        // Ctrl+Home moves to line 0 -> scrolls back up so line 0 sits at content.y
        let at_top = host.frame(vec![key_mod(Key::Home, Modifiers { ctrl: true, ..mods() })]);
        let c_top = caret_rects(&at_top)[0];
        assert!((c_top.y - content.y).abs() < 1e-4, "{mode:?}: {c_top:?}");
        assert!((first_text_origin(&at_top).1 - content.y).abs() < 1e-4, "{mode:?}");
    }
}

#[test]
fn visual_movement_goal_x_and_edges_on_wrapped_and_paragraph_lines() {
    for mode in MODES {
        let initial = "abcdef\n\n0123456789";
        let doc = sized_input_doc("ml", initial, true, 200.0, 96.0);
        let mut host = Host::new(MemState::new(), &doc, mode);
        host.frame(vec![key(Key::Tab), key_mod(Key::Home, Modifiers { ctrl: true, ..mods() })]);
        // Move to col 4 on line 0 ("abcd|ef"), then Down -> empty line 1 (byte 7), then Down -> line 2 col 4 ("0123|456789")
        host.frame(vec![
            key(Key::Right),
            key(Key::Right),
            key(Key::Right),
            key(Key::Right),
            key(Key::Down),
            key(Key::Down),
            InputEvent::Text("X".into()),
        ]);
        let sub1 = host.frame(vec![key_mod(Key::Enter, Modifiers { ctrl: true, ..mods() })]);
        assert_eq!(sub1.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "abcdef\n\n0123X456789".into() }), "{mode:?}");
        complete_latest(&mut host, &sub1.outbound[0], false);
        host.frame(vec![]);

        // Visual Home/End on paragraph line 0 vs Ctrl+Home/Ctrl+End
        host.frame(vec![
            key_mod(Key::Home, Modifiers { ctrl: true, ..mods() }),
            key(Key::End), // end of paragraph line 0 ("abcdef|"), NOT line 1
            InputEvent::Text("Y".into()),
        ]);
        let sub2 = host.frame(vec![key_mod(Key::Enter, Modifiers { ctrl: true, ..mods() })]);
        assert_eq!(sub2.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "abcdefY\n\n0123X456789".into() }), "{mode:?}");
        complete_latest(&mut host, &sub2.outbound[0], false);
        host.frame(vec![]);

        // Non-vertical op (Left) clears goal_x: at end of "abcdefY" (col 7), Left moves to col 6, then Down -> empty line -> Down -> col 6
        host.frame(vec![
            key(Key::Left),
            key(Key::Down),
            key(Key::Down),
            InputEvent::Text("Z".into()),
        ]);
        let sub3 = host.frame(vec![key_mod(Key::Enter, Modifiers { ctrl: true, ..mods() })]);
        assert_eq!(sub3.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "abcdefY\n\n0123X4Z56789".into() }), "{mode:?}");
        complete_latest(&mut host, &sub3.outbound[0], false);
        host.frame(vec![]);

        // PageUp jumps back to line 0; Shift+Home extends selection to start of line 0; PageDown jumps to last line; End reaches end of line 2
        host.frame(vec![
            key(Key::PageUp),
            key_mod(Key::Home, Modifiers { shift: true, ..mods() }),
            key(Key::Backspace),
            key(Key::PageDown),
            key(Key::End),
            InputEvent::Text("!".into()),
        ]);
        let sub4 = host.frame(vec![key_mod(Key::Enter, Modifiers { ctrl: true, ..mods() })]);
        assert_eq!(
            sub4.outbound[0].captured[0].value,
            InputValue::Text(TextValue { value: "\n\n0123X4Z56789!".into() }),
            "{mode:?}"
        );
        complete_latest(&mut host, &sub4.outbound[0], false);
        host.frame(vec![]);

        // Visual Home/End on a soft-wrapped line (30 chars wraps past 23 cells / 24 chars)
        host.frame(vec![
            key_mod(Key::Char('a'), Modifiers { ctrl: true, ..mods() }),
            InputEvent::Text("0123456789abcdefghij0123456789".into()),
            key_mod(Key::Home, Modifiers { ctrl: true, ..mods() }),
            key(Key::End),
            InputEvent::Text("|".into()),
        ]);
        let sub5 = host.frame(vec![key_mod(Key::Enter, Modifiers { ctrl: true, ..mods() })]);
        let wrapped_val = match &sub5.outbound[0].captured[0].value {
            InputValue::Text(v) => v.value.as_str(),
            other => panic!("unexpected {other:?}"),
        };
        assert!(wrapped_val.contains('|') && !wrapped_val.ends_with('|'), "{mode:?}: End on wrapped line 0 must stay on line 0: {wrapped_val:?}");

        // Up moves up, Ctrl/Alt vertical chords do not move caret, and PageDown/PageUp step by page height (< doc lines)
        let ten_lines = "l0\nl1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9";
        let page_doc = sized_input_doc("ml", ten_lines, true, 200.0, 80.0); // Cells: 3 content rows (step=3); Pixels: 76px content (step=4)
        let mut page_host = Host::new(MemState::new(), &page_doc, mode);
        page_host.frame(vec![key(Key::Tab), key_mod(Key::Home, Modifiers { ctrl: true, ..mods() })]);
        // From line 0, Ctrl/Alt+Down/Up/PageDown/PageUp are ignored; PageDown lands mid-document (l3 in Cells, l4 in Pixels), then Up moves one line up
        page_host.frame(vec![
            key_mod(Key::Down, Modifiers { ctrl: true, ..mods() }),
            key_mod(Key::Down, Modifiers { alt: true, ..mods() }),
            key_mod(Key::PageDown, Modifiers { ctrl: true, ..mods() }),
            key_mod(Key::PageDown, Modifiers { alt: true, ..mods() }),
            key(Key::PageDown),
            key_mod(Key::Up, Modifiers { ctrl: true, ..mods() }),
            key_mod(Key::Up, Modifiers { alt: true, ..mods() }),
            key_mod(Key::PageUp, Modifiers { ctrl: true, ..mods() }),
            key_mod(Key::PageUp, Modifiers { alt: true, ..mods() }),
            key(Key::Up),
            InputEvent::Text("*".into()),
        ]);
        let page_sub = page_host.frame(vec![key_mod(Key::Enter, Modifiers { ctrl: true, ..mods() })]);
        let expected_line = if mode.0 == Metrics::Cells { "*l2" } else { "*l3" };
        let page_val = match &page_sub.outbound[0].captured[0].value {
            InputValue::Text(v) => v.value.as_str(),
            other => panic!("unexpected {other:?}"),
        };
        assert!(page_val.contains(expected_line), "{mode:?}: expected {expected_line} in {page_val:?}");
    }
}

fn sized_input_with_submit_doc(id: &str, initial: &str, multiline: bool, w_px: f64, h_px: f64) -> SurfaceDocument {
    let ti = Node::TextInput(TextInputNode {
        common: common(id),
        multiline,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text(initial),
        submit: command("go"),
    });
    let mut wrap_style = BoxStyle {
        display: Display::Flex,
        direction: Direction::Row,
        size: size2(px(w_px), px(h_px)),
        overflow: Overflow::Visible,
        padding: edges(px(0.0)),
        margin: edges(px(0.0)),
        gap: size2(px(0.0), px(0.0)),
        grow: 0.0,
        align_items: ItemAlign::Stretch,
        justify_content: ContentAlign::Start,
        ..style()
    };
    wrap_style.min_size = size2(px(w_px), px(h_px));
    let wrap = Node::Box(BoxNode {
        common: common(&format!("{id}-wrap")),
        style: wrap_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![ti],
        on_pointer: None,
        on_wheel: None,
    });
    surface(
        column("root", None, Overflow::Visible, vec![wrap, button("submit", "go", 80.0, 32.0)]),
        vec![decl("go", &[id])],
    )
}

fn flex_input_doc(id: &str, initial: &str, multiline: bool) -> SurfaceDocument {
    let ti = Node::TextInput(TextInputNode {
        common: common(id),
        multiline,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text(initial),
        submit: command("go"),
    });
    let (container_dir, container_h, root_h) = if multiline {
        (Direction::Row, Dimension::Percent(Scalar { value: 100.0 }), Dimension::Percent(Scalar { value: 100.0 }))
    } else {
        (Direction::Column, Dimension::Content, Dimension::Content)
    };
    let wrap_style = BoxStyle {
        display: Display::Flex,
        direction: container_dir,
        size: size2(Dimension::Percent(Scalar { value: 100.0 }), container_h),
        overflow: Overflow::Visible,
        padding: edges(px(0.0)),
        margin: edges(px(0.0)),
        gap: size2(px(0.0), px(0.0)),
        grow: if multiline { 1.0 } else { 0.0 },
        align_items: ItemAlign::Stretch,
        justify_content: ContentAlign::Start,
        ..style()
    };
    let wrap = Node::Box(BoxNode {
        common: common(&format!("{id}-wrap")),
        style: wrap_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![ti],
        on_pointer: None,
        on_wheel: None,
    });
    let root_style = BoxStyle {
        size: size2(Dimension::Percent(Scalar { value: 100.0 }), root_h),
        overflow: Overflow::Visible,
        padding: edges(px(0.0)),
        gap: size2(px(0.0), px(0.0)),
        grow: 0.0,
        justify_content: ContentAlign::Start,
        ..style()
    };
    surface(
        Node::Box(BoxNode {
            common: common("root"),
            style: root_style,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![wrap, button("submit", "go", 80.0, 16.0)],
            on_pointer: None,
            on_wheel: None,
        }),
        vec![decl("go", &[id])],
    )
}

fn text_origin_for(output: &FrameOutput, needle: &str) -> (f32, f32) {
    output
        .ir
        .ops
        .iter()
        .find_map(|cmd| match cmd {
            RenderOp::Text { origin, run, .. } => {
                let txt: String = match run {
                    TextRunRef::Cells { text, .. } => output.ir.cell_text(*text).unwrap().as_str().to_string(),
                    TextRunRef::Glyphs { glyphs, .. } => output
                        .ir
                        .glyphs(*glyphs)
                        .unwrap()
                        .iter()
                        .filter_map(|g| char::from_u32(g.id))
                        .collect(),
                };
                (txt == needle).then_some(*origin)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected drawn text {needle:?} in {:?}", drawn_texts(output)))
}

fn run_unfocused_shrink_for(metrics: Metrics, scale: f32, make_measure: fn() -> Box<dyn thing_core::layout::Measure>) {
    let vp = viewport(metrics);
    let mut ids = SeqIds::new();
    let mut now = 0i64;
    let mut step_vp = |core: &mut Core, state: &mut MemState, ids: &mut SeqIds, frame_vp: (f32, f32), events: Vec<InputEvent>| -> FrameOutput {
        now += 1;
        core.frame(FrameInput { now: Timestamp(now), viewport: frame_vp, scale, events }, Ports { state, ids })
    };

    // Helper to obtain Placed.content of "field" from a MemState doc
    let placed_content = |doc: &SurfaceDocument, frame_vp: (f32, f32)| -> Rect {
        let mut st = MemState::new();
        st.put(&doc.provider_id, doc);
        let limits = Limits::default();
        let resolved = resolve(doc, &st, &limits).tree.expect("resolves");
        let mut ledger = Ledger::new();
        let mut binder = Binder::new(limits);
        binder.bind(resolved, &mut st, &mut ledger);
        let tree = binder.tree(&doc.record_key()).expect("bound");
        let mut m = make_measure();
        let laid = layout(tree, &LayoutFrame { viewport: frame_vp, scale, metrics }, m.as_mut()).expect("lays out");
        let theme = Theme::std();
        let input = RenderInput { scale, metrics, viewport: frame_vp, scroll: &ScrollOffsets::default(), theme: &theme, session: Session::EMPTY };
        render(tree, &laid, &input, m.as_mut())
            .placed
            .into_iter()
            .find(|p| p.id.as_str() == "field")
            .and_then(|p| p.content)
            .expect("field content rect")
    };

    // (a1) Single-line CommandResult clear_drafts: true while unfocused
    let doc_a1 = sized_input_with_submit_doc("field", "OK", false, 80.0, 48.0);
    let content_a1 = placed_content(&doc_a1, vp);
    let mut st_a1 = MemState::new();
    st_a1.put(&doc_a1.provider_id, &doc_a1);
    let mut core_a1 = Core::new(Config::new(metrics, "renderer.test"), make_measure());
    core_a1.show(doc_a1.provider_id.clone(), RecordKey::new(doc_a1.record_key()));
    step_vp(&mut core_a1, &mut st_a1, &mut ids, vp, vec![]);
    let long = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let typed_a1 = step_vp(&mut core_a1, &mut st_a1, &mut ids, vp, vec![key(Key::Tab), InputEvent::Text(long.into())]);
    assert!(text_origin_for(&typed_a1, &format!("OK{long}")).0 < content_a1.x);
    let sub_a1 = step_vp(&mut core_a1, &mut st_a1, &mut ids, vp, vec![key(Key::Tab), key(Key::Enter)]);
    assert_eq!(sub_a1.outbound.len(), 1);
    st_a1.put(&ProviderId::new(PROVIDER), &CommandResult::completed(&sub_a1.outbound[0], seq(1), None, true, None));
    let cleared_a1 = step_vp(&mut core_a1, &mut st_a1, &mut ids, vp, vec![]);
    let orig_a1 = text_origin_for(&cleared_a1, "OK");
    assert!(
        (orig_a1.0 - content_a1.x).abs() < 1e-4 && (orig_a1.1 - content_a1.y).abs() < 1e-4,
        "{metrics:?}@{scale}: clear_drafts single-line origin {orig_a1:?} != content ({}, {})",
        content_a1.x,
        content_a1.y
    );

    // (a2) Multiline CommandResult clear_drafts: true while unfocused
    let doc_a2 = sized_input_with_submit_doc("field", "top", true, 120.0, 48.0);
    let content_a2 = placed_content(&doc_a2, vp);
    let mut st_a2 = MemState::new();
    st_a2.put(&doc_a2.provider_id, &doc_a2);
    let mut core_a2 = Core::new(Config::new(metrics, "renderer.test"), make_measure());
    core_a2.show(doc_a2.provider_id.clone(), RecordKey::new(doc_a2.record_key()));
    step_vp(&mut core_a2, &mut st_a2, &mut ids, vp, vec![]);
    step_vp(&mut core_a2, &mut st_a2, &mut ids, vp, vec![key(Key::Tab), InputEvent::Text("\nl1\nl2\nl3\nl4\nl5".into())]);
    let sub_a2 = step_vp(&mut core_a2, &mut st_a2, &mut ids, vp, vec![key(Key::Tab), key(Key::Enter)]);
    st_a2.put(&ProviderId::new(PROVIDER), &CommandResult::completed(&sub_a2.outbound[0], seq(2), None, true, None));
    let cleared_a2 = step_vp(&mut core_a2, &mut st_a2, &mut ids, vp, vec![]);
    let orig_a2 = text_origin_for(&cleared_a2, "top");
    assert!(
        (orig_a2.0 - content_a2.x).abs() < 1e-4 && (orig_a2.1 - content_a2.y).abs() < 1e-4,
        "{metrics:?}@{scale}: clear_drafts multiline origin {orig_a2:?} != content ({}, {})",
        content_a2.x,
        content_a2.y
    );

    // (b1) Provider updates Initial to shorter text ("xy", then "", then "ab") while unfocused (single-line)
    let doc_b1 = sized_input_with_submit_doc("field", long, false, 80.0, 48.0);
    let content_b1 = placed_content(&doc_b1, vp);
    let mut st_b1 = MemState::new();
    st_b1.put(&doc_b1.provider_id, &doc_b1);
    let mut core_b1 = Core::new(Config::new(metrics, "renderer.test"), make_measure());
    core_b1.show(doc_b1.provider_id.clone(), RecordKey::new(doc_b1.record_key()));
    step_vp(&mut core_b1, &mut st_b1, &mut ids, vp, vec![]);
    let foc_b1 = step_vp(&mut core_b1, &mut st_b1, &mut ids, vp, vec![key(Key::Tab)]);
    assert!(text_origin_for(&foc_b1, long).0 < content_b1.x);
    // Move focus to submit button (unfocus field)
    step_vp(&mut core_b1, &mut st_b1, &mut ids, vp, vec![key(Key::Tab)]);
    let mut doc_b1_v2 = sized_input_with_submit_doc("field", "xy", false, 80.0, 48.0);
    doc_b1_v2.version = ver(2);
    st_b1.put(&doc_b1_v2.provider_id, &doc_b1_v2);
    let shrunk_b1 = step_vp(&mut core_b1, &mut st_b1, &mut ids, vp, vec![]);
    let orig_b1 = text_origin_for(&shrunk_b1, "xy");
    assert!(
        (orig_b1.0 - content_b1.x).abs() < 1e-4 && (orig_b1.1 - content_b1.y).abs() < 1e-4,
        "{metrics:?}@{scale}: Initial shrink single-line origin {orig_b1:?} != content ({}, {})",
        content_b1.x,
        content_b1.y
    );
    // Shrink all the way to "" (empty) and then grow to "ab" while focus is cleared (None)
    step_vp(&mut core_b1, &mut st_b1, &mut ids, vp, vec![down((vp.0 - 1.0, vp.1 - 1.0))]);
    let mut doc_b1_v3 = sized_input_with_submit_doc("field", "", false, 80.0, 48.0);
    doc_b1_v3.version = ver(3);
    st_b1.put(&doc_b1_v3.provider_id, &doc_b1_v3);
    step_vp(&mut core_b1, &mut st_b1, &mut ids, vp, vec![]);
    let mut doc_b1_v4 = sized_input_with_submit_doc("field", "ab", false, 80.0, 48.0);
    doc_b1_v4.version = ver(4);
    st_b1.put(&doc_b1_v4.provider_id, &doc_b1_v4);
    let restored_b1 = step_vp(&mut core_b1, &mut st_b1, &mut ids, vp, vec![]);
    assert!((text_origin_for(&restored_b1, "ab").0 - content_b1.x).abs() < 1e-4);

    // (b2) Provider updates Initial to shorter text while unfocused (multiline)
    let doc_b2 = sized_input_with_submit_doc("field", "l0\nl1\nl2\nl3\nl4\nl5", true, 120.0, 48.0);
    let content_b2 = placed_content(&doc_b2, vp);
    let mut st_b2 = MemState::new();
    st_b2.put(&doc_b2.provider_id, &doc_b2);
    let mut core_b2 = Core::new(Config::new(metrics, "renderer.test"), make_measure());
    core_b2.show(doc_b2.provider_id.clone(), RecordKey::new(doc_b2.record_key()));
    step_vp(&mut core_b2, &mut st_b2, &mut ids, vp, vec![]);
    // Tab to field (scrolls to l5), then Tab to submit (unfocused), then shrink Initial to "ok"
    step_vp(&mut core_b2, &mut st_b2, &mut ids, vp, vec![key(Key::Tab), key(Key::Tab)]);
    let mut doc_b2_v2 = sized_input_with_submit_doc("field", "ok", true, 120.0, 48.0);
    doc_b2_v2.version = ver(2);
    st_b2.put(&doc_b2_v2.provider_id, &doc_b2_v2);
    let shrunk_b2 = step_vp(&mut core_b2, &mut st_b2, &mut ids, vp, vec![]);
    let orig_b2 = text_origin_for(&shrunk_b2, "ok");
    assert!(
        (orig_b2.0 - content_b2.x).abs() < 1e-4 && (orig_b2.1 - content_b2.y).abs() < 1e-4,
        "{metrics:?}@{scale}: Initial shrink multiline origin {orig_b2:?} != content ({}, {})",
        content_b2.x,
        content_b2.y
    );

    // (c1) Viewport widens while unfocused (single-line)
    let narrow_sl = match metrics {
        Metrics::Pixels => (120.0, 200.0),
        Metrics::Cells => (15.0, 12.0),
    };
    let wide_sl = match metrics {
        Metrics::Pixels => (400.0, 200.0),
        Metrics::Cells => (50.0, 12.0),
    };
    let doc_c1 = flex_input_doc("field", "0123456789ABCDEF", false);
    let narrow_content_c1 = placed_content(&doc_c1, narrow_sl);
    let wide_content_c1 = placed_content(&doc_c1, wide_sl);
    let mut st_c1 = MemState::new();
    st_c1.put(&doc_c1.provider_id, &doc_c1);
    let mut core_c1 = Core::new(Config::new(metrics, "renderer.test"), make_measure());
    core_c1.show(doc_c1.provider_id.clone(), RecordKey::new(doc_c1.record_key()));
    step_vp(&mut core_c1, &mut st_c1, &mut ids, narrow_sl, vec![]);
    let foc_c1 = step_vp(&mut core_c1, &mut st_c1, &mut ids, narrow_sl, vec![key(Key::Tab)]);
    assert!(text_origin_for(&foc_c1, "0123456789ABCDEF").0 < narrow_content_c1.x);
    step_vp(&mut core_c1, &mut st_c1, &mut ids, narrow_sl, vec![key(Key::Tab)]);
    let widened_c1 = step_vp(&mut core_c1, &mut st_c1, &mut ids, wide_sl, vec![]);
    let orig_c1 = text_origin_for(&widened_c1, "0123456789ABCDEF");
    assert!(
        (orig_c1.0 - wide_content_c1.x).abs() < 1e-4,
        "{metrics:?}@{scale}: widened single-line origin {orig_c1:?} != wide content.x {}",
        wide_content_c1.x
    );

    // (c2) Viewport widens/tallens while unfocused (multiline)
    let narrow_ml = match metrics {
        Metrics::Pixels => (200.0, 56.0),
        Metrics::Cells => (30.0, 5.0),
    };
    let wide_ml = match metrics {
        Metrics::Pixels => (400.0, 240.0),
        Metrics::Cells => (50.0, 24.0),
    };
    let doc_c2 = flex_input_doc("field", "l0\nl1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9", true);
    let wide_content_c2 = placed_content(&doc_c2, wide_ml);
    let mut st_c2 = MemState::new();
    st_c2.put(&doc_c2.provider_id, &doc_c2);
    let mut core_c2 = Core::new(Config::new(metrics, "renderer.test"), make_measure());
    core_c2.show(doc_c2.provider_id.clone(), RecordKey::new(doc_c2.record_key()));
    step_vp(&mut core_c2, &mut st_c2, &mut ids, narrow_ml, vec![]);
    let foc_c2 = step_vp(&mut core_c2, &mut st_c2, &mut ids, narrow_ml, vec![key(Key::Tab)]);
    assert!(!drawn_texts(&foc_c2).iter().any(|t| t == "l0"), "{metrics:?}@{scale}: l0 should be scrolled off at narrow height");
    step_vp(&mut core_c2, &mut st_c2, &mut ids, narrow_ml, vec![key(Key::Tab)]);
    let widened_c2 = step_vp(&mut core_c2, &mut st_c2, &mut ids, wide_ml, vec![]);
    let orig_c2 = text_origin_for(&widened_c2, "l0");
    assert!(
        (orig_c2.1 - wide_content_c2.y).abs() < 1e-4,
        "{metrics:?}@{scale}: widened multiline l0 origin {orig_c2:?} != wide content.y {}",
        wide_content_c2.y
    );

    // (d) Focused delete shrink: deleting overflowing suffix pulls view back to 0 cleanly
    let doc_d1 = sized_input_with_submit_doc("field", long, false, 80.0, 48.0);
    let content_d1 = placed_content(&doc_d1, vp);
    let mut st_d1 = MemState::new();
    st_d1.put(&doc_d1.provider_id, &doc_d1);
    let mut core_d1 = Core::new(Config::new(metrics, "renderer.test"), make_measure());
    core_d1.show(doc_d1.provider_id.clone(), RecordKey::new(doc_d1.record_key()));
    step_vp(&mut core_d1, &mut st_d1, &mut ids, vp, vec![]);
    let foc_d1 = step_vp(&mut core_d1, &mut st_d1, &mut ids, vp, vec![key(Key::Tab)]);
    assert!(text_origin_for(&foc_d1, long).0 < content_d1.x, "{metrics:?}@{scale}: focused long text must overflow first");
    let mut evs = Vec::new();
    for _ in 0..32 {
        evs.push(key_mod(Key::Left, Modifiers { shift: true, ..mods() }));
    }
    evs.push(key(Key::Backspace));
    let del_d1 = step_vp(&mut core_d1, &mut st_d1, &mut ids, vp, evs);
    assert!((text_origin_for(&del_d1, "0123").0 - content_d1.x).abs() < 1e-4);

    // Multiline focused delete: deleting bottom lines shrinks view.1 so remaining lines stay visible without dead air
    let doc_d2 = sized_input_with_submit_doc("field", "l0\nl1\nl2\nl3\nl4\nl5", true, 120.0, 48.0);
    let content_d2 = placed_content(&doc_d2, vp);
    let mut st_d2 = MemState::new();
    st_d2.put(&doc_d2.provider_id, &doc_d2);
    let mut core_d2 = Core::new(Config::new(metrics, "renderer.test"), make_measure());
    core_d2.show(doc_d2.provider_id.clone(), RecordKey::new(doc_d2.record_key()));
    step_vp(&mut core_d2, &mut st_d2, &mut ids, vp, vec![]);
    step_vp(&mut core_d2, &mut st_d2, &mut ids, vp, vec![key(Key::Tab)]);
    // Delete all 6 lines down to just "l0" -> view.1 must snap back to 0 so "l0" sits at content.y
    let del_d2 = step_vp(
        &mut core_d2,
        &mut st_d2,
        &mut ids,
        vp,
        vec![key_mod(Key::Char('a'), Modifiers { ctrl: true, ..mods() }), InputEvent::Text("l0".into())],
    );
    assert!((text_origin_for(&del_d2, "l0").1 - content_d2.y).abs() < 1e-4);
}

#[test]
fn unfocused_edit_view_clamps_on_shrink_and_widen_across_cells_and_pixels() {
    run_unfocused_shrink_for(Metrics::Pixels, 1.0, || Box::new(FixedMeasure::pixels()));
    run_unfocused_shrink_for(Metrics::Pixels, 1.5, || Box::new(FixedMeasure::pixels()));
    run_unfocused_shrink_for(Metrics::Cells, 1.0, || Box::new(FixedMeasure::cells()));
    run_unfocused_shrink_for(Metrics::Cells, 1.0, || Box::new(thing_core::text::CellMeasure));
}

#[test]
fn single_line_short_height_keeps_view_y_zero_and_draw_rerenders_only_when_view_changes() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use thing_core::layout::{Constraint, Leaf, Measure, TextLayout, TextRequest};

    struct CountingMeasure {
        inner: FixedMeasure,
        text_calls: Arc<AtomicUsize>,
    }
    impl Measure for CountingMeasure {
        fn measure(&mut self, leaf: &Leaf<'_>, c: Constraint) -> (f32, f32) {
            self.inner.measure(leaf, c)
        }
        fn text(&mut self, request: &TextRequest<'_>, width: f32) -> TextLayout {
            self.text_calls.fetch_add(1, Ordering::Relaxed);
            self.inner.text(request, width)
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let doc = sized_input_doc("field", "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ", false, 80.0, 48.0);
    let placed = placement(MemState::new(), &doc, (Metrics::Pixels, 1.0));
    let content = placed.iter().find(|p| p.id.as_str() == "field").and_then(|p| p.content).expect("content");

    let mut st = MemState::new();
    st.put(&doc.provider_id, &doc);
    let mut core = Core::new(
        Config::new(Metrics::Pixels, "renderer.test"),
        Box::new(CountingMeasure { inner: FixedMeasure::pixels(), text_calls: calls.clone() }),
    );
    core.show(doc.provider_id.clone(), RecordKey::new(doc.record_key()));
    let mut ids = SeqIds::new();

    // Frame 1: unfocused, no Edit row -> 1 render (1 text call)
    calls.store(0, Ordering::Relaxed);
    core.frame(FrameInput { now: Timestamp(1), viewport: (800.0, 600.0), scale: 1.0, events: vec![] }, Ports { state: &mut st, ids: &mut ids });
    assert_eq!(calls.load(Ordering::Relaxed), 1, "unfocused clean frame must render once");

    // Frame 2: Tab focuses overflowing input -> view.0 changes -> render (1) + reconcile (1) + rerender (1) = 3 calls; view.1 stays 0.0
    calls.store(0, Ordering::Relaxed);
    let out2 = core.frame(
        FrameInput { now: Timestamp(2), viewport: (800.0, 600.0), scale: 1.0, events: vec![key(Key::Tab)] },
        Ports { state: &mut st, ids: &mut ids },
    );
    assert_eq!(calls.load(Ordering::Relaxed), 3, "view-changing frame must re-render once");
    assert!((first_text_origin(&out2).1 - content.y).abs() < 1e-4, "single-line view.1 must remain 0.0 even when content.h < line_h");

    // Frame 3: focused no-op -> render (1) + reconcile (1) = 2 calls (NO second render)
    calls.store(0, Ordering::Relaxed);
    core.frame(FrameInput { now: Timestamp(3), viewport: (800.0, 600.0), scale: 1.0, events: vec![] }, Ports { state: &mut st, ids: &mut ids });
    assert_eq!(calls.load(Ordering::Relaxed), 2, "unchanged view must not trigger second render");
}
