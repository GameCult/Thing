//! Flat, typed-index, Y-down render IR. Paint order is emission order: nothing carries a
//! stacking value or an escape hatch. All coordinates (including `PathOp`, `CornerRadii`,
//! `Affine2D`, and `Glyph`) are screen Y-down logical px (Pixels) or cells (Cells); `Arc` angles
//! are clockwise-positive (0 = +X, +pi/2 = +Y down, -pi/2 = -Y up). Nonzero winding rule only.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;

use thing_contract::Rgba;

use crate::layout::{CellStyle, FontAxis, FontId, Glyph, Rect};
use crate::text::CellText;

/// Typed half-open span `[off, off + len)` into one side table of `RenderIr`.
pub struct IrSpan<T> {
    pub off: u32,
    pub len: u32,
    _marker: PhantomData<fn() -> T>,
}

impl<T> IrSpan<T> {
    pub const EMPTY: Self = Self { off: 0, len: 0, _marker: PhantomData };

    pub const fn new(off: u32, len: u32) -> Self {
        Self { off, len, _marker: PhantomData }
    }

    pub const fn is_empty(self) -> bool {
        self.len == 0
    }
}

impl<T> Copy for IrSpan<T> {}

impl<T> Clone for IrSpan<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> PartialEq for IrSpan<T> {
    fn eq(&self, other: &Self) -> bool {
        self.off == other.off && self.len == other.len
    }
}

impl<T> Eq for IrSpan<T> {}

impl<T> Hash for IrSpan<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.off.hash(state);
        self.len.hash(state);
    }
}

impl<T> fmt::Debug for IrSpan<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IrSpan").field("off", &self.off).field("len", &self.len).finish()
    }
}

/// Typed single-element index into one side table of `RenderIr`.
pub struct IrIndex<T> {
    pub index: u32,
    _marker: PhantomData<fn() -> T>,
}

impl<T> IrIndex<T> {
    pub const fn new(index: u32) -> Self {
        Self { index, _marker: PhantomData }
    }
}

impl<T> Copy for IrIndex<T> {}

impl<T> Clone for IrIndex<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> PartialEq for IrIndex<T> {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
    }
}

impl<T> Eq for IrIndex<T> {}

impl<T> Hash for IrIndex<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.index.hash(state);
    }
}

impl<T> fmt::Debug for IrIndex<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IrIndex").field("index", &self.index).finish()
    }
}

/// Per-corner radii `[tl, tr, br, bl]` in logical px (or cells).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CornerRadii {
    pub tl: f32,
    pub tr: f32,
    pub br: f32,
    pub bl: f32,
}

impl CornerRadii {
    pub const ZERO: Self = Self { tl: 0.0, tr: 0.0, br: 0.0, bl: 0.0 };

    pub const fn uniform(r: f32) -> Self {
        Self { tl: r, tr: r, br: r, bl: r }
    }

    pub fn inset(self, by: f32) -> Self {
        Self {
            tl: (self.tl - by).max(0.0),
            tr: (self.tr - by).max(0.0),
            br: (self.br - by).max(0.0),
            bl: (self.bl - by).max(0.0),
        }
    }

    pub fn is_uniform(self) -> bool {
        self.tl == self.tr && self.tr == self.br && self.br == self.bl
    }

    pub fn any_positive(self) -> bool {
        self.tl > 0.0 || self.tr > 0.0 || self.br > 0.0 || self.bl > 0.0
    }

    pub fn is_finite_non_neg(self) -> bool {
        [self.tl, self.tr, self.br, self.bl].into_iter().all(|r| r.is_finite() && r >= 0.0)
    }
}

