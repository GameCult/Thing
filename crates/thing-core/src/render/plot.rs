//! A Plot lowered to geometry: shared domain across primary + `extra_series`, optional horizontal
//! guides, then `RenderOp::Path` (2 ops per area series: closed area polygon + open crest polyline
//! with optional glow, or open crest polyline for `Line`) or per-bar `FillRect`s (`Bar`), plus
//! optional peak marker circles. Non-finite or unrepresentable (`f32`) points are skipped with one
//! diagnostic.

use thing_contract::{Channel, PlotMark, PlotNode, PlotSeries, Rgba};

use super::Painter;
use super::ir::{
    CornerRadii, DropShadow, FillPaint, IrIndex, PathOp, RenderOp, StrokeCap, StrokeJoin,
    StrokeStyle,
};
use crate::bind::{Bound, Field, ResolvedVal, Want};
use crate::diagnostic::{Code, Diagnostic};
use crate::layout::Rect;

/// One axis' domain: an explicit bound that is finite and not crossed by the other end is kept,
/// anything else takes the data value and is named; equal ends widen by 1 each way.
fn domain(
    explicit: (Option<f64>, Option<f64>),
    data: (f64, f64),
    names: (&'static str, &'static str),
    invalid: &mut Vec<&'static str>,
) -> (f64, f64) {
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
pub(crate) fn halved(v: f64, (lo, hi): (f64, f64)) -> f64 {
    (v / 2.0 - lo / 2.0) / (hi / 2.0 - lo / 2.0)
}

fn rgba_u8(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    Rgba {
        r: Channel::try_new(r).expect("channel"),
        g: Channel::try_new(g).expect("channel"),
        b: Channel::try_new(b).expect("channel"),
        a: Channel::try_new(a).expect("channel"),
    }
}

struct SeriesSpec<'a> {
    values: &'a [f64],
    mark: PlotMark,
    stroke_paint: Option<&'a thing_contract::FillPaint>,
    fill_paint: Option<&'a thing_contract::FillPaint>,
    stroke_width: Option<&'a thing_contract::ValFiniteF64>,
    is_primary: bool,
}

impl Painter<'_, '_> {
    pub(super) fn plot(&mut self, n: &thing_contract::PlotNode, rect: Rect) {
        let tree = self.tree;
        let primary_values = match tree.value(&n.common.id, Field::Series) {
            Some(Bound::Series(values)) => values,
            Some(Bound::Error(_)) => {
                self.placeholder(&n.common.id, rect);
                return;
            }
            _ => return,
        };
        let mut extra: Vec<(&[f64], &PlotSeries)> = Vec::new();
        if let Some(extra_list) = &n.extra_series {
            for es in extra_list {
                match tree.reactive(&n.common.id, Want::Series, &es.series) {
                    Some(Bound::Series(vals)) => extra.push((vals.as_slice(), es)),
                    Some(Bound::Error(_)) => self.style_invalid(&n.common.id, "extra_series"),
                    _ => {}
                }
            }
        }
        self.plot_all(n, primary_values, &extra, rect);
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

    fn resolve_plot_stroke_width(
        &mut self,
        id: &str,
        sw: Option<&thing_contract::ValFiniteF64>,
    ) -> Option<f32> {
        let Some(sw_val) = sw else {
            return Some(2.0);
        };
        match self.tree.resolve_f64(id, sw_val) {
            ResolvedVal::Missing => Some(2.0),
            ResolvedVal::Value(v) => {
                if v == 0.0 {
                    return None;
                }
                let f = v as f32;
                if v.is_finite() && f.is_finite() && f > 0.0 {
                    Some(f)
                } else {
                    self.style_invalid(id, "stroke_width");
                    None
                }
            }
        }
    }

    fn plot_all(
        &mut self,
        n: &PlotNode,
        primary_values: &[f64],
        extra: &[(&[f64], &PlotSeries)],
        rect: Rect,
    ) {
        if (primary_values.is_empty() && extra.iter().all(|(v, _)| v.is_empty()))
            || !(rect.w > 0.0 && rect.h > 0.0)
        {
            return;
        }
        let id = &n.common.id;

        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        let mut max_len = primary_values.len();
        for v in primary_values.iter().copied().filter(|v| v.is_finite()) {
            low = low.min(v);
            high = high.max(v);
        }
        for (vals, _) in extra {
            max_len = max_len.max(vals.len());
            for v in vals.iter().copied().filter(|v| v.is_finite()) {
                low = low.min(v);
                high = high.max(v);
            }
        }
        let data_y = if low <= high { (low, high) } else { (0.0, 0.0) };

        let mut invalid = Vec::new();
        let x = domain(
            (n.x_min.map(|v| v.get()), n.x_max.map(|v| v.get())),
            (0.0, max_len.saturating_sub(1) as f64),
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
                node: Some(id.clone()),
                detail: name.to_string(),
            });
        }

