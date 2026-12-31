//! Cut 3 integration tests: Core interactive pointer/wheel routing, `HostHints`,
//! `would_start_pointer_press` / `has_active_pointer_press`, Option C 9-step shortcut precedence,
//! `confirming` gating, `SessionOverlay` multi-button isolation, `reconcile` lifecycle, and
//! post-`draw()` `flush_pending` (including `LayoutError::Frame` / `LayoutError::OutOfRange`).

use thing_contract::{
    Anchor, Bind, BoolSource, ButtonNode, CapturedInput, CharKey, ColorRef, CommandDecl, CommandId,
    CommandInvocation, CommandResult, ContentAlign, DatabaseEntry, Direction, FunctionKey,
    InputKind, InputValue, ItemAlign, KeyModifiers, LiteralOptions, Node, NodeCommon, OptionList,
    Overflow, OverlayNode, PathLineTo, PathMoveTo, PathNode, PathOp, PointerEventPayload,
    PointerPhase, ProviderId, RecordKey, SchemaId, SelectNode, SelectOption, Seq, ShortcutDecl,
    ShortcutKey, SliderNode, StateRef, StateSource, SurfaceDocument, TextInputNode, TextValue,
    ThemeToken, Version, WheelEventPayload, wire,
};
use thing_core::command::{Activation, ActivationKind};
use thing_core::diagnostic::Code;
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton, WheelUnit};
use thing_core::layout::{Metrics, Rect};
use thing_core::port::{Address, StateValue};
use thing_core::render::RenderOp;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, CursorShape, FrameInput, FrameOutput, HostHints, Ports};
use thing_testkit::build::*;
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;

const PROVIDER: &str = "provider.interactive";
const MODES: [(Metrics, f32); 3] = [(Metrics::Pixels, 1.0), (Metrics::Pixels, 1.5), (Metrics::Cells, 1.0)];

fn measure(metrics: Metrics) -> FixedMeasure {
    match metrics {
        Metrics::Pixels => FixedMeasure::pixels(),
        Metrics::Cells => FixedMeasure::cells(),
    }
}

fn viewport(metrics: Metrics) -> (f32, f32) {
    match metrics {
        Metrics::Pixels => (400.0, 320.0),
        Metrics::Cells => (50.0, 20.0),
    }
}

fn ptr_decl(id: &str) -> CommandDecl {
    CommandDecl {
        id: CommandId::new(id),
        payload_schema: SchemaId::new(PointerEventPayload::SCHEMA_NAME),
        captures: vec![],
        confirm: None,
    }
}

fn whl_decl(id: &str) -> CommandDecl {
    CommandDecl {
        id: CommandId::new(id),
        payload_schema: SchemaId::new(WheelEventPayload::SCHEMA_NAME),
        captures: vec![],
        confirm: None,
    }
}

fn cmd_decl(id: &str, confirm: Option<&str>) -> CommandDecl {
    CommandDecl {
        id: CommandId::new(id),
        payload_schema: SchemaId::new(format!("gamecult.thing.test.{id}.v1")),
        captures: vec![],
        confirm: confirm.map(str::to_string),
    }
}

fn sized_box(
    id: &str,
    w: f64,
    h: f64,
    bg: Option<&str>,
    overflow: Overflow,
    on_pointer: Option<&str>,
    on_wheel: Option<&str>,
    children: Vec<Node>,
) -> Node {
    let Node::Box(mut b) = boxed(id, children) else { unreachable!() };
    b.style.padding = edges(px(0.0));
    b.style.margin = edges(px(0.0));
    b.style.gap = size2(px(0.0), px(0.0));
    b.style.size = size2(px(w), px(h));
    b.style.grow = 0.0;
    b.style.align_items = ItemAlign::Start;
    b.style.justify_content = ContentAlign::Start;
    b.style.overflow = overflow;
    b.paint = plain_paint();
    b.paint.background = bg.map(|t| solid(ColorRef::Token(ThemeToken { name: t.into() })));
    b.on_pointer = on_pointer.map(command);
    b.on_wheel = on_wheel.map(command);
    Node::Box(b)
}

fn root_col(children: Vec<Node>) -> Node {
    let Node::Box(mut b) = boxed("root", children) else { unreachable!() };
    b.style.padding = edges(px(0.0));
    b.style.margin = edges(px(0.0));
    b.style.gap = size2(px(0.0), px(0.0));
    b.style.grow = 0.0;
    b.style.align_items = ItemAlign::Start;
    b.style.justify_content = ContentAlign::Start;
    b.paint = plain_paint();
    Node::Box(b)
}

fn btn(id: &str, cmd: &str, enabled: bool) -> Node {
    Node::Button(ButtonNode {
        common: common(id),
        content: vec![text(&format!("{id}-lbl"), id)],
        on_activate: command(cmd),
        enabled: lit_bool(enabled),
        active: None,
    })
}

fn text_input(id: &str, initial: &str, cmd: &str) -> Node {
    Node::TextInput(TextInputNode {
        common: common(id),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text(initial),
        submit: command(cmd),
    })
}

fn slider(id: &str, cmd: &str) -> Node {
    Node::Slider(SliderNode {
        common: common(id),
        min: 0.0,
        max: 100.0,
        step: 10.0,
        value: lit_number(50.0),
        commit: command(cmd),
    })
}

fn select_node(id: &str, cmd: &str) -> Node {
    Node::Select(SelectNode {
        common: common(id),
        options: OptionList::Literal(LiteralOptions {
            options: vec![
                SelectOption { value: "a".into(), label: "Alpha".into() },
                SelectOption { value: "b".into(), label: "Beta".into() },
            ],
        }),
        value: record_bind(path(&["Choice"]), None),
        on_change: command(cmd),
    })
}

fn doc(version: i64, root: Node, commands: Vec<CommandDecl>, shortcuts: Vec<ShortcutDecl>) -> SurfaceDocument {
    SurfaceDocument {
        provider_id: ProviderId::new(PROVIDER),
        label: seg("main"),
        version: ver(version),
        title: "interactive".into(),
        root,
        commands,
        shortcuts,
    }
}

fn mods() -> Modifiers {
    Modifiers::default()
}

fn key_ev(key: Key, modifiers: Modifiers, repeat: bool) -> InputEvent {
    InputEvent::Key { key, modifiers, repeat }
}

fn decode_ptr(inv: &CommandInvocation) -> PointerEventPayload {
    assert_eq!(inv.payload.schema.as_str(), PointerEventPayload::SCHEMA_NAME);
    wire::decode_pointer_event(&inv.payload).expect("valid PointerEventPayload")
}

fn decode_whl(inv: &CommandInvocation) -> WheelEventPayload {
    assert_eq!(inv.payload.schema.as_str(), WheelEventPayload::SCHEMA_NAME);
    wire::decode_wheel_event(&inv.payload).expect("valid WheelEventPayload")
}

fn complete(state: &mut MemState, inv: &CommandInvocation) {
    let res = CommandResult::completed(inv, Seq::FIRST, None, false, None);
    state.put(&ProviderId::new(PROVIDER), &res);
}

fn surface_address(d: &SurfaceDocument) -> Address {
    Address {
        provider: d.provider_id.clone(),
        schema: SchemaId::new(SurfaceDocument::SCHEMA_NAME),
        key: RecordKey::new(d.record_key()),
    }
}

struct Host {
    core: Core,
    state: MemState,
    ids: SeqIds,
    metrics: Metrics,
    scale: f32,
    tick: i64,
}

impl Host {
    fn new(document: &SurfaceDocument, mode: (Metrics, f32)) -> Self {
        let mut state = MemState::new();
        state.put(&document.provider_id, document);
        state.put_value(
            Address {
                provider: ProviderId::new("provider.a"),
                schema: SchemaId::new("gamecult.thing.test.v1"),
                key: RecordKey::new("row-1"),
            },
            StateValue::Record(vec![("Choice".into(), StateValue::Text("a".into()))]),
        );
        let mut core = Core::new(Config::new(mode.0, "renderer.test"), Box::new(measure(mode.0)));
        core.show(document.provider_id.clone(), RecordKey::new(document.record_key()));
        let mut host = Self { core, state, ids: SeqIds::new(), metrics: mode.0, scale: mode.1, tick: 0 };
        host.frame(vec![]);
        host
    }

    fn frame(&mut self, events: Vec<InputEvent>) -> FrameOutput {
        self.tick += 10;
        self.core.frame(
            FrameInput { now: Timestamp(self.tick), viewport: viewport(self.metrics), scale: self.scale, events },
            Ports { state: &mut self.state, ids: &mut self.ids },
        )
    }

    fn frame_in(&mut self, vp: (f32, f32), events: Vec<InputEvent>) -> FrameOutput {
        self.tick += 10;
        self.core.frame(
            FrameInput { now: Timestamp(self.tick), viewport: vp, scale: self.scale, events },
            Ports { state: &mut self.state, ids: &mut self.ids },
        )
    }

    fn publish(&mut self, document: &SurfaceDocument) {
        self.state.put(&document.provider_id, document);
    }

    fn fill_rects(&self, out: &FrameOutput) -> Vec<Rect> {
        out.ir
            .ops
            .iter()
            .filter_map(|op| match op {
                RenderOp::FillRect { rect, .. } => Some(*rect),
                _ => None,
            })
            .collect()
    }
}

fn mid(r: Rect) -> (f32, f32) {
    (r.x + r.w * 0.5, r.y + r.h * 0.5)
}

fn flag_bind(key: &str) -> BoolSource {
    BoolSource::Bound(Bind {
        source: StateSource::Record(StateRef {
            provider: Some(ProviderId::new(PROVIDER)),
            schema: SchemaId::new("gamecult.thing.test.flag.v1"),
            key: RecordKey::new(key),
        }),
        member: path(&["Open"]),
        format: None,
    })
}

fn set_flag(state: &mut MemState, key: &str, open: bool) {
    state.put_value(
        Address {
            provider: ProviderId::new(PROVIDER),
            schema: SchemaId::new("gamecult.thing.test.flag.v1"),
            key: RecordKey::new(key),
        },
        StateValue::Record(vec![("Open".into(), StateValue::Bool(open))]),
    );
}

