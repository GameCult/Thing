//! Bounded thread-per-client std::net HTTP + WebSocket server (`GET /healthz`, `GET /ws`,
//! canonical-path-confined static `/`, `/pkg/*`, `/assets/*`, `/dist/*`).

use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use thing_contract::wire::ws;
use tungstenite::Message;
use tungstenite::WebSocket;
use tungstenite::handshake::server::create_response;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::{CloseFrame, Role, WebSocketConfig};

use crate::provider::{DashboardProvider, WidgetModeProvider};

const MAX_CLIENTS: usize = 32;
const MAX_HTTP_HEADER_BYTES: usize = 8 * 1024;
const HTTP_READ_TIMEOUT: Duration = Duration::from_secs(5);
const WS_POLL_TIMEOUT: Duration = Duration::from_millis(15);
const DEFAULT_PING_INTERVAL: Duration = Duration::from_secs(30);
const DEFAULT_PONG_TIMEOUT: Duration = Duration::from_secs(60);
const CLIENT_QUEUE_CAP: usize = 64;
const MAX_CLIENT_QUEUE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct ServerConfig {
    pub allowed_origins: Vec<String>,
    pub ping_interval: Duration,
    pub pong_timeout: Duration,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            allowed_origins: Vec::new(),
            ping_interval: DEFAULT_PING_INTERVAL,
            pong_timeout: DEFAULT_PONG_TIMEOUT,
        }
    }
}

static EMBEDDED_INDEX_HTML: &[u8] = include_bytes!("../assets/index.html");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WsMode {
    Standard,
    Widgets,
}

#[derive(Clone)]
pub struct DashProviders {
    pub standard: Arc<Mutex<DashboardProvider>>,
    pub widgets: Arc<Mutex<WidgetModeProvider>>,
}

struct ClientEntry {
    tx: SyncSender<Vec<u8>>,
    queued_bytes: Arc<AtomicUsize>,
    slow_consumer: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct ClientHub {
    next_id: AtomicU64,
    standard_clients: Mutex<HashMap<u64, ClientEntry>>,
    widget_clients: Mutex<HashMap<u64, ClientEntry>>,
}

impl ClientHub {
    pub fn new() -> Self {
        Self::default()
    }

    fn clients_for(&self, mode: WsMode) -> &Mutex<HashMap<u64, ClientEntry>> {
        match mode {
            WsMode::Standard => &self.standard_clients,
            WsMode::Widgets => &self.widget_clients,
        }
    }

    pub fn client_count(&self) -> usize {
        self.client_count_mode(WsMode::Standard)
    }

    pub fn client_count_mode(&self, mode: WsMode) -> usize {
        self.clients_for(mode)
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    pub fn register(&self) -> Option<(u64, mpsc::Receiver<Vec<u8>>)> {
        self.register_mode(WsMode::Standard)
    }

    pub fn register_mode(&self, mode: WsMode) -> Option<(u64, mpsc::Receiver<Vec<u8>>)> {
        self.register_mode_tracked(mode)
            .map(|(id, rx, _, _)| (id, rx))
    }

    fn register_mode_tracked(
        &self,
        mode: WsMode,
    ) -> Option<(u64, mpsc::Receiver<Vec<u8>>, Arc<AtomicUsize>, Arc<AtomicBool>)> {
        let mut guard = self
            .clients_for(mode)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if guard.len() >= MAX_CLIENTS {
            return None;
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = mpsc::sync_channel(CLIENT_QUEUE_CAP);
        let queued_bytes = Arc::new(AtomicUsize::new(0));
        let slow_consumer = Arc::new(AtomicBool::new(false));
        guard.insert(
            id,
            ClientEntry {
                tx,
                queued_bytes: Arc::clone(&queued_bytes),
                slow_consumer: Arc::clone(&slow_consumer),
            },
        );
        Some((id, rx, queued_bytes, slow_consumer))
    }

    pub fn unregister(&self, id: u64) {
        self.unregister_mode(WsMode::Standard, id);
    }

    pub fn unregister_mode(&self, mode: WsMode, id: u64) {
        let mut guard = self
            .clients_for(mode)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.remove(&id);
    }

    pub fn broadcast(&self, frames: &[Vec<u8>]) {
        self.broadcast_mode(WsMode::Standard, frames);
    }

    pub fn broadcast_mode(&self, mode: WsMode, frames: &[Vec<u8>]) {
        if frames.is_empty() {
            return;
        }
        let mut drop_ids = Vec::new();
        let mut guard = self
            .clients_for(mode)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        for (&id, entry) in guard.iter() {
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
            guard.remove(&id);
        }
    }
}

pub fn serve(
    bind_addr: SocketAddr,
    web_root: PathBuf,
    providers: DashProviders,
    hub: Arc<ClientHub>,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    serve_with_config(
        bind_addr,
        web_root,
        providers,
        hub,
        shutdown,
        ServerConfig::default(),
    )
}

pub fn serve_with_config(
    bind_addr: SocketAddr,
    web_root: PathBuf,
    providers: DashProviders,
    hub: Arc<ClientHub>,
    shutdown: Arc<AtomicBool>,
    config: ServerConfig,
) -> Result<()> {
    let listener = TcpListener::bind(bind_addr)?;
    serve_listener_with_config(listener, web_root, providers, hub, shutdown, config)
}

pub fn serve_listener(
    listener: TcpListener,
    web_root: PathBuf,
    providers: DashProviders,
    hub: Arc<ClientHub>,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    serve_listener_with_config(
        listener,
        web_root,
        providers,
        hub,
        shutdown,
        ServerConfig::default(),
    )
}

pub fn serve_listener_with_config(
    listener: TcpListener,
    web_root: PathBuf,
    providers: DashProviders,
    hub: Arc<ClientHub>,
    shutdown: Arc<AtomicBool>,
    config: ServerConfig,
) -> Result<()> {
    if config.ping_interval.is_zero() || config.pong_timeout.is_zero() {
        anyhow::bail!("ping_interval and pong_timeout must be non-zero");
    }
    let bound_addr = listener.local_addr()?;
    let _ = listener.set_nonblocking(true);
    let active_http = Arc::new(AtomicUsize::new(0));
    let allowed_origins = Arc::new(config.allowed_origins);
    let ping_interval = config.ping_interval;
    let pong_timeout = config.pong_timeout;

    while !shutdown.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                let Some(guard) =
                    ActiveConnGuard::try_acquire(Arc::clone(&active_http), MAX_CLIENTS * 2)
                else {
                    write_http_503(stream);
                    continue;
                };
                let web_root = web_root.clone();
                let providers = providers.clone();
                let hub = Arc::clone(&hub);
                let shutdown = Arc::clone(&shutdown);
                let allowed_origins = Arc::clone(&allowed_origins);
                let _ = spawn_conn(guard, move || {
                    handle_connection(
                        stream,
                        bound_addr,
                        &web_root,
                        &providers,
                        &hub,
                        &shutdown,
                        &allowed_origins,
                        ping_interval,
                        pong_timeout,
                    );
                });
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
    Ok(())
}

fn write_http_503(mut stream: TcpStream) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
    let _ = stream.write_all(
        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    );
    let _ = stream.flush();
}

struct ClientRegistrationGuard {
    hub: Arc<ClientHub>,
    mode: WsMode,
    client_id: u64,
}

impl Drop for ClientRegistrationGuard {
    fn drop(&mut self) {
        self.hub.unregister_mode(self.mode, self.client_id);
    }
}

fn close_with_code<S: Read + Write>(
    socket: &mut WebSocket<S>,
    code: CloseCode,
    reason: &'static str,
) {
    let _ = socket.close(Some(CloseFrame {
        code,
        reason: reason.into(),
    }));
    let _ = socket.flush();
}

struct ActiveConnGuard(Arc<AtomicUsize>);

impl ActiveConnGuard {
    fn try_acquire(counter: Arc<AtomicUsize>, limit: usize) -> Option<Self> {
        let mut cur = counter.load(Ordering::Relaxed);
        loop {
            if cur >= limit {
                return None;
            }
            match counter.compare_exchange_weak(
                cur,
                cur + 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Some(Self(counter)),
                Err(actual) => cur = actual,
            }
        }
    }
}

impl Drop for ActiveConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

fn spawn_conn(
    guard: ActiveConnGuard,
    f: impl FnOnce() + Send + 'static,
) -> std::io::Result<thread::JoinHandle<()>> {
    thread::Builder::new()
        .name("ygg-dash-conn".to_string())
        .spawn(move || {
            let _guard = guard;
            f();
        })
}

fn handle_connection(
    mut stream: TcpStream,
    bound_addr: SocketAddr,
    web_root: &Path,
    providers: &DashProviders,
    hub: &Arc<ClientHub>,
    shutdown: &AtomicBool,
    allowed_origins: &[String],
    ping_interval: Duration,
    pong_timeout: Duration,
) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(HTTP_READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(HTTP_READ_TIMEOUT));

