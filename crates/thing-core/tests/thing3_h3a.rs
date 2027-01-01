//! Behavioral tests for Thing 3 Cut H3a:
//! - Upgraded `PlotNode` (2-op `RenderOp::Path` lowering, `stroke_paint`, `fill_paint`,
//!   `stroke_width`, `glow`, `guide_color`, `peak_marker`, `extra_series`)
//! - `GradientUnits::ObjectBoundingBox` (default when `units == None`) vs `GradientUnits::UserSpace`
//!   across `BoxNode`, `PathNode`, `PlotMark::Area`, and per-bar `PlotMark::Bar`
//! - Zero Taffy relayouts (`Core::layout_count()`) when series or plot paint bindings tick
//! - Composition `Param` expansion across upgraded `PlotNode` & `PlotSeries` slots

use thing_contract::authoring::{
    IntoColorVal, Ui, box_, col, hex, linear_grad, param, path, plot, plot_series, px,
    radial_grad, rgba,
};
use thing_contract::*;
use thing_core::layout::{LayoutFrame, layout};
use thing_core::port::{Address, Ledger, StateValue};
use thing_core::render::{
    FillPaint as IrFillPaint, GradientKind as IrGradientKind, PathOp as IrPathOp, RenderInput,
    RenderOp, ScrollOffsets, Session, render, validate,
};
use thing_core::resolve::{Limits, resolve};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_testkit::build::{fin, path as mpath, seg, ver};
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;

const PROVIDER: &str = "provider.h3a";
const SCHEMA: &str = "gamecult.thing3.test.h3a.v1";

fn addr(key: &str) -> Address {
    Address { provider: PROVIDER.into(), schema: SCHEMA.into(), key: key.into() }
}

fn bind_member(key: &str, member: &str) -> Bind {
    Bind {
        source: StateSource::Record(StateRef {
            provider: Some(PROVIDER.into()),
            schema: SCHEMA.into(),
            key: key.into(),
        }),
        member: mpath(&[member]),
        format: None,
        transform: None,
    }
}

fn run_pipeline(
    state: &mut MemState,
    document: &SurfaceDocument,
) -> (Vec<thing_core::diagnostic::Diagnostic>, thing_core::render::Rendered) {
    let limits = Limits::default();
    let res = resolve(document, state, &limits);
    let mut diags = res.diagnostics;
    let tree = res.tree.expect("resolved");
    let mut binder = thing_core::bind::Binder::new(limits);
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
        &RenderInput {
            scale: 1.0,
            viewport: (800.0, 600.0),
            scroll: &ScrollOffsets::default(),
            theme: &theme,
            session: Session::EMPTY,
        },
        &mut FixedMeasure::pixels(),
    );
    diags.extend(rendered.diagnostics.clone());
    assert_eq!(validate(&rendered.ir), Ok(()));
    (diags, rendered)
}

fn put_series(state: &mut MemState, key: &str, primary: Vec<f64>, secondary: Vec<f64>, color: &str) {
    state.put_value(
        addr(key),
        StateValue::Record(vec![
            ("Primary".into(), StateValue::List(primary.into_iter().map(StateValue::Float).collect())),
            ("Secondary".into(), StateValue::List(secondary.into_iter().map(StateValue::Float).collect())),
            ("StrokeColor".into(), StateValue::Text(color.into())),
            ("StrokeW".into(), StateValue::Float(3.0)),
        ]),
    );
}

