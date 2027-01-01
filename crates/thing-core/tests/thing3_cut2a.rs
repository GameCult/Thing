//! Behavioral tests for Thing 3 Phase 1 — Cut 2a.

use thing_contract::*;
use thing_core::bind::Binder;
use thing_core::diagnostic::Code;
use thing_core::input::{InputEvent, Modifiers, PointerButton};
use thing_core::layout::{LayoutFrame, layout};
use thing_core::port::{Address, Ledger, StateValue};
use thing_core::render::{FillPaint, PathOp as IrPathOp, RenderInput, RenderOp, ScrollOffsets, Session, render, validate};
use thing_core::resolve::{Limits, resolve};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, CursorShape, FrameInput, HostHints, Ports};
use thing_testkit::build::*;
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;

const PROVIDER: &str = "provider.cut2a";
const SCHEMA: &str = "gamecult.thing3.test.cut2a.v1";

fn bind_member(key: &str, member: &str) -> Bind {
    Bind {
        source: StateSource::Record(StateRef {
            provider: Some(PROVIDER.into()),
            schema: SCHEMA.into(),
            key: key.into(),
        }),
        member: path(&[member]),
        format: None,
        transform: None,
    }
}

fn addr(key: &str) -> Address {
    Address { provider: PROVIDER.into(), schema: SCHEMA.into(), key: key.into() }
}

fn doc(label: &str, root: Node, commands: Vec<CommandDecl>) -> SurfaceDocument {
    SurfaceDocument {
        provider_id: PROVIDER.into(),
        label: seg(label),
        version: ver(1),
        title: label.into(),
        root,
        commands,
        shortcuts: vec![],
        styles: None,
    }
}

fn run_pipeline(
    state: &mut MemState,
    document: &SurfaceDocument,
) -> (Vec<thing_core::diagnostic::Diagnostic>, thing_core::layout::LaidTree, thing_core::render::Rendered) {
    let limits = Limits::default();
    let res = resolve(document, state, &limits);
    let mut diags = res.diagnostics;
    let tree = res.tree.expect("resolved");
    let mut binder = Binder::new(limits);
    let applied = binder.bind(tree, state, &mut Ledger::new());
    diags.extend(applied.diagnostics);
    let bound = binder.tree(&document.record_key()).expect("bound");
    let frame = LayoutFrame { viewport: (800.0, 600.0), scale: 1.0 };
    let laid = layout(bound, &frame, &mut FixedMeasure::pixels()).expect("laid");
    diags.extend(laid.diagnostics.clone());
    let theme = Theme::std();
    let rendered = render(
        bound,
        &laid,
        &RenderInput { scale: 1.0, viewport: (800.0, 600.0), scroll: &ScrollOffsets::default(), theme: &theme, session: Session::EMPTY },
        &mut FixedMeasure::pixels(),
    );
    diags.extend(rendered.diagnostics.clone());
    (diags, laid, rendered)
}

fn plain_style() -> BoxStyle {
    let mut s = style();
    s.padding = edges(px(0.0));
    s.margin = edges(px(0.0));
    s.gap = size2(px(0.0), px(0.0));
    s.grow = non_neg(0.0);
    s.align_items = ItemAlign::Start;
    s.justify_content = ContentAlign::Start;
    s
}

