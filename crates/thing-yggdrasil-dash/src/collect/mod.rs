//! Collector orchestrator feeding pure `TelemetrySource` snapshots into `DashboardProvider`.
//!
//! Runs a background polling thread (2s nginx cadence, 5s HTTP/systemd/CultCache cadence) or
//! `DemoGenerator` under `--demo`, tracking explicit per-collector freshness (`live`, `demo`,
//! `stale`, `unreachable`, `unreadable`).

pub mod anubis;
pub mod cultcache;
pub mod demo;
pub mod face;
pub mod http;
pub mod mind_telemetry;
pub mod nginx;
pub mod systemd;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::f64::consts::{FRAC_PI_2, TAU};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use chrono::Utc;

use crate::collect::anubis::{AnubisTracker, AnubisWindowSummaries};
use crate::collect::cultcache::{
    CultCacheReadout, IncidentDetail, MindTraceEntry, read_cultcache_snapshots_at,
};
use crate::collect::demo::DemoGenerator;
use crate::collect::face::{FaceActivityData, FaceActivityTracker, FacePollResult, FaceSnapshot};
use crate::collect::http::{HttpProbesSnapshot, probe_all_local};
use crate::collect::mind_telemetry::{
    MindTelemetryEntry, MindTelemetryReadout, read_mind_telemetry_dir,
};
use crate::collect::nginx::{GeoIpLookup, NginxTailer, WindowSummaries};
use crate::collect::systemd::{
    FORGE_RUNNER_UNIT, FailedUnitDetail, HostAndUnitsSnapshot, collect_host_and_units,
};
use crate::model::{
    BadgeRow, DashboardMeta, DashboardSnapshot, ForgeFilterMode, ForgeWidget, GameServerRow,
    GamesWidget, HostWidget, InspectorItemRow, InspectorState, InspectorTab, KVRow, LayoutState,
    MindActivityRow, MindWidget, OriginsWidget, StatusRow, TimeWindow, TrafficWidget, WidgetId,
};

const CANONICAL_MINDS: [&str; 8] = [
    "eureka", "libby", "nibu", "weksa", "void", "aqua", "kiko", "heimdall",
];

#[derive(Clone, Debug)]
pub struct CollectorConfig {
    pub demo: bool,
    pub nginx_log: PathBuf,
    pub forge_passed_log: Option<PathBuf>,
    pub anubis_metrics: Vec<String>,
    pub geoip_country: Option<PathBuf>,
    pub geoip_asn: Option<PathBuf>,
    pub heartbeat_cc: PathBuf,
    pub incidents_cc: PathBuf,
    pub mind_telemetry_dir: PathBuf,
    pub no_face_journal: bool,
    pub stale_after_s: u64,
}

#[derive(Clone, Debug)]
pub struct TelemetrySource {
    pub mode_label: String,
    pub observed_at_s: i64,
    pub traffic: WindowSummaries,
    pub anubis: AnubisWindowSummaries,
    pub traffic_status: String,
    pub geoip_status: String,
    pub forge_status: String,
    pub forgejo_version: Option<String>,
    pub forge_checks: Vec<StatusRow>,
    pub games_status: String,
    pub total_players: u32,
    pub total_capacity: u32,
    pub avg_ping_ms: Option<u32>,
    pub player_series: Vec<f64>,
    pub lobbies: Vec<GameServerRow>,
    pub game_services: Vec<StatusRow>,
    pub incidents_summary: String,
    pub incidents_count: usize,
    pub incidents: Vec<IncidentDetail>,
    pub mind_headline: String,
    pub heartbeat_summary: String,
    pub heartbeat_status: String,
    pub heartbeat_observed_at_s: Option<i64>,
    pub qdrant_summary: String,
    pub mind_traces: Vec<MindTraceEntry>,
    pub mind_launches: Vec<String>,
    pub mind_units: Vec<StatusRow>,
    pub mind_telemetry: MindTelemetryReadout,
    pub face_data: FaceActivityData,
    pub hostname: String,
    pub host_headline: String,
    pub host_status: String,
    pub load_kpi: String,
    pub ram_kpi: String,
    pub ram_bar: String,
    pub ram_pct: f64,
    pub disk_kpi: String,
    pub disk_bar: String,
    pub disk_pct: f64,
    pub uptime_kpi: String,
    pub load_series: Vec<f64>,
    pub failed_units: Vec<StatusRow>,
    pub failed_unit_details: Vec<FailedUnitDetail>,
    pub collectors: Vec<StatusRow>,
}

