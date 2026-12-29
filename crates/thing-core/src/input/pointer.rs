//! Pointer input: press state and the routes from a pointer event to the one activation primitive,
//! to `Drafts` (a Slider drag) and to `ScrollOffsets` (the wheel). Input decides which node an
//! event reaches and nothing about what a command does: every commit ends in `Commands::activate`.

use thing_contract::{BoolValue, ChoiceValue, InputValue, Node, NodeId, NumberValue, SliderNode};

use super::chooser;
use super::drafts::{Drafts, current};
use super::edit;
use super::event::{InputEvent, Modifiers, PointerButton, WheelUnit};
use super::focus::Focus;
use super::hit::{self, Control, HostHints, Reach, Target, reach, target};
use super::keys;
use super::session::{SessionKind, SessionOverlay};
use crate::bind::{Bound, BoundTree, Field};
use crate::command::{Activation, ActivationKind, Commands};
use crate::diagnostic::Diagnostic;
use crate::layout::{LaidTree, Measure, Metrics, Rect};
use crate::port::{IdSource, Ledger, StatePort};
use crate::render::{FocusView, Rendered, ScrollOffsets, clamp, device_scale};
use crate::time::Timestamp;

/// The last good frame and how it was drawn: what every event is judged against.
pub(crate) struct Seen<'a> {
    pub(crate) rendered: &'a Rendered,
    pub(crate) laid: &'a LaidTree,
    pub(crate) tree: &'a BoundTree,
    pub(crate) metrics: Metrics,
    /// Device px per logical px (Pixels), which turns a wheel's logical units into the device px
    /// scroll offsets are held in.
    pub(crate) scale: f32,
    /// The theme's body text size in logical px: what one wheel line is in Pixels. A guess, unmeasured.
    pub(crate) line: f32,
}

impl Seen<'_> {
    /// Device px per logical px, which is what a pointer is multiplied by to land on laid pixels.
    pub(super) fn k(&self) -> f32 {
        device_scale(self.metrics, self.scale)
    }
}

/// The owners an event writes through: activation, drafts, scroll positions, text measurement,
/// and the frame's outbound clipboard text.
pub(crate) struct Owners<'a> {
    pub(crate) commands: &'a mut Commands,
    pub(crate) drafts: &'a mut Drafts,
    pub(crate) scroll: &'a mut ScrollOffsets,
    pub(crate) ids: &'a mut dyn IdSource,
    pub(crate) port: &'a mut dyn StatePort,
    pub(crate) ledger: &'a mut Ledger,
    pub(crate) measure: &'a mut dyn Measure,
    pub(crate) clipboard: &'a mut Option<String>,
}

/// The one press in progress. A Slider's press also holds the draft it replaced, so a cancel can put it back.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Press {
    Target(Target),
    Drag { node: NodeId, prior: Option<InputValue> },
    Select { node: NodeId, anchor: u32 },
    SessionRow(NodeId),
}

/// The owner of press state. No node holds a pressed or hover flag.
#[derive(Clone, Debug, Default, PartialEq)]
struct Pointer {
    press: Option<Press>,
}

/// The routes every pointer, wheel, key and window-focus event takes; it owns `Pointer`, `Focus`,
/// and any open core-owned `SessionOverlay`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Input {
    pointer: Pointer,
    pointer_at: Option<(f32, f32)>,
    focus: Focus,
    session: Option<SessionOverlay>,
}

/// Snap `raw` to `slider.step` from `slider.min`, held in `[min, max]`.
/// None when the slider has no usable range or `raw` is not finite.
pub(super) fn snap_slider(slider: &SliderNode, raw: f64) -> Option<f64> {
    if !(slider.min.is_finite() && slider.max.is_finite() && slider.min < slider.max && raw.is_finite()) {
        return None;
    }
    let snapped = if slider.step.is_finite() && slider.step > 0.0 {
        slider.min + ((raw - slider.min) / slider.step).round() * slider.step
    } else {
        raw
    };
    Some(snapped.clamp(slider.min, slider.max))
}

