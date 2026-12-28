//! Collector orchestrator feeding pure `TelemetrySource` snapshots into `DashboardProvider`.
//!
//! Runs a background polling thread (2s nginx cadence, 5s HTTP/systemd/CultCache cadence) or
//! `DemoGenerator` under `--demo`, tracking explicit per-collector freshness (`live`, `demo`,
//! `stale`, `unreachable`, `unreadable`).

pub mod cultcache;
pub mod demo;
pub mod http;
pub mod nginx;
pub mod systemd;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use chrono::Utc;

use crate::collect::cultcache::{CultCacheReadout, read_cultcache_snapshots};
use crate::collect::demo::DemoGenerator;
use crate::collect::http::{HttpProbesSnapshot, probe_all_local};
use crate::collect::nginx::{GeoIpLookup, NginxTailer, TrafficRings};
use crate::collect::systemd::{HostAndUnitsSnapshot, collect_host_and_units};
use crate::model::{
    DashboardMeta, DashboardSnapshot, ForgeWidget, GameServerRow, GamesWidget, HostWidget,
    LayoutState, MindWidget, OriginsWidget, StatusRow, TimeWindow, TrafficWidget, WidgetId,
};

#[derive(Clone, Debug)]
pub struct CollectorConfig {
    pub demo: bool,
    pub nginx_log: PathBuf,
    pub geoip_country: Option<PathBuf>,
    pub geoip_asn: Option<PathBuf>,
    pub heartbeat_cc: PathBuf,
    pub incidents_cc: PathBuf,
    pub stale_after_s: u64,
}

#[derive(Clone, Debug)]
pub struct TelemetrySource {
    pub mode_label: String,
    pub observed_at_s: i64,
    pub rings: TrafficRings,
    pub traffic_status: String,
    pub geoip_status: String,
    pub forge_status: String,
    pub forgejo_version: Option<String>,
    pub forge_checks: Vec<StatusRow>,
    pub games_status: String,
    pub lobbies: Vec<GameServerRow>,
    pub game_services: Vec<StatusRow>,
    pub incidents_summary: String,
    pub mind_headline: String,
    pub heartbeat_summary: String,
    pub qdrant_summary: String,
    pub mind_units: Vec<StatusRow>,
    pub hostname: String,
    pub host_headline: String,
    pub host_status: String,
    pub collectors: Vec<StatusRow>,
}

impl TelemetrySource {
    pub fn project(&self, window: TimeWindow, layout: &LayoutState) -> DashboardSnapshot {
        let sum = self.rings.summarize(window, self.observed_at_s);

        let traffic_headline = format!(
            "{:.1} req/s · {} reqs ({})",
            sum.req_per_sec,
            sum.total_requests,
            window.as_str()
        );
        let pct = |n: u64| -> f64 {
            if sum.total_requests == 0 {
                0.0
            } else {
                (n as f64) * 100.0 / (sum.total_requests as f64)
            }
        };
        let mb = (sum.bytes as f64) / (1024.0 * 1024.0);
        let traffic_detail = format!(
            "2xx {:.1}% · 3xx {:.1}% · 4xx {:.1}% · 5xx {:.1}% · {:.2} MiB",
            pct(sum.s2xx),
            pct(sum.s3xx),
            pct(sum.s4xx),
            pct(sum.s5xx),
            mb
        );

        let origins_headline = format!(
            "GeoIP: {} · {} countries · {} ASNs",
            self.geoip_status,
            sum.countries.len(),
            sum.asns.len()
        );

        let forge_rpm = if window.seconds() > 0 {
            (sum.forge_total as f64) * 60.0 / (window.seconds() as f64)
        } else {
            0.0
        };
        let ver_str = self
            .forgejo_version
            .as_deref()
            .map(|v| format!("Forgejo v{v}"))
            .unwrap_or_else(|| "Forgejo".to_string());
        let forge_headline = format!(
            "{ver_str} · {forge_rpm:.1} req/m · {} reqs ({})",
            sum.forge_total,
            window.as_str()
        );

        let up_services = self
            .game_services
            .iter()
            .filter(|s| s.status == "up")
            .count();
        let games_headline = format!(
            "{} lobbies · {}/{} services up",
            self.lobbies.len(),
            up_services,
            self.game_services.len()
        );

        let hidden_widgets = layout.hidden_rows();
        let meta_summary = format!(
            "{}/{} widgets · {} collectors",
            layout.visible_count(),
            WidgetId::ALL.len(),
            self.collectors.len()
        );

        DashboardSnapshot {
            meta: DashboardMeta {
                window: window.as_str().to_string(),
                window_label: window.label().to_string(),
                mode_label: self.mode_label.clone(),
                observed_at_s: self.observed_at_s,
                summary: meta_summary,
                hidden_widgets,
            },
            traffic: TrafficWidget {
                headline: traffic_headline,
                status: self.traffic_status.clone(),
                detail: traffic_detail,
                rpm_series: sum.rpm_series,
                vhosts: sum.vhosts,
            },
            origins: OriginsWidget {
                headline: origins_headline,
                geoip_status: self.geoip_status.clone(),
                countries: sum.countries,
                asns: sum.asns,
                referers: sum.referers,
            },
            forge: ForgeWidget {
                headline: forge_headline,
                status: self.forge_status.clone(),
                rpm_series: sum.forge_rpm_series,
                routes: sum.forge_routes,
                checks: self.forge_checks.clone(),
            },
            games: GamesWidget {
                headline: games_headline,
                status: self.games_status.clone(),
                lobbies: self.lobbies.clone(),
                services: self.game_services.clone(),
                incidents_summary: self.incidents_summary.clone(),
            },
            mind: MindWidget {
                headline: self.mind_headline.clone(),
                heartbeat_summary: self.heartbeat_summary.clone(),
                units: self.mind_units.clone(),
                qdrant_summary: self.qdrant_summary.clone(),
            },
            host: HostWidget {
                hostname: self.hostname.clone(),
                headline: self.host_headline.clone(),
                status: self.host_status.clone(),
                collectors: self.collectors.clone(),
            },
        }
    }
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
    http_snap: HttpProbesSnapshot,
    http_health: CollectorHealth,
    sys_snap: HostAndUnitsSnapshot,
    sys_health: CollectorHealth,
    cc_snap: CultCacheReadout,
    hb_health: CollectorHealth,
    inc_health: CollectorHealth,
    last_slow_poll: Option<Instant>,
}

