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
    Segment::try_new(name).expect("a std name is a segment")
}

fn fin(value: f64) -> FiniteF64 {
    FiniteF64::try_new(value).expect("finite")
}

fn non_neg(value: f64) -> NonNegF64 {
    NonNegF64::try_new(value).expect("non-negative")
}

fn val_f64(value: f64) -> ValFiniteF64 {
    ValFiniteF64::Const(ValFiniteF64Const { value: fin(value) })
}

fn px(value: f64) -> DimensionVal {
    DimensionVal::Px(DimensionValPx { value: val_f64(value) })
}

fn common(id: &str) -> NodeCommon {
    NodeCommon {
        id: id.into(),
        visible: ValBool::Const(ValBoolConst { value: true }),
        opacity: ValOpacity::Const(ValOpacityConst { value: Opacity::try_new(1.0).expect("1.0") }),
        a11y_label: None,
        tooltip: None,
        hit_mode: HitMode::Auto,
        cursor: CursorIcon::Default,
        states: None,
        translate: None,
        z_order: None,
        drag: None,
        selected: None,
        style_class: None,
    }
}

fn text(id: &str, content: ValString, style_token: &str) -> Node {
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
        ellipsis: None,
        spans: None,
    })
}

fn param(name: &str) -> ParamName {
    ParamName { name: name.into() }
}

fn column(id: &str, children: Vec<Node>) -> Node {
    let zero = || px(0.0);
    let auto = || DimensionVal::Auto;
    let size = |width, height| Size2 { width, height };
    let edges = |all: DimensionVal| Edges { top: all.clone(), right: all.clone(), bottom: all.clone(), left: all };
    let style = BoxStyle {
        display: Display::Flex,
        direction: Direction::Column,
        wrap: FlexWrap::NoWrap,
        gap: size(zero(), px(4.0)),
        padding: edges(zero()),
        margin: edges(zero()),
        size: size(auto(), DimensionVal::Content),
        min_size: size(zero(), zero()),
        max_size: size(auto(), auto()),
        position: Position::Relative,
        inset: InsetVal { top: None, right: None, bottom: None, left: None },
        overflow: Overflow::Visible,
        align_items: ItemAlign::Stretch,
        align_self: ItemAlign::Auto,
        align_content: ContentAlign::Start,
        justify_content: ContentAlign::Start,
        grow: non_neg(0.0),
        shrink: non_neg(1.0),
        basis: DimensionVal::Auto,
        grid_columns: vec![],
        grid_rows: vec![],
        grid_auto_flow: GridAutoFlow::Row,
        grid_auto_rows: DimensionVal::Auto,
        grid_auto_fill_min: DimensionVal::Auto,
        grid_column_span: Count::try_new(0).expect("0 >= 0"),
        grid_row_span: Count::try_new(0).expect("0 >= 0"),
    };
    let paint = Paint {
        background: None,
        border: None,
        radii: CornerRadii {
            tl: val_f64(0.0),
            tr: val_f64(0.0),
            br: val_f64(0.0),
            bl: val_f64(0.0),
        },
        shadow: None,
    };
    Node::Box(BoxNode { common: common(id), style, paint, role: Role::Group, children, on_pointer: None, on_wheel: None, tooltip_node: None })
}

fn composition(name: &str, params: &[(&str, ParamKind)], body: Node) -> CompositionDocument {
    CompositionDocument {
        publisher: PUBLISHER.into(),
        name: segment(name),
        version: Version::try_new(1).expect("version 1"),
        params: params.iter().map(|(name, kind)| ParamDecl { name: (*name).into(), kind: *kind }).collect(),
        body,
    }
}

/// A label over a bound value.
fn stat() -> CompositionDocument {
    let label = text("stat-label", ValString::Param(param("label")), "body");
    let value = text("stat-value", ValString::Param(param("value")), "title");
    composition("stat", &[("label", ParamKind::Text), ("value", ParamKind::Bind)], column("stat-root", vec![label, value]))
}

/// A title over the nodes passed for `body`.
fn card() -> CompositionDocument {
    let title = text("card-title", ValString::Param(param("title")), "title");
    let slot = Node::Slot(SlotNode { param: param("body") });
    composition("card", &[("title", ParamKind::Text), ("body", ParamKind::Slot)], column("card-root", vec![title, slot]))
}
