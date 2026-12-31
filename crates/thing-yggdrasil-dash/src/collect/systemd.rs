//! Linux host metrics (`/proc/{loadavg,meminfo,uptime}`, `/etc/hostname`, `df -P -k /`)
//! and batched `systemctl show` + `systemctl list-units --failed` probes with explicit
//! `unsupported-os` fallback on non-Linux hosts.

use crate::model::StatusRow;

pub const MIND_AND_FACE_UNITS: [&str; 15] = [
    "mind-face@eureka",
    "mind-face@nibu",
    "mind-face@weksa",
    "mind-mod@void",
    "mind-heartbeat",
    "persona-matrix-mouth",
    "persona-pose-classifier",
    "huginn@eureka",
    "huginn@libby",
    "huginn@heimdall",
    "huginn@kiko",
    "huginn@aqua",
    "huginn@weksa",
    "huginn@nibu",
    "huginn@void",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedUnit {
    pub id: String,
    pub load: String,
    pub active: String,
    pub sub: String,
}

pub const FORGE_RUNNER_UNIT: &str = "forgejo-eureka-runner";
pub const MAX_FAILED_UNITS_SHOW: usize = 24;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailedUnitDetail {
    pub unit: String,
    pub active_state: String,
    pub sub_state: String,
    pub reason: String,
    pub changed_at: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HostAndUnitsSnapshot {
    pub hostname: String,
    pub headline: String,
    pub status: String,
    pub load1: f64,
    pub load_kpi: String,
    pub ram_kpi: String,
    pub ram_bar: String,
    pub ram_pct: f64,
    pub disk_kpi: String,
    pub disk_bar: String,
    pub disk_pct: f64,
    pub uptime_kpi: String,
    pub failed_units: Vec<StatusRow>,
    pub failed_unit_details: Vec<FailedUnitDetail>,
    pub mind_units: Vec<StatusRow>,
    pub face_unit_ids: Vec<String>,
    pub forge_runner: StatusRow,
    pub active_mind_count: usize,
    pub systemctl_ok: bool,
    pub detail_err: Option<String>,
}

pub fn format_gauge_bar(pct: f64) -> String {
    let clamped = pct.clamp(0.0, 100.0);
    format!("{clamped:.0}%")
}

pub fn collect_host_and_units() -> HostAndUnitsSnapshot {
    #[cfg(target_os = "linux")]
    {
        collect_linux()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let hostname = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "non-linux-host".to_string());
        let mind_units = MIND_AND_FACE_UNITS
            .iter()
            .map(|u| StatusRow {
                key: (*u).to_string(),
                name: (*u).to_string(),
                status: "unsupported-os".to_string(),
                detail: "systemd/proc available on Linux only".to_string(),
            })
            .collect();
        HostAndUnitsSnapshot {
            hostname,
            headline: "unsupported-os (non-Linux host; run with --demo for synthetic telemetry)"
                .to_string(),
            status: "unsupported-os".to_string(),
            load1: 0.0,
            load_kpi: "-".to_string(),
            ram_kpi: "-".to_string(),
            ram_bar: format_gauge_bar(0.0),
            ram_pct: 0.0,
            disk_kpi: "-".to_string(),
            disk_bar: format_gauge_bar(0.0),
            disk_pct: 0.0,
            uptime_kpi: "-".to_string(),
            failed_units: Vec::new(),
            failed_unit_details: Vec::new(),
            mind_units,
            face_unit_ids: Vec::new(),
            forge_runner: StatusRow {
                key: FORGE_RUNNER_UNIT.to_string(),
                name: FORGE_RUNNER_UNIT.to_string(),
                status: "unsupported-os".to_string(),
                detail: "systemd available on Linux only".to_string(),
            },
            active_mind_count: 0,
            systemctl_ok: false,
            detail_err: Some("unsupported-os".to_string()),
        }
    }
}

#[cfg(target_os = "linux")]
const MAX_SUBPROCESS_STDOUT_BYTES: u64 = 256 * 1024;
#[cfg(target_os = "linux")]
const MAX_SUBPROCESS_STDERR_BYTES: usize = 4 * 1024;

#[cfg(target_os = "linux")]
fn run_bounded(program: &str, args: &[&str], timeout_ms: u64) -> Result<String, String> {
    run_bounded_with_cap(program, args, timeout_ms, MAX_SUBPROCESS_STDOUT_BYTES)
}

#[cfg(target_os = "linux")]
fn drain_pipe_capped(pipe: impl std::io::Read, cap: usize) -> Vec<u8> {
    let mut reader = pipe;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
            Ok(n) => {
                if buf.len() < cap {
                    let take = (cap - buf.len()).min(n);
                    buf.extend_from_slice(&chunk[..take]);
                }
                // Keep draining past `cap` so the child never hits SIGPIPE.
            }
        }
    }
    buf
}

