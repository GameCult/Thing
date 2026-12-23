//! Diff: minimal, correct, and resynchronised after non-ASCII text. The model terminal below is
//! the contract the ops are written against.

mod common;

use common::*;
use thing_contract::Rgba;
use thing_core::layout::CellStyle;
use thing_core::render::{RenderIr, RenderOp, StrokeCap, StrokeJoin};
use thing_core::text::CellText;
use thing_tui::{Cell, Op, Screen, diff, paint};

/// A terminal that obeys `Op`s: a cursor, a pen, wide clusters by the policy's widths, and the
/// rule that writing into half a wide cluster blanks the other half. Returns the cells written.
fn apply(start: &Screen, ops: &[Op]) -> (Screen, Vec<(usize, usize)>) {
    let mut screen = start.clone();
    let mut written = Vec::new();
    let mut cursor = (0usize, 0usize);
    let mut pen: (Option<Rgba>, Option<Rgba>, CellStyle) = (None, None, CellStyle::default());
    for op in ops {
        match op {
            Op::MoveTo(c, r) => cursor = (*c, *r),
            Op::Style(fg, bg, style) => pen = (fg.clone(), bg.clone(), *style),
            Op::Print(s) => {
                for (cluster, width) in CellText::new(s).clusters() {
                    let (c, r) = cursor;
                    let width = usize::from(width);
                    assert!(c + width <= screen.cols && r < screen.rows, "print leaves the screen at ({c},{r})");
                    for i in 0..width {
                        // Overwriting half a wide cluster blanks the other half.
                        let mut lead = c + i;
                        while lead > 0 && screen.cells[r * screen.cols + lead].width == 0 {
                            lead -= 1;
                        }
                        let span = usize::from(screen.cells[r * screen.cols + lead].width).max(1);
                        for k in lead..(lead + span).min(screen.cols) {
                            screen.cells[r * screen.cols + k] = Cell::blank();
                        }
                    }
                    for i in 0..width {
                        screen.cells[r * screen.cols + c + i] = Cell { glyph: if i == 0 { cluster.to_string() } else { String::new() }, width: if i == 0 { width as u8 } else { 0 }, fg: pen.0.clone(), bg: pen.1.clone(), style: pen.2 };
                        written.push((c + i, r));
                    }
                    cursor = (c + width, r);
                }
            }
        }
    }
    (screen, written)
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.below(from.len() as u64) as usize]
    }
}

const WORDS: [&str; 10] = ["a", "xyz", "\u{4e2d}", "ab\u{4e2d}\u{6587}", "e\u{301}", "\u{1f600}", "\u{17d8}z", "  ", "~", "\u{4e2d}\u{4e2d}\u{4e2d}"];

fn commands(rng: &mut Rng, count: usize, cols: u64, rows: u64) -> RenderIr {
    let mut ir = RenderIr::default();
    for _ in 0..count {
        let (x, y) = (rng.below(cols + 4) as f32 - 2.0, rng.below(rows + 2) as f32 - 1.0);
        let (w, h) = (rng.below(8) as f32, rng.below(4) as f32);
        let color = rgba(rng.below(256) as u8, rng.below(256) as u8, rng.below(256) as u8, *rng.pick(&[255, 255, 128, 0]));
        match rng.below(8) {
            0 | 1 => push_fill(&mut ir, rect(x, y, w, h), color),
            2 => push_stroke(&mut ir, rect(x, y, w, h), color),
            3 | 4 | 5 => push_text(&mut ir, x, y, *rng.pick(&WORDS), color),
            6 => {
                let points = ir.push_points(&[(x, y), (x + w, y + h)]);
                ir.push_op(RenderOp::Polyline { points, width: 1.0, cap: StrokeCap::Butt, join: StrokeJoin::Miter, color });
            }
            _ => {
                let slot_kind = ir.push_str("");
                let slot_id = ir.push_str("");
                ir.push_op(RenderOp::Embed { rect: rect(x, y, w.min(3.0), h.min(2.0)), slot_kind, slot_id });
            }
        }
    }
    ir
}

/// A cell is written only as part of a cluster holding a changed cell.
fn units_touched(old: &Screen, new: &Screen, written: &[(usize, usize)]) {
    for &(c, r) in written {
        let mut lead = c;
        while lead > 0 && new.cells[r * new.cols + lead].width == 0 {
            lead -= 1;
        }
        let span = usize::from(new.cells[r * new.cols + lead].width).max(1);
        let changed = (lead..lead + span).any(|k| old.cells[r * old.cols + k] != new.cells[r * new.cols + k]);
        assert!(changed, "({c},{r}) was rewritten and nothing in its cluster changed");
    }
}

#[test]
fn applying_the_diff_gives_the_new_screen() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for round in 0..400 {
        let (cols, rows) = (24, 6);
        let mut old = Screen::new(cols, rows);
        paint(&commands(&mut rng, 10, 24, 6), &mut old);
        let mut new = old.clone();
        paint(&commands(&mut rng, 1 + round % 6, 24, 6), &mut new);
        well_formed(&old);
        well_formed(&new);
        let ops = diff(&old, &new);
        let (got, written) = apply(&old, &ops);
        assert_eq!(got, new, "round {round}: {ops:?}");
        units_touched(&old, &new, &written);
        if old == new {
            assert!(ops.is_empty());
        }
    }
}

