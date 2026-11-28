//! Paint: the table, the clip stack, wide clusters, colour, braille and polygon coverage.

mod common;

use common::*;
use thing_core::layout::{CellStyle, Run};
use thing_core::render::RenderCommand;
use thing_core::text::CellText;
use thing_tui::{Representation, Screen, paint, representation};

fn blank() -> Screen {
    Screen::new(20, 6)
}

fn one(command: RenderCommand) -> Screen {
    let mut screen = blank();
    paint(&[command], &mut screen);
    well_formed(&screen);
    screen
}

#[test]
fn every_variant_changes_a_cell() {
    let red = rgb(255, 0, 0);
    let a = rect(2.0, 1.0, 6.0, 3.0);
    let commands = [
        fill(a, red.clone()),
        stroke(a, red.clone()),
        text(1.0, 1.0, "hi", red.clone()),
        RenderCommand::Image { rect: a, uri: "u".into(), alt: "alt".into() },
        RenderCommand::Polyline { points: vec![(1.0, 1.0), (5.0, 3.0)], width: 1.0, color: red.clone() },
        RenderCommand::Polygon { points: vec![(0.0, 0.0), (6.0, 0.0), (0.0, 4.0)], color: red.clone() },
        RenderCommand::Embed { rect: a, slot_kind: "k".into(), slot_id: "i".into() },
    ];
    for command in commands {
        let mut screen = blank();
        // An embed resets cells to the default: give it something to reset.
        if matches!(command, RenderCommand::Embed { .. }) {
            paint(&[fill(a, red.clone())], &mut screen);
        }
        let before = screen.clone();
        paint(std::slice::from_ref(&command), &mut screen);
        assert_ne!(screen, before, "{command:?} changed nothing");
        let _ = representation(&command);
    }
    assert_eq!(representation(&RenderCommand::ClipPop), Representation::Drawn);
    assert!(matches!(representation(&RenderCommand::Polyline { points: vec![], width: 1.0, color: red }), Representation::Approximated(_)));
}

#[test]
fn a_cell_is_covered_by_its_centre() {
    // x 0.4..2.6 covers the centres 0.5, 1.5 and 2.5: cells 0, 1, 2.
    let screen = one(fill(rect(0.4, 0.0, 2.2, 1.0), rgb(1, 2, 3)));
    let painted: Vec<usize> = (0..6).filter(|&c| screen.cell(c, 0).unwrap().bg.is_some()).collect();
    assert_eq!(painted, vec![0, 1, 2]);
    // x 0.6 starts past the first centre.
    let screen = one(fill(rect(0.6, 0.0, 1.0, 1.0), rgb(1, 2, 3)));
    let painted: Vec<usize> = (0..6).filter(|&c| screen.cell(c, 0).unwrap().bg.is_some()).collect();
    assert_eq!(painted, vec![1]);
}

#[test]
fn clip_bounds_writes_and_pop_restores() {
    let red = rgb(255, 0, 0);
    let mut screen = blank();
    let commands = [
        clip(rect(2.0, 1.0, 4.0, 2.0)),
        fill(rect(0.0, 0.0, 20.0, 6.0), red.clone()),
        text(0.0, 1.0, "abcdefghij", rgb(0, 255, 0)),
        text(0.0, 0.0, "outside", rgb(0, 255, 0)),
        RenderCommand::ClipPop,
        fill(rect(10.0, 4.0, 2.0, 1.0), rgb(0, 0, 255)),
        RenderCommand::ClipPop,
    ];
    paint(&commands, &mut screen);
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
    let mut screen = blank();
    paint(&[clip(rect(0.0, 0.0, 4.0, 4.0)), clip(rect(2.0, 2.0, 10.0, 10.0)), fill(rect(0.0, 0.0, 20.0, 6.0), red)], &mut screen);
    let lit: Vec<(usize, usize)> = (0..6).flat_map(|r| (0..20).map(move |c| (c, r))).filter(|&(c, r)| screen.cell(c, r).unwrap().bg.is_some()).collect();
    assert_eq!(lit, vec![(2, 2), (3, 2), (2, 3), (3, 3)]);
}

