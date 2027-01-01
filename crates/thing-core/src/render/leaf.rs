//! The leaves: control chrome, an Image's fit and the missing-asset placeholder. Core alone turns
//! fit and control state into geometry; no caret, selection or focus ring (those need edit and
//! focus state).

use std::borrow::Cow;

use thing_contract::{
    ButtonNode, Channel, ImageFit, ImageNode, InputKind, Rgba, SelectNode, SliderNode,
    TextInputNode, TextNode, ToggleNode,
};

use super::{MergedOverride, Painter};
use super::ir::{CornerRadii, DropShadow, FillPaint, IrIndex, IrSpan, PathOp, RenderOp, TextRunRef};
use crate::bind::{Bound, BoundTree, Field};
use crate::diagnostic::{Code, Diagnostic};
use crate::input::drafts::current;
use crate::input::{caret, edit};
use crate::layout::{
    FontAxis, FontFeature, LaidControl, Measure, Rect, Run, TextLine, TextRequest, TextSpanInput,
    merge_axes_slice,
};

pub(crate) struct PreparedText<'a> {
    pub(crate) node: &'a str,
    pub(crate) content: &'a str,
    pub(crate) style_token: &'a str,
    pub(crate) wrap: bool,
    pub(crate) max_lines: Option<u32>,
    pub(crate) ellipsis: bool,
    pub(crate) axes: &'a [FontAxis],
    pub(crate) features: &'a [FontFeature],
    pub(crate) spans: Vec<TextSpanInput<'a>>,
    pub(crate) full_text: String,
}

impl<'a> PreparedText<'a> {
    pub(crate) fn request(&'a self, geometry: bool) -> TextRequest<'a> {
        TextRequest {
            node: self.node,
            text: self.content,
            style_token: self.style_token,
            wrap: self.wrap,
            max_lines: self.max_lines,
            ellipsis: self.ellipsis,
            geometry,
            axes: self.axes,
            features: self.features,
            spans: &self.spans,
        }
    }
}

/// Single shared `TextRequest` + `full_text` builder for `Node::Text`, used identically by
/// `Painter::paint` and `Input` (`DownHit::TextSelect` / `Press::StaticTextSelect` / copy) so
/// hit-testing geometry and selection highlight rects cannot drift.
pub(crate) fn build_text_request<'a>(
    tree: &'a BoundTree,
    n: &'a TextNode,
) -> (PreparedText<'a>, bool) {
    let id = &n.common.id;
    let max_lines = n.max_lines.map(|lines| lines.get().max(0) as u32);
    let ellipsis = n.ellipsis.unwrap_or(false);
    let overrides = tree.text_overrides(id);
    let axes = overrides.map_or(&[][..], |o| o.axes.as_slice());
    let features = overrides.map_or(&[][..], |o| o.features.as_slice());
    if let Some(spans) = n.spans.as_ref().filter(|s| !s.is_empty()) {
        let mut span_inputs = Vec::with_capacity(spans.len());
        let mut full_text = String::new();
        for (idx, sp) in spans.iter().enumerate() {
            let val = tree.value(id, Field::SpanText(idx));
            let text = crate::bind::span_text(val);
            full_text.push_str(text);
            span_inputs.push(TextSpanInput {
                text,
                style_token: sp.style_token.as_deref().unwrap_or(&n.style_token),
                bold: sp.bold,
                italic: sp.italic,
            });
        }
        (
            PreparedText {
                node: id,
                content: "",
                style_token: &n.style_token,
                wrap: n.wrap,
                max_lines,
                ellipsis,
                axes,
                features,
                spans: span_inputs,
                full_text,
            },
            false,
        )
    } else {
        let (content, full_text, has_error) = match tree.value(id, Field::Content) {
            Some(Bound::Text(s)) => (s.as_str(), s.clone(), false),
            Some(Bound::Error(_)) => ("", String::new(), true),
            _ => ("", String::new(), false),
        };
        (
            PreparedText {
                node: id,
                content,
                style_token: &n.style_token,
                wrap: n.wrap,
                max_lines,
                ellipsis,
                axes,
                features,
                spans: Vec::new(),
                full_text,
            },
            has_error,
        )
    }
}

pub(super) struct ResolvedTextSpan<'a> {
    pub style_token: &'a str,
    pub color: Rgba,
    pub underline: bool,
    pub size: f32,
}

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

