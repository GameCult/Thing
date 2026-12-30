//! Single authoritative state & frame emitter (`DashboardProvider`).
//!
//! Owns `TimeWindow`, `LayoutState`, `ProviderSurface<DashCtx>`, `SurfaceDocument` version,
//! latest `TelemetrySource`, and serialized record byte cache for diff-only `AdmitState` broadcasts.

use std::collections::HashMap;

use anyhow::{Result, bail};
use chrono::Utc;
use cultcache_rs::DatabaseEntry;
use thing_contract::authoring::ProviderSurface;
use thing_contract::widget::{WidgetManifest, WidgetSpan};
use thing_contract::wire::ws::{self, Frame};
use thing_contract::{CommandInvocation, CommandResult, Seq, SurfaceDocument, Version, wire};

use crate::PROVIDER_ID;
use crate::collect::TelemetrySource;
use crate::model::{
    DashboardMeta, DashboardSnapshot, ForgeFilterMode, ForgeWidget, GamesWidget, HostWidget,
    InspectorState, InspectorTab, KEY_FORGE, KEY_GAMES, KEY_HOST, KEY_INSPECTOR, KEY_META,
    KEY_MIND, KEY_ORIGINS, KEY_TRAFFIC, LayoutState, MindWidget, OriginsWidget, TimeWindow,
    TrafficWidget, WidgetId,
};
use crate::surface::{
    DashCtx, SurfaceVectorState, build_surface, build_widget_card_surface,
    build_widget_inspector_surface,
};

#[derive(Clone, Debug)]
pub struct InvocationDispatch {
    pub reply: Vec<u8>,
    pub broadcasts: Vec<Vec<u8>>,
}

pub struct DashboardProvider {
    ctx: DashCtx,
    surface: thing_contract::authoring::ProviderSurface<DashCtx>,
    layout_version: Version,
    source: TelemetrySource,
    last_vector_state: SurfaceVectorState,
    state_cache: HashMap<&'static str, Vec<u8>>,
}

impl DashboardProvider {
    pub fn new(initial_source: TelemetrySource) -> Result<Self> {
        let layout = LayoutState::default();
        let ctx = DashCtx::new(TimeWindow::M5, layout.clone());
        let version = Version::new(1)?;
        let initial_snap = initial_source.project(
            TimeWindow::M5,
            &layout,
            ForgeFilterMode::Filtered,
            InspectorTab::Alerts,
        );
        let last_vector_state = SurfaceVectorState::from_snapshot(
            TimeWindow::M5,
            ForgeFilterMode::Filtered,
            None,
            &initial_snap,
        );
        let surface = build_surface(version, &layout, &last_vector_state);
        let layout_version = surface.version();
        let mut provider = Self {
            ctx,
            surface,
            layout_version,
            source: initial_source,
            last_vector_state,
            state_cache: HashMap::new(),
        };
        let _ = provider.diff_snapshot_records(&initial_snap)?;
        Ok(provider)
    }

    pub fn window(&self) -> TimeWindow {
        self.ctx.window
    }

    pub fn active_forge_filter(&self) -> ForgeFilterMode {
        self.ctx.forge_filter
    }

    pub fn active_inspector(&self) -> Option<InspectorTab> {
        self.ctx.active_inspector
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
        self.source.project(
            self.ctx.window,
            &self.ctx.layout,
            self.ctx.forge_filter,
            self.ctx.active_inspector.unwrap_or(InspectorTab::Alerts),
        )
    }

    /// Emits the full initial WebSocket handshake stream:
    /// `0x01 SchemaCatalog` (x8) -> `0x02 AdmitContract (SurfaceDocument)` ->
    /// `0x03 AdmitState` (x8) -> `0x05 MountSurface`.
    pub fn snapshot_frames(&self) -> Result<Vec<Vec<u8>>> {
        let mut out = Vec::with_capacity(18);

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

    /// Updates telemetry source and returns `AdmitContract` (when vector ops changed) plus
    /// changed `0x03 AdmitState` frames.
    pub fn apply_source(&mut self, source: TelemetrySource) -> Result<Vec<Vec<u8>>> {
        self.source = source;
        let snap = self.snapshot();
        let next_vec = SurfaceVectorState::from_snapshot(
            self.ctx.window,
            self.ctx.forge_filter,
            self.ctx.active_inspector,
            &snap,
        );
        let mut frames = Vec::new();
        if next_vec != self.last_vector_state {
            self.last_vector_state = next_vec;
            let next_ver = Version::new(self.surface.version().get() + 1)?;
            let next_surface = build_surface(next_ver, &self.ctx.layout, &self.last_vector_state);
            let commands_shifted =
                !command_ids_match(self.surface.document(), next_surface.document());
            self.surface = next_surface;
            if commands_shifted {
                self.layout_version = next_ver;
            }
            frames.push(encode_surface_contract_frame(self.surface.document())?);
        }
        frames.extend(self.diff_snapshot_records(&snap)?);
        Ok(frames)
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

        let current_version = self.surface.version();
        let forwarded_invocation = if invocation.surface_version >= self.layout_version
            && invocation.surface_version <= current_version
        {
            let mut cloned = invocation.clone();
            cloned.surface_version = current_version;
            cloned
        } else {
            invocation
        };

        self.ctx.clear_flags();
        let result = self
            .surface
            .handle_invocation(&mut self.ctx, &forwarded_invocation);
        let reply = encode_result_contract_frame(&result)?;

        let mut broadcasts = Vec::new();
        if self.ctx.needs_rebuild
            || self.ctx.window_changed
            || self.ctx.forge_filter_changed
            || self.ctx.inspector_changed
        {
            let snap = self.snapshot();
            let next_vec = SurfaceVectorState::from_snapshot(
                self.ctx.window,
                self.ctx.forge_filter,
                self.ctx.active_inspector,
                &snap,
            );
            if self.ctx.needs_rebuild || next_vec != self.last_vector_state {
                self.last_vector_state = next_vec;
                let next_ver = Version::new(self.surface.version().get() + 1)?;
                let next_surface = build_surface(next_ver, &self.ctx.layout, &self.last_vector_state);
                let commands_shifted =
                    !command_ids_match(self.surface.document(), next_surface.document());
                self.surface = next_surface;
                if self.ctx.needs_rebuild || commands_shifted {
                    self.layout_version = next_ver;
                }
                broadcasts.push(encode_surface_contract_frame(self.surface.document())?);
            }
            broadcasts.extend(self.diff_snapshot_records(&snap)?);
        }
        self.ctx.clear_flags();

        Ok(InvocationDispatch { reply, broadcasts })
    }

    fn diff_snapshot_records(&mut self, snap: &DashboardSnapshot) -> Result<Vec<Vec<u8>>> {
        let changed = diff_snapshot_records(&mut self.state_cache, snap)?;
        Ok(changed)
    }
}

struct SurfaceSlot {
    surface: ProviderSurface<DashCtx>,
    layout_version: Version,
}

impl SurfaceSlot {
    fn new(surface: ProviderSurface<DashCtx>) -> Self {
        let layout_version = surface.version();
        Self {
            surface,
            layout_version,
        }
    }

