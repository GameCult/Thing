//! Layout: Taffy over a bound tree, device-pixel geometry, the style map and the Repeat splice.
//! `THING_BLESS=1` rewrites the `layout-*` goldens through `golden::check`.

use std::path::PathBuf;

use taffy::style_helpers::{auto, length};
use taffy::{AlignContent, AlignItems, AvailableSpace, FlexDirection, Style, TaffyTree};
use thing_contract::*;
use thing_core::bind::{Binder, BoundTree};
use thing_core::diagnostic::Code;
use thing_core::layout::{Constraint, FrameError, LaidNode, LayoutError, LaidTree, LayoutFrame, Leaf, Measure, Metrics, layout};
use thing_core::port::Ledger;
use thing_core::resolve::{Limits, resolve};
use thing_testkit::build::*;
use thing_testkit::fixture::Fixture;
use thing_testkit::golden;
use thing_testkit::mem_state::MemState;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::state::{self, Swarm};

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens")
}

fn pixels(w: f32, h: f32, scale: f32) -> LayoutFrame {
    LayoutFrame { viewport: (w, h), scale, metrics: Metrics::Pixels }
}

fn cells(w: f32, h: f32) -> LayoutFrame {
    LayoutFrame { viewport: (w, h), scale: 1.0, metrics: Metrics::Cells }
}

fn bind(state: &mut MemState, document: &SurfaceDocument) -> Result<BoundTree, Code> {
    bind_with(state, document, Limits::default())
}

fn bind_with(state: &mut MemState, document: &SurfaceDocument, limits: Limits) -> Result<BoundTree, Code> {
    let resolution = resolve(document, state, &limits);
    let Some(tree) = resolution.tree else {
        return Err(resolution.diagnostics.iter().find(|d| d.code.refuses_document()).map(|d| d.code).expect("a refusal"));
    };
    let mut binder = Binder::new(limits);
    binder.bind(tree, state, &mut Ledger::new());
    Ok(binder.tree(&document.record_key()).expect("bound").clone())
}

fn render(laid: &LaidTree) -> String {
    let mut out = String::new();
    for LaidNode { id, rect, content, clip } in &laid.nodes {
        out += &format!("{}\t{}\t{}\t{}\t{}", id.as_str(), rect.x, rect.y, rect.w, rect.h);
        if *clip {
            out += "\tclip";
        }
        if let Some((w, h)) = content {
            out += &format!("\tcontent {w}x{h}");
        }
        out += "\n";
    }
    out
}

/// Every surface of a fixture, resolved, bound under the fixture's state script and laid out.
fn laid_fixture(fixture: Fixture, frame: &LayoutFrame) -> Vec<(String, Result<LaidTree, Code>)> {
    let set = fixture.load();
    let mut state = MemState::from_fixture(fixture);
    state::script(fixture, &mut state);
    set.surfaces
        .iter()
        .map(|document| {
            let laid = bind(&mut state, document).map(|tree| {
                let mut measure = match frame.metrics {
                    Metrics::Pixels => FixedMeasure::pixels(&set.catalogs),
                    Metrics::Cells => FixedMeasure::cells(&set.catalogs),
                };
                layout(&tree, frame, &mut measure).unwrap()
            });
            (document.record_key(), laid)
        })
        .collect()
}

fn fixture_text(fixture: Fixture, frame: &LayoutFrame) -> String {
    let mut out = String::new();
    for (key, laid) in laid_fixture(fixture, frame) {
        match laid {
            Ok(laid) => {
                let mode = if frame.metrics == Metrics::Cells { "cells" } else { "pixels" };
                out += &format!("surface {key} viewport {}x{} scale {} {mode}\n", frame.viewport.0, frame.viewport.1, frame.scale);
                out += &render(&laid);
            }
            Err(code) => out += &format!("surface {key} refused {code:?}\n"),
        }
    }
    out
}

fn stem(fixture: Fixture) -> String {
    fixture.file_name().trim_end_matches(".surface.cc").to_string()
}

fn check(fixture: Fixture, suffix: &str, frame: &LayoutFrame) -> String {
    let text = fixture_text(fixture, frame);
    golden::check(&golden_dir(), &format!("layout-{}{suffix}.txt", stem(fixture)), text.as_bytes());
    text
}

const NOT_HERE: [Fixture; 2] = [Fixture::F05ModalOverlay, Fixture::F06ScrollList];

#[test]
fn goldens() {
    for fixture in Fixture::ALL.into_iter().filter(|f| !NOT_HERE.contains(f)) {
        check(fixture, "", &pixels(800.0, 600.0, 1.0));
    }
    check(Fixture::F01SwarmDashboard, "-scale2", &pixels(800.0, 600.0, 2.0));
    check(Fixture::F01SwarmDashboard, "-scale1.5", &pixels(800.0, 600.0, 1.5));
    check(Fixture::F08EmbedViewport, "-scale1.5", &pixels(800.0, 600.0, 1.5));
    check(Fixture::F12TextEdge, "-scale1.5", &pixels(800.0, 600.0, 1.5));
    check(Fixture::F01SwarmDashboard, "-cells", &cells(100.0, 37.0));
}

#[test]
fn determinism() {
    for fixture in Fixture::ALL.into_iter().filter(|f| !NOT_HERE.contains(f)) {
        for frame in [pixels(800.0, 600.0, 1.0), pixels(800.0, 600.0, 1.5)] {
            let first = laid_fixture(fixture, &frame);
            let second = laid_fixture(fixture, &frame);
            let fresh = std::thread::spawn(move || laid_fixture(fixture, &frame)).join().unwrap();
            assert_eq!(first, second, "{fixture:?} twice");
            assert_eq!(first, fresh, "{fixture:?} on a fresh thread");
            let bytes = |runs: &[(String, Result<LaidTree, Code>)]| format!("{runs:?}");
            assert_eq!(bytes(&first), bytes(&fresh));
        }
    }
}

