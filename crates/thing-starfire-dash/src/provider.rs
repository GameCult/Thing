//! Single authoritative state & frame emitter (`StarfireWidgetProvider`).

use std::collections::HashMap;

use anyhow::{Result, bail};
use chrono::Utc;
use cultcache_rs::DatabaseEntry;
use thing_contract::authoring::ProviderSurface;
use thing_contract::widget::{WIDGET_MANIFEST_KEY, WidgetManifest, validate_widget_manifest};
use thing_contract::wire::ws::{self, Frame};
use thing_contract::{
    CommandInvocation, CommandResult, Seq, SurfaceDocument, Version, wire,
};

use crate::model::{
    AgentFilterMode, AgentsWidget, HostWidget, JobsWidget, KEY_AGENTS, KEY_HOST, KEY_JOBS,
    StarfireSnapshot, StarfireSource, WidgetId,
};
use crate::surface::{HostVectorState, StarfireCtx, build_card_surface};
use crate::{DISPLAY_NAME, PROVIDER_ID};

#[derive(Clone, Debug)]
pub struct InvocationDispatch {
    pub reply: Vec<u8>,
    pub broadcasts: Vec<Vec<u8>>,
}

struct SurfaceSlot {
    surface: ProviderSurface<StarfireCtx>,
    layout_version: Version,
}

impl SurfaceSlot {
    fn new(surface: ProviderSurface<StarfireCtx>) -> Self {
        let layout_version = surface.version();
        Self {
            surface,
            layout_version,
        }
    }

    fn dispatch(&self, ctx: &mut StarfireCtx, invocation: &CommandInvocation) -> CommandResult {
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

    fn replace_bumped(&mut self, next_surface: ProviderSurface<StarfireCtx>) {
        let commands_shifted = !command_ids_match(self.surface.document(), next_surface.document());
        let next_ver = next_surface.version();
        self.surface = next_surface;
        if commands_shifted {
            self.layout_version = next_ver;
        }
    }
}

pub struct StarfireWidgetProvider {
    ctx: StarfireCtx,
    cards: Vec<(WidgetId, SurfaceSlot)>,
    manifest: WidgetManifest,
    source: StarfireSource,
    last_host_vec: HostVectorState,
    state_cache: HashMap<&'static str, Vec<u8>>,
}

impl StarfireWidgetProvider {
    pub fn new(initial_source: StarfireSource) -> Result<Self> {
        let ctx = StarfireCtx::default();
        let version = Version::new(1)?;
        let initial_snap = initial_source.project(ctx.agent_filter, ctx.hide_done);
        let last_host_vec = HostVectorState::from_snapshot(&initial_snap);

        let mut cards = Vec::with_capacity(WidgetId::ALL.len());
        let mut manifest = WidgetManifest::new(PROVIDER_ID, DISPLAY_NAME);

        for widget_id in WidgetId::ALL {
            let surface = build_card_surface(widget_id, version, &last_host_vec);
            manifest = manifest
                .add_card(
                    widget_id.key(),
                    widget_id.manifest_title(),
                    widget_id.canonical_span(),
                    &surface,
                )
                .map_err(|e| anyhow::anyhow!(e))?;
            cards.push((widget_id, SurfaceSlot::new(surface)));
        }

        validate_widget_manifest(PROVIDER_ID, WIDGET_MANIFEST_KEY, &manifest)
            .map_err(|e| anyhow::anyhow!("invalid widget manifest: {e}"))?;

        let mut state_cache = HashMap::new();
        let _ = diff_snapshot_records(&mut state_cache, &initial_snap)?;

        Ok(Self {
            ctx,
            cards,
            manifest,
            source: initial_source,
            last_host_vec,
            state_cache,
        })
    }

    pub fn manifest(&self) -> &WidgetManifest {
        &self.manifest
    }

    pub fn agent_filter(&self) -> AgentFilterMode {
        self.ctx.agent_filter
    }

    pub fn hide_done(&self) -> bool {
        self.ctx.hide_done
    }