#[test]
fn plot_area_emits_two_paths_with_guides_glow_peak_and_extra_series() {
    let mut state = MemState::new();
    put_series(&mut state, "p", vec![1.0, 4.0, 2.0, 3.0], vec![0.0, 2.0, 6.0, 1.0], "#38bdf8");

    let area_grad = linear_grad(
        0.0,
        0.0,
        0.0,
        1.0,
        vec![(0.0, rgba(56, 189, 248, 160)), (1.0, rgba(56, 189, 248, 10))],
    );
    let doc = Ui::surface(PROVIDER, "plot_two_op", 1, "Plot 2-Op")
        .root(
            col().padding(0.0).child(
                plot(bind_member("p", "Primary"), PlotMark::Area)
                    .width(px(200.0))
                    .height(px(100.0))
                    .stroke_paint(bind_member("p", "StrokeColor"))
                    .fill_paint(area_grad)
                    .stroke_width(bind_member("p", "StrokeW"))
                    .glow(0.0, 0.0, 6.0, rgba(56, 189, 248, 140))
                    .guides(rgba(125, 211, 252, 40))
                    .peak_marker(true)
                    .extra_series(
                        plot_series(bind_member("p", "Secondary"), PlotMark::Line)
                            .stroke_paint(rgba(251, 191, 36, 255))
                            .stroke_width(1.5),
                    ),
            ),
        )
        .build();

    let (diags, rendered) = run_pipeline(&mut state, &doc);
    assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");

    // 2 horizontal guides inside ClipPush
    let guide_rects: Vec<_> = rendered
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::FillRect { rect, fill: IrFillPaint::Solid(c), .. } if c.a.get() == 40 => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(guide_rects.len(), 2, "expected 2 horizontal guide FillRects");

    // Area polygon (fill=Gradient, stroke=None, shadow=None),
    // Primary crest polyline (fill=None, stroke=Some(w=3.0), shadow=Some),
    // Extra series line (fill=None, stroke=Some(w=1.5), shadow=None),
    // Peak marker (2 Circle Paths: halo r=5.0 + dot r=2.5).
    let mut area_ops = 0usize;
    let mut primary_crest_ops = 0usize;
    let mut extra_line_ops = 0usize;
    let mut circle_ops = 0usize;
    for op in &rendered.ir.ops {
        if let RenderOp::Path { origin, ops, fill, stroke, stroke_paint, shadow, .. } = *op {
            assert_eq!(origin, (0.0, 0.0), "PlotNode RenderOp::Path must use origin (0, 0)");
            let path_ops = rendered.ir.path_ops(ops).unwrap();
            match (fill, stroke, stroke_paint, shadow) {
                (Some(IrFillPaint::Gradient(g_idx)), None, None, None) => {
                    area_ops += 1;
                    assert!(matches!(path_ops.last(), Some(IrPathOp::Close)));
                    let grad = rendered.ir.gradient(g_idx).unwrap();
                    let IrGradientKind::Linear { start, end } = grad.kind else { panic!("linear") };
                    // Normalized [0,0]->[0,1] lowered against padded plot_rect inside 200x100!
                    assert!((start.0 - end.0).abs() < 1e-4);
                    assert!(end.1 > start.1 && end.1 <= 100.0);
                }
                (None, Some(s), Some(IrFillPaint::Solid(_)), Some(_)) => {
                    primary_crest_ops += 1;
                    assert!((s.width - 3.0).abs() < 1e-4);
                    assert!(!matches!(path_ops.last(), Some(IrPathOp::Close)));
                }
                (None, Some(s), Some(IrFillPaint::Solid(_)), None) => {
                    extra_line_ops += 1;
                    assert!((s.width - 1.5).abs() < 1e-4);
                    // Extra series shares domain [0..6]: its peak 6.0 must sit above primary 4.0!
                    let min_y = path_ops
                        .iter()
                        .filter_map(|p| match *p {
                            IrPathOp::MoveTo { y, .. } | IrPathOp::LineTo { y, .. } => Some(y),
                            _ => None,
                        })
                        .fold(f32::INFINITY, f32::min);
                    assert!(min_y <= 6.0, "extra_series peak 6.0 should reach top of plot_rect, got y={min_y}");
                }
                (Some(IrFillPaint::Solid(_)), None, None, None) => {
                    if path_ops.len() == 1 && matches!(path_ops[0], IrPathOp::Circle { .. }) {
                        circle_ops += 1;
                    }
                }
                other => panic!("unexpected PlotNode PathOp combination: {other:?}"),
            }
        }
    }
    assert_eq!(area_ops, 1);
    assert_eq!(primary_crest_ops, 1);
    assert_eq!(extra_line_ops, 1);
    assert_eq!(circle_ops, 2);
}

