//! Single authoritative state & frame emitter (`DashboardProvider`).
//!
//! Owns `TimeWindow`, `LayoutState`, `ProviderSurface<DashCtx>`, `SurfaceDocument` version,
//! latest `TelemetrySource`, and serialized record byte cache for diff-only `AdmitState` broadcasts.

use std::collections::HashMap;

use anyhow::{Result, bail};
use chrono::Utc;
use cultcache_rs::DatabaseEntry;
use thing_contract::wire::ws::{self, Frame};
use thing_contract::{CommandResult, Seq, SurfaceDocument, Version, wire};

use crate::PROVIDER_ID;
use crate::collect::TelemetrySource;
use crate::model::{
    DashboardMeta, DashboardSnapshot, ForgeWidget, GamesWidget, HostWidget, KEY_FORGE, KEY_GAMES,
    KEY_HOST, KEY_META, KEY_MIND, KEY_ORIGINS, KEY_TRAFFIC, LayoutState, MindWidget,
    OriginsWidget, TimeWindow, TrafficWidget,
};
use crate::surface::{DashCtx, build_surface};

#[derive(Clone, Debug)]
pub struct InvocationDispatch {
    pub reply: Vec<u8>,
    pub broadcasts: Vec<Vec<u8>>,
}

pub struct DashboardProvider {
    ctx: DashCtx,
    surface: thing_contract::authoring::ProviderSurface<DashCtx>,
    source: TelemetrySource,
    state_cache: HashMap<&'static str, Vec<u8>>,
}

impl DashboardProvider {
    pub fn new(initial_source: TelemetrySource) -> Result<Self> {
        let layout = LayoutState::default();
        let ctx = DashCtx::new(TimeWindow::M5, layout.clone());
        let version = Version::new(1)?;
        let surface = build_surface(version, &layout);
        let mut provider = Self {
            ctx,
            surface,
            source: initial_source,
            state_cache: HashMap::new(),
        };
        let _ = provider.recompute_and_diff()?;
        Ok(provider)
    }

    pub fn window(&self) -> TimeWindow {
        self.ctx.window
    }

    pub fn layout(&self) -> &LayoutState {
        &self.ctx.layout
    }

    pub fn version(&self) -> Version {
        self.surface.version()
    }

    pub fn surface_key(&self) -> String {
        self.surface.surface_key()
    }

    pub fn surface_document(&self) -> &SurfaceDocument {
        self.surface.document()
    }

    pub fn snapshot(&self) -> DashboardSnapshot {
        self.source.project(self.ctx.window, &self.ctx.layout)
    }

    /// Emits the full initial WebSocket handshake stream:
    /// `0x01 SchemaCatalog` (x7) -> `0x02 AdmitContract (SurfaceDocument)` ->
    /// `0x03 AdmitState` (x7) -> `0x05 MountSurface`.
    pub fn snapshot_frames(&self) -> Result<Vec<Vec<u8>>> {
        let mut out = Vec::with_capacity(16);

        for (schema_name, members) in all_schema_catalogs() {
            let bytes = ws::encode(&Frame::SchemaCatalog {
                schema_name: schema_name.to_string(),
                members,
            })?;
            out.push(bytes);
        }

        out.push(encode_surface_contract_frame(self.surface.document())?);

        let snap = self.snapshot();
        for (schema_name, record_key, payload) in encode_snapshot_records(&snap)? {
            out.push(ws::encode(&Frame::AdmitState {
                provider_id: PROVIDER_ID.to_string(),
                schema_name: schema_name.to_string(),
                record_key: record_key.to_string(),
                payload,
            })?);
        }

        out.push(ws::encode(&Frame::MountSurface {
            provider_id: PROVIDER_ID.to_string(),
            surface_key: self.surface.surface_key(),
        })?);

        Ok(out)
    }

