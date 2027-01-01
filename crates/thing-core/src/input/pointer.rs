//! Pointer input: press state and the routes from a pointer event to the one activation primitive,
//! to `Drafts` (a Slider drag) and to `ScrollOffsets` (the wheel). Input decides which node an
//! event reaches and nothing about what a command does: every commit ends in `Commands::activate`.

use thing_contract::{
    BoolValue, ChoiceValue, CommandRef, DragConfig, DragEventPayload, DragPhase, HitMode,
    InputValue, KeyModifiers, Node, NumberValue, PointerEventPayload, PointerPhase, SliderNode,
    TextInputNode,
};

use super::chooser;
use super::drafts::{Drafts, current};
use super::edit;
use super::event::{InputEvent, Modifiers, PointerButton, WheelUnit};
use super::focus::Focus;
use super::hit::{self, Control, DownHit, HostHints, Reach, Target, placed_rect, reach, resolve_down_hit, target};
use super::keys;
use super::session::{SessionKind, SessionOverlay};
use crate::bind::{Bound, BoundTree, Field, common};
use crate::command::{
    Activation, ActivationKind, Commands, QueuedCancel, QueuedDragCancel, StreamKind,
    compute_local_coords, fin, node_on_pointer, node_on_wheel, sanitize_surface_coords,
};
use crate::diagnostic::{Code, Diagnostic};
use crate::layout::{LaidNode, LaidTree, Measure, Rect};
use crate::port::{IdSource, Ledger, StatePort};
use crate::render::{
    DEFAULT_GHOST_OPACITY, DragGhostView, FocusView, Rendered, ScrollOffsets, TooltipView, clamp,
    device_scale,
};
use crate::theme::Theme;
use crate::time::Timestamp;

pub(super) fn to_contract_modifiers(m: Modifiers) -> KeyModifiers {
    KeyModifiers { shift: m.shift, ctrl: m.ctrl, alt: m.alt, meta: m.meta }
}

pub(super) fn to_contract_button(b: PointerButton) -> thing_contract::PointerButton {
    match b {
        PointerButton::Primary => thing_contract::PointerButton::Primary,
        PointerButton::Secondary => thing_contract::PointerButton::Secondary,
        PointerButton::Middle => thing_contract::PointerButton::Middle,
    }
}

pub(super) fn to_contract_wheel_unit(u: WheelUnit) -> thing_contract::WheelUnit {
    match u {
        WheelUnit::Units => thing_contract::WheelUnit::Units,
        WheelUnit::Lines => thing_contract::WheelUnit::Lines,
    }
}

fn cancel_payload_of(last: &PointerEventPayload) -> PointerEventPayload {
    PointerEventPayload {
        phase: PointerPhase::Cancel,
        button: last.button,
        x: last.x,
        y: last.y,
        local_x: last.local_x,
        local_y: last.local_y,
        width: last.width,
        height: last.height,
        modifiers: last.modifiers,
        surface_x: last.surface_x,
        surface_y: last.surface_y,
        over_surface: false,
        target: None,
    }
}

/// The last good frame and how it was drawn: what every event is judged against.
pub(crate) struct Seen<'a> {
    pub(crate) rendered: &'a Rendered,
    pub(crate) laid: &'a LaidTree,
    pub(crate) tree: &'a BoundTree,
    /// Device px per logical px, which turns a wheel's logical units into the device px
    /// scroll offsets are held in.
    pub(crate) scale: f32,
    /// The theme's body text size in logical px: what one wheel line is. A guess, unmeasured.
    pub(crate) line: f32,
    /// Scrollbar thickness in logical px (`theme.scrollbar`).
    pub(crate) scrollbar: f32,
    /// Active theme for resolving color tokens during hit-testing.
    pub(crate) theme: &'a Theme,
}

impl Seen<'_> {
    /// Device px per logical px, which is what a pointer is multiplied by to land on laid pixels.
    pub(super) fn k(&self) -> f32 {
        device_scale(self.scale)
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

/// Snapshot of an active client-owned item drag (`Press::ItemDrag`), exposed for host 3D handoff.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveDrag {
    pub source_node: String,
    pub payload: String,
    pub over_surface: bool,
    pub x: f32,
    pub y: f32,
}

/// The one press in progress. A Slider's press also holds the draft it replaced, so a cancel can put it back.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Press {
    Target(Target),
    PendingDrag {
        source_node: String,
        declared_source: String,
        items: Vec<String>,
        button_target: Option<Target>,
        down_at: (f32, f32),
        grab_offset: (f32, f32),
        threshold_px: f64,
        payload: String,
        drag_cfg: DragConfig,
    },
    ItemDrag {
        source_node: String,
        declared_source: String,
        items: Vec<String>,
        grab_offset: (f32, f32),
        cursor_at: (f32, f32),
        over_surface: bool,
        payload: String,
        drag_cfg: DragConfig,
    },
    Drag { node: String, prior: Option<InputValue> },
    Scrollbar {
        node: String,
        vertical: bool,
        grab_offset: f32,
        track_origin: f32,
        track_span: f32,
        thumb_span: f32,
        max_scroll: f32,
    },
    Select { node: String, anchor: u32 },
    SessionRow(String),
    Pointer {
        node: String,
        button: PointerButton,
        command: String,
        last_at: (f32, f32),
        last_modifiers: Modifiers,
        last_payload: PointerEventPayload,
    },
}

/// The owner of press state. No node holds a pressed or hover flag.
#[derive(Clone, Debug, Default, PartialEq)]
struct Pointer {
    press: Option<Press>,
}

impl Pointer {
    fn active_button(&self) -> Option<PointerButton> {
        match self.press.as_ref()? {
            Press::Pointer { button, .. } => Some(*button),
            Press::Target(_)
            | Press::PendingDrag { .. }
            | Press::ItemDrag { .. }
            | Press::Drag { .. }
            | Press::Scrollbar { .. }
            | Press::Select { .. }
            | Press::SessionRow(_) => Some(PointerButton::Primary),
        }
    }
}

pub const TOOLTIP_DELAY_MS: u64 = 450;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TooltipState {
    pub(crate) node: String,
    pub(crate) hover_since: Timestamp,
    pub(crate) anchor_x: Option<f32>,
}

/// The routes every pointer, wheel, key and window-focus event takes; it owns `Pointer`, `Focus`,
/// ephemeral hover/drag-over/tooltip state, and any open core-owned `SessionOverlay`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Input {
    pointer: Pointer,
    pointer_at: Option<(f32, f32)>,
    focus: Focus,
    session: Option<SessionOverlay>,
    hovered: Vec<String>,
    drag_over: Vec<String>,
    tooltip: Option<TooltipState>,
}

/// Snap `raw` to `slider.step` from `slider.min`, held in `[min, max]`.
/// None when the slider has no usable range or `raw` is not finite.
pub(super) fn snap_slider(slider: &SliderNode, raw: f64) -> Option<f64> {
    let min = slider.min.get();
    let max = slider.max.get();
    let step = slider.step.get();
    if !(min < max && raw.is_finite()) {
        return None;
    }
    let snapped = if step > 0.0 {
        min + ((raw - min) / step).round() * step
    } else {
        raw
    };
    Some(snapped.clamp(min, max))
}

/// The value a press at `x` on a Slider's track `rect` chooses: along `[min, max]`, snapped to `step`
/// from `min`, held in range. None when the slider has no usable range or track.
fn slider_value(slider: &SliderNode, rect: Rect, x: f32) -> Option<f64> {
    if !(rect.w > 0.0 && x.is_finite()) {
        return None;
    }
    let min = slider.min.get();
    let max = slider.max.get();
    let along = f64::from((x - rect.x) / rect.w);
    let raw = min + along * (max - min);
    snap_slider(slider, raw)
}