#[test]
fn wide_clusters_take_their_width() {
    let white = rgb(255, 255, 255);
    let mut screen = blank();
    paint(&[text(5.0, 0.0, "\u{4e2d}", white.clone())], &mut screen);
    well_formed(&screen);
    assert_eq!((glyph(&screen, 5, 0), screen.cell(5, 0).unwrap().width), ("\u{4e2d}", 2));
    assert_eq!((glyph(&screen, 6, 0), screen.cell(6, 0).unwrap().width), ("", 0));
    // Writing into the right half blanks the left.
    paint(&[text(6.0, 0.0, "a", white.clone())], &mut screen);
    well_formed(&screen);
    assert_eq!((glyph(&screen, 5, 0), glyph(&screen, 6, 0)), (" ", "a"));
    // Writing into the left half blanks the right.
    let mut screen = blank();
    paint(&[text(5.0, 0.0, "\u{4e2d}", white.clone()), text(5.0, 0.0, "a", white.clone())], &mut screen);
    well_formed(&screen);
    assert_eq!((glyph(&screen, 5, 0), glyph(&screen, 6, 0)), ("a", " "));
    // A cluster straddling the clip edge writes a space in its visible cell.
    let mut screen = blank();
    paint(&[clip(rect(0.0, 0.0, 6.0, 6.0)), text(5.0, 0.0, "\u{4e2d}", white.clone())], &mut screen);
    well_formed(&screen);
    assert_eq!((glyph(&screen, 5, 0), glyph(&screen, 6, 0)), (" ", " "));
    // Off the screen's right edge likewise.
    let mut screen = blank();
    paint(&[text(19.0, 0.0, "\u{4e2d}x", white.clone())], &mut screen);
    well_formed(&screen);
    assert_eq!(glyph(&screen, 19, 0), " ");
    // A 3-wide cluster marks two continuations, and the next cluster starts after them.
    let khmer = "\u{17d8}";
    assert_eq!(CellText::new(khmer).width(), 3);
    let mut screen = blank();
    paint(&[text(2.0, 0.0, &format!("{khmer}z"), white)], &mut screen);
    well_formed(&screen);
    assert_eq!(screen.cell(2, 0).unwrap().width, 3);
    assert_eq!((screen.cell(3, 0).unwrap().width, screen.cell(4, 0).unwrap().width), (0, 0));
    assert_eq!(glyph(&screen, 5, 0), "z");
}

#[test]
fn colour_composites_over_the_cell() {
    let red = rgb(255, 0, 0);
    let mut screen = blank();
    paint(&[fill(rect(0.0, 0.0, 3.0, 1.0), red.clone()), fill(rect(0.0, 0.0, 3.0, 1.0), rgba(0, 0, 255, 51))], &mut screen);
    assert_eq!(screen.cell(1, 0).unwrap().bg, Some(rgb(204, 0, 51)));
    // A translucent fill keeps the glyph; an opaque one clears it.
    let mut screen = blank();
    paint(&[text(0.0, 0.0, "hi", rgb(9, 9, 9)), fill(rect(0.0, 0.0, 1.0, 1.0), rgba(0, 0, 255, 51)), fill(rect(1.0, 0.0, 1.0, 1.0), red.clone())], &mut screen);
    assert_eq!((glyph(&screen, 0, 0), glyph(&screen, 1, 0)), ("h", " "));
    // Text colour reaches fg, and its alpha composites onto the bg.
    let mut screen = blank();
    paint(&[fill(rect(0.0, 0.0, 2.0, 1.0), red.clone()), text(0.0, 0.0, "a", rgb(10, 20, 30)), text(1.0, 0.0, "b", rgba(0, 0, 255, 51))], &mut screen);
    assert_eq!(screen.cell(0, 0).unwrap().fg, Some(rgb(10, 20, 30)));
    assert_eq!(screen.cell(1, 0).unwrap().fg, Some(rgb(204, 0, 51)));
    assert_eq!(screen.cell(0, 0).unwrap().bg, Some(red));
    // A run's style lands in the cell.
    let style = CellStyle { bold: true, italic: false, underline: true };
    let styled = RenderCommand::Text { origin: (0.0, 0.0), run: Run::Cells { text: CellText::new("x"), style }, color: rgb(1, 1, 1) };
    assert_eq!(one(styled).cell(0, 0).unwrap().style, style);
}

#[test]
fn a_wide_cluster_has_one_background() {
    let mut screen = blank();
    paint(&[text(2.0, 0.0, "\u{4e2d}", rgb(1, 1, 1)), fill(rect(3.0, 0.0, 1.0, 1.0), rgba(255, 0, 0, 128))], &mut screen);
    well_formed(&screen);
    assert_eq!(screen.cell(2, 0).unwrap().bg, screen.cell(3, 0).unwrap().bg);
    assert!(screen.cell(2, 0).unwrap().bg.is_some());
}

