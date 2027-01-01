//! Wire helpers hiding CultCache registration, envelope preparation, depth-checked decode,
//! and `WidgetManifest` ownership helpers behind typed entry functions.

pub mod ws;

use std::collections::HashSet;
use std::fmt;
use std::io::Cursor;

use anyhow::{Result, bail};
use cultcache_rs::{CultCache, DatabaseEntry, SchemaCatalogMember, check_payload_depth, decode_payload};
use serde::de::{self, DeserializeSeed, SeqAccess, Visitor};
use serde::Deserialize;

use crate::authoring::ProviderSurface;
use crate::keys::provider_of_surface_key;
use crate::{
    AssetCatalog, CommandInvocation, CommandResult, CompositionDocument, Count, DragEventPayload,
    PointerEventPayload, RecordPayload, SpanDim, SurfaceDocument, WheelEventPayload,
    WidgetDescriptor, WidgetManifest, WidgetSpan,
};

pub type CatalogMember = SchemaCatalogMember;

pub trait IntoSurfaceKey {
    fn into_surface_key(self) -> String;
}

impl IntoSurfaceKey for &str {
    fn into_surface_key(self) -> String { self.to_owned() }
}

impl IntoSurfaceKey for String {
    fn into_surface_key(self) -> String { self }
}

impl IntoSurfaceKey for &String {
    fn into_surface_key(self) -> String { self.clone() }
}

impl IntoSurfaceKey for &SurfaceDocument {
    fn into_surface_key(self) -> String { self.record_key() }
}

impl IntoSurfaceKey for &ProviderSurface {
    fn into_surface_key(self) -> String { self.surface_key() }
}

pub trait AsSurfaceCard {
    fn card_id(&self) -> &str;
    fn card_title(&self) -> &str;
    fn card_surface_key(&self) -> String;
}

impl AsSurfaceCard for &SurfaceDocument {
    fn card_id(&self) -> &str { self.label.as_str() }
    fn card_title(&self) -> &str { &self.title }
    fn card_surface_key(&self) -> String { self.record_key() }
}

impl AsSurfaceCard for &ProviderSurface {
    fn card_id(&self) -> &str { self.label().as_str() }
    fn card_title(&self) -> &str { self.title() }
    fn card_surface_key(&self) -> String { self.surface_key() }
}

pub const WIDGET_MANIFEST_SCHEMA: &str = WidgetManifest::SCHEMA_NAME;
pub const WIDGET_MANIFEST_KEY: &str = "thing:widgets";
pub const WIDGET_MANIFEST_VERSION: i32 = 1;
pub const WIDGET_SPAN_MIN: i32 = 1;
pub const WIDGET_SPAN_MAX: i32 = 6;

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

/// Normalize collection-valued CultCache catalog members so `Vec<T>` / `Option<Vec<T>>` /
/// `ImmutableArray<T>` fields consistently report `is_many: true` on the wire while `System.Byte[]`
/// and scalars keep `is_many: false`.
pub fn normalize_catalog_members(members: Vec<SchemaCatalogMember>) -> Vec<SchemaCatalogMember> {
    members
        .into_iter()
        .map(|mut m| {
            if !m.is_many
                && (m.type_name.starts_with("System.Collections.Generic.List<")
                    || m.type_name.starts_with("System.Collections.Immutable.ImmutableArray<"))
            {
                m.is_many = true;
            }
            m
        })
        .collect()
}

/// Return the CultCache catalog member rows declared for `T`.
pub fn schema_members<T: DatabaseEntry>() -> Vec<SchemaCatalogMember> {
    normalize_catalog_members(T::schema_members())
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
    let bytes = rmp_serde::to_vec(payload)?;
    check_payload_depth(&bytes)?;
    Ok(RecordPayload { schema: crate::POINTER_EVENT_SCHEMA.to_string(), bytes })
}

