//! Live `mind-face@*` and `mind-mod@*` journald telemetry collector and window-aware projection.
//!
//! Queries `journalctl -q -u <exact_unit>` incrementally per unit with `--after-cursor`
//! (never slow wildcard `-u mind-face@*.service`), parses ONLY structured `mind-face:`
//! operational lines, maintains a rolling 24h ring per unit, and projects `5m` / `1h` / `24h`
//! telemetry cleanly. Non-Linux hosts return `unsupported-os` with empty telemetry.

use std::collections::{BTreeMap, HashSet, VecDeque};

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::Value;

use crate::model::{StatusRow, TimeWindow};

const MAX_EVENTS_PER_UNIT: usize = 8_000;
const ROLLING_WINDOW_SECS: i64 = 86_400;
const MAX_ERROR_REASON_CHARS: usize = 24;
#[cfg(target_os = "linux")]
const JOURNALCTL_TIMEOUT_MS: u64 = 2_000;
#[cfg(target_os = "linux")]
const JOURNALCTL_MAX_STDOUT_BYTES: u64 = 4 * 1024 * 1024;
#[cfg(target_os = "linux")]
const JOURNALCTL_SEED_LIMIT: &str = "4000";
#[cfg(target_os = "linux")]
const JOURNALCTL_TAIL_LIMIT: &str = "300";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FaceEventKind {
    TurnOk {
        context_tokens: u64,
        input_tokens: u64,
        cache_read_tokens: u64,
        output_tokens: u64,
        tools: u32,
    },
    IdleBackoff {
        idle_streak: u32,
        next_cooldown_s: u32,
    },
    DailyCap {
        cap: u32,
    },
    TurnFailed {
        reason: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FaceEvent {
    pub ts_s: i64,
    pub ts_us: i64,
    pub seq: u64,
    pub cursor: Option<String>,
    pub kind: FaceEventKind,
}

impl FaceEvent {
    pub fn synthetic(ts_s: i64, seq: u64, kind: FaceEventKind) -> Self {
        Self {
            ts_s,
            ts_us: ts_s.saturating_mul(1_000_000),
            seq,
            cursor: None,
            kind,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalLine {
    pub unit: String,
    pub ts_s: i64,
    pub ts_us: i64,
    pub cursor: String,
    pub event: Option<FaceEventKind>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FacePollResult {
    pub supported: bool,
    pub polled: usize,
    pub ok: usize,
    pub err: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FaceActivityData {
    pub units: BTreeMap<String, Vec<FaceEvent>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FaceMindState {
    pub slug: String,
    pub unit_name: String,
    pub is_mod: bool,
    pub unit_active: bool,
    pub unit_failed: bool,
    pub turns_in_window: usize,
    pub tools_in_window: u64,
    pub active_turns_in_window: usize,
    pub last_turn_at_s: Option<i64>,
    pub last_context_tokens: Option<u64>,
    pub last_tools: Option<u32>,
    pub idle_streak: Option<u32>,
    pub next_cooldown_s: Option<u32>,
    pub daily_cap_hit: Option<u32>,
    /// Most recent `TurnFailed` as `(ts_us, reason)` in Unix microseconds.
    pub last_error: Option<(i64, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentFaceTurn {
    pub slug: String,
    pub ts_s: i64,
    pub is_mod: bool,
    pub tools: Option<u32>,
    pub failed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FaceSnapshot {
    pub minds: BTreeMap<String, FaceMindState>,
    pub ordered_slugs: Vec<String>,
    pub recent_turns: Vec<RecentFaceTurn>,
    pub active_faces_count: usize,
    pub total_turns_in_window: usize,
    pub total_tools_in_window: u64,
}

impl FaceSnapshot {
    pub fn has_live_faces(&self) -> bool {
        !self.minds.is_empty()
    }
}

#[derive(Default)]
struct UnitJournalState {
    cursor: Option<String>,
    seeded: bool,
    events: VecDeque<FaceEvent>,
}

#[derive(Default)]
pub struct FaceActivityTracker {
    units: BTreeMap<String, UnitJournalState>,
    next_seq: u64,
}

impl FaceActivityTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn poll(&mut self, unit_ids: &[String], now_s: i64) -> FacePollResult {
        #[cfg(target_os = "linux")]
        {
            self.poll_linux(unit_ids, now_s)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = unit_ids;
            self.prune_all(now_s);
            FacePollResult {
                supported: false,
                polled: 0,
                ok: 0,
                err: Some("unsupported-os".to_string()),
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn poll_linux(&mut self, unit_ids: &[String], now_s: i64) -> FacePollResult {
        use crate::collect::systemd::run_bounded_with_cap;

        let mut polled = 0usize;
        let mut ok = 0usize;
        let mut first_err: Option<String> = None;

        for unit in unit_ids {
            if !is_valid_face_unit(unit) {
                continue;
            }
            polled += 1;
            let cursor_copy = self
                .units
                .get(unit)
                .filter(|s| s.seeded)
                .and_then(|s| s.cursor.clone());

            let res = if let Some(ref cursor) = cursor_copy {
                run_bounded_with_cap(
                    "journalctl",
                    &[
                        "-q",
                        "-u",
                        unit.as_str(),
                        "--after-cursor",
                        cursor.as_str(),
                        "-n",
                        JOURNALCTL_TAIL_LIMIT,
                        "--no-pager",
                        "-o",
                        "json",
                        "--output-fields=_SYSTEMD_UNIT,__REALTIME_TIMESTAMP,__CURSOR,MESSAGE",
                    ],
                    JOURNALCTL_TIMEOUT_MS,
                    JOURNALCTL_MAX_STDOUT_BYTES,
                )
            } else {
                run_bounded_with_cap(
                    "journalctl",
                    &[
                        "-q",
                        "-u",
                        unit.as_str(),
                        "--since",
                        "-24h",
                        "-n",
                        JOURNALCTL_SEED_LIMIT,
                        "--no-pager",
                        "-o",
                        "json",
                        "--output-fields=_SYSTEMD_UNIT,__REALTIME_TIMESTAMP,__CURSOR,MESSAGE",
                    ],
                    JOURNALCTL_TIMEOUT_MS,
                    JOURNALCTL_MAX_STDOUT_BYTES,
                )
            };

            if let Err(err) = self.apply_unit_poll_result(unit, cursor_copy.is_some(), res, now_s) {
                if first_err.is_none() {
                    first_err = Some(format!("{unit}: {err}"));
                }
            } else {
                ok += 1;
            }
        }

        self.prune_stale_units(unit_ids, now_s);

        FacePollResult {
            supported: true,
            polled,
            ok,
            err: first_err,
        }
    }

    pub fn apply_unit_poll_result(
        &mut self,
        unit: &str,
        used_cursor: bool,
        res: Result<String, String>,
        now_s: i64,
    ) -> Result<(), String> {
        let state = self.units.entry(unit.to_string()).or_default();
        match res {
            Ok(stdout) => {
                state.seeded = true;
                ingest_unit_stdout(state, &mut self.next_seq, &stdout, now_s, !used_cursor);
                Ok(())
            }
            Err(err) => {
                // Keep cursor, seeded, and 24h events intact on transient timeouts/spawn errors;
                // only clear cursor on a non-zero journalctl exit while seeking with a cursor.
                if used_cursor && is_cursor_seek_error(&err) {
                    state.cursor = None;
                    state.seeded = false;
                }
                Err(err)
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn prune_all(&mut self, now_s: i64) {
        let cutoff = now_s.saturating_sub(ROLLING_WINDOW_SECS);
        for state in self.units.values_mut() {
            state.events.retain(|e| e.ts_s >= cutoff);
        }
    }

    #[cfg(target_os = "linux")]
    fn prune_stale_units(&mut self, active_unit_ids: &[String], now_s: i64) {
        let cutoff = now_s.saturating_sub(ROLLING_WINDOW_SECS);
        let active_set: HashSet<&str> = active_unit_ids.iter().map(String::as_str).collect();
        self.units.retain(|unit, state| {
            state.events.retain(|e| e.ts_s >= cutoff);
            active_set.contains(unit.as_str()) || !state.events.is_empty()
        });
    }

    pub fn ingest_lines_for_unit(&mut self, unit: &str, stdout: &str, now_s: i64) -> bool {
        if !is_valid_face_unit(unit) {
            return false;
        }
        let state = self.units.entry(unit.to_string()).or_default();
        let is_reseed = !state.seeded;
        state.seeded = true;
        ingest_unit_stdout(state, &mut self.next_seq, stdout, now_s, is_reseed);
        true
    }

    pub fn cursor_for(&self, unit: &str) -> Option<&str> {
        self.units.get(unit).and_then(|s| s.cursor.as_deref())
    }

    pub fn is_seeded(&self, unit: &str) -> bool {
        self.units.get(unit).is_some_and(|s| s.seeded)
    }

    pub fn data(&self) -> FaceActivityData {
        let mut units = BTreeMap::new();
        for (unit, state) in &self.units {
            if !state.events.is_empty() {
                units.insert(unit.clone(), state.events.iter().cloned().collect());
            }
        }
        FaceActivityData { units }
    }
}

fn is_cursor_seek_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("seek to cursor")
        || lower.contains("invalid cursor")
        || lower.contains("invalid argument")
        || lower.contains("failed to seek")
}

fn ingest_unit_stdout(
    state: &mut UnitJournalState,
    next_seq: &mut u64,
    stdout: &str,
    now_s: i64,
    dedup_by_event: bool,
) {
    let cutoff = now_s.saturating_sub(ROLLING_WINDOW_SECS);
    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let Some(parsed) = parse_journal_json_line(line) else {
            continue;
        };
        state.cursor = Some(parsed.cursor.clone());
        if let Some(kind) = parsed.event {
            if parsed.ts_s < cutoff {
                continue;
            }
            if state.events.iter().any(|e| {
                e.cursor.as_deref() == Some(parsed.cursor.as_str())
                    || (dedup_by_event && e.ts_us == parsed.ts_us && e.kind == kind)
            }) {
                continue;
            }
            while state.events.len() >= MAX_EVENTS_PER_UNIT {
                state.events.pop_front();
            }
            *next_seq = next_seq.wrapping_add(1);
            state.events.push_back(FaceEvent {
                ts_s: parsed.ts_s,
                ts_us: parsed.ts_us,
                seq: *next_seq,
                cursor: Some(parsed.cursor),
                kind,
            });
        }
    }
    state.events.retain(|e| e.ts_s >= cutoff);
}

/// Validates exact Face/Mod systemd unit names (`mind-face@<slug>.service` or `mind-mod@<slug>.service`),
/// restricting characters to safe ASCII `[a-zA-Z0-9@_.-]`.
pub fn is_valid_face_unit(unit: &str) -> bool {
    if unit.is_empty()
        || !unit
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'@' | b'_' | b'.' | b'-'))
    {
        return false;
    }
    let Some(rest) = unit
        .strip_prefix("mind-face@")
        .or_else(|| unit.strip_prefix("mind-mod@"))
    else {
        return false;
    };
    let Some(slug) = rest.strip_suffix(".service") else {
        return false;
    };
    !slug.is_empty()
        && slug.len() <= 64
        && !slug.starts_with('.')
        && !slug.starts_with('-')
        && !slug.contains('@')
}

pub fn extract_face_slug(unit: &str) -> Option<(&str, bool)> {
    let trimmed = unit.strip_suffix(".service").unwrap_or(unit);
    if let Some(slug) = trimmed.strip_prefix("mind-face@") {
        if !slug.is_empty() {
            return Some((slug, false));
        }
    } else if let Some(slug) = trimmed.strip_prefix("mind-mod@") {
        if !slug.is_empty() {
            return Some((slug, true));
        }
    }
    None
}

/// Parses one `journalctl -o json` line extracting `_SYSTEMD_UNIT`, `__REALTIME_TIMESTAMP`
/// (microseconds -> seconds `i64`), `__CURSOR`, and `MESSAGE`.
/// Returns `Some(JournalLine)` even when `MESSAGE` is not a recognized `mind-face:` line so
/// callers can advance the journal cursor safely.
pub fn parse_journal_json_line(line: &str) -> Option<JournalLine> {
    let val: Value = serde_json::from_str(line.trim()).ok()?;
    let obj = val.as_object()?;

    let cursor = obj
        .get("__CURSOR")?
        .as_str()?
        .trim();
    if cursor.is_empty() || cursor.chars().any(char::is_control) {
        return None;
    }

    let ts_us = match obj.get("__REALTIME_TIMESTAMP")? {
        Value::String(s) => s.trim().parse::<i64>().ok()?,
        Value::Number(n) => n.as_i64()?,
        _ => return None,
    };
    let ts_s = ts_us.div_euclid(1_000_000);

    let unit = obj
        .get("_SYSTEMD_UNIT")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();

    let message = obj
        .get("MESSAGE")
        .and_then(Value::as_str)
        .unwrap_or("");

    let event = parse_face_message(message);

    Some(JournalLine {
        unit,
        ts_s,
        ts_us,
        cursor: cursor.to_string(),
        event,
    })
}

/// Strictly parses structured `mind-face:` operational log lines.
pub fn parse_face_message(raw_msg: &str) -> Option<FaceEventKind> {
    let msg = raw_msg.trim();
    let rest = msg.strip_prefix("mind-face: ")?;

    if let Some(tail) = rest.strip_prefix("turn ok ") {
        let mut context_tokens = None;
        let mut input_tokens = 0u64;
        let mut cache_read_tokens = 0u64;
        let mut output_tokens = 0u64;
        let mut tools = None;

        for tok in tail.split_whitespace() {
            let Some((k, v)) = tok.split_once('=') else {
                continue;
            };
            match k {
                "context" => context_tokens = v.parse::<u64>().ok(),
                "input" => input_tokens = v.parse::<u64>().unwrap_or(0),
                "cache_read" => cache_read_tokens = v.parse::<u64>().unwrap_or(0),
                "output" => output_tokens = v.parse::<u64>().unwrap_or(0),
                "tools" => tools = v.parse::<u32>().ok(),
                _ => {}
            }
        }
        return Some(FaceEventKind::TurnOk {
            context_tokens: context_tokens?,
            input_tokens,
            cache_read_tokens,
            output_tokens,
            tools: tools?,
        });
    }

    if let Some(tail) = rest.strip_prefix("continuous idle turn ") {
        let mut idle_streak = None;
        let mut next_cooldown_s = None;
        for tok in tail.split_whitespace() {
            let Some((k, v)) = tok.split_once('=') else {
                continue;
            };
            match k {
                "idle_streak" => idle_streak = v.parse::<u32>().ok(),
                "next_cooldown" => {
                    next_cooldown_s = v.strip_suffix('s').unwrap_or(v).parse::<u32>().ok();
                }
                _ => {}
            }
        }
        return Some(FaceEventKind::IdleBackoff {
            idle_streak: idle_streak?,
            next_cooldown_s: next_cooldown_s?,
        });
    }

    if let Some(tail) = rest.strip_prefix("daily turn cap (") {
        let close = tail.find(')')?;
        let cap = tail[..close].trim().parse::<u32>().ok()?;
        let after = &tail[close + 1..];
        if !after.contains("reached") {
            return None;
        }
        return Some(FaceEventKind::DailyCap { cap });
    }

    if let Some(tail) = rest.strip_prefix("turn failed (") {
        let raw_reason = tail.strip_suffix(')')?;
        let reason = sanitize_error_reason(raw_reason);
        return Some(FaceEventKind::TurnFailed { reason });
    }

    None
}

fn sanitize_error_reason(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len().min(MAX_ERROR_REASON_CHARS));
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_control() {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space {
                cleaned.push(' ');
                prev_space = true;
            }
        } else {
            cleaned.push(ch);
            prev_space = false;
        }
    }
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return "turn failed".to_string();
    }
    let compacted = if let Some(rest) = trimmed.strip_prefix("agy exited (Some(") {
        if let Some(end) = rest.find("))") {
            let code = rest[..end].trim();
            let suffix = rest[end + 2..].trim();
            if suffix.is_empty() || suffix == "before result" {
                format!("agy exited ({code})")
            } else {
                format!("agy exited ({code}) {suffix}")
            }
        } else {
            trimmed.to_string()
        }
    } else {
        trimmed.to_string()
    };
    if compacted.chars().count() <= MAX_ERROR_REASON_CHARS {
        compacted
    } else {
        let prefix: String = compacted.chars().take(MAX_ERROR_REASON_CHARS - 3).collect();
        format!("{prefix}...")
    }
}

fn utc_date(ts_s: i64) -> Option<NaiveDate> {
    DateTime::<Utc>::from_timestamp(ts_s, 0).map(|dt| dt.date_naive())
}

impl FaceActivityData {
    pub fn project_window(
        &self,
        window: TimeWindow,
        now_s: i64,
        mind_units: &[StatusRow],
        failed_units: &[StatusRow],
    ) -> FaceSnapshot {
        let window_start_s = now_s.saturating_sub(window.seconds());
        let now_date = utc_date(now_s);

        let mut unit_meta: BTreeMap<String, (String, bool, bool, bool)> = BTreeMap::new();
        let mut ordered_slugs: Vec<String> = Vec::new();
        let mut seen_slugs: HashSet<String> = HashSet::new();

        let mut register_unit = |raw_name: &str, active: bool, failed: bool, has_events: bool| {
            let Some((slug, is_mod)) = extract_face_slug(raw_name) else {
                return;
            };
            let canonical_unit = if is_mod {
                format!("mind-mod@{slug}")
            } else {
                format!("mind-face@{slug}")
            };
            if seen_slugs.insert(slug.to_string()) {
                ordered_slugs.push(slug.to_string());
            }
            let entry = unit_meta
                .entry(slug.to_string())
                .or_insert_with(|| (canonical_unit, is_mod, false, false));
            entry.2 |= active;
            entry.3 |= failed;
            let _ = has_events;
        };

        for u in mind_units {
            if extract_face_slug(&u.name).is_none() {
                continue;
            }
            let active = u.status == "active";
            let failed = u.status == "failed";
            if active || failed {
                register_unit(&u.name, active, failed, false);
            }
        }
        for u in failed_units {
            if u.status == "failed" && extract_face_slug(&u.name).is_some() {
                register_unit(&u.name, false, true, false);
            }
        }
        for (unit, events) in &self.units {
            if !events.is_empty() {
                register_unit(unit, false, false, true);
            }
        }

        let mut events_by_slug: BTreeMap<String, Vec<(usize, &FaceEvent)>> = BTreeMap::new();
        let mut seq = 0usize;
        for (unit, events) in &self.units {
            let Some((slug, _)) = extract_face_slug(unit) else {
                continue;
            };
            let list = events_by_slug.entry(slug.to_string()).or_default();
            for ev in events {
                list.push((seq, ev));
                seq += 1;
            }
        }

        let mut minds = BTreeMap::new();
        let mut all_recent_turns: Vec<(i64, u64, usize, RecentFaceTurn)> = Vec::new();
        let mut active_faces_count = 0usize;
        let mut total_turns_in_window = 0usize;
        let mut total_tools_in_window = 0u64;

        for slug in &ordered_slugs {
            let (unit_name, is_mod, unit_active, unit_failed) = unit_meta
                .get(slug)
                .cloned()
                .unwrap_or_else(|| (format!("mind-face@{slug}"), false, false, false));

            let mut evs = events_by_slug.remove(slug).unwrap_or_default();
            evs.sort_by(|a, b| {
                a.1.ts_us
                    .cmp(&b.1.ts_us)
                    .then_with(|| a.1.seq.cmp(&b.1.seq))
                    .then_with(|| a.0.cmp(&b.0))
            });

            let mut turns_in_window = 0usize;
            let mut tools_in_window = 0u64;
            let mut active_turns_in_window = 0usize;
            let mut last_turn_at_s: Option<i64> = None;
            let mut last_context_tokens: Option<u64> = None;
            let mut last_tools: Option<u32> = None;
            let mut idle_streak: Option<u32> = None;
            let mut next_cooldown_s: Option<u32> = None;
            let mut daily_cap: Option<(i64, u32)> = None;
            let mut last_ok_at_s: Option<i64> = None;
            let mut last_error: Option<(i64, String)> = None;

            for &(idx, ev) in &evs {
                match &ev.kind {
                    FaceEventKind::TurnOk {
                        context_tokens,
                        tools,
                        ..
                    } => {
                        last_turn_at_s = Some(ev.ts_s);
                        last_context_tokens = Some(*context_tokens);
                        last_tools = Some(*tools);
                        last_ok_at_s = Some(ev.ts_s);
                        last_error = None;

                        if *tools > 0 {
                            idle_streak = None;
                            next_cooldown_s = None;
                        }
                        if ev.ts_s >= window_start_s {
                            turns_in_window += 1;
                            tools_in_window = tools_in_window.saturating_add(u64::from(*tools));
                            if *tools > 0 {
                                active_turns_in_window += 1;
                            }
                        }
                        all_recent_turns.push((
                            ev.ts_us,
                            ev.seq,
                            idx,
                            RecentFaceTurn {
                                slug: slug.clone(),
                                ts_s: ev.ts_s,
                                is_mod,
                                tools: Some(*tools),
                                failed: false,
                            },
                        ));
                    }
                    FaceEventKind::IdleBackoff {
                        idle_streak: streak,
                        next_cooldown_s: cd,
                    } => {
                        idle_streak = Some(*streak);
                        next_cooldown_s = Some(*cd);
                        if last_turn_at_s.is_none_or(|prev| ev.ts_s > prev) {
                            last_turn_at_s = Some(ev.ts_s);
                        }
                    }
                    FaceEventKind::DailyCap { cap } => {
                        daily_cap = Some((ev.ts_s, *cap));
                    }
                    FaceEventKind::TurnFailed { reason } => {
                        last_error = Some((ev.ts_us, reason.clone()));
                        all_recent_turns.push((
                            ev.ts_us,
                            ev.seq,
                            idx,
                            RecentFaceTurn {
                                slug: slug.clone(),
                                ts_s: ev.ts_s,
                                is_mod,
                                tools: None,
                                failed: true,
                            },
                        ));
                    }
                }
            }

            // Daily cap persists for the UTC day it fired and clears on any later UTC day.
            let daily_cap_hit = match (daily_cap, now_date) {
                (Some((cap_ts, cap)), Some(cur_day)) => {
                    let cap_day = utc_date(cap_ts);
                    let turn_on_later_day = last_ok_at_s
                        .and_then(utc_date)
                        .is_some_and(|ok_day| cap_day.is_some_and(|cd| ok_day > cd));
                    if cap_day == Some(cur_day) && !turn_on_later_day {
                        Some(cap)
                    } else {
                        None
                    }
                }
                _ => None,
            };

            if unit_active && !unit_failed {
                active_faces_count += 1;
            }
            total_turns_in_window += turns_in_window;
            total_tools_in_window = total_tools_in_window.saturating_add(tools_in_window);

            minds.insert(
                slug.clone(),
                FaceMindState {
                    slug: slug.clone(),
                    unit_name,
                    is_mod,
                    unit_active,
                    unit_failed,
                    turns_in_window,
                    tools_in_window,
                    active_turns_in_window,
                    last_turn_at_s,
                    last_context_tokens,
                    last_tools,
                    idle_streak,
                    next_cooldown_s,
                    daily_cap_hit,
                    last_error,
                },
            );
        }

        all_recent_turns.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| b.2.cmp(&a.2))
                .then_with(|| a.3.slug.cmp(&b.3.slug))
        });
        let recent_turns = all_recent_turns
            .into_iter()
            .take(3)
            .map(|(_, _, _, t)| t)
            .collect();

        FaceSnapshot {
            minds,
            ordered_slugs,
            recent_turns,
            active_faces_count,
            total_turns_in_window,
            total_tools_in_window,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_json_line(unit: &str, ts_s: i64, cursor: &str, msg: &str) -> String {
        serde_json::json!({
            "_SYSTEMD_UNIT": unit,
            "__REALTIME_TIMESTAMP": format!("{}123456", ts_s),
            "__CURSOR": cursor,
            "MESSAGE": msg,
        })
        .to_string()
    }

    fn active_unit(name: &str) -> StatusRow {
        StatusRow {
            key: name.to_string(),
            name: name.to_string(),
            status: "active".to_string(),
            detail: "running".to_string(),
        }
    }

    #[test]
    fn unit_name_validation_rejects_wildcards_and_shell_chars() {
        assert!(is_valid_face_unit("mind-face@eureka.service"));
        assert!(is_valid_face_unit("mind-face@nibu.service"));
        assert!(is_valid_face_unit("mind-mod@void.service"));
        assert!(is_valid_face_unit("mind-face@sub_unit-1.service"));

        assert!(!is_valid_face_unit("mind-face@*.service"));
        assert!(!is_valid_face_unit("mind-face@eureka"));
        assert!(!is_valid_face_unit("mind-self@eureka.service"));
        assert!(!is_valid_face_unit("mind-face@.service"));
        assert!(!is_valid_face_unit("mind-face@-bad.service"));
        assert!(!is_valid_face_unit("mind-face@..service"));
        assert!(!is_valid_face_unit("mind-face@eureka;rm.service"));
        assert!(!is_valid_face_unit("mind-face@eureka/foo.service"));
        assert!(!is_valid_face_unit("mind-face@a@b.service"));
    }

    #[test]
    fn parses_all_four_structured_line_types_and_ignores_unrelated() {
        let now_s = 1_798_600_000_i64;
        let line_ok = mk_json_line(
            "mind-face@nibu.service",
            now_s,
            "c1",
            "mind-face: turn ok context=57189 input=2669 cache_read=53857 output=663 tools=15",
        );
        let parsed_ok = parse_journal_json_line(&line_ok).unwrap();
        assert_eq!(parsed_ok.unit, "mind-face@nibu.service");
        assert_eq!(parsed_ok.ts_s, now_s);
        assert_eq!(parsed_ok.cursor, "c1");
        assert_eq!(
            parsed_ok.event,
            Some(FaceEventKind::TurnOk {
                context_tokens: 57_189,
                input_tokens: 2_669,
                cache_read_tokens: 53_857,
                output_tokens: 663,
                tools: 15,
            })
        );

        let line_idle = mk_json_line(
            "mind-face@eureka.service",
            now_s,
            "c2",
            "mind-face: continuous idle turn (tools=0) idle_streak=5 next_cooldown=300s",
        );
        let parsed_idle = parse_journal_json_line(&line_idle).unwrap();
        assert_eq!(
            parsed_idle.event,
            Some(FaceEventKind::IdleBackoff {
                idle_streak: 5,
                next_cooldown_s: 300,
            })
        );

        let line_cap = mk_json_line(
            "mind-face@weksa.service",
            now_s,
            "c3",
            "mind-face: daily turn cap (1000) reached; pausing continuous turns until next UTC day",
        );
        let parsed_cap = parse_journal_json_line(&line_cap).unwrap();
        assert_eq!(
            parsed_cap.event,
            Some(FaceEventKind::DailyCap { cap: 1_000 })
        );

        let line_fail1 = mk_json_line(
            "mind-face@nibu.service",
            now_s,
            "c4",
            "mind-face: turn failed (turn idle timed out)",
        );
        assert_eq!(
            parse_journal_json_line(&line_fail1).unwrap().event,
            Some(FaceEventKind::TurnFailed {
                reason: "turn idle timed out".to_string()
            })
        );

        // Nested parentheses & control-char sanitization + 24-char bound
        let line_fail2 = mk_json_line(
            "mind-face@nibu.service",
            now_s,
            "c5",
            "mind-face: turn failed (agy exited (Some(2)) before result)",
        );
        assert_eq!(
            parse_journal_json_line(&line_fail2).unwrap().event,
            Some(FaceEventKind::TurnFailed {
                reason: "agy exited (2)".to_string()
            })
        );

        let line_fail_oom = mk_json_line(
            "mind-face@nibu.service",
            now_s,
            "c5b",
            "mind-face: turn failed (agy exited (Some(1)) OOM)",
        );
        assert_eq!(
            parse_journal_json_line(&line_fail_oom).unwrap().event,
            Some(FaceEventKind::TurnFailed {
                reason: "agy exited (1) OOM".to_string()
            })
        );

        let line_fail_long = mk_json_line(
            "mind-face@nibu.service",
            now_s,
            "c6",
            "mind-face: turn failed (this\x07 is a very long secret error message exceeding thirty six characters)",
        );
        match parse_journal_json_line(&line_fail_long).unwrap().event {
            Some(FaceEventKind::TurnFailed { reason }) => {
                assert!(reason.chars().count() <= MAX_ERROR_REASON_CHARS);
                assert!(!reason.contains('\x07'));
                assert!(reason.ends_with("..."));
            }
            other => panic!("expected TurnFailed, got {other:?}"),
        }

        // Unrelated message still returns cursor so tracker advances past noisy logs.
        let line_noise = mk_json_line(
            "mind-face@nibu.service",
            now_s,
            "c7",
            "secret chat transcript that must never be stored or leaked",
        );
        let parsed_noise = parse_journal_json_line(&line_noise).unwrap();
        assert_eq!(parsed_noise.cursor, "c7");
        assert_eq!(parsed_noise.event, None);

        // Malformed JSON ignored safely.
        assert!(parse_journal_json_line("{not-json").is_none());
        assert!(parse_journal_json_line("{\"MESSAGE\":\"hi\"}").is_none());
    }

    #[test]
    fn tracker_advances_cursor_on_ignored_lines_and_projects_windows() {
        let now_s = 1_798_600_000_i64;
        let mut tracker = FaceActivityTracker::new();

        let nibu_lines = [
            // 2h ago (only in 24h)
            mk_json_line(
                "mind-face@nibu.service",
                now_s - 7_200,
                "n1",
                "mind-face: turn ok context=12000 input=500 cache_read=10000 output=200 tools=3",
            ),
            // 20m ago (in 1h and 24h, not 5m)
            mk_json_line(
                "mind-face@nibu.service",
                now_s - 1_200,
                "n2",
                "mind-face: turn ok context=24000 input=800 cache_read=20000 output=400 tools=6",
            ),
            // 1m ago (in 5m, 1h, 24h)
            mk_json_line(
                "mind-face@nibu.service",
                now_s - 60,
                "n3",
                "mind-face: turn ok context=57189 input=2669 cache_read=53857 output=663 tools=15",
            ),
            // Unrelated log line advances cursor to n4 without adding an event
            mk_json_line(
                "mind-face@nibu.service",
                now_s - 10,
                "n4",
                "DEBUG internal prompt dump",
            ),
        ]
        .join("\n");

        assert!(tracker.ingest_lines_for_unit("mind-face@nibu.service", &nibu_lines, now_s));
        assert_eq!(tracker.cursor_for("mind-face@nibu.service"), Some("n4"));

        let units = vec![active_unit("mind-face@nibu")];
        let data = tracker.data();

        let snap_5m = data.project_window(TimeWindow::M5, now_s, &units, &[]);
        let snap_1h = data.project_window(TimeWindow::H1, now_s, &units, &[]);
        let snap_24h = data.project_window(TimeWindow::H24, now_s, &units, &[]);

        assert_eq!(snap_5m.total_turns_in_window, 1);
        assert_eq!(snap_5m.total_tools_in_window, 15);
        assert_eq!(snap_1h.total_turns_in_window, 2);
        assert_eq!(snap_1h.total_tools_in_window, 21);
        assert_eq!(snap_24h.total_turns_in_window, 3);
        assert_eq!(snap_24h.total_tools_in_window, 24);

        let nibu = &snap_24h.minds["nibu"];
        assert_eq!(nibu.active_turns_in_window, 3);
        assert_eq!(nibu.last_context_tokens, Some(57_189));
        assert_eq!(nibu.last_tools, Some(15));
    }

    #[test]
    fn idle_streak_clears_on_tool_turn_and_error_clears_on_newer_ok() {
        let now_s = 1_798_600_000_i64;
        let mut tracker = FaceActivityTracker::new();
        let units = vec![active_unit("mind-face@eureka")];

        // Idle streak followed by TurnFailed -> ERR
        let phase1 = [
            mk_json_line(
                "mind-face@eureka.service",
                now_s - 300,
                "e1",
                "mind-face: turn ok context=40000 input=500 cache_read=35000 output=100 tools=0",
            ),
            mk_json_line(
                "mind-face@eureka.service",
                now_s - 300,
                "e2",
                "mind-face: continuous idle turn (tools=0) idle_streak=5 next_cooldown=300s",
            ),
            mk_json_line(
                "mind-face@eureka.service",
                now_s - 120,
                "e3",
                "mind-face: turn failed (turn idle timed out)",
            ),
        ]
        .join("\n");
        tracker.ingest_lines_for_unit("mind-face@eureka.service", &phase1, now_s);
        let snap1 = tracker.data().project_window(TimeWindow::M5, now_s, &units, &[]);
        let e1 = &snap1.minds["eureka"];
        assert_eq!(e1.idle_streak, Some(5));
        assert_eq!(e1.next_cooldown_s, Some(300));
        assert_eq!(
            e1.last_error,
            Some(((now_s - 120) * 1_000_000 + 123_456, "turn idle timed out".to_string()))
        );

        // Subsequent TurnOk with tools=4 clears BOTH last_error and idle_streak!
        let phase2 = mk_json_line(
            "mind-face@eureka.service",
            now_s - 30,
            "e4",
            "mind-face: turn ok context=42000 input=1200 cache_read=38000 output=300 tools=4",
        );
        tracker.ingest_lines_for_unit("mind-face@eureka.service", &phase2, now_s);
        let snap2 = tracker.data().project_window(TimeWindow::M5, now_s, &units, &[]);
        let e2 = &snap2.minds["eureka"];
        assert_eq!(e2.last_error, None);
        assert_eq!(e2.idle_streak, None);
        assert_eq!(e2.next_cooldown_s, None);
        assert_eq!(e2.last_tools, Some(4));
    }

    #[test]
    fn daily_cap_persists_same_utc_day_and_clears_next_utc_day() {
        // 2026-12-30 23:50:00 UTC
        let day1_ts = DateTime::parse_from_rfc3339("2026-12-30T23:50:00Z")
            .unwrap()
            .timestamp();
        // 2026-12-31 00:05:00 UTC (15 minutes later, next UTC day)
        let day2_ts = DateTime::parse_from_rfc3339("2026-12-31T00:05:00Z")
            .unwrap()
            .timestamp();

        let mut tracker = FaceActivityTracker::new();
        let units = vec![active_unit("mind-face@weksa")];
        let lines = [
            mk_json_line(
                "mind-face@weksa.service",
                day1_ts - 60,
                "w1",
                "mind-face: daily turn cap (1000) reached; pausing continuous turns until next UTC day",
            ),
            // Addressed turn on same UTC day does NOT clear daily_cap_hit
            mk_json_line(
                "mind-face@weksa.service",
                day1_ts - 10,
                "w2",
                "mind-face: turn ok context=31000 input=400 cache_read=29000 output=150 tools=2",
            ),
        ]
        .join("\n");
        tracker.ingest_lines_for_unit("mind-face@weksa.service", &lines, day1_ts);

        let snap_same_day = tracker.data().project_window(TimeWindow::H1, day1_ts, &units, &[]);
        assert_eq!(snap_same_day.minds["weksa"].daily_cap_hit, Some(1_000));

        // Next UTC day clears daily_cap_hit cleanly
        let snap_next_day = tracker.data().project_window(TimeWindow::H1, day2_ts, &units, &[]);
        assert_eq!(snap_next_day.minds["weksa"].daily_cap_hit, None);
    }

    #[test]
    fn recent_turns_sorted_newest_first_across_units() {
        let now_s = 1_798_600_000_i64;
        let mut tracker = FaceActivityTracker::new();
        tracker.ingest_lines_for_unit(
            "mind-face@eureka.service",
            &mk_json_line(
                "mind-face@eureka.service",
                now_s - 180,
                "e1",
                "mind-face: turn ok context=30000 input=200 cache_read=28000 output=50 tools=0",
            ),
            now_s,
        );
        tracker.ingest_lines_for_unit(
            "mind-face@nibu.service",
            &mk_json_line(
                "mind-face@nibu.service",
                now_s - 22,
                "n1",
                "mind-face: turn ok context=57189 input=2669 cache_read=53857 output=663 tools=15",
            ),
            now_s,
        );
        tracker.ingest_lines_for_unit(
            "mind-mod@void.service",
            &mk_json_line(
                "mind-mod@void.service",
                now_s - 3_600,
                "v1",
                "mind-face: turn ok context=18000 input=300 cache_read=16000 output=80 tools=0",
            ),
            now_s,
        );
        tracker.ingest_lines_for_unit(
            "mind-face@weksa.service",
            &mk_json_line(
                "mind-face@weksa.service",
                now_s - 90,
                "w1",
                "mind-face: turn failed (turn idle timed out)",
            ),
            now_s,
        );

        let units = vec![
            active_unit("mind-face@eureka"),
            active_unit("mind-face@nibu"),
            active_unit("mind-face@weksa"),
            active_unit("mind-mod@void"),
        ];
        let snap = tracker.data().project_window(TimeWindow::H24, now_s, &units, &[]);
        assert_eq!(snap.recent_turns.len(), 3);
        assert_eq!(snap.recent_turns[0].slug, "nibu");
        assert_eq!(snap.recent_turns[0].tools, Some(15));
        assert_eq!(snap.recent_turns[1].slug, "weksa");
        assert!(snap.recent_turns[1].failed);
        assert_eq!(snap.recent_turns[2].slug, "eureka");
        assert_eq!(snap.recent_turns[2].tools, Some(0));
    }

    #[test]
    fn transient_error_preserves_cursor_and_history_while_cursor_error_reseeds_without_dropping_or_duplicating() {
        let now_s = 1_798_600_000_i64;
        let mut tracker = FaceActivityTracker::new();
        let unit = "mind-face@nibu.service";
        let units = vec![active_unit("mind-face@nibu")];

        let seed_line = mk_json_line(
            unit,
            now_s - 600,
            "c1",
            "mind-face: turn ok context=40000 input=500 cache_read=35000 output=100 tools=4",
        );
        tracker
            .apply_unit_poll_result(unit, false, Ok(seed_line.clone()), now_s)
            .unwrap();
        assert_eq!(tracker.cursor_for(unit), Some("c1"));
        assert!(tracker.is_seeded(unit));

        // 1) Transient timeout / spawn failure / permission-denied exit must NOT wipe cursor, seeded, or 24h events!
        for transient in [
            "journalctl timed out",
            "journalctl spawn failed: EAGAIN",
            "journalctl exited exit status: 1: Permission denied",
        ] {
            let _ = tracker.apply_unit_poll_result(unit, true, Err(transient.to_string()), now_s);
            assert_eq!(tracker.cursor_for(unit), Some("c1"));
            assert!(tracker.is_seeded(unit));
            let snap = tracker.data().project_window(TimeWindow::H1, now_s, &units, &[]);
            assert_eq!(snap.minds["nibu"].turns_in_window, 1);
        }

        // 2) Cursor seek failure clears cursor & seeded so next poll re-seeds, while keeping existing 24h events intact.
        let _ = tracker.apply_unit_poll_result(
            unit,
            true,
            Err("journalctl exited exit status: 1 (Failed to seek to cursor: Invalid argument)"
                .to_string()),
            now_s,
        );
        assert_eq!(tracker.cursor_for(unit), None);
        assert!(!tracker.is_seeded(unit));
        let snap_mid = tracker.data().project_window(TimeWindow::H1, now_s, &units, &[]);
        assert_eq!(snap_mid.minds["nibu"].turns_in_window, 1);

        // 3) Re-seed replays the old entry (even with a rotated cursor) plus a newer entry:
        //    old event is deduplicated and new event is appended cleanly.
        let reseed_stdout = [
            mk_json_line(
                unit,
                now_s - 600,
                "c1-rotated",
                "mind-face: turn ok context=40000 input=500 cache_read=35000 output=100 tools=4",
            ),
            mk_json_line(
                unit,
                now_s - 30,
                "c2",
                "mind-face: turn ok context=45000 input=600 cache_read=40000 output=150 tools=7",
            ),
        ]
        .join("\n");
        tracker
            .apply_unit_poll_result(unit, false, Ok(reseed_stdout), now_s)
            .unwrap();
        assert_eq!(tracker.cursor_for(unit), Some("c2"));
        assert!(tracker.is_seeded(unit));
        let snap_after = tracker.data().project_window(TimeWindow::H1, now_s, &units, &[]);
        assert_eq!(snap_after.minds["nibu"].turns_in_window, 2);
        assert_eq!(snap_after.minds["nibu"].tools_in_window, 11);
    }

    #[test]
    fn same_second_turn_ok_then_turn_failed_preserves_error() {
        let now_s = 1_798_600_000_i64;
        let mut tracker = FaceActivityTracker::new();
        let unit = "mind-face@eureka.service";
        let units = vec![active_unit("mind-face@eureka")];

        let line_ok = serde_json::json!({
            "_SYSTEMD_UNIT": unit,
            "__REALTIME_TIMESTAMP": format!("{}100000", now_s - 10),
            "__CURSOR": "s1",
            "MESSAGE": "mind-face: turn ok context=40000 input=500 cache_read=35000 output=100 tools=2",
        })
        .to_string();
        let line_err = serde_json::json!({
            "_SYSTEMD_UNIT": unit,
            "__REALTIME_TIMESTAMP": format!("{}100000", now_s - 10),
            "__CURSOR": "s2",
            "MESSAGE": "mind-face: turn failed (turn idle timed out)",
        })
        .to_string();

        tracker.ingest_lines_for_unit(unit, &[line_ok, line_err].join("\n"), now_s);
        let snap = tracker.data().project_window(TimeWindow::M5, now_s, &units, &[]);
        assert_eq!(
            snap.minds["eureka"].last_error,
            Some(((now_s - 10) * 1_000_000 + 100_000, "turn idle timed out".to_string()))
        );
    }
}
