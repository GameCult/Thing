//! The link thread: one per Mesh, owner of every CultLib client, blocked on one channel. It never
//! polls. It sleeps until a command, a CultLib wake, a finished connect, or the computed instant
//! of the earliest reconnect, and with nothing pending it sleeps indefinitely.

use crate::options::{MeshOptions, Route};
use crate::wire::selection;
use cultmesh_rs::{CultMeshRudpSubscriptionClient, CultMeshRudpSubscriptionOptions, CultMeshSubscriptionEvent};
use std::collections::{BTreeSet, HashMap};
use std::hash::{BuildHasher, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use thing_contract::{ProviderId, SchemaId};

/// How one provider's link stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkStatus {
    /// Nothing is connecting for the provider: it has no route, or no interest wants it (the client
    /// is closed when the last interest lets go).
    NoRoute,
    Connecting,
    /// A snapshot arrived on the current session.
    Live,
    /// The session ended or faulted, or a connect failed. `attempt` counts failures since the last snapshot.
    Offline { reason: String, attempt: u32 },
}

pub(crate) enum Cmd {
    Want(ProviderId, SchemaId),
    Drop(ProviderId, SchemaId),
    SetRoute(ProviderId, Option<Route>),
    /// With `wait`, each client's `close` waits for its peer's acknowledgement.
    Shutdown { wait: bool },
}

pub(crate) enum LinkMsg {
    Cmd(Cmd),
    /// A client has events waiting. Stale or early, it costs one drain of whatever client is current.
    Wake { provider: ProviderId },
    /// The Mesh drained, so the inbound weight may be under the bound again.
    Resume,
    Connected { provider: ProviderId, generation: u64, result: Result<CultMeshRudpSubscriptionClient, String> },
}

/// One client's events, as CultLib delivered them, with their weight.
pub(crate) struct Inbound {
    pub provider: ProviderId,
    pub events: Vec<CultMeshSubscriptionEvent>,
    pub weight: usize,
}

type Notify = Arc<dyn Fn() + Send + Sync + 'static>;

/// What the Mesh and the link thread share: the numbers a host or the core thread reads.
pub(crate) struct Shared {
    pub status: Mutex<HashMap<ProviderId, LinkStatus>>,
    /// Unread inbound weight: added by the link as it forwards, subtracted by the Mesh as it admits.
    pub weight: AtomicUsize,
    /// Set by the link when it stopped draining a client at the bound; cleared by the Mesh when it sends Resume.
    pub stalled: AtomicBool,
    pub notify: Mutex<Option<Notify>>,
    #[cfg(test)]
    pub hooks: Hooks,
}

/// What the tests observe of the link thread. Off in every consumer build.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Hooks {
    /// Each time the thread leaves its wait.
    pub passes: std::sync::atomic::AtomicU64,
    /// True while the thread is blocked in its wait.
    pub idle: AtomicBool,
    /// Told each time the link refused to drain a client at the inbound bound.
    pub stalls: Mutex<Option<Sender<()>>>,
    /// Each time a client's wake closure ran, whether or not it sent a message.
    pub wakes: Arc<std::sync::atomic::AtomicU64>,
    /// The next connect one-shot reports it connected and waits here before it sends `Connected`.
    pub connect_gate: Mutex<Option<ConnectGate>>,
    /// Run on the link thread after each `Wake` has drained its client.
    pub after_drain: Mutex<Option<Box<dyn Fn() + Send>>>,
}

#[cfg(test)]
pub(crate) struct ConnectGate {
    pub reached: Sender<()>,
    pub release: Receiver<()>,
}

impl Shared {
    pub fn new() -> Self {
        Self {
            status: Mutex::new(HashMap::new()),
            weight: AtomicUsize::new(0),
            stalled: AtomicBool::new(false),
            notify: Mutex::new(None),
            #[cfg(test)]
            hooks: Hooks::default(),
        }
    }

    pub fn status_of(&self, provider: &ProviderId) -> LinkStatus {
        self.status.lock().unwrap_or_else(|p| p.into_inner()).get(provider).cloned().unwrap_or(LinkStatus::NoRoute)
    }