#[test]
fn gradient_units_object_bounding_box_vs_user_space_across_box_path_and_bars() {
    let mut state = MemState::new();
    put_series(&mut state, "bars", vec![2.0, 4.0], vec![], "#38bdf8");

    let doc = Ui::surface(PROVIDER, "grad_units", 1, "GradientUnits")
        .root(
            col().padding(0.0).gap(0.0)
                // 1. BoxNode offset at (0, 0) size 200x50 with default ObjectBoundingBox linear gradient [0..1]
                .child(
                    box_()
                        .id("box-obb")
                        .size(px(200.0), px(50.0))
                        .bg(linear_grad(0.0, 0.0, 1.0, 1.0, vec![(0.0, rgba(255, 0, 0, 255)), (1.0, rgba(0, 0, 255, 255))])),
                )
                // 2. BoxNode offset at (0, 50) size 200x50 with explicit UserSpace radial gradient
                .child(
                    box_()
                        .id("box-us")
                        .size(px(200.0), px(50.0))
                        .bg(radial_grad(25.0, 30.0, 12.0, vec![(0.0, rgba(0, 255, 0, 255)), (1.0, rgba(0, 0, 0, 255))]).user_space()),
                )
                // 3. PathNode at (0, 100) size 40x20 with ObjectBoundingBox linear gradient [0..1] -> (0,0)->(40,20)
                .child(
                    path(40.0, 20.0)
                        .id("path-obb")
                        .rect(0.0, 0.0, 40.0, 20.0)
                        .fill(linear_grad(0.0, 0.0, 1.0, 1.0, vec![(0.0, rgba(10, 20, 30, 255)), (1.0, rgba(40, 50, 60, 255))])),
                )
                // 4. PlotMark::Bar at (0, 120) size 100x40 with 2 bars -> ObjectBoundingBox evaluated per bar rect!
                .child(
                    plot(bind_member("bars", "Primary"), PlotMark::Bar)
                        .id("plot-bars")
                        .width(px(100.0))
                        .height(px(40.0))
                        .fill_paint(linear_grad(
                            0.0,
                            0.0,
                            1.0,
                            1.0,
                            vec![(0.0, rgba(200, 100, 50, 255)), (1.0, rgba(50, 100, 200, 255))],
                        )),
                ),
        )
        .build();

    let (diags, rendered) = run_pipeline(&mut state, &doc);
    assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");

    let mut rect_grads = Vec::new();
    let mut path_grads = Vec::new();
    for op in &rendered.ir.ops {
        match *op {
            RenderOp::FillRect { rect, fill: IrFillPaint::Gradient(g_idx), .. } => {
                rect_grads.push((rect, rendered.ir.gradient(g_idx).unwrap().kind));
            }
            RenderOp::Path { origin, fill: Some(IrFillPaint::Gradient(g_idx)), .. } => {
                path_grads.push((origin, rendered.ir.gradient(g_idx).unwrap().kind));
            }
            _ => {}
        }
    }

    assert_eq!(rect_grads.len(), 4, "expected 2 boxes + 2 bars");
    // Box 0 (0,0,200,50) OBB [0..1] -> (0,0) to (200,50)
    assert_eq!(rect_grads[0].1, IrGradientKind::Linear { start: (0.0, 0.0), end: (200.0, 50.0) });
    // Box 1 (0,50,200,50) UserSpace -> (25,30) r=12 unchanged
    assert_eq!(rect_grads[1].1, IrGradientKind::Radial { center: (25.0, 30.0), radius: 12.0 });
    // Bar 0: x=0, w=50, y=140, h=20 (value 2 in [0..4] mapped inside y=[120..160]) -> start=(0,140), end=(50,160)
    // Bar 1: x=50, w=50, y=120, h=40 (value 4 in [0..4] mapped inside y=[120..160]) -> start=(50,120), end=(100,160)
    let bar0 = rect_grads[2];
    assert_eq!(
        bar0.1,
        IrGradientKind::Linear { start: (bar0.0.x, bar0.0.y), end: (bar0.0.x + bar0.0.w, bar0.0.y + bar0.0.h) },
        "Bar 0 gradient must use bar 0's own rect"
    );
    let bar1 = rect_grads[3];
    assert_eq!(
        bar1.1,
        IrGradientKind::Linear { start: (bar1.0.x, bar1.0.y), end: (bar1.0.x + bar1.0.w, bar1.0.y + bar1.0.h) },
        "Bar 1 gradient must use bar 1's own rect"
    );
    assert_ne!(bar0.1, bar1.1);

    // PathNode at origin (0, 100), size (40, 20) -> path-local (0, 0) to (40, 20)
    assert_eq!(path_grads.len(), 1);
    assert_eq!(path_grads[0].0, (0.0, 100.0));
    assert_eq!(path_grads[0].1, IrGradientKind::Linear { start: (0.0, 0.0), end: (40.0, 20.0) });
}

