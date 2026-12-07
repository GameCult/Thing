//! Terminal text: what a string is made of in a cell grid. The one owner of every Cells width and
//! line break (Pixels text is the shaper's, behind the same `Measure` seam).

mod cells;
mod pixels;

pub use cells::{CellMeasure, CellText};
pub use pixels::{FontError, PixelMeasure};
