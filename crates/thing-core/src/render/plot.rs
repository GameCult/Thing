//! A Plot lowered to geometry: the domain, then Polylines, Polygons or FillRects. Pure and
//! bounded: a series of N points gives at most N vertices (Line), 2N (Area: each run of m >= 2
//! points adds two baseline vertices) or N rects (Bar); a non-finite or unrepresentable (f32) point is skipped with one diagnostic, never drawn.

use thing_contract::{PlotMark, PlotNode};

use super::Painter;
use super::ir::{CornerRadii, FillPaint, RenderOp, StrokeCap, StrokeJoin};
use crate::bind::{Bound, Field};
use crate::diagnostic::{Code, Diagnostic};
use crate::layout::Rect;

/// One axis' domain: an explicit bound that is finite and not crossed by the other end is kept,
/// anything else takes the data value and is named; equal ends widen by 1 each way.
fn domain(explicit: (Option<f64>, Option<f64>), data: (f64, f64), names: (&'static str, &'static str), invalid: &mut Vec<&'static str>) -> (f64, f64) {
    let (mut lo, mut hi) = (explicit.0.filter(|v| v.is_finite()), explicit.1.filter(|v| v.is_finite()));
    if explicit.0.is_some() && lo.is_none() {
        invalid.push(names.0);
    }
    if explicit.1.is_some() && hi.is_none() {
        invalid.push(names.1);
    }
    if let (Some(a), Some(b)) = (lo, hi) {
        if a > b {
            invalid.extend([names.0, names.1]);
            (lo, hi) = (None, None);
        }
    } else if let Some(a) = lo {
        if a > data.1 {
            invalid.push(names.0);
            lo = None;
        }
    } else if let Some(b) = hi {
        if b < data.0 {
            invalid.push(names.1);
            hi = None;
        }
    }
    let (lo, hi) = (lo.unwrap_or(data.0), hi.unwrap_or(data.1));
    if lo == hi { (lo - 1.0, hi + 1.0) } else { (lo, hi) }
}

/// Where the series lands in `rect`: screen y grows down.
struct Frame {
    rect: Rect,
    x: (f64, f64),
    y: (f64, f64),
}

impl Frame {
    /// A point of the series as f32 screen coordinates, `None` when either does not fit an f32.
    fn at(&self, i: usize, v: f64) -> Option<(f32, f32)> {
        let tx = halved(i as f64, self.x);
        let x = (self.rect.x as f64 + tx * self.rect.w as f64) as f32;
        let y = self.value(v) as f32;
        (x.is_finite() && y.is_finite()).then_some((x, y))
    }

    /// Screen y of a value: y grows down. Halves keep a span near f64's range from overflowing.
    fn value(&self, v: f64) -> f64 {
        self.rect.y as f64 + self.rect.h as f64 - halved(v, self.y) * self.rect.h as f64
    }
}

/// Where `v` falls in `(lo, hi)`, 0 to 1, computed on halves so `hi - lo` cannot overflow.
fn halved(v: f64, (lo, hi): (f64, f64)) -> f64 {
    (v / 2.0 - lo / 2.0) / (hi / 2.0 - lo / 2.0)
}

impl Painter<'_, '_> {
    pub(super) fn plot(&mut self, n: &thing_contract::PlotNode, rect: Rect) {
        let tree = self.tree;
        match tree.value(&n.common.id, Field::Series) {
            Some(Bound::Series(values)) => self.plot_series(n, values, rect),
            Some(Bound::Error(_)) => self.placeholder(&n.common.id, rect),
            _ => {}
        }
    }

    /// A point that was not drawn is said once for the plot, whatever the reason.
    fn dropped(&mut self, n: &PlotNode) {
        self.out.diagnostics.push(Diagnostic {
            code: Code::StyleValueInvalid,
            surface: self.tree.resolved().document().record_key(),
            node: Some(n.common.id.clone()),
            detail: "series".to_string(),
        });
    }

