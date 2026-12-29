//! Pure-Rust native host wrapping `thing-core`, `thing-state`, and `thing_contract::wire::ws`.
//!
//! Mirrors `thing-web`'s `WebHost`: all layout, shaping, editing, hit-testing, and WS frame
//! admission live here with zero windowing or GPU handles, so headless tests and mutation testing
//! exercise the full admission and frame pipeline directly.

use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use skrifa::FontRef;
use skrifa::raw::TableProvider;
use thing_contract::wire::{self, ws};
use thing_contract::{ProviderId, RecordKey, SchemaId, provider_of_surface_key};
use thing_core::command::{Confirming, HostEffect, Resume};
use thing_core::diagnostic::Diagnostic;
use thing_core::input::{HostHints, ImeRequest, InputEvent, PointerButton};
use thing_core::layout::{Constraint, FontId, Leaf, Measure, Metrics, TextLayout, TextRequest};
use thing_core::port::{Address, IdSource, Lookup, Record, StatePort};
use thing_core::render::RenderCommand;
use thing_core::text::PixelMeasure;
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_state::RecordStore;

#[derive(Clone)]
struct SharedPixels(Arc<Mutex<PixelMeasure>>);

impl Measure for SharedPixels {
    fn set_theme(&mut self, theme: &Theme) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).set_theme(theme);
    }

    fn measure(&mut self, leaf: &Leaf, constraint: Constraint) -> (f32, f32) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).measure(leaf, constraint)
    }

    fn text(&mut self, request: &TextRequest, width: f32) -> TextLayout {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).text(request, width)
    }
}

#[derive(Default)]
struct SeqIds(u128);

