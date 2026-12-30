//! Language-agnostic `WidgetManifest` (`gamecult.thing.widget_manifest.v1`) contract,
//! builder, depth-checked decoder, and strict validator riding `0x01 SchemaCatalog` +
//! `0x03 AdmitState` at canonical record key `"thing:widgets"`.

use std::collections::HashSet;
use std::io::Cursor;

use cultcache_rs::{CultSlots, DatabaseEntry, check_payload_depth};

use crate::authoring::ProviderSurface;
use crate::keys::provider_of_surface_key;
use crate::wire;

pub const WIDGET_MANIFEST_SCHEMA: &str = "gamecult.thing.widget_manifest.v1";
pub const WIDGET_MANIFEST_KEY: &str = "thing:widgets";
pub const WIDGET_MANIFEST_VERSION: u32 = 1;
pub const WIDGET_SPAN_MIN: u16 = 1;
pub const WIDGET_SPAN_MAX: u16 = 6;

/// Canonical `(cols, rows)` bento grid span (`1 <= cols <= 6`, `1 <= rows <= 6`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CultSlots)]
#[cultcache(type_name = "GameCult.Thing.Contract.Wire.WidgetSpan")]
pub struct WidgetSpan {
    #[cultcache(key = 0)]
    pub cols: u16,
    #[cultcache(key = 1)]
    pub rows: u16,
}

impl WidgetSpan {
    pub const S1X1: Self = Self { cols: 1, rows: 1 };
    pub const S2X1: Self = Self { cols: 2, rows: 1 };
    pub const S1X2: Self = Self { cols: 1, rows: 2 };
    pub const S2X2: Self = Self { cols: 2, rows: 2 };
    pub const S3X1: Self = Self { cols: 3, rows: 1 };
    pub const S3X2: Self = Self { cols: 3, rows: 2 };

    pub fn new(cols: u16, rows: u16) -> Result<Self, String> {
        if !(WIDGET_SPAN_MIN..=WIDGET_SPAN_MAX).contains(&cols) {
            return Err(format!(
                "widget span cols must be in {WIDGET_SPAN_MIN}..={WIDGET_SPAN_MAX}, got {cols}"
            ));
        }
        if !(WIDGET_SPAN_MIN..=WIDGET_SPAN_MAX).contains(&rows) {
            return Err(format!(
                "widget span rows must be in {WIDGET_SPAN_MIN}..={WIDGET_SPAN_MAX}, got {rows}"
            ));
        }
        Ok(Self { cols, rows })
    }
}

/// One card widget entry declared by a provider's [`WidgetManifest`].
#[derive(Clone, Debug, PartialEq, Eq, CultSlots)]
#[cultcache(type_name = "GameCult.Thing.Contract.Wire.WidgetDescriptor")]
pub struct WidgetDescriptor {
    #[cultcache(key = 0)]
    pub id: String,
    #[cultcache(key = 1)]
    pub title: String,
    #[cultcache(key = 2)]
    pub surface_key: String,
    #[cultcache(key = 3)]
    pub span: WidgetSpan,
    #[cultcache(key = 4)]
    pub order: i32,
}

/// Provider-declared widget catalog and modal surface allowlist published at `"thing:widgets"`.
#[derive(Clone, Debug, PartialEq, Eq, DatabaseEntry)]
#[cultcache(type = "gamecult.thing.widget_manifest.v1", schema = "gamecult.thing.widget_manifest.v1")]
pub struct WidgetManifest {
    #[cultcache(key = 0)]
    pub manifest_version: u32,
    #[cultcache(key = 1)]
    pub provider_id: String,
    #[cultcache(key = 2)]
    pub display_name: String,
    #[cultcache(
        key = 3,
        type_name = "System.Collections.Immutable.ImmutableArray<GameCult.Thing.Contract.Wire.WidgetDescriptor>"
    )]
    pub widgets: Vec<WidgetDescriptor>,
    #[cultcache(
        key = 4,
        type_name = "System.Collections.Immutable.ImmutableArray<System.String>"
    )]
    pub allowed_modal_keys: Vec<String>,
}