impl TelemetrySource {
    pub fn project(
        &self,
        window: TimeWindow,
        layout: &LayoutState,
        forge_filter: ForgeFilterMode,
        inspector_tab: InspectorTab,
    ) -> DashboardSnapshot {
        let sum = self.traffic.get(window);

        // --- 1. Website Traffic ---
        let pct_of = |n: u64, denom: u64| -> f64 {
            if denom == 0 {
                0.0
            } else {
                (n as f64) * 100.0 / (denom as f64)
            }
        };
        let human_pct = pct_of(sum.human_requests, sum.total_requests).clamp(0.0, 100.0);
        let bot_pct = if sum.total_requests == 0 {
            0.0
        } else {
            (100.0 - human_pct).clamp(0.0, 100.0)
        };
        let has_human_traffic = human_pct > 0.0;
        let bar_track_color = if sum.total_requests == 0 {
            "#1E293B80".to_string()
        } else {
            "#F59E0B46".to_string()
        };
        let err_count = sum.s4xx.saturating_add(sum.s5xx);
        let err_pct = pct_of(err_count, sum.total_requests);
        let mb = (sum.bytes as f64) / (1024.0 * 1024.0);

        let current_rpm_kpi = format!("{:.0}/m", sum.current_rpm);
        let peak_rpm_kpi = format!("{:.0}/m", sum.peak_rpm);
        let baseline_kpi = format!("{:.0}/m", sum.baseline_rpm);
        let human_pct_kpi = format!("{:.0}%", human_pct);
        let bot_pct_kpi = format!("{:.0}%", bot_pct);
        let unique_ips_kpi = if sum.unique_ips_overflow {
            format!("{}+", sum.unique_ips)
        } else {
            sum.unique_ips.to_string()
        };
        let bandwidth_kpi = if mb >= 1024.0 {
            format!("{:.2} GiB", mb / 1024.0)
        } else {
            format!("{:.1} MiB", mb)
        };
        let error_rate_kpi = format!("{:.1}%", err_pct);

        let traffic_headline = format!(
            "{:.0} req/m · {} reqs ({})",
            sum.current_rpm,
            sum.total_requests,
            window.as_str()
        );
        let status_summary = format!(
            "2xx {:.0}% · 3xx {:.0}% · 4xx {:.1}% · 5xx {:.1}% · {bandwidth_kpi} · bot {bot_pct_kpi}",
            pct_of(sum.s2xx, sum.total_requests),
            pct_of(sum.s3xx, sum.total_requests),
            pct_of(sum.s4xx, sum.total_requests),
            pct_of(sum.s5xx, sum.total_requests),
        );
        let top_hit_callout = sum
            .top_paths
            .first()
            .map(|r| format!("Hit: {} ({})", r.label, r.value))
            .unwrap_or_else(|| "Hit: none".to_string());
        let top_ref_callout = sum
            .top_referers
            .first()
            .map(|r| format!("Ref: {} ({})", r.label, r.value))
            .unwrap_or_else(|| "Ref: (direct)".to_string());
        let spike_badges = if sum.is_spike {
            vec![BadgeRow {
                key: "spike".to_string(),
                text: sum.spike_label.clone(),
            }]
        } else {
            Vec::new()
        };

        // --- 2. Traffic Origins ---
        let top_country_kpi = sum
            .countries
            .first()
            .map(|r| {
                let c: u64 = r.value.parse().unwrap_or(0);
                format!("{} {:.0}%", r.label, pct_of(c, sum.total_requests))
            })
            .unwrap_or_else(|| "-".to_string());
        let top_referer_kpi = sum
            .referers
            .first()
            .map(|r| r.label.clone())
            .unwrap_or_else(|| "(direct)".to_string());
        let cloud_share_kpi = format!("{:.0}%", sum.cloud_share_pct);
        let unique_origins_kpi = format!("{}c / {} asn", sum.unique_country_count, sum.unique_asn_count);
        let origins_headline = format!(
            "{} countries · {} ASNs · cloud {}",
            sum.unique_country_count, sum.unique_asn_count, cloud_share_kpi
        );

        // --- 3. Forge Traffic ---
        let forge_view = sum.forge_view(forge_filter);
        let forge_rpm = if window.seconds() > 0 {
            (forge_view.total as f64) * 60.0 / (window.seconds() as f64)
        } else {
            0.0
        };
        let raw_forge_rpm = if window.seconds() > 0 {
            (sum.forge_total as f64) * 60.0 / (window.seconds() as f64)
        } else {
            0.0
        };
        let filtered_forge_rpm = if window.seconds() > 0 {
            (sum.forge_filtered.total as f64) * 60.0 / (window.seconds() as f64)
        } else {
            0.0
        };
        let forge_scraper_pct = pct_of(forge_view.bot, forge_view.total);
        let is_scraper_heavy = forge_view.total >= 10 && forge_scraper_pct >= 50.0;
        let scraper_badges = if is_scraper_heavy {
            vec![BadgeRow {
                key: "scraper".to_string(),
                text: format!("SCRAPERS {:.0}%", forge_scraper_pct),
            }]
        } else {
            Vec::new()
        };
        let runner_kpi = self
            .forge_checks
            .iter()
            .find(|c| c.key == FORGE_RUNNER_UNIT)
            .map(|c| {
                if c.status == "active" {
                    c.detail.clone()
                } else {
                    compact_status_token(&c.status)
                }
            })
            .unwrap_or_else(|| "unknown".to_string());
        let ver_str = self
            .forgejo_version
            .as_deref()
            .map(|v| format!("Forgejo v{v}"))
            .unwrap_or_else(|| "Forgejo".to_string());
        let forge_headline = format!(
            "{ver_str} · {} · {forge_rpm:.1} req/m · {} reqs ({})",
            forge_filter.as_str(),
            forge_view.total,
            window.as_str()
        );
        let top_repo_callout = forge_view
            .repos
            .first()
            .map(|r| format!("Repo: {} ({})", r.label, r.value))
            .unwrap_or_else(|| "Repo: none".to_string());
        let anubis_win = self.anubis.get(window);
        let anubis_summary = if anubis_win.available {
            format!(
                "Anubis {} blk · {} ok",
                format_compact_rate(anubis_win.stopped_rpm),
                format_compact_rate(anubis_win.solved_rpm),
            )
        } else {
            let filtered_out_rpm = (raw_forge_rpm - filtered_forge_rpm).max(0.0);
            format!("{}/m filtered", format_compact_rate(filtered_out_rpm))
        };

        // --- 4. Face & Mind Activity ---
        let face_snap = self.face_data.project_window(
            window,
            self.observed_at_s,
            &self.mind_units,
            &self.failed_units,
        );
        let mind_proj = build_mind_projection(
            window,
            self.observed_at_s,
            &face_snap,
            &self.mind_telemetry.entries,
            &self.mind_traces,
            &self.mind_launches,
            &self.mind_units,
            &self.failed_units,
            &self.mind_headline,
            &self.heartbeat_summary,
            &self.heartbeat_status,
            self.heartbeat_observed_at_s,
            &self.qdrant_summary,
        );

        // --- 5. Game Lobbies ---
        let up_services = self
            .game_services
            .iter()
            .filter(|s| s.status == "up")
            .count();
        let players_kpi = format!("{} / {}", self.total_players, self.total_capacity);
        let lobbies_kpi = format!("{} active", self.lobbies.len());
        let avg_ping_kpi = self
            .avg_ping_ms
            .map(|p| format!("{p}ms"))
            .unwrap_or_else(|| "-".to_string());
        let services_kpi = format!("{}/{} up", up_services, self.game_services.len());
        let games_headline = format!(
            "{players_kpi} players · {lobbies_kpi} · {services_kpi}"
        );
        let has_incidents = self.incidents_count > 0;
        let incident_pill_label = if self.incidents_count == 1 {
            "1 INCIDENT \u{203A}".to_string()
        } else if self.incidents_count > 1 {
            format!("{} INCIDENTS \u{203A}", self.incidents_count)
        } else {
            String::new()
        };
        let games_incidents_summary = if self.incidents_count == 1 {
            "1 idunn incident (inspect)".to_string()
        } else if self.incidents_count > 1 {
            format!("{} idunn incidents (inspect)", self.incidents_count)
        } else if self.incidents_summary.contains("unreadable") {
            self.incidents_summary.clone()
        } else {
            "0 incidents".to_string()
        };

        // --- 6. Host & Services ---
        let has_failed_units = !self.failed_units.is_empty();
        let ok_collectors = self
            .collectors
            .iter()
            .filter(|c| matches!(c.status.as_str(), "live" | "demo" | "active"))
            .count();
        let failed_kpi = if has_failed_units {
            let first = self
                .failed_units
                .first()
                .map(|u| u.name.as_str())
                .unwrap_or("unit");
            if self.failed_units.len() == 1 {
                first.to_string()
            } else {
                format!("{first} (+{})", self.failed_units.len() - 1)
            }
        } else {
            format!("{ok_collectors}/{} collectors ok", self.collectors.len())
        };
        let incident_badges = if has_incidents {
            vec![BadgeRow {
                key: "incidents".to_string(),
                text: if self.incidents_count == 1 {
                    "1 INCIDENT".to_string()
                } else {
                    format!("{} INCIDENTS", self.incidents_count)
                },
            }]
        } else {
            Vec::new()
        };
        let failed_pill_label = if has_failed_units {
            format!("{} FAILED \u{203A}", self.failed_units.len())
        } else {
            String::new()
        };
        let ram_pct = if self.ram_pct.is_finite() {
            self.ram_pct.clamp(0.0, 100.0)
        } else {
            0.0
        };
        let disk_pct = if self.disk_pct.is_finite() {
            self.disk_pct.clamp(0.0, 100.0)
        } else {
            0.0
        };
        let (ram_color_hi, ram_color_lo, ram_glow_color) = three_tier_ram_colors(ram_pct);
        let (disk_color_hi, disk_color_lo, disk_glow_color) = three_tier_disk_colors(disk_pct);
        let geoip_compact = compact_status_token(&self.geoip_status);
        let forge_compact = compact_status_token(&self.forge_status);
        let host_compact = compact_status_token(&self.host_status);
        let (accent_hi_color, accent_lo_color, spark_crest_color, spark_area_top_color, spark_area_bot_color, spark_glow_color) =
            if has_failed_units {
                (
                    "#FB7185FF".to_string(),
                    "#E11D48FF".to_string(),
                    "#FB7185FF".to_string(),
                    "#FB71858C".to_string(),
                    "#E11D480A".to_string(),
                    "#FB718591".to_string(),
                )
            } else {
                (
                    "#34D399FF".to_string(),
                    "#10B981FF".to_string(),
                    "#34D399FF".to_string(),
                    "#34D3998C".to_string(),
                    "#10B9810A".to_string(),
                    "#34D39991".to_string(),
                )
            };

        let hidden_widgets = layout.hidden_rows();
        let meta_summary = format!(
            "{}/{} cards · {} collectors",
            layout.visible_count(),
            WidgetId::ALL.len(),
            self.collectors.len()
        );

        let inspector = build_inspector_projection(
            inspector_tab,
            &face_snap,
            &self.mind_units,
            &self.failed_units,
            &self.failed_unit_details,
            &self.mind_telemetry.entries,
            &self.mind_traces,
            &self.incidents,
            self.incidents_count,
            &self.incidents_summary,
        );

        DashboardSnapshot {
            meta: DashboardMeta {
                window: window.as_str().to_string(),
                window_label: window.label().to_string(),
                mode_label: self.mode_label.clone(),
                observed_at_s: self.observed_at_s,
                summary: meta_summary,
                hidden_widgets,
                window_is_5m: window == TimeWindow::M5,
                window_is_1h: window == TimeWindow::H1,
                window_is_24h: window == TimeWindow::H24,
            },
            traffic: TrafficWidget {
                headline: traffic_headline,
                status: self.traffic_status.clone(),
                spike_label: sum.spike_label.clone(),
                is_spike: sum.is_spike,
                current_rpm_kpi,
                peak_rpm_kpi,
                baseline_kpi,
                human_pct_kpi,
                bot_pct_kpi,
                unique_ips_kpi,
                bandwidth_kpi,
                error_rate_kpi,
                status_summary,
                top_hit_callout,
                top_ref_callout,
                rpm_series: sum.rpm_series.clone(),
                human_rpm_series: sum.human_rpm_series.clone(),
                bot_rpm_series: sum.bot_rpm_series.clone(),
                top_paths: sum.top_paths.iter().take(5).cloned().collect(),
                top_referers: sum.top_referers.iter().take(5).cloned().collect(),
                vhosts: sum.vhosts.clone(),
                error_paths: sum.error_paths.clone(),
                spike_badges,
                human_pct,
                bar_track_color,
                has_human_traffic,
            },
            origins: OriginsWidget {
                headline: origins_headline,
                geoip_status: geoip_compact.clone(),
                top_country_kpi,
                top_referer_kpi,
                cloud_share_kpi,
                unique_origins_kpi,
                country_series: sum.country_series.clone(),
                countries: sum.countries_bars.iter().take(4).cloned().collect(),
                referers: sum.referers_bars.iter().take(3).cloned().collect(),
                asns: sum.asns_bars.iter().take(3).cloned().collect(),
                status_color: status_tier_color(&geoip_compact),
            },
            forge: ForgeWidget {
                headline: forge_headline,
                status: forge_compact.clone(),
                rpm_kpi: format!("{forge_rpm:.1}/m"),
                scraper_pct_kpi: format!("{forge_scraper_pct:.0}%"),
                git_ops_kpi: format!("{} git", forge_view.git),
                web_api_kpi: format!("{} web/api", forge_view.web_api),
                runner_kpi,
                is_scraper_heavy,
                top_repo_callout,
                rpm_series: forge_view.rpm_series.clone(),
                bot_rpm_series: forge_view.bot_rpm_series.clone(),
                top_repos: forge_view.repos.iter().take(4).cloned().collect(),
                routes: forge_view.routes,
                checks: self.forge_checks.clone(),
                scraper_badges,
                filter_mode_label: forge_filter.as_str().to_string(),
                anubis_summary,
                status_color: status_tier_color(&forge_compact),
                is_filtered: forge_filter == ForgeFilterMode::Filtered,
                is_raw: forge_filter == ForgeFilterMode::Raw,
            },
            games: GamesWidget {
                headline: games_headline,
                status: compact_status_token(&self.games_status),
                players_kpi,
                lobbies_kpi,
                avg_ping_kpi,
                services_kpi,
                has_incidents,
                incidents_summary: games_incidents_summary,
                player_series: self.player_series.clone(),
                lobbies: self.lobbies.iter().take(2).cloned().collect(),
                services: self
                    .game_services
                    .iter()
                    .take(4)
                    .map(normalize_game_service_row)
                    .collect(),
                incident_badges,
                incident_pill_label,
            },
            mind: mind_proj,
            host: HostWidget {
                hostname: self.hostname.clone(),
                headline: self.host_headline.clone(),
                status: host_compact.clone(),
                load_kpi: self.load_kpi.clone(),
                ram_kpi: self.ram_kpi.clone(),
                ram_bar: self.ram_bar.clone(),
                disk_kpi: self.disk_kpi.clone(),
                disk_bar: self.disk_bar.clone(),
                uptime_kpi: self.uptime_kpi.clone(),
                failed_kpi,
                has_failed_units,
                load_series: self.load_series.clone(),
                failed_units: self.failed_units.clone(),
                collectors: self.collectors.clone(),
                failed_badges: if has_failed_units {
                    vec![BadgeRow {
                        key: "failed-units".to_string(),
                        text: format!("{} FAILED", self.failed_units.len()),
                    }]
                } else {
                    Vec::new()
                },
                ram_pct,
                ram_arc_end_rad: gauge_end_rad(ram_pct),
                has_ram_arc: ram_pct > 0.0,
                ram_color_hi,
                ram_color_lo,
                ram_glow_color,
                disk_pct,
                disk_arc_end_rad: gauge_end_rad(disk_pct),
                has_disk_arc: disk_pct > 0.0,
                disk_color_hi,
                disk_color_lo,
                disk_glow_color,
                status_color: status_tier_color(&host_compact),
                accent_hi_color,
                accent_lo_color,
                spark_crest_color,
                spark_area_top_color,
                spark_area_bot_color,
                spark_glow_color,
                failed_pill_label,
            },
            inspector,
        }
    }
}

fn collect_failed_by_mind(
    units: &[StatusRow],
    failed_units: &[StatusRow],
) -> BTreeMap<String, String> {
    let mut failed_by_mind: BTreeMap<String, String> = BTreeMap::new();
    for u in units.iter().chain(failed_units.iter()) {
        if u.status == "failed" {
            if let Some(inst) = extract_mind_instance(&u.name) {
                failed_by_mind
                    .entry(inst.to_string())
                    .or_insert_with(|| u.name.clone());
            }
        }
    }
    failed_by_mind
}

fn is_mind_unit_stopped(
    name: &str,
    face_mind: Option<&crate::collect::face::FaceMindState>,
    units: &[StatusRow],
) -> bool {
    face_mind.is_some_and(|f| !f.unit_active)
        || units.iter().any(|u| {
            (u.name == format!("mind-face@{name}") || u.name == format!("mind-mod@{name}"))
                && !matches!(u.status.as_str(), "active" | "unsupported-os")
        })
}

fn error_is_newer_than_telemetry(err_ts_us: i64, tele: &MindTelemetryEntry) -> bool {
    err_ts_us > tele.updated_at_unix_ms.saturating_mul(1000)
}

fn collect_active_spin_alerts<'a>(
    face: &FaceSnapshot,
    mind_telemetry: &'a BTreeMap<String, MindTelemetryEntry>,
    units: &[StatusRow],
    failed_by_mind: &BTreeMap<String, String>,
) -> BTreeMap<String, &'a MindTelemetryEntry> {
    let mut alerts = BTreeMap::new();
    for (name, tele) in mind_telemetry {
        if tele.is_stale || !tele.spin_paused {
            continue;
        }
        if failed_by_mind.contains_key(name.as_str()) {
            continue;
        }
        let face_mind = face.minds.get(name.as_str());
        if is_mind_unit_stopped(name, face_mind, units) {
            continue;
        }
        let overridden_by_err = face_mind
            .and_then(|f| f.last_error.as_ref())
            .is_some_and(|(err_ts_us, _)| error_is_newer_than_telemetry(*err_ts_us, tele));
        if overridden_by_err {
            continue;
        }
        alerts.insert(name.clone(), tele);
    }
    alerts
}