    let req = match read_http_request(&mut stream) {
        Ok(r) => r,
        Err(HttpReadError::TooLarge) => {
            let _ = write_http_text(&mut stream, 431, "Request Header Fields Too Large", "headers too large\n");
            return;
        }
        Err(HttpReadError::TimedOut) => {
            let _ = write_http_text(&mut stream, 408, "Request Timeout", "request timeout\n");
            return;
        }
        Err(HttpReadError::Malformed) => {
            let _ = write_http_text(&mut stream, 400, "Bad Request", "bad request\n");
            return;
        }
    };

    if req.method != "GET" && req.method != "HEAD" {
        let _ = write_http_text(&mut stream, 405, "Method Not Allowed", "method not allowed\n");
        return;
    }

    let path_only = req.target.split('?').next().unwrap_or(&req.target).to_string();

    if path_only == "/healthz" {
        let body = if req.method == "HEAD" { "" } else { "ok\n" };
        let _ = write_http_text(&mut stream, 200, "OK", body);
        return;
    }

    if path_only == "/ws" {
        handle_ws_upgrade(
            stream,
            req,
            bound_addr,
            providers,
            hub,
            shutdown,
            allowed_origins,
            ping_interval,
            pong_timeout,
        );
        return;
    }

    if path_only == "/" || path_only == "/index.html" {
        let index_on_disk = resolve_static_path(web_root, "/index.html");
        if let Some(p) = index_on_disk {
            if let Ok(bytes) = fs::read(&p) {
                let body = if req.method == "HEAD" { &[][..] } else { &bytes[..] };
                let _ = write_http_bytes(&mut stream, 200, "OK", "text/html; charset=utf-8", body);
                return;
            }
        }
        let body = if req.method == "HEAD" { &[][..] } else { EMBEDDED_INDEX_HTML };
        let _ = write_http_bytes(&mut stream, 200, "OK", "text/html; charset=utf-8", body);
        return;
    }

    if path_only.starts_with("/pkg/") || path_only.starts_with("/assets/") || path_only.starts_with("/dist/") {
        if let Some(file_path) = resolve_static_path(web_root, &path_only) {
            if let Ok(bytes) = fs::read(&file_path) {
                let mime = mime_for_path(&file_path);
                let body = if req.method == "HEAD" { &[][..] } else { &bytes[..] };
                let _ = write_http_bytes(&mut stream, 200, "OK", mime, body);
                return;
            }
        }
        let _ = write_http_text(&mut stream, 404, "Not Found", "not found\n");
        return;
    }

    let _ = write_http_text(&mut stream, 404, "Not Found", "not found\n");
}

struct ParsedHttpRequest {
    method: String,
    target: String,
    version: String,
    headers: Vec<(String, String)>,
    leftover: Vec<u8>,
}

impl ParsedHttpRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn header_count(&self, name: &str) -> usize {
        self.headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .count()
    }
}

#[derive(Debug, PartialEq, Eq)]
enum HttpReadError {
    TooLarge,
    Malformed,
    TimedOut,
}

struct PrefixedStream {
    prefix: Cursor<Vec<u8>>,
    stream: TcpStream,
}

impl Read for PrefixedStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let pos = self.prefix.position() as usize;
        if pos < self.prefix.get_ref().len() {
            let n = self.prefix.read(buf)?;
            if n > 0 {
                return Ok(n);
            }
        }
        self.stream.read(buf)
    }
}

impl Write for PrefixedStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.stream.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.stream.flush()
    }
}

fn is_valid_http1_version(v: &str) -> bool {
    v.strip_prefix("HTTP/1.")
        .is_some_and(|minor| !minor.is_empty() && minor.bytes().all(|b| b.is_ascii_digit()))
}

fn read_http_request(stream: &mut TcpStream) -> std::result::Result<ParsedHttpRequest, HttpReadError> {
    read_http_request_with_timeout(stream, HTTP_READ_TIMEOUT)
}

fn read_http_request_with_timeout(
    stream: &mut TcpStream,
    timeout: Duration,
) -> std::result::Result<ParsedHttpRequest, HttpReadError> {
    let mut buf = Vec::with_capacity(1024);
    let mut byte = [0u8; 1024];
    let mut header_end = None;
    let deadline = Instant::now() + timeout;

    while buf.len() <= MAX_HTTP_HEADER_BYTES {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(HttpReadError::TimedOut);
        };
        if remaining.is_zero() {
            return Err(HttpReadError::TimedOut);
        }
        let _ = stream.set_read_timeout(Some(remaining.max(Duration::from_millis(1))));
        let n = match stream.read(&mut byte) {
            Ok(0) => return Err(HttpReadError::Malformed),
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::TimedOut || e.kind() == ErrorKind::WouldBlock => {
                return Err(HttpReadError::TimedOut);
            }
            Err(_) => return Err(HttpReadError::Malformed),
        };
        buf.extend_from_slice(&byte[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = Some(pos + 4);
            break;
        }
        if buf.len() > MAX_HTTP_HEADER_BYTES {
            return Err(HttpReadError::TooLarge);
        }
    }

    let end = header_end.ok_or(HttpReadError::TooLarge)?;
    if end > MAX_HTTP_HEADER_BYTES {
        return Err(HttpReadError::TooLarge);
    }

    let text = std::str::from_utf8(&buf[..end]).map_err(|_| HttpReadError::Malformed)?;
    let mut lines = text.split("\r\n");
    let req_line = lines.next().ok_or(HttpReadError::Malformed)?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next().ok_or(HttpReadError::Malformed)?.to_string();
    let target = parts.next().ok_or(HttpReadError::Malformed)?.to_string();
    let version = parts.next().ok_or(HttpReadError::Malformed)?.to_string();
    if parts.next().is_some() || !is_valid_http1_version(&version) {
        return Err(HttpReadError::Malformed);
    }

    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let (k, v) = line.split_once(':').ok_or(HttpReadError::Malformed)?;
        headers.push((k.trim().to_string(), v.trim().to_string()));
    }

    let leftover = buf[end..].to_vec();

    Ok(ParsedHttpRequest {
        method,
        target,
        version,
        headers,
        leftover,
    })
}