#[test]
fn strokes_draw_boxes_brackets_and_columns() {
    let white = rgb(255, 255, 255);
    let screen = one(stroke(rect(1.0, 1.0, 4.0, 3.0), white.clone()));
    let row = |r: usize| (0..6).map(|c| glyph(&screen, c, r)).collect::<String>();
    assert_eq!((row(1), row(2), row(3)), (" \u{250c}\u{2500}\u{2500}\u{2510} ".to_string(), " \u{2502}  \u{2502} ".to_string(), " \u{2514}\u{2500}\u{2500}\u{2518} ".to_string()));
    let round = one(RenderCommand::StrokeRect { rect: rect(1.0, 1.0, 4.0, 3.0), radius: 2.0, width: 1.0, color: white.clone() });
    assert_eq!((glyph(&round, 1, 1), glyph(&round, 4, 3)), ("\u{256d}", "\u{256f}"));
    let bracket = one(stroke(rect(2.0, 1.0, 5.0, 1.0), white.clone()));
    assert_eq!((glyph(&bracket, 2, 1), glyph(&bracket, 3, 1), glyph(&bracket, 6, 1)), ("[", " ", "]"));
    let column = one(stroke(rect(2.0, 1.0, 1.0, 3.0), white));
    assert_eq!((glyph(&column, 2, 1), glyph(&column, 2, 3), glyph(&column, 2, 4)), ("\u{2502}", "\u{2502}", " "));
}

#[test]
fn braille_dots() {
    let white = rgb(255, 255, 255);
    // Across two cells on dot row 2: bits 0x04 and 0x20 in each.
    let screen = one(RenderCommand::Polyline { points: vec![(0.25, 0.5), (1.75, 0.5)], width: 3.0, color: white.clone() });
    assert_eq!((glyph(&screen, 0, 0), glyph(&screen, 1, 0), glyph(&screen, 2, 0)), ("\u{2824}", "\u{2824}", " "));
    // Two polylines in one cell OR their dots.
    let mut screen = blank();
    paint(
        &[
            RenderCommand::Polyline { points: vec![(0.1, 0.1)], width: 1.0, color: white.clone() },
            RenderCommand::Polyline { points: vec![(0.6, 0.9)], width: 1.0, color: white.clone() },
        ],
        &mut screen,
    );
    assert_eq!(glyph(&screen, 0, 0), "\u{2881}");
    assert_eq!(screen.cell(0, 0).unwrap().fg, Some(white.clone()));
    // A vertical line down one dot column fills it.
    let screen = one(RenderCommand::Polyline { points: vec![(0.1, 0.0), (0.1, 0.99)], width: 1.0, color: white });
    assert_eq!(glyph(&screen, 0, 0), "\u{2847}");
}

#[test]
fn polygon_covers_cells_whose_centre_is_inside() {
    let screen = one(RenderCommand::Polygon { points: vec![(0.0, 0.0), (4.0, 0.0), (0.0, 4.0)], color: rgb(5, 6, 7) });
    let row = |r: usize| (0..6).filter(|&c| screen.cell(c, r).unwrap().bg.is_some()).collect::<Vec<_>>();
    assert_eq!((row(0), row(1), row(2), row(3)), (vec![0, 1, 2], vec![0, 1], vec![0], vec![]));
    // Even-odd: a square with a square traced inside it leaves a hole.
    let ring = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0), (0.0, 0.0), (2.0, 2.0), (2.0, 4.0), (4.0, 4.0), (4.0, 2.0), (2.0, 2.0)];
    let screen = one(RenderCommand::Polygon { points: ring, color: rgb(5, 6, 7) });
    assert!(screen.cell(0, 0).unwrap().bg.is_some() && screen.cell(2, 2).unwrap().bg.is_none() && screen.cell(5, 5).unwrap().bg.is_some());
}

