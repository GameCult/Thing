//! Deterministic animated synthetic telemetry generator (`--demo`), zero network/filesystem IO.
//!
//! Simulates a realistic Reddit traffic spike (`reddit.com/r/rust` + `reddit.com/r/gamedev`
//! hitting `gamecult.org/blog/sleeping-colossus` and `erycina.org/aetheria`) alongside scraper
//! bots crawling Forgejo commits, active per-Mind heartbeat traces, game lobbies, and host gauges.

use std::collections::BTreeMap;
use std::net::IpAddr;

use chrono::{DateTime, Utc};

use crate::collect::TelemetrySource;
use crate::collect::anubis::{AnubisWindowSummaries, AnubisWindowSummary};
use crate::collect::cultcache::{IncidentDetail, MindTraceEntry, format_relative_age};
use crate::collect::face::{FaceActivityData, FaceEvent, FaceEventKind};
use crate::collect::http::format_capacity_bar;
use crate::collect::mind_telemetry::{MindTelemetryEntry, MindTelemetryReadout, utc_day_string};
use crate::collect::nginx::{
    ForgeKind, ParsedAccess, TrafficRings, WindowSummaries, classify_forge_repo, is_bot_ua,
    normalize_hit_path,
};
use crate::collect::systemd::{
    FORGE_RUNNER_UNIT, FailedUnitDetail, MIND_AND_FACE_UNITS, format_gauge_bar,
};
use crate::model::{GameServerRow, StatusRow};

pub struct DemoGenerator {
    tick: u64,
    rings: TrafficRings,
    forge_raw_rings: TrafficRings,
    forge_passed_rings: TrafficRings,
    player_series: Vec<f64>,
    load_series: Vec<f64>,
    seeded: bool,
}

