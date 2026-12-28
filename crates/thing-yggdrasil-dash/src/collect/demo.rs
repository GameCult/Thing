//! Deterministic animated synthetic telemetry generator (`--demo`), zero network/filesystem IO.

use std::net::IpAddr;

use crate::collect::nginx::{ParsedAccess, TrafficRings};
use crate::collect::systemd::{FORGE_RUNNER_UNIT, MIND_AND_FACE_UNITS};
use crate::collect::TelemetrySource;
use crate::model::{GameServerRow, StatusRow};

pub struct DemoGenerator {
    tick: u64,
    rings: TrafficRings,
    seeded: bool,
}

impl DemoGenerator {
    pub fn new() -> Self {
        Self {
            tick: 0,
            rings: TrafficRings::default(),
            seeded: false,
        }
    }

    pub fn next_source(&mut self, now_s: i64) -> TelemetrySource {
        self.tick = self.tick.wrapping_add(1);
        if !self.seeded {
            self.seed_history(now_s);
            self.seeded = true;
        } else {
            self.append_tick_events(now_s);
        }

        let lobbies = vec![
            GameServerRow {
                key: "lobby-eu-dustbowl".to_string(),
                name: "EU-West Dustbowl #1".to_string(),
                summary: format!(
                    "{}/16 humans · {}ms · salvage",
                    6 + (self.tick % 5),
                    21 + (self.tick % 6)
                ),
                detail: "eu-west · online".to_string(),
            },
            GameServerRow {
                key: "lobby-na-rustyard".to_string(),
                name: "NA-East Rustyard #2".to_string(),
                summary: format!(
                    "{}/16 humans · {}ms · convoy",
                    3 + ((self.tick + 2) % 4),
                    42 + (self.tick % 8)
                ),
                detail: "na-east · online".to_string(),
            },
        ];

        let game_services = vec![
            StatusRow {
                key: "ghostlight".to_string(),
                name: "Ghostlight".to_string(),
                status: "up".to_string(),
                detail: "127.0.0.1:8831/health -> 200".to_string(),
            },
            StatusRow {
                key: "streampixels".to_string(),
                name: "StreamPixels".to_string(),
                status: "up".to_string(),
                detail: "127.0.0.1:8832/healthz -> 200".to_string(),
            },
            StatusRow {
                key: "bifrost".to_string(),
                name: "Bifrost".to_string(),
                status: "up".to_string(),
                detail: "127.0.0.1:5080/healthz -> 200".to_string(),
            },
            StatusRow {
                key: "heimdall".to_string(),
                name: "Heimdall".to_string(),
                status: "up".to_string(),
                detail: "127.0.0.1:4100/healthz -> 200".to_string(),
            },
        ];

        let forge_checks = vec![
            StatusRow {
                key: "forgejo-3300".to_string(),
                name: "Forgejo :3300".to_string(),
                status: "up".to_string(),
                detail: "v10.0.1".to_string(),
            },
            StatusRow {
                key: "forgejo-3310".to_string(),
                name: "Forgejo :3310".to_string(),
                status: "up".to_string(),
                detail: "v10.0.1".to_string(),
            },
            StatusRow {
                key: FORGE_RUNNER_UNIT.to_string(),
                name: FORGE_RUNNER_UNIT.to_string(),
                status: "active".to_string(),
                detail: if self.tick % 3 == 0 {
                    "running".to_string()
                } else {
                    "idle".to_string()
                },
            },
        ];

        let mind_units = MIND_AND_FACE_UNITS
            .iter()
            .enumerate()
            .map(|(i, &unit)| {
                let busy = (self.tick as usize + i) % 7 == 0;
                StatusRow {
                    key: unit.to_string(),
                    name: unit.to_string(),
                    status: "active".to_string(),
                    detail: if busy {
                        "running (turn)".to_string()
                    } else {
                        "running".to_string()
                    },
                }
            })
            .collect();

        let busy_minds = 1 + (self.tick % 2);
        let waited_s = 12 + (self.tick % 25);
        let idle_s = 38 + ((self.tick * 2) % 40);
        let heartbeat_summary = format!(
            "heartbeat: busy {busy_minds}/8 · released 2 · max wait {waited_s}s · max idle {idle_s}s · launches 3 · classifier ready"
        );

        let load1 = 0.34 + ((self.tick % 9) as f64) * 0.03;
        let load5 = 0.39 + ((self.tick % 5) as f64) * 0.01;
        let load15 = 0.36;
        let uptime_h = 342 + (self.tick / 1800);
        let host_headline = format!(
            "load {load1:.2} {load5:.2} {load15:.2} · mem 18.4 / 62.8 GiB · up {}d {:02}h",
            uptime_h / 24,
            uptime_h % 24
        );

        let collectors = vec![
            StatusRow {
                key: "nginx".to_string(),
                name: "nginx-tail".to_string(),
                status: "demo".to_string(),
                detail: "synthetic 2s cadence".to_string(),
            },
            StatusRow {
                key: "geoip".to_string(),
                name: "geoip-mmdb".to_string(),
                status: "demo".to_string(),
                detail: "synthetic country/ASN".to_string(),
            },
            StatusRow {
                key: "http".to_string(),
                name: "http-probes".to_string(),
                status: "demo".to_string(),
                detail: "8/8 synthetic".to_string(),
            },
            StatusRow {
                key: "systemd".to_string(),
                name: "systemd-units".to_string(),
                status: "demo".to_string(),
                detail: "15/15 active".to_string(),
            },
            StatusRow {
                key: "heartbeat-cc".to_string(),
                name: "heartbeat.cc".to_string(),
                status: "demo".to_string(),
                detail: "non-dollar summary".to_string(),
            },
            StatusRow {
                key: "incidents-cc".to_string(),
                name: "incidents.cc".to_string(),
                status: "demo".to_string(),
                detail: "count-only".to_string(),
            },
        ];

        TelemetrySource {
            mode_label: "DEMO".to_string(),
            observed_at_s: now_s,
            rings: self.rings.clone(),
            traffic_status: "demo".to_string(),
            geoip_status: "demo".to_string(),
            forge_status: "demo".to_string(),
            forgejo_version: Some("10.0.1".to_string()),
            forge_checks,
            games_status: "demo".to_string(),
            lobbies,
            game_services,
            incidents_summary: "incidents.cc: 3 envelopes (idunn.incident.v1=3)".to_string(),
            mind_headline: "8/8 Huginn · 3/3 Face · heartbeat demo".to_string(),
            heartbeat_summary,
            qdrant_summary: "Qdrant: 5 collections (green)".to_string(),
            mind_units,
            hostname: "yggdrasil (demo)".to_string(),
            host_headline,
            host_status: "demo".to_string(),
            collectors,
        }
    }

