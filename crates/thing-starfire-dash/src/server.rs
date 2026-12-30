//! Bounded thread-per-client std::net HTTP + WebSocket server (`GET /healthz`, `GET /ws`,
//! `GET /ws?mode=widgets`).

use std::collections::HashMap;
use std::io::{Cursor, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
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
use tungstenite::protocol::{Role, WebSocketConfig};

use crate::provider::StarfireWidgetProvider;

const MAX_CLIENTS: usize = 32;
const MAX_HTTP_HEADER_BYTES: usize = 8 * 1024;
const HTTP_READ_TIMEOUT: Duration = Duration::from_secs(5);
const WS_POLL_TIMEOUT: Duration = Duration::from_millis(15);
const CLIENT_QUEUE_CAP: usize = 64;

#[derive(Default)]
pub struct ClientHub {
    next_id: AtomicU64,
    clients: Mutex<HashMap<u64, SyncSender<Vec<u8>>>>,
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
        let mut guard = self.clients.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= MAX_CLIENTS {
            return None;
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = mpsc::sync_channel(CLIENT_QUEUE_CAP);
        guard.insert(id, tx);
        Some((id, rx))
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
        for (&id, tx) in guard.iter() {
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
    let listener = TcpListener::bind(bind_addr)?;
    serve_listener(listener, provider, hub, shutdown)
}

pub fn serve_listener(
    listener: TcpListener,
    provider: Arc<Mutex<StarfireWidgetProvider>>,
    hub: Arc<ClientHub>,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    let _ = listener.set_nonblocking(true);
    let active_http = Arc::new(AtomicUsize::new(0));

    while !shutdown.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                let Some(guard) =
                    ActiveConnGuard::try_acquire(Arc::clone(&active_http), MAX_CLIENTS * 2)
                else {
                    drop(stream);
                    continue;
                };
                let provider = Arc::clone(&provider);
                let hub = Arc::clone(&hub);
                let shutdown = Arc::clone(&shutdown);
                let _ = spawn_conn(guard, move || {
                    handle_connection(stream, &provider, &hub, &shutdown);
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
    provider: &Arc<Mutex<StarfireWidgetProvider>>,
    hub: &Arc<ClientHub>,
    shutdown: &AtomicBool,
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
        handle_ws_upgrade(stream, req, provider, hub, shutdown);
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
        let _ = stream.set_read_timeout(Some(remaining));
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
    provider: &Arc<Mutex<StarfireWidgetProvider>>,
    hub: &Arc<ClientHub>,
    shutdown: &AtomicBool,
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

    if !is_allowed_ws_origin(req.header("origin"), req.header("host")) {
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

    let Some((client_id, rx)) = hub.register() else {
        let _ = write_http_text(
            &mut stream,
            503,
            "Service Unavailable",
            "max websocket clients reached\n",
        );
        return;
    };

    if write_ws_handshake_response(&mut stream, &response).is_err() {
        hub.unregister(client_id);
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
        while rx.try_recv().is_ok() {}
        guard.snapshot_frames()
    };
    match initial {
        Ok(frames) => {
            for frame in frames {
                if socket.send(Message::Binary(frame.into())).is_err() {
                    hub.unregister(client_id);
                    return;
                }
            }
        }
        Err(_) => {
            hub.unregister(client_id);
            return;
        }
    }

    'ws_loop: while !shutdown.load(Ordering::Relaxed) {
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
                        if !disp.broadcasts.is_empty() {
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
                        }
                        if socket.send(Message::Binary(disp.reply.into())).is_err() {
                            break 'ws_loop;
                        }
                    }
                    Err(_) => {
                        // Ignore malformed 0x10 frame without crashing the server.
                    }
                }
            }
            Ok(Message::Ping(payload)) => {
                if socket.send(Message::Pong(payload)).is_err() {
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
            Err(_) => {
                let _ = socket.close(None);
                let _ = socket.flush();
                break 'ws_loop;
            }
        }
    }

    hub.unregister(client_id);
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

/// Validates CSWSH same-host origin policy (`Origin` absent -> allowed for native clients;
/// `Origin` present -> authority must match `Host` header case-insensitively).
pub fn is_allowed_ws_origin(origin: Option<&str>, host: Option<&str>) -> bool {
    let Some(origin) = origin else {
        return true;
    };
    let Some(host) = host else {
        return false;
    };
    let origin = origin.trim();
    let rest = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"));
    let Some(rest) = rest else {
        return false;
    };
    let origin_authority = rest.split('/').next().unwrap_or("");
    !origin_authority.is_empty() && origin_authority.eq_ignore_ascii_case(host.trim())
}
