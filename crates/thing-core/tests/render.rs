//! Render: the command list, clips, scroll, overlays, theme and the text seam. `THING_BLESS=1`
//! rewrites the `render-*` goldens through `golden::check`; any other run compares.

use std::path::PathBuf;

use thing_contract::*;
use thing_core::bind::{Binder, BoundTree};
use thing_core::command::{Activation, ActivationKind, Commands, Mark, NodeStates};
use thing_core::diagnostic::Code;
use thing_core::input::{Drafts, InputEvent, Key, Modifiers};
use thing_core::layout::{LaidTree, LayoutFrame, Measure, Metrics, Run, layout};
use thing_core::port::{Address, Change, Entry, Ledger, Record};
use thing_core::text::CellMeasure;
use thing_core::render::{FocusView, Placed, RenderCommand, RenderInput, Rendered, ScrollOffsets, Session, balanced, clamp, render};
use thing_core::resolve::{Limits, resolve};
use thing_core::theme::Theme;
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

fn frame(w: f32, h: f32, scale: f32, metrics: Metrics) -> LayoutFrame {
    LayoutFrame { viewport: (w, h), scale, metrics }
}

fn pixels(scale: f32) -> LayoutFrame {
    frame(800.0, 600.0, scale, Metrics::Pixels)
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

/// The measure a frame is laid out with: the oracle, or in Cells the shipped engine.
#[derive(Clone, Copy, PartialEq)]
enum Engine {
    Oracle,
    Real,
}

fn measure_with(engine: Engine, frame: &LayoutFrame) -> Box<dyn Measure> {
    match (frame.metrics, engine) {
        (Metrics::Pixels, _) => Box::new(FixedMeasure::pixels()),
        (Metrics::Cells, Engine::Oracle) => Box::new(FixedMeasure::cells()),
        (Metrics::Cells, Engine::Real) => Box::new(CellMeasure),
    }
}

fn measure(frame: &LayoutFrame) -> Box<dyn Measure> {
    measure_with(Engine::Oracle, frame)
}

fn input<'a>(frame: &LayoutFrame, scroll: &'a ScrollOffsets, theme: &'a Theme) -> RenderInput<'a> {
    RenderInput { scale: frame.scale, metrics: frame.metrics, viewport: frame.viewport, scroll, theme, session: Session::EMPTY }
}

fn draw(tree: &BoundTree, frame: &LayoutFrame, scroll: &ScrollOffsets) -> (LaidTree, Rendered) {
    draw_with(Engine::Oracle, tree, frame, scroll)
}

fn draw_with(engine: Engine, tree: &BoundTree, frame: &LayoutFrame, scroll: &ScrollOffsets) -> (LaidTree, Rendered) {
    let laid = layout(tree, frame, &mut *measure_with(engine, frame)).unwrap();
    let rendered = render(tree, &laid, &input(frame, scroll, &Theme::std()), &mut *measure_with(engine, frame));
    (laid, rendered)
}

fn surface_of(root: Node) -> SurfaceDocument {
    SurfaceDocument {
        provider_id: ProviderId::new("provider.render"),
        label: seg("inline"),
        version: ver(1),
        title: "inline".into(),
        root,
        commands: vec![CommandDecl { id: CommandId::new("dismiss"), payload_schema: SchemaId::new("gamecult.thing.test.dismiss.v1"), captures: vec![], confirm: None }],
    }
}

fn inline(root: Node, frame: &LayoutFrame, scroll: &ScrollOffsets) -> (LaidTree, Rendered) {
    let tree = bind(&mut MemState::new(), &surface_of(root)).expect("resolves");
    draw(&tree, frame, scroll)
}

// ---- the text form -----------------------------------------------------------------------

fn hex(c: &Rgba) -> String {
    format!("#{:02x}{:02x}{:02x}{:02x}", c.r, c.g, c.b, c.a)
}

fn rect_text(r: &thing_core::layout::Rect) -> String {
    format!("{} {} {} {}", r.x, r.y, r.w, r.h)
}

fn points(points: &[(f32, f32)]) -> String {
    points.iter().map(|(x, y)| format!("{x},{y}")).collect::<Vec<_>>().join(" ")
}

fn line(command: &RenderCommand) -> String {
    match command {
        RenderCommand::FillRect { rect, radius, color } => format!("fill {} r{radius} {}", rect_text(rect), hex(color)),
        RenderCommand::StrokeRect { rect, radius, width, color } => format!("stroke {} r{radius} w{width} {}", rect_text(rect), hex(color)),
        RenderCommand::Text { origin, run, color } => match run {
            Run::Glyphs { font, size, glyphs } => {
                let glyphs: Vec<String> = glyphs.iter().map(|g| format!("{}@{},{}", g.id, g.x, g.y)).collect();
                format!("text {} {} {} font{} size{size} [{}]", origin.0, origin.1, hex(color), font.0, glyphs.join(" "))
            }
            Run::Cells { text, style } => {
                let widths: Vec<String> = text.clusters().map(|(_, w)| w.to_string()).collect();
                let widths = if text.clusters().all(|(_, w)| w == 1) { String::new() } else { format!(" widths={}", widths.join(",")) };
                format!(
                    "text {} {} {} cells {:?} bold={} italic={} underline={}{widths}",
                    origin.0,
                    origin.1,
                    hex(color),
                    text.as_str(),
                    style.bold,
                    style.italic,
                    style.underline
                )
            }
        },
        RenderCommand::Image { rect, uri, alt } => format!("image {} {uri:?} {alt:?}", rect_text(rect)),
        RenderCommand::ClipPush { rect, radius } => format!("clip-push {} r{radius}", rect_text(rect)),
        RenderCommand::ClipPop => "clip-pop".to_string(),
        RenderCommand::Polyline { points: p, width, color } => format!("polyline w{width} {} {}", hex(color), points(p)),
        RenderCommand::Polygon { points: p, color } => format!("polygon {} {}", hex(color), points(p)),
        RenderCommand::Embed { rect, slot_kind, slot_id } => format!("embed {} {slot_kind:?} {slot_id:?}", rect_text(rect)),
    }
}

fn text_form(rendered: &Rendered) -> String {
    let mut out = String::new();
    for command in &rendered.commands {
        out += &line(command);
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
    fixture_runs_with(Engine::Oracle, fixture, frame, scroll)
}

fn fixture_runs_with(engine: Engine, fixture: Fixture, frame: &LayoutFrame, scroll: &ScrollOffsets) -> Vec<(String, Result<Rendered, Code>)> {
    let set = fixture.load();
    let mut state = MemState::from_fixture(fixture);
    state::script(fixture, &mut state);
    set.surfaces
        .iter()
        .map(|document| (document.record_key(), bind(&mut state, document).map(|tree| draw_with(engine, &tree, frame, scroll).1)))
        .collect()
}

fn fixture_text(engine: Engine, fixture: Fixture, frame: &LayoutFrame, scroll: &ScrollOffsets) -> String {
    let mut out = String::new();
    for (key, run) in fixture_runs_with(engine, fixture, frame, scroll) {
        match run {
            Ok(rendered) => {
                let mode = if frame.metrics == Metrics::Cells { "cells" } else { "pixels" };
                out += &format!("surface {key} viewport {}x{} scale {} {mode}\n", frame.viewport.0, frame.viewport.1, frame.scale);
                assert!(balanced(&rendered.commands), "{key}: clips are balanced");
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
    check_with(Engine::Oracle, fixture, suffix, frame, scroll);
}

fn check_with(engine: Engine, fixture: Fixture, suffix: &str, frame: &LayoutFrame, scroll: &ScrollOffsets) {
    let text = fixture_text(engine, fixture, frame, scroll);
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
    check(Fixture::F01SwarmDashboard, "-cells", &frame(100.0, 37.0, 1.0, Metrics::Cells), &none);
    check_with(Engine::Real, Fixture::F12TextEdge, "-cells", &frame(40.0, 60.0, 1.0, Metrics::Cells), &none);
    check(Fixture::F05ModalOverlay, "-scale1.5", &pixels(1.5), &none);
    check(Fixture::F06ScrollList, "-scale1.5", &pixels(1.5), &none);
    check(Fixture::F06ScrollList, "-scroll1000", &pixels(1.0), &scrolled("root", (0.0, 1000.0)));
}

#[test]
fn determinism() {
    let none = ScrollOffsets::default();
    for fixture in Fixture::ALL {
        for frame in [pixels(1.0), pixels(1.5), frame(100.0, 37.0, 1.0, Metrics::Cells)] {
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
    let auto = || size2(Dimension::Auto, Dimension::Auto);
    BoxStyle {
        display: Display::Flex,
        direction: Direction::Row,
        wrap: Wrap::NoWrap,
        gap: size2(zero(), zero()),
        padding: edges(zero()),
        margin: edges(zero()),
        size: auto(),
        min_size: auto(),
        max_size: auto(),
        position: Position::Relative,
        inset: edges(Dimension::Auto),
        overflow: Overflow::Visible,
        align_items: ItemAlign::Stretch,
        align_self: ItemAlign::Auto,
        align_content: ContentAlign::Auto,
        justify_content: ContentAlign::Auto,
        grow: 0.0,
        shrink: 1.0,
        basis: Dimension::Auto,
        grid_columns: vec![],
        grid_rows: vec![],
        grid_auto_flow: GridAutoFlow::Row,
        grid_auto_rows: Dimension::Auto,
        grid_auto_fill_min: Dimension::Auto,
        grid_column_span: count(0),
        grid_row_span: count(0),
    }
}

fn sized(w: f64, h: f64) -> BoxStyle {
    BoxStyle { size: size2(px(w), px(h)), ..plain() }
}

fn bx(id: &str, style: BoxStyle, paint: Paint, children: Vec<Node>) -> Node {
    Node::Box(BoxNode { common: common(id), style, paint, role: Role::Group, children })
}

fn flat(id: &str, style: BoxStyle, children: Vec<Node>) -> Node {
    bx(id, style, plain_paint(), children)
}

fn filled(color: &str) -> Paint {
    Paint { background: Some(ColorRef::Token(ThemeToken { name: color.into() })), border: None, radius: 0.0 }
}

fn embed(id: &str, w: f64, h: f64) -> Node {
    Node::Embed(EmbedNode { common: common(id), slot_kind: "k".into(), slot_id: id.into(), width: w, height: h })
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
fn depths(commands: &[RenderCommand]) -> Vec<usize> {
    let mut depth = 0usize;
    commands
        .iter()
        .map(|c| {
            match c {
                RenderCommand::ClipPush { .. } => depth += 1,
                RenderCommand::ClipPop => depth -= 1,
                _ => {}
            }
            depth
        })
        .collect()
}

fn fills(rendered: &Rendered) -> Vec<(f32, f32, f32, f32)> {
    rendered
        .commands
        .iter()
        .filter_map(|c| match c {
            RenderCommand::FillRect { rect, .. } => Some((rect.x, rect.y, rect.w, rect.h)),
            _ => None,
        })
        .collect()
}

#[test]
fn balance_is_judged_on_the_sequence() {
    let push = || RenderCommand::ClipPush { rect: thing_core::layout::Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 }, radius: 0.0 };
    assert!(balanced(&[]));
    assert!(balanced(&[push(), push(), RenderCommand::ClipPop, RenderCommand::ClipPop]));
    assert!(!balanced(&[push()]));
    assert!(!balanced(&[RenderCommand::ClipPop]));
    assert!(!balanced(&[RenderCommand::ClipPop, push()]));
    assert!(!balanced(&[push(), RenderCommand::ClipPop, RenderCommand::ClipPop]));
}

#[test]
fn a_clip_closes_before_its_sibling_and_scrollbars_follow_it() {
    let pane = |id: &str| flat(id, BoxStyle { overflow: Overflow::Clip, ..sized(50.0, 20.0) }, vec![embed(&format!("{id}-e"), 10.0, 10.0)]);
    let root = flat("root", plain(), vec![pane("a"), pane("b")]);
    let (_, rendered) = inline(root, &pixels(1.0), &ScrollOffsets::default());
    let kinds: Vec<&str> = rendered
        .commands
        .iter()
        .map(|c| match c {
            RenderCommand::ClipPush { .. } => "push",
            RenderCommand::ClipPop => "pop",
            RenderCommand::Embed { .. } => "embed",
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
        let first = moved.commands.iter().position(|c| matches!(c, RenderCommand::FillRect { color, .. } if *color == Theme::std().color("thing.control.fill").unwrap())).unwrap();
        assert_eq!(depths(&moved.commands)[first], 0);
        assert!(balanced(&moved.commands));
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
        .commands
        .iter()
        .filter_map(|c| match c {
            RenderCommand::FillRect { color, .. } => Some(color.clone()),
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
    let bad = Paint { background: Some(ColorRef::Token(ThemeToken { name: "nope".into() })), border: None, radius: 0.0 };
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
        Node::Text(TextNode { common: common("t"), content: lit_text("hi"), style_token: "nope-style".into(), wrap: false, max_lines: None, selectable: false }),
    ]);
    let (_, rendered) = inline(root, &pixels(1.0), &ScrollOffsets::default());
    let magenta = Rgba { r: 255, g: 0, b: 255, a: 255 };
    assert!(rendered.commands.iter().any(|c| matches!(c, RenderCommand::FillRect { color, .. } if *color == magenta)));
    assert!(rendered.commands.iter().any(|c| matches!(c, RenderCommand::Text { color, .. } if *color == magenta)));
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
    })]);
    let width = BoxStyle { size: size2(px(34.0), Dimension::Auto), ..plain() };
    let root = if let Node::Box(mut b) = root { b.style.size = width.size; Node::Box(b) } else { unreachable!() };
    let (_, rendered) = inline(root.clone(), &pixels(1.0), &ScrollOffsets::default());
    let t = xywh(placed(&rendered, "t"));
    let lines: Vec<(f32, f32, String)> = rendered
        .commands
        .iter()
        .filter_map(|c| match c {
            RenderCommand::Text { origin, run: Run::Glyphs { glyphs, .. }, .. } => Some((origin.0, origin.1, glyphs.iter().map(|g| char::from_u32(g.id).unwrap()).collect())),
            _ => None,
        })
        .collect();
    assert_eq!(lines, [(t.0, t.1, "abc".into()), (t.0, t.1 + 16.0, "def".into()), (t.0, t.1 + 32.0, "ghi".into()), (t.0, t.1 + 48.0, "j".into())]);
    assert_eq!(t.3, 64.0, "layout sized the leaf for the lines the engine returns");
    // Cells: the line's characters, one row each.
    let cells = frame(20.0, 10.0, 1.0, Metrics::Cells);
    let root = if let Node::Box(mut b) = root { b.style.size = size2(px(40.0), Dimension::Auto); b.style.padding = edges(px(0.0)); Node::Box(b) } else { unreachable!() };
    let (_, rendered) = inline(root, &cells, &ScrollOffsets::default());
    let texts: Vec<(f32, f32, String)> = rendered
        .commands
        .iter()
        .filter_map(|c| match c {
            RenderCommand::Text { origin, run: Run::Cells { text, .. }, .. } => Some((origin.0, origin.1, text.as_str().to_string())),
            _ => None,
        })
        .collect();
    assert_eq!(texts, [(0.0, 0.0, "abcde".into()), (0.0, 1.0, "fghij".into())]);
}

#[test]
fn leaves_draw_what_this_cut_owns() {
    let error_text = Node::Text(TextNode { common: common("e"), content: TextSource::Bound(item_bind(path(&["Nope"]))), style_token: "body".into(), wrap: false, max_lines: None, selectable: false });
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
    assert!(rendered.commands.iter().any(|c| matches!(c, RenderCommand::FillRect { color, .. } if *color == theme.color("thing.placeholder").unwrap())));
    let strokes = rendered.commands.iter().filter(|c| matches!(c, RenderCommand::StrokeRect { color, .. } if *color == theme.color("thing.error").unwrap())).count();
    assert!(strokes >= 1);
    assert!(rendered.commands.iter().any(|c| matches!(c, RenderCommand::Embed { slot_id, .. } if slot_id == "x")));
    assert_eq!(rendered.placed.len(), laid.nodes.len());
}

#[test]
fn a_control_layout_states_no_form_for_paints_the_placeholder() {
    // Render invents no form: a Button and a TextInput whose laid node carries no control are the
    // placeholder and nothing else, not chrome as a bordered control.
    let button = Node::Button(ButtonNode { common: common("btn"), content: vec![], on_activate: command("dismiss"), enabled: lit_bool(true) });
    let field = Node::TextInput(TextInputNode {
        common: common("field"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text("type"),
        initial: lit_text("hi"),
        submit: command("dismiss"),
    });
    let root = flat("root", BoxStyle { direction: Direction::Column, size: size2(px(160.0), px(160.0)), ..plain() }, vec![button, field]);
    let tree = bind(&mut MemState::new(), &surface_of(root)).expect("resolves");
    let frame = frame(20.0, 10.0, 1.0, Metrics::Cells);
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
            RenderCommand::FillRect { rect: r, radius: 0.0, color: color("thing.placeholder") },
            RenderCommand::StrokeRect { rect: r, radius: 0.0, width: 1.0, color: color("thing.error") },
        ]
    };
    let expected: Vec<_> = placeholder(btn).into_iter().chain(placeholder(field)).collect();
    assert_eq!(rendered.commands, expected);
}

#[test]
fn a_compact_buttons_overflowing_content_is_clipped_to_its_rect() {
    // A 3-row label in a Button stretched to 2 rows: Compact, so its label runs past the last row and
    // render cuts it to the Button's rect. Bordered controls, whose content fits, push no clip.
    let button = Node::Button(ButtonNode {
        common: common("btn"),
        content: vec![text("label", "abcd efgh ijkl")],
        on_activate: command("dismiss"),
        enabled: lit_bool(true),
    });
    let root = flat("root", BoxStyle { size: size2(px(80.0), px(32.0)), ..plain() }, vec![button]);
    let (laid, out) = inline(root, &frame(20.0, 10.0, 1.0, Metrics::Cells), &ScrollOffsets::default());
    let node = laid.nodes.iter().find(|n| n.id.as_str() == "btn").unwrap();
    assert_eq!((node.rect.h, node.control.map(|c| c.form)), (2.0, Some(thing_core::layout::ControlForm::Compact)));
    let rect = placed(&out, "btn").rect;
    let at = |want: fn(&RenderCommand) -> bool| out.commands.iter().position(want).expect("a command");
    let (push, pop) = (at(|c| matches!(c, RenderCommand::ClipPush { .. })), at(|c| matches!(c, RenderCommand::ClipPop)));
    assert_eq!(out.commands[push], RenderCommand::ClipPush { rect, radius: 0.0 });
    let texts: Vec<usize> = (0..out.commands.len()).filter(|&i| matches!(out.commands[i], RenderCommand::Text { .. })).collect();
    assert!(!texts.is_empty() && texts.iter().all(|&i| push < i && i < pop), "every label line between the push and the pop: {:?}", out.commands);
    assert_eq!(out.commands.iter().filter(|c| matches!(c, RenderCommand::ClipPush { .. })).count(), 1);
    assert!(balanced(&out.commands));
}

#[test]
fn an_oversize_asset_extent_through_bind_is_an_invalid_measure_and_renders() {
    let provider = ProviderId::new("provider.render");
    let catalog = AssetCatalog {
        provider_id: provider.clone(),
        catalog_id: seg("icons"),
        version: ver(1),
        assets: vec![AssetEntry { id: "huge".into(), media_type: "image/png".into(), uri: "asset://huge".into(), width: count(4_000_000), height: count(10) }],
    };
    let mut state = MemState::new();
    state.put(&provider, &catalog);
    let picture = Node::Image(ImageNode { common: common("pic"), catalog: "icons".into(), asset: "huge".into(), fit: ImageFit::Contain, alt: lit_text("alt") });
    let tree = bind(&mut state, &surface_of(flat("root", BoxStyle { direction: Direction::Column, ..plain() }, vec![picture, embed("after", 10.0, 10.0)]))).unwrap();
    let (laid, rendered) = draw(&tree, &pixels(1.0), &ScrollOffsets::default());
    let invalid: Vec<&str> = laid.diagnostics.iter().filter(|d| d.code == Code::StyleValueInvalid).map(|d| d.detail.as_str()).collect();
    assert_eq!(invalid, ["measure"]);
    assert_eq!(rendered.diagnostics, laid.diagnostics);
    assert!(balanced(&rendered.commands));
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
    let sizes = [0.0, 1.0, 7.5, 40.0, 100.0, 5000.0, 1e6, 1e7, -4.0, f64::NAN];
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
                (0, _) => embed(&id, sizes[(next() % 10) as usize], sizes[(next() % 10) as usize]),
                (1, _) => Node::Text(TextNode { common: common(&id), content: lit_text("some wrapping words"), style_token: tokens[(next() % 4) as usize].into(), wrap: next() % 2 == 0, max_lines: None, selectable: false }),
                (3, _) => Node::Toggle(ToggleNode { common: common(&id), checked: lit_bool(next() % 2 == 0), on_change: command("dismiss") }),
                (4, _) => Node::Slider(SliderNode {
                    common: common(&id),
                    min: sizes[(next() % 10) as usize],
                    max: sizes[(next() % 10) as usize],
                    step: 1.0,
                    value: lit_number(sizes[(next() % 10) as usize]),
                    commit: command("dismiss"),
                }),
                (5, _) => image(&id, "x", [ImageFit::Fill, ImageFit::Contain, ImageFit::Cover, ImageFit::Unscaled][(next() % 4) as usize].clone()),
                (6, _) => Node::Button(ButtonNode { common: common(&id), content: vec![], on_activate: command("dismiss"), enabled: lit_bool(next() % 2 == 0) }),
                (7, _) => Node::TextInput(TextInputNode {
                    common: common(&id),
                    multiline: next() % 2 == 0,
                    input_kind: InputKind::Text,
                    placeholder: lit_text("type here"),
                    initial: lit_text(["", "typed words"][(next() % 2) as usize]),
                    submit: command("dismiss"),
                }),
                (8 | 9, _) => Node::Plot(PlotNode { common: common(&id), series: series_bind("s"), mark: [PlotMark::Line, PlotMark::Area, PlotMark::Bar][(next() % 3) as usize].clone(), x_min: None, x_max: None, y_min: None, y_max: None }),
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
                        background: (next() % 2 == 0).then(|| ColorRef::Token(ThemeToken { name: tokens[(next() % 4) as usize].into() })),
                        border: (next() % 3 == 0).then(|| Border { color: ColorRef::Rgba(Rgba { r: 1, g: 2, b: 3, a: 4 }), width: sizes[(next() % 10) as usize] }),
                        radius: sizes[(next() % 10) as usize],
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
        let frame = [pixels(1.0), pixels(1.5), pixels(2.0), frame(80.0, 30.0, 1.0, Metrics::Cells)][(round % 4) as usize];
        // Every round binds an asset entry and a series (NaN and infinities among its values), so
        // Image fit and Plot lowering run wherever the document holds them.
        let mut state = MemState::new();
        state.put(&ProviderId::new(PROVIDER), &catalog(&[("x", 50, 20)]));
        let values: Vec<f64> = (0..2 + next() % 8)
            .map(|_| match next() % 7 {
                0 => f64::NAN,
                1 => f64::INFINITY,
                _ => (next() % 100) as f64 - 50.0,
            })
            .collect();
        state.put_state(&ProviderId::new(PROVIDER), "s", &Series { values });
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
        with_image += first.commands.iter().any(|c| matches!(c, RenderCommand::Image { .. })) as u32;
        with_plot += first.commands.iter().any(|c| matches!(c, RenderCommand::Polyline { .. } | RenderCommand::Polygon { .. })) as u32;
        assert!(balanced(&first.commands), "round {round}");
        assert_eq!(first.placed.len(), laid.nodes.len());
    }
    // A round that layout refuses renders nothing: keep them few enough that render is exercised.
    eprintln!("random documents: {refused} of {ROUNDS} refused; {with_image} rendered an Image, {with_plot} a Polyline or Polygon");
    assert!(with_image >= 20 && with_plot >= 20, "image {with_image}, plot {with_plot}");
    assert!(refused * 20 <= ROUNDS as u32, "{refused} of {ROUNDS} rounds were refused");
}

#[test]
fn a_clip_is_the_padding_box_and_its_radius_the_radius_less_the_border() {
    let paint = Paint { background: None, border: Some(Border { color: ColorRef::Rgba(Rgba { r: 9, g: 8, b: 7, a: 6 }), width: 3.0 }), radius: 10.0 };
    let root = flat("root", plain(), vec![bx("pane", BoxStyle { overflow: Overflow::Clip, ..sized(100.0, 50.0) }, paint.clone(), vec![embed("e", 5.0, 5.0)])]);
    let (_, rendered) = inline(root.clone(), &pixels(2.0), &ScrollOffsets::default());
    let pane = placed(&rendered, "pane").rect;
    let stroke = RenderCommand::StrokeRect { rect: pane, radius: 10.0, width: 3.0, color: paint.border.as_ref().unwrap().color_literal() };
    let clip = RenderCommand::ClipPush { rect: thing_core::layout::Rect { x: pane.x + 3.0, y: pane.y + 3.0, w: pane.w - 6.0, h: pane.h - 6.0 }, radius: 7.0 };
    assert_eq!(&rendered.commands[..2], [stroke, clip]);
    // A radius the border swallows leaves a square clip.
    let mut square = paint;
    square.radius = 2.0;
    let (_, rendered) = inline(flat("root", plain(), vec![bx("pane", BoxStyle { overflow: Overflow::Clip, ..sized(100.0, 50.0) }, square, vec![])]), &pixels(1.0), &ScrollOffsets::default());
    assert!(matches!(rendered.commands[1], RenderCommand::ClipPush { radius, .. } if radius == 0.0));
}

trait Literal {
    fn color_literal(&self) -> Rgba;
}

impl Literal for Border {
    fn color_literal(&self) -> Rgba {
        match &self.color {
            ColorRef::Rgba(rgba) => rgba.clone(),
            ColorRef::Token(_) => unreachable!(),
        }
    }
}

#[test]
fn a_scrollbar_is_one_cell_thick_in_cells_and_the_theme_thickness_in_pixels() {
    let pane = || flat("root", BoxStyle { overflow: Overflow::Scroll, ..sized(10.0, 5.0) }, vec![embed("e", 5.0, 20.0)]);
    let (_, cells) = inline(pane(), &frame(20.0, 10.0, 1.0, Metrics::Cells), &ScrollOffsets::default());
    assert_eq!(fills(&cells).iter().map(|f| f.2).collect::<Vec<_>>(), [1.0]);
    let (_, device) = inline(pane(), &pixels(2.0), &ScrollOffsets::default());
    assert_eq!(fills(&device).iter().map(|f| f.2).collect::<Vec<_>>(), [Theme::std().scrollbar]);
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
        provider_id: ProviderId::new(PROVIDER),
        catalog_id: seg("icons"),
        version: ver(1),
        assets: assets
            .iter()
            .map(|(id, w, h)| AssetEntry { id: (*id).into(), media_type: "image/png".into(), uri: format!("asset://{id}"), width: count(*w), height: count(*h) })
            .collect(),
    }
}

fn image(id: &str, asset: &str, fit: ImageFit) -> Node {
    Node::Image(ImageNode { common: common(id), catalog: "icons".into(), asset: asset.into(), fit, alt: lit_text("alt") })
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
        source: StateSource::Record(StateRef { provider: Some(ProviderId::new(PROVIDER)), schema: SchemaId::new("gamecult.thing.test.series.v1"), key: RecordKey::new(key) }),
        member: path(&["Values"]),
        format: None,
    }
}

fn plot_node(mark: PlotMark, bounds: [Option<f64>; 4]) -> Node {
    Node::Plot(PlotNode { common: common("p"), series: series_bind("s"), mark, x_min: bounds[0], x_max: bounds[1], y_min: bounds[2], y_max: bounds[3] })
}

/// A plot over `values` in a root that is exactly the plot: its rect is (0, 0, 300, 150).
fn plotted(values: &[f64], mark: PlotMark, bounds: [Option<f64>; 4]) -> Rendered {
    let mut state = MemState::new();
    state.put_state(&ProviderId::new(PROVIDER), "s", &Series { values: values.to_vec() });
    with_state(&mut state, flat("root", plain(), vec![plot_node(mark, bounds)]), &pixels(1.0))
}

fn polylines(rendered: &Rendered) -> Vec<Vec<(f32, f32)>> {
    rendered.commands.iter().filter_map(|c| if let RenderCommand::Polyline { points, .. } = c { Some(points.clone()) } else { None }).collect()
}

fn invalid(rendered: &Rendered) -> Vec<&str> {
    rendered.diagnostics.iter().filter(|d| d.code == Code::StyleValueInvalid).map(|d| d.detail.as_str()).collect()
}

fn lines_of(rendered: &Rendered) -> Vec<String> {
    rendered
        .commands
        .iter()
        .filter_map(|c| match c {
            RenderCommand::Text { run: Run::Glyphs { glyphs, .. }, .. } => Some(glyphs.iter().filter_map(|g| char::from_u32(g.id)).collect()),
            _ => None,
        })
        .collect()
}

fn fills_of(rendered: &Rendered, token: &str) -> Vec<Rect> {
    let want = color(token);
    rendered.commands.iter().filter_map(|c| if let RenderCommand::FillRect { rect, color, .. } = c { (*color == want).then_some(*rect) } else { None }).collect()
}

#[test]
fn fit_table() {
    let provider = ProviderId::new(PROVIDER);
    // A row 100 high stretches an image to 100 high and leaves it its extent's width, so the rect
    // is the ratio of none of the assets: wide 400x100, tall 100x100, small 100x100.
    let run = |asset: &str, fit: ImageFit, at: Rect| {
        let mut state = MemState::new();
        state.put(&provider, &catalog(&[("wide", 400, 200), ("tall", 100, 400), ("small", 40, 20)]));
        let rendered = with_state(&mut state, flat("root", sized(100.0, 100.0), vec![image("pic", asset, fit)]), &pixels(1.0));
        assert_eq!(placed(&rendered, "pic").rect, at, "{asset}: the image's rect");
        rendered.commands
    };
    let wide = rect(0.0, 0.0, 400.0, 100.0);
    let tall = rect(0.0, 0.0, 100.0, 100.0);
    let small = rect(0.0, 0.0, 100.0, 100.0);
    let img = |r: Rect, uri: &str| RenderCommand::Image { rect: r, uri: format!("asset://{uri}"), alt: "alt".into() };
    let clip = |at: Rect, inner: RenderCommand| [RenderCommand::ClipPush { rect: at, radius: 0.0 }, inner, RenderCommand::ClipPop].to_vec();
    for (asset, at) in [("wide", wide), ("tall", tall), ("small", small)] {
        assert_eq!(run(asset, ImageFit::Fill, at), [img(at, asset)], "{asset}");
    }
    assert_eq!(run("wide", ImageFit::Contain, wide), [img(rect(100.0, 0.0, 200.0, 100.0), "wide")]);
    assert_eq!(run("tall", ImageFit::Contain, tall), [img(rect(37.5, 0.0, 25.0, 100.0), "tall")]);
    assert_eq!(run("small", ImageFit::Contain, small), [img(rect(0.0, 25.0, 100.0, 50.0), "small")]);
    assert_eq!(run("wide", ImageFit::Cover, wide), clip(wide, img(rect(0.0, -50.0, 400.0, 200.0), "wide")));
    assert_eq!(run("tall", ImageFit::Cover, tall), clip(tall, img(rect(0.0, -150.0, 100.0, 400.0), "tall")));
    assert_eq!(run("small", ImageFit::Cover, small), clip(small, img(rect(-50.0, 0.0, 200.0, 100.0), "small")));
    assert_eq!(run("wide", ImageFit::Unscaled, wide), clip(wide, img(rect(0.0, -50.0, 400.0, 200.0), "wide")));
    assert_eq!(run("tall", ImageFit::Unscaled, tall), clip(tall, img(rect(0.0, -150.0, 100.0, 400.0), "tall")));
    assert_eq!(run("small", ImageFit::Unscaled, small), clip(small, img(rect(30.0, 40.0, 40.0, 20.0), "small")));
}

#[test]
fn a_missing_asset_is_one_placeholder_and_no_image_command() {
    let provider = ProviderId::new(PROVIDER);
    let mut state = MemState::new();
    // No catalog (Absent), an entry the catalog lacks (Error), and a 0x0 entry.
    state.put(&provider, &catalog(&[("empty", 0, 0), ("sliver", 0, 10)]));
    let mut root = vec![Node::Image(ImageNode { common: common("absent"), catalog: "nowhere".into(), asset: "x".into(), fit: ImageFit::Fill, alt: lit_text("alt") })];
    for (id, asset) in [("lacks", "nothing"), ("empty", "empty")] {
        root.push(image(id, asset, ImageFit::Contain));
    }
    let out = with_state(&mut state, flat("root", plain(), root), &pixels(1.0));
    let none = rect(0.0, 0.0, 0.0, 0.0);
    let placeholder = || {
        [
            RenderCommand::FillRect { rect: none, radius: 0.0, color: color("thing.placeholder") },
            RenderCommand::StrokeRect { rect: none, radius: 0.0, width: 1.0, color: color("thing.error") },
        ]
    };
    let three: Vec<_> = (0..3).flat_map(|_| placeholder()).collect();
    assert_eq!(out.commands, three, "no catalog (Absent), a missing entry (Error) and a 0x0 entry");
    // One zero side is no extent either.
    let out = with_state(&mut state, flat("root", plain(), vec![image("sliver", "sliver", ImageFit::Contain)]), &pixels(1.0));
    assert!(!out.commands.iter().any(|c| matches!(c, RenderCommand::Image { .. })), "{:?}", out.commands);
    // Where the placeholder has height but no width, the alt text has nowhere to go.
    let mut state = MemState::new();
    state.put(&provider, &catalog(&[("empty", 0, 0)]));
    let out = with_state(&mut state, flat("root", sized(100.0, 40.0), vec![image("pic", "empty", ImageFit::Contain)]), &pixels(1.0));
    assert_eq!(placed(&out, "pic").rect, rect(0.0, 0.0, 0.0, 40.0));
    assert!(!out.commands.iter().any(|c| matches!(c, RenderCommand::Text { .. })), "{:?}", out.commands);
}

#[test]
fn a_nan_splits_a_line_and_a_one_point_run_draws_nothing() {
    let split = plotted(&[1.0, 2.0, f64::NAN, 3.0, 4.0], PlotMark::Line, [None; 4]);
    assert_eq!(
        polylines(&split),
        [vec![(0.0, 150.0), (75.0, 100.0)], vec![(225.0, 50.0), (300.0, 0.0)]],
        "y grows down, so the least value is the bottom"
    );
    assert!(balanced(&split.commands));
    let lone = plotted(&[1.0, f64::NAN, 2.0, f64::INFINITY, 3.0], PlotMark::Line, [None; 4]);
    assert_eq!(lone.commands, []);
    assert_eq!(invalid(&lone), ["series"], "dropped points are said once");
    assert_eq!(plotted(&[], PlotMark::Line, [None; 4]).commands, []);
    // Every point of one value: the equal ends widen by 1 and the line runs through the middle.
    assert_eq!(polylines(&plotted(&[5.0, 5.0], PlotMark::Line, [None; 4])), [vec![(0.0, 75.0), (300.0, 75.0)]]);
}

#[test]
fn explicit_bounds_clip_and_a_bad_bound_takes_the_data_and_is_named() {
    let clipped = plotted(&[1.0, 2.0, 3.0], PlotMark::Line, [None, None, Some(0.0), Some(2.0)]);
    assert_eq!(polylines(&clipped), [vec![(0.0, 75.0), (150.0, 0.0), (300.0, -75.0)]]);
    assert!(matches!(clipped.commands.first(), Some(RenderCommand::ClipPush { rect: r, .. }) if *r == rect(0.0, 0.0, 300.0, 150.0)));
    assert!(matches!(clipped.commands.last(), Some(RenderCommand::ClipPop)));
    assert_eq!(invalid(&clipped), Vec::<&str>::new());
    let nan = plotted(&[1.0, 3.0], PlotMark::Line, [None, None, None, Some(f64::NAN)]);
    assert_eq!(invalid(&nan), ["y_max"]);
    assert_eq!(polylines(&nan), [vec![(0.0, 150.0), (300.0, 0.0)]], "the data's own max");
    let nan_min = plotted(&[1.0, 3.0], PlotMark::Line, [Some(f64::NAN), None, Some(f64::NEG_INFINITY), None]);
    assert_eq!(invalid(&nan_min), ["x_min", "y_min"]);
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
    assert!(balanced(&bars.commands));
    let area = plotted(&[1.0, 2.0], PlotMark::Area, [None; 4]);
    let polygons: Vec<_> = area.commands.iter().filter_map(|c| if let RenderCommand::Polygon { points, .. } = c { Some(points.clone()) } else { None }).collect();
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
        for (mark, bound) in [(PlotMark::Line, 1), (PlotMark::Area, 2), (PlotMark::Bar, 1)] {
            let out = plotted(&values, mark, [None; 4]);
            let vertices: usize = out
                .commands
                .iter()
                .map(|c| match c {
                    RenderCommand::Polyline { points, .. } | RenderCommand::Polygon { points, .. } => points.len(),
                    RenderCommand::FillRect { .. } => 1,
                    _ => 0,
                })
                .sum();
            assert!(vertices <= bound * n, "{n} points gave {vertices}");
            assert!(balanced(&out.commands));
        }
    }
}

