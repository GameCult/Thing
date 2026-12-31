//! Typed provider state models, canonical widget spans, and CultCache schemas for Starfire Dash.

use std::f64::consts::{FRAC_PI_2, TAU};

use cultcache_rs::{CultSlots, DatabaseEntry};
use thing_contract::{ThingFields, WidgetSpan};

pub const KEY_AGENTS: &str = "starfire:agents";
pub const KEY_JOBS: &str = "starfire:jobs";
pub const KEY_HOST: &str = "starfire:host";

/// Closed identifier for the three Starfire bento widget cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WidgetId {
    Agents = 0,
    Jobs = 1,
    Host = 2,
}

impl WidgetId {
    pub const ALL: [Self; 3] = [Self::Agents, Self::Jobs, Self::Host];

    pub fn canonical_span(self) -> WidgetSpan {
        match self {
            Self::Agents => WidgetSpan::s2x2(),
            Self::Jobs => WidgetSpan::s2x1(),
            Self::Host => WidgetSpan::s1x1(),
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Agents => "agents",
            Self::Jobs => "jobs",
            Self::Host => "host",
        }
    }

    pub const fn manifest_title(self) -> &'static str {
        match self {
            Self::Agents => "Antigravity Agents",
            Self::Jobs => "Background Jobs",
            Self::Host => "Starfire Host",
        }
    }

    pub const fn card_title(self) -> &'static str {
        match self {
            Self::Agents => "Antigravity Agents",
            Self::Jobs => "Background Jobs",
            Self::Host => "Starfire",
        }
    }
}

/// Filter mode for the `Antigravity Agents` card.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum AgentFilterMode {
    #[default]
    Active,
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AgentBadge {
    Run,
    Wait,
    Sub,
    Idle,
}

impl AgentBadge {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Run => "RUN",
            Self::Wait => "WAIT",
            Self::Sub => "SUB",
            Self::Idle => "IDLE",
        }
    }

    pub const fn color_hex(self) -> &'static str {
        match self {
            Self::Run => "#4f46e5d7",
            Self::Wait => "#d97706eb",
            Self::Sub => "#0284c7eb",
            Self::Idle => "#2a365cdc",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JobState {
    Running,
    Dead,
    Failed,
    Done,
    Proc,
    Other,
}

impl JobState {
    pub const fn badge(self) -> &'static str {
        match self {
            Self::Running => "RUN",
            Self::Dead => "DEAD",
            Self::Failed => "FAIL",
            Self::Done => "DONE",
            Self::Proc => "PROC",
            Self::Other => "INFO",
        }
    }

    pub const fn color_hex(self) -> &'static str {
        match self {
            Self::Running => "#0284c7eb",
            Self::Dead | Self::Failed => "#e11d48eb",
            Self::Done => "#10b981e1",
            Self::Proc => "#4f46e5d7",
            Self::Other => "#2a365cdc",
        }
    }

    pub const fn is_done(self) -> bool {
        matches!(self, Self::Done)
    }

    pub const fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::Proc)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CollectorStatus {
    Live,
    Demo,
    Missing,
    Degraded,
}

impl CollectorStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Demo => "demo",
            Self::Missing => "missing",
            Self::Degraded => "degraded",
        }
    }
}

// ---------------------------------------------------------------------------
// Collected raw domain types (pre-projection)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectedAgent {
    pub conversation_id: String,
    pub title: String,
    pub badge: AgentBadge,
    pub is_running: bool,
    pub is_active: bool,
    pub is_subagent: bool,
    pub agent_name: String,
    pub step_count: i64,
    pub last_modified_s: i64,
    pub active_tasks: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgyCollection {
    pub status: CollectorStatus,
    pub running_count: usize,
    pub active_count: usize,
    pub subagent_count: usize,
    pub tasks_count: u32,
    pub agents: Vec<CollectedAgent>,
    pub note: String,
}

