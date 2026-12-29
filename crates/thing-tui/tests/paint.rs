//! Paint: the table, the clip stack, wide clusters, colour, braille and polygon coverage.

mod common;

use common::*;
use thing_core::layout::{CellStyle, FontId};
use thing_core::render::{
    Affine2D, CornerRadii, DropShadow, FillPaint, Gradient, GradientKind, GradientStop, IrSpan,
    PathOp, RenderIr, RenderOp, StrokeCap, StrokeJoin, TextRunRef,
};
use thing_core::text::CellText;
use thing_tui::{Representation, Screen, paint, representation};

fn blank() -> Screen {
    Screen::new(20, 6)
}

fn one(build: impl FnOnce(&mut RenderIr)) -> Screen {
    let mut ir = RenderIr::default();
    build(&mut ir);
    let mut screen = blank();
    paint(&ir, &mut screen);
    well_formed(&screen);
    screen
}

#[test]
fn every_variant_changes_a_cell() {
    let red = rgb(255, 0, 0);
    let a = rect(2.0, 1.0, 6.0, 3.0);
    let cases: Vec<Box<dyn Fn(&mut RenderIr)>> = vec![
        Box::new(move |ir| push_fill(ir, a, red)),
        Box::new(move |ir| push_stroke(ir, a, red)),
        Box::new(move |ir| push_text(ir, 1.0, 1.0, "hi", red)),
        Box::new(move |ir| {
            let uri = ir.push_str("u");
            let alt = ir.push_str("alt");
            ir.push_op(RenderOp::Image { rect: a, uri, alt });
        }),
        Box::new(move |ir| {
            let points = ir.push_points(&[(1.0, 1.0), (5.0, 3.0)]);
            ir.push_op(RenderOp::Polyline { points, width: 1.0, cap: StrokeCap::Butt, join: StrokeJoin::Miter, color: red });
        }),
        Box::new(move |ir| {
            let points = ir.push_points(&[(0.0, 0.0), (6.0, 0.0), (0.0, 4.0)]);
            ir.push_op(RenderOp::Polygon { points, fill: FillPaint::Solid(red) });
        }),
        Box::new(move |ir| {
            let slot_kind = ir.push_str("k");
            let slot_id = ir.push_str("i");
            ir.push_op(RenderOp::Embed { rect: a, slot_kind, slot_id });
        }),
    ];
    for build in cases {
        let mut ir = RenderIr::default();
        build(&mut ir);
        let mut screen = blank();
        // An embed resets cells to the default: give it something to reset.
        if matches!(ir.ops.first(), Some(RenderOp::Embed { .. })) {
            let mut pre = RenderIr::default();
            push_fill(&mut pre, a, red);
            paint(&pre, &mut screen);
        }
        let before = screen.clone();
        paint(&ir, &mut screen);
        assert_ne!(screen, before, "{:?} changed nothing", ir.ops);
        let _ = representation(&ir, &ir.ops[0]);
    }
    let ir = RenderIr::default();
    assert_eq!(representation(&ir, &RenderOp::ClipPop), Representation::Drawn);
    assert!(matches!(
        representation(
            &ir,
            &RenderOp::Polyline {
                points: IrSpan::EMPTY,
                width: 1.0,
                cap: StrokeCap::Butt,
                join: StrokeJoin::Miter,
                color: red
            }
        ),
        Representation::Approximated(_)
    ));
}