impl DemoGenerator {
    pub fn new() -> Self {
        Self {
            tick: 0,
            rings: TrafficRings::default(),
            forge_raw_rings: TrafficRings::default(),
            forge_passed_rings: TrafficRings::default(),
            player_series: Vec::new(),
            load_series: Vec::new(),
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

        let phase = (28 + self.tick) as f64;
        let total_players = (15.0 + (phase * 0.28).sin() * 2.5 + (phase * 0.09).cos() * 1.5)
            .round()
            .clamp(6.0, 24.0) as u32;
        let p1 = ((total_players * 2) / 3).min(16);
        let p2 = total_players.saturating_sub(p1).min(16);
        let ping1 = 23 + ((self.tick % 4) as u32);
        let ping2 = 41 + ((self.tick % 5) as u32);
        let total_capacity = 32;
        let avg_ping_ms = Some((ping1 + ping2) / 2);

        if self.player_series.len() >= 30 {
            self.player_series.remove(0);
        }
        self.player_series.push(f64::from(total_players));

        let lobbies = vec![
            GameServerRow {
                key: "lobby-eu-dustbowl".to_string(),
                name: "EU-West Dustbowl #1".to_string(),
                capacity_bar: format_capacity_bar(p1, 16),
                detail: "salvage · eu-west · online".to_string(),
                ping: format!("{ping1}ms"),
            },
            GameServerRow {
                key: "lobby-na-rustyard".to_string(),
                name: "NA-East Rustyard #2".to_string(),
                capacity_bar: format_capacity_bar(p2, 16),
                detail: "convoy · na-east · online".to_string(),
                ping: format!("{ping2}ms"),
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
                    "running job".to_string()
                } else {
                    "idle".to_string()
                },
            },
        ];

        let mind_units: Vec<StatusRow> = MIND_AND_FACE_UNITS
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

        let failed_units = vec![StatusRow {
            key: "failed-mind-self@void".to_string(),
            name: "mind-self@void".to_string(),
            status: "failed".to_string(),
            detail: "exit-code (137) · 2026-12-30 03:18 UTC".to_string(),
        }];
        let failed_unit_details = vec![FailedUnitDetail {
            unit: "mind-self@void.service".to_string(),
            active_state: "failed".to_string(),
            sub_state: "failed".to_string(),
            reason: "exit-code (137)".to_string(),
            changed_at: "2026-12-30 03:18 UTC".to_string(),
        }];

        let recent_inc_ts = now_s - 720;
        let recent_inc_at = DateTime::<Utc>::from_timestamp(recent_inc_ts, 0)
            .map(|dt| dt.format("%Y-%m-%d %H:%M UTC").to_string())
            .unwrap_or_else(|| "2026-12-30 03:22 UTC".to_string());
        let raven_ts_s = 1_790_810_515_i64;
        let raven_age = if now_s > raven_ts_s {
            format_relative_age(raven_ts_s, now_s)
        } else {
            "90d ago".to_string()
        };
        let incidents = vec![
            IncidentDetail {
                key: format!("heartbeat-missed:void:{recent_inc_ts}000"),
                kind: "heartbeat-missed".to_string(),
                subject: "void".to_string(),
                age: "12m ago".to_string(),
                recorded_at: recent_inc_at,
                schema: "idunn.operator_incident.v1".to_string(),
            },
            IncidentDetail {
                key: "continuity-exhausted:raven-muninn:1790810515156".to_string(),
                kind: "continuity-exhausted".to_string(),
                subject: "raven-muninn".to_string(),
                age: raven_age,
                recorded_at: "2026-09-30 23:21 UTC".to_string(),
                schema: "idunn.operator_incident.v1".to_string(),
            },
        ];

        let w = (self.tick % 25) as i64;
        let mind_traces = vec![
            MindTraceEntry {
                instance: "eureka".to_string(),
                urgency: 0.92,
                busy: true,
                released: false,
                waited_s: 8 + w,
                idle_s: 0,
                filled_by: "quota".to_string(),
                fill_reason: "ok".to_string(),
                note: "triaging Thing dash-v2 cut".to_string(),
            },
            MindTraceEntry {
                instance: "libby".to_string(),
                urgency: 0.78,
                busy: true,
                released: false,
                waited_s: 14 + w,
                idle_s: 0,
                filled_by: "quota".to_string(),
                fill_reason: "ok".to_string(),
                note: "CultLib PR review".to_string(),
            },
            MindTraceEntry {
                instance: "nibu".to_string(),
                urgency: 0.64,
                busy: false,
                released: true,
                waited_s: 32 + w,
                idle_s: 18,
                filled_by: "face".to_string(),
                fill_reason: "queued".to_string(),
                note: "Matrix #dev mention".to_string(),
            },
            MindTraceEntry {
                instance: "weksa".to_string(),
                urgency: 0.51,
                busy: false,
                released: true,
                waited_s: 45 + w,
                idle_s: 27,
                filled_by: "face".to_string(),
                fill_reason: "queued".to_string(),
                note: "Discord thread reply".to_string(),
            },
            MindTraceEntry {
                instance: "void".to_string(),
                urgency: 0.88,
                busy: false,
                released: false,
                waited_s: 210 + w,
                idle_s: 420,
                filled_by: "none".to_string(),
                fill_reason: "unit-failed".to_string(),
                note: "mind-self@void failed".to_string(),
            },
            MindTraceEntry {
                instance: "aqua".to_string(),
                urgency: 0.31,
                busy: false,
                released: false,
                waited_s: 60,
                idle_s: 185,
                filled_by: "none".to_string(),
                fill_reason: "cooldown".to_string(),
                note: "synth monitor idle".to_string(),
            },
            MindTraceEntry {
                instance: "kiko".to_string(),
                urgency: 0.24,
                busy: false,
                released: false,
                waited_s: 74,
                idle_s: 240,
                filled_by: "none".to_string(),
                fill_reason: "held".to_string(),
                note: "indexing lore notes".to_string(),
            },
            MindTraceEntry {
                instance: "heimdall".to_string(),
                urgency: 0.19,
                busy: false,
                released: false,
                waited_s: 90,
                idle_s: 310,
                filled_by: "none".to_string(),
                fill_reason: "held".to_string(),
                note: "mesh watch steady".to_string(),
            },
        ];

        let mind_launches = vec![
            "eureka:dash-v2-cut".to_string(),
            "libby:cultlib-pr-84".to_string(),
            "nibu:matrix-reply".to_string(),
        ];

        let heartbeat_summary = format!(
            "heartbeat: busy 2/8 · released 2 · max wait {}s · max idle 420s · launches 3 · classifier ready",
            210 + w
        );

        let load1 = 0.68 + ((self.tick % 9) as f64) * 0.04;
        let load5 = 0.54 + ((self.tick % 5) as f64) * 0.02;
        let load15 = 0.42;
        if self.load_series.len() >= 30 {
            self.load_series.remove(0);
        }
        self.load_series.push(load1);

        let uptime_h = 342 + (self.tick / 1800);
        let uptime_kpi = format!("{}d {:02}h", uptime_h / 24, uptime_h % 24);
        let load_kpi = format!("{load1:.2} / {load5:.2} / {load15:.2}");
        let ram_kpi = "18.4/63G".to_string();
        let ram_pct = 29.3;
        let ram_bar = format_gauge_bar(ram_pct);
        let disk_kpi = "148/460G".to_string();
        let disk_pct = 32.2;
        let disk_bar = format_gauge_bar(disk_pct);
        let host_headline =
            format!("load {load_kpi} · ram {ram_kpi} · disk {disk_kpi} · up {uptime_kpi}");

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
                detail: "15/16 active · 1 failed".to_string(),
            },
            StatusRow {
                key: "face-journal".to_string(),
                name: "face-journal".to_string(),
                status: "demo".to_string(),
                detail: "4 units synthetic".to_string(),
            },
            StatusRow {
                key: "mind-telemetry".to_string(),
                name: "mind-telemetry".to_string(),
                status: "demo".to_string(),
                detail: "3 faces synthetic".to_string(),
            },
            StatusRow {
                key: "heartbeat-cc".to_string(),
                name: "heartbeat.cc".to_string(),
                status: "demo".to_string(),
                detail: "8 traces · non-dollar".to_string(),
            },
            StatusRow {
                key: "incidents-cc".to_string(),
                name: "incidents.cc".to_string(),
                status: "demo".to_string(),
                detail: "count-only".to_string(),
            },
            StatusRow {
                key: "anubis".to_string(),
                name: "anubis-metrics".to_string(),
                status: "demo".to_string(),
                detail: "2 instances synthetic".to_string(),
            },
        ];

        let mut traffic = WindowSummaries::from_rings(&self.rings, now_s);
        let forge_raw = WindowSummaries::from_rings(&self.forge_raw_rings, now_s);
        let forge_passed = WindowSummaries::from_rings(&self.forge_passed_rings, now_s);
        traffic.apply_forge_raw(&forge_raw);
        traffic.apply_forge_passed(&forge_passed);

        let wobble = (self.tick % 9) as f64;
        let stopped_5m_rpm = 386.0 + wobble;
        let anubis = AnubisWindowSummaries {
            m5: AnubisWindowSummary {
                available: true,
                challenged: ((stopped_5m_rpm * 0.80) * 5.0) as u64,
                denied: ((stopped_5m_rpm * 0.20) * 5.0) as u64,
                solved: 10,
                proxied: 110,
                stopped: (stopped_5m_rpm * 5.0) as u64,
                stopped_rpm: stopped_5m_rpm,
                solved_rpm: 2.0,
            },
            h1: AnubisWindowSummary {
                available: true,
                challenged: 18_240,
                denied: 4_560,
                solved: 120,
                proxied: 1_320,
                stopped: 22_800,
                stopped_rpm: 380.0,
                solved_rpm: 2.0,
            },
            h24: AnubisWindowSummary {
                available: true,
                challenged: 345_600,
                denied: 86_400,
                solved: 2_880,
                proxied: 31_680,
                stopped: 432_000,
                stopped_rpm: 300.0,
                solved_rpm: 2.0,
            },
        };

        let face_data = build_demo_face_data(now_s, self.tick);
        let mind_telemetry = build_demo_mind_telemetry(now_s, self.tick);

        TelemetrySource {
            mode_label: "DEMO".to_string(),
            observed_at_s: now_s,
            traffic,
            anubis,
            traffic_status: "demo".to_string(),
            geoip_status: "demo".to_string(),
            forge_status: "demo".to_string(),
            forgejo_version: Some("10.0.1".to_string()),
            forge_checks,
            games_status: "demo".to_string(),
            total_players,
            total_capacity,
            avg_ping_ms,
            player_series: self.player_series.clone(),
            lobbies,
            game_services,
            incidents_summary: "incidents.cc: 2 envelopes (idunn.operator_incident.v1=2)".to_string(),
            incidents_count: incidents.len(),
            incidents,
            mind_headline: "4 faces live · 8/8 Huginn · 1 unit alert".to_string(),
            heartbeat_summary,
            heartbeat_status: "demo".to_string(),
            heartbeat_observed_at_s: Some(now_s),
            qdrant_summary: "Qdrant: 5 collections (green)".to_string(),
            mind_traces,
            mind_launches,
            mind_units,
            mind_telemetry,
            face_data,
            hostname: "yggdrasil".to_string(),
            host_headline,
            host_status: "degraded".to_string(),
            load_kpi,
            ram_kpi,
            ram_bar,
            ram_pct,
            disk_kpi,
            disk_bar,
            disk_pct,
            uptime_kpi,
            load_series: self.load_series.clone(),
            failed_units,
            failed_unit_details,
            collectors,
        }
    }

    fn seed_history(&mut self, now_s: i64) {
        // Seed player & load history (29 points; next_source appends the 30th).
        for i in 0..29u64 {
            let wave = (i as f64 * 0.28).sin() * 2.5 + (i as f64 * 0.14);
            self.player_series.push((11.0 + wave).round().clamp(6.0, 24.0));
            self.load_series.push(0.38 + ((i % 7) as f64) * 0.04 + if i > 21 { 0.22 } else { 0.0 });
        }

        // Seed 24h x 1m baseline buckets (steady background before the Reddit post)
        for mins_ago in (6..240).step_by(2) {
            let ts = now_s - (mins_ago as i64) * 60;
            let base_cnt = 7 + (mins_ago % 4) as usize;
            for j in 0..base_cnt {
                self.rings
                    .record(&demo_baseline_event(ts, (mins_ago * 17 + j) as u64));
            }
        }

        // Seed 5m x 10s buckets:
        // - First 22 buckets (baseline): ~7-8 reqs / 10s (~45 req/m)
        // - Last 8 buckets (Reddit spike!): ~30-38 reqs / 10s (~200 req/m => SPIKE +320%!)
        for slot in 0..30i64 {
            let secs_ago = (29 - slot) * 10;
            let ts = now_s - secs_ago;
            if slot < 22 {
                let count = 7 + ((slot as usize) % 3);
                for j in 0..count {
                    self.rings
                        .record(&demo_baseline_event(ts, (slot as u64) * 31 + (j as u64)));
                }
            } else {
                let ramp = (slot - 21) as usize; // 1..=8
                let count = 24 + ramp * 2;
                for j in 0..count {
                    self.rings
                        .record(&demo_spike_event(ts, (slot as u64) * 53 + (j as u64)));
                }
            }
        }

        // Seed dedicated Forge Raw (~412/m, ~88% scrapers/challenges) and Filtered (~22/m, 0% scrapers)
        // across 5m (10s buckets) + 1h/24h (1m buckets).
        for mins_ago in 6..60i64 {
            let ts = now_s - mins_ago * 60;
            for j in 0..22u64 {
                self.forge_passed_rings
                    .record(&demo_forge_passed_event(ts, (mins_ago as u64) * 29 + j));
            }
            for j in 0..412u64 {
                let ev = if j < 363 {
                    demo_forge_bot_event(ts, (mins_ago as u64) * 431 + j)
                } else if j < 390 {
                    demo_forge_challenge_event(ts, (mins_ago as u64) * 431 + j)
                } else {
                    demo_forge_passed_event(ts, (mins_ago as u64) * 431 + j)
                };
                self.forge_raw_rings.record(&ev);
            }
        }
        for slot in 0..30i64 {
            let secs_ago = (29 - slot) * 10;
            let ts = now_s - secs_ago;
            let passed_n = 3 + ((slot as u64) % 2); // ~3.5 per 10s => ~22/m
            for j in 0..passed_n {
                self.forge_passed_rings
                    .record(&demo_forge_passed_event(ts, (slot as u64) * 37 + j));
            }
            let raw_n = 68 + ((slot as u64) % 2); // ~68.6 per 10s => ~412/m
            for j in 0..raw_n {
                let ev = if j < 60 {
                    demo_forge_bot_event(ts, (slot as u64) * 97 + j)
                } else if j < 64 {
                    demo_forge_challenge_event(ts, (slot as u64) * 97 + j)
                } else {
                    demo_forge_passed_event(ts, (slot as u64) * 97 + j)
                };
                self.forge_raw_rings.record(&ev);
            }
        }
    }

    fn append_tick_events(&mut self, now_s: i64) {
        let burst = 8 + (self.tick % 5);
        for j in 0..burst {
            self.rings
                .record(&demo_spike_event(now_s, self.tick * 41 + j));
        }
        let passed_tick = 1 + (self.tick % 2);
        for j in 0..passed_tick {
            self.forge_passed_rings
                .record(&demo_forge_passed_event(now_s, self.tick * 19 + j));
        }
        let raw_tick = 12 + (self.tick % 4);
        for j in 0..raw_tick {
            let ev = if j < 10 {
                demo_forge_bot_event(now_s, self.tick * 73 + j)
            } else {
                demo_forge_passed_event(now_s, self.tick * 73 + j)
            };
            self.forge_raw_rings.record(&ev);
        }
    }
}

