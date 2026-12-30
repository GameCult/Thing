//! Read-only Starfire host & GPU vitals collector (Windows native APIs + bounded `nvidia-smi`).

use std::io::Read;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::model::{CollectorStatus, GpuInfo, HostCollection};

const NVIDIA_SMI_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Default)]
struct CpuTimesSample {
    idle: u64,
    kernel: u64,
    user: u64,
}

#[derive(Debug, Default)]
pub struct HostCollector {
    prev_cpu: Option<CpuTimesSample>,
}

impl HostCollector {
    pub fn new() -> Self {
        let prev_cpu = sample_cpu_times();
        Self { prev_cpu }
    }

    pub fn poll_once(&mut self) -> HostCollection {
        collect_host_with_state(&mut self.prev_cpu)
    }
}

/// Parses `nvidia-smi --query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu --format=csv,noheader,nounits`.
///
/// For multi-GPU output, picks the GPU with the highest VRAM usage (falling back to the first valid row).
pub fn parse_nvidia_smi_csv(raw: &str) -> Option<GpuInfo> {
    let mut best: Option<GpuInfo> = None;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols: Vec<&str> = trimmed.split(',').map(str::trim).collect();
        if cols.len() < 4 {
            continue;
        }
        let name = cols[0];
        if name.is_empty() || is_na(name) {
            continue;
        }
        let util_pct = parse_u8_field(cols[1]).unwrap_or(0);
        let vram_used_mb = parse_u64_field(cols[2]).unwrap_or(0);
        let vram_total_mb = parse_u64_field(cols[3]).unwrap_or(0);
        if vram_total_mb == 0 && is_na(cols[1]) && is_na(cols[2]) {
            continue;
        }
        let temp_c = cols.get(4).and_then(|s| parse_i32_field(s));

        let candidate = GpuInfo {
            name: name.to_string(),
            util_pct,
            vram_used_mb,
            vram_total_mb,
            temp_c,
        };

        let replace = match &best {
            None => true,
            Some(prev) => {
                candidate.vram_used_mb > prev.vram_used_mb
                    || (candidate.vram_used_mb == prev.vram_used_mb
                        && candidate.util_pct > prev.util_pct)
            }
        };
        if replace {
            best = Some(candidate);
        }
    }
    best
}

fn is_na(raw: &str) -> bool {
    let t = raw.trim();
    t.is_empty()
        || t.eq_ignore_ascii_case("N/A")
        || t.eq_ignore_ascii_case("[N/A]")
        || t.eq_ignore_ascii_case("[Not Supported]")
}

fn parse_u8_field(raw: &str) -> Option<u8> {
    if is_na(raw) {
        return None;
    }
    raw.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v.round().clamp(0.0, 100.0) as u8)
}

fn parse_u64_field(raw: &str) -> Option<u64> {
    if is_na(raw) {
        return None;
    }
    raw.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|v| v.round() as u64)
}

fn parse_i32_field(raw: &str) -> Option<i32> {
    if is_na(raw) {
        return None;
    }
    raw.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v.round() as i32)
}

fn query_nvidia_smi() -> Option<GpuInfo> {
    let mut cmd = Command::new("nvidia-smi");
    cmd.args([
        "--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu",
        "--format=csv,noheader,nounits",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().ok()?;
    let mut stdout_pipe = child.stdout.take()?;
    let reader = thread::spawn(move || {
        let mut buf = Vec::with_capacity(512);
        let _ = stdout_pipe.by_ref().take(16 * 1024).read_to_end(&mut buf);
        buf
    });

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if start.elapsed() >= NVIDIA_SMI_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };

    let bytes = reader.join().unwrap_or_default();
    let st = status?;
    if !st.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&bytes);
    parse_nvidia_smi_csv(&text)
}

#[cfg(windows)]
fn collect_host_with_state(prev_cpu: &mut Option<CpuTimesSample>) -> HostCollection {
    let cpu_pct = compute_cpu_pct(prev_cpu);
    let (ram_used_bytes, ram_total_bytes, ram_pct) = query_memory_status();
    let disk_c_pct = query_drive_used_pct("C:\\");
    let disk_d_pct = query_drive_used_pct("D:\\");
    let disk_f_pct = query_drive_used_pct("F:\\");
    let (top_proc_name, top_proc_bytes) = query_top_process_working_set();
    let gpu = query_nvidia_smi();

    HostCollection {
        status: CollectorStatus::Live,
        hostname: "Starfire".to_string(),
        cpu_pct,
        ram_used_bytes,
        ram_total_bytes,
        ram_pct,
        disk_c_pct,
        disk_d_pct,
        disk_f_pct,
        gpu,
        top_proc_name,
        top_proc_bytes,
    }
}

#[cfg(windows)]
fn compute_cpu_pct(prev_cpu: &mut Option<CpuTimesSample>) -> u8 {
    let first = match *prev_cpu {
        Some(sample) => sample,
        None => {
            let Some(sample) = sample_cpu_times() else {
                return 0;
            };
            *prev_cpu = Some(sample);
            thread::sleep(Duration::from_millis(40));
            sample
        }
    };
    let Some(curr) = sample_cpu_times() else {
        return 0;
    };
    *prev_cpu = Some(curr);
    let idle_d = curr.idle.saturating_sub(first.idle);
    let kernel_d = curr.kernel.saturating_sub(first.kernel);
    let user_d = curr.user.saturating_sub(first.user);
    let total = kernel_d.saturating_add(user_d);
    if total == 0 {
        return 0;
    }
    let busy = total.saturating_sub(idle_d);
    ((busy.saturating_mul(100)) / total).min(100) as u8
}

