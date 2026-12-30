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

/// Field names of the slots that took their initial value.
pub(super) type Invalid = Vec<&'static str>;

fn number(value: f64, negative: bool) -> Option<f32> {
    let fits = value.is_finite() && value.abs() <= f64::from(MAX_DEVICE) && (negative || value >= 0.0);
    fits.then_some(value as f32)
}

fn length(scalar: &c::Scalar, dev: Device, axis: Axis, negative: bool) -> Option<f32> {
    number(scalar.value, negative).map(|v| dev.length(v, axis)).filter(|v| v.abs() <= MAX_DEVICE)
}

fn percent(scalar: &c::Scalar, negative: bool) -> Option<f32> {
    number(scalar.value, negative).map(|v| v / 100.0)
}

fn lp(d: &c::Dimension, dev: Device, axis: Axis) -> Option<LengthPercentage> {
    match d {
        c::Dimension::Px(s) => length(s, dev, axis, false).map(LengthPercentage::length),
        c::Dimension::Percent(s) => percent(s, false).map(LengthPercentage::percent),
        _ => None,
    }
}

fn lpa(d: &c::Dimension, dev: Device, axis: Axis, negative: bool) -> Option<LengthPercentageAuto> {
    match d {
        c::Dimension::Px(s) => length(s, dev, axis, negative).map(LengthPercentageAuto::length),
        c::Dimension::Percent(s) => percent(s, negative).map(LengthPercentageAuto::percent),
        c::Dimension::Auto => Some(LengthPercentageAuto::auto()),
        _ => None,
    }
}

fn size_dim(d: &c::Dimension, dev: Device, axis: Axis) -> Option<Dimension> {
    match d {
        c::Dimension::Px(s) => length(s, dev, axis, false).map(Dimension::length),
        c::Dimension::Percent(s) => percent(s, false).map(Dimension::percent),
        c::Dimension::Auto => Some(Dimension::auto()),
        c::Dimension::Content => Some(Dimension::fit_content()),
        c::Dimension::Fr(_) => None,
    }
}

fn basis_dim(d: &c::Dimension, dev: Device, axis: Axis) -> Option<Dimension> {
    match d {
        c::Dimension::Content => Some(Dimension::content()),
        c::Dimension::Fr(_) => None,
        other => size_dim(other, dev, axis),
    }
}

pub(super) const MAX_GRID_SPAN: i32 = 64;

fn track_sizing(d: &c::Dimension, dev: Device, axis: Axis) -> Option<TrackSizingFunction> {
    use MaxTrackSizingFunction as Max;
    use MinTrackSizingFunction as Min;
    let (min, max) = match d {
        c::Dimension::Px(s) => {
            let v = length(s, dev, axis, false)?;
            (Min::length(v), Max::length(v))
        }
        c::Dimension::Percent(s) => {
            let v = percent(s, false)?;
            (Min::percent(v), Max::percent(v))
        }
        c::Dimension::Fr(s) => (Min::auto(), Max::fr(number(s.value, false)?)),
        c::Dimension::Auto => (Min::auto(), Max::auto()),
        c::Dimension::Content => (Min::max_content(), Max::max_content()),
    };
    Some(TrackSizingFunction { min, max })
}

fn track(d: &c::Dimension, dev: Device, axis: Axis) -> Option<GridTemplateComponent<String>> {
    track_sizing(d, dev, axis).map(GridTemplateComponent::Single)
}

pub(super) fn auto_fill_columns(min_col_dev: f32) -> GridTemplateComponent<String> {
    repeat(RepetitionCount::AutoFill, vec![minmax(taffy_length(min_col_dev), fr(1.0))])
}

pub(super) fn single_zero_fr_column() -> GridTemplateComponent<String> {
    GridTemplateComponent::Single(minmax(taffy_length(0.0), fr(1.0)))
}

fn span_line(span: &c::Count) -> Option<Line<GridPlacement<String>>> {
    let n = span.get();
    if n == 0 {
        Some(Line { start: GridPlacement::Auto, end: GridPlacement::Auto })
    } else if n <= MAX_GRID_SPAN {
        Some(Line { start: GridPlacement::Span(n as u16), end: GridPlacement::Auto })
    } else {
        None
    }
}

struct Slots {
    dev: Device,
    invalid: Invalid,
}

impl Slots {
    fn take<T>(&mut self, field: &'static str, value: Option<T>, initial: T) -> T {
        value.unwrap_or_else(|| {
            if !self.invalid.contains(&field) {
                self.invalid.push(field);
            }
            initial
        })
    }

    fn size2(&mut self, field: &'static str, s: &c::Size2) -> Size<Dimension> {
        let dev = self.dev;
        Size {
            width: self.take(field, size_dim(&s.width, dev, Axis::X), Dimension::auto()),
            height: self.take(field, size_dim(&s.height, dev, Axis::Y), Dimension::auto()),
        }
    }