#[test]
fn scale_linearity() {
    let one = laid_fixture(Fixture::F01SwarmDashboard, &pixels(800.0, 600.0, 1.0));
    let two = laid_fixture(Fixture::F01SwarmDashboard, &pixels(800.0, 600.0, 2.0));
    let (one, two) = (one[0].1.as_ref().unwrap(), two[0].1.as_ref().unwrap());
    assert_eq!(one.nodes.len(), two.nodes.len());
    assert!(one.nodes.len() > 5);
    for (a, b) in one.nodes.iter().zip(&two.nodes) {
        assert_eq!(a.id, b.id);
        let doubled = |v: f32| v * 2.0;
        assert_eq!((doubled(a.rect.x), doubled(a.rect.y), doubled(a.rect.w), doubled(a.rect.h)), (b.rect.x, b.rect.y, b.rect.w, b.rect.h), "{}", a.id.as_str());
    }
}

// ---- inline trees ----------------------------------------------------------------------

/// The initial value of every slot: a Row flex box with no gap, padding or size.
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
    }
}

fn all<T: Copy>(v: f32) -> taffy::Rect<T>
where
    T: taffy::style_helpers::FromLength,
{
    taffy::Rect { left: length(v), right: length(v), top: length(v), bottom: length(v) }
}

fn bx(id: &str, style: BoxStyle, children: Vec<Node>) -> Node {
    Node::Box(BoxNode { common: common(id), style, paint: plain_paint(), role: Role::Group, children })
}

fn bx_paint(id: &str, style: BoxStyle, paint: Paint, children: Vec<Node>) -> Node {
    Node::Box(BoxNode { common: common(id), style, paint, role: Role::Group, children })
}

fn embed(id: &str, w: f64, h: f64) -> Node {
    Node::Embed(EmbedNode { common: common(id), slot_kind: "k".into(), slot_id: id.into(), width: w, height: h })
}

fn sized(w: f64, h: f64) -> BoxStyle {
    BoxStyle { size: size2(px(w), px(h)), ..plain() }
}

fn surface_of(root: Node) -> SurfaceDocument {
    SurfaceDocument {
        provider_id: ProviderId::new("provider.layout"),
        label: seg("inline"),
        version: ver(1),
        title: "inline".into(),
        root,
        commands: vec![],
    }
}

fn lay_with(state: &mut MemState, root: Node, frame: &LayoutFrame) -> LaidTree {
    let tree = bind(state, &surface_of(root)).expect("resolves");
    layout(&tree, frame, &mut FixedMeasure::pixels(&[])).unwrap()
}

fn lay(root: Node, w: f32, h: f32) -> LaidTree {
    lay_with(&mut MemState::new(), root, &pixels(w, h, 1.0))
}

fn rect(laid: &LaidTree, id: &str) -> (f32, f32, f32, f32) {
    let node = laid.nodes.iter().find(|n| n.id.as_str() == id).unwrap_or_else(|| panic!("no node {id}"));
    (node.rect.x, node.rect.y, node.rect.w, node.rect.h)
}

fn ids(laid: &LaidTree) -> Vec<&str> {
    laid.nodes.iter().map(|n| n.id.as_str()).collect()
}

#[test]
fn raw_taffy_rederivation() {
    // row, gap 10, padding 5, border 2, 400x200; a is 100x50, b grows and holds b1, c is absolute.
    let mut root = sized(400.0, 200.0);
    root.gap = size2(px(10.0), px(10.0));
    root.padding = edges(px(5.0));
    let mut b = BoxStyle { grow: 1.0, direction: Direction::Column, ..plain() };
    b.padding = edges(px(3.0));
    let mut c = sized(30.0, 30.0);
    c.position = Position::Absolute;
    c.inset = Edges { top: px(20.0), right: Dimension::Auto, bottom: Dimension::Auto, left: px(10.0) };
    let paint = Paint { background: None, border: Some(Border { color: ColorRef::Rgba(Rgba { r: 0, g: 0, b: 0, a: 255 }), width: 2.0 }), radius: 0.0 };
    let laid = lay(
        bx_paint("root", root, paint, vec![
            bx("a", sized(100.0, 50.0), vec![]),
            bx("b", b, vec![bx("b1", sized(20.0, 20.0), vec![])]),
            bx("c", c, vec![]),
        ]),
        800.0,
        600.0,
    );

    let mut t: TaffyTree<()> = TaffyTree::new();
    let leaf = |t: &mut TaffyTree<()>, w: f32, h: f32| {
        t.new_leaf(Style { size: taffy::Size { width: length(w), height: length(h) }, ..Default::default() }).unwrap()
    };
    let a = leaf(&mut t, 100.0, 50.0);
    let b1 = leaf(&mut t, 20.0, 20.0);
    let b = t
        .new_with_children(
            Style { flex_grow: 1.0, flex_direction: FlexDirection::Column, padding: all(3.0), ..Default::default() },
            &[b1],
        )
        .unwrap();
    let c = t
        .new_leaf(Style {
            position: taffy::Position::Absolute,
            size: taffy::Size { width: length(30.0), height: length(30.0) },
            inset: taffy::Rect { left: length(10.0), top: length(20.0), right: auto(), bottom: auto() },
            ..Default::default()
        })
        .unwrap();
    let root = t
        .new_with_children(
            Style {
                position: taffy::Position::Relative,
                size: taffy::Size { width: length(400.0), height: length(200.0) },
                gap: taffy::Size { width: length(10.0), height: length(10.0) },
                padding: all(5.0),
                border: all(2.0),
                align_items: AlignItems::STRETCH,
                align_content: AlignContent::STRETCH,
                justify_content: AlignContent::FLEX_START,
                ..Default::default()
            },
            &[a, b, c],
        )
        .unwrap();
    let viewport = t
        .new_with_children(
            Style {
                display: taffy::Display::Block,
                position: taffy::Position::Relative,
                size: taffy::Size { width: length(800.0), height: length(600.0) },
                ..Default::default()
            },
            &[root],
        )
        .unwrap();
    t.compute_layout(viewport, taffy::Size { width: AvailableSpace::Definite(800.0), height: AvailableSpace::Definite(600.0) }).unwrap();
    let at = |node, parent: (f32, f32)| {
        let l = t.layout(node).unwrap();
        ((parent.0 + l.location.x, parent.1 + l.location.y), (l.size.width, l.size.height))
    };
    let (root_at, root_size) = at(root, (0.0, 0.0));
    let expect = |id: &str, origin: (f32, f32), size: (f32, f32)| {
        assert_eq!(rect(&laid, id), (origin.0, origin.1, size.0, size.1), "{id}");
    };
    expect("root", root_at, root_size);
    let (a_at, a_size) = at(a, root_at);
    expect("a", a_at, a_size);
    let (b_at, b_size) = at(b, root_at);
    expect("b", b_at, b_size);
    let (b1_at, b1_size) = at(b1, b_at);
    expect("b1", b1_at, b1_size);
    let (c_at, c_size) = at(c, root_at);
    expect("c", c_at, c_size);
    // The hand tree is not a restatement of the mapping: pin the shape it must have.
    assert_eq!((a_at, b_at.0, c_size), ((7.0, 7.0), 117.0, (30.0, 30.0)));
    assert_eq!(c_at, (root_at.0 + 12.0, root_at.1 + 22.0));
}

