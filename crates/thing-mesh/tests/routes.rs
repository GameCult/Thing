//! Where a provider is comes from outside; the link blocks and the core thread never waits.

mod support;

use cultnet_rs::DatabaseChangeKind;
use std::time::{Duration, Instant};
use support::*;
use thing_contract::SchemaId;
use thing_core::port::{Change, Lookup, StatePort};
use thing_mesh::LinkStatus;

fn idle(host: &Harness) {
    while !host.mesh.link_idle() {
        std::thread::yield_now();
    }
}

#[test]
fn an_interest_with_no_route_waits_and_a_route_pushed_later_connects_and_delivers() {
    let peer = Peer::start();
    let mut host = Harness::new(options());
    let row = address("p", STATE, "row");
    host.want("p", STATE);
    assert_eq!(host.mesh.read(&row), Lookup::Absent);
    assert_eq!(host.mesh.status(&provider("p")), LinkStatus::NoRoute);

    host.mesh.set_route(&provider("p"), route(&peer));
    host.wait_wake(); // Connecting is a status change
    peer.answer_subscribe(vec![state_doc(STATE, "row", 1)]);
    peer.serve_rows(Some(vec![member(0, "n")]));
    host.until(|mesh, _| matches!(mesh.read(&row), Lookup::Present(_)));
    assert_eq!(host.mesh.status(&provider("p")), LinkStatus::Live);

    // Letting go of the route keeps what was held.
    host.mesh.set_route(&provider("p"), None);
    host.until(|mesh, _| mesh.status(&provider("p")) == LinkStatus::NoRoute);
    assert!(matches!(host.mesh.read(&row), Lookup::Present(_)));
}

#[test]
fn a_changed_route_connects_the_new_peer_and_its_snapshot_reconciles_the_old_records() {
    let (first, second) = (Peer::start(), Peer::start());
    let mut host = Harness::new(options());
    host.mesh.set_route(&provider("p"), route(&first));
    host.want("p", STATE);
    first.answer_subscribe(vec![state_doc(STATE, "old", 1), state_doc(STATE, "kept", 2)]);
    first.serve_rows(Some(vec![member(0, "n")]));
    host.until(|mesh, _| matches!(mesh.read(&address("p", STATE, "old")), Lookup::Present(_)));

    host.mesh.set_route(&provider("p"), route(&second));
    assert!(matches!(host.mesh.read(&address("p", STATE, "old")), Lookup::Present(_)), "old records stand until the new snapshot");
    second.answer_subscribe(vec![state_doc(STATE, "kept", 2)]);
    second.serve_rows(Some(vec![member(0, "n")]));
    let changes = host.until(|mesh, _| mesh.read(&address("p", STATE, "old")) == Lookup::Absent);
    assert!(changes.contains(&Change::Delete(address("p", STATE, "old"))));
}

#[test]
fn the_core_thread_and_close_do_not_wait_on_a_peer_that_never_answers() {
    let peer = Peer::start();
    peer.refuse_connects();
    let mut options = options();
    options.connect_timeout = Duration::from_millis(300);
    let mut host = Harness::new(options);
    host.mesh.set_route(&provider("p"), route(&peer));

    let started = Instant::now();
    host.want("p", STATE);
    host.mesh.drain();
    host.mesh.read(&address("p", STATE, "row"));
    assert!(started.elapsed() < Duration::from_millis(50), "a drain waited: {:?}", started.elapsed());

    let started = Instant::now();
    host.mesh.close();
    assert!(started.elapsed() < Duration::from_millis(300 + 500 + 500), "close waited: {:?}", started.elapsed());
}

#[test]
fn a_silent_live_link_does_not_leave_its_wait() {
    let peer = Peer::start();
    let mut host = Harness::new(options());
    host.mesh.set_route(&provider("p"), route(&peer));
    host.want("p", STATE);
    peer.answer_subscribe(vec![state_doc(STATE, "row", 1)]);
    peer.serve_rows(Some(vec![member(0, "n")]));
    host.until(|mesh, _| mesh.synced(&provider("p"), &SchemaId::new(STATE)));
    idle(&host);

    let before = host.mesh.link_passes();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(host.mesh.link_passes(), before, "the link woke with nothing to do");
}

#[test]
fn a_pending_backoff_wakes_the_link_at_its_deadline_and_not_before() {
    let peer = Peer::start();
    peer.refuse_connects();
    let mut options = options();
    options.connect_timeout = Duration::from_millis(100);
    options.reconnect_base = Duration::from_millis(300); // the first wait is 600 ms
    options.reconnect_cap = Duration::from_secs(5);
    let mut host = Harness::new(options);
    host.mesh.set_route(&provider("p"), route(&peer));
    host.want("p", STATE);
    host.until(|mesh, _| matches!(mesh.status(&provider("p")), LinkStatus::Offline { attempt: 1, .. }));
    idle(&host);

    let before = host.mesh.link_passes();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(host.mesh.link_passes(), before, "the link woke before its deadline");
    host.until(|mesh, _| matches!(mesh.status(&provider("p")), LinkStatus::Offline { attempt: 2, .. }));
    assert!(host.mesh.link_passes() > before);
}

#[test]
fn a_wake_that_lands_while_the_link_is_blocked_is_never_lost() {
    let peer = Peer::start();
    let mut host = Harness::new(options());
    host.mesh.set_route(&provider("p"), route(&peer));
    host.want("p", STATE);
    let subscription = peer.answer_subscribe(vec![state_doc(STATE, "first", 0)]);
    peer.serve_rows(Some(vec![member(0, "n")]));
    host.until(|mesh, _| mesh.synced(&provider("p"), &SchemaId::new(STATE)));

    for n in 0..200u32 {
        // The event is released only once the link is blocked in its wait.
        idle(&host);
        let key = format!("row-{n}");
        peer.commit(&subscription, DatabaseChangeKind::Added, &key, STATE, Some(state_doc(STATE, &key, 1)));
        host.until(|mesh, _| matches!(mesh.read(&address("p", STATE, &key)), Lookup::Present(_)));
    }
}
