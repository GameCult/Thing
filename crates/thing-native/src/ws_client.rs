//! Dedicated OS thread running `tungstenite 0.30.0` against a `ws://` endpoint
//! (zero `tokio`/async runtime, zero TLS over WireGuard).

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use thing_contract::wire::ws::MAX_FRAME_BYTES;
use tungstenite::client::connect_with_config;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Error as WsError, Message};
use winit::event_loop::EventLoopProxy;

pub const INITIAL_BACKOFF: Duration = Duration::from_millis(250);
pub const MAX_BACKOFF: Duration = Duration::from_secs(10);
pub const READ_TIMEOUT: Duration = Duration::from_millis(200);
pub const PING_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NativeEvent {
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
    shutdown: Arc<AtomicBool>,
    reconnect: Arc<AtomicBool>,
    outbound_tx: Sender<Vec<u8>>,
    join: Option<JoinHandle<()>>,
}

impl WsHandle {
    pub fn spawn<W: EventWake>(url: String, wake: W) -> Result<Self, String> {
        if !url.starts_with("ws://") || url.len() <= "ws://".len() {
            return Err(format!("invalid ws:// endpoint {url:?}"));
        }
        let shutdown = Arc::new(AtomicBool::new(false));
        let reconnect = Arc::new(AtomicBool::new(false));
        let (outbound_tx, outbound_rx) = mpsc::channel::<Vec<u8>>();

        let s_flag = shutdown.clone();
        let r_flag = reconnect.clone();
        let join = thread::Builder::new()
            .name("thing-native-ws".into())
            .spawn(move || run_ws_loop(&url, &s_flag, &r_flag, outbound_rx, wake))
            .map_err(|e| format!("failed to spawn WS thread: {e}"))?;

        Ok(Self {
            shutdown,
            reconnect,
            outbound_tx,
            join: Some(join),
        })
    }

    pub fn outbound_sender(&self) -> Sender<Vec<u8>> {
        self.outbound_tx.clone()
    }

    pub fn request_reconnect(&self) {
        self.reconnect.store(true, Ordering::Release);
    }

    pub fn shutdown(&mut self) {
        self.shutdown.store(true, Ordering::Release);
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
) -> bool {
    let deadline = Instant::now() + dur;
    while Instant::now() < deadline {
        if shutdown.load(Ordering::Acquire) {
            return false;
        }
        if reconnect.swap(false, Ordering::AcqRel) {
            return true;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        thread::sleep(remaining.min(Duration::from_millis(50)));
    }
    !shutdown.load(Ordering::Acquire)
}

fn run_ws_loop<W: EventWake>(
    url: &str,
    shutdown: &AtomicBool,
    reconnect: &AtomicBool,
    outbound_rx: Receiver<Vec<u8>>,
    wake: W,
) {
    let mut backoff = INITIAL_BACKOFF;
    let config = ws_config();

    while !shutdown.load(Ordering::Acquire) {
        reconnect.store(false, Ordering::Release);
        match connect_with_config(url, Some(config), 4) {
            Ok((mut ws, _resp)) => {
                if let MaybeTlsStream::Plain(tcp) = ws.get_ref() {
                    if let Err(err) = tcp.set_read_timeout(Some(READ_TIMEOUT)) {
                        log::warn!("failed to set WS read timeout: {err}");
                    }
                }
                backoff = INITIAL_BACKOFF;
                if !wake.wake(NativeEvent::WsConnected) {
                    break;
                }

                let mut last_ping = Instant::now();
                let mut disconnect_reason = String::from("disconnected");

                loop {
                    if shutdown.load(Ordering::Acquire) {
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
                            if !wake.wake(NativeEvent::WsFrame(data.to_vec())) {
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

                if !wake.wake(NativeEvent::WsDisconnected(disconnect_reason)) {
                    break;
                }
            }
            Err(err) => {
                if !wake.wake(NativeEvent::WsDisconnected(format!("connect failed: {err}"))) {
                    break;
                }
            }
        }

        if !sleep_interruptible(backoff, shutdown, reconnect) {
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
        assert!(WsHandle::spawn("wss://10.77.0.1/ws".into(), tx.clone()).is_err());
        assert!(WsHandle::spawn("ws://".into(), tx).is_err());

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
        assert!(sleep_interruptible(Duration::from_secs(5), &shutdown, &reconnect));
        shutdown.store(true, Ordering::Release);
        assert!(!sleep_interruptible(Duration::from_secs(5), &shutdown, &reconnect));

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
        let mut handle = WsHandle::spawn(format!("ws://{addr}/ws"), wake_tx).unwrap();
        let out_tx = handle.outbound_sender();

        let ev1 = wake_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(ev1, NativeEvent::WsConnected);

        let ev2 = wake_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(ev2, NativeEvent::WsFrame(vec![0x05, 0, 0, 0, 1, b'a']));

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
                    NativeEvent::WsConnected => saw_second_connect = true,
                    NativeEvent::WsFrame(b) if b == vec![0x05, 0, 0, 0, 1, b'b'] => {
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
}