#[allow(clippy::too_many_arguments)]
fn build_inspector_projection(
    tab: InspectorTab,
    face: &FaceSnapshot,
    mind_units: &[StatusRow],
    failed_units: &[StatusRow],
    failed_unit_details: &[FailedUnitDetail],
    mind_telemetry: &BTreeMap<String, MindTelemetryEntry>,
    traces: &[MindTraceEntry],
    incidents: &[IncidentDetail],
    incidents_count: usize,
    incidents_summary: &str,
) -> InspectorState {
    let find_detail = |unit_name: &str| -> Option<&FailedUnitDetail> {
        let stripped = unit_name.strip_suffix(".service").unwrap_or(unit_name);
        failed_unit_details.iter().find(|d| {
            d.unit == unit_name
                || d.unit.strip_suffix(".service").unwrap_or(&d.unit) == stripped
        })
    };

    // 1. Mind & Face Alerts
    let mut seen_alert_units: BTreeMap<String, InspectorItemRow> = BTreeMap::new();
    for u in mind_units.iter().chain(failed_units.iter()) {
        if u.status != "failed" {
            continue;
        }
        let Some(inst) = extract_mind_instance(&u.name) else {
            continue;
        };
        let detail_opt = find_detail(&u.name);
        let full_unit = detail_opt
            .map(|d| d.unit.as_str())
            .unwrap_or(u.name.as_str());
        let trace_note = traces
            .iter()
            .find(|t| t.instance == inst)
            .map(|t| t.note.trim())
            .filter(|n| !n.is_empty());

        let (reason_part, age_part) = if let Some(d) = detail_opt {
            let r = if let Some(note) = trace_note {
                if note != u.name && !d.reason.contains(note) {
                    format!("{} · {note}", d.reason)
                } else {
                    d.reason.clone()
                }
            } else {
                d.reason.clone()
            };
            (r, d.changed_at.clone())
        } else {
            let r = if u.detail.trim().is_empty() {
                "failed".to_string()
            } else {
                u.detail.clone()
            };
            (r, "alert".to_string())
        };

        seen_alert_units
            .entry(inst.to_string())
            .or_insert_with(|| InspectorItemRow {
                key: format!("alert-{inst}-{full_unit}"),
                badge: "FAIL".to_string(),
                subject: format!("{inst} · {full_unit}"),
                detail: reason_part,
                age: age_part,
            });
    }
    let failed_by_mind = collect_failed_by_mind(mind_units, failed_units);
    let spin_alerts = collect_active_spin_alerts(face, mind_telemetry, mind_units, &failed_by_mind);
    for entry in spin_alerts.into_values() {
        seen_alert_units
            .entry(entry.instance.clone())
            .or_insert_with(|| {
                let sig_part = entry
                    .last_spin_sig
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| format!(" · {s}"))
                    .unwrap_or_default();
                InspectorItemRow {
                    key: format!("alert-spin-{}", entry.instance),
                    badge: "SPIN".to_string(),
                    subject: format!("{} · mind-face@{}", entry.instance, entry.instance),
                    detail: format!(
                        "spin paused (streak {}) · {}/{} daily turns{sig_part}",
                        entry.spin_streak, entry.effective_daily_turns, entry.daily_turn_cap
                    ),
                    age: format_compact_duration(entry.age_s),
                }
            });
    }
    let alert_rows: Vec<InspectorItemRow> = seen_alert_units.into_values().collect();

    // 2. Idunn Operator Incidents
    let mut incident_rows: Vec<InspectorItemRow> = incidents
        .iter()
        .enumerate()
        .map(|(idx, inc)| {
            let badge = if inc.schema == "idunn.operator_incident.v1" {
                "INCIDENT".to_string()
            } else {
                "ENVELOPE".to_string()
            };
            InspectorItemRow {
                key: format!("inc-{idx}-{}", inc.key),
                badge,
                subject: inc.subject.clone(),
                detail: format!("{} · {} · {}", inc.kind, inc.recorded_at, inc.schema),
                age: inc.age.clone(),
            }
        })
        .collect();
    if incident_rows.is_empty() && incidents_count > 0 {
        incident_rows.push(InspectorItemRow {
            key: "inc-summary".to_string(),
            badge: "INCIDENT".to_string(),
            subject: format!("{incidents_count} incident(s)"),
            detail: incidents_summary.to_string(),
            age: "live".to_string(),
        });
    }

    // 3. Failed Systemd Units (full untruncated Id + ActiveState/SubState + Result + Timestamp)
    let failed_rows: Vec<InspectorItemRow> = if !failed_unit_details.is_empty() {
        failed_unit_details
            .iter()
            .enumerate()
            .map(|(idx, d)| {
                let state_desc = if d.sub_state != "unknown" && d.sub_state != d.active_state {
                    format!("{} ({}) · {}", d.active_state, d.sub_state, d.reason)
                } else {
                    d.reason.clone()
                };
                let detail = if d.changed_at != "-" {
                    format!("{state_desc} · {}", d.changed_at)
                } else {
                    state_desc
                };
                InspectorItemRow {
                    key: format!("fail-{idx}-{}", d.unit),
                    badge: d.active_state.to_ascii_uppercase(),
                    subject: d.unit.clone(),
                    detail,
                    age: d.changed_at.clone(),
                }
            })
            .collect()
    } else {
        failed_units
            .iter()
            .enumerate()
            .map(|(idx, u)| InspectorItemRow {
                key: format!("fail-{idx}-{}", u.key),
                badge: "FAILED".to_string(),
                subject: u.name.clone(),
                detail: if u.detail.trim().is_empty() {
                    "unknown".to_string()
                } else {
                    u.detail.clone()
                },
                age: "-".to_string(),
            })
            .collect()
    };

    let alerts_count = alert_rows.len() as u64;
    let inc_count = incidents_count.max(incident_rows.len()) as u64;
    let failed_count = failed_rows.len() as u64;

    let rows = match tab {
        InspectorTab::Alerts => alert_rows,
        InspectorTab::Incidents => incident_rows,
        InspectorTab::Failed => failed_rows,
    };

    let has_rows = !rows.is_empty();
    let is_empty = !has_rows;
    let row_badge_color = match tab {
        InspectorTab::Alerts | InspectorTab::Failed => "#E11D48EB".to_string(),
        InspectorTab::Incidents => "#D97706EB".to_string(),
    };

    InspectorState {
        active_tab: tab.as_str().to_string(),
        title: tab.title().to_string(),
        subtitle: tab.subtitle().to_string(),
        empty_message: tab.empty_message().to_string(),
        alerts_count,
        incidents_count: inc_count,
        failed_count,
        rows,
        alerts_tab_label: format!("Alerts ({alerts_count})"),
        incidents_tab_label: format!("Incidents ({inc_count})"),
        failed_tab_label: format!("Failed ({failed_count})"),
        has_rows,
        is_empty,
        row_badge_color,
        is_alerts_tab: tab == InspectorTab::Alerts,
        is_incidents_tab: tab == InspectorTab::Incidents,
        is_failed_tab: tab == InspectorTab::Failed,
    }
}

fn gauge_end_rad(pct: f64) -> f64 {
    -FRAC_PI_2 + (pct.clamp(0.0, 100.0) / 100.0) * TAU
}

fn three_tier_ram_colors(pct: f64) -> (String, String, String) {
    if pct >= 90.0 {
        ("#FB7185FF".into(), "#E11D48FF".into(), "#FB71858C".into())
    } else if pct >= 75.0 {
        ("#FBBF24FF".into(), "#F59E0BFF".into(), "#FBBF248C".into())
    } else {
        ("#38BDF8FF".into(), "#3B82F6FF".into(), "#38BDF88C".into())
    }
}

fn three_tier_disk_colors(pct: f64) -> (String, String, String) {
    if pct >= 90.0 {
        ("#FB7185FF".into(), "#E11D48FF".into(), "#FB71858C".into())
    } else if pct >= 75.0 {
        ("#FBBF24FF".into(), "#F59E0BFF".into(), "#FBBF248C".into())
    } else {
        ("#34D399FF".into(), "#10B981FF".into(), "#34D3998C".into())
    }
}

fn status_tier_color(compact_status: &str) -> String {
    match compact_status {
        "down" | "non-linux" => "#E11D48EB".into(),
        "partial" | "stale" | "degraded" | "no-mmdb" => "#D97706EB".into(),
        _ => "#2A365CDC".into(),
    }
}

fn compact_status_token(raw: &str) -> String {
    match raw {
        "unreachable" | "unreadable" | "failed" => "down".to_string(),
        "unsupported-os" => "non-linux".to_string(),
        "mmdb-missing" => "no-mmdb".to_string(),
        "mmdb-partial" => "partial".to_string(),
        other if other.starts_with("http-") => "down".to_string(),
        other => other.to_string(),
    }
}