#[test]
fn plot_series_and_paint_updates_trigger_zero_relayouts() {
    let mut state = MemState::new();
    put_series(&mut state, "p", vec![1.0, 2.0, 3.0], vec![3.0, 2.0, 1.0], "#38bdf8");

    let doc = Ui::surface(PROVIDER, "zero_relayout", 1, "Zero Relayout")
        .root(
            col().child(
                plot(bind_member("p", "Primary"), PlotMark::Area)
                    .width(px(240.0))
                    .height(px(80.0))
                    .stroke_paint(bind_member("p", "StrokeColor"))
                    .stroke_width(bind_member("p", "StrokeW"))
                    .fill_paint(linear_grad(
                        0.0,
                        0.0,
                        0.0,
                        1.0,
                        vec![(0.0, rgba(56, 189, 248, 120)), (1.0, rgba(56, 189, 248, 10))],
                    ))
                    .glow(0.0, 0.0, 4.0, bind_member("p", "StrokeColor"))
                    .guides(bind_member("p", "StrokeColor"))
                    .peak_marker(true)
                    .extra_series(
                        plot_series(bind_member("p", "Secondary"), PlotMark::Line)
                            .stroke_paint(bind_member("p", "StrokeColor"))
                            .stroke_width(bind_member("p", "StrokeW")),
                    ),
            ),
        )
        .build();

    let mut core = Core::new(Config::new("renderer.h3a"), Box::new(FixedMeasure::pixels()));
    let mut ids = SeqIds::new();
    state.put(PROVIDER, &doc);
    core.show(PROVIDER.into(), doc.record_key());

    let out0 = core.frame(
        FrameInput { now: Timestamp(0), viewport: (800.0, 600.0), scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(out0.diagnostics.is_empty(), "frame 0 diags: {:?}", out0.diagnostics);
    let initial_layouts = core.layout_count();
    assert_eq!(initial_layouts, 1);

    // Tick primary series, extra_series, stroke_paint, glow, guide_color, and stroke_width.
    for i in 1..=10 {
        put_series(
            &mut state,
            "p",
            vec![1.0, (i as f64) * 1.5, 2.0, 4.0],
            vec![0.5, 3.0, (i as f64) * 0.8, 1.0],
            if i % 2 == 0 { "#fbbf24" } else { "#fb7185" },
        );
        let out = core.frame(
            FrameInput { now: Timestamp(i * 16), viewport: (800.0, 600.0), scale: 1.0, events: vec![] },
            Ports { state: &mut state, ids: &mut ids },
        );
        assert!(out.diagnostics.is_empty(), "frame {i} diags: {:?}", out.diagnostics);
        assert_eq!(validate(&out.ir), Ok(()));
    }
    assert_eq!(
        core.layout_count(),
        initial_layouts,
        "updating PlotNode series/extra_series/paints must trigger ZERO Taffy relayouts"
    );
}

#[test]
fn composition_param_expansion_covers_upgraded_plot_slots() {
    let mut state = MemState::new();
    put_series(&mut state, "p", vec![1.0, 5.0, 2.0], vec![2.0, 3.0, 4.0], "#38bdf8");

    let comp = CompositionDocument {
        publisher: PROVIDER.into(),
        name: seg("spark_comp"),
        version: ver(1),
        params: vec![
            ParamDecl { name: "accent".into(), kind: ParamKind::Color },
            ParamDecl { name: "stroke_w".into(), kind: ParamKind::Number },
        ],
        body: plot(bind_member("p", "Primary"), PlotMark::Area)
            .width(px(180.0))
            .height(px(60.0))
            .stroke_paint(param("accent"))
            .fill_paint(linear_grad(
                0.0,
                0.0,
                0.0,
                1.0,
                vec![(0.0, param("accent").into_color_val()), (1.0, rgba(0, 0, 0, 0).into_color_val())],
            ))
            .stroke_width(param("stroke_w"))
            .glow(0.0, 0.0, 4.0, param("accent"))
            .guides(param("accent"))
            .peak_marker(true)
            .extra_series(
                plot_series(bind_member("p", "Secondary"), PlotMark::Line)
                    .stroke_paint(param("accent"))
                    .stroke_width(param("stroke_w")),
            )
            .build(),
    };
    state.put(PROVIDER, &comp);

    let doc = Ui::surface(PROVIDER, "use_plot", 1, "Use Plot")
        .root(
            col().child(
                Ui::use_(
                    CompositionRef { publisher: PROVIDER.into(), name: seg("spark_comp"), version: ver(1) },
                    [
                        Arg {
                            name: "accent".into(),
                            value: Box::new(ArgValue::Color(ColorArg { value: hex("#22c55e") })),
                        },
                        Arg {
                            name: "stroke_w".into(),
                            value: Box::new(ArgValue::Number(NumberArg { value: fin(2.5) })),
                        },
                    ],
                ),
            ),
        )
        .build();

    let (diags, rendered) = run_pipeline(&mut state, &doc);
    assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
    assert!(rendered.ir.ops.iter().any(|op| matches!(
        op,
        RenderOp::Path { stroke: Some(s), .. } if (s.width - 2.5).abs() < 1e-4
    )));
}