#[cfg(target_os = "linux")]
pub(crate) fn run_bounded_with_cap(
    program: &str,
    args: &[&str],
    timeout_ms: u64,
    max_stdout_bytes: u64,
) -> Result<String, String> {
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("{program} spawn failed: {e}"))?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_cap = usize::try_from(max_stdout_bytes).unwrap_or(usize::MAX);
    let (tx_out, rx_out) = mpsc::sync_channel::<Vec<u8>>(1);
    let (tx_err, rx_err) = mpsc::sync_channel::<Vec<u8>>(1);

    let out_handle = std::thread::Builder::new()
        .name("ygg-run-bounded-out".to_string())
        .spawn(move || {
            let buf = stdout_pipe
                .map(|p| drain_pipe_capped(p, stdout_cap))
                .unwrap_or_default();
            let _ = tx_out.send(buf);
        })
        .map_err(|e| {
            let _ = child.kill();
            let _ = child.wait();
            format!("{program} stdout reader spawn failed: {e}")
        })?;

    let err_handle = match std::thread::Builder::new()
        .name("ygg-run-bounded-err".to_string())
        .spawn(move || {
            let buf = stderr_pipe
                .map(|p| drain_pipe_capped(p, MAX_SUBPROCESS_STDERR_BYTES))
                .unwrap_or_default();
            let _ = tx_err.send(buf);
        })
    {
        Ok(h) => h,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            if rx_out.recv_timeout(Duration::from_millis(100)).is_ok() {
                let _ = out_handle.join();
            }
            return Err(format!("{program} stderr reader spawn failed: {e}"));
        }
    };

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let bytes = match rx_out.recv_timeout(Duration::from_millis(250)) {
                    Ok(b) => {
                        let _ = out_handle.join();
                        b
                    }
                    Err(_) => Vec::new(),
                };
                let err_bytes = match rx_err.recv_timeout(Duration::from_millis(250)) {
                    Ok(b) => {
                        let _ = err_handle.join();
                        b
                    }
                    Err(_) => Vec::new(),
                };
                if status.success() {
                    return Ok(String::from_utf8_lossy(&bytes).into_owned());
                }
                let err_text = String::from_utf8_lossy(&err_bytes).trim().to_string();
                if err_text.is_empty() {
                    return Err(format!("{program} exited {status}"));
                }
                return Err(format!("{program} exited {status}: {err_text}"));
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    if rx_out.recv_timeout(Duration::from_millis(100)).is_ok() {
                        let _ = out_handle.join();
                    }
                    if rx_err.recv_timeout(Duration::from_millis(100)).is_ok() {
                        let _ = err_handle.join();
                    }
                    return Err(format!("{program} timed out"));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                if rx_out.recv_timeout(Duration::from_millis(100)).is_ok() {
                    let _ = out_handle.join();
                }
                if rx_err.recv_timeout(Duration::from_millis(100)).is_ok() {
                    let _ = err_handle.join();
                }
                return Err(format!("{program} wait error: {e}"));
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn collect_linux() -> HostAndUnitsSnapshot {
    use std::collections::HashSet;

    let hostname = std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "linux-host".to_string());

    let (load1, load_str) = std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| {
            let parts: Vec<&str> = s.split_whitespace().take(3).collect();
            if parts.len() == 3 {
                let l1 = parts[0]
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .unwrap_or(0.0);
                Some((l1, format!("{} / {} / {}", parts[0], parts[1], parts[2])))
            } else {
                None
            }
        })
        .unwrap_or_else(|| (0.0, "-".to_string()));

    let (ram_kpi, ram_bar, ram_pct) = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|s| parse_meminfo_parts(&s))
        .map(|(used, total, pct)| {
            (
                format!("{used:.1}/{total:.0}G"),
                format_gauge_bar(pct),
                pct.clamp(0.0, 100.0),
            )
        })
        .unwrap_or_else(|| ("-".to_string(), format_gauge_bar(0.0), 0.0));

    let (disk_kpi, disk_bar, disk_pct) = run_bounded("df", &["-P", "-k", "/"], 1500)
        .ok()
        .and_then(|out| parse_df_pk(&out))
        .map(|(used, total, pct)| {
            (
                format!("{used:.0}/{total:.0}G"),
                format_gauge_bar(pct),
                pct.clamp(0.0, 100.0),
            )
        })
        .unwrap_or_else(|| ("-".to_string(), format_gauge_bar(0.0), 0.0));

    let uptime_kpi = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .map(format_uptime)
        .unwrap_or_else(|| "-".to_string());

    let headline = format!("load {load_str} · ram {ram_kpi} · disk {disk_kpi} · up {uptime_kpi}");

    let mut show_args: Vec<&str> = vec!["show", "--property=Id,ActiveState,SubState", "--"];
    show_args.extend(MIND_AND_FACE_UNITS);
    show_args.push(FORGE_RUNNER_UNIT);

    let (unit_states, systemctl_ok, detail_err) = match run_bounded("systemctl", &show_args, 2000) {
        Ok(stdout) => (parse_systemctl_show(&stdout), true, None),
        Err(err) => (std::collections::HashMap::new(), false, Some(err)),
    };

    let mut mind_units: Vec<StatusRow> = MIND_AND_FACE_UNITS
        .iter()
        .map(|&unit| {
            if let Some((active, sub)) = lookup_unit(&unit_states, unit) {
                StatusRow {
                    key: unit.to_string(),
                    name: unit.to_string(),
                    status: active,
                    detail: sub,
                }
            } else {
                StatusRow {
                    key: unit.to_string(),
                    name: unit.to_string(),
                    status: if systemctl_ok {
                        "unknown".to_string()
                    } else {
                        "unreachable".to_string()
                    },
                    detail: detail_err
                        .clone()
                        .unwrap_or_else(|| "not reported".to_string()),
                }
            }
        })
        .collect();

    let listed_faces = run_bounded(
        "systemctl",
        &[
            "list-units",
            "--all",
            "--no-legend",
            "--no-pager",
            "--plain",
            "--full",
            "mind-face@*.service",
            "mind-mod@*.service",
        ],
        2000,
    )
    .map(|out| parse_listed_units(&out))
    .unwrap_or_default();

    let face_unit_ids = merge_discovered_face_units(&mut mind_units, &listed_faces);
    let active_mind_count = mind_units.iter().filter(|u| u.status == "active").count();

    let forge_runner = if let Some((active, sub)) = lookup_unit(&unit_states, FORGE_RUNNER_UNIT) {
        StatusRow {
            key: FORGE_RUNNER_UNIT.to_string(),
            name: FORGE_RUNNER_UNIT.to_string(),
            status: active,
            detail: sub,
        }
    } else {
        StatusRow {
            key: FORGE_RUNNER_UNIT.to_string(),
            name: FORGE_RUNNER_UNIT.to_string(),
            status: if systemctl_ok {
                "unknown".to_string()
            } else {
                "unreachable".to_string()
            },
            detail: detail_err
                .clone()
                .unwrap_or_else(|| "not reported".to_string()),
        }
    };

    let failed_raw = run_bounded(
        "systemctl",
        &[
            "list-units",
            "--failed",
            "--no-legend",
            "--no-pager",
            "--plain",
            "--full",
        ],
        2000,
    )
    .ok();

    let mut failed_units = failed_raw
        .as_deref()
        .map(parse_failed_units)
        .unwrap_or_default();
    let mut raw_failed_ids = failed_raw
        .as_deref()
        .map(parse_failed_unit_ids)
        .unwrap_or_default();

    let mut seen_failed: HashSet<String> = failed_units.iter().map(|r| r.name.clone()).collect();
    for u in mind_units.iter().chain(std::iter::once(&forge_runner)) {
        if u.status == "failed" && seen_failed.insert(u.name.clone()) {
            failed_units.push(u.clone());
            raw_failed_ids.push(u.name.clone());
        }
    }

    let show_failed_map = if !raw_failed_ids.is_empty() {
        let args = build_show_failed_args(&raw_failed_ids);
        run_bounded("systemctl", &args, 2000)
            .map(|out| parse_systemctl_show_failed(&out))
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let failed_unit_details = enrich_failed_units(&mut failed_units, &raw_failed_ids, &show_failed_map);

    HostAndUnitsSnapshot {
        hostname,
        headline,
        status: if !failed_units.is_empty() {
            "degraded".to_string()
        } else if systemctl_ok {
            "live".to_string()
        } else {
            "degraded".to_string()
        },
        load1,
        load_kpi: load_str,
        ram_kpi,
        ram_bar,
        ram_pct,
        disk_kpi,
        disk_bar,
        disk_pct,
        uptime_kpi,
        failed_units,
        failed_unit_details,
        mind_units,
        face_unit_ids,
        forge_runner,
        active_mind_count,
        systemctl_ok,
        detail_err,
    }
}