        let glow_shadow = n.glow.as_ref().and_then(|s| self.lower_shadow(id, s));
        let peak_enabled = n.peak_marker == Some(true);
        let plot_rect = if peak_enabled || glow_shadow.is_some() {
            let pad_x = if peak_enabled { (5.0_f32).min(rect.w * 0.15) } else { 0.0 };
            let blur = glow_shadow.map_or(0.0, |s| s.blur_px);
            let pad_y = (if peak_enabled { 5.0_f32 } else { 2.0_f32 })
                .max(blur * 0.5)
                .min(rect.h * 0.2);
            Rect {
                x: rect.x + pad_x,
                y: rect.y + pad_y,
                w: (rect.w - 2.0 * pad_x).max(1.0),
                h: (rect.h - 2.0 * pad_y).max(1.0),
            }
        } else {
            rect
        };

        let frame = Frame { rect: plot_rect, x, y };
        let base = frame.value(0.0f64.clamp(y.0, y.1));
        if !(base as f32).is_finite() {
            self.dropped(n);
            return;
        }
        let base_y = base as f32;

        enum BuiltOp {
            Bar {
                rect: Rect,
                fill: FillPaint,
            },
            AreaPolygon {
                pts: Vec<(f32, f32)>,
                fill: FillPaint,
            },
            CrestPolyline {
                pts: Vec<(f32, f32)>,
                width: f32,
                paint: FillPaint,
                shadow: Option<DropShadow>,
            },
        }

        let mut specs: Vec<SeriesSpec<'_>> = Vec::with_capacity(1 + extra.len());
        specs.push(SeriesSpec {
            values: primary_values,
            mark: n.mark,
            stroke_paint: n.stroke_paint.as_ref(),
            fill_paint: n.fill_paint.as_ref(),
            stroke_width: n.stroke_width.as_ref(),
            is_primary: true,
        });
        for (vals, es) in extra {
            specs.push(SeriesSpec {
                values: vals,
                mark: es.mark,
                stroke_paint: es.stroke_paint.as_ref(),
                fill_paint: es.fill_paint.as_ref(),
                stroke_width: es.stroke_width.as_ref(),
                is_primary: false,
            });
        }

        let mut built_ops: Vec<BuiltOp> = Vec::new();
        let mut dropped = false;
        let mut peak: Option<(f32, f32, f64)> = None;
        let mut primary_crest_color: Option<Rgba> = None;

        for spec in specs {
            if spec.values.is_empty() {
                continue;
            }
            match spec.mark {
                PlotMark::Bar => {
                    let slot = plot_rect.w / spec.values.len() as f32;
                    let fill_src = spec.fill_paint.or(spec.stroke_paint);
                    for (i, v) in spec.values.iter().enumerate() {
                        let top = frame.value(*v);
                        let (y0, y1) = (top.min(base) as f32, top.max(base) as f32);
                        let bar = Rect {
                            x: plot_rect.x + slot * i as f32,
                            y: y0,
                            w: slot,
                            h: y1 - y0,
                        };
                        if v.is_finite()
                            && [bar.x, bar.y, bar.w, bar.h].iter().all(|c| c.is_finite())
                        {
                            let fill = match fill_src {
                                Some(fp) => self.lower_fill_in(id, fp, bar),
                                None => Some(FillPaint::Solid(self.named(id, "thing.plot.mark"))),
                            };
                            if let Some(fill) = fill {
                                built_ops.push(BuiltOp::Bar { rect: bar, fill });
                            }
                            if spec.is_primary
                                && let Some((px, py)) = frame.at(i, *v)
                                && peak.is_none_or(|(_, _, pv)| *v >= pv)
                            {
                                peak = Some((px, py, *v));
                            }
                        } else {
                            dropped = true;
                        }
                    }
                }
                PlotMark::Line | PlotMark::Area => {
                    let mut runs: Vec<Vec<(f32, f32)>> = Vec::new();
                    let mut run: Vec<(f32, f32)> = Vec::new();
                    for (i, v) in spec.values.iter().enumerate() {
                        match v.is_finite().then(|| frame.at(i, *v)).flatten() {
                            Some(point) => {
                                if spec.is_primary && peak.is_none_or(|(_, _, pv)| *v >= pv) {
                                    peak = Some((point.0, point.1, *v));
                                }
                                run.push(point);
                            }
                            None => {
                                dropped = true;
                                if run.len() >= 2 {
                                    runs.push(std::mem::take(&mut run));
                                }
                                run.clear();
                            }
                        }
                    }
                    if run.len() >= 2 {
                        runs.push(run);
                    }
                    if runs.is_empty() {
                        continue;
                    }

                    let area_fill = if spec.mark == PlotMark::Area {
                        match spec.fill_paint.or(spec.stroke_paint) {
                            Some(fp) => self.lower_fill_in(id, fp, plot_rect),
                            None => Some(FillPaint::Solid(self.named(id, "thing.plot.mark"))),
                        }
                    } else {
                        None
                    };

                    let crest_width = self.resolve_plot_stroke_width(id, spec.stroke_width);
                    let crest_paint = if crest_width.is_some() {
                        match spec.stroke_paint {
                            Some(sp) => self.lower_fill_in(id, sp, plot_rect),
                            None => Some(FillPaint::Solid(self.named(id, "thing.plot.mark"))),
                        }
                    } else {
                        None
                    };

                    if spec.is_primary
                        && let Some(FillPaint::Solid(c)) = crest_paint
                    {
                        primary_crest_color = Some(c);
                    }

                    for pts in runs {
                        if let Some(fill) = area_fill {
                            built_ops.push(BuiltOp::AreaPolygon { pts: pts.clone(), fill });
                        }
                        if let (Some(width), Some(paint)) = (crest_width, crest_paint) {
                            built_ops.push(BuiltOp::CrestPolyline {
                                pts,
                                width,
                                paint,
                                shadow: if spec.is_primary { glow_shadow } else { None },
                            });
                        }
                    }
                }
            }
        }