#[test]
fn representation_and_paint_handle_v2_ops_gradients_shadows_and_asymmetric_radii() {
    let mut ir = RenderIr::default();
    let shadow = ir.push_shadow(DropShadow { offset: (1.0, 2.0), blur_px: 3.0, color: rgba(0, 0, 0, 128) });
    let stops = ir.push_stops(&[
        GradientStop { offset: 0.0, color: rgb(10, 20, 30) },
        GradientStop { offset: 1.0, color: rgb(200, 210, 220) },
    ]);
    let grad = ir.push_gradient(Gradient {
        kind: GradientKind::Linear { start: (0.0, 0.0), end: (10.0, 0.0) },
        stops,
    });
    let asym = CornerRadii { tl: 2.0, tr: 0.0, br: 1.0, bl: 0.0 };
    let path_ops = ir.push_path_ops(&[PathOp::MoveTo { x: 0.0, y: 0.0 }, PathOp::LineTo { x: 4.0, y: 4.0 }]);
    let cell_idx = ir.push_cell_text(CellText::new("ok"));

    let fill_grad = RenderOp::FillRect {
        rect: rect(0.0, 0.0, 4.0, 2.0),
        radii: CornerRadii::ZERO,
        fill: FillPaint::Gradient(grad),
        shadow: None,
    };
    let fill_shadow = RenderOp::FillRect {
        rect: rect(0.0, 0.0, 2.0, 1.0),
        radii: CornerRadii::ZERO,
        fill: FillPaint::Solid(rgb(1, 2, 3)),
        shadow: Some(shadow),
    };
    let stroke_asym = RenderOp::StrokeRect {
        rect: rect(0.0, 0.0, 4.0, 3.0),
        radii: asym,
        width: 1.0,
        fill: FillPaint::Solid(rgb(255, 255, 255)),
        shadow: None,
    };
    let text_glyphs = RenderOp::Text {
        origin: (0.0, 0.0),
        run: TextRunRef::Glyphs {
            font: FontId(0),
            size: 16.0,
            glyphs: IrSpan::EMPTY,
            axes: IrSpan::EMPTY,
            palette: None,
        },
        color: rgb(255, 255, 255),
        shadow: None,
    };
    let text_shadow = RenderOp::Text {
        origin: (0.0, 0.0),
        run: TextRunRef::Cells { text: cell_idx, style: CellStyle::default() },
        color: rgb(255, 255, 255),
        shadow: Some(shadow),
    };
    let path_op = RenderOp::Path {
        origin: (0.0, 0.0),
        ops: path_ops,
        cache_key: None,
        fill: Some(FillPaint::Solid(rgb(1, 2, 3))),
        stroke: None,
        shadow: None,
    };
    let xform_push = RenderOp::TransformPush { matrix: Affine2D::translate(2.0, 1.0) };
    let xform_pop = RenderOp::TransformPop;
    let opacity_push = RenderOp::OpacityPush { alpha: 0.5 };
    let opacity_pop = RenderOp::OpacityPop;

    for op in [
        &fill_grad,
        &fill_shadow,
        &stroke_asym,
        &text_glyphs,
        &text_shadow,
        &path_op,
        &xform_push,
        &xform_pop,
        &opacity_push,
        &opacity_pop,
    ] {
        assert!(matches!(representation(&ir, op), Representation::Approximated(_)), "expected Approximated for {op:?}");
    }

    // Gradient FillRect falls back to the first stop color on Screen, and v2 stack/Path ops are safe no-ops.
    ir.push_op(xform_push);
    ir.push_op(opacity_push);
    ir.push_op(fill_grad);
    ir.push_op(path_op);
    ir.push_op(opacity_pop);
    ir.push_op(xform_pop);

    let mut screen = blank();
    paint(&ir, &mut screen);
    well_formed(&screen);
    assert_eq!(screen.cell(1, 0).unwrap().bg, Some(rgb(10, 20, 30)));
}

#[test]
fn a_cell_is_covered_by_its_centre() {
    // x 0.4..2.6 covers the centres 0.5, 1.5 and 2.5: cells 0, 1, 2.
    let screen = one(|ir| push_fill(ir, rect(0.4, 0.0, 2.2, 1.0), rgb(1, 2, 3)));
    let painted: Vec<usize> = (0..6).filter(|&c| screen.cell(c, 0).unwrap().bg.is_some()).collect();
    assert_eq!(painted, vec![0, 1, 2]);
    // x 0.6 starts past the first centre.
    let screen = one(|ir| push_fill(ir, rect(0.6, 0.0, 1.0, 1.0), rgb(1, 2, 3)));
    let painted: Vec<usize> = (0..6).filter(|&c| screen.cell(c, 0).unwrap().bg.is_some()).collect();
    assert_eq!(painted, vec![1]);
}

