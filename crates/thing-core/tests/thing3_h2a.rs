//! Behavioral tests for Thing 3 Cut H2a:
//! - `TextInputNode.on_change` (`Lane::LiveValue`, self-capture, ignores `clear_drafts`/`effect`,
//!   caret preservation, partial `InputKind::Number` suppression, `Config::text_change_debounce_ms`,
//!   `Commands::tick` promotion, `submit` drops pending, `Compose` skipped)
//! - `SliderNode.on_scrub` (`Lane::LiveValue`, coalescing, never busy, `commit`/`cancel` drop pending)
//! - `resolve/validate.rs` & `resolve/expand.rs` (`confirm`/interaction schema refusal, `Use`/`Scope` `translate`/`z_order`)
//! - `Applied::needs_layout` + post-Taffy `translate` (`layout_count` delta == 0 across 50-marker 100-frame probe)
//! - `z_order` stable sibling sort (`paint_order`, `Placed::laid_index`, reverse hit-test, modal isolation)
//! - Translated `Scroll` container (`ClipPush`, focus ring, scrollbars, IME caret, anchored overlay)

use thing_contract::*;
use thing_core::bind::Binder;
use thing_core::command::{Activation, ActivationKind};
use thing_core::diagnostic::Code;
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton};
use thing_core::port::{Address, Ledger, StatePort, StateValue};
use thing_core::render::{FillPaint, RenderOp};
use thing_core::resolve::{Limits, resolve};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_testkit::build::*;
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;

const PROVIDER: &str = "provider.h2a";
const SCHEMA: &str = "gamecult.thing3.test.h2a.v1";

fn addr(key: &str) -> Address {
    Address { provider: PROVIDER.into(), schema: SCHEMA.into(), key: key.into() }
}

fn bind_member(key: &str, member: &str) -> Bind {
    Bind {
        source: StateSource::Record(StateRef {
            provider: Some(PROVIDER.into()),
            schema: SCHEMA.into(),
            key: key.into(),
        }),
        member: path(&[member]),
        format: None,
        transform: None,
    }
}

fn item_bind(member: &str) -> Bind {
    Bind { source: StateSource::Item, member: path(&[member]), format: None, transform: None }
}

fn doc(label: &str, root: Node, commands: Vec<CommandDecl>) -> SurfaceDocument {
    SurfaceDocument {
        provider_id: PROVIDER.into(),
        label: seg(label),
        version: ver(1),
        title: label.into(),
        root,
        commands,
        shortcuts: vec![],
        styles: None,
    }
}

fn decl(id: &str, captures: &[&str], confirm: Option<&str>) -> CommandDecl {
    CommandDecl {
        id: id.into(),
        payload_schema: EMPTY_PAYLOAD_SCHEMA.into(),
        captures: captures.iter().map(|s| nid(s)).collect(),
        confirm: confirm.map(str::to_string),
    }
}

fn plain_style() -> BoxStyle {
    let mut s = style();
    s.padding = edges(px(0.0));
    s.margin = edges(px(0.0));
    s.gap = size2(px(0.0), px(0.0));
    s.grow = non_neg(0.0);
    s.align_items = ItemAlign::Start;
    s.justify_content = ContentAlign::Start;
    s
}

fn sized_style(w: f64, h: f64) -> BoxStyle {
    let mut s = plain_style();
    s.size = size2(px(w), px(h));
    s
}

fn setup_core(document: &SurfaceDocument, state: &mut MemState, config: Config) -> (Core, SeqIds) {
    state.put(&document.provider_id, document);
    let mut core = Core::new(config, Box::new(FixedMeasure::pixels()));
    core.show(document.provider_id.clone(), document.record_key());
    (core, SeqIds::new())
}

fn frame_at(ms: i64, events: Vec<InputEvent>) -> FrameInput {
    FrameInput { now: Timestamp(ms), viewport: (800.0, 600.0), scale: 1.0, events }
}

fn complete(state: &mut MemState, inv: &CommandInvocation, clear_drafts: bool, effect: Option<Effect>) {
    let res = CommandResult::completed(inv, Seq::first(), None, clear_drafts, effect);
    state.put(PROVIDER, &res);
}

