//! Linux host metrics (`/proc/{loadavg,meminfo,uptime}`, `/etc/hostname`, `df -P -k /`)
//! and batched `systemctl show` + `systemctl list-units --failed` probes with explicit
//! `unsupported-os` fallback on non-Linux hosts.

use crate::model::StatusRow;

pub const MIND_AND_FACE_UNITS: [&str; 14] = [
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

pub const FORGE_RUNNER_UNIT: &str = "forgejo-eureka-runner";

#[derive(Clone, Debug, PartialEq)]
pub struct HostAndUnitsSnapshot {
    pub hostname: String,
    pub headline: String,
    pub status: String,
    pub load1: f64,
    pub load_kpi: String,
    pub ram_kpi: String,
    pub ram_bar: String,
    pub disk_kpi: String,
    pub disk_bar: String,
    pub uptime_kpi: String,
    pub failed_units: Vec<StatusRow>,
    pub mind_units: Vec<StatusRow>,
    pub forge_runner: StatusRow,
    pub active_mind_count: usize,
    pub systemctl_ok: bool,
    pub detail_err: Option<String>,
}

pub fn format_gauge_bar(pct: f64) -> String {
    let clamped = pct.clamp(0.0, 100.0);
    let filled = ((clamped / 100.0) * 10.0).round().clamp(0.0, 10.0) as usize;
    let mut bar = String::with_capacity(28);
    for _ in 0..filled {
        bar.push('█');
    }
    for _ in filled..10 {
        bar.push('░');
    }
    format!("{bar} {:>2.0}%", clamped)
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
            disk_kpi: "-".to_string(),
            disk_bar: format_gauge_bar(0.0),
            uptime_kpi: "-".to_string(),
            failed_units: Vec::new(),
            mind_units,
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
fn run_bounded(program: &str, args: &[&str], timeout_ms: u64) -> Result<String, String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("{program} spawn failed: {e}"))?;

    let stdout_pipe = child.stdout.take();
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(1);
    let reader_handle = std::thread::Builder::new()
        .name("ygg-run-bounded".to_string())
        .spawn(move || {
            let mut buf = Vec::new();
            if let Some(out) = stdout_pipe {
                let _ = out.take(MAX_SUBPROCESS_STDOUT_BYTES).read_to_end(&mut buf);
            }
            let _ = tx.send(buf);
        })
        .map_err(|e| {
            let _ = child.kill();
            let _ = child.wait();
            format!("{program} reader spawn failed: {e}")
        })?;

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let bytes = match rx.recv_timeout(Duration::from_millis(250)) {
                    Ok(b) => {
                        let _ = reader_handle.join();
                        b
                    }
                    Err(_) => Vec::new(),
                };
                if status.success() {
                    return Ok(String::from_utf8_lossy(&bytes).into_owned());
                }
                return Err(format!("{program} exited {status}"));
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    if rx.recv_timeout(Duration::from_millis(100)).is_ok() {
                        let _ = reader_handle.join();
                    }
                    return Err(format!("{program} timed out"));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                if rx.recv_timeout(Duration::from_millis(100)).is_ok() {
                    let _ = reader_handle.join();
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
                let l1 = parts[0].parse::<f64>().unwrap_or(0.0);
                Some((l1, format!("{} / {} / {}", parts[0], parts[1], parts[2])))
            } else {
                None
            }
        })
        .unwrap_or_else(|| (0.0, "-".to_string()));

    let (ram_kpi, ram_bar) = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|s| parse_meminfo_parts(&s))
        .map(|(used, total, pct)| {
            (
                format!("{used:.1}/{total:.0}G"),
                format_gauge_bar(pct),
            )
        })
        .unwrap_or_else(|| ("-".to_string(), format_gauge_bar(0.0)));

    let (disk_kpi, disk_bar) = run_bounded("df", &["-P", "-k", "/"], 1500)
        .ok()
        .and_then(|out| parse_df_pk(&out))
        .map(|(used, total, pct)| {
            (
                format!("{used:.0}/{total:.0}G"),
                format_gauge_bar(pct),
            )
        })
        .unwrap_or_else(|| ("-".to_string(), format_gauge_bar(0.0)));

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

    let mut active_mind_count = 0usize;
    let mind_units: Vec<StatusRow> = MIND_AND_FACE_UNITS
        .iter()
        .map(|&unit| {
            if let Some((active, sub)) = lookup_unit(&unit_states, unit) {
                if active == "active" {
                    active_mind_count += 1;
                }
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

    let mut failed_units = run_bounded(
        "systemctl",
        &["list-units", "--failed", "--no-legend", "--no-pager", "--plain"],
        2000,
    )
    .map(|out| parse_failed_units(&out))
    .unwrap_or_default();

    let mut seen_failed: HashSet<String> = failed_units.iter().map(|r| r.name.clone()).collect();
    for u in mind_units.iter().chain(std::iter::once(&forge_runner)) {
        if u.status == "failed" && seen_failed.insert(u.name.clone()) {
            failed_units.push(u.clone());
        }
    }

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
        disk_kpi,
        disk_bar,
        uptime_kpi,
        failed_units,
        mind_units,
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
        assert!(format_gauge_bar(50.0).contains("█████░░░░░"));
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

        // Exceeding MAX_SUBPROCESS_STDOUT_BYTES (256 KiB) stays bounded
        let capped = run_bounded(
            "sh",
            &["-c", "head -c 300000 /dev/zero | tr '\\0' 'a'"],
            2000,
        );
        if let Ok(s) = capped {
            assert!(s.len() <= MAX_SUBPROCESS_STDOUT_BYTES as usize);
        }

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
}
