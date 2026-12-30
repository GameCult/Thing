//! Dedicated OS thread running `tungstenite 0.30.0` against a `ws://` endpoint
//! (zero `tokio`/async runtime, zero TLS over WireGuard).

use std::io;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use thing_contract::wire::ws::MAX_FRAME_BYTES;
use tungstenite::client::{IntoClientRequest, client_with_config};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Error as WsError, HandshakeError, Message, WebSocket};
use winit::event_loop::EventLoopProxy;

pub const INITIAL_BACKOFF: Duration = Duration::from_millis(250);
pub const MAX_BACKOFF: Duration = Duration::from_secs(10);
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
pub const HANDSHAKE_IO_TIMEOUT: Duration = Duration::from_millis(150);
pub const HANDSHAKE_DEADLINE: Duration = Duration::from_secs(2);
pub const READ_TIMEOUT: Duration = Duration::from_millis(15);
pub const WRITE_TIMEOUT: Duration = Duration::from_millis(200);
pub const PING_INTERVAL: Duration = Duration::from_secs(30);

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
    fn wake(&self, event: NativeEvent) -> bool;
}

impl EventWake for EventLoopProxy<NativeEvent> {
    fn wake(&self, event: NativeEvent) -> bool {
        self.send_event(event).is_ok()
    }
}

impl EventWake for Sender<NativeEvent> {
    fn wake(&self, event: NativeEvent) -> bool {
        self.send(event).is_ok()
    }
}

pub fn next_backoff(current: Duration) -> Duration {
    let doubled = current.saturating_mul(2);
    doubled.clamp(INITIAL_BACKOFF, MAX_BACKOFF)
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
    outbound_tx: Sender<Vec<u8>>,
    join: Option<JoinHandle<()>>,
}

impl WsHandle {
    pub fn spawn<W: EventWake>(conn_id: u64, url: String, wake: W) -> Result<Self, String> {
        if !url.starts_with("ws://") || url.len() <= "ws://".len() {
            return Err(format!("invalid ws:// endpoint {url:?}"));
        }
        let shutdown = Arc::new(AtomicBool::new(false));
        let reconnect = Arc::new(AtomicBool::new(false));
        let wake_cv = Arc::new((Mutex::new(()), Condvar::new()));
        let (outbound_tx, outbound_rx) = mpsc::channel::<Vec<u8>>();

        let s_flag = shutdown.clone();
        let r_flag = reconnect.clone();
        let cv = wake_cv.clone();
        let join = thread::Builder::new()
            .name(format!("thing-native-ws-{conn_id}"))
            .spawn(move || run_ws_loop(conn_id, &url, &s_flag, &r_flag, &cv, outbound_rx, wake))
            .map_err(|e| format!("failed to spawn WS thread: {e}"))?;

        Ok(Self {
            conn_id,
            shutdown,
            reconnect,
            wake_cv,
            outbound_tx,
            join: Some(join),
        })
    }

    pub fn conn_id(&self) -> u64 {
        self.conn_id
    }

    pub fn outbound_sender(&self) -> Sender<Vec<u8>> {
        self.outbound_tx.clone()
    }

    pub fn request_reconnect(&self) {
        self.reconnect.store(true, Ordering::Release);
        self.wake_cv.1.notify_all();
    }

