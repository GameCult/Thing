//! The surfaces the pointer tests share: contract documents only, so the same text is built into the
//! integration tests (through `thing_core`) and into the crate's own (through `crate`), whose types
//! differ though these do not.
#![allow(dead_code)]

use thing_contract::*;
use thing_testkit::build::*;

pub const PROVIDER: &str = "provider.pointer";

pub const FEED: &str = "provider.feed";

// ----- surfaces -----

pub fn decl(id: &str, captures: &[&str]) -> CommandDecl {
    CommandDecl {
        id: id.into(),
        payload_schema: format!("gamecult.thing3.test.{id}.v1"),
        captures: captures.iter().map(|node| nid(node)).collect(),
        confirm: None,
    }
}

pub fn column(id: &str, size: Option<(f64, f64)>, overflow: Overflow, children: Vec<Node>) -> Node {
    let size = size.map_or(size2(pct(100.0), DimensionVal::Content), |(w, h)| size2(px(w), px(h)));
    let style = BoxStyle {
        size,
        overflow,
        padding: edges(px(0.0)),
        gap: size2(px(0.0), px(0.0)),
        grow: non_neg(0.0),
        justify_content: ContentAlign::Start,
        ..style()
    };
    Node::Box(BoxNode { common: common(id), style, paint: plain_paint(), role: Role::Group, children, on_pointer: None, on_wheel: None, tooltip_node: None })
}

fn painted_paint() -> Paint {
    Paint {
        background: Some(FillPaint::Solid(SolidFill {
            color: ColorVal::Token(ThemeToken { name: "thing.surface".into() }),
        })),
        ..plain_paint()
    }
}

/// A box of exactly `w` x `h` authored px with a painted background so it claims pointer hits.
pub fn painted(id: &str, w: f64, h: f64) -> Node {
    let mut node = fixed(id, w, h);
    if let Node::Box(b) = &mut node {
        b.paint = painted_paint();
    }
    node
}

/// A box of exactly `w` x `h` authored px (a whole number of cells when both are multiples of 8 and 16).
pub fn fixed(id: &str, w: f64, h: f64) -> Node {
    column(id, Some((w, h)), Overflow::Visible, vec![])
}

pub fn button(id: &str, cmd: &str, w: f64, h: f64) -> Node {
    Node::Button(ButtonNode { common: common(id), content: vec![fixed(&format!("{id}-body"), w, h)], on_activate: command(cmd), enabled: lit_bool(true), active: None, tooltip_node: None, arg: None })
}

pub fn overlay(id: &str, modal: bool, children: Vec<Node>) -> Node {
    Node::Overlay(OverlayNode { common: common(id), anchor: Anchor::Viewport, modal, dismiss: command("dismiss"), children })
}

pub fn surface(root: Node, commands: Vec<CommandDecl>) -> SurfaceDocument {
    SurfaceDocument { provider_id: PROVIDER.into(), label: seg("pointer"), version: ver(1), title: "t".into(), root, commands, shortcuts: vec![], styles: None }
}

/// A main-tree button under a modal overlay whose dialog holds one button.
pub fn modal_surface() -> SurfaceDocument {
    let dialog = column("dialog", Some((160.0, 96.0)), Overflow::Visible, vec![button("confirm", "confirm", 160.0, 48.0)]);
    surface(
        column("root", None, Overflow::Visible, vec![button("behind", "behind", 320.0, 48.0), overlay("modal", true, vec![dialog])]),
        vec![decl("behind", &[]), decl("confirm", &[]), decl("dismiss", &[])],
    )
}

/// A 160 x 160 scroll pane of twenty buttons, one per feed item, with a button below it.
pub fn rows_surface() -> SurfaceDocument {
    let rows = Node::Repeat(RepeatNode {
        common: common("rows"),
        collection: CollectionSource::Records(RecordsSource {
            provider: Some(FEED.into()),
            schema: "gamecult.thing3.test.item.v1".into(),
            key_prefix: "item-".into(),
        }),
        key_member: path(&["Id"]),
        template: std::boxed::Box::new(button("row", "pick", 160.0, 48.0)),
    });
    surface(
        column("root", None, Overflow::Visible, vec![column("pane", Some((160.0, 160.0)), Overflow::Scroll, vec![rows]), button("below", "below", 160.0, 48.0)]),
        vec![decl("pick", &[]), decl("below", &[])],
    )
}

/// A pane inside a pane, each scrolling: the inner is 80 tall with 400 of content, the outer 160 tall
/// with the inner above 400 more.
pub fn nested_surface() -> SurfaceDocument {
    let inner = column("inner", Some((160.0, 80.0)), Overflow::Scroll, vec![fixed("inner-fill", 160.0, 400.0)]);
    surface(column("root", None, Overflow::Visible, vec![column("outer", Some((160.0, 160.0)), Overflow::Scroll, vec![inner, fixed("outer-fill", 160.0, 400.0)])]), vec![])
}

