//! Shared test helpers: command builders and the screen's well-formedness check.
#![allow(dead_code)]

use thing_contract::Rgba;
use thing_core::layout::{CellStyle, Rect};
use thing_core::render::{CornerRadii, FillPaint, RenderIr, RenderOp, TextRunRef};
use thing_core::text::CellText;
use thing_tui::Screen;

pub fn rgb(r: u8, g: u8, b: u8) -> Rgba {
    Rgba { r, g, b, a: 255 }
}

pub fn rgba(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    Rgba { r, g, b, a }
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

pub fn push_fill(ir: &mut RenderIr, r: Rect, color: Rgba) {
    ir.push_op(RenderOp::FillRect { rect: r, radii: CornerRadii::ZERO, fill: FillPaint::Solid(color), shadow: None });
}

pub fn push_stroke(ir: &mut RenderIr, r: Rect, color: Rgba) {
    ir.push_op(RenderOp::StrokeRect { rect: r, radii: CornerRadii::ZERO, width: 1.0, fill: FillPaint::Solid(color), shadow: None });
}

pub fn push_text(ir: &mut RenderIr, x: f32, y: f32, s: &str, color: Rgba) {
    let text = ir.push_cell_text(CellText::new(s));
    ir.push_op(RenderOp::Text { origin: (x, y), run: TextRunRef::Cells { text, style: CellStyle::default() }, color, shadow: None });
}

pub fn push_clip(ir: &mut RenderIr, r: Rect) {
    ir.push_op(RenderOp::ClipPush { rect: r, radii: CornerRadii::ZERO });
}

/// The glyph at `(col, row)`.
pub fn glyph(screen: &Screen, col: usize, row: usize) -> &str {
    &screen.cell(col, row).expect("on screen").glyph
}

/// What the screen must always be: no control character in any glyph, every wide lead followed by
/// exactly its width less one continuation cells, no continuation without its lead.
pub fn well_formed(screen: &Screen) {
    assert_eq!(screen.cells.len(), screen.cols * screen.rows);
    for row in 0..screen.rows {
        let mut col = 0;
        while col < screen.cols {
            let cell = screen.cell(col, row).unwrap();
            assert!(cell.width >= 1, "({col},{row}) is a continuation with no lead");
            assert!(!cell.glyph.is_empty() && !cell.glyph.chars().any(char::is_control), "({col},{row}) holds {:?}", cell.glyph);
            let width = usize::from(cell.width);
            assert!(col + width <= screen.cols, "({col},{row}) wide cluster leaves the screen");
            for i in 1..width {
                let cont = screen.cell(col + i, row).unwrap();
                assert!(cont.width == 0 && cont.glyph.is_empty(), "({},{row}) should continue ({col},{row})", col + i);
            }
            col += width;
        }
    }
}
