//! The overlay pass: each Overlay is its own Taffy root, laid out against its anchor after the
//! main pass and appended after every main-tree node, which is the paint order (overlays last).
//! The viewport and a node anchor share one placement: the anchor's rect is the overlay's origin
//! and size.

use std::collections::HashMap;

use thing_contract::{Anchor, NodeId, OverlayNode};

use super::measure::Device;
use super::tree::{self, Top};
use super::{LaidNode, LayoutError, Measure, Rect, solve};
use crate::bind::BoundTree;
use crate::diagnostic::{Code, Diagnostic};

/// Lay out `first` and every Overlay nested in them: each Overlay before the Overlays inside it,
/// in document order, so an anchor inside an earlier Overlay resolves. An anchor that is not laid
/// (hidden, absent) places the overlay against the viewport and is named once.
pub(super) fn place_all<'a>(
    tree: &'a BoundTree,
    dev: Device,
    viewport: (f32, f32),
    first: Vec<&'a OverlayNode>,
    measure: &mut dyn Measure,
    nodes: &mut Vec<LaidNode>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), LayoutError> {
    let mut rects: HashMap<NodeId, Rect> = nodes.iter().map(|n| (n.id.clone(), n.rect)).collect();
    let mut pending: Vec<&OverlayNode> = first;
    pending.reverse();
    while let Some(overlay) = pending.pop() {
        let anchor = match &overlay.anchor {
            Anchor::Viewport => Rect { x: 0.0, y: 0.0, w: viewport.0, h: viewport.1 },
            Anchor::Node(anchor) => match rects.get(&anchor.node) {
                Some(rect) => *rect,
                None => {
                    diagnostics.push(Diagnostic {
                        code: Code::OverlayAnchorMissing,
                        surface: tree.resolved().document().record_key(),
                        node: Some(overlay.common.id.clone()),
                        detail: anchor.node.as_str().to_string(),
                    });
                    Rect { x: 0.0, y: 0.0, w: viewport.0, h: viewport.1 }
                }
            },
        };
        let built = tree::build(tree, dev, Top::Overlay(overlay), (anchor.w, anchor.h), measure);
        let start = nodes.len();
        let nested = solve(tree, built, dev, (anchor.w, anchor.h), (anchor.x, anchor.y), measure, nodes, diagnostics)?;
        for node in &nodes[start..] {
            rects.entry(node.id.clone()).or_insert(node.rect);
        }
        pending.extend(nested.into_iter().rev());
    }
    Ok(())
}
