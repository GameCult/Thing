//! Cut 3 integration tests: Core interactive pointer/wheel routing, `HostHints`,
//! `would_start_pointer_press` / `has_active_pointer_press`, Option C 9-step shortcut precedence,
//! `confirming` gating, `SessionOverlay` multi-button isolation, `reconcile` lifecycle, and
//! post-`draw()` `flush_pending` (including `LayoutError::Frame` / `LayoutError::OutOfRange`).

use thing_contract::*;
use thing_core::command::{Activation, ActivationKind};
use thing_core::diagnostic::Code;
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton, WheelUnit};
use thing_core::layout::Rect;
use thing_core::port::{Address, StateValue};
use thing_core::render::RenderOp;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, CursorShape, FrameInput, FrameOutput, HostHints, Ports};
use thing_testkit::build::*;
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;

const PROVIDER: &str = "provider.interactive";
const MODES: [f32; 2] = [1.0, 1.5];
const VIEWPORT: (f32, f32) = (400.0, 320.0);

fn ptr_decl(id: &str) -> CommandDecl {
    CommandDecl {
        id: id.into(),
        payload_schema: PointerEventPayload::SCHEMA_NAME.into(),
        captures: vec![],
        confirm: None,
    }
}

fn whl_decl(id: &str) -> CommandDecl {
    CommandDecl {
        id: id.into(),
        payload_schema: WheelEventPayload::SCHEMA_NAME.into(),
        captures: vec![],
        confirm: None,
    }
}

fn cmd_decl(id: &str, confirm: Option<&str>) -> CommandDecl {
    CommandDecl {
        id: id.into(),
        payload_schema: format!("gamecult.thing3.test.{id}.v1"),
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
    b.style.grow = non_neg(0.0);
    b.style.align_items = ItemAlign::Start;
    b.style.justify_content = ContentAlign::Start;
    b.style.overflow = overflow;
    b.paint = plain_paint();
    b.paint.background = bg.map(|t| solid(ColorVal::Token(ThemeToken { name: t.into() })));
    b.on_pointer = on_pointer.map(command);
    b.on_wheel = on_wheel.map(command);
    Node::Box(b)
}

fn root_col(children: Vec<Node>) -> Node {
    let Node::Box(mut b) = boxed("root", children) else { unreachable!() };
    b.style.padding = edges(px(0.0));
    b.style.margin = edges(px(0.0));
    b.style.gap = size2(px(0.0), px(0.0));
    b.style.grow = non_neg(0.0);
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
        tooltip_node: None,
        arg: None,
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
        on_change: None,
        enabled: None,
        read_only: None,
        max_length: None,
    })
}

fn slider(id: &str, cmd: &str) -> Node {
    Node::Slider(SliderNode {
        common: common(id),
        min: fin(0.0),
        max: fin(100.0),
        step: non_neg(10.0),
        value: lit_number(50.0),
        commit: command(cmd),
        on_scrub: None,
        enabled: None,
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
        enabled: None,
    })
}

