//! Linux host metrics (`/proc/{loadavg,meminfo,uptime}`, `/etc/hostname`) and single batched
//! `systemctl show` unit probe with explicit `unsupported-os` fallback on non-Linux hosts.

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
    pub mind_units: Vec<StatusRow>,
    pub forge_runner: StatusRow,
    pub active_mind_count: usize,
    pub systemctl_ok: bool,
    pub detail_err: Option<String>,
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
fn collect_linux() -> HostAndUnitsSnapshot {
    use std::collections::HashMap;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let hostname = std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "linux-host".to_string());

    let load_str = std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| {
            let parts: Vec<&str> = s.split_whitespace().take(3).collect();
            (parts.len() == 3).then(|| parts.join(" "))
        })
        .unwrap_or_else(|| "-".to_string());

    let mem_str = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|s| parse_meminfo(&s))
        .unwrap_or_else(|| "-".to_string());

    let uptime_str = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .map(format_uptime)
        .unwrap_or_else(|| "-".to_string());

    let headline = format!("load {load_str} · mem {mem_str} · up {uptime_str}");

    let mut all_units: Vec<&str> = MIND_AND_FACE_UNITS.to_vec();
    all_units.push(FORGE_RUNNER_UNIT);

    let mut cmd = Command::new("systemctl");
    cmd.arg("show")
        .arg("--property=Id,ActiveState,SubState")
        .arg("--")
        .args(&all_units)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut unit_states: HashMap<String, (String, String)> = HashMap::new();
    let mut systemctl_ok = false;
    let mut detail_err = None;

    match cmd.spawn() {
        Ok(mut child) => {
            let deadline = Instant::now() + Duration::from_millis(2000);
            loop {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        let mut stdout = String::new();
                        if let Some(mut out) = child.stdout.take() {
                            use std::io::Read;
                            let _ = out.read_to_string(&mut stdout);
                        }
                        if status.success() {
                            unit_states = parse_systemctl_show(&stdout);
                            systemctl_ok = true;
                        } else {
                            detail_err = Some(format!("systemctl exited {}", status));
                        }
                        break;
                    }
                    Ok(None) => {
                        if Instant::now() >= deadline {
                            let _ = child.kill();
                            let _ = child.wait();
                            detail_err = Some("systemctl show timed out".to_string());
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    Err(e) => {
                        detail_err = Some(format!("systemctl wait error: {e}"));
                        break;
                    }
                }
            }
        }
        Err(e) => {
            detail_err = Some(format!("systemctl spawn failed: {e}"));
        }
    }

    let mut active_mind_count = 0usize;
    let mind_units = MIND_AND_FACE_UNITS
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
                    detail: detail_err.clone().unwrap_or_else(|| "not reported".to_string()),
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
            detail: detail_err.clone().unwrap_or_else(|| "not reported".to_string()),
        }
    };

    HostAndUnitsSnapshot {
        hostname,
        headline,
        status: if systemctl_ok {
            "live".to_string()
        } else {
            "degraded".to_string()
        },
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

#[cfg(target_os = "linux")]
fn parse_meminfo(raw: &str) -> Option<String> {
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
    let used_gib = (total.saturating_sub(avail)) as f64 / (1024.0 * 1024.0);
    let total_gib = total as f64 / (1024.0 * 1024.0);
    Some(format!("{used_gib:.1} / {total_gib:.1} GiB"))
}

#[cfg(target_os = "linux")]
fn format_uptime(secs: f64) -> String {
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