#[test]
fn arm_table() {
    let probe = |mutate: &dyn Fn(&mut BoxStyle)| {
        let mut style = sized(100.0, 50.0);
        mutate(&mut style);
        lay(bx("root", plain(), vec![bx("child", style, vec![embed("e", 10.0, 10.0)])]), 400.0, 300.0)
    };
    let one = |laid: &LaidTree, field: &str| {
        assert_eq!(laid.diagnostics.len(), 1, "{:?}", laid.diagnostics);
        let d = &laid.diagnostics[0];
        assert_eq!((d.code, d.node.as_ref().map(|n| n.as_str()), d.detail.as_str()), (Code::StyleValueInvalid, Some("child"), field));
        assert!(!d.code.refuses_document());
    };
    let initial = |mutate: &dyn Fn(&mut BoxStyle)| {
        let mut style = sized(100.0, 50.0);
        mutate(&mut style);
        lay(bx("root", plain(), vec![bx("child", style, vec![embed("e", 10.0, 10.0)])]), 400.0, 300.0).nodes
    };

    let fr = probe(&|s| s.size.width = Dimension::Fr(Scalar { value: 1.0 }));
    one(&fr, "size");
    assert_eq!(fr.nodes, initial(&|s| s.size.width = Dimension::Auto));
    let content = probe(&|s| s.min_size.width = Dimension::Content);
    one(&content, "min_size");
    let padding = probe(&|s| s.padding.top = Dimension::Auto);
    one(&padding, "padding");
    assert_eq!(padding.nodes, initial(&|s| s.padding.top = px(0.0)));
    one(&probe(&|s| s.gap.width = px(-1.0)), "gap");
    let grow = probe(&|s| s.grow = f64::NAN);
    one(&grow, "grow");
    assert_eq!(grow.nodes, initial(&|s| s.grow = 0.0));
    let shrink = probe(&|s| s.shrink = -1.0);
    one(&shrink, "shrink");
    assert_eq!(shrink.nodes, initial(&|s| s.shrink = 1.0));
    // A slot is named once however many of its parts are wrong.
    one(&probe(&|s| s.gap = size2(px(-1.0), px(-2.0))), "gap");
    one(&probe(&|s| s.grow = 5e6), "grow");
    let wide = probe(&|s| s.size.width = px(1e40));
    one(&wide, "size");
    assert_eq!(wide.nodes, initial(&|s| s.size.width = Dimension::Auto));
    one(&probe(&|s| s.basis = Dimension::Fr(Scalar { value: 1.0 })), "basis");
    one(&probe(&|s| s.grid_columns = vec![Dimension::Content, px(-1.0)]), "grid_columns");
    let border = {
        let paint = Paint { background: None, border: Some(Border { color: ColorRef::Rgba(Rgba { r: 0, g: 0, b: 0, a: 0 }), width: -1.0 }), radius: 0.0 };
        lay(bx("root", plain(), vec![bx_paint("child", sized(100.0, 50.0), paint, vec![])]), 400.0, 300.0)
    };
    one(&border, "border");

    // Negative margin and inset are legal.
    let negative = probe(&|s| s.margin.left = px(-5.0));
    assert!(negative.diagnostics.is_empty());
    assert_eq!(rect(&negative, "child").0, -5.0);
}

#[test]
fn taffy_edges() {
    // A percent height under an auto-height parent behaves as auto.
    let mut child = plain();
    child.size.height = Dimension::Percent(Scalar { value: 50.0 });
    let laid = lay(bx("root", plain(), vec![bx("child", child, vec![embed("e", 10.0, 20.0)])]), 400.0, 300.0);
    assert_eq!(rect(&laid, "child").3, 20.0);

    // min wins over max.
    let mut clamped = sized(100.0, 10.0);
    clamped.min_size.width = px(80.0);
    clamped.max_size.width = px(50.0);
    assert_eq!(rect(&lay(bx("root", plain(), vec![bx("c", clamped, vec![])]), 400.0, 300.0), "c").2, 80.0);

    // Content shrink-wraps a text leaf inside a column that stretches the rest.
    let column = BoxStyle { direction: Direction::Column, ..plain() };
    let wrapped = BoxStyle { size: size2(Dimension::Content, Dimension::Auto), ..plain() };
    let laid = lay(
        bx("root", column, vec![bx("wrap", wrapped, vec![text("t", "hello")]), bx("stretch", plain(), vec![])]),
        200.0,
        300.0,
    );
    assert_eq!(rect(&laid, "wrap").2, 40.0);
    assert_eq!(rect(&laid, "stretch").2, 200.0);

    // Fr, Px and Content tracks with auto placement.
    let mut grid = BoxStyle { display: Display::Grid, size: size2(px(400.0), Dimension::Auto), ..plain() };
    grid.grid_columns = vec![px(100.0), Dimension::Fr(Scalar { value: 1.0 }), Dimension::Content];
    let laid = lay(
        bx("root", grid, vec![embed("g1", 10.0, 10.0), embed("g2", 10.0, 10.0), embed("g3", 50.0, 10.0), embed("g4", 10.0, 10.0)]),
        800.0,
        600.0,
    );
    assert_eq!((rect(&laid, "g1").0, rect(&laid, "g2").0, rect(&laid, "g3").0), (0.0, 100.0, 350.0));
    assert_eq!((rect(&laid, "g4").0, rect(&laid, "g4").1), (0.0, 10.0));

    // Overflow Scroll reports the content size; Clip only clips.
    let mut scroll = sized(100.0, 50.0);
    scroll.overflow = Overflow::Scroll;
    let mut clip = sized(100.0, 50.0);
    clip.overflow = Overflow::Clip;
    let laid = lay(
        bx("root", plain(), vec![bx("scroll", scroll, vec![embed("big", 200.0, 300.0)]), bx("clip", clip, vec![embed("big2", 200.0, 300.0)])]),
        800.0,
        600.0,
    );
    let node = |id: &str| laid.nodes.iter().find(|n| n.id.as_str() == id).unwrap();
    assert_eq!((node("scroll").clip, node("scroll").content), (true, Some((200.0, 300.0))));
    assert_eq!((node("clip").clip, node("clip").content), (true, None));
    assert_eq!((node("root").clip, node("root").content), (false, None));
}