    fn dispatch(&self, ctx: &mut DashCtx, invocation: &CommandInvocation) -> CommandResult {
        let current_version = self.surface.version();
        let forwarded = if invocation.surface_version >= self.layout_version
            && invocation.surface_version <= current_version
        {
            let mut cloned = invocation.clone();
            cloned.surface_version = current_version;
            cloned
        } else {
            invocation.clone()
        };
        ctx.clear_flags();
        self.surface.handle_invocation(ctx, &forwarded)
    }

    fn replace_bumped(&mut self, next_surface: ProviderSurface<DashCtx>) {
        let commands_shifted = !command_ids_match(self.surface.document(), next_surface.document());
        let next_ver = next_surface.version();
        self.surface = next_surface;
        if commands_shifted {
            self.layout_version = next_ver;
        }
    }
}

/// Multi-card `/ws?mode=widgets` provider publishing a [`WidgetManifest`] at `"thing:widgets"`,
/// 6 individual card [`ProviderSurface`]s, and a promoted modal `inspector` surface.
pub struct WidgetModeProvider {
    ctx: DashCtx,
    cards: Vec<(WidgetId, SurfaceSlot)>,
    inspector_slot: SurfaceSlot,
    manifest: WidgetManifest,
    source: TelemetrySource,
    last_vector_state: SurfaceVectorState,
    state_cache: HashMap<&'static str, Vec<u8>>,
}

impl WidgetModeProvider {
    pub fn new(initial_source: TelemetrySource) -> Result<Self> {
        let ctx = DashCtx::new_widget_mode(TimeWindow::M5);
        let version = Version::new(1)?;
        let initial_snap = initial_source.project(
            TimeWindow::M5,
            &ctx.layout,
            ForgeFilterMode::Filtered,
            InspectorTab::Alerts,
        );
        let last_vector_state = SurfaceVectorState::from_snapshot(
            TimeWindow::M5,
            ForgeFilterMode::Filtered,
            None,
            &initial_snap,
        );

        let mut cards = Vec::with_capacity(WidgetId::ALL.len());
        let mut manifest = WidgetManifest::new(PROVIDER_ID, "Yggdrasil");
        for widget_id in WidgetId::ALL {
            let surface = build_widget_card_surface(widget_id, version, &last_vector_state);
            let span = widget_id.canonical_span();
            let widget_span = WidgetSpan::new(span.cols(), span.rows())
                .map_err(|e| anyhow::anyhow!(e))?;
            manifest = manifest
                .add_card(widget_id.key(), widget_id.title(), widget_span, &surface)
                .map_err(|e| anyhow::anyhow!(e))?;
            cards.push((widget_id, SurfaceSlot::new(surface)));
        }

        let inspector_surface =
            build_widget_inspector_surface(version, InspectorTab::Alerts, &last_vector_state);
        manifest = manifest
            .allow_modal_surface(&inspector_surface)
            .map_err(|e| anyhow::anyhow!(e))?;
        let inspector_slot = SurfaceSlot::new(inspector_surface);

        let mut state_cache = HashMap::new();
        let _ = diff_snapshot_records(&mut state_cache, &initial_snap)?;

        Ok(Self {
            ctx,
            cards,
            inspector_slot,
            manifest,
            source: initial_source,
            last_vector_state,
            state_cache,
        })
    }

    pub fn window(&self) -> TimeWindow {
        self.ctx.window
    }

    pub fn active_forge_filter(&self) -> ForgeFilterMode {
        self.ctx.forge_filter
    }

    pub fn active_inspector(&self) -> Option<InspectorTab> {
        self.ctx.active_inspector
    }

    pub fn manifest(&self) -> &WidgetManifest {
        &self.manifest
    }

    pub fn card_surface(&self, id: WidgetId) -> &ProviderSurface<DashCtx> {
        &self
            .cards
            .iter()
            .find(|(wid, _)| *wid == id)
            .expect("all 6 WidgetId surfaces exist")
            .1
            .surface
    }

    pub fn inspector_surface(&self) -> &ProviderSurface<DashCtx> {
        &self.inspector_slot.surface
    }

    pub fn snapshot(&self) -> DashboardSnapshot {
        self.source.project(
            self.ctx.window,
            &self.ctx.layout,
            self.ctx.forge_filter,
            self.ctx.active_inspector.unwrap_or(InspectorTab::Alerts),
        )
    }