impl WidgetManifest {
    pub fn new(provider_id: impl Into<String>, display_name: impl Into<String>) -> Self {
        Self {
            manifest_version: WIDGET_MANIFEST_VERSION,
            provider_id: provider_id.into(),
            display_name: display_name.into(),
            widgets: Vec::new(),
            allowed_modal_keys: Vec::new(),
        }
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
        if id.is_empty() {
            return Err("widget id must be non-empty".to_string());
        }
        if title.is_empty() {
            return Err("widget title must be non-empty".to_string());
        }
        if surface_key.is_empty() {
            return Err("widget surface_key must be non-empty".to_string());
        }
        let span = WidgetSpan::new(span.cols, span.rows)?;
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

    pub fn add_card<Ctx>(
        self,
        id: impl Into<String>,
        title: impl Into<String>,
        span: WidgetSpan,
        surface: &ProviderSurface<Ctx>,
    ) -> Result<Self, String> {
        let order = i32::try_from(self.widgets.len())
            .map_err(|_| "widget count exceeds i32::MAX".to_string())?;
        self.add_widget(id, title, surface.surface_key(), span, order)
    }

    pub fn allow_modal(mut self, surface_key: impl Into<String>) -> Result<Self, String> {
        let surface_key = surface_key.into();
        if surface_key.is_empty() {
            return Err("allowed modal surface_key must be non-empty".to_string());
        }
        self.allowed_modal_keys.push(surface_key);
        Ok(self)
    }

    pub fn allow_modal_surface<Ctx>(self, surface: &ProviderSurface<Ctx>) -> Result<Self, String> {
        self.allow_modal(surface.surface_key())
    }

    /// Encode this manifest as canonical array-encoded MessagePack bytes.
    pub fn encode_payload(&self) -> Result<Vec<u8>, String> {
        wire::encode_state(WIDGET_MANIFEST_KEY, self)
            .map(|(_, bytes)| bytes)
            .map_err(|e| e.to_string())
    }

    /// Emit `[0x01 SchemaCatalog, 0x03 AdmitState]` binary WS frames for this manifest.
    pub fn encode_frames(&self) -> Result<Vec<Vec<u8>>, String> {
        let catalog_frame = wire::ws::Frame::SchemaCatalog {
            schema_name: WIDGET_MANIFEST_SCHEMA.to_string(),
            members: wire::schema_members::<Self>(),
        };
        let catalog_bytes = wire::ws::encode(&catalog_frame).map_err(|e| e.to_string())?;

        let payload = self.encode_payload()?;
        let state_frame = wire::ws::Frame::AdmitState {
            provider_id: self.provider_id.clone(),
            schema_name: WIDGET_MANIFEST_SCHEMA.to_string(),
            record_key: WIDGET_MANIFEST_KEY.to_string(),
            payload,
        };
        let state_bytes = wire::ws::encode(&state_frame).map_err(|e| e.to_string())?;

        Ok(vec![catalog_bytes, state_bytes])
    }
}

/// Depth-check and decode a [`WidgetManifest`] from canonical MessagePack array bytes,
/// refusing empty, overly deep (> 256 containers), malformed, or trailing-byte payloads.
pub fn decode_widget_manifest(payload: &[u8]) -> Result<WidgetManifest, String> {
    if payload.is_empty() {
        return Err("widget manifest payload is empty".to_string());
    }
    check_payload_depth(payload).map_err(|e| format!("depth refused: {e}"))?;
    let mut cursor = Cursor::new(payload);
    let manifest: WidgetManifest =
        rmp_serde::from_read(&mut cursor).map_err(|e| format!("failed to decode widget manifest: {e}"))?;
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
    if manifest.manifest_version != WIDGET_MANIFEST_VERSION {
        return Err(format!(
            "unsupported widget manifest version {}, expected {WIDGET_MANIFEST_VERSION}",
            manifest.manifest_version
        ));
    }
    if record_key != WIDGET_MANIFEST_KEY {
        return Err(format!(
            "invalid widget manifest record key {record_key:?}, expected {WIDGET_MANIFEST_KEY:?}"
        ));
    }
    if manifest.provider_id.is_empty() || manifest.provider_id != frame_provider_id {
        return Err(format!(
            "widget manifest provider_id {:?} does not match frame provider_id {:?}",
            manifest.provider_id, frame_provider_id
        ));
    }
    if manifest.display_name.is_empty() {
        return Err("widget manifest display_name must be non-empty".to_string());
    }

    let mut seen_ids = HashSet::with_capacity(manifest.widgets.len());
    let mut seen_surface_keys = HashSet::with_capacity(manifest.widgets.len());
    for (idx, widget) in manifest.widgets.iter().enumerate() {
        if widget.id.is_empty() {
            return Err(format!("widget[{idx}] id must be non-empty"));
        }
        if !seen_ids.insert(widget.id.as_str()) {
            return Err(format!("duplicate widget id {:?}", widget.id));
        }
        if widget.title.is_empty() {
            return Err(format!("widget[{idx}] ({:?}) title must be non-empty", widget.id));
        }
        if widget.surface_key.is_empty() {
            return Err(format!("widget[{idx}] ({:?}) surface_key must be non-empty", widget.id));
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
        WidgetSpan::new(widget.span.cols, widget.span.rows)
            .map_err(|e| format!("widget {:?} invalid span: {e}", widget.id))?;
    }

    let mut seen_modal_keys = HashSet::with_capacity(manifest.allowed_modal_keys.len());
    for (idx, key) in manifest.allowed_modal_keys.iter().enumerate() {
        if key.is_empty() {
            return Err(format!("allowed_modal_keys[{idx}] must be non-empty"));
        }
        if !seen_modal_keys.insert(key.as_str()) {
            return Err(format!("duplicate allowed modal key {:?}", key));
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
    use crate::{ProviderId, Segment, Version};

    fn canonical_manifest() -> WidgetManifest {
        WidgetManifest::new("ygg.dash", "Yggdrasil Dashboard")
            .add_widget(
                "traffic",
                "Website Traffic",
                "thing:surface:ygg.dash.traffic",
                WidgetSpan::S2X2,
                0,
            )
            .unwrap()
            .add_widget(
                "host",
                "Host & Services",
                "thing:surface:ygg.dash.host",
                WidgetSpan::S1X1,
                1,
            )
            .unwrap()
            .allow_modal("thing:surface:ygg.dash.inspector")
            .unwrap()
    }

    #[test]
    fn golden_payload_catalog_rows_and_frames_round_trip() {
        let manifest = canonical_manifest();
        let payload = manifest.encode_payload().expect("encode_payload");
        let decoded = decode_widget_manifest(&payload).expect("decode_widget_manifest");
        assert_eq!(decoded, manifest);
        validate_widget_manifest("ygg.dash", WIDGET_MANIFEST_KEY, &decoded).expect("valid");

        let members = wire::schema_members::<WidgetManifest>();
        assert_eq!(members.len(), 5);
        assert_eq!(
            members
                .iter()
                .map(|m| (
                    m.slot,
                    m.member_name.as_str(),
                    m.type_name.as_str(),
                    m.is_reference,
                    m.is_many,
                    m.target_schema_name.as_deref(),
                    m.is_name,
                    m.index_alias.as_deref(),
                ))
                .collect::<Vec<_>>(),
            vec![
                (0, "ManifestVersion", "System.UInt32", false, false, None, false, None),
                (1, "ProviderId", "System.String", false, false, None, false, None),
                (2, "DisplayName", "System.String", false, false, None, false, None),
                (
                    3,
                    "Widgets",
                    "System.Collections.Immutable.ImmutableArray<GameCult.Thing.Contract.Wire.WidgetDescriptor>",
                    false,
                    false,
                    None,
                    false,
                    None,
                ),
                (
                    4,
                    "AllowedModalKeys",
                    "System.Collections.Immutable.ImmutableArray<System.String>",
                    false,
                    false,
                    None,
                    false,
                    None,
                ),
            ]
        );

        const GOLDEN_PAYLOAD: &[u8] = &[
            0x95, 0x01, 0xa8, 0x79, 0x67, 0x67, 0x2e, 0x64, 0x61, 0x73, 0x68, 0xb3, 0x59, 0x67, 0x67, 0x64,
            0x72, 0x61, 0x73, 0x69, 0x6c, 0x20, 0x44, 0x61, 0x73, 0x68, 0x62, 0x6f, 0x61, 0x72, 0x64, 0x92,
            0x95, 0xa7, 0x74, 0x72, 0x61, 0x66, 0x66, 0x69, 0x63, 0xaf, 0x57, 0x65, 0x62, 0x73, 0x69, 0x74,
            0x65, 0x20, 0x54, 0x72, 0x61, 0x66, 0x66, 0x69, 0x63, 0xbe, 0x74, 0x68, 0x69, 0x6e, 0x67, 0x3a,
            0x73, 0x75, 0x72, 0x66, 0x61, 0x63, 0x65, 0x3a, 0x79, 0x67, 0x67, 0x2e, 0x64, 0x61, 0x73, 0x68,
            0x2e, 0x74, 0x72, 0x61, 0x66, 0x66, 0x69, 0x63, 0x92, 0x02, 0x02, 0x00, 0x95, 0xa4, 0x68, 0x6f,
            0x73, 0x74, 0xaf, 0x48, 0x6f, 0x73, 0x74, 0x20, 0x26, 0x20, 0x53, 0x65, 0x72, 0x76, 0x69, 0x63,
            0x65, 0x73, 0xbb, 0x74, 0x68, 0x69, 0x6e, 0x67, 0x3a, 0x73, 0x75, 0x72, 0x66, 0x61, 0x63, 0x65,
            0x3a, 0x79, 0x67, 0x67, 0x2e, 0x64, 0x61, 0x73, 0x68, 0x2e, 0x68, 0x6f, 0x73, 0x74, 0x92, 0x01,
            0x01, 0x01, 0x91, 0xd9, 0x20, 0x74, 0x68, 0x69, 0x6e, 0x67, 0x3a, 0x73, 0x75, 0x72, 0x66, 0x61,
            0x63, 0x65, 0x3a, 0x79, 0x67, 0x67, 0x2e, 0x64, 0x61, 0x73, 0x68, 0x2e, 0x69, 0x6e, 0x73, 0x70,
            0x65, 0x63, 0x74, 0x6f, 0x72,
        ];
        const GOLDEN_SCHEMA_FRAME: &[u8] = &[
            0x01, 0x00, 0x00, 0x00, 0x21, 0x67, 0x61, 0x6d, 0x65, 0x63, 0x75, 0x6c, 0x74, 0x2e, 0x74, 0x68,
            0x69, 0x6e, 0x67, 0x2e, 0x77, 0x69, 0x64, 0x67, 0x65, 0x74, 0x5f, 0x6d, 0x61, 0x6e, 0x69, 0x66,
            0x65, 0x73, 0x74, 0x2e, 0x76, 0x31, 0x00, 0x00, 0x01, 0x26, 0x95, 0x98, 0x00, 0xaf, 0x4d, 0x61,
            0x6e, 0x69, 0x66, 0x65, 0x73, 0x74, 0x56, 0x65, 0x72, 0x73, 0x69, 0x6f, 0x6e, 0xad, 0x53, 0x79,
            0x73, 0x74, 0x65, 0x6d, 0x2e, 0x55, 0x49, 0x6e, 0x74, 0x33, 0x32, 0xc2, 0xc2, 0xc0, 0xc2, 0xc0,
            0x98, 0x01, 0xaa, 0x50, 0x72, 0x6f, 0x76, 0x69, 0x64, 0x65, 0x72, 0x49, 0x64, 0xad, 0x53, 0x79,
            0x73, 0x74, 0x65, 0x6d, 0x2e, 0x53, 0x74, 0x72, 0x69, 0x6e, 0x67, 0xc2, 0xc2, 0xc0, 0xc2, 0xc0,
            0x98, 0x02, 0xab, 0x44, 0x69, 0x73, 0x70, 0x6c, 0x61, 0x79, 0x4e, 0x61, 0x6d, 0x65, 0xad, 0x53,
            0x79, 0x73, 0x74, 0x65, 0x6d, 0x2e, 0x53, 0x74, 0x72, 0x69, 0x6e, 0x67, 0xc2, 0xc2, 0xc0, 0xc2,
            0xc0, 0x98, 0x03, 0xa7, 0x57, 0x69, 0x64, 0x67, 0x65, 0x74, 0x73, 0xd9, 0x5a, 0x53, 0x79, 0x73,
            0x74, 0x65, 0x6d, 0x2e, 0x43, 0x6f, 0x6c, 0x6c, 0x65, 0x63, 0x74, 0x69, 0x6f, 0x6e, 0x73, 0x2e,
            0x49, 0x6d, 0x6d, 0x75, 0x74, 0x61, 0x62, 0x6c, 0x65, 0x2e, 0x49, 0x6d, 0x6d, 0x75, 0x74, 0x61,
            0x62, 0x6c, 0x65, 0x41, 0x72, 0x72, 0x61, 0x79, 0x3c, 0x47, 0x61, 0x6d, 0x65, 0x43, 0x75, 0x6c,
            0x74, 0x2e, 0x54, 0x68, 0x69, 0x6e, 0x67, 0x2e, 0x43, 0x6f, 0x6e, 0x74, 0x72, 0x61, 0x63, 0x74,
            0x2e, 0x57, 0x69, 0x72, 0x65, 0x2e, 0x57, 0x69, 0x64, 0x67, 0x65, 0x74, 0x44, 0x65, 0x73, 0x63,
            0x72, 0x69, 0x70, 0x74, 0x6f, 0x72, 0x3e, 0xc2, 0xc2, 0xc0, 0xc2, 0xc0, 0x98, 0x04, 0xb0, 0x41,
            0x6c, 0x6c, 0x6f, 0x77, 0x65, 0x64, 0x4d, 0x6f, 0x64, 0x61, 0x6c, 0x4b, 0x65, 0x79, 0x73, 0xd9,
            0x3a, 0x53, 0x79, 0x73, 0x74, 0x65, 0x6d, 0x2e, 0x43, 0x6f, 0x6c, 0x6c, 0x65, 0x63, 0x74, 0x69,
            0x6f, 0x6e, 0x73, 0x2e, 0x49, 0x6d, 0x6d, 0x75, 0x74, 0x61, 0x62, 0x6c, 0x65, 0x2e, 0x49, 0x6d,
            0x6d, 0x75, 0x74, 0x61, 0x62, 0x6c, 0x65, 0x41, 0x72, 0x72, 0x61, 0x79, 0x3c, 0x53, 0x79, 0x73,
            0x74, 0x65, 0x6d, 0x2e, 0x53, 0x74, 0x72, 0x69, 0x6e, 0x67, 0x3e, 0xc2, 0xc2, 0xc0, 0xc2, 0xc0,
        ];

        assert_eq!(payload, GOLDEN_PAYLOAD);
        let frames = manifest.encode_frames().expect("encode_frames");
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0], GOLDEN_SCHEMA_FRAME);
        assert_eq!(frames[1].len(), 1 + 4 + 8 + 4 + 33 + 4 + 13 + 4 + GOLDEN_PAYLOAD.len());

        let f0 = wire::ws::decode(&frames[0]).expect("decode schema catalog frame");
        assert_eq!(
            f0,
            wire::ws::Frame::SchemaCatalog {
                schema_name: WIDGET_MANIFEST_SCHEMA.to_string(),
                members: members.clone(),
            }
        );

        let f1 = wire::ws::decode(&frames[1]).expect("decode admit state frame");
        match f1 {
            wire::ws::Frame::AdmitState {
                provider_id,
                schema_name,
                record_key,
                payload: frame_payload,
            } => {
                assert_eq!(provider_id, "ygg.dash");
                assert_eq!(schema_name, WIDGET_MANIFEST_SCHEMA);
                assert_eq!(record_key, WIDGET_MANIFEST_KEY);
                assert_eq!(frame_payload, payload);
            }
            other => panic!("unexpected frame: {other:?}"),
        }
    }

    #[test]
    fn builder_helpers_assign_order_and_derive_surface_keys() {
        let s1 = ProviderSurface::<()>::build(
            ProviderId::new("org.example.p"),
            Segment::new("alpha").unwrap(),
            Version::new(1).unwrap(),
            "Alpha",
            |ui| {
                ui.text("hello");
            },
        );
        let s2 = ProviderSurface::<()>::build(
            ProviderId::new("org.example.p"),
            Segment::new("beta").unwrap(),
            Version::new(1).unwrap(),
            "Beta",
            |ui| {
                ui.text("world");
            },
        );
        let modal = ProviderSurface::<()>::build(
            ProviderId::new("org.example.p"),
            Segment::new("modal").unwrap(),
            Version::new(1).unwrap(),
            "Modal",
            |ui| {
                ui.text("modal");
            },
        );

        let manifest = WidgetManifest::new("org.example.p", "Example Provider")
            .add_card("alpha", "Alpha Card", WidgetSpan::S3X2, &s1)
            .unwrap()
            .add_widget("beta", "Beta Card", s2.surface_key(), WidgetSpan::S3X1, None)
            .unwrap()
            .allow_modal_surface(&modal)
            .unwrap();

        assert_eq!(manifest.widgets.len(), 2);
        assert_eq!(manifest.widgets[0].surface_key, "thing:surface:org.example.p.alpha");
        assert_eq!(manifest.widgets[0].order, 0);
        assert_eq!(manifest.widgets[0].span, WidgetSpan::S3X2);
        assert_eq!(manifest.widgets[1].surface_key, "thing:surface:org.example.p.beta");
        assert_eq!(manifest.widgets[1].order, 1);
        assert_eq!(manifest.widgets[1].span, WidgetSpan::S3X1);
        assert_eq!(
            manifest.allowed_modal_keys,
            vec!["thing:surface:org.example.p.modal".to_string()]
        );

        validate_widget_manifest("org.example.p", WIDGET_MANIFEST_KEY, &manifest).unwrap();
    }

    #[test]
    fn span_and_builder_reject_invalid_inputs() {
        assert!(WidgetSpan::new(0, 1).is_err());
        assert!(WidgetSpan::new(7, 1).is_err());
        assert!(WidgetSpan::new(1, 0).is_err());
        assert!(WidgetSpan::new(1, 7).is_err());
        for c in 1..=6 {
            for r in 1..=6 {
                assert!(WidgetSpan::new(c, r).is_ok());
            }
        }

        assert!(WidgetManifest::new("p", "P")
            .add_widget("", "Title", "thing:surface:p.a", WidgetSpan::S1X1, 0)
            .is_err());
        assert!(WidgetManifest::new("p", "P")
            .add_widget("a", "", "thing:surface:p.a", WidgetSpan::S1X1, 0)
            .is_err());
        assert!(WidgetManifest::new("p", "P")
            .add_widget("a", "Title", "", WidgetSpan::S1X1, 0)
            .is_err());
        assert!(WidgetManifest::new("p", "P")
            .add_widget("a", "Title", "thing:surface:p.a", WidgetSpan { cols: 0, rows: 1 }, 0)
            .is_err());
        assert!(WidgetManifest::new("p", "P").allow_modal("").is_err());
    }

    #[test]
    fn validate_rejects_every_tampered_or_spoofed_manifest() {
        let base = canonical_manifest();

        // 1. Wrong version
        let mut bad_ver = base.clone();
        bad_ver.manifest_version = 2;
        assert!(validate_widget_manifest("ygg.dash", WIDGET_MANIFEST_KEY, &bad_ver).is_err());

        // 2. Wrong record key
        assert!(validate_widget_manifest("ygg.dash", "thing:other", &base).is_err());

        // 3. Mismatched or empty provider_id
        assert!(validate_widget_manifest("other.provider", WIDGET_MANIFEST_KEY, &base).is_err());
        let mut empty_prov = base.clone();
        empty_prov.provider_id.clear();
        assert!(validate_widget_manifest("", WIDGET_MANIFEST_KEY, &empty_prov).is_err());

        // 4. Empty display_name
        let mut empty_name = base.clone();
        empty_name.display_name.clear();
        assert!(validate_widget_manifest("ygg.dash", WIDGET_MANIFEST_KEY, &empty_name).is_err());

        // 5a. cols = 0 / 7, rows = 0 / 7
        for bad_span in [
            WidgetSpan { cols: 0, rows: 1 },
            WidgetSpan { cols: 7, rows: 1 },
            WidgetSpan { cols: 1, rows: 0 },
            WidgetSpan { cols: 1, rows: 7 },
        ] {
            let mut m = base.clone();
            m.widgets[0].span = bad_span;
            assert!(validate_widget_manifest("ygg.dash", WIDGET_MANIFEST_KEY, &m).is_err());
        }

        // 5b. Empty or duplicate widget id
        let mut empty_id = base.clone();
        empty_id.widgets[0].id.clear();
        assert!(validate_widget_manifest("ygg.dash", WIDGET_MANIFEST_KEY, &empty_id).is_err());

        let mut dup_id = base.clone();
        dup_id.widgets[1].id = "traffic".to_string();
        assert!(validate_widget_manifest("ygg.dash", WIDGET_MANIFEST_KEY, &dup_id).is_err());

        // 5c. Empty widget title
        let mut empty_title = base.clone();
        empty_title.widgets[0].title.clear();
        assert!(validate_widget_manifest("ygg.dash", WIDGET_MANIFEST_KEY, &empty_title).is_err());

        // 5d. Empty or duplicate widget surface_key
        let mut empty_skey = base.clone();
        empty_skey.widgets[0].surface_key.clear();
        assert!(validate_widget_manifest("ygg.dash", WIDGET_MANIFEST_KEY, &empty_skey).is_err());

        let mut dup_skey = base.clone();
        dup_skey.widgets[1].surface_key = "thing:surface:ygg.dash.traffic".to_string();
        assert!(validate_widget_manifest("ygg.dash", WIDGET_MANIFEST_KEY, &dup_skey).is_err());

        // 5e. Spoofed widget surface_key from another provider or wrong prefix
        let mut spoofed_skey = base.clone();
        spoofed_skey.widgets[0].surface_key = "thing:surface:evil.dash.traffic".to_string();
        assert!(validate_widget_manifest("ygg.dash", WIDGET_MANIFEST_KEY, &spoofed_skey).is_err());

        let mut bad_prefix = base.clone();
        bad_prefix.widgets[0].surface_key = "thing:composition:ygg.dash.c.v1".to_string();
        assert!(validate_widget_manifest("ygg.dash", WIDGET_MANIFEST_KEY, &bad_prefix).is_err());

        // 6. Spoofed / empty / duplicate allowed_modal_keys
        let mut spoofed_modal = base.clone();
        spoofed_modal.allowed_modal_keys[0] = "thing:surface:evil.dash.inspector".to_string();
        assert!(validate_widget_manifest("ygg.dash", WIDGET_MANIFEST_KEY, &spoofed_modal).is_err());

        let mut dup_modal = base.clone();
        dup_modal.allowed_modal_keys.push("thing:surface:ygg.dash.inspector".to_string());
        assert!(validate_widget_manifest("ygg.dash", WIDGET_MANIFEST_KEY, &dup_modal).is_err());

        let mut empty_modal = base.clone();
        empty_modal.allowed_modal_keys.push(String::new());
        assert!(validate_widget_manifest("ygg.dash", WIDGET_MANIFEST_KEY, &empty_modal).is_err());
    }

    #[test]
    fn decode_rejects_empty_trailing_bytes_and_excessive_depth() {
        assert!(decode_widget_manifest(&[]).is_err());

        let mut payload = canonical_manifest().encode_payload().unwrap();
        payload.push(0x00);
        let err = decode_widget_manifest(&payload).unwrap_err();
        assert!(err.contains("trailing"), "unexpected error: {err}");

        let deep = vec![0x91u8; 300];
        let deep_err = decode_widget_manifest(&deep).unwrap_err();
        assert!(deep_err.contains("depth"), "unexpected error: {deep_err}");
    }
}