#[test]
fn clip_bounds_writes_and_pop_restores() {
    let red = rgb(255, 0, 0);
    let mut ir = RenderIr::default();
    push_clip(&mut ir, rect(2.0, 1.0, 4.0, 2.0));
    push_fill(&mut ir, rect(0.0, 0.0, 20.0, 6.0), red);
    push_text(&mut ir, 0.0, 1.0, "abcdefghij", rgb(0, 255, 0));
    push_text(&mut ir, 0.0, 0.0, "outside", rgb(0, 255, 0));
    ir.push_op(RenderOp::ClipPop);
    push_fill(&mut ir, rect(10.0, 4.0, 2.0, 1.0), rgb(0, 0, 255));
    ir.push_op(RenderOp::ClipPop);

    let mut screen = blank();
    paint(&ir, &mut screen);
    well_formed(&screen);
    for row in 0..6 {
        for col in 0..20 {
            let inside = (2..6).contains(&col) && (1..3).contains(&row);
            let cell = screen.cell(col, row).unwrap();
            let outer = (10..12).contains(&col) && row == 4;
            assert_eq!(cell.bg.is_some(), inside || outer, "bg at ({col},{row})");
            if !inside && !(row == 1 && col == 6) {
                assert_eq!(cell.glyph, " ", "glyph at ({col},{row})");
            }
        }
    }
    assert_eq!((glyph(&screen, 2, 1), glyph(&screen, 5, 1), glyph(&screen, 6, 1)), ("c", "f", " "));
    // Nested clips intersect.
    let screen = one(|ir| {
        push_clip(ir, rect(0.0, 0.0, 4.0, 4.0));
        push_clip(ir, rect(2.0, 2.0, 10.0, 10.0));
        push_fill(ir, rect(0.0, 0.0, 20.0, 6.0), red);
    });
    let lit: Vec<(usize, usize)> = (0..6)
        .flat_map(|r| (0..20).map(move |c| (c, r)))
        .filter(|&(c, r)| screen.cell(c, r).unwrap().bg.is_some())
        .collect();
    assert_eq!(lit, vec![(2, 2), (3, 2), (2, 3), (3, 3)]);
}

#[test]
fn wide_clusters_take_their_width() {
    let white = rgb(255, 255, 255);
    let mut screen = blank();
    let mut ir = RenderIr::default();
    push_text(&mut ir, 5.0, 0.0, "\u{4e2d}", white);
    paint(&ir, &mut screen);
    well_formed(&screen);
    assert_eq!((glyph(&screen, 5, 0), screen.cell(5, 0).unwrap().width), ("\u{4e2d}", 2));
    assert_eq!((glyph(&screen, 6, 0), screen.cell(6, 0).unwrap().width), ("", 0));
    // Writing into the right half blanks the left.
    let mut ir2 = RenderIr::default();
    push_text(&mut ir2, 6.0, 0.0, "a", white);
    paint(&ir2, &mut screen);
    well_formed(&screen);
    assert_eq!((glyph(&screen, 5, 0), glyph(&screen, 6, 0)), (" ", "a"));
    // Writing into the left half blanks the right.
    let screen = one(|ir| {
        push_text(ir, 5.0, 0.0, "\u{4e2d}", white);
        push_text(ir, 5.0, 0.0, "a", white);
    });
    assert_eq!((glyph(&screen, 5, 0), glyph(&screen, 6, 0)), ("a", " "));
    // A cluster straddling the clip edge writes a space in its visible cell.
    let screen = one(|ir| {
        push_clip(ir, rect(0.0, 0.0, 6.0, 6.0));
        push_text(ir, 5.0, 0.0, "\u{4e2d}", white);
    });
    assert_eq!((glyph(&screen, 5, 0), glyph(&screen, 6, 0)), (" ", " "));
    // Off the screen's right edge likewise.
    let screen = one(|ir| push_text(ir, 19.0, 0.0, "\u{4e2d}x", white));
    assert_eq!(glyph(&screen, 19, 0), " ");
    // A 3-wide cluster marks two continuations, and the next cluster starts after them.
    let khmer = "\u{17d8}";
    assert_eq!(CellText::new(khmer).width(), 3);
    let screen = one(|ir| push_text(ir, 2.0, 0.0, &format!("{khmer}z"), white));
    assert_eq!(screen.cell(2, 0).unwrap().width, 3);
    assert_eq!((screen.cell(3, 0).unwrap().width, screen.cell(4, 0).unwrap().width), (0, 0));
    assert_eq!(glyph(&screen, 5, 0), "z");
}