#[test]
fn item_alignment_and_content_arms() {
    // align_items Auto is CSS normal: items stretch across the cross axis.
    let column = BoxStyle { direction: Direction::Column, align_items: ItemAlign::Auto, size: size2(px(200.0), Dimension::Auto), ..plain() };
    let laid = lay(bx("root", column, vec![bx("stretched", plain(), vec![embed("e", 10.0, 10.0)])]), 800.0, 600.0);
    assert_eq!(rect(&laid, "stretched").2, 200.0);

    // basis Content ignores the declared width: the item takes its content.
    let basis = BoxStyle { basis: Dimension::Content, ..sized(100.0, 10.0) };
    let laid = lay(bx("root", plain(), vec![bx("b", basis, vec![embed("e", 30.0, 10.0)])]), 800.0, 600.0);
    assert_eq!(rect(&laid, "b").2, 30.0);

    // A Content track is as wide as its widest item and does not stretch; an Auto track does.
    let mut grid = BoxStyle { display: Display::Grid, size: size2(px(400.0), Dimension::Auto), justify_content: ContentAlign::Stretch, ..plain() };
    grid.grid_columns = vec![Dimension::Content, Dimension::Auto];
    let laid = lay(bx("root", grid, vec![embed("c1", 50.0, 10.0), embed("c2", 10.0, 10.0)]), 800.0, 600.0);
    assert_eq!(rect(&laid, "c2").0, 50.0);

    // A Fr track holds at least its content.
    let mut grid = BoxStyle { display: Display::Grid, size: size2(px(100.0), Dimension::Auto), ..plain() };
    let fr = || Dimension::Fr(Scalar { value: 1.0 });
    grid.grid_columns = vec![fr(), fr()];
    let laid = lay(bx("root", grid, vec![embed("f1", 80.0, 10.0), embed("f2", 10.0, 10.0)]), 800.0, 600.0);
    assert_eq!(rect(&laid, "f2").0, 80.0);

    // Scroll lets a flex item shrink below its content; Clip does not.
    let item = |overflow| BoxStyle { overflow, ..plain() };
    let laid = lay(
        bx("root", sized(100.0, 20.0), vec![
            bx("scroll", item(Overflow::Scroll), vec![embed("a", 300.0, 10.0)]),
        ]),
        800.0,
        600.0,
    );
    assert_eq!(rect(&laid, "scroll").2, 100.0);
    let laid = lay(
        bx("root", sized(100.0, 20.0), vec![bx("clip", item(Overflow::Clip), vec![embed("a", 300.0, 10.0)])]),
        800.0,
        600.0,
    );
    assert_eq!(rect(&laid, "clip").2, 300.0);

    // A scrollable content size is whole device pixels.
    let mut scroll = sized(100.0, 50.0);
    scroll.overflow = Overflow::Scroll;
    let laid = lay(bx("root", plain(), vec![bx("s", scroll, vec![embed("big", 200.4, 300.6)])]), 800.0, 600.0);
    assert_eq!(laid.nodes[1].content, Some((200.0, 301.0)));
}

#[test]
fn available_space_is_logical() {
    // A text leaf that is not stretched wraps at the room it is offered: 100 logical px at any
    // scale, which holds twelve 8 px characters.
    let column = BoxStyle { direction: Direction::Column, align_items: ItemAlign::Start, ..sized(100.0, 600.0) };
    let root = bx("root", column, vec![text("t", &"xxxx ".repeat(10))]);
    for scale in [1.0, 2.0] {
        let laid = lay_with(&mut MemState::new(), root.clone(), &pixels(800.0, 600.0, scale));
        assert_eq!(rect(&laid, "t").2, 96.0 * scale);
    }
}

