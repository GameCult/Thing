//! One-liner Thing 3 WebSocket widget provider (`serve_widget`).
//!
//! Security & transport contract:
//! - Explicit `bind: SocketAddr` (never silently binds `0.0.0.0`), optional connection guard
//!   (`Fn(SocketAddr) -> bool`), and clean shutdown handle.
//! - On connect: sends `0x01 SchemaCatalog`, `0x02 AdmitContract` (`SurfaceDocument` + `AssetCatalog`),
//!   and `0x03 AdmitState` (`WidgetManifest` + initial state records) **ONCE**.
//! - On `push_state`: byte-diffs encoded state bytes per `(schema, record_key)` and emits ONLY
//!   changed `0x03 AdmitState` frames (0 `0x02` republishes, 0 frames on unchanged ticks).
//! - On `0x10 CommandInvocation`: decodes & depth-checks, verifies surface ownership, dispatches to
//!   the user handler, and replies with `0x02 AdmitContract` (`CommandResult`).

use std::collections::{BTreeMap, HashMap};
use std::io::ErrorKind;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use cultcache_rs::DatabaseEntry;
use tungstenite::Message;
use tungstenite::protocol::WebSocketConfig;

use crate::keys::provider_of_surface_key;
use crate::wire::ws::{self, Frame};
use crate::wire::{
    self, CatalogMember, WIDGET_MANIFEST_KEY, WIDGET_MANIFEST_SCHEMA, encode_asset_catalog,
    encode_result, encode_state, encode_surface, validate_widget_manifest,
};
use crate::{AssetCatalog, CommandInvocation, CommandResult, Seq, SurfaceDocument, WidgetManifest};

const MAX_CLIENTS: usize = 64;
const CLIENT_QUEUE_CAP: usize = 256;
const ACCEPT_POLL_MS: u64 = 10;
const WS_READ_TIMEOUT_MS: u64 = 15;

pub type ConnectionGuard = Arc<dyn Fn(SocketAddr) -> bool + Send + Sync>;

/// Configuration for [`serve_widget`].
pub struct ServeConfig {
    pub bind: SocketAddr,
    pub manifest: WidgetManifest,
    pub surfaces: Vec<SurfaceDocument>,
    pub asset_catalogs: Vec<AssetCatalog>,
    pub connection_guard: Option<ConnectionGuard>,
    initial_schemas: BTreeMap<String, Vec<CatalogMember>>,
    initial_states: BTreeMap<(String, String), Vec<u8>>,
}

impl ServeConfig {
    pub fn new(
        bind: SocketAddr,
        manifest: WidgetManifest,
        surfaces: Vec<SurfaceDocument>,
    ) -> Self {
        Self {
            bind,
            manifest,
            surfaces,
            asset_catalogs: Vec::new(),
            connection_guard: None,
            initial_schemas: BTreeMap::new(),
            initial_states: BTreeMap::new(),
        }
    }

    pub fn with_asset_catalog(mut self, catalog: AssetCatalog) -> Self {
        self.asset_catalogs.push(catalog);
        self
    }

    pub fn with_guard(mut self, guard: impl Fn(SocketAddr) -> bool + Send + Sync + 'static) -> Self {
        self.connection_guard = Some(Arc::new(guard));
        self
    }

    pub fn with_state<T: DatabaseEntry>(mut self, key: impl Into<String>, value: &T) -> Result<Self> {
        let (record_key, payload) = encode_state(key, value)?;
        let schema = T::SCHEMA_NAME.to_string();
        self.initial_schemas.entry(schema.clone()).or_insert_with(T::schema_members);
        self.initial_states.insert((schema, record_key), payload);
        Ok(self)
    }
}

