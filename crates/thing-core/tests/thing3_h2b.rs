//! Behavioral tests for Thing 3 Cut H2b:
//! - Client-owned 0 ms pointer drag ghost (`Press::PendingDrag` -> `Press::ItemDrag`)
//! - `:dragging` interaction style precedence (`base < focus < hover < active < dragging < drag_over < disabled`)
//! - Dedicated ghost painter pass (after overlays/clips, `ghost_shift` for scrolled-off tiles,
//!   balanced clip/opacity stack, 0 `Placed` entries, 0 diagnostics, `hide_off_surface` 0 ms hide/restore)
//! - `PendingDrag` button click fallback (`target == button_target`)
//! - `CursorLeft` during `ItemDrag` (`over_surface = false` while keeping drag alive)
//! - `Key::Escape` (cancels drag before modal dismissal), `Focus(false)`, `PointerCancel`
//! - `Input::reconcile` (`QueuedDragCancel` on modal open, node vanish, `HitMode::Ignore`, `drag` change)
//! - `resolve/validate.rs` & `resolve/expand.rs` (`Use`/`Scope` + `InvalidInteraction` / `UndeclaredCommand`)
//! - `HostHints.{dragging, drag_over_surface}` & `Core::active_drag()`

use thing_contract::*;
use thing_core::command::{Activation, ActivationKind};
use thing_core::diagnostic::Code;
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton};
use thing_core::port::{Address, StateValue};
use thing_core::render::{self, FillPaint, RenderInput, RenderIr, RenderOp, ScrollOffsets, Session};
use thing_core::resolve::{Limits, resolve};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{ActiveDrag, Config, Core, FrameInput, Ports};
use thing_testkit::build::*;
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;

const PROVIDER: &str = "provider.h2b";
const SCHEMA: &str = "gamecult.thing3.test.h2b.v1";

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

fn empty_decl(id: &str) -> CommandDecl {
    CommandDecl {
        id: id.into(),
        payload_schema: EMPTY_PAYLOAD_SCHEMA.into(),
        captures: vec![],
        confirm: None,
    }
}

fn drag_decl(id: &str, confirm: Option<&str>) -> CommandDecl {
    CommandDecl {
        id: id.into(),
        payload_schema: DRAG_EVENT_SCHEMA.into(),
        captures: vec![],
        confirm: confirm.map(str::to_string),
    }
}

fn sized_style(w: f64, h: f64) -> BoxStyle {
    let mut s = style();
    s.padding = edges(px(0.0));
    s.margin = edges(px(0.0));
    s.gap = size2(px(0.0), px(0.0));
    s.grow = non_neg(0.0);
    s.align_items = ItemAlign::Start;
    s.justify_content = ContentAlign::Start;
    s.size = size2(px(w), px(h));
    s
}

fn abs_style(x: f64, y: f64, w: f64, h: f64) -> BoxStyle {
    let mut s = sized_style(w, h);
    s.position = Position::Absolute;
    s.inset = InsetVal {
        top: Some(px(y)),
        right: None,
        bottom: None,
        left: Some(px(x)),
    };
    s
}

fn solid_rgba(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    Rgba {
        r: Channel::try_new(r).unwrap(),
        g: Channel::try_new(g).unwrap(),
        b: Channel::try_new(b).unwrap(),
        a: Channel::try_new(a).unwrap(),
    }
}

fn static_solid(r: u8, g: u8, b: u8, a: u8) -> StaticFillPaint {
    StaticFillPaint::Solid(StaticSolidFill { color: ColorRef::Rgba(solid_rgba(r, g, b, a)) })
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

fn setup_core(document: &SurfaceDocument, state: &mut MemState) -> (Core, SeqIds) {
    state.put(&document.provider_id, document);
    let mut core = Core::new(Config::new("renderer.h2b"), Box::new(FixedMeasure::pixels()));
    core.show(document.provider_id.clone(), document.record_key());
    (core, SeqIds::new())
}

fn frame_at(ms: i64, events: Vec<InputEvent>) -> FrameInput {
    FrameInput { now: Timestamp(ms), viewport: (800.0, 600.0), scale: 1.0, events }
}

fn has_opacity_push(ir: &RenderIr, alpha: f32) -> bool {
    ir.ops.iter().any(|op| matches!(op, RenderOp::OpacityPush { alpha: a } if (a - alpha).abs() < 1e-4))
}

fn has_fill_rect_color(ir: &RenderIr, rgba: Rgba) -> bool {
    ir.ops
        .iter()
        .any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == rgba))
}

fn has_stroke_rect_color(ir: &RenderIr, rgba: Rgba) -> bool {
    ir.ops
        .iter()
        .any(|op| matches!(op, RenderOp::StrokeRect { fill: FillPaint::Solid(c), .. } if *c == rgba))
}

