//! Strictly read-only CultCache snapshot readers for `heartbeat.cc` and `incidents.cc`.
//!
//! Uses `SingleFileMessagePackBackingStore::with_read_only_shared_snapshot` only — never
//! creates, writes, or exclusively locks `.cc` or sibling `.lock` files. Positional reads on
//! `heartbeat.cc` explicitly skip all dollar-denominated slots, and `incidents.cc` exposes
//! envelope counts only without projecting free text.

use std::collections::BTreeMap;
use std::fmt;
use std::io::Cursor;
use std::path::Path;

use cultcache_rs::{CultCacheEnvelope, SingleFileMessagePackBackingStore, check_payload_depth};
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};

#[derive(Clone, Debug, PartialEq)]
pub struct CultCacheReadout {
    pub heartbeat_summary: String,
    pub heartbeat_status: String,
    pub incidents_summary: String,
    pub incidents_status: String,
}

pub fn read_cultcache_snapshots(heartbeat_cc: &Path, incidents_cc: &Path) -> CultCacheReadout {
    let (heartbeat_summary, heartbeat_status) = read_heartbeat_cc(heartbeat_cc);
    let (incidents_summary, incidents_status) = read_incidents_cc(incidents_cc);
    CultCacheReadout {
        heartbeat_summary,
        heartbeat_status,
        incidents_summary,
        incidents_status,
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

fn read_heartbeat_cc(path: &Path) -> (String, String) {
    let store = SingleFileMessagePackBackingStore::new(path);
    match store.with_read_only_shared_snapshot(|envelopes| Ok(summarize_heartbeat(&envelopes))) {
        Ok((summary, status)) => (summary, status),
        Err(err) => (
            format!("heartbeat.cc unreadable ({err})"),
            "unreadable".to_string(),
        ),
    }
}

fn summarize_heartbeat(envelopes: &[CultCacheEnvelope]) -> (String, String) {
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
            return (
                "heartbeat.cc: schema-mismatch (poll_trace decode failed)".to_string(),
                "schema-mismatch".to_string(),
            );
        };
        let Some(slots) = root.as_array() else {
            return (
                "heartbeat.cc: schema-mismatch (expected array)".to_string(),
                "schema-mismatch".to_string(),
            );
        };
        // poll_trace.v1 positional slots:
        // 0: at, 1: instances [InstanceTrace], 2: launches [run label], 3: burns, 4: classifier
        if slots.len() < 5 {
            return (
                "heartbeat.cc: schema-mismatch (short poll_trace)".to_string(),
                "schema-mismatch".to_string(),
            );
        }
        let Some(instances) = slots[1].as_array() else {
            return (
                "heartbeat.cc: schema-mismatch (instances not array)".to_string(),
                "schema-mismatch".to_string(),
            );
        };
        let launches = slots[2].as_array().map_or(0, |a| a.len());
        let classifier = slots[4].as_str().unwrap_or("unknown");

        let mut busy_count = 0usize;
        let mut released_count = 0usize;
        let mut max_waited_s = 0i64;
        let mut max_idle_s = 0i64;

        for inst in instances {
            let Some(i_slots) = inst.as_array() else {
                return (
                    "heartbeat.cc: schema-mismatch (instance trace not array)".to_string(),
                    "schema-mismatch".to_string(),
                );
            };
            // InstanceTrace positional slots:
            // 0: instance, [1: skipped dollar slot], [2: skipped dollar rate slot],
            // 3: urgency, 4: urgency_age_s, 5: busy, 6: released,
            // 7: crossing_at, 8: waited_s, 9: idle_s, 10: filled_by, 11: fill_reason, 12: note
            if i_slots.len() < 10 {
                return (
                    "heartbeat.cc: schema-mismatch (short instance trace)".to_string(),
                    "schema-mismatch".to_string(),
                );
            }
            if i_slots[5].as_bool().unwrap_or(false) {
                busy_count += 1;
            }
            if i_slots[6].as_bool().unwrap_or(false) {
                released_count += 1;
            }
            if let Some(w) = i_slots[8].as_i64() {
                max_waited_s = max_waited_s.max(w);
            }
            if let Some(idle) = i_slots[9].as_i64() {
                max_idle_s = max_idle_s.max(idle);
            }
        }

        let total = instances.len();
        return (
            format!(
                "heartbeat: busy {busy_count}/{total} · released {released_count} · max wait {max_waited_s}s · max idle {max_idle_s}s · launches {launches} · classifier {classifier}"
            ),
            "live".to_string(),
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
        return (
            format!("heartbeat.cc: 0 poll traces ({} envelopes)", envelopes.len()),
            "live".to_string(),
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
        return (
            "heartbeat.cc: schema-mismatch (initiative shape)".to_string(),
            "schema-mismatch".to_string(),
        );
    }
    (
        format!("heartbeat: {valid} initiatives tracked (no poll_trace yet)"),
        "live".to_string(),
    )
}

fn read_incidents_cc(path: &Path) -> (String, String) {
    let store = SingleFileMessagePackBackingStore::new(path);
    match store.with_read_only_shared_snapshot(|envelopes| Ok(summarize_incidents(&envelopes))) {
        Ok(summary) => (summary, "live".to_string()),
        Err(err) => (
            format!("incidents.cc unreadable ({err})"),
            "unreadable".to_string(),
        ),
    }
}

fn summarize_incidents(envelopes: &[CultCacheEnvelope]) -> String {
    let mut by_schema: BTreeMap<&str, usize> = BTreeMap::new();
    for env in envelopes {
        let key = env
            .schema_id
            .as_deref()
            .unwrap_or(env.r#type.as_str());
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

        // Build synthetic heartbeat.cc holding sentinel dollar numbers in skipped slots 1 & 2.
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
            "note",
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
            "note",
        );
        let poll_payload = rmp_serde::to_vec(&(
            1735416000_i64,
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

        let readout = read_cultcache_snapshots(&hb_path, &inc_path);
        assert_eq!(readout.heartbeat_status, "live");
        assert_eq!(readout.incidents_status, "live");
        assert!(readout.heartbeat_summary.contains("busy 1/2"));
        assert!(readout.heartbeat_summary.contains("released 1"));
        assert!(readout.heartbeat_summary.contains("max wait 120s"));
        assert!(readout.heartbeat_summary.contains("max idle 90s"));
        assert!(readout.heartbeat_summary.contains("launches 1"));
        assert!(readout.heartbeat_summary.contains("classifier ready"));
        assert!(!readout.heartbeat_summary.contains("98765"));
        assert!(!readout.heartbeat_summary.contains("123.45"));
        assert!(!readout.heartbeat_summary.contains("usd"));

        assert!(readout.incidents_summary.contains("1 envelopes"));
        assert!(!readout.incidents_summary.contains("private-incident-text-must-not-leak"));

        // Read-only guarantee: file bytes unchanged
        assert_eq!(std::fs::read(&hb_path).unwrap(), before_cc);

        // Missing file -> explicit unreadable without panic
        let missing_ro = read_cultcache_snapshots(&dir.join("missing.cc"), &dir.join("missing2.cc"));
        assert_eq!(missing_ro.heartbeat_status, "unreadable");
        assert_eq!(missing_ro.incidents_status, "unreadable");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