    /// Emits on `/ws?mode=widgets` connect:
    /// 1. `manifest.encode_frames()` (`0x01 SchemaCatalog` + `0x03 AdmitState` at `"thing:widgets"`)
    /// 2. All 8 state `0x01 SchemaCatalog` frames
    /// 3. All 7 `0x02 AdmitContract` `SurfaceDocument` frames (6 cards + `inspector`)
    /// 4. All 8 `0x03 AdmitState` frames
    pub fn snapshot_frames(&self) -> Result<Vec<Vec<u8>>> {
        let mut out = Vec::with_capacity(25);

        out.extend(self.manifest.encode_frames().map_err(|e| anyhow::anyhow!(e))?);

        for (schema_name, members) in all_schema_catalogs() {
            out.push(ws::encode(&Frame::SchemaCatalog {
                schema_name: schema_name.to_string(),
                members,
            })?);
        }

        for (_, slot) in &self.cards {
            out.push(encode_surface_contract_frame(slot.surface.document())?);
        }
        out.push(encode_surface_contract_frame(
            self.inspector_slot.surface.document(),
        )?);

        let snap = self.snapshot();
        for (schema_name, record_key, payload) in encode_snapshot_records(&snap)? {
            out.push(ws::encode(&Frame::AdmitState {
                provider_id: PROVIDER_ID.to_string(),
                schema_name: schema_name.to_string(),
                record_key: record_key.to_string(),
                payload,
            })?);
        }

        Ok(out)
    }

    pub fn apply_source(&mut self, source: TelemetrySource) -> Result<Vec<Vec<u8>>> {
        self.source = source;
        let mut frames = Vec::new();
        self.sync_surfaces_and_records(&mut frames)?;
        Ok(frames)
    }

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

        let result = if let Some((_, slot)) = self
            .cards
            .iter()
            .find(|(_, s)| s.surface.surface_key() == invocation.surface_key)
        {
            slot.dispatch(&mut self.ctx, &invocation)
        } else if self.inspector_slot.surface.surface_key() == invocation.surface_key {
            self.inspector_slot.dispatch(&mut self.ctx, &invocation)
        } else {
            CommandResult::failed(
                &invocation,
                Seq::FIRST,
                format!("unknown surface key {:?}", invocation.surface_key),
            )
        };

        let reply = encode_result_contract_frame(&result)?;
        let mut broadcasts = Vec::new();
        if self.ctx.needs_rebuild
            || self.ctx.window_changed
            || self.ctx.forge_filter_changed
            || self.ctx.inspector_changed
        {
            self.sync_surfaces_and_records(&mut broadcasts)?;
        }
        self.ctx.clear_flags();

        Ok(InvocationDispatch { reply, broadcasts })
    }

    fn sync_surfaces_and_records(&mut self, out: &mut Vec<Vec<u8>>) -> Result<()> {
        let snap = self.snapshot();
        let next_vec = SurfaceVectorState::from_snapshot(
            self.ctx.window,
            self.ctx.forge_filter,
            self.ctx.active_inspector,
            &snap,
        );

        for (id, slot) in &mut self.cards {
            if !self.last_vector_state.card_surface_equal(*id, &next_vec) {
                let next_ver = Version::new(slot.surface.version().get() + 1)?;
                let next_surface = build_widget_card_surface(*id, next_ver, &next_vec);
                slot.replace_bumped(next_surface);
                out.push(encode_surface_contract_frame(slot.surface.document())?);
            }
        }

        if !self.last_vector_state.inspector_surface_equal(&next_vec) {
            let next_ver = Version::new(self.inspector_slot.surface.version().get() + 1)?;
            let next_surface = build_widget_inspector_surface(
                next_ver,
                self.ctx.active_inspector.unwrap_or(InspectorTab::Alerts),
                &next_vec,
            );
            self.inspector_slot.replace_bumped(next_surface);
            out.push(encode_surface_contract_frame(
                self.inspector_slot.surface.document(),
            )?);
        }

        self.last_vector_state = next_vec;
        out.extend(diff_snapshot_records(&mut self.state_cache, &snap)?);
        Ok(())
    }
}

