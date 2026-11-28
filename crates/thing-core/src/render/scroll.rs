//! Scroll positions: runtime state, never a layout input. Input writes them here and render reads
//! them here, both through the one `clamp`.

use std::collections::HashMap;

use thing_contract::NodeId;

use crate::layout::LaidNode;

/// `offset` held within `[0, max_scroll]` on each axis; a NaN offset is 0, and an axis that
/// cannot scroll holds 0.
pub fn clamp(offset: (f32, f32), max_scroll: (f32, f32)) -> (f32, f32) {
    let axis = |v: f32, max: f32| if v.is_nan() || !(max > 0.0 && max.is_finite()) { 0.0 } else { v.clamp(0.0, max) };
    (axis(offset.0, max_scroll.0), axis(offset.1, max_scroll.1))
}

/// Where each scroll node is scrolled to, in device px (Pixels) or cells (Cells), as written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScrollOffsets(HashMap<NodeId, (f32, f32)>);

impl ScrollOffsets {
    pub fn set(&mut self, node: NodeId, offset: (f32, f32)) {
        self.0.insert(node, offset);
    }

    pub fn get(&self, node: &NodeId) -> Option<(f32, f32)> {
        self.0.get(node).copied()
    }

    /// The offset a laid node is drawn at: what was written, clamped to what layout says it can
    /// scroll. A node that does not scroll, or has no offset, has none.
    pub fn of(&self, node: &LaidNode) -> (f32, f32) {
        match (self.0.get(&node.id), node.max_scroll) {
            (Some(offset), Some(max)) => clamp(*offset, max),
            _ => (0.0, 0.0),
        }
    }
}