fn normalize_game_service_row(row: &StatusRow) -> StatusRow {
    let is_up = matches!(row.status.as_str(), "up" | "live" | "demo" | "active");
    let status = if is_up { "up" } else { "down" }.to_string();
    let detail = if row.detail.is_empty() && !is_up {
        row.status.clone()
    } else {
        row.detail.clone()
    };
    StatusRow {
        key: row.key.clone(),
        name: row.name.clone(),
        status,
        detail,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_mind_projection(
    window: TimeWindow,
    now_s: i64,
    face: &FaceSnapshot,
    mind_telemetry: &BTreeMap<String, MindTelemetryEntry>,
    traces: &[MindTraceEntry],
    launches: &[String],
    units: &[StatusRow],
    failed_units: &[StatusRow],
    headline: &str,
    heartbeat_summary: &str,
    heartbeat_status: &str,
    heartbeat_observed_at_s: Option<i64>,
    qdrant_summary: &str,
) -> MindWidget {
    let mut trace_map: HashMap<&str, &MindTraceEntry> = HashMap::new();
    for t in traces {
        trace_map.insert(t.instance.as_str(), t);
    }

    // Collect failed units mapped by Mind instance name (mind-face@X, mind-mod@X, mind-self@X, huginn@X).
    let failed_by_mind = collect_failed_by_mind(units, failed_units);
    let spin_alerts = collect_active_spin_alerts(face, mind_telemetry, units, &failed_by_mind);

    // Huginn up count
    let huginn_units: Vec<&StatusRow> = units
        .iter()
        .filter(|u| u.name.starts_with("huginn@"))
        .collect();
    let huginn_up = huginn_units.iter().filter(|u| u.status == "active").count();
    let huginn_kpi = format!("{}/{} up", huginn_up, huginn_units.len());

    // Build ordered list of Mind names (canonical 8 + any extras seen in live faces, traces, or failed units).
    let mut ordered_names: Vec<String> = CANONICAL_MINDS.iter().map(|s| (*s).to_string()).collect();
    for slug in &face.ordered_slugs {
        if !ordered_names.iter().any(|n| n == slug) {
            ordered_names.push(slug.clone());
        }
    }
    for slug in mind_telemetry.keys() {
        if !ordered_names.iter().any(|n| n == slug) {
            ordered_names.push(slug.clone());
        }
    }
    for t in traces {
        if !ordered_names.iter().any(|n| n == &t.instance) {
            ordered_names.push(t.instance.clone());
        }
    }
    for inst in failed_by_mind.keys() {
        if !ordered_names.iter().any(|n| n == inst) {
            ordered_names.push(inst.clone());
        }
    }

    let extra_active_tele_faces = ordered_names
        .iter()
        .filter(|name| {
            !face.minds.contains_key(name.as_str())
                && !failed_by_mind.contains_key(name.as_str())
                && mind_telemetry.get(name.as_str()).is_some_and(|e| !e.is_stale)
                && !is_mind_unit_stopped(name, None, units)
        })
        .count();
    let live_faces_count = face.active_faces_count + extra_active_tele_faces;
    let has_live_faces = face.has_live_faces() || extra_active_tele_faces > 0;
    let max_face_turns = face
        .minds
        .values()
        .map(|m| m.turns_in_window)
        .max()
        .unwrap_or(0)
        .max(1);

    let mut busy_count = 0usize;
    let mut released_count = 0usize;
    let mut urgency_series = Vec::with_capacity(ordered_names.len());
    let mut minds = Vec::with_capacity(ordered_names.len());

    for name in &ordered_names {
        let failed_unit = failed_by_mind.get(name.as_str());
        let face_mind = face.minds.get(name.as_str());
        let trace = trace_map.get(name.as_str()).copied();
        let unit_stopped = is_mind_unit_stopped(name, face_mind, units);
        let active_tele = mind_telemetry
            .get(name.as_str())
            .filter(|e| !e.is_stale && failed_unit.is_none() && !unit_stopped);

        let urgency = if has_live_faces {
            if let Some(f) = face_mind {
                if f.turns_in_window > 0 {
                    ((f.turns_in_window as f64) / (max_face_turns as f64)).clamp(0.15, 1.0)
                } else if active_tele.is_some_and(|e| e.effective_daily_turns > 0) {
                    0.15
                } else if f.unit_active {
                    0.08
                } else {
                    0.0
                }
            } else if let Some(e) = active_tele {
                if e.effective_daily_turns > 0 {
                    0.15
                } else {
                    0.08
                }
            } else if let Some(t) = trace {
                t.urgency
            } else {
                0.0
            }
        } else {
            trace.map_or(0.0, |t| t.urgency)
        };
        urgency_series.push(urgency);

        if let Some(t) = trace {
            if t.busy {
                busy_count += 1;
            }
            if t.released {
                released_count += 1;
            }
        }

        let (state, activity, timing) = if let Some(unit_name) = failed_unit {
            ("FAIL".to_string(), format!("{unit_name} failed"), "ALERT".to_string())
        } else if unit_stopped {
            let age_str = face_mind
                .and_then(|f| f.last_turn_at_s)
                .map(|ts| format_compact_duration(now_s.saturating_sub(ts).max(0)))
                .unwrap_or_else(|| "-".to_string());
            let is_mod = face_mind.is_some_and(|f| f.is_mod)
                || units.iter().any(|u| u.name == format!("mind-mod@{name}"));
            let base = if is_mod { "mod stopped" } else { "face stopped" };
            let turns = face_mind.map_or(0, |f| f.turns_in_window);
            let act = if turns > 0 {
                format!("{base} · {} {}", turns, run_word(turns))
            } else {
                base.to_string()
            };
            ("STOP".to_string(), act, age_str)
        } else if let Some(tele) = active_tele {
            let tele_ts_s = tele.updated_at_unix_ms.div_euclid(1000);
            let best_ts = face_mind
                .and_then(|f| f.last_turn_at_s)
                .map_or(tele_ts_s, |jts| jts.max(tele_ts_s));
            let age_str = format_compact_duration(now_s.saturating_sub(best_ts).max(0));

            if let Some((err_ts_us, reason)) = face_mind
                .and_then(|f| f.last_error.as_ref())
                .filter(|(err_ts_us, _)| error_is_newer_than_telemetry(*err_ts_us, tele))
            {
                let err_ts_s = err_ts_us.div_euclid(1_000_000);
                let err_age = format_compact_duration(now_s.saturating_sub(err_ts_s).max(0));
                ("ERR".to_string(), reason.clone(), err_age)
            } else if spin_alerts.contains_key(name.as_str()) {
                (
                    "SPIN".to_string(),
                    format!("spin paused · {}/{}", tele.effective_daily_turns, tele.daily_turn_cap),
                    age_str,
                )
            } else if tele.daily_turn_cap > 0
                && tele.effective_daily_turns >= tele.daily_turn_cap
            {
                (
                    "CAP".to_string(),
                    format!("cap {}/{}", tele.effective_daily_turns, tele.daily_turn_cap),
                    age_str,
                )
            } else if tele.idle_streak > 0 {
                (
                    "IDLE".to_string(),
                    format!(
                        "idle x{} · {}/{}",
                        tele.idle_streak, tele.effective_daily_turns, tele.daily_turn_cap
                    ),
                    age_str,
                )
            } else {
                let ctx_k = (tele.context_tokens + 500) / 1000;
                let act = if tele.last_turn_tools > 0 {
                    format!(
                        "{ctx_k}k · {}t · {}/{}",
                        tele.last_turn_tools, tele.effective_daily_turns, tele.daily_turn_cap
                    )
                } else {
                    format!(
                        "{ctx_k}k · {}/{}",
                        tele.effective_daily_turns, tele.daily_turn_cap
                    )
                };
                ("ACTV".to_string(), act, age_str)
            }
        } else if let Some(f) = face_mind {
            let age_str = f
                .last_turn_at_s
                .map(|ts| format_compact_duration(now_s.saturating_sub(ts).max(0)))
                .unwrap_or_else(|| "-".to_string());
            let ctx_str = f
                .last_context_tokens
                .map(|ctx| format!("{}k ctx", (ctx + 500) / 1000));
            let with_ctx = |detail: String| match &ctx_str {
                Some(c) => format!("{c} · {detail}"),
                None => detail,
            };

            if !f.unit_active {
                let base = if f.is_mod { "mod stopped" } else { "face stopped" };
                let act = if f.turns_in_window > 0 {
                    format!("{base} · {} {}", f.turns_in_window, run_word(f.turns_in_window))
                } else {
                    base.to_string()
                };
                ("STOP".to_string(), act, age_str)
            } else if let Some((err_ts_us, reason)) = &f.last_error {
                let err_ts_s = err_ts_us.div_euclid(1_000_000);
                let err_age = format_compact_duration(now_s.saturating_sub(err_ts_s).max(0));
                ("ERR".to_string(), reason.clone(), err_age)
            } else if let Some(cap) = f.daily_cap_hit {
                let act = if f.turns_in_window > 0 {
                    format!("cap {cap} · {} {}", f.turns_in_window, run_word(f.turns_in_window))
                } else {
                    with_ctx(format!("cap {cap}"))
                };
                ("CAP".to_string(), act, age_str)
            } else if f.is_mod {
                let act = if f.turns_in_window > 0 {
                    with_ctx(format!(
                        "mod · {} {}",
                        f.turns_in_window,
                        run_word(f.turns_in_window)
                    ))
                } else {
                    with_ctx("mod idle".to_string())
                };
                ("MOD".to_string(), act, age_str)
            } else if let Some(streak) = f.idle_streak {
                let cd = f.next_cooldown_s.unwrap_or(0);
                let act = if f.turns_in_window > 0 {
                    format!("cd {cd}s · {} {}", f.turns_in_window, run_word(f.turns_in_window))
                } else {
                    with_ctx(format!("cd {cd}s (x{streak})"))
                };
                ("IDLE".to_string(), act, age_str)
            } else if f.turns_in_window > 0
                || f.last_turn_at_s
                    .is_some_and(|ts| now_s.saturating_sub(ts) <= 300)
            {
                let lt = f.last_tools.unwrap_or(0);
                (
                    "ACTV".to_string(),
                    with_ctx(format!(
                        "{lt}t · {} {}",
                        f.turns_in_window,
                        run_word(f.turns_in_window)
                    )),
                    age_str,
                )
            } else {
                let act = match &ctx_str {
                    Some(c) => format!("{c} · face up"),
                    None => "face up · quiet 24h".to_string(),
                };
                ("IDLE".to_string(), act, age_str)
            }
        } else if let Some(t) = trace {
            let st = if t.busy {
                "BUSY"
            } else if t.released {
                "WAIT"
            } else {
                "HELD"
            };
            let act = if !t.note.trim().is_empty() {
                t.note.trim().to_string()
            } else if !t.fill_reason.trim().is_empty() && t.fill_reason != "ok" {
                t.fill_reason.trim().to_string()
            } else if !t.filled_by.trim().is_empty() && t.filled_by != "none" {
                format!("via {}", t.filled_by.trim())
            } else if t.busy {
                "active turn".to_string()
            } else if t.released {
                "ready to run".to_string()
            } else {
                "waiting".to_string()
            };
            let time = if !t.busy && t.waited_s == 0 && t.idle_s > 0 {
                format_compact_duration(t.idle_s)
            } else if t.waited_s == 0 {
                if t.busy {
                    format!("u{:.1}", t.urgency)
                } else {
                    "no turns".to_string()
                }
            } else {
                format!("u{:.1} {}s", t.urgency, t.waited_s)
            };
            (st.to_string(), act, time)
        } else {
            let unit_active = units
                .iter()
                .find(|u| u.name == format!("huginn@{name}"))
                .map(|u| u.status.as_str())
                .unwrap_or("unknown");
            match unit_active {
                "active" if has_live_faces => (
                    "HUG".to_string(),
                    "huginn up · no face".to_string(),
                    "-".to_string(),
                ),
                "active" => (
                    "IDLE".to_string(),
                    "no heartbeat trace".to_string(),
                    "-".to_string(),
                ),
                "failed" => (
                    "FAIL".to_string(),
                    format!("huginn@{name} failed"),
                    "ALERT".to_string(),
                ),
                other => (
                    compact_status_token(other),
                    if has_live_faces {
                        "no face · no trace".to_string()
                    } else {
                        "no heartbeat trace".to_string()
                    },
                    "-".to_string(),
                ),
            }
        };

        minds.push(MindActivityRow {
            key: format!("mind-{name}"),
            name: name.clone(),
            state,
            activity,
            timing,
        });
    }

    let spin_only: Vec<&str> = spin_alerts.keys().map(String::as_str).collect();
    let total_alerts = failed_by_mind.len() + spin_only.len();
    let has_alert = total_alerts > 0;
    let alert_label = match (failed_by_mind.is_empty(), spin_only.is_empty()) {
        (true, true) => "healthy".to_string(),
        (false, true) => {
            let names: Vec<&str> = failed_by_mind.values().map(String::as_str).collect();
            format!("FAILED: {}", names.join(", "))
        }
        (true, false) => format!("SPIN: {}", spin_only.join(", ")),
        (false, false) => {
            let names: Vec<&str> = failed_by_mind.values().map(String::as_str).collect();
            format!("FAILED: {}; SPIN: {}", names.join(", "), spin_only.join(", "))
        }
    };
    let alert_pill_label = if total_alerts == 1 {
        "1 ALERT \u{203A}".to_string()
    } else if total_alerts > 1 {
        format!("{total_alerts} ALERTS \u{203A}")
    } else {
        String::new()
    };
    let alert_badges = if has_alert {
        vec![BadgeRow {
            key: "mind-alert".to_string(),
            text: if total_alerts == 1 {
                "1 ALERT".to_string()
            } else {
                format!("{total_alerts} ALERTS")
            },
        }]
    } else {
        Vec::new()
    };

    let total_minds = ordered_names.len();
    let (busy_kpi, released_kpi, launches_kpi, projected_hb_summary) = if has_live_faces {
        let hb_part = match heartbeat_status {
            "stale" => match heartbeat_observed_at_s {
                Some(obs) => format!(
                    "hb stale {}",
                    format_compact_duration(now_s.saturating_sub(obs).max(0))
                ),
                None => "hb stale".to_string(),
            },
            "live" => heartbeat_summary.to_string(),
            "demo" => "hb demo".to_string(),
            other => format!("hb {}", compact_status_token(other)),
        };
        let face_word = if live_faces_count == 1 {
            "face"
        } else {
            "faces"
        };
        let summary = format!(
            "{} {face_word} · {} {} ({}) · {hb_part}",
            live_faces_count,
            face.total_turns_in_window,
            run_word(face.total_turns_in_window),
            window.as_str()
        );
        (
            format!("{} live", live_faces_count),
            format!("{} ({})", face.total_turns_in_window, window.as_str()),
            format!("{} ({})", face.total_tools_in_window, window.as_str()),
            summary,
        )
    } else {
        (
            format!("{busy_count}/{total_minds} busy"),
            format!("{released_count} rel"),
            format!("{} runs", launches.len()),
            heartbeat_summary.to_string(),
        )
    };

    let recent_launches: Vec<KVRow> = if has_live_faces {
        face.recent_turns
            .iter()
            .take(3)
            .enumerate()
            .map(|(idx, t)| {
                let age = format_compact_duration(now_s.saturating_sub(t.ts_s).max(0));
                let value = if t.failed {
                    format!("err · {age}")
                } else if t.tools == Some(0) && t.is_mod {
                    format!("mod · {age}")
                } else if t.tools == Some(0) {
                    format!("idle · {age}")
                } else if let Some(tools) = t.tools {
                    format!("{tools}t · {age}")
                } else {
                    age
                };
                KVRow {
                    key: format!("turn-{idx}-{}", t.slug),
                    label: t.slug.clone(),
                    value,
                }
            })
            .collect()
    } else {
        launches
            .iter()
            .take(3)
            .enumerate()
            .map(|(idx, raw)| {
                if let Some((who, run)) = raw.split_once(':') {
                    KVRow {
                        key: format!("launch-{idx}-{raw}"),
                        label: who.to_string(),
                        value: run.to_string(),
                    }
                } else {
                    KVRow {
                        key: format!("launch-{idx}-{raw}"),
                        label: raw.clone(),
                        value: "launched".to_string(),
                    }
                }
            })
            .collect()
    };

    // Put failed Mind units first so they are immediately visible inside the 2x2 Systemd Units list.
    let mut projected_units: Vec<StatusRow> = Vec::with_capacity(5);
    for u in failed_units.iter().chain(units.iter()) {
        if u.status == "failed" && extract_mind_instance(&u.name).is_some() {
            let compact_name = compact_mind_unit_name(&u.name);
            if !projected_units.iter().any(|p| p.name == compact_name) {
                let mut row = u.clone();
                row.name = compact_name;
                projected_units.push(row);
            }
        }
    }
    for u in units {
        if projected_units.len() >= 5 {
            break;
        }
        let compact_name = compact_mind_unit_name(&u.name);
        if !projected_units.iter().any(|p| p.name == compact_name) {
            let mut row = u.clone();
            row.name = compact_name;
            row.status = compact_status_token(&row.status);
            projected_units.push(row);
        }
    }
    projected_units.truncate(5);

    MindWidget {
        headline: headline.to_string(),
        busy_kpi,
        released_kpi,
        launches_kpi,
        huginn_kpi,
        alert_label,
        has_alert,
        qdrant_summary: qdrant_summary.to_string(),
        heartbeat_summary: projected_hb_summary,
        urgency_series,
        minds,
        recent_launches,
        units: projected_units,
        alert_badges,
        alert_pill_label,
    }
}

fn run_word(n: usize) -> &'static str {
    if n == 1 { "run" } else { "runs" }
}

fn compact_mind_unit_name(unit: &str) -> String {
    unit.strip_prefix("mind-")
        .or_else(|| unit.strip_prefix("persona-"))
        .unwrap_or(unit)
        .to_string()
}

fn format_compact_rate(rate_per_min: f64) -> String {
    if !rate_per_min.is_finite() || rate_per_min <= 0.0 {
        return "0".to_string();
    }
    let rounded = rate_per_min.round();
    if rounded >= 1_000_000.0 {
        format!("{:.1}M", (rounded / 100_000.0).round() / 10.0)
    } else if rounded >= 1_000.0 {
        format!("{:.1}k", (rounded / 100.0).round() / 10.0)
    } else {
        format!("{rounded:.0}")
    }
}

fn format_compact_duration(secs: i64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3_600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        format!("{}h", secs / 3_600)
    } else {
        format!("{}d", secs / 86_400)
    }
}

