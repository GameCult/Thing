//! Two screens into the terminal operations between them: only the cells that changed, one move
//! per contiguous run, a style only when it changes.

use thing_contract::Rgba;
use thing_core::layout::CellStyle;

use crate::screen::{Cell, Screen};

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    MoveTo(usize, usize),
    Style(Option<Rgba>, Option<Rgba>, CellStyle),
    Print(String),
}

type Pen = (Option<Rgba>, Option<Rgba>, CellStyle);

fn pen(cell: &Cell) -> Pen {
    (cell.fg.clone(), cell.bg.clone(), cell.style)
}

struct Writer {
    ops: Vec<Op>,
    text: String,
    /// Where the next printed cell lands, when that is known.
    cursor: Option<(usize, usize)>,
    pen: Option<Pen>,
}

impl Writer {
    fn flush(&mut self) {
        if !self.text.is_empty() {
            self.ops.push(Op::Print(std::mem::take(&mut self.text)));
        }
    }
}

/// The operations that turn a terminal showing `old` into one showing `new`. A wide cluster is
/// repainted whole when either half changed. After a non-ASCII cluster the cursor is not trusted
/// (a terminal may draw it at another width than the policy), so the next print moves first. A
/// screen of another size repaints every cell.
pub fn diff(old: &Screen, new: &Screen) -> Vec<Op> {
    let same = (old.cols, old.rows) == (new.cols, new.rows);
    let mut w = Writer { ops: Vec::new(), text: String::new(), cursor: None, pen: None };
    for row in 0..new.rows {
        let mut col = 0;
        while col < new.cols {
            let at = row * new.cols + col;
            let cell = &new.cells[at];
            let width = usize::from(cell.width).clamp(1, new.cols - col);
            if same && new.cells[at..at + width] == old.cells[at..at + width] {
                col += width;
                continue;
            }
            let wanted = pen(cell);
            let moves = w.cursor != Some((col, row));
            let restyle = w.pen.as_ref() != Some(&wanted);
            if moves || restyle {
                w.flush();
            }
            if moves {
                w.ops.push(Op::MoveTo(col, row));
            }
            if restyle {
                w.ops.push(Op::Style(wanted.0.clone(), wanted.1.clone(), wanted.2));
                w.pen = Some(wanted);
            }
            w.text += &cell.glyph;
            w.cursor = (col + width < new.cols).then_some((col + width, row));
            if !cell.glyph.is_ascii() {
                w.flush();
                w.cursor = None;
            }
            col += width;
        }
    }
    w.flush();
    w.ops
}