    fn size2_lpa(&mut self, field: &'static str, s: &c::Size2) -> Size<LengthPercentageAuto> {
        let dev = self.dev;
        Size {
            width: self.take(field, lpa(&s.width, dev, Axis::X, false), LengthPercentageAuto::auto()),
            height: self.take(field, lpa(&s.height, dev, Axis::Y, false), LengthPercentageAuto::auto()),
        }
    }

    fn edges_lpa(
        &mut self,
        field: &'static str,
        e: &c::Edges,
        negative: bool,
        initial: LengthPercentageAuto,
    ) -> Rect<LengthPercentageAuto> {
        let dev = self.dev;
        Rect {
            left: self.take(field, lpa(&e.left, dev, Axis::X, negative), initial),
            right: self.take(field, lpa(&e.right, dev, Axis::X, negative), initial),
            top: self.take(field, lpa(&e.top, dev, Axis::Y, negative), initial),
            bottom: self.take(field, lpa(&e.bottom, dev, Axis::Y, negative), initial),
        }
    }

    fn edges_lp(&mut self, field: &'static str, e: &c::Edges) -> Rect<LengthPercentage> {
        let dev = self.dev;
        let zero = LengthPercentage::ZERO;
        Rect {
            left: self.take(field, lp(&e.left, dev, Axis::X), zero),
            right: self.take(field, lp(&e.right, dev, Axis::X), zero),
            top: self.take(field, lp(&e.top, dev, Axis::Y), zero),
            bottom: self.take(field, lp(&e.bottom, dev, Axis::Y), zero),
        }
    }