#[test]
fn intra_frame_down_move_up_emits_in_order_with_matching_version_across_modes() {
    let canvas = sized_box("canvas", 160.0, 80.0, Some("thing.surface"), Overflow::Visible, Some("ptr"), None, vec![]);
    let d = doc(1, root_col(vec![canvas]), vec![ptr_decl("ptr")], vec![]);

    for mode in MODES {
        let mut host = Host::new(&d, mode);
        let first = host.frame(vec![]);
        let rect = host.fill_rects(&first)[0];
        let p0 = (rect.x + rect.w * 0.25, rect.y + rect.h * 0.25);
        let p1 = (rect.x + rect.w * 0.75, rect.y + rect.h * 0.50);
        let p2 = (rect.x + rect.w * 0.50, rect.y + rect.h * 0.75);

        let out = host.frame(vec![
            InputEvent::PointerDown { at: p0, button: PointerButton::Primary, modifiers: mods() },
            InputEvent::PointerMove { at: p1, modifiers: mods() },
            InputEvent::PointerUp { at: p2, button: PointerButton::Primary, modifiers: mods() },
        ]);
        assert!(out.diagnostics.is_empty(), "{mode:?}: {:?}", out.diagnostics);
        assert_eq!(out.outbound.len(), 3, "{mode:?}");
        assert!(!host.core.has_active_pointer_press(), "{mode:?}");

        let phases: Vec<PointerPhase> = out.outbound.iter().map(|i| decode_ptr(i).phase()).collect();
        assert_eq!(phases, vec![PointerPhase::Down, PointerPhase::Move, PointerPhase::Up], "{mode:?}");
        assert!(out.outbound.iter().all(|i| i.surface_version == Version::new(1).unwrap()), "{mode:?}");

        let pay0 = decode_ptr(&out.outbound[0]);
        let pay1 = decode_ptr(&out.outbound[1]);
        let pay2 = decode_ptr(&out.outbound[2]);
        assert!((pay0.x() - 0.25).abs() < 1e-3 && (pay0.y() - 0.25).abs() < 1e-3, "{mode:?}: {pay0:?}");
        assert!((pay1.x() - 0.75).abs() < 1e-3 && (pay1.y() - 0.50).abs() < 1e-3, "{mode:?}: {pay1:?}");
        assert!((pay2.x() - 0.50).abs() < 1e-3 && (pay2.y() - 0.75).abs() < 1e-3, "{mode:?}: {pay2:?}");
        assert!((pay0.width() - f64::from(rect.w)).abs() < 1e-3, "{mode:?}");
        assert!((pay0.height() - f64::from(rect.h)).abs() < 1e-3, "{mode:?}");
    }
}

#[test]
fn primary_scrub_unclamped_and_middle_secondary_pan_over_inner_button_across_modes() {
    let inner_btn = btn("inner-btn", "click", true);
    let canvas = sized_box(
        "canvas",
        200.0,
        100.0,
        Some("thing.surface"),
        Overflow::Visible,
        Some("ptr"),
        None,
        vec![inner_btn],
    );
    let d = doc(
        1,
        root_col(vec![canvas]),
        vec![ptr_decl("ptr"), cmd_decl("click", None)],
        vec![],
    );

    for mode in MODES {
        let mut host = Host::new(&d, mode);
        let first = host.frame(vec![]);
        let rects = host.fill_rects(&first);
        let canvas_rect = rects[0];
        let btn_rect = rects[1];
        let btn_pt = mid(btn_rect);
        let canvas_only_pt = (canvas_rect.x + canvas_rect.w - 0.5, canvas_rect.y + canvas_rect.h - 0.5);

        // Primary on inner button hits button, NOT canvas on_pointer.
        assert!(!host.core.would_start_pointer_press(btn_pt, PointerButton::Primary), "{mode:?}");
        assert!(host.core.would_start_pointer_press(btn_pt, PointerButton::Middle), "{mode:?}");
        assert!(host.core.would_start_pointer_press(btn_pt, PointerButton::Secondary), "{mode:?}");
        assert!(host.core.would_start_pointer_press(canvas_only_pt, PointerButton::Primary), "{mode:?}");

        let click = host.frame(vec![
            InputEvent::PointerDown { at: btn_pt, button: PointerButton::Primary, modifiers: mods() },
            InputEvent::PointerUp { at: btn_pt, button: PointerButton::Primary, modifiers: mods() },
        ]);
        assert_eq!(click.outbound.len(), 1, "{mode:?}");
        assert_eq!(click.outbound[0].command.as_str(), "click", "{mode:?}");
        complete(&mut host.state, &click.outbound[0]);

        // Middle drag starting OVER the inner button hits enclosing canvas on_pointer and sends unclamped coords!
        let outside_left = (canvas_rect.x - canvas_rect.w * 0.5, canvas_rect.y - canvas_rect.h * 0.25);
        let outside_right = (canvas_rect.x + canvas_rect.w * 1.5, canvas_rect.y + canvas_rect.h * 1.25);
        let down = host.frame(vec![InputEvent::PointerDown {
            at: btn_pt,
            button: PointerButton::Middle,
            modifiers: mods(),
        }]);
        assert!(host.core.has_active_pointer_press(), "{mode:?}");
        assert_eq!(down.outbound.len(), 1, "{mode:?}");
        assert_eq!(decode_ptr(&down.outbound[0]).button(), thing_contract::PointerButton::Middle, "{mode:?}");
        assert_eq!(decode_ptr(&down.outbound[0]).phase(), PointerPhase::Down, "{mode:?}");

        let mv = host.frame(vec![InputEvent::PointerMove { at: outside_left, modifiers: mods() }]);
        assert_eq!(mv.outbound.len(), 1, "{mode:?}");
        let p_mv = decode_ptr(&mv.outbound[0]);
        assert_eq!(p_mv.phase(), PointerPhase::Move, "{mode:?}");
        assert!(p_mv.x() < 0.0 && p_mv.y() < 0.0, "{mode:?}: unclamped negative {p_mv:?}");

        let up = host.frame(vec![InputEvent::PointerUp {
            at: outside_right,
            button: PointerButton::Middle,
            modifiers: mods(),
        }]);
        assert!(!host.core.has_active_pointer_press(), "{mode:?}");
        assert_eq!(up.outbound.len(), 1, "{mode:?}");
        let p_up = decode_ptr(&up.outbound[0]);
        assert_eq!(p_up.phase(), PointerPhase::Up, "{mode:?}");
        assert!(p_up.x() > 1.0 && p_up.y() > 1.0, "{mode:?}: unclamped > 1 {p_up:?}");

        // Shift+Primary pan on canvas carries shift modifier.
        let shift = Modifiers { shift: true, ..mods() };
        let sh = host.frame(vec![
            InputEvent::PointerDown { at: canvas_only_pt, button: PointerButton::Primary, modifiers: shift },
            InputEvent::PointerUp { at: canvas_only_pt, button: PointerButton::Primary, modifiers: shift },
        ]);
        assert_eq!(sh.outbound.len(), 2, "{mode:?}");
        assert!(decode_ptr(&sh.outbound[0]).modifiers().shift, "{mode:?}");
        assert_eq!(decode_ptr(&sh.outbound[0]).button(), thing_contract::PointerButton::Primary, "{mode:?}");
    }
}

#[test]
fn multi_button_chords_same_button_recovery_and_cancel_plus_focus_false_emits_once() {
    let canvas = sized_box("canvas", 160.0, 80.0, Some("thing.surface"), Overflow::Visible, Some("ptr"), None, vec![]);
    let d = doc(1, root_col(vec![canvas]), vec![ptr_decl("ptr")], vec![]);
    let mut host = Host::new(&d, MODES[0]);
    let first = host.frame(vec![]);
    let pt = mid(host.fill_rects(&first)[0]);

    // Hold Primary -> Middle/Secondary Down & Up are ignored, Primary remains active.
    let down = host.frame(vec![InputEvent::PointerDown { at: pt, button: PointerButton::Primary, modifiers: mods() }]);
    assert_eq!(down.outbound.len(), 1);
    assert!(host.core.has_active_pointer_press());

    let chords = host.frame(vec![
        InputEvent::PointerDown { at: pt, button: PointerButton::Middle, modifiers: mods() },
        InputEvent::PointerUp { at: pt, button: PointerButton::Middle, modifiers: mods() },
        InputEvent::PointerDown { at: pt, button: PointerButton::Secondary, modifiers: mods() },
        InputEvent::PointerUp { at: pt, button: PointerButton::Secondary, modifiers: mods() },
    ]);
    assert!(chords.outbound.is_empty(), "chords must be ignored while Primary held");
    assert!(host.core.has_active_pointer_press());

    // Same-button PointerDown emits Cancel once then starts a new Down.
    let recover = host.frame(vec![InputEvent::PointerDown { at: pt, button: PointerButton::Primary, modifiers: mods() }]);
    let phases: Vec<PointerPhase> = recover.outbound.iter().map(|i| decode_ptr(i).phase()).collect();
    assert_eq!(phases, vec![PointerPhase::Cancel, PointerPhase::Down]);
    assert!(host.core.has_active_pointer_press());

    // PointerCancel followed by Focus(false) emits Cancel EXACTLY ONCE.
    let cancel_and_blur = host.frame(vec![InputEvent::PointerCancel, InputEvent::Focus(false)]);
    let phases: Vec<PointerPhase> = cancel_and_blur.outbound.iter().map(|i| decode_ptr(i).phase()).collect();
    assert_eq!(phases, vec![PointerPhase::Cancel]);
    assert!(!host.core.has_active_pointer_press());

    // Reverse chord check: holding Middle ignores Primary/Secondary; Focus(false) alone emits Cancel once.
    host.frame(vec![InputEvent::PointerDown { at: pt, button: PointerButton::Middle, modifiers: mods() }]);
    let ignored = host.frame(vec![
        InputEvent::PointerDown { at: pt, button: PointerButton::Primary, modifiers: mods() },
        InputEvent::PointerUp { at: pt, button: PointerButton::Primary, modifiers: mods() },
    ]);
    assert!(ignored.outbound.is_empty());
    assert!(host.core.has_active_pointer_press());

    let focus_loss = host.frame(vec![InputEvent::Focus(false)]);
    assert_eq!(focus_loss.outbound.len(), 1);
    assert_eq!(decode_ptr(&focus_loss.outbound[0]).phase(), PointerPhase::Cancel);
    assert_eq!(decode_ptr(&focus_loss.outbound[0]).button(), thing_contract::PointerButton::Middle);
    assert!(!host.core.has_active_pointer_press());
}