pub(super) fn notify_text_change(
    node: &str,
    input: &TextInputNode,
    seen: &Seen<'_>,
    owners: &mut Owners<'_>,
    now: Timestamp,
) -> Vec<Diagnostic> {
    let Some(CommandRef::Id(cmd)) = &input.on_change else {
        return Vec::new();
    };
    owners.commands.activate_live_value(
        node,
        &cmd.id,
        StreamKind::TextChange,
        seen.tree,
        owners.drafts,
        now,
        owners.ids,
        owners.port,
        owners.ledger,
    )
}

fn notify_slider_scrub(
    node: &str,
    slider: &SliderNode,
    seen: &Seen<'_>,
    owners: &mut Owners<'_>,
    now: Timestamp,
) -> Vec<Diagnostic> {
    let Some(CommandRef::Id(cmd)) = &slider.on_scrub else {
        return Vec::new();
    };
    owners.commands.activate_live_value(
        node,
        &cmd.id,
        StreamKind::SliderScrub,
        seen.tree,
        owners.drafts,
        now,
        owners.ids,
        owners.port,
        owners.ledger,
    )
}

pub(super) fn toggle_activation(tree: &BoundTree, drafts: &Drafts, node: String) -> Activation {
    let shown = current(tree, Some(drafts), &node, Field::Checked);
    let checked = matches!(shown.as_deref(), Some(Bound::Bool(true)));
    Activation { node, kind: ActivationKind::Change(InputValue::Bool(BoolValue { value: !checked })) }
}

impl Input {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn pointer_at(&self) -> Option<(f32, f32)> {
        self.pointer_at
    }

    pub(crate) fn hovered_nodes(&self) -> &[String] {
        &self.hovered
    }

    pub(crate) fn drag_over_nodes(&self) -> &[String] {
        &self.drag_over
    }

    pub(crate) fn pressed_node(&self) -> Option<&str> {
        match self.pointer.press.as_ref()? {
            Press::Target(t) => Some(t.node.as_str()),
            Press::PendingDrag { source_node, .. } => Some(source_node.as_str()),
            Press::Drag { node, .. }
            | Press::Scrollbar { node, .. }
            | Press::Select { node, .. }
            | Press::Pointer { node, .. } => Some(node.as_str()),
            Press::SessionRow(row) => Some(row.as_str()),
            Press::ItemDrag { .. } => None,
        }
    }

    pub(crate) fn dragging_node(&self) -> Option<&str> {
        match self.pointer.press.as_ref()? {
            Press::ItemDrag { source_node, .. } => Some(source_node.as_str()),
            _ => None,
        }
    }

    pub(crate) fn active_drag(&self) -> Option<ActiveDrag> {
        match self.pointer.press.as_ref()? {
            Press::ItemDrag { source_node, payload, over_surface, cursor_at, .. } => Some(ActiveDrag {
                source_node: source_node.clone(),
                payload: payload.clone(),
                over_surface: *over_surface,
                x: cursor_at.0,
                y: cursor_at.1,
            }),
            _ => None,
        }
    }

    pub(crate) fn active_drag_ref(&self) -> Option<(&str, &str, bool, f32, f32)> {
        match self.pointer.press.as_ref()? {
            Press::ItemDrag { source_node, payload, over_surface, cursor_at, .. } => {
                Some((source_node.as_str(), payload.as_str(), *over_surface, cursor_at.0, cursor_at.1))
            }
            _ => None,
        }
    }

