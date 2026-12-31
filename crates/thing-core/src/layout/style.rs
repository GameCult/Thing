//! The one style map: `BoxStyle` and `Paint` onto Taffy's `Style`. The destructure names every
//! contract field, so a new field fails to compile until it is mapped.
//!
//! A slot holding a value its CSS counterpart forbids (a non-finite or oversized number, a
//! negative where none is allowed, a Dimension arm the slot cannot take) takes its initial value
//! and is reported once by field name. `Percent` is authored in percent points (50 is half).

use taffy::style_helpers::{TaffyZero, fr, length as taffy_length, minmax, repeat};
use taffy::{
    AlignContent, AlignItems, Dimension, Display as TDisplay, FlexDirection, FlexWrap, GridAutoFlow as TGridAutoFlow,
    GridPlacement, GridTemplateComponent, LengthPercentage, LengthPercentageAuto, Line, MaxTrackSizingFunction,
    MinTrackSizingFunction, Overflow as TOverflow, Point, Position as TPosition, Rect, RepetitionCount, Size, Style,
    TrackSizingFunction,
};
use thing_contract as c;

use super::measure::{Axis, Device, MAX_DEVICE};
use crate::bind::{BoundTree, ResolvedVal};

/// Field names of the slots that took their initial value.
pub(super) type Invalid = Vec<&'static str>;

enum SlotVal<T> {
    Valid(T),
    Invalid,
    Missing,
}

impl<T> SlotVal<T> {
    fn map<U>(self, f: impl FnOnce(T) -> U) -> SlotVal<U> {
        match self {
            Self::Valid(v) => SlotVal::Valid(f(v)),
            Self::Invalid => SlotVal::Invalid,
            Self::Missing => SlotVal::Missing,
        }
    }

    fn and_then<U>(self, f: impl FnOnce(T) -> SlotVal<U>) -> SlotVal<U> {
        match self {
            Self::Valid(v) => f(v),
            Self::Invalid => SlotVal::Invalid,
            Self::Missing => SlotVal::Missing,
        }
    }
}

fn number(value: f64, negative: bool) -> Option<f32> {
    let fits = value.is_finite() && value.abs() <= f64::from(MAX_DEVICE) && (negative || value >= 0.0);
    fits.then_some(value as f32)
}

fn val_number(tree: &BoundTree, id: &str, v: &c::ValFiniteF64, negative: bool) -> SlotVal<f32> {
    match tree.resolve_f64(id, v) {
        ResolvedVal::Missing => SlotVal::Missing,
        ResolvedVal::Value(n) => match number(n, negative) {
            Some(f) => SlotVal::Valid(f),
            None => SlotVal::Invalid,
        },
    }
}

fn length(tree: &BoundTree, id: &str, v: &c::ValFiniteF64, dev: Device, negative: bool) -> SlotVal<f32> {
    val_number(tree, id, v, negative).and_then(|f| {
        let px = dev.px(f);
        if px.is_finite() && px.abs() <= MAX_DEVICE {
            SlotVal::Valid(px)
        } else {
            SlotVal::Invalid
        }
    })
}

fn percent(tree: &BoundTree, id: &str, v: &c::ValFiniteF64, negative: bool) -> SlotVal<f32> {
    val_number(tree, id, v, negative).map(|f| f / 100.0)
}

fn lp(tree: &BoundTree, id: &str, d: &c::DimensionVal, dev: Device) -> SlotVal<LengthPercentage> {
    match d {
        c::DimensionVal::Px(s) => length(tree, id, &s.value, dev, false).map(LengthPercentage::length),
        c::DimensionVal::Percent(s) => percent(tree, id, &s.value, false).map(LengthPercentage::percent),
        _ => SlotVal::Invalid,
    }
}