/// The value a press at `x` on a Slider's track `rect` chooses: along `[min, max]`, snapped to `step`
/// from `min`, held in range. None when the slider has no usable range or track.
fn slider_value(slider: &SliderNode, rect: Rect, x: f32) -> Option<f64> {
    if !(rect.w > 0.0 && x.is_finite()) {
        return None;
    }
    let along = f64::from((x - rect.x) / rect.w);
    let raw = slider.min + along * (slider.max - slider.min);
    snap_slider(slider, raw)
}

pub(super) fn toggle_activation(tree: &BoundTree, drafts: &Drafts, node: NodeId) -> Activation {
    let shown = current(tree, Some(drafts), &node, Field::Checked);
    let checked = matches!(shown.as_deref(), Some(Bound::Bool(true)));
    Activation { node, kind: ActivationKind::Change(InputValue::Bool(BoolValue { value: !checked })) }
}

fn placed_rect(rendered: &Rendered, node: &NodeId) -> Option<Rect> {
    rendered.placed.iter().find(|placed| &placed.id == node).map(|placed| placed.rect)
}

impl Input {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn pointer_at(&self) -> Option<(f32, f32)> {
        self.pointer_at
    }

    pub(crate) fn has_active_press(&self) -> bool {
        self.pointer.press.is_some()
    }

    pub(crate) fn track_pointer(&mut self, events: &[InputEvent]) {
        for event in events {
            self.record_pointer(event);
        }
    }

