//! Read-only background jobs (`*.json`) & passive build-process detector.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::time::UNIX_EPOCH;

use serde::Deserialize;

use crate::model::{CollectedJob, CollectorStatus, JobState, JobsCollection};

const MAX_JOB_FILE_BYTES: u64 = 64 * 1024;
const MAX_JOB_FILES: usize = 128;
const MAX_JOB_DIR_SCAN: usize = 4096;

const WATCHED_PROCESS_NAMES: &[&str] = &[
    "cargo.exe",
    "rustc.exe",
    "dotnet.exe",
    "msbuild.exe",
    "ffmpeg.exe",
    "blender.exe",
];

#[derive(Debug, Deserialize, Default)]
struct RawJobFile {
    #[serde(default)]
    job_id: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    pid: Option<u32>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    started_at_ms: Option<i64>,
    #[serde(default)]
    updated_at_ms: Option<i64>,
    #[serde(default)]
    progress: Option<u64>,
    #[serde(default)]
    total: Option<u64>,
    #[serde(default)]
    unit: Option<String>,
    #[serde(default)]
    note: Option<String>,
}

pub fn collect_jobs(jobs_dir: &Path, now_s: i64) -> JobsCollection {
    collect_jobs_with_options(jobs_dir, now_s, true)
}

pub fn collect_jobs_with_options(
    jobs_dir: &Path,
    now_s: i64,
    include_watched_procs: bool,
) -> JobsCollection {
    let mut jobs = Vec::new();
    let mut corrupt_files = 0usize;
    let mut tracked_pids = HashSet::new();

    if let Ok(entries) = fs::read_dir(jobs_dir) {
        let mut matched_json_files = 0usize;
        for entry in entries.take(MAX_JOB_DIR_SCAN).flatten() {
            let path = entry.path();
            let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let Some(stem) = file_name.strip_suffix(".json") else {
                continue;
            };
            if !is_valid_stem(stem) {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                continue;
            }
            matched_json_files += 1;
            if matched_json_files > MAX_JOB_FILES {
                break;
            }
            if meta.len() > MAX_JOB_FILE_BYTES {
                corrupt_files += 1;
                continue;
            }

            let file_mtime_s = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(now_s);

            match read_job_file(&path, stem, file_mtime_s, is_pid_alive) {
                Ok(job) => {
                    if let Some(pid) = job.pid {
                        tracked_pids.insert(pid);
                    }
                    jobs.push(job);
                }
                Err(_) => {
                    corrupt_files += 1;
                }
            }
        }
    }

    if include_watched_procs {
        for proc_job in detect_watched_processes(&tracked_pids, now_s) {
            jobs.push(proc_job);
        }
    }

    jobs.sort_by(|a, b| {
        state_rank(a.state)
            .cmp(&state_rank(b.state))
            .then_with(|| b.updated_s.cmp(&a.updated_s))
            .then_with(|| a.label.cmp(&b.label))
    });

    JobsCollection {
        status: CollectorStatus::Live,
        jobs,
        corrupt_files,
    }
}

fn state_rank(state: JobState) -> u8 {
    match state {
        JobState::Running => 0,
        JobState::Proc => 1,
        JobState::Dead => 2,
        JobState::Failed => 3,
        JobState::Other => 4,
        JobState::Done => 5,
    }
}

pub fn is_valid_stem(stem: &str) -> bool {
    !stem.is_empty()
        && stem != "."
        && stem != ".."
        && !stem.contains("..")
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn read_job_file(
    path: &Path,
    stem: &str,
    fallback_s: i64,
    pid_alive_fn: fn(u32) -> bool,
) -> anyhow::Result<CollectedJob> {
    let mut file = File::open(path)?;
    let meta = file.metadata()?;
    if !meta.file_type().is_file() || meta.len() > MAX_JOB_FILE_BYTES {
        anyhow::bail!("job file exceeds size limit or is not a regular file");
    }

    let mut buf = Vec::with_capacity((meta.len() as usize).min(MAX_JOB_FILE_BYTES as usize));
    file.by_ref()
        .take(MAX_JOB_FILE_BYTES + 1)
        .read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_JOB_FILE_BYTES {
        anyhow::bail!("job file exceeds 64 KiB cap");
    }

    let raw: RawJobFile = serde_json::from_slice(&buf)?;
    let key = raw
        .job_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(stem)
        .to_string();
    let label = raw
        .label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&key)
        .to_string();

    let raw_state = raw.state.as_deref().unwrap_or("running").trim();
    let mut state = parse_job_state(raw_state);
    if state == JobState::Running {
        if let Some(pid) = raw.pid {
            if pid == 0 || !pid_alive_fn(pid) {
                state = JobState::Dead;
            }
        }
    }

    let started_s = raw.started_at_ms.map(ms_to_s);
    let updated_s = raw
        .updated_at_ms
        .map(ms_to_s)
        .or(started_s)
        .unwrap_or(fallback_s);

    Ok(CollectedJob {
        key,
        label,
        pid: raw.pid,
        state,
        progress: raw.progress,
        total: raw.total,
        unit: raw.unit,
        note: raw.note,
        updated_s,
        started_s,
    })
}

