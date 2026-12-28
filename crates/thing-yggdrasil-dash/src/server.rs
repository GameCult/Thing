//! Bounded thread-per-client std::net HTTP + WebSocket server (`GET /healthz`, `GET /ws`,
//! canonical-path-confined static `/`, `/pkg/*`, `/assets/*`, `/dist/*`).

use std::collections::HashMap;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use anyhow::Result;
use thing_contract::wire::ws;
use tungstenite::Message;
use tungstenite::WebSocket;
use tungstenite::handshake::server::create_response;
use tungstenite::protocol::Role;

use crate::provider::DashboardProvider;

const MAX_CLIENTS: usize = 32;
const MAX_HTTP_HEADER_BYTES: usize = 8 * 1024;
const HTTP_READ_TIMEOUT: Duration = Duration::from_secs(5);
const WS_POLL_TIMEOUT: Duration = Duration::from_millis(75);
const CLIENT_QUEUE_CAP: usize = 64;

static EMBEDDED_INDEX_HTML: &[u8] = include_bytes!("../assets/index.html");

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
    web_root: PathBuf,
    provider: Arc<Mutex<DashboardProvider>>,
    hub: Arc<ClientHub>,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    let listener = TcpListener::bind(bind_addr)?;
    let _ = listener.set_nonblocking(true);
    let active_http = Arc::new(AtomicUsize::new(0));

    while !shutdown.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                if active_http.load(Ordering::Relaxed) >= MAX_CLIENTS * 2 {
                    drop(stream);
                    continue;
                }
                let web_root = web_root.clone();
                let provider = Arc::clone(&provider);
                let hub = Arc::clone(&hub);
                let shutdown = Arc::clone(&shutdown);
                let active_http = Arc::clone(&active_http);
                active_http.fetch_add(1, Ordering::Relaxed);
                let _ = thread::Builder::new()
                    .name("ygg-dash-conn".to_string())
                    .spawn(move || {
                        let _guard = ActiveConnGuard(active_http);
                        handle_connection(stream, &web_root, &provider, &hub, &shutdown);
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
impl Drop for ActiveConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

fn handle_connection(
    mut stream: TcpStream,
    web_root: &Path,
    provider: &Arc<Mutex<DashboardProvider>>,
    hub: &Arc<ClientHub>,
    shutdown: &AtomicBool,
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
        Err(_) => {
            let _ = write_http_text(&mut stream, 400, "Bad Request", "bad request\n");
            return;
        }
    };

    if req.method != "GET" && req.method != "HEAD" {
        let _ = write_http_text(&mut stream, 405, "Method Not Allowed", "method not allowed\n");
        return;
    }

    let path_only = req.target.split('?').next().unwrap_or(&req.target);

    if path_only == "/healthz" {
        let body = if req.method == "HEAD" { "" } else { "ok\n" };
        let _ = write_http_text(&mut stream, 200, "OK", body);
        return;
    }

    if path_only == "/ws" {
        handle_ws_upgrade(stream, &req, provider, hub, shutdown);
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
        if let Some(file_path) = resolve_static_path(web_root, path_only) {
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
}

impl ParsedHttpRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

enum HttpReadError {
    TooLarge,
    Malformed,
}

fn read_http_request(stream: &mut TcpStream) -> std::result::Result<ParsedHttpRequest, HttpReadError> {
    let mut buf = Vec::with_capacity(1024);
    let mut byte = [0u8; 1024];
    let mut header_end = None;

    while buf.len() <= MAX_HTTP_HEADER_BYTES {
        let n = stream.read(&mut byte).map_err(|_| HttpReadError::Malformed)?;
        if n == 0 {
            return Err(HttpReadError::Malformed);
        }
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

    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let (k, v) = line.split_once(':').ok_or(HttpReadError::Malformed)?;
        headers.push((k.trim().to_string(), v.trim().to_string()));
    }

    Ok(ParsedHttpRequest {
        method,
        target,
        version,
        headers,
    })
}

fn handle_ws_upgrade(
    mut stream: TcpStream,
    req: &ParsedHttpRequest,
    provider: &Arc<Mutex<DashboardProvider>>,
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
        let _ = write_http_text(&mut stream, 426, "Upgrade Required", "expected WebSocket upgrade\n");
        return;
    }

    if !is_allowed_ws_origin(req.header("origin"), req.header("host")) {
        let _ = write_http_text(&mut stream, 403, "Forbidden", "cross-origin websocket rejected\n");
        return;
    }

    let mut builder = tungstenite::http::Request::builder()
        .method(req.method.as_str())
        .uri(req.target.as_str());
    if req.version == "HTTP/1.1" {
        builder = builder.version(tungstenite::http::Version::HTTP_11);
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

    let Some((client_id, rx)) = hub.register() else {
        let _ = write_http_text(&mut stream, 503, "Service Unavailable", "max websocket clients reached\n");
        return;
    };

    if write_ws_handshake_response(&mut stream, &response).is_err() {
        hub.unregister(client_id);
        return;
    }

    let _ = stream.set_read_timeout(Some(WS_POLL_TIMEOUT));
    let mut socket = WebSocket::from_raw_socket(stream, Role::Server, None);

    // Send full initial snapshot frames.
    let initial = {
        let guard = provider.lock().unwrap_or_else(|e| e.into_inner());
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

    while !shutdown.load(Ordering::Relaxed) {
        while let Ok(frame) = rx.try_recv() {
            if socket.send(Message::Binary(frame.into())).is_err() {
                hub.unregister(client_id);
                return;
            }
        }

        match socket.read() {
            Ok(Message::Binary(bytes)) => {
                let outcome = {
                    let mut guard = provider.lock().unwrap_or_else(|e| e.into_inner());
                    guard.handle_invocation_frame(&bytes)
                };
                match outcome {
                    Ok(disp) => {
                        // Reply CommandResult to calling client FIRST.
                        if socket.send(Message::Binary(disp.reply.into())).is_err() {
                            break;
                        }
                        // Broadcast updated AdmitContract + AdmitState diffs to all clients.
                        hub.broadcast(&disp.broadcasts);
                    }
                    Err(_) => {
                        // Ignore malformed 0x10 frame without crashing the server; continue or close cleanly.
                    }
                }
            }
            Ok(Message::Ping(payload)) => {
                if socket.send(Message::Pong(payload)).is_err() {
                    break;
                }
            }
            Ok(Message::Pong(_)) | Ok(Message::Frame(_)) => {}
            Ok(Message::Text(_)) => {
                // Wire protocol is binary-only.
                let _ = socket.close(None);
                break;
            }
            Ok(Message::Close(_)) => break,
            Err(tungstenite::Error::Io(ref e))
                if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {}
            Err(_) => break,
        }
    }

    let _ = ws::MAX_FRAME_BYTES; // keep ws module linkage clear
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
    use std::time::{SystemTime, UNIX_EPOCH};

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
        assert!(!is_allowed_ws_origin(Some("http://evil.example"), Some("10.77.0.1:18890")));
        assert!(!is_allowed_ws_origin(Some("null"), Some("10.77.0.1:18890")));

        let _ = fs::remove_file(&outside);
        let _ = fs::remove_dir_all(&root);
    }
}
