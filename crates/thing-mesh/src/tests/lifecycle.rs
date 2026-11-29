//! What the link does when routes and interests come and go, and what the host reads meanwhile.

use super::{idle, live, settled_after};
use crate::LinkStatus;
use crate::link::ConnectGate;
use crate::support::*;
use std::sync::mpsc;
use thing_contract::SchemaId;
use thing_core::port::{Lookup, StatePort};

fn synced(host: &Harness) -> bool {
    host.mesh.synced(&provider("p"), &SchemaId::new(STATE))
}

/// A connect that finishes for a route no longer set is closed, and the route now set connects:
/// the old client must not be installed for it.
#[test]
fn a_connect_that_succeeds_late_for_an_old_route_is_closed_and_the_current_route_connects() {
    let (old, current) = (Peer::start(), Peer::start());
    let mut host = Harness::new(options());
    let (reached, at_gate) = mpsc::channel();
    let (release_tx, release) = mpsc::channel();
    *host.mesh.hooks().connect_gate.lock().unwrap() = Some(ConnectGate { reached, release });
    host.mesh.set_route(&provider("p"), route(&old));
    host.want("p", STATE);
    at_gate.recv_timeout(PATIENCE).expect("the old route connected");
    idle(&host);

    let passes = host.mesh.link_passes();
    host.mesh.set_route(&provider("p"), route(&current));
    settled_after(&host, passes);
    // The new route waits for the connect in flight (one per provider), and the provider is connecting, not routeless.
    assert_eq!(host.mesh.status(&provider("p")), LinkStatus::Connecting);

    release_tx.send(()).unwrap();
    match old.events.recv_timeout(PATIENCE) {
        Ok(PeerEvent::Goodbye(_)) => {}
        other => panic!("the old client was not closed: {other:?}"),
    }
    current.answer_subscribe(vec![state_doc(STATE, "row", 1)]);
    current.serve_rows(Some(vec![member(0, "n")]));
    host.until(|mesh, _| mesh.status(&provider("p")) == LinkStatus::Live && matches!(mesh.read(&address("p", STATE, "row")), Lookup::Present(_)));
}

/// Nothing connects until a route and an interest both exist.
#[test]
fn a_route_with_nothing_wanted_connects_nothing() {
    let peer = Peer::start();
    peer.refuse_connects();
    let host = Harness::new(options());
    idle(&host);
    let passes = host.mesh.link_passes();
    host.mesh.set_route(&provider("p"), route(&peer));
    settled_after(&host, passes);
    assert_eq!(host.mesh.status(&provider("p")), LinkStatus::NoRoute);
    assert!(peer.events.try_recv().is_err(), "a connect was attempted");
}

/// The last interest to let go takes the session with it, as `NoRoute` says.
#[test]
fn letting_go_of_the_last_interest_closes_the_session_and_reads_no_route() {
    let peer = Peer::start();
    let mut host = Harness::new(options());
    host.mesh.set_route(&provider("p"), route(&peer));
    let first = host.want("p", STATE);
    let second = host.mesh.subscribe(thing_core::port::Interest::Record(address("p", STATE, "row")));
    peer.answer_subscribe(vec![state_doc(STATE, "row", 1)]);
    peer.serve_rows(Some(vec![member(0, "n")]));
    host.until(|mesh, _| mesh.status(&provider("p")) == LinkStatus::Live);

    // One interest still wants the wire: the session stays.
    host.mesh.unsubscribe(first);
    host.mesh.drain();
    assert_eq!(host.mesh.status(&provider("p")), LinkStatus::Live);

    host.mesh.unsubscribe(second);
    host.mesh.drain();
    match peer.next() {
        cultnet_rs::CultNetMessage::DatabaseUnsubscribe { subscription_id, .. } => assert_eq!(subscription_id, STATE),
        other => panic!("expected an unsubscribe, got {other:?}"),
    }
    match peer.events.recv_timeout(PATIENCE) {
        Ok(PeerEvent::Goodbye(_)) => {}
        other => panic!("the session was not closed: {other:?}"),
    }
    host.until(|mesh, _| mesh.status(&provider("p")) == LinkStatus::NoRoute);
    assert!(!synced(&host));
}

/// A pushed route ends the old session: what the host reads says so at once.
#[test]
fn a_route_push_ends_the_old_session_for_the_host() {
    let (peer, other) = (Peer::start(), Peer::start());
    let (mut host, _) = live(&peer, options());
    assert!(synced(&host));
    host.mesh.set_route(&provider("p"), route(&other));
    host.until(|mesh, _| !mesh.synced(&provider("p"), &SchemaId::new(STATE)) && mesh.status(&provider("p")) == LinkStatus::Connecting);
    assert!(matches!(host.mesh.read(&address("p", STATE, "first")), Lookup::Present(_)), "records stand");

    host.mesh.set_route(&provider("p"), None);
    host.until(|mesh, _| mesh.status(&provider("p")) == LinkStatus::NoRoute);
    assert!(!synced(&host));
}
