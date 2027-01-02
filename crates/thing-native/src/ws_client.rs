//! Dedicated OS thread running `tungstenite 0.30.0` against a `ws://` or `wss://` endpoint
//! (zero `tokio`/async runtime; pure-Rust `rustls` + `ring` TLS for `wss://`).

use std::collections::VecDeque;
use std::io;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use rustls_pki_types::ServerName;
use thing_contract::wire::ws::MAX_FRAME_BYTES;
use tungstenite::client::{IntoClientRequest, client_with_config};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Error as WsError, HandshakeError, Message, WebSocket};
use winit::event_loop::EventLoopProxy;

pub const INITIAL_BACKOFF: Duration = Duration::from_millis(250);
pub const MAX_BACKOFF: Duration = Duration::from_secs(10);
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
pub const HANDSHAKE_POLL_INTERVAL: Duration = Duration::from_millis(15);
pub const HANDSHAKE_DEADLINE: Duration = Duration::from_secs(5);
pub const READ_TIMEOUT: Duration = Duration::from_millis(15);
pub const WRITE_TIMEOUT: Duration = Duration::from_millis(200);
pub const PING_INTERVAL: Duration = Duration::from_secs(30);
pub const PONG_TIMEOUT: Duration = Duration::from_secs(60);
pub const MAX_OUTBOUND_FRAMES: usize = 256;
pub const MAX_INBOUND_FRAMES: usize = 256;
pub const MAX_INBOUND_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeEvent {
    pub conn_id: u64,
    pub kind: NativeEventKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NativeEventKind {
    WsConnected,
    WsFrame(Vec<u8>),
    WsDisconnected(String),
}

pub trait EventWake: Send + 'static {
    fn wake(&self) -> bool;
}

impl EventWake for EventLoopProxy<()> {
    fn wake(&self) -> bool {
        self.send_event(()).is_ok()
    }
}

impl EventWake for SyncSender<()> {
    fn wake(&self) -> bool {
        match self.try_send(()) {
            Ok(()) | Err(TrySendError::Full(())) => true,
            Err(TrySendError::Disconnected(())) => false,
        }
    }
}

struct InboundState {
    queue: VecDeque<NativeEvent>,
    queued_bytes: usize,
    notified: bool,
}

struct InboundQueue {
    state: Mutex<InboundState>,
    space_cv: Condvar,
}

impl InboundQueue {
    fn new() -> Self {
        Self {
            state: Mutex::new(InboundState {
                queue: VecDeque::new(),
                queued_bytes: 0,
                notified: false,
            }),
            space_cv: Condvar::new(),
        }
    }

    fn has_frame_room(&self) -> bool {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.queue.len() < MAX_INBOUND_FRAMES && state.queued_bytes < MAX_INBOUND_BYTES
    }

    fn wait_for_room(&self, dur: Duration) {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.queue.len() < MAX_INBOUND_FRAMES && state.queued_bytes < MAX_INBOUND_BYTES {
            return;
        }
        let _ = self
            .space_cv
            .wait_timeout(state, dur)
            .unwrap_or_else(|e| e.into_inner());
    }

    fn push(&self, event: NativeEvent, wake: &dyn Fn() -> bool) -> bool {
        let should_wake = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let NativeEventKind::WsFrame(ref bytes) = event.kind {
                state.queued_bytes = state.queued_bytes.saturating_add(bytes.len());
            }
            state.queue.push_back(event);
            let notify = !state.notified;
            state.notified = true;
            notify
        };
        if should_wake {
            wake()
        } else {
            true
        }
    }

    fn try_recv(&self) -> Option<NativeEvent> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let ev = state.queue.pop_front()?;
        if let NativeEventKind::WsFrame(ref bytes) = ev.kind {
            state.queued_bytes = state.queued_bytes.saturating_sub(bytes.len());
        }
        if state.queue.is_empty() {
            state.notified = false;
        }
        self.space_cv.notify_all();
        Some(ev)
    }

    fn len(&self) -> usize {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).queue.len()
    }
}

fn next_jitter_unit() -> f64 {
    static SEED: AtomicU64 = AtomicU64::new(0);
    if SEED.load(Ordering::Relaxed) == 0 {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0x9e37_79b9_7f4a_7c15, |d| d.as_nanos() as u64);
        let init = (nanos ^ 0x517c_c1b7_2722_0a95) | 1;
        let _ = SEED.compare_exchange(0, init, Ordering::Relaxed, Ordering::Relaxed);
    }
    let mut z = SEED.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^= z >> 31;
    ((z >> 11) as f64) / ((1u64 << 53) as f64)
}

fn next_backoff_with_unit(current: Duration, unit: f64) -> Duration {
    let doubled = current.saturating_mul(2).clamp(INITIAL_BACKOFF, MAX_BACKOFF);
    let jitter = 0.5 + 0.5 * unit.clamp(0.0, 1.0);
    let nanos = ((doubled.as_nanos() as f64) * jitter).round().max(0.0) as u128;
    Duration::from_nanos(nanos.min(u64::MAX as u128) as u64)
}