    fn seed_history(&mut self, now_s: i64) {
        // Populate 24h x 1m buckets and 5m x 10s buckets deterministically.
        for mins_ago in (0..240).step_by(2) {
            let ts = now_s - (mins_ago as i64) * 60;
            let wave = ((mins_ago % 17) as usize) + 4;
            for j in 0..wave {
                self.rings.record(&demo_event(ts, (mins_ago + j) as u64));
            }
        }
        for secs_ago in (0..300).step_by(10) {
            let ts = now_s - secs_ago as i64;
            let burst = 3 + ((secs_ago / 10 + (self.tick as i64)) % 6) as usize;
            for j in 0..burst {
                self.rings
                    .record(&demo_event(ts, (secs_ago as u64) + (j as u64) * 7));
            }
        }
    }

    fn append_tick_events(&mut self, now_s: i64) {
        let burst = 2 + (self.tick % 5);
        for j in 0..burst {
            self.rings.record(&demo_event(now_s, self.tick * 13 + j));
        }
    }
}

impl Default for DemoGenerator {
    fn default() -> Self {
        Self::new()
    }
}

fn demo_event(ts_s: i64, seed: u64) -> ParsedAccess {
    const VHOSTS: [&str; 5] = [
        "erycina.org",
        "rtd.gamecult.org",
        "eureka.gamecult.org",
        "streampixels.gamecult.org",
        "chat.gamecult.org",
    ];
    const COUNTRIES: [&str; 6] = ["US", "DE", "JP", "GB", "CA", "FR"];
    const ASNS: [&str; 4] = [
        "AS13335 Cloudflare",
        "AS15169 Google",
        "AS24940 Hetzner",
        "AS7922 Comcast",
    ];
    const REFERERS: [&str; 4] = [
        "(direct)",
        "github.com",
        "google.com",
        "news.ycombinator.com",
    ];
    const FORGE_ROUTES: [&str; 4] = [
        "/forge/GameCult/Eve",
        "/forge/GameCult/CultLib",
        "/forge/GameCult/Huginn",
        "/forge/api/v1/repos",
    ];

    let vhost = VHOSTS[(seed as usize) % VHOSTS.len()];
    let is_forge = vhost == "eureka.gamecult.org" && (seed % 2 == 0);
    let forge_route = is_forge.then(|| FORGE_ROUTES[(seed as usize / 2) % FORGE_ROUTES.len()].to_string());
    let path = forge_route.clone().unwrap_or_else(|| "/".to_string());
    let status = if seed % 41 == 0 {
        502
    } else if seed % 13 == 0 {
        404
    } else if seed % 9 == 0 {
        304
    } else {
        200
    };
    let ip: IpAddr = [203, 0, 113, ((seed % 200) + 1) as u8].into();

    ParsedAccess {
        vhost: vhost.to_string(),
        ip,
        ts_s,
        method: "GET".to_string(),
        path,
        status,
        bytes: 1_200 + (seed % 16) * 512,
        referer: REFERERS[(seed as usize) % REFERERS.len()].to_string(),
        country: COUNTRIES[(seed as usize) % COUNTRIES.len()].to_string(),
        asn: ASNS[(seed as usize) % ASNS.len()].to_string(),
        forge_route,
    }
}