struct ServerState {
    manifest: WidgetManifest,
    surfaces: Vec<SurfaceDocument>,
    asset_catalogs: Vec<AssetCatalog>,
    schemas: BTreeMap<String, Vec<CatalogMember>>,
    last_sent: BTreeMap<(String, String), Vec<u8>>,
    next_client_id: u64,
    clients: HashMap<u64, SyncSender<Vec<u8>>>,
}

impl ServerState {
    fn register_client(&mut self) -> Option<(u64, mpsc::Receiver<Vec<u8>>)> {
        if self.clients.len() >= MAX_CLIENTS {
            return None;
        }
        self.next_client_id += 1;
        let id = self.next_client_id;
        let (tx, rx) = mpsc::sync_channel(CLIENT_QUEUE_CAP);
        self.clients.insert(id, tx);
        Some((id, rx))
    }

    fn unregister_client(&mut self, id: u64) {
        self.clients.remove(&id);
    }

    fn broadcast(&mut self, frames: &[Vec<u8>]) {
        if frames.is_empty() {
            return;
        }
        let mut drop_ids = Vec::new();
        for (&id, tx) in &self.clients {
            for frame in frames {
                match tx.try_send(frame.clone()) {
                    Ok(()) => {}
                    Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                        drop_ids.push(id);
                        break;
                    }
                }
            }
        }
        for id in drop_ids {
            self.clients.remove(&id);
        }
    }

    fn initial_frames(&self) -> Result<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        let stamp = now_utc_rfc3339();
        let provider_id = &self.manifest.provider_id;

        frames.push(ws::encode(&Frame::SchemaCatalog {
            schema_name: WIDGET_MANIFEST_SCHEMA.to_string(),
            members: WidgetManifest::schema_members(),
        })?);
        for (schema_name, members) in &self.schemas {
            frames.push(ws::encode(&Frame::SchemaCatalog {
                schema_name: schema_name.clone(),
                members: members.clone(),
            })?);
        }

        for surface in &self.surfaces {
            let (record_key, payload) = encode_surface(surface)?;
            frames.push(ws::encode(&Frame::AdmitContract {
                provider_id: provider_id.clone(),
                schema_name: SurfaceDocument::SCHEMA_NAME.to_string(),
                record_key,
                stored_at: stamp.clone(),
                payload,
            })?);
        }
        for catalog in &self.asset_catalogs {
            let (record_key, payload) = encode_asset_catalog(catalog)?;
            frames.push(ws::encode(&Frame::AdmitContract {
                provider_id: provider_id.clone(),
                schema_name: AssetCatalog::SCHEMA_NAME.to_string(),
                record_key,
                stored_at: stamp.clone(),
                payload,
            })?);
        }

        let manifest_payload = self
            .manifest
            .encode_payload()
            .map_err(|e| anyhow::anyhow!("encode WidgetManifest: {e}"))?;
        frames.push(ws::encode(&Frame::AdmitState {
            provider_id: provider_id.clone(),
            schema_name: WIDGET_MANIFEST_SCHEMA.to_string(),
            record_key: WIDGET_MANIFEST_KEY.to_string(),
            payload: manifest_payload,
        })?);

        for ((schema_name, record_key), payload) in &self.last_sent {
            frames.push(ws::encode(&Frame::AdmitState {
                provider_id: provider_id.clone(),
                schema_name: schema_name.clone(),
                record_key: record_key.clone(),
                payload: payload.clone(),
            })?);
        }

        Ok(frames)
    }
}

/// Running Thing 3 widget server handle.
pub struct WidgetServer {
    addr: SocketAddr,
    state: Arc<Mutex<ServerState>>,
    shutdown: Arc<AtomicBool>,
    accept_thread: Option<JoinHandle<()>>,
}

impl WidgetServer {
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn client_count(&self) -> usize {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clients.len()
    }