    fn wake_host(&self) {
        let callback = self.notify.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some(callback) = callback {
            // The callback is the host's: a panic in it must not end the link, which serves every provider.
            // The payload is dropped inside its own catch, as CultLib's pump does for its wake.
            if let Err(payload) = catch_unwind(AssertUnwindSafe(|| callback())) {
                let what = payload.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| payload.downcast_ref::<String>().cloned());
                eprintln!("thing-mesh: the on_wake callback panicked ({}); the link goes on", what.as_deref().unwrap_or("no message"));
                let _ = catch_unwind(AssertUnwindSafe(move || drop(payload)));
            }
        }
    }

    fn set_status(&self, provider: &ProviderId, status: LinkStatus) {
        let changed = {
            let mut table = self.status.lock().unwrap_or_else(|p| p.into_inner());
            table.insert(provider.clone(), status.clone()).as_ref() != Some(&status)
        };
        if changed {
            self.wake_host();
        }
    }
}

struct Peer {
    route: Option<Route>,
    /// Bumped by every route change; a connect or a wake of an older generation is stale.
    generation: u64,
    wanted: BTreeSet<String>,
    client: Option<CultMeshRudpSubscriptionClient>,
    connecting: Option<JoinHandle<()>>,
    /// Set by the client's wake closure, cleared here before each drain.
    pending: Arc<AtomicBool>,
    /// The link stopped draining this client at the inbound bound and waits for a Resume.
    stopped: bool,
    attempt: u32,
    deadline: Option<Instant>,
}

impl Peer {
    fn new() -> Self {
        Self {
            route: None,
            generation: 0,
            wanted: BTreeSet::new(),
            client: None,
            connecting: None,
            pending: Arc::new(AtomicBool::new(false)),
            stopped: false,
            attempt: 0,
            deadline: None,
        }
    }
}

pub(crate) struct Link {
    options: MeshOptions,
    shared: Arc<Shared>,
    inbound: Sender<Inbound>,
    /// A sender to this thread's own channel, for the wake closures and connect one-shots.
    me: Sender<LinkMsg>,
    peers: HashMap<ProviderId, Peer>,
}

impl Link {
    pub fn new(options: MeshOptions, shared: Arc<Shared>, inbound: Sender<Inbound>, me: Sender<LinkMsg>) -> Self {
        Self { options, shared, inbound, me, peers: HashMap::new() }
    }

    /// Runs until Shutdown; returns whether every client's peer acknowledged its close.
    pub fn run(mut self, rx: Receiver<LinkMsg>) -> bool {
        loop {
            #[cfg(test)]
            self.shared.hooks.idle.store(true, Ordering::SeqCst);
            let message = match self.next_deadline() {
                Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(message) => Some(message),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => unreachable!("the link holds a sender to its own channel"),
                },
                None => Some(rx.recv().expect("the link holds a sender to its own channel")),
            };
            #[cfg(test)]
            {
                self.shared.hooks.idle.store(false, Ordering::SeqCst);
                self.shared.hooks.passes.fetch_add(1, Ordering::SeqCst);
            }
            match message {
                Some(LinkMsg::Cmd(Cmd::Shutdown { wait })) => return self.shutdown(&rx, wait),
                Some(message) => self.handle(message),
                None => {}
            }
            self.fire_deadlines();
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        self.peers.values().filter_map(|peer| peer.deadline).min()
    }

