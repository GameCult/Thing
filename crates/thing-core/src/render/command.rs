//! The closed render-command list. Paint order is emission order: nothing carries a stacking value
//! or an escape hatch. Coordinates are f32 logical px (Pixels) or cells (Cells), already divided
//! by the scale; colours are literals, so a theme token cannot reach a backend by type.

use thing_contract::Rgba;

use crate::layout::{Rect, Run};

#[derive(Clone, Debug, PartialEq)]
pub enum RenderCommand {
    FillRect { rect: Rect, radius: f32, color: Rgba },
    StrokeRect { rect: Rect, radius: f32, width: f32, color: Rgba },
    /// One line of text at `origin` (its top-left).
    Text { origin: (f32, f32), run: Run, color: Rgba },
    Image { rect: Rect, uri: String, alt: String },
    ClipPush { rect: Rect, radius: f32 },
    ClipPop,
    Polyline { points: Vec<(f32, f32)>, width: f32, color: Rgba },
    Polygon { points: Vec<(f32, f32)>, color: Rgba },
    Embed { rect: Rect, slot_kind: String, slot_id: String },
}

/// Whether every ClipPush has its ClipPop, nested, and no ClipPop comes first.
pub fn balanced(commands: &[RenderCommand]) -> bool {
    let mut open = 0usize;
    for command in commands {
        match command {
            RenderCommand::ClipPush { .. } => open += 1,
            RenderCommand::ClipPop => match open.checked_sub(1) {
                Some(rest) => open = rest,
                None => return false,
            },
            _ => {}
        }
    }
    open == 0
}