#[test]
fn republish_mid_drag_survives_recomputes_flush_and_handles_vanish_change_delete_clear_and_modal_trap() {
    let make_doc = |v: i64, spacer_h: f64, w: f64, h: f64, on_ptr: Option<&str>, modal_open: bool| {
        let spacer = sized_box("spacer", 10.0, spacer_h, None, Overflow::Visible, None, None, vec![]);
        let canvas = sized_box("canvas", w, h, Some("thing.surface"), Overflow::Visible, on_ptr, None, vec![]);
        let mut children = vec![spacer, canvas];
        if modal_open {
            children.push(Node::Overlay(OverlayNode {
                common: common("modal"),
                anchor: Anchor::Viewport,
                modal: true,
                dismiss: command("dismiss"),
                children: vec![btn("m-btn", "dismiss", true)],
            }));
        }
        doc(
            v,
            root_col(children),
            vec![ptr_decl("ptr"), ptr_decl("ptr2"), cmd_decl("dismiss", None)],
            vec![],
        )
    };

    // 1. Survives republish when node + CommandId persist; flush_pending recomputes against new rect + stamps v2.
    let d1 = make_doc(1, 0.0, 200.0, 100.0, Some("ptr"), false);
    let mut host = Host::new(&d1, MODES[0]);
    let first = host.frame(vec![]);
    let rect1 = host.fill_rects(&first)[0];
    let down = host.frame(vec![InputEvent::PointerDown { at: mid(rect1), button: PointerButton::Primary, modifiers: mods() }]);
    assert_eq!(down.outbound.len(), 1);

    // Move #1 mints immediately (in-flight); Move #2 queues at raw_at = (120, 100).
    let mv1 = host.frame(vec![InputEvent::PointerMove { at: (rect1.x + 20.0, rect1.y + 20.0), modifiers: mods() }]);
    assert_eq!(mv1.outbound.len(), 1);
    let raw_at = (rect1.x + 120.0, rect1.y + 100.0);
    let mv2_queued = host.frame(vec![InputEvent::PointerMove { at: raw_at, modifiers: mods() }]);
    assert!(mv2_queued.outbound.is_empty());

    // Complete Move #1 AND republish v2 where canvas shifts down by 50px and shrinks to 100x50.
    complete(&mut host.state, &mv1.outbound[0]);
    let d2 = make_doc(2, 50.0, 100.0, 50.0, Some("ptr"), false);
    host.publish(&d2);
    let flushed = host.frame(vec![]);
    assert!(host.core.has_active_pointer_press(), "drag must survive matching node+command republish");
    assert_eq!(flushed.outbound.len(), 1, "pending Move must flush post-draw");
    assert_eq!(flushed.outbound[0].surface_version, Version::new(2).unwrap());
    let pay = decode_ptr(&flushed.outbound[0]);
    assert_eq!(pay.phase(), PointerPhase::Move);
    let rect2 = host.fill_rects(&flushed)[0];
    assert!((pay.width() - f64::from(rect2.w)).abs() < 1e-3);
    assert!((pay.height() - f64::from(rect2.h)).abs() < 1e-3);
    assert!((pay.local_x() - f64::from(raw_at.0 - rect2.x)).abs() < 1e-3);
    assert!((pay.local_y() - f64::from(raw_at.1 - rect2.y)).abs() < 1e-3);
    complete(&mut host.state, &flushed.outbound[0]);

    // 2. Modal trap queues Cancel ONCE and drops pending Move so stale Move never flushes!
    let mv_in_flight = host.frame(vec![InputEvent::PointerMove { at: mid(rect2), modifiers: mods() }]);
    assert_eq!(mv_in_flight.outbound.len(), 1);
    let mv_stale = host.frame(vec![InputEvent::PointerMove { at: (rect2.x + 10.0, rect2.y + 10.0), modifiers: mods() }]);
    assert!(mv_stale.outbound.is_empty());

    complete(&mut host.state, &mv_in_flight.outbound[0]);
    let d3_modal = make_doc(3, 50.0, 100.0, 50.0, Some("ptr"), true);
    host.publish(&d3_modal);
    let trapped = host.frame(vec![]);
    assert!(!host.core.has_active_pointer_press(), "modal trap must take Press::Pointer");
    assert_eq!(trapped.outbound.len(), 1, "only Cancel must flush, never stale Move");
    assert_eq!(decode_ptr(&trapped.outbound[0]).phase(), PointerPhase::Cancel);

    // 3. CommandId change drops press silently + clears pending move (NO Cancel).
    let d4 = make_doc(4, 0.0, 200.0, 100.0, Some("ptr"), false);
    host.publish(&d4);
    let f4 = host.frame(vec![]);
    let r4 = host.fill_rects(&f4)[0];
    host.frame(vec![InputEvent::PointerDown { at: mid(r4), button: PointerButton::Primary, modifiers: mods() }]);
    let m4 = host.frame(vec![InputEvent::PointerMove { at: mid(r4), modifiers: mods() }]);
    host.frame(vec![InputEvent::PointerMove { at: (r4.x + 5.0, r4.y + 5.0), modifiers: mods() }]);
    complete(&mut host.state, &m4.outbound[0]);
    host.publish(&make_doc(5, 0.0, 200.0, 100.0, Some("ptr2"), false));
    let changed = host.frame(vec![]);
    assert!(!host.core.has_active_pointer_press());
    assert!(changed.outbound.is_empty(), "command change drops silently without Cancel or Move");

    // 4. Lost on_pointer drops press silently + clears pending move.
    host.publish(&make_doc(6, 0.0, 200.0, 100.0, Some("ptr"), false));
    host.frame(vec![]);
    host.frame(vec![InputEvent::PointerDown { at: mid(r4), button: PointerButton::Primary, modifiers: mods() }]);
    let m6 = host.frame(vec![InputEvent::PointerMove { at: mid(r4), modifiers: mods() }]);
    host.frame(vec![InputEvent::PointerMove { at: (r4.x + 5.0, r4.y + 5.0), modifiers: mods() }]);
    complete(&mut host.state, &m6.outbound[0]);
    host.publish(&make_doc(7, 0.0, 200.0, 100.0, None, false));
    let lost = host.frame(vec![]);
    assert!(!host.core.has_active_pointer_press());
    assert!(lost.outbound.is_empty());

    // 5. Node vanish drops press silently + clears pending move.
    host.publish(&make_doc(8, 0.0, 200.0, 100.0, Some("ptr"), false));
    host.frame(vec![]);
    host.frame(vec![InputEvent::PointerDown { at: mid(r4), button: PointerButton::Primary, modifiers: mods() }]);
    let m8 = host.frame(vec![InputEvent::PointerMove { at: mid(r4), modifiers: mods() }]);
    host.frame(vec![InputEvent::PointerMove { at: (r4.x + 5.0, r4.y + 5.0), modifiers: mods() }]);
    complete(&mut host.state, &m8.outbound[0]);
    host.publish(&doc(9, root_col(vec![]), vec![ptr_decl("ptr")], vec![]));
    let vanished = host.frame(vec![]);
    assert!(!host.core.has_active_pointer_press());
    assert!(vanished.outbound.is_empty());

    // 6. clear_focus() and reset_drafts() drop press silently + clear pending move.
    host.publish(&make_doc(10, 0.0, 200.0, 100.0, Some("ptr"), false));
    host.frame(vec![]);
    host.frame(vec![InputEvent::PointerDown { at: mid(r4), button: PointerButton::Primary, modifiers: mods() }]);
    let m10 = host.frame(vec![InputEvent::PointerMove { at: mid(r4), modifiers: mods() }]);
    host.frame(vec![InputEvent::PointerMove { at: (r4.x + 5.0, r4.y + 5.0), modifiers: mods() }]);
    host.core.clear_focus();
    assert!(!host.core.has_active_pointer_press());
    complete(&mut host.state, &m10.outbound[0]);
    assert!(host.frame(vec![]).outbound.is_empty(), "clear_focus must drop pending Move");

    host.frame(vec![InputEvent::PointerDown { at: mid(r4), button: PointerButton::Primary, modifiers: mods() }]);
    let m11 = host.frame(vec![InputEvent::PointerMove { at: mid(r4), modifiers: mods() }]);
    host.frame(vec![InputEvent::PointerMove { at: (r4.x + 5.0, r4.y + 5.0), modifiers: mods() }]);
    host.core.reset_drafts(Some(&d1.record_key()));
    assert!(!host.core.has_active_pointer_press());
    complete(&mut host.state, &m11.outbound[0]);
    assert!(host.frame(vec![]).outbound.is_empty(), "reset_drafts must drop pending Move");

    // 7. Surface delete (!replaced) drops press silently + forgets commands & pending move.
    host.frame(vec![InputEvent::PointerDown { at: mid(r4), button: PointerButton::Primary, modifiers: mods() }]);
    let m12 = host.frame(vec![InputEvent::PointerMove { at: mid(r4), modifiers: mods() }]);
    host.frame(vec![InputEvent::PointerMove { at: (r4.x + 5.0, r4.y + 5.0), modifiers: mods() }]);
    complete(&mut host.state, &m12.outbound[0]);
    host.state.delete(&surface_address(&d1));
    let deleted = host.frame(vec![]);
    assert!(!host.core.has_active_pointer_press());
    assert!(deleted.outbound.is_empty());
}

#[test]
fn layout_error_frame_and_out_of_range_defer_flush_until_next_fresh_draw() {
    let canvas = sized_box("canvas", 200.0, 100.0, Some("thing.surface"), Overflow::Visible, Some("ptr"), None, vec![]);
    let d1 = doc(1, root_col(vec![canvas]), vec![ptr_decl("ptr")], vec![]);
    let mut host = Host::new(&d1, MODES[0]);
    let first = host.frame(vec![]);
    let rect = host.fill_rects(&first)[0];

    // Start drag, put Move #1 in-flight, queue Move #2.
    host.frame(vec![InputEvent::PointerDown { at: mid(rect), button: PointerButton::Primary, modifiers: mods() }]);
    let mv1 = host.frame(vec![InputEvent::PointerMove { at: mid(rect), modifiers: mods() }]);
    host.frame(vec![InputEvent::PointerMove { at: (rect.x + 150.0, rect.y + 50.0), modifiers: mods() }]);

    // 1. LayoutError::Frame (0x0 viewport) sets drawn_fresh = false and defers flush.
    complete(&mut host.state, &mv1.outbound[0]);
    let frame_err = host.frame_in((0.0, 0.0), vec![]);
    assert!(frame_err.outbound.is_empty(), "LayoutError::Frame must defer flush_pending");
    assert!(!host.core.would_start_pointer_press(mid(rect), PointerButton::Primary));

    // Next fresh draw flushes the deferred Move!
    let recovered = host.frame(vec![]);
    assert_eq!(recovered.outbound.len(), 1);
    assert_eq!(decode_ptr(&recovered.outbound[0]).phase(), PointerPhase::Move);
    complete(&mut host.state, &recovered.outbound[0]);

    // 2. LayoutError::OutOfRange also sets drawn_fresh = false and defers flush.
    let mv3 = host.frame(vec![InputEvent::PointerMove { at: (rect.x + 20.0, rect.y + 20.0), modifiers: mods() }]);
    host.frame(vec![InputEvent::PointerMove { at: (rect.x + 180.0, rect.y + 80.0), modifiers: mods() }]);
    complete(&mut host.state, &mv3.outbound[0]);

    let slab = |id: &str| sized_box(id, 1_500_000.0, 10.0, None, Overflow::Visible, None, None, vec![]);
    let Node::Box(mut bad_root) = root_col(vec![
        sized_box("canvas", 200.0, 100.0, Some("thing.surface"), Overflow::Visible, Some("ptr"), None, vec![]),
        slab("s1"),
        slab("s2"),
    ]) else { unreachable!() };
    bad_root.style.direction = Direction::Row;
    host.publish(&doc(2, Node::Box(bad_root), vec![ptr_decl("ptr")], vec![]));
    let oor = host.frame(vec![]);
    assert!(oor.diagnostics.iter().any(|d| d.code == Code::LayoutOutOfRange));
    assert!(oor.outbound.is_empty(), "LayoutError::OutOfRange must defer flush_pending");

    // Republish valid v3 -> fresh draw runs flush_pending and emits deferred Move!
    let canvas_v3 = sized_box("canvas", 200.0, 100.0, Some("thing.surface"), Overflow::Visible, Some("ptr"), None, vec![]);
    host.publish(&doc(3, root_col(vec![canvas_v3]), vec![ptr_decl("ptr")], vec![]));
    let flushed_v3 = host.frame(vec![]);
    assert_eq!(flushed_v3.outbound.len(), 1);
    assert_eq!(flushed_v3.outbound[0].surface_version, Version::new(3).unwrap());
    assert_eq!(decode_ptr(&flushed_v3.outbound[0]).phase(), PointerPhase::Move);
}

