//! The Mesh's end: every live wire is unsubscribed and every thread is joined.

mod support;

use cultnet_rs::CultNetMessage;
use support::*;
use thing_contract::SchemaId;
use thing_core::port::StatePort;

/// A Mesh live on `peer` for a state wire and a contract wire.
fn live_on_two_wires(peer: &Peer) -> Harness {
    let mut host = Harness::new(options());
    host.mesh.set_route(&provider("p"), route(peer));
    host.want("p", STATE);
    host.want("p", CATALOG);
    for _ in 0..2 {
        let (message_id, subscription, _) = peer.expect_subscribe();
        let documents = if subscription == STATE { vec![state_doc(STATE, "row", 1)] } else { vec![catalog_doc(&catalog("p", "main"))] };
        peer.send(&snapshot(&message_id, documents));
    }
    peer.serve_rows(Some(vec![member(0, "n")]));
    host.until(|mesh, _| {
        mesh.synced(&provider("p"), &SchemaId::new(STATE)) && mesh.synced(&provider("p"), &SchemaId::new(CATALOG))
    });
    host
}

fn unsubscribed(peer: &Peer) -> Vec<String> {
    let mut ids: Vec<String> = (0..2)
        .map(|_| match peer.next() {
            CultNetMessage::DatabaseUnsubscribe { subscription_id, .. } => subscription_id,
            other => panic!("expected an unsubscribe, got {other:?}"),
        })
        .collect();
    ids.sort();
    ids
}

#[test]
fn close_unsubscribes_each_live_wire_says_goodbye_and_reports_the_acknowledgement() {
    let peer = Peer::start();
    let host = live_on_two_wires(&peer);

    assert!(host.mesh.close(), "the peer acknowledged");

    assert_eq!(unsubscribed(&peer), [CATALOG, STATE]);
    assert!(matches!(peer.events.recv_timeout(std::time::Duration::from_secs(5)), Ok(PeerEvent::Goodbye(_))));
}

#[test]
fn dropping_the_mesh_does_the_same_without_waiting_for_the_peer() {
    let peer = Peer::start();
    let host = live_on_two_wires(&peer);

    drop(host);

    assert_eq!(unsubscribed(&peer), [CATALOG, STATE]);
}

#[test]
fn close_reports_false_when_a_peer_never_acknowledges() {
    let peer = Peer::start();
    let host = live_on_two_wires(&peer);
    peer.stall();

    assert!(!host.mesh.close(), "the peer said nothing, so nothing was acknowledged");
}
