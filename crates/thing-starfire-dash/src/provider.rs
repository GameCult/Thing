//! Single authoritative state & frame emitter (`StarfireWidgetProvider`).
//!
//! All three card `SurfaceDocument`s are built ONCE at startup (`Version(1)`) and NEVER rebuilt
//! on telemetry ticks. Telemetry updates (`apply_source`) and filter toggles emit diff-only
//! `0x03 AdmitState` frames with ZERO `0x02 AdmitContract` surface rebuilds.

use std::collections::HashMap;

use anyhow::{Result, bail};
use chrono::Utc;
use cultcache_rs::DatabaseEntry;
use thing_contract::authoring::ProviderSurface;
use thing_contract::wire::ws::{self, Frame};
use thing_contract::{
    CommandResult, Seq, SurfaceDocument, Version, WIDGET_MANIFEST_KEY, WidgetManifest,
    validate_widget_manifest, wire,
};

use crate::model::{
    AgentFilterMode, AgentsWidget, HostWidget, JobsWidget, KEY_AGENTS, KEY_HOST, KEY_JOBS,
    StarfireSnapshot, StarfireSource, WidgetId,
};
use crate::surface::{CMD_AGENT_FILTER, CMD_TOGGLE_HIDE_DONE, build_card_surface};
use crate::{DISPLAY_NAME, PROVIDER_ID};

#[derive(Clone, Debug)]
pub struct InvocationDispatch {
    pub reply: Vec<u8>,
    pub broadcasts: Vec<Vec<u8>>,
}

pub struct StarfireWidgetProvider {
    agent_filter: AgentFilterMode,
    hide_done: bool,
    cards: Vec<(WidgetId, ProviderSurface)>,
    manifest: WidgetManifest,
    source: StarfireSource,
    state_cache: HashMap<&'static str, Vec<u8>>,
}

impl StarfireWidgetProvider {
    pub fn new(initial_source: StarfireSource) -> Result<Self> {
        let agent_filter = AgentFilterMode::default();
        let hide_done = false;
        let version = Version::try_new(1)?;
        let initial_snap = initial_source.project(agent_filter, hide_done);

        let mut cards = Vec::with_capacity(WidgetId::ALL.len());
        let mut manifest = WidgetManifest::new(PROVIDER_ID, DISPLAY_NAME);

        for widget_id in WidgetId::ALL {
            let surface = build_card_surface(widget_id, version);
            manifest = manifest
                .add_card(&surface, widget_id.canonical_span())
                .map_err(|e| anyhow::anyhow!(e))?;
            cards.push((widget_id, surface));
        }

        validate_widget_manifest(PROVIDER_ID, WIDGET_MANIFEST_KEY, &manifest)
            .map_err(|e| anyhow::anyhow!("invalid widget manifest: {e}"))?;

        let mut state_cache = HashMap::new();
        let _ = diff_snapshot_records(&mut state_cache, &initial_snap)?;

        Ok(Self {
            agent_filter,
            hide_done,
            cards,
            manifest,
            source: initial_source,
            state_cache,
        })
    }

    pub fn manifest(&self) -> &WidgetManifest {
        &self.manifest
    }

    pub fn agent_filter(&self) -> AgentFilterMode {
        self.agent_filter
    }

    pub fn hide_done(&self) -> bool {
        self.hide_done
    }

    pub fn card_surface(&self, id: WidgetId) -> &ProviderSurface {
        &self
            .cards
            .iter()
            .find(|(wid, _)| *wid == id)
            .expect("all 3 WidgetId surfaces exist")
            .1
    }