/// Decode a depth-checked raw [`RecordPayload`] into a [`PointerEventPayload`].
pub fn decode_pointer_event(payload: &RecordPayload) -> Result<PointerEventPayload> {
    if payload.schema != crate::POINTER_EVENT_SCHEMA {
        bail!(
            "pointer event payload schema mismatch: got {:?}, expected {:?}",
            payload.schema,
            crate::POINTER_EVENT_SCHEMA,
        );
    }
    decode_raw_payload(&payload.bytes, "pointer event")
}

/// Encode a [`DragEventPayload`] as a depth-checked raw [`RecordPayload`].
pub fn encode_drag_event(payload: &DragEventPayload) -> Result<RecordPayload> {
    let bytes = rmp_serde::to_vec(payload)?;
    check_payload_depth(&bytes)?;
    Ok(RecordPayload { schema: crate::DRAG_EVENT_SCHEMA.to_string(), bytes })
}

/// Decode a depth-checked raw [`RecordPayload`] into a [`DragEventPayload`].
pub fn decode_drag_event(payload: &RecordPayload) -> Result<DragEventPayload> {
    if payload.schema != crate::DRAG_EVENT_SCHEMA {
        bail!(
            "drag event payload schema mismatch: got {:?}, expected {:?}",
            payload.schema,
            crate::DRAG_EVENT_SCHEMA,
        );
    }
    decode_raw_payload(&payload.bytes, "drag event")
}

/// Encode a [`WheelEventPayload`] as a depth-checked raw [`RecordPayload`].
pub fn encode_wheel_event(payload: &WheelEventPayload) -> Result<RecordPayload> {
    let bytes = rmp_serde::to_vec(payload)?;
    check_payload_depth(&bytes)?;
    Ok(RecordPayload { schema: crate::WHEEL_EVENT_SCHEMA.to_string(), bytes })
}

/// Decode a depth-checked raw [`RecordPayload`] into a [`WheelEventPayload`].
pub fn decode_wheel_event(payload: &RecordPayload) -> Result<WheelEventPayload> {
    if payload.schema != crate::WHEEL_EVENT_SCHEMA {
        bail!(
            "wheel event payload schema mismatch: got {:?}, expected {:?}",
            payload.schema,
            crate::WHEEL_EVENT_SCHEMA,
        );
    }
    decode_raw_payload(&payload.bytes, "wheel event")
}

impl WidgetSpan {
    pub fn new(cols: i32, rows: i32) -> Result<Self, String> {
        let cols = SpanDim::try_new(cols).map_err(|e| e.to_string())?;
        let rows = SpanDim::try_new(rows).map_err(|e| e.to_string())?;
        Ok(Self { cols, rows })
    }

    pub fn s1x1() -> Self { Self::new(1, 1).expect("1x1 valid") }
    pub fn s2x1() -> Self { Self::new(2, 1).expect("2x1 valid") }
    pub fn s1x2() -> Self { Self::new(1, 2).expect("1x2 valid") }
    pub fn s2x2() -> Self { Self::new(2, 2).expect("2x2 valid") }
    pub fn s3x1() -> Self { Self::new(3, 1).expect("3x1 valid") }
    pub fn s3x2() -> Self { Self::new(3, 2).expect("3x2 valid") }
}

fn check_surface_owner(surface_key: &str, provider_id: &str, context: &str) -> Result<(), String> {
    if provider_id.trim().is_empty() {
        return Err("widget manifest provider_id must be non-empty and non-whitespace".to_string());
    }
    if surface_key.trim().is_empty() {
        return Err(format!("{context} surface_key must be non-empty and non-whitespace"));
    }
    if provider_of_surface_key(surface_key) != Some(provider_id) {
        return Err(format!(
            "{context} surface_key {surface_key:?} is not owned by provider {provider_id:?}"
        ));
    }
    Ok(())
}

impl WidgetManifest {
    pub fn new(provider_id: impl Into<String>, display_name: impl Into<String>) -> Self {
        Self {
            manifest_version: Count::try_new(WIDGET_MANIFEST_VERSION).expect("1 >= 0"),
            provider_id: provider_id.into(),
            display_name: display_name.into(),
            widgets: Vec::new(),
            allowed_modal_keys: Vec::new(),
        }
    }