fn ms_to_s(raw: i64) -> i64 {
    if raw.abs() >= 10_000_000_000 {
        raw / 1000
    } else {
        raw
    }
}

fn parse_job_state(raw: &str) -> JobState {
    if raw.eq_ignore_ascii_case("running") || raw.eq_ignore_ascii_case("run") {
        JobState::Running
    } else if raw.eq_ignore_ascii_case("done")
        || raw.eq_ignore_ascii_case("completed")
        || raw.eq_ignore_ascii_case("success")
    {
        JobState::Done
    } else if raw.eq_ignore_ascii_case("failed")
        || raw.eq_ignore_ascii_case("fail")
        || raw.eq_ignore_ascii_case("error")
    {
        JobState::Failed
    } else if raw.eq_ignore_ascii_case("dead") {
        JobState::Dead
    } else if raw.eq_ignore_ascii_case("proc") {
        JobState::Proc
    } else {
        JobState::Other
    }
}

#[cfg(windows)]
pub fn is_pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, GetLastError};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    const STILL_ACTIVE: u32 = 259;

    if pid == 0 {
        return false;
    }

    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut exit_code: u32 = 0;
        let ok = GetExitCodeProcess(handle, &mut exit_code);
        CloseHandle(handle);
        ok != 0 && exit_code == STILL_ACTIVE
    }
}

#[cfg(unix)]
pub fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let Ok(pid_t) = libc::pid_t::try_from(pid) else {
        return false;
    };
    let rc = unsafe { libc::kill(pid_t, 0) };
    if rc == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(any(windows, unix)))]
pub fn is_pid_alive(_pid: u32) -> bool {
    false
}

#[cfg(windows)]
fn detect_watched_processes(tracked_pids: &HashSet<u32>, now_s: i64) -> Vec<CollectedJob> {
    use std::mem::size_of;
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let self_pid = std::process::id();
    let mut found = Vec::new();

    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;

        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let pid = entry.th32ProcessID;
                if pid != 0 && pid != self_pid && !tracked_pids.contains(&pid) {
                    let end = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let exe = String::from_utf16_lossy(&entry.szExeFile[..end]);
                    let exe_lower = exe.to_ascii_lowercase();
                    if WATCHED_PROCESS_NAMES.iter().any(|&w| exe_lower == w) {
                        let started_s = query_process_start_s(pid);
                        found.push(CollectedJob {
                            key: format!("proc:{pid}"),
                            label: format!("{exe} ({pid})"),
                            pid: Some(pid),
                            state: JobState::Proc,
                            progress: None,
                            total: None,
                            unit: None,
                            note: Some(format!("pid {pid}")),
                            updated_s: started_s.unwrap_or(now_s),
                            started_s,
                        });
                    }
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }

    unsafe fn query_process_start_s(pid: u32) -> Option<i64> {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return None;
        }
        let mut creation: FILETIME = unsafe { std::mem::zeroed() };
        let mut exit: FILETIME = unsafe { std::mem::zeroed() };
        let mut kernel: FILETIME = unsafe { std::mem::zeroed() };
        let mut user: FILETIME = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user)
        };
        unsafe { CloseHandle(handle) };
        if ok == 0 {
            return None;
        }
        let intervals = ((creation.dwHighDateTime as u64) << 32) | (creation.dwLowDateTime as u64);
        // Windows FILETIME epoch (1601-01-01) -> Unix epoch (1970-01-01) in 100ns units
        const EPOCH_DIFF_100NS: u64 = 116_444_736_000_000_000;
        intervals
            .checked_sub(EPOCH_DIFF_100NS)
            .map(|v| (v / 10_000_000) as i64)
    }

    found
}