#[test]
fn image_shades_and_labels() {
    let screen = one(RenderCommand::Image { rect: rect(1.0, 1.0, 5.0, 2.0), uri: "u".into(), alt: "ab\u{4e2d}cd".into() });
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
    let painted = paint(
        &[fill(rect(0.0, 0.0, 20.0, 6.0), rgb(1, 2, 3)), text(2.0, 1.0, "xyz", rgb(9, 9, 9)), RenderCommand::Embed { rect: target, slot_kind: "kind".into(), slot_id: "id".into() }],
        &mut screen,
    );
    assert_eq!(painted.embeds, vec![(target, "kind".to_string(), "id".to_string())]);
    assert_eq!(*screen.cell(3, 2).unwrap(), thing_tui::Cell::blank());
    assert_eq!(screen.cell(5, 2).unwrap().bg, Some(rgb(1, 2, 3)));
}

#[test]
fn no_control_character_reaches_the_screen() {
    let mut screen = blank();
    let alt = RenderCommand::Image { rect: rect(0.0, 2.0, 12.0, 1.0), uri: String::new(), alt: "\u{1b}]0;x\u{7}".into() };
    paint(&[text(0.0, 0.0, "a\u{1b}[31mb\tc\u{7f}\r\n", rgb(1, 1, 1)), alt], &mut screen);
    well_formed(&screen);
    assert!(screen.dump().chars().all(|c| c == '\n' || !c.is_control()));
}

#[test]
fn hostile_geometry_is_inert() {
    let nan = f32::NAN;
    let mut screen = blank();
    let commands = [
        fill(rect(nan, 0.0, 5.0, 5.0), rgb(1, 1, 1)),
        fill(rect(-1.0e30, -1.0e30, 2.0e30, 2.0e30), rgb(1, 1, 1)),
        stroke(rect(0.0, 0.0, f32::INFINITY, 2.0), rgb(1, 1, 1)),
        text(f32::NEG_INFINITY, 0.0, "x", rgb(1, 1, 1)),
        text(-50.0, 1.0, "wide \u{4e2d} text running far left", rgb(1, 1, 1)),
        RenderCommand::Polyline { points: vec![(nan, 0.0), (1.0e30, -1.0e30), (3.0, 3.0)], width: 1.0, color: rgb(1, 1, 1) },
        RenderCommand::Polygon { points: vec![(0.0, 0.0), (nan, 3.0), (3.0, 3.0)], color: rgb(1, 1, 1) },
        RenderCommand::ClipPop,
    ];
    paint(&commands, &mut screen);
    well_formed(&screen);
}

#[test]
fn a_clip_never_corrupts_a_wide_cluster_it_cuts() {
    let white = rgb(255, 255, 255);
    let wide = || {
        let mut screen = blank();
        paint(&[fill(rect(5.0, 0.0, 2.0, 1.0), rgb(1, 2, 3)), text(5.0, 0.0, "\u{4e2d}", white.clone())], &mut screen);
        screen
    };
    let before = wide();
    // Each write kind, clipped between the two halves, leaves the whole screen as it was.
    let writes = [
        text(5.0, 0.0, "a", white.clone()),
        text(4.0, 0.0, "ab", white.clone()),
        fill(rect(0.0, 0.0, 20.0, 1.0), rgb(9, 9, 9)),
        fill(rect(0.0, 0.0, 20.0, 1.0), rgba(9, 9, 9, 128)),
        stroke(rect(5.0, 0.0, 1.0, 1.0), white.clone()),
        RenderCommand::Embed { rect: rect(0.0, 0.0, 20.0, 1.0), slot_kind: String::new(), slot_id: String::new() },
        RenderCommand::Polyline { points: vec![(5.1, 0.1), (6.9, 0.9)], width: 1.0, color: white.clone() },
        RenderCommand::Polygon { points: vec![(0.0, 0.0), (20.0, 0.0), (20.0, 1.0), (0.0, 1.0)], color: rgba(9, 9, 9, 128) },
    ];
    for write in writes {
        for (left, width) in [(0.0, 6.0), (6.0, 14.0)] {
            let mut screen = before.clone();
            paint(&[clip(rect(left, 0.0, width, 6.0)), write.clone()], &mut screen);
            well_formed(&screen);
            assert_eq!((screen.cell(5, 0), screen.cell(6, 0)), (before.cell(5, 0), before.cell(6, 0)), "{write:?} clipped from {left}");
        }
    }
    // Cells wholly inside the clip are still written.
    let mut screen = before.clone();
    paint(&[clip(rect(0.0, 0.0, 6.0, 6.0)), text(1.0, 0.0, "ok", white)], &mut screen);
    assert_eq!(glyph(&screen, 1, 0), "o");
}
