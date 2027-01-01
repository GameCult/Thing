//! Render: the command list, clips, scroll, overlays, theme and the text seam. `THING_BLESS=1`
//! rewrites the `render-*` goldens through `golden::check`; any other run compares.

use std::path::PathBuf;

use thing_contract::*;
use thing_core::bind::{Binder, BoundTree};
use thing_core::command::{Activation, ActivationKind, Commands, Mark, NodeStates};
use thing_core::diagnostic::Code;
use thing_core::input::{Drafts, InputEvent, Key, Modifiers};
use thing_core::layout::{FontAxis, FontFeature, FontId, FontTag, LaidTree, LayoutFrame, Measure, layout};
use thing_core::port::{Address, Change, Entry, Ledger, Record};
use thing_core::render::{
    Affine2D, CornerRadii, DropShadow, FillPaint, FocusView, Gradient, GradientKind, GradientStop,
    IrIndex, IrSpan, PathOp, Placed, RenderInput, RenderIr, RenderIrError, RenderOp, Rendered,
    ScrollOffsets, Session, StrokeCap, StrokeJoin, StrokeStyle, TextRunRef, balanced, clamp, render,
    validate,
};
use thing_core::resolve::{Limits, resolve};
use thing_core::theme::{TextStyle, Theme};
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_testkit::build::*;
use thing_testkit::fixture::Fixture;
use thing_testkit::golden;
use thing_testkit::ids::SeqIds;
use thing_testkit::mem_state::MemState;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::state;

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens")
}

fn frame(w: f32, h: f32, scale: f32) -> LayoutFrame {
    LayoutFrame { viewport: (w, h), scale }
}

fn pixels(scale: f32) -> LayoutFrame {
    frame(800.0, 600.0, scale)
}

fn bind(state: &mut MemState, document: &SurfaceDocument) -> Result<BoundTree, Code> {
    let limits = Limits::default();
    let resolution = resolve(document, state, &limits);
    let Some(tree) = resolution.tree else {
        return Err(resolution.diagnostics.iter().find(|d| d.code.refuses_document()).map(|d| d.code).expect("a refusal"));
    };
    let mut binder = Binder::new(limits);
    binder.bind(tree, state, &mut Ledger::new());
    Ok(binder.tree(&document.record_key()).expect("bound").clone())
}

fn measure(_frame: &LayoutFrame) -> Box<dyn Measure> {
    Box::new(FixedMeasure::pixels())
}

fn input<'a>(frame: &LayoutFrame, scroll: &'a ScrollOffsets, theme: &'a Theme) -> RenderInput<'a> {
    RenderInput { scale: frame.scale, viewport: frame.viewport, scroll, theme, session: Session::EMPTY }
}

fn draw(tree: &BoundTree, frame: &LayoutFrame, scroll: &ScrollOffsets) -> (LaidTree, Rendered) {
    let laid = layout(tree, frame, &mut *measure(frame)).unwrap();
    let rendered = render(tree, &laid, &input(frame, scroll, &Theme::std()), &mut *measure(frame));
    (laid, rendered)
}

fn surface_of(root: Node) -> SurfaceDocument {
    SurfaceDocument {
        provider_id: "provider.render".into(),
        label: seg("inline"),
        version: ver(1),
        title: "inline".into(),
        root,
        commands: vec![CommandDecl { id: "dismiss".into(), payload_schema: "gamecult.thing3.test.dismiss.v1".into(), captures: vec![], confirm: None }],
        shortcuts: vec![],
        styles: None,
    }
}

fn inline(root: Node, frame: &LayoutFrame, scroll: &ScrollOffsets) -> (LaidTree, Rendered) {
    let tree = bind(&mut MemState::new(), &surface_of(root)).expect("resolves");
    draw(&tree, frame, scroll)
}

// ---- the text form -----------------------------------------------------------------------

fn hex(c: &Rgba) -> String {
    format!("#{:02x}{:02x}{:02x}{:02x}", c.r.get(), c.g.get(), c.b.get(), c.a.get())
}

fn rect_text(r: &thing_core::layout::Rect) -> String {
    format!("{} {} {} {}", r.x, r.y, r.w, r.h)
}

fn points(points: &[(f32, f32)]) -> String {
    points.iter().map(|(x, y)| format!("{x},{y}")).collect::<Vec<_>>().join(" ")
}

fn line(ir: &RenderIr, op: &RenderOp) -> String {
    let fill_text = |fill: &FillPaint| match fill {
        FillPaint::Solid(c) => hex(c),
        FillPaint::Gradient(idx) => format!("grad{}", idx.index),
    };
    match op {
        RenderOp::FillRect { rect, radii, fill, .. } => format!("fill {} r{} {}", rect_text(rect), radii.tl, fill_text(fill)),
        RenderOp::StrokeRect { rect, radii, width, fill, .. } => format!("stroke {} r{} w{width} {}", rect_text(rect), radii.tl, fill_text(fill)),
        RenderOp::Text { origin, run, color, .. } => match run {
            TextRunRef::Glyphs { font, size, glyphs, .. } => {
                let glyphs: Vec<String> = ir.glyphs(*glyphs).unwrap().iter().map(|g| format!("{}@{},{}", g.id, g.x, g.y)).collect();
                format!("text {} {} {} font{} size{size} [{}]", origin.0, origin.1, hex(color), font.0, glyphs.join(" "))
            }
        },
        RenderOp::Image { rect, uri, alt } => {
            format!("image {} {:?} {:?}", rect_text(rect), ir.str(*uri).unwrap(), ir.str(*alt).unwrap())
        }
        RenderOp::ClipPush { rect, radii } => format!("clip-push {} r{}", rect_text(rect), radii.tl),
        RenderOp::ClipPop => "clip-pop".to_string(),
        RenderOp::Polyline { points: p, width, color, .. } => {
            format!("polyline w{width} {} {}", hex(color), points(ir.points(*p).unwrap()))
        }
        RenderOp::Polygon { points: p, fill } => format!("polygon {} {}", fill_text(fill), points(ir.points(*p).unwrap())),
        RenderOp::Embed { rect, slot_kind, slot_id } => {
            format!("embed {} {:?} {:?}", rect_text(rect), ir.str(*slot_kind).unwrap(), ir.str(*slot_id).unwrap())
        }
        RenderOp::Path { .. } => "path".to_string(),
        RenderOp::TransformPush { .. } => "transform-push".to_string(),
        RenderOp::TransformPop => "transform-pop".to_string(),
        RenderOp::OpacityPush { alpha } => format!("opacity-push {alpha}"),
        RenderOp::OpacityPop => "opacity-pop".to_string(),
    }
}

fn text_form(rendered: &Rendered) -> String {
    let mut out = String::new();
    for op in &rendered.ir.ops {
        out += &line(&rendered.ir, op);
        out += "\n";
    }
    for d in &rendered.diagnostics {
        out += &format!("diagnostic {:?} {} {}\n", d.code, d.node.as_ref().map_or("-", |n| n.as_str()), d.detail);
    }
    out
}

// ---- fixtures ----------------------------------------------------------------------------

/// Every surface of a fixture, bound under the fixture's state script and rendered.
fn fixture_runs(fixture: Fixture, frame: &LayoutFrame, scroll: &ScrollOffsets) -> Vec<(String, Result<Rendered, Code>)> {
    stacker::grow(16 * 1024 * 1024, || {
        let set = fixture.load();
        let mut state = MemState::from_fixture(fixture);
        state::script(fixture, &mut state);
        set.surfaces
            .iter()
            .map(|document| (document.record_key(), bind(&mut state, document).map(|tree| draw(&tree, frame, scroll).1)))
            .collect()
    })
}

fn fixture_text(fixture: Fixture, frame: &LayoutFrame, scroll: &ScrollOffsets) -> String {
    let mut out = String::new();
    for (key, run) in fixture_runs(fixture, frame, scroll) {
        match run {
            Ok(rendered) => {
                out += &format!("surface {key} viewport {}x{} scale {} pixels\n", frame.viewport.0, frame.viewport.1, frame.scale);
                assert!(balanced(&rendered.ir), "{key}: clips are balanced");
                out += &text_form(&rendered);
            }
            Err(code) => out += &format!("surface {key} refused {code:?}\n"),
        }
    }
    out
}

fn stem(fixture: Fixture) -> String {
    fixture.file_name().trim_end_matches(".surface.cc").to_string()
}

fn check(fixture: Fixture, suffix: &str, frame: &LayoutFrame, scroll: &ScrollOffsets) {
    let text = fixture_text(fixture, frame, scroll);
    golden::check(&golden_dir(), &format!("render-{}{suffix}.txt", stem(fixture)), text.as_bytes());
}

fn scrolled(node: &str, offset: (f32, f32)) -> ScrollOffsets {
    let mut scroll = ScrollOffsets::default();
    scroll.set(nid(node), offset);
    scroll
}

#[test]
fn goldens() {
    let none = ScrollOffsets::default();
    for fixture in Fixture::ALL {
        check(fixture, "", &pixels(1.0), &none);
    }
    check(Fixture::F05ModalOverlay, "-scale1.5", &pixels(1.5), &none);
    check(Fixture::F06ScrollList, "-scale1.5", &pixels(1.5), &none);
    check(Fixture::F06ScrollList, "-scroll1000", &pixels(1.0), &scrolled("root", (0.0, 1000.0)));
}

#[test]
fn determinism() {
    let none = ScrollOffsets::default();
    for fixture in Fixture::ALL {
        for frame in [pixels(1.0), pixels(1.5)] {
            let first = fixture_runs(fixture, &frame, &none);
            let second = fixture_runs(fixture, &frame, &none);
            let fresh = std::thread::spawn({
                let none = none.clone();
                move || fixture_runs(fixture, &frame, &none)
            })
            .join()
            .unwrap();
            assert_eq!(first, second, "{fixture:?} twice (a second bind of unchanged state included)");
            assert_eq!(format!("{first:?}"), format!("{fresh:?}"), "{fixture:?} on a fresh thread");
        }
    }
}

// ---- inline trees ------------------------------------------------------------------------

fn plain() -> BoxStyle {
    let zero = || px(0.0);
    let auto = || size2(DimensionVal::Auto, DimensionVal::Auto);
    BoxStyle {
        display: Display::Flex,
        direction: Direction::Row,
        wrap: FlexWrap::NoWrap,
        gap: size2(zero(), zero()),
        padding: edges(zero()),
        margin: edges(zero()),
        size: auto(),
        min_size: auto(),
        max_size: auto(),
        position: Position::Relative,
        inset: inset_none(),
        overflow: Overflow::Visible,
        align_items: ItemAlign::Stretch,
        align_self: ItemAlign::Auto,
        align_content: ContentAlign::Auto,
        justify_content: ContentAlign::Auto,
        grow: non_neg(0.0),
        shrink: non_neg(1.0),
        basis: DimensionVal::Auto,
        grid_columns: vec![],
        grid_rows: vec![],
        grid_auto_flow: GridAutoFlow::Row,
        grid_auto_rows: DimensionVal::Auto,
        grid_auto_fill_min: DimensionVal::Auto,
        grid_column_span: count(0),
        grid_row_span: count(0),
    }
}

fn sized(w: f64, h: f64) -> BoxStyle {
    BoxStyle { size: size2(px(w), px(h)), ..plain() }
}

fn bx(id: &str, style: BoxStyle, paint: Paint, children: Vec<Node>) -> Node {
    Node::Box(BoxNode { common: common(id), style, paint, role: Role::Group, children, on_pointer: None, on_wheel: None, tooltip_node: None })
}

fn flat(id: &str, style: BoxStyle, children: Vec<Node>) -> Node {
    bx(id, style, plain_paint(), children)
}

fn filled(color: &str) -> Paint {
    Paint {
        background: Some(solid(ColorVal::Token(ThemeToken { name: color.into() }))),
        border: None,
        radii: radii(0.0),
        shadow: None,
    }
}

fn embed(id: &str, w: f64, h: f64) -> Node {
    Node::Embed(EmbedNode { common: common(id), slot_kind: "k".into(), slot_id: id.into(), width: non_neg(w), height: non_neg(h) })
}

fn overlay(id: &str, anchor: Anchor, modal: bool, children: Vec<Node>) -> Node {
    Node::Overlay(OverlayNode { common: common(id), anchor, modal, dismiss: command("dismiss"), children })
}

fn at(node: &str) -> Anchor {
    Anchor::Node(AnchorNode { node: nid(node) })
}

fn placed<'a>(rendered: &'a Rendered, id: &str) -> &'a Placed {
    rendered.placed.iter().find(|p| p.id.as_str() == id).unwrap_or_else(|| panic!("no node {id}"))
}

fn xywh(p: &Placed) -> (f32, f32, f32, f32) {
    (p.rect.x, p.rect.y, p.rect.w, p.rect.h)
}

/// Clip depth after each command.
fn depths(ops: &[RenderOp]) -> Vec<usize> {
    let mut depth = 0usize;
    ops
        .iter()
        .map(|c| {
            match c {
                RenderOp::ClipPush { .. } => depth += 1,
                RenderOp::ClipPop => depth -= 1,
                _ => {}
            }
            depth
        })
        .collect()
}

fn fills(rendered: &Rendered) -> Vec<(f32, f32, f32, f32)> {
    rendered
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::FillRect { rect, .. } => Some((rect.x, rect.y, rect.w, rect.h)),
            _ => None,
        })
        .collect()
}

#[test]
fn balance_is_judged_on_the_sequence() {
    let push = || RenderOp::ClipPush { rect: thing_core::layout::Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 }, radii: CornerRadii::ZERO };
    let ir_of = |ops: Vec<RenderOp>| RenderIr { ops, ..RenderIr::default() };
    assert!(balanced(&ir_of(vec![])));
    assert!(balanced(&ir_of(vec![push(), push(), RenderOp::ClipPop, RenderOp::ClipPop])));
    assert!(!balanced(&ir_of(vec![push()])));
    assert!(!balanced(&ir_of(vec![RenderOp::ClipPop])));
    assert!(!balanced(&ir_of(vec![RenderOp::ClipPop, push()])));
    assert!(!balanced(&ir_of(vec![push(), RenderOp::ClipPop, RenderOp::ClipPop])));
}

#[test]
fn a_clip_closes_before_its_sibling_and_scrollbars_follow_it() {
    let pane = |id: &str| flat(id, BoxStyle { overflow: Overflow::Clip, ..sized(50.0, 20.0) }, vec![embed(&format!("{id}-e"), 10.0, 10.0)]);
    let root = flat("root", plain(), vec![pane("a"), pane("b")]);
    let (_, rendered) = inline(root, &pixels(1.0), &ScrollOffsets::default());
    let kinds: Vec<&str> = rendered
        .ir
        .ops
        .iter()
        .map(|c| match c {
            RenderOp::ClipPush { .. } => "push",
            RenderOp::ClipPop => "pop",
            RenderOp::Embed { .. } => "embed",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["push", "embed", "pop", "push", "embed", "pop"]);
}

#[test]
fn scroll_translates_descendants_and_never_the_scroll_node() {
    let pane = bx("pane", BoxStyle { overflow: Overflow::Scroll, direction: Direction::Column, ..sized(100.0, 50.0) }, filled("thing.surface"), vec![
        embed("top", 10.0, 30.0),
        embed("mid", 10.0, 30.0),
        embed("low", 10.0, 300.0),
    ]);
    let root = flat("root", plain(), vec![pane]);
    for scale in [1.0f32, 1.5] {
        let frame = pixels(scale);
        let (laid, at0) = inline(root.clone(), &frame, &ScrollOffsets::default());
        let max = laid.nodes.iter().find(|n| n.id.as_str() == "pane").unwrap().max_scroll.unwrap();
        assert!(max.1 > 100.0);
        let device = 40.0;
        let (_, moved) = inline(root.clone(), &frame, &scrolled("pane", (0.0, device)));
        assert_eq!(xywh(placed(&moved, "pane")), xywh(placed(&at0, "pane")), "the scroll node stays");
        for id in ["top", "mid", "low"] {
            let (before, after) = (placed(&at0, id).rect, placed(&moved, id).rect);
            assert!((after.y - (before.y - device / scale)).abs() < 1e-3, "{id} at scale {scale}");
            assert_eq!((after.x, after.w, after.h), (before.x, before.w, before.h));
        }
        // Its background is the same fill, drawn first; the thumb is the one that moved.
        assert_eq!(fills(&at0)[0], fills(&moved)[0]);
        assert_ne!(fills(&at0)[1], fills(&moved)[1], "the thumb follows the offset");
        // An offset past max_scroll clamps, and an absent or non-scroll id is ignored.
        let (_, past) = inline(root.clone(), &frame, &scrolled("pane", (0.0, 1e9)));
        let (_, exact) = inline(root.clone(), &frame, &scrolled("pane", (0.0, max.1)));
        assert_eq!(past, exact);
        let (_, other) = inline(root.clone(), &frame, &scrolled("nowhere", (0.0, 40.0)));
        assert_eq!(other, at0);
        let (_, neg) = inline(root.clone(), &frame, &scrolled("pane", (-50.0, -50.0)));
        assert_eq!(neg, at0);
    }
}

#[test]
fn a_row_scrolled_out_is_not_visible() {
    let pane = flat("pane", BoxStyle { overflow: Overflow::Scroll, direction: Direction::Column, ..sized(100.0, 50.0) }, vec![
        embed("top", 10.0, 30.0),
        embed("mid", 10.0, 30.0),
        embed("low", 10.0, 300.0),
    ]);
    let root = flat("root", plain(), vec![pane]);
    let (_, rendered) = inline(root, &pixels(1.0), &scrolled("pane", (0.0, 100.0)));
    assert_eq!(placed(&rendered, "top").visible, None);
    assert_eq!(placed(&rendered, "mid").visible, None);
    assert!(placed(&rendered, "low").visible.is_some());
    assert!(placed(&rendered, "pane").visible.is_some());
    // Half in view: cut by the pane's padding box.
    let (_, half) = inline(
        flat("root", plain(), vec![flat("pane", BoxStyle { overflow: Overflow::Scroll, direction: Direction::Column, ..sized(100.0, 50.0) }, vec![embed("top", 10.0, 30.0), embed("low", 10.0, 300.0)])]),
        &pixels(1.0),
        &scrolled("pane", (0.0, 20.0)),
    );
    let visible = placed(&half, "top").visible.unwrap();
    assert_eq!((visible.y, visible.h), (0.0, 10.0));
}

#[test]
fn clamp_holds_both_ends_and_refuses_nan() {
    assert_eq!(clamp((5.0, 5.0), (10.0, 10.0)), (5.0, 5.0));
    assert_eq!(clamp((-5.0, 50.0), (10.0, 10.0)), (0.0, 10.0));
    assert_eq!(clamp((f32::NAN, f32::INFINITY), (10.0, 10.0)), (0.0, 10.0));
    assert_eq!(clamp((5.0, 5.0), (0.0, f32::NAN)), (0.0, 0.0));
}

/// A scroll pane holding a target a popup is anchored to, with a popup inside the popup and a
/// popup on the viewport.
fn popup_tree() -> Node {
    let pane = flat("pane", BoxStyle { overflow: Overflow::Scroll, direction: Direction::Column, ..sized(200.0, 100.0) }, vec![
        embed("spacer", 10.0, 30.0),
        bx("target", sized(50.0, 20.0), filled("thing.surface"), vec![]),
        embed("tall", 10.0, 400.0),
    ]);
    flat("root", plain(), vec![
        pane,
        overlay("pop", at("target"), false, vec![bx("pop-box", sized(20.0, 10.0), filled("thing.control.fill"), vec![])]),
        overlay("deeper", at("pop-box"), false, vec![bx("deep-box", sized(5.0, 5.0), filled("thing.control.accent"), vec![])]),
        overlay("fixed", Anchor::Viewport, false, vec![bx("fixed-box", sized(8.0, 8.0), filled("thing.control.accent"), vec![])]),
    ])
}

#[test]
fn an_overlay_anchored_in_a_scroll_box_follows_the_scroll_and_is_not_clipped() {
    for scale in [1.0f32, 2.0] {
        let frame = pixels(scale);
        let (_, at0) = inline(popup_tree(), &frame, &ScrollOffsets::default());
        let device = 20.0;
        let (_, moved) = inline(popup_tree(), &frame, &scrolled("pane", (0.0, device)));
        let up = device / scale;
        for id in ["target", "pop", "pop-box", "deeper", "deep-box"] {
            assert!((placed(&moved, id).rect.y - (placed(&at0, id).rect.y - up)).abs() < 1e-3, "{id} moves with the anchor's scroll ancestor at scale {scale}");
            assert_eq!(placed(&moved, id).rect.x, placed(&at0, id).rect.x);
        }
        // The anchor's own scroll does not move the anchor: pop sits on target.
        assert_eq!(xywh(placed(&moved, "pop")), xywh(placed(&moved, "target")));
        // A viewport overlay does not move.
        assert_eq!(xywh(placed(&moved, "fixed-box")), xywh(placed(&at0, "fixed-box")));
        // Not clipped by the box: every clip is closed before the first overlay command.
        let first = moved.ir.ops.iter().position(|c| matches!(c, RenderOp::FillRect { fill: FillPaint::Solid(color), .. } if *color == Theme::std().color("thing.control.fill").unwrap())).unwrap();
        assert_eq!(depths(&moved.ir.ops)[first], 0);
        assert!(balanced(&moved.ir));
        assert!(placed(&moved, "pop-box").visible.is_some());
    }
}

#[test]
fn overlays_paint_after_the_main_tree_and_the_scrim_precedes_its_content() {
    let root = flat("root", plain(), vec![
        overlay("modal", Anchor::Viewport, true, vec![bx("dialog", sized(40.0, 20.0), filled("thing.control.fill"), vec![])]),
        bx("main", sized(30.0, 30.0), filled("thing.surface"), vec![]),
    ]);
    let (_, rendered) = inline(root, &pixels(1.0), &ScrollOffsets::default());
    let theme = Theme::std();
    let colors: Vec<Rgba> = rendered
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::FillRect { fill: FillPaint::Solid(color), .. } => Some(*color),
            _ => None,
        })
        .collect();
    let expect: Vec<Rgba> = ["thing.surface", "thing.scrim", "thing.control.fill"].iter().map(|n| theme.color(n).unwrap()).collect();
    assert_eq!(colors, expect);
    let scrim = fills(&rendered)[1];
    assert_eq!(scrim, (0.0, 0.0, 800.0, 600.0));
}

#[test]
fn diagnostics_inside_an_overlay_reach_the_frame() {
    let bad = Paint {
        background: Some(solid(ColorVal::Token(ThemeToken { name: "nope".into() }))),
        border: None,
        radii: radii(0.0),
        shadow: None,
    };
    let invalid = BoxStyle { padding: edges(px(-3.0)), ..plain() };
    let root = flat("root", plain(), vec![overlay("pop", Anchor::Viewport, false, vec![bx("inside", invalid, bad, vec![])])]);
    let (laid, rendered) = inline(root, &pixels(1.0), &ScrollOffsets::default());
    assert!(laid.diagnostics.iter().any(|d| d.code == Code::StyleValueInvalid && d.node.as_ref().map(|n| n.as_str()) == Some("inside")));
    let codes: Vec<(Code, &str)> = rendered.diagnostics.iter().map(|d| (d.code, d.node.as_ref().unwrap().as_str())).collect();
    assert_eq!(codes, [(Code::StyleValueInvalid, "inside"), (Code::ThemeTokenUnknown, "inside")]);
    assert_eq!(rendered.diagnostics[1].detail, "nope");
}