#[cfg(target_os = "linux")]
fn lookup_unit(
    map: &std::collections::HashMap<String, (String, String)>,
    unit: &str,
) -> Option<(String, String)> {
    map.get(unit)
        .or_else(|| map.get(&format!("{unit}.service")))
        .cloned()
}

#[cfg(target_os = "linux")]
fn parse_systemctl_show(stdout: &str) -> std::collections::HashMap<String, (String, String)> {
    let mut map = std::collections::HashMap::new();
    for block in stdout.split("\n\n") {
        let mut id = None;
        let mut active = None;
        let mut sub = None;
        for line in block.lines() {
            if let Some(v) = line.strip_prefix("Id=") {
                id = Some(v.trim().to_string());
            } else if let Some(v) = line.strip_prefix("ActiveState=") {
                active = Some(v.trim().to_string());
            } else if let Some(v) = line.strip_prefix("SubState=") {
                sub = Some(v.trim().to_string());
            }
        }
        if let Some(id) = id {
            map.insert(
                id,
                (
                    active.unwrap_or_else(|| "unknown".to_string()),
                    sub.unwrap_or_else(|| "-".to_string()),
                ),
            );
        }
    }
    map
}

pub fn parse_meminfo_parts(raw: &str) -> Option<(f64, f64, f64)> {
    let mut total_kb: Option<u64> = None;
    let mut avail_kb: Option<u64> = None;
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest.split_whitespace().next()?.parse().ok();
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest.split_whitespace().next()?.parse().ok();
        }
    }
    let total = total_kb?;
    let avail = avail_kb?;
    if total == 0 {
        return None;
    }
    let used_kb = total.saturating_sub(avail);
    let used_gib = used_kb as f64 / (1024.0 * 1024.0);
    let total_gib = total as f64 / (1024.0 * 1024.0);
    let pct = (used_kb as f64) * 100.0 / (total as f64);
    Some((used_gib, total_gib, pct))
}