    fn record_pointer(&mut self, event: &InputEvent) {
        match event {
            InputEvent::PointerDown { at, .. }
            | InputEvent::PointerMove { at, .. }
            | InputEvent::PointerUp { at, .. }
            | InputEvent::Wheel { at, .. } => self.pointer_at = Some(*at),
            InputEvent::PointerCancel => self.pointer_at = None,
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn hints(
        &self,
        rendered: &Rendered,
        laid: &LaidTree,
        tree: &BoundTree,
        k: f32,
        point: Option<(f32, f32)>,
        surface: &str,
        commands: &Commands,
    ) -> HostHints {
        hit::hints(rendered, laid, tree, k, point, self.pointer.press.as_ref(), self.session.as_ref(), self.focus.view(), surface, commands)
    }

    pub(crate) fn clear_focus(&mut self, surface: &str, drafts: &mut Drafts) {
        if let Some(focused) = self.focus.node() {
            drafts.end_compose(surface, focused);
        }
        self.focus.clear();
        if matches!(self.pointer.press, Some(Press::Select { .. })) {
            self.pointer.press = None;
        }
    }

    pub(crate) fn blur(&mut self, surface: Option<&str>, drafts: &mut Drafts) {
        if let Some(surface) = surface {
            self.cancel(surface, drafts);
            if let Some(focused) = self.focus.node() {
                drafts.end_compose(surface, focused);
            }
        } else {
            self.pointer.press = None;
        }
        self.focus.set(None, false);
        self.session = None;
    }

    pub(crate) fn drop_draft_state(&mut self, close_session: bool) {
        if matches!(self.pointer.press, Some(Press::Drag { .. } | Press::Select { .. } | Press::SessionRow(_))) {
            self.pointer.press = None;
        }
        if close_session {
            self.session = None;
        }
    }

    pub(crate) fn session(&self) -> Option<&SessionOverlay> {
        self.session.as_ref()
    }

    pub(crate) fn clear_session(&mut self) {
        self.session = None;
    }

    #[cfg(test)]
    pub(crate) fn open_session(&mut self, session: SessionOverlay) {
        if self.focus.node() != Some(&session.owner) {
            self.focus.set(Some(session.owner.clone()), false);
        }
        self.session = Some(session);
        if matches!(self.pointer.press, Some(Press::Select { .. })) {
            self.pointer.press = None;
        }
    }

    fn drop_stale_select(&mut self, tree: &BoundTree) {
        if let Some(Press::Select { node, .. }) = &self.pointer.press
            && (self.session.is_some()
                || self.focus.node() != Some(node)
                || !matches!(tree.index().get(node).copied(), Some(Node::TextInput(_))))
        {
            self.pointer.press = None;
        }
    }

    pub(crate) fn reconcile(&mut self, tree: &BoundTree, laid: &LaidTree, scroll: &mut ScrollOffsets, drafts: &mut Drafts) {
        let surface = tree.resolved().document().record_key();
        if let Some(old) = self.focus.reconcile(tree, laid, scroll) {
            drafts.end_compose(&surface, &old);
        }
        let index = tree.index();
        drafts.retain_edits(&surface, |id| matches!(index.get(id).copied(), Some(Node::TextInput(_))));
        if let Some(session) = &mut self.session {
            if self.focus.node() != Some(&session.owner) {
                self.session = None;
            } else {
                chooser::reveal(session, laid, scroll);
            }
        }
        self.drop_stale_select(tree);
    }

    pub(crate) fn focus_view(&self) -> Option<FocusView<'_>> {
        self.focus.view()
    }

    #[cfg(test)]
    pub(crate) fn focus(&self) -> &Focus {
        &self.focus
    }

    /// Drop the press in progress, as the platform taking the pointer does, and as leaving the
    /// surface does: a Slider draft the press wrote goes back to what it was, and any `Press::Select`
    /// is dropped without changing selection.
    pub(crate) fn cancel(&mut self, surface: &str, drafts: &mut Drafts) {
        if let Some(Press::Drag { node, prior }) = self.pointer.press.take() {
            drafts.restore(surface, &node, prior);
        }
    }

    /// Route one event: pointer, wheel, key, window-focus, committed text and IME composition.
    /// Only the primary button presses. The diagnostics are the activations' refusals.
    pub(crate) fn event(&mut self, event: &InputEvent, seen: &Seen<'_>, owners: &mut Owners<'_>, now: Timestamp) -> Vec<Diagnostic> {
        self.record_pointer(event);
        let surface = seen.tree.resolved().document().record_key();
        match event {
            InputEvent::PointerDown { at, button: PointerButton::Primary, modifiers } => return self.down(*at, *modifiers, seen, owners, &surface),
            InputEvent::PointerMove { at, .. } => return self.drag(*at, seen, owners, &surface),
            InputEvent::PointerUp { at, button: PointerButton::Primary, .. } => return self.up(*at, seen, owners, now, &surface),
            InputEvent::PointerCancel => self.cancel(&surface, owners.drafts),
            InputEvent::Wheel { at, delta, unit, .. } => wheel(*at, *delta, *unit, self.session.as_ref(), seen, owners.scroll),
            InputEvent::Key { key, modifiers, repeat } => {
                let said = keys::key(&mut self.focus, &mut self.session, *key, *modifiers, *repeat, seen, owners, now);
                self.drop_stale_select(seen.tree);
                return said;
            }
            InputEvent::Focus(window) => {
                self.focus.set_window(*window);
                if !window {
                    self.cancel(&surface, owners.drafts);
                    if let Some(focused) = self.focus.node() {
                        owners.drafts.end_compose(&surface, focused);
                    }
                }
            }
            InputEvent::Text(text) => self.text(text, seen, owners),
            InputEvent::Compose { text, cursor } => self.compose(text, *cursor, seen, owners),
            InputEvent::PointerDown { .. } | InputEvent::PointerUp { .. } => {}
        }
        Vec::new()
    }

    fn text(&self, text: &str, seen: &Seen<'_>, owners: &mut Owners<'_>) {
        let Some(focused) = self.focus.node() else { return };
        let index = seen.tree.index();
        let Some(Node::TextInput(input)) = index.get(focused).copied() else { return };
        edit::insert_text(seen.tree, owners.drafts, focused, input.multiline, text);
    }

    fn compose(&self, text: &str, cursor: Option<(u32, u32)>, seen: &Seen<'_>, owners: &mut Owners<'_>) {
        let Some(focused) = self.focus.node() else { return };
        let index = seen.tree.index();
        let Some(Node::TextInput(_)) = index.get(focused).copied() else { return };
        edit::compose(seen.tree, owners.drafts, focused, text, cursor);
    }

    fn down(&mut self, at: (f32, f32), modifiers: Modifiers, seen: &Seen<'_>, owners: &mut Owners<'_>, surface: &str) -> Vec<Diagnostic> {
        // A press never starts over another: the one in progress ends first.
        self.cancel(surface, owners.drafts);
        let index = seen.tree.index();
        if let Some(session) = &mut self.session {
            if let Some(Reach::Node(i)) = reach(seen.rendered, seen.laid, &index, None, at, seen.k())
                && session.contains(seen.laid, i)
            {
                if let Some(idx) = session.row_index(seen.laid, i) {
                    session.highlight = idx;
                    session.reveal = false;
                    let row_id = session.rows[idx].0.clone();
                    self.pointer.press = Some(Press::SessionRow(row_id));
                }
                return Vec::new();
            }
            self.session = None;
            return Vec::new();
        }
        let mut said = Vec::new();
        let ignored = seen.tree.session_ids();
        let hit = target(seen.rendered, seen.laid, &index, Some(&ignored), at, seen.k());
        let was_focused = hit.as_ref().is_some_and(|t| self.focus.node() == Some(&t.node));
        let old_focus = self.focus.node().cloned();
        match &hit {
            Some(t) if t.control == Control::Scrim => {}
            Some(t) => self.focus.set(Some(t.node.clone()), false),
            None => self.focus.set(None, false),
        }
        if let Some(old) = old_focus
            && self.focus.node() != Some(&old)
        {
            owners.drafts.end_compose(surface, &old);
        }
        self.pointer.press = hit.and_then(|hit| match (hit.control, index.get(&hit.node)) {
            (Control::Slider, Some(Node::Slider(slider))) => {
                let value = placed_rect(seen.rendered, &hit.node).and_then(|rect| slider_value(slider, rect, at.0))?;
                // A slider that takes no change takes no press: nothing is drafted, so nothing is left unsent.
                if let Some(held) = owners.commands.refuses_change(seen.tree, &hit.node) {
                    said.push(held);
                    return None;
                }
                let prior = owners.drafts.get(surface, &hit.node).cloned();
                owners.drafts.set(surface, &hit.node, InputValue::Number(NumberValue { value }));
                Some(Press::Drag { node: hit.node, prior })
            }
            (Control::TextInput, Some(Node::TextInput(ti))) => {
                let anchor = edit::place_at(
                    seen.tree,
                    seen.rendered,
                    owners.drafts,
                    &hit.node,
                    ti.multiline,
                    at,
                    was_focused && modifiers.shift,
                    owners.measure,
                )?;
                Some(Press::Select { node: hit.node, anchor })
            }
            _ => Some(Press::Target(hit)),
        });
        said
    }

    fn drag(&mut self, at: (f32, f32), seen: &Seen<'_>, owners: &mut Owners<'_>, surface: &str) -> Vec<Diagnostic> {
        let index = seen.tree.index();
        match &self.pointer.press {
            Some(Press::Drag { node, .. }) => {
                let Some(Node::Slider(slider)) = index.get(node) else { return Vec::new() };
                if let Some(held) = owners.commands.refuses_change(seen.tree, node) {
                    return vec![held];
                }
                if let Some(value) = placed_rect(seen.rendered, node).and_then(|rect| slider_value(slider, rect, at.0)) {
                    owners.drafts.set(surface, node, InputValue::Number(NumberValue { value }));
                }
            }
            Some(Press::Select { node, anchor }) => {
                if self.session.is_none() && self.focus.node() == Some(node)
                    && let Some(Node::TextInput(ti)) = index.get(node).copied()
                {
                    edit::drag_to(seen.tree, seen.rendered, owners.drafts, node, ti.multiline, *anchor, at, owners.measure);
                } else {
                    self.pointer.press = None;
                }
            }
            _ => {}
        }
        Vec::new()
    }

    fn up(&mut self, at: (f32, f32), seen: &Seen<'_>, owners: &mut Owners<'_>, now: Timestamp, surface: &str) -> Vec<Diagnostic> {
        let activation = match self.pointer.press.take() {
            None | Some(Press::Select { .. }) => return Vec::new(),
            // A drag commits the draft it wrote, wherever the pointer is let go.
            Some(Press::Drag { node, .. }) => match owners.drafts.get(surface, &node) {
                Some(value) => Activation { node, kind: ActivationKind::Change(value.clone()) },
                None => return Vec::new(),
            },
            Some(Press::Target(pressed)) => {
                let ignored = self.session.is_none().then(|| seen.tree.session_ids());
                if target(seen.rendered, seen.laid, &seen.tree.index(), ignored.as_ref(), at, seen.k()).as_ref() != Some(&pressed) {
                    return Vec::new();
                }
                match pressed.control {
                    Control::Button | Control::Scrim => Activation { node: pressed.node, kind: ActivationKind::Press },
                    Control::Toggle => toggle_activation(seen.tree, owners.drafts, pressed.node),
                    Control::Select => return chooser::open(&mut self.session, pressed.node, seen, owners),
                    // A Slider's press is a `Drag` and a TextInput's is `Select`, never a `Target`.
                    Control::Slider | Control::TextInput => return Vec::new(),
                }
            }
            Some(Press::SessionRow(row_id)) => {
                let Some(session) = &self.session else { return Vec::new() };
                let index = seen.tree.index();
                let Some(Reach::Node(i)) = reach(seen.rendered, seen.laid, &index, None, at, seen.k()) else {
                    return Vec::new();
                };
                let Some((hit_id, row)) = session.target(seen.laid, i) else {
                    return Vec::new();
                };
                if hit_id != &row_id {
                    return Vec::new();
                }
                let act = match session.kind {
                    SessionKind::Select => Activation {
                        node: session.owner.clone(),
                        kind: ActivationKind::Change(InputValue::Choice(ChoiceValue { value: row.value.clone() })),
                    },
                };
                self.session = None;
                return owners.commands.activate(act, seen.tree, owners.drafts, now, owners.ids, owners.port, owners.ledger);
            }
        };
        owners.commands.activate(activation, seen.tree, owners.drafts, now, owners.ids, owners.port, owners.ledger)
    }
}

pub(super) enum ScrollMove {
    Delta(f32),
    Page(f32),
    Start,
    End,
}

pub(super) fn line_px(seen: &Seen<'_>) -> f32 {
    let line = match seen.metrics {
        Metrics::Cells => 1.0,
        Metrics::Pixels => seen.line,
    };
    line * seen.k()
}

pub(super) fn scroll_along(start: usize, axis: usize, mv: ScrollMove, laid: &LaidTree, scroll: &mut ScrollOffsets) {
    if let ScrollMove::Delta(d) = mv
        && (!d.is_finite() || d == 0.0)
    {
        return;
    }
    let mut over = Some(start);
    while let Some(i) = over {
        let node = &laid.nodes[i];
        if let Some(max) = node.max_scroll {
            let held = scroll.of(node);
            let cur = if axis == 0 { held.0 } else { held.1 };
            let axis_max = if axis == 0 { max.0 } else { max.1 };
            let target = match mv {
                ScrollMove::Delta(d) => cur + d,
                ScrollMove::Page(sign) => {
                    let page = node.clip.map_or_else(
                        || if axis == 0 { node.rect.w } else { node.rect.h },
                        |clip| if axis == 0 { clip.w } else { clip.h },
                    );
                    cur + sign * page
                }
                ScrollMove::Start => 0.0,
                ScrollMove::End => axis_max,
            };
            let want = if axis == 0 { (target, held.1) } else { (held.0, target) };
            let next = clamp(want, max);
            if next != held {
                scroll.set(node.id.clone(), next);
                break;
            }
        }
        over = node.parent.map(|parent| parent as usize);
    }
}

/// The wheel moves the nearest scroll node at or above what it is over, on the wheel's axis, that
/// has room to move that way; at the end of its travel the next scroll ancestor takes it. Under a
/// modal only the modal's own subtree is reachable. Offsets are held in device px (Pixels) or cells.
fn wheel(at: (f32, f32), delta: (f32, f32), unit: WheelUnit, session: Option<&SessionOverlay>, seen: &Seen<'_>, scroll: &mut ScrollOffsets) {
    let index = seen.tree.index();
    let ignored = session.is_none().then(|| seen.tree.session_ids());
    let Some(Reach::Node(start) | Reach::Scrim(start)) = reach(seen.rendered, seen.laid, &index, ignored.as_ref(), at, seen.k()) else { return };
    if let Some(session) = session
        && !session.contains(seen.laid, start)
    {
        return;
    }
    let per = match unit {
        WheelUnit::Units => seen.k(),
        WheelUnit::Lines => line_px(seen),
    };
    for axis in [0usize, 1] {
        let amount = [delta.0, delta.1][axis] * per;
        scroll_along(start, axis, ScrollMove::Delta(amount), seen.laid, scroll);
    }
}