#[test]
fn repeat_splice() {
    let laid = &laid_fixture(Fixture::F01SwarmDashboard, &pixels(800.0, 600.0, 1.0))[0].1;
    let laid = laid.as_ref().unwrap();
    let names: Vec<_> = laid.nodes.iter().filter(|n| n.id.as_str().ends_with("mind-name")).collect();
    assert_eq!(names.len(), 3);
    // The instances are direct items of the two-column grid: the Repeat has no box, and the
    // three instances tile the tracks after the load text, ahead of the button.
    let cells: Vec<_> = names.iter().map(|n| (n.rect.x, n.rect.y)).collect();
    assert!(cells[0].0 > cells[1].0 && cells[2].0 == cells[0].0);
    assert!(cells[1].1 > cells[0].1 && cells[2].1 == cells[1].1);
    assert!(!ids(laid).contains(&"minds"));
    let depth = |id: &str| id.matches('/').count();
    let root_children: Vec<_> = laid.nodes.iter().filter(|n| depth(n.id.as_str()) <= 1 && n.id.as_str() != "root").collect();
    assert!(root_children.len() >= 5);

    // A Repeat in error contributes nothing: its sibling sits where it would without it.
    let provider = ProviderId::new("provider.swarm");
    let mut state = MemState::new();
    for key in ["mind-1", "mind-2"] {
        state.put_state(&provider, key, &Swarm { id: "same".into(), name: key.into(), load: 0.0 });
    }
    let repeat = |id: &str| {
        Node::Repeat(RepeatNode {
            common: common(id),
            collection: CollectionSource::Records(RecordsSource {
                provider: Some(provider.clone()),
                schema: SchemaId::new("gamecult.thing.test.swarm.v1"),
                key_prefix: "mind-".into(),
            }),
            key_member: path(&["Id"]),
            template: std::boxed::Box::new(embed("row", 10.0, 10.0)),
        })
    };
    let column = BoxStyle { direction: Direction::Column, ..plain() };
    let with = lay_with(&mut state, bx("root", column.clone(), vec![repeat("rows"), embed("after", 5.0, 5.0)]), &pixels(400.0, 300.0, 1.0));
    let without = lay_with(&mut state, bx("root", column, vec![embed("after", 5.0, 5.0)]), &pixels(400.0, 300.0, 1.0));
    let tree = bind(&mut state, &surface_of(bx("root", plain(), vec![repeat("rows")]))).unwrap();
    assert!(tree.repeat_error(&nid("rows")).is_some(), "the fixture's Repeat is in error");
    assert_eq!(rect(&with, "after"), rect(&without, "after"));
    assert_eq!(ids(&with), ["root", "after"]);
}

#[test]
fn visibility() {
    let provider = ProviderId::new("provider.swarm");
    let mut state = MemState::new();
    state.put_state(&provider, "summary", &Swarm { id: "summary".into(), name: "Swarm".into(), load: 0.4 });
    let visible_by = |schema: &str, key: &str, member: &str| BoolSource::Bound(Bind {
        source: StateSource::Record(StateRef { provider: Some(provider.clone()), schema: SchemaId::new(schema), key: RecordKey::new(key) }),
        member: path(&[member]),
        format: None,
    });
    let hidden = |id: &str, visible: BoolSource, children: Vec<Node>| {
        let mut node = bx(id, sized(10.0, 10.0), children);
        if let Node::Box(b) = &mut node {
            b.common.visible = visible;
        }
        node
    };
    let root = bx("root", plain(), vec![
        hidden("gone", lit_bool(false), vec![embed("gone-child", 5.0, 5.0)]),
        // The record does not exist: Absent.
        hidden("absent", visible_by("gamecult.thing.test.swarm.v1", "missing", "Name"), vec![]),
        // A text member read as a bool: Error.
        hidden("error", visible_by("gamecult.thing.test.swarm.v1", "summary", "Name"), vec![]),
        hidden("shown", lit_bool(true), vec![]),
    ]);
    let laid = lay_with(&mut state, root, &pixels(400.0, 300.0, 1.0));
    assert_eq!(ids(&laid), ["root", "absent", "error", "shown"]);
}

#[test]
fn embed_exact() {
    let row = sized(200.0, 100.0);
    let laid = lay(bx("root", row, vec![embed("viewport", 320.0, 180.0), bx("other", sized(150.0, 20.0), vec![])]), 800.0, 600.0);
    assert_eq!(rect(&laid, "viewport").2, 320.0);
    assert_eq!(rect(&laid, "viewport").3, 180.0);
    let f08 = laid_fixture(Fixture::F08EmbedViewport, &pixels(800.0, 600.0, 1.0));
    let f08 = f08[0].1.as_ref().unwrap();
    assert_eq!(rect(f08, "viewport").2, 320.0);
    assert_eq!(rect(f08, "viewport").3, 180.0);
}

#[test]
fn image_measures_through_the_measure() {
    struct Fixed;
    impl Measure for Fixed {
        fn measure(&mut self, leaf: &Leaf, _: Constraint) -> (f32, f32) {
            match leaf {
                Leaf::Image { .. } => (40.0, 20.0),
                _ => (0.0, 0.0),
            }
        }
    }
    let image = Node::Image(ImageNode {
        common: common("pic"),
        catalog: "c".into(),
        asset: "a".into(),
        fit: ImageFit::Contain,
        alt: lit_text("alt"),
    });
    let root = bx("root", BoxStyle { direction: Direction::Column, size: size2(px(200.0), Dimension::Auto), ..plain() }, vec![image]);
    let tree = bind(&mut MemState::new(), &surface_of(root)).unwrap();
    let laid = layout(&tree, &pixels(800.0, 600.0, 1.0), &mut Fixed).unwrap();
    // Stretched across the column, the image keeps its two-to-one shape.
    assert_eq!(rect(&laid, "pic"), (0.0, 0.0, 200.0, 100.0));
    // With no extent known, an Image is 0x0.
    let none = layout(&tree, &pixels(800.0, 600.0, 1.0), &mut FixedMeasure::pixels(&[])).unwrap();
    assert_eq!(rect(&none, "pic").2 + rect(&none, "pic").3, 200.0);
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Flex,
    Grid,
    Block,
    Scroll,
}

const KINDS: [Kind; 4] = [Kind::Flex, Kind::Grid, Kind::Block, Kind::Scroll];

fn kind_style(kind: Kind) -> BoxStyle {
    let auto_track = || vec![Dimension::Auto];
    match kind {
        Kind::Flex => plain(),
        Kind::Grid => BoxStyle { display: Display::Grid, grid_columns: auto_track(), grid_rows: auto_track(), ..plain() },
        Kind::Block => BoxStyle { display: Display::Block, ..plain() },
        Kind::Scroll => BoxStyle { overflow: Overflow::Scroll, ..plain() },
    }
}