#[test]
fn colour_composites_over_the_cell() {
    let red = rgb(255, 0, 0);
    let screen = one(|ir| {
        push_fill(ir, rect(0.0, 0.0, 3.0, 1.0), red);
        push_fill(ir, rect(0.0, 0.0, 3.0, 1.0), rgba(0, 0, 255, 51));
    });
    assert_eq!(screen.cell(1, 0).unwrap().bg, Some(rgb(204, 0, 51)));
    // A translucent fill keeps the glyph; an opaque one clears it.
    let screen = one(|ir| {
        push_text(ir, 0.0, 0.0, "hi", rgb(9, 9, 9));
        push_fill(ir, rect(0.0, 0.0, 1.0, 1.0), rgba(0, 0, 255, 51));
        push_fill(ir, rect(1.0, 0.0, 1.0, 1.0), red);
    });
    assert_eq!((glyph(&screen, 0, 0), glyph(&screen, 1, 0)), ("h", " "));
    // Text colour reaches fg, and its alpha composites onto the bg.
    let screen = one(|ir| {
        push_fill(ir, rect(0.0, 0.0, 2.0, 1.0), red);
        push_text(ir, 0.0, 0.0, "a", rgb(10, 20, 30));
        push_text(ir, 1.0, 0.0, "b", rgba(0, 0, 255, 51));
    });
    assert_eq!(screen.cell(0, 0).unwrap().fg, Some(rgb(10, 20, 30)));
    assert_eq!(screen.cell(1, 0).unwrap().fg, Some(rgb(204, 0, 51)));
    assert_eq!(screen.cell(0, 0).unwrap().bg, Some(red));
    // A run's style lands in the cell.
    let style = CellStyle { bold: true, italic: false, underline: true };
    let screen = one(|ir| {
        let text = ir.push_cell_text(CellText::new("x"));
        ir.push_op(RenderOp::Text {
            origin: (0.0, 0.0),
            run: TextRunRef::Cells { text, style },
            color: rgb(1, 1, 1),
            shadow: None,
        });
    });
    assert_eq!(screen.cell(0, 0).unwrap().style, style);
}

#[test]
fn a_wide_cluster_has_one_background() {
    let screen = one(|ir| {
        push_text(ir, 2.0, 0.0, "\u{4e2d}", rgb(1, 1, 1));
        push_fill(ir, rect(3.0, 0.0, 1.0, 1.0), rgba(255, 0, 0, 128));
    });
    assert_eq!(screen.cell(2, 0).unwrap().bg, screen.cell(3, 0).unwrap().bg);
    assert!(screen.cell(2, 0).unwrap().bg.is_some());
}

#[test]
fn strokes_draw_boxes_brackets_and_columns() {
    let white = rgb(255, 255, 255);
    let screen = one(|ir| push_stroke(ir, rect(1.0, 1.0, 4.0, 3.0), white));
    let row = |r: usize| (0..6).map(|c| glyph(&screen, c, r)).collect::<String>();
    assert_eq!(
        (row(1), row(2), row(3)),
        (" \u{250c}\u{2500}\u{2500}\u{2510} ".to_string(), " \u{2502}  \u{2502} ".to_string(), " \u{2514}\u{2500}\u{2500}\u{2518} ".to_string())
    );
    let round = one(|ir| {
        ir.push_op(RenderOp::StrokeRect {
            rect: rect(1.0, 1.0, 4.0, 3.0),
            radii: CornerRadii::uniform(2.0),
            width: 1.0,
            fill: FillPaint::Solid(white),
            shadow: None,
        });
    });
    assert_eq!((glyph(&round, 1, 1), glyph(&round, 4, 3)), ("\u{256d}", "\u{256f}"));
    let bracket = one(|ir| push_stroke(ir, rect(2.0, 1.0, 5.0, 1.0), white));
    assert_eq!((glyph(&bracket, 2, 1), glyph(&bracket, 3, 1), glyph(&bracket, 6, 1)), ("[", " ", "]"));
    let column = one(|ir| push_stroke(ir, rect(2.0, 1.0, 1.0, 3.0), white));
    assert_eq!((glyph(&column, 2, 1), glyph(&column, 2, 3), glyph(&column, 2, 4)), ("\u{2502}", "\u{2502}", " "));
}

