//! Single authoritative state & frame emitter (`DashboardProvider` & `WidgetModeProvider`).
//!
//! Owns `TimeWindow`, `LayoutState`, `StructuralSurface` version tracking, latest
//! `TelemetrySource`, and serialized record byte cache for diff-only `0x03 AdmitState` broadcasts.

use std::collections::HashMap;

use anyhow::{Result, bail};
use chrono::Utc;
use cultcache_rs::DatabaseEntry;
use thing_contract::wire::ws::{self, Frame};
use thing_contract::{
    CommandResult, Seq, SurfaceDocument, Version, WidgetManifest, WidgetSpan, wire,
};

use crate::PROVIDER_ID;
use crate::collect::TelemetrySource;
use crate::model::{
    DashboardMeta, DashboardSnapshot, ForgeFilterMode, ForgeWidget, GamesWidget, HostWidget,
    InspectorState, InspectorTab, KEY_FORGE, KEY_GAMES, KEY_HOST, KEY_INSPECTOR, KEY_META,
    KEY_MIND, KEY_ORIGINS, KEY_TRAFFIC, LayoutState, MindWidget, OriginsWidget, TimeWindow,
    TrafficWidget, WidgetId,
};
use crate::surface::{
    DashCtx, StructuralKey, build_surface, build_widget_card_surface,
    build_widget_inspector_surface, dispatch_command,
};

#[derive(Clone, Debug)]
pub struct InvocationDispatch {
    pub reply: Vec<u8>,
    pub broadcasts: Vec<Vec<u8>>,
}

struct StructuralSurface {
    doc: SurfaceDocument,
    layout_version: Version,
    structural_key: StructuralKey,
}

impl StructuralSurface {
    fn new(doc: SurfaceDocument, structural_key: StructuralKey) -> Self {
        let layout_version = doc.version;
        Self {
            doc,
            layout_version,
            structural_key,
        }
    }

    fn accepts_version(&self, v: Version) -> bool {
        v >= self.layout_version && v <= self.doc.version
    }

    fn replace_if_changed(
        &mut self,
        next_key: StructuralKey,
        structural_layout_bumped: bool,
        build: impl FnOnce(Version) -> SurfaceDocument,
    ) -> Option<&SurfaceDocument> {
        if !structural_layout_bumped && next_key == self.structural_key {
            return None;
        }
        let next_ver = Version::try_new(self.doc.version.get() + 1).expect("version >= 1");
        let next_doc = build(next_ver);
        let commands_shifted = !command_ids_match(&self.doc, &next_doc);
        self.doc = next_doc;
        self.structural_key = next_key;
        if structural_layout_bumped || commands_shifted {
            self.layout_version = next_ver;
        }
        Some(&self.doc)
    }
}

pub struct DashboardProvider {
    ctx: DashCtx,
    surface: StructuralSurface,
    source: TelemetrySource,
    state_cache: HashMap<&'static str, Vec<u8>>,
}

impl DashboardProvider {
    pub fn new(initial_source: TelemetrySource) -> Result<Self> {
        let layout = LayoutState::default();
        let ctx = DashCtx::new(TimeWindow::M5, layout.clone());
        let version = Version::try_new(1).map_err(|e| anyhow::anyhow!("{e}"))?;
        let initial_snap = initial_source.project(
            TimeWindow::M5,
            &layout,
            ForgeFilterMode::Filtered,
            InspectorTab::Alerts,
        );
        let key = StructuralKey::for_main(&ctx);
        let doc = build_surface(version, &key);
        let surface = StructuralSurface::new(doc, key);
        let mut provider = Self {
            ctx,
            surface,
            source: initial_source,
            state_cache: HashMap::new(),
        };
        let _ = diff_snapshot_records(&mut provider.state_cache, &initial_snap)?;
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
        self.surface.doc.version
    }

    pub fn surface_key(&self) -> String {
        self.surface.doc.record_key()
    }

    pub fn surface_document(&self) -> &SurfaceDocument {
        &self.surface.doc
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
            out.push(ws::encode(&Frame::SchemaCatalog {
                schema_name: schema_name.to_string(),
                members,
            })?);
        }