/// `levels` nested boxes of one kind with a text leaf at the bottom.
#[test]
fn invalid_image_measures_are_named_and_harmless() {
    struct Image((f32, f32));
    impl Measure for Image {
        fn measure(&mut self, leaf: &Leaf, _: Constraint) -> (f32, f32) {
            match leaf {
                Leaf::Image { .. } => self.0,
                _ => (8.0, 16.0),
            }
        }
    }
    let picture = || Node::Image(ImageNode { common: common("pic"), catalog: "c".into(), asset: "a".into(), fit: ImageFit::Contain, alt: lit_text("alt") });
    let root = || bx("root", BoxStyle { direction: Direction::Column, size: size2(px(200.0), Dimension::Auto), ..plain() }, vec![picture(), text("sibling", "hi")]);
    let tree = bind(&mut MemState::new(), &surface_of(root())).unwrap();
    let try_run = |size| layout(&tree, &pixels(800.0, 600.0, 1.0), &mut Image(size));
    let run = |size| try_run(size).unwrap();
    let mut refused = 0;
    for size in [(1e7, 1e-30), (1e-30, 1e7), (0.0, 5.0), (f32::NAN, 1.0), (f32::INFINITY, 1.0), (-1.0, 2.0), (1e8, 1e8), (1.0, 1e7), (1e-3, 5.0), (3e6, 3e6)] {
        // The measure still answers at its own size, so a bogus extent may also reach past the
        // precision bound: then the layout is refused, which is as far from a silent shift.
        let laid = match try_run(size) {
            Ok(laid) => laid,
            Err(LayoutError::OutOfRange(_)) => {
                refused += 1;
                continue;
            }
            Err(other) => panic!("{other:?}"),
        };
        assert_eq!(laid.diagnostics.len(), 1, "{size:?}");
        let d = &laid.diagnostics[0];
        assert_eq!((d.code, d.node.as_ref().map(|n| n.as_str()), d.detail.as_str()), (Code::StyleValueInvalid, Some("pic"), "measure"), "{size:?}");
        // The sibling keeps its size (stretched across the column) and is not zeroed.
        let sibling = rect(&laid, "sibling");
        assert_eq!((sibling.2, sibling.3), (200.0, 16.0), "{size:?}");
        assert!(laid.nodes.iter().all(|n| [n.rect.x, n.rect.y, n.rect.w, n.rect.h].iter().all(|v| v.is_finite())), "{size:?}");
    }
    assert!(refused < 10, "some invalid measures lay out with a diagnostic");
    // The bound is judged in device px: 1.5e6 logical px at scale 2 is past it.
    match layout(&tree, &pixels(800.0, 600.0, 2.0), &mut Image((1.5e6, 1.5e6))) {
        Ok(doubled) => assert_eq!(doubled.diagnostics.len(), 1),
        Err(LayoutError::OutOfRange(_)) => {}
        Err(other) => panic!("{other:?}"),
    }
    // No extent yet (0x0) is not a fault, and a sound ratio is kept.
    assert!(run((0.0, 0.0)).diagnostics.is_empty());
    let sound = run((40.0, 20.0));
    assert!(sound.diagnostics.is_empty());
    assert_eq!(rect(&sound, "pic").3, 100.0);
}

fn chain(kind: Kind, levels: usize) -> Node {
    let mut node = text("bottom", "x");
    for level in (0..levels).rev() {
        node = bx(&format!("deep-{level}"), kind_style(kind), vec![node]);
    }
    node
}

fn deep_limits() -> Limits {
    Limits { max_tree_depth: 4096, ..Limits::default() }
}

fn run_default_thread(tree: &BoundTree) -> LaidTree {
    std::thread::scope(|scope| {
        scope
            .spawn(|| layout(tree, &pixels(800.0, 600.0, 1.0), &mut FixedMeasure::pixels(&[])).unwrap())
            .join()
            .expect("layout stays inside a default thread stack")
    })
}

#[test]
fn depth() {
    // f11 is 84 Box levels, as deep as CultCache decodes.
    let mut state = MemState::from_fixture(Fixture::F11Deep);
    let document = Fixture::F11Deep.load().surfaces.remove(0);
    let tree = bind(&mut state, &document).unwrap();
    assert!(run_default_thread(&tree).nodes.len() > 20);

    // Every display kind at 1,024 levels (the resolver STACK_BOUND, the leaf included) lays out on a default thread. The tree is built and
    // dropped on a roomy one: only layout is held to the default stack.
    for kind in KINDS {
        let nodes = std::thread::Builder::new()
            .stack_size(128 * 1024 * 1024)
            .spawn(move || {
                let document = surface_of(chain(kind, 1023));
                let tree = bind_with(&mut MemState::new(), &document, deep_limits()).unwrap();
                run_default_thread(&tree).nodes.len()
            })
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(nodes, 1024, "{kind:?}");
    }
}

/// How much stack one level of nesting takes inside Taffy, per kind. STACK_PER_LEVEL is twice
/// the worst of these in a debug build; run with --nocapture to read them.
#[test]
fn stack_per_level() {
    struct Probe(Option<usize>);
    impl Measure for Probe {
        fn measure(&mut self, _: &Leaf, _: Constraint) -> (f32, f32) {
            let left = stacker::remaining_stack().unwrap_or(0);
            self.0 = Some(self.0.map_or(left, |low| low.min(left)));
            (8.0, 16.0)
        }
    }
    for kind in KINDS {
        let used = |levels: usize| {
            let tree = bind(&mut MemState::new(), &surface_of(chain(kind, levels))).unwrap();
            let mut probe = Probe(None);
            layout(&tree, &pixels(800.0, 600.0, 1.0), &mut probe).unwrap();
            probe.0.expect("the bottom text was measured")
        };
        // The segment is sized by depth, so each run leaves a different amount of its own.
        let (shallow, deep) = (used(16), used(48));
        println!("LAYOUT_STACK_PROBE {kind:?}: shallow {shallow} deep {deep}");
    }
}

