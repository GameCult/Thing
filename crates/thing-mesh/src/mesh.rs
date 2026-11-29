use crate::link::{Cmd, Inbound, Link, LinkMsg, LinkStatus, Shared};
use crate::options::{MeshOptions, Route};
use crate::wire::{admit_change, admit_snapshot};
use cultmesh_rs::CultMeshSubscriptionEvent;
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use thing_contract::{ProviderId, SchemaId};
use thing_core::port::{Address, Change, Interest, Lookup, Prefix, StatePort, SubscriptionId};
use thing_state::RecordStore;

type Wire = (ProviderId, SchemaId);

/// The host's `StatePort` over CultMesh subscriptions.
///
/// The core thread owns the `RecordStore` and every read; one link thread owns the sockets and
/// blocks (see the crate docs). Records change only inside [`drain`](StatePort::drain), so what
/// `read` returns is always what the drained changes sum to.
pub struct Mesh {
    store: RecordStore,
    /// The wires the link was last told to hold: derived from the store's interests at each drain.
    asked: HashSet<Wire>,
    /// Wires whose snapshot is admitted on the current session.
    synced: HashSet<Wire>,
    inbound: Receiver<Inbound>,
    link: Sender<LinkMsg>,
    thread: Option<JoinHandle<bool>>,
    shared: Arc<Shared>,
    max_queued: usize,
}

impl Mesh {
    /// Starts the link thread. Nothing connects until a route is pushed and an interest wants it.
    pub fn start(options: MeshOptions) -> std::io::Result<Self> {
        let (link, commands) = mpsc::channel();
        let (inbound_tx, inbound) = mpsc::channel();
        let shared = Arc::new(Shared::new());
        let max_queued = options.max_queued;
        let worker = Link::new(options, shared.clone(), inbound_tx, link.clone());
        let thread = std::thread::Builder::new().name("thing-mesh-link".into()).spawn(move || worker.run(commands))?;
        Ok(Self {
            store: RecordStore::new(),
            asked: HashSet::new(),
            synced: HashSet::new(),
            inbound,
            link,
            thread: Some(thread),
            shared,
            max_queued,
        })
    }

    /// Where `provider` is reached, or `None` to let go of it. A push from whatever owns discovery.
    /// A changed route drops the old client and connects the new one; the records already held
    /// stand until the new snapshot reconciles them.
    pub fn set_route(&self, provider: &ProviderId, route: Option<Route>) {
        let _ = self.link.send(LinkMsg::Cmd(Cmd::SetRoute(provider.clone(), route)));
    }

    pub fn status(&self, provider: &ProviderId) -> LinkStatus {
        self.shared.status_of(provider)
    }

    /// Whether `provider`'s `schema` has had its snapshot admitted on the current session.
    pub fn synced(&self, provider: &ProviderId, schema: &SchemaId) -> bool {
        self.synced.contains(&(provider.clone(), schema.clone()))
    }