fn lpa(tree: &BoundTree, id: &str, d: &c::DimensionVal, dev: Device, negative: bool) -> SlotVal<LengthPercentageAuto> {
    match d {
        c::DimensionVal::Px(s) => length(tree, id, &s.value, dev, negative).map(LengthPercentageAuto::length),
        c::DimensionVal::Percent(s) => percent(tree, id, &s.value, negative).map(LengthPercentageAuto::percent),
        c::DimensionVal::Auto => SlotVal::Valid(LengthPercentageAuto::auto()),
        _ => SlotVal::Invalid,
    }
}

fn inset_side(tree: &BoundTree, id: &str, d: &Option<c::DimensionVal>, dev: Device) -> SlotVal<LengthPercentageAuto> {
    match d {
        None => SlotVal::Valid(LengthPercentageAuto::auto()),
        Some(c::DimensionVal::Px(s)) => length(tree, id, &s.value, dev, true).map(LengthPercentageAuto::length),
        Some(c::DimensionVal::Percent(s)) => percent(tree, id, &s.value, true).map(LengthPercentageAuto::percent),
        Some(c::DimensionVal::Auto | c::DimensionVal::Content | c::DimensionVal::Fr(_)) => SlotVal::Invalid,
    }
}

fn size_dim(tree: &BoundTree, id: &str, d: &c::DimensionVal, dev: Device) -> SlotVal<Dimension> {
    match d {
        c::DimensionVal::Px(s) => length(tree, id, &s.value, dev, false).map(Dimension::length),
        c::DimensionVal::Percent(s) => percent(tree, id, &s.value, false).map(Dimension::percent),
        c::DimensionVal::Auto => SlotVal::Valid(Dimension::auto()),
        c::DimensionVal::Content => SlotVal::Valid(Dimension::fit_content()),
        c::DimensionVal::Fr(_) => SlotVal::Invalid,
    }
}

fn basis_dim(tree: &BoundTree, id: &str, d: &c::DimensionVal, dev: Device) -> SlotVal<Dimension> {
    match d {
        c::DimensionVal::Content => SlotVal::Valid(Dimension::content()),
        c::DimensionVal::Fr(_) => SlotVal::Invalid,
        other => size_dim(tree, id, other, dev),
    }
}

pub(super) const MAX_GRID_SPAN: i32 = 64;

fn track_sizing(tree: &BoundTree, id: &str, d: &c::DimensionVal, dev: Device) -> SlotVal<TrackSizingFunction> {
    use MaxTrackSizingFunction as Max;
    use MinTrackSizingFunction as Min;
    match d {
        c::DimensionVal::Px(s) => length(tree, id, &s.value, dev, false)
            .map(|v| TrackSizingFunction { min: Min::length(v), max: Max::length(v) }),
        c::DimensionVal::Percent(s) => percent(tree, id, &s.value, false)
            .map(|v| TrackSizingFunction { min: Min::percent(v), max: Max::percent(v) }),
        c::DimensionVal::Fr(s) => val_number(tree, id, &s.value, false)
            .map(|v| TrackSizingFunction { min: Min::auto(), max: Max::fr(v) }),
        c::DimensionVal::Auto => SlotVal::Valid(TrackSizingFunction { min: Min::auto(), max: Max::auto() }),
        c::DimensionVal::Content => SlotVal::Valid(TrackSizingFunction { min: Min::max_content(), max: Max::max_content() }),
    }
}

fn track(tree: &BoundTree, id: &str, d: &c::DimensionVal, dev: Device) -> SlotVal<GridTemplateComponent<String>> {
    track_sizing(tree, id, d, dev).map(GridTemplateComponent::Single)
}

pub(super) fn auto_fill_columns(min_col_dev: f32) -> GridTemplateComponent<String> {
    repeat(RepetitionCount::AutoFill, vec![minmax(taffy_length(min_col_dev), fr(1.0))])
}

pub(super) fn single_zero_fr_column() -> GridTemplateComponent<String> {
    GridTemplateComponent::Single(minmax(taffy_length(0.0), fr(1.0)))
}