fn extract_mind_instance(unit: &str) -> Option<&str> {
    for prefix in ["mind-self@", "mind-face@", "mind-mod@", "huginn@"] {
        if let Some(rest) = unit.strip_prefix(prefix) {
            let clean = rest.strip_suffix(".service").unwrap_or(rest);
            if !clean.is_empty() {
                return Some(clean);
            }
        }
    }
    None
}

#[derive(Default)]
struct CollectorHealth {
    last_ok_at_s: Option<i64>,
    last_err: Option<String>,
}

impl CollectorHealth {
    fn mark_ok(&mut self, now_s: i64) {
        self.last_ok_at_s = Some(now_s);
        self.last_err = None;
    }

    fn mark_degraded(&mut self, now_s: i64, err: impl Into<String>) {
        self.last_ok_at_s = Some(now_s);
        self.last_err = Some(err.into());
    }

    fn mark_err(&mut self, err: impl Into<String>) {
        self.last_err = Some(err.into());
    }

    fn status(&self, now_s: i64, stale_after_s: u64, fallback_err_status: &str) -> (String, String) {
        match (self.last_ok_at_s, &self.last_err) {
            (Some(ok_at), None) => {
                let age = now_s.saturating_sub(ok_at) as u64;
                if age > stale_after_s {
                    ("stale".to_string(), format!("last ok {age}s ago"))
                } else {
                    ("live".to_string(), format!("ok ({age}s ago)"))
                }
            }
            (Some(ok_at), Some(err)) => {
                let age = now_s.saturating_sub(ok_at) as u64;
                if age > stale_after_s {
                    ("stale".to_string(), err.clone())
                } else {
                    ("degraded".to_string(), err.clone())
                }
            }
            (None, Some(err)) => (fallback_err_status.to_string(), err.clone()),
            (None, None) => ("init".to_string(), "pending first poll".to_string()),
        }
    }
}

pub struct LiveCollector {
    cfg: CollectorConfig,
    nginx: NginxTailer,
    nginx_health: CollectorHealth,
    forge_passed: Option<NginxTailer>,
    forge_passed_health: CollectorHealth,
    anubis: AnubisTracker,
    anubis_health: CollectorHealth,
    http_snap: HttpProbesSnapshot,
    http_health: CollectorHealth,
    sys_snap: HostAndUnitsSnapshot,
    sys_health: CollectorHealth,
    face: FaceActivityTracker,
    face_health: CollectorHealth,
    mind_telemetry: MindTelemetryReadout,
    cc_snap: CultCacheReadout,
    hb_health: CollectorHealth,
    inc_health: CollectorHealth,
    player_history: VecDeque<f64>,
    load_history: VecDeque<f64>,
    last_slow_poll: Option<Instant>,
    last_face_poll: Option<Instant>,
}

impl LiveCollector {
    pub fn new(cfg: CollectorConfig) -> Self {
        let geoip = GeoIpLookup::open(cfg.geoip_country.as_deref(), cfg.geoip_asn.as_deref());
        let nginx = NginxTailer::new(cfg.nginx_log.clone(), geoip);
        let forge_passed = cfg
            .forge_passed_log
            .clone()
            .map(NginxTailer::new_forge_passed);
        let anubis = AnubisTracker::new(&cfg.anubis_metrics);
        let sys_snap = collect_host_and_units();
        Self {
            cfg,
            nginx,
            nginx_health: CollectorHealth::default(),
            forge_passed,
            forge_passed_health: CollectorHealth::default(),
            anubis,
            anubis_health: CollectorHealth::default(),
            http_snap: HttpProbesSnapshot::default(),
            http_health: CollectorHealth::default(),
            sys_snap,
            sys_health: CollectorHealth::default(),
            face: FaceActivityTracker::new(),
            face_health: CollectorHealth::default(),
            mind_telemetry: MindTelemetryReadout::default(),
            cc_snap: CultCacheReadout::default(),
            hb_health: CollectorHealth::default(),
            inc_health: CollectorHealth::default(),
            player_history: VecDeque::with_capacity(32),
            load_history: VecDeque::with_capacity(32),
            last_slow_poll: None,
            last_face_poll: None,
        }
    }

    pub fn poll_once(&mut self, now_s: i64) -> TelemetrySource {
        match self.nginx.poll() {
            Ok(_) => self.nginx_health.mark_ok(now_s),
            Err(err) => self.nginx_health.mark_err(err),
        }
        if let Some(fp) = &mut self.forge_passed {
            match fp.poll() {
                Ok(_) => self.forge_passed_health.mark_ok(now_s),
                Err(err) => self.forge_passed_health.mark_err(err),
            }
        }

        let slow_due = self
            .last_slow_poll
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(5));
        if slow_due {
            self.last_slow_poll = Some(Instant::now());

            self.http_snap = probe_all_local();
            if self.http_snap.probes_ok > 0 {
                self.http_health.mark_ok(now_s);
            } else {
                self.http_health.mark_err("all local HTTP probes unreachable");
            }
            push_bounded(&mut self.player_history, f64::from(self.http_snap.total_players), 30);

            if self.anubis.is_configured() {
                let (ok, total, err) = self.anubis.poll(now_s);
                update_anubis_health(&mut self.anubis_health, ok, total, err, now_s);
            }

            self.sys_snap = collect_host_and_units();
            if self.sys_snap.systemctl_ok {
                self.sys_health.mark_ok(now_s);
            } else if let Some(err) = &self.sys_snap.detail_err {
                self.sys_health.mark_err(err.clone());
            }
            push_bounded(&mut self.load_history, self.sys_snap.load1, 30);

            self.mind_telemetry = read_mind_telemetry_dir(&self.cfg.mind_telemetry_dir, now_s);

            if !self.cfg.no_face_journal {
                let face_due = self
                    .last_face_poll
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(30));
                if face_due {
                    self.last_face_poll = Some(Instant::now());
                    let face_poll = self.face.poll(&self.sys_snap.face_unit_ids, now_s);
                    update_face_health(&mut self.face_health, &face_poll, &self.sys_snap, now_s);
                }
            }