#[cfg(not(windows))]
fn detect_watched_processes(_tracked_pids: &HashSet<u32>, _now_s: i64) -> Vec<CollectedJob> {
    let _ = WATCHED_PROCESS_NAMES;
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "starfire_dash_jobs_{label}_{}_{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_jobs_dir_returns_empty_list() {
        let dir = temp_dir("missing_parent").join("missing_jobs");
        let out = collect_jobs_with_options(&dir, 1_798_650_120, false);
        assert_eq!(out.status, CollectorStatus::Live);
        assert!(out.jobs.is_empty());
        assert_eq!(out.corrupt_files, 0);
        let _ = fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn parses_valid_jobs_upgrades_dead_pid_rejects_oversized_and_corrupt() {
        let dir = temp_dir("jobs");
        let my_pid = std::process::id();

        // 1. Live current PID stays Running
        let live_json = format!(
            r#"{{
                "job_id": "aetheria-build",
                "label": "Aetheria Release Build",
                "pid": {my_pid},
                "state": "running",
                "started_at_ms": 1798650000000,
                "updated_at_ms": 1798650120000,
                "progress": 42,
                "total": 100,
                "unit": "crates",
                "note": "compiling thing-native",
                "extra_ignored_field": true
            }}"#
        );
        fs::write(dir.join("aetheria-build.json"), live_json).unwrap();

        // 2. Dead PID (u32::MAX - 1) upgraded to DEAD
        let dead_json = r#"{
            "job_id": "crashed-job",
            "label": "Crashed Job",
            "pid": 4294967294,
            "state": "running",
            "updated_at_ms": 1798650100000
        }"#;
        fs::write(dir.join("crashed-job.json"), dead_json).unwrap();

        // 3. Done job
        let done_json = r#"{
            "job_id": "done-job",
            "label": "Finished Bake",
            "state": "done",
            "updated_at_ms": 1798650050000
        }"#;
        fs::write(dir.join("done-job.json"), done_json).unwrap();

        // 4. Oversized (> 64 KiB) rejected
        let oversized = vec![b' '; 65 * 1024];
        fs::write(dir.join("oversized.json"), oversized).unwrap();

        // 5. Corrupt JSON gracefully skipped
        fs::write(dir.join("corrupt.json"), b"{not valid json").unwrap();

        // 6. Invalid stem ignored
        fs::write(dir.join("bad stem!.json"), b"{}").unwrap();

        let out = collect_jobs_with_options(&dir, 1_798_650_130, false);
        assert_eq!(out.corrupt_files, 2);
        assert_eq!(out.jobs.len(), 3);

        let aetheria = out.jobs.iter().find(|j| j.key == "aetheria-build").unwrap();
        assert_eq!(aetheria.state, JobState::Running);
        assert_eq!(aetheria.progress, Some(42));
        assert_eq!(aetheria.total, Some(100));
        assert_eq!(aetheria.unit.as_deref(), Some("crates"));

        let crashed = out.jobs.iter().find(|j| j.key == "crashed-job").unwrap();
        assert_eq!(crashed.state, JobState::Dead);

        let done = out.jobs.iter().find(|j| j.key == "done-job").unwrap();
        assert_eq!(done.state, JobState::Done);

        // Projection with Hide Done keeps file on disk and hides only in UI
        let source = crate::model::StarfireSource {
            observed_at_s: 1_798_650_130,
            demo: false,
            agy: Default::default(),
            jobs: out,
            host: Default::default(),
        };
        let snap_all = source.project(crate::model::AgentFilterMode::Active, false);
        assert_eq!(snap_all.jobs.rows.len(), 3);
        let snap_hidden = source.project(crate::model::AgentFilterMode::Active, true);
        assert_eq!(snap_hidden.jobs.rows.len(), 2);
        assert!(dir.join("done-job.json").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn noise_tmp_files_do_not_hide_json_job_and_unknown_state_maps_to_other() {
        let dir = temp_dir("noise_and_other");
        for i in 0..130 {
            fs::write(dir.join(format!("000-noise-{i:03}.tmp")), b"noise").unwrap();
        }
        fs::write(
            dir.join("queued-job.json"),
            r#"{
                "job_id": "queued-job",
                "label": "Queued Index",
                "state": "queued",
                "progress": 7,
                "total": 0,
                "unit": "steps",
                "updated_at_ms": 1798650200000
            }"#,
        )
        .unwrap();

        let out = collect_jobs_with_options(&dir, 1_798_650_210, false);
        assert_eq!(out.jobs.len(), 1);
        assert_eq!(out.corrupt_files, 0);
        assert_eq!(out.jobs[0].state, JobState::Other);

        let source = crate::model::StarfireSource {
            observed_at_s: 1_798_650_210,
            demo: false,
            agy: Default::default(),
            jobs: out,
            host: Default::default(),
        };
        let snap = source.project(crate::model::AgentFilterMode::Active, false);
        assert_eq!(snap.jobs.rows[0].badge, "INFO");
        assert_eq!(snap.jobs.rows[0].detail, "7 steps");

        let _ = fs::remove_dir_all(&dir);
    }
}