fn span_line(span: c::Count) -> Option<Line<GridPlacement<String>>> {
    let n = span.get();
    if n == 0 {
        Some(Line { start: GridPlacement::Auto, end: GridPlacement::Auto })
    } else if n <= MAX_GRID_SPAN {
        Some(Line { start: GridPlacement::Span(n as u16), end: GridPlacement::Auto })
    } else {
        None
    }
}

struct Slots<'a> {
    tree: &'a BoundTree,
    id: &'a str,
    dev: Device,
    invalid: Invalid,
}

impl Slots<'_> {
    fn flag(&mut self, field: &'static str) {
        if !self.invalid.contains(&field) {
            self.invalid.push(field);
        }
    }

    fn take<T>(&mut self, field: &'static str, value: Option<T>, initial: T) -> T {
        value.unwrap_or_else(|| {
            self.flag(field);
            initial
        })
    }

    fn take_slot<T>(&mut self, field: &'static str, value: SlotVal<T>, initial: T) -> T {
        match value {
            SlotVal::Valid(v) => v,
            SlotVal::Invalid => {
                self.flag(field);
                initial
            }
            SlotVal::Missing => initial,
        }
    }

    fn size2(&mut self, field: &'static str, s: &c::Size2) -> Size<Dimension> {
        Size {
            width: self.take_slot(field, size_dim(self.tree, self.id, &s.width, self.dev), Dimension::auto()),
            height: self.take_slot(field, size_dim(self.tree, self.id, &s.height, self.dev), Dimension::auto()),
        }
    }

    fn size2_lpa(&mut self, field: &'static str, s: &c::Size2) -> Size<LengthPercentageAuto> {
        Size {
            width: self.take_slot(field, lpa(self.tree, self.id, &s.width, self.dev, false), LengthPercentageAuto::auto()),
            height: self.take_slot(field, lpa(self.tree, self.id, &s.height, self.dev, false), LengthPercentageAuto::auto()),
        }
    }

    fn edges_lpa(
        &mut self,
        field: &'static str,
        e: &c::Edges,
        negative: bool,
        initial: LengthPercentageAuto,
    ) -> Rect<LengthPercentageAuto> {
        Rect {
            left: self.take_slot(field, lpa(self.tree, self.id, &e.left, self.dev, negative), initial),
            right: self.take_slot(field, lpa(self.tree, self.id, &e.right, self.dev, negative), initial),
            top: self.take_slot(field, lpa(self.tree, self.id, &e.top, self.dev, negative), initial),
            bottom: self.take_slot(field, lpa(self.tree, self.id, &e.bottom, self.dev, negative), initial),
        }
    }

    fn inset(&mut self, i: &c::InsetVal) -> Rect<LengthPercentageAuto> {
        let initial = LengthPercentageAuto::auto();
        Rect {
            left: self.take_slot("inset", inset_side(self.tree, self.id, &i.left, self.dev), initial),
            right: self.take_slot("inset", inset_side(self.tree, self.id, &i.right, self.dev), initial),
            top: self.take_slot("inset", inset_side(self.tree, self.id, &i.top, self.dev), initial),
            bottom: self.take_slot("inset", inset_side(self.tree, self.id, &i.bottom, self.dev), initial),
        }
    }

    fn edges_lp(&mut self, field: &'static str, e: &c::Edges) -> Rect<LengthPercentage> {
        let zero = LengthPercentage::ZERO;
        Rect {
            left: self.take_slot(field, lp(self.tree, self.id, &e.left, self.dev), zero),
            right: self.take_slot(field, lp(self.tree, self.id, &e.right, self.dev), zero),
            top: self.take_slot(field, lp(self.tree, self.id, &e.top, self.dev), zero),
            bottom: self.take_slot(field, lp(self.tree, self.id, &e.bottom, self.dev), zero),
        }
    }

    fn tracks(&mut self, field: &'static str, dims: &[c::DimensionVal]) -> Vec<GridTemplateComponent<String>> {
        let mut out = Vec::with_capacity(dims.len());
        for d in dims {
            match track(self.tree, self.id, d, self.dev) {
                SlotVal::Valid(t) => out.push(t),
                SlotVal::Invalid => {
                    self.flag(field);
                    return Vec::new();
                }
                SlotVal::Missing => return Vec::new(),
            }
        }
        out
    }

    fn weight(&mut self, field: &'static str, value: f64, initial: f32) -> f32 {
        self.take(field, number(value, false), initial)
    }
}