#[test]
fn scale_divides_device_coordinates() {
    let none = ScrollOffsets::default();
    let tree = |scale: f32| {
        let set = Fixture::F05ModalOverlay.load();
        let mut state = MemState::from_fixture(Fixture::F05ModalOverlay);
        state::script(Fixture::F05ModalOverlay, &mut state);
        let bound = bind(&mut state, &set.surfaces[0]).unwrap();
        draw(&bound, &pixels(scale), &none)
    };
    let (laid, rendered) = tree(1.5);
    assert_eq!(rendered.placed.len(), laid.nodes.len());
    for (node, placed) in laid.nodes.iter().zip(&rendered.placed) {
        assert_eq!(node.id, placed.id);
        assert_eq!(xywh(placed), (node.rect.x / 1.5, node.rect.y / 1.5, node.rect.w / 1.5, node.rect.h / 1.5), "{}", node.id.as_str());
    }
    // The dialog's fill is its border box in logical px.
    let dialog = placed(&rendered, "dialog");
    assert!(fills(&rendered).contains(&xywh(dialog)));
}

#[test]
fn an_unknown_token_is_the_visible_fallback_and_named_once() {
    let root = flat("root", plain(), vec![
        bx("b", sized(10.0, 10.0), filled("thing.nope"), vec![]),
        Node::Text(TextNode { common: common("t"), content: lit_text("hi"), style_token: "nope-style".into(), wrap: false, max_lines: None, selectable: false, axes: vec![], features: vec![], palette: None, ellipsis: None, spans: None }),
    ]);
    let (_, rendered) = inline(root, &pixels(1.0), &ScrollOffsets::default());
    let magenta = rgba_u8(255, 0, 255, 255);
    assert!(rendered.ir.ops.iter().any(|c| matches!(c, RenderOp::FillRect { fill: FillPaint::Solid(color), .. } if *color == magenta)));
    assert!(rendered.ir.ops.iter().any(|c| matches!(c, RenderOp::Text { color, .. } if *color == magenta)));
    let named: Vec<(&str, &str)> = rendered.diagnostics.iter().map(|d| (d.node.as_ref().unwrap().as_str(), d.detail.as_str())).collect();
    assert_eq!(named, [("b", "thing.nope"), ("t", "nope-style")]);
    assert!(rendered.diagnostics.iter().all(|d| d.code == Code::ThemeTokenUnknown));
}

#[test]
fn wrapping_text_is_one_command_per_engine_line_at_the_node_origin() {
    let root = flat("root", BoxStyle { padding: edges(px(5.0)), direction: Direction::Column, ..plain() }, vec![Node::Text(TextNode {
        common: common("t"),
        content: lit_text("abcdefghij"),
        style_token: "body".into(),
        wrap: true,
        max_lines: None,
        selectable: false,
        axes: vec![],
        features: vec![],
        palette: None,
        ellipsis: None,
        spans: None,
    })]);
    let width = BoxStyle { size: size2(px(34.0), DimensionVal::Auto), ..plain() };
    let root = if let Node::Box(mut b) = root { b.style.size = width.size; Node::Box(b) } else { unreachable!() };
    let (_, rendered) = inline(root.clone(), &pixels(1.0), &ScrollOffsets::default());
    let t = xywh(placed(&rendered, "t"));
    let lines: Vec<(f32, f32, String)> = rendered
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::Text { origin, run: TextRunRef::Glyphs { glyphs, .. }, .. } => Some((origin.0, origin.1, rendered.ir.glyphs(*glyphs).unwrap().iter().map(|g| char::from_u32(g.id).unwrap()).collect())),
            _ => None,
        })
        .collect();
    assert_eq!(lines, [(t.0, t.1, "abc".into()), (t.0, t.1 + 16.0, "def".into()), (t.0, t.1 + 32.0, "ghi".into()), (t.0, t.1 + 48.0, "j".into())]);
    assert_eq!(t.3, 64.0, "layout sized the leaf for the lines the engine returns");
}

#[test]
fn leaves_draw_what_this_cut_owns() {
    let error_text = Node::Text(TextNode { common: common("e"), content: ValString::Bind(item_bind(path(&["Nope"]))), style_token: "body".into(), wrap: false, max_lines: None, selectable: false, axes: vec![], features: vec![], palette: None, ellipsis: None, spans: None });
    let use_node = Node::Use(UseNode {
        common: common("u"),
        composition: CompositionRef { publisher: "nobody".into(), name: seg("missing"), version: ver(1) },
        args: vec![],
    });
    let root = flat("root", BoxStyle { direction: Direction::Column, ..plain() }, vec![error_text, use_node, embed("x", 20.0, 10.0)]);
    let (laid, rendered) = inline(root, &pixels(1.0), &ScrollOffsets::default());
    let theme = Theme::std();
    let u = placed(&rendered, "u");
    assert!(u.rect.w >= 16.0 && u.rect.h >= 16.0, "a Use placeholder is visible: {:?}", u.rect);
    assert!(rendered.ir.ops.iter().any(|c| matches!(c, RenderOp::FillRect { fill: FillPaint::Solid(color), .. } if *color == theme.color("thing.placeholder").unwrap())));
    let strokes = rendered.ir.ops.iter().filter(|c| matches!(c, RenderOp::StrokeRect { fill: FillPaint::Solid(color), .. } if *color == theme.color("thing.error").unwrap())).count();
    assert!(strokes >= 1);
    assert!(rendered.ir.ops.iter().any(|c| matches!(c, RenderOp::Embed { slot_id, .. } if rendered.ir.str(*slot_id) == Some("x"))));
    assert_eq!(rendered.placed.len(), laid.nodes.len());
}

#[test]
fn a_control_layout_states_no_form_for_paints_the_placeholder() {
    // Render invents no form: a Button and a TextInput whose laid node carries no control are the
    // placeholder and nothing else, not chrome as a bordered control.
    let button = Node::Button(ButtonNode { common: common("btn"), content: vec![], on_activate: command("dismiss"), enabled: lit_bool(true), active: None, tooltip_node: None, arg: None });
    let field = Node::TextInput(TextInputNode {
        common: common("field"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text("type"),
        initial: lit_text("hi"),
        submit: command("dismiss"),
        on_change: None,
        enabled: None,
        read_only: None,
        max_length: None,
    });
    let root = flat("root", BoxStyle { direction: Direction::Column, size: size2(px(160.0), px(160.0)), ..plain() }, vec![button, field]);
    let tree = bind(&mut MemState::new(), &surface_of(root)).expect("resolves");
    let frame = pixels(1.0);
    let mut laid = layout(&tree, &frame, &mut *measure(&frame)).unwrap();
    for node in laid.nodes.iter_mut().filter(|n| matches!(n.id.as_str(), "btn" | "field")) {
        assert!(node.control.take().is_some(), "{} is a laid control", node.id.as_str());
    }
    let scroll = ScrollOffsets::default();
    let theme = Theme::std();
    let rendered = render(&tree, &laid, &input(&frame, &scroll, &theme), &mut *measure(&frame));
    let (btn, field) = (placed(&rendered, "btn").rect, placed(&rendered, "field").rect);
    let placeholder = |r: thing_core::layout::Rect| {
        [
            RenderOp::FillRect { rect: r, radii: CornerRadii::ZERO, fill: FillPaint::Solid(color("thing.placeholder")), shadow: None },
            RenderOp::StrokeRect { rect: r, radii: CornerRadii::ZERO, width: 1.0, fill: FillPaint::Solid(color("thing.error")), shadow: None },
        ]
    };
    let expected: Vec<_> = placeholder(btn).into_iter().chain(placeholder(field)).collect();
    assert_eq!(rendered.ir.ops, expected);
}

#[test]
fn an_oversize_asset_extent_through_bind_is_an_invalid_measure_and_renders() {
    let provider = "provider.render".to_string();
    let catalog = AssetCatalog {
        provider_id: provider.clone(),
        catalog_id: seg("icons"),
        version: ver(1),
        assets: vec![AssetEntry { id: "huge".into(), media_type: "image/png".into(), uri: "asset://huge".into(), width: count(4_000_000), height: count(10) }],
    };
    let mut state = MemState::new();
    state.put(&provider, &catalog);
    let picture = Node::Image(ImageNode { common: common("pic"), catalog: "icons".into(), asset: "huge".into(), fit: ImageFit::Contain, alt: lit_text("alt"), tooltip_node: None });
    let tree = bind(&mut state, &surface_of(flat("root", BoxStyle { direction: Direction::Column, ..plain() }, vec![picture, embed("after", 10.0, 10.0)]))).unwrap();
    let (laid, rendered) = draw(&tree, &pixels(1.0), &ScrollOffsets::default());
    let invalid: Vec<&str> = laid.diagnostics.iter().filter(|d| d.code == Code::StyleValueInvalid).map(|d| d.detail.as_str()).collect();
    assert_eq!(invalid, ["measure"]);
    assert_eq!(rendered.diagnostics, laid.diagnostics);
    assert!(balanced(&rendered.ir));
    assert!(placed(&rendered, "after").rect.w == 10.0);
}

#[test]
fn random_documents_render_without_panic_balanced_and_equal() {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let sizes = [0.0, 1.0, 7.5, 40.0, 100.0, 5000.0, 1e6, 1e7, -4.0, 1e12];
    let overflows = [Overflow::Visible, Overflow::Clip, Overflow::Scroll];
    let tokens = ["thing.surface", "thing.error", "unknown", "thing.scrim"];
    let mut refused = 0u32;
    let (mut with_image, mut with_plot) = (0u32, 0u32);
    const ROUNDS: u64 = 300;
    for round in 0..ROUNDS {
        let mut counter = 0u32;
        let mut generated: Vec<String> = Vec::new();
        fn grow(depth: u32, next: &mut dyn FnMut() -> u64, counter: &mut u32, generated: &mut Vec<String>, sizes: &[f64], overflows: &[Overflow], tokens: &[&str]) -> Node {
            *counter += 1;
            let id = format!("n{counter}");
            generated.push(id.clone());
            let pick = next();
            match (pick % 13, depth) {
                (0, _) => embed(&id, sizes[(next() % 10) as usize].max(0.0), sizes[(next() % 10) as usize].max(0.0)),
                (1, _) => Node::Text(TextNode { common: common(&id), content: lit_text("some wrapping words"), style_token: tokens[(next() % 4) as usize].into(), wrap: next() % 2 == 0, max_lines: None, selectable: false, axes: vec![], features: vec![], palette: None, ellipsis: None, spans: None }),
                (3, _) => Node::Toggle(ToggleNode { common: common(&id), checked: lit_bool(next() % 2 == 0), on_change: command("dismiss"), enabled: None }),
                (4, _) => Node::Slider(SliderNode {
                    common: common(&id),
                    min: fin(sizes[(next() % 10) as usize]),
                    max: fin(sizes[(next() % 10) as usize]),
                    step: non_neg(1.0),
                    value: lit_number(sizes[(next() % 10) as usize]),
                    commit: command("dismiss"),
                    on_scrub: None,
                    enabled: None,
                }),
                (5, _) => image(&id, "x", [ImageFit::Fill, ImageFit::Contain, ImageFit::Cover, ImageFit::Unscaled][(next() % 4) as usize].clone()),
                (6, _) => Node::Button(ButtonNode { common: common(&id), content: vec![], on_activate: command("dismiss"), enabled: lit_bool(next() % 2 == 0), active: None, tooltip_node: None, arg: None }),
                (7, _) => Node::TextInput(TextInputNode {
                    common: common(&id),
                    multiline: next() % 2 == 0,
                    input_kind: InputKind::Text,
                    placeholder: lit_text("type here"),
                    initial: lit_text(["", "typed words"][(next() % 2) as usize]),
                    submit: command("dismiss"),
                    on_change: None,
                    enabled: None,
                    read_only: None,
                    max_length: None,
                }),
                (8 | 9, _) => Node::Plot(PlotNode { common: common(&id), series: series_bind("s"), mark: [PlotMark::Line, PlotMark::Area, PlotMark::Bar][(next() % 3) as usize].clone(), x_min: None, x_max: None, y_min: None, y_max: None, width: None, height: None, on_pointer: None, on_wheel: None, stroke_paint: None, fill_paint: None, stroke_width: None, glow: None, guide_color: None, peak_marker: None, extra_series: None }),
                (2, d) if d < 3 => {
                    let anchor = if next() % 2 == 0 { Anchor::Viewport } else { at(&generated[(next() % generated.len() as u64) as usize]) };
                    let children = (0..(next() % 3)).map(|_| grow(depth + 1, next, counter, generated, sizes, overflows, tokens)).collect();
                    overlay(&id, anchor, next() % 2 == 0, children)
                }
                (_, d) if d < 4 => {
                    let mut style = BoxStyle { overflow: overflows[(next() % 3) as usize].clone(), ..plain() };
                    style.size = size2(px(sizes[(next() % 10) as usize]), px(sizes[(next() % 10) as usize]));
                    style.padding = edges(px(sizes[(next() % 10) as usize].min(40.0)));
                    style.direction = if next() % 2 == 0 { Direction::Row } else { Direction::Column };
                    let paint = Paint {
                        background: (next() % 2 == 0).then(|| solid(ColorVal::Token(ThemeToken { name: tokens[(next() % 4) as usize].into() }))),
                        border: (next() % 3 == 0).then(|| Border { fill: solid(ColorVal::Rgba(rgba_u8(1, 2, 3, 4))), width: val_f64(sizes[(next() % 10) as usize]) }),
                        radii: radii(sizes[(next() % 10) as usize]),
                        shadow: None,
                    };
                    let children = (0..(next() % 4)).map(|_| grow(depth + 1, next, counter, generated, sizes, overflows, tokens)).collect();
                    bx(&id, style, paint, children)
                }
                _ => embed(&id, 3.0, 3.0),
            }
        }
        let root = grow(0, &mut next, &mut counter, &mut generated, &sizes, &overflows, &tokens);
        let ids = generated.clone();
        let mut scroll = ScrollOffsets::default();
        for id in &ids {
            if next() % 3 != 0 {
                continue;
            }
            scroll.set(nid(id), ((next() % 400) as f32 - 100.0, [f32::NAN, 1e30, 30.0, 400.0][(next() % 4) as usize]));
        }
        let frame = [pixels(1.0), pixels(1.5), pixels(2.0)][(round % 3) as usize];
        // Every round binds an asset entry and a series (NaN and infinities among its values), so
        // Image fit and Plot lowering run wherever the document holds them.
        let mut state = MemState::new();
        state.put(PROVIDER, &catalog(&[("x", 50, 20)]));
        let values: Vec<f64> = (0..2 + next() % 8)
            .map(|_| match next() % 7 {
                0 => f64::NAN,
                1 => f64::INFINITY,
                _ => (next() % 100) as f64 - 50.0,
            })
            .collect();
        state.put_state(PROVIDER, "s", &Series { values });
        let Ok(tree) = bind(&mut state, &surface_of(root)) else {
            refused += 1;
            continue;
        };
        let Ok(laid) = layout(&tree, &frame, &mut *measure(&frame)) else {
            refused += 1;
            continue;
        };
        let theme = Theme::std();
        let first = render(&tree, &laid, &input(&frame, &scroll, &theme), &mut *measure(&frame));
        let second = render(&tree, &laid, &input(&frame, &scroll, &theme), &mut *measure(&frame));
        assert_eq!(first, second, "round {round}");
        with_image += first.ir.ops.iter().any(|c| matches!(c, RenderOp::Image { .. })) as u32;
        with_plot += first.ir.ops.iter().any(|c| matches!(c, RenderOp::Path { .. })) as u32;
        assert!(balanced(&first.ir), "round {round}");
        assert_eq!(validate(&first.ir), Ok(()), "round {round}: {:?}", first.ir.ops);
        assert_eq!(first.placed.len(), laid.nodes.len());
    }
    // A round that layout refuses renders nothing: keep them few enough that render is exercised.
    eprintln!("random documents: {refused} of {ROUNDS} refused; {with_image} rendered an Image, {with_plot} a Polyline or Polygon");
    assert!(with_image >= 20 && with_plot >= 20, "image {with_image}, plot {with_plot}");
    assert!(refused * 20 <= ROUNDS as u32, "{refused} of {ROUNDS} rounds were refused");
}

#[test]
fn a_clip_is_the_padding_box_and_its_radius_the_radius_less_the_border() {
    let paint = Paint {
        background: None,
        border: Some(Border { fill: solid(ColorVal::Rgba(rgba_u8(9, 8, 7, 6))), width: val_f64(3.0) }),
        radii: radii(10.0),
        shadow: None,
    };
    let root = flat("root", plain(), vec![bx("pane", BoxStyle { overflow: Overflow::Clip, ..sized(100.0, 50.0) }, paint.clone(), vec![embed("e", 5.0, 5.0)])]);
    let (_, rendered) = inline(root.clone(), &pixels(2.0), &ScrollOffsets::default());
    let pane = placed(&rendered, "pane").rect;
    let stroke = RenderOp::StrokeRect { rect: pane, radii: CornerRadii::uniform(10.0), width: 3.0, fill: FillPaint::Solid(paint.border.as_ref().unwrap().color_literal()), shadow: None };
    let clip = RenderOp::ClipPush { rect: thing_core::layout::Rect { x: pane.x + 3.0, y: pane.y + 3.0, w: pane.w - 6.0, h: pane.h - 6.0 }, radii: CornerRadii::uniform(7.0) };
    assert_eq!(&rendered.ir.ops[..2], [stroke, clip]);
    // A radius the border swallows leaves a square clip.
    let mut square = paint;
    square.radii = radii(2.0);
    let (_, rendered) = inline(flat("root", plain(), vec![bx("pane", BoxStyle { overflow: Overflow::Clip, ..sized(100.0, 50.0) }, square, vec![])]), &pixels(1.0), &ScrollOffsets::default());
    assert!(matches!(rendered.ir.ops[1], RenderOp::ClipPush { radii, .. } if radii == CornerRadii::ZERO));
}

trait Literal {
    fn color_literal(&self) -> Rgba;
}

impl Literal for Border {
    fn color_literal(&self) -> Rgba {
        match &self.fill {
            thing_contract::FillPaint::Solid(s) => match &s.color {
                ColorVal::Rgba(rgba) => rgba.clone(),
                ColorVal::Token(_) | ColorVal::Bind(_) | ColorVal::Param(_) => unreachable!(),
            },
            thing_contract::FillPaint::Gradient(_) => unreachable!(),
        }
    }
}

#[test]
fn a_scrollbar_has_the_theme_thickness() {
    let pane = || flat("root", BoxStyle { overflow: Overflow::Scroll, ..sized(40.0, 32.0) }, vec![embed("e", 20.0, 80.0)]);
    let (_, device) = inline(pane(), &pixels(2.0), &ScrollOffsets::default());
    assert_eq!(fills(&device).iter().map(|f| f.2).collect::<Vec<_>>(), [Theme::std().scrollbar]);
    assert!(fills(&device).iter().all(|f| f.3 > 0.0));
}

// ---- leaves ------------------------------------------------------------------------------

use thing_core::layout::Rect;
use thing_testkit::state::{Series, Swarm};

const PROVIDER: &str = "provider.render";

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

fn color(token: &str) -> Rgba {
    Theme::std().color(token).unwrap()
}

fn catalog(assets: &[(&str, i32, i32)]) -> AssetCatalog {
    AssetCatalog {
        provider_id: PROVIDER.into(),
        catalog_id: seg("icons"),
        version: ver(1),
        assets: assets
            .iter()
            .map(|(id, w, h)| AssetEntry { id: (*id).into(), media_type: "image/png".into(), uri: format!("asset://{id}"), width: count(*w), height: count(*h) })
            .collect(),
    }
}

fn image(id: &str, asset: &str, fit: ImageFit) -> Node {
    Node::Image(ImageNode { common: common(id), catalog: "icons".into(), asset: asset.into(), fit, alt: lit_text("alt"), tooltip_node: None })
}

fn with_state(state: &mut MemState, root: Node, frame: &LayoutFrame) -> Rendered {
    let tree = bind(state, &surface_of(root)).expect("resolves");
    draw(&tree, frame, &ScrollOffsets::default()).1
}

fn rendered(root: Node) -> Rendered {
    with_state(&mut MemState::new(), root, &pixels(1.0))
}

fn series_bind(key: &str) -> Bind {
    Bind {
        source: StateSource::Record(StateRef { provider: Some(PROVIDER.into()), schema: "gamecult.thing3.test.series.v1".into(), key: key.into() }),
        member: path(&["Values"]),
        format: None,
        transform: None,
    }
}

fn plot_node(mark: PlotMark, bounds: [Option<f64>; 4]) -> Node {
    Node::Plot(PlotNode { common: common("p"), series: series_bind("s"), mark, x_min: bounds[0].map(fin), x_max: bounds[1].map(fin), y_min: bounds[2].map(fin), y_max: bounds[3].map(fin), width: None, height: None, on_pointer: None, on_wheel: None, stroke_paint: None, fill_paint: None, stroke_width: None, glow: None, guide_color: None, peak_marker: None, extra_series: None })
}

/// A plot over `values` in a root that is exactly the plot: its rect is (0, 0, 300, 150).
fn plotted(values: &[f64], mark: PlotMark, bounds: [Option<f64>; 4]) -> Rendered {
    let mut state = MemState::new();
    state.put_state(PROVIDER, "s", &Series { values: values.to_vec() });
    with_state(&mut state, flat("root", plain(), vec![plot_node(mark, bounds)]), &pixels(1.0))
}

fn polylines(rendered: &Rendered) -> Vec<Vec<(f32, f32)>> {
    rendered
        .ir
        .ops
        .iter()
        .filter_map(|c| {
            if let RenderOp::Path { ops, fill: None, stroke: Some(_), .. } = c {
                let pts: Vec<(f32, f32)> = rendered
                    .ir
                    .path_ops(*ops)
                    .unwrap()
                    .iter()
                    .filter_map(|op| match *op {
                        thing_core::render::PathOp::MoveTo { x, y }
                        | thing_core::render::PathOp::LineTo { x, y } => Some((x, y)),
                        _ => None,
                    })
                    .collect();
                Some(pts)
            } else {
                None
            }
        })
        .collect()
}

fn invalid(rendered: &Rendered) -> Vec<&str> {
    rendered.diagnostics.iter().filter(|d| d.code == Code::StyleValueInvalid).map(|d| d.detail.as_str()).collect()
}

fn lines_of(rendered: &Rendered) -> Vec<String> {
    rendered
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::Text { run: TextRunRef::Glyphs { glyphs, .. }, .. } => {
                Some(rendered.ir.glyphs(*glyphs).unwrap().iter().filter_map(|g| char::from_u32(g.id)).collect())
            }
            _ => None,
        })
        .collect()
}