    pub fn record_key(&self) -> &'static str {
        WIDGET_MANIFEST_KEY
    }

    pub fn add_widget(
        mut self,
        id: impl Into<String>,
        title: impl Into<String>,
        surface_key: impl Into<String>,
        span: WidgetSpan,
        order: impl Into<Option<i32>>,
    ) -> Result<Self, String> {
        let id = id.into();
        let title = title.into();
        let surface_key = surface_key.into();
        if id.trim().is_empty() {
            return Err("widget id must be non-empty and non-whitespace".to_string());
        }
        if title.trim().is_empty() {
            return Err("widget title must be non-empty and non-whitespace".to_string());
        }
        check_surface_owner(&surface_key, &self.provider_id, "widget")?;
        let resolved_order = match order.into() {
            Some(explicit) => explicit,
            None => i32::try_from(self.widgets.len())
                .map_err(|_| "widget count exceeds i32::MAX".to_string())?,
        };
        self.widgets.push(WidgetDescriptor {
            id,
            title,
            surface_key,
            span,
            order: resolved_order,
        });
        Ok(self)
    }

    pub fn add_card(self, surface: impl AsSurfaceCard, span: WidgetSpan) -> Result<Self, String> {
        self.add_widget(surface.card_id(), surface.card_title(), surface.card_surface_key(), span, None)
    }

    pub fn allow_modal(mut self, target: impl IntoSurfaceKey) -> Result<Self, String> {
        let surface_key = target.into_surface_key();
        check_surface_owner(&surface_key, &self.provider_id, "allowed modal")?;
        self.allowed_modal_keys.push(surface_key);
        Ok(self)
    }

    /// Encode this manifest as canonical array-encoded MessagePack bytes.
    pub fn encode_payload(&self) -> Result<Vec<u8>, String> {
        encode_state(WIDGET_MANIFEST_KEY, self)
            .map(|(_, bytes)| bytes)
            .map_err(|e| e.to_string())
    }

    /// Emit `[0x01 SchemaCatalog, 0x03 AdmitState]` binary WS frames for this manifest.
    pub fn encode_frames(&self) -> Result<Vec<Vec<u8>>, String> {
        let catalog_frame = ws::Frame::SchemaCatalog {
            schema_name: WIDGET_MANIFEST_SCHEMA.to_string(),
            members: schema_members::<Self>(),
        };
        let catalog_bytes = ws::encode(&catalog_frame).map_err(|e| e.to_string())?;

        let payload = self.encode_payload()?;
        let state_frame = ws::Frame::AdmitState {
            provider_id: self.provider_id.clone(),
            schema_name: WIDGET_MANIFEST_SCHEMA.to_string(),
            record_key: WIDGET_MANIFEST_KEY.to_string(),
            payload,
        };
        let state_bytes = ws::encode(&state_frame).map_err(|e| e.to_string())?;

        Ok(vec![catalog_bytes, state_bytes])
    }
}

struct StrictSpanSeed;

impl<'de> DeserializeSeed<'de> for StrictSpanSeed {
    type Value = WidgetSpan;

    fn deserialize<D>(self, deserializer: D) -> std::result::Result<Self::Value, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct StrictSpanVisitor;

        impl<'de> Visitor<'de> for StrictSpanVisitor {
            type Value = WidgetSpan;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a 2-element [cols, rows] WidgetSpan array")
            }

            fn visit_seq<A>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let cols: SpanDim = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(0, &self))?;
                let rows: SpanDim = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(1, &self))?;
                if seq.next_element::<de::IgnoredAny>()?.is_some() {
                    return Err(de::Error::invalid_length(3, &self));
                }
                Ok(WidgetSpan { cols, rows })
            }
        }

        deserializer.deserialize_seq(StrictSpanVisitor)
    }
}

struct StrictDescriptorSeed;

impl<'de> DeserializeSeed<'de> for StrictDescriptorSeed {
    type Value = WidgetDescriptor;

    fn deserialize<D>(self, deserializer: D) -> std::result::Result<Self::Value, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct StrictDescriptorVisitor;