    fn handle(&mut self, message: LinkMsg) {
        match message {
            LinkMsg::Cmd(Cmd::Want(provider, schema)) => {
                let peer = self.peers.entry(provider.clone()).or_insert_with(Peer::new);
                peer.wanted.insert(schema.as_str().to_string());
                match &peer.client {
                    Some(client) => {
                        let _ = client.subscribe(schema.as_str(), selection(schema.as_str()));
                    }
                    None => self.connect(&provider),
                }
            }
            LinkMsg::Cmd(Cmd::Drop(provider, schema)) => {
                if let Some(peer) = self.peers.get_mut(&provider) {
                    peer.wanted.remove(schema.as_str());
                    if let Some(client) = &peer.client {
                        let _ = client.unsubscribe(schema.as_str());
                    }
                    if peer.wanted.is_empty() {
                        // Nothing wants the provider: its session goes, and so does any pending reconnect.
                        peer.client = None;
                        peer.stopped = false;
                        peer.attempt = 0;
                        peer.deadline = None;
                        self.shared.set_status(&provider, LinkStatus::NoRoute);
                    }
                }
            }
            LinkMsg::Cmd(Cmd::SetRoute(provider, route)) => {
                let peer = self.peers.entry(provider.clone()).or_insert_with(Peer::new);
                peer.route = route;
                peer.generation += 1;
                let had_session = peer.client.take().is_some();
                peer.stopped = false;
                peer.attempt = 0;
                peer.deadline = None;
                // A connect for the old route may still be in flight: the new one waits for it (one per
                // provider), and until then the provider is connecting, not routeless.
                let status = if route.is_some() && !peer.wanted.is_empty() { LinkStatus::Connecting } else { LinkStatus::NoRoute };
                if had_session {
                    // The old session is gone: queued behind what it delivered, so the Mesh stops calling its
                    // snapshots current.
                    let gone = vec![CultMeshSubscriptionEvent::Disconnected { reason: "the route changed".into() }];
                    Self::hand_over(&self.shared, &self.inbound, &provider, gone, 1);
                }
                self.shared.set_status(&provider, status);
                self.connect(&provider);
            }
            LinkMsg::Cmd(Cmd::Shutdown { .. }) => unreachable!("handled by the loop"),
            LinkMsg::Wake { provider } => {
                if let Some(peer) = self.peers.get(&provider) {
                    peer.pending.store(false, Ordering::SeqCst);
                    self.drain(&provider);
                    #[cfg(test)]
                    if let Some(hook) = &*self.shared.hooks.after_drain.lock().unwrap_or_else(|p| p.into_inner()) {
                        hook();
                    }
                }
            }
            LinkMsg::Resume => {
                let stopped: Vec<ProviderId> =
                    self.peers.iter().filter(|(_, peer)| peer.stopped).map(|(provider, _)| provider.clone()).collect();
                for provider in stopped {
                    self.drain(&provider);
                }
            }
            LinkMsg::Connected { provider, generation, result } => self.connected(provider, generation, result),
        }
    }

    /// Starts a connect for `provider` when it has a route, something wanted, no client, no connect
    /// in flight and no backoff pending. Connect blocks up to its timeout, so it runs on a one-shot.
    fn connect(&mut self, provider: &ProviderId) {
        let Some(peer) = self.peers.get_mut(provider) else { return };
        let Some(route) = peer.route else { return };
        if peer.client.is_some() || peer.connecting.is_some() || peer.deadline.is_some() || peer.wanted.is_empty() {
            return;
        }
        let mut options = CultMeshRudpSubscriptionOptions::new(route.target, self.options.runtime_id.clone());
        options.connect_timeout = self.options.connect_timeout;
        options.connection_id = route.connection_id;
        options.keepalive_interval = self.options.keepalive_interval;
        options.idle_timeout = self.options.idle_timeout;
        options.max_undrained = self.options.max_undrained;
        options.catalog_timeout = self.options.catalog_timeout;
        let pending = Arc::new(AtomicBool::new(false));
        peer.pending = pending.clone();
        let generation = peer.generation;
        let (tx, who) = (self.me.clone(), provider.clone());
        let (wake_tx, wake_who) = (tx.clone(), who.clone());
        // CultLib runs this on its pump thread, once per event; it carries no data and never blocks.
        // The flag coalesces: a wake is sent only when none is waiting, and the link clears the flag
        // before it drains, so an event that lands mid-drain sends a fresh one.
        #[cfg(test)]
        let (wakes, shared) = (self.shared.hooks.wakes.clone(), self.shared.clone());
        let wake = move || {
            #[cfg(test)]
            wakes.fetch_add(1, Ordering::SeqCst);
            if !pending.swap(true, Ordering::SeqCst) {
                let _ = wake_tx.send(LinkMsg::Wake { provider: wake_who.clone() });
            }
        };
        let spawned = std::thread::Builder::new().name("thing-mesh-connect".into()).spawn(move || {
            let result = CultMeshRudpSubscriptionClient::connect_with_wake(options, wake).map_err(|error| format!("{error:#}"));
            #[cfg(test)]
            if let Some(gate) = shared.hooks.connect_gate.lock().unwrap_or_else(|p| p.into_inner()).take() {
                let _ = gate.reached.send(());
                let _ = gate.release.recv();
            }
            let _ = tx.send(LinkMsg::Connected { provider: who, generation, result });
        });
        match spawned {
            Ok(handle) => {
                peer.connecting = Some(handle);
                self.shared.set_status(provider, LinkStatus::Connecting);
            }
            Err(error) => self.failed(provider, format!("could not start a connect: {error}")),
        }
    }

