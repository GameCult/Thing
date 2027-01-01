//! Layout: Taffy over a bound tree, device-pixel geometry, the style map and the Repeat splice.
//! `THING_BLESS=1` rewrites the `layout-*` goldens through `golden::check`.

use std::path::PathBuf;

use taffy::style_helpers::{auto, length};
use taffy::{AlignContent, AlignItems, AvailableSpace, FlexDirection, Style, TaffyTree};
use thing_contract::*;
use thing_core::bind::{Binder, BoundTree};
use thing_core::diagnostic::Code;
use thing_core::layout::{Constraint, FrameError, LaidNode, LayoutError, LaidTree, LayoutFrame, Leaf, Measure, TextLayout, TextRequest, layout};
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
    LayoutFrame { viewport: (w, h), scale }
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
    Ok(binder.into_tree(&document.record_key()).expect("bound"))
}

/// Each Overlay of the document with its anchor, as the golden names it.
fn overlay_anchors(node: &Node, out: &mut std::collections::HashMap<String, String>) {
    match node {
        Node::Box(b) => b.children.iter().for_each(|c| overlay_anchors(c, out)),
        Node::Button(b) => b.content.iter().for_each(|c| overlay_anchors(c, out)),
        Node::Overlay(o) => {
            let anchor = match &o.anchor {
                Anchor::Viewport => "viewport".to_string(),
                Anchor::Node(a) => a.node.as_str().to_string(),
            };
            out.insert(o.common.id.as_str().to_string(), anchor);
            o.children.iter().for_each(|c| overlay_anchors(c, out));
        }
        _ => {}
    }
}

fn render(laid: &LaidTree, anchors: &std::collections::HashMap<String, String>) -> String {
    let mut out = String::new();
    for LaidNode { id, rect, content, max_scroll, clip, .. } in &laid.nodes {
        if let Some(anchor) = anchors.get(id.as_str()) {
            out += &format!("overlay {} anchor {anchor}\n", id.as_str());
        }
        out += &format!("{}\t{}\t{}\t{}\t{}", id.as_str(), rect.x, rect.y, rect.w, rect.h);
        if clip.is_some() {
            out += "\tclip";
        }
        if let Some((w, h)) = content {
            out += &format!("\tcontent {w}x{h}");
        }
        if let Some((x, y)) = max_scroll {
            out += &format!("\tmax_scroll {x}x{y}");
        }
        out += "\n";
    }
    out
}

/// Every surface of a fixture, resolved, bound under the fixture's state script and laid out.
fn laid_fixture(fixture: Fixture, frame: &LayoutFrame) -> Vec<(String, Result<LaidTree, Code>)> {
    stacker::grow(16 * 1024 * 1024, || {
        let set = fixture.load();
        let mut state = MemState::from_fixture(fixture);
        state::script(fixture, &mut state);
        set.surfaces
            .iter()
            .map(|document| {
                let laid = bind(&mut state, document).map(|tree| {
                    let mut measure = FixedMeasure::pixels();
                    layout(&tree, frame, &mut measure).unwrap()
                });
                (document.record_key(), laid)
            })
            .collect()
    })
}

fn fixture_text(fixture: Fixture, frame: &LayoutFrame) -> String {
    stacker::grow(16 * 1024 * 1024, || {
        let mut out = String::new();
        let set = fixture.load();
        for (key, laid) in laid_fixture(fixture, frame) {
            match laid {
                Ok(laid) => {
                    out += &format!("surface {key} viewport {}x{} scale {} pixels\n", frame.viewport.0, frame.viewport.1, frame.scale);
                    let mut anchors = std::collections::HashMap::new();
                    for document in set.surfaces.iter().filter(|d| d.record_key() == key) {
                        overlay_anchors(&document.root, &mut anchors);
                    }
                    out += &render(&laid, &anchors);
                }
                Err(code) => out += &format!("surface {key} refused {code:?}\n"),
            }
        }
        out
    })
}

fn stem(fixture: Fixture) -> String {
    fixture.file_name().trim_end_matches(".surface.cc").to_string()
}

fn check(fixture: Fixture, suffix: &str, frame: &LayoutFrame) -> String {
    let text = fixture_text(fixture, frame);
    golden::check(&golden_dir(), &format!("layout-{}{suffix}.txt", stem(fixture)), text.as_bytes());
    text
}



#[test]
fn goldens() {
    for fixture in Fixture::ALL {
        check(fixture, "", &pixels(800.0, 600.0, 1.0));
    }
    check(Fixture::F01SwarmDashboard, "-scale2", &pixels(800.0, 600.0, 2.0));
    check(Fixture::F01SwarmDashboard, "-scale1.5", &pixels(800.0, 600.0, 1.5));
    check(Fixture::F08EmbedViewport, "-scale1.5", &pixels(800.0, 600.0, 1.5));
    check(Fixture::F12TextEdge, "-scale1.5", &pixels(800.0, 600.0, 1.5));
    check(Fixture::F05ModalOverlay, "-scale1.5", &pixels(800.0, 600.0, 1.5));
    check(Fixture::F06ScrollList, "-scale1.5", &pixels(800.0, 600.0, 1.5));
}