#[test]
fn a_plot_without_a_series_draws_nothing_and_a_refused_series_is_the_placeholder() {
    let absent = rendered(flat("root", plain(), vec![plot_node(PlotMark::Line, [None; 4])]));
    assert_eq!(absent.commands, []);
    // The record is there but holds no Values: an Error site.
    let mut state = MemState::new();
    state.put_state(&ProviderId::new(PROVIDER), "s", &Swarm { id: "s".into(), name: "n".into(), load: 0.0 });
    let mut node = plot_node(PlotMark::Line, [None; 4]);
    if let Node::Plot(p) = &mut node {
        if let StateSource::Record(r) = &mut p.series.source {
            r.schema = SchemaId::new("gamecult.thing.test.swarm.v1");
        }
    }
    let out = with_state(&mut state, flat("root", plain(), vec![node]), &pixels(1.0));
    let whole = rect(0.0, 0.0, 300.0, 150.0);
    assert_eq!(
        out.commands,
        [
            RenderCommand::FillRect { rect: whole, radius: 0.0, color: color("thing.placeholder") },
            RenderCommand::StrokeRect { rect: whole, radius: 0.0, width: 1.0, color: color("thing.error") },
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
    let cells = with_state(&mut MemState::new(), plot(), &frame(80.0, 30.0, 1.0, Metrics::Cells));
    assert_eq!(placed(&cells, "p").rect, rect(0.0, 0.0, 38.0, 9.0), "300x150 px at 8x16 is 37.5x9.375 cells, rounded");
}

fn knob(rendered: &Rendered) -> Rect {
    *fills_of(rendered, "thing.control.accent").last().expect("a knob")
}

#[test]
fn a_toggle_knob_follows_checked_and_a_slider_thumb_is_clamped() {
    let toggle = |checked: bool| {
        let node = Node::Toggle(ToggleNode { common: common("t"), checked: lit_bool(checked), on_change: command("dismiss") });
        rendered(flat("root", plain(), vec![node]))
    };
    // A 40x20 toggle inset by 2: a 16 knob at the left or at the right.
    assert_eq!(knob(&toggle(false)), rect(2.0, 2.0, 16.0, 16.0));
    assert_eq!(knob(&toggle(true)), rect(22.0, 2.0, 16.0, 16.0));
    let slider = |min: f64, max: f64, value: f64| {
        let node = Node::Slider(SliderNode { common: common("s"), min, max, step: 1.0, value: lit_number(value), commit: command("dismiss") });
        rendered(flat("root", plain(), vec![node]))
    };
    // A 160x20 slider: the thumb is 20 wide and travels 140.
    for (value, x) in [(5.0, 70.0), (-5.0, 0.0), (99.0, 140.0), (f64::NAN, 0.0)] {
        let out = slider(0.0, 10.0, value);
        assert_eq!(knob(&out), rect(x, 0.0, 20.0, 20.0), "value {value}");
        assert_eq!(invalid(&out), Vec::<&str>::new());
    }
    for (min, max) in [(3.0, 3.0), (5.0, 1.0), (f64::NAN, 1.0), (0.0, f64::INFINITY)] {
        let out = slider(min, max, 2.0);
        assert_eq!(knob(&out).x, 0.0, "{min}..{max}: the thumb is at the start");
        assert_eq!(invalid(&out), ["max"]);
        assert_eq!(out.diagnostics.last().unwrap().node, Some(nid("s")));
    }
}

#[test]
fn a_disabled_button_is_the_disabled_token_and_its_content_follows_the_chrome() {
    let button = |enabled: bool| {
        let node = Node::Button(ButtonNode { common: common("b"), content: vec![text("label", "Go")], on_activate: command("dismiss"), enabled: lit_bool(enabled) });
        rendered(flat("root", plain(), vec![node]))
    };
    let on = button(true);
    let off = button(false);
    assert_eq!(fills_of(&on, "thing.control.fill").len(), 1);
    assert_eq!(fills_of(&on, "thing.control.disabled").len(), 0);
    assert_eq!(fills_of(&off, "thing.control.fill").len(), 0);
    assert_eq!(fills_of(&off, "thing.control.disabled").len(), 1);
    assert!(matches!(on.commands.as_slice(), [RenderCommand::FillRect { .. }, RenderCommand::StrokeRect { .. }, RenderCommand::Text { .. }]));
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
        });
        rendered(flat("root", plain(), vec![node]))
    };
    let text_color = |r: &Rendered| match r.commands.iter().find(|c| matches!(c, RenderCommand::Text { .. })) {
        Some(RenderCommand::Text { color, .. }) => color.clone(),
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
        state.put_state(&ProviderId::new(PROVIDER), "row", &Swarm { id: "row".into(), name: value.into(), load: 0.0 });
        let options = OptionList::Literal(LiteralOptions {
            options: vec![SelectOption { value: "a".into(), label: "Alpha".into() }, SelectOption { value: "b".into(), label: "Beta".into() }],
        });
        let value = Bind {
            source: StateSource::Record(StateRef { provider: Some(ProviderId::new(PROVIDER)), schema: SchemaId::new("gamecult.thing.test.swarm.v1"), key: RecordKey::new("row") }),
            member: path(&["Name"]),
            format: None,
        };
        let node = Node::Select(SelectNode { common: common("sel"), options, value, on_change: command("dismiss") });
        with_state(&mut state, flat("root", plain(), vec![node]), &pixels(1.0))
    };
    assert_eq!(lines_of(&select("b")), ["Beta"]);
    assert_eq!(lines_of(&select("zzz")), ["zzz"], "the value itself when no option matches");
}