fn item(align: &c::ItemAlign) -> Option<AlignItems> {
    Some(match align {
        c::ItemAlign::Auto => return None,
        c::ItemAlign::Start => AlignItems::FLEX_START,
        c::ItemAlign::End => AlignItems::FLEX_END,
        c::ItemAlign::Center => AlignItems::CENTER,
        c::ItemAlign::Stretch => AlignItems::STRETCH,
        c::ItemAlign::Baseline => AlignItems::BASELINE,
    })
}

fn content(align: &c::ContentAlign, auto: AlignContent) -> AlignContent {
    match align {
        c::ContentAlign::Auto => auto,
        c::ContentAlign::Start => AlignContent::FLEX_START,
        c::ContentAlign::End => AlignContent::FLEX_END,
        c::ContentAlign::Center => AlignContent::CENTER,
        c::ContentAlign::Stretch => AlignContent::STRETCH,
        c::ContentAlign::SpaceBetween => AlignContent::SPACE_BETWEEN,
        c::ContentAlign::SpaceAround => AlignContent::SPACE_AROUND,
        c::ContentAlign::SpaceEvenly => AlignContent::SPACE_EVENLY,
    }
}

/// The Taffy style of a Box. `dev` converts Px lengths to the solver's device px; the second
/// value carries the validated positive `grid_auto_fill_min` device width when auto-fill is active
/// (`display == Grid` and `grid_columns` is empty), and the slots that were not legal are named in
/// the third value.
pub(super) fn box_style(
    tree: &BoundTree,
    id: &str,
    s: &c::BoxStyle,
    paint: &c::Paint,
    dev: Device,
) -> (Style, Option<f32>, Invalid) {
    let c::BoxStyle {
        display,
        direction,
        wrap,
        gap,
        padding,
        margin,
        size,
        min_size,
        max_size,
        position,
        inset,
        overflow,
        align_items,
        align_self,
        align_content,
        justify_content,
        grow,
        shrink,
        basis,
        grid_columns,
        grid_rows,
        grid_auto_flow,
        grid_auto_rows,
        grid_auto_fill_min,
        grid_column_span,
        grid_row_span,
    } = s;
    let mut slots = Slots { tree, id, dev, invalid: Vec::new() };
    let border = match &paint.border {
        None => LengthPercentage::ZERO,
        Some(b) => {
            let side = length(tree, id, &b.width, dev, false);
            LengthPercentage::length(slots.take_slot("border", side, 0.0))
        }
    };
    let overflow = match overflow {
        c::Overflow::Visible => TOverflow::Visible,
        c::Overflow::Clip => TOverflow::Clip,
        c::Overflow::Scroll => TOverflow::Scroll,
    };
    let gap = {
        let width = slots.take_slot("gap", lp(tree, id, &gap.width, dev), LengthPercentage::ZERO);
        let height = slots.take_slot("gap", lp(tree, id, &gap.height, dev), LengthPercentage::ZERO);
        Size { width, height }
    };
    let explicit_columns = slots.tracks("grid_columns", grid_columns);
    let validated_auto_fill_min = match grid_auto_fill_min {
        c::DimensionVal::Auto => None,
        c::DimensionVal::Px(scalar) => {
            let px = val_number(tree, id, &scalar.value, false).and_then(|v| {
                if v >= 1.0 {
                    let scaled = dev.px(v);
                    if scaled.is_finite() && scaled.abs() <= MAX_DEVICE {
                        SlotVal::Valid(Some(scaled))
                    } else {
                        SlotVal::Invalid
                    }
                } else {
                    SlotVal::Invalid
                }
            });
            slots.take_slot("grid_auto_fill_min", px, None)
        }
        _ => {
            slots.flag("grid_auto_fill_min");
            None
        }
    };
    let auto_fill_min = (*display == c::Display::Grid && grid_columns.is_empty()).then_some(validated_auto_fill_min).flatten();
    let grid_template_columns = if let Some(min_col_dev) = auto_fill_min {
        vec![auto_fill_columns(min_col_dev)].into_iter().collect()
    } else {
        explicit_columns.into_iter().collect()
    };
    let grid_auto_rows = match grid_auto_rows {
        c::DimensionVal::Auto => Vec::new(),
        other => slots.take_slot(
            "grid_auto_rows",
            track_sizing(tree, id, other, dev).map(|ts| vec![ts]),
            Vec::new(),
        ),
    };
    let auto_span = Line { start: GridPlacement::Auto, end: GridPlacement::Auto };
    let style = Style {
        display: match display {
            c::Display::Flex => TDisplay::Flex,
            c::Display::Grid => TDisplay::Grid,
            c::Display::Block => TDisplay::Block,
        },
        flex_direction: match direction {
            c::Direction::Row => FlexDirection::Row,
            c::Direction::Column => FlexDirection::Column,
            c::Direction::RowReverse => FlexDirection::RowReverse,
            c::Direction::ColumnReverse => FlexDirection::ColumnReverse,
        },
        flex_wrap: match wrap {
            c::FlexWrap::NoWrap => FlexWrap::NoWrap,
            c::FlexWrap::Wrap => FlexWrap::Wrap,
            c::FlexWrap::WrapReverse => FlexWrap::WrapReverse,
        },
        gap,
        padding: slots.edges_lp("padding", padding),
        border: Rect { left: border, right: border, top: border, bottom: border },
        margin: slots.edges_lpa("margin", margin, true, LengthPercentageAuto::ZERO),
        size: slots.size2("size", size),
        min_size: slots.size2_lpa("min_size", min_size),
        max_size: slots.size2_lpa("max_size", max_size),
        position: match position {
            c::Position::Relative => TPosition::Relative,
            c::Position::Absolute => TPosition::Absolute,
        },
        inset: slots.inset(inset),
        overflow: Point { x: overflow, y: overflow },
        scrollbar_width: 0.0,
        align_items: item(align_items).unwrap_or(AlignItems::STRETCH),
        align_self: item(align_self),
        align_content: content(align_content, AlignContent::STRETCH),
        justify_content: content(justify_content, AlignContent::FLEX_START),
        flex_grow: slots.weight("grow", grow.get(), 0.0),
        flex_shrink: slots.weight("shrink", shrink.get(), 1.0),
        flex_basis: {
            let basis = basis_dim(tree, id, basis, dev);
            slots.take_slot("basis", basis, Dimension::auto())
        },
        grid_template_columns,
        grid_template_rows: slots.tracks("grid_rows", grid_rows).into_iter().collect(),
        grid_auto_flow: match grid_auto_flow {
            c::GridAutoFlow::Row => TGridAutoFlow::Row,
            c::GridAutoFlow::RowDense => TGridAutoFlow::RowDense,
            c::GridAutoFlow::Column if auto_fill_min.is_none() => TGridAutoFlow::Column,
            c::GridAutoFlow::ColumnDense if auto_fill_min.is_none() => TGridAutoFlow::ColumnDense,
            c::GridAutoFlow::Column | c::GridAutoFlow::ColumnDense => {
                slots.flag("grid_auto_flow");
                TGridAutoFlow::Row
            }
        },
        grid_auto_rows: grid_auto_rows.into_iter().collect(),
        grid_column: slots.take("grid_column_span", span_line(*grid_column_span), auto_span.clone()),
        grid_row: slots.take("grid_row_span", span_line(*grid_row_span), auto_span),
        ..Style::default()
    };
    (style, auto_fill_min, slots.invalid)
}

