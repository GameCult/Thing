//! Read-only Antigravity `conversation_summaries.db` and passive task-log collector.
//!
//! Privacy invariant: queries ONLY metadata columns (`conversation_id`, `title`, `status`,
//! `not_fully_idle`, `killed`, `agent_name`, `parent_conversation_id`, `nesting_depth`,
//! `step_count`, `last_modified_time`, `workspace_uris`) and NEVER touches `preview`,
//! `raw_summary`, `conversations_fts`, or `daemon/hub_*.json`.

use std::fs;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use chrono::{DateTime, NaiveDateTime};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};

use crate::model::{AgentBadge, AgyCollection, CollectedAgent, CollectorStatus};

const TASK_LOG_WINDOW_S: i64 = 120;
const MAX_TASK_ENTRIES_PER_CONV: usize = 64;
const MAX_TASK_DIR_SCAN: usize = 4096;

const AGY_QUERY: &str = "\
SELECT conversation_id, title, status, not_fully_idle, killed, agent_name, \
       parent_conversation_id, nesting_depth, step_count, last_modified_time, workspace_uris \
FROM conversation_summaries \
WHERE COALESCE(killed, 0) = 0 OR lower(trim(CAST(killed AS TEXT))) = 'false' \
ORDER BY last_modified_time DESC \
LIMIT 40";

pub fn collect_agy(db_path: &Path, brain_dir: &Path, now_s: i64) -> AgyCollection {
    match fs::symlink_metadata(db_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return AgyCollection {
                    status: CollectorStatus::Degraded,
                    note: "db path is not a regular file".to_string(),
                    ..AgyCollection::default()
                };
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return AgyCollection {
                status: CollectorStatus::Missing,
                note: "db missing".to_string(),
                ..AgyCollection::default()
            };
        }
        Err(err) => {
            return AgyCollection {
                status: CollectorStatus::Degraded,
                note: format!("stat failed: {err}"),
                ..AgyCollection::default()
            };
        }
    }

    let uri = sqlite_ro_uri(db_path);
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;

    let conn = match Connection::open_with_flags(&uri, flags) {
        Ok(c) => c,
        Err(err) => {
            return AgyCollection {
                status: CollectorStatus::Degraded,
                note: format!("open failed: {err}"),
                ..AgyCollection::default()
            };
        }
    };

    if let Err(err) = conn.busy_timeout(Duration::from_millis(1000)) {
        return AgyCollection {
            status: CollectorStatus::Degraded,
            note: format!("busy_timeout failed: {err}"),
            ..AgyCollection::default()
        };
    }

    let mut stmt = match conn.prepare(AGY_QUERY) {
        Ok(s) => s,
        Err(err) => {
            return AgyCollection {
                status: CollectorStatus::Degraded,
                note: format!("prepare failed: {err}"),
                ..AgyCollection::default()
            };
        }
    };

    let mut rows = match stmt.query([]) {
        Ok(r) => r,
        Err(err) => {
            return AgyCollection {
                status: CollectorStatus::Degraded,
                note: format!("query failed: {err}"),
                ..AgyCollection::default()
            };
        }
    };

    let mut agents = Vec::new();
    let mut running_count = 0usize;
    let mut active_count = 0usize;
    let mut subagent_count = 0usize;
    let mut tasks_count = 0u32;

    loop {
        let row = match rows.next() {
            Ok(Some(r)) => r,
            Ok(None) => break,
            Err(err) => {
                return AgyCollection {
                    status: CollectorStatus::Degraded,
                    running_count,
                    active_count,
                    subagent_count,
                    tasks_count,
                    agents,
                    note: format!("row read failed: {err}"),
                };
            }
        };

        let conversation_id: String = row.get(0).unwrap_or_default();
        if conversation_id.trim().is_empty() {
            continue;
        }
        let raw_title: String = row.get(1).unwrap_or_default();
        let status: String = row.get(2).unwrap_or_default();
        let not_fully_idle = row
            .get_ref(3)
            .map(parse_sqlite_bool)
            .unwrap_or(false);
        let killed = row
            .get_ref(4)
            .map(parse_sqlite_bool)
            .unwrap_or(false);
        if killed {
            continue;
        }
        let agent_name: String = row.get(5).unwrap_or_default();
        let parent_id: String = row.get(6).unwrap_or_default();
        let nesting_depth: i64 = row.get(7).unwrap_or(0);
        let step_count: i64 = row.get(8).unwrap_or(0);
        let last_modified_s = row
            .get_ref(9)
            .map(parse_sqlite_timestamp_s)
            .unwrap_or(0);
        let workspace_uris: String = row.get(10).unwrap_or_default();

        let title = resolve_title(&raw_title, &workspace_uris, &conversation_id);
        let norm_status = normalize_status(&status);
        let is_running = norm_status == "RUNNING";
        let is_waiting = norm_status.contains("WAIT");
        let is_active = is_running || not_fully_idle;
        let is_subagent = nesting_depth > 0 || !parent_id.trim().is_empty();

        let badge = if is_running {
            AgentBadge::Run
        } else if not_fully_idle || is_waiting {
            AgentBadge::Wait
        } else if is_subagent {
            AgentBadge::Sub
        } else {
            AgentBadge::Idle
        };

        let active_tasks = if is_active {
            count_recent_task_logs(brain_dir, &conversation_id, now_s)
        } else {
            0
        };

        if is_running {
            running_count += 1;
        }
        if is_active {
            active_count += 1;
        }
        if is_subagent {
            subagent_count += 1;
        }
        tasks_count = tasks_count.saturating_add(active_tasks);

        agents.push(CollectedAgent {
            conversation_id,
            title,
            badge,
            is_running,
            is_active,
            is_subagent,
            agent_name,
            step_count,
            last_modified_s,
            active_tasks,
        });
    }

    // Sort strictly by parsed unix timestamp descending so mixed RFC3339/epoch rows align cleanly.
    agents.sort_by(|a, b| b.last_modified_s.cmp(&a.last_modified_s));

    AgyCollection {
        status: CollectorStatus::Live,
        running_count,
        active_count,
        subagent_count,
        tasks_count,
        agents,
        note: String::new(),
    }
}