    /// `callback` runs on the link thread after inbound events were handed to the Mesh and after a
    /// status change. It carries no data: the host drains on its own thread. It must not block. A panic
    /// in it is caught and reported on stderr; the link thread, which serves every provider, goes on.
    pub fn on_wake(&self, callback: impl Fn() + Send + Sync + 'static) {
        *self.shared.notify.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Arc::new(callback));
    }

    /// Unsubscribes every live wire, waits up to 500 ms per peer for its acknowledgement, joins
    /// every thread, and returns whether every peer acknowledged.
    pub fn close(mut self) -> bool {
        self.stop(true)
    }

    fn stop(&mut self, wait: bool) -> bool {
        let Some(thread) = self.thread.take() else { return false };
        let _ = self.link.send(LinkMsg::Cmd(Cmd::Shutdown { wait }));
        thread.join().unwrap_or(false)
    }

    /// The link thread's passes: how many times it left its wait. Test builds only.
    #[cfg(test)]
    pub(crate) fn link_passes(&self) -> u64 {
        self.shared.hooks.passes.load(Ordering::SeqCst)
    }

    /// Whether the link thread is blocked in its wait right now. Test builds only.
    #[cfg(test)]
    pub(crate) fn link_idle(&self) -> bool {
        self.shared.hooks.idle.load(Ordering::SeqCst)
    }

    /// The seams of the link thread, for tests.
    #[cfg(test)]
    pub(crate) fn hooks(&self) -> &crate::link::Hooks {
        &self.shared.hooks
    }

    /// A signal for each time the link refused to drain a client at the inbound bound. Test builds only.
    #[cfg(test)]
    pub(crate) fn link_stalls(&self) -> Receiver<()> {
        let (tx, rx) = mpsc::channel();
        *self.shared.hooks.stalls.lock().unwrap_or_else(|p| p.into_inner()) = Some(tx);
        rx
    }

    /// The unread inbound weight the link has handed over. Test builds only.
    #[cfg(test)]
    pub(crate) fn inbound_weight(&self) -> usize {
        self.shared.weight.load(Ordering::SeqCst)
    }

    /// Tell the link which (provider, schema) wires the interests need, and let go of the rest.
    /// Reconciling here and not in `subscribe` is deliberate: core releases a surface's old
    /// interest before holding the new one's, and a hold and release inside one frame sends nothing.
    fn reconcile(&mut self) {
        let desired: HashSet<Wire> = self
            .store
            .interests()
            .map(|interest| match interest {
                Interest::Record(address) => (address.provider.clone(), address.schema.clone()),
                Interest::Prefix(prefix) => (prefix.provider.clone(), prefix.schema.clone()),
            })
            .collect();
        let mut wanted: Vec<&Wire> = desired.difference(&self.asked).collect();
        wanted.sort_by(|a, b| (a.0.as_str(), a.1.as_str()).cmp(&(b.0.as_str(), b.1.as_str())));
        for (provider, schema) in wanted {
            let _ = self.link.send(LinkMsg::Cmd(Cmd::Want(provider.clone(), schema.clone())));
        }
        let mut released: Vec<Wire> = self.asked.difference(&desired).cloned().collect();
        released.sort_by(|a, b| (a.0.as_str(), a.1.as_str()).cmp(&(b.0.as_str(), b.1.as_str())));
        for (provider, schema) in released {
            let _ = self.link.send(LinkMsg::Cmd(Cmd::Drop(provider.clone(), schema.clone())));
            self.store.purge(&provider, &schema);
            self.synced.remove(&(provider, schema));
        }
        self.asked = desired;
    }

    fn admit(&mut self, batch: Inbound) {
        for event in batch.events {
            match event {
                CultMeshSubscriptionEvent::Snapshot { subscription_id, documents } => {
                    let wire = (batch.provider.clone(), SchemaId::new(subscription_id));
                    if self.asked.contains(&wire) {
                        admit_snapshot(&mut self.store, &wire.0, &wire.1, documents);
                        self.synced.insert(wire);
                    }
                }
                CultMeshSubscriptionEvent::Commit { subscription_id, changes } => {
                    let wire = (batch.provider.clone(), SchemaId::new(subscription_id));
                    if self.asked.contains(&wire) {
                        for change in changes {
                            admit_change(&mut self.store, &wire.0, &wire.1, change);
                        }
                    }
                }
                // The session is gone: nothing is synced until the next snapshot. Records stand.
                CultMeshSubscriptionEvent::Faulted { .. } | CultMeshSubscriptionEvent::Disconnected { .. } => {
                    self.synced.retain(|(provider, _)| provider != &batch.provider);
                }
            }
        }
    }
}

impl StatePort for Mesh {
    fn read(&self, address: &Address) -> Lookup {
        self.store.read(address)
    }

    fn list(&self, prefix: &Prefix) -> Vec<Lookup> {
        self.store.list(prefix)
    }

    fn subscribe(&mut self, interest: Interest) -> SubscriptionId {
        self.store.subscribe(interest)
    }

    fn unsubscribe(&mut self, id: SubscriptionId) {
        self.store.unsubscribe(id)
    }

    fn drain(&mut self) -> Vec<Change> {
        self.reconcile();
        let batches: Vec<Inbound> = self.inbound.try_iter().collect();
        for batch in batches {
            self.shared.weight.fetch_sub(batch.weight, Ordering::SeqCst);
            self.admit(batch);
        }
        if self.shared.weight.load(Ordering::SeqCst) < self.max_queued && self.shared.stalled.swap(false, Ordering::SeqCst) {
            let _ = self.link.send(LinkMsg::Resume);
        }
        self.store.drain()
    }
}

/// Best effort: the unsubscribes are sent, no peer's answer is awaited, every thread is joined.
impl Drop for Mesh {
    fn drop(&mut self) {
        self.stop(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::MeshOptions;

    /// The link is told to resume when the unread weight is under the bound, and not at the bound.
    #[test]
    fn the_link_resumes_only_when_the_unread_weight_is_under_the_bound() {
        let mut options = MeshOptions::new("t");
        options.max_queued = 5;
        let mut mesh = Mesh::start(options).unwrap();
        let (watch, seen) = mpsc::channel();
        let real = std::mem::replace(&mut mesh.link, watch);
        let mut seen_resume = Vec::new();
        for weight in [5, 6, 4] {
            mesh.shared.weight.store(weight, Ordering::SeqCst);
            mesh.shared.stalled.store(true, Ordering::SeqCst);
            mesh.drain();
            seen_resume.push((matches!(seen.try_recv(), Ok(LinkMsg::Resume)), mesh.shared.stalled.load(Ordering::SeqCst)));
        }
        // Put the real channel back before asserting: a failed assertion must not leave the Mesh joining a thread nobody tells to stop.
        mesh.link = real;
        // At the bound or over it, the link is not resumed and stays stalled; under it, it is resumed and the stall is cleared.
        assert_eq!(seen_resume, [(false, true), (false, true), (true, false)]);
    }
}