#[test]
fn axis_aware_scroll_vs_on_wheel_bubbling_and_deferred_wheel_hit_recheck() {
    // Part A: Inner Overflow::Scroll inside enclosing on_wheel Box.
    let tall_child = sized_box("tall", 100.0, 200.0, Some("thing.accent"), Overflow::Visible, None, None, vec![]);
    let inner_scroll = sized_box(
        "inner-scroll",
        120.0,
        60.0,
        Some("thing.surface"),
        Overflow::Scroll,
        None,
        None,
        vec![tall_child],
    );
    let outer_wheel = sized_box(
        "outer-wheel",
        200.0,
        120.0,
        None,
        Overflow::Visible,
        None,
        Some("whl"),
        vec![inner_scroll],
    );
    let d_a = doc(1, root_col(vec![outer_wheel]), vec![whl_decl("whl")], vec![]);
    let mut host_a = Host::new(&d_a, MODES[0]);
    let f0 = host_a.frame(vec![]);
    let scroll_rect = host_a.fill_rects(&f0)[0];
    let pt = mid(scroll_rect);

    // Travel remains on inner scroller: scrolls inner, does NOT fire outer on_wheel.
    let w1 = host_a.frame(vec![InputEvent::Wheel { at: pt, delta: (0.0, 50.0), unit: WheelUnit::Units, modifiers: mods() }]);
    assert!(w1.outbound.is_empty(), "inner scroller with travel must consume wheel");

    // Exhaust remaining travel (200 - 60 = 140 max_scroll).
    let w2 = host_a.frame(vec![InputEvent::Wheel { at: pt, delta: (0.0, 1000.0), unit: WheelUnit::Units, modifiers: mods() }]);
    assert!(w2.outbound.is_empty(), "clamping to end still moved inner scroller");

    // Now at end of travel: same downward wheel bubbles to enclosing on_wheel!
    let w3 = host_a.frame(vec![InputEvent::Wheel { at: pt, delta: (0.0, 12.0), unit: WheelUnit::Units, modifiers: mods() }]);
    assert_eq!(w3.outbound.len(), 1, "at end-of-travel wheel must bubble to outer on_wheel");
    assert_eq!(decode_whl(&w3.outbound[0]).delta_y(), 12.0);
    complete(&mut host_a.state, &w3.outbound[0]);

    // Part B: Inner on_wheel inside outer Overflow::Scroll consumes wheel without scrolling outer container!
    let inner_wheel = sized_box("inner-wheel", 160.0, 80.0, Some("thing.accent"), Overflow::Visible, None, Some("whl"), vec![]);
    let tail = sized_box("tail", 160.0, 300.0, Some("thing.surface"), Overflow::Visible, None, None, vec![]);
    let outer_scroll = sized_box(
        "outer-scroll",
        200.0,
        120.0,
        None,
        Overflow::Scroll,
        None,
        None,
        vec![inner_wheel, tail],
    );
    let d_b = doc(1, root_col(vec![outer_scroll]), vec![whl_decl("whl")], vec![]);
    let mut host_b = Host::new(&d_b, MODES[0]);
    let fb0 = host_b.frame(vec![]);
    let iw_rect_before = host_b.fill_rects(&fb0)[0];
    let fb1 = host_b.frame(vec![InputEvent::Wheel {
        at: mid(iw_rect_before),
        delta: (10.0, 40.0),
        unit: WheelUnit::Units,
        modifiers: mods(),
    }]);
    assert_eq!(fb1.outbound.len(), 1);
    let iw_rect_after = host_b.fill_rects(&fb1)[0];
    assert_eq!(iw_rect_before, iw_rect_after, "on_wheel must consume wheel so outer Overflow::Scroll never scrolls");

    // Part C: Deferred Wheel dropped on flush_pending when widget moves away, is occluded, clipped, or modal opens.
    let make_wheel_doc = |v: i64, spacer_h: f64, clip_out: bool, occlude: bool, modal_open: bool| {
        let spacer = sized_box("sp", 10.0, spacer_h, None, Overflow::Visible, None, None, vec![]);
        let target = sized_box("whl-box", 100.0, 60.0, Some("thing.surface"), Overflow::Visible, None, Some("whl"), vec![]);
        let content = if clip_out {
            // Clip viewport height to 10px while raw_at.y is at 30px -> Placed::visible excludes raw_at!
            sized_box("clipper", 100.0, 10.0, None, Overflow::Clip, None, None, vec![target])
        } else {
            target
        };
        let mut children = vec![spacer, content];
        if occlude {
            children.push(Node::Overlay(OverlayNode {
                common: common("cover"),
                anchor: Anchor::Viewport,
                modal: false,
                dismiss: command("dismiss"),
                children: vec![sized_box("opaque", 200.0, 200.0, Some("thing.accent"), Overflow::Visible, None, None, vec![])],
            }));
        }
        if modal_open {
            children.push(Node::Overlay(OverlayNode {
                common: common("modal"),
                anchor: Anchor::Viewport,
                modal: true,
                dismiss: command("dismiss"),
                children: vec![btn("m-btn", "dismiss", true)],
            }));
        }
        doc(v, root_col(children), vec![whl_decl("whl"), cmd_decl("dismiss", None)], vec![])
    };

    // Subcase 1: Moved out from under raw_at -> deferred wheel dropped.
    let mut host_c = Host::new(&make_wheel_doc(1, 0.0, false, false, false), MODES[0]);
    let fc0 = host_c.frame(vec![]);
    let raw_at = mid(host_c.fill_rects(&fc0)[0]);
    let cw1 = host_c.frame(vec![InputEvent::Wheel { at: raw_at, delta: (0.0, -5.0), unit: WheelUnit::Units, modifiers: mods() }]);
    assert_eq!(cw1.outbound.len(), 1);
    let cw2 = host_c.frame(vec![InputEvent::Wheel { at: raw_at, delta: (0.0, -7.0), unit: WheelUnit::Units, modifiers: mods() }]);
    assert!(cw2.outbound.is_empty());
    complete(&mut host_c.state, &cw1.outbound[0]);
    host_c.publish(&make_wheel_doc(2, 120.0, false, false, false));
    assert!(host_c.frame(vec![]).outbound.is_empty(), "moved widget must drop deferred wheel");

    // Subcase 2: Clipped out of Placed::visible at raw_at -> deferred wheel dropped.
    host_c.publish(&make_wheel_doc(3, 0.0, false, false, false));
    host_c.frame(vec![]);
    let cw_clip = host_c.frame(vec![InputEvent::Wheel { at: raw_at, delta: (0.0, -5.0), unit: WheelUnit::Units, modifiers: mods() }]);
    host_c.frame(vec![InputEvent::Wheel { at: raw_at, delta: (0.0, -7.0), unit: WheelUnit::Units, modifiers: mods() }]);
    complete(&mut host_c.state, &cw_clip.outbound[0]);
    host_c.publish(&make_wheel_doc(4, 0.0, true, false, false));
    assert!(host_c.frame(vec![]).outbound.is_empty(), "clipped widget must drop deferred wheel");

    // Subcase 3: Occluded at raw_at -> deferred wheel dropped.
    host_c.publish(&make_wheel_doc(5, 0.0, false, false, false));
    host_c.frame(vec![]);
    let cw3 = host_c.frame(vec![InputEvent::Wheel { at: raw_at, delta: (0.0, -5.0), unit: WheelUnit::Units, modifiers: mods() }]);
    host_c.frame(vec![InputEvent::Wheel { at: raw_at, delta: (0.0, -7.0), unit: WheelUnit::Units, modifiers: mods() }]);
    complete(&mut host_c.state, &cw3.outbound[0]);
    host_c.publish(&make_wheel_doc(6, 0.0, false, true, false));
    assert!(host_c.frame(vec![]).outbound.is_empty(), "occluded widget must drop deferred wheel");

    // Subcase 4: Modal opens -> deferred wheel dropped.
    host_c.publish(&make_wheel_doc(7, 0.0, false, false, false));
    host_c.frame(vec![]);
    let cw5 = host_c.frame(vec![InputEvent::Wheel { at: raw_at, delta: (0.0, -5.0), unit: WheelUnit::Units, modifiers: mods() }]);
    host_c.frame(vec![InputEvent::Wheel { at: raw_at, delta: (0.0, -7.0), unit: WheelUnit::Units, modifiers: mods() }]);
    complete(&mut host_c.state, &cw5.outbound[0]);
    host_c.publish(&make_wheel_doc(8, 0.0, false, false, true));
    assert!(host_c.frame(vec![]).outbound.is_empty(), "modal trap must drop deferred wheel");

    // Subcase 5: Still under raw_at -> deferred wheel flushes!
    host_c.publish(&make_wheel_doc(9, 0.0, false, false, false));
    host_c.frame(vec![]);
    let cw7 = host_c.frame(vec![InputEvent::Wheel { at: raw_at, delta: (0.0, -5.0), unit: WheelUnit::Units, modifiers: mods() }]);
    host_c.frame(vec![InputEvent::Wheel { at: raw_at, delta: (0.0, -7.0), unit: WheelUnit::Units, modifiers: mods() }]);
    complete(&mut host_c.state, &cw7.outbound[0]);
    let flushed = host_c.frame(vec![]);
    assert_eq!(flushed.outbound.len(), 1);
    assert_eq!(decode_whl(&flushed.outbound[0]).delta_y(), -7.0);
}