pub fn sqlite_ro_uri(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut escaped = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '%' => escaped.push_str("%25"),
            '?' => escaped.push_str("%3F"),
            '#' => escaped.push_str("%23"),
            _ => escaped.push(ch),
        }
    }
    if escaped.starts_with('/') {
        format!("file://{escaped}?mode=ro")
    } else if escaped.as_bytes().get(1) == Some(&b':') {
        format!("file:///{escaped}?mode=ro")
    } else {
        format!("file:{escaped}?mode=ro")
    }
}

fn normalize_status(raw: &str) -> String {
    let upper = raw.trim().to_ascii_uppercase();
    upper
        .strip_prefix("CASCADE_RUN_STATUS_")
        .unwrap_or(&upper)
        .trim()
        .to_string()
}

fn parse_sqlite_bool(val: ValueRef<'_>) -> bool {
    match val {
        ValueRef::Integer(i) => i != 0,
        ValueRef::Real(f) => f != 0.0,
        ValueRef::Text(bytes) => {
            let s = String::from_utf8_lossy(bytes);
            let t = s.trim();
            t == "1" || t.eq_ignore_ascii_case("true")
        }
        _ => false,
    }
}

pub fn parse_sqlite_timestamp_s(val: ValueRef<'_>) -> i64 {
    match val {
        ValueRef::Integer(i) => normalize_epoch_s(i),
        ValueRef::Real(f) if f.is_finite() => normalize_epoch_s(f as i64),
        ValueRef::Text(bytes) => {
            let s = String::from_utf8_lossy(bytes);
            parse_timestamp_str(s.trim())
        }
        _ => 0,
    }
}

fn normalize_epoch_s(raw: i64) -> i64 {
    if raw.abs() >= 10_000_000_000 {
        raw / 1000
    } else {
        raw
    }
}

fn parse_timestamp_str(s: &str) -> i64 {
    if s.is_empty() {
        return 0;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return dt.timestamp();
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(s, fmt) {
            return ndt.and_utc().timestamp();
        }
    }
    if let Ok(num) = s.parse::<i64>() {
        return normalize_epoch_s(num);
    }
    0
}