fn build_demo_face_data(now_s: i64, tick: u64) -> FaceActivityData {
    let mut units = BTreeMap::new();
    let tick_s = (tick % 20) as i64;
    let extra_tools = (tick % 7) as u32;
    let seq = std::cell::Cell::new(0u64);
    let next_seq = || {
        let next = seq.get() + 1;
        seq.set(next);
        next
    };

    let turn_ok = |ts_s: i64, ctx: u64, tools: u32| {
        FaceEvent::synthetic(
            ts_s,
            next_seq(),
            FaceEventKind::TurnOk {
                context_tokens: ctx,
                input_tokens: 1_800,
                cache_read_tokens: ctx.saturating_sub(2_400),
                output_tokens: 420,
                tools,
            },
        )
    };

    units.insert(
        "mind-face@nibu.service".to_string(),
        vec![
            turn_ok(now_s - 7_200, 31_000, 6),
            turn_ok(now_s - 1_500, 44_000, 9),
            turn_ok(now_s - 180, 51_200, 11),
            turn_ok(now_s - (22 + tick_s), 57_189, 15 + extra_tools),
        ],
    );
    units.insert(
        "mind-face@eureka.service".to_string(),
        vec![
            turn_ok(now_s - 3_100, 48_000, 8),
            turn_ok(now_s - 140, 62_400, 12),
            turn_ok(now_s - 45, 64_100, 4 + (extra_tools / 2)),
        ],
    );
    units.insert(
        "mind-face@weksa.service".to_string(),
        vec![
            turn_ok(now_s - 2_400, 29_500, 5),
            turn_ok(now_s - 195, 34_800, 0),
            FaceEvent::synthetic(
                now_s - 195,
                next_seq(),
                FaceEventKind::IdleBackoff {
                    idle_streak: 4,
                    next_cooldown_s: 300,
                },
            ),
        ],
    );
    units.insert(
        "mind-mod@void.service".to_string(),
        vec![
            turn_ok(now_s - 14_400, 18_200, 2),
            turn_ok(now_s - 3_600, 19_400, 0),
        ],
    );

    FaceActivityData { units }
}