    pub(crate) fn drag_ghost_view(&self) -> Option<DragGhostView<'_>> {
        match self.pointer.press.as_ref()? {
            Press::ItemDrag {
                source_node,
                grab_offset,
                cursor_at,
                over_surface,
                drag_cfg,
                ..
            } => Some(DragGhostView {
                source_node: source_node.as_str(),
                cursor_at: *cursor_at,
                grab_offset: *grab_offset,
                over_surface: *over_surface,
                ghost_opacity: drag_cfg.ghost_opacity.map_or(DEFAULT_GHOST_OPACITY, |op| op.get() as f32),
                hide_off_surface: drag_cfg.hide_off_surface,
            }),
            _ => None,
        }
    }

    pub(crate) fn clear_visual_state(&mut self) {
        self.hovered.clear();
        self.drag_over.clear();
        self.tooltip = None;
    }

    pub(crate) fn has_escape_cancellable_press(&self) -> bool {
        matches!(
            self.pointer.press,
            Some(
                Press::Drag { .. }
                    | Press::PendingDrag { .. }
                    | Press::Scrollbar { .. }
                    | Press::ItemDrag { .. }
            )
        )
    }

    pub(crate) fn needs_reconcile(&self) -> bool {
        self.focus.needs_reveal() || self.session.as_ref().is_some_and(|s| s.reveal)
    }

    pub(crate) fn active_tooltip<'a>(&mut self, tree: &'a BoundTree, now: Timestamp) -> Option<TooltipView<'a>> {
        let st = self.tooltip.as_mut()?;
        if now < st.hover_since {
            st.hover_since = now;
        }
        let Some(view) = hit::tooltip_view_for(tree, &st.node) else {
            self.tooltip = None;
            return None;
        };
        let deadline = st.hover_since.plus_ms(TOOLTIP_DELAY_MS as u32);
        (now >= deadline).then_some(view)
    }

    pub(crate) fn tooltip_anchor_x(&self) -> Option<f32> {
        self.tooltip.as_ref().and_then(|st| st.anchor_x)
    }

    pub(crate) fn tooltip_wake(&mut self, now: Timestamp) -> Option<Timestamp> {
        let st = self.tooltip.as_mut()?;
        if now < st.hover_since {
            st.hover_since = now;
        }
        let deadline = st.hover_since.plus_ms(TOOLTIP_DELAY_MS as u32);
        (now < deadline).then_some(deadline)
    }

    pub(crate) fn has_active_press(&self) -> bool {
        self.pointer.press.is_some()
    }

    pub(crate) fn has_active_pointer_press(&self) -> bool {
        matches!(self.pointer.press, Some(Press::Pointer { .. }))
    }

    pub(crate) fn active_button(&self) -> Option<PointerButton> {
        self.pointer.active_button()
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
            InputEvent::PointerCancel | InputEvent::CursorLeft => self.pointer_at = None,
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn hints(
        &self,
        rendered: &Rendered,
        laid: &LaidTree,
        tree: &BoundTree,
        theme: &Theme,
        k: f32,
        point: Option<(f32, f32)>,
        surface: &str,
        commands: &Commands,
        hover_probe: bool,
    ) -> HostHints {
        hit::hints(
            rendered,
            laid,
            tree,
            theme,
            k,
            point,
            self.pointer.press.as_ref(),
            self.session.as_ref(),
            self.focus.view(),
            surface,
            commands,
            &self.hovered,
            &self.drag_over,
            hover_probe,
        )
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

    pub(crate) fn blur(
        &mut self,
        surface: Option<&str>,
        tree: Option<&BoundTree>,
        drafts: &mut Drafts,
        commands: &mut Commands,
    ) {
        let surface_version = tree.map(|t| t.resolved().document().version);
        if matches!(self.pointer.press, Some(Press::ItemDrag { .. })) {
            let Some(Press::ItemDrag {
                source_node,
                declared_source,
                items,
                cursor_at,
                payload,
                drag_cfg,
                ..
            }) = self.pointer.press.take()
            else {
                unreachable!();
            };
            self.drag_over.clear();
            if let (Some(surface), Some(surface_version), Some(CommandRef::Id(cmd))) =
                (surface, surface_version, drag_cfg.on_cancel)
            {
                let (sx, sy) = sanitize_surface_coords(cursor_at);
                commands.queue_drag_cancel(QueuedDragCancel {
                    surface_key: surface.to_string(),
                    surface_version,
                    laid_node: source_node,
                    declared_source,
                    items,
                    command_id: cmd.id,
                    payload: DragEventPayload {
                        phase: DragPhase::Cancel,
                        payload,
                        surface_x: fin(sx),
                        surface_y: fin(sy),
                        over_surface: false,
                        target: None,
                        modifiers: KeyModifiers::NONE,
                    },
                });
            }
        } else if matches!(self.pointer.press, Some(Press::Pointer { .. })) {
            let Some(Press::Pointer { node, command, last_payload, .. }) = self.pointer.press.take()
            else {
                unreachable!();
            };
            if let Some(surface) = surface {
                commands.drop_pending_move(surface, &node);
                if let Some(tree) = tree
                    && let Some(located) = tree.locate(&node)
                {
                    commands.queue_cancel(QueuedCancel {
                        surface_key: surface.to_string(),
                        surface_version: tree.resolved().document().version,
                        laid_node: node,
                        declared_source: located.declared,
                        items: located.items,
                        command_id: command,
                        payload: cancel_payload_of(&last_payload),
                    });
                }
            }
        } else {
            self.drop_press_silently(surface, drafts, commands);
        }
        if let Some(surface) = surface
            && let Some(focused) = self.focus.node()
        {
            drafts.end_compose(surface, focused);
        }
        self.focus.set(None, false);
        self.session = None;
        self.clear_visual_state();
    }

    pub(crate) fn drop_draft_state(&mut self, surface: Option<&str>, close_session: bool, commands: &mut Commands) {
        match &self.pointer.press {
            Some(Press::Pointer { node, .. }) => {
                let node = node.clone();
                self.pointer.press = None;
                if let Some(surface) = surface {
                    commands.drop_pending_move(surface, &node);
                }
            }
            Some(Press::Drag { node, .. }) => {
                let node = node.clone();
                self.pointer.press = None;
                if let Some(surface) = surface {
                    commands.drop_pending_live(surface, &node, StreamKind::SliderScrub);
                }
            }
            Some(
                Press::PendingDrag { .. }
                | Press::ItemDrag { .. }
                | Press::Scrollbar { .. }
                | Press::Select { .. }
                | Press::SessionRow(_),
            ) => {
                self.pointer.press = None;
            }
            _ => {}
        }
        commands.drop_live_kind(surface, StreamKind::TextChange);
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

    pub(crate) fn reconcile(
        &mut self,
        tree: &BoundTree,
        laid: &LaidTree,
        scroll: &mut ScrollOffsets,
        drafts: &mut Drafts,
        commands: &mut Commands,
        hidden_by_host: &std::collections::HashSet<String>,
    ) {
        let surface = tree.resolved().document().record_key();
        if let Some(old) = self.focus.reconcile(tree, laid, scroll, hidden_by_host) {
            drafts.end_compose(&surface, &old);
        }
        let index = tree.index();
        drafts.retain_edits(&surface, |id| matches!(index.get(&id.to_string()).copied(), Some(Node::TextInput(_))));
        if let Some(session) = &mut self.session {
            if self.focus.node() != Some(&session.owner) {
                self.session = None;
            } else {
                chooser::reveal(session, laid, scroll);
            }
        }
        self.drop_stale_select(tree);
        let floor = hit::modal_floor(laid, &index, hidden_by_host);
        let is_reachable = |id: &str| {
            !hidden_by_host.contains(id)
                && laid
                    .nodes
                    .iter()
                    .position(|n| n.id == id)
                    .is_some_and(|pos| pos >= floor && !hit::in_ignored_subtree(laid, &index, pos))
        };
        self.hovered.retain(|id| is_reachable(id));
        if !matches!(self.pointer.press, None | Some(Press::Pointer { .. }) | Some(Press::ItemDrag { .. })) {
            self.drag_over.clear();
        } else {
            self.drag_over.retain(|id| {
                is_reachable(id)
                    && index.get(id).copied().and_then(common).is_some_and(|c| c.hit_mode == HitMode::DropTarget)
            });
        }
        if let Some(st) = &self.tooltip {
            let valid = is_reachable(&st.node) && hit::tooltip_view_for(tree, &st.node).is_some();
            if !valid {
                self.tooltip = None;
            }
        }
        if let Some(Press::PendingDrag { source_node, drag_cfg, .. }) = &self.pointer.press {
            let laid_pos = laid.nodes.iter().position(|n| &n.id == source_node);
            let still_valid = laid_pos.is_some_and(|pos| pos >= floor && !hit::in_ignored_subtree(laid, &index, pos))
                && index
                    .get(source_node)
                    .copied()
                    .and_then(common)
                    .and_then(|c| c.drag.as_ref())
                    == Some(drag_cfg);
            if !still_valid {
                self.pointer.press = None;
            }
        }
        if let Some(Press::ItemDrag { source_node, drag_cfg, .. }) = &self.pointer.press {
            let laid_pos = laid.nodes.iter().position(|n| &n.id == source_node);
            let still_valid = laid_pos.is_some_and(|pos| pos >= floor && !hit::in_ignored_subtree(laid, &index, pos))
                && index
                    .get(source_node)
                    .copied()
                    .and_then(common)
                    .and_then(|c| c.drag.as_ref())
                    == Some(drag_cfg);
            if !still_valid
                && let Some(Press::ItemDrag {
                    source_node,
                    declared_source,
                    items,
                    cursor_at,
                    payload,
                    drag_cfg,
                    ..
                }) = self.pointer.press.take()
            {
                self.drag_over.clear();
                if let Some(CommandRef::Id(cmd)) = drag_cfg.on_cancel {
                    let (sx, sy) = sanitize_surface_coords(cursor_at);
                    commands.queue_drag_cancel(QueuedDragCancel {
                        surface_key: surface.clone(),
                        surface_version: tree.resolved().document().version,
                        laid_node: source_node,
                        declared_source,
                        items,
                        command_id: cmd.id,
                        payload: DragEventPayload {
                            phase: DragPhase::Cancel,
                            payload,
                            surface_x: fin(sx),
                            surface_y: fin(sy),
                            over_surface: false,
                            target: None,
                            modifiers: KeyModifiers::NONE,
                        },
                    });
                }
            }
        }
        if let Some(Press::Drag { node, .. }) = &self.pointer.press {
            let laid_pos = laid.nodes.iter().position(|n| &n.id == node);
            let still_valid = laid_pos.is_some_and(|pos| pos >= floor && !hit::in_ignored_subtree(laid, &index, pos))
                && matches!(index.get(node).copied(), Some(Node::Slider(_)));
            if !still_valid
                && let Some(Press::Drag { node, prior }) = self.pointer.press.take()
            {
                drafts.restore(&surface, &node, prior);
                commands.drop_pending_live(&surface, &node, StreamKind::SliderScrub);
            }
        }
        if let Some(Press::Scrollbar { node, vertical, max_scroll, .. }) = &mut self.pointer.press {
            let laid_pos = laid.nodes.iter().position(|n| n.id == *node);
            let valid_pos = laid_pos.filter(|&pos| {
                pos >= floor
                    && !hit::in_ignored_subtree(laid, &index, pos)
                    && laid.nodes[pos].clip.is_some()
                    && laid.nodes[pos].max_scroll.is_some_and(|m| {
                        let axis = if *vertical { m.1 } else { m.0 };
                        axis.is_finite() && axis > 0.0
                    })
            });
            if let Some(pos) = valid_pos {
                if let Some(max) = laid.nodes[pos].max_scroll {
                    *max_scroll = if *vertical { max.1 } else { max.0 };
                }
            } else {
                self.pointer.press = None;
            }
        }
        if let Some(Press::Pointer { node, command, .. }) = &self.pointer.press {
            let laid_pos = laid.nodes.iter().position(|n| &n.id == node);
            let still_valid = laid_pos.is_some_and(|pos| !hit::in_ignored_subtree(laid, &index, pos))
                && index
                    .get(node)
                    .copied()
                    .and_then(node_on_pointer)
                    .is_some_and(|cmd_ref| matches!(cmd_ref, CommandRef::Id(r) if &r.id == command));
            if !still_valid {
                let node = node.clone();
                self.pointer.press = None;
                commands.drop_pending_move(&surface, &node);
            } else if let Some(pos) = laid_pos
                && pos < floor
                && let Some(Press::Pointer { node, command, last_payload, .. }) = self.pointer.press.take()
            {
                if let Some(located) = tree.locate(&node) {
                    commands.queue_cancel(QueuedCancel {
                        surface_key: surface,
                        surface_version: tree.resolved().document().version,
                        laid_node: node,
                        declared_source: located.declared,
                        items: located.items,
                        command_id: command,
                        payload: cancel_payload_of(&last_payload),
                    });
                } else {
                    commands.drop_pending_move(&surface, &node);
                }
            }
        }
    }

    pub(crate) fn focus_view(&self) -> Option<FocusView<'_>> {
        self.focus.view()
    }

    #[cfg(test)]
    pub(crate) fn focus(&self) -> &Focus {
        &self.focus
    }

    /// Drop the press in progress silently without emitting `PointerPhase::Cancel`: restores any
    /// Slider prior draft and drops any pending `PointerMove` sample for `Press::Pointer`.
    pub(crate) fn drop_press_silently(&mut self, surface: Option<&str>, drafts: &mut Drafts, commands: &mut Commands) {
        match self.pointer.press.take() {
            Some(Press::Drag { node, prior }) => {
                if let Some(surface) = surface {
                    drafts.restore(surface, &node, prior);
                    commands.drop_pending_live(surface, &node, StreamKind::SliderScrub);
                }
            }
            Some(Press::Pointer { node, .. }) => {
                if let Some(surface) = surface {
                    commands.drop_pending_move(surface, &node);
                }
            }
            _ => {}
        }
    }

    /// Cancel the press in progress, emitting `PointerPhase::Cancel` once when `Press::Pointer`
    /// was active. Takes `self.pointer.press` first so a subsequent `Focus(false)` after
    /// `PointerCancel` never double-emits `Cancel`.
    pub(crate) fn cancel_emitting(&mut self, seen: &Seen<'_>, owners: &mut Owners<'_>, now: Timestamp) -> Vec<Diagnostic> {
        let surface = seen.tree.resolved().document().record_key();
        match self.pointer.press.take() {
            Some(Press::Drag { node, prior }) => {
                owners.drafts.restore(&surface, &node, prior);
                owners.commands.drop_pending_live(&surface, &node, StreamKind::SliderScrub);
                Vec::new()
            }
            Some(Press::ItemDrag { source_node, cursor_at, payload, drag_cfg, .. }) => {
                self.drag_over.clear();
                if let Some(CommandRef::Id(cmd)) = &drag_cfg.on_cancel {
                    let (sx, sy) = sanitize_surface_coords(cursor_at);
                    let drag_payload = DragEventPayload {
                        phase: DragPhase::Cancel,
                        payload,
                        surface_x: fin(sx),
                        surface_y: fin(sy),
                        over_surface: false,
                        target: None,
                        modifiers: KeyModifiers::NONE,
                    };
                    owners.commands.activate_drag_discrete(
                        &source_node,
                        &cmd.id,
                        drag_payload,
                        seen.tree,
                        owners.drafts,
                        now,
                        owners.ids,
                        owners.port,
                        owners.ledger,
                    )
                } else {
                    Vec::new()
                }
            }
            Some(Press::Pointer { node, command, last_payload, .. }) => {
                owners.commands.drop_pending_move(&surface, &node);
                let payload = cancel_payload_of(&last_payload);
                owners.commands.activate_pointer_discrete(
                    &node,
                    &command,
                    payload,
                    seen.tree,
                    owners.drafts,
                    now,
                    owners.ids,
                    owners.port,
                    owners.ledger,
                )
            }
            _ => Vec::new(),
        }
    }

    fn update_hover(&mut self, at: (f32, f32), buttons: u32, seen: &Seen<'_>, now: Timestamp) {
        let want_drag_over = matches!(self.pointer.press, Some(Press::ItemDrag { .. }))
            || ((buttons & 1 != 0) && matches!(self.pointer.press, None | Some(Press::Pointer { .. })));
        let (hovered, drag_over, tooltip_node) = hit::hover_state_at(
            seen.rendered,
            seen.laid,
            seen.tree,
            seen.theme,
            seen.k(),
            at,
            self.session.as_ref(),
            want_drag_over,
        );
        self.hovered = hovered;
        self.drag_over = drag_over;
        if self.pointer.press.is_some() {
            self.tooltip = None;
        } else {
            match tooltip_node {
                Some(node) => match &mut self.tooltip {
                    Some(st) if st.node == node => {
                        if now < st.hover_since {
                            st.hover_since = now;
                            st.anchor_x = self.pointer_at.map(|p| p.0);
                        } else if now < st.hover_since.plus_ms(TOOLTIP_DELAY_MS as u32) {
                            st.anchor_x = self.pointer_at.map(|p| p.0);
                        }
                    }
                    _ => {
                        self.tooltip = Some(TooltipState {
                            node,
                            hover_since: now,
                            anchor_x: self.pointer_at.map(|p| p.0),
                        });
                    }
                },
                None => self.tooltip = None,
            }
        }
    }

    pub(crate) fn refresh_hover_after_scroll(
        &mut self,
        rendered: &Rendered,
        laid: &LaidTree,
        tree: &BoundTree,
        theme: &Theme,
        k: f32,
    ) {
        let Some(at) = self.pointer_at else {
            return;
        };
        let (hovered, _, _) = hit::hover_state_at(rendered, laid, tree, theme, k, at, self.session.as_ref(), false);
        self.hovered = hovered;
    }

    /// Route one event: pointer, wheel, key, window-focus, committed text and IME composition.
    /// The diagnostics are the activations' refusals or blocks.
    pub(crate) fn event(&mut self, event: &InputEvent, seen: &Seen<'_>, owners: &mut Owners<'_>, now: Timestamp) -> Vec<Diagnostic> {
        self.record_pointer(event);
        let surface = seen.tree.resolved().document().record_key();
        match event {
            InputEvent::PointerDown { at, button, modifiers } => {
                self.tooltip = None;
                let said = self.down(*at, *button, *modifiers, seen, owners, now, &surface);
                if !matches!(self.pointer.press, None | Some(Press::Pointer { .. }) | Some(Press::ItemDrag { .. })) {
                    self.drag_over.clear();
                }
                return said;
            }
            InputEvent::PointerMove { at, buttons, modifiers } => {
                let said = self.drag(*at, *modifiers, seen, owners, now, &surface);
                self.update_hover(*at, *buttons, seen, now);
                return said;
            }
            InputEvent::PointerUp { at, button, modifiers } => {
                if *button == PointerButton::Primary {
                    self.drag_over.clear();
                }
                return self.up(*at, *button, *modifiers, seen, owners, now, &surface);
            }
            InputEvent::CursorLeft => {
                self.clear_visual_state();
                match &mut self.pointer.press {
                    Some(Press::PendingDrag { .. }) => {
                        self.pointer.press = None;
                    }
                    Some(Press::ItemDrag { over_surface, .. }) => {
                        *over_surface = false;
                    }
                    _ => {}
                }
                return Vec::new();
            }
            InputEvent::PointerCancel => {
                self.drag_over.clear();
                self.tooltip = None;
                return self.cancel_emitting(seen, owners, now);
            }
            InputEvent::Wheel { at, delta, unit, modifiers } => {
                let scroll_before = owners.scroll.clone();
                let said = wheel(*at, *delta, *unit, *modifiers, self.session.as_ref(), seen, owners, now, &surface);
                if *owners.scroll != scroll_before {
                    self.clear_visual_state();
                }
                return said;
            }
            InputEvent::Key { key, modifiers, repeat } => {
                self.tooltip = None;
                let said = keys::key(
                    &mut self.focus,
                    &mut self.session,
                    &mut self.pointer.press,
                    *key,
                    *modifiers,
                    *repeat,
                    seen,
                    owners,
                    now,
                );
                if !matches!(self.pointer.press, Some(Press::Pointer { .. }) | Some(Press::ItemDrag { .. })) {
                    self.drag_over.clear();
                }
                self.drop_stale_select(seen.tree);
                return said;
            }
            InputEvent::Focus(window) => {
                self.focus.set_window(*window);
                if !window {
                    self.clear_visual_state();
                    let said = self.cancel_emitting(seen, owners, now);
                    if let Some(focused) = self.focus.node() {
                        owners.drafts.end_compose(&surface, focused);
                    }
                    return said;
                }
            }
            InputEvent::Text(text) => {
                if owners.commands.confirming().is_none() {
                    return self.text(text, seen, owners, now);
                }
            }
            InputEvent::Compose { text, cursor } => {
                if owners.commands.confirming().is_none() {
                    self.compose(text, *cursor, seen, owners);
                }
            }
        }
        Vec::new()
    }

    fn text(&self, text: &str, seen: &Seen<'_>, owners: &mut Owners<'_>, now: Timestamp) -> Vec<Diagnostic> {
        let Some(focused) = self.focus.node() else { return Vec::new() };
        let index = seen.tree.index();
        let Some(Node::TextInput(input)) = index.get(focused).copied() else { return Vec::new() };
        if edit::insert_text(seen.tree, owners.drafts, focused, input.multiline, text) {
            return notify_text_change(focused, input, seen, owners, now);
        }
        Vec::new()
    }

    fn compose(&self, text: &str, cursor: Option<(u32, u32)>, seen: &Seen<'_>, owners: &mut Owners<'_>) {
        let Some(focused) = self.focus.node() else { return };
        let index = seen.tree.index();
        let Some(Node::TextInput(_)) = index.get(focused).copied() else { return };
        edit::compose(seen.tree, owners.drafts, focused, text, cursor);
    }

    #[allow(clippy::too_many_arguments)]
    fn down(
        &mut self,
        at: (f32, f32),
        button: PointerButton,
        modifiers: Modifiers,
        seen: &Seen<'_>,
        owners: &mut Owners<'_>,
        now: Timestamp,
        surface: &str,
    ) -> Vec<Diagnostic> {
        // Multi-button chord rule: while any press is active, a different button is ignored.
        if let Some(active_button) = self.pointer.active_button()
            && active_button != button
        {
            return Vec::new();
        }
        // Same-button recovery: end any prior active press (emitting Cancel if Press::Pointer).
        let mut said = self.cancel_emitting(seen, owners, now);

        if owners.commands.confirming().is_some() {
            let index = seen.tree.index();
            let ignored = (!hit::session_visible(self.session.as_ref(), seen.rendered))
                .then(|| seen.tree.session_ids());
            let node = match resolve_down_hit(
                seen.rendered,
                seen.laid,
                seen.tree,
                seen.theme,
                &index,
                ignored.as_ref(),
                at,
                button,
                seen.k(),
                Some((owners.commands, surface)),
            ) {
                Some(DownHit::Pointer { node, .. }) => Some(node),
                Some(DownHit::Drag { node, .. }) => Some(node),
                Some(DownHit::Control(t)) => Some(t.node),
                None => match reach(seen.rendered, seen.laid, seen.tree, seen.theme, &index, ignored.as_ref(), at, seen.k()) {
                    Some(Reach::Node(i) | Reach::Scrim(i)) => Some(seen.laid.nodes[i].id.clone()),
                    None => None,
                },
            };
            said.push(Diagnostic {
                code: Code::ActivationBlocked,
                surface: surface.to_string(),
                node,
                detail: "a command is waiting for confirmation".into(),
            });
            return said;
        }

        let index = seen.tree.index();
        if button == PointerButton::Primary
            && let Some(sb_hit) = hit::scrollbar_hit_at(
                seen.rendered,
                seen.laid,
                seen.tree,
                seen.theme,
                owners.scroll,
                seen.scrollbar,
                seen.k(),
                at,
                self.session.as_ref(),
            )
        {
            let pointer_axis = if sb_hit.bar.vertical { at.1 } else { at.0 };
            let grab_offset = if sb_hit.on_thumb {
                pointer_axis - sb_hit.bar.thumb_origin
            } else {
                let g = sb_hit.bar.thumb_span * 0.5;
                if let Some(laid_node) = seen.laid.nodes.iter().find(|n| n.id == sb_hit.node)
                    && let Some(max) = laid_node.max_scroll
                {
                    let new_off = crate::render::scrollbar_drag_offset(
                        pointer_axis,
                        g,
                        sb_hit.bar.track_origin,
                        sb_hit.bar.track_span,
                        sb_hit.bar.thumb_span,
                        sb_hit.bar.max_scroll,
                    );
                    let cur = owners.scroll.of(laid_node);
                    let next = if sb_hit.bar.vertical { (cur.0, new_off) } else { (new_off, cur.1) };
                    owners.scroll.set(sb_hit.node.clone(), clamp(next, max));
                }
                g
            };
            self.pointer.press = Some(Press::Scrollbar {
                node: sb_hit.node,
                vertical: sb_hit.bar.vertical,
                grab_offset,
                track_origin: sb_hit.bar.track_origin,
                track_span: sb_hit.bar.track_span,
                thumb_span: sb_hit.bar.thumb_span,
                max_scroll: sb_hit.bar.max_scroll,
            });
            return said;
        }
        if hit::session_visible(self.session.as_ref(), seen.rendered)
            && let Some(session) = &mut self.session
        {
            if let Some(Reach::Node(i)) = reach(seen.rendered, seen.laid, seen.tree, seen.theme, &index, None, at, seen.k())
                && session.contains(seen.laid, i)
            {
                if button == PointerButton::Primary
                    && let Some(idx) = session.row_index(seen.laid, i)
                {
                    session.highlight = idx;
                    session.reveal = false;
                    let row_id = session.rows[idx].0.clone();
                    self.pointer.press = Some(Press::SessionRow(row_id));
                }
                return said;
            }
            self.session = None;
            return said;
        }

        let ignored = seen.tree.session_ids();
        let mut down_said = match resolve_down_hit(
            seen.rendered,
            seen.laid,
            seen.tree,
            seen.theme,
            &index,
            Some(&ignored),
            at,
            button,
            seen.k(),
            Some((owners.commands, surface)),
        ) {
            Some(DownHit::Pointer { node, command }) => {
                let old_focus = self.focus.node().cloned();
                self.focus.set(None, false);
                if let Some(old) = old_focus {
                    owners.drafts.end_compose(surface, &old);
                }
                let Some(rect) = placed_rect(seen.rendered, &node) else {
                    if self.session.as_ref().is_some_and(|s| self.focus.node() != Some(&s.owner)) {
                        self.session = None;
                    }
                    return said;
                };
                let (x, y, local_x, local_y, width, height) = compute_local_coords(at, rect);
                let (surface_x, surface_y) = sanitize_surface_coords(at);
                let (over_surface, hit_target) =
                    hit::pointer_hit(seen.rendered, seen.laid, seen.tree, seen.theme, seen.k(), at, self.session.as_ref());
                let payload = PointerEventPayload {
                    phase: PointerPhase::Down,
                    button: to_contract_button(button),
                    x: fin(x),
                    y: fin(y),
                    local_x: fin(local_x),
                    local_y: fin(local_y),
                    width: fin(width),
                    height: fin(height),
                    modifiers: to_contract_modifiers(modifiers),
                    surface_x: fin(surface_x),
                    surface_y: fin(surface_y),
                    over_surface,
                    target: hit_target,
                };
                let cmd_said = owners.commands.activate_pointer_discrete(
                    &node,
                    &command,
                    payload.clone(),
                    seen.tree,
                    owners.drafts,
                    now,
                    owners.ids,
                    owners.port,
                    owners.ledger,
                );
                if cmd_said.is_empty() {
                    self.pointer.press = Some(Press::Pointer {
                        node,
                        button,
                        command,
                        last_at: at,
                        last_modifiers: modifiers,
                        last_payload: payload,
                    });
                } else {
                    said.extend(cmd_said);
                }
                said
            }
            Some(DownHit::Drag { node, button_target }) => {
                let old_focus = self.focus.node().cloned();
                if button_target.is_some() {
                    self.focus.set(Some(node.clone()), false);
                } else {
                    self.focus.set(None, false);
                }
                if let Some(old) = old_focus
                    && self.focus.node() != Some(&old)
                {
                    owners.drafts.end_compose(surface, &old);
                }
                let Some(drag_cfg) = index.get(&node).copied().and_then(common).and_then(|c| c.drag.clone()) else {
                    if self.session.as_ref().is_some_and(|s| self.focus.node() != Some(&s.owner)) {
                        self.session = None;
                    }
                    return said;
                };
                let (declared_source, items) = match seen.tree.locate(&node) {
                    Some(located) => (located.declared, located.items),
                    None => (node.clone(), Vec::new()),
                };
                let grab_offset = placed_rect(seen.rendered, &node).map_or((0.0, 0.0), |r| {
                    let gx = if at.0.is_finite() && r.x.is_finite() { at.0 - r.x } else { 0.0 };
                    let gy = if at.1.is_finite() && r.y.is_finite() { at.1 - r.y } else { 0.0 };
                    (gx, gy)
                });
                let payload = match seen.tree.value(&node, Field::DragPayload) {
                    Some(Bound::Text(s)) => s.clone(),
                    _ => String::new(),
                };
                self.pointer.press = Some(Press::PendingDrag {
                    source_node: node,
                    declared_source,
                    items,
                    button_target,
                    down_at: at,
                    grab_offset,
                    threshold_px: drag_cfg.threshold_px.get(),
                    payload,
                    drag_cfg,
                });
                said
            }
            Some(DownHit::Control(hit)) => {
                let was_focused = self.focus.node() == Some(&hit.node);
                let old_focus = self.focus.node().cloned();
                if hit.control != Control::Scrim {
                    self.focus.set(Some(hit.node.clone()), false);
                }
                if let Some(old) = old_focus
                    && self.focus.node() != Some(&old)
                {
                    owners.drafts.end_compose(surface, &old);
                }
                self.pointer.press = match (hit.control, index.get(&hit.node)) {
                    (Control::Slider, Some(Node::Slider(slider))) => {
                        let value = placed_rect(seen.rendered, &hit.node).and_then(|rect| slider_value(slider, rect, at.0));
                        value.and_then(|value| {
                            if let Some(held) = owners.commands.refuses_change(seen.tree, &hit.node) {
                                said.push(held);
                                return None;
                            }
                            let prior = owners.drafts.get(surface, &hit.node).cloned();
                            let next_val = InputValue::Number(NumberValue { value: fin(value) });
                            let changed = prior.as_ref() != Some(&next_val);
                            owners.drafts.set(surface, &hit.node, next_val);
                            if changed {
                                said.extend(notify_slider_scrub(&hit.node, slider, seen, owners, now));
                            }
                            Some(Press::Drag { node: hit.node, prior })
                        })
                    }
                    (Control::TextInput, Some(Node::TextInput(ti))) => edit::place_at(
                        seen.tree,
                        seen.rendered,
                        owners.drafts,
                        &hit.node,
                        ti.multiline,
                        at,
                        was_focused && modifiers.shift,
                        owners.measure,
                    )
                    .map(|anchor| Press::Select { node: hit.node, anchor }),
                    _ => Some(Press::Target(hit)),
                };
                said
            }
            None => {
                if button == PointerButton::Primary {
                    let old_focus = self.focus.node().cloned();
                    self.focus.set(None, false);
                    if let Some(old) = old_focus {
                        owners.drafts.end_compose(surface, &old);
                    }
                }
                said
            }
        };
        if self.session.as_ref().is_some_and(|s| self.focus.node() != Some(&s.owner)) {
            self.session = None;
        }
        let _ = &mut down_said;
        down_said
    }

    fn drag(
        &mut self,
        at: (f32, f32),
        modifiers: Modifiers,
        seen: &Seen<'_>,
        owners: &mut Owners<'_>,
        now: Timestamp,
        surface: &str,
    ) -> Vec<Diagnostic> {
        if owners.commands.confirming().is_some() {
            return Vec::new();
        }
        let index = seen.tree.index();
        match &mut self.pointer.press {
            Some(Press::Pointer { node, button, command, last_at, last_modifiers, last_payload }) => {
                let c_button = to_contract_button(*button);
                let c_mods = to_contract_modifiers(modifiers);
                let (surface_x, surface_y) = sanitize_surface_coords(at);
                let (over_surface, hit_target) =
                    hit::pointer_hit(seen.rendered, seen.laid, seen.tree, seen.theme, seen.k(), at, self.session.as_ref());
                let rect = placed_rect(seen.rendered, node);
                let (x, y, local_x, local_y, width, height) = match rect {
                    Some(r) => {
                        let (x, y, lx, ly, w, h) = compute_local_coords(at, r);
                        (fin(x), fin(y), fin(lx), fin(ly), fin(w), fin(h))
                    }
                    None => (
                        last_payload.x,
                        last_payload.y,
                        last_payload.local_x,
                        last_payload.local_y,
                        last_payload.width,
                        last_payload.height,
                    ),
                };
                let payload = PointerEventPayload {
                    phase: PointerPhase::Move,
                    button: c_button,
                    x,
                    y,
                    local_x,
                    local_y,
                    width,
                    height,
                    modifiers: c_mods,
                    surface_x: fin(surface_x),
                    surface_y: fin(surface_y),
                    over_surface,
                    target: hit_target,
                };
                *last_at = at;
                *last_modifiers = modifiers;
                *last_payload = payload.clone();
                if rect.is_none() {
                    return Vec::new();
                }
                return owners.commands.activate_pointer_move(
                    node,
                    command,
                    at,
                    payload,
                    seen.tree,
                    owners.drafts,
                    now,
                    owners.ids,
                    owners.port,
                    owners.ledger,
                );
            }
            Some(Press::PendingDrag { down_at, threshold_px, .. }) => {
                let dist = f64::from(at.0 - down_at.0).hypot(f64::from(at.1 - down_at.1));
                if !(dist.is_finite() && dist >= *threshold_px) {
                    return Vec::new();
                }
                let Some(Press::PendingDrag {
                    source_node,
                    declared_source,
                    items,
                    grab_offset,
                    payload,
                    drag_cfg,
                    ..
                }) = self.pointer.press.take()
                else {
                    unreachable!();
                };
                let payload = match seen.tree.value(&source_node, Field::DragPayload) {
                    Some(Bound::Text(s)) => s.clone(),
                    _ => payload,
                };
                let (over_surface, hit_target) =
                    hit::pointer_hit(seen.rendered, seen.laid, seen.tree, seen.theme, seen.k(), at, self.session.as_ref());
                self.pointer.press = Some(Press::ItemDrag {
                    source_node: source_node.clone(),
                    declared_source,
                    items,
                    grab_offset,
                    cursor_at: at,
                    over_surface,
                    payload: payload.clone(),
                    drag_cfg: drag_cfg.clone(),
                });
                if let Some(CommandRef::Id(cmd)) = &drag_cfg.on_drag_start {
                    let (surface_x, surface_y) = sanitize_surface_coords(at);
                    let drag_payload = DragEventPayload {
                        phase: DragPhase::Start,
                        payload,
                        surface_x: fin(surface_x),
                        surface_y: fin(surface_y),
                        over_surface,
                        target: hit_target,
                        modifiers: to_contract_modifiers(modifiers),
                    };
                    return owners.commands.activate_drag_discrete(
                        &source_node,
                        &cmd.id,
                        drag_payload,
                        seen.tree,
                        owners.drafts,
                        now,
                        owners.ids,
                        owners.port,
                        owners.ledger,
                    );
                }
                return Vec::new();
            }
            Some(Press::ItemDrag { cursor_at, over_surface, .. }) => {
                *cursor_at = at;
                *over_surface =
                    hit::pointer_hit(seen.rendered, seen.laid, seen.tree, seen.theme, seen.k(), at, self.session.as_ref()).0;
                return Vec::new();
            }
            Some(Press::Drag { node, .. }) => {
                let Some(Node::Slider(slider)) = index.get(node) else { return Vec::new() };
                if let Some(held) = owners.commands.refuses_change(seen.tree, node) {
                    return vec![held];
                }
                if let Some(value) = placed_rect(seen.rendered, node).and_then(|rect| slider_value(slider, rect, at.0)) {
                    let next_val = InputValue::Number(NumberValue { value: fin(value) });
                    let changed = owners.drafts.get(surface, node) != Some(&next_val);
                    owners.drafts.set(surface, node, next_val);
                    if changed {
                        return notify_slider_scrub(node, slider, seen, owners, now);
                    }
                }
            }
            Some(Press::Scrollbar { node, vertical, grab_offset, track_origin, track_span, thumb_span, max_scroll }) => {
                if let Some(idx) = seen.laid.nodes.iter().position(|n| &n.id == node) {
                    if let Some(bar) = hit::scrollbar_bar_for_node(
                        seen.rendered,
                        seen.laid,
                        idx,
                        owners.scroll,
                        seen.scrollbar,
                        seen.k(),
                        *vertical,
                    ) {
                        *track_origin = bar.track_origin;
                        *track_span = bar.track_span;
                        *thumb_span = bar.thumb_span;
                        *max_scroll = bar.max_scroll;
                    }
                    let laid_node = &seen.laid.nodes[idx];
                    if let Some(max) = laid_node.max_scroll {
                        let pointer_axis = if *vertical { at.1 } else { at.0 };
                        let new_off = crate::render::scrollbar_drag_offset(
                            pointer_axis,
                            *grab_offset,
                            *track_origin,
                            *track_span,
                            *thumb_span,
                            *max_scroll,
                        );
                        let cur = owners.scroll.of(laid_node);
                        let next = if *vertical { (cur.0, new_off) } else { (new_off, cur.1) };
                        owners.scroll.set(node.clone(), clamp(next, max));
                    }
                }
                return Vec::new();
            }
            Some(Press::Select { node, anchor }) => {
                if self.session.is_none()
                    && self.focus.node() == Some(node)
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

    #[allow(clippy::too_many_arguments)]
    fn up(
        &mut self,
        at: (f32, f32),
        button: PointerButton,
        modifiers: Modifiers,
        seen: &Seen<'_>,
        owners: &mut Owners<'_>,
        now: Timestamp,
        surface: &str,
    ) -> Vec<Diagnostic> {
        if let Some(active_button) = self.pointer.active_button()
            && active_button != button
        {
            return Vec::new();
        }
        // Active Press::Pointer Up runs even while confirming is open so release never deadlocks.
        if matches!(&self.pointer.press, Some(Press::Pointer { button: b, .. }) if *b == button) {
            let Some(Press::Pointer { node, button, command, last_payload, .. }) = self.pointer.press.take() else {
                unreachable!();
            };
            let c_button = to_contract_button(button);
            let c_mods = to_contract_modifiers(modifiers);
            let (surface_x, surface_y) = sanitize_surface_coords(at);
            let (over_surface, hit_target) =
                hit::pointer_hit(seen.rendered, seen.laid, seen.tree, seen.theme, seen.k(), at, self.session.as_ref());
            let (x, y, local_x, local_y, width, height) = match placed_rect(seen.rendered, &node) {
                Some(rect) => {
                    let (x, y, lx, ly, w, h) = compute_local_coords(at, rect);
                    (fin(x), fin(y), fin(lx), fin(ly), fin(w), fin(h))
                }
                None => (
                    last_payload.x,
                    last_payload.y,
                    last_payload.local_x,
                    last_payload.local_y,
                    last_payload.width,
                    last_payload.height,
                ),
            };
            let payload = PointerEventPayload {
                phase: PointerPhase::Up,
                button: c_button,
                x,
                y,
                local_x,
                local_y,
                width,
                height,
                modifiers: c_mods,
                surface_x: fin(surface_x),
                surface_y: fin(surface_y),
                over_surface,
                target: hit_target,
            };
            return owners.commands.activate_pointer_discrete(
                &node,
                &command,
                payload,
                seen.tree,
                owners.drafts,
                now,
                owners.ids,
                owners.port,
                owners.ledger,
            );
        }
        if button != PointerButton::Primary {
            return Vec::new();
        }
        // Active Press::ItemDrag Up runs even while confirming is open so drag release never deadlocks.
        if matches!(&self.pointer.press, Some(Press::ItemDrag { .. })) {
            let Some(Press::ItemDrag { source_node, payload, drag_cfg, .. }) = self.pointer.press.take() else {
                unreachable!();
            };
            let (over_surface, drop_target) =
                hit::pointer_hit(seen.rendered, seen.laid, seen.tree, seen.theme, seen.k(), at, self.session.as_ref());
            if let CommandRef::Id(cmd) = &drag_cfg.on_drop {
                let (surface_x, surface_y) = sanitize_surface_coords(at);
                let drag_payload = DragEventPayload {
                    phase: DragPhase::Drop,
                    payload,
                    surface_x: fin(surface_x),
                    surface_y: fin(surface_y),
                    over_surface,
                    target: drop_target,
                    modifiers: to_contract_modifiers(modifiers),
                };
                return owners.commands.activate_drag_discrete(
                    &source_node,
                    &cmd.id,
                    drag_payload,
                    seen.tree,
                    owners.drafts,
                    now,
                    owners.ids,
                    owners.port,
                    owners.ledger,
                );
            }
            return Vec::new();
        }
        // Active non-pointer press clears cleanly on Up while confirming is open without emitting activation.
        if owners.commands.confirming().is_some() {
            self.drop_press_silently(Some(surface), owners.drafts, owners.commands);
            return Vec::new();
        }
        let activation = match self.pointer.press.take() {
            None
            | Some(Press::Select { .. })
            | Some(Press::Pointer { .. })
            | Some(Press::ItemDrag { .. })
            | Some(Press::Scrollbar { .. }) => {
                return Vec::new();
            }
            Some(Press::PendingDrag { button_target: Some(pressed), .. }) => {
                let ignored = (!hit::session_visible(self.session.as_ref(), seen.rendered))
                    .then(|| seen.tree.session_ids());
                if target(seen.rendered, seen.laid, seen.tree, seen.theme, &seen.tree.index(), ignored.as_ref(), at, seen.k()).as_ref() != Some(&pressed) {
                    return Vec::new();
                }
                Activation { node: pressed.node, kind: ActivationKind::Press }
            }
            Some(Press::PendingDrag { button_target: None, .. }) => return Vec::new(),
            // A drag commits the draft it wrote, wherever the pointer is let go.
            Some(Press::Drag { node, .. }) => match owners.drafts.get(surface, &node) {
                Some(value) => Activation { node, kind: ActivationKind::Change(value.clone()) },
                None => return Vec::new(),
            },
            Some(Press::Target(pressed)) => {
                let ignored = (!hit::session_visible(self.session.as_ref(), seen.rendered))
                    .then(|| seen.tree.session_ids());
                if target(seen.rendered, seen.laid, seen.tree, seen.theme, &seen.tree.index(), ignored.as_ref(), at, seen.k()).as_ref() != Some(&pressed) {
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
                let Some(Reach::Node(i)) = reach(seen.rendered, seen.laid, seen.tree, seen.theme, &index, None, at, seen.k()) else {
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

#[derive(Clone, Copy)]
pub(super) enum ScrollMove {
    Delta(f32),
    Page(f32),
    Start,
    End,
}

pub(super) fn line_px_for(k: f32, body_line: f32) -> f32 {
    body_line * k
}

pub(super) fn line_px(seen: &Seen<'_>) -> f32 {
    line_px_for(seen.k(), seen.line)
}

fn next_scroll_axis(node: &LaidNode, axis: usize, mv: ScrollMove, scroll: &ScrollOffsets) -> Option<(f32, f32)> {
    if let ScrollMove::Delta(d) = mv
        && (!d.is_finite() || d == 0.0)
    {
        return None;
    }
    let max = node.max_scroll?;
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
    (next != held).then_some(next)
}

fn try_scroll_axis(node: &LaidNode, axis: usize, mv: ScrollMove, scroll: &mut ScrollOffsets) -> bool {
    let Some(next) = next_scroll_axis(node, axis, mv, scroll) else {
        return false;
    };
    scroll.set(node.id.clone(), next);
    true
}

/// Read-only parity check matching `try_scroll_axis` in `wheel()`: whether the laid node at `idx`
/// has remaining scroll travel along the requested wheel axes.
#[allow(clippy::too_many_arguments)]
pub(super) fn can_scroll_axis(
    laid: &LaidTree,
    scroll: &ScrollOffsets,
    idx: usize,
    delta_x: f64,
    delta_y: f64,
    unit: thing_contract::WheelUnit,
    k: f32,
    line: f32,
) -> bool {
    let Some(node) = laid.nodes.get(idx) else {
        return false;
    };
    if node.max_scroll.is_none() {
        return false;
    }
    let per = match unit {
        thing_contract::WheelUnit::Units => k,
        thing_contract::WheelUnit::Lines => line_px_for(k, line),
    };
    next_scroll_axis(node, 0, ScrollMove::Delta(delta_x as f32 * per), scroll).is_some()
        || next_scroll_axis(node, 1, ScrollMove::Delta(delta_y as f32 * per), scroll).is_some()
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
        if try_scroll_axis(node, axis, mv, scroll) {
            break;
        }
        over = node.parent.map(|parent| parent as usize);
    }
}

/// Axis-aware wheel routing: walks up from `hit::reach` stopping at `modal_floor`:
/// - On `on_wheel`: stops immediately and invokes `Commands::activate_wheel` (consumes both axes;
///   ancestor `Overflow::Scroll` never scrolls).
/// - On `max_scroll`: attempts `try_scroll_axis` on requested `dx`/`dy`; if scroll offset actually
///   changed (remaining travel > 0), stops; else bubbles to any ancestor `on_wheel` or outer scroller.
#[allow(clippy::too_many_arguments)]
fn wheel(
    at: (f32, f32),
    delta: (f32, f32),
    unit: WheelUnit,
    modifiers: Modifiers,
    session: Option<&SessionOverlay>,
    seen: &Seen<'_>,
    owners: &mut Owners<'_>,
    now: Timestamp,
    surface: &str,
) -> Vec<Diagnostic> {
    let index = seen.tree.index();
    let session_vis = hit::session_visible(session, seen.rendered);
    let ignored = (!session_vis).then(|| seen.tree.session_ids());
    if owners.commands.confirming().is_some() {
        let node = match reach(seen.rendered, seen.laid, seen.tree, seen.theme, &index, ignored.as_ref(), at, seen.k()) {
            Some(Reach::Node(i) | Reach::Scrim(i)) => Some(seen.laid.nodes[i].id.clone()),
            None => None,
        };
        return vec![Diagnostic {
            code: Code::ActivationBlocked,
            surface: surface.to_string(),
            node,
            detail: "a command is waiting for confirmation".into(),
        }];
    }
    let floor = hit::modal_floor(seen.laid, &index, &seen.rendered.hidden_by_host);
    let Some(Reach::Node(start)) = reach(seen.rendered, seen.laid, seen.tree, seen.theme, &index, ignored.as_ref(), at, seen.k()) else {
        return Vec::new();
    };
    if session_vis
        && let Some(session) = session
        && !session.contains(seen.laid, start)
    {
        return Vec::new();
    }
    let per = match unit {
        WheelUnit::Units => seen.k(),
        WheelUnit::Lines => line_px(seen),
    };
    let mut cur = Some(start);
    while let Some(idx) = cur {
        if idx < floor {
            break;
        }
        let laid_node = &seen.laid.nodes[idx];
        if let Some(node) = index.get(&laid_node.id).copied()
            && let Some(CommandRef::Id(cmd)) = node_on_wheel(node)
        {
            let Some(rect) = placed_rect(seen.rendered, &laid_node.id) else {
                return Vec::new();
            };
            return owners.commands.activate_wheel(
                &laid_node.id,
                &cmd.id,
                at,
                rect,
                f64::from(delta.0),
                f64::from(delta.1),
                to_contract_wheel_unit(unit),
                to_contract_modifiers(modifiers),
                seen.tree,
                owners.drafts,
                now,
                owners.ids,
                owners.port,
                owners.ledger,
            );
        }
        if laid_node.max_scroll.is_some() {
            let moved_x = try_scroll_axis(laid_node, 0, ScrollMove::Delta(delta.0 * per), owners.scroll);
            let moved_y = try_scroll_axis(laid_node, 1, ScrollMove::Delta(delta.1 * per), owners.scroll);
            if moved_x || moved_y {
                return Vec::new();
            }
        }
        cur = laid_node.parent.map(|parent| parent as usize);
    }
    Vec::new()
}
