//! The leaves: control chrome, an Image's fit and the missing-asset placeholder. Core alone turns
//! fit and control state into geometry; no caret, selection or focus ring (those need edit and
//! focus state). Pixels and Cells share the lowering; only the inset and the stroke differ.

use std::borrow::Cow;

use thing_contract::{ButtonNode, ImageFit, ImageNode, NodeId, SelectNode, SliderNode, TextInputNode, ToggleNode};

use super::Painter;
use super::command::RenderCommand;
use crate::bind::{Bound, Field};
use crate::diagnostic::{Code, Diagnostic};
use crate::input::drafts::current;
use crate::layout::{ControlForm, LaidControl, Measure, Metrics, Rect, TextRequest};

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

    fn stroke(&mut self, id: &NodeId, rect: Rect) {
        let color = self.named(id, "thing.control.border");
        self.out.commands.push(RenderCommand::StrokeRect { rect, radius: 0.0, width: 1.0, color });
    }

    fn fill(&mut self, id: &NodeId, rect: Rect, token: &str) {
        let color = self.named(id, token);
        self.out.commands.push(RenderCommand::FillRect { rect, radius: 0.0, color });
    }

    /// The lines of `content` the engine breaks at `at.w`, those that end within `room` of the top.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_text(&mut self, id: &NodeId, content: &str, token: &str, wrap: bool, max_lines: Option<u32>, at: Rect, room: f32, text: &mut dyn Measure) {
        let color = match self.input.theme.text.get(token) {
            Some(style) => style.color.clone(),
            None => self.fault(id, token),
        };
        let request = TextRequest { node: id, text: content, style_token: token, wrap, max_lines, geometry: false };
        for line in text.text(&request, at.w).lines.into_iter().filter(|line| line.y + line.height <= room) {
            self.out.commands.push(RenderCommand::Text { origin: (at.x, at.y + line.y), run: line.run, color: color.clone() });
        }
    }

    /// What stands where a leaf's content could not be drawn: a fill and an error stroke.
    pub(super) fn placeholder(&mut self, id: &NodeId, rect: Rect) {
        self.fill(id, rect, "thing.placeholder");
        let color = self.named(id, "thing.error");
        self.out.commands.push(RenderCommand::StrokeRect { rect, radius: 0.0, width: 1.0, color });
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
        self.fill(id, rect, if enabled { "thing.control.fill" } else { "thing.control.disabled" });
        self.chrome(id, rect, control.form);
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
        self.draw_text(id, label, "thing.text", false, Some(1), inner, inner.h, text);
    }

    pub(super) fn text_input(&mut self, n: &TextInputNode, rect: Rect, control: LaidControl, text: &mut dyn Measure) {
        let id = &n.common.id;
        let inner = control.content;
        self.chrome(id, rect, control.form);
        let initial = crate::input::shown(self.tree, self.input.session.drafts, id);
        let (content, token) = if !initial.is_empty() {
            (initial, "thing.text")
        } else {
            match self.shown_text(id, Field::Placeholder) {
                Some(placeholder) => (placeholder, "thing.text.placeholder"),
                None => return,
            }
        };
        self.draw_text(id, &content, token, n.multiline, if n.multiline { None } else { Some(1) }, inner, inner.h, text);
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
                    self.draw_text(id, &alt, "thing.text", true, Some(1), rect, rect.h, text);
                }
                return;
            }
        };
        let (dest, clipped) = fitted(&n.fit, rect, (entry.width.get() as f32, entry.height.get() as f32));
        if clipped {
            self.out.commands.push(RenderCommand::ClipPush { rect, radius: 0.0 });
        }
        self.out.commands.push(RenderCommand::Image { rect: dest, uri: entry.uri.clone(), alt });
        if clipped {
            self.out.commands.push(RenderCommand::ClipPop);
        }
    }
}