fn doc(version: i64, root: Node, commands: Vec<CommandDecl>, shortcuts: Vec<ShortcutDecl>) -> SurfaceDocument {
    SurfaceDocument {
        provider_id: PROVIDER.into(),
        label: seg("main"),
        version: ver(version),
        title: "interactive".into(),
        root,
        commands,
        shortcuts,
        styles: None,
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
    let res = CommandResult::completed(inv, seq(1), None, false, None);
    state.put(PROVIDER, &res);
}

fn surface_address(d: &SurfaceDocument) -> Address {
    Address {
        provider: d.provider_id.clone(),
        schema: SurfaceDocument::SCHEMA_NAME.into(),
        key: d.record_key(),
    }
}

struct Host {
    core: Core,
    state: MemState,
    ids: SeqIds,
    scale: f32,
    tick: i64,
}

impl Host {
    fn new(document: &SurfaceDocument, scale: f32) -> Self {
        let mut state = MemState::new();
        state.put(&document.provider_id, document);
        state.put_value(
            Address {
                provider: "provider.a".into(),
                schema: "gamecult.thing3.test.v1".into(),
                key: "row-1".into(),
            },
            StateValue::Record(vec![("Choice".into(), StateValue::Text("a".into()))]),
        );
        let mut core = Core::new(Config::new("renderer.test"), Box::new(FixedMeasure::pixels()));
        core.show(document.provider_id.clone(), document.record_key());
        let mut host = Self { core, state, ids: SeqIds::new(), scale, tick: 0 };
        host.frame(vec![]);
        host
    }

    fn frame(&mut self, events: Vec<InputEvent>) -> FrameOutput {
        self.tick += 10;
        self.core.frame(
            FrameInput { now: Timestamp(self.tick), viewport: VIEWPORT, scale: self.scale, events },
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

fn flag_bind(key: &str) -> ValBool {
    ValBool::Bind(Bind {
        source: StateSource::Record(StateRef {
            provider: Some(PROVIDER.into()),
            schema: "gamecult.thing3.test.flag.v1".into(),
            key: key.into(),
        }),
        member: path(&["Open"]),
        format: None,
        transform: None,
    })
}

fn set_flag(state: &mut MemState, key: &str, open: bool) {
    state.put_value(
        Address {
            provider: PROVIDER.into(),
            schema: "gamecult.thing3.test.flag.v1".into(),
            key: key.into(),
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
            InputEvent::PointerMove { at: p1, buttons: 0, modifiers: mods()  },
            InputEvent::PointerUp { at: p2, button: PointerButton::Primary, modifiers: mods() },
        ]);
        assert!(out.diagnostics.is_empty(), "{mode:?}: {:?}", out.diagnostics);
        assert_eq!(out.outbound.len(), 3, "{mode:?}");
        assert!(!host.core.has_active_pointer_press(), "{mode:?}");

        let phases: Vec<PointerPhase> = out.outbound.iter().map(|i| decode_ptr(i).phase).collect();
        assert_eq!(phases, vec![PointerPhase::Down, PointerPhase::Move, PointerPhase::Up], "{mode:?}");
        assert!(out.outbound.iter().all(|i| i.surface_version == ver(1)), "{mode:?}");

        let pay0 = decode_ptr(&out.outbound[0]);
        let pay1 = decode_ptr(&out.outbound[1]);
        let pay2 = decode_ptr(&out.outbound[2]);
        assert!((pay0.x.get() - 0.25).abs() < 1e-3 && (pay0.y.get() - 0.25).abs() < 1e-3, "{mode:?}: {pay0:?}");
        assert!((pay1.x.get() - 0.75).abs() < 1e-3 && (pay1.y.get() - 0.50).abs() < 1e-3, "{mode:?}: {pay1:?}");
        assert!((pay2.x.get() - 0.50).abs() < 1e-3 && (pay2.y.get() - 0.75).abs() < 1e-3, "{mode:?}: {pay2:?}");
        assert!((pay0.width.get() - f64::from(rect.w)).abs() < 1e-3, "{mode:?}");
        assert!((pay0.height.get() - f64::from(rect.h)).abs() < 1e-3, "{mode:?}");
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
        assert_eq!(decode_ptr(&down.outbound[0]).button, thing_contract::PointerButton::Middle, "{mode:?}");
        assert_eq!(decode_ptr(&down.outbound[0]).phase, PointerPhase::Down, "{mode:?}");

        let mv = host.frame(vec![InputEvent::PointerMove { at: outside_left, buttons: 0, modifiers: mods()  }]);
        assert_eq!(mv.outbound.len(), 1, "{mode:?}");
        let p_mv = decode_ptr(&mv.outbound[0]);
        assert_eq!(p_mv.phase, PointerPhase::Move, "{mode:?}");
        assert!(p_mv.x.get() < 0.0 && p_mv.y.get() < 0.0, "{mode:?}: unclamped negative {p_mv:?}");

        let up = host.frame(vec![InputEvent::PointerUp {
            at: outside_right,
            button: PointerButton::Middle,
            modifiers: mods(),
        }]);
        assert!(!host.core.has_active_pointer_press(), "{mode:?}");
        assert_eq!(up.outbound.len(), 1, "{mode:?}");
        let p_up = decode_ptr(&up.outbound[0]);
        assert_eq!(p_up.phase, PointerPhase::Up, "{mode:?}");
        assert!(p_up.x.get() > 1.0 && p_up.y.get() > 1.0, "{mode:?}: unclamped > 1 {p_up:?}");

        // Shift+Primary pan on canvas carries shift modifier.
        let shift = Modifiers { shift: true, ..mods() };
        let sh = host.frame(vec![
            InputEvent::PointerDown { at: canvas_only_pt, button: PointerButton::Primary, modifiers: shift },
            InputEvent::PointerUp { at: canvas_only_pt, button: PointerButton::Primary, modifiers: shift },
        ]);
        assert_eq!(sh.outbound.len(), 2, "{mode:?}");
        assert!(decode_ptr(&sh.outbound[0]).modifiers.shift, "{mode:?}");
        assert_eq!(decode_ptr(&sh.outbound[0]).button, thing_contract::PointerButton::Primary, "{mode:?}");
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
    let phases: Vec<PointerPhase> = recover.outbound.iter().map(|i| decode_ptr(i).phase).collect();
    assert_eq!(phases, vec![PointerPhase::Cancel, PointerPhase::Down]);
    assert!(host.core.has_active_pointer_press());

    // PointerCancel followed by Focus(false) emits Cancel EXACTLY ONCE.
    let cancel_and_blur = host.frame(vec![InputEvent::PointerCancel, InputEvent::Focus(false)]);
    let phases: Vec<PointerPhase> = cancel_and_blur.outbound.iter().map(|i| decode_ptr(i).phase).collect();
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
    assert_eq!(decode_ptr(&focus_loss.outbound[0]).phase, PointerPhase::Cancel);
    assert_eq!(decode_ptr(&focus_loss.outbound[0]).button, thing_contract::PointerButton::Middle);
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
    let mv1 = host.frame(vec![InputEvent::PointerMove { at: (rect1.x + 20.0, rect1.y + 20.0), buttons: 0, modifiers: mods()  }]);
    assert_eq!(mv1.outbound.len(), 1);
    let raw_at = (rect1.x + 120.0, rect1.y + 100.0);
    let mv2_queued = host.frame(vec![InputEvent::PointerMove { at: raw_at, buttons: 0, modifiers: mods()  }]);
    assert!(mv2_queued.outbound.is_empty());

    // Complete Move #1 AND republish v2 where canvas shifts down by 50px and shrinks to 100x50.
    complete(&mut host.state, &mv1.outbound[0]);
    let d2 = make_doc(2, 50.0, 100.0, 50.0, Some("ptr"), false);
    host.publish(&d2);
    let flushed = host.frame(vec![]);
    assert!(host.core.has_active_pointer_press(), "drag must survive matching node+command republish");
    assert_eq!(flushed.outbound.len(), 1, "pending Move must flush post-draw");
    assert_eq!(flushed.outbound[0].surface_version, ver(2));
    let pay = decode_ptr(&flushed.outbound[0]);
    assert_eq!(pay.phase, PointerPhase::Move);
    let rect2 = host.fill_rects(&flushed)[0];
    assert!((pay.width.get() - f64::from(rect2.w)).abs() < 1e-3);
    assert!((pay.height.get() - f64::from(rect2.h)).abs() < 1e-3);
    assert!((pay.local_x.get() - f64::from(raw_at.0 - rect2.x)).abs() < 1e-3);
    assert!((pay.local_y.get() - f64::from(raw_at.1 - rect2.y)).abs() < 1e-3);
    complete(&mut host.state, &flushed.outbound[0]);

    // 2. Modal trap queues Cancel ONCE and drops pending Move so stale Move never flushes!
    let mv_in_flight = host.frame(vec![InputEvent::PointerMove { at: mid(rect2), buttons: 0, modifiers: mods()  }]);
    assert_eq!(mv_in_flight.outbound.len(), 1);
    let mv_stale = host.frame(vec![InputEvent::PointerMove { at: (rect2.x + 10.0, rect2.y + 10.0), buttons: 0, modifiers: mods()  }]);
    assert!(mv_stale.outbound.is_empty());

    complete(&mut host.state, &mv_in_flight.outbound[0]);
    let d3_modal = make_doc(3, 50.0, 100.0, 50.0, Some("ptr"), true);
    host.publish(&d3_modal);
    let trapped = host.frame(vec![]);
    assert!(!host.core.has_active_pointer_press(), "modal trap must take Press::Pointer");
    assert_eq!(trapped.outbound.len(), 1, "only Cancel must flush, never stale Move");
    assert_eq!(decode_ptr(&trapped.outbound[0]).phase, PointerPhase::Cancel);

    // 3. CommandId change drops press silently + clears pending move (NO Cancel).
    let d4 = make_doc(4, 0.0, 200.0, 100.0, Some("ptr"), false);
    host.publish(&d4);
    let f4 = host.frame(vec![]);
    let r4 = host.fill_rects(&f4)[0];
    host.frame(vec![InputEvent::PointerDown { at: mid(r4), button: PointerButton::Primary, modifiers: mods() }]);
    let m4 = host.frame(vec![InputEvent::PointerMove { at: mid(r4), buttons: 0, modifiers: mods()  }]);
    host.frame(vec![InputEvent::PointerMove { at: (r4.x + 5.0, r4.y + 5.0), buttons: 0, modifiers: mods()  }]);
    complete(&mut host.state, &m4.outbound[0]);
    host.publish(&make_doc(5, 0.0, 200.0, 100.0, Some("ptr2"), false));
    let changed = host.frame(vec![]);
    assert!(!host.core.has_active_pointer_press());
    assert!(changed.outbound.is_empty(), "command change drops silently without Cancel or Move");

    // 4. Lost on_pointer drops press silently + clears pending move.
    host.publish(&make_doc(6, 0.0, 200.0, 100.0, Some("ptr"), false));
    host.frame(vec![]);
    host.frame(vec![InputEvent::PointerDown { at: mid(r4), button: PointerButton::Primary, modifiers: mods() }]);
    let m6 = host.frame(vec![InputEvent::PointerMove { at: mid(r4), buttons: 0, modifiers: mods()  }]);
    host.frame(vec![InputEvent::PointerMove { at: (r4.x + 5.0, r4.y + 5.0), buttons: 0, modifiers: mods()  }]);
    complete(&mut host.state, &m6.outbound[0]);
    host.publish(&make_doc(7, 0.0, 200.0, 100.0, None, false));
    let lost = host.frame(vec![]);
    assert!(!host.core.has_active_pointer_press());
    assert!(lost.outbound.is_empty());

    // 5. Node vanish drops press silently + clears pending move.
    host.publish(&make_doc(8, 0.0, 200.0, 100.0, Some("ptr"), false));
    host.frame(vec![]);
    host.frame(vec![InputEvent::PointerDown { at: mid(r4), button: PointerButton::Primary, modifiers: mods() }]);
    let m8 = host.frame(vec![InputEvent::PointerMove { at: mid(r4), buttons: 0, modifiers: mods()  }]);
    host.frame(vec![InputEvent::PointerMove { at: (r4.x + 5.0, r4.y + 5.0), buttons: 0, modifiers: mods()  }]);
    complete(&mut host.state, &m8.outbound[0]);
    host.publish(&doc(9, root_col(vec![]), vec![ptr_decl("ptr")], vec![]));
    let vanished = host.frame(vec![]);
    assert!(!host.core.has_active_pointer_press());
    assert!(vanished.outbound.is_empty());

    // 6. clear_focus() drops pending move and emits PointerPhase::Cancel; reset_drafts() drops press silently + clears pending move.
    host.publish(&make_doc(10, 0.0, 200.0, 100.0, Some("ptr"), false));
    host.frame(vec![]);
    host.frame(vec![InputEvent::PointerDown { at: mid(r4), button: PointerButton::Primary, modifiers: mods() }]);
    let m10 = host.frame(vec![InputEvent::PointerMove { at: mid(r4), buttons: 0, modifiers: mods()  }]);
    host.frame(vec![InputEvent::PointerMove { at: (r4.x + 5.0, r4.y + 5.0), buttons: 0, modifiers: mods()  }]);
    host.core.clear_focus();
    assert!(!host.core.has_active_pointer_press());
    complete(&mut host.state, &m10.outbound[0]);
    let after_clear = host.frame(vec![]);
    assert_eq!(after_clear.outbound.len(), 1, "clear_focus must drop pending Move and emit PointerPhase::Cancel");
    assert_eq!(
        wire::decode_pointer_event(&after_clear.outbound[0].payload).unwrap().phase,
        PointerPhase::Cancel
    );

    host.frame(vec![InputEvent::PointerDown { at: mid(r4), button: PointerButton::Primary, modifiers: mods() }]);
    let m11 = host.frame(vec![InputEvent::PointerMove { at: mid(r4), buttons: 0, modifiers: mods()  }]);
    host.frame(vec![InputEvent::PointerMove { at: (r4.x + 5.0, r4.y + 5.0), buttons: 0, modifiers: mods()  }]);
    host.core.reset_drafts(Some(&d1.record_key()));
    assert!(!host.core.has_active_pointer_press());
    complete(&mut host.state, &m11.outbound[0]);
    assert!(host.frame(vec![]).outbound.is_empty(), "reset_drafts must drop pending Move");

    // 7. Surface delete (!replaced) drops press silently + forgets commands & pending move.
    host.frame(vec![InputEvent::PointerDown { at: mid(r4), button: PointerButton::Primary, modifiers: mods() }]);
    let m12 = host.frame(vec![InputEvent::PointerMove { at: mid(r4), buttons: 0, modifiers: mods()  }]);
    host.frame(vec![InputEvent::PointerMove { at: (r4.x + 5.0, r4.y + 5.0), buttons: 0, modifiers: mods()  }]);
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
    let mv1 = host.frame(vec![InputEvent::PointerMove { at: mid(rect), buttons: 0, modifiers: mods()  }]);
    host.frame(vec![InputEvent::PointerMove { at: (rect.x + 150.0, rect.y + 50.0), buttons: 0, modifiers: mods()  }]);

    // 1. LayoutError::Frame (0x0 viewport) sets drawn_fresh = false and defers flush.
    complete(&mut host.state, &mv1.outbound[0]);
    let frame_err = host.frame_in((0.0, 0.0), vec![]);
    assert!(frame_err.outbound.is_empty(), "LayoutError::Frame must defer flush_pending");
    assert!(!host.core.would_start_pointer_press(mid(rect), PointerButton::Primary));

    // Next fresh draw flushes the deferred Move!
    let recovered = host.frame(vec![]);
    assert_eq!(recovered.outbound.len(), 1);
    assert_eq!(decode_ptr(&recovered.outbound[0]).phase, PointerPhase::Move);
    complete(&mut host.state, &recovered.outbound[0]);

    // 2. LayoutError::OutOfRange also sets drawn_fresh = false and defers flush.
    let mv3 = host.frame(vec![InputEvent::PointerMove { at: (rect.x + 20.0, rect.y + 20.0), buttons: 0, modifiers: mods()  }]);
    host.frame(vec![InputEvent::PointerMove { at: (rect.x + 180.0, rect.y + 80.0), buttons: 0, modifiers: mods()  }]);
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
    assert_eq!(flushed_v3.outbound[0].surface_version, ver(3));
    assert_eq!(decode_ptr(&flushed_v3.outbound[0]).phase, PointerPhase::Move);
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
    assert_eq!(decode_whl(&w3.outbound[0]).delta_y.get(), 12.0);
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
    assert_eq!(decode_whl(&flushed.outbound[0]).delta_y.get(), -7.0);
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
            modifiers: KeyModifiers { shift: false, ctrl: false, alt: false, meta: false },
            command: "submit".into(),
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
    assert_eq!(decode_ptr(&up_during_confirm.outbound[0]).phase, PointerPhase::Up);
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
    assert_eq!(decode_ptr(&cancel_during_confirm.outbound[0]).phase, PointerPhase::Cancel);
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
    let m1 = host.frame(vec![InputEvent::PointerMove { at: (canvas_pt.0 + 4.0, canvas_pt.1), buttons: 0, modifiers: mods()  }]);
    assert_eq!(m1.outbound.len(), 1);
    host.frame(vec![InputEvent::PointerMove { at: (canvas_pt.0 + 12.0, canvas_pt.1), buttons: 0, modifiers: mods()  }]);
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
        common: NodeCommon { visible: flag_bind("modal"), ..common("modal") },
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
    let ctrl = KeyModifiers { ctrl: true, ..KeyModifiers { shift: false, ctrl: false, alt: false, meta: false } };
    let ctrl_alt = KeyModifiers { ctrl: true, alt: true, ..KeyModifiers { shift: false, ctrl: false, alt: false, meta: false } };
    let shortcuts = vec![
        ShortcutDecl { key: ShortcutKey::Space, modifiers: KeyModifiers { shift: false, ctrl: false, alt: false, meta: false }, command: "play_pause".into(), allow_repeat: false },
        ShortcutDecl { key: ShortcutKey::Char(ShortcutKeyChar { ch: CharKey::try_new("Z").unwrap() }), modifiers: ctrl, command: "undo".into(), allow_repeat: true },
        ShortcutDecl { key: ShortcutKey::Char(ShortcutKeyChar { ch: CharKey::try_new("s").unwrap() }), modifiers: ctrl, command: "save".into(), allow_repeat: false },
        ShortcutDecl { key: ShortcutKey::F(FunctionKey { number: FunctionKeyNumber::try_new(5).unwrap() }), modifiers: KeyModifiers { shift: false, ctrl: false, alt: false, meta: false }, command: "refresh".into(), allow_repeat: false },
        ShortcutDecl { key: ShortcutKey::Escape, modifiers: KeyModifiers { shift: false, ctrl: false, alt: false, meta: false }, command: "clear_sel".into(), allow_repeat: false },
        ShortcutDecl { key: ShortcutKey::Tab, modifiers: ctrl, command: "tab_cmd".into(), allow_repeat: false },
        ShortcutDecl { key: ShortcutKey::Char(ShortcutKeyChar { ch: CharKey::try_new("s").unwrap() }), modifiers: ctrl_alt, command: "altgr_cmd".into(), allow_repeat: false },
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
        width: non_neg(80.0),
        height: non_neg(20.0),
        ops: vec![
            PathOp::MoveTo(PathMoveTo { x: fin(0.0), y: fin(0.0) }),
            PathOp::LineTo(PathLineTo { x: fin(80.0), y: fin(20.0) }),
        ],
        cache_key: None,
        fill: None,
        stroke: None,
        stroke_paint: None,
        shadow: None,
        on_pointer: Some(command("ptr")),
        on_wheel: None,
        tooltip_node: None,
    });
    let transparent_whl_path = Node::Path(PathNode {
        common: common("p-whl"),
        width: non_neg(80.0),
        height: non_neg(20.0),
        ops: vec![
            PathOp::MoveTo(PathMoveTo { x: fin(0.0), y: fin(0.0) }),
            PathOp::LineTo(PathLineTo { x: fin(80.0), y: fin(20.0) }),
        ],
        cache_key: None,
        fill: None,
        stroke: None,
        stroke_paint: None,
        shadow: None,
        on_pointer: None,
        on_wheel: Some(command("whl")),
        tooltip_node: None,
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
        tooltip_node: None,
        arg: None,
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
        common: NodeCommon { visible: flag_bind("modal"), ..common("modal") },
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
            over_surface: true,
            dragging: false,
            drag_over_surface: false,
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
            over_surface: true,
            dragging: false,
            drag_over_surface: false,
        },
        "transparent Box with on_wheel"
    );
    assert_eq!(
        host.core.host_hints(Some((10.0, 50.0))),
        HostHints {
            wants_pointer: true,
            wants_wheel: true,
            wants_pointer_handler: false,
            wants_keyboard: false,
            cursor_shape: CursorShape::Default,
            over_surface: true,
            dragging: false,
            drag_over_surface: false,
        },
        "scrollable Overflow::Scroll must have wants_wheel == true"
    );
    assert_eq!(
        host.core.host_hints(Some((10.0, 70.0))),
        HostHints {
            wants_pointer: true,
            wants_wheel: false,
            wants_pointer_handler: true,
            wants_keyboard: false,
            cursor_shape: CursorShape::Pointer,
            over_surface: true,
            dragging: false,
            drag_over_surface: false,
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
            over_surface: true,
            dragging: false,
            drag_over_surface: false,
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
            over_surface: true,
            dragging: false,
            drag_over_surface: false,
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
            over_surface: true,
            dragging: false,
            drag_over_surface: false,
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
            over_surface: true,
            dragging: false,
            drag_over_surface: false,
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
            over_surface: false,
            dragging: false,
            drag_over_surface: false,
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
            over_surface: true,
            dragging: false,
            drag_over_surface: false,
        },
        "modal floor blocks background wants_wheel/wants_pointer_handler"
    );

    // Non-empty document.shortcuts must NOT set wants_keyboard = true when unfocused (prevents locking WASD game input).
    set_flag(&mut host.state, "modal", false);
    let d_with_shortcuts = doc(
        2,
        root,
        vec![ptr_decl("ptr"), whl_decl("whl"), cmd_decl("submit", None), cmd_decl("click", None), cmd_decl("dismiss", None)],
        vec![ShortcutDecl {
            key: ShortcutKey::Space,
            modifiers: KeyModifiers { shift: false, ctrl: false, alt: false, meta: false },
            command: "click".into(),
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
            wants_keyboard: false,
            cursor_shape: CursorShape::Default,
            over_surface: false,
            dragging: false,
            drag_over_surface: false,
        },
        "document.shortcuts alone must leave wants_keyboard = false when unfocused"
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
    assert_eq!(decode_whl(&h_flushed.outbound[0]).delta_x.get(), 12.0);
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
        common: NodeCommon { visible: flag_bind("modal"), ..common("modal") },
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
    assert_eq!(decode_ptr(&trapped.outbound[0]).phase, PointerPhase::Cancel);
    assert_eq!(trapped.outbound[0].captured, expected_cap);
}

#[test]
fn focused_text_input_empty_selection_swallows_ctrl_c_and_ctrl_x_over_shortcuts() {
    let ctrl = KeyModifiers { ctrl: true, ..KeyModifiers { shift: false, ctrl: false, alt: false, meta: false } };
    let shortcuts = vec![
        ShortcutDecl {
            key: ShortcutKey::Char(ShortcutKeyChar { ch: CharKey::try_new("c").unwrap() }),
            modifiers: ctrl,
            command: "copy_cmd".into(),
            allow_repeat: false,
        },
        ShortcutDecl {
            key: ShortcutKey::Char(ShortcutKeyChar { ch: CharKey::try_new("x").unwrap() }),
            modifiers: ctrl,
            command: "cut_cmd".into(),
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

// =================================================================================================
// DnD Cut 2 integration tests: HitMode pass-through, over_surface, PointerHitTarget, reconcile,
// post-draw flush_pending recomputation, and SessionOverlay consistency.
// =================================================================================================

fn set_hit_mode(node: &mut Node, mode: HitMode) {
    match node {
        Node::Box(n) => n.common.hit_mode = mode,
        Node::Text(n) => n.common.hit_mode = mode,
        Node::Image(n) => n.common.hit_mode = mode,
        Node::Button(n) => n.common.hit_mode = mode,
        Node::Toggle(n) => n.common.hit_mode = mode,
        Node::Slider(n) => n.common.hit_mode = mode,
        Node::TextInput(n) => n.common.hit_mode = mode,
        Node::Select(n) => n.common.hit_mode = mode,
        Node::Repeat(n) => n.common.hit_mode = mode,
        Node::Overlay(n) => n.common.hit_mode = mode,
        Node::Plot(n) => n.common.hit_mode = mode,
        Node::Embed(n) => n.common.hit_mode = mode,
        Node::Use(n) => n.common.hit_mode = mode,
        Node::Path(n) => n.common.hit_mode = mode,
        Node::Slot(_) => {}
    }
}

fn abs_box(
    id: &str,
    left: f64,
    top: f64,
    w: f64,
    h: f64,
    bg: Option<&str>,
    hit_mode: HitMode,
    on_pointer: Option<&str>,
    children: Vec<Node>,
) -> Node {
    let mut node = sized_box(id, w, h, bg, Overflow::Visible, on_pointer, None, children);
    if let Node::Box(b) = &mut node {
        b.common.hit_mode = hit_mode;
        b.style.position = Position::Absolute;
        b.style.inset = InsetVal { top: Some(px(top)), left: Some(px(left)), right: None, bottom: None };
    }
    node
}

fn put_record_item(state: &mut MemState, schema: &str, key: &str) {
    state.put_value(
        Address {
            provider: PROVIDER.into(),
            schema: schema.into(),
            key: key.into(),
        },
        StateValue::Record(vec![("Id".into(), StateValue::Text(key.into()))]),
    );
}

#[test]
fn dnd_drag_ghost_ignore_passes_through_to_drop_target_and_3d_scene_with_matching_host_hints() {
    // Source panel at (0, 0, 80x80) with on_pointer.
    let source = abs_box("src", 0.0, 0.0, 80.0, 80.0, Some("thing.surface"), HitMode::Auto, Some("drag"), vec![]);
    // Equipment grid drop target at (100, 0, 100x80) with HitMode::DropTarget and NO background.
    let equip_grid = abs_box("equip-grid", 100.0, 0.0, 100.0, 80.0, None, HitMode::DropTarget, None, vec![]);
    // Opaque DragGhost covering BOTH equip-grid (100..200) AND empty 3D scene (200..300) with Image + Text children!
    let ghost_img = Node::Image(ImageNode {
        common: common("ghost-img"),
        catalog: "icons".into(),
        asset: "icon-sword".into(),
        alt: lit_text("Sword"),
        fit: ImageFit::Contain,
        tooltip_node: None,
    });
    let ghost_txt = text("ghost-txt", "Sword");
    let drag_ghost = abs_box(
        "drag-ghost",
        100.0,
        0.0,
        200.0,
        80.0,
        Some("thing.accent"),
        HitMode::Ignore,
        None,
        vec![ghost_img, ghost_txt],
    );

    let d = doc(1, root_col(vec![source, equip_grid, drag_ghost]), vec![ptr_decl("drag")], vec![]);
    let mut host = Host::new(&d, MODES[0]);
    host.frame(vec![]);

    // Down on src -> starts active drag press.
    let down_out = host.frame(vec![InputEvent::PointerDown {
        at: (20.0, 20.0),
        button: PointerButton::Primary,
        modifiers: mods(),
    }]);
    assert_eq!(down_out.outbound.len(), 1);
    let p_down = decode_ptr(&down_out.outbound[0]);
    assert_eq!(p_down.phase, PointerPhase::Down);
    assert_eq!((p_down.surface_x.get(), p_down.surface_y.get()), (20.0, 20.0));
    assert!(p_down.over_surface);
    assert_eq!(p_down.target.as_ref().unwrap().node, "src");

    // Drag under opaque DragGhost over equip-grid (130, 30):
    // DragGhost + Image + Text are skipped; equip-grid (DropTarget) IS hit!
    let over_equip = (130.0, 30.0);
    let m1 = host.frame(vec![InputEvent::PointerMove { at: over_equip, buttons: 0, modifiers: mods()  }]);
    assert_eq!(m1.outbound.len(), 1);
    let p1 = decode_ptr(&m1.outbound[0]);
    assert_eq!(p1.phase, PointerPhase::Move);
    assert_eq!((p1.surface_x.get(), p1.surface_y.get()), (130.0, 30.0));
    assert!(p1.over_surface);
    let t1 = p1.target.as_ref().expect("must hit equip-grid through DragGhost");
    assert_eq!(t1.node, "equip-grid");
    assert!(t1.items.is_empty());
    assert_eq!((t1.local_x.get(), t1.local_y.get(), t1.width.get(), t1.height.get()), (30.0, 30.0, 100.0, 80.0));
    assert_eq!((t1.x.get(), t1.y.get()), (0.3, 0.375));

    let hints_equip = host.core.host_hints(Some(over_equip));
    assert!(hints_equip.wants_pointer);
    assert!(hints_equip.wants_pointer_handler);
    assert_eq!(hints_equip.over_surface, p1.over_surface);

    complete(&mut host.state, &m1.outbound[0]);

    // Drag under opaque DragGhost over empty 3D scene (250, 40):
    // over_surface == false, target == None, while HostHints.wants_pointer stays true during active drag!
    let over_3d = (250.0, 40.0);
    let m2 = host.frame(vec![InputEvent::PointerMove { at: over_3d, buttons: 0, modifiers: mods()  }]);
    assert_eq!(m2.outbound.len(), 1);
    let p2 = decode_ptr(&m2.outbound[0]);
    assert_eq!((p2.surface_x.get(), p2.surface_y.get()), (250.0, 40.0));
    assert!(!p2.over_surface);
    assert_eq!(p2.target.as_ref(), None);

    let hints_3d = host.core.host_hints(Some(over_3d));
    assert!(hints_3d.wants_pointer, "active drag keeps wants_pointer=true");
    assert!(hints_3d.wants_pointer_handler);
    assert!(!hints_3d.over_surface, "HostHints.over_surface must match PointerEventPayload.over_surface");
    assert_eq!(hints_3d.over_surface, p2.over_surface);

    // Non-finite Move & Up coordinates never panic (sanitize_surface_coords -> 0.0, over_surface=false, target=None).
    complete(&mut host.state, &m2.outbound[0]);
    let m_nan = host.frame(vec![InputEvent::PointerMove { at: (f32::NAN, f32::INFINITY), buttons: 0, modifiers: mods()  }]);
    assert_eq!(m_nan.outbound.len(), 1);
    let p_nan = decode_ptr(&m_nan.outbound[0]);
    assert_eq!((p_nan.surface_x.get(), p_nan.surface_y.get()), (0.0, 0.0));
    assert!(!p_nan.over_surface);
    assert_eq!(p_nan.target.as_ref(), None);

    let up_out = host.frame(vec![InputEvent::PointerUp {
        at: over_equip,
        button: PointerButton::Primary,
        modifiers: mods(),
    }]);
    assert_eq!(up_out.outbound.len(), 1);
    let p_up = decode_ptr(&up_out.outbound[0]);
    assert_eq!(p_up.phase, PointerPhase::Up);
    assert!(p_up.over_surface);
    assert_eq!(p_up.target.as_ref().unwrap().node, "equip-grid");
}

#[test]
fn dnd_ignore_cascade_is_non_overridable_and_transparent_sibling_does_not_occlude_drop_target() {
    let source = abs_box("src", 0.0, 0.0, 60.0, 60.0, Some("thing.surface"), HitMode::Auto, Some("drag"), vec![]);
    let equip_grid = abs_box("equip-grid", 80.0, 0.0, 100.0, 80.0, Some("thing.surface"), HitMode::DropTarget, None, vec![]);

    // Transparent unpainted sibling Box(Auto) painted AFTER equip-grid covering its left half (80..130):
    // must NOT occlude equip-grid!
    let transparent_sibling = abs_box(
        "transparent-overlay",
        80.0,
        0.0,
        50.0,
        80.0,
        None,
        HitMode::Auto,
        None,
        vec![text("unselectable-lbl", "HUD")],
    );

    // HitMode::Ignore container painted AFTER equip-grid covering its right half (130..180)
    // containing children with HitMode::Auto, HitMode::DropTarget, and an enabled Button!
    // Cascade is non-overridable -> ALL children stay ignored, so hits pass through to equip-grid!
    let mut inner_drop = sized_box("ignored-child-drop", 50.0, 40.0, Some("thing.accent"), Overflow::Visible, Some("drag"), None, vec![]);
    set_hit_mode(&mut inner_drop, HitMode::DropTarget);
    let mut inner_btn = btn("ignored-child-btn", "click", true);
    set_hit_mode(&mut inner_btn, HitMode::Auto);
    let ignored_container = abs_box(
        "ignored-parent",
        130.0,
        0.0,
        50.0,
        80.0,
        Some("thing.accent"),
        HitMode::Ignore,
        None,
        vec![inner_drop, inner_btn],
    );

    let d = doc(
        1,
        root_col(vec![source, equip_grid, transparent_sibling, ignored_container]),
        vec![ptr_decl("drag"), cmd_decl("click", None)],
        vec![],
    );
    let mut host = Host::new(&d, MODES[0]);
    host.frame(vec![]);

    // Clicking inside ignored-parent must NOT click inner_btn or start drag on inner_drop.
    let click_ignored = host.frame(vec![
        InputEvent::PointerDown { at: (150.0, 20.0), button: PointerButton::Primary, modifiers: mods() },
        InputEvent::PointerUp { at: (150.0, 20.0), button: PointerButton::Primary, modifiers: mods() },
    ]);
    assert!(click_ignored.outbound.is_empty(), "children inside HitMode::Ignore must not receive pointer clicks");

    // Drag from src over transparent sibling (100, 30) -> sees right through to equip-grid!
    host.frame(vec![InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: mods() }]);
    let m_trans = host.frame(vec![InputEvent::PointerMove { at: (100.0, 30.0), buttons: 0, modifiers: mods()  }]);
    let p_trans = decode_ptr(&m_trans.outbound[0]);
    assert!(p_trans.over_surface);
    assert_eq!(p_trans.target.as_ref().unwrap().node, "equip-grid");
    complete(&mut host.state, &m_trans.outbound[0]);

    // Drag over ignored-parent (150, 20) -> non-overridable Ignore cascade passes right through to equip-grid!
    let m_ign = host.frame(vec![InputEvent::PointerMove { at: (150.0, 20.0), buttons: 0, modifiers: mods()  }]);
    let p_ign = decode_ptr(&m_ign.outbound[0]);
    assert!(p_ign.over_surface);
    assert_eq!(p_ign.target.as_ref().unwrap().node, "equip-grid");
}

#[test]
fn dnd_passive_drop_target_never_steals_down_yet_reports_target_on_cross_panel_move_and_up() {
    let source = abs_box("src", 0.0, 0.0, 80.0, 80.0, Some("thing.surface"), HitMode::Auto, Some("drag"), vec![]);
    // Passive Trash drop zone: NO on_pointer, NO background, HitMode::DropTarget.
    let trash = abs_box("trash", 120.0, 0.0, 80.0, 80.0, None, HitMode::DropTarget, None, vec![]);

    let d = doc(1, root_col(vec![source, trash]), vec![ptr_decl("drag")], vec![]);
    let mut host = Host::new(&d, MODES[0]);
    host.frame(vec![]);

    let trash_pt = (150.0, 40.0);
    assert!(!host.core.would_start_pointer_press(trash_pt, PointerButton::Primary));
    assert_eq!(
        host.core.host_hints(Some(trash_pt)),
        HostHints {
            wants_pointer: true,
            wants_wheel: false,
            wants_pointer_handler: false,
            wants_keyboard: false,
            cursor_shape: CursorShape::Default,
            over_surface: true,
            dragging: false,
            drag_over_surface: false,
        }
    );

    // Pressing directly on passive DropTarget does NOT steal Down or start Press::Pointer.
    let down_trash = host.frame(vec![InputEvent::PointerDown {
        at: trash_pt,
        button: PointerButton::Primary,
        modifiers: mods(),
    }]);
    assert!(down_trash.outbound.is_empty());
    assert!(!host.core.has_active_pointer_press());
    assert!(!host.core.has_active_press());

    // Dragging from src onto trash reports target=Some("trash") on Move AND Up!
    host.frame(vec![InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: mods() }]);
    let mv_trash = host.frame(vec![InputEvent::PointerMove { at: trash_pt, buttons: 0, modifiers: mods()  }]);
    let p_mv = decode_ptr(&mv_trash.outbound[0]);
    assert!(p_mv.over_surface);
    let t_mv = p_mv.target.as_ref().expect("trash hit on Move");
    assert_eq!(t_mv.node, "trash");
    assert_eq!((t_mv.local_x.get(), t_mv.local_y.get()), (30.0, 40.0));

    let up_trash = host.frame(vec![InputEvent::PointerUp {
        at: trash_pt,
        button: PointerButton::Primary,
        modifiers: mods(),
    }]);
    let p_up = decode_ptr(&up_trash.outbound[0]);
    assert_eq!(p_up.phase, PointerPhase::Up);
    assert!(p_up.over_surface);
    assert_eq!(p_up.target.as_ref().unwrap().node, "trash");
}

#[test]
fn dnd_full_aetheria_cross_panel_flow_repeat_items_disabled_button_fallthrough_and_cancel() {
    // Cargo Repeat at (0, 0): 1 item ("sword"), 80x40 slot with on_pointer.
    let cargo_repeat = Node::Repeat(RepeatNode {
        common: common("cargo"),
        collection: CollectionSource::Records(RecordsSource {
            provider: Some(PROVIDER.into()),
            schema: "gamecult.thing3.test.cargo.v1".into(),
            key_prefix: "".into(),
        }),
        key_member: path(&["Id"]),
        template: std::boxed::Box::new(sized_box(
            "cargo-slot",
            80.0,
            40.0,
            Some("thing.surface"),
            Overflow::Visible,
            Some("drag"),
            None,
            vec![],
        )),
    });
    let cargo_panel = abs_box("cargo-panel", 0.0, 0.0, 80.0, 80.0, None, HitMode::Auto, None, vec![cargo_repeat]);

    // Equipment grid DropTarget at (100, 0, 100x80).
    let equip_grid = abs_box("equip-grid", 100.0, 0.0, 100.0, 80.0, Some("thing.surface"), HitMode::DropTarget, None, vec![]);

    // ActionBar Repeat at (0, 100): items ["slot_1", "slot_2", "slot_3"], each an enabled Button of width 60, height 30.
    let mut action_btn = btn("action-slot", "use_action", true);
    if let Node::Button(b) = &mut action_btn {
        b.content = vec![sized_box("action-slot-body", 60.0, 30.0, None, Overflow::Visible, None, None, vec![])];
    }
    let action_repeat = Node::Repeat(RepeatNode {
        common: common("actionbar"),
        collection: CollectionSource::Records(RecordsSource {
            provider: Some(PROVIDER.into()),
            schema: "gamecult.thing3.test.action.v1".into(),
            key_prefix: "".into(),
        }),
        key_member: path(&["Id"]),
        template: std::boxed::Box::new(action_btn),
    });
    let mut action_panel = abs_box("action-panel", 0.0, 100.0, 240.0, 40.0, None, HitMode::Auto, None, vec![action_repeat]);
    if let Node::Box(b) = &mut action_panel {
        b.style.direction = Direction::Row;
    }

    // DropTarget Box at (100, 160, 160x60) holding:
    //  - disabled Button (HitMode::Auto) -> must fall through to enclosing "drop-wrap"!
    //  - disabled Button (HitMode::DropTarget) -> explicitly claims target itself!
    let mut dis_auto = btn("dis-auto", "use_action", false);
    if let Node::Button(b) = &mut dis_auto {
        b.content = vec![sized_box("dis-auto-body", 70.0, 40.0, None, Overflow::Visible, None, None, vec![])];
    }
    let mut dis_drop = btn("dis-drop", "use_action", false);
    if let Node::Button(b) = &mut dis_drop {
        b.common.hit_mode = HitMode::DropTarget;
        b.content = vec![sized_box("dis-drop-body", 70.0, 40.0, None, Overflow::Visible, None, None, vec![])];
    }
    let mut drop_wrap = abs_box(
        "drop-wrap",
        100.0,
        160.0,
        160.0,
        60.0,
        Some("thing.surface"),
        HitMode::DropTarget,
        None,
        vec![dis_auto, dis_drop],
    );
    if let Node::Box(b) = &mut drop_wrap {
        b.style.direction = Direction::Row;
    }

    let d = doc(
        1,
        root_col(vec![cargo_panel, equip_grid, action_panel, drop_wrap]),
        vec![ptr_decl("drag"), cmd_decl("use_action", None)],
        vec![],
    );

    let mut host = Host::new(&d, MODES[0]);
    put_record_item(&mut host.state, "gamecult.thing3.test.cargo.v1", "sword");
    put_record_item(&mut host.state, "gamecult.thing3.test.action.v1", "slot_1");
    put_record_item(&mut host.state, "gamecult.thing3.test.action.v1", "slot_2");
    put_record_item(&mut host.state, "gamecult.thing3.test.action.v1", "slot_3");
    let f0 = host.frame(vec![]);

    // Locate actionbar buttons and disabled buttons from rendered FillRects (Button draws FillRect).
    let rects = host.fill_rects(&f0);
    // Find the 3 actionbar button rects (y near 100), sorted left-to-right.
    let mut action_rects: Vec<Rect> = rects.iter().copied().filter(|r| (r.y - 100.0).abs() < 2.0).collect();
    action_rects.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert_eq!(action_rects.len(), 3, "expected 3 actionbar buttons, got {action_rects:?}");
    let slot3_pt = mid(action_rects[2]);

    let mut dis_rects: Vec<Rect> = rects.iter().copied().filter(|r| (r.y - 160.0).abs() < 2.0 && r.w < 100.0).collect();
    dis_rects.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert_eq!(dis_rects.len(), 2, "expected 2 disabled buttons inside drop-wrap, got {dis_rects:?}");
    let dis_auto_pt = mid(dis_rects[0]);
    let dis_drop_pt = mid(dis_rects[1]);

    // 1. PointerDown on Cargo slot "sword" at (20, 20).
    let down = host.frame(vec![InputEvent::PointerDown {
        at: (20.0, 20.0),
        button: PointerButton::Primary,
        modifiers: mods(),
    }]);
    assert_eq!(down.outbound.len(), 1);
    assert_eq!(down.outbound[0].source, nid("cargo-slot"));
    assert_eq!(down.outbound[0].items, vec!["sword"]);
    let p_down = decode_ptr(&down.outbound[0]);
    assert!(p_down.over_surface);
    assert_eq!(p_down.target.as_ref().unwrap().node, "cargo-slot");
    assert_eq!(p_down.target.as_ref().unwrap().items, &["sword".to_string()]);

    // 2. Move over Equipment grid at (125, 40) -> local=(25, 40) relative to equip-grid.
    let m_eq = host.frame(vec![InputEvent::PointerMove { at: (125.0, 40.0), buttons: 0, modifiers: mods()  }]);
    let p_eq = decode_ptr(&m_eq.outbound[0]);
    assert!(p_eq.over_surface);
    let t_eq = p_eq.target.as_ref().expect("equip-grid");
    assert_eq!(t_eq.node, "equip-grid");
    assert!(t_eq.items.is_empty());
    assert_eq!((t_eq.local_x.get(), t_eq.local_y.get(), t_eq.width.get(), t_eq.height.get()), (25.0, 40.0, 100.0, 80.0));
    complete(&mut host.state, &m_eq.outbound[0]);

    // 3. Move over ActionBar slot_3 Button inside Repeat -> target.node == "action-slot", target.items == ["slot_3"].
    let m_act = host.frame(vec![InputEvent::PointerMove { at: slot3_pt, buttons: 0, modifiers: mods()  }]);
    let p_act = decode_ptr(&m_act.outbound[0]);
    assert!(p_act.over_surface);
    let t_act = p_act.target.as_ref().expect("action-slot");
    assert_eq!(t_act.node, "action-slot");
    assert_eq!(t_act.items, &["slot_3".to_string()]);
    complete(&mut host.state, &m_act.outbound[0]);

    // 4a. Move over disabled Button (HitMode::Auto) inside drop-wrap -> falls through to "drop-wrap"!
    let m_dis_auto = host.frame(vec![InputEvent::PointerMove { at: dis_auto_pt, buttons: 0, modifiers: mods()  }]);
    let p_dis_auto = decode_ptr(&m_dis_auto.outbound[0]);
    assert!(p_dis_auto.over_surface);
    assert_eq!(p_dis_auto.target.as_ref().expect("enclosing drop-wrap").node, "drop-wrap");
    complete(&mut host.state, &m_dis_auto.outbound[0]);

    // 4b. Move over disabled Button (HitMode::DropTarget) -> reports "dis-drop" itself!
    let m_dis_drop = host.frame(vec![InputEvent::PointerMove { at: dis_drop_pt, buttons: 0, modifiers: mods()  }]);
    let p_dis_drop = decode_ptr(&m_dis_drop.outbound[0]);
    assert!(p_dis_drop.over_surface);
    assert_eq!(p_dis_drop.target.as_ref().expect("dis-drop button").node, "dis-drop");
    complete(&mut host.state, &m_dis_drop.outbound[0]);

    // 5. Move over empty 3D scene at (350, 280) -> over_surface=false, target=None.
    let m_3d = host.frame(vec![InputEvent::PointerMove { at: (350.0, 280.0), buttons: 0, modifiers: mods()  }]);
    let p_3d = decode_ptr(&m_3d.outbound[0]);
    assert_eq!((p_3d.surface_x.get(), p_3d.surface_y.get()), (350.0, 280.0));
    assert!(!p_3d.over_surface);
    assert_eq!(p_3d.target.as_ref(), None);

    // 6. PointerCancel -> preserves surface_x/y from last Move (350, 280), over_surface=false, target=None!
    let cancel_out = host.frame(vec![InputEvent::PointerCancel]);
    assert_eq!(cancel_out.outbound.len(), 1);
    let p_cancel = decode_ptr(&cancel_out.outbound[0]);
    assert_eq!(p_cancel.phase, PointerPhase::Cancel);
    assert_eq!((p_cancel.surface_x.get(), p_cancel.surface_y.get()), (350.0, 280.0));
    assert!(!p_cancel.over_surface);
    assert_eq!(p_cancel.target.as_ref(), None);
}

#[test]
fn dnd_reconcile_drops_press_and_pending_move_silently_when_node_or_ancestor_becomes_ignore() {
    for ignore_ancestor in [false, true] {
        let make_doc = |version: i64, ignored: bool, modal_open: bool| {
            let child_mode = if ignored && !ignore_ancestor { HitMode::Ignore } else { HitMode::Auto };
            let parent_mode = if ignored && ignore_ancestor { HitMode::Ignore } else { HitMode::Auto };
            let mut canvas = sized_box("canvas", 120.0, 60.0, Some("thing.surface"), Overflow::Visible, Some("drag"), None, vec![]);
            set_hit_mode(&mut canvas, child_mode);
            let mut wrapper = sized_box("wrap", 140.0, 80.0, None, Overflow::Visible, None, None, vec![canvas]);
            set_hit_mode(&mut wrapper, parent_mode);
            let modal = Node::Overlay(OverlayNode {
                common: NodeCommon { visible: lit_bool(modal_open), ..common("modal") },
                anchor: Anchor::Viewport,
                modal: true,
                dismiss: command("dismiss"),
                children: vec![],
            });
            doc(version, root_col(vec![wrapper, modal]), vec![ptr_decl("drag"), cmd_decl("dismiss", None)], vec![])
        };

        let mut host = Host::new(&make_doc(1, false, false), MODES[0]);
        host.frame(vec![]);

        // Start press + mint Move #1 (in-flight) + queue pending Move #2.
        host.frame(vec![InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: mods() }]);
        let m1 = host.frame(vec![InputEvent::PointerMove { at: (30.0, 20.0), buttons: 0, modifiers: mods()  }]);
        assert_eq!(m1.outbound.len(), 1);
        let m2 = host.frame(vec![InputEvent::PointerMove { at: (40.0, 20.0), buttons: 0, modifiers: mods()  }]);
        assert!(m2.outbound.is_empty(), "Move #2 queued pending");
        assert!(host.core.has_active_pointer_press());

        // Complete Move #1 AND republish with node/ancestor HitMode::Ignore AND modal=true on the same frame!
        // reconcile checks in_ignored_subtree BEFORE modal_floor -> drops press silently & drops pending Move (0 outbound!).
        complete(&mut host.state, &m1.outbound[0]);
        host.publish(&make_doc(2, true, true));
        let out = host.frame(vec![]);
        assert!(
            out.outbound.is_empty(),
            "ignore_ancestor={ignore_ancestor}: must drop Press::Pointer silently and clear pending Move without emitting Cancel"
        );
        assert!(!host.core.has_active_pointer_press(), "ignore_ancestor={ignore_ancestor}");
    }
}

#[test]
fn dnd_flush_pending_recomputes_over_surface_and_target_after_layout_shift() {
    let make_doc = |version: i64, equip_left: f64| {
        let src = abs_box("src", 0.0, 0.0, 80.0, 80.0, Some("thing.surface"), HitMode::Auto, Some("drag"), vec![]);
        let equip = abs_box("equip-grid", equip_left, 0.0, 100.0, 80.0, Some("thing.surface"), HitMode::DropTarget, None, vec![]);
        doc(version, root_col(vec![src, equip]), vec![ptr_decl("drag")], vec![])
    };

    // v1: equip-grid is at x=[240, 340); point (150, 40) is over empty 3D scene!
    let mut host = Host::new(&make_doc(1, 240.0), MODES[0]);
    host.frame(vec![]);

    host.frame(vec![InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: mods() }]);
    let m1 = host.frame(vec![InputEvent::PointerMove { at: (30.0, 20.0), buttons: 0, modifiers: mods()  }]);
    assert_eq!(m1.outbound.len(), 1);

    // Move #2 queued at (150, 40) while Move #1 is still in-flight (currently empty 3D scene in v1).
    let m2 = host.frame(vec![InputEvent::PointerMove { at: (150.0, 40.0), buttons: 0, modifiers: mods()  }]);
    assert!(m2.outbound.is_empty());

    // Now v2 shifts equip-grid to x=[120, 220) covering (150, 40), and Move #1 completes!
    complete(&mut host.state, &m1.outbound[0]);
    host.publish(&make_doc(2, 120.0));
    let flushed = host.frame(vec![]);
    assert_eq!(flushed.outbound.len(), 1);
    assert_eq!(flushed.outbound[0].surface_version, ver(2));
    let p_flushed = decode_ptr(&flushed.outbound[0]);
    assert_eq!(p_flushed.phase, PointerPhase::Move);
    assert_eq!((p_flushed.surface_x.get(), p_flushed.surface_y.get()), (150.0, 40.0));
    assert!(p_flushed.over_surface, "post-draw flush_pending must recompute over_surface against fresh layout");
    let target = p_flushed.target.as_ref().expect("post-draw flush_pending must hit shifted equip-grid");
    assert_eq!(target.node, "equip-grid");
    assert_eq!((target.local_x.get(), target.local_y.get(), target.width.get(), target.height.get()), (30.0, 40.0, 100.0, 80.0));
}

#[test]
fn dnd_open_session_overlay_reports_over_surface_true_target_none_consistently() {
    let sel = select_node("pick", "choose");
    // DropTarget directly underneath where the dropdown opens (y=24..100).
    let under_drop = abs_box("under-drop", 0.0, 24.0, 160.0, 80.0, Some("thing.surface"), HitMode::DropTarget, None, vec![]);
    // Drag source off to the right at (220, 0).
    let src = abs_box("src", 220.0, 0.0, 80.0, 40.0, Some("thing.surface"), HitMode::Auto, Some("drag"), vec![]);

    let d = doc(
        1,
        root_col(vec![sel, under_drop, src]),
        vec![cmd_decl("choose", None), ptr_decl("drag")],
        vec![],
    );
    let mut host = Host::new(&d, MODES[0]);
    let f0 = host.frame(vec![]);

    // Open Select chooser dropdown.
    let sel_pt = (20.0, 12.0);
    let opened = host.frame(vec![
        InputEvent::PointerDown { at: sel_pt, button: PointerButton::Primary, modifiers: mods() },
        InputEvent::PointerUp { at: sel_pt, button: PointerButton::Primary, modifiers: mods() },
    ]);
    let _ = f0;
    let sel_color = thing_core::theme::Theme::std().color("thing.selection").unwrap();
    let row0 = opened
        .ir
        .ops
        .iter()
        .find_map(|op| match op {
            RenderOp::FillRect { rect, fill: thing_core::render::FillPaint::Solid(color), .. } if *color == sel_color => Some(*rect),
            _ => None,
        })
        .expect("session overlay row 0");
    // Session overlay starts at Select's top (row0 overlaps Select at y=1..17); row1 sits at y=17..33
    // overlapping under-drop (y=24..104). Use a point inside row1 that also sits over under-drop.
    let row_pt = (row0.x + 4.0, 26.0);
    let empty_3d_pt = (350.0, 260.0);

    // HostHints over open SessionOverlay dropdown -> over_surface=true, wants_pointer=true.
    let h_row = host.core.host_hints(Some(row_pt));
    assert!(h_row.over_surface, "open SessionOverlay dropdown is drawn UI");
    assert!(h_row.wants_pointer);

    // HostHints outside dropdown over empty 3D scene -> over_surface=false, wants_pointer=true (dismisses dropdown).
    let h_empty = host.core.host_hints(Some(empty_3d_pt));
    assert!(!h_empty.over_surface, "empty 3D scene outside dropdown is not over_surface");
    assert!(h_empty.wants_pointer);

    // Also verify pointer_hit directly via clear_focus ghost-session protection:
    // After clear_focus(), before next frame, row_pt sees through ghost dropdown to under-drop (CursorShape::Default, over_surface=true).
    host.core.clear_focus();
    let h_after_clear = host.core.host_hints(Some(row_pt));
    assert!(h_after_clear.over_surface);
    assert_eq!(h_after_clear.cursor_shape, CursorShape::Default);
    assert!(!h_after_clear.wants_keyboard);

    // Now test PointerEventPayload during a drag when a SessionOverlay is active:
    // Wait: PointerDown while SessionOverlay is open dismisses the session overlay first,
    // so verify open-session PointerEventPayload consistency via direct `host.core` state:
    // Open session again, verify `host_hints(Some(row_pt))` reports over_surface=true and Pointer cursor,
    // and verify a drag started after dismissing hits `under-drop` (proving `row_pt` actually sits over `under-drop`!).
    host.frame(vec![
        InputEvent::PointerDown { at: sel_pt, button: PointerButton::Primary, modifiers: mods() },
        InputEvent::PointerUp { at: sel_pt, button: PointerButton::Primary, modifiers: mods() },
    ]);
    assert_eq!(host.core.host_hints(Some(row_pt)).cursor_shape, CursorShape::Pointer);
    assert!(host.core.host_hints(Some(row_pt)).over_surface);
    // Dismiss dropdown by clicking empty area, then drag from src over row_pt -> now hits under-drop!
    host.frame(vec![
        InputEvent::PointerDown { at: empty_3d_pt, button: PointerButton::Primary, modifiers: mods() },
        InputEvent::PointerUp { at: empty_3d_pt, button: PointerButton::Primary, modifiers: mods() },
    ]);
    host.frame(vec![InputEvent::PointerDown { at: (240.0, 20.0), button: PointerButton::Primary, modifiers: mods() }]);
    let m_under = host.frame(vec![InputEvent::PointerMove { at: row_pt, buttons: 0, modifiers: mods()  }]);
    let p_under = decode_ptr(&m_under.outbound[0]);
    assert!(p_under.over_surface);
    assert_eq!(p_under.target.as_ref().unwrap().node, "under-drop");
}

#[test]
fn dnd_unpainted_absolute_sibling_and_text_under_painted_panel_passes_through_to_drop_target() {
    // Painted parent panel containing:
    // - drag source `src` at (0, 0, 60x60)
    // - `equip-grid` (DropTarget) at (100, 20, 100x80)
    // - overlapping unpainted Position::Absolute sibling `hud-layer` (bg: None, border: None, HitMode::Auto)
    //   holding unselectable Text("Overlay") right on top of `equip-grid`
    // - a Button with unselectable Text("Save") at (100, 120) proving Button still receives clicks through its Text child.
    let src = abs_box("src", 0.0, 0.0, 60.0, 60.0, Some("thing.surface"), HitMode::Auto, Some("drag"), vec![]);
    let equip_grid = abs_box(
        "equip-grid",
        100.0,
        20.0,
        100.0,
        80.0,
        Some("thing.surface"),
        HitMode::DropTarget,
        None,
        vec![],
    );
    let hud_layer = abs_box(
        "hud-layer",
        100.0,
        20.0,
        100.0,
        80.0,
        None,
        HitMode::Auto,
        None,
        vec![text("hud-lbl", "Overlay")],
    );
    let save_btn = btn("save", "do_save", true);
    let save_wrap = abs_box("save-wrap", 100.0, 120.0, 80.0, 32.0, None, HitMode::Auto, None, vec![save_btn]);
    let panel = abs_box(
        "panel",
        0.0,
        0.0,
        300.0,
        200.0,
        Some("thing.surface"),
        HitMode::Auto,
        None,
        vec![src, equip_grid, hud_layer, save_wrap],
    );
    let d = doc(1, root_col(vec![panel]), vec![ptr_decl("drag"), cmd_decl("do_save", None)], vec![]);
    let mut host = Host::new(&d, MODES[0]);
    host.frame(vec![]);

    // Drag from `src` directly over `hud-layer` / `hud-lbl` overlapping `equip-grid` at (110, 26).
    let overlap_pt = (110.0, 26.0);
    host.frame(vec![InputEvent::PointerDown {
        at: (20.0, 20.0),
        button: PointerButton::Primary,
        modifiers: mods(),
    }]);
    let mv = host.frame(vec![InputEvent::PointerMove { at: overlap_pt, buttons: 0, modifiers: mods()  }]);
    assert_eq!(mv.outbound.len(), 1);
    let p_mv = decode_ptr(&mv.outbound[0]);
    assert!(p_mv.over_surface);
    let t_mv = p_mv.target.as_ref().expect("unpainted sibling + text under painted panel must pass through to equip-grid");
    assert_eq!(t_mv.node, "equip-grid");
    assert_eq!((t_mv.local_x.get(), t_mv.local_y.get()), (10.0, 6.0));
    complete(&mut host.state, &mv.outbound[0]);

    let up = host.frame(vec![InputEvent::PointerUp {
        at: overlap_pt,
        button: PointerButton::Primary,
        modifiers: mods(),
    }]);
    assert_eq!(up.outbound.len(), 1);
    let p_up = decode_ptr(&up.outbound[0]);
    assert!(p_up.over_surface);
    assert_eq!(p_up.target.as_ref().expect("equip-grid on up").node, "equip-grid");

    // Clicking the unselectable Text child of Button("save") still hits Button("save") directly.
    let btn_pt = (110.0, 128.0);
    let click = host.frame(vec![
        InputEvent::PointerDown { at: btn_pt, button: PointerButton::Primary, modifiers: mods() },
        InputEvent::PointerUp { at: btn_pt, button: PointerButton::Primary, modifiers: mods() },
    ]);
    assert_eq!(click.outbound.len(), 1);
    assert_eq!(click.outbound[0].command, "do_save");
}

#[test]
fn non_finite_pointer_over_open_modal_never_claims_surface_or_dismisses_scrim() {
    let modal = Node::Overlay(OverlayNode {
        common: common("modal"),
        anchor: Anchor::Viewport,
        modal: true,
        dismiss: command("dismiss"),
        children: vec![abs_box("dialog", 40.0, 40.0, 120.0, 80.0, Some("thing.surface"), HitMode::Auto, None, vec![])],
    });
    let d = doc(1, root_col(vec![modal]), vec![cmd_decl("dismiss", None)], vec![]);
    let mut host = Host::new(&d, MODES[0]);
    host.frame(vec![]);

    for bad_pt in [(f32::NAN, 10.0), (10.0, f32::NAN), (f32::INFINITY, 10.0), (10.0, f32::NEG_INFINITY)] {
        let hints = host.core.host_hints(Some(bad_pt));
        assert!(!hints.over_surface, "bad_pt={bad_pt:?} must not claim over_surface");
        assert!(!hints.wants_pointer, "bad_pt={bad_pt:?} must not claim wants_pointer via modal scrim");

        let out = host.frame(vec![
            InputEvent::PointerDown { at: bad_pt, button: PointerButton::Primary, modifiers: mods() },
            InputEvent::PointerUp { at: bad_pt, button: PointerButton::Primary, modifiers: mods() },
        ]);
        assert!(out.outbound.is_empty(), "bad_pt={bad_pt:?} must not dismiss modal via Reach::Scrim");
    }

    // Contrast: a finite point on the scrim outside the dialog DOES report over_surface/wants_pointer and dismisses.
    let scrim_pt = (350.0, 250.0);
    let hints = host.core.host_hints(Some(scrim_pt));
    assert!(hints.over_surface);
    assert!(hints.wants_pointer);
    let dismissed = host.frame(vec![
        InputEvent::PointerDown { at: scrim_pt, button: PointerButton::Primary, modifiers: mods() },
        InputEvent::PointerUp { at: scrim_pt, button: PointerButton::Primary, modifiers: mods() },
    ]);
    assert_eq!(dismissed.outbound.len(), 1);
    assert_eq!(dismissed.outbound[0].command, "dismiss");
}

#[test]
fn host_hints_wants_keyboard_shortcuts_unfocused_vs_active_and_wants_wheel_scroll() {
    let modal_visible = flag_bind("modal_open");
    let ti = Node::TextInput(TextInputNode {
        common: common("ti"),
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("abc"),
        multiline: false,
        submit: command("submit"),
        on_change: None,
        enabled: None,
        read_only: None,
        max_length: None,
    });
    let btn = Node::Button(ButtonNode {
        common: common("btn"),
        content: vec![Node::Text(TextNode {
            common: common("btn_lbl"),
            content: lit_text("Open"),
            style_token: "thing.text".into(),
            wrap: false,
            max_lines: None,
            selectable: false,
            axes: vec![],
            features: vec![],
            palette: None,
            ellipsis: None,
            spans: None,
        })],
        on_activate: command("inv_open"),
        enabled: ValBool::Const(ValBoolConst { value: true }),
        active: None,
        tooltip_node: None,
        arg: None,
    });
    let sel = select_node("sel", "pick");
    let scrollable = sized_box(
        "scroll_box",
        120.0,
        60.0,
        Some("thing.surface"),
        Overflow::Scroll,
        None,
        None,
        vec![sized_box("scroll_tall", 100.0, 200.0, Some("thing.accent"), Overflow::Visible, None, None, vec![])],
    );
    let non_scrollable = sized_box(
        "fit_box",
        120.0,
        60.0,
        Some("thing.surface"),
        Overflow::Scroll,
        None,
        None,
        vec![sized_box("fit_small", 60.0, 20.0, Some("thing.accent"), Overflow::Visible, None, None, vec![])],
    );
    let modal = Node::Overlay(OverlayNode {
        common: NodeCommon { visible: modal_visible, ..common("modal") },
        anchor: Anchor::Viewport,
        modal: true,
        dismiss: command("dismiss"),
        children: vec![abs_box("dialog", 40.0, 40.0, 100.0, 60.0, Some("thing.surface"), HitMode::Auto, None, vec![])],
    });
    let root = root_col(vec![ti, btn, sel, scrollable, non_scrollable, modal]);
    let d = doc(
        1,
        root,
        vec![cmd_decl("submit", Some("ti")), cmd_decl("inv_open", None), cmd_decl("pick", Some("sel")), cmd_decl("dismiss", None)],
        vec![
            ShortcutDecl {
                key: ShortcutKey::Char(ShortcutKeyChar { ch: CharKey::try_new("i").unwrap() }),
                modifiers: KeyModifiers { shift: false, ctrl: false, alt: false, meta: false },
                command: "inv_open".into(),
                allow_repeat: false,
            },
            ShortcutDecl {
                key: ShortcutKey::Escape,
                modifiers: KeyModifiers { shift: false, ctrl: false, alt: false, meta: false },
                command: "dismiss".into(),
                allow_repeat: false,
            },
        ],
    );
    let mut host = Host::new(&d, MODES[0]);
    set_flag(&mut host.state, "modal_open", false);
    host.state.put_value(
        Address { provider: PROVIDER.into(), schema: "gamecult.thing3.test.record.v1".into(), key: "row".into() },
        StateValue::Record(vec![("Choice".into(), StateValue::Text("a".into()))]),
    );
    let first = host.frame(vec![]);

    // 1. Unfocused surface with shortcuts: wants_keyboard MUST be false (never locks WASD!).
    assert!(!host.core.host_hints(None).wants_keyboard);
    assert!(!host.core.host_hints(Some((380.0, 380.0))).wants_keyboard);

    // 2. Scrollable Overflow::Scroll -> wants_wheel == true; non-scrollable -> wants_wheel == false.
    let _ = first;
    // Scrollable box is at y = 24 (ti) + 20 (btn) + 24 (sel) = 68..128; fit_box is at y = 128..188.
    assert!(host.core.host_hints(Some((20.0, 80.0))).wants_wheel, "scrollable Overflow::Scroll must set wants_wheel");
    assert!(!host.core.host_hints(Some((20.0, 150.0))).wants_wheel, "non-scrollable Overflow::Scroll must NOT set wants_wheel");

    // 3. Focusing TextInput by pointer sets wants_keyboard == true.
    host.frame(vec![
        InputEvent::PointerDown { at: (20.0, 10.0), button: PointerButton::Primary, modifiers: mods() },
        InputEvent::PointerUp { at: (20.0, 10.0), button: PointerButton::Primary, modifiers: mods() },
    ]);
    assert!(host.core.host_hints(None).wants_keyboard);

    // Clicking empty background blurs TextInput -> wants_keyboard == false again.
    host.frame(vec![
        InputEvent::PointerDown { at: (380.0, 380.0), button: PointerButton::Primary, modifiers: mods() },
        InputEvent::PointerUp { at: (380.0, 380.0), button: PointerButton::Primary, modifiers: mods() },
    ]);
    assert!(!host.core.host_hints(None).wants_keyboard);

    // 4. Opening Select SessionOverlay sets wants_keyboard == true, and hovering dropdown sets wants_wheel == true.
    host.frame(vec![
        InputEvent::PointerDown { at: (20.0, 56.0), button: PointerButton::Primary, modifiers: mods() },
        InputEvent::PointerUp { at: (20.0, 56.0), button: PointerButton::Primary, modifiers: mods() },
    ]);
    assert!(host.core.host_hints(None).wants_keyboard);
    assert!(host.core.host_hints(Some((20.0, 74.0))).wants_wheel, "open SessionOverlay dropdown must set wants_wheel");
    assert!(!host.core.host_hints(Some((380.0, 380.0))).wants_wheel, "outside open SessionOverlay dropdown must NOT set wants_wheel");

    // Escape closes SessionOverlay -> back to wants_keyboard == false.
    host.frame(vec![InputEvent::Key { key: Key::Escape, modifiers: mods(), repeat: false }]);
    assert!(!host.core.host_hints(None).wants_keyboard);

    // 5. Opening modal sets wants_keyboard == true.
    set_flag(&mut host.state, "modal_open", true);
    host.frame(vec![]);
    assert!(host.core.host_hints(None).wants_keyboard);
}

#[test]
fn transparent_rgba_zero_alpha_box_background_does_not_claim_pointer_surface() {
    let transparent_bg = Rgba {
        r: Channel::try_new(0).unwrap(),
        g: Channel::try_new(0).unwrap(),
        b: Channel::try_new(0).unwrap(),
        a: Channel::try_new(0).unwrap(),
    };
    let opaque_bg = Rgba {
        r: Channel::try_new(30).unwrap(),
        g: Channel::try_new(40).unwrap(),
        b: Channel::try_new(50).unwrap(),
        a: Channel::try_new(255).unwrap(),
    };

    let mut transparent_box = abs_box("clear_overlay", 0.0, 0.0, 160.0, 120.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = transparent_box {
        b.paint.background = Some(solid(ColorVal::Rgba(transparent_bg)));
    }

    let mut opaque_box = abs_box("hud_panel", 200.0, 0.0, 120.0, 120.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = opaque_box {
        b.paint.background = Some(solid(ColorVal::Rgba(opaque_bg)));
    }

    let d = doc(1, root_col(vec![transparent_box, opaque_box]), vec![], vec![]);
    let mut host = Host::new(&d, MODES[0]);
    host.frame(vec![]);

    // Over bg(rgba(0,0,0,0)) without handlers/border -> passes clicks through to 3D!
    let clear_hints = host.core.host_hints(Some((40.0, 40.0)));
    assert!(!clear_hints.over_surface, "rgba(0,0,0,0) box must not claim over_surface");
    assert!(!clear_hints.wants_pointer, "rgba(0,0,0,0) box must not claim wants_pointer");

    // Contrast: over opaque bg box -> claims surface.
    let opaque_hints = host.core.host_hints(Some((240.0, 40.0)));
    assert!(opaque_hints.over_surface, "opaque box must claim over_surface");
    assert!(opaque_hints.wants_pointer, "opaque box must claim wants_pointer");
}

#[test]
fn inline_transparent_bg_overrides_opaque_style_class_and_alpha_zero_style_class_passes_through() {
    let transparent_bg = Rgba {
        r: Channel::try_new(0).unwrap(),
        g: Channel::try_new(0).unwrap(),
        b: Channel::try_new(0).unwrap(),
        a: Channel::try_new(0).unwrap(),
    };
    let opaque_bg = Rgba {
        r: Channel::try_new(30).unwrap(),
        g: Channel::try_new(40).unwrap(),
        b: Channel::try_new(50).unwrap(),
        a: Channel::try_new(255).unwrap(),
    };

    let make_class = |name: &str, bg: Rgba| StyleClass {
        name: name.into(),
        base: Some(StyleOverride {
            background: Some(StaticFillPaint::Solid(StaticSolidFill {
                color: ColorRef::Rgba(bg),
            })),
            border: None,
            radii: None,
            shadow: None,
            opacity: None,
            text_color: None,
            path_fill: None,
            path_stroke_paint: None,
            cursor: None,
        }),
        states: None,
    };

    // 1. Opaque StyleClass.base.background overridden by inline bg(rgba(0,0,0,0)) -> passes through!
    let mut overridden_box = abs_box("overridden", 0.0, 0.0, 100.0, 100.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = overridden_box {
        b.common.style_class = Some("opaque_panel".into());
        b.paint.background = Some(solid(ColorVal::Rgba(transparent_bg)));
    }

    // 2. Standalone StyleClass with alpha-0 base.background and no inline bg -> passes through!
    let mut clear_class_box = abs_box("clear_cls", 120.0, 0.0, 100.0, 100.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = clear_class_box {
        b.common.style_class = Some("clear_panel".into());
    }

    // 3. Control: opaque StyleClass.base.background with no inline override -> claims surface!
    let mut opaque_class_box = abs_box("opaque_cls", 240.0, 0.0, 100.0, 100.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = opaque_class_box {
        b.common.style_class = Some("opaque_panel".into());
    }

    let mut d = doc(1, root_col(vec![overridden_box, clear_class_box, opaque_class_box]), vec![], vec![]);
    d.styles = Some(vec![
        make_class("opaque_panel", opaque_bg),
        make_class("clear_panel", transparent_bg),
    ]);
    let mut host = Host::new(&d, MODES[0]);
    host.frame(vec![]);

    let overridden_hints = host.core.host_hints(Some((40.0, 40.0)));
    assert!(!overridden_hints.over_surface, "inline rgba(0,0,0,0) must override opaque StyleClass.base.background");
    assert!(!overridden_hints.wants_pointer);

    let clear_class_hints = host.core.host_hints(Some((160.0, 40.0)));
    assert!(!clear_class_hints.over_surface, "alpha-0 StyleClass.base.background must not claim over_surface");
    assert!(!clear_class_hints.wants_pointer);

    let opaque_class_hints = host.core.host_hints(Some((280.0, 40.0)));
    assert!(opaque_class_hints.over_surface, "opaque StyleClass.base.background must claim over_surface");
    assert!(opaque_class_hints.wants_pointer);
}

fn rgba_const(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    Rgba {
        r: Channel::try_new(r).unwrap(),
        g: Channel::try_new(g).unwrap(),
        b: Channel::try_new(b).unwrap(),
        a: Channel::try_new(a).unwrap(),
    }
}

fn color_bind(key: &str, member: &str, transform: Option<ValueTransform>) -> ColorVal {
    ColorVal::Bind(Bind {
        source: StateSource::Record(StateRef {
            provider: Some(PROVIDER.into()),
            schema: "gamecult.thing3.test.color.v1".into(),
            key: key.into(),
        }),
        member: path(&[member]),
        format: None,
        transform,
    })
}

fn put_color_rec(state: &mut MemState, key: &str, members: Vec<(&str, StateValue)>) {
    state.put_value(
        Address {
            provider: PROVIDER.into(),
            schema: "gamecult.thing3.test.color.v1".into(),
            key: key.into(),
        },
        StateValue::Record(members.into_iter().map(|(k, v)| (k.to_string(), v)).collect()),
    );
}

fn linear_grad_paint(stops: Vec<(f64, ColorVal)>) -> FillPaint {
    FillPaint::Gradient(Gradient {
        gradient_kind: GradientKind::Linear(LinearGradient {
            start_x: fin(0.0),
            start_y: fin(0.0),
            end_x: fin(1.0),
            end_y: fin(0.0),
            units: None,
        }),
        stops: stops
            .into_iter()
            .map(|(offset, color)| GradientStop { offset: fin(offset), color })
            .collect(),
    })
}

fn radial_grad_paint(stops: Vec<(f64, ColorVal)>) -> FillPaint {
    FillPaint::Gradient(Gradient {
        gradient_kind: GradientKind::Radial(RadialGradient {
            cx: fin(0.5),
            cy: fin(0.5),
            radius: non_neg(0.5),
            units: None,
        }),
        stops: stops
            .into_iter()
            .map(|(offset, color)| GradientStop { offset: fin(offset), color })
            .collect(),
    })
}

fn static_linear_grad_paint(stops: Vec<(f64, ColorRef)>) -> StaticFillPaint {
    StaticFillPaint::Gradient(StaticGradient {
        gradient_kind: GradientKind::Linear(LinearGradient {
            start_x: fin(0.0),
            start_y: fin(0.0),
            end_x: fin(1.0),
            end_y: fin(0.0),
            units: None,
        }),
        stops: stops
            .into_iter()
            .map(|(offset, color)| StaticGradientStop { offset: fin(offset), color })
            .collect(),
    })
}

fn assert_passthrough_and_drag(host: &mut Host, drag_src: (f32, f32), pt: (f32, f32), label: &str) {
    let hints = host.core.host_hints(Some(pt));
    assert!(!hints.over_surface, "{label}: expected over_surface == false");
    assert!(!hints.wants_pointer, "{label}: expected wants_pointer == false");
    assert!(!hints.drag_over_surface, "{label}: expected drag_over_surface == false when idle");

    host.frame(vec![
        InputEvent::PointerDown { at: drag_src, button: PointerButton::Primary, modifiers: mods() },
        InputEvent::PointerMove { at: (drag_src.0 + 12.0, drag_src.1), buttons: 1, modifiers: mods() },
        InputEvent::PointerMove { at: pt, buttons: 1, modifiers: mods() },
    ]);
    let drag_hints = host.core.host_hints(Some(pt));
    assert!(drag_hints.dragging, "{label}: expected active drag");
    assert!(!drag_hints.over_surface, "{label}: expected over_surface == false during drag");
    assert!(!drag_hints.drag_over_surface, "{label}: expected drag_over_surface == false during drag");
    host.frame(vec![InputEvent::PointerCancel]);
}

fn assert_claims_and_drag(host: &mut Host, drag_src: (f32, f32), pt: (f32, f32), label: &str) {
    let hints = host.core.host_hints(Some(pt));
    assert!(hints.over_surface, "{label}: expected over_surface == true");
    assert!(hints.wants_pointer, "{label}: expected wants_pointer == true");

    host.frame(vec![
        InputEvent::PointerDown { at: drag_src, button: PointerButton::Primary, modifiers: mods() },
        InputEvent::PointerMove { at: (drag_src.0 + 12.0, drag_src.1), buttons: 1, modifiers: mods() },
        InputEvent::PointerMove { at: pt, buttons: 1, modifiers: mods() },
    ]);
    let drag_hints = host.core.host_hints(Some(pt));
    assert!(drag_hints.dragging, "{label}: expected active drag");
    assert!(drag_hints.over_surface, "{label}: expected over_surface == true during drag");
    assert!(drag_hints.drag_over_surface, "{label}: expected drag_over_surface == true during drag");
    host.frame(vec![InputEvent::PointerCancel]);
}

#[test]
fn alpha_zero_tokens_binds_gradients_and_borders_pass_clicks_and_drags_through() {
    let clear = rgba_const(0, 0, 0, 0);
    let opaque = rgba_const(30, 40, 50, 255);

    let mut drag_src = abs_box("drag_src", 0.0, 0.0, 40.0, 40.0, Some("thing.surface"), HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = drag_src {
        b.common.drag = Some(DragConfig {
            payload: lit_text("item-1"),
            hide_off_surface: false,
            threshold_px: non_neg(4.0),
            on_drop: command("drop_cmd"),
            ghost_opacity: None,
            on_drag_start: None,
            on_cancel: None,
        });
    }

    // Row 1 (y = 50): Tokens & StyleClass tokens
    // - clear_tok: ThemeToken resolving to a == 0
    // - clear_cls_tok: StyleClass StaticFillPaint::Solid(ColorRef::Token("clear.tok"))
    // - unknown_tok: ThemeToken not in theme -> fallback magenta #ff00ffff (claims surface!)
    // - opaque_tok: ThemeToken resolving to a == 255 (claims surface!)
    let clear_tok = abs_box("clear_tok", 0.0, 50.0, 50.0, 40.0, Some("clear.tok"), HitMode::Auto, None, vec![]);
    let mut clear_cls_tok = abs_box("clear_cls_tok", 60.0, 50.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = clear_cls_tok {
        b.common.style_class = Some("cls_clear_tok".into());
    }
    let unknown_tok = abs_box("unknown_tok", 120.0, 50.0, 50.0, 40.0, Some("missing.tok"), HitMode::Auto, None, vec![]);
    let opaque_tok = abs_box("opaque_tok", 180.0, 50.0, 50.0, 40.0, Some("opaque.tok"), HitMode::Auto, None, vec![]);

    // Row 2 (y = 100): ColorVal::Bind (raw #00000000, Absent, transparent ThresholdColor, opaque Bind)
    let mut bind_clear = abs_box("bind_clear", 0.0, 100.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = bind_clear {
        b.paint.background = Some(solid(color_bind("c1", "Hex", None)));
    }
    let mut bind_absent = abs_box("bind_absent", 60.0, 100.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = bind_absent {
        b.paint.background = Some(solid(color_bind("missing_key", "Hex", None)));
    }
    let mut bind_thresh = abs_box("bind_thresh", 120.0, 100.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = bind_thresh {
        b.paint.background = Some(solid(color_bind(
            "c1",
            "Val",
            Some(ValueTransform::ThresholdColor(ThresholdColor {
                default_color: clear,
                stops: vec![
                    ColorStop { min: fin(10.0), color: clear },
                    ColorStop { min: fin(50.0), color: opaque },
                ],
            })),
        )));
    }
    let mut bind_opaque = abs_box("bind_opaque", 180.0, 100.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = bind_opaque {
        b.paint.background = Some(solid(color_bind("c1", "OpaqueHex", None)));
    }

    // Row 3 (y = 150): Gradients (all-alpha-0 linear, all-alpha-0 radial, all-alpha-0 static class, mixed gradient)
    let mut grad_linear_clear = abs_box("grad_lin_clear", 0.0, 150.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = grad_linear_clear {
        b.paint.background = Some(linear_grad_paint(vec![
            (0.0, ColorVal::Rgba(clear)),
            (0.5, ColorVal::Token(ThemeToken { name: "clear.tok".into() })),
            (1.0, color_bind("c1", "Hex", None)),
        ]));
    }
    let mut grad_radial_clear = abs_box("grad_rad_clear", 60.0, 150.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = grad_radial_clear {
        b.paint.background = Some(radial_grad_paint(vec![
            (0.0, ColorVal::Rgba(clear)),
            (1.0, ColorVal::Token(ThemeToken { name: "clear.tok".into() })),
        ]));
    }
    let mut grad_cls_clear = abs_box("grad_cls_clear", 120.0, 150.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = grad_cls_clear {
        b.common.style_class = Some("cls_clear_grad".into());
    }
    let mut grad_mixed = abs_box("grad_mixed", 180.0, 150.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = grad_mixed {
        b.paint.background = Some(linear_grad_paint(vec![
            (0.0, ColorVal::Rgba(clear)),
            (1.0, ColorVal::Rgba(opaque)),
        ]));
    }

    // Row 4 (y = 200): Borders (alpha-0 inline border, width=0 inline border, alpha-0 class border,
    // inline alpha-0 border overriding opaque class border, opaque border)
    let mut border_clear = abs_box("border_clear", 0.0, 200.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = border_clear {
        b.paint.border = Some(Border {
            fill: FillPaint::Solid(SolidFill { color: ColorVal::Rgba(clear) }),
            width: ValFiniteF64::Const(ValFiniteF64Const { value: fin(2.0) }),
        });
    }
    let mut border_zero_w = abs_box("border_zero_w", 60.0, 200.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = border_zero_w {
        b.paint.border = Some(Border {
            fill: FillPaint::Solid(SolidFill { color: ColorVal::Rgba(opaque) }),
            width: ValFiniteF64::Const(ValFiniteF64Const { value: fin(0.0) }),
        });
    }
    let mut border_cls_clear = abs_box("border_cls_clear", 120.0, 200.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = border_cls_clear {
        b.common.style_class = Some("cls_clear_border".into());
    }
    let mut border_override_clear = abs_box("border_override_clear", 180.0, 200.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = border_override_clear {
        b.common.style_class = Some("cls_opaque_border".into());
        b.paint.border = Some(Border {
            fill: FillPaint::Solid(SolidFill { color: ColorVal::Token(ThemeToken { name: "clear.tok".into() }) }),
            width: ValFiniteF64::Const(ValFiniteF64Const { value: fin(2.0) }),
        });
    }
    let mut border_opaque = abs_box("border_opaque", 240.0, 200.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = border_opaque {
        b.paint.border = Some(Border {
            fill: FillPaint::Solid(SolidFill { color: ColorVal::Rgba(opaque) }),
            width: ValFiniteF64::Const(ValFiniteF64Const { value: fin(2.0) }),
        });
    }

    let make_cls = |name: &str, background: Option<StaticFillPaint>, border: Option<StaticBorder>| StyleClass {
        name: name.into(),
        base: Some(StyleOverride {
            background,
            border,
            radii: None,
            shadow: None,
            opacity: None,
            text_color: None,
            path_fill: None,
            path_stroke_paint: None,
            cursor: None,
        }),
        states: None,
    };

    let mut d = doc(
        1,
        root_col(vec![
            drag_src,
            clear_tok,
            clear_cls_tok,
            unknown_tok,
            opaque_tok,
            bind_clear,
            bind_absent,
            bind_thresh,
            bind_opaque,
            grad_linear_clear,
            grad_radial_clear,
            grad_cls_clear,
            grad_mixed,
            border_clear,
            border_zero_w,
            border_cls_clear,
            border_override_clear,
            border_opaque,
        ]),
        vec![CommandDecl {
            id: "drop_cmd".into(),
            payload_schema: DragEventPayload::SCHEMA_NAME.into(),
            captures: vec![],
            confirm: None,
        }],
        vec![],
    );
    d.styles = Some(vec![
        make_cls(
            "cls_clear_tok",
            Some(StaticFillPaint::Solid(StaticSolidFill {
                color: ColorRef::Token(ThemeToken { name: "clear.tok".into() }),
            })),
            None,
        ),
        make_cls(
            "cls_clear_grad",
            Some(static_linear_grad_paint(vec![
                (0.0, ColorRef::Rgba(clear)),
                (1.0, ColorRef::Token(ThemeToken { name: "clear.tok".into() })),
            ])),
            None,
        ),
        make_cls(
            "cls_clear_border",
            None,
            Some(StaticBorder {
                fill: StaticFillPaint::Solid(StaticSolidFill {
                    color: ColorRef::Token(ThemeToken { name: "clear.tok".into() }),
                }),
                width: non_neg(2.0),
            }),
        ),
        make_cls(
            "cls_opaque_border",
            None,
            Some(StaticBorder {
                fill: StaticFillPaint::Solid(StaticSolidFill {
                    color: ColorRef::Rgba(opaque),
                }),
                width: non_neg(2.0),
            }),
        ),
    ]);

    let mut host = Host::new(&d, MODES[0]);
    let mut theme = thing_core::theme::Theme::std();
    theme.colors.insert("clear.tok".into(), clear);
    theme.colors.insert("opaque.tok".into(), opaque);
    host.core.set_theme(theme);
    put_color_rec(
        &mut host.state,
        "c1",
        vec![
            ("Hex", StateValue::Text("#00000000".into())),
            ("OpaqueHex", StateValue::Text("#112233ff".into())),
            ("Val", StateValue::Float(20.0)),
        ],
    );
    host.frame(vec![]);

    let drag_pt = (15.0, 15.0);
    // Row 1: tokens
    assert_passthrough_and_drag(&mut host, drag_pt, (25.0, 70.0), "ThemeToken a==0");
    assert_passthrough_and_drag(&mut host, drag_pt, (85.0, 70.0), "StyleClass ThemeToken a==0");
    assert_claims_and_drag(&mut host, drag_pt, (145.0, 70.0), "unknown ThemeToken fallback");
    assert_claims_and_drag(&mut host, drag_pt, (205.0, 70.0), "opaque ThemeToken");

    // Row 2: binds
    assert_passthrough_and_drag(&mut host, drag_pt, (25.0, 120.0), "ColorVal::Bind #00000000");
    assert_passthrough_and_drag(&mut host, drag_pt, (85.0, 120.0), "ColorVal::Bind Absent");
    assert_passthrough_and_drag(&mut host, drag_pt, (145.0, 120.0), "ThresholdColor transparent stop");
    assert_claims_and_drag(&mut host, drag_pt, (205.0, 120.0), "ColorVal::Bind opaque");

    // Flip ThresholdColor input to >= 50.0 -> becomes opaque -> claims surface!
    put_color_rec(
        &mut host.state,
        "c1",
        vec![
            ("Hex", StateValue::Text("#00000000".into())),
            ("OpaqueHex", StateValue::Text("#112233ff".into())),
            ("Val", StateValue::Float(75.0)),
        ],
    );
    host.frame(vec![]);
    assert_claims_and_drag(&mut host, drag_pt, (145.0, 120.0), "ThresholdColor opaque stop");

    // Row 3: gradients
    assert_passthrough_and_drag(&mut host, drag_pt, (25.0, 170.0), "all-alpha-0 linear gradient");
    assert_passthrough_and_drag(&mut host, drag_pt, (85.0, 170.0), "all-alpha-0 radial gradient");
    assert_passthrough_and_drag(&mut host, drag_pt, (145.0, 170.0), "all-alpha-0 StyleClass gradient");
    assert_claims_and_drag(&mut host, drag_pt, (205.0, 170.0), "mixed gradient with opaque stop");

    // Row 4: borders
    assert_passthrough_and_drag(&mut host, drag_pt, (25.0, 220.0), "alpha-0 inline border");
    assert_passthrough_and_drag(&mut host, drag_pt, (85.0, 220.0), "width-0 inline border");
    assert_passthrough_and_drag(&mut host, drag_pt, (145.0, 220.0), "alpha-0 StyleClass border");
    assert_passthrough_and_drag(&mut host, drag_pt, (205.0, 220.0), "inline alpha-0 border overriding opaque StyleClass border");
    assert_claims_and_drag(&mut host, drag_pt, (265.0, 220.0), "opaque border");
}

#[test]
fn invalid_gradients_bound_error_border_width_zero_fallback_and_static_unknown_gradient_token() {
    let clear = rgba_const(0, 0, 0, 0);
    let opaque = rgba_const(30, 40, 50, 255);

    let mut drag_src = abs_box("drag_src", 0.0, 0.0, 40.0, 40.0, Some("thing.surface"), HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = drag_src {
        b.common.drag = Some(DragConfig {
            payload: lit_text("item-1"),
            hide_off_surface: false,
            threshold_px: non_neg(4.0),
            on_drop: command("drop_cmd"),
            ghost_opacity: None,
            on_drag_start: None,
            on_cancel: None,
        });
    }

    // 1. Non-monotonic gradient stops [0.8, 0.2] (even with opaque stop colors) -> render skips, must pass through!
    let mut non_mono_bg = abs_box("non_mono_bg", 0.0, 50.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = non_mono_bg {
        b.paint.background = Some(linear_grad_paint(vec![
            (0.8, ColorVal::Rgba(opaque)),
            (0.2, ColorVal::Rgba(opaque)),
        ]));
    }

    // 2. Non-monotonic gradient stops on border -> render skips, must pass through!
    let mut non_mono_border = abs_box("non_mono_border", 60.0, 50.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = non_mono_border {
        b.paint.border = Some(Border {
            fill: linear_grad_paint(vec![
                (0.8, ColorVal::Rgba(opaque)),
                (0.2, ColorVal::Rgba(opaque)),
            ]),
            width: ValFiniteF64::Const(ValFiniteF64Const { value: fin(2.0) }),
        });
    }

    // 3. Zero-radius radial gradient -> render skips, must pass through!
    let mut zero_rad_bg = abs_box("zero_rad_bg", 120.0, 50.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = zero_rad_bg {
        b.paint.background = Some(FillPaint::Gradient(Gradient {
            gradient_kind: GradientKind::Radial(RadialGradient {
                cx: fin(0.5),
                cy: fin(0.5),
                radius: non_neg(0.0),
                units: None,
            }),
            stops: vec![GradientStop { offset: fin(0.0), color: ColorVal::Rgba(opaque) }],
        }));
    }

    // 4. ColorVal::Bind yielding Bound::Error (type mismatch: Bool instead of color) -> renders fallback #ff00ffff -> claims surface!
    let mut bind_err_bg = abs_box("bind_err_bg", 0.0, 100.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = bind_err_bg {
        b.paint.background = Some(solid(color_bind("c_err", "NotAColor", None)));
    }

    // 5. Inline border with width == 0 falling back to opaque StyleClass.base.border -> render draws class border -> claims surface!
    let mut border_zero_fallback = abs_box("border_zero_fallback", 60.0, 100.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = border_zero_fallback {
        b.common.style_class = Some("cls_opaque_border".into());
        b.paint.border = Some(Border {
            fill: FillPaint::Solid(SolidFill { color: ColorVal::Rgba(clear) }),
            width: ValFiniteF64::Const(ValFiniteF64Const { value: fin(0.0) }),
        });
    }

    // 6. StaticFillPaint::Gradient with an unknown token -> renders fallback #ff00ffff -> claims surface!
    let mut static_grad_unknown = abs_box("static_grad_unknown", 120.0, 100.0, 50.0, 40.0, None, HitMode::Auto, None, vec![]);
    if let Node::Box(ref mut b) = static_grad_unknown {
        b.common.style_class = Some("cls_unknown_grad".into());
    }

    let make_cls = |name: &str, background: Option<StaticFillPaint>, border: Option<StaticBorder>| StyleClass {
        name: name.into(),
        base: Some(StyleOverride {
            background,
            border,
            radii: None,
            shadow: None,
            opacity: None,
            text_color: None,
            path_fill: None,
            path_stroke_paint: None,
            cursor: None,
        }),
        states: None,
    };

    let mut d = doc(
        1,
        root_col(vec![
            drag_src,
            non_mono_bg,
            non_mono_border,
            zero_rad_bg,
            bind_err_bg,
            border_zero_fallback,
            static_grad_unknown,
        ]),
        vec![CommandDecl {
            id: "drop_cmd".into(),
            payload_schema: DragEventPayload::SCHEMA_NAME.into(),
            captures: vec![],
            confirm: None,
        }],
        vec![],
    );
    d.styles = Some(vec![
        make_cls(
            "cls_opaque_border",
            None,
            Some(StaticBorder {
                fill: StaticFillPaint::Solid(StaticSolidFill { color: ColorRef::Rgba(opaque) }),
                width: non_neg(2.0),
            }),
        ),
        make_cls(
            "cls_unknown_grad",
            Some(static_linear_grad_paint(vec![
                (0.0, ColorRef::Rgba(clear)),
                (1.0, ColorRef::Token(ThemeToken { name: "missing.grad.tok".into() })),
            ])),
            None,
        ),
    ]);

    let mut host = Host::new(&d, MODES[0]);
    put_color_rec(&mut host.state, "c_err", vec![("NotAColor", StateValue::Bool(true))]);
    let out = host.frame(vec![]);
    assert!(out.ir.ops.iter().all(|op| !matches!(op, RenderOp::FillRect { rect, .. } if (rect.y - 50.0).abs() < 1.0)));

    let drag_pt = (15.0, 15.0);
    assert_passthrough_and_drag(&mut host, drag_pt, (25.0, 70.0), "non-monotonic gradient bg [0.8, 0.2]");
    assert_passthrough_and_drag(&mut host, drag_pt, (85.0, 70.0), "non-monotonic gradient border [0.8, 0.2]");
    assert_passthrough_and_drag(&mut host, drag_pt, (145.0, 70.0), "zero-radius radial gradient bg");

    assert_claims_and_drag(&mut host, drag_pt, (25.0, 120.0), "ColorVal::Bind Bound::Error fallback");
    assert_claims_and_drag(&mut host, drag_pt, (85.0, 120.0), "inline border width==0 falls back to opaque class_base.border");
    assert_claims_and_drag(&mut host, drag_pt, (145.0, 120.0), "StaticFillPaint::Gradient with unknown token");
}