    /// Encode `value` and emit `0x03 AdmitState` only if its encoded bytes differ from the last
    /// sent payload for `(T::SCHEMA_NAME, key)`. Returns `Ok(true)` if an update was emitted,
    /// `Ok(false)` if unchanged (0 frames emitted).
    pub fn push_state<T: DatabaseEntry>(&self, key: impl Into<String>, value: &T) -> Result<bool> {
        let (record_key, payload) = encode_state(key, value)?;
        let schema_name = T::SCHEMA_NAME.to_string();
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let cache_key = (schema_name.clone(), record_key.clone());
        if guard.last_sent.get(&cache_key) == Some(&payload) {
            return Ok(false);
        }
        let mut outbound = Vec::with_capacity(2);
        if !guard.schemas.contains_key(&schema_name) {
            let members = T::schema_members();
            guard.schemas.insert(schema_name.clone(), members.clone());
            outbound.push(ws::encode(&Frame::SchemaCatalog {
                schema_name: schema_name.clone(),
                members,
            })?);
        }
        guard.last_sent.insert(cache_key, payload.clone());
        outbound.push(ws::encode(&Frame::AdmitState {
            provider_id: guard.manifest.provider_id.clone(),
            schema_name,
            record_key,
            payload,
        })?);
        guard.broadcast(&outbound);
        Ok(true)
    }

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);
    }

    pub fn join(mut self) {
        self.shutdown();
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for WidgetServer {
    fn drop(&mut self) {
        self.shutdown();
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
    }
}

/// Start serving a Thing 3 widget provider on `config.bind`.
pub fn serve_widget<F>(config: ServeConfig, on_command: F) -> Result<WidgetServer>
where
    F: FnMut(&CommandInvocation) -> CommandResult + Send + 'static,
{
    validate_widget_manifest(
        &config.manifest.provider_id,
        WIDGET_MANIFEST_KEY,
        &config.manifest,
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;

    for s in &config.surfaces {
        if s.provider_id != config.manifest.provider_id {
            bail!(
                "surface {} provider_id {:?} does not match manifest {:?}",
                s.record_key(),
                s.provider_id,
                config.manifest.provider_id
            );
        }
    }
    for c in &config.asset_catalogs {
        if c.provider_id != config.manifest.provider_id {
            bail!(
                "asset catalog {} provider_id {:?} does not match manifest {:?}",
                c.record_key(),
                c.provider_id,
                config.manifest.provider_id
            );
        }
    }

    let listener = TcpListener::bind(config.bind)?;
    let addr = listener.local_addr()?;
    listener.set_nonblocking(true)?;

    let state = Arc::new(Mutex::new(ServerState {
        manifest: config.manifest,
        surfaces: config.surfaces,
        asset_catalogs: config.asset_catalogs,
        schemas: config.initial_schemas,
        last_sent: config.initial_states,
        next_client_id: 0,
        clients: HashMap::new(),
    }));
    let shutdown = Arc::new(AtomicBool::new(false));
    let handler = Arc::new(Mutex::new(on_command));
    let conn_guard = config.connection_guard;
    let client_seq = Arc::new(AtomicU64::new(1));

    let state_bg = Arc::clone(&state);
    let shutdown_bg = Arc::clone(&shutdown);
    let accept_thread = thread::Builder::new()
        .name("thing-serve-widget".to_string())
        .spawn(move || {
            while !shutdown_bg.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, peer)) => {
                        if let Some(guard) = &conn_guard
                            && !guard(peer)
                        {
                            drop(stream);
                            continue;
                        }
                        let state = Arc::clone(&state_bg);
                        let shutdown = Arc::clone(&shutdown_bg);
                        let handler = Arc::clone(&handler);
                        let n = client_seq.fetch_add(1, Ordering::Relaxed);
                        let _ = thread::Builder::new()
                            .name(format!("thing-ws-{n}"))
                            .spawn(move || handle_client(stream, state, shutdown, handler));
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(ACCEPT_POLL_MS));
                    }
                    Err(_) => {
                        if shutdown_bg.load(Ordering::Acquire) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(ACCEPT_POLL_MS));
                    }
                }
            }
        })?;

    Ok(WidgetServer {
        addr,
        state,
        shutdown,
        accept_thread: Some(accept_thread),
    })
}