fn parse_ws_mode(target: &str) -> WsMode {
    let Some((_, query)) = target.split_once('?') else {
        return WsMode::Standard;
    };
    let mut mode = WsMode::Standard;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k == "mode" {
            mode = if v == "widgets" {
                WsMode::Widgets
            } else {
                WsMode::Standard
            };
        }
    }
    mode
}

fn handle_ws_upgrade(
    mut stream: TcpStream,
    req: ParsedHttpRequest,
    bound_addr: SocketAddr,
    providers: &DashProviders,
    hub: &Arc<ClientHub>,
    shutdown: &AtomicBool,
    allowed_origins: &[String],
    ping_interval: Duration,
    pong_timeout: Duration,
) {
    let is_ws_upgrade = req
        .header("upgrade")
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("websocket"));
    let has_conn_upgrade = req.header("connection").is_some_and(|v| {
        v.split(',')
            .any(|tok| tok.trim().eq_ignore_ascii_case("upgrade"))
    });
    if !is_ws_upgrade || !has_conn_upgrade {
        let _ = write_http_text(&mut stream, 426, "Upgrade Required", "expected WebSocket upgrade\n");
        return;
    }

    if !is_allowed_ws_request(&req, bound_addr, allowed_origins) {
        let _ = write_http_text(&mut stream, 403, "Forbidden", "cross-origin websocket rejected\n");
        return;
    }

    let mut builder = tungstenite::http::Request::builder()
        .method(req.method.as_str())
        .uri(req.target.as_str());
    if req.version == "HTTP/1.1" {
        builder = builder.version(tungstenite::http::Version::HTTP_11);
    } else if req.version == "HTTP/1.0" {
        builder = builder.version(tungstenite::http::Version::HTTP_10);
    }
    for (k, v) in &req.headers {
        builder = builder.header(k.as_str(), v.as_str());
    }
    let Ok(ws_req) = builder.body(()) else {
        let _ = write_http_text(&mut stream, 400, "Bad Request", "invalid upgrade headers\n");
        return;
    };

    let response = match create_response(&ws_req) {
        Ok(r) => r,
        Err(_) => {
            let _ = write_http_text(&mut stream, 400, "Bad Request", "invalid websocket handshake\n");
            return;
        }
    };

    let mode = parse_ws_mode(&req.target);

    let Some((client_id, rx, queued_bytes, slow_consumer)) = hub.register_mode_tracked(mode) else {
        let _ = write_http_text(&mut stream, 503, "Service Unavailable", "max websocket clients reached\n");
        return;
    };
    let _reg_guard = ClientRegistrationGuard {
        hub: Arc::clone(hub),
        mode,
        client_id,
    };

    if write_ws_handshake_response(&mut stream, &response).is_err() {
        return;
    }

    let _ = stream.set_read_timeout(Some(WS_POLL_TIMEOUT));
    let ws_cfg = WebSocketConfig::default()
        .max_message_size(Some(ws::MAX_FRAME_BYTES))
        .max_frame_size(Some(ws::MAX_FRAME_BYTES));
    let prefixed = PrefixedStream {
        prefix: Cursor::new(req.leftover),
        stream,
    };
    let mut socket = WebSocket::from_raw_socket(prefixed, Role::Server, Some(ws_cfg));

    // Send full initial snapshot frames while holding provider lock and draining any
    // pre-snapshot diffs so initial state and subsequent broadcasts never reorder.
    let initial = match mode {
        WsMode::Standard => {
            let guard = providers.standard.lock().unwrap_or_else(|e| e.into_inner());
            while let Ok(frame) = rx.try_recv() {
                queued_bytes.fetch_sub(frame.len(), Ordering::AcqRel);
            }
            guard.snapshot_frames()
        }
        WsMode::Widgets => {
            let guard = providers.widgets.lock().unwrap_or_else(|e| e.into_inner());
            while let Ok(frame) = rx.try_recv() {
                queued_bytes.fetch_sub(frame.len(), Ordering::AcqRel);
            }
            guard.snapshot_frames()
        }
    };
    match initial {
        Ok(frames) => {
            for frame in frames {
                if socket.send(Message::Binary(frame.into())).is_err() {
                    return;
                }
            }
        }
        Err(_) => {
            return;
        }
    }

    let now = Instant::now();
    let mut last_activity = now;
    let mut last_ping = now;
    let mut awaiting_pong_since: Option<Instant> = None;

    'ws_loop: while !shutdown.load(Ordering::Relaxed) {
        loop {
            match rx.try_recv() {
                Ok(frame) => {
                    queued_bytes.fetch_sub(frame.len(), Ordering::AcqRel);
                    if socket.send(Message::Binary(frame.into())).is_err() {
                        break 'ws_loop;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    // Evicted by ClientHub (slow client): close with 1008 Policy so client reconnects.
                    if slow_consumer.load(Ordering::Acquire) {
                        close_with_code(&mut socket, CloseCode::Policy, "Slow consumer");
                    } else {
                        let _ = socket.close(None);
                        let _ = socket.flush();
                    }
                    break 'ws_loop;
                }
            }
        }

        match socket.read() {
            Ok(Message::Binary(bytes)) => {
                last_activity = Instant::now();
                awaiting_pong_since = None;
                // Hold provider lock across hub.broadcast_mode() so commit and fan-out order match.
                let outcome = match mode {
                    WsMode::Standard => {
                        let mut guard = providers.standard.lock().unwrap_or_else(|e| e.into_inner());
                        let outcome = guard.handle_invocation_frame(&bytes);
                        if let Ok(ref disp) = outcome {
                            hub.broadcast_mode(WsMode::Standard, &disp.broadcasts);
                        }
                        outcome
                    }
                    WsMode::Widgets => {
                        let mut guard = providers.widgets.lock().unwrap_or_else(|e| e.into_inner());
                        let outcome = guard.handle_invocation_frame(&bytes);
                        if let Ok(ref disp) = outcome {
                            hub.broadcast_mode(WsMode::Widgets, &disp.broadcasts);
                        }
                        outcome
                    }
                };
                match outcome {
                    Ok(disp) => {
                        // Flush updated state/contracts to the calling client before
                        // CommandResult arrives (prevents stale-state flash on clear_drafts
                        // in standard mode and OpenSurface in widget mode).
                        loop {
                            match rx.try_recv() {
                                Ok(frame) => {
                                    queued_bytes.fetch_sub(frame.len(), Ordering::AcqRel);
                                    if socket.send(Message::Binary(frame.into())).is_err() {
                                        break 'ws_loop;
                                    }
                                }
                                Err(mpsc::TryRecvError::Empty) => break,
                                Err(mpsc::TryRecvError::Disconnected) => {
                                    if slow_consumer.load(Ordering::Acquire) {
                                        close_with_code(
                                            &mut socket,
                                            CloseCode::Policy,
                                            "Slow consumer",
                                        );
                                    } else {
                                        let _ = socket.close(None);
                                        let _ = socket.flush();
                                    }
                                    break 'ws_loop;
                                }
                            }
                        }
                        if socket.send(Message::Binary(disp.reply.into())).is_err() {
                            break 'ws_loop;
                        }
                    }
                    Err(_) => {
                        close_with_code(&mut socket, CloseCode::Protocol, "malformed client frame");
                        break 'ws_loop;
                    }
                }
            }
            Ok(Message::Ping(payload)) => {
                last_activity = Instant::now();
                awaiting_pong_since = None;
                if socket.send(Message::Pong(payload)).is_err() {
                    break 'ws_loop;
                }
            }
            Ok(Message::Pong(_)) => {
                last_activity = Instant::now();
                awaiting_pong_since = None;
            }
            Ok(Message::Frame(_)) => {}
            Ok(Message::Text(_)) => {
                // Wire protocol is binary-only.
                close_with_code(&mut socket, CloseCode::Protocol, "binary frames only");
                break 'ws_loop;
            }
            Ok(Message::Close(_)) => break 'ws_loop,
            Err(tungstenite::Error::Io(ref e))
                if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {}
            Err(_) => {
                let _ = socket.close(None);
                let _ = socket.flush();
                break 'ws_loop;
            }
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

fn write_ws_handshake_response(
    stream: &mut TcpStream,
    resp: &tungstenite::handshake::server::Response,
) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\n",
        resp.status().as_u16(),
        resp.status().canonical_reason().unwrap_or("Switching Protocols")
    );
    for (name, val) in resp.headers() {
        if let Ok(val_str) = val.to_str() {
            head.push_str(&format!("{}: {}\r\n", name.as_str(), val_str));
        }
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.flush()
}

fn write_http_text(stream: &mut TcpStream, status: u16, reason: &str, body: &str) -> std::io::Result<()> {
    write_http_bytes(stream, status, reason, "text/plain; charset=utf-8", body.as_bytes())
}

fn write_http_bytes(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()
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

fn has_explicit_port(authority: &str) -> bool {
    if let Some(after_bracket) = authority.strip_prefix('[') {
        after_bracket
            .find(']')
            .is_some_and(|end| after_bracket[end + 1..].starts_with(':'))
    } else {
        authority.contains(':')
    }
}

fn is_bound_host(req_host: &ParsedHost<'_>, req_port: u16, bound_addr: SocketAddr) -> bool {
    if req_port != bound_addr.port() {
        return false;
    }
    let bound_ip = bound_addr.ip();
    if bound_ip.is_loopback() || bound_ip.is_unspecified() {
        match req_host {
            ParsedHost::Name(name) => name.eq_ignore_ascii_case("localhost"),
            ParsedHost::Ip(ip) => {
                *ip == bound_ip
                    || *ip == IpAddr::V4(Ipv4Addr::LOCALHOST)
                    || *ip == IpAddr::V6(Ipv6Addr::LOCALHOST)
            }
        }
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

fn is_allowed_ws_request(
    req: &ParsedHttpRequest,
    bound_addr: SocketAddr,
    allowed_origins: &[String],
) -> bool {
    if req.header_count("origin") > 1 || req.header_count("host") != 1 {
        return false;
    }
    let Some(host_raw) = req.header("host") else {
        return false;
    };
    let host_trimmed = host_raw.trim();
    let Some((req_host, req_port)) = parse_authority(host_trimmed, 80) else {
        return false;
    };
    let explicit_port = has_explicit_port(host_trimmed);
    let bound_ok = is_bound_host(&req_host, req_port, bound_addr);

    let Some(origin_raw) = req.header("origin") else {
        return bound_ok
            || allowed_origins
                .iter()
                .any(|a| matches_allowed_origin_host(&req_host, req_port, explicit_port, a));
    };
    let Some((origin_scheme, origin_host, origin_port)) = parse_origin_authority(origin_raw) else {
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

/// Validates CSWSH same-host origin policy (`Origin` absent -> allowed for native clients;
/// `Origin` present -> strict RFC 6455 `http://` authority without path/query/fragment/
/// backslash/userinfo/control/IPv4-mapped-IPv6 must match `Host` header case-insensitively).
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

/// Resolves a URL path under `web_root`, rejecting `..`, backslashes, NUL bytes, percent-encoded
/// traversal, and symlinks escaping `web_root`.
pub fn resolve_static_path(web_root: &Path, url_path: &str) -> Option<PathBuf> {
    let raw = url_path.split('?').next().unwrap_or(url_path);
    let lower = raw.to_ascii_lowercase();
    if raw.contains('\0')
        || raw.contains('\\')
        || lower.contains("%2e")
        || lower.contains("%2f")
        || lower.contains("%5c")
    {
        return None;
    }

    let rel = raw.strip_prefix('/')?;
    if rel.is_empty() {
        return None;
    }
    let rel_path = Path::new(rel);
    for comp in rel_path.components() {
        match comp {
            Component::Normal(_) => {}
            _ => return None,
        }
    }

    let canonical_root = fs::canonicalize(web_root).ok()?;
    let joined = canonical_root.join(rel_path);
    let canonical_file = fs::canonicalize(joined).ok()?;
    if canonical_file.starts_with(&canonical_root) && canonical_file.is_file() {
        Some(canonical_file)
    } else {
        None
    }
}

fn mime_for_path(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "wasm" => "application/wasm",
        "ttf" => "font/ttf",
        "woff2" => "font/woff2",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::demo::DemoGenerator;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TestServer {
        addr: SocketAddr,
        hub: Arc<ClientHub>,
        shutdown: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl TestServer {
        fn start() -> Self {
            Self::start_with_config(ServerConfig::default())
        }

        fn start_with_config(config: ServerConfig) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let source = DemoGenerator::new().next_source(1_735_416_000);
            let providers = DashProviders {
                standard: Arc::new(Mutex::new(DashboardProvider::new(source.clone()).unwrap())),
                widgets: Arc::new(Mutex::new(WidgetModeProvider::new(source).unwrap())),
            };
            let hub = Arc::new(ClientHub::new());
            let shutdown = Arc::new(AtomicBool::new(false));
            let web_root = std::env::temp_dir();

            let hub_c = Arc::clone(&hub);
            let shutdown_c = Arc::clone(&shutdown);
            let handle = thread::spawn(move || {
                let _ = serve_listener_with_config(
                    listener,
                    web_root,
                    providers,
                    hub_c,
                    shutdown_c,
                    config,
                );
            });
            Self {
                addr,
                hub,
                shutdown,
                handle: Some(handle),
            }
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.shutdown.store(true, Ordering::Relaxed);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    fn ws_upgrade_raw(addr: SocketAddr, trailing: &[u8]) -> TcpStream {
        ws_upgrade_path_raw(addr, "/ws", trailing)
    }

    fn ws_upgrade_path_raw(addr: SocketAddr, path: &str, trailing: &[u8]) -> TcpStream {
        let mut sock = TcpStream::connect(addr).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        sock.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        let mut wire = req.into_bytes();
        wire.extend_from_slice(trailing);
        sock.write_all(&wire).unwrap();
        sock.flush().unwrap();

        // Read HTTP 101 response byte-by-byte up to \r\n\r\n so client preserves WS bytes.
        let mut resp = Vec::new();
        let mut b = [0u8; 1];
        while !resp.ends_with(b"\r\n\r\n") {
            let n = sock.read(&mut b).unwrap();
            assert!(n > 0, "unexpected EOF during 101 handshake");
            resp.push(b[0]);
        }
        let resp_str = std::str::from_utf8(&resp).unwrap();
        assert!(resp_str.starts_with("HTTP/1.1 101 "), "got {resp_str}");
        sock
    }

    fn drain_initial_snapshot(ws: &mut WebSocket<TcpStream>) {
        for i in 0..18 {
            let msg = ws.read().unwrap_or_else(|e| panic!("snapshot frame {i}: {e}"));
            assert!(matches!(msg, Message::Binary(_)), "expected binary snapshot frame {i}");
        }
    }

    fn encode_masked_ws_frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(14 + payload.len());
        out.push((if fin { 0x80 } else { 0x00 }) | (opcode & 0x0f));
        let len = payload.len();
        if len < 126 {
            out.push(0x80 | (len as u8));
        } else if len <= u16::MAX as usize {
            out.push(0x80 | 126);
            out.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            out.push(0x80 | 127);
            out.extend_from_slice(&(len as u64).to_be_bytes());
        }
        let mask = [0x12u8, 0x34, 0x56, 0x78];
        out.extend_from_slice(&mask);
        for (i, &b) in payload.iter().enumerate() {
            out.push(b ^ mask[i % 4]);
        }
        out
    }

    #[test]
    fn static_path_traversal_refused_and_origin_guard() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("ygg-static-{}-{nanos}", std::process::id()));
        let pkg = root.join("pkg");
        fs::create_dir_all(&pkg).unwrap();
        let js_file = pkg.join("thing_web.js");
        fs::write(&js_file, b"export default function() {}").unwrap();

        let outside = std::env::temp_dir().join(format!("ygg-secret-{}-{nanos}.txt", std::process::id()));
        fs::write(&outside, b"secret").unwrap();

        assert!(resolve_static_path(&root, "/pkg/thing_web.js").is_some());
        assert_eq!(resolve_static_path(&root, "/pkg/../../secret.txt"), None);
        assert_eq!(resolve_static_path(&root, "/pkg/%2e%2e/secret.txt"), None);
        assert_eq!(resolve_static_path(&root, "/pkg/..\\secret.txt"), None);
        assert_eq!(resolve_static_path(&root, "/pkg/\0bad"), None);

        assert!(is_allowed_ws_origin(None, Some("10.77.0.1:18890")));
        assert!(is_allowed_ws_origin(Some("http://10.77.0.1:18890"), Some("10.77.0.1:18890")));
        assert!(is_allowed_ws_origin(Some("http://[::1]:18890"), Some("[::1]:18890")));
        assert!(!is_allowed_ws_origin(Some("http://evil.example"), Some("10.77.0.1:18890")));
        assert!(!is_allowed_ws_origin(Some("null"), Some("10.77.0.1:18890")));
        for bad_origin in [
            "http://10.77.0.1:18890/path",
            "http://10.77.0.1:18890?q=1",
            "http://10.77.0.1:18890#frag",
            "http://10.77.0.1:18890\\evil",
            "http://user@10.77.0.1:18890",
            "http://10.77.0.1:18890\t",
            "http://10.77.0.1:18890,http://evil.example",
        ] {
            assert!(
                !is_allowed_ws_origin(Some(bad_origin), Some("10.77.0.1:18890")),
                "must reject {bad_origin:?}"
            );
        }
        assert!(!is_allowed_ws_origin(
            Some("https://10.77.0.1:18890"),
            Some("10.77.0.1:18890")
        ));
        assert!(!is_allowed_ws_origin(
            Some("http://[::ffff:127.0.0.1]:18890"),
            Some("[::ffff:127.0.0.1]:18890")
        ));

        let wg_addr: SocketAddr = "10.77.0.1:18890".parse().unwrap();
        let wg_ok = ParsedHttpRequest {
            method: "GET".into(),
            target: "/ws".into(),
            version: "HTTP/1.1".into(),
            headers: vec![
                ("Host".into(), "10.77.0.1:18890".into()),
                ("Origin".into(), "http://10.77.0.1:18890".into()),
            ],
            leftover: vec![],
        };
        assert!(is_allowed_ws_request(&wg_ok, wg_addr, &[]));
        let rebind_req = ParsedHttpRequest {
            method: "GET".into(),
            target: "/ws".into(),
            version: "HTTP/1.1".into(),
            headers: vec![
                ("Host".into(), "evil.com:18890".into()),
                ("Origin".into(), "http://evil.com:18890".into()),
            ],
            leftover: vec![],
        };
        assert!(!is_allowed_ws_request(&rebind_req, wg_addr, &[]));
        let wrong_loopback_on_wg = ParsedHttpRequest {
            method: "GET".into(),
            target: "/ws".into(),
            version: "HTTP/1.1".into(),
            headers: vec![
                ("Host".into(), "localhost:18890".into()),
                ("Origin".into(), "http://localhost:18890".into()),
            ],
            leftover: vec![],
        };
        assert!(!is_allowed_ws_request(&wrong_loopback_on_wg, wg_addr, &[]));

        let srv = TestServer::start();
        let mut sock = TcpStream::connect(srv.addr).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let dup_req = format!(
            "GET /ws HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\nOrigin: http://{}\r\nOrigin: http://{}\r\n\r\n",
            srv.addr, srv.addr, srv.addr
        );
        sock.write_all(dup_req.as_bytes()).unwrap();
        let mut resp = String::new();
        sock.read_to_string(&mut resp).unwrap();
        assert!(resp.starts_with("HTTP/1.1 403 Forbidden"), "got {resp:?}");

        for (host_hdr, origin_hdr, expect_101) in [
            (format!("evil.com:{}", srv.addr.port()), Some(format!("http://evil.com:{}", srv.addr.port())), false),
            (format!("evil.com:{}", srv.addr.port()), None, false),
            (format!("{}", srv.addr), Some(format!("https://{}", srv.addr)), false),
            (format!("localhost:{}", srv.addr.port()), Some(format!("http://localhost:{}", srv.addr.port())), true),
        ] {
            let mut s = TcpStream::connect(srv.addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut req = format!(
                "GET /ws HTTP/1.1\r\nHost: {host_hdr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n"
            );
            if let Some(orig) = origin_hdr {
                req.push_str(&format!("Origin: {orig}\r\n"));
            }
            req.push_str("\r\n");
            s.write_all(req.as_bytes()).unwrap();
            let mut buf = [0u8; 256];
            let n = s.read(&mut buf).unwrap();
            let line = std::str::from_utf8(&buf[..n]).unwrap();
            if expect_101 {
                assert!(line.starts_with("HTTP/1.1 101 "), "expected 101, got {line:?}");
            } else {
                assert!(line.starts_with("HTTP/1.1 403 "), "expected 403, got {line:?}");
            }
        }

        let _ = fs::remove_file(&outside);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ws_evicted_client_closes_cleanly() {
        let srv = TestServer::start();
        let sock = ws_upgrade_raw(srv.addr, &[]);
        let mut ws = WebSocket::from_raw_socket(sock, Role::Client, None);
        drain_initial_snapshot(&mut ws);
        assert_eq!(srv.hub.client_count(), 1);

        // Overflow CLIENT_QUEUE_CAP (64) to evict the client from ClientHub.
        let overflow: Vec<Vec<u8>> = (0..70).map(|i| vec![i as u8]).collect();
        srv.hub.broadcast(&overflow);
        assert_eq!(srv.hub.client_count(), 0);

        // Server loop must see TryRecvError::Disconnected, close with 1008 Policy, and exit.
        let mut saw_1008 = false;
        for _ in 0..80 {
            match ws.read() {
                Ok(Message::Binary(_)) => continue,
                Ok(Message::Close(Some(cf))) => {
                    assert_eq!(cf.code, CloseCode::Policy);
                    assert_eq!(cf.reason, "Slow consumer");
                    saw_1008 = true;
                    break;
                }
                Ok(Message::Close(None)) | Err(_) => break,
                Ok(_) => {}
            }
        }
        assert!(saw_1008, "evicted slow client must close with 1008 Policy");
    }

    #[test]
    fn ws_oversized_message_over_16mib_rejected_and_closed() {
        let srv = TestServer::start();
        let sock = ws_upgrade_raw(srv.addr, &[]);
        let mut ws = WebSocket::from_raw_socket(sock, Role::Client, None);
        drain_initial_snapshot(&mut ws);

        // Send a 17 MiB fragmented binary message (two 8.5 MiB frames).
        let half = vec![0x42u8; 8 * 1024 * 1024 + 512 * 1024];
        let f1 = encode_masked_ws_frame(false, 0x02, &half);
        let f2 = encode_masked_ws_frame(true, 0x00, &half);
        {
            let raw = ws.get_mut();
            raw.write_all(&f1).unwrap();
            raw.write_all(&f2).unwrap();
            raw.flush().unwrap();
        }

        let closed = match ws.read() {
            Ok(Message::Close(_)) | Err(_) => true,
            _ => false,
        };
        assert!(closed, "17 MiB WS message must be rejected and closed");
    }

    #[test]
    fn http_pipelined_ws_frame_is_preserved() {
        let srv = TestServer::start();
        let ping_frame = encode_masked_ws_frame(true, 0x09, b"pipe");
        let sock = ws_upgrade_raw(srv.addr, &ping_frame);
        let mut ws = WebSocket::from_raw_socket(sock, Role::Client, None);
        drain_initial_snapshot(&mut ws);

        let reply = ws.read().unwrap();
        assert_eq!(reply, Message::Pong(b"pipe".to_vec().into()));
    }

    #[test]
    fn http_extra_tokens_bad_version_and_header_deadline() {
        let srv = TestServer::start();

        for bad_req in [
            "GET /healthz HTTP/1.1 EXTRA\r\nHost: localhost\r\n\r\n",
            "GET /healthz GARBAGE\r\nHost: localhost\r\n\r\n",
        ] {
            let mut sock = TcpStream::connect(srv.addr).unwrap();
            sock.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            sock.write_all(bad_req.as_bytes()).unwrap();
            let mut resp = String::new();
            sock.read_to_string(&mut resp).unwrap();
            assert!(
                resp.starts_with("HTTP/1.1 400 Bad Request"),
                "expected 400 for {bad_req:?}, got {resp:?}"
            );
        }

        // Slowloris total header deadline: trickle 1 byte every 30ms with 120ms deadline.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let client = thread::spawn(move || {
            let mut c = TcpStream::connect(addr).unwrap();
            for b in b"GET /healthz HTTP/1.1\r\nHost: slow\r\n" {
                if c.write_all(&[*b]).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(30));
            }
        });
        let (mut server_sock, _) = listener.accept().unwrap();
        let start = Instant::now();
        let res = read_http_request_with_timeout(&mut server_sock, Duration::from_millis(120));
        assert!(matches!(res, Err(HttpReadError::TimedOut)));
        assert!(start.elapsed() < Duration::from_secs(1));
        drop(server_sock);
        let _ = client.join();
    }

    #[test]
    fn active_conn_guard_releases_on_drop_and_respects_limit() {
        let counter = Arc::new(AtomicUsize::new(0));
        let g1 = ActiveConnGuard::try_acquire(Arc::clone(&counter), 2).unwrap();
        let g2 = ActiveConnGuard::try_acquire(Arc::clone(&counter), 2).unwrap();
        assert!(ActiveConnGuard::try_acquire(Arc::clone(&counter), 2).is_none());
        assert_eq!(counter.load(Ordering::Relaxed), 2);
        drop(g1);
        assert_eq!(counter.load(Ordering::Relaxed), 1);
        drop(g2);
        assert_eq!(counter.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn ws_standard_and_widgets_modes_are_strictly_isolated() {
        use thing_contract::{WIDGET_MANIFEST_KEY, WIDGET_MANIFEST_SCHEMA};
        use thing_contract::wire::ws::Frame;

        let srv = TestServer::start();

        let std_sock = ws_upgrade_path_raw(srv.addr, "/ws", &[]);
        let mut std_ws = WebSocket::from_raw_socket(std_sock, Role::Client, None);
        let mut std_frames = Vec::with_capacity(18);
        for _ in 0..18 {
            let Message::Binary(bytes) = std_ws.read().unwrap() else {
                panic!("expected binary frame on /ws");
            };
            std_frames.push(ws::decode(&bytes).unwrap());
        }
        assert!(
            std_frames.iter().any(|f| matches!(
                f,
                Frame::MountSurface { surface_key, .. } if surface_key == "thing:surface:yggdrasil.dash.main"
            )),
            "/ws must mount main surface"
        );
        assert!(
            std_frames.iter().all(|f| !matches!(
                f,
                Frame::AdmitState { record_key, .. } if record_key == WIDGET_MANIFEST_KEY
            )),
            "/ws must NEVER emit widget manifest"
        );

        let wid_sock = ws_upgrade_path_raw(srv.addr, "/ws?mode=widgets", &[]);
        let mut wid_ws = WebSocket::from_raw_socket(wid_sock, Role::Client, None);
        let mut wid_frames = Vec::with_capacity(25);
        for _ in 0..25 {
            let Message::Binary(bytes) = wid_ws.read().unwrap() else {
                panic!("expected binary frame on /ws?mode=widgets");
            };
            wid_frames.push(ws::decode(&bytes).unwrap());
        }
        assert!(matches!(
            &wid_frames[0],
            Frame::SchemaCatalog { schema_name, .. } if schema_name == WIDGET_MANIFEST_SCHEMA
        ));
        assert!(matches!(
            &wid_frames[1],
            Frame::AdmitState { record_key, .. } if record_key == WIDGET_MANIFEST_KEY
        ));
        assert!(
            wid_frames.iter().all(|f| !matches!(
                f,
                Frame::MountSurface { .. }
            )),
            "/ws?mode=widgets must not emit MountSurface"
        );
        assert!(
            wid_frames.iter().all(|f| !matches!(
                f,
                Frame::AdmitContract { record_key, .. } if record_key == "thing:surface:yggdrasil.dash.main"
            )),
            "/ws?mode=widgets must NEVER emit main surface"
        );

        assert_eq!(srv.hub.client_count_mode(WsMode::Standard), 1);
        assert_eq!(srv.hub.client_count_mode(WsMode::Widgets), 1);

        // Broadcast on Widgets must only reach wid_ws, never std_ws (and vice versa).
        srv.hub.broadcast_mode(WsMode::Widgets, &[vec![0xAA, 0xBB]]);
        assert_eq!(wid_ws.read().unwrap(), Message::Binary(vec![0xAA, 0xBB].into()));
        let std_ping = encode_masked_ws_frame(true, 0x09, b"chk-std");
        std_ws.get_mut().write_all(&std_ping).unwrap();
        assert_eq!(std_ws.read().unwrap(), Message::Pong(b"chk-std".to_vec().into()));

        srv.hub.broadcast_mode(WsMode::Standard, &[vec![0xCC, 0xDD]]);
        assert_eq!(std_ws.read().unwrap(), Message::Binary(vec![0xCC, 0xDD].into()));
        let wid_ping = encode_masked_ws_frame(true, 0x09, b"chk-wid");
        wid_ws.get_mut().write_all(&wid_ping).unwrap();
        assert_eq!(wid_ws.read().unwrap(), Message::Pong(b"chk-wid".to_vec().into()));
    }

    #[test]
    fn parse_ws_mode_uses_last_wins_for_duplicate_params() {
        assert_eq!(parse_ws_mode("/ws"), WsMode::Standard);
        assert_eq!(parse_ws_mode("/ws?mode=widgets"), WsMode::Widgets);
        assert_eq!(
            parse_ws_mode("/ws?mode=widgets&mode=standard"),
            WsMode::Standard
        );
        assert_eq!(
            parse_ws_mode("/ws?mode=standard&mode=widgets"),
            WsMode::Widgets
        );
    }

    #[test]
    fn ws_widget_open_surface_delivers_updated_inspector_state_before_reply() {
        use cultcache_rs::DatabaseEntry;
        use thing_contract::{
            CommandInvocation, CommandResult, EMPTY_PAYLOAD_SCHEMA, Outcome, RecordPayload,
            SurfaceDocument, wire,
        };
        use crate::PROVIDER_ID;
        use crate::model::{InspectorState, KEY_INSPECTOR};
        use crate::surface::CMD_OPEN_INSPECTOR;

        let srv = TestServer::start();
        let wid_sock = ws_upgrade_path_raw(srv.addr, "/ws?mode=widgets", &[]);
        let mut wid_ws = WebSocket::from_raw_socket(wid_sock, Role::Client, None);

        let mut games_doc: Option<SurfaceDocument> = None;
        for _ in 0..25 {
            let Message::Binary(bytes) = wid_ws.read().unwrap() else {
                panic!("expected binary frame");
            };
            if let ws::Frame::AdmitContract {
                schema_name,
                record_key,
                payload,
                ..
            } = ws::decode(&bytes).unwrap()
            {
                if schema_name == SurfaceDocument::SCHEMA_NAME
                    && record_key == "thing:surface:yggdrasil.dash.games"
                {
                    games_doc = Some(cultcache_rs::decode_payload::<SurfaceDocument>(&payload).unwrap());
                }
            }
        }
        let games_doc = games_doc.expect("games SurfaceDocument");
        assert!(games_doc.commands.iter().any(|c| c.id == CMD_OPEN_INSPECTOR));

        let inv = CommandInvocation {
            invocation_id: "00000000-0000-4000-8000-000000000901".to_string(),
            surface_key: games_doc.record_key(),
            surface_version: games_doc.version,
            command: CMD_OPEN_INSPECTOR.to_string(),
            payload: RecordPayload {
                schema: EMPTY_PAYLOAD_SCHEMA.to_string(),
                bytes: vec![0x90],
            },
            captured: Vec::new(),
            client: "test.widgets".to_string(),
            issued_at: "2026-12-30T18:00:00Z".to_string(),
            delegation: None,
            source: "src".to_string(),
            items: Vec::new(),
            arg: Some("incidents".to_string()),
        };
        let (_, inv_payload) = wire::encode_invocation(&inv).unwrap();
        let ws_inv = ws::encode(&ws::Frame::CommandInvocation {
            provider_id: PROVIDER_ID.to_string(),
            payload: inv_payload,
        })
        .unwrap();
        wid_ws.send(Message::Binary(ws_inv.into())).unwrap();

        let mut seen_inspector_state = false;
        let mut seen_inspector_contract = false;
        let mut saw_open_surface_reply = false;
        for _ in 0..8 {
            let Message::Binary(bytes) = wid_ws.read().unwrap() else {
                panic!("expected binary reply/broadcast");
            };
            match ws::decode(&bytes).unwrap() {
                ws::Frame::AdmitContract {
                    schema_name,
                    record_key,
                    ..
                } if schema_name == SurfaceDocument::SCHEMA_NAME
                    && record_key == "thing:surface:yggdrasil.dash.inspector" =>
                {
                    assert!(!saw_open_surface_reply, "inspector contract arrived AFTER OpenSurface reply");
                    seen_inspector_contract = true;
                }
                ws::Frame::AdmitState {
                    schema_name,
                    record_key,
                    ..
                } if schema_name == <InspectorState as cultcache_rs::DatabaseEntry>::SCHEMA_NAME
                    && record_key == KEY_INSPECTOR =>
                {
                    assert!(!saw_open_surface_reply, "inspector state arrived AFTER OpenSurface reply");
                    seen_inspector_state = true;
                }
                ws::Frame::AdmitContract {
                    schema_name,
                    payload,
                    ..
                } if schema_name == CommandResult::SCHEMA_NAME => {
                    let res = wire::decode_result(&payload).unwrap();
                    assert!(matches!(res.outcome(), Outcome::Completed(_)));
                    saw_open_surface_reply = true;
                    break;
                }
                _ => {}
            }
        }
        assert!(
            !seen_inspector_contract,
            "inspector OpenSurface must NOT emit redundant 0x02 AdmitContract rebuild"
        );
        assert!(seen_inspector_state, "missing inspector AdmitState before OpenSurface reply");
        assert!(saw_open_surface_reply, "missing OpenSurface CommandResult");
    }

    #[test]
    fn ws_malformed_0x10_and_text_close_with_1002_and_standard_mode_flushes_rx_before_reply() {
        use cultcache_rs::DatabaseEntry;
        use thing_contract::{
            CommandInvocation, CommandResult, EMPTY_PAYLOAD_SCHEMA, Outcome, RecordPayload,
            Version, wire,
        };
        use crate::PROVIDER_ID;
        use crate::surface::CMD_WINDOW;

        let srv = TestServer::start();

        // 1. Malformed 0x10 frame closes with 1002 ProtocolError
        let bad_sock = ws_upgrade_raw(srv.addr, &[]);
        let mut bad_ws = WebSocket::from_raw_socket(bad_sock, Role::Client, None);
        drain_initial_snapshot(&mut bad_ws);
        let malformed_0x10 = ws::encode(&ws::Frame::CommandInvocation {
            provider_id: PROVIDER_ID.to_string(),
            payload: vec![0xc0],
        })
        .unwrap();
        bad_ws.send(Message::Binary(malformed_0x10.into())).unwrap();
        match bad_ws.read().unwrap() {
            Message::Close(Some(cf)) => assert_eq!(cf.code, CloseCode::Protocol),
            other => panic!("expected 1002 Close on malformed 0x10, got {other:?}"),
        }

        // 2. Unexpected text frame closes with 1002 ProtocolError
        let txt_sock = ws_upgrade_raw(srv.addr, &[]);
        let mut txt_ws = WebSocket::from_raw_socket(txt_sock, Role::Client, None);
        drain_initial_snapshot(&mut txt_ws);
        txt_ws.send(Message::Text("hello".into())).unwrap();
        match txt_ws.read().unwrap() {
            Message::Close(Some(cf)) => assert_eq!(cf.code, CloseCode::Protocol),
            other => panic!("expected 1002 Close on text frame, got {other:?}"),
        }

        // 3. Standard mode (/ws) flushes rx broadcasts BEFORE sending CommandResult reply
        let std_sock = ws_upgrade_raw(srv.addr, &[]);
        let mut std_ws = WebSocket::from_raw_socket(std_sock, Role::Client, None);
        drain_initial_snapshot(&mut std_ws);

        let inv = CommandInvocation {
            invocation_id: "00000000-0000-4000-8000-000000000902".to_string(),
            surface_key: "thing:surface:yggdrasil.dash.main".to_string(),
            surface_version: Version::try_new(1).unwrap(),
            command: CMD_WINDOW.to_string(),
            payload: RecordPayload {
                schema: EMPTY_PAYLOAD_SCHEMA.to_string(),
                bytes: vec![0x90],
            },
            captured: Vec::new(),
            client: "test.standard".to_string(),
            issued_at: "2026-12-30T18:00:00Z".to_string(),
            delegation: None,
            source: "src".to_string(),
            items: Vec::new(),
            arg: Some("1h".to_string()),
        };
        let (_, inv_payload) = wire::encode_invocation(&inv).unwrap();
        let ws_inv = ws::encode(&ws::Frame::CommandInvocation {
            provider_id: PROVIDER_ID.to_string(),
            payload: inv_payload,
        })
        .unwrap();
        std_ws.send(Message::Binary(ws_inv.into())).unwrap();

        let mut saw_state_before_reply = false;
        let mut saw_reply = false;
        for _ in 0..10 {
            let Message::Binary(bytes) = std_ws.read().unwrap() else {
                panic!("expected binary frame");
            };
            match ws::decode(&bytes).unwrap() {
                ws::Frame::AdmitState { .. } => {
                    assert!(
                        !saw_reply,
                        "standard-mode AdmitState broadcast arrived AFTER CommandResult"
                    );
                    saw_state_before_reply = true;
                }
                ws::Frame::AdmitContract {
                    schema_name,
                    payload,
                    ..
                } if schema_name == CommandResult::SCHEMA_NAME => {
                    let res = wire::decode_result(&payload).unwrap();
                    assert!(matches!(res.outcome(), Outcome::Completed(_)));
                    saw_reply = true;
                    break;
                }
                _ => {}
            }
        }
        assert!(
            saw_state_before_reply,
            "standard mode must flush AdmitState broadcasts before CommandResult"
        );
        assert!(saw_reply, "missing CommandResult in standard mode");
    }

    #[test]
    fn allowed_origins_supports_wss_reverse_proxy_and_rejects_downgrade() {
        fn send_upgrade(addr: SocketAddr, host: &str, origin: Option<&str>) -> String {
            let mut sock = TcpStream::connect(addr).unwrap();
            sock.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut req = format!(
                "GET /ws HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n"
            );
            if let Some(orig) = origin {
                req.push_str(&format!("Origin: {orig}\r\n"));
            }
            req.push_str("\r\n");
            sock.write_all(req.as_bytes()).unwrap();
            let mut buf = [0u8; 256];
            let n = sock.read(&mut buf).unwrap();
            std::str::from_utf8(&buf[..n]).unwrap().to_string()
        }

        // Default (empty allowed_origins): https://dash.example.com and https://<bound> both 403.
        let default_srv = TestServer::start();
        let resp = send_upgrade(default_srv.addr, "dash.example.com", Some("https://dash.example.com"));
        assert!(resp.starts_with("HTTP/1.1 403 "), "expected 403 without allowlist, got {resp:?}");
        let resp_bound_https = send_upgrade(
            default_srv.addr,
            &default_srv.addr.to_string(),
            Some(&format!("https://{}", default_srv.addr)),
        );
        assert!(
            resp_bound_https.starts_with("HTTP/1.1 403 "),
            "expected 403 for https://<bound> without allowlist, got {resp_bound_https:?}"
        );
        drop(default_srv);

        // Allowlisted https://dash.example.com: passes 101 for https://dash.example.com + Host: dash.example.com
        // (and explicit :443), while http://dash.example.com stays 403 (no scheme downgrade!).
        let srv = TestServer::start_with_config(ServerConfig {
            allowed_origins: vec!["https://dash.example.com".to_string()],
            ..ServerConfig::default()
        });
        let ok_portless = send_upgrade(srv.addr, "dash.example.com", Some("https://dash.example.com"));
        assert!(ok_portless.starts_with("HTTP/1.1 101 "), "expected 101, got {ok_portless:?}");
        let ok_443 = send_upgrade(srv.addr, "dash.example.com:443", Some("https://dash.example.com"));
        assert!(ok_443.starts_with("HTTP/1.1 101 "), "expected 101 for :443, got {ok_443:?}");
        let downgrade = send_upgrade(srv.addr, "dash.example.com", Some("http://dash.example.com"));
        assert!(downgrade.starts_with("HTTP/1.1 403 "), "expected 403 on http downgrade, got {downgrade:?}");
        let wrong_origin = send_upgrade(srv.addr, "dash.example.com", Some("https://evil.example.com"));
        assert!(wrong_origin.starts_with("HTTP/1.1 403 "), "expected 403 on wrong origin, got {wrong_origin:?}");

        assert!(is_valid_allowed_origin("https://dash.example.com"));
        assert!(is_valid_allowed_origin("http://localhost:5173"));
        assert!(!is_valid_allowed_origin(""));
        assert!(!is_valid_allowed_origin("null"));
        assert!(!is_valid_allowed_origin("https://dash.example.com/path"));
        assert!(!is_valid_allowed_origin("wss://dash.example.com"));
    }

    #[test]
    fn ws_keepalive_evicts_silent_peer_and_frees_slot() {
        let srv = TestServer::start_with_config(ServerConfig {
            ping_interval: Duration::from_millis(40),
            pong_timeout: Duration::from_millis(120),
            ..ServerConfig::default()
        });

        // Silent peer uses raw TcpStream (unlike tungstenite::WebSocket::read(), which auto-replies Pong)
        // so Pings go unanswered and server must evict with 1001 Away ("Ping timeout") + unregister.
        {
            let mut tcp = TcpStream::connect(srv.addr).unwrap();
            tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let req = format!(
                "GET /ws HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
                srv.addr
            );
            tcp.write_all(req.as_bytes()).unwrap();
            let mut total = Vec::new();
            let mut buf = [0u8; 4096];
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
            assert!(total.starts_with(b"HTTP/1.1 101 "));
            assert!(
                total.windows(2).any(|w| w == [0x89, 0x00]),
                "server must send Ping on idle timeout"
            );
            assert!(
                total
                    .windows(16)
                    .any(|w| w == b"\x88\x0e\x03\xe9Ping timeout"),
                "silent peer must close with 1001 Away (Ping timeout)"
            );
        }

        let mut freed = false;
        for _ in 0..25 {
            if srv.hub.client_count() == 0 {
                freed = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(freed, "ClientHub must unregister evicted silent peer");

        // Live client replying Pong survives past pong_timeout (220ms > 120ms).
        let sock = ws_upgrade_raw(srv.addr, &[]);
        let mut live = WebSocket::from_raw_socket(sock, Role::Client, None);
        drain_initial_snapshot(&mut live);
        let _ = live.get_mut().set_read_timeout(Some(Duration::from_millis(60)));
        let start = Instant::now();
        let mut pongs_sent = 0usize;
        while start.elapsed() < Duration::from_millis(220) {
            match live.read() {
                Ok(Message::Ping(p)) => {
                    live.send(Message::Pong(p)).unwrap();
                    pongs_sent += 1;
                }
                Ok(Message::Binary(_)) => {}
                Ok(Message::Close(cf)) => panic!("live client must not be evicted: {cf:?}"),
                Err(tungstenite::Error::Io(ref e))
                    if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {}
                Err(e) => panic!("unexpected live client error: {e}"),
                Ok(other) => panic!("unexpected live client message: {other:?}"),
            }
        }
        assert!(pongs_sent >= 1, "expected at least one Ping/Pong exchange");
        assert_eq!(srv.hub.client_count(), 1);
    }
}
