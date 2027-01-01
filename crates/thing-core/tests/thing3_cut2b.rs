//! Behavioral tests for Thing 3 Phase 1 — Cut 2b:
//! - 0ms `:hover` / `:active` / `:focus` / `:disabled` / `:drag_over` visual state machine
//! - Zero outbound invocations & zero Taffy relayouts on visual state transitions
//! - `InteractionStyles` & `StyleOverride` precedence, field merge, `text_color` inheritance, opacity composition
//! - 12-variant `CursorIcon` -> `HostHints.cursor_shape` & `nearest_cursor` precedence
//! - Native 450ms `tooltip` overlay (zero spin, clock guard, zero `Placed`, outside clips, placement, dismissal)
//! - Soul Cut 2a Medium cleanups (non-finite `Val::Bind` rejection, `ColorVal::Bind` `Absent` -> transparent)

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use thing_contract::*;
use thing_core::bind::Binder;
use thing_core::diagnostic::Code;
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton};
use thing_core::layout::{Constraint, Leaf, Measure, TextLayout, TextRequest};
use thing_core::port::{Address, Ledger, StateValue};
use thing_core::render::{FillPaint, RenderOp, validate};
use thing_core::resolve::{Limits, resolve};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, CursorShape, FrameInput, Ports, TOOLTIP_DELAY_MS};
use thing_testkit::build::*;
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;

const PROVIDER: &str = "provider.cut2b";
const SCHEMA: &str = "gamecult.thing3.test.cut2b.v1";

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

