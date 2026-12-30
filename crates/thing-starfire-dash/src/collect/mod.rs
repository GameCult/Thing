//! Read-only telemetry collectors and bounded 3s background polling loop.

pub mod agy;
pub mod demo;
pub mod host;
pub mod jobs;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use chrono::Utc;

use crate::model::StarfireSource;

use self::agy::collect_agy;
use self::demo::DemoGenerator;
use self::host::HostCollector;
use self::jobs::collect_jobs;

pub const POLL_INTERVAL: Duration = Duration::from_secs(3);

#[derive(Clone, Debug)]
pub struct CollectorConfig {
    pub demo: bool,
    pub agy_db: PathBuf,
    pub agy_brain_dir: PathBuf,
    pub jobs_dir: PathBuf,
}

impl Default for CollectorConfig {
    fn default() -> Self {
        let user_profile = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let local_appdata = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| user_profile.join("AppData").join("Local"));

        let agy_root = user_profile.join(".gemini").join("antigravity");
        Self {
            demo: false,
            agy_db: agy_root.join("conversation_summaries.db"),
            agy_brain_dir: agy_root.join("brain"),
            jobs_dir: local_appdata.join("GameCult").join("Ansuz").join("jobs"),
        }
    }
}

pub struct LiveCollector {
    cfg: CollectorConfig,
    host: HostCollector,
}

impl LiveCollector {
    pub fn new(cfg: CollectorConfig) -> Self {
        Self {
            cfg,
            host: HostCollector::new(),
        }
    }

    pub fn poll_once(&mut self, now_s: i64) -> StarfireSource {
        let agy = collect_agy(&self.cfg.agy_db, &self.cfg.agy_brain_dir, now_s);
        let jobs = collect_jobs(&self.cfg.jobs_dir, now_s);
        let host = self.host.poll_once();
        StarfireSource {
            observed_at_s: now_s,
            demo: false,
            agy,
            jobs,
            host,
        }
    }
}

pub fn spawn_collector_loop(
    cfg: CollectorConfig,
    shutdown: Arc<AtomicBool>,
    mut on_sample: impl FnMut(StarfireSource) + Send + 'static,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name("starfire-collector".to_string())
        .spawn(move || {
            let mut demo = DemoGenerator::new();
            let mut live = if cfg.demo {
                None
            } else {
                Some(LiveCollector::new(cfg.clone()))
            };

            while !shutdown.load(Ordering::Relaxed) {
                let tick_start = Instant::now();
                while tick_start.elapsed() < POLL_INTERVAL {
                    if shutdown.load(Ordering::Relaxed) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(100));
                }

                let now_s = Utc::now().timestamp();
                let source = match &mut live {
                    Some(collector) => collector.poll_once(now_s),
                    None => demo.next_source(now_s),
                };
                on_sample(source);
            }
        })
        .expect("spawn starfire-collector thread")
}