#[test]
fn confirming_blocks_new_inputs_lets_pointer_up_cancel_finish_and_clears_non_pointer_press() {
    let canvas = sized_box("canvas", 120.0, 50.0, Some("thing.surface"), Overflow::Visible, Some("ptr"), Some("whl"), vec![]);
    let d = doc(
        1,
        root_col(vec![canvas, text_input("ti", "hi", "submit"), slider("sld", "slide"), btn("ask", "ask", true)]),
        vec![
            ptr_decl("ptr"),
            whl_decl("whl"),
            cmd_decl("submit", None),
            cmd_decl("slide", None),
            cmd_decl("ask", Some("Sure?")),
        ],
        vec![ShortcutDecl {
            key: ShortcutKey::Space,
            modifiers: KeyModifiers::NONE,
            command: CommandId::new("submit"),
            allow_repeat: false,
        }],
    );
    let mut host = Host::new(&d, MODES[0]);
    let first = host.frame(vec![]);
    let rects = host.fill_rects(&first);
    let canvas_pt = mid(rects[0]);

    // 1. Enter confirming via Core::activate("ask"), verify Text/Compose/Key/Down/Wheel blocked.
    host.core.activate(
        Activation { node: nid("ask"), kind: ActivationKind::Press },
        Timestamp(5),
        Ports { state: &mut host.state, ids: &mut host.ids },
    );
    assert!(host.core.confirming().is_some());
    assert!(!host.core.would_start_pointer_press(canvas_pt, PointerButton::Primary));

    let blocked = host.frame(vec![
        InputEvent::Text("nope".into()),
        InputEvent::Compose { text: "pre".into(), cursor: Some((0, 3)) },
        key_ev(Key::Char(' '), mods(), false),
        InputEvent::PointerDown { at: canvas_pt, button: PointerButton::Primary, modifiers: mods() },
        InputEvent::Wheel { at: canvas_pt, delta: (0.0, 5.0), unit: WheelUnit::Units, modifiers: mods() },
    ]);
    assert!(blocked.outbound.is_empty());
    assert!(!host.core.has_active_press());
    let blocked_codes: Vec<Code> = blocked.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(blocked_codes, vec![Code::ActivationBlocked, Code::ActivationBlocked], "Down and Wheel emit ActivationBlocked");

    // Reject confirm.
    host.core.confirm(false, Timestamp(100), Ports { state: &mut host.state, ids: &mut host.ids });

    // 2. Active Press::Pointer Up and Cancel bypass confirming cleanly.
    host.frame(vec![InputEvent::PointerDown { at: canvas_pt, button: PointerButton::Primary, modifiers: mods() }]);
    assert!(host.core.has_active_pointer_press());
    host.core.activate(
        Activation { node: nid("ask"), kind: ActivationKind::Press },
        Timestamp(110),
        Ports { state: &mut host.state, ids: &mut host.ids },
    );
    assert!(host.core.confirming().is_some());
    let up_during_confirm = host.frame(vec![InputEvent::PointerUp { at: canvas_pt, button: PointerButton::Primary, modifiers: mods() }]);
    assert_eq!(up_during_confirm.outbound.len(), 1);
    assert_eq!(decode_ptr(&up_during_confirm.outbound[0]).phase(), PointerPhase::Up);
    assert!(!host.core.has_active_pointer_press());

    host.core.confirm(false, Timestamp(120), Ports { state: &mut host.state, ids: &mut host.ids });
    host.frame(vec![InputEvent::PointerDown { at: canvas_pt, button: PointerButton::Primary, modifiers: mods() }]);
    host.core.activate(
        Activation { node: nid("ask"), kind: ActivationKind::Press },
        Timestamp(130),
        Ports { state: &mut host.state, ids: &mut host.ids },
    );
    let cancel_during_confirm = host.frame(vec![InputEvent::PointerCancel]);
    assert_eq!(cancel_during_confirm.outbound.len(), 1);
    assert_eq!(decode_ptr(&cancel_during_confirm.outbound[0]).phase(), PointerPhase::Cancel);
    assert!(!host.core.has_active_pointer_press());

    // 3. Active non-pointer press (Slider Drag) clears cleanly on Up while confirming without emitting activation.
    host.core.confirm(false, Timestamp(140), Ports { state: &mut host.state, ids: &mut host.ids });
    // rects[0] = canvas, rects[1] = ti, rects[2] = slider track
    let sld_pt = mid(rects[2]);
    host.frame(vec![InputEvent::PointerDown { at: sld_pt, button: PointerButton::Primary, modifiers: mods() }]);
    assert!(host.core.has_active_press());
    assert!(!host.core.has_active_pointer_press());
    host.core.activate(
        Activation { node: nid("ask"), kind: ActivationKind::Press },
        Timestamp(150),
        Ports { state: &mut host.state, ids: &mut host.ids },
    );
    let clear_drag = host.frame(vec![InputEvent::PointerUp { at: sld_pt, button: PointerButton::Primary, modifiers: mods() }]);
    assert!(clear_drag.outbound.is_empty(), "non-pointer press must not activate during confirming");
    assert!(!host.core.has_active_press(), "non-pointer press must clear so has_active_press never strands");

    // 4. Pending Wheel and pending Move settling while confirming are both dropped on flush_pending
    // and must not replay after confirmation is rejected.
    host.core.confirm(false, Timestamp(160), Ports { state: &mut host.state, ids: &mut host.ids });
    let w1 = host.frame(vec![InputEvent::Wheel { at: canvas_pt, delta: (0.0, 1.0), unit: WheelUnit::Units, modifiers: mods() }]);
    assert_eq!(w1.outbound.len(), 1);
    host.frame(vec![InputEvent::Wheel { at: canvas_pt, delta: (0.0, 2.0), unit: WheelUnit::Units, modifiers: mods() }]);
    host.core.activate(
        Activation { node: nid("ask"), kind: ActivationKind::Press },
        Timestamp(170),
        Ports { state: &mut host.state, ids: &mut host.ids },
    );
    complete(&mut host.state, &w1.outbound[0]);
    let skipped = host.frame(vec![]);
    assert!(skipped.outbound.is_empty(), "pending Wheel flush must be dropped while confirming");
    host.core.confirm(false, Timestamp(180), Ports { state: &mut host.state, ids: &mut host.ids });
    assert!(host.frame(vec![]).outbound.is_empty(), "dropped Wheel must not replay after confirm closes");

    // Same invariant for PendingStream::Move settling while confirming is open.
    host.frame(vec![InputEvent::PointerDown { at: canvas_pt, button: PointerButton::Primary, modifiers: mods() }]);
    let m1 = host.frame(vec![InputEvent::PointerMove { at: (canvas_pt.0 + 4.0, canvas_pt.1), modifiers: mods() }]);
    assert_eq!(m1.outbound.len(), 1);
    host.frame(vec![InputEvent::PointerMove { at: (canvas_pt.0 + 12.0, canvas_pt.1), modifiers: mods() }]);
    host.core.activate(
        Activation { node: nid("ask"), kind: ActivationKind::Press },
        Timestamp(190),
        Ports { state: &mut host.state, ids: &mut host.ids },
    );
    complete(&mut host.state, &m1.outbound[0]);
    let skipped_move = host.frame(vec![]);
    assert!(skipped_move.outbound.is_empty(), "pending Move flush must be dropped while confirming");
    host.core.confirm(false, Timestamp(200), Ports { state: &mut host.state, ids: &mut host.ids });
    assert!(host.frame(vec![]).outbound.is_empty(), "dropped Move must not replay after confirm closes");
    host.frame(vec![InputEvent::PointerUp { at: canvas_pt, button: PointerButton::Primary, modifiers: mods() }]);
}

#[test]
fn session_overlay_blocks_middle_and_secondary_without_leaking_behind_chooser() {
    let canvas = sized_box(
        "canvas",
        300.0,
        240.0,
        Some("thing.surface"),
        Overflow::Visible,
        Some("ptr"),
        None,
        vec![select_node("pick", "choose")],
    );
    let d = doc(1, root_col(vec![canvas]), vec![ptr_decl("ptr"), cmd_decl("choose", None)], vec![]);
    let mut host = Host::new(&d, MODES[0]);
    let f0 = host.frame(vec![]);
    let rects = host.fill_rects(&f0);
    let canvas_rect = rects[0];
    let pick_pt = (canvas_rect.x + 12.0, canvas_rect.y + 12.0);
    let outside_pt = (canvas_rect.x + canvas_rect.w - 10.0, canvas_rect.y + canvas_rect.h - 10.0);

    // Open chooser by Primary clicking Select.
    host.frame(vec![
        InputEvent::PointerDown { at: pick_pt, button: PointerButton::Primary, modifiers: mods() },
        InputEvent::PointerUp { at: pick_pt, button: PointerButton::Primary, modifiers: mods() },
    ]);
    // While chooser is open, would_start_pointer_press is false for all buttons!
    assert!(!host.core.would_start_pointer_press(outside_pt, PointerButton::Primary));
    assert!(!host.core.would_start_pointer_press(outside_pt, PointerButton::Middle));
    assert!(!host.core.would_start_pointer_press(outside_pt, PointerButton::Secondary));

    // Middle click outside closes chooser without leaking into background on_pointer.
    let mid_close = host.frame(vec![
        InputEvent::PointerDown { at: outside_pt, button: PointerButton::Middle, modifiers: mods() },
        InputEvent::PointerUp { at: outside_pt, button: PointerButton::Middle, modifiers: mods() },
    ]);
    assert!(mid_close.outbound.is_empty(), "Middle outside chooser must close without leaking");
    assert!(!host.core.has_active_pointer_press());
    assert!(host.core.would_start_pointer_press(outside_pt, PointerButton::Middle), "chooser is now closed");

    // Re-open chooser, verify Secondary inside chooser does NOT leak or close, and Secondary outside closes without leaking.
    let opened = host.frame(vec![
        InputEvent::PointerDown { at: pick_pt, button: PointerButton::Primary, modifiers: mods() },
        InputEvent::PointerUp { at: pick_pt, button: PointerButton::Primary, modifiers: mods() },
    ]);
    let open_rects = host.fill_rects(&opened);
    let chooser_pt = mid(*open_rects.last().expect("chooser rect"));
    let sec_inside = host.frame(vec![
        InputEvent::PointerDown { at: chooser_pt, button: PointerButton::Secondary, modifiers: mods() },
        InputEvent::PointerUp { at: chooser_pt, button: PointerButton::Secondary, modifiers: mods() },
    ]);
    assert!(sec_inside.outbound.is_empty());
    assert!(!host.core.would_start_pointer_press(outside_pt, PointerButton::Secondary), "Secondary inside keeps chooser open");

    let sec_outside = host.frame(vec![
        InputEvent::PointerDown { at: outside_pt, button: PointerButton::Secondary, modifiers: mods() },
        InputEvent::PointerUp { at: outside_pt, button: PointerButton::Secondary, modifiers: mods() },
    ]);
    assert!(sec_outside.outbound.is_empty(), "Secondary outside must close without leaking");
    assert!(host.core.would_start_pointer_press(outside_pt, PointerButton::Secondary), "chooser closed by Secondary outside");
}