pub fn next_backoff(current: Duration) -> Duration {
    next_backoff_with_unit(current, next_jitter_unit())
}

pub fn validate_ws_frame_size(len: usize) -> Result<(), String> {
    if len > MAX_FRAME_BYTES {
        return Err(format!(
            "WS frame size {len} exceeds MAX_FRAME_BYTES ({MAX_FRAME_BYTES})"
        ));
    }
    Ok(())
}

pub fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_frame_size(Some(MAX_FRAME_BYTES))
        .max_message_size(Some(MAX_FRAME_BYTES))
}

pub struct WsHandle {
    conn_id: u64,
    shutdown: Arc<AtomicBool>,
    reconnect: Arc<AtomicBool>,
    wake_cv: Arc<(Mutex<()>, Condvar)>,
    outbound_tx: SyncSender<Vec<u8>>,
    inbound: Arc<InboundQueue>,
    wake_fn: Arc<dyn Fn() -> bool + Send + Sync>,
    join: Option<JoinHandle<()>>,
}

#[derive(Clone, Copy, Debug)]
struct KeepaliveConfig {
    ping_interval: Duration,
    pong_timeout: Duration,
}

impl Default for KeepaliveConfig {
    fn default() -> Self {
        Self {
            ping_interval: PING_INTERVAL,
            pong_timeout: PONG_TIMEOUT,
        }
    }
}

fn pong_timed_out(awaiting_pong_since: Option<Instant>, pong_timeout: Duration, now: Instant) -> bool {
    awaiting_pong_since.is_some_and(|since| now.saturating_duration_since(since) >= pong_timeout)
}

impl WsHandle {
    pub fn spawn<W: EventWake>(conn_id: u64, url: String, wake: W) -> Result<Self, String> {
        Self::spawn_inner(conn_id, url, wake, KeepaliveConfig::default())
    }

    #[cfg(test)]
    fn spawn_with_keepalive<W: EventWake>(
        conn_id: u64,
        url: String,
        wake: W,
        ping_interval: Duration,
        pong_timeout: Duration,
    ) -> Result<Self, String> {
        Self::spawn_inner(
            conn_id,
            url,
            wake,
            KeepaliveConfig {
                ping_interval,
                pong_timeout,
            },
        )
    }

    fn spawn_inner<W: EventWake>(
        conn_id: u64,
        url: String,
        wake: W,
        keepalive: KeepaliveConfig,
    ) -> Result<Self, String> {
        crate::cli::validate_ws_url(&url)?;
        let shutdown = Arc::new(AtomicBool::new(false));
        let reconnect = Arc::new(AtomicBool::new(false));
        let wake_cv = Arc::new((Mutex::new(()), Condvar::new()));
        let (outbound_tx, outbound_rx) = mpsc::sync_channel::<Vec<u8>>(MAX_OUTBOUND_FRAMES);
        let inbound = Arc::new(InboundQueue::new());
        let wake_guard = Arc::new(Mutex::new(wake));
        let wake_fn: Arc<dyn Fn() -> bool + Send + Sync> = {
            let wg = Arc::clone(&wake_guard);
            Arc::new(move || wg.lock().unwrap_or_else(|e| e.into_inner()).wake())
        };

        let s_flag = shutdown.clone();
        let r_flag = reconnect.clone();
        let cv = wake_cv.clone();
        let inbound_bg = inbound.clone();
        let wake_bg = Arc::clone(&wake_fn);
        let join = thread::Builder::new()
            .name(format!("thing-native-ws-{conn_id}"))
            .spawn(move || {
                run_ws_loop(
                    conn_id,
                    &url,
                    &s_flag,
                    &r_flag,
                    &cv,
                    outbound_rx,
                    &inbound_bg,
                    &*wake_bg,
                    keepalive,
                )
            })
            .map_err(|e| format!("failed to spawn WS thread: {e}"))?;

        Ok(Self {
            conn_id,
            shutdown,
            reconnect,
            wake_cv,
            outbound_tx,
            inbound,
            wake_fn,
            join: Some(join),
        })
    }

    pub fn conn_id(&self) -> u64 {
        self.conn_id
    }

    pub fn outbound_sender(&self) -> SyncSender<Vec<u8>> {
        self.outbound_tx.clone()
    }

    pub fn try_recv_event(&self) -> Option<NativeEvent> {
        self.inbound.try_recv()
    }

    pub fn inbound_len(&self) -> usize {
        self.inbound.len()
    }

    pub fn trigger_wake(&self) {
        let should_wake = {
            let mut state = self.inbound.state.lock().unwrap_or_else(|e| e.into_inner());
            if !state.queue.is_empty() {
                state.notified = true;
                true
            } else {
                false
            }
        };
        if should_wake {
            let _ = (self.wake_fn)();
        }
    }

    pub fn request_reconnect(&self) {
        self.reconnect.store(true, Ordering::Release);
        self.wake_cv.1.notify_all();
        self.inbound.space_cv.notify_all();
    }

