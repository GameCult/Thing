//! Tests that watch the link thread: they read seams only a test build has (passes, idleness,
//! stalls, the unread weight, gates on the connect one-shot and on the wake handler).

mod bounds;
mod lifecycle;
mod routes;
mod wake;

use crate::support::Harness;
use std::time::{Duration, Instant};

/// Waits until the link thread is blocked in its wait; fails when it never gets there.
pub(crate) fn idle(host: &Harness) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !host.mesh.link_idle() {
        assert!(Instant::now() < deadline, "the link thread never went idle");
        std::thread::yield_now();
    }
}

/// Waits until the link has handled one more message than `before` and is blocked again.
pub(crate) fn settled_after(host: &Harness, before: u64) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while host.mesh.link_passes() <= before || !host.mesh.link_idle() {
        assert!(Instant::now() < deadline, "the link thread never handled the message");
        std::thread::yield_now();
    }
}

/// Waits until `condition` holds; fails with `what` when it does not within the patience.
pub(crate) fn wait_for(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < deadline, "never: {what}");
        std::thread::yield_now();
    }
}

/// A Mesh live on `peer` for the state wire, one record `first` held, and the link blocked again.
pub(crate) fn live(peer: &crate::support::Peer, with: crate::MeshOptions) -> (Harness, String) {
    use crate::support::*;
    let mut host = Harness::new(with);
    host.mesh.set_route(&provider("p"), route(peer));
    host.want("p", STATE);
    let subscription = peer.answer_subscribe(vec![state_doc(STATE, "first", 0)]);
    peer.serve_rows(Some(vec![member(0, "n")]));
    host.until(|mesh, _| mesh.synced(&provider("p"), &thing_contract::SchemaId::new(STATE)));
    idle(&host);
    (host, subscription)
}