        if dropped {
            self.dropped(n);
        }

        let guide_rgba = n.guide_color.as_ref().map(|gc| self.color(id, gc));
        let has_peak = peak_enabled && peak.is_some();
        if built_ops.is_empty() && guide_rgba.is_none() && !has_peak {
            return;
        }

        self.out.ir.push_op(RenderOp::ClipPush { rect, radii: CornerRadii::ZERO });

        if let Some(guide) = guide_rgba {
            let guide_base_y = (plot_rect.y + plot_rect.h - 1.0).max(plot_rect.y);
            let guide_mid_y = plot_rect.y + plot_rect.h * 0.5;
            for gy in [guide_base_y, guide_mid_y] {
                self.out.ir.push_op(RenderOp::FillRect {
                    rect: Rect { x: plot_rect.x, y: gy, w: plot_rect.w, h: 1.0 },
                    radii: CornerRadii::ZERO,
                    fill: FillPaint::Solid(guide),
                    shadow: None,
                });
            }
        }

        let mut shared_glow_idx: Option<IrIndex<DropShadow>> = None;
        for op in built_ops {
            match op {
                BuiltOp::Bar { rect: bar, fill } => {
                    self.out.ir.push_op(RenderOp::FillRect {
                        rect: bar,
                        radii: CornerRadii::ZERO,
                        fill,
                        shadow: None,
                    });
                }
                BuiltOp::AreaPolygon { pts, fill } => {
                    let mut path_ops = Vec::with_capacity(pts.len() + 3);
                    path_ops.push(PathOp::MoveTo { x: pts[0].0, y: pts[0].1 });
                    for &(x, y) in &pts[1..] {
                        path_ops.push(PathOp::LineTo { x, y });
                    }
                    path_ops.push(PathOp::LineTo { x: pts[pts.len() - 1].0, y: base_y });
                    path_ops.push(PathOp::LineTo { x: pts[0].0, y: base_y });
                    path_ops.push(PathOp::Close);
                    let ops = self.out.ir.push_path_ops(&path_ops);
                    self.out.ir.push_op(RenderOp::Path {
                        origin: (0.0, 0.0),
                        ops,
                        cache_key: None,
                        fill: Some(fill),
                        stroke: None,
                        stroke_paint: None,
                        shadow: None,
                    });
                }
                BuiltOp::CrestPolyline { pts, width, paint, shadow } => {
                    let mut path_ops = Vec::with_capacity(pts.len());
                    path_ops.push(PathOp::MoveTo { x: pts[0].0, y: pts[0].1 });
                    for &(x, y) in &pts[1..] {
                        path_ops.push(PathOp::LineTo { x, y });
                    }
                    let ops = self.out.ir.push_path_ops(&path_ops);
                    let shadow_idx = shadow.map(|s| {
                        *shared_glow_idx.get_or_insert_with(|| self.out.ir.push_shadow(s))
                    });
                    self.out.ir.push_op(RenderOp::Path {
                        origin: (0.0, 0.0),
                        ops,
                        cache_key: None,
                        fill: None,
                        stroke: Some(StrokeStyle {
                            width,
                            cap: StrokeCap::Round,
                            join: StrokeJoin::Round,
                            miter_limit: 4.0,
                        }),
                        stroke_paint: Some(paint),
                        shadow: shadow_idx,
                    });
                }
            }
        }

        if let Some((px, py, _)) = peak
            && peak_enabled
        {
            let halo_color = match primary_crest_color {
                Some(c) => Rgba { a: Channel::try_new(70).expect("70"), ..c },
                None => rgba_u8(125, 211, 252, 70),
            };
            let dot_color = rgba_u8(244, 248, 255, 255);
            for (r, color) in [(5.0_f32, halo_color), (2.5_f32, dot_color)] {
                let ops = self.out.ir.push_path_ops(&[PathOp::Circle {
                    cx: px,
                    cy: py,
                    r,
                    stroke_width: None,
                }]);
                self.out.ir.push_op(RenderOp::Path {
                    origin: (0.0, 0.0),
                    ops,
                    cache_key: None,
                    fill: Some(FillPaint::Solid(color)),
                    stroke: None,
                    stroke_paint: None,
                    shadow: None,
                });
            }
        }

        self.out.ir.push_op(RenderOp::ClipPop);
    }
}