fn handle_client<F>(
    stream: TcpStream,
    state: Arc<Mutex<ServerState>>,
    shutdown: Arc<AtomicBool>,
    handler: Arc<Mutex<F>>,
) where
    F: FnMut(&CommandInvocation) -> CommandResult + Send + 'static,
{
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let ws_cfg = WebSocketConfig::default()
        .max_message_size(Some(ws::MAX_FRAME_BYTES))
        .max_frame_size(Some(ws::MAX_FRAME_BYTES));
    let Ok(mut socket) = tungstenite::accept_with_config(stream, Some(ws_cfg)) else {
        return;
    };
    let _ = socket
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(WS_READ_TIMEOUT_MS)));

    let (client_id, rx, provider_id, initial) = {
        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
        let Some((id, rx)) = guard.register_client() else {
            return;
        };
        while rx.try_recv().is_ok() {}
        let provider_id = guard.manifest.provider_id.clone();
        let initial = match guard.initial_frames() {
            Ok(f) => f,
            Err(_) => {
                guard.unregister_client(id);
                return;
            }
        };
        (id, rx, provider_id, initial)
    };

    for frame in initial {
        if socket.send(Message::Binary(frame.into())).is_err() {
            state.lock().unwrap_or_else(|e| e.into_inner()).unregister_client(client_id);
            return;
        }
    }

    'ws_loop: while !shutdown.load(Ordering::Acquire) {
        loop {
            match rx.try_recv() {
                Ok(frame) => {
                    if socket.send(Message::Binary(frame.into())).is_err() {
                        break 'ws_loop;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    let _ = socket.close(None);
                    let _ = socket.flush();
                    break 'ws_loop;
                }
            }
        }

        match socket.read() {
            Ok(Message::Binary(bytes)) => {
                let Ok(Frame::CommandInvocation { provider_id: frame_pid, payload }) = ws::decode(&bytes) else {
                    continue;
                };
                if frame_pid != provider_id {
                    continue;
                }
                let Ok(inv) = wire::decode_invocation(&payload) else {
                    continue;
                };
                let result = if provider_of_surface_key(&inv.surface_key) != Some(provider_id.as_str()) {
                    CommandResult::denied(&inv, Seq::first(), "surface not owned by provider", None)
                } else {
                    let mut h = handler.lock().unwrap_or_else(|e| e.into_inner());
                    h(&inv)
                };
                if let Ok((record_key, res_bytes)) = encode_result(&result)
                    && let Ok(reply_frame) = ws::encode(&Frame::AdmitContract {
                        provider_id: provider_id.clone(),
                        schema_name: CommandResult::SCHEMA_NAME.to_string(),
                        record_key,
                        stored_at: now_utc_rfc3339(),
                        payload: res_bytes,
                    })
                    && socket.send(Message::Binary(reply_frame.into())).is_err()
                {
                    break 'ws_loop;
                }
            }
            Ok(Message::Ping(p)) => {
                if socket.send(Message::Pong(p)).is_err() {
                    break 'ws_loop;
                }
            }
            Ok(Message::Pong(_)) | Ok(Message::Frame(_)) => {}
            Ok(Message::Text(_)) => {
                let _ = socket.close(None);
                let _ = socket.flush();
                break 'ws_loop;
            }
            Ok(Message::Close(_)) => break 'ws_loop,
            Err(tungstenite::Error::Io(ref e))
                if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {}
            Err(_) => break 'ws_loop,
        }
    }

    state.lock().unwrap_or_else(|e| e.into_inner()).unregister_client(client_id);
}

