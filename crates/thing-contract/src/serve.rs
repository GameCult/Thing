//! One-liner Thing 3 WebSocket widget provider (`serve_widget`).
//!
//! Security & transport contract:
//! - Explicit `bind: SocketAddr` (never silently binds `0.0.0.0`; non-loopback binds require an
//!   explicit `connection_guard`), optional connection guard (`Fn(SocketAddr) -> bool`), and clean
//!   shutdown handle.
//! - On connect: sends `0x01 SchemaCatalog`, `0x02 AdmitContract` (`SurfaceDocument` + `AssetCatalog`),
//!   and `0x03 AdmitState` (`WidgetManifest` + initial state records) **ONCE**.
//! - On `push_state`: byte-diffs encoded state bytes per `(schema, record_key)`, encodes outbound
//!   frames before mutating caches, and emits ONLY changed `0x03 AdmitState` frames (0 `0x02`
//!   republishes, 0 frames on unchanged ticks).
//! - On `0x10 CommandInvocation`: decodes & depth-checks, verifies surface ownership, dispatches to
//!   the user handler, and replies with `0x02 AdmitContract` (`CommandResult`). Any malformed,
//!   non-`0x10`, wrong-`provider_id`, or depth->256 binary frame closes the offending client with
//!   `CloseCode::Protocol`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use cultcache_rs::DatabaseEntry;
use tungstenite::Message;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::{CloseFrame, WebSocketConfig};

use crate::keys::provider_of_surface_key;
use crate::wire::ws::{self, Frame};
use crate::wire::{
    self, CatalogMember, WIDGET_MANIFEST_KEY, WIDGET_MANIFEST_SCHEMA, encode_asset_catalog,
    encode_composition, encode_result, encode_state, encode_surface, validate_widget_manifest,
};
use crate::{
    AssetCatalog, CommandInvocation, CommandResult, CompositionDocument, Seq, SurfaceDocument,
    WidgetManifest,
};

const DEFAULT_MAX_CLIENTS: usize = 64;
const DEFAULT_WS_PATH: &str = "/ws";
const DEFAULT_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_PING_INTERVAL: Duration = Duration::from_secs(30);
const DEFAULT_PONG_TIMEOUT: Duration = Duration::from_secs(60);
pub const MAX_CLIENT_QUEUE_FRAMES: usize = 256;
pub const MAX_CLIENT_QUEUE_BYTES: usize = 16 * 1024 * 1024;
const ACCEPT_POLL_MS: u64 = 10;
const WS_READ_TIMEOUT_MS: u64 = 15;

pub type ConnectionGuard = Arc<dyn Fn(SocketAddr) -> bool + Send + Sync>;

/// Configuration for [`serve_widget`].
pub struct ServeConfig {
    pub bind: SocketAddr,
    pub manifest: WidgetManifest,
    pub surfaces: Vec<SurfaceDocument>,
    pub compositions: Vec<CompositionDocument>,
    pub asset_catalogs: Vec<AssetCatalog>,
    pub connection_guard: Option<ConnectionGuard>,
    pub allowed_origins: Vec<String>,
    pub max_clients: usize,
    pub max_pending_handshakes: Option<usize>,
    pub ws_path: String,
    pub handshake_timeout: Duration,
    pub ping_interval: Duration,
    pub pong_timeout: Duration,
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
            compositions: Vec::new(),
            asset_catalogs: Vec::new(),
            connection_guard: None,
            allowed_origins: Vec::new(),
            max_clients: DEFAULT_MAX_CLIENTS,
            max_pending_handshakes: None,
            ws_path: DEFAULT_WS_PATH.to_string(),
            handshake_timeout: DEFAULT_HANDSHAKE_TIMEOUT,
            ping_interval: DEFAULT_PING_INTERVAL,
            pong_timeout: DEFAULT_PONG_TIMEOUT,
            initial_schemas: BTreeMap::new(),
            initial_states: BTreeMap::new(),
        }
    }

    pub fn with_composition(mut self, composition: CompositionDocument) -> Self {
        self.compositions.push(composition);
        self
    }

    pub fn with_asset_catalog(mut self, catalog: AssetCatalog) -> Self {
        self.asset_catalogs.push(catalog);
        self
    }

    pub fn with_guard(mut self, guard: impl Fn(SocketAddr) -> bool + Send + Sync + 'static) -> Self {
        self.connection_guard = Some(Arc::new(guard));
        self
    }

    pub fn allowed_origins(mut self, origins: Vec<String>) -> Self {
        self.allowed_origins = origins;
        self
    }

    pub fn max_clients(mut self, max_clients: usize) -> Self {
        self.max_clients = max_clients;
        self
    }

    pub fn max_pending_handshakes(mut self, max_pending_handshakes: usize) -> Self {
        self.max_pending_handshakes = Some(max_pending_handshakes);
        self
    }

    pub fn ws_path(mut self, path: impl Into<String>) -> Self {
        self.ws_path = path.into();
        self
    }

    pub fn with_handshake_timeout(mut self, handshake_timeout: Duration) -> Result<Self> {
        if handshake_timeout.is_zero() {
            bail!("handshake_timeout must be non-zero");
        }
        self.handshake_timeout = handshake_timeout;
        Ok(self)
    }

    pub fn with_keepalive(
        mut self,
        ping_interval: Duration,
        pong_timeout: Duration,
    ) -> Result<Self> {
        if ping_interval.is_zero() {
            bail!("ping_interval must be non-zero");
        }
        if pong_timeout.is_zero() {
            bail!("pong_timeout must be non-zero");
        }
        self.ping_interval = ping_interval;
        self.pong_timeout = pong_timeout;
        Ok(self)
    }

    pub fn with_state<T: DatabaseEntry>(mut self, key: impl Into<String>, value: &T) -> Result<Self> {
        if T::SCHEMA_NAME == WIDGET_MANIFEST_SCHEMA {
            bail!("cannot publish WidgetManifest via with_state; pass it in ServeConfig::new");
        }
        let (record_key, payload) = encode_state(key, value)?;
        let schema = T::SCHEMA_NAME.to_string();
        self.initial_schemas.entry(schema.clone()).or_insert_with(wire::schema_members::<T>);
        self.initial_states.insert((schema, record_key), payload);
        Ok(self)
    }
}

struct ClientEntry {
    tx: SyncSender<Vec<u8>>,
    queued_bytes: Arc<AtomicUsize>,
    slow_consumer: Arc<AtomicBool>,
}

struct ServerState {
    manifest: WidgetManifest,
    surfaces: Vec<SurfaceDocument>,
    primary_surface_key: Option<String>,
    compositions: Vec<CompositionDocument>,
    published_surfaces: Arc<RwLock<HashSet<String>>>,
    asset_catalogs: Vec<AssetCatalog>,
    schemas: BTreeMap<String, Vec<CatalogMember>>,
    last_sent: BTreeMap<(String, String), Vec<u8>>,
    max_clients: usize,
    next_client_id: u64,
    clients: HashMap<u64, ClientEntry>,
}

impl ServerState {
    fn register_client(
        &mut self,
    ) -> Option<(u64, mpsc::Receiver<Vec<u8>>, Arc<AtomicUsize>, Arc<AtomicBool>)> {
        if self.clients.len() >= self.max_clients {
            return None;
        }
        self.next_client_id += 1;
        let id = self.next_client_id;
        let (tx, rx) = mpsc::sync_channel(MAX_CLIENT_QUEUE_FRAMES);
        let queued_bytes = Arc::new(AtomicUsize::new(0));
        let slow_consumer = Arc::new(AtomicBool::new(false));
        self.clients.insert(
            id,
            ClientEntry {
                tx,
                queued_bytes: Arc::clone(&queued_bytes),
                slow_consumer: Arc::clone(&slow_consumer),
            },
        );
        Some((id, rx, queued_bytes, slow_consumer))
    }

    fn unregister_client(&mut self, id: u64) {
        self.clients.remove(&id);
    }