    /// Updates telemetry source and returns only changed `0x03 AdmitState` frames.
    pub fn apply_source(&mut self, source: TelemetrySource) -> Result<Vec<Vec<u8>>> {
        self.source = source;
        self.recompute_and_diff()
    }

    /// Handles an inbound `0x10 CommandInvocation` frame. Always produces the `CommandResult`
    /// reply for the old invocation first, followed by any `AdmitContract` (on surface version
    /// bump) and changed `AdmitState` broadcast frames.
    pub fn handle_invocation_frame(&mut self, raw_ws_bytes: &[u8]) -> Result<InvocationDispatch> {
        let frame = ws::decode(raw_ws_bytes)?;
        let Frame::CommandInvocation {
            provider_id,
            payload,
        } = frame
        else {
            bail!("expected inbound CommandInvocation (0x10) frame");
        };

        let invocation = wire::decode_invocation(&payload)?;
        if provider_id != PROVIDER_ID {
            let res = CommandResult::failed(
                &invocation,
                Seq::FIRST,
                format!("provider mismatch: expected {PROVIDER_ID:?}, got {provider_id:?}"),
            );
            return Ok(InvocationDispatch {
                reply: encode_result_contract_frame(&res)?,
                broadcasts: Vec::new(),
            });
        }

        self.ctx.clear_flags();
        let result = self.surface.handle_invocation(&mut self.ctx, &invocation);
        let reply = encode_result_contract_frame(&result)?;

        let mut broadcasts = Vec::new();
        if self.ctx.needs_rebuild {
            let next_ver = Version::new(self.surface.version().get() + 1)?;
            self.surface = build_surface(next_ver, &self.ctx.layout);
            broadcasts.push(encode_surface_contract_frame(self.surface.document())?);
            broadcasts.extend(self.recompute_and_diff()?);
        } else if self.ctx.window_changed {
            broadcasts.extend(self.recompute_and_diff()?);
        }
        self.ctx.clear_flags();

        Ok(InvocationDispatch { reply, broadcasts })
    }

    fn recompute_and_diff(&mut self) -> Result<Vec<Vec<u8>>> {
        let snap = self.snapshot();
        let encoded = encode_snapshot_records(&snap)?;
        let mut changed = Vec::new();
        for (schema_name, record_key, payload) in encoded {
            let unchanged = self
                .state_cache
                .get(schema_name)
                .is_some_and(|prev| prev == &payload);
            if !unchanged {
                self.state_cache.insert(schema_name, payload.clone());
                changed.push(ws::encode(&Frame::AdmitState {
                    provider_id: PROVIDER_ID.to_string(),
                    schema_name: schema_name.to_string(),
                    record_key: record_key.to_string(),
                    payload,
                })?);
            }
        }
        Ok(changed)
    }
}

