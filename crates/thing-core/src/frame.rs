//! The frame entry: one `Core::frame` call per frame the host makes drains the port, resolves,
//! binds, lays out and renders. Core owns the pipeline order and is the only caller of
//! `StatePort::drain`; it reads no clock, sleeps nowhere and never awaits. Later cuts extend
//! `frame` in place with their own step; there is no second entry.

use thing_contract::{CommandInvocation, DatabaseEntry, SurfaceDocument};

use std::collections::{HashMap, HashSet};

use crate::bind::{Binder, BoundTree};
use crate::command::{Activation, Commands, Confirming, HostEffect, Resume, StreamKind};
use crate::diagnostic::{Code, Diagnostic};
use crate::input::{Drafts, ImeRequest, Input, InputEvent, Owners, PointerButton, Seen, SessionOverlay, edit, hit};
pub use crate::input::{ActiveDrag, CursorShape, HostHints, TOOLTIP_DELAY_MS};
use crate::layout::{LaidTree, LayoutError, LayoutFrame, Measure, layout};
use crate::port::{Address, Change, IdSource, Interest, Ledger, Lookup, StatePort};
use crate::render::{RenderInput, RenderIr, Rendered, ScrollOffsets, Session, TooltipView, device_scale, render};
use crate::resolve::{Limits, Resolver};
use crate::theme::Theme;
use crate::time::Timestamp;

/// What a core is built with.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub limits: Limits,
    /// How long an invocation waits for a result, and for the next one after a Pending (a heartbeat).
    /// A guess, to be measured (build-spec O5).
    pub invocation_timeout_ms: u32,
    /// How long a coalesced stream invocation (`PointerMove` or `Wheel`) waits before timing out and
    /// unblocking the next pending sample.
    pub stream_timeout_ms: u32,
    /// Debounce window (in ms) for `TextInputNode.on_change` live-value callbacks (`0` disables
    /// debouncing and relies purely on in-flight coalescing).
    pub text_change_debounce_ms: u32,
    /// The kind of host core runs in (`renderer.web`, `renderer.native`), written to every invocation. It
    /// is never a caller identity: core has no identity to write, the transport sets it.
    pub client: String,
}

impl Config {
    pub fn new(client: impl Into<String>) -> Self {
        Self {
            limits: Limits::default(),
            invocation_timeout_ms: 15_000,
            stream_timeout_ms: 500,
            text_change_debounce_ms: 0,
            client: client.into(),
        }
    }
}

/// The ports lent to one frame. The host owns its state port and changes it between frames;
/// it lends the same port every frame, because core's `Ledger` counts the subscriptions it made
/// on that port.
pub struct Ports<'a> {
    pub state: &'a mut dyn StatePort,
    pub ids: &'a mut dyn IdSource,
}

/// What the host tells core each frame. `viewport` is the one writer of size in logical px,
/// the space `LayoutFrame` takes; a resize is the next frame's viewport.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameInput {
    pub now: Timestamp,
    pub viewport: (f32, f32),
    pub scale: f32,
    pub events: Vec<InputEvent>,
}

/// What a frame hands back. Later cuts add fields; hosts keep compiling.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FrameOutput {
    pub ir: RenderIr,
    pub diagnostics: Vec<Diagnostic>,
    /// When the host should call `frame` again with nothing else to say; `None` while nothing in
    /// core depends on time.
    pub next_wake: Option<Timestamp>,
    /// The invocations minted since the last frame, in order: core's only outbound write.
    pub outbound: Vec<CommandInvocation>,
    /// What the host runs for the results taken this frame.
    pub effects: Vec<HostEffect>,
    /// Platform IME caret geometry and windowed text for the focused `TextInput`, if any.
    pub ime: Option<ImeRequest>,
    /// Text copied or cut during this frame, if any (last non-empty copy/cut wins).
    pub clipboard: Option<String>,
}

/// Per-node post-Taffy override supplied by the embedding host at 60–120 FPS without relayout.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NodeTransformOverride {
    pub translate: Option<(f32, f32)>,
    pub rotation_rad: Option<f32>,
    pub scale: Option<(f32, f32)>,
    pub z_order: Option<f64>,
    pub visible: Option<bool>,
}

struct TooltipLayoutCache {
    surface_key: String,
    node_id: String,
    viewport: (f32, f32),
    scale: f32,
    bound_generation: u64,
    laid: LaidTree,
}

pub struct Core {
    measure: Box<dyn Measure>,
    resolver: Resolver,
    binder: Binder,
    ledger: Ledger,
    scroll: ScrollOffsets,
    theme: Theme,
    commands: Commands,
    drafts: Drafts,
    /// The pointer's press in progress.
    input: Input,
    /// What activations said since the last frame; the frame's diagnostics carry it out.
    notes: Vec<Diagnostic>,
    /// Resumes whose surface had not bound when the host handed them over; each runs at that surface's
    /// first bind, or is dropped when the surface is left first.
    held: Vec<Resume>,
    /// The surface `show` named, and the one whose interest and trees are held.
    wanted: Option<Address>,
    shown: Option<Address>,
    /// The last good frame: what the user saw, which hit-test reads. Holds a spliced `BoundTree`
    /// only while a session overlay was drawn, so the common case clones nothing.
    last: Option<(Option<BoundTree>, LaidTree, Rendered)>,
    last_viewport: Option<(f32, f32)>,
    last_scale: f32,
    last_session: Option<SessionOverlay>,
    layout_dirty: bool,
    reconcile_dirty: bool,
    layout_count: u64,
    tooltip_layout_count: u64,
    bound_generation: u64,
    tooltip_bound_generation: u64,
    tooltip_cache: Option<TooltipLayoutCache>,
    host_transforms_surface: Option<String>,
    host_transforms: HashMap<String, NodeTransformOverride>,
    /// Whether the most recent `draw` actually rendered commands (false on `LayoutError::Frame`,
    /// where `last` is still kept as fallback for a subsequent `LayoutError::OutOfRange`).
    last_drawn: bool,
}

impl Core {
    pub fn new(config: Config, mut measure: Box<dyn Measure>) -> Self {
        let theme = Theme::std();
        measure.set_theme(&theme);
        let mut commands = Commands::new(config.client, config.invocation_timeout_ms, config.stream_timeout_ms);
        commands.set_text_change_debounce_ms(config.text_change_debounce_ms);
        Self {
            measure,
            resolver: Resolver::new(config.limits.clone()),
            binder: Binder::new(config.limits),
            ledger: Ledger::new(),
            scroll: ScrollOffsets::default(),
            theme,
            commands,
            drafts: Drafts::new(),
            input: Input::new(),
            notes: Vec::new(),
            held: Vec::new(),
            wanted: None,
            shown: None,
            last: None,
            last_viewport: None,
            last_scale: 1.0,
            last_session: None,
            layout_dirty: true,
            reconcile_dirty: true,
            layout_count: 0,
            tooltip_layout_count: 0,
            bound_generation: 0,
            tooltip_bound_generation: 0,
            tooltip_cache: None,
            host_transforms_surface: None,
            host_transforms: HashMap::new(),
            last_drawn: false,
        }
    }

    /// Number of Taffy layout passes executed across the lifetime of this `Core`.
    pub fn layout_count(&self) -> u64 {
        self.layout_count
    }

    /// Number of `tooltip_node` Taffy layout passes executed across the lifetime of this `Core`.
    pub fn tooltip_layout_count(&self) -> u64 {
        self.tooltip_layout_count
    }

    /// Configure the debounce window (in ms) for `TextInputNode.on_change` live-value callbacks.
    pub fn set_text_change_debounce_ms(&mut self, ms: u32) {
        self.commands.set_text_change_debounce_ms(ms);
    }

    /// Configure the coalesced stream timeout (in ms) for `PointerMove`, `Wheel`, and live values (`0` = default `500` ms).
    pub fn set_stream_timeout_ms(&mut self, ms: u32) {
        self.commands.set_stream_timeout_ms(if ms == 0 { 500 } else { ms });
    }

    /// Replace the active theme and forward it to the text measure so render colours and text
    /// metrics share one commit path.
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
        self.measure.set_theme(&self.theme);
        self.layout_dirty = true;
        self.bound_generation = self.bound_generation.wrapping_add(1);
        self.tooltip_bound_generation = self.tooltip_bound_generation.wrapping_add(1);
        self.tooltip_cache = None;
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// Mark layout dirty so the next frame re-measures and re-shapes text (e.g. after registering
    /// a static font variant face).
    pub fn invalidate_layout(&mut self) {
        self.layout_dirty = true;
    }

    /// Reset all surface, binding, command, draft, focus, and host-transform state for a fresh
    /// store/reconnect while preserving `measure` (registered fonts/variants/fallback) and `theme`.
    pub fn reset(&mut self) {
        self.resolver.clear();
        self.binder.clear();
        self.ledger = Ledger::new();
        self.scroll = ScrollOffsets::default();
        self.commands.clear();
        self.drafts.clear();
        self.input = Input::new();
        self.notes.clear();
        self.held.clear();
        self.wanted = None;
        self.shown = None;
        self.last = None;
        self.last_viewport = None;
        self.last_scale = 1.0;
        self.last_session = None;
        self.layout_dirty = true;
        self.reconcile_dirty = true;
        self.bound_generation = self.bound_generation.wrapping_add(1);
        self.tooltip_bound_generation = self.tooltip_bound_generation.wrapping_add(1);
        self.tooltip_cache = None;
        self.host_transforms_surface = None;
        self.host_transforms.clear();
        self.last_drawn = false;
    }

    /// Name the one surface displayed. It takes effect at the next frame.
    pub fn show(&mut self, provider: String, key: String) {
        self.wanted = Some(Address { provider, schema: SurfaceDocument::SCHEMA_NAME.into(), key });
    }

    /// Clear the displayed surface. It takes effect at the next frame.
    pub fn clear_surface(&mut self) {
        self.wanted = None;
    }