fn build_demo_mind_telemetry(now_s: i64, tick: u64) -> MindTelemetryReadout {
    let tick_s = (tick % 20) as i64;
    let extra_tools = (tick % 7) as u32;
    let utc_day = utc_day_string(now_s).unwrap_or_else(|| "2026-12-30".to_string());
    let mut entries = BTreeMap::new();

    entries.insert(
        "nibu".to_string(),
        MindTelemetryEntry {
            instance: "nibu".to_string(),
            updated_at_unix_ms: (now_s - (22 + tick_s)) * 1000,
            utc_day: utc_day.clone(),
            effective_daily_turns: 1042 + (tick % 5),
            daily_turn_cap: 3000,
            context_tokens: 140_345,
            flush_ceiling: 155_000,
            idle_streak: 0,
            spin_streak: 0,
            spin_paused: false,
            last_turn_tools: 15 + extra_tools,
            last_turn_output_tokens: 420,
            last_spin_sig: None,
            last_turn_kind: Some("addressed".to_string()),
            age_s: 22 + tick_s,
            is_stale: false,
        },
    );
    entries.insert(
        "eureka".to_string(),
        MindTelemetryEntry {
            instance: "eureka".to_string(),
            updated_at_unix_ms: (now_s - 45) * 1000,
            utc_day: utc_day.clone(),
            effective_daily_turns: 618 + (tick % 3),
            daily_turn_cap: 3000,
            context_tokens: 64_100,
            flush_ceiling: 155_000,
            idle_streak: 0,
            spin_streak: 0,
            spin_paused: false,
            last_turn_tools: 4 + (extra_tools / 2),
            last_turn_output_tokens: 210,
            last_spin_sig: None,
            last_turn_kind: Some("self_directed".to_string()),
            age_s: 45,
            is_stale: false,
        },
    );
    entries.insert(
        "weksa".to_string(),
        MindTelemetryEntry {
            instance: "weksa".to_string(),
            updated_at_unix_ms: (now_s - 195) * 1000,
            utc_day,
            effective_daily_turns: 412,
            daily_turn_cap: 3000,
            context_tokens: 34_800,
            flush_ceiling: 155_000,
            idle_streak: 4,
            spin_streak: 0,
            spin_paused: false,
            last_turn_tools: 0,
            last_turn_output_tokens: 34,
            last_spin_sig: None,
            last_turn_kind: Some("self_directed".to_string()),
            age_s: 195,
            is_stale: false,
        },
    );

    MindTelemetryReadout {
        entries,
        status: "demo".to_string(),
        detail: "3 faces synthetic".to_string(),
    }
}

