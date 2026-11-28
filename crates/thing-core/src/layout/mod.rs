//! Layout: a `BoundTree` and a `LayoutFrame` become the geometry of every node, solved by Taffy
//! (the one solver) and handed back as plain rectangles. A pure function: it reads no port, no
//! clock and no state, builds a fresh Taffy tree per call and keeps none.
//!
//! Pixels mode runs the solver in device pixels (every Px length and every measured size is
//! multiplied by the scale factor at the one adapter) with Taffy's cumulative rounding, so every
//! edge lands on a device pixel and adjacent boxes share it. Cells mode ignores the scale. The
//! viewport is a block container the document root flows in, and is not itself in the output.
//! Overlays are out of flow: after the main pass each is laid out as its own root against its anchor
//! and appended after every main-tree node.

mod measure;
mod overlay;
mod style;
mod tree;

use taffy::{AvailableSpace, Size, compute_leaf_layout};
use measure::Device;
use thing_contract::{NodeId, OverlayNode};

pub use measure::{Avail, CellStyle, Constraint, FontId, Glyph, Leaf, Measure, Run, TextLayout, TextLine, TextRequest};
pub(crate) use measure::MAX_DEVICE;

use crate::bind::BoundTree;
use crate::diagnostic::{Code, Diagnostic};

/// The stack one level of nesting takes inside Taffy's recursion, worst of Flex, Grid, Block and
/// scroll boxes, measured in a debug build by `stack_per_level` in tests/layout.rs, doubled.
/// Taffy recurses natively and nothing in it can be wrapped per level, so the walk's depth is
/// known first and the one segment is sized for it.
const STACK_PER_LEVEL: usize = 96 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Metrics {
    Pixels,
    Cells,
}

/// The room one layout fills. `viewport` is logical px (Pixels) or cells (Cells); `scale` is the
/// device pixels per logical px and is ignored in Cells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutFrame {
    pub viewport: (f32, f32),
    pub scale: f32,
    pub metrics: Metrics,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// One node's geometry. `rect` is the absolute border box in device px (Pixels) or cells, and is
/// unscrolled. `parent` indexes the nearest laid ancestor in `LaidTree.nodes` (none for the
/// document root and every overlay root). `content` is the scrollable content size of an
/// `Overflow::Scroll` node; `clip` is the padding box (the border box inset by the laid border)
/// of a Clip or Scroll node.
#[derive(Clone, Debug, PartialEq)]
pub struct LaidNode {
    pub id: NodeId,
    pub parent: Option<u32>,
    pub rect: Rect,
    pub content: Option<(f32, f32)>,
    /// How far `content` reaches past the padding box, never negative: the furthest the content
    /// may scroll. Input clamps its position here; render and hit-test translate the children by
    /// it. Layout never sees a scroll position, so a scroll never re-runs layout.
    pub max_scroll: Option<(f32, f32)>,
    pub clip: Option<Rect>,
}

/// Every laid node in paint order (document order, Repeat instances spliced), and the style
/// values that were not legal.
#[derive(Clone, Debug, PartialEq)]
pub struct LaidTree {
    pub nodes: Vec<LaidNode>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Whole numbers stay whole, and negative zero is written as zero.
fn clean(v: f32) -> f32 {
    if v == 0.0 || !v.is_finite() { 0.0 } else { v }
}

/// Why a frame was refused: nothing is laid out in a room that is not a finite positive size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// The scale is not finite, not positive or past 1024 (Pixels only).
    Scale,
    /// A viewport side is not finite, not positive or past the length bound.
    Viewport,
}

/// Why no layout came back. The frame owner keeps the last good `LaidTree` on either and shows
/// the diagnostic of `OutOfRange` (code `LayoutOutOfRange`, naming the first offending node in
/// document order).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutError {
    Frame(FrameError),
    OutOfRange(Diagnostic),
}

impl From<FrameError> for LayoutError {
    fn from(error: FrameError) -> Self {
        LayoutError::Frame(error)
    }
}

pub fn layout(tree: &BoundTree, frame: &LayoutFrame, measure: &mut dyn Measure) -> Result<LaidTree, LayoutError> {
    let k = match frame.metrics {
        Metrics::Cells => 1.0,
        Metrics::Pixels if frame.scale.is_finite() && frame.scale > 0.0 && frame.scale <= 1024.0 => frame.scale,
        Metrics::Pixels => return Err(FrameError::Scale.into()),
    };
    let dev = Device::new(k, frame.metrics == Metrics::Cells);
    let side = |v: f32| (v.is_finite() && v > 0.0 && dev.px(v) <= MAX_DEVICE).then(|| dev.px(v));
    let (Some(vw), Some(vh)) = (side(frame.viewport.0), side(frame.viewport.1)) else {
        return Err(FrameError::Viewport.into());
    };
    let mut nodes = Vec::new();
    let mut diagnostics = Vec::new();
    let main = tree::build(tree, dev, tree::Top::Document, (vw, vh), measure);
    let overlays = solve(tree, main, dev, (vw, vh), (0.0, 0.0), measure, &mut nodes, &mut diagnostics)?;
    overlay::place_all(tree, dev, (vw, vh), overlays, measure, &mut nodes, &mut diagnostics)?;
    Ok(LaidTree { nodes, diagnostics })
}