/// Parses POSIX `df -P -k /` output into `(used_gib, total_gib, used_pct)`.
pub fn parse_df_pk(stdout: &str) -> Option<(f64, f64, f64)> {
    let line = stdout.lines().nth(1)?;
    let cols: Vec<&str> = line.split_whitespace().collect();
    if cols.len() < 5 {
        return None;
    }
    let total_kb: u64 = cols[1].parse().ok()?;
    let used_kb: u64 = cols[2].parse().ok()?;
    if total_kb == 0 {
        return None;
    }
    let used_gib = used_kb as f64 / (1024.0 * 1024.0);
    let total_gib = total_kb as f64 / (1024.0 * 1024.0);
    let pct = (used_kb as f64) * 100.0 / (total_kb as f64);
    Some((used_gib, total_gib, pct))
}

/// Extracts raw unit IDs (aligned 1:1 with `parse_failed_units`) from `systemctl list-units --failed`.
pub fn parse_failed_unit_ids(stdout: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(unit_raw) = trimmed.split_whitespace().next() {
            out.push(unit_raw.to_string());
        }
    }
    out
}

/// Builds bounded `systemctl show` arguments with `--` before unit IDs (capped at `MAX_FAILED_UNITS_SHOW`).
pub fn build_show_failed_args(ids: &[String]) -> Vec<&str> {
    let mut args = Vec::with_capacity(ids.len().min(MAX_FAILED_UNITS_SHOW) + 4);
    args.push("show");
    args.push("--property=Id,ActiveState,SubState,Result,ExecMainStatus,StateChangeTimestamp");
    args.push("--no-pager");
    args.push("--");
    for id in ids.iter().take(MAX_FAILED_UNITS_SHOW) {
        args.push(id.as_str());
    }
    args
}