#[test]
fn a_resize_repaints_every_cell() {
    let mut rng = Rng(7);
    for _ in 0..40 {
        let mut old = Screen::new(10, 4);
        paint(&commands(&mut rng, 6, 10, 4), &mut old);
        let mut new = Screen::new(14, 5);
        paint(&commands(&mut rng, 8, 14, 5), &mut new);
        let ops = diff(&old, &new);
        // The terminal was cleared by the resize.
        let (got, written) = apply(&Screen::new(14, 5), &ops);
        assert_eq!(got, new);
        assert_eq!(written.len(), 14 * 5);
    }
}

#[test]
fn equal_screens_need_nothing() {
    let mut screen = Screen::new(10, 3);
    let mut ir = RenderIr::default();
    push_text(&mut ir, 1.0, 1.0, "\u{4e2d}a", rgb(1, 2, 3));
    paint(&ir, &mut screen);
    assert_eq!(diff(&screen, &screen.clone()), vec![]);
}

#[test]
fn one_changed_cell_is_move_style_print() {
    let old = Screen::new(10, 3);
    let mut new = old.clone();
    let mut ir = RenderIr::default();
    push_text(&mut ir, 4.0, 1.0, "q", rgb(1, 2, 3));
    paint(&ir, &mut new);
    assert_eq!(diff(&old, &new), vec![Op::MoveTo(4, 1), Op::Style(Some(rgb(1, 2, 3)), None, CellStyle::default()), Op::Print("q".to_string())]);
}

#[test]
fn a_contiguous_run_is_one_move_and_one_print() {
    let old = Screen::new(10, 3);
    let mut new = old.clone();
    let mut ir = RenderIr::default();
    push_text(&mut ir, 2.0, 0.0, "abc", rgb(1, 2, 3));
    paint(&ir, &mut new);
    let ops = diff(&old, &new);
    assert_eq!(ops, vec![Op::MoveTo(2, 0), Op::Style(Some(rgb(1, 2, 3)), None, CellStyle::default()), Op::Print("abc".to_string())]);
    // A new style mid-run is a Style, not a move.
    let mut new = old.clone();
    let mut ir = RenderIr::default();
    push_text(&mut ir, 2.0, 0.0, "a", rgb(1, 2, 3));
    push_text(&mut ir, 3.0, 0.0, "b", rgb(4, 5, 6));
    paint(&ir, &mut new);
    let ops = diff(&old, &new);
    assert_eq!(ops.iter().filter(|op| matches!(op, Op::MoveTo(..))).count(), 1);
    assert_eq!(ops.iter().filter(|op| matches!(op, Op::Style(..))).count(), 2);
}

#[test]
fn ascii_after_a_wide_cluster_resynchronises() {
    let old = Screen::new(20, 2);
    let mut new = old.clone();
    let mut ir = RenderIr::default();
    push_text(&mut ir, 5.0, 0.0, "\u{4e2d}", rgb(1, 2, 3));
    push_text(&mut ir, 7.0, 0.0, "a", rgb(1, 2, 3));
    paint(&ir, &mut new);
    let pen = Op::Style(Some(rgb(1, 2, 3)), None, CellStyle::default());
    assert_eq!(diff(&old, &new), vec![Op::MoveTo(5, 0), pen, Op::Print("\u{4e2d}".to_string()), Op::MoveTo(7, 0), Op::Print("a".to_string())]);
}

#[test]
fn a_changed_half_repaints_the_whole_cluster() {
    let mut old = Screen::new(20, 2);
    let mut ir = RenderIr::default();
    push_text(&mut ir, 5.0, 0.0, "\u{4e2d}", rgb(1, 2, 3));
    paint(&ir, &mut old);
    let mut new = old.clone();
    // Only the right half's cell differs: its background.
    new.cells[6].bg = Some(rgb(9, 9, 9));
    new.cells[5].bg = Some(rgb(9, 9, 9));
    let ops = diff(&old, &new);
    assert!(ops.contains(&Op::Print("\u{4e2d}".to_string())), "{ops:?}");
    let (got, _) = apply(&old, &ops);
    assert_eq!(got, new);
}

#[test]
fn a_resize_prints_every_cell() {
    let old = Screen::new(4, 2);
    let new = Screen::new(6, 3);
    let printed: usize = diff(&old, &new).iter().map(|op| if let Op::Print(s) = op { s.chars().count() } else { 0 }).sum();
    assert_eq!(printed, 18);
}

#[test]
fn a_change_of_rows_alone_prints_every_cell() {
    let printed = |ops: Vec<Op>| ops.iter().map(|op| if let Op::Print(s) = op { s.chars().count() } else { 0 }).sum::<usize>();
    assert_eq!(printed(diff(&Screen::new(4, 2), &Screen::new(4, 3))), 12);
}
