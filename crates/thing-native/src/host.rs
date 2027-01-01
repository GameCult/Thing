//! Multi-session tile host (`AnsuzHost`, `ProviderConn`, `CardSlot`, `PromotedModal`)
//! over `thing-core`, `thing-state`, and `thing_contract::wire::ws`.
//!
//! Each `ProviderConn` owns an isolated `RecordStore` and `BoundedInvocationMap` (cap 4096);
//! all `Core` instances share one `HbGpuMeasure` behind `SharedMeasure` whose `set_theme` is a
//! no-op so creating or rebuilding cards never resets fonts or theme.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

use cultcache_rs::check_payload_depth;
use thing_contract::wire::{self, ws};
use thing_contract::{
    CommandResult, DatabaseEntry, SurfaceDocument, WIDGET_MANIFEST_KEY, WIDGET_MANIFEST_SCHEMA,
    WidgetManifest, WidgetSpan, decode_widget_manifest, provider_of_surface_key,
    validate_widget_manifest,
};
use thing_core::command::{Confirming, HostEffect};
use thing_core::diagnostic::Diagnostic;
use thing_core::input::{CursorShape, HostHints, ImeRequest, InputEvent, Modifiers, PointerButton};
use thing_core::layout::{Constraint, FontId, Leaf, Measure, Rect, TextLayout, TextRequest};
use thing_core::port::{Address, Change, IdSource, Lookup, Record, StatePort};
use thing_core::render::{CornerRadii, RenderIr, RenderOp};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_hbgpu::HbGpuMeasure;
use thing_state::RecordStore;

use crate::backdrop::{BackdropPanel, collect_backdrop_panels};
use crate::commands::{WidgetChromeState, confirm_bar_ops, widget_chrome_ops};
use crate::mosaic::{
    BentoTileSpec, CardPort, CardPortState, GridConfig, ProviderConfig, ProviderPillInfo,
    ProviderPillStatus, ProvidersConfig, bento_content_height, host_header_ops, layout_bento,
    merge_render_ir, modal_backdrop_panel, modal_close_button_rect, modal_rect, modal_scrim_ops,
    modal_surface_ops, mosaic_area, mosaic_scrollbar_ops, offline_tile_ops,
    reconnecting_badge_ops, rect_contains,
};
use crate::ws_client::{EventWake, NativeEventKind, WsHandle};

pub const MAX_ISSUED_INVOCATIONS: usize = 4096;

#[derive(Default)]
struct SeqIds(u128);

impl IdSource for SeqIds {
    fn fill(&mut self, bytes: &mut [u8; 16]) {
        self.0 = self.0.wrapping_add(1);
        *bytes = self.0.to_be_bytes();
    }
}

/// Shared `HbGpuMeasure` across all `CardSlot` and `PromotedModal` `Core`s.
///
/// `Measure::set_theme` is intentionally a NO-OP so `Core::new` (which calls
/// `measure.set_theme(&Theme::std())`) never resets the host's configured fonts/theme.
#[derive(Clone)]
pub struct SharedMeasure(pub Arc<Mutex<HbGpuMeasure>>);

impl SharedMeasure {
    pub fn new(measure: HbGpuMeasure) -> Self {
        Self(Arc::new(Mutex::new(measure)))
    }
}

impl Measure for SharedMeasure {
    fn set_theme(&mut self, _theme: &Theme) {}

