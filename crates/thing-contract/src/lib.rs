//! Thing 3 wire contract (`gamecult.thing3.*`), generated from `contracts/thing3/thing.cult.ron`.
//!
//! # `CommandResult` encapsulation
//!
//! `CommandResult` is constructible only through its four factories (`pending`, `completed`,
//! `denied`, `failed`) and CultCache deserialization:
//!
//! ```
//! use thing_contract::{CommandInvocation, CommandResult, RecordPayload, Seq, Version};
//!
//! let inv = CommandInvocation {
//!     invocation_id: "inv-1".into(),
//!     surface_key: "thing:surface:p.main".into(),
//!     surface_version: Version::try_new(1).unwrap(),
//!     command: "go".into(),
//!     payload: RecordPayload { schema: thing_contract::EMPTY_PAYLOAD_SCHEMA.into(), bytes: vec![] },
//!     captured: vec![],
//!     client: "cli".into(),
//!     issued_at: "2026-12-31T00:00:00Z".into(),
//!     delegation: None,
//!     source: "btn".into(),
//!     items: vec![],
//!     arg: None,
//! };
//! let result = CommandResult::failed(&inv, Seq::first(), "refused");
//! assert_eq!(result.invocation_id(), "inv-1");
//! assert_eq!(result.seq(), Seq::first());
//! let _ = result.outcome();
//! ```
//!
//! Struct literals do not compile (`E0451`):
//!
//! ```compile_fail,E0451
//! use thing_contract::{CommandResult, FailedOutcome, Outcome, Seq};
//! let _ = CommandResult {
//!     invocation_id: String::new(),
//!     seq: Seq::first(),
//!     outcome: Outcome::Failed(FailedOutcome { reason: String::new() }),
//! };
//! ```
//!
//! Field mutation does not compile (`E0616`):
//!
//! ```compile_fail,E0616
//! use thing_contract::{CommandInvocation, CommandResult, Seq};
//! fn tamper(inv: &CommandInvocation) {
//!     let mut result = CommandResult::failed(inv, Seq::first(), "refused");
//!     result.invocation_id = String::new();
//! }
//! ```
//!
//! ```compile_fail,E0616
//! use thing_contract::{CommandInvocation, CommandResult, Seq};
//! fn tamper(inv: &CommandInvocation) {
//!     let mut result = CommandResult::failed(inv, Seq::first(), "refused");
//!     result.seq = Seq::first().next();
//! }
//! ```
//!
//! ```compile_fail,E0616
//! use thing_contract::{CommandInvocation, CommandResult, FailedOutcome, Outcome, Seq};
//! fn tamper(inv: &CommandInvocation) {
//!     let mut result = CommandResult::failed(inv, Seq::first(), "refused");
//!     result.outcome = Outcome::Failed(FailedOutcome { reason: String::new() });
//! }
//! ```
//!
//! `Default` and untyped `From` conversions do not exist (`E0277`):
//!
//! ```compile_fail,E0277
//! use thing_contract::CommandResult;
//! fn need_default<T: Default>() {}
//! need_default::<CommandResult>();
//! ```
//!
//! ```compile_fail,E0277
//! use std::collections::BTreeMap;
//! use thing_contract::CommandResult;
//! let flat: BTreeMap<String, String> = BTreeMap::new();
//! let _ = CommandResult::from(flat);
//! ```
//!
//! ```compile_fail,E0277
//! use thing_contract::CommandResult;
//! let _ = CommandResult::from("completed");
//! ```

pub extern crate self as thing_contract;

use std::fmt;

use cultcache_rs::{CultCache, CultCacheRegistry};

pub mod authoring;
#[path = "gen/mod.rs"]
pub mod generated;
pub mod keys;
#[cfg(feature = "serve")]
pub mod serve;
pub mod wire;

pub use cultcache_rs::DatabaseEntry;
pub use generated::*;
pub use thing_contract_derive::{Fields, ThingFields};
pub use keys::{
    asset_catalog_key, composition_key, invocation_key, provider_of_surface_key, result_key,
    surface_key,
};
pub use wire::{
    WIDGET_MANIFEST_KEY, WIDGET_MANIFEST_SCHEMA, WIDGET_MANIFEST_VERSION, WIDGET_SPAN_MAX,
    WIDGET_SPAN_MIN, decode_drag_event, decode_widget_manifest, encode_drag_event,
    validate_widget_manifest,
};

pub const EMPTY_PAYLOAD_SCHEMA: &str = "gamecult.thing3.empty.v1";
pub const POINTER_EVENT_SCHEMA: &str = "gamecult.thing3.pointer_event.v1";
pub const WHEEL_EVENT_SCHEMA: &str = "gamecult.thing3.wheel_event.v1";
pub const DRAG_EVENT_SCHEMA: &str = "gamecult.thing3.drag_event.v1";

/// A value was outside its Thing 3 domain. Names the domain and rule, never the value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThingDomainError {
    pub domain: &'static str,
    pub rule: &'static str,
    pub message: String,
}

impl ThingDomainError {
    pub fn new(domain: &'static str, rule: &'static str, message: impl Into<String>) -> Self {
        Self { domain, rule, message: message.into() }
    }

    pub fn domain(&self) -> &'static str {
        self.domain
    }

    pub fn rule(&self) -> &'static str {
        self.rule
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for ThingDomainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({}): {}", self.domain, self.rule, self.message)
    }
}

impl std::error::Error for ThingDomainError {}

impl Seq {
    pub fn first() -> Self {
        Self::try_new(1).expect("1 >= 1")
    }

    pub fn next(self) -> Self {
        Self::try_new(self.get().saturating_add(1)).expect("next >= 1")
    }
}

impl KeyModifiers {
    pub const NONE: Self = Self { shift: false, ctrl: false, alt: false, meta: false };
}

impl PointerEventPayload {
    pub const SCHEMA_NAME: &'static str = POINTER_EVENT_SCHEMA;
}

impl WheelEventPayload {
    pub const SCHEMA_NAME: &'static str = WHEEL_EVENT_SCHEMA;
}

impl DragEventPayload {
    pub const SCHEMA_NAME: &'static str = DRAG_EVENT_SCHEMA;
}

impl SurfaceDocument {
    pub fn record_key(&self) -> String {
        surface_key(&self.provider_id, &self.label)
    }
}

impl CompositionDocument {
    pub fn record_key(&self) -> String {
        composition_key(&self.publisher, &self.name, self.version)
    }
}

impl CommandInvocation {
    pub fn record_key(&self) -> String {
        invocation_key(&self.invocation_id)
    }
}

impl AssetCatalog {
    pub fn record_key(&self) -> String {
        asset_catalog_key(&self.provider_id, &self.catalog_id)
    }
}

impl CompositionRef {
    pub fn record_key(&self) -> String {
        composition_key(&self.publisher, &self.name, self.version)
    }
}

/// Whether `text` is an RFC 3339 UTC-or-offset date-time of the canonical Thing timestamp shape.
pub fn is_timestamp_text(text: &str) -> bool {
    cultcache_rs::is_stored_at_stamp(text)
}

/// Registers the five contract document kinds with a `CultCache`.
/// (`WidgetManifest` rides `0x01`/`0x03` as provider state and is intentionally excluded.)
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