fn diff_snapshot_records(
    state_cache: &mut HashMap<&'static str, Vec<u8>>,
    snap: &DashboardSnapshot,
) -> Result<Vec<Vec<u8>>> {
    let encoded = encode_snapshot_records(snap)?;
    let mut changed = Vec::new();
    for (schema_name, record_key, payload) in encoded {
        let unchanged = state_cache
            .get(schema_name)
            .is_some_and(|prev| prev == &payload);
        if !unchanged {
            state_cache.insert(schema_name, payload.clone());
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

fn command_ids_match(a: &SurfaceDocument, b: &SurfaceDocument) -> bool {
    a.commands
        .iter()
        .map(|c| &c.id)
        .eq(b.commands.iter().map(|c| &c.id))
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

fn all_schema_catalogs() -> [(&'static str, Vec<cultcache_rs::SchemaCatalogMember>); 8] {
    [
        (DashboardMeta::SCHEMA_NAME, wire::schema_members::<DashboardMeta>()),
        (TrafficWidget::SCHEMA_NAME, wire::schema_members::<TrafficWidget>()),
        (OriginsWidget::SCHEMA_NAME, wire::schema_members::<OriginsWidget>()),
        (ForgeWidget::SCHEMA_NAME, wire::schema_members::<ForgeWidget>()),
        (GamesWidget::SCHEMA_NAME, wire::schema_members::<GamesWidget>()),
        (MindWidget::SCHEMA_NAME, wire::schema_members::<MindWidget>()),
        (HostWidget::SCHEMA_NAME, wire::schema_members::<HostWidget>()),
        (InspectorState::SCHEMA_NAME, wire::schema_members::<InspectorState>()),
    ]
}

fn encode_snapshot_records(snap: &DashboardSnapshot) -> Result<[(&'static str, &'static str, Vec<u8>); 8]> {
    let (_, meta_bytes) = wire::encode_state(KEY_META, &snap.meta)?;
    let (_, traffic_bytes) = wire::encode_state(KEY_TRAFFIC, &snap.traffic)?;
    let (_, origins_bytes) = wire::encode_state(KEY_ORIGINS, &snap.origins)?;
    let (_, forge_bytes) = wire::encode_state(KEY_FORGE, &snap.forge)?;
    let (_, games_bytes) = wire::encode_state(KEY_GAMES, &snap.games)?;
    let (_, mind_bytes) = wire::encode_state(KEY_MIND, &snap.mind)?;
    let (_, host_bytes) = wire::encode_state(KEY_HOST, &snap.host)?;
    let (_, inspector_bytes) = wire::encode_state(KEY_INSPECTOR, &snap.inspector)?;
    Ok([
        (DashboardMeta::SCHEMA_NAME, KEY_META, meta_bytes),
        (TrafficWidget::SCHEMA_NAME, KEY_TRAFFIC, traffic_bytes),
        (OriginsWidget::SCHEMA_NAME, KEY_ORIGINS, origins_bytes),
        (ForgeWidget::SCHEMA_NAME, KEY_FORGE, forge_bytes),
        (GamesWidget::SCHEMA_NAME, KEY_GAMES, games_bytes),
        (MindWidget::SCHEMA_NAME, KEY_MIND, mind_bytes),
        (HostWidget::SCHEMA_NAME, KEY_HOST, host_bytes),
        (InspectorState::SCHEMA_NAME, KEY_INSPECTOR, inspector_bytes),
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

        // Initial snapshot emits 8 SchemaCatalog + 1 AdmitContract + 8 AdmitState + 1 MountSurface = 18 frames.
        let initial = provider.snapshot_frames().unwrap();
        assert_eq!(initial.len(), 18);

        // 1) Window switch (5m -> 1h) updates active window + vector sparklines, bumping version cleanly.
        let cmd_1h = find_button_cmd(&provider.surface_document().root, "1h").unwrap();
        let ws_1h = make_ws_cmd(&provider.surface_key(), provider.version(), cmd_1h, vec![]);
        let d_1h = provider.handle_invocation_frame(&ws_1h).unwrap();
        assert!(matches!(decode_result_frame(&d_1h.reply).outcome(), Outcome::Completed(_)));
        assert_eq!(provider.version().get(), 2);
        assert_eq!(provider.window(), TimeWindow::H1);
        assert!(!d_1h.broadcasts.is_empty());
        assert!(matches!(
            ws::decode(&d_1h.broadcasts[0]).unwrap(),
            Frame::AdmitContract { schema_name, .. } if schema_name == SurfaceDocument::SCHEMA_NAME
        ));
        assert!(d_1h.broadcasts[1..].iter().all(|b| matches!(ws::decode(b).unwrap(), Frame::AdmitState { .. })));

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

        // 3) Verify canonical fixed spans & ZERO size buttons or span pills in SurfaceDocument.
        assert_eq!(provider.layout().span(WidgetId::Traffic), CardSpan::S2X2);
        assert_eq!(provider.layout().span(WidgetId::Mind), CardSpan::S2X2);
        assert_eq!(provider.layout().span(WidgetId::Origins), CardSpan::S1X2);
        assert_eq!(provider.layout().span(WidgetId::Forge), CardSpan::S2X1);
        assert_eq!(provider.layout().span(WidgetId::Games), CardSpan::S2X1);
        assert_eq!(provider.layout().span(WidgetId::Host), CardSpan::S1X1);

        let root = &provider.surface_document().root;
        for forbidden in ["W-", "W+", "H-", "H+", "Size", "2x2", "1x2", "2x1", "1x1"] {
            assert!(
                !contains_literal(root, forbidden),
                "SurfaceDocument must not contain forbidden size control or span pill {forbidden:?}"
            );
        }

        // 4) Hide Traffic -> version 3 + hidden_widgets contains "traffic"
        let cmd_hide = find_card_button_cmd(
            &provider.surface_document().root,
            WidgetId::Traffic.title(),
            "Hide",
        )
        .unwrap();
        let ws_hide = make_ws_cmd(&provider.surface_key(), provider.version(), cmd_hide, vec![]);
        let d_hide = provider.handle_invocation_frame(&ws_hide).unwrap();
        assert!(matches!(decode_result_frame(&d_hide.reply).outcome(), Outcome::Completed(_)));
        assert_eq!(provider.version().get(), 3);
        assert!(!provider.layout().is_visible(WidgetId::Traffic));
        assert!(matches!(
            ws::decode(&d_hide.broadcasts[0]).unwrap(),
            Frame::AdmitContract { schema_name, .. } if schema_name == SurfaceDocument::SCHEMA_NAME
        ));

        // 5) Show Traffic via RepeatOneScope "Show" button with items=["traffic"] -> version 4
        let cmd_show = find_button_cmd(&provider.surface_document().root, "Show").unwrap();
        let ws_show = make_ws_cmd(
            &provider.surface_key(),
            provider.version(),
            cmd_show,
            vec!["traffic".to_string()],
        );
        let d_show = provider.handle_invocation_frame(&ws_show).unwrap();
        assert!(matches!(decode_result_frame(&d_show.reply).outcome(), Outcome::Completed(_)));
        assert_eq!(provider.version().get(), 4);
        assert!(provider.layout().is_visible(WidgetId::Traffic));

        // 6) Diff-only apply_source: updated source emits changed frames (AdmitContract + AdmitState),
        //    identical source emits 0 frames.
        let s1 = demo.next_source(1_735_416_010);
        let changed = provider.apply_source(s1.clone()).unwrap();
        assert!(!changed.is_empty());
        assert!(changed.iter().all(|b| matches!(
            ws::decode(b).unwrap(),
            Frame::AdmitContract { .. } | Frame::AdmitState { .. }
        )));
        let unchanged = provider.apply_source(s1).unwrap();
        assert!(unchanged.is_empty());
    }

    #[test]
    fn telemetry_version_bump_does_not_reject_prior_layout_clicks() {
        let mut demo = DemoGenerator::new();
        let mut provider = DashboardProvider::new(demo.next_source(1_735_416_000)).unwrap();
        let v1 = provider.version();
        assert_eq!(v1.get(), 1);
        assert_eq!(provider.layout_version.get(), 1);

        // Mint clicks at v1 before background telemetry bumps SurfaceDocument.version.
        let cmd_1h = find_button_cmd(&provider.surface_document().root, "1h").unwrap();
        let ws_1h_v1 = make_ws_cmd(&provider.surface_key(), v1, cmd_1h, vec![]);
        let cmd_hide = find_card_button_cmd(
            &provider.surface_document().root,
            WidgetId::Traffic.title(),
            "Hide",
        )
        .unwrap();
        let ws_hide_v1 = make_ws_cmd(&provider.surface_key(), v1, cmd_hide, vec![]);

        // Telemetry-only apply_source bumps SurfaceDocument.version (v1 -> v2) without touching layout_version.
        let frames = provider.apply_source(demo.next_source(1_735_416_002)).unwrap();
        assert!(!frames.is_empty());
        assert_eq!(provider.version().get(), 2);
        assert_eq!(provider.layout_version.get(), 1);

        // SwitchWindow minted at v1 still succeeds at v2 and bumps surface version (v2 -> v3), not layout_version.
        let d_1h = provider.handle_invocation_frame(&ws_1h_v1).unwrap();
        assert!(matches!(
            decode_result_frame(&d_1h.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.window(), TimeWindow::H1);
        assert_eq!(provider.version().get(), 3);
        assert_eq!(provider.layout_version.get(), 1);

        // Another telemetry apply_source bumps v3 -> v4; HideWidget minted at v1 still succeeds!
        let _ = provider.apply_source(demo.next_source(1_735_416_004)).unwrap();
        assert_eq!(provider.version().get(), 4);
        assert_eq!(provider.layout_version.get(), 1);

        let d_hide = provider.handle_invocation_frame(&ws_hide_v1).unwrap();
        assert!(matches!(
            decode_result_frame(&d_hide.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert!(!provider.layout().is_visible(WidgetId::Traffic));
        assert_eq!(provider.version().get(), 5);
        assert_eq!(provider.layout_version.get(), 5);
    }

    #[test]
    fn layout_version_bump_rejects_stale_clicks() {
        let mut demo = DemoGenerator::new();
        let mut provider = DashboardProvider::new(demo.next_source(1_735_416_000)).unwrap();
        let v1 = provider.version();

        // Mint clicks at v1.
        let cmd_24h = find_button_cmd(&provider.surface_document().root, "24h").unwrap();
        let ws_24h_v1 = make_ws_cmd(&provider.surface_key(), v1, cmd_24h, vec![]);
        let cmd_hide_host = find_card_button_cmd(
            &provider.surface_document().root,
            WidgetId::Host.title(),
            "Hide",
        )
        .unwrap();
        let ws_hide_host_v1 = make_ws_cmd(&provider.surface_key(), v1, cmd_hide_host, vec![]);

        // Structural HideWidget bumps both surface.version() and layout_version (v1 -> v2).
        let cmd_hide_traffic = find_card_button_cmd(
            &provider.surface_document().root,
            WidgetId::Traffic.title(),
            "Hide",
        )
        .unwrap();
        let ws_hide_traffic = make_ws_cmd(&provider.surface_key(), v1, cmd_hide_traffic, vec![]);
        let d_hide = provider.handle_invocation_frame(&ws_hide_traffic).unwrap();
        assert!(matches!(
            decode_result_frame(&d_hide.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.version().get(), 2);
        assert_eq!(provider.layout_version.get(), 2);

        // Pre-Hide clicks minted at v1 must now fail as stale.
        let d_stale_win = provider.handle_invocation_frame(&ws_24h_v1).unwrap();
        assert!(matches!(
            decode_result_frame(&d_stale_win.reply).outcome(),
            Outcome::Failed(_)
        ));
        assert!(d_stale_win.broadcasts.is_empty());

        let d_stale_hide = provider.handle_invocation_frame(&ws_hide_host_v1).unwrap();
        assert!(matches!(
            decode_result_frame(&d_stale_hide.reply).outcome(),
            Outcome::Failed(_)
        ));
        assert!(d_stale_hide.broadcasts.is_empty());
        assert!(provider.layout().is_visible(WidgetId::Host));

        // Mint a click at v2, then ShowWidget bumps layout_version (v2 -> v3); v2 click must fail as stale.
        let v2 = provider.version();
        let cmd_1h_v2 = find_button_cmd(&provider.surface_document().root, "1h").unwrap();
        let ws_1h_v2 = make_ws_cmd(&provider.surface_key(), v2, cmd_1h_v2, vec![]);

        let cmd_show = find_button_cmd(&provider.surface_document().root, "Show").unwrap();
        let ws_show = make_ws_cmd(
            &provider.surface_key(),
            v2,
            cmd_show,
            vec!["traffic".to_string()],
        );
        let d_show = provider.handle_invocation_frame(&ws_show).unwrap();
        assert!(matches!(
            decode_result_frame(&d_show.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.version().get(), 3);
        assert_eq!(provider.layout_version.get(), 3);

        let d_stale_v2 = provider.handle_invocation_frame(&ws_1h_v2).unwrap();
        assert!(matches!(
            decode_result_frame(&d_stale_v2.reply).outcome(),
            Outcome::Failed(_)
        ));
        assert!(d_stale_v2.broadcasts.is_empty());
    }

    #[test]
    fn forge_filter_toggle_switches_view_without_bumping_layout_version() {
        let mut demo = DemoGenerator::new();
        let mut provider = DashboardProvider::new(demo.next_source(1_735_416_000)).unwrap();
        assert_eq!(provider.active_forge_filter(), ForgeFilterMode::Filtered);
        let v1 = provider.version();
        let layout_v1 = provider.layout_version;

        let filtered_snap = provider.snapshot();
        assert_eq!(filtered_snap.forge.filter_mode_label, "Filtered");
        assert_eq!(filtered_snap.forge.scraper_pct_kpi, "0%");
        assert!(filtered_snap.forge.anubis_summary.starts_with("Anubis "));

        // Mint a Raw toggle click and a prior-epoch 1h click at v1.
        let cmd_raw = find_card_button_cmd(
            &provider.surface_document().root,
            WidgetId::Forge.title(),
            "Raw",
        )
        .expect("Raw button in Forge card");
        let ws_raw_v1 = make_ws_cmd(&provider.surface_key(), v1, cmd_raw, vec![]);
        let cmd_1h = find_button_cmd(&provider.surface_document().root, "1h").unwrap();
        let ws_1h_v1 = make_ws_cmd(&provider.surface_key(), v1, cmd_1h, vec![]);

        // Toggle Filtered -> Raw: ForgeWidget rate/sparkline/repos switch, layout_version stays at 1.
        let d_raw = provider.handle_invocation_frame(&ws_raw_v1).unwrap();
        assert!(matches!(
            decode_result_frame(&d_raw.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.active_forge_filter(), ForgeFilterMode::Raw);
        assert_eq!(provider.version().get(), 2);
        assert_eq!(provider.layout_version, layout_v1);
        assert!(!d_raw.broadcasts.is_empty());
        assert!(matches!(
            ws::decode(&d_raw.broadcasts[0]).unwrap(),
            Frame::AdmitContract { schema_name, .. } if schema_name == SurfaceDocument::SCHEMA_NAME
        ));

        let raw_snap = provider.snapshot();
        assert_eq!(raw_snap.forge.filter_mode_label, "Raw");
        assert_ne!(raw_snap.forge.rpm_kpi, filtered_snap.forge.rpm_kpi);
        assert_ne!(raw_snap.forge.rpm_series, filtered_snap.forge.rpm_series);
        assert_ne!(raw_snap.forge.top_repos, filtered_snap.forge.top_repos);
        assert!(raw_snap.forge.is_scraper_heavy);

        // Prior-epoch 1h click minted at v1 still succeeds cleanly at v2!
        let d_1h = provider.handle_invocation_frame(&ws_1h_v1).unwrap();
        assert!(matches!(
            decode_result_frame(&d_1h.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.window(), TimeWindow::H1);
        assert_eq!(provider.layout_version, layout_v1);

        // Toggle Raw -> Filtered cleanly.
        let cmd_filtered = find_card_button_cmd(
            &provider.surface_document().root,
            WidgetId::Forge.title(),
            "Filtered",
        )
        .expect("Filtered button in Forge card");
        let ws_filtered = make_ws_cmd(&provider.surface_key(), provider.version(), cmd_filtered, vec![]);
        let d_filt = provider.handle_invocation_frame(&ws_filtered).unwrap();
        assert!(matches!(
            decode_result_frame(&d_filt.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.active_forge_filter(), ForgeFilterMode::Filtered);
        assert_eq!(provider.layout_version, layout_v1);
        assert_eq!(provider.snapshot().forge.scraper_pct_kpi, "0%");
    }

    #[test]
    fn inspector_open_switch_close_and_layout_version_discipline() {
        let mut demo = DemoGenerator::new();
        let mut provider = DashboardProvider::new(demo.next_source(1_735_416_000)).unwrap();
        assert_eq!(provider.active_inspector(), None);
        let v1 = provider.version();

        // Mint a pre-open background click at v1 to verify layout_version blocks it after overlay opens.
        let cmd_1h_v1 = find_button_cmd(&provider.surface_document().root, "1h").unwrap();
        let ws_1h_v1 = make_ws_cmd(&provider.surface_key(), v1, cmd_1h_v1, vec![]);

        // 1) Click Incidents pill -> opens overlay on Incidents tab and bumps layout_version.
        let cmd_inc = find_card_button_cmd(
            &provider.surface_document().root,
            WidgetId::Games.title(),
            "2 INCIDENTS \u{203A}",
        )
        .expect("2 INCIDENTS pill");
        let ws_inc = make_ws_cmd(&provider.surface_key(), v1, cmd_inc, vec![]);
        let d_open = provider.handle_invocation_frame(&ws_inc).unwrap();
        assert!(matches!(
            decode_result_frame(&d_open.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.active_inspector(), Some(InspectorTab::Incidents));
        assert_eq!(provider.version().get(), 2);
        assert_eq!(provider.layout_version.get(), 2);
        assert_eq!(provider.snapshot().inspector.active_tab, "incidents");
        assert_eq!(provider.snapshot().inspector.rows.len(), 2);
        assert!(
            provider
                .snapshot()
                .inspector
                .rows
                .iter()
                .any(|r| r.subject == "raven-muninn" && r.detail.contains("continuity-exhausted"))
        );

        // Pre-open click minted at v1 must now fail as stale.
        let d_stale = provider.handle_invocation_frame(&ws_1h_v1).unwrap();
        assert!(matches!(
            decode_result_frame(&d_stale.reply).outcome(),
            Outcome::Failed(_)
        ));

        // 2) SwitchInspectorTab -> updates state & tab highlight WITHOUT bumping layout_version.
        let v2 = provider.version();
        let cmd_failed_tab =
            find_button_cmd(&provider.surface_document().root, "Failed (1)").unwrap();
        let ws_failed_tab = make_ws_cmd(&provider.surface_key(), v2, cmd_failed_tab, vec![]);
        let d_switch = provider.handle_invocation_frame(&ws_failed_tab).unwrap();
        assert!(matches!(
            decode_result_frame(&d_switch.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.active_inspector(), Some(InspectorTab::Failed));
        assert_eq!(provider.version().get(), 3);
        assert_eq!(provider.layout_version.get(), 2);
        assert_eq!(provider.snapshot().inspector.rows[0].subject, "mind-self@void.service");

        // 3) CloseInspector -> closes overlay AND bumps layout_version.
        let cmd_close = find_button_cmd(&provider.surface_document().root, "Close").unwrap();
        let ws_close = make_ws_cmd(&provider.surface_key(), provider.version(), cmd_close, vec![]);
        let d_close = provider.handle_invocation_frame(&ws_close).unwrap();
        assert!(matches!(
            decode_result_frame(&d_close.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.active_inspector(), None);
        assert_eq!(provider.version().get(), 4);
        assert_eq!(provider.layout_version.get(), 4);
    }

    #[test]
    fn apply_source_unchanged_command_ids_accepts_prior_inspector_clicks() {
        let mut demo = DemoGenerator::new();
        let mut provider = DashboardProvider::new(demo.next_source(1_735_416_000)).unwrap();

        // Open Inspector on Alerts tab (v1 -> v2, layout_version = 2).
        let cmd_alerts = find_card_button_cmd(
            &provider.surface_document().root,
            WidgetId::Mind.title(),
            "1 ALERT \u{203A}",
        )
        .unwrap();
        let ws_open = make_ws_cmd(&provider.surface_key(), provider.version(), cmd_alerts, vec![]);
        let d_open = provider.handle_invocation_frame(&ws_open).unwrap();
        assert!(matches!(
            decode_result_frame(&d_open.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.version().get(), 2);
        assert_eq!(provider.layout_version.get(), 2);

        // Mint SwitchInspectorTab at v2 before a 2s telemetry tick bumps surface version (v2 -> v3).
        let v2 = provider.version();
        let cmd_inc_tab =
            find_button_cmd(&provider.surface_document().root, "Incidents (2)").unwrap();
        let ws_switch_v2 = make_ws_cmd(&provider.surface_key(), v2, cmd_inc_tab, vec![]);

        let tick1 = provider.apply_source(demo.next_source(1_735_416_002)).unwrap();
        assert!(!tick1.is_empty());
        assert_eq!(provider.version().get(), 3);
        assert_eq!(provider.layout_version.get(), 2);

        let d_switch = provider.handle_invocation_frame(&ws_switch_v2).unwrap();
        assert!(matches!(
            decode_result_frame(&d_switch.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.active_inspector(), Some(InspectorTab::Incidents));
        assert_eq!(provider.version().get(), 4);
        assert_eq!(provider.layout_version.get(), 2);

        // Mint CloseInspector at v4 before another 2s telemetry tick bumps surface version (v4 -> v5).
        let v4 = provider.version();
        let cmd_close = find_button_cmd(&provider.surface_document().root, "Close").unwrap();
        let ws_close_v4 = make_ws_cmd(&provider.surface_key(), v4, cmd_close, vec![]);

        let tick2 = provider.apply_source(demo.next_source(1_735_416_004)).unwrap();
        assert!(!tick2.is_empty());
        assert_eq!(provider.version().get(), 5);
        assert_eq!(provider.layout_version.get(), 2);

        let d_close = provider.handle_invocation_frame(&ws_close_v4).unwrap();
        assert!(matches!(
            decode_result_frame(&d_close.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.active_inspector(), None);
        assert_eq!(provider.version().get(), 6);
        assert_eq!(provider.layout_version.get(), 6);
    }

    #[test]
    fn apply_source_command_table_shift_bumps_layout_version_and_rejects_stale_hide() {
        let mut demo = DemoGenerator::new();
        let mut provider = DashboardProvider::new(demo.next_source(1_735_416_000)).unwrap();
        assert_eq!(provider.snapshot().inspector.alerts_count, 1);
        let v1 = provider.version();

        // Mint Mind's "Hide" click while "1 ALERT ›" is present (command IDs shifted if pill disappears).
        let cmd_hide_mind = find_card_button_cmd(
            &provider.surface_document().root,
            WidgetId::Mind.title(),
            "Hide",
        )
        .unwrap();
        let ws_hide_mind_v1 = make_ws_cmd(&provider.surface_key(), v1, cmd_hide_mind, vec![]);

        // 2s telemetry tick clears the Mind alert (alerts_count: 1 -> 0).
        let mut cleared = demo.next_source(1_735_416_002);
        cleared.failed_units.clear();
        cleared.failed_unit_details.clear();
        for u in &mut cleared.mind_units {
            if u.status == "failed" {
                u.status = "active".to_string();
            }
        }
        let frames = provider.apply_source(cleared).unwrap();
        assert!(!frames.is_empty());
        assert_eq!(provider.snapshot().inspector.alerts_count, 0);
        assert_eq!(provider.version().get(), 2);
        assert_eq!(provider.layout_version.get(), 2);

        // Mind's stale Hide click MUST be rejected rather than silently hiding Origins!
        let d_stale = provider.handle_invocation_frame(&ws_hide_mind_v1).unwrap();
        assert!(matches!(
            decode_result_frame(&d_stale.reply).outcome(),
            Outcome::Failed(_)
        ));
        assert!(d_stale.broadcasts.is_empty());
        assert!(provider.layout().is_visible(WidgetId::Mind));
        assert!(provider.layout().is_visible(WidgetId::Origins));
    }

    fn contains_overlay(node: &Node) -> bool {
        match node {
            Node::Overlay(_) => true,
            Node::Box(b) => b.children.iter().any(contains_overlay),
            Node::Button(b) => b.content.iter().any(contains_overlay),
            Node::Repeat(r) => contains_overlay(&r.template),
            _ => false,
        }
    }

    #[test]
    fn widget_mode_manifest_cards_window_switch_and_open_surface_modal() {
        use thing_contract::Effect;
        use thing_contract::widget::{
            WIDGET_MANIFEST_KEY, WIDGET_MANIFEST_SCHEMA, WidgetSpan, decode_widget_manifest,
            validate_widget_manifest,
        };

        let mut demo = DemoGenerator::new();
        let mut provider = WidgetModeProvider::new(demo.next_source(1_735_416_000)).unwrap();

        // 1) Manifest validates cleanly with exact canonical spans, order, and modal allowlist.
        validate_widget_manifest(PROVIDER_ID, WIDGET_MANIFEST_KEY, provider.manifest()).unwrap();
        assert_eq!(provider.manifest().provider_id, "yggdrasil.dash");
        assert_eq!(provider.manifest().display_name, "Yggdrasil");
        assert_eq!(
            provider.manifest().allowed_modal_keys,
            vec!["thing:surface:yggdrasil.dash.inspector".to_string()]
        );
        let summary: Vec<(&str, &str, WidgetSpan, i32)> = provider
            .manifest()
            .widgets
            .iter()
            .map(|w| (w.id.as_str(), w.surface_key.as_str(), w.span, w.order))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("traffic", "thing:surface:yggdrasil.dash.traffic", WidgetSpan::S2X2, 0),
                ("mind", "thing:surface:yggdrasil.dash.mind", WidgetSpan::S2X2, 1),
                ("origins", "thing:surface:yggdrasil.dash.origins", WidgetSpan::S1X2, 2),
                ("forge", "thing:surface:yggdrasil.dash.forge", WidgetSpan::S2X1, 3),
                ("games", "thing:surface:yggdrasil.dash.games", WidgetSpan::S2X1, 4),
                ("host", "thing:surface:yggdrasil.dash.host", WidgetSpan::S1X1, 5),
            ]
        );

        // 2) Initial handshake emits 25 frames:
        //    manifest (2) + 8 SchemaCatalog + 7 AdmitContract (6 cards + inspector) + 8 AdmitState, ZERO MountSurface!
        let frames = provider.snapshot_frames().unwrap();
        assert_eq!(frames.len(), 25);
        assert!(matches!(
            ws::decode(&frames[0]).unwrap(),
            Frame::SchemaCatalog { schema_name, .. } if schema_name == WIDGET_MANIFEST_SCHEMA
        ));
        match ws::decode(&frames[1]).unwrap() {
            Frame::AdmitState {
                provider_id,
                schema_name,
                record_key,
                payload,
            } => {
                assert_eq!(provider_id, PROVIDER_ID);
                assert_eq!(schema_name, WIDGET_MANIFEST_SCHEMA);
                assert_eq!(record_key, WIDGET_MANIFEST_KEY);
                let decoded = decode_widget_manifest(&payload).unwrap();
                validate_widget_manifest(&provider_id, &record_key, &decoded).unwrap();
            }
            other => panic!("expected manifest AdmitState, got {other:?}"),
        }
        assert!(
            frames
                .iter()
                .all(|f| !matches!(ws::decode(f).unwrap(), Frame::MountSurface { .. })),
            "widget mode must not emit MountSurface frames"
        );

        // 3) No per-card Hide buttons in widget mode; Inspector has ZERO OverlayNodes and NO Close button!
        for wid in WidgetId::ALL {
            let doc = provider.card_surface(wid).document();
            assert!(
                !contains_literal(&doc.root, "Hide"),
                "card {:?} must not contain Hide button in widget mode",
                wid.key()
            );
        }
        let insp_doc = provider.inspector_surface().document();
        assert!(
            !contains_overlay(&insp_doc.root),
            "widget inspector surface must contain ZERO Node::Overlay nodes"
        );
        assert!(
            !contains_literal(&insp_doc.root, "Close"),
            "widget inspector surface must not host Close button (Ansuz hosts scrim/close)"
        );

        // 4) Clicking 1h on Traffic card updates window across all 6 cards!
        let traffic_surface = provider.card_surface(WidgetId::Traffic);
        let cmd_1h = find_button_cmd(&traffic_surface.document().root, "1h").unwrap();
        let ws_1h = make_ws_cmd(
            &traffic_surface.surface_key(),
            traffic_surface.version(),
            cmd_1h,
            vec![],
        );
        let d_1h = provider.handle_invocation_frame(&ws_1h).unwrap();
        assert!(matches!(
            decode_result_frame(&d_1h.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.window(), TimeWindow::H1);
        let snap_1h = provider.snapshot();
        assert_eq!(snap_1h.meta.window, "1h");
        assert!(snap_1h.traffic.headline.contains("(1h)"));
        assert!(snap_1h.forge.headline.contains("(1h)"));
        assert!(snap_1h.mind.released_kpi.contains("(1h)"));

        // 5) Clicking "2 INCIDENTS ›" on Games card returns OpenSurface("thing:surface:yggdrasil.dash.inspector")
        //    and sets inspector.active_tab == "incidents".
        let games_surface = provider.card_surface(WidgetId::Games);
        let cmd_inc = find_button_cmd(&games_surface.document().root, "2 INCIDENTS \u{203A}").unwrap();
        let ws_inc = make_ws_cmd(
            &games_surface.surface_key(),
            games_surface.version(),
            cmd_inc,
            vec![],
        );
        let d_inc = provider.handle_invocation_frame(&ws_inc).unwrap();
        let res_inc = decode_result_frame(&d_inc.reply);
        match res_inc.outcome() {
            Outcome::Completed(c) => {
                assert_eq!(
                    c.effect,
                    Some(Effect::OpenSurface(thing_contract::OpenSurfaceEffect {
                        key: "thing:surface:yggdrasil.dash.inspector".to_string(),
                    }))
                );
            }
            other => panic!("expected Completed with OpenSurface effect, got {other:?}"),
        }
        assert_eq!(provider.active_inspector(), Some(InspectorTab::Incidents));
        assert_eq!(provider.snapshot().inspector.active_tab, "incidents");

        // 6) Clicking "Failed (1)" inside the inspector surface switches tab cleanly.
        let insp_surface = provider.inspector_surface();
        let cmd_failed = find_button_cmd(&insp_surface.document().root, "Failed (1)").unwrap();
        let ws_failed = make_ws_cmd(
            &insp_surface.surface_key(),
            insp_surface.version(),
            cmd_failed,
            vec![],
        );
        let d_failed = provider.handle_invocation_frame(&ws_failed).unwrap();
        assert!(matches!(
            decode_result_frame(&d_failed.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.active_inspector(), Some(InspectorTab::Failed));
        assert_eq!(provider.snapshot().inspector.active_tab, "failed");
    }
}