#[cfg(windows)]
fn sample_cpu_times() -> Option<CpuTimesSample> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetSystemTimes;

    fn ft_to_u64(ft: FILETIME) -> u64 {
        ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
    }

    let mut idle: FILETIME = unsafe { std::mem::zeroed() };
    let mut kernel: FILETIME = unsafe { std::mem::zeroed() };
    let mut user: FILETIME = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
    if ok == 0 {
        return None;
    }
    Some(CpuTimesSample {
        idle: ft_to_u64(idle),
        kernel: ft_to_u64(kernel),
        user: ft_to_u64(user),
    })
}

#[cfg(windows)]
fn query_memory_status() -> (u64, u64, u8) {
    use std::mem::size_of;
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut mem: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    mem.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    let ok = unsafe { GlobalMemoryStatusEx(&mut mem) };
    if ok == 0 || mem.ullTotalPhys == 0 {
        return (0, 0, 0);
    }
    let total = mem.ullTotalPhys;
    let used = total.saturating_sub(mem.ullAvailPhys);
    let pct = ((used.saturating_mul(100)) / total).min(100) as u8;
    (used, total, pct)
}

#[cfg(windows)]
fn query_drive_used_pct(root: &str) -> Option<u8> {
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW};

    const DRIVE_FIXED: u32 = 3;
    let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
    let drive_type = unsafe { GetDriveTypeW(wide.as_ptr()) };
    if drive_type != DRIVE_FIXED {
        return None;
    }
    let mut free_avail: u64 = 0;
    let mut total_bytes: u64 = 0;
    let mut total_free: u64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free_avail,
            &mut total_bytes,
            &mut total_free,
        )
    };
    if ok == 0 || total_bytes == 0 {
        return None;
    }
    let used = total_bytes.saturating_sub(total_free);
    Some(((used.saturating_mul(100)) / total_bytes).min(100) as u8)
}

#[cfg(windows)]
fn query_top_process_working_set() -> (Option<String>, u64) {
    use std::mem::size_of;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    let mut best_name: Option<String> = None;
    let mut best_bytes: u64 = 0;

    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return (None, 0);
        }

        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;

        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let pid = entry.th32ProcessID;
                if pid != 0 {
                    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                    if !handle.is_null() {
                        let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
                        pmc.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
                        let ok = K32GetProcessMemoryInfo(handle, &mut pmc, pmc.cb);
                        CloseHandle(handle);
                        if ok != 0 {
                            let ws = pmc.WorkingSetSize as u64;
                            if ws > best_bytes {
                                let end = entry
                                    .szExeFile
                                    .iter()
                                    .position(|&c| c == 0)
                                    .unwrap_or(entry.szExeFile.len());
                                let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
                                best_bytes = ws;
                                best_name = Some(name);
                            }
                        }
                    }
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }

    (best_name, best_bytes)
}

#[cfg(not(windows))]
fn sample_cpu_times() -> Option<CpuTimesSample> {
    None
}

#[cfg(not(windows))]
fn collect_host_with_state(_prev_cpu: &mut Option<CpuTimesSample>) -> HostCollection {
    let gpu = query_nvidia_smi();
    HostCollection {
        status: CollectorStatus::Live,
        hostname: "Starfire".to_string(),
        cpu_pct: 0,
        ram_used_bytes: 0,
        ram_total_bytes: 0,
        ram_pct: 0,
        disk_c_pct: None,
        disk_d_pct: None,
        disk_f_pct: None,
        gpu,
        top_proc_name: None,
        top_proc_bytes: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nvidia_smi_csv_valid_multiline_na_and_empty() {
        assert_eq!(parse_nvidia_smi_csv(""), None);
        assert_eq!(parse_nvidia_smi_csv("   \n  "), None);
        assert_eq!(parse_nvidia_smi_csv("[N/A], [N/A], [N/A], [N/A], [N/A]"), None);
        assert_eq!(parse_nvidia_smi_csv("NVIDIA GeForce GTX 1070, N/A, N/A, 0, N/A"), None);

        let single = "NVIDIA GeForce GTX 1070, 14, 2048, 8192, 63\n";
        let g = parse_nvidia_smi_csv(single).expect("valid single GPU");
        assert_eq!(g.name, "NVIDIA GeForce GTX 1070");
        assert_eq!(g.util_pct, 14);
        assert_eq!(g.vram_used_mb, 2048);
        assert_eq!(g.vram_total_mb, 8192);
        assert_eq!(g.temp_c, Some(63));

        let multi = "\
NVIDIA GeForce GTX 1070, 5, 512, 8192, 48
NVIDIA GeForce RTX 4090, 42, 12288, 24576, N/A
";
        let best = parse_nvidia_smi_csv(multi).expect("picks higher VRAM GPU");
        assert_eq!(best.name, "NVIDIA GeForce RTX 4090");
        assert_eq!(best.util_pct, 42);
        assert_eq!(best.vram_used_mb, 12288);
        assert_eq!(best.vram_total_mb, 24576);
        assert_eq!(best.temp_c, None);
    }
}