/// 2D affine transform mapping `(x, y) -> (a*x + c*y + tx, b*x + d*y + ty)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine2D {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Affine2D {
    pub const IDENTITY: Self = Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 };

    pub const fn translate(tx: f32, ty: f32) -> Self {
        Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx, ty }
    }

    pub const fn scale(sx: f32, sy: f32) -> Self {
        Self { a: sx, b: 0.0, c: 0.0, d: sy, tx: 0.0, ty: 0.0 }
    }

    pub fn rotate(rad: f32) -> Self {
        let (sin, cos) = rad.sin_cos();
        Self { a: cos, b: sin, c: -sin, d: cos, tx: 0.0, ty: 0.0 }
    }

    /// Compose `next * self`: apply `self` first, then `next`.
    pub fn then(self, next: Self) -> Self {
        Self {
            a: next.a * self.a + next.c * self.b,
            b: next.b * self.a + next.d * self.b,
            c: next.a * self.c + next.c * self.d,
            d: next.b * self.c + next.d * self.d,
            tx: next.a * self.tx + next.c * self.ty + next.tx,
            ty: next.b * self.tx + next.d * self.ty + next.ty,
        }
    }

    pub fn transform_point(self, (x, y): (f32, f32)) -> (f32, f32) {
        (self.a * x + self.c * y + self.tx, self.b * x + self.d * y + self.ty)
    }

    pub fn is_axis_aligned_rect(self) -> bool {
        self.is_finite() && ((self.b == 0.0 && self.c == 0.0) || (self.a == 0.0 && self.d == 0.0))
    }

    pub fn is_finite(self) -> bool {
        [self.a, self.b, self.c, self.d, self.tx, self.ty].into_iter().all(f32::is_finite)
    }

    pub fn inverse(self) -> Option<Self> {
        if !self.is_finite() {
            return None;
        }
        let det = self.a * self.d - self.b * self.c;
        if !det.is_finite() || det == 0.0 {
            return None;
        }
        let inv_det = 1.0 / det;
        let out = Self {
            a: self.d * inv_det,
            b: -self.b * inv_det,
            c: -self.c * inv_det,
            d: self.a * inv_det,
            tx: (self.c * self.ty - self.d * self.tx) * inv_det,
            ty: (self.b * self.tx - self.a * self.ty) * inv_det,
        };
        out.is_finite().then_some(out)
    }
}