#[test]
fn option_c_shortcuts_all_nine_precedence_tiers() {
    let modal = Node::Overlay(OverlayNode {
        common: NodeCommon { id: nid("modal"), visible: flag_bind("modal"), a11y_label: None, hit_mode: thing_contract::HitMode::Auto },
        anchor: Anchor::Viewport,
        modal: true,
        dismiss: command("dismiss"),
        children: vec![text_input("m-ti", "in-modal", "submit"), btn("m-btn", "modal_btn", true)],
    });
    let timeline = sized_box("timeline", 160.0, 40.0, Some("thing.surface"), Overflow::Visible, Some("ptr"), None, vec![]);
    let root = root_col(vec![
        text_input("ti", "abc", "submit"),
        btn("play-btn", "btn_click", true),
        select_node("pick", "choose"),
        timeline,
        btn("ask-btn", "ask", true),
        modal,
    ]);
    let ctrl = KeyModifiers { ctrl: true, ..KeyModifiers::NONE };
    let ctrl_alt = KeyModifiers { ctrl: true, alt: true, ..KeyModifiers::NONE };
    let shortcuts = vec![
        ShortcutDecl { key: ShortcutKey::Space, modifiers: KeyModifiers::NONE, command: CommandId::new("play_pause"), allow_repeat: false },
        ShortcutDecl { key: ShortcutKey::Char(CharKey::new("Z").unwrap()), modifiers: ctrl, command: CommandId::new("undo"), allow_repeat: true },
        ShortcutDecl { key: ShortcutKey::Char(CharKey::new("s").unwrap()), modifiers: ctrl, command: CommandId::new("save"), allow_repeat: false },
        ShortcutDecl { key: ShortcutKey::F(FunctionKey::from_number(5).unwrap()), modifiers: KeyModifiers::NONE, command: CommandId::new("refresh"), allow_repeat: false },
        ShortcutDecl { key: ShortcutKey::Escape, modifiers: KeyModifiers::NONE, command: CommandId::new("clear_sel"), allow_repeat: false },
        ShortcutDecl { key: ShortcutKey::Tab, modifiers: ctrl, command: CommandId::new("tab_cmd"), allow_repeat: false },
        ShortcutDecl { key: ShortcutKey::Char(CharKey::new("s").unwrap()), modifiers: ctrl_alt, command: CommandId::new("altgr_cmd"), allow_repeat: false },
    ];
    let d = doc(
        1,
        root,
        vec![
            ptr_decl("ptr"),
            cmd_decl("submit", None),
            cmd_decl("btn_click", None),
            cmd_decl("choose", None),
            cmd_decl("ask", Some("Confirm?")),
            cmd_decl("dismiss", None),
            cmd_decl("modal_btn", None),
            cmd_decl("play_pause", None),
            cmd_decl("undo", None),
            cmd_decl("save", None),
            cmd_decl("refresh", None),
            cmd_decl("clear_sel", None),
            cmd_decl("tab_cmd", None),
            cmd_decl("altgr_cmd", None),
        ],
        shortcuts,
    );

    let mut host = Host::new(&d, MODES[0]);
    set_flag(&mut host.state, "modal", false);
    let f0 = host.frame(vec![]);

    // Tier 5: Unmodified Tab traverses focus (never fires tab_cmd).
    let t1 = host.frame(vec![key_ev(Key::Tab, mods(), false)]); // focuses "ti"
    assert!(t1.outbound.is_empty());

    // Tier 1: Active IME compose on focused TextInput swallows even Ctrl+S and F5.
    host.frame(vec![InputEvent::Compose { text: "か".into(), cursor: Some((0, 3)) }]);
    let m_ctrl = Modifiers { ctrl: true, ..mods() };
    let m_altgr = Modifiers { ctrl: true, alt: true, ..mods() };
    let comp = host.frame(vec![
        key_ev(Key::Char('s'), m_ctrl, false),
        key_ev(Key::F(5), mods(), false),
    ]);
    assert!(comp.outbound.is_empty(), "Tier 1: active IME compose must swallow shortcuts");
    // End compose.
    host.frame(vec![InputEvent::Compose { text: String::new(), cursor: None }]);

    // Tier 6 (TextInput focused, floor == 0):
    // - Ctrl+Z consumed by TextInput undo (never fires document "undo").
    // - Plain typing/Space/AltGr never trigger shortcuts.
    // - Unconsumed Ctrl+S and F5 trigger document shortcuts!
    host.frame(vec![InputEvent::Text("!".into())]);
    let ti_swallow = host.frame(vec![
        key_ev(Key::Char('z'), m_ctrl, false), // TextInput undo
        key_ev(Key::Char(' '), mods(), false),
        key_ev(Key::Char('s'), m_altgr, false),
    ]);
    assert!(ti_swallow.outbound.is_empty(), "Tier 6: consumed undo, Space, AltGr must not fire shortcuts");

    let ti_fallthrough = host.frame(vec![
        key_ev(Key::Char('s'), m_ctrl, false),
        key_ev(Key::F(5), mods(), false),
    ]);
    let cmds: Vec<&str> = ti_fallthrough.outbound.iter().map(|i| i.command.as_str()).collect();
    assert_eq!(cmds, vec!["save", "refresh"], "Tier 6: unconsumed Ctrl+S and F5 fall through from TextInput");

    // Tier 8: Tab to "play-btn" (focus.visible == true):
    // - Space activates "play-btn" (beats "play_pause" shortcut!).
    // - Unhandled Ctrl+Z (case-insensitive 'z' vs 'Z') falls through to "undo" shortcut!
    host.frame(vec![key_ev(Key::Tab, mods(), false)]);
    let tab_space = host.frame(vec![key_ev(Key::Char(' '), mods(), false)]);
    assert_eq!(tab_space.outbound.len(), 1);
    assert_eq!(tab_space.outbound[0].command.as_str(), "btn_click", "Tier 8: Tab-focused Button beats Space shortcut");
    complete(&mut host.state, &tab_space.outbound[0]);

    let tab_ctrl_z = host.frame(vec![key_ev(Key::Char('z'), m_ctrl, false)]);
    assert_eq!(tab_ctrl_z.outbound.len(), 1);
    assert_eq!(tab_ctrl_z.outbound[0].command.as_str(), "undo", "Tier 8: unhandled Ctrl+Z falls through to shortcut");

    // Tier 3: Open SessionOverlay on "pick" -> swallows Space/Ctrl+S/F5; Escape closes chooser (not clear_sel).
    host.frame(vec![key_ev(Key::Tab, mods(), false), key_ev(Key::Enter, mods(), false)]);
    let in_chooser = host.frame(vec![
        key_ev(Key::Char('s'), m_ctrl, false),
        key_ev(Key::F(5), mods(), false),
        key_ev(Key::Escape, mods(), false),
    ]);
    assert!(in_chooser.outbound.is_empty(), "Tier 3: chooser swallows shortcuts and Escape closes chooser");

    // Tier 9: Pointer-click "play-btn" -> focus.visible == false:
    let rects = host.fill_rects(&f0);
    // rects[0] = play-btn, rects[1] = timeline (TextInput and Select draw StrokeRect borders)
    let ti_pt = (10.0, 10.0);
    let play_btn_pt = mid(rects[0]);
    let timeline_pt = mid(rects[1]);
    let click_btn = host.frame(vec![
        InputEvent::PointerDown { at: play_btn_pt, button: PointerButton::Primary, modifiers: mods() },
        InputEvent::PointerUp { at: play_btn_pt, button: PointerButton::Primary, modifiers: mods() },
    ]);
    assert_eq!(click_btn.outbound[0].command.as_str(), "btn_click");
    complete(&mut host.state, &click_btn.outbound[0]);

    let ptr_space = host.frame(vec![key_ev(Key::Char(' '), mods(), false)]);
    assert_eq!(ptr_space.outbound.len(), 1);
    assert_eq!(ptr_space.outbound[0].command.as_str(), "play_pause", "Tier 9: Space beats pointer-clicked Button");

    let ptr_space_repeat = host.frame(vec![key_ev(Key::Char(' '), mods(), true)]);
    assert!(ptr_space_repeat.outbound.is_empty(), "Tier 9: allow_repeat:false swallows repeat without clicking button");

    let ptr_undo_repeat = host.frame(vec![key_ev(Key::Char('Z'), m_ctrl, true)]);
    assert_eq!(ptr_undo_repeat.outbound.len(), 1);
    assert_eq!(ptr_undo_repeat.outbound[0].command.as_str(), "undo", "Tier 9: allow_repeat:true fires on repeat");

    let ptr_enter = host.frame(vec![key_ev(Key::Enter, mods(), false)]);
    assert_eq!(ptr_enter.outbound.len(), 1);
    assert_eq!(ptr_enter.outbound[0].command.as_str(), "btn_click", "Tier 9: unhandled Enter falls through to button");
    complete(&mut host.state, &ptr_enter.outbound[0]);

    let esc_no_modal = host.frame(vec![key_ev(Key::Escape, mods(), false)]);
    assert_eq!(esc_no_modal.outbound.len(), 1);
    assert_eq!(esc_no_modal.outbound[0].command.as_str(), "clear_sel", "Escape with floor==0 fires Escape shortcut");

    // Clicking on_pointer timeline blurs previously focused TextInput so Space immediately hits play_pause!
    host.frame(vec![
        InputEvent::PointerDown { at: ti_pt, button: PointerButton::Primary, modifiers: mods() },
        InputEvent::PointerUp { at: ti_pt, button: PointerButton::Primary, modifiers: mods() },
    ]);
    host.frame(vec![
        InputEvent::PointerDown { at: timeline_pt, button: PointerButton::Primary, modifiers: mods() },
        InputEvent::PointerUp { at: timeline_pt, button: PointerButton::Primary, modifiers: mods() },
    ]);
    let after_timeline = host.frame(vec![key_ev(Key::Char(' '), mods(), false)]);
    assert_eq!(after_timeline.outbound.len(), 1);
    assert_eq!(after_timeline.outbound[0].command.as_str(), "play_pause", "Press::Pointer blurs TextInput");

    // Tier 4 & Tier 6/7 (Modal open, floor > 0):
    set_flag(&mut host.state, "modal", true);
    host.frame(vec![]); // modal opens, traps focus onto "m-ti"
    let in_modal_ti = host.frame(vec![
        key_ev(Key::Char('s'), m_ctrl, false),
        key_ev(Key::F(5), mods(), false),
    ]);
    assert!(in_modal_ti.outbound.is_empty(), "Tier 6+7: modal blocks shortcuts even from TextInput");

    host.frame(vec![key_ev(Key::Tab, mods(), false)]); // moves to "m-btn" inside modal
    let in_modal_btn = host.frame(vec![
        key_ev(Key::Char('z'), m_ctrl, false), // blocked by modal
        key_ev(Key::Char(' '), mods(), false), // activates m-btn
    ]);
    assert_eq!(in_modal_btn.outbound.len(), 1);
    assert_eq!(in_modal_btn.outbound[0].command.as_str(), "modal_btn");

    let esc_modal = host.frame(vec![key_ev(Key::Escape, mods(), false)]);
    assert_eq!(esc_modal.outbound.len(), 1);
    assert_eq!(esc_modal.outbound[0].command.as_str(), "dismiss", "Tier 4: Escape dismisses modal");

    // Tier 2: confirming blocks all shortcuts.
    set_flag(&mut host.state, "modal", false);
    host.frame(vec![]);
    host.core.activate(
        Activation { node: nid("ask-btn"), kind: ActivationKind::Press },
        Timestamp(500),
        Ports { state: &mut host.state, ids: &mut host.ids },
    );
    let while_conf = host.frame(vec![
        key_ev(Key::Char(' '), mods(), false),
        key_ev(Key::Char('s'), m_ctrl, false),
        key_ev(Key::F(5), mods(), false),
    ]);
    assert!(while_conf.outbound.is_empty(), "Tier 2: confirming swallows shortcuts");
}