fn finite(rendered: &Rendered) -> bool {
    rendered.commands.iter().all(|c| match c {
        RenderCommand::Polyline { points, .. } | RenderCommand::Polygon { points, .. } => points.iter().all(|p| p.0.is_finite() && p.1.is_finite()),
        RenderCommand::FillRect { rect, .. } | RenderCommand::ClipPush { rect, .. } => [rect.x, rect.y, rect.w, rect.h].iter().all(|v| v.is_finite()),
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
                assert!(finite(&out), "{mark:?} {bound:?} {values:?}: {:?}", out.commands);
                assert!(balanced(&out.commands));
                assert!(invalid(&out).iter().filter(|d| **d == "series").count() <= 1, "said at most once");
            }
        }
    }
    // A span of 1e-300: one point sits on the axis, the other cannot be placed, and that is said once.
    let tiny = plotted(&[0.0, 1.0], PlotMark::Line, [None, None, None, Some(1e-300)]);
    assert_eq!(tiny.commands, []);
    assert_eq!(invalid(&tiny), ["series"]);
    assert_eq!(tiny.diagnostics.last().unwrap().node, Some(nid("p")));
    // A range of 1e300 either side: every point is placeable (mid-height) and nothing is dropped.
    let wide = plotted(&[1.0, 2.0], PlotMark::Line, [None, None, Some(-1e300), Some(1e300)]);
    assert_eq!(polylines(&wide), [vec![(0.0, 75.0), (300.0, 75.0)]]);
    assert_eq!(invalid(&wide), Vec::<&str>::new());
}