        out.push(encode_surface_contract_frame(&self.surface.doc)?);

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
            surface_key: self.surface.doc.record_key(),
        })?);

        Ok(out)
    }

    /// Updates telemetry source and returns `AdmitContract` (ONLY when sparkline polyline
    /// geometry changed) plus changed `0x03 AdmitState` frames.
    pub fn apply_source(&mut self, source: TelemetrySource) -> Result<Vec<Vec<u8>>> {
        self.source = source;
        let snap = self.snapshot();
        let next_key = StructuralKey::for_main(&self.ctx);
        let mut frames = Vec::new();
        if let Some(doc) = self
            .surface
            .replace_if_changed(next_key.clone(), false, |ver| build_surface(ver, &next_key))
        {
            frames.push(encode_surface_contract_frame(doc)?);
        }
        frames.extend(diff_snapshot_records(&mut self.state_cache, &snap)?);
        Ok(frames)
    }

    /// Handles an inbound `0x10 CommandInvocation` frame. Produces the `CommandResult` reply
    /// followed by any structural `AdmitContract` and changed `AdmitState` broadcast frames.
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
                Seq::first(),
                format!("provider mismatch: expected {PROVIDER_ID:?}, got {provider_id:?}"),
            );
            return Ok(InvocationDispatch {
                reply: encode_result_contract_frame(&res)?,
                broadcasts: Vec::new(),
            });
        }
        if invocation.surface_key != self.surface.doc.record_key() {
            let res = CommandResult::failed(
                &invocation,
                Seq::first(),
                format!("unknown surface key {:?}", invocation.surface_key),
            );
            return Ok(InvocationDispatch {
                reply: encode_result_contract_frame(&res)?,
                broadcasts: Vec::new(),
            });
        }
        if !self.surface.accepts_version(invocation.surface_version) {
            let res = CommandResult::failed(
                &invocation,
                Seq::first(),
                format!(
                    "stale surface_version {} (valid {}..={})",
                    invocation.surface_version.get(),
                    self.surface.layout_version.get(),
                    self.surface.doc.version.get(),
                ),
            );
            return Ok(InvocationDispatch {
                reply: encode_result_contract_frame(&res)?,
                broadcasts: Vec::new(),
            });
        }

        self.ctx.clear_flags();
        let result = dispatch_command(&mut self.ctx, &invocation);
        let reply = encode_result_contract_frame(&result)?;

        let mut broadcasts = Vec::new();
        if self.ctx.needs_rebuild
            || self.ctx.window_changed
            || self.ctx.forge_filter_changed
            || self.ctx.inspector_changed
        {
            let snap = self.snapshot();
            let next_key = StructuralKey::for_main(&self.ctx);
            if let Some(doc) = self.surface.replace_if_changed(
                next_key.clone(),
                self.ctx.needs_rebuild,
                |ver| build_surface(ver, &next_key),
            ) {
                broadcasts.push(encode_surface_contract_frame(doc)?);
            }
            broadcasts.extend(diff_snapshot_records(&mut self.state_cache, &snap)?);
        }
        self.ctx.clear_flags();

        Ok(InvocationDispatch { reply, broadcasts })
    }
}

/// Multi-card `/ws?mode=widgets` provider publishing a [`WidgetManifest`] at `"thing:widgets"`,
/// 6 individual card [`SurfaceDocument`]s, and a promoted modal `inspector` surface.
pub struct WidgetModeProvider {
    ctx: DashCtx,
    cards: Vec<(WidgetId, StructuralSurface)>,
    inspector: StructuralSurface,
    manifest: WidgetManifest,
    source: TelemetrySource,
    state_cache: HashMap<&'static str, Vec<u8>>,
}

