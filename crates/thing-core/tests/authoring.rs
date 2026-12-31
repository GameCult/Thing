//! End-to-end Thing 3 authoring tests (Cut 3a):
//! - Typed `#[derive(Fields)]` + `StateRef<S>` + `Ui::surface`
//! - Reactive `DimensionVal::Percent`, `ColorVal::Bind`, `BoxStyle.inset`, `PathArc.end_rad`, `ValString::Bind`
//! - Simultaneous `PathNode` fill + stroke
//! - 0ms `:hover` / `:active` / `:drag_over`, `CursorIcon` -> `HostHints`, and 450ms native `tooltip` with ZERO Taffy relayout
//! - Reactive telemetry updates re-rendering with ZERO `SurfaceDocument` version bump
//! - `Button` default padding leaving breathing room around its label
//! - `ProviderSurface` + `WidgetManifest::add_card` / `allow_modal` + `Ui::composition`

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use thing_contract::authoring::{
    ProviderSurface, StateRecord, StateRef, Ui, button, col, hex, path, pct, px, row, slot, text,
    token, use_,
};
use thing_contract::{
    Arg, ArgValue, Channel, CommandResult, CompositionRef, CursorIcon, EMPTY_PAYLOAD_SCHEMA,
    Fields, HitMode, KeyModifiers, ParamKind, PointerEventPayload, Position, Rgba, Seq,
    ShortcutKey, TextArg, WidgetManifest, WidgetSpan,
};
use thing_core::input::{InputEvent, Modifiers, PointerButton};
use thing_core::layout::{Constraint, Leaf, Measure, TextLayout, TextRequest};
use thing_core::port::{Address, StateValue};
use thing_core::render::{FillPaint, PathOp as IrPathOp, RenderOp};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, CursorShape, FrameInput, Ports, TOOLTIP_DELAY_MS};
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;

const PROVIDER: &str = "provider.authoring";

#[derive(Clone, Debug, PartialEq, Fields)]
#[cultcache(type = "example.widget.v1", schema = "example.widget.v1")]
struct WidgetTelemetry {
    #[cultcache(key = 0)]
    fill_pct: f64,
    #[cultcache(key = 1)]
    badge_color: String,
    #[cultcache(key = 2)]
    ghost_left: f64,
    #[cultcache(key = 3)]
    ghost_top: f64,
    #[cultcache(key = 4)]
    arc_end_rad: f64,
    #[cultcache(key = 5)]
    status_label: String,
}