#[test]
fn inventory_to_3d_scene_drag_timeline_zero_relayout() {
    let active_bg = solid_rgba(40, 80, 220, 255);
    let dragging_bg = solid_rgba(220, 60, 60, 255);
    let drop_border = solid_rgba(40, 220, 120, 255);
    let tile_bg = solid_rgba(90, 90, 110, 255);

    let tile_states = InteractionStyles {
        active: Some(StyleOverride {
            background: Some(static_solid(40, 80, 220, 255)),
            ..empty_override()
        }),
        dragging: Some(StyleOverride {
            background: Some(static_solid(220, 60, 60, 255)),
            opacity: Some(Opacity::try_new(0.4).unwrap()),
            cursor: Some(CursorIcon::Grabbing),
            ..empty_override()
        }),
        ..empty_states()
    };
    let mut tile_common = common("tile");
    tile_common.states = Some(tile_states);
    tile_common.drag = Some(DragConfig {
        payload: ValString::Bind(item_bind("ItemId")),
        hide_off_surface: true,
        threshold_px: NonNegF64::try_new(4.0).unwrap(),
        on_drop: command("inv.drop"),
        ghost_opacity: Some(Opacity::try_new(0.75).unwrap()),
        on_drag_start: Some(command("inv.drag_start")),
        on_cancel: Some(command("inv.drag_cancel")),
    });

    let tile_btn = Node::Button(ButtonNode {
        common: tile_common,
        content: vec![Node::Box(BoxNode {
            common: common("tile_plate"),
            style: sized_style(60.0, 60.0),
            paint: Paint {
                background: Some(thing_contract::FillPaint::Solid(SolidFill { color: ColorVal::Rgba(tile_bg) })),
                border: None,
                radii: radii(0.0),
                shadow: None,
            },
            role: Role::Group,
            children: vec![text("tile_lbl", "Sword")],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        })],
        on_activate: command("inv.equip"),
        enabled: lit_bool(true),
        active: None,
        tooltip_node: None,
        arg: None,
    });

    let mut drop_common = common("drop_slot");
    drop_common.hit_mode = HitMode::DropTarget;
    drop_common.states = Some(InteractionStyles {
        drag_over: Some(StyleOverride {
            border: Some(StaticBorder {
                fill: static_solid(40, 220, 120, 255),
                width: NonNegF64::try_new(2.0).unwrap(),
            }),
            cursor: Some(CursorIcon::Move),
            ..empty_override()
        }),
        ..empty_states()
    });
    let drop_slot = Node::Box(BoxNode {
        common: drop_common,
        style: abs_style(160.0, 20.0, 80.0, 80.0),
        paint: Paint {
            background: Some(thing_contract::FillPaint::Solid(SolidFill {
                color: ColorVal::Rgba(solid_rgba(30, 30, 40, 255)),
            })),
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

    let mut scroll_style = abs_style(10.0, 10.0, 100.0, 100.0);
    scroll_style.overflow = Overflow::Scroll;
    let inv_scroll = Node::Box(BoxNode {
        common: common("inv_scroll"),
        style: scroll_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![Node::Repeat(RepeatNode {
            common: common("slots"),
            collection: CollectionSource::Member(bind_member("inv", "Slots")),
            key_member: path(&["SlotId"]),
            template: std::boxed::Box::new(tile_btn),
        })],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });

    // Root uses sized_style(300, 140) so pointer moves to (400, 400) are off-surface!
    let root = Node::Box(BoxNode {
        common: common("root"),
        style: sized_style(300.0, 140.0),
        paint: plain_paint(),
        role: Role::Group,
        children: vec![inv_scroll, drop_slot],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });

    let document = doc(
        "hud",
        root,
        vec![
            empty_decl("inv.equip"),
            drag_decl("inv.drag_start", None),
            drag_decl("inv.drop", None),
            drag_decl("inv.drag_cancel", None),
        ],
    );
    let mut state = MemState::new();
    state.put_value(
        addr("inv"),
        StateValue::Record(vec![(
            "Slots".into(),
            StateValue::List(vec![StateValue::Record(vec![
                ("SlotId".into(), StateValue::Text("0".into())),
                ("ItemId".into(), StateValue::Text("sword_01".into())),
            ])]),
        )]),
    );
    let (mut core, mut ids) = setup_core(&document, &mut state);

    // 1. Initial layout
    let init = core.frame(frame_at(10, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(init.diagnostics.is_empty(), "{:?}", init.diagnostics);
    let layouts_after_init = core.layout_count();

    // 2. Press on tile and move 2px (< threshold 4px): stays PendingDrag -> release fires inv.equip!
    let down_out = core.frame(
        frame_at(20, vec![InputEvent::PointerDown { at: (30.0, 30.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(down_out.outbound.is_empty());
    let hints_pending = core.host_hints(None);
    assert!(hints_pending.wants_pointer);
    assert!(!hints_pending.dragging, "PendingDrag must keep HostHints.dragging == false");
    assert!(!hints_pending.drag_over_surface);
    assert!(core.active_drag().is_none());

    let small_move = core.frame(
        frame_at(21, vec![InputEvent::PointerMove { at: (32.0, 30.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(small_move.outbound.is_empty());
    assert!(!core.host_hints(None).dragging);
    assert!(!has_opacity_push(&small_move.ir, 0.75), "no ghost before threshold");
    assert!(has_fill_rect_color(&small_move.ir, active_bg), ":active style during PendingDrag");
    assert!(!has_fill_rect_color(&small_move.ir, dragging_bg), "no :dragging during PendingDrag");

    let click_up = core.frame(
        frame_at(22, vec![InputEvent::PointerUp { at: (32.0, 30.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(click_up.outbound.len(), 1);
    assert_eq!(click_up.outbound[0].command, "inv.equip");
    assert_eq!(click_up.outbound[0].source, "tile");
    assert_eq!(click_up.outbound[0].items, vec!["0".to_string()]);
    assert_eq!(core.layout_count(), layouts_after_init);
    state.put(PROVIDER, &CommandResult::completed(&click_up.outbound[0], Seq::first(), None, false, None));
    core.frame(frame_at(25, vec![]), Ports { state: &mut state, ids: &mut ids });

    // 3. Press on tile and move 10px (>= threshold 4px): promotes to ItemDrag!
    core.frame(
        frame_at(30, vec![InputEvent::PointerDown { at: (30.0, 30.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let drag_start_out = core.frame(
        frame_at(31, vec![InputEvent::PointerMove { at: (40.0, 30.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(drag_start_out.outbound.len(), 1);
    assert_eq!(drag_start_out.outbound[0].command, "inv.drag_start");
    assert_eq!(drag_start_out.outbound[0].source, "tile");
    assert_eq!(drag_start_out.outbound[0].items, vec!["0".to_string()]);
    let start_payload = wire::decode_drag_event(&drag_start_out.outbound[0].payload).unwrap();
    assert_eq!(start_payload.phase, DragPhase::Start);
    assert_eq!(start_payload.payload, "sword_01");
    assert!(start_payload.over_surface);

    let hints_dragging = core.host_hints(None);
    assert!(hints_dragging.wants_pointer);
    assert!(hints_dragging.dragging);
    assert!(hints_dragging.drag_over_surface);
    assert_eq!(hints_dragging.cursor_shape, thing_core::CursorShape::Grabbing);
    assert_eq!(
        core.active_drag(),
        Some(ActiveDrag {
            source_node: "slots#1:0/tile".into(),
            payload: "sword_01".into(),
            over_surface: true,
            x: 40.0,
            y: 30.0,
        })
    );
    assert!(render::validate(&drag_start_out.ir).is_ok(), "ghost pass must keep IR balanced");
    assert!(has_opacity_push(&drag_start_out.ir, 0.4), ":dragging opacity 0.4 on source tile");
    assert!(has_opacity_push(&drag_start_out.ir, 0.75), "ghost OpacityPush 0.75");
    assert!(has_fill_rect_color(&drag_start_out.ir, dragging_bg), ":dragging style active on source tile");
    assert_eq!(core.layout_count(), layouts_after_init, "entering ItemDrag must trigger 0 relayouts");

    // Verify ghost is emitted AFTER the inv_scroll ClipPop (outside scroll clip!)
    let last_clip_pop = drag_start_out
        .ir
        .ops
        .iter()
        .rposition(|op| matches!(op, RenderOp::ClipPop))
        .expect("inv_scroll emits ClipPop");
    let ghost_op_idx = drag_start_out
        .ir
        .ops
        .iter()
        .position(|op| matches!(op, RenderOp::OpacityPush { alpha } if (alpha - 0.75).abs() < 1e-4))
        .expect("ghost OpacityPush");
    assert!(ghost_op_idx > last_clip_pop, "ghost must render after all ClipPops");

    // 4. Move off surface (over 3D scene at 450, 400) -> hide_off_surface hides ghost at 0 ms!
    let off_out = core.frame(
        frame_at(32, vec![InputEvent::PointerMove { at: (450.0, 400.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(off_out.outbound.is_empty(), "moving during ItemDrag must emit 0 PointerMove invocations");
    assert!(!has_opacity_push(&off_out.ir, 0.75), "hide_off_surface hides ghost at 0 ms");
    let off_hints = core.host_hints(None);
    assert!(off_hints.dragging);
    assert!(!off_hints.drag_over_surface);
    assert!(off_hints.wants_pointer);
    assert!(!core.active_drag().unwrap().over_surface);
    assert_eq!(core.layout_count(), layouts_after_init);

    // CursorLeft also sets over_surface = false while keeping ItemDrag alive
    let reenter_tmp = core.frame(
        frame_at(33, vec![InputEvent::PointerMove { at: (180.0, 50.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(has_opacity_push(&reenter_tmp.ir, 0.75), "re-entering restores ghost at 0 ms");
    assert!(has_stroke_rect_color(&reenter_tmp.ir, drop_border), ":drag_over lights up on DropTarget");
    let left_out = core.frame(
        frame_at(34, vec![InputEvent::CursorLeft]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(!has_opacity_push(&left_out.ir, 0.75), "CursorLeft hides ghost at 0 ms");
    assert!(!has_stroke_rect_color(&left_out.ir, drop_border), "CursorLeft clears :drag_over");
    let left_hints = core.host_hints(None);
    assert!(left_hints.dragging);
    assert!(!left_hints.drag_over_surface);
    assert!(!core.active_drag().unwrap().over_surface);

    // 5. Re-enter inventory over DropTarget -> restores ghost at 0 ms + :drag_over + Move cursor
    let reenter_out = core.frame(
        frame_at(35, vec![InputEvent::PointerMove { at: (190.0, 60.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(has_opacity_push(&reenter_out.ir, 0.75));
    assert!(has_stroke_rect_color(&reenter_out.ir, drop_border));
    let drop_hints = core.host_hints(None);
    assert!(drop_hints.dragging);
    assert!(drop_hints.drag_over_surface);
    assert_eq!(drop_hints.cursor_shape, thing_core::CursorShape::Move);

    // 6. Drop on DropTarget -> fires inv.drop with target PointerHitTarget!
    let drop_out = core.frame(
        frame_at(36, vec![InputEvent::PointerUp { at: (190.0, 60.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(drop_out.outbound.len(), 1);
    assert_eq!(drop_out.outbound[0].command, "inv.drop");
    assert_eq!(drop_out.outbound[0].source, "tile");
    assert_eq!(drop_out.outbound[0].items, vec!["0".to_string()]);
    let drop_payload = wire::decode_drag_event(&drop_out.outbound[0].payload).unwrap();
    assert_eq!(drop_payload.phase, DragPhase::Drop);
    assert_eq!(drop_payload.payload, "sword_01");
    assert!(drop_payload.over_surface);
    let target = drop_payload.target.expect("DropTarget hit");
    assert_eq!(target.node, "drop_slot");
    assert!(core.active_drag().is_none());
    assert!(!core.host_hints(None).dragging);
    assert!(!core.host_hints(None).drag_over_surface);
    assert!(!has_stroke_rect_color(&drop_out.ir, drop_border));
    assert_eq!(core.layout_count(), layouts_after_init);

    // 7. Off-surface drop (3D scene drop): fires inv.drop with over_surface == false and target == None
    core.frame(
        frame_at(40, vec![InputEvent::PointerDown { at: (30.0, 30.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    core.frame(
        frame_at(41, vec![InputEvent::PointerMove { at: (500.0, 420.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let scene_drop = core.frame(
        frame_at(42, vec![InputEvent::PointerUp { at: (500.0, 420.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(scene_drop.outbound.len(), 1);
    assert_eq!(scene_drop.outbound[0].command, "inv.drop");
    let scene_payload = wire::decode_drag_event(&scene_drop.outbound[0].payload).unwrap();
    assert_eq!(scene_payload.phase, DragPhase::Drop);
    assert!(!scene_payload.over_surface);
    assert!(scene_payload.target.is_none());
    assert_eq!(scene_payload.surface_x.get(), 500.0);
    assert_eq!(scene_payload.surface_y.get(), 420.0);
    assert_eq!(core.layout_count(), layouts_after_init, "entire drag suite must execute 0 extra layouts");
}

#[test]
fn scrolled_off_tile_ghost_tracks_pointer_with_zero_placed_and_zero_diagnostics() {
    let mut tile_common = common("tile");
    tile_common.drag = Some(DragConfig {
        payload: lit_text("item_x"),
        hide_off_surface: false,
        threshold_px: NonNegF64::try_new(2.0).unwrap(),
        on_drop: command("drop"),
        ghost_opacity: None, // default 0.85
        on_drag_start: None,
        on_cancel: None,
    });
    let front_badge = Node::Box(BoxNode {
        common: NodeCommon { z_order: Some(lit_number(5.0)), ..common("front_badge") },
        style: abs_style(4.0, 4.0, 12.0, 12.0),
        paint: Paint {
            background: Some(thing_contract::FillPaint::Solid(SolidFill {
                color: ColorVal::Rgba(solid_rgba(255, 220, 40, 255)),
            })),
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
    let back_plate = Node::Box(BoxNode {
        common: NodeCommon { z_order: Some(lit_number(1.0)), ..common("back_plate") },
        style: abs_style(0.0, 0.0, 40.0, 40.0),
        paint: Paint {
            background: Some(thing_contract::FillPaint::Solid(SolidFill {
                color: ColorVal::Rgba(solid_rgba(50, 100, 200, 255)),
            })),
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
    let tile = Node::Box(BoxNode {
        common: tile_common,
        style: sized_style(40.0, 40.0),
        paint: plain_paint(),
        role: Role::Group,
        children: vec![front_badge, back_plate],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let filler = Node::Box(BoxNode {
        common: common("filler"),
        style: sized_style(40.0, 200.0),
        paint: plain_paint(),
        role: Role::Group,
        children: vec![],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let mut scroll_style = sized_style(80.0, 80.0);
    scroll_style.overflow = Overflow::Scroll;
    let scroller = Node::Box(BoxNode {
        common: common("scroller"),
        style: scroll_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![tile, filler],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });

    let document = doc("scroll_ghost", scroller, vec![drag_decl("drop", None)]);
    let mut state = MemState::new();
    let res = resolve(&document, &state, &Limits::default());
    let mut binder = thing_core::bind::Binder::new(Limits::default());
    let mut ledger = thing_core::port::Ledger::new();
    binder.bind(res.tree.unwrap(), &mut state, &mut ledger);
    let tree = binder.tree(&document.record_key()).unwrap();
    let mut measure = FixedMeasure::pixels();
    let laid = thing_core::layout::layout(tree, &thing_core::layout::LayoutFrame { viewport: (200.0, 200.0), scale: 1.0 }, &mut measure).unwrap();

    // Scroll down by 120px so `tile` (y=0..40) is scrolled completely off-screen!
    let mut scroll = ScrollOffsets::default();
    scroll.set("scroller".into(), (0.0, 120.0));
    let session = Session::EMPTY
        .with_dragging(Some("tile"))
        .with_drag_ghost(Some(thing_core::render::DragGhostView {
            source_node: "tile",
            cursor_at: (150.0, 130.0),
            grab_offset: (10.0, 10.0),
            over_surface: false,
            ghost_opacity: 0.85,
            hide_off_surface: false,
        }));
    let rendered = render::render(tree, &laid, &RenderInput { scale: 1.0, viewport: (200.0, 200.0), scroll: &scroll, theme: &Theme::std(), session }, &mut measure);
    assert!(render::validate(&rendered.ir).is_ok());
    assert!(rendered.diagnostics.is_empty(), "{:?}", rendered.diagnostics);
    assert_eq!(rendered.placed.len(), laid.nodes.len(), "ghost pass must add 0 Placed entries");

    // Ghost OpacityPush(0.85) followed by back_plate (z=1) then front_badge (z=5) at (140, 120)!
    let ops = &rendered.ir.ops;
    let ghost_idx = ops
        .iter()
        .position(|op| matches!(op, RenderOp::OpacityPush { alpha } if (alpha - 0.85).abs() < 1e-4))
        .expect("default ghost opacity 0.85");
    let ghost_tail = &ops[ghost_idx..];
    let back_idx = ghost_tail
        .iter()
        .position(|op| matches!(op, RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == solid_rgba(50, 100, 200, 255) && (rect.x - 140.0).abs() < 1e-3 && (rect.y - 120.0).abs() < 1e-3))
        .expect("ghost back_plate at (140, 120)");
    let front_idx = ghost_tail
        .iter()
        .position(|op| matches!(op, RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == solid_rgba(255, 220, 40, 255) && (rect.x - 144.0).abs() < 1e-3 && (rect.y - 124.0).abs() < 1e-3))
        .expect("ghost front_badge at (144, 124)");
    assert!(back_idx < front_idx, "ghost must preserve z_order paint order");
}

#[test]
fn drag_cancel_on_escape_and_reconcile_modal_and_vanish() {
    let mut tile_common = common("tile");
    tile_common.drag = Some(DragConfig {
        payload: ValString::Bind(item_bind("ItemId")),
        hide_off_surface: true,
        threshold_px: NonNegF64::try_new(3.0).unwrap(),
        on_drop: command("inv.drop"),
        ghost_opacity: None,
        on_drag_start: Some(command("inv.start")),
        on_cancel: Some(command("inv.cancel")),
    });
    let tile = Node::Box(BoxNode {
        common: tile_common,
        style: sized_style(50.0, 50.0),
        paint: Paint {
            background: Some(thing_contract::FillPaint::Solid(SolidFill {
                color: ColorVal::Rgba(solid_rgba(80, 80, 100, 255)),
            })),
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
    let modal = Node::Overlay(OverlayNode {
        common: NodeCommon {
            visible: ValBool::Bind(bind_member("ui", "ModalOpen")),
            ..common("modal")
        },
        anchor: Anchor::Viewport,
        modal: true,
        dismiss: command("modal.dismiss"),
        children: vec![Node::Box(BoxNode {
            common: common("modal_card"),
            style: sized_style(100.0, 100.0),
            paint: plain_paint(),
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        })],
    });
    let root = Node::Box(BoxNode {
        common: common("root"),
        style: sized_style(200.0, 200.0),
        paint: plain_paint(),
        role: Role::Group,
        children: vec![
            Node::Repeat(RepeatNode {
                common: common("slots"),
                collection: CollectionSource::Member(bind_member("inv", "Slots")),
                key_member: path(&["SlotId"]),
                template: std::boxed::Box::new(tile),
            }),
            modal,
        ],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let document = doc(
        "cancel",
        root,
        vec![
            drag_decl("inv.start", None),
            drag_decl("inv.drop", None),
            drag_decl("inv.cancel", None),
            empty_decl("modal.dismiss"),
        ],
    );
    let mut state = MemState::new();
    state.put_value(addr("ui"), StateValue::Record(vec![("ModalOpen".into(), StateValue::Bool(false))]));
    state.put_value(
        addr("inv"),
        StateValue::Record(vec![(
            "Slots".into(),
            StateValue::List(vec![StateValue::Record(vec![
                ("SlotId".into(), StateValue::Text("k0".into())),
                ("ItemId".into(), StateValue::Text("gem".into())),
            ])]),
        )]),
    );
    let (mut core, mut ids) = setup_core(&document, &mut state);
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });

    // 1. Escape cancels ItemDrag and emits inv.cancel
    core.frame(
        frame_at(2, vec![InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    core.frame(
        frame_at(3, vec![InputEvent::PointerMove { at: (30.0, 20.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(core.active_drag().is_some());
    let esc_out = core.frame(
        frame_at(4, vec![InputEvent::Key { key: Key::Escape, modifiers: Modifiers::default(), repeat: false }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(core.active_drag().is_none());
    assert!(!core.host_hints(None).dragging);
    assert_eq!(esc_out.outbound.len(), 1);
    assert_eq!(esc_out.outbound[0].command, "inv.cancel");
    let cancel_payload = wire::decode_drag_event(&esc_out.outbound[0].payload).unwrap();
    assert_eq!(cancel_payload.phase, DragPhase::Cancel);
    assert_eq!(cancel_payload.payload, "gem");
    assert!(!cancel_payload.over_surface);

    // 2. Modal opening (pos < floor) during ItemDrag queues QueuedDragCancel (emits inv.cancel, not modal.dismiss)
    core.frame(
        frame_at(5, vec![InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    core.frame(
        frame_at(6, vec![InputEvent::PointerMove { at: (30.0, 20.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    state.put_value(addr("ui"), StateValue::Record(vec![("ModalOpen".into(), StateValue::Bool(true))]));
    let modal_out = core.frame(frame_at(7, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(core.active_drag().is_none());
    assert_eq!(modal_out.outbound.len(), 1);
    assert_eq!(modal_out.outbound[0].command, "inv.cancel");
    assert_eq!(modal_out.outbound[0].source, "tile");
    assert_eq!(modal_out.outbound[0].items, vec!["k0".to_string()]);

    // Close modal again
    state.put_value(addr("ui"), StateValue::Record(vec![("ModalOpen".into(), StateValue::Bool(false))]));
    core.frame(frame_at(8, vec![]), Ports { state: &mut state, ids: &mut ids });

    // 3. Vanishing item from Repeat during ItemDrag queues QueuedDragCancel with preserved source & items
    core.frame(
        frame_at(9, vec![InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    core.frame(
        frame_at(10, vec![InputEvent::PointerMove { at: (30.0, 20.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    state.put_value(
        addr("inv"),
        StateValue::Record(vec![("Slots".into(), StateValue::List(vec![]))]),
    );
    let vanish_out = core.frame(frame_at(11, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(core.active_drag().is_none());
    assert_eq!(vanish_out.outbound.len(), 1);
    assert_eq!(vanish_out.outbound[0].command, "inv.cancel");
    assert_eq!(vanish_out.outbound[0].source, "tile");
    assert_eq!(vanish_out.outbound[0].items, vec!["k0".to_string()]);
}

#[test]
fn drag_validation_and_use_scope_expansion() {
    let port = MemState::new();
    let bad_drag = || DragConfig {
        payload: lit_text("p"),
        hide_off_surface: true,
        threshold_px: NonNegF64::try_new(4.0).unwrap(),
        on_drop: command("drop_ok"),
        ghost_opacity: None,
        on_drag_start: None,
        on_cancel: None,
    };

    // 1. Disallowed node kind (Text) + combined with on_pointer + under HitMode::Ignore + bad commands
    let mut txt_common = common("bad_txt");
    txt_common.drag = Some(bad_drag());
    let mut ptr_drag_common = common("bad_ptr_drag");
    ptr_drag_common.drag = Some(bad_drag());
    let mut ignored_self_common = common("bad_ignored_self");
    ignored_self_common.hit_mode = HitMode::Ignore;
    ignored_self_common.drag = Some(bad_drag());
    let mut ignored_child_common = common("bad_ignored_child");
    ignored_child_common.drag = Some(bad_drag());
    let mut bad_cmd_common = common("bad_cmds");
    bad_cmd_common.drag = Some(DragConfig {
        payload: lit_text("p"),
        hide_off_surface: true,
        threshold_px: NonNegF64::try_new(4.0).unwrap(),
        on_drop: command("drop_confirm"),
        ghost_opacity: None,
        on_drag_start: Some(command("start_empty")),
        on_cancel: Some(command("cancel_missing")),
    });

    let bad_doc = doc(
        "bad",
        boxed(
            "root",
            vec![
                Node::Text(TextNode {
                    common: txt_common,
                    content: lit_text("hi"),
                    style_token: "body".into(),
                    wrap: false,
                    max_lines: None,
                    selectable: false,
                    axes: vec![],
                    features: vec![],
                    palette: None,
                    ellipsis: None,
                    spans: None,
                }),
                Node::Box(BoxNode {
                    common: ptr_drag_common,
                    style: sized_style(20.0, 20.0),
                    paint: plain_paint(),
                    role: Role::Group,
                    children: vec![],
                    on_pointer: Some(command("ptr")),
                    on_wheel: None,
                    tooltip_node: None,
                }),
                Node::Box(BoxNode {
                    common: ignored_self_common,
                    style: sized_style(20.0, 20.0),
                    paint: plain_paint(),
                    role: Role::Group,
                    children: vec![],
                    on_pointer: None,
                    on_wheel: None,
                    tooltip_node: None,
                }),
                Node::Box(BoxNode {
                    common: NodeCommon { hit_mode: HitMode::Ignore, ..common("ign_parent") },
                    style: sized_style(20.0, 20.0),
                    paint: plain_paint(),
                    role: Role::Group,
                    children: vec![Node::Box(BoxNode {
                        common: ignored_child_common,
                        style: sized_style(10.0, 10.0),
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
                Node::Box(BoxNode {
                    common: bad_cmd_common,
                    style: sized_style(20.0, 20.0),
                    paint: plain_paint(),
                    role: Role::Group,
                    children: vec![],
                    on_pointer: None,
                    on_wheel: None,
                    tooltip_node: None,
                }),
                Node::Button(ButtonNode {
                    common: common("bad_btn"),
                    content: vec![],
                    on_activate: command("drop_ok"),
                    enabled: lit_bool(true),
                    active: None,
                    tooltip_node: None,
                    arg: None,
                }),
            ],
        ),
        vec![
            drag_decl("drop_ok", None),
            drag_decl("drop_confirm", Some("Sure?")),
            empty_decl("start_empty"),
            CommandDecl {
                id: "ptr".into(),
                payload_schema: POINTER_EVENT_SCHEMA.into(),
                captures: vec![],
                confirm: None,
            },
        ],
    );
    let res = resolve(&bad_doc, &port, &Limits::default());
    assert!(res.tree.is_none());
    let codes: Vec<(Option<&str>, Code)> = res.diagnostics.iter().map(|d| (d.node.as_deref(), d.code)).collect();
    assert!(codes.contains(&(Some("bad_txt"), Code::InvalidInteraction)), "{codes:?}");
    assert!(codes.contains(&(Some("bad_ptr_drag"), Code::InvalidInteraction)), "{codes:?}");
    assert!(codes.contains(&(Some("bad_ignored_self"), Code::InvalidInteraction)), "{codes:?}");
    assert!(codes.contains(&(Some("bad_ignored_child"), Code::InvalidInteraction)), "{codes:?}");
    assert!(codes.contains(&(Some("bad_cmds"), Code::InvalidInteraction)), "{codes:?}");
    assert!(codes.contains(&(Some("bad_cmds"), Code::UndeclaredCommand)), "{codes:?}");
    assert!(codes.contains(&(Some("bad_btn"), Code::InvalidInteraction)), "{codes:?}");

    // 2. Use / Scope expansion propagates DragConfig + Param command/payload
    let mut comp_port = MemState::new();
    let comp = CompositionDocument {
        publisher: PROVIDER.into(),
        name: seg("card"),
        version: ver(1),
        params: vec![
            ParamDecl { name: "p".into(), kind: ParamKind::Text },
            ParamDecl { name: "drop_cmd".into(), kind: ParamKind::Command },
        ],
        body: Node::Box(BoxNode {
            common: NodeCommon {
                drag: Some(DragConfig {
                    payload: ValString::Param(ParamName { name: "p".into() }),
                    hide_off_surface: true,
                    threshold_px: NonNegF64::try_new(5.0).unwrap(),
                    on_drop: CommandRef::Param(ParamName { name: "drop_cmd".into() }),
                    ghost_opacity: None,
                    on_drag_start: None,
                    on_cancel: None,
                }),
                ..common("body_root")
            },
            style: sized_style(40.0, 40.0),
            paint: plain_paint(),
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        }),
    };
    comp_port.put(PROVIDER, &comp);
    let use_doc = doc(
        "use_drag",
        boxed(
            "root",
            vec![Node::Use(UseNode {
                common: common("card_use"),
                composition: CompositionRef {
                    publisher: PROVIDER.into(),
                    name: seg("card"),
                    version: ver(1),
                },
                args: vec![
                    Arg { name: "p".into(), value: std::boxed::Box::new(ArgValue::Text(TextArg { value: "potion".into() })) },
                    Arg { name: "drop_cmd".into(), value: std::boxed::Box::new(ArgValue::Command(CommandArg { command: command("inv.drop") })) },
                ],
            })],
        ),
        vec![drag_decl("inv.drop", None)],
    );
    let ok_res = resolve(&use_doc, &comp_port, &Limits::default());
    assert!(ok_res.diagnostics.is_empty(), "{:?}", ok_res.diagnostics);
    let resolved_tree = ok_res.tree.unwrap();
    let Node::Box(root_box) = &resolved_tree.document().root else { panic!("root box") };
    let Node::Box(expanded_card) = &root_box.children[0] else { panic!("expanded card") };
    let expanded_drag = expanded_card.common.drag.as_ref().expect("drag expanded");
    assert_eq!(expanded_drag.payload, lit_text("potion"));
    assert_eq!(expanded_drag.on_drop, command("inv.drop"));
}

#[test]
fn pending_drag_cancels_silently_on_cursor_left_focus_loss_escape_reconcile_and_nan_move() {
    let mut tile_common = common("tile");
    tile_common.drag = Some(DragConfig {
        payload: lit_text("orb"),
        hide_off_surface: true,
        threshold_px: NonNegF64::try_new(5.0).unwrap(),
        on_drop: command("inv.drop"),
        ghost_opacity: None,
        on_drag_start: Some(command("inv.start")),
        on_cancel: Some(command("inv.cancel")),
    });
    let tile = Node::Box(BoxNode {
        common: tile_common,
        style: sized_style(50.0, 50.0),
        paint: Paint {
            background: Some(thing_contract::FillPaint::Solid(SolidFill {
                color: ColorVal::Rgba(solid_rgba(80, 120, 160, 255)),
            })),
            ..plain_paint()
        },
        role: Role::Group,
        children: vec![],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let modal = Node::Overlay(OverlayNode {
        common: NodeCommon {
            visible: ValBool::Bind(bind_member("ui", "ModalOpen")),
            ..common("modal")
        },
        anchor: Anchor::Viewport,
        modal: true,
        dismiss: command("modal.dismiss"),
        children: vec![Node::Box(BoxNode {
            common: common("modal_card"),
            style: sized_style(100.0, 100.0),
            paint: plain_paint(),
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        })],
    });
    let root = Node::Box(BoxNode {
        common: common("root"),
        style: sized_style(200.0, 200.0),
        paint: plain_paint(),
        role: Role::Group,
        children: vec![tile, modal],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let document = doc(
        "pending_cancel",
        root,
        vec![
            drag_decl("inv.start", None),
            drag_decl("inv.drop", None),
            drag_decl("inv.cancel", None),
            empty_decl("modal.dismiss"),
        ],
    );
    let mut state = MemState::new();
    state.put_value(addr("ui"), StateValue::Record(vec![("ModalOpen".into(), StateValue::Bool(false))]));
    let (mut core, mut ids) = setup_core(&document, &mut state);
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });

    // 1. PendingDrag -> CursorLeft clears PendingDrag silently; subsequent move past threshold does NOT promote.
    core.frame(
        frame_at(2, vec![InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(core.has_active_press());
    assert!(!core.host_hints(None).dragging);
    let left_out = core.frame(
        frame_at(3, vec![InputEvent::CursorLeft]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(left_out.outbound.is_empty());
    assert!(!core.has_active_press(), "CursorLeft must clear PendingDrag");
    let move_after_left = core.frame(
        frame_at(4, vec![InputEvent::PointerMove { at: (45.0, 20.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(move_after_left.outbound.is_empty());
    assert!(!core.host_hints(None).dragging);
    assert!(core.active_drag().is_none());

    // 2. PendingDrag -> Focus(false) cancels silently.
    core.frame(
        frame_at(5, vec![InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(core.has_active_press());
    let blur_out = core.frame(
        frame_at(6, vec![InputEvent::Focus(false)]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(blur_out.outbound.is_empty());
    assert!(!core.has_active_press());
    core.frame(frame_at(7, vec![InputEvent::Focus(true)]), Ports { state: &mut state, ids: &mut ids });

    // 3. PendingDrag -> Escape cancels silently.
    core.frame(
        frame_at(8, vec![InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(core.has_active_press());
    let esc_out = core.frame(
        frame_at(9, vec![InputEvent::Key { key: Key::Escape, modifiers: Modifiers::default(), repeat: false }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(esc_out.outbound.is_empty());
    assert!(!core.has_active_press());

    // 4. PendingDrag -> NaN PointerMove does NOT promote to ItemDrag.
    core.frame(
        frame_at(10, vec![InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let nan_out = core.frame(
        frame_at(11, vec![InputEvent::PointerMove { at: (f32::NAN, 20.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(nan_out.outbound.is_empty());
    assert!(!core.host_hints(None).dragging, "NaN move must not promote PendingDrag");
    assert!(core.active_drag().is_none());

    // 5. PendingDrag -> reconcile (modal opens, pos < floor) cancels silently without firing on_cancel.
    state.put_value(addr("ui"), StateValue::Record(vec![("ModalOpen".into(), StateValue::Bool(true))]));
    let modal_out = core.frame(frame_at(12, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(modal_out.outbound.is_empty());
    assert!(!core.has_active_press());
}

#[test]
fn item_drag_drop_succeeds_while_confirming_is_open() {
    let mut tile_common = common("tile");
    tile_common.drag = Some(DragConfig {
        payload: lit_text("sword"),
        hide_off_surface: true,
        threshold_px: NonNegF64::try_new(4.0).unwrap(),
        on_drop: command("inv.drop"),
        ghost_opacity: None,
        on_drag_start: Some(command("inv.start")),
        on_cancel: Some(command("inv.cancel")),
    });
    let tile = Node::Box(BoxNode {
        common: tile_common,
        style: sized_style(50.0, 50.0),
        paint: Paint {
            background: Some(thing_contract::FillPaint::Solid(SolidFill {
                color: ColorVal::Rgba(solid_rgba(80, 120, 160, 255)),
            })),
            ..plain_paint()
        },
        role: Role::Group,
        children: vec![],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let confirm_btn = Node::Button(ButtonNode {
        common: common("confirm_btn"),
        content: vec![text("confirm_lbl", "Danger")],
        on_activate: command("danger.op"),
        enabled: lit_bool(true),
        active: None,
        tooltip_node: None,
        arg: None,
    });
    let root = Node::Box(BoxNode {
        common: common("root"),
        style: sized_style(200.0, 200.0),
        paint: plain_paint(),
        role: Role::Group,
        children: vec![tile, confirm_btn],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let document = doc(
        "confirm_drop",
        root,
        vec![
            drag_decl("inv.start", None),
            drag_decl("inv.drop", None),
            drag_decl("inv.cancel", None),
            CommandDecl {
                id: "danger.op".into(),
                payload_schema: EMPTY_PAYLOAD_SCHEMA.into(),
                captures: vec![],
                confirm: Some("Confirm danger?".into()),
            },
        ],
    );
    let mut state = MemState::new();
    let (mut core, mut ids) = setup_core(&document, &mut state);
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });

    // Enter ItemDrag
    core.frame(
        frame_at(2, vec![InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    core.frame(
        frame_at(3, vec![InputEvent::PointerMove { at: (40.0, 20.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(core.active_drag().is_some());

    // Open a confirming dialog while ItemDrag is active
    core.activate(
        Activation { node: "confirm_btn".into(), kind: ActivationKind::Press },
        Timestamp(4),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(core.confirming().is_some());

    // PointerUp during confirming must still complete ItemDrag and emit inv.drop!
    let up_out = core.frame(
        frame_at(5, vec![InputEvent::PointerUp { at: (80.0, 30.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(up_out.outbound.len(), 1);
    assert_eq!(up_out.outbound[0].command, "inv.drop");
    let drop_payload = wire::decode_drag_event(&up_out.outbound[0].payload).unwrap();
    assert_eq!(drop_payload.phase, DragPhase::Drop);
    assert_eq!(drop_payload.payload, "sword");
    assert!(core.active_drag().is_none());
    assert!(core.confirming().is_some(), "drop must leave confirming dialog intact");
}

#[test]
fn disabled_and_busy_button_with_drag_config_refuses_drag() {
    let mut btn_common = common("tile_btn");
    btn_common.drag = Some(DragConfig {
        payload: lit_text("shield"),
        hide_off_surface: true,
        threshold_px: NonNegF64::try_new(4.0).unwrap(),
        on_drop: command("inv.drop"),
        ghost_opacity: None,
        on_drag_start: Some(command("inv.start")),
        on_cancel: Some(command("inv.cancel")),
    });
    let btn = Node::Button(ButtonNode {
        common: btn_common,
        content: vec![Node::Box(BoxNode {
            common: common("plate"),
            style: sized_style(60.0, 60.0),
            paint: Paint {
                background: Some(thing_contract::FillPaint::Solid(SolidFill {
                    color: ColorVal::Rgba(solid_rgba(100, 100, 120, 255)),
                })),
                ..plain_paint()
            },
            role: Role::Group,
            children: vec![text("lbl", "Shield")],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        })],
        on_activate: command("inv.equip"),
        enabled: ValBool::Bind(bind_member("ui", "Enabled")),
        active: None,
        tooltip_node: None,
        arg: None,
    });
    let root = Node::Box(BoxNode {
        common: common("root"),
        style: sized_style(200.0, 200.0),
        paint: plain_paint(),
        role: Role::Group,
        children: vec![btn],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let document = doc(
        "disabled_drag",
        root,
        vec![
            empty_decl("inv.equip"),
            drag_decl("inv.start", None),
            drag_decl("inv.drop", None),
            drag_decl("inv.cancel", None),
        ],
    );
    let mut state = MemState::new();
    state.put_value(addr("ui"), StateValue::Record(vec![("Enabled".into(), StateValue::Bool(false))]));
    let (mut core, mut ids) = setup_core(&document, &mut state);
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });

    // 1. Disabled button (enabled == false): press + move past threshold must NOT drag or activate.
    core.frame(
        frame_at(2, vec![InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let dis_move = core.frame(
        frame_at(3, vec![InputEvent::PointerMove { at: (45.0, 20.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(dis_move.outbound.is_empty());
    assert!(!core.host_hints(None).dragging);
    assert!(core.active_drag().is_none());
    let dis_up = core.frame(
        frame_at(4, vec![InputEvent::PointerUp { at: (45.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(dis_up.outbound.is_empty());

    // 2. Busy button (inv.equip in-flight): press + move past threshold must NOT drag.
    state.put_value(addr("ui"), StateValue::Record(vec![("Enabled".into(), StateValue::Bool(true))]));
    core.frame(frame_at(5, vec![]), Ports { state: &mut state, ids: &mut ids });
    let click_out = core.frame(
        frame_at(6, vec![
            InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            InputEvent::PointerUp { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
        ]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(click_out.outbound.len(), 1);
    assert_eq!(click_out.outbound[0].command, "inv.equip");

    core.frame(
        frame_at(7, vec![InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let busy_move = core.frame(
        frame_at(8, vec![InputEvent::PointerMove { at: (45.0, 20.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(busy_move.outbound.is_empty());
    assert!(!core.host_hints(None).dragging);
    assert!(core.active_drag().is_none());
    core.frame(
        frame_at(9, vec![InputEvent::PointerUp { at: (45.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );

    // 3. Once inv.equip settles, drag works normally.
    state.put(PROVIDER, &CommandResult::completed(&click_out.outbound[0], Seq::first(), None, false, None));
    core.frame(frame_at(10, vec![]), Ports { state: &mut state, ids: &mut ids });
    core.frame(
        frame_at(11, vec![InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let ok_move = core.frame(
        frame_at(12, vec![InputEvent::PointerMove { at: (45.0, 20.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(ok_move.outbound.len(), 1);
    assert_eq!(ok_move.outbound[0].command, "inv.start");
    assert!(core.host_hints(None).dragging);
    assert!(core.active_drag().is_some());
}