fn resolve_title(raw_title: &str, workspace_uris: &str, conversation_id: &str) -> String {
    if !raw_title.trim().is_empty() {
        // Verbatim title when non-empty.
        return raw_title.to_string();
    }
    if let Some(ws) = extract_workspace_basename(workspace_uris) {
        return ws;
    }
    let prefix: String = conversation_id.chars().take(8).collect();
    if prefix.is_empty() {
        "untitled".to_string()
    } else {
        prefix
    }
}

fn extract_workspace_basename(workspace_uris: &str) -> Option<String> {
    let trimmed = workspace_uris.trim();
    if trimmed.is_empty() {
        return None;
    }
    let first_uri = if trimmed.starts_with('[') {
        serde_json::from_str::<Vec<String>>(trimmed)
            .ok()?
            .into_iter()
            .find(|s| !s.trim().is_empty())?
    } else {
        trimmed
            .split(',')
            .map(str::trim)
            .find(|s| !s.is_empty())?
            .to_string()
    };

    let without_scheme = first_uri
        .strip_prefix("file:///")
        .or_else(|| first_uri.strip_prefix("file://"))
        .unwrap_or(&first_uri);
    let cleaned = without_scheme
        .trim_end_matches(['/', '\\'])
        .replace("%20", " ")
        .replace("%3A", ":")
        .replace("%3a", ":");
    let base = cleaned
        .rsplit(['/', '\\'])
        .find(|seg| !seg.trim().is_empty())?
        .trim();
    (!base.is_empty()).then(|| base.to_string())
}

fn is_safe_component(id: &str) -> bool {
    !id.is_empty()
        && !id.contains(['/', '\\', '\0'])
        && id != "."
        && id != ".."
        && !id.contains("..")
}

