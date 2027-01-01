//! Constructors for the values the contract goldens, the fixtures and the other tests share.
//! Every value is built through the crate's public types; no bytes are spelled here.

use thing_contract::*;

pub fn seq(value: i32) -> Seq {
    Seq::try_new(value).unwrap()
}

pub fn ver(value: i64) -> Version {
    Version::try_new(value).unwrap()
}

pub fn count(value: i32) -> Count {
    Count::try_new(value).unwrap()
}

pub fn seg(value: &str) -> Segment {
    Segment::try_new(value).unwrap()
}

pub fn fin(value: f64) -> FiniteF64 {
    FiniteF64::try_new(value).unwrap()
}

pub fn non_neg(value: f64) -> NonNegF64 {
    NonNegF64::try_new(value).unwrap()
}

pub fn opacity(value: f64) -> Opacity {
    Opacity::try_new(value).unwrap()
}

pub fn nid(id: &str) -> String {
    id.to_string()
}

pub fn val_f64(value: f64) -> ValFiniteF64 {
    ValFiniteF64::Const(ValFiniteF64Const { value: fin(value) })
}

pub fn lit_text(value: &str) -> ValString {
    ValString::Const(ValStringConst { value: value.into() })
}

pub fn lit_bool(value: bool) -> ValBool {
    ValBool::Const(ValBoolConst { value })
}

pub fn lit_number(value: f64) -> ValFiniteF64 {
    val_f64(value)
}

pub fn lit_opacity(value: f64) -> ValOpacity {
    ValOpacity::Const(ValOpacityConst { value: opacity(value) })
}

pub fn param(name: &str) -> ParamName {
    ParamName { name: name.into() }
}

pub fn path(names: &[&str]) -> MemberPath {
    MemberPath { steps: names.iter().map(|name| MemberStep::Name(MemberName { name: (*name).into() })).collect() }
}

pub fn record_bind(member: MemberPath, format: Option<Format>) -> Bind {
    Bind {
        source: StateSource::Record(StateRef {
            provider: Some("provider.a".into()),
            schema: "gamecult.thing3.test.v1".into(),
            key: "row-1".into(),
        }),
        member,
        format,
        transform: None,
    }
}

pub fn item_bind(member: MemberPath) -> Bind {
    Bind { source: StateSource::Item, member, format: None, transform: None }
}

pub fn command(id: &str) -> CommandRef {
    CommandRef::Id(CommandIdRef { id: id.into() })
}

pub fn common(id: &str) -> NodeCommon {
    NodeCommon {
        id: nid(id),
        visible: lit_bool(true),
        opacity: lit_opacity(1.0),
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

pub fn px(value: f64) -> DimensionVal {
    DimensionVal::Px(DimensionValPx { value: val_f64(value) })
}

pub fn pct(value: f64) -> DimensionVal {
    DimensionVal::Percent(DimensionValPercent { value: val_f64(value) })
}

pub fn size2(width: DimensionVal, height: DimensionVal) -> Size2 {
    Size2 { width, height }
}

pub fn edges(all: DimensionVal) -> Edges {
    Edges { top: all.clone(), right: all.clone(), bottom: all.clone(), left: all }
}

pub fn inset_none() -> InsetVal {
    InsetVal { top: None, right: None, bottom: None, left: None }
}

pub fn style() -> BoxStyle {
    BoxStyle {
        display: Display::Flex,
        direction: Direction::Column,
        wrap: FlexWrap::NoWrap,
        gap: size2(px(4.0), px(8.0)),
        padding: edges(px(2.0)),
        margin: edges(DimensionVal::Auto),
        size: size2(pct(100.0), DimensionVal::Content),
        min_size: size2(px(0.0), px(0.0)),
        max_size: size2(DimensionVal::Auto, DimensionVal::Auto),
        position: Position::Relative,
        inset: inset_none(),
        overflow: Overflow::Visible,
        align_items: ItemAlign::Stretch,
        align_self: ItemAlign::Auto,
        align_content: ContentAlign::Start,
        justify_content: ContentAlign::SpaceBetween,
        grow: non_neg(1.0),
        shrink: non_neg(0.0),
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

pub fn plain_paint() -> Paint {
    Paint { background: None, border: None, radii: radii(0.0), shadow: None }
}

pub fn rgba_u8(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    Rgba {
        r: Channel::try_new(r).unwrap(),
        g: Channel::try_new(g).unwrap(),
        b: Channel::try_new(b).unwrap(),
        a: Channel::try_new(a).unwrap(),
    }
}

pub fn solid(color: ColorVal) -> FillPaint {
    FillPaint::Solid(SolidFill { color })
}

pub fn radii(r: f64) -> CornerRadii {
    let r = val_f64(r);
    CornerRadii { tl: r.clone(), tr: r.clone(), br: r.clone(), bl: r }
}

pub fn boxed(id: &str, children: Vec<Node>) -> Node {
    Node::Box(BoxNode {
        common: common(id),
        style: style(),
        paint: plain_paint(),
        role: Role::Group,
        children,
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    })
}

pub fn text(id: &str, content: &str) -> Node {
    Node::Text(TextNode {
        common: common(id),
        content: lit_text(content),
        style_token: "body".into(),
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

pub fn path_node(
    id: &str,
    width: f64,
    height: f64,
    ops: Vec<PathOp>,
    cache_key: Option<i64>,
    fill: Option<FillPaint>,
    stroke: Option<StrokeStyle>,
    stroke_paint: Option<FillPaint>,
    shadow: Option<DropShadow>,
) -> Node {
    Node::Path(PathNode {
        common: common(id),
        width: non_neg(width),
        height: non_neg(height),
        ops,
        cache_key,
        fill,
        stroke,
        stroke_paint,
        shadow,
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    })
}

pub fn invocation() -> CommandInvocation {
    CommandInvocation {
        invocation_id: "3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b".into(),
        surface_key: "thing:surface:provider.a.main".into(),
        surface_version: ver(7),
        command: "go".into(),
        payload: RecordPayload { schema: "gamecult.thing3.test.go.v1".into(), bytes: vec![0x91, 0x01, 0xff, 0x00] },
        captured: vec![
            CapturedInput { node: nid("name-input"), value: InputValue::Text(TextValue { value: "Ada".into() }) },
            CapturedInput { node: nid("level"), value: InputValue::Number(NumberValue { value: fin(0.75) }) },
            CapturedInput { node: nid("flag"), value: InputValue::Bool(BoolValue { value: true }) },
            CapturedInput { node: nid("pick"), value: InputValue::Choice(ChoiceValue { value: "a".into() }) },
        ],
        client: "renderer.web".into(),
        issued_at: "2026-01-01T00:00:00Z".into(),
        delegation: Some("delegate-1".into()),
        source: nid("go-button"),
        items: vec!["outer".into(), "inner".into()],
        arg: None,
    }
}
