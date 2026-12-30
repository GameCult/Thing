//! Wire helpers hiding CultCache registration, envelope preparation, and depth-checked decode
//! behind typed entry functions.

pub mod ws;

use anyhow::{Result, bail};
use cultcache_rs::{CultCache, DatabaseEntry, SchemaCatalogMember, decode_payload};

use crate::{AssetCatalog, CommandInvocation, CommandResult, CompositionDocument, SurfaceDocument};

pub use crate::widget::{
    WIDGET_MANIFEST_KEY, WIDGET_MANIFEST_SCHEMA, WIDGET_MANIFEST_VERSION, WIDGET_SPAN_MAX, WIDGET_SPAN_MIN,
    WidgetDescriptor, WidgetManifest, WidgetSpan, decode_widget_manifest, validate_widget_manifest,
};

fn encode_entry<T: DatabaseEntry>(key: impl Into<String>, value: &T) -> Result<(String, Vec<u8>)> {
    let mut cache = CultCache::new();
    cache.register_entry_type::<T>()?;
    let (envelope, _) = cache.prepare_entry(key, value)?;
    Ok((envelope.key, envelope.payload))
}

/// Encode a provider state record (`T: DatabaseEntry`) into `(record_key, payload_bytes)`.
///
/// Enforces Thing's registration invariant `T::TYPE == T::SCHEMA_NAME` so the `SchemaId` named
/// by `Bind` matches the catalog row schema in `thing-state`.
pub fn encode_state<T: DatabaseEntry>(key: impl Into<String>, value: &T) -> Result<(String, Vec<u8>)> {
    if T::TYPE != T::SCHEMA_NAME {
        bail!(
            "provider state type {} must have TYPE == SCHEMA_NAME (TYPE = {:?}, SCHEMA_NAME = {:?})",
            std::any::type_name::<T>(),
            T::TYPE,
            T::SCHEMA_NAME,
        );
    }
    encode_entry(key, value)
}

/// Return the CultCache catalog member rows declared for `T`.
pub fn schema_members<T: DatabaseEntry>() -> Vec<SchemaCatalogMember> {
    T::schema_members()
}

/// Encode a [`SurfaceDocument`] under its canonical `record_key()`.
pub fn encode_surface(doc: &SurfaceDocument) -> Result<(String, Vec<u8>)> {
    encode_entry(doc.record_key(), doc)
}

/// Encode a [`CompositionDocument`] under its canonical `record_key()`.
pub fn encode_composition(doc: &CompositionDocument) -> Result<(String, Vec<u8>)> {
    encode_entry(doc.record_key(), doc)
}

/// Encode an [`AssetCatalog`] under its canonical `record_key()`.
pub fn encode_asset_catalog(doc: &AssetCatalog) -> Result<(String, Vec<u8>)> {
    encode_entry(doc.record_key(), doc)
}

/// Encode a [`CommandInvocation`] under its canonical `record_key()`.
pub fn encode_invocation(invocation: &CommandInvocation) -> Result<(String, Vec<u8>)> {
    encode_entry(invocation.record_key(), invocation)
}

/// Decode a [`CommandInvocation`] payload using CultCache's depth-checked decoder.
pub fn decode_invocation(payload: &[u8]) -> Result<CommandInvocation> {
    decode_payload(payload)
}

/// Encode a [`CommandResult`] under its canonical `record_key()`.
pub fn encode_result(result: &CommandResult) -> Result<(String, Vec<u8>)> {
    encode_entry(result.record_key(), result)
}

/// Decode a [`CommandResult`] payload using CultCache's depth-checked decoder.
pub fn decode_result(payload: &[u8]) -> Result<CommandResult> {
    decode_payload(payload)
}
