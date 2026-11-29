//! A scripted subscription peer: a real RUDP session on a loopback socket that replays what a test
//! sends it and reports what it receives. Ported from CultLib's `packages/cultmesh-rs/tests/rudp_subscription.rs`
//! (`thing2:ruling:mesh-loopback-peer`: a test-only copy until CultLib exports one). cultnet-rs has no
//! subscription server, so no real in-process server exists.

#![allow(dead_code)]

use cultnet_rs::{
    CultNetMessage, CultNetRudpSocketMode, CultNetRudpSocketTransportConnection, CultNetRudpSocketTransportOptions,
    CultNetWireContract, decode_cultnet_message_from_slice, decode_rudp_packet, encode_cultnet_message_to_vec,
};
use std::net::{SocketAddr, UdpSocket};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub enum PeerCommand {
    Send(Vec<u8>),
    /// Ends the session and waits for a new Connect.
    Disconnect,
    /// Reads nothing and answers nothing (no pong, no ack) until `Disconnect`: a peer that died without a goodbye.
    Stall,
    /// Between sessions, reads and answers no Connect, but reports each one it sees, until `Disconnect`: a peer that
    /// is unreachable while a client tries to reconnect.
    Refuse,
    Stop,
}

/// What the peer's thread says about itself, so a test waits for a fact and not for a sleep.
#[derive(Debug, PartialEq, Eq)]
pub enum PeerEvent {
    /// `Stall` has taken effect: the peer reads nothing from now on.
    Stalled,
    /// `Refuse` has taken effect: no Connect sent from now on is answered.
    Refusing,
    /// A Connect arrived while refusing.
    ConnectSeen,
    /// The client ended the session and said why.
    Goodbye(Vec<u8>),
}

/// A peer that accepts RUDP connects on a loopback socket and reports every schema message it receives.
pub struct Peer {
    pub addr: SocketAddr,
    commands: Sender<PeerCommand>,
    pub received: Receiver<CultNetMessage>,
    pub events: Receiver<PeerEvent>,
    thread: Option<JoinHandle<()>>,
}

impl Peer {
    pub fn start() -> Self {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = socket.local_addr().unwrap();
        let (commands, command_rx) = mpsc::channel();
        let (received_tx, received) = mpsc::channel();
        let (event_tx, events) = mpsc::channel();
        let thread = thread::spawn(move || serve(socket, command_rx, received_tx, event_tx));
        Self { addr, commands, received, events, thread: Some(thread) }
    }

    pub fn send(&self, message: &CultNetMessage) {
        let payload = encode_cultnet_message_to_vec(message, CultNetWireContract::CultNetSchemaV0).unwrap();
        self.commands.send(PeerCommand::Send(payload)).unwrap();
    }

    pub fn send_raw(&self, payload: Vec<u8>) {
        self.commands.send(PeerCommand::Send(payload)).unwrap();
    }

    /// Returns once the peer's thread has entered the stall, so what the test does next meets a peer that is
    /// silent, not one that has not yet read the command.
    pub fn stall(&self) {
        self.commands.send(PeerCommand::Stall).unwrap();
        self.expect(PeerEvent::Stalled);
    }

    pub fn expect(&self, expected: PeerEvent) {
        let event = self.events.recv_timeout(Duration::from_secs(5)).expect("the peer reported an event");
        assert_eq!(event, expected);
    }

    /// Returns once the peer is refusing Connects, so none sent after it returns is answered.
    pub fn refuse_connects(&self) {
        self.commands.send(PeerCommand::Refuse).unwrap();
        self.expect(PeerEvent::Refusing);
    }

    pub fn disconnect(&self) {
        self.commands.send(PeerCommand::Disconnect).unwrap();
    }

    pub fn next(&self) -> CultNetMessage {
        self.received.recv_timeout(Duration::from_secs(5)).expect("the peer received a message")
    }

