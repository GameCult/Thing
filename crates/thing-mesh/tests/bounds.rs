//! Memory stays bounded from the peer to the host: the link stops reading at the bound, CultLib
//! faults what the link leaves, and a drain lets both go on.

mod support;

use cultnet_rs::DatabaseChangeKind;
use std::time::Duration;
use support::*;
use thing_core::port::{Lookup, StatePort};
use thing_mesh::LinkStatus;

#[test]
fn the_link_stops_at_the_inbound_bound_and_a_drain_resumes_it_with_no_timer() {
    let peer = Peer::start();
    let mut options = options();
    options.max_queued = 3;
    let mut host = Harness::new(options);
    let stalls = host.mesh.link_stalls();
    host.mesh.set_route(&provider("p"), route(&peer));
    host.want("p", STATE);
    let subscription = peer.answer_subscribe((0..3).map(|n| state_doc(STATE, &format!("row-{n}"), n)).collect());
    peer.serve_rows(Some(vec![member(0, "n")]));

    // The snapshot fills the bound, and the link stops there.
    stalls.recv_timeout(Duration::from_secs(5)).expect("the link stopped at the bound");
    assert_eq!(host.mesh.inbound_weight(), 3);

    // A further event wakes the link, which declines to read it.
    peer.commit(&subscription, DatabaseChangeKind::Added, "late", STATE, Some(state_doc(STATE, "late", 9)));
    stalls.recv_timeout(Duration::from_secs(5)).expect("the link declined the late event");
    assert_eq!(host.mesh.inbound_weight(), 3, "nothing past the bound is handed over");

    // The host's drain brings the weight under the bound; the link resumes and hands the event over.
    host.until(|mesh, _| matches!(mesh.read(&address("p", STATE, "late")), Lookup::Present(_)));
    assert!(matches!(host.mesh.read(&address("p", STATE, "row-2")), Lookup::Present(_)));
}

#[test]
fn a_snapshot_past_the_clients_own_bound_faults_and_the_link_resubscribes_and_recovers() {
    let peer = Peer::start();
    let mut options = options();
    options.max_undrained = 2;
    let mut host = Harness::new(options);
    host.mesh.set_route(&provider("p"), route(&peer));
    host.want("p", STATE);
    peer.answer_subscribe((0..3).map(|n| state_doc(STATE, &format!("row-{n}"), n)).collect());

    host.until(|mesh, _| matches!(mesh.status(&provider("p")), LinkStatus::Offline { attempt: 1, .. }));
    assert!(!host.mesh.synced(&provider("p"), &thing_contract::SchemaId::new(STATE)));

    // The fault takes the same path as a lost session: after its backoff the subscription is sent again.
    peer.answer_subscribe((0..2).map(|n| state_doc(STATE, &format!("row-{n}"), n)).collect());
    peer.serve_rows(Some(vec![member(0, "n")]));
    host.until(|mesh, _| mesh.status(&provider("p")) == LinkStatus::Live);
    assert!(matches!(host.mesh.read(&address("p", STATE, "row-1")), Lookup::Present(_)));
}