#[test]
fn host_hints_wants_wheel_pointer_handler_transparent_nodes_shortcuts_and_nearest_cursor() {
    let transparent_ptr_box = sized_box("t-ptr", 80.0, 20.0, None, Overflow::Visible, Some("ptr"), None, vec![]);
    let transparent_whl_box = sized_box("t-whl", 80.0, 20.0, None, Overflow::Visible, None, Some("whl"), vec![]);
    let plain_scroll = sized_box(
        "plain-scroll",
        80.0,
        20.0,
        None,
        Overflow::Scroll,
        None,
        None,
        vec![sized_box("tall", 80.0, 100.0, None, Overflow::Visible, None, None, vec![])],
    );
    let transparent_ptr_path = Node::Path(PathNode {
        common: common("p-ptr"),
        width: 80.0,
        height: 20.0,
        ops: vec![
            PathOp::MoveTo(PathMoveTo { x: 0.0, y: 0.0 }),
            PathOp::LineTo(PathLineTo { x: 80.0, y: 20.0 }),
        ],
        cache_key: None,
        fill: None,
        stroke: None,
        shadow: None,
        on_pointer: Some(command("ptr")),
        on_wheel: None,
    });
    let transparent_whl_path = Node::Path(PathNode {
        common: common("p-whl"),
        width: 80.0,
        height: 20.0,
        ops: vec![
            PathOp::MoveTo(PathMoveTo { x: 0.0, y: 0.0 }),
            PathOp::LineTo(PathLineTo { x: 80.0, y: 20.0 }),
        ],
        cache_key: None,
        fill: None,
        stroke: None,
        shadow: None,
        on_pointer: None,
        on_wheel: Some(command("whl")),
    });

    // Nearest-hit cursor precedence:
    // - TextInput inside on_pointer Box -> CursorShape::Text
    // - Disabled Button inside on_pointer Box -> CursorShape::Default
    // - on_pointer Box inside disabled Button -> CursorShape::Pointer
    let inner_ti = text_input("in-ti", "x", "submit");
    let inner_dis_btn = btn("in-dis", "click", false);
    let dis_btn_with_inner_ptr = Node::Button(ButtonNode {
        common: common("dis-outer"),
        content: vec![sized_box("inner-ptr", 60.0, 16.0, None, Overflow::Visible, Some("ptr"), None, vec![])],
        on_activate: command("click"),
        enabled: lit_bool(false),
        active: None,
    });
    let ptr_parent = sized_box(
        "ptr-parent",
        220.0,
        140.0,
        None,
        Overflow::Visible,
        Some("ptr"),
        None,
        vec![inner_ti, inner_dis_btn, dis_btn_with_inner_ptr],
    );

    let modal = Node::Overlay(OverlayNode {
        common: NodeCommon { id: nid("modal"), visible: flag_bind("modal"), a11y_label: None, hit_mode: thing_contract::HitMode::Auto },
        anchor: Anchor::Viewport,
        modal: true,
        dismiss: command("dismiss"),
        children: vec![sized_box("m-box", 40.0, 20.0, Some("thing.surface"), Overflow::Visible, None, None, vec![])],
    });

    let root = root_col(vec![
        transparent_ptr_box,
        transparent_whl_box,
        plain_scroll,
        transparent_ptr_path,
        transparent_whl_path,
        ptr_parent,
        modal,
    ]);

    let d_no_shortcuts = doc(
        1,
        root.clone(),
        vec![ptr_decl("ptr"), whl_decl("whl"), cmd_decl("submit", None), cmd_decl("click", None), cmd_decl("dismiss", None)],
        vec![],
    );
    let mut host = Host::new(&d_no_shortcuts, MODES[0]);
    set_flag(&mut host.state, "modal", false);
    let f0 = host.frame(vec![]);

    // Column Y layout:
    // t-ptr: [0, 20), t-whl: [20, 40), plain-scroll: [40, 60), p-ptr: [60, 80), p-whl: [80, 100), ptr-parent: [100, 240)
    assert_eq!(
        host.core.host_hints(Some((10.0, 10.0))),
        HostHints {
            wants_pointer: true,
            wants_wheel: false,
            wants_pointer_handler: true,
            wants_keyboard: false,
            cursor_shape: CursorShape::Pointer,
        },
        "transparent Box with on_pointer"
    );
    assert_eq!(
        host.core.host_hints(Some((10.0, 30.0))),
        HostHints {
            wants_pointer: true,
            wants_wheel: true,
            wants_pointer_handler: false,
            wants_keyboard: false,
            cursor_shape: CursorShape::Default,
        },
        "transparent Box with on_wheel"
    );
    assert_eq!(
        host.core.host_hints(Some((10.0, 50.0))),
        HostHints {
            wants_pointer: true,
            wants_wheel: false,
            wants_pointer_handler: false,
            wants_keyboard: false,
            cursor_shape: CursorShape::Default,
        },
        "plain Overflow::Scroll must have wants_wheel == false"
    );
    assert_eq!(
        host.core.host_hints(Some((10.0, 70.0))),
        HostHints {
            wants_pointer: true,
            wants_wheel: false,
            wants_pointer_handler: true,
            wants_keyboard: false,
            cursor_shape: CursorShape::Pointer,
        },
        "transparent Path with on_pointer"
    );
    assert_eq!(
        host.core.host_hints(Some((10.0, 90.0))),
        HostHints {
            wants_pointer: true,
            wants_wheel: true,
            wants_pointer_handler: false,
            wants_keyboard: false,
            cursor_shape: CursorShape::Default,
        },
        "transparent Path with on_wheel"
    );

    // Nearest-hit cursor inside ptr_parent (y starts at 100):
    // Filter FillRects inside ptr_parent (excluding scrollbar thumbs above y=100).
    let in_parent: Vec<Rect> = host.fill_rects(&f0).into_iter().filter(|r| r.y >= 100.0).collect();
    // in_parent[0] = in-dis button, in_parent[1] = dis-outer button (containing inner-ptr); in-ti draws StrokeRect at y=100..124
    let ti_pt = (10.0, 110.0);
    let dis_btn_pt = mid(in_parent[0]);
    let inner_ptr_pt = mid(in_parent[1]);

    assert_eq!(
        host.core.host_hints(Some(ti_pt)),
        HostHints {
            wants_pointer: true,
            wants_wheel: false,
            wants_pointer_handler: true,
            wants_keyboard: false,
            cursor_shape: CursorShape::Text,
        },
        "TextInput inside on_pointer Box keeps Text cursor"
    );
    assert_eq!(
        host.core.host_hints(Some(dis_btn_pt)),
        HostHints {
            wants_pointer: true,
            wants_wheel: false,
            wants_pointer_handler: true,
            wants_keyboard: false,
            cursor_shape: CursorShape::Default,
        },
        "disabled Button inside on_pointer Box keeps Default cursor"
    );
    assert_eq!(
        host.core.host_hints(Some(inner_ptr_pt)),
        HostHints {
            wants_pointer: true,
            wants_wheel: false,
            wants_pointer_handler: true,
            wants_keyboard: false,
            cursor_shape: CursorShape::Pointer,
        },
        "on_pointer Box inside disabled Button gives Pointer cursor"
    );

    // Active Press::Pointer dragged over empty background still reports wants_pointer_handler=true & CursorShape::Pointer.
    host.frame(vec![InputEvent::PointerDown { at: (10.0, 10.0), button: PointerButton::Primary, modifiers: mods() }]);
    assert_eq!(
        host.core.host_hints(Some((380.0, 300.0))),
        HostHints {
            wants_pointer: true,
            wants_wheel: false,
            wants_pointer_handler: true,
            wants_keyboard: false,
            cursor_shape: CursorShape::Pointer,
        },
        "active Press::Pointer over empty background"
    );
    host.frame(vec![InputEvent::PointerUp { at: (380.0, 300.0), button: PointerButton::Primary, modifiers: mods() }]);

    // Modal open shuts out wants_wheel / wants_pointer_handler underneath.
    set_flag(&mut host.state, "modal", true);
    host.frame(vec![]);
    assert_eq!(
        host.core.host_hints(Some((10.0, 30.0))),
        HostHints {
            wants_pointer: true,
            wants_wheel: false,
            wants_pointer_handler: false,
            wants_keyboard: true,
            cursor_shape: CursorShape::Default,
        },
        "modal floor blocks background wants_wheel/wants_pointer_handler"
    );

    // Non-empty document.shortcuts sets wants_keyboard = true even with no modal/focus/session!
    set_flag(&mut host.state, "modal", false);
    let d_with_shortcuts = doc(
        2,
        root,
        vec![ptr_decl("ptr"), whl_decl("whl"), cmd_decl("submit", None), cmd_decl("click", None), cmd_decl("dismiss", None)],
        vec![ShortcutDecl {
            key: ShortcutKey::Space,
            modifiers: KeyModifiers::NONE,
            command: CommandId::new("click"),
            allow_repeat: false,
        }],
    );
    host.publish(&d_with_shortcuts);
    host.frame(vec![]);
    assert_eq!(
        host.core.host_hints(Some((380.0, 300.0))),
        HostHints {
            wants_pointer: false,
            wants_wheel: false,
            wants_pointer_handler: false,
            wants_keyboard: true,
            cursor_shape: CursorShape::Default,
        },
        "document.shortcuts sets wants_keyboard = true"
    );
}