    fn connected(&mut self, provider: ProviderId, generation: u64, result: Result<CultMeshRudpSubscriptionClient, String>) {
        let Some(peer) = self.peers.get_mut(&provider) else { return };
        if let Some(handle) = peer.connecting.take() {
            let _ = handle.join();
        }
        if peer.generation != generation {
            // The route changed while this was connecting: the client is for a route no longer set, so
            // it is closed (dropped) and the current route connects.
            drop(result);
            return self.connect(&provider);
        }
        match result {
            Ok(client) if peer.wanted.is_empty() => {
                // Every interest let go while this was connecting.
                drop(client);
                self.shared.set_status(&provider, LinkStatus::NoRoute);
            }
            Ok(client) => {
                for schema in &peer.wanted {
                    let _ = client.subscribe(schema.as_str(), selection(schema));
                }
                peer.client = Some(client);
                // Arm, then look: a wake that reached the link before the client was installed found
                // nothing to drain and cleared the flag, so what it announced is read here.
                peer.pending.store(false, Ordering::SeqCst);
                self.drain(&provider);
            }
            Err(reason) => self.failed(&provider, reason),
        }
    }

    /// A connect failed: the status is Offline and the next attempt waits its backoff.
    fn failed(&mut self, provider: &ProviderId, reason: String) {
        let Some(peer) = self.peers.get_mut(provider) else { return };
        peer.attempt += 1;
        peer.deadline = Some(Instant::now() + backoff(&self.options, peer.attempt, unit_sample()));
        self.shared.set_status(provider, LinkStatus::Offline { reason, attempt: peer.attempt });
    }

    /// Takes everything the client has, in order, while the inbound weight is under the bound.
    fn drain(&mut self, provider: &ProviderId) {
        let Some(peer) = self.peers.get_mut(provider) else { return };
        let Some(client) = &peer.client else { return };
        loop {
            if self.shared.weight.load(Ordering::SeqCst) >= self.options.max_queued {
                peer.stopped = true;
                self.shared.stalled.store(true, Ordering::SeqCst);
                #[cfg(test)]
                if let Some(stalls) = &*self.shared.hooks.stalls.lock().unwrap_or_else(|p| p.into_inner()) {
                    let _ = stalls.send(());
                }
                return;
            }
            let events = client.try_drain();
            if events.is_empty() {
                peer.stopped = false;
                return;
            }
            let mut weight = 0;
            for event in &events {
                weight += match event {
                    CultMeshSubscriptionEvent::Snapshot { documents, .. } => {
                        peer.attempt = 0;
                        peer.deadline = None;
                        self.shared.set_status(provider, LinkStatus::Live);
                        documents.len().max(1)
                    }
                    CultMeshSubscriptionEvent::Commit { changes, .. } => changes.len().max(1),
                    CultMeshSubscriptionEvent::Faulted { reason } | CultMeshSubscriptionEvent::Disconnected { reason } => {
                        peer.attempt += 1;
                        peer.deadline = Some(Instant::now() + backoff(&self.options, peer.attempt, unit_sample()));
                        self.shared.set_status(provider, LinkStatus::Offline { reason: reason.clone(), attempt: peer.attempt });
                        1
                    }
                };
            }
            Self::hand_over(&self.shared, &self.inbound, provider, events, weight);
        }
    }

    /// Gives the Mesh `events` and tells the host.
    fn hand_over(shared: &Shared, inbound: &Sender<Inbound>, provider: &ProviderId, events: Vec<CultMeshSubscriptionEvent>, weight: usize) {
        shared.weight.fetch_add(weight, Ordering::SeqCst);
        let _ = inbound.send(Inbound { provider: provider.clone(), events, weight });
        shared.wake_host();
    }