    pub fn shutdown(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        self.wake_cv.1.notify_all();
        self.inbound.space_cv.notify_all();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for WsHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn sleep_interruptible(
    dur: Duration,
    shutdown: &AtomicBool,
    reconnect: &AtomicBool,
    wake_cv: &(Mutex<()>, Condvar),
) -> bool {
    let deadline = Instant::now() + dur;
    let mut guard = wake_cv.0.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if shutdown.load(Ordering::Acquire) {
            return false;
        }
        if reconnect.swap(false, Ordering::AcqRel) {
            return true;
        }
        let now = Instant::now();
        if now >= deadline {
            return !shutdown.load(Ordering::Acquire);
        }
        let remaining = deadline.saturating_duration_since(now);
        let (g, _) = wake_cv
            .1
            .wait_timeout(guard, remaining)
            .unwrap_or_else(|e| e.into_inner());
        guard = g;
    }
}

fn tls_client_config() -> Arc<ClientConfig> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    Arc::clone(CONFIG.get_or_init(|| {
        let mut root_store = RootCertStore::empty();
        let rustls_native_certs::CertificateResult { certs, errors, .. } =
            rustls_native_certs::load_native_certs();
        if !errors.is_empty() {
            log::warn!("native root CA certificate loading errors: {errors:?}");
        }
        let total_number = certs.len();
        let (number_added, number_ignored) = root_store.add_parsable_certificates(certs);
        log::debug!(
            "Added {number_added}/{total_number} native root certificates (ignored {number_ignored})"
        );
        root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        Arc::new(
            ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("ring crypto provider supports default TLS versions")
                .with_root_certificates(root_store)
                .with_no_client_auth(),
        )
    }))
}

fn tcp_ref(stream: &MaybeTlsStream<TcpStream>) -> Option<&TcpStream> {
    match stream {
        MaybeTlsStream::Plain(s) => Some(s),
        MaybeTlsStream::Rustls(s) => Some(s.get_ref()),
        _ => None,
    }
}

fn connect_ws_interruptible(
    url: &str,
    config: WebSocketConfig,
    shutdown: &AtomicBool,
    reconnect: &AtomicBool,
) -> Result<WebSocket<MaybeTlsStream<TcpStream>>, String> {
    let req = url
        .into_client_request()
        .map_err(|e| format!("invalid ws request: {e}"))?;
    let is_tls = req
        .uri()
        .scheme_str()
        .is_some_and(|s| s.eq_ignore_ascii_case("wss"));
    let raw_host = req
        .uri()
        .host()
        .ok_or_else(|| "missing host in ws:// or wss:// URL".to_owned())?;
    let host = raw_host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(raw_host);
    let port = req.uri().port_u16().unwrap_or(if is_tls { 443 } else { 80 });
    let addrs: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("resolve {host}:{port} failed: {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("no socket addresses resolved for {host}:{port}"));
    }

    let mut tcp = None;
    let mut last_err = None;
    for addr in addrs {
        if shutdown.load(Ordering::Acquire) {
            return Err("shutdown requested".into());
        }
        match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            Ok(stream) => {
                tcp = Some(stream);
                break;
            }
            Err(err) => last_err = Some(err),
        }
    }
    let tcp = tcp.ok_or_else(|| {
        format!(
            "TCP connect timed out/failed: {}",
            last_err.map_or_else(|| "unknown error".into(), |e| e.to_string())
        )
    })?;

    tcp.set_nonblocking(true)
        .map_err(|e| format!("set nonblocking handshake failed: {e}"))?;

    let stream = if is_tls {
        let server_name = ServerName::try_from(host.to_owned())
            .map_err(|_| format!("invalid TLS server name {host:?}"))?;
        let conn = ClientConnection::new(tls_client_config(), server_name)
            .map_err(|e| format!("TLS setup failed: {e}"))?;
        MaybeTlsStream::Rustls(StreamOwned::new(conn, tcp))
    } else {
        MaybeTlsStream::Plain(tcp)
    };

    let deadline = Instant::now() + HANDSHAKE_DEADLINE;
    let mut res = client_with_config(req, stream, Some(config));
    loop {
        match res {
            Ok((ws, _resp)) => {
                if let Some(stream) = tcp_ref(ws.get_ref()) {
                    if let Err(err) = stream.set_nonblocking(false) {
                        log::warn!("failed to restore blocking WS mode: {err}");
                    }
                    if let Err(err) = stream.set_read_timeout(Some(READ_TIMEOUT)) {
                        log::warn!("failed to set WS read timeout: {err}");
                    }
                    if let Err(err) = stream.set_write_timeout(Some(WRITE_TIMEOUT)) {
                        log::warn!("failed to set WS write timeout: {err}");
                    }
                }
                return Ok(ws);
            }
            Err(HandshakeError::Interrupted(mid)) => {
                if shutdown.load(Ordering::Acquire) {
                    return Err("shutdown requested during handshake".into());
                }
                if reconnect.swap(false, Ordering::AcqRel) {
                    return Err("reconnect requested during handshake".into());
                }
                let now = Instant::now();
                if now >= deadline {
                    return Err("WS handshake timed out".into());
                }
                thread::sleep(HANDSHAKE_POLL_INTERVAL.min(deadline.saturating_duration_since(now)));
                res = mid.handshake();
            }
            Err(HandshakeError::Failure(err)) => {
                return Err(format!("WS handshake failed: {err}"));
            }
        }
    }
}