#[test]
fn determinism() {
    for fixture in Fixture::ALL {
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

fn fr(value: f64) -> DimensionVal {
    DimensionVal::Fr(DimensionValFr { value: val_f64(value) })
}

fn all<T: Copy>(v: f32) -> taffy::Rect<T>
where
    T: taffy::style_helpers::FromLength,
{
    taffy::Rect { left: length(v), right: length(v), top: length(v), bottom: length(v) }
}

fn bx(id: &str, style: BoxStyle, children: Vec<Node>) -> Node {
    Node::Box(BoxNode { common: common(id), style, paint: plain_paint(), role: Role::Group, children, on_pointer: None, on_wheel: None, tooltip_node: None })
}

fn bx_paint(id: &str, style: BoxStyle, paint: Paint, children: Vec<Node>) -> Node {
    Node::Box(BoxNode { common: common(id), style, paint, role: Role::Group, children, on_pointer: None, on_wheel: None, tooltip_node: None })
}

fn embed(id: &str, w: f64, h: f64) -> Node {
    Node::Embed(EmbedNode { common: common(id), slot_kind: "k".into(), slot_id: id.into(), width: non_neg(w), height: non_neg(h) })
}

fn sized(w: f64, h: f64) -> BoxStyle {
    BoxStyle { size: size2(px(w), px(h)), ..plain() }
}

fn surface_of(root: Node) -> SurfaceDocument {
    SurfaceDocument {
        provider_id: "provider.layout".into(),
        label: seg("inline"),
        version: ver(1),
        title: "inline".into(),
        root,
        // Declared so an overlay can name it as its dismiss.
        commands: vec![CommandDecl { id: "dismiss".into(), payload_schema: "gamecult.thing3.test.dismiss.v1".into(), captures: vec![], confirm: None }],
        shortcuts: vec![],
        styles: None,
    }
}

fn lay_with(state: &mut MemState, root: Node, frame: &LayoutFrame) -> LaidTree {
    let tree = bind(state, &surface_of(root)).expect("resolves");
    layout(&tree, frame, &mut FixedMeasure::pixels()).unwrap()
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
    let mut b = BoxStyle { grow: non_neg(1.0), direction: Direction::Column, ..plain() };
    b.padding = edges(px(3.0));
    let mut c = sized(30.0, 30.0);
    c.position = Position::Absolute;
    c.inset = InsetVal { top: Some(px(20.0)), right: None, bottom: None, left: Some(px(10.0)) };
    let paint = Paint {
        background: None,
        border: Some(Border { fill: solid(ColorVal::Rgba(rgba_u8(0, 0, 0, 255))), width: val_f64(2.0) }),
        radii: radii(0.0),
        shadow: None,
    };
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

    let fr_res = probe(&|s| s.size.width = fr(1.0));
    one(&fr_res, "size");
    assert_eq!(fr_res.nodes, initial(&|s| s.size.width = DimensionVal::Auto));
    let content = probe(&|s| s.min_size.width = DimensionVal::Content);
    one(&content, "min_size");
    let padding = probe(&|s| s.padding.top = DimensionVal::Auto);
    one(&padding, "padding");
    assert_eq!(padding.nodes, initial(&|s| s.padding.top = px(0.0)));
    one(&probe(&|s| s.gap.width = px(-1.0)), "gap");
    assert!(FiniteF64::try_new(f64::NAN).is_err());
    assert!(NonNegF64::try_new(-1.0).is_err());
    // A slot is named once however many of its parts are wrong.
    one(&probe(&|s| s.gap = size2(px(-1.0), px(-2.0))), "gap");
    one(&probe(&|s| s.grow = non_neg(5e6)), "grow");
    let wide = probe(&|s| s.size.width = px(1e40));
    one(&wide, "size");
    assert_eq!(wide.nodes, initial(&|s| s.size.width = DimensionVal::Auto));
    one(&probe(&|s| s.basis = fr(1.0)), "basis");
    one(&probe(&|s| s.grid_columns = vec![DimensionVal::Content, px(-1.0)]), "grid_columns");
    one(&probe(&|s| s.grid_auto_rows = px(-1.0)), "grid_auto_rows");
    for bad in [px(0.0), px(-0.0), px(-1.0), px(0.0001), px(0.5), pct(50.0), fr(1.0), DimensionVal::Content] {
        one(&probe(&|s| {
            s.display = Display::Grid;
            s.grid_auto_fill_min = bad.clone();
        }), "grid_auto_fill_min");
        // Validation fires even when display != Grid or grid_columns is non-empty.
        one(&probe(&|s| {
            s.display = Display::Flex;
            s.grid_auto_fill_min = bad.clone();
        }), "grid_auto_fill_min");
    }
    let min_valid = probe(&|s| {
        s.display = Display::Grid;
        s.grid_auto_fill_min = px(1.0);
    });
    assert!(min_valid.diagnostics.is_empty(), "Px(1.0) should be valid, got {:?}", min_valid.diagnostics);
    one(&probe(&|s| s.grid_column_span = count(65)), "grid_column_span");
    one(&probe(&|s| s.grid_row_span = count(65)), "grid_row_span");
    let border = {
        let paint = Paint {
            background: None,
            border: Some(Border { fill: solid(ColorVal::Rgba(rgba_u8(0, 0, 0, 0))), width: val_f64(-1.0) }),
            radii: radii(0.0),
            shadow: None,
        };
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
    child.size.height = pct(50.0);
    let laid = lay(bx("root", plain(), vec![bx("child", child, vec![embed("e", 10.0, 20.0)])]), 400.0, 300.0);
    assert_eq!(rect(&laid, "child").3, 20.0);

    // min wins over max.
    let mut clamped = sized(100.0, 10.0);
    clamped.min_size.width = px(80.0);
    clamped.max_size.width = px(50.0);
    assert_eq!(rect(&lay(bx("root", plain(), vec![bx("c", clamped, vec![])]), 400.0, 300.0), "c").2, 80.0);

    // Content shrink-wraps a text leaf inside a column that stretches the rest.
    let column = BoxStyle { direction: Direction::Column, ..plain() };
    let wrapped = BoxStyle { size: size2(DimensionVal::Content, DimensionVal::Auto), ..plain() };
    let laid = lay(
        bx("root", column, vec![bx("wrap", wrapped, vec![text("t", "hello")]), bx("stretch", plain(), vec![])]),
        200.0,
        300.0,
    );
    assert_eq!(rect(&laid, "wrap").2, 40.0);
    assert_eq!(rect(&laid, "stretch").2, 200.0);

    // Fr, Px and Content tracks with auto placement.
    let mut grid = BoxStyle { display: Display::Grid, size: size2(px(400.0), DimensionVal::Auto), ..plain() };
    grid.grid_columns = vec![px(100.0), fr(1.0), DimensionVal::Content];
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
    assert_eq!((node("scroll").clip.is_some(), node("scroll").content), (true, Some((200.0, 300.0))));
    assert_eq!((node("clip").clip.is_some(), node("clip").content), (true, None));
    assert_eq!((node("root").clip.is_some(), node("root").content), (false, None));
}

#[test]
fn item_alignment_and_content_arms() {
    // align_items Auto is CSS normal: items stretch across the cross axis.
    let column = BoxStyle { direction: Direction::Column, align_items: ItemAlign::Auto, size: size2(px(200.0), DimensionVal::Auto), ..plain() };
    let laid = lay(bx("root", column, vec![bx("stretched", plain(), vec![embed("e", 10.0, 10.0)])]), 800.0, 600.0);
    assert_eq!(rect(&laid, "stretched").2, 200.0);

    // basis Content ignores the declared width: the item takes its content.
    let basis = BoxStyle { basis: DimensionVal::Content, ..sized(100.0, 10.0) };
    let laid = lay(bx("root", plain(), vec![bx("b", basis, vec![embed("e", 30.0, 10.0)])]), 800.0, 600.0);
    assert_eq!(rect(&laid, "b").2, 30.0);

    // A Content track is as wide as its widest item and does not stretch; an Auto track does.
    let mut grid = BoxStyle { display: Display::Grid, size: size2(px(400.0), DimensionVal::Auto), justify_content: ContentAlign::Stretch, ..plain() };
    grid.grid_columns = vec![DimensionVal::Content, DimensionVal::Auto];
    let laid = lay(bx("root", grid, vec![embed("c1", 50.0, 10.0), embed("c2", 10.0, 10.0)]), 800.0, 600.0);
    assert_eq!(rect(&laid, "c2").0, 50.0);

    // A Fr track holds at least its content.
    let mut grid = BoxStyle { display: Display::Grid, size: size2(px(100.0), DimensionVal::Auto), ..plain() };
    grid.grid_columns = vec![fr(1.0), fr(1.0)];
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
    let mut state = MemState::new();
    for key in ["mind-1", "mind-2"] {
        state.put_state("provider.swarm", key, &Swarm { id: "same".into(), name: key.into(), load: 0.0 });
    }
    let repeat = |id: &str| {
        Node::Repeat(RepeatNode {
            common: common(id),
            collection: CollectionSource::Records(RecordsSource {
                provider: Some("provider.swarm".into()),
                schema: "gamecult.thing3.test.swarm.v1".into(),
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
    let mut state = MemState::new();
    state.put_state("provider.swarm", "summary", &Swarm { id: "summary".into(), name: "Swarm".into(), load: 0.4 });
    let visible_by = |schema: &str, key: &str, member: &str| ValBool::Bind(Bind {
        source: StateSource::Record(StateRef { provider: Some("provider.swarm".into()), schema: schema.into(), key: key.into() }),
        member: path(&[member]),
        format: None,
        transform: None,
    });
    let hidden = |id: &str, visible: ValBool, children: Vec<Node>| {
        let mut node = bx(id, sized(10.0, 10.0), children);
        if let Node::Box(b) = &mut node {
            b.common.visible = visible;
        }
        node
    };
    let root = bx("root", plain(), vec![
        hidden("gone", lit_bool(false), vec![embed("gone-child", 5.0, 5.0)]),
        // The record does not exist: Absent.
        hidden("absent", visible_by("gamecult.thing3.test.swarm.v1", "missing", "Name"), vec![]),
        // A text member read as a bool: Error.
        hidden("error", visible_by("gamecult.thing3.test.swarm.v1", "summary", "Name"), vec![]),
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
        fn text(&mut self, _: &TextRequest, _: f32) -> TextLayout {
            TextLayout::default()
        }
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
        tooltip_node: None,
    });
    let root = bx("root", BoxStyle { direction: Direction::Column, size: size2(px(200.0), DimensionVal::Auto), ..plain() }, vec![image]);
    let tree = bind(&mut MemState::new(), &surface_of(root)).unwrap();
    let laid = layout(&tree, &pixels(800.0, 600.0, 1.0), &mut Fixed).unwrap();
    // Stretched across the column, the image keeps its two-to-one shape.
    assert_eq!(rect(&laid, "pic"), (0.0, 0.0, 200.0, 100.0));
    // With no extent known, an Image is 0x0.
    let none = layout(&tree, &pixels(800.0, 600.0, 1.0), &mut FixedMeasure::pixels()).unwrap();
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
    let auto_track = || vec![DimensionVal::Auto];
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
        fn text(&mut self, _: &TextRequest, _: f32) -> TextLayout {
            TextLayout::default()
        }
        fn measure(&mut self, leaf: &Leaf, _: Constraint) -> (f32, f32) {
            match leaf {
                Leaf::Image { .. } => self.0,
                _ => (8.0, 16.0),
            }
        }
    }
    let picture = || Node::Image(ImageNode { common: common("pic"), catalog: "c".into(), asset: "a".into(), fit: ImageFit::Contain, alt: lit_text("alt"), tooltip_node: None });
    let root = || bx("root", BoxStyle { direction: Direction::Column, size: size2(px(200.0), DimensionVal::Auto), ..plain() }, vec![picture(), text("sibling", "hi")]);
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
            .spawn(|| layout(tree, &pixels(800.0, 600.0, 1.0), &mut FixedMeasure::pixels()).unwrap())
            .join()
            .expect("layout stays inside a default thread stack")
    })
}

#[test]
fn depth() {
    // f11 is 84 Box levels, as deep as CultCache decodes.
    // Build/drop the Thing 3 AST on a roomy stack; only layout is held to the default thread stack.
    stacker::grow(16 * 1024 * 1024, || {
        let mut state = MemState::from_fixture(Fixture::F11Deep);
        let document = Fixture::F11Deep.load().surfaces.remove(0);
        let tree = bind(&mut state, &document).unwrap();
        assert!(run_default_thread(&tree).nodes.len() > 20);
    });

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
        fn text(&mut self, _: &TextRequest, _: f32) -> TextLayout {
            TextLayout::default()
        }
        fn measure(&mut self, _: &Leaf, _: Constraint) -> (f32, f32) {
            let left = stacker::remaining_stack().unwrap_or(0);
            self.0 = Some(self.0.map_or(left, |low| low.min(left)));
            (8.0, 16.0)
        }
    }
    stacker::grow(16 * 1024 * 1024, || {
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
    });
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
        boxed_with(&|s| s.size.width = pct(3e38)),
        boxed_with(&|s| s.grow = non_neg(3e38)),
        boxed_with(&|s| s.gap = size2(huge(1e7 + 1.0), huge(0.0))),
        boxed_with(&|s| s.grid_columns = vec![fr(3e38)]),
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
        fn text(&mut self, _: &TextRequest, _: f32) -> TextLayout {
            TextLayout::default()
        }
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
        fn text(&mut self, _: &TextRequest, _: f32) -> TextLayout {
            TextLayout::default()
        }
        fn measure(&mut self, leaf: &Leaf, _: Constraint) -> (f32, f32) {
            match leaf {
                Leaf::Image { .. } => self.0,
                _ => (8.0, 16.0),
            }
        }
    }
    let picture = || Node::Image(ImageNode { common: common("pic"), catalog: "c".into(), asset: "a".into(), fit: ImageFit::Fill, alt: lit_text("alt"), tooltip_node: None });
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    // Lengths are log-uniform over the allowed range, [1/8, 2^21], edges included.
    let length = |next: &mut dyn FnMut() -> u64| {
        let unit = (next() % 10_001) as f32 / 10_000.0;
        (0.125f32 * (2_097_152.0f32 / 0.125).powf(unit)).clamp(0.125, 2_097_152.0)
    };
    for round in 0..400 {
        let size = if round % 7 == 0 { (length(&mut next), length(&mut next)) } else { (length(&mut next).min(4096.0), length(&mut next).min(4096.0)) };
        let direction = if round % 2 == 0 { Direction::Column } else { Direction::Row };
        let fixed = BoxStyle { shrink: non_neg(0.0), ..sized(30.0, 20.0) };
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
    let values = [0.0, 1.0, 7.5, 100.0, 4096.0, 1e6, 1e7, 1e7 + 1.0, 1e30, 3e38, -1.0, -3e38];
    for round in 0..300 {
        let mut pick = || values[(next() % values.len() as u64) as usize];
        let mut dims = Vec::new();
        for n in 0..40u64 {
            dims.push(match n % 5 {
                0 => px(pick()),
                1 => pct(pick()),
                2 => fr(pick()),
                3 => DimensionVal::Auto,
                _ => DimensionVal::Content,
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
            s.grow = non_neg(pick().abs());
            s.shrink = non_neg(pick().abs());
            s.grid_columns = vec![dim(), dim()];
            s.overflow = [Overflow::Visible, Overflow::Clip, Overflow::Scroll][(n % 3) as usize].clone();
            styles.push(s);
        }
        let leaf = |id: &str, s: &BoxStyle| bx(id, s.clone(), vec![embed(&format!("{id}-e"), 3.0, 3.0), text(&format!("{id}-t"), "ab cd")]);
        let root = bx("root", styles[0].clone(), vec![
            leaf("a", &styles[1]),
            bx("m", styles[2].clone(), vec![leaf("b", &styles[3]), leaf("c", &styles[4])]),
            overlay("oa", at("a"), vec![leaf("o", &styles[2])]),
            overlay("ov", Anchor::Viewport, vec![leaf("p", &styles[4]), overlay("on", at("o"), vec![leaf("q", &styles[1])])]),
        ]);
        let scale = [1.0, 1.5, 2.0][round % 3];
        let tree = bind(&mut MemState::new(), &surface_of(root)).unwrap();
        let Ok(laid) = layout(&tree, &pixels(800.0, 600.0, scale), &mut FixedMeasure::pixels()) else { continue };
        assert!(laid.nodes.iter().all(|n| [n.rect.x, n.rect.y, n.rect.w, n.rect.h].iter().chain(n.max_scroll.iter().flat_map(|m| [&m.0, &m.1])).all(|v| v.is_finite())));
    }
}

#[test]
fn bad_frames_are_refused() {
    let tree = bind(&mut MemState::new(), &surface_of(bx("root", plain(), vec![]))).unwrap();
    let run = |frame: LayoutFrame| layout(&tree, &frame, &mut FixedMeasure::pixels()).map(|laid| laid.nodes.len());
    for scale in [f32::NAN, f32::INFINITY, 0.0, -1.0, 2048.0] {
        assert_eq!(run(pixels(800.0, 600.0, scale)), Err(LayoutError::Frame(FrameError::Scale)), "scale {scale}");
    }
    for viewport in [(f32::NAN, 600.0), (800.0, 0.0), (-5.0, 600.0), (800.0, f32::INFINITY), (1e7, 600.0)] {
        let frame = pixels(viewport.0, viewport.1, 2.0);
        assert_eq!(run(frame), Err(LayoutError::Frame(FrameError::Viewport)), "viewport {viewport:?}");
    }
    assert_eq!(run(pixels(800.0, 600.0, 1.0)), Ok(1));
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
            kids.push(bx("fixed", BoxStyle { shrink: non_neg(0.0), ..sized(30.0, 20.0) }, vec![]));
            for root_style in [plain(), sized(800.0, 600.0)] {
                let root = bx("root", BoxStyle { direction: direction.clone(), ..root_style }, kids.clone());
                let tree = bind(&mut MemState::new(), &surface_of(root)).unwrap();
                match layout(&tree, &pixels(800.0, 600.0, 1.0), &mut FixedMeasure::pixels()) {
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
        matches!(layout(&tree, &pixels(800.0, 600.0, 1.0), &mut FixedMeasure::pixels()), Err(LayoutError::OutOfRange(_)))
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

// ---- overlays and scroll -----------------------------------------------------------------

fn overlay(id: &str, anchor: Anchor, children: Vec<Node>) -> Node {
    Node::Overlay(OverlayNode { common: common(id), anchor, modal: false, dismiss: command("dismiss"), children })
}

fn at(node: &str) -> Anchor {
    Anchor::Node(AnchorNode { node: nid(node) })
}

fn hide(mut node: Node) -> Node {
    if let Node::Box(b) = &mut node {
        b.common.visible = lit_bool(false);
    }
    node
}

fn code_count(laid: &LaidTree, code: Code) -> usize {
    laid.diagnostics.iter().filter(|d| d.code == code).count()
}

#[test]
fn anchor() {
    let target = BoxStyle { margin: Edges { left: px(30.0), top: px(20.0), ..edges(px(0.0)) }, ..sized(100.0, 50.0) };
    let tree = |anchor: Anchor, hidden: bool| {
        let target = bx("target", target.clone(), vec![]);
        bx("root", plain(), vec![
            if hidden { hide(target) } else { target },
            overlay("pop", anchor, vec![bx("pop-box", sized(20.0, 10.0), vec![])]),
        ])
    };
    // A node anchor: the overlay is the target's border box and its child sits at the target origin.
    let laid = lay(tree(at("target"), false), 400.0, 300.0);
    assert_eq!(rect(&laid, "target"), (30.0, 20.0, 100.0, 50.0));
    assert_eq!(rect(&laid, "pop"), (30.0, 20.0, 100.0, 50.0));
    assert_eq!(rect(&laid, "pop-box"), (30.0, 20.0, 20.0, 10.0));
    assert!(laid.diagnostics.is_empty());
    // Scale 1.5: the anchor rect is in device px and so is the placement.
    let scaled = lay_with(&mut MemState::new(), tree(at("target"), false), &pixels(400.0, 300.0, 1.5));
    assert_eq!(rect(&scaled, "pop"), rect(&scaled, "target"));
    assert_eq!(rect(&scaled, "pop-box"), (45.0, 30.0, 30.0, 15.0));
    // The viewport anchor.
    let laid = lay(tree(Anchor::Viewport, false), 400.0, 300.0);
    assert_eq!(rect(&laid, "pop"), (0.0, 0.0, 400.0, 300.0));
    assert_eq!(rect(&laid, "pop-box"), (0.0, 0.0, 20.0, 10.0));
    // A hidden anchor and an absent one: the viewport, and one diagnostic each.
    for (anchor, hidden) in [(at("target"), true), (at("nowhere"), false)] {
        let laid = lay(tree(anchor, hidden), 400.0, 300.0);
        assert_eq!(rect(&laid, "pop"), (0.0, 0.0, 400.0, 300.0));
        assert_eq!(code_count(&laid, Code::OverlayAnchorMissing), 1);
        let d = &laid.diagnostics[0];
        assert_eq!((d.node.as_ref().map(|n| n.as_str()), d.detail.as_str()), (Some("pop"), if hidden { "target" } else { "nowhere" }));
        assert!(!d.code.refuses_document());
    }
    // A hidden overlay is not laid at all.
    let mut gone = overlay("pop", Anchor::Viewport, vec![]);
    if let Node::Overlay(o) = &mut gone {
        o.common.visible = lit_bool(false);
    }
    assert_eq!(ids(&lay(bx("root", plain(), vec![gone]), 400.0, 300.0)), ["root"]);
}

#[test]
fn nested_overlays_resolve_their_anchors_in_document_order() {
    let root = bx("root", plain(), vec![
        bx("target", sized(100.0, 50.0), vec![]),
        overlay("outer", at("target"), vec![
            bx("pad", BoxStyle { margin: Edges { left: px(7.0), top: px(9.0), ..edges(px(0.0)) }, ..sized(40.0, 20.0) }, vec![]),
            overlay("inner", at("pad"), vec![bx("deep", sized(5.0, 5.0), vec![])]),
            overlay("inner2", at("pad"), vec![bx("deep2", sized(5.0, 5.0), vec![])]),
        ]),
        overlay("sibling", Anchor::Viewport, vec![]),
    ]);
    let laid = lay(root, 400.0, 300.0);
    // Each overlay is followed by the overlays inside it, then the next sibling.
    assert_eq!(ids(&laid), ["root", "target", "outer", "pad", "inner", "deep", "inner2", "deep2", "sibling"]);
    // The overlay root is a row flex container at the anchor origin: its child starts at its margin.
    assert_eq!(rect(&laid, "pad"), (7.0, 9.0, 40.0, 20.0));
    assert_eq!(rect(&laid, "inner"), (7.0, 9.0, 40.0, 20.0));
    assert_eq!(rect(&laid, "deep"), (7.0, 9.0, 5.0, 5.0));
    assert!(laid.diagnostics.is_empty());
    // An anchor in a later overlay is not resolved yet: the viewport and a diagnostic.
    let root = bx("root", plain(), vec![
        overlay("first", at("late"), vec![]),
        overlay("second", Anchor::Viewport, vec![bx("late", sized(5.0, 5.0), vec![])]),
    ]);
    assert_eq!(code_count(&lay(root, 400.0, 300.0), Code::OverlayAnchorMissing), 1);
}

#[test]
fn overlays_paint_after_the_main_tree() {
    let root = bx("root", plain(), vec![
        overlay("o1", Anchor::Viewport, vec![bx("o1-child", sized(5.0, 5.0), vec![])]),
        bx("after", sized(10.0, 10.0), vec![bx("after-child", sized(1.0, 1.0), vec![])]),
        overlay("o2", Anchor::Viewport, vec![]),
        bx("last", sized(10.0, 10.0), vec![]),
    ]);
    assert_eq!(ids(&lay(root, 400.0, 300.0)), ["root", "after", "after-child", "last", "o1", "o1-child", "o2"]);
}

#[test]
fn a_node_anchor_places_through_the_same_rect_as_the_viewport() {
    // An anchor that fills the viewport places the overlay exactly as the viewport anchor does.
    let page = |anchor: Anchor| {
        bx("root", BoxStyle { direction: Direction::Column, ..plain() }, vec![
            bx("full", sized(400.0, 300.0), vec![]),
            overlay("pop", anchor, vec![bx("c", sized(20.0, 10.0), vec![])]),
        ])
    };
    let by_node = lay(page(at("full")), 400.0, 300.0);
    let by_viewport = lay(page(Anchor::Viewport), 400.0, 300.0);
    let tail = |laid: &LaidTree| laid.nodes[2..].to_vec();
    assert_eq!(tail(&by_node), tail(&by_viewport));
}

fn scroll_box(id: &str, w: f64, h: f64, children: Vec<Node>) -> Node {
    bx(id, BoxStyle { overflow: Overflow::Scroll, direction: Direction::Column, ..sized(w, h) }, children)
}

fn scroll_of(laid: &LaidTree, id: &str) -> Option<(f32, f32)> {
    laid.nodes.iter().find(|n| n.id.as_str() == id).unwrap_or_else(|| panic!("no node {id}")).max_scroll
}

#[test]
fn scroll() {
    let rows = |n: usize| -> Vec<Node> {
        (0..n).map(|i| bx(&format!("row{i}"), BoxStyle { shrink: non_neg(0.0), ..sized(60.0, 25.0) }, vec![])).collect()
    };
    let laid = lay(bx("root", plain(), vec![scroll_box("list", 100.0, 100.0, rows(10))]), 400.0, 300.0);
    // 10 rows of 25 in a 100 box: 250 of content, 150 to scroll; the width fits.
    let list = laid.nodes.iter().find(|n| n.id.as_str() == "list").unwrap();
    assert_eq!(list.content, Some((100.0, 250.0)));
    assert_eq!(list.max_scroll, Some((0.0, 150.0)));
    // A node that is not a scroll box has neither.
    for id in ["root", "row0"] {
        assert_eq!(scroll_of(&laid, id), None, "{id}");
    }
    // Content smaller than the box scrolls nowhere.
    let laid = lay(bx("root", plain(), vec![scroll_box("list", 100.0, 100.0, rows(2))]), 400.0, 300.0);
    assert_eq!(scroll_of(&laid, "list"), Some((0.0, 0.0)));
    // Overflow on the cross axis: a wide row.
    let wide = bx("wide", BoxStyle { shrink: non_neg(0.0), ..sized(160.0, 10.0) }, vec![]);
    let laid = lay(bx("root", plain(), vec![scroll_box("list", 100.0, 100.0, vec![wide])]), 400.0, 300.0);
    assert_eq!(scroll_of(&laid, "list"), Some((60.0, 0.0)));
}

#[test]
fn scroll_extent_is_measured_from_the_padding_box() {
    // A 4 px border on a 100x100 box: the padding box is 92x92, so the same content
    // scrolls further than it would in the border box.
    let paint = Paint {
        background: None,
        border: Some(Border { fill: solid(ColorVal::Rgba(rgba_u8(0, 0, 0, 255))), width: val_f64(4.0) }),
        radii: radii(0.0),
        shadow: None,
    };
    let rows: Vec<Node> = (0..10).map(|i| bx(&format!("row{i}"), BoxStyle { shrink: non_neg(0.0), ..sized(if i == 0 { 160.0 } else { 10.0 }, 25.0) }, vec![])).collect();
    let style = BoxStyle { overflow: Overflow::Scroll, direction: Direction::Column, ..sized(100.0, 100.0) };
    let laid = lay(bx("root", plain(), vec![bx_paint("list", style, paint, rows)]), 400.0, 300.0);
    let list = laid.nodes.iter().find(|n| n.id.as_str() == "list").unwrap();
    assert_eq!(list.max_scroll, Some((68.0, 158.0)));
    // Content that fits the padding box scrolls nowhere, though `content` is held at the border box.
    let paint = Paint {
        background: None,
        border: Some(Border { fill: solid(ColorVal::Rgba(rgba_u8(0, 0, 0, 255))), width: val_f64(4.0) }),
        radii: radii(0.0),
        shadow: None,
    };
    let small = BoxStyle { overflow: Overflow::Scroll, ..sized(100.0, 100.0) };
    let laid = lay(bx("root", plain(), vec![bx_paint("fit", small, paint, vec![bx("kid", sized(10.0, 10.0), vec![])])]), 400.0, 300.0);
    let fit = laid.nodes.iter().find(|n| n.id.as_str() == "fit").unwrap();
    assert_eq!((fit.content, fit.max_scroll), (Some((100.0, 100.0)), Some((0.0, 0.0))));
}

#[test]
fn a_scroll_extent_past_the_bound_refuses_though_every_rect_is_in_range() {
    // The scroll box sits far left, so the child absolute right edge is in range while its
    // extent from the box origin is past 2^21: only the content extent is out of range.
    for horizontal in [true, false] {
        let tree = |overflow: Overflow| {
            let (pull, push) = (px(-1_500_000.0), px(1_000_000.0));
            let (list_margin, child_margin, child_size) = if horizontal {
                (Edges { left: pull, ..edges(px(0.0)) }, Edges { left: push, ..edges(px(0.0)) }, (2_000_000.0, 10.0))
            } else {
                (Edges { top: pull, ..edges(px(0.0)) }, Edges { top: push, ..edges(px(0.0)) }, (10.0, 2_000_000.0))
            };
            let list = BoxStyle { overflow, shrink: non_neg(0.0), margin: list_margin, ..sized(100.0, 100.0) };
            let child = BoxStyle { shrink: non_neg(0.0), margin: child_margin, ..sized(child_size.0, child_size.1) };
            bx("root", plain(), vec![bx("list", list, vec![bx("child", child, vec![])])])
        };
        let run = |overflow: Overflow| {
            let tree = bind(&mut MemState::new(), &surface_of(tree(overflow))).unwrap();
            layout(&tree, &pixels(800.0, 600.0, 1.0), &mut FixedMeasure::pixels())
        };
        assert!(run(Overflow::Visible).is_ok(), "the same boxes without a scroll lay out, horizontal {horizontal}");
        match run(Overflow::Scroll) {
            Err(LayoutError::OutOfRange(d)) => assert_eq!(d.node.as_ref().map(|n| n.as_str()), Some("list")),
            other => panic!("horizontal {horizontal}: {other:?}"),
        }
    }
}

#[test]
fn overlays_hold_the_bound() {
    // An overlay's content past the bound refuses like the main tree's.
    let stack = |tall: f64| {
        let wrap = BoxStyle { direction: Direction::Column, align_self: ItemAlign::Start, ..plain() };
        let root = bx("root", plain(), vec![overlay("pop", Anchor::Viewport, vec![bx("wrap", wrap, vec![embed("a", 10.0, 16.0), embed("b", 10.0, tall)])])]);
        let tree = bind(&mut MemState::new(), &surface_of(root)).unwrap();
        layout(&tree, &pixels(800.0, 600.0, 1.0), &mut FixedMeasure::pixels())
    };
    assert!(stack(1000.0).is_ok());
    match stack(2_097_152.0) {
        Err(LayoutError::OutOfRange(d)) => assert_eq!(d.node.as_ref().map(|n| n.as_str()), Some("wrap")),
        other => panic!("{other:?}"),
    }
}

/// A Button of `label` Text children inside a root of `size` (None: the root hugs it), laid in
/// `frame`.
fn laid_button(labels: &[(&str, &str)], size: Option<(f64, f64)>, frame: &LayoutFrame) -> LaidTree {
    let content = labels.iter().map(|(id, content)| text(id, content)).collect();
    let button = Node::Button(ButtonNode { common: common("btn"), content, on_activate: command("dismiss"), enabled: lit_bool(true), active: None, tooltip_node: None, arg: None });
    let style = size.map_or_else(plain, |(w, h)| sized(w, h));
    let tree = bind(&mut MemState::new(), &surface_of(bx("root", style, vec![button]))).expect("resolves");
    layout(&tree, frame, &mut FixedMeasure::pixels()).unwrap()
}

#[test]
fn a_buttons_content_runs_in_a_row() {
    let laid = laid_button(&[("ab", "ab"), ("cd", "cd")], None, &pixels(640.0, 160.0, 1.0));
    let (ab, cd) = (rect(&laid, "ab"), rect(&laid, "cd"));
    assert_eq!(ab.1, cd.1, "one row");
    assert_eq!(cd.0, ab.0 + ab.2, "cd follows ab across");
}

/// One bordered control of each kind, by name.
fn bordered(kind: &str) -> Node {
    match kind {
        "button" => Node::Button(ButtonNode { common: common(kind), content: vec![text("label", "Go")], on_activate: command("dismiss"), enabled: lit_bool(true), active: None, tooltip_node: None, arg: None }),
        "toggle" => Node::Toggle(ToggleNode { common: common(kind), checked: lit_bool(true), on_change: command("dismiss"), enabled: None }),
        "input" => Node::TextInput(TextInputNode {
            common: common(kind),
            multiline: false,
            input_kind: InputKind::Text,
            placeholder: lit_text("type"),
            initial: lit_text("hi"),
            submit: command("dismiss"),
            on_change: None,
            enabled: None,
            read_only: None,
            max_length: None,
        }),
        "select" => {
            let options = OptionList::Literal(LiteralOptions { options: vec![SelectOption { value: "a".into(), label: "Alpha".into() }] });
            let value = Bind { source: StateSource::Record(StateRef { provider: Some("provider.layout".into()), schema: "gamecult.thing3.test.swarm.v1".into(), key: "row".into() }), member: path(&["Name"]), format: None, transform: None };
            Node::Select(SelectNode { common: common(kind), options, value, on_change: command("dismiss"), enabled: None })
        }
        other => panic!("no control {other}"),
    }
}

fn lay_control(kind: &str, size: Option<(f64, f64)>, frame: &LayoutFrame) -> LaidTree {
    let style = size.map_or_else(plain, |(w, h)| sized(w, h));
    let tree = bind(&mut MemState::new(), &surface_of(bx("root", style, vec![bordered(kind)]))).expect("resolves");
    layout(&tree, frame, &mut FixedMeasure::pixels()).unwrap()
}

/// A control's stated content box.
fn control(laid: &LaidTree, id: &str) -> (f32, f32, f32, f32) {
    let node = laid.nodes.iter().find(|n| n.id.as_str() == id).unwrap_or_else(|| panic!("no node {id}"));
    let c = node.control.unwrap_or_else(|| panic!("{id} is no control"));
    (c.content.x, c.content.y, c.content.w, c.content.h)
}

#[test]
fn a_pixels_control_has_a_two_px_inset_and_a_button_has_none() {
    for px_height in [16.0, 32.0, 100.0] {
        let laid = lay_control("input", Some((200.0, px_height)), &pixels(800.0, 600.0, 2.0));
        let (x, y, w, h) = rect(&laid, "input");
        let inset = 4.0_f32.min(h / 2.0);
        assert_eq!(control(&laid, "input"), (x + 4.0, y + inset, w - 8.0, h - 2.0 * inset), "2 logical px is 4 device px at scale 2, never more than half a side");
    }
    let button = lay_control("button", None, &pixels(800.0, 600.0, 2.0));
    let (x, y, w, h) = rect(&button, "button");
    assert_eq!(control(&button, "button"), (x, y, w, h), "Pixels lays a Button's content without an inset");
    assert!(laid_node(&button, "label").control.is_none(), "a node that is no control states none");
}

fn laid_node<'a>(laid: &'a LaidTree, id: &str) -> &'a LaidNode {
    laid.nodes.iter().find(|n| n.id.as_str() == id).unwrap_or_else(|| panic!("no node {id}"))
}

#[test]
fn a_control_smaller_than_its_inset_gives_up_half_of_each_side_at_most() {
    // A 2x2 px grid track holds an input whose 2 px chrome on each side would eat the box twice:
    // the inset is capped at half a side, so the content box is empty and in the middle.
    let grid = BoxStyle { display: Display::Grid, grid_columns: vec![px(2.0)], grid_rows: vec![px(2.0)], ..sized(10.0, 10.0) };
    let tree = bind(&mut MemState::new(), &surface_of(bx("root", grid, vec![bordered("input")]))).expect("resolves");
    let laid = layout(&tree, &pixels(100.0, 100.0, 1.0), &mut FixedMeasure::pixels()).unwrap();
    assert_eq!(rect(&laid, "input"), (0.0, 0.0, 2.0, 2.0));
    assert_eq!(control(&laid, "input"), (1.0, 1.0, 0.0, 0.0));
}

fn assert_no_overlap_and_fits_width(laid: &LaidTree, tile_ids: &[&str], max_x: f32) {
    let rects: Vec<(&str, (f32, f32, f32, f32))> = tile_ids.iter().map(|id| (*id, rect(laid, id))).collect();
    for &(id, (x, _, w, h)) in &rects {
        assert!(w > 0.0 && h > 0.0, "{id} should have positive size: {w}x{h}");
        assert!(x >= -0.01 && x + w <= max_x + 0.01, "{id} overflows horizontally: x={x}, w={w}, max_x={max_x}");
    }
    for i in 0..rects.len() {
        for j in (i + 1)..rects.len() {
            let (id_a, a) = rects[i];
            let (id_b, b) = rects[j];
            let sep_x = a.0 + a.2 <= b.0 + 0.01 || b.0 + b.2 <= a.0 + 0.01;
            let sep_y = a.1 + a.3 <= b.1 + 0.01 || b.1 + b.3 <= a.1 + 0.01;
            assert!(sep_x || sep_y, "{id_a} {a:?} overlaps {id_b} {b:?}");
        }
    }
}

fn bento_grid(children: Vec<Node>) -> Node {
    let mut grid = plain();
    grid.display = Display::Grid;
    grid.grid_auto_flow = GridAutoFlow::RowDense;
    grid.grid_auto_fill_min = px(200.0);
    grid.grid_auto_rows = px(140.0);
    grid.gap = size2(px(8.0), px(8.0));
    bx("bento", grid, children)
}

fn tile(id: &str, cols: i32, rows: i32, children: Vec<Node>) -> Node {
    let mut s = plain();
    s.grid_column_span = count(cols);
    s.grid_row_span = count(rows);
    bx(id, s, children)
}

#[test]
fn dense_tetris_responsive_viewports() {
    let make_tree = || {
        bento_grid(vec![
            tile("a", 1, 1, vec![]),
            tile("b", 2, 1, vec![]),
            tile("c", 1, 2, vec![]),
            tile("d", 2, 2, vec![]),
            tile("e", 1, 1, vec![]),
        ])
    };
    let tiles = ["a", "b", "c", "d", "e"];

    // 1-col (260px): all spans clamp to 1, zero horizontal overflow.
    let one_col = lay(make_tree(), 260.0, 900.0);
    assert!(one_col.diagnostics.is_empty());
    assert_no_overlap_and_fits_width(&one_col, &tiles, 260.0);
    assert_eq!(rect(&one_col, "b").2, 260.0);
    assert_eq!(rect(&one_col, "d").2, 260.0);

    // Sub-min_px (150px < 200px): track_min clamps to inner_w=150, zero overflow.
    let sub_min = lay(make_tree(), 150.0, 900.0);
    assert!(sub_min.diagnostics.is_empty());
    assert_no_overlap_and_fits_width(&sub_min, &tiles, 150.0);
    assert_eq!(rect(&sub_min, "a").2, 150.0);
    assert_eq!(rect(&sub_min, "b").2, 150.0);

    // 2-col (420px): E (1x1) backfills row 0 col 1 beside A.
    let two_col = lay(make_tree(), 420.0, 900.0);
    assert!(two_col.diagnostics.is_empty());
    assert_no_overlap_and_fits_width(&two_col, &tiles, 420.0);
    assert_eq!(rect(&two_col, "a"), (0.0, 0.0, 206.0, 140.0));
    assert_eq!(rect(&two_col, "e"), (214.0, 0.0, 206.0, 140.0));
    assert_eq!(rect(&two_col, "b"), (0.0, 148.0, 420.0, 140.0));

    // 4-col (860px): E (1x1) backfills row 1 col 2 beside D (2x2) and C (1x2).
    let four_col = lay(make_tree(), 860.0, 900.0);
    assert!(four_col.diagnostics.is_empty());
    assert_no_overlap_and_fits_width(&four_col, &tiles, 860.0);
    assert_eq!(rect(&four_col, "a"), (0.0, 0.0, 209.0, 140.0));
    assert_eq!(rect(&four_col, "b"), (217.0, 0.0, 426.0, 140.0));
    assert_eq!(rect(&four_col, "c"), (651.0, 0.0, 209.0, 288.0));
    assert_eq!(rect(&four_col, "d"), (0.0, 148.0, 426.0, 288.0));
    assert_eq!(rect(&four_col, "e"), (434.0, 148.0, 209.0, 140.0));

    // 6-col (1260px): all fit cleanly with zero overlap or overflow.
    let six_col = lay(make_tree(), 1260.0, 900.0);
    assert!(six_col.diagnostics.is_empty());
    assert_no_overlap_and_fits_width(&six_col, &tiles, 1260.0);

    // Exact gap boundary: min_col=200, gap=20, viewport=410 fits only 1 col (200 + 20 + 200 = 420 > 410),
    // clamping 2x1 tile `b` to 1 col (width 410, stacked below `a`).
    let mut gap_grid = plain();
    gap_grid.display = Display::Grid;
    gap_grid.grid_auto_flow = GridAutoFlow::RowDense;
    gap_grid.grid_auto_fill_min = px(200.0);
    gap_grid.grid_auto_rows = px(100.0);
    gap_grid.gap = size2(px(20.0), px(20.0));
    let gap_laid = lay(bx("gap_root", gap_grid, vec![tile("ga", 1, 1, vec![]), tile("gb", 2, 1, vec![])]), 410.0, 400.0);
    assert_eq!(rect(&gap_laid, "ga"), (0.0, 0.0, 410.0, 100.0));
    assert_eq!(rect(&gap_laid, "gb"), (0.0, 120.0, 410.0, 100.0));

    // Plot inside a 220x140 1x1 bento card with 8px padding shrinks inside card inner width/height.
    let mut card_style = plain();
    card_style.padding = edges(px(8.0));
    card_style.grid_column_span = count(1);
    card_style.grid_row_span = count(1);
    let mut narrow_grid = plain();
    narrow_grid.display = Display::Grid;
    narrow_grid.grid_auto_flow = GridAutoFlow::RowDense;
    narrow_grid.grid_auto_fill_min = px(220.0);
    narrow_grid.grid_auto_rows = px(140.0);
    let mut state = MemState::new();
    state.put_state("provider.layout", "p", &state::Series { values: vec![1.0, 2.0] });
    let plot_node = Node::Plot(PlotNode {
        common: common("plot"),
        series: Bind {
            source: StateSource::Record(StateRef {
                provider: Some("provider.layout".into()),
                schema: "gamecult.thing3.test.series.v1".into(),
                key: "p".into(),
            }),
            member: path(&["Values"]),
            format: None,
            transform: None,
        },
        mark: PlotMark::Line,
        x_min: None,
        x_max: None,
        y_min: None,
        y_max: None,
        width: None,
        height: None,
        on_pointer: None,
        on_wheel: None,
        stroke_paint: None,
        fill_paint: None,
        stroke_width: None,
        glow: None,
        guide_color: None,
        peak_marker: None,
        extra_series: None,
    });
    let plot_laid = lay_with(&mut state, bx("root", narrow_grid, vec![bx("card", card_style, vec![plot_node])]), &pixels(220.0, 140.0, 1.0));
    let card_r = rect(&plot_laid, "card");
    let plot_r = rect(&plot_laid, "plot");
    assert_eq!(card_r, (0.0, 0.0, 220.0, 140.0));
    assert!(plot_r.2 <= card_r.2 - 16.0 && plot_r.3 <= card_r.3 - 16.0, "plot {plot_r:?} exceeded card inner {card_r:?}");
}

#[test]
fn dense_grid_in_flex_row_and_repeat() {
    let make_row_tree = || {
        let mut row = plain();
        row.direction = Direction::Row;
        let sidebar = bx("sidebar", sized(240.0, 400.0), vec![]);
        let mut grid = plain();
        grid.display = Display::Grid;
        grid.grow = non_neg(1.0);
        grid.grid_auto_flow = GridAutoFlow::RowDense;
        grid.grid_auto_fill_min = px(200.0);
        grid.grid_auto_rows = px(100.0);
        grid.gap = size2(px(8.0), px(8.0));
        bx("row", row, vec![
            sidebar,
            bx("bento", grid, vec![tile("a", 1, 1, vec![]), tile("b", 2, 1, vec![]), tile("c", 1, 1, vec![])]),
        ])
    };

    // 800px row -> bento inner_w = 560 -> 2 cols -> b spans 2 cols (560px).
    let laid_800 = lay(make_row_tree(), 800.0, 600.0);
    assert_eq!(rect(&laid_800, "bento").0, 240.0);
    assert_eq!(rect(&laid_800, "bento").2, 560.0);
    assert_eq!(rect(&laid_800, "b").2, 560.0);
    assert_no_overlap_and_fits_width(&laid_800, &["a", "b", "c"], 800.0);

    // 600px row -> bento inner_w = 360 -> 1 col -> b clamped to 1 col (360px).
    let laid_600 = lay(make_row_tree(), 600.0, 600.0);
    assert_eq!(rect(&laid_600, "bento").2, 360.0);
    assert_eq!(rect(&laid_600, "b").2, 360.0);
    assert_no_overlap_and_fits_width(&laid_600, &["a", "b", "c"], 600.0);

    // Fractional DPI (1.25, 1.33, 1.5): zero overflow against device viewport width.
    for scale in [1.25_f32, 1.33, 1.5] {
        let vw = 410.0_f32;
        let laid = lay_with(&mut MemState::new(), make_row_tree(), &pixels(vw + 240.0, 600.0, scale));
        let max_dev_x = (vw + 240.0) * scale;
        assert_no_overlap_and_fits_width(&laid, &["a", "b", "c"], max_dev_x + 1.0);
        let (_, _, bw, _) = rect(&laid, "b");
        let (_, _, bentow, _) = rect(&laid, "bento");
        assert!(bw <= bentow + 0.01, "scale={scale}: b ({bw}) overflowed bento ({bentow})");
    }

    // Repeat-spliced spanning tiles clamp identically.
    let mut state = MemState::new();
    for key in ["r1", "r2"] {
        state.put_state("provider.layout", key, &Swarm { id: key.into(), name: key.into(), load: 0.0 });
    }
    let repeat_grid = bento_grid(vec![Node::Repeat(RepeatNode {
        common: common("rep"),
        collection: CollectionSource::Records(RecordsSource { provider: Some("provider.layout".into()), schema: "gamecult.thing3.test.swarm.v1".into(), key_prefix: "r".into() }),
        key_member: path(&["Id"]),
        template: std::boxed::Box::new(tile("item", 2, 1, vec![])),
    })]);
    let rep_1col = lay_with(&mut state, repeat_grid.clone(), &pixels(260.0, 600.0, 1.0));
    let item_rects: Vec<_> = rep_1col.nodes.iter().filter(|n| n.id.as_str().ends_with("item")).map(|n| (n.rect.x, n.rect.y, n.rect.w, n.rect.h)).collect();
    assert_eq!(item_rects.len(), 2);
    assert_eq!(item_rects[0].2, 260.0);
    assert_eq!(item_rects[1].2, 260.0);
    assert!(item_rects[1].1 >= 148.0);
    let rep_2col = lay_with(&mut state, repeat_grid, &pixels(420.0, 600.0, 1.0));
    let item_rects_2: Vec<_> = rep_2col.nodes.iter().filter(|n| n.id.as_str().ends_with("item")).map(|n| n.rect.w).collect();
    assert_eq!(item_rects_2, vec![420.0, 420.0]);

    // Explicit grid_columns wins over grid_auto_fill_min while still validating grid_auto_fill_min.
    let mut explicit = plain();
    explicit.display = Display::Grid;
    explicit.grid_columns = vec![px(100.0), px(100.0)];
    explicit.grid_auto_fill_min = px(200.0);
    let laid_explicit = lay(bx("g", explicit.clone(), vec![tile("t1", 1, 1, vec![]), tile("t2", 1, 1, vec![])]), 800.0, 400.0);
    assert!(laid_explicit.diagnostics.is_empty());
    assert_eq!(rect(&laid_explicit, "t1").2, 100.0);
    assert_eq!(rect(&laid_explicit, "t2").0, 100.0);
    explicit.grid_auto_fill_min = px(0.0);
    let laid_explicit_bad = lay(bx("g", explicit, vec![tile("t1", 1, 1, vec![])]), 800.0, 400.0);
    assert_eq!(laid_explicit_bad.diagnostics.len(), 1);
    assert_eq!(laid_explicit_bad.diagnostics[0].detail, "grid_auto_fill_min");

    // Padding and border on the auto-fill grid itself reduce inner_w:
    // 441px outer - 16px*2 padding - 4px*2 border = 401px inner_w < 200+8+200=408 -> 1 col (clamps 2x1 to 401px),
    // while adding instead of subtracting even one 4px border yields 409px >= 408 -> 2 cols.
    let mut padded_grid = plain();
    padded_grid.display = Display::Grid;
    padded_grid.grid_auto_flow = GridAutoFlow::RowDense;
    padded_grid.grid_auto_fill_min = px(200.0);
    padded_grid.grid_auto_rows = px(100.0);
    padded_grid.gap = size2(px(8.0), px(8.0));
    padded_grid.padding = edges(px(16.0));
    let bordered_paint = Paint {
        background: None,
        border: Some(Border { fill: solid(ColorVal::Rgba(rgba_u8(0, 0, 0, 255))), width: val_f64(4.0) }),
        radii: radii(0.0),
        shadow: None,
    };
    let laid_padded = lay(
        bx_paint("pb", padded_grid, bordered_paint, vec![tile("p1", 1, 1, vec![]), tile("p2", 2, 1, vec![])]),
        441.0,
        400.0,
    );
    assert_eq!(rect(&laid_padded, "p1"), (20.0, 20.0, 401.0, 100.0));
    assert_eq!(rect(&laid_padded, "p2"), (20.0, 128.0, 401.0, 100.0));
}

#[test]
fn nested_bento_grids_resolve_top_down_without_pass1_corruption() {
    let make_bento = |min_col: f64, row_h: f64, gap: f64, span_c: i32, span_r: i32| {
        let mut s = plain();
        s.display = Display::Grid;
        s.grid_auto_flow = GridAutoFlow::RowDense;
        s.grid_auto_fill_min = px(min_col);
        s.grid_auto_rows = px(row_h);
        s.gap = size2(px(gap), px(gap));
        s.grid_column_span = count(span_c);
        s.grid_row_span = count(span_r);
        s
    };

    // 1. 2-level nested bento inside a 2x1 outer tile (860px -> 4 cols of 209px; 2x1 = 426px).
    // Nested 2x1 child `n2` must expand to 426px (2 cols), not stay stuck at Pass-1's 209px (1 col).
    let nested_direct = bx(
        "outer",
        make_bento(180.0, 140.0, 8.0, 0, 0),
        vec![
            tile("o1", 1, 1, vec![]),
            bx(
                "nested",
                make_bento(180.0, 80.0, 8.0, 2, 1),
                vec![tile("n1", 1, 1, vec![]), tile("n2", 2, 1, vec![]), tile("n3", 1, 1, vec![])],
            ),
            tile("o2", 1, 1, vec![]),
        ],
    );
    let laid_direct = lay(nested_direct, 860.0, 600.0);
    assert!(laid_direct.diagnostics.is_empty());
    assert_eq!(rect(&laid_direct, "nested").2, 426.0);
    assert_eq!(rect(&laid_direct, "n1").2, 209.0);
    assert_eq!(rect(&laid_direct, "n2").2, 426.0);
    assert_eq!(rect(&laid_direct, "n3").2, 209.0);
    assert_no_overlap_and_fits_width(&laid_direct, &["n1", "n2", "n3"], rect(&laid_direct, "nested").0 + 426.0);

    // 2. 3-level nested bento (`lvl1` -> `lvl2` (2x1) -> `lvl3` (2x1) -> `x2` (2x1)) plus a sibling
    // auto-fill grid after it to confirm depth tracking restores cleanly.
    let mut root_col_style = plain();
    root_col_style.direction = Direction::Column;
    let nested_3lvl = bx(
        "root_col",
        root_col_style,
        vec![
            bx(
                "lvl1",
                make_bento(180.0, 140.0, 8.0, 0, 0),
                vec![bx(
                    "lvl2",
                    make_bento(180.0, 120.0, 8.0, 2, 1),
                    vec![bx(
                        "lvl3",
                        make_bento(180.0, 60.0, 6.0, 2, 1),
                        vec![tile("x1", 1, 1, vec![]), tile("x2", 2, 1, vec![])],
                    )],
                )],
            ),
            bx(
                "sibling",
                make_bento(200.0, 80.0, 8.0, 0, 0),
                vec![tile("s1", 1, 1, vec![]), tile("s2", 2, 1, vec![])],
            ),
        ],
    );
    let laid_3lvl = lay(nested_3lvl, 860.0, 900.0);
    assert!(laid_3lvl.diagnostics.is_empty());
    assert_eq!(rect(&laid_3lvl, "lvl2").2, 426.0);
    assert_eq!(rect(&laid_3lvl, "lvl3").2, 426.0);
    assert_eq!(rect(&laid_3lvl, "x1").2, 210.0);
    assert_eq!(rect(&laid_3lvl, "x2").2, 426.0);
    assert_eq!(rect(&laid_3lvl, "s2").2, 426.0);

    // 3. Pass-1 width < min_col (206 < 220) while Pass-2 width >= min_col (438 >= 220, < 446):
    // must keep 1 col (438px) matching the standalone control, never permanently shrinking track_min to 206.
    let mut card_style = plain();
    card_style.direction = Direction::Column;
    card_style.padding = edges(px(8.0));
    card_style.grid_column_span = count(2);
    card_style.grid_row_span = count(1);
    let border_1 = Paint {
        background: None,
        border: Some(Border { fill: solid(ColorVal::Rgba(rgba_u8(0, 0, 0, 255))), width: val_f64(1.0) }),
        radii: radii(0.0),
        shadow: None,
    };
    let track_min_tree = bx(
        "outer4",
        make_bento(220.0, 140.0, 8.0, 0, 0),
        vec![bx_paint(
            "card2",
            card_style,
            border_1,
            vec![bx(
                "nested2",
                make_bento(220.0, 80.0, 6.0, 0, 0),
                vec![tile("m1", 1, 1, vec![]), tile("m2", 1, 1, vec![])],
            )],
        )],
    );
    let laid_corr = lay(track_min_tree, 920.0, 600.0);
    let control = lay(
        bx(
            "nested2",
            make_bento(220.0, 80.0, 6.0, 0, 0),
            vec![tile("m1", 1, 1, vec![]), tile("m2", 1, 1, vec![])],
        ),
        438.0,
        600.0,
    );
    assert_eq!(rect(&laid_corr, "card2").2, 456.0);
    assert_eq!(rect(&laid_corr, "nested2").2, 438.0);
    assert_eq!(rect(&laid_corr, "m1").2, rect(&control, "m1").2);
    assert_eq!(rect(&laid_corr, "m2").2, rect(&control, "m2").2);
    assert_eq!(rect(&laid_corr, "m1").2, 438.0);
    assert!(rect(&laid_corr, "m2").1 > rect(&laid_corr, "m1").1);
}

#[test]
fn column_flow_with_auto_fill_min_emits_diagnostic_and_falls_back_to_row_flow() {
    for flow in [GridAutoFlow::Column, GridAutoFlow::ColumnDense] {
        for vw in [420.0_f32, 860.0] {
            let mut grid = plain();
            grid.display = Display::Grid;
            grid.grid_auto_flow = flow.clone();
            grid.grid_auto_fill_min = px(200.0);
            grid.grid_auto_rows = px(140.0);
            grid.gap = size2(px(8.0), px(8.0));
            let laid = lay(
                bx(
                    "g",
                    grid,
                    vec![
                        tile("a", 1, 1, vec![]),
                        tile("b", 2, 1, vec![]),
                        tile("c", 1, 1, vec![]),
                        tile("d", 2, 2, vec![]),
                        tile("e", 1, 1, vec![]),
                    ],
                ),
                vw,
                900.0,
            );
            assert_eq!(laid.diagnostics.len(), 1);
            assert_eq!(laid.diagnostics[0].code, Code::StyleValueInvalid);
            assert_eq!(laid.diagnostics[0].detail, "grid_auto_flow");
            assert_no_overlap_and_fits_width(&laid, &["a", "b", "c", "d", "e"], vw);
        }
    }

    // Explicit grid_columns with Column/ColumnDense remains valid with zero diagnostics.
    for (flow, expected_t2) in [
        (GridAutoFlow::Column, (0.0, 50.0, 100.0, 50.0)),
        (GridAutoFlow::ColumnDense, (0.0, 50.0, 100.0, 50.0)),
    ] {
        let mut explicit = plain();
        explicit.display = Display::Grid;
        explicit.grid_columns = vec![px(100.0), px(100.0)];
        explicit.grid_rows = vec![px(50.0), px(50.0)];
        explicit.grid_auto_flow = flow;
        explicit.grid_auto_fill_min = px(200.0);
        let laid_exp = lay(bx("eg", explicit, vec![tile("t1", 1, 1, vec![]), tile("t2", 1, 1, vec![])]), 400.0, 200.0);
        assert!(laid_exp.diagnostics.is_empty());
        assert_eq!(rect(&laid_exp, "t1"), (0.0, 0.0, 100.0, 50.0));
        assert_eq!(rect(&laid_exp, "t2"), expected_t2);
    }
}

#[test]
fn zero_inner_width_auto_fill_grid_clamps_to_zero_without_overflow_or_div_zero() {
    for gap_x in [0.0_f64, 8.0] {
        // padding (20 * 2 = 40) == outer width (40): inner_w == 0.0.
        let mut eq_pad = plain();
        eq_pad.display = Display::Grid;
        eq_pad.grid_auto_flow = GridAutoFlow::RowDense;
        eq_pad.grid_auto_fill_min = px(200.0);
        eq_pad.grid_auto_rows = px(100.0);
        eq_pad.gap = size2(px(gap_x), px(gap_x));
        eq_pad.padding = edges(px(20.0));
        eq_pad.size.width = px(40.0);
        let laid = lay(bx("g", eq_pad, vec![tile("a", 1, 1, vec![]), tile("b", 2, 1, vec![])]), 40.0, 400.0);
        assert!(laid.diagnostics.is_empty());
        assert_eq!(rect(&laid, "g"), (0.0, 0.0, 40.0, 240.0 + gap_x as f32));
        assert_eq!(rect(&laid, "a"), (20.0, 20.0, 0.0, 100.0));
        assert_eq!(rect(&laid, "b"), (20.0, 120.0 + gap_x as f32, 0.0, 100.0));
    }

    // padding (25*2=50) + border (10*2=20) > authored width (40): laid outer = 70, inner_w = 0.0.
    let mut gt_pad = plain();
    gt_pad.display = Display::Grid;
    gt_pad.grid_auto_flow = GridAutoFlow::RowDense;
    gt_pad.grid_auto_fill_min = px(200.0);
    gt_pad.grid_auto_rows = px(100.0);
    gt_pad.gap = size2(px(8.0), px(8.0));
    gt_pad.padding = edges(px(25.0));
    gt_pad.size.width = px(40.0);
    let paint = Paint {
        background: None,
        border: Some(Border { fill: solid(ColorVal::Rgba(rgba_u8(0, 0, 0, 255))), width: val_f64(10.0) }),
        radii: radii(0.0),
        shadow: None,
    };
    let laid_gt = lay(bx_paint("g", gt_pad, paint, vec![tile("a", 1, 1, vec![]), tile("b", 2, 1, vec![])]), 40.0, 400.0);
    assert!(laid_gt.diagnostics.is_empty());
    assert_eq!(rect(&laid_gt, "g"), (0.0, 0.0, 70.0, 278.0));
    assert_eq!(rect(&laid_gt, "a"), (35.0, 35.0, 0.0, 100.0));
    assert_eq!(rect(&laid_gt, "b"), (35.0, 143.0, 0.0, 100.0));
}

#[test]
fn scroll_display_block_preserves_child_heights_without_flex_shrink() {
    // Children with default shrink: 1.0 inside Display::Block + Overflow::Scroll must keep
    // their full natural heights and produce exact max_scroll instead of flex-shrinking.
    let rows: Vec<Node> = (0..10)
        .map(|i| {
            bx(
                &format!("row{i}"),
                BoxStyle {
                    direction: Direction::Row,
                    ..plain()
                },
                vec![text(&format!("t{i}"), &format!("Line {i}"))],
            )
        })
        .collect();
    let scroll_style = BoxStyle {
        display: Display::Block,
        overflow: Overflow::Scroll,
        ..sized(200.0, 80.0)
    };
    let laid = lay(bx("root", plain(), vec![bx("list", scroll_style, rows)]), 400.0, 300.0);
    assert!(laid.diagnostics.is_empty());
    let list = laid.nodes.iter().find(|n| n.id.as_str() == "list").unwrap();
    let row0 = laid.nodes.iter().find(|n| n.id.as_str() == "row0").unwrap();
    let row9 = laid.nodes.iter().find(|n| n.id.as_str() == "row9").unwrap();
    assert!(row0.rect.h >= 12.0, "row0 should keep natural height, got {:?}", row0.rect);
    assert!(row9.rect.h >= 12.0, "row9 should keep natural height, got {:?}", row9.rect);
    assert_eq!(row0.rect.h, row9.rect.h);
    let expected_total_h = row0.rect.h * 10.0;
    assert_eq!(list.content, Some((200.0, expected_total_h)));
    assert_eq!(list.max_scroll, Some((0.0, (expected_total_h - 80.0).max(0.0))));
}

#[test]
fn plot_explicit_dimensions_and_fallback_diagnostics() {
    let mut state = MemState::new();
    state.put_state("provider.layout", "p", &state::Series { values: vec![1.0, 2.0, 3.0] });
    let make_plot = |id: &str, width: Option<DimensionVal>, height: Option<DimensionVal>| {
        Node::Plot(PlotNode {
            common: common(id),
            series: Bind {
                source: StateSource::Record(StateRef {
                    provider: Some("provider.layout".into()),
                    schema: "gamecult.thing3.test.series.v1".into(),
                    key: "p".into(),
                }),
                member: path(&["Values"]),
                format: None,
                transform: None,
            },
            mark: PlotMark::Line,
            x_min: None,
            x_max: None,
            y_min: None,
            y_max: None,
            width,
            height,
            on_pointer: None,
            on_wheel: None,
            stroke_paint: None,
            fill_paint: None,
            stroke_width: None,
            glow: None,
            guide_color: None,
            peak_marker: None,
            extra_series: None,
        })
    };

    // 1. width: Percent(100) inside 900px parent -> 900px wide, default 150px tall.
    let col_900 = BoxStyle {
        direction: Direction::Column,
        size: size2(px(900.0), DimensionVal::Auto),
        ..plain()
    };
    let laid_pct = lay_with(
        &mut state,
        bx("root", col_900.clone(), vec![make_plot("p", Some(pct(100.0)), None)]),
        &pixels(1000.0, 600.0, 1.0),
    );
    assert!(laid_pct.diagnostics.is_empty());
    assert_eq!(rect(&laid_pct, "p"), (0.0, 0.0, 900.0, 150.0));

    // 2. Explicit Px(640) x Px(120) -> 640x120.
    let laid_px = lay_with(
        &mut state,
        bx("root", col_900.clone(), vec![make_plot("p", Some(px(640.0)), Some(px(120.0)))]),
        &pixels(1000.0, 600.0, 1.0),
    );
    assert!(laid_px.diagnostics.is_empty());
    assert_eq!(rect(&laid_px, "p"), (0.0, 0.0, 640.0, 120.0));

    // 3. 5 stacked Percent(100) x Px(120) timelines in an auto-height 900px column -> each 900x120.
    let timelines: Vec<Node> = (0..5)
        .map(|i| make_plot(&format!("t{i}"), Some(pct(100.0)), Some(px(120.0))))
        .collect();
    let laid_auto = lay_with(&mut state, bx("root", col_900, timelines.clone()), &pixels(1000.0, 600.0, 1.0));
    assert!(laid_auto.diagnostics.is_empty());
    for i in 0..5 {
        assert_eq!(rect(&laid_auto, &format!("t{i}")), (0.0, (i as f32) * 120.0, 900.0, 120.0));
    }

    // 4. 5 stacked Percent(100) x Px(120) timelines inside a fixed-height 400px Overflow::Scroll column
    //    must keep 900x120 each (total 600px) rather than shrinking to 80px.
    let scroll_col = BoxStyle {
        direction: Direction::Column,
        overflow: Overflow::Scroll,
        size: size2(px(900.0), px(400.0)),
        ..plain()
    };
    let laid_scroll = lay_with(&mut state, bx("root", scroll_col, timelines), &pixels(1000.0, 600.0, 1.0));
    assert!(laid_scroll.diagnostics.is_empty());
    for i in 0..5 {
        assert_eq!(rect(&laid_scroll, &format!("t{i}")), (0.0, (i as f32) * 120.0, 900.0, 120.0));
    }
    let root_node = laid_scroll.nodes.iter().find(|n| n.id.as_str() == "root").unwrap();
    assert_eq!(root_node.content, Some((900.0, 600.0)));
    assert_eq!(root_node.max_scroll, Some((0.0, 200.0)));

    // 5. Invalid Dimension arms (Fr, Auto, Content) and invalid numbers (-5, > MAX_DEVICE)
    //    emit StyleValueInvalid "width"/"height" and fall back to 300x150.
    let invalid_cases: Vec<(&str, DimensionVal, DimensionVal)> = vec![
        ("fr", fr(1.0), fr(2.0)),
        ("auto", DimensionVal::Auto, DimensionVal::Auto),
        ("content", DimensionVal::Content, DimensionVal::Content),
        ("neg", px(-5.0), px(-5.0)),
        ("huge", px(2_097_153.0), px(2_097_153.0)),
    ];
    for (tag, bad_w, bad_h) in invalid_cases {
        let plot = make_plot("bad", Some(bad_w), Some(bad_h));
        let laid_bad = lay_with(&mut state, bx("root", plain(), vec![plot]), &pixels(900.0, 600.0, 1.0));
        assert_eq!(rect(&laid_bad, "bad"), (0.0, 0.0, 300.0, 150.0), "{tag}");
        let details: Vec<(&str, &str)> = laid_bad
            .diagnostics
            .iter()
            .filter(|d| d.code == Code::StyleValueInvalid)
            .map(|d| (d.node.as_ref().unwrap().as_str(), d.detail.as_str()))
            .collect();
        assert_eq!(details, [("bad", "width"), ("bad", "height")], "{tag}");
    }

    // 6. Plot inside a horizontal Row with a sibling and explicit Px height shrinks horizontally
    //    without overflowing the Row (flex_shrink stays 1.0 when main == Axis::X).
    let row_400 = BoxStyle {
        direction: Direction::Row,
        size: size2(px(400.0), DimensionVal::Auto),
        ..plain()
    };
    let sibling = bx("sib", BoxStyle { shrink: non_neg(0.0), ..sized(200.0, 40.0) }, vec![]);
    let row_plot = make_plot("rp", None, Some(px(120.0)));
    let laid_row = lay_with(&mut state, bx("root", row_400, vec![sibling, row_plot]), &pixels(900.0, 600.0, 1.0));
    assert!(laid_row.diagnostics.is_empty());
    assert_eq!(rect(&laid_row, "sib"), (0.0, 0.0, 200.0, 40.0));
    assert_eq!(rect(&laid_row, "rp"), (200.0, 0.0, 200.0, 120.0));

    // 7. Single tall Plot (Percent(100) x Px(600)) inside a 900x400 Overflow::Scroll column
    //    must not be clamped by max_size: 100% and must produce max_scroll.y > 0.
    let tall_scroll = BoxStyle {
        direction: Direction::Column,
        overflow: Overflow::Scroll,
        size: size2(px(900.0), px(400.0)),
        ..plain()
    };
    let tall_plot = make_plot("tall", Some(pct(100.0)), Some(px(600.0)));
    let laid_tall = lay_with(&mut state, bx("root", tall_scroll, vec![tall_plot]), &pixels(1000.0, 600.0, 1.0));
    assert!(laid_tall.diagnostics.is_empty());
    assert_eq!(rect(&laid_tall, "tall"), (0.0, 0.0, 900.0, 600.0));
    let tall_root = laid_tall.nodes.iter().find(|n| n.id.as_str() == "root").unwrap();
    assert_eq!(tall_root.content, Some((900.0, 600.0)));
    assert_eq!(tall_root.max_scroll, Some((0.0, 200.0)));
}