    /// Runs every reconnect whose instant has come: `resubscribe_all` on a live client (CultLib
    /// reconnects inside it), or a fresh connect when no client was ever made.
    fn fire_deadlines(&mut self) {
        let now = Instant::now();
        let due: Vec<ProviderId> =
            self.peers.iter().filter(|(_, peer)| peer.deadline.is_some_and(|at| at <= now)).map(|(p, _)| p.clone()).collect();
        for provider in due {
            let Some(peer) = self.peers.get_mut(&provider) else { continue };
            peer.deadline = None;
            match &peer.client {
                Some(client) => {
                    if client.resubscribe_all().is_err() {
                        peer.client = None;
                        self.connect(&provider);
                    }
                }
                None => self.connect(&provider),
            }
        }
    }

    fn shutdown(mut self, rx: &Receiver<LinkMsg>, wait: bool) -> bool {
        let mut clients = Vec::new();
        for peer in self.peers.values_mut() {
            if let Some(handle) = peer.connecting.take() {
                let _ = handle.join();
            }
            clients.extend(peer.client.take());
        }
        for message in rx.try_iter() {
            if let LinkMsg::Connected { result: Ok(client), .. } = message {
                clients.push(client);
            }
        }
        if !wait {
            return false;
        }
        let acknowledged: Vec<bool> = clients.into_iter().map(|client| client.close()).collect();
        acknowledged.into_iter().all(|acknowledged| acknowledged)
    }
}

/// The wait after the `attempt`th failure in a row: `min(cap, base * 2^(attempt - 1))`, so the first
/// retry waits `base`, scaled by a factor within `1 +- jitter` that `sample` (in 0..=1) picks.
fn backoff(options: &MeshOptions, attempt: u32, sample: f64) -> Duration {
    let grown = options.reconnect_base.saturating_mul(2u32.saturating_pow(attempt.saturating_sub(1)));
    let capped = grown.min(options.reconnect_cap);
    if options.reconnect_jitter <= 0.0 {
        return capped;
    }
    capped.mul_f64((1.0 + options.reconnect_jitter * (2.0 * sample - 1.0)).max(0.0))
}

/// A number in 0..=1 from `RandomState`'s per-instance keys: no new dependency, no shared state.
fn unit_sample() -> f64 {
    std::collections::hash_map::RandomState::new().build_hasher().finish() as f64 / u64::MAX as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> MeshOptions {
        MeshOptions::new("t")
    }

    #[test]
    fn the_first_retry_waits_base_and_each_failure_doubles_it_to_the_cap() {
        let mut options = defaults();
        options.reconnect_jitter = 0.0;
        let ms = Duration::from_millis;
        let waits: Vec<Duration> = (1..=5).map(|attempt| backoff(&options, attempt, 0.5)).collect();
        assert_eq!(waits, [ms(250), ms(500), ms(1000), ms(2000), ms(4000)]);
        assert_eq!(backoff(&options, 40, 0.5), options.reconnect_cap);
    }

    #[test]
    fn the_default_jitter_scales_each_wait_within_a_fifth_either_way() {
        let options = defaults();
        assert_eq!(options.reconnect_jitter, 0.2);
        let base = options.reconnect_base;
        assert_eq!(backoff(&options, 1, 0.0), base.mul_f64(0.8));
        assert_eq!(backoff(&options, 1, 0.5), base);
        assert_eq!(backoff(&options, 1, 1.0), base.mul_f64(1.2));
        // The cap bounds the growth, then the jitter scales the capped wait: it may pass the cap by the fraction.
        assert_eq!(backoff(&options, 40, 1.0), options.reconnect_cap.mul_f64(1.2));
        assert_eq!(backoff(&options, 40, 0.0), options.reconnect_cap.mul_f64(0.8));
        // A jitter wider than 1 never makes a negative wait.
        let mut wide = defaults();
        wide.reconnect_jitter = 3.0;
        assert_eq!(backoff(&wide, 1, 0.0), Duration::ZERO);
    }

    #[test]
    fn the_random_sample_is_a_unit_fraction_that_varies() {
        let samples: Vec<f64> = (0..300).map(|_| unit_sample()).collect();
        assert!(samples.iter().all(|sample| (0.0..=1.0).contains(sample)), "{samples:?}");
        assert!(samples.iter().any(|sample| *sample != samples[0]), "every sample was the same");
        let mean = samples.iter().sum::<f64>() / samples.len() as f64;
        assert!((0.3..0.7).contains(&mean), "{mean}");
    }
}
