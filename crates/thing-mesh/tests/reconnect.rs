//! Transport loss and the link's own reconnect: records stand, the backoff is a deadline, a
//! snapshot ends it.

mod support;

use std::time::{Duration, Instant};
use support::*;
use thing_core::port::{Change, Lookup, StatePort};
use thing_mesh::LinkStatus;

/// A Mesh live on `peer` with one state record `row` held.
fn live(peer: &Peer, options: thing_mesh::MeshOptions) -> Harness {
    let mut host = Harness::new(options);
    host.mesh.set_route(&provider("p"), route(peer));
    host.want("p", STATE);
    peer.answer_subscribe(vec![state_doc(STATE, "row", 1)]);
    peer.serve_rows(Some(vec![member(0, "n")]));
    host.until(|mesh, _| mesh.synced(&provider("p"), &thing_contract::SchemaId::new(STATE)) && mesh.status(&provider("p")) == LinkStatus::Live);
    host
}

fn offline(attempt: u32) -> impl Fn(&thing_mesh::Mesh, &[Change]) -> bool {
    move |mesh, _| matches!(mesh.status(&provider("p")), LinkStatus::Offline { attempt: found, .. } if found == attempt)
}

#[test]
fn transport_loss_keeps_every_record_and_queues_no_change() {
    let peer = Peer::start();
    let mut host = live(&peer, options());
    let row = address("p", STATE, "row");
    assert!(matches!(host.mesh.read(&row), Lookup::Present(_)));

    peer.disconnect();
    let changes = host.until(offline(1));

    assert!(matches!(host.mesh.read(&row), Lookup::Present(_)), "a record leaves by the provider's word, not by a lost link");
    assert!(changes.is_empty(), "no change was queued: {changes:?}");
    assert!(!host.mesh.synced(&provider("p"), &thing_contract::SchemaId::new(STATE)), "the session is gone");
}

#[test]
fn a_reconnect_waits_its_backoff_grows_it_to_the_cap_and_a_snapshot_resets_it() {
    let peer = Peer::start();
    let mut options = options();
    options.reconnect_base = Duration::from_millis(100);
    options.reconnect_cap = Duration::from_millis(400);
    options.connect_timeout = Duration::from_millis(200);
    let mut host = live(&peer, options);

    peer.disconnect();
    peer.refuse_connects();
    host.until(offline(1));
    let first_loss = Instant::now();
    // The first retry comes after base * 2^1; the lower bound has slack for the time the host took to see the loss.
    loop {
        if peer.events.recv_timeout(Duration::from_secs(5)).expect("the peer saw a connect") == PeerEvent::ConnectSeen {
            break;
        }
    }
    assert!(first_loss.elapsed() >= Duration::from_millis(150), "the retry came too soon: {:?}", first_loss.elapsed());

    // Each failed reconnect is another loss: the attempt grows.
    host.until(offline(2));
    host.until(offline(3));

    // The peer answers again: the snapshot makes the link live and forgets the failures.
    peer.disconnect();
    peer.answer_subscribe(vec![state_doc(STATE, "row", 2)]);
    host.until(|mesh, _| mesh.status(&provider("p")) == LinkStatus::Live);
    peer.disconnect();
    host.until(offline(1));
}