impl Default for AgyCollection {
    fn default() -> Self {
        Self {
            status: CollectorStatus::Missing,
            running_count: 0,
            active_count: 0,
            subagent_count: 0,
            tasks_count: 0,
            agents: Vec::new(),
            note: "no database".to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectedJob {
    pub key: String,
    pub label: String,
    pub pid: Option<u32>,
    pub state: JobState,
    pub progress: Option<u64>,
    pub total: Option<u64>,
    pub unit: Option<String>,
    pub note: Option<String>,
    pub updated_s: i64,
    pub started_s: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobsCollection {
    pub status: CollectorStatus,
    pub jobs: Vec<CollectedJob>,
    pub corrupt_files: usize,
}

impl Default for JobsCollection {
    fn default() -> Self {
        Self {
            status: CollectorStatus::Live,
            jobs: Vec::new(),
            corrupt_files: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GpuInfo {
    pub name: String,
    pub util_pct: u8,
    pub vram_used_mb: u64,
    pub vram_total_mb: u64,
    pub temp_c: Option<i32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HostCollection {
    pub status: CollectorStatus,
    pub hostname: String,
    pub cpu_pct: u8,
    pub ram_used_bytes: u64,
    pub ram_total_bytes: u64,
    pub ram_pct: u8,
    pub disk_c_pct: Option<u8>,
    pub disk_d_pct: Option<u8>,
    pub disk_f_pct: Option<u8>,
    pub gpu: Option<GpuInfo>,
    pub top_proc_name: Option<String>,
    pub top_proc_bytes: u64,
}

impl Default for HostCollection {
    fn default() -> Self {
        Self {
            status: CollectorStatus::Live,
            hostname: "Starfire".to_string(),
            cpu_pct: 0,
            ram_used_bytes: 0,
            ram_total_bytes: 0,
            ram_pct: 0,
            disk_c_pct: None,
            disk_d_pct: None,
            disk_f_pct: None,
            gpu: None,
            top_proc_name: None,
            top_proc_bytes: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StarfireSource {
    pub observed_at_s: i64,
    pub demo: bool,
    pub agy: AgyCollection,
    pub jobs: JobsCollection,
    pub host: HostCollection,
}

// ---------------------------------------------------------------------------
// CultSlots + ThingFields row types
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, CultSlots, ThingFields)]
#[thing(no_inspect)]
pub struct AgentRow {
    #[cultcache(key = 0)]
    pub key: String,
    #[cultcache(key = 1)]
    pub badge: String,
    #[cultcache(key = 2)]
    pub badge_color: String,
    #[cultcache(key = 3)]
    pub title: String,
    #[cultcache(key = 4)]
    pub meta: String,
    #[cultcache(key = 5)]
    pub has_meta: bool,
    #[cultcache(key = 6)]
    pub age: String,
}

#[derive(Clone, Debug, PartialEq, Eq, CultSlots, ThingFields)]
#[thing(no_inspect)]
pub struct JobRow {
    #[cultcache(key = 0)]
    pub key: String,
    #[cultcache(key = 1)]
    pub badge: String,
    #[cultcache(key = 2)]
    pub badge_color: String,
    #[cultcache(key = 3)]
    pub label: String,
    #[cultcache(key = 4)]
    pub detail: String,
    #[cultcache(key = 5)]
    pub has_detail: bool,
    #[cultcache(key = 6)]
    pub age: String,
}

// ---------------------------------------------------------------------------
// DatabaseEntry + ThingFields provider state schemas (TYPE == SCHEMA_NAME)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, DatabaseEntry, ThingFields)]
#[cultcache(type = "starfire.dash.agents.v1", schema = "starfire.dash.agents.v1")]
#[thing(no_inspect)]
pub struct AgentsWidget {
    #[cultcache(key = 0)]
    pub status: String,
    #[cultcache(key = 1)]
    pub status_color: String,
    #[cultcache(key = 2)]
    pub filter_active: bool,
    #[cultcache(key = 3)]
    pub filter_all: bool,
    #[cultcache(key = 4)]
    pub running_kpi: String,
    #[cultcache(key = 5)]
    pub active_kpi: String,
    #[cultcache(key = 6)]
    pub subagents_kpi: String,
    #[cultcache(key = 7)]
    pub tasks_kpi: String,
    #[cultcache(key = 8)]
    pub summary: String,
    #[cultcache(key = 9)]
    pub rows: Vec<AgentRow>,
}

#[derive(Clone, Debug, PartialEq, Eq, DatabaseEntry, ThingFields)]
#[cultcache(type = "starfire.dash.jobs.v1", schema = "starfire.dash.jobs.v1")]
#[thing(no_inspect)]
pub struct JobsWidget {
    #[cultcache(key = 0)]
    pub status: String,
    #[cultcache(key = 1)]
    pub count_badge: String,
    #[cultcache(key = 2)]
    pub count_badge_color: String,
    #[cultcache(key = 3)]
    pub hide_done: bool,
    #[cultcache(key = 4)]
    pub summary: String,
    #[cultcache(key = 5)]
    pub show_summary: bool,
    #[cultcache(key = 6)]
    pub rows: Vec<JobRow>,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry, ThingFields)]
#[cultcache(type = "starfire.dash.host.v1", schema = "starfire.dash.host.v1")]
#[thing(no_inspect)]
pub struct HostWidget {
    #[cultcache(key = 0)]
    pub status: String,
    #[cultcache(key = 1)]
    pub status_color: String,
    #[cultcache(key = 2)]
    pub ram_pct_text: String,
    #[cultcache(key = 3)]
    pub ram_detail: String,
    #[cultcache(key = 4)]
    pub ram_arc_visible: bool,
    #[cultcache(key = 5)]
    pub ram_arc_end_rad: f64,
    #[cultcache(key = 6)]
    pub ram_color_start: String,
    #[cultcache(key = 7)]
    pub ram_color_end: String,
    #[cultcache(key = 8)]
    pub ram_glow_color: String,
    #[cultcache(key = 9)]
    pub second_label: String,
    #[cultcache(key = 10)]
    pub second_pct_text: String,
    #[cultcache(key = 11)]
    pub second_detail: String,
    #[cultcache(key = 12)]
    pub second_arc_visible: bool,
    #[cultcache(key = 13)]
    pub second_arc_end_rad: f64,
    #[cultcache(key = 14)]
    pub second_color_start: String,
    #[cultcache(key = 15)]
    pub second_color_end: String,
    #[cultcache(key = 16)]
    pub second_glow_color: String,
    #[cultcache(key = 17)]
    pub cpu_arc_end_rad: f64,
    #[cultcache(key = 18)]
    pub cpu_color: String,
    #[cultcache(key = 19)]
    pub cpu_disk_line: String,
    #[cultcache(key = 20)]
    pub gpu_line: String,
    #[cultcache(key = 21)]
    pub top_proc_line: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StarfireSnapshot {
    pub agents: AgentsWidget,
    pub jobs: JobsWidget,
    pub host: HostWidget,
}

/// Clockwise-positive end angle (radians, starting at `-pi/2` top) for a 0..=100% radial gauge.
pub fn gauge_arc_end_rad(pct: u8) -> f64 {
    let clamped = pct.min(100);
    -FRAC_PI_2 + (f64::from(clamped) / 100.0) * TAU
}

/// Three-tier threshold colors `(grad_start, grad_end, glow)` in `#RRGGBB` / `#RRGGBBAA` hex:
/// `< 75%` nominal, `75..=89%` amber warning, `>= 90%` rose critical.
pub fn threshold_tier_colors(
    pct: u8,
    nominal: (&'static str, &'static str, &'static str),
) -> (&'static str, &'static str, &'static str) {
    if pct >= 90 {
        ("#fb7185", "#e11d48", "#fb71858c")
    } else if pct >= 75 {
        ("#fbbf24", "#f59e0b", "#fbbf248c")
    } else {
        nominal
    }
}

pub fn format_age(now_s: i64, then_s: i64) -> String {
    if then_s <= 0 {
        return "—".to_string();
    }
    let diff = now_s.saturating_sub(then_s).max(0);
    if diff < 60 {
        format!("{diff}s")
    } else if diff < 3_600 {
        format!("{}m", diff / 60)
    } else if diff < 86_400 {
        format!("{}h", diff / 3_600)
    } else {
        format!("{}d", diff / 86_400)
    }
}

fn format_gb(bytes: u64) -> String {
    let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 100.0 {
        format!("{gb:.0}G")
    } else {
        format!("{gb:.1}G")
    }
}

/// Formats a compact `used/totalG` pair (<= 6 chars for typical <100G capacities) so it fits
/// inside the 1x1 radial gauge text column (`~54 px`) without clipping.
fn format_compact_gb_pair(used_bytes: u64, total_bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let used = (used_bytes as f64 / GIB).round() as u64;
    let total = ((total_bytes as f64 / GIB).round() as u64).max(1);
    if used < 100 && total < 100 {
        format!("{used}/{total}G")
    } else {
        format!("{used}/{total}")
    }
}

fn format_compact_mb_pair(used_mb: u64, total_mb: u64) -> String {
    let used = (used_mb as f64 / 1024.0).round() as u64;
    let total = ((total_mb as f64 / 1024.0).round() as u64).max(1);
    if used < 100 && total < 100 {
        format!("{used}/{total}G")
    } else {
        format!("{used}/{total}")
    }
}

pub fn truncate_chars(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    if max_chars <= 3 {
        return trimmed.chars().take(max_chars).collect();
    }
    let mut out: String = trimmed.chars().take(max_chars - 3).collect();
    out.push_str("...");
    out
}

impl StarfireSource {
    pub fn project(&self, agent_filter: AgentFilterMode, hide_done: bool) -> StarfireSnapshot {
        // 1. Agents projection (up to 8 rows)
        let filtered_agents: Vec<&CollectedAgent> = self
            .agy
            .agents
            .iter()
            .filter(|a| match agent_filter {
                AgentFilterMode::Active => a.is_active,
                AgentFilterMode::All => true,
            })
            .take(8)
            .collect();

        let agent_rows = filtered_agents
            .into_iter()
            .map(|a| {
                let mut meta_parts = Vec::new();
                if !a.agent_name.is_empty() {
                    meta_parts.push(a.agent_name.clone());
                }
                if a.step_count > 0 {
                    meta_parts.push(format!("{}st", a.step_count));
                }
                if a.active_tasks > 0 {
                    meta_parts.push(format!("{}t", a.active_tasks));
                }
                let meta = meta_parts.join(" · ");
                let has_meta = !meta.is_empty();
                AgentRow {
                    key: a.conversation_id.clone(),
                    badge: a.badge.as_str().to_string(),
                    badge_color: a.badge.color_hex().to_string(),
                    title: a.title.clone(),
                    meta,
                    has_meta,
                    age: format_age(self.observed_at_s, a.last_modified_s),
                }
            })
            .collect::<Vec<_>>();

        let agents_summary = match self.agy.status {
            CollectorStatus::Missing => "DB missing (graceful idle)".to_string(),
            CollectorStatus::Degraded => format!("DB degraded: {}", self.agy.note),
            _ if agent_rows.is_empty() => match agent_filter {
                AgentFilterMode::Active => {
                    format!("No active conversations ({} total)", self.agy.agents.len())
                }
                AgentFilterMode::All => "No conversations recorded".to_string(),
            },
            _ => format!(
                "{} shown · {} total",
                agent_rows.len(),
                self.agy.agents.len()
            ),
        };

        let agents_status_color = match self.agy.status {
            CollectorStatus::Live | CollectorStatus::Demo => "#4f46e5d7",
            CollectorStatus::Degraded => "#d97706eb",
            CollectorStatus::Missing => "#2a365cdc",
        };

        let agents = AgentsWidget {
            status: self.agy.status.as_str().to_string(),
            status_color: agents_status_color.to_string(),
            filter_active: agent_filter == AgentFilterMode::Active,
            filter_all: agent_filter == AgentFilterMode::All,
            running_kpi: self.agy.running_count.to_string(),
            active_kpi: self.agy.active_count.to_string(),
            subagents_kpi: self.agy.subagent_count.to_string(),
            tasks_kpi: self.agy.tasks_count.to_string(),
            summary: agents_summary,
            rows: agent_rows,
        };

        // 2. Jobs projection (up to 5 rows)
        let active_jobs_count = self.jobs.jobs.iter().filter(|j| j.state.is_active()).count();
        let total_jobs_count = self.jobs.jobs.len();
        let count_badge = if active_jobs_count > 0 {
            format!("{active_jobs_count} active")
        } else if total_jobs_count == 1 {
            "1 job".to_string()
        } else {
            format!("{total_jobs_count} jobs")
        };

        let job_rows = self
            .jobs
            .jobs
            .iter()
            .filter(|j| !(hide_done && j.state.is_done()))
            .take(5)
            .map(|j| {
                let raw_detail = match (j.progress, j.total, j.unit.as_deref()) {
                    (Some(p), Some(0), Some(u)) if !u.trim().is_empty() => {
                        format!("{p} {}", u.trim())
                    }
                    (Some(p), Some(0), _) => format!("{p}"),
                    (Some(p), Some(t), Some(u)) if !u.trim().is_empty() => {
                        format!("{p}/{t} {}", u.trim())
                    }
                    (Some(p), Some(t), _) => format!("{p}/{t}"),
                    (Some(p), None, Some(u)) if !u.trim().is_empty() => {
                        format!("{p} {}", u.trim())
                    }
                    (Some(p), None, _) => format!("{p}"),
                    _ => j
                        .note
                        .clone()
                        .filter(|n| !n.trim().is_empty())
                        .unwrap_or_else(|| {
                            j.started_s
                                .map(|s| format!("up {}", format_age(self.observed_at_s, s)))
                                .unwrap_or_default()
                        }),
                };
                let detail = truncate_chars(&raw_detail, 22);
                let has_detail = !detail.is_empty();
                JobRow {
                    key: j.key.clone(),
                    badge: j.state.badge().to_string(),
                    badge_color: j.state.color_hex().to_string(),
                    label: j.label.clone(),
                    detail,
                    has_detail,
                    age: format_age(self.observed_at_s, j.updated_s),
                }
            })
            .collect::<Vec<_>>();

        let jobs_summary = if job_rows.is_empty() {
            if hide_done && total_jobs_count > 0 {
                format!("All {total_jobs_count} done jobs hidden")
            } else {
                "No background jobs or active builds".to_string()
            }
        } else if self.jobs.corrupt_files > 0 {
            format!(
                "{} shown · {} invalid skipped",
                job_rows.len(),
                self.jobs.corrupt_files
            )
        } else {
            String::new()
        };

        let show_summary = !jobs_summary.is_empty();
        let count_badge_color = if active_jobs_count > 0 {
            "#0284c7eb"
        } else {
            "#2a365cdc"
        };

        let jobs = JobsWidget {
            status: self.jobs.status.as_str().to_string(),
            count_badge,
            count_badge_color: count_badge_color.to_string(),
            hide_done,
            summary: jobs_summary,
            show_summary,
            rows: job_rows,
        };

        // 3. Host projection
        let ram_detail = if self.host.ram_total_bytes > 0 {
            format_compact_gb_pair(self.host.ram_used_bytes, self.host.ram_total_bytes)
        } else {
            "—".to_string()
        };

        let (second_label, second_pct, second_detail, gpu_line) = if let Some(gpu) = &self.host.gpu {
            let vram_pct = if gpu.vram_total_mb > 0 {
                ((gpu.vram_used_mb.saturating_mul(100)) / gpu.vram_total_mb).min(100) as u8
            } else {
                0
            };
            let vram_detail = if gpu.vram_total_mb > 0 {
                format_compact_mb_pair(gpu.vram_used_mb, gpu.vram_total_mb)
            } else {
                "—".to_string()
            };
            let temp_str = gpu
                .temp_c
                .map(|t| format!(" · {t}°C"))
                .unwrap_or_default();
            let short_name = truncate_chars(&shorten_gpu_name(&gpu.name), 12);
            let line = format!("{short_name} · {}%{temp_str}", gpu.util_pct);
            ("VRAM", vram_pct, vram_detail, line)
        } else {
            let disk_pct = self.host.disk_c_pct.unwrap_or(0);
            let disk_detail = self
                .host
                .disk_c_pct
                .map(|p| format!("C:{p}%"))
                .unwrap_or_else(|| "—".to_string());
            ("Disk", disk_pct, disk_detail, "No GPU".to_string())
        };

        let mut disk_parts = Vec::new();
        if let Some(c) = self.host.disk_c_pct {
            disk_parts.push(format!("C:{c}"));
        }
        if let Some(d) = self.host.disk_d_pct {
            disk_parts.push(format!("D:{d}"));
        }
        if let Some(f) = self.host.disk_f_pct {
            disk_parts.push(format!("F:{f}"));
        }
        let cpu_disk_line = if disk_parts.is_empty() {
            format!("CPU {}%", self.host.cpu_pct)
        } else {
            format!("CPU {}% · {}", self.host.cpu_pct, disk_parts.join(" "))
        };

        let top_proc_line = match (&self.host.top_proc_name, self.host.top_proc_bytes) {
            (Some(name), bytes) if bytes > 0 => {
                let short = strip_exe_suffix(name);
                let size = format_gb(bytes);
                let max_name = 22usize.saturating_sub(size.chars().count() + 3);
                format!("{size} · {}", truncate_chars(short, max_name))
            }
            _ => "—".to_string(),
        };

        let ram_clamped = self.host.ram_pct.min(100);
        let (ram_color_start, ram_color_end, ram_glow_color) =
            threshold_tier_colors(ram_clamped, ("#38bdf8", "#3b82f6", "#38bdf88c"));

        let second_clamped = second_pct.min(100);
        let (second_color_start, second_color_end, second_glow_color) =
            threshold_tier_colors(second_clamped, ("#34d399", "#10b981", "#34d3998c"));

        let cpu_clamped = self.host.cpu_pct.min(100);
        let (cpu_color, _, _) =
            threshold_tier_colors(cpu_clamped, ("#38bdf8", "#3b82f6", "#38bdf88c"));

        let host_status_color = match self.host.status {
            CollectorStatus::Live | CollectorStatus::Demo => "#10b981e1",
            CollectorStatus::Degraded => "#d97706eb",
            CollectorStatus::Missing => "#2a365cdc",
        };

        let host = HostWidget {
            status: self.host.status.as_str().to_string(),
            status_color: host_status_color.to_string(),
            ram_pct_text: format!("{}%", self.host.ram_pct),
            ram_detail,
            ram_arc_visible: ram_clamped > 0,
            ram_arc_end_rad: gauge_arc_end_rad(ram_clamped),
            ram_color_start: ram_color_start.to_string(),
            ram_color_end: ram_color_end.to_string(),
            ram_glow_color: ram_glow_color.to_string(),
            second_label: second_label.to_string(),
            second_pct_text: format!("{second_pct}%"),
            second_detail,
            second_arc_visible: second_clamped > 0,
            second_arc_end_rad: gauge_arc_end_rad(second_clamped),
            second_color_start: second_color_start.to_string(),
            second_color_end: second_color_end.to_string(),
            second_glow_color: second_glow_color.to_string(),
            cpu_arc_end_rad: gauge_arc_end_rad(cpu_clamped),
            cpu_color: cpu_color.to_string(),
            cpu_disk_line,
            gpu_line,
            top_proc_line,
        };

        StarfireSnapshot { agents, jobs, host }
    }
}

fn strip_exe_suffix(name: &str) -> &str {
    let trimmed = name.trim();
    if trimmed.len() > 4 && trimmed[trimmed.len() - 4..].eq_ignore_ascii_case(".exe") {
        &trimmed[..trimmed.len() - 4]
    } else {
        trimmed
    }
}

fn shorten_gpu_name(raw: &str) -> String {
    let s = raw.trim();
    for prefix in ["NVIDIA GeForce ", "NVIDIA ", "AMD Radeon "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            return rest.trim().to_string();
        }
    }
    s.to_string()
}