impl WidgetTelemetry {
    fn to_state_value(&self) -> StateValue {
        StateValue::Record(vec![
            ("FillPct".into(), StateValue::Float(self.fill_pct)),
            ("BadgeColor".into(), StateValue::Text(self.badge_color.clone())),
            ("GhostLeft".into(), StateValue::Float(self.ghost_left)),
            ("GhostTop".into(), StateValue::Float(self.ghost_top)),
            ("ArcEndRad".into(), StateValue::Float(self.arc_end_rad)),
            ("StatusLabel".into(), StateValue::Text(self.status_label.clone())),
        ])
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

fn rgba_lit(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    Rgba {
        r: Channel::try_new(r).unwrap(),
        g: Channel::try_new(g).unwrap(),
        b: Channel::try_new(b).unwrap(),
        a: Channel::try_new(a).unwrap(),
    }
}

fn frame_at(now: i64, events: Vec<InputEvent>) -> FrameInput {
    FrameInput { now: Timestamp(now), viewport: (600.0, 400.0), scale: 1.0, events }
}

fn find_fill_rect(ops: &[RenderOp], color: Rgba) -> Option<thing_core::layout::Rect> {
    ops.iter().find_map(|op| match op {
        RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == color => Some(*rect),
        _ => None,
    })
}

#[test]
fn authored_widget_runs_reactive_telemetry_0ms_states_path_and_button_padding_in_core() {
    let tel = StateRef::<WidgetTelemetry>::new("main");

    let card = col()
        .id("card")
        .size(px(400.0), px(220.0))
        .padding(px(12.0))
        .gap(px(8.0))
        .bg(hex("#181b26"))
        .hit_mode(HitMode::DropTarget)
        .cursor(CursorIcon::Grab)
        .tooltip("Telemetry card")
        .hover(|s| s.bg(hex("#1f3b5c")).cursor(CursorIcon::Crosshair))
        .active(|s| s.bg(hex("#5c1f2e")).cursor(CursorIcon::Grabbing))
        .drag_over(|s| s.bg(hex("#235c3b")).border(2.0, token("thing.control.accent")))
        .on_pointer("card_ptr")
        .child(
            col()
                .id("meter-track")
                .size(px(200.0), px(24.0))
                .child(
                    col()
                        .id("badge")
                        .width(pct(tel.field(WidgetTelemetry::FILL_PCT)))
                        .height(px(20.0))
                        .bg(tel.field(WidgetTelemetry::BADGE_COLOR)),
                ),
        )
        .child(
            row()
                .id("controls-row")
                .gap(px(12.0))
                .child(
                    path(32.0, 32.0)
                        .id("shield")
                        .fill(hex("#203040"))
                        .stroke(2.0, hex("#88ccff"))
                        .rect(2.0, 2.0, 28.0, 28.0),
                )
                .child(
                    path(48.0, 48.0)
                        .id("gauge")
                        .fill(token("thing.control.accent"))
                        .arc(24.0, 24.0, 16.0, 0.0, tel.field(WidgetTelemetry::ARC_END_RAD), 2.5),
                )
                .child(
                    button("refresh", text("Refresh").id("btn-lbl"))
                        .id("refresh-btn")
                        .hover(|s| s.bg(hex("#334466")))
                        .active(|s| s.bg(hex("#663344"))),
                )
                .child(text(tel.field(WidgetTelemetry::STATUS_LABEL)).id("status-txt")),
        )
        .child(
            col()
                .id("ghost")
                .position(Position::Absolute)
                .inset(
                    px(tel.field(WidgetTelemetry::GHOST_TOP)),
                    None,
                    None,
                    px(tel.field(WidgetTelemetry::GHOST_LEFT)),
                )
                .size(px(12.0), px(12.0))
                .bg(hex("#ffcc44")),
        );

    let surface: ProviderSurface = Ui::surface(PROVIDER, "card", 1, "Live Telemetry")
        .command("card_ptr", PointerEventPayload::SCHEMA_NAME, Vec::<String>::new())
        .command("refresh", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
        .shortcut(ShortcutKey::Enter, KeyModifiers::NONE, "refresh")
        .root(col().id("root").size(px(600.0), px(400.0)).child(card))
        .into_provider_surface();

    let modal: ProviderSurface = Ui::surface(PROVIDER, "details", 1, "Details")
        .root(col().id("modal-root").child(text("Detail view")))
        .into_provider_surface();

    let manifest = WidgetManifest::new(PROVIDER, "Authoring Provider")
        .add_card(&surface, WidgetSpan::s2x1())
        .unwrap()
        .allow_modal(&modal)
        .unwrap();
    assert_eq!(manifest.widgets.len(), 1);
    assert_eq!(manifest.allowed_modal_keys, vec![modal.surface_key()]);

    let mut state = MemState::new();
    state.put(PROVIDER, surface.document());
    let state_addr = Address {
        provider: PROVIDER.into(),
        schema: WidgetTelemetry::RECORD_SCHEMA.into(),
        key: "main".into(),
    };
    let initial = WidgetTelemetry {
        fill_pct: 25.0,
        badge_color: "#44aa66".into(),
        ghost_left: 20.0,
        ghost_top: 10.0,
        arc_end_rad: 1.5,
        status_label: "nominal".into(),
    };
    state.put_value(state_addr.clone(), initial.to_state_value());

    let measure_calls = Arc::new(AtomicUsize::new(0));
    let spy = SpyMeasure { inner: FixedMeasure::pixels(), measure_calls: measure_calls.clone() };
    let mut core = Core::new(Config::new("renderer.test"), Box::new(spy));
    core.show(PROVIDER.to_string(), surface.surface_key());
    let mut ids = SeqIds::new();

    // Frame 1: Initial render, button default padding, simultaneous fill+stroke, reactive percent & inset.
    let f1 = core.frame(frame_at(100, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(f1.diagnostics.is_empty(), "unexpected diagnostics: {:?}", f1.diagnostics);
    assert_eq!(core.layout_count(), 1);
    let initial_measures = measure_calls.load(Ordering::Relaxed);

    let badge1 = find_fill_rect(&f1.ir.ops, rgba_lit(0x44, 0xaa, 0x66, 0xff)).expect("badge fill");
    assert!((badge1.w - 50.0).abs() < 0.1, "25% of 200px = 50px, got {}", badge1.w);
    let ghost1 = find_fill_rect(&f1.ir.ops, rgba_lit(0xff, 0xcc, 0x44, 0xff)).expect("ghost fill");
    assert_eq!((ghost1.x, ghost1.y), (20.0, 10.0));

    let btn_fill = Theme::std().color("thing.control.fill").unwrap();
    let btn_idx = f1.ir.ops.iter().position(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == btn_fill)).expect("button chrome");
    let btn_rect = match f1.ir.ops[btn_idx] {
        RenderOp::FillRect { rect, .. } => rect,
        _ => unreachable!(),
    };
    let lbl_origin = f1.ir.ops[btn_idx + 1..].iter().find_map(|op| match op {
        RenderOp::Text { origin, .. } => Some(*origin),
        _ => None,
    }).expect("button label text op");
    assert!(
        lbl_origin.0 >= btn_rect.x + 8.0 - 0.1 && lbl_origin.1 >= btn_rect.y + 4.0 - 0.1,
        "Button default padding must leave breathing room around label: btn={btn_rect:?}, lbl_origin={lbl_origin:?}"
    );
    assert!(
        btn_rect.w >= 16.0 + (lbl_origin.0 - btn_rect.x) && btn_rect.h >= 8.0 + (lbl_origin.1 - btn_rect.y),
        "Button outer box must exceed padded label box: btn={btn_rect:?}"
    );

    // Simultaneous PathNode fill (#203040) + stroke (#88ccff) on PathOp::Rect.
    assert!(f1.ir.ops.iter().any(|op| matches!(
        op,
        RenderOp::Path {
            fill: Some(FillPaint::Solid(f)),
            stroke: Some(s),
            stroke_paint: Some(FillPaint::Solid(sp)),
            ..
        } if *f == rgba_lit(0x20, 0x30, 0x40, 0xff)
            && (s.width - 2.0).abs() < 1e-4
            && *sp == rgba_lit(0x88, 0xcc, 0xff, 0xff)
    )));
    let arc_ops_1: Vec<_> = f1.ir.ops.iter().filter(|op| match op {
        RenderOp::Path { ops, .. } => f1.ir.path_ops(ops.clone()).is_some_and(|slice| slice.iter().any(|p| matches!(p, IrPathOp::Arc { .. }))),
        _ => false,
    }).collect();
    assert_eq!(arc_ops_1.len(), 1);

    // Frame 2: :hover over card -> 0ms visual state, Crosshair cursor, 0 relayouts, 0 measures!
    let f2 = core.frame(
        frame_at(110, vec![InputEvent::PointerMove { at: (30.0, 20.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f2.outbound.is_empty());
    assert_eq!(core.layout_count(), 1);
    assert_eq!(measure_calls.load(Ordering::Relaxed), initial_measures);
    assert_eq!(core.host_hints(None).cursor_shape, CursorShape::Crosshair);
    assert!(find_fill_rect(&f2.ir.ops, rgba_lit(0x1f, 0x3b, 0x5c, 0xff)).is_some());

    // Frame 3: :drag_over over card (buttons: 1) -> 0ms drag_over style, 0 relayouts!
    let f3 = core.frame(
        frame_at(120, vec![InputEvent::PointerMove { at: (32.0, 20.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f3.outbound.is_empty());
    assert_eq!(core.layout_count(), 1);
    assert!(find_fill_rect(&f3.ir.ops, rgba_lit(0x23, 0x5c, 0x3b, 0xff)).is_some());

    // Frame 4: Release drag_over (buttons: 0) then advance past TOOLTIP_DELAY_MS -> tooltip with 0 relayout!
    let _ = core.frame(
        frame_at(130, vec![InputEvent::PointerMove { at: (32.0, 20.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let f4 = core.frame(
        frame_at(130 + TOOLTIP_DELAY_MS as i64, vec![]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f4.outbound.is_empty());
    assert_eq!(core.layout_count(), 1);
    assert_eq!(f4.next_wake, None);
    let tip_bg = Theme::std().color("thing.tooltip.bg").unwrap();
    assert!(find_fill_rect(&f4.ir.ops, tip_bg).is_some());

    // Frame 5: Hover + press button -> 0ms :active (#663344) with 0 relayouts, then PointerUp invokes "refresh"!
    let btn_center = (btn_rect.x + btn_rect.w / 2.0, btn_rect.y + btn_rect.h / 2.0);
    let f5_down = core.frame(
        frame_at(600, vec![
            InputEvent::PointerMove { at: btn_center, buttons: 0, modifiers: Modifiers::default() },
            InputEvent::PointerDown { at: btn_center, button: PointerButton::Primary, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f5_down.outbound.is_empty());
    assert_eq!(core.layout_count(), 1);
    assert!(find_fill_rect(&f5_down.ir.ops, rgba_lit(0x66, 0x33, 0x44, 0xff)).is_some());

    let f5_up = core.frame(
        frame_at(610, vec![InputEvent::PointerUp { at: btn_center, button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(f5_up.outbound.len(), 1);
    assert_eq!(f5_up.outbound[0].command, "refresh");
    assert_eq!(core.layout_count(), 1);

    state.put(PROVIDER, &CommandResult::completed(&f5_up.outbound[0], Seq::first(), None, false, None));

    // Frame 6: Reactive telemetry update WITHOUT touching SurfaceDocument (version stays 1!).
    let updated = WidgetTelemetry {
        fill_pct: 75.0,
        badge_color: "#ee5544".into(),
        ghost_left: 50.0,
        ghost_top: 35.0,
        arc_end_rad: 3.1,
        status_label: "elevated".into(),
    };
    state.put_value(state_addr, updated.to_state_value());
    let f6 = core.frame(frame_at(650, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(f6.diagnostics.is_empty(), "{:?}", f6.diagnostics);
    assert_eq!(surface.version().get(), 1);

    let badge2 = find_fill_rect(&f6.ir.ops, rgba_lit(0xee, 0x55, 0x44, 0xff)).expect("updated badge fill");
    assert!((badge2.w - 150.0).abs() < 0.1, "75% of 200px = 150px, got {}", badge2.w);
    let ghost2 = find_fill_rect(&f6.ir.ops, rgba_lit(0xff, 0xcc, 0x44, 0xff)).expect("updated ghost fill");
    assert_eq!((ghost2.x, ghost2.y), (50.0, 35.0));
    let has_updated_arc = f6.ir.ops.iter().any(|op| match op {
        RenderOp::Path { ops, .. } => f6.ir.path_ops(ops.clone()).is_some_and(|slice| {
            slice.iter().any(|p| matches!(p, IrPathOp::Arc { end_rad, .. } if (*end_rad - 3.1).abs() < 1e-4))
        }),
        _ => false,
    });
    assert!(has_updated_arc, "PathArc.end_rad must update reactively without SurfaceDocument bump");
}

#[test]
fn composition_builder_and_use_expand_cleanly_in_core() {
    let comp = Ui::composition(PROVIDER, "banner", 1)
        .param("title", ParamKind::Text)
        .param("body", ParamKind::Slot)
        .body(
            col()
                .id("comp-box")
                .gap(px(4.0))
                .child(text(thing_contract::authoring::param("title")).id("comp-title"))
                .child(slot("body")),
        )
        .build();

    let comp_ref = CompositionRef {
        publisher: comp.publisher.clone(),
        name: comp.name.clone(),
        version: comp.version,
    };

    let surface = Ui::surface(PROVIDER, "composed", 1, "Composed")
        .root(
            col()
                .id("root")
                .size(px(300.0), px(120.0))
                .child(
                    use_(
                        comp_ref,
                        [
                            Arg { name: "title".into(), value: Box::new(ArgValue::Text(TextArg { value: "Alert".into() })) },
                            Arg { name: "body".into(), value: Box::new(ArgValue::Slot(thing_contract::SlotArg { nodes: vec![text("Active").id("slot-msg").into()] })) },
                        ],
                    )
                    .id("banner-use"),
                ),
        )
        .build();

    let mut state = MemState::new();
    state.put(PROVIDER, &comp);
    state.put(PROVIDER, &surface);
    let mut core = Core::new(Config::new("renderer.test"), Box::new(FixedMeasure::pixels()));
    core.show(PROVIDER.to_string(), surface.record_key());
    let mut ids = SeqIds::new();

    let out = core.frame(frame_at(10, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    let text_ops = out.ir.ops.iter().filter(|op| matches!(op, RenderOp::Text { .. })).count();
    assert_eq!(text_ops, 2, "expected both composition title and slotted child text ops");
}