fn count_recent_task_logs(brain_dir: &Path, conversation_id: &str, now_s: i64) -> u32 {
    if !is_safe_component(conversation_id) {
        return 0;
    }
    let tasks_dir = brain_dir
        .join(conversation_id)
        .join(".system_generated")
        .join("tasks");

    let Ok(entries) = fs::read_dir(&tasks_dir) else {
        return 0;
    };

    let mut count = 0u32;
    let mut matched_logs = 0usize;
    for entry in entries.take(MAX_TASK_DIR_SCAN).flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() || !ft.is_file() {
            continue;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !name_str.starts_with("task-") || !name_str.ends_with(".log") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let Ok(dur) = modified.duration_since(UNIX_EPOCH) else {
            continue;
        };
        let mtime_s = dur.as_secs() as i64;
        if now_s.saturating_sub(mtime_s) <= TASK_LOG_WINDOW_S {
            count = count.saturating_add(1);
            matched_logs += 1;
            if matched_logs >= MAX_TASK_ENTRIES_PER_CONV {
                break;
            }
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "starfire_dash_agy_{label}_{}_{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_db_returns_graceful_missing_status() {
        let dir = temp_dir("missing");
        let db = dir.join("does_not_exist.db");
        let brain = dir.join("brain");
        let out = collect_agy(&db, &brain, 1_798_650_000);
        assert_eq!(out.status, CollectorStatus::Missing);
        assert!(out.agents.is_empty());
        assert_eq!(out.running_count, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_real_schema_with_mixed_timestamps_excludes_killed_and_counts_tasks() {
        let dir = temp_dir("real_schema");
        let db_path = dir.join("conversation_summaries.db");
        let brain_dir = dir.join("brain");

        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                title TEXT NOT NULL DEFAULT '',
                preview TEXT NOT NULL DEFAULT '',
                step_count INTEGER NOT NULL DEFAULT 0,
                last_modified_time datetime NOT NULL,
                workspace_uris TEXT NOT NULL DEFAULT '',
                status TEXT NOT NULL DEFAULT '',
                source TEXT NOT NULL DEFAULT '',
                project_id TEXT NOT NULL DEFAULT '',
                agent_name TEXT NOT NULL DEFAULT '',
                parent_conversation_id TEXT NOT NULL DEFAULT '',
                nesting_depth INTEGER NOT NULL DEFAULT 0,
                battle_id TEXT NOT NULL DEFAULT '',
                winning_conversation_id TEXT NOT NULL DEFAULT '',
                not_fully_idle numeric NOT NULL DEFAULT 'false',
                killed numeric NOT NULL DEFAULT 'false',
                raw_summary BLOB
            );",
        )
        .unwrap();

        // Row 1: RUNNING RFC3339, verbatim title with secret-free assertion on preview
        conn.execute(
            "INSERT INTO conversation_summaries (
                conversation_id, title, preview, step_count, last_modified_time,
                workspace_uris, status, agent_name, parent_conversation_id, nesting_depth,
                not_fully_idle, killed, raw_summary
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            rusqlite::params![
                "conv-running-1",
                "  Verbatim Title: Build Starfire  ",
                "TOP_SECRET_PREVIEW_DO_NOT_READ",
                42,
                "2026-12-30T18:00:00Z",
                "[\"file:///f%3A/Projects/Thing\"]",
                "RUNNING",
                "Claude",
                "",
                0,
                1,
                0,
                b"TOP_SECRET_RAW_SUMMARY".to_vec(),
            ],
        )
        .unwrap();

        // Row 2: Waiting subagent with epoch ms and empty title -> falls back to workspace basename
        let now_s = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let epoch_ms = (now_s - 30) * 1000;
        conn.execute(
            "INSERT INTO conversation_summaries (
                conversation_id, title, preview, step_count, last_modified_time,
                workspace_uris, status, agent_name, parent_conversation_id, nesting_depth,
                not_fully_idle, killed
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            rusqlite::params![
                "conv-sub-2",
                "",
                "SECRET",
                12,
                epoch_ms,
                "[\"file:///f%3A/Projects/Aetheria\"]",
                "IDLE",
                "Hands",
                "conv-running-1",
                1,
                1,
                0,
            ],
        )
        .unwrap();

        // Row 3: Killed conversation must be excluded
        conn.execute(
            "INSERT INTO conversation_summaries (
                conversation_id, title, status, last_modified_time, killed
            ) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![
                "conv-killed-3",
                "Should Be Excluded",
                "RUNNING",
                now_s,
                1,
            ],
        )
        .unwrap();

        // Row 4: Idle conversation with empty title & no workspace -> first 8 chars of conversation_id
        conn.execute(
            "INSERT INTO conversation_summaries (
                conversation_id, title, status, last_modified_time, not_fully_idle, killed
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                "abcdef1234567890",
                "",
                "IDLE",
                now_s - 600,
                0,
                0,
            ],
        )
        .unwrap();
        drop(conn);

        // Create recent task log for conv-running-1
        let tasks_dir = brain_dir
            .join("conv-running-1")
            .join(".system_generated")
            .join("tasks");
        fs::create_dir_all(&tasks_dir).unwrap();
        fs::write(tasks_dir.join("task-1.log"), b"building").unwrap();
        fs::write(tasks_dir.join("not-a-task.txt"), b"ignored").unwrap();

        let out = collect_agy(&db_path, &brain_dir, now_s);
        assert_eq!(out.status, CollectorStatus::Live);
        assert_eq!(out.agents.len(), 3);
        assert_eq!(out.running_count, 1);
        assert_eq!(out.active_count, 2);
        assert_eq!(out.subagent_count, 1);
        assert_eq!(out.tasks_count, 1);

        let r1 = out
            .agents
            .iter()
            .find(|a| a.conversation_id == "conv-running-1")
            .unwrap();
        assert_eq!(r1.title, "  Verbatim Title: Build Starfire  ");
        assert_eq!(r1.badge, AgentBadge::Run);
        assert_eq!(r1.active_tasks, 1);

        let r2 = out
            .agents
            .iter()
            .find(|a| a.conversation_id == "conv-sub-2")
            .unwrap();
        assert_eq!(r2.title, "Aetheria");
        assert_eq!(r2.badge, AgentBadge::Wait);
        assert!(r2.is_subagent);

        let r4 = out
            .agents
            .iter()
            .find(|a| a.conversation_id == "abcdef1234567890")
            .unwrap();
        assert_eq!(r4.title, "abcdef12");
        assert_eq!(r4.badge, AgentBadge::Idle);

        // Ensure killed row never appears and preview/raw_summary are never selected in SQL
        assert!(!AGY_QUERY.contains("preview"));
        assert!(!AGY_QUERY.contains("raw_summary"));
        assert!(!AGY_QUERY.contains("conversations_fts"));
        assert!(!out.agents.iter().any(|a| a.conversation_id == "conv-killed-3"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cascade_status_prefix_killed_null_or_false_and_noise_task_files() {
        let dir = temp_dir("cascade_killed_and_tasks");
        let db_path = dir.join("conversation_summaries.db");
        let brain_dir = dir.join("brain");

        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                title TEXT NOT NULL DEFAULT '',
                step_count INTEGER NOT NULL DEFAULT 0,
                last_modified_time datetime NOT NULL,
                workspace_uris TEXT NOT NULL DEFAULT '',
                status TEXT NOT NULL DEFAULT '',
                agent_name TEXT NOT NULL DEFAULT '',
                parent_conversation_id TEXT NOT NULL DEFAULT '',
                nesting_depth INTEGER NOT NULL DEFAULT 0,
                not_fully_idle numeric NOT NULL DEFAULT 'false',
                killed numeric DEFAULT 'false'
            );",
        )
        .unwrap();

        let now_s = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;

        // 1. CASCADE_RUN_STATUS_RUNNING with DEFAULT 'false' (string 'false')
        conn.execute(
            "INSERT INTO conversation_summaries (
                conversation_id, title, status, last_modified_time, not_fully_idle
            ) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![
                "conv-cascade-run",
                "Cascade Running Task",
                "CASCADE_RUN_STATUS_RUNNING",
                now_s,
                1,
            ],
        )
        .unwrap();

        // 2. CASCADE_RUN_STATUS_IDLE with killed = NULL
        conn.execute(
            "INSERT INTO conversation_summaries (
                conversation_id, title, status, last_modified_time, not_fully_idle, killed
            ) VALUES (?1, ?2, ?3, ?4, ?5, NULL)",
            rusqlite::params![
                "conv-null-killed",
                "Null Killed Idle",
                "CASCADE_RUN_STATUS_IDLE",
                now_s - 20,
                0,
            ],
        )
        .unwrap();

        // 3. killed = 'true' excluded
        conn.execute(
            "INSERT INTO conversation_summaries (
                conversation_id, title, status, last_modified_time, killed
            ) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![
                "conv-str-killed",
                "String Killed",
                "CASCADE_RUN_STATUS_RUNNING",
                now_s,
                "true",
            ],
        )
        .unwrap();
        drop(conn);

        // Create 80 non-task noise files + 1 real task-*.log file
        let tasks_dir = brain_dir
            .join("conv-cascade-run")
            .join(".system_generated")
            .join("tasks");
        fs::create_dir_all(&tasks_dir).unwrap();
        for i in 0..80 {
            fs::write(tasks_dir.join(format!("000-noise-{i:03}.tmp")), b"noise").unwrap();
        }
        fs::write(tasks_dir.join("task-real.log"), b"running").unwrap();

        let out = collect_agy(&db_path, &brain_dir, now_s);
        assert_eq!(out.status, CollectorStatus::Live);
        assert_eq!(out.agents.len(), 2);
        assert_eq!(out.running_count, 1);
        assert_eq!(out.tasks_count, 1);

        let running = out
            .agents
            .iter()
            .find(|a| a.conversation_id == "conv-cascade-run")
            .unwrap();
        assert_eq!(running.badge, AgentBadge::Run);
        assert!(running.is_running);
        assert_eq!(running.active_tasks, 1);

        let idle = out
            .agents
            .iter()
            .find(|a| a.conversation_id == "conv-null-killed")
            .unwrap();
        assert_eq!(idle.badge, AgentBadge::Idle);
        assert!(!idle.is_running);

        assert!(!out.agents.iter().any(|a| a.conversation_id == "conv-str-killed"));

        let _ = fs::remove_dir_all(&dir);
    }
}