    pub fn snapshot(&self) -> StarfireSnapshot {
        self.source.project(self.agent_filter, self.hide_done)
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

        for (_, surface) in &self.cards {
            out.push(encode_surface_contract_frame(surface.document())?);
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

    /// Applies a new telemetry sample and emits ONLY changed `0x03 AdmitState` frames
    /// (zero `0x02 AdmitContract` surface rebuilds).
    pub fn apply_source(&mut self, source: StarfireSource) -> Result<Vec<Vec<u8>>> {
        self.source = source;
        let snap = self.snapshot();
        diff_snapshot_records(&mut self.state_cache, &snap)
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

        let Some((widget_id, surface)) = self
            .cards
            .iter()
            .find(|(_, s)| s.surface_key() == invocation.surface_key)
            .map(|(wid, s)| (*wid, s))
        else {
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

        if invocation.surface_version != surface.version() {
            let res = CommandResult::failed(
                &invocation,
                Seq::first(),
                format!(
                    "stale surface version {}, expected {}",
                    invocation.surface_version.get(),
                    surface.version().get()
                ),
            );
            return Ok(InvocationDispatch {
                reply: encode_result_contract_frame(&res)?,
                broadcasts: Vec::new(),
            });
        }

        let mut state_dirty = false;
        let result = match (widget_id, invocation.command.as_str()) {
            (WidgetId::Agents, CMD_AGENT_FILTER) => {
                let next = match invocation.arg.as_deref() {
                    Some("active") => AgentFilterMode::Active,
                    Some("all") => AgentFilterMode::All,
                    other => {
                        let res = CommandResult::failed(
                            &invocation,
                            Seq::first(),
                            format!("invalid agent_filter arg {other:?}"),
                        );
                        return Ok(InvocationDispatch {
                            reply: encode_result_contract_frame(&res)?,
                            broadcasts: Vec::new(),
                        });
                    }
                };
                if self.agent_filter != next {
                    self.agent_filter = next;
                    state_dirty = true;
                }
                CommandResult::completed(&invocation, Seq::first(), None, false, None)
            }
            (WidgetId::Jobs, CMD_TOGGLE_HIDE_DONE) => {
                self.hide_done = !self.hide_done;
                state_dirty = true;
                CommandResult::completed(&invocation, Seq::first(), None, false, None)
            }
            _ => CommandResult::failed(
                &invocation,
                Seq::first(),
                format!("unknown command {:?} for widget {:?}", invocation.command, widget_id.key()),
            ),
        };

        let reply = encode_result_contract_frame(&result)?;
        let broadcasts = if state_dirty {
            let snap = self.snapshot();
            diff_snapshot_records(&mut self.state_cache, &snap)?
        } else {
            Vec::new()
        };

        Ok(InvocationDispatch { reply, broadcasts })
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

fn all_schema_catalogs() -> [(&'static str, Vec<thing_contract::wire::CatalogMember>); 3] {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::demo::DemoGenerator;

    #[test]
    fn telemetry_threshold_crossings_emit_only_admit_state_zero_surface_rebuilds() {
        let mut demo = DemoGenerator::new();
        let mut source = demo.next_source(1_798_650_000);
        source.host.ram_pct = 10;
        if let Some(gpu) = source.host.gpu.as_mut() {
            gpu.vram_used_mb = 819; // ~10%
            gpu.vram_total_mb = 8_192;
        }
        let mut provider = StarfireWidgetProvider::new(source.clone()).unwrap();

        // Unchanged source -> 0 frames emitted.
        assert!(provider.apply_source(source.clone()).unwrap().is_empty());

        // Cross 3-tier color thresholds (10% -> 85% -> 95%) and GPU -> Disk label switch:
        // EVERY tick must emit ONLY 0x03 AdmitState and ZERO 0x02 AdmitContract frames.
        for (ram_pct, vram_mb, drop_gpu) in [(85, 6_963, false), (95, 7_782, false), (0, 0, true)] {
            let mut next = source.clone();
            next.host.ram_pct = ram_pct;
            if drop_gpu {
                next.host.gpu = None;
                next.host.disk_c_pct = Some(91);
            } else if let Some(gpu) = next.host.gpu.as_mut() {
                gpu.vram_used_mb = vram_mb;
            }
            let frames = provider.apply_source(next).unwrap();
            assert!(!frames.is_empty(), "expected AdmitState delta for ram={ram_pct}");
            for raw in frames {
                match ws::decode(&raw).unwrap() {
                    Frame::AdmitState { schema_name, .. } => {
                        assert_eq!(schema_name, HostWidget::SCHEMA_NAME);
                    }
                    other => panic!("unexpected non-AdmitState frame on telemetry tick: {other:?}"),
                }
            }
            assert_eq!(provider.card_surface(WidgetId::Host).version().get(), 1);
        }
    }
}