#[test]
fn text_input_on_change_live_value_invariants() {
    let ti = Node::TextInput(TextInputNode {
        common: common("search"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text("Filter..."),
        initial: ValString::Bind(bind_member("state", "Query")),
        submit: command("search.submit"),
        on_change: Some(command("search.filter")),
        enabled: None,
        read_only: None,
        max_length: None,
    });
    let root = boxed("root", vec![ti]);
    let document = doc(
        "search",
        root,
        vec![
            decl("search.submit", &["search"], None),
            decl("search.filter", &[], None),
        ],
    );
    let mut state = MemState::new();
    state.put_value(addr("state"), StateValue::Record(vec![("Query".into(), StateValue::Text(String::new()))]));
    let (mut core, mut ids) = setup_core(&document, &mut state, Config::new("renderer.test"));

    // Initial draw + Tab focus
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });
    core.frame(frame_at(2, vec![InputEvent::Key { key: Key::Tab, modifiers: Modifiers::default(), repeat: false }]), Ports { state: &mut state, ids: &mut ids });

    // Compose preedit must NOT fire on_change
    let compose_out = core.frame(
        frame_at(3, vec![InputEvent::Compose { text: "か".into(), cursor: Some((0, 3)) }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(compose_out.outbound.is_empty(), "IME compose must not fire on_change");

    // Commit 'a' -> fires on_change immediately with auto-attached self capture
    let out1 = core.frame(
        frame_at(4, vec![InputEvent::Text("a".into())]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(out1.outbound.len(), 1);
    let inv1 = &out1.outbound[0];
    assert_eq!(inv1.command, "search.filter");
    assert_eq!(inv1.captured.len(), 1);
    assert_eq!(inv1.captured[0].node, "search");
    assert_eq!(inv1.captured[0].value, InputValue::Text(TextValue { value: "a".into() }));

    // While inv1 is in-flight, rapid edits ("b", "c") coalesce into one pending sample,
    // and submit is NOT blocked because Lane::LiveValue never marks TextInput busy.
    let out2 = core.frame(
        frame_at(5, vec![InputEvent::Text("b".into()), InputEvent::Text("c".into())]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(out2.outbound.is_empty(), "coalesced while inv1 in-flight");
    assert_eq!(out2.ime.as_ref().unwrap().window.selection, (3, 3));

    // Complete inv1 with clear_drafts=true and OpenSurface effect: BOTH must be ignored on Lane::LiveValue!
    complete(
        &mut state,
        inv1,
        true,
        Some(Effect::OpenSurface(OpenSurfaceEffect { key: "other".into() })),
    );
    let out3 = core.frame(frame_at(6, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(out3.effects.is_empty(), "Lane::LiveValue must ignore CompletedOutcome.effect");
    assert_eq!(out3.outbound.len(), 1, "trailing coalesced sample flushes after inv1 settles");
    let inv2 = &out3.outbound[0];
    assert_eq!(inv2.command, "search.filter");
    assert_eq!(inv2.captured[0].value, InputValue::Text(TextValue { value: "abc".into() }));
    assert_eq!(out3.ime.as_ref().unwrap().window.text, "abc", "clear_drafts=true must be ignored");
    assert_eq!(out3.ime.as_ref().unwrap().window.selection, (3, 3), "caret preserved");

    // Complete inv2 and test Backspace, Cut, Undo, Redo all fire on_change
    complete(&mut state, inv2, false, None);
    let out4 = core.frame(
        frame_at(7, vec![InputEvent::Key { key: Key::Backspace, modifiers: Modifiers::default(), repeat: false }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(out4.outbound.len(), 1);
    assert_eq!(out4.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "ab".into() }));
    complete(&mut state, &out4.outbound[0], false, None);

    // Undo restores "abc" and fires on_change
    let out5 = core.frame(
        frame_at(8, vec![InputEvent::Key { key: Key::Char('z'), modifiers: Modifiers { ctrl: true, ..Modifiers::default() }, repeat: false }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(out5.outbound.len(), 1);
    assert_eq!(out5.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "abc".into() }));
    complete(&mut state, &out5.outbound[0], false, None);

    // Redo returns to "ab" and fires on_change
    let out6 = core.frame(
        frame_at(9, vec![InputEvent::Key { key: Key::Char('y'), modifiers: Modifiers { ctrl: true, ..Modifiers::default() }, repeat: false }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(out6.outbound.len(), 1);
    assert_eq!(out6.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "ab".into() }));
    complete(&mut state, &out6.outbound[0], false, None);

    // SelectAll + Cut -> clipboard has "ab" and on_change fires with ""
    let out7 = core.frame(
        frame_at(
            10,
            vec![
                InputEvent::Key { key: Key::Char('a'), modifiers: Modifiers { ctrl: true, ..Modifiers::default() }, repeat: false },
                InputEvent::Key { key: Key::Char('x'), modifiers: Modifiers { ctrl: true, ..Modifiers::default() }, repeat: false },
            ],
        ),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(out7.clipboard.as_deref(), Some("ab"));
    assert_eq!(out7.outbound.len(), 1);
    assert_eq!(out7.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "".into() }));

    // While out7's on_change is STILL in-flight: type "x" (queued as pending) and press Enter (submit).
    // Submit must fire immediately AND drop pending trailing on_change so no trailing filter races submit!
    let out8 = core.frame(
        frame_at(
            11,
            vec![
                InputEvent::Text("x".into()),
                InputEvent::Key { key: Key::Enter, modifiers: Modifiers::default(), repeat: false },
            ],
        ),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(out8.outbound.len(), 1);
    assert_eq!(out8.outbound[0].command, "search.submit");
    assert_eq!(out8.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "x".into() }));

    // Settle the older in-flight on_change: pending trailing on_change was dropped by submit, so 0 new outbound!
    complete(&mut state, &out7.outbound[0], false, None);
    let out9 = core.frame(frame_at(12, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(out9.outbound.is_empty(), "submit must drop pending trailing on_change");
}

#[test]
fn text_input_on_change_partial_number_suppresses_capture_unavailable() {
    let ti = Node::TextInput(TextInputNode {
        common: common("num"),
        multiline: false,
        input_kind: InputKind::Number,
        placeholder: lit_text("0"),
        initial: lit_text(""),
        submit: command("num.submit"),
        on_change: Some(command("num.live")),
        enabled: None,
        read_only: None,
        max_length: None,
    });
    let document = doc(
        "num",
        boxed("root", vec![ti]),
        vec![
            decl("num.submit", &["num"], None),
            decl("num.live", &["num"], None),
        ],
    );
    let mut state = MemState::new();
    let (mut core, mut ids) = setup_core(&document, &mut state, Config::new("renderer.test"));
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });
    core.frame(frame_at(2, vec![InputEvent::Key { key: Key::Tab, modifiers: Modifiers::default(), repeat: false }]), Ports { state: &mut state, ids: &mut ids });

    // Partial "-" -> sends InputValue::Text("-") with ZERO CaptureUnavailable diagnostics
    let minus_out = core.frame(
        frame_at(3, vec![InputEvent::Text("-".into())]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(minus_out.diagnostics.is_empty(), "{:?}", minus_out.diagnostics);
    assert_eq!(minus_out.outbound.len(), 1);
    assert_eq!(minus_out.outbound[0].captured.len(), 1, "self-capture not duplicated when listed");
    assert_eq!(minus_out.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "-".into() }));

    // Submit while draft is still "-" STILL produces CaptureUnavailable
    let bad_submit = core.frame(
        frame_at(4, vec![InputEvent::Key { key: Key::Enter, modifiers: Modifiers::default(), repeat: false }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(bad_submit.diagnostics.iter().any(|d| d.code == Code::CaptureUnavailable));

    complete(&mut state, &minus_out.outbound[0], false, None);
    let num_out = core.frame(
        frame_at(5, vec![InputEvent::Text("42".into())]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(num_out.diagnostics.is_empty());
    assert_eq!(num_out.outbound.len(), 1);
    assert_eq!(num_out.outbound[0].captured[0].value, InputValue::Number(NumberValue { value: fin(-42.0) }));
}

#[test]
fn text_input_on_change_debounce_wakes_and_promotes_in_tick() {
    let ti = Node::TextInput(TextInputNode {
        common: common("deb"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text(""),
        submit: command("deb.submit"),
        on_change: Some(command("deb.live")),
        enabled: None,
        read_only: None,
        max_length: None,
    });
    let document = doc("deb", boxed("root", vec![ti]), vec![decl("deb.submit", &["deb"], None), decl("deb.live", &[], None)]);
    let mut state = MemState::new();
    let mut cfg = Config::new("renderer.test");
    cfg.text_change_debounce_ms = 120;
    let (mut core, mut ids) = setup_core(&document, &mut state, cfg);
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });
    core.frame(frame_at(2, vec![InputEvent::Key { key: Key::Tab, modifiers: Modifiers::default(), repeat: false }]), Ports { state: &mut state, ids: &mut ids });

    // Edit at t=10 -> queued with next_wake = Some(130), 0 outbound
    let f1 = core.frame(frame_at(10, vec![InputEvent::Text("a".into())]), Ports { state: &mut state, ids: &mut ids });
    assert!(f1.outbound.is_empty());
    assert_eq!(f1.next_wake, Some(Timestamp(130)));

    // Edit at t=60 -> deadline slides to 180
    let f2 = core.frame(frame_at(60, vec![InputEvent::Text("b".into())]), Ports { state: &mut state, ids: &mut ids });
    assert!(f2.outbound.is_empty());
    assert_eq!(f2.next_wake, Some(Timestamp(180)));

    // Before 180 -> still silent
    let f3 = core.frame(frame_at(179, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(f3.outbound.is_empty());
    assert_eq!(f3.next_wake, Some(Timestamp(180)));

    // At t=180 -> Commands::tick promotes and flush_pending mints "ab"
    let f4 = core.frame(frame_at(180, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(f4.outbound.len(), 1);
    assert_eq!(f4.outbound[0].command, "deb.live");
    assert_eq!(f4.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "ab".into() }));

    // Edit at t=200 then Enter at t=210 drops pending debounced on_change
    complete(&mut state, &f4.outbound[0], false, None);
    core.frame(frame_at(200, vec![InputEvent::Text("c".into())]), Ports { state: &mut state, ids: &mut ids });
    let sub = core.frame(
        frame_at(210, vec![InputEvent::Key { key: Key::Enter, modifiers: Modifiers::default(), repeat: false }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(sub.outbound.len(), 1);
    assert_eq!(sub.outbound[0].command, "deb.submit");
    let after = core.frame(frame_at(500, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(after.outbound.is_empty(), "submit must drop pending debounced on_change");
}

#[test]
fn slider_on_scrub_coalesces_never_busy_and_drops_on_commit_and_cancel() {
    let slider = Node::Slider(SliderNode {
        common: common("vol"),
        min: fin(0.0),
        max: fin(100.0),
        step: non_neg(1.0),
        value: lit_number(0.0),
        commit: command("vol.commit"),
        on_scrub: Some(command("vol.scrub")),
        enabled: None,
    });
    let mut root_style = plain_style();
    root_style.size = size2(px(200.0), px(40.0));
    let root = Node::Box(BoxNode {
        common: common("root"),
        style: root_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![slider],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let document = doc("vol", root, vec![decl("vol.commit", &["vol"], None), decl("vol.scrub", &[], None)]);
    let mut state = MemState::new();
    let (mut core, mut ids) = setup_core(&document, &mut state, Config::new("renderer.test"));
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });

    // Slider track is 160px wide at x=0..160 (FixedMeasure slider width = 160).
    // Down at x=40 (25%) -> fires on_scrub immediately (value 25.0)
    let down = core.frame(
        frame_at(2, vec![InputEvent::PointerDown { at: (40.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(down.outbound.len(), 1);
    assert_eq!(down.outbound[0].command, "vol.scrub");
    assert_eq!(down.outbound[0].captured[0].value, InputValue::Number(NumberValue { value: fin(25.0) }));

    // While down's scrub is in-flight, move to 50% then 75% -> coalesces; Up commits 75% (not blocked!)
    // and drops pending scrub so settling the first scrub emits nothing extra.
    let mv = core.frame(
        frame_at(3, vec![
            InputEvent::PointerMove { at: (80.0, 10.0), buttons: 1, modifiers: Modifiers::default() },
            InputEvent::PointerMove { at: (120.0, 10.0), buttons: 1, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(mv.outbound.is_empty());

    let up = core.frame(
        frame_at(4, vec![InputEvent::PointerUp { at: (120.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(up.outbound.len(), 1);
    assert_eq!(up.outbound[0].command, "vol.commit");
    assert_eq!(up.outbound[0].captured[0].value, InputValue::Number(NumberValue { value: fin(75.0) }));

    complete(&mut state, &down.outbound[0], false, None);
    complete(&mut state, &up.outbound[0], true, None);
    let settled = core.frame(frame_at(5, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(settled.outbound.is_empty(), "commit must drop pending on_scrub");

    // Scrub then PointerCancel -> drops pending on_scrub and restores prior draft
    let d2 = core.frame(
        frame_at(6, vec![InputEvent::PointerDown { at: (16.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(d2.outbound.len(), 1);
    let cancel_out = core.frame(
        frame_at(7, vec![
            InputEvent::PointerMove { at: (144.0, 10.0), buttons: 1, modifiers: Modifiers::default() },
            InputEvent::PointerCancel,
        ]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(cancel_out.outbound.is_empty());
    complete(&mut state, &d2.outbound[0], false, None);
    let after_cancel = core.frame(frame_at(8, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(after_cancel.outbound.is_empty(), "cancel must drop pending on_scrub");
}

#[test]
fn resolve_validate_and_expand_h2a() {
    // 1. Validate rejects confirm and interaction schemas on on_change and on_scrub
    let ti = Node::TextInput(TextInputNode {
        common: common("ti"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text(""),
        submit: command("sub"),
        on_change: Some(command("bad_confirm")),
        enabled: None,
        read_only: None,
        max_length: None,
    });
    let sld = Node::Slider(SliderNode {
        common: common("sld"),
        min: fin(0.0),
        max: fin(1.0),
        step: non_neg(0.1),
        value: lit_number(0.5),
        commit: command("sub"),
        on_scrub: Some(command("bad_schema")),
        enabled: None,
    });
    let invalid_doc = doc(
        "val",
        boxed("root", vec![ti, sld]),
        vec![
            decl("sub", &[], None),
            decl("bad_confirm", &[], Some("Really?")),
            CommandDecl { id: "bad_schema".into(), payload_schema: POINTER_EVENT_SCHEMA.into(), captures: vec![], confirm: None },
        ],
    );
    let res = resolve(&invalid_doc, &MemState::new(), &Limits::default());
    assert!(res.tree.is_none());
    let codes: Vec<_> = res.diagnostics.iter().map(|d| (d.node.as_deref(), d.code)).collect();
    assert!(codes.contains(&(Some("ti"), Code::InvalidInteraction)), "{codes:?}");
    assert!(codes.contains(&(Some("sld"), Code::InvalidInteraction)), "{codes:?}");

    // 2. Use/Scope expansion preserves/overrides translate & z_order and substitutes Params
    let comp = CompositionDocument {
        publisher: PROVIDER.into(),
        name: seg("card"),
        version: ver(1),
        params: vec![
            ParamDecl { name: "dx".into(), kind: ParamKind::Number },
            ParamDecl { name: "z".into(), kind: ParamKind::Number },
        ],
        body: Node::Box(BoxNode {
            common: NodeCommon {
                translate: Some(TranslateVal {
                    x: ValFiniteF64::Param(ParamName { name: "dx".into() }),
                    y: lit_number(10.0),
                }),
                z_order: Some(ValFiniteF64::Param(ParamName { name: "z".into() })),
                ..common("body_root")
            },
            style: plain_style(),
            paint: plain_paint(),
            role: Role::Group,
            children: vec![Node::Box(BoxNode {
                common: NodeCommon {
                    translate: Some(TranslateVal {
                        x: ValFiniteF64::Param(ParamName { name: "dx".into() }),
                        y: lit_number(2.0),
                    }),
                    z_order: Some(ValFiniteF64::Param(ParamName { name: "z".into() })),
                    ..common("child")
                },
                style: plain_style(),
                paint: plain_paint(),
                role: Role::Group,
                children: vec![],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            })],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        }),
    };
    let use_override = Node::Use(UseNode {
        common: NodeCommon {
            translate: Some(TranslateVal { x: lit_number(77.0), y: lit_number(88.0) }),
            z_order: Some(lit_number(99.0)),
            ..common("u1")
        },
        composition: CompositionRef { publisher: PROVIDER.into(), name: seg("card"), version: ver(1) },
        args: vec![
            Arg { name: "dx".into(), value: Box::new(ArgValue::Number(NumberArg { value: fin(12.0) })) },
            Arg { name: "z".into(), value: Box::new(ArgValue::Number(NumberArg { value: fin(34.0) })) },
        ],
    });
    let use_inherit = Node::Use(UseNode {
        common: common("u2"),
        composition: CompositionRef { publisher: PROVIDER.into(), name: seg("card"), version: ver(1) },
        args: vec![
            Arg { name: "dx".into(), value: Box::new(ArgValue::Number(NumberArg { value: fin(5.0) })) },
            Arg { name: "z".into(), value: Box::new(ArgValue::Number(NumberArg { value: fin(6.0) })) },
        ],
    });
    let mut state = MemState::new();
    state.put(PROVIDER, &comp);
    let comp_doc = doc("comp", boxed("root", vec![use_override, use_inherit]), vec![]);
    let expanded = resolve(&comp_doc, &state, &Limits::default());
    assert!(expanded.diagnostics.is_empty(), "{:?}", expanded.diagnostics);
    let tree = expanded.tree.unwrap();
    let Node::Box(root) = &tree.document().root else { unreachable!() };
    let Node::Box(u1) = &root.children[0] else { unreachable!() };
    assert_eq!(u1.common.translate, Some(TranslateVal { x: lit_number(77.0), y: lit_number(88.0) }));
    assert_eq!(u1.common.z_order, Some(lit_number(99.0)));
    let Node::Box(u1_child) = &u1.children[0] else { unreachable!() };
    assert_eq!(u1_child.common.translate, Some(TranslateVal { x: lit_number(12.0), y: lit_number(2.0) }));
    assert_eq!(u1_child.common.z_order, Some(lit_number(34.0)));

    let Node::Box(u2) = &root.children[1] else { unreachable!() };
    assert_eq!(u2.common.translate, Some(TranslateVal { x: lit_number(5.0), y: lit_number(10.0) }));
    assert_eq!(u2.common.z_order, Some(lit_number(6.0)));
}

#[test]
fn translate_z_order_50_marker_100_frames_zero_relayout() {
    let mut marker_style = sized_style(24.0, 12.0);
    marker_style.position = Position::Absolute;
    let marker_template = Node::Box(BoxNode {
        common: NodeCommon {
            translate: Some(TranslateVal {
                x: ValFiniteF64::Bind(item_bind("X")),
                y: ValFiniteF64::Bind(item_bind("Y")),
            }),
            z_order: Some(ValFiniteF64::Bind(item_bind("Z"))),
            hit_mode: HitMode::Ignore,
            ..common("marker")
        },
        style: marker_style,
        paint: Paint {
            background: Some(solid(ColorVal::Rgba(rgba_u8(200, 80, 40, 255)))),
            border: None,
            radii: radii(0.0),
            shadow: None,
        },
        role: Role::Group,
        children: vec![],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let rep = Node::Repeat(RepeatNode {
        common: common("markers"),
        collection: CollectionSource::Records(RecordsSource {
            provider: Some(PROVIDER.into()),
            schema: SCHEMA.into(),
            key_prefix: "m:".into(),
        }),
        key_member: path(&["Id"]),
        template: Box::new(marker_template),
    });
    let mut root_style = sized_style(800.0, 600.0);
    root_style.position = Position::Relative;
    let root = Node::Box(BoxNode {
        common: common("root"),
        style: root_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![rep],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let document = doc("markers", root, vec![]);
    let mut state = MemState::new();
    for i in 0..50 {
        state.put_value(
            addr(&format!("m:{i:02}")),
            StateValue::Record(vec![
                ("Id".into(), StateValue::Text(format!("{i:02}"))),
                ("X".into(), StateValue::Float(f64::from(i * 10))),
                ("Y".into(), StateValue::Float(f64::from(i * 5))),
                ("Z".into(), StateValue::Float(f64::from(50 - i))),
            ]),
        );
    }

    // Verify Binder::apply Applied::needs_layout directly
    let resolved = resolve(&document, &state, &Limits::default()).tree.unwrap();
    let mut ledger = Ledger::new();
    let mut binder = Binder::new(Limits::default());
    let first_bind = binder.bind(resolved, &mut state, &mut ledger);
    assert!(first_bind.needs_layout.contains(&document.record_key()));
    state.drain();
    state.put_value(
        addr("m:00"),
        StateValue::Record(vec![
            ("Id".into(), StateValue::Text("00".into())),
            ("X".into(), StateValue::Float(123.0)),
            ("Y".into(), StateValue::Float(45.0)),
            ("Z".into(), StateValue::Float(99.0)),
        ]),
    );
    for ch in state.drain() {
        let applied = binder.apply(&ch, &mut state, &mut ledger);
        assert!(!applied.dirty.is_empty());
        assert!(applied.needs_layout.is_empty(), "translate/z_order must NOT set needs_layout: {:?}", applied.needs_layout);
    }

    // Core 100-frame probe: 50 markers updating X/Y/Z every frame -> layout_count delta == 0!
    let (mut core, mut ids) = setup_core(&document, &mut state, Config::new("renderer.test"));
    let first = core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.layout_count(), 1);
    let initial_rects: Vec<_> = first.ir.ops.iter().filter_map(|op| match op {
        RenderOp::FillRect { rect, .. } => Some(*rect),
        _ => None,
    }).collect();
    assert_eq!(initial_rects.len(), 50);

    for f in 1..=100i64 {
        for i in 0..50 {
            state.put_value(
                addr(&format!("m:{i:02}")),
                StateValue::Record(vec![
                    ("Id".into(), StateValue::Text(format!("{i:02}"))),
                    ("X".into(), StateValue::Float(f64::from(i * 10) + f as f64)),
                    ("Y".into(), StateValue::Float(f64::from(i * 5) + (f as f64) * 2.0)),
                    ("Z".into(), StateValue::Float(if f % 2 == 0 { f64::from(i) } else { f64::from(50 - i) })),
                ]),
            );
        }
        let out = core.frame(frame_at(1 + f, vec![]), Ports { state: &mut state, ids: &mut ids });
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        assert_eq!(core.layout_count(), 1, "frame {f} must trigger 0 Taffy layouts");
        if f == 100 {
            // At f=100 (even), marker 49 has highest Z=49 so it paints LAST
            let last_rect = out.ir.ops.iter().rev().find_map(|op| match op {
                RenderOp::FillRect { rect, .. } => Some(*rect),
                _ => None,
            }).unwrap();
            assert_eq!(last_rect.x, 49.0 * 10.0 + 100.0);
            assert_eq!(last_rect.y, 49.0 * 5.0 + 200.0);
        }
    }
}

#[test]
fn z_order_paint_order_reverse_hit_test_and_modal_boundary() {
    let mut abs_style = sized_style(100.0, 50.0);
    abs_style.position = Position::Absolute;
    abs_style.inset = InsetVal { top: Some(px(10.0)), right: None, bottom: None, left: Some(px(10.0)) };

    // "front" is earlier in document order than "back", but has higher z_order (10.0 > 1.0)
    let front_btn = Node::Box(BoxNode {
        common: NodeCommon { z_order: Some(lit_number(10.0)), ..common("front_wrap") },
        style: abs_style.clone(),
        paint: plain_paint(),
        role: Role::Group,
        children: vec![Node::Button(ButtonNode {
            common: common("front"),
            content: vec![text("front_lbl", "F")],
            on_activate: command("hit_front"),
            enabled: lit_bool(true),
            active: None,
            tooltip_node: None,
            arg: None,
        })],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let back_btn = Node::Box(BoxNode {
        common: NodeCommon { z_order: Some(lit_number(1.0)), ..common("back_wrap") },
        style: abs_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![Node::Button(ButtonNode {
            common: common("back"),
            content: vec![text("back_lbl", "B")],
            on_activate: command("hit_back"),
            enabled: lit_bool(true),
            active: None,
            tooltip_node: None,
            arg: None,
        })],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    // Modal overlay controlled by state; even with z_order=9999.0 on front_wrap, modal must stay on top!
    let modal = Node::Overlay(OverlayNode {
        common: NodeCommon { visible: ValBool::Bind(bind_member("m", "Open")), ..common("modal") },
        anchor: Anchor::Viewport,
        modal: true,
        dismiss: command("dismiss"),
        children: vec![],
    });
    let root = Node::Box(BoxNode {
        common: common("root"),
        style: sized_style(300.0, 200.0),
        paint: plain_paint(),
        role: Role::Group,
        children: vec![front_btn, back_btn, modal],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let document = doc(
        "z",
        root,
        vec![decl("hit_front", &[], None), decl("hit_back", &[], None), decl("dismiss", &[], None)],
    );
    let mut state = MemState::new();
    state.put_value(addr("m"), StateValue::Record(vec![("Open".into(), StateValue::Bool(false))]));
    let (mut core, mut ids) = setup_core(&document, &mut state, Config::new("renderer.test"));

    let f1 = core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });
    // Verify "B" text drew before "F" text (higher z_order painted last)
    let text_order: Vec<String> = f1.ir.ops.iter().filter_map(|op| match op {
        RenderOp::Text { run: thing_core::render::TextRunRef::Glyphs { glyphs, .. }, .. } => {
            Some(f1.ir.glyphs(*glyphs).unwrap().iter().map(|g| char::from_u32(g.id).unwrap()).collect())
        }
        _ => None,
    }).collect();
    assert_eq!(text_order, vec!["B", "F"]);

    // Clicking inside the exact overlap (20, 20) hits "front" (highest z_order) via reverse Placed walk!
    let click = core.frame(
        frame_at(2, vec![
            InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            InputEvent::PointerUp { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(click.outbound.len(), 1);
    assert_eq!(click.outbound[0].command, "hit_front");

    // Open modal: z_order=10 on front_wrap must NEVER cross the modal boundary; clicking (20, 20) hits scrim (dismiss)!
    state.put_value(addr("m"), StateValue::Record(vec![("Open".into(), StateValue::Bool(true))]));
    core.frame(frame_at(3, vec![]), Ports { state: &mut state, ids: &mut ids });
    let modal_click = core.frame(
        frame_at(4, vec![
            InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            InputEvent::PointerUp { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(modal_click.outbound.len(), 1);
    assert_eq!(modal_click.outbound[0].command, "dismiss");
}

#[test]
fn translated_scroll_container_moves_clip_focus_ring_scrollbars_and_ime_caret() {
    let mut scroll_style = sized_style(140.0, 60.0);
    scroll_style.overflow = Overflow::Scroll;
    scroll_style.direction = Direction::Column;

    let ti = Node::TextInput(TextInputNode {
        common: common("ti"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("hello"),
        submit: command("sub"),
        on_change: None,
        enabled: None,
        read_only: None,
        max_length: None,
    });
    let mut spacer_style = sized_style(120.0, 200.0);
    spacer_style.shrink = non_neg(0.0);
    let spacer = Node::Box(BoxNode {
        common: common("spacer"),
        style: spacer_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let scroller = Node::Box(BoxNode {
        common: NodeCommon {
            translate: Some(TranslateVal {
                x: ValFiniteF64::Bind(bind_member("tr", "X")),
                y: ValFiniteF64::Bind(bind_member("tr", "Y")),
            }),
            ..common("scroller")
        },
        style: scroll_style,
        paint: Paint {
            background: Some(solid(ColorVal::Rgba(rgba_u8(30, 30, 40, 255)))),
            border: None,
            radii: radii(0.0),
            shadow: None,
        },
        role: Role::Group,
        children: vec![ti, spacer],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let tip_overlay = Node::Overlay(OverlayNode {
        common: common("ovr"),
        anchor: Anchor::Node(AnchorNode { node: nid("scroller") }),
        modal: false,
        dismiss: command("sub"),
        children: vec![Node::Box(BoxNode {
            common: common("ovr_box"),
            style: sized_style(20.0, 10.0),
            paint: Paint {
                background: Some(solid(ColorVal::Rgba(rgba_u8(90, 90, 10, 255)))),
                border: None,
                radii: radii(0.0),
                shadow: None,
            },
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        })],
    });
    let document = doc(
        "scroll-tr",
        boxed("root", vec![scroller, tip_overlay]),
        vec![decl("sub", &[], None)],
    );
    let mut state = MemState::new();
    state.put_value(
        addr("tr"),
        StateValue::Record(vec![("X".into(), StateValue::Float(0.0)), ("Y".into(), StateValue::Float(0.0))]),
    );
    let (mut core, mut ids) = setup_core(&document, &mut state, Config::new("renderer.test"));

    // Focus ti via Tab and collect baseline coordinates at translate=(0, 0)
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });
    let base = core.frame(
        frame_at(2, vec![InputEvent::Key { key: Key::Tab, modifiers: Modifiers::default(), repeat: false }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let base_caret = base.ime.as_ref().unwrap().caret;
    let base_clip = base.ir.ops.iter().find_map(|op| match op {
        RenderOp::ClipPush { rect, .. } => Some(*rect),
        _ => None,
    }).unwrap();
    let thumb_color = Theme::std().colors["thing.scrollbar.thumb"];
    let base_thumb = base.ir.ops.iter().find_map(|op| match op {
        RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == thumb_color => Some(*rect),
        _ => None,
    }).unwrap();
    let focus_color = Theme::std().colors["thing.focus"];
    let base_focus = base.ir.ops.iter().find_map(|op| match op {
        RenderOp::StrokeRect { rect, fill: FillPaint::Solid(c), .. } if *c == focus_color => Some(*rect),
        _ => None,
    }).unwrap();
    let ovr_color = rgba_u8(90, 90, 10, 255);
    let base_ovr = base.ir.ops.iter().find_map(|op| match op {
        RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == ovr_color => Some(*rect),
        _ => None,
    }).unwrap();
    let layouts_before = core.layout_count();

    // Update translate to (40, 25): layout_count MUST NOT change, while clip, focus ring,
    // scrollbar thumb, IME caret, and anchored overlay ALL move by (40, 25)!
    state.put_value(
        addr("tr"),
        StateValue::Record(vec![("X".into(), StateValue::Float(40.0)), ("Y".into(), StateValue::Float(25.0))]),
    );
    let shifted = core.frame(frame_at(3, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.layout_count(), layouts_before, "translate must not trigger Taffy layout");

    let sh_caret = shifted.ime.as_ref().unwrap().caret;
    let sh_clip = shifted.ir.ops.iter().find_map(|op| match op {
        RenderOp::ClipPush { rect, .. } => Some(*rect),
        _ => None,
    }).unwrap();
    let sh_thumb = shifted.ir.ops.iter().find_map(|op| match op {
        RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == thumb_color => Some(*rect),
        _ => None,
    }).unwrap();
    let sh_focus = shifted.ir.ops.iter().find_map(|op| match op {
        RenderOp::StrokeRect { rect, fill: FillPaint::Solid(c), .. } if *c == focus_color => Some(*rect),
        _ => None,
    }).unwrap();
    let sh_ovr = shifted.ir.ops.iter().find_map(|op| match op {
        RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == ovr_color => Some(*rect),
        _ => None,
    }).unwrap();

    assert_eq!((sh_caret.x, sh_caret.y), (base_caret.x + 40.0, base_caret.y + 25.0));
    assert_eq!((sh_clip.x, sh_clip.y), (base_clip.x + 40.0, base_clip.y + 25.0));
    assert_eq!((sh_thumb.x, sh_thumb.y), (base_thumb.x + 40.0, base_thumb.y + 25.0));
    assert_eq!((sh_focus.x, sh_focus.y), (base_focus.x + 40.0, base_focus.y + 25.0));
    assert_eq!((sh_ovr.x, sh_ovr.y), (base_ovr.x + 40.0, base_ovr.y + 25.0));
}

#[test]
fn translated_pure_scroll_container_moves_own_focus_ring() {
    let mut scroll_style = sized_style(140.0, 60.0);
    scroll_style.overflow = Overflow::Scroll;
    scroll_style.direction = Direction::Column;

    let mut spacer_style = sized_style(120.0, 200.0);
    spacer_style.shrink = non_neg(0.0);
    let spacer = Node::Box(BoxNode {
        common: common("spacer"),
        style: spacer_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let scroller = Node::Box(BoxNode {
        common: NodeCommon {
            translate: Some(TranslateVal {
                x: ValFiniteF64::Bind(bind_member("tr", "X")),
                y: ValFiniteF64::Bind(bind_member("tr", "Y")),
            }),
            ..common("scroller")
        },
        style: scroll_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![spacer],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let document = doc("scroll-focus", boxed("root", vec![scroller]), vec![]);
    let mut state = MemState::new();
    state.put_value(
        addr("tr"),
        StateValue::Record(vec![("X".into(), StateValue::Float(0.0)), ("Y".into(), StateValue::Float(0.0))]),
    );
    let (mut core, mut ids) = setup_core(&document, &mut state, Config::new("renderer.test"));
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });
    // Pure Scroll container with no focusable children takes Tab focus directly and renders its own padding ring.
    let base = core.frame(
        frame_at(2, vec![InputEvent::Key { key: Key::Tab, modifiers: Modifiers::default(), repeat: false }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let focus_color = Theme::std().colors["thing.focus"];
    let base_ring = base.ir.ops.iter().find_map(|op| match op {
        RenderOp::StrokeRect { rect, fill: FillPaint::Solid(c), .. } if *c == focus_color => Some(*rect),
        _ => None,
    }).unwrap();
    let layouts_before = core.layout_count();

    state.put_value(
        addr("tr"),
        StateValue::Record(vec![("X".into(), StateValue::Float(35.0)), ("Y".into(), StateValue::Float(18.0))]),
    );
    let shifted = core.frame(frame_at(3, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.layout_count(), layouts_before);
    let sh_ring = shifted.ir.ops.iter().find_map(|op| match op {
        RenderOp::StrokeRect { rect, fill: FillPaint::Solid(c), .. } if *c == focus_color => Some(*rect),
        _ => None,
    }).unwrap();
    assert_eq!((sh_ring.x, sh_ring.y, sh_ring.w, sh_ring.h), (base_ring.x + 35.0, base_ring.y + 18.0, base_ring.w, base_ring.h));
}

#[test]
fn non_layout_update_while_select_session_overlay_open_zero_relayout() {
    let select = Node::Select(SelectNode {
        common: common("sel"),
        options: OptionList::Literal(LiteralOptions {
            options: vec![
                SelectOption { value: "a".into(), label: "Alpha".into() },
                SelectOption { value: "b".into(), label: "Beta".into() },
            ],
        }),
        value: bind_member("ui", "Choice"),
        on_change: command("sel.change"),
        enabled: None,
    });
    let marker = Node::Box(BoxNode {
        common: NodeCommon {
            translate: Some(TranslateVal {
                x: ValFiniteF64::Bind(bind_member("ui", "X")),
                y: ValFiniteF64::Bind(bind_member("ui", "Y")),
            }),
            ..common("marker")
        },
        style: sized_style(30.0, 20.0),
        paint: Paint {
            background: Some(solid(ColorVal::Bind(bind_member("ui", "Bg")))),
            border: None,
            radii: radii(0.0),
            shadow: None,
        },
        role: Role::Group,
        children: vec![],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let mut root_style = sized_style(400.0, 300.0);
    root_style.direction = Direction::Column;
    let root = Node::Box(BoxNode {
        common: common("root"),
        style: root_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![select, marker],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let document = doc("sel-open", root, vec![decl("sel.change", &["sel"], None)]);
    let mut state = MemState::new();
    state.put_value(
        addr("ui"),
        StateValue::Record(vec![
            ("Choice".into(), StateValue::Text("a".into())),
            ("X".into(), StateValue::Float(0.0)),
            ("Y".into(), StateValue::Float(0.0)),
            ("Bg".into(), StateValue::Text("#0a141eff".into())),
        ]),
    );
    let (mut core, mut ids) = setup_core(&document, &mut state, Config::new("renderer.test"));
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });

    // Click Select to open the SessionOverlay dropdown.
    let open = core.frame(
        frame_at(2, vec![
            InputEvent::PointerDown { at: (10.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            InputEvent::PointerUp { at: (10.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let initial_color = rgba_u8(10, 20, 30, 255);
    let base_marker = open.ir.ops.iter().find_map(|op| match op {
        RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == initial_color => Some(*rect),
        _ => None,
    }).expect("marker painted while Select dropdown open");
    // Confirm SessionOverlay rows are open and rendered ("Beta" appears in the chooser list).
    let has_dropdown = open.ir.ops.iter().any(|op| match op {
        RenderOp::Text { run: thing_core::render::TextRunRef::Glyphs { glyphs, .. }, .. } => {
            let s: String = open.ir.glyphs(*glyphs).unwrap().iter().map(|g| char::from_u32(g.id).unwrap()).collect();
            s == "Beta"
        }
        _ => false,
    });
    assert!(has_dropdown, "Select dropdown should be open");
    let layouts_open = core.layout_count();

    // Update non-layout bound translate + ColorVal while SessionOverlay remains open.
    let next_color = rgba_u8(200, 100, 50, 255);
    state.put_value(
        addr("ui"),
        StateValue::Record(vec![
            ("Choice".into(), StateValue::Text("a".into())),
            ("X".into(), StateValue::Float(55.0)),
            ("Y".into(), StateValue::Float(33.0)),
            ("Bg".into(), StateValue::Text("#c86432ff".into())),
        ]),
    );
    let updated = core.frame(frame_at(3, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.layout_count(), layouts_open, "non-layout update under open SessionOverlay must not relayout");

    let new_marker = updated.ir.ops.iter().find_map(|op| match op {
        RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == next_color => Some(*rect),
        _ => None,
    }).expect("updated ColorVal must appear immediately on next frame");
    assert_eq!(
        (new_marker.x, new_marker.y),
        (base_marker.x + 55.0, base_marker.y + 33.0),
        "updated translate must appear immediately on next frame"
    );
    let still_open = updated.ir.ops.iter().any(|op| match op {
        RenderOp::Text { run: thing_core::render::TextRunRef::Glyphs { glyphs, .. }, .. } => {
            let s: String = updated.ir.glyphs(*glyphs).unwrap().iter().map(|g| char::from_u32(g.id).unwrap()).collect();
            s == "Beta"
        }
        _ => false,
    });
    assert!(still_open, "SessionOverlay must remain open across non-layout updates");
}

#[test]
fn reset_drafts_drops_pending_debounced_text_change() {
    let ti = Node::TextInput(TextInputNode {
        common: common("deb"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text(""),
        submit: command("deb.submit"),
        on_change: Some(command("deb.live")),
        enabled: None,
        read_only: None,
        max_length: None,
    });
    let document = doc("deb-reset", boxed("root", vec![ti]), vec![decl("deb.submit", &["deb"], None), decl("deb.live", &[], None)]);
    let mut state = MemState::new();
    let mut cfg = Config::new("renderer.test");
    cfg.text_change_debounce_ms = 100;
    let (mut core, mut ids) = setup_core(&document, &mut state, cfg);
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });
    core.frame(frame_at(2, vec![InputEvent::Key { key: Key::Tab, modifiers: Modifiers::default(), repeat: false }]), Ports { state: &mut state, ids: &mut ids });

    // Type 'a' -> debounced until t=110
    let typed = core.frame(frame_at(10, vec![InputEvent::Text("a".into())]), Ports { state: &mut state, ids: &mut ids });
    assert!(typed.outbound.is_empty());
    assert_eq!(typed.next_wake, Some(Timestamp(110)));

    // Surface-scoped reset_drafts clears the armed debounced TextChange stream.
    core.reset_drafts(Some(&document.record_key()));
    let after1 = core.frame(frame_at(110, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(after1.outbound.is_empty(), "reset_drafts(Some) must drop pending debounced on_change");
    assert_eq!(after1.next_wake, None);
    let after2 = core.frame(frame_at(250, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(after2.outbound.is_empty());

    // Global reset_drafts(None) likewise clears armed debounced TextChange.
    let typed2 = core.frame(frame_at(300, vec![InputEvent::Text("b".into())]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(typed2.next_wake, Some(Timestamp(400)));
    core.reset_drafts(None);
    let after3 = core.frame(frame_at(500, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(after3.outbound.is_empty(), "reset_drafts(None) must drop pending debounced on_change");
    assert_eq!(after3.next_wake, None);
}

#[test]
fn modal_opening_cancels_active_slider_drag_restores_prior_and_drops_scrub() {
    let slider = Node::Slider(SliderNode {
        common: common("vol"),
        min: fin(0.0),
        max: fin(100.0),
        step: non_neg(1.0),
        value: lit_number(10.0),
        commit: command("vol.commit"),
        on_scrub: Some(command("vol.scrub")),
        enabled: None,
    });
    let btn = Node::Button(ButtonNode {
        common: common("inspect"),
        content: vec![text("btn_lbl", "Inspect")],
        on_activate: command("vol.inspect"),
        enabled: lit_bool(true),
        active: None,
        tooltip_node: None,
        arg: None,
    });
    let modal = Node::Overlay(OverlayNode {
        common: NodeCommon { visible: ValBool::Bind(bind_member("m", "Open")), ..common("modal") },
        anchor: Anchor::Viewport,
        modal: true,
        dismiss: command("modal.dismiss"),
        children: vec![],
    });
    let mut root_style = sized_style(200.0, 120.0);
    root_style.direction = Direction::Column;
    let root = Node::Box(BoxNode {
        common: common("root"),
        style: root_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![slider, btn, modal],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let document = doc(
        "modal-slider",
        root,
        vec![
            decl("vol.commit", &["vol"], None),
            decl("vol.scrub", &[], None),
            decl("vol.inspect", &["vol"], None),
            decl("modal.dismiss", &[], None),
        ],
    );
    let mut state = MemState::new();
    state.put_value(addr("m"), StateValue::Record(vec![("Open".into(), StateValue::Bool(false))]));
    let (mut core, mut ids) = setup_core(&document, &mut state, Config::new("renderer.test"));
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });

    // Seed prior draft = 25.0 via an initial slider commit (clear_drafts = false).
    let seed = core.frame(
        frame_at(2, vec![
            InputEvent::PointerDown { at: (40.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            InputEvent::PointerUp { at: (40.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut ids },
    );
    for inv in &seed.outbound {
        complete(&mut state, inv, false, None);
    }
    core.frame(frame_at(3, vec![]), Ports { state: &mut state, ids: &mut ids });

    // Start a second drag at 50% (fires on_scrub #1) and move to 80% while #1 is in-flight (queues pending SliderScrub).
    let down = core.frame(
        frame_at(4, vec![InputEvent::PointerDown { at: (80.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(down.outbound.len(), 1);
    assert_eq!(down.outbound[0].command, "vol.scrub");
    assert!(core.has_active_press());
    let mv = core.frame(
        frame_at(5, vec![InputEvent::PointerMove { at: (128.0, 10.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(mv.outbound.is_empty());

    // Open modal overlay over the active slider drag: reconcile must cancel Press::Drag,
    // restore prior draft (25.0), and drop pending SliderScrub (80.0).
    state.put_value(addr("m"), StateValue::Record(vec![("Open".into(), StateValue::Bool(true))]));
    core.frame(frame_at(6, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(!core.has_active_press(), "modal opening must cancel active slider Press::Drag");

    // Settle in-flight scrub and dismiss modal; pending 80% scrub must NOT fire, and PointerUp must NOT commit.
    complete(&mut state, &down.outbound[0], false, None);
    state.put_value(addr("m"), StateValue::Record(vec![("Open".into(), StateValue::Bool(false))]));
    let after_settle = core.frame(
        frame_at(7, vec![InputEvent::PointerUp { at: (128.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(after_settle.outbound.is_empty(), "queued scrub and commit must not fire after modal cancelled drag");

    // Inspect captured value on slider: prior draft (25.0) was restored!
    core.activate(Activation { node: "inspect".into(), kind: ActivationKind::Press }, Timestamp(8), Ports { state: &mut state, ids: &mut ids });
    let inspected = core.frame(frame_at(8, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(inspected.outbound.len(), 1);
    assert_eq!(inspected.outbound[0].command, "vol.inspect");
    assert_eq!(inspected.outbound[0].captured[0].value, InputValue::Number(NumberValue { value: fin(25.0) }));
}

#[test]
fn escape_mid_slider_drag_cancels_drag_restores_prior_and_drops_scrub() {
    let slider = Node::Slider(SliderNode {
        common: common("vol"),
        min: fin(0.0),
        max: fin(100.0),
        step: non_neg(1.0),
        value: lit_number(10.0),
        commit: command("vol.commit"),
        on_scrub: Some(command("vol.scrub")),
        enabled: None,
    });
    let btn = Node::Button(ButtonNode {
        common: common("inspect"),
        content: vec![text("btn_lbl", "Inspect")],
        on_activate: command("vol.inspect"),
        enabled: lit_bool(true),
        active: None,
        tooltip_node: None,
        arg: None,
    });
    let mut modal_box_style = sized_style(200.0, 120.0);
    modal_box_style.direction = Direction::Column;
    let modal = Node::Overlay(OverlayNode {
        common: common("modal"),
        anchor: Anchor::Viewport,
        modal: true,
        dismiss: command("modal.dismiss"),
        children: vec![Node::Box(BoxNode {
            common: common("panel"),
            style: modal_box_style,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![slider, btn],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        })],
    });
    let document = doc(
        "esc-slider",
        boxed("root", vec![modal]),
        vec![
            decl("vol.commit", &["vol"], None),
            decl("vol.scrub", &[], None),
            decl("vol.inspect", &["vol"], None),
            decl("modal.dismiss", &[], None),
        ],
    );
    let mut state = MemState::new();
    let (mut core, mut ids) = setup_core(&document, &mut state, Config::new("renderer.test"));
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });

    // Seed prior draft = 25.0 via an initial slider commit (clear_drafts = false).
    let seed = core.frame(
        frame_at(2, vec![
            InputEvent::PointerDown { at: (40.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            InputEvent::PointerUp { at: (40.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut ids },
    );
    for inv in &seed.outbound {
        complete(&mut state, inv, false, None);
    }
    core.frame(frame_at(3, vec![]), Ports { state: &mut state, ids: &mut ids });

    // Start dragging slider at 50% (fires on_scrub #1), move to 80% while #1 in-flight (queues pending SliderScrub).
    let down = core.frame(
        frame_at(4, vec![InputEvent::PointerDown { at: (80.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(down.outbound.len(), 1);
    assert_eq!(down.outbound[0].command, "vol.scrub");
    assert!(core.has_active_press());
    core.frame(
        frame_at(5, vec![InputEvent::PointerMove { at: (128.0, 10.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );

    // Press Escape mid-drag: must cancel Press::Drag BEFORE dismissing modal, restore prior (25.0), and drop pending scrub!
    let esc1 = core.frame(
        frame_at(6, vec![InputEvent::Key { key: Key::Escape, modifiers: Modifiers::default(), repeat: false }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(esc1.outbound.is_empty(), "first Escape cancels drag rather than dismissing modal");
    assert!(!core.has_active_press(), "Escape must cancel Press::Drag");

    // Settle first scrub + send PointerUp -> neither pending scrub nor vol.commit may fire.
    complete(&mut state, &down.outbound[0], false, None);
    let after_up = core.frame(
        frame_at(7, vec![InputEvent::PointerUp { at: (128.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(after_up.outbound.is_empty());

    // Inspect slider draft: prior value (25.0) was restored.
    core.activate(Activation { node: "inspect".into(), kind: ActivationKind::Press }, Timestamp(8), Ports { state: &mut state, ids: &mut ids });
    let inspected = core.frame(frame_at(8, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(inspected.outbound.len(), 1);
    assert_eq!(inspected.outbound[0].captured[0].value, InputValue::Number(NumberValue { value: fin(25.0) }));

    // Subsequent Escape now dismisses the modal normally.
    let esc2 = core.frame(
        frame_at(9, vec![InputEvent::Key { key: Key::Escape, modifiers: Modifiers::default(), repeat: false }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(esc2.outbound.len(), 1);
    assert_eq!(esc2.outbound[0].command, "modal.dismiss");
}