fn decl(id: &str, schema: &str) -> CommandDecl {
    CommandDecl { id: id.into(), payload_schema: schema.into(), captures: vec![], confirm: None }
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

fn c_rgba(r: u8, g: u8, b: u8, a: u8) -> ColorRef {
    ColorRef::Rgba(rgba_u8(r, g, b, a))
}

fn static_solid(r: u8, g: u8, b: u8, a: u8) -> StaticFillPaint {
    StaticFillPaint::Solid(StaticSolidFill { color: c_rgba(r, g, b, a) })
}

fn static_border(r: u8, g: u8, b: u8, a: u8, w: f64) -> StaticBorder {
    StaticBorder { fill: static_solid(r, g, b, a), width: non_neg(w) }
}

fn static_radii(r: f64) -> StaticCornerRadii {
    let n = non_neg(r);
    StaticCornerRadii { tl: n, tr: n, br: n, bl: n }
}

fn empty_override() -> StyleOverride {
    StyleOverride {
        background: None,
        border: None,
        radii: None,
        shadow: None,
        opacity: None,
        text_color: None,
        path_fill: None,
        path_stroke_paint: None,
        cursor: None,
    }
}

fn empty_states() -> InteractionStyles {
    InteractionStyles {
        hover: None,
        active: None,
        focus: None,
        disabled: None,
        drag_over: None,
        dragging: None,
        selected: None,
    }
}

struct SpyMeasure {
    inner: FixedMeasure,
    measure_calls: Arc<AtomicUsize>,
}

impl Measure for SpyMeasure {
    fn set_theme(&mut self, theme: &Theme) {
        self.inner.set_theme(theme);
    }

    fn measure(&mut self, leaf: &Leaf, constraint: Constraint) -> (f32, f32) {
        self.measure_calls.fetch_add(1, Ordering::Relaxed);
        self.inner.measure(leaf, constraint)
    }

    fn text(&mut self, request: &TextRequest, width: f32) -> TextLayout {
        self.inner.text(request, width)
    }
}

fn frame_at(now: i64, events: Vec<InputEvent>) -> FrameInput {
    FrameInput { now: Timestamp(now), viewport: (800.0, 600.0), scale: 1.0, events }
}

fn setup_core(document: &SurfaceDocument, state: &mut MemState) -> (Core, SeqIds, Arc<AtomicUsize>) {
    state.put(&document.provider_id, document);
    let measure_calls = Arc::new(AtomicUsize::new(0));
    let spy = SpyMeasure { inner: FixedMeasure::pixels(), measure_calls: measure_calls.clone() };
    let mut core = Core::new(Config::new("renderer.test"), Box::new(spy));
    core.show(document.provider_id.clone(), document.record_key());
    let ids = SeqIds::new();
    (core, ids, measure_calls)
}

#[test]
fn zero_outbound_commands_and_zero_relayouts_for_hover_active_drag_over_cursor_and_tooltip() {
    let mut btn_common = common("card");
    btn_common.hit_mode = HitMode::DropTarget;
    btn_common.cursor = CursorIcon::Grab;
    btn_common.tooltip = Some(lit_text("Card tip"));
    btn_common.states = Some(InteractionStyles {
        hover: Some(StyleOverride { background: Some(static_solid(10, 200, 10, 255)), cursor: Some(CursorIcon::Crosshair), ..empty_override() }),
        active: Some(StyleOverride { background: Some(static_solid(200, 10, 10, 255)), cursor: Some(CursorIcon::Grabbing), ..empty_override() }),
        drag_over: Some(StyleOverride { background: Some(static_solid(10, 10, 200, 255)), ..empty_override() }),
        ..empty_states()
    });

    // Auto-sized text child ensures Taffy calls Measure::measure if layout ever runs!
    let card = Node::Box(BoxNode {
        common: btn_common,
        style: sized_style(160.0, 60.0),
        paint: Paint { background: Some(solid(ColorVal::Rgba(rgba_u8(50, 50, 50, 255)))), border: None, radii: radii(0.0), shadow: None },
        role: Role::Group,
        children: vec![text("lbl", "Hover me")],
        on_pointer: Some(command("ptr")),
        on_wheel: None,
        tooltip_node: None,
    });
    let document = doc(
        "zero-relayout",
        Node::Box(BoxNode { common: common("root"), style: sized_style(400.0, 200.0), paint: plain_paint(), role: Role::Group, children: vec![card], on_pointer: None, on_wheel: None, tooltip_node: None }),
        vec![decl("ptr", PointerEventPayload::SCHEMA_NAME)],
    );
    let mut state = MemState::new();
    let (mut core, mut ids, measure_calls) = setup_core(&document, &mut state);

    // Frame 1: initial layout runs once.
    let f1 = core.frame(frame_at(100, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(f1.outbound.is_empty());
    assert_eq!(core.layout_count(), 1);
    let initial_measures = measure_calls.load(Ordering::Relaxed);
    assert!(initial_measures >= 1, "initial layout must measure text child");

    // Frame 2: :hover via PointerMove -> 0 outbound, 0 relayouts, 0 Measure::measure calls!
    let f2 = core.frame(
        frame_at(110, vec![InputEvent::PointerMove { at: (40.0, 20.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f2.outbound.is_empty());
    assert_eq!(core.layout_count(), 1);
    assert_eq!(measure_calls.load(Ordering::Relaxed), initial_measures);
    assert!(f2.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == rgba_u8(10, 200, 10, 255))));
    assert_eq!(core.host_hints(None).cursor_shape, CursorShape::Crosshair);

    // Frame 3: uncaptured :drag_over via PointerMove { buttons: 1 } -> 0 outbound, 0 relayouts!
    let f3 = core.frame(
        frame_at(120, vec![InputEvent::PointerMove { at: (45.0, 20.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f3.outbound.is_empty());
    assert_eq!(core.layout_count(), 1);
    assert_eq!(measure_calls.load(Ordering::Relaxed), initial_measures);
    assert!(f3.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == rgba_u8(10, 10, 200, 255))));

    // Frame 4: tooltip wake at t = 110 + 450 = 560 -> 0 outbound, 0 relayouts!
    let f4 = core.frame(
        frame_at(560, vec![]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f4.outbound.is_empty());
    assert_eq!(core.layout_count(), 1);
    assert_eq!(f4.next_wake, None);
    let tip_bg = Theme::std().color("thing.tooltip.bg").unwrap();
    assert!(f4.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == tip_bg)));

    // Frame 5: CursorLeft clears hover/drag_over/tooltip -> 0 outbound, 0 relayouts!
    let f5 = core.frame(
        frame_at(570, vec![InputEvent::CursorLeft]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f5.outbound.is_empty());
    assert_eq!(core.layout_count(), 1);
    assert!(f5.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == rgba_u8(50, 50, 50, 255))));

    // Test Button :active with 0 relayouts and 0 outbound on PointerDown (before PointerUp)!
    let mut active_btn_common = common("btn");
    active_btn_common.states = Some(InteractionStyles {
        hover: Some(StyleOverride { background: Some(static_solid(1, 2, 3, 255)), ..empty_override() }),
        active: Some(StyleOverride { background: Some(static_solid(9, 8, 7, 255)), ..empty_override() }),
        ..empty_states()
    });
    let btn_doc = doc(
        "btn-active",
        Node::Box(BoxNode {
            common: common("root"),
            style: sized_style(400.0, 200.0),
            paint: plain_paint(),
            role: Role::Group,
            children: vec![Node::Button(ButtonNode {
                common: active_btn_common,
                content: vec![text("btn-lbl", "Go")],
                on_activate: command("go"),
                enabled: lit_bool(true),
                active: None,
                tooltip_node: None,
                arg: None,
            })],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        }),
        vec![decl("go", EMPTY_PAYLOAD_SCHEMA)],
    );
    let (mut bcore, mut bids, _) = setup_core(&btn_doc, &mut state);
    bcore.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut bids });
    assert_eq!(bcore.layout_count(), 1);
    let pressed = bcore.frame(
        frame_at(2, vec![
            InputEvent::PointerMove { at: (10.0, 10.0), buttons: 0, modifiers: Modifiers::default() },
            InputEvent::PointerDown { at: (10.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut bids },
    );
    assert!(pressed.outbound.is_empty());
    assert_eq!(bcore.layout_count(), 1);
    assert!(pressed.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == rgba_u8(9, 8, 7, 255))));
}

#[test]
fn interaction_styles_precedence_ladder_and_field_merge_and_opacity_composition() {
    // base < :focus < :hover < :active < :drag_over < :disabled
    let mut target_common = common("target");
    target_common.hit_mode = HitMode::DropTarget;
    target_common.opacity = lit_opacity(0.5);
    target_common.states = Some(InteractionStyles {
        focus: Some(StyleOverride {
            border: Some(static_border(255, 255, 0, 255, 3.0)),
            ..empty_override()
        }),
        hover: Some(StyleOverride {
            background: Some(static_solid(0, 200, 0, 255)),
            ..empty_override()
        }),
        active: Some(StyleOverride {
            background: Some(static_solid(200, 0, 0, 255)),
            radii: Some(static_radii(8.0)),
            ..empty_override()
        }),
        drag_over: Some(StyleOverride {
            background: Some(static_solid(0, 200, 200, 255)),
            ..empty_override()
        }),
        disabled: Some(StyleOverride {
            background: Some(static_solid(80, 80, 80, 255)),
            opacity: Some(Opacity::try_new(0.25).unwrap()),
            ..empty_override()
        }),
        dragging: None,
        selected: None,
    });

    let btn = Node::Button(ButtonNode {
        common: target_common,
        content: vec![text("lbl", "Btn")],
        on_activate: command("fire"),
        enabled: ValBool::Bind(bind_member("ctrl", "Enabled")),
        active: None,
        tooltip_node: None,
        arg: None,
    });
    let parent = Node::Box(BoxNode {
        common: NodeCommon { opacity: lit_opacity(0.5), ..common("parent") },
        style: sized_style(200.0, 100.0),
        paint: plain_paint(),
        role: Role::Group,
        children: vec![btn],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let document = doc(
        "precedence",
        Node::Box(BoxNode { common: common("root"), style: sized_style(400.0, 200.0), paint: plain_paint(), role: Role::Group, children: vec![parent], on_pointer: None, on_wheel: None, tooltip_node: None }),
        vec![decl("fire", EMPTY_PAYLOAD_SCHEMA)],
    );
    let mut state = MemState::new();
    state.put_value(addr("ctrl"), StateValue::Record(vec![("Enabled".into(), StateValue::Bool(true))]));
    let (mut core, mut ids, _) = setup_core(&document, &mut state);

    // 1. Base
    let f_base = core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(validate(&f_base.ir), Ok(()));
    let alphas_base: Vec<f32> = f_base.ir.ops.iter().filter_map(|op| match op { RenderOp::OpacityPush { alpha } => Some(*alpha), _ => None }).collect();
    assert_eq!(alphas_base, vec![0.5, 0.5]);

    // 2. Focus via Tab -> :focus border (3.0px yellow), base fill preserved!
    let f_focus = core.frame(
        frame_at(2, vec![InputEvent::Key { key: Key::Tab, modifiers: Modifiers::default(), repeat: false }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f_focus.ir.ops.iter().any(|op| matches!(op, RenderOp::StrokeRect { width, fill: FillPaint::Solid(c), .. } if *width == 3.0 && *c == rgba_u8(255, 255, 0, 255))));
    assert!(f_focus.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == Theme::std().color("thing.control.fill").unwrap())));

    // 3. Hover while Focused -> :hover background (green) + :focus border (3.0px yellow)!
    let f_hover = core.frame(
        frame_at(3, vec![InputEvent::PointerMove { at: (10.0, 10.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f_hover.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == rgba_u8(0, 200, 0, 255))));
    assert!(f_hover.ir.ops.iter().any(|op| matches!(op, RenderOp::StrokeRect { width, fill: FillPaint::Solid(c), .. } if *width == 3.0 && *c == rgba_u8(255, 255, 0, 255))));

    // 4. Active while Focused + Hovered -> :active background (red) + :active radii (8.0) + :focus border!
    let f_active = core.frame(
        frame_at(4, vec![InputEvent::PointerDown { at: (10.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f_active.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { radii, fill: FillPaint::Solid(c), .. } if *radii == thing_core::render::CornerRadii::uniform(8.0) && *c == rgba_u8(200, 0, 0, 255))));
    assert!(f_active.ir.ops.iter().any(|op| matches!(op, RenderOp::StrokeRect { width, fill: FillPaint::Solid(c), .. } if *width == 3.0 && *c == rgba_u8(255, 255, 0, 255))));

    // Release button cleanly, then test :drag_over beating :hover + :focus, and :disabled beating :drag_over!
    core.frame(
        frame_at(5, vec![InputEvent::PointerUp { at: (10.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    // Complete command result so button isn't busy, or wait — PointerUp activated "fire"! Let's verify :disabled via busy!
    // Right after PointerUp, "fire" is in-flight -> Commands::busy == true -> :disabled wins!!
    let f_busy_disabled = core.frame(
        frame_at(6, vec![InputEvent::PointerMove { at: (12.0, 10.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f_busy_disabled.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == rgba_u8(80, 80, 80, 255))));
    let alphas_dis: Vec<f32> = f_busy_disabled.ir.ops.iter().filter_map(|op| match op { RenderOp::OpacityPush { alpha } => Some(*alpha), _ => None }).collect();
    assert_eq!(alphas_dis, vec![0.5, 0.25]);

    // Also test :drag_over beating :active on an on_pointer Box (Press::Pointer allows :drag_over!).
    let mut ptr_box_common = common("ptr-box");
    ptr_box_common.hit_mode = HitMode::DropTarget;
    ptr_box_common.states = Some(InteractionStyles {
        hover: Some(StyleOverride { background: Some(static_solid(0, 200, 0, 255)), ..empty_override() }),
        active: Some(StyleOverride { background: Some(static_solid(200, 0, 0, 255)), radii: Some(static_radii(10.0)), ..empty_override() }),
        drag_over: Some(StyleOverride { background: Some(static_solid(0, 200, 200, 255)), ..empty_override() }),
        disabled: Some(StyleOverride { background: Some(static_solid(80, 80, 80, 255)), opacity: Some(Opacity::try_new(0.0).unwrap()), ..empty_override() }),
        ..empty_states()
    });
    let ptr_doc = doc(
        "ptr-prec",
        Node::Box(BoxNode {
            common: common("root"),
            style: sized_style(400.0, 200.0),
            paint: plain_paint(),
            role: Role::Group,
            children: vec![Node::Box(BoxNode {
                common: ptr_box_common,
                style: sized_style(100.0, 50.0),
                paint: Paint { background: Some(solid(ColorVal::Rgba(rgba_u8(1, 2, 3, 255)))), border: None, radii: radii(0.0), shadow: None },
                role: Role::Group,
                children: vec![text("inner-txt", "Inside")],
                on_pointer: Some(command("ptr")),
                on_wheel: None,
                tooltip_node: None,
            })],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        }),
        vec![decl("ptr", PointerEventPayload::SCHEMA_NAME)],
    );
    let (mut pcore, mut pids, _) = setup_core(&ptr_doc, &mut state);
    pcore.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut pids });
    // PointerDown + PointerMove { buttons: 1 } -> Press::Pointer (:active) AND :drag_over!
    // :drag_over beats :active on background (cyan), while :active radii (10.0) stays!
    let f_drag_over_active = pcore.frame(
        frame_at(2, vec![
            InputEvent::PointerDown { at: (10.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            InputEvent::PointerMove { at: (15.0, 10.0), buttons: 1, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut pids },
    );
    assert!(f_drag_over_active.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { radii, fill: FillPaint::Solid(c), .. } if *radii == thing_core::render::CornerRadii::uniform(10.0) && *c == rgba_u8(0, 200, 200, 255))));

    // Also verify hover opacity = 0.0 skips drawing node and its descendants cleanly with balanced IR!
    let mut zero_hover_common = common("zbox");
    zero_hover_common.states = Some(InteractionStyles {
        hover: Some(StyleOverride { opacity: Some(Opacity::try_new(0.0).unwrap()), ..empty_override() }),
        ..empty_states()
    });
    let zdoc = doc(
        "zero-hover",
        Node::Box(BoxNode {
            common: common("root"),
            style: sized_style(200.0, 100.0),
            paint: plain_paint(),
            role: Role::Group,
            children: vec![Node::Box(BoxNode {
                common: zero_hover_common,
                style: sized_style(100.0, 50.0),
                paint: Paint { background: Some(solid(ColorVal::Rgba(rgba_u8(255, 0, 0, 255)))), border: None, radii: radii(0.0), shadow: None },
                role: Role::Group,
                children: vec![text("child-txt", "Hidden on hover")],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            })],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        }),
        vec![],
    );
    let (mut zcore, mut zids, _) = setup_core(&zdoc, &mut state);
    let z1 = zcore.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut zids });
    assert!(z1.ir.ops.iter().any(|op| matches!(op, RenderOp::Text { .. })));
    let z2 = zcore.frame(
        frame_at(2, vec![InputEvent::PointerMove { at: (10.0, 10.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut zids },
    );
    assert_eq!(validate(&z2.ir), Ok(()));
    assert!(!z2.ir.ops.iter().any(|op| matches!(op, RenderOp::Text { .. })));
    assert!(!z2.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == rgba_u8(255, 0, 0, 255))));

    // Also verify PathNode path_fill + path_stroke_paint overrides on :hover!
    let mut path_common = common("ph");
    path_common.states = Some(InteractionStyles {
        hover: Some(StyleOverride {
            path_fill: Some(static_solid(12, 34, 56, 255)),
            path_stroke_paint: Some(static_solid(78, 90, 123, 255)),
            ..empty_override()
        }),
        ..empty_states()
    });
    let ph_doc = doc(
        "path-ov",
        Node::Path(PathNode {
            common: path_common,
            width: non_neg(40.0),
            height: non_neg(40.0),
            ops: vec![PathOp::MoveTo(PathMoveTo { x: fin(0.0), y: fin(0.0) }), PathOp::LineTo(PathLineTo { x: fin(20.0), y: fin(20.0) })],
            cache_key: None,
            fill: Some(solid(ColorVal::Rgba(rgba_u8(1, 1, 1, 255)))),
            stroke: Some(StrokeStyle { width: non_neg(2.0), cap: StrokeCap::Butt, join: StrokeJoin::Miter, miter_limit: fin(4.0) }),
            stroke_paint: Some(solid(ColorVal::Rgba(rgba_u8(2, 2, 2, 255)))),
            shadow: None,
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        }),
        vec![],
    );
    let (mut ph_core, mut ph_ids, _) = setup_core(&ph_doc, &mut state);
    ph_core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ph_ids });
    let ph_hover = ph_core.frame(
        frame_at(2, vec![InputEvent::PointerMove { at: (10.0, 10.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ph_ids },
    );
    assert!(ph_hover.ir.ops.iter().any(|op| matches!(
        op,
        RenderOp::Path {
            fill: Some(FillPaint::Solid(f)),
            stroke_paint: Some(FillPaint::Solid(sp)),
            ..
        } if *f == rgba_u8(12, 34, 56, 255) && *sp == rgba_u8(78, 90, 123, 255)
    )));
}

#[test]
fn text_color_inheritance_descendants_overlay_barrier_and_control_tokens() {
    let red = rgba_u8(255, 0, 0, 255);
    let green = rgba_u8(0, 255, 0, 255);
    let yellow = rgba_u8(255, 255, 0, 255);
    let cyan = rgba_u8(0, 255, 255, 255);
    let body_color = Theme::std().text["body"].color;
    let semantic_text_color = Theme::std().text["thing.text"].color;

    let mut outer_common = common("outer");
    outer_common.states = Some(InteractionStyles {
        hover: Some(StyleOverride { text_color: Some(ColorRef::Rgba(red)), ..empty_override() }),
        ..empty_states()
    });

    let plain_btn = Node::Button(ButtonNode {
        common: common("plain-btn"),
        content: vec![text("plain-btn-lbl", "A")],
        on_activate: command("cmd"),
        enabled: lit_bool(true),
        active: None,
        tooltip_node: None,
        arg: None,
    });
    let styled_btn = Node::Button(ButtonNode {
        common: NodeCommon {
            states: Some(InteractionStyles {
                hover: Some(StyleOverride { text_color: Some(ColorRef::Rgba(green)), ..empty_override() }),
                ..empty_states()
            }),
            ..common("styled-btn")
        },
        content: vec![text("styled-btn-lbl", "B")],
        on_activate: command("cmd"),
        enabled: lit_bool(true),
        active: None,
        tooltip_node: None,
        arg: None,
    });
    let plain_ti = Node::TextInput(TextInputNode {
        common: common("plain-ti"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("C"),
        submit: command("cmd"),
        on_change: None,
        enabled: None,
        read_only: None,
        max_length: None,
    });
    let styled_ti = Node::TextInput(TextInputNode {
        common: NodeCommon {
            states: Some(InteractionStyles {
                focus: Some(StyleOverride { text_color: Some(ColorRef::Rgba(yellow)), ..empty_override() }),
                ..empty_states()
            }),
            ..common("styled-ti")
        },
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("D"),
        submit: command("cmd"),
        on_change: None,
        enabled: None,
        read_only: None,
        max_length: None,
    });
    let plain_sel = Node::Select(SelectNode {
        common: common("plain-sel"),
        options: OptionList::Literal(LiteralOptions { options: vec![SelectOption { value: "e".into(), label: "E".into() }] }),
        value: bind_member("sel", "Plain"),
        on_change: command("cmd"),
        enabled: None,
    });
    let styled_sel = Node::Select(SelectNode {
        common: NodeCommon {
            states: Some(InteractionStyles {
                hover: Some(StyleOverride { text_color: Some(ColorRef::Rgba(cyan)), ..empty_override() }),
                ..empty_states()
            }),
            ..common("styled-sel")
        },
        options: OptionList::Literal(LiteralOptions { options: vec![SelectOption { value: "f".into(), label: "F".into() }] }),
        value: bind_member("sel", "Styled"),
        on_change: command("cmd"),
        enabled: None,
    });
    let ov = Node::Overlay(OverlayNode {
        common: common("ov"),
        anchor: Anchor::Viewport,
        modal: false,
        dismiss: command("cmd"),
        children: vec![text("ov-lbl", "G")],
    });

    let outer = Node::Box(BoxNode {
        common: outer_common,
        style: BoxStyle { direction: Direction::Column, ..sized_style(300.0, 400.0) },
        paint: Paint { background: Some(solid(ColorVal::Rgba(rgba_u8(20, 20, 20, 255)))), border: None, radii: radii(0.0), shadow: None },
        role: Role::Group,
        children: vec![
            Node::Box(BoxNode {
                common: common("inner"),
                style: sized_style(200.0, 20.0),
                paint: plain_paint(),
                role: Role::Group,
                children: vec![text("plain-txt", "Z")],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            plain_btn,
            styled_btn,
            plain_ti,
            styled_ti,
            plain_sel,
            styled_sel,
            ov,
        ],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });

    let document = doc("text-inherit", outer, vec![decl("cmd", EMPTY_PAYLOAD_SCHEMA)]);
    let mut state = MemState::new();
    state.put_value(addr("sel"), StateValue::Record(vec![("Plain".into(), StateValue::Text("e".into())), ("Styled".into(), StateValue::Text("f".into()))]));
    let (mut core, mut ids, _) = setup_core(&document, &mut state);
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });

    // Hover "outer" (e.g. over plain-txt at y=5), and also focus "styled-ti" via click or Tab!
    // Wait: let's focus styled-ti first, then hover outer & styled-btn & styled-sel in separate frames!
    let f_ti = core.frame(
        frame_at(2, vec![
            InputEvent::PointerMove { at: (10.0, 100.0), buttons: 0, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut ids },
    );
    // Find Y centers from rendered text/controls via host or known positions:
    // FixedMeasure text=16px, Button=16+8=24px, TextInput=24px, Select=24px:
    // Y layout: inner=0..20 (Z), plain-btn=20..44 (A), styled-btn=44..68 (B), plain-ti=68..92 (C), styled-ti=92..116 (D), plain-sel=116..140 (E), styled-sel=140..164 (F).
    // Click styled-ti at (10, 104) to focus it, then move to plain-txt (10, 5) to hover outer without hovering styled-btn/styled-sel!
    let f1 = core.frame(
        frame_at(3, vec![
            InputEvent::PointerDown { at: (10.0, 104.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            InputEvent::PointerUp { at: (10.0, 104.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            InputEvent::PointerMove { at: (10.0, 5.0), buttons: 0, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let _ = f_ti;
    let text_colors: Vec<(String, Rgba)> = f1.ir.ops.iter().filter_map(|op| match op {
        RenderOp::Text { run: thing_core::render::TextRunRef::Glyphs { glyphs, .. }, color, .. } => {
            let s: String = f1.ir.glyphs(*glyphs).unwrap().iter().map(|g| char::from_u32(g.id).unwrap()).collect();
            Some((s, *color))
        }
        _ => None,
    }).collect();
    // Z inherited Red from hovered outer; A (plain-btn) kept body_color; C (plain-ti) kept semantic_text_color;
    // D (styled-ti, focused) got Yellow; E (plain-sel) kept semantic_text_color; G (ov-lbl) stopped at Overlay -> body_color!
    assert!(text_colors.contains(&("Z".into(), red)), "{text_colors:?}");
    assert!(text_colors.contains(&("A".into(), body_color)), "{text_colors:?}");
    assert!(text_colors.contains(&("C".into(), semantic_text_color)), "{text_colors:?}");
    assert!(text_colors.contains(&("D".into(), yellow)), "{text_colors:?}");
    assert!(text_colors.contains(&("E".into(), semantic_text_color)), "{text_colors:?}");
    assert!(text_colors.contains(&("G".into(), body_color)), "{text_colors:?}");

    // Now hover styled-btn at (10, 52) -> B gets Green (its own override beats outer's Red)!
    let f2 = core.frame(
        frame_at(4, vec![InputEvent::PointerMove { at: (10.0, 52.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f2.ir.ops.iter().any(|op| matches!(op, RenderOp::Text { run: thing_core::render::TextRunRef::Glyphs { glyphs, .. }, color, .. } if f2.ir.glyphs(*glyphs).unwrap().iter().map(|g| char::from_u32(g.id).unwrap()).collect::<String>() == "B" && *color == green)));

    // Now hover styled-sel at (10, 150) -> F gets Cyan!
    let f3 = core.frame(
        frame_at(5, vec![InputEvent::PointerMove { at: (10.0, 150.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f3.ir.ops.iter().any(|op| matches!(op, RenderOp::Text { run: thing_core::render::TextRunRef::Glyphs { glyphs, .. }, color, .. } if f3.ir.glyphs(*glyphs).unwrap().iter().map(|g| char::from_u32(g.id).unwrap()).collect::<String>() == "F" && *color == cyan)));
}

#[test]
fn drag_over_positive_predicate_activation_suppression_and_clearing() {
    let c_outer = rgba_u8(10, 100, 200, 255);
    let c_inner = rgba_u8(20, 200, 100, 255);
    let c_auto = rgba_u8(111, 111, 111, 255);
    let c_ignored = rgba_u8(222, 222, 222, 255);

    let mut auto_common = common("auto-child");
    auto_common.states = Some(InteractionStyles {
        drag_over: Some(StyleOverride { background: Some(static_solid(99, 99, 99, 255)), ..empty_override() }),
        ..empty_states()
    });
    let mut inner_common = common("inner-drop");
    inner_common.hit_mode = HitMode::DropTarget;
    inner_common.states = Some(InteractionStyles {
        drag_over: Some(StyleOverride { background: Some(static_solid(20, 200, 100, 255)), ..empty_override() }),
        ..empty_states()
    });
    let mut outer_common = common("outer-drop");
    outer_common.hit_mode = HitMode::DropTarget;
    outer_common.states = Some(InteractionStyles {
        drag_over: Some(StyleOverride { background: Some(static_solid(10, 100, 200, 255)), ..empty_override() }),
        ..empty_states()
    });
    let mut ignored_drop_common = common("ignored-drop");
    ignored_drop_common.hit_mode = HitMode::DropTarget;
    ignored_drop_common.states = Some(InteractionStyles {
        drag_over: Some(StyleOverride { background: Some(static_solid(255, 0, 255, 255)), ..empty_override() }),
        ..empty_states()
    });

    let drop_tree = Node::Box(BoxNode {
        common: outer_common,
        style: BoxStyle { direction: Direction::Column, ..sized_style(200.0, 120.0) },
        paint: Paint { background: Some(solid(ColorVal::Rgba(rgba_u8(1, 1, 1, 255)))), border: None, radii: radii(0.0), shadow: None },
        role: Role::Group,
        children: vec![
            Node::Box(BoxNode {
                common: inner_common,
                style: sized_style(160.0, 40.0),
                paint: Paint { background: Some(solid(ColorVal::Rgba(rgba_u8(2, 2, 2, 255)))), border: None, radii: radii(0.0), shadow: None },
                role: Role::Group,
                children: vec![Node::Box(BoxNode {
                    common: auto_common,
                    style: sized_style(100.0, 20.0),
                    paint: Paint { background: Some(solid(ColorVal::Rgba(c_auto))), border: None, radii: radii(0.0), shadow: None },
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
            Node::Box(BoxNode {
                common: NodeCommon { hit_mode: HitMode::Ignore, ..common("ignore-wrap") },
                style: sized_style(160.0, 40.0),
                paint: plain_paint(),
                role: Role::Group,
                children: vec![Node::Box(BoxNode {
                    common: ignored_drop_common,
                    style: sized_style(100.0, 20.0),
                    paint: Paint { background: Some(solid(ColorVal::Rgba(c_ignored))), border: None, radii: radii(0.0), shadow: None },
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
        ],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });

    let ptr_src = Node::Box(BoxNode {
        common: common("ptr-src"),
        style: sized_style(60.0, 30.0),
        paint: Paint { background: Some(solid(ColorVal::Rgba(rgba_u8(30, 30, 30, 255)))), border: None, radii: radii(0.0), shadow: None },
        role: Role::Group,
        children: vec![],
        on_pointer: Some(command("ptr")),
        on_wheel: None,
        tooltip_node: None,
    });
    let slider = Node::Slider(SliderNode {
        common: common("sl"),
        min: fin(0.0),
        max: fin(10.0),
        step: non_neg(1.0),
        value: val_f64(5.0),
        commit: command("cmd"),
        on_scrub: None,
        enabled: None,
    });
    let ti = Node::TextInput(TextInputNode {
        common: common("ti"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("hello"),
        submit: command("cmd"),
        on_change: None,
        enabled: None,
        read_only: None,
        max_length: None,
    });
    let sel = Node::Select(SelectNode {
        common: common("sel"),
        options: OptionList::Literal(LiteralOptions { options: vec![SelectOption { value: "a".into(), label: "Alpha".into() }] }),
        value: bind_member("s", "V"),
        on_change: command("cmd"),
        enabled: None,
    });

    let root = Node::Box(BoxNode {
        common: common("root"),
        style: BoxStyle { direction: Direction::Column, ..sized_style(400.0, 400.0) },
        paint: plain_paint(),
        role: Role::Group,
        children: vec![drop_tree, ptr_src, slider, ti, sel],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let document = doc(
        "drag-over",
        root,
        vec![decl("ptr", PointerEventPayload::SCHEMA_NAME), decl("cmd", EMPTY_PAYLOAD_SCHEMA)],
    );
    let mut state = MemState::new();
    state.put_value(addr("s"), StateValue::Record(vec![("V".into(), StateValue::Text("a".into()))]));
    let (mut core, mut ids, _) = setup_core(&document, &mut state);
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });

    let has_fill = |out: &thing_core::FrameOutput, color: Rgba| {
        out.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == color))
    };

    // 1. Uncaptured cross-panel drag (press == None, buttons == 1) over auto-child (10, 10)
    // activates :drag_over on BOTH inner-drop AND outer-drop, NEVER on auto-child!
    let f_uncaptured = core.frame(
        frame_at(2, vec![InputEvent::PointerMove { at: (10.0, 10.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(has_fill(&f_uncaptured, c_outer));
    assert!(has_fill(&f_uncaptured, c_inner));
    assert!(has_fill(&f_uncaptured, c_auto));
    assert!(!has_fill(&f_uncaptured, rgba_u8(99, 99, 99, 255)));

    // 2. Ignored subtree (HitMode::Ignore) prevents :drag_over on ignored-drop (10, 50)!
    let f_ignored = core.frame(
        frame_at(3, vec![InputEvent::PointerMove { at: (10.0, 50.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(!has_fill(&f_ignored, rgba_u8(255, 0, 255, 255)));

    // 3. Cleared immediately on buttons == 0, PointerUp(Primary), CursorLeft, PointerCancel, Focus(false):
    core.frame(frame_at(4, vec![InputEvent::PointerMove { at: (10.0, 10.0), buttons: 1, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });
    let f_btn0 = core.frame(frame_at(5, vec![InputEvent::PointerMove { at: (10.0, 10.0), buttons: 0, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });
    assert!(!has_fill(&f_btn0, c_inner));

    core.frame(frame_at(6, vec![InputEvent::PointerMove { at: (10.0, 10.0), buttons: 1, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });
    let f_up = core.frame(frame_at(7, vec![InputEvent::PointerUp { at: (10.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });
    assert!(!has_fill(&f_up, c_inner));

    core.frame(frame_at(8, vec![InputEvent::PointerMove { at: (10.0, 10.0), buttons: 1, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });
    let f_left = core.frame(frame_at(9, vec![InputEvent::CursorLeft]), Ports { state: &mut state, ids: &mut ids });
    assert!(!has_fill(&f_left, c_inner));

    core.frame(frame_at(10, vec![InputEvent::PointerMove { at: (10.0, 10.0), buttons: 1, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });
    let f_cancel = core.frame(frame_at(11, vec![InputEvent::PointerCancel]), Ports { state: &mut state, ids: &mut ids });
    assert!(!has_fill(&f_cancel, c_inner));

    core.frame(frame_at(12, vec![InputEvent::PointerMove { at: (10.0, 10.0), buttons: 1, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });
    let f_blur = core.frame(frame_at(13, vec![InputEvent::Focus(false)]), Ports { state: &mut state, ids: &mut ids });
    assert!(!has_fill(&f_blur, c_inner));
    core.frame(frame_at(14, vec![InputEvent::Focus(true)]), Ports { state: &mut state, ids: &mut ids });

    // 4. Intra-surface Press::Pointer (at ptr-src y=125) DOES allow :drag_over!
    let f_ptr_drag = core.frame(
        frame_at(15, vec![
            InputEvent::PointerDown { at: (10.0, 125.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            InputEvent::PointerMove { at: (10.0, 10.0), buttons: 1, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(has_fill(&f_ptr_drag, c_inner));
    core.frame(frame_at(16, vec![InputEvent::PointerUp { at: (10.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });

    // 5. Suppressed during Press::Drag (slider y=160), Press::Select (ti y=180), and Press::SessionRow (sel y=205)!
    let f_slider_drag = core.frame(
        frame_at(17, vec![
            InputEvent::PointerDown { at: (10.0, 160.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            InputEvent::PointerMove { at: (10.0, 10.0), buttons: 1, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(!has_fill(&f_slider_drag, c_inner), "Press::Drag must suppress :drag_over");
    core.frame(frame_at(18, vec![InputEvent::PointerUp { at: (10.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });

    let f_text_select = core.frame(
        frame_at(19, vec![
            InputEvent::PointerDown { at: (10.0, 180.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            InputEvent::PointerMove { at: (10.0, 10.0), buttons: 1, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(!has_fill(&f_text_select, c_inner), "Press::Select must suppress :drag_over");
    core.frame(frame_at(20, vec![InputEvent::PointerUp { at: (10.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });

    // Open Select session overlay (y=205), then press on session row (at anchor top y=200) -> Press::SessionRow suppresses :drag_over!
    core.frame(
        frame_at(21, vec![
            InputEvent::PointerDown { at: (10.0, 205.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            InputEvent::PointerUp { at: (10.0, 205.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let f_row_drag = core.frame(
        frame_at(22, vec![
            InputEvent::PointerDown { at: (10.0, 200.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            InputEvent::PointerMove { at: (10.0, 10.0), buttons: 1, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(!has_fill(&f_row_drag, c_inner), "Press::SessionRow must suppress :drag_over");
}

#[test]
fn all_12_cursor_icons_and_nearest_cursor_precedence() {
    let all_12 = [
        (CursorIcon::Default, CursorShape::Default, 0u32),
        (CursorIcon::Pointer, CursorShape::Pointer, 1),
        (CursorIcon::Text, CursorShape::Text, 2),
        (CursorIcon::EwResize, CursorShape::EwResize, 3),
        (CursorIcon::NsResize, CursorShape::NsResize, 4),
        (CursorIcon::Grab, CursorShape::Grab, 5),
        (CursorIcon::Grabbing, CursorShape::Grabbing, 6),
        (CursorIcon::Move, CursorShape::Move, 7),
        (CursorIcon::NotAllowed, CursorShape::NotAllowed, 8),
        (CursorIcon::Crosshair, CursorShape::Crosshair, 9),
        (CursorIcon::NeswResize, CursorShape::NeswResize, 10),
        (CursorIcon::NwseResize, CursorShape::NwseResize, 11),
    ];

    let children: Vec<Node> = all_12
        .iter()
        .enumerate()
        .map(|(i, (icon, _, _))| {
            let mut c = common(&format!("c{i}"));
            c.cursor = *icon;
            Node::Box(BoxNode {
                common: c,
                style: sized_style(20.0, 20.0),
                paint: Paint { background: Some(solid(ColorVal::Rgba(rgba_u8(1, 1, 1, 255)))), border: None, radii: radii(0.0), shadow: None },
                role: Role::Group,
                children: vec![],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            })
        })
        .collect();
    let row_doc = doc(
        "cursors-12",
        Node::Box(BoxNode {
            common: common("root"),
            style: BoxStyle { direction: Direction::Row, ..sized_style(400.0, 40.0) },
            paint: plain_paint(),
            role: Role::Group,
            children,
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        }),
        vec![],
    );
    let mut state = MemState::new();
    let (mut core, mut ids, _) = setup_core(&row_doc, &mut state);
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });
    for (i, (_, expected_shape, disc)) in all_12.iter().enumerate() {
        let pt = (i as f32 * 20.0 + 10.0, 10.0);
        let hints = core.host_hints(Some(pt));
        assert_eq!(hints.cursor_shape, *expected_shape);
        assert_eq!(hints.cursor_shape as u32, *disc);
    }

    // Precedence test: :disabled.cursor > drag_over > active > hover > focus > common.cursor > semantic fallback > parent > Default
    let mut btn_common = common("pbtn");
    btn_common.hit_mode = HitMode::DropTarget;
    btn_common.cursor = CursorIcon::Crosshair;
    btn_common.states = Some(InteractionStyles {
        focus: Some(StyleOverride { cursor: Some(CursorIcon::EwResize), ..empty_override() }),
        drag_over: Some(StyleOverride { cursor: Some(CursorIcon::Move), ..empty_override() }),
        hover: Some(StyleOverride { cursor: Some(CursorIcon::Grab), ..empty_override() }),
        active: Some(StyleOverride { cursor: Some(CursorIcon::Grabbing), ..empty_override() }),
        disabled: Some(StyleOverride { cursor: Some(CursorIcon::NotAllowed), ..empty_override() }),
        dragging: None,
        selected: None,
    });
    let mut child_common = common("child-inherit");
    child_common.tooltip = Some(lit_text("inherit"));
    let parent_box = Node::Box(BoxNode {
        common: NodeCommon { cursor: CursorIcon::NsResize, ..common("parent-ns") },
        style: BoxStyle { direction: Direction::Column, ..sized_style(200.0, 120.0) },
        paint: Paint { background: Some(solid(ColorVal::Rgba(rgba_u8(5, 5, 5, 255)))), border: None, radii: radii(0.0), shadow: None },
        role: Role::Group,
        children: vec![
            Node::Button(ButtonNode {
                common: btn_common,
                content: vec![text("pbtn-lbl", "Go")],
                on_activate: command("go"),
                enabled: ValBool::Bind(bind_member("c", "Enabled")),
                active: None,
                tooltip_node: None,
                arg: None,
            }),
            Node::Box(BoxNode {
                common: child_common,
                style: sized_style(60.0, 20.0),
                paint: plain_paint(),
                role: Role::Group,
                children: vec![],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
        ],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let prec_doc = doc("cursor-prec", parent_box, vec![decl("go", EMPTY_PAYLOAD_SCHEMA)]);
    state.put_value(addr("c"), StateValue::Record(vec![("Enabled".into(), StateValue::Bool(true))]));
    let (mut pcore, mut pids, _) = setup_core(&prec_doc, &mut state);
    pcore.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut pids });

    // Child with Default cursor inherits parent's NsResize!
    assert_eq!(pcore.host_hints(Some((10.0, 30.0))).cursor_shape, CursorShape::NsResize);

    // Focus pbtn via Tab -> host_hints(Some((10.0, 10.0))) probes hover -> hover (Grab) beats focus (EwResize)!
    pcore.frame(frame_at(2, vec![InputEvent::Key { key: Key::Tab, modifiers: Modifiers::default(), repeat: false }]), Ports { state: &mut state, ids: &mut pids });
    assert_eq!(pcore.host_hints(Some((10.0, 10.0))).cursor_shape, CursorShape::Grab);

    // PointerMove onto pbtn with buttons: 0 -> hovered (Grab)!
    pcore.frame(frame_at(3, vec![InputEvent::PointerMove { at: (10.0, 10.0), buttons: 0, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut pids });
    assert_eq!(pcore.host_hints(None).cursor_shape, CursorShape::Grab);

    // PointerMove onto pbtn with buttons: 1 -> both hovered and drag_over; drag_over (Move) beats hover (Grab)!
    pcore.frame(frame_at(4, vec![InputEvent::PointerMove { at: (10.0, 10.0), buttons: 1, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut pids });
    assert_eq!(pcore.host_hints(None).cursor_shape, CursorShape::Move);

    // PointerDown (clears drag_over on Press::Target) -> active (Grabbing) beats hover (Grab)!
    pcore.frame(frame_at(5, vec![InputEvent::PointerDown { at: (10.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut pids });
    assert_eq!(pcore.host_hints(None).cursor_shape, CursorShape::Grabbing);

    // Disable button -> :disabled.cursor (NotAllowed) beats active (Grabbing)!
    state.put_value(addr("c"), StateValue::Record(vec![("Enabled".into(), StateValue::Bool(false))]));
    pcore.frame(frame_at(6, vec![]), Ports { state: &mut state, ids: &mut pids });
    assert_eq!(pcore.host_hints(None).cursor_shape, CursorShape::NotAllowed);
}

#[test]
fn native_tooltip_lifecycle_zero_spin_clock_guard_placement_and_dismissal() {
    let tip_text_node = Node::Text(TextNode {
        common: NodeCommon { tooltip: Some(lit_text("Plain text tip")), ..common("plain-txt") },
        content: lit_text("Label"),
        style_token: "body".into(),
        wrap: false,
        max_lines: None,
        selectable: false,
        axes: vec![],
        features: vec![],
        palette: None,
        ellipsis: None,
        spans: None,
    });
    let unpainted_card = Node::Box(BoxNode {
        common: NodeCommon { tooltip: Some(ValString::Bind(bind_member("tip", "Msg"))), ..common("kpi-card") },
        style: sized_style(100.0, 40.0),
        paint: plain_paint(),
        role: Role::Group,
        children: vec![],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let edge_card = Node::Box(BoxNode {
        common: NodeCommon { tooltip: Some(lit_text("Edge tip very wide")), ..common("edge-card") },
        style: BoxStyle {
            position: Position::Absolute,
            inset: InsetVal {
                left: Some(px(760.0)),
                top: Some(px(570.0)),
                right: None,
                bottom: None,
            },
            ..sized_style(40.0, 30.0)
        },
        paint: plain_paint(),
        role: Role::Group,
        children: vec![],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let clipped_wrap = Node::Box(BoxNode {
        common: common("clipper"),
        style: BoxStyle { overflow: Overflow::Clip, direction: Direction::Column, ..sized_style(800.0, 600.0) },
        paint: plain_paint(),
        role: Role::Group,
        children: vec![tip_text_node, unpainted_card, edge_card],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let document = doc("tooltip", clipped_wrap, vec![]);
    let mut state = MemState::new();
    state.put_value(addr("tip"), StateValue::Record(vec![("Msg".into(), StateValue::Text("KPI tip".into()))]));
    let (mut core, mut ids, _) = setup_core(&document, &mut state);
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });

    let tip_bg = Theme::std().color("thing.tooltip.bg").unwrap();
    let tip_border = Theme::std().color("thing.tooltip.border").unwrap();
    let tip_text_color = Theme::std().text["thing.tooltip.text"].color;
    let has_tooltip_bg = |out: &thing_core::FrameOutput| {
        out.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == tip_bg))
    };

    // 1. Hover plain TextNode at (10, 8) at t=100 -> pending wake at 100 + 450 = 550!
    let f1 = core.frame(
        frame_at(100, vec![InputEvent::PointerMove { at: (10.0, 8.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(!has_tooltip_bg(&f1));
    assert_eq!(f1.next_wake, Some(Timestamp(100 + TOOLTIP_DELAY_MS as i64)));

    // 2. Move slightly inside same node at t=300 -> keeps hover_since=100, next_wake still 550!
    let f2 = core.frame(
        frame_at(300, vec![InputEvent::PointerMove { at: (12.0, 8.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(!has_tooltip_bg(&f2));
    assert_eq!(f2.next_wake, Some(Timestamp(550)));

    // 3. Backwards clock jump now=50 < hover_since=100 -> resets hover_since=50, next_wake=500, NO underflow!
    let f3 = core.frame(frame_at(50, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(!has_tooltip_bg(&f3));
    assert_eq!(f3.next_wake, Some(Timestamp(500)));

    // 4. At t=500 -> tooltip IS visible AND next_wake == None (zero redraw spin!)
    let f4 = core.frame(frame_at(500, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(has_tooltip_bg(&f4));
    assert_eq!(f4.next_wake, None, "visible tooltip MUST return next_wake = None");
    assert_eq!(validate(&f4.ir), Ok(()));
    // Verify emitted at very end of IR outside ClipPush/ClipPop!
    let last_clip_pop = f4.ir.ops.iter().rposition(|op| matches!(op, RenderOp::ClipPop)).unwrap();
    let tip_bg_pos = f4.ir.ops.iter().position(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == tip_bg)).unwrap();
    let tip_border_pos = f4.ir.ops.iter().position(|op| matches!(op, RenderOp::StrokeRect { fill: FillPaint::Solid(c), .. } if *c == tip_border)).unwrap();
    let tip_txt_pos = f4.ir.ops.iter().rposition(|op| matches!(op, RenderOp::Text { color, .. } if *color == tip_text_color)).unwrap();
    assert!(tip_bg_pos > last_clip_pop && tip_border_pos > tip_bg_pos && tip_txt_pos > tip_border_pos);

    // 5. At t=600 -> still visible, still next_wake == None!
    let f5 = core.frame(frame_at(600, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(has_tooltip_bg(&f5));
    assert_eq!(f5.next_wake, None);

    // 6. Dismiss on Key, PointerDown, CursorLeft, Focus(false), and move off:
    let f_key = core.frame(frame_at(610, vec![InputEvent::Key { key: Key::Escape, modifiers: Modifiers::default(), repeat: false }]), Ports { state: &mut state, ids: &mut ids });
    assert!(!has_tooltip_bg(&f_key));
    assert_eq!(f_key.next_wake, None);

    // Re-show on unpainted BoxNode kpi-card (at y=25) -> t=700..1150
    core.frame(frame_at(700, vec![InputEvent::PointerMove { at: (20.0, 25.0), buttons: 0, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });
    let f_kpi = core.frame(frame_at(1150, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(has_tooltip_bg(&f_kpi), "unpainted BoxNode with tooltip must claim surface and show tooltip");

    let f_down = core.frame(frame_at(1160, vec![InputEvent::PointerDown { at: (20.0, 25.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });
    assert!(!has_tooltip_bg(&f_down));

    // Re-show then CursorLeft:
    core.frame(frame_at(1200, vec![InputEvent::PointerMove { at: (20.0, 25.0), buttons: 0, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });
    core.frame(frame_at(1650, vec![]), Ports { state: &mut state, ids: &mut ids });
    let f_left = core.frame(frame_at(1660, vec![InputEvent::CursorLeft]), Ports { state: &mut state, ids: &mut ids });
    assert!(!has_tooltip_bg(&f_left));

    // Re-show then Focus(false):
    core.frame(frame_at(1700, vec![InputEvent::PointerMove { at: (20.0, 25.0), buttons: 0, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });
    core.frame(frame_at(2150, vec![]), Ports { state: &mut state, ids: &mut ids });
    let f_blur = core.frame(frame_at(2160, vec![InputEvent::Focus(false)]), Ports { state: &mut state, ids: &mut ids });
    assert!(!has_tooltip_bg(&f_blur));
    core.frame(frame_at(2170, vec![InputEvent::Focus(true)]), Ports { state: &mut state, ids: &mut ids });

    // Re-show on kpi-card, then bind tooltip text to empty "" -> dismisses immediately!
    core.frame(frame_at(2200, vec![InputEvent::PointerMove { at: (20.0, 25.0), buttons: 0, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });
    assert!(has_tooltip_bg(&core.frame(frame_at(2650, vec![]), Ports { state: &mut state, ids: &mut ids })));
    state.put_value(addr("tip"), StateValue::Record(vec![("Msg".into(), StateValue::Text(String::new()))]));
    let f_empty = core.frame(frame_at(2660, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(!has_tooltip_bg(&f_empty));

    // Placement test on edge_card (760, 570, 40x30) in 800x600 viewport:
    // Clamps X <= 800 - w - 4 and flips Y above anchor (y < 570)!
    core.frame(frame_at(3000, vec![InputEvent::PointerMove { at: (770.0, 580.0), buttons: 0, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });
    let f_edge = core.frame(frame_at(3450, vec![]), Ports { state: &mut state, ids: &mut ids });
    let tip_rect = f_edge.ir.ops.iter().find_map(|op| match op {
        RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == tip_bg => Some(*rect),
        _ => None,
    }).expect("edge tooltip rendered");
    assert!(tip_rect.x + tip_rect.w <= 800.0 - 4.0 + 0.01, "tooltip X must clamp inside right margin: {tip_rect:?}");
    assert!(tip_rect.y + tip_rect.h <= 570.0, "tooltip Y must flip above bottom-edge anchor: {tip_rect:?}");

    // Verify rendered.placed has ZERO extra entries for tooltip (1:1 lockstep with laid.nodes)!
    let res = resolve(&document, &state, &Limits::default()).tree.unwrap();
    let mut binder = Binder::new(Limits::default());
    binder.bind(res, &mut state, &mut Ledger::new());
    let bound = binder.tree(&document.record_key()).unwrap();
    let laid = thing_core::layout::layout(bound, &thing_core::layout::LayoutFrame { viewport: (800.0, 600.0), scale: 1.0 }, &mut FixedMeasure::pixels()).unwrap();
    let rendered = thing_core::render::render(
        bound,
        &laid,
        &thing_core::render::RenderInput {
            scale: 1.0,
            viewport: (800.0, 600.0),
            scroll: &thing_core::render::ScrollOffsets::default(),
            theme: &Theme::std(),
            session: thing_core::render::Session::EMPTY.with_tooltip(Some(thing_core::render::TooltipView::Text { anchor: "edge-card", text: "Edge tip" })),
        },
        &mut FixedMeasure::pixels(),
    );
    assert_eq!(rendered.placed.len(), laid.nodes.len(), "tooltip must push ZERO Placed entries");
}

#[test]
fn soul_cut2a_medium_fixes_and_runtime_val_bind_negatives() {
    // 1. Non-finite Float in SliderNode.value, padding, Border.width, opacity -> BindTypeMismatch!
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut s = plain_style();
        s.padding = edges(DimensionVal::Px(DimensionValPx { value: ValFiniteF64::Bind(bind_member("bad", "Pad")) }));
        let box_node = Node::Box(BoxNode {
            common: NodeCommon { opacity: ValOpacity::Bind(bind_member("bad", "Op")), ..common("bx") },
            style: s,
            paint: Paint {
                background: None,
                border: Some(Border {
                    fill: solid(ColorVal::Rgba(rgba_u8(1, 2, 3, 255))),
                    width: ValFiniteF64::Bind(bind_member("bad", "Bw")),
                }),
                radii: radii(0.0),
                shadow: None,
            },
            role: Role::Group,
            children: vec![Node::Slider(SliderNode {
                common: common("sl"),
                min: fin(0.0),
                max: fin(10.0),
                step: non_neg(1.0),
                value: ValFiniteF64::Bind(bind_member("bad", "Val")),
                commit: command("go"),
                on_scrub: None,
                enabled: None,
            })],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let document = doc("non-finite", box_node, vec![decl("go", EMPTY_PAYLOAD_SCHEMA)]);
        let mut state = MemState::new();
        state.put_value(addr("bad"), StateValue::Record(vec![
            ("Pad".into(), StateValue::Float(bad)),
            ("Op".into(), StateValue::Float(bad)),
            ("Bw".into(), StateValue::Float(bad)),
            ("Val".into(), StateValue::Float(bad)),
        ]));
        let tree = resolve(&document, &state, &Limits::default()).tree.unwrap();
        let mut binder = Binder::new(Limits::default());
        let applied = binder.bind(tree, &mut state, &mut Ledger::new());
        let mismatch_count = applied.diagnostics.iter().filter(|d| d.code == Code::BindTypeMismatch).count();
        assert_eq!(mismatch_count, 4, "all 4 non-finite sites must emit BindTypeMismatch: {:?}", applied.diagnostics);
    }

    // 2. Out-of-range opacity (1.5, -0.5) and negative padding / Border.width / CornerRadii via Val::Bind -> StyleValueInvalid!
    for bad_op in [1.5, -0.5] {
        let mut s = plain_style();
        s.padding = edges(DimensionVal::Px(DimensionValPx { value: ValFiniteF64::Bind(bind_member("neg", "Pad")) }));
        let bx = Node::Box(BoxNode {
            common: NodeCommon { opacity: ValOpacity::Bind(bind_member("neg", "Op")), ..common("bx") },
            style: s,
            paint: Paint {
                background: Some(solid(ColorVal::Rgba(rgba_u8(10, 20, 30, 255)))),
                border: Some(Border {
                    fill: solid(ColorVal::Rgba(rgba_u8(1, 2, 3, 255))),
                    width: ValFiniteF64::Bind(bind_member("neg", "Bw")),
                }),
                radii: CornerRadii {
                    tl: ValFiniteF64::Bind(bind_member("neg", "Rad")),
                    tr: val_f64(0.0),
                    br: val_f64(0.0),
                    bl: val_f64(0.0),
                },
                shadow: None,
            },
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let document = doc("neg-bind", bx, vec![]);
        let mut state = MemState::new();
        state.put_value(addr("neg"), StateValue::Record(vec![
            ("Op".into(), StateValue::Float(bad_op)),
            ("Pad".into(), StateValue::Float(-5.0)),
            ("Bw".into(), StateValue::Float(-2.0)),
            ("Rad".into(), StateValue::Float(-3.0)),
        ]));
        let (mut core, mut ids, _) = setup_core(&document, &mut state);
        let out = core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });
        let details: Vec<&str> = out.diagnostics.iter().filter(|d| d.code == Code::StyleValueInvalid).map(|d| d.detail.as_str()).collect();
        for expected in ["padding", "border", "opacity", "radii"] {
            assert!(details.contains(&expected), "missing StyleValueInvalid({expected}) in {details:?}");
        }
    }

    // 3. ColorVal::Bind on Absent / Nil -> transparent 0x00000000 (not #ff00ffff!),
    // while malformed hex -> BindTypeMismatch + #ff00ffff fallback!
    let cbox = Node::Box(BoxNode {
        common: common("cbox"),
        style: sized_style(40.0, 40.0),
        paint: Paint { background: Some(solid(ColorVal::Bind(bind_member("col", "Bg")))), border: None, radii: radii(0.0), shadow: None },
        role: Role::Group,
        children: vec![],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let cdoc = doc("color-absent", cbox, vec![]);
    let mut state = MemState::new();
    let (mut ccore, mut cids, _) = setup_core(&cdoc, &mut state);

    // State absent -> transparent 0x00000000!
    let f_abs = ccore.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut cids });
    assert!(f_abs.diagnostics.is_empty(), "{:?}", f_abs.diagnostics);
    assert!(f_abs.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == rgba_u8(0, 0, 0, 0))));

    // State Nil -> transparent 0x00000000!
    state.put_value(addr("col"), StateValue::Record(vec![("Bg".into(), StateValue::Nil)]));
    let f_nil = ccore.frame(frame_at(2, vec![]), Ports { state: &mut state, ids: &mut cids });
    assert!(f_nil.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == rgba_u8(0, 0, 0, 0))));

    // Malformed hex -> BindTypeMismatch + #ff00ffff fallback!
    state.put_value(addr("col"), StateValue::Record(vec![("Bg".into(), StateValue::Text("#GGGGGG".into()))]));
    let f_bad = ccore.frame(frame_at(3, vec![]), Ports { state: &mut state, ids: &mut cids });
    assert!(f_bad.diagnostics.iter().any(|d| d.code == Code::BindTypeMismatch), "{:?}", f_bad.diagnostics);
    assert!(f_bad.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == rgba_u8(255, 0, 255, 255))));
}

#[test]
fn soul_cut2b_regressions_cursor_drag_disabled_wheel_offscreen_and_press_tooltip() {
    let mut state = MemState::new();

    // 1. [HIGH #1 & MEDIUM #2]: DropTarget with BOTH hover.cursor and drag_over.cursor shows drag_over.cursor,
    // AND intra-surface Press::Pointer drag over sibling DropTarget shows DropTarget's drag_over.cursor!
    let mut src_common = common("drag-src");
    src_common.cursor = CursorIcon::Grab;
    src_common.states = Some(InteractionStyles {
        active: Some(StyleOverride { cursor: Some(CursorIcon::Move), ..empty_override() }),
        ..empty_states()
    });
    let mut drop_common = common("drop-sib");
    drop_common.hit_mode = HitMode::DropTarget;
    drop_common.states = Some(InteractionStyles {
        hover: Some(StyleOverride { cursor: Some(CursorIcon::Crosshair), ..empty_override() }),
        drag_over: Some(StyleOverride { cursor: Some(CursorIcon::Grabbing), ..empty_override() }),
        ..empty_states()
    });
    // 2. [MEDIUM #3]: Disabled button with hover.cursor=Pointer and disabled=None -> CursorShape::Default;
    // disabled button with disabled.cursor=NotAllowed -> CursorShape::NotAllowed!
    let mut dis_plain_common = common("dis-plain");
    dis_plain_common.cursor = CursorIcon::Crosshair;
    dis_plain_common.states = Some(InteractionStyles {
        hover: Some(StyleOverride { cursor: Some(CursorIcon::Pointer), ..empty_override() }),
        disabled: None,
        ..empty_states()
    });
    let mut dis_custom_common = common("dis-custom");
    dis_custom_common.states = Some(InteractionStyles {
        hover: Some(StyleOverride { cursor: Some(CursorIcon::Pointer), ..empty_override() }),
        disabled: Some(StyleOverride { cursor: Some(CursorIcon::NotAllowed), ..empty_override() }),
        ..empty_states()
    });
    // 5. [LOW #5]: Tooltipped button to test 1px wiggle while press.is_some() does NOT re-arm tooltip!
    let mut tip_btn_common = common("tip-btn");
    tip_btn_common.tooltip = Some(lit_text("Do not show while pressed"));

    let root = Node::Box(BoxNode {
        common: common("root"),
        style: BoxStyle { direction: Direction::Column, ..sized_style(400.0, 300.0) },
        paint: plain_paint(),
        role: Role::Group,
        children: vec![
            Node::Box(BoxNode {
                common: src_common,
                style: sized_style(100.0, 40.0),
                paint: Paint { background: Some(solid(ColorVal::Rgba(rgba_u8(20, 20, 20, 255)))), border: None, radii: radii(0.0), shadow: None },
                role: Role::Group,
                children: vec![],
                on_pointer: Some(command("ptr")),
                on_wheel: None,
                tooltip_node: None,
            }),
            Node::Box(BoxNode {
                common: drop_common,
                style: sized_style(100.0, 40.0),
                paint: Paint { background: Some(solid(ColorVal::Rgba(rgba_u8(30, 30, 30, 255)))), border: None, radii: radii(0.0), shadow: None },
                role: Role::Group,
                children: vec![],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            Node::Button(ButtonNode {
                common: dis_plain_common,
                content: vec![text("dp-lbl", "Dis1")],
                on_activate: command("go"),
                enabled: lit_bool(false),
                active: None,
                tooltip_node: None,
                arg: None,
            }),
            Node::Button(ButtonNode {
                common: dis_custom_common,
                content: vec![text("dc-lbl", "Dis2")],
                on_activate: command("go"),
                enabled: lit_bool(false),
                active: None,
                tooltip_node: None,
                arg: None,
            }),
            Node::Button(ButtonNode {
                common: tip_btn_common,
                content: vec![text("tb-lbl", "Hold")],
                on_activate: command("go"),
                enabled: lit_bool(true),
                active: None,
                tooltip_node: None,
                arg: None,
            }),
        ],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let doc_a = doc("reg-a", root, vec![decl("ptr", PointerEventPayload::SCHEMA_NAME), decl("go", EMPTY_PAYLOAD_SCHEMA)]);
    let (mut core, mut ids, _) = setup_core(&doc_a, &mut state);
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });

    // Hover drop-sib with buttons=0 -> Crosshair (hover); with buttons=1 -> Grabbing (drag_over beats hover!)
    core.frame(frame_at(2, vec![InputEvent::PointerMove { at: (20.0, 60.0), buttons: 0, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.host_hints(None).cursor_shape, CursorShape::Crosshair);
    core.frame(frame_at(3, vec![InputEvent::PointerMove { at: (20.0, 60.0), buttons: 1, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.host_hints(None).cursor_shape, CursorShape::Grabbing);

    // Intra-surface Press::Pointer on drag-src (y=20) dragged over drop-sib (y=60) -> Grabbing (drop-sib drag_over.cursor)!
    // Dragged over empty area (y=250) -> falls back to src's active.cursor (Move)!
    core.frame(
        frame_at(4, vec![
            InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            InputEvent::PointerMove { at: (20.0, 60.0), buttons: 1, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(core.host_hints(None).cursor_shape, CursorShape::Grabbing);
    core.frame(
        frame_at(5, vec![InputEvent::PointerMove { at: (20.0, 250.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(core.host_hints(None).cursor_shape, CursorShape::Move);
    core.frame(frame_at(6, vec![InputEvent::PointerUp { at: (20.0, 250.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });

    // Disabled buttons: dis-plain (y=90) -> Default (NEVER Crosshair or Pointer!); dis-custom (y=115) -> NotAllowed!
    core.frame(frame_at(7, vec![InputEvent::PointerMove { at: (20.0, 90.0), buttons: 0, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.host_hints(None).cursor_shape, CursorShape::Default);
    core.frame(frame_at(8, vec![InputEvent::PointerMove { at: (20.0, 115.0), buttons: 0, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.host_hints(None).cursor_shape, CursorShape::NotAllowed);

    // 5. [LOW #5]: PointerDown on tip-btn followed by 1px wiggle PointerMove does NOT re-arm tooltip!
    let tip_bg = Theme::std().color("thing.tooltip.bg").unwrap();
    let tip_doc = doc(
        "press-wiggle",
        Node::Button(ButtonNode {
            common: NodeCommon { tooltip: Some(lit_text("Do not show while pressed")), ..common("tip-btn") },
            content: vec![text("tb-lbl", "Hold")],
            on_activate: command("go"),
            enabled: lit_bool(true),
            active: None,
            tooltip_node: None,
            arg: None,
        }),
        vec![decl("go", EMPTY_PAYLOAD_SCHEMA)],
    );
    let (mut tcore, mut tids, _) = setup_core(&tip_doc, &mut state);
    tcore.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut tids });
    let f_press_wiggle = tcore.frame(
        frame_at(100, vec![
            InputEvent::PointerMove { at: (10.0, 10.0), buttons: 0, modifiers: Modifiers::default() },
            InputEvent::PointerDown { at: (10.0, 10.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            InputEvent::PointerMove { at: (11.0, 10.0), buttons: 1, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut tids },
    );
    assert_eq!(f_press_wiggle.next_wake, None, "tooltip must NOT arm while press.is_some()");
    let f_after = tcore.frame(frame_at(600, vec![]), Ports { state: &mut state, ids: &mut tids });
    assert!(!f_after.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == tip_bg)));

    // 4. [MEDIUM #4]: Wheel scroll dismisses active tooltip, refreshes :hover against post-scroll geometry,
    // and never renders a tooltip for a scrolled-off / clipped (visible: None) anchor!
    let mut item_a_common = common("item-a");
    item_a_common.tooltip = Some(lit_text("Tip A"));
    item_a_common.states = Some(InteractionStyles {
        hover: Some(StyleOverride { background: Some(static_solid(200, 50, 50, 255)), ..empty_override() }),
        ..empty_states()
    });
    let mut item_b_common = common("item-b");
    item_b_common.states = Some(InteractionStyles {
        hover: Some(StyleOverride { background: Some(static_solid(50, 200, 50, 255)), ..empty_override() }),
        ..empty_states()
    });
    let scroller = Node::Box(BoxNode {
        common: common("scroller"),
        style: BoxStyle {
            overflow: Overflow::Scroll,
            direction: Direction::Column,
            ..sized_style(200.0, 50.0)
        },
        paint: plain_paint(),
        role: Role::Group,
        children: vec![
            Node::Box(BoxNode {
                common: item_a_common,
                style: sized_style(200.0, 50.0),
                paint: Paint { background: Some(solid(ColorVal::Rgba(rgba_u8(10, 10, 10, 255)))), border: None, radii: radii(0.0), shadow: None },
                role: Role::Group,
                children: vec![],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            Node::Box(BoxNode {
                common: item_b_common,
                style: sized_style(200.0, 50.0),
                paint: Paint { background: Some(solid(ColorVal::Rgba(rgba_u8(20, 20, 20, 255)))), border: None, radii: radii(0.0), shadow: None },
                role: Role::Group,
                children: vec![],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
        ],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let scroll_doc = doc("scroll-tip", scroller, vec![]);
    let (mut score, mut sids, _) = setup_core(&scroll_doc, &mut state);
    score.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut sids });

    // Hover item-a at (20, 20) at t=100, wait until t=550 -> Tip A is visible, item-a is red-hovered.
    score.frame(frame_at(100, vec![InputEvent::PointerMove { at: (20.0, 20.0), buttons: 0, modifiers: Modifiers::default() }]), Ports { state: &mut state, ids: &mut sids });
    let f_vis = score.frame(frame_at(550, vec![]), Ports { state: &mut state, ids: &mut sids });
    assert!(f_vis.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == tip_bg)));
    assert!(f_vis.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == rgba_u8(200, 50, 50, 255))));

    // Wheel scroll down 50px -> item-a scrolls completely offscreen (visible: None), item-b moves under (20, 20)!
    // Tooltip MUST be dismissed, item-a MUST NOT stay red-hovered, item-b MUST become green-hovered!
    let f_scrolled = score.frame(
        frame_at(560, vec![InputEvent::Wheel { at: (20.0, 20.0), delta: (0.0, 50.0), unit: thing_core::input::WheelUnit::Units, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut sids },
    );
    assert!(!f_scrolled.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == tip_bg)), "Wheel scroll must dismiss active tooltip");
    assert!(!f_scrolled.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == rgba_u8(200, 50, 50, 255))), "scrolled-off item-a must not stay hovered");
    assert!(f_scrolled.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == rgba_u8(50, 200, 50, 255))), "item-b under stationary pointer must refresh hover after scroll");

    // Also verify render() directly skips drawing tooltip when anchor Placed.visible is None!
    let res = resolve(&scroll_doc, &state, &Limits::default()).tree.unwrap();
    let mut binder = Binder::new(Limits::default());
    binder.bind(res, &mut state, &mut Ledger::new());
    let bound = binder.tree(&scroll_doc.record_key()).unwrap();
    let laid = thing_core::layout::layout(bound, &thing_core::layout::LayoutFrame { viewport: (200.0, 50.0), scale: 1.0 }, &mut FixedMeasure::pixels()).unwrap();
    let mut scrolled_offsets = thing_core::render::ScrollOffsets::default();
    scrolled_offsets.set("scroller".into(), (0.0, 50.0));
    let rendered_offscreen = thing_core::render::render(
        bound,
        &laid,
        &thing_core::render::RenderInput {
            scale: 1.0,
            viewport: (200.0, 50.0),
            scroll: &scrolled_offsets,
            theme: &Theme::std(),
            session: thing_core::render::Session::EMPTY.with_tooltip(Some(thing_core::render::TooltipView::Text { anchor: "item-a", text: "Phantom tip" })),
        },
        &mut FixedMeasure::pixels(),
    );
    assert!(rendered_offscreen.placed.iter().find(|p| p.id == "item-a").unwrap().visible.is_none_or(|v| v.w <= 0.0 || v.h <= 0.0));
    assert!(!rendered_offscreen.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == tip_bg)), "must never render tooltip for clipped/offscreen anchor");
}