impl LiveCollector {
    pub fn new(cfg: CollectorConfig) -> Self {
        let geoip = GeoIpLookup::open(cfg.geoip_country.as_deref(), cfg.geoip_asn.as_deref());
        let nginx = NginxTailer::new(cfg.nginx_log.clone(), geoip);
        let sys_snap = collect_host_and_units();
        Self {
            cfg,
            nginx,
            nginx_health: CollectorHealth::default(),
            http_snap: HttpProbesSnapshot::default(),
            http_health: CollectorHealth::default(),
            sys_snap,
            sys_health: CollectorHealth::default(),
            cc_snap: CultCacheReadout {
                heartbeat_summary: "pending".to_string(),
                heartbeat_status: "init".to_string(),
                incidents_summary: "pending".to_string(),
                incidents_status: "init".to_string(),
            },
            hb_health: CollectorHealth::default(),
            inc_health: CollectorHealth::default(),
            last_slow_poll: None,
        }
    }

    pub fn poll_once(&mut self, now_s: i64) -> TelemetrySource {
        match self.nginx.poll() {
            Ok(_) => self.nginx_health.mark_ok(now_s),
            Err(err) => self.nginx_health.mark_err(err),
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

            self.sys_snap = collect_host_and_units();
            if self.sys_snap.systemctl_ok {
                self.sys_health.mark_ok(now_s);
            } else if let Some(err) = &self.sys_snap.detail_err {
                self.sys_health.mark_err(err.clone());
            }

            self.cc_snap = read_cultcache_snapshots(&self.cfg.heartbeat_cc, &self.cfg.incidents_cc);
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
            "{}/{} units active · heartbeat {}",
            self.sys_snap.active_mind_count,
            self.sys_snap.mind_units.len(),
            self.cc_snap.heartbeat_status
        );

        let collectors = vec![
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
            hb_row,
            inc_row,
        ];

        TelemetrySource {
            mode_label: "LIVE".to_string(),
            observed_at_s: now_s,
            rings: self.nginx.rings.clone(),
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
            lobbies: self.http_snap.lobbies.clone(),
            game_services: self.http_snap.game_services.clone(),
            incidents_summary: self.cc_snap.incidents_summary.clone(),
            mind_headline,
            heartbeat_summary: self.cc_snap.heartbeat_summary.clone(),
            qdrant_summary: self.http_snap.qdrant_summary.clone(),
            mind_units: self.sys_snap.mind_units.clone(),
            hostname: self.sys_snap.hostname.clone(),
            host_headline: self.sys_snap.headline.clone(),
            host_status: self.sys_snap.status.clone(),
            collectors,
        }
    }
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

fn update_cultcache_health(
    hb_health: &mut CollectorHealth,
    inc_health: &mut CollectorHealth,
    cc_snap: &CultCacheReadout,
    now_s: i64,
) {
    if cc_snap.heartbeat_status == "live" {
        hb_health.mark_ok(now_s);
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
    let (hb_st, hb_dt) = hb_health.status(now_s, stale_s, &cc_snap.heartbeat_status);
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
        };

        update_cultcache_health(&mut hb_health, &mut inc_health, &snap, 1000);
        let (hb_row, inc_row) = cultcache_status_rows(&hb_health, &inc_health, &snap, 1000, 30);

        assert_eq!(hb_row.status, "live");
        assert_eq!(hb_row.detail, "ok (0s ago)");
        assert_eq!(inc_row.status, "unreadable");
        assert_eq!(inc_row.detail, "inc=unreadable");
        assert_ne!(hb_row.detail, inc_row.detail);
    }
}