fn demo_forge_passed_event(ts_s: i64, seed: u64) -> ParsedAccess {
    let (vhost, path, ua, kind) = match seed % 7 {
        0 | 1 | 2 => (
            "eureka.gamecult.org",
            "/forge/GameCult/Thing/info/refs",
            "git/2.43.0",
            ForgeKind::Git,
        ),
        3 => (
            "eureka.gamecult.org",
            "/forge/GameCult/Eve/pulls",
            "Mozilla/5.0 (X11; Linux x86_64) Firefox/133.0",
            ForgeKind::Web,
        ),
        4 => (
            "eureka.gamecult.org",
            "/forge/api/v1/repos/GameCult/CultLib/commits",
            "Mozilla/5.0 (X11; Linux x86_64) Firefox/133.0",
            ForgeKind::Api,
        ),
        5 => (
            "git.erycina.org",
            "/Erycina/Site/git-upload-pack",
            "git/2.43.0",
            ForgeKind::Git,
        ),
        _ => (
            "eureka.gamecult.org",
            "/forge/GameCult/CultLib/issues",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Firefox/132.0",
            ForgeKind::Web,
        ),
    };
    let forge_repo = classify_forge_repo(vhost, path);
    let forge_route = Some(
        forge_repo
            .as_ref()
            .map(|r| format!("/forge/{r}"))
            .unwrap_or_else(|| "/forge/api/v1".to_string()),
    );
    ParsedAccess {
        vhost: vhost.to_string(),
        ip: [198, 51, 100, ((seed % 64) + 1) as u8].into(),
        ts_s,
        method: if kind == ForgeKind::Git { "POST" } else { "GET" }.to_string(),
        path: path.to_string(),
        hit_path: normalize_hit_path(vhost, path),
        status: 200,
        bytes: 3_200 + (seed % 8) * 512,
        referer: "(direct)".to_string(),
        user_agent: ua.to_string(),
        is_bot: false,
        country: "US".to_string(),
        asn: "AS7922 Comcast".to_string(),
        forge_route,
        forge_repo,
        forge_kind: Some(kind),
    }
}

