//! Wire helpers hiding CultCache registration, envelope preparation, and depth-checked decode
//! behind typed entry functions.

pub mod ws;

use std::io::Cursor;

use anyhow::{Result, bail};
use cultcache_rs::{CultCache, DatabaseEntry, SchemaCatalogMember, check_payload_depth, decode_payload};
use serde::Deserialize;

use crate::{
    AssetCatalog, CommandInvocation, CommandResult, CompositionDocument, PointerEventPayload, RecordPayload,
    SchemaId, SurfaceDocument, WheelEventPayload,
};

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

fn decode_raw_payload<T: for<'de> Deserialize<'de>>(bytes: &[u8], kind: &str) -> Result<T> {
    if bytes.is_empty() {
        bail!("{kind} payload bytes are empty");
    }
    check_payload_depth(bytes)?;
    let mut cursor = Cursor::new(bytes);
    let mut de = rmp_serde::Deserializer::new(&mut cursor);
    let decoded = T::deserialize(&mut de)?;
    let consumed = cursor.position() as usize;
    if consumed != bytes.len() {
        bail!("{kind} payload has {} trailing bytes", bytes.len() - consumed);
    }
    Ok(decoded)
}

/// Encode a [`PointerEventPayload`] as a depth-checked raw [`RecordPayload`].
pub fn encode_pointer_event(payload: &PointerEventPayload) -> Result<RecordPayload> {
    payload.validate()?;
    let bytes = rmp_serde::to_vec(payload)?;
    check_payload_depth(&bytes)?;
    Ok(RecordPayload { schema: SchemaId::new(PointerEventPayload::SCHEMA_NAME), bytes })
}

/// Decode a depth-checked raw [`RecordPayload`] into a [`PointerEventPayload`].
pub fn decode_pointer_event(payload: &RecordPayload) -> Result<PointerEventPayload> {
    if payload.schema.as_str() != PointerEventPayload::SCHEMA_NAME {
        bail!(
            "pointer event payload schema mismatch: got {:?}, expected {:?}",
            payload.schema.as_str(),
            PointerEventPayload::SCHEMA_NAME,
        );
    }
    let decoded: PointerEventPayload = decode_raw_payload(&payload.bytes, "pointer event")?;
    decoded.validate()?;
    Ok(decoded)
}

/// Encode a [`WheelEventPayload`] as a depth-checked raw [`RecordPayload`].
pub fn encode_wheel_event(payload: &WheelEventPayload) -> Result<RecordPayload> {
    payload.validate()?;
    let bytes = rmp_serde::to_vec(payload)?;
    check_payload_depth(&bytes)?;
    Ok(RecordPayload { schema: SchemaId::new(WheelEventPayload::SCHEMA_NAME), bytes })
}

/// Decode a depth-checked raw [`RecordPayload`] into a [`WheelEventPayload`].
pub fn decode_wheel_event(payload: &RecordPayload) -> Result<WheelEventPayload> {
    if payload.schema.as_str() != WheelEventPayload::SCHEMA_NAME {
        bail!(
            "wheel event payload schema mismatch: got {:?}, expected {:?}",
            payload.schema.as_str(),
            WheelEventPayload::SCHEMA_NAME,
        );
    }
    let decoded: WheelEventPayload = decode_raw_payload(&payload.bytes, "wheel event")?;
    decoded.validate()?;
    Ok(decoded)
}