#[test]
fn braille_dots() {
    let white = rgb(255, 255, 255);
    // Across two cells on dot row 2: bits 0x04 and 0x20 in each.
    let screen = one(|ir| {
        let points = ir.push_points(&[(0.25, 0.5), (1.75, 0.5)]);
        ir.push_op(RenderOp::Polyline { points, width: 3.0, cap: StrokeCap::Butt, join: StrokeJoin::Miter, color: white });
    });
    assert_eq!((glyph(&screen, 0, 0), glyph(&screen, 1, 0), glyph(&screen, 2, 0)), ("\u{2824}", "\u{2824}", " "));
    // Two polylines in one cell OR their dots.
    let screen = one(|ir| {
        let p1 = ir.push_points(&[(0.1, 0.1)]);
        ir.push_op(RenderOp::Polyline { points: p1, width: 1.0, cap: StrokeCap::Butt, join: StrokeJoin::Miter, color: white });
        let p2 = ir.push_points(&[(0.6, 0.9)]);
        ir.push_op(RenderOp::Polyline { points: p2, width: 1.0, cap: StrokeCap::Butt, join: StrokeJoin::Miter, color: white });
    });
    assert_eq!(glyph(&screen, 0, 0), "\u{2881}");
    assert_eq!(screen.cell(0, 0).unwrap().fg, Some(white));
    // A vertical line down one dot column fills it.
    let screen = one(|ir| {
        let points = ir.push_points(&[(0.1, 0.0), (0.1, 0.99)]);
        ir.push_op(RenderOp::Polyline { points, width: 1.0, cap: StrokeCap::Butt, join: StrokeJoin::Miter, color: white });
    });
    assert_eq!(glyph(&screen, 0, 0), "\u{2847}");
}

#[test]
fn polygon_covers_cells_whose_centre_is_inside() {
    let screen = one(|ir| {
        let points = ir.push_points(&[(0.0, 0.0), (4.0, 0.0), (0.0, 4.0)]);
        ir.push_op(RenderOp::Polygon { points, fill: FillPaint::Solid(rgb(5, 6, 7)) });
    });
    let row = |r: usize| (0..6).filter(|&c| screen.cell(c, r).unwrap().bg.is_some()).collect::<Vec<_>>();
    assert_eq!((row(0), row(1), row(2), row(3)), (vec![0, 1, 2], vec![0, 1], vec![0], vec![]));
    // Even-odd: a square with a square traced inside it leaves a hole.
    let screen = one(|ir| {
        let points = ir.push_points(&[
            (0.0, 0.0),
            (6.0, 0.0),
            (6.0, 6.0),
            (0.0, 6.0),
            (0.0, 0.0),
            (2.0, 2.0),
            (2.0, 4.0),
            (4.0, 4.0),
            (4.0, 2.0),
            (2.0, 2.0),
        ]);
        ir.push_op(RenderOp::Polygon { points, fill: FillPaint::Solid(rgb(5, 6, 7)) });
    });
    assert!(screen.cell(0, 0).unwrap().bg.is_some() && screen.cell(2, 2).unwrap().bg.is_none() && screen.cell(5, 5).unwrap().bg.is_some());
}

#[test]
fn image_shades_and_labels() {
    let screen = one(|ir| {
        let uri = ir.push_str("u");
        let alt = ir.push_str("ab\u{4e2d}cd");
        ir.push_op(RenderOp::Image { rect: rect(1.0, 1.0, 5.0, 2.0), uri, alt });
    });
    let row = |r: usize| (0..8).filter(|&c| screen.cell(c, r).unwrap().width > 0).map(|c| glyph(&screen, c, r)).collect::<String>();
    // The 5 columns hold a, b, the wide cluster and c; d is cut.
    assert_eq!(row(1), " ab\u{4e2d}c  ");
    assert_eq!(row(2), " \u{2591}\u{2591}\u{2591}\u{2591}\u{2591}  ");
    assert!(screen.cell(1, 1).unwrap().fg.is_none());
}

#[test]
fn embed_resets_cells_and_reports() {
    let mut screen = blank();
    let target = rect(2.0, 1.0, 3.0, 2.0);
    let mut ir = RenderIr::default();
    push_fill(&mut ir, rect(0.0, 0.0, 20.0, 6.0), rgb(1, 2, 3));
    push_text(&mut ir, 2.0, 1.0, "xyz", rgb(9, 9, 9));
    let slot_kind = ir.push_str("kind");
    let slot_id = ir.push_str("id");
    ir.push_op(RenderOp::Embed { rect: target, slot_kind, slot_id });
    let painted = paint(&ir, &mut screen);
    assert_eq!(painted.embeds, vec![(target, "kind".to_string(), "id".to_string())]);
    assert_eq!(*screen.cell(3, 2).unwrap(), thing_tui::Cell::blank());
    assert_eq!(screen.cell(5, 2).unwrap().bg, Some(rgb(1, 2, 3)));
}

#[test]
fn no_control_character_reaches_the_screen() {
    let screen = one(|ir| {
        push_text(ir, 0.0, 0.0, "a\u{1b}[31mb\tc\u{7f}\r\n", rgb(1, 1, 1));
        let uri = ir.push_str("");
        let alt = ir.push_str("\u{1b}]0;x\u{7}");
        ir.push_op(RenderOp::Image { rect: rect(0.0, 2.0, 12.0, 1.0), uri, alt });
    });
    assert!(screen.dump().chars().all(|c| c == '\n' || !c.is_control()));
}