/// Parses multi-unit `systemctl show ... --property=Id,ActiveState,SubState,Result,ExecMainStatus,StateChangeTimestamp --no-pager`
/// output (unit stanzas separated by blank lines).
pub fn parse_systemctl_show_failed(stdout: &str) -> Vec<FailedUnitDetail> {
    let mut out = Vec::new();
    let mut id: Option<String> = None;
    let mut active: Option<String> = None;
    let mut sub: Option<String> = None;
    let mut result: Option<String> = None;
    let mut exec_status: Option<String> = None;
    let mut changed_ts: Option<String> = None;

    let flush = |out: &mut Vec<FailedUnitDetail>,
                 id: &mut Option<String>,
                 active: &mut Option<String>,
                 sub: &mut Option<String>,
                 result: &mut Option<String>,
                 exec_status: &mut Option<String>,
                 changed_ts: &mut Option<String>| {
        if let Some(unit) = id.take() {
            let active_state = active
                .take()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "failed".to_string());
            let sub_state = sub
                .take()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "unknown".to_string());
            let res_str = result.take().unwrap_or_default();
            let status_code = exec_status
                .take()
                .and_then(|s| s.parse::<i64>().ok());
            let reason = format_systemd_failure_reason(&res_str, status_code);
            let changed_at = trim_systemd_timestamp(changed_ts.take().as_deref().unwrap_or(""));
            out.push(FailedUnitDetail {
                unit,
                active_state,
                sub_state,
                reason,
                changed_at,
            });
        } else {
            *active = None;
            *sub = None;
            *result = None;
            *exec_status = None;
            *changed_ts = None;
        }
    };

    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            flush(
                &mut out,
                &mut id,
                &mut active,
                &mut sub,
                &mut result,
                &mut exec_status,
                &mut changed_ts,
            );
            continue;
        }
        if let Some(v) = line.strip_prefix("Id=") {
            id = Some(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("ActiveState=") {
            active = Some(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("SubState=") {
            sub = Some(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("Result=") {
            result = Some(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("ExecMainStatus=") {
            exec_status = Some(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("StateChangeTimestamp=") {
            changed_ts = Some(v.trim().to_string());
        }
    }
    flush(
        &mut out,
        &mut id,
        &mut active,
        &mut sub,
        &mut result,
        &mut exec_status,
        &mut changed_ts,
    );
    out
}

pub fn format_systemd_failure_reason(result: &str, exec_status: Option<i64>) -> String {
    let res = result.trim();
    match (res.is_empty(), exec_status) {
        (false, Some(code)) if code != 0 => format!("{res} ({code})"),
        (false, _) => res.to_string(),
        (true, Some(code)) if code != 0 => format!("status ({code})"),
        (true, _) => "unknown".to_string(),
    }
}

pub fn trim_systemd_timestamp(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "-".to_string();
    }
    // Strip leading weekday prefix such as "Wed 2026-12-30 03:18:12 UTC"
    let without_day = if let Some((first, rest)) = trimmed.split_once(' ') {
        if first.len() == 3 && first.chars().all(|c| c.is_ascii_alphabetic()) {
            rest.trim()
        } else {
            trimmed
        }
    } else {
        trimmed
    };
    // Trim seconds from "YYYY-MM-DD HH:MM:SS TZ" -> "YYYY-MM-DD HH:MM TZ"
    let parts: Vec<&str> = without_day.split_whitespace().collect();
    if parts.len() >= 2 && parts[1].len() == 8 && parts[1].as_bytes()[2] == b':' && parts[1].as_bytes()[5] == b':' {
        let hm = &parts[1][..5];
        if parts.len() == 2 {
            format!("{} {hm}", parts[0])
        } else {
            format!("{} {hm} {}", parts[0], parts[2..].join(" "))
        }
    } else {
        without_day.to_string()
    }
}

pub fn enrich_failed_units(
    failed_units: &mut [StatusRow],
    raw_ids: &[String],
    show_details: &[FailedUnitDetail],
) -> Vec<FailedUnitDetail> {
    let mut details = Vec::with_capacity(failed_units.len());
    for (idx, row) in failed_units.iter_mut().enumerate() {
        let raw_id = raw_ids.get(idx).map(String::as_str).unwrap_or(row.name.as_str());
        let matched = show_details.iter().find(|d| {
            d.unit == raw_id
                || d.unit == row.name
                || d.unit.strip_suffix(".service") == Some(row.name.as_str())
                || raw_id.strip_suffix(".service") == Some(d.unit.as_str())
        });
        if let Some(d) = matched {
            row.status = d.active_state.clone();
            row.detail = if d.changed_at != "-" {
                format!("{} · {}", d.reason, d.changed_at)
            } else {
                d.reason.clone()
            };
            details.push(d.clone());
        } else {
            let unit_name = raw_id.to_string();
            let active_state = if row.status.trim().is_empty() {
                "failed".to_string()
            } else {
                row.status.clone()
            };
            details.push(FailedUnitDetail {
                unit: unit_name,
                active_state,
                sub_state: "unknown".to_string(),
                reason: "unknown".to_string(),
                changed_at: "-".to_string(),
            });
        }
    }
    details
}

/// Parses `systemctl list-units --all --no-legend --no-pager --plain --full mind-face@*.service mind-mod@*.service`
/// output into `ListedUnit` records.
pub fn parse_listed_units(stdout: &str) -> Vec<ListedUnit> {
    let mut out = Vec::new();
    for raw_line in stdout.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(id_raw) = parts.next() else {
            continue;
        };
        let Some(load) = parts.next() else {
            continue;
        };
        let Some(active) = parts.next() else {
            continue;
        };
        let Some(sub) = parts.next() else {
            continue;
        };
        if !(id_raw.starts_with("mind-face@") || id_raw.starts_with("mind-mod@"))
            || !id_raw.ends_with(".service")
        {
            continue;
        }
        out.push(ListedUnit {
            id: id_raw.to_string(),
            load: load.to_string(),
            active: active.to_string(),
            sub: sub.to_string(),
        });
    }
    out
}

/// Merges dynamically discovered `mind-face@*` and `mind-mod@*` units into `mind_units`
/// (deduplicating against static `MIND_AND_FACE_UNITS` with `.service` stripped, keeping
/// `mind-face@*` / `mind-mod@*` rows first) and returns exact `.service` unit IDs for
/// loaded/active/failed Face and Mod units.
pub fn merge_discovered_face_units(
    mind_units: &mut Vec<StatusRow>,
    listed: &[ListedUnit],
) -> Vec<String> {
    use std::collections::HashSet;

    let is_face_or_mod = |name: &str| {
        name.starts_with("mind-face@") || name.starts_with("mind-mod@")
    };

    for item in listed {
        if item.load == "not-found" && item.active == "inactive" {
            continue;
        }
        let short = item.id.strip_suffix(".service").unwrap_or(&item.id);
        if let Some(existing) = mind_units.iter_mut().find(|r| r.name == short) {
            if matches!(existing.status.as_str(), "unknown" | "unreachable") {
                existing.status = item.active.clone();
                existing.detail = item.sub.clone();
            }
        } else {
            let insert_idx = mind_units
                .iter()
                .rposition(|r| is_face_or_mod(&r.name))
                .map_or(0, |idx| idx + 1);
            mind_units.insert(
                insert_idx,
                StatusRow {
                    key: short.to_string(),
                    name: short.to_string(),
                    status: item.active.clone(),
                    detail: item.sub.clone(),
                },
            );
        }
    }

    let loaded_set: HashSet<&str> = listed
        .iter()
        .filter(|u| u.load == "loaded")
        .map(|u| u.id.strip_suffix(".service").unwrap_or(&u.id))
        .collect();

    let mut seen_ids = HashSet::new();
    let mut face_unit_ids = Vec::new();
    for row in mind_units.iter() {
        if !is_face_or_mod(&row.name) {
            continue;
        }
        let is_present = loaded_set.contains(row.name.as_str())
            || matches!(
                row.status.as_str(),
                "active" | "failed" | "activating" | "reloading" | "deactivating"
            );
        if is_present {
            let exact = if row.name.ends_with(".service") {
                row.name.clone()
            } else {
                format!("{}.service", row.name)
            };
            if seen_ids.insert(exact.clone()) {
                face_unit_ids.push(exact);
            }
        }
    }
    face_unit_ids
}

/// Parses `systemctl list-units --failed --no-legend --no-pager --plain` output.
pub fn parse_failed_units(stdout: &str) -> Vec<StatusRow> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(unit_raw) = parts.next() else {
            continue;
        };
        let unit = unit_raw.strip_suffix(".service").unwrap_or(unit_raw);
        let _load = parts.next();
        let active = parts.next().unwrap_or("failed");
        let sub = parts.next().unwrap_or("failed");
        let desc: String = parts.collect::<Vec<_>>().join(" ");
        let detail = if desc.is_empty() {
            sub.to_string()
        } else {
            format!("{sub} · {desc}")
        };
        out.push(StatusRow {
            key: format!("failed-{unit}"),
            name: unit.to_string(),
            status: active.to_string(),
            detail,
        });
    }
    out
}

pub fn format_uptime(secs: f64) -> String {
    let total = secs.max(0.0) as u64;
    let days = total / 86_400;
    let hours = (total % 86_400) / 3_600;
    let mins = (total % 3_600) / 60;
    if days > 0 {
        format!("{days}d {hours:02}h")
    } else if hours > 0 {
        format!("{hours}h {mins:02}m")
    } else {
        format!("{mins}m")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_parsers_mem_df_and_failed_units() {
        let mem = "MemTotal:       65850572 kB\nMemFree:         2000000 kB\nMemAvailable:   46095400 kB\n";
        let (used, total, pct) = parse_meminfo_parts(mem).unwrap();
        assert!((total - 62.8).abs() < 0.1);
        assert!(used > 18.0 && used < 20.0);
        assert!((pct - 30.0).abs() < 1.0);

        let df = "Filesystem     1024-blocks      Used Available Capacity Mounted on\n/dev/nvme0n1p2   482344960 155189248 302500000      34% /\n";
        let (du, dt, dp) = parse_df_pk(df).unwrap();
        assert!((dt - 460.0).abs() < 1.0);
        assert!((du - 148.0).abs() < 1.0);
        assert!(dp > 31.0 && dp < 33.0);

        let failed = "mind-self@void.service loaded failed failed Mind Self (void)\n";
        let rows = parse_failed_units(failed);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "mind-self@void");
        assert_eq!(rows[0].status, "failed");
        assert!(rows[0].detail.contains("Mind Self"));

        assert_eq!(format_uptime(14.0 * 86400.0 + 6.0 * 3600.0), "14d 06h");
        assert_eq!(format_gauge_bar(50.0), "50%");
        assert_eq!(format_gauge_bar(150.0), "100%");
    }

    #[test]
    fn systemctl_show_failed_parses_multi_unit_stanzas_and_falls_back_gracefully() {
        let list_out = "\
huginn-sources.service loaded failed failed Huginn Sources Watcher
mind-self@void.service loaded failed failed Mind Self (void)
backup.timer loaded failed failed Daily Backup Timer
";
        let raw_ids = parse_failed_unit_ids(list_out);
        assert_eq!(
            raw_ids,
            vec![
                "huginn-sources.service",
                "mind-self@void.service",
                "backup.timer"
            ]
        );

        let show_out = "\
Id=huginn-sources.service
ActiveState=failed
SubState=failed
Result=exit-code
ExecMainStatus=1
StateChangeTimestamp=Wed 2026-12-30 03:18:12 UTC

Id=mind-self@void.service
ActiveState=failed
SubState=failed
Result=timeout
ExecMainStatus=0
StateChangeTimestamp=Tue 2026-12-29 22:05:44 UTC
";
        let parsed = parse_systemctl_show_failed(show_out);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].unit, "huginn-sources.service");
        assert_eq!(parsed[0].active_state, "failed");
        assert_eq!(parsed[0].sub_state, "failed");
        assert_eq!(parsed[0].reason, "exit-code (1)");
        assert_eq!(parsed[0].changed_at, "2026-12-30 03:18 UTC");

        assert_eq!(parsed[1].unit, "mind-self@void.service");
        assert_eq!(parsed[1].reason, "timeout");
        assert_eq!(parsed[1].changed_at, "2026-12-29 22:05 UTC");

        // Enrich all 3: first two get full details, 3rd (missing from show) falls back cleanly.
        let mut rows = parse_failed_units(list_out);
        let details = enrich_failed_units(&mut rows, &raw_ids, &parsed);
        assert_eq!(details.len(), 3);
        assert_eq!(details[0].unit, "huginn-sources.service");
        assert_eq!(details[0].reason, "exit-code (1)");
        assert_eq!(rows[0].detail, "exit-code (1) · 2026-12-30 03:18 UTC");
        assert_eq!(details[1].unit, "mind-self@void.service");
        assert_eq!(details[1].reason, "timeout");
        assert_eq!(details[2].unit, "backup.timer");
        assert_eq!(details[2].active_state, "failed");
        assert_eq!(details[2].reason, "unknown");

        // Total show failure/timeout falls back gracefully for every unit.
        let mut rows_fallback = parse_failed_units(list_out);
        let fallback_details = enrich_failed_units(&mut rows_fallback, &raw_ids, &[]);
        assert_eq!(fallback_details.len(), 3);
        for d in &fallback_details {
            assert_eq!(d.active_state, "failed");
            assert_eq!(d.reason, "unknown");
            assert_eq!(d.changed_at, "-");
        }
    }

    #[test]
    fn build_show_failed_args_places_flags_before_double_dash_and_ids() {
        let ids = vec!["-.mount".to_string(), "--host=evil".to_string()];
        let args = build_show_failed_args(&ids);
        let dash_dash = args
            .iter()
            .position(|&a| a == "--")
            .expect("must emit -- option terminator");
        let mount_idx = args
            .iter()
            .position(|&a| a == "-.mount")
            .expect("must include -.mount");
        let evil_idx = args
            .iter()
            .position(|&a| a == "--host=evil")
            .expect("must include --host=evil");

        assert_eq!(args[0], "show");
        assert!(args[..dash_dash].contains(&"--no-pager"));
        assert!(
            args[..dash_dash]
                .iter()
                .any(|a| a.starts_with("--property="))
        );
        assert!(dash_dash < mount_idx && dash_dash < evil_idx);
        assert_eq!(&args[dash_dash + 1..], &["-.mount", "--host=evil"]);
    }

    #[test]
    fn failed_units_over_24_plus_unseen_mind_stay_aligned_1_to_1() {
        let mut list_out = String::new();
        for i in 0..26 {
            list_out.push_str(&format!(
                "worker-{i:02}.service loaded failed failed Worker {i:02}\n"
            ));
        }

        let mut failed_units = parse_failed_units(&list_out);
        let mut raw_failed_ids = parse_failed_unit_ids(&list_out);
        assert_eq!(failed_units.len(), 26);
        assert_eq!(raw_failed_ids.len(), 26);

        // Append an unseen failed Mind unit exactly as collect_linux does.
        failed_units.push(StatusRow {
            key: "mind-self@void".to_string(),
            name: "mind-self@void".to_string(),
            status: "failed".to_string(),
            detail: "failed".to_string(),
        });
        raw_failed_ids.push("mind-self@void".to_string());

        let show_args = build_show_failed_args(&raw_failed_ids);
        let dash_dash = show_args.iter().position(|&a| a == "--").unwrap();
        assert_eq!(show_args[dash_dash + 1..].len(), MAX_FAILED_UNITS_SHOW);

        let show_details = vec![FailedUnitDetail {
            unit: "mind-self@void".to_string(),
            active_state: "failed".to_string(),
            sub_state: "failed".to_string(),
            reason: "exit-code (137)".to_string(),
            changed_at: "2026-12-30 03:18 UTC".to_string(),
        }];
        let details = enrich_failed_units(&mut failed_units, &raw_failed_ids, &show_details);
        assert_eq!(details.len(), 27);
        assert_eq!(failed_units[24].name, "worker-24");
        assert_eq!(details[24].unit, "worker-24.service");
        assert_eq!(details[24].reason, "unknown");
        assert_eq!(failed_units[26].name, "mind-self@void");
        assert_eq!(details[26].unit, "mind-self@void");
        assert_eq!(details[26].reason, "exit-code (137)");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn run_bounded_drains_large_stdout_and_enforces_timeout() {
        // 128 KiB stdout + noisy stderr must complete without pipe-buffer deadlock
        let big = run_bounded(
            "sh",
            &[
                "-c",
                "head -c 131072 /dev/zero | tr '\\0' 'x'; head -c 131072 /dev/zero | tr '\\0' 'e' >&2",
            ],
            2000,
        )
        .expect("128 KiB stdout should not deadlock");
        assert_eq!(big.len(), 131_072);

        // Exceeding MAX_SUBPROCESS_STDOUT_BYTES (256 KiB) drains cleanly without SIGPIPE and caps stored output
        let capped = run_bounded(
            "sh",
            &["-c", "head -c 300000 /dev/zero | tr '\\0' 'a'"],
            2000,
        )
        .expect("exceeding stdout cap must drain cleanly without SIGPIPE");
        assert_eq!(capped.len(), MAX_SUBPROCESS_STDOUT_BYTES as usize);

        // Non-zero exit includes bounded stderr detail
        let err_with_stderr = run_bounded("sh", &["-c", "echo 'bad cursor' >&2; exit 2"], 2000)
            .expect_err("expected exit error");
        assert!(
            err_with_stderr.contains("exited") && err_with_stderr.contains("bad cursor"),
            "expected stderr snippet in error, got {err_with_stderr:?}"
        );

        // Timeout returns cleanly even if a sleeping grandchild inherits stdout
        let started = std::time::Instant::now();
        let err = run_bounded("sh", &["-c", "sleep 2 & sleep 2"], 100)
            .expect_err("expected timeout");
        assert!(err.contains("timed out"), "unexpected err: {err}");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(1),
            "timeout wait hung for {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn parse_listed_units_and_dedup_merges_dynamic_faces_cleanly() {
        assert!(MIND_AND_FACE_UNITS.contains(&"mind-face@eureka"));

        let listed_out = "\
mind-face@eureka.service loaded active running Mind Face (eureka)
mind-face@libby.service  loaded active running Mind Face (libby)
mind-face@nibu.service   loaded active running Mind Face (nibu)
mind-face@ghost.service  not-found inactive dead mind-face@ghost.service
mind-mod@void.service    loaded active running Mind Mod (void)
some-unrelated.service   loaded active running Unrelated
";
        let listed = parse_listed_units(listed_out);
        assert_eq!(listed.len(), 5);
        assert_eq!(listed[0].id, "mind-face@eureka.service");
        assert_eq!(listed[1].id, "mind-face@libby.service");
        assert_eq!(listed[4].id, "mind-mod@void.service");

        let mut mind_units = vec![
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
                status: "inactive".to_string(),
                detail: "dead".to_string(),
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
                status: "inactive".to_string(),
                detail: "dead".to_string(),
            },
        ];

        let face_unit_ids = merge_discovered_face_units(&mut mind_units, &listed);

        // No duplicates for eureka/nibu/void; ghost (not-found inactive) ignored; libby inserted before heartbeat
        let names: Vec<&str> = mind_units.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "mind-face@eureka",
                "mind-face@nibu",
                "mind-face@weksa",
                "mind-mod@void",
                "mind-face@libby",
                "mind-heartbeat",
            ]
        );
        assert_eq!(
            face_unit_ids,
            vec![
                "mind-face@eureka.service",
                "mind-face@nibu.service",
                "mind-mod@void.service",
                "mind-face@libby.service",
            ]
        );
    }
}