#[test]
fn relative_inset_shifts_box_without_reflowing_siblings() {
    let mut first_style = plain_style();
    first_style.size = size2(px(100.0), px(40.0));
    first_style.position = Position::Relative;
    first_style.inset = InsetVal {
        left: Some(DimensionVal::Px(DimensionValPx { value: ValFiniteF64::Bind(bind_member("pos", "Left")) })),
        top: Some(DimensionVal::Px(DimensionValPx { value: ValFiniteF64::Bind(bind_member("pos", "Top")) })),
        right: None,
        bottom: None,
    };
    let mut second_style = plain_style();
    second_style.size = size2(px(100.0), px(40.0));

    let mut root_style = plain_style();
    root_style.direction = Direction::Row;
    root_style.size = size2(px(400.0), px(100.0));

    let root = Node::Box(BoxNode {
        common: common("root"),
        style: root_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![
            Node::Box(BoxNode {
                common: common("first"),
                style: first_style,
                paint: plain_paint(),
                role: Role::Group,
                children: vec![],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            Node::Box(BoxNode {
                common: common("second"),
                style: second_style,
                paint: plain_paint(),
                role: Role::Group,
                children: vec![],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
        ],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let document = doc("rel-inset", root, vec![]);

    let mut state = MemState::new();
    state.put_value(addr("pos"), StateValue::Record(vec![("Left".into(), StateValue::Float(0.0)), ("Top".into(), StateValue::Float(0.0))]));
    let (diags0, laid0, _) = run_pipeline(&mut state, &document);
    assert!(diags0.is_empty(), "{diags0:?}");
    let r_first0 = laid0.nodes.iter().find(|n| n.id == "first").unwrap().rect;
    let r_second0 = laid0.nodes.iter().find(|n| n.id == "second").unwrap().rect;
    assert_eq!((r_first0.x, r_first0.y), (0.0, 0.0));
    assert_eq!((r_second0.x, r_second0.y), (100.0, 0.0));

    state.put_value(addr("pos"), StateValue::Record(vec![("Left".into(), StateValue::Float(25.0)), ("Top".into(), StateValue::Float(-12.0))]));
    let (diags1, laid1, _) = run_pipeline(&mut state, &document);
    assert!(diags1.is_empty(), "{diags1:?}");
    let r_first1 = laid1.nodes.iter().find(|n| n.id == "first").unwrap().rect;
    let r_second1 = laid1.nodes.iter().find(|n| n.id == "second").unwrap().rect;
    assert_eq!((r_first1.x, r_first1.y, r_first1.w, r_first1.h), (25.0, -12.0, 100.0, 40.0));
    assert_eq!((r_second1.x, r_second1.y, r_second1.w, r_second1.h), (100.0, 0.0, 100.0, 40.0));
}

#[test]
fn reactive_vals_rebind_and_rerender_live_with_zero_surface_version_bump() {
    let mut box_style = style();
    box_style.size = size2(
        DimensionVal::Px(DimensionValPx { value: ValFiniteF64::Bind(bind_member("live", "Width")) }),
        px(40.0),
    );
    let reactive_box = Node::Box(BoxNode {
        common: NodeCommon {
            visible: ValBool::Bind(bind_member("live", "Visible")),
            opacity: ValOpacity::Bind(bind_member("live", "Opacity")),
            ..common("card")
        },
        style: box_style,
        paint: Paint {
            background: Some(solid(ColorVal::Bind(bind_member("live", "Bg")))),
            border: None,
            radii: radii(0.0),
            shadow: None,
        },
        role: Role::Group,
        children: vec![Node::Text(TextNode {
            common: common("lbl"),
            content: ValString::Bind(bind_member("live", "Label")),
            style_token: "body".into(),
            wrap: false,
            max_lines: None,
            selectable: false,
            axes: vec![],
            features: vec![],
            palette: None,
            ellipsis: None,
            spans: None,
        })],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let reactive_path = path_node(
        "arc",
        40.0,
        40.0,
        vec![PathOp::Arc(PathArc {
            cx: fin(20.0),
            cy: fin(20.0),
            radius: non_neg(10.0),
            start_rad: fin(0.0),
            end_rad: ValFiniteF64::Bind(bind_member("live", "Angle")),
            stroke_width: Some(val_f64(2.0)),
        })],
        None,
        Some(solid(ColorVal::Rgba(rgba_u8(0, 128, 255, 255)))),
        None,
        None,
        None,
    );
    let document = doc("live", boxed("root", vec![reactive_box, reactive_path]), vec![]);

    let mut state = MemState::new();
    state.put(&document.provider_id, &document);
    state.put_value(
        addr("live"),
        StateValue::Record(vec![
            ("Width".into(), StateValue::Float(120.0)),
            ("Visible".into(), StateValue::Bool(true)),
            ("Opacity".into(), StateValue::Float(0.75)),
            ("Bg".into(), StateValue::Text("#112233".into())),
            ("Label".into(), StateValue::Text("A".into())),
            ("Angle".into(), StateValue::Float(1.5)),
        ]),
    );

    let mut core = Core::new(Config::new("renderer.test"), Box::new(FixedMeasure::pixels()));
    core.show(document.provider_id.clone(), document.record_key());
    let mut ids = SeqIds::new();

    let f1 = core.frame(
        FrameInput { now: Timestamp(1), viewport: (400.0, 200.0), scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f1.diagnostics.is_empty(), "{:?}", f1.diagnostics);
    assert!(f1.ir.ops.iter().any(|op| matches!(op, RenderOp::OpacityPush { alpha } if (*alpha - 0.75).abs() < 1e-6)));
    assert!(f1.ir.ops.iter().any(|op| matches!(
        op,
        RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. }
            if (rect.w - 120.0).abs() < 1e-4 && *c == rgba_u8(0x11, 0x22, 0x33, 0xff)
    )));
    let p1 = f1.ir.ops.iter().find_map(|op| match op {
        RenderOp::Path { ops, .. } => Some(f1.ir.path_ops(*ops).unwrap().to_vec()),
        _ => None,
    }).expect("path op");
    assert!(matches!(p1.as_slice(), [IrPathOp::Arc { end_rad, .. }] if (*end_rad - 1.5).abs() < 1e-6));

    // Update all reactive bindings WITHOUT republishing SurfaceDocument (version stays 1).
    state.put_value(
        addr("live"),
        StateValue::Record(vec![
            ("Width".into(), StateValue::Float(220.0)),
            ("Visible".into(), StateValue::Bool(true)),
            ("Opacity".into(), StateValue::Float(0.5)),
            ("Bg".into(), StateValue::Text("#44556680".into())),
            ("Label".into(), StateValue::Text("BB".into())),
            ("Angle".into(), StateValue::Float(3.0)),
        ]),
    );
    let f2 = core.frame(
        FrameInput { now: Timestamp(2), viewport: (400.0, 200.0), scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f2.diagnostics.is_empty(), "{:?}", f2.diagnostics);
    assert!(f2.ir.ops.iter().any(|op| matches!(op, RenderOp::OpacityPush { alpha } if (*alpha - 0.5).abs() < 1e-6)));
    assert!(f2.ir.ops.iter().any(|op| matches!(
        op,
        RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. }
            if (rect.w - 220.0).abs() < 1e-4 && *c == rgba_u8(0x44, 0x55, 0x66, 0x80)
    )));
    let p2 = f2.ir.ops.iter().find_map(|op| match op {
        RenderOp::Path { ops, .. } => Some(f2.ir.path_ops(*ops).unwrap().to_vec()),
        _ => None,
    }).expect("path op");
    assert!(matches!(p2.as_slice(), [IrPathOp::Arc { end_rad, .. }] if (*end_rad - 3.0).abs() < 1e-6));
    let glyphs2: String = f2
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::Text { run: thing_core::render::TextRunRef::Glyphs { glyphs, .. }, .. } => {
                Some(f2.ir.glyphs(*glyphs).unwrap().iter().filter_map(|g| char::from_u32(g.id)).collect::<String>())
            }
            _ => None,
        })
        .collect();
    assert_eq!(glyphs2, "BB");

    // Flip visible -> false live with zero SurfaceDocument bump.
    state.put_value(
        addr("live"),
        StateValue::Record(vec![
            ("Width".into(), StateValue::Float(220.0)),
            ("Visible".into(), StateValue::Bool(false)),
            ("Opacity".into(), StateValue::Float(0.5)),
            ("Bg".into(), StateValue::Text("#44556680".into())),
            ("Label".into(), StateValue::Text("BB".into())),
            ("Angle".into(), StateValue::Float(3.0)),
        ]),
    );
    let f3 = core.frame(
        FrameInput { now: Timestamp(3), viewport: (400.0, 200.0), scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(!f3.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { .. } | RenderOp::Text { .. })));
}

#[test]
fn color_val_bind_accepts_hex_and_rgba_and_rejects_malformed_with_mismatch() {
    let make_doc = |key: &str| {
        doc(
            "color-bind",
            boxed(
                "root",
                vec![Node::Box(BoxNode {
                    common: common("swatch"),
                    style: style(),
                    paint: Paint {
                        background: Some(solid(ColorVal::Bind(bind_member(key, "C")))),
                        border: None,
                        radii: radii(0.0),
                        shadow: None,
                    },
                    role: Role::Group,
                    children: vec![],
                    on_pointer: None,
                    on_wheel: None,
                    tooltip_node: None,
                })],
            ),
            vec![],
        )
    };

    let valid_cases = [
        ("hex6", StateValue::Text("#1a2B3c".into()), rgba_u8(0x1a, 0x2b, 0x3c, 0xff)),
        ("hex8", StateValue::Text("#11223344".into()), rgba_u8(0x11, 0x22, 0x33, 0x44)),
        (
            "list4",
            StateValue::List(vec![StateValue::Int(10), StateValue::Int(20), StateValue::Int(30), StateValue::Int(40)]),
            rgba_u8(10, 20, 30, 40),
        ),
        (
            "rec4",
            StateValue::Record(vec![
                ("r".into(), StateValue::Int(1)),
                ("g".into(), StateValue::Int(2)),
                ("b".into(), StateValue::Int(3)),
                ("a".into(), StateValue::Int(4)),
            ]),
            rgba_u8(1, 2, 3, 4),
        ),
    ];
    for (name, val, expected) in valid_cases {
        let mut state = MemState::new();
        state.put_value(addr(name), StateValue::Record(vec![("C".into(), val)]));
        let mut swatch_style = style();
        swatch_style.size = size2(px(20.0), px(20.0));
        let d = doc(
            "color-bind",
            boxed(
                "root",
                vec![Node::Box(BoxNode {
                    common: common("swatch"),
                    style: swatch_style,
                    paint: Paint {
                        background: Some(solid(ColorVal::Bind(bind_member(name, "C")))),
                        border: None,
                        radii: radii(0.0),
                        shadow: None,
                    },
                    role: Role::Group,
                    children: vec![],
                    on_pointer: None,
                    on_wheel: None,
                    tooltip_node: None,
                })],
            ),
            vec![],
        );
        let (diags, _, rendered) = run_pipeline(&mut state, &d);
        assert!(diags.is_empty(), "{name}: {diags:?}");
        assert!(
            rendered.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == expected)),
            "{name}: {:?}",
            rendered.ir.ops
        );
    }

    let invalid_cases = [
        ("no-hash", StateValue::Text("112233".into())),
        ("short-hex", StateValue::Text("#123".into())),
        ("long-hex", StateValue::Text("#112233445".into())),
        ("bad-hex-digit", StateValue::Text("#GGGGGG".into())),
        ("oob-high", StateValue::List(vec![StateValue::Int(256), StateValue::Int(0), StateValue::Int(0), StateValue::Int(255)])),
        ("oob-neg", StateValue::List(vec![StateValue::Int(-1), StateValue::Int(0), StateValue::Int(0), StateValue::Int(255)])),
        ("list3", StateValue::List(vec![StateValue::Int(1), StateValue::Int(2), StateValue::Int(3)])),
        ("wrong-bool", StateValue::Bool(true)),
        ("wrong-float", StateValue::Float(1.0)),
    ];
    for (name, val) in invalid_cases {
        let mut state = MemState::new();
        state.put_value(addr(name), StateValue::Record(vec![("C".into(), val)]));
        let d = make_doc(name);
        let tree = resolve(&d, &state, &Limits::default()).tree.unwrap();
        let mut binder = Binder::new(Limits::default());
        let applied = binder.bind(tree, &mut state, &mut Ledger::new());
        assert_eq!(applied.diagnostics.iter().map(|d| d.code).collect::<Vec<_>>(), vec![Code::BindTypeMismatch], "{name}");
    }
}

#[test]
fn static_atlas_poison_guard_forces_cache_key_none_for_reactive_and_param_ops() {
    // 1. Direct PathNode with ValFiniteF64::Bind on PathArc.end_rad AND cache_key: Some(k)
    let bound_arc = path_node(
        "p-bind",
        40.0,
        40.0,
        vec![PathOp::Arc(PathArc {
            cx: fin(20.0),
            cy: fin(20.0),
            radius: non_neg(10.0),
            start_rad: fin(0.0),
            end_rad: ValFiniteF64::Bind(bind_member("arc", "End")),
            stroke_width: Some(val_f64(2.0)),
        })],
        Some(0x1234),
        Some(solid(ColorVal::Rgba(rgba_u8(10, 20, 30, 255)))),
        None,
        None,
        None,
    );
    let mut state = MemState::new();
    state.put_value(addr("arc"), StateValue::Record(vec![("End".into(), StateValue::Float(1.5))]));
    let (diags, _, rendered) = run_pipeline(&mut state, &doc("poison-bind", boxed("root", vec![bound_arc]), vec![]));
    assert!(diags.iter().any(|d| d.code == Code::StyleValueInvalid && d.node.as_deref() == Some("p-bind") && d.detail == "cache_key"), "{diags:?}");
    let keys: Vec<_> = rendered.ir.ops.iter().filter_map(|op| match op {
        RenderOp::Path { cache_key, .. } => Some(*cache_key),
        _ => None,
    }).collect();
    assert_eq!(keys, vec![None]);

    // 2. Composition PathNode with ValFiniteF64::Param AND cache_key: Some(k), even when passed a constant NumberArg!
    let comp = CompositionDocument {
        publisher: PROVIDER.into(),
        name: seg("cached-arc"),
        version: ver(1),
        params: vec![ParamDecl { name: "angle".into(), kind: ParamKind::Number }],
        body: path_node(
            "p-param",
            40.0,
            40.0,
            vec![PathOp::Arc(PathArc {
                cx: fin(20.0),
                cy: fin(20.0),
                radius: non_neg(10.0),
                start_rad: fin(0.0),
                end_rad: ValFiniteF64::Param(param("angle")),
                stroke_width: Some(val_f64(2.0)),
            })],
            Some(0x5678),
            Some(solid(ColorVal::Rgba(rgba_u8(10, 20, 30, 255)))),
            None,
            None,
            None,
        ),
    };
    state.put(PROVIDER, &comp);
    let used = Node::Use(UseNode {
        common: common("u"),
        composition: CompositionRef { publisher: PROVIDER.into(), name: seg("cached-arc"), version: ver(1) },
        args: vec![Arg { name: "angle".into(), value: Box::new(ArgValue::Number(NumberArg { value: fin(2.0) })) }],
    });
    let static_arc = path_node(
        "p-static",
        40.0,
        40.0,
        vec![PathOp::Arc(PathArc {
            cx: fin(20.0),
            cy: fin(20.0),
            radius: non_neg(10.0),
            start_rad: fin(0.0),
            end_rad: val_f64(1.5),
            stroke_width: Some(val_f64(2.0)),
        })],
        Some(0x9abc),
        Some(solid(ColorVal::Rgba(rgba_u8(10, 20, 30, 255)))),
        None,
        None,
        None,
    );
    let doc2 = doc("poison-param", boxed("root", vec![used, static_arc]), vec![]);
    let (diags2, _, rendered2) = run_pipeline(&mut state, &doc2);
    assert!(diags2.iter().any(|d| d.code == Code::StyleValueInvalid && d.node.as_deref() == Some("u") && d.detail == "cache_key"), "{diags2:?}");
    let keys2: Vec<_> = rendered2.ir.ops.iter().filter_map(|op| match op {
        RenderOp::Path { cache_key, .. } => Some(*cache_key),
        _ => None,
    }).collect();
    assert_eq!(
        keys2,
        vec![None, Some(thing_core::render::scope_path_cache_key(&doc2.record_key(), 0x9abc))]
    );
}

#[test]
fn path_stroke_paint_requires_paint_and_preserves_simultaneous_fill_and_stroke_paint() {
    let blue = solid(ColorVal::Rgba(rgba_u8(0, 0, 255, 255)));
    let red = solid(ColorVal::Rgba(rgba_u8(255, 0, 0, 255)));
    let stroke = StrokeStyle {
        width: non_neg(2.0),
        cap: StrokeCap::Butt,
        join: StrokeJoin::Miter,
        miter_limit: fin(4.0),
    };

    let missing_paint = path_node(
        "p-missing-paint",
        30.0,
        30.0,
        vec![PathOp::MoveTo(PathMoveTo { x: fin(0.0), y: fin(0.0) }), PathOp::LineTo(PathLineTo { x: fin(10.0), y: fin(10.0) })],
        None,
        Some(blue.clone()),
        Some(stroke.clone()),
        None,
        None,
    );
    let both = path_node(
        "p-both",
        30.0,
        30.0,
        vec![PathOp::MoveTo(PathMoveTo { x: fin(0.0), y: fin(0.0) }), PathOp::LineTo(PathLineTo { x: fin(10.0), y: fin(10.0) })],
        None,
        Some(blue),
        Some(stroke),
        Some(red),
        None,
    );

    let mut state = MemState::new();
    let (diags, _, rendered) = run_pipeline(&mut state, &doc("path-stroke", boxed("root", vec![missing_paint, both]), vec![]));
    assert_eq!(validate(&rendered.ir), Ok(()));
    assert!(diags.iter().any(|d| d.code == Code::StyleValueInvalid && d.node.as_deref() == Some("p-missing-paint") && d.detail == "stroke_paint"), "{diags:?}");

    let paths: Vec<_> = rendered.ir.ops.iter().filter_map(|op| match op {
        RenderOp::Path { fill, stroke, stroke_paint, .. } => Some((fill.clone(), stroke.clone(), stroke_paint.clone())),
        _ => None,
    }).collect();
    assert_eq!(paths.len(), 2);
    // p-missing-paint omitted stroke rather than inventing a color.
    assert_eq!(paths[0].0, Some(FillPaint::Solid(rgba_u8(0, 0, 255, 255))));
    assert!(paths[0].1.is_none());
    assert!(paths[0].2.is_none());
    // p-both preserved both fill (blue) and stroke_paint (red).
    assert_eq!(paths[1].0, Some(FillPaint::Solid(rgba_u8(0, 0, 255, 255))));
    assert_eq!(paths[1].1.as_ref().map(|s| s.width), Some(2.0));
    assert_eq!(paths[1].2, Some(FillPaint::Solid(rgba_u8(255, 0, 0, 255))));
}

#[test]
fn opacity_zero_skips_drawing_node_and_descendants_while_hit_still_hits_and_opacity_composes() {
    let mut btn_node = Node::Button(ButtonNode {
        common: NodeCommon { opacity: lit_opacity(0.0), ..common("ghost-btn") },
        content: vec![text("ghost-lbl", "Ghost")],
        on_activate: command("fire"),
        enabled: lit_bool(true),
        active: None,
        tooltip_node: None,
        arg: None,
    });
    // Also wrap a painted box at opacity 0.5 with a child at opacity 0.5 -> multiplicative composition.
    let mut mid_style = style();
    mid_style.size = size2(px(80.0), px(30.0));
    let nested_half = Node::Box(BoxNode {
        common: NodeCommon { opacity: lit_opacity(0.5), ..common("outer-half") },
        style: mid_style.clone(),
        paint: Paint { background: Some(solid(ColorVal::Rgba(rgba_u8(10, 20, 30, 255)))), border: None, radii: radii(0.0), shadow: None },
        role: Role::Group,
        children: vec![Node::Box(BoxNode {
            common: NodeCommon { opacity: lit_opacity(0.5), ..common("inner-half") },
            style: mid_style,
            paint: Paint { background: Some(solid(ColorVal::Rgba(rgba_u8(40, 50, 60, 255)))), border: None, radii: radii(0.0), shadow: None },
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        })],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    // Put ghost-btn inside a 0-opacity parent box too so descendants-of-0 skip is verified on Button too.
    let mut zero_parent_style = plain_style();
    zero_parent_style.size = size2(px(120.0), px(40.0));
    if let Node::Button(b) = &mut btn_node {
        b.common.opacity = lit_opacity(1.0);
    }
    let zero_parent = Node::Box(BoxNode {
        common: NodeCommon { opacity: lit_opacity(0.0), ..common("zero-parent") },
        style: zero_parent_style,
        paint: Paint { background: Some(solid(ColorVal::Rgba(rgba_u8(255, 0, 0, 255)))), border: None, radii: radii(0.0), shadow: None },
        role: Role::Group,
        children: vec![btn_node],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });

    let root = Node::Box(BoxNode {
        common: common("root"),
        style: plain_style(),
        paint: plain_paint(),
        role: Role::Group,
        children: vec![zero_parent, nested_half],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });
    let document = doc(
        "opacity-hit",
        root,
        vec![CommandDecl { id: "fire".into(), payload_schema: "gamecult.thing3.test.fire.v1".into(), captures: vec![], confirm: None }],
    );
    let mut state = MemState::new();
    state.put(&document.provider_id, &document);
    let mut core = Core::new(Config::new("renderer.test"), Box::new(FixedMeasure::pixels()));
    core.show(document.provider_id.clone(), document.record_key());
    let mut ids = SeqIds::new();

    let first = core.frame(
        FrameInput { now: Timestamp(1), viewport: (400.0, 200.0), scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut ids },
    );
    // Neither zero-parent (red) nor ghost-btn nor ghost-lbl emitted ANY draw ops!
    assert!(!first.ir.ops.iter().any(|op| matches!(op, RenderOp::Text { .. })));
    assert!(!first.ir.ops.iter().any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == rgba_u8(255, 0, 0, 255))));
    // Multiplicative nested 0.5 * 0.5 emits two OpacityPush(0.5) ops around outer-half and inner-half.
    let alphas: Vec<f32> = first.ir.ops.iter().filter_map(|op| match op {
        RenderOp::OpacityPush { alpha } => Some(*alpha),
        _ => None,
    }).collect();
    assert_eq!(alphas, vec![0.5, 0.5]);

    // Hit testing STILL hits ghost-btn inside zero-parent (CSS opacity: 0 semantics)!
    assert_eq!(core.host_hints(Some((20.0, 15.0))).cursor_shape, CursorShape::Pointer);
    let clicked = core.frame(
        FrameInput {
            now: Timestamp(2),
            viewport: (400.0, 200.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: (20.0, 15.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: (20.0, 15.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(clicked.outbound.len(), 1);
    assert_eq!(clicked.outbound[0].command, "fire");
    assert_eq!(clicked.outbound[0].source, "ghost-btn");
}

#[test]
fn m6_sign_and_bound_violations_emit_style_value_invalid() {
    let mut bad_inset_style = style();
    bad_inset_style.inset = InsetVal {
        top: Some(DimensionVal::Fr(DimensionValFr { value: ValFiniteF64::Const(ValFiniteF64Const { value: fin(1.0) }) })),
        right: None,
        bottom: None,
        left: None,
    };
    let mut bad_pad_style = style();
    bad_pad_style.padding = edges(px(-5.0));

    let bad_miter_path = path_node(
        "bad-miter",
        20.0,
        20.0,
        vec![PathOp::MoveTo(PathMoveTo { x: fin(0.0), y: fin(0.0) }), PathOp::LineTo(PathLineTo { x: fin(5.0), y: fin(5.0) })],
        None,
        None,
        Some(StrokeStyle {
            width: non_neg(1.0),
            cap: StrokeCap::Butt,
            join: StrokeJoin::Miter,
            miter_limit: fin(0.5),
        }),
        Some(solid(ColorVal::Rgba(rgba_u8(1, 2, 3, 255)))),
        None,
    );

    let bad_grad_box = Node::Box(BoxNode {
        common: common("bad-grad"),
        style: style(),
        paint: Paint {
            background: Some(thing_contract::FillPaint::Gradient(Gradient {
                gradient_kind: GradientKind::Linear(LinearGradient {
                    start_x: fin(0.0),
                    start_y: fin(0.0),
                    end_x: fin(1.0),
                    end_y: fin(1.0),
                    units: None,
                }),
                stops: vec![GradientStop {
                    offset: fin(1.2),
                    color: ColorVal::Rgba(rgba_u8(255, 0, 0, 255)),
                }],
            })),
            border: None,
            radii: radii(0.0),
            shadow: None,
        },
        role: Role::Group,
        children: vec![],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });

    let bad_arc_stroke = path_node(
        "bad-arc-stroke",
        20.0,
        20.0,
        vec![PathOp::Arc(PathArc {
            cx: fin(10.0),
            cy: fin(10.0),
            radius: non_neg(5.0),
            start_rad: fin(0.0),
            end_rad: val_f64(1.0),
            stroke_width: Some(val_f64(0.0)),
        })],
        None,
        Some(solid(ColorVal::Rgba(rgba_u8(1, 2, 3, 255)))),
        None,
        None,
        None,
    );

    let root = boxed(
        "root",
        vec![
            Node::Box(BoxNode { common: common("bad-inset"), style: bad_inset_style, paint: plain_paint(), role: Role::Group, children: vec![], on_pointer: None, on_wheel: None, tooltip_node: None }),
            Node::Box(BoxNode { common: common("bad-pad"), style: bad_pad_style, paint: plain_paint(), role: Role::Group, children: vec![], on_pointer: None, on_wheel: None, tooltip_node: None }),
            bad_miter_path,
            bad_grad_box,
            bad_arc_stroke,
        ],
    );
    let mut state = MemState::new();
    let (diags, _, _) = run_pipeline(&mut state, &doc("m6-bounds", root, vec![]));
    for expected_node in ["bad-inset", "bad-pad", "bad-miter", "bad-grad", "bad-arc-stroke"] {
        assert!(
            diags.iter().any(|d| d.code == Code::StyleValueInvalid && d.node.as_deref() == Some(expected_node)),
            "expected StyleValueInvalid on {expected_node}; got {diags:?}"
        );
    }
}

#[test]
fn cursor_left_clears_pointer_at_and_pointer_move_buttons_accepted() {
    let btn = Node::Button(ButtonNode {
        common: common("btn"),
        content: vec![text("lbl", "Click")],
        on_activate: command("go"),
        enabled: lit_bool(true),
        active: None,
        tooltip_node: None,
        arg: None,
    });
    let document = doc(
        "cursor-left",
        boxed("root", vec![btn]),
        vec![CommandDecl { id: "go".into(), payload_schema: "gamecult.thing3.test.go.v1".into(), captures: vec![], confirm: None }],
    );
    let mut state = MemState::new();
    state.put(&document.provider_id, &document);
    let mut core = Core::new(Config::new("renderer.test"), Box::new(FixedMeasure::pixels()));
    core.show(document.provider_id.clone(), document.record_key());
    let mut ids = SeqIds::new();

    core.frame(
        FrameInput {
            now: Timestamp(1),
            viewport: (400.0, 200.0),
            scale: 1.0,
            events: vec![InputEvent::PointerMove { at: (10.0, 10.0), buttons: 1 | 2 | 4, modifiers: Modifiers::default() }],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(
        core.host_hints(None),
        HostHints {
            wants_pointer: true,
            wants_wheel: false,
            wants_pointer_handler: false,
            wants_keyboard: false,
            cursor_shape: CursorShape::Pointer,
            over_surface: true,
            dragging: false,
            drag_over_surface: false,
        }
    );

    core.frame(
        FrameInput { now: Timestamp(2), viewport: (400.0, 200.0), scale: 1.0, events: vec![InputEvent::CursorLeft] },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(core.host_hints(None), HostHints::default());
}