fn fills_of(rendered: &Rendered, token: &str) -> Vec<Rect> {
    let want = color(token);
    rendered
        .ir
        .ops
        .iter()
        .filter_map(|c| if let RenderOp::FillRect { rect, fill: FillPaint::Solid(color), .. } = c { (*color == want).then_some(*rect) } else { None })
        .collect()
}

#[test]
fn fit_table() {
    let provider = PROVIDER.to_string();
    // A row 100 high stretches an image to 100 high and leaves it its extent's width, so the rect
    // is the ratio of none of the assets: wide 400x100, tall 100x100, small 100x100.
    let run = |asset: &str, fit: ImageFit, at: Rect| {
        let mut state = MemState::new();
        state.put(&provider, &catalog(&[("wide", 400, 200), ("tall", 100, 400), ("small", 40, 20)]));
        let rendered = with_state(&mut state, flat("root", sized(100.0, 100.0), vec![image("pic", asset, fit)]), &pixels(1.0));
        assert_eq!(placed(&rendered, "pic").rect, at, "{asset}: the image's rect");
        rendered.ir
    };
    let wide = rect(0.0, 0.0, 400.0, 100.0);
    let tall = rect(0.0, 0.0, 100.0, 100.0);
    let small = rect(0.0, 0.0, 100.0, 100.0);
    let expect_img = |clipped: bool, clip_r: Rect, img_r: Rect, asset: &str| {
        let mut ir = RenderIr::default();
        if clipped {
            ir.push_op(RenderOp::ClipPush { rect: clip_r, radii: CornerRadii::ZERO });
        }
        let uri = ir.push_str(&format!("asset://{asset}"));
        let alt = ir.push_str("alt");
        ir.push_op(RenderOp::Image { rect: img_r, uri, alt });
        if clipped {
            ir.push_op(RenderOp::ClipPop);
        }
        ir
    };
    for (asset, at) in [("wide", wide), ("tall", tall), ("small", small)] {
        assert_eq!(run(asset, ImageFit::Fill, at), expect_img(false, at, at, asset), "{asset}");
    }
    assert_eq!(run("wide", ImageFit::Contain, wide), expect_img(false, wide, rect(100.0, 0.0, 200.0, 100.0), "wide"));
    assert_eq!(run("tall", ImageFit::Contain, tall), expect_img(false, tall, rect(37.5, 0.0, 25.0, 100.0), "tall"));
    assert_eq!(run("small", ImageFit::Contain, small), expect_img(false, small, rect(0.0, 25.0, 100.0, 50.0), "small"));
    assert_eq!(run("wide", ImageFit::Cover, wide), expect_img(true, wide, rect(0.0, -50.0, 400.0, 200.0), "wide"));
    assert_eq!(run("tall", ImageFit::Cover, tall), expect_img(true, tall, rect(0.0, -150.0, 100.0, 400.0), "tall"));
    assert_eq!(run("small", ImageFit::Cover, small), expect_img(true, small, rect(-50.0, 0.0, 200.0, 100.0), "small"));
    assert_eq!(run("wide", ImageFit::Unscaled, wide), expect_img(true, wide, rect(0.0, -50.0, 400.0, 200.0), "wide"));
    assert_eq!(run("tall", ImageFit::Unscaled, tall), expect_img(true, tall, rect(0.0, -150.0, 100.0, 400.0), "tall"));
    assert_eq!(run("small", ImageFit::Unscaled, small), expect_img(true, small, rect(30.0, 40.0, 40.0, 20.0), "small"));
}

#[test]
fn a_missing_asset_is_one_placeholder_and_no_image_command() {
    let provider = PROVIDER.to_string();
    let mut state = MemState::new();
    // No catalog (Absent), an entry the catalog lacks (Error), and a 0x0 entry.
    state.put(&provider, &catalog(&[("empty", 0, 0), ("sliver", 0, 10)]));
    let mut root = vec![Node::Image(ImageNode { common: common("absent"), catalog: "nowhere".into(), asset: "x".into(), fit: ImageFit::Fill, alt: lit_text("alt"), tooltip_node: None })];
    for (id, asset) in [("lacks", "nothing"), ("empty", "empty")] {
        root.push(image(id, asset, ImageFit::Contain));
    }
    let out = with_state(&mut state, flat("root", plain(), root), &pixels(1.0));
    let none = rect(0.0, 0.0, 0.0, 0.0);
    let placeholder = || {
        [
            RenderOp::FillRect { rect: none, radii: CornerRadii::ZERO, fill: FillPaint::Solid(color("thing.placeholder")), shadow: None },
            RenderOp::StrokeRect { rect: none, radii: CornerRadii::ZERO, width: 1.0, fill: FillPaint::Solid(color("thing.error")), shadow: None },
        ]
    };
    let three: Vec<_> = (0..3).flat_map(|_| placeholder()).collect();
    assert_eq!(out.ir.ops, three, "no catalog (Absent), a missing entry (Error) and a 0x0 entry");
    // One zero side is no extent either.
    let out = with_state(&mut state, flat("root", plain(), vec![image("sliver", "sliver", ImageFit::Contain)]), &pixels(1.0));
    assert!(!out.ir.ops.iter().any(|c| matches!(c, RenderOp::Image { .. })), "{:?}", out.ir.ops);
    // Where the placeholder has height but no width, the alt text has nowhere to go.
    let mut state = MemState::new();
    state.put(&provider, &catalog(&[("empty", 0, 0)]));
    let out = with_state(&mut state, flat("root", sized(100.0, 40.0), vec![image("pic", "empty", ImageFit::Contain)]), &pixels(1.0));
    assert_eq!(placed(&out, "pic").rect, rect(0.0, 0.0, 0.0, 40.0));
    assert!(!out.ir.ops.iter().any(|c| matches!(c, RenderOp::Text { .. })), "{:?}", out.ir.ops);
}

#[test]
fn a_nan_splits_a_line_and_a_one_point_run_draws_nothing() {
    let split = plotted(&[1.0, 2.0, f64::NAN, 3.0, 4.0], PlotMark::Line, [None; 4]);
    assert_eq!(
        polylines(&split),
        [vec![(0.0, 150.0), (75.0, 100.0)], vec![(225.0, 50.0), (300.0, 0.0)]],
        "y grows down, so the least value is the bottom"
    );
    assert!(balanced(&split.ir));
    let lone = plotted(&[1.0, f64::NAN, 2.0, f64::INFINITY, 3.0], PlotMark::Line, [None; 4]);
    assert_eq!(lone.ir, RenderIr::default());
    assert_eq!(invalid(&lone), ["series"], "dropped points are said once");
    assert_eq!(plotted(&[], PlotMark::Line, [None; 4]).ir, RenderIr::default());
    // Every point of one value: the equal ends widen by 1 and the line runs through the middle.
    assert_eq!(polylines(&plotted(&[5.0, 5.0], PlotMark::Line, [None; 4])), [vec![(0.0, 75.0), (300.0, 75.0)]]);
}

#[test]
fn explicit_bounds_clip_and_a_bad_bound_takes_the_data_and_is_named() {
    let clipped = plotted(&[1.0, 2.0, 3.0], PlotMark::Line, [None, None, Some(0.0), Some(2.0)]);
    assert_eq!(polylines(&clipped), [vec![(0.0, 75.0), (150.0, 0.0), (300.0, -75.0)]]);
    assert!(matches!(clipped.ir.ops.first(), Some(RenderOp::ClipPush { rect: r, .. }) if *r == rect(0.0, 0.0, 300.0, 150.0)));
    assert!(matches!(clipped.ir.ops.last(), Some(RenderOp::ClipPop)));
    assert_eq!(invalid(&clipped), Vec::<&str>::new());
    assert!(FiniteF64::try_new(f64::NAN).is_err() && FiniteF64::try_new(f64::NEG_INFINITY).is_err());
    let crossed = plotted(&[1.0, 3.0], PlotMark::Line, [None, None, Some(9.0), Some(2.0)]);
    assert_eq!(invalid(&crossed), ["y_min", "y_max"]);
    assert_eq!(polylines(&crossed), [vec![(0.0, 150.0), (300.0, 0.0)]]);
    let past = plotted(&[1.0, 3.0], PlotMark::Line, [Some(7.0), None, None, None]);
    assert_eq!(invalid(&past), ["x_min"]);
}

#[test]
fn bars_rise_from_the_baseline_and_an_area_closes_to_it() {
    let bars = plotted(&[2.0, -1.0, 4.0], PlotMark::Bar, [None; 4]);
    let slots: Vec<_> = fills_of(&bars, "thing.plot.mark");
    // y domain [-1, 4]: the baseline (0) is at y 120; slot width is 300 / 3.
    assert_eq!(slots, [rect(0.0, 60.0, 100.0, 60.0), rect(100.0, 120.0, 100.0, 30.0), rect(200.0, 0.0, 100.0, 120.0)]);
    assert!(balanced(&bars.ir));
    let area = plotted(&[1.0, 2.0], PlotMark::Area, [None; 4]);
    let polygons: Vec<Vec<(f32, f32)>> = area
        .ir
        .ops
        .iter()
        .filter_map(|c| {
            if let RenderOp::Path { ops, fill: Some(_), stroke: None, .. } = c {
                Some(
                    area.ir
                        .path_ops(*ops)
                        .unwrap()
                        .iter()
                        .filter_map(|op| match *op {
                            thing_core::render::PathOp::MoveTo { x, y }
                            | thing_core::render::PathOp::LineTo { x, y } => Some((x, y)),
                            _ => None,
                        })
                        .collect(),
                )
            } else {
                None
            }
        })
        .collect();
    // The baseline 0 clamps into the domain [1, 2]: the bottom.
    assert_eq!(polygons, [vec![(0.0, 150.0), (300.0, 0.0), (300.0, 150.0), (0.0, 150.0)]]);
}

#[test]
fn a_plot_lowers_to_a_bounded_number_of_vertices() {
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    for round in 0..40 {
        let n = 1 + round * 7;
        let values: Vec<f64> = (0..n)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                match seed % 5 {
                    0 => f64::NAN,
                    1 => f64::NEG_INFINITY,
                    _ => (seed % 1000) as f64 - 500.0,
                }
            })
            .collect();
        for (mark, bound) in [(PlotMark::Line, 1), (PlotMark::Area, 3), (PlotMark::Bar, 1)] {
            let out = plotted(&values, mark, [None; 4]);
            let vertices: usize = out
                .ir
                .ops
                .iter()
                .map(|c| match c {
                    RenderOp::Path { ops, .. } => out
                        .ir
                        .path_ops(*ops)
                        .unwrap()
                        .iter()
                        .filter(|op| {
                            matches!(
                                op,
                                thing_core::render::PathOp::MoveTo { .. }
                                    | thing_core::render::PathOp::LineTo { .. }
                            )
                        })
                        .count(),
                    RenderOp::FillRect { .. } => 1,
                    _ => 0,
                })
                .sum();
            assert!(vertices <= bound * n, "{n} points gave {vertices}");
            assert!(balanced(&out.ir));
        }
    }
}

#[test]
fn a_plot_without_a_series_draws_nothing_and_a_refused_series_is_the_placeholder() {
    let absent = rendered(flat("root", plain(), vec![plot_node(PlotMark::Line, [None; 4])]));
    assert_eq!(absent.ir, RenderIr::default());
    // The record is there but holds no Values: an Error site.
    let mut state = MemState::new();
    state.put_state(PROVIDER, "s", &Swarm { id: "s".into(), name: "n".into(), load: 0.0 });
    let mut node = plot_node(PlotMark::Line, [None; 4]);
    if let Node::Plot(p) = &mut node {
        if let StateSource::Record(r) = &mut p.series.source {
            r.schema = "gamecult.thing3.test.swarm.v1".into();
        }
    }
    let out = with_state(&mut state, flat("root", plain(), vec![node]), &pixels(1.0));
    let whole = rect(0.0, 0.0, 300.0, 150.0);
    assert_eq!(
        out.ir.ops,
        [
            RenderOp::FillRect { rect: whole, radii: CornerRadii::ZERO, fill: FillPaint::Solid(color("thing.placeholder")), shadow: None },
            RenderOp::StrokeRect { rect: whole, radii: CornerRadii::ZERO, width: 1.0, fill: FillPaint::Solid(color("thing.error")), shadow: None },
        ]
    );
}

#[test]
fn a_plot_is_sized_by_layout_to_the_default_object_size() {
    let plot = || flat("root", plain(), vec![plot_node(PlotMark::Line, [None; 4])]);
    let out = rendered(plot());
    assert_eq!(placed(&out, "p").rect, rect(0.0, 0.0, 300.0, 150.0));
    let scaled = with_state(&mut MemState::new(), plot(), &pixels(2.0));
    assert_eq!(placed(&scaled, "p").rect, rect(0.0, 0.0, 300.0, 150.0), "logical, whatever the scale");
}

fn knob(rendered: &Rendered) -> Rect {
    *fills_of(rendered, "thing.control.accent").last().expect("a knob")
}

#[test]
fn a_toggle_knob_follows_checked_and_a_slider_thumb_is_clamped() {
    let toggle = |checked: bool| {
        let node = Node::Toggle(ToggleNode { common: common("t"), checked: lit_bool(checked), on_change: command("dismiss"), enabled: None });
        rendered(flat("root", plain(), vec![node]))
    };
    // A 40x20 toggle inset by 2: a 16 knob at the left or at the right.
    assert_eq!(knob(&toggle(false)), rect(2.0, 2.0, 16.0, 16.0));
    assert_eq!(knob(&toggle(true)), rect(22.0, 2.0, 16.0, 16.0));
    let slider = |min: f64, max: f64, value: f64| {
        let node = Node::Slider(SliderNode { common: common("s"), min: fin(min), max: fin(max), step: non_neg(1.0), value: lit_number(value), commit: command("dismiss"), on_scrub: None, enabled: None });
        rendered(flat("root", plain(), vec![node]))
    };
    // A 160x20 slider: the thumb is 20 wide and travels 140.
    for (value, x) in [(5.0, 70.0), (-5.0, 0.0), (99.0, 140.0)] {
        let out = slider(0.0, 10.0, value);
        assert_eq!(knob(&out), rect(x, 0.0, 20.0, 20.0), "value {value}");
        assert_eq!(invalid(&out), Vec::<&str>::new());
    }
    assert!(FiniteF64::try_new(f64::NAN).is_err() && FiniteF64::try_new(f64::INFINITY).is_err());
    for (min, max) in [(3.0, 3.0), (5.0, 1.0)] {
        let out = slider(min, max, 2.0);
        assert_eq!(knob(&out).x, 0.0, "{min}..{max}: the thumb is at the start");
        assert_eq!(invalid(&out), ["max"]);
        assert_eq!(out.diagnostics.last().unwrap().node, Some(nid("s")));
    }
}

#[test]
fn a_disabled_button_is_the_disabled_token_and_its_content_follows_the_chrome() {
    let button = |enabled: bool| {
        let node = Node::Button(ButtonNode { common: common("b"), content: vec![text("label", "Go")], on_activate: command("dismiss"), enabled: lit_bool(enabled), active: None, tooltip_node: None, arg: None });
        rendered(flat("root", plain(), vec![node]))
    };
    let on = button(true);
    let off = button(false);
    assert_eq!(fills_of(&on, "thing.control.fill").len(), 1);
    assert_eq!(fills_of(&on, "thing.control.disabled").len(), 0);
    assert_eq!(fills_of(&off, "thing.control.fill").len(), 0);
    assert_eq!(fills_of(&off, "thing.control.disabled").len(), 1);
    assert!(matches!(on.ir.ops.as_slice(), [RenderOp::FillRect { .. }, RenderOp::StrokeRect { .. }, RenderOp::Text { .. }]));
}

#[test]
fn a_placeholder_shows_only_while_the_input_is_empty_and_a_select_shows_its_label() {
    let input = |initial: &str| {
        let node = Node::TextInput(TextInputNode {
            common: common("i"),
            multiline: false,
            input_kind: InputKind::Text,
            placeholder: lit_text("type"),
            initial: lit_text(initial),
            submit: command("dismiss"),
            on_change: None,
            enabled: None,
            read_only: None,
            max_length: None,
        });
        rendered(flat("root", plain(), vec![node]))
    };
    let text_color = |r: &Rendered| match r.ir.ops.iter().find(|c| matches!(c, RenderOp::Text { .. })) {
        Some(RenderOp::Text { color, .. }) => *color,
        _ => panic!("no text"),
    };
    let empty = input("");
    assert_eq!(lines_of(&empty), ["type"]);
    assert_eq!(text_color(&empty), color("thing.placeholder"));
    let filled = input("hi");
    assert_eq!(lines_of(&filled), ["hi"]);
    assert_eq!(text_color(&filled), color("thing.control.text"));

    let select = |value: &str| {
        let mut state = MemState::new();
        state.put_state(PROVIDER, "row", &Swarm { id: "row".into(), name: value.into(), load: 0.0 });
        let options = OptionList::Literal(LiteralOptions {
            options: vec![SelectOption { value: "a".into(), label: "Alpha".into() }, SelectOption { value: "b".into(), label: "Beta".into() }],
        });
        let value = Bind {
            source: StateSource::Record(StateRef { provider: Some(PROVIDER.into()), schema: "gamecult.thing3.test.swarm.v1".into(), key: "row".into() }),
            member: path(&["Name"]),
            format: None,
            transform: None,
        };
        let node = Node::Select(SelectNode { common: common("sel"), options, value, on_change: command("dismiss"), enabled: None });
        with_state(&mut state, flat("root", plain(), vec![node]), &pixels(1.0))
    };
    assert_eq!(lines_of(&select("b")), ["Beta"]);
    assert_eq!(lines_of(&select("zzz")), ["zzz"], "the value itself when no option matches");
}

fn finite(rendered: &Rendered) -> bool {
    rendered.ir.ops.iter().all(|c| match c {
        RenderOp::Path { origin, ops, .. } => {
            origin.0.is_finite()
                && origin.1.is_finite()
                && rendered.ir.path_ops(*ops).unwrap().iter().all(|op| match *op {
                    thing_core::render::PathOp::MoveTo { x, y }
                    | thing_core::render::PathOp::LineTo { x, y } => x.is_finite() && y.is_finite(),
                    _ => true,
                })
        }
        RenderOp::Polyline { points, .. } | RenderOp::Polygon { points, .. } => {
            rendered.ir.points(*points).unwrap().iter().all(|p| p.0.is_finite() && p.1.is_finite())
        }
        RenderOp::FillRect { rect, .. } | RenderOp::ClipPush { rect, .. } => [rect.x, rect.y, rect.w, rect.h].iter().all(|v| v.is_finite()),
        _ => true,
    })
}

#[test]
fn every_emitted_plot_coordinate_is_a_finite_f32() {
    let hostile = [f64::NAN, f64::INFINITY, 1e308, -1e308, 0.0, 1.0, 2.5, f64::NEG_INFINITY];
    for mark in [PlotMark::Line, PlotMark::Area, PlotMark::Bar] {
        let bounds = [
            [None, None, None, Some(1e-300)],
            [None, None, Some(-1e300), Some(1e300)],
            [None, None, Some(-1.7e308), Some(1.7e308)],
            [None, Some(1e-300), None, None],
            [Some(-1e300), Some(1e300), None, None],
            [None; 4],
        ];
        for bound in bounds {
            for values in [&hostile[..], &[0.0, 1.0], &[1e38, -1e38, 3e38], &[1.0, 2.0]] {
                let out = plotted(values, mark.clone(), bound);
                assert!(finite(&out), "{mark:?} {bound:?} {values:?}: {:?}", out.ir.ops);
                assert!(balanced(&out.ir));
                assert!(invalid(&out).iter().filter(|d| **d == "series").count() <= 1, "said at most once");
            }
        }
    }
    // A span of 1e-300: one point sits on the axis, the other cannot be placed, and that is said once.
    let tiny = plotted(&[0.0, 1.0], PlotMark::Line, [None, None, None, Some(1e-300)]);
    assert_eq!(tiny.ir, RenderIr::default());
    assert_eq!(invalid(&tiny), ["series"]);
    assert_eq!(tiny.diagnostics.last().unwrap().node, Some(nid("p")));
    // A range of 1e300 either side: every point is placeable (mid-height) and nothing is dropped.
    let wide = plotted(&[1.0, 2.0], PlotMark::Line, [None, None, Some(-1e300), Some(1e300)]);
    assert_eq!(polylines(&wide), [vec![(0.0, 75.0), (300.0, 75.0)]]);
    assert_eq!(invalid(&wide), Vec::<&str>::new());
}

#[test]
fn a_polyline_is_two_px_wide() {
    let width = |frame: &LayoutFrame| {
        let mut state = MemState::new();
        state.put_state(PROVIDER, "s", &Series { values: vec![1.0, 2.0] });
        let out = with_state(&mut state, flat("root", plain(), vec![plot_node(PlotMark::Line, [None; 4])]), frame);
        out.ir
            .ops
            .iter()
            .find_map(|c| match c {
                RenderOp::Path { stroke: Some(s), .. } => Some(s.width),
                _ => None,
            })
            .expect("a crest path")
    };
    assert_eq!(width(&pixels(1.0)), 2.0);
}

#[test]
fn the_alt_line_of_a_placeholder_draws_only_when_it_fits() {
    let provider = PROVIDER.to_string();
    let in_grid = |height: f64| {
        let mut state = MemState::new();
        // A 100x0 entry is no extent and an invalid measure, so a row stretches it to the row's height.
        state.put(&provider, &catalog(&[("flat", 100, 0)]));
        let out = with_state(&mut state, flat("root", sized(100.0, height), vec![image("pic", "flat", ImageFit::Contain)]), &pixels(1.0));
        assert_eq!(placed(&out, "pic").rect, rect(0.0, 0.0, 100.0, height as f32));
        out
    };
    assert_eq!(lines_of(&in_grid(40.0)), ["alt"]);
    assert_eq!(lines_of(&in_grid(10.0)), Vec::<String>::new(), "a 16 high line does not fit 10");
}

