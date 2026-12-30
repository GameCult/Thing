//! Strictly read-only CultCache snapshot readers for `heartbeat.cc` and `incidents.cc`.
//!
//! Uses `SingleFileMessagePackBackingStore::with_read_only_shared_snapshot` only — never
//! creates, writes, or exclusively locks `.cc` or sibling `.lock` files. Supports the live
//! 4-slot `poll_trace.v1` + 9-slot `InstanceTrace` schema (dollar-free), falls back to
//! the legacy 5-slot/10+-slot shape while explicitly skipping all legacy dollar-denominated
//! slots (`[1, 2]` on `InstanceTrace`, `[0, 8, 9]` on `initiative.v1`), and decodes ONLY
//! structured slots `0..=4` of `idunn.operator_incident.v1` without projecting free text.

use std::collections::BTreeMap;
use std::fmt;
use std::io::Cursor;
use std::path::Path;

use chrono::{DateTime, Utc};
use cultcache_rs::{CultCacheEnvelope, SingleFileMessagePackBackingStore, check_payload_depth};
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};

/// Safe structured projection of one `incidents.cc` envelope (`idunn.operator_incident.v1`
/// slots `0..=4`, or envelope-level metadata for unknown schemas — never free-text payload).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncidentDetail {
    pub key: String,
    pub kind: String,
    pub subject: String,
    pub age: String,
    pub recorded_at: String,
    pub schema: String,
}

/// Per-Mind decoded telemetry from `heartbeat.cc` (`poll_trace.v1` slot 1).
/// Strictly excludes dollar-denominated slots `[1, 2]`.
#[derive(Clone, Debug, PartialEq)]
pub struct MindTraceEntry {
    pub instance: String,
    pub urgency: f64,
    pub busy: bool,
    pub released: bool,
    pub waited_s: i64,
    pub idle_s: i64,
    pub filled_by: String,
    pub fill_reason: String,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CultCacheReadout {
    pub heartbeat_summary: String,
    pub heartbeat_status: String,
    pub heartbeat_observed_at_s: Option<i64>,
    pub traces: Vec<MindTraceEntry>,
    pub launches: Vec<String>,
    pub busy_count: usize,
    pub released_count: usize,
    pub total_instances: usize,
    pub incidents_summary: String,
    pub incidents_status: String,
    pub incidents_count: usize,
    pub incidents: Vec<IncidentDetail>,
}

impl Default for CultCacheReadout {
    fn default() -> Self {
        Self {
            heartbeat_summary: "pending".to_string(),
            heartbeat_status: "init".to_string(),
            heartbeat_observed_at_s: None,
            traces: Vec::new(),
            launches: Vec::new(),
            busy_count: 0,
            released_count: 0,
            total_instances: 0,
            incidents_summary: "pending".to_string(),
            incidents_status: "init".to_string(),
            incidents_count: 0,
            incidents: Vec::new(),
        }
    }
}

pub fn read_cultcache_snapshots(heartbeat_cc: &Path, incidents_cc: &Path) -> CultCacheReadout {
    read_cultcache_snapshots_at(heartbeat_cc, incidents_cc, Utc::now().timestamp())
}

pub fn read_cultcache_snapshots_at(
    heartbeat_cc: &Path,
    incidents_cc: &Path,
    now_s: i64,
) -> CultCacheReadout {
    let hb = read_heartbeat_cc_at(heartbeat_cc, now_s);
    let (incidents_summary, incidents_status, incidents_count, incidents) =
        read_incidents_cc_at(incidents_cc, now_s);
    CultCacheReadout {
        heartbeat_summary: hb.summary,
        heartbeat_status: hb.status,
        heartbeat_observed_at_s: hb.observed_at_s,
        traces: hb.traces,
        launches: hb.launches,
        busy_count: hb.busy_count,
        released_count: hb.released_count,
        total_instances: hb.total_instances,
        incidents_summary,
        incidents_status,
        incidents_count,
        incidents,
    }
}

struct HeartbeatRead {
    summary: String,
    status: String,
    observed_at_s: Option<i64>,
    traces: Vec<MindTraceEntry>,
    launches: Vec<String>,
    busy_count: usize,
    released_count: usize,
    total_instances: usize,
}

impl HeartbeatRead {
    fn err(summary: String, status: &str) -> Self {
        Self {
            summary,
            status: status.to_string(),
            observed_at_s: None,
            traces: Vec::new(),
            launches: Vec::new(),
            busy_count: 0,
            released_count: 0,
            total_instances: 0,
        }
    }
}

/// Minimal dynamic MessagePack value for positional slot inspection without exposing
/// dollar-denominated slots.
#[derive(Clone, Debug, PartialEq)]
enum MsgVal {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Bytes(usize),
    Array(Vec<MsgVal>),
    Map(Vec<(MsgVal, MsgVal)>),
}

impl MsgVal {
    fn as_array(&self) -> Option<&[MsgVal]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            Self::Float(f) if f.is_finite() => Some(*f as i64),
            _ => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Float(f) if f.is_finite() => Some(*f),
            Self::Int(n) => Some(*n as f64),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
struct MsgValSeed;

impl<'de> DeserializeSeed<'de> for MsgValSeed {
    type Value = MsgVal;

    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<MsgVal, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for MsgValSeed {
    type Value = MsgVal;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a MessagePack value")
    }

    fn visit_unit<E: de::Error>(self) -> Result<MsgVal, E> {
        Ok(MsgVal::Nil)
    }

    fn visit_none<E: de::Error>(self) -> Result<MsgVal, E> {
        Ok(MsgVal::Nil)
    }

