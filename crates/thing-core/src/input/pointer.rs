//! Pointer input: press state and the routes from a pointer event to the one activation primitive,
//! to `Drafts` (a Slider drag) and to `ScrollOffsets` (the wheel). Input decides which node an
//! event reaches and nothing about what a command does: every commit ends in `Commands::activate`.

use thing_contract::{BoolValue, InputValue, Node, NodeId, NumberValue, SliderNode};

use super::drafts::{Drafts, current};
use super::event::{InputEvent, PointerButton, WheelUnit};
use super::hit::{Control, Reach, Target, reach, target};
use crate::bind::{Bound, BoundTree, Field};
use crate::command::{Activation, ActivationKind, Commands};
use crate::diagnostic::Diagnostic;
use crate::layout::{LaidTree, Metrics, Rect};
use crate::port::{IdSource, Ledger, StatePort};
use crate::render::{Rendered, ScrollOffsets, clamp, device_scale};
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
    fn k(&self) -> f32 {
        device_scale(self.metrics, self.scale)
    }
}

/// The owners an event writes through: activation, drafts and scroll positions.
pub(crate) struct Owners<'a> {
    pub(crate) commands: &'a mut Commands,
    pub(crate) drafts: &'a mut Drafts,
    pub(crate) scroll: &'a mut ScrollOffsets,
    pub(crate) ids: &'a mut dyn IdSource,
    pub(crate) port: &'a mut dyn StatePort,
    pub(crate) ledger: &'a mut Ledger,
}

/// The one press in progress. A Slider's press also holds the draft it replaced, so a cancel can put it back.
#[derive(Clone, Debug, PartialEq)]
enum Press {
    Target(Target),
    Drag { node: NodeId, prior: Option<InputValue> },
}

/// The owner of press state. No node holds a pressed or hover flag.
#[derive(Clone, Debug, Default, PartialEq)]
struct Pointer {
    press: Option<Press>,
}

/// The routes every pointer and wheel event takes; it owns the `Pointer`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Input {
    pointer: Pointer,
}

/// The value a press at `x` on a Slider's track `rect` chooses: along `[min, max]`, snapped to `step`
/// from `min`, held in range. None when the slider has no usable range or track.
fn slider_value(slider: &SliderNode, rect: Rect, x: f32) -> Option<f64> {
    if !(slider.min.is_finite() && slider.max.is_finite() && slider.min < slider.max && rect.w > 0.0 && x.is_finite()) {
        return None;
    }
    let along = f64::from((x - rect.x) / rect.w);
    let raw = slider.min + along * (slider.max - slider.min);
    let snapped = if slider.step.is_finite() && slider.step > 0.0 { slider.min + ((raw - slider.min) / slider.step).round() * slider.step } else { raw };
    Some(snapped.clamp(slider.min, slider.max))
}

fn placed_rect(rendered: &Rendered, node: &NodeId) -> Option<Rect> {
    rendered.placed.iter().find(|placed| &placed.id == node).map(|placed| placed.rect)
}

impl Input {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Drop the press in progress, as the platform taking the pointer does, and as leaving the
    /// surface does: a Slider draft the press wrote goes back to what it was.
    pub(crate) fn cancel(&mut self, surface: &str, drafts: &mut Drafts) {
        if let Some(Press::Drag { node, prior }) = self.pointer.press.take() {
            drafts.restore(surface, &node, prior);
        }
    }

    /// Route one event. Keys, text, composition and the window gaining or losing the user are not pointer input and change nothing,
    /// and only the primary button presses. The diagnostics are the activations' refusals.
    pub(crate) fn event(&mut self, event: &InputEvent, seen: &Seen<'_>, owners: &mut Owners<'_>, now: Timestamp) -> Vec<Diagnostic> {
        let surface = seen.tree.resolved().document().record_key();
        match event {
            InputEvent::PointerDown { at, button: PointerButton::Primary, .. } => return self.down(*at, seen, owners, &surface),
            InputEvent::PointerMove { at, .. } => return self.drag(*at, seen, owners, &surface),
            InputEvent::PointerUp { at, button: PointerButton::Primary, .. } => return self.up(*at, seen, owners, now, &surface),
            InputEvent::PointerCancel => self.cancel(&surface, owners.drafts),
            InputEvent::Wheel { at, delta, unit, .. } => wheel(*at, *delta, *unit, seen, owners.scroll),
            _ => {}
        }
        Vec::new()
    }