impl IdSource for SeqIds {
    fn fill(&mut self, bytes: &mut [u8; 16]) {
        self.0 = self.0.wrapping_add(1);
        *bytes = self.0.to_be_bytes();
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
    pub commands: Vec<RenderCommand>,
    pub diagnostics: Vec<Diagnostic>,
    pub next_wake: Option<Timestamp>,
    pub outbound_frames: Vec<Vec<u8>>,
    pub effects: Vec<HostEffect>,
    pub ime: Option<ImeRequest>,
    pub clipboard: Option<String>,
    pub hints: HostHints,
    pub confirming: Option<NativeConfirming>,
}

fn verify_contract_record(provider_id: &str, record_key: &str, record: &Record) -> Result<(), String> {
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

fn validate_font_bytes(bytes: &[u8]) -> Result<(), String> {
    let font = FontRef::from_index(bytes, 0)
        .map_err(|e| format!("invalid font bytes: {e}"))?;
    let upem = font
        .head()
        .map_err(|e| format!("font missing head table: {e}"))?
        .units_per_em();
    if upem == 0 {
        return Err("font has zero units_per_em".into());
    }
    Ok(())
}

pub struct NativeHost {
    client: String,
    timeout_ms: u32,
    core: Core,
    pixels: SharedPixels,
    theme: Theme,
    store: RecordStore,
    ids: SeqIds,
    pending: Vec<InputEvent>,
    window_focused: bool,
    drawn_once: bool,
    needs_focus_sync: bool,
    issued_invocations: HashMap<String, String>,
    outbound_tx: Option<mpsc::Sender<Vec<u8>>>,
}

impl NativeHost {
    pub fn new(client: impl Into<String>, timeout_ms: u32) -> Self {
        let client = client.into();
        let pixels = SharedPixels(Arc::new(Mutex::new(PixelMeasure::new())));
        let theme = Theme::std();
        let mut config = Config::new(Metrics::Pixels, client.clone());
        if timeout_ms > 0 {
            config.invocation_timeout_ms = timeout_ms;
        }
        let core = Core::new(config, Box::new(pixels.clone()));
        Self {
            client,
            timeout_ms,
            core,
            pixels,
            theme,
            store: RecordStore::new(),
            ids: SeqIds::default(),
            pending: Vec::new(),
            window_focused: true,
            drawn_once: false,
            needs_focus_sync: false,
            issued_invocations: HashMap::new(),
            outbound_tx: None,
        }
    }

    pub fn window_focused(&self) -> bool {
        self.window_focused
    }

    /// Whether a primary pointer press is currently active in `Core` or queued in `pending`.
    pub fn has_active_press(&self) -> bool {
        let mut pressed = self.core.has_active_press();
        for event in &self.pending {
            match event {
                InputEvent::PointerDown {
                    button: PointerButton::Primary,
                    ..
                } => pressed = true,
                InputEvent::PointerUp {
                    button: PointerButton::Primary,
                    ..
                }
                | InputEvent::PointerCancel
                | InputEvent::Focus(false) => pressed = false,
                _ => {}
            }
        }
        pressed
    }

    pub fn set_outbound_sender(&mut self, tx: Option<mpsc::Sender<Vec<u8>>>) {
        self.outbound_tx = tx;
    }

    pub fn register_font(
        &mut self,
        bytes: Vec<u8>,
        wght: f32,
        wdth: f32,
        slnt: f32,
    ) -> Result<FontId, String> {
        validate_font_bytes(&bytes)?;
        let mut guard = self.pixels.0.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .register_font(bytes, wght, wdth, slnt)
            .map_err(|e| e.to_string())
    }

    /// Borrow registered font bytes and `(wght, wdth, slnt)` axes on cache miss without storing
    /// a duplicate `Vec<u8>` outside `PixelMeasure`.
    pub fn with_font_data<R>(
        &self,
        id: FontId,
        f: impl FnOnce(&[u8], f32, f32, f32) -> R,
    ) -> Option<R> {
        let guard = self.pixels.0.lock().unwrap_or_else(|e| e.into_inner());
        let (bytes, wght, wdth, slnt) = guard.font_data(id)?;
        Some(f(bytes, wght, wdth, slnt))
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme.clone();
        self.core.set_theme(theme);
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    pub fn measure_text(&self, request: &TextRequest, width: f32) -> TextLayout {
        let mut guard = self.pixels.0.lock().unwrap_or_else(|e| e.into_inner());
        guard.text(request, width)
    }

    /// Decode and admit one binary WebSocket frame (`0x01..=0x05`) via `thing_contract::wire::ws`.
    pub fn apply_ws_frame(&mut self, bytes: &[u8]) -> Result<bool, String> {
        let frame = ws::decode(bytes).map_err(|e| e.to_string())?;
        match frame {
            ws::Frame::SchemaCatalog { schema_name, members } => self
                .store
                .register_schema(SchemaId::new(schema_name), members)
                .map_err(|e| e.to_string()),
            ws::Frame::AdmitContract {
                provider_id,
                schema_name,
                record_key,
                stored_at,
                payload,
            } => {
                let address = Address {
                    provider: ProviderId::new(&provider_id),
                    schema: SchemaId::new(&schema_name),
                    key: RecordKey::new(&record_key),
                };
                let issued_invocations = &self.issued_invocations;
                self.store.admit_contract(address.clone(), payload, &stored_at, |record| {
                    verify_contract_record(&provider_id, &record_key, record)?;
                    if let Record::Result(doc) = record {
                        let expected = issued_invocations.get(doc.invocation_id()).ok_or_else(|| {
                            format!(
                                "result for unknown or unissued invocation {:?}",
                                doc.invocation_id()
                            )
                        })?;
                        if expected != &provider_id {
                            return Err(format!(
                                "result provider {:?} does not match invocation provider {:?}",
                                provider_id, expected
                            ));
                        }
                    }
                    Ok(())
                });
                Ok(matches!(self.store.read(&address), Lookup::Present(_)))
            }
            ws::Frame::AdmitState {
                provider_id,
                schema_name,
                record_key,
                payload,
            } => {
                let address = Address {
                    provider: ProviderId::new(provider_id),
                    schema: SchemaId::new(schema_name),
                    key: RecordKey::new(record_key),
                };
                self.store.admit_registered_state(address, payload);
                Ok(true)
            }
            ws::Frame::RemoveRecord {
                provider_id,
                schema_name,
                record_key,
            } => {
                let address = Address {
                    provider: ProviderId::new(provider_id),
                    schema: SchemaId::new(schema_name),
                    key: RecordKey::new(record_key),
                };
                self.store.remove(&address);
                Ok(true)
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
                self.core
                    .show(ProviderId::new(provider_id), RecordKey::new(surface_key));
                Ok(true)
            }
            ws::Frame::CommandInvocation { .. } => {
                Err("inbound CommandInvocation (0x10) frame is invalid on client".into())
            }
        }
    }

    /// Rebuild `Core` and `RecordStore` from scratch on WS reconnect while preserving registered
    /// fonts (`SharedPixels`) and `Theme` so `Ledger` and `RecordStore` never desync.
    pub fn reset_store(&mut self) {
        let mut config = Config::new(Metrics::Pixels, self.client.clone());
        if self.timeout_ms > 0 {
            config.invocation_timeout_ms = self.timeout_ms;
        }
        let mut core = Core::new(config, Box::new(self.pixels.clone()));
        core.set_theme(self.theme.clone());
        self.core = core;
        self.store = RecordStore::new();
        self.issued_invocations.clear();
        self.pending.clear();
        self.drawn_once = false;
        self.needs_focus_sync = !self.window_focused;
    }

    pub fn show_surface_key(&mut self, key: &str) -> Result<(), String> {
        let Some(provider) = provider_of_surface_key(key) else {
            return Err(format!("invalid surface key {key:?}"));
        };
        self.core.show(ProviderId::new(provider), RecordKey::new(key));
        Ok(())
    }

    pub fn clear_surface(&mut self) {
        self.core.clear_surface();
        self.drawn_once = false;
        self.needs_focus_sync = !self.window_focused;
    }

    pub fn push_event(&mut self, event: InputEvent) {
        if let InputEvent::Focus(focused) = event {
            self.window_focused = focused;
            self.needs_focus_sync = !self.drawn_once;
        }
        if matches!(event, InputEvent::PointerMove { .. }) {
            if let Some(last @ InputEvent::PointerMove { .. }) = self.pending.last_mut() {
                *last = event;
                return;
            }
        }
        self.pending.push(event);
    }

    #[cfg(test)]
    pub(crate) fn pending_events(&self) -> &[InputEvent] {
        &self.pending
    }

    pub fn push_events(&mut self, events: impl IntoIterator<Item = InputEvent>) {
        for event in events {
            self.push_event(event);
        }
    }

    pub fn confirm(&mut self, accept: bool, now_ms: i64) {
        self.core.confirm(
            accept,
            Timestamp(now_ms),
            Ports {
                state: &mut self.store,
                ids: &mut self.ids,
            },
        );
    }

    pub fn confirming(&self) -> Option<NativeConfirming> {
        self.core.confirming().map(NativeConfirming::from)
    }

    pub fn resume(&mut self, resume: &Resume, now_ms: i64) {
        self.core.resume(
            resume,
            Timestamp(now_ms),
            Ports {
                state: &mut self.store,
                ids: &mut self.ids,
            },
        );
    }

    pub fn host_hints(&self, pointer_at: Option<(f32, f32)>) -> HostHints {
        self.core.host_hints(pointer_at)
    }

    pub fn frame(
        &mut self,
        now_ms: i64,
        viewport_w: f32,
        viewport_h: f32,
        scale: f32,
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
        let had_drawn = self.drawn_once;
        let mut events = std::mem::take(&mut self.pending);
        if self.needs_focus_sync {
            events.insert(0, InputEvent::Focus(self.window_focused));
        }
        let output = self.core.frame(
            FrameInput {
                now: Timestamp(now_ms),
                viewport: (viewport_w, viewport_h),
                scale,
                events,
            },
            Ports {
                state: &mut self.store,
                ids: &mut self.ids,
            },
        );
        if had_drawn {
            self.needs_focus_sync = false;
        }
        if !output.commands.is_empty() {
            self.drawn_once = true;
        }
        let hints = self.core.host_hints(None);
        let confirming = self.confirming();

        let mut outbound_frames = Vec::with_capacity(output.outbound.len());
        for inv in &output.outbound {
            let provider = provider_of_surface_key(&inv.surface_key).ok_or_else(|| {
                format!("outbound invocation surface key {:?} has no provider", inv.surface_key)
            })?;
            if self.issued_invocations.len() >= 4096 {
                self.issued_invocations.clear();
            }
            self.issued_invocations
                .insert(inv.invocation_id.clone(), provider.to_string());
            let (_, payload) = wire::encode_invocation(inv)
                .map_err(|e| format!("outbound invocation encode failed: {e}"))?;
            let ws_bytes = ws::encode(&ws::Frame::CommandInvocation {
                provider_id: provider.to_string(),
                payload,
            })
            .map_err(|e| format!("outbound ws encode failed: {e}"))?;
            if let Some(tx) = &self.outbound_tx {
                if let Err(err) = tx.send(ws_bytes.clone()) {
                    log::warn!("dropping outbound 0x10 frame while WS channel closed: {err}");
                }
            }
            outbound_frames.push(ws_bytes);
        }

        Ok(NativeFrame {
            commands: output.commands,
            diagnostics: output.diagnostics,
            next_wake: output.next_wake,
            outbound_frames,
            effects: output.effects,
            ime: output.ime,
            clipboard: output.clipboard,
            hints,
            confirming,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cultcache_rs::{DatabaseEntry, SchemaCatalogMember};
    use thing_contract::{
        BoxNode, ButtonNode, CommandDecl, CommandId, CommandInvocation, Node, NodeCommon, NodeId,
        Paint, Role, Segment, SurfaceDocument, Version,
    };
    use thing_core::input::Modifiers;
    use thing_testkit::{build, store};

    fn ubuntu_sans() -> Vec<u8> {
        include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf").to_vec()
    }

    fn simple_surface(provider: &str, label: &str, confirm: Option<&str>) -> SurfaceDocument {
        let style = build::style();
        let btn = Node::Button(ButtonNode {
            common: NodeCommon {
                id: NodeId::new("go"),
                visible: build::lit_bool(true),
                a11y_label: None,
            },
            content: vec![build::text("go-label", "Go")],
            on_activate: build::command("run"),
            enabled: build::lit_bool(true),
        });
        SurfaceDocument {
            provider_id: ProviderId::new(provider),
            label: Segment::new(label).unwrap(),
            version: Version::new(1).unwrap(),
            title: "Home".into(),
            commands: vec![CommandDecl {
                id: CommandId::new("run"),
                payload_schema: SchemaId::new("gamecult.thing.empty.v1"),
                captures: vec![],
                confirm: confirm.map(str::to_owned),
            }],
            root: Node::Box(BoxNode {
                common: NodeCommon {
                    id: NodeId::new("root"),
                    visible: build::lit_bool(true),
                    a11y_label: None,
                },
                style,
                paint: Paint {
                    background: None,
                    border: None,
                    radius: 0.0,
                },
                role: Role::Region,
                children: vec![btn],
            }),
        }
    }

    #[test]
    fn native_host_ws_roundtrip_and_security() {
        let mut host = NativeHost::new("renderer.native", 15_000);
        let (tx, rx) = mpsc::channel();
        host.set_outbound_sender(Some(tx));
        let fid = host
            .register_font(ubuntu_sans(), 400.0, 100.0, 0.0)
            .unwrap();
        assert_eq!(host.with_font_data(fid, |b, w, wd, s| (b.len() > 0, w, wd, s)), Some((true, 400.0, 100.0, 0.0)));
        assert!(host.register_font(vec![1, 2, 3], 400.0, 100.0, 0.0).is_err());

        let doc = simple_surface("ygg.dash", "home", None);
        let (key, payload) = wire::encode_surface(&doc).unwrap();

        // Spoofed provider_id claiming ygg.dash's surface under evil.provider must be refused.
        let spoofed_provider = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "evil.provider".into(),
            schema_name: "gamecult.thing.surface.v1".into(),
            record_key: key.clone(),
            stored_at: store::PINNED_CLOCK.into(),
            payload: payload.clone(),
        })
        .unwrap();
        assert!(!host.apply_ws_frame(&spoofed_provider).unwrap());
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::MountSurface {
                provider_id: "evil.provider".into(),
                surface_key: "thing:surface:evil.provider.home".into(),
            })
            .unwrap(),
        )
        .unwrap();
        let f_spoof = host.frame(1_767_225_600_000, 400.0, 200.0, 1.0).unwrap();
        assert!(f_spoof.commands.is_empty());

        // Spoofed record_key under real provider must also be refused.
        let spoofed_key = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "ygg.dash".into(),
            schema_name: "gamecult.thing.surface.v1".into(),
            record_key: "thing:surface:ygg.dash.other".into(),
            stored_at: store::PINNED_CLOCK.into(),
            payload: payload.clone(),
        })
        .unwrap();
        assert!(!host.apply_ws_frame(&spoofed_key).unwrap());
        host.show_surface_key("thing:surface:ygg.dash.other").unwrap();
        let f_bad_key = host.frame(1_767_225_600_005, 400.0, 200.0, 1.0).unwrap();
        assert!(f_bad_key.commands.is_empty());

        // Valid admit + mount + click -> outbound 0x10 CommandInvocation frame.
        let valid_admit = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "ygg.dash".into(),
            schema_name: "gamecult.thing.surface.v1".into(),
            record_key: key.clone(),
            stored_at: store::PINNED_CLOCK.into(),
            payload,
        })
        .unwrap();
        assert!(host.apply_ws_frame(&valid_admit).unwrap());
        assert!(
            host.apply_ws_frame(
                &ws::encode(&ws::Frame::MountSurface {
                    provider_id: "ygg.dash".into(),
                    surface_key: key.clone(),
                })
                .unwrap()
            )
            .unwrap()
        );

        let f1 = host.frame(1_767_225_600_010, 400.0, 200.0, 2.0).unwrap();
        assert!(!f1.commands.is_empty());
        assert!(f1.outbound_frames.is_empty());

        host.push_event(InputEvent::PointerDown {
            at: (10.0, 10.0),
            button: PointerButton::Primary,
            modifiers: Modifiers::default(),
        });
        host.push_event(InputEvent::PointerUp {
            at: (10.0, 10.0),
            button: PointerButton::Primary,
            modifiers: Modifiers::default(),
        });
        let f2 = host.frame(1_767_225_600_020, 400.0, 200.0, 2.0).unwrap();
        assert_eq!(f2.outbound_frames.len(), 1);
        let rx_bytes = rx.try_recv().unwrap();
        assert_eq!(rx_bytes, f2.outbound_frames[0]);
        match ws::decode(&f2.outbound_frames[0]).unwrap() {
            ws::Frame::CommandInvocation {
                provider_id,
                payload,
            } => {
                assert_eq!(provider_id, "ygg.dash");
                let inv: CommandInvocation = wire::decode_invocation(&payload).unwrap();
                assert_eq!(inv.surface_key, key);
                assert_eq!(inv.command, CommandId::new("run"));
            }
            other => panic!("unexpected frame {other:?}"),
        }

        // Inbound 0x10 frame is refused on client.
        assert!(host.apply_ws_frame(&f2.outbound_frames[0]).is_err());

        // reset_store clears surfaces/store while keeping fonts and theme.
        let mut custom = Theme::std();
        custom.scrollbar = 11.0;
        host.set_theme(custom);
        host.reset_store();
        assert_eq!(host.theme().scrollbar, 11.0);
        assert!(host.with_font_data(fid, |b, _, _, _| b.len()).is_some());
        let f3 = host.frame(1_767_225_600_030, 400.0, 200.0, 2.0).unwrap();
        assert!(f3.commands.is_empty());
    }

    #[test]
    fn confirm_flow_and_schema_state_frames() {
        let mut host = NativeHost::new("renderer.native", 15_000);
        host.register_font(ubuntu_sans(), 400.0, 100.0, 0.0).unwrap();

        let cat = ws::encode(&ws::Frame::SchemaCatalog {
            schema_name: "ygg.metrics.v1".into(),
            members: vec![SchemaCatalogMember {
                slot: 0,
                member_name: "count".into(),
                type_name: "System.Int64".into(),
                is_reference: false,
                is_many: false,
                target_schema_name: None,
                is_name: false,
                index_alias: None,
            }],
        })
        .unwrap();
        assert!(!host.apply_ws_frame(&cat).unwrap());
        let state = ws::encode(&ws::Frame::AdmitState {
            provider_id: "ygg.dash".into(),
            schema_name: "ygg.metrics.v1".into(),
            record_key: "metrics:live".into(),
            payload: rmp_serde::to_vec(&vec![7i64]).unwrap(),
        })
        .unwrap();
        assert!(host.apply_ws_frame(&state).unwrap());

        let doc = simple_surface("ygg.dash", "confirm", Some("Deploy to Yggdrasil?"));
        let (key, payload) = wire::encode_surface(&doc).unwrap();
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::AdmitContract {
                provider_id: "ygg.dash".into(),
                schema_name: "gamecult.thing.surface.v1".into(),
                record_key: key.clone(),
                stored_at: store::PINNED_CLOCK.into(),
                payload,
            })
            .unwrap(),
        )
        .unwrap();
        host.show_surface_key(&key).unwrap();
        host.frame(100, 400.0, 200.0, 1.0).unwrap();

        host.push_events([
            InputEvent::PointerDown {
                at: (10.0, 10.0),
                button: PointerButton::Primary,
                modifiers: Modifiers::default(),
            },
            InputEvent::PointerUp {
                at: (10.0, 10.0),
                button: PointerButton::Primary,
                modifiers: Modifiers::default(),
            },
        ]);
        let f_confirm = host.frame(120, 400.0, 200.0, 1.0).unwrap();
        assert_eq!(
            f_confirm.confirming.as_ref().map(|c| c.text.as_str()),
            Some("Deploy to Yggdrasil?")
        );
        assert!(f_confirm.outbound_frames.is_empty());

        host.confirm(true, 130);
        let f_sent = host.frame(140, 400.0, 200.0, 1.0).unwrap();
        assert!(f_sent.confirming.is_none());
        assert_eq!(f_sent.outbound_frames.len(), 1);

        assert!(host.frame(150, 0.0, 200.0, 1.0).is_err());
        assert!(host.frame(150, 400.0, 0.0, 1.0).is_err());
        assert!(host.frame(150, 400.0, 200.0, 0.0).is_err());
        assert!(host.frame(150, f32::NAN, 200.0, 1.0).is_err());
    }

    #[test]
    fn verifies_all_contract_kinds_hints_measure_clear_and_resume() {
        use thing_contract::{
            AssetCatalog, CommandResult, CompositionDocument, ParamDecl, ParamKind, Segment,
            wire::encode_asset_catalog, wire::encode_composition, wire::encode_result,
        };
        use thing_core::input::CursorShape;

        let mut host = NativeHost::new("renderer.native", 0);
        host.register_font(ubuntu_sans(), 400.0, 100.0, 0.0).unwrap();

        let mut custom_theme = Theme::std();
        custom_theme.text.get_mut("thing.text").unwrap().size = 24.0;
        host.set_theme(custom_theme);
        let node = NodeId::new("measure");
        let layout = host.measure_text(
            &TextRequest {
                node: &node,
                text: "Hello",
                style_token: "thing.text",
                wrap: false,
                max_lines: Some(1),
                geometry: false,
            },
            200.0,
        );
        assert_eq!(layout.lines.len(), 1);
        assert!(layout.lines[0].height >= 20.0);

        let comp = CompositionDocument {
            publisher: "real.pub".into(),
            name: Segment::new("card").unwrap(),
            version: Version::new(1).unwrap(),
            params: vec![ParamDecl {
                name: "x".into(),
                kind: ParamKind::Text,
            }],
            body: Node::Box(BoxNode {
                common: NodeCommon {
                    id: NodeId::new("croot"),
                    visible: build::lit_bool(true),
                    a11y_label: None,
                },
                style: build::style(),
                paint: Paint {
                    background: None,
                    border: None,
                    radius: 0.0,
                },
                role: Role::Group,
                children: vec![],
            }),
        };
        let (comp_key, comp_payload) = encode_composition(&comp).unwrap();
        let comp_rec = Record::Composition(comp.clone());
        assert!(verify_contract_record("real.pub", &comp_key, &comp_rec).is_ok());
        assert!(verify_contract_record("evil.pub", &comp_key, &comp_rec).is_err());
        assert!(verify_contract_record("real.pub", "wrong:key", &comp_rec).is_err());

        let cat = AssetCatalog {
            provider_id: ProviderId::new("real.pub"),
            catalog_id: Segment::new("icons").unwrap(),
            version: Version::new(1).unwrap(),
            assets: vec![],
        };
        let (cat_key, cat_payload) = encode_asset_catalog(&cat).unwrap();
        let cat_rec = Record::Catalog(cat);
        assert!(verify_contract_record("real.pub", &cat_key, &cat_rec).is_ok());
        assert!(verify_contract_record("evil.pub", &cat_key, &cat_rec).is_err());
        assert!(verify_contract_record("real.pub", "wrong:key", &cat_rec).is_err());

        let inv = build::invocation();
        let res = CommandResult::completed(&inv, thing_contract::Seq::FIRST, None, false, None);
        let (res_key, _) = encode_result(&res).unwrap();
        let res_rec = Record::Result(res);
        assert!(verify_contract_record("real.pub", &res_key, &res_rec).is_ok());
        assert!(verify_contract_record("real.pub", "wrong:key", &res_rec).is_err());

        let _ = (comp_payload, cat_payload);

        let doc = simple_surface("ygg.dash", "home", None);
        let (key, payload) = wire::encode_surface(&doc).unwrap();
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::AdmitContract {
                provider_id: "ygg.dash".into(),
                schema_name: "gamecult.thing.surface.v1".into(),
                record_key: key.clone(),
                stored_at: store::PINNED_CLOCK.into(),
                payload,
            })
            .unwrap(),
        )
        .unwrap();
        host.show_surface_key(&key).unwrap();
        host.frame(100, 400.0, 200.0, 1.0).unwrap();

        let hints = host.host_hints(Some((10.0, 10.0)));
        assert!(hints.wants_pointer);
        assert_eq!(hints.cursor_shape, CursorShape::Pointer);

        let r = Resume {
            surface_key: key,
            command: CommandId::new("run"),
            source: NodeId::new("go"),
            items: vec![],
        };
        host.resume(&r, 110);
        let f_a = host.frame(120, 400.0, 200.0, 1.0).unwrap();
        host.resume(&r, 130);
        let f_b = host.frame(140, 400.0, 200.0, 1.0).unwrap();
        assert_eq!(f_a.outbound_frames.len(), 1);
        assert_eq!(f_b.outbound_frames.len(), 1);
        assert_ne!(f_a.outbound_frames[0], f_b.outbound_frames[0]);

        host.clear_surface();
        let f_cleared = host.frame(150, 400.0, 200.0, 1.0).unwrap();
        assert!(f_cleared.commands.is_empty());
        host.reset_store();
    }

    #[test]
    fn reset_store_preserves_unfocused_window_state_and_refuses_spoofed_result() {
        use thing_contract::{
            CommandResult, InputKind, TextInputNode, wire::encode_result,
        };
        use thing_core::input::Key as ThingKey;

        let mut host = NativeHost::new("renderer.native", 15_000);
        host.register_font(ubuntu_sans(), 400.0, 100.0, 0.0).unwrap();

        let input_surface = SurfaceDocument {
            provider_id: ProviderId::new("ygg.dash"),
            label: Segment::new("input").unwrap(),
            version: Version::new(1).unwrap(),
            title: "Input".into(),
            commands: vec![CommandDecl {
                id: CommandId::new("run"),
                payload_schema: SchemaId::new("gamecult.thing.empty.v1"),
                captures: vec![],
                confirm: None,
            }],
            root: Node::Box(BoxNode {
                common: NodeCommon {
                    id: NodeId::new("root"),
                    visible: build::lit_bool(true),
                    a11y_label: None,
                },
                style: build::style(),
                paint: Paint {
                    background: None,
                    border: None,
                    radius: 0.0,
                },
                role: Role::Region,
                children: vec![
                    Node::TextInput(TextInputNode {
                        common: NodeCommon {
                            id: NodeId::new("ti"),
                            visible: build::lit_bool(true),
                            a11y_label: None,
                        },
                        multiline: false,
                        input_kind: InputKind::Text,
                        placeholder: build::lit_text("type"),
                        initial: build::lit_text(""),
                        submit: build::command("run"),
                    }),
                    Node::Button(ButtonNode {
                        common: NodeCommon {
                            id: NodeId::new("go"),
                            visible: build::lit_bool(true),
                            a11y_label: None,
                        },
                        content: vec![build::text("go-label", "Go")],
                        on_activate: build::command("run"),
                        enabled: build::lit_bool(true),
                    }),
                ],
            }),
        };
        let (surf_key, surf_payload) = wire::encode_surface(&input_surface).unwrap();
        let admit_surf = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "ygg.dash".into(),
            schema_name: SurfaceDocument::SCHEMA_NAME.into(),
            record_key: surf_key.clone(),
            stored_at: store::PINNED_CLOCK.into(),
            payload: surf_payload,
        })
        .unwrap();
        let mount_surf = ws::encode(&ws::Frame::MountSurface {
            provider_id: "ygg.dash".into(),
            surface_key: surf_key,
        })
        .unwrap();

        assert!(host.apply_ws_frame(&admit_surf).unwrap());
        assert!(host.apply_ws_frame(&mount_surf).unwrap());
        host.frame(80, 400.0, 200.0, 1.0).unwrap();
        host.push_event(InputEvent::Focus(true));
        host.push_event(InputEvent::Key {
            key: ThingKey::Tab,
            modifiers: Modifiers::default(),
            repeat: false,
        });
        let f_focused = host.frame(90, 400.0, 200.0, 1.0).unwrap();
        assert!(f_focused.ime.is_some(), "focused TextInput must request IME");

        host.push_event(InputEvent::Focus(false));
        let f_before = host.frame(100, 400.0, 200.0, 1.0).unwrap();
        assert!(f_before.ime.is_none(), "unfocused window must not request IME");

        // After reset_store() + remount + Tab without re-sending Focus(false), IME must stay off.
        host.reset_store();
        assert!(!host.window_focused());
        assert!(host.apply_ws_frame(&admit_surf).unwrap());
        assert!(host.apply_ws_frame(&mount_surf).unwrap());
        host.frame(105, 400.0, 200.0, 1.0).unwrap();
        host.push_event(InputEvent::Key {
            key: ThingKey::Tab,
            modifiers: Modifiers::default(),
            repeat: false,
        });
        let f_after = host.frame(110, 400.0, 200.0, 1.0).unwrap();
        assert!(
            f_after.ime.is_none(),
            "reset_store must re-apply tracked Focus(false) so ime_some remains false"
        );

        // Spoofed CommandResult from evil.provider must be refused (Ok(false)) both when
        // invocation_id is unknown and when it belongs to ygg.dash.
        let fake_inv = build::invocation();
        let fake_res = CommandResult::completed(&fake_inv, thing_contract::Seq::FIRST, None, false, None);
        let (res_key, res_payload) = encode_result(&fake_res).unwrap();
        let spoof_res_frame = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "evil.provider".into(),
            schema_name: CommandResult::SCHEMA_NAME.into(),
            record_key: res_key,
            stored_at: store::PINNED_CLOCK.into(),
            payload: res_payload,
        })
        .unwrap();
        assert!(!host.apply_ws_frame(&spoof_res_frame).unwrap());

        // Real invocation issued to ygg.dash, answered by evil.provider, must also be refused.
        host.push_event(InputEvent::Focus(true));
        host.frame(120, 400.0, 200.0, 1.0).unwrap();
        host.resume(
            &Resume {
                surface_key: "thing:surface:ygg.dash.input".into(),
                command: CommandId::new("run"),
                source: NodeId::new("go"),
                items: vec![],
            },
            125,
        );
        let f_inv = host.frame(130, 400.0, 200.0, 1.0).unwrap();
        let real_inv = match ws::decode(&f_inv.outbound_frames[0]).unwrap() {
            ws::Frame::CommandInvocation { payload, .. } => wire::decode_invocation(&payload).unwrap(),
            other => panic!("unexpected {other:?}"),
        };
        let real_res = CommandResult::completed(&real_inv, thing_contract::Seq::FIRST, None, false, None);
        let (real_key, real_payload) = encode_result(&real_res).unwrap();
        let evil_reply = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "evil.provider".into(),
            schema_name: CommandResult::SCHEMA_NAME.into(),
            record_key: real_key.clone(),
            stored_at: store::PINNED_CLOCK.into(),
            payload: real_payload.clone(),
        })
        .unwrap();
        assert!(!host.apply_ws_frame(&evil_reply).unwrap());

        let valid_reply = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "ygg.dash".into(),
            schema_name: CommandResult::SCHEMA_NAME.into(),
            record_key: real_key,
            stored_at: store::PINNED_CLOCK.into(),
            payload: real_payload,
        })
        .unwrap();
        assert!(host.apply_ws_frame(&valid_reply).unwrap());
    }

    #[test]
    fn push_event_coalesces_consecutive_pointer_moves_only() {
        use thing_core::input::Modifiers;

        let mut host = NativeHost::new("renderer.native", 15_000);
        let mods = Modifiers::default();
        host.push_event(InputEvent::PointerMove { at: (10.0, 20.0), modifiers: mods });
        host.push_event(InputEvent::PointerMove { at: (30.0, 40.0), modifiers: mods });
        host.push_event(InputEvent::PointerMove { at: (50.0, 60.0), modifiers: mods });
        assert_eq!(
            host.pending_events(),
            &[InputEvent::PointerMove { at: (50.0, 60.0), modifiers: mods }]
        );

        host.push_event(InputEvent::PointerDown {
            at: (50.0, 60.0),
            button: PointerButton::Primary,
            modifiers: mods,
        });
        host.push_event(InputEvent::PointerMove { at: (55.0, 65.0), modifiers: mods });
        host.push_event(InputEvent::PointerMove { at: (70.0, 80.0), modifiers: mods });
        host.push_event(InputEvent::PointerUp {
            at: (70.0, 80.0),
            button: PointerButton::Primary,
            modifiers: mods,
        });
        assert_eq!(
            host.pending_events(),
            &[
                InputEvent::PointerMove { at: (50.0, 60.0), modifiers: mods },
                InputEvent::PointerDown {
                    at: (50.0, 60.0),
                    button: PointerButton::Primary,
                    modifiers: mods,
                },
                InputEvent::PointerMove { at: (70.0, 80.0), modifiers: mods },
                InputEvent::PointerUp {
                    at: (70.0, 80.0),
                    button: PointerButton::Primary,
                    modifiers: mods,
                },
            ]
        );
    }

    #[test]
    fn has_active_press_folds_pending_events_over_core_press_state() {
        let mut host = NativeHost::new("renderer.native", 15_000);
        host.register_font(ubuntu_sans(), 400.0, 100.0, 0.0).unwrap();

        let doc = simple_surface("ygg.dash", "press", None);
        let (key, payload) = wire::encode_surface(&doc).unwrap();
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::AdmitContract {
                provider_id: "ygg.dash".into(),
                schema_name: SurfaceDocument::SCHEMA_NAME.into(),
                record_key: key.clone(),
                stored_at: store::PINNED_CLOCK.into(),
                payload,
            })
            .unwrap(),
        )
        .unwrap();
        host.show_surface_key(&key).unwrap();
        host.frame(100, 400.0, 200.0, 1.0).unwrap();
        assert!(!host.has_active_press());

        let mods = Modifiers::default();
        // Secondary button does not activate press state.
        host.push_event(InputEvent::PointerDown {
            at: (10.0, 10.0),
            button: PointerButton::Secondary,
            modifiers: mods,
        });
        assert!(!host.has_active_press());

        // Pending primary PointerDown flips true before frame drains pending.
        host.push_event(InputEvent::PointerDown {
            at: (10.0, 10.0),
            button: PointerButton::Primary,
            modifiers: mods,
        });
        assert!(host.has_active_press());

        // After frame(), Core owns the active press on the hit button.
        host.frame(110, 400.0, 200.0, 1.0).unwrap();
        assert!(host.has_active_press());

        // Pending Focus(false) / PointerCancel / primary PointerUp clears it immediately.
        host.push_event(InputEvent::PointerCancel);
        assert!(!host.has_active_press());
        host.frame(120, 400.0, 200.0, 1.0).unwrap();
        assert!(!host.has_active_press());

        host.push_event(InputEvent::PointerDown {
            at: (10.0, 10.0),
            button: PointerButton::Primary,
            modifiers: mods,
        });
        host.frame(130, 400.0, 200.0, 1.0).unwrap();
        assert!(host.has_active_press());
        host.push_event(InputEvent::Focus(false));
        assert!(!host.has_active_press());
        host.frame(140, 400.0, 200.0, 1.0).unwrap();
        assert!(!host.has_active_press());
    }
}