#[test]
fn a_polyline_is_one_cell_wide_in_cells_and_two_px_in_pixels() {
    let width = |frame: &LayoutFrame| {
        let mut state = MemState::new();
        state.put_state(&ProviderId::new(PROVIDER), "s", &Series { values: vec![1.0, 2.0] });
        let out = with_state(&mut state, flat("root", plain(), vec![plot_node(PlotMark::Line, [None; 4])]), frame);
        out.commands.iter().find_map(|c| if let RenderCommand::Polyline { width, .. } = c { Some(*width) } else { None }).expect("a polyline")
    };
    assert_eq!(width(&pixels(1.0)), 2.0);
    assert_eq!(width(&frame(80.0, 30.0, 1.0, Metrics::Cells)), 1.0);
}

#[test]
fn the_alt_line_of_a_placeholder_draws_only_when_it_fits() {
    let provider = ProviderId::new(PROVIDER);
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

/// The `(x, y)` of every Cells text origin in `root` at 30x12 cells.
fn cells_text_origins(root: Node) -> Vec<(f32, f32)> {
    let (_, rendered) = inline(root, &frame(30.0, 12.0, 1.0, Metrics::Cells), &ScrollOffsets::default());
    rendered
        .commands
        .iter()
        .filter_map(|c| match c {
            RenderCommand::Text { origin, .. } => Some(*origin),
            _ => None,
        })
        .collect()
}

#[test]
fn cells_content_keeps_clear_of_every_bordered_controls_border() {
    // A content-sized control is a box with its border rows: one cell in on every side. A
    // TextInput's text starts at (1, 1) of its box, never on the border.
    let input = Node::TextInput(TextInputNode {
        common: common("i"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text("type"),
        initial: lit_text("hi"),
        submit: command("dismiss"),
    });
    assert_eq!(cells_text_origins(flat("root", plain(), vec![input])), [(1.0, 1.0)]);
    // A Button's content likewise, with the label centred between the borders of a tall Button.
    let button = |height: f64| {
        let mut style = plain();
        style.size = size2(px(20.0 * 8.0), px(height * 16.0));
        let node = Node::Button(ButtonNode { common: common("b"), content: vec![text("label", "Go")], on_activate: command("dismiss"), enabled: lit_bool(true) });
        flat("root", style, vec![node])
    };
    assert_eq!(cells_text_origins(button(3.0)), [(1.0, 1.0)]);
    assert_eq!(cells_text_origins(button(5.0)), [(1.0, 2.0)]);
    // Pixels are unchanged: content sits on the content box, 2 px in.
    let pixels_input = Node::TextInput(TextInputNode {
        common: common("i"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text("type"),
        initial: lit_text("hi"),
        submit: command("dismiss"),
    });
    let r = rendered(flat("root", plain(), vec![pixels_input]));
    assert!(balanced(&r.commands));
    assert!(r.commands.iter().any(|c| matches!(c, RenderCommand::Text { origin, .. } if origin.0 == 2.0)));
}

#[test]
fn an_image_extent_and_a_px_box_of_the_same_size_are_the_same_cells() {
    // One cell is 8x16 device px for both: the Image's pixel extent and a Box's Px size.
    let provider = ProviderId::new(PROVIDER);
    let mut state = MemState::new();
    state.put(&provider, &catalog(&[("pic", 64, 32)]));
    let root = flat("root", plain(), vec![image("pic", "pic", ImageFit::Fill), flat("twin", sized(64.0, 32.0), vec![])]);
    let tree = bind(&mut state, &surface_of(root)).expect("resolves");
    let frame = frame(30.0, 12.0, 1.0, Metrics::Cells);
    let (_, rendered) = draw_with(Engine::Real, &tree, &frame, &ScrollOffsets::default());
    assert_eq!(xywh(placed(&rendered, "pic")), (0.0, 0.0, 8.0, 2.0));
    assert_eq!(xywh(placed(&rendered, "twin")), (8.0, 0.0, 8.0, 2.0));
}

#[test]
fn render_paints_the_form_layout_stated_for_a_cells_control() {
    // Bordered (3 rows or more): the box stroke. Compact (under 3): the brackets, a one-row stroke
    // on the first row; a toggle is its glyph alone, no stroke. Layout chose; render drew that.
    let strokes = |kind: &str, rows: f64| {
        let mut style = plain();
        style.size = size2(px(20.0 * 8.0), px(rows * 16.0));
        let node = match kind {
            "input" => Node::TextInput(TextInputNode {
                common: common("c"),
                multiline: false,
                input_kind: InputKind::Text,
                placeholder: lit_text("type"),
                initial: lit_text("hi"),
                submit: command("dismiss"),
            }),
            "select" => {
                let options = OptionList::Literal(LiteralOptions { options: vec![SelectOption { value: "a".into(), label: "Alpha".into() }] });
                let value = Bind { source: StateSource::Record(StateRef { provider: Some(ProviderId::new(PROVIDER)), schema: SchemaId::new("gamecult.thing.test.series.v1"), key: RecordKey::new("row") }), member: path(&["Name"]), format: None };
                Node::Select(SelectNode { common: common("c"), options, value, on_change: command("dismiss") })
            }
            "toggle" => Node::Toggle(ToggleNode { common: common("c"), checked: lit_bool(true), on_change: command("dismiss") }),
            _ => Node::Button(ButtonNode { common: common("c"), content: vec![text("label", "Go")], on_activate: command("dismiss"), enabled: lit_bool(true) }),
        };
        let (_, rendered) = inline(flat("root", style, vec![node]), &frame(30.0, 12.0, 1.0, Metrics::Cells), &ScrollOffsets::default());
        let rects: Vec<(f32, f32)> = rendered
            .commands
            .iter()
            .filter_map(|c| match c {
                RenderCommand::StrokeRect { rect, .. } => Some((rect.y, rect.h)),
                _ => None,
            })
            .collect();
        rects
    };
    for kind in ["input", "select", "button"] {
        assert_eq!(strokes(kind, 1.0), [(0.0, 1.0)], "{kind} at 1 row: brackets");
        assert_eq!(strokes(kind, 2.0), [(0.0, 1.0)], "{kind} at 2 rows: brackets on the first row");
        assert_eq!(strokes(kind, 3.0), [(0.0, 3.0)], "{kind} at 3 rows: the box");
        assert_eq!(strokes(kind, 6.0), [(0.0, 6.0)], "{kind} at 6 rows: the box");
    }
    assert!(strokes("toggle", 1.0).is_empty() && strokes("toggle", 2.0).is_empty(), "a compact toggle is its glyph");
    assert_eq!(strokes("toggle", 3.0), [(0.0, 3.0)]);
}

#[test]
fn a_compact_controls_text_stands_one_cell_in_on_its_first_row() {
    let input = |rows: f64| {
        let mut style = plain();
        style.size = size2(px(20.0 * 8.0), px(rows * 16.0));
        let node = Node::TextInput(TextInputNode {
            common: common("i"),
            multiline: false,
            input_kind: InputKind::Text,
            placeholder: lit_text("type"),
            initial: lit_text("hi"),
            submit: command("dismiss"),
        });
        cells_text_origins(flat("root", style, vec![node]))
    };
    assert_eq!(input(1.0), [(1.0, 0.0)]);
    assert_eq!(input(2.0), [(1.0, 0.0)]);
    assert_eq!(input(3.0), [(1.0, 1.0)]);
}

#[test]
fn a_use_placeholder_is_16_px_at_the_cell_metric_in_cells() {
    // The least a Use placeholder takes is 16 logical px: 2 cells across and 1 down at 8x16, the
    // same Px length a Box states, not a cell count of its own.
    let use_node = || {
        Node::Use(UseNode {
            common: common("u"),
            composition: CompositionRef { publisher: "nobody".into(), name: seg("missing"), version: ver(1) },
            args: vec![],
        })
    };
    let (_, cells) = inline(flat("root", BoxStyle { direction: Direction::Column, align_items: ItemAlign::Start, ..plain() }, vec![use_node()]), &frame(40.0, 10.0, 1.0, Metrics::Cells), &ScrollOffsets::default());
    assert_eq!(placed(&cells, "u").rect, rect(0.0, 0.0, 2.0, 1.0));
    let twin = flat("root", BoxStyle { direction: Direction::Column, align_items: ItemAlign::Start, ..plain() }, vec![flat("twin", sized(16.0, 16.0), vec![])]);
    let (_, boxed) = inline(twin, &frame(40.0, 10.0, 1.0, Metrics::Cells), &ScrollOffsets::default());
    assert_eq!(placed(&boxed, "twin").rect, placed(&cells, "u").rect, "a 16 px Box and a Use placeholder are the same cells");
}

#[test]
fn a_compact_toggles_glyph_is_one_cell_on_its_first_row_whatever_its_declared_height() {
    for rows in [1.0_f64, 2.0] {
        for checked in [false, true] {
            let mut style = plain();
            style.size = size2(px(20.0 * 8.0), px(rows * 16.0));
            let toggle = Node::Toggle(ToggleNode { common: common("t"), checked: lit_bool(checked), on_change: command("dismiss") });
            let (_, out) = inline(flat("root", style, vec![toggle]), &frame(30.0, 12.0, 1.0, Metrics::Cells), &ScrollOffsets::default());
            let whole = placed(&out, "t").rect;
            let x = if checked { whole.x + whole.w - 2.0 } else { whole.x + 1.0 };
            assert_eq!(knob(&out), rect(x, 0.0, 1.0, 1.0), "{rows} rows, checked {checked}: one cell, one cell in from its side");
        }
    }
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
    });
    let out = with_state(&mut MemState::new(), flat("root", plain(), vec![input]), &pixels(2.0));
    assert!(balanced(&out.commands));
    assert!(out.commands.iter().any(|c| matches!(c, RenderCommand::Text { origin, .. } if origin.0 == 2.0)), "{:?}", out.commands);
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
    drafts.set(&surface, &nid("volume"), InputValue::Number(NumberValue { value: min + (max - min) * 0.25 }));
    drafts.set(&surface, &nid("theme"), InputValue::Choice(ChoiceValue { value: chosen }));
    drafts.set(&surface, &nid("port"), InputValue::Number(NumberValue { value: 9999.0 }));
    let (text, drawn) = session_text(Fixture::F04Form, &drafts, &NodeStates::default());
    golden::check(&golden_dir(), "render-f04-form-session.txt", text.as_bytes());
    // A number input's draft is its number or the text typed: both are drawn as the text they are.
    drafts.set(&surface, &nid("port"), InputValue::Text(TextValue { value: "9999".into() }));
    assert_eq!(session_text(Fixture::F04Form, &drafts, &NodeStates::default()).1.commands, drawn.commands);
    let (_, plain) = session_text(Fixture::F04Form, &Drafts::new(), &NodeStates::default());
    assert_ne!(drawn.commands, plain.commands);
    assert_eq!(plain.commands, fixture_runs(Fixture::F04Form, &pixels(1.0), &ScrollOffsets::default())[0].1.as_ref().unwrap().commands, "no drafts, no states: the bound frame");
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
    let mut commands = Commands::new("renderer.test", 15_000);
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
    let disabled = Theme::std().colors["thing.control.disabled"].clone();
    let fills = |rendered: &Rendered| rendered.commands.iter().filter(|c| matches!(c, RenderCommand::FillRect { color, .. } if *color == disabled)).count();
    let (_, idle) = session_text(Fixture::F02LoginEffect, &Drafts::new(), &NodeStates::default());
    assert_eq!((fills(&idle), fills(&busy)), (0, 1));
}

#[test]
fn a_denied_mark_draws_one_error_stroke_over_the_marked_node() {
    let mut world = pressed();
    let result = CommandResult::denied(&world.invocation, seq(1), "no", None);
    let provider = world.binder.tree(&world.surface).unwrap().resolved().document().provider_id.clone();
    let address = Address { provider, schema: SchemaId::new(CommandResult::SCHEMA_NAME), key: RecordKey::new(result.record_key()) };
    let change = Change::Upsert(Entry { address, record: Record::Result(result) });
    let binder = &world.binder;
    world.commands.apply(&change, Timestamp(1), &|key| binder.tree(key), &mut world.drafts, &mut world.state, &mut world.ledger);
    let states = world.commands.view(&world.surface);
    assert_eq!(states.get(&nid("sign-in-button")).mark, Some(Mark::Denied { reason: "no".into() }));
    let (_, marked) = session_text(Fixture::F02LoginEffect, &world.drafts, &states);
    let (_, plain) = session_text(Fixture::F02LoginEffect, &Drafts::new(), &NodeStates::default());
    let error = Theme::std().colors["thing.error"].clone();
    let strokes = |rendered: &Rendered| rendered.commands.iter().filter(|c| matches!(c, RenderCommand::StrokeRect { color, .. } if *color == error)).count();
    assert_eq!((strokes(&plain), strokes(&marked)), (0, 1));
    let button = xywh(placed(&marked, "sign-in-button"));
    let stroke = marked.commands.iter().find_map(|c| match c {
        RenderCommand::StrokeRect { rect, radius, color, .. } if *color == error => Some(((rect.x, rect.y, rect.w, rect.h), *radius)),
        _ => None,
    });
    assert_eq!(stroke, Some((button, 4.0)));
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
    assert_eq!(hidden_f04.commands, plain_f04.commands);
    assert_eq!(unfocused_win_f04.commands, plain_f04.commands);
    assert_ne!(drawn_f04.commands, plain_f04.commands);
    let focus_color = Theme::std().colors["thing.focus"].clone();
    assert!(drawn_f04.commands.iter().any(|c| matches!(c, RenderCommand::StrokeRect { radius, color, .. } if *color == focus_color && *radius == 0.0)), "non-Button focus ring keeps 0.0 radius");

    let confirm = nid("confirm");
    let (text_f05, drawn_f05) = session_text_with_focus(Fixture::F05ModalOverlay, &drafts, &states, Some(FocusView { node: &confirm, visible: true, window: true }));
    golden::check(&golden_dir(), "render-f05-modal-overlay-focus.txt", text_f05.as_bytes());
    let (_, hidden_f05) = session_text_with_focus(Fixture::F05ModalOverlay, &drafts, &states, Some(FocusView { node: &confirm, visible: false, window: true }));
    let (_, plain_f05) = session_text(Fixture::F05ModalOverlay, &drafts, &states);
    assert_eq!(hidden_f05.commands, plain_f05.commands);
    assert_ne!(drawn_f05.commands, plain_f05.commands);
    assert!(drawn_f05.commands.iter().any(|c| matches!(c, RenderCommand::StrokeRect { radius, color, .. } if *color == focus_color && (*radius - 4.0).abs() < 1e-6)), "Pixels Button focus ring uses 4.0 radius");
}

#[test]
fn f04_chooser_open_golden() {
    let fixture = Fixture::F04Form;
    let set = fixture.load();
    let mut state = MemState::from_fixture(fixture);
    state::script(fixture, &mut state);
    let document = &set.surfaces[0];
    state.put(&document.provider_id, document);

    let mut core = Core::new(Config::new(Metrics::Pixels, "renderer.test"), Box::new(FixedMeasure::pixels()));
    core.show(document.provider_id.clone(), RecordKey::new(document.record_key()));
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
    assert!(balanced(&out.commands));
    let rendered = Rendered { commands: out.commands, placed: Vec::new(), diagnostics: out.diagnostics };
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

    let mut core = Core::new(Config::new(Metrics::Pixels, "renderer.test"), Box::new(FixedMeasure::pixels()));
    core.show(document.provider_id.clone(), RecordKey::new(document.record_key()));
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
    assert!(balanced(&out.commands));
    let rendered = Rendered { commands: out.commands, placed: Vec::new(), diagnostics: out.diagnostics };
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

    let mut core = Core::new(Config::new(Metrics::Pixels, "renderer.test"), Box::new(FixedMeasure::pixels()));
    core.show(document.provider_id.clone(), RecordKey::new(document.record_key()));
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
    assert!(balanced(&out.commands));
    let rendered = Rendered { commands: out.commands, placed: Vec::new(), diagnostics: out.diagnostics };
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
    assert!(caret_color.a < 255, "thing.caret must be translucent so paint::tint preserves glyphs");
    assert!(comp_color.a < 255, "thing.composition must be translucent so paint::tint preserves glyphs");

    // 1. Caret draws on pointer focus (visible=false, window=true), hides on window=false and unfocused
    let set = Fixture::F04Form.load();
    let mut state = MemState::from_fixture(Fixture::F04Form);
    state::script(Fixture::F04Form, &mut state);
    let port_id = nid("port");
    let count_color = |rendered: &Rendered, c: &Rgba| {
        rendered.commands.iter().filter(|cmd| matches!(cmd, RenderCommand::FillRect { color, .. } if color == c)).count()
    };
    let count_stroke = |rendered: &Rendered, c: &Rgba| {
        rendered.commands.iter().filter(|cmd| matches!(cmd, RenderCommand::StrokeRect { color, .. } if color == c)).count()
    };

    let (_, base) = session_text(Fixture::F04Form, &Drafts::new(), &NodeStates::default());
    assert_eq!(count_color(&base, &caret_color), 0);

    let (_, ptr_focus) = session_text_with_focus(Fixture::F04Form, &Drafts::new(), &NodeStates::default(), Some(FocusView { node: &port_id, visible: false, window: true }));
    assert_eq!(count_color(&ptr_focus, &caret_color), 1, "pointer focus must draw caret");
    assert_eq!(count_stroke(&ptr_focus, &focus_color), 0, "pointer focus must not draw focus ring");
    assert!(balanced(&ptr_focus.commands));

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
    });
    let mut ml_core = Core::new(Config::new(Metrics::Pixels, "renderer.test"), Box::new(FixedMeasure::pixels()));
    let ml_doc = surface_of(flat("root", ml_style, vec![ml_node]));
    let mut ml_state = MemState::new();
    ml_state.put(&ml_doc.provider_id, &ml_doc);
    ml_core.show(ml_doc.provider_id.clone(), RecordKey::new(ml_doc.record_key()));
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
    assert!(balanced(&sel_out.commands));
    let sel_indices: Vec<usize> = sel_out
        .commands
        .iter()
        .enumerate()
        .filter_map(|(i, cmd)| matches!(cmd, RenderCommand::FillRect { color, .. } if *color == sel_color).then_some(i))
        .collect();
    let text_indices: Vec<usize> = sel_out
        .commands
        .iter()
        .enumerate()
        .filter_map(|(i, cmd)| matches!(cmd, RenderCommand::Text { .. }).then_some(i))
        .collect();
    assert_eq!(sel_indices.len(), 2, "two-line selection must emit two FillRects");
    assert_eq!(text_indices.len(), 2);
    assert!(*sel_indices.iter().max().unwrap() < *text_indices.iter().min().unwrap(), "selection must draw under text");
    assert!(!sel_out.commands.iter().any(|c| matches!(c, RenderCommand::FillRect { color, .. } if *color == caret_color)), "non-collapsed selection hides caret");

    // 3. Focused empty TextInput draws caret at (inner.x, inner.y)
    let f02_set = Fixture::F02LoginEffect.load();
    let mut f02_state = MemState::from_fixture(Fixture::F02LoginEffect);
    state::script(Fixture::F02LoginEffect, &mut f02_state);
    let user_id = nid("username");
    let (_, empty_focused) = session_text_with_focus(Fixture::F02LoginEffect, &Drafts::new(), &NodeStates::default(), Some(FocusView { node: &user_id, visible: true, window: true }));
    let user_content = placed(&empty_focused, "username").content.expect("content rect");
    let empty_caret = empty_focused
        .commands
        .iter()
        .find_map(|c| match c {
            RenderCommand::FillRect { rect, color, .. } if *color == caret_color => Some(*rect),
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
    });
    let sc_doc = surface_of(flat("root", scroll_style, vec![sc_node]));
    let mut sc_state = MemState::new();
    sc_state.put(&sc_doc.provider_id, &sc_doc);
    let mut sc_core = Core::new(Config::new(Metrics::Pixels, "renderer.test"), Box::new(FixedMeasure::pixels()));
    sc_core.show(sc_doc.provider_id.clone(), RecordKey::new(sc_doc.record_key()));
    let mut sc_ids = SeqIds::new();
    sc_core.frame(FrameInput { now: Timestamp(1), viewport: (400.0, 300.0), scale: 1.0, events: vec![] }, Ports { state: &mut sc_state, ids: &mut sc_ids });
    // Tab focuses `sc` at end (l4) -> view.1 scrolls to 48px (showing lines l3 and l4, culling l0..l2)
    let key = |k| InputEvent::Key { key: k, modifiers: Modifiers::default(), repeat: false };
    let scrolled = sc_core.frame(
        FrameInput { now: Timestamp(2), viewport: (400.0, 300.0), scale: 1.0, events: vec![key(Key::Tab)] },
        Ports { state: &mut sc_state, ids: &mut sc_ids },
    );
    let drawn_lines: Vec<(f32, String)> = scrolled
        .commands
        .iter()
        .filter_map(|c| match c {
            RenderCommand::Text { origin, run: Run::Glyphs { glyphs, .. }, .. } => {
                Some((origin.1, glyphs.iter().filter_map(|g| char::from_u32(g.id)).collect()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(drawn_lines, vec![(2.0, "l3".to_string()), (18.0, "l4".to_string())]);
    let sc_caret = scrolled
        .commands
        .iter()
        .find_map(|c| match c {
            RenderCommand::FillRect { rect, color, .. } if *color == caret_color => Some(*rect),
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
        .commands
        .iter()
        .filter_map(|c| match c {
            RenderCommand::Text { origin, run: Run::Glyphs { glyphs, .. }, .. } => {
                Some((origin.1, glyphs.iter().filter_map(|g| char::from_u32(g.id)).collect()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(top_lines, vec![(2.0, "l0".to_string()), (18.0, "l1".to_string())]);

    // 5. Scrolled selection & multi-line composition cull off-screen rects at exact view boundaries
    let count_color_in = |out: &thing_core::FrameOutput, c: &Rgba| {
        out.commands.iter().filter(|cmd| matches!(cmd, RenderCommand::FillRect { color, .. } if *color == *c)).count()
    };
    let sel_rect_ys = |out: &thing_core::FrameOutput| -> Vec<f32> {
        out.commands
            .iter()
            .filter_map(|cmd| match cmd {
                RenderCommand::FillRect { rect, color, .. } if *color == sel_color => Some(rect.y),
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
fn button_renders_rounded_corners_in_pixels_and_square_in_cells() {
    let make_btn = || {
        Node::Button(ButtonNode {
            common: common("btn"),
            content: vec![text("label", "Hide")],
            on_activate: command("dismiss"),
            enabled: lit_bool(true),
        })
    };

    let px_out = rendered(flat("root", plain(), vec![make_btn()]));
    assert!(matches!(
        px_out.commands.as_slice(),
        [
            RenderCommand::FillRect { radius: fr, .. },
            RenderCommand::StrokeRect { radius: sr, .. },
            RenderCommand::Text { .. }
        ] if (*fr - 4.0).abs() < 1e-6 && (*sr - 4.0).abs() < 1e-6
    ), "Pixels button should render with 4.0 radius: {:?}", px_out.commands);

    let (_, cells_out) = inline(
        flat("root", plain(), vec![make_btn()]),
        &frame(30.0, 12.0, 1.0, Metrics::Cells),
        &ScrollOffsets::default(),
    );
    assert!(matches!(
        cells_out.commands.as_slice(),
        [
            RenderCommand::FillRect { radius: fr, .. },
            RenderCommand::StrokeRect { radius: sr, .. },
            RenderCommand::Text { .. }
        ] if *fr == 0.0 && *sr == 0.0
    ), "Cells button should keep 0.0 radius: {:?}", cells_out.commands);
}