    fn down(&mut self, at: (f32, f32), seen: &Seen<'_>, owners: &mut Owners<'_>, surface: &str) -> Vec<Diagnostic> {
        // A press never starts over another: the one in progress ends first.
        self.cancel(surface, owners.drafts);
        let index = seen.tree.index();
        let mut said = Vec::new();
        self.pointer.press = target(seen.rendered, seen.laid, &index, at, seen.k()).and_then(|hit| match (hit.control, index.get(&hit.node)) {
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
            _ => Some(Press::Target(hit)),
        });
        said
    }

    fn drag(&mut self, at: (f32, f32), seen: &Seen<'_>, owners: &mut Owners<'_>, surface: &str) -> Vec<Diagnostic> {
        let Some(Press::Drag { node, .. }) = &self.pointer.press else { return Vec::new() };
        let index = seen.tree.index();
        let Some(Node::Slider(slider)) = index.get(node) else { return Vec::new() };
        if let Some(held) = owners.commands.refuses_change(seen.tree, node) {
            return vec![held];
        }
        if let Some(value) = placed_rect(seen.rendered, node).and_then(|rect| slider_value(slider, rect, at.0)) {
            owners.drafts.set(surface, node, InputValue::Number(NumberValue { value }));
        }
        Vec::new()
    }

    fn up(&mut self, at: (f32, f32), seen: &Seen<'_>, owners: &mut Owners<'_>, now: Timestamp, surface: &str) -> Vec<Diagnostic> {
        let activation = match self.pointer.press.take() {
            None => return Vec::new(),
            // A drag commits the draft it wrote, wherever the pointer is let go.
            Some(Press::Drag { node, .. }) => match owners.drafts.get(surface, &node) {
                Some(value) => Activation { node, kind: ActivationKind::Change(value.clone()) },
                None => return Vec::new(),
            },
            Some(Press::Target(pressed)) => {
                if target(seen.rendered, seen.laid, &seen.tree.index(), at, seen.k()).as_ref() != Some(&pressed) {
                    return Vec::new();
                }
                match pressed.control {
                    Control::Button | Control::Scrim => Activation { node: pressed.node, kind: ActivationKind::Press },
                    Control::Toggle => {
                        let shown = current(seen.tree, Some(owners.drafts), &pressed.node, Field::Checked);
                        let checked = matches!(shown.as_deref(), Some(Bound::Bool(true)));
                        Activation { node: pressed.node, kind: ActivationKind::Change(InputValue::Bool(BoolValue { value: !checked })) }
                    }
                    // A Select's chooser and a TextInput's editing are not here: a press on them does nothing, and
                    // does not fall through to a control around them. A Slider's press is a `Drag`, never a target.
                    Control::Slider | Control::Select | Control::TextInput => return Vec::new(),
                }
            }
        };
        owners.commands.activate(activation, seen.tree, owners.drafts, now, owners.ids, owners.port, owners.ledger)
    }
}

/// The wheel moves the nearest scroll node at or above what it is over, on the wheel's axis, that
/// has room to move that way; at the end of its travel the next scroll ancestor takes it. Under a
/// modal only the modal's own subtree is reachable. Offsets are held in device px (Pixels) or cells.
fn wheel(at: (f32, f32), delta: (f32, f32), unit: WheelUnit, seen: &Seen<'_>, scroll: &mut ScrollOffsets) {
    let index = seen.tree.index();
    let Some(Reach::Node(start) | Reach::Scrim(start)) = reach(seen.rendered, seen.laid, &index, at, seen.k()) else { return };
    let to_device = seen.k();
    let line = match seen.metrics {
        Metrics::Cells => 1.0,
        Metrics::Pixels => seen.line,
    };
    let per = match unit {
        WheelUnit::Units => to_device,
        WheelUnit::Lines => line * to_device,
    };
    for axis in [0usize, 1] {
        let amount = [delta.0, delta.1][axis] * per;
        if !amount.is_finite() || amount == 0.0 {
            continue;
        }
        let mut over = Some(start);
        while let Some(i) = over {
            let node = &seen.laid.nodes[i];
            if let Some(max) = node.max_scroll {
                let held = scroll.of(node);
                let want = if axis == 0 { (held.0 + amount, held.1) } else { (held.0, held.1 + amount) };
                let next = clamp(want, max);
                if next != held {
                    scroll.set(node.id.clone(), next);
                    break;
                }
            }
            over = node.parent.map(|parent| parent as usize);
        }
    }
}