    fn measure(&mut self, leaf: &Leaf, constraint: Constraint) -> (f32, f32) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .measure(leaf, constraint)
    }

    fn text(&mut self, request: &TextRequest, width: f32) -> TextLayout {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .text(request, width)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeConfirming {
    pub surface: String,
    pub node: String,
    pub command: String,
    pub text: String,
}

impl From<&Confirming> for NativeConfirming {
    fn from(c: &Confirming) -> Self {
        Self {
            surface: c.surface.clone(),
            node: c.node.as_str().to_owned(),
            command: c.command.as_str().to_owned(),
            text: c.text.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NativeFrame {
    pub ir: RenderIr,
    pub backdrop_panels: Vec<BackdropPanel>,
    pub diagnostics: Vec<Diagnostic>,
    pub next_wake: Option<Timestamp>,
    pub outbound_frames: Vec<(u64, Vec<u8>)>,
    pub effects: Vec<(u64, HostEffect)>,
    pub ime: Option<ImeRequest>,
    pub clipboard: Option<String>,
    pub hints: HostHints,
    pub confirming: Option<NativeConfirming>,
    pub show_host_header: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardTarget {
    Card(u64),
    Modal(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileTarget {
    Card { conn_id: u64, slot_id: u64 },
    Modal,
}

#[derive(Debug)]
pub struct BoundedInvocationMap {
    map: HashMap<String, (CardTarget, String)>,
    order: VecDeque<String>,
    cap: usize,
}

impl Default for BoundedInvocationMap {
    fn default() -> Self {
        Self::with_capacity(MAX_ISSUED_INVOCATIONS)
    }
}

impl BoundedInvocationMap {
    pub fn with_capacity(cap: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            cap: cap.max(1),
        }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }

    pub fn get(&self, invocation_id: &str) -> Option<&(CardTarget, String)> {
        self.map.get(invocation_id)
    }

    pub fn insert(&mut self, invocation_id: String, target: CardTarget, provider_id: String) {
        if let Some(entry) = self.map.get_mut(&invocation_id) {
            *entry = (target, provider_id);
            return;
        }
        while self.map.len() >= self.cap {
            if let Some(oldest) = self.order.pop_front() {
                self.map.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(invocation_id.clone());
        self.map.insert(invocation_id, (target, provider_id));
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnState {
    Connecting,
    Connected,
    Reconnecting { since: Instant, last_error: String },
    Offline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameApplyOutcome {
    pub admitted: bool,
    pub dirty: bool,
    pub teardown_modal: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WsEventEffect {
    pub dirty: bool,
    pub cleared_ime: bool,
    pub closed_modal: bool,
}

pub(crate) fn verify_contract_record(
    provider_id: &str,
    record_key: &str,
    record: &Record,
) -> Result<(), String> {
    match record {
        Record::Surface(doc) => {
            if doc.provider_id.as_str() != provider_id {
                return Err(format!(
                    "surface provider_id {:?} does not match frame provider {:?}",
                    doc.provider_id.as_str(),
                    provider_id
                ));
            }
            if doc.record_key() != record_key {
                return Err(format!(
                    "surface record_key {:?} does not match frame key {:?}",
                    doc.record_key(),
                    record_key
                ));
            }
            Ok(())
        }
        Record::Composition(doc) => {
            if doc.publisher != provider_id {
                return Err(format!(
                    "composition publisher {:?} does not match frame provider {:?}",
                    doc.publisher, provider_id
                ));
            }
            if doc.record_key() != record_key {
                return Err(format!(
                    "composition record_key {:?} does not match frame key {:?}",
                    doc.record_key(),
                    record_key
                ));
            }
            Ok(())
        }
        Record::Catalog(doc) => {
            if doc.provider_id.as_str() != provider_id {
                return Err(format!(
                    "catalog provider_id {:?} does not match frame provider {:?}",
                    doc.provider_id.as_str(),
                    provider_id
                ));
            }
            if doc.record_key() != record_key {
                return Err(format!(
                    "catalog record_key {:?} does not match frame key {:?}",
                    doc.record_key(),
                    record_key
                ));
            }
            Ok(())
        }
        Record::Result(doc) => {
            if provider_id.is_empty() {
                return Err("result frame provider_id cannot be empty".into());
            }
            if doc.invocation_id().is_empty() {
                return Err("result invocation_id cannot be empty".into());
            }
            if doc.record_key() != record_key {
                return Err(format!(
                    "result record_key {:?} does not match frame key {:?}",
                    doc.record_key(),
                    record_key
                ));
            }
            Ok(())
        }
        Record::State { .. } => Err("state record is not a contract record".into()),
    }
}

pub fn extract_result_invocation_id(key: &str) -> Option<&str> {
    let rest = key.strip_prefix("thing:result:")?;
    let (inv_id, seq_str) = rest.rsplit_once('.')?;
    if inv_id.is_empty() {
        return None;
    }
    let seq: u64 = seq_str.parse().ok()?;
    (seq >= 1).then_some(inv_id)
}

pub struct CardSlot {
    pub slot_id: u64,
    pub widget_id: String,
    pub title: String,
    pub surface_key: String,
    pub provider_id: String,
    pub span: WidgetSpan,
    pub order: i32,
    pub core: Core,
    pub port_state: CardPortState,
    pending: Vec<InputEvent>,
    captured_button: Option<PointerButton>,
    pointer_handler_press: Option<PointerButton>,
    core_press_ended: bool,
    drawn_once: bool,
    needs_focus_sync: bool,
    window_focused: bool,
    pub last_rect: Option<Rect>,
    pub last_ir: RenderIr,
}

impl CardSlot {
    #[allow(clippy::too_many_arguments)]
    fn new(
        slot_id: u64,
        widget_id: String,
        title: String,
        surface_key: String,
        provider_id: String,
        span: WidgetSpan,
        order: i32,
        client: &str,
        timeout_ms: u32,
        measure: SharedMeasure,
        theme: &Theme,
        window_focused: bool,
    ) -> Self {
        let mut config = Config::new(client);
        if timeout_ms > 0 {
            config.invocation_timeout_ms = timeout_ms;
        }
        let mut core = Core::new(config, Box::new(measure));
        core.set_theme(theme.clone());
        core.show(provider_id.clone(), surface_key.clone());
        Self {
            slot_id,
            widget_id,
            title,
            surface_key,
            provider_id,
            span,
            order,
            core,
            port_state: CardPortState::default(),
            pending: Vec::new(),
            captured_button: None,
            pointer_handler_press: None,
            core_press_ended: false,
            drawn_once: false,
            needs_focus_sync: !window_focused,
            window_focused,
            last_rect: None,
            last_ir: RenderIr::default(),
        }
    }

    pub fn push_event(&mut self, event: InputEvent) {
        match &event {
            InputEvent::Focus(focused) => {
                self.window_focused = *focused;
                self.needs_focus_sync = !self.drawn_once;
                if !*focused {
                    self.captured_button = None;
                    self.pointer_handler_press = None;
                    self.core_press_ended = true;
                }
            }
            InputEvent::PointerDown { at, button, .. } => {
                if self.captured_button.is_none() || self.captured_button == Some(*button) {
                    self.captured_button = Some(*button);
                    let would_start = if self.core_press_ended {
                        self.core.would_start_pointer_press_fresh(*at, *button)
                    } else {
                        self.core.would_start_pointer_press(*at, *button)
                    };
                    self.pointer_handler_press = would_start.then_some(*button);
                }
            }
            InputEvent::PointerUp { button, .. } => {
                if self.captured_button == Some(*button) {
                    self.captured_button = None;
                    self.pointer_handler_press = None;
                    self.core_press_ended = true;
                }
            }
            InputEvent::PointerCancel => {
                self.captured_button = None;
                self.pointer_handler_press = None;
                self.core_press_ended = true;
            }
            _ => {}
        }
        if matches!(event, InputEvent::PointerMove { .. }) {
            if let Some(last @ InputEvent::PointerMove { .. }) = self.pending.last_mut() {
                *last = event;
                return;
            }
        }
        self.pending.push(event);
    }

    fn clear_pending(&mut self) {
        self.pending.clear();
        self.core_press_ended = false;
        self.captured_button = self.core.active_press_button();
        self.pointer_handler_press = if self.core.has_active_pointer_press() {
            self.captured_button
        } else {
            None
        };
    }

    #[cfg(test)]
    pub(crate) fn pending_events(&self) -> &[InputEvent] {
        &self.pending
    }

    pub fn has_active_press(&self) -> bool {
        self.captured_button.is_some()
    }

    pub fn is_pointer_handler_press(&self) -> bool {
        self.pointer_handler_press.is_some()
    }

    fn frame(
        &mut self,
        now_ms: i64,
        viewport_w: f32,
        viewport_h: f32,
        scale: f32,
        store: &mut RecordStore,
        ids: &mut SeqIds,
    ) -> thing_core::FrameOutput {
        let had_drawn = self.drawn_once;
        let mut events = std::mem::take(&mut self.pending);
        if self.needs_focus_sync {
            events.insert(0, InputEvent::Focus(self.window_focused));
        }
        let mut port = CardPort {
            store,
            state: &mut self.port_state,
        };
        let output = self.core.frame(
            FrameInput {
                now: Timestamp(now_ms),
                viewport: (viewport_w.max(1.0), viewport_h.max(1.0)),
                scale,
                events,
            },
            Ports {
                state: &mut port,
                ids,
            },
        );
        self.core_press_ended = false;
        self.captured_button = self.core.active_press_button();
        self.pointer_handler_press = if self.core.has_active_pointer_press() {
            self.captured_button
        } else {
            None
        };
        if had_drawn {
            self.needs_focus_sync = false;
        }
        if !output.ir.ops.is_empty() {
            self.drawn_once = true;
        }
        self.last_ir = output.ir.clone();
        output
    }
}

pub struct PromotedModal {
    pub conn_id: u64,
    pub card: CardSlot,
    pub previous_focus: Option<TileTarget>,
}

pub struct ProviderConn {
    pub conn_id: u64,
    pub config_id: String,
    pub label: String,
    pub url: String,
    pub order: i32,
    pub default_span: WidgetSpan,
    pub conn_state: ConnState,
    pub ws: Option<WsHandle>,
    pub outbound_tx: Option<mpsc::SyncSender<Vec<u8>>>,
    pub store: RecordStore,
    pub manifest: Option<WidgetManifest>,
    pub manifest_error: Option<String>,
    pub mounted_fallback_key: Option<String>,
    pub cards: Vec<CardSlot>,
    pub issued_invocations: BoundedInvocationMap,
    client: String,
    timeout_ms: u32,
    measure: SharedMeasure,
    theme: Theme,
    ids: SeqIds,
    next_slot_id: Arc<AtomicU64>,
}

impl ProviderConn {
    #[allow(clippy::too_many_arguments)]
    fn new(
        conn_id: u64,
        cfg: ProviderConfig,
        conn_state: ConnState,
        client: String,
        timeout_ms: u32,
        measure: SharedMeasure,
        theme: Theme,
        next_slot_id: Arc<AtomicU64>,
    ) -> Self {
        Self {
            conn_id,
            config_id: cfg.id,
            label: cfg.label,
            url: cfg.url,
            order: cfg.order,
            default_span: cfg.default_span,
            conn_state,
            ws: None,
            outbound_tx: None,
            store: RecordStore::new(),
            manifest: None,
            manifest_error: None,
            mounted_fallback_key: None,
            cards: Vec::new(),
            issued_invocations: BoundedInvocationMap::default(),
            client,
            timeout_ms,
            measure,
            theme,
            ids: SeqIds::default(),
            next_slot_id,
        }
    }

    pub fn set_outbound_sender(&mut self, tx: Option<mpsc::SyncSender<Vec<u8>>>) {
        self.outbound_tx = tx;
    }

    fn alloc_slot_id(&self) -> u64 {
        self.next_slot_id.fetch_add(1, Ordering::Relaxed)
    }

    fn is_connected(&self) -> bool {
        self.conn_state == ConnState::Connected
    }

    pub fn pill_status(&self) -> ProviderPillStatus {
        if self.manifest_error.is_some() {
            return ProviderPillStatus::Error;
        }
        match self.conn_state {
            ConnState::Connected => ProviderPillStatus::Live,
            ConnState::Connecting => ProviderPillStatus::Connecting,
            ConnState::Reconnecting { .. } => ProviderPillStatus::Reconnecting,
            ConnState::Offline => ProviderPillStatus::Error,
        }
    }

    fn fanout_store_changes(&mut self, modal: Option<&mut PromotedModal>) -> bool {
        let changes = self.store.drain();
        route_changes(
            &self.issued_invocations,
            self.conn_id,
            &mut self.cards,
            modal,
            changes,
        )
    }

    fn reconcile_manifest_cards(&mut self, manifest: &WidgetManifest, window_focused: bool) {
        let mut sorted: Vec<_> = manifest.widgets.iter().enumerate().collect();
        sorted.sort_by(|(ia, a), (ib, b)| a.order.cmp(&b.order).then_with(|| ia.cmp(ib)));

        let mut old_cards = std::mem::take(&mut self.cards);
        let mut new_cards = Vec::with_capacity(sorted.len());

        for (_, w) in sorted {
            if let Some(pos) = old_cards.iter().position(|c| c.surface_key == w.surface_key) {
                let mut surviving = old_cards.swap_remove(pos);
                surviving.widget_id = w.id.clone();
                surviving.title = w.title.clone();
                surviving.span = w.span;
                surviving.order = w.order;
                new_cards.push(surviving);
            } else {
                let provider_id = provider_of_surface_key(&w.surface_key)
                    .unwrap_or(&manifest.provider_id)
                    .to_owned();
                new_cards.push(CardSlot::new(
                    self.alloc_slot_id(),
                    w.id.clone(),
                    w.title.clone(),
                    w.surface_key.clone(),
                    provider_id,
                    w.span,
                    w.order,
                    &self.client,
                    self.timeout_ms,
                    self.measure.clone(),
                    &self.theme,
                    window_focused,
                ));
            }
        }

        for mut removed in old_cards {
            removed.port_state.release_all(&mut self.store);
        }
        self.cards = new_cards;
    }

    fn reconcile_fallback_card(&mut self, window_focused: bool) {
        let Some(surface_key) = self.mounted_fallback_key.clone() else {
            for mut card in self.cards.drain(..) {
                card.port_state.release_all(&mut self.store);
            }
            return;
        };

        if self.cards.len() == 1 && self.cards[0].surface_key == surface_key {
            return;
        }

        let mut old_cards = std::mem::take(&mut self.cards);
        if let Some(pos) = old_cards.iter().position(|c| c.surface_key == surface_key) {
            let mut surviving = old_cards.swap_remove(pos);
            surviving.span = self.default_span;
            surviving.order = 0;
            self.cards.push(surviving);
        } else {
            let provider_id = provider_of_surface_key(&surface_key)
                .unwrap_or(&self.config_id)
                .to_owned();
            self.cards.push(CardSlot::new(
                self.alloc_slot_id(),
                "fallback".to_owned(),
                self.label.clone(),
                surface_key,
                provider_id,
                self.default_span,
                0,
                &self.client,
                self.timeout_ms,
                self.measure.clone(),
                &self.theme,
                window_focused,
            ));
        }

        for mut removed in old_cards {
            removed.port_state.release_all(&mut self.store);
        }
    }

    pub fn on_ws_connected(&mut self) {
        self.conn_state = ConnState::Connected;
        for mut card in self.cards.drain(..) {
            card.port_state.release_all(&mut self.store);
        }
        self.store = RecordStore::new();
        self.issued_invocations.clear();
        self.manifest = None;
        self.manifest_error = None;
        self.mounted_fallback_key = None;
    }

    pub fn on_ws_disconnected(&mut self, last_error: String) {
        self.conn_state = ConnState::Reconnecting {
            since: Instant::now(),
            last_error,
        };
    }

    pub fn apply_ws_frame(
        &mut self,
        bytes: &[u8],
        window_focused: bool,
        mut modal: Option<&mut PromotedModal>,
    ) -> Result<FrameApplyOutcome, String> {
        let frame = ws::decode(bytes).map_err(|e| e.to_string())?;
        match frame {
            ws::Frame::SchemaCatalog {
                schema_name,
                members,
            } => {
                let evicted = self
                    .store
                    .register_schema(schema_name.clone(), members)
                    .map_err(|e| e.to_string())?;
                let delivered = self.fanout_store_changes(modal.as_deref_mut());
                let mut teardown_modal = false;
                if schema_name == WIDGET_MANIFEST_SCHEMA && evicted {
                    self.manifest = None;
                    self.manifest_error = None;
                    self.reconcile_fallback_card(window_focused);
                    teardown_modal = true;
                }
                Ok(FrameApplyOutcome {
                    admitted: evicted,
                    dirty: evicted || delivered,
                    teardown_modal,
                })
            }
            ws::Frame::AdmitContract {
                provider_id,
                schema_name,
                record_key,
                stored_at,
                payload,
            } => {
                // Pre-validate CommandResult invocation ownership BEFORE calling admit_contract so
                // unknown/evicted/wrong-provider results never accumulate in RecordStore.refused.
                if schema_name == CommandResult::SCHEMA_NAME {
                    let Some(inv_id) = extract_result_invocation_id(&record_key) else {
                        return Err(format!("invalid CommandResult record_key {record_key:?}"));
                    };
                    let Some((_, expected_provider)) = self.issued_invocations.get(inv_id) else {
                        return Err(format!(
                            "result for unknown or unissued invocation {inv_id:?}"
                        ));
                    };
                    if expected_provider != &provider_id {
                        return Err(format!(
                            "result provider {provider_id:?} does not match invocation provider {expected_provider:?}"
                        ));
                    }
                }
                let address = Address {
                    provider: provider_id.clone(),
                    schema: schema_name.clone(),
                    key: record_key.clone(),
                };
                let issued = &self.issued_invocations;
                self.store
                    .admit_contract(address.clone(), payload, &stored_at, |record| {
                        verify_contract_record(&provider_id, &record_key, record)?;
                        if let Record::Result(doc) = record {
                            let expected = issued.get(doc.invocation_id()).ok_or_else(|| {
                                format!(
                                    "result for unknown or unissued invocation {:?}",
                                    doc.invocation_id()
                                )
                            })?;
                            if expected.1 != provider_id {
                                return Err(format!(
                                    "result provider {:?} does not match invocation provider {:?}",
                                    provider_id, expected.1
                                ));
                            }
                        }
                        Ok(())
                    });
                let delivered = self.fanout_store_changes(modal);
                let present = matches!(self.store.read(&address), Lookup::Present(_));
                Ok(FrameApplyOutcome {
                    admitted: present,
                    dirty: present || delivered,
                    teardown_modal: false,
                })
            }
            ws::Frame::AdmitState {
                provider_id,
                schema_name,
                record_key,
                payload,
            } => {
                let is_manifest_target =
                    schema_name == WIDGET_MANIFEST_SCHEMA && record_key == WIDGET_MANIFEST_KEY;
                if is_manifest_target {
                    if let Some(existing) = &self.manifest {
                        if existing.provider_id != provider_id {
                            return Err(format!(
                                "refused manifest update from {:?}: active manifest belongs to {:?}",
                                provider_id, existing.provider_id
                            ));
                        }
                    }
                }
                let address = Address {
                    provider: provider_id.clone(),
                    schema: schema_name.clone(),
                    key: record_key.clone(),
                };
                if let Err(e) = check_payload_depth(&payload) {
                    let err = format!("depth refused: {e}");
                    if is_manifest_target {
                        self.store.remove(&address);
                        self.manifest = None;
                        for mut c in self.cards.drain(..) {
                            c.port_state.release_all(&mut self.store);
                        }
                        self.manifest_error = Some(err.clone());
                    }
                    return Err(err);
                }
                self.store
                    .admit_registered_state(address.clone(), payload.clone());
                let delivered = self.fanout_store_changes(modal.as_deref_mut());

                // Fail closed: verify RecordStore actually admitted the record.
                if !matches!(self.store.read(&address), Lookup::Present(_)) {
                    let err = format!(
                        "AdmitState refused by RecordStore for ({provider_id}, {schema_name}, {record_key})"
                    );
                    if is_manifest_target {
                        self.store.remove(&address);
                        self.manifest = None;
                        for mut c in self.cards.drain(..) {
                            c.port_state.release_all(&mut self.store);
                        }
                        self.manifest_error = Some(err.clone());
                    }
                    return Err(err);
                }

                if is_manifest_target {
                    let manifest = match decode_widget_manifest(&payload) {
                        Ok(m) => m,
                        Err(e) => {
                            self.store.remove(&address);
                            self.manifest = None;
                            for mut c in self.cards.drain(..) {
                                c.port_state.release_all(&mut self.store);
                            }
                            self.manifest_error = Some(e.clone());
                            return Err(e);
                        }
                    };
                    if let Err(e) = validate_widget_manifest(&provider_id, &record_key, &manifest)
                    {
                        self.store.remove(&address);
                        self.manifest = None;
                        for mut c in self.cards.drain(..) {
                            c.port_state.release_all(&mut self.store);
                        }
                        self.manifest_error = Some(e.clone());
                        return Err(e);
                    }
                    self.manifest_error = None;
                    let teardown_modal = modal.as_ref().is_some_and(|m| {
                        m.conn_id == self.conn_id
                            && !manifest
                                .allowed_modal_keys
                                .iter()
                                .any(|k| k == &m.card.surface_key)
                    });
                    self.reconcile_manifest_cards(&manifest, window_focused);
                    self.manifest = Some(manifest);
                    return Ok(FrameApplyOutcome {
                        admitted: true,
                        dirty: true,
                        teardown_modal,
                    });
                }

                Ok(FrameApplyOutcome {
                    admitted: true,
                    dirty: true || delivered,
                    teardown_modal: false,
                })
            }
            ws::Frame::RemoveRecord {
                provider_id,
                schema_name,
                record_key,
            } => {
                let address = Address {
                    provider: provider_id.clone(),
                    schema: schema_name.clone(),
                    key: record_key.clone(),
                };
                self.store.remove(&address);
                let delivered = self.fanout_store_changes(modal.as_deref_mut());
                let mut teardown_modal = false;
                if schema_name == WIDGET_MANIFEST_SCHEMA && record_key == WIDGET_MANIFEST_KEY {
                    if self
                        .manifest
                        .as_ref()
                        .is_some_and(|m| m.provider_id == provider_id)
                    {
                        self.manifest = None;
                        self.manifest_error = None;
                        self.reconcile_fallback_card(window_focused);
                        teardown_modal = true;
                    } else if self.manifest.is_none() {
                        self.manifest_error = None;
                    }
                } else if schema_name == SurfaceDocument::SCHEMA_NAME
                    && modal.as_ref().is_some_and(|m| {
                        m.conn_id == self.conn_id
                            && m.card.surface_key == record_key
                            && m.card.provider_id == provider_id
                    })
                {
                    teardown_modal = true;
                }
                Ok(FrameApplyOutcome {
                    admitted: true,
                    dirty: true || delivered || teardown_modal,
                    teardown_modal,
                })
            }
            ws::Frame::MountSurface {
                provider_id,
                surface_key,
            } => {
                let Some(key_provider) = provider_of_surface_key(&surface_key) else {
                    return Err(format!("invalid surface key {surface_key:?}"));
                };
                if key_provider != provider_id {
                    return Err(format!(
                        "surface key provider {key_provider:?} does not match frame provider {provider_id:?}"
                    ));
                }
                self.mounted_fallback_key = Some(surface_key);
                if self.manifest.is_none() {
                    self.reconcile_fallback_card(window_focused);
                }
                Ok(FrameApplyOutcome {
                    admitted: true,
                    dirty: true,
                    teardown_modal: false,
                })
            }
            ws::Frame::CommandInvocation { .. } => {
                Err("inbound CommandInvocation (0x10) frame is invalid on client".into())
            }
        }
    }
}

#[derive(Clone, Debug)]
struct PlacedTileEntry {
    conn_id: u64,
    slot_id: Option<u64>,
    connected: bool,
    label: String,
    status_text: String,
    is_error: bool,
    reconnecting_overlay: bool,
    rect: Rect,
}

fn route_changes(
    issued_invocations: &BoundedInvocationMap,
    conn_id: u64,
    cards: &mut [CardSlot],
    mut modal: Option<&mut PromotedModal>,
    changes: impl IntoIterator<Item = Change>,
) -> bool {
    let mut delivered = false;
    for change in changes {
        let address = match &change {
            Change::Upsert(e) => &e.address,
            Change::Delete(a) => a,
            Change::Refused(r) => &r.address,
        };
        if address.schema.as_str() == CommandResult::SCHEMA_NAME {
            if let Some(inv_id) = extract_result_invocation_id(address.key.as_str()) {
                if let Some((target, _)) = issued_invocations.get(inv_id) {
                    match *target {
                        CardTarget::Card(slot_id) => {
                            if let Some(card) = cards.iter_mut().find(|c| c.slot_id == slot_id) {
                                if card.port_state.matches(address) {
                                    card.port_state.queue.push_back(change);
                                    delivered = true;
                                }
                            }
                        }
                        CardTarget::Modal(slot_id) => {
                            if let Some(m) = modal.as_deref_mut() {
                                if m.conn_id == conn_id
                                    && m.card.slot_id == slot_id
                                    && m.card.port_state.matches(address)
                                {
                                    m.card.port_state.queue.push_back(change);
                                    delivered = true;
                                }
                            }
                        }
                    }
                }
            }
            continue;
        }

        for card in cards.iter_mut() {
            if card.port_state.matches(address) {
                card.port_state.queue.push_back(change.clone());
                delivered = true;
            }
        }
        if let Some(m) = modal.as_deref_mut() {
            if m.conn_id == conn_id && m.card.port_state.matches(address) {
                m.card.port_state.queue.push_back(change);
                delivered = true;
            }
        }
    }
    delivered
}

fn admit_local_failed_result(
    store: &mut RecordStore,
    card: &mut CardSlot,
    inv: &thing_contract::CommandInvocation,
    provider: &str,
    reason: &str,
) -> Result<Vec<Change>, String> {
    let result = CommandResult::failed(inv, thing_contract::Seq::first(), reason);
    let (result_key, result_payload) =
        wire::encode_result(&result).map_err(|e| format!("result encode failed: {e}"))?;
    let stored_at = if thing_contract::is_timestamp_text(&inv.issued_at) {
        inv.issued_at.as_str()
    } else {
        "2026-01-01T00:00:00Z"
    };
    let address = Address {
        provider: provider.to_owned(),
        schema: CommandResult::SCHEMA_NAME.to_owned(),
        key: result_key.clone(),
    };
    store.admit_contract_checked(address.clone(), result_payload, stored_at, |record| {
        verify_contract_record(provider, &result_key, record)
    })?;
    let mut extra_changes = Vec::new();
    for change in store.drain() {
        let addr = match &change {
            Change::Upsert(e) => &e.address,
            Change::Delete(a) => a,
            Change::Refused(r) => &r.address,
        };
        if addr == &address {
            if card.port_state.matches(addr) {
                card.port_state.queue.push_back(change);
            }
        } else {
            extra_changes.push(change);
        }
    }
    Ok(extra_changes)
}

pub struct AnsuzHost {
    demo_mode: bool,
    grid: GridConfig,
    providers: Vec<ProviderConn>,
    modal: Option<PromotedModal>,
    measure: SharedMeasure,
    theme: Theme,
    next_conn_id: u64,
    pointer_capture: Option<(TileTarget, PointerButton)>,
    hovered_target: Option<TileTarget>,
    focused_tile: Option<TileTarget>,
    confirm_owner: Option<TileTarget>,
    window_focused: bool,
    last_layout: Vec<PlacedTileEntry>,
    last_viewport: (f32, f32),
    mosaic_scroll_y: f32,
    last_max_scroll_y: f32,
    modal_close_hovered: bool,
    modal_close_pressed: bool,
    scrim_pressed: bool,
}

impl AnsuzHost {
    pub fn new_demo(client: impl Into<String>, timeout_ms: u32) -> Self {
        let client = client.into();
        let theme = Theme::std();
        let mut raw_measure = HbGpuMeasure::new();
        raw_measure.set_theme(&theme);
        let measure = SharedMeasure::new(raw_measure);
        let next_slot_id = Arc::new(AtomicU64::new(1));
        let demo_cfg = ProviderConfig {
            id: "demo".to_owned(),
            label: "Demo".to_owned(),
            url: "ws://127.0.0.1:0/demo".to_owned(),
            order: 0,
            enabled: true,
            default_span: WidgetSpan::s2x2(),
        };
        let conn = ProviderConn::new(
            1,
            demo_cfg,
            ConnState::Connected,
            client,
            timeout_ms,
            measure.clone(),
            theme.clone(),
            next_slot_id,
        );
        Self {
            demo_mode: true,
            grid: GridConfig::default(),
            providers: vec![conn],
            modal: None,
            measure,
            theme,
            next_conn_id: 2,
            pointer_capture: None,
            hovered_target: None,
            focused_tile: None,
            confirm_owner: None,
            window_focused: true,
            last_layout: Vec::new(),
            last_viewport: (1280.0, 760.0),
            mosaic_scroll_y: 0.0,
            last_max_scroll_y: 0.0,
            modal_close_hovered: false,
            modal_close_pressed: false,
            scrim_pressed: false,
        }
    }

    pub fn new_providers(
        client: impl Into<String>,
        timeout_ms: u32,
        cfg: ProvidersConfig,
    ) -> Self {
        let client = client.into();
        let theme = Theme::std();
        let mut raw_measure = HbGpuMeasure::new();
        raw_measure.set_theme(&theme);
        let measure = SharedMeasure::new(raw_measure);
        let next_slot_id = Arc::new(AtomicU64::new(1));
        let mut next_conn_id = 1u64;
        let mut providers = Vec::with_capacity(cfg.providers.len());
        for p in cfg.providers {
            let conn_id = next_conn_id;
            next_conn_id += 1;
            providers.push(ProviderConn::new(
                conn_id,
                p,
                ConnState::Connecting,
                client.clone(),
                timeout_ms,
                measure.clone(),
                theme.clone(),
                Arc::clone(&next_slot_id),
            ));
        }
        Self {
            demo_mode: false,
            grid: cfg.grid,
            providers,
            modal: None,
            measure,
            theme,
            next_conn_id,
            pointer_capture: None,
            hovered_target: None,
            focused_tile: None,
            confirm_owner: None,
            window_focused: true,
            last_layout: Vec::new(),
            last_viewport: (1280.0, 760.0),
            mosaic_scroll_y: 0.0,
            last_max_scroll_y: 0.0,
            modal_close_hovered: false,
            modal_close_pressed: false,
            scrim_pressed: false,
        }
    }

    pub fn new_single_url(
        client: impl Into<String>,
        timeout_ms: u32,
        url: String,
    ) -> Result<Self, String> {
        let cfg = ProvidersConfig::single_url(url)?;
        Ok(Self::new_providers(client, timeout_ms, cfg))
    }

    pub fn spawn_all_ws<W: EventWake + Clone>(&mut self, wake: W) -> Result<(), String> {
        if self.demo_mode {
            return Ok(());
        }
        for p in &mut self.providers {
            if p.ws.is_some() {
                continue;
            }
            let handle = WsHandle::spawn(p.conn_id, p.url.clone(), wake.clone())?;
            p.outbound_tx = Some(handle.outbound_sender());
            p.ws = Some(handle);
        }
        Ok(())
    }

    pub fn request_reconnect_all(&self) {
        for p in &self.providers {
            if let Some(ws) = &p.ws {
                ws.request_reconnect();
            }
        }
    }

    pub fn shutdown_all_ws(&mut self) {
        for p in &mut self.providers {
            if let Some(mut ws) = p.ws.take() {
                ws.shutdown();
            }
            p.outbound_tx = None;
        }
    }

    pub fn is_demo(&self) -> bool {
        self.demo_mode
    }

    pub fn providers(&self) -> &[ProviderConn] {
        &self.providers
    }

    pub fn providers_mut(&mut self) -> &mut [ProviderConn] {
        &mut self.providers
    }

    pub fn provider(&self, conn_id: u64) -> Option<&ProviderConn> {
        self.providers.iter().find(|p| p.conn_id == conn_id)
    }

    pub fn provider_mut(&mut self, conn_id: u64) -> Option<&mut ProviderConn> {
        self.providers.iter_mut().find(|p| p.conn_id == conn_id)
    }

    pub fn primary_conn_id(&self) -> u64 {
        self.providers.first().map_or(1, |p| p.conn_id)
    }

    pub fn modal(&self) -> Option<&PromotedModal> {
        self.modal.as_ref()
    }

    pub fn has_modal(&self) -> bool {
        self.modal.is_some()
    }

    pub fn show_host_header(&self) -> bool {
        self.providers.len() > 1 || self.providers.iter().any(|p| p.manifest.is_some())
    }

    pub fn window_focused(&self) -> bool {
        self.window_focused
    }

    pub fn focused_tile(&self) -> Option<TileTarget> {
        self.focused_tile
    }

    pub fn pointer_capture(&self) -> Option<TileTarget> {
        self.pointer_capture.map(|(target, _)| target)
    }

    pub fn captured_button(&self) -> Option<PointerButton> {
        if let Some((_, button)) = self.pointer_capture {
            return Some(button);
        }
        if self.modal_close_pressed || self.scrim_pressed {
            return Some(PointerButton::Primary);
        }
        None
    }

    pub fn mosaic_scroll_y(&self) -> f32 {
        self.mosaic_scroll_y
    }

    pub fn max_scroll_y(&self) -> f32 {
        self.last_max_scroll_y
    }

    pub fn register_font(
        &mut self,
        bytes: Vec<u8>,
        wght: f32,
        wdth: f32,
        slnt: f32,
    ) -> Result<FontId, String> {
        self.measure
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .register_font(bytes, wght, wdth, slnt)
            .map_err(|e| e.to_string())
    }

    pub fn set_font_fallback(
        &mut self,
        font_ids: &[FontId],
        inherit_axes: bool,
    ) -> Result<(), String> {
        self.measure
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_font_fallback(font_ids, inherit_axes)
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme.clone();
        self.measure
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_theme(&self.theme);
        for p in &mut self.providers {
            p.theme = theme.clone();
            for c in &mut p.cards {
                c.core.set_theme(theme.clone());
            }
        }
        if let Some(m) = &mut self.modal {
            m.card.core.set_theme(theme);
        }
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    pub fn with_measure_mut<R>(&mut self, f: impl FnOnce(&mut HbGpuMeasure, &Theme) -> R) -> R {
        let mut guard = self.measure.0.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut guard, &self.theme)
    }

    pub fn measure_text(&mut self, request: &TextRequest, width: f32) -> TextLayout {
        self.measure
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .text(request, width)
    }

    pub fn reset_demo(&mut self) {
        if let Some(p) = self.providers.first_mut() {
            p.on_ws_connected();
        }
        self.modal = None;
        self.pointer_capture = None;
        self.hovered_target = None;
        self.focused_tile = None;
        self.confirm_owner = None;
        self.mosaic_scroll_y = 0.0;
        self.last_max_scroll_y = 0.0;
        self.last_layout.clear();
        self.modal_close_hovered = false;
        self.modal_close_pressed = false;
        self.scrim_pressed = false;
        let _ = self.next_conn_id;
    }

    fn slot_mut(&mut self, target: TileTarget) -> Option<&mut CardSlot> {
        match target {
            TileTarget::Modal => self.modal.as_mut().map(|m| &mut m.card),
            TileTarget::Card { conn_id, slot_id } => self
                .providers
                .iter_mut()
                .find(|p| p.conn_id == conn_id)
                .and_then(|p| p.cards.iter_mut().find(|c| c.slot_id == slot_id)),
        }
    }

    fn slot_ref(&self, target: TileTarget) -> Option<&CardSlot> {
        match target {
            TileTarget::Modal => self.modal.as_ref().map(|m| &m.card),
            TileTarget::Card { conn_id, slot_id } => self
                .providers
                .iter()
                .find(|p| p.conn_id == conn_id)
                .and_then(|p| p.cards.iter().find(|c| c.slot_id == slot_id)),
        }
    }

    fn target_rect(&self, target: TileTarget) -> Option<(Rect, bool)> {
        match target {
            TileTarget::Modal => {
                let m = self.modal.as_ref()?;
                let connected = self
                    .provider(m.conn_id)
                    .is_some_and(ProviderConn::is_connected);
                Some((
                    modal_rect(self.last_viewport.0, self.last_viewport.1),
                    connected,
                ))
            }
            TileTarget::Card { conn_id, slot_id } => {
                let entry = self
                    .last_layout
                    .iter()
                    .find(|e| e.conn_id == conn_id && e.slot_id == Some(slot_id))?;
                let connected = self
                    .provider(conn_id)
                    .is_some_and(ProviderConn::is_connected);
                Some((entry.rect, connected))
            }
        }
    }

    fn target_at(&self, pos: (f32, f32), over_chrome: bool) -> Option<TileTarget> {
        if over_chrome {
            return None;
        }
        if self.modal.is_some() {
            let m_rect = modal_rect(self.last_viewport.0, self.last_viewport.1);
            if rect_contains(modal_close_button_rect(m_rect), pos) {
                return None;
            }
            if rect_contains(m_rect, pos) {
                return Some(TileTarget::Modal);
            }
            return None;
        }
        let show_header = self.show_host_header();
        if show_header
            && !rect_contains(
                mosaic_area(self.last_viewport.0, self.last_viewport.1, true),
                pos,
            )
        {
            return None;
        }
        for entry in &self.last_layout {
            if rect_contains(entry.rect, pos) {
                if entry.connected {
                    if let Some(slot_id) = entry.slot_id {
                        return Some(TileTarget::Card {
                            conn_id: entry.conn_id,
                            slot_id,
                        });
                    }
                }
                return None;
            }
        }
        None
    }

    fn emit_cursor_left_to_hovered(&mut self) -> bool {
        let Some(prev) = self.hovered_target.take() else {
            return false;
        };
        if let Some(slot) = self.slot_mut(prev) {
            slot.push_event(InputEvent::CursorLeft);
        }
        true
    }

    fn clear_targets_for_conn(&mut self, conn_id: u64, send_pointer_cancel: bool) -> WsEventEffect {
        let mut effect = WsEventEffect::default();
        if send_pointer_cancel {
            if let Some(conn) = self.provider_mut(conn_id) {
                for card in &mut conn.cards {
                    card.clear_pending();
                }
            }
            if let Some(m) = &mut self.modal {
                if m.conn_id == conn_id {
                    m.card.clear_pending();
                }
            }
        }
        if matches!(self.hovered_target, Some(TileTarget::Card { conn_id: c, .. }) if c == conn_id)
            || (matches!(self.hovered_target, Some(TileTarget::Modal))
                && self.modal.as_ref().is_some_and(|m| m.conn_id == conn_id))
        {
            if send_pointer_cancel {
                self.emit_cursor_left_to_hovered();
            } else {
                self.hovered_target = None;
            }
        }
        if let Some((
            TileTarget::Card {
                conn_id: cap_conn,
                slot_id,
            },
            _,
        )) = self.pointer_capture
        {
            if cap_conn == conn_id {
                if send_pointer_cancel {
                    if let Some(card) = self.slot_mut(TileTarget::Card { conn_id, slot_id }) {
                        card.push_event(InputEvent::PointerCancel);
                    }
                }
                self.pointer_capture = None;
            }
        }
        if matches!(self.pointer_capture, Some((TileTarget::Modal, _)))
            && self.modal.as_ref().is_some_and(|m| m.conn_id == conn_id)
        {
            if send_pointer_cancel {
                if let Some(m) = &mut self.modal {
                    m.card.push_event(InputEvent::PointerCancel);
                }
            }
            self.pointer_capture = None;
        }
        if matches!(self.confirm_owner, Some(TileTarget::Card { conn_id: c, .. }) if c == conn_id)
            || (matches!(self.confirm_owner, Some(TileTarget::Modal))
                && self.modal.as_ref().is_some_and(|m| m.conn_id == conn_id))
        {
            self.confirm_owner = None;
        }
        if matches!(self.focused_tile, Some(TileTarget::Card { conn_id: c, .. }) if c == conn_id) {
            self.focused_tile = None;
            if self.modal.is_none() {
                effect.cleared_ime = true;
            }
        }
        if self.modal.as_ref().is_some_and(|m| m.conn_id == conn_id) {
            self.close_modal();
            effect.closed_modal = true;
            effect.cleared_ime = true;
        }
        effect
    }

    pub fn drain_ws_events(&mut self) -> WsEventEffect {
        const MAX_DRAIN_WS_EVENTS: usize = 256;
        let mut events = Vec::new();
        let mut budget_hit = false;
        loop {
            let mut progressed = false;
            for p in &self.providers {
                if events.len() >= MAX_DRAIN_WS_EVENTS {
                    budget_hit = true;
                    break;
                }
                if let Some(ws) = &p.ws {
                    if let Some(ev) = ws.try_recv_event() {
                        events.push(ev);
                        progressed = true;
                    }
                }
            }
            if budget_hit || !progressed {
                break;
            }
        }
        if budget_hit {
            for p in &self.providers {
                if let Some(ws) = &p.ws {
                    if ws.inbound_len() > 0 {
                        ws.trigger_wake();
                    }
                }
            }
        }
        let mut combined = WsEventEffect::default();
        for ev in events {
            if let NativeEventKind::WsDisconnected(ref reason) = ev.kind {
                log::info!("WS conn {} disconnected: {reason}", ev.conn_id);
            }
            let eff = self.on_ws_event(ev.conn_id, ev.kind);
            combined.dirty |= eff.dirty;
            combined.cleared_ime |= eff.cleared_ime;
            combined.closed_modal |= eff.closed_modal;
        }
        combined
    }

    pub fn on_ws_event(&mut self, conn_id: u64, kind: NativeEventKind) -> WsEventEffect {
        match kind {
            NativeEventKind::WsConnected => {
                let mut effect = self.clear_targets_for_conn(conn_id, false);
                if let Some(conn) = self.provider_mut(conn_id) {
                    conn.on_ws_connected();
                }
                effect.dirty = true;
                effect
            }
            NativeEventKind::WsDisconnected(reason) => {
                let mut effect = self.clear_targets_for_conn(conn_id, true);
                if let Some(conn) = self.provider_mut(conn_id) {
                    conn.on_ws_disconnected(reason);
                }
                effect.dirty = true;
                effect
            }
            NativeEventKind::WsFrame(bytes) => {
                let modal_before = self.modal.as_ref().map(|m| m.conn_id);
                let focus_before = self.focused_tile;
                match self.apply_ws_frame_for(conn_id, &bytes) {
                    Ok(outcome) => {
                        let closed_modal = modal_before == Some(conn_id) && self.modal.is_none();
                        let cleared_ime = closed_modal
                            || (focus_before.is_some()
                                && self.focused_tile != focus_before
                                && self.focused_tile.is_none());
                        WsEventEffect {
                            dirty: outcome.dirty,
                            cleared_ime,
                            closed_modal,
                        }
                    }
                    Err(err) => {
                        log::warn!("refused WS frame on conn {conn_id}: {err}");
                        // Tear down modal if manifest error occurred on this conn.
                        if self
                            .provider(conn_id)
                            .is_some_and(|p| p.manifest_error.is_some())
                        {
                            if self.modal.as_ref().is_some_and(|m| m.conn_id == conn_id) {
                                self.close_modal();
                            }
                            let closed_modal =
                                modal_before == Some(conn_id) && self.modal.is_none();
                            let cleared_ime = closed_modal
                                || (focus_before.is_some()
                                    && self.focused_tile != focus_before
                                    && self.focused_tile.is_none());
                            return WsEventEffect {
                                dirty: true,
                                cleared_ime,
                                closed_modal,
                            };
                        }
                        WsEventEffect::default()
                    }
                }
            }
        }
    }

    pub fn apply_ws_frame_for(
        &mut self,
        conn_id: u64,
        bytes: &[u8],
    ) -> Result<FrameApplyOutcome, String> {
        let window_focused = self.window_focused;
        let mut modal = self.modal.take();
        let res = {
            let Some(conn) = self.providers.iter_mut().find(|p| p.conn_id == conn_id) else {
                self.modal = modal;
                return Err(format!("unknown connection id {conn_id}"));
            };
            conn.apply_ws_frame(bytes, window_focused, modal.as_mut())
        };
        self.modal = modal;

        match res {
            Ok(outcome) => {
                if outcome.teardown_modal && self.modal.as_ref().is_some_and(|m| m.conn_id == conn_id)
                {
                    self.close_modal();
                }
                self.reconcile_active_targets();
                Ok(outcome)
            }
            Err(err) => {
                if self
                    .provider(conn_id)
                    .is_some_and(|p| p.manifest_error.is_some())
                    && self.modal.as_ref().is_some_and(|m| m.conn_id == conn_id)
                {
                    self.close_modal();
                }
                self.reconcile_active_targets();
                Err(err)
            }
        }
    }

    /// Convenience helper for single-provider / `--demo` callers.
    pub fn apply_ws_frame(&mut self, bytes: &[u8]) -> Result<bool, String> {
        let cid = self.primary_conn_id();
        self.apply_ws_frame_for(cid, bytes).map(|o| o.admitted)
    }

    fn reconcile_active_targets(&mut self) {
        if let Some((target, _)) = self.pointer_capture {
            if self.slot_ref(target).is_none() {
                self.pointer_capture = None;
            }
        }
        if let Some(target) = self.hovered_target {
            if self.slot_ref(target).is_none() {
                self.hovered_target = None;
            }
        }
        if let Some(target) = self.confirm_owner {
            if self.slot_ref(target).is_none() {
                self.confirm_owner = None;
            }
        }
        if let Some(target) = self.focused_tile {
            if self.slot_ref(target).is_none() {
                self.focused_tile = None;
            }
        }
    }

    fn switch_focus(&mut self, next: Option<TileTarget>) {
        if self.focused_tile == next {
            return;
        }
        if let Some(old) = self.focused_tile {
            if let Some(slot) = self.slot_mut(old) {
                slot.push_event(InputEvent::Focus(false));
            }
        }
        self.focused_tile = next;
        if let Some(new_target) = next {
            let wf = self.window_focused;
            if let Some(slot) = self.slot_mut(new_target) {
                slot.push_event(InputEvent::Focus(wf));
            }
        }
    }

    fn ensure_focus_owner(&mut self) -> Option<TileTarget> {
        if self.modal.is_some() {
            return Some(TileTarget::Modal);
        }
        if let Some(target) = self.focused_tile {
            if self.slot_ref(target).is_some() {
                return Some(target);
            }
        }
        let first = self
            .last_layout
            .iter()
            .find_map(|e| e.connected.then_some(e.slot_id).flatten().map(|slot_id| TileTarget::Card {
                conn_id: e.conn_id,
                slot_id,
            }))
            .or_else(|| {
                self.providers.iter().find_map(|p| {
                    p.is_connected()
                        .then(|| {
                            p.cards.first().map(|c| TileTarget::Card {
                                conn_id: p.conn_id,
                                slot_id: c.slot_id,
                            })
                        })
                        .flatten()
                })
            });
        if let Some(t) = first {
            self.switch_focus(Some(t));
        }
        first
    }

    pub fn open_modal_surface(&mut self, conn_id: u64, key: &str) -> Result<(), String> {
        let (provider_id, client, timeout_ms, measure, theme, slot_id) = {
            let conn = self
                .provider(conn_id)
                .ok_or_else(|| format!("unknown conn_id {conn_id}"))?;
            if !conn.is_connected() {
                return Err(format!("provider {conn_id} is not connected"));
            }
            let manifest = conn
                .manifest
                .as_ref()
                .ok_or_else(|| "cannot open modal without WidgetManifest".to_owned())?;
            if provider_of_surface_key(key) != Some(manifest.provider_id.as_str()) {
                return Err(format!(
                    "modal surface_key {key:?} is not owned by provider {:?}",
                    manifest.provider_id
                ));
            }
            if !manifest.allowed_modal_keys.iter().any(|k| k == key) {
                return Err(format!(
                    "modal surface_key {key:?} is not in allowed_modal_keys"
                ));
            }
            (
                manifest.provider_id.clone(),
                conn.client.clone(),
                conn.timeout_ms,
                conn.measure.clone(),
                conn.theme.clone(),
                conn.alloc_slot_id(),
            )
        };

        if let Some((cap, _)) = self.pointer_capture.take() {
            if let Some(slot) = self.slot_mut(cap) {
                slot.push_event(InputEvent::PointerCancel);
            }
        }
        self.emit_cursor_left_to_hovered();
        let prev_focus = match self.focused_tile {
            Some(TileTarget::Card { conn_id, slot_id }) => {
                Some(TileTarget::Card { conn_id, slot_id })
            }
            _ => None,
        };
        if let Some(old) = prev_focus {
            if let Some(slot) = self.slot_mut(old) {
                slot.push_event(InputEvent::Focus(false));
            }
        }
        if let Some(old_modal) = self.modal.take() {
            if let Some(conn) = self.provider_mut(old_modal.conn_id) {
                let mut card = old_modal.card;
                card.port_state.release_all(&mut conn.store);
            }
        }

        let card = CardSlot::new(
            slot_id,
            "modal".to_owned(),
            "Modal".to_owned(),
            key.to_owned(),
            provider_id,
            WidgetSpan::s2x2(),
            0,
            &client,
            timeout_ms,
            measure,
            &theme,
            self.window_focused,
        );
        self.modal = Some(PromotedModal {
            conn_id,
            card,
            previous_focus: prev_focus,
        });
        self.confirm_owner = None;
        self.focused_tile = Some(TileTarget::Modal);
        self.modal_close_hovered = false;
        self.modal_close_pressed = false;
        self.scrim_pressed = false;
        Ok(())
    }

    pub fn close_modal(&mut self) {
        let Some(mut modal) = self.modal.take() else {
            return;
        };
        if let Some(conn) = self.provider_mut(modal.conn_id) {
            modal.card.port_state.release_all(&mut conn.store);
        }
        if matches!(self.pointer_capture, Some((TileTarget::Modal, _))) {
            self.pointer_capture = None;
        }
        if self.hovered_target == Some(TileTarget::Modal) {
            self.hovered_target = None;
        }
        if self.confirm_owner == Some(TileTarget::Modal) {
            self.confirm_owner = None;
        }
        self.modal_close_hovered = false;
        self.modal_close_pressed = false;
        self.scrim_pressed = false;

        let restore = modal
            .previous_focus
            .filter(|t| self.slot_ref(*t).is_some())
            .or_else(|| {
                self.last_layout.iter().find_map(|e| {
                    e.connected
                        .then_some(e.slot_id)
                        .flatten()
                        .map(|slot_id| TileTarget::Card {
                            conn_id: e.conn_id,
                            slot_id,
                        })
                })
            });
        self.focused_tile = restore;
        if let Some(target) = restore {
            let wf = self.window_focused;
            if let Some(slot) = self.slot_mut(target) {
                slot.push_event(InputEvent::Focus(wf));
            }
        }
    }

    pub fn has_active_press(&self) -> bool {
        if self.modal_close_pressed || self.scrim_pressed || self.pointer_capture.is_some() {
            return true;
        }
        if let Some(m) = &self.modal {
            if m.card.has_active_press() {
                return true;
            }
        }
        self.providers
            .iter()
            .any(|p| p.cards.iter().any(CardSlot::has_active_press))
    }

    pub fn is_confirming(&self) -> bool {
        self.confirming().is_some()
    }

    pub fn confirming(&self) -> Option<NativeConfirming> {
        let owner = self.confirm_owner?;
        self.slot_ref(owner)
            .and_then(|s| s.core.confirming())
            .map(NativeConfirming::from)
    }

    pub fn confirm(&mut self, accept: bool, now_ms: i64) -> bool {
        let Some(owner) = self.confirm_owner else {
            return false;
        };
        let mut modal = self.modal.take();
        let handled = match owner {
            TileTarget::Modal => {
                if let Some(m) = &mut modal {
                    if let Some(conn) = self.providers.iter_mut().find(|p| p.conn_id == m.conn_id)
                    {
                        let mut port = CardPort {
                            store: &mut conn.store,
                            state: &mut m.card.port_state,
                        };
                        m.card.core.confirm(
                            accept,
                            Timestamp(now_ms),
                            Ports {
                                state: &mut port,
                                ids: &mut conn.ids,
                            },
                        );
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            TileTarget::Card { conn_id, slot_id } => {
                if let Some(conn) = self.providers.iter_mut().find(|p| p.conn_id == conn_id) {
                    if let Some(card) = conn.cards.iter_mut().find(|c| c.slot_id == slot_id) {
                        let mut port = CardPort {
                            store: &mut conn.store,
                            state: &mut card.port_state,
                        };
                        card.core.confirm(
                            accept,
                            Timestamp(now_ms),
                            Ports {
                                state: &mut port,
                                ids: &mut conn.ids,
                            },
                        );
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
        };
        self.modal = modal;
        handled
    }

    pub fn host_hints(&self, pointer_at: Option<(f32, f32)>) -> HostHints {
        let Some(pos) = pointer_at else {
            if let Some(target) = self.pointer_capture.map(|(t, _)| t).or(self.focused_tile) {
                return self
                    .slot_ref(target)
                    .map(|s| s.core.host_hints(None))
                    .unwrap_or_default();
            }
            return HostHints::default();
        };

        if let Some(m) = &self.modal {
            let m_rect = modal_rect(self.last_viewport.0, self.last_viewport.1);
            if rect_contains(modal_close_button_rect(m_rect), pos) {
                return HostHints {
                    wants_pointer: true,
                    wants_wheel: false,
                    wants_pointer_handler: false,
                    wants_keyboard: false,
                    cursor_shape: CursorShape::Pointer,
                    over_surface: true,
                    dragging: false,
                    drag_over_surface: false,
                };
            }
            if rect_contains(m_rect, pos) {
                return m
                    .card
                    .core
                    .host_hints(Some((pos.0 - m_rect.x, pos.1 - m_rect.y)));
            }
            return HostHints::default();
        }

        let show_header = self.show_host_header();
        if show_header
            && !rect_contains(
                mosaic_area(self.last_viewport.0, self.last_viewport.1, true),
                pos,
            )
        {
            return HostHints::default();
        }

        for entry in &self.last_layout {
            if rect_contains(entry.rect, pos) {
                if !entry.connected {
                    return HostHints::default();
                }
                if let Some(slot_id) = entry.slot_id {
                    if let Some(slot) = self.slot_ref(TileTarget::Card {
                        conn_id: entry.conn_id,
                        slot_id,
                    }) {
                        return slot
                            .core
                            .host_hints(Some((pos.0 - entry.rect.x, pos.1 - entry.rect.y)));
                    }
                }
                return HostHints::default();
            }
        }

        HostHints::default()
    }

    pub fn on_pointer_move(
        &mut self,
        pos: (f32, f32),
        viewport: (f32, f32),
        buttons: u32,
        modifiers: Modifiers,
        over_chrome: bool,
    ) -> (HostHints, bool) {
        self.last_viewport = viewport;
        let mut dirty = false;

        if let Some((target, _)) = self.pointer_capture {
            if let Some((rect, connected)) = self.target_rect(target) {
                if connected {
                    if self.hovered_target != Some(target) {
                        if self.emit_cursor_left_to_hovered() {
                            dirty = true;
                        }
                        self.hovered_target = Some(target);
                    }
                    let at = (pos.0 - rect.x, pos.1 - rect.y);
                    if let Some(slot) = self.slot_mut(target) {
                        slot.push_event(InputEvent::PointerMove {
                            at,
                            buttons,
                            modifiers,
                        });
                        dirty = true;
                    }
                } else {
                    self.pointer_capture = None;
                }
            } else {
                self.pointer_capture = None;
            }
        }

        if self.pointer_capture.is_none() {
            let next_hover = self.target_at(pos, over_chrome);
            if self.hovered_target != next_hover {
                if self.emit_cursor_left_to_hovered() {
                    dirty = true;
                }
                self.hovered_target = next_hover;
            }
            if let Some(target) = next_hover {
                if let Some((rect, true)) = self.target_rect(target) {
                    let at = (pos.0 - rect.x, pos.1 - rect.y);
                    if let Some(slot) = self.slot_mut(target) {
                        slot.push_event(InputEvent::PointerMove {
                            at,
                            buttons,
                            modifiers,
                        });
                        dirty = true;
                    }
                }
            }
        }

        if self.modal.is_some() {
            let m_rect = modal_rect(viewport.0, viewport.1);
            let close_hover = !over_chrome && rect_contains(modal_close_button_rect(m_rect), pos);
            if close_hover != self.modal_close_hovered {
                self.modal_close_hovered = close_hover;
                dirty = true;
            }
        }

        let hints = if over_chrome {
            HostHints::default()
        } else if let Some((target, _)) = self.pointer_capture {
            if let Some((rect, true)) = self.target_rect(target) {
                self.slot_ref(target)
                    .map(|s| s.core.host_hints(Some((pos.0 - rect.x, pos.1 - rect.y))))
                    .unwrap_or_default()
            } else {
                HostHints::default()
            }
        } else {
            self.host_hints(Some(pos))
        };

        (hints, dirty)
    }

    pub fn on_pointer_down(
        &mut self,
        pos: (f32, f32),
        viewport: (f32, f32),
        button: PointerButton,
        modifiers: Modifiers,
    ) -> bool {
        self.last_viewport = viewport;

        if let Some((_, cap_btn)) = self.pointer_capture {
            if button != cap_btn {
                return false;
            }
        } else if (self.modal_close_pressed || self.scrim_pressed)
            && button != PointerButton::Primary
        {
            return false;
        }

        if self.modal.is_some() {
            let m_rect = modal_rect(viewport.0, viewport.1);
            if button == PointerButton::Primary {
                if rect_contains(modal_close_button_rect(m_rect), pos) {
                    if let Some((cap_target, _)) = self.pointer_capture.take() {
                        if let Some(slot) = self.slot_mut(cap_target) {
                            slot.push_event(InputEvent::PointerCancel);
                        }
                    }
                    self.modal_close_pressed = true;
                    return true;
                }
                if !rect_contains(m_rect, pos) {
                    if let Some((cap_target, _)) = self.pointer_capture.take() {
                        if let Some(slot) = self.slot_mut(cap_target) {
                            slot.push_event(InputEvent::PointerCancel);
                        }
                    }
                    self.scrim_pressed = true;
                    return false;
                }
            }
            if rect_contains(m_rect, pos) {
                let conn_id = self.modal.as_ref().map(|m| m.conn_id).unwrap_or(0);
                if !self.provider(conn_id).is_some_and(ProviderConn::is_connected) {
                    return false;
                }
                if let Some((cap_target, _)) = self.pointer_capture {
                    if cap_target != TileTarget::Modal {
                        self.pointer_capture = None;
                        if let Some(slot) = self.slot_mut(cap_target) {
                            slot.push_event(InputEvent::PointerCancel);
                        }
                    }
                }
                self.pointer_capture = Some((TileTarget::Modal, button));
                if let Some(m) = &mut self.modal {
                    m.card.push_event(InputEvent::PointerDown {
                        at: (pos.0 - m_rect.x, pos.1 - m_rect.y),
                        button,
                        modifiers,
                    });
                    return true;
                }
            }
            return false;
        }

        let show_header = self.show_host_header();
        if show_header && !rect_contains(mosaic_area(viewport.0, viewport.1, true), pos) {
            return false;
        }

        let hit = self
            .last_layout
            .iter()
            .find(|e| rect_contains(e.rect, pos))
            .and_then(|e| {
                e.slot_id.map(|slot_id| (e.conn_id, slot_id, e.rect, e.connected))
            });
        let Some((conn_id, slot_id, rect, connected)) = hit else {
            return false;
        };
        if !connected || !self.provider(conn_id).is_some_and(ProviderConn::is_connected) {
            return false;
        }
        let target = TileTarget::Card { conn_id, slot_id };
        if let Some((cap_target, _)) = self.pointer_capture {
            if cap_target != target {
                self.pointer_capture = None;
                if let Some(slot) = self.slot_mut(cap_target) {
                    slot.push_event(InputEvent::PointerCancel);
                }
                self.switch_focus(Some(target));
            }
        } else {
            self.switch_focus(Some(target));
        }
        self.pointer_capture = Some((target, button));
        if let Some(slot) = self.slot_mut(target) {
            slot.push_event(InputEvent::PointerDown {
                at: (pos.0 - rect.x, pos.1 - rect.y),
                button,
                modifiers,
            });
            return true;
        }
        false
    }

    pub fn on_pointer_up(
        &mut self,
        pos: (f32, f32),
        viewport: (f32, f32),
        button: PointerButton,
        modifiers: Modifiers,
        over_overlay: bool,
    ) -> bool {
        self.last_viewport = viewport;
        if self.modal_close_pressed || self.scrim_pressed {
            if button != PointerButton::Primary {
                return false;
            }
            if self.modal_close_pressed {
                self.modal_close_pressed = false;
                if self.modal.is_some()
                    && !over_overlay
                    && rect_contains(
                        modal_close_button_rect(modal_rect(viewport.0, viewport.1)),
                        pos,
                    )
                {
                    self.close_modal();
                }
                return true;
            }
            self.scrim_pressed = false;
            if self.modal.is_some()
                && !over_overlay
                && !rect_contains(modal_rect(viewport.0, viewport.1), pos)
            {
                self.close_modal();
                return true;
            }
            return false;
        }

        if let Some((target, cap_btn)) = self.pointer_capture {
            if button != cap_btn {
                return false;
            }
            self.pointer_capture = None;
            if let Some((rect, _)) = self.target_rect(target) {
                if let Some(slot) = self.slot_mut(target) {
                    let substitute_off_surface = over_overlay
                        && button == PointerButton::Primary
                        && !slot.is_pointer_handler_press();
                    let at = if substitute_off_surface {
                        (-1.0, -1.0)
                    } else {
                        (pos.0 - rect.x, pos.1 - rect.y)
                    };
                    slot.push_event(InputEvent::PointerUp {
                        at,
                        button,
                        modifiers,
                    });
                    return true;
                }
            }
            return false;
        }

        if self.modal.is_some() {
            let m_rect = modal_rect(viewport.0, viewport.1);
            if rect_contains(m_rect, pos) {
                if let Some(m) = &mut self.modal {
                    let substitute_off_surface = over_overlay
                        && button == PointerButton::Primary
                        && !m.card.is_pointer_handler_press();
                    let at = if substitute_off_surface {
                        (-1.0, -1.0)
                    } else {
                        (pos.0 - m_rect.x, pos.1 - m_rect.y)
                    };
                    m.card.push_event(InputEvent::PointerUp {
                        at,
                        button,
                        modifiers,
                    });
                    return true;
                }
            }
            return false;
        }

        let show_header = self.show_host_header();
        if show_header && !rect_contains(mosaic_area(viewport.0, viewport.1, true), pos) {
            return false;
        }

        let hit = self
            .last_layout
            .iter()
            .find(|e| rect_contains(e.rect, pos))
            .and_then(|e| e.slot_id.map(|slot_id| (e.conn_id, slot_id, e.rect, e.connected)));
        if let Some((conn_id, slot_id, rect, true)) = hit {
            if let Some(slot) = self.slot_mut(TileTarget::Card { conn_id, slot_id }) {
                let substitute_off_surface = over_overlay
                    && button == PointerButton::Primary
                    && !slot.is_pointer_handler_press();
                let at = if substitute_off_surface {
                    (-1.0, -1.0)
                } else {
                    (pos.0 - rect.x, pos.1 - rect.y)
                };
                slot.push_event(InputEvent::PointerUp {
                    at,
                    button,
                    modifiers,
                });
                return true;
            }
        }
        false
    }

    pub fn on_wheel(
        &mut self,
        pos: (f32, f32),
        viewport: (f32, f32),
        make_event: impl FnOnce((f32, f32)) -> InputEvent,
    ) -> bool {
        self.last_viewport = viewport;
        if self.modal.is_some() {
            let m_rect = modal_rect(viewport.0, viewport.1);
            if rect_contains(m_rect, pos) {
                let ev = make_event((pos.0 - m_rect.x, pos.1 - m_rect.y));
                if let Some(m) = &mut self.modal {
                    m.card.push_event(ev);
                    return true;
                }
            }
            return false;
        }

        let show_header = self.show_host_header();
        let area = mosaic_area(viewport.0, viewport.1, show_header);
        if show_header && !rect_contains(area, pos) {
            return false;
        }

        if show_header && self.last_max_scroll_y > 0.0 && !self.host_hints(Some(pos)).wants_wheel {
            if let InputEvent::Wheel { delta, unit, .. } = make_event((0.0, 0.0)) {
                let step = match unit {
                    thing_core::input::WheelUnit::Lines => delta.1 * 48.0,
                    thing_core::input::WheelUnit::Units => delta.1,
                };
                let next = (self.mosaic_scroll_y + step).clamp(0.0, self.last_max_scroll_y);
                if (next - self.mosaic_scroll_y).abs() > f32::EPSILON {
                    self.mosaic_scroll_y = next;
                    self.emit_cursor_left_to_hovered();
                    return true;
                }
            }
            return false;
        }

        let hit = self
            .last_layout
            .iter()
            .find(|e| rect_contains(e.rect, pos))
            .and_then(|e| e.slot_id.map(|slot_id| (e.conn_id, slot_id, e.rect, e.connected)));
        if let Some((conn_id, slot_id, rect, true)) = hit {
            if let Some(slot) = self.slot_mut(TileTarget::Card { conn_id, slot_id }) {
                slot.push_event(make_event((pos.0 - rect.x, pos.1 - rect.y)));
                return true;
            }
        }
        false
    }

    pub fn on_window_focus(&mut self, focused: bool) -> bool {
        self.window_focused = focused;
        let mut dirty = false;
        if !focused {
            self.modal_close_hovered = false;
            self.modal_close_pressed = false;
            self.scrim_pressed = false;
            if let Some((cap, _)) = self.pointer_capture.take() {
                if let Some(slot) = self.slot_mut(cap) {
                    slot.push_event(InputEvent::PointerCancel);
                    dirty = true;
                }
            }
            if self.emit_cursor_left_to_hovered() {
                dirty = true;
            }
        }
        if let Some(owner) = self.ensure_focus_owner() {
            if let Some(slot) = self.slot_mut(owner) {
                slot.push_event(InputEvent::Focus(focused));
                dirty = true;
            }
        }
        dirty
    }

    pub fn on_cursor_left(&mut self) -> bool {
        let mut dirty = false;
        if self.modal_close_hovered {
            self.modal_close_hovered = false;
            dirty = true;
        }
        if self.emit_cursor_left_to_hovered() {
            dirty = true;
        }
        dirty
    }

    pub fn cycle_focus(&mut self, backward: bool) -> bool {
        if self.modal.is_some() {
            return false;
        }
        let targets: Vec<TileTarget> = self
            .last_layout
            .iter()
            .filter_map(|e| {
                e.connected
                    .then_some(e.slot_id)
                    .flatten()
                    .map(|slot_id| TileTarget::Card {
                        conn_id: e.conn_id,
                        slot_id,
                    })
            })
            .collect();
        if targets.is_empty() {
            return false;
        }
        let next = match self.focused_tile.and_then(|cur| targets.iter().position(|t| *t == cur)) {
            Some(pos) => {
                let len = targets.len();
                let idx = if backward {
                    (pos + len - 1) % len
                } else {
                    (pos + 1) % len
                };
                targets[idx]
            }
            None => targets[0],
        };
        self.switch_focus(Some(next));
        true
    }

    pub fn push_input_to_focus(&mut self, event: InputEvent) -> bool {
        if let Some(owner) = self.ensure_focus_owner() {
            if let Some(slot) = self.slot_mut(owner) {
                slot.push_event(event);
                return true;
            }
        }
        false
    }

    pub fn push_inputs_to_focus(&mut self, events: impl IntoIterator<Item = InputEvent>) -> bool {
        let mut any = false;
        for ev in events {
            any |= self.push_input_to_focus(ev);
        }
        any
    }

    pub fn can_escape_close_modal(
        &self,
        composing_override: bool,
        last_modal_ime: Option<&ImeRequest>,
    ) -> bool {
        let Some(m) = &self.modal else {
            return false;
        };
        if m.card.core.confirming().is_some() {
            return false;
        }
        if composing_override || last_modal_ime.is_some_and(|i| i.window.composition.is_some()) {
            return false;
        }
        true
    }

    pub fn frame(
        &mut self,
        now_ms: i64,
        viewport_w: f32,
        viewport_h: f32,
        scale: f32,
    ) -> Result<NativeFrame, String> {
        self.frame_with_chrome(now_ms, viewport_w, viewport_h, scale, false, WidgetChromeState::default())
    }

    pub fn frame_with_chrome(
        &mut self,
        now_ms: i64,
        viewport_w: f32,
        viewport_h: f32,
        scale: f32,
        widget_mode: bool,
        widget_chrome: WidgetChromeState,
    ) -> Result<NativeFrame, String> {
        if !viewport_w.is_finite()
            || !viewport_h.is_finite()
            || !scale.is_finite()
            || viewport_w <= 0.0
            || viewport_h <= 0.0
            || scale <= 0.0
        {
            return Err("viewport and scale must be finite and positive".into());
        }
        self.last_viewport = (viewport_w, viewport_h);

        let show_header = self.show_host_header();
        let area = mosaic_area(viewport_w, viewport_h, show_header);

        enum TileItem {
            Card { conn_id: u64, card_idx: usize },
            Placeholder { conn_id: u64, label: String, status_text: String, is_error: bool },
        }

        let mut specs: Vec<BentoTileSpec<TileItem>> = Vec::new();
        for conn in &self.providers {
            if conn.cards.is_empty() {
                if show_header || !conn.is_connected() || conn.manifest_error.is_some() {
                    let (status_text, is_error) = if let Some(err) = &conn.manifest_error {
                        (format!("Manifest error: {err}"), true)
                    } else {
                        match &conn.conn_state {
                            ConnState::Connecting => ("Connecting...".to_owned(), false),
                            ConnState::Connected => ("Waiting for widgets...".to_owned(), false),
                            ConnState::Reconnecting { last_error, .. } => {
                                (format!("Reconnecting: {last_error}"), false)
                            }
                            ConnState::Offline => ("Offline".to_owned(), true),
                        }
                    };
                    specs.push(BentoTileSpec {
                        payload: TileItem::Placeholder {
                            conn_id: conn.conn_id,
                            label: conn.label.clone(),
                            status_text,
                            is_error,
                        },
                        provider_order: conn.order,
                        card_order: 0,
                        card_id: conn.config_id.clone(),
                        span: conn.default_span,
                    });
                }
            } else {
                for (card_idx, card) in conn.cards.iter().enumerate() {
                    specs.push(BentoTileSpec {
                        payload: TileItem::Card {
                            conn_id: conn.conn_id,
                            card_idx,
                        },
                        provider_order: conn.order,
                        card_order: card.order,
                        card_id: card.widget_id.clone(),
                        span: card.span,
                    });
                }
            }
        }

        let mut placed = if !show_header {
            // Single-provider no-manifest fallback / --demo renders fullscreen (0, 0, vw, vh).
            specs
                .into_iter()
                .take(1)
                .map(|s| crate::mosaic::PlacedTile {
                    payload: s.payload,
                    col: 0,
                    row: 0,
                    cols: u16::try_from(s.span.cols.get()).unwrap_or(1),
                    rows: u16::try_from(s.span.rows.get()).unwrap_or(1),
                    rect: area,
                })
                .collect()
        } else {
            layout_bento(area, &self.grid, specs)
        };

        let content_h = if show_header {
            bento_content_height(&placed, area)
        } else {
            area.h
        };
        self.last_max_scroll_y = if show_header {
            (content_h - area.h).max(0.0)
        } else {
            0.0
        };
        self.mosaic_scroll_y = if show_header {
            self.mosaic_scroll_y.clamp(0.0, self.last_max_scroll_y)
        } else {
            0.0
        };
        if show_header && self.mosaic_scroll_y > 0.0 {
            for tile in &mut placed {
                tile.rect.y -= self.mosaic_scroll_y;
            }
        }

        // Flush CursorLeft on stale/disconnected/hidden hovered_target BEFORE stepping cards.
        if let Some(TileTarget::Card { conn_id, slot_id }) = self.hovered_target {
            let visible_and_connected = placed.iter().any(|tile| match &tile.payload {
                TileItem::Card { conn_id: cid, card_idx } => self
                    .providers
                    .iter()
                    .find(|p| p.conn_id == *cid)
                    .is_some_and(|conn| {
                        conn.conn_id == conn_id
                            && conn.is_connected()
                            && conn.cards[*card_idx].slot_id == slot_id
                    }),
                TileItem::Placeholder { .. } => false,
            });
            if !visible_and_connected {
                self.emit_cursor_left_to_hovered();
            }
        }

        if self.modal.is_none()
            && self
                .focused_tile
                .is_none_or(|t| self.slot_ref(t).is_none())
        {
            let first = placed.iter().find_map(|tile| match &tile.payload {
                TileItem::Card { conn_id, card_idx } => {
                    let conn = self.providers.iter().find(|p| p.conn_id == *conn_id)?;
                    conn.is_connected().then(|| TileTarget::Card {
                        conn_id: *conn_id,
                        slot_id: conn.cards[*card_idx].slot_id,
                    })
                }
                TileItem::Placeholder { .. } => None,
            });
            if let Some(target) = first {
                self.switch_focus(Some(target));
            }
        }

        let mut diagnostics = Vec::new();
        let mut next_wake: Option<Timestamp> = None;
        let mut outbound_frames = Vec::new();
        let mut effects: Vec<(u64, HostEffect)> = Vec::new();
        let mut clipboard: Option<String> = None;
        let mut card_imes: Vec<(u64, u64, Rect, ImeRequest)> = Vec::new();
        let mut layout_entries = Vec::with_capacity(placed.len());
        let mut card_confirming: Option<(TileTarget, NativeConfirming)> = None;

        for tile in &placed {
            match &tile.payload {
                TileItem::Card { conn_id, card_idx } => {
                    let conn = self
                        .providers
                        .iter_mut()
                        .find(|p| p.conn_id == *conn_id)
                        .expect("conn exists");
                    let connected = conn.is_connected();
                    let card = &mut conn.cards[*card_idx];
                    card.last_rect = Some(tile.rect);
                    let slot_id = card.slot_id;

                    let output = card.frame(
                        now_ms,
                        tile.rect.w,
                        tile.rect.h,
                        scale,
                        &mut conn.store,
                        &mut conn.ids,
                    );
                    diagnostics.extend(output.diagnostics);
                    if let Some(w) = output.next_wake {
                        next_wake = Some(match next_wake {
                            Some(cur) if cur.0 <= w.0 => cur,
                            _ => w,
                        });
                    }
                    if clipboard.is_none() {
                        clipboard = output.clipboard;
                    }
                    for eff in output.effects {
                        effects.push((*conn_id, eff));
                    }
                    if let Some(ime) = output.ime {
                        card_imes.push((*conn_id, slot_id, tile.rect, ime));
                    }
                    if card_confirming.is_none() {
                        if let Some(c) = card.core.confirming() {
                            card_confirming = Some((
                                TileTarget::Card {
                                    conn_id: *conn_id,
                                    slot_id,
                                },
                                NativeConfirming::from(c),
                            ));
                        }
                    }

                    let mut extra_changes = Vec::new();
                    for inv in &output.outbound {
                        let provider = provider_of_surface_key(&inv.surface_key).ok_or_else(|| {
                            format!(
                                "outbound invocation surface key {:?} has no provider",
                                inv.surface_key
                            )
                        })?;
                        let (_, payload) = wire::encode_invocation(inv)
                            .map_err(|e| format!("outbound invocation encode failed: {e}"))?;
                        let ws_bytes = ws::encode(&ws::Frame::CommandInvocation {
                            provider_id: provider.to_owned(),
                            payload,
                        })
                        .map_err(|e| format!("outbound ws encode failed: {e}"))?;
                        if !connected {
                            extra_changes.extend(admit_local_failed_result(
                                &mut conn.store,
                                card,
                                inv,
                                provider,
                                "disconnected",
                            )?);
                            next_wake = Some(match next_wake {
                                Some(cur) if cur.0 <= now_ms => cur,
                                _ => Timestamp(now_ms),
                            });
                        } else if let Some(tx) = &conn.outbound_tx {
                            match tx.try_send(ws_bytes.clone()) {
                                Ok(()) => {
                                    conn.issued_invocations.insert(
                                        inv.invocation_id.clone(),
                                        CardTarget::Card(slot_id),
                                        provider.to_owned(),
                                    );
                                    outbound_frames.push((*conn_id, ws_bytes));
                                }
                                Err(err) => {
                                    let reason = match err {
                                        mpsc::TrySendError::Full(_) => "outbound queue full",
                                        mpsc::TrySendError::Disconnected(_) => "disconnected",
                                    };
                                    log::warn!(
                                        "dropping outbound 0x10 frame on conn {conn_id} ({reason}): {err}"
                                    );
                                    extra_changes.extend(admit_local_failed_result(
                                        &mut conn.store,
                                        card,
                                        inv,
                                        provider,
                                        reason,
                                    )?);
                                    next_wake = Some(match next_wake {
                                        Some(cur) if cur.0 <= now_ms => cur,
                                        _ => Timestamp(now_ms),
                                    });
                                }
                            }
                        } else {
                            conn.issued_invocations.insert(
                                inv.invocation_id.clone(),
                                CardTarget::Card(slot_id),
                                provider.to_owned(),
                            );
                            outbound_frames.push((*conn_id, ws_bytes));
                        }
                    }

                    layout_entries.push(PlacedTileEntry {
                        conn_id: *conn_id,
                        slot_id: Some(slot_id),
                        connected,
                        label: card.title.clone(),
                        status_text: String::new(),
                        is_error: false,
                        reconnecting_overlay: !connected,
                        rect: tile.rect,
                    });
                    if !extra_changes.is_empty() {
                        route_changes(
                            &conn.issued_invocations,
                            *conn_id,
                            &mut conn.cards,
                            self.modal.as_mut(),
                            extra_changes,
                        );
                    }
                }
                TileItem::Placeholder {
                    conn_id,
                    label,
                    status_text,
                    is_error,
                } => {
                    layout_entries.push(PlacedTileEntry {
                        conn_id: *conn_id,
                        slot_id: None,
                        connected: false,
                        label: label.clone(),
                        status_text: status_text.clone(),
                        is_error: *is_error,
                        reconnecting_overlay: false,
                        rect: tile.rect,
                    });
                }
            }
        }
        self.last_layout = layout_entries;

        let mut modal_ime: Option<ImeRequest> = None;
        let mut modal_confirming: Option<NativeConfirming> = None;
        let m_rect = modal_rect(viewport_w, viewport_h);
        if let Some(mut modal) = self.modal.take() {
            let conn_id = modal.conn_id;
            if let Some(conn) = self.providers.iter_mut().find(|p| p.conn_id == conn_id) {
                modal.card.last_rect = Some(m_rect);
                let output = modal.card.frame(
                    now_ms,
                    m_rect.w,
                    m_rect.h,
                    scale,
                    &mut conn.store,
                    &mut conn.ids,
                );
                diagnostics.extend(output.diagnostics);
                if let Some(w) = output.next_wake {
                    next_wake = Some(match next_wake {
                        Some(cur) if cur.0 <= w.0 => cur,
                        _ => w,
                    });
                }
                if clipboard.is_none() {
                    clipboard = output.clipboard;
                }
                for eff in output.effects {
                    effects.push((conn_id, eff));
                }
                modal_ime = output.ime;
                modal_confirming = modal.card.core.confirming().map(NativeConfirming::from);

                let mut extra_changes = Vec::new();
                for inv in &output.outbound {
                    let provider = provider_of_surface_key(&inv.surface_key).ok_or_else(|| {
                        format!(
                            "outbound invocation surface key {:?} has no provider",
                            inv.surface_key
                        )
                    })?;
                    let (_, payload) = wire::encode_invocation(inv)
                        .map_err(|e| format!("outbound invocation encode failed: {e}"))?;
                    let ws_bytes = ws::encode(&ws::Frame::CommandInvocation {
                        provider_id: provider.to_owned(),
                        payload,
                    })
                    .map_err(|e| format!("outbound ws encode failed: {e}"))?;
                    let connected = conn.is_connected();
                    if !connected {
                        extra_changes.extend(admit_local_failed_result(
                            &mut conn.store,
                            &mut modal.card,
                            inv,
                            provider,
                            "disconnected",
                        )?);
                        next_wake = Some(match next_wake {
                            Some(cur) if cur.0 <= now_ms => cur,
                            _ => Timestamp(now_ms),
                        });
                    } else if let Some(tx) = &conn.outbound_tx {
                        match tx.try_send(ws_bytes.clone()) {
                            Ok(()) => {
                                conn.issued_invocations.insert(
                                    inv.invocation_id.clone(),
                                    CardTarget::Modal(modal.card.slot_id),
                                    provider.to_owned(),
                                );
                                outbound_frames.push((conn_id, ws_bytes));
                            }
                            Err(err) => {
                                let reason = match err {
                                    mpsc::TrySendError::Full(_) => "outbound queue full",
                                    mpsc::TrySendError::Disconnected(_) => "disconnected",
                                };
                                log::warn!(
                                    "dropping outbound 0x10 frame on modal conn {conn_id} ({reason}): {err}"
                                );
                                extra_changes.extend(admit_local_failed_result(
                                    &mut conn.store,
                                    &mut modal.card,
                                    inv,
                                    provider,
                                    reason,
                                )?);
                                next_wake = Some(match next_wake {
                                    Some(cur) if cur.0 <= now_ms => cur,
                                    _ => Timestamp(now_ms),
                                });
                            }
                        }
                    } else {
                        conn.issued_invocations.insert(
                            inv.invocation_id.clone(),
                            CardTarget::Modal(modal.card.slot_id),
                            provider.to_owned(),
                        );
                        outbound_frames.push((conn_id, ws_bytes));
                    }
                }
                if !extra_changes.is_empty() {
                    route_changes(
                        &conn.issued_invocations,
                        conn_id,
                        &mut conn.cards,
                        Some(&mut modal),
                        extra_changes,
                    );
                }
            }
            self.modal = Some(modal);
        }

        if self.modal.is_some() {
            self.confirm_owner = modal_confirming.as_ref().map(|_| TileTarget::Modal);
        } else {
            self.confirm_owner = card_confirming.as_ref().map(|(target, _)| *target);
        }
        let confirming = self.confirming();

        let ime = if self.modal.is_some() {
            modal_ime.map(|mut i| {
                i.caret.x += m_rect.x;
                i.caret.y += m_rect.y;
                i
            })
        } else {
            match self.focused_tile {
                Some(TileTarget::Card { conn_id, slot_id }) => {
                    card_imes.into_iter().find_map(|(cid, sid, rect, mut i)| {
                        let visible_in_mosaic = !show_header
                            || (rect.y + rect.h > area.y && rect.y < area.y + area.h);
                        (cid == conn_id && sid == slot_id && visible_in_mosaic).then(|| {
                            i.caret.x += rect.x;
                            i.caret.y += rect.y;
                            i
                        })
                    })
                }
                _ => None,
            }
        };

        // Render base mosaic IR (header + tiles) BEFORE scrim so backdrop panels never include scrim.
        let mut base_ir = RenderIr::default();
        let theme_snapshot = self.theme.clone();
        if show_header {
            let pills: Vec<ProviderPillInfo> = self
                .providers
                .iter()
                .map(|p| ProviderPillInfo {
                    label: p.label.clone(),
                    status: p.pill_status(),
                })
                .collect();
            let measure_ref = &self.measure;
            host_header_ops(&mut base_ir, viewport_w, &pills, &theme_snapshot, |req, w| {
                measure_ref
                    .0
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .text(req, w)
            });
        }

        if show_header {
            base_ir.push_op(RenderOp::ClipPush {
                rect: area,
                radii: CornerRadii::ZERO,
            });
        }

        for entry in &self.last_layout {
            if show_header
                && (entry.rect.y + entry.rect.h <= area.y || entry.rect.y >= area.y + area.h)
            {
                continue;
            }
            if let Some(slot_id) = entry.slot_id {
                let Some(card) = self
                    .providers
                    .iter()
                    .find(|p| p.conn_id == entry.conn_id)
                    .and_then(|p| p.cards.iter().find(|c| c.slot_id == slot_id))
                else {
                    continue;
                };
                if entry.reconnecting_overlay {
                    base_ir.push_op(thing_core::render::RenderOp::OpacityPush { alpha: 0.45 });
                    merge_render_ir(
                        &mut base_ir,
                        &card.last_ir,
                        entry.rect,
                        entry.rect.x,
                        entry.rect.y,
                        &card.provider_id,
                        &card.surface_key,
                    );
                    base_ir.push_op(thing_core::render::RenderOp::OpacityPop);
                    let measure_ref = &self.measure;
                    reconnecting_badge_ops(&mut base_ir, entry.rect, &theme_snapshot, |req, w| {
                        measure_ref
                            .0
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .text(req, w)
                    });
                } else {
                    merge_render_ir(
                        &mut base_ir,
                        &card.last_ir,
                        entry.rect,
                        entry.rect.x,
                        entry.rect.y,
                        &card.provider_id,
                        &card.surface_key,
                    );
                }
            } else {
                let measure_ref = &self.measure;
                offline_tile_ops(
                    &mut base_ir,
                    entry.rect,
                    &entry.label,
                    &entry.status_text,
                    entry.is_error,
                    &theme_snapshot,
                    |req, w| {
                        measure_ref
                            .0
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .text(req, w)
                    },
                );
            }
        }

        if show_header {
            mosaic_scrollbar_ops(&mut base_ir, area, content_h, self.mosaic_scroll_y);
            base_ir.push_op(RenderOp::ClipPop);
        }

        if self.modal.is_none() && widget_mode {
            let measure_ref = &self.measure;
            widget_chrome_ops(
                &mut base_ir,
                viewport_w,
                viewport_h,
                widget_chrome,
                &theme_snapshot,
                |req, w| {
                    measure_ref
                        .0
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .text(req, w)
                },
            );
        }

        let mut backdrop_panels = collect_backdrop_panels(&base_ir, scale);
        let mut final_ir = base_ir;

        if let Some(m) = &self.modal {
            modal_scrim_ops(&mut final_ir, viewport_w, viewport_h);
            modal_surface_ops(
                &mut final_ir,
                m_rect,
                &m.card.last_ir,
                &m.card.provider_id,
                &m.card.surface_key,
                self.modal_close_hovered,
                &theme_snapshot,
            );
            if let Some(panel) = modal_backdrop_panel(m_rect, scale) {
                backdrop_panels.push(panel);
            }
            if widget_mode {
                let measure_ref = &self.measure;
                widget_chrome_ops(
                    &mut final_ir,
                    viewport_w,
                    viewport_h,
                    widget_chrome,
                    &theme_snapshot,
                    |req, w| {
                        measure_ref
                            .0
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .text(req, w)
                    },
                );
            }
        }

        if let Some(confirm) = &confirming {
            let measure_ref = &self.measure;
            confirm_bar_ops(
                &mut final_ir,
                viewport_w,
                viewport_h,
                &confirm.text,
                &theme_snapshot,
                |req, w| {
                    measure_ref
                        .0
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .text(req, w)
                },
            );
        }

        let hints = self.host_hints(None);

        Ok(NativeFrame {
            ir: final_ir,
            backdrop_panels,
            diagnostics,
            next_wake,
            outbound_frames,
            effects,
            ime,
            clipboard,
            hints,
            confirming,
            show_host_header: show_header,
        })
    }

    pub fn handle_effects(&mut self, effects: &[(u64, HostEffect)]) -> bool {
        let mut mutated = false;
        let show_header = self.show_host_header();
        for (conn_id, effect) in effects {
            if let HostEffect::OpenSurface { key } = effect {
                if !show_header {
                    let hovered_before = self.hovered_target;
                    let mut cleared_hover = false;
                    if let Some(conn) = self.provider_mut(*conn_id) {
                        if let Some(card) = conn.cards.first_mut() {
                            if provider_of_surface_key(key) == Some(card.provider_id.as_str()) {
                                let target = TileTarget::Card {
                                    conn_id: *conn_id,
                                    slot_id: card.slot_id,
                                };
                                if hovered_before == Some(target) {
                                    card.push_event(InputEvent::CursorLeft);
                                    cleared_hover = true;
                                }
                                card.core.show(card.provider_id.clone(), key.clone());
                                mutated = true;
                            }
                        }
                    }
                    if cleared_hover {
                        self.hovered_target = None;
                    }
                } else if self.open_modal_surface(*conn_id, key).is_ok() {
                    mutated = true;
                }
            }
        }
        mutated
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cultcache_rs::{SchemaCatalogMember, check_payload_depth};
    use thing_contract::{EMPTY_PAYLOAD_SCHEMA, WIDGET_MANIFEST_KEY, WIDGET_MANIFEST_SCHEMA, WidgetManifest, WidgetSpan};
    use thing_contract::{
        Bind, BoxNode, ButtonNode, CommandDecl, CommandResult, Count, Format, InputKind, Node,
        NumberFormat, Role, Segment, Seq, StateRef, StateSource, SurfaceDocument, TextInputNode,
        TextNode, ValString, Version,
    };
    use thing_core::diagnostic::Code;
    use thing_core::input::Key as ThingKey;
    use thing_core::render::{FillPaint, RenderOp};
    use thing_testkit::{build, store};

    fn ubuntu_sans() -> Vec<u8> {
        include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf").to_vec()
    }

    fn two_provider_host() -> AnsuzHost {
        let cfg = ProvidersConfig {
            grid: GridConfig {
                columns: 4,
                row_height_px: 200.0,
                gap_px: 10.0,
            },
            providers: vec![
                ProviderConfig {
                    id: "prov-a".into(),
                    label: "Provider A".into(),
                    url: "ws://10.0.0.1:8080/ws".into(),
                    order: 0,
                    enabled: true,
                    default_span: WidgetSpan::s2x1(),
                },
                ProviderConfig {
                    id: "prov-b".into(),
                    label: "Provider B".into(),
                    url: "ws://10.0.0.2:8080/ws".into(),
                    order: 1,
                    enabled: true,
                    default_span: WidgetSpan::s2x1(),
                },
            ],
        };
        let mut host = AnsuzHost::new_providers("renderer.native", 15_000, cfg);
        host.register_font(ubuntu_sans(), 400.0, 100.0, 0.0).unwrap();
        host.on_ws_event(1, NativeEventKind::WsConnected);
        host.on_ws_event(2, NativeEventKind::WsConnected);
        host
    }

    fn button_surface(
        provider: &str,
        label: &str,
        title: &str,
        state_schema: Option<(&str, &str, &str, Option<Format>)>,
        confirm: Option<&str>,
    ) -> SurfaceDocument {
        let mut children = Vec::new();
        if let Some((schema, key, field, format)) = state_schema {
            children.push(Node::Text(TextNode {
                common: build::common(&build::nid("lbl")),
                content: ValString::Bind(Bind {
                    source: StateSource::Record(StateRef {
                        provider: Some(String::from(provider)),
                        schema: String::from(schema),
                        key: String::from(key),
                    }),
                    member: build::path(&[field]),
                    format,
                    transform: None,
                }),
                style_token: "thing.text".into(),
                wrap: false,
                max_lines: None,
                selectable: false,
                axes: vec![],
                features: vec![],
                palette: None,
                ellipsis: None,
                spans: None,
            }));
        }
        children.push(Node::Button(ButtonNode {
            common: build::common(&build::nid("go")),
            content: vec![build::text("go-label", title)],
            on_activate: build::command("run"),
            enabled: build::lit_bool(true),
            active: None,
            tooltip_node: None,
            arg: None,
        }));
        SurfaceDocument {
            provider_id: String::from(provider),
            label: Segment::try_new(label).unwrap(),
            version: Version::try_new(1).unwrap(),
            title: title.into(),
            commands: vec![CommandDecl {
                id: String::from("run"),
                payload_schema: EMPTY_PAYLOAD_SCHEMA.into(),
                captures: vec![],
                confirm: confirm.map(str::to_owned),
            }],
            root: Node::Box(BoxNode {
                common: build::common(&build::nid("root")),
                style: build::style(),
                paint: build::plain_paint(),
                role: Role::Region,
                children,
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            shortcuts: vec![],
            styles: None,
        }
    }

    fn admit_surface(host: &mut AnsuzHost, conn_id: u64, doc: &SurfaceDocument) -> String {
        let (key, payload) = wire::encode_surface(doc).unwrap();
        let frame = ws::encode(&ws::Frame::AdmitContract {
            provider_id: doc.provider_id.clone(),
            schema_name: SurfaceDocument::SCHEMA_NAME.into(),
            record_key: key.clone(),
            stored_at: store::PINNED_CLOCK.into(),
            payload,
        })
        .unwrap();
        assert!(host.apply_ws_frame_for(conn_id, &frame).unwrap().admitted);
        key
    }

    fn admit_manifest(host: &mut AnsuzHost, conn_id: u64, manifest: &WidgetManifest) {
        for frame in manifest.encode_frames().unwrap() {
            host.apply_ws_frame_for(conn_id, &frame).unwrap();
        }
    }

    #[test]
    fn shared_measure_ignores_core_set_theme_and_keeps_host_font_and_theme() {
        let mut host = AnsuzHost::new_demo("renderer.native", 15_000);
        let fid = host.register_font(ubuntu_sans(), 400.0, 100.0, 0.0).unwrap();
        let mut custom = Theme::std();
        custom.text.get_mut("thing.text").unwrap().size = 28.0;
        host.set_theme(custom);

        // Creating a new CardSlot calls Core::new -> measure.set_theme(&Theme::std()),
        // which MUST be a no-op on SharedMeasure!
        let card = CardSlot::new(
            99,
            "c".into(),
            "C".into(),
            "thing:surface:ygg.demo.bento".into(),
            "ygg.demo".into(),
            WidgetSpan::s1x1(),
            0,
            "renderer.native",
            15_000,
            host.measure.clone(),
            &host.theme,
            true,
        );
        drop(card);

        let node = build::nid("measure");
        let layout = host.measure_text(
            &TextRequest {
                node: &node,
                text: "Hello",
                style_token: "thing.text",
                wrap: false,
                max_lines: Some(1),
                ellipsis: false,
                geometry: false,
                axes: &[],
                features: &[],
                spans: &[],
            },
            400.0,
        );
        assert!(layout.lines[0].height >= 24.0);
        host.with_measure_mut(|m, _| assert!(m.font_face(fid).is_some()));
    }

    #[test]
    fn check1_schema_and_fanout_isolation_plus_refused_command_result_routing() {
        let mut host = two_provider_host();

        // Two providers register conflicting schema name "shared.state.v1" with different members.
        let cat_a = ws::encode(&ws::Frame::SchemaCatalog {
            schema_name: "shared.state.v1".into(),
            members: vec![SchemaCatalogMember {
                slot: 0,
                member_name: "alpha".into(),
                type_name: "System.String".into(),
                is_reference: false,
                is_many: false,
                target_schema_name: None,
                is_name: false,
                index_alias: None,
            }],
        })
        .unwrap();
        let cat_b = ws::encode(&ws::Frame::SchemaCatalog {
            schema_name: "shared.state.v1".into(),
            members: vec![SchemaCatalogMember {
                slot: 0,
                member_name: "beta".into(),
                type_name: "System.Int64".into(),
                is_reference: false,
                is_many: false,
                target_schema_name: None,
                is_name: false,
                index_alias: None,
            }],
        })
        .unwrap();
        host.apply_ws_frame_for(1, &cat_a).unwrap();
        host.apply_ws_frame_for(2, &cat_b).unwrap();

        let doc_a1 = button_surface("prov.a", "card1", "Card1", Some(("shared.state.v1", "s1", "alpha", None)), None);
        let doc_a2 = button_surface("prov.a", "card2", "Card2", Some(("shared.state.v1", "s2", "alpha", None)), None);
        let int_fmt = Some(Format::Number(NumberFormat {
            precision: Count::try_new(0).unwrap(),
            percent: false,
            unit: None,
        }));
        let doc_b1 = button_surface("prov.b", "card1", "CardB", Some(("shared.state.v1", "sb", "beta", int_fmt)), None);
        let k_a1 = admit_surface(&mut host, 1, &doc_a1);
        let k_a2 = admit_surface(&mut host, 1, &doc_a2);
        let k_b1 = admit_surface(&mut host, 2, &doc_b1);

        let man_a = WidgetManifest::new("prov.a", "A")
            .add_widget("c1", "C1", &k_a1, WidgetSpan::s2x1(), 0)
            .unwrap()
            .add_widget("c2", "C2", &k_a2, WidgetSpan::s2x1(), 1)
            .unwrap();
        let man_b = WidgetManifest::new("prov.b", "B")
            .add_widget("cb", "CB", &k_b1, WidgetSpan::s2x1(), 0)
            .unwrap();
        admit_manifest(&mut host, 1, &man_a);
        admit_manifest(&mut host, 2, &man_b);

        // Admit initial state for both providers under the conflicting schema name.
        host.apply_ws_frame_for(
            1,
            &ws::encode(&ws::Frame::AdmitState {
                provider_id: "prov.a".into(),
                schema_name: "shared.state.v1".into(),
                record_key: "s1".into(),
                payload: rmp_serde::to_vec(&vec!["hello-a1"]).unwrap(),
            })
            .unwrap(),
        )
        .unwrap();
        host.apply_ws_frame_for(
            1,
            &ws::encode(&ws::Frame::AdmitState {
                provider_id: "prov.a".into(),
                schema_name: "shared.state.v1".into(),
                record_key: "s2".into(),
                payload: rmp_serde::to_vec(&vec!["hello-a2"]).unwrap(),
            })
            .unwrap(),
        )
        .unwrap();
        host.apply_ws_frame_for(
            2,
            &ws::encode(&ws::Frame::AdmitState {
                provider_id: "prov.b".into(),
                schema_name: "shared.state.v1".into(),
                record_key: "sb".into(),
                payload: rmp_serde::to_vec(&vec![42i64]).unwrap(),
            })
            .unwrap(),
        )
        .unwrap();

        let f0 = host.frame(100, 1280.0, 760.0, 1.0).unwrap();
        assert!(f0.diagnostics.is_empty(), "diagnostics: {:?}", f0.diagnostics);

        // Update s1 -> ONLY card 1 receives the Change in its queue; card 2's queue stays empty.
        host.apply_ws_frame_for(
            1,
            &ws::encode(&ws::Frame::AdmitState {
                provider_id: "prov.a".into(),
                schema_name: "shared.state.v1".into(),
                record_key: "s1".into(),
                payload: rmp_serde::to_vec(&vec!["updated-a1"]).unwrap(),
            })
            .unwrap(),
        )
        .unwrap();
        assert_eq!(host.provider(1).unwrap().cards[0].port_state.queue.len(), 1);
        assert_eq!(host.provider(1).unwrap().cards[1].port_state.queue.len(), 0);
        assert_eq!(host.provider(2).unwrap().cards[0].port_state.queue.len(), 0);

        // Click card 1's button -> emits CommandInvocation, tracked in conn 1's issued_invocations.
        let c1_rect = host.provider(1).unwrap().cards[0].last_rect.unwrap();
        let mods = Modifiers::default();
        assert!(host.on_pointer_down((c1_rect.x + 15.0, c1_rect.y + 30.0), (1280.0, 760.0), PointerButton::Primary, mods));
        assert!(host.on_pointer_up((c1_rect.x + 15.0, c1_rect.y + 30.0), (1280.0, 760.0), PointerButton::Primary, mods, false));
        let f_inv = host.frame(120, 1280.0, 760.0, 1.0).unwrap();
        assert_eq!(f_inv.outbound_frames.len(), 1);
        let (out_cid, out_bytes) = &f_inv.outbound_frames[0];
        assert_eq!(*out_cid, 1);
        let inv = match ws::decode(out_bytes).unwrap() {
            ws::Frame::CommandInvocation { payload, .. } => wire::decode_invocation(&payload).unwrap(),
            other => panic!("unexpected {other:?}"),
        };

        // Send a malformed CommandResult (Change::Refused) for that invocation ->
        // strictly routed to card 1 (zero UnknownInvocation on card 2!).
        let bad_res_key = format!("thing:result:{}.1", inv.invocation_id);
        let bad_res = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "prov.a".into(),
            schema_name: CommandResult::SCHEMA_NAME.into(),
            record_key: bad_res_key,
            stored_at: store::PINNED_CLOCK.into(),
            payload: vec![0xc1], // invalid msgpack -> refused!
        })
        .unwrap();
        host.apply_ws_frame_for(1, &bad_res).unwrap();
        assert_eq!(host.provider(1).unwrap().cards[0].port_state.queue.len(), 1);
        assert_eq!(host.provider(1).unwrap().cards[1].port_state.queue.len(), 0);
        assert!(matches!(
            host.provider(1).unwrap().cards[0].port_state.queue[0],
            Change::Refused(_)
        ));

        let f_res = host.frame(130, 1280.0, 760.0, 1.0).unwrap();
        assert!(
            !f_res
                .diagnostics
                .iter()
                .any(|d| d.code == Code::UnknownInvocation),
            "sibling Core must NEVER emit UnknownInvocation: {:?}",
            f_res.diagnostics
        );
    }

    #[test]
    fn check2_outbound_0x10_routes_strictly_to_owning_provider_with_unrewritten_surface_key() {
        let mut host = two_provider_host();
        let (tx1, rx1) = mpsc::sync_channel(256);
        let (tx2, rx2) = mpsc::sync_channel(256);
        host.provider_mut(1).unwrap().set_outbound_sender(Some(tx1));
        host.provider_mut(2).unwrap().set_outbound_sender(Some(tx2));

        let doc_a = button_surface("prov.a", "alpha", "Alpha", None, None);
        let doc_b = button_surface("prov.b", "beta", "Beta", None, None);
        let k_a = admit_surface(&mut host, 1, &doc_a);
        let k_b = admit_surface(&mut host, 2, &doc_b);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "A")
                .add_widget("a", "Alpha", &k_a, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );
        admit_manifest(
            &mut host,
            2,
            &WidgetManifest::new("prov.b", "B")
                .add_widget("b", "Beta", &k_b, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );
        host.frame(100, 1280.0, 760.0, 1.0).unwrap();

        let rect_b = host.provider(2).unwrap().cards[0].last_rect.unwrap();
        let mods = Modifiers::default();
        host.on_pointer_down((rect_b.x + 12.0, rect_b.y + 12.0), (1280.0, 760.0), PointerButton::Primary, mods);
        host.on_pointer_up((rect_b.x + 12.0, rect_b.y + 12.0), (1280.0, 760.0), PointerButton::Primary, mods, false);
        let frame = host.frame(120, 1280.0, 760.0, 1.0).unwrap();

        assert!(rx1.try_recv().is_err(), "provider 1 must not receive provider 2 command");
        let bytes = rx2.try_recv().expect("provider 2 must receive command");
        assert_eq!(frame.outbound_frames, vec![(2, bytes.clone())]);
        match ws::decode(&bytes).unwrap() {
            ws::Frame::CommandInvocation {
                provider_id,
                payload,
            } => {
                assert_eq!(provider_id, "prov.b");
                let inv = wire::decode_invocation(&payload).unwrap();
                assert_eq!(inv.surface_key, k_b);
                assert_eq!(inv.surface_version, Version::try_new(1).unwrap());
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn check3_multi_core_input_capture_modal_cancel_tab_ctrl_tab_ime_offset_and_esc() {
        let mut host = two_provider_host();

        // Provider 1 has a TextInput card + a modal button card + an allowed modal with confirm.
        let ti_surface = SurfaceDocument {
            provider_id: String::from("prov.a"),
            label: Segment::try_new("ti").unwrap(),
            version: Version::try_new(1).unwrap(),
            title: "TI".into(),
            commands: vec![CommandDecl {
                id: String::from("run"),
                payload_schema: EMPTY_PAYLOAD_SCHEMA.into(),
                captures: vec![],
                confirm: None,
            }],
            root: Node::Box(BoxNode {
                common: build::common(&build::nid("root")),
                style: build::style(),
                paint: build::plain_paint(),
                role: Role::Region,
                children: vec![
                    Node::TextInput(TextInputNode {
                        common: build::common(&build::nid("ti")),
                        multiline: false,
                        input_kind: InputKind::Text,
                        placeholder: build::lit_text("type"),
                        initial: build::lit_text(""),
                        submit: build::command("run"),
                        on_change: None,
                        enabled: None,
                        read_only: None,
                        max_length: None,
                    }),
                    Node::Button(ButtonNode {
                        common: build::common(&build::nid("go")),
                        content: vec![build::text("gl", "Go")],
                        on_activate: build::command("run"),
                        enabled: build::lit_bool(true),
                        active: None,
                        tooltip_node: None,
                        arg: None,
                    }),
                ],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            shortcuts: vec![],
            styles: None,
        };
        let modal_surface = button_surface("prov.a", "modal", "ModalConfirm", None, Some("Confirm modal?"));
        let doc_b = button_surface("prov.b", "b", "B", None, None);

        let k_ti = admit_surface(&mut host, 1, &ti_surface);
        let k_modal = admit_surface(&mut host, 1, &modal_surface);
        let k_b = admit_surface(&mut host, 2, &doc_b);

        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "A")
                .add_widget("ti", "TI", &k_ti, WidgetSpan::s2x1(), 0)
                .unwrap()
                .allow_modal(&k_modal)
                .unwrap(),
        );
        admit_manifest(
            &mut host,
            2,
            &WidgetManifest::new("prov.b", "B")
                .add_widget("b", "B", &k_b, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );

        host.frame(100, 1280.0, 760.0, 1.0).unwrap();
        let rect_a = host.provider(1).unwrap().cards[0].last_rect.unwrap();
        let rect_b = host.provider(2).unwrap().cards[0].last_rect.unwrap();
        assert!(rect_b.x > rect_a.x);

        // Pointer capture drag starting on card A stays captured by card A even when moved over card B.
        let mods = Modifiers::default();
        assert!(host.on_pointer_down((rect_a.x + 10.0, rect_a.y + 10.0), (1280.0, 760.0), PointerButton::Primary, mods));
        assert!(matches!(host.pointer_capture(), Some(TileTarget::Card { conn_id: 1, .. })));
        let (_, dirty_move) = host.on_pointer_move((rect_b.x + 20.0, rect_b.y + 20.0), (1280.0, 760.0), 1, mods, false);
        assert!(dirty_move);
        assert_eq!(host.provider(2).unwrap().cards[0].pending_events().len(), 0);

        // Opening modal sends PointerCancel to captured card and clears capture!
        host.open_modal_surface(1, &k_modal).unwrap();
        assert!(host.pointer_capture().is_none());
        assert!(
            host.provider(1).unwrap().cards[0]
                .pending_events()
                .iter()
                .any(|e| matches!(e, InputEvent::PointerCancel))
        );
        host.frame(110, 1280.0, 760.0, 1.0).unwrap();

        // Trigger modal's confirm button -> modal.confirming() is Some -> can_escape_close_modal is FALSE (Guardrail #4)!
        let m_rect = modal_rect(1280.0, 760.0);
        host.on_pointer_down((m_rect.x + 12.0, m_rect.y + 12.0), (1280.0, 760.0), PointerButton::Primary, mods);
        host.on_pointer_up((m_rect.x + 12.0, m_rect.y + 12.0), (1280.0, 760.0), PointerButton::Primary, mods, false);
        let f_conf = host.frame(120, 1280.0, 760.0, 1.0).unwrap();
        assert!(f_conf.confirming.is_some());
        assert!(!host.can_escape_close_modal(false, None));

        // Cancel confirm -> now Esc yields to active IME composition if present, otherwise closes modal.
        host.confirm(false, 125);
        host.frame(130, 1280.0, 760.0, 1.0).unwrap();
        let fake_composing_ime = ImeRequest {
            node: build::nid("ti"),
            multiline: false,
            caret: Rect { x: 0.0, y: 0.0, w: 1.0, h: 16.0 },
            window: thing_core::input::ImeWindow {
                text: "a".into(),
                start: 0,
                selection: (1, 1),
                composition: Some((0, 1)),
            },
        };
        assert!(!host.can_escape_close_modal(false, Some(&fake_composing_ime)));
        assert!(!host.can_escape_close_modal(true, None));
        assert!(host.can_escape_close_modal(false, None));
        host.close_modal();
        assert!(host.modal().is_none());

        // Ctrl+Tab cycles focus from card A to card B; Tab stays tile-local.
        let slot_a = host.provider(1).unwrap().cards[0].slot_id;
        let slot_b = host.provider(2).unwrap().cards[0].slot_id;
        assert_eq!(host.focused_tile(), Some(TileTarget::Card { conn_id: 1, slot_id: slot_a }));
        assert!(host.cycle_focus(false));
        assert_eq!(host.focused_tile(), Some(TileTarget::Card { conn_id: 2, slot_id: slot_b }));
        assert!(host.cycle_focus(true));
        assert_eq!(host.focused_tile(), Some(TileTarget::Card { conn_id: 1, slot_id: slot_a }));

        // Tab inside card A cycles locally (ti -> go -> ti) and IME caret is translated by rect_a!
        host.frame(140, 1280.0, 760.0, 1.0).unwrap();
        host.push_input_to_focus(InputEvent::Key {
            key: ThingKey::Tab,
            modifiers: mods,
            repeat: false,
        });
        let f_go = host.frame(145, 1280.0, 760.0, 1.0).unwrap();
        assert!(f_go.ime.is_none(), "first Tab moves focus from TextInput to Button");
        host.push_input_to_focus(InputEvent::Key {
            key: ThingKey::Tab,
            modifiers: mods,
            repeat: false,
        });
        let f_ime = host.frame(150, 1280.0, 760.0, 1.0).unwrap();
        let ime = f_ime.ime.expect("second Tab wraps focus back to TextInput inside card A");
        assert!(ime.caret.x >= rect_a.x);
        assert!(ime.caret.y >= rect_a.y);
    }

    #[test]
    fn check4_reconnect_rebuilds_only_reconnecting_conn_and_bounded_map_evicts_at_4097() {
        let mut map = BoundedInvocationMap::with_capacity(MAX_ISSUED_INVOCATIONS);
        for i in 0..4097usize {
            map.insert(format!("inv-{i}"), CardTarget::Card(1), "p".into());
        }
        assert_eq!(map.len(), 4096);
        assert!(map.get("inv-0").is_none(), "oldest invocation must be evicted");
        assert!(map.get("inv-1").is_some());
        assert!(map.get("inv-4096").is_some());

        let mut host = two_provider_host();
        let doc_a = button_surface("prov.a", "a", "A", None, None);
        let doc_b = button_surface("prov.b", "b", "B", None, None);
        let k_a = admit_surface(&mut host, 1, &doc_a);
        let k_b = admit_surface(&mut host, 2, &doc_b);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "A")
                .add_widget("a", "A", &k_a, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );
        admit_manifest(
            &mut host,
            2,
            &WidgetManifest::new("prov.b", "B")
                .add_widget("b", "B", &k_b, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );
        host.frame(100, 1280.0, 760.0, 1.0).unwrap();
        let b_slot_before = host.provider(2).unwrap().cards[0].slot_id;

        // Reconnect on conn 1 drops conn 1's cards/store/manifest, leaving conn 2 untouched!
        host.on_ws_event(1, NativeEventKind::WsDisconnected("reset".into()));
        assert!(host.provider(1).unwrap().cards.len() == 1);
        host.on_ws_event(1, NativeEventKind::WsConnected);
        assert!(host.provider(1).unwrap().cards.is_empty());
        assert!(host.provider(1).unwrap().manifest.is_none());
        assert_eq!(host.provider(2).unwrap().cards.len(), 1);
        assert_eq!(host.provider(2).unwrap().cards[0].slot_id, b_slot_before);
        assert!(host.provider(2).unwrap().is_connected());
    }

    #[test]
    fn check5_manifest_security_fail_closed_and_remove_record_teardown() {
        let mut host = two_provider_host();
        let doc_a = button_surface("prov.a", "a", "A", None, None);
        let modal_a = button_surface("prov.a", "m", "M", None, None);
        let k_a = admit_surface(&mut host, 1, &doc_a);
        let k_m = admit_surface(&mut host, 1, &modal_a);

        // 1. Refused AdmitState (no SchemaCatalog registered yet) -> fail closed, NOT decoded as manifest!
        let manifest = WidgetManifest::new("prov.a", "A")
            .add_widget("a", "A", &k_a, WidgetSpan::s2x1(), 0)
            .unwrap()
            .allow_modal(&k_m)
            .unwrap();
        let payload = manifest.encode_payload().unwrap();
        let admit_without_catalog = ws::encode(&ws::Frame::AdmitState {
            provider_id: "prov.a".into(),
            schema_name: WIDGET_MANIFEST_SCHEMA.into(),
            record_key: WIDGET_MANIFEST_KEY.into(),
            payload: payload.clone(),
        })
        .unwrap();
        assert!(host.apply_ws_frame_for(1, &admit_without_catalog).is_err());
        assert!(host.provider(1).unwrap().manifest.is_none());
        assert!(host.provider(1).unwrap().manifest_error.is_some());

        // 2. Valid catalog + manifest admits cleanly and allows opening modal.
        admit_manifest(&mut host, 1, &manifest);
        assert!(host.provider(1).unwrap().manifest.is_some());
        assert!(host.provider(1).unwrap().manifest_error.is_none());

        // Spoofed/unlisted modal key refused.
        assert!(host.open_modal_surface(1, "thing:surface:prov.b.evil").is_err());
        assert!(host.open_modal_surface(1, "thing:surface:prov.a.unlisted").is_err());
        // Allowed modal opens.
        host.open_modal_surface(1, &k_m).unwrap();
        assert!(host.modal().is_some());

        // 3. RemoveRecord of modal SurfaceDocument tears down modal cleanly.
        let remove_modal = ws::encode(&ws::Frame::RemoveRecord {
            provider_id: "prov.a".into(),
            schema_name: SurfaceDocument::SCHEMA_NAME.into(),
            record_key: k_m.clone(),
        })
        .unwrap();
        host.apply_ws_frame_for(1, &remove_modal).unwrap();
        assert!(host.modal().is_none());

        // Re-admit modal surface, reopen, then update manifest removing modal from allowed_modal_keys
        // -> preserves surviving card Core while tearing down disallowed PromotedModal!
        admit_surface(&mut host, 1, &modal_a);
        host.open_modal_surface(1, &k_m).unwrap();
        let surviving_slot = host.provider(1).unwrap().cards[0].slot_id;
        let updated_manifest = WidgetManifest::new("prov.a", "A")
            .add_widget("a", "A", &k_a, WidgetSpan::s2x1(), 0)
            .unwrap();
        admit_manifest(&mut host, 1, &updated_manifest);
        assert!(host.modal().is_none(), "manifest removing allowed_modal_key must close modal");
        assert_eq!(host.provider(1).unwrap().cards[0].slot_id, surviving_slot);

        // Re-allow modal, reopen, then RemoveRecord of manifest tears down modal and cards.
        admit_manifest(&mut host, 1, &manifest);
        host.open_modal_surface(1, &k_m).unwrap();
        let remove_man = ws::encode(&ws::Frame::RemoveRecord {
            provider_id: "prov.a".into(),
            schema_name: WIDGET_MANIFEST_SCHEMA.into(),
            record_key: WIDGET_MANIFEST_KEY.into(),
        })
        .unwrap();
        host.apply_ws_frame_for(1, &remove_man).unwrap();
        assert!(host.modal().is_none());
        assert!(host.provider(1).unwrap().manifest.is_none());

        // Re-admit manifest, open modal, then send changed SchemaCatalog for WIDGET_MANIFEST_SCHEMA
        // -> evicts manifest record, clears manifest, tears down modal!
        admit_manifest(&mut host, 1, &manifest);
        host.open_modal_surface(1, &k_m).unwrap();
        assert!(host.modal().is_some());
        let mut altered_members = wire::schema_members::<WidgetManifest>();
        altered_members[0].member_name = "ChangedVersion".into();
        let altered_cat = ws::encode(&ws::Frame::SchemaCatalog {
            schema_name: WIDGET_MANIFEST_SCHEMA.into(),
            members: altered_members,
        })
        .unwrap();
        host.apply_ws_frame_for(1, &altered_cat).unwrap();
        assert!(host.modal().is_none());
        assert!(host.provider(1).unwrap().manifest.is_none());

        // 4. Deep payload > 256 refused before AdmitState decode.
        let _ = check_payload_depth(&payload).unwrap();
    }

    #[test]
    fn check6_and_7_backdrop_excludes_scrim_and_single_provider_fallback_hides_host_header() {
        // Single-provider no-manifest fallback -> show_host_header == false (zero double-header).
        let mut single = AnsuzHost::new_single_url(
            "renderer.native",
            15_000,
            "ws://10.77.0.1:18890/ws".into(),
        )
        .unwrap();
        single.register_font(ubuntu_sans(), 400.0, 100.0, 0.0).unwrap();
        single.on_ws_event(1, NativeEventKind::WsConnected);
        let doc = button_surface("ygg.dash", "home", "Home", None, None);
        let key = admit_surface(&mut single, 1, &doc);
        single
            .apply_ws_frame(
                &ws::encode(&ws::Frame::MountSurface {
                    provider_id: "ygg.dash".into(),
                    surface_key: key,
                })
                .unwrap(),
            )
            .unwrap();
        let f_single = single.frame(100, 1280.0, 760.0, 1.0).unwrap();
        assert!(!f_single.show_host_header);

        // With PromotedModal open, scrim FillRect is in final IR but NEVER in backdrop_panels!
        let mut host = two_provider_host();
        let doc_a = button_surface("prov.a", "a", "A", None, None);
        let modal_a = button_surface("prov.a", "m", "M", None, None);
        let k_a = admit_surface(&mut host, 1, &doc_a);
        let k_m = admit_surface(&mut host, 1, &modal_a);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "A")
                .add_widget("a", "A", &k_a, WidgetSpan::s2x1(), 0)
                .unwrap()
                .allow_modal(&k_m)
                .unwrap(),
        );
        host.open_modal_surface(1, &k_m).unwrap();
        let f_modal = host.frame(100, 1280.0, 760.0, 1.0).unwrap();
        assert!(f_modal.show_host_header);
        assert!(
            f_modal.ir.ops.iter().any(|op| matches!(
                op,
                RenderOp::FillRect {
                    rect,
                    fill: FillPaint::Solid(c),
                    ..
                } if *rect == Rect { x: 0.0, y: 0.0, w: 1280.0, h: 760.0 } && c.a.get() == 160
            )),
            "modal scrim FillRect must be emitted in final IR"
        );
        assert!(
            !f_modal
                .backdrop_panels
                .iter()
                .any(|p| (p.w - 1280.0).abs() < 1.0 && (p.h - 760.0).abs() < 1.0),
            "collect_backdrop_panels must NEVER include full-viewport modal scrim: {:?}",
            f_modal.backdrop_panels
        );
    }

    fn glass_button_surface(provider: &str, label: &str, title: &str) -> SurfaceDocument {
        let mut doc = button_surface(provider, label, title, None, None);
        if let Node::Box(ref mut b) = doc.root {
            b.paint.background = Some(thing_contract::FillPaint::Solid(thing_contract::SolidFill {
                color: thing_contract::ColorVal::Rgba(build::rgba_u8(50, 64, 90, 140)),
            }));
        }
        doc
    }

    #[test]
    fn finding1_mosaic_vertical_scroll_clips_backdrop_panels_and_routes_scrolled_hits() {
        let mut host = two_provider_host();
        let mut man = WidgetManifest::new("prov.a", "Provider A");
        for i in 0..8 {
            let lbl = format!("w{i}");
            let doc = glass_button_surface("prov.a", &lbl, &format!("Tile {i}"));
            let sk = admit_surface(&mut host, 1, &doc);
            man = man
                .add_widget(&lbl, &format!("Tile {i}"), &sk, WidgetSpan::s2x1(), i)
                .unwrap();
        }
        admit_manifest(&mut host, 1, &man);
        // 8 S2X1 tiles on 4-col grid -> 4 rows * 200 + 3 * 10 = 830px > mosaic height (692px at 1280x760).
        let f0 = host.frame(100, 1280.0, 760.0, 1.0).unwrap();
        let area = crate::mosaic::mosaic_area(1280.0, 760.0, true);
        assert!(
            host.max_scroll_y() > 100.0,
            "expected vertical overflow, got {}",
            host.max_scroll_y()
        );
        assert_eq!(host.mosaic_scroll_y(), 0.0);
        for p in &f0.backdrop_panels {
            if p.y >= area.y - 1.0 {
                assert!(
                    p.y + p.h <= 760.5,
                    "panel leaked below viewport before scroll: {:?}",
                    p
                );
            }
        }

        // Scroll down until row 4 comes into view.
        let mods = Modifiers::default();
        assert!(host.on_wheel((200.0, area.y + 40.0), (1280.0, 760.0), |at| {
            InputEvent::Wheel {
                at,
                delta: (0.0, 500.0),
                unit: thing_core::input::WheelUnit::Units,
                modifiers: mods,
            }
        }));
        assert!((host.mosaic_scroll_y() - host.max_scroll_y()).abs() < 0.01);

        let f1 = host.frame(110, 1280.0, 760.0, 1.0).unwrap();
        for p in &f1.backdrop_panels {
            // Header glass panel sits at y=0..48; mosaic panels must stay clipped strictly inside `area`.
            if p.y > 49.0 {
                assert!(
                    p.y >= area.y - 0.5 && p.y + p.h <= area.y + area.h + 0.5,
                    "scrolled mosaic panel leaked outside mosaic_area {:?}: {:?}",
                    area,
                    p
                );
            }
        }

        // Clicking in the header area must NOT hit a card scrolled behind the header.
        assert!(!host.on_pointer_down((100.0, 24.0), (1280.0, 760.0), PointerButton::Primary, mods));
        // Clicking the last card (now scrolled into the bottom of `area`) hits it!
        let last_entry = host.last_layout.iter().rfind(|e| e.slot_id.is_some()).unwrap();
        let last_slot_id = last_entry.slot_id.unwrap();
        let click_pt = (last_entry.rect.x + 12.0, last_entry.rect.y + 12.0);
        assert!(rect_contains(area, click_pt));
        assert!(host.on_pointer_down(click_pt, (1280.0, 760.0), PointerButton::Primary, mods));
        assert_eq!(
            host.focused_tile(),
            Some(TileTarget::Card {
                conn_id: 1,
                slot_id: last_slot_id,
            })
        );
    }

    #[test]
    fn finding2_disconnect_clears_buffered_events_before_cancel_and_gates_outbound() {
        let mut host = two_provider_host();
        let doc = button_surface("prov.a", "a0", "A0", None, None);
        let sk = admit_surface(&mut host, 1, &doc);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "Provider A")
                .add_widget("a0", "A0", &sk, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );
        host.frame(100, 1280.0, 760.0, 1.0).unwrap();

        let (tx, rx) = std::sync::mpsc::sync_channel(256);
        host.provider_mut(1).unwrap().outbound_tx = Some(tx);

        // Buffer PointerDown + PointerUp without draining via frame(), and arm pointer_capture.
        let rect = host.last_layout[0].rect;
        let mods = Modifiers::default();
        assert!(host.on_pointer_down((rect.x + 10.0, rect.y + 10.0), (1280.0, 760.0), PointerButton::Primary, mods));
        host.provider_mut(1).unwrap().cards[0].push_event(InputEvent::PointerUp {
            at: (10.0, 10.0),
            button: PointerButton::Primary,
            modifiers: mods,
        });
        assert_eq!(host.provider(1).unwrap().cards[0].pending_events().len(), 2);

        // Disconnect clears buffered down/up BEFORE pushing PointerCancel!
        host.on_ws_event(1, NativeEventKind::WsDisconnected("drop".into()));
        let pending = host.provider(1).unwrap().cards[0].pending_events();
        assert_eq!(pending.len(), 1);
        assert!(matches!(pending[0], InputEvent::PointerCancel));

        // Framing while disconnected must NOT push outbound 0x10 frames onto `outbound_tx`.
        host.frame(110, 1280.0, 760.0, 1.0).unwrap();
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn finding3_unknown_command_result_rejected_before_record_store() {
        let mut host = two_provider_host();
        let doc = button_surface("prov.a", "a0", "A0", None, None);
        let sk = admit_surface(&mut host, 1, &doc);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "Provider A")
                .add_widget("a0", "A0", &sk, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );
        host.frame(100, 1280.0, 760.0, 1.0).unwrap();

        // 1. Unissued invocation_id -> rejected before RecordStore.admit_contract.
        let bad_key = "thing:result:never-issued.0".to_owned();
        let bad_frame = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "prov.a".into(),
            schema_name: CommandResult::SCHEMA_NAME.into(),
            record_key: bad_key.clone(),
            stored_at: store::PINNED_CLOCK.into(),
            payload: vec![0xc1],
        })
        .unwrap();
        assert!(host.apply_ws_frame_for(1, &bad_frame).is_err());
        let bad_addr = Address {
            provider: String::from("prov.a"),
            schema: String::from(CommandResult::SCHEMA_NAME),
            key: String::from(&bad_key),
        };
        assert!(matches!(host.provider(1).unwrap().store.read(&bad_addr), Lookup::Absent));
        assert!(host.provider_mut(1).unwrap().store.drain().is_empty());

        // 2. Real issued invocation, but CommandResult claims wrong provider_id -> also rejected before RecordStore!
        let rect = host.last_layout[0].rect;
        let mods = Modifiers::default();
        assert!(host.on_pointer_down((rect.x + 12.0, rect.y + 12.0), (1280.0, 760.0), PointerButton::Primary, mods));
        assert!(host.on_pointer_up((rect.x + 12.0, rect.y + 12.0), (1280.0, 760.0), PointerButton::Primary, mods, false));
        let f_inv = host.frame(110, 1280.0, 760.0, 1.0).unwrap();
        assert_eq!(f_inv.outbound_frames.len(), 1);
        let inv = match ws::decode(&f_inv.outbound_frames[0].1).unwrap() {
            ws::Frame::CommandInvocation { payload, .. } => wire::decode_invocation(&payload).unwrap(),
            other => panic!("unexpected {other:?}"),
        };
        let res = CommandResult::completed(&inv, Seq::first(), None, false, None);
        let (res_key, res_payload) = wire::encode_result(&res).unwrap();
        let wrong_prov_frame = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "spoof.prov".into(),
            schema_name: CommandResult::SCHEMA_NAME.into(),
            record_key: res_key.clone(),
            stored_at: store::PINNED_CLOCK.into(),
            payload: res_payload,
        })
        .unwrap();
        assert!(host.apply_ws_frame_for(1, &wrong_prov_frame).is_err());
        let addr = Address {
            provider: String::from("spoof.prov"),
            schema: String::from(CommandResult::SCHEMA_NAME),
            key: String::from(&res_key),
        };
        assert!(matches!(host.provider(1).unwrap().store.read(&addr), Lookup::Absent));
        assert!(host.provider_mut(1).unwrap().store.drain().is_empty());
    }

    #[test]
    fn finding4_sibling_ws_connect_and_disconnect_preserve_other_provider_ime_and_modal() {
        let mut host = two_provider_host();
        let doc_a = button_surface("prov.a", "a0", "A0", None, None);
        let modal_a = button_surface("prov.a", "modal", "Modal A", None, None);
        let sk_a = admit_surface(&mut host, 1, &doc_a);
        let mk_a = admit_surface(&mut host, 1, &modal_a);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "Provider A")
                .add_widget("a0", "A0", &sk_a, WidgetSpan::s2x1(), 0)
                .unwrap()
                .allow_modal(&mk_a)
                .unwrap(),
        );
        host.frame(100, 1280.0, 760.0, 1.0).unwrap();
        let card_a_target = TileTarget::Card {
            conn_id: 1,
            slot_id: host.provider(1).unwrap().cards[0].slot_id,
        };
        host.switch_focus(Some(card_a_target));

        // 1. Sibling conn 2 connect/disconnect preserves focused card on conn 1 (`!cleared_ime`).
        let eff_card_conn = host.on_ws_event(2, NativeEventKind::WsConnected);
        assert!(!eff_card_conn.cleared_ime);
        assert_eq!(host.focused_tile(), Some(card_a_target));

        // 2. Open modal on conn 1 -> sibling conn 2 connect/disconnect leaves conn 1 modal & IME untouched.
        host.open_modal_surface(1, &mk_a).unwrap();
        let eff_conn = host.on_ws_event(2, NativeEventKind::WsConnected);
        assert!(!eff_conn.cleared_ime);
        assert!(!eff_conn.closed_modal);
        assert!(host.has_modal());
        assert_eq!(host.focused_tile(), Some(TileTarget::Modal));

        let eff_disc = host.on_ws_event(2, NativeEventKind::WsDisconnected("lost".into()));
        assert!(!eff_disc.cleared_ime);
        assert!(!eff_disc.closed_modal);
        assert!(host.has_modal());

        // Conn 1 disconnect closes modal and clears IME!
        let eff_a = host.on_ws_event(1, NativeEventKind::WsDisconnected("drop".into()));
        assert!(eff_a.cleared_ime);
        assert!(eff_a.closed_modal);
        assert!(!host.has_modal());
    }

    #[test]
    fn finding5_occluded_background_card_confirm_cannot_hijack_open_modal() {
        let mut host = two_provider_host();
        let card_doc = button_surface("prov.a", "a0", "Danger", None, Some("Confirm background?"));
        let modal_doc = button_surface("prov.a", "modal", "Safe Modal", None, None);
        let sk_a = admit_surface(&mut host, 1, &card_doc);
        let mk_a = admit_surface(&mut host, 1, &modal_doc);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "Provider A")
                .add_widget("a0", "Danger", &sk_a, WidgetSpan::s2x1(), 0)
                .unwrap()
                .allow_modal(&mk_a)
                .unwrap(),
        );
        host.frame(100, 1280.0, 760.0, 1.0).unwrap();
        let rect = host.last_layout[0].rect;
        let mods = Modifiers::default();
        host.on_pointer_down((rect.x + 10.0, rect.y + 10.0), (1280.0, 760.0), PointerButton::Primary, mods);
        host.on_pointer_up((rect.x + 10.0, rect.y + 10.0), (1280.0, 760.0), PointerButton::Primary, mods, false);
        let f_bg = host.frame(110, 1280.0, 760.0, 1.0).unwrap();
        assert!(f_bg.confirming.is_some());

        // Opening non-confirming modal must suppress occluded card's confirm bar & ownership.
        host.open_modal_surface(1, &mk_a).unwrap();
        let f_modal = host.frame(120, 1280.0, 760.0, 1.0).unwrap();
        assert!(f_modal.confirming.is_none());
        assert!(!host.is_confirming());

        // Closing modal restores background card's confirming prompt cleanly.
        host.close_modal();
        let f_after = host.frame(130, 1280.0, 760.0, 1.0).unwrap();
        assert!(f_after.confirming.is_some());
    }

    #[test]
    fn finding7_invalid_manifest_clears_store_and_cards_and_remove_checks_provider_id() {
        let mut host = two_provider_host();
        let card_doc = button_surface("prov.a", "a0", "A0", None, None);
        let modal_doc = button_surface("prov.a", "modal", "Modal", None, None);
        let sk_a = admit_surface(&mut host, 1, &card_doc);
        let mk_a = admit_surface(&mut host, 1, &modal_doc);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "Provider A")
                .add_widget("a0", "A0", &sk_a, WidgetSpan::s2x1(), 0)
                .unwrap()
                .allow_modal(&mk_a)
                .unwrap(),
        );
        host.open_modal_surface(1, &mk_a).unwrap();
        assert!(host.has_modal());

        // Spoofed RemoveRecord with mismatched provider_id must NOT tear down manifest or modal.
        let spoof_rm_manifest = ws::encode(&ws::Frame::RemoveRecord {
            provider_id: "spoof".into(),
            schema_name: WIDGET_MANIFEST_SCHEMA.into(),
            record_key: WIDGET_MANIFEST_KEY.into(),
        })
        .unwrap();
        let out_rm_man = host.apply_ws_frame_for(1, &spoof_rm_manifest).unwrap();
        assert!(!out_rm_man.teardown_modal);
        assert!(host.provider(1).unwrap().manifest.is_some());
        assert!(host.has_modal());

        let spoof_rm_modal = ws::encode(&ws::Frame::RemoveRecord {
            provider_id: "spoof".into(),
            schema_name: SurfaceDocument::SCHEMA_NAME.into(),
            record_key: mk_a.clone(),
        })
        .unwrap();
        let out_rm_mod = host.apply_ws_frame_for(1, &spoof_rm_modal).unwrap();
        assert!(!out_rm_mod.teardown_modal);
        assert!(host.has_modal());

        // Invalid manifest update removes bad payload from store, clears manifest + cards, and closes modal.
        let bad_manifest_frame = ws::encode(&ws::Frame::AdmitState {
            provider_id: "prov.a".into(),
            schema_name: WIDGET_MANIFEST_SCHEMA.into(),
            record_key: WIDGET_MANIFEST_KEY.into(),
            payload: vec![0xFF, 0x00],
        })
        .unwrap();
        assert!(host.on_ws_event(1, NativeEventKind::WsFrame(bad_manifest_frame)).closed_modal);
        assert!(!host.has_modal());
        let conn = host.provider(1).unwrap();
        assert!(conn.manifest.is_none());
        assert!(conn.cards.is_empty());
        assert!(conn.manifest_error.is_some());
        assert!(matches!(
            conn.store.read(&Address {
                provider: String::from("prov.a"),
                schema: String::from(WIDGET_MANIFEST_SCHEMA),
                key: String::from(WIDGET_MANIFEST_KEY),
            }),
            Lookup::Absent
        ));
    }

    #[test]
    fn s2_mosaic_scroll_works_over_overflow_scroll_card_and_hides_offscreen_ime() {
        let mut host = two_provider_host();
        let mut man = WidgetManifest::new("prov.a", "Provider A");
        for i in 0..8 {
            let lbl = format!("w{i}");
            let mut doc = if i == 0 {
                SurfaceDocument {
                    provider_id: String::from("prov.a"),
                    label: Segment::try_new(&lbl).unwrap(),
                    version: Version::try_new(1).unwrap(),
                    title: "ScrollInput".into(),
                    commands: vec![CommandDecl {
                        id: String::from("run"),
                        payload_schema: EMPTY_PAYLOAD_SCHEMA.into(),
                        captures: vec![],
                        confirm: None,
                    }],
                    root: Node::Box(BoxNode {
                        common: build::common(&build::nid("root")),
                        style: thing_contract::BoxStyle {
                            overflow: thing_contract::Overflow::Scroll,
                            ..build::style()
                        },
                        paint: build::plain_paint(),
                        role: Role::Region,
                        children: vec![Node::TextInput(TextInputNode {
                            common: build::common(&build::nid("ti")),
                            multiline: false,
                            input_kind: InputKind::Text,
                            placeholder: build::lit_text("type"),
                            initial: build::lit_text("hi"),
                            submit: build::command("run"),
                            on_change: None,
                            enabled: None,
                            read_only: None,
                            max_length: None,
                        })],
                        on_pointer: None,
                        on_wheel: None,
                        tooltip_node: None,
                    }),
                    shortcuts: vec![],
                    styles: None,
                }
            } else {
                button_surface("prov.a", &lbl, &format!("Tile {i}"), None, None)
            };
            if let Node::Box(ref mut b) = doc.root {
                b.style.overflow = thing_contract::Overflow::Scroll;
            }
            let sk = admit_surface(&mut host, 1, &doc);
            man = man
                .add_widget(&lbl, &format!("Tile {i}"), &sk, WidgetSpan::s2x1(), i)
                .unwrap();
        }
        admit_manifest(&mut host, 1, &man);
        host.on_window_focus(true);
        let f0 = host.frame(100, 1280.0, 760.0, 1.0).unwrap();
        assert!(host.max_scroll_y() > 210.0);
        // Card 0 has TextInput and is focused & visible -> IME present.
        let card0_rect = host.last_layout[0].rect;
        let mods = Modifiers::default();
        assert!(host.on_pointer_down((card0_rect.x + 10.0, card0_rect.y + 10.0), (1280.0, 760.0), PointerButton::Primary, mods));
        assert!(host.on_pointer_up((card0_rect.x + 10.0, card0_rect.y + 10.0), (1280.0, 760.0), PointerButton::Primary, mods, false));
        let f1 = host.frame(110, 1280.0, 760.0, 1.0).unwrap();
        assert!(f1.ime.is_some());
        let _ = f0;

        // Wheel over card 0 (which has Overflow::Scroll!) MUST still scroll the mosaic!
        assert!(host.on_wheel((card0_rect.x + 10.0, card0_rect.y + 10.0), (1280.0, 760.0), |at| {
            InputEvent::Wheel {
                at,
                delta: (0.0, 260.0),
                unit: thing_core::input::WheelUnit::Units,
                modifiers: mods,
            }
        }));
        assert!(host.mosaic_scroll_y() >= 250.0);

        // Card 0 (height 200) is now scrolled completely above `mosaic_area.y` -> IME must be suppressed!
        let f2 = host.frame(120, 1280.0, 760.0, 1.0).unwrap();
        assert!(f2.ime.is_none(), "expected offscreen card IME to be suppressed, got {:?}", f2.ime);
    }

    #[test]
    fn s2_mismatched_provider_manifest_preserves_live_state_and_same_provider_error_clears_focus() {
        let mut host = two_provider_host();
        let card_doc = button_surface("prov.a", "a0", "A0", None, None);
        let modal_doc = button_surface("prov.a", "modal", "Modal", None, None);
        let sk_a = admit_surface(&mut host, 1, &card_doc);
        let mk_a = admit_surface(&mut host, 1, &modal_doc);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "Provider A")
                .add_widget("a0", "A0", &sk_a, WidgetSpan::s2x1(), 0)
                .unwrap()
                .allow_modal(&mk_a)
                .unwrap(),
        );
        host.frame(100, 1280.0, 760.0, 1.0).unwrap();
        host.open_modal_surface(1, &mk_a).unwrap();

        // Spoofed AdmitState for thing:widgets from wrong provider must NOT drop live manifest, cards, or modal.
        let spoof_manifest = ws::encode(&ws::Frame::AdmitState {
            provider_id: "spoof.prov".into(),
            schema_name: WIDGET_MANIFEST_SCHEMA.into(),
            record_key: WIDGET_MANIFEST_KEY.into(),
            payload: vec![0xFF, 0x00],
        })
        .unwrap();
        assert!(host.apply_ws_frame_for(1, &spoof_manifest).is_err());
        let conn = host.provider(1).unwrap();
        assert!(conn.manifest.is_some());
        assert_eq!(conn.cards.len(), 1);
        assert!(conn.manifest_error.is_none());
        assert!(host.has_modal());

        // Close modal, focus card 0, then send invalid manifest from SAME provider -> reconciles focus + cleared_ime!
        host.close_modal();
        let card0 = TileTarget::Card {
            conn_id: 1,
            slot_id: host.provider(1).unwrap().cards[0].slot_id,
        };
        host.switch_focus(Some(card0));
        let bad_same = ws::encode(&ws::Frame::AdmitState {
            provider_id: "prov.a".into(),
            schema_name: WIDGET_MANIFEST_SCHEMA.into(),
            record_key: WIDGET_MANIFEST_KEY.into(),
            payload: vec![0xFF, 0x00],
        })
        .unwrap();
        let eff = host.on_ws_event(1, NativeEventKind::WsFrame(bad_same));
        assert!(eff.cleared_ime);
        assert!(host.focused_tile().is_none());
        assert!(host.provider(1).unwrap().manifest_error.is_some());

        // RemoveRecord on thing:widgets when manifest.is_none() clears manifest_error.
        let rm_man = ws::encode(&ws::Frame::RemoveRecord {
            provider_id: "prov.a".into(),
            schema_name: WIDGET_MANIFEST_SCHEMA.into(),
            record_key: WIDGET_MANIFEST_KEY.into(),
        })
        .unwrap();
        assert!(host.apply_ws_frame_for(1, &rm_man).is_ok());
        assert!(host.provider(1).unwrap().manifest_error.is_none());
    }

    #[test]
    fn s2_seq_validation_and_open_modal_clears_confirm_owner() {
        assert_eq!(extract_result_invocation_id("thing:result:abc.1"), Some("abc"));
        assert_eq!(extract_result_invocation_id("thing:result:abc.0"), None);
        assert_eq!(extract_result_invocation_id("thing:result:abc.bogus"), None);

        let mut host = two_provider_host();
        let card_doc = button_surface("prov.a", "a0", "Danger", None, Some("Confirm background?"));
        let modal_doc = button_surface("prov.a", "modal", "Safe Modal", None, None);
        let sk_a = admit_surface(&mut host, 1, &card_doc);
        let mk_a = admit_surface(&mut host, 1, &modal_doc);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "Provider A")
                .add_widget("a0", "Danger", &sk_a, WidgetSpan::s2x1(), 0)
                .unwrap()
                .allow_modal(&mk_a)
                .unwrap(),
        );
        host.frame(100, 1280.0, 760.0, 1.0).unwrap();

        // Trigger confirming button -> arms confirm_owner.
        let rect = host.last_layout[0].rect;
        let mods = Modifiers::default();
        assert!(host.on_pointer_down((rect.x + 12.0, rect.y + 12.0), (1280.0, 760.0), PointerButton::Primary, mods));
        assert!(host.on_pointer_up((rect.x + 12.0, rect.y + 12.0), (1280.0, 760.0), PointerButton::Primary, mods, false));
        let f_bg = host.frame(110, 1280.0, 760.0, 1.0).unwrap();
        assert!(f_bg.confirming.is_some());
        assert!(host.is_confirming());

        // open_modal_surface MUST clear confirm_owner immediately even before next frame!
        host.open_modal_surface(1, &mk_a).unwrap();
        assert!(!host.is_confirming());
        host.close_modal();
        host.frame(112, 1280.0, 760.0, 1.0).unwrap();

        // Accept confirmation to emit an active invocation, then verify malformed seq `.bogus`
        // is rejected BEFORE RecordStore admission.
        assert!(host.confirm(true, 115));
        let f_inv = host.frame(120, 1280.0, 760.0, 1.0).unwrap();
        assert_eq!(f_inv.outbound_frames.len(), 1);
        let inv = match ws::decode(&f_inv.outbound_frames[0].1).unwrap() {
            ws::Frame::CommandInvocation { payload, .. } => wire::decode_invocation(&payload).unwrap(),
            other => panic!("unexpected {other:?}"),
        };
        let bogus_key = format!("thing:result:{}.bogus", inv.invocation_id);
        let bogus_res = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "prov.a".into(),
            schema_name: CommandResult::SCHEMA_NAME.into(),
            record_key: bogus_key.clone(),
            stored_at: store::PINNED_CLOCK.into(),
            payload: vec![0xc1],
        })
        .unwrap();
        assert!(host.apply_ws_frame_for(1, &bogus_res).is_err());
        assert!(matches!(
            host.provider(1).unwrap().store.read(&Address {
                provider: String::from("prov.a"),
                schema: String::from(CommandResult::SCHEMA_NAME),
                key: String::from(&bogus_key),
            }),
            Lookup::Absent
        ));
    }

    fn interactive_surface(
        provider: &str,
        label: &str,
        with_pointer: bool,
        with_wheel: bool,
    ) -> SurfaceDocument {
        let mut commands = Vec::new();
        if with_pointer {
            commands.push(CommandDecl {
                id: String::from("ptr"),
                payload_schema: String::from(thing_contract::PointerEventPayload::SCHEMA_NAME),
                captures: vec![],
                confirm: None,
            });
        }
        if with_wheel {
            commands.push(CommandDecl {
                id: String::from("whl"),
                payload_schema: String::from(thing_contract::WheelEventPayload::SCHEMA_NAME),
                captures: vec![],
                confirm: None,
            });
        }
        SurfaceDocument {
            provider_id: String::from(provider),
            label: Segment::try_new(label).unwrap(),
            version: Version::try_new(1).unwrap(),
            title: label.into(),
            commands,
            root: Node::Box(BoxNode {
                common: build::common(&build::nid("canvas")),
                style: thing_contract::BoxStyle {
                    margin: build::edges(build::px(0.0)),
                    size: build::size2(build::pct(100.0), build::pct(100.0)),
                    ..build::style()
                },
                paint: build::plain_paint(),
                role: Role::Region,
                children: vec![],
                on_pointer: with_pointer.then(|| build::command("ptr")),
                on_wheel: with_wheel.then(|| build::command("whl")),
                tooltip_node: None,
            }),
            shortcuts: vec![],
            styles: None,
        }
    }

    fn decode_pointer_payloads(frame: &NativeFrame) -> Vec<thing_contract::PointerEventPayload> {
        frame
            .outbound_frames
            .iter()
            .filter_map(|(_, bytes)| match ws::decode(bytes).ok()? {
                ws::Frame::CommandInvocation { payload, .. } => {
                    let inv = wire::decode_invocation(&payload).ok()?;
                    rmp_serde::from_slice(&inv.payload.bytes).ok()
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn cut4_middle_and_secondary_drag_capture_across_tiles_and_same_frame_real_coords() {
        use thing_contract::{PointerButton as WireBtn, PointerPhase};

        let mut host = two_provider_host();
        let doc_a = interactive_surface("prov.a", "canvas", true, false);
        let doc_b = interactive_surface("prov.b", "other", true, false);
        let k_a = admit_surface(&mut host, 1, &doc_a);
        let k_b = admit_surface(&mut host, 2, &doc_b);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "A")
                .add_widget("a", "A", &k_a, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );
        admit_manifest(
            &mut host,
            2,
            &WidgetManifest::new("prov.b", "B")
                .add_widget("b", "B", &k_b, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );
        let viewport = (1280.0, 760.0);
        host.frame(100, viewport.0, viewport.1, 1.0).unwrap();

        let rect_a = host.provider(1).unwrap().cards[0].last_rect.unwrap();
        let rect_b = host.provider(2).unwrap().cards[0].last_rect.unwrap();
        let target_a = TileTarget::Card {
            conn_id: 1,
            slot_id: host.provider(1).unwrap().cards[0].slot_id,
        };
        let mods = Modifiers::default();

        // 1. Multi-frame Middle drag across tile edge into card B (and over_chrome=true / over_overlay=true).
        assert!(host.on_pointer_down(
            (rect_a.x + 20.0, rect_a.y + 30.0),
            viewport,
            PointerButton::Middle,
            mods,
        ));
        assert_eq!(host.pointer_capture(), Some(target_a));
        assert_eq!(host.captured_button(), Some(PointerButton::Middle));
        assert_eq!(host.focused_tile(), Some(target_a));
        let f_down = host.frame(110, viewport.0, viewport.1, 1.0).unwrap();
        let p_down = decode_pointer_payloads(&f_down);
        assert_eq!(p_down.len(), 1);
        assert_eq!(p_down[0].phase, PointerPhase::Down);
        assert_eq!(p_down[0].button, WireBtn::Middle);

        let outside_pos = (rect_b.x + 50.0, rect_b.y + 40.0);
        let (_, dirty_move) = host.on_pointer_move(outside_pos, viewport, 4, mods, true);
        assert!(dirty_move);
        assert!(host.provider(2).unwrap().cards[0].pending_events().is_empty());
        let f_move = host.frame(120, viewport.0, viewport.1, 1.0).unwrap();
        let p_move = decode_pointer_payloads(&f_move);
        assert_eq!(p_move.len(), 1);
        assert_eq!(p_move[0].phase, PointerPhase::Move);
        assert_eq!(p_move[0].button, WireBtn::Middle);
        assert!((p_move[0].local_x.get() - (outside_pos.0 - rect_a.x) as f64).abs() < 0.01);
        assert!((p_move[0].local_y.get() - (outside_pos.1 - rect_a.y) as f64).abs() < 0.01);

        // Release Middle over overlay: MUST still deliver real tile-local coords, never (-1, -1).
        assert!(host.on_pointer_up(outside_pos, viewport, PointerButton::Middle, mods, true));
        assert_eq!(host.pointer_capture(), None);
        assert_eq!(host.captured_button(), None);
        let f_up = host.frame(130, viewport.0, viewport.1, 1.0).unwrap();
        let p_up = decode_pointer_payloads(&f_up);
        assert_eq!(p_up.len(), 1);
        assert_eq!(p_up[0].phase, PointerPhase::Up);
        assert_eq!(p_up[0].button, WireBtn::Middle);
        assert!((p_up[0].local_x.get() - (outside_pos.0 - rect_a.x) as f64).abs() < 0.01);
        assert!((p_up[0].local_y.get() - (outside_pos.1 - rect_a.y) as f64).abs() < 0.01);

        // 2. Same-frame Secondary Down + Move + Up across tile edge & overlay -> real coords!
        let drag_start_local = (15.0, 25.0);
        let drag_end = (rect_b.x + 80.0, rect_b.y + 60.0);
        let drag_end_local = (drag_end.0 - rect_a.x, drag_end.1 - rect_a.y);
        assert!(host.on_pointer_down(
            (rect_a.x + drag_start_local.0, rect_a.y + drag_start_local.1),
            viewport,
            PointerButton::Secondary,
            mods,
        ));
        let _ = host.on_pointer_move(drag_end, viewport, 2, mods, true);
        assert!(host.on_pointer_up(drag_end, viewport, PointerButton::Secondary, mods, true));
        assert_eq!(
            host.provider(1).unwrap().cards[0].pending_events(),
            &[
                InputEvent::PointerDown {
                    at: drag_start_local,
                    button: PointerButton::Secondary,
                    modifiers: mods,
                },
                InputEvent::PointerMove {
                    at: drag_end_local,
                    buttons: 2,
                    modifiers: mods,
                },
                InputEvent::PointerUp {
                    at: drag_end_local,
                    button: PointerButton::Secondary,
                    modifiers: mods,
                },
            ]
        );
        let f_same = host.frame(140, viewport.0, viewport.1, 1.0).unwrap();
        let p_same = decode_pointer_payloads(&f_same);
        assert_eq!(p_same.len(), 2);
        assert_eq!(p_same[0].phase, PointerPhase::Down);
        assert_eq!(p_same[0].button, WireBtn::Secondary);
        assert_eq!(p_same[1].phase, PointerPhase::Up);
        assert_eq!(p_same[1].button, WireBtn::Secondary);
        assert!((p_same[1].local_x.get() - drag_end_local.0 as f64).abs() < 0.01);
        assert!((p_same[1].local_y.get() - drag_end_local.1 as f64).abs() < 0.01);
    }

    #[test]
    fn cut4_chord_on_second_tile_and_non_matching_release_preserve_capture_and_focus() {
        let mut host = two_provider_host();
        let doc_a = interactive_surface("prov.a", "a", true, false);
        let doc_b = interactive_surface("prov.b", "b", true, false);
        let k_a = admit_surface(&mut host, 1, &doc_a);
        let k_b = admit_surface(&mut host, 2, &doc_b);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "A")
                .add_widget("a", "A", &k_a, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );
        admit_manifest(
            &mut host,
            2,
            &WidgetManifest::new("prov.b", "B")
                .add_widget("b", "B", &k_b, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );
        let viewport = (1280.0, 760.0);
        host.frame(100, viewport.0, viewport.1, 1.0).unwrap();

        let rect_a = host.provider(1).unwrap().cards[0].last_rect.unwrap();
        let rect_b = host.provider(2).unwrap().cards[0].last_rect.unwrap();
        let target_a = TileTarget::Card {
            conn_id: 1,
            slot_id: host.provider(1).unwrap().cards[0].slot_id,
        };
        let mods = Modifiers::default();

        // Capture card A with Middle.
        assert!(host.on_pointer_down(
            (rect_a.x + 10.0, rect_a.y + 10.0),
            viewport,
            PointerButton::Middle,
            mods,
        ));
        host.frame(110, viewport.0, viewport.1, 1.0).unwrap();
        assert_eq!(host.pointer_capture(), Some(target_a));
        assert_eq!(host.captured_button(), Some(PointerButton::Middle));
        assert_eq!(host.focused_tile(), Some(target_a));

        // Primary Down on card B while card A holds Middle capture: DROPPED!
        assert!(!host.on_pointer_down(
            (rect_b.x + 10.0, rect_b.y + 10.0),
            viewport,
            PointerButton::Primary,
            mods,
        ));
        assert_eq!(host.pointer_capture(), Some(target_a));
        assert_eq!(host.captured_button(), Some(PointerButton::Middle));
        assert_eq!(host.focused_tile(), Some(target_a));
        assert!(host.provider(2).unwrap().cards[0].pending_events().is_empty());

        // Secondary Down on card A while Middle is captured: ALSO dropped cleanly.
        assert!(!host.on_pointer_down(
            (rect_a.x + 20.0, rect_a.y + 20.0),
            viewport,
            PointerButton::Secondary,
            mods,
        ));
        assert_eq!(host.captured_button(), Some(PointerButton::Middle));
        assert!(host.provider(1).unwrap().cards[0].pending_events().is_empty());

        // Non-matching Primary Up on card B: MUST NOT drop capture or push to card B!
        assert!(!host.on_pointer_up(
            (rect_b.x + 10.0, rect_b.y + 10.0),
            viewport,
            PointerButton::Primary,
            mods,
            false,
        ));
        assert_eq!(host.pointer_capture(), Some(target_a));
        assert_eq!(host.captured_button(), Some(PointerButton::Middle));
        assert!(host.provider(2).unwrap().cards[0].pending_events().is_empty());
        assert!(host.provider(1).unwrap().cards[0].core.has_active_pointer_press());
        assert!(!host.provider(2).unwrap().cards[0].core.has_active_press());

        // Matching Middle Up releases capture cleanly.
        assert!(host.on_pointer_up(
            (rect_b.x + 10.0, rect_b.y + 10.0),
            viewport,
            PointerButton::Middle,
            mods,
            false,
        ));
        assert_eq!(host.pointer_capture(), None);
        assert_eq!(host.captured_button(), None);
    }

    #[test]
    fn cut4_wheel_yields_mosaic_scroll_for_wants_wheel_card() {
        let mut host = two_provider_host();
        let mut man = WidgetManifest::new("prov.a", "Provider A");
        for i in 0..8 {
            let lbl = format!("w{i}");
            let doc = if i == 0 {
                interactive_surface("prov.a", &lbl, false, true)
            } else {
                button_surface("prov.a", &lbl, &format!("Tile {i}"), None, None)
            };
            let sk = admit_surface(&mut host, 1, &doc);
            man = man
                .add_widget(&lbl, &format!("Tile {i}"), &sk, WidgetSpan::s2x1(), i)
                .unwrap();
        }
        admit_manifest(&mut host, 1, &man);
        let viewport = (1280.0, 760.0);
        host.frame(100, viewport.0, viewport.1, 1.0).unwrap();
        assert!(host.max_scroll_y() > 100.0);

        let card0_rect = host.last_layout[0].rect;
        let card1_rect = host.last_layout[1].rect;
        let mods = Modifiers::default();

        // Wheel over card 0 (has on_wheel -> wants_wheel == true) yields mosaic scroll and routes to card 0!
        assert!(host.host_hints(Some((card0_rect.x + 10.0, card0_rect.y + 10.0))).wants_wheel);
        assert!(host.on_wheel(
            (card0_rect.x + 10.0, card0_rect.y + 10.0),
            viewport,
            |at| InputEvent::Wheel {
                at,
                delta: (0.0, 120.0),
                unit: thing_core::input::WheelUnit::Units,
                modifiers: mods,
            },
        ));
        assert_eq!(host.mosaic_scroll_y(), 0.0, "on_wheel card must prevent mosaic scroll");
        let f_whl = host.frame(110, viewport.0, viewport.1, 1.0).unwrap();
        assert_eq!(f_whl.outbound_frames.len(), 1, "on_wheel card must emit WheelEvent invocation");

        // Wheel over card 1 (plain button, wants_wheel == false) still scrolls the mosaic!
        assert!(!host.host_hints(Some((card1_rect.x + 10.0, card1_rect.y + 10.0))).wants_wheel);
        assert!(host.on_wheel(
            (card1_rect.x + 10.0, card1_rect.y + 10.0),
            viewport,
            |at| InputEvent::Wheel {
                at,
                delta: (0.0, 120.0),
                unit: thing_core::input::WheelUnit::Units,
                modifiers: mods,
            },
        ));
        assert!(host.mosaic_scroll_y() > 0.0);
    }

    #[test]
    fn cut4_focus_loss_during_middle_drag_emits_cancel_once_and_clears_capture() {
        use thing_contract::{PointerButton as WireBtn, PointerPhase};

        let mut host = two_provider_host();
        let doc = interactive_surface("prov.a", "canvas", true, false);
        let k_a = admit_surface(&mut host, 1, &doc);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "A")
                .add_widget("a", "A", &k_a, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );
        let viewport = (1280.0, 760.0);
        host.frame(100, viewport.0, viewport.1, 1.0).unwrap();
        let rect = host.last_layout[0].rect;
        let mods = Modifiers::default();

        assert!(host.on_pointer_down(
            (rect.x + 20.0, rect.y + 20.0),
            viewport,
            PointerButton::Middle,
            mods,
        ));
        host.frame(110, viewport.0, viewport.1, 1.0).unwrap();
        assert_eq!(host.captured_button(), Some(PointerButton::Middle));
        assert!(host.has_active_press());

        // Focus(false) clears capture and emits Cancel exactly once.
        assert!(host.on_window_focus(false));
        assert_eq!(host.pointer_capture(), None);
        assert_eq!(host.captured_button(), None);
        assert!(!host.has_active_press());

        let f_cancel = host.frame(120, viewport.0, viewport.1, 1.0).unwrap();
        let payloads = decode_pointer_payloads(&f_cancel);
        assert_eq!(payloads.len(), 1, "expected exactly one Cancel invocation");
        assert_eq!(payloads[0].phase, PointerPhase::Cancel);
        assert_eq!(payloads[0].button, WireBtn::Middle);
    }

    fn pointer_canvas_with_button_surface(provider: &str, label: &str) -> SurfaceDocument {
        SurfaceDocument {
            provider_id: String::from(provider),
            label: Segment::try_new(label).unwrap(),
            version: Version::try_new(1).unwrap(),
            title: label.into(),
            commands: vec![
                CommandDecl {
                    id: String::from("ptr"),
                    payload_schema: String::from(thing_contract::PointerEventPayload::SCHEMA_NAME),
                    captures: vec![],
                    confirm: None,
                },
                CommandDecl {
                    id: String::from("btn_cmd"),
                    payload_schema: EMPTY_PAYLOAD_SCHEMA.into(),
                    captures: vec![],
                    confirm: None,
                },
            ],
            root: Node::Box(BoxNode {
                common: build::common(&build::nid("canvas")),
                style: thing_contract::BoxStyle {
                    margin: build::edges(build::px(0.0)),
                    size: build::size2(build::pct(100.0), build::pct(100.0)),
                    ..build::style()
                },
                paint: build::plain_paint(),
                role: Role::Region,
                children: vec![Node::Button(ButtonNode {
                    common: build::common(&build::nid("inner_btn")),
                    content: vec![build::text("btn_lbl", "Click")],
                    on_activate: build::command("btn_cmd"),
                    enabled: build::lit_bool(true),
                    active: None,
                    tooltip_node: None,
                    arg: None,
                })],
                on_pointer: Some(build::command("ptr")),
                on_wheel: None,
                tooltip_node: None,
            }),
            shortcuts: vec![],
            styles: None,
        }
    }

    #[test]
    fn cut4_fix_same_frame_pointer_up_then_button_down_up_over_overlay_substitutes_off_surface() {
        let viewport = (1280.0, 760.0);
        let mods = Modifiers::default();

        for initial_btn in [PointerButton::Primary, PointerButton::Middle] {
            let mut host = two_provider_host();
            let doc = pointer_canvas_with_button_surface("prov.a", "mixed");
            let sk = admit_surface(&mut host, 1, &doc);
            admit_manifest(
                &mut host,
                1,
                &WidgetManifest::new("prov.a", "A")
                    .add_widget("a", "A", &sk, WidgetSpan::s2x1(), 0)
                    .unwrap(),
            );
            host.frame(100, viewport.0, viewport.1, 1.0).unwrap();
            let rect = host.provider(1).unwrap().cards[0].last_rect.unwrap();

            // Inside the Box.on_pointer, well outside the top-left Button.
            let canvas_pos = (rect.x + rect.w - 20.0, rect.y + rect.h - 20.0);
            // Inside the Button at the top-left of the tile.
            let btn_pos = (rect.x + 12.0, rect.y + 12.0);
            // Sanity check: canvas_pos starts a pointer press; btn_pos hits the Button (not pointer press).
            assert!(
                host.provider(1).unwrap().cards[0]
                    .core
                    .would_start_pointer_press((canvas_pos.0 - rect.x, canvas_pos.1 - rect.y), initial_btn)
            );
            assert!(
                !host.provider(1).unwrap().cards[0]
                    .core
                    .would_start_pointer_press((btn_pos.0 - rect.x, btn_pos.1 - rect.y), PointerButton::Primary)
            );

            // Frame 1: press initial_btn on Box.on_pointer and commit into Core.
            assert!(host.on_pointer_down(canvas_pos, viewport, initial_btn, mods));
            let f1 = host.frame(110, viewport.0, viewport.1, 1.0).unwrap();
            assert_eq!(decode_pointer_payloads(&f1).len(), 1);
            assert!(host.provider(1).unwrap().cards[0].core.has_active_pointer_press());
            assert!(host.provider(1).unwrap().cards[0].is_pointer_handler_press());

            // Frame 2 (same frame): release initial_btn, press Primary on inner Button,
            // then release Primary over overlay (`over_overlay = true`) at btn_pos!
            assert!(host.on_pointer_up(canvas_pos, viewport, initial_btn, mods, false));
            assert!(!host.provider(1).unwrap().cards[0].is_pointer_handler_press());

            assert!(host.on_pointer_down(btn_pos, viewport, PointerButton::Primary, mods));
            assert!(!host.provider(1).unwrap().cards[0].is_pointer_handler_press());

            assert!(host.on_pointer_up(btn_pos, viewport, PointerButton::Primary, mods, true));
            let pending = host.provider(1).unwrap().cards[0].pending_events();
            assert_eq!(
                pending.last(),
                Some(&InputEvent::PointerUp {
                    at: (-1.0, -1.0),
                    button: PointerButton::Primary,
                    modifiers: mods,
                }),
                "Button release over overlay after same-frame {initial_btn:?} release MUST substitute (-1, -1)"
            );

            let f2 = host.frame(120, viewport.0, viewport.1, 1.0).unwrap();
            // Only the initial_btn PointerUp invocation should fire; btn_cmd MUST NOT activate!
            let emitted_cmds: Vec<String> = f2
                .outbound_frames
                .iter()
                .filter_map(|(_, bytes)| match ws::decode(bytes).ok()? {
                    ws::Frame::CommandInvocation { payload, .. } => {
                        Some(wire::decode_invocation(&payload).ok()?.command.as_str().to_owned())
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(
                emitted_cmds,
                vec!["ptr".to_owned()],
                "Button MUST NOT activate when released over overlay after same-frame {initial_btn:?} Up"
            );
        }
    }

    #[test]
    fn cut4_fix_same_frame_up_btn_a_then_down_btn_b_on_pointer_up_over_overlay_preserves_coords() {
        use thing_contract::{PointerButton as WireBtn, PointerPhase};

        let viewport = (1280.0, 760.0);
        let mods = Modifiers::default();
        let mut host = two_provider_host();
        let doc = pointer_canvas_with_button_surface("prov.a", "mixed");
        let sk = admit_surface(&mut host, 1, &doc);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "A")
                .add_widget("a", "A", &sk, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );
        host.frame(100, viewport.0, viewport.1, 1.0).unwrap();
        let rect = host.provider(1).unwrap().cards[0].last_rect.unwrap();

        let canvas_pos = (rect.x + rect.w - 20.0, rect.y + rect.h - 20.0);
        let overlay_pos = (rect.x + 60.0, rect.y + 45.0);
        let overlay_local = (overlay_pos.0 - rect.x, overlay_pos.1 - rect.y);

        // Frame 1: Middle Down on Box.on_pointer -> frame() so Core holds active_button == Middle.
        assert!(host.on_pointer_down(canvas_pos, viewport, PointerButton::Middle, mods));
        host.frame(110, viewport.0, viewport.1, 1.0).unwrap();
        assert!(host.provider(1).unwrap().cards[0].core.has_active_pointer_press());

        // Frame 2 (same frame): Up(Middle) -> Down(Primary on Box.on_pointer) -> Up(Primary over overlay).
        // Because core_press_ended is true, Down(Primary) queries fresh hit ignoring pre-frame Middle!
        assert!(host.on_pointer_up(canvas_pos, viewport, PointerButton::Middle, mods, false));
        assert!(host.on_pointer_down(canvas_pos, viewport, PointerButton::Primary, mods));
        assert!(
            host.provider(1).unwrap().cards[0].is_pointer_handler_press(),
            "same-frame Primary Down on on_pointer after Middle Up must mark pointer_handler_press"
        );
        assert!(host.on_pointer_up(overlay_pos, viewport, PointerButton::Primary, mods, true));

        let pending = host.provider(1).unwrap().cards[0].pending_events();
        assert_eq!(
            pending.last(),
            Some(&InputEvent::PointerUp {
                at: overlay_local,
                button: PointerButton::Primary,
                modifiers: mods,
            }),
            "Primary on_pointer release over overlay must preserve real coords (not (-1, -1))"
        );

        let f2 = host.frame(120, viewport.0, viewport.1, 1.0).unwrap();
        let payloads = decode_pointer_payloads(&f2);
        assert_eq!(payloads.len(), 3);
        assert_eq!(payloads[0].phase, PointerPhase::Up);
        assert_eq!(payloads[0].button, WireBtn::Middle);
        assert_eq!(payloads[1].phase, PointerPhase::Down);
        assert_eq!(payloads[1].button, WireBtn::Primary);
        assert_eq!(payloads[2].phase, PointerPhase::Up);
        assert_eq!(payloads[2].button, WireBtn::Primary);
        assert!((payloads[2].local_x.get() - overlay_local.0 as f64).abs() < 0.01);
        assert!((payloads[2].local_y.get() - overlay_local.1 as f64).abs() < 0.01);
    }

    #[test]
    fn cut4_fix_modal_close_scrim_ignores_non_primary_up_and_reset_demo_clears_flags() {
        let viewport = (1280.0, 760.0);
        let mods = Modifiers::default();
        let mut host = two_provider_host();
        let card_doc = button_surface("prov.a", "a0", "A0", None, None);
        let modal_doc = interactive_surface("prov.a", "modal", true, false);
        let sk_a = admit_surface(&mut host, 1, &card_doc);
        let mk_a = admit_surface(&mut host, 1, &modal_doc);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "A")
                .add_widget("a0", "A0", &sk_a, WidgetSpan::s2x1(), 0)
                .unwrap()
                .allow_modal(&mk_a)
                .unwrap(),
        );
        host.frame(100, viewport.0, viewport.1, 1.0).unwrap();
        host.open_modal_surface(1, &mk_a).unwrap();
        host.frame(110, viewport.0, viewport.1, 1.0).unwrap();

        let m_rect = modal_rect(viewport.0, viewport.1);
        let close_rect = modal_close_button_rect(m_rect);
        let close_center = (
            close_rect.x + close_rect.w * 0.5,
            close_rect.y + close_rect.h * 0.5,
        );
        let modal_inside = (m_rect.x + 20.0, m_rect.y + 40.0);

        // Press Primary on modal close button -> Middle/Secondary Up inside modal MUST be ignored!
        assert!(host.on_pointer_down(close_center, viewport, PointerButton::Primary, mods));
        assert!(host.modal_close_pressed);
        assert!(!host.on_pointer_up(modal_inside, viewport, PointerButton::Middle, mods, false));
        assert!(!host.on_pointer_up(modal_inside, viewport, PointerButton::Secondary, mods, false));
        assert!(host.modal_close_pressed);
        assert!(host.modal().unwrap().card.pending_events().is_empty());

        // Reset via reset_demo clears modal_close_pressed, scrim_pressed, and modal_close_hovered.
        host.modal_close_hovered = true;
        host.scrim_pressed = true;
        host.reset_demo();
        assert!(!host.modal_close_hovered);
        assert!(!host.modal_close_pressed);
        assert!(!host.scrim_pressed);
        assert_eq!(host.captured_button(), None);
    }

    #[test]
    fn cut4a_uncaptured_hover_cursor_shape_and_cursor_left_across_cards_modal_and_disconnect() {
        use thing_contract::{
            ColorRef, ColorVal, CursorIcon, FillPaint as ContractFill, InteractionStyles,
            Paint, SolidFill, StaticFillPaint, StaticSolidFill, StyleOverride,
        };

        let hover_card = |provider: &str, label: &str| -> SurfaceDocument {
            let mut common = build::common(&build::nid("hover-box"));
            common.cursor = CursorIcon::Grab;
            common.states = Some(InteractionStyles {
                hover: Some(StyleOverride {
                    background: Some(StaticFillPaint::Solid(StaticSolidFill {
                        color: ColorRef::Rgba(build::rgba_u8(200, 50, 50, 255)),
                    })),
                    border: None,
                    radii: None,
                    shadow: None,
                    opacity: None,
                    text_color: None,
                    path_fill: None,
                    path_stroke_paint: None,
                    cursor: None,
                }),
                active: None,
                focus: None,
                disabled: None,
                drag_over: None,
                dragging: None,
                selected: None,
            });
            SurfaceDocument {
                provider_id: String::from(provider),
                label: Segment::try_new(label).unwrap(),
                version: Version::try_new(1).unwrap(),
                title: label.into(),
                commands: vec![],
                root: Node::Box(BoxNode {
                    common,
                    style: thing_contract::BoxStyle {
                        margin: build::edges(build::px(0.0)),
                        size: build::size2(build::pct(100.0), build::pct(100.0)),
                        ..build::style()
                    },
                    paint: Paint {
                        background: Some(ContractFill::Solid(SolidFill {
                            color: ColorVal::Rgba(build::rgba_u8(20, 20, 20, 255)),
                        })),
                        ..build::plain_paint()
                    },
                    role: Role::Region,
                    children: vec![],
                    on_pointer: None,
                    on_wheel: None,
                    tooltip_node: None,
                }),
                shortcuts: vec![],
                styles: None,
            }
        };

        let viewport = (1280.0, 760.0);
        let mods = Modifiers::default();
        let mut host = two_provider_host();
        let doc_a = hover_card("prov.a", "a");
        let doc_b = hover_card("prov.b", "b");
        let modal_doc = interactive_surface("prov.a", "modal", true, false);
        let k_a = admit_surface(&mut host, 1, &doc_a);
        let k_b = admit_surface(&mut host, 2, &doc_b);
        let k_m = admit_surface(&mut host, 1, &modal_doc);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "A")
                .add_widget("a", "A", &k_a, WidgetSpan::s2x1(), 0)
                .unwrap()
                .allow_modal(&k_m)
                .unwrap(),
        );
        admit_manifest(
            &mut host,
            2,
            &WidgetManifest::new("prov.b", "B")
                .add_widget("b", "B", &k_b, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );

        let has_hover_fill = |host: &AnsuzHost, conn_id: u64| -> bool {
            let hover_rgb = build::rgba_u8(200, 50, 50, 255);
            host.provider(conn_id).unwrap().cards[0]
                .last_ir
                .ops
                .iter()
                .any(|op| {
                    matches!(
                        op,
                        RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if c == &hover_rgb
                    )
                })
        };

        host.frame(100, viewport.0, viewport.1, 1.0).unwrap();
        let rect_a = host.provider(1).unwrap().cards[0].last_rect.unwrap();
        let rect_b = host.provider(2).unwrap().cards[0].last_rect.unwrap();
        assert!(!has_hover_fill(&host, 1));
        assert!(!has_hover_fill(&host, 2));

        // 1. Uncaptured move over card A updates CursorShape + :hover fill.
        let pos_a = (rect_a.x + 15.0, rect_a.y + 15.0);
        let (hints_a, dirty_a) = host.on_pointer_move(pos_a, viewport, 0, mods, false);
        assert!(dirty_a);
        assert_eq!(hints_a.cursor_shape, CursorShape::Grab);
        assert_eq!(
            host.provider(1).unwrap().cards[0].pending_events(),
            &[InputEvent::PointerMove {
                at: (15.0, 15.0),
                buttons: 0,
                modifiers: mods,
            }]
        );
        host.frame(110, viewport.0, viewport.1, 1.0).unwrap();
        assert!(has_hover_fill(&host, 1));
        assert!(!has_hover_fill(&host, 2));

        // 2. Moving card A -> card B emits CursorLeft to card A and activates :hover on card B.
        let pos_b = (rect_b.x + 15.0, rect_b.y + 15.0);
        let (hints_b, dirty_b) = host.on_pointer_move(pos_b, viewport, 0, mods, false);
        assert!(dirty_b);
        assert_eq!(hints_b.cursor_shape, CursorShape::Grab);
        assert_eq!(
            host.provider(1).unwrap().cards[0].pending_events(),
            &[InputEvent::CursorLeft]
        );
        assert_eq!(
            host.provider(2).unwrap().cards[0].pending_events(),
            &[InputEvent::PointerMove {
                at: (15.0, 15.0),
                buttons: 0,
                modifiers: mods,
            }]
        );
        host.frame(120, viewport.0, viewport.1, 1.0).unwrap();
        assert!(!has_hover_fill(&host, 1));
        assert!(has_hover_fill(&host, 2));

        // 3. on_cursor_left clears card B hover and hovered_target.
        assert!(host.on_cursor_left());
        assert!(!host.on_cursor_left());
        assert_eq!(
            host.provider(2).unwrap().cards[0].pending_events(),
            &[InputEvent::CursorLeft]
        );
        host.frame(130, viewport.0, viewport.1, 1.0).unwrap();
        assert!(!has_hover_fill(&host, 2));

        // 4. Hover card A then open modal -> CursorLeft emitted to card A & hovered_target cleared.
        let _ = host.on_pointer_move(pos_a, viewport, 0, mods, false);
        host.frame(140, viewport.0, viewport.1, 1.0).unwrap();
        assert!(host.hovered_target.is_some());
        host.open_modal_surface(1, &k_m).unwrap();
        assert!(host.hovered_target.is_none());
        assert!(
            host.provider(1).unwrap().cards[0]
                .pending_events()
                .iter()
                .any(|e| matches!(e, InputEvent::CursorLeft))
        );
        host.close_modal();
        host.frame(150, viewport.0, viewport.1, 1.0).unwrap();

        // 5. Hover card A then disconnect provider 1 -> hovered_target cleared.
        let _ = host.on_pointer_move(pos_a, viewport, 0, mods, false);
        assert!(host.hovered_target.is_some());
        host.on_ws_event(1, NativeEventKind::WsDisconnected("lost".into()));
        assert!(host.hovered_target.is_none());
    }

    #[test]
    fn cut4a_focus_loss_clears_separate_hovered_card_and_mosaic_scroll_clears_hover() {
        use thing_contract::{
            ColorRef, CursorIcon, FillPaint as ContractFill, InteractionStyles, Paint, SolidFill,
            ColorVal, StaticFillPaint, StaticSolidFill, StyleOverride,
        };

        let hover_card = |provider: &str, label: &str| -> SurfaceDocument {
            let mut common = build::common(&build::nid("hover-box"));
            common.cursor = CursorIcon::Pointer;
            common.states = Some(InteractionStyles {
                hover: Some(StyleOverride {
                    background: Some(StaticFillPaint::Solid(StaticSolidFill {
                        color: ColorRef::Rgba(build::rgba_u8(200, 50, 50, 255)),
                    })),
                    border: None,
                    radii: None,
                    shadow: None,
                    opacity: None,
                    text_color: None,
                    path_fill: None,
                    path_stroke_paint: None,
                    cursor: None,
                }),
                active: None,
                focus: None,
                disabled: None,
                drag_over: None,
                dragging: None,
                selected: None,
            });
            SurfaceDocument {
                provider_id: String::from(provider),
                label: Segment::try_new(label).unwrap(),
                version: Version::try_new(1).unwrap(),
                title: label.into(),
                commands: vec![],
                root: Node::Box(BoxNode {
                    common,
                    style: thing_contract::BoxStyle {
                        margin: build::edges(build::px(0.0)),
                        size: build::size2(build::pct(100.0), build::pct(100.0)),
                        ..build::style()
                    },
                    paint: Paint {
                        background: Some(ContractFill::Solid(SolidFill {
                            color: ColorVal::Rgba(build::rgba_u8(20, 20, 20, 255)),
                        })),
                        ..build::plain_paint()
                    },
                    role: Role::Region,
                    children: vec![],
                    on_pointer: None,
                    on_wheel: None,
                    tooltip_node: None,
                }),
                shortcuts: vec![],
                styles: None,
            }
        };

        let has_hover_fill = |host: &AnsuzHost, conn_id: u64, card_idx: usize| -> bool {
            let hover_rgb = build::rgba_u8(200, 50, 50, 255);
            host.provider(conn_id).unwrap().cards[card_idx]
                .last_ir
                .ops
                .iter()
                .any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if c == &hover_rgb))
        };

        let viewport = (1280.0, 760.0);
        let mods = Modifiers::default();
        let mut host = two_provider_host();
        let doc_a = hover_card("prov.a", "a");
        let doc_b = hover_card("prov.b", "b");
        let k_a = admit_surface(&mut host, 1, &doc_a);
        let k_b = admit_surface(&mut host, 2, &doc_b);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "A")
                .add_widget("a", "A", &k_a, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );
        admit_manifest(
            &mut host,
            2,
            &WidgetManifest::new("prov.b", "B")
                .add_widget("b", "B", &k_b, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );
        host.frame(100, viewport.0, viewport.1, 1.0).unwrap();
        let rect_b = host.provider(2).unwrap().cards[0].last_rect.unwrap();

        // Card A is focused (default first tile), Card B is hovered (unclicked).
        assert_eq!(
            host.focused_tile(),
            Some(TileTarget::Card {
                conn_id: 1,
                slot_id: host.provider(1).unwrap().cards[0].slot_id,
            })
        );
        let _ = host.on_pointer_move((rect_b.x + 15.0, rect_b.y + 15.0), viewport, 0, mods, false);
        host.frame(110, viewport.0, viewport.1, 1.0).unwrap();
        assert!(has_hover_fill(&host, 2, 0));

        // 1. on_window_focus(false) clears Card B hover & emits CursorLeft to Card B.
        assert!(host.on_window_focus(false));
        assert!(host.hovered_target.is_none());
        assert_eq!(host.provider(2).unwrap().cards[0].pending_events(), &[InputEvent::CursorLeft]);
        host.frame(120, viewport.0, viewport.1, 1.0).unwrap();
        assert!(!has_hover_fill(&host, 2, 0));

        // 2. Mosaic scroll clears hovered_target & emits CursorLeft.
        host.on_window_focus(true);
        let mut big_man = WidgetManifest::new("prov.a", "A");
        for i in 0..8 {
            let lbl = format!("t{i}");
            let doc = hover_card("prov.a", &lbl);
            let sk = admit_surface(&mut host, 1, &doc);
            big_man = big_man.add_widget(&lbl, &lbl, &sk, WidgetSpan::s2x1(), i).unwrap();
        }
        admit_manifest(&mut host, 1, &big_man);
        host.frame(130, viewport.0, viewport.1, 1.0).unwrap();
        assert!(host.max_scroll_y() > 50.0);

        let rect_first = host.provider(1).unwrap().cards[0].last_rect.unwrap();
        let hover_pos = (rect_first.x + 15.0, rect_first.y + 15.0);
        let _ = host.on_pointer_move(hover_pos, viewport, 0, mods, false);
        host.frame(140, viewport.0, viewport.1, 1.0).unwrap();
        assert!(host.hovered_target.is_some());
        assert!(has_hover_fill(&host, 1, 0));

        assert!(host.on_wheel(hover_pos, viewport, |at| InputEvent::Wheel {
            at,
            delta: (0.0, 200.0),
            unit: thing_core::input::WheelUnit::Units,
            modifiers: mods,
        }));
        assert!(host.hovered_target.is_none());
        assert_eq!(host.provider(1).unwrap().cards[0].pending_events(), &[InputEvent::CursorLeft]);

        // 3. Stale hovered_target (disconnected conn with cards still retained in memory) flushes
        //    BEFORE card step in frame_with_chrome so CursorLeft isn't stranded in pending_events.
        let _ = host.on_pointer_move(hover_pos, viewport, 0, mods, false);
        host.frame(150, viewport.0, viewport.1, 1.0).unwrap();
        assert!(host.hovered_target.is_some());
        host.provider_mut(1).unwrap().conn_state = crate::host::ConnState::Reconnecting {
            since: Instant::now(),
            last_error: "dropped".into(),
        };
        host.frame(160, viewport.0, viewport.1, 1.0).unwrap();
        assert!(host.hovered_target.is_none());
        assert!(host.provider(1).unwrap().cards[0].pending_events().is_empty());
        assert!(!has_hover_fill(&host, 1, 0));
    }

    #[test]
    fn outbound_full_skips_issued_invocations_insert() {
        let mut host = two_provider_host();
        let (tx, _rx) = mpsc::sync_channel(1);
        // Pre-fill channel to capacity=1 so next try_send returns Err(Full).
        tx.try_send(vec![0x10]).unwrap();
        host.provider_mut(1).unwrap().set_outbound_sender(Some(tx));
        host.on_ws_event(1, NativeEventKind::WsConnected);

        let doc = button_surface("prov.a", "alpha", "Alpha", None, None);
        let sk = admit_surface(&mut host, 1, &doc);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "A")
                .add_widget("a", "Alpha", &sk, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );
        host.frame(100, 1280.0, 760.0, 1.0).unwrap();
        let rect = host.last_layout[0].rect;
        let mods = Modifiers::default();
        assert!(host.on_pointer_down((rect.x + 10.0, rect.y + 10.0), (1280.0, 760.0), PointerButton::Primary, mods));
        assert!(host.on_pointer_up((rect.x + 10.0, rect.y + 10.0), (1280.0, 760.0), PointerButton::Primary, mods, false));
        let out = host.frame(110, 1280.0, 760.0, 1.0).unwrap();
        assert!(
            out.outbound_frames.is_empty(),
            "dropped Full outbound frame must not push to outbound_frames"
        );
        assert!(
            host.provider(1).unwrap().issued_invocations.is_empty(),
            "dropped Full outbound frame must not leave dangling entry in issued_invocations"
        );
    }

    #[test]
    fn disconnected_or_full_outbound_immediately_fails_and_unlocks_disabled() {
        use thing_contract::{
            ColorRef, InteractionStyles, Outcome, StaticFillPaint, StaticSolidFill, StyleOverride,
        };

        let disabled_rgb = build::rgba_u8(99, 99, 99, 255);
        let with_disabled_style = |mut doc: SurfaceDocument| -> SurfaceDocument {
            if let Node::Box(root) = &mut doc.root {
                if let Node::Button(btn) = &mut root.children[0] {
                    btn.common.states = Some(InteractionStyles {
                        hover: None,
                        active: None,
                        focus: None,
                        disabled: Some(StyleOverride {
                            background: Some(StaticFillPaint::Solid(StaticSolidFill {
                                color: ColorRef::Rgba(disabled_rgb),
                            })),
                            border: None,
                            radii: None,
                            shadow: None,
                            opacity: None,
                            text_color: None,
                            path_fill: None,
                            path_stroke_paint: None,
                            cursor: None,
                        }),
                        drag_over: None,
                        dragging: None,
                        selected: None,
                    });
                }
            }
            doc
        };
        let disabled_btn_doc = with_disabled_style(button_surface("prov.a", "alpha", "Alpha", None, None));
        let disabled_modal_doc = with_disabled_style(button_surface("prov.a", "modal", "Modal", None, None));
        let has_disabled_fill = |ir: &RenderIr| -> bool {
            ir.ops.iter().any(|op| {
                matches!(
                    op,
                    RenderOp::FillRect {
                        fill: FillPaint::Solid(c),
                        ..
                    } if *c == disabled_rgb
                )
            })
        };

        // 1. Disconnected with outbound_tx: Some(...) emits local CommandResult::failed("disconnected")
        //    and unlocks :disabled on the very next frame (without waiting 15s).
        let mut host = two_provider_host();
        let (tx, rx) = mpsc::sync_channel(4);
        host.provider_mut(1).unwrap().set_outbound_sender(Some(tx));
        let sk = admit_surface(&mut host, 1, &disabled_btn_doc);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "A")
                .add_widget("a", "Alpha", &sk, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );
        host.frame(100, 1280.0, 760.0, 1.0).unwrap();
        let rect = host.last_layout[0].rect;
        let mods = Modifiers::default();

        // Queue button click directly into card pending events, then disconnect before frame().
        host.provider_mut(1).unwrap().cards[0].push_event(InputEvent::PointerDown {
            at: (10.0, 10.0),
            button: PointerButton::Primary,
            modifiers: mods,
        });
        host.provider_mut(1).unwrap().cards[0].push_event(InputEvent::PointerUp {
            at: (10.0, 10.0),
            button: PointerButton::Primary,
            modifiers: mods,
        });
        host.provider_mut(1).unwrap().conn_state = ConnState::Reconnecting {
            since: Instant::now(),
            last_error: "drop".into(),
        };
        let f_disc = host.frame(110, 1280.0, 760.0, 1.0).unwrap();
        assert!(f_disc.outbound_frames.is_empty());
        assert!(rx.try_recv().is_err());
        assert!(host.provider(1).unwrap().issued_invocations.is_empty());
        assert!(has_disabled_fill(&f_disc.ir), "card enters :disabled on issuing frame");
        assert_eq!(
            f_disc.next_wake,
            Some(Timestamp(110)),
            "local disconnected failure must schedule immediate wakeup instead of 15s timeout"
        );

        // Verify local CommandResult::failed("disconnected") is in conn.store.
        let results = host.provider(1).unwrap().store.list(&thing_core::port::Prefix {
            provider: "prov.a".into(),
            schema: CommandResult::SCHEMA_NAME.into(),
            key_prefix: "thing:result:".into(),
        });
        assert_eq!(results.len(), 1);
        match &results[0] {
            Lookup::Present(entry) => match &entry.record {
                Record::Result(res) => match res.outcome() {
                    Outcome::Failed(msg) => assert_eq!(msg.reason.as_str(), "disconnected"),
                    other => panic!("expected Outcome::Failed, got {other:?}"),
                },
                other => panic!("unexpected record {other:?}"),
            },
            other => panic!("unexpected lookup {other:?}"),
        }

        // Next frame (even 16 ms later, far below 15_000 ms timeout) unlocks :disabled!
        let f_unlocked = host.frame(126, 1280.0, 760.0, 1.0).unwrap();
        assert!(!has_disabled_fill(&f_unlocked.ir), ":disabled must unlock on the very next frame");

        // 2. Full outbound_tx emits CommandResult::failed("outbound queue full") and unlocks :disabled,
        //    so draining the channel and clicking again immediately dispatches a new command.
        let (tx_full, rx_full) = mpsc::sync_channel(1);
        tx_full.try_send(vec![0x10]).unwrap();
        host.provider_mut(1).unwrap().set_outbound_sender(Some(tx_full));
        host.provider_mut(1).unwrap().conn_state = ConnState::Connected;
        host.frame(130, 1280.0, 760.0, 1.0).unwrap();

        assert!(host.on_pointer_down((rect.x + 10.0, rect.y + 10.0), (1280.0, 760.0), PointerButton::Primary, mods));
        assert!(host.on_pointer_up((rect.x + 10.0, rect.y + 10.0), (1280.0, 760.0), PointerButton::Primary, mods, false));
        let f_full = host.frame(140, 1280.0, 760.0, 1.0).unwrap();
        assert!(f_full.outbound_frames.is_empty());
        assert!(host.provider(1).unwrap().issued_invocations.is_empty());
        assert!(has_disabled_fill(&f_full.ir));
        assert_eq!(
            f_full.next_wake,
            Some(Timestamp(140)),
            "local full-queue failure must schedule immediate wakeup instead of 15s timeout"
        );

        let f_full_unlocked = host.frame(156, 1280.0, 760.0, 1.0).unwrap();
        assert!(!has_disabled_fill(&f_full_unlocked.ir), "full-queue failure must unlock :disabled on next frame");

        // Drain full queue and click again at t=170 -> immediately succeeds!
        let _ = rx_full.try_recv().unwrap();
        assert!(host.on_pointer_down((rect.x + 10.0, rect.y + 10.0), (1280.0, 760.0), PointerButton::Primary, mods));
        assert!(host.on_pointer_up((rect.x + 10.0, rect.y + 10.0), (1280.0, 760.0), PointerButton::Primary, mods, false));
        let f_retry = host.frame(170, 1280.0, 760.0, 1.0).unwrap();
        assert_eq!(f_retry.outbound_frames.len(), 1);
        assert!(rx_full.try_recv().is_ok());

        // 3. Modal loop: disconnected modal also admits CommandResult::failed("disconnected") immediately.
        let modal_key = admit_surface(&mut host, 1, &disabled_modal_doc);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "A")
                .add_widget("a", "Alpha", &sk, WidgetSpan::s2x1(), 0)
                .unwrap()
                .allow_modal(&modal_key)
                .unwrap(),
        );
        host.open_modal_surface(1, &modal_key).unwrap();
        host.frame(180, 1280.0, 760.0, 1.0).unwrap();
        host.modal
            .as_mut()
            .unwrap()
            .card
            .push_event(InputEvent::PointerDown {
                at: (10.0, 10.0),
                button: PointerButton::Primary,
                modifiers: mods,
            });
        host.modal
            .as_mut()
            .unwrap()
            .card
            .push_event(InputEvent::PointerUp {
                at: (10.0, 10.0),
                button: PointerButton::Primary,
                modifiers: mods,
            });
        host.provider_mut(1).unwrap().conn_state = ConnState::Offline;
        let issued_before_modal = host.provider(1).unwrap().issued_invocations.len();
        let f_modal_disc = host.frame(190, 1280.0, 760.0, 1.0).unwrap();
        assert!(f_modal_disc.outbound_frames.is_empty());
        assert_eq!(host.provider(1).unwrap().issued_invocations.len(), issued_before_modal);
        assert_eq!(
            f_modal_disc.next_wake,
            Some(Timestamp(190)),
            "modal disconnected failure must schedule immediate wakeup instead of 15s timeout"
        );
        assert!(
            has_disabled_fill(&host.modal.as_ref().unwrap().card.last_ir),
            "modal enters :disabled on issuing frame"
        );
        let _f_modal_unlocked = host.frame(206, 1280.0, 760.0, 1.0).unwrap();
        assert!(
            !has_disabled_fill(&host.modal.as_ref().unwrap().card.last_ir),
            "modal :disabled must unlock on next frame"
        );

        // 4. Dropped-receiver TrySendError::Disconnected emits "disconnected" (not "outbound queue full").
        let mut host_closed = two_provider_host();
        let (tx_closed, rx_closed) = mpsc::sync_channel(4);
        drop(rx_closed);
        host_closed.provider_mut(1).unwrap().set_outbound_sender(Some(tx_closed));
        let sk_closed = admit_surface(&mut host_closed, 1, &disabled_btn_doc);
        admit_manifest(
            &mut host_closed,
            1,
            &WidgetManifest::new("prov.a", "A")
                .add_widget("a", "Alpha", &sk_closed, WidgetSpan::s2x1(), 0)
                .unwrap(),
        );
        host_closed.frame(210, 1280.0, 760.0, 1.0).unwrap();
        let rect_closed = host_closed.last_layout[0].rect;
        assert!(host_closed.on_pointer_down((rect_closed.x + 10.0, rect_closed.y + 10.0), (1280.0, 760.0), PointerButton::Primary, mods));
        assert!(host_closed.on_pointer_up((rect_closed.x + 10.0, rect_closed.y + 10.0), (1280.0, 760.0), PointerButton::Primary, mods, false));
        let f_closed = host_closed.frame(220, 1280.0, 760.0, 1.0).unwrap();
        assert!(f_closed.outbound_frames.is_empty());
        assert_eq!(f_closed.next_wake, Some(Timestamp(220)));
        assert!(host_closed.provider(1).unwrap().issued_invocations.is_empty());
        let after_closed = host_closed.provider(1).unwrap().store.list(&thing_core::port::Prefix {
            provider: "prov.a".into(),
            schema: CommandResult::SCHEMA_NAME.into(),
            key_prefix: "thing:result:".into(),
        });
        assert_eq!(after_closed.len(), 1);
        assert!(after_closed.iter().any(|l| matches!(
            l,
            Lookup::Present(e) if matches!(&e.record, Record::Result(r) if !r.invocation_id().is_empty() && matches!(r.outcome(), Outcome::Failed(f) if f.reason == "disconnected"))
        )));
    }

    #[test]
    fn admit_local_failed_result_preserves_pending_store_changes_for_sibling_card() {
        let mut host = two_provider_host();
        let (tx_closed, rx_closed) = mpsc::sync_channel(4);
        drop(rx_closed);
        host.provider_mut(1).unwrap().set_outbound_sender(Some(tx_closed));

        host.provider_mut(1)
            .unwrap()
            .store
            .register_schema(
                "sibling.state.v1".into(),
                vec![SchemaCatalogMember {
                    slot: 0,
                    member_name: "status".into(),
                    type_name: "System.String".into(),
                    is_reference: false,
                    is_many: false,
                    target_schema_name: None,
                    is_name: false,
                    index_alias: None,
                }],
            )
            .unwrap();
        host.provider_mut(1)
            .unwrap()
            .store
            .admit_registered_state(
                Address {
                    provider: "prov.a".into(),
                    schema: "sibling.state.v1".into(),
                    key: "s1".into(),
                },
                rmp_serde::to_vec(&vec!["initial"]).unwrap(),
            );

        let btn_doc = button_surface("prov.a", "btn", "Btn", None, None);
        let state_doc = button_surface(
            "prov.a",
            "sib",
            "Sib",
            Some(("sibling.state.v1", "s1", "status", None)),
            None,
        );
        let sk_btn = admit_surface(&mut host, 1, &btn_doc);
        let sk_sib = admit_surface(&mut host, 1, &state_doc);
        admit_manifest(
            &mut host,
            1,
            &WidgetManifest::new("prov.a", "A")
                .add_widget("a_sib", "Sib", &sk_sib, WidgetSpan::s2x1(), 0)
                .unwrap()
                .add_widget("b_btn", "Btn", &sk_btn, WidgetSpan::s2x1(), 1)
                .unwrap(),
        );
        host.frame(100, 1280.0, 760.0, 1.0).unwrap();

        // Click card 1 (button, runs after sibling card 0) AND queue an un-fanned state change
        // in conn.store BEFORE frame().
        let btn_rect = host.provider(1).unwrap().cards[1].last_rect.unwrap();
        let mods = Modifiers::default();
        assert!(host.on_pointer_down((btn_rect.x + 10.0, btn_rect.y + 10.0), (1280.0, 760.0), PointerButton::Primary, mods));
        assert!(host.on_pointer_up((btn_rect.x + 10.0, btn_rect.y + 10.0), (1280.0, 760.0), PointerButton::Primary, mods, false));
        let sib_addr = Address {
            provider: "prov.a".into(),
            schema: "sibling.state.v1".into(),
            key: "s1".into(),
        };
        host.provider_mut(1)
            .unwrap()
            .store
            .admit_registered_state(sib_addr.clone(), rmp_serde::to_vec(&vec!["pending-update"]).unwrap());

        host.frame(110, 1280.0, 760.0, 1.0).unwrap();
        assert_eq!(
            host.provider(1).unwrap().cards[0].port_state.queue.len(),
            1,
            "pending state change in conn.store must not be discarded by admit_local_failed_result"
        );
    }
}