    /// Set post-Taffy per-node transform/z-order/visibility overrides for `surface_key` without
    /// triggering Taffy layout. Switching `surface_key` replaces any prior surface's overrides.
    pub fn set_node_transforms(
        &mut self,
        surface_key: &str,
        updates: &[(&str, NodeTransformOverride)],
    ) -> Result<(), &'static str> {
        if surface_key.is_empty() {
            return Err("surface_key cannot be empty");
        }
        for (id, ov) in updates {
            if id.is_empty() {
                return Err("node_id cannot be empty");
            }
            if let Some((tx, ty)) = ov.translate
                && (!tx.is_finite() || !ty.is_finite())
            {
                return Err("translate coordinates must be finite");
            }
            if let Some(rot) = ov.rotation_rad
                && !rot.is_finite()
            {
                return Err("rotation_rad must be finite");
            }
            if let Some((sx, sy)) = ov.scale
                && (!sx.is_finite() || !sy.is_finite())
            {
                return Err("scale coordinates must be finite");
            }
            if let Some(z) = ov.z_order
                && !z.is_finite()
            {
                return Err("z_order must be finite");
            }
        }
        if self.host_transforms_surface.as_deref() != Some(surface_key) {
            self.host_transforms.clear();
            self.host_transforms_surface = Some(surface_key.to_string());
        }
        for (id, ov) in updates {
            if ov.translate.is_none()
                && ov.rotation_rad.is_none()
                && ov.scale.is_none()
                && ov.z_order.is_none()
                && ov.visible.is_none()
            {
                self.host_transforms.remove(*id);
            } else {
                self.host_transforms.insert((*id).to_string(), *ov);
            }
        }
        self.reconcile_dirty = true;
        Ok(())
    }

    /// Clear host node transform overrides for `surface_key` (or all surfaces when `None`),
    /// optionally scoped to `node_ids` (or all overrides on that surface when `None`).
    pub fn clear_node_transforms(&mut self, surface_key: Option<&str>, node_ids: Option<&[&str]>) {
        if let Some(key) = surface_key
            && self.host_transforms_surface.as_deref() != Some(key)
        {
            return;
        }
        match node_ids {
            Some(ids) => {
                for id in ids {
                    self.host_transforms.remove(*id);
                }
                if self.host_transforms.is_empty() {
                    self.host_transforms_surface = None;
                }
            }
            None => {
                self.host_transforms.clear();
                self.host_transforms_surface = None;
            }
        }
        self.reconcile_dirty = true;
    }

    /// Programmatically set the clamped scroll offset (in logical px) for `node_id` on `surface_key`.
    /// Takes effect on the next `frame()`/`step()`. Returns `Ok(true)` if the laid node is scrollable.
    pub fn scroll_to(
        &mut self,
        surface_key: &str,
        node_id: &str,
        x: f32,
        y: f32,
    ) -> Result<bool, &'static str> {
        if surface_key.is_empty() {
            return Err("surface_key cannot be empty");
        }
        if node_id.is_empty() {
            return Err("node_id cannot be empty");
        }
        if !x.is_finite() || !y.is_finite() {
            return Err("scroll coordinates must be finite");
        }
        let active_key = self
            .wanted
            .as_ref()
            .or(self.shown.as_ref())
            .map(|addr| addr.key.as_str());
        if active_key != Some(surface_key) {
            return Err("surface_key does not match active surface");
        }
        if self.shown.as_ref().map(|addr| addr.key.as_str()) != Some(surface_key) || !self.last_drawn {
            return Ok(false);
        }
        let Some((_, laid, _)) = &self.last else {
            return Ok(false);
        };
        let Some(laid_node) = laid.nodes.iter().find(|n| n.id == node_id) else {
            return Ok(false);
        };
        let Some(max) = laid_node.max_scroll else {
            return Ok(false);
        };
        let k = device_scale(self.last_scale);
        let clamped = crate::render::clamp((x * k, y * k), max);
        self.scroll.set(node_id.to_string(), clamped);
        Ok(true)
    }

    /// Whether a pointer press is currently active in `Core`'s input state.
    pub fn has_active_press(&self) -> bool {
        self.input.has_active_press()
    }

    /// The button of the currently active pointer press in `Core`, if any.
    pub fn active_press_button(&self) -> Option<PointerButton> {
        self.input.active_button()
    }

    /// Whether an interactive `on_pointer` press (`Press::Pointer`) is currently active.
    pub fn has_active_pointer_press(&self) -> bool {
        self.input.has_active_pointer_press()
    }

    /// Snapshot of the currently active client-owned item drag (`Press::ItemDrag`), if any.
    pub fn active_drag(&self) -> Option<ActiveDrag> {
        self.input.active_drag()
    }

    /// Borrowed view of the active item drag (`(source_node, payload, over_surface, x, y)`) for zero-copy FFI.
    pub fn active_drag_ref(&self) -> Option<(&str, &str, bool, f32, f32)> {
        self.input.active_drag_ref()
    }

    /// Whether `PointerDown(at, button)` against the last drawn frame would enter `Press::Pointer`
    /// (not a semantic `Control`, `Scrim`, `SessionOverlay`, blocked by `confirming`, or ignored
    /// while another button press is active).
    pub fn would_start_pointer_press(&self, at: (f32, f32), button: PointerButton) -> bool {
        self.would_start_pointer_press_inner(at, button, false)
    }

    /// Same as [`would_start_pointer_press`](Self::would_start_pointer_press), ignoring any
    /// pre-frame active button press on `Core` (for hosts that have already queued a matching
    /// release/cancel/blur earlier in the same frame).
    pub fn would_start_pointer_press_fresh(&self, at: (f32, f32), button: PointerButton) -> bool {
        self.would_start_pointer_press_inner(at, button, true)
    }

    fn would_start_pointer_press_inner(
        &self,
        at: (f32, f32),
        button: PointerButton,
        ignore_active_press: bool,
    ) -> bool {
        if !self.last_drawn {
            return false;
        }
        if !ignore_active_press
            && self.input.active_button().is_some_and(|active| active != button)
        {
            return false;
        }
        let (Some(shown), Some((drawn_tree, laid, rendered))) = (&self.shown, &self.last) else {
            return false;
        };
        let Some(tree) = drawn_tree.as_ref().or_else(|| self.binder.tree(shown.key.as_str())) else {
            return false;
        };
        let k = device_scale(self.last_scale);
        hit::would_start_pointer_press(
            rendered,
            laid,
            tree,
            &self.theme,
            k,
            at,
            button,
            self.input.session(),
            self.commands.confirming().is_some(),
        )
    }

    /// Release keyboard focus (cancelling any open press/compose/chooser, and queueing
    /// `DragPhase::Cancel` / `PointerPhase::Cancel` for an active `Press::ItemDrag` /
    /// `Press::Pointer`) without wiping `Focus.traps`, `order`, or `prev_scope`.
    pub fn clear_focus(&mut self) {
        let surface = self.shown.as_ref().map(|address| address.key.as_str());
        let tree = surface.and_then(|key| {
            self.last
                .as_ref()
                .and_then(|(drawn_tree, _, _)| drawn_tree.as_ref())
                .or_else(|| self.binder.tree(key))
        });
        self.input.blur(surface, tree, &mut self.drafts, &mut self.commands);
    }

    /// Purge unsent drafts immediately for `surface` (`SurfaceDocument::record_key()`), or across
    /// all surfaces when `None`, dropping active drag/select/session/pointer state on the shown
    /// surface without restoring prior values while preserving keyboard focus.
    pub fn reset_drafts(&mut self, surface: Option<&str>) {
        match surface {
            Some(key) => self.drafts.retain(key, &HashSet::new()),
            None => self.drafts.clear(),
        }
        let shown_key = self.shown.as_ref().map(|shown| shown.key.as_str());
        let affects_shown = match (surface, shown_key) {
            (None, _) => true,
            (Some(key), Some(shown)) => shown == key,
            (Some(_), None) => false,
        };
        if affects_shown {
            self.input.drop_draft_state(shown_key, true, &mut self.commands);
        }
        self.commands.drop_live_kind(surface, StreamKind::TextChange);
        self.commands.drop_queued_cancels(surface);
    }

    /// Clear the displayed surface (taking effect at the next frame) and, when `purge_drafts` is
    /// true, immediately purge drafts for the currently shown surface (`self.shown` only, never a
    /// pending `show()` target when `self.shown` is `None`).
    pub fn clear_surface_with_drafts(&mut self, purge_drafts: bool) {
        if purge_drafts && let Some(shown) = &self.shown {
            let key = shown.key.as_str().to_string();
            self.reset_drafts(Some(&key));
        }
        self.clear_surface();
    }

    /// Mutable access to the active `Measure` implementation.
    pub fn measure_mut(&mut self) -> &mut dyn Measure {
        self.measure.as_mut()
    }

    /// Downcast the active `Measure` implementation to concrete type `M`.
    pub fn measure_as_mut<M: Measure + 'static>(&mut self) -> Option<&mut M> {
        (self.measure.as_mut() as &mut dyn std::any::Any).downcast_mut::<M>()
    }

    /// Host input-routing and cursor hints derived from the last drawn frame, live input state,
    /// and live command busyness.
    pub fn host_hints(&self, pointer_at: Option<(f32, f32)>) -> HostHints {
        if !self.last_drawn {
            return HostHints::default();
        }
        let (Some(shown), Some((drawn_tree, laid, rendered))) = (&self.shown, &self.last) else {
            return HostHints::default();
        };
        let Some(tree) = drawn_tree.as_ref().or_else(|| self.binder.tree(shown.key.as_str())) else {
            return HostHints::default();
        };
        let k = device_scale(self.last_scale);
        let hover_probe = pointer_at.is_some() && pointer_at != self.input.pointer_at();
        let point = pointer_at.or_else(|| self.input.pointer_at());
        self.input.hints(rendered, laid, tree, &self.theme, k, point, shown.key.as_str(), &self.commands, hover_probe)
    }

    /// Predict `HostHints::wants_keyboard` across queued `pending` input events that have not yet
    /// been drained by `frame()`, matching `keys::key` and `Input::down` precedence.
    pub fn pending_wants_keyboard(&self, pending: &[InputEvent], current: bool) -> bool {
        if pending.is_empty() || !self.last_drawn {
            return current;
        }
        let (Some(shown), Some((drawn_tree, laid, rendered))) = (&self.shown, &self.last) else {
            return current;
        };
        let Some(tree) = drawn_tree.as_ref().or_else(|| self.binder.tree(shown.key.as_str())) else {
            return current;
        };
        let index = tree.index();
        let floor = hit::modal_floor(laid, &index, &rendered.hidden_by_host);
        let session_visible = hit::session_visible(self.input.session(), rendered);
        if floor > 0 || session_visible || self.commands.confirming().is_some() {
            return current;
        }
        let surface = shown.key.as_str();
        let k = device_scale(self.last_scale);
        let ignored = tree.session_ids();
        let mut focused_node: Option<String> = self.input.focus_view().map(|fv| fv.node.to_string());
        let mut focus_visible: bool = self.input.focus_view().is_some_and(|fv| fv.visible);
        let is_text_input = |id: &str| {
            matches!(
                index.get(&id.to_string()).copied(),
                Some(thing_contract::Node::TextInput(_))
            )
        };
        let can_compose_text_input = |id: &str| {
            hit::is_enabled(tree, id)
                && matches!(
                    index.get(&id.to_string()).copied(),
                    Some(thing_contract::Node::TextInput(t))
                        if !matches!(t.input_kind, thing_contract::InputKind::Password)
                            && t.read_only != Some(true)
                )
        };
        let mut in_compose = focused_node
            .as_deref()
            .is_some_and(|id| can_compose_text_input(id) && self.drafts.edit(surface, id).is_some_and(|e| e.compose.is_some()));
        let mut escape_press = self.input.has_escape_cancellable_press();
        let mut active_button = self.input.active_button();

        for event in pending {
            match event {
                InputEvent::PointerDown { at, button, .. } => {
                    if active_button.is_some_and(|active| active != *button) {
                        continue;
                    }
                    active_button = Some(*button);
                    escape_press = false;
                    if *button == PointerButton::Primary
                        && hit::scrollbar_hit_at(
                            rendered,
                            laid,
                            tree,
                            &self.theme,
                            &self.scroll,
                            self.theme.scrollbar,
                            k,
                            *at,
                            self.input.session(),
                        )
                        .is_some()
                    {
                        escape_press = true;
                        continue;
                    }
                    match hit::resolve_down_hit(
                        rendered,
                        laid,
                        tree,
                        &self.theme,
                        &index,
                        Some(&ignored),
                        *at,
                        *button,
                        k,
                        None,
                    ) {
                        Some(hit::DownHit::Control(h)) if h.control == hit::Control::Scrim => {}
                        Some(hit::DownHit::Control(h)) => {
                            if !hit::is_enabled(tree, &h.node) {
                                focused_node = None;
                                focus_visible = false;
                                in_compose = false;
                            } else {
                                if focused_node.as_deref() != Some(h.node.as_str()) {
                                    in_compose = false;
                                }
                                focused_node = Some(h.node);
                                focus_visible = false;
                                if h.control == hit::Control::Slider {
                                    escape_press = true;
                                }
                            }
                        }
                        Some(hit::DownHit::Drag { node, button_target }) => {
                            let next_focus = button_target.map(|_| node);
                            if focused_node != next_focus {
                                in_compose = false;
                            }
                            focused_node = next_focus;
                            focus_visible = false;
                            escape_press = true;
                        }
                        Some(hit::DownHit::TextSelect { .. }) | Some(hit::DownHit::Pointer { .. }) => {
                            focused_node = None;
                            focus_visible = false;
                            in_compose = false;
                        }
                        None => {
                            if *button == PointerButton::Primary {
                                focused_node = None;
                                focus_visible = false;
                                in_compose = false;
                            }
                        }
                    }
                }
                InputEvent::PointerUp { button, .. } => {
                    if active_button == Some(*button) {
                        active_button = None;
                        escape_press = false;
                    }
                }
                InputEvent::PointerCancel => {
                    active_button = None;
                    escape_press = false;
                }
                InputEvent::Focus(false) => {
                    active_button = None;
                    escape_press = false;
                    in_compose = false;
                }
                InputEvent::Compose { text, .. } => {
                    if focused_node.as_deref().is_some_and(can_compose_text_input) {
                        in_compose = !text.is_empty();
                    }
                }
                InputEvent::Key {
                    key: crate::input::Key::Escape,
                    modifiers,
                    repeat,
                } => {
                    if in_compose {
                        continue;
                    }
                    if !(modifiers.ctrl || modifiers.alt || modifiers.meta) {
                        if escape_press {
                            if !repeat {
                                escape_press = false;
                            }
                            continue;
                        }
                        if !repeat && focused_node.as_deref().is_some_and(is_text_input) {
                            focused_node = None;
                            focus_visible = false;
                            in_compose = false;
                        }
                    }
                }
                _ => {}
            }
        }

        focused_node.as_deref().is_some_and(|id| {
            !rendered.hidden_by_host.contains(id) && (focus_visible || is_text_input(id))
        })
    }

    /// Whether a wheel event at logical `(x, y)` with delta `(dx, dy)` would be consumed by Thing
    /// (`on_wheel` handler, visible `SessionOverlay`, or a scrollable ancestor with remaining
    /// travel in `(dx, dy)` direction). Returns `false` at scroll boundaries so passthrough hosts
    /// can hand camera zoom back to the underlying 3D viewport.
    pub fn wants_wheel_delta(&self, x: f32, y: f32, dx: f32, dy: f32) -> bool {
        if !self.last_drawn {
            return false;
        }
        let (Some(shown), Some((drawn_tree, laid, rendered))) = (&self.shown, &self.last) else {
            return false;
        };
        let Some(tree) = drawn_tree.as_ref().or_else(|| self.binder.tree(shown.key.as_str())) else {
            return false;
        };
        let k = device_scale(self.last_scale);
        hit::wants_wheel_delta(
            rendered,
            laid,
            tree,
            &self.theme,
            &self.scroll,
            k,
            (x, y),
            dx,
            dy,
            self.input.session(),
        )
    }

    pub fn frame(&mut self, input: FrameInput, ports: Ports<'_>) -> FrameOutput {
        let FrameInput { now, viewport, scale, events } = input;
        let port = ports.state;
        // Input is judged entirely against the frame the user saw: its geometry and the values bound
        // into it. Nothing of this frame (the surface it switches to, the provider updates it drains,
        // the tree it binds) is in place yet, so no event reads a world the user did not look at.
        let scroll_before = self.scroll.clone();
        let (routed, clipboard) = self.route(&events, scale, now, ports.ids, port);
        let mut changes = Vec::new();
        if self.wanted != self.shown {
            self.switch(port, &mut changes);
        }
        changes.extend(port.drain());

        let mut diagnostics = std::mem::take(&mut self.notes);
        diagnostics.extend(routed);
        let mut effects = Vec::new();
        let mut rebound = false;
        for change in &changes {
            let intake = self.resolver.apply(change, port, &mut self.ledger);
            diagnostics.extend(intake.diagnostics);
            for (key, replaced) in intake.changed {
                if replaced {
                    if let Some(tree) = self.resolver.tree(&key).cloned() {
                        let bound = self.binder.bind(tree, port, &mut self.ledger);
                        rebound |= !bound.dirty.is_empty();
                        if self.shown.as_ref().is_some_and(|s| s.key.as_str() == key) {
                            self.layout_dirty = true;
                            self.bound_generation = self.bound_generation.wrapping_add(1);
                            self.tooltip_bound_generation = self.tooltip_bound_generation.wrapping_add(1);
                        }
                        diagnostics.extend(bound.diagnostics);
                    }
                } else {
                    self.binder.forget(&key, port, &mut self.ledger);
                    self.commands.forget(&key, port, &mut self.ledger);
                    if self.shown.as_ref().is_some_and(|s| s.key.as_str() == key) {
                        self.input.drop_press_silently(Some(&key), &mut self.drafts, &mut self.commands);
                        self.input.clear_focus(&key, &mut self.drafts);
                        self.input.clear_session();
                        self.input.clear_visual_state();
                        self.scroll = ScrollOffsets::default();
                        self.layout_dirty = true;
                        self.bound_generation = self.bound_generation.wrapping_add(1);
                        self.tooltip_bound_generation = self.tooltip_bound_generation.wrapping_add(1);
                        self.tooltip_cache = None;
                    }
                    self.drafts.retain(&key, &HashSet::new());
                }
            }
            let applied = self.binder.apply(change, port, &mut self.ledger);
            rebound |= !applied.dirty.is_empty();
            if let Some(shown) = &self.shown {
                if applied.needs_layout.contains(shown.key.as_str()) {
                    self.layout_dirty = true;
                    self.bound_generation = self.bound_generation.wrapping_add(1);
                }
                if applied.dirty.contains_key(shown.key.as_str()) {
                    self.reconcile_dirty = true;
                    self.bound_generation = self.bound_generation.wrapping_add(1);
                }
                if applied.tooltip_dirty {
                    self.tooltip_bound_generation = self.tooltip_bound_generation.wrapping_add(1);
                }
            }
            diagnostics.extend(applied.diagnostics);
            let binder = &self.binder;
            let answered = self.commands.apply(change, now, &|key| binder.tree(key), &mut self.drafts, port, &mut self.ledger);
            diagnostics.extend(answered.diagnostics);
            effects.extend(answered.effects);
        }
        if rebound {
            self.retain_drafts();
        }
        for resume in std::mem::take(&mut self.held) {
            match self.binder.tree(&resume.surface_key) {
                Some(tree) => {
                    let said = self.commands.resume(&resume, tree, &self.drafts, now, ports.ids, port, &mut self.ledger);
                    diagnostics.extend(said);
                }
                None => self.held.push(resume),
            }
        }
        // Results of this frame are applied above, before the deadline is judged: a late result that was
        // already queued wins over the timeout.
        diagnostics.extend(self.commands.tick(now, port, &mut self.ledger));

        let (ir, ime, drawn_fresh) = self.draw(viewport, scale, now, &scroll_before, &mut diagnostics);
        if drawn_fresh
            && let (Some(shown), Some((drawn_tree, laid, rendered))) = (&self.shown, &self.last)
            && let Some(shown_tree) = drawn_tree.as_ref().or_else(|| self.binder.tree(shown.key.as_str()))
        {
            let k = device_scale(self.last_scale);
            let line = self.body_line();
            let scroll = &self.scroll;
            let session = self.input.session();
            let theme = &self.theme;
            let flushed = self.commands.flush_pending(
                shown_tree,
                rendered,
                &self.drafts,
                now,
                ports.ids,
                port,
                &mut self.ledger,
                |at| hit::pointer_hit(rendered, laid, shown_tree, theme, k, at, session),
                |at, dx, dy, unit, laid_id| {
                    hit::wheel_hits_node(rendered, laid, shown_tree, theme, scroll, k, line, at, dx, dy, unit, laid_id, session)
                },
            );
            diagnostics.extend(flushed);
        }
        let next_wake = match (self.commands.next_deadline(), self.input.tooltip_wake(now)) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        FrameOutput {
            ir,
            diagnostics,
            next_wake,
            outbound: self.commands.take_outbound(),
            effects,
            ime,
            clipboard,
        }
    }

    /// The host's semantic activation: the user, or an accessibility action or an automation acting for
    /// them, activated a node of the shown surface. It is the one primitive every input path ends in (pointer and
    /// keyboard routes arrive here too). The invocation it mints is in the next
    /// frame's `outbound`; a refusal (see `Commands::activate`) is said in that frame's `diagnostics`.
    pub fn activate(&mut self, act: Activation, now: Timestamp, ports: Ports<'_>) {
        let Some(tree) = self.shown.as_ref().and_then(|shown| self.binder.tree(shown.key.as_str())) else {
            let node = Some(act.node);
            self.notes.push(Diagnostic { code: Code::ActivationRefused, surface: String::new(), node, detail: "no surface is shown".into() });
            return;
        };
        let said = self.commands.activate(act, tree, &mut self.drafts, now, ports.ids, ports.state, &mut self.ledger);
        self.notes.extend(said);
    }

    /// Answer the command waiting on confirmation (`confirming`). The host shows the question and calls
    /// this with the user's answer; accepting mints with the captures taken at the activation.
    pub fn confirm(&mut self, accept: bool, now: Timestamp, ports: Ports<'_>) {
        self.commands.confirm(accept, now, ports.ids, ports.state, &mut self.ledger);
    }

    /// The command waiting for the user's yes or no, for the host to ask.
    pub fn confirming(&self) -> Option<&Confirming> {
        self.commands.confirming()
    }

    /// Run the command an `OpenExternal` effect named, once the external step has returned. The host
    /// holds the `Resume` across the navigation and hands it back here; the command is minted, or asks
    /// for confirmation, like an activation. A resume handed over before its surface has bound is held and
    /// runs at the first bind; one whose surface is left first is dropped and said. Any other refusal is
    /// said in the next frame's `diagnostics`.
    pub fn resume(&mut self, resume: &Resume, now: Timestamp, ports: Ports<'_>) {
        let Some(tree) = self.binder.tree(&resume.surface_key) else {
            self.held.push(resume.clone());
            return;
        };
        let said = self.commands.resume(resume, tree, &self.drafts, now, ports.ids, ports.state, &mut self.ledger);
        self.notes.extend(said);
    }

    fn body_line(&self) -> f32 {
        self.theme.text.get("body").or_else(|| self.theme.text.get("thing.text")).map_or(16.0, |style| style.size)
    }

    fn route(&mut self, events: &[InputEvent], scale: f32, now: Timestamp, ids: &mut dyn IdSource, port: &mut dyn StatePort) -> (Vec<Diagnostic>, Option<String>) {
        let mut said = Vec::new();
        let mut clipboard = None;
        self.input.track_pointer(events);
        let (Some(shown), Some((drawn_tree, laid, rendered))) = (&self.shown, &self.last) else { return (said, clipboard) };
        let Some(tree) = drawn_tree.as_ref().or_else(|| self.binder.tree(shown.key.as_str())) else { return (said, clipboard) };
        let line = self.body_line();
        let seen = Seen { rendered, laid, tree, scale, line, scrollbar: self.theme.scrollbar, theme: &self.theme };
        let mut owners = Owners {
            commands: &mut self.commands,
            drafts: &mut self.drafts,
            scroll: &mut self.scroll,
            ids,
            port,
            ledger: &mut self.ledger,
            measure: self.measure.as_mut(),
            clipboard: &mut clipboard,
        };
        let floor = hit::modal_floor(laid, &tree.index(), &rendered.hidden_by_host);
        for event in events {
            let session_visible = self.input.session().is_some_and(|s| {
                !rendered.hidden_by_host.contains(&s.owner)
                    && !rendered.hidden_by_host.contains(&s.overlay_id())
            });
            let session_hidden = self.input.session().is_some() && !session_visible;
            let block_modal_or_session = session_visible || floor > 0;
            let focus_hidden = !block_modal_or_session
                && (session_hidden
                    || self
                        .input
                        .focus_view()
                        .is_some_and(|fv| rendered.hidden_by_host.contains(fv.node)));
            let allow_tab = matches!(
                event,
                InputEvent::Key { key: crate::input::Key::Tab, modifiers, .. }
                    if !modifiers.ctrl && !modifiers.alt && !modifiers.meta
            );
            if focus_hidden
                && !allow_tab
                && matches!(
                    event,
                    InputEvent::Key { .. } | InputEvent::Text(_) | InputEvent::Compose { .. }
                )
            {
                continue;
            }
            said.extend(self.input.event(event, &seen, &mut owners, now));
        }
        (said, clipboard)
    }

    /// Drop the drafts of nodes the shown surface no longer has.
    fn retain_drafts(&mut self) {
        let Some(shown) = &self.shown else { return };
        let key = shown.key.as_str();
        let live: HashSet<_> = match self.binder.tree(key) {
            Some(tree) => tree.index().keys().map(|id| (*id).clone()).collect(),
            None => HashSet::new(),
        };
        self.drafts.retain(key, &live);
    }

    /// Leave the surface shown and take the one wanted: the interest is held before the one read,
    /// and what the read finds enters as a change like any republish.
    fn switch(&mut self, port: &mut dyn StatePort, changes: &mut Vec<Change>) {
        // A resume is for the surface it names: leaving for another one forgets it.
        let wanted = self.wanted.as_ref().map(|address| address.key.as_str().to_string());
        if wanted.as_deref() != self.host_transforms_surface.as_deref() {
            self.host_transforms.clear();
            self.host_transforms_surface = None;
        }
        for resume in std::mem::take(&mut self.held) {
            if wanted.as_deref() == Some(resume.surface_key.as_str()) {
                self.held.push(resume);
            } else {
                let detail = "the surface was left before it bound; the resume is dropped";
                self.notes.push(Diagnostic { code: Code::ActivationRefused, surface: resume.surface_key, node: Some(resume.source), detail: detail.into() });
            }
        }
        if let Some(old) = self.shown.take() {
            self.input.drop_press_silently(Some(old.key.as_str()), &mut self.drafts, &mut self.commands);
            self.input.clear_focus(old.key.as_str(), &mut self.drafts);
            self.input.clear_session();
            self.input.clear_visual_state();
            self.resolver.forget(old.key.as_str(), port, &mut self.ledger);
            self.binder.forget(old.key.as_str(), port, &mut self.ledger);
            self.commands.forget(old.key.as_str(), port, &mut self.ledger);
            self.ledger.release(port, &Interest::Record(old));
            self.scroll = ScrollOffsets::default();
            self.last = None;
            self.last_viewport = None;
            self.last_session = None;
            self.layout_dirty = true;
            self.bound_generation = self.bound_generation.wrapping_add(1);
            self.tooltip_bound_generation = self.tooltip_bound_generation.wrapping_add(1);
            self.tooltip_cache = None;
            self.last_drawn = false;
        }
        if let Some(new) = self.wanted.clone() {
            self.ledger.hold(port, &Interest::Record(new.clone()));
            match port.read(&new) {
                Lookup::Present(entry) => changes.push(Change::Upsert(entry)),
                Lookup::Refused(refusal) => changes.push(Change::Refused(refusal)),
                Lookup::Absent => {}
            }
        }
        self.shown = self.wanted.clone();
        self.layout_dirty = true;
    }

    fn draw(&mut self, viewport: (f32, f32), scale: f32, now: Timestamp, scroll_before: &ScrollOffsets, diagnostics: &mut Vec<Diagnostic>) -> (RenderIr, Option<ImeRequest>, bool) {
        let Some(address) = &self.shown else {
            self.last = None;
            self.last_drawn = false;
            self.layout_dirty = true;
            return (RenderIr::default(), None, false);
        };
        let Some(bound) = self.binder.tree(address.key.as_str()) else {
            self.last = None;
            self.last_drawn = false;
            self.layout_dirty = true;
            return (RenderIr::default(), None, false);
        };
        if let Some(session) = self.input.session()
            && bound.locate(&session.owner).is_none()
        {
            self.input.clear_session();
        }
        let surface_key = address.key.as_str();
        let active_host_transforms = (self.host_transforms_surface.as_deref() == Some(surface_key)
            && !self.host_transforms.is_empty())
        .then_some(&self.host_transforms);
        let session_changed = self.input.session() != self.last_session.as_ref();
        let need_layout = self.layout_dirty
            || !self.last_drawn
            || self.last.is_none()
            || self.last_viewport != Some(viewport)
            || self.last_scale != scale
            || session_changed;

        let (drawn_tree, laid) = if need_layout {
            let mut spliced = None;
            if let Some(session) = self.input.session() {
                let room_below = self.last.as_ref().and_then(|(_, _, rendered)| {
                    rendered.placed.iter().find(|p| p.id == session.owner).map(|p| {
                        let y = crate::render::transform_rect_aabb(p.rect, p.local_to_screen)
                            .map_or(p.rect.y, |r| r.y);
                        (viewport.1 - y.max(0.0)).max(0.0)
                    })
                });
                let (overlay, texts) = session.build_overlay_in(room_below);
                match bound.with_overlay(overlay, texts) {
                    Ok(with) => spliced = Some(with),
                    Err(colliding) => {
                        self.input.clear_session();
                        diagnostics.push(Diagnostic {
                            code: Code::DuplicateNodeId,
                            surface: address.key.as_str().to_string(),
                            node: Some(colliding),
                            detail: "session overlay node id collides with surface tree".into(),
                        });
                    }
                }
            }
            let frame = LayoutFrame { viewport, scale };
            loop {
                let candidate = spliced.as_ref().unwrap_or(bound);
                self.layout_count += 1;
                match layout(candidate, &frame, self.measure.as_mut()) {
                    Ok(laid) => {
                        let hidden_set = crate::render::compute_hidden_by_host_set(
                            &laid,
                            candidate,
                            active_host_transforms,
                        );
                        self.input.reconcile(
                            candidate,
                            &laid,
                            &mut self.scroll,
                            &mut self.drafts,
                            &mut self.commands,
                            &hidden_set,
                        );
                        if spliced.is_some() && self.input.session().is_none() {
                            spliced = None;
                            continue;
                        }
                        break (spliced, laid);
                    }
                    Err(LayoutError::OutOfRange(diagnostic)) => {
                        diagnostics.push(diagnostic);
                        self.layout_dirty = true;
                        self.last_drawn = self.last.is_some();
                        return (self.last.as_ref().map(|(_, _, rendered)| rendered.ir.clone()).unwrap_or_default(), None, false);
                    }
                    // The host's room, not a document fault: nothing is drawn and the last good frame stays.
                    Err(LayoutError::Frame(_)) => {
                        self.layout_dirty = true;
                        self.last_drawn = false;
                        return (RenderIr::default(), None, false);
                    }
                }
            }
        } else {
            let (mut drawn_tree, mut laid, prev_rendered) = self.last.take().expect("last is Some when !need_layout");
            let had_overlay = drawn_tree.is_some();
            if self.reconcile_dirty
                && let (Some(mut old), Some(session)) = (drawn_tree.take(), self.input.session())
                && let Some(overlay) = old.take_session_overlay()
            {
                match bound.with_overlay(overlay, session.overlay_texts()) {
                    Ok(with) => drawn_tree = Some(with),
                    Err(colliding) => {
                        self.input.clear_session();
                        diagnostics.push(Diagnostic {
                            code: Code::DuplicateNodeId,
                            surface: address.key.as_str().to_string(),
                            node: Some(colliding),
                            detail: "session overlay node id collides with surface tree".into(),
                        });
                    }
                }
            }
            if self.reconcile_dirty || self.input.needs_reconcile() {
                let candidate = drawn_tree.as_ref().unwrap_or(bound);
                let hidden_set = crate::render::compute_hidden_by_host_set(
                    &laid,
                    candidate,
                    active_host_transforms,
                );
                self.input.reconcile(
                    candidate,
                    &laid,
                    &mut self.scroll,
                    &mut self.drafts,
                    &mut self.commands,
                    &hidden_set,
                );
            }
            if had_overlay && self.input.session().is_none() {
                drawn_tree = None;
                let frame = LayoutFrame { viewport, scale };
                self.layout_count += 1;
                match layout(bound, &frame, self.measure.as_mut()) {
                    Ok(clean_laid) => {
                        let hidden_set = crate::render::compute_hidden_by_host_set(
                            &clean_laid,
                            bound,
                            active_host_transforms,
                        );
                        self.input.reconcile(
                            bound,
                            &clean_laid,
                            &mut self.scroll,
                            &mut self.drafts,
                            &mut self.commands,
                            &hidden_set,
                        );
                        laid = clean_laid;
                    }
                    Err(LayoutError::OutOfRange(diagnostic)) => {
                        diagnostics.push(diagnostic);
                        self.layout_dirty = true;
                        let ir = prev_rendered.ir.clone();
                        self.last = Some((None, laid, prev_rendered));
                        self.last_drawn = true;
                        return (ir, None, false);
                    }
                    Err(LayoutError::Frame(_)) => {
                        self.layout_dirty = true;
                        self.last_drawn = false;
                        return (RenderIr::default(), None, false);
                    }
                }
            }
            (drawn_tree, laid)
        };

        let active = drawn_tree.as_ref().unwrap_or(bound);
        let states = self.commands.view(address.key.as_str());
        let mut tooltip = self.input.active_tooltip(active, now);
        if let Some(TooltipView::Node { anchor, node }) = tooltip {
            let cache_hit = self.tooltip_cache.as_ref().is_some_and(|c| {
                c.surface_key == surface_key
                    && c.node_id == anchor
                    && c.viewport.0.to_bits() == viewport.0.to_bits()
                    && c.viewport.1.to_bits() == viewport.1.to_bits()
                    && c.scale.to_bits() == scale.to_bits()
                    && c.bound_generation == self.tooltip_bound_generation
            });
            if !cache_hit {
                self.tooltip_layout_count += 1;
                let frame = LayoutFrame { viewport, scale };
                match crate::layout::layout_tooltip(active, node, &frame, self.measure.as_mut()) {
                    Ok(tip_laid) => {
                        self.tooltip_cache = Some(TooltipLayoutCache {
                            surface_key: surface_key.to_string(),
                            node_id: anchor.to_string(),
                            viewport,
                            scale,
                            bound_generation: self.tooltip_bound_generation,
                            laid: tip_laid,
                        });
                    }
                    Err(LayoutError::OutOfRange(diag)) => {
                        diagnostics.push(diag);
                        self.tooltip_cache = None;
                        tooltip = None;
                    }
                    Err(LayoutError::Frame(_)) => {
                        self.tooltip_cache = None;
                        tooltip = None;
                    }
                }
            }
        }
        let tooltip_laid = if matches!(tooltip, Some(TooltipView::Node { .. })) {
            self.tooltip_cache.as_ref().map(|c| &c.laid)
        } else {
            None
        };
        let tooltip_anchor_x = tooltip.and_then(|_| self.input.tooltip_anchor_x());
        macro_rules! build_session {
            () => {
                Session::new(&self.drafts, &states)
                    .with_focus(self.input.focus_view())
                    .with_hovered(self.input.hovered_nodes())
                    .with_drag_over(self.input.drag_over_nodes())
                    .with_dragging(self.input.dragging_node())
                    .with_pressed(self.input.pressed_node())
                    .with_tooltip(tooltip)
                    .with_tooltip_laid(tooltip_laid)
                    .with_tooltip_anchor_x(tooltip_anchor_x)
                    .with_drag_ghost(self.input.drag_ghost_view())
                    .with_host_transforms(active_host_transforms)
                    .with_text_selection(self.input.text_selection_view())
            };
        }
        let session = build_session!();
        let input = RenderInput { scale, viewport, scroll: &self.scroll, theme: &self.theme, session };
        let mut rendered = render(active, &laid, &input, self.measure.as_mut());
        if &self.scroll != scroll_before && self.input.pointer_at().is_some() {
            let prev_hovered_empty = self.input.hovered_nodes().is_empty();
            self.input.refresh_hover_after_scroll(&rendered, &laid, active, &self.theme, device_scale(scale));
            if !prev_hovered_empty || !self.input.hovered_nodes().is_empty() {
                let session = build_session!();
                let input = RenderInput { scale, viewport, scroll: &self.scroll, theme: &self.theme, session };
                rendered = render(active, &laid, &input, self.measure.as_mut());
            }
        }
        let (changed, ime) = edit::reconcile_views(
            active,
            &rendered,
            &mut self.drafts,
            self.input.focus_view(),
            scale,
            self.measure.as_mut(),
        );
        if changed {
            let session = build_session!();
            let input = RenderInput { scale, viewport, scroll: &self.scroll, theme: &self.theme, session };
            rendered = render(active, &laid, &input, self.measure.as_mut());
        }
        let ime = if ime
            .as_ref()
            .is_some_and(|req| rendered.hidden_by_host.contains(&req.node))
        {
            None
        } else {
            ime
        };
        diagnostics.extend(rendered.diagnostics.iter().cloned());
        let ir = rendered.ir.clone();
        self.last = Some((drawn_tree, laid, rendered));
        self.last_viewport = Some(viewport);
        self.last_scale = scale;
        self.last_session = self.input.session().cloned();
        self.layout_dirty = false;
        self.reconcile_dirty = false;
        self.last_drawn = true;
        (ir, ime, true)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use thing_contract::*;
    use thing_testkit::build::*;

    use super::*;
    use crate::input::{InputEvent, Key, PointerButton, SessionOverlay};
    use crate::layout::{Constraint, Leaf, TextLayout, TextRequest};
    use crate::port::{Entry, Prefix, Record, StateValue, SubscriptionId};

    const PROVIDER: &str = "provider.frame.session";

    #[derive(Default)]
    struct Port {
        records: HashMap<Address, Entry>,
        queue: Vec<Change>,
        subs: u64,
    }

    impl Port {
        fn put_surface(&mut self, doc: &SurfaceDocument) {
            let addr = Address {
                provider: doc.provider_id.clone(),
                schema: SurfaceDocument::SCHEMA_NAME.into(),
                key: doc.record_key(),
            };
            self.records.insert(addr.clone(), Entry { address: addr, record: Record::Surface(doc.clone()) });
        }

        fn push_surface(&mut self, doc: &SurfaceDocument) {
            self.put_surface(doc);
            let addr = Address {
                provider: doc.provider_id.clone(),
                schema: SurfaceDocument::SCHEMA_NAME.into(),
                key: doc.record_key(),
            };
            self.queue.push(Change::Upsert(Entry { address: addr, record: Record::Surface(doc.clone()) }));
        }

        fn put_flag(&mut self, key: &str, field: &str, value: bool) {
            let addr = Address {
                provider: PROVIDER.into(),
                schema: "gamecult.thing3.test.flag.v1".into(),
                key: key.into(),
            };
            let entry = Entry {
                address: addr.clone(),
                record: Record::State {
                    schema: addr.schema.clone(),
                    value: StateValue::Record(vec![(field.into(), StateValue::Bool(value))]),
                },
            };
            self.records.insert(addr, entry.clone());
            self.queue.push(Change::Upsert(entry));
        }
    }

    impl StatePort for Port {
        fn read(&self, address: &Address) -> Lookup {
            self.records.get(address).map_or(Lookup::Absent, |e| Lookup::Present(e.clone()))
        }

        fn list(&self, prefix: &Prefix) -> Vec<Lookup> {
            self.records
                .values()
                .filter(|e| prefix.matches(&e.address))
                .cloned()
                .map(Lookup::Present)
                .collect()
        }

        fn subscribe(&mut self, _: Interest) -> SubscriptionId {
            self.subs += 1;
            SubscriptionId(self.subs)
        }

        fn unsubscribe(&mut self, _: SubscriptionId) {}

        fn drain(&mut self) -> Vec<Change> {
            std::mem::take(&mut self.queue)
        }
    }

    #[derive(Default)]
    struct Counter(u128);

    impl IdSource for Counter {
        fn fill(&mut self, bytes: &mut [u8; 16]) {
            self.0 += 1;
            *bytes = self.0.to_be_bytes();
        }
    }

    struct StubMeasure;

    impl Measure for StubMeasure {
        fn measure(&mut self, leaf: &Leaf, _: Constraint) -> (f32, f32) {
            match leaf {
                Leaf::Select { .. } => (160.0, 24.0),
                Leaf::Text { content, .. } => match content {
                    crate::bind::Bound::Text(s) => (s.chars().count() as f32 * 8.0, 16.0),
                    _ => (0.0, 16.0),
                },
                Leaf::Toggle { .. } => (40.0, 20.0),
                Leaf::Slider { .. } => (160.0, 20.0),
                Leaf::TextInput { .. } => (200.0, 24.0),
                Leaf::Image { .. } => (0.0, 0.0),
            }
        }

        fn text(&mut self, _: &TextRequest, _: f32) -> TextLayout {
            TextLayout { lines: vec![] }
        }
    }

    fn select_node(id: &str, visible: ValBool) -> Node {
        Node::Select(SelectNode {
            common: NodeCommon {
                id: id.into(),
                visible,
                opacity: lit_opacity(1.0),
                a11y_label: None,
                tooltip: None,
                hit_mode: thing_contract::HitMode::Auto,
                cursor: CursorIcon::Default,
                states: None,
                translate: None,
                z_order: None,
                drag: None,
                selected: None,
                style_class: None,
            },
            options: OptionList::Literal(LiteralOptions {
                options: vec![
                    SelectOption { value: "a".into(), label: "Alpha".into() },
                    SelectOption { value: "b".into(), label: "Beta".into() },
                ],
            }),
            value: record_bind(path(&["Choice"]), None),
            on_change: command("choose"),
            enabled: None,
        })
    }

    fn flag_bind(key: &str, field: &str) -> ValBool {
        ValBool::Bind(Bind {
            source: StateSource::Record(StateRef {
                provider: Some(PROVIDER.into()),
                schema: "gamecult.thing3.test.flag.v1".into(),
                key: key.into(),
            }),
            member: path(&[field]),
            format: None,
            transform: None,
        })
    }

    fn doc(label: &str, version: i64, root: Node, commands: Vec<CommandDecl>) -> SurfaceDocument {
        SurfaceDocument {
            provider_id: PROVIDER.into(),
            label: seg(label),
            version: ver(version),
            title: "session-frame".into(),
            root,
            commands,
            shortcuts: vec![],
            styles: None,
        }
    }

    fn decl(id: &str) -> CommandDecl {
        CommandDecl {
            id: id.into(),
            payload_schema: format!("gamecult.thing3.test.{id}.v1"),
            captures: vec![],
            confirm: None,
        }
    }

    fn button(id: &str, cmd: &str) -> Node {
        Node::Button(ButtonNode {
            common: common(id),
            content: vec![text(&format!("{id}-txt"), id)],
            on_activate: command(cmd),
            enabled: lit_bool(true),
            active: None,
            tooltip_node: None,
            arg: None,
        })
    }

    fn frame_in(events: Vec<InputEvent>) -> FrameInput {
        FrameInput { now: Timestamp(1), viewport: (400.0, 320.0), scale: 1.0, events }
    }

    #[test]
    fn session_overlay_seen_is_drawn_and_switch_clears_state() {
        let doc_a = doc(
            "a",
            1,
            boxed("root", vec![select_node("pick", lit_bool(true)), button("other", "other")]),
            vec![decl("choose"), decl("other")],
        );
        let doc_b = doc("b", 1, boxed("root-b", vec![button("b-btn", "other")]), vec![decl("other")]);
        let mut port = Port::default();
        port.put_surface(&doc_a);
        port.put_surface(&doc_b);

        let mut core = Core::new(Config::new("renderer.test"), Box::new(StubMeasure));
        let mut ids = Counter::default();
        core.show(doc_a.provider_id.clone(), doc_a.record_key());
        core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });

        // With no session overlay open, Core.last stores None for the spliced tree.
        assert!(core.last.as_ref().expect("drawn").0.is_none());

        // Open session overlay and draw: Core.last holds Some(spliced).
        core.input.open_session(SessionOverlay::select(nid("pick"), vec![("a".into(), "Alpha".into()), ("b".into(), "Beta".into())]));
        core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        let (spliced, _, rendered) = core.last.as_ref().expect("drawn");
        assert!(spliced.is_some());
        let row0 = rendered.placed.iter().find(|p| p.id.as_str() == "pick/session/2").expect("row 0 placed").rect;
        let click_at = (row0.x + row0.w * 0.5, row0.y + row0.h * 0.5);

        // Replace the binder's tree on port (removing "pick") and click row 0 in the same frame:
        // route() reads Core.last's drawn spliced tree, so the click still hits row 0 and fires "choose".
        let doc_a_v2 = doc("a", 2, boxed("root", vec![button("only", "other")]), vec![decl("other")]);
        port.push_surface(&doc_a_v2);
        let out = core.frame(
            frame_in(vec![
                InputEvent::PointerDown { at: click_at, button: PointerButton::Primary, modifiers: Default::default() },
                InputEvent::PointerUp { at: click_at, button: PointerButton::Primary, modifiers: Default::default() },
            ]),
            Ports { state: &mut port, ids: &mut ids },
        );
        assert_eq!(out.outbound.len(), 1);
        assert_eq!(out.outbound[0].command, "choose");
        assert!(core.input.session().is_none());
        assert!(core.last.as_ref().expect("drawn").0.is_none());

        // Surface switch clears Input.session and leaves no state behind.
        let doc_a_v3 = doc("a", 3, boxed("root", vec![select_node("pick", lit_bool(true))]), vec![decl("choose")]);
        port.push_surface(&doc_a_v3);
        core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        core.input.open_session(SessionOverlay::select(nid("pick"), vec![("a".into(), "Alpha".into())]));
        core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        assert!(core.input.session().is_some());

        core.show(doc_b.provider_id.clone(), doc_b.record_key());
        core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        assert!(core.input.session().is_none());
        assert!(core.last.as_ref().expect("drawn").0.is_none());
    }

    #[test]
    fn session_overlay_duplicate_node_id_emits_once_and_leaves_document_untouched() {
        let colliding = boxed("root", vec![select_node("pick", lit_bool(true)), button("pick/session/1", "other")]);
        let doc_a = doc("dup", 1, colliding, vec![decl("choose"), decl("other")]);
        let mut port = Port::default();
        port.put_surface(&doc_a);

        let mut core = Core::new(Config::new("renderer.test"), Box::new(StubMeasure));
        let mut ids = Counter::default();
        core.show(doc_a.provider_id.clone(), doc_a.record_key());
        core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });

        core.input.open_session(SessionOverlay::select(nid("pick"), vec![("a".into(), "Alpha".into())]));
        let out1 = core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        assert_eq!(out1.diagnostics.len(), 1);
        assert_eq!(out1.diagnostics[0].code, Code::DuplicateNodeId);
        assert_eq!(out1.diagnostics[0].node, Some(nid("pick/session/1")));
        assert!(core.input.session().is_none());
        assert!(core.last.as_ref().expect("drawn").0.is_none());
        assert!(core.last.as_ref().unwrap().2.placed.iter().any(|p| p.id.as_str() == "pick/session/1"));

        // Second frame does not repeat DuplicateNodeId.
        let out2 = core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        assert!(out2.diagnostics.is_empty(), "{:?}", out2.diagnostics);
    }

    #[test]
    fn session_overlay_closes_cleanly_on_modal_trap_owner_hide_and_owner_leave() {
        let modal = Node::Overlay(OverlayNode {
            common: NodeCommon {
                id: nid("modal"),
                visible: flag_bind("modal", "Open"),
                opacity: lit_opacity(1.0),
                a11y_label: None,
                tooltip: None,
                hit_mode: thing_contract::HitMode::Auto,
                cursor: CursorIcon::Default,
                states: None,
                translate: None,
                z_order: None,
                drag: None,
                selected: None,
                style_class: None,
            },
            anchor: Anchor::Viewport,
            modal: true,
            dismiss: command("dismiss"),
            children: vec![button("in-modal", "other")],
        });
        let root = boxed("root", vec![select_node("pick", flag_bind("pick", "Show")), modal]);
        let doc_a = doc("life", 1, root, vec![decl("choose"), decl("other"), decl("dismiss")]);
        let mut port = Port::default();
        port.put_surface(&doc_a);
        port.put_flag("modal", "Open", false);
        port.put_flag("pick", "Show", true);

        let mut core = Core::new(Config::new("renderer.test"), Box::new(StubMeasure));
        let mut ids = Counter::default();
        core.show(doc_a.provider_id.clone(), doc_a.record_key());
        core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });

        // 1. Modal opens and traps owner: session closes cleanly without OverlayAnchorMissing or dead overlay.
        core.input.open_session(SessionOverlay::select(nid("pick"), vec![("a".into(), "Alpha".into())]));
        let out_open = core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        assert!(out_open.diagnostics.is_empty());
        assert!(core.last.as_ref().unwrap().0.is_some());

        port.put_flag("modal", "Open", true);
        let out_trap = core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        assert!(out_trap.diagnostics.is_empty(), "{:?}", out_trap.diagnostics);
        assert!(core.input.session().is_none());
        assert!(core.last.as_ref().unwrap().0.is_none());
        assert!(!core.last.as_ref().unwrap().2.placed.iter().any(|p| p.id.as_str().contains("/session/")));

        // 2. Owner hides while session is open: closes cleanly with no OverlayAnchorMissing.
        port.put_flag("modal", "Open", false);
        core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        core.input.open_session(SessionOverlay::select(nid("pick"), vec![("a".into(), "Alpha".into())]));
        core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        assert!(core.input.session().is_some());

        port.put_flag("pick", "Show", false);
        let out_hide = core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        assert!(out_hide.diagnostics.is_empty(), "{:?}", out_hide.diagnostics);
        assert!(core.input.session().is_none());
        assert!(core.last.as_ref().unwrap().0.is_none());

        // 3. Owner leaves the tree while session is open: closes cleanly before with_overlay.
        port.put_flag("pick", "Show", true);
        core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        core.input.open_session(SessionOverlay::select(nid("pick"), vec![("a".into(), "Alpha".into())]));
        core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        assert!(core.input.session().is_some());

        let doc_v2 = doc("life", 2, boxed("root", vec![button("alone", "other")]), vec![decl("other")]);
        port.push_surface(&doc_v2);
        let out_leave = core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        assert!(out_leave.diagnostics.is_empty(), "{:?}", out_leave.diagnostics);
        assert!(core.input.session().is_none());
        assert!(core.last.as_ref().unwrap().0.is_none());
    }

    #[test]
    fn clear_focus_preserves_traps_and_reset_drafts_purges_before_frame() {
        let modal = Node::Overlay(OverlayNode {
            common: NodeCommon {
                id: nid("modal"),
                visible: flag_bind("modal", "Open"),
                opacity: lit_opacity(1.0),
                a11y_label: None,
                tooltip: None,
                hit_mode: thing_contract::HitMode::Auto,
                cursor: CursorIcon::Default,
                states: None,
                translate: None,
                z_order: None,
                drag: None,
                selected: None,
                style_class: None,
            },
            anchor: Anchor::Viewport,
            modal: true,
            dismiss: command("dismiss"),
            children: vec![button("in-modal", "other")],
        });
        let ti = Node::TextInput(TextInputNode {
            common: common("ti"),
            multiline: false,
            input_kind: InputKind::Text,
            placeholder: lit_text(""),
            initial: lit_text("hello"),
            submit: command("other"),
            on_change: None,
            enabled: None,
            read_only: None,
            max_length: None,
        });
        let doc_a = doc(
            "unit-a",
            1,
            boxed("root", vec![ti, button("opener", "other"), modal]),
            vec![decl("other"), decl("dismiss")],
        );
        let mut port = Port::default();
        port.put_surface(&doc_a);
        port.put_flag("modal", "Open", false);

        let mut core = Core::new(Config::new("renderer.test"), Box::new(StubMeasure));
        let mut ids = Counter::default();
        core.show(doc_a.provider_id.clone(), doc_a.record_key());
        core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });

        // Focus opener, then open modal -> Focus.traps records (modal, Some(opener)).
        core.frame(
            frame_in(vec![InputEvent::Key { key: crate::input::Key::Tab, modifiers: Default::default(), repeat: false }]),
            Ports { state: &mut port, ids: &mut ids },
        );
        core.frame(
            frame_in(vec![InputEvent::Key { key: crate::input::Key::Tab, modifiers: Default::default(), repeat: false }]),
            Ports { state: &mut port, ids: &mut ids },
        );
        assert_eq!(core.input.focus_view().map(|f| f.node.clone()), Some(nid("opener")));

        port.put_flag("modal", "Open", true);
        core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        assert_eq!(core.input.focus().traps(), &[(nid("modal"), Some(nid("opener")))]);
        assert_eq!(core.input.focus_view().map(|f| f.node.clone()), Some(nid("in-modal")));

        // clear_focus drops live focus without wiping Focus.traps or order.
        core.clear_focus();
        assert!(core.input.focus_view().is_none());
        assert_eq!(core.input.focus().traps(), &[(nid("modal"), Some(nid("opener")))]);

        // Closing the modal restores saved_opener.
        port.put_flag("modal", "Open", false);
        core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        assert_eq!(core.input.focus_view().map(|f| f.node.clone()), Some(nid("opener")));

        // Type draft on "ti", then verify reset_drafts purges core.drafts immediately before frame().
        core.frame(
            frame_in(vec![InputEvent::Key { key: crate::input::Key::Tab, modifiers: Default::default(), repeat: false }]),
            Ports { state: &mut port, ids: &mut ids },
        );
        core.frame(
            frame_in(vec![InputEvent::Text("!".into())]),
            Ports { state: &mut port, ids: &mut ids },
        );
        assert!(!core.drafts.is_empty());
        core.reset_drafts(Some(&doc_a.record_key()));
        assert!(core.drafts.is_empty(), "reset_drafts must purge drafts immediately before frame()");
        assert_eq!(core.input.focus_view().map(|f| f.node.clone()), Some(nid("ti")));

        // Put a draft on shown surface + a draft on another surface, then clear_surface_with_drafts(true).
        core.frame(
            frame_in(vec![InputEvent::Text("?".into())]),
            Ports { state: &mut port, ids: &mut ids },
        );
        core.drafts.set("other-surface", &nid("x"), InputValue::Text(TextValue { value: "keep".into() }));
        core.clear_surface_with_drafts(true);
        assert_eq!(core.drafts.get(&doc_a.record_key(), &nid("ti")), None);
        assert_eq!(
            core.drafts.get("other-surface", &nid("x")),
            Some(&InputValue::Text(TextValue { value: "keep".into() }))
        );
    }

    #[test]
    fn clear_focus_preserves_and_reset_drafts_drops_queued_cancels_for_scoped_surface() {
        let mut canvas = match boxed("canvas", vec![]) {
            Node::Box(b) => b,
            _ => unreachable!(),
        };
        canvas.on_pointer = Some(command("ptr"));
        let ptr_decl = CommandDecl {
            id: "ptr".into(),
            payload_schema: PointerEventPayload::SCHEMA_NAME.into(),
            captures: vec![],
            confirm: None,
        };
        let doc_a = doc("unit-q", 1, boxed("root", vec![button("go", "other"), Node::Box(canvas)]), vec![decl("other"), ptr_decl]);
        let mut port = Port::default();
        port.put_surface(&doc_a);
        let mut core = Core::new(Config::new("renderer.test"), Box::new(StubMeasure));
        let mut ids = Counter::default();
        core.show(doc_a.provider_id.clone(), doc_a.record_key());
        core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });

        let make_cancel = |surface_key: &str| crate::command::QueuedCancel {
            surface_key: surface_key.to_string(),
            surface_version: ver(1),
            laid_node: nid("canvas"),
            declared_source: nid("canvas"),
            items: vec![],
            command_id: "ptr".into(),
            payload: PointerEventPayload {
                phase: PointerPhase::Cancel,
                button: thing_contract::PointerButton::Primary,
                x: crate::command::fin(0.5),
                y: crate::command::fin(0.5),
                local_x: crate::command::fin(10.0),
                local_y: crate::command::fin(10.0),
                width: crate::command::fin(20.0),
                height: crate::command::fin(20.0),
                modifiers: KeyModifiers::NONE,
                surface_x: crate::command::fin(0.0),
                surface_y: crate::command::fin(0.0),
                over_surface: false,
                target: None,
            },
        };

        // clear_focus preserves queued cancels (e.g. from an earlier clear_focus during Press::Pointer).
        core.commands.queue_cancel(make_cancel(&doc_a.record_key()));
        core.clear_focus();
        let after_blur = core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        assert_eq!(after_blur.outbound.len(), 1, "clear_focus must preserve queued pointer cancels");

        // reset_drafts(Some("other-surface")) must NOT drop shown surface's queued cancel.
        core.commands.queue_cancel(make_cancel(&doc_a.record_key()));
        core.reset_drafts(Some("other-surface"));
        let after_other = core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        assert_eq!(after_other.outbound.len(), 1, "reset_drafts for another surface must keep shown queued cancel");

        // reset_drafts(Some(&shown)) and reset_drafts(None) DO drop shown surface's queued cancels.
        core.commands.queue_cancel(make_cancel(&doc_a.record_key()));
        core.reset_drafts(Some(&doc_a.record_key()));
        let after_reset_shown = core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        assert!(after_reset_shown.outbound.is_empty(), "reset_drafts(Some(shown)) must drop shown queued cancels");

        core.commands.queue_cancel(make_cancel(&doc_a.record_key()));
        core.reset_drafts(None);
        let after_reset_all = core.frame(frame_in(vec![]), Ports { state: &mut port, ids: &mut ids });
        assert!(after_reset_all.outbound.is_empty(), "reset_drafts(None) must drop shown queued cancels");
    }

    #[test]
    fn host_transforms_zero_taffy_relayout_z_order_and_switch_clears() {
        let mut s_box = style();
        s_box.size = size2(px(60.0), px(30.0));
        let a = Node::Box(BoxNode {
            common: common("a"),
            style: s_box.clone(),
            paint: Paint { background: Some(solid(ColorVal::Rgba(rgba_u8(200, 10, 10, 255)))), ..plain_paint() },
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let b = Node::Box(BoxNode {
            common: common("b"),
            style: s_box,
            paint: Paint { background: Some(solid(ColorVal::Rgba(rgba_u8(10, 200, 10, 255)))), ..plain_paint() },
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let mut s_root = style();
        s_root.size = size2(px(200.0), px(200.0));
        let root_a = Node::Box(BoxNode {
            common: common("root-a"),
            style: s_root.clone(),
            paint: plain_paint(),
            role: Role::Group,
            children: vec![a, b],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let doc_a = doc("surf-a", 1, root_a, vec![]);
        let root_b = Node::Box(BoxNode {
            common: common("root-b"),
            style: s_root,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let doc_b = doc("surf-b", 1, root_b, vec![]);

        let mut port = Port::default();
        port.put_surface(&doc_a);
        port.put_surface(&doc_b);
        let mut ids = Counter::default();
        let mut core = Core::new(Config::new("test"), Box::new(StubMeasure));
        core.show(PROVIDER.into(), doc_a.record_key());

        let frame_in = |ms: i64| FrameInput { now: Timestamp(ms), viewport: (200.0, 200.0), scale: 1.0, events: vec![] };
        let _ = core.frame(frame_in(10), Ports { state: &mut port, ids: &mut ids });
        let base_layouts = core.layout_count();
        assert_eq!(base_layouts, 1);

        // 100 calls to set_node_transforms + frame() must trigger ZERO additional Taffy layouts.
        for i in 0..100 {
            core.set_node_transforms(
                &doc_a.record_key(),
                &[(
                    "a",
                    NodeTransformOverride {
                        translate: Some((i as f32, (i as f32) * 0.5)),
                        z_order: Some(10.0),
                        visible: Some(true),
                        ..Default::default()
                    },
                )],
            )
            .unwrap();
            let out = core.frame(frame_in(20 + i), Ports { state: &mut port, ids: &mut ids });
            assert_eq!(core.layout_count(), base_layouts, "host_transforms must never trigger Taffy relayout");
            // With z_order = 10.0 on "a" (> 0.0 on "b"), "b" paints before "a" (last FillRect is "a"'s red fill).
            let last_fill = out.ir.ops.iter().rev().find_map(|op| match op {
                crate::render::RenderOp::FillRect { fill: crate::render::FillPaint::Solid(c), .. } => Some(c.r.get()),
                _ => None,
            });
            assert_eq!(last_fill, Some(200), "z_order override must reorder sibling paint order");
        }

        // Switching to another surface clears prior surface's host_transforms.
        core.show(PROVIDER.into(), doc_b.record_key());
        let _ = core.frame(frame_in(200), Ports { state: &mut port, ids: &mut ids });
        assert!(core.host_transforms.is_empty(), "switching surface must clear host_transforms");
    }

    #[test]
    fn host_hiding_modal_overlay_and_anchor_passes_through_and_suppresses_keyboard() {
        let mut s_btn = style();
        s_btn.size = size2(px(80.0), px(30.0));
        s_btn.padding = edges(px(0.0));
        s_btn.margin = edges(px(0.0));
        let bg_btn = Node::Box(BoxNode {
            common: common("bg-wrap"),
            style: s_btn,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![button("bg-btn", "bg")],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let ti = Node::TextInput(TextInputNode {
            common: common("modal-input"),
            input_kind: InputKind::Text,
            placeholder: lit_text(""),
            initial: lit_text("abc"),
            multiline: false,
            submit: command("submit"),
            on_change: None,
            enabled: None,
            read_only: None,
            max_length: None,
        });
        let modal_vp = Node::Overlay(OverlayNode {
            common: common("modal-vp"),
            anchor: Anchor::Viewport,
            modal: true,
            dismiss: command("dismiss"),
            children: vec![ti],
        });
        let mut s_root = style();
        s_root.size = size2(px(200.0), px(200.0));
        s_root.padding = edges(px(0.0));
        s_root.margin = edges(px(0.0));
        s_root.justify_content = ContentAlign::Start;
        let doc_a = doc(
            "modal-vp-surf",
            1,
            Node::Box(BoxNode {
                common: common("root"),
                style: s_root.clone(),
                paint: plain_paint(),
                role: Role::Group,
                children: vec![bg_btn, modal_vp],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            vec![decl("bg"), decl("dismiss"), decl("submit")],
        );

        let mut port = Port::default();
        port.put_surface(&doc_a);
        let mut ids = Counter::default();
        let mut core = Core::new(Config::new("test"), Box::new(StubMeasure));
        core.show(PROVIDER.into(), doc_a.record_key());

        let frame_in = |ms: i64, events: Vec<InputEvent>| FrameInput {
            now: Timestamp(ms),
            viewport: (200.0, 200.0),
            scale: 1.0,
            events,
        };
        let _ = core.frame(frame_in(10, vec![]), Ports { state: &mut port, ids: &mut ids });
        let hints_vis = core.host_hints(Some((180.0, 180.0)));
        assert!(hints_vis.over_surface, "visible modal scrim covers empty space");
        assert!(hints_vis.wants_keyboard);
        assert_eq!(core.input.focus_view().map(|fv| fv.node.as_str()), Some("modal-input"));

        // Hide viewport-anchored modal via host_transforms:
        core.set_node_transforms(
            &doc_a.record_key(),
            &[("modal-vp", NodeTransformOverride { visible: Some(false), ..Default::default() })],
        )
        .unwrap();
        let out_hidden = core.frame(frame_in(20, vec![]), Ports { state: &mut port, ids: &mut ids });
        assert!(out_hidden.ime.is_none());
        let hints_hid = core.host_hints(Some((180.0, 180.0)));
        assert!(!hints_hid.over_surface, "hidden modal must NOT create an invisible scrim click trap");
        assert!(!hints_hid.wants_pointer);
        assert!(!hints_hid.wants_keyboard, "hidden modal must NOT force wants_keyboard");

        let bg_rect = core
            .last
            .as_ref()
            .unwrap()
            .2
            .placed
            .iter()
            .find(|p| p.id == "bg-btn")
            .expect("bg-btn placed")
            .rect;
        let bg_pt = (bg_rect.x + bg_rect.w * 0.5, bg_rect.y + bg_rect.h * 0.5);

        // Key + Text while modal is hidden must NOT mutate modal-input, and clicking bg-btn passes through!
        let out_act = core.frame(
            frame_in(
                30,
                vec![
                    InputEvent::Key { key: Key::Backspace, modifiers: Default::default(), repeat: false },
                    InputEvent::Text("Z".into()),
                    InputEvent::PointerDown { at: bg_pt, button: PointerButton::Primary, modifiers: Default::default() },
                    InputEvent::PointerUp { at: bg_pt, button: PointerButton::Primary, modifiers: Default::default() },
                ],
            ),
            Ports { state: &mut port, ids: &mut ids },
        );
        assert_eq!(out_act.outbound.len(), 1);
        assert_eq!(out_act.outbound[0].command, "bg");
        assert_eq!(core.drafts.get(&doc_a.record_key(), "modal-input"), None);

        // Case B: Node-anchored modal whose Anchor::Node ancestor is hidden via host_transforms:
        let anchor_child = Node::Box(BoxNode {
            common: common("anchor-box"),
            style: s_root.clone(),
            paint: plain_paint(),
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let anchor_wrap = Node::Box(BoxNode {
            common: common("anchor-wrap"),
            style: s_root.clone(),
            paint: plain_paint(),
            role: Role::Group,
            children: vec![anchor_child],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let modal_anchored = Node::Overlay(OverlayNode {
            common: common("modal-anchored"),
            anchor: Anchor::Node(AnchorNode { node: "anchor-box".into() }),
            modal: true,
            dismiss: command("dismiss"),
            children: vec![button("m-btn", "bg")],
        });
        let doc_b = doc(
            "modal-anchor-surf",
            1,
            Node::Box(BoxNode {
                common: common("root-b"),
                style: s_root,
                paint: plain_paint(),
                role: Role::Group,
                children: vec![anchor_wrap, modal_anchored],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            vec![decl("bg"), decl("dismiss")],
        );
        port.put_surface(&doc_b);
        core.show(PROVIDER.into(), doc_b.record_key());
        core.set_node_transforms(
            &doc_b.record_key(),
            &[("anchor-wrap", NodeTransformOverride { visible: Some(false), ..Default::default() })],
        )
        .unwrap();
        let _ = core.frame(frame_in(40, vec![]), Ports { state: &mut port, ids: &mut ids });
        let hints_b = core.host_hints(Some((180.0, 180.0)));
        assert!(!hints_b.over_surface, "modal whose anchor ancestor is host-hidden must not trap scrim");
        assert!(!hints_b.wants_keyboard);
    }

    #[test]
    fn host_hiding_open_select_session_suppresses_keyboard_and_blocks_commit() {
        let doc_a = doc(
            "select-hide-surf",
            1,
            boxed("root", vec![select_node("pick", lit_bool(true))]),
            vec![decl("choose")],
        );
        let mut port = Port::default();
        port.put_surface(&doc_a);
        let mut ids = Counter::default();
        let mut core = Core::new(Config::new("test"), Box::new(StubMeasure));
        core.show(PROVIDER.into(), doc_a.record_key());

        let frame_in = |ms: i64, events: Vec<InputEvent>| FrameInput {
            now: Timestamp(ms),
            viewport: (200.0, 200.0),
            scale: 1.0,
            events,
        };
        let _ = core.frame(frame_in(10, vec![]), Ports { state: &mut port, ids: &mut ids });
        core.input.open_session(SessionOverlay::select(
            nid("pick"),
            vec![("a".into(), "Alpha".into()), ("b".into(), "Beta".into())],
        ));
        let _ = core.frame(frame_in(20, vec![]), Ports { state: &mut port, ids: &mut ids });
        assert!(core.host_hints(Some((190.0, 190.0))).wants_keyboard);

        core.set_node_transforms(
            &doc_a.record_key(),
            &[("pick", NodeTransformOverride { visible: Some(false), ..Default::default() })],
        )
        .unwrap();
        let _ = core.frame(frame_in(30, vec![]), Ports { state: &mut port, ids: &mut ids });
        let hints = core.host_hints(Some((190.0, 190.0)));
        assert!(!hints.wants_keyboard, "hidden open Select session must suppress wants_keyboard");
        assert!(!hints.wants_pointer, "hidden open Select session must not claim pointer over empty space");

        let out = core.frame(
            frame_in(
                40,
                vec![
                    InputEvent::Key { key: Key::Down, modifiers: Default::default(), repeat: false },
                    InputEvent::Key { key: Key::Enter, modifiers: Default::default(), repeat: false },
                ],
            ),
            Ports { state: &mut port, ids: &mut ids },
        );
        assert!(out.outbound.is_empty(), "keys must not commit hidden Select session");
        assert!(core.input.session().is_some(), "hidden Select session must remain intact until unhidden");
    }

    #[test]
    fn drag_ghost_omits_host_hidden_child() {
        let mut s_child = style();
        s_child.size = size2(px(30.0), px(20.0));
        s_child.padding = edges(px(0.0));
        s_child.margin = edges(px(0.0));
        let vis_child = Node::Box(BoxNode {
            common: common("vis-child"),
            style: s_child.clone(),
            paint: Paint {
                background: Some(solid(ColorVal::Rgba(rgba_u8(200, 10, 10, 255)))),
                ..plain_paint()
            },
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let hid_child = Node::Box(BoxNode {
            common: common("hid-child"),
            style: s_child,
            paint: Paint {
                background: Some(solid(ColorVal::Rgba(rgba_u8(10, 20, 210, 255)))),
                ..plain_paint()
            },
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });

        let mut card_common = common("card");
        card_common.drag = Some(DragConfig {
            payload: lit_text("item-1"),
            hide_off_surface: false,
            threshold_px: non_neg(4.0),
            on_drop: command("drop"),
            ghost_opacity: None,
            on_drag_start: None,
            on_cancel: None,
        });
        let mut s_card = style();
        s_card.size = size2(px(80.0), px(60.0));
        s_card.padding = edges(px(0.0));
        s_card.margin = edges(px(0.0));
        s_card.justify_content = ContentAlign::Start;
        let card = Node::Box(BoxNode {
            common: card_common,
            style: s_card,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![vis_child, hid_child],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let mut s_root = style();
        s_root.size = size2(px(200.0), px(200.0));
        s_root.padding = edges(px(0.0));
        s_root.margin = edges(px(0.0));
        s_root.justify_content = ContentAlign::Start;
        let doc_a = doc(
            "drag-ghost-hide",
            1,
            Node::Box(BoxNode {
                common: common("root"),
                style: s_root,
                paint: plain_paint(),
                role: Role::Group,
                children: vec![card],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            vec![CommandDecl {
                id: "drop".into(),
                payload_schema: DragEventPayload::SCHEMA_NAME.into(),
                captures: vec![],
                confirm: None,
            }],
        );

        let mut port = Port::default();
        port.put_surface(&doc_a);
        let mut ids = Counter::default();
        let mut core = Core::new(Config::new("test"), Box::new(StubMeasure));
        core.show(PROVIDER.into(), doc_a.record_key());
        core.set_node_transforms(
            &doc_a.record_key(),
            &[("hid-child", NodeTransformOverride { visible: Some(false), ..Default::default() })],
        )
        .unwrap();

        let frame_in = |ms: i64, events: Vec<InputEvent>| FrameInput {
            now: Timestamp(ms),
            viewport: (200.0, 200.0),
            scale: 1.0,
            events,
        };
        let _ = core.frame(frame_in(10, vec![]), Ports { state: &mut port, ids: &mut ids });
        let vis_rect = core
            .last
            .as_ref()
            .unwrap()
            .2
            .placed
            .iter()
            .find(|p| p.id == "vis-child")
            .expect("vis-child placed")
            .rect;
        let down_pt = (vis_rect.x + 5.0, vis_rect.y + 5.0);

        // Start dragging `card` past threshold:
        let out = core.frame(
            frame_in(
                20,
                vec![
                    InputEvent::PointerDown { at: down_pt, button: PointerButton::Primary, modifiers: Default::default() },
                    InputEvent::PointerMove { at: (down_pt.0 + 30.0, down_pt.1 + 30.0), buttons: 1, modifiers: Default::default() },
                ],
            ),
            Ports { state: &mut port, ids: &mut ids },
        );
        assert!(core.active_drag().is_some());
        let red_count = out
            .ir
            .ops
            .iter()
            .filter(|op| matches!(op, crate::render::RenderOp::FillRect { fill: crate::render::FillPaint::Solid(c), .. } if c.r.get() == 200))
            .count();
        let blue_count = out
            .ir
            .ops
            .iter()
            .filter(|op| matches!(op, crate::render::RenderOp::FillRect { fill: crate::render::FillPaint::Solid(c), .. } if c.b.get() == 210))
            .count();
        assert_eq!(red_count, 2, "visible child should render once in tree + once in drag ghost");
        assert_eq!(blue_count, 0, "host-hidden child must be omitted from both tree and drag ghost");
    }

    #[test]
    fn wide_host_tooltip_anchors_near_cursor_and_freezes_after_dwell() {
        let mut s_wide = style();
        s_wide.size = size2(px(600.0), px(40.0));
        s_wide.grow = non_neg(0.0);
        s_wide.margin = edges(px(0.0));
        let mut c_wide = common("wide-bar");
        c_wide.tooltip = Some(lit_text("Tip"));
        let wide = Node::Box(BoxNode {
            common: c_wide,
            style: s_wide,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });

        let mut s_narrow = style();
        s_narrow.size = size2(px(20.0), px(20.0));
        s_narrow.grow = non_neg(0.0);
        s_narrow.margin = edges(px(0.0));
        let mut c_narrow = common("narrow-btn");
        c_narrow.tooltip = Some(lit_text("Longer Tooltip Text"));
        let narrow = Node::Box(BoxNode {
            common: c_narrow,
            style: s_narrow,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });

        let mut s_tip = style();
        s_tip.size = size2(px(80.0), px(24.0));
        s_tip.grow = non_neg(0.0);
        s_tip.margin = edges(px(0.0));
        let tip_node_box = Node::Box(BoxNode {
            common: common("rich-tip-root"),
            style: s_tip,
            paint: Paint {
                background: Some(solid(ColorVal::Rgba(rgba_u8(33, 44, 55, 255)))),
                ..plain_paint()
            },
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let mut s_wide_node = style();
        s_wide_node.size = size2(px(600.0), px(40.0));
        s_wide_node.grow = non_neg(0.0);
        s_wide_node.margin = edges(px(0.0));
        let wide_rich = Node::Box(BoxNode {
            common: common("wide-rich-bar"),
            style: s_wide_node,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: Some(Box::new(tip_node_box)),
        });

        let mut s_root = style();
        s_root.size = size2(px(800.0), px(300.0));
        s_root.direction = Direction::Column;
        s_root.justify_content = ContentAlign::Start;
        s_root.padding = edges(px(0.0));
        s_root.margin = edges(px(0.0));
        s_root.gap = size2(px(0.0), px(0.0));
        let doc_a = doc(
            "wide-tooltip",
            1,
            Node::Box(BoxNode {
                common: common("root"),
                style: s_root,
                paint: plain_paint(),
                role: Role::Group,
                children: vec![wide, narrow, wide_rich],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            vec![],
        );

        let mut port = Port::default();
        port.put_surface(&doc_a);
        let mut ids = Counter::default();
        let mut core = Core::new(Config::new("test"), Box::new(StubMeasure));
        core.show(PROVIDER.into(), doc_a.record_key());

        let frame_in = |ms: i64, events: Vec<InputEvent>| FrameInput {
            now: Timestamp(ms),
            viewport: (800.0, 300.0),
            scale: 1.0,
            events,
        };
        let _ = core.frame(frame_in(0, vec![]), Ports { state: &mut port, ids: &mut ids });

        let tip_rect_of = |ir: &crate::render::RenderIr| {
            ir.ops.iter().find_map(|op| match op {
                crate::render::RenderOp::FillRect { rect, .. } if rect.w < 100.0 && rect.y > 40.0 => Some(*rect),
                _ => None,
            })
        };

        // Move onto wide-bar at x=120 at t=100, then move to x=520 pre-dwell at t=300.
        let _ = core.frame(
            frame_in(100, vec![InputEvent::PointerMove { at: (120.0, 20.0), buttons: 0, modifiers: Default::default() }]),
            Ports { state: &mut port, ids: &mut ids },
        );
        let _ = core.frame(
            frame_in(300, vec![InputEvent::PointerMove { at: (520.0, 20.0), buttons: 0, modifiers: Default::default() }]),
            Ports { state: &mut port, ids: &mut ids },
        );
        // At t=550 (past 450ms dwell), tooltip opens anchored near x=520 (not x=0!).
        let out_open = core.frame(frame_in(550, vec![]), Ports { state: &mut port, ids: &mut ids });
        let r1 = tip_rect_of(&out_open.ir).expect("wide text tooltip should open");
        assert!((r1.x - 520.0).abs() < 1e-3, "expected tooltip near 520, got {}", r1.x);

        // Moving pointer post-dwell while still on wide-bar must NOT jitter tooltip X.
        let out_freeze = core.frame(
            frame_in(600, vec![InputEvent::PointerMove { at: (220.0, 20.0), buttons: 0, modifiers: Default::default() }]),
            Ports { state: &mut port, ids: &mut ids },
        );
        let r2 = tip_rect_of(&out_freeze.ir).expect("wide text tooltip remains open");
        assert!((r2.x - r1.x).abs() < 1e-3, "tooltip X must freeze once visible: {} vs {}", r1.x, r2.x);

        // Wide TooltipView::Node also anchors near pointer X (clamped within anchor_rect.w - w).
        let _ = core.frame(
            frame_in(700, vec![InputEvent::PointerMove { at: (580.0, 75.0), buttons: 0, modifiers: Default::default() }]),
            Ports { state: &mut port, ids: &mut ids },
        );
        let out_rich = core.frame(frame_in(1200, vec![]), Ports { state: &mut port, ids: &mut ids });
        let rich_r = out_rich
            .ir
            .ops
            .iter()
            .find_map(|op| match op {
                crate::render::RenderOp::FillRect { rect, fill: crate::render::FillPaint::Solid(c), .. }
                    if c.r.get() == 33 => Some(*rect),
                _ => None,
            })
            .expect("wide rich tooltip should render");
        assert!((rich_r.x - 520.0).abs() < 1e-3, "rich tooltip should clamp at anchor.x + anchor.w - w = 520, got {}", rich_r.x);

        // Narrow host (anchor.w < tip.w) anchors at anchor_rect.x regardless of pointer X.
        let _ = core.frame(
            frame_in(1300, vec![InputEvent::PointerMove { at: (15.0, 50.0), buttons: 0, modifiers: Default::default() }]),
            Ports { state: &mut port, ids: &mut ids },
        );
        let out_narrow = core.frame(frame_in(1800, vec![]), Ports { state: &mut port, ids: &mut ids });
        let narrow_r = out_narrow
            .ir
            .ops
            .iter()
            .find_map(|op| match op {
                crate::render::RenderOp::FillRect { rect, .. } if rect.w > 100.0 && rect.w < 250.0 => Some(*rect),
                _ => None,
            })
            .expect("narrow tooltip should open");
        assert!((narrow_r.x - 4.0).abs() < 1e-3, "narrow host clamps to pad=4 from anchor.x=0, got {}", narrow_r.x);
    }

    #[test]
    fn hidden_select_session_does_not_light_dismiss_or_swallow_visible_clicks_and_wheel() {
        let btn = Node::Button(ButtonNode {
            common: common("btn"),
            content: vec![text("btn-lbl", "Go")],
            on_activate: command("go"),
            enabled: lit_bool(true),
            active: None,
            tooltip_node: None,
            arg: None,
        });

        let mut s_scroll_child = style();
        s_scroll_child.size = size2(px(100.0), px(200.0));
        s_scroll_child.grow = non_neg(0.0);
        let scroll_child = Node::Box(BoxNode {
            common: common("scroll-inner"),
            style: s_scroll_child,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let mut s_scroller = style();
        s_scroller.size = size2(px(100.0), px(60.0));
        s_scroller.grow = non_neg(0.0);
        s_scroller.overflow = Overflow::Scroll;
        let scroller = Node::Box(BoxNode {
            common: common("scroller"),
            style: s_scroller,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![scroll_child],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });

        let mut s_root = style();
        s_root.size = size2(px(300.0), px(300.0));
        s_root.direction = Direction::Column;
        let doc_a = doc(
            "hidden-session-align",
            1,
            Node::Box(BoxNode {
                common: common("root"),
                style: s_root,
                paint: plain_paint(),
                role: Role::Group,
                children: vec![select_node("pick", lit_bool(true)), btn, scroller],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            vec![decl("choose"), decl("go")],
        );

        let mut port = Port::default();
        port.put_surface(&doc_a);
        let mut ids = Counter::default();
        let mut core = Core::new(Config::new("test"), Box::new(StubMeasure));
        core.show(PROVIDER.into(), doc_a.record_key());

        let frame_in = |ms: i64, events: Vec<InputEvent>| FrameInput {
            now: Timestamp(ms),
            viewport: (300.0, 300.0),
            scale: 1.0,
            events,
        };
        let _ = core.frame(frame_in(10, vec![]), Ports { state: &mut port, ids: &mut ids });
        core.input.open_session(SessionOverlay::select(
            nid("pick"),
            vec![("a".into(), "Alpha".into()), ("b".into(), "Beta".into())],
        ));
        core.set_node_transforms(
            &doc_a.record_key(),
            &[("pick", NodeTransformOverride { visible: Some(false), ..Default::default() })],
        )
        .unwrap();
        let _ = core.frame(frame_in(20, vec![]), Ports { state: &mut port, ids: &mut ids });

        let placed = &core.last.as_ref().unwrap().2.placed;
        let btn_rect = placed.iter().find(|p| p.id == "btn").unwrap().rect;
        let scroll_rect = placed.iter().find(|p| p.id == "scroller").unwrap().rect;

        // Wheel over visible scroller must scroll when open Select session is hidden by host,
        // without dismissing the hidden session.
        let _ = core.frame(
            frame_in(
                30,
                vec![InputEvent::Wheel {
                    at: (scroll_rect.x + 10.0, scroll_rect.y + 10.0),
                    delta: (0.0, 20.0),
                    unit: crate::input::WheelUnit::Units,
                    modifiers: Default::default(),
                }],
            ),
            Ports { state: &mut port, ids: &mut ids },
        );
        let laid = &core.last.as_ref().unwrap().1;
        let scroller_laid = laid.nodes.iter().find(|n| n.id == "scroller").unwrap();
        assert!(core.scroll.of(scroller_laid).1 > 0.0, "scroller should scroll despite hidden Select session");
        assert!(core.input.session().is_some(), "wheel must leave hidden Select session intact");

        // Clicking visible button must activate it on the first click AND close the hidden
        // Select session immediately so focus and session.owner never split-brain.
        let out_click = core.frame(
            frame_in(
                40,
                vec![
                    InputEvent::PointerDown {
                        at: (btn_rect.x + 10.0, btn_rect.y + 10.0),
                        button: PointerButton::Primary,
                        modifiers: Default::default(),
                    },
                    InputEvent::PointerUp {
                        at: (btn_rect.x + 10.0, btn_rect.y + 10.0),
                        button: PointerButton::Primary,
                        modifiers: Default::default(),
                    },
                ],
            ),
            Ports { state: &mut port, ids: &mut ids },
        );
        assert_eq!(out_click.outbound.len(), 1);
        assert_eq!(out_click.outbound[0].command.as_str(), "go");
        assert!(core.input.session().is_none(), "focus moving to visible button must close hidden Select session");
        assert_eq!(core.input.focus_view().map(|fv| fv.node.as_str()), Some("btn"));
    }

    #[test]
    fn clear_focus_cancels_active_item_drag() {
        use thing_contract::{DragConfig, DragEventPayload, DragPhase};
        use thing_core_test_drag::*;
        mod thing_core_test_drag {
            pub use thing_contract::wire::decode_drag_event;
        }

        let mut card_common = common("card");
        card_common.drag = Some(DragConfig {
            payload: lit_text("item-1"),
            hide_off_surface: true,
            threshold_px: non_neg(4.0),
            on_drop: command("drag_drop"),
            ghost_opacity: None,
            on_drag_start: Some(command("drag_start")),
            on_cancel: Some(command("drag_cancel")),
        });
        let mut s_card = style();
        s_card.size = size2(px(80.0), px(60.0));
        let card = Node::Box(BoxNode {
            common: card_common,
            style: s_card,
            paint: plain_paint(),
            role: Role::Group,
            children: vec![],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        let drag_decl = |id: &str| CommandDecl {
            id: id.into(),
            payload_schema: DragEventPayload::SCHEMA_NAME.into(),
            captures: vec![],
            confirm: None,
        };
        let doc_a = doc(
            "drag-clear-focus",
            1,
            boxed("root", vec![card]),
            vec![drag_decl("drag_start"), drag_decl("drag_drop"), drag_decl("drag_cancel")],
        );
        let mut port = Port::default();
        port.put_surface(&doc_a);
        let mut core = Core::new(Config::new("renderer.test"), Box::new(StubMeasure));
        let mut ids = Counter::default();
        core.show(doc_a.provider_id.clone(), doc_a.record_key());

        let frame_in = |ms: i64, events: Vec<InputEvent>| FrameInput {
            now: Timestamp(ms),
            viewport: (300.0, 200.0),
            scale: 1.0,
            events,
        };
        let _ = core.frame(frame_in(1, vec![]), Ports { state: &mut port, ids: &mut ids });
        let card_rect = core.last.as_ref().unwrap().2.placed.iter().find(|p| p.id == "card").unwrap().rect;

        // Press and move past threshold_px=4.0 to enter Press::ItemDrag.
        let start_out = core.frame(
            frame_in(
                2,
                vec![
                    InputEvent::PointerDown {
                        at: (card_rect.x + 4.0, card_rect.y + 4.0),
                        button: PointerButton::Primary,
                        modifiers: Default::default(),
                    },
                    InputEvent::PointerMove {
                        at: (card_rect.x + 20.0, card_rect.y + 4.0),
                        buttons: 1,
                        modifiers: Default::default(),
                    },
                ],
            ),
            Ports { state: &mut port, ids: &mut ids },
        );
        assert_eq!(start_out.outbound.len(), 1);
        assert_eq!(start_out.outbound[0].command.as_str(), "drag_start");
        assert!(core.active_drag().is_some());

        // Calling clear_focus() twice before frame() must emit exactly 1 DragPhase::Cancel.
        core.clear_focus();
        assert!(core.active_drag().is_none());
        core.clear_focus();
        let cancel_out = core.frame(frame_in(3, vec![]), Ports { state: &mut port, ids: &mut ids });
        assert_eq!(cancel_out.outbound.len(), 1, "double clear_focus during ItemDrag must emit exactly 1 DragPhase::Cancel");
        assert_eq!(cancel_out.outbound[0].command.as_str(), "drag_cancel");
        let payload = decode_drag_event(&cancel_out.outbound[0].payload).unwrap();
        assert_eq!(payload.phase, DragPhase::Cancel);
    }

    #[test]
    fn clear_focus_cancels_active_pointer_press() {
        let mut gizmo = match boxed("gizmo", vec![]) {
            Node::Box(b) => b,
            _ => unreachable!(),
        };
        gizmo.style.size = size2(px(120.0), px(80.0));
        gizmo.paint.background = Some(solid(ColorVal::Rgba(rgba_u8(30, 80, 140, 255))));
        gizmo.on_pointer = Some(command("ptr"));

        let mut root_s = style();
        root_s.size = size2(px(300.0), px(200.0));
        root_s.padding = edges(px(0.0));
        root_s.gap = size2(px(0.0), px(0.0));
        let ptr_decl = CommandDecl {
            id: "ptr".into(),
            payload_schema: PointerEventPayload::SCHEMA_NAME.into(),
            captures: vec![],
            confirm: None,
        };
        let doc_a = doc(
            "ptr-blur",
            1,
            Node::Box(BoxNode {
                common: common("root"),
                style: root_s,
                paint: plain_paint(),
                role: Role::Group,
                children: vec![Node::Box(gizmo)],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            vec![ptr_decl],
        );

        let mut port = Port::default();
        port.put_surface(&doc_a);
        let mut core = Core::new(Config::new("renderer.test"), Box::new(StubMeasure));
        let mut ids = Counter::default();
        core.show(doc_a.provider_id.clone(), doc_a.record_key());

        let frame_in = |ms: i64, events: Vec<InputEvent>| FrameInput {
            now: Timestamp(ms),
            viewport: (300.0, 200.0),
            scale: 1.0,
            events,
        };
        let _ = core.frame(frame_in(1, vec![]), Ports { state: &mut port, ids: &mut ids });
        let gizmo_rect = core.last.as_ref().unwrap().2.placed.iter().find(|p| p.id == "gizmo").unwrap().rect;

        let down_out = core.frame(
            frame_in(
                2,
                vec![InputEvent::PointerDown {
                    at: (gizmo_rect.x + 20.0, gizmo_rect.y + 20.0),
                    button: PointerButton::Primary,
                    modifiers: Default::default(),
                }],
            ),
            Ports { state: &mut port, ids: &mut ids },
        );
        assert_eq!(down_out.outbound.len(), 1);
        let down_payload = wire::decode_pointer_event(&down_out.outbound[0].payload).unwrap();
        assert_eq!(down_payload.phase, PointerPhase::Down);
        assert!(core.input.has_active_pointer_press());

        // Calling clear_focus() twice before frame() must clear active pointer press and emit exactly 1 PointerPhase::Cancel.
        core.clear_focus();
        assert!(!core.input.has_active_pointer_press());
        core.clear_focus();
        let cancel_out = core.frame(frame_in(3, vec![]), Ports { state: &mut port, ids: &mut ids });
        assert_eq!(cancel_out.outbound.len(), 1, "double clear_focus during Press::Pointer must emit exactly 1 PointerPhase::Cancel");
        assert_eq!(cancel_out.outbound[0].command.as_str(), "ptr");
        let cancel_payload = wire::decode_pointer_event(&cancel_out.outbound[0].payload).unwrap();
        assert_eq!(cancel_payload.phase, PointerPhase::Cancel);
        assert!(!cancel_payload.over_surface);
        assert!(cancel_payload.target.is_none());
    }

    #[test]
    fn pending_wants_keyboard_matches_keys_and_pointer_down_precedence() {
        let mut root_s = style();
        root_s.size = size2(px(300.0), px(200.0));
        root_s.padding = edges(px(0.0));
        root_s.gap = size2(px(0.0), px(0.0));
        root_s.justify_content = ContentAlign::Start;

        let ti = Node::TextInput(TextInputNode {
            common: common("ti"),
            input_kind: InputKind::Text,
            placeholder: lit_text("search"),
            initial: lit_text(""),
            multiline: false,
            submit: command("sub"),
            on_change: None,
            enabled: None,
            read_only: None,
            max_length: None,
        });
        let btn = Node::Button(ButtonNode {
            common: common("btn"),
            content: vec![boxed("btn-body", vec![])],
            on_activate: command("go"),
            enabled: lit_bool(true),
            active: None,
            tooltip_node: None,
            arg: None,
        });
        let doc_a = doc(
            "pending-kb",
            1,
            Node::Box(BoxNode {
                common: common("root"),
                style: root_s,
                paint: plain_paint(),
                role: Role::Group,
                children: vec![ti, btn],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            vec![
                CommandDecl { id: "sub".into(), payload_schema: "".into(), captures: vec![], confirm: None },
                CommandDecl { id: "go".into(), payload_schema: "".into(), captures: vec![], confirm: None },
            ],
        );
        let mut port = Port::default();
        port.put_surface(&doc_a);
        let mut core = Core::new(Config::new("renderer.test"), Box::new(StubMeasure));
        let mut ids = Counter::default();
        core.show(doc_a.provider_id.clone(), doc_a.record_key());

        let frame_in = |ms: i64, events: Vec<InputEvent>| FrameInput {
            now: Timestamp(ms),
            viewport: (300.0, 200.0),
            scale: 1.0,
            events,
        };
        let _ = core.frame(frame_in(1, vec![]), Ports { state: &mut port, ids: &mut ids });
        let ti_rect = core.last.as_ref().unwrap().2.placed.iter().find(|p| p.id == "ti").unwrap().rect;
        let ti_pt = (ti_rect.x + 8.0, ti_rect.y + 8.0);
        let empty_pt = (280.0, 180.0);

        let esc_ev = InputEvent::Key {
            key: crate::input::Key::Escape,
            modifiers: Default::default(),
            repeat: false,
        };

        // (a) Active IME compose + Escape -> wants_keyboard stays true (step 1 swallows Escape).
        let _ = core.frame(
            frame_in(
                2,
                vec![
                    InputEvent::PointerDown { at: ti_pt, button: PointerButton::Primary, modifiers: Default::default() },
                    InputEvent::PointerUp { at: ti_pt, button: PointerButton::Primary, modifiers: Default::default() },
                    InputEvent::Compose { text: "か".into(), cursor: None },
                ],
            ),
            Ports { state: &mut port, ids: &mut ids },
        );
        let cur_compose = core.host_hints(None).wants_keyboard;
        assert!(cur_compose);
        assert!(
            core.pending_wants_keyboard(std::slice::from_ref(&esc_ev), cur_compose),
            "active IME compose must swallow Escape and keep wants_keyboard == true"
        );

        // Also when Compose starts inside the same pending batch before Escape!
        let _ = core.frame(
            frame_in(3, vec![InputEvent::Compose { text: "".into(), cursor: None }]),
            Ports { state: &mut port, ids: &mut ids },
        );
        assert!(core.pending_wants_keyboard(
            &[InputEvent::Compose { text: "あ".into(), cursor: None }, esc_ev.clone()],
            true,
        ));

        // (b) Keyboard-focused Button (via Tab) + Escape -> wants_keyboard stays true (Escape only blurs TextInput).
        let _ = core.frame(
            frame_in(
                4,
                vec![InputEvent::Key {
                    key: crate::input::Key::Tab,
                    modifiers: Default::default(),
                    repeat: false,
                }],
            ),
            Ports { state: &mut port, ids: &mut ids },
        );
        assert_eq!(core.input.focus_view().map(|fv| fv.node.as_str()), Some("btn"));
        let cur_btn = core.host_hints(None).wants_keyboard;
        assert!(cur_btn);
        assert!(
            core.pending_wants_keyboard(std::slice::from_ref(&esc_ev), cur_btn),
            "Escape on a keyboard-focused Button must NOT drop wants_keyboard"
        );

        // (c) Focused TextInput + Escape -> wants_keyboard drops to false.
        let _ = core.frame(
            frame_in(
                5,
                vec![
                    InputEvent::PointerDown { at: ti_pt, button: PointerButton::Primary, modifiers: Default::default() },
                    InputEvent::PointerUp { at: ti_pt, button: PointerButton::Primary, modifiers: Default::default() },
                ],
            ),
            Ports { state: &mut port, ids: &mut ids },
        );
        assert!(core.host_hints(None).wants_keyboard);
        assert!(
            !core.pending_wants_keyboard(std::slice::from_ref(&esc_ev), true),
            "Escape on focused TextInput must predict wants_keyboard == false"
        );

        // (d) Focused TextInput + Primary click on empty space -> wants_keyboard drops to false.
        assert!(
            !core.pending_wants_keyboard(
                &[InputEvent::PointerDown {
                    at: empty_pt,
                    button: PointerButton::Primary,
                    modifiers: Default::default(),
                }],
                true,
            ),
            "Primary click on empty space must predict wants_keyboard == false"
        );
    }
}