    pub fn shutdown(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        self.wake_cv.1.notify_all();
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

fn connect_ws_interruptible(
    url: &str,
    config: WebSocketConfig,
    shutdown: &AtomicBool,
    reconnect: &AtomicBool,
) -> Result<WebSocket<TcpStream>, String> {
    let req = url
        .into_client_request()
        .map_err(|e| format!("invalid ws request: {e}"))?;
    let host = req
        .uri()
        .host()
        .ok_or_else(|| "missing host in ws:// URL".to_owned())?;
    let port = req.uri().port_u16().unwrap_or(80);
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

    tcp.set_read_timeout(Some(HANDSHAKE_IO_TIMEOUT))
        .map_err(|e| format!("set handshake read timeout failed: {e}"))?;
    tcp.set_write_timeout(Some(HANDSHAKE_IO_TIMEOUT))
        .map_err(|e| format!("set handshake write timeout failed: {e}"))?;

    let deadline = Instant::now() + HANDSHAKE_DEADLINE;
    let mut res = client_with_config(req, tcp, Some(config));
    loop {
        match res {
            Ok((ws, _resp)) => {
                let stream = ws.get_ref();
                if let Err(err) = stream.set_read_timeout(Some(READ_TIMEOUT)) {
                    log::warn!("failed to set WS read timeout: {err}");
                }
                if let Err(err) = stream.set_write_timeout(Some(WRITE_TIMEOUT)) {
                    log::warn!("failed to set WS write timeout: {err}");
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
                if Instant::now() >= deadline {
                    return Err("WS handshake timed out".into());
                }
                res = mid.handshake();
            }
            Err(HandshakeError::Failure(err)) => {
                return Err(format!("WS handshake failed: {err}"));
            }
        }
    }
}

fn run_ws_loop<W: EventWake>(
    conn_id: u64,
    url: &str,
    shutdown: &AtomicBool,
    reconnect: &AtomicBool,
    wake_cv: &(Mutex<()>, Condvar),
    outbound_rx: Receiver<Vec<u8>>,
    wake: W,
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
                if !wake.wake(NativeEvent {
                    conn_id,
                    kind: NativeEventKind::WsConnected,
                }) {
                    break;
                }

                let mut last_ping = Instant::now();
                let mut disconnect_reason = String::from("disconnected");

                loop {
                    if shutdown.load(Ordering::Acquire) {
                        let _ = ws
                            .get_ref()
                            .set_write_timeout(Some(Duration::from_millis(100)));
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

                    if last_ping.elapsed() >= PING_INTERVAL {
                        if let Err(err) = ws.send(Message::Ping(Vec::new().into())) {
                            disconnect_reason = format!("ping error: {err}");
                            break;
                        }
                        last_ping = Instant::now();
                    }

                    match ws.read() {
                        Ok(Message::Binary(data)) => {
                            if let Err(err) = validate_ws_frame_size(data.len()) {
                                disconnect_reason = err;
                                let _ = ws.close(None);
                                break;
                            }
                            if !wake.wake(NativeEvent {
                                conn_id,
                                kind: NativeEventKind::WsFrame(data.to_vec()),
                            }) {
                                return;
                            }
                        }
                        Ok(Message::Ping(_)) | Ok(Message::Pong(_)) | Ok(Message::Frame(_)) => {}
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
                }

                if !wake.wake(NativeEvent {
                    conn_id,
                    kind: NativeEventKind::WsDisconnected(disconnect_reason),
                }) {
                    break;
                }
            }
            Err(err) => {
                if !wake.wake(NativeEvent {
                    conn_id,
                    kind: NativeEventKind::WsDisconnected(format!("connect failed: {err}")),
                }) {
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
    fn backoff_doubles_and_caps_at_10s() {
        let mut d = INITIAL_BACKOFF;
        assert_eq!(d, Duration::from_millis(250));
        d = next_backoff(d);
        assert_eq!(d, Duration::from_millis(500));
        for _ in 0..10 {
            d = next_backoff(d);
        }
        assert_eq!(d, MAX_BACKOFF);
    }

    #[test]
    fn rejects_invalid_url_and_oversized_frames() {
        let (tx, _rx) = mpsc::channel();
        assert!(WsHandle::spawn(1, "wss://10.77.0.1/ws".into(), tx.clone()).is_err());
        assert!(WsHandle::spawn(1, "ws://".into(), tx).is_err());

        assert!(validate_ws_frame_size(MAX_FRAME_BYTES).is_ok());
        assert!(validate_ws_frame_size(MAX_FRAME_BYTES + 1).is_err());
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

        let (wake_tx, wake_rx) = mpsc::channel();
        let mut handle = WsHandle::spawn(7, format!("ws://{addr}/ws"), wake_tx).unwrap();
        assert_eq!(handle.conn_id(), 7);
        let out_tx = handle.outbound_sender();

        let ev1 = wake_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(
            ev1,
            NativeEvent {
                conn_id: 7,
                kind: NativeEventKind::WsConnected,
            }
        );

        let ev2 = wake_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(
            ev2,
            NativeEvent {
                conn_id: 7,
                kind: NativeEventKind::WsFrame(vec![0x05, 0, 0, 0, 1, b'a']),
            }
        );

        // Wait >200ms so read timeout triggers outbound drain while server waits on read()
        thread::sleep(Duration::from_millis(250));
        out_tx.send(vec![0x10, 1, 2, 3]).unwrap();

        thread::sleep(Duration::from_millis(250));
        handle.request_reconnect();

        let mut saw_second_connect = false;
        let mut saw_second_frame = false;
        for _ in 0..8 {
            if let Ok(ev) = wake_rx.recv_timeout(Duration::from_secs(3)) {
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

        let (wake_tx, _wake_rx) = mpsc::channel();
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

        let (wake_tx, wake_rx) = mpsc::channel();
        let mut handle = WsHandle::spawn(3, format!("ws://{addr}/ws"), wake_tx).unwrap();
        let out_tx = handle.outbound_sender();

        // Wait for initial connect then peer close -> disconnect.
        let mut saw_disconnect = false;
        for _ in 0..8 {
            if let Ok(ev) = wake_rx.recv_timeout(Duration::from_secs(3)) {
                if matches!(ev.kind, NativeEventKind::WsDisconnected(_)) {
                    saw_disconnect = true;
                    break;
                }
            }
        }
        assert!(saw_disconnect);

        // Queue a stale frame while disconnected.
        out_tx.send(vec![0x10, 9, 9, 9]).unwrap();

        // On reconnect, stale frame is drained before WsConnected; sending a fresh frame arrives.
        let mut saw_reconnect = false;
        for _ in 0..8 {
            if let Ok(ev) = wake_rx.recv_timeout(Duration::from_secs(3)) {
                if matches!(ev.kind, NativeEventKind::WsConnected) {
                    saw_reconnect = true;
                    break;
                }
            }
        }
        assert!(saw_reconnect);
        out_tx.send(vec![0x10, 1, 2, 3]).unwrap();

        let received = server.join().unwrap();
        assert_eq!(received, Message::Binary(vec![0x10, 1, 2, 3].into()));
        handle.shutdown();
    }
}