impl<'a> Painter<'a, '_> {
    /// What the site shows: its draft over its bound value, the one read every control makes.
    fn shown(&self, id: &str, field: Field) -> Option<Cow<'a, Bound>> {
        current(self.tree, self.input.session.drafts, id, field)
    }

    fn flag(&self, id: &str, field: Field) -> Option<bool> {
        match self.shown(id, field).as_deref() {
            Some(Bound::Bool(b)) => Some(*b),
            _ => None,
        }
    }

    fn shown_text(&self, id: &str, field: Field) -> Option<String> {
        match self.shown(id, field).as_deref() {
            Some(Bound::Text(t)) => Some(t.clone()),
            _ => None,
        }
    }

    fn push_run(&mut self, run: Run, primary_axes: IrSpan<FontAxis>, palette: Option<u32>) -> TextRunRef {
        match run {
            Run::Glyphs { font, size, axes, glyphs, synth, .. } => {
                let glyphs = self.out.ir.push_glyphs(&glyphs);
                let axes = match axes {
                    Some(v) => {
                        if v.is_empty() {
                            IrSpan::EMPTY
                        } else {
                            self.out.ir.push_axes(&v)
                        }
                    }
                    None => primary_axes,
                };
                TextRunRef::Glyphs { font, size, glyphs, axes, palette, synth }
            }
        }
    }

    fn fill(&mut self, id: &str, rect: Rect, token: &str) {
        let color = self.named(id, token);
        self.out.ir.push_op(RenderOp::FillRect {
            rect,
            radii: CornerRadii::ZERO,
            fill: FillPaint::Solid(color),
            shadow: None,
        });
    }

    fn push_underline_for_line(
        &mut self,
        line: &TextLine,
        fallback_size: f32,
        origin: (f32, f32),
        color: Rgba,
        spans: &[ResolvedTextSpan<'_>],
        base_underline: bool,
    ) {
        if line.height <= 0.0 || !line.height.is_finite() {
            return;
        }
        let mut size = fallback_size;
        let mut baseline = None::<f32>;
        let mut glyph_min_x = f32::INFINITY;
        let mut glyph_max_x = f32::NEG_INFINITY;
        for run in &line.runs {
            let Run::Glyphs { size: run_size, glyphs, .. } = run;
            if *run_size > 0.0 && run_size.is_finite() {
                size = *run_size;
            }
            for g in glyphs {
                if baseline.is_none() && g.y.is_finite() && g.y > 0.0 {
                    baseline = Some(g.y);
                }
                if g.x.is_finite() {
                    glyph_min_x = glyph_min_x.min(g.x);
                    glyph_max_x = glyph_max_x.max(g.x + size * 0.5);
                }
            }
        }
        let baseline = baseline.unwrap_or(size * 0.8).clamp(0.0, line.height);

        let emit_bar = |ir: &mut super::ir::RenderIr, x_min: f32, x_max: f32, seg_color: Rgba, seg_size: f32| {
            let style_size = if seg_size > 0.0 && seg_size.is_finite() { seg_size } else { size };
            let thickness = (style_size / 16.0).clamp(1.0, 3.0).min(line.height);
            let raw_y = baseline + (style_size * 0.12).max(1.0);
            let max_y = (line.height - thickness).max(0.0);
            let rel_y = raw_y.clamp(0.0, max_y);
            ir.push_op(RenderOp::FillRect {
                rect: Rect { x: origin.0 + x_min, y: origin.1 + rel_y, w: x_max - x_min, h: thickness },
                radii: CornerRadii::ZERO,
                fill: FillPaint::Solid(seg_color),
                shadow: None,
            });
        };

        if !spans.is_empty() && !line.spans.is_empty() {
            let mut segs: Vec<(f32, f32, Rgba, f32)> = Vec::new();
            for s in &line.spans {
                if !(s.x_min.is_finite() && s.x_max.is_finite() && s.x_max > s.x_min) {
                    continue;
                }
                let sp = s.span_index.and_then(|i| spans.get(i as usize));
                let is_ul = sp.map_or(base_underline, |item| item.underline);
                if !is_ul {
                    continue;
                }
                let seg_color = sp.map_or(color, |item| item.color);
                let seg_size = sp.map_or(fallback_size, |item| item.size);
                segs.push((s.x_min, s.x_max, seg_color, seg_size));
            }
            segs.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
            let mut cur: Option<(f32, f32, Rgba, f32)> = None;
            for seg in segs {
                if let Some(ref mut prev) = cur
                    && seg.0 <= prev.1 + 1e-3
                    && seg.2 == prev.2
                {
                    prev.1 = prev.1.max(seg.1);
                    prev.3 = prev.3.max(seg.3);
                } else {
                    if let Some((x0, x1, c, sz)) = cur.replace(seg) {
                        emit_bar(&mut self.out.ir, x0, x1, c, sz);
                    }
                }
            }
            if let Some((x0, x1, c, sz)) = cur {
                emit_bar(&mut self.out.ir, x0, x1, c, sz);
            }
            return;
        }

        if !base_underline {
            return;
        }
        let mut span_min_x = f32::INFINITY;
        let mut span_max_x = f32::NEG_INFINITY;
        for s in &line.spans {
            if s.x_min.is_finite() && s.x_max.is_finite() && s.x_max > s.x_min {
                span_min_x = span_min_x.min(s.x_min);
                span_max_x = span_max_x.max(s.x_max);
            }
        }
        let (x_min, x_max) = if span_max_x > span_min_x {
            (span_min_x, span_max_x)
        } else if glyph_max_x > glyph_min_x {
            (glyph_min_x, glyph_max_x)
        } else {
            return;
        };
        emit_bar(&mut self.out.ir, x_min, x_max, color, fallback_size);
    }

    /// The lines of `content` the engine breaks at `at.w`, those that end within `room` of the top.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_text(
        &mut self,
        id: &String,
        content: &str,
        token: &str,
        wrap: bool,
        max_lines: Option<u32>,
        ellipsis: bool,
        at: Rect,
        room: f32,
        text: &mut dyn Measure,
        node_axes: &[FontAxis],
        node_features: &[FontFeature],
        node_palette: Option<u32>,
        had_invalid: bool,
        override_color: Option<Rgba>,
    ) {
        let prepared = PreparedText {
            node: id,
            content,
            style_token: token,
            wrap,
            max_lines,
            ellipsis,
            axes: node_axes,
            features: node_features,
            spans: Vec::new(),
            full_text: String::new(),
        };
        self.draw_prepared_text(
            id,
            &prepared,
            &[],
            at,
            room,
            text,
            node_palette,
            had_invalid,
            override_color,
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_prepared_text(
        &mut self,
        id: &String,
        prepared: &PreparedText<'_>,
        spans: &[ResolvedTextSpan<'_>],
        at: Rect,
        room: f32,
        text: &mut dyn Measure,
        node_palette: Option<u32>,
        had_invalid: bool,
        override_color: Option<Rgba>,
        sel_range: Option<(usize, usize)>,
    ) {
        if had_invalid {
            self.style_invalid(id, "text");
        }
        let token = prepared.style_token;
        let (base_color, style_size, style_axes, style_palette, shadow_opt, underline) =
            match self.input.theme.text.get(token) {
                Some(style) => (style.color, style.size, style.axes.clone(), style.palette, style.shadow, style.underline),
                None => (self.fault(id, token), 16.0, Vec::new(), None, None, false),
            };
        let color = override_color.unwrap_or(base_color);
        let axes_vec = merge_axes_slice(&style_axes, prepared.axes);
        let palette = node_palette.or(style_palette);
        let any_underline = underline || spans.iter().any(|s| s.underline);
        let has_sel = sel_range.is_some_and(|(lo, hi)| lo < hi);
        let request = prepared.request(any_underline || has_sel);
        let lines: Vec<TextLine> = text
            .text(&request, at.w)
            .lines
            .into_iter()
            .filter(|line| line.y + line.height <= room)
            .collect();

        if let Some((lo, hi)) = sel_range
            && lo < hi
        {
            let mut rects_to_emit = Vec::new();
            for line in &lines {
                let s0 = line.source.0 as usize;
                let s1 = line.source.1 as usize;
                let line_lo = lo.max(s0);
                let line_hi = hi.min(s1);
                if line_lo < line_hi {
                    for r in caret::selection_rects(std::slice::from_ref(line), line_lo, line_hi) {
                        let raw_x0 = at.x + r.x;
                        let raw_x1 = raw_x0 + r.w;
                        let (x0, x1) = if at.w > 0.0 {
                            (raw_x0.max(at.x), raw_x1.min(at.x + at.w))
                        } else {
                            (raw_x0, raw_x1)
                        };
                        let w = x1 - x0;
                        let y = at.y + r.y;
                        if w > 0.0
                            && r.h > 0.0
                            && x0.is_finite()
                            && w.is_finite()
                            && y.is_finite()
                            && r.h.is_finite()
                        {
                            rects_to_emit.push(Rect { x: x0, y, w, h: r.h });
                        }
                    }
                }
            }
            if !rects_to_emit.is_empty() {
                let sel_color = self.named(id, "thing.selection");
                for rect in rects_to_emit {
                    self.out.ir.push_op(RenderOp::FillRect {
                        rect,
                        radii: CornerRadii::ZERO,
                        fill: FillPaint::Solid(sel_color),
                        shadow: None,
                    });
                }
            }
        }

        let mut axes_span: Option<IrSpan<FontAxis>> = None;
        let mut span_axes_cache: Vec<Option<IrSpan<FontAxis>>> = vec![None; spans.len()];
        let mut shadow_idx: Option<Option<IrIndex<DropShadow>>> = None;
        for line in lines {
            let shadow = *shadow_idx.get_or_insert_with(|| shadow_opt.map(|s| self.out.ir.push_shadow(s)));
            let origin = (at.x, at.y + line.y);
            let underline_line = any_underline.then(|| TextLine {
                y: line.y,
                height: line.height,
                runs: line.runs.clone(),
                source: line.source,
                stops: Vec::new(),
                spans: line.spans,
            });
            for run in line.runs {
                let run_span_idx = match &run {
                    Run::Glyphs { span_index, .. } => *span_index,
                };
                let span_entry = run_span_idx.and_then(|i| spans.get(i as usize).map(|s| (i as usize, s)));
                let run_color = span_entry.map_or(color, |(_, s)| s.color);
                let sp_style = span_entry.and_then(|(_, s)| self.input.theme.text.get(s.style_token));
                let run_palette = match (span_entry, sp_style) {
                    (Some(_), Some(st)) => node_palette.or(st.palette),
                    _ => palette,
                };
                let primary_axes = if matches!(&run, Run::Glyphs { axes: None, .. }) {
                    match (span_entry, sp_style) {
                        (Some((idx, s)), Some(st)) if s.style_token != token => {
                            let cached = &mut span_axes_cache[idx];
                            match *cached {
                                Some(span_ir) => span_ir,
                                None => {
                                    let merged = merge_axes_slice(&st.axes, prepared.axes);
                                    let pushed = self.out.ir.push_axes(&merged);
                                    *cached = Some(pushed);
                                    pushed
                                }
                            }
                        }
                        _ => *axes_span.get_or_insert_with(|| self.out.ir.push_axes(&axes_vec)),
                    }
                } else {
                    IrSpan::EMPTY
                };
                let run_ref = self.push_run(run, primary_axes, run_palette);
                self.out.ir.push_op(RenderOp::Text { origin, run: run_ref, color: run_color, shadow });
            }
            if let Some(ref ul) = underline_line {
                self.push_underline_for_line(ul, style_size, origin, color, spans, underline);
            }
        }
    }

    /// What stands where a leaf's content could not be drawn: a fill and an error stroke.
    pub(super) fn placeholder(&mut self, id: &str, rect: Rect) {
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

    fn paint_control_chrome(
        &mut self,
        id: &str,
        rect: Rect,
        default_radii: CornerRadii,
        default_fill: Option<FillPaint>,
        default_border: Option<(FillPaint, f32)>,
        class_base: Option<&'a thing_contract::StyleOverride>,
        merged: &MergedOverride<'a>,
    ) {
        let radii = if let Some(r) = merged.radii {
            self.lower_static_radii(id, r)
        } else if let Some(r) = class_base.and_then(|cb| cb.radii.as_ref()) {
            self.lower_static_radii(id, r)
        } else {
            default_radii
        };
        let bg = if let Some(f) = merged.background {
            self.lower_static_fill_in(id, f, rect)
        } else if let Some(f) = class_base.and_then(|cb| cb.background.as_ref()) {
            self.lower_static_fill_in(id, f, rect)
        } else {
            default_fill
        };
        let border = if let Some(sb) = merged.border {
            self.lower_static_border(sb)
                .and_then(|(f, w)| self.lower_static_fill_in(id, f, rect).map(|lf| (lf, w)))
        } else if let Some(sb) = class_base.and_then(|cb| cb.border.as_ref()) {
            self.lower_static_border(sb)
                .and_then(|(f, w)| self.lower_static_fill_in(id, f, rect).map(|lf| (lf, w)))
        } else {
            default_border
        };
        let shadow_src = merged
            .shadow
            .or_else(|| class_base.and_then(|cb| cb.shadow.as_ref()));
        let shadow_idx = if bg.is_some() || border.is_some() {
            shadow_src
                .and_then(|ss| self.lower_static_shadow(id, ss))
                .map(|s| self.out.ir.push_shadow(s))
        } else {
            None
        };
        if let Some(fill) = bg {
            self.out.ir.push_op(RenderOp::FillRect {
                rect,
                radii,
                fill,
                shadow: shadow_idx,
            });
        }
        if let Some((fill, width)) = border {
            self.out.ir.push_op(RenderOp::StrokeRect {
                rect,
                radii,
                width,
                fill,
                shadow: if bg.is_none() { shadow_idx } else { None },
            });
        }
    }

    pub(super) fn button(
        &mut self,
        n: &ButtonNode,
        rect: Rect,
        class_base: Option<&'a thing_contract::StyleOverride>,
        merged: &MergedOverride<'a>,
    ) {
        let id = &n.common.id;
        let busy = self.input.session.states.is_some_and(|states| states.get(id).busy);
        let enabled = self.flag(id, Field::Enabled) != Some(false) && !busy;
        let active = self.flag(id, Field::Active) == Some(true);
        let default_radii = CornerRadii::uniform(4.0);
        let (default_fill, default_border) = if enabled && active {
            let accent = self.named(id, "thing.control.accent");
            let fill = self.input.theme.color("thing.control.active").unwrap_or_else(|| {
                let base = self.named(id, "thing.control.fill");
                let w = (22u32 * u32::from(accent.a.get()) + 127) / 255;
                let inv = 100 - w;
                let blend = |f: Channel, a: Channel| {
                    Channel::try_new(((u32::from(f.get()) * inv + u32::from(a.get()) * w + 50) / 100) as u8)
                        .expect("blended channel fits 0..=255")
                };
                thing_contract::Rgba {
                    r: blend(base.r, accent.r),
                    g: blend(base.g, accent.g),
                    b: blend(base.b, accent.b),
                    a: Channel::try_new(base.a.get().max(accent.a.get())).expect("max channel"),
                }
            });
            (Some(FillPaint::Solid(fill)), Some((FillPaint::Solid(accent), 1.5)))
        } else {
            let fill = self.named(id, if enabled { "thing.control.fill" } else { "thing.control.disabled" });
            let border = self.named(id, "thing.control.border");
            (Some(FillPaint::Solid(fill)), Some((FillPaint::Solid(border), 1.0)))
        };
        self.paint_control_chrome(id, rect, default_radii, default_fill, default_border, class_base, merged);
    }

    pub(super) fn toggle(
        &mut self,
        n: &ToggleNode,
        rect: Rect,
        control: LaidControl,
        class_base: Option<&'a thing_contract::StyleOverride>,
        merged: &MergedOverride<'a>,
    ) {
        let id = &n.common.id;
        let busy = self.input.session.states.is_some_and(|states| states.get(id).busy);
        let enabled = self.flag(id, Field::Enabled) != Some(false) && !busy;
        let inner = control.content;
        let border = self.named(id, if enabled { "thing.control.border" } else { "thing.control.disabled" });
        let track_radii = CornerRadii::uniform((rect.h * 0.5).min(rect.w * 0.5).max(0.0));
        self.paint_control_chrome(id, rect, track_radii, None, Some((FillPaint::Solid(border), 1.0)), class_base, merged);
        let side = inner.h.min(inner.w / 2.0).max(0.0);
        let checked = self.flag(id, Field::Checked) == Some(true);
        let x = if checked { inner.x + inner.w - side } else { inner.x };
        let thumb_rect = Rect { x, y: inner.y + (inner.h - side) / 2.0, w: side, h: side };
        let thumb_radii = CornerRadii::uniform((thumb_rect.h * 0.5).min(thumb_rect.w * 0.5).max(0.0));
        let accent = self.named(id, if enabled { "thing.control.accent" } else { "thing.control.disabled" });
        self.out.ir.push_op(RenderOp::FillRect {
            rect: thumb_rect,
            radii: thumb_radii,
            fill: FillPaint::Solid(accent),
            shadow: None,
        });
    }

    pub(super) fn slider(
        &mut self,
        n: &SliderNode,
        rect: Rect,
        class_base: Option<&'a thing_contract::StyleOverride>,
        merged: &MergedOverride<'a>,
    ) {
        let id = &n.common.id;
        let busy = self.input.session.states.is_some_and(|states| states.get(id).busy);
        let enabled = self.flag(id, Field::Enabled) != Some(false) && !busy;
        if merged.background.is_some()
            || merged.border.is_some()
            || merged.shadow.is_some()
            || class_base.is_some_and(|cb| cb.background.is_some() || cb.border.is_some() || cb.shadow.is_some())
        {
            self.paint_control_chrome(id, rect, CornerRadii::ZERO, None, None, class_base, merged);
        }
        let thickness = rect.h / 4.0;
        let track_rect = Rect { x: rect.x, y: rect.y + (rect.h - thickness) / 2.0, w: rect.w, h: thickness };
        let track_radii = CornerRadii::uniform((track_rect.h * 0.5).min(track_rect.w * 0.5).max(0.0));
        let border = self.named(id, if enabled { "thing.control.border" } else { "thing.control.disabled" });
        self.out.ir.push_op(RenderOp::FillRect {
            rect: track_rect,
            radii: track_radii,
            fill: FillPaint::Solid(border),
            shadow: None,
        });
        let min = n.min.get();
        let max = n.max.get();
        let fraction = if min.is_finite() && max.is_finite() && min < max {
            match self.shown(id, Field::Value).as_deref() {
                Some(Bound::Number(v)) if v.is_finite() => ((v - min) / (max - min)).clamp(0.0, 1.0),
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
        let thumb_rect = Rect { x, y: rect.y, w: side, h: side };
        let thumb_radii = CornerRadii::uniform((thumb_rect.h * 0.5).min(thumb_rect.w * 0.5).max(0.0));
        let accent = self.named(id, if enabled { "thing.control.accent" } else { "thing.control.disabled" });
        self.out.ir.push_op(RenderOp::FillRect {
            rect: thumb_rect,
            radii: thumb_radii,
            fill: FillPaint::Solid(accent),
            shadow: None,
        });
    }

    pub(super) fn select(
        &mut self,
        n: &SelectNode,
        rect: Rect,
        control: LaidControl,
        text: &mut dyn Measure,
        class_base: Option<&'a thing_contract::StyleOverride>,
        merged: &MergedOverride<'a>,
        node_text_color: Option<Rgba>,
    ) {
        let id = &n.common.id;
        let busy = self.input.session.states.is_some_and(|states| states.get(id).busy);
        let enabled = self.flag(id, Field::Enabled) != Some(false) && !busy;
        let inner = control.content;
        let border = self.named(id, if enabled { "thing.control.border" } else { "thing.control.disabled" });
        self.paint_control_chrome(id, rect, CornerRadii::ZERO, None, Some((FillPaint::Solid(border), 1.0)), class_base, merged);
        let chevron_w = (inner.h * 0.45).clamp(6.0, 10.0).min(inner.w * 0.25);
        let chevron_gap = if inner.w > chevron_w + 4.0 { 4.0 } else { 0.0 };
        if chevron_w >= 2.0 && inner.h >= 2.0 {
            let cx = inner.x + inner.w - chevron_w * 0.5;
            let cy = inner.y + inner.h * 0.5;
            let hw = chevron_w * 0.35;
            let hh = (chevron_w * 0.22).max(1.5).min(inner.h * 0.35);
            let chevron_color = node_text_color.unwrap_or_else(|| {
                if enabled {
                    self.input.theme.text.get("thing.text").map(|s| s.color).unwrap_or_else(|| self.named(id, "thing.control.text"))
                } else {
                    self.named(id, "thing.control.disabled")
                }
            });
            let ops = self.out.ir.push_path_ops(&[
                PathOp::MoveTo { x: cx - hw, y: cy - hh },
                PathOp::LineTo { x: cx + hw, y: cy - hh },
                PathOp::LineTo { x: cx, y: cy + hh },
                PathOp::Close,
            ]);
            self.out.ir.push_op(RenderOp::Path {
                origin: (0.0, 0.0),
                ops,
                cache_key: None,
                fill: Some(FillPaint::Solid(chevron_color)),
                stroke: None,
                stroke_paint: None,
                shadow: None,
            });
        }
        let Some(value) = self.shown_text(id, Field::Selected) else { return };
        let tree = self.tree;
        let label = match tree.value(id, Field::Options) {
            Some(Bound::Options(options)) => options.iter().find(|o| o.value == value).map_or(value.as_str(), |o| o.label.as_str()),
            _ => value.as_str(),
        };
        let label_rect = Rect {
            x: inner.x,
            y: inner.y,
            w: (inner.w - chevron_w - chevron_gap).max(0.0),
            h: inner.h,
        };
        if label_rect.w > 0.0 {
            let label_color = if enabled {
                node_text_color
            } else {
                Some(node_text_color.unwrap_or_else(|| self.named(id, "thing.control.disabled")))
            };
            self.draw_text(id, label, "thing.text", false, Some(1), true, label_rect, label_rect.h, text, &[], &[], None, false, label_color);
        }
    }

    pub(super) fn text_input(
        &mut self,
        n: &TextInputNode,
        rect: Rect,
        control: LaidControl,
        text: &mut dyn Measure,
        class_base: Option<&'a thing_contract::StyleOverride>,
        merged: &MergedOverride<'a>,
        node_text_color: Option<Rgba>,
    ) {
        let id = &n.common.id;
        let busy = self.input.session.states.is_some_and(|states| states.get(id).busy);
        let enabled = self.flag(id, Field::Enabled) != Some(false) && !busy;
        let inner = control.content;
        let border = self.named(id, if enabled { "thing.control.border" } else { "thing.control.disabled" });
        self.paint_control_chrome(id, rect, CornerRadii::ZERO, None, Some((FillPaint::Solid(border), 1.0)), class_base, merged);
        self.out.ir.push_op(RenderOp::ClipPush { rect: inner, radii: CornerRadii::ZERO });
        let eff_multiline = edit::effective_multiline(n);
        let disp = edit::display_for(self.tree, self.input.session.drafts, id, n.input_kind == InputKind::Password);
        let view = edit::view(self.tree, self.input.session.drafts, id);
        let focused = enabled && self.input.session.focus.is_some_and(|focus| focus.window && focus.node == id);
        if disp.text.is_empty() {
            if let Some(placeholder) = self.shown_text(id, Field::Placeholder) {
                self.draw_text(
                    id,
                    &placeholder,
                    "thing.text.placeholder",
                    eff_multiline,
                    if eff_multiline { None } else { Some(1) },
                    false,
                    inner,
                    inner.h,
                    text,
                    &[],
                    &[],
                    None,
                    false,
                    None,
                );
            }
            if focused {
                let req = edit::request(id, eff_multiline, &disp);
                let layout = text.text(&req, inner.w);
                let caret_w = caret::caret_width(self.input.scale);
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
            let (base_text_color, style_size, axes_vec, palette, shadow_opt, underline) =
                match self.input.theme.text.get("thing.text") {
                    Some(style) => (style.color, style.size, style.axes.clone(), style.palette, style.shadow, style.underline),
                    None => (self.fault(id, "thing.text"), 16.0, Vec::new(), None, None, false),
                };
            let text_color = node_text_color.unwrap_or(base_text_color);
            let req = edit::request(id, eff_multiline, &disp);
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
                    let shadow = *shadow_idx.get_or_insert_with(|| shadow_opt.map(|s| self.out.ir.push_shadow(s)));
                    let origin = (inner.x - view.0, inner.y + line.y - view.1);
                    for run in &line.runs {
                        let primary_axes = if matches!(run, Run::Glyphs { axes: None, .. }) {
                            *axes_span.get_or_insert_with(|| self.out.ir.push_axes(&axes_vec))
                        } else {
                            IrSpan::EMPTY
                        };
                        let run_ref = self.push_run(run.clone(), primary_axes, palette);
                        self.out.ir.push_op(RenderOp::Text {
                            origin,
                            run: run_ref,
                            color: text_color,
                            shadow,
                        });
                    }
                    if underline {
                        self.push_underline_for_line(line, style_size, origin, text_color, &[], true);
                    }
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
                let caret_w = caret::caret_width(self.input.scale);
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
                    self.draw_text(id, &alt, "thing.text", true, Some(1), false, rect, rect.h, text, &[], &[], None, false, None);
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