impl Default for Affine2D {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// Dilated-footprint parity drop shadow (no offscreen blur target).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropShadow {
    pub offset: (f32, f32),
    pub blur_px: f32,
    pub color: Rgba,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokeCap {
    Butt,
    Square,
    Round,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokeJoin {
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrokeStyle {
    pub width: f32,
    pub cap: StrokeCap,
    pub join: StrokeJoin,
    pub miter_limit: f32,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self { width: 1.0, cap: StrokeCap::Butt, join: StrokeJoin::Miter, miter_limit: 4.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientKind {
    Linear { start: (f32, f32), end: (f32, f32) },
    Radial { center: (f32, f32), radius: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    pub offset: f32,
    pub color: Rgba,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gradient {
    pub kind: GradientKind,
    pub stops: IrSpan<GradientStop>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FillPaint {
    Solid(Rgba),
    Gradient(IrIndex<Gradient>),
}

/// Path verb in screen Y-down coordinates; `Arc` angles are clockwise-positive.
/// `Line`, `Arc`, and `Rect`/`Circle`/`RoundedRect` with `stroke_width: Some(_)` produce
/// pre-expanded filled contour bands painted by `RenderOp::Path.fill`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathOp {
    MoveTo { x: f32, y: f32 },
    LineTo { x: f32, y: f32 },
    QuadTo { cx: f32, cy: f32, x: f32, y: f32 },
    CubicTo { c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32 },
    Close,
    Line { x0: f32, y0: f32, w0: f32, x1: f32, y1: f32, w1: f32, cap: StrokeCap },
    Rect { x: f32, y: f32, w: f32, h: f32, stroke_width: Option<f32> },
    Circle { cx: f32, cy: f32, r: f32, stroke_width: Option<f32> },
    RoundedRect { x: f32, y: f32, w: f32, h: f32, radii: CornerRadii, stroke_width: Option<f32> },
    Arc { cx: f32, cy: f32, radius: f32, start_rad: f32, end_rad: f32, stroke_width: f32 },
}

impl PathOp {
    pub fn is_pre_expanded(&self) -> bool {
        matches!(
            self,
            Self::Line { .. }
                | Self::Arc { .. }
                | Self::Rect { stroke_width: Some(_), .. }
                | Self::Circle { stroke_width: Some(_), .. }
                | Self::RoundedRect { stroke_width: Some(_), .. }
        )
    }
}

/// Shaped glyphs (Pixels) or terminal grapheme text (Cells).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextRunRef {
    Glyphs {
        font: FontId,
        size: f32,
        glyphs: IrSpan<Glyph>,
        axes: IrSpan<FontAxis>,
        palette: Option<u32>,
    },
    Cells {
        text: IrIndex<CellText>,
        style: CellStyle,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RenderOp {
    FillRect { rect: Rect, radii: CornerRadii, fill: FillPaint, shadow: Option<IrIndex<DropShadow>> },
    StrokeRect { rect: Rect, radii: CornerRadii, width: f32, fill: FillPaint, shadow: Option<IrIndex<DropShadow>> },
    Polyline { points: IrSpan<(f32, f32)>, width: f32, cap: StrokeCap, join: StrokeJoin, color: Rgba },
    Polygon { points: IrSpan<(f32, f32)>, fill: FillPaint },
    Path {
        origin: (f32, f32),
        ops: IrSpan<PathOp>,
        cache_key: Option<u64>,
        fill: Option<FillPaint>,
        stroke: Option<StrokeStyle>,
        shadow: Option<IrIndex<DropShadow>>,
    },
    /// One line of text at `origin` (its top-left).
    Text { origin: (f32, f32), run: TextRunRef, color: Rgba, shadow: Option<IrIndex<DropShadow>> },
    Image { rect: Rect, uri: IrSpan<u8>, alt: IrSpan<u8> },
    Embed { rect: Rect, slot_kind: IrSpan<u8>, slot_id: IrSpan<u8> },
    ClipPush { rect: Rect, radii: CornerRadii },
    ClipPop,
    TransformPush { matrix: Affine2D },
    TransformPop,
    OpacityPush { alpha: f32 },
    OpacityPop,
}

/// Self-contained Y-down render command stream and 9 typed side tables.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RenderIr {
    pub ops: Vec<RenderOp>,
    pub glyphs: Vec<Glyph>,
    pub points: Vec<(f32, f32)>,
    pub paths: Vec<PathOp>,
    pub stops: Vec<GradientStop>,
    pub gradients: Vec<Gradient>,
    pub shadows: Vec<DropShadow>,
    pub axes: Vec<FontAxis>,
    pub cell_texts: Vec<CellText>,
    pub strings: String,
}

fn span_range(table_len: usize, off: u32, len: u32) -> Option<(usize, usize)> {
    let start = u64::from(off);
    let end = start.checked_add(u64::from(len))?;
    if end > table_len as u64 {
        return None;
    }
    let start_usize = usize::try_from(start).ok()?;
    let end_usize = usize::try_from(end).ok()?;
    Some((start_usize, end_usize))
}

fn push_slice<T: Copy>(table: &mut Vec<T>, slice: &[T]) -> IrSpan<T> {
    let off = u32::try_from(table.len()).expect("RenderIr side table overflow");
    let len = u32::try_from(slice.len()).expect("RenderIr span overflow");
    let _ = off.checked_add(len).expect("RenderIr span end overflow");
    table.extend_from_slice(slice);
    IrSpan::new(off, len)
}

fn push_one<T>(table: &mut Vec<T>, value: T) -> IrIndex<T> {
    let index = u32::try_from(table.len()).expect("RenderIr side table overflow");
    table.push(value);
    IrIndex::new(index)
}

fn get_span<T>(table: &[T], span: IrSpan<T>) -> Option<&[T]> {
    let (start, end) = span_range(table.len(), span.off, span.len)?;
    table.get(start..end)
}

impl RenderIr {
    pub fn push_op(&mut self, op: RenderOp) {
        self.ops.push(op);
    }

    pub fn push_glyphs(&mut self, glyphs: &[Glyph]) -> IrSpan<Glyph> {
        push_slice(&mut self.glyphs, glyphs)
    }

    pub fn push_points(&mut self, points: &[(f32, f32)]) -> IrSpan<(f32, f32)> {
        push_slice(&mut self.points, points)
    }

    pub fn push_path_ops(&mut self, ops: &[PathOp]) -> IrSpan<PathOp> {
        push_slice(&mut self.paths, ops)
    }

    pub fn push_stops(&mut self, stops: &[GradientStop]) -> IrSpan<GradientStop> {
        push_slice(&mut self.stops, stops)
    }

    pub fn push_gradient(&mut self, gradient: Gradient) -> IrIndex<Gradient> {
        push_one(&mut self.gradients, gradient)
    }

    pub fn push_shadow(&mut self, shadow: DropShadow) -> IrIndex<DropShadow> {
        push_one(&mut self.shadows, shadow)
    }

    pub fn push_axes(&mut self, axes: &[FontAxis]) -> IrSpan<FontAxis> {
        push_slice(&mut self.axes, axes)
    }

    pub fn push_cell_text(&mut self, text: CellText) -> IrIndex<CellText> {
        push_one(&mut self.cell_texts, text)
    }

    pub fn push_str(&mut self, s: &str) -> IrSpan<u8> {
        let off = u32::try_from(self.strings.len()).expect("RenderIr string table overflow");
        let len = u32::try_from(s.len()).expect("RenderIr string span overflow");
        let _ = off.checked_add(len).expect("RenderIr string end overflow");
        self.strings.push_str(s);
        IrSpan::new(off, len)
    }

    pub fn glyphs(&self, span: IrSpan<Glyph>) -> Option<&[Glyph]> {
        get_span(&self.glyphs, span)
    }

    pub fn points(&self, span: IrSpan<(f32, f32)>) -> Option<&[(f32, f32)]> {
        get_span(&self.points, span)
    }

    pub fn path_ops(&self, span: IrSpan<PathOp>) -> Option<&[PathOp]> {
        get_span(&self.paths, span)
    }

    pub fn stops(&self, span: IrSpan<GradientStop>) -> Option<&[GradientStop]> {
        get_span(&self.stops, span)
    }

    pub fn gradient(&self, idx: IrIndex<Gradient>) -> Option<&Gradient> {
        self.gradients.get(idx.index as usize)
    }

    pub fn shadow(&self, idx: IrIndex<DropShadow>) -> Option<&DropShadow> {
        self.shadows.get(idx.index as usize)
    }

    pub fn axes(&self, span: IrSpan<FontAxis>) -> Option<&[FontAxis]> {
        get_span(&self.axes, span)
    }

    pub fn cell_text(&self, idx: IrIndex<CellText>) -> Option<&CellText> {
        self.cell_texts.get(idx.index as usize)
    }

    pub fn str(&self, span: IrSpan<u8>) -> Option<&str> {
        let (start, end) = span_range(self.strings.len(), span.off, span.len)?;
        self.strings.get(start..end)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StackKind {
    Clip,
    Transform,
    Opacity,
}

/// Whether every `ClipPush`, `TransformPush`, and `OpacityPush` has a matching strict-LIFO pop.
pub fn balanced(ir: &RenderIr) -> bool {
    let mut stack = Vec::new();
    for op in &ir.ops {
        match op {
            RenderOp::ClipPush { .. } => stack.push(StackKind::Clip),
            RenderOp::ClipPop => {
                if stack.pop() != Some(StackKind::Clip) {
                    return false;
                }
            }
            RenderOp::TransformPush { .. } => stack.push(StackKind::Transform),
            RenderOp::TransformPop => {
                if stack.pop() != Some(StackKind::Transform) {
                    return false;
                }
            }
            RenderOp::OpacityPush { .. } => stack.push(StackKind::Opacity),
            RenderOp::OpacityPop => {
                if stack.pop() != Some(StackKind::Opacity) {
                    return false;
                }
            }
            _ => {}
        }
    }
    stack.is_empty()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderIrError {
    UnbalancedStack,
    InvalidSpan { table: &'static str, off: u32, len: u32 },
    InvalidIndex { table: &'static str, index: u32 },
    InvalidUtf8 { off: u32, len: u32 },
    InvalidGeometry(&'static str),
    InvalidPaint(&'static str),
    InvalidOpacity,
    InvalidTransform,
    InvalidShadow,
    InvalidStroke(&'static str),
    InvalidText(&'static str),
    DoubleStroke,
}

impl fmt::Display for RenderIrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnbalancedStack => write!(f, "unbalanced push/pop stack"),
            Self::InvalidSpan { table, off, len } => write!(f, "invalid span {off}..+{len} into {table}"),
            Self::InvalidIndex { table, index } => write!(f, "invalid index {index} into {table}"),
            Self::InvalidUtf8 { off, len } => write!(f, "non-UTF-8-boundary span {off}..+{len}"),
            Self::InvalidGeometry(msg) => write!(f, "invalid geometry: {msg}"),
            Self::InvalidPaint(msg) => write!(f, "invalid paint: {msg}"),
            Self::InvalidOpacity => write!(f, "opacity alpha outside finite 0..=1"),
            Self::InvalidTransform => write!(f, "non-finite Affine2D matrix"),
            Self::InvalidShadow => write!(f, "invalid DropShadow"),
            Self::InvalidStroke(msg) => write!(f, "invalid stroke: {msg}"),
            Self::InvalidText(msg) => write!(f, "invalid text: {msg}"),
            Self::DoubleStroke => write!(f, "DoubleStroke: Path.stroke cannot combine with pre-expanded PathOp"),
        }
    }
}

impl std::error::Error for RenderIrError {}

fn check_rect(rect: Rect) -> Result<(), RenderIrError> {
    if !rect.x.is_finite() || !rect.y.is_finite() || !rect.w.is_finite() || rect.w < 0.0 || !rect.h.is_finite() || rect.h < 0.0 {
        return Err(RenderIrError::InvalidGeometry("rect must be finite with non-negative size"));
    }
    Ok(())
}

fn check_radii(radii: CornerRadii) -> Result<(), RenderIrError> {
    if !radii.is_finite_non_neg() {
        return Err(RenderIrError::InvalidGeometry("corner radii must be finite and non-negative"));
    }
    Ok(())
}

fn check_path_op(op: &PathOp) -> Result<(), RenderIrError> {
    match *op {
        PathOp::MoveTo { x, y } | PathOp::LineTo { x, y } => {
            if !x.is_finite() || !y.is_finite() {
                return Err(RenderIrError::InvalidGeometry("MoveTo/LineTo coordinates must be finite"));
            }
        }
        PathOp::QuadTo { cx, cy, x, y } => {
            if !cx.is_finite() || !cy.is_finite() || !x.is_finite() || !y.is_finite() {
                return Err(RenderIrError::InvalidGeometry("QuadTo coordinates must be finite"));
            }
        }
        PathOp::CubicTo { c1x, c1y, c2x, c2y, x, y } => {
            if !c1x.is_finite() || !c1y.is_finite() || !c2x.is_finite() || !c2y.is_finite() || !x.is_finite() || !y.is_finite() {
                return Err(RenderIrError::InvalidGeometry("CubicTo coordinates must be finite"));
            }
        }
        PathOp::Close => {}
        PathOp::Line { x0, y0, w0, x1, y1, w1, cap } => {
            if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() {
                return Err(RenderIrError::InvalidGeometry("PathOp::Line endpoints must be finite"));
            }
            if !w0.is_finite() || w0 < 0.0 || !w1.is_finite() || w1 < 0.0 {
                return Err(RenderIrError::InvalidStroke("PathOp::Line widths must be finite and non-negative"));
            }
            if cap == StrokeCap::Round {
                return Err(RenderIrError::InvalidStroke("PathOp::Line supports Butt or Square cap only"));
            }
        }
        PathOp::Rect { x, y, w, h, stroke_width } => {
            if !x.is_finite() || !y.is_finite() || !w.is_finite() || w < 0.0 || !h.is_finite() || h < 0.0 {
                return Err(RenderIrError::InvalidGeometry("PathOp::Rect must be finite with non-negative size"));
            }
            if let Some(sw) = stroke_width
                && (!sw.is_finite() || sw <= 0.0)
            {
                return Err(RenderIrError::InvalidStroke("PathOp::Rect stroke_width must be finite and positive"));
            }
        }
        PathOp::Circle { cx, cy, r, stroke_width } => {
            if !cx.is_finite() || !cy.is_finite() || !r.is_finite() || r <= 0.0 {
                return Err(RenderIrError::InvalidGeometry("PathOp::Circle must be finite with positive radius"));
            }
            if let Some(sw) = stroke_width
                && (!sw.is_finite() || sw <= 0.0)
            {
                return Err(RenderIrError::InvalidStroke("PathOp::Circle stroke_width must be finite and positive"));
            }
        }
        PathOp::RoundedRect { x, y, w, h, radii, stroke_width } => {
            if !x.is_finite() || !y.is_finite() || !w.is_finite() || w < 0.0 || !h.is_finite() || h < 0.0 {
                return Err(RenderIrError::InvalidGeometry("PathOp::RoundedRect must be finite with non-negative size"));
            }
            check_radii(radii)?;
            if let Some(sw) = stroke_width
                && (!sw.is_finite() || sw <= 0.0)
            {
                return Err(RenderIrError::InvalidStroke("PathOp::RoundedRect stroke_width must be finite and positive"));
            }
        }
        PathOp::Arc { cx, cy, radius, start_rad, end_rad, stroke_width } => {
            if !cx.is_finite() || !cy.is_finite() || !start_rad.is_finite() || !end_rad.is_finite() {
                return Err(RenderIrError::InvalidGeometry("PathOp::Arc coordinates and angles must be finite"));
            }
            if !radius.is_finite() || radius <= 0.0 {
                return Err(RenderIrError::InvalidGeometry("PathOp::Arc radius must be finite and positive"));
            }
            if !stroke_width.is_finite() || stroke_width <= 0.0 {
                return Err(RenderIrError::InvalidStroke("PathOp::Arc stroke_width must be finite and positive"));
            }
        }
    }
    Ok(())
}

fn check_fill(ir: &RenderIr, fill: FillPaint) -> Result<(), RenderIrError> {
    if let FillPaint::Gradient(idx) = fill
        && ir.gradient(idx).is_none()
    {
        return Err(RenderIrError::InvalidIndex { table: "gradients", index: idx.index });
    }
    Ok(())
}

fn check_shadow(ir: &RenderIr, shadow: Option<IrIndex<DropShadow>>) -> Result<(), RenderIrError> {
    if let Some(idx) = shadow
        && ir.shadow(idx).is_none()
    {
        return Err(RenderIrError::InvalidIndex { table: "shadows", index: idx.index });
    }
    Ok(())
}

fn check_str(ir: &RenderIr, span: IrSpan<u8>) -> Result<(), RenderIrError> {
    let (start, end) = span_range(ir.strings.len(), span.off, span.len).ok_or(RenderIrError::InvalidSpan {
        table: "strings",
        off: span.off,
        len: span.len,
    })?;
    if !ir.strings.is_char_boundary(start) || !ir.strings.is_char_boundary(end) {
        return Err(RenderIrError::InvalidUtf8 { off: span.off, len: span.len });
    }
    Ok(())
}

/// Validate stack discipline, all side-table entries unconditionally, and all op invariants.
pub fn validate(ir: &RenderIr) -> Result<(), RenderIrError> {
    if !balanced(ir) {
        return Err(RenderIrError::UnbalancedStack);
    }

    for g in &ir.glyphs {
        if !g.x.is_finite() || !g.y.is_finite() {
            return Err(RenderIrError::InvalidText("glyph coordinates must be finite"));
        }
    }

    for &(x, y) in &ir.points {
        if !x.is_finite() || !y.is_finite() {
            return Err(RenderIrError::InvalidGeometry("point coordinates must be finite"));
        }
    }

    for op in &ir.paths {
        check_path_op(op)?;
    }

    for stop in &ir.stops {
        if !stop.offset.is_finite() || !(0.0..=1.0).contains(&stop.offset) {
            return Err(RenderIrError::InvalidPaint("gradient stop offset outside finite 0..=1"));
        }
    }

    for grad in &ir.gradients {
        match grad.kind {
            GradientKind::Linear { start, end } => {
                if !start.0.is_finite() || !start.1.is_finite() || !end.0.is_finite() || !end.1.is_finite() {
                    return Err(RenderIrError::InvalidPaint("linear gradient endpoints must be finite"));
                }
            }
            GradientKind::Radial { center, radius } => {
                if !center.0.is_finite() || !center.1.is_finite() || !radius.is_finite() || radius <= 0.0 {
                    return Err(RenderIrError::InvalidPaint("radial gradient must have finite center and positive radius"));
                }
            }
        }
        let stops = ir.stops(grad.stops).ok_or(RenderIrError::InvalidSpan {
            table: "stops",
            off: grad.stops.off,
            len: grad.stops.len,
        })?;
        if stops.is_empty() {
            return Err(RenderIrError::InvalidPaint("gradient must have at least one stop"));
        }
        for pair in stops.windows(2) {
            if pair[1].offset < pair[0].offset {
                return Err(RenderIrError::InvalidPaint("gradient stop offsets must be non-decreasing"));
            }
        }
    }

    for shadow in &ir.shadows {
        if !shadow.offset.0.is_finite()
            || !shadow.offset.1.is_finite()
            || !shadow.blur_px.is_finite()
            || shadow.blur_px < 0.0
        {
            return Err(RenderIrError::InvalidShadow);
        }
    }

    for axis in &ir.axes {
        if !axis.value.is_finite() {
            return Err(RenderIrError::InvalidText("font axis value must be finite"));
        }
    }

    for &op in &ir.ops {
        match op {
            RenderOp::FillRect { rect, radii, fill, shadow } => {
                check_rect(rect)?;
                check_radii(radii)?;
                check_fill(ir, fill)?;
                check_shadow(ir, shadow)?;
            }
            RenderOp::StrokeRect { rect, radii, width, fill, shadow } => {
                check_rect(rect)?;
                check_radii(radii)?;
                if !width.is_finite() || width <= 0.0 {
                    return Err(RenderIrError::InvalidStroke("StrokeRect width must be finite and positive"));
                }
                check_fill(ir, fill)?;
                check_shadow(ir, shadow)?;
            }
            RenderOp::Polyline { points, width, .. } => {
                if ir.points(points).is_none() {
                    return Err(RenderIrError::InvalidSpan {
                        table: "points",
                        off: points.off,
                        len: points.len,
                    });
                }
                if !width.is_finite() || width <= 0.0 {
                    return Err(RenderIrError::InvalidStroke("Polyline width must be finite and positive"));
                }
            }
            RenderOp::Polygon { points, fill } => {
                if ir.points(points).is_none() {
                    return Err(RenderIrError::InvalidSpan {
                        table: "points",
                        off: points.off,
                        len: points.len,
                    });
                }
                check_fill(ir, fill)?;
            }
            RenderOp::Path { origin, ops, cache_key: _, fill, stroke, shadow } => {
                if !origin.0.is_finite() || !origin.1.is_finite() {
                    return Err(RenderIrError::InvalidGeometry("Path origin must be finite"));
                }
                let path_ops = ir.path_ops(ops).ok_or(RenderIrError::InvalidSpan {
                    table: "paths",
                    off: ops.off,
                    len: ops.len,
                })?;
                if let Some(fill) = fill {
                    check_fill(ir, fill)?;
                }
                if let Some(stroke) = stroke {
                    if !stroke.width.is_finite() || stroke.width <= 0.0 {
                        return Err(RenderIrError::InvalidStroke("StrokeStyle width must be finite and positive"));
                    }
                    if !stroke.miter_limit.is_finite() || stroke.miter_limit < 1.0 {
                        return Err(RenderIrError::InvalidStroke("StrokeStyle miter_limit must be finite and >= 1.0"));
                    }
                    if path_ops.iter().any(PathOp::is_pre_expanded) {
                        return Err(RenderIrError::DoubleStroke);
                    }
                }
                check_shadow(ir, shadow)?;
            }
            RenderOp::Text { origin, run, color: _, shadow } => {
                if !origin.0.is_finite() || !origin.1.is_finite() {
                    return Err(RenderIrError::InvalidGeometry("Text origin must be finite"));
                }
                match run {
                    TextRunRef::Glyphs { font: _, size, glyphs, axes, palette: _ } => {
                        if !size.is_finite() || size <= 0.0 {
                            return Err(RenderIrError::InvalidText("Text size must be finite and positive"));
                        }
                        if ir.glyphs(glyphs).is_none() {
                            return Err(RenderIrError::InvalidSpan {
                                table: "glyphs",
                                off: glyphs.off,
                                len: glyphs.len,
                            });
                        }
                        if ir.axes(axes).is_none() {
                            return Err(RenderIrError::InvalidSpan {
                                table: "axes",
                                off: axes.off,
                                len: axes.len,
                            });
                        }
                    }
                    TextRunRef::Cells { text, style: _ } => {
                        if ir.cell_text(text).is_none() {
                            return Err(RenderIrError::InvalidIndex {
                                table: "cell_texts",
                                index: text.index,
                            });
                        }
                    }
                }
                check_shadow(ir, shadow)?;
            }
            RenderOp::Image { rect, uri, alt } => {
                check_rect(rect)?;
                check_str(ir, uri)?;
                check_str(ir, alt)?;
            }
            RenderOp::Embed { rect, slot_kind, slot_id } => {
                check_rect(rect)?;
                check_str(ir, slot_kind)?;
                check_str(ir, slot_id)?;
            }
            RenderOp::ClipPush { rect, radii } => {
                check_rect(rect)?;
                check_radii(radii)?;
            }
            RenderOp::TransformPush { matrix } => {
                if !matrix.is_finite() {
                    return Err(RenderIrError::InvalidTransform);
                }
            }
            RenderOp::OpacityPush { alpha } => {
                if !alpha.is_finite() || !(0.0..=1.0).contains(&alpha) {
                    return Err(RenderIrError::InvalidOpacity);
                }
            }
            RenderOp::ClipPop | RenderOp::TransformPop | RenderOp::OpacityPop => {}
        }
    }

    Ok(())
}
