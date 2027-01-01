//! Bounded thread-per-client std::net HTTP + WebSocket server (`GET /healthz`, `GET /ws`,
//! `GET /ws?mode=widgets`).

use std::collections::HashMap;
use std::io::{Cursor, ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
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

use crate::provider::StarfireWidgetProvider;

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

struct ClientEntry {
    tx: SyncSender<Vec<u8>>,
    queued_bytes: Arc<AtomicUsize>,
    slow_consumer: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct ClientHub {
    next_id: AtomicU64,
    clients: Mutex<HashMap<u64, ClientEntry>>,
}

impl ClientHub {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn client_count(&self) -> usize {
        self.clients
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    pub fn register(&self) -> Option<(u64, mpsc::Receiver<Vec<u8>>)> {
        self.register_tracked().map(|(id, rx, _, _)| (id, rx))
    }

    fn register_tracked(
        &self,
    ) -> Option<(u64, mpsc::Receiver<Vec<u8>>, Arc<AtomicUsize>, Arc<AtomicBool>)> {
        let mut guard = self.clients.lock().unwrap_or_else(|e| e.into_inner());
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
        let mut guard = self.clients.lock().unwrap_or_else(|e| e.into_inner());
        guard.remove(&id);
    }

    pub fn broadcast(&self, frames: &[Vec<u8>]) {
        if frames.is_empty() {
            return;
        }
        let mut drop_ids = Vec::new();
        let mut guard = self.clients.lock().unwrap_or_else(|e| e.into_inner());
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
    provider: Arc<Mutex<StarfireWidgetProvider>>,
    hub: Arc<ClientHub>,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    serve_with_config(bind_addr, provider, hub, shutdown, ServerConfig::default())
}

pub fn serve_with_config(
    bind_addr: SocketAddr,
    provider: Arc<Mutex<StarfireWidgetProvider>>,
    hub: Arc<ClientHub>,
    shutdown: Arc<AtomicBool>,
    config: ServerConfig,
) -> Result<()> {
    let listener = TcpListener::bind(bind_addr)?;
    serve_listener_with_config(listener, provider, hub, shutdown, config)
}

pub fn serve_listener(
    listener: TcpListener,
    provider: Arc<Mutex<StarfireWidgetProvider>>,
    hub: Arc<ClientHub>,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    serve_listener_with_config(listener, provider, hub, shutdown, ServerConfig::default())
}

pub fn serve_listener_with_config(
    listener: TcpListener,
    provider: Arc<Mutex<StarfireWidgetProvider>>,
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
                let provider = Arc::clone(&provider);
                let hub = Arc::clone(&hub);
                let shutdown = Arc::clone(&shutdown);
                let allowed_origins = Arc::clone(&allowed_origins);
                let _ = spawn_conn(guard, move || {
                    handle_connection(
                        stream,
                        bound_addr,
                        &provider,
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
    client_id: u64,
}

impl Drop for ClientRegistrationGuard {
    fn drop(&mut self) {
        self.hub.unregister(self.client_id);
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
        .name("starfire-dash-conn".to_string())
        .spawn(move || {
            let _guard = guard;
            f();
        })
}

fn handle_connection(
    mut stream: TcpStream,
    bound_addr: SocketAddr,
    provider: &Arc<Mutex<StarfireWidgetProvider>>,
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
            let _ = write_http_text(
                &mut stream,
                431,
                "Request Header Fields Too Large",
                "headers too large\n",
            );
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
            provider,
            hub,
            shutdown,
            allowed_origins,
            ping_interval,
            pong_timeout,
        );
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
    let mut buf = Vec::with_capacity(1024);
    let mut byte = [0u8; 1024];
    let mut header_end = None;
    let deadline = Instant::now() + HTTP_READ_TIMEOUT;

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

fn handle_ws_upgrade(
    mut stream: TcpStream,
    req: ParsedHttpRequest,
    bound_addr: SocketAddr,
    provider: &Arc<Mutex<StarfireWidgetProvider>>,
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
        let _ = write_http_text(
            &mut stream,
            426,
            "Upgrade Required",
            "expected WebSocket upgrade\n",
        );
        return;
    }

    if !is_allowed_ws_request(&req, bound_addr, allowed_origins) {
        let _ = write_http_text(
            &mut stream,
            403,
            "Forbidden",
            "cross-origin websocket rejected\n",
        );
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
            let _ = write_http_text(
                &mut stream,
                400,
                "Bad Request",
                "invalid websocket handshake\n",
            );
            return;
        }
    };

    let Some((client_id, rx, queued_bytes, slow_consumer)) = hub.register_tracked() else {
        let _ = write_http_text(
            &mut stream,
            503,
            "Service Unavailable",
            "max websocket clients reached\n",
        );
        return;
    };
    let _reg_guard = ClientRegistrationGuard {
        hub: Arc::clone(hub),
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

    let initial = {
        let guard = provider.lock().unwrap_or_else(|e| e.into_inner());
        while let Ok(frame) = rx.try_recv() {
            queued_bytes.fetch_sub(frame.len(), Ordering::AcqRel);
        }
        guard.snapshot_frames()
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
                let outcome = {
                    let mut guard = provider.lock().unwrap_or_else(|e| e.into_inner());
                    let outcome = guard.handle_invocation_frame(&bytes);
                    if let Ok(ref disp) = outcome {
                        hub.broadcast(&disp.broadcasts);
                    }
                    outcome
                };
                match outcome {
                    Ok(disp) => {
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

fn write_http_text(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    body: &str,
) -> std::io::Result<()> {
    write_http_bytes(
        stream,
        status,
        reason,
        "text/plain; charset=utf-8",
        body.as_bytes(),
    )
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_guard_hardening_rejects_smuggling_and_mapped_ipv6() {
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
        let dup_req = ParsedHttpRequest {
            method: "GET".into(),
            target: "/ws".into(),
            version: "HTTP/1.1".into(),
            headers: vec![
                ("Host".into(), "10.77.0.1:18890".into()),
                ("Origin".into(), "http://10.77.0.1:18890".into()),
                ("Origin".into(), "http://10.77.0.1:18890".into()),
            ],
            leftover: vec![],
        };
        assert!(!is_allowed_ws_request(&dup_req, wg_addr, &[]));

        // DNS rebinding Host validation: bound non-loopback accepts bound IP:port, rejects evil.com or localhost.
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
        for (host_hdr, origin_hdr, expect_101) in [
            (format!("evil.com:{}", srv.addr.port()), Some(format!("http://evil.com:{}", srv.addr.port())), false),
            (format!("evil.com:{}", srv.addr.port()), None, false),
            (format!("{}", srv.addr), Some(format!("https://{}", srv.addr)), false),
            (format!("localhost:{}", srv.addr.port()), Some(format!("http://localhost:{}", srv.addr.port())), true),
        ] {
            let mut sock = TcpStream::connect(srv.addr).unwrap();
            sock.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut req = format!(
                "GET /ws HTTP/1.1\r\nHost: {host_hdr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n"
            );
            if let Some(orig) = origin_hdr {
                req.push_str(&format!("Origin: {orig}\r\n"));
            }
            req.push_str("\r\n");
            sock.write_all(req.as_bytes()).unwrap();
            let mut buf = [0u8; 256];
            let n = sock.read(&mut buf).unwrap();
            let line = std::str::from_utf8(&buf[..n]).unwrap();
            if expect_101 {
                assert!(line.starts_with("HTTP/1.1 101 "), "expected 101, got {line:?}");
            } else {
                assert!(line.starts_with("HTTP/1.1 403 "), "expected 403, got {line:?}");
            }
        }
    }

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
            use crate::collect::demo::DemoGenerator;
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let source = DemoGenerator::new().next_source(1_735_416_000);
            let provider = Arc::new(Mutex::new(StarfireWidgetProvider::new(source).unwrap()));
            let hub = Arc::new(ClientHub::new());
            let shutdown = Arc::new(AtomicBool::new(false));
            let hub_c = Arc::clone(&hub);
            let shutdown_c = Arc::clone(&shutdown);
            let handle = thread::spawn(move || {
                let _ = serve_listener_with_config(listener, provider, hub_c, shutdown_c, config);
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

    fn ws_connect_and_drain(addr: SocketAddr) -> WebSocket<TcpStream> {
        let mut sock = TcpStream::connect(addr).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        sock.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
        let req = format!(
            "GET /ws HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        sock.write_all(req.as_bytes()).unwrap();
        sock.flush().unwrap();
        let mut resp = Vec::new();
        let mut b = [0u8; 1];
        while !resp.ends_with(b"\r\n\r\n") {
            let n = sock.read(&mut b).unwrap();
            assert!(n > 0, "unexpected EOF during 101 handshake");
            resp.push(b[0]);
        }
        assert!(std::str::from_utf8(&resp).unwrap().starts_with("HTTP/1.1 101 "));
        let mut ws = WebSocket::from_raw_socket(sock, Role::Client, None);
        for i in 0..11 {
            let msg = ws.read().unwrap_or_else(|e| panic!("snapshot frame {i}: {e}"));
            assert!(matches!(msg, Message::Binary(_)));
        }
        ws
    }

    #[test]
    fn ws_malformed_0x10_and_text_close_with_1002_and_slow_consumer_1008() {
        use thing_contract::wire::ws::Frame;

        let srv = TestServer::start();

        // Malformed 0x10 payload closes with 1002 ProtocolError
        let mut bad_ws = ws_connect_and_drain(srv.addr);
        let malformed_0x10 = ws::encode(&Frame::CommandInvocation {
            provider_id: crate::PROVIDER_ID.to_string(),
            payload: vec![0xc0],
        })
        .unwrap();
        bad_ws.send(Message::Binary(malformed_0x10.into())).unwrap();
        match bad_ws.read().unwrap() {
            Message::Close(Some(cf)) => assert_eq!(cf.code, CloseCode::Protocol),
            other => panic!("expected 1002 Close on malformed 0x10, got {other:?}"),
        }

        // Text frame closes with 1002 ProtocolError
        let mut text_ws = ws_connect_and_drain(srv.addr);
        text_ws.send(Message::Text("hello".into())).unwrap();
        match text_ws.read().unwrap() {
            Message::Close(Some(cf)) => assert_eq!(cf.code, CloseCode::Protocol),
            other => panic!("expected 1002 Close on text frame, got {other:?}"),
        }

        // Queue overflow closes with 1008 Policy ("Slow consumer")
        let mut slow_ws = ws_connect_and_drain(srv.addr);
        let overflow: Vec<Vec<u8>> = (0..70).map(|i| vec![i as u8]).collect();
        srv.hub.broadcast(&overflow);
        assert_eq!(srv.hub.client_count(), 0);
        let mut saw_1008 = false;
        for _ in 0..80 {
            match slow_ws.read() {
                Ok(Message::Binary(_)) => continue,
                Ok(Message::Close(Some(cf))) => {
                    assert_eq!(cf.code, CloseCode::Policy);
                    assert_eq!(cf.reason, "Slow consumer");
                    saw_1008 = true;
                    break;
                }
                Ok(Message::Close(None)) | Err(_) => break,
                _ => {}
            }
        }
        assert!(saw_1008, "evicted slow consumer must close with 1008 Policy");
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
        let mut live = ws_connect_and_drain(srv.addr);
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
