use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use cultcache_rs::{
    CultCache, CultCacheEnvelope, CultCacheRegistry, DatabaseEntry, SchemaCatalogMember,
    decode_payload,
};
use serde::Deserialize;
use serde::de::value::{Error as ValueError, F64Deserializer, I32Deserializer, StringDeserializer};
use thing_contract::*;

const CANARY: &str = "CANARY-thing3-9d41c7e0";

fn vectors_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../contracts/thing3/vectors")
}

fn parity_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../contracts/thing3/parity")
}

fn common_full(id: &str, cursor: CursorIcon, hit_mode: HitMode) -> NodeCommon {
    NodeCommon {
        id: id.into(),
        visible: ValBool::Const(ValBoolConst { value: true }),
        opacity: ValOpacity::Const(ValOpacityConst { value: Opacity::try_new(0.95).unwrap() }),
        a11y_label: Some(ValString::Const(ValStringConst { value: format!("a11y:{id}") })),
        tooltip: Some(ValString::Bind(Bind {
            source: StateSource::Record(StateRef {
                provider: Some("ygg.dash".into()),
                schema: "ygg.metrics.v1".into(),
                key: "metrics:main".into(),
            }),
            member: MemberPath {
                steps: vec![MemberStep::Name(MemberName { name: "summary".into() })],
            },
            format: None,
            transform: None,
        })),
        hit_mode,
        cursor,
        states: Some(InteractionStyles {
            hover: Some(StyleOverride {
                background: Some(StaticFillPaint::Solid(StaticSolidFill {
                    color: ColorRef::Rgba(Rgba {
                        r: Channel::try_new(30).unwrap(),
                        g: Channel::try_new(40).unwrap(),
                        b: Channel::try_new(60).unwrap(),
                        a: Channel::try_new(255).unwrap(),
                    }),
                })),
                border: Some(StaticBorder {
                    fill: StaticFillPaint::Solid(StaticSolidFill {
                        color: ColorRef::Token(ThemeToken { name: "thing.accent".into() }),
                    }),
                    width: NonNegF64::try_new(1.5).unwrap(),
                }),
                radii: Some(StaticCornerRadii {
                    tl: NonNegF64::try_new(4.0).unwrap(),
                    tr: NonNegF64::try_new(4.0).unwrap(),
                    br: NonNegF64::try_new(4.0).unwrap(),
                    bl: NonNegF64::try_new(4.0).unwrap(),
                }),
                shadow: Some(StaticDropShadow {
                    offset_x: FiniteF64::try_new(0.0).unwrap(),
                    offset_y: FiniteF64::try_new(2.0).unwrap(),
                    blur_px: NonNegF64::try_new(8.0).unwrap(),
                    color: ColorRef::Rgba(Rgba {
                        r: Channel::try_new(0).unwrap(),
                        g: Channel::try_new(0).unwrap(),
                        b: Channel::try_new(0).unwrap(),
                        a: Channel::try_new(128).unwrap(),
                    }),
                }),
                opacity: Some(Opacity::try_new(0.85).unwrap()),
                text_color: Some(ColorRef::Token(ThemeToken { name: "thing.text.hover".into() })),
                path_fill: Some(StaticFillPaint::Solid(StaticSolidFill {
                    color: ColorRef::Rgba(Rgba {
                        r: Channel::try_new(255).unwrap(),
                        g: Channel::try_new(200).unwrap(),
                        b: Channel::try_new(80).unwrap(),
                        a: Channel::try_new(255).unwrap(),
                    }),
                })),
                path_stroke_paint: Some(StaticFillPaint::Solid(StaticSolidFill {
                    color: ColorRef::Token(ThemeToken { name: "thing.stroke.hover".into() }),
                })),
                cursor: Some(CursorIcon::Grabbing),
            }),
            active: Some(StyleOverride {
                background: None,
                border: None,
                radii: None,
                shadow: None,
                opacity: Some(Opacity::try_new(0.75).unwrap()),
                text_color: None,
                path_fill: None,
                path_stroke_paint: None,
                cursor: Some(CursorIcon::Pointer),
            }),
            focus: Some(StyleOverride {
                background: None,
                border: None,
                radii: None,
                shadow: None,
                opacity: None,
                text_color: Some(ColorRef::Rgba(Rgba {
                    r: Channel::try_new(240).unwrap(),
                    g: Channel::try_new(240).unwrap(),
                    b: Channel::try_new(255).unwrap(),
                    a: Channel::try_new(255).unwrap(),
                })),
                path_fill: None,
                path_stroke_paint: None,
                cursor: None,
            }),
            disabled: Some(StyleOverride {
                background: None,
                border: None,
                radii: None,
                shadow: None,
                opacity: Some(Opacity::try_new(0.4).unwrap()),
                text_color: None,
                path_fill: None,
                path_stroke_paint: None,
                cursor: Some(CursorIcon::NotAllowed),
            }),
            drag_over: Some(StyleOverride {
                background: Some(StaticFillPaint::Gradient(StaticGradient {
                    gradient_kind: GradientKind::Linear(LinearGradient {
                        start_x: FiniteF64::try_new(0.0).unwrap(),
                        start_y: FiniteF64::try_new(0.0).unwrap(),
                        end_x: FiniteF64::try_new(1.0).unwrap(),
                        end_y: FiniteF64::try_new(1.0).unwrap(),
                        units: None,
                    }),
                    stops: vec![
                        StaticGradientStop {
                            offset: FiniteF64::try_new(0.0).unwrap(),
                            color: ColorRef::Token(ThemeToken { name: "thing.drag.0".into() }),
                        },
                        StaticGradientStop {
                            offset: FiniteF64::try_new(1.0).unwrap(),
                            color: ColorRef::Token(ThemeToken { name: "thing.drag.1".into() }),
                        },
                    ],
                })),
                border: None,
                radii: None,
                shadow: None,
                opacity: None,
                text_color: None,
                path_fill: None,
                path_stroke_paint: None,
                cursor: Some(CursorIcon::Move),
            }),
            dragging: None,
            selected: None,
        }),
        translate: None,
        z_order: None,
        drag: None,
        selected: None,
        style_class: None,
    }
}