/// Solve one built Taffy tree in `size` device px, its origin at `origin`, and append its laid
/// nodes (absolute, in entry order) and its diagnostics. Returns the Overlays the tree met in flow.
#[allow(clippy::too_many_arguments)]
fn solve<'a>(
    tree: &BoundTree,
    mut built: tree::Built<'a>,
    dev: Device,
    size: (f32, f32),
    origin: (f32, f32),
    measure: &mut dyn Measure,
    nodes: &mut Vec<LaidNode>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Vec<&'a OverlayNode>, LayoutError> {
    let tree::Built { taffy, root, entries, leaves, diagnostics: own, overlays } = &mut built;
    let space = Size { width: AvailableSpace::Definite(size.0), height: AvailableSpace::Definite(size.1) };
    // Entries come parent first, so one pass finds the deepest; the viewport and a spare few add.
    let mut depth = vec![1usize; entries.len()];
    for (i, entry) in entries.iter().enumerate() {
        depth[i] = entry.parent.map_or(1, |parent| depth[parent] + 1);
    }
    let levels = depth.iter().copied().max().unwrap_or(0) + 8;
    stacker::grow(STACK_PER_LEVEL * levels, || {
        taffy
            .compute_layout_with_measure(*root, space, |inputs, _, context, style| {
                let leaf = context.and_then(|index| leaves.get(*index));
                compute_leaf_layout(
                    inputs,
                    style,
                    |_, _| 0.0,
                    |known, space| match leaf {
                        Some(leaf) => measure::measure_leaf(measure, leaf, dev, known, space),
                        None => Size::ZERO,
                    },
                )
            })
            .expect("taffy: the root is in the tree")
    });
    let base = nodes.len();
    let mut absolute: Vec<(f32, f32)> = Vec::with_capacity(entries.len());
    for entry in entries.iter() {
        let laid = taffy.layout(entry.node).expect("taffy: node is in the tree");
        let (px, py) = entry.parent.map_or(origin, |parent| absolute[parent]);
        let (x, y) = (px + laid.location.x, py + laid.location.y);
        absolute.push((x, y));
        let (w, h) = (laid.size.width, laid.size.height);
        // Taffy's content extent is measured from the padding box. `content` is never smaller than
        // the border box; `max_scroll` is what the content reaches past the padding box.
        let reached = entry.scroll.then(|| {
            let overflow = laid.scrollable_overflow_rect.rect();
            let round = |v: f32| (v + 0.5).floor();
            (round(overflow.right), round(overflow.bottom))
        });
        let content = reached.map(|(cw, ch)| (clean(cw.max(w)), clean(ch.max(h))));
        let max_scroll = reached.map(|(cw, ch)| {
            let inner_w = w - laid.border.left - laid.border.right;
            let inner_h = h - laid.border.top - laid.border.bottom;
            (clean((cw - inner_w).max(0.0)), clean((ch - inner_h).max(0.0)))
        });
        // Precision is a property of the whole layout: a position or an extent past the bound
        // (a sum along an axis included) refuses it, so no value is silently rounded.
        let reach = [x, y, x + w, y + h, content.map_or(0.0, |c| c.0), content.map_or(0.0, |c| c.1)];
        if reach.iter().any(|v| !v.is_finite() || v.abs() > MAX_DEVICE) {
            return Err(LayoutError::OutOfRange(Diagnostic {
                code: Code::LayoutOutOfRange,
                surface: tree.resolved().document().record_key(),
                node: Some(entry.id.clone()),
                detail: "position or extent past the precision bound".to_string(),
            }));
        }
        let clip = entry.clip.then(|| Rect {
            x: clean(x + laid.border.left),
            y: clean(y + laid.border.top),
            w: clean(w - laid.border.left - laid.border.right),
            h: clean(h - laid.border.top - laid.border.bottom),
        });
        nodes.push(LaidNode {
            id: entry.id.clone(),
            parent: entry.parent.map(|parent| (base + parent) as u32),
            rect: Rect { x: clean(x), y: clean(y), w: clean(w), h: clean(h) },
            content,
            max_scroll,
            clip,
        });
    }
    diagnostics.append(own);
    Ok(std::mem::take(overlays))
}