    fn visit_bool<E: de::Error>(self, v: bool) -> Result<MsgVal, E> {
        Ok(MsgVal::Bool(v))
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<MsgVal, E> {
        Ok(MsgVal::Int(v))
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<MsgVal, E> {
        Ok(MsgVal::Int(i64::try_from(v).unwrap_or(i64::MAX)))
    }

    fn visit_f32<E: de::Error>(self, v: f32) -> Result<MsgVal, E> {
        Ok(MsgVal::Float(f64::from(v)))
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<MsgVal, E> {
        Ok(MsgVal::Float(v))
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<MsgVal, E> {
        Ok(MsgVal::Str(v.to_string()))
    }

    fn visit_bytes<E: de::Error>(self, v: &[u8]) -> Result<MsgVal, E> {
        Ok(MsgVal::Bytes(v.len()))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<MsgVal, A::Error> {
        let mut out = Vec::new();
        while let Some(item) = seq.next_element_seed(self)? {
            out.push(item);
        }
        Ok(MsgVal::Array(out))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<MsgVal, A::Error> {
        let mut out = Vec::new();
        while let Some((k, v)) = map.next_entry_seed(self, self)? {
            out.push((k, v));
        }
        Ok(MsgVal::Map(out))
    }
}

fn decode_msgval(payload: &[u8]) -> Result<MsgVal, String> {
    check_payload_depth(payload).map_err(|e| format!("depth refused: {e}"))?;
    let mut reader = rmp_serde::Deserializer::new(Cursor::new(payload));
    MsgValSeed
        .deserialize(&mut reader)
        .map_err(|e| format!("malformed msgpack: {e}"))
}

fn read_heartbeat_cc_at(path: &Path, now_s: i64) -> HeartbeatRead {
    let store = SingleFileMessagePackBackingStore::new(path);
    match store.with_read_only_shared_snapshot(|envelopes| {
        Ok(summarize_heartbeat_at(&envelopes, now_s))
    }) {
        Ok(read) => read,
        Err(err) => HeartbeatRead::err(format!("heartbeat.cc unreadable ({err})"), "unreadable"),
    }
}

fn parse_rfc3339_ts(raw: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.timestamp())
}

fn check_heartbeat_stale(
    at: i64,
    now_s: i64,
    stale_limit_s: i64,
) -> Option<HeartbeatRead> {
    let age_s = now_s.saturating_sub(at).max(0);
    if age_s > stale_limit_s {
        Some(HeartbeatRead {
            summary: format!("heartbeat.cc stale ({})", format_relative_age(at, now_s)),
            status: "stale".to_string(),
            observed_at_s: Some(at),
            traces: Vec::new(),
            launches: Vec::new(),
            busy_count: 0,
            released_count: 0,
            total_instances: 0,
        })
    } else {
        None
    }
}

fn summarize_heartbeat_at(envelopes: &[CultCacheEnvelope], now_s: i64) -> HeartbeatRead {
    let mut poll_traces: Vec<&CultCacheEnvelope> = envelopes
        .iter()
        .filter(|e| {
            e.r#type == "eureka.heartbeat.poll_trace.v1"
                || e.schema_id.as_deref() == Some("eureka.heartbeat.poll_trace.v1")
        })
        .collect();
    poll_traces.sort_by(|a, b| a.key.cmp(&b.key));

    if let Some(latest) = poll_traces.last() {
        let Ok(root) = decode_msgval(&latest.payload) else {
            return HeartbeatRead::err(
                "heartbeat.cc: schema-mismatch (poll_trace decode failed)".to_string(),
                "schema-mismatch",
            );
        };
        let Some(slots) = root.as_array() else {
            return HeartbeatRead::err(
                "heartbeat.cc: schema-mismatch (expected array)".to_string(),
                "schema-mismatch",
            );
        };
        // Live 4-slot poll_trace.v1:
        // 0: at (RFC3339), 1: tempo_s (u32), 2: instances ([9-slot InstanceTrace]), 3: launches ([String])
        if slots.len() == 4 {
            return decode_live_poll_trace(slots, now_s);
        }

        // Legacy 5-slot poll_trace.v1:
        // 0: at, 1: instances [InstanceTrace], 2: launches [run label], 3: burns, 4: classifier
        if slots.len() >= 5 && slots[1].as_array().is_some() {
            return decode_legacy_poll_trace(slots, now_s);
        }

        return HeartbeatRead::err(
            "heartbeat.cc: schema-mismatch (unrecognized poll_trace shape)".to_string(),
            "schema-mismatch",
        );
    }

    // Fallback to initiative.v1 count if no poll_trace envelopes exist yet.
    let initiatives: Vec<&CultCacheEnvelope> = envelopes
        .iter()
        .filter(|e| {
            e.r#type == "eureka.heartbeat.initiative.v1"
                || e.schema_id.as_deref() == Some("eureka.heartbeat.initiative.v1")
        })
        .collect();
    if initiatives.is_empty() {
        return HeartbeatRead::err(
            format!("heartbeat.cc: 0 poll traces ({} envelopes)", envelopes.len()),
            "live",
        );
    }
    // initiative.v1 positional slots: skip dollar slots 0, 8, 9; verify minimum shape
    let mut valid = 0usize;
    for env in &initiatives {
        if let Ok(val) = decode_msgval(&env.payload) {
            if let Some(arr) = val.as_array() {
                if arr.len() >= 12 {
                    valid += 1;
                }
            }
        }
    }
    if valid == 0 {
        return HeartbeatRead::err(
            "heartbeat.cc: schema-mismatch (initiative shape)".to_string(),
            "schema-mismatch",
        );
    }
    HeartbeatRead::err(
        format!("heartbeat: {valid} initiatives tracked (no poll_trace yet)"),
        "live",
    )
}

fn parse_positive_score(raw: &str) -> Option<f64> {
    raw.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0)
}

fn decode_live_poll_trace(slots: &[MsgVal], now_s: i64) -> HeartbeatRead {
    let Some(at_s) = slots[0].as_str().and_then(parse_rfc3339_ts) else {
        return HeartbeatRead::err(
            "heartbeat.cc: schema-mismatch (invalid poll_trace timestamp)".to_string(),
            "schema-mismatch",
        );
    };
    let Some(tempo_s) = slots[1].as_i64().filter(|&t| t >= 0) else {
        return HeartbeatRead::err(
            "heartbeat.cc: schema-mismatch (tempo_s not int)".to_string(),
            "schema-mismatch",
        );
    };
    let stale_limit_s = tempo_s.max(60).saturating_mul(3).max(900);
    if let Some(stale) = check_heartbeat_stale(at_s, now_s, stale_limit_s) {
        return stale;
    }
    let Some(instances) = slots[2].as_array() else {
        return HeartbeatRead::err(
            "heartbeat.cc: schema-mismatch (instances not array)".to_string(),
            "schema-mismatch",
        );
    };
    let launches: Vec<String> = slots[3]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    struct RawLiveTrace {
        instance: String,
        urgency_permille: i64,
        addressed: bool,
        busy: bool,
        released: bool,
        idle_s: i64,
        score: String,
        score_val: Option<f64>,
        note: String,
    }

    let mut raw_traces = Vec::with_capacity(instances.len());
    for inst in instances {
        let Some(i_slots) = inst.as_array() else {
            return HeartbeatRead::err(
                "heartbeat.cc: schema-mismatch (instance trace not array)".to_string(),
                "schema-mismatch",
            );
        };
        if i_slots.len() < 9 {
            return HeartbeatRead::err(
                "heartbeat.cc: schema-mismatch (short 9-slot instance trace)".to_string(),
                "schema-mismatch",
            );
        }
        let instance = i_slots[0].as_str().unwrap_or("unknown").to_string();
        // i_slots[1] is retired vote_beat_s: Option<u32>
        let urgency_permille = i_slots[2].as_i64().unwrap_or(0).max(0);
        let addressed = i_slots[3].as_bool().unwrap_or(false);
        let busy = i_slots[4].as_bool().unwrap_or(false);
        let released = i_slots[5].as_bool().unwrap_or(false);
        let idle_s = i_slots[6].as_i64().unwrap_or(-1).max(0);
        let score = i_slots[7].as_str().unwrap_or("").trim().to_string();
        let score_val = parse_positive_score(&score);
        let note = i_slots[8].as_str().unwrap_or("").trim().to_string();

        raw_traces.push(RawLiveTrace {
            instance,
            urgency_permille,
            addressed,
            busy,
            released,
            idle_s,
            score,
            score_val,
            note,
        });
    }

    let max_score = raw_traces
        .iter()
        .filter_map(|r| r.score_val)
        .fold(0.0_f64, f64::max);

    let mut busy_count = 0usize;
    let mut released_count = 0usize;
    let mut traces = Vec::with_capacity(raw_traces.len());

    for r in raw_traces {
        if r.busy {
            busy_count += 1;
        }
        if r.released {
            released_count += 1;
        }

        let urgency = if r.urgency_permille > 0 {
            (r.urgency_permille as f64 / 1000.0).clamp(0.0, 1.0)
        } else if let Some(s) = r.score_val {
            if max_score > 0.0 {
                (s / max_score).clamp(0.05, 1.0)
            } else {
                0.0
            }
        } else {
            0.0
        };

        let fill_reason = if !r.note.is_empty() {
            r.note.clone()
        } else if r.addressed && r.busy {
            "addressed · running".to_string()
        } else if r.addressed {
            "addressed · queued".to_string()
        } else if r.busy {
            "running turn".to_string()
        } else if !r.score.is_empty() {
            format!("score {}", r.score)
        } else if r.released {
            "released · eligible".to_string()
        } else {
            "brake held".to_string()
        };

        traces.push(MindTraceEntry {
            instance: r.instance,
            urgency,
            busy: r.busy,
            released: r.released,
            waited_s: 0,
            idle_s: r.idle_s,
            filled_by: String::new(),
            fill_reason,
            note: r.note,
        });
    }

    let total = traces.len();
    HeartbeatRead {
        summary: format!(
            "tempo {tempo_s}s · {busy_count}/{total} busy · {released_count} rel · {} run",
            launches.len()
        ),
        status: "live".to_string(),
        observed_at_s: Some(at_s),
        traces,
        launches,
        busy_count,
        released_count,
        total_instances: total,
    }
}

fn decode_legacy_poll_trace(slots: &[MsgVal], now_s: i64) -> HeartbeatRead {
    let Some(at_s) = slots[0].as_str().and_then(parse_rfc3339_ts) else {
        return HeartbeatRead::err(
            "heartbeat.cc: schema-mismatch (invalid poll_trace timestamp)".to_string(),
            "schema-mismatch",
        );
    };
    if let Some(stale) = check_heartbeat_stale(at_s, now_s, 900) {
        return stale;
    }
    let Some(instances) = slots[1].as_array() else {
        return HeartbeatRead::err(
            "heartbeat.cc: schema-mismatch (instances not array)".to_string(),
            "schema-mismatch",
        );
    };
    let launches: Vec<String> = slots[2]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let classifier = slots[4].as_str().unwrap_or("unknown");

    let mut busy_count = 0usize;
    let mut released_count = 0usize;
    let mut max_waited_s = 0i64;
    let mut max_idle_s = 0i64;
    let mut traces = Vec::with_capacity(instances.len());

    for inst in instances {
        let Some(i_slots) = inst.as_array() else {
            return HeartbeatRead::err(
                "heartbeat.cc: schema-mismatch (instance trace not array)".to_string(),
                "schema-mismatch",
            );
        };
        // Legacy InstanceTrace positional slots:
        // 0: instance, [1: skipped dollar slot], [2: skipped dollar rate slot],
        // 3: urgency, 4: urgency_age_s, 5: busy, 6: released,
        // 7: crossing_at, 8: waited_s, 9: idle_s, 10: filled_by, 11: fill_reason, 12: note
        if i_slots.len() < 10 {
            return HeartbeatRead::err(
                "heartbeat.cc: schema-mismatch (short instance trace)".to_string(),
                "schema-mismatch",
            );
        }
        let instance = i_slots[0].as_str().unwrap_or("unknown").to_string();
        // Explicitly NEVER read slots 1 or 2 (dollar-denominated fields).
        let urgency = i_slots[3].as_f64().unwrap_or(0.0).max(0.0);
        let busy = i_slots[5].as_bool().unwrap_or(false);
        let released = i_slots[6].as_bool().unwrap_or(false);
        let waited_s = i_slots[8].as_i64().unwrap_or(0);
        let idle_s = i_slots[9].as_i64().unwrap_or(0);
        let filled_by = i_slots
            .get(10)
            .and_then(MsgVal::as_str)
            .unwrap_or("")
            .to_string();
        let fill_reason = i_slots
            .get(11)
            .and_then(MsgVal::as_str)
            .unwrap_or("")
            .to_string();
        let note = i_slots
            .get(12)
            .and_then(MsgVal::as_str)
            .unwrap_or("")
            .to_string();

        if busy {
            busy_count += 1;
        }
        if released {
            released_count += 1;
        }
        max_waited_s = max_waited_s.max(waited_s);
        max_idle_s = max_idle_s.max(idle_s);

        traces.push(MindTraceEntry {
            instance,
            urgency,
            busy,
            released,
            waited_s,
            idle_s,
            filled_by,
            fill_reason,
            note,
        });
    }

    let total = instances.len();
    HeartbeatRead {
        summary: format!(
            "heartbeat: busy {busy_count}/{total} · released {released_count} · max wait {max_waited_s}s · max idle {max_idle_s}s · launches {} · classifier {classifier}",
            launches.len()
        ),
        status: "live".to_string(),
        observed_at_s: Some(at_s),
        traces,
        launches,
        busy_count,
        released_count,
        total_instances: total,
    }
}

const IDUNN_OPERATOR_INCIDENT_V1: &str = "idunn.operator_incident.v1";

fn read_incidents_cc_at(path: &Path, now_s: i64) -> (String, String, usize, Vec<IncidentDetail>) {
    let store = SingleFileMessagePackBackingStore::new(path);
    match store.with_read_only_shared_snapshot(|envelopes| {
        Ok((
            summarize_incidents(&envelopes),
            decode_incidents(&envelopes, now_s),
            envelopes.len(),
        ))
    }) {
        Ok((summary, incidents, count)) => (summary, "live".to_string(), count, incidents),
        Err(err) => (
            format!("incidents.cc unreadable ({err})"),
            "unreadable".to_string(),
            0,
            Vec::new(),
        ),
    }
}

pub fn format_relative_age(ts_s: i64, now_s: i64) -> String {
    let diff = now_s.saturating_sub(ts_s).max(0);
    if diff < 60 {
        format!("{diff}s ago")
    } else if diff < 3_600 {
        format!("{}m ago", diff / 60)
    } else if diff < 86_400 {
        format!("{}h ago", diff / 3_600)
    } else {
        format!("{}d ago", diff / 86_400)
    }
}

fn format_stored_at(stored_at: &str, now_s: i64) -> (String, String, i64) {
    if let Ok(dt) = DateTime::parse_from_rfc3339(stored_at.trim()) {
        let utc = dt.with_timezone(&Utc);
        let ts_s = utc.timestamp();
        (
            utc.format("%Y-%m-%d %H:%M UTC").to_string(),
            format_relative_age(ts_s, now_s),
            ts_s,
        )
    } else {
        let fallback = if stored_at.trim().is_empty() {
            "-".to_string()
        } else {
            stored_at.trim().to_string()
        };
        (fallback, "recorded".to_string(), 0)
    }
}

fn decode_incident_envelope(env: &CultCacheEnvelope, now_s: i64) -> (i64, IncidentDetail) {
    let envelope_schema = env
        .schema_id
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(env.r#type.as_str())
        .to_string();

    let is_operator_incident = env.r#type == IDUNN_OPERATOR_INCIDENT_V1
        || env.schema_id.as_deref() == Some(IDUNN_OPERATOR_INCIDENT_V1);

    if is_operator_incident {
        if let Ok(val) = decode_msgval(&env.payload) {
            if let Some(slots) = val.as_array() {
                // Strictly decode ONLY structured slots 0..=4; never inspect slots 5+.
                if slots.len() >= 5 && slots[0].as_str() == Some(IDUNN_OPERATOR_INCIDENT_V1) {
                    let key = slots[1]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(env.key.as_str())
                        .to_string();
                    let kind = slots[2]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("unknown")
                        .to_string();
                    let subject = slots[3]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("unknown")
                        .to_string();
                    let (recorded_at, age, sort_ts) = match slots[4]
                        .as_i64()
                        .filter(|&ms| ms > 0)
                        .and_then(DateTime::<Utc>::from_timestamp_millis)
                    {
                        Some(dt) => {
                            let ts_s = dt.timestamp();
                            (
                                dt.format("%Y-%m-%d %H:%M UTC").to_string(),
                                format_relative_age(ts_s, now_s),
                                ts_s,
                            )
                        }
                        None => format_stored_at(&env.stored_at, now_s),
                    };
                    return (
                        sort_ts,
                        IncidentDetail {
                            key,
                            kind,
                            subject,
                            age,
                            recorded_at,
                            schema: IDUNN_OPERATOR_INCIDENT_V1.to_string(),
                        },
                    );
                }
            }
        }
    }

    // Graceful envelope-metadata fallback for any other schema (never reads payload free text).
    let (recorded_at, age, sort_ts) = format_stored_at(&env.stored_at, now_s);
    (
        sort_ts,
        IncidentDetail {
            key: env.key.clone(),
            kind: env.r#type.clone(),
            subject: env.key.clone(),
            age,
            recorded_at,
            schema: envelope_schema,
        },
    )
}

fn decode_incidents(envelopes: &[CultCacheEnvelope], now_s: i64) -> Vec<IncidentDetail> {
    let mut rows: Vec<(i64, IncidentDetail)> = envelopes
        .iter()
        .map(|env| decode_incident_envelope(env, now_s))
        .collect();
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.key.cmp(&b.1.key)));
    rows.into_iter().map(|(_, detail)| detail).collect()
}

fn summarize_incidents(envelopes: &[CultCacheEnvelope]) -> String {
    let mut by_schema: BTreeMap<&str, usize> = BTreeMap::new();
    for env in envelopes {
        let key = env.schema_id.as_deref().unwrap_or(env.r#type.as_str());
        *by_schema.entry(key).or_insert(0) += 1;
    }
    if by_schema.is_empty() {
        return "incidents.cc: 0 envelopes".to_string();
    }
    let breakdown: Vec<String> = by_schema
        .into_iter()
        .take(4)
        .map(|(k, count)| format!("{k}={count}"))
        .collect();
    format!(
        "incidents.cc: {} envelopes ({})",
        envelopes.len(),
        breakdown.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use cultcache_rs::CacheBackingStore;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "ygg-cc-test-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn cultcache_readonly_and_no_dollars() {
        let dir = temp_dir("ro");
        let hb_path = dir.join("heartbeat.cc");
        let inc_path = dir.join("incidents.cc");

        let sentinel_a = 98765.43_f64;
        let sentinel_b = 123.45_f64;
        let inst_a = (
            "libby",
            sentinel_a,
            sentinel_b,
            0.8_f64,
            12_i64,
            true,
            false,
            0_i64,
            45_i64,
            18_i64,
            "quota",
            "ok",
            "reviewing PR",
        );
        let inst_b = (
            "eureka",
            sentinel_a,
            sentinel_b,
            0.2_f64,
            5_i64,
            false,
            true,
            0_i64,
            120_i64,
            90_i64,
            "none",
            "held",
            "idle wait",
        );
        let poll_payload = rmp_serde::to_vec(&(
            "2026-12-28T20:00:00Z",
            vec![inst_a, inst_b],
            vec!["libby:run:01"],
            Vec::<String>::new(),
            "ready",
        ))
        .unwrap();

        let env = CultCacheEnvelope {
            key: "0001735416000".to_string(),
            r#type: "eureka.heartbeat.poll_trace.v1".to_string(),
            payload: poll_payload,
            stored_at: "2026-12-28T20:00:00Z".to_string(),
            schema_id: Some("eureka.heartbeat.poll_trace.v1".to_string()),
        };

        let mut hb_store = SingleFileMessagePackBackingStore::new(&hb_path);
        hb_store.push(&env).unwrap();
        let hb_lock = dir.join("heartbeat.cc.lock");
        if !hb_lock.exists() {
            std::fs::write(&hb_lock, b"").unwrap();
        }
        let before_cc = std::fs::read(&hb_path).unwrap();

        let inc_env = CultCacheEnvelope {
            key: "inc-1".to_string(),
            r#type: "idunn.incident.v1".to_string(),
            payload: rmp_serde::to_vec(&("private-incident-text-must-not-leak", 1_i64)).unwrap(),
            stored_at: "2026-12-28T20:00:00Z".to_string(),
            schema_id: Some("idunn.incident.v1".to_string()),
        };
        let mut inc_store = SingleFileMessagePackBackingStore::new(&inc_path);
        inc_store.push(&inc_env).unwrap();
        let inc_lock = dir.join("incidents.cc.lock");
        if !inc_lock.exists() {
            std::fs::write(&inc_lock, b"").unwrap();
        }

        let ro_now_s = DateTime::parse_from_rfc3339("2026-12-28T20:00:10Z")
            .unwrap()
            .timestamp();
        let readout = read_cultcache_snapshots_at(&hb_path, &inc_path, ro_now_s);
        assert_eq!(readout.heartbeat_status, "live");
        assert_eq!(readout.incidents_status, "live");
        assert_eq!(readout.incidents_count, 1);
        assert_eq!(readout.busy_count, 1);
        assert_eq!(readout.released_count, 1);
        assert_eq!(readout.total_instances, 2);
        assert_eq!(readout.launches, vec!["libby:run:01".to_string()]);
        assert_eq!(readout.traces.len(), 2);
        assert_eq!(readout.traces[0].instance, "libby");
        assert!(readout.traces[0].busy);
        assert_eq!(readout.traces[0].note, "reviewing PR");
        assert!((readout.traces[0].urgency - 0.8).abs() < 1e-6);
        assert_eq!(readout.traces[1].instance, "eureka");
        assert!(readout.traces[1].released);
        assert_eq!(readout.traces[1].fill_reason, "held");

        assert!(readout.heartbeat_summary.contains("busy 1/2"));
        assert!(readout.heartbeat_summary.contains("released 1"));
        assert!(readout.heartbeat_summary.contains("max wait 120s"));
        assert!(readout.heartbeat_summary.contains("max idle 90s"));
        assert!(readout.heartbeat_summary.contains("launches 1"));
        assert!(readout.heartbeat_summary.contains("classifier ready"));

        let debug_dump = format!("{readout:?}");
        assert!(!debug_dump.contains("98765"));
        assert!(!debug_dump.contains("123.45"));
        assert!(!debug_dump.contains("usd"));
        assert!(!debug_dump.contains("private-incident-text-must-not-leak"));
        assert!(readout.incidents_summary.contains("1 envelopes"));

        assert_eq!(std::fs::read(&hb_path).unwrap(), before_cc);

        let missing_ro = read_cultcache_snapshots(&dir.join("missing.cc"), &dir.join("missing2.cc"));
        assert_eq!(missing_ro.heartbeat_status, "unreadable");
        assert_eq!(missing_ro.incidents_status, "unreadable");
        assert!(missing_ro.traces.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn live_4slot_poll_trace_and_9slot_instances_decode_cleanly() {
        let dir = temp_dir("live4");
        let hb_path = dir.join("heartbeat.cc");
        let inc_path = dir.join("incidents.cc");

        let instances = vec![
            (
                "eureka",
                Option::<u32>::None,
                1000_u16,
                true,
                true,
                true,
                0_i64,
                "80.600",
                "",
            ),
            (
                "libby",
                Option::<u32>::None,
                0_u16,
                false,
                false,
                true,
                240_i64,
                "5.027",
                "",
            ),
            (
                "heimdall",
                Option::<u32>::None,
                0_u16,
                false,
                false,
                true,
                7200_i64,
                "3.100",
                "",
            ),
            (
                "kiko",
                Option::<u32>::None,
                0_u16,
                false,
                false,
                true,
                259200_i64,
                "2.000",
                "",
            ),
            (
                "aqua",
                Option::<u32>::None,
                0_u16,
                false,
                false,
                true,
                -1_i64,
                "",
                "",
            ),
            (
                "weksa",
                Option::<u32>::None,
                0_u16,
                false,
                false,
                true,
                600_i64,
                "1.500",
                "",
            ),
            (
                "nibu",
                Option::<u32>::None,
                0_u16,
                false,
                false,
                true,
                900_i64,
                "1.250",
                "",
            ),
            (
                "void",
                Option::<u32>::None,
                0_u16,
                false,
                false,
                true,
                1800_i64,
                "0.800",
                "custom status note",
            ),
        ];

        let poll_payload = rmp_serde::to_vec(&(
            "2026-12-02T13:44:56.051138079Z",
            120_u32,
            instances,
            vec!["eureka"],
        ))
        .unwrap();

        let env = CultCacheEnvelope {
            key: "0001764683096".to_string(),
            r#type: "eureka.heartbeat.poll_trace.v1".to_string(),
            payload: poll_payload,
            stored_at: "2026-12-02T13:44:56Z".to_string(),
            schema_id: Some("eureka.heartbeat.poll_trace.v1".to_string()),
        };

        let mut hb_store = SingleFileMessagePackBackingStore::new(&hb_path);
        hb_store.push(&env).unwrap();

        let trace_at_s = DateTime::parse_from_rfc3339("2026-12-02T13:44:56.051138079Z")
            .unwrap()
            .timestamp();
        let fresh_now_s = trace_at_s + 30;
        let readout = read_cultcache_snapshots_at(&hb_path, &inc_path, fresh_now_s);
        assert_eq!(readout.heartbeat_status, "live");
        assert_eq!(readout.heartbeat_observed_at_s, Some(trace_at_s));
        assert_eq!(readout.busy_count, 1);
        assert_eq!(readout.released_count, 8);
        assert_eq!(readout.total_instances, 8);
        assert_eq!(readout.traces.len(), 8);
        assert_eq!(readout.launches, vec!["eureka".to_string()]);
        assert_eq!(readout.heartbeat_summary, "tempo 120s · 1/8 busy · 8 rel · 1 run");

        let eureka = &readout.traces[0];
        assert_eq!(eureka.instance, "eureka");
        assert!(eureka.busy);
        assert!(eureka.released);
        assert!((eureka.urgency - 1.0).abs() < 1e-6);
        assert_eq!(eureka.fill_reason, "addressed · running");

        let libby = &readout.traces[1];
        assert_eq!(libby.instance, "libby");
        assert!(!libby.busy);
        assert!(libby.released);
        assert_eq!(libby.idle_s, 240);
        assert_eq!(libby.waited_s, 0);
        assert!(libby.urgency > 0.0 && libby.urgency < 0.1);
        assert_eq!(libby.fill_reason, "score 5.027");

        let aqua = &readout.traces[4];
        assert_eq!(aqua.instance, "aqua");
        assert_eq!(aqua.idle_s, 0);
        assert_eq!(aqua.urgency, 0.0);
        assert_eq!(aqua.fill_reason, "released · eligible");

        let void = &readout.traces[7];
        assert_eq!(void.fill_reason, "custom status note");
        assert_eq!(void.note, "custom status note");

        // 28 days later: stale poll_trace.v1 must NOT project frozen BUSY rows as live!
        let stale_now_s = trace_at_s + 28 * 86_400;
        let stale_ro = read_cultcache_snapshots_at(&hb_path, &inc_path, stale_now_s);
        assert_eq!(stale_ro.heartbeat_status, "stale");
        assert_eq!(stale_ro.heartbeat_observed_at_s, Some(trace_at_s));
        assert!(stale_ro.traces.is_empty());
        assert!(stale_ro.launches.is_empty());
        assert_eq!(stale_ro.busy_count, 0);
        assert_eq!(stale_ro.released_count, 0);
        assert_eq!(stale_ro.total_instances, 0);
        assert!(
            stale_ro.heartbeat_summary.contains("28d ago"),
            "expected 28d ago in summary, got {:?}",
            stale_ro.heartbeat_summary
        );

        // Future-skewed timestamp must not underflow and stays live.
        let future_ro = read_cultcache_snapshots_at(&hb_path, &inc_path, trace_at_s - 600);
        assert_eq!(future_ro.heartbeat_status, "live");
        assert_eq!(future_ro.heartbeat_observed_at_s, Some(trace_at_s));
        assert_eq!(future_ro.traces.len(), 8);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_5slot_poll_trace_stale_detection() {
        let dir = temp_dir("legacy5stale");
        let hb_path = dir.join("heartbeat.cc");
        let inc_path = dir.join("incidents.cc");

        let inst_a = (
            "eureka",
            0.0_f64,
            0.0_f64,
            0.9_f64,
            10_i64,
            true,
            false,
            0_i64,
            5_i64,
            0_i64,
            "quota",
            "ok",
            "frozen task",
        );
        let poll_payload = rmp_serde::to_vec(&(
            "2026-12-02T13:44:56Z",
            vec![inst_a],
            vec!["eureka:run:01"],
            Vec::<String>::new(),
            "ready",
        ))
        .unwrap();
        let env = CultCacheEnvelope {
            key: "0001796219096".to_string(),
            r#type: "eureka.heartbeat.poll_trace.v1".to_string(),
            payload: poll_payload,
            stored_at: "2026-12-02T13:44:56Z".to_string(),
            schema_id: Some("eureka.heartbeat.poll_trace.v1".to_string()),
        };
        let mut hb_store = SingleFileMessagePackBackingStore::new(&hb_path);
        hb_store.push(&env).unwrap();

        let at_s = DateTime::parse_from_rfc3339("2026-12-02T13:44:56Z")
            .unwrap()
            .timestamp();

        let fresh = read_cultcache_snapshots_at(&hb_path, &inc_path, at_s + 100);
        assert_eq!(fresh.heartbeat_status, "live");
        assert_eq!(fresh.traces.len(), 1);
        assert_eq!(fresh.busy_count, 1);

        let stale = read_cultcache_snapshots_at(&hb_path, &inc_path, at_s + 1_000);
        assert_eq!(stale.heartbeat_status, "stale");
        assert_eq!(stale.heartbeat_observed_at_s, Some(at_s));
        assert!(stale.traces.is_empty());
        assert!(stale.launches.is_empty());
        assert_eq!(stale.busy_count, 0);
        assert!(stale.heartbeat_summary.contains("16m ago"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn poll_trace_invalid_timestamps_fail_closed_to_schema_mismatch() {
        let dir = temp_dir("badts");
        let inc_path = dir.join("missing-inc.cc");
        let now_s = 1_798_600_000_i64;

        let live_inst = vec![(
            "eureka",
            Option::<u32>::None,
            1000_u16,
            true,
            true,
            true,
            0_i64,
            "80.0",
            "",
        )];
        let legacy_inst = vec![(
            "eureka",
            0.0_f64,
            0.0_f64,
            0.9_f64,
            10_i64,
            true,
            false,
            0_i64,
            5_i64,
            0_i64,
            "quota",
            "ok",
            "frozen",
        )];

        let bad_cases: [(&str, Vec<u8>); 6] = [
            (
                "live-null",
                rmp_serde::to_vec(&(Option::<String>::None, 120_u32, &live_inst, vec!["eureka"]))
                    .unwrap(),
            ),
            (
                "live-malformed",
                rmp_serde::to_vec(&("not-a-timestamp", 120_u32, &live_inst, vec!["eureka"]))
                    .unwrap(),
            ),
            (
                "live-int",
                rmp_serde::to_vec(&(1_798_600_000_i64, 120_u32, &live_inst, vec!["eureka"]))
                    .unwrap(),
            ),
            (
                "legacy-null",
                rmp_serde::to_vec(&(
                    Option::<String>::None,
                    &legacy_inst,
                    vec!["eureka:run:01"],
                    Vec::<String>::new(),
                    "ready",
                ))
                .unwrap(),
            ),
            (
                "legacy-malformed",
                rmp_serde::to_vec(&(
                    "2026-99-99",
                    &legacy_inst,
                    vec!["eureka:run:01"],
                    Vec::<String>::new(),
                    "ready",
                ))
                .unwrap(),
            ),
            (
                "legacy-int",
                rmp_serde::to_vec(&(
                    1_735_416_000_i64,
                    &legacy_inst,
                    vec!["eureka:run:01"],
                    Vec::<String>::new(),
                    "ready",
                ))
                .unwrap(),
            ),
        ];

        for (tag, payload) in bad_cases {
            let hb_path = dir.join(format!("{tag}.cc"));
            let mut store = SingleFileMessagePackBackingStore::new(&hb_path);
            store
                .push(&CultCacheEnvelope {
                    key: "0001".to_string(),
                    r#type: "eureka.heartbeat.poll_trace.v1".to_string(),
                    payload,
                    stored_at: "2026-12-30T00:00:00Z".to_string(),
                    schema_id: Some("eureka.heartbeat.poll_trace.v1".to_string()),
                })
                .unwrap();

            let ro = read_cultcache_snapshots_at(&hb_path, &inc_path, now_s);
            assert_eq!(ro.heartbeat_status, "schema-mismatch", "{tag} must fail closed");
            assert!(ro.traces.is_empty(), "{tag} must emit 0 traces");
            assert!(ro.launches.is_empty(), "{tag} must emit 0 launches");
            assert_eq!(ro.heartbeat_observed_at_s, None, "{tag}");
        }

        // Extreme tempo_s must saturate rather than overflow.
        let extreme_path = dir.join("extreme-tempo.cc");
        let mut extreme_store = SingleFileMessagePackBackingStore::new(&extreme_path);
        let extreme_payload = rmp_serde::to_vec(&(
            "2026-12-30T00:00:00Z",
            i64::MAX,
            &live_inst,
            vec!["eureka"],
        ))
        .unwrap();
        extreme_store
            .push(&CultCacheEnvelope {
                key: "0001".to_string(),
                r#type: "eureka.heartbeat.poll_trace.v1".to_string(),
                payload: extreme_payload,
                stored_at: "2026-12-30T00:00:00Z".to_string(),
                schema_id: Some("eureka.heartbeat.poll_trace.v1".to_string()),
            })
            .unwrap();
        let ro_ext = read_cultcache_snapshots_at(&extreme_path, &inc_path, now_s);
        assert_eq!(ro_ext.heartbeat_status, "live");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn idunn_operator_incident_v1_decodes_7_slots_without_leaking_extra_slots() {
        let dir = temp_dir("incv1");
        let hb_path = dir.join("missing-hb.cc");
        let inc_path = dir.join("incidents.cc");

        let ts_ms: u64 = 1_790_810_515_156; // 2026-09-30 23:21:55 UTC
        let now_s: i64 = 1_798_601_646; // 2026-12-30 03:34:06 UTC (~90d later)

        let payload_7slot = rmp_serde::to_vec(&(
            "idunn.operator_incident.v1",
            "continuity-exhausted:raven-muninn:1790810515156",
            "continuity-exhausted",
            "raven-muninn",
            ts_ms,
            Option::<String>::None,
            Option::<String>::None,
        ))
        .unwrap();

        let payload_extra_secret_slots = rmp_serde::to_vec(&(
            "idunn.operator_incident.v1",
            "heartbeat-missed:void:1798515246000",
            "heartbeat-missed",
            "void",
            1_798_515_246_000_u64,
            "secret-free-text-slot-5-must-not-leak",
            "secret-free-text-slot-6-must-not-leak",
        ))
        .unwrap();

        let unknown_schema_payload =
            rmp_serde::to_vec(&("private-unknown-schema-secret", 42_i64)).unwrap();

        let payload_zero_ts = rmp_serde::to_vec(&(
            "idunn.operator_incident.v1",
            "zero-ts:kiko:0",
            "zero-ts-test",
            "kiko",
            0_i64,
        ))
        .unwrap();

        let mut inc_store = SingleFileMessagePackBackingStore::new(&inc_path);
        inc_store
            .push(&CultCacheEnvelope {
                key: "zero-ts:kiko:0".to_string(),
                r#type: "idunn.operator_incident.v1".to_string(),
                payload: payload_zero_ts,
                stored_at: "2026-12-29T15:34:06Z".to_string(),
                schema_id: Some("idunn.operator_incident.v1".to_string()),
            })
            .unwrap();
        inc_store
            .push(&CultCacheEnvelope {
                key: "continuity-exhausted:raven-muninn:1790810515156".to_string(),
                r#type: "idunn.operator_incident.v1".to_string(),
                payload: payload_7slot,
                stored_at: "2026-09-30T23:21:55Z".to_string(),
                schema_id: Some("idunn.operator_incident.v1".to_string()),
            })
            .unwrap();
        inc_store
            .push(&CultCacheEnvelope {
                key: "heartbeat-missed:void:1798515246000".to_string(),
                r#type: "idunn.operator_incident.v1".to_string(),
                payload: payload_extra_secret_slots,
                stored_at: "2026-12-29T03:34:06Z".to_string(),
                schema_id: Some("idunn.operator_incident.v1".to_string()),
            })
            .unwrap();
        inc_store
            .push(&CultCacheEnvelope {
                key: "legacy-key-1".to_string(),
                r#type: "idunn.legacy_notice.v0".to_string(),
                payload: unknown_schema_payload,
                stored_at: "2026-12-28T20:00:00Z".to_string(),
                schema_id: Some("idunn.legacy_notice.v0".to_string()),
            })
            .unwrap();

        let readout = read_cultcache_snapshots_at(&hb_path, &inc_path, now_s);
        assert_eq!(readout.incidents_status, "live");
        assert_eq!(readout.incidents_count, 4);
        assert_eq!(readout.incidents.len(), 4);

        let zero_ts = readout
            .incidents
            .iter()
            .find(|i| i.subject == "kiko")
            .unwrap();
        assert_eq!(zero_ts.recorded_at, "2026-12-29 15:34 UTC");
        assert_eq!(zero_ts.age, "12h ago");
        assert!(!zero_ts.recorded_at.contains("1970-01-01"));

        // Sorted newest-first: void (1d ago), legacy (1d ago / 2026-12-28), raven-muninn (90d ago)
        let void_inc = readout
            .incidents
            .iter()
            .find(|i| i.subject == "void")
            .unwrap();
        assert_eq!(void_inc.kind, "heartbeat-missed");
        assert_eq!(void_inc.age, "1d ago");
        assert!(void_inc.recorded_at.contains("2026-12-29"));
        assert_eq!(void_inc.schema, "idunn.operator_incident.v1");

        let raven = readout
            .incidents
            .iter()
            .find(|i| i.subject == "raven-muninn")
            .unwrap();
        assert_eq!(raven.key, "continuity-exhausted:raven-muninn:1790810515156");
        assert_eq!(raven.kind, "continuity-exhausted");
        assert_eq!(raven.age, "90d ago");
        assert!(raven.recorded_at.contains("2026-09-30"));
        assert_eq!(raven.schema, "idunn.operator_incident.v1");

        let legacy = readout
            .incidents
            .iter()
            .find(|i| i.key == "legacy-key-1")
            .unwrap();
        assert_eq!(legacy.kind, "idunn.legacy_notice.v0");
        assert_eq!(legacy.subject, "legacy-key-1");
        assert!(legacy.recorded_at.contains("2026-12-28"));
        assert_eq!(legacy.schema, "idunn.legacy_notice.v0");

        let debug_dump = format!("{readout:?}");
        assert!(!debug_dump.contains("secret-free-text-slot-5-must-not-leak"));
        assert!(!debug_dump.contains("secret-free-text-slot-6-must-not-leak"));
        assert!(!debug_dump.contains("private-unknown-schema-secret"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