fn plot_dim(tree: &BoundTree, id: &str, d: &c::DimensionVal, dev: Device) -> SlotVal<Dimension> {
    match d {
        c::DimensionVal::Px(s) => length(tree, id, &s.value, dev, false).map(Dimension::length),
        c::DimensionVal::Percent(s) => percent(tree, id, &s.value, false).map(Dimension::percent),
        c::DimensionVal::Auto | c::DimensionVal::Content | c::DimensionVal::Fr(_) => SlotVal::Invalid,
    }
}

/// A Plot's style: explicit `Px`/`Percent` `width`/`height` when authored (falling back to
/// `dev.plot()` `300x150` logical px when `None` or invalid). Default/percent sides stay capped
/// at `100%` of the parent so default plots shrink cleanly inside narrow cards, while explicit
/// valid `Px` sides keep `max_size: auto` (and `flex_shrink: 0.0` for `Px` height in a vertical
/// parent) so tall plots and stacked timelines keep their authored extent and scroll cleanly.
pub(super) fn plot_style(
    tree: &BoundTree,
    id: &str,
    width: Option<&c::DimensionVal>,
    height: Option<&c::DimensionVal>,
    dev: Device,
    main: Axis,
) -> (Style, Invalid) {
    let mut slots = Slots { tree, id, dev, invalid: Vec::new() };
    let (def_w, def_h) = dev.plot();
    let valid_w = width.map(|dim| plot_dim(tree, id, dim, dev));
    let mut is_valid_w = false;
    let w = match valid_w {
        None => Dimension::length(def_w),
        Some(SlotVal::Valid(dim)) => {
            is_valid_w = true;
            dim
        }
        Some(SlotVal::Invalid) => {
            slots.flag("width");
            Dimension::length(def_w)
        }
        Some(SlotVal::Missing) => Dimension::length(def_w),
    };
    let valid_h = height.map(|dim| plot_dim(tree, id, dim, dev));
    let mut is_valid_h = false;
    let h = match valid_h {
        None => Dimension::length(def_h),
        Some(SlotVal::Valid(dim)) => {
            is_valid_h = true;
            dim
        }
        Some(SlotVal::Invalid) => {
            slots.flag("height");
            Dimension::length(def_h)
        }
        Some(SlotVal::Missing) => Dimension::length(def_h),
    };
    let explicit_px_w = is_valid_w && matches!(width, Some(c::DimensionVal::Px(_)));
    let explicit_px_h = is_valid_h && matches!(height, Some(c::DimensionVal::Px(_)));
    let style = Style {
        size: Size { width: w, height: h },
        max_size: Size {
            width: if explicit_px_w { LengthPercentageAuto::auto() } else { LengthPercentageAuto::percent(1.0) },
            height: if explicit_px_h { LengthPercentageAuto::auto() } else { LengthPercentageAuto::percent(1.0) },
        },
        flex_shrink: if main == Axis::Y && explicit_px_h { 0.0 } else { 1.0 },
        ..Style::default()
    };
    (style, slots.invalid)
}

/// An Embed's style: exactly its declared size, never shrunk.
pub(super) fn embed_style(width: f64, height: f64, dev: Device) -> (Style, Invalid) {
    let mut invalid = Vec::new();
    let mut side = |value: f64| {
        let valid = number(value, false).map(|v| dev.px(v)).filter(|v| v.abs() <= MAX_DEVICE);
        let v = valid.unwrap_or_else(|| {
            if !invalid.contains(&"size") {
                invalid.push("size");
            }
            0.0
        });
        (Dimension::length(v), LengthPercentageAuto::length(v))
    };
    let (w, wa) = side(width);
    let (h, ha) = side(height);
    let style = Style {
        size: Size { width: w, height: h },
        min_size: Size { width: wa, height: ha },
        max_size: Size { width: wa, height: ha },
        flex_shrink: 0.0,
        ..Style::default()
    };
    (style, invalid)
}