        impl<'de> Visitor<'de> for StrictDescriptorVisitor {
            type Value = WidgetDescriptor;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a 5-element WidgetDescriptor array")
            }

            fn visit_seq<A>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let id: String = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(0, &self))?;
                let title: String = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(1, &self))?;
                let surface_key: String = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(2, &self))?;
                let span: WidgetSpan = seq
                    .next_element_seed(StrictSpanSeed)?
                    .ok_or_else(|| de::Error::invalid_length(3, &self))?;
                let order: i32 = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(4, &self))?;
                if seq.next_element::<de::IgnoredAny>()?.is_some() {
                    return Err(de::Error::invalid_length(6, &self));
                }
                Ok(WidgetDescriptor { id, title, surface_key, span, order })
            }
        }

        deserializer.deserialize_seq(StrictDescriptorVisitor)
    }
}

struct StrictDescriptorVecSeed;

impl<'de> DeserializeSeed<'de> for StrictDescriptorVecSeed {
    type Value = Vec<WidgetDescriptor>;

    fn deserialize<D>(self, deserializer: D) -> std::result::Result<Self::Value, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct StrictDescriptorVecVisitor;

        impl<'de> Visitor<'de> for StrictDescriptorVecVisitor {
            type Value = Vec<WidgetDescriptor>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array of WidgetDescriptor")
            }

            fn visit_seq<A>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut widgets = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(256));
                while let Some(descriptor) = seq.next_element_seed(StrictDescriptorSeed)? {
                    widgets.push(descriptor);
                }
                Ok(widgets)
            }
        }

        deserializer.deserialize_seq(StrictDescriptorVecVisitor)
    }
}

struct StrictManifestSeed;

impl<'de> DeserializeSeed<'de> for StrictManifestSeed {
    type Value = WidgetManifest;

    fn deserialize<D>(self, deserializer: D) -> std::result::Result<Self::Value, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct StrictManifestVisitor;

        impl<'de> Visitor<'de> for StrictManifestVisitor {
            type Value = WidgetManifest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a 5-element WidgetManifest array")
            }

            fn visit_seq<A>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let manifest_version: Count = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(0, &self))?;
                let provider_id: String = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(1, &self))?;
                let display_name: String = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(2, &self))?;
                let widgets: Vec<WidgetDescriptor> = seq
                    .next_element_seed(StrictDescriptorVecSeed)?
                    .ok_or_else(|| de::Error::invalid_length(3, &self))?;
                let allowed_modal_keys: Vec<String> = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(4, &self))?;
                if seq.next_element::<de::IgnoredAny>()?.is_some() {
                    return Err(de::Error::invalid_length(6, &self));
                }
                Ok(WidgetManifest {
                    manifest_version,
                    provider_id,
                    display_name,
                    widgets,
                    allowed_modal_keys,
                })
            }
        }

        deserializer.deserialize_seq(StrictManifestVisitor)
    }
}

/// Depth-check and decode a [`WidgetManifest`] from canonical MessagePack array bytes,
/// refusing empty, overly deep (> 256 containers), wrong-arity, out-of-range span,
/// malformed, or trailing-byte payloads.
pub fn decode_widget_manifest(payload: &[u8]) -> Result<WidgetManifest, String> {
    if payload.is_empty() {
        return Err("widget manifest payload is empty".to_string());
    }
    check_payload_depth(payload).map_err(|e| format!("depth refused: {e}"))?;
    let mut cursor = Cursor::new(payload);
    let mut de = rmp_serde::Deserializer::new(&mut cursor);
    let manifest = StrictManifestSeed
        .deserialize(&mut de)
        .map_err(|e| format!("failed to decode widget manifest: {e}"))?;
    let consumed = cursor.position() as usize;
    if consumed != payload.len() {
        return Err(format!(
            "{} trailing bytes in widget manifest payload",
            payload.len() - consumed
        ));
    }
    Ok(manifest)
}

