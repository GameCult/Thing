//! The cell buffer: what every terminal cell holds. The headless mode and the live frame buffer
//! are the same type.

use std::fmt::Write;

use thing_contract::Rgba;
use thing_core::layout::CellStyle;

/// One terminal cell. `width` is the columns the cluster in `glyph` takes, written in its lead
/// cell; the cells to its right hold `width` 0 and an empty glyph (the continuation of the wide
/// cluster to their left). `None` colours are the terminal's defaults. `glyph` is never a control
/// character or part of an escape sequence: text reaches it only as a sanitized `CellText`.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub glyph: String,
    pub width: u8,
    pub fg: Option<Rgba>,
    pub bg: Option<Rgba>,
    pub style: CellStyle,
}

impl Cell {
    /// A space in default colours.
    pub fn blank() -> Self {
        Self { glyph: " ".to_string(), width: 1, fg: None, bg: None, style: CellStyle::default() }
    }

    pub fn is_continuation(&self) -> bool {
        self.width == 0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    pub cols: usize,
    pub rows: usize,
    /// Row-major, `cols * rows` cells.
    pub cells: Vec<Cell>,
}

impl Screen {
    pub fn new(cols: usize, rows: usize) -> Self {
        Self { cols, rows, cells: vec![Cell::blank(); cols * rows] }
    }

    pub fn cell(&self, col: usize, row: usize) -> Option<&Cell> {
        (col < self.cols && row < self.rows).then(|| &self.cells[row * self.cols + col])
    }

    pub(crate) fn at(&mut self, col: usize, row: usize) -> &mut Cell {
        &mut self.cells[row * self.cols + col]
    }

    /// The wide cluster holding `(col, row)`: its lead column and its width in cells (1 for a
    /// narrow cell).
    pub(crate) fn unit(&self, col: usize, row: usize) -> (usize, usize) {
        let mut lead = col;
        while lead > 0 && self.cells[row * self.cols + lead].width == 0 {
            lead -= 1;
        }
        let width = usize::from(self.cells[row * self.cols + lead].width).clamp(1, self.cols - lead);
        (lead, width)
    }

    /// Replace the cluster holding `(col, row)`, both halves of a wide one, with blanks.
    pub(crate) fn blank_unit(&mut self, col: usize, row: usize) {
        let (lead, width) = self.unit(col, row);
        for c in lead..lead + width {
            let cell = self.at(c, row);
            cell.glyph = " ".to_string();
            cell.width = 1;
            cell.fg = None;
            cell.style = CellStyle::default();
        }
    }

    /// The screen as text: one line per row (continuation cells omitted), then one `style` line per
    /// run of equal `(fg, bg, flags)` cells: `row col len fg bg flags`, `-` for a default colour
    /// or no flag.
    pub fn dump(&self) -> String {
        let mut out = String::new();
        for row in 0..self.rows {
            for cell in &self.cells[row * self.cols..(row + 1) * self.cols] {
                out += &cell.glyph;
            }
            out.push('\n');
        }
        for row in 0..self.rows {
            let cells = &self.cells[row * self.cols..(row + 1) * self.cols];
            let mut start = 0;
            while start < cells.len() {
                let key = |c: &Cell| (c.fg.clone(), c.bg.clone(), c.style);
                let mut end = start + 1;
                while end < cells.len() && key(&cells[end]) == key(&cells[start]) {
                    end += 1;
                }
                let cell = &cells[start];
                let flags = format!(
                    "{}{}{}",
                    if cell.style.bold { "b" } else { "" },
                    if cell.style.italic { "i" } else { "" },
                    if cell.style.underline { "u" } else { "" }
                );
                let _ = writeln!(out, "style {row} {start} {} {} {} {}", end - start, hex(&cell.fg), hex(&cell.bg), if flags.is_empty() { "-" } else { &flags });
                start = end;
            }
        }
        out
    }
}

fn hex(color: &Option<Rgba>) -> String {
    match color {
        Some(c) => format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b),
        None => "-".to_string(),
    }
}