fn demo_forge_challenge_event(ts_s: i64, seed: u64) -> ParsedAccess {
    let path = "/forge/GameCult/Aetheria";
    ParsedAccess {
        vhost: "eureka.gamecult.org".to_string(),
        ip: [203, 0, 113, ((seed % 200) + 1) as u8].into(),
        ts_s,
        method: "GET".to_string(),
        path: path.to_string(),
        hit_path: normalize_hit_path("eureka.gamecult.org", path),
        status: 403,
        bytes: 512,
        referer: "(direct)".to_string(),
        user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/131.0".to_string(),
        is_bot: false,
        country: "DE".to_string(),
        asn: "AS24940 Hetzner".to_string(),
        forge_route: Some("/forge/GameCult/Aetheria".to_string()),
        forge_repo: Some("GameCult/Aetheria".to_string()),
        forge_kind: Some(ForgeKind::Web),
    }
}

impl Default for DemoGenerator {
    fn default() -> Self {
        Self::new()
    }
}

fn demo_baseline_event(ts_s: i64, seed: u64) -> ParsedAccess {
    let is_bot_turn = seed % 3 == 0;
    if is_bot_turn {
        demo_forge_bot_event(ts_s, seed)
    } else {
        const VHOSTS: [&str; 4] = [
            "erycina.org",
            "gamecult.org",
            "rtd.gamecult.org",
            "eureka.gamecult.org",
        ];
        const PATHS: [&str; 4] = [
            "/aetheria",
            "/blog/sleeping-colossus",
            "/lobbies",
            "/forge/GameCult/Thing",
        ];
        const COUNTRIES: [&str; 6] = ["US", "DE", "GB", "CA", "JP", "FR"];
        const ASNS: [&str; 4] = [
            "AS7922 Comcast",
            "AS3320 Deutsche Telekom",
            "AS13335 Cloudflare",
            "AS15169 Google",
        ];
        const REFERERS: [&str; 4] = [
            "(direct)",
            "github.com",
            "news.ycombinator.com",
            "google.com",
        ];

        let idx = (seed as usize) % 4;
        let vhost = VHOSTS[idx];
        let path = PATHS[idx];
        let is_forge = vhost == "eureka.gamecult.org";
        let ua = if is_forge && seed % 4 == 1 {
            "git/2.43.0"
        } else {
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Firefox/132.0"
        };
        let status = if seed % 29 == 0 {
            404
        } else if seed % 11 == 0 {
            304
        } else {
            200
        };
        let ip: IpAddr = [198, 51, 100, ((seed % 200) + 1) as u8].into();
        let forge_route = is_forge.then(|| "/forge/GameCult/Thing".to_string());
        let forge_repo = classify_forge_repo(vhost, path);
        let forge_kind = if is_forge {
            Some(if ua.starts_with("git/") {
                ForgeKind::Git
            } else {
                ForgeKind::Web
            })
        } else {
            None
        };

        ParsedAccess {
            vhost: vhost.to_string(),
            ip,
            ts_s,
            method: "GET".to_string(),
            path: path.to_string(),
            hit_path: normalize_hit_path(vhost, path),
            status,
            bytes: 2_400 + (seed % 14) * 512,
            referer: REFERERS[(seed as usize) % REFERERS.len()].to_string(),
            user_agent: ua.to_string(),
            is_bot: is_bot_ua(ua),
            country: COUNTRIES[(seed as usize) % COUNTRIES.len()].to_string(),
            asn: ASNS[(seed as usize) % ASNS.len()].to_string(),
            forge_route,
            forge_repo,
            forge_kind,
        }
    }
}