/// Validate a decoded [`WidgetManifest`] against the admitting frame's `provider_id` and `record_key`.
pub fn validate_widget_manifest(
    frame_provider_id: &str,
    record_key: &str,
    manifest: &WidgetManifest,
) -> Result<(), String> {
    if manifest.manifest_version.get() != WIDGET_MANIFEST_VERSION {
        return Err(format!(
            "unsupported widget manifest version {}, expected {WIDGET_MANIFEST_VERSION}",
            manifest.manifest_version.get()
        ));
    }
    if record_key != WIDGET_MANIFEST_KEY {
        return Err(format!(
            "invalid widget manifest record key {record_key:?}, expected {WIDGET_MANIFEST_KEY:?}"
        ));
    }
    if manifest.provider_id.trim().is_empty() || manifest.provider_id != frame_provider_id {
        return Err(format!(
            "widget manifest provider_id {:?} does not match frame provider_id {:?}",
            manifest.provider_id, frame_provider_id
        ));
    }
    if manifest.display_name.trim().is_empty() {
        return Err("widget manifest display_name must be non-empty and non-whitespace".to_string());
    }

    let mut seen_ids = HashSet::with_capacity(manifest.widgets.len());
    let mut seen_surface_keys = HashSet::with_capacity(manifest.widgets.len());
    for (idx, widget) in manifest.widgets.iter().enumerate() {
        if widget.id.trim().is_empty() {
            return Err(format!("widget[{idx}] id must be non-empty and non-whitespace"));
        }
        if !seen_ids.insert(widget.id.as_str()) {
            return Err(format!("duplicate widget id {:?}", widget.id));
        }
        if widget.title.trim().is_empty() {
            return Err(format!(
                "widget[{idx}] ({:?}) title must be non-empty and non-whitespace",
                widget.id
            ));
        }
        if widget.surface_key.trim().is_empty() {
            return Err(format!(
                "widget[{idx}] ({:?}) surface_key must be non-empty and non-whitespace",
                widget.id
            ));
        }
        if !seen_surface_keys.insert(widget.surface_key.as_str()) {
            return Err(format!("duplicate widget surface_key {:?}", widget.surface_key));
        }
        if provider_of_surface_key(&widget.surface_key) != Some(frame_provider_id) {
            return Err(format!(
                "widget {:?} surface_key {:?} is not owned by provider {:?}",
                widget.id, widget.surface_key, frame_provider_id
            ));
        }
    }

    let mut seen_modal_keys = HashSet::with_capacity(manifest.allowed_modal_keys.len());
    for (idx, key) in manifest.allowed_modal_keys.iter().enumerate() {
        if key.trim().is_empty() {
            return Err(format!("allowed_modal_keys[{idx}] must be non-empty and non-whitespace"));
        }
        if !seen_modal_keys.insert(key.as_str()) {
            return Err(format!("duplicate allowed modal key {:?}", key));
        }
        if seen_surface_keys.contains(key.as_str()) {
            return Err(format!(
                "surface_key {:?} cannot appear in both widgets and allowed_modal_keys",
                key
            ));
        }
        if provider_of_surface_key(key) != Some(frame_provider_id) {
            return Err(format!(
                "allowed modal key {:?} is not owned by provider {:?}",
                key, frame_provider_id
            ));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq, DatabaseEntry)]
    #[cultcache(type = "demo.wire_is_many.v1", schema = "demo.wire_is_many.v1")]
    struct WireIsManyState {
        #[cultcache(key = 0)]
        label: String,
        #[cultcache(key = 1)]
        tags: Vec<String>,
        #[cultcache(key = 2)]
        opt_nums: Option<Vec<i32>>,
        #[cultcache(key = 3, bytes)]
        blob: Vec<u8>,
    }

    #[test]
    fn wire_schema_members_normalizes_is_many_for_vec_and_option_vec() {
        let members = schema_members::<WireIsManyState>();
        assert_eq!(members.len(), 4);
        assert_eq!(members[0].member_name, "Label");
        assert!(!members[0].is_many);
        assert_eq!(members[1].member_name, "Tags");
        assert!(members[1].is_many);
        assert_eq!(members[2].member_name, "OptNums");
        assert!(members[2].is_many);
        assert_eq!(members[3].member_name, "Blob");
        assert!(!members[3].is_many);
    }
}
