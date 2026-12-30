//! Read-only reader for Eureka's atomic `/var/lib/gamecult/mind-telemetry/<instance>/status.json`.
//!
//! Scans `<dir>/<instance>/status.json` (slugs restricted to ASCII `[a-z0-9_-]`, file reads
//! capped at 64 KiB, unknown extra JSON fields ignored), enforces UTC-day rollover and 600s
//! staleness guards, and degrades gracefully per instance without panicking.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::Deserialize;

pub const DEFAULT_MIND_TELEMETRY_DIR: &str = "/var/lib/gamecult/mind-telemetry";
pub const MAX_STATUS_FILE_BYTES: u64 = 64 * 1024;
pub const STALE_AFTER_SECS: i64 = 600;

#[derive(Debug, Deserialize)]
struct RawMindTelemetry {
    instance: String,
    updated_at_unix_ms: i64,
    utc_day: String,
    daily_turns: u64,
    daily_turn_cap: u64,
    context_tokens: u64,
    flush_ceiling: u64,
    idle_streak: u32,
    spin_streak: u32,
    spin_paused: bool,
    last_turn_tools: u32,
    #[serde(default)]
    last_turn_output_tokens: u64,
    #[serde(default)]
    last_spin_sig: Option<String>,
    #[serde(default)]
    last_turn_kind: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MindTelemetryEntry {
    pub instance: String,
    pub updated_at_unix_ms: i64,
    pub utc_day: String,
    pub effective_daily_turns: u64,
    pub daily_turn_cap: u64,
    pub context_tokens: u64,
    pub flush_ceiling: u64,
    pub idle_streak: u32,
    pub spin_streak: u32,
    pub spin_paused: bool,
    pub last_turn_tools: u32,
    pub last_turn_output_tokens: u64,
    pub last_spin_sig: Option<String>,
    pub last_turn_kind: Option<String>,
    pub age_s: i64,
    pub is_stale: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MindTelemetryReadout {
    pub entries: BTreeMap<String, MindTelemetryEntry>,
    pub status: String,
    pub detail: String,
}

/// Validates an instance directory slug: non-empty, <= 64 bytes, ASCII `[a-z0-9_-]`.
pub fn is_valid_instance_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 64
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

pub fn utc_day_string(now_s: i64) -> Option<String> {
    DateTime::<Utc>::from_timestamp(now_s, 0).map(|dt| dt.format("%Y-%m-%d").to_string())
}

/// Reads `<dir>/<instance>/status.json` strictly read-only with bounded 64 KiB reads,
/// UTC-day rollover guard, and 10-minute (`600s`) staleness guard.
pub fn read_mind_telemetry_dir(dir: &Path, now_s: i64) -> MindTelemetryReadout {
    let read_dir = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(err) => {
            let detail = if err.kind() == ErrorKind::NotFound {
                format!("{} missing", dir.display())
            } else {
                format!("{}: {err}", dir.display())
            };
            return MindTelemetryReadout {
                entries: BTreeMap::new(),
                status: "missing".to_string(),
                detail,
            };
        }
    };

    let today_utc = utc_day_string(now_s);
    let mut entries = BTreeMap::new();
    let mut err_count = 0usize;
    let mut first_err: Option<String> = None;
    let mut note_err = |slug: &str, msg: String| {
        err_count += 1;
        if first_err.is_none() {
            first_err = Some(format!("{slug}: {msg}"));
        }
    };

    for dir_entry in read_dir {
        let dir_entry = match dir_entry {
            Ok(e) => e,
            Err(err) => {
                note_err("entry", format!("read_dir error: {err}"));
                continue;
            }
        };
        let Ok(file_type) = dir_entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let file_name = dir_entry.file_name();
        let Some(slug) = file_name.to_str() else {
            continue;
        };
        if !is_valid_instance_slug(slug) {
            continue;
        }

        let status_path = dir_entry.path().join("status.json");
        let file = match open_regular_status_file(&status_path) {
            Ok(f) => f,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => {
                note_err(slug, format!("open error: {err}"));
                continue;
            }
        };

        let mut buf = Vec::with_capacity(4096);
        if let Err(err) = file
            .take(MAX_STATUS_FILE_BYTES + 1)
            .read_to_end(&mut buf)
        {
            note_err(slug, format!("read error: {err}"));
            continue;
        }
        if (buf.len() as u64) > MAX_STATUS_FILE_BYTES {
            note_err(slug, "exceeds 64 KiB cap".to_string());
            continue;
        }

        let raw: RawMindTelemetry = match serde_json::from_slice(&buf) {
            Ok(parsed) => parsed,
            Err(err) => {
                note_err(slug, format!("invalid json: {err}"));
                continue;
            }
        };
        if raw.instance != slug {
            note_err(
                slug,
                format!("instance mismatch ({:?} != {:?})", raw.instance, slug),
            );
            continue;
        }

        let updated_s = raw.updated_at_unix_ms.div_euclid(1000);
        let age_s = now_s.saturating_sub(updated_s).max(0);
        let is_stale = age_s > STALE_AFTER_SECS;
        let effective_daily_turns = if today_utc.as_deref() == Some(raw.utc_day.as_str()) {
            raw.daily_turns
        } else {
            0
        };

        entries.insert(
            slug.to_string(),
            MindTelemetryEntry {
                instance: raw.instance,
                updated_at_unix_ms: raw.updated_at_unix_ms,
                utc_day: raw.utc_day,
                effective_daily_turns,
                daily_turn_cap: raw.daily_turn_cap,
                context_tokens: raw.context_tokens,
                flush_ceiling: raw.flush_ceiling,
                idle_streak: raw.idle_streak,
                spin_streak: raw.spin_streak,
                spin_paused: raw.spin_paused,
                last_turn_tools: raw.last_turn_tools,
                last_turn_output_tokens: raw.last_turn_output_tokens,
                last_spin_sig: raw.last_spin_sig,
                last_turn_kind: raw.last_turn_kind,
                age_s,
                is_stale,
            },
        );
    }

    let (status, detail) = if entries.is_empty() && err_count == 0 {
        ("missing".to_string(), "no status.json files".to_string())
    } else if err_count > 0 {
        let err_tail = first_err.unwrap_or_else(|| "parse error".to_string());
        (
            "degraded".to_string(),
            format!("{} ok, {} err ({err_tail})", entries.len(), err_count),
        )
    } else {
        let stale_count = entries.values().filter(|e| e.is_stale).count();
        if stale_count > 0 {
            (
                "degraded".to_string(),
                format!("{stale_count}/{} stale", entries.len()),
            )
        } else {
            let n = entries.len();
            let word = if n == 1 { "instance" } else { "instances" };
            ("live".to_string(), format!("{n} {word}"))
        }
    };

    MindTelemetryReadout {
        entries,
        status,
        detail,
    }
}

fn open_regular_status_file(path: &Path) -> io::Result<File> {
    #[cfg(not(unix))]
    if fs::symlink_metadata(path)?.file_type().is_symlink() {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "refusing symlink status.json",
        ));
    }

    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }

    let file = opts.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "status.json is not a regular file",
        ));
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempTelemetryDir {
        path: std::path::PathBuf,
    }

    impl TempTelemetryDir {
        fn new(tag: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "ygg-mind-tele-{tag}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn write_instance(&self, slug: &str, body: &str) {
            let inst_dir = self.path.join(slug);
            fs::create_dir_all(&inst_dir).unwrap();
            fs::write(inst_dir.join("status.json"), body.as_bytes()).unwrap();
        }
    }

    impl Drop for TempTelemetryDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn slug_validation_and_missing_dir_degrade_cleanly() {
        assert!(is_valid_instance_slug("eureka"));
        assert!(is_valid_instance_slug("nibu-1_a"));
        assert!(!is_valid_instance_slug(""));
        assert!(!is_valid_instance_slug("Nibu"));
        assert!(!is_valid_instance_slug(".."));
        assert!(!is_valid_instance_slug("a/b"));
        assert!(!is_valid_instance_slug("a.b"));

        let missing = std::env::temp_dir().join(format!(
            "ygg-mind-tele-missing-{}-{}",
            std::process::id(),
            987654321
        ));
        let readout = read_mind_telemetry_dir(&missing, 1_798_650_160);
        assert_eq!(readout.status, "missing");
        assert!(readout.entries.is_empty());
    }

    #[test]
    fn valid_status_json_ignores_unknown_fields_and_computes_age() {
        let dir = TempTelemetryDir::new("valid");
        let now_s = DateTime::parse_from_rfc3339("2026-12-30T17:02:40Z")
            .unwrap()
            .timestamp();
        let updated_ms = (now_s - 12) * 1000 + 627;

        dir.write_instance(
            "nibu",
            &serde_json::json!({
                "instance": "nibu",
                "updated_at_unix_ms": updated_ms,
                "utc_day": "2026-12-30",
                "daily_turns": 1042,
                "daily_turn_cap": 3000,
                "context_tokens": 140345,
                "flush_ceiling": 155000,
                "idle_streak": 4,
                "spin_streak": 0,
                "spin_paused": false,
                "last_turn_tools": 0,
                "last_turn_output_tokens": 34,
                "last_spin_sig": null,
                "last_turn_kind": "self_directed",
                "future_extra_field": {"nested": [1, 2, 3]}
            })
            .to_string(),
        );

        let readout = read_mind_telemetry_dir(&dir.path, now_s);
        assert_eq!(readout.status, "live");
        assert_eq!(readout.detail, "1 instance");
        let nibu = &readout.entries["nibu"];
        assert_eq!(nibu.effective_daily_turns, 1042);
        assert_eq!(nibu.daily_turn_cap, 3000);
        assert_eq!(nibu.context_tokens, 140_345);
        assert_eq!(nibu.idle_streak, 4);
        assert!(!nibu.spin_paused);
        assert_eq!(nibu.age_s, 12);
        assert!(!nibu.is_stale);
    }

    #[test]
    fn utc_day_rollover_resets_effective_daily_turns_and_keeps_spin_paused() {
        let dir = TempTelemetryDir::new("rollover");
        // 2026-12-31 00:02:00 UTC (2 minutes after midnight; file was written 5 min earlier on 2026-12-30)
        let now_s = DateTime::parse_from_rfc3339("2026-12-31T00:02:00Z")
            .unwrap()
            .timestamp();
        let updated_ms = (now_s - 300) * 1000;

        dir.write_instance(
            "weksa",
            &serde_json::json!({
                "instance": "weksa",
                "updated_at_unix_ms": updated_ms,
                "utc_day": "2026-12-30",
                "daily_turns": 2999,
                "daily_turn_cap": 3000,
                "context_tokens": 92000,
                "flush_ceiling": 155000,
                "idle_streak": 0,
                "spin_streak": 5,
                "spin_paused": true,
                "last_turn_tools": 1,
                "last_spin_sig": "loop:edit_file"
            })
            .to_string(),
        );

        let readout = read_mind_telemetry_dir(&dir.path, now_s);
        assert_eq!(readout.status, "live");
        let weksa = &readout.entries["weksa"];
        assert_eq!(weksa.effective_daily_turns, 0, "rollover must zero daily_turns");
        assert!(weksa.spin_paused, "spin_paused must remain as reported by file");
        assert!(!weksa.is_stale);
    }

    #[test]
    fn staleness_guard_and_corrupt_or_oversized_file_degradation() {
        let dir = TempTelemetryDir::new("stale-corrupt");
        let now_s = DateTime::parse_from_rfc3339("2026-12-30T18:00:00Z")
            .unwrap()
            .timestamp();

        // Fresh at exactly 600s, stale at 601s
        dir.write_instance(
            "eureka",
            &serde_json::json!({
                "instance": "eureka",
                "updated_at_unix_ms": (now_s - 600) * 1000,
                "utc_day": "2026-12-30",
                "daily_turns": 500,
                "daily_turn_cap": 3000,
                "context_tokens": 60000,
                "flush_ceiling": 155000,
                "idle_streak": 0,
                "spin_streak": 0,
                "spin_paused": false,
                "last_turn_tools": 3
            })
            .to_string(),
        );
        dir.write_instance(
            "nibu",
            &serde_json::json!({
                "instance": "nibu",
                "updated_at_unix_ms": (now_s - 601) * 1000,
                "utc_day": "2026-12-30",
                "daily_turns": 100,
                "daily_turn_cap": 3000,
                "context_tokens": 40000,
                "flush_ceiling": 155000,
                "idle_streak": 2,
                "spin_streak": 0,
                "spin_paused": false,
                "last_turn_tools": 0
            })
            .to_string(),
        );
        // Corrupt JSON
        dir.write_instance("weksa", "{broken-json");
        // > 64 KiB file
        let oversized = " ".repeat(MAX_STATUS_FILE_BYTES as usize + 32);
        dir.write_instance("aqua", &oversized);

        let readout = read_mind_telemetry_dir(&dir.path, now_s);
        assert_eq!(readout.status, "degraded");
        assert!(readout.detail.contains("2 ok, 2 err"), "got {}", readout.detail);
        assert!(!readout.entries["eureka"].is_stale);
        assert!(readout.entries["nibu"].is_stale);
        assert!(!readout.entries.contains_key("weksa"));
        assert!(!readout.entries.contains_key("aqua"));
    }

    #[cfg(unix)]
    #[test]
    fn symlink_status_json_is_rejected() {
        let dir = TempTelemetryDir::new("symlink");
        let now_s = DateTime::parse_from_rfc3339("2026-12-30T18:00:00Z")
            .unwrap()
            .timestamp();
        let target = dir.path.join("real.json");
        fs::write(
            &target,
            serde_json::json!({
                "instance": "nibu",
                "updated_at_unix_ms": (now_s - 5) * 1000,
                "utc_day": "2026-12-30",
                "daily_turns": 10,
                "daily_turn_cap": 3000,
                "context_tokens": 50000,
                "flush_ceiling": 155000,
                "idle_streak": 0,
                "spin_streak": 0,
                "spin_paused": false,
                "last_turn_tools": 1
            })
            .to_string(),
        )
        .unwrap();

        let inst_dir = dir.path.join("nibu");
        fs::create_dir_all(&inst_dir).unwrap();
        std::os::unix::fs::symlink(&target, inst_dir.join("status.json")).unwrap();

        let readout = read_mind_telemetry_dir(&dir.path, now_s);
        assert_eq!(readout.status, "degraded");
        assert!(readout.entries.is_empty());
        assert!(readout.detail.contains("1 err"), "got {}", readout.detail);
    }
}