fn stored_at_now() -> String {
    Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn encode_surface_contract_frame(doc: &SurfaceDocument) -> Result<Vec<u8>> {
    let (record_key, payload) = wire::encode_surface(doc)?;
    Ok(ws::encode(&Frame::AdmitContract {
        provider_id: PROVIDER_ID.to_string(),
        schema_name: SurfaceDocument::SCHEMA_NAME.to_string(),
        record_key,
        stored_at: stored_at_now(),
        payload,
    })?)
}

fn encode_result_contract_frame(res: &CommandResult) -> Result<Vec<u8>> {
    let (record_key, payload) = wire::encode_result(res)?;
    Ok(ws::encode(&Frame::AdmitContract {
        provider_id: PROVIDER_ID.to_string(),
        schema_name: CommandResult::SCHEMA_NAME.to_string(),
        record_key,
        stored_at: stored_at_now(),
        payload,
    })?)
}

fn all_schema_catalogs() -> [(&'static str, Vec<cultcache_rs::SchemaCatalogMember>); 7] {
    [
        (DashboardMeta::SCHEMA_NAME, wire::schema_members::<DashboardMeta>()),
        (TrafficWidget::SCHEMA_NAME, wire::schema_members::<TrafficWidget>()),
        (OriginsWidget::SCHEMA_NAME, wire::schema_members::<OriginsWidget>()),
        (ForgeWidget::SCHEMA_NAME, wire::schema_members::<ForgeWidget>()),
        (GamesWidget::SCHEMA_NAME, wire::schema_members::<GamesWidget>()),
        (MindWidget::SCHEMA_NAME, wire::schema_members::<MindWidget>()),
        (HostWidget::SCHEMA_NAME, wire::schema_members::<HostWidget>()),
    ]
}

fn encode_snapshot_records(snap: &DashboardSnapshot) -> Result<[(&'static str, &'static str, Vec<u8>); 7]> {
    let (_, meta_bytes) = wire::encode_state(KEY_META, &snap.meta)?;
    let (_, traffic_bytes) = wire::encode_state(KEY_TRAFFIC, &snap.traffic)?;
    let (_, origins_bytes) = wire::encode_state(KEY_ORIGINS, &snap.origins)?;
    let (_, forge_bytes) = wire::encode_state(KEY_FORGE, &snap.forge)?;
    let (_, games_bytes) = wire::encode_state(KEY_GAMES, &snap.games)?;
    let (_, mind_bytes) = wire::encode_state(KEY_MIND, &snap.mind)?;
    let (_, host_bytes) = wire::encode_state(KEY_HOST, &snap.host)?;
    Ok([
        (DashboardMeta::SCHEMA_NAME, KEY_META, meta_bytes),
        (TrafficWidget::SCHEMA_NAME, KEY_TRAFFIC, traffic_bytes),
        (OriginsWidget::SCHEMA_NAME, KEY_ORIGINS, origins_bytes),
        (ForgeWidget::SCHEMA_NAME, KEY_FORGE, forge_bytes),
        (GamesWidget::SCHEMA_NAME, KEY_GAMES, games_bytes),
        (MindWidget::SCHEMA_NAME, KEY_MIND, mind_bytes),
        (HostWidget::SCHEMA_NAME, KEY_HOST, host_bytes),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::demo::DemoGenerator;
    use crate::model::{CardSpan, WidgetId};
    use thing_contract::{
        CommandId, CommandInvocation, Node, NodeId, Outcome, RecordPayload, SchemaId,
    };

    fn contains_literal(node: &Node, text: &str) -> bool {
        match node {
            Node::Text(t) => matches!(
                &t.content,
                thing_contract::TextSource::Literal(l) if l.value == text
            ),
            Node::Box(b) => b.children.iter().any(|c| contains_literal(c, text)),
            Node::Button(b) => b.content.iter().any(|c| contains_literal(c, text)),
            Node::Repeat(r) => contains_literal(&r.template, text),
            Node::Overlay(o) => o.children.iter().any(|c| contains_literal(c, text)),
            _ => false,
        }
    }

    fn find_button_cmd(node: &Node, wanted_label: &str) -> Option<CommandId> {
        match node {
            Node::Button(b) => {
                if contains_literal(node, wanted_label) {
                    if let thing_contract::CommandRef::Id(id_ref) = &b.on_activate {
                        return Some(id_ref.id.clone());
                    }
                }
                None
            }
            Node::Box(b) => b.children.iter().find_map(|c| find_button_cmd(c, wanted_label)),
            Node::Repeat(r) => find_button_cmd(&r.template, wanted_label),
            Node::Overlay(o) => o.children.iter().find_map(|c| find_button_cmd(c, wanted_label)),
            _ => None,
        }
    }

    fn find_card_button_cmd(node: &Node, card_title: &str, wanted_label: &str) -> Option<CommandId> {
        match node {
            Node::Box(b) => {
                if b.style.grid_column_span.get() > 0
                    && b.style.grid_row_span.get() > 0
                    && contains_literal(node, card_title)
                {
                    return find_button_cmd(node, wanted_label);
                }
                b.children
                    .iter()
                    .find_map(|c| find_card_button_cmd(c, card_title, wanted_label))
            }
            Node::Overlay(o) => o
                .children
                .iter()
                .find_map(|c| find_card_button_cmd(c, card_title, wanted_label)),
            _ => None,
        }
    }

    fn make_ws_cmd(
        surface_key: &str,
        version: Version,
        command: CommandId,
        items: Vec<String>,
    ) -> Vec<u8> {
        let inv = CommandInvocation {
            invocation_id: "00000000-0000-4000-8000-000000000042".to_string(),
            surface_key: surface_key.to_string(),
            surface_version: version,
            command,
            payload: RecordPayload {
                schema: SchemaId::new("gamecult.thing.empty.v1"),
                bytes: vec![0x90],
            },
            captured: Vec::new(),
            client: "test.provider".to_string(),
            issued_at: "2026-12-28T20:00:00Z".to_string(),
            delegation: None,
            source: NodeId::new("src"),
            items,
        };
        let (_, payload) = wire::encode_invocation(&inv).unwrap();
        ws::encode(&Frame::CommandInvocation {
            provider_id: PROVIDER_ID.to_string(),
            payload,
        })
        .unwrap()
    }

    fn decode_result_frame(bytes: &[u8]) -> CommandResult {
        let frame = ws::decode(bytes).unwrap();
        let Frame::AdmitContract {
            schema_name,
            stored_at,
            payload,
            ..
        } = frame
        else {
            panic!("expected AdmitContract CommandResult frame");
        };
        assert!(
            thing_contract::is_timestamp_text(&stored_at),
            "stored_at must be valid RFC3339 timestamp: {stored_at:?}"
        );
        assert_eq!(schema_name, CommandResult::SCHEMA_NAME);
        wire::decode_result(&payload).unwrap()
    }

    #[test]
    fn provider_commands_and_version_bump() {
        let mut demo = DemoGenerator::new();
        let mut provider = DashboardProvider::new(demo.next_source(1_735_416_000)).unwrap();
        assert_eq!(provider.version().get(), 1);
        assert_eq!(provider.window(), TimeWindow::M5);

        // Initial snapshot emits 7 SchemaCatalog + 1 AdmitContract + 7 AdmitState + 1 MountSurface = 16 frames.
        let initial = provider.snapshot_frames().unwrap();
        assert_eq!(initial.len(), 16);

        // 1) Window switch (5m -> 1h) does NOT bump version, broadcasts changed AdmitState frames.
        let cmd_1h = find_button_cmd(&provider.surface_document().root, "1h").unwrap();
        let ws_1h = make_ws_cmd(&provider.surface_key(), provider.version(), cmd_1h, vec![]);
        let d_1h = provider.handle_invocation_frame(&ws_1h).unwrap();
        assert!(matches!(decode_result_frame(&d_1h.reply).outcome(), Outcome::Completed(_)));
        assert_eq!(provider.version().get(), 1);
        assert_eq!(provider.window(), TimeWindow::H1);
        assert!(!d_1h.broadcasts.is_empty());
        assert!(d_1h.broadcasts.iter().all(|b| matches!(ws::decode(b).unwrap(), Frame::AdmitState { .. })));

        // 2) Stale surface_version is rejected with FailedOutcome.
        let cmd_24h = find_button_cmd(&provider.surface_document().root, "24h").unwrap();
        let stale_ws = make_ws_cmd(
            &provider.surface_key(),
            Version::new(99).unwrap(),
            cmd_24h,
            vec![],
        );
        let d_stale = provider.handle_invocation_frame(&stale_ws).unwrap();
        assert!(matches!(decode_result_frame(&d_stale.reply).outcome(), Outcome::Failed(_)));
        assert!(d_stale.broadcasts.is_empty());

        // 3) Resize Host via W+/H+/W-/H-: 1x1 -> 2x1 -> 3x1 -> 3x2 -> 3x3 -> 2x3 -> 2x4, bumping version each step.
        assert_eq!(provider.layout().span(WidgetId::Host), CardSpan::S1X1);

        // No-op at lower bound: W- on 1x1 does not bump surface version
        let cmd_noop = find_card_button_cmd(
            &provider.surface_document().root,
            WidgetId::Host.title(),
            "W-",
        )
        .unwrap();
        let ws_noop = make_ws_cmd(&provider.surface_key(), provider.version(), cmd_noop, vec![]);
        let d_noop = provider.handle_invocation_frame(&ws_noop).unwrap();
        assert!(matches!(decode_result_frame(&d_noop.reply).outcome(), Outcome::Completed(_)));
        assert_eq!(provider.version().get(), 1);
        assert!(d_noop.broadcasts.is_empty());

        let expected_seq = [
            ("W+", CardSpan::S2X1, 2),
            ("W+", CardSpan::new(3, 1), 3),
            ("H+", CardSpan::S3X2, 4),
            ("H+", CardSpan::S3X3, 5),
            ("W-", CardSpan::S2X3, 6),
            ("H+", CardSpan::S2X4, 7),
        ];
        for (btn_label, expected_span, expected_ver) in expected_seq {
            let cmd = find_card_button_cmd(
                &provider.surface_document().root,
                WidgetId::Host.title(),
                btn_label,
            )
            .unwrap();
            let ws_cmd = make_ws_cmd(&provider.surface_key(), provider.version(), cmd, vec![]);
            let disp = provider.handle_invocation_frame(&ws_cmd).unwrap();
            assert!(matches!(decode_result_frame(&disp.reply).outcome(), Outcome::Completed(_)));
            assert_eq!(provider.version().get(), expected_ver);
            assert_eq!(provider.layout().span(WidgetId::Host), expected_span);
            assert!(matches!(
                ws::decode(&disp.broadcasts[0]).unwrap(),
                Frame::AdmitContract { schema_name, .. } if schema_name == SurfaceDocument::SCHEMA_NAME
            ));
        }

        // 4) Hide Traffic (first "Hide" button) -> version 8 + hidden_widgets contains "traffic"
        let cmd_hide = find_button_cmd(&provider.surface_document().root, "Hide").unwrap();
        let ws_hide = make_ws_cmd(&provider.surface_key(), provider.version(), cmd_hide, vec![]);
        let d_hide = provider.handle_invocation_frame(&ws_hide).unwrap();
        assert!(matches!(decode_result_frame(&d_hide.reply).outcome(), Outcome::Completed(_)));
        assert_eq!(provider.version().get(), 8);
        assert!(!provider.layout().is_visible(WidgetId::Traffic));

        // 5) Show Traffic via RepeatOneScope "Show" button with items=["traffic"] -> version 9
        let cmd_show = find_button_cmd(&provider.surface_document().root, "Show").unwrap();
        let ws_show = make_ws_cmd(
            &provider.surface_key(),
            provider.version(),
            cmd_show,
            vec!["traffic".to_string()],
        );
        let d_show = provider.handle_invocation_frame(&ws_show).unwrap();
        assert!(matches!(decode_result_frame(&d_show.reply).outcome(), Outcome::Completed(_)));
        assert_eq!(provider.version().get(), 9);
        assert!(provider.layout().is_visible(WidgetId::Traffic));

        // 6) Diff-only apply_source: identical source emits 0 frames, updated source emits changed AdmitState frames.
        let s1 = demo.next_source(1_735_416_010);
        let changed = provider.apply_source(s1.clone()).unwrap();
        assert!(!changed.is_empty());
        assert!(changed.iter().all(|b| matches!(ws::decode(b).unwrap(), Frame::AdmitState { .. })));
        let unchanged = provider.apply_source(s1).unwrap();
        assert!(unchanged.is_empty());
    }
}