#[test]
fn a_pixels_control_draws_its_content_in_logical_px_at_any_scale() {
    // The content box layout states is device px; render divides it by the scale: 2 logical px in.
    let input = Node::TextInput(TextInputNode {
        common: common("i"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text("type"),
        initial: lit_text("hi"),
        submit: command("dismiss"),
        on_change: None,
        enabled: None,
        read_only: None,
        max_length: None,
    });
    let out = with_state(&mut MemState::new(), flat("root", plain(), vec![input]), &pixels(2.0));
    assert!(balanced(&out.ir));
    assert!(out.ir.ops.iter().any(|c| matches!(c, RenderOp::Text { origin, .. } if origin.0 == 2.0)), "{:?}", out.ir.ops);
}

// ---- the session: drafts and node states draw over the bound tree ---------------------------

fn session_text(fixture: Fixture, drafts: &Drafts, states: &NodeStates) -> (String, Rendered) {
    session_text_with_focus(fixture, drafts, states, None)
}

fn session_text_with_focus(fixture: Fixture, drafts: &Drafts, states: &NodeStates, focus: Option<FocusView<'_>>) -> (String, Rendered) {
    let set = fixture.load();
    let mut state = MemState::from_fixture(fixture);
    state::script(fixture, &mut state);
    let tree = bind(&mut state, &set.surfaces[0]).unwrap();
    let frame = pixels(1.0);
    let laid = layout(&tree, &frame, &mut *measure(&frame)).unwrap();
    let theme = Theme::std();
    let none = ScrollOffsets::default();
    let input = RenderInput { session: Session::new(drafts, states).with_focus(focus), ..input(&frame, &none, &theme) };
    let rendered = render(&tree, &laid, &input, &mut *measure(&frame));
    (format!("surface {} viewport 800x600 scale 1 pixels\n{}", set.surfaces[0].record_key(), text_form(&rendered)), rendered)
}

#[test]
fn drafts_draw_over_the_bound_values_of_a_form() {
    let set = Fixture::F04Form.load();
    let surface = set.surfaces[0].record_key();
    let Node::Box(root) = &set.surfaces[0].root else { panic!("a box root") };
    let range = root.children.iter().find_map(|node| match node {
        Node::Slider(slider) => Some((slider.min, slider.max)),
        _ => None,
    });
    let (min, max) = range.expect("a slider");
    let options = root.children.iter().find_map(|node| match node {
        Node::Select(SelectNode { options: OptionList::Literal(literal), .. }) => Some(literal.options.clone()),
        _ => None,
    });
    let chosen = options.expect("literal options").last().expect("an option").value.clone();
    let mut drafts = Drafts::new();
    drafts.set(&surface, &nid("enabled"), InputValue::Bool(BoolValue { value: false }));
    drafts.set(&surface, &nid("volume"), InputValue::Number(NumberValue { value: fin(min.get() + (max.get() - min.get()) * 0.25) }));
    drafts.set(&surface, &nid("theme"), InputValue::Choice(ChoiceValue { value: chosen }));
    drafts.set(&surface, &nid("port"), InputValue::Number(NumberValue { value: fin(9999.0) }));
    let (text, drawn) = session_text(Fixture::F04Form, &drafts, &NodeStates::default());
    golden::check(&golden_dir(), "render-f04-form-session.txt", text.as_bytes());
    // A number input's draft is its number or the text typed: both are drawn as the text they are.
    drafts.set(&surface, &nid("port"), InputValue::Text(TextValue { value: "9999".into() }));
    assert_eq!(session_text(Fixture::F04Form, &drafts, &NodeStates::default()).1.ir, drawn.ir);
    let (_, plain) = session_text(Fixture::F04Form, &Drafts::new(), &NodeStates::default());
    assert_ne!(drawn.ir, plain.ir);
    assert_eq!(plain.ir, fixture_runs(Fixture::F04Form, &pixels(1.0), &ScrollOffsets::default())[0].1.as_ref().unwrap().ir, "no drafts, no states: the bound frame");
}

/// f02 with its sign-in button pressed: the commands that came of it, and the world they live in.
struct Pressed {
    commands: Commands,
    binder: Binder,
    state: MemState,
    ledger: Ledger,
    drafts: Drafts,
    invocation: CommandInvocation,
    surface: String,
}

fn pressed() -> Pressed {
    let fixture = Fixture::F02LoginEffect;
    let set = fixture.load();
    let mut state = MemState::from_fixture(fixture);
    state::script(fixture, &mut state);
    let document = &set.surfaces[0];
    state.put(&document.provider_id, document);
    let limits = Limits::default();
    let resolved = resolve(document, &state, &limits).tree.expect("resolves");
    let mut ledger = Ledger::new();
    let mut binder = Binder::new(limits);
    binder.bind(resolved, &mut state, &mut ledger);
    let surface = document.record_key();
    let mut commands = Commands::new("renderer.test", 15_000, 500);
    let mut drafts = Drafts::new();
    let tree = binder.tree(&surface).unwrap();
    let act = Activation { node: nid("sign-in-button"), kind: ActivationKind::Press };
    let said = commands.activate(act, tree, &mut drafts, Timestamp(0), &mut SeqIds::new(), &mut state, &mut ledger);
    assert_eq!(said, vec![]);
    let invocation = commands.take_outbound().pop().expect("minted");
    Pressed { commands, binder, state, ledger, drafts, invocation, surface }
}

#[test]
fn a_busy_button_is_drawn_disabled_and_an_idle_one_is_not() {
    let world = pressed();
    let states = world.commands.view(&world.surface);
    assert!(states.get(&nid("sign-in-button")).busy);
    let (text, busy) = session_text(Fixture::F02LoginEffect, &world.drafts, &states);
    golden::check(&golden_dir(), "render-f02-login-effect-busy.txt", text.as_bytes());
    let disabled = Theme::std().colors["thing.control.disabled"];
    let fills = |rendered: &Rendered| rendered.ir.ops.iter().filter(|c| matches!(c, RenderOp::FillRect { fill: FillPaint::Solid(color), .. } if *color == disabled)).count();
    let (_, idle) = session_text(Fixture::F02LoginEffect, &Drafts::new(), &NodeStates::default());
    assert_eq!((fills(&idle), fills(&busy)), (0, 1));
}

#[test]
fn a_denied_mark_draws_one_error_stroke_over_the_marked_node() {
    let mut world = pressed();
    let result = CommandResult::denied(&world.invocation, seq(1), "no", None);
    let provider = world.binder.tree(&world.surface).unwrap().resolved().document().provider_id.clone();
    let address = Address { provider, schema: CommandResult::SCHEMA_NAME.into(), key: result.record_key() };
    let change = Change::Upsert(Entry { address, record: Record::Result(result) });
    let binder = &world.binder;
    world.commands.apply(&change, Timestamp(1), &|key| binder.tree(key), &mut world.drafts, &mut world.state, &mut world.ledger);
    let states = world.commands.view(&world.surface);
    assert_eq!(states.get(&nid("sign-in-button")).mark, Some(Mark::Denied { reason: "no".into() }));
    let (_, marked) = session_text(Fixture::F02LoginEffect, &world.drafts, &states);
    let (_, plain) = session_text(Fixture::F02LoginEffect, &Drafts::new(), &NodeStates::default());
    let error = Theme::std().colors["thing.error"];
    let strokes = |rendered: &Rendered| rendered.ir.ops.iter().filter(|c| matches!(c, RenderOp::StrokeRect { fill: FillPaint::Solid(color), .. } if *color == error)).count();
    assert_eq!((strokes(&plain), strokes(&marked)), (0, 1));
    let button = xywh(placed(&marked, "sign-in-button"));
    let stroke = marked.ir.ops.iter().find_map(|c| match c {
        RenderOp::StrokeRect { rect, radii, fill: FillPaint::Solid(color), .. } if *color == error => {
            Some(((rect.x, rect.y, rect.w, rect.h), *radii))
        }
        _ => None,
    });
    assert_eq!(stroke, Some((button, CornerRadii::uniform(4.0))));
}

#[test]
fn focus_ring_draws_one_stroke_on_f04_and_f05_and_hides_when_not_visible() {
    let drafts = Drafts::new();
    let states = NodeStates::default();
    let enabled = nid("enabled");
    let (text_f04, drawn_f04) = session_text_with_focus(Fixture::F04Form, &drafts, &states, Some(FocusView { node: &enabled, visible: true, window: true }));
    golden::check(&golden_dir(), "render-f04-form-focus.txt", text_f04.as_bytes());
    let (_, hidden_f04) = session_text_with_focus(Fixture::F04Form, &drafts, &states, Some(FocusView { node: &enabled, visible: false, window: true }));
    let (_, unfocused_win_f04) = session_text_with_focus(Fixture::F04Form, &drafts, &states, Some(FocusView { node: &enabled, visible: true, window: false }));
    let (_, plain_f04) = session_text(Fixture::F04Form, &drafts, &states);
    assert_eq!(hidden_f04.ir, plain_f04.ir);
    assert_eq!(unfocused_win_f04.ir, plain_f04.ir);
    assert_ne!(drawn_f04.ir, plain_f04.ir);
    let focus_color = Theme::std().colors["thing.focus"];
    assert!(
        drawn_f04.ir.ops.iter().any(|c| matches!(
            c,
            RenderOp::StrokeRect { rect, radii, fill: FillPaint::Solid(color), .. }
                if *color == focus_color && *radii == CornerRadii::uniform((rect.h * 0.5).min(rect.w * 0.5))
        )),
        "Toggle focus ring uses pill CornerRadii matching Toggle chrome"
    );

    let confirm = nid("confirm");
    let (text_f05, drawn_f05) = session_text_with_focus(Fixture::F05ModalOverlay, &drafts, &states, Some(FocusView { node: &confirm, visible: true, window: true }));
    golden::check(&golden_dir(), "render-f05-modal-overlay-focus.txt", text_f05.as_bytes());
    let (_, hidden_f05) = session_text_with_focus(Fixture::F05ModalOverlay, &drafts, &states, Some(FocusView { node: &confirm, visible: false, window: true }));
    let (_, plain_f05) = session_text(Fixture::F05ModalOverlay, &drafts, &states);
    assert_eq!(hidden_f05.ir, plain_f05.ir);
    assert_ne!(drawn_f05.ir, plain_f05.ir);
    assert!(
        drawn_f05.ir.ops.iter().any(|c| matches!(
            c,
            RenderOp::StrokeRect { radii, fill: FillPaint::Solid(color), .. }
                if *color == focus_color && *radii == CornerRadii::uniform(4.0)
        )),
        "Pixels Button focus ring uses 4.0 radius"
    );
}

#[test]
fn f04_chooser_open_golden() {
    let fixture = Fixture::F04Form;
    let set = fixture.load();
    let mut state = MemState::from_fixture(fixture);
    state::script(fixture, &mut state);
    let document = &set.surfaces[0];
    state.put(&document.provider_id, document);

    let mut core = Core::new(Config::new("renderer.test"), Box::new(FixedMeasure::pixels()));
    core.show(document.provider_id.clone(), document.record_key());
    let mut ids = SeqIds::new();
    core.frame(FrameInput { now: Timestamp(1), viewport: (800.0, 600.0), scale: 1.0, events: vec![] }, Ports { state: &mut state, ids: &mut ids });

    let key = |k| InputEvent::Key { key: k, modifiers: Modifiers::default(), repeat: false };
    let out = core.frame(
        FrameInput {
            now: Timestamp(2),
            viewport: (800.0, 600.0),
            scale: 1.0,
            events: vec![key(Key::Tab), key(Key::Tab), key(Key::Tab), key(Key::Enter)],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    assert!(balanced(&out.ir));
    let rendered = Rendered { ir: out.ir, placed: Vec::new(), diagnostics: out.diagnostics, hidden_by_host: Default::default(), clips: Vec::new() };
    let text = format!("surface {} viewport 800x600 scale 1 pixels\n{}", document.record_key(), text_form(&rendered));
    golden::check(&golden_dir(), "render-f04-form-chooser.txt", text.as_bytes());
}

#[test]
fn f02_edit_golden() {
    let fixture = Fixture::F02LoginEffect;
    let set = fixture.load();
    let mut state = MemState::from_fixture(fixture);
    state::script(fixture, &mut state);
    let document = &set.surfaces[0];
    state.put(&document.provider_id, document);

    let mut core = Core::new(Config::new("renderer.test"), Box::new(FixedMeasure::pixels()));
    core.show(document.provider_id.clone(), document.record_key());
    let mut ids = SeqIds::new();
    core.frame(FrameInput { now: Timestamp(1), viewport: (800.0, 600.0), scale: 1.0, events: vec![] }, Ports { state: &mut state, ids: &mut ids });

    let key = |k| InputEvent::Key { key: k, modifiers: Modifiers::default(), repeat: false };
    let out = core.frame(
        FrameInput {
            now: Timestamp(2),
            viewport: (800.0, 600.0),
            scale: 1.0,
            events: vec![
                key(Key::Tab),
                InputEvent::Text("ali".into()),
                InputEvent::Compose { text: "か".into(), cursor: Some((3, 3)) },
            ],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    assert!(balanced(&out.ir));
    let rendered = Rendered { ir: out.ir, placed: Vec::new(), diagnostics: out.diagnostics, hidden_by_host: Default::default(), clips: Vec::new() };
    let text = format!("surface {} viewport 800x600 scale 1 pixels\n{}", document.record_key(), text_form(&rendered));
    golden::check(&golden_dir(), "render-f02-login-effect-edit.txt", text.as_bytes());
}

#[test]
fn f04_edit_golden() {
    let fixture = Fixture::F04Form;
    let set = fixture.load();
    let mut state = MemState::from_fixture(fixture);
    state::script(fixture, &mut state);
    let document = &set.surfaces[0];
    state.put(&document.provider_id, document);

    let mut core = Core::new(Config::new("renderer.test"), Box::new(FixedMeasure::pixels()));
    core.show(document.provider_id.clone(), document.record_key());
    let mut ids = SeqIds::new();
    core.frame(FrameInput { now: Timestamp(1), viewport: (800.0, 600.0), scale: 1.0, events: vec![] }, Ports { state: &mut state, ids: &mut ids });

    let key = |k| InputEvent::Key { key: k, modifiers: Modifiers::default(), repeat: false };
    let shift_right = InputEvent::Key { key: Key::Right, modifiers: Modifiers { shift: true, ..Modifiers::default() }, repeat: false };
    let out = core.frame(
        FrameInput {
            now: Timestamp(2),
            viewport: (800.0, 600.0),
            scale: 1.0,
            events: vec![key(Key::Tab), key(Key::Tab), key(Key::Tab), key(Key::Tab), key(Key::Home), shift_right.clone(), shift_right],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    assert!(balanced(&out.ir));
    let rendered = Rendered { ir: out.ir, placed: Vec::new(), diagnostics: out.diagnostics, hidden_by_host: Default::default(), clips: Vec::new() };
    let text = format!("surface {} viewport 800x600 scale 1 pixels\n{}", document.record_key(), text_form(&rendered));
    golden::check(&golden_dir(), "render-f04-form-edit.txt", text.as_bytes());
}

#[test]
fn text_input_caret_selection_and_composition_decorations() {
    let theme = Theme::std();
    let caret_color = theme.color("thing.caret").unwrap();
    let comp_color = theme.color("thing.composition").unwrap();
    let sel_color = theme.color("thing.selection").unwrap();
    let focus_color = theme.color("thing.focus").unwrap();
    assert!(caret_color.a.get() < 255, "thing.caret must be translucent so paint::tint preserves glyphs");
    assert!(comp_color.a.get() < 255, "thing.composition must be translucent so paint::tint preserves glyphs");

    // 1. Caret draws on pointer focus (visible=false, window=true), hides on window=false and unfocused
    let set = Fixture::F04Form.load();
    let mut state = MemState::from_fixture(Fixture::F04Form);
    state::script(Fixture::F04Form, &mut state);
    let port_id = nid("port");
    let count_color = |rendered: &Rendered, c: &Rgba| {
        rendered.ir.ops.iter().filter(|cmd| matches!(cmd, RenderOp::FillRect { fill: FillPaint::Solid(color), .. } if color == c)).count()
    };
    let count_stroke = |rendered: &Rendered, c: &Rgba| {
        rendered.ir.ops.iter().filter(|cmd| matches!(cmd, RenderOp::StrokeRect { fill: FillPaint::Solid(color), .. } if color == c)).count()
    };

    let (_, base) = session_text(Fixture::F04Form, &Drafts::new(), &NodeStates::default());
    assert_eq!(count_color(&base, &caret_color), 0);

    let (_, ptr_focus) = session_text_with_focus(Fixture::F04Form, &Drafts::new(), &NodeStates::default(), Some(FocusView { node: &port_id, visible: false, window: true }));
    assert_eq!(count_color(&ptr_focus, &caret_color), 1, "pointer focus must draw caret");
    assert_eq!(count_stroke(&ptr_focus, &focus_color), 0, "pointer focus must not draw focus ring");
    assert!(balanced(&ptr_focus.ir));

    let (_, win_unfocused) = session_text_with_focus(Fixture::F04Form, &Drafts::new(), &NodeStates::default(), Some(FocusView { node: &port_id, visible: true, window: false }));
    assert_eq!(count_color(&win_unfocused, &caret_color), 0, "unfocused window must hide caret");
    assert_eq!(count_stroke(&win_unfocused, &focus_color), 0, "unfocused window must hide focus ring");

    // 2. Multiline selection draws one FillRect per overlapping line UNDER Text and suppresses caret
    let mut ml_style = plain();
    ml_style.direction = Direction::Column;
    ml_style.size = size2(px(80.0), px(96.0));
    let ml_node = Node::TextInput(TextInputNode {
        common: common("ml"),
        multiline: true,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("abc\ndef"),
        submit: command("dismiss"),
        on_change: None,
        enabled: None,
        read_only: None,
        max_length: None,
    });
    let mut ml_core = Core::new(Config::new("renderer.test"), Box::new(FixedMeasure::pixels()));
    let ml_doc = surface_of(flat("root", ml_style, vec![ml_node]));
    let mut ml_state = MemState::new();
    ml_state.put(&ml_doc.provider_id, &ml_doc);
    ml_core.show(ml_doc.provider_id.clone(), ml_doc.record_key());
    let mut ids = SeqIds::new();
    ml_core.frame(FrameInput { now: Timestamp(1), viewport: (400.0, 300.0), scale: 1.0, events: vec![] }, Ports { state: &mut ml_state, ids: &mut ids });
    let sel_out = ml_core.frame(
        FrameInput {
            now: Timestamp(2),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![
                InputEvent::Key { key: Key::Tab, modifiers: Modifiers::default(), repeat: false },
                InputEvent::Key { key: Key::Char('a'), modifiers: Modifiers { ctrl: true, ..Modifiers::default() }, repeat: false },
            ],
        },
        Ports { state: &mut ml_state, ids: &mut ids },
    );
    assert!(balanced(&sel_out.ir));
    let sel_indices: Vec<usize> = sel_out
        .ir
        .ops
        .iter()
        .enumerate()
        .filter_map(|(i, cmd)| matches!(cmd, RenderOp::FillRect { fill: FillPaint::Solid(color), .. } if *color == sel_color).then_some(i))
        .collect();
    let text_indices: Vec<usize> = sel_out
        .ir
        .ops
        .iter()
        .enumerate()
        .filter_map(|(i, cmd)| matches!(cmd, RenderOp::Text { .. }).then_some(i))
        .collect();
    assert_eq!(sel_indices.len(), 2, "two-line selection must emit two FillRects");
    assert_eq!(text_indices.len(), 2);
    assert!(*sel_indices.iter().max().unwrap() < *text_indices.iter().min().unwrap(), "selection must draw under text");
    assert!(!sel_out.ir.ops.iter().any(|c| matches!(c, RenderOp::FillRect { fill: FillPaint::Solid(color), .. } if *color == caret_color)), "non-collapsed selection hides caret");

    // 3. Focused empty TextInput draws caret at (inner.x, inner.y)
    let f02_set = Fixture::F02LoginEffect.load();
    let mut f02_state = MemState::from_fixture(Fixture::F02LoginEffect);
    state::script(Fixture::F02LoginEffect, &mut f02_state);
    let user_id = nid("username");
    let (_, empty_focused) = session_text_with_focus(Fixture::F02LoginEffect, &Drafts::new(), &NodeStates::default(), Some(FocusView { node: &user_id, visible: true, window: true }));
    let user_content = placed(&empty_focused, "username").content.expect("content rect");
    let empty_caret = empty_focused
        .ir
        .ops
        .iter()
        .find_map(|c| match c {
            RenderOp::FillRect { rect, fill: FillPaint::Solid(color), .. } if *color == caret_color => Some(*rect),
            _ => None,
        })
        .expect("empty focused TextInput must draw caret");
    assert_eq!((empty_caret.x, empty_caret.y), (user_content.x, user_content.y));
    let _ = f02_set;

    // 4. Vertically scrolled multiline TextInput culls off-screen lines/selection/caret and translates by -view
    let mut scroll_style = plain();
    scroll_style.direction = Direction::Row;
    scroll_style.size = size2(px(100.0), px(36.0)); // content height 32px = exact 2 lines (y=0..16, 16..32)
    scroll_style.min_size = size2(px(100.0), px(36.0));
    let sc_node = Node::TextInput(TextInputNode {
        common: common("sc"),
        multiline: true,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("l0\nl1\nl2\nl3\nl4"),
        submit: command("dismiss"),
        on_change: None,
        enabled: None,
        read_only: None,
        max_length: None,
    });
    let sc_doc = surface_of(flat("root", scroll_style, vec![sc_node]));
    let mut sc_state = MemState::new();
    sc_state.put(&sc_doc.provider_id, &sc_doc);
    let mut sc_core = Core::new(Config::new("renderer.test"), Box::new(FixedMeasure::pixels()));
    sc_core.show(sc_doc.provider_id.clone(), sc_doc.record_key());
    let mut sc_ids = SeqIds::new();
    sc_core.frame(FrameInput { now: Timestamp(1), viewport: (400.0, 300.0), scale: 1.0, events: vec![] }, Ports { state: &mut sc_state, ids: &mut sc_ids });
    // Tab focuses `sc` at end (l4) -> view.1 scrolls to 48px (showing lines l3 and l4, culling l0..l2)
    let key = |k| InputEvent::Key { key: k, modifiers: Modifiers::default(), repeat: false };
    let scrolled = sc_core.frame(
        FrameInput { now: Timestamp(2), viewport: (400.0, 300.0), scale: 1.0, events: vec![key(Key::Tab)] },
        Ports { state: &mut sc_state, ids: &mut sc_ids },
    );
    let drawn_lines: Vec<(f32, String)> = scrolled
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::Text { origin, run: TextRunRef::Glyphs { glyphs, .. }, .. } => {
                Some((origin.1, scrolled.ir.glyphs(*glyphs).unwrap().iter().filter_map(|g| char::from_u32(g.id)).collect()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(drawn_lines, vec![(2.0, "l3".to_string()), (18.0, "l4".to_string())]);
    let sc_caret = scrolled
        .ir
        .ops
        .iter()
        .find_map(|c| match c {
            RenderOp::FillRect { rect, fill: FillPaint::Solid(color), .. } if *color == caret_color => Some(*rect),
            _ => None,
        })
        .expect("scrolled caret");
    assert_eq!(sc_caret.y, 18.0);

    // Ctrl+Home scrolls view.1 back to 0: l0 and l1 draw, l2 (starting at y == inner.h) is culled
    let at_top = sc_core.frame(
        FrameInput {
            now: Timestamp(3),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![InputEvent::Key { key: Key::Home, modifiers: Modifiers { ctrl: true, ..Modifiers::default() }, repeat: false }],
        },
        Ports { state: &mut sc_state, ids: &mut sc_ids },
    );
    let top_lines: Vec<(f32, String)> = at_top
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::Text { origin, run: TextRunRef::Glyphs { glyphs, .. }, .. } => {
                Some((origin.1, at_top.ir.glyphs(*glyphs).unwrap().iter().filter_map(|g| char::from_u32(g.id)).collect()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(top_lines, vec![(2.0, "l0".to_string()), (18.0, "l1".to_string())]);

    // 5. Scrolled selection & multi-line composition cull off-screen rects at exact view boundaries
    let count_color_in = |out: &thing_core::FrameOutput, c: &Rgba| {
        out.ir.ops.iter().filter(|cmd| matches!(cmd, RenderOp::FillRect { fill: FillPaint::Solid(color), .. } if *color == *c)).count()
    };
    let sel_rect_ys = |out: &thing_core::FrameOutput| -> Vec<f32> {
        out.ir
            .ops
            .iter()
            .filter_map(|cmd| match cmd {
                RenderOp::FillRect { rect, fill: FillPaint::Solid(color), .. } if *color == sel_color => Some(rect.y),
                _ => None,
            })
            .collect()
    };
    let shift_up = InputEvent::Key { key: Key::Up, modifiers: Modifiers { shift: true, ..Modifiers::default() }, repeat: false };
    let shift_home = InputEvent::Key { key: Key::Home, modifiers: Modifiers { shift: true, ..Modifiers::default() }, repeat: false };
    let ctrl_shift_end = InputEvent::Key { key: Key::End, modifiers: Modifiers { ctrl: true, shift: true, ..Modifiers::default() }, repeat: false };
    // Currently at l0 (view.1 = 0); move down to l2 (view.1 = 16), then Ctrl+Shift+End (anchor=l2, focus=l4, view.1=48):
    // l2 (r.y + r.h == 48 == view.1) MUST be culled above; only l3 and l4 emit selection FillRects.
    let sel_top_culled = sc_core.frame(
        FrameInput {
            now: Timestamp(4),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![key(Key::Down), key(Key::Down), ctrl_shift_end],
        },
        Ports { state: &mut sc_state, ids: &mut sc_ids },
    );
    assert_eq!(sel_rect_ys(&sel_top_culled), vec![2.0, 18.0], "l2 at r.y+r.h == view.1 must be culled");

    // Move to end of l3 (Up from l4 -> l3, End), then Shift+Up twice + Shift+Home -> anchor=end(l3), focus=start(l1), view.1=16:
    // l3 (r.y == 48 == view.1 + inner.h) MUST be culled below; only l1 and l2 emit selection FillRects.
    let sel_bot_culled = sc_core.frame(
        FrameInput {
            now: Timestamp(5),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![key(Key::Up), key(Key::End), shift_up.clone(), shift_up, shift_home],
        },
        Ports { state: &mut sc_state, ids: &mut sc_ids },
    );
    assert_eq!(sel_rect_ys(&sel_bot_culled), vec![2.0, 18.0], "l3 at r.y == view.1+inner.h must be culled");

    // Multi-line composition spanning 4 lines in a 2-line box:
    // cursor=None reveals c3 (view.1=32): c0 and c1 (r.y+r.h == 32 == view.1) are culled; only c2 and c3 emit FillRects.
    let comp_top_culled = sc_core.frame(
        FrameInput {
            now: Timestamp(6),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![
                InputEvent::Key { key: Key::Char('a'), modifiers: Modifiers { ctrl: true, ..Modifiers::default() }, repeat: false },
                key(Key::Backspace),
                InputEvent::Compose { text: "c0\nc1\nc2\nc3".into(), cursor: None },
            ],
        },
        Ports { state: &mut sc_state, ids: &mut sc_ids },
    );
    assert_eq!(count_color_in(&comp_top_culled, &comp_color), 2, "composition above view.1 must be culled");

    // cursor=(0,0) reveals c0 (view.1=0): c2 (r.y == 32 == view.1+inner.h) and c3 are culled; only c0 and c1 emit FillRects.
    let comp_bot_culled = sc_core.frame(
        FrameInput {
            now: Timestamp(7),
            viewport: (400.0, 300.0),
            scale: 1.0,
            events: vec![InputEvent::Compose { text: "c0\nc1\nc2\nc3".into(), cursor: Some((0, 0)) }],
        },
        Ports { state: &mut sc_state, ids: &mut sc_ids },
    );
    assert_eq!(count_color_in(&comp_bot_culled, &comp_color), 2, "composition at/below view.1+inner.h must be culled");
    let _ = set;
}

#[test]
fn button_renders_rounded_corners() {
    let make_btn = || {
        Node::Button(ButtonNode {
            common: common("btn"),
            content: vec![text("label", "Hide")],
            on_activate: command("dismiss"),
            enabled: lit_bool(true),
            active: None,
            tooltip_node: None,
            arg: None,
        })
    };

    let px_out = rendered(flat("root", plain(), vec![make_btn()]));
    assert!(
        matches!(
            px_out.ir.ops.as_slice(),
            [
                RenderOp::FillRect { radii: fr, .. },
                RenderOp::StrokeRect { radii: sr, .. },
                RenderOp::Text { .. }
            ] if *fr == CornerRadii::uniform(4.0) && *sr == CornerRadii::uniform(4.0)
        ),
        "Button should render with 4.0 radius: {:?}",
        px_out.ir.ops
    );
}

#[test]
fn render_ir_lifo_span_bounds_debug_and_affine_then() {
    struct NonDebug;
    let span_nd: IrSpan<NonDebug> = IrSpan::new(3, 5);
    let idx_nd: IrIndex<NonDebug> = IrIndex::new(7);
    assert!(format!("{span_nd:?}").contains("off: 3"));
    assert!(format!("{idx_nd:?}").contains("index: 7"));

    // Strict LIFO: nested succeeds, interleaved fails.
    let mut lifo_ok = RenderIr::default();
    lifo_ok.push_op(RenderOp::ClipPush { rect: rect(0.0, 0.0, 10.0, 10.0), radii: CornerRadii::ZERO });
    lifo_ok.push_op(RenderOp::TransformPush { matrix: Affine2D::IDENTITY });
    lifo_ok.push_op(RenderOp::OpacityPush { alpha: 0.5 });
    lifo_ok.push_op(RenderOp::OpacityPop);
    lifo_ok.push_op(RenderOp::TransformPop);
    lifo_ok.push_op(RenderOp::ClipPop);
    assert!(balanced(&lifo_ok));
    assert_eq!(validate(&lifo_ok), Ok(()));

    let mut lifo_bad = RenderIr::default();
    lifo_bad.push_op(RenderOp::ClipPush { rect: rect(0.0, 0.0, 10.0, 10.0), radii: CornerRadii::ZERO });
    lifo_bad.push_op(RenderOp::TransformPush { matrix: Affine2D::IDENTITY });
    lifo_bad.push_op(RenderOp::ClipPop);
    lifo_bad.push_op(RenderOp::TransformPop);
    assert!(!balanced(&lifo_bad));
    assert_eq!(validate(&lifo_bad), Err(RenderIrError::UnbalancedStack));

    // Empty-span start > len, checked_add overflow, and UTF-8 char boundary.
    let mut span_ir = RenderIr::default();
    span_ir.push_str("€"); // 3 bytes
    assert_eq!(span_ir.str(IrSpan::new(10, 0)), None);
    assert_eq!(span_ir.str(IrSpan::new(u32::MAX, 1)), None);
    assert_eq!(span_ir.str(IrSpan::new(u32::MAX, u32::MAX)), None);
    assert_eq!(span_ir.str(IrSpan::new(0, 1)), None);
    assert_eq!(span_ir.str(IrSpan::new(0, 3)), Some("€"));
    assert_eq!(span_ir.points(IrSpan::new(1, 0)), None);

    let mut empty_oob = span_ir.clone();
    empty_oob.push_op(RenderOp::Image { rect: rect(0.0, 0.0, 1.0, 1.0), uri: IrSpan::new(10, 0), alt: IrSpan::EMPTY });
    assert!(matches!(validate(&empty_oob), Err(RenderIrError::InvalidSpan { table: "strings", .. })));

    let mut overflow_span = span_ir.clone();
    overflow_span.push_op(RenderOp::Polyline { points: IrSpan::new(u32::MAX, 2), width: 1.0, cap: StrokeCap::Butt, join: StrokeJoin::Miter, color: rgba_u8(1, 2, 3, 255) });
    assert!(matches!(validate(&overflow_span), Err(RenderIrError::InvalidSpan { table: "points", .. })));

    let mut bad_utf8 = span_ir;
    bad_utf8.push_op(RenderOp::Embed { rect: rect(0.0, 0.0, 1.0, 1.0), slot_kind: IrSpan::new(0, 1), slot_id: IrSpan::EMPTY });
    assert!(matches!(validate(&bad_utf8), Err(RenderIrError::InvalidUtf8 { off: 0, len: 1 })));

    // Affine2D::then composition: rotate(+pi/2) in Y-down maps (1, 0) -> (0, 1), then translate(10, 20) -> (10, 21).
    let xf = Affine2D::rotate(std::f32::consts::FRAC_PI_2).then(Affine2D::translate(10.0, 20.0));
    let (px, py) = xf.transform_point((1.0, 0.0));
    assert!((px - 10.0).abs() < 1e-5 && (py - 21.0).abs() < 1e-5, "got ({px}, {py})");
    let inv = xf.inverse().unwrap();
    let (rx, ry) = inv.transform_point((px, py));
    assert!((rx - 1.0).abs() < 1e-5 && ry.abs() < 1e-5);
    assert!(Affine2D::scale(0.0, 1.0).inverse().is_none());
    assert!(Affine2D::scale(2.0, 3.0).is_axis_aligned_rect());
    assert!(!Affine2D::rotate(0.25).is_axis_aligned_rect());
}

#[test]
fn render_ir_validate_sweeps_side_tables_and_rejects_invalid_ops() {
    let white = rgba_u8(255, 255, 255, 255);
    let black = rgba_u8(0, 0, 0, 255);

    // Unreferenced poison side-table entries fail unconditional sweep.
    let mut poison_glyph = RenderIr::default();
    poison_glyph.push_glyphs(&[thing_core::layout::Glyph { id: 1, x: f32::NAN, y: 0.0 }]);
    assert!(validate(&poison_glyph).is_err());

    let mut poison_pt = RenderIr::default();
    poison_pt.push_points(&[(f32::INFINITY, 1.0)]);
    assert!(validate(&poison_pt).is_err());

    let mut poison_path = RenderIr::default();
    poison_path.push_path_ops(&[PathOp::Line { x0: 0.0, y0: 0.0, w0: 1.0, x1: 5.0, y1: 0.0, w1: 1.0, cap: StrokeCap::Round }]);
    assert!(validate(&poison_path).is_err());

    let mut poison_shadow = RenderIr::default();
    poison_shadow.push_shadow(DropShadow { offset: (0.0, 0.0), blur_px: -1.0, color: black });
    assert!(validate(&poison_shadow).is_err());

    let mut poison_axis = RenderIr::default();
    poison_axis.push_axes(&[FontAxis { tag: FontTag::WGHT, value: f32::NAN }]);
    assert!(validate(&poison_axis).is_err());

    // Gradient edge cases: empty stops, out-of-range, decreasing, Radial radius <= 0.
    let mut grad_empty = RenderIr::default();
    grad_empty.push_gradient(Gradient { kind: GradientKind::Linear { start: (0.0, 0.0), end: (1.0, 0.0) }, stops: IrSpan::EMPTY });
    assert!(validate(&grad_empty).is_err());

    let mut grad_oob = RenderIr::default();
    grad_oob.push_stops(&[GradientStop { offset: 1.5, color: white }]);
    assert!(validate(&grad_oob).is_err());

    let mut grad_dec = RenderIr::default();
    let dec_stops = grad_dec.push_stops(&[
        GradientStop { offset: 0.8, color: white },
        GradientStop { offset: 0.2, color: black },
    ]);
    grad_dec.push_gradient(Gradient { kind: GradientKind::Linear { start: (0.0, 0.0), end: (1.0, 0.0) }, stops: dec_stops });
    assert!(validate(&grad_dec).is_err());

    let mut grad_rad = RenderIr::default();
    let ok_stops = grad_rad.push_stops(&[GradientStop { offset: 0.0, color: white }]);
    grad_rad.push_gradient(Gradient { kind: GradientKind::Radial { center: (0.0, 0.0), radius: 0.0 }, stops: ok_stops });
    assert!(validate(&grad_rad).is_err());

    // Negative w/h, NaN opacity, negative shadow, bad stroke widths & miter_limit < 1, DoubleStroke.
    for bad_op in [
        RenderOp::FillRect { rect: rect(0.0, 0.0, -1.0, 5.0), radii: CornerRadii::ZERO, fill: FillPaint::Solid(white), shadow: None },
        RenderOp::FillRect { rect: rect(0.0, 0.0, 5.0, f32::NAN), radii: CornerRadii::ZERO, fill: FillPaint::Solid(white), shadow: None },
        RenderOp::StrokeRect { rect: rect(0.0, 0.0, 5.0, 5.0), radii: CornerRadii::ZERO, width: 0.0, fill: FillPaint::Solid(white), shadow: None },
        RenderOp::StrokeRect { rect: rect(0.0, 0.0, 5.0, 5.0), radii: CornerRadii::ZERO, width: f32::NAN, fill: FillPaint::Solid(white), shadow: None },
        RenderOp::Polyline { points: IrSpan::EMPTY, width: -1.0, cap: StrokeCap::Butt, join: StrokeJoin::Miter, color: white },
        RenderOp::ClipPush { rect: rect(0.0, 0.0, 5.0, -1.0), radii: CornerRadii::ZERO },
    ] {
        let mut ir = RenderIr::default();
        ir.push_op(bad_op);
        if matches!(bad_op, RenderOp::ClipPush { .. }) {
            ir.push_op(RenderOp::ClipPop);
        }
        assert!(validate(&ir).is_err(), "expected error for {bad_op:?}");
    }

    for bad_alpha in [-0.01, 1.01, f32::NAN, f32::INFINITY] {
        let mut ir = RenderIr::default();
        ir.push_op(RenderOp::OpacityPush { alpha: bad_alpha });
        ir.push_op(RenderOp::OpacityPop);
        assert_eq!(validate(&ir), Err(RenderIrError::InvalidOpacity));
    }

    // DoubleStroke rejection on pre-expanded PathOps with Path.stroke = Some(_).
    for pre_op in [
        PathOp::Line { x0: 0.0, y0: 0.0, w0: 1.0, x1: 10.0, y1: 0.0, w1: 1.0, cap: StrokeCap::Butt },
        PathOp::Arc { cx: 5.0, cy: 5.0, radius: 4.0, start_rad: 0.0, end_rad: 1.0, stroke_width: 2.0 },
        PathOp::Rect { x: 0.0, y: 0.0, w: 5.0, h: 5.0, stroke_width: Some(1.0) },
        PathOp::Circle { cx: 5.0, cy: 5.0, r: 3.0, stroke_width: Some(1.0) },
        PathOp::RoundedRect { x: 0.0, y: 0.0, w: 5.0, h: 5.0, radii: CornerRadii::uniform(1.0), stroke_width: Some(1.0) },
    ] {
        let mut ir = RenderIr::default();
        let ops = ir.push_path_ops(&[pre_op]);
        ir.push_op(RenderOp::Path {
            origin: (0.0, 0.0),
            ops,
            cache_key: None,
            fill: Some(FillPaint::Solid(white)),
            stroke: Some(StrokeStyle::default()),
            stroke_paint: Some(FillPaint::Solid(black)),
            shadow: None,
        });
        assert_eq!(validate(&ir), Err(RenderIrError::DoubleStroke));
    }

    // StrokeStyle miter_limit < 1 or NaN rejected.
    for bad_miter in [0.99, f32::NAN] {
        let mut ir = RenderIr::default();
        let ops = ir.push_path_ops(&[PathOp::MoveTo { x: 0.0, y: 0.0 }, PathOp::LineTo { x: 10.0, y: 0.0 }]);
        ir.push_op(RenderOp::Path {
            origin: (0.0, 0.0),
            ops,
            cache_key: None,
            fill: None,
            stroke: Some(StrokeStyle { miter_limit: bad_miter, ..StrokeStyle::default() }),
            stroke_paint: Some(FillPaint::Solid(black)),
            shadow: None,
        });
        assert!(validate(&ir).is_err());
    }
}

#[test]
fn text_style_axes_palette_and_shadow_forward_into_render_ir() {
    let mut theme = Theme::std();
    let shadow = DropShadow { offset: (1.0, 2.0), blur_px: 3.0, color: rgba_u8(0, 0, 0, 180) };
    let axes = vec![FontAxis { tag: FontTag::WGHT, value: 650.0 }];
    let features = vec![FontFeature { tag: FontTag::CALT, value: 1, start: 0, end: 10 }];
    theme.text.insert(
        "hud".into(),
        TextStyle {
            color: rgba_u8(240, 245, 255, 255),
            font: Some(FontId(0)),
            size: 18.0,
            axes: axes.clone(),
            features,
            palette: Some(2),
            shadow: Some(shadow),
            underline: false,
            bold: false,
            italic: false,
        },
    );
    let node = Node::Text(TextNode {
        common: common("t"),
        content: lit_text("HUD"),
        style_token: "hud".into(),
        wrap: false,
        max_lines: None,
        selectable: false,
        axes: vec![],
        features: vec![],
        palette: None,
        ellipsis: None,
        spans: None,
    });
    let tree = bind(&mut MemState::new(), &surface_of(flat("root", plain(), vec![node]))).unwrap();
    let frame = pixels(1.0);
    let laid = layout(&tree, &frame, &mut *measure(&frame)).unwrap();
    let scroll = ScrollOffsets::default();
    let rendered = render(&tree, &laid, &input(&frame, &scroll, &theme), &mut *measure(&frame));
    assert_eq!(validate(&rendered.ir), Ok(()));
    let text_op = rendered.ir.ops.iter().find_map(|op| match op {
        RenderOp::Text { run: TextRunRef::Glyphs { axes: a, palette, .. }, shadow: s, .. } => Some((*a, *palette, *s)),
        _ => None,
    }).expect("glyph text op");
    assert_eq!(rendered.ir.axes(text_op.0), Some(axes.as_slice()));
    assert_eq!(text_op.1, Some(2));
    assert_eq!(rendered.ir.shadow(text_op.2.unwrap()), Some(&shadow));
}

#[test]
fn border_exceeding_laid_size_clamps_clip_and_skips_zero_scrollbar_thumbs() {
    use thing_core::layout::LaidNode;

    let thumb_color = color("thing.scrollbar.thumb");
    for border_w in [15.0f64, 5000.0] {
        let mut style = BoxStyle { overflow: Overflow::Scroll, ..sized(20.0, 20.0) };
        style.min_size = size2(px(0.0), px(0.0));
        let paint = Paint {
            background: Some(solid(ColorVal::Token(ThemeToken { name: "thing.surface".into() }))),
            border: Some(Border { fill: solid(ColorVal::Rgba(rgba_u8(1, 2, 3, 255))), width: val_f64(border_w) }),
            radii: radii(0.0),
            shadow: None,
        };
        let pane = bx("pane", style, paint, vec![]);
        let root = flat("root", plain(), vec![pane]);
        let frame = pixels(1.0);
        let (laid, rendered) = inline(root, &frame, &ScrollOffsets::default());

        let laid_pane = laid.nodes.iter().find(|n| n.id.as_str() == "pane").unwrap();
        let clip = laid_pane.clip.expect("scroll box has clip");
        assert!(clip.w >= 0.0 && clip.h >= 0.0, "border={border_w}: negative clip {clip:?}");
        assert_eq!(laid_pane.max_scroll, Some((0.0, 0.0)), "border={border_w}: inflated max_scroll");
        assert_eq!(fills_of(&rendered, "thing.scrollbar.thumb"), vec![], "border={border_w}: no zero-extent thumb");
        assert!(
            !rendered.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == thumb_color)),
            "border={border_w}: unexpected scrollbar FillRect"
        );
        assert_eq!(validate(&rendered.ir), Ok(()));
    }

    // Painter::close skips zero-extent scrollbar thumbs even if max_scroll > 0 with 0-width/0-height clip,
    // and Painter::logical preserves NaN so validate(&ir) catches it instead of swallowing it.
    let tree = bind(&mut MemState::new(), &surface_of(flat("root", plain(), vec![bx("s", BoxStyle { overflow: Overflow::Scroll, ..sized(20.0, 20.0) }, filled("thing.surface"), vec![])]))).unwrap();
    let frame = pixels(1.0);
    let zero_clip_laid = LaidTree {
        nodes: vec![
            LaidNode {
                id: nid("root"),
                parent: None,
                rect: rect(0.0, 0.0, 800.0, 600.0),
                content: None,
                max_scroll: None,
                clip: None,
                control: None,
            },
            LaidNode {
                id: nid("s"),
                parent: Some(0),
                rect: rect(0.0, 0.0, 20.0, 20.0),
                content: Some((20.0, 100.0)),
                max_scroll: Some((50.0, 50.0)),
                clip: Some(rect(0.0, 0.0, 0.0, 10.0)),
                control: None,
            },
        ],
        diagnostics: vec![],
    };
    let scroll = ScrollOffsets::default();
    let theme = Theme::std();
    let rendered_zero_clip = render(&tree, &zero_clip_laid, &input(&frame, &scroll, &theme), &mut *measure(&frame));
    assert_eq!(fills_of(&rendered_zero_clip, "thing.scrollbar.thumb"), vec![]);
    assert_eq!(validate(&rendered_zero_clip.ir), Ok(()));

    let nan_laid = LaidTree {
        nodes: vec![LaidNode {
            id: nid("s"),
            parent: None,
            rect: rect(0.0, 0.0, f32::NAN, 20.0),
            content: None,
            max_scroll: None,
            clip: None,
            control: None,
        }],
        diagnostics: vec![],
    };
    let rendered_nan = render(&tree, &nan_laid, &input(&frame, &scroll, &theme), &mut *measure(&frame));
    assert!(matches!(validate(&rendered_nan.ir), Err(RenderIrError::InvalidGeometry(_))));
}

#[test]
fn asymmetric_radii_clip_inset_and_invalid_radii_single_diagnostic() {
    let paint = Paint {
        background: Some(solid(ColorVal::Rgba(rgba_u8(10, 20, 30, 255)))),
        border: Some(Border {
            fill: solid(ColorVal::Rgba(rgba_u8(40, 50, 60, 255))),
            width: val_f64(3.0),
        }),
        radii: thing_contract::CornerRadii { tl: val_f64(10.0), tr: val_f64(4.0), br: val_f64(12.0), bl: val_f64(2.0) },
        shadow: None,
    };
    let root = flat(
        "root",
        plain(),
        vec![bx("pane", BoxStyle { overflow: Overflow::Clip, ..sized(100.0, 50.0) }, paint, vec![])],
    );
    let (_, rendered) = inline(root, &pixels(1.0), &ScrollOffsets::default());
    assert_eq!(validate(&rendered.ir), Ok(()));
    assert!(rendered.diagnostics.is_empty());
    assert!(matches!(
        &rendered.ir.ops[0],
        RenderOp::FillRect { radii, .. } if *radii == CornerRadii { tl: 10.0, tr: 4.0, br: 12.0, bl: 2.0 }
    ));
    assert!(matches!(
        &rendered.ir.ops[2],
        RenderOp::ClipPush { radii, .. } if *radii == CornerRadii { tl: 7.0, tr: 1.0, br: 9.0, bl: 0.0 }
    ));

    // Invalid corner radius on a clipped BoxNode emits StyleValueInvalid ONCE (not twice for Fill+Clip).
    let bad_paint = Paint {
        background: Some(solid(ColorVal::Rgba(rgba_u8(10, 20, 30, 255)))),
        border: None,
        radii: thing_contract::CornerRadii { tl: val_f64(-2.0), tr: val_f64(8.0), br: val_f64(-1.0), bl: val_f64(4.0) },
        shadow: None,
    };
    let bad_root = flat(
        "root",
        plain(),
        vec![bx("bad-pane", BoxStyle { overflow: Overflow::Clip, ..sized(100.0, 50.0) }, bad_paint, vec![])],
    );
    let (_, bad_rendered) = inline(bad_root, &pixels(1.0), &ScrollOffsets::default());
    assert_eq!(validate(&bad_rendered.ir), Ok(()));
    let style_diags: Vec<_> = bad_rendered
        .diagnostics
        .iter()
        .filter(|d| d.code == Code::StyleValueInvalid && d.node.as_ref().map(|n| n.as_str()) == Some("bad-pane"))
        .collect();
    assert_eq!(style_diags.len(), 1, "clipped BoxNode must emit lower_radii diagnostic only once: {style_diags:?}");
    assert!(matches!(
        &bad_rendered.ir.ops[0],
        RenderOp::FillRect { radii, .. } if *radii == CornerRadii { tl: 0.0, tr: 8.0, br: 0.0, bl: 4.0 }
    ));
}

#[test]
fn box_drop_shadow_emits_at_most_once_and_drops_invalid() {
    let sh = thing_contract::DropShadow {
        offset_x: val_f64(1.0),
        offset_y: val_f64(2.0),
        blur_px: val_f64(4.0),
        color: ColorVal::Rgba(rgba_u8(0, 0, 0, 128)),
    };
    let bg = solid(ColorVal::Rgba(rgba_u8(10, 10, 10, 255)));
    let border = Border {
        fill: solid(ColorVal::Rgba(rgba_u8(20, 20, 20, 255))),
        width: val_f64(2.0),
    };

    // bg + border: shadow on FillRect only.
    let both_root = flat(
        "root",
        plain(),
        vec![bx(
            "both",
            sized(40.0, 40.0),
            Paint { background: Some(bg.clone()), border: Some(border.clone()), radii: radii(0.0), shadow: Some(sh.clone()) },
            vec![],
        )],
    );
    let (_, both_r) = inline(both_root, &pixels(1.0), &ScrollOffsets::default());
    assert_eq!(both_r.ir.shadows.len(), 1);
    assert!(matches!(both_r.ir.ops[0], RenderOp::FillRect { shadow: Some(_), .. }));
    assert!(matches!(both_r.ir.ops[1], RenderOp::StrokeRect { shadow: None, .. }));

    // border only: shadow on StrokeRect.
    let border_root = flat(
        "root",
        plain(),
        vec![bx(
            "border-only",
            sized(40.0, 40.0),
            Paint { background: None, border: Some(border), radii: radii(0.0), shadow: Some(sh.clone()) },
            vec![],
        )],
    );
    let (_, border_r) = inline(border_root, &pixels(1.0), &ScrollOffsets::default());
    assert_eq!(border_r.ir.shadows.len(), 1);
    assert!(matches!(border_r.ir.ops[0], RenderOp::StrokeRect { shadow: Some(_), .. }));

    // neither bg nor border: shadow dropped (0 shadows in side table).
    let neither_root = flat(
        "root",
        plain(),
        vec![bx(
            "neither",
            sized(40.0, 40.0),
            Paint { background: None, border: None, radii: radii(0.0), shadow: Some(sh) },
            vec![],
        )],
    );
    let (_, neither_r) = inline(neither_root, &pixels(1.0), &ScrollOffsets::default());
    assert_eq!(neither_r.ir.shadows.len(), 0);
    assert!(neither_r.ir.ops.is_empty());
}

#[test]
fn gradient_lowering_and_invalid_gradient_rejection() {
    let lin = thing_contract::FillPaint::Gradient(thing_contract::Gradient {
        gradient_kind: thing_contract::GradientKind::Linear(thing_contract::LinearGradient {
            start_x: fin(0.0),
            start_y: fin(0.0),
            end_x: fin(1.0),
            end_y: fin(1.0),
            units: None,
        }),
        stops: vec![
            thing_contract::GradientStop { offset: fin(0.0), color: ColorVal::Rgba(rgba_u8(255, 0, 0, 255)) },
            thing_contract::GradientStop { offset: fin(1.0), color: ColorVal::Rgba(rgba_u8(0, 0, 255, 255)) },
        ],
    });
    let rad_bad_radius = thing_contract::FillPaint::Gradient(thing_contract::Gradient {
        gradient_kind: thing_contract::GradientKind::Radial(thing_contract::RadialGradient {
            cx: fin(0.5),
            cy: fin(0.5),
            radius: non_neg(0.0),
            units: None,
        }),
        stops: vec![thing_contract::GradientStop {
            offset: fin(0.0),
            color: ColorVal::Rgba(rgba_u8(255, 255, 255, 255)),
        }],
    });
    let non_monotonic_stops = thing_contract::FillPaint::Gradient(thing_contract::Gradient {
        gradient_kind: thing_contract::GradientKind::Linear(thing_contract::LinearGradient {
            start_x: fin(0.0),
            start_y: fin(0.0),
            end_x: fin(1.0),
            end_y: fin(1.0),
            units: None,
        }),
        stops: vec![
            thing_contract::GradientStop { offset: fin(0.8), color: ColorVal::Rgba(rgba_u8(1, 2, 3, 255)) },
            thing_contract::GradientStop { offset: fin(0.2), color: ColorVal::Rgba(rgba_u8(4, 5, 6, 255)) },
        ],
    });
    let root = flat(
        "root",
        plain(),
        vec![
            bx("ok", sized(20.0, 20.0), Paint { background: Some(lin), border: None, radii: radii(0.0), shadow: None }, vec![]),
            bx("bad-rad", sized(20.0, 20.0), Paint { background: Some(rad_bad_radius), border: None, radii: radii(0.0), shadow: None }, vec![]),
            bx("bad-stops", sized(20.0, 20.0), Paint { background: Some(non_monotonic_stops), border: None, radii: radii(0.0), shadow: None }, vec![]),
        ],
    );
    let (_, rendered) = inline(root, &pixels(1.0), &ScrollOffsets::default());
    assert_eq!(validate(&rendered.ir), Ok(()));
    assert_eq!(rendered.ir.gradients.len(), 1);
    assert_eq!(rendered.ir.stops.len(), 2);
    assert_eq!(rendered.ir.ops.len(), 1);
    let bad_nodes: Vec<_> = rendered
        .diagnostics
        .iter()
        .filter(|d| d.code == Code::StyleValueInvalid)
        .filter_map(|d| d.node.as_ref().map(|n| n.as_str()))
        .collect();
    assert_eq!(bad_nodes, ["bad-rad", "bad-stops"]);
}

#[test]
fn path_node_all_ops_lowering_and_whole_op_drop_invariants() {
    let ok_fill = solid(ColorVal::Rgba(rgba_u8(20, 200, 80, 255)));
    let stroke_paint = solid(ColorVal::Rgba(rgba_u8(200, 40, 40, 255)));
    let sh = thing_contract::DropShadow {
        offset_x: val_f64(1.0),
        offset_y: val_f64(1.0),
        blur_px: val_f64(2.0),
        color: ColorVal::Rgba(rgba_u8(0, 0, 0, 128)),
    };

    // Valid Path 1: bezier + Close + StrokeStyle + stroke_paint + cache_key
    let p_bezier = path_node(
        "p-bezier",
        30.0,
        30.0,
        vec![
            thing_contract::PathOp::MoveTo(thing_contract::PathMoveTo { x: fin(0.0), y: fin(0.0) }),
            thing_contract::PathOp::LineTo(thing_contract::PathLineTo { x: fin(10.0), y: fin(0.0) }),
            thing_contract::PathOp::QuadTo(thing_contract::PathQuadTo { cx: fin(15.0), cy: fin(5.0), x: fin(10.0), y: fin(10.0) }),
            thing_contract::PathOp::CubicTo(thing_contract::PathCubicTo {
                c1x: fin(8.0),
                c1y: fin(12.0),
                c2x: fin(4.0),
                c2y: fin(12.0),
                x: fin(0.0),
                y: fin(10.0),
            }),
            thing_contract::PathOp::Close,
        ],
        Some(0xfeed_beef_cafe_babe_u64 as i64),
        Some(ok_fill.clone()),
        Some(thing_contract::StrokeStyle {
            width: non_neg(2.0),
            cap: thing_contract::StrokeCap::Round,
            join: thing_contract::StrokeJoin::Round,
            miter_limit: fin(4.0),
        }),
        Some(stroke_paint.clone()),
        Some(sh.clone()),
    );

    // Valid Path 2: all pre-expanded ops (Line/Rect/Circle/RoundedRect/Arc)
    let p_expanded = path_node(
        "p-expanded",
        40.0,
        40.0,
        vec![
            thing_contract::PathOp::Line(thing_contract::PathLine {
                x0: fin(0.0),
                y0: fin(0.0),
                w0: non_neg(2.0),
                x1: fin(10.0),
                y1: fin(0.0),
                w1: non_neg(2.0),
                cap: thing_contract::StrokeCap::Butt,
            }),
            thing_contract::PathOp::Rect(thing_contract::PathRect { x: fin(2.0), y: fin(2.0), w: non_neg(8.0), h: non_neg(6.0), stroke_width: Some(non_neg(1.0)) }),
            thing_contract::PathOp::Circle(thing_contract::PathCircle { cx: fin(20.0), cy: fin(20.0), r: non_neg(5.0), stroke_width: None }),
            thing_contract::PathOp::RoundedRect(thing_contract::PathRoundedRect {
                x: fin(4.0),
                y: fin(10.0),
                w: non_neg(12.0),
                h: non_neg(8.0),
                radii: thing_contract::CornerRadii { tl: val_f64(1.0), tr: val_f64(2.0), br: val_f64(3.0), bl: val_f64(4.0) },
                stroke_width: Some(non_neg(1.0)),
            }),
            thing_contract::PathOp::Arc(thing_contract::PathArc {
                cx: fin(30.0),
                cy: fin(30.0),
                radius: non_neg(8.0),
                start_rad: fin(0.0),
                end_rad: val_f64(1.5),
                stroke_width: Some(val_f64(2.0)),
            }),
        ],
        None,
        Some(ok_fill.clone()),
        None,
        None,
        None,
    );

    // Invalid Path 3: invalid StrokeStyle (miter_limit < 1.0) with valid gradient & shadow -> must drop WHOLE op & not push into ir.paths/ir.gradients/ir.shadows!
    let p_bad_stroke = path_node(
        "p-bad-stroke",
        20.0,
        20.0,
        vec![
            thing_contract::PathOp::MoveTo(thing_contract::PathMoveTo { x: fin(0.0), y: fin(0.0) }),
            thing_contract::PathOp::LineTo(thing_contract::PathLineTo { x: fin(10.0), y: fin(0.0) }),
        ],
        None,
        Some(thing_contract::FillPaint::Gradient(thing_contract::Gradient {
            gradient_kind: thing_contract::GradientKind::Linear(thing_contract::LinearGradient {
                start_x: fin(0.0),
                start_y: fin(0.0),
                end_x: fin(1.0),
                end_y: fin(1.0),
                units: None,
            }),
            stops: vec![thing_contract::GradientStop {
                offset: fin(0.0),
                color: ColorVal::Rgba(rgba_u8(1, 2, 3, 255)),
            }],
        })),
        Some(thing_contract::StrokeStyle {
            width: non_neg(1.0),
            cap: thing_contract::StrokeCap::Butt,
            join: thing_contract::StrokeJoin::Miter,
            miter_limit: fin(0.5),
        }),
        Some(stroke_paint.clone()),
        Some(sh.clone()),
    );

    // Valid Path 3: Round-cap PathOp::Line lowers to single closed capsule contour (safe with stroke = Some(...))
    let p_round_line = path_node(
        "p-round-line",
        20.0,
        20.0,
        vec![thing_contract::PathOp::Line(thing_contract::PathLine {
            x0: fin(0.0),
            y0: fin(0.0),
            w0: non_neg(2.0),
            x1: fin(10.0),
            y1: fin(0.0),
            w1: non_neg(2.0),
            cap: thing_contract::StrokeCap::Round,
        })],
        None,
        Some(ok_fill.clone()),
        Some(thing_contract::StrokeStyle {
            width: non_neg(1.0),
            cap: thing_contract::StrokeCap::Butt,
            join: thing_contract::StrokeJoin::Round,
            miter_limit: fin(4.0),
        }),
        Some(stroke_paint),
        None,
    );

    // Invalid Path 4: zero-radius PathArc (M6: radius > 0.0)
    let p_bad_op = path_node(
        "p-bad-op",
        20.0,
        20.0,
        vec![thing_contract::PathOp::Arc(thing_contract::PathArc {
            cx: fin(0.0),
            cy: fin(0.0),
            radius: non_neg(0.0),
            start_rad: fin(0.0),
            end_rad: val_f64(1.0),
            stroke_width: None,
        })],
        None,
        Some(ok_fill),
        None,
        None,
        None,
    );

    let root = flat("root", plain(), vec![p_bezier, p_expanded, p_bad_stroke, p_round_line, p_bad_op]);
    let (_, rendered) = inline(root, &pixels(1.0), &ScrollOffsets::default());
    assert_eq!(validate(&rendered.ir), Ok(()));
    assert_eq!(rendered.ir.gradients.len(), 0, "dropped path must not push gradient");
    assert_eq!(rendered.ir.shadows.len(), 1, "only p-bezier shadow pushed");
    let path_ops: Vec<_> = rendered
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::Path { ops, cache_key, stroke, .. } => Some((*ops, *cache_key, *stroke)),
            _ => None,
        })
        .collect();
    assert_eq!(path_ops.len(), 3);
    let expected_key = thing_core::render::scope_path_cache_key(
        &surface_of(flat("dummy", plain(), vec![])).record_key(),
        0xfeed_beef_cafe_babe_u64 as i64,
    );
    assert_eq!(path_ops[0].1, Some(expected_key));
    assert!(matches!(rendered.ir.path_ops(path_ops[0].0).unwrap().last(), Some(PathOp::Close)));
    assert_eq!(path_ops[1].1, None);
    let round_ops = rendered.ir.path_ops(path_ops[2].0).unwrap();
    assert!(round_ops.iter().any(|op| matches!(op, PathOp::CubicTo { .. })));
    assert_eq!(round_ops.first().map(|op| matches!(op, PathOp::MoveTo { .. })), Some(true));
    assert_eq!(round_ops.last().map(|op| matches!(op, PathOp::Close)), Some(true));
    assert!(path_ops[2].2.is_some());
    assert_eq!(rendered.ir.paths.len(), 10 + round_ops.len(), "5 p-bezier + 5 p-expanded + capsule");
    let bad_nodes: Vec<_> = rendered
        .diagnostics
        .iter()
        .filter(|d| d.code == Code::StyleValueInvalid)
        .filter_map(|d| d.node.as_ref().map(|n| n.as_str()))
        .collect();
    assert_eq!(bad_nodes, ["p-bad-stroke", "p-bad-op"]);
}

#[test]
fn path_node_split_lowering_pre_expanded_and_mixed_with_stroke_styled() {
    use thing_contract::authoring::{hex, linear_grad, path as author_path};

    let dark = hex("#11131a");
    let dark_rgba = rgba_u8(0x11, 0x13, 0x1a, 255);
    let blue = hex("#38bdf8");
    let blue_rgba = rgba_u8(0x38, 0xbd, 0xf8, 255);
    let style = thing_contract::StrokeStyle {
        width: non_neg(2.0),
        cap: thing_contract::StrokeCap::Butt,
        join: thing_contract::StrokeJoin::Miter,
        miter_limit: fin(4.0),
    };

    // 1. Pure pre-expanded Arc + fill + stroke_styled(style, blue) + cache_key:
    //    lowers with ZERO StyleValueInvalid, passes validate(&ir), emits the Arc painted with blue,
    //    preserves single-run cache_key unchanged, and claims surface via Core::host_hints.
    let arc_only = author_path(120.0, 120.0)
        .id("arc-only")
        .cache_key(0x5555_6666)
        .fill(linear_grad(0.0, 0.0, 1.0, 1.0, [(0.0, dark.clone()), (1.0, blue.clone())]))
        .stroke_styled(style.clone(), blue.clone())
        .arc(60.0, 60.0, 42.0, -1.5, 1.5, 6.0)
        .build();
    let doc_arc = surface_of(flat("root", plain(), vec![arc_only]));
    let expected_arc_key = thing_core::render::scope_path_cache_key(&doc_arc.record_key(), 0x5555_6666);
    let mut state = MemState::new();
    let mut core = Core::new(Config::new("test"), measure(&pixels(1.0)));
    core.show(PROVIDER.into(), doc_arc.record_key());
    state.put(PROVIDER, &doc_arc);
    let mut ids = SeqIds::new();
    let out = core.frame(
        FrameInput { now: Timestamp(1), viewport: (400.0, 400.0), scale: 1.0, events: Vec::new() },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(
        !out.diagnostics.iter().any(|d| d.code == Code::StyleValueInvalid),
        "unexpected StyleValueInvalid: {:?}",
        out.diagnostics
    );
    assert_eq!(validate(&out.ir), Ok(()));
    assert_eq!(out.ir.gradients.len(), 0, "unused fill gradient must not be committed when outline_ops is empty");
    let arc_paths: Vec<_> = out
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::Path { ops, cache_key, fill, stroke, stroke_paint, .. } => {
                Some((*ops, *cache_key, *fill, *stroke, *stroke_paint))
            }
            _ => None,
        })
        .collect();
    assert_eq!(arc_paths.len(), 1);
    assert_eq!(arc_paths[0].1, Some(expected_arc_key), "single-run pre-expanded path must keep cache_key unchanged");
    assert_eq!(arc_paths[0].2, Some(FillPaint::Solid(blue_rgba)));
    assert_eq!(arc_paths[0].3, None);
    assert_eq!(arc_paths[0].4, None);
    assert!(matches!(out.ir.path_ops(arc_paths[0].0), Some([PathOp::Arc { .. }])));
    assert!(core.host_hints(Some((60.0, 60.0))).over_surface, "node_claims_surface must return true");

    // 1b. Pure pre-expanded Arc with opaque fill + alpha-0 stroke_paint -> invisible -> over_surface == false.
    let arc_alpha0 = author_path(120.0, 120.0)
        .id("arc-alpha0")
        .fill(dark.clone())
        .stroke_styled(style.clone(), hex("#38bdf800"))
        .arc(60.0, 60.0, 42.0, -1.5, 1.5, 6.0)
        .build();
    let mut doc_alpha0 = surface_of(flat("root", plain(), vec![arc_alpha0]));
    doc_alpha0.version = ver(2);
    state.put(PROVIDER, &doc_alpha0);
    let _ = core.frame(
        FrameInput { now: Timestamp(2), viewport: (400.0, 400.0), scale: 1.0, events: Vec::new() },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(!core.host_hints(Some((60.0, 60.0))).over_surface, "alpha-0 stroke_paint on pure pre-expanded Path must not claim surface");

    // 2. Mixed circle (outline op) + arc (pre-expanded op) with fill, stroke_styled, and cache_key:
    //    emits BOTH ops in authored order with cache_key: None (dynamic ring, zero static-cache collision),
    //    zero duplicate gradient entries, passes validate(&ir), and claims surface.
    let mixed = author_path(120.0, 120.0)
        .id("mixed-path")
        .cache_key(0x1234_5678)
        .fill(dark.clone())
        .stroke_styled(style.clone(), linear_grad(0.0, 0.0, 1.0, 0.0, [(0.0, blue.clone()), (1.0, dark.clone())]))
        .circle(60.0, 60.0, 40.0)
        .arc(60.0, 60.0, 42.0, -1.5, 1.5, 6.0)
        .build();
    let mut doc_mixed = surface_of(flat("root", plain(), vec![mixed]));
    doc_mixed.version = ver(3);
    state.put(PROVIDER, &doc_mixed);
    let out_mixed = core.frame(
        FrameInput { now: Timestamp(3), viewport: (400.0, 400.0), scale: 1.0, events: Vec::new() },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(
        !out_mixed.diagnostics.iter().any(|d| d.code == Code::StyleValueInvalid),
        "unexpected StyleValueInvalid: {:?}",
        out_mixed.diagnostics
    );
    assert_eq!(validate(&out_mixed.ir), Ok(()));
    assert_eq!(out_mixed.ir.gradients.len(), 1, "shared stroke gradient must be committed ONCE");
    let mixed_paths: Vec<_> = out_mixed
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::Path { ops, cache_key, fill, stroke, stroke_paint, .. } => {
                Some((*ops, *cache_key, *fill, *stroke, *stroke_paint))
            }
            _ => None,
        })
        .collect();
    assert_eq!(mixed_paths.len(), 2);
    // First op: outline circle with fill + stroke + stroke_paint + cache_key: None
    assert!(matches!(out_mixed.ir.path_ops(mixed_paths[0].0), Some([PathOp::Circle { stroke_width: None, .. }])));
    assert_eq!(mixed_paths[0].1, None, "multi-run split path must clear cache_key");
    assert_eq!(mixed_paths[0].2, Some(FillPaint::Solid(dark_rgba)));
    assert!(mixed_paths[0].3.is_some());
    assert!(matches!(mixed_paths[0].4, Some(FillPaint::Gradient(_))));
    // Second op: pre-expanded arc painted with stroke_paint + cache_key: None
    assert!(matches!(out_mixed.ir.path_ops(mixed_paths[1].0), Some([PathOp::Arc { .. }])));
    assert_eq!(mixed_paths[1].1, None, "multi-run split path must clear cache_key");
    assert_eq!(mixed_paths[1].2, mixed_paths[0].4);
    assert_eq!(mixed_paths[1].3, None);
    assert_eq!(mixed_paths[1].4, None);
    assert!(core.host_hints(Some((60.0, 60.0))).over_surface, "mixed PathNode must claim surface");

    // 3. [Arc, Circle] with stroke + shadow preserves exact authored painter's order (Arc BEFORE Circle)
    //    and passes the single committed shadow to every emitted run.
    let arc_then_circle = author_path(120.0, 120.0)
        .id("arc-then-circle")
        .cache_key(0xabcd_ef01)
        .fill(dark)
        .stroke_styled(style.clone(), blue.clone())
        .shadow(1.0, 2.0, 3.0, hex("#00000080"))
        .arc(60.0, 60.0, 42.0, -1.5, 1.5, 6.0)
        .circle(60.0, 60.0, 40.0)
        .build();
    let mut doc_order = surface_of(flat("root", plain(), vec![arc_then_circle]));
    doc_order.version = ver(4);
    state.put(PROVIDER, &doc_order);
    let out_order = core.frame(
        FrameInput { now: Timestamp(4), viewport: (400.0, 400.0), scale: 1.0, events: Vec::new() },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(validate(&out_order.ir), Ok(()));
    assert_eq!(out_order.ir.shadows.len(), 1);
    let order_paths: Vec<_> = out_order
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::Path { ops, cache_key, stroke, shadow, .. } => Some((*ops, *cache_key, *stroke, *shadow)),
            _ => None,
        })
        .collect();
    assert_eq!(order_paths.len(), 2);
    assert!(matches!(out_order.ir.path_ops(order_paths[0].0), Some([PathOp::Arc { .. }])), "Arc must emit first");
    assert!(matches!(out_order.ir.path_ops(order_paths[1].0), Some([PathOp::Circle { .. }])), "Circle must emit second");
    assert_eq!(order_paths[0].1, None);
    assert_eq!(order_paths[1].1, None);
    assert!(order_paths[0].2.is_none());
    assert!(order_paths[1].2.is_some());
    assert!(order_paths[0].3.is_some() && order_paths[0].3 == order_paths[1].3, "both runs must receive shadow");

    // 4. [MoveTo(0,0), LineTo(10,0), Arc(...), LineTo(20,20), Close] with stroke produces 3 separate
    //    RenderOp::Path ops and never fuses (10,0) across the interleaved Arc to (20,20).
    let interleaved = path_node(
        "interleaved",
        60.0,
        60.0,
        vec![
            thing_contract::PathOp::MoveTo(thing_contract::PathMoveTo { x: fin(0.0), y: fin(0.0) }),
            thing_contract::PathOp::LineTo(thing_contract::PathLineTo { x: fin(10.0), y: fin(0.0) }),
            thing_contract::PathOp::Arc(thing_contract::PathArc {
                cx: fin(30.0),
                cy: fin(30.0),
                radius: non_neg(10.0),
                start_rad: fin(0.0),
                end_rad: val_f64(1.5),
                stroke_width: Some(val_f64(2.0)),
            }),
            thing_contract::PathOp::LineTo(thing_contract::PathLineTo { x: fin(20.0), y: fin(20.0) }),
            thing_contract::PathOp::Close,
        ],
        None,
        None,
        Some(style),
        Some(solid(ColorVal::Rgba(blue_rgba))),
        None,
    );
    let mut doc_interleaved = surface_of(flat("root", plain(), vec![interleaved]));
    doc_interleaved.version = ver(5);
    state.put(PROVIDER, &doc_interleaved);
    let out_interleaved = core.frame(
        FrameInput { now: Timestamp(5), viewport: (400.0, 400.0), scale: 1.0, events: Vec::new() },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(validate(&out_interleaved.ir), Ok(()));
    let inter_ops: Vec<_> = out_interleaved
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::Path { ops, stroke, .. } => Some((out_interleaved.ir.path_ops(*ops).unwrap(), *stroke)),
            _ => None,
        })
        .collect();
    assert_eq!(inter_ops.len(), 3, "interleaved Arc must split into 3 separate RenderOp::Path runs");
    assert!(matches!(inter_ops[0].0, [PathOp::MoveTo { x: 0.0, y: 0.0 }, PathOp::LineTo { x: 10.0, y: 0.0 }]));
    assert!(inter_ops[0].1.is_some());
    assert!(matches!(inter_ops[1].0, [PathOp::Arc { .. }]));
    assert!(inter_ops[1].1.is_none());
    assert!(matches!(inter_ops[2].0, [PathOp::LineTo { x: 20.0, y: 20.0 }, PathOp::Close]));
    assert!(inter_ops[2].1.is_some());
}

#[test]
fn repeat_text_overrides_and_had_invalid_outside_line_loop() {
    let mut state = MemState::new();
    state.put_state(
        PROVIDER,
        "r1",
        &thing_testkit::state::Swarm { id: "alpha".into(), name: "Alpha".into(), load: 0.5 },
    );
    state.put_state(
        PROVIDER,
        "r2",
        &thing_testkit::state::Swarm { id: "beta".into(), name: "Beta".into(), load: 0.7 },
    );

    let repeat = Node::Repeat(RepeatNode {
        common: common("rows"),
        collection: CollectionSource::Records(RecordsSource {
            provider: Some(PROVIDER.into()),
            schema: "gamecult.thing3.test.swarm.v1".into(),
            key_prefix: "r".into(),
        }),
        key_member: path(&["Id"]),
        template: std::boxed::Box::new(Node::Text(TextNode {
            common: common("row-txt"),
            content: ValString::Bind(item_bind(path(&["Name"]))),
            style_token: "body".into(),
            wrap: false,
            max_lines: None,
            selectable: false,
            axes: vec![thing_contract::FontAxis { tag: thing_contract::FontTag::try_new("wght").unwrap(), value: fin(650.0) }],
            features: vec![],
            palette: Some(count(4)),
            ellipsis: None,
            spans: None,
        })),
    });

    // Empty text and max_lines == Some(0) still emit had_invalid ONCE per node outside the for line loop.
    let empty_bad = Node::Text(TextNode {
        common: common("empty-bad"),
        content: lit_text(""),
        style_token: "body".into(),
        wrap: false,
        max_lines: None,
        selectable: false,
        axes: vec![thing_contract::FontAxis { tag: thing_contract::FontTag::try_new("wght").unwrap(), value: fin(200_000_000.0) }],
        features: vec![],
        palette: None,
        ellipsis: None,
        spans: None,
    });
    let zero_lines_bad = Node::Text(TextNode {
        common: common("zero-bad"),
        content: lit_text("hello"),
        style_token: "body".into(),
        wrap: false,
        max_lines: Some(count(0)),
        selectable: false,
        axes: vec![],
        features: vec![thing_contract::FontFeature {
            tag: thing_contract::FontTag::try_new("liga").unwrap(),
            value: count(1),
            start: count(5),
            end: Some(count(1)),
        }],
        palette: None,
        ellipsis: None,
        spans: None,
    });

    let doc = surface_of(flat("root", plain(), vec![repeat, empty_bad, zero_lines_bad]));
    let tree = bind(&mut state, &doc).unwrap();
    let frame = pixels(1.0);
    let laid = layout(&tree, &frame, &mut *measure(&frame)).unwrap();
    let scroll = ScrollOffsets::default();
    let mut theme = Theme::std();
    if let Some(style) = theme.text.get_mut("body") {
        style.axes = vec![thing_core::layout::FontAxis {
            tag: thing_core::layout::FontTag::WGHT,
            value: 400.0,
        }];
        style.palette = Some(9);
    }
    let rendered = render(&tree, &laid, &input(&frame, &scroll, &theme), &mut *measure(&frame));
    assert_eq!(validate(&rendered.ir), Ok(()));

    let glyph_texts: Vec<_> = rendered
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::Text { run: TextRunRef::Glyphs { axes, palette, .. }, .. } => {
                Some((rendered.ir.axes(*axes).unwrap().to_vec(), *palette))
            }
            _ => None,
        })
        .collect();
    // 2 Repeat instances + 1 empty_bad (zero_bad emits 0 lines because max_lines == Some(0)).
    assert_eq!(glyph_texts.len(), 3, "2 Repeat instances + 1 empty text line");
    let repeat_texts: Vec<_> = glyph_texts.iter().filter(|(_, p)| *p == Some(4)).collect();
    assert_eq!(repeat_texts.len(), 2);
    for (axes, palette) in repeat_texts {
        assert_eq!(axes.len(), 1);
        assert_eq!(axes[0].tag.0, *b"wght");
        assert_eq!(axes[0].value, 650.0);
        assert_eq!(*palette, Some(4));
    }

    let invalid_nodes: Vec<_> = rendered
        .diagnostics
        .iter()
        .filter(|d| d.code == Code::StyleValueInvalid)
        .filter_map(|d| d.node.as_ref().map(|n| n.as_str()))
        .collect();
    assert_eq!(invalid_nodes, ["empty-bad", "zero-bad"]);
}

#[test]
fn active_button_renders_accent_border_and_blend_or_token_and_disabled_wins() {
    let make_btn = |enabled: bool, active: Option<ValBool>| {
        Node::Button(ButtonNode {
            common: common("b"),
            content: vec![text("label", "Go")],
            on_activate: command("dismiss"),
            enabled: lit_bool(enabled),
            active,
            tooltip_node: None,
            arg: None,
        })
    };

    // 1. Theme::std() has no "thing.control.active": zero missing-token faults,
    //    fill is 22% accent blended over fill, border is 1.5px accent in Pixels.
    let std_theme = Theme::std();
    let fill = std_theme.color("thing.control.fill").unwrap();
    let accent = std_theme.color("thing.control.accent").unwrap();
    let expected_blend = rgba_u8(
        ((u16::from(fill.r.get()) * 78 + u16::from(accent.r.get()) * 22 + 50) / 100) as u8,
        ((u16::from(fill.g.get()) * 78 + u16::from(accent.g.get()) * 22 + 50) / 100) as u8,
        ((u16::from(fill.b.get()) * 78 + u16::from(accent.b.get()) * 22 + 50) / 100) as u8,
        fill.a.get().max(accent.a.get()),
    );

    let active_std = rendered(flat("root", plain(), vec![make_btn(true, Some(lit_bool(true)))]));
    assert!(active_std.diagnostics.is_empty(), "{:?}", active_std.diagnostics);
    assert!(matches!(
        active_std.ir.ops.as_slice(),
        [
            RenderOp::FillRect { fill: FillPaint::Solid(f), .. },
            RenderOp::StrokeRect { width: 1.5, fill: FillPaint::Solid(s), .. },
            RenderOp::Text { .. },
        ] if *f == expected_blend && *s == accent
    ));

    // 2. Theme WITH "thing.control.active" uses that exact fill color + 1.5px accent border.
    let mut custom_theme = Theme::std();
    let custom_active = rgba_u8(12, 34, 56, 255);
    custom_theme.colors.insert("thing.control.active".into(), custom_active.clone());
    let custom_tree = bind(&mut MemState::new(), &surface_of(flat("root", plain(), vec![make_btn(true, Some(lit_bool(true)))]))).unwrap();
    let custom_frame = pixels(1.0);
    let custom_laid = layout(&custom_tree, &custom_frame, &mut *measure(&custom_frame)).unwrap();
    let scroll = ScrollOffsets::default();
    let active_custom = render(&custom_tree, &custom_laid, &input(&custom_frame, &scroll, &custom_theme), &mut *measure(&custom_frame));
    assert!(active_custom.diagnostics.is_empty());
    assert!(matches!(
        active_custom.ir.ops.as_slice(),
        [
            RenderOp::FillRect { fill: FillPaint::Solid(f), .. },
            RenderOp::StrokeRect { width: 1.5, fill: FillPaint::Solid(s), .. },
            RenderOp::Text { .. },
        ] if *f == custom_active && *s == accent
    ));

    // 3. Disabled always wins over active: thing.control.disabled + 1.0 thing.control.border.
    let disabled_active = rendered(flat("root", plain(), vec![make_btn(false, Some(lit_bool(true)))]));
    let disabled = std_theme.color("thing.control.disabled").unwrap();
    let border = std_theme.color("thing.control.border").unwrap();
    assert!(matches!(
        disabled_active.ir.ops.as_slice(),
        [
            RenderOp::FillRect { fill: FillPaint::Solid(f), .. },
            RenderOp::StrokeRect { width: 1.0, fill: FillPaint::Solid(s), .. },
            RenderOp::Text { .. },
        ] if *f == disabled && *s == border
    ));

    // 4. Dynamic state-bound active flips fill + border without rebuilding SurfaceDocument.
    let mut core = Core::new(Config::new("renderer.render-test"), Box::new(FixedMeasure::pixels()));
    let mut port = MemState::new();
    let mut ids = SeqIds::new();
    let addr = Address {
        provider: PROVIDER.into(),
        schema: "gamecult.thing3.test.swarm.v1".into(),
        key: "flag".into(),
    };
    let active_bind = ValBool::Bind(Bind {
        source: StateSource::Record(StateRef {
            provider: Some(PROVIDER.into()),
            schema: "gamecult.thing3.test.swarm.v1".into(),
            key: "flag".into(),
        }),
        member: path(&["Active"]),
        format: None,
        transform: None,
    });
    let dyn_doc = surface_of(flat("root", plain(), vec![make_btn(true, Some(active_bind))]));
    port.put(&dyn_doc.provider_id, &dyn_doc);
    port.put_value(
        addr.clone(),
        thing_core::port::StateValue::Record(vec![("Active".into(), thing_core::port::StateValue::Bool(false))]),
    );
    core.show(dyn_doc.provider_id.clone(), dyn_doc.record_key());

    let frame_off = core.frame(
        FrameInput { now: Timestamp(1), viewport: (400.0, 200.0), scale: 1.0, events: vec![] },
        Ports { state: &mut port, ids: &mut ids },
    );
    assert!(matches!(
        frame_off.ir.ops.as_slice(),
        [
            RenderOp::FillRect { fill: FillPaint::Solid(f), .. },
            RenderOp::StrokeRect { width: 1.0, fill: FillPaint::Solid(s), .. },
            RenderOp::Text { .. },
        ] if *f == fill && *s == border
    ));

    port.put_value(
        addr,
        thing_core::port::StateValue::Record(vec![("Active".into(), thing_core::port::StateValue::Bool(true))]),
    );
    let frame_on = core.frame(
        FrameInput { now: Timestamp(2), viewport: (400.0, 200.0), scale: 1.0, events: vec![] },
        Ports { state: &mut port, ids: &mut ids },
    );
    assert!(matches!(
        frame_on.ir.ops.as_slice(),
        [
            RenderOp::FillRect { fill: FillPaint::Solid(f), .. },
            RenderOp::StrokeRect { width: 1.5, fill: FillPaint::Solid(s), .. },
            RenderOp::Text { .. },
        ] if *f == expected_blend && *s == accent
    ));

    // 5. busy == true overrides active == true (renders disabled fill + 1.0 border).
    let busy_doc = surface_of(flat("root", plain(), vec![make_btn(true, Some(lit_bool(true)))]));
    let mut busy_state = MemState::new();
    busy_state.put(&busy_doc.provider_id, &busy_doc);
    let resolved_busy = resolve(&busy_doc, &busy_state, &Limits::default()).tree.unwrap();
    let mut busy_ledger = Ledger::new();
    let mut busy_binder = Binder::new(Limits::default());
    busy_binder.bind(resolved_busy, &mut busy_state, &mut busy_ledger);
    let busy_key = busy_doc.record_key();
    let mut busy_cmds = Commands::new("renderer.render-test", 15_000, 500);
    let mut busy_drafts = Drafts::new();
    let busy_tree = busy_binder.tree(&busy_key).unwrap();
    let said = busy_cmds.activate(
        Activation { node: nid("b"), kind: ActivationKind::Press },
        busy_tree,
        &mut busy_drafts,
        Timestamp(0),
        &mut SeqIds::new(),
        &mut busy_state,
        &mut busy_ledger,
    );
    assert!(said.is_empty());
    let busy_states = busy_cmds.view(&busy_key);
    assert!(busy_states.get(&nid("b")).busy);
    let busy_frame = pixels(1.0);
    let busy_laid = layout(busy_tree, &busy_frame, &mut *measure(&busy_frame)).unwrap();
    let busy_input = RenderInput {
        session: Session::new(&busy_drafts, &busy_states),
        ..input(&busy_frame, &scroll, &std_theme)
    };
    let busy_rendered = render(busy_tree, &busy_laid, &busy_input, &mut *measure(&busy_frame));
    assert!(matches!(
        busy_rendered.ir.ops.as_slice(),
        [
            RenderOp::FillRect { fill: FillPaint::Solid(f), .. },
            RenderOp::StrokeRect { width: 1.0, fill: FillPaint::Solid(s), .. },
            RenderOp::Text { .. },
        ] if *f == disabled && *s == border
    ));

    // 6. Repeat Item-bound ButtonNode.active renders one active and one inactive button.
    let mut rep_state = MemState::new();
    let rep_schema = "gamecult.thing3.test.filter.v1".to_string();
    for (key, id, is_active) in [("f1", "a", true), ("f2", "b", false)] {
        rep_state.put_value(
            Address { provider: PROVIDER.into(), schema: rep_schema.clone(), key: key.into() },
            thing_core::port::StateValue::Record(vec![
                ("Id".into(), thing_core::port::StateValue::Text(id.into())),
                ("Active".into(), thing_core::port::StateValue::Bool(is_active)),
            ]),
        );
    }
    let rep_node = Node::Repeat(RepeatNode {
        common: common("filters"),
        collection: CollectionSource::Records(RecordsSource {
            provider: Some(PROVIDER.into()),
            schema: rep_schema,
            key_prefix: "f".into(),
        }),
        key_member: path(&["Id"]),
        template: std::boxed::Box::new(Node::Button(ButtonNode {
            common: common("btn"),
            content: vec![text("lbl", "F")],
            on_activate: command("dismiss"),
            enabled: lit_bool(true),
            active: Some(ValBool::Bind(item_bind(path(&["Active"])))),
            tooltip_node: None,
            arg: None,
        })),
    });
    let rep_rendered = with_state(&mut rep_state, flat("root", plain(), vec![rep_node]), &pixels(1.0));
    let active_fills = rep_rendered
        .ir
        .ops
        .iter()
        .filter(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == expected_blend))
        .count();
    let inactive_fills = rep_rendered
        .ir
        .ops
        .iter()
        .filter(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == fill))
        .count();
    assert_eq!((active_fills, inactive_fills), (1, 1));

    // 7. Absent & type-mismatched active binding renders inactive cleanly.
    let missing_bind = ValBool::Bind(Bind {
        source: StateSource::Record(StateRef {
            provider: Some(PROVIDER.into()),
            schema: "gamecult.thing3.test.swarm.v1".into(),
            key: "missing".into(),
        }),
        member: path(&["Active"]),
        format: None,
        transform: None,
    });
    let absent_rendered = rendered(flat("root", plain(), vec![make_btn(true, Some(missing_bind))]));
    assert!(matches!(
        absent_rendered.ir.ops.as_slice(),
        [
            RenderOp::FillRect { fill: FillPaint::Solid(f), .. },
            RenderOp::StrokeRect { width: 1.0, fill: FillPaint::Solid(s), .. },
            RenderOp::Text { .. },
        ] if *f == fill && *s == border
    ));

    let mut bad_type_state = MemState::new();
    bad_type_state.put_value(
        Address {
            provider: PROVIDER.into(),
            schema: "gamecult.thing3.test.swarm.v1".into(),
            key: "wrong-type".into(),
        },
        thing_core::port::StateValue::Record(vec![("Active".into(), thing_core::port::StateValue::Text("yes".into()))]),
    );
    let wrong_type_bind = ValBool::Bind(Bind {
        source: StateSource::Record(StateRef {
            provider: Some(PROVIDER.into()),
            schema: "gamecult.thing3.test.swarm.v1".into(),
            key: "wrong-type".into(),
        }),
        member: path(&["Active"]),
        format: None,
        transform: None,
    });
    let wrong_type_rendered = with_state(&mut bad_type_state, flat("root", plain(), vec![make_btn(true, Some(wrong_type_bind))]), &pixels(1.0));
    assert!(matches!(
        wrong_type_rendered.ir.ops.as_slice(),
        [
            RenderOp::FillRect { fill: FillPaint::Solid(f), .. },
            RenderOp::StrokeRect { width: 1.0, fill: FillPaint::Solid(s), .. },
            RenderOp::Text { .. },
        ] if *f == fill && *s == border
    ));

    // 8. Transparent accent (accent.a == 0) produces zero RGB bleed into base fill.
    let mut transparent_theme = Theme::std();
    let transparent_accent = rgba_u8(255, 0, 255, 0);
    transparent_theme.colors.insert("thing.control.accent".into(), transparent_accent.clone());
    let transparent_rendered = render(&custom_tree, &custom_laid, &input(&custom_frame, &scroll, &transparent_theme), &mut *measure(&custom_frame));
    assert!(transparent_rendered.diagnostics.is_empty());
    assert!(matches!(
        transparent_rendered.ir.ops.as_slice(),
        [
            RenderOp::FillRect { fill: FillPaint::Solid(f), .. },
            RenderOp::StrokeRect { width: 1.5, fill: FillPaint::Solid(s), .. },
            RenderOp::Text { .. },
        ] if *f == fill && *s == transparent_accent
    ));
}

#[test]
fn path_cache_key_is_scoped_per_surface_and_stable_across_renders() {
    let make_doc = |provider: &str, label: &str| SurfaceDocument {
        provider_id: provider.into(),
        label: seg(label),
        version: ver(1),
        title: label.into(),
        root: flat(
            "root",
            plain(),
            vec![path_node(
                "p",
                20.0,
                20.0,
                vec![thing_contract::PathOp::Circle(thing_contract::PathCircle {
                    cx: fin(10.0),
                    cy: fin(10.0),
                    r: non_neg(8.0),
                    stroke_width: None,
                })],
                Some(42),
                Some(thing_contract::FillPaint::Solid(thing_contract::SolidFill {
                    color: ColorVal::Rgba(rgba_u8(255, 255, 255, 255)),
                })),
                None,
                None,
                None,
            )],
        ),
        commands: vec![],
        shortcuts: vec![],
        styles: None,
    };

    let doc_a = make_doc("prov.a", "card");
    let doc_b = make_doc("prov.b", "card");
    let doc_a2 = make_doc("prov.a", "other");

    let tree_a = bind(&mut MemState::new(), &doc_a).expect("resolves");
    let tree_b = bind(&mut MemState::new(), &doc_b).expect("resolves");
    let tree_a2 = bind(&mut MemState::new(), &doc_a2).expect("resolves");

    let frame = pixels(1.0);
    let scroll = ScrollOffsets::default();
    let (_, ren_a_1) = draw(&tree_a, &frame, &scroll);
    let (_, ren_a_2) = draw(&tree_a, &frame, &scroll);
    let (_, ren_b) = draw(&tree_b, &frame, &scroll);
    let (_, ren_a2) = draw(&tree_a2, &frame, &scroll);

    let key_of = |ir: &RenderIr| -> u64 {
        ir.ops
            .iter()
            .find_map(|op| match op {
                RenderOp::Path { cache_key, .. } => *cache_key,
                _ => None,
            })
            .expect("RenderOp::Path with cache_key")
    };

    let ka1 = key_of(&ren_a_1.ir);
    let ka2 = key_of(&ren_a_2.ir);
    let kb = key_of(&ren_b.ir);
    let ka_other = key_of(&ren_a2.ir);

    assert_eq!(ka1, ka2, "same surface + same cache_key must be stable across frames");
    assert_ne!(ka1, 42, "cache_key must be scoped rather than raw caller integer");
    assert_ne!(ka1, kb, "different providers with same label & cache_key must not collide");
    assert_ne!(ka1, ka_other, "different labels on same provider with same cache_key must not collide");
}

#[test]
fn text_style_underline_emits_one_px_fill_rect_per_line() {
    let text_color = rgba_u8(0xaa, 0xbb, 0xcc, 0xff);
    let mut theme = Theme::std();
    theme.text.insert(
        "link".into(),
        TextStyle {
            color: text_color,
            font: Some(FontId(0)),
            size: 16.0,
            axes: Vec::new(),
            features: Vec::new(),
            palette: None,
            shadow: None,
            underline: true,
            bold: false,
            italic: false,
        },
    );
    let root = Node::Text(TextNode {
        common: common("t"),
        content: lit_text("Line one\nLine two"),
        style_token: "link".into(),
        wrap: true,
        max_lines: None,
        selectable: false,
        axes: vec![],
        features: vec![],
        palette: None,
        ellipsis: None,
        spans: None,
    });
    let tree = bind(&mut MemState::new(), &surface_of(root)).expect("resolves");
    let f = pixels(1.0);
    let scroll = ScrollOffsets::default();
    let laid = layout(&tree, &f, &mut *measure(&f)).unwrap();
    let rendered = render(&tree, &laid, &input(&f, &scroll, &theme), &mut *measure(&f));

    let underlines: Vec<_> = rendered
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == text_color => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(underlines.len(), 2, "expected one 1px underline FillRect per line");
    for ul in &underlines {
        assert_eq!(ul.h, 1.0);
        assert!(ul.w > 0.0);
    }
    assert!(underlines[1].y > underlines[0].y);

    // Default Theme::std() has underline: false -> zero underline FillRects.
    let plain_rendered = render(&tree, &laid, &input(&f, &scroll, &Theme::std()), &mut *measure(&f));
    let plain_fills = plain_rendered.ir.ops.iter().filter(|op| matches!(op, RenderOp::FillRect { .. })).count();
    assert_eq!(plain_fills, 0);

    // 32px heading scales underline thickness to 2.0px.
    let mut h_theme = Theme::std();
    h_theme.text.insert(
        "h_link".into(),
        TextStyle {
            color: text_color,
            font: None,
            size: 32.0,
            axes: Vec::new(),
            features: Vec::new(),
            palette: None,
            shadow: None,
            underline: true,
            bold: false,
            italic: false,
        },
    );
    let h_root = Node::Text(TextNode {
        common: common("h"),
        content: lit_text("Heading"),
        style_token: "h_link".into(),
        wrap: false,
        max_lines: None,
        selectable: false,
        axes: vec![],
        features: vec![],
        palette: None,
        ellipsis: None,
        spans: None,
    });
    let h_tree = bind(&mut MemState::new(), &surface_of(h_root)).expect("resolves");
    let h_laid = layout(&h_tree, &f, &mut *measure(&f)).unwrap();
    let h_rendered = render(&h_tree, &h_laid, &input(&f, &scroll, &h_theme), &mut *measure(&f));
    let h_ul = h_rendered
        .ir
        .ops
        .iter()
        .find_map(|op| match op {
            RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == text_color => Some(*rect),
            _ => None,
        })
        .expect("32px heading underline emitted");
    assert_eq!(h_ul.h, 2.0);
}

#[test]
fn control_chrome_rounded_pills_select_chevron_and_ellipsis() {
    struct CaptureMeasure {
        inner: FixedMeasure,
        requests: Vec<(String, bool)>,
    }
    impl Measure for CaptureMeasure {
        fn set_theme(&mut self, theme: &Theme) {
            self.inner.set_theme(theme);
        }
        fn measure(&mut self, leaf: &thing_core::layout::Leaf, c: thing_core::layout::Constraint) -> (f32, f32) {
            self.inner.measure(leaf, c)
        }
        fn text(&mut self, req: &thing_core::layout::TextRequest, width: f32) -> thing_core::layout::TextLayout {
            self.requests.push((req.node.to_string(), req.ellipsis));
            self.inner.text(req, width)
        }
    }

    let mut state = MemState::new();
    state.put_state(PROVIDER, "row", &Swarm { id: "row".into(), name: "a".into(), load: 0.0 });
    let sel_value = Bind {
        source: StateSource::Record(StateRef {
            provider: Some(PROVIDER.into()),
            schema: "gamecult.thing3.test.swarm.v1".into(),
            key: "row".into(),
        }),
        member: path(&["Name"]),
        format: None,
        transform: None,
    };
    let root = flat(
        "root",
        plain(),
        vec![
            Node::Toggle(ToggleNode {
                common: common("tog"),
                checked: lit_bool(true),
                on_change: command("dismiss"),
                enabled: None,
            }),
            Node::Slider(SliderNode {
                common: common("sld"),
                min: fin(0.0),
                max: fin(10.0),
                step: non_neg(1.0),
                value: val_f64(5.0),
                commit: command("dismiss"),
                on_scrub: None,
                enabled: None,
            }),
            Node::Select(SelectNode {
                common: common("sel"),
                options: OptionList::Literal(LiteralOptions {
                    options: vec![SelectOption { value: "a".into(), label: "Very long option label".into() }],
                }),
                value: sel_value,
                on_change: command("dismiss"),
                enabled: None,
            }),
        ],
    );
    let tree = bind(&mut state, &surface_of(root)).expect("resolves");
    let f = pixels(1.0);
    let scroll = ScrollOffsets::default();
    let mut cap = CaptureMeasure { inner: FixedMeasure::pixels(), requests: Vec::new() };
    let laid = layout(&tree, &f, &mut cap).unwrap();
    cap.requests.clear();
    let rendered = render(&tree, &laid, &input(&f, &scroll, &Theme::std()), &mut cap);

    // Toggle border + thumb & Slider track + thumb all have non-zero pill radii (h * 0.5).min(w * 0.5).
    for op in &rendered.ir.ops {
        if let RenderOp::FillRect { rect, radii, .. } = op {
            let expected = (rect.h * 0.5).min(rect.w * 0.5);
            assert_eq!(*radii, CornerRadii::uniform(expected), "FillRect {rect:?} must have pill radii");
        }
    }
    let has_chevron_path = rendered.ir.ops.iter().any(|op| matches!(op, RenderOp::Path { fill: Some(_), .. }));
    assert!(has_chevron_path, "Select must emit a filled chevron RenderOp::Path");
    assert!(cap.requests.iter().any(|(id, ellipsis)| id == "sel" && *ellipsis), "Select label must request ellipsis: true");
}

#[test]
fn selectable_text_render_highlight_before_text_rich_spans_ellipsis_and_core_ime() {
    use thing_core::layout::{FontId, Glyph, Stop, TextDir, TextLayout, TextLine, TextRequest, TextRunSpan};

    struct RichEllipsisMeasure;

    impl RichEllipsisMeasure {
        fn full_text(req: &TextRequest) -> String {
            if !req.spans.is_empty() {
                req.spans.iter().map(|s| s.text).collect()
            } else {
                req.text.to_string()
            }
        }
    }

    impl Measure for RichEllipsisMeasure {
        fn measure(&mut self, leaf: &thing_core::layout::Leaf, _: thing_core::layout::Constraint) -> (f32, f32) {
            match leaf {
                thing_core::layout::Leaf::Text { content, spans, ellipsis, .. } => {
                    let s = if !spans.is_empty() {
                        spans.iter().map(|sp| sp.text).collect::<String>()
                    } else if let thing_core::bind::Bound::Text(t) = content {
                        t.clone()
                    } else {
                        String::new()
                    };
                    let max_w = if *ellipsis { 64.0 } else { (s.chars().count() as f32 * 8.0).max(8.0) };
                    (max_w, 16.0)
                }
                _ => (40.0, 20.0),
            }
        }

        fn text(&mut self, req: &TextRequest, width: f32) -> TextLayout {
            let full = Self::full_text(req);
            // Simulate ellipsis truncation keeping up to 5 chars when ellipsis && width <= 64.0
            let kept_bytes = if req.ellipsis && width <= 64.0 {
                full.char_indices().nth(5).map_or(full.len(), |(i, _)| i)
            } else {
                full.len()
            };
            let visible = &full[..kept_bytes];
            let mut stops = Vec::new();
            let mut spans = Vec::new();
            if req.geometry {
                for (col, (rel, _)) in visible.char_indices().enumerate() {
                    stops.push(Stop { byte: rel as u32, x: col as f32 * 8.0 });
                }
                let end_x = visible.chars().count() as f32 * 8.0;
                stops.push(Stop { byte: kept_bytes as u32, x: end_x });
                if end_x > 0.0 {
                    spans.push(TextRunSpan {
                        dir: TextDir::Ltr,
                        byte_range: (0, kept_bytes as u32),
                        x_min: 0.0,
                        x_max: end_x,
                        span_index: None,
                    });
                }
            }
            let glyphs = visible
                .chars()
                .enumerate()
                .map(|(col, ch)| Glyph { id: ch as u32, x: col as f32 * 8.0, y: 12.0 })
                .collect();
            TextLayout {
                lines: vec![TextLine {
                    y: 0.0,
                    height: 16.0,
                    runs: vec![thing_core::layout::Run::Glyphs {
                        font: FontId(0),
                        size: 16.0,
                        axes: None,
                        glyphs,
                        synth: 0,
                        span_index: if req.spans.is_empty() { None } else { Some(0) },
                    }],
                    source: (0, kept_bytes as u32),
                    stops,
                    spans,
                }],
            }
        }
    }

    let rich = Node::Text(TextNode {
        common: common("rich"),
        content: lit_text(""),
        style_token: "body".into(),
        wrap: false,
        max_lines: None,
        selectable: true,
        ellipsis: None,
        axes: vec![],
        features: vec![],
        palette: None,
        spans: Some(vec![
            TextSpan { text: lit_text("hello "), style_token: None, color: None, bold: Some(true), italic: None, underline: None },
            TextSpan { text: lit_text("world!"), style_token: None, color: None, bold: None, italic: Some(true), underline: None },
        ]),
    });
    let ellip = Node::Text(TextNode {
        common: common("ellip"),
        content: lit_text("abcdefghij"),
        style_token: "body".into(),
        wrap: false,
        max_lines: None,
        selectable: true,
        ellipsis: Some(true),
        axes: vec![],
        features: vec![],
        palette: None,
        spans: None,
    });
    let mut doc = surface_of(flat("root", plain(), vec![rich, ellip]));
    doc.provider_id = PROVIDER.into();
    let mut state = MemState::new();
    state.put(PROVIDER, &doc);
    let mut core = Core::new(Config::new("renderer.test"), Box::new(RichEllipsisMeasure));
    core.show(PROVIDER.into(), doc.record_key());
    let mut ids = SeqIds::new();
    let f_in = |now: i64, events: Vec<InputEvent>| FrameInput {
        now: Timestamp(now),
        viewport: (800.0, 600.0),
        scale: 1.0,
        events,
    };
    let out0 = core.frame(f_in(1, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(out0.ime, None);

    // Find origins of rich and ellip from RenderOp::Text
    let text_origins: Vec<(f32, f32)> = out0
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::Text { origin, .. } => Some(*origin),
            _ => None,
        })
        .collect();
    assert_eq!(text_origins.len(), 2);
    let rich_origin = text_origins[0];
    let ellip_origin = text_origins[1];

    // 1. Click-drag across both TextSpans ("hello world!" -> select "lo wo", bytes 3..8)
    let mods_none = Modifiers::default();
    let mods_ctrl = Modifiers { ctrl: true, ..mods_none };
    let out1 = core.frame(
        f_in(
            100,
            vec![
                InputEvent::PointerDown {
                    at: (rich_origin.0 + 3.0 * 8.0, rich_origin.1 + 4.0),
                    button: thing_core::input::PointerButton::Primary,
                    modifiers: mods_none,
                },
                InputEvent::PointerMove {
                    at: (rich_origin.0 + 8.0 * 8.0, rich_origin.1 + 4.0),
                    buttons: 1,
                    modifiers: mods_none,
                },
                InputEvent::PointerUp {
                    at: (rich_origin.0 + 8.0 * 8.0, rich_origin.1 + 4.0),
                    button: thing_core::input::PointerButton::Primary,
                    modifiers: mods_none,
                },
            ],
        ),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(out1.ime, None);
    assert!(!core.host_hints(None).wants_keyboard);

    // Verify RenderOp::FillRect (`thing.selection`) is emitted BEFORE the rich RenderOp::Text
    let sel_color = Theme::std().colors["thing.selection"];
    let sel_idx = out1
        .ir
        .ops
        .iter()
        .position(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == sel_color))
        .expect("selection highlight rect emitted");
    let first_text_idx = out1
        .ir
        .ops
        .iter()
        .position(|op| matches!(op, RenderOp::Text { .. }))
        .expect("text op emitted");
    assert!(sel_idx < first_text_idx, "selection FillRect must precede RenderOp::Text");

    // Ctrl+C copies "lo wo" across multi-span TextNode
    let out2 = core.frame(
        f_in(150, vec![InputEvent::Key { key: Key::Char('c'), modifiers: mods_ctrl, repeat: false }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(out2.clipboard.as_deref(), Some("lo wo"));

    // 2. Ellipsis-truncated TextNode: double-click + Ctrl+A + Ctrl+C without panic
    let out3 = core.frame(
        f_in(
            200,
            vec![
                InputEvent::PointerDown {
                    at: (ellip_origin.0 + 8.0, ellip_origin.1 + 4.0),
                    button: thing_core::input::PointerButton::Primary,
                    modifiers: mods_none,
                },
                InputEvent::PointerUp {
                    at: (ellip_origin.0 + 8.0, ellip_origin.1 + 4.0),
                    button: thing_core::input::PointerButton::Primary,
                    modifiers: mods_none,
                },
                InputEvent::Key { key: Key::Char('a'), modifiers: mods_ctrl, repeat: false },
                InputEvent::Key { key: Key::Char('c'), modifiers: mods_ctrl, repeat: false },
            ],
        ),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(out3.clipboard.as_deref(), Some("abcdefghij"));
    assert!(out3.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == sel_color)));
    assert_eq!(out3.ime, None);
    assert!(!core.pending_wants_keyboard(&[], false));

    // 3. clear_focus() clears selection highlight
    core.clear_focus();
    let out4 = core.frame(f_in(300, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(!out4.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == sel_color)));
}

#[test]
fn password_renders_bullets_and_disabled_four_controls_apply_disabled_style() {
    use thing_contract::{ColorRef, InteractionStyles, Opacity, StaticFillPaint, StaticSolidFill, StyleOverride};

    struct CaptureTexts {
        inner: FixedMeasure,
        texts: Vec<(String, String)>,
    }
    impl Measure for CaptureTexts {
        fn set_theme(&mut self, theme: &Theme) {
            self.inner.set_theme(theme);
        }
        fn measure(&mut self, leaf: &thing_core::layout::Leaf, c: thing_core::layout::Constraint) -> (f32, f32) {
            self.inner.measure(leaf, c)
        }
        fn text(&mut self, req: &thing_core::layout::TextRequest, max_width: f32) -> thing_core::layout::TextLayout {
            self.texts.push((req.node.to_string(), req.text.to_string()));
            self.inner.text(req, max_width)
        }
    }

    let disabled_style = InteractionStyles {
        hover: None,
        active: None,
        focus: None,
        dragging: None,
        drag_over: None,
        selected: None,
        disabled: Some(StyleOverride {
            background: Some(StaticFillPaint::Solid(StaticSolidFill {
                color: ColorRef::Rgba(rgba_u8(12, 34, 56, 255)),
            })),
            border: None,
            radii: None,
            shadow: None,
            opacity: Some(Opacity::try_new(0.4).unwrap()),
            text_color: None,
            path_fill: None,
            path_stroke_paint: None,
            cursor: None,
        }),
    };
    let with_disabled_style = |id: &str| NodeCommon {
        states: Some(disabled_style.clone()),
        ..common(id)
    };

    let pw = Node::TextInput(TextInputNode {
        common: common("pw"),
        multiline: false,
        input_kind: InputKind::Password,
        placeholder: lit_text(""),
        initial: lit_text("a😀漢"),
        submit: command("dismiss"),
        on_change: None,
        enabled: None,
        read_only: None,
        max_length: None,
    });
    let dis_tog = Node::Toggle(ToggleNode {
        common: with_disabled_style("dtog"),
        checked: lit_bool(true),
        on_change: command("dismiss"),
        enabled: Some(lit_bool(false)),
    });
    let dis_sld = Node::Slider(SliderNode {
        common: with_disabled_style("dsld"),
        min: fin(0.0),
        max: fin(10.0),
        step: non_neg(1.0),
        value: lit_number(5.0),
        commit: command("dismiss"),
        on_scrub: None,
        enabled: Some(lit_bool(false)),
    });
    let dis_ti = Node::TextInput(TextInputNode {
        common: with_disabled_style("dti"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("off"),
        submit: command("dismiss"),
        on_change: None,
        enabled: Some(lit_bool(false)),
        read_only: None,
        max_length: None,
    });
    let dis_sel = Node::Select(SelectNode {
        common: with_disabled_style("dsel"),
        options: OptionList::Literal(LiteralOptions {
            options: vec![SelectOption { value: "a".into(), label: "Alpha".into() }],
        }),
        value: record_bind(path(&["Choice"]), None),
        on_change: command("dismiss"),
        enabled: Some(lit_bool(false)),
    });

    let doc = surface_of(flat("root", plain(), vec![pw, dis_tog, dis_sld, dis_ti, dis_sel]));
    let mut mem = MemState::new();
    mem.put_value(
        thing_core::port::Address {
            provider: "provider.a".into(),
            schema: "gamecult.thing3.test.v1".into(),
            key: "row-1".into(),
        },
        thing_core::port::StateValue::Record(vec![(
            "Choice".into(),
            thing_core::port::StateValue::Text("a".into()),
        )]),
    );
    let tree = bind(&mut mem, &doc).expect("resolves");
    let f = pixels(1.0);
    let scroll = ScrollOffsets::default();
    let mut cap = CaptureTexts { inner: FixedMeasure::pixels(), texts: Vec::new() };
    let laid = layout(&tree, &f, &mut cap).unwrap();
    cap.texts.clear();
    let rendered = render(&tree, &laid, &input(&f, &scroll, &Theme::std()), &mut cap);

    assert!(
        cap.texts.iter().any(|(id, txt)| id == "pw" && txt == "•••"),
        "Password must render exact bullet count matching Unicode scalars: {:?}",
        cap.texts
    );
    assert!(
        !cap.texts.iter().any(|(_, txt)| txt.contains("a😀漢")),
        "Raw password secret must never reach text measurement: {:?}",
        cap.texts
    );

    let dis_bg = rgba_u8(12, 34, 56, 255);
    let bg_count = rendered
        .ir
        .ops
        .iter()
        .filter(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == dis_bg))
        .count();
    assert_eq!(bg_count, 4, "all 4 disabled controls must apply :disabled background override");
    let opacity_count = rendered
        .ir
        .ops
        .iter()
        .filter(|op| matches!(op, RenderOp::OpacityPush { alpha } if (*alpha - 0.4).abs() < 1e-6))
        .count();
    assert_eq!(opacity_count, 4, "all 4 disabled controls must apply :disabled opacity override");

    // Disabled Select label must dim to thing.control.disabled when no :disabled text_color is authored
    let disabled_color = Theme::std().color("thing.control.disabled").unwrap();
    let has_disabled_select_label = rendered.ir.ops.iter().any(|op| {
        matches!(
            op,
            RenderOp::Text { color, run: TextRunRef::Glyphs { glyphs, .. }, .. }
                if *color == disabled_color && glyphs.len == "Alpha".len() as u32
        )
    });
    assert!(has_disabled_select_label, "disabled Select label must render with thing.control.disabled color");
}

#[test]
fn h15c_render_transform_push_pop_balanced_clipped_and_tooltip_aabb() {
    use std::collections::HashMap;
    use std::f32::consts::FRAC_PI_2;
    use thing_core::NodeTransformOverride;

    let bg = |r: u8, g: u8, b: u8| Paint {
        background: Some(solid(ColorVal::Rgba(rgba_u8(r, g, b, 255)))),
        border: None,
        radii: radii(0.0),
        shadow: None,
    };
    let child = bx("child", sized(60.0, 30.0), bg(20, 180, 90), vec![]);
    let anchor = Node::Box(BoxNode {
        common: NodeCommon { tooltip: Some(lit_text("Tip")), ..common("anchor") },
        style: sized(120.0, 40.0),
        paint: bg(40, 80, 200),
        role: Role::Group,
        children: vec![child],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let op0_clip = Node::Box(BoxNode {
        common: NodeCommon {
            opacity: ValOpacity::Const(ValOpacityConst { value: Opacity::try_new(0.0).unwrap() }),
            ..common("op0-clip")
        },
        style: BoxStyle { overflow: Overflow::Clip, ..sized(80.0, 80.0) },
        paint: plain_paint(),
        role: Role::Group,
        children: vec![flat("op0-child", sized(40.0, 40.0), vec![])],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let sing_anchor = flat("sing", sized(20.0, 20.0), vec![]);
    let sing_overlay = overlay("sing-ov", at("sing"), false, vec![flat("sing-ov-box", sized(30.0, 30.0), vec![])]);
    let root = flat("root", plain(), vec![anchor, op0_clip, sing_anchor, sing_overlay]);
    let tree = bind(&mut MemState::new(), &surface_of(root)).expect("resolves");
    let f = pixels(1.0);
    let laid = layout(&tree, &f, &mut *measure(&f)).unwrap();
    let scroll = ScrollOffsets::default();
    let theme = Theme::std();

    let mut ht = HashMap::new();
    ht.insert(
        "anchor".to_string(),
        NodeTransformOverride { rotation_rad: Some(FRAC_PI_2), scale: Some((2.0, 2.0)), ..Default::default() },
    );
    ht.insert(
        "op0-clip".to_string(),
        NodeTransformOverride { rotation_rad: Some(FRAC_PI_2), ..Default::default() },
    );
    ht.insert(
        "sing".to_string(),
        NodeTransformOverride { scale: Some((0.0, 0.0)), ..Default::default() },
    );

    let tip = thing_core::render::TooltipView::Text { anchor: "anchor", text: "Tip" };
    let session = Session::EMPTY
        .with_host_transforms(Some(&ht))
        .with_tooltip(Some(tip))
        .with_tooltip_anchor_x(Some(60.0));
    let rendered = render(&tree, &laid, &RenderInput { scale: 1.0, viewport: (800.0, 600.0), scroll: &scroll, theme: &theme, session }, &mut *measure(&f));

    assert!(balanced(&rendered.ir), "TransformPush/Pop must be LIFO balanced");
    // Only "anchor" emits TransformPush (op0-clip skips TransformPush, sing-ov skipped because anchor is singular)
    assert_eq!(rendered.ir.ops.iter().filter(|op| matches!(op, RenderOp::TransformPush { .. })).count(), 1);
    assert!(rendered.hidden_by_host.contains("sing"));
    assert!(rendered.hidden_by_host.contains("sing-ov"));

    // op0-child has node-local visible AND clip_id pointing to op0-clip's PlacedClip with screen_to_clip = Some(...)
    let op0_child_placed = placed(&rendered, "op0-child");
    assert!(op0_child_placed.visible.is_some());
    assert!(op0_child_placed.screen_to_local.is_some());
    let cid = op0_child_placed.clip_id.expect("op0-clip must push PlacedClip even at opacity 0");
    assert!(rendered.clips[cid].screen_to_clip.is_some());

    // Tooltip box must sit below the transformed anchor AABB (anchor 120x40 at (0,0), center (60,20),
    // rotated 90 deg and scaled 2x -> spans y in [-100..140], so below_y >= 146!).
    let tip_border = rendered.ir.ops.iter().rev().find_map(|op| match op {
        RenderOp::StrokeRect { rect, .. } => Some(*rect),
        _ => None,
    }).unwrap();
    assert!(tip_border.y >= 140.0, "tooltip must clear rotated+scaled anchor AABB bottom (140): {tip_border:?}");
}
