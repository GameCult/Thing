//! The link thread: one per Mesh, owner of every CultLib client, blocked on one channel. It never
//! polls. It sleeps until a command, a CultLib wake, a finished connect, or the computed instant
//! of the earliest reconnect, and with nothing pending it sleeps indefinitely.

use crate::options::{MeshOptions, Route};
use crate::wire::selection;
use cultmesh_rs::{CultMeshRudpSubscriptionClient, CultMeshRudpSubscriptionOptions, CultMeshSubscriptionEvent};
use std::collections::{BTreeSet, HashMap};
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use thing_contract::{ProviderId, SchemaId};

/// How one provider's link stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkStatus {
    /// Nothing is connecting for the provider: it has no route, or no interest wants it.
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
    /// A client has events waiting; `generation` names the route it was connected for.
    Wake { provider: ProviderId, generation: u64 },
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
    #[cfg(feature = "test-hooks")]
    pub hooks: Hooks,
}

/// What the tests observe of the link thread. Off in every consumer build.
#[cfg(feature = "test-hooks")]
#[derive(Default)]
pub(crate) struct Hooks {
    /// Each time the thread leaves its wait.
    pub passes: std::sync::atomic::AtomicU64,
    /// True while the thread is blocked in its wait.
    pub idle: AtomicBool,
    /// Told each time the link refused to drain a client at the inbound bound.
    pub stalls: Mutex<Option<Sender<()>>>,
}

impl Shared {
    pub fn new() -> Self {
        Self {
            status: Mutex::new(HashMap::new()),
            weight: AtomicUsize::new(0),
            stalled: AtomicBool::new(false),
            notify: Mutex::new(None),
            #[cfg(feature = "test-hooks")]
            hooks: Hooks::default(),
        }
    }

    pub fn status_of(&self, provider: &ProviderId) -> LinkStatus {
        self.status.lock().unwrap_or_else(|p| p.into_inner()).get(provider).cloned().unwrap_or(LinkStatus::NoRoute)
    }

    fn wake_host(&self) {
        let callback = self.notify.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some(callback) = callback {
            callback();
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
            #[cfg(feature = "test-hooks")]
            self.shared.hooks.idle.store(true, Ordering::SeqCst);
            let message = match self.next_deadline() {
                Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(message) => Some(message),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => unreachable!("the link holds a sender to its own channel"),
                },
                None => Some(rx.recv().expect("the link holds a sender to its own channel")),
            };
            #[cfg(feature = "test-hooks")]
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
                }
            }
            LinkMsg::Cmd(Cmd::SetRoute(provider, route)) => {
                let peer = self.peers.entry(provider.clone()).or_insert_with(Peer::new);
                peer.route = route;
                peer.generation += 1;
                peer.client = None;
                peer.stopped = false;
                peer.attempt = 0;
                peer.deadline = None;
                self.shared.set_status(&provider, LinkStatus::NoRoute);
                self.connect(&provider);
            }
            LinkMsg::Cmd(Cmd::Shutdown { .. }) => unreachable!("handled by the loop"),
            LinkMsg::Wake { provider, generation } => {
                if let Some(peer) = self.peers.get(&provider).filter(|peer| peer.generation == generation) {
                    peer.pending.store(false, Ordering::SeqCst);
                    self.drain(&provider);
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
        let wake = move || {
            if !pending.swap(true, Ordering::SeqCst) {
                let _ = wake_tx.send(LinkMsg::Wake { provider: wake_who.clone(), generation });
            }
        };
        let spawned = std::thread::Builder::new().name("thing-mesh-connect".into()).spawn(move || {
            let result = CultMeshRudpSubscriptionClient::connect_with_wake(options, wake).map_err(|error| format!("{error:#}"));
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
            // The route changed while this was connecting: drop it and connect to the current one.
            drop(result);
            return self.connect(&provider);
        }
        match result {
            Ok(client) => {
                for schema in &peer.wanted {
                    let _ = client.subscribe(schema.as_str(), selection(schema));
                }
                peer.client = Some(client);
            }
            Err(reason) => self.failed(&provider, reason),
        }
    }

    /// A connect failed: the status is Offline and the next attempt waits its backoff.
    fn failed(&mut self, provider: &ProviderId, reason: String) {
        let Some(peer) = self.peers.get_mut(provider) else { return };
        peer.attempt += 1;
        peer.deadline = Some(Instant::now() + backoff(&self.options, peer.attempt));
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
                #[cfg(feature = "test-hooks")]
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
                        peer.deadline = Some(Instant::now() + backoff(&self.options, peer.attempt));
                        self.shared.set_status(provider, LinkStatus::Offline { reason: reason.clone(), attempt: peer.attempt });
                        1
                    }
                };
            }
            self.shared.weight.fetch_add(weight, Ordering::SeqCst);
            let _ = self.inbound.send(Inbound { provider: provider.clone(), events, weight });
            self.shared.wake_host();
        }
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

/// `min(cap, base * 2^attempt)`, scaled by a random factor within `1 +- jitter`.
fn backoff(options: &MeshOptions, attempt: u32) -> Duration {
    let grown = options.reconnect_base.saturating_mul(2u32.saturating_pow(attempt));
    let capped = grown.min(options.reconnect_cap);
    if options.reconnect_jitter <= 0.0 {
        return capped;
    }
    let sample = std::collections::hash_map::RandomState::new().build_hasher().finish() as f64 / u64::MAX as f64;
    capped.mul_f64((1.0 + options.reconnect_jitter * (2.0 * sample - 1.0)).max(0.0))
}
