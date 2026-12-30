//! The leaves: control chrome, an Image's fit and the missing-asset placeholder. Core alone turns
//! fit and control state into geometry; no caret, selection or focus ring (those need edit and
//! focus state). Pixels and Cells share the lowering; only the inset and the stroke differ.

use std::borrow::Cow;

use thing_contract::{ButtonNode, ImageFit, ImageNode, NodeId, SelectNode, SliderNode, TextInputNode, ToggleNode};

use super::Painter;
use super::ir::{CornerRadii, DropShadow, FillPaint, IrIndex, IrSpan, RenderOp, TextRunRef};
use crate::bind::{Bound, Field};
use crate::diagnostic::{Code, Diagnostic};
use crate::input::drafts::current;
use crate::input::{caret, edit};
use crate::layout::{
    ControlForm, FontAxis, FontFeature, LaidControl, Measure, Metrics, Rect, Run, TextRequest, merge_axes_slice,
};

/// Where an Image lands inside `rect` for an extent of `(w, h)` asset px (1 asset px = 1 logical
/// px), and whether it must be clipped to `rect`.
fn fitted(fit: &ImageFit, rect: Rect, (w, h): (f32, f32)) -> (Rect, bool) {
    let scale = match fit {
        ImageFit::Fill => return (rect, false),
        ImageFit::Contain => (rect.w / w).min(rect.h / h),
        ImageFit::Cover => (rect.w / w).max(rect.h / h),
        ImageFit::Unscaled => 1.0,
    };
    let (dw, dh) = (w * scale, h * scale);
    let dest = Rect { x: rect.x + (rect.w - dw) / 2.0, y: rect.y + (rect.h - dh) / 2.0, w: dw, h: dh };
    (dest, matches!(fit, ImageFit::Cover | ImageFit::Unscaled))
}

