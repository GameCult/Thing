//! The Measure seam: what a leaf's intrinsic size is. Text, controls and images are sized by a
//! `Measure` the frame owner composes; layout never estimates them. Taffy's own types stop at
//! this file: `Leaf` and `Constraint` are plain data.

use std::borrow::Cow;

use taffy::{AvailableSpace, Size};

use crate::bind::Bound;

/// The room a leaf is offered on one axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Avail {
    Definite(f32),
    MinContent,
    MaxContent,
}

/// What a leaf is asked, in logical px. `known` is a size the parent
/// already fixed on an axis; `available` is the room on each axis, `[width, height]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Constraint {
    pub known: [Option<f32>; 2],
    pub available: [Avail; 2],
}

pub const SYNTH_BOLD: u8 = 1;
pub const SYNTH_ITALIC: u8 = 2;

/// One inline styled span inside a `TextNode` passed across the `Measure` boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextSpanInput<'a> {
    pub text: &'a str,
    pub style_token: &'a str,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
}

/// A leaf node with the values it shows, borrowed from the bound tree.
#[derive(Clone, Debug)]
pub enum Leaf<'a> {
    Text {
        node: &'a String,
        content: &'a Bound,
        style_token: &'a str,
        wrap: bool,
        max_lines: Option<u32>,
        ellipsis: bool,
        axes: &'a [FontAxis],
        features: &'a [FontFeature],
        spans: Cow<'a, [TextSpanInput<'a>]>,
    },
    TextInput { node: &'a String, multiline: bool, placeholder: &'a Bound, value: &'a Bound },
    Toggle { node: &'a String },
    Slider { node: &'a String },
    Select { node: &'a String, selected: &'a Bound },
    Image { node: &'a String, asset: &'a Bound },
}

/// A face the text engine drew with. Opaque to core: the backend maps it to its own font.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FontTag(pub [u8; 4]);

impl FontTag {
    pub const WGHT: Self = Self(*b"wght");
    pub const WDTH: Self = Self(*b"wdth");
    pub const ITAL: Self = Self(*b"ital");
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

/// What one line of text is made of: shaped glyphs.
#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    Glyphs {
        font: FontId,
        size: f32,
        axes: Option<Vec<FontAxis>>,
        glyphs: Vec<Glyph>,
        synth: u8,
        span_index: Option<u32>,
    },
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
    pub node: &'a str,
    pub text: &'a str,
    pub style_token: &'a str,
    pub wrap: bool,
    pub max_lines: Option<u32>,
    pub ellipsis: bool,
    pub geometry: bool,
    pub axes: &'a [FontAxis],
    pub features: &'a [FontFeature],
    pub spans: &'a [TextSpanInput<'a>],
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
    pub span_index: Option<u32>,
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
    pub runs: Vec<Run>,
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

/// The main axis of a flex container (`Row` = `X`, `Column` = `Y`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Axis {
    X,
    Y,
}

/// The one place logical px become device px and back: `k` device px per logical px. Everything
/// past this adapter, the style map and the solver included, is device px.
#[derive(Clone, Copy, Debug)]
pub(super) struct Device {
    k: f32,
}

impl Device {
    pub(super) fn new(k: f32) -> Self {
        Self { k }
    }

    /// The least a Use placeholder takes, so its error is visible: 16 logical px each way.
    pub(super) fn placeholder(self) -> (f32, f32) {
        (self.px(16.0), self.px(16.0))
    }

    /// A Plot's size: the CSS default object size, 300x150 logical px. A plot is sized by layout,
    /// never measured.
    pub(super) fn plot(self) -> (f32, f32) {
        (self.px(300.0), self.px(150.0))
    }

    /// Convert logical px to device px.
    pub(super) fn px(self, logical: f32) -> f32 {
        logical * self.k
    }

    /// The inset of a laid control's content from its border box, `(x, y)`, in device px: 2 logical
    /// px of chrome, never more than half a side.
    pub(super) fn inset(self, w: f32, h: f32) -> (f32, f32) {
        let edge = self.px(2.0);
        (edge.min(w / 2.0).max(0.0), edge.min(h / 2.0).max(0.0))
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