fn demo_spike_event(ts_s: i64, seed: u64) -> ParsedAccess {
    // ~68% human Reddit/HN surge, ~32% bots scraping Forgejo & sites.
    if seed % 100 < 32 {
        return demo_forge_bot_event(ts_s, seed);
    }

    let (vhost, path) = match seed % 10 {
        0..=4 => ("gamecult.org", "/blog/sleeping-colossus"),
        5..=7 => ("erycina.org", "/aetheria"),
        8 => ("eureka.gamecult.org", "/forge/GameCult/Thing"),
        _ => ("rtd.gamecult.org", "/servers"),
    };
    let referer = match seed % 10 {
        0..=4 => "reddit.com/r/rust",
        5..=7 => "reddit.com/r/gamedev",
        8 => "news.ycombinator.com",
        _ => "github.com",
    };
    let country = match seed % 12 {
        0..=4 => "US",
        5..=6 => "DE",
        7..=8 => "GB",
        9 => "CA",
        10 => "JP",
        _ => "FR",
    };
    let asn = match seed % 8 {
        0..=2 => "AS7922 Comcast",
        3..=4 => "AS3320 Deutsche Telekom",
        5 => "AS7018 AT&T",
        6 => "AS13335 Cloudflare",
        _ => "AS24940 Hetzner",
    };
    let status = if seed % 47 == 0 {
        502
    } else if seed % 31 == 0 {
        404
    } else {
        200
    };
    let effective_path = if status == 404 {
        "/blog/old-draft"
    } else {
        path
    };
    let ua = if vhost == "eureka.gamecult.org" && seed % 3 == 0 {
        "git/2.43.0"
    } else {
        "Mozilla/5.0 (X11; Linux x86_64) Gecko/20100101 Firefox/133.0"
    };
    let ip: IpAddr = [
        203,
        0,
        ((seed / 200) % 250) as u8,
        ((seed % 250) + 1) as u8,
    ]
    .into();
    let is_forge = vhost == "eureka.gamecult.org";
    let forge_route = is_forge.then(|| "/forge/GameCult/Thing".to_string());
    let forge_repo = classify_forge_repo(vhost, effective_path);
    let forge_kind = is_forge.then(|| {
        if ua.starts_with("git/") {
            ForgeKind::Git
        } else {
            ForgeKind::Web
        }
    });

    ParsedAccess {
        vhost: vhost.to_string(),
        ip,
        ts_s,
        method: "GET".to_string(),
        path: effective_path.to_string(),
        hit_path: normalize_hit_path(vhost, effective_path),
        status,
        bytes: 8_200 + (seed % 24) * 1024,
        referer: referer.to_string(),
        user_agent: ua.to_string(),
        is_bot: is_bot_ua(ua),
        country: country.to_string(),
        asn: asn.to_string(),
        forge_route,
        forge_repo,
        forge_kind,
    }
}

