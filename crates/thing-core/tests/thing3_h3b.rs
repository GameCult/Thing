//! Behavioral tests for Thing 3 Cut H3b:
//! - Surface-level `StyleClass` registry + `NodeCommon.style_class` resolution
//! - Exact paint precedence ladder:
//!   `class.base < inline < class.focus < inline.focus < class.hover < inline.hover
//!   < class.selected < inline.selected < class.active < inline.active
//!   < class.dragging < inline.dragging < class.drag_over < inline.drag_over
//!   < class.disabled < inline.disabled`
//! - `nearest_cursor` / `drop_cursor_at` precedence (`state_override -> inline -> class.base`)
//! - `:selected` reactive binding (`Absent` -> `false`, zero Taffy relayouts)
//! - `resolve::validate` diagnostics for empty/duplicate `StyleClass.name` and unknown references
//! - `TextNode.ellipsis` plumbing through `Leaf::Text` and `TextRequest` with `min_content == 0.0`

use std::sync::{Arc, Mutex};

use thing_contract::authoring::{
    Ui, box_, button, col, drag, fr, grid, hex, param, path, px, repeat, rgba, text, use_,
};
use thing_contract::*;
use thing_core::diagnostic::Code;
use thing_core::input::{CursorShape, InputEvent, Key, Modifiers, PointerButton};
use thing_core::layout::{Avail, Constraint, FontId, Glyph, Leaf, Measure, Run, TextLayout, TextLine, TextRequest};
use thing_core::port::{Address, StateValue};
use thing_core::render::{FillPaint, GradientKind as IrGradientKind, RenderOp, validate};
use thing_core::resolve::{Limits, resolve};
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_testkit::build::{path as mpath, seg, ver};
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;

const PROVIDER: &str = "provider.h3b";
const SCHEMA: &str = "gamecult.thing3.test.h3b.v1";
const CMD_PING: &str = "ping";
const CMD_DROP: &str = "drop";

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
        member: mpath(&[member]),
        format: None,
        transform: None,
    }
}

fn rgba_c(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    Rgba {
        r: Channel::try_new(r).unwrap(),
        g: Channel::try_new(g).unwrap(),
        b: Channel::try_new(b).unwrap(),
        a: Channel::try_new(a).unwrap(),
    }
}

fn cref(c: Rgba) -> ColorRef {
    ColorRef::Rgba(c)
}

fn frame_at(ms: i64, events: Vec<InputEvent>) -> FrameInput {
    FrameInput { now: Timestamp(ms), viewport: (400.0, 300.0), scale: 1.0, events }
}

fn setup_core(doc: &SurfaceDocument, state: &mut MemState) -> (Core, SeqIds) {
    state.put(&doc.provider_id, doc);
    let mut core = Core::new(Config::new("renderer.h3b"), Box::new(FixedMeasure::pixels()));
    core.show(doc.provider_id.clone(), doc.record_key());
    (core, SeqIds::new())
}

fn has_solid_bg(ir: &thing_core::render::RenderIr, color: Rgba) -> bool {
    ir.ops
        .iter()
        .any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == color))
}

fn has_rounded_rect_bg(ir: &thing_core::render::RenderIr, color: Rgba, radius_min: f32) -> bool {
    ir.ops.iter().any(|op| {
        matches!(
            op,
            RenderOp::FillRect { fill: FillPaint::Solid(c), radii, .. }
                if *c == color && radii.tl >= radius_min
        )
    })
}

fn has_path_colors(ir: &thing_core::render::RenderIr, fill: Rgba, stroke: Rgba) -> bool {
    ir.ops.iter().any(|op| {
        matches!(
            op,
            RenderOp::Path {
                fill: Some(FillPaint::Solid(f)),
                stroke: Some(_),
                stroke_paint: Some(FillPaint::Solid(sc)),
                ..
            } if *f == fill && *sc == stroke
        )
    })
}