    fn broadcast(&mut self, frames: &[Vec<u8>]) {
        if frames.is_empty() {
            return;
        }
        let mut drop_ids = Vec::new();
        for (&id, entry) in &self.clients {
            for frame in frames {
                let frame_len = frame.len();
                let prev_bytes = entry.queued_bytes.fetch_add(frame_len, Ordering::AcqRel);
                if prev_bytes.saturating_add(frame_len) > MAX_CLIENT_QUEUE_BYTES {
                    entry.queued_bytes.fetch_sub(frame_len, Ordering::AcqRel);
                    entry.slow_consumer.store(true, Ordering::Release);
                    drop_ids.push(id);
                    break;
                }
                match entry.tx.try_send(frame.clone()) {
                    Ok(()) => {}
                    Err(TrySendError::Full(_)) => {
                        entry.queued_bytes.fetch_sub(frame_len, Ordering::AcqRel);
                        entry.slow_consumer.store(true, Ordering::Release);
                        drop_ids.push(id);
                        break;
                    }
                    Err(TrySendError::Disconnected(_)) => {
                        entry.queued_bytes.fetch_sub(frame_len, Ordering::AcqRel);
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

    fn initial_frames(&self, mount_primary: bool) -> Result<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        let stamp = now_utc_rfc3339();
        let provider_id = &self.manifest.provider_id;

        frames.push(ws::encode(&Frame::SchemaCatalog {
            schema_name: WIDGET_MANIFEST_SCHEMA.to_string(),
            members: wire::schema_members::<WidgetManifest>(),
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
        for comp in &self.compositions {
            let (record_key, payload) = encode_composition(comp)?;
            frames.push(ws::encode(&Frame::AdmitContract {
                provider_id: provider_id.clone(),
                schema_name: CompositionDocument::SCHEMA_NAME.to_string(),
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

        if mount_primary {
            if let Some(ref primary_key) = self.primary_surface_key {
                frames.push(ws::encode(&Frame::MountSurface {
                    provider_id: provider_id.clone(),
                    surface_key: primary_key.clone(),
                })?);
            }
        }

        Ok(frames)
    }
}

struct ActiveConnGuard(Arc<AtomicUsize>);

impl ActiveConnGuard {
    fn try_acquire(counter: &Arc<AtomicUsize>, limit: usize) -> Option<Self> {
        let mut cur = counter.load(Ordering::Relaxed);
        loop {
            if cur >= limit {
                return None;
            }
            match counter.compare_exchange_weak(cur, cur + 1, Ordering::AcqRel, Ordering::Relaxed) {
                Ok(_) => return Some(Self(Arc::clone(counter))),
                Err(actual) => cur = actual,
            }
        }
    }
}

impl Drop for ActiveConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Cloneable state-publishing handle for pushing `0x03 AdmitState` updates from inside
/// [`serve_widget_with_state`] command handlers or background collector threads.
#[derive(Clone)]
pub struct StateHandle {
    state: Arc<Mutex<ServerState>>,
}

impl StateHandle {
    /// Encode `value` and emit `0x03 AdmitState` only if its encoded bytes differ from the last
    /// sent payload for `(T::SCHEMA_NAME, key)`. Returns `Ok(true)` if an update was emitted,
    /// `Ok(false)` if unchanged (0 frames emitted).
    pub fn push_state<T: DatabaseEntry>(&self, key: impl Into<String>, value: &T) -> Result<bool> {
        if T::SCHEMA_NAME == WIDGET_MANIFEST_SCHEMA {
            bail!("cannot publish WidgetManifest via push_state; pass it in ServeConfig::new");
        }
        let (record_key, payload) = encode_state(key, value)?;
        let schema_name = T::SCHEMA_NAME.to_string();
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let cache_key = (schema_name.clone(), record_key.clone());
        if guard.last_sent.get(&cache_key) == Some(&payload) {
            return Ok(false);
        }

        // Encode all outbound frames BEFORE mutating `schemas` or `last_sent` so a failed encode
        // (e.g. frame exceeding MAX_FRAME_BYTES) never poisons caches.
        let new_members = if !guard.schemas.contains_key(&schema_name) {
            Some(wire::schema_members::<T>())
        } else {
            None
        };
        let mut outbound = Vec::with_capacity(if new_members.is_some() { 2 } else { 1 });
        if let Some(ref members) = new_members {
            outbound.push(ws::encode(&Frame::SchemaCatalog {
                schema_name: schema_name.clone(),
                members: members.clone(),
            })?);
        }
        outbound.push(ws::encode(&Frame::AdmitState {
            provider_id: guard.manifest.provider_id.clone(),
            schema_name: schema_name.clone(),
            record_key,
            payload: payload.clone(),
        })?);

        if let Some(members) = new_members {
            guard.schemas.insert(schema_name, members);
        }
        guard.last_sent.insert(cache_key, payload);
        guard.broadcast(&outbound);
        Ok(true)
    }

    /// Remove a previously published state record `(schema, record_key)` and broadcast
    /// `0x04 RemoveRecord` to all connected clients. Returns `Ok(true)` if removed or
    /// `Ok(false)` if absent. Rejects `WidgetManifest` and Thing contract schemas.
    pub fn remove_state(&self, schema: &str, record_key: &str) -> Result<bool> {
        if schema.is_empty() || record_key.is_empty() {
            bail!("schema and record_key must be non-empty");
        }
        if schema == WIDGET_MANIFEST_SCHEMA
            || schema == SurfaceDocument::SCHEMA_NAME
            || schema == CompositionDocument::SCHEMA_NAME
            || schema == AssetCatalog::SCHEMA_NAME
            || schema == CommandInvocation::SCHEMA_NAME
            || schema == CommandResult::SCHEMA_NAME
        {
            bail!("cannot remove reserved schema {schema:?} via remove_state");
        }

        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let cache_key = (schema.to_string(), record_key.to_string());
        if !guard.last_sent.contains_key(&cache_key) {
            return Ok(false);
        }

        let outbound = ws::encode(&Frame::RemoveRecord {
            provider_id: guard.manifest.provider_id.clone(),
            schema_name: schema.to_string(),
            record_key: record_key.to_string(),
        })?;
        guard.last_sent.remove(&cache_key);
        guard.broadcast(&[outbound]);
        Ok(true)
    }

    /// Publish or replace a [`SurfaceDocument`] and broadcast `0x02 AdmitContract` to all
    /// connected clients. Validates `surface.provider_id` and pre-encodes the wire frame before
    /// mutating server state.
    pub fn update_surface(&self, surface: SurfaceDocument) -> Result<()> {
        let (record_key, payload) = encode_surface(&surface)?;
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if surface.provider_id != guard.manifest.provider_id {
            bail!(
                "surface {} provider_id {:?} does not match manifest {:?}",
                record_key,
                surface.provider_id,
                guard.manifest.provider_id
            );
        }

        let outbound = ws::encode(&Frame::AdmitContract {
            provider_id: guard.manifest.provider_id.clone(),
            schema_name: SurfaceDocument::SCHEMA_NAME.to_string(),
            record_key: record_key.clone(),
            stored_at: now_utc_rfc3339(),
            payload,
        })?;

        if let Some(existing) = guard
            .surfaces
            .iter_mut()
            .find(|s| s.record_key() == record_key)
        {
            *existing = surface;
        } else {
            guard.surfaces.push(surface);
            guard
                .published_surfaces
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .insert(record_key.clone());
        }
        if guard.primary_surface_key.is_none() {
            guard.primary_surface_key = Some(record_key);
        }
        guard.broadcast(&[outbound]);
        Ok(())
    }
}

/// Running Thing 3 widget server handle.
pub struct WidgetServer {
    addr: SocketAddr,
    publisher: StateHandle,
    shutdown: Arc<AtomicBool>,
    accept_thread: Option<JoinHandle<()>>,
}

impl WidgetServer {
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn client_count(&self) -> usize {
        self.publisher.state.lock().unwrap_or_else(|e| e.into_inner()).clients.len()
    }

    pub fn state_handle(&self) -> StateHandle {
        self.publisher.clone()
    }

    /// Encode `value` and emit `0x03 AdmitState` only if its encoded bytes differ from the last
    /// sent payload for `(T::SCHEMA_NAME, key)`. Returns `Ok(true)` if an update was emitted,
    /// `Ok(false)` if unchanged (0 frames emitted).
    pub fn push_state<T: DatabaseEntry>(&self, key: impl Into<String>, value: &T) -> Result<bool> {
        self.publisher.push_state(key, value)
    }

    /// Remove a previously published state record `(schema, record_key)` and broadcast
    /// `0x04 RemoveRecord` to all connected clients.
    pub fn remove_state(&self, schema: &str, record_key: &str) -> Result<bool> {
        self.publisher.remove_state(schema, record_key)
    }

    /// Publish or replace a [`SurfaceDocument`] and broadcast `0x02 AdmitContract` to all
    /// connected clients.
    pub fn update_surface(&self, surface: SurfaceDocument) -> Result<()> {
        self.publisher.update_surface(surface)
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
    F: Fn(&CommandInvocation) -> CommandResult + Send + Sync + 'static,
{
    serve_widget_with_state(config, move |inv, _| on_command(inv))
}

/// Start serving a Thing 3 widget provider on `config.bind`, passing a [`StateHandle`] to
/// `on_command` so handlers can push updated `0x03 AdmitState` records immediately.
pub fn serve_widget_with_state<F>(config: ServeConfig, on_command: F) -> Result<WidgetServer>
where
    F: Fn(&CommandInvocation, &StateHandle) -> CommandResult + Send + Sync + 'static,
{
    if !config.bind.ip().is_loopback() && config.connection_guard.is_none() {
        bail!(
            "refusing non-loopback bind {} without an explicit connection_guard",
            config.bind
        );
    }

    if config.max_clients == 0 {
        bail!("max_clients must be at least 1");
    }

    if let Some(0) = config.max_pending_handshakes {
        bail!("max_pending_handshakes must be at least 1");
    }

    if config.handshake_timeout.is_zero() {
        bail!("handshake_timeout must be non-zero");
    }

    if config.ping_interval.is_zero() || config.pong_timeout.is_zero() {
        bail!("ping_interval and pong_timeout must be non-zero");
    }

    if config.ws_path.is_empty()
        || !config.ws_path.starts_with('/')
        || config.ws_path.starts_with("//")
        || config.ws_path.contains('?')
        || config.ws_path.contains('#')
    {
        bail!(
            "ws_path {:?} must start with '/' without '//', '?' or '#'",
            config.ws_path
        );
    }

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
    for c in &config.compositions {
        if c.publisher != config.manifest.provider_id {
            bail!(
                "composition {} publisher {:?} does not match manifest {:?}",
                c.record_key(),
                c.publisher,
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

    let max_clients = config.max_clients;
    let max_pending_handshakes = config
        .max_pending_handshakes
        .unwrap_or_else(|| max_clients.saturating_mul(2).max(16));
    let handshake_timeout = config.handshake_timeout;
    let ping_interval = config.ping_interval;
    let pong_timeout = config.pong_timeout;
    let published_surface_set = config
        .surfaces
        .iter()
        .map(SurfaceDocument::record_key)
        .collect::<HashSet<_>>();
    for widget in &config.manifest.widgets {
        if !published_surface_set.contains(&widget.surface_key) {
            bail!(
                "widget {:?} references unpublished surface_key {:?}",
                widget.id,
                widget.surface_key
            );
        }
    }
    let primary_surface_key = config.surfaces.first().map(SurfaceDocument::record_key);
    let published_surfaces = Arc::new(RwLock::new(published_surface_set));
    let server_state = ServerState {
        manifest: config.manifest,
        surfaces: config.surfaces,
        primary_surface_key,
        compositions: config.compositions,
        published_surfaces,
        asset_catalogs: config.asset_catalogs,
        schemas: config.initial_schemas,
        last_sent: config.initial_states,
        max_clients,
        next_client_id: 0,
        clients: HashMap::new(),
    };
    // Pre-encode initial frames at startup so oversized manifests/contracts/states fail fast
    // instead of failing inside accept/handle_client after listening.
    let _ = server_state.initial_frames(true)?;

    let listener = TcpListener::bind(config.bind)?;
    let addr = listener.local_addr()?;
    listener.set_nonblocking(true)?;

    let state = Arc::new(Mutex::new(server_state));
    let shutdown = Arc::new(AtomicBool::new(false));
    let handler = Arc::new(on_command);
    let conn_guard = config.connection_guard;
    let allowed_origins = Arc::new(config.allowed_origins);
    let ws_path = Arc::new(config.ws_path);
    let pending_handshakes = Arc::new(AtomicUsize::new(0));
    let active_conns = Arc::new(AtomicUsize::new(0));
    let client_seq = Arc::new(AtomicU64::new(1));

    let publisher = StateHandle { state: Arc::clone(&state) };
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
                        let Some(pending_slot) =
                            ActiveConnGuard::try_acquire(&pending_handshakes, max_pending_handshakes)
                        else {
                            write_http_503(stream);
                            continue;
                        };
                        let state = Arc::clone(&state_bg);
                        let shutdown = Arc::clone(&shutdown_bg);
                        let handler = Arc::clone(&handler);
                        let allowed_origins = Arc::clone(&allowed_origins);
                        let ws_path = Arc::clone(&ws_path);
                        let active_conns = Arc::clone(&active_conns);
                        let publisher = StateHandle { state: Arc::clone(&state) };
                        let n = client_seq.fetch_add(1, Ordering::Relaxed);
                        let _ = thread::Builder::new()
                            .name(format!("thing-ws-{n}"))
                            .spawn(move || {
                                handle_client(
                                    stream,
                                    addr,
                                    pending_slot,
                                    active_conns,
                                    max_clients,
                                    state,
                                    shutdown,
                                    handler,
                                    publisher,
                                    allowed_origins,
                                    ws_path,
                                    handshake_timeout,
                                    ping_interval,
                                    pong_timeout,
                                );
                            });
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
        publisher,
        shutdown,
        accept_thread: Some(accept_thread),
    })
}

fn write_http_503(mut stream: TcpStream) {
    let _ = stream.set_nonblocking(true);
    let _ = std::io::Write::write(
        &mut stream,
        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    );
}

enum ParsedHost<'a> {
    Ip(IpAddr),
    Name(&'a str),
}

impl ParsedHost<'_> {
    fn eq_host(&self, other: &ParsedHost<'_>) -> bool {
        match (self, other) {
            (ParsedHost::Ip(a), ParsedHost::Ip(b)) => a == b,
            (ParsedHost::Name(a), ParsedHost::Name(b)) => a.eq_ignore_ascii_case(b),
            _ => false,
        }
    }
}

fn parse_authority(rest: &str, default_port: u16) -> Option<(ParsedHost<'_>, u16)> {
    if rest.is_empty()
        || rest.bytes().any(|b| {
            b.is_ascii_control()
                || b.is_ascii_whitespace()
                || matches!(b, b'/' | b'?' | b'#' | b'@' | b'\\' | b',')
        })
    {
        return None;
    }
    if let Some(after_bracket) = rest.strip_prefix('[') {
        let end = after_bracket.find(']')?;
        let ipv6_str = &after_bracket[..end];
        let ipv6 = ipv6_str.parse::<Ipv6Addr>().ok()?;
        if ipv6.segments()[..6] == [0, 0, 0, 0, 0, 0xffff] {
            return None;
        }
        let tail = &after_bracket[end + 1..];
        let port = if tail.is_empty() {
            default_port
        } else {
            let port_str = tail.strip_prefix(':')?;
            if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            port_str.parse::<u16>().ok()?
        };
        return Some((ParsedHost::Ip(IpAddr::V6(ipv6)), port));
    }
    let (host, port) = if let Some((host, port_str)) = rest.split_once(':') {
        if host.is_empty() || port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        (host, port_str.parse::<u16>().ok()?)
    } else {
        (rest, default_port)
    };
    if let Ok(ip) = host.parse::<IpAddr>() {
        if matches!(ip, IpAddr::V6(_)) {
            return None;
        }
        Some((ParsedHost::Ip(ip), port))
    } else {
        Some((ParsedHost::Name(host), port))
    }
}

fn parse_origin_authority(raw: &str) -> Option<(&'static str, ParsedHost<'_>, u16)> {
    if raw.is_empty() || raw.eq_ignore_ascii_case("null") {
        return None;
    }
    let bytes = raw.as_bytes();
    let (scheme, rest, default_port) =
        if bytes.get(..7).is_some_and(|p| p.eq_ignore_ascii_case(b"http://")) {
            ("http", &raw[7..], 80)
        } else if bytes.get(..8).is_some_and(|p| p.eq_ignore_ascii_case(b"https://")) {
            ("https", &raw[8..], 443)
        } else {
            return None;
        };
    let (host, port) = parse_authority(rest, default_port)?;
    Some((scheme, host, port))
}

pub fn is_valid_allowed_origin(raw: &str) -> bool {
    parse_origin_authority(raw).is_some()
}

pub fn is_allowed_ws_origin(origin: Option<&str>, host: Option<&str>) -> bool {
    let Some(host) = host else {
        return false;
    };
    let Some((req_host, req_port)) = parse_authority(host.trim(), 80) else {
        return false;
    };
    let Some(origin) = origin else {
        return true;
    };
    let Some((scheme, origin_host, origin_port)) = parse_origin_authority(origin) else {
        return false;
    };
    scheme == "http" && origin_host.eq_host(&req_host) && origin_port == req_port
}

fn has_explicit_port(authority: &str) -> bool {
    if let Some(after_bracket) = authority.strip_prefix('[') {
        after_bracket
            .find(']')
            .is_some_and(|end| after_bracket[end + 1..].starts_with(':'))
    } else {
        authority.contains(':')
    }
}

fn is_loopback_parsed_host(host: &ParsedHost<'_>, bound_ip: IpAddr) -> bool {
    match host {
        ParsedHost::Name(name) => name.eq_ignore_ascii_case("localhost"),
        ParsedHost::Ip(ip) => {
            *ip == bound_ip
                || *ip == IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
                || *ip == IpAddr::V6(Ipv6Addr::LOCALHOST)
        }
    }
}

fn is_bound_host(req_host: &ParsedHost<'_>, req_port: u16, bound_addr: SocketAddr) -> bool {
    if req_port != bound_addr.port() {
        return false;
    }
    let bound_ip = bound_addr.ip();
    if bound_ip.is_loopback() || bound_ip.is_unspecified() {
        is_loopback_parsed_host(req_host, bound_ip)
    } else {
        matches!(req_host, ParsedHost::Ip(ip) if *ip == bound_ip)
    }
}

fn matches_allowed_origin_host(
    req_host: &ParsedHost<'_>,
    req_port: u16,
    explicit_port: bool,
    allowed_origin: &str,
) -> bool {
    parse_origin_authority(allowed_origin).is_some_and(|(scheme, allowed_host, allowed_port)| {
        req_host.eq_host(&allowed_host)
            && (req_port == allowed_port
                || (scheme == "https" && allowed_port == 443 && !explicit_port))
    })
}

pub fn is_allowed_ws_origin_headers(
    host_headers: &[&str],
    origin_headers: &[&str],
    bound_addr: SocketAddr,
    allowed_origins: &[String],
) -> bool {
    if host_headers.len() != 1 || origin_headers.len() > 1 {
        return false;
    }
    let host_trimmed = host_headers[0].trim();
    let Some((req_host, req_port)) = parse_authority(host_trimmed, 80) else {
        return false;
    };
    let explicit_port = has_explicit_port(host_trimmed);
    let bound_ok = is_bound_host(&req_host, req_port, bound_addr);

    let Some(raw) = origin_headers.first().copied() else {
        return bound_ok
            || allowed_origins
                .iter()
                .any(|a| matches_allowed_origin_host(&req_host, req_port, explicit_port, a));
    };
    let Some((origin_scheme, origin_host, origin_port)) = parse_origin_authority(raw) else {
        return false;
    };

    let branch_a = allowed_origins.iter().any(|allowed| {
        parse_origin_authority(allowed).is_some_and(|(a_scheme, a_host, a_port)| {
            a_scheme == origin_scheme
                && a_host.eq_host(&origin_host)
                && a_port == origin_port
                && (bound_ok
                    || matches_allowed_origin_host(&req_host, req_port, explicit_port, allowed))
        })
    });
    if branch_a {
        return true;
    }

    bound_ok
        && origin_scheme == "http"
        && origin_host.eq_host(&req_host)
        && origin_port == req_port
}

fn is_allowed_ws_origin_map(
    headers: &tungstenite::http::HeaderMap,
    bound_addr: SocketAddr,
    allowed_origins: &[String],
) -> bool {
    let mut host_headers = Vec::new();
    for h in headers.get_all(tungstenite::http::header::HOST).iter() {
        let Ok(s) = h.to_str() else {
            return false;
        };
        host_headers.push(s);
    }
    let mut origin_headers = Vec::new();
    for o in headers.get_all(tungstenite::http::header::ORIGIN).iter() {
        let Ok(s) = o.to_str() else {
            return false;
        };
        origin_headers.push(s);
    }
    is_allowed_ws_origin_headers(&host_headers, &origin_headers, bound_addr, allowed_origins)
}

fn is_widget_mode_query(query: Option<&str>) -> bool {
    let Some(query) = query else {
        return false;
    };
    let mut widgets = false;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k == "mode" {
            widgets = v == "widgets";
        }
    }
    widgets
}

struct ClientRegistrationGuard {
    state: Arc<Mutex<ServerState>>,
    client_id: u64,
}

impl Drop for ClientRegistrationGuard {
    fn drop(&mut self) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unregister_client(self.client_id);
    }
}

fn close_with_code<S: std::io::Read + std::io::Write>(
    socket: &mut tungstenite::WebSocket<S>,
    code: CloseCode,
    reason: &'static str,
) {
    let _ = socket.close(Some(CloseFrame {
        code,
        reason: reason.into(),
    }));
    let _ = socket.flush();
}

fn close_protocol<S: std::io::Read + std::io::Write>(
    socket: &mut tungstenite::WebSocket<S>,
    reason: &'static str,
) {
    close_with_code(socket, CloseCode::Protocol, reason);
}

fn drain_pending_frames<S: std::io::Read + std::io::Write>(
    rx: &mpsc::Receiver<Vec<u8>>,
    queued_bytes: &AtomicUsize,
    slow_consumer: &AtomicBool,
    socket: &mut tungstenite::WebSocket<S>,
) -> bool {
    loop {
        match rx.try_recv() {
            Ok(frame) => {
                queued_bytes.fetch_sub(frame.len(), Ordering::AcqRel);
                if socket.send(Message::Binary(frame.into())).is_err() {
                    return false;
                }
            }
            Err(mpsc::TryRecvError::Empty) => return true,
            Err(mpsc::TryRecvError::Disconnected) => {
                if slow_consumer.load(Ordering::Acquire) {
                    close_with_code(socket, CloseCode::Policy, "Slow consumer");
                } else {
                    let _ = socket.close(None);
                    let _ = socket.flush();
                }
                return false;
            }
        }
    }
}

struct DeadlineStream {
    stream: TcpStream,
    deadline: Option<Instant>,
}

impl DeadlineStream {
    fn new(stream: TcpStream, deadline: Instant) -> Self {
        Self {
            stream,
            deadline: Some(deadline),
        }
    }

    fn clear_deadline(&mut self) {
        self.deadline = None;
    }

    fn remaining_timeout(&self) -> std::io::Result<Option<Duration>> {
        let Some(deadline) = self.deadline else {
            return Ok(None);
        };
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(std::io::Error::new(
                ErrorKind::TimedOut,
                "HTTP upgrade header deadline exceeded",
            ));
        };
        if remaining.is_zero() {
            return Err(std::io::Error::new(
                ErrorKind::TimedOut,
                "HTTP upgrade header deadline exceeded",
            ));
        }
        Ok(Some(remaining.max(Duration::from_millis(1))))
    }
}

impl std::io::Read for DeadlineStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if let Some(remaining) = self.remaining_timeout()? {
            let _ = self.stream.set_read_timeout(Some(remaining));
        }
        self.stream.read(buf)
    }
}

impl std::io::Write for DeadlineStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Some(remaining) = self.remaining_timeout()? {
            let _ = self.stream.set_write_timeout(Some(remaining));
        }
        self.stream.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.stream.flush()
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_client<F>(
    stream: TcpStream,
    bound_addr: SocketAddr,
    pending_slot: ActiveConnGuard,
    active_conns: Arc<AtomicUsize>,
    max_clients: usize,
    state: Arc<Mutex<ServerState>>,
    shutdown: Arc<AtomicBool>,
    handler: Arc<F>,
    publisher: StateHandle,
    allowed_origins: Arc<Vec<String>>,
    ws_path: Arc<String>,
    handshake_timeout: Duration,
    ping_interval: Duration,
    pong_timeout: Duration,
) where
    F: Fn(&CommandInvocation, &StateHandle) -> CommandResult + Send + Sync + 'static,
{
    let mut pending_slot = Some(pending_slot);
    let mut active_slot: Option<ActiveConnGuard> = None;
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(handshake_timeout));
    let _ = stream.set_write_timeout(Some(handshake_timeout));
    let upgrade_deadline = Instant::now() + handshake_timeout;
    let deadline_stream = DeadlineStream::new(stream, upgrade_deadline);

    let ws_cfg = WebSocketConfig::default()
        .max_message_size(Some(ws::MAX_FRAME_BYTES))
        .max_frame_size(Some(ws::MAX_FRAME_BYTES));
    let mut widget_mode = false;
    let Ok(mut socket) = tungstenite::accept_hdr_with_config(
        deadline_stream,
        |req: &tungstenite::handshake::server::Request,
         resp: tungstenite::handshake::server::Response| {
            if req.uri().path() != ws_path.as_str() {
                let err_resp = tungstenite::http::Response::builder()
                    .status(tungstenite::http::StatusCode::NOT_FOUND)
                    .header("Connection", "close")
                    .body(Some("Not Found".to_string()))
                    .expect("valid 404 response");
                return Err(err_resp);
            }
            if !is_allowed_ws_origin_map(req.headers(), bound_addr, &allowed_origins) {
                let err_resp = tungstenite::http::Response::builder()
                    .status(tungstenite::http::StatusCode::FORBIDDEN)
                    .header("Connection", "close")
                    .body(Some("Forbidden origin".to_string()))
                    .expect("valid 403 response");
                return Err(err_resp);
            }
            let Some(slot) = ActiveConnGuard::try_acquire(&active_conns, max_clients) else {
                let err_resp = tungstenite::http::Response::builder()
                    .status(tungstenite::http::StatusCode::SERVICE_UNAVAILABLE)
                    .header("Connection", "close")
                    .body(Some("Service Unavailable".to_string()))
                    .expect("valid 503 response");
                return Err(err_resp);
            };
            active_slot = Some(slot);
            widget_mode = is_widget_mode_query(req.uri().query());
            Ok(resp)
        },
        Some(ws_cfg),
    ) else {
        return;
    };
    drop(pending_slot.take());
    let _active_slot = active_slot;
    socket.get_mut().clear_deadline();
    let _ = socket
        .get_ref()
        .stream
        .set_read_timeout(Some(Duration::from_millis(WS_READ_TIMEOUT_MS)));
    let _ = socket
        .get_ref()
        .stream
        .set_write_timeout(Some(handshake_timeout));

    let (client_id, rx, queued_bytes, slow_consumer, provider_id, published_surfaces, initial) = {
        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
        let Some((id, rx, queued_bytes, slow_consumer)) = guard.register_client() else {
            close_protocol(&mut socket, "max websocket clients reached");
            return;
        };
        let provider_id = guard.manifest.provider_id.clone();
        let published_surfaces = Arc::clone(&guard.published_surfaces);
        let initial = match guard.initial_frames(!widget_mode) {
            Ok(f) => f,
            Err(_) => {
                guard.unregister_client(id);
                return;
            }
        };
        (
            id,
            rx,
            queued_bytes,
            slow_consumer,
            provider_id,
            published_surfaces,
            initial,
        )
    };
    let _reg_guard = ClientRegistrationGuard {
        state: Arc::clone(&state),
        client_id,
    };

    for frame in initial {
        if shutdown.load(Ordering::Acquire) {
            return;
        }
        if socket.send(Message::Binary(frame.into())).is_err() {
            return;
        }
    }

    let now = Instant::now();
    let mut last_activity = now;
    let mut last_ping = now;
    let mut awaiting_pong_since: Option<Instant> = None;

    'ws_loop: while !shutdown.load(Ordering::Acquire) {
        if !drain_pending_frames(&rx, &queued_bytes, &slow_consumer, &mut socket) {
            break 'ws_loop;
        }

        match socket.read() {
            Ok(Message::Binary(bytes)) => {
                last_activity = Instant::now();
                awaiting_pong_since = None;
                let Ok(frame) = ws::decode(&bytes) else {
                    close_protocol(&mut socket, "malformed binary frame");
                    break 'ws_loop;
                };
                let Frame::CommandInvocation { provider_id: frame_pid, payload } = frame else {
                    close_protocol(&mut socket, "unexpected client frame tag");
                    break 'ws_loop;
                };
                if frame_pid != provider_id {
                    close_protocol(&mut socket, "provider_id mismatch");
                    break 'ws_loop;
                }
                let Ok(inv) = wire::decode_invocation(&payload) else {
                    close_protocol(&mut socket, "malformed command invocation");
                    break 'ws_loop;
                };
                let owns_surface = provider_of_surface_key(&inv.surface_key)
                    == Some(provider_id.as_str())
                    && published_surfaces
                        .read()
                        .unwrap_or_else(|e| e.into_inner())
                        .contains(&inv.surface_key);
                let result = if !owns_surface {
                    CommandResult::denied(&inv, Seq::first(), "surface not owned by provider", None)
                } else {
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        handler(&inv, &publisher)
                    })) {
                        Ok(res) => res,
                        Err(_) => {
                            CommandResult::failed(&inv, Seq::first(), "command handler panicked")
                        }
                    }
                };
                match encode_result(&result) {
                    Ok((record_key, res_bytes)) => {
                        match ws::encode(&Frame::AdmitContract {
                            provider_id: provider_id.clone(),
                            schema_name: CommandResult::SCHEMA_NAME.to_string(),
                            record_key,
                            stored_at: now_utc_rfc3339(),
                            payload: res_bytes,
                        }) {
                            Ok(reply_frame) => {
                                // Drain any 0x03 AdmitState frames pushed inside `on_command`
                                // BEFORE sending CommandResult so clients never observe a stale-state flash.
                                if !drain_pending_frames(
                                    &rx,
                                    &queued_bytes,
                                    &slow_consumer,
                                    &mut socket,
                                ) {
                                    break 'ws_loop;
                                }
                                if socket.send(Message::Binary(reply_frame.into())).is_err() {
                                    break 'ws_loop;
                                }
                            }
                            Err(e) => {
                                eprintln!(
                                    "[thing-contract] serve_widget failed to frame CommandResult: {e}"
                                );
                                close_with_code(
                                    &mut socket,
                                    CloseCode::Error,
                                    "failed to encode command result",
                                );
                                break 'ws_loop;
                            }
                        }
                    }
                    Err(e) => {
                        eprintln!(
                            "[thing-contract] serve_widget failed to encode CommandResult: {e}"
                        );
                        close_with_code(
                            &mut socket,
                            CloseCode::Error,
                            "failed to encode command result",
                        );
                        break 'ws_loop;
                    }
                }
            }
            Ok(Message::Ping(p)) => {
                last_activity = Instant::now();
                awaiting_pong_since = None;
                if socket.send(Message::Pong(p)).is_err() {
                    break 'ws_loop;
                }
            }
            Ok(Message::Pong(_)) => {
                last_activity = Instant::now();
                awaiting_pong_since = None;
            }
            Ok(Message::Frame(_)) => {}
            Ok(Message::Text(_)) => {
                close_protocol(&mut socket, "binary frames only");
                break 'ws_loop;
            }
            Ok(Message::Close(_)) => break 'ws_loop,
            Err(tungstenite::Error::Io(ref e))
                if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {}
            Err(_) => break 'ws_loop,
        }

        if let Some(since) = awaiting_pong_since
            && since.elapsed() >= pong_timeout
        {
            let _ = socket
                .get_ref()
                .stream
                .set_write_timeout(Some(Duration::from_millis(100)));
            close_with_code(&mut socket, CloseCode::Away, "Ping timeout");
            break 'ws_loop;
        }

        if last_activity.elapsed() >= ping_interval && last_ping.elapsed() >= ping_interval {
            if socket.send(Message::Ping(Vec::new().into())).is_err() {
                break 'ws_loop;
            }
            let ping_now = Instant::now();
            last_ping = ping_now;
            if awaiting_pong_since.is_none() {
                awaiting_pong_since = Some(ping_now);
            }
        }
    }
}

fn now_utc_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (h, m, s) = (rem / 3_600, (rem % 3_600) / 60, rem % 60);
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

    #[derive(Clone, Debug, PartialEq, DatabaseEntry, Fields)]
    #[cultcache(type = "demo.blob.v1", schema = "demo.blob.v1")]
    struct BigBlob {
        #[cultcache(key = 0, bytes)]
        data: Vec<u8>,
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

        let url = format!("ws://{}/ws", server.local_addr());
        let (mut client, _) = tungstenite::connect(&url).expect("ws connect");
        set_read_timeout(&mut client, Some(Duration::from_secs(2)));

        // 1. Connect receives 0x01 (x2: manifest + HostMetrics) + 0x02 (SurfaceDocument) + 0x03 (manifest + initial state) + 0x05 (MountSurface) ONCE.
        let mut init_frames = Vec::with_capacity(6);
        for _ in 0..6 {
            init_frames.push(read_ws_frame(&mut client));
        }
        assert!(init_frames.iter().any(|f| matches!(f, Frame::SchemaCatalog { schema_name, .. } if schema_name == WIDGET_MANIFEST_SCHEMA)));
        assert!(init_frames.iter().any(|f| matches!(f, Frame::SchemaCatalog { schema_name, .. } if schema_name == HostMetrics::SCHEMA_NAME)));
        assert!(init_frames.iter().any(|f| matches!(f, Frame::AdmitContract { schema_name, record_key, .. } if schema_name == SurfaceDocument::SCHEMA_NAME && record_key == &surface.surface_key())));
        assert!(init_frames.iter().any(|f| matches!(f, Frame::AdmitState { schema_name, record_key, .. } if schema_name == WIDGET_MANIFEST_SCHEMA && record_key == WIDGET_MANIFEST_KEY)));
        assert!(init_frames.iter().any(|f| matches!(f, Frame::AdmitState { schema_name, record_key, .. } if schema_name == HostMetrics::SCHEMA_NAME && record_key == "main")));
        assert!(matches!(
            init_frames.last(),
            Some(Frame::MountSurface { provider_id, surface_key })
                if provider_id == "demo.provider" && surface_key == &surface.surface_key()
        ));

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
            arg: None,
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
    fn serve_widget_connection_guard_and_non_loopback_bind_enforce_security() {
        let surface = Ui::surface("demo.guard", "card", 1, "Guarded").into_provider_surface();
        let manifest = WidgetManifest::new("demo.guard", "Guard")
            .add_card(&surface, WidgetSpan::s1x1())
            .unwrap();

        // Non-loopback bind without connection_guard is refused.
        let unguarded = ServeConfig::new(
            "0.0.0.0:0".parse().unwrap(),
            manifest.clone(),
            vec![surface.clone().into_document()],
        );
        assert!(serve_widget(unguarded, |inv| CommandResult::failed(inv, Seq::first(), "nope")).is_err());

        let cfg = ServeConfig::new(
            "127.0.0.1:0".parse().unwrap(),
            manifest,
            vec![surface.into_document()],
        )
        .with_guard(|_peer| false);

        let server = serve_widget(cfg, |inv| CommandResult::failed(inv, Seq::first(), "nope"))
            .expect("start guarded server");
        let url = format!("ws://{}/ws", server.local_addr());
        let res = tungstenite::connect(&url);
        assert!(res.is_err(), "guard returning false must reject connection");
        server.join();
    }

    #[test]
    fn serve_widget_closes_malformed_client_while_healthy_client_survives() {
        let surface = Ui::surface("demo.close", "card", 1, "Close Test")
            .into_provider_surface();
        let manifest = WidgetManifest::new("demo.close", "Close Test")
            .add_card(&surface, WidgetSpan::s1x1())
            .unwrap();

        let cfg = ServeConfig::new(
            "127.0.0.1:0".parse().unwrap(),
            manifest,
            vec![surface.into_document()],
        );
        let server = serve_widget(cfg, |inv| {
            CommandResult::completed(inv, Seq::first(), None, false, None)
        })
        .expect("start server");
        let url = format!("ws://{}/ws", server.local_addr());

        let (mut bad_client, _) = tungstenite::connect(&url).expect("bad client connect");
        set_read_timeout(&mut bad_client, Some(Duration::from_secs(2)));
        for _ in 0..4 {
            let _ = read_ws_frame(&mut bad_client);
        }

        let (mut healthy_client, _) = tungstenite::connect(&url).expect("healthy client connect");
        set_read_timeout(&mut healthy_client, Some(Duration::from_secs(2)));
        for _ in 0..4 {
            let _ = read_ws_frame(&mut healthy_client);
        }

        // Send malformed unknown-tag binary frame [0xff] from bad_client -> server closes bad_client with Protocol error.
        bad_client.send(Message::Binary(vec![0xff].into())).unwrap();
        match bad_client.read() {
            Ok(Message::Close(Some(cf))) => assert_eq!(cf.code, CloseCode::Protocol),
            Ok(Message::Close(None)) | Err(tungstenite::Error::ConnectionClosed) => {}
            other => panic!("expected bad_client close on [0xff], got {other:?}"),
        }

        // Healthy client still receives state updates!
        let next = HostMetrics { cpu_pct: 55.0, label: "alive".into() };
        assert!(server.push_state("main", &next).unwrap());
        assert!(matches!(
            read_ws_frame(&mut healthy_client),
            Frame::SchemaCatalog { .. }
        ));
        assert!(matches!(
            read_ws_frame(&mut healthy_client),
            Frame::AdmitState { record_key, .. } if record_key == "main"
        ));

        drop(bad_client);
        drop(healthy_client);
        server.join();
    }

    #[test]
    fn push_state_forbids_widget_manifest_and_keeps_caches_unpoisoned_on_encode_failure() {
        let surface = Ui::surface("demo.atomic", "card", 1, "Atomic").into_provider_surface();
        let manifest = WidgetManifest::new("demo.atomic", "Atomic")
            .add_card(&surface, WidgetSpan::s1x1())
            .unwrap();

        assert!(
            ServeConfig::new(
                "127.0.0.1:0".parse().unwrap(),
                manifest.clone(),
                vec![surface.clone().into_document()],
            )
            .with_state(WIDGET_MANIFEST_KEY, &manifest)
            .is_err()
        );

        let server = serve_widget(
            ServeConfig::new(
                "127.0.0.1:0".parse().unwrap(),
                manifest.clone(),
                vec![surface.into_document()],
            ),
            |inv| CommandResult::completed(inv, Seq::first(), None, false, None),
        )
        .expect("start server");

        // push_state refuses WIDGET_MANIFEST_SCHEMA.
        assert!(server.push_state(WIDGET_MANIFEST_KEY, &manifest).is_err());

        // Oversized BigBlob (> MAX_FRAME_BYTES) fails ws::encode WITHOUT poisoning `schemas` or `last_sent`.
        let too_big = BigBlob { data: vec![0xab; ws::MAX_FRAME_BYTES] };
        assert!(server.push_state("blob1", &too_big).is_err());

        let url = format!("ws://{}/ws", server.local_addr());
        let (mut client, _) = tungstenite::connect(&url).expect("connect");
        set_read_timeout(&mut client, Some(Duration::from_secs(2)));
        // Only manifest schema, surface contract, manifest state, and MountSurface (4 frames) — zero BigBlob schema/state leaked!
        for _ in 0..4 {
            let _ = read_ws_frame(&mut client);
        }

        // Subsequent valid BigBlob push MUST emit 0x01 SchemaCatalog + 0x03 AdmitState!
        let small = BigBlob { data: vec![1, 2, 3] };
        assert!(server.push_state("blob1", &small).unwrap());
        assert!(matches!(
            read_ws_frame(&mut client),
            Frame::SchemaCatalog { schema_name, .. } if schema_name == BigBlob::SCHEMA_NAME
        ));
        assert!(matches!(
            read_ws_frame(&mut client),
            Frame::AdmitState { record_key, .. } if record_key == "blob1"
        ));

        drop(client);
        server.join();
    }

    #[test]
    fn serve_widget_with_state_pushes_updated_state_from_on_command() {
        let host_state = StateRef::<HostMetrics>::new("main");
        let surface = Ui::surface("demo.cmdstate", "card", 1, "Cmd State")
            .command("bump", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .root(col().child(text(host_state.field(HostMetrics::LABEL))))
            .into_provider_surface();
        let manifest = WidgetManifest::new("demo.cmdstate", "Cmd State")
            .add_card(&surface, WidgetSpan::s1x1())
            .unwrap();
        let initial = HostMetrics { cpu_pct: 10.0, label: "initial".into() };
        let cfg = ServeConfig::new(
            "127.0.0.1:0".parse().unwrap(),
            manifest,
            vec![surface.clone().into_document()],
        )
        .with_state("main", &initial)
        .unwrap();

        let server = serve_widget_with_state(cfg, |inv, state| {
            let next = HostMetrics { cpu_pct: 95.0, label: "bumped".into() };
            state.push_state("main", &next).expect("push_state inside on_command");
            CommandResult::completed(inv, Seq::first(), None, false, None)
        })
        .expect("start serve_widget_with_state");

        let url = format!("ws://{}/ws", server.local_addr());
        let (mut client, _) = tungstenite::connect(&url).expect("connect");
        set_read_timeout(&mut client, Some(Duration::from_secs(2)));
        for _ in 0..6 {
            let _ = read_ws_frame(&mut client);
        }

        let inv = CommandInvocation {
            invocation_id: "inv-bump-1".into(),
            surface_key: surface.surface_key(),
            surface_version: Version::try_new(1).unwrap(),
            command: "bump".into(),
            payload: RecordPayload { schema: EMPTY_PAYLOAD_SCHEMA.into(), bytes: vec![] },
            captured: vec![],
            client: "test.client".into(),
            issued_at: now_utc_rfc3339(),
            delegation: None,
            source: "btn".into(),
            items: vec![],
            arg: None,
        };
        let (_, inv_payload) = wire::encode_invocation(&inv).unwrap();
        let inv_bytes = ws::encode(&Frame::CommandInvocation {
            provider_id: "demo.cmdstate".into(),
            payload: inv_payload,
        })
        .unwrap();
        client.send(Message::Binary(inv_bytes.into())).unwrap();

        // Both the pushed AdmitState and CommandResult arrive in strict causal order:
        // 0x03 AdmitState MUST precede CommandResult (0x02 AdmitContract).
        match read_ws_frame(&mut client) {
            Frame::AdmitState { record_key, payload, .. } if record_key == "main" => {
                let decoded: HostMetrics = decode_payload(&payload).unwrap();
                assert_eq!(decoded.label, "bumped");
                assert_eq!(decoded.cpu_pct, 95.0);
            }
            other => panic!("expected 0x03 AdmitState BEFORE CommandResult, got {other:?}"),
        }
        match read_ws_frame(&mut client) {
            Frame::AdmitContract { schema_name, .. }
                if schema_name == CommandResult::SCHEMA_NAME => {}
            other => panic!("expected CommandResult AFTER AdmitState, got {other:?}"),
        }
        drop(client);
        server.join();
    }

    #[test]
    fn rejects_unpublished_same_provider_surface_key_without_invoking_handler() {
        let surface = Ui::surface("demo.unpub", "card", 1, "Published Card")
            .command("act", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .root(col().child(text("ok")))
            .into_provider_surface();
        let manifest = WidgetManifest::new("demo.unpub", "Unpublished Test")
            .add_card(&surface, WidgetSpan::s1x1())
            .unwrap();
        let cfg = ServeConfig::new(
            "127.0.0.1:0".parse().unwrap(),
            manifest,
            vec![surface.into_document()],
        );
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_cb = Arc::clone(&calls);
        let server = serve_widget(cfg, move |inv| {
            calls_cb.fetch_add(1, Ordering::Relaxed);
            CommandResult::completed(inv, Seq::first(), None, false, None)
        })
        .expect("start serve_widget");

        let url = format!("ws://{}/ws", server.local_addr());
        let (mut client, _) = tungstenite::connect(&url).expect("connect");
        set_read_timeout(&mut client, Some(Duration::from_secs(2)));
        for _ in 0..4 {
            let _ = read_ws_frame(&mut client);
        }

        let inv = CommandInvocation {
            invocation_id: "inv-unpub-1".into(),
            surface_key: "thing:surface:demo.unpub.secret".into(),
            surface_version: Version::try_new(1).unwrap(),
            command: "act".into(),
            payload: RecordPayload { schema: EMPTY_PAYLOAD_SCHEMA.into(), bytes: vec![] },
            captured: vec![],
            client: "test.client".into(),
            issued_at: now_utc_rfc3339(),
            delegation: None,
            source: "btn".into(),
            items: vec![],
            arg: None,
        };
        let (_, inv_payload) = wire::encode_invocation(&inv).unwrap();
        let inv_bytes = ws::encode(&Frame::CommandInvocation {
            provider_id: "demo.unpub".into(),
            payload: inv_payload,
        })
        .unwrap();
        client.send(Message::Binary(inv_bytes.into())).unwrap();

        match read_ws_frame(&mut client) {
            Frame::AdmitContract { schema_name, payload, .. }
                if schema_name == CommandResult::SCHEMA_NAME =>
            {
                let res = wire::decode_result(&payload).unwrap();
                assert_eq!(res.invocation_id(), "inv-unpub-1");
                assert!(matches!(res.outcome(), Outcome::Denied(_)));
            }
            other => panic!("expected CommandResult::Denied, got {other:?}"),
        }
        assert_eq!(calls.load(Ordering::Relaxed), 0, "handler must not run for unpublished surface");
        drop(client);
        server.join();
    }

    fn raw_ws_upgrade_status_path(
        addr: SocketAddr,
        path: &str,
        host_header: Option<&str>,
        origin_headers: &[&str],
    ) -> String {
        use std::io::{Read, Write};
        let mut tcp = TcpStream::connect(addr).expect("tcp connect");
        tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut req = format!(
            "GET {path} HTTP/1.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n"
        );
        if let Some(host) = host_header {
            req.push_str(&format!("Host: {host}\r\n"));
        }
        for origin in origin_headers {
            req.push_str(&format!("Origin: {origin}\r\n"));
        }
        req.push_str("\r\n");
        tcp.write_all(req.as_bytes()).unwrap();
        let mut buf = [0u8; 1024];
        let mut acc = Vec::new();
        loop {
            let n = tcp.read(&mut buf).expect("read http status");
            assert!(n > 0, "EOF before HTTP response line");
            acc.extend_from_slice(&buf[..n]);
            if let Some(pos) = acc.windows(2).position(|w| w == b"\r\n") {
                return String::from_utf8_lossy(&acc[..pos]).into_owned();
            }
        }
    }

    fn raw_ws_upgrade_status(addr: SocketAddr, origin_headers: &[&str]) -> String {
        let host = addr.to_string();
        raw_ws_upgrade_status_path(addr, "/ws", Some(&host), origin_headers)
    }

    #[test]
    fn serve_widget_enforces_cswsh_origin_policy() {
        let surface = Ui::surface("demo.origin", "card", 1, "Origin").into_provider_surface();
        let manifest = WidgetManifest::new("demo.origin", "Origin")
            .add_card(&surface, WidgetSpan::s1x1())
            .unwrap();

        let default_server = serve_widget(
            ServeConfig::new(
                "127.0.0.1:0".parse().unwrap(),
                manifest.clone(),
                vec![surface.clone().into_document()],
            ),
            |inv| CommandResult::completed(inv, Seq::first(), None, false, None),
        )
        .expect("start default origin server");

        let addr = default_server.local_addr();
        let same_host_origin = format!("http://{addr}");
        let same_host_https = format!("https://{addr}");
        assert!(raw_ws_upgrade_status(addr, &["https://evil.example"]).starts_with("HTTP/1.1 403"));
        assert!(
            raw_ws_upgrade_status(addr, &["http://localhost.evil.com"]).starts_with("HTTP/1.1 403")
        );
        assert!(
            raw_ws_upgrade_status(addr, &["http://127.0.0.1.evil.com"])
                .starts_with("HTTP/1.1 403")
        );
        assert!(
            raw_ws_upgrade_status(addr, &["http://user@localhost:3000"]).starts_with("HTTP/1.1 403")
        );
        assert!(raw_ws_upgrade_status(addr, &["null"]).starts_with("HTTP/1.1 403"));
        assert!(raw_ws_upgrade_status(addr, &[""]).starts_with("HTTP/1.1 403"));
        assert!(
            raw_ws_upgrade_status(addr, &["ws://localhost:3000"]).starts_with("HTTP/1.1 403")
        );
        assert!(raw_ws_upgrade_status(addr, &["file://"]).starts_with("HTTP/1.1 403"));
        assert!(
            raw_ws_upgrade_status(addr, &[&same_host_origin, &same_host_origin])
                .starts_with("HTTP/1.1 403")
        );
        // Cross-port / cross-host loopback and scheme mismatch are REJECTED (403) by default.
        assert!(
            raw_ws_upgrade_status(addr, &["http://localhost:9999"]).starts_with("HTTP/1.1 403")
        );
        assert!(
            raw_ws_upgrade_status(addr, &["http://127.0.0.1:5173"]).starts_with("HTTP/1.1 403")
        );
        assert!(raw_ws_upgrade_status(addr, &["http://[::1]:3000"]).starts_with("HTTP/1.1 403"));
        assert!(raw_ws_upgrade_status(addr, &[&same_host_https]).starts_with("HTTP/1.1 403"));
        assert!(
            raw_ws_upgrade_status_path(
                addr,
                "/ws",
                Some("[::ffff:127.0.0.1]:8080"),
                &["http://[::ffff:127.0.0.1]:8080"],
            )
            .starts_with("HTTP/1.1 403")
        );
        // DNS rebinding (`Host: evil.com:PORT` paired with `Origin: http://evil.com:PORT` or absent Origin)
        // and wrong-port / missing Host headers are rejected with 403.
        let evil_host = format!("evil.com:{}", addr.port());
        let evil_origin = format!("http://{evil_host}");
        assert!(
            raw_ws_upgrade_status_path(addr, "/ws", Some(&evil_host), &[&evil_origin])
                .starts_with("HTTP/1.1 403")
        );
        assert!(
            raw_ws_upgrade_status_path(addr, "/ws", Some(&evil_host), &[])
                .starts_with("HTTP/1.1 403")
        );
        assert!(
            raw_ws_upgrade_status_path(addr, "/ws", None, &[])
                .starts_with("HTTP/1.1 403")
        );
        assert!(
            raw_ws_upgrade_status_path(addr, "/ws", Some("localhost"), &["http://localhost:80"])
                .starts_with("HTTP/1.1 403")
        );
        // Loopback Host aliases (`localhost`, `[::1]`) at the bound port are allowed.
        let localhost_host = format!("localhost:{}", addr.port());
        let localhost_origin = format!("http://{localhost_host}");
        assert!(
            raw_ws_upgrade_status_path(addr, "/ws", Some(&localhost_host), &[&localhost_origin])
                .starts_with("HTTP/1.1 101")
        );
        let ipv6_host = format!("[::1]:{}", addr.port());
        let ipv6_origin = format!("http://{ipv6_host}");
        assert!(
            raw_ws_upgrade_status_path(addr, "/ws", Some(&ipv6_host), &[&ipv6_origin])
                .starts_with("HTTP/1.1 101")
        );
        // Same-Host Origin and absent Origin are allowed.
        assert!(raw_ws_upgrade_status(addr, &[&same_host_origin]).starts_with("HTTP/1.1 101"));
        assert!(raw_ws_upgrade_status(addr, &[]).starts_with("HTTP/1.1 101"));
        default_server.join();

        let custom_server = serve_widget(
            ServeConfig::new(
                "127.0.0.1:0".parse().unwrap(),
                manifest,
                vec![surface.into_document()],
            )
            .allowed_origins(vec![
                "https://trusted.example".into(),
                "https://port8443.example:8443".into(),
                "http://localhost:5173".into(),
                "http://localhost:80".into(),
            ]),
            |inv| CommandResult::completed(inv, Seq::first(), None, false, None),
        )
        .expect("start custom origin server");
        let custom_addr = custom_server.local_addr();
        let custom_same_host = format!("http://{custom_addr}");
        assert!(
            raw_ws_upgrade_status_path(custom_addr, "/ws", Some("localhost"), &["http://localhost:80"])
                .starts_with("HTTP/1.1 101")
        );
        assert!(
            raw_ws_upgrade_status_path(custom_addr, "/ws", Some("trusted.example"), &["https://trusted.example"])
                .starts_with("HTTP/1.1 101")
        );
        // Prevent https:// -> http:// downgrade and implicit :80 bypass on :8443 allowed origins.
        assert!(
            raw_ws_upgrade_status_path(custom_addr, "/ws", Some("trusted.example"), &["http://trusted.example"])
                .starts_with("HTTP/1.1 403")
        );
        let trusted_bound = format!("trusted.example:{}", custom_addr.port());
        let trusted_bound_origin = format!("http://{trusted_bound}");
        assert!(
            raw_ws_upgrade_status_path(custom_addr, "/ws", Some(&trusted_bound), &[&trusted_bound_origin])
                .starts_with("HTTP/1.1 403")
        );
        assert!(
            raw_ws_upgrade_status_path(custom_addr, "/ws", Some("port8443.example"), &[])
                .starts_with("HTTP/1.1 403")
        );
        assert!(
            raw_ws_upgrade_status_path(custom_addr, "/ws", Some("port8443.example"), &["http://port8443.example"])
                .starts_with("HTTP/1.1 403")
        );
        assert!(
            raw_ws_upgrade_status_path(custom_addr, "/ws", Some("port8443.example:8443"), &["https://port8443.example:8443"])
                .starts_with("HTTP/1.1 101")
        );
        assert!(
            raw_ws_upgrade_status(custom_addr, &["https://trusted.example"])
                .starts_with("HTTP/1.1 101")
        );
        assert!(
            raw_ws_upgrade_status(custom_addr, &["http://localhost:5173"])
                .starts_with("HTTP/1.1 101")
        );
        assert!(
            raw_ws_upgrade_status(custom_addr, &[&custom_same_host]).starts_with("HTTP/1.1 101")
        );
        assert!(
            raw_ws_upgrade_status(custom_addr, &["http://localhost:9999"])
                .starts_with("HTTP/1.1 403")
        );
        assert!(
            raw_ws_upgrade_status(custom_addr, &["https://evil.example"])
                .starts_with("HTTP/1.1 403")
        );
        assert!(raw_ws_upgrade_status(custom_addr, &[]).starts_with("HTTP/1.1 101"));
        custom_server.join();
    }

    #[test]
    fn serve_widget_enforces_exact_ws_path_and_concurrent_commands() {
        let surface = Ui::surface("demo.path", "card", 1, "Path")
            .command("work", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .into_provider_surface();
        let manifest = WidgetManifest::new("demo.path", "Path")
            .add_card(&surface, WidgetSpan::s1x1())
            .unwrap();

        assert!(
            serve_widget(
                ServeConfig::new(
                    "127.0.0.1:0".parse().unwrap(),
                    manifest.clone(),
                    vec![surface.clone().into_document()],
                )
                .ws_path("no-slash"),
                |inv| CommandResult::completed(inv, Seq::first(), None, false, None),
            )
            .is_err()
        );

        let default_srv = serve_widget(
            ServeConfig::new(
                "127.0.0.1:0".parse().unwrap(),
                manifest.clone(),
                vec![surface.clone().into_document()],
            ),
            |inv| CommandResult::completed(inv, Seq::first(), None, false, None),
        )
        .expect("start default /ws server");
        let addr = default_srv.local_addr();
        let host = addr.to_string();
        assert!(raw_ws_upgrade_status_path(addr, "/", Some(&host), &[]).starts_with("HTTP/1.1 404"));
        assert!(
            raw_ws_upgrade_status_path(addr, "/ws/extra", Some(&host), &[])
                .starts_with("HTTP/1.1 404")
        );
        assert!(
            raw_ws_upgrade_status_path(addr, "/ws-evil", Some(&host), &[])
                .starts_with("HTTP/1.1 404")
        );
        assert!(raw_ws_upgrade_status_path(addr, "/ws", Some(&host), &[]).starts_with("HTTP/1.1 101"));
        default_srv.join();

        let (entered_tx, entered_rx) = mpsc::channel();
        let release = Arc::new(AtomicBool::new(false));
        let release_cb = Arc::clone(&release);
        let custom_srv = serve_widget(
            ServeConfig::new(
                "127.0.0.1:0".parse().unwrap(),
                manifest,
                vec![surface.clone().into_document()],
            )
            .ws_path("/custom"),
            move |inv| {
                if inv.invocation_id == "inv-slow" {
                    let _ = entered_tx.send(());
                    while !release_cb.load(Ordering::Acquire) {
                        thread::sleep(Duration::from_millis(5));
                    }
                }
                CommandResult::completed(inv, Seq::first(), None, false, None)
            },
        )
        .expect("start custom /custom server");
        let caddr = custom_srv.local_addr();
        let chost = caddr.to_string();
        assert!(
            raw_ws_upgrade_status_path(caddr, "/ws", Some(&chost), &[]).starts_with("HTTP/1.1 404")
        );
        assert!(
            raw_ws_upgrade_status_path(caddr, "/custom", Some(&chost), &[])
                .starts_with("HTTP/1.1 101")
        );

        // Two concurrent clients: fast command completes while slow command is in-flight.
        let url = format!("ws://{caddr}/custom");
        let (mut c_slow, _) = tungstenite::connect(&url).expect("connect slow");
        let (mut c_fast, _) = tungstenite::connect(&url).expect("connect fast");
        set_read_timeout(&mut c_slow, Some(Duration::from_secs(2)));
        set_read_timeout(&mut c_fast, Some(Duration::from_secs(2)));
        for _ in 0..4 {
            let _ = read_ws_frame(&mut c_slow);
            let _ = read_ws_frame(&mut c_fast);
        }
        let make_inv = |id: &str| {
            let inv = CommandInvocation {
                invocation_id: id.into(),
                surface_key: surface.surface_key(),
                surface_version: Version::try_new(1).unwrap(),
                command: "work".into(),
                payload: RecordPayload { schema: EMPTY_PAYLOAD_SCHEMA.into(), bytes: vec![] },
                captured: vec![],
                client: "test".into(),
                issued_at: now_utc_rfc3339(),
                delegation: None,
                source: "btn".into(),
                items: vec![],
                arg: None,
            };
            let (_, payload) = wire::encode_invocation(&inv).unwrap();
            ws::encode(&Frame::CommandInvocation {
                provider_id: "demo.path".into(),
                payload,
            })
            .unwrap()
        };
        c_slow.send(Message::Binary(make_inv("inv-slow").into())).unwrap();
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        c_fast.send(Message::Binary(make_inv("inv-fast").into())).unwrap();
        match read_ws_frame(&mut c_fast) {
            Frame::AdmitContract { schema_name, payload, .. }
                if schema_name == CommandResult::SCHEMA_NAME =>
            {
                let res = wire::decode_result(&payload).unwrap();
                assert_eq!(res.invocation_id(), "inv-fast");
            }
            other => panic!("expected fast CommandResult while slow is blocked, got {other:?}"),
        }

        release.store(true, Ordering::Release);
        match read_ws_frame(&mut c_slow) {
            Frame::AdmitContract { schema_name, payload, .. }
                if schema_name == CommandResult::SCHEMA_NAME =>
            {
                let res = wire::decode_result(&payload).unwrap();
                assert_eq!(res.invocation_id(), "inv-slow");
            }
            other => panic!("expected slow CommandResult after release, got {other:?}"),
        }

        drop(c_slow);
        drop(c_fast);
        custom_srv.join();
    }

    #[test]
    fn empty_surfaces_denies_all_invocations() {
        let manifest = WidgetManifest::new("demo.empty", "Empty");
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_cb = Arc::clone(&calls);
        let server = serve_widget(
            ServeConfig::new("127.0.0.1:0".parse().unwrap(), manifest, vec![]),
            move |inv| {
                calls_cb.fetch_add(1, Ordering::Relaxed);
                CommandResult::completed(inv, Seq::first(), None, false, None)
            },
        )
        .expect("start empty-surface server");

        let url = format!("ws://{}/ws", server.local_addr());
        let (mut client, _) = tungstenite::connect(&url).expect("connect");
        set_read_timeout(&mut client, Some(Duration::from_secs(2)));
        for _ in 0..2 {
            let _ = read_ws_frame(&mut client);
        }

        let inv = CommandInvocation {
            invocation_id: "inv-empty-1".into(),
            surface_key: "thing:surface:demo.empty.any".into(),
            surface_version: Version::try_new(1).unwrap(),
            command: "act".into(),
            payload: RecordPayload { schema: EMPTY_PAYLOAD_SCHEMA.into(), bytes: vec![] },
            captured: vec![],
            client: "test.client".into(),
            issued_at: now_utc_rfc3339(),
            delegation: None,
            source: "btn".into(),
            items: vec![],
            arg: None,
        };
        let (_, inv_payload) = wire::encode_invocation(&inv).unwrap();
        let inv_bytes = ws::encode(&Frame::CommandInvocation {
            provider_id: "demo.empty".into(),
            payload: inv_payload,
        })
        .unwrap();
        client.send(Message::Binary(inv_bytes.into())).unwrap();

        match read_ws_frame(&mut client) {
            Frame::AdmitContract { schema_name, payload, .. }
                if schema_name == CommandResult::SCHEMA_NAME =>
            {
                let res = wire::decode_result(&payload).unwrap();
                assert!(matches!(res.outcome(), Outcome::Denied(_)));
            }
            other => panic!("expected CommandResult::Denied, got {other:?}"),
        }
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        drop(client);
        server.join();
    }

    #[test]
    fn serve_widget_max_clients_returns_http_503_and_recovers_slot() {
        let surface = Ui::surface("demo.cap", "card", 1, "Cap").into_provider_surface();
        let manifest = WidgetManifest::new("demo.cap", "Cap")
            .add_card(&surface, WidgetSpan::s1x1())
            .unwrap();

        assert!(
            serve_widget(
                ServeConfig::new(
                    "127.0.0.1:0".parse().unwrap(),
                    manifest.clone(),
                    vec![surface.clone().into_document()],
                )
                .max_clients(0),
                |inv| CommandResult::completed(inv, Seq::first(), None, false, None),
            )
            .is_err()
        );

        let server = serve_widget(
            ServeConfig::new(
                "127.0.0.1:0".parse().unwrap(),
                manifest,
                vec![surface.into_document()],
            )
            .max_clients(2),
            |inv| CommandResult::completed(inv, Seq::first(), None, false, None),
        )
        .expect("start capped server");

        let addr = server.local_addr();
        let url = format!("ws://{addr}/ws");
        let (mut c1, _) = tungstenite::connect(&url).expect("c1 connect");
        let (mut c2, _) = tungstenite::connect(&url).expect("c2 connect");
        set_read_timeout(&mut c1, Some(Duration::from_secs(2)));
        set_read_timeout(&mut c2, Some(Duration::from_secs(2)));
        for _ in 0..4 {
            let _ = read_ws_frame(&mut c1);
            let _ = read_ws_frame(&mut c2);
        }

        // 3rd client receives HTTP 503 Service Unavailable cleanly before close
        assert!(raw_ws_upgrade_status(addr, &[]).starts_with("HTTP/1.1 503"));

        // Closing one client frees a slot for a subsequent client
        drop(c1);
        let mut recovered = false;
        for _ in 0..20 {
            if raw_ws_upgrade_status(addr, &[]).starts_with("HTTP/1.1 101") {
                recovered = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(recovered, "closing one client must recover max_clients slot");

        drop(c2);
        server.join();
    }

    #[test]
    fn serve_widget_with_composition_publishes_composition_contract() {
        use crate::authoring::param;
        use crate::{ArgValue, CompositionRef, ParamKind, TextArg};

        let comp = Ui::composition("demo.comp", "badge", 1)
            .param("label", ParamKind::Text)
            .body(col().child(text(param("label"))))
            .build();

        let comp_ref = CompositionRef {
            publisher: comp.publisher.clone(),
            name: comp.name.clone(),
            version: comp.version,
        };
        let surface = Ui::surface("demo.comp", "card", 1, "Comp Card")
            .root(col().child(Ui::use_(comp_ref, []).arg("label", ArgValue::Text(TextArg { value: "ready".into() }))))
            .into_provider_surface();
        let manifest = WidgetManifest::new("demo.comp", "Comp Provider")
            .add_card(&surface, WidgetSpan::s1x1())
            .unwrap();

        // Publisher mismatch is rejected
        let foreign_comp = Ui::composition("other.pub", "badge", 1)
            .body(col().child(text("x")))
            .build();
        assert!(
            serve_widget(
                ServeConfig::new(
                    "127.0.0.1:0".parse().unwrap(),
                    manifest.clone(),
                    vec![surface.clone().into_document()],
                )
                .with_composition(foreign_comp),
                |inv| CommandResult::completed(inv, Seq::first(), None, false, None),
            )
            .is_err()
        );

        let server = serve_widget(
            ServeConfig::new(
                "127.0.0.1:0".parse().unwrap(),
                manifest,
                vec![surface.clone().into_document()],
            )
            .with_composition(comp.clone()),
            |inv| CommandResult::completed(inv, Seq::first(), None, false, None),
        )
        .expect("start server with composition");

        let url = format!("ws://{}/ws", server.local_addr());
        let (mut client, _) = tungstenite::connect(&url).expect("connect");
        set_read_timeout(&mut client, Some(Duration::from_secs(2)));

        // Initial frames: manifest catalog, SurfaceDocument, CompositionDocument, manifest state, MountSurface (5 frames)
        let mut frames = Vec::with_capacity(5);
        for _ in 0..5 {
            frames.push(read_ws_frame(&mut client));
        }

        let comp_frame = frames.iter().find_map(|f| match f {
            Frame::AdmitContract {
                provider_id,
                schema_name,
                record_key,
                payload,
                ..
            } if schema_name == CompositionDocument::SCHEMA_NAME => {
                Some((provider_id, record_key, payload))
            }
            _ => None,
        });
        let (pid, key, payload) = comp_frame.expect("CompositionDocument AdmitContract frame");
        assert_eq!(pid, "demo.comp");
        assert_eq!(key, &comp.record_key());
        let decoded: CompositionDocument = decode_payload(payload).unwrap();
        assert_eq!(decoded, comp);

        drop(client);
        server.join();
    }

    #[test]
    fn serve_widget_rejects_oversized_initial_state_at_startup() {
        let surface = Ui::surface("demo.startup", "card", 1, "Startup").into_provider_surface();
        let manifest = WidgetManifest::new("demo.startup", "Startup")
            .add_card(&surface, WidgetSpan::s1x1())
            .unwrap();
        let oversized = BigBlob { data: vec![0xcd; ws::MAX_FRAME_BYTES] };
        let cfg = ServeConfig::new(
            "127.0.0.1:0".parse().unwrap(),
            manifest,
            vec![surface.into_document()],
        )
        .with_state("blob", &oversized)
        .unwrap();
        assert!(
            serve_widget(cfg, |inv| CommandResult::completed(inv, Seq::first(), None, false, None))
                .is_err(),
            "oversized initial state must fail serve_widget at startup"
        );
    }

    #[test]
    fn serve_widget_mode_widgets_omits_mount_surface() {
        let surface = Ui::surface("demo.modes", "primary", 1, "Primary").into_provider_surface();
        let manifest = WidgetManifest::new("demo.modes", "Modes")
            .add_card(&surface, WidgetSpan::s1x1())
            .unwrap();
        let server = serve_widget(
            ServeConfig::new(
                "127.0.0.1:0".parse().unwrap(),
                manifest,
                vec![surface.clone().into_document()],
            ),
            |inv| CommandResult::completed(inv, Seq::first(), None, false, None),
        )
        .expect("start server");

        let std_url = format!("ws://{}/ws", server.local_addr());
        let (mut std_client, _) = tungstenite::connect(&std_url).expect("connect /ws");
        set_read_timeout(&mut std_client, Some(Duration::from_secs(2)));
        let std_frames: Vec<Frame> = (0..4).map(|_| read_ws_frame(&mut std_client)).collect();
        assert!(matches!(
            std_frames.last(),
            Some(Frame::MountSurface { provider_id, surface_key })
                if provider_id == "demo.modes" && surface_key == &surface.surface_key()
        ));

        let wid_url = format!("ws://{}/ws?mode=widgets", server.local_addr());
        let (mut wid_client, _) = tungstenite::connect(&wid_url).expect("connect /ws?mode=widgets");
        set_read_timeout(&mut wid_client, Some(Duration::from_secs(2)));
        let wid_frames: Vec<Frame> = (0..3).map(|_| read_ws_frame(&mut wid_client)).collect();
        assert!(
            wid_frames
                .iter()
                .all(|f| !matches!(f, Frame::MountSurface { .. })),
            "/ws?mode=widgets must omit 0x05 MountSurface"
        );
        set_read_timeout(&mut wid_client, Some(Duration::from_millis(60)));
        match wid_client.read() {
            Err(tungstenite::Error::Io(e))
                if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {}
            other => panic!("expected no trailing MountSurface in widget mode, got {other:?}"),
        }

        drop(std_client);
        drop(wid_client);
        server.join();
    }

    #[test]
    fn serve_widget_panic_unregisters_client_and_byte_cap_closes_1008() {
        let surface = Ui::surface("demo.guard", "card", 1, "Guard")
            .command("boom", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .into_provider_surface();
        let manifest = WidgetManifest::new("demo.guard", "Guard")
            .add_card(&surface, WidgetSpan::s1x1())
            .unwrap();
        let server = serve_widget(
            ServeConfig::new(
                "127.0.0.1:0".parse().unwrap(),
                manifest,
                vec![surface.clone().into_document()],
            ),
            |inv| {
                if inv.command == "boom" {
                    panic!("intentional handler panic");
                }
                CommandResult::completed(inv, Seq::first(), None, false, None)
            },
        )
        .expect("start server");

        let url = format!("ws://{}/ws", server.local_addr());
        let (mut panic_client, _) = tungstenite::connect(&url).expect("connect");
        set_read_timeout(&mut panic_client, Some(Duration::from_secs(2)));
        for _ in 0..4 {
            let _ = read_ws_frame(&mut panic_client);
        }
        assert_eq!(server.client_count(), 1);

        let inv = CommandInvocation {
            invocation_id: "inv-boom".into(),
            surface_key: surface.surface_key(),
            surface_version: Version::try_new(1).unwrap(),
            command: "boom".into(),
            payload: RecordPayload { schema: EMPTY_PAYLOAD_SCHEMA.into(), bytes: vec![] },
            captured: vec![],
            client: "test.client".into(),
            issued_at: now_utc_rfc3339(),
            delegation: None,
            source: "btn".into(),
            items: vec![],
            arg: None,
        };
        let (_, inv_payload) = wire::encode_invocation(&inv).unwrap();
        let inv_bytes = ws::encode(&Frame::CommandInvocation {
            provider_id: "demo.guard".into(),
            payload: inv_payload,
        })
        .unwrap();
        panic_client.send(Message::Binary(inv_bytes.into())).unwrap();

        match read_ws_frame(&mut panic_client) {
            Frame::AdmitContract { schema_name, payload, .. }
                if schema_name == CommandResult::SCHEMA_NAME =>
            {
                let res = wire::decode_result(&payload).unwrap();
                assert_eq!(res.invocation_id(), "inv-boom");
                assert!(matches!(
                    res.outcome(),
                    Outcome::Failed(f) if f.reason == "command handler panicked"
                ));
            }
            other => panic!("expected CommandResult::Failed on handler panic, got {other:?}"),
        }
        assert_eq!(server.client_count(), 1, "panicking handler must keep connection alive");
        drop(panic_client);

        let mut unregistered = false;
        for _ in 0..40 {
            if server.client_count() == 0 {
                unregistered = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(unregistered, "ClientRegistrationGuard must unregister client on disconnect");

        // Exact byte-cap boundary test on ServerState (deterministic, no TCP drain race).
        {
            let manifest = WidgetManifest::new("demo.bytes", "Bytes");
            let mut st = ServerState {
                manifest,
                surfaces: vec![],
                primary_surface_key: None,
                compositions: vec![],
                published_surfaces: Arc::new(RwLock::new(HashSet::new())),
                asset_catalogs: vec![],
                schemas: BTreeMap::new(),
                last_sent: BTreeMap::new(),
                max_clients: 4,
                next_client_id: 0,
                clients: HashMap::new(),
            };
            let (_id, _rx, queued_bytes, slow) = st.register_client().unwrap();
            let eight_mib = vec![0x11u8; 8 * 1024 * 1024];
            st.broadcast(&[eight_mib.clone()]);
            assert_eq!(st.clients.len(), 1);
            assert_eq!(queued_bytes.load(Ordering::Acquire), 8 * 1024 * 1024);
            st.broadcast(&[eight_mib]);
            assert_eq!(st.clients.len(), 1, "exactly 16 MiB fits in queue");
            st.broadcast(&[vec![0x22u8]]);
            assert_eq!(st.clients.len(), 0, "16 MiB + 1 byte must drop slow client");
            assert!(slow.load(Ordering::Acquire));
        }

        // Live server byte-bounded outbound queue evicts unread client with 1008 Slow consumer.
        let (mut slow_client, _) = tungstenite::connect(&url).expect("connect slow");
        set_read_timeout(&mut slow_client, Some(Duration::from_secs(2)));
        for _ in 0..4 {
            let _ = read_ws_frame(&mut slow_client);
        }
        assert_eq!(server.client_count(), 1);

        // Pre-allocate 6 x 6 MiB blobs (36 MiB total > 16 MiB cap) and burst back-to-back.
        let blobs: Vec<BigBlob> = (0..6u8)
            .map(|i| BigBlob { data: vec![i; 6 * 1024 * 1024] })
            .collect();
        for blob in &blobs {
            let _ = server.push_state("blob", blob).unwrap();
        }
        let mut evicted = false;
        for _ in 0..20 {
            if server.client_count() == 0 {
                evicted = true;
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(evicted, "slow client must be dropped on 16 MiB queue cap");

        let mut saw_1008 = false;
        for _ in 0..20 {
            match slow_client.read() {
                Ok(Message::Binary(_)) => continue,
                Ok(Message::Close(Some(cf))) => {
                    assert_eq!(cf.code, CloseCode::Policy);
                    assert_eq!(cf.reason, "Slow consumer");
                    saw_1008 = true;
                    break;
                }
                Ok(Message::Close(None)) | Err(tungstenite::Error::ConnectionClosed) => break,
                other => panic!("unexpected slow_client read: {other:?}"),
            }
        }
        assert!(saw_1008, "slow consumer must close with 1008 Policy");
        drop(slow_client);
        server.join();
    }

    #[test]
    fn serve_widget_keepalive_evicts_silent_peer_and_frees_slot() {
        let surface = Ui::surface("demo.keepalive", "card", 1, "Keepalive").into_provider_surface();
        let manifest = WidgetManifest::new("demo.keepalive", "Keepalive")
            .add_card(&surface, WidgetSpan::s1x1())
            .unwrap();

        // Zero durations are rejected by with_keepalive.
        assert!(
            ServeConfig::new(
                "127.0.0.1:0".parse().unwrap(),
                manifest.clone(),
                vec![surface.clone().into_document()],
            )
            .with_keepalive(Duration::ZERO, Duration::from_secs(1))
            .is_err()
        );
        assert!(
            ServeConfig::new(
                "127.0.0.1:0".parse().unwrap(),
                manifest.clone(),
                vec![surface.clone().into_document()],
            )
            .with_keepalive(Duration::from_secs(1), Duration::ZERO)
            .is_err()
        );

        let cfg = ServeConfig::new(
            "127.0.0.1:0".parse().unwrap(),
            manifest,
            vec![surface.into_document()],
        )
        .max_clients(1)
        .with_keepalive(Duration::from_millis(40), Duration::from_millis(120))
        .unwrap();

        let server = serve_widget(cfg, |inv| {
            CommandResult::completed(inv, Seq::first(), None, false, None)
        })
        .expect("start keepalive server");

        let addr = server.local_addr();

        // Connect a raw TCP client that completes the HTTP 101 WS upgrade and then ignores all Pings.
        {
            use std::io::{Read, Write};
            let mut tcp = TcpStream::connect(addr).expect("tcp connect");
            tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let req = format!(
                "GET /ws HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
            );
            tcp.write_all(req.as_bytes()).unwrap();

            // Wait for server to send 101 + initial frames + Ping + 1001 close and EOF.
            let mut buf = [0u8; 4096];
            let mut total = Vec::new();
            loop {
                match tcp.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => total.extend_from_slice(&buf[..n]),
                    Err(e)
                        if e.kind() == ErrorKind::ConnectionReset
                            || e.kind() == ErrorKind::ConnectionAborted =>
                    {
                        break;
                    }
                    Err(e) => panic!("unexpected read err waiting for keepalive close: {e}"),
                }
            }
            let text = String::from_utf8_lossy(&total);
            assert!(text.starts_with("HTTP/1.1 101"));
        }

        // Slot must be freed so a live client can connect and stay alive past pong_timeout by replying Pong.
        let url = format!("ws://{addr}/ws");
        let mut live_client = None;
        for _ in 0..25 {
            if let Ok((c, _)) = tungstenite::connect(&url) {
                live_client = Some(c);
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let mut live_client = live_client.expect("slot must recover after silent peer eviction");
        set_read_timeout(&mut live_client, Some(Duration::from_millis(250)));

        // Drain initial frames + auto-reply to Pings for >200ms (> 120ms pong_timeout) without disconnect.
        let start = Instant::now();
        let mut initial_seen = 0;
        while start.elapsed() < Duration::from_millis(220) {
            match live_client.read() {
                Ok(Message::Binary(_)) => initial_seen += 1,
                Ok(Message::Ping(p)) => live_client.send(Message::Pong(p)).unwrap(),
                Ok(Message::Close(_)) => panic!("live client must not be evicted on keepalive"),
                Ok(other) => panic!("unexpected live client message: {other:?}"),
                Err(tungstenite::Error::Io(e))
                    if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {}
                Err(e) => panic!("unexpected live client error: {e}"),
            }
        }
        assert_eq!(initial_seen, 4);

        drop(live_client);
        server.join();
    }

    #[test]
    fn state_handle_remove_state_and_update_surface_broadcast_and_update_snapshot() {
        let host_state = StateRef::<HostMetrics>::new("main");
        let surface_v1 = Ui::surface("demo.lifecycle", "card", 1, "Lifecycle V1")
            .command("act", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .root(col().child(text(host_state.field(HostMetrics::LABEL))))
            .into_provider_surface();
        let manifest = WidgetManifest::new("demo.lifecycle", "Lifecycle")
            .add_card(&surface_v1, WidgetSpan::s1x1())
            .unwrap();
        let initial = HostMetrics { cpu_pct: 15.0, label: "alive".into() };

        let server = serve_widget(
            ServeConfig::new(
                "127.0.0.1:0".parse().unwrap(),
                manifest,
                vec![surface_v1.clone().into_document()],
            )
            .with_state("main", &initial)
            .unwrap(),
            |inv| CommandResult::completed(inv, Seq::first(), inv.surface_version.into(), false, None),
        )
        .expect("start lifecycle server");

        let handle = server.state_handle();

        // Reserved schemas rejected by remove_state; missing key returns Ok(false).
        assert!(handle.remove_state(WIDGET_MANIFEST_SCHEMA, WIDGET_MANIFEST_KEY).is_err());
        assert!(handle.remove_state(SurfaceDocument::SCHEMA_NAME, &surface_v1.surface_key()).is_err());
        assert!(!handle.remove_state(HostMetrics::SCHEMA_NAME, "missing").unwrap());

        // Provider mismatch rejected by update_surface without mutating state.
        let foreign_surface = Ui::surface("other.provider", "card", 2, "Foreign")
            .into_provider_surface()
            .into_document();
        assert!(handle.update_surface(foreign_surface).is_err());

        let url = format!("ws://{}/ws", server.local_addr());
        let (mut client1, _) = tungstenite::connect(&url).expect("connect client1");
        set_read_timeout(&mut client1, Some(Duration::from_secs(2)));
        for _ in 0..6 {
            let _ = read_ws_frame(&mut client1);
        }

        // 1. remove_state emits 0x04 RemoveRecord to client1 and removes from future snapshots.
        assert!(handle.remove_state(HostMetrics::SCHEMA_NAME, "main").unwrap());
        assert!(!handle.remove_state(HostMetrics::SCHEMA_NAME, "main").unwrap());
        match read_ws_frame(&mut client1) {
            Frame::RemoveRecord { provider_id, schema_name, record_key } => {
                assert_eq!(provider_id, "demo.lifecycle");
                assert_eq!(schema_name, HostMetrics::SCHEMA_NAME);
                assert_eq!(record_key, "main");
            }
            other => panic!("expected 0x04 RemoveRecord, got {other:?}"),
        }

        // 2. update_surface emits 0x02 AdmitContract to client1 and replaces surface in future snapshots.
        let surface_v2 = Ui::surface("demo.lifecycle", "card", 2, "Lifecycle V2")
            .command("act", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .root(col().child(text("v2")))
            .into_provider_surface()
            .into_document();
        handle.update_surface(surface_v2.clone()).unwrap();
        match read_ws_frame(&mut client1) {
            Frame::AdmitContract { provider_id, schema_name, record_key, payload, .. } => {
                assert_eq!(provider_id, "demo.lifecycle");
                assert_eq!(schema_name, SurfaceDocument::SCHEMA_NAME);
                assert_eq!(record_key, surface_v2.record_key());
                let decoded: SurfaceDocument = decode_payload(&payload).unwrap();
                assert_eq!(decoded, surface_v2);
            }
            other => panic!("expected 0x02 AdmitContract on update_surface, got {other:?}"),
        }

        // Also verify adding a brand-new surface updates published_surfaces for already-connected client1!
        let extra_surface = Ui::surface("demo.lifecycle", "extra", 1, "Extra")
            .command("extra_cmd", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .root(col().child(text("extra")))
            .into_provider_surface()
            .into_document();
        handle.update_surface(extra_surface.clone()).unwrap();
        match read_ws_frame(&mut client1) {
            Frame::AdmitContract { record_key, .. } => {
                assert_eq!(record_key, extra_surface.record_key());
            }
            other => panic!("expected 0x02 AdmitContract for extra surface, got {other:?}"),
        }
        let inv = CommandInvocation {
            invocation_id: "inv-extra-1".into(),
            surface_key: extra_surface.record_key(),
            surface_version: Version::try_new(1).unwrap(),
            command: "extra_cmd".into(),
            payload: RecordPayload { schema: EMPTY_PAYLOAD_SCHEMA.into(), bytes: vec![] },
            captured: vec![],
            client: "test.client".into(),
            issued_at: now_utc_rfc3339(),
            delegation: None,
            source: "btn".into(),
            items: vec![],
            arg: None,
        };
        let (_, inv_payload) = wire::encode_invocation(&inv).unwrap();
        let inv_bytes = ws::encode(&Frame::CommandInvocation {
            provider_id: "demo.lifecycle".into(),
            payload: inv_payload,
        })
        .unwrap();
        client1.send(Message::Binary(inv_bytes.into())).unwrap();
        match read_ws_frame(&mut client1) {
            Frame::AdmitContract { schema_name, payload, .. }
                if schema_name == CommandResult::SCHEMA_NAME =>
            {
                let res = wire::decode_result(&payload).unwrap();
                assert!(matches!(res.outcome(), Outcome::Completed(_)));
            }
            other => panic!("expected Completed for newly added surface, got {other:?}"),
        }

        // 3. Subsequent client2 snapshot has NO removed HostMetrics state and HAS surface_v2 + extra_surface!
        let (mut client2, _) = tungstenite::connect(&url).expect("connect client2");
        set_read_timeout(&mut client2, Some(Duration::from_secs(2)));
        // manifest catalog, HostMetrics catalog, surface_v2, extra_surface, manifest state, MountSurface = 6 frames
        let mut snap = Vec::with_capacity(6);
        for _ in 0..6 {
            snap.push(read_ws_frame(&mut client2));
        }
        assert!(
            snap.iter()
                .all(|f| !matches!(f, Frame::AdmitState { schema_name, .. } if schema_name == HostMetrics::SCHEMA_NAME)),
            "removed state must not appear in future snapshots"
        );
        let snap_card = snap.iter().find_map(|f| match f {
            Frame::AdmitContract { schema_name, record_key, payload, .. }
                if schema_name == SurfaceDocument::SCHEMA_NAME && record_key == &surface_v2.record_key() =>
            {
                Some(decode_payload::<SurfaceDocument>(payload).unwrap())
            }
            _ => None,
        });
        assert_eq!(snap_card.as_ref(), Some(&surface_v2));

        drop(client1);
        drop(client2);
        server.join();
    }

    #[test]
    fn serve_widget_slow_drip_upgrade_closes_at_deadline_and_frees_slot() {
        use std::io::{Read, Write};

        let surface = Ui::surface("demo.drip", "card", 1, "Drip").into_provider_surface();
        let manifest = WidgetManifest::new("demo.drip", "Drip")
            .add_card(&surface, WidgetSpan::s1x1())
            .unwrap();

        assert!(
            ServeConfig::new(
                "127.0.0.1:0".parse().unwrap(),
                manifest.clone(),
                vec![surface.clone().into_document()],
            )
            .with_handshake_timeout(Duration::ZERO)
            .is_err()
        );

        let cfg = ServeConfig::new(
            "127.0.0.1:0".parse().unwrap(),
            manifest,
            vec![surface.into_document()],
        )
        .max_clients(1)
        .with_handshake_timeout(Duration::from_millis(150))
        .unwrap();

        let server = serve_widget(cfg, |inv| {
            CommandResult::completed(inv, Seq::first(), None, false, None)
        })
        .expect("start slow-drip test server");
        let addr = server.local_addr();

        {
            let mut drip = TcpStream::connect(addr).expect("tcp connect");
            drip.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            drip.set_write_timeout(Some(Duration::from_secs(1))).unwrap();

            // Drip 1 byte every 40ms (< 150ms per read, > 150ms total) so per-read timeouts alone
            // would never trigger; the total upgrade deadline must close this connection cleanly.
            let payload = b"GET /ws HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Slow: 1234567890\r\n";
            let start = Instant::now();
            for byte in payload {
                if drip.write_all(&[*byte]).is_err() {
                    break;
                }
                if start.elapsed() > Duration::from_millis(450) {
                    break;
                }
                thread::sleep(Duration::from_millis(40));
            }

            let mut buf = [0u8; 64];
            let mut closed = false;
            while start.elapsed() < Duration::from_secs(2) {
                match drip.read(&mut buf) {
                    Ok(0) => {
                        closed = true;
                        break;
                    }
                    Ok(_) => continue,
                    Err(e)
                        if matches!(
                            e.kind(),
                            ErrorKind::ConnectionReset
                                | ErrorKind::ConnectionAborted
                                | ErrorKind::UnexpectedEof
                        ) =>
                    {
                        closed = true;
                        break;
                    }
                    Err(e) => panic!("unexpected read error from evicted slow-drip client: {e}"),
                }
            }
            assert!(closed, "slow-drip upgrade client must be closed at total deadline");
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "eviction took too long: {:?}",
                start.elapsed()
            );
        }

        // Connection slot (max_clients = 1) must be freed immediately after eviction.
        let url = format!("ws://{addr}/ws");
        let mut live_client = None;
        for _ in 0..25 {
            if let Ok((c, _)) = tungstenite::connect(&url) {
                live_client = Some(c);
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let mut live_client = live_client.expect("slot must recover after slow-drip eviction");
        set_read_timeout(&mut live_client, Some(Duration::from_secs(2)));
        assert!(matches!(read_ws_frame(&mut live_client), Frame::SchemaCatalog { .. }));

        drop(live_client);
        server.join();
    }

    #[test]
    fn serve_widget_pre_upgrade_idle_sockets_do_not_exhaust_active_conns() {
        let surface = Ui::surface("demo.preupg", "card", 1, "PreUpgrade").into_provider_surface();
        let manifest = WidgetManifest::new("demo.preupg", "PreUpgrade")
            .add_card(&surface, WidgetSpan::s1x1())
            .unwrap();
        let cfg = ServeConfig::new(
            "127.0.0.1:0".parse().unwrap(),
            manifest,
            vec![surface.into_document()],
        )
        .max_clients(1)
        .with_handshake_timeout(Duration::from_secs(2))
        .unwrap();

        let server = serve_widget(cfg, |inv| {
            CommandResult::completed(inv, Seq::first(), None, false, None)
        })
        .expect("start pre-upgrade test server");

        let addr = server.local_addr();
        let idle_sock = TcpStream::connect(addr).expect("open idle TCP socket");

        let url = format!("ws://{addr}/ws");
        let (mut ws_client, _) = tungstenite::connect(&url)
            .expect("real WS client must connect while idle pre-upgrade TCP socket is open");
        set_read_timeout(&mut ws_client, Some(Duration::from_secs(2)));
        assert!(matches!(read_ws_frame(&mut ws_client), Frame::SchemaCatalog { .. }));

        drop(idle_sock);
        drop(ws_client);
        server.join();
    }

    #[test]
    fn serve_widget_panicking_handler_returns_failed_and_keeps_connection_alive() {
        let surface = Ui::surface("demo.catch", "card", 1, "Catch")
            .command("boom", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .command("ok", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .into_provider_surface();
        let manifest = WidgetManifest::new("demo.catch", "Catch")
            .add_card(&surface, WidgetSpan::s1x1())
            .unwrap();

        let server = serve_widget(
            ServeConfig::new(
                "127.0.0.1:0".parse().unwrap(),
                manifest,
                vec![surface.clone().into_document()],
            ),
            |inv| {
                if inv.command == "boom" {
                    panic!("simulated command panic");
                }
                CommandResult::completed(inv, Seq::first(), None, false, None)
            },
        )
        .expect("start panic recovery server");

        let url = format!("ws://{}/ws", server.local_addr());
        let (mut client, _) = tungstenite::connect(&url).expect("connect");
        set_read_timeout(&mut client, Some(Duration::from_secs(2)));
        for _ in 0..4 {
            let _ = read_ws_frame(&mut client);
        }

        let send_cmd = |sock: &mut tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>, id: &str, cmd: &str| {
            let inv = CommandInvocation {
                invocation_id: id.into(),
                surface_key: surface.surface_key(),
                surface_version: Version::try_new(1).unwrap(),
                command: cmd.into(),
                payload: RecordPayload { schema: EMPTY_PAYLOAD_SCHEMA.into(), bytes: vec![] },
                captured: vec![],
                client: "test.client".into(),
                issued_at: now_utc_rfc3339(),
                delegation: None,
                source: "btn".into(),
                items: vec![],
                arg: None,
            };
            let (_, inv_payload) = wire::encode_invocation(&inv).unwrap();
            let inv_bytes = ws::encode(&Frame::CommandInvocation {
                provider_id: "demo.catch".into(),
                payload: inv_payload,
            })
            .unwrap();
            sock.send(Message::Binary(inv_bytes.into())).unwrap();
        };

        send_cmd(&mut client, "inv-1", "boom");
        match read_ws_frame(&mut client) {
            Frame::AdmitContract { schema_name, payload, .. }
                if schema_name == CommandResult::SCHEMA_NAME =>
            {
                let res = wire::decode_result(&payload).unwrap();
                assert_eq!(res.invocation_id(), "inv-1");
                assert!(matches!(
                    res.outcome(),
                    Outcome::Failed(f) if f.reason == "command handler panicked"
                ));
            }
            other => panic!("expected CommandResult::Failed on panic, got {other:?}"),
        }

        send_cmd(&mut client, "inv-2", "ok");
        match read_ws_frame(&mut client) {
            Frame::AdmitContract { schema_name, payload, .. }
                if schema_name == CommandResult::SCHEMA_NAME =>
            {
                let res = wire::decode_result(&payload).unwrap();
                assert_eq!(res.invocation_id(), "inv-2");
                assert!(matches!(res.outcome(), Outcome::Completed(_)));
            }
            other => panic!("expected subsequent CommandResult::Completed on same connection, got {other:?}"),
        }

        drop(client);
        server.join();
    }

    #[test]
    fn serve_widget_rejects_manifest_with_unpublished_surface_key() {
        let published = Ui::surface("demo.manval", "pub", 1, "Published").into_provider_surface();
        let unpublished = Ui::surface("demo.manval", "missing", 1, "Missing").into_provider_surface();
        let manifest = WidgetManifest::new("demo.manval", "Manifest Val")
            .add_card(&published, WidgetSpan::s1x1())
            .unwrap()
            .add_card(&unpublished, WidgetSpan::s1x1())
            .unwrap();

        let err = match serve_widget(
            ServeConfig::new(
                "127.0.0.1:0".parse().unwrap(),
                manifest,
                vec![published.into_document()],
            ),
            |inv| CommandResult::completed(inv, Seq::first(), None, false, None),
        ) {
            Ok(_) => panic!("manifest referencing unpublished surface_key must fail startup"),
            Err(e) => e,
        };
        let msg = err.to_string();
        assert!(
            msg.contains(&unpublished.surface_key()),
            "expected error naming missing surface_key, got {msg:?}"
        );
    }

    #[test]
    fn update_surface_sets_primary_surface_key_when_previously_none() {
        let manifest = WidgetManifest::new("demo.primary", "Primary");
        let server = serve_widget(
            ServeConfig::new("127.0.0.1:0".parse().unwrap(), manifest, vec![]),
            |inv| CommandResult::completed(inv, Seq::first(), None, false, None),
        )
        .expect("start server with no initial surfaces");

        let surface = Ui::surface("demo.primary", "first", 1, "First")
            .into_provider_surface()
            .into_document();
        server.update_surface(surface.clone()).unwrap();

        let url = format!("ws://{}/ws", server.local_addr());
        let (mut client, _) = tungstenite::connect(&url).expect("connect /ws");
        set_read_timeout(&mut client, Some(Duration::from_secs(2)));
        // manifest catalog, SurfaceDocument, manifest state, MountSurface = 4 frames
        let frames: Vec<Frame> = (0..4).map(|_| read_ws_frame(&mut client)).collect();
        assert!(matches!(
            frames.last(),
            Some(Frame::MountSurface { provider_id, surface_key })
                if provider_id == "demo.primary" && surface_key == &surface.record_key()
        ));

        drop(client);
        server.join();
    }

    #[test]
    fn serve_widget_panicking_handler_preserves_causal_admit_state_before_failed_result() {
        let host_state = StateRef::<HostMetrics>::new("main");
        let surface = Ui::surface("demo.causalpanic", "card", 1, "Causal Panic")
            .command("bump_and_panic", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .root(col().child(text(host_state.field(HostMetrics::LABEL))))
            .into_provider_surface();
        let manifest = WidgetManifest::new("demo.causalpanic", "Causal Panic")
            .add_card(&surface, WidgetSpan::s1x1())
            .unwrap();
        let initial = HostMetrics { cpu_pct: 5.0, label: "initial".into() };
        let cfg = ServeConfig::new(
            "127.0.0.1:0".parse().unwrap(),
            manifest,
            vec![surface.clone().into_document()],
        )
        .with_state("main", &initial)
        .unwrap();

        let server = serve_widget_with_state(cfg, |_inv, state| {
            let updated = HostMetrics { cpu_pct: 88.0, label: "pushed-before-panic".into() };
            state.push_state("main", &updated).expect("push_state before panic");
            panic!("handler panicked after push_state");
        })
        .expect("start causal panic server");

        let url = format!("ws://{}/ws", server.local_addr());
        let (mut client, _) = tungstenite::connect(&url).expect("connect");
        set_read_timeout(&mut client, Some(Duration::from_secs(2)));
        for _ in 0..6 {
            let _ = read_ws_frame(&mut client);
        }

        let inv = CommandInvocation {
            invocation_id: "inv-causal-panic".into(),
            surface_key: surface.surface_key(),
            surface_version: Version::try_new(1).unwrap(),
            command: "bump_and_panic".into(),
            payload: RecordPayload { schema: EMPTY_PAYLOAD_SCHEMA.into(), bytes: vec![] },
            captured: vec![],
            client: "test.client".into(),
            issued_at: now_utc_rfc3339(),
            delegation: None,
            source: "btn".into(),
            items: vec![],
            arg: None,
        };
        let (_, inv_payload) = wire::encode_invocation(&inv).unwrap();
        let inv_bytes = ws::encode(&Frame::CommandInvocation {
            provider_id: "demo.causalpanic".into(),
            payload: inv_payload,
        })
        .unwrap();
        client.send(Message::Binary(inv_bytes.into())).unwrap();

        // 0x03 AdmitState MUST arrive BEFORE 0x02 CommandResult::Failed.
        match read_ws_frame(&mut client) {
            Frame::AdmitState { record_key, payload, .. } if record_key == "main" => {
                let decoded: HostMetrics = decode_payload(&payload).unwrap();
                assert_eq!(decoded.label, "pushed-before-panic");
                assert_eq!(decoded.cpu_pct, 88.0);
            }
            other => panic!("expected 0x03 AdmitState BEFORE CommandResult::Failed, got {other:?}"),
        }
        match read_ws_frame(&mut client) {
            Frame::AdmitContract { schema_name, payload, .. }
                if schema_name == CommandResult::SCHEMA_NAME =>
            {
                let res = wire::decode_result(&payload).unwrap();
                assert_eq!(res.invocation_id(), "inv-causal-panic");
                assert!(matches!(
                    res.outcome(),
                    Outcome::Failed(f) if f.reason == "command handler panicked"
                ));
            }
            other => panic!("expected CommandResult::Failed AFTER AdmitState, got {other:?}"),
        }
        assert_eq!(server.client_count(), 1, "connection must remain alive after panic");

        drop(client);
        server.join();
    }
}
