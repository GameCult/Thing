//! `Mesh`: a `StatePort` whose records arrive over CultMesh subscriptions. Native only (UDP); a wasm
//! host gets its own port. Nothing here is core's: `thing-core` knows no socket, route or backoff.
//!
//! Authority:
//! - The core thread owns the [`Mesh`] and its `RecordStore`, the one record cache. Records change
//!   only inside `drain()`, so what `read` returns is what the drained changes sum to.
//! - One link thread owns every CultLib client, their reconnects and backoff. It blocks on a
//!   channel (CultLib's wake, commands, finished connects, the earliest reconnect instant) and
//!   never polls. The core thread never waits on it.
//! - The wire set is derived from the store's interests at each drain: one subscription per
//!   (provider, schema), however many interests share it.
//! - Where a provider is comes from outside: [`Mesh::set_route`] is the whole discovery interface.
//! - Transport loss never deletes a record. A record leaves by the provider's removal, or by a
//!   later snapshot that lacks it.
//! - A provider's state is decoded by its schema's served member names; a schema with no rows is
//!   refused, never read by position.

mod link;
mod mesh;
mod options;
mod wire;

pub use link::LinkStatus;
pub use mesh::Mesh;
pub use options::{MeshOptions, Route};

// The tests that watch the link thread need seams no consumer should name, so they live in the crate.
#[cfg(test)]
extern crate self as thing_mesh;
#[cfg(test)]
#[path = "../tests/support/mod.rs"]
mod support;
#[cfg(test)]
mod tests;