fn demo_forge_bot_event(ts_s: i64, seed: u64) -> ParsedAccess {
    const BOT_UAS: [&str; 4] = [
        "ClaudeBot/1.0 (+https://anthropic.com)",
        "Mozilla/5.0 (compatible; GPTBot/1.2)",
        "Bytespider",
        "AhrefsBot/7.0",
    ];
    const BOT_ASNS: [&str; 4] = [
        "AS45102 Alibaba",
        "AS16509 Amazon AWS",
        "AS24940 Hetzner",
        "AS13335 Cloudflare",
    ];
    const BOT_COUNTRIES: [&str; 4] = ["SG", "US", "DE", "NL"];

    let (vhost, path, status) = match seed % 6 {
        0 | 1 => (
            "eureka.gamecult.org",
            "/forge/GameCult/Aetheria/src/commit/0123456789abcdef0123456789abcdef01234567",
            200,
        ),
        2 => ("eureka.gamecult.org", "/forge/GameCult/CultLib/pulls", 200),
        3 => ("eureka.gamecult.org", "/forge/GameCult/RustToDust/issues", 200),
        4 => ("eureka.gamecult.org", "/forge/api/v1/repos/search", 200),
        _ => ("gamecult.org", "/wp-login.php", 404),
    };
    let ua = BOT_UAS[(seed as usize) % BOT_UAS.len()];
    let ip: IpAddr = [47, 88, ((seed / 100) % 250) as u8, ((seed % 200) + 1) as u8].into();
    let is_forge = vhost == "eureka.gamecult.org";
    let forge_repo = classify_forge_repo(vhost, path);
    let forge_route = is_forge.then(|| {
        forge_repo
            .as_ref()
            .map(|r| format!("/forge/{r}"))
            .unwrap_or_else(|| "/forge/api/v1".to_string())
    });
    let forge_kind = is_forge.then(|| {
        if path.starts_with("/forge/api/") {
            ForgeKind::Api
        } else {
            ForgeKind::Web
        }
    });

    ParsedAccess {
        vhost: vhost.to_string(),
        ip,
        ts_s,
        method: "GET".to_string(),
        path: path.to_string(),
        hit_path: normalize_hit_path(vhost, path),
        status,
        bytes: 4_096 + (seed % 10) * 512,
        referer: "(direct)".to_string(),
        user_agent: ua.to_string(),
        is_bot: is_bot_ua(ua),
        country: BOT_COUNTRIES[(seed as usize) % BOT_COUNTRIES.len()].to_string(),
        asn: BOT_ASNS[(seed as usize) % BOT_ASNS.len()].to_string(),
        forge_route,
        forge_repo,
        forge_kind,
    }
}
