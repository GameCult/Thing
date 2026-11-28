//! The `gamecult.thing.*` wire types and their bytes. This crate owns the contract: the
//! golden payloads it blesses are what every other language package and core are held to.
//!
//! Every kind is a CultCache `DatabaseEntry`; every closed set is a `CultUnion` written
//! `[armKey, [slots...]]`, the shape the C# reference reads and writes.
//!
//! Decoding is a door as well as the constructors: every kind keeps its public serde
//! `Deserialize` (CultCache's `DatabaseEntry` requires it). The domains therefore live in the
//! field types (`Seq`, `Version`, `Count`, `Segment`), whose `Deserialize` calls the same
//! `new` the constructors call, so no door skips a check.
//!
//! Stack hazard: `Node` nests without a bound of its own, and serde's `Deserialize` recurses
//! once per level, so a hostile payload nested deep enough overflows the stack of a caller that
//! decodes it directly. CultCache refuses such a payload on read and on write
//! (`cultcache_rs::check_payload_depth`, 256 containers); a caller that decodes bytes outside a
//! CultCache must run that check first.

mod asset;
mod command;
mod domain;
mod keys;
mod node;
mod result;
mod source;
mod style;

pub use asset::*;
pub use command::*;
pub use domain::{Count, DomainError, Segment, Seq, Version};
pub use keys::{CommandId, NodeId, ProviderId, RecordKey, SchemaId};
pub use node::*;
pub use result::*;
pub use source::*;
pub use style::*;

pub use cultcache_rs::DatabaseEntry;
use cultcache_rs::{CultCache, CultCacheRegistry};

/// Registers the five kinds with a cache.
pub struct ThingContract;

impl CultCacheRegistry for ThingContract {
    fn register_entries(&self, cache: &mut CultCache) -> anyhow::Result<()> {
        cache.register_entry_type::<SurfaceDocument>()?;
        cache.register_entry_type::<CompositionDocument>()?;
        cache.register_entry_type::<CommandInvocation>()?;
        cache.register_entry_type::<CommandResult>()?;
        cache.register_entry_type::<AssetCatalog>()?;
        Ok(())
    }
}