fn now_utc_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (h, m, s) = (rem / 3_600, (rem % 3_600) / 60, rem % 60);
    // Howard Hinnant civil-from-days (days since 1970-01-01)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = y + if mo <= 2 { 1 } else { 0 };
    format!("{yr:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::authoring::{StateRef, Ui, col, px, text};
    use crate::{
        CommandInvocation, CommandResult, EMPTY_PAYLOAD_SCHEMA, Fields, Outcome, RecordPayload,
        Seq, Version, WidgetSpan,
    };
    use cultcache_rs::decode_payload;

    #[derive(Clone, Debug, PartialEq, DatabaseEntry, Fields)]
    #[cultcache(type = "demo.host.v1", schema = "demo.host.v1")]
    struct HostMetrics {
        #[cultcache(key = 0)]
        cpu_pct: f64,
        #[cultcache(key = 1)]
        label: String,
    }

    fn read_ws_frame(
        sock: &mut tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>,
    ) -> Frame {
        loop {
            match sock.read().expect("read ws message") {
                Message::Binary(b) => return ws::decode(&b).expect("decode Frame"),
                Message::Ping(p) => sock.send(Message::Pong(p)).unwrap(),
                other => panic!("unexpected ws message: {other:?}"),
            }
        }
    }

    fn set_read_timeout(
        sock: &mut tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>,
        dur: Option<Duration>,
    ) {
        match sock.get_mut() {
            tungstenite::stream::MaybeTlsStream::Plain(tcp) => tcp.set_read_timeout(dur).unwrap(),
            _ => unreachable!("loopback test uses plain tcp"),
        }
    }

    #[test]
    fn serve_widget_loopback_handshake_bytediff_and_command_roundtrip() {
        let host_state = StateRef::<HostMetrics>::new("main");
        let surface = Ui::surface("demo.provider", "card", 1, "Host Card")
            .command("ping", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .root(
                col()
                    .padding(px(8.0))
                    .child(text(host_state.field(HostMetrics::LABEL))),
            )
            .into_provider_surface();

        let manifest = WidgetManifest::new("demo.provider", "Demo Provider")
            .add_card(&surface, WidgetSpan::s2x1())
            .unwrap();

        let initial = HostMetrics { cpu_pct: 12.5, label: "boot".into() };
        let cfg = ServeConfig::new(
            "127.0.0.1:0".parse().unwrap(),
            manifest,
            vec![surface.clone().into_document()],
        )
        .with_state("main", &initial)
        .unwrap();

        let server = serve_widget(cfg, |inv| {
            CommandResult::completed(inv, Seq::first(), Some(Version::try_new(1).unwrap()), false, None)
        })
        .expect("start serve_widget");

        let url = format!("ws://{}", server.local_addr());
        let (mut client, _) = tungstenite::connect(&url).expect("ws connect");
        set_read_timeout(&mut client, Some(Duration::from_secs(2)));

        // 1. Connect receives 0x01 (x2: manifest + HostMetrics) + 0x02 (SurfaceDocument) + 0x03 (manifest + initial state) ONCE.
        let mut init_frames = Vec::with_capacity(5);
        for _ in 0..5 {
            init_frames.push(read_ws_frame(&mut client));
        }
        assert!(init_frames.iter().any(|f| matches!(f, Frame::SchemaCatalog { schema_name, .. } if schema_name == WIDGET_MANIFEST_SCHEMA)));
        assert!(init_frames.iter().any(|f| matches!(f, Frame::SchemaCatalog { schema_name, .. } if schema_name == HostMetrics::SCHEMA_NAME)));
        assert!(init_frames.iter().any(|f| matches!(f, Frame::AdmitContract { schema_name, record_key, .. } if schema_name == SurfaceDocument::SCHEMA_NAME && record_key == &surface.surface_key())));
        assert!(init_frames.iter().any(|f| matches!(f, Frame::AdmitState { schema_name, record_key, .. } if schema_name == WIDGET_MANIFEST_SCHEMA && record_key == WIDGET_MANIFEST_KEY)));
        assert!(init_frames.iter().any(|f| matches!(f, Frame::AdmitState { schema_name, record_key, .. } if schema_name == HostMetrics::SCHEMA_NAME && record_key == "main")));

        // 2. Identical telemetry tick emits 0 frames.
        assert!(!server.push_state("main", &initial).unwrap());
        set_read_timeout(&mut client, Some(Duration::from_millis(60)));
        match client.read() {
            Err(tungstenite::Error::Io(e))
                if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {}
            other => panic!("expected 0 frames on unchanged tick, got {other:?}"),
        }

        // 3. Changed telemetry tick emits ONLY 0x03 AdmitState (0 0x02 frames).
        set_read_timeout(&mut client, Some(Duration::from_secs(2)));
        let updated = HostMetrics { cpu_pct: 67.25, label: "hot".into() };
        assert!(server.push_state("main", &updated).unwrap());
        let tick_frame = read_ws_frame(&mut client);
        match tick_frame {
            Frame::AdmitState { provider_id, schema_name, record_key, payload } => {
                assert_eq!(provider_id, "demo.provider");
                assert_eq!(schema_name, HostMetrics::SCHEMA_NAME);
                assert_eq!(record_key, "main");
                let decoded: HostMetrics = decode_payload(&payload).unwrap();
                assert_eq!(decoded, updated);
            }
            other => panic!("expected ONLY 0x03 AdmitState on telemetry update, got {other:?}"),
        }

        // 4. Client sends 0x10 CommandInvocation -> receives 0x02 CommandResult.
        let inv = CommandInvocation {
            invocation_id: "inv-loopback-42".into(),
            surface_key: surface.surface_key(),
            surface_version: Version::try_new(1).unwrap(),
            command: "ping".into(),
            payload: RecordPayload { schema: EMPTY_PAYLOAD_SCHEMA.into(), bytes: vec![] },
            captured: vec![],
            client: "test.client".into(),
            issued_at: now_utc_rfc3339(),
            delegation: None,
            source: "btn".into(),
            items: vec![],
        };
        let (_, inv_payload) = wire::encode_invocation(&inv).unwrap();
        let inv_bytes = ws::encode(&Frame::CommandInvocation {
            provider_id: "demo.provider".into(),
            payload: inv_payload,
        })
        .unwrap();
        client.send(Message::Binary(inv_bytes.into())).unwrap();

        let reply = read_ws_frame(&mut client);
        match reply {
            Frame::AdmitContract { provider_id, schema_name, stored_at, payload, .. } => {
                assert_eq!(provider_id, "demo.provider");
                assert_eq!(schema_name, CommandResult::SCHEMA_NAME);
                assert!(crate::is_timestamp_text(&stored_at));
                let res = wire::decode_result(&payload).unwrap();
                assert_eq!(res.invocation_id(), "inv-loopback-42");
                assert!(matches!(res.outcome(), Outcome::Completed(_)));
            }
            other => panic!("expected 0x02 CommandResult, got {other:?}"),
        }

        drop(client);
        server.join();
    }

    #[test]
    fn serve_widget_connection_guard_rejects_unauthorized_peer() {
        let surface = Ui::surface("demo.guard", "card", 1, "Guarded").into_provider_surface();
        let manifest = WidgetManifest::new("demo.guard", "Guard")
            .add_card(&surface, WidgetSpan::s1x1())
            .unwrap();
        let cfg = ServeConfig::new(
            "127.0.0.1:0".parse().unwrap(),
            manifest,
            vec![surface.into_document()],
        )
        .with_guard(|_peer| false);

        let server = serve_widget(cfg, |inv| CommandResult::failed(inv, Seq::first(), "nope"))
            .expect("start guarded server");
        let url = format!("ws://{}", server.local_addr());
        let res = tungstenite::connect(&url);
        assert!(res.is_err(), "guard returning false must reject connection");
        server.join();
    }
}
