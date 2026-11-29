use std::net::SocketAddr;
use std::time::Duration;

/// Where a provider is reached. Pushed by whatever owns discovery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    pub target: SocketAddr,
    /// The RUDP connection id a peer that serves one fixed id is reached by; `None` picks a fresh one.
    pub connection_id: Option<u32>,
}

impl Route {
    pub fn new(target: SocketAddr) -> Self {
        Self { target, connection_id: None }
    }
}

/// The tunables of one [`Mesh`](crate::Mesh). The last four pass through to CultLib's subscription client.
#[derive(Clone, Debug)]
pub struct MeshOptions {
    /// The caller identity claimed on every session. A claim: nothing proves it yet.
    pub runtime_id: String,
    /// How long one connect waits for a peer to accept.
    pub connect_timeout: Duration,
    /// The wait before the first retry is `reconnect_base`; each failure in a row doubles it, up to `reconnect_cap`.
    pub reconnect_base: Duration,
    pub reconnect_cap: Duration,
    /// Each wait (after the cap) is scaled by a random factor within `1 +- reconnect_jitter`.
    pub reconnect_jitter: f64,
    /// The most documents and changes the link hands the Mesh unread, a batch past it at most.
    pub max_queued: usize,
    pub keepalive_interval: Duration,
    pub idle_timeout: Duration,
    /// CultLib's own bound on what its client holds undrained; past it the subscription faults.
    pub max_undrained: usize,
    pub catalog_timeout: Duration,
}

impl MeshOptions {
    pub fn new(runtime_id: impl Into<String>) -> Self {
        Self {
            runtime_id: runtime_id.into(),
            connect_timeout: Duration::from_secs(3),
            reconnect_base: Duration::from_millis(250),
            reconnect_cap: Duration::from_secs(30),
            reconnect_jitter: 0.2,
            max_queued: 100_000,
            keepalive_interval: Duration::from_secs(2),
            idle_timeout: Duration::from_secs(10),
            max_undrained: 1_000_000,
            catalog_timeout: Duration::from_secs(5),
        }
    }
}