    fn plot_series(&mut self, n: &PlotNode, values: &[f64], rect: Rect) {
        if values.is_empty() || !(rect.w > 0.0 && rect.h > 0.0) {
            return;
        }
        let finite = || values.iter().copied().filter(|v| v.is_finite());
        let low = finite().fold(f64::INFINITY, f64::min);
        let high = finite().fold(f64::NEG_INFINITY, f64::max);
        let data_y = if low <= high { (low, high) } else { (0.0, 0.0) };
        let mut invalid = Vec::new();
        let x = domain(
            (n.x_min.map(|v| v.get()), n.x_max.map(|v| v.get())),
            (0.0, (values.len() - 1) as f64),
            ("x_min", "x_max"),
            &mut invalid,
        );
        let y = domain(
            (n.y_min.map(|v| v.get()), n.y_max.map(|v| v.get())),
            data_y,
            ("y_min", "y_max"),
            &mut invalid,
        );
        for name in invalid {
            self.out.diagnostics.push(Diagnostic {
                code: Code::StyleValueInvalid,
                surface: self.tree.resolved().document().record_key(),
                node: Some(n.common.id.clone()),
                detail: name.to_string(),
            });
        }
        let frame = Frame { rect, x, y };
        let color = self.named(&n.common.id, "thing.plot.mark");
        let width = 2.0;
        let base = frame.value(0.0f64.clamp(y.0, y.1));
        if !(base as f32).is_finite() {
            self.dropped(n);
            return;
        }
        enum PlotShape {
            Bar(Rect),
            Polyline(Vec<(f32, f32)>),
            Polygon(Vec<(f32, f32)>),
        }

        let mut shapes: Vec<PlotShape> = Vec::new();
        let mut dropped = false;
        match n.mark {
            PlotMark::Bar => {
                let slot = rect.w / values.len() as f32;
                for (i, v) in values.iter().enumerate() {
                    let top = frame.value(*v);
                    let (y0, y1) = (top.min(base) as f32, top.max(base) as f32);
                    let bar = Rect { x: rect.x + slot * i as f32, y: y0, w: slot, h: y1 - y0 };
                    if v.is_finite() && [bar.x, bar.y, bar.w, bar.h].iter().all(|c| c.is_finite()) {
                        shapes.push(PlotShape::Bar(bar));
                    } else {
                        dropped = true;
                    }
                }
            }
            PlotMark::Line | PlotMark::Area => {
                let mut run: Vec<(f32, f32)> = Vec::new();
                let flush = |run: &mut Vec<(f32, f32)>, shapes: &mut Vec<PlotShape>| {
                    if run.len() >= 2 {
                        let mut points = std::mem::take(run);
                        if n.mark == PlotMark::Area {
                            let (first, last) = (points[0].0, points[points.len() - 1].0);
                            points.extend([(last, base as f32), (first, base as f32)]);
                            shapes.push(PlotShape::Polygon(points));
                        } else {
                            shapes.push(PlotShape::Polyline(points));
                        }
                    }
                    run.clear();
                };
                for (i, v) in values.iter().enumerate() {
                    match v.is_finite().then(|| frame.at(i, *v)).flatten() {
                        Some(point) => run.push(point),
                        None => {
                            dropped = true;
                            flush(&mut run, &mut shapes);
                        }
                    }
                }
                flush(&mut run, &mut shapes);
            }
        }
        if dropped {
            self.dropped(n);
        }
        if shapes.is_empty() {
            return;
        }
        self.out.ir.push_op(RenderOp::ClipPush { rect, radii: CornerRadii::ZERO });
        for shape in shapes {
            match shape {
                PlotShape::Bar(bar) => self.out.ir.push_op(RenderOp::FillRect {
                    rect: bar,
                    radii: CornerRadii::ZERO,
                    fill: FillPaint::Solid(color),
                    shadow: None,
                }),
                PlotShape::Polyline(pts) => {
                    let points = self.out.ir.push_points(&pts);
                    self.out.ir.push_op(RenderOp::Polyline {
                        points,
                        width,
                        cap: StrokeCap::Butt,
                        join: StrokeJoin::Miter,
                        color,
                    });
                }
                PlotShape::Polygon(pts) => {
                    let points = self.out.ir.push_points(&pts);
                    self.out.ir.push_op(RenderOp::Polygon {
                        points,
                        fill: FillPaint::Solid(color),
                    });
                }
            }
        }
        self.out.ir.push_op(RenderOp::ClipPop);
    }
}