fn common_min(id: &str) -> NodeCommon {
    NodeCommon {
        id: id.into(),
        visible: ValBool::Const(ValBoolConst { value: true }),
        opacity: ValOpacity::Const(ValOpacityConst { value: Opacity::try_new(1.0).unwrap() }),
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

fn sample_bind(field: &str) -> Bind {
    Bind {
        source: StateSource::Record(StateRef {
            provider: None,
            schema: "ygg.metrics.v1".into(),
            key: "metrics:main".into(),
        }),
        member: MemberPath {
            steps: vec![
                MemberStep::Name(MemberName { name: field.into() }),
                MemberStep::Index(MemberIndex { index: Count::try_new(0).unwrap() }),
            ],
        },
        format: Some(Format::Number(NumberFormat {
            precision: Count::try_new(2).unwrap(),
            percent: false,
            unit: Some("%".into()),
        })),
        transform: None,
    }
}

fn dim_px(v: f64) -> DimensionVal {
    DimensionVal::Px(DimensionValPx {
        value: ValFiniteF64::Const(ValFiniteF64Const {
            value: FiniteF64::try_new(v).unwrap(),
        }),
    })
}

fn size_auto() -> Size2 {
    Size2 { width: DimensionVal::Auto, height: DimensionVal::Auto }
}

fn edges_zero() -> Edges {
    Edges { top: dim_px(0.0), right: dim_px(0.0), bottom: dim_px(0.0), left: dim_px(0.0) }
}

fn box_style_default() -> BoxStyle {
    BoxStyle {
        display: Display::Flex,
        direction: Direction::Column,
        wrap: FlexWrap::NoWrap,
        gap: Size2 { width: dim_px(8.0), height: dim_px(8.0) },
        padding: edges_zero(),
        margin: edges_zero(),
        size: size_auto(),
        min_size: size_auto(),
        max_size: size_auto(),
        position: Position::Relative,
        inset: InsetVal {
            top: Some(DimensionVal::Px(DimensionValPx {
                value: ValFiniteF64::Bind(sample_bind("y")),
            })),
            right: None,
            bottom: None,
            left: Some(DimensionVal::Percent(DimensionValPercent {
                value: ValFiniteF64::Const(ValFiniteF64Const {
                    value: FiniteF64::try_new(-12.5).unwrap(),
                }),
            })),
        },
        overflow: Overflow::Clip,
        align_items: ItemAlign::Stretch,
        align_self: ItemAlign::Auto,
        align_content: ContentAlign::Start,
        justify_content: ContentAlign::SpaceBetween,
        grow: NonNegF64::try_new(1.0).unwrap(),
        shrink: NonNegF64::try_new(0.0).unwrap(),
        basis: DimensionVal::Content,
        grid_columns: vec![DimensionVal::Fr(DimensionValFr {
            value: ValFiniteF64::Const(ValFiniteF64Const {
                value: FiniteF64::try_new(1.0).unwrap(),
            }),
        })],
        grid_rows: vec![],
        grid_auto_flow: GridAutoFlow::Row,
        grid_auto_rows: DimensionVal::Auto,
        grid_auto_fill_min: DimensionVal::Auto,
        grid_column_span: Count::try_new(1).unwrap(),
        grid_row_span: Count::try_new(1).unwrap(),
    }
}

fn paint_default() -> Paint {
    Paint {
        background: Some(FillPaint::Gradient(Gradient {
            gradient_kind: GradientKind::Radial(RadialGradient {
                cx: FiniteF64::try_new(0.5).unwrap(),
                cy: FiniteF64::try_new(0.5).unwrap(),
                radius: NonNegF64::try_new(1.0).unwrap(),
                units: None,
            }),
            stops: vec![
                GradientStop {
                    offset: FiniteF64::try_new(0.0).unwrap(),
                    color: ColorVal::Token(ThemeToken { name: "thing.bg.0".into() }),
                },
                GradientStop {
                    offset: FiniteF64::try_new(1.0).unwrap(),
                    color: ColorVal::Bind(sample_bind("accent")),
                },
            ],
        })),
        border: Some(Border {
            fill: FillPaint::Solid(SolidFill {
                color: ColorVal::Rgba(Rgba {
                    r: Channel::try_new(80).unwrap(),
                    g: Channel::try_new(90).unwrap(),
                    b: Channel::try_new(120).unwrap(),
                    a: Channel::try_new(255).unwrap(),
                }),
            }),
            width: ValFiniteF64::Const(ValFiniteF64Const {
                value: FiniteF64::try_new(1.0).unwrap(),
            }),
        }),
        radii: CornerRadii {
            tl: ValFiniteF64::Const(ValFiniteF64Const { value: FiniteF64::try_new(8.0).unwrap() }),
            tr: ValFiniteF64::Const(ValFiniteF64Const { value: FiniteF64::try_new(8.0).unwrap() }),
            br: ValFiniteF64::Const(ValFiniteF64Const { value: FiniteF64::try_new(8.0).unwrap() }),
            bl: ValFiniteF64::Const(ValFiniteF64Const { value: FiniteF64::try_new(8.0).unwrap() }),
        },
        shadow: Some(DropShadow {
            offset_x: ValFiniteF64::Const(ValFiniteF64Const { value: FiniteF64::try_new(0.0).unwrap() }),
            offset_y: ValFiniteF64::Const(ValFiniteF64Const { value: FiniteF64::try_new(4.0).unwrap() }),
            blur_px: ValFiniteF64::Const(ValFiniteF64Const { value: FiniteF64::try_new(12.0).unwrap() }),
            color: ColorVal::Rgba(Rgba {
                r: Channel::try_new(0).unwrap(),
                g: Channel::try_new(0).unwrap(),
                b: Channel::try_new(0).unwrap(),
                a: Channel::try_new(100).unwrap(),
            }),
        }),
    }
}

fn canonical_surface() -> SurfaceDocument {
    let cmd_id = CommandRef::Id(CommandIdRef { id: "act".into() });
    let path_node = Node::Path(PathNode {
        common: common_full("gauge", CursorIcon::Crosshair, HitMode::Ignore),
        width: NonNegF64::try_new(120.0).unwrap(),
        height: NonNegF64::try_new(120.0).unwrap(),
        ops: vec![
            PathOp::MoveTo(PathMoveTo { x: FiniteF64::try_new(0.0).unwrap(), y: FiniteF64::try_new(0.0).unwrap() }),
            PathOp::LineTo(PathLineTo { x: FiniteF64::try_new(10.0).unwrap(), y: FiniteF64::try_new(10.0).unwrap() }),
            PathOp::QuadTo(PathQuadTo {
                cx: FiniteF64::try_new(20.0).unwrap(),
                cy: FiniteF64::try_new(0.0).unwrap(),
                x: FiniteF64::try_new(30.0).unwrap(),
                y: FiniteF64::try_new(10.0).unwrap(),
            }),
            PathOp::CubicTo(PathCubicTo {
                c1x: FiniteF64::try_new(10.0).unwrap(),
                c1y: FiniteF64::try_new(20.0).unwrap(),
                c2x: FiniteF64::try_new(20.0).unwrap(),
                c2y: FiniteF64::try_new(20.0).unwrap(),
                x: FiniteF64::try_new(30.0).unwrap(),
                y: FiniteF64::try_new(30.0).unwrap(),
            }),
            PathOp::Close,
            PathOp::Line(PathLine {
                x0: FiniteF64::try_new(0.0).unwrap(),
                y0: FiniteF64::try_new(50.0).unwrap(),
                w0: NonNegF64::try_new(2.0).unwrap(),
                x1: FiniteF64::try_new(100.0).unwrap(),
                y1: FiniteF64::try_new(50.0).unwrap(),
                w1: NonNegF64::try_new(2.0).unwrap(),
                cap: StrokeCap::Round,
            }),
            PathOp::Rect(PathRect {
                x: FiniteF64::try_new(4.0).unwrap(),
                y: FiniteF64::try_new(4.0).unwrap(),
                w: NonNegF64::try_new(20.0).unwrap(),
                h: NonNegF64::try_new(10.0).unwrap(),
                stroke_width: Some(NonNegF64::try_new(1.0).unwrap()),
            }),
            PathOp::Circle(PathCircle {
                cx: FiniteF64::try_new(60.0).unwrap(),
                cy: FiniteF64::try_new(60.0).unwrap(),
                r: NonNegF64::try_new(24.0).unwrap(),
                stroke_width: None,
            }),
            PathOp::RoundedRect(PathRoundedRect {
                x: FiniteF64::try_new(10.0).unwrap(),
                y: FiniteF64::try_new(10.0).unwrap(),
                w: NonNegF64::try_new(40.0).unwrap(),
                h: NonNegF64::try_new(20.0).unwrap(),
                radii: CornerRadii {
                    tl: ValFiniteF64::Const(ValFiniteF64Const { value: FiniteF64::try_new(4.0).unwrap() }),
                    tr: ValFiniteF64::Const(ValFiniteF64Const { value: FiniteF64::try_new(4.0).unwrap() }),
                    br: ValFiniteF64::Const(ValFiniteF64Const { value: FiniteF64::try_new(4.0).unwrap() }),
                    bl: ValFiniteF64::Const(ValFiniteF64Const { value: FiniteF64::try_new(4.0).unwrap() }),
                },
                stroke_width: None,
            }),
            PathOp::Arc(PathArc {
                cx: FiniteF64::try_new(60.0).unwrap(),
                cy: FiniteF64::try_new(60.0).unwrap(),
                radius: NonNegF64::try_new(42.0).unwrap(),
                start_rad: FiniteF64::try_new(-1.5707963267948966).unwrap(),
                end_rad: ValFiniteF64::Bind(sample_bind("arc_end")),
                stroke_width: Some(ValFiniteF64::Const(ValFiniteF64Const {
                    value: FiniteF64::try_new(6.0).unwrap(),
                })),
            }),
        ],
        cache_key: None,
        fill: Some(FillPaint::Solid(SolidFill {
            color: ColorVal::Rgba(Rgba {
                r: Channel::try_new(16).unwrap(),
                g: Channel::try_new(24).unwrap(),
                b: Channel::try_new(48).unwrap(),
                a: Channel::try_new(200).unwrap(),
            }),
        })),
        stroke: Some(StrokeStyle {
            width: NonNegF64::try_new(3.0).unwrap(),
            cap: StrokeCap::Round,
            join: StrokeJoin::Miter,
            miter_limit: FiniteF64::try_new(4.0).unwrap(),
        }),
        stroke_paint: Some(FillPaint::Solid(SolidFill {
            color: ColorVal::Token(ThemeToken { name: "thing.gauge.stroke".into() }),
        })),
        shadow: None,
        on_pointer: Some(cmd_id.clone()),
        on_wheel: None,
        tooltip_node: None,
    });

    let root = Node::Box(BoxNode {
        common: common_full("root", CursorIcon::Grab, HitMode::DropTarget),
        style: box_style_default(),
        paint: paint_default(),
        role: Role::Region,
        children: vec![
            Node::Text(TextNode {
                common: common_min("title"),
                content: ValString::Bind(sample_bind("title")),
                style_token: "thing.heading".into(),
                wrap: true,
                max_lines: Some(Count::try_new(2).unwrap()),
                selectable: false,
                axes: vec![FontAxis {
                    tag: FontTag::try_new("wght").unwrap(),
                    value: FiniteF64::try_new(600.0).unwrap(),
                }],
                features: vec![FontFeature {
                    tag: FontTag::try_new("tnum").unwrap(),
                    value: Count::try_new(1).unwrap(),
                    start: Count::try_new(0).unwrap(),
                    end: None,
                }],
                palette: Some(Count::try_new(0).unwrap()),
                ellipsis: None,
                spans: None,
            }),
            Node::Image(ImageNode {
                common: common_min("img"),
                catalog: "icons".into(),
                asset: "logo".into(),
                fit: ImageFit::Contain,
                alt: ValString::Const(ValStringConst { value: "Logo".into() }),
                tooltip_node: None,
            }),
            Node::Button(ButtonNode {
                common: common_min("btn"),
                content: vec![Node::Text(TextNode {
                    common: common_min("btn_lbl"),
                    content: ValString::Const(ValStringConst { value: "Run".into() }),
                    style_token: "thing.button".into(),
                    wrap: false,
                    max_lines: None,
                    selectable: false,
                    axes: vec![],
                    features: vec![],
                    palette: None,
                    ellipsis: None,
                    spans: None,
                })],
                on_activate: cmd_id.clone(),
                enabled: ValBool::Const(ValBoolConst { value: true }),
                active: Some(ValBool::Bind(sample_bind("active"))),
                tooltip_node: None,
                arg: None,
            }),
            Node::Toggle(ToggleNode {
                common: common_min("tog"),
                checked: ValBool::Bind(sample_bind("enabled")),
                on_change: cmd_id.clone(),
                enabled: None,
            }),
            Node::Slider(SliderNode {
                common: common_min("sld"),
                min: FiniteF64::try_new(0.0).unwrap(),
                max: FiniteF64::try_new(100.0).unwrap(),
                step: NonNegF64::try_new(0.5).unwrap(),
                value: ValFiniteF64::Bind(sample_bind("slider")),
                commit: cmd_id.clone(),
                on_scrub: None,
                enabled: None,
            }),
            Node::TextInput(TextInputNode {
                common: common_min("inp"),
                multiline: false,
                input_kind: InputKind::Text,
                placeholder: ValString::Const(ValStringConst { value: "Search".into() }),
                initial: ValString::Const(ValStringConst { value: "".into() }),
                submit: cmd_id.clone(),
                on_change: None,
                enabled: None,
                read_only: None,
                max_length: None,
            }),
            Node::Select(SelectNode {
                common: common_min("sel"),
                options: OptionList::Literal(LiteralOptions {
                    options: vec![SelectOption { value: "a".into(), label: "Alpha".into() }],
                }),
                value: sample_bind("choice"),
                on_change: cmd_id.clone(),
                enabled: None,
            }),
            Node::Repeat(RepeatNode {
                common: common_min("rep"),
                collection: CollectionSource::Records(RecordsSource {
                    provider: None,
                    schema: "ygg.row.v1".into(),
                    key_prefix: "row:".into(),
                }),
                key_member: MemberPath {
                    steps: vec![MemberStep::Name(MemberName { name: "id".into() })],
                },
                template: Box::new(Node::Text(TextNode {
                    common: common_min("rep_item"),
                    content: ValString::Bind(Bind {
                        source: StateSource::Item,
                        member: MemberPath {
                            steps: vec![MemberStep::Name(MemberName { name: "name".into() })],
                        },
                        format: Some(Format::Duration),
                        transform: None,
                    }),
                    style_token: "thing.body".into(),
                    wrap: false,
                    max_lines: None,
                    selectable: false,
                    axes: vec![],
                    features: vec![],
                    palette: None,
                    ellipsis: None,
                    spans: None,
                })),
            }),
            Node::Overlay(OverlayNode {
                common: common_min("ovl"),
                anchor: Anchor::Node(AnchorNode { node: "btn".into() }),
                modal: true,
                dismiss: cmd_id.clone(),
                children: vec![],
            }),
            Node::Plot(PlotNode {
                common: common_min("plt"),
                series: sample_bind("series"),
                mark: PlotMark::Area,
                x_min: Some(FiniteF64::try_new(0.0).unwrap()),
                x_max: Some(FiniteF64::try_new(60.0).unwrap()),
                y_min: None,
                y_max: None,
                width: Some(dim_px(200.0)),
                height: Some(DimensionVal::Percent(DimensionValPercent {
                    value: ValFiniteF64::Const(ValFiniteF64Const {
                        value: FiniteF64::try_new(100.0).unwrap(),
                    }),
                })),
                on_pointer: None,
                on_wheel: Some(cmd_id.clone()),
                stroke_paint: None,
                fill_paint: None,
                stroke_width: None,
                glow: None,
                guide_color: None,
                peak_marker: None,
                extra_series: None,
            }),
            Node::Embed(EmbedNode {
                common: common_min("emb"),
                slot_kind: "viewport3d".into(),
                slot_id: "scene".into(),
                width: NonNegF64::try_new(320.0).unwrap(),
                height: NonNegF64::try_new(240.0).unwrap(),
            }),
            Node::Use(UseNode {
                common: common_min("use_card"),
                composition: CompositionRef {
                    publisher: "ygg.dash".into(),
                    name: Segment::try_new("card").unwrap(),
                    version: Version::try_new(1).unwrap(),
                },
                args: vec![
                    Arg { name: "t".into(), value: Box::new(ArgValue::Text(TextArg { value: "hi".into() })) },
                    Arg { name: "n".into(), value: Box::new(ArgValue::Number(NumberArg { value: FiniteF64::try_new(42.0).unwrap() })) },
                    Arg { name: "b".into(), value: Box::new(ArgValue::Bool(BoolArg { value: true })) },
                    Arg { name: "d".into(), value: Box::new(ArgValue::Bind(sample_bind("bound"))) },
                    Arg {
                        name: "c".into(),
                        value: Box::new(ArgValue::Collection(CollectionArg {
                            source: CollectionSource::Member(sample_bind("list")),
                        })),
                    },
                    Arg { name: "cmd".into(), value: Box::new(ArgValue::Command(CommandArg { command: cmd_id.clone() })) },
                    Arg { name: "slot".into(), value: Box::new(ArgValue::Slot(SlotArg { nodes: vec![] })) },
                    Arg {
                        name: "col".into(),
                        value: Box::new(ArgValue::Color(ColorArg {
                            value: ColorRef::Token(ThemeToken { name: "thing.accent".into() }),
                        })),
                    },
                    Arg { name: "dim".into(), value: Box::new(ArgValue::Dimension(DimensionArg { value: dim_px(16.0) })) },
                    Arg { name: "op".into(), value: Box::new(ArgValue::Opacity(OpacityArg { value: Opacity::try_new(0.75).unwrap() })) },
                ],
            }),
            path_node,
        ],
        on_pointer: Some(cmd_id),
        on_wheel: None,
        tooltip_node: None,
    });

    SurfaceDocument {
        provider_id: "ygg.dash".into(),
        label: Segment::try_new("main").unwrap(),
        version: Version::try_new(3).unwrap(),
        title: "Thing 3 Parity Surface".into(),
        root,
        commands: vec![CommandDecl {
            id: "act".into(),
            payload_schema: EMPTY_PAYLOAD_SCHEMA.into(),
            captures: vec!["inp".into()],
            confirm: Some("Proceed?".into()),
        }],
        shortcuts: vec![
            ShortcutDecl {
                key: ShortcutKey::Space,
                modifiers: KeyModifiers::NONE,
                command: "act".into(),
                allow_repeat: false,
            },
            ShortcutDecl {
                key: ShortcutKey::F(FunctionKey { number: FunctionKeyNumber::try_new(12).unwrap() }),
                modifiers: KeyModifiers { shift: true, ctrl: true, alt: false, meta: false },
                command: "act".into(),
                allow_repeat: true,
            },
            ShortcutDecl {
                key: ShortcutKey::Char(ShortcutKeyChar { ch: CharKey::try_new("k").unwrap() }),
                modifiers: KeyModifiers::NONE,
                command: "act".into(),
                allow_repeat: false,
            },
        ],
        styles: None,
    }
}

fn canonical_composition() -> CompositionDocument {
    CompositionDocument {
        publisher: "ygg.dash".into(),
        name: Segment::try_new("card").unwrap(),
        version: Version::try_new(1).unwrap(),
        params: vec![
            ParamDecl { name: "t".into(), kind: ParamKind::Text },
            ParamDecl { name: "n".into(), kind: ParamKind::Number },
            ParamDecl { name: "b".into(), kind: ParamKind::Bool },
            ParamDecl { name: "d".into(), kind: ParamKind::Bind },
            ParamDecl { name: "c".into(), kind: ParamKind::Collection },
            ParamDecl { name: "cmd".into(), kind: ParamKind::Command },
            ParamDecl { name: "slot".into(), kind: ParamKind::Slot },
            ParamDecl { name: "col".into(), kind: ParamKind::Color },
            ParamDecl { name: "dim".into(), kind: ParamKind::Dimension },
            ParamDecl { name: "op".into(), kind: ParamKind::Opacity },
        ],
        body: Node::Box(BoxNode {
            common: NodeCommon {
                id: "comp_root".into(),
                visible: ValBool::Param(ParamName { name: "b".into() }),
                opacity: ValOpacity::Param(ParamName { name: "op".into() }),
                a11y_label: None,
                tooltip: Some(ValString::Param(ParamName { name: "t".into() })),
                hit_mode: HitMode::Auto,
                cursor: CursorIcon::NeswResize,
                states: None,
                translate: None,
                z_order: None,
                drag: None,
                selected: None,
                style_class: None,
            },
            style: box_style_default(),
            paint: Paint {
                background: Some(FillPaint::Solid(SolidFill {
                    color: ColorVal::Param(ParamName { name: "col".into() }),
                })),
                border: None,
                radii: CornerRadii {
                    tl: ValFiniteF64::Param(ParamName { name: "n".into() }),
                    tr: ValFiniteF64::Const(ValFiniteF64Const { value: FiniteF64::try_new(0.0).unwrap() }),
                    br: ValFiniteF64::Const(ValFiniteF64Const { value: FiniteF64::try_new(0.0).unwrap() }),
                    bl: ValFiniteF64::Const(ValFiniteF64Const { value: FiniteF64::try_new(0.0).unwrap() }),
                },
                shadow: None,
            },
            role: Role::Group,
            children: vec![Node::Slot(SlotNode { param: ParamName { name: "slot".into() } })],
            on_pointer: Some(CommandRef::Param(ParamName { name: "cmd".into() })),
            on_wheel: None,
            tooltip_node: None,
        }),
    }
}

fn canonical_invocation() -> CommandInvocation {
    CommandInvocation {
        invocation_id: "3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b".into(),
        surface_key: "thing:surface:ygg.dash.main".into(),
        surface_version: Version::try_new(3).unwrap(),
        command: "act".into(),
        payload: RecordPayload {
            schema: EMPTY_PAYLOAD_SCHEMA.into(),
            bytes: vec![0x90],
        },
        captured: vec![
            CapturedInput { node: "t".into(), value: InputValue::Text(TextValue { value: "hi".into() }) },
            CapturedInput { node: "n".into(), value: InputValue::Number(NumberValue { value: FiniteF64::try_new(1.5).unwrap() }) },
            CapturedInput { node: "b".into(), value: InputValue::Bool(BoolValue { value: true }) },
            CapturedInput { node: "c".into(), value: InputValue::Choice(ChoiceValue { value: "a".into() }) },
        ],
        client: "native-host".into(),
        issued_at: "2026-12-31T17:00:00Z".into(),
        delegation: Some("delegate.ops".into()),
        source: "btn".into(),
        items: vec!["row-0".into(), "row-1".into()],
        arg: None,
    }
}

fn canonical_result() -> CommandResult {
    let inv = canonical_invocation();
    CommandResult::completed(
        &inv,
        Seq::try_new(2).unwrap(),
        Some(Version::try_new(3).unwrap()),
        true,
        Some(Effect::OpenExternal(OpenExternalEffect {
            url: "https://eureka.gamecult.org/".into(),
            resume: CommandRef::Id(CommandIdRef { id: "resumed".into() }),
        })),
    )
}

fn canonical_asset_catalog() -> AssetCatalog {
    AssetCatalog {
        provider_id: "ygg.dash".into(),
        catalog_id: Segment::try_new("icons").unwrap(),
        version: Version::try_new(1).unwrap(),
        assets: vec![AssetEntry {
            id: "logo".into(),
            media_type: "image/png".into(),
            uri: "https://assets.gamecult.org/logo.png".into(),
            width: Count::try_new(64).unwrap(),
            height: Count::try_new(64).unwrap(),
        }],
    }
}

fn canonical_widget_manifest() -> WidgetManifest {
    WidgetManifest::new("ygg.dash", "Yggdrasil Dashboard")
        .add_widget("traffic", "Website Traffic", "thing:surface:ygg.dash.traffic", WidgetSpan::s2x2(), 0)
        .unwrap()
        .add_widget("host", "Host & Services", "thing:surface:ygg.dash.host", WidgetSpan::s1x1(), 1)
        .unwrap()
        .allow_modal("thing:surface:ygg.dash.inspector")
        .unwrap()
}

fn assert_copy_eq_hash<T: Copy + Eq + Hash + std::fmt::Debug>(a: T, b: T) {
    assert_eq!(a, b);
    let mut ha = DefaultHasher::new();
    let mut hb = DefaultHasher::new();
    a.hash(&mut ha);
    b.hash(&mut hb);
    assert_eq!(ha.finish(), hb.finish());
}

#[test]
fn vectors_encode_and_decode_byte_identical() {
    let surface = canonical_surface();
    let comp = canonical_composition();
    let inv = canonical_invocation();
    let res = canonical_result();
    let cat = canonical_asset_catalog();
    let wm = canonical_widget_manifest();

    let s_bytes = wire::encode_surface(&surface).unwrap().1;
    let c_bytes = wire::encode_composition(&comp).unwrap().1;
    let i_bytes = wire::encode_invocation(&inv).unwrap().1;
    let r_bytes = wire::encode_result(&res).unwrap().1;
    let a_bytes = wire::encode_asset_catalog(&cat).unwrap().1;
    let w_bytes = wm.encode_payload().unwrap();

    if std::env::var("THING3_VECTORS_WRITE").as_deref() == Ok("1") {
        std::fs::create_dir_all(vectors_dir()).unwrap();
        std::fs::write(vectors_dir().join("surface.msgpack"), &s_bytes).unwrap();
        std::fs::write(vectors_dir().join("composition.msgpack"), &c_bytes).unwrap();
        std::fs::write(vectors_dir().join("invocation.msgpack"), &i_bytes).unwrap();
        std::fs::write(vectors_dir().join("result.msgpack"), &r_bytes).unwrap();
        std::fs::write(vectors_dir().join("asset_catalog.msgpack"), &a_bytes).unwrap();
        std::fs::write(vectors_dir().join("widget_manifest.msgpack"), &w_bytes).unwrap();
    }

    assert_eq!(s_bytes, std::fs::read(vectors_dir().join("surface.msgpack")).unwrap());
    assert_eq!(c_bytes, std::fs::read(vectors_dir().join("composition.msgpack")).unwrap());
    assert_eq!(i_bytes, std::fs::read(vectors_dir().join("invocation.msgpack")).unwrap());
    assert_eq!(r_bytes, std::fs::read(vectors_dir().join("result.msgpack")).unwrap());
    assert_eq!(a_bytes, std::fs::read(vectors_dir().join("asset_catalog.msgpack")).unwrap());
    assert_eq!(w_bytes, std::fs::read(vectors_dir().join("widget_manifest.msgpack")).unwrap());

    assert_eq!(decode_payload::<SurfaceDocument>(&s_bytes).unwrap(), surface);
    assert_eq!(decode_payload::<CompositionDocument>(&c_bytes).unwrap(), comp);
    assert_eq!(wire::decode_invocation(&i_bytes).unwrap(), inv);
    assert_eq!(wire::decode_result(&r_bytes).unwrap(), res);
    assert_eq!(decode_payload::<AssetCatalog>(&a_bytes).unwrap(), cat);
    let decoded_wm = decode_widget_manifest(&w_bytes).unwrap();
    assert_eq!(decoded_wm, wm);
    validate_widget_manifest("ygg.dash", WIDGET_MANIFEST_KEY, &decoded_wm).unwrap();
}

#[test]
fn cursor_icon_hit_mode_and_rgba_are_copy_eq_hash() {
    assert_copy_eq_hash(CursorIcon::Default, CursorIcon::Default);
    assert_copy_eq_hash(CursorIcon::NwseResize, CursorIcon::NwseResize);
    assert_ne!(CursorIcon::Pointer, CursorIcon::Grab);
    assert_copy_eq_hash(HitMode::DropTarget, HitMode::DropTarget);
    let rgba = Rgba {
        r: Channel::try_new(10).unwrap(),
        g: Channel::try_new(20).unwrap(),
        b: Channel::try_new(30).unwrap(),
        a: Channel::try_new(255).unwrap(),
    };
    assert_copy_eq_hash(rgba, rgba);

    // Exact wire ordinals 0..=11 on CursorIcon
    for (idx, icon) in [
        CursorIcon::Default,
        CursorIcon::Pointer,
        CursorIcon::Text,
        CursorIcon::EwResize,
        CursorIcon::NsResize,
        CursorIcon::Grab,
        CursorIcon::Grabbing,
        CursorIcon::Move,
        CursorIcon::NotAllowed,
        CursorIcon::Crosshair,
        CursorIcon::NeswResize,
        CursorIcon::NwseResize,
    ]
    .into_iter()
    .enumerate()
    {
        let encoded = rmp_serde::to_vec(&icon).unwrap();
        assert_eq!(encoded, vec![0x92, idx as u8, 0x90]);
        assert_eq!(rmp_serde::from_slice::<CursorIcon>(&encoded).unwrap(), icon);
    }
}

#[test]
fn all_eleven_domains_enforce_bounds_on_new_and_deserialize() {
    assert!(Seq::try_new(0).is_err());
    assert!(Seq::deserialize(I32Deserializer::<ValueError>::new(0)).is_err());
    assert_eq!(Seq::first().next().get(), 2);

    assert!(Version::try_new(-1).is_err());
    assert!(Version::try_new(0).is_ok());

    assert!(Count::try_new(-1).is_err());
    assert!(Count::try_new(0).is_ok());

    assert!(Segment::try_new("").is_err());
    assert!(Segment::try_new("a.b").is_err());
    let seg_err = Segment::try_new(format!("{CANARY}.x")).unwrap_err();
    assert!(!seg_err.to_string().contains(CANARY));

    assert!(FontTag::try_new("wgt").is_err());
    assert!(FontTag::try_new("abc\x1f").is_err());
    assert!(FontTag::try_new("wght").is_ok());

    assert!(CharKey::try_new("").is_err());
    assert!(CharKey::try_new("ab").is_err());
    assert!(CharKey::try_new("🎉").is_ok());
    for bad_ch in [" ", "\0", "\n", "\r", "\t", "\x1b", "\x7f", "\u{0085}"] {
        assert!(CharKey::try_new(bad_ch).is_err(), "CharKey should refuse {bad_ch:?}");
        assert!(
            rmp_serde::from_slice::<CharKey>(&rmp_serde::to_vec(&bad_ch).unwrap()).is_err(),
            "CharKey deserialize should refuse {bad_ch:?}"
        );
    }

    assert!(FunctionKeyNumber::try_new(0).is_err());
    assert!(FunctionKeyNumber::try_new(25).is_err());
    assert!(FunctionKeyNumber::try_new(1).is_ok());
    assert!(FunctionKeyNumber::try_new(24).is_ok());
    assert!(rmp_serde::from_slice::<FunctionKeyNumber>(&rmp_serde::to_vec(&0i32).unwrap()).is_err());
    assert!(rmp_serde::from_slice::<FunctionKeyNumber>(&rmp_serde::to_vec(&25i32).unwrap()).is_err());

    assert!(FiniteF64::try_new(f64::NAN).is_err());
    assert!(FiniteF64::try_new(f64::INFINITY).is_err());
    assert!(FiniteF64::deserialize(F64Deserializer::<ValueError>::new(f64::NEG_INFINITY)).is_err());
    assert!(FiniteF64::try_new(-42.5).is_ok());

    assert!(NonNegF64::try_new(-0.001).is_err());
    assert!(NonNegF64::try_new(f64::NAN).is_err());
    assert!(NonNegF64::try_new(0.0).is_ok());

    assert!(Opacity::try_new(-0.1).is_err());
    assert!(Opacity::try_new(1.01).is_err());
    assert!(Opacity::try_new(f64::NAN).is_err());
    assert!(Opacity::try_new(0.0).is_ok());
    assert!(Opacity::try_new(1.0).is_ok());

    assert!(Channel::try_new(255).is_ok());
    assert!(SpanDim::try_new(0).is_err());
    assert!(SpanDim::try_new(7).is_err());
    assert!(SpanDim::try_new(6).is_ok());
    assert!(String::deserialize(StringDeserializer::<ValueError>::new("ok".into())).is_ok());
}

#[test]
fn pointer_wheel_result_and_catalog_members_hold_invariants() {
    let inv = canonical_invocation();
    assert_eq!(inv.record_key(), "thing:invocation:3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b");

    let p = CommandResult::pending(&inv, Seq::first(), "wait");
    assert_eq!(p.record_key(), "thing:result:3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b.1");
    assert!(matches!(p.outcome(), Outcome::Pending(PendingOutcome { message }) if message == "wait"));

    let d = CommandResult::denied(&inv, Seq::first(), "no", Some("btn".into()));
    assert!(matches!(d.outcome(), Outcome::Denied(DeniedOutcome { reason, node: Some(n) }) if reason == "no" && n == "btn"));

    let f = CommandResult::failed(&inv, Seq::first(), "boom");
    assert!(matches!(f.outcome(), Outcome::Failed(FailedOutcome { reason }) if reason == "boom"));

    // CommandResult decode door refuses seq < 1
    let bad_payload = rmp_serde::to_vec(&("inv-1", 0i32, Outcome::Failed(FailedOutcome { reason: CANARY.into() }))).unwrap();
    let err_msg = decode_payload::<CommandResult>(&bad_payload).unwrap_err().to_string();
    assert!(!err_msg.contains(CANARY));

    let mut cache = CultCache::new();
    ThingContract.register_entries(&mut cache).unwrap();
    let env = CultCacheEnvelope {
        key: "thing:result:inv-1.0".into(),
        r#type: CommandResult::TYPE.into(),
        payload: bad_payload,
        stored_at: "2026-12-31T00:00:00Z".into(),
        schema_id: Some(CommandResult::TYPE.into()),
    };
    assert!(cache.put_envelope::<CommandResult>(env).is_err());

    // Pointer, Wheel & Drag auxiliary payloads + schema constants
    assert_eq!(EMPTY_PAYLOAD_SCHEMA, "gamecult.thing3.empty.v1");
    assert_eq!(POINTER_EVENT_SCHEMA, "gamecult.thing3.pointer_event.v1");
    assert_eq!(WHEEL_EVENT_SCHEMA, "gamecult.thing3.wheel_event.v1");
    assert_eq!(DRAG_EVENT_SCHEMA, "gamecult.thing3.drag_event.v1");

    let ptr = PointerEventPayload {
        phase: PointerPhase::Down,
        button: PointerButton::Primary,
        x: FiniteF64::try_new(10.0).unwrap(),
        y: FiniteF64::try_new(20.0).unwrap(),
        local_x: FiniteF64::try_new(5.0).unwrap(),
        local_y: FiniteF64::try_new(6.0).unwrap(),
        width: FiniteF64::try_new(100.0).unwrap(),
        height: FiniteF64::try_new(40.0).unwrap(),
        modifiers: KeyModifiers::NONE,
        surface_x: FiniteF64::try_new(10.0).unwrap(),
        surface_y: FiniteF64::try_new(20.0).unwrap(),
        over_surface: true,
        target: Some(PointerHitTarget {
            node: "drop".into(),
            items: vec!["a".into()],
            x: FiniteF64::try_new(10.0).unwrap(),
            y: FiniteF64::try_new(20.0).unwrap(),
            local_x: FiniteF64::try_new(5.0).unwrap(),
            local_y: FiniteF64::try_new(6.0).unwrap(),
            width: FiniteF64::try_new(100.0).unwrap(),
            height: FiniteF64::try_new(40.0).unwrap(),
        }),
    };
    let rp = wire::encode_pointer_event(&ptr).unwrap();
    assert_eq!(rp.schema, POINTER_EVENT_SCHEMA);
    assert_eq!(wire::decode_pointer_event(&rp).unwrap(), ptr);
    assert!(wire::decode_pointer_event(&RecordPayload { schema: "wrong".into(), bytes: rp.bytes }).is_err());

    let whl = WheelEventPayload {
        x: FiniteF64::try_new(1.0).unwrap(),
        y: FiniteF64::try_new(2.0).unwrap(),
        local_x: FiniteF64::try_new(1.0).unwrap(),
        local_y: FiniteF64::try_new(2.0).unwrap(),
        width: FiniteF64::try_new(50.0).unwrap(),
        height: FiniteF64::try_new(50.0).unwrap(),
        delta_x: FiniteF64::try_new(0.0).unwrap(),
        delta_y: FiniteF64::try_new(-3.0).unwrap(),
        unit: WheelUnit::Lines,
        modifiers: KeyModifiers::NONE,
    };
    let rw = wire::encode_wheel_event(&whl).unwrap();
    assert_eq!(rw.schema, WHEEL_EVENT_SCHEMA);
    assert_eq!(wire::decode_wheel_event(&rw).unwrap(), whl);

    let drg = DragEventPayload {
        phase: DragPhase::Drop,
        payload: "sword_01".into(),
        surface_x: FiniteF64::try_new(120.0).unwrap(),
        surface_y: FiniteF64::try_new(80.0).unwrap(),
        over_surface: true,
        target: Some(PointerHitTarget {
            node: "slot_3".into(),
            items: vec!["3".into()],
            x: FiniteF64::try_new(0.5).unwrap(),
            y: FiniteF64::try_new(0.5).unwrap(),
            local_x: FiniteF64::try_new(16.0).unwrap(),
            local_y: FiniteF64::try_new(16.0).unwrap(),
            width: FiniteF64::try_new(32.0).unwrap(),
            height: FiniteF64::try_new(32.0).unwrap(),
        }),
        modifiers: KeyModifiers::NONE,
    };
    let rd = wire::encode_drag_event(&drg).unwrap();
    assert_eq!(rd.schema, DRAG_EVENT_SCHEMA);
    assert_eq!(wire::decode_drag_event(&rd).unwrap(), drg);
    assert!(wire::decode_drag_event(&RecordPayload { schema: "wrong".into(), bytes: rd.bytes }).is_err());

    // Parity catalog-members.tsv check across all 6 documents
    let tsv = std::fs::read_to_string(parity_dir().join("catalog-members.tsv")).unwrap();
    let actual_rows = [
        (SurfaceDocument::TYPE, SurfaceDocument::SCHEMA_NAME, SurfaceDocument::schema_version(), SurfaceDocument::schema_members()),
        (CompositionDocument::TYPE, CompositionDocument::SCHEMA_NAME, CompositionDocument::schema_version(), CompositionDocument::schema_members()),
        (CommandInvocation::TYPE, CommandInvocation::SCHEMA_NAME, CommandInvocation::schema_version(), CommandInvocation::schema_members()),
        (CommandResult::TYPE, CommandResult::SCHEMA_NAME, CommandResult::schema_version(), CommandResult::schema_members()),
        (AssetCatalog::TYPE, AssetCatalog::SCHEMA_NAME, AssetCatalog::schema_version(), AssetCatalog::schema_members()),
        (WidgetManifest::TYPE, WidgetManifest::SCHEMA_NAME, WidgetManifest::schema_version(), WidgetManifest::schema_members()),
    ];
    let mut rendered = String::from(
        "type_id\tschema\tversion\tslot\tmember_name\ttype_name\tis_reference\tis_many\ttarget_schema_name\tis_name\tindex_alias\n",
    );
    let mut sorted = actual_rows.to_vec();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    for (tid, sch, ver, members) in sorted {
        for SchemaCatalogMember { slot, member_name, type_name, is_reference, is_many, target_schema_name, is_name, index_alias } in members {
            rendered.push_str(&format!(
                "{tid}\t{sch}\t{ver}\t{slot}\t{member_name}\t{type_name}\t{is_reference}\t{is_many}\t{}\t{is_name}\t{}\n",
                target_schema_name.unwrap_or_default(),
                index_alias.unwrap_or_default(),
            ));
        }
    }
    assert_eq!(rendered, tsv);

    // decode_widget_manifest enforces strict 5/5/2 arity matching C# WidgetManifest.DecodePayload
    let extra_manifest = rmp_serde::to_vec(&(
        1i32,
        "ygg.dash",
        "Dash",
        Vec::<(String, String, String, (i32, i32), i32)>::new(),
        Vec::<String>::new(),
        "extra",
    ))
    .unwrap();
    assert!(decode_widget_manifest(&extra_manifest).is_err());

    let extra_desc = rmp_serde::to_vec(&(
        1i32,
        "ygg.dash",
        "Dash",
        vec![("w", "W", "thing:surface:ygg.dash.w", (1i32, 1i32), 0i32, "extra")],
        Vec::<String>::new(),
    ))
    .unwrap();
    assert!(decode_widget_manifest(&extra_desc).is_err());

    let extra_span = rmp_serde::to_vec(&(
        1i32,
        "ygg.dash",
        "Dash",
        vec![("w", "W", "thing:surface:ygg.dash.w", (1i32, 1i32, 1i32), 0i32)],
        Vec::<String>::new(),
    ))
    .unwrap();
    assert!(decode_widget_manifest(&extra_span).is_err());

    let short_manifest = rmp_serde::to_vec(&(
        1i32,
        "ygg.dash",
        "Dash",
        Vec::<(String, String, String, (i32, i32), i32)>::new(),
    ))
    .unwrap();
    assert!(decode_widget_manifest(&short_manifest).is_err());

    let mut deep_257 = vec![0x91u8; 257];
    deep_257.push(0xc0);
    assert!(decode_widget_manifest(&deep_257).is_err());
}

fn decode_hex(hex: &str) -> Vec<u8> {
    assert_eq!(hex.len() % 2, 0);
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn pre_h15_surface_decodes_cleanly_with_defaulted_optional_slots() {
    // Exact pre-H15 contracts/thing3/vectors/surface.msgpack bytes (3758 bytes) without the 6 trailing Option slots.
    const PRE_H15_SURFACE_HEX: &str = "98a87967672e64617368a46d61696e03b65468696e6720332050617269747920537572666163659200989da4726f6f74920091c3920091cb3fee666666666666920091a9613131793a726f6f74920194920093a87967672e64617368ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a773756d6d617279c0c092029092059097999200919201941e283cccff92920091920091ac7468696e672e616363656e74cb3ff800000000000094cb4010000000000000cb4010000000000000cb4010000000000000cb401000000000000094cb0000000000000000cb4000000000000000cb4020000000000000920194000000cc80cb3feb333333333333920091b07468696e672e746578742e686f766572920091920194ccffccc850ccff920091920091b27468696e672e7374726f6b652e686f76657292069099c0c0c0c0cb3fe8000000000000c0c0c092019099c0c0c0c0c0920194ccf0ccf0ccffccffc0c0c099c0c0c0c0cb3fd999999999999ac0c0c092089099920192920095cb0000000000000000cb0000000000000000cb3ff0000000000000cb3ff0000000000000c09292cb0000000000000000920091ac7468696e672e647261672e3092cb3ff0000000000000920091ac7468696e672e647261672e31c0c0c0c0c0c0c0920790c0c0c0c0c0c0c0dc001a92009092019092009092920091920091cb4020000000000000920091920091cb402000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094920091920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a1799201910092009302c2a125c0c0c0920191920091cbc029000000000000920190920490920090920190920590cb3ff0000000000000cb000000000000000092049091920291920091cb3ff000000000000090920090920390920390010194920192920194cb3fe0000000000000cb3fe0000000000000cb3ff0000000000000c09292cb0000000000000000920091aa7468696e672e62672e3092cb3ff0000000000000920294920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a6616363656e749201910092009302c2a125c092920091920194505a78ccff920091cb3ff000000000000094920091cb4020000000000000920091cb4020000000000000920091cb4020000000000000920091cb402000000000000094920091cb0000000000000000920091cb4010000000000000920091cb4028000000000000920194000000649201909d92019b9da57469746c65920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a57469746c659201910092009302c2a125c0ad7468696e672e68656164696e67c302c29192a477676874cb4082c000000000009194a4746e756d0100c000c0c09202969da3696d67920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0a569636f6e73a46c6f676f920090920091a44c6f676fc09203979da362746e920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c09192019b9da762746e5f6c626c920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920091a352756eac7468696e672e627574746f6ec2c0c29090c0c0c0920091a3616374920091c3920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a66163746976659201910092009302c2a125c0c0c09204939da3746f67920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a7656e61626c65649201910092009302c2a125c0920091a36163749205979da3736c64920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0cb0000000000000000cb4059000000000000cb3fe0000000000000920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a6736c696465729201910092009302c2a125c0920091a3616374c09206979da3696e70920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0c2920090920091a6536561726368920091a0920091a3616374c09207949da373656c920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c09200919192a161a5416c70686194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a663686f6963659201910092009302c2a125c0920091a36163749208949da3726570920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920093c0aa7967672e726f772e7631a4726f773a9191920091a2696492019b9da87265705f6974656d920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c09201949201909191920091a46e616d65920190c0aa7468696e672e626f6479c2c0c29090c0c0c09209959da36f766c920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920191a362746ec3920091a361637490920adc00129da3706c74920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c094920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a67365726965739201910092009302c2a125c0920290cb0000000000000000cb404e000000000000c0c0920091920091cb4069000000000000920191920091cb4059000000000000c0920091a3616374c0c0c0c0c0c0c0920b959da3656d62920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0aa76696577706f72743364a57363656e65cb4074000000000000cb406e000000000000920c939da87573655f63617264920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c093a87967672e64617368a463617264019a92a174920091a2686992a16e920191cb404500000000000092a162920291c392a164920394920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a5626f756e649201910092009302c2a125c092a163920491920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a46c6973749201910092009302c2a125c092a3636d64920591920091a361637492a4736c6f749206919092a3636f6c920791920091ac7468696e672e616363656e7492a364696d920891920091920091cb403000000000000092a26f70920991cb3fe8000000000000920e9c9da56761756765920091c3920091cb3fee666666666666920091aa613131793a6761756765920194920093a87967672e64617368ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9191920091a773756d6d617279c0c092019092099097999200919201941e283cccff92920091920091ac7468696e672e616363656e74cb3ff800000000000094cb4010000000000000cb4010000000000000cb4010000000000000cb401000000000000094cb0000000000000000cb4000000000000000cb4020000000000000920194000000cc80cb3feb333333333333920091b07468696e672e746578742e686f766572920091920194ccffccc850ccff920091920091b27468696e672e7374726f6b652e686f76657292069099c0c0c0c0cb3fe8000000000000c0c0c092019099c0c0c0c0c0920194ccf0ccf0ccffccffc0c0c099c0c0c0c0cb3fd999999999999ac0c0c092089099920192920095cb0000000000000000cb0000000000000000cb3ff0000000000000cb3ff0000000000000c09292cb0000000000000000920091ac7468696e672e647261672e3092cb3ff0000000000000920091ac7468696e672e647261672e31c0c0c0c0c0c0c0920790c0c0c0c0c0c0c0cb405e000000000000cb405e0000000000009a920092cb0000000000000000cb0000000000000000920192cb4024000000000000cb4024000000000000920294cb4034000000000000cb0000000000000000cb403e000000000000cb4024000000000000920396cb4024000000000000cb4034000000000000cb4034000000000000cb4034000000000000cb403e000000000000cb403e000000000000920490920597cb0000000000000000cb4049000000000000cb4000000000000000cb4059000000000000cb4049000000000000cb4000000000000000920290920695cb4010000000000000cb4010000000000000cb4034000000000000cb4024000000000000cb3ff0000000000000920794cb404e000000000000cb404e000000000000cb4038000000000000c0920896cb4024000000000000cb4024000000000000cb4044000000000000cb403400000000000094920091cb4010000000000000920091cb4010000000000000920091cb4010000000000000920091cb4010000000000000c0920996cb404e000000000000cb404e000000000000cb4045000000000000cbbff921fb54442d18920194920093c0ae7967672e6d6574726963732e7631ac6d6574726963733a6d61696e9192920091a76172635f656e649201910092009302c2a125c0920091cb4018000000000000c0920091920194101830ccc894cb4008000000000000920290920090cb4010000000000000920091920091b27468696e672e67617567652e7374726f6b65c0920091a3616374c0c0920091a3616374c0c09194a3616374b867616d6563756c742e7468696e67332e656d7074792e763191a3696e70a850726f636565643f939492009094c2c2c2c2a3616374c294920f910c94c3c3c2c2a3616374c394921091a16b94c2c2c2c2a3616374c2c0";
    let pre_bytes = decode_hex(PRE_H15_SURFACE_HEX);
    let decoded = decode_payload::<SurfaceDocument>(&pre_bytes).unwrap();
    assert_eq!(decoded, canonical_surface());

    let Node::Box(root) = &decoded.root else { panic!("expected Box root") };
    let Node::Toggle(tog) = &root.children[3] else { panic!("expected Toggle") };
    assert_eq!(tog.enabled, None);
    let Node::Slider(sld) = &root.children[4] else { panic!("expected Slider") };
    assert_eq!(sld.enabled, None);
    let Node::TextInput(inp) = &root.children[5] else { panic!("expected TextInput") };
    assert_eq!(inp.enabled, None);
    assert_eq!(inp.read_only, None);
    assert_eq!(inp.max_length, None);
    let Node::Select(sel) = &root.children[6] else { panic!("expected Select") };
    assert_eq!(sel.enabled, None);
}

#[test]
fn h15a_wire_decode_rejects_negative_max_length_and_unknown_input_kind() {
    assert!(rmp_serde::from_slice::<InputKind>(&[0x92, 0x03, 0x90]).is_err());

    let doc = thing_contract::authoring::Ui::surface("p", "s", 1, "t")
        .root(
            thing_contract::authoring::text_input("", "go")
                .password()
                .max_length(32),
        )
        .build();
    let (_, valid_bytes) = wire::encode_surface(&doc).unwrap();

    // Mutate InputKind::Password [0x92, 0x02, 0x90] -> unknown InputKind(3) [0x92, 0x03, 0x90]
    let ik_matches: Vec<usize> = valid_bytes
        .windows(3)
        .enumerate()
        .filter_map(|(i, w)| (w == [0x92, 0x02, 0x90]).then_some(i))
        .collect();
    assert_eq!(ik_matches.len(), 1);
    let mut bad_input_kind = valid_bytes.clone();
    bad_input_kind[ik_matches[0] + 1] = 0x03;
    assert!(decode_payload::<SurfaceDocument>(&bad_input_kind).is_err());

    // Mutate max_length = 32 (0x20) at the tail of the TextInputNode (followed by commands=[], shortcuts=[], styles=null) -> -1 (0xff)
    assert_eq!(&valid_bytes[valid_bytes.len() - 4..], &[0x20, 0x90, 0x90, 0xc0]);
    let mut bad_max_len = valid_bytes;
    let tail_idx = bad_max_len.len() - 4;
    bad_max_len[tail_idx] = 0xff;
    assert!(decode_payload::<SurfaceDocument>(&bad_max_len).is_err());
}