impl<'a> Painter<'a> {
    /// What the site shows: its draft over its bound value, the one read every control makes.
    fn shown(&self, id: &NodeId, field: Field) -> Option<Cow<'a, Bound>> {
        current(self.tree, self.input.session.drafts, id, field)
    }

    fn flag(&self, id: &NodeId, field: Field) -> Option<bool> {
        match self.shown(id, field).as_deref() {
            Some(Bound::Bool(b)) => Some(*b),
            _ => None,
        }
    }

    fn shown_text(&self, id: &NodeId, field: Field) -> Option<String> {
        match self.shown(id, field).as_deref() {
            Some(Bound::Text(t)) => Some(t.clone()),
            _ => None,
        }
    }

    fn push_run(&mut self, run: Run, axes: IrSpan<FontAxis>, palette: Option<u32>) -> TextRunRef {
        match run {
            Run::Glyphs { font, size, glyphs } => {
                let glyphs = self.out.ir.push_glyphs(&glyphs);
                TextRunRef::Glyphs { font, size, glyphs, axes, palette }
            }
            Run::Cells { text, style } => {
                let text = self.out.ir.push_cell_text(text);
                TextRunRef::Cells { text, style }
            }
        }
    }

    fn stroke_with_radii(&mut self, id: &NodeId, rect: Rect, radii: CornerRadii) {
        let color = self.named(id, "thing.control.border");
        self.out.ir.push_op(RenderOp::StrokeRect {
            rect,
            radii,
            width: 1.0,
            fill: FillPaint::Solid(color),
            shadow: None,
        });
    }

    fn stroke(&mut self, id: &NodeId, rect: Rect) {
        self.stroke_with_radii(id, rect, CornerRadii::ZERO);
    }

    fn fill_with_radii(&mut self, id: &NodeId, rect: Rect, token: &str, radii: CornerRadii) {
        let color = self.named(id, token);
        self.out.ir.push_op(RenderOp::FillRect {
            rect,
            radii,
            fill: FillPaint::Solid(color),
            shadow: None,
        });
    }

    fn fill(&mut self, id: &NodeId, rect: Rect, token: &str) {
        self.fill_with_radii(id, rect, token, CornerRadii::ZERO);
    }

    /// The lines of `content` the engine breaks at `at.w`, those that end within `room` of the top.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_text(
        &mut self,
        id: &NodeId,
        content: &str,
        token: &str,
        wrap: bool,
        max_lines: Option<u32>,
        at: Rect,
        room: f32,
        text: &mut dyn Measure,
        node_axes: &[FontAxis],
        node_features: &[FontFeature],
        node_palette: Option<u32>,
        had_invalid: bool,
    ) {
        if had_invalid {
            self.style_invalid(id, "text");
        }
        let (color, style_axes, style_palette, shadow_opt) = match self.input.theme.text.get(token) {
            Some(style) => (style.color, style.axes.clone(), style.palette, style.shadow),
            None => (self.fault(id, token), Vec::new(), None, None),
        };
        let axes_vec = merge_axes_slice(&style_axes, node_axes);
        let palette = node_palette.or(style_palette);
        let request = TextRequest {
            node: id,
            text: content,
            style_token: token,
            wrap,
            max_lines,
            geometry: false,
            axes: node_axes,
            features: node_features,
        };
        let mut axes_span: Option<IrSpan<FontAxis>> = None;
        let mut shadow_idx: Option<Option<IrIndex<DropShadow>>> = None;
        for line in text.text(&request, at.w).lines.into_iter().filter(|line| line.y + line.height <= room) {
            let axes = if matches!(line.run, Run::Glyphs { .. }) {
                *axes_span.get_or_insert_with(|| self.out.ir.push_axes(&axes_vec))
            } else {
                IrSpan::EMPTY
            };
            let shadow = *shadow_idx.get_or_insert_with(|| shadow_opt.map(|s| self.out.ir.push_shadow(s)));
            let run = self.push_run(line.run, axes, palette);
            self.out.ir.push_op(RenderOp::Text { origin: (at.x, at.y + line.y), run, color, shadow });
        }
    }

    /// What stands where a leaf's content could not be drawn: a fill and an error stroke.
    pub(super) fn placeholder(&mut self, id: &NodeId, rect: Rect) {
        self.fill(id, rect, "thing.placeholder");
        let color = self.named(id, "thing.error");
        self.out.ir.push_op(RenderOp::StrokeRect {
            rect,
            radii: CornerRadii::ZERO,
            width: 1.0,
            fill: FillPaint::Solid(color),
            shadow: None,
        });
    }

    /// A control's chrome as layout chose its form: `Bordered` is the box stroke; `Compact` is the
    /// one-row affordance on the first row, whose stroke is the brackets of a one-row stroke.
    fn chrome(&mut self, id: &NodeId, rect: Rect, form: ControlForm) {
        match form {
            ControlForm::Bordered => self.stroke(id, rect),
            ControlForm::Compact => self.stroke(id, Rect { h: rect.h.min(1.0), ..rect }),
        }
    }

    pub(super) fn button(&mut self, n: &ButtonNode, rect: Rect, control: LaidControl) {
        let id = &n.common.id;
        let busy = self.input.session.states.is_some_and(|states| states.get(id).busy);
        let enabled = self.flag(id, Field::Enabled) != Some(false) && !busy;
        let active = self.flag(id, Field::Active) == Some(true);
        let radii = if self.input.metrics == Metrics::Pixels { CornerRadii::uniform(4.0) } else { CornerRadii::ZERO };
        let border_rect = match control.form {
            ControlForm::Bordered => rect,
            ControlForm::Compact => Rect { h: rect.h.min(1.0), ..rect },
        };
        if enabled && active {
            let accent = self.named(id, "thing.control.accent");
            let fill = self.input.theme.color("thing.control.active").unwrap_or_else(|| {
                let base = self.named(id, "thing.control.fill");
                let w = (22u32 * u32::from(accent.a) + 127) / 255;
                let inv = 100 - w;
                let blend = |f: u8, a: u8| ((u32::from(f) * inv + u32::from(a) * w + 50) / 100) as u8;
                thing_contract::Rgba {
                    r: blend(base.r, accent.r),
                    g: blend(base.g, accent.g),
                    b: blend(base.b, accent.b),
                    a: base.a.max(accent.a),
                }
            });
            self.out.ir.push_op(RenderOp::FillRect {
                rect,
                radii,
                fill: FillPaint::Solid(fill),
                shadow: None,
            });
            let width = if self.input.metrics == Metrics::Pixels { 1.5 } else { 1.0 };
            self.out.ir.push_op(RenderOp::StrokeRect {
                rect: border_rect,
                radii,
                width,
                fill: FillPaint::Solid(accent),
                shadow: None,
            });
        } else {
            self.fill_with_radii(id, rect, if enabled { "thing.control.fill" } else { "thing.control.disabled" }, radii);
            self.stroke_with_radii(id, border_rect, radii);
        }
    }

    pub(super) fn toggle(&mut self, n: &ToggleNode, rect: Rect, control: LaidControl) {
        let id = &n.common.id;
        let LaidControl { form, content } = control;
        // A compact toggle is its glyph alone, on the one row its form keeps.
        let inner = match form {
            ControlForm::Bordered => content,
            ControlForm::Compact => Rect { h: content.h.min(1.0), ..content },
        };
        if form == ControlForm::Bordered {
            self.chrome(id, rect, form);
        }
        let side = inner.h.min(inner.w / 2.0).max(0.0);
        let checked = self.flag(id, Field::Checked) == Some(true);
        let x = if checked { inner.x + inner.w - side } else { inner.x };
        self.fill(id, Rect { x, y: inner.y + (inner.h - side) / 2.0, w: side, h: side }, "thing.control.accent");
    }

    pub(super) fn slider(&mut self, n: &SliderNode, rect: Rect) {
        let id = &n.common.id;
        let thickness = if self.input.metrics == Metrics::Cells { rect.h } else { rect.h / 4.0 };
        self.fill(id, Rect { x: rect.x, y: rect.y + (rect.h - thickness) / 2.0, w: rect.w, h: thickness }, "thing.control.border");
        let fraction = if n.min.is_finite() && n.max.is_finite() && n.min < n.max {
            match self.shown(id, Field::Value).as_deref() {
                Some(Bound::Number(v)) if v.is_finite() => ((v - n.min) / (n.max - n.min)).clamp(0.0, 1.0),
                _ => 0.0,
            }
        } else {
            self.out.diagnostics.push(Diagnostic {
                code: Code::StyleValueInvalid,
                surface: self.tree.resolved().document().record_key(),
                node: Some(id.clone()),
                detail: "max".to_string(),
            });
            0.0
        };
        let side = rect.h.min(rect.w).max(0.0);
        let x = rect.x + (rect.w - side) * fraction as f32;
        self.fill(id, Rect { x, y: rect.y, w: side, h: side }, "thing.control.accent");
    }

    pub(super) fn select(&mut self, n: &SelectNode, rect: Rect, control: LaidControl, text: &mut dyn Measure) {
        let id = &n.common.id;
        let inner = control.content;
        self.chrome(id, rect, control.form);
        let Some(value) = self.shown_text(id, Field::Selected) else { return };
        let tree = self.tree;
        let label = match tree.value(id, Field::Options) {
            Some(Bound::Options(options)) => options.iter().find(|o| o.value == value).map_or(value.as_str(), |o| o.label.as_str()),
            _ => value.as_str(),
        };
        self.draw_text(id, label, "thing.text", false, Some(1), inner, inner.h, text, &[], &[], None, false);
    }

    pub(super) fn text_input(&mut self, n: &TextInputNode, rect: Rect, control: LaidControl, text: &mut dyn Measure) {
        let id = &n.common.id;
        let inner = control.content;
        self.chrome(id, rect, control.form);
        self.out.ir.push_op(RenderOp::ClipPush { rect: inner, radii: CornerRadii::ZERO });
        let disp = edit::display(self.tree, self.input.session.drafts, id);
        let view = edit::view(self.tree, self.input.session.drafts, id);
        let focused = self.input.session.focus.is_some_and(|focus| focus.window && focus.node == id);
        if disp.text.is_empty() {
            if let Some(placeholder) = self.shown_text(id, Field::Placeholder) {
                self.draw_text(
                    id,
                    &placeholder,
                    "thing.text.placeholder",
                    n.multiline,
                    if n.multiline { None } else { Some(1) },
                    inner,
                    inner.h,
                    text,
                    &[],
                    &[],
                    None,
                    false,
                );
            }
            if focused {
                let req = edit::request(id, n.multiline, &disp);
                let layout = text.text(&req, inner.w);
                let caret_w = caret::caret_width(self.input.metrics, self.input.scale);
                if let Some(cbox) = caret::caret_box(&layout.lines, 0, caret_w) {
                    let color = self.named(id, "thing.caret");
                    self.out.ir.push_op(RenderOp::FillRect {
                        rect: Rect { x: inner.x, y: inner.y, w: cbox.w, h: cbox.h },
                        radii: CornerRadii::ZERO,
                        fill: FillPaint::Solid(color),
                        shadow: None,
                    });
                }
            }
        } else {
            let (text_color, axes_vec, palette, shadow_opt) = match self.input.theme.text.get("thing.text") {
                Some(style) => (style.color, style.axes.clone(), style.palette, style.shadow),
                None => (self.fault(id, "thing.text"), Vec::new(), None, None),
            };
            let req = edit::request(id, n.multiline, &disp);
            let layout = text.text(&req, inner.w);
            let place = |r: Rect| Rect { x: inner.x + r.x - view.0, y: inner.y + r.y - view.1, w: r.w, h: r.h };
            let visible_rect = |r: &Rect| r.y + r.h > view.1 && r.y < view.1 + inner.h;
            if let Some((from, to)) = disp.selection {
                let rects = caret::selection_rects(&layout.lines, from, to);
                if !rects.is_empty() {
                    let color = self.named(id, "thing.selection");
                    for r in rects {
                        if visible_rect(&r) {
                            self.out.ir.push_op(RenderOp::FillRect {
                                rect: place(r),
                                radii: CornerRadii::ZERO,
                                fill: FillPaint::Solid(color),
                                shadow: None,
                            });
                        }
                    }
                }
            }
            let mut axes_span: Option<IrSpan<FontAxis>> = None;
            let mut shadow_idx: Option<Option<IrIndex<DropShadow>>> = None;
            for line in layout.lines.iter() {
                if line.y + line.height > view.1 && line.y < view.1 + inner.h {
                    let axes = if matches!(line.run, Run::Glyphs { .. }) {
                        *axes_span.get_or_insert_with(|| self.out.ir.push_axes(&axes_vec))
                    } else {
                        IrSpan::EMPTY
                    };
                    let shadow = *shadow_idx.get_or_insert_with(|| shadow_opt.map(|s| self.out.ir.push_shadow(s)));
                    let run = self.push_run(line.run.clone(), axes, palette);
                    self.out.ir.push_op(RenderOp::Text {
                        origin: (inner.x - view.0, inner.y + line.y - view.1),
                        run,
                        color: text_color,
                        shadow,
                    });
                }
            }
            if let Some((from, to)) = disp.composition {
                let rects = caret::selection_rects(&layout.lines, from, to);
                if !rects.is_empty() {
                    let color = self.named(id, "thing.composition");
                    for r in rects {
                        if visible_rect(&r) {
                            self.out.ir.push_op(RenderOp::FillRect {
                                rect: place(r),
                                radii: CornerRadii::ZERO,
                                fill: FillPaint::Solid(color),
                                shadow: None,
                            });
                        }
                    }
                }
            }
            if focused && disp.selection.is_none() {
                let caret_w = caret::caret_width(self.input.metrics, self.input.scale);
                if let Some(cbox) = caret::caret_box(&layout.lines, disp.caret, caret_w)
                    && visible_rect(&cbox)
                {
                    let color = self.named(id, "thing.caret");
                    self.out.ir.push_op(RenderOp::FillRect {
                        rect: place(cbox),
                        radii: CornerRadii::ZERO,
                        fill: FillPaint::Solid(color),
                        shadow: None,
                    });
                }
            }
        }
        self.out.ir.push_op(RenderOp::ClipPop);
    }

    pub(super) fn image(&mut self, n: &ImageNode, rect: Rect, text: &mut dyn Measure) {
        let id = &n.common.id;
        let alt = self.shown_text(id, Field::Alt).unwrap_or_default();
        let tree = self.tree;
        let entry = match tree.value(id, Field::Asset) {
            Some(Bound::Asset(entry)) if entry.width.get() > 0 && entry.height.get() > 0 => entry,
            _ => {
                self.placeholder(id, rect);
                if !alt.is_empty() && rect.w > 0.0 {
                    self.draw_text(id, &alt, "thing.text", true, Some(1), rect, rect.h, text, &[], &[], None, false);
                }
                return;
            }
        };
        let (dest, clipped) = fitted(&n.fit, rect, (entry.width.get() as f32, entry.height.get() as f32));
        if clipped {
            self.out.ir.push_op(RenderOp::ClipPush { rect, radii: CornerRadii::ZERO });
        }
        let uri = self.out.ir.push_str(&entry.uri);
        let alt = self.out.ir.push_str(&alt);
        self.out.ir.push_op(RenderOp::Image { rect: dest, uri, alt });
        if clipped {
            self.out.ir.push_op(RenderOp::ClipPop);
        }
    }
}
