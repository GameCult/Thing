//! `thing.std`: the compositions compiled into core. The port is never asked for this
//! publisher, so no provider can shadow one.

use thing_contract::*;

/// The publisher whose compositions are compiled in.
pub const PUBLISHER: &str = "thing.std";

/// Every compiled-in composition.
pub fn all() -> Vec<CompositionDocument> {
    vec![stat(), card()]
}

pub(super) fn lookup(name: &str, version: Version) -> Option<CompositionDocument> {
    all().into_iter().find(|composition| composition.name.as_str() == name && composition.version == version)
}

fn segment(name: &str) -> Segment {
    Segment::new(name).expect("a std name is a segment")
}

fn common(id: &str) -> NodeCommon {
    NodeCommon { id: NodeId::new(id), visible: BoolSource::Literal(BoolLiteral { value: true }), a11y_label: None, hit_mode: thing_contract::HitMode::Auto }
}

fn text(id: &str, content: TextSource, style_token: &str) -> Node {
    Node::Text(TextNode {
        common: common(id),
        content,
        style_token: style_token.into(),
        wrap: true,
        max_lines: None,
        selectable: false,
        axes: vec![],
        features: vec![],
        palette: None,
    })
}

fn param(name: &str) -> ParamName {
    ParamName { name: name.into() }
}

fn column(id: &str, children: Vec<Node>) -> Node {
    let zero = || Dimension::Px(Scalar { value: 0.0 });
    let auto = || Dimension::Auto;
    let size = |width, height| Size2 { width, height };
    let edges = |all: Dimension| Edges { top: all.clone(), right: all.clone(), bottom: all.clone(), left: all };
    let style = BoxStyle {
        display: Display::Flex,
        direction: Direction::Column,
        wrap: Wrap::NoWrap,
        gap: size(zero(), Dimension::Px(Scalar { value: 4.0 })),
        padding: edges(zero()),
        margin: edges(zero()),
        size: size(auto(), Dimension::Content),
        min_size: size(zero(), zero()),
        max_size: size(auto(), auto()),
        position: Position::Relative,
        inset: edges(auto()),
        overflow: Overflow::Visible,
        align_items: ItemAlign::Stretch,
        align_self: ItemAlign::Auto,
        align_content: ContentAlign::Start,
        justify_content: ContentAlign::Start,
        grow: 0.0,
        shrink: 1.0,
        basis: Dimension::Auto,
        grid_columns: vec![],
        grid_rows: vec![],
        grid_auto_flow: GridAutoFlow::Row,
        grid_auto_rows: Dimension::Auto,
        grid_auto_fill_min: Dimension::Auto,
        grid_column_span: Count::new(0).expect("0 >= 0"),
        grid_row_span: Count::new(0).expect("0 >= 0"),
    };
    let paint = Paint {
        background: None,
        border: None,
        radii: CornerRadii { tl: 0.0, tr: 0.0, br: 0.0, bl: 0.0 },
        shadow: None,
    };
    Node::Box(BoxNode { common: common(id), style, paint, role: Role::Group, children, on_pointer: None, on_wheel: None })
}

fn composition(name: &str, params: &[(&str, ParamKind)], body: Node) -> CompositionDocument {
    CompositionDocument {
        publisher: PUBLISHER.into(),
        name: segment(name),
        version: Version::new(1).expect("version 1"),
        params: params.iter().map(|(name, kind)| ParamDecl { name: (*name).into(), kind: kind.clone() }).collect(),
        body,
    }
}

/// A label over a bound value.
fn stat() -> CompositionDocument {
    let label = text("stat-label", TextSource::Param(param("label")), "caption");
    let value = text("stat-value", TextSource::Param(param("value")), "title");
    composition("stat", &[("label", ParamKind::Text), ("value", ParamKind::Bind)], column("stat-root", vec![label, value]))
}

/// A title over the nodes passed for `body`.
fn card() -> CompositionDocument {
    let title = text("card-title", TextSource::Param(param("title")), "title");
    let slot = Node::Slot(SlotNode { param: param("body") });
    composition("card", &[("title", ParamKind::Text), ("body", ParamKind::Slot)], column("card-root", vec![title, slot]))
}