    pub fn subscribe_id(&self) -> (String, String) {
        match self.next() {
            CultNetMessage::DatabaseSubscribeV1 { message_id, subscription_id, include_snapshot, .. } => {
                assert!(include_snapshot);
                (message_id, subscription_id)
            }
            other => panic!("expected a subscribe, got {other:?}"),
        }
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        let _ = self.commands.send(PeerCommand::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn serve(
    socket: UdpSocket,
    commands: Receiver<PeerCommand>,
    received: Sender<CultNetMessage>,
    events: Sender<PeerEvent>,
) {
    socket.set_read_timeout(Some(Duration::from_millis(2))).unwrap();
    'sessions: loop {
        // The client's connection id is its own epoch: read it from the Connect before the session exists.
        let mut wire = vec![0_u8; 65_535];
        let (length, _) = loop {
            match commands.try_recv() {
                Ok(PeerCommand::Stop) | Err(mpsc::TryRecvError::Disconnected) => return,
                Ok(PeerCommand::Refuse) => {
                    let _ = events.send(PeerEvent::Refusing);
                    loop {
                        match commands.try_recv() {
                            Ok(PeerCommand::Stop) | Err(mpsc::TryRecvError::Disconnected) => return,
                            Ok(PeerCommand::Disconnect) => continue 'sessions,
                            _ => {}
                        }
                        if let Ok((length, _)) = socket.recv_from(&mut wire) {
                            if decode_rudp_packet(&wire[..length])
                                .is_ok_and(|packet| packet.packet_type == cultnet_rs::CultNetRudpPacketType::Connect)
                            {
                                let _ = events.send(PeerEvent::ConnectSeen);
                            }
                        }
                    }
                }
                _ => {}
            }
            if let Ok(found) = socket.peek_from(&mut wire) {
                break found;
            }
        };
        // Only a Connect starts a session; whatever else is waiting (a dead session's pings and resends) is dropped.
        let packet = match decode_rudp_packet(&wire[..length]) {
            Ok(packet) if packet.packet_type == cultnet_rs::CultNetRudpPacketType::Connect => packet,
            _ => {
                let _ = socket.recv_from(&mut wire);
                continue;
            }
        };
        let mut session = CultNetRudpSocketTransportConnection::new(CultNetRudpSocketTransportOptions {
            media_delivery: None,
            runtime_id: "scripted-peer".into(),
            socket: socket.try_clone().unwrap(),
            mode: CultNetRudpSocketMode::Server,
            remote_addr: None,
            connection_id: packet.connection_id,
            initial_sequence: Some(1),
            resend_delay_ms: 10,
            transport_id: None,
            max_payload_bytes: None,
            max_fragment_bytes: Some(1200),
            max_pending_reliable_packets: Some(1024),
            media_reliable_expire_after_ms: None,
            reconnect_policy: None,
        })
        .unwrap();
        let mut said_goodbye = false;
        loop {
            while let Ok(command) = commands.try_recv() {
                match command {
                    PeerCommand::Send(payload) => {
                        session.send("schema", payload).unwrap();
                    }
                    PeerCommand::Disconnect => {
                        session.disconnect(b"scripted-goodbye".to_vec()).unwrap();
                        continue 'sessions;
                    }
                    PeerCommand::Stall => {
                        let _ = events.send(PeerEvent::Stalled);
                        loop {
                            match commands.recv() {
                                Ok(PeerCommand::Disconnect) => continue 'sessions,
                                Ok(PeerCommand::Stop) | Err(_) => return,
                                Ok(_) => {}
                            }
                        }
                    }
                    PeerCommand::Refuse => {}
                    PeerCommand::Stop => return,
                }
            }
            while let Ok(Some(frame)) = session.receive_once() {
                if frame.channel_id == "schema" {
                    if let Ok(message) = decode_cultnet_message_from_slice(&frame.payload, CultNetWireContract::CultNetSchemaV0) {
                        let _ = received.send(message);
                    }
                }
            }
            if let Some(reason) = session.disconnect_reason().filter(|_| !said_goodbye) {
                said_goodbye = true;
                let _ = events.send(PeerEvent::Goodbye(reason.to_vec()));
            }
            session.poll_resends().unwrap();
        }
    }
}