#[test]
fn hostile_geometry_is_inert() {
    let nan = f32::NAN;
    one(|ir| {
        push_fill(ir, rect(nan, 0.0, 5.0, 5.0), rgb(1, 1, 1));
        push_fill(ir, rect(-1.0e30, -1.0e30, 2.0e30, 2.0e30), rgb(1, 1, 1));
        push_stroke(ir, rect(0.0, 0.0, f32::INFINITY, 2.0), rgb(1, 1, 1));
        push_text(ir, f32::NEG_INFINITY, 0.0, "x", rgb(1, 1, 1));
        push_text(ir, -50.0, 1.0, "wide \u{4e2d} text running far left", rgb(1, 1, 1));
        let p1 = ir.push_points(&[(nan, 0.0), (1.0e30, -1.0e30), (3.0, 3.0)]);
        ir.push_op(RenderOp::Polyline { points: p1, width: 1.0, cap: StrokeCap::Butt, join: StrokeJoin::Miter, color: rgb(1, 1, 1) });
        let p2 = ir.push_points(&[(0.0, 0.0), (nan, 3.0), (3.0, 3.0)]);
        ir.push_op(RenderOp::Polygon { points: p2, fill: FillPaint::Solid(rgb(1, 1, 1)) });
        ir.push_op(RenderOp::ClipPop);
    });
}

#[test]
fn a_clip_never_corrupts_a_wide_cluster_it_cuts() {
    let white = rgb(255, 255, 255);
    let before = one(|ir| {
        push_fill(ir, rect(5.0, 0.0, 2.0, 1.0), rgb(1, 2, 3));
        push_text(ir, 5.0, 0.0, "\u{4e2d}", white);
    });
    // Each write kind, clipped between the two halves, leaves the whole screen as it was.
    let writers: Vec<Box<dyn Fn(&mut RenderIr)>> = vec![
        Box::new(move |ir| push_text(ir, 5.0, 0.0, "a", white)),
        Box::new(move |ir| push_text(ir, 4.0, 0.0, "ab", white)),
        Box::new(|ir| push_fill(ir, rect(0.0, 0.0, 20.0, 1.0), rgb(9, 9, 9))),
        Box::new(|ir| push_fill(ir, rect(0.0, 0.0, 20.0, 1.0), rgba(9, 9, 9, 128))),
        Box::new(move |ir| push_stroke(ir, rect(5.0, 0.0, 1.0, 1.0), white)),
        Box::new(|ir| {
            let slot_kind = ir.push_str("");
            let slot_id = ir.push_str("");
            ir.push_op(RenderOp::Embed { rect: rect(0.0, 0.0, 20.0, 1.0), slot_kind, slot_id });
        }),
        Box::new(move |ir| {
            let points = ir.push_points(&[(5.1, 0.1), (6.9, 0.9)]);
            ir.push_op(RenderOp::Polyline { points, width: 1.0, cap: StrokeCap::Butt, join: StrokeJoin::Miter, color: white });
        }),
        Box::new(|ir| {
            let points = ir.push_points(&[(0.0, 0.0), (20.0, 0.0), (20.0, 1.0), (0.0, 1.0)]);
            ir.push_op(RenderOp::Polygon { points, fill: FillPaint::Solid(rgba(9, 9, 9, 128)) });
        }),
    ];
    for write in writers {
        for (left, width) in [(0.0, 6.0), (6.0, 14.0)] {
            let mut screen = before.clone();
            let mut ir = RenderIr::default();
            push_clip(&mut ir, rect(left, 0.0, width, 6.0));
            write(&mut ir);
            paint(&ir, &mut screen);
            well_formed(&screen);
            assert_eq!((screen.cell(5, 0), screen.cell(6, 0)), (before.cell(5, 0), before.cell(6, 0)), "clipped from {left}");
        }
    }
    // Cells wholly inside the clip are still written.
    let mut screen = before;
    let mut ir = RenderIr::default();
    push_clip(&mut ir, rect(0.0, 0.0, 6.0, 6.0));
    push_text(&mut ir, 1.0, 0.0, "ok", white);
    paint(&ir, &mut screen);
    assert_eq!(glyph(&screen, 1, 0), "o");
}