/// A tall button inside a clip, with room below the clip that the button's own rect also covers.
pub fn clip_surface() -> SurfaceDocument {
    surface(
        column("root", None, Overflow::Visible, vec![column("frame", Some((160.0, 64.0)), Overflow::Clip, vec![button("tall", "tall", 160.0, 320.0)])]),
        vec![decl("tall", &[])],
    )
}

/// A root with a 16px left margin, so no control's rect starts where the root's does.
pub fn indented(id: &str, children: Vec<Node>) -> Node {
    let mut root = column(id, None, Overflow::Visible, children);
    if let Node::Box(b) = &mut root {
        b.style.padding.left = px(16.0);
    }
    root
}

pub fn controls_surface() -> SurfaceDocument {
    let slider = Node::Slider(SliderNode { common: common("level"), min: fin(0.0), max: fin(100.0), step: non_neg(10.0), value: lit_number(0.0), commit: command("set"), on_scrub: None, enabled: None });
    let toggle = Node::Toggle(ToggleNode { common: common("flag"), checked: lit_bool(false), on_change: command("flip"), enabled: None });
    surface(
        indented("root", vec![button("a", "go", 160.0, 48.0), button("b", "go", 160.0, 48.0), toggle, slider]),
        vec![decl("go", &[]), decl("flip", &["flag"]), decl("set", &["level"])],
    )
}

// ----- the edge of a node, at a scale that does not divide -----

/// Rows of odd widths and heights, so edges fall between whole logical px at a fractional scale.
pub fn seam_surface() -> SurfaceDocument {
    let row = |id: &str, h: f64, widths: &[f64]| {
        let mut row = column(id, None, Overflow::Visible, widths.iter().enumerate().map(|(i, w)| painted(&format!("{id}-{i}"), *w, h)).collect());
        if let Node::Box(b) = &mut row {
            b.style.direction = Direction::Row;
            b.style.size = size2(pct(100.0), px(h));
            b.style.justify_content = ContentAlign::Start;
        }
        row
    };
    surface(
        column("root", None, Overflow::Visible, vec![
            row("r0", 7.0, &[9.0, 14.0, 5.0, 31.0]),
            row("r1", 13.0, &[11.0, 3.0, 17.0]),
            row("r2", 5.0, &[6.0, 6.0, 6.0, 6.0, 7.0]),
            row("r3", 19.0, &[23.0, 29.0, 13.0]),
        ]),
        vec![],
    )
}

// ----- a non-modal overlay -----

pub fn nonmodal_surface(anchor: Anchor) -> SurfaceDocument {
    let pop = Node::Overlay(OverlayNode { common: common("pop"), anchor, modal: false, dismiss: command("dismiss"), children: vec![button("pop-button", "inside", 80.0, 48.0)] });
    surface(
        column("root", None, Overflow::Visible, vec![button("behind", "behind", 320.0, 48.0), button("other", "other", 320.0, 48.0), pop]),
        vec![decl("behind", &[]), decl("other", &[]), decl("inside", &[]), decl("dismiss", &[])],
    )
}

// ----- the cases the mutants found open -----

pub fn lone_slider(min: f64, max: f64, step: f64) -> SurfaceDocument {
    let slider = Node::Slider(SliderNode { common: common("level"), min: fin(min), max: fin(max), step: non_neg(step), value: lit_number(min), commit: command("set"), on_scrub: None, enabled: None });
    surface(indented("root", vec![slider]), vec![decl("set", &["level"])])
}

/// A board with an absolute target standing inside it, away from its corner.
pub fn target_surface() -> SurfaceDocument {
    let mut over = style();
    over.position = Position::Absolute;
    over.inset = InsetVal { top: Some(px(64.0)), right: None, bottom: None, left: Some(px(96.0)) };
    over.size = size2(px(48.0), px(48.0));
    let target = Node::Box(BoxNode { common: common("target"), style: over, paint: painted_paint(), role: Role::Group, children: vec![], on_pointer: None, on_wheel: None, tooltip_node: None });
    surface(column("root", Some((320.0, 160.0)), Overflow::Visible, vec![painted("board", 320.0, 160.0), target]), vec![])
}

/// A Select and a TextInput side by side, outside any button.
pub fn fields_surface() -> SurfaceDocument {
    let (field, choice) = fields();
    surface(indented("root", vec![field, choice]), vec![decl("go", &[])])
}

/// A TextInput and a Select, each firing `go`.
pub fn fields() -> (Node, Node) {
    let input = Node::TextInput(TextInputNode {
        common: common("field"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("x"),
        submit: command("go"),
        on_change: None,
        enabled: None,
        read_only: None,
        max_length: None,
    });
    let select = Node::Select(SelectNode {
        common: common("choice"),
        options: OptionList::Literal(LiteralOptions { options: vec![SelectOption { value: "a".into(), label: "A".into() }] }),
        value: record_bind(path(&["Theme"]), None),
        on_change: command("go"),
        enabled: None,
    });
    (input, select)
}
