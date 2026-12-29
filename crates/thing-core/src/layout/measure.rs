//! The Measure seam: what a leaf's intrinsic size is. Text, controls and images are sized by a
//! `Measure` the frame owner composes (cut 9a ships Pixels and Cells); layout never estimates
//! them. Taffy's own types stop at this file: `Leaf` and `Constraint` are plain data.

use taffy::{AvailableSpace, Size};
use thing_contract::NodeId;

use crate::bind::Bound;
use super::ControlForm;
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
    Text {
        node: &'a NodeId,
        content: &'a Bound,
        style_token: &'a str,
        wrap: bool,
        max_lines: Option<u32>,
        axes: &'a [FontAxis],
        features: &'a [FontFeature],
    },
    TextInput { node: &'a NodeId, multiline: bool, placeholder: &'a Bound, value: &'a Bound },
    Toggle { node: &'a NodeId },
    Slider { node: &'a NodeId },
    Select { node: &'a NodeId, selected: &'a Bound },
    Image { node: &'a NodeId, asset: &'a Bound },
}

/// A face the text engine drew with. Opaque to core: the backend maps it to its own font.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FontTag(pub [u8; 4]);

impl FontTag {
    pub const WGHT: Self = Self(*b"wght");
    pub const WDTH: Self = Self(*b"wdth");
    pub const SLNT: Self = Self(*b"slnt");
    pub const CALT: Self = Self(*b"calt");
    pub const LIGA: Self = Self(*b"liga");
    pub const SMCP: Self = Self(*b"smcp");
    pub const KERN: Self = Self(*b"kern");

    pub const fn to_be_u32(self) -> u32 {
        u32::from_be_bytes(self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontAxis {
    pub tag: FontTag,
    pub value: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontFeature {
    pub tag: FontTag,
    pub value: u32,
    pub start: u32,
    pub end: u32,
}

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

/// Last-writer-wins per-tag merge of `overrides` over `base`.
pub fn merge_axes_slice(base: &[FontAxis], overrides: &[FontAxis]) -> Vec<FontAxis> {
    let mut merged = Vec::with_capacity(base.len() + overrides.len());
    for axis in base.iter().chain(overrides.iter()) {
        if let Some(existing) = merged.iter_mut().find(|a: &&mut FontAxis| a.tag == axis.tag) {
            existing.value = axis.value;
        } else {
            merged.push(*axis);
        }
    }
    merged
}

/// The Text leaf a line breaker is asked to lay out.
#[derive(Clone, Copy, Debug)]
pub struct TextRequest<'a> {
    pub node: &'a NodeId,
    pub text: &'a str,
    pub style_token: &'a str,
    pub wrap: bool,
    pub max_lines: Option<u32>,
    pub geometry: bool,
    pub axes: &'a [FontAxis],
    pub features: &'a [FontFeature],
}

/// Visual reading direction of a shaped text run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextDir {
    Ltr,
    Rtl,
}

/// One shaped visual run span inside a laid `TextLine`, in text-local 0-based coordinates
/// (already shifted by `line.x_origin`; `x_min` may be negative for RTL hanging whitespace).
/// Populated when `TextRequest::geometry` is true; empty when false.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextRunSpan {
    pub dir: TextDir,
    pub byte_range: (u32, u32),
    pub x_min: f32,
    pub x_max: f32,
}

/// One cluster boundary inside a laid `TextLine`: `byte` is its UTF-8 offset in `request.text`,
/// and `x` is its distance from the line's origin in logical px (Pixels) or cells (Cells).
/// Populated when `TextRequest::geometry` is true; empty when false.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub byte: u32,
    pub x: f32,
}

/// One line: `y` and `height` are measured from the top of the node, in logical px or cells.
/// `stops` and `spans` share one text-local 0-based coordinate frame when `TextRequest::geometry`
/// is true (both empty when false); `spans` may carry negative `x_min` for RTL hanging whitespace.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    pub y: f32,
    pub height: f32,
    pub run: Run,
    pub source: (u32, u32),
    pub stops: Vec<Stop>,
    pub spans: Vec<TextRunSpan>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextLayout {
    pub lines: Vec<TextLine>,
}

/// The intrinsic size `(width, height)` of a leaf under a constraint. A non-finite or negative
/// answer is taken as zero. `text` is the same engine's answer for a Text leaf at its final
/// width: the lines `measure` sized the leaf for, broken and shaped. Wrap and `max_lines` are the
/// engine's; render never breaks a line.
pub trait Measure: Send + std::any::Any {
    fn set_theme(&mut self, _theme: &crate::theme::Theme) {}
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

/// The fewest rows a Cells control needs to be `Bordered`: a border row above and below a content row.
pub(super) const BORDERED_ROWS: f32 = 3.0;

/// Device px per cell, `(across, down)`: the metric a terminal cell stands for. In Cells mode a Px
/// length converts at it (8 wide, 16 tall), and an Image's pixel extent is read in cells at it.
pub(crate) const CELL_PX: (f32, f32) = (8.0, 16.0);

/// The axis a Px length runs along: across (width, left and right, columns) or down (height, top
/// and bottom, rows). A cell is not square, so a Px length converts per axis in Cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Axis {
    X,
    Y,
}

/// The one place logical units become device units and back: `k` device px per logical px
/// (1 in Cells, where `length` divides a Px length by the cell metric instead). Everything past
/// this adapter, the style map and the solver included, is device.
#[derive(Clone, Copy, Debug)]
pub(super) struct Device {
    k: f32,
    cells: bool,
}

impl Device {
    pub(super) fn new(k: f32, cells: bool) -> Self {
        Self { k, cells }
    }

    /// The least a Use placeholder takes, so its error is visible: 16 logical px each way.
    pub(super) fn placeholder(self) -> (f32, f32) {
        (self.length(16.0, Axis::X), self.length(16.0, Axis::Y))
    }

    /// Whether this is a cell grid.
    pub(super) fn cells(self) -> bool {
        self.cells
    }

    /// A Plot's size: the CSS default object size, 300x150 logical px. A plot is sized by layout,
    /// never measured.
    pub(super) fn plot(self) -> (f32, f32) {
        (self.length(300.0, Axis::X), self.length(150.0, Axis::Y))
    }

    /// A viewport side or a measured size in device units: logical px times the scale, or cells
    /// as they are (a Measure answers in cells in Cells).
    pub(super) fn px(self, logical: f32) -> f32 {
        logical * self.k
    }

    /// A Px length of the document in device units along `axis`: times the scale in Pixels, divided
    /// by the cell metric in Cells. Taffy's rounding then lands it on a device pixel or a cell.
    pub(super) fn length(self, px: f32, axis: Axis) -> f32 {
        if self.cells {
            px / match axis {
                Axis::X => CELL_PX.0,
                Axis::Y => CELL_PX.1,
            }
        } else {
            px * self.k
        }
    }

    /// A border side of `px` along `axis`: its Px length, and in Cells at least one cell when it is
    /// nonzero, so the terminal shows the border and content never sits under it. Zero stays zero.
    pub(super) fn border(self, px: f32, axis: Axis) -> f32 {
        let length = self.length(px, axis);
        if self.cells && px > 0.0 { length.max(1.0) } else { length }
    }

    /// A control's form, read off its laid border-box height `h` and the laid height `row` of its
    /// content node, never fed back to the solve: in Pixels always `Bordered`; in Cells `Bordered`
    /// from `BORDERED_ROWS` rows and only when the content row fits between the border rows, else
    /// `Compact` (ruling cells-bordered-needs-content-fit).
    pub(super) fn form(self, h: f32, row: f32) -> ControlForm {
        let (_, edge) = self.inset(ControlForm::Bordered, f32::INFINITY, f32::INFINITY);
        if !self.cells || (h >= BORDERED_ROWS && row + 2.0 * edge <= h) { ControlForm::Bordered } else { ControlForm::Compact }
    }

    /// The inset of a laid control's content from its border box, `(x, y)`, in device units: the one
    /// rule, owned here. In Pixels: the 2 px of chrome. In Cells a `Bordered` control keeps one cell
    /// clear on every side, a `Compact` one a cell on each side across and none down. Never more than
    /// half a side.
    pub(super) fn inset(self, form: ControlForm, w: f32, h: f32) -> (f32, f32) {
        let (x, y) = match (self.cells, form) {
            (false, _) => (self.px(2.0), self.px(2.0)),
            (true, ControlForm::Bordered) => (1.0, 1.0),
            (true, ControlForm::Compact) => (1.0, 0.0),
        };
        (x.min(w / 2.0).max(0.0), y.min(h / 2.0).max(0.0))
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

    /// Round a positive logical extent up to whole device units so Taffy's edge rounding never
    /// shrinks a measured leaf below its logical size after dividing back by the scale.
    fn ceil_device(self, v: f32) -> f32 {
        let dev = self.px(v).ceil().min(MAX_DEVICE);
        if self.logical(dev) < v { (dev + 1.0).min(MAX_DEVICE) } else { dev }
    }

    /// A measure's answer as a device size: non-finite or negative is zero, huge is the bound.
    fn size(self, (w, h): (f32, f32)) -> Size<f32> {
        let side = |v: f32| if v.is_finite() && v > 0.0 { self.ceil_device(v) } else { 0.0 };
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
