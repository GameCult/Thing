//! The Measure seam: what a leaf's intrinsic size is. Text, controls and images are sized by a
//! `Measure` the frame owner composes (cut 9a ships Pixels and Cells); layout never estimates
//! them. Taffy's own types stop at this file: `Leaf` and `Constraint` are plain data.

use taffy::{AvailableSpace, Size};
use thing_contract::NodeId;

use crate::bind::Bound;
use crate::text::CellText;

/// The room a leaf is offered on one axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Avail {
    Definite(f32),
    MinContent,
    MaxContent,
}

/// What a leaf is asked, in logical px (Pixels) or cells (Cells). `known` is a size the parent
/// already fixed on an axis; `available` is the room on each axis, `[width, height]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Constraint {
    pub known: [Option<f32>; 2],
    pub available: [Avail; 2],
}

/// A leaf node with the values it shows, borrowed from the bound tree.
#[derive(Clone, Copy, Debug)]
pub enum Leaf<'a> {
    Text { node: &'a NodeId, content: &'a Bound, style_token: &'a str, wrap: bool, max_lines: Option<u32> },
    TextInput { node: &'a NodeId, multiline: bool, placeholder: &'a Bound, value: &'a Bound },
    Toggle { node: &'a NodeId },
    Slider { node: &'a NodeId },
    Select { node: &'a NodeId, selected: &'a Bound },
    Image { node: &'a NodeId, asset: &'a Bound },
}

/// A face the text engine drew with. Opaque to core: the backend maps it to its own font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontId(pub u32);

/// One placed glyph of a line: the engine's glyph id and its position in the line, logical px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub id: u32,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

/// What one line of text is made of: shaped glyphs (Pixels) or characters (Cells).
#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    Glyphs { font: FontId, size: f32, glyphs: Vec<Glyph> },
    Cells { text: CellText, style: CellStyle },
}

/// The Text leaf a line breaker is asked to lay out.
#[derive(Clone, Copy, Debug)]
pub struct TextRequest<'a> {
    pub node: &'a NodeId,
    pub text: &'a str,
    pub style_token: &'a str,
    pub wrap: bool,
    pub max_lines: Option<u32>,
}

/// One line: `y` and `height` are measured from the top of the node, in logical px or cells.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    pub y: f32,
    pub height: f32,
    pub run: Run,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextLayout {
    pub lines: Vec<TextLine>,
}

/// The intrinsic size `(width, height)` of a leaf under a constraint. A non-finite or negative
/// answer is taken as zero. `text` is the same engine's answer for a Text leaf at its final
/// width: the lines `measure` sized the leaf for, broken and shaped. Wrap and `max_lines` are the
/// engine's; render never breaks a line.
pub trait Measure {
    fn measure(&mut self, leaf: &Leaf, constraint: Constraint) -> (f32, f32);
    fn text(&mut self, request: &TextRequest, width: f32) -> TextLayout;
}

/// The largest length, in device px or cells, a style or a measure may state: 2^21 = 2,097,152.
/// f32 has 24 mantissa bits, so a coordinate below 2^24 is exact to a whole pixel and one below
/// 2^21 keeps 3 fractional bits, 1/8 px. A coordinate is a sum of lengths along an axis: eight
/// maximal siblings still sum below 2^24 (whole-pixel exact), and any run of siblings whose
/// extents sum below 2^21 keeps 1/8 px. A length beyond the bound is an invalid style value and a
/// larger measured size is clamped to it.
pub(crate) const MAX_DEVICE: f32 = 2_097_152.0;

/// The smallest nonzero extent a measure may state: 1/8 px, the precision the length bound
/// leaves. A smaller side is below the resolution layout keeps.
pub(super) const MIN_SIDE: f32 = 0.125;

/// The one place logical units become device units and back: `k` device px per logical px
/// (1 in Cells). Everything past this adapter, the style map and the solver included, is device.
#[derive(Clone, Copy, Debug)]
pub(super) struct Device {
    k: f32,
    cells: bool,
}

impl Device {
    pub(super) fn new(k: f32, cells: bool) -> Self {
        Self { k, cells }
    }

    /// The least a Use placeholder takes, so its error is visible: 16 logical px, one cell.
    pub(super) fn placeholder(self) -> f32 {
        if self.cells { 1.0 } else { self.px(16.0) }
    }

    /// A Plot's size: the CSS default object size, 300x150 logical px, or 38x10 cells. A plot is
    /// sized by layout, never measured.
    pub(super) fn plot(self) -> (f32, f32) {
        if self.cells { (38.0, 10.0) } else { (self.px(300.0), self.px(150.0)) }
    }

    pub(super) fn px(self, logical: f32) -> f32 {
        logical * self.k
    }

    fn logical(self, device: f32) -> f32 {
        device / self.k
    }

    fn avail(self, space: AvailableSpace) -> Avail {
        match space {
            AvailableSpace::Definite(v) => Avail::Definite(self.logical(v)),
            AvailableSpace::MinContent => Avail::MinContent,
            AvailableSpace::MaxContent => Avail::MaxContent,
        }
    }

    /// A measure's answer as a device size: non-finite or negative is zero, huge is the bound.
    fn size(self, (w, h): (f32, f32)) -> Size<f32> {
        let side = |v: f32| if v.is_finite() && v > 0.0 { self.px(v).min(MAX_DEVICE) } else { 0.0 };
        Size { width: side(w), height: side(h) }
    }
}

/// Taffy's leaf callback to `Measure`: device px in, logical out, and back.
pub(super) fn measure_leaf(
    measure: &mut dyn Measure,
    leaf: &Leaf,
    dev: Device,
    known: Size<Option<f32>>,
    space: Size<AvailableSpace>,
) -> Size<f32> {
    let constraint = Constraint {
        known: [known.width.map(|v| dev.logical(v)), known.height.map(|v| dev.logical(v))],
        available: [dev.avail(space.width), dev.avail(space.height)],
    };
    dev.size(measure.measure(leaf, constraint))
}

/// The aspect ratio an Image keeps when stretched, from what its measure says unconstrained
/// (logical px, judged in device px). `Ok(None)` is no extent at all (0x0: nothing known yet).
/// Each side must be 0 or within [MIN_SIDE, MAX_DEVICE] and not just one of them zero; the ratio
/// is then within [MIN_SIDE / MAX_DEVICE, MAX_DEVICE / MIN_SIDE] = [2^-24, 2^24] by derivation, so
/// no second range is checked. Anything else is an invalid measure: `Err`. A side the image takes
/// from its ratio is held under MAX_DEVICE by the image's own max size (see the walk).
pub(super) fn intrinsic_ratio(measure: &mut dyn Measure, leaf: &Leaf, dev: Device) -> Result<Option<f32>, ()> {
    let constraint = Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] };
    let (w, h) = measure.measure(leaf, constraint);
    let (w, h) = (dev.px(w), dev.px(h));
    let legal = |v: f32| v == 0.0 || (v.is_finite() && (MIN_SIDE..=MAX_DEVICE).contains(&v));
    if !legal(w) || !legal(h) {
        return Err(());
    }
    match (w == 0.0, h == 0.0) {
        (true, true) => Ok(None),
        (false, false) => Ok(Some(w / h)),
        _ => Err(()),
    }
}
