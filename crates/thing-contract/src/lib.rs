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

extern crate self as thing_contract;

mod asset;
pub mod authoring;
mod command;
mod domain;
mod interaction;
mod keys;
mod node;
mod result;
mod source;
mod style;
pub mod widget;
pub mod wire;

pub use asset::*;
pub use command::*;
pub use domain::{Count, DomainError, FontTag, Segment, Seq, Version};
pub use interaction::*;
pub use keys::{CommandId, NodeId, ProviderId, RecordKey, SchemaId, asset_catalog_key, provider_of_surface_key};
pub use node::*;
pub use result::*;
pub use source::*;
pub use style::*;
pub use widget::*;
/// Derive typed [`authoring::FieldRef`] witnesses and [`authoring::ThingInspect`] metadata.
///
/// Rejects degenerate `lo >= hi` ranges at compile time:
///
/// ```compile_fail
/// use thing_contract::{DatabaseEntry, ThingFields};
///
/// #[derive(Clone, Debug, PartialEq, DatabaseEntry, ThingFields)]
/// #[cultcache(type = "example.bad_range.v1", schema = "example.bad_range.v1")]
/// struct BadRange {
///     #[cultcache(key = 0)]
///     #[thing(range = 5.0..=5.0)]
///     val: f64,
/// }
/// ```
///
/// Rejects fractional steps on integer fields at compile time:
///
/// ```compile_fail
/// use thing_contract::{DatabaseEntry, ThingFields};
///
/// #[derive(Clone, Debug, PartialEq, DatabaseEntry, ThingFields)]
/// #[cultcache(type = "example.bad_step.v1", schema = "example.bad_step.v1")]
/// struct BadStep {
///     #[cultcache(key = 0)]
///     #[thing(step = 0.5)]
///     count: i64,
/// }
/// ```
///
/// Rejects tuple structs and unions:
///
/// ```compile_fail
/// use thing_contract::ThingFields;
///
/// #[derive(ThingFields)]
/// struct BadTuple(String);
/// ```
///
/// ```compile_fail
/// use thing_contract::ThingFields;
///
/// #[derive(ThingFields)]
/// union BadUnion { a: i32 }
/// ```
pub use thing_contract_derive::ThingFields;

/// Derive closed wire-string choice enums implementing [`authoring::ThingChoice`].
///
/// Rejects unsupported enum-level `#[thing(...)]` attributes, non-unit variants, and empty enums:
///
/// ```compile_fail
/// use thing_contract::ThingChoice;
///
/// #[derive(Clone, Copy, Debug, PartialEq, Eq, ThingChoice)]
/// #[thing(no_inspect)]
/// enum BadAttr { A }
/// ```
///
/// ```compile_fail
/// use thing_contract::ThingChoice;
///
/// #[derive(Clone, Copy, Debug, PartialEq, Eq, ThingChoice)]
/// enum BadVariant { A(i32) }
/// ```
///
/// ```compile_fail
/// use thing_contract::ThingChoice;
///
/// #[derive(Clone, Copy, Debug, PartialEq, Eq, ThingChoice)]
/// enum EmptyChoice {}
/// ```
pub use thing_contract_derive::ThingChoice;

pub use cultcache_rs::DatabaseEntry;

/// Whether `text` is an RFC 3339 UTC-or-offset date-time of the one shape a Thing timestamp is
/// written in (`YYYY-MM-DDThh:mm:ss`, an optional fraction, then `Z` or an offset). A timestamp a
/// provider publishes as text is shown as written only when this accepts it.
pub fn is_timestamp_text(text: &str) -> bool {
    cultcache_rs::is_stored_at_stamp(text)
}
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