#[test]
fn style_class_and_inline_precedence_ladder() {
    let c_class_base = rgba_c(10, 10, 10, 255);
    let c_inline = rgba_c(20, 20, 20, 255);
    let c_class_focus = rgba_c(30, 30, 30, 255);
    let c_inline_focus = rgba_c(40, 40, 40, 255);
    let c_class_hover = rgba_c(50, 50, 50, 255);
    let c_inline_hover = rgba_c(60, 60, 60, 255);
    let c_class_selected = rgba_c(70, 70, 70, 255);
    let c_inline_selected = rgba_c(80, 80, 80, 255);
    let c_class_active = rgba_c(90, 90, 90, 255);
    let c_inline_active = rgba_c(100, 100, 100, 255);
    let c_class_disabled = rgba_c(110, 110, 110, 255);
    let c_inline_disabled = rgba_c(120, 120, 120, 255);
    let c_path_fill = rgba_c(200, 100, 50, 255);
    let c_path_stroke = rgba_c(50, 200, 100, 255);

    let mut state = MemState::new();
    state.put_value(
        addr("flags"),
        StateValue::Record(vec![
            ("Selected".into(), StateValue::Bool(false)),
            ("Enabled".into(), StateValue::Bool(true)),
        ]),
    );

    // 1. Box proving inline.bg beats class.base.bg while inheriting class.base radius.
    let inline_over_base = box_()
        .id("inline_over_base")
        .size(px(120.0), px(30.0))
        .style_class("ladder")
        .bg(cref(c_inline));

    // 2. Button "b_class": ONLY class interaction overrides + selected/enabled bindings
    //    (proves class.<state> overrides work cleanly without inline overrides).
    let b_class = button(CMD_PING, box_().size(px(120.0), px(32.0)).child(text("C")))
        .id("b_class")
        .style_class("ladder")
        .selected(bind_member("flags", "Selected"))
        .enabled(bind_member("flags", "Enabled"));

    // 3. Button "b_inline": BOTH class and inline interaction overrides
    //    (proves inline.<state> beats class.<state>, while higher state beats lower state).
    let b_inline = button(CMD_PING, box_().size(px(120.0), px(32.0)).child(text("I")))
        .id("b_inline")
        .style_class("ladder")
        .selected(bind_member("flags", "Selected"))
        .enabled(bind_member("flags", "Enabled"))
        .focus(|s| s.bg(cref(c_inline_focus)))
        .hover(|s| s.bg(cref(c_inline_hover)))
        .selected_style(|s| s.bg(cref(c_inline_selected)))
        .active(|s| s.bg(cref(c_inline_active)))
        .disabled(|s| s.bg(cref(c_inline_disabled)));

    // 4. Box & Path inheriting non-bg class.base fields (radius, opacity, path_fill, path_stroke_paint).
    let styled_box = box_()
        .id("styled_box")
        .size(px(60.0), px(30.0))
        .style_class("card_base");

    let mut styled_path = path(30.0, 30.0)
        .id("styled_path")
        .style_class("icon_base")
        .move_to(5.0, 5.0)
        .line_to(25.0, 5.0)
        .line_to(15.0, 25.0)
        .close()
        .stroke(2.0, hex("#010101"))
        .build();
    if let Node::Path(ref mut p) = styled_path {
        p.stroke_paint = None;
    }

    let doc = Ui::surface(PROVIDER, "h3b_ladder", ver(1), "H3b Precedence")
        .command(CMD_PING, EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
        .style_class("ladder", |sc| {
            sc.bg(cref(c_class_base))
                .radius(6.0)
                .focus(|s| s.bg(cref(c_class_focus)))
                .hover(|s| s.bg(cref(c_class_hover)))
                .selected(|s| s.bg(cref(c_class_selected)))
                .active(|s| s.bg(cref(c_class_active)))
                .disabled(|s| s.bg(cref(c_class_disabled)))
        })
        .style_class("card_base", |sc| sc.bg(cref(c_class_base)).radius(10.0).opacity(0.75))
        .style_class("icon_base", |sc| {
            sc.path_fill(cref(c_path_fill)).path_stroke(cref(c_path_stroke))
        })
        .root(
            col()
                .gap(px(8.0))
                .child(inline_over_base)
                .child(b_class)
                .child(b_inline)
                .child(styled_box)
                .child(styled_path),
        )
        .build();

    let (mut core, mut ids) = setup_core(&doc, &mut state);

    // Coordinates:
    // inline_over_base: y in 0..30
    // b_class:          y in 38..70 (center y = 54)
    // b_inline:         y in 78..110 (center y = 94)

    // 1. Resting state: inline.bg beats class.base.bg; b_class & b_inline show class.base.bg; card_base & icon_base inherit base fields.
    let out = core.frame(frame_at(100, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    assert!(has_rounded_rect_bg(&out.ir, c_inline, 5.5), "inline.bg must beat class.base.bg");
    assert!(has_rounded_rect_bg(&out.ir, c_class_base, 9.5));
    assert!(has_path_colors(&out.ir, c_path_fill, c_path_stroke));

    // 2. Focus b_class (1st Tab) -> class.focus beats class.base.
    let out = core.frame(
        frame_at(
            120,
            vec![InputEvent::Key { key: Key::Tab, modifiers: Modifiers::default(), repeat: false }],
        ),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(has_rounded_rect_bg(&out.ir, c_class_focus, 5.5), "class.focus must apply");

    // 2nd Tab focuses b_inline -> inline.focus beats class.focus.
    let out = core.frame(
        frame_at(
            140,
            vec![InputEvent::Key { key: Key::Tab, modifiers: Modifiers::default(), repeat: false }],
        ),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(has_rounded_rect_bg(&out.ir, c_inline_focus, 5.5), "inline.focus must beat class.focus");

    // 3. Hover b_class (y=54) while b_inline remains focused -> b_class shows class.hover; b_inline shows inline.focus.
    let out = core.frame(
        frame_at(160, vec![InputEvent::PointerMove { at: (20.0, 54.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(has_rounded_rect_bg(&out.ir, c_class_hover, 5.5));
    assert!(has_rounded_rect_bg(&out.ir, c_inline_focus, 5.5));

    // Hover b_inline (y=94) while it IS ALSO focused -> inline.hover beats inline.focus!
    let out = core.frame(
        frame_at(180, vec![InputEvent::PointerMove { at: (20.0, 94.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(has_rounded_rect_bg(&out.ir, c_inline_hover, 5.5));
    assert!(!has_rounded_rect_bg(&out.ir, c_inline_focus, 5.5));

    // 4. Enable Selected = true while b_inline is focused + hovered ->
    //    b_class gets class.selected, b_inline gets inline.selected (beats inline.hover!).
    state.put_value(
        addr("flags"),
        StateValue::Record(vec![
            ("Selected".into(), StateValue::Bool(true)),
            ("Enabled".into(), StateValue::Bool(true)),
        ]),
    );
    let out = core.frame(frame_at(200, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(has_rounded_rect_bg(&out.ir, c_class_selected, 5.5));
    assert!(has_rounded_rect_bg(&out.ir, c_inline_selected, 5.5));
    assert!(!has_rounded_rect_bg(&out.ir, c_inline_hover, 5.5));

    // 5. Press mouse down on b_class -> class.active beats class.selected; press on b_inline -> inline.active beats inline.selected.
    let out = core.frame(
        frame_at(
            220,
            vec![
                InputEvent::PointerMove { at: (20.0, 54.0), buttons: 0, modifiers: Modifiers::default() },
                InputEvent::PointerDown { at: (20.0, 54.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        ),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(has_rounded_rect_bg(&out.ir, c_class_active, 5.5));
    let out = core.frame(
        frame_at(
            240,
            vec![
                InputEvent::PointerUp { at: (20.0, 54.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerMove { at: (20.0, 94.0), buttons: 0, modifiers: Modifiers::default() },
                InputEvent::PointerDown { at: (20.0, 94.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        ),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(has_rounded_rect_bg(&out.ir, c_inline_active, 5.5));

    // 6. Set Enabled = false while selected/focused/hovered -> disabled beats selected/hover/focus!
    state.put_value(
        addr("flags"),
        StateValue::Record(vec![
            ("Selected".into(), StateValue::Bool(true)),
            ("Enabled".into(), StateValue::Bool(false)),
        ]),
    );
    let out = core.frame(frame_at(260, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(has_rounded_rect_bg(&out.ir, c_class_disabled, 5.5));
    assert!(has_rounded_rect_bg(&out.ir, c_inline_disabled, 5.5));
}

#[test]
fn style_class_dragging_and_drag_over_precedence() {
    let c_drag_class = rgba_c(15, 120, 200, 255);
    let c_over_class = rgba_c(220, 140, 20, 255);
    let c_over_inline = rgba_c(240, 60, 180, 255);

    let mut state = MemState::new();
    let src_box = box_()
        .id("drag_src")
        .size(px(80.0), px(40.0))
        .style_class("draggable")
        .bg(hex("#111111"))
        .drag(drag("item", CMD_DROP).threshold_px(2.0));

    let target_class_only = box_()
        .id("drop_class")
        .size(px(80.0), px(40.0))
        .style_class("dropzone")
        .bg(hex("#222222"))
        .hit_mode(HitMode::DropTarget);

    let target_inline_override = box_()
        .id("drop_inline")
        .size(px(80.0), px(40.0))
        .style_class("dropzone")
        .bg(hex("#333333"))
        .hit_mode(HitMode::DropTarget)
        .drag_over(|s| s.bg(cref(c_over_inline)).cursor(CursorIcon::EwResize));

    let doc = Ui::surface(PROVIDER, "h3b_dnd", ver(1), "H3b Drag Classes")
        .command(CMD_DROP, DRAG_EVENT_SCHEMA, Vec::<String>::new())
        .style_class("draggable", |sc| {
            sc.dragging(|s| s.bg(cref(c_drag_class)).cursor(CursorIcon::Grabbing))
        })
        .style_class("dropzone", |sc| {
            sc.drag_over(|s| s.bg(cref(c_over_class)).cursor(CursorIcon::Move))
        })
        .root(
            col()
                .gap(px(10.0))
                .child(src_box)
                .child(target_class_only)
                .child(target_inline_override),
        )
        .build();

    let (mut core, mut ids) = setup_core(&doc, &mut state);
    core.frame(frame_at(100, vec![]), Ports { state: &mut state, ids: &mut ids });

    // Start dragging `drag_src` and move over `drop_class` (y in 50..90).
    let out = core.frame(
        frame_at(
            120,
            vec![
                InputEvent::PointerDown { at: (20.0, 20.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerMove { at: (20.0, 70.0), buttons: 1, modifiers: Modifiers::default() },
            ],
        ),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    assert!(has_solid_bg(&out.ir, c_drag_class), "class.dragging bg must apply");
    assert!(has_solid_bg(&out.ir, c_over_class), "class.drag_over bg must apply");
    assert_eq!(core.host_hints(Some((20.0, 70.0))).cursor_shape, CursorShape::Move);

    // Move over `drop_inline` (y in 100..140) -> inline.drag_over beats class.drag_over.
    let out = core.frame(
        frame_at(140, vec![InputEvent::PointerMove { at: (20.0, 120.0), buttons: 1, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(has_solid_bg(&out.ir, c_over_inline), "inline.drag_over must beat class.drag_over");
    assert_eq!(core.host_hints(Some((20.0, 120.0))).cursor_shape, CursorShape::EwResize);
}

#[test]
fn selected_toggle_zero_relayout_and_absent_defaults_false() {
    let c_base = rgba_c(30, 40, 50, 255);
    let c_sel = rgba_c(90, 180, 255, 255);

    let mut state = MemState::new();
    // Initially omit the state record so NodeCommon.selected resolves as Absent -> false.
    let doc = Ui::surface(PROVIDER, "h3b_sel", ver(1), "H3b Selected")
        .command(CMD_PING, EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
        .style_class("pill", |sc| {
            sc.bg(cref(c_base)).radius(4.0).selected(|s| s.bg(cref(c_sel)))
        })
        .root(
            button(CMD_PING, box_().size(px(80.0), px(32.0)).child(text("Tab")))
                .id("tab_btn")
                .style_class("pill")
                .selected(bind_member("tab", "Selected")),
        )
        .build();

    let (mut core, mut ids) = setup_core(&doc, &mut state);
    let out0 = core.frame(frame_at(100, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(has_rounded_rect_bg(&out0.ir, c_base, 3.5));
    assert!(!has_rounded_rect_bg(&out0.ir, c_sel, 3.5));
    let layouts_after_first = core.layout_count();
    assert!(layouts_after_first >= 1);

    // Toggle Selected = true -> switches paint to class.selected without running Taffy layout!
    state.put_value(
        addr("tab"),
        StateValue::Record(vec![("Selected".into(), StateValue::Bool(true))]),
    );
    let out1 = core.frame(frame_at(120, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(has_rounded_rect_bg(&out1.ir, c_sel, 3.5));
    assert_eq!(core.layout_count(), layouts_after_first, ":selected toggle must not relayout");

    // Toggle Selected = false -> returns to class.base without running Taffy layout!
    state.put_value(
        addr("tab"),
        StateValue::Record(vec![("Selected".into(), StateValue::Bool(false))]),
    );
    let out2 = core.frame(frame_at(140, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(has_rounded_rect_bg(&out2.ir, c_base, 3.5));
    assert_eq!(core.layout_count(), layouts_after_first, ":selected clear must not relayout");
}

#[test]
fn nearest_cursor_precedence_and_disabled_suppression() {
    let mut state = MemState::new();
    let child_class_cursor = box_()
        .id("child_class_cursor")
        .size(px(80.0), px(30.0))
        .style_class("cur_base");

    let child_inline_cursor = box_()
        .id("child_inline_cursor")
        .size(px(80.0), px(30.0))
        .style_class("cur_base")
        .cursor(CursorIcon::Crosshair);

    let child_hover_cursor = box_()
        .id("child_hover_cursor")
        .size(px(80.0), px(30.0))
        .style_class("cur_hover")
        .cursor(CursorIcon::Crosshair);

    let child_disabled = button(CMD_PING, box_().size(px(80.0), px(30.0)).child(text("Off")))
        .id("child_disabled")
        .style_class("cur_hover")
        .cursor(CursorIcon::Pointer)
        .enabled(false);

    let doc = Ui::surface(PROVIDER, "h3b_cursor", ver(1), "H3b Cursor")
        .command(CMD_PING, EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
        .style_class("cur_base", |sc| sc.cursor(CursorIcon::EwResize))
        .style_class("cur_hover", |sc| {
            sc.cursor(CursorIcon::EwResize).hover(|s| s.cursor(CursorIcon::Grab))
        })
        .root(
            col()
                .child(child_class_cursor)
                .child(child_inline_cursor)
                .child(child_hover_cursor)
                .child(child_disabled),
        )
        .build();

    let (mut core, mut ids) = setup_core(&doc, &mut state);
    core.frame(frame_at(100, vec![]), Ports { state: &mut state, ids: &mut ids });

    // 1. Class base cursor wins when inline common.cursor is None.
    assert_eq!(core.host_hints(Some((20.0, 15.0))).cursor_shape, CursorShape::EwResize);
    // 2. Inline common.cursor beats class.base.cursor.
    assert_eq!(core.host_hints(Some((20.0, 45.0))).cursor_shape, CursorShape::Crosshair);
    // 3. Hover state override cursor beats inline common.cursor.
    core.frame(
        frame_at(120, vec![InputEvent::PointerMove { at: (20.0, 75.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(core.host_hints(Some((20.0, 75.0))).cursor_shape, CursorShape::Grab);
    // 4. Disabled button suppresses non-disabled hover/inline/base cursors.
    core.frame(
        frame_at(140, vec![InputEvent::PointerMove { at: (20.0, 105.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(core.host_hints(Some((20.0, 105.0))).cursor_shape, CursorShape::Default);
}

#[test]
fn style_class_validation_diagnostics() {
    let state = MemState::new();
    let limits = Limits::default();

    // 1. Unknown style_class reference on node -> Code::StyleValueInvalid.
    let unknown_doc = Ui::surface(PROVIDER, "h3b_unk", ver(1), "Unknown")
        .root(box_().id("b").style_class("missing_class"))
        .build();
    let res = resolve(&unknown_doc, &state, &limits);
    assert!(
        res.diagnostics.iter().any(|d| d.code == Code::StyleValueInvalid && d.detail.contains("missing_class")),
        "expected StyleValueInvalid for unknown style_class, got {:?}",
        res.diagnostics
    );

    // 2. Duplicate StyleClass name -> Code::StyleValueInvalid.
    let dup_doc = Ui::surface(PROVIDER, "h3b_dup", ver(1), "Dup")
        .style_class("dup", |sc| sc.bg(hex("#111111")))
        .style_class("dup", |sc| sc.bg(hex("#222222")))
        .root(box_().id("b").style_class("dup"))
        .build();
    let res = resolve(&dup_doc, &state, &limits);
    assert!(
        res.diagnostics.iter().any(|d| d.code == Code::StyleValueInvalid && d.detail.contains("duplicate")),
        "expected StyleValueInvalid for duplicate style_class, got {:?}",
        res.diagnostics
    );

    // 3. Empty StyleClass name -> Code::StyleValueInvalid.
    let mut empty_doc = Ui::surface(PROVIDER, "h3b_empty", ver(1), "Empty")
        .root(box_().id("b"))
        .build();
    empty_doc.styles = Some(vec![StyleClass {
        name: String::new(),
        base: None,
        states: None,
    }]);
    let res = resolve(&empty_doc, &state, &limits);
    assert!(
        res.diagnostics.iter().any(|d| d.code == Code::StyleValueInvalid && d.detail.contains("empty")),
        "expected StyleValueInvalid for empty style_class name, got {:?}",
        res.diagnostics
    );
}

#[derive(Default)]
struct EllipsisRecordingMeasure {
    seen_min_content_with_ellipsis: Arc<Mutex<Option<(f32, bool)>>>,
    seen_text_requests: Arc<Mutex<Vec<(bool, f32)>>>,
}

impl Measure for EllipsisRecordingMeasure {
    fn measure(&mut self, leaf: &Leaf, constraint: Constraint) -> (f32, f32) {
        if let Leaf::Text { content, ellipsis, .. } = leaf {
            let text_len = match content {
                thing_core::bind::Bound::Text(s) => s.chars().count() as f32,
                _ => 0.0,
            };
            let max_w = text_len * 8.0;
            if *ellipsis && matches!(constraint.available[0], Avail::MinContent) {
                *self.seen_min_content_with_ellipsis.lock().unwrap() = Some((0.0, *ellipsis));
                return (0.0, 16.0);
            }
            if let Some(k) = constraint.known[0] {
                return (k.min(max_w), 16.0);
            }
            if let Avail::Definite(w) = constraint.available[0] {
                return (if *ellipsis { max_w.min(w) } else { max_w }, 16.0);
            }
            return (max_w, 16.0);
        }
        FixedMeasure::pixels().measure(leaf, constraint)
    }

    fn text(&mut self, request: &TextRequest, width: f32) -> TextLayout {
        self.seen_text_requests.lock().unwrap().push((request.ellipsis, width));
        let mut glyphs = Vec::new();
        let cap = (width / 8.0).floor().max(0.0) as usize;
        let chars: Vec<char> = request.text.chars().collect();
        if request.ellipsis && chars.len() > cap && cap >= 1 {
            for (i, ch) in chars.iter().take(cap - 1).enumerate() {
                glyphs.push(Glyph { id: *ch as u32, x: i as f32 * 8.0, y: 12.0 });
            }
            glyphs.push(Glyph { id: '…' as u32, x: (cap - 1) as f32 * 8.0, y: 12.0 });
        } else {
            for (i, ch) in chars.iter().enumerate() {
                glyphs.push(Glyph { id: *ch as u32, x: i as f32 * 8.0, y: 12.0 });
            }
        }
        TextLayout {
            lines: vec![TextLine {
                y: 0.0,
                height: 16.0,
                runs: vec![Run::Glyphs { font: FontId(0), size: 14.0, axes: None, glyphs, synth: 0, span_index: None }],
                source: (0, request.text.len() as u32),
                stops: Vec::new(),
                spans: Vec::new(),
            }],
        }
    }
}

#[test]
fn text_ellipsis_plumbing_and_bounded_grid_column() {
    let min_rec = Arc::new(Mutex::new(None));
    let req_rec = Arc::new(Mutex::new(Vec::new()));
    let measure = EllipsisRecordingMeasure {
        seen_min_content_with_ellipsis: Arc::clone(&min_rec),
        seen_text_requests: Arc::clone(&req_rec),
    };

    let mut state = MemState::new();
    let doc = Ui::surface(PROVIDER, "h3b_ellipsis", ver(1), "H3b Ellipsis")
        .root(
            grid()
                .grid_columns(vec![fr(1.0)])
                .width(px(120.0))
                .overflow(Overflow::Clip)
                .child(
                    text("this_is_a_very_long_single_line_text_exceeding_120px")
                        .id("ellip_txt")
                        .wrap(false)
                        .max_lines(1)
                        .ellipsis(true),
                ),
        )
        .build();
    state.put(&doc.provider_id, &doc);
    let mut core = Core::new(Config::new("renderer.h3b"), Box::new(measure));
    core.show(doc.provider_id.clone(), doc.record_key());
    let mut ids = SeqIds::new();
    let out = core.frame(frame_at(100, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(validate(&out.ir), Ok(()));
    assert_eq!(*min_rec.lock().unwrap(), Some((0.0, true)));
    let reqs = req_rec.lock().unwrap();
    assert!(!reqs.is_empty());
    assert!(reqs.iter().all(|&(el, w)| el && w <= 120.0 + 0.01), "requests={reqs:?}");
    let text_glyph_ids: Vec<u32> = out
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::Text { run: thing_core::render::TextRunRef::Glyphs { glyphs, .. }, .. } => {
                Some(out.ir.glyphs(*glyphs).unwrap_or(&[]).iter().map(|g| g.id).collect::<Vec<_>>())
            }
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(text_glyph_ids.last().copied(), Some('…' as u32));
}

#[test]
fn drag_ghost_inherits_style_class_base_opacity_and_text_color() {
    let c_ghost_text = rgba_c(210, 80, 90, 255);
    let mut state = MemState::new();

    let src = box_()
        .id("ghost_src")
        .size(px(80.0), px(32.0))
        .style_class("ghost_cls")
        .bg(hex("#202030"))
        .drag(drag("item", CMD_DROP).threshold_px(2.0))
        .child(text("ghost").id("ghost_lbl"));

    let doc = Ui::surface(PROVIDER, "h3b_ghost", ver(1), "H3b Ghost StyleClass")
        .command(CMD_DROP, DRAG_EVENT_SCHEMA, Vec::<String>::new())
        .style_class("ghost_cls", |sc| {
            sc.opacity(0.5).text_color(cref(c_ghost_text))
        })
        .root(col().size(px(300.0), px(200.0)).child(src))
        .build();

    let (mut core, mut ids) = setup_core(&doc, &mut state);
    let base_out = core.frame(frame_at(100, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(base_out.diagnostics.is_empty(), "{:?}", base_out.diagnostics);
    let base_ops_len = base_out.ir.ops.len();

    let drag_out = core.frame(
        frame_at(
            120,
            vec![
                InputEvent::PointerDown { at: (20.0, 16.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerMove { at: (60.0, 60.0), buttons: 1, modifiers: Modifiers::default() },
            ],
        ),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(drag_out.diagnostics.is_empty(), "{:?}", drag_out.diagnostics);
    assert_eq!(validate(&drag_out.ir), Ok(()));
    assert!(
        drag_out.ir.ops.len() > base_ops_len,
        "expected ghost pass ops appended after main tree"
    );
    let ghost_ops = &drag_out.ir.ops[base_ops_len..];
    assert!(
        ghost_ops
            .iter()
            .any(|op| matches!(op, RenderOp::OpacityPush { alpha } if (*alpha - 0.5).abs() < 1e-4)),
        "ghost pass must inherit StyleClass.base opacity 0.5; ghost_ops={ghost_ops:?}"
    );
    assert!(
        ghost_ops
            .iter()
            .any(|op| matches!(op, RenderOp::Text { color, .. } if *color == c_ghost_text)),
        "ghost pass child text must inherit StyleClass.base text_color; ghost_ops={ghost_ops:?}"
    );
}

#[test]
fn unknown_style_class_detected_inside_repeat_and_tooltip_node() {
    let state = MemState::new();
    let limits = Limits::default();

    let rep_doc = Ui::surface(PROVIDER, "h3b_unk_rep", ver(1), "Unknown Repeat")
        .root(
            repeat(
                CollectionSource::Records(RecordsSource {
                    provider: Some(PROVIDER.into()),
                    schema: SCHEMA.into(),
                    key_prefix: "row:".into(),
                }),
                mpath(&["Id"]),
                box_().id("row_item").style_class("missing_repeat"),
            )
            .id("rep"),
        )
        .build();
    let rep_res = resolve(&rep_doc, &state, &limits);
    assert!(
        rep_res.diagnostics.iter().any(|d| d.code == Code::StyleValueInvalid && d.detail.contains("missing_repeat")),
        "expected StyleValueInvalid inside Repeat.template, got {:?}",
        rep_res.diagnostics
    );

    let tip_doc = Ui::surface(PROVIDER, "h3b_unk_tip", ver(1), "Unknown Tooltip")
        .root(
            box_()
                .id("host")
                .size(px(40.0), px(40.0))
                .tooltip_node(box_().id("tip_box").style_class("missing_tip")),
        )
        .build();
    let tip_res = resolve(&tip_doc, &state, &limits);
    assert!(
        tip_res.diagnostics.iter().any(|d| d.code == Code::StyleValueInvalid && d.detail.contains("missing_tip")),
        "expected StyleValueInvalid inside tooltip_node, got {:?}",
        tip_res.diagnostics
    );
}

#[test]
fn use_composition_propagates_selected_style_class_and_ellipsis() {
    let c_base = rgba_c(25, 35, 45, 255);
    let c_sel = rgba_c(85, 175, 245, 255);
    let mut state = MemState::new();
    state.put_value(
        addr("use_state"),
        StateValue::Record(vec![("Sel".into(), StateValue::Bool(false))]),
    );

    let comp = Ui::composition(PROVIDER, "pill_comp", ver(1))
        .param("cmd", ParamKind::Command)
        .param("sel", ParamKind::Bool)
        .body(
            col().id("wrap").child(
                button(
                    param("cmd"),
                    box_().size(px(80.0), px(30.0)).child(
                        text("CompEllipsis")
                            .id("inner_txt")
                            .wrap(false)
                            .max_lines(1)
                            .ellipsis(true),
                    ),
                )
                .id("inner_btn")
                .style_class("use_pill")
                .selected(param("sel")),
            ),
        )
        .build();
    state.put(PROVIDER, &comp);

    let doc = Ui::surface(PROVIDER, "h3b_use", ver(1), "H3b Use")
        .command(CMD_PING, EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
        .style_class("use_pill", |sc| {
            sc.bg(cref(c_base)).radius(4.0).selected(|s| s.bg(cref(c_sel)))
        })
        .root(
            use_(
                CompositionRef {
                    publisher: PROVIDER.into(),
                    name: seg("pill_comp"),
                    version: ver(1),
                },
                [],
            )
            .id("u1")
            .style_class("use_pill")
            .selected(bind_member("use_state", "Sel"))
            .arg(
                "cmd",
                ArgValue::Command(CommandArg {
                    command: CommandRef::Id(CommandIdRef { id: CMD_PING.into() }),
                }),
            )
            .arg("sel", ArgValue::Bool(BoolArg { value: true })),
        )
        .build();

    let resolved = resolve(&doc, &state, &Limits::default());
    assert!(resolved.diagnostics.is_empty(), "{:?}", resolved.diagnostics);
    let tree = resolved.tree.expect("resolved");
    let Node::Box(root_box) = &tree.document().root else {
        panic!("expected expanded Box root, got {:?}", tree.document().root);
    };
    assert_eq!(root_box.common.style_class.as_deref(), Some("use_pill"));
    assert!(root_box.common.selected.is_some());
    let Node::Button(inner_btn) = &root_box.children[0] else {
        panic!("expected expanded Button child");
    };
    assert_eq!(inner_btn.common.style_class.as_deref(), Some("use_pill"));
    assert_eq!(
        inner_btn.common.selected,
        Some(ValBool::Const(ValBoolConst { value: true }))
    );
    let Node::Box(btn_box) = &inner_btn.content[0] else {
        panic!("expected Button inner Box");
    };
    assert!(matches!(&btn_box.children[0], Node::Text(t) if t.ellipsis == Some(true)));

    // Also verify runtime :selected binding on the Use root container toggles paint with zero relayout.
    let (mut core, mut ids) = setup_core(&doc, &mut state);
    let out0 = core.frame(frame_at(100, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(has_rounded_rect_bg(&out0.ir, c_sel, 3.5));
    let layouts = core.layout_count();

    state.put_value(
        addr("use_state"),
        StateValue::Record(vec![("Sel".into(), StateValue::Bool(true))]),
    );
    let out1 = core.frame(frame_at(120, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(has_rounded_rect_bg(&out1.ir, c_sel, 3.5));
    assert_eq!(core.layout_count(), layouts);
}

#[test]
fn style_class_base_object_bounding_box_gradient() {
    let mut state = MemState::new();
    let fin = |v: f64| FiniteF64::try_new(v).unwrap();
    let grad = StaticFillPaint::Gradient(StaticGradient {
        gradient_kind: GradientKind::Linear(LinearGradient {
            start_x: fin(0.0),
            start_y: fin(0.0),
            end_x: fin(1.0),
            end_y: fin(1.0),
            units: None,
        }),
        stops: vec![
            StaticGradientStop { offset: fin(0.0), color: rgba(10, 20, 30, 255) },
            StaticGradientStop { offset: fin(1.0), color: rgba(100, 120, 140, 255) },
        ],
    });

    let doc = Ui::surface(PROVIDER, "h3b_grad", ver(1), "H3b OBB Gradient")
        .style_class("obb_card", |sc| sc.bg(grad))
        .root(box_().id("gbox").size(px(200.0), px(50.0)).style_class("obb_card"))
        .build();

    let (mut core, mut ids) = setup_core(&doc, &mut state);
    let out = core.frame(frame_at(100, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    assert_eq!(validate(&out.ir), Ok(()));

    let kind = out
        .ir
        .ops
        .iter()
        .find_map(|op| match *op {
            RenderOp::FillRect { fill: FillPaint::Gradient(g_idx), .. } => {
                Some(out.ir.gradient(g_idx).unwrap().kind)
            }
            _ => None,
        })
        .expect("expected FillRect with Gradient from StyleClass.base");
    assert_eq!(
        kind,
        IrGradientKind::Linear { start: (0.0, 0.0), end: (200.0, 50.0) }
    );
}
