//! The wake path: nothing CultLib announces is lost, a burst is one pass, and a host callback
//! that panics does not end the link.

use super::{idle, live, settled_after, wait_for};
use crate::LinkStatus;
use crate::link::ConnectGate;
use crate::support::*;
use cultnet_rs::DatabaseChangeKind;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use thing_contract::SchemaId;
use thing_core::port::{Lookup, StatePort};

fn has(mesh: &crate::Mesh, key: &str) -> bool {
    matches!(mesh.read(&address("p", STATE, key)), Lookup::Present(_))
}

/// A wake that reaches the link while its `Connected` still waits cannot drain a client that is not
/// installed yet. The connect one-shot is held after it connected; the peer ends the session meanwhile.
#[test]
fn a_wake_that_reaches_the_link_before_its_client_is_installed_is_not_lost() {
    let peer = Peer::start();
    let mut host = Harness::new(options());
    let (reached, at_gate) = mpsc::channel();
    let (release_tx, release) = mpsc::channel();
    *host.mesh.hooks().connect_gate.lock().unwrap() = Some(ConnectGate { reached, release });
    host.mesh.set_route(&provider("p"), route(&peer));
    host.want("p", STATE);
    at_gate.recv_timeout(PATIENCE).expect("the connect reached its gate");
    idle(&host);

    let (wakes, passes) = (host.mesh.hooks().wakes.load(Ordering::SeqCst), host.mesh.link_passes());
    peer.disconnect();
    wait_for("the client woke the link", || host.mesh.hooks().wakes.load(Ordering::SeqCst) > wakes);
    settled_after(&host, passes); // the link has handled that wake, with no client to read
    release_tx.send(()).unwrap();

    host.until(|mesh, _| matches!(mesh.status(&provider("p")), LinkStatus::Offline { attempt: 1, .. }));
}

/// An event that lands after the link's last look at a client, in the window the wake flag exists to
/// close, still wakes the link. The wake handler is held after it drained; the second event arrives
/// meanwhile. A flag cleared after the drain would swallow the second event's wake.
#[test]
fn an_event_that_lands_after_the_drain_but_before_the_handler_ends_is_read() {
    let peer = Peer::start();
    let (mut host, subscription) = live(&peer, options());

    let (entered_tx, entered) = mpsc::channel();
    let (release_tx, release) = mpsc::channel();
    let first = AtomicBool::new(true);
    let release = Mutex::new(release);
    *host.mesh.hooks().after_drain.lock().unwrap() = Some(Box::new(move || {
        if first.swap(false, Ordering::SeqCst) {
            let _ = entered_tx.send(());
            let _ = release.lock().unwrap().recv();
        }
    }));

    let wakes = host.mesh.hooks().wakes.load(Ordering::SeqCst);
    peer.commit(&subscription, DatabaseChangeKind::Added, "e1", STATE, Some(state_doc(STATE, "e1", 1)));
    entered.recv_timeout(PATIENCE).expect("the handler drained and stopped at the hook");
    peer.commit(&subscription, DatabaseChangeKind::Added, "e2", STATE, Some(state_doc(STATE, "e2", 2)));
    wait_for("the second event reached the client", || host.mesh.hooks().wakes.load(Ordering::SeqCst) >= wakes + 2);
    release_tx.send(()).unwrap();

    host.until(|mesh, _| has(mesh, "e2"));
}

/// 600 events that queue while the link is held busy cost one more pass, not 600: the flag lets one
/// wake stand for them all.
#[test]
fn six_hundred_queued_events_cost_one_pass() {
    let peer = Peer::start();
    let (mut host, subscription) = live(&peer, options());

    let (entered_tx, entered) = mpsc::channel();
    let (release_tx, release) = mpsc::channel::<()>();
    let (armed, release) = (AtomicBool::new(true), Mutex::new(release));
    host.on_wake_first(move || {
        if armed.swap(false, Ordering::SeqCst) {
            let _ = entered_tx.send(());
            let _ = release.lock().unwrap().recv();
        }
    });

    let wakes = host.mesh.hooks().wakes.load(Ordering::SeqCst);
    peer.commit(&subscription, DatabaseChangeKind::Added, "row-0", STATE, Some(state_doc(STATE, "row-0", 0)));
    entered.recv_timeout(PATIENCE).expect("the first event held the link in the host's callback");
    let passes = host.mesh.link_passes();
    for n in 1..600u32 {
        let key = format!("row-{n}");
        peer.commit(&subscription, DatabaseChangeKind::Added, &key, STATE, Some(state_doc(STATE, &key, 1)));
    }
    wait_for("every event reached the client", || host.mesh.hooks().wakes.load(Ordering::SeqCst) >= wakes + 600);
    release_tx.send(()).unwrap();

    host.until(|mesh, _| has(mesh, "row-599"));
    // A message of its own, queued behind every wake the burst sent, marks the end of them.
    let before_marker = host.mesh.link_passes();
    host.mesh.set_route(&provider("marker"), None);
    settled_after(&host, before_marker);
    assert_eq!(host.mesh.link_passes() - passes, 2, "one pass for the burst's wake and one for the marker");
}

/// The callback is the host's code: when it panics the link, which serves every provider, goes on.
#[test]
fn a_panicking_wake_callback_does_not_end_the_link() {
    let (first, second) = (Peer::start(), Peer::start());
    let mut host = Harness::new(options());
    let armed = Arc::new(AtomicBool::new(true));
    host.on_wake_first(move || {
        if armed.swap(false, Ordering::SeqCst) {
            panic!("the host's callback has a bug");
        }
    });
    host.mesh.set_route(&provider("one"), route(&first));
    host.want("one", STATE); // Connecting is a status change: the callback panics here

    host.mesh.set_route(&provider("p"), route(&second));
    host.want("p", STATE);
    second.answer_subscribe(vec![state_doc(STATE, "row", 1)]);
    second.serve_rows(Some(vec![member(0, "n")]));
    host.until(|mesh, _| mesh.synced(&provider("p"), &SchemaId::new(STATE)) && has(mesh, "row"));
    assert_eq!(host.mesh.status(&provider("p")), LinkStatus::Live);
    assert!(host.mesh.close(), "the link thread was alive to close its clients");
}