#[test]
fn extreme_values_never_panic() {
    let huge = |v: f64| px(v);
    let count = std::cell::Cell::new(0);
    let boxed_with = |mutate: &dyn Fn(&mut BoxStyle)| {
        let mut style = sized(10.0, 10.0);
        mutate(&mut style);
        count.set(count.get() + 1);
        bx(&format!("child{}", count.get()), style, vec![embed(&format!("e{}", count.get()), 5.0, 5.0)])
    };
    let root = bx("root", plain(), vec![
        boxed_with(&|s| s.size = size2(huge(3e38), huge(3e38))),
        boxed_with(&|s| s.margin = edges(huge(3e38))),
        boxed_with(&|s| s.padding = edges(huge(3e38))),
        boxed_with(&|s| s.size.width = Dimension::Percent(Scalar { value: 3e38 })),
        boxed_with(&|s| s.grow = 3e38),
        boxed_with(&|s| s.gap = size2(huge(1e7 + 1.0), huge(0.0))),
        boxed_with(&|s| s.grid_columns = vec![Dimension::Fr(Scalar { value: 3e38 })]),
        embed("big-embed", 3e38, 3e38),
    ]);
    let laid = lay(root, 800.0, 600.0);
    assert!(!laid.diagnostics.is_empty());
    assert!(laid.diagnostics.iter().all(|d| d.code == Code::StyleValueInvalid && d.node.is_some()));
    assert!(laid.diagnostics.iter().any(|d| d.node.as_ref().map(|n| n.as_str()) == Some("big-embed")));
    // A length at the bound is legal; one past it is not.
    let at = lay(bx("root", plain(), vec![bx("c", sized(2_097_152.0, 10.0), vec![])]), 800.0, 600.0);
    assert!(at.diagnostics.is_empty());
    let past = lay(bx("root", plain(), vec![bx("c", sized(2_097_153.0, 10.0), vec![])]), 800.0, 600.0);
    assert_eq!(past.diagnostics.len(), 1);
    // The bound is on device pixels: 6e6 logical px at scale 2 is past it.
    let scaled = lay_with(&mut MemState::new(), bx("root", plain(), vec![bx("c", sized(6e6, 10.0), vec![])]), &pixels(800.0, 600.0, 2.0));
    assert_eq!(scaled.diagnostics.len(), 1);

    // A measure that answers beyond the bound is clamped to it.
    struct Huge;
    impl Measure for Huge {
        fn measure(&mut self, _: &Leaf, _: Constraint) -> (f32, f32) {
            (f32::MAX, f32::INFINITY)
        }
    }
    let tree = bind(&mut MemState::new(), &surface_of(bx("root", plain(), vec![text("t", "x"), text("u", "y")]))).unwrap();
    // Two clamped texts side by side reach past the bound together: refused, naming the second.
    match layout(&tree, &pixels(800.0, 600.0, 1.0), &mut Huge) {
        Err(LayoutError::OutOfRange(d)) => {
            assert_eq!((d.code, d.node.as_ref().map(|n| n.as_str())), (Code::LayoutOutOfRange, Some("u")));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn image_measures_never_resize_fixed_siblings() {
    struct Image((f32, f32));
    impl Measure for Image {
        fn measure(&mut self, leaf: &Leaf, _: Constraint) -> (f32, f32) {
            match leaf {
                Leaf::Image { .. } => self.0,
                _ => (8.0, 16.0),
            }
        }
    }
    let picture = || Node::Image(ImageNode { common: common("pic"), catalog: "c".into(), asset: "a".into(), fit: ImageFit::Fill, alt: lit_text("alt") });
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    // Lengths are log-uniform over the allowed range, [1/8, 2^21], edges included.
    let mut length = |next: &mut dyn FnMut() -> u64| {
        let unit = (next() % 10_001) as f32 / 10_000.0;
        (0.125f32 * (2_097_152.0f32 / 0.125).powf(unit)).clamp(0.125, 2_097_152.0)
    };
    for round in 0..400 {
        let size = if round % 7 == 0 { (length(&mut next), length(&mut next)) } else { (length(&mut next).min(4096.0), length(&mut next).min(4096.0)) };
        let direction = if round % 2 == 0 { Direction::Column } else { Direction::Row };
        let fixed = BoxStyle { shrink: 0.0, ..sized(30.0, 20.0) };
        let siblings = vec![embed("e1", 16.0, 12.0), picture(), bx("b1", fixed, vec![]), embed("e2", 7.0, 9.0)];
        for root_style in [plain(), sized(800.0, 600.0)] {
            let root = bx("root", BoxStyle { direction: direction.clone(), ..root_style }, siblings.clone());
            let tree = bind(&mut MemState::new(), &surface_of(root)).unwrap();
            let laid = match layout(&tree, &pixels(800.0, 600.0, 1.0), &mut Image(size)) {
                Ok(laid) => laid,
                // Never a silent shift: the layout is refused outright.
                Err(LayoutError::OutOfRange(d)) => {
                    assert_eq!(d.code, Code::LayoutOutOfRange);
                    continue;
                }
                Err(other) => panic!("{other:?}"),
            };
            assert!(laid.diagnostics.is_empty(), "{size:?}");
            for (id, w, h) in [("e1", 16.0, 12.0), ("b1", 30.0, 20.0), ("e2", 7.0, 9.0)] {
                let r = rect(&laid, id);
                assert_eq!((r.2, r.3), (w, h), "{id} with an image measuring {size:?}, {direction:?}");
            }
            let pic = rect(&laid, "pic");
            assert!(pic.2 <= 2_097_152.0 && pic.3 <= 2_097_152.0, "{size:?} {pic:?}");
        }
    }
}

#[test]
fn random_styles_never_panic() {
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let values = [0.0, 1.0, 7.5, 100.0, 4096.0, 1e6, 1e7, 1e7 + 1.0, 1e30, 3e38, -1.0, -3e38, f64::NAN, f64::INFINITY];
    for round in 0..300 {
        let mut pick = || values[(next() % values.len() as u64) as usize];
        let mut dims = Vec::new();
        for n in 0..40u64 {
            dims.push(match n % 5 {
                0 => Dimension::Px(Scalar { value: pick() }),
                1 => Dimension::Percent(Scalar { value: pick() }),
                2 => Dimension::Fr(Scalar { value: pick() }),
                3 => Dimension::Auto,
                _ => Dimension::Content,
            });
        }
        let mut cursor = 0;
        let mut dim = || {
            cursor += 7;
            dims[cursor % dims.len()].clone()
        };
        let mut styles = Vec::new();
        for n in 0..5u64 {
            let mut s = plain();
            s.display = [Display::Flex, Display::Grid, Display::Block][(n % 3) as usize].clone();
            s.direction = [Direction::Row, Direction::Column][(n % 2) as usize].clone();
            s.size = size2(dim(), dim());
            s.min_size = size2(dim(), dim());
            s.max_size = size2(dim(), dim());
            s.margin = edges(dim());
            s.padding = edges(dim());
            s.gap = size2(dim(), dim());
            s.basis = dim();
            s.grow = pick();
            s.shrink = pick();
            s.grid_columns = vec![dim(), dim()];
            s.overflow = [Overflow::Visible, Overflow::Clip, Overflow::Scroll][(n % 3) as usize].clone();
            styles.push(s);
        }
        let leaf = |id: &str, s: &BoxStyle| bx(id, s.clone(), vec![embed(&format!("{id}-e"), 3.0, 3.0), text(&format!("{id}-t"), "ab cd")]);
        let root = bx("root", styles[0].clone(), vec![
            leaf("a", &styles[1]),
            bx("m", styles[2].clone(), vec![leaf("b", &styles[3]), leaf("c", &styles[4])]),
        ]);
        let scale = [1.0, 1.5, 2.0][round % 3];
        let tree = bind(&mut MemState::new(), &surface_of(root)).unwrap();
        let Ok(laid) = layout(&tree, &pixels(800.0, 600.0, scale), &mut FixedMeasure::pixels(&[])) else { continue };
        assert!(laid.nodes.iter().all(|n| [n.rect.x, n.rect.y, n.rect.w, n.rect.h].iter().all(|v| v.is_finite())));
    }
}

#[test]
fn bad_frames_are_refused() {
    let tree = bind(&mut MemState::new(), &surface_of(bx("root", plain(), vec![]))).unwrap();
    let run = |frame: LayoutFrame| layout(&tree, &frame, &mut FixedMeasure::pixels(&[])).map(|laid| laid.nodes.len());
    for scale in [f32::NAN, f32::INFINITY, 0.0, -1.0, 2048.0] {
        assert_eq!(run(pixels(800.0, 600.0, scale)), Err(LayoutError::Frame(FrameError::Scale)), "scale {scale}");
    }
    for viewport in [(f32::NAN, 600.0), (800.0, 0.0), (-5.0, 600.0), (800.0, f32::INFINITY), (1e7, 600.0)] {
        let frame = pixels(viewport.0, viewport.1, 2.0);
        assert_eq!(run(frame), Err(LayoutError::Frame(FrameError::Viewport)), "viewport {viewport:?}");
    }
    assert_eq!(run(pixels(800.0, 600.0, 1.0)), Ok(1));
    // Cells ignore the scale; their viewport is still checked.
    assert_eq!(run(LayoutFrame { viewport: (10.0, 5.0), scale: f32::NAN, metrics: Metrics::Cells }), Ok(1));
    assert_eq!(run(LayoutFrame { viewport: (0.0, 5.0), scale: 1.0, metrics: Metrics::Cells }), Err(LayoutError::Frame(FrameError::Viewport)));
}

#[test]
fn large_siblings_on_one_axis_are_exact_or_refused() {
    let mut refused = 0;
    let mut exact = 0;
    for direction in [Direction::Row, Direction::Column] {
        for (count, side) in [(2usize, 1_000_000.0f64), (4, 2_097_152.0), (8, 2_097_152.0), (3, 600_000.0), (16, 2_097_152.0)] {
            let mut kids: Vec<Node> = (0..count).map(|n| {
                let (w, h) = if matches!(direction, Direction::Row) { (side, 10.0) } else { (10.0, side) };
                embed(&format!("big{n}"), w, h)
            }).collect();
            kids.push(bx("fixed", BoxStyle { shrink: 0.0, ..sized(30.0, 20.0) }, vec![]));
            for root_style in [plain(), sized(800.0, 600.0)] {
                let root = bx("root", BoxStyle { direction: direction.clone(), ..root_style }, kids.clone());
                let tree = bind(&mut MemState::new(), &surface_of(root)).unwrap();
                match layout(&tree, &pixels(800.0, 600.0, 1.0), &mut FixedMeasure::pixels(&[])) {
                    Ok(laid) => {
                        exact += 1;
                        for (id, w, h) in [("fixed", 30.0, 20.0)] {
                            let r = rect(&laid, id);
                            assert_eq!((r.2, r.3), (w, h), "{id}, {count} siblings of {side}, {direction:?}");
                        }
                    }
                    Err(LayoutError::OutOfRange(d)) => {
                        refused += 1;
                        assert_eq!(d.code, Code::LayoutOutOfRange);
                        assert!(d.node.is_some());
                    }
                    Err(other) => panic!("{other:?}"),
                }
            }
        }
    }
    assert!(exact > 0 && refused > 0, "exact {exact}, refused {refused}");
}

#[test]
fn each_edge_of_the_precision_bound_refuses() {
    let refused = |root: Node| {
        let tree = bind(&mut MemState::new(), &surface_of(root)).unwrap();
        matches!(layout(&tree, &pixels(800.0, 600.0, 1.0), &mut FixedMeasure::pixels(&[])), Err(LayoutError::OutOfRange(_)))
    };
    let column = BoxStyle { direction: Direction::Column, ..plain() };
    // The bottom edge alone is past the bound: the top is not.
    assert!(refused(bx("root", column.clone(), vec![embed("a", 10.0, 16.0), embed("b", 10.0, 2_097_152.0)])));
    // The right edge alone.
    assert!(refused(bx("root", plain(), vec![embed("a", 16.0, 10.0), embed("b", 2_097_152.0, 10.0)])));
    // A position past the bound on the negative side.
    let pull = BoxStyle { margin: Edges { left: px(-2_097_152.0), ..edges(px(0.0)) }, ..plain() };
    assert!(refused(bx("root", plain(), vec![bx("outer", pull.clone(), vec![bx("inner", pull, vec![embed("e", 1.0, 1.0)])])])));
    // Whole layouts at the bound are fine.
    assert!(!refused(bx("root", column, vec![embed("a", 10.0, 2_097_152.0)])));
}