impl WidgetModeProvider {
    pub fn new(initial_source: TelemetrySource) -> Result<Self> {
        let ctx = DashCtx::new_widget_mode(TimeWindow::M5);
        let version = Version::try_new(1).map_err(|e| anyhow::anyhow!("{e}"))?;
        let initial_snap = initial_source.project(
            TimeWindow::M5,
            &ctx.layout,
            ForgeFilterMode::Filtered,
            InspectorTab::Alerts,
        );

        let mut cards = Vec::with_capacity(WidgetId::ALL.len());
        let mut manifest = WidgetManifest::new(PROVIDER_ID, "Yggdrasil");
        for widget_id in WidgetId::ALL {
            let card_key = StructuralKey::for_card();
            let doc = build_widget_card_surface(widget_id, version);
            let span = widget_id.canonical_span();
            let widget_span = WidgetSpan::new(i32::from(span.cols()), i32::from(span.rows()))
                .map_err(|e| anyhow::anyhow!(e))?;
            manifest = manifest
                .add_card(&doc, widget_span)
                .map_err(|e| anyhow::anyhow!(e))?;
            cards.push((widget_id, StructuralSurface::new(doc, card_key)));
        }

        let insp_key = StructuralKey::for_inspector();
        let insp_doc = build_widget_inspector_surface(version);
        manifest = manifest
            .allow_modal(&insp_doc)
            .map_err(|e| anyhow::anyhow!(e))?;
        let inspector = StructuralSurface::new(insp_doc, insp_key);

        let mut state_cache = HashMap::new();
        let _ = diff_snapshot_records(&mut state_cache, &initial_snap)?;

        Ok(Self {
            ctx,
            cards,
            inspector,
            manifest,
            source: initial_source,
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

    pub fn card_surface(&self, id: WidgetId) -> &SurfaceDocument {
        &self
            .cards
            .iter()
            .find(|(wid, _)| *wid == id)
            .expect("all 6 WidgetId surfaces exist")
            .1
            .doc
    }

    pub fn inspector_surface(&self) -> &SurfaceDocument {
        &self.inspector.doc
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

        for (_, surface) in &self.cards {
            out.push(encode_surface_contract_frame(&surface.doc)?);
        }
        out.push(encode_surface_contract_frame(&self.inspector.doc)?);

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
                Seq::first(),
                format!("provider mismatch: expected {PROVIDER_ID:?}, got {provider_id:?}"),
            );
            return Ok(InvocationDispatch {
                reply: encode_result_contract_frame(&res)?,
                broadcasts: Vec::new(),
            });
        }

        let target_surface = self
            .cards
            .iter()
            .find(|(_, s)| s.doc.record_key() == invocation.surface_key)
            .map(|(_, s)| s)
            .or_else(|| {
                (self.inspector.doc.record_key() == invocation.surface_key)
                    .then_some(&self.inspector)
            });

        let Some(surface) = target_surface else {
            let res = CommandResult::failed(
                &invocation,
                Seq::first(),
                format!("unknown surface key {:?}", invocation.surface_key),
            );
            return Ok(InvocationDispatch {
                reply: encode_result_contract_frame(&res)?,
                broadcasts: Vec::new(),
            });
        };

        if !surface.accepts_version(invocation.surface_version) {
            let res = CommandResult::failed(
                &invocation,
                Seq::first(),
                format!(
                    "stale surface_version {} (valid {}..={})",
                    invocation.surface_version.get(),
                    surface.layout_version.get(),
                    surface.doc.version.get(),
                ),
            );
            return Ok(InvocationDispatch {
                reply: encode_result_contract_frame(&res)?,
                broadcasts: Vec::new(),
            });
        }

        self.ctx.clear_flags();
        let result = dispatch_command(&mut self.ctx, &invocation);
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

        for (id, surface) in &mut self.cards {
            let next_key = StructuralKey::for_card();
            if let Some(doc) = surface.replace_if_changed(next_key, false, |ver| {
                build_widget_card_surface(*id, ver)
            }) {
                out.push(encode_surface_contract_frame(doc)?);
            }
        }

        let next_insp_key = StructuralKey::for_inspector();
        if let Some(doc) = self
            .inspector
            .replace_if_changed(next_insp_key, false, build_widget_inspector_surface)
        {
            out.push(encode_surface_contract_frame(doc)?);
        }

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

fn encode_snapshot_records(
    snap: &DashboardSnapshot,
) -> Result<[(&'static str, &'static str, Vec<u8>); 8]> {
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
    use crate::surface::{
        CMD_FORGE_FILTER, CMD_HIDE_WIDGET, CMD_INSPECTOR_CLOSE, CMD_OPEN_INSPECTOR, CMD_SET_TAB,
        CMD_SHOW_WIDGETS, CMD_WINDOW,
    };
    use thing_contract::{
        CommandInvocation, CommandRef, EMPTY_PAYLOAD_SCHEMA, Node, Outcome, RecordPayload,
        ValString,
    };

    fn contains_literal(node: &Node, text: &str) -> bool {
        match node {
            Node::Text(t) => matches!(&t.content, ValString::Const(c) if c.value == text),
            Node::Box(b) => b.children.iter().any(|c| contains_literal(c, text)),
            Node::Button(b) => b.content.iter().any(|c| contains_literal(c, text)),
            Node::Repeat(r) => contains_literal(&r.template, text),
            Node::Overlay(o) => o.children.iter().any(|c| contains_literal(c, text)),
            _ => false,
        }
    }

    fn find_button_cmd(node: &Node, wanted_label: &str) -> Option<(String, Option<String>)> {
        match node {
            Node::Button(b) => {
                if contains_literal(node, wanted_label) {
                    if let CommandRef::Id(id_ref) = &b.on_activate {
                        let arg = match &b.arg {
                            Some(ValString::Const(c)) => Some(c.value.clone()),
                            _ => None,
                        };
                        return Some((id_ref.id.clone(), arg));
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

    fn find_card_button_cmd(
        node: &Node,
        card_title: &str,
        wanted_label: &str,
    ) -> Option<(String, Option<String>)> {
        match node {
            Node::Box(b) => {
                if b.style.display == thing_contract::Display::Grid
                    && b.style.grid_columns.len() == 5
                {
                    return b
                        .children
                        .iter()
                        .find(|c| contains_literal(c, card_title))
                        .and_then(|card| find_button_cmd(card, wanted_label));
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
        command: impl Into<String>,
        arg: Option<&str>,
        items: Vec<String>,
    ) -> Vec<u8> {
        let inv = CommandInvocation {
            invocation_id: "00000000-0000-4000-8000-000000000042".to_string(),
            surface_key: surface_key.to_string(),
            surface_version: version,
            command: command.into(),
            payload: RecordPayload {
                schema: EMPTY_PAYLOAD_SCHEMA.to_string(),
                bytes: vec![0x90],
            },
            captured: Vec::new(),
            client: "test.provider".to_string(),
            issued_at: "2026-12-28T20:00:00Z".to_string(),
            delegation: None,
            source: "src".to_string(),
            items,
            arg: arg.map(str::to_string),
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

        // 1) Window switch (5m -> 1h) updates active window + vector sparklines with ZERO 0x02 surface rebuilds.
        let (cmd_1h, arg_1h) = find_button_cmd(&provider.surface_document().root, "1h").unwrap();
        assert_eq!(cmd_1h, CMD_WINDOW);
        assert_eq!(arg_1h.as_deref(), Some("1h"));
        let ws_1h = make_ws_cmd(&provider.surface_key(), provider.version(), cmd_1h, arg_1h.as_deref(), vec![]);
        let d_1h = provider.handle_invocation_frame(&ws_1h).unwrap();
        assert!(matches!(decode_result_frame(&d_1h.reply).outcome(), Outcome::Completed(_)));
        assert_eq!(provider.version().get(), 1);
        assert_eq!(provider.window(), TimeWindow::H1);
        assert!(!d_1h.broadcasts.is_empty());
        assert!(
            d_1h.broadcasts
                .iter()
                .all(|b| matches!(ws::decode(b).unwrap(), Frame::AdmitState { .. })),
            "window switch must emit ONLY 0x03 AdmitState and ZERO 0x02 AdmitContract"
        );

        // 2) Stale surface_version is rejected with FailedOutcome.
        let (cmd_24h, arg_24h) = find_button_cmd(&provider.surface_document().root, "24h").unwrap();
        assert_eq!(cmd_24h, CMD_WINDOW);
        assert_eq!(arg_24h.as_deref(), Some("24h"));
        let stale_ws = make_ws_cmd(
            &provider.surface_key(),
            Version::try_new(99).unwrap(),
            cmd_24h,
            arg_24h.as_deref(),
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

        // 4) Hide Traffic -> version 2 + hidden_widgets contains "traffic"
        let (cmd_hide, arg_hide) = find_card_button_cmd(
            &provider.surface_document().root,
            WidgetId::Traffic.title(),
            "Hide",
        )
        .unwrap();
        assert_eq!(cmd_hide, CMD_HIDE_WIDGET);
        assert_eq!(arg_hide.as_deref(), Some("traffic"));
        let ws_hide = make_ws_cmd(&provider.surface_key(), provider.version(), cmd_hide, arg_hide.as_deref(), vec![]);
        let d_hide = provider.handle_invocation_frame(&ws_hide).unwrap();
        assert!(matches!(decode_result_frame(&d_hide.reply).outcome(), Outcome::Completed(_)));
        assert_eq!(provider.version().get(), 2);
        assert!(!provider.layout().is_visible(WidgetId::Traffic));
        assert!(matches!(
            ws::decode(&d_hide.broadcasts[0]).unwrap(),
            Frame::AdmitContract { schema_name, .. } if schema_name == SurfaceDocument::SCHEMA_NAME
        ));

        // 5) Show Traffic via Repeat "Show" button with arg="traffic" -> version 3
        let (cmd_show, _) = find_button_cmd(&provider.surface_document().root, "Show").unwrap();
        assert_eq!(cmd_show, CMD_SHOW_WIDGETS);
        let ws_show = make_ws_cmd(
            &provider.surface_key(),
            provider.version(),
            cmd_show,
            Some("traffic"),
            vec![],
        );
        let d_show = provider.handle_invocation_frame(&ws_show).unwrap();
        assert!(matches!(decode_result_frame(&d_show.reply).outcome(), Outcome::Completed(_)));
        assert_eq!(provider.version().get(), 3);
        assert!(provider.layout().is_visible(WidgetId::Traffic));

        // 6) Diff-only apply_source: updated source emits changed frames, identical source emits 0.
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
    fn zero_contract_rebuilds_on_pure_telemetry_ticks_standard_and_widget_modes() {
        let mut demo = DemoGenerator::new();
        let base_src = demo.next_source(1_735_416_000);

        let mut std_provider = DashboardProvider::new(base_src.clone()).unwrap();
        let mut wid_provider = WidgetModeProvider::new(base_src.clone()).unwrap();
        assert_eq!(std_provider.version().get(), 1);
        for wid in WidgetId::ALL {
            assert_eq!(wid_provider.card_surface(wid).version.get(), 1);
        }
        assert_eq!(wid_provider.inspector_surface().version.get(), 1);

        // Construct a telemetry tick where ONLY reactive telemetry changes:
        // - human_pct / bot_pct (via traffic 5m bucket counts, keeping rpm_series identical!)
        // - ram_pct / ram_bar / ram_kpi / ram_arc_end_rad / ram_color_*
        // - disk_pct / disk_bar / disk_kpi / disk_arc_end_rad / disk_color_* (75..90 amber -> >=90 crimson)
        // - alert / incident / failed pill booleans & counts (1 -> 0 -> 2)
        // - text readouts (uptime, hostname, qdrant summary, etc.)
        // while keeping traffic.rpm_series, forge.rpm_series, host.load_series, window, filter, layout unchanged!
        let mut tick1 = base_src.clone();
        tick1.ram_pct = 82.4;
        tick1.ram_bar = "82%".to_string();
        tick1.ram_kpi = "51.9/63G".to_string();
        tick1.disk_pct = 93.7;
        tick1.disk_bar = "94%".to_string();
        tick1.disk_kpi = "431/460G".to_string();
        tick1.failed_units.clear();
        tick1.failed_unit_details.clear();
        tick1.host_status = "live".to_string();
        tick1.incidents.clear();
        tick1.incidents_count = 0;
        tick1.traffic.m5.human_requests = 85;
        tick1.traffic.m5.bot_requests = 15;
        tick1.traffic.m5.total_requests = 100;
        tick1.qdrant_summary = "Qdrant: 6 collections (green)".to_string();

        let std_frames_1 = std_provider.apply_source(tick1.clone()).unwrap();
        assert!(!std_frames_1.is_empty());
        assert!(
            std_frames_1
                .iter()
                .all(|f| matches!(ws::decode(f).unwrap(), Frame::AdmitState { .. })),
            "pure telemetry tick MUST emit ONLY 0x03 AdmitState and ZERO 0x02 AdmitContract"
        );
        assert_eq!(std_provider.version().get(), 1);
        let snap1 = std_provider.snapshot();
        assert!((snap1.traffic.human_pct - 85.0).abs() < 1e-6);
        assert!((snap1.host.ram_pct - 82.4).abs() < 1e-6);
        assert!((snap1.host.disk_pct - 93.7).abs() < 1e-6);
        assert_eq!(snap1.host.failed_count, 0);
        assert!(!snap1.mind.has_alert);
        assert!(!snap1.games.has_incidents);

        let wid_frames_1 = wid_provider.apply_source(tick1).unwrap();
        assert!(!wid_frames_1.is_empty());
        assert!(
            wid_frames_1
                .iter()
                .all(|f| matches!(ws::decode(f).unwrap(), Frame::AdmitState { .. })),
            "widget mode pure telemetry tick MUST emit ONLY 0x03 AdmitState and ZERO 0x02 AdmitContract"
        );
        for wid in WidgetId::ALL {
            assert_eq!(wid_provider.card_surface(wid).version.get(), 1);
        }
        assert_eq!(wid_provider.inspector_surface().version.get(), 1);

        // Even while the inspector is open, changing counts/rows (without tab switch) emits ZERO 0x02!
        let ws_open = make_ws_cmd(
            &std_provider.surface_key(),
            std_provider.version(),
            CMD_OPEN_INSPECTOR,
            Some("alerts"),
            vec![],
        );
        let _ = std_provider.handle_invocation_frame(&ws_open).unwrap();
        assert_eq!(std_provider.version().get(), 2);

        let std_frames_2 = std_provider.apply_source(base_src).unwrap();
        assert!(!std_frames_2.is_empty());
        assert!(
            std_frames_2
                .iter()
                .all(|f| matches!(ws::decode(f).unwrap(), Frame::AdmitState { .. })),
            "clearing/restoring alert/incident/failed pills while inspector open must emit ZERO 0x02"
        );
        assert_eq!(std_provider.version().get(), 2);
    }

    #[test]
    fn sparkline_samples_change_emits_zero_contract_rebuilds() {
        let mut demo = DemoGenerator::new();
        let base_src = demo.next_source(1_735_416_000);
        let mut std_provider = DashboardProvider::new(base_src.clone()).unwrap();
        let mut wid_provider = WidgetModeProvider::new(base_src.clone()).unwrap();

        let mut spark_src = base_src;
        spark_src.traffic.m5.rpm_series.push(123.0);
        spark_src.traffic.m5.forge_rpm_series.push(45.0);
        spark_src.load_series.push(1.42);

        let std_frames = std_provider.apply_source(spark_src.clone()).unwrap();
        assert!(!std_frames.is_empty());
        assert!(
            std_frames
                .iter()
                .all(|b| matches!(ws::decode(b).unwrap(), Frame::AdmitState { .. })),
            "sparkline sample updates in DashboardProvider must emit ONLY 0x03 AdmitState and ZERO 0x02 AdmitContract"
        );
        assert_eq!(std_provider.version().get(), 1);

        let wid_frames = wid_provider.apply_source(spark_src).unwrap();
        assert!(!wid_frames.is_empty());
        assert!(
            wid_frames
                .iter()
                .all(|b| matches!(ws::decode(b).unwrap(), Frame::AdmitState { .. })),
            "sparkline sample updates in WidgetModeProvider must emit ONLY 0x03 AdmitState and ZERO 0x02 AdmitContract"
        );
        for wid in WidgetId::ALL {
            assert_eq!(wid_provider.card_surface(wid).version.get(), 1);
        }
    }

    #[test]
    fn telemetry_version_bump_does_not_reject_prior_layout_clicks() {
        let mut demo = DemoGenerator::new();
        let mut provider = DashboardProvider::new(demo.next_source(1_735_416_000)).unwrap();
        let v1 = provider.version();
        assert_eq!(v1.get(), 1);
        assert_eq!(provider.surface.layout_version.get(), 1);

        // Mint clicks at v1.
        let ws_1h_v1 = make_ws_cmd(&provider.surface_key(), v1, CMD_WINDOW, Some("1h"), vec![]);
        let ws_forge_raw_v1 = make_ws_cmd(&provider.surface_key(), v1, CMD_FORGE_FILTER, Some("Raw"), vec![]);
        let ws_hide_v1 = make_ws_cmd(&provider.surface_key(), v1, CMD_HIDE_WIDGET, Some("traffic"), vec![]);

        // Sparkline-changing apply_source emits ZERO 0x02 rebuilds (version stays 1).
        let mut s2 = demo.next_source(1_735_416_002);
        s2.load_series.push(0.95);
        let frames = provider.apply_source(s2).unwrap();
        assert!(!frames.is_empty());
        assert!(
            frames
                .iter()
                .all(|b| matches!(ws::decode(b).unwrap(), Frame::AdmitState { .. }))
        );
        assert_eq!(provider.version().get(), 1);
        assert_eq!(provider.surface.layout_version.get(), 1);

        // SwitchWindow minted at v1 emits ONLY 0x03 AdmitState (version stays 1, layout_version stays 1).
        let d_1h = provider.handle_invocation_frame(&ws_1h_v1).unwrap();
        assert!(matches!(
            decode_result_frame(&d_1h.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.window(), TimeWindow::H1);
        assert_eq!(provider.version().get(), 1);
        assert_eq!(provider.surface.layout_version.get(), 1);
        assert!(
            d_1h.broadcasts
                .iter()
                .all(|b| matches!(ws::decode(b).unwrap(), Frame::AdmitState { .. }))
        );

        // Forge filter toggle minted at v1 emits ONLY 0x03 AdmitState (version stays 1, layout_version stays 1).
        let d_raw = provider.handle_invocation_frame(&ws_forge_raw_v1).unwrap();
        assert!(matches!(
            decode_result_frame(&d_raw.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.active_forge_filter(), ForgeFilterMode::Raw);
        assert_eq!(provider.version().get(), 1);
        assert_eq!(provider.surface.layout_version.get(), 1);
        assert!(
            d_raw
                .broadcasts
                .iter()
                .all(|b| matches!(ws::decode(b).unwrap(), Frame::AdmitState { .. }))
        );

        // HideWidget minted at v1 still succeeds and bumps layout_version!
        let d_hide = provider.handle_invocation_frame(&ws_hide_v1).unwrap();
        assert!(matches!(
            decode_result_frame(&d_hide.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert!(!provider.layout().is_visible(WidgetId::Traffic));
        assert_eq!(provider.version().get(), 2);
        assert_eq!(provider.surface.layout_version.get(), 2);
    }

    #[test]
    fn layout_version_bump_rejects_stale_clicks() {
        let mut demo = DemoGenerator::new();
        let mut provider = DashboardProvider::new(demo.next_source(1_735_416_000)).unwrap();
        let v1 = provider.version();

        // Mint clicks at v1.
        let ws_24h_v1 = make_ws_cmd(&provider.surface_key(), v1, CMD_WINDOW, Some("24h"), vec![]);
        let ws_hide_host_v1 = make_ws_cmd(&provider.surface_key(), v1, CMD_HIDE_WIDGET, Some("host"), vec![]);

        // Structural HideWidget bumps both surface.version() and layout_version (v1 -> v2).
        let ws_hide_traffic =
            make_ws_cmd(&provider.surface_key(), v1, CMD_HIDE_WIDGET, Some("traffic"), vec![]);
        let d_hide = provider.handle_invocation_frame(&ws_hide_traffic).unwrap();
        assert!(matches!(
            decode_result_frame(&d_hide.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.version().get(), 2);
        assert_eq!(provider.surface.layout_version.get(), 2);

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
        let ws_1h_v2 = make_ws_cmd(&provider.surface_key(), v2, CMD_WINDOW, Some("1h"), vec![]);
        let ws_show = make_ws_cmd(
            &provider.surface_key(),
            v2,
            CMD_SHOW_WIDGETS,
            Some("traffic"),
            vec![],
        );
        let d_show = provider.handle_invocation_frame(&ws_show).unwrap();
        assert!(matches!(
            decode_result_frame(&d_show.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.version().get(), 3);
        assert_eq!(provider.surface.layout_version.get(), 3);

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
        let layout_v1 = provider.surface.layout_version;

        let filtered_snap = provider.snapshot();
        assert_eq!(filtered_snap.forge.filter_mode_label, "Filtered");
        assert_eq!(filtered_snap.forge.scraper_pct_kpi, "0%");
        assert!(filtered_snap.forge.anubis_summary.starts_with("Anubis "));

        let (cmd_raw, arg_raw) = find_card_button_cmd(
            &provider.surface_document().root,
            WidgetId::Forge.title(),
            "Raw",
        )
        .expect("Raw button in Forge card");
        assert_eq!(cmd_raw, CMD_FORGE_FILTER);
        assert_eq!(arg_raw.as_deref(), Some("Raw"));
        let ws_raw_v1 = make_ws_cmd(&provider.surface_key(), v1, cmd_raw, arg_raw.as_deref(), vec![]);
        let ws_1h_v1 = make_ws_cmd(&provider.surface_key(), v1, CMD_WINDOW, Some("1h"), vec![]);

        let d_raw = provider.handle_invocation_frame(&ws_raw_v1).unwrap();
        assert!(matches!(
            decode_result_frame(&d_raw.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.active_forge_filter(), ForgeFilterMode::Raw);
        assert_eq!(provider.version(), v1);
        assert_eq!(provider.surface.layout_version, layout_v1);
        assert!(!d_raw.broadcasts.is_empty());
        assert!(
            d_raw
                .broadcasts
                .iter()
                .all(|b| matches!(ws::decode(b).unwrap(), Frame::AdmitState { .. })),
            "forge_filter toggle must emit ONLY 0x03 AdmitState and ZERO 0x02 AdmitContract"
        );

        let raw_snap = provider.snapshot();
        assert_eq!(raw_snap.forge.filter_mode_label, "Raw");
        assert_ne!(raw_snap.forge.rpm_kpi, filtered_snap.forge.rpm_kpi);
        assert_ne!(raw_snap.forge.rpm_series, filtered_snap.forge.rpm_series);
        assert_ne!(raw_snap.forge.top_repos, filtered_snap.forge.top_repos);
        assert!(raw_snap.forge.is_scraper_heavy);

        // Prior-epoch 1h click minted at v1 still succeeds cleanly at v2.
        let d_1h = provider.handle_invocation_frame(&ws_1h_v1).unwrap();
        assert!(matches!(
            decode_result_frame(&d_1h.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.window(), TimeWindow::H1);
        assert_eq!(provider.surface.layout_version, layout_v1);

        // Toggle Raw -> Filtered cleanly.
        let (cmd_filtered, arg_filtered) = find_card_button_cmd(
            &provider.surface_document().root,
            WidgetId::Forge.title(),
            "Filtered",
        )
        .expect("Filtered button in Forge card");
        assert_eq!(cmd_filtered, CMD_FORGE_FILTER);
        assert_eq!(arg_filtered.as_deref(), Some("Filtered"));
        let ws_filtered =
            make_ws_cmd(&provider.surface_key(), provider.version(), cmd_filtered, arg_filtered.as_deref(), vec![]);
        let d_filt = provider.handle_invocation_frame(&ws_filtered).unwrap();
        assert!(matches!(
            decode_result_frame(&d_filt.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.active_forge_filter(), ForgeFilterMode::Filtered);
        assert_eq!(provider.surface.layout_version, layout_v1);
        assert_eq!(provider.snapshot().forge.scraper_pct_kpi, "0%");
    }

    #[test]
    fn inspector_open_switch_close_and_layout_version_discipline() {
        let mut demo = DemoGenerator::new();
        let mut provider = DashboardProvider::new(demo.next_source(1_735_416_000)).unwrap();
        assert_eq!(provider.active_inspector(), None);
        let v1 = provider.version();

        let ws_1h_v1 = make_ws_cmd(&provider.surface_key(), v1, CMD_WINDOW, Some("1h"), vec![]);

        // 1) Click Incidents pill -> opens overlay on Incidents tab and bumps layout_version.
        let ws_inc = make_ws_cmd(&provider.surface_key(), v1, CMD_OPEN_INSPECTOR, Some("incidents"), vec![]);
        let d_open = provider.handle_invocation_frame(&ws_inc).unwrap();
        assert!(matches!(
            decode_result_frame(&d_open.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.active_inspector(), Some(InspectorTab::Incidents));
        assert_eq!(provider.version().get(), 2);
        assert_eq!(provider.surface.layout_version.get(), 2);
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

        // 2) SwitchInspectorTab -> updates state & :selected tab WITHOUT any 0x02 surface rebuild.
        let v2 = provider.version();
        let ws_failed_tab = make_ws_cmd(&provider.surface_key(), v2, CMD_SET_TAB, Some("failed"), vec![]);
        let d_switch = provider.handle_invocation_frame(&ws_failed_tab).unwrap();
        assert!(matches!(
            decode_result_frame(&d_switch.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.active_inspector(), Some(InspectorTab::Failed));
        assert_eq!(provider.version().get(), 2);
        assert_eq!(provider.surface.layout_version.get(), 2);
        assert!(
            d_switch
                .broadcasts
                .iter()
                .all(|b| matches!(ws::decode(b).unwrap(), Frame::AdmitState { .. })),
            "inspector tab switch must emit ONLY 0x03 AdmitState and ZERO 0x02 AdmitContract"
        );
        assert_eq!(provider.snapshot().inspector.rows[0].subject, "mind-self@void.service");

        // 3) CloseInspector -> closes overlay AND bumps layout_version.
        let (cmd_close, arg_close) = find_button_cmd(&provider.surface_document().root, "Close").unwrap();
        assert_eq!(cmd_close, CMD_INSPECTOR_CLOSE);
        assert_eq!(arg_close, None);
        let ws_close =
            make_ws_cmd(&provider.surface_key(), provider.version(), cmd_close, arg_close.as_deref(), vec![]);
        let d_close = provider.handle_invocation_frame(&ws_close).unwrap();
        assert!(matches!(
            decode_result_frame(&d_close.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.active_inspector(), None);
        assert_eq!(provider.version().get(), 3);
        assert_eq!(provider.surface.layout_version.get(), 3);
    }

    #[test]
    fn apply_source_unchanged_command_ids_accepts_prior_inspector_clicks() {
        let mut demo = DemoGenerator::new();
        let mut provider = DashboardProvider::new(demo.next_source(1_735_416_000)).unwrap();

        let ws_open = make_ws_cmd(
            &provider.surface_key(),
            provider.version(),
            CMD_OPEN_INSPECTOR,
            Some("alerts"),
            vec![],
        );
        let d_open = provider.handle_invocation_frame(&ws_open).unwrap();
        assert!(matches!(
            decode_result_frame(&d_open.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.version().get(), 2);
        assert_eq!(provider.surface.layout_version.get(), 2);

        let v2 = provider.version();
        let ws_switch_v2 = make_ws_cmd(&provider.surface_key(), v2, CMD_SET_TAB, Some("incidents"), vec![]);

        let mut tick1_src = demo.next_source(1_735_416_002);
        tick1_src.load_series.push(0.95);
        let tick1 = provider.apply_source(tick1_src).unwrap();
        assert!(!tick1.is_empty());
        assert!(
            tick1
                .iter()
                .all(|b| matches!(ws::decode(b).unwrap(), Frame::AdmitState { .. }))
        );
        assert_eq!(provider.version().get(), 2);
        assert_eq!(provider.surface.layout_version.get(), 2);

        let d_switch = provider.handle_invocation_frame(&ws_switch_v2).unwrap();
        assert!(matches!(
            decode_result_frame(&d_switch.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.active_inspector(), Some(InspectorTab::Incidents));
        assert_eq!(provider.version().get(), 2);
        assert_eq!(provider.surface.layout_version.get(), 2);

        let v2_after = provider.version();
        let ws_close_v2 =
            make_ws_cmd(&provider.surface_key(), v2_after, CMD_INSPECTOR_CLOSE, None, vec![]);

        let mut tick2_src = demo.next_source(1_735_416_004);
        tick2_src.load_series.push(1.05);
        let tick2 = provider.apply_source(tick2_src).unwrap();
        assert!(!tick2.is_empty());
        assert!(
            tick2
                .iter()
                .all(|b| matches!(ws::decode(b).unwrap(), Frame::AdmitState { .. }))
        );
        assert_eq!(provider.version().get(), 2);
        assert_eq!(provider.surface.layout_version.get(), 2);

        let d_close = provider.handle_invocation_frame(&ws_close_v2).unwrap();
        assert!(matches!(
            decode_result_frame(&d_close.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert_eq!(provider.active_inspector(), None);
        assert_eq!(provider.version().get(), 3);
        assert_eq!(provider.surface.layout_version.get(), 3);
    }

    #[test]
    fn alert_clearing_does_not_shift_commands_or_hide_wrong_card() {
        let mut demo = DemoGenerator::new();
        let base_src = demo.next_source(1_735_416_000);
        let mut provider = DashboardProvider::new(base_src.clone()).unwrap();
        assert_eq!(provider.snapshot().inspector.alerts_count, 1);
        let v1 = provider.version();

        let (cmd_hide_mind, arg_hide_mind) = find_card_button_cmd(
            &provider.surface_document().root,
            WidgetId::Mind.title(),
            "Hide",
        )
        .unwrap();
        assert_eq!(cmd_hide_mind, CMD_HIDE_WIDGET);
        assert_eq!(arg_hide_mind.as_deref(), Some("mind"));
        let ws_hide_mind_v1 = make_ws_cmd(&provider.surface_key(), v1, cmd_hide_mind, arg_hide_mind.as_deref(), vec![]);

        // Clearing the Mind alert emits ONLY 0x03 AdmitState (zero 0x02 rebuilds) and keeps Mind's Hide intact.
        let mut cleared = base_src;
        cleared.failed_units.clear();
        cleared.failed_unit_details.clear();
        for u in &mut cleared.mind_units {
            if u.status == "failed" {
                u.status = "active".to_string();
            }
        }
        let frames = provider.apply_source(cleared).unwrap();
        assert!(!frames.is_empty());
        assert!(
            frames
                .iter()
                .all(|f| matches!(ws::decode(f).unwrap(), Frame::AdmitState { .. }))
        );
        assert_eq!(provider.snapshot().inspector.alerts_count, 0);
        assert_eq!(provider.version().get(), 1);

        let d_hide = provider.handle_invocation_frame(&ws_hide_mind_v1).unwrap();
        assert!(matches!(
            decode_result_frame(&d_hide.reply).outcome(),
            Outcome::Completed(_)
        ));
        assert!(!provider.layout().is_visible(WidgetId::Mind));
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
        use thing_contract::{
            Effect, WIDGET_MANIFEST_KEY, WIDGET_MANIFEST_SCHEMA, WidgetSpan,
            decode_widget_manifest, validate_widget_manifest,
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
                ("traffic", "thing:surface:yggdrasil.dash.traffic", WidgetSpan::s2x2(), 0),
                ("mind", "thing:surface:yggdrasil.dash.mind", WidgetSpan::s2x2(), 1),
                ("origins", "thing:surface:yggdrasil.dash.origins", WidgetSpan::s1x2(), 2),
                ("forge", "thing:surface:yggdrasil.dash.forge", WidgetSpan::s2x1(), 3),
                ("games", "thing:surface:yggdrasil.dash.games", WidgetSpan::s2x1(), 4),
                ("host", "thing:surface:yggdrasil.dash.host", WidgetSpan::s1x1(), 5),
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
            let doc = provider.card_surface(wid);
            assert!(
                !contains_literal(&doc.root, "Hide"),
                "card {:?} must not contain Hide button in widget mode",
                wid.key()
            );
        }
        let insp_doc = provider.inspector_surface();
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
        let (cmd_1h, arg_1h) = find_button_cmd(&traffic_surface.root, "1h").unwrap();
        let ws_1h = make_ws_cmd(
            &traffic_surface.record_key(),
            traffic_surface.version,
            cmd_1h,
            arg_1h.as_deref(),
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

        // 5) Clicking Incidents pill on Games card returns OpenSurface("thing:surface:yggdrasil.dash.inspector")
        //    and sets inspector.active_tab == "incidents".
        let games_surface = provider.card_surface(WidgetId::Games);
        let ws_inc = make_ws_cmd(
            &games_surface.record_key(),
            games_surface.version,
            CMD_OPEN_INSPECTOR,
            Some("incidents"),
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

        // 6) Clicking Failed tab inside the inspector surface switches tab cleanly.
        let insp_surface = provider.inspector_surface();
        let ws_failed = make_ws_cmd(
            &insp_surface.record_key(),
            insp_surface.version,
            CMD_SET_TAB,
            Some("failed"),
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
