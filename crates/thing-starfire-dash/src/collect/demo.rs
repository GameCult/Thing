//! Deterministic synthetic telemetry generator for `--demo` (zero DB/process/GPU IO).

use crate::model::{
    AgentBadge, AgyCollection, CollectedAgent, CollectedJob, CollectorStatus, GpuInfo,
    HostCollection, JobState, JobsCollection, StarfireSource,
};

#[derive(Debug, Default)]
pub struct DemoGenerator {
    tick: u64,
}

impl DemoGenerator {
    pub fn new() -> Self {
        Self { tick: 0 }
    }

    pub fn next_source(&mut self, now_s: i64) -> StarfireSource {
        let t = self.tick;
        self.tick = self.tick.wrapping_add(1);

        let agy = AgyCollection {
            status: CollectorStatus::Demo,
            running_count: 2,
            active_count: 4,
            subagent_count: 2,
            tasks_count: 3,
            agents: vec![
                CollectedAgent {
                    conversation_id: "c1000001-demo".to_string(),
                    title: "Thing 2.1 Starfire Dash Provider".to_string(),
                    badge: AgentBadge::Run,
                    is_running: true,
                    is_active: true,
                    is_subagent: false,
                    agent_name: "Hands".to_string(),
                    step_count: 48 + (t as i64 % 5),
                    last_modified_s: now_s - 4,
                    active_tasks: 2,
                },
                CollectedAgent {
                    conversation_id: "c1000002-demo".to_string(),
                    title: "Ansuz Acrylic Backdrop Compositor".to_string(),
                    badge: AgentBadge::Run,
                    is_running: true,
                    is_active: true,
                    is_subagent: true,
                    agent_name: "Soul".to_string(),
                    step_count: 19,
                    last_modified_s: now_s - 18,
                    active_tasks: 1,
                },
                CollectedAgent {
                    conversation_id: "c1000003-demo".to_string(),
                    title: "CultCache Frame Decoder Audit".to_string(),
                    badge: AgentBadge::Wait,
                    is_running: false,
                    is_active: true,
                    is_subagent: false,
                    agent_name: "Self".to_string(),
                    step_count: 31,
                    last_modified_s: now_s - 95,
                    active_tasks: 0,
                },
                CollectedAgent {
                    conversation_id: "c1000004-demo".to_string(),
                    title: "Yggdrasil Metrics Bridge".to_string(),
                    badge: AgentBadge::Wait,
                    is_running: false,
                    is_active: true,
                    is_subagent: true,
                    agent_name: "Imagination".to_string(),
                    step_count: 11,
                    last_modified_s: now_s - 210,
                    active_tasks: 0,
                },
                CollectedAgent {
                    conversation_id: "c1000005-demo".to_string(),
                    title: "Aetheria Shader Pipeline".to_string(),
                    badge: AgentBadge::Idle,
                    is_running: false,
                    is_active: false,
                    is_subagent: false,
                    agent_name: "Self".to_string(),
                    step_count: 64,
                    last_modified_s: now_s - 1_420,
                    active_tasks: 0,
                },
                CollectedAgent {
                    conversation_id: "c1000006-demo".to_string(),
                    title: "Idunn Projection Cleanup".to_string(),
                    badge: AgentBadge::Sub,
                    is_running: false,
                    is_active: false,
                    is_subagent: true,
                    agent_name: "Body".to_string(),
                    step_count: 9,
                    last_modified_s: now_s - 3_900,
                    active_tasks: 0,
                },
            ],
            note: String::new(),
        };

        let prog = 42 + (t % 55);
        let jobs = JobsCollection {
            status: CollectorStatus::Demo,
            jobs: vec![
                CollectedJob {
                    key: "aetheria-build".to_string(),
                    label: "Aetheria Release Build".to_string(),
                    pid: Some(12345),
                    state: JobState::Running,
                    progress: Some(prog),
                    total: Some(100),
                    unit: Some("crates".to_string()),
                    note: Some("compiling thing-native".to_string()),
                    updated_s: now_s - 3,
                    started_s: Some(now_s - 120),
                },
                CollectedJob {
                    key: "proc:9820".to_string(),
                    label: "cargo.exe (9820)".to_string(),
                    pid: Some(9820),
                    state: JobState::Proc,
                    progress: None,
                    total: None,
                    unit: None,
                    note: Some("pid 9820".to_string()),
                    updated_s: now_s - 45,
                    started_s: Some(now_s - 45),
                },
                CollectedJob {
                    key: "stale-worker".to_string(),
                    label: "Old Embedding Pass".to_string(),
                    pid: Some(44112),
                    state: JobState::Dead,
                    progress: Some(18),
                    total: Some(64),
                    unit: Some("shards".to_string()),
                    note: Some("pid exited".to_string()),
                    updated_s: now_s - 340,
                    started_s: Some(now_s - 900),
                },
                CollectedJob {
                    key: "atlas-bake".to_string(),
                    label: "Font Atlas Prebake".to_string(),
                    pid: None,
                    state: JobState::Done,
                    progress: Some(12),
                    total: Some(12),
                    unit: Some("fonts".to_string()),
                    note: None,
                    updated_s: now_s - 1_800,
                    started_s: Some(now_s - 1_900),
                },
            ],
            corrupt_files: 0,
        };

        let cpu_pct = 12 + ((t * 7) % 18) as u8;
        let ram_used = 43_500_000_000 + ((t % 4) * 512_000_000);
        let ram_total = 68_719_476_736u64;
        let ram_pct = ((ram_used * 100) / ram_total) as u8;

        let host = HostCollection {
            status: CollectorStatus::Demo,
            hostname: "Starfire".to_string(),
            cpu_pct,
            ram_used_bytes: ram_used,
            ram_total_bytes: ram_total,
            ram_pct,
            disk_c_pct: Some(71),
            disk_d_pct: Some(93),
            disk_f_pct: Some(44),
            gpu: Some(GpuInfo {
                name: "NVIDIA GeForce GTX 1070".to_string(),
                util_pct: 4 + ((t * 3) % 11) as u8,
                vram_used_mb: 1_940 + (t % 3) * 64,
                vram_total_mb: 8_192,
                temp_c: Some(61 + (t % 3) as i32),
            }),
            top_proc_name: Some("language_server_windows_x64.exe".to_string()),
            top_proc_bytes: 14_602_888_806,
        };

        StarfireSource {
            observed_at_s: now_s,
            demo: true,
            agy,
            jobs,
            host,
        }
    }
}