            self.cc_snap =
                read_cultcache_snapshots_at(&self.cfg.heartbeat_cc, &self.cfg.incidents_cc, now_s);
            update_cultcache_health(
                &mut self.hb_health,
                &mut self.inc_health,
                &self.cc_snap,
                now_s,
            );
        }

        let stale_s = self.cfg.stale_after_s;
        let (nginx_st, nginx_dt) = self.nginx_health.status(now_s, stale_s, "unreadable");
        let (http_st, http_dt) = self.http_health.status(now_s, stale_s, "unreachable");
        let (sys_st, sys_dt) = self.sys_health.status(now_s, stale_s, &self.sys_snap.status);
        let (face_st, face_dt) = if self.cfg.no_face_journal {
            (
                "off".to_string(),
                "disabled via --no-face-journal".to_string(),
            )
        } else {
            self.face_health
                .status(now_s, stale_s.max(65), "unreachable")
        };
        let (hb_row, inc_row) = cultcache_status_rows(
            &self.hb_health,
            &self.inc_health,
            &self.cc_snap,
            now_s,
            stale_s,
        );

        let mut forge_checks = self.http_snap.forge_checks.clone();
        forge_checks.push(self.sys_snap.forge_runner.clone());

        let mind_headline = format!(
            "{}/{} units active · {} face units · heartbeat {}",
            self.sys_snap.active_mind_count,
            self.sys_snap.mind_units.len(),
            self.sys_snap.face_unit_ids.len(),
            self.cc_snap.heartbeat_status
        );

        let mut collectors = vec![
            StatusRow {
                key: "nginx".to_string(),
                name: "nginx-tail".to_string(),
                status: nginx_st.clone(),
                detail: nginx_dt,
            },
            StatusRow {
                key: "geoip".to_string(),
                name: "geoip-mmdb".to_string(),
                status: self.nginx.geoip_status().to_string(),
                detail: "DB-IP / MaxMind".to_string(),
            },
            StatusRow {
                key: "http".to_string(),
                name: "http-probes".to_string(),
                status: http_st.clone(),
                detail: http_dt,
            },
            StatusRow {
                key: "systemd".to_string(),
                name: "systemd-units".to_string(),
                status: sys_st,
                detail: sys_dt,
            },
            StatusRow {
                key: "face-journal".to_string(),
                name: "face-journal".to_string(),
                status: face_st,
                detail: face_dt,
            },
            StatusRow {
                key: "mind-telemetry".to_string(),
                name: "mind-telemetry".to_string(),
                status: self.mind_telemetry.status.clone(),
                detail: self.mind_telemetry.detail.clone(),
            },
            hb_row,
            inc_row,
        ];
        if self.forge_passed.is_some() {
            let (fp_st, fp_dt) = self
                .forge_passed_health
                .status(now_s, stale_s, "unreadable");
            collectors.push(StatusRow {
                key: "forge-passed".to_string(),
                name: "forge-passed-log".to_string(),
                status: fp_st,
                detail: fp_dt,
            });
        }
        if self.anubis.is_configured() {
            let (an_st, an_dt) = self.anubis_health.status(now_s, stale_s, "unreachable");
            collectors.push(StatusRow {
                key: "anubis".to_string(),
                name: "anubis-metrics".to_string(),
                status: an_st,
                detail: an_dt,
            });
        }

        let mut traffic = WindowSummaries::from_rings(&self.nginx.rings, now_s);
        if let Some(fp) = &self.forge_passed {
            if fp.lines_parsed > 0 || self.forge_passed_health.last_ok_at_s.is_some() {
                let passed_sums = WindowSummaries::from_rings(&fp.rings, now_s);
                traffic.apply_forge_passed(&passed_sums);
            }
        }
        let anubis = self.anubis.summaries(now_s, stale_s);

        let mut player_series: Vec<f64> = self.player_history.iter().copied().collect();
        if player_series.len() < 2 {
            let v = f64::from(self.http_snap.total_players);
            player_series = vec![v, v];
        }
        let mut load_series: Vec<f64> = self.load_history.iter().copied().collect();
        if load_series.len() < 2 {
            load_series = vec![self.sys_snap.load1, self.sys_snap.load1];
        }

        TelemetrySource {
            mode_label: "LIVE".to_string(),
            observed_at_s: now_s,
            traffic,
            anubis,
            traffic_status: nginx_st,
            geoip_status: self.nginx.geoip_status().to_string(),
            forge_status: http_st.clone(),
            forgejo_version: self.http_snap.forgejo_version.clone(),
            forge_checks,
            games_status: if self.http_snap.lobbies_status == "live" {
                "live".to_string()
            } else {
                http_st
            },
            total_players: self.http_snap.total_players,
            total_capacity: self.http_snap.total_capacity,
            avg_ping_ms: self.http_snap.avg_ping_ms,
            player_series,
            lobbies: self.http_snap.lobbies.clone(),
            game_services: self.http_snap.game_services.clone(),
            incidents_summary: self.cc_snap.incidents_summary.clone(),
            incidents_count: self.cc_snap.incidents_count,
            incidents: self.cc_snap.incidents.clone(),
            mind_headline,
            heartbeat_summary: self.cc_snap.heartbeat_summary.clone(),
            heartbeat_status: self.cc_snap.heartbeat_status.clone(),
            heartbeat_observed_at_s: self.cc_snap.heartbeat_observed_at_s,
            qdrant_summary: self.http_snap.qdrant_summary.clone(),
            mind_traces: self.cc_snap.traces.clone(),
            mind_launches: self.cc_snap.launches.clone(),
            mind_units: self.sys_snap.mind_units.clone(),
            mind_telemetry: self.mind_telemetry.clone(),
            face_data: self.face.data(),
            hostname: self.sys_snap.hostname.clone(),
            host_headline: self.sys_snap.headline.clone(),
            host_status: self.sys_snap.status.clone(),
            load_kpi: self.sys_snap.load_kpi.clone(),
            ram_kpi: self.sys_snap.ram_kpi.clone(),
            ram_bar: self.sys_snap.ram_bar.clone(),
            ram_pct: self.sys_snap.ram_pct,
            disk_kpi: self.sys_snap.disk_kpi.clone(),
            disk_bar: self.sys_snap.disk_bar.clone(),
            disk_pct: self.sys_snap.disk_pct,
            uptime_kpi: self.sys_snap.uptime_kpi.clone(),
            load_series,
            failed_units: self.sys_snap.failed_units.clone(),
            failed_unit_details: self.sys_snap.failed_unit_details.clone(),
            collectors,
        }
    }
}

fn push_bounded(buf: &mut VecDeque<f64>, val: f64, cap: usize) {
    if buf.len() >= cap {
        buf.pop_front();
    }
    buf.push_back(val);
}