    fn tracks(&mut self, field: &'static str, axis: Axis, dims: &[c::Dimension]) -> Vec<GridTemplateComponent<String>> {
        let dev = self.dev;
        let tracks: Option<Vec<_>> = dims.iter().map(|d| track(d, dev, axis)).collect();
        self.take(field, tracks, Vec::new())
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

/// The Taffy style of a Box. `dev` converts Px lengths to the solver's device units; the second
/// value carries the validated positive `grid_auto_fill_min` device width when auto-fill is active
/// (`display == Grid` and `grid_columns` is empty), and the slots that were not legal are named in
/// the third value. `main` is the main axis of the flex container this box is a child of: a flex
/// basis runs along its parent's main axis, not the box's own.
pub(super) fn box_style(s: &c::BoxStyle, paint: &c::Paint, dev: Device, main: Axis) -> (Style, Option<f32>, Invalid) {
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
    let mut slots = Slots { dev, invalid: Vec::new() };
    // A border is one width on four sides: across (left, right) and down (top, bottom) it
    // converts at its own axis.
    let (border_x, border_y) = match &paint.border {
        None => (LengthPercentage::ZERO, LengthPercentage::ZERO),
        Some(b) => {
            let side = |axis| number(b.width, false).map(|v| dev.border(v, axis)).filter(|v| v.abs() <= MAX_DEVICE);
            let across = slots.take("border", side(Axis::X), 0.0);
            let down = side(Axis::Y).unwrap_or(0.0);
            (LengthPercentage::length(across), LengthPercentage::length(down))
        }
    };
    let overflow = match overflow {
        c::Overflow::Visible => TOverflow::Visible,
        c::Overflow::Clip => TOverflow::Clip,
        c::Overflow::Scroll => TOverflow::Scroll,
    };
    let gap = {
        let width = slots.take("gap", lp(&gap.width, dev, Axis::X), LengthPercentage::ZERO);
        let height = slots.take("gap", lp(&gap.height, dev, Axis::Y), LengthPercentage::ZERO);
        Size { width, height }
    };
    let explicit_columns = slots.tracks("grid_columns", Axis::X, grid_columns);
    let validated_auto_fill_min = match grid_auto_fill_min {
        c::Dimension::Auto => None,
        c::Dimension::Px(scalar) => slots.take(
            "grid_auto_fill_min",
            (scalar.value >= 1.0)
                .then(|| length(scalar, dev, Axis::X, false))
                .flatten()
                .map(Some),
            None,
        ),
        _ => slots.take("grid_auto_fill_min", None, None),
    };
    let auto_fill_min = (*display == c::Display::Grid && grid_columns.is_empty()).then_some(validated_auto_fill_min).flatten();
    let grid_template_columns = if let Some(min_col_dev) = auto_fill_min {
        vec![auto_fill_columns(min_col_dev)].into_iter().collect()
    } else {
        explicit_columns.into_iter().collect()
    };
    let grid_auto_rows = match grid_auto_rows {
        c::Dimension::Auto => Vec::new(),
        other => slots.take("grid_auto_rows", track_sizing(other, dev, Axis::Y).map(|ts| vec![ts]), Vec::new()),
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
            c::Wrap::NoWrap => FlexWrap::NoWrap,
            c::Wrap::Wrap => FlexWrap::Wrap,
            c::Wrap::WrapReverse => FlexWrap::WrapReverse,
        },
        gap,
        padding: slots.edges_lp("padding", padding),
        border: Rect { left: border_x, right: border_x, top: border_y, bottom: border_y },
        margin: slots.edges_lpa("margin", margin, true, LengthPercentageAuto::ZERO),
        size: slots.size2("size", size),
        min_size: slots.size2_lpa("min_size", min_size),
        max_size: slots.size2_lpa("max_size", max_size),
        position: match position {
            c::Position::Relative => TPosition::Relative,
            c::Position::Absolute => TPosition::Absolute,
        },
        inset: slots.edges_lpa("inset", inset, true, LengthPercentageAuto::auto()),
        overflow: Point { x: overflow, y: overflow },
        scrollbar_width: 0.0,
        align_items: item(align_items).unwrap_or(AlignItems::STRETCH),
        align_self: item(align_self),
        align_content: content(align_content, AlignContent::STRETCH),
        justify_content: content(justify_content, AlignContent::FLEX_START),
        flex_grow: slots.weight("grow", *grow, 0.0),
        flex_shrink: slots.weight("shrink", *shrink, 1.0),
        flex_basis: {
            let basis = basis_dim(basis, dev, main);
            slots.take("basis", basis, Dimension::auto())
        },
        grid_template_columns,
        grid_template_rows: slots.tracks("grid_rows", Axis::Y, grid_rows).into_iter().collect(),
        grid_auto_flow: match grid_auto_flow {
            c::GridAutoFlow::Row => TGridAutoFlow::Row,
            c::GridAutoFlow::RowDense => TGridAutoFlow::RowDense,
            c::GridAutoFlow::Column if auto_fill_min.is_none() => TGridAutoFlow::Column,
            c::GridAutoFlow::ColumnDense if auto_fill_min.is_none() => TGridAutoFlow::ColumnDense,
            c::GridAutoFlow::Column | c::GridAutoFlow::ColumnDense => {
                slots.take("grid_auto_flow", None, TGridAutoFlow::Row)
            }
        },
        grid_auto_rows: grid_auto_rows.into_iter().collect(),
        grid_column: slots.take("grid_column_span", span_line(grid_column_span), auto_span.clone()),
        grid_row: slots.take("grid_row_span", span_line(grid_row_span), auto_span),
        ..Style::default()
    };
    (style, auto_fill_min, slots.invalid)
}

fn plot_dim(d: &c::Dimension, dev: Device, axis: Axis) -> Option<Dimension> {
    match d {
        c::Dimension::Px(s) => length(s, dev, axis, false).map(Dimension::length),
        c::Dimension::Percent(s) => percent(s, false).map(Dimension::percent),
        c::Dimension::Auto | c::Dimension::Content | c::Dimension::Fr(_) => None,
    }
}

/// A Plot's style: explicit `Px`/`Percent` `width`/`height` when authored (falling back to
/// `dev.plot()` `300x150` logical px when `None` or invalid). Default/percent sides stay capped
/// at `100%` of the parent so default plots shrink cleanly inside narrow cards, while explicit
/// valid `Px` sides keep `max_size: auto` (and `flex_shrink: 0.0` for `Px` height in a vertical
/// parent) so tall plots and stacked timelines keep their authored extent and scroll cleanly.
pub(super) fn plot_style(
    width: Option<&c::Dimension>,
    height: Option<&c::Dimension>,
    dev: Device,
    main: Axis,
) -> (Style, Invalid) {
    let mut slots = Slots { dev, invalid: Vec::new() };
    let (def_w, def_h) = dev.plot();
    let valid_w = width.and_then(|dim| plot_dim(dim, dev, Axis::X));
    let w = match width {
        None => Dimension::length(def_w),
        Some(_) => slots.take("width", valid_w, Dimension::length(def_w)),
    };
    let valid_h = height.and_then(|dim| plot_dim(dim, dev, Axis::Y));
    let h = match height {
        None => Dimension::length(def_h),
        Some(_) => slots.take("height", valid_h, Dimension::length(def_h)),
    };
    let explicit_px_w = valid_w.is_some() && matches!(width, Some(c::Dimension::Px(_)));
    let explicit_px_h = valid_h.is_some() && matches!(height, Some(c::Dimension::Px(_)));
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
    let mut slots = Slots { dev, invalid: Vec::new() };
    let side = |slots: &mut Slots, value: f64, axis: Axis| {
        let v = slots.take("size", length(&c::Scalar { value }, dev, axis, false), 0.0);
        (Dimension::length(v), LengthPercentageAuto::length(v))
    };
    let (w, wa) = side(&mut slots, width, Axis::X);
    let (h, ha) = side(&mut slots, height, Axis::Y);
    let style = Style {
        size: Size { width: w, height: h },
        min_size: Size { width: wa, height: ha },
        max_size: Size { width: wa, height: ha },
        flex_shrink: 0.0,
        ..Style::default()
    };
    (style, slots.invalid)
}