fn run_ws_loop(
    conn_id: u64,
    url: &str,
    shutdown: &AtomicBool,
    reconnect: &AtomicBool,
    wake_cv: &(Mutex<()>, Condvar),
    outbound_rx: Receiver<Vec<u8>>,
    inbound: &InboundQueue,
    wake: &dyn Fn() -> bool,
    keepalive: KeepaliveConfig,
) {
    let mut backoff = INITIAL_BACKOFF;
    let config = ws_config();

    while !shutdown.load(Ordering::Acquire) {
        reconnect.store(false, Ordering::Release);
        match connect_ws_interruptible(url, config, shutdown, reconnect) {
            Ok(mut ws) => {
                backoff = INITIAL_BACKOFF;
                // Drop any outbound frames queued while disconnected so stale actions cannot fire
                // against the freshly connected session.
                while outbound_rx.try_recv().is_ok() {}
                if !inbound.push(
                    NativeEvent {
                        conn_id,
                        kind: NativeEventKind::WsConnected,
                    },
                    wake,
                ) {
                    break;
                }

                let now = Instant::now();
                let mut last_activity = now;
                let mut last_ping = now;
                let mut awaiting_pong_since: Option<Instant> = None;
                let mut disconnect_reason = String::from("disconnected");

                loop {
                    if shutdown.load(Ordering::Acquire) {
                        if let Some(stream) = tcp_ref(ws.get_ref()) {
                            let _ = stream.set_write_timeout(Some(Duration::from_millis(100)));
                        }
                        let _ = ws.close(None);
                        let _ = ws.flush();
                        return;
                    }
                    if reconnect.swap(false, Ordering::AcqRel) {
                        let _ = ws.close(None);
                        let _ = ws.flush();
                        disconnect_reason = "reconnect requested".into();
                        break;
                    }

                    let mut send_failed = false;
                    loop {
                        match outbound_rx.try_recv() {
                            Ok(bytes) => {
                                if let Err(err) = validate_ws_frame_size(bytes.len()) {
                                    log::warn!("dropping oversized outbound frame: {err}");
                                    continue;
                                }
                                if let Err(err) = ws.send(Message::Binary(bytes.into())) {
                                    disconnect_reason = format!("send error: {err}");
                                    send_failed = true;
                                    break;
                                }
                            }
                            Err(TryRecvError::Empty) => break,
                            Err(TryRecvError::Disconnected) => return,
                        }
                    }
                    if send_failed {
                        break;
                    }

                    if last_activity.elapsed() >= keepalive.ping_interval
                        && last_ping.elapsed() >= keepalive.ping_interval
                    {
                        if let Err(err) = ws.send(Message::Ping(Vec::new().into())) {
                            disconnect_reason = format!("ping error: {err}");
                            break;
                        }
                        let ping_now = Instant::now();
                        last_ping = ping_now;
                        if awaiting_pong_since.is_none() {
                            awaiting_pong_since = Some(ping_now);
                        }
                    }

                    if !inbound.has_frame_room() {
                        inbound.wait_for_room(READ_TIMEOUT);
                        continue;
                    }

                    match ws.read() {
                        Ok(Message::Binary(data)) => {
                            last_activity = Instant::now();
                            awaiting_pong_since = None;
                            if let Err(err) = validate_ws_frame_size(data.len()) {
                                disconnect_reason = err;
                                let _ = ws.close(None);
                                break;
                            }
                            if !inbound.push(
                                NativeEvent {
                                    conn_id,
                                    kind: NativeEventKind::WsFrame(data.to_vec()),
                                },
                                wake,
                            ) {
                                return;
                            }
                        }
                        Ok(Message::Ping(_)) | Ok(Message::Pong(_)) => {
                            last_activity = Instant::now();
                            awaiting_pong_since = None;
                        }
                        Ok(Message::Frame(_)) => {}
                        Ok(Message::Text(_)) => {
                            log::debug!("ignoring unexpected text WS frame");
                        }
                        Ok(Message::Close(_)) => {
                            disconnect_reason = "closed by peer".into();
                            break;
                        }
                        Err(WsError::Io(ref io_err))
                            if matches!(
                                io_err.kind(),
                                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                            ) => {}
                        Err(err) => {
                            disconnect_reason = format!("read error: {err}");
                            break;
                        }
                    }

                    if pong_timed_out(awaiting_pong_since, keepalive.pong_timeout, Instant::now()) {
                        if let Some(stream) = tcp_ref(ws.get_ref()) {
                            let _ = stream.set_write_timeout(Some(Duration::from_millis(100)));
                        }
                        let _ = ws.close(None);
                        let _ = ws.flush();
                        disconnect_reason = "pong timeout".into();
                        break;
                    }
                }

                if !inbound.push(
                    NativeEvent {
                        conn_id,
                        kind: NativeEventKind::WsDisconnected(disconnect_reason),
                    },
                    wake,
                ) {
                    break;
                }
            }
            Err(err) => {
                if !inbound.push(
                    NativeEvent {
                        conn_id,
                        kind: NativeEventKind::WsDisconnected(format!("connect failed: {err}")),
                    },
                    wake,
                ) {
                    break;
                }
            }
        }

        if !sleep_interruptible(backoff, shutdown, reconnect, wake_cv) {
            break;
        }
        backoff = next_backoff(backoff);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn backoff_doubles_with_bounded_jitter_and_caps_at_10s() {
        assert_eq!(
            next_backoff_with_unit(INITIAL_BACKOFF, 0.0),
            Duration::from_millis(250)
        );
        assert_eq!(
            next_backoff_with_unit(INITIAL_BACKOFF, 1.0),
            Duration::from_millis(500)
        );
        assert_eq!(
            next_backoff_with_unit(MAX_BACKOFF, 0.0),
            Duration::from_secs(5)
        );
        assert_eq!(
            next_backoff_with_unit(MAX_BACKOFF, 1.0),
            MAX_BACKOFF
        );

        let mut samples = Vec::with_capacity(16);
        let mut d = INITIAL_BACKOFF;
        for _ in 0..16 {
            let next = next_backoff(d);
            let doubled = d.saturating_mul(2).clamp(INITIAL_BACKOFF, MAX_BACKOFF);
            let lo = doubled / 2;
            assert!(
                next >= lo && next <= doubled,
                "backoff {next:?} out of jitter range [{lo:?}, {doubled:?}]"
            );
            assert!(next <= MAX_BACKOFF);
            samples.push(next);
            d = next;
        }
        let first = samples[0];
        assert!(
            samples.iter().any(|&s| s != first),
            "expected jittered backoff samples to vary across calls: {samples:?}"
        );
    }

    #[test]
    fn rejects_invalid_url_and_oversized_frames() {
        let (tx, _rx) = mpsc::sync_channel(16);
        assert!(WsHandle::spawn(1, "http://10.77.0.1/ws".into(), tx.clone()).is_err());
        assert!(WsHandle::spawn(1, "https://10.77.0.1/ws".into(), tx.clone()).is_err());
        assert!(WsHandle::spawn(1, "ftp://10.77.0.1/ws".into(), tx.clone()).is_err());
        assert!(WsHandle::spawn(1, "ws://".into(), tx.clone()).is_err());
        assert!(WsHandle::spawn(1, "wss://".into(), tx.clone()).is_err());
        assert!(WsHandle::spawn(1, "wss:///ws".into(), tx.clone()).is_err());

        // Valid wss:// URL passes validation, initiates a real rustls TLS ClientHello, and shuts down cleanly.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (hello_tx, hello_rx) = mpsc::channel();
        let tls_probe_server = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf = [0u8; 5];
                use std::io::Read as _;
                let n = stream.read(&mut buf).unwrap_or(0);
                let _ = hello_tx.send((n, buf));
            }
        });
        let mut wss_handle = WsHandle::spawn(2, format!("wss://{addr}/ws"), tx).unwrap();
        let (n, hdr) = hello_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(n >= 3 && hdr[0] == 0x16 && hdr[1] == 0x03, "expected TLS ClientHello, got {n} bytes {hdr:?}");
        wss_handle.shutdown();
        let _ = tls_probe_server.join();

        assert!(validate_ws_frame_size(MAX_FRAME_BYTES).is_ok());
        assert!(validate_ws_frame_size(MAX_FRAME_BYTES + 1).is_err());
    }

    #[test]
    fn wss_ipv6_literal_sends_tls_client_hello_and_slow_handshake_survives_past_150ms() {
        use std::io::Read as _;

        // 1. wss://[::1]:<port>/ws strips brackets for ServerName and sends a real TLS ClientHello.
        let v6_listener = TcpListener::bind("[::1]:0").unwrap();
        let v6_port = v6_listener.local_addr().unwrap().port();
        let (hello_tx, hello_rx) = mpsc::channel();
        let v6_server = thread::spawn(move || {
            if let Ok((mut stream, _)) = v6_listener.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf = [0u8; 5];
                let n = stream.read(&mut buf).unwrap_or(0);
                let _ = hello_tx.send((n, buf));
            }
        });
        let (v6_wake_tx, _v6_wake_rx) = mpsc::sync_channel(16);
        let mut v6_handle =
            WsHandle::spawn(21, format!("wss://[::1]:{v6_port}/ws"), v6_wake_tx).unwrap();
        let (n, hdr) = hello_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(
            n >= 3 && hdr[0] == 0x16 && hdr[1] == 0x03,
            "expected TLS ClientHello over [::1], got {n} bytes {hdr:?}"
        );
        v6_handle.shutdown();
        let _ = v6_server.join();

        // 2. Slow wss:// handshake stalling 250ms before closing stays alive past 150ms (no WSAETIMEDOUT).
        let slow_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let slow_addr = slow_listener.local_addr().unwrap();
        let (accepted_tx, accepted_rx) = mpsc::channel();
        let slow_server = thread::spawn(move || {
            if let Ok((mut stream, _)) = slow_listener.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf = [0u8; 64];
                let _ = stream.read(&mut buf);
                let _ = accepted_tx.send(Instant::now());
                thread::sleep(Duration::from_millis(250));
            }
        });

        let (slow_wake_tx, slow_wake_rx) = mpsc::sync_channel(16);
        let mut slow_handle =
            WsHandle::spawn(22, format!("wss://{slow_addr}/ws"), slow_wake_tx).unwrap();
        let accepted_at = accepted_rx.recv_timeout(Duration::from_secs(3)).unwrap();

        let ev = recv_handle_event(&slow_handle, &slow_wake_rx, Duration::from_secs(3)).unwrap();
        let elapsed = accepted_at.elapsed();
        assert!(
            elapsed >= Duration::from_millis(220),
            "wss handshake aborted too early at {elapsed:?}: {ev:?}"
        );
        match ev.kind {
            NativeEventKind::WsDisconnected(ref reason) => {
                assert!(
                    !reason.contains("timed out"),
                    "expected server EOF after 250ms stall, got timeout: {reason}"
                );
            }
            other => panic!("expected WsDisconnected after server closed, got {other:?}"),
        }

        slow_handle.shutdown();
        let _ = slow_server.join();
    }

    fn recv_handle_event(
        handle: &WsHandle,
        wake_rx: &Receiver<()>,
        timeout: Duration,
    ) -> Option<NativeEvent> {
        if let Some(ev) = handle.try_recv_event() {
            return Some(ev);
        }
        let deadline = Instant::now() + timeout;
        loop {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() || wake_rx.recv_timeout(rem).is_err() {
                return handle.try_recv_event();
            }
            if let Some(ev) = handle.try_recv_event() {
                return Some(ev);
            }
        }
    }

    #[test]
    fn ws_thread_roundtrips_binary_frames_reconnects_and_shuts_down_cleanly() {
        let cfg = ws_config();
        assert_eq!(cfg.max_frame_size, Some(MAX_FRAME_BYTES));
        assert_eq!(cfg.max_message_size, Some(MAX_FRAME_BYTES));

        let shutdown = AtomicBool::new(false);
        let reconnect = AtomicBool::new(true);
        let wake_cv = (Mutex::new(()), Condvar::new());
        assert!(sleep_interruptible(Duration::from_secs(5), &shutdown, &reconnect, &wake_cv));
        shutdown.store(true, Ordering::Release);
        assert!(!sleep_interruptible(Duration::from_secs(5), &shutdown, &reconnect, &wake_cv));

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (stream1, _) = listener.accept().unwrap();
            let mut ws1 = tungstenite::accept(stream1).unwrap();
            ws1.send(Message::Binary(vec![0x05, 0, 0, 0, 1, b'a'].into()))
                .unwrap();
            let msg1 = ws1.read().unwrap();
            assert_eq!(msg1, Message::Binary(vec![0x10, 1, 2, 3].into()));
            // Hold open briefly until client requests reconnect and closes
            while let Ok(msg) = ws1.read() {
                if matches!(msg, Message::Close(_)) {
                    break;
                }
            }

            let (stream2, _) = listener.accept().unwrap();
            let mut ws2 = tungstenite::accept(stream2).unwrap();
            ws2.send(Message::Binary(vec![0x05, 0, 0, 0, 1, b'b'].into()))
                .unwrap();
            let _ = ws2.close(None);
        });

        let (wake_tx, wake_rx) = mpsc::sync_channel(16);
        let mut handle = WsHandle::spawn(7, format!("ws://{addr}/ws"), wake_tx).unwrap();
        assert_eq!(handle.conn_id(), 7);
        let out_tx = handle.outbound_sender();

        let ev1 = recv_handle_event(&handle, &wake_rx, Duration::from_secs(3)).unwrap();
        assert_eq!(
            ev1,
            NativeEvent {
                conn_id: 7,
                kind: NativeEventKind::WsConnected,
            }
        );

        let ev2 = recv_handle_event(&handle, &wake_rx, Duration::from_secs(3)).unwrap();
        assert_eq!(
            ev2,
            NativeEvent {
                conn_id: 7,
                kind: NativeEventKind::WsFrame(vec![0x05, 0, 0, 0, 1, b'a']),
            }
        );

        // Wait >200ms so read timeout triggers outbound drain while server waits on read()
        thread::sleep(Duration::from_millis(250));
        out_tx.try_send(vec![0x10, 1, 2, 3]).unwrap();

        thread::sleep(Duration::from_millis(250));
        handle.request_reconnect();

        let mut saw_second_connect = false;
        let mut saw_second_frame = false;
        for _ in 0..8 {
            if let Some(ev) = recv_handle_event(&handle, &wake_rx, Duration::from_secs(3)) {
                match ev {
                    NativeEvent {
                        conn_id: 7,
                        kind: NativeEventKind::WsConnected,
                    } => saw_second_connect = true,
                    NativeEvent {
                        conn_id: 7,
                        kind: NativeEventKind::WsFrame(b),
                    } if b == vec![0x05, 0, 0, 0, 1, b'b'] => {
                        saw_second_frame = true;
                        break;
                    }
                    _ => {}
                }
            }
        }
        assert!(saw_second_connect);
        assert!(saw_second_frame);

        server.join().unwrap();
        handle.shutdown();
    }

    #[test]
    fn stalled_handshake_shutdown_exits_under_500ms() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (accepted_tx, accepted_rx) = mpsc::channel();

        // Accept TCP and intentionally never reply to HTTP 101 upgrade.
        let stall_server = thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                let _ = accepted_tx.send(stream);
            }
        });

        let (wake_tx, _wake_rx) = mpsc::sync_channel(16);
        let mut handle = WsHandle::spawn(1, format!("ws://{addr}/ws"), wake_tx).unwrap();
        let _held_stream = accepted_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        thread::sleep(Duration::from_millis(50));

        let t0 = Instant::now();
        handle.shutdown();
        let elapsed = t0.elapsed();
        assert!(
            elapsed < Duration::from_millis(500),
            "WsHandle::shutdown blocked for {elapsed:?} on stalled handshake"
        );
        let _ = stall_server.join();
    }

    #[test]
    fn reconnect_drains_stale_outbound_frames_queued_while_disconnected() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (stream1, _) = listener.accept().unwrap();
            let mut ws1 = tungstenite::accept(stream1).unwrap();
            let _ = ws1.close(None);
            drop(ws1);

            let (stream2, _) = listener.accept().unwrap();
            let mut ws2 = tungstenite::accept(stream2).unwrap();
            ws2.read().unwrap()
        });

        let (wake_tx, wake_rx) = mpsc::sync_channel(16);
        let mut handle = WsHandle::spawn(3, format!("ws://{addr}/ws"), wake_tx).unwrap();
        let out_tx = handle.outbound_sender();

        // Wait for initial connect then peer close -> disconnect.
        let mut saw_disconnect = false;
        for _ in 0..8 {
            if let Some(ev) = recv_handle_event(&handle, &wake_rx, Duration::from_secs(3)) {
                if matches!(ev.kind, NativeEventKind::WsDisconnected(_)) {
                    saw_disconnect = true;
                    break;
                }
            }
        }
        assert!(saw_disconnect);

        // Queue a stale frame while disconnected.
        out_tx.try_send(vec![0x10, 9, 9, 9]).unwrap();

        // On reconnect, stale frame is drained before WsConnected; sending a fresh frame arrives.
        let mut saw_reconnect = false;
        for _ in 0..8 {
            if let Some(ev) = recv_handle_event(&handle, &wake_rx, Duration::from_secs(3)) {
                if matches!(ev.kind, NativeEventKind::WsConnected) {
                    saw_reconnect = true;
                    break;
                }
            }
        }
        assert!(saw_reconnect);
        out_tx.try_send(vec![0x10, 1, 2, 3]).unwrap();

        let received = server.join().unwrap();
        assert_eq!(received, Message::Binary(vec![0x10, 1, 2, 3].into()));
        handle.shutdown();
    }

    #[test]
    fn outbound_and_inbound_queues_are_bounded() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (done_tx, done_rx) = mpsc::channel();

        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            // Send MAX_INBOUND_FRAMES + 20 frames; client must pause reading at MAX_INBOUND_FRAMES
            // until drained, without dropping any frame.
            for i in 0..(MAX_INBOUND_FRAMES + 20) {
                let b0 = (i >> 8) as u8;
                let b1 = (i & 0xff) as u8;
                if ws.send(Message::Binary(vec![0x03, b0, b1].into())).is_err() {
                    break;
                }
            }
            let _ = done_rx.recv_timeout(Duration::from_secs(5));
            let _ = ws.close(None);
        });

        let (wake_tx, wake_rx) = mpsc::sync_channel(16);
        let mut handle = WsHandle::spawn(9, format!("ws://{addr}/ws"), wake_tx).unwrap();

        let ev = recv_handle_event(&handle, &wake_rx, Duration::from_secs(3)).unwrap();
        assert_eq!(ev.kind, NativeEventKind::WsConnected);

        // Give WS thread a moment to fill inbound queue up to MAX_INBOUND_FRAMES without draining.
        thread::sleep(Duration::from_millis(150));
        assert!(
            handle.inbound_len() <= MAX_INBOUND_FRAMES,
            "inbound queue must not exceed MAX_INBOUND_FRAMES ({MAX_INBOUND_FRAMES}), got {}",
            handle.inbound_len()
        );

        // Drain all MAX_INBOUND_FRAMES + 20 frames in order — zero dropped!
        let mut received = Vec::new();
        while received.len() < MAX_INBOUND_FRAMES + 20 {
            if let Some(ev) = recv_handle_event(&handle, &wake_rx, Duration::from_secs(3)) {
                if let NativeEventKind::WsFrame(bytes) = ev.kind {
                    received.push(bytes);
                }
            } else {
                break;
            }
        }
        assert_eq!(received.len(), MAX_INBOUND_FRAMES + 20);
        for (i, bytes) in received.iter().enumerate() {
            assert_eq!(bytes, &vec![0x03, (i >> 8) as u8, (i & 0xff) as u8]);
        }

        // Verify real WsHandle outbound_sender() is bounded at MAX_OUTBOUND_FRAMES (256)
        // by stalling handshake on a listener that accepts TCP without sending HTTP 101.
        let stall_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let stall_addr = stall_listener.local_addr().unwrap();
        let (held_tx, held_rx) = mpsc::channel();
        let stall_thread = thread::spawn(move || {
            if let Ok((s, _)) = stall_listener.accept() {
                let _ = held_tx.send(s);
            }
        });
        let (stall_wake_tx, _stall_wake_rx) = mpsc::sync_channel(16);
        let mut stall_handle =
            WsHandle::spawn(10, format!("ws://{stall_addr}/ws"), stall_wake_tx).unwrap();
        let _held = held_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let stall_out_tx = stall_handle.outbound_sender();
        for _ in 0..MAX_OUTBOUND_FRAMES {
            stall_out_tx.try_send(vec![0x10]).unwrap();
        }
        assert!(matches!(stall_out_tx.try_send(vec![0x10]), Err(TrySendError::Full(_))));
        stall_handle.shutdown();
        let _ = stall_thread.join();

        let _ = done_tx.send(());
        server.join().unwrap();
        handle.shutdown();
    }

    #[test]
    fn pong_timeout_triggers_disconnect_and_reconnect() {
        let base = Instant::now();
        assert!(!pong_timed_out(None, PONG_TIMEOUT, base));
        assert!(!pong_timed_out(
            Some(base),
            Duration::from_millis(120),
            base + Duration::from_millis(119)
        ));
        assert!(pong_timed_out(
            Some(base),
            Duration::from_millis(120),
            base + Duration::from_millis(120)
        ));

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (done_tx, done_rx) = mpsc::channel();

        let server = thread::spawn(move || {
            // Connection 1: complete WS handshake, then ignore raw TCP bytes (never reply Pong to Ping).
            let (stream1, _) = listener.accept().unwrap();
            let ws1 = tungstenite::accept(stream1).unwrap();
            // Do not call ws1.read() because tungstenite's accept/read loop auto-replies Pong to Ping!
            // Instead hold the underlying TCP stream open silently until disconnect/test end.
            let raw_tcp1 = ws1.into_inner();
            let _ = raw_tcp1.set_read_timeout(Some(Duration::from_millis(50)));

            // Connection 2: client reconnects after pong timeout -> accept and send a binary frame.
            let (stream2, _) = listener.accept().unwrap();
            let mut ws2 = tungstenite::accept(stream2).unwrap();
            ws2.send(Message::Binary(vec![0x05, 0, 0, 0, 1, b'r'].into()))
                .unwrap();
            let _ = done_rx.recv_timeout(Duration::from_secs(3));
            let _ = ws2.close(None);
            drop(raw_tcp1);
        });

        let (wake_tx, wake_rx) = mpsc::sync_channel(16);
        let mut handle = WsHandle::spawn_with_keepalive(
            42,
            format!("ws://{addr}/ws"),
            wake_tx,
            Duration::from_millis(40),
            Duration::from_millis(120),
        )
        .unwrap();

        let ev1 = recv_handle_event(&handle, &wake_rx, Duration::from_secs(3)).unwrap();
        assert_eq!(ev1.kind, NativeEventKind::WsConnected);

        let mut saw_pong_disconnect = false;
        let mut saw_reconnect_frame = false;
        for _ in 0..8 {
            if let Some(ev) = recv_handle_event(&handle, &wake_rx, Duration::from_secs(3)) {
                match ev.kind {
                    NativeEventKind::WsDisconnected(ref reason) if reason.contains("pong timeout") => {
                        saw_pong_disconnect = true;
                    }
                    NativeEventKind::WsFrame(ref bytes)
                        if bytes == &vec![0x05, 0, 0, 0, 1, b'r'] =>
                    {
                        saw_reconnect_frame = true;
                        break;
                    }
                    _ => {}
                }
            }
        }

        assert!(saw_pong_disconnect, "expected pong timeout disconnect");
        assert!(saw_reconnect_frame, "expected reconnect after pong timeout");
        let _ = done_tx.send(());
        server.join().unwrap();
        handle.shutdown();
    }
}