/// Spawns the background collector loop (2s cadence) invoking `on_source` with each new
/// `TelemetrySource`.
pub fn spawn_collector_loop(
    cfg: CollectorConfig,
    shutdown: Arc<AtomicBool>,
    mut on_source: impl FnMut(TelemetrySource) + Send + 'static,
) -> thread::JoinHandle<()> {
    thread::Builder::new()
        .name("ygg-dash-collector".to_string())
        .spawn(move || {
            let mut demo = cfg.demo.then(DemoGenerator::new);
            let mut live = (!cfg.demo).then(|| LiveCollector::new(cfg.clone()));

            while !shutdown.load(Ordering::Relaxed) {
                let now_s = Utc::now().timestamp();
                let source = if let Some(d) = &mut demo {
                    d.next_source(now_s)
                } else if let Some(l) = &mut live {
                    l.poll_once(now_s)
                } else {
                    break;
                };
                on_source(source);

                for _ in 0..20 {
                    if shutdown.load(Ordering::Relaxed) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
        })
        .expect("spawn collector thread")
}

fn update_anubis_health(
    health: &mut CollectorHealth,
    ok: usize,
    total: usize,
    err: Option<String>,
    now_s: i64,
) {
    if total > 0 && ok == total {
        health.mark_ok(now_s);
    } else if ok > 0 {
        let detail = err.unwrap_or_else(|| "endpoint error".to_string());
        health.mark_degraded(now_s, format!("{ok}/{total} ok: {detail}"));
    } else {
        health.mark_err(err.unwrap_or_else(|| format!("0/{total} anubis metrics reachable")));
    }
}

fn update_face_health(
    health: &mut CollectorHealth,
    poll: &FacePollResult,
    sys_snap: &HostAndUnitsSnapshot,
    now_s: i64,
) {
    if !poll.supported {
        health.mark_err("unsupported-os");
    } else if poll.polled == 0 {
        if sys_snap.systemctl_ok {
            health.mark_ok(now_s);
        } else {
            health.mark_err("no face units");
        }
    } else if poll.ok == poll.polled {
        health.mark_ok(now_s);
    } else if poll.ok > 0 {
        let detail = poll
            .err
            .clone()
            .unwrap_or_else(|| "partial journalctl error".to_string());
        health.mark_degraded(now_s, format!("{}/{} ok: {detail}", poll.ok, poll.polled));
    } else {
        health.mark_err(
            poll.err
                .clone()
                .unwrap_or_else(|| format!("0/{} journalctl ok", poll.polled)),
        );
    }
}

fn update_cultcache_health(
    hb_health: &mut CollectorHealth,
    inc_health: &mut CollectorHealth,
    cc_snap: &CultCacheReadout,
    now_s: i64,
) {
    if cc_snap.heartbeat_status == "live" {
        hb_health.mark_ok(now_s);
    } else if cc_snap.heartbeat_status == "stale" {
        hb_health.mark_err(cc_snap.heartbeat_summary.clone());
    } else {
        hb_health.mark_err(format!("hb={}", cc_snap.heartbeat_status));
    }
    if cc_snap.incidents_status == "live" {
        inc_health.mark_ok(now_s);
    } else {
        inc_health.mark_err(format!("inc={}", cc_snap.incidents_status));
    }
}

fn cultcache_status_rows(
    hb_health: &CollectorHealth,
    inc_health: &CollectorHealth,
    cc_snap: &CultCacheReadout,
    now_s: i64,
    stale_s: u64,
) -> (StatusRow, StatusRow) {
    let (hb_st, hb_dt) = if cc_snap.heartbeat_status == "stale" {
        ("stale".to_string(), cc_snap.heartbeat_summary.clone())
    } else {
        hb_health.status(now_s, stale_s, &cc_snap.heartbeat_status)
    };
    let (inc_st, inc_dt) = inc_health.status(now_s, stale_s, &cc_snap.incidents_status);
    (
        StatusRow {
            key: "heartbeat-cc".to_string(),
            name: "heartbeat.cc".to_string(),
            status: hb_st,
            detail: hb_dt,
        },
        StatusRow {
            key: "incidents-cc".to_string(),
            name: "incidents.cc".to_string(),
            status: inc_st,
            detail: inc_dt,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cultcache_collectors_report_distinct_status_and_detail() {
        let mut hb_health = CollectorHealth::default();
        let mut inc_health = CollectorHealth::default();
        let snap = CultCacheReadout {
            heartbeat_summary: "2 active".to_string(),
            heartbeat_status: "live".to_string(),
            incidents_summary: "unreadable".to_string(),
            incidents_status: "unreadable".to_string(),
            ..CultCacheReadout::default()
        };

        update_cultcache_health(&mut hb_health, &mut inc_health, &snap, 1000);
        let (hb_row, inc_row) = cultcache_status_rows(&hb_health, &inc_health, &snap, 1000, 30);

        assert_eq!(hb_row.status, "live");
        assert_eq!(hb_row.detail, "ok (0s ago)");
        assert_eq!(inc_row.status, "unreadable");
        assert_eq!(inc_row.detail, "inc=unreadable");
        assert_ne!(hb_row.detail, inc_row.detail);
    }

    #[test]
    fn failed_systemd_unit_upgrades_mind_to_failed_alert() {
        let traces = vec![
            MindTraceEntry {
                instance: "eureka".to_string(),
                urgency: 0.85,
                busy: true,
                released: false,
                waited_s: 14,
                idle_s: 0,
                filled_by: "quota".to_string(),
                fill_reason: "ok".to_string(),
                note: "triaging PR".to_string(),
            },
            MindTraceEntry {
                instance: "void".to_string(),
                urgency: 0.40,
                busy: false,
                released: false,
                waited_s: 90,
                idle_s: 300,
                filled_by: "none".to_string(),
                fill_reason: "held".to_string(),
                note: "".to_string(),
            },
        ];
        let failed = vec![StatusRow {
            key: "failed-mind-self@void".to_string(),
            name: "mind-self@void".to_string(),
            status: "failed".to_string(),
            detail: "failed · exit-code".to_string(),
        }];
        let widget = build_mind_projection(
            TimeWindow::M5,
            1_798_600_000,
            &FaceSnapshot::default(),
            &BTreeMap::new(),
            &traces,
            &["eureka:run:42".to_string()],
            &[],
            &failed,
            "headline",
            "hb",
            "live",
            None,
            "qdrant",
        );
        assert!(widget.has_alert);
        assert!(widget.alert_label.contains("mind-self@void"));
        let void_row = widget.minds.iter().find(|m| m.name == "void").unwrap();
        assert_eq!(void_row.state, "FAIL");
        let eureka_row = widget.minds.iter().find(|m| m.name == "eureka").unwrap();
        assert_eq!(eureka_row.state, "BUSY");
        assert_eq!(eureka_row.activity, "triaging PR");
    }

    #[test]
    fn non_canonical_failed_mind_unit_appears_in_minds_rows() {
        let failed = vec![StatusRow {
            key: "failed-mind-face@sentinel".to_string(),
            name: "mind-face@sentinel".to_string(),
            status: "failed".to_string(),
            detail: "failed · exit-code".to_string(),
        }];
        let widget = build_mind_projection(
            TimeWindow::M5,
            1_798_600_000,
            &FaceSnapshot::default(),
            &BTreeMap::new(),
            &[],
            &[],
            &[],
            &failed,
            "headline",
            "hb",
            "live",
            None,
            "qdrant",
        );
        assert!(widget.has_alert);
        assert!(widget.alert_label.contains("mind-face@sentinel"));
        assert!(widget.alert_badges.iter().any(|b| b.text == "1 ALERT"));
        assert!(widget.units.iter().any(|u| u.name == "face@sentinel" && u.status == "failed"));
        let sentinel = widget
            .minds
            .iter()
            .find(|m| m.name == "sentinel")
            .expect("non-canonical failed unit must appear in minds rows");
        assert_eq!(sentinel.state, "FAIL");
        assert_eq!(sentinel.timing, "ALERT");
        assert!(sentinel.activity.contains("mind-face@sentinel"));
    }

    #[test]
    fn live_mind_projection_strips_unit_prefixes_and_formats_compact_idle() {
        let traces = vec![
            MindTraceEntry {
                instance: "eureka".to_string(),
                urgency: 1.0,
                busy: true,
                released: true,
                waited_s: 0,
                idle_s: 0,
                filled_by: String::new(),
                fill_reason: "addressed · running".to_string(),
                note: String::new(),
            },
            MindTraceEntry {
                instance: "libby".to_string(),
                urgency: 0.062,
                busy: false,
                released: true,
                waited_s: 0,
                idle_s: 240,
                filled_by: String::new(),
                fill_reason: "score 5.027".to_string(),
                note: String::new(),
            },
            MindTraceEntry {
                instance: "nibu".to_string(),
                urgency: 0.05,
                busy: false,
                released: true,
                waited_s: 0,
                idle_s: 7200,
                filled_by: String::new(),
                fill_reason: "score 2.100".to_string(),
                note: String::new(),
            },
            MindTraceEntry {
                instance: "weksa".to_string(),
                urgency: 0.05,
                busy: false,
                released: true,
                waited_s: 0,
                idle_s: 259200,
                filled_by: String::new(),
                fill_reason: "score 1.500".to_string(),
                note: String::new(),
            },
            MindTraceEntry {
                instance: "aqua".to_string(),
                urgency: 0.0,
                busy: false,
                released: true,
                waited_s: 0,
                idle_s: 0,
                filled_by: String::new(),
                fill_reason: "released · eligible".to_string(),
                note: String::new(),
            },
        ];
        let units = vec![
            StatusRow {
                key: "mind-face@nibu".to_string(),
                name: "mind-face@nibu".to_string(),
                status: "active".to_string(),
                detail: "running".to_string(),
            },
            StatusRow {
                key: "mind-face@weksa".to_string(),
                name: "mind-face@weksa".to_string(),
                status: "active".to_string(),
                detail: "running".to_string(),
            },
            StatusRow {
                key: "mind-mod@void".to_string(),
                name: "mind-mod@void".to_string(),
                status: "active".to_string(),
                detail: "running".to_string(),
            },
            StatusRow {
                key: "mind-heartbeat".to_string(),
                name: "mind-heartbeat".to_string(),
                status: "active".to_string(),
                detail: "running".to_string(),
            },
            StatusRow {
                key: "persona-matrix-mouth".to_string(),
                name: "persona-matrix-mouth".to_string(),
                status: "active".to_string(),
                detail: "running".to_string(),
            },
        ];
        let widget = build_mind_projection(
            TimeWindow::M5,
            1_798_600_000,
            &FaceSnapshot::default(),
            &BTreeMap::new(),
            &traces,
            &["eureka".to_string()],
            &units,
            &[],
            "headline",
            "tempo 120s · 1/8 busy · 8 rel · 1 run",
            "live",
            None,
            "Qdrant: 9 collections (green)",
        );

        let unit_names: Vec<&str> = widget.units.iter().map(|u| u.name.as_str()).collect();
        assert_eq!(
            unit_names,
            vec!["face@nibu", "face@weksa", "mod@void", "heartbeat", "matrix-mouth"]
        );

        let row = |name: &str| widget.minds.iter().find(|m| m.name == name).unwrap();
        assert_eq!(row("eureka").timing, "u1.0");
        assert_eq!(row("libby").timing, "4m");
        assert_eq!(row("nibu").timing, "2h");
        assert_eq!(row("weksa").timing, "3d");
        assert_eq!(row("aqua").timing, "no turns");
        assert!(widget.urgency_series.iter().filter(|&&v| v > 0.0).count() == 4);
    }

    #[test]
    fn stale_heartbeat_cc_records_stale_collector_and_projects_live_faces_by_window() {
        let now_s = 1_798_600_000_i64;
        let stale_obs = now_s - 28 * 86_400;

        // Even after a prior live poll, transitioning to stale immediately surfaces status == "stale".
        let mut hb_health = CollectorHealth::default();
        let mut inc_health = CollectorHealth::default();
        hb_health.mark_ok(now_s - 5);
        let stale_cc = CultCacheReadout {
            heartbeat_summary: "heartbeat.cc stale (28d ago)".to_string(),
            heartbeat_status: "stale".to_string(),
            heartbeat_observed_at_s: Some(stale_obs),
            incidents_summary: "incidents.cc: 0 envelopes".to_string(),
            incidents_status: "live".to_string(),
            ..CultCacheReadout::default()
        };
        update_cultcache_health(&mut hb_health, &mut inc_health, &stale_cc, now_s);
        let (hb_row, _inc_row) =
            cultcache_status_rows(&hb_health, &inc_health, &stale_cc, now_s, 30);
        assert_eq!(hb_row.status, "stale");
        assert!(hb_row.detail.contains("28d ago"));

        // Live Face telemetry with stale heartbeat.cc (empty traces!) projects ACTV/IDLE/MOD/HUG/FAIL.
        let mut tracker = FaceActivityTracker::new();
        tracker.ingest_lines_for_unit(
            "mind-face@nibu.service",
            &[
                serde_json::json!({
                    "_SYSTEMD_UNIT": "mind-face@nibu.service",
                    "__REALTIME_TIMESTAMP": format!("{}000000", now_s - 4_200),
                    "__CURSOR": "n0",
                    "MESSAGE": "mind-face: turn ok context=40000 input=500 cache_read=35000 output=100 tools=4",
                })
                .to_string(),
                serde_json::json!({
                    "_SYSTEMD_UNIT": "mind-face@nibu.service",
                    "__REALTIME_TIMESTAMP": format!("{}000000", now_s - 22),
                    "__CURSOR": "n1",
                    "MESSAGE": "mind-face: turn ok context=57189 input=2669 cache_read=53857 output=663 tools=15",
                })
                .to_string(),
            ]
            .join("\n"),
            now_s,
        );
        tracker.ingest_lines_for_unit(
            "mind-face@eureka.service",
            &[
                serde_json::json!({
                    "_SYSTEMD_UNIT": "mind-face@eureka.service",
                    "__REALTIME_TIMESTAMP": format!("{}000000", now_s - 180),
                    "__CURSOR": "e1",
                    "MESSAGE": "mind-face: turn ok context=42000 input=300 cache_read=39000 output=80 tools=0",
                })
                .to_string(),
                serde_json::json!({
                    "_SYSTEMD_UNIT": "mind-face@eureka.service",
                    "__REALTIME_TIMESTAMP": format!("{}000000", now_s - 180),
                    "__CURSOR": "e2",
                    "MESSAGE": "mind-face: continuous idle turn (tools=0) idle_streak=5 next_cooldown=300s",
                })
                .to_string(),
            ]
            .join("\n"),
            now_s,
        );
        tracker.ingest_lines_for_unit(
            "mind-mod@void.service",
            &serde_json::json!({
                "_SYSTEMD_UNIT": "mind-mod@void.service",
                "__REALTIME_TIMESTAMP": format!("{}000000", now_s - 3_600),
                "__CURSOR": "v1",
                "MESSAGE": "mind-face: turn ok context=18000 input=200 cache_read=16000 output=50 tools=0",
            })
            .to_string(),
            now_s,
        );

        let units = vec![
            StatusRow {
                key: "mind-face@eureka".to_string(),
                name: "mind-face@eureka".to_string(),
                status: "active".to_string(),
                detail: "running".to_string(),
            },
            StatusRow {
                key: "mind-face@nibu".to_string(),
                name: "mind-face@nibu".to_string(),
                status: "active".to_string(),
                detail: "running".to_string(),
            },
            StatusRow {
                key: "mind-face@weksa".to_string(),
                name: "mind-face@weksa".to_string(),
                status: "active".to_string(),
                detail: "running".to_string(),
            },
            StatusRow {
                key: "mind-mod@void".to_string(),
                name: "mind-mod@void".to_string(),
                status: "active".to_string(),
                detail: "running".to_string(),
            },
            StatusRow {
                key: "huginn@libby".to_string(),
                name: "huginn@libby".to_string(),
                status: "active".to_string(),
                detail: "running".to_string(),
            },
        ];

        let face_5m = tracker
            .data()
            .project_window(TimeWindow::M5, now_s, &units, &[]);
        let widget_5m = build_mind_projection(
            TimeWindow::M5,
            now_s,
            &face_5m,
            &BTreeMap::new(),
            &[],
            &[],
            &units,
            &[],
            "headline",
            "heartbeat.cc stale (28d ago)",
            "stale",
            Some(stale_obs),
            "Qdrant: 9 collections (green)",
        );
        assert_eq!(widget_5m.busy_kpi, "4 live");
        assert_eq!(widget_5m.released_kpi, "2 (5m)");
        assert_eq!(widget_5m.launches_kpi, "15 (5m)");
        assert!(widget_5m.heartbeat_summary.contains("4 faces · 2 runs (5m) · hb stale 28d"));

        let row = |name: &str| widget_5m.minds.iter().find(|m| m.name == name).unwrap();
        assert_eq!(row("nibu").state, "ACTV");
        assert_eq!(row("nibu").activity, "57k ctx · 15t · 1 run");
        assert_eq!(row("nibu").timing, "22s");
        assert_eq!(row("eureka").state, "IDLE");
        assert_eq!(row("eureka").activity, "cd 300s · 1 run");
        assert_eq!(row("eureka").timing, "3m");
        assert_eq!(row("weksa").state, "IDLE");
        assert_eq!(row("weksa").activity, "face up · quiet 24h");
        assert_eq!(row("void").state, "MOD");
        assert_eq!(row("void").activity, "18k ctx · mod idle");
        assert_eq!(row("libby").state, "HUG");
        assert_eq!(row("libby").activity, "huginn up · no face");

        assert_eq!(widget_5m.recent_launches.len(), 3);
        assert_eq!(widget_5m.recent_launches[0].label, "nibu");
        assert_eq!(widget_5m.recent_launches[0].value, "15t · 22s");
        assert_eq!(widget_5m.recent_launches[1].label, "eureka");
        assert_eq!(widget_5m.recent_launches[1].value, "idle · 3m");
        assert_eq!(widget_5m.recent_launches[2].label, "void");
        assert_eq!(widget_5m.recent_launches[2].value, "mod · 1h");

        // Switching to 1h and 24h immediately updates turn/tool counts!
        let face_1h = tracker
            .data()
            .project_window(TimeWindow::H1, now_s, &units, &[]);
        let widget_1h = build_mind_projection(
            TimeWindow::H1,
            now_s,
            &face_1h,
            &BTreeMap::new(),
            &[],
            &[],
            &units,
            &[],
            "headline",
            "heartbeat.cc stale (28d ago)",
            "stale",
            Some(stale_obs),
            "Qdrant: 9 collections (green)",
        );
        assert_eq!(widget_1h.released_kpi, "3 (1h)");
        assert_eq!(widget_1h.launches_kpi, "15 (1h)");

        let face_24h = tracker
            .data()
            .project_window(TimeWindow::H24, now_s, &units, &[]);
        let widget_24h = build_mind_projection(
            TimeWindow::H24,
            now_s,
            &face_24h,
            &BTreeMap::new(),
            &[],
            &[],
            &units,
            &[],
            "headline",
            "heartbeat.cc stale (28d ago)",
            "stale",
            Some(stale_obs),
            "Qdrant: 9 collections (green)",
        );
        assert_eq!(widget_24h.released_kpi, "4 (24h)");
        assert_eq!(widget_24h.launches_kpi, "19 (24h)");

        // Stopped (inactive/dead) Face & Mod units with 24h events MUST project as STOP, never ACTV/IDLE!
        let stopped_units = vec![
            StatusRow {
                key: "mind-face@nibu".to_string(),
                name: "mind-face@nibu".to_string(),
                status: "inactive".to_string(),
                detail: "dead".to_string(),
            },
            StatusRow {
                key: "mind-mod@void".to_string(),
                name: "mind-mod@void".to_string(),
                status: "inactive".to_string(),
                detail: "dead".to_string(),
            },
        ];
        let stopped_snap = tracker
            .data()
            .project_window(TimeWindow::M5, now_s, &stopped_units, &[]);
        let stopped_widget = build_mind_projection(
            TimeWindow::M5,
            now_s,
            &stopped_snap,
            &BTreeMap::new(),
            &[],
            &[],
            &stopped_units,
            &[],
            "headline",
            "heartbeat.cc stale (28d ago)",
            "stale",
            Some(stale_obs),
            "Qdrant: 9 collections (green)",
        );
        let stopped_nibu = stopped_widget.minds.iter().find(|m| m.name == "nibu").unwrap();
        assert_eq!(stopped_nibu.state, "STOP");
        assert_eq!(stopped_nibu.activity, "face stopped · 1 run");
        assert_eq!(stopped_nibu.timing, "22s");
        let stopped_void = stopped_widget.minds.iter().find(|m| m.name == "void").unwrap();
        assert_eq!(stopped_void.state, "STOP");
        assert_eq!(stopped_void.activity, "mod stopped");
        assert_eq!(stopped_void.timing, "1h");
    }

    #[test]
    fn format_compact_rate_uses_k_notation_for_high_rates() {
        assert_eq!(format_compact_rate(0.0), "0");
        assert_eq!(format_compact_rate(2.0), "2");
        assert_eq!(format_compact_rate(387.0), "387");
        assert_eq!(format_compact_rate(999.4), "999");
        assert_eq!(format_compact_rate(1000.0), "1.0k");
        assert_eq!(format_compact_rate(12450.0), "12.5k");
    }

    #[test]
    fn anubis_partial_endpoint_failure_reports_degraded_with_error_detail() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let live_addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            use std::io::{Read, Write};
            if let Ok((mut sock, _)) = listener.accept() {
                let mut req = [0u8; 512];
                let _ = sock.read(&mut req);
                let body = "anubis_challenges_issued 10\n";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes());
            }
        });

        let dead_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_addr = dead_listener.local_addr().unwrap();
        drop(dead_listener);

        let mut tracker = AnubisTracker::new(&[
            format!("http://{live_addr}/metrics"),
            format!("http://{dead_addr}/metrics"),
        ]);
        let mut health = CollectorHealth::default();

        let (ok, total, err) = tracker.poll(1000);
        assert_eq!(ok, 1);
        assert_eq!(total, 2);
        assert!(err.is_some());
        update_anubis_health(&mut health, ok, total, err, 1000);

        let (st, dt) = health.status(1005, 60, "unreachable");
        assert_eq!(st, "degraded");
        assert!(dt.starts_with("1/2 ok:"), "expected 1/2 ok detail, got {dt:?}");

        // Recovery clears last_err and restores live status
        update_anubis_health(&mut health, 2, 2, None, 1010);
        let (st_ok, dt_ok) = health.status(1010, 60, "unreachable");
        assert_eq!(st_ok, "live");
        assert_eq!(dt_ok, "ok (0s ago)");

        handle.join().unwrap();
    }

    #[test]
    fn hybrid_mind_telemetry_projects_spin_cap_actv_idle_and_err_precedence() {
        let now_s = 1_798_650_200_i64;
        let mut tracker = FaceActivityTracker::new();
        // eureka has an older TurnFailed that is superseded by a newer status.json update
        tracker.ingest_lines_for_unit(
            "mind-face@eureka.service",
            &serde_json::json!({
                "_SYSTEMD_UNIT": "mind-face@eureka.service",
                "__REALTIME_TIMESTAMP": format!("{}000000", now_s - 90),
                "__CURSOR": "e1",
                "MESSAGE": "mind-face: turn failed (old timeout)",
            })
            .to_string(),
            now_s,
        );
        // kiko has a TurnFailed strictly newer than status.json
        tracker.ingest_lines_for_unit(
            "mind-face@kiko.service",
            &serde_json::json!({
                "_SYSTEMD_UNIT": "mind-face@kiko.service",
                "__REALTIME_TIMESTAMP": format!("{}000000", now_s - 10),
                "__CURSOR": "k1",
                "MESSAGE": "mind-face: turn failed (agy exited (1))",
            })
            .to_string(),
            now_s,
        );

        let units = vec![
            StatusRow {
                key: "mind-face@eureka".to_string(),
                name: "mind-face@eureka".to_string(),
                status: "active".to_string(),
                detail: "running".to_string(),
            },
            StatusRow {
                key: "mind-face@nibu".to_string(),
                name: "mind-face@nibu".to_string(),
                status: "active".to_string(),
                detail: "running".to_string(),
            },
            StatusRow {
                key: "mind-face@weksa".to_string(),
                name: "mind-face@weksa".to_string(),
                status: "active".to_string(),
                detail: "running".to_string(),
            },
            StatusRow {
                key: "mind-face@aqua".to_string(),
                name: "mind-face@aqua".to_string(),
                status: "active".to_string(),
                detail: "running".to_string(),
            },
            StatusRow {
                key: "mind-face@kiko".to_string(),
                name: "mind-face@kiko".to_string(),
                status: "active".to_string(),
                detail: "running".to_string(),
            },
        ];

        let mk_entry = |inst: &str,
                        age_s: i64,
                        daily: u64,
                        cap: u64,
                        ctx: u64,
                        idle: u32,
                        tools: u32,
                        spin_paused: bool| MindTelemetryEntry {
            instance: inst.to_string(),
            updated_at_unix_ms: (now_s - age_s) * 1000,
            utc_day: "2026-12-30".to_string(),
            effective_daily_turns: daily,
            daily_turn_cap: cap,
            context_tokens: ctx,
            flush_ceiling: 155_000,
            idle_streak: idle,
            spin_streak: if spin_paused { 4 } else { 0 },
            spin_paused,
            last_turn_tools: tools,
            last_turn_output_tokens: 34,
            last_spin_sig: spin_paused.then(|| "repeat:rg".to_string()),
            last_turn_kind: Some("self_directed".to_string()),
            age_s,
            is_stale: age_s > 600,
        };

        let mut tele = BTreeMap::new();
        tele.insert("eureka".to_string(), mk_entry("eureka", 15, 1042, 3000, 140_345, 0, 5, false));
        tele.insert("nibu".to_string(), mk_entry("nibu", 30, 811, 3000, 92_000, 4, 0, false));
        tele.insert("weksa".to_string(), mk_entry("weksa", 45, 512, 3000, 64_000, 0, 0, true));
        tele.insert("aqua".to_string(), mk_entry("aqua", 60, 3000, 3000, 44_000, 0, 0, false));
        tele.insert("kiko".to_string(), mk_entry("kiko", 40, 200, 3000, 33_000, 0, 2, false));

        let face_snap = tracker.data().project_window(TimeWindow::M5, now_s, &units, &[]);
        let widget = build_mind_projection(
            TimeWindow::M5,
            now_s,
            &face_snap,
            &tele,
            &[],
            &[],
            &units,
            &[],
            "headline",
            "hb",
            "live",
            None,
            "qdrant",
        );

        let row = |name: &str| widget.minds.iter().find(|m| m.name == name).unwrap();
        assert_eq!(row("eureka").state, "ACTV");
        assert_eq!(row("eureka").activity, "140k · 5t · 1042/3000");
        assert_eq!(row("eureka").timing, "15s");

        assert_eq!(row("nibu").state, "IDLE");
        assert_eq!(row("nibu").activity, "idle x4 · 811/3000");
        assert_eq!(row("nibu").timing, "30s");

        assert_eq!(row("weksa").state, "SPIN");
        assert_eq!(row("weksa").activity, "spin paused · 512/3000");
        assert_eq!(row("weksa").timing, "45s");

        assert_eq!(row("aqua").state, "CAP");
        assert_eq!(row("aqua").activity, "cap 3000/3000");

        assert_eq!(row("kiko").state, "ERR");
        assert_eq!(row("kiko").activity, "agy exited (1)");
        assert_eq!(row("kiko").timing, "10s");

        assert!(widget.has_alert);
        assert_eq!(widget.alert_badges[0].text, "1 ALERT");
        assert!(widget.alert_label.contains("SPIN: weksa"));

        let inspector = build_inspector_projection(
            InspectorTab::Alerts,
            &face_snap,
            &units,
            &[],
            &[],
            &tele,
            &[],
            &[],
            0,
            "",
        );
        assert_eq!(inspector.alerts_count, 1);
        assert_eq!(inspector.rows[0].badge, "SPIN");
        assert!(inspector.rows[0].subject.contains("weksa"));
        assert!(inspector.rows[0].detail.contains("spin paused"));
        assert!(inspector.rows[0].detail.contains("repeat:rg"));
    }

    #[test]
    fn same_second_turn_failed_after_status_json_wins_and_suppresses_spin_alert() {
        let now_s = 1_798_650_200_i64;
        let mut tracker = FaceActivityTracker::new();
        // status.json at (now_s - 5) + 100ms, TurnFailed at (now_s - 5) + 900ms (same second!)
        tracker.ingest_lines_for_unit(
            "mind-face@nibu.service",
            &serde_json::json!({
                "_SYSTEMD_UNIT": "mind-face@nibu.service",
                "__REALTIME_TIMESTAMP": format!("{}900000", now_s - 5),
                "__CURSOR": "n-err",
                "MESSAGE": "mind-face: turn failed (agy exited (1))",
            })
            .to_string(),
            now_s,
        );

        let units = vec![
            StatusRow {
                key: "mind-face@nibu".to_string(),
                name: "mind-face@nibu".to_string(),
                status: "active".to_string(),
                detail: "running".to_string(),
            },
            StatusRow {
                key: "mind-mod@void".to_string(),
                name: "mind-mod@void".to_string(),
                status: "inactive".to_string(),
                detail: "dead".to_string(),
            },
        ];

        let mut tele = BTreeMap::new();
        tele.insert(
            "nibu".to_string(),
            MindTelemetryEntry {
                instance: "nibu".to_string(),
                updated_at_unix_ms: (now_s - 5) * 1000 + 100,
                utc_day: "2026-12-30".to_string(),
                effective_daily_turns: 400,
                daily_turn_cap: 3000,
                context_tokens: 80_000,
                flush_ceiling: 155_000,
                idle_streak: 0,
                spin_streak: 4,
                spin_paused: true,
                last_turn_tools: 0,
                last_turn_output_tokens: 0,
                last_spin_sig: Some("loop".to_string()),
                last_turn_kind: Some("self_directed".to_string()),
                age_s: 5,
                is_stale: false,
            },
        );
        // Inactive mind-mod@void with spin_paused=true must project STOP and emit 0 spin alerts
        tele.insert(
            "void".to_string(),
            MindTelemetryEntry {
                instance: "void".to_string(),
                updated_at_unix_ms: (now_s - 10) * 1000,
                utc_day: "2026-12-30".to_string(),
                effective_daily_turns: 20,
                daily_turn_cap: 3000,
                context_tokens: 20_000,
                flush_ceiling: 155_000,
                idle_streak: 0,
                spin_streak: 3,
                spin_paused: true,
                last_turn_tools: 0,
                last_turn_output_tokens: 0,
                last_spin_sig: Some("loop".to_string()),
                last_turn_kind: Some("self_directed".to_string()),
                age_s: 10,
                is_stale: false,
            },
        );

        let face_snap = tracker.data().project_window(TimeWindow::M5, now_s, &units, &[]);
        let widget = build_mind_projection(
            TimeWindow::M5,
            now_s,
            &face_snap,
            &tele,
            &[],
            &[],
            &units,
            &[],
            "headline",
            "hb",
            "live",
            None,
            "qdrant",
        );
        let nibu = widget.minds.iter().find(|m| m.name == "nibu").unwrap();
        assert_eq!(nibu.state, "ERR");
        assert_eq!(nibu.activity, "agy exited (1)");
        assert_eq!(nibu.timing, "5s");

        let void = widget.minds.iter().find(|m| m.name == "void").unwrap();
        assert_eq!(void.state, "STOP");
        assert_eq!(void.activity, "mod stopped");

        assert!(!widget.has_alert);
        assert!(widget.alert_badges.is_empty());

        let inspector = build_inspector_projection(
            InspectorTab::Alerts,
            &face_snap,
            &units,
            &[],
            &[],
            &tele,
            &[],
            &[],
            0,
            "",
        );
        assert_eq!(inspector.alerts_count, 0);
        assert!(inspector.rows.is_empty());
    }
}