    pub fn card_surface(&self, id: WidgetId) -> &ProviderSurface<StarfireCtx> {
        &self
            .cards
            .iter()
            .find(|(wid, _)| *wid == id)
            .expect("all 3 WidgetId surfaces exist")
            .1
            .surface
    }

    pub fn snapshot(&self) -> StarfireSnapshot {
        self.source.project(self.ctx.agent_filter, self.ctx.hide_done)
    }

    /// Emits on WebSocket connect:
    /// 1. `manifest.encode_frames()` (`0x01 SchemaCatalog` + `0x03 AdmitState` at `"thing:widgets"`)
    /// 2. All 3 state `0x01 SchemaCatalog` frames
    /// 3. All 3 card `0x02 AdmitContract` `SurfaceDocument` frames
    /// 4. All 3 `0x03 AdmitState` frames
    pub fn snapshot_frames(&self) -> Result<Vec<Vec<u8>>> {
        let mut out = Vec::with_capacity(11);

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

    /// Applies a new telemetry sample and emits `0x02 AdmitContract` (only when `Host` vector
    /// gauges change) plus diff-only `0x03 AdmitState` frames.
    pub fn apply_source(&mut self, source: StarfireSource) -> Result<Vec<Vec<u8>>> {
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
        } else {
            CommandResult::failed(
                &invocation,
                Seq::FIRST,
                format!("unknown surface key {:?}", invocation.surface_key),
            )
        };

        let reply = encode_result_contract_frame(&result)?;
        let mut broadcasts = Vec::new();
        if self.ctx.agents_changed || self.ctx.jobs_changed {
            self.sync_surfaces_and_records(&mut broadcasts)?;
        }
        self.ctx.clear_flags();

        Ok(InvocationDispatch { reply, broadcasts })
    }

    fn sync_surfaces_and_records(&mut self, out: &mut Vec<Vec<u8>>) -> Result<()> {
        let snap = self.snapshot();
        let next_host_vec = HostVectorState::from_snapshot(&snap);

        if next_host_vec != self.last_host_vec {
            if let Some((_, host_slot)) = self
                .cards
                .iter_mut()
                .find(|(id, _)| *id == WidgetId::Host)
            {
                let next_ver = Version::new(host_slot.surface.version().get() + 1)?;
                let next_surface = build_card_surface(WidgetId::Host, next_ver, &next_host_vec);
                host_slot.replace_bumped(next_surface);
                out.push(encode_surface_contract_frame(host_slot.surface.document())?);
            }
            self.last_host_vec = next_host_vec;
        }

        out.extend(diff_snapshot_records(&mut self.state_cache, &snap)?);
        Ok(())
    }
}

fn diff_snapshot_records(
    state_cache: &mut HashMap<&'static str, Vec<u8>>,
    snap: &StarfireSnapshot,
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

fn all_schema_catalogs() -> [(&'static str, Vec<cultcache_rs::SchemaCatalogMember>); 3] {
    [
        (AgentsWidget::SCHEMA_NAME, wire::schema_members::<AgentsWidget>()),
        (JobsWidget::SCHEMA_NAME, wire::schema_members::<JobsWidget>()),
        (HostWidget::SCHEMA_NAME, wire::schema_members::<HostWidget>()),
    ]
}

fn encode_snapshot_records(
    snap: &StarfireSnapshot,
) -> Result<[(&'static str, &'static str, Vec<u8>); 3]> {
    let (_, agents_bytes) = wire::encode_state(KEY_AGENTS, &snap.agents)?;
    let (_, jobs_bytes) = wire::encode_state(KEY_JOBS, &snap.jobs)?;
    let (_, host_bytes) = wire::encode_state(KEY_HOST, &snap.host)?;
    Ok([
        (AgentsWidget::SCHEMA_NAME, KEY_AGENTS, agents_bytes),
        (JobsWidget::SCHEMA_NAME, KEY_JOBS, jobs_bytes),
        (HostWidget::SCHEMA_NAME, KEY_HOST, host_bytes),
    ])
}