#[test]
fn deferred_wheel_dropped_when_inner_scroller_gains_travel_on_wheel_axis() {
    let tall_child = sized_box("tall", 100.0, 200.0, Some("thing.accent"), Overflow::Visible, None, None, vec![]);
    let inner_scroll = sized_box(
        "inner-scroll",
        120.0,
        60.0,
        Some("thing.surface"),
        Overflow::Scroll,
        None,
        None,
        vec![tall_child],
    );
    let outer_wheel = sized_box(
        "outer-wheel",
        200.0,
        120.0,
        None,
        Overflow::Visible,
        None,
        Some("whl"),
        vec![inner_scroll],
    );
    let d = doc(1, root_col(vec![outer_wheel]), vec![whl_decl("whl")], vec![]);
    let mut host = Host::new(&d, MODES[0]);
    let f0 = host.frame(vec![]);
    let pt = mid(host.fill_rects(&f0)[0]);

    // Exhaust vertical travel on inner_scroll so downward wheel bubbles to outer_wheel.
    assert!(host.frame(vec![InputEvent::Wheel { at: pt, delta: (0.0, 1000.0), unit: WheelUnit::Units, modifiers: mods() }]).outbound.is_empty());

    // Wheel #1 bubbles to outer_wheel (in-flight); Wheel #2 queues into PendingStream::Wheel (dy = +15).
    let w1 = host.frame(vec![InputEvent::Wheel { at: pt, delta: (0.0, 10.0), unit: WheelUnit::Units, modifiers: mods() }]);
    assert_eq!(w1.outbound.len(), 1);
    let w2 = host.frame(vec![InputEvent::Wheel { at: pt, delta: (0.0, 15.0), unit: WheelUnit::Units, modifiers: mods() }]);
    assert!(w2.outbound.is_empty());

    // Scroll inner_scroll upward while w1 is still in-flight, restoring downward travel on inner_scroll!
    let scroll_up = host.frame(vec![InputEvent::Wheel { at: pt, delta: (0.0, -50.0), unit: WheelUnit::Units, modifiers: mods() }]);
    assert!(scroll_up.outbound.is_empty(), "upward wheel must scroll inner_scroll");

    // Now w1 completes -> deferred downward Wheel #2 must NOT flush into outer_wheel because
    // inner_scroll now has remaining downward travel!
    complete(&mut host.state, &w1.outbound[0]);
    let flushed = host.frame(vec![]);
    assert!(
        flushed.outbound.is_empty(),
        "deferred downward Wheel must be dropped when inner Overflow::Scroll has remaining vertical travel"
    );

    // Axis parity: horizontal wheel (dx = 12, dy = 0) has no horizontal scroll travel on inner_scroll
    // (tall width 100 <= inner_scroll width 120), so a deferred horizontal Wheel DOES flush!
    let h1 = host.frame(vec![InputEvent::Wheel { at: pt, delta: (8.0, 0.0), unit: WheelUnit::Units, modifiers: mods() }]);
    assert_eq!(h1.outbound.len(), 1);
    host.frame(vec![InputEvent::Wheel { at: pt, delta: (12.0, 0.0), unit: WheelUnit::Units, modifiers: mods() }]);
    complete(&mut host.state, &h1.outbound[0]);
    let h_flushed = host.frame(vec![]);
    assert_eq!(h_flushed.outbound.len(), 1, "horizontal deferred Wheel must flush when inner scroller has no horizontal travel");
    assert_eq!(decode_whl(&h_flushed.outbound[0]).delta_x(), 12.0);
}

#[test]
fn would_start_pointer_press_respects_active_button_chord_rule() {
    let canvas = sized_box("canvas", 160.0, 80.0, Some("thing.surface"), Overflow::Visible, Some("ptr"), None, vec![]);
    let d = doc(
        1,
        root_col(vec![canvas, btn("go", "click", true)]),
        vec![ptr_decl("ptr"), cmd_decl("click", None)],
        vec![],
    );
    let mut host = Host::new(&d, MODES[0]);
    let f0 = host.frame(vec![]);
    let rects = host.fill_rects(&f0);
    let canvas_pt = mid(rects[0]);
    let btn_pt = mid(rects[1]);

    // Idle: all three buttons would start a pointer press on canvas.
    assert!(host.core.would_start_pointer_press(canvas_pt, PointerButton::Primary));
    assert!(host.core.would_start_pointer_press(canvas_pt, PointerButton::Middle));
    assert!(host.core.would_start_pointer_press(canvas_pt, PointerButton::Secondary));

    // Hold Primary on canvas -> Middle & Secondary return false; same-button Primary still true.
    host.frame(vec![InputEvent::PointerDown { at: canvas_pt, button: PointerButton::Primary, modifiers: mods() }]);
    assert!(host.core.would_start_pointer_press(canvas_pt, PointerButton::Primary));
    assert!(!host.core.would_start_pointer_press(canvas_pt, PointerButton::Middle));
    assert!(!host.core.would_start_pointer_press(canvas_pt, PointerButton::Secondary));
    host.frame(vec![InputEvent::PointerUp { at: canvas_pt, button: PointerButton::Primary, modifiers: mods() }]);

    // Hold Middle on canvas -> Primary & Secondary return false; same-button Middle still true.
    host.frame(vec![InputEvent::PointerDown { at: canvas_pt, button: PointerButton::Middle, modifiers: mods() }]);
    assert!(!host.core.would_start_pointer_press(canvas_pt, PointerButton::Primary));
    assert!(host.core.would_start_pointer_press(canvas_pt, PointerButton::Middle));
    assert!(!host.core.would_start_pointer_press(canvas_pt, PointerButton::Secondary));
    host.frame(vec![InputEvent::PointerUp { at: canvas_pt, button: PointerButton::Middle, modifiers: mods() }]);

    // Hold Primary on a semantic control (Button) -> Middle on canvas returns false!
    host.frame(vec![InputEvent::PointerDown { at: btn_pt, button: PointerButton::Primary, modifiers: mods() }]);
    assert!(!host.core.would_start_pointer_press(canvas_pt, PointerButton::Middle));
    assert!(!host.core.would_start_pointer_press(canvas_pt, PointerButton::Secondary));
    host.frame(vec![InputEvent::PointerUp { at: btn_pt, button: PointerButton::Primary, modifiers: mods() }]);
    assert!(host.core.would_start_pointer_press(canvas_pt, PointerButton::Middle));
}

#[test]
fn modal_trapped_pointer_cancel_populates_declared_captures() {
    let mut ptr = ptr_decl("ptr");
    ptr.captures = vec![nid("note")];

    let canvas = sized_box("canvas", 160.0, 60.0, Some("thing.surface"), Overflow::Visible, Some("ptr"), None, vec![]);
    let modal = Node::Overlay(OverlayNode {
        common: NodeCommon { id: nid("modal"), visible: flag_bind("modal"), a11y_label: None, hit_mode: thing_contract::HitMode::Auto },
        anchor: Anchor::Viewport,
        modal: true,
        dismiss: command("dismiss"),
        children: vec![btn("m-btn", "dismiss", true)],
    });
    let d = doc(
        1,
        root_col(vec![text_input("note", "init", "submit"), canvas, modal]),
        vec![ptr, cmd_decl("submit", None), cmd_decl("dismiss", None)],
        vec![],
    );

    let mut host = Host::new(&d, MODES[0]);
    set_flag(&mut host.state, "modal", false);
    let f0 = host.frame(vec![]);
    let canvas_pt = mid(host.fill_rects(&f0)[0]);

    // Edit "note" so it holds a draft value ("edited"), then press down on canvas.
    host.frame(vec![key_ev(Key::Tab, mods(), false), InputEvent::Text("!".into())]);
    let down = host.frame(vec![InputEvent::PointerDown { at: canvas_pt, button: PointerButton::Primary, modifiers: mods() }]);
    assert_eq!(down.outbound.len(), 1);
    let expected_cap = vec![CapturedInput {
        node: nid("note"),
        value: InputValue::Text(TextValue { value: "init!".into() }),
    }];
    assert_eq!(down.outbound[0].captured, expected_cap);

    // Open modal while press is active -> reconcile queues cancel -> flush_pending populates
    // captured/held/scope identically to PointerCancel.
    set_flag(&mut host.state, "modal", true);
    let trapped = host.frame(vec![]);
    assert_eq!(trapped.outbound.len(), 1);
    assert_eq!(decode_ptr(&trapped.outbound[0]).phase(), PointerPhase::Cancel);
    assert_eq!(trapped.outbound[0].captured, expected_cap);
}

#[test]
fn focused_text_input_empty_selection_swallows_ctrl_c_and_ctrl_x_over_shortcuts() {
    let ctrl = KeyModifiers { ctrl: true, ..KeyModifiers::NONE };
    let shortcuts = vec![
        ShortcutDecl {
            key: ShortcutKey::Char(CharKey::new("c").unwrap()),
            modifiers: ctrl,
            command: CommandId::new("copy_cmd"),
            allow_repeat: false,
        },
        ShortcutDecl {
            key: ShortcutKey::Char(CharKey::new("x").unwrap()),
            modifiers: ctrl,
            command: CommandId::new("cut_cmd"),
            allow_repeat: false,
        },
    ];
    let d = doc(
        1,
        root_col(vec![text_input("ti", "hello", "submit")]),
        vec![cmd_decl("submit", None), cmd_decl("copy_cmd", None), cmd_decl("cut_cmd", None)],
        shortcuts,
    );
    let mut host = Host::new(&d, MODES[0]);
    // Pointer-focus TextInput with empty selection.
    host.frame(vec![
        InputEvent::PointerDown { at: (10.0, 10.0), button: PointerButton::Primary, modifiers: mods() },
        InputEvent::PointerUp { at: (10.0, 10.0), button: PointerButton::Primary, modifiers: mods() },
    ]);
    let m_ctrl = Modifiers { ctrl: true, ..mods() };
    let out = host.frame(vec![
        key_ev(Key::Char('c'), m_ctrl, false),
        key_ev(Key::Char('x'), m_ctrl, false),
    ]);
    assert!(out.outbound.is_empty(), "focused TextInput must swallow Ctrl+C/Ctrl+X even with empty selection");
    assert_eq!(out.clipboard, None);
}
