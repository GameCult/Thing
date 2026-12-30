//! Incremental read-only nginx access log tailer with logrotate tracking, dual combined/$host
//! parsing, bot/human classification, spike detection, path/referer normalization, Forge repo
//! splitting, bounded 64-key ring buffers, and optional GeoIP enrichment.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use chrono::DateTime;

use crate::model::{ForgeFilterMode, KVRow, TimeWindow};

const STARTUP_TAIL_BYTES: u64 = 8 * 1024 * 1024;
const MAX_LINES_PER_TICK: usize = 50_000;
const MAX_READ_BYTES_PER_TICK: u64 = 16 * 1024 * 1024;
pub const MAX_BUCKET_KEYS: usize = 64;
const MAX_BUCKET_UNIQUE_IPS: usize = 512;

/// Map whose distinct keys never exceed `MAX_BUCKET_KEYS` (overflow folds into `"(other)"`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BoundedMap {
    counts: BTreeMap<String, u64>,
}

impl BoundedMap {
    pub fn add(&mut self, key: &str, delta: u64) {
        if delta == 0 {
            return;
        }
        if let Some(existing) = self.counts.get_mut(key) {
            *existing = existing.saturating_add(delta);
            return;
        }
        let has_other = self.counts.contains_key("(other)");
        let limit = if has_other {
            MAX_BUCKET_KEYS
        } else {
            MAX_BUCKET_KEYS - 1
        };
        if self.counts.len() < limit {
            self.counts.insert(key.to_string(), delta);
        } else {
            let entry = self.counts.entry("(other)".to_string()).or_insert(0);
            *entry = entry.saturating_add(delta);
        }
    }

    pub fn merge_into(&self, dest: &mut HashMap<String, u64>) {
        for (k, v) in &self.counts {
            *dest.entry(k.clone()).or_insert(0) += *v;
        }
    }

    pub fn len(&self) -> usize {
        self.counts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.counts.is_empty()
    }

    pub fn get(&self, key: &str) -> u64 {
        self.counts.get(key).copied().unwrap_or(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForgeKind {
    Git,
    Api,
    Web,
}

#[derive(Clone, Debug, Default)]
pub struct TrafficBucket {
    pub start_s: i64,
    pub total: u64,
    pub human: u64,
    pub bot: u64,
    pub s2xx: u64,
    pub s3xx: u64,
    pub s4xx: u64,
    pub s5xx: u64,
    pub bytes: u64,
    pub ip_hashes: BTreeSet<u64>,
    pub ip_overflow: bool,
    pub vhosts: BoundedMap,
    pub top_paths: BoundedMap,
    pub error_paths: BoundedMap,
    pub countries: BoundedMap,
    pub asns: BoundedMap,
    pub referers: BoundedMap,
    pub forge_total: u64,
    pub forge_bot: u64,
    pub forge_git: u64,
    pub forge_web_api: u64,
    pub forge_repos: BoundedMap,
    pub forge_routes: BoundedMap,
    pub forge_filtered_total: u64,
    pub forge_filtered_git: u64,
    pub forge_filtered_web_api: u64,
    pub forge_filtered_repos: BoundedMap,
    pub forge_filtered_routes: BoundedMap,
}

impl TrafficBucket {
    fn new(start_s: i64) -> Self {
        Self {
            start_s,
            ..Self::default()
        }
    }

    pub fn record(&mut self, ev: &ParsedAccess) {
        if is_anubis_internal_path(&ev.path) {
            return;
        }
        self.total = self.total.saturating_add(1);
        if ev.is_bot {
            self.bot = self.bot.saturating_add(1);
        } else {
            self.human = self.human.saturating_add(1);
        }
        match ev.status {
            200..=299 => self.s2xx = self.s2xx.saturating_add(1),
            300..=399 => self.s3xx = self.s3xx.saturating_add(1),
            400..=499 => self.s4xx = self.s4xx.saturating_add(1),
            500..=599 => self.s5xx = self.s5xx.saturating_add(1),
            _ => {}
        }
        self.bytes = self.bytes.saturating_add(ev.bytes);

        let h = hash_ip(ev.ip);
        if self.ip_hashes.len() < MAX_BUCKET_UNIQUE_IPS {
            self.ip_hashes.insert(h);
        } else if !self.ip_hashes.contains(&h) {
            self.ip_overflow = true;
        }

        self.vhosts.add(&ev.vhost, 1);
        self.top_paths.add(&ev.hit_path, 1);
        if ev.status >= 400 {
            let err_label = format!("{} {}", ev.status, ev.hit_path);
            self.error_paths.add(&truncate_str(&err_label, 64), 1);
        }
        self.countries.add(&ev.country, 1);
        self.asns.add(&ev.asn, 1);
        self.referers.add(&ev.referer, 1);

        if let Some(route) = &ev.forge_route {
            self.forge_total = self.forge_total.saturating_add(1);
            if ev.is_bot {
                self.forge_bot = self.forge_bot.saturating_add(1);
            }
            match ev.forge_kind {
                Some(ForgeKind::Git) => self.forge_git = self.forge_git.saturating_add(1),
                Some(ForgeKind::Api | ForgeKind::Web) | None => {
                    self.forge_web_api = self.forge_web_api.saturating_add(1);
                }
            }
            self.forge_routes.add(route, 1);
            if let Some(repo) = &ev.forge_repo {
                self.forge_repos.add(repo, 1);
            }
            if ev.status != 403 && ev.status != 429 && !ev.is_bot {
                self.forge_filtered_total = self.forge_filtered_total.saturating_add(1);
                match ev.forge_kind {
                    Some(ForgeKind::Git) => {
                        self.forge_filtered_git = self.forge_filtered_git.saturating_add(1);
                    }
                    Some(ForgeKind::Api | ForgeKind::Web) | None => {
                        self.forge_filtered_web_api =
                            self.forge_filtered_web_api.saturating_add(1);
                    }
                }
                self.forge_filtered_routes.add(route, 1);
                if let Some(repo) = &ev.forge_repo {
                    self.forge_filtered_repos.add(repo, 1);
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedAccess {
    pub vhost: String,
    pub ip: IpAddr,
    pub ts_s: i64,
    pub method: String,
    pub path: String,
    pub hit_path: String,
    pub status: u16,
    pub bytes: u64,
    pub referer: String,
    pub user_agent: String,
    pub is_bot: bool,
    pub country: String,
    pub asn: String,
    pub forge_route: Option<String>,
    pub forge_repo: Option<String>,
    pub forge_kind: Option<ForgeKind>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ForgeTrafficSummary {
    pub total: u64,
    pub bot: u64,
    pub git: u64,
    pub web_api: u64,
    pub rpm_series: Vec<f64>,
    pub bot_rpm_series: Vec<f64>,
    pub repos: Vec<KVRow>,
    pub routes: Vec<KVRow>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowTrafficSummary {
    pub total_requests: u64,
    pub human_requests: u64,
    pub bot_requests: u64,
    pub unique_ips: usize,
    pub unique_ips_overflow: bool,
    pub req_per_sec: f64,
    pub current_rpm: f64,
    pub peak_rpm: f64,
    pub baseline_rpm: f64,
    pub is_spike: bool,
    pub spike_label: String,
    pub s2xx: u64,
    pub s3xx: u64,
    pub s4xx: u64,
    pub s5xx: u64,
    pub bytes: u64,
    pub rpm_series: Vec<f64>,
    pub human_rpm_series: Vec<f64>,
    pub bot_rpm_series: Vec<f64>,
    pub top_paths: Vec<KVRow>,
    pub top_referers: Vec<KVRow>,
    pub error_paths: Vec<KVRow>,
    pub vhosts: Vec<KVRow>,
    pub countries: Vec<KVRow>,
    pub countries_bars: Vec<KVRow>,
    pub country_series: Vec<f64>,
    pub asns: Vec<KVRow>,
    pub asns_bars: Vec<KVRow>,
    pub referers: Vec<KVRow>,
    pub referers_bars: Vec<KVRow>,
    pub cloud_share_pct: f64,
    pub unique_country_count: usize,
    pub unique_asn_count: usize,
    pub forge_total: u64,
    pub forge_bot: u64,
    pub forge_git: u64,
    pub forge_web_api: u64,
    pub forge_rpm_series: Vec<f64>,
    pub forge_bot_rpm_series: Vec<f64>,
    pub forge_repos: Vec<KVRow>,
    pub forge_routes: Vec<KVRow>,
    pub forge_filtered: ForgeTrafficSummary,
}

impl WindowTrafficSummary {
    pub fn forge_raw(&self) -> ForgeTrafficSummary {
        ForgeTrafficSummary {
            total: self.forge_total,
            bot: self.forge_bot,
            git: self.forge_git,
            web_api: self.forge_web_api,
            rpm_series: self.forge_rpm_series.clone(),
            bot_rpm_series: self.forge_bot_rpm_series.clone(),
            repos: self.forge_repos.clone(),
            routes: self.forge_routes.clone(),
        }
    }

    pub fn forge_view(&self, mode: ForgeFilterMode) -> ForgeTrafficSummary {
        match mode {
            ForgeFilterMode::Filtered => self.forge_filtered.clone(),
            ForgeFilterMode::Raw => self.forge_raw(),
        }
    }

    pub fn apply_forge_raw(&mut self, raw: &WindowTrafficSummary) {
        self.forge_total = raw.forge_total;
        self.forge_bot = raw.forge_bot;
        self.forge_git = raw.forge_git;
        self.forge_web_api = raw.forge_web_api;
        self.forge_rpm_series = raw.forge_rpm_series.clone();
        self.forge_bot_rpm_series = raw.forge_bot_rpm_series.clone();
        self.forge_repos = raw.forge_repos.clone();
        self.forge_routes = raw.forge_routes.clone();
    }

    pub fn apply_forge_passed(&mut self, passed: &WindowTrafficSummary) {
        self.forge_filtered = passed.forge_raw();
    }
}

/// Optional MaxMindDB GeoIP reader wrapper.
pub struct GeoIpLookup {
    #[cfg(feature = "geoip")]
    country: Option<maxminddb::Reader<Vec<u8>>>,
    #[cfg(feature = "geoip")]
    asn: Option<maxminddb::Reader<Vec<u8>>>,
    status: String,
}

impl GeoIpLookup {
    pub fn open(country_path: Option<&Path>, asn_path: Option<&Path>) -> Self {
        #[cfg(not(feature = "geoip"))]
        {
            let _ = (country_path, asn_path);
            Self {
                status: "disabled".to_string(),
            }
        }
        #[cfg(feature = "geoip")]
        {
            if country_path.is_none() && asn_path.is_none() {
                return Self {
                    country: None,
                    asn: None,
                    status: "disabled".to_string(),
                };
            }
            let mut missing = false;
            let country = country_path.and_then(|p| match maxminddb::Reader::open_readfile(p) {
                Ok(r) => Some(r),
                Err(_) => {
                    missing = true;
                    None
                }
            });
            let asn = asn_path.and_then(|p| match maxminddb::Reader::open_readfile(p) {
                Ok(r) => Some(r),
                Err(_) => {
                    missing = true;
                    None
                }
            });
            let status = if missing && country.is_none() && asn.is_none() {
                "no-mmdb".to_string()
            } else if missing {
                "partial".to_string()
            } else {
                "active".to_string()
            };
            Self {
                country,
                asn,
                status,
            }
        }
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    pub fn lookup(&self, ip: IpAddr) -> (String, String) {
        let canonical = ip.to_canonical();
        if is_local_ip(canonical) {
            return ("local".to_string(), "local".to_string());
        }
        #[cfg(not(feature = "geoip"))]
        {
            ("unknown".to_string(), "unknown".to_string())
        }
        #[cfg(feature = "geoip")]
        {
            let country = self
                .country
                .as_ref()
                .and_then(|reader| {
                    reader
                        .lookup::<maxminddb::geoip2::Country>(canonical)
                        .ok()
                        .and_then(|c| c.country.and_then(|ct| ct.iso_code.map(str::to_string)))
                })
                .unwrap_or_else(|| "unknown".to_string());
            let asn = self
                .asn
                .as_ref()
                .and_then(|reader| {
                    reader
                        .lookup::<maxminddb::geoip2::Asn>(canonical)
                        .ok()
                        .and_then(|a| {
                            match (
                                a.autonomous_system_number,
                                a.autonomous_system_organization,
                            ) {
                                (Some(num), Some(org)) => Some(format!("AS{num} {org}")),
                                (Some(num), None) => Some(format!("AS{num}")),
                                _ => None,
                            }
                        })
                })
                .unwrap_or_else(|| "unknown".to_string());
            (country, asn)
        }
    }
}

fn is_local_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local()
        }
    }
}

fn hash_ip(ip: IpAddr) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    ip.to_canonical().hash(&mut h);
    h.finish()
}

/// Rolling bucket store shared between live nginx tailing and demo generation.
#[derive(Clone, Debug, Default)]
pub struct TrafficRings {
    pub buckets_10s: BTreeMap<i64, TrafficBucket>,
    pub buckets_1m: BTreeMap<i64, TrafficBucket>,
}

impl TrafficRings {
    pub fn record(&mut self, ev: &ParsedAccess) {
        let k10 = ev.ts_s.div_euclid(10) * 10;
        self.buckets_10s
            .entry(k10)
            .or_insert_with(|| TrafficBucket::new(k10))
            .record(ev);
        while self.buckets_10s.len() > 30 {
            if let Some(&oldest) = self.buckets_10s.keys().next() {
                self.buckets_10s.remove(&oldest);
            }
        }

        let k1m = ev.ts_s.div_euclid(60) * 60;
        self.buckets_1m
            .entry(k1m)
            .or_insert_with(|| TrafficBucket::new(k1m))
            .record(ev);
        while self.buckets_1m.len() > 1440 {
            if let Some(&oldest) = self.buckets_1m.keys().next() {
                self.buckets_1m.remove(&oldest);
            }
        }
    }

    pub fn summarize(&self, window: TimeWindow, now_s: i64) -> WindowTrafficSummary {
        match window {
            TimeWindow::M5 => self.summarize_10s(now_s),
            TimeWindow::H1 => self.summarize_1m(now_s, 60, 48),
            TimeWindow::H24 => self.summarize_1m(now_s, 1440, 48),
        }
    }

    fn summarize_10s(&self, now_s: i64) -> WindowTrafficSummary {
        let end_bucket = now_s.div_euclid(10) * 10;
        let start_bucket = end_bucket - 29 * 10;
        let mut out = WindowTrafficSummary::default();
        let mut acc = MapAccumulator::default();
        out.rpm_series = Vec::with_capacity(30);
        out.human_rpm_series = Vec::with_capacity(30);
        out.bot_rpm_series = Vec::with_capacity(30);
        out.forge_rpm_series = Vec::with_capacity(30);
        out.forge_bot_rpm_series = Vec::with_capacity(30);
        out.forge_filtered.rpm_series = Vec::with_capacity(30);
        out.forge_filtered.bot_rpm_series = vec![0.0; 30];

        for i in 0..30 {
            let b_ts = start_bucket + i * 10;
            if let Some(b) = self.buckets_10s.get(&b_ts) {
                accumulate_bucket(b, &mut out, &mut acc);
                out.rpm_series.push((b.total as f64) * 6.0);
                out.human_rpm_series.push((b.human as f64) * 6.0);
                out.bot_rpm_series.push((b.bot as f64) * 6.0);
                out.forge_rpm_series.push((b.forge_total as f64) * 6.0);
                out.forge_bot_rpm_series.push((b.forge_bot as f64) * 6.0);
                out.forge_filtered
                    .rpm_series
                    .push((b.forge_filtered_total as f64) * 6.0);
            } else {
                out.rpm_series.push(0.0);
                out.human_rpm_series.push(0.0);
                out.bot_rpm_series.push(0.0);
                out.forge_rpm_series.push(0.0);
                out.forge_bot_rpm_series.push(0.0);
                out.forge_filtered.rpm_series.push(0.0);
            }
        }

        out.req_per_sec = out.total_requests as f64 / 300.0;
        finalize_summary(&mut out, acc);
        out
    }

    fn summarize_1m(&self, now_s: i64, mins: i64, points: usize) -> WindowTrafficSummary {
        let end_bucket = now_s.div_euclid(60) * 60;
        let start_bucket = end_bucket - (mins - 1) * 60;
        let mut out = WindowTrafficSummary::default();
        let mut acc = MapAccumulator::default();

        let mut raw_total = vec![0u64; mins as usize];
        let mut raw_human = vec![0u64; mins as usize];
        let mut raw_bot = vec![0u64; mins as usize];
        let mut raw_forge = vec![0u64; mins as usize];
        let mut raw_forge_bot = vec![0u64; mins as usize];
        let mut raw_forge_filtered = vec![0u64; mins as usize];

        for (idx, b_ts) in (0..mins).map(|i| (i as usize, start_bucket + i * 60)) {
            if let Some(b) = self.buckets_1m.get(&b_ts) {
                accumulate_bucket(b, &mut out, &mut acc);
                raw_total[idx] = b.total;
                raw_human[idx] = b.human;
                raw_bot[idx] = b.bot;
                raw_forge[idx] = b.forge_total;
                raw_forge_bot[idx] = b.forge_bot;
                raw_forge_filtered[idx] = b.forge_filtered_total;
            }
        }

        out.rpm_series = downsample_rpm(&raw_total, points);
        out.human_rpm_series = downsample_rpm(&raw_human, points);
        out.bot_rpm_series = downsample_rpm(&raw_bot, points);
        out.forge_rpm_series = downsample_rpm(&raw_forge, points);
        out.forge_bot_rpm_series = downsample_rpm(&raw_forge_bot, points);
        out.forge_filtered.rpm_series = downsample_rpm(&raw_forge_filtered, points);
        out.forge_filtered.bot_rpm_series = vec![0.0; points];
        out.req_per_sec = out.total_requests as f64 / ((mins * 60) as f64);
        finalize_summary(&mut out, acc);
        out
    }
}

/// Pre-computed per-window traffic summaries so `TelemetrySource` never clones `TrafficRings`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowSummaries {
    pub m5: WindowTrafficSummary,
    pub h1: WindowTrafficSummary,
    pub h24: WindowTrafficSummary,
}

impl WindowSummaries {
    pub fn from_rings(rings: &TrafficRings, now_s: i64) -> Self {
        Self {
            m5: rings.summarize(TimeWindow::M5, now_s),
            h1: rings.summarize(TimeWindow::H1, now_s),
            h24: rings.summarize(TimeWindow::H24, now_s),
        }
    }

    pub fn get(&self, window: TimeWindow) -> &WindowTrafficSummary {
        match window {
            TimeWindow::M5 => &self.m5,
            TimeWindow::H1 => &self.h1,
            TimeWindow::H24 => &self.h24,
        }
    }

    pub fn apply_forge_raw(&mut self, raw: &Self) {
        self.m5.apply_forge_raw(&raw.m5);
        self.h1.apply_forge_raw(&raw.h1);
        self.h24.apply_forge_raw(&raw.h24);
    }

    pub fn apply_forge_passed(&mut self, passed: &Self) {
        self.m5.apply_forge_passed(&passed.m5);
        self.h1.apply_forge_passed(&passed.h1);
        self.h24.apply_forge_passed(&passed.h24);
    }
}

#[derive(Default)]
struct MapAccumulator {
    ips: HashSet<u64>,
    ip_overflow: bool,
    vhosts: HashMap<String, u64>,
    top_paths: HashMap<String, u64>,
    error_paths: HashMap<String, u64>,
    countries: HashMap<String, u64>,
    asns: HashMap<String, u64>,
    referers: HashMap<String, u64>,
    forge_repos: HashMap<String, u64>,
    forge_routes: HashMap<String, u64>,
    forge_filtered_repos: HashMap<String, u64>,
    forge_filtered_routes: HashMap<String, u64>,
}

fn accumulate_bucket(b: &TrafficBucket, out: &mut WindowTrafficSummary, acc: &mut MapAccumulator) {
    out.total_requests = out.total_requests.saturating_add(b.total);
    out.human_requests = out.human_requests.saturating_add(b.human);
    out.bot_requests = out.bot_requests.saturating_add(b.bot);
    out.s2xx = out.s2xx.saturating_add(b.s2xx);
    out.s3xx = out.s3xx.saturating_add(b.s3xx);
    out.s4xx = out.s4xx.saturating_add(b.s4xx);
    out.s5xx = out.s5xx.saturating_add(b.s5xx);
    out.bytes = out.bytes.saturating_add(b.bytes);
    out.forge_total = out.forge_total.saturating_add(b.forge_total);
    out.forge_bot = out.forge_bot.saturating_add(b.forge_bot);
    out.forge_git = out.forge_git.saturating_add(b.forge_git);
    out.forge_web_api = out.forge_web_api.saturating_add(b.forge_web_api);
    out.forge_filtered.total = out
        .forge_filtered
        .total
        .saturating_add(b.forge_filtered_total);
    out.forge_filtered.git = out.forge_filtered.git.saturating_add(b.forge_filtered_git);
    out.forge_filtered.web_api = out
        .forge_filtered
        .web_api
        .saturating_add(b.forge_filtered_web_api);

    if b.ip_overflow {
        acc.ip_overflow = true;
    }
    for &h in &b.ip_hashes {
        if acc.ips.len() < 4096 {
            acc.ips.insert(h);
        } else {
            acc.ip_overflow = true;
            break;
        }
    }

    b.vhosts.merge_into(&mut acc.vhosts);
    b.top_paths.merge_into(&mut acc.top_paths);
    b.error_paths.merge_into(&mut acc.error_paths);
    b.countries.merge_into(&mut acc.countries);
    b.asns.merge_into(&mut acc.asns);
    b.referers.merge_into(&mut acc.referers);
    b.forge_repos.merge_into(&mut acc.forge_repos);
    b.forge_routes.merge_into(&mut acc.forge_routes);
    b.forge_filtered_repos
        .merge_into(&mut acc.forge_filtered_repos);
    b.forge_filtered_routes
        .merge_into(&mut acc.forge_filtered_routes);
}

fn finalize_summary(out: &mut WindowTrafficSummary, acc: MapAccumulator) {
    out.unique_ips = acc.ips.len();
    out.unique_ips_overflow = acc.ip_overflow;

    let (current_rpm, peak_rpm, baseline_rpm, is_spike, spike_label) =
        detect_spike(&out.rpm_series);
    out.current_rpm = current_rpm;
    out.peak_rpm = peak_rpm;
    out.baseline_rpm = baseline_rpm;
    out.is_spike = is_spike;
    out.spike_label = spike_label;

    let total = out.total_requests;
    out.top_paths = top_kv_share(&acc.top_paths, total, 8);
    out.top_referers = top_kv_share(&acc.referers, total, 8);
    out.error_paths = top_kv(&acc.error_paths, 8);
    out.vhosts = top_kv_share(&acc.vhosts, total, 8);

    out.countries = top_kv(&acc.countries, 8);
    out.countries_bars = top_kv_bars(&acc.countries, total, 8);
    out.country_series = top_counts(&acc.countries, 8);
    out.asns = top_kv(&acc.asns, 8);
    out.asns_bars = top_kv_bars(&acc.asns, total, 8);
    out.referers = top_kv(&acc.referers, 8);
    out.referers_bars = top_kv_bars(&acc.referers, total, 8);

    out.unique_country_count = acc.countries.len();
    out.unique_asn_count = acc.asns.len();
    let cloud_reqs: u64 = acc
        .asns
        .iter()
        .filter(|(k, _)| is_cloud_or_crawler_asn(k))
        .map(|(_, v)| *v)
        .sum();
    out.cloud_share_pct = if total == 0 {
        0.0
    } else {
        (cloud_reqs as f64) * 100.0 / (total as f64)
    };

    out.forge_repos = top_kv_share(&acc.forge_repos, out.forge_total, 8);
    out.forge_routes = top_kv(&acc.forge_routes, 8);
    out.forge_filtered.repos =
        top_kv_share(&acc.forge_filtered_repos, out.forge_filtered.total, 8);
    out.forge_filtered.routes = top_kv(&acc.forge_filtered_routes, 8);
}

/// Compares recent tail buckets against earlier baseline buckets to detect traffic spikes.
pub fn detect_spike(series: &[f64]) -> (f64, f64, f64, bool, String) {
    if series.is_empty() {
        return (0.0, 0.0, 0.0, false, "steady".to_string());
    }
    let peak = series.iter().copied().fold(0.0_f64, f64::max);
    let n = series.len();
    let tail_len = (n / 4).clamp(3, 8).min(n);
    let split = n.saturating_sub(tail_len);

    // Recent RPM: average of the last 3 buckets (or fewer if series is tiny)
    let recent_n = 3.min(n);
    let recent_avg =
        series[n - recent_n..].iter().sum::<f64>() / (recent_n as f64);

    let baseline = if split > 0 {
        let base_slice = &series[..split];
        base_slice.iter().sum::<f64>() / (base_slice.len() as f64)
    } else {
        recent_avg
    };

    // Smooth noise floor so sparse baseline buckets never suffer a cliff drop and
    // spike status is evaluated directly against the displayed `recent_avg`.
    let effective_baseline = baseline.max(0.5);
    let is_spike = recent_avg >= 24.0 && recent_avg >= effective_baseline * 1.75;

    let pct_delta = if recent_avg > 0.0 {
        (((recent_avg - effective_baseline) / effective_baseline) * 100.0).round() as i64
    } else {
        0
    };

    let label = if is_spike {
        format!("SPIKE +{}%", pct_delta.max(75))
    } else if recent_avg >= 12.0 && recent_avg >= effective_baseline * 1.25 {
        format!("rising +{}%", pct_delta.max(25))
    } else {
        "steady".to_string()
    };

    (recent_avg, peak, baseline, is_spike, label)
}

pub fn format_share_bar(count: u64, total: u64) -> String {
    let pct = if total == 0 {
        0.0
    } else {
        (count as f64 * 100.0 / total as f64).clamp(0.0, 100.0)
    };
    format!("{pct:.0}% · {count}")
}

fn is_cloud_or_crawler_asn(asn: &str) -> bool {
    let lower = asn.to_ascii_lowercase();
    [
        "amazon",
        "aws",
        "alibaba",
        "aliyun",
        "digitalocean",
        "hetzner",
        "ovh",
        "google cloud",
        "google",
        "microsoft",
        "azure",
        "cloudflare",
        "oracle",
        "vultr",
        "linode",
        "tencent",
        "huawei",
        "bytedance",
        "akamai",
        "fastly",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

fn downsample_rpm(raw_per_min: &[u64], points: usize) -> Vec<f64> {
    if points == 0 || raw_per_min.is_empty() {
        return Vec::new();
    }
    let n = raw_per_min.len();
    let mut series = Vec::with_capacity(points);
    for i in 0..points {
        let lo = (i * n) / points;
        let hi = (((i + 1) * n) / points).max(lo + 1).min(n);
        let sum: u64 = raw_per_min[lo..hi].iter().sum();
        let count = (hi - lo) as f64;
        series.push(sum as f64 / count);
    }
    series
}

fn sorted_items(map: &HashMap<String, u64>, limit: usize) -> Vec<(String, u64)> {
    let mut items: Vec<(&String, &u64)> = map.iter().collect();
    items.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    items
        .into_iter()
        .take(limit)
        .map(|(k, v)| (k.clone(), *v))
        .collect()
}

fn top_counts(map: &HashMap<String, u64>, limit: usize) -> Vec<f64> {
    sorted_items(map, limit)
        .into_iter()
        .map(|(_, v)| v as f64)
        .collect()
}

fn top_kv(map: &HashMap<String, u64>, limit: usize) -> Vec<KVRow> {
    sorted_items(map, limit)
        .into_iter()
        .map(|(k, v)| KVRow {
            key: k.clone(),
            label: k,
            value: v.to_string(),
        })
        .collect()
}

fn top_kv_share(map: &HashMap<String, u64>, total: u64, limit: usize) -> Vec<KVRow> {
    sorted_items(map, limit)
        .into_iter()
        .map(|(k, v)| {
            let pct = if total == 0 {
                0.0
            } else {
                (v as f64) * 100.0 / (total as f64)
            };
            KVRow {
                key: k.clone(),
                label: k,
                value: format!("{v} ({pct:.0}%)"),
            }
        })
        .collect()
}

fn top_kv_bars(map: &HashMap<String, u64>, total: u64, limit: usize) -> Vec<KVRow> {
    sorted_items(map, limit)
        .into_iter()
        .map(|(k, v)| KVRow {
            key: k.clone(),
            label: k,
            value: format_share_bar(v, total),
        })
        .collect()
}

pub struct NginxTailer {
    path: PathBuf,
    geoip: GeoIpLookup,
    assume_all_forge: bool,
    last_id: Option<(u64, u64)>,
    offset: u64,
    discarding_oversized_line: bool,
    pub rings: TrafficRings,
    pub lines_parsed: u64,
    pub lines_skipped: u64,
}

impl NginxTailer {
    pub fn new(path: PathBuf, geoip: GeoIpLookup) -> Self {
        Self {
            path,
            geoip,
            assume_all_forge: false,
            last_id: None,
            offset: 0,
            discarding_oversized_line: false,
            rings: TrafficRings::default(),
            lines_parsed: 0,
            lines_skipped: 0,
        }
    }

    pub fn new_forge_passed(path: PathBuf) -> Self {
        Self {
            path,
            geoip: GeoIpLookup::open(None, None),
            assume_all_forge: true,
            last_id: None,
            offset: 0,
            discarding_oversized_line: false,
            rings: TrafficRings::default(),
            lines_parsed: 0,
            lines_skipped: 0,
        }
    }

    pub fn geoip_status(&self) -> &str {
        self.geoip.status()
    }

    /// Reads newly appended complete lines from the nginx log, handling inode rotation and
    /// truncation without wiping existing rolling ring buffers.
    pub fn poll(&mut self) -> Result<usize, String> {
        let mut file =
            File::open(&self.path).map_err(|e| format!("open {}: {e}", self.path.display()))?;
        let meta = file
            .metadata()
            .map_err(|e| format!("stat {}: {e}", self.path.display()))?;
        let id = file_identity(&meta);
        let len = meta.len();

        let rotated = self.last_id.is_some_and(|prev| prev != id);
        let truncated = self.last_id.is_some() && len < self.offset;
        if self.last_id.is_none() || rotated || truncated {
            self.last_id = Some(id);
            self.discarding_oversized_line = false;
            if len > STARTUP_TAIL_BYTES {
                let start = len - STARTUP_TAIL_BYTES;
                file.seek(SeekFrom::Start(start))
                    .map_err(|e| format!("seek {}: {e}", self.path.display()))?;
                let mut reader = BufReader::new(&mut file);
                let mut discard = Vec::new();
                let skipped = reader
                    .read_until(b'\n', &mut discard)
                    .map_err(|e| format!("read {}: {e}", self.path.display()))?;
                self.offset = start + skipped as u64;
            } else {
                self.offset = 0;
            }
        }

        file.seek(SeekFrom::Start(self.offset))
            .map_err(|e| format!("seek {}: {e}", self.path.display()))?;

        let mut buf = Vec::new();
        file.take(MAX_READ_BYTES_PER_TICK)
            .read_to_end(&mut buf)
            .map_err(|e| format!("read {}: {e}", self.path.display()))?;

        let Some(last_nl) = buf.iter().rposition(|&b| b == b'\n') else {
            if (buf.len() as u64) >= MAX_READ_BYTES_PER_TICK {
                self.offset = self.offset.saturating_add(buf.len() as u64);
                if !self.discarding_oversized_line {
                    self.lines_skipped = self.lines_skipped.saturating_add(1);
                    self.discarding_oversized_line = true;
                }
            }
            return Ok(0);
        };
        let complete = &buf[..=last_nl];
        let mut consumed_bytes = 0usize;
        let mut count = 0usize;

        for slice in complete.split_inclusive(|&b| b == b'\n') {
            if count >= MAX_LINES_PER_TICK {
                break;
            }
            consumed_bytes += slice.len();
            if self.discarding_oversized_line {
                self.discarding_oversized_line = false;
                continue;
            }
            count += 1;
            let line = String::from_utf8_lossy(slice);
            let trimmed = line.trim_end_matches(['\r', '\n']);
            if trimmed.is_empty() {
                continue;
            }
            if let Some(mut ev) = parse_nginx_line(trimmed, &self.geoip) {
                if self.assume_all_forge
                    && ev.forge_route.is_none()
                    && !is_anubis_internal_path(&ev.path)
                {
                    ev.forge_route = classify_forge_route("forge.gamecult.org", &ev.path);
                    ev.forge_repo = classify_forge_repo("forge.gamecult.org", &ev.path);
                    ev.forge_kind = ev
                        .forge_route
                        .as_ref()
                        .map(|_| classify_forge_kind(&ev.path, &ev.user_agent));
                }
                self.rings.record(&ev);
                self.lines_parsed = self.lines_parsed.saturating_add(1);
            } else {
                self.lines_skipped = self.lines_skipped.saturating_add(1);
            }
        }

        self.offset = self.offset.saturating_add(consumed_bytes as u64);
        Ok(count)
    }
}

#[cfg(unix)]
fn file_identity(meta: &std::fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

#[cfg(not(unix))]
fn file_identity(_meta: &std::fs::Metadata) -> (u64, u64) {
    (0, 0)
}

/// Parses one line of either standard nginx `combined` OR leading-`$host` combined log format.
pub fn parse_nginx_line(line: &str, geoip: &GeoIpLookup) -> Option<ParsedAccess> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (tok0, rest0) = split_ws_token(trimmed)?;
    let (vhost, ip, rest_after_ip) = if let Ok(ip) = tok0.parse::<IpAddr>() {
        ("(default)".to_string(), ip, rest0)
    } else {
        let (tok1, rest1) = split_ws_token(rest0)?;
        let ip = tok1.parse::<IpAddr>().ok()?;
        let vhost = normalize_vhost(tok0);
        (vhost, ip, rest1)
    };

    let open_bracket = rest_after_ip.find('[')?;
    let after_open = &rest_after_ip[open_bracket + 1..];
    let close_bracket = after_open.find(']')?;
    let time_str = &after_open[..close_bracket];
    let ts_s = DateTime::parse_from_str(time_str, "%d/%b/%Y:%H:%M:%S %z")
        .ok()?
        .timestamp();

    let after_time = after_open[close_bracket + 1..].trim_start();
    let (request, after_req) = parse_quoted(after_time)?;
    let (status_tok, after_status) = split_ws_token(after_req.trim_start())?;
    let status: u16 = status_tok.parse().ok()?;
    let (bytes_tok, after_bytes) = split_ws_token(after_status.trim_start())?;
    let bytes: u64 = if bytes_tok == "-" {
        0
    } else {
        bytes_tok.parse().unwrap_or(0)
    };

    let (referer, after_ref) = if let Some((raw_ref, rest)) = parse_quoted(after_bytes.trim_start())
    {
        (normalize_referer(raw_ref), rest)
    } else {
        ("(direct)".to_string(), after_bytes)
    };

    let user_agent = if let Some((raw_ua, _)) = parse_quoted(after_ref.trim_start()) {
        raw_ua.to_string()
    } else {
        String::new()
    };
    let is_bot = is_bot_ua(&user_agent);

    let mut req_parts = request.split_whitespace();
    let method = req_parts.next().unwrap_or("-").to_string();
    let raw_target = req_parts.next().unwrap_or("/");
    let path = raw_target.split('?').next().unwrap_or(raw_target).to_string();
    let hit_path = normalize_hit_path(&vhost, &path);

    let forge_route = classify_forge_route(&vhost, &path);
    let forge_repo = classify_forge_repo(&vhost, &path);
    let forge_kind = forge_route
        .as_ref()
        .map(|_| classify_forge_kind(&path, &user_agent));
    let (country, asn) = geoip.lookup(ip);

    Some(ParsedAccess {
        vhost,
        ip,
        ts_s,
        method,
        path,
        hit_path,
        status,
        bytes,
        referer,
        user_agent,
        is_bot,
        country,
        asn,
        forge_route,
        forge_repo,
        forge_kind,
    })
}

/// Classifies known crawlers, scrapers, and automated HTTP clients from User-Agent.
pub fn is_bot_ua(ua: &str) -> bool {
    let trimmed = ua.trim();
    if trimmed.is_empty() || trimmed == "-" {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    // Genuine git CLI traffic is counted under git ops, not scraper bots.
    if lower.starts_with("git/") {
        return false;
    }
    if lower == "curl" || lower.starts_with("curl/") {
        return true;
    }
    const BOT_TOKENS: [&str; 17] = [
        "claudebot",
        "gptbot",
        "bytespider",
        "ahrefsbot",
        "semrushbot",
        "googlebot",
        "bingbot",
        "applebot",
        "python-",
        "go-http-client",
        "headlesschrome",
        "scrapy",
        "bot",
        "crawler",
        "spider",
        "wget/",
        "anthropic-ai",
    ];
    BOT_TOKENS.iter().any(|tok| lower.contains(tok))
}

/// Normalizes `vhost/path` by stripping query strings and collapsing 40-hex commit hashes to `:sha`.
pub fn normalize_hit_path(vhost: &str, path: &str) -> String {
    let no_query = path.split('?').next().unwrap_or(path);
    let mut normalized = String::with_capacity(no_query.len() + vhost.len() + 2);
    if !vhost.is_empty() && vhost != "(default)" {
        normalized.push_str(vhost);
    }
    if no_query.is_empty() || no_query == "/" {
        normalized.push('/');
    } else {
        for seg in no_query.split('/') {
            if seg.is_empty() {
                continue;
            }
            normalized.push('/');
            if is_commit_sha(seg) {
                normalized.push_str(":sha");
            } else {
                normalized.push_str(seg);
            }
        }
        if normalized.is_empty() || normalized == vhost {
            normalized.push('/');
        }
    }
    truncate_str(&normalized, 64)
}

fn is_commit_sha(seg: &str) -> bool {
    seg.len() == 40 && seg.bytes().all(|b| b.is_ascii_hexdigit())
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn split_ws_token(s: &str) -> Option<(&str, &str)> {
    let s = s.trim_start();
    if s.is_empty() {
        return None;
    }
    match s.find(char::is_whitespace) {
        Some(idx) => Some((&s[..idx], &s[idx..])),
        None => Some((s, "")),
    }
}

fn parse_quoted(s: &str) -> Option<(&str, &str)> {
    let rest = s.strip_prefix('"')?;
    let mut escaped = false;
    for (idx, ch) in rest.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' {
            return Some((&rest[..idx], &rest[idx + 1..]));
        }
    }
    None
}

fn normalize_vhost(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    let normalized = if let Some(after_open) = lower.strip_prefix('[') {
        if let Some(close) = after_open.find(']') {
            &after_open[..close]
        } else {
            lower.as_str()
        }
    } else if let Some((host, port)) = lower.rsplit_once(':') {
        if !host.contains(':') && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) {
            host
        } else {
            lower.as_str()
        }
    } else {
        lower.as_str()
    };
    truncate_str(normalized, 64)
}

/// Normalizes HTTP referer while preserving subreddit sections (`reddit.com/r/rust`).
pub fn normalize_referer(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "-" {
        return "(direct)".to_string();
    }
    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    let before_qf = without_scheme
        .split(['?', '#'])
        .next()
        .unwrap_or(without_scheme);
    let (host_port, rest_path) = match before_qf.find('/') {
        Some(idx) => (&before_qf[..idx], &before_qf[idx..]),
        None => (before_qf, ""),
    };
    let mut host = normalize_vhost(host_port);
    if host.is_empty() {
        return "(direct)".to_string();
    }
    if let Some(stripped) = host.strip_prefix("www.") {
        host = stripped.to_string();
    }
    if host == "old.reddit.com" || host == "new.reddit.com" || host == "m.reddit.com" {
        host = "reddit.com".to_string();
    }
    if host == "reddit.com" {
        let mut segs = rest_path.split('/').filter(|s| !s.is_empty());
        if let (Some("r"), Some(sub)) = (segs.next(), segs.next()) {
            return truncate_str(&format!("reddit.com/r/{}", sub.to_ascii_lowercase()), 64);
        }
    }
    truncate_str(&host, 64)
}

pub fn is_anubis_internal_path(path: &str) -> bool {
    let no_query = path.split('?').next().unwrap_or(path);
    no_query.contains("/.within.website/") || no_query.ends_with("/.within.website")
}

fn forge_subpath<'a>(vhost: &str, path: &'a str) -> Option<&'a str> {
    if is_anubis_internal_path(path) {
        return None;
    }
    if vhost == "eureka.gamecult.org"
        || vhost == "forge.gamecult.org"
        || vhost == "git.erycina.org"
        || vhost == "(default)"
    {
        if path == "/forge" {
            Some("/")
        } else if let Some(sub) = path.strip_prefix("/forge/") {
            Some(sub)
        } else if vhost == "forge.gamecult.org" || vhost == "git.erycina.org" {
            Some(path)
        } else {
            None
        }
    } else {
        None
    }
}

fn classify_forge_route(vhost: &str, path: &str) -> Option<String> {
    let sub = forge_subpath(vhost, path)?;
    let mut segs = sub.split('/').filter(|s| !s.is_empty());
    let first = segs.next().unwrap_or("");
    let second = segs.next();
    let route = match (first, second) {
        ("", _) => "/forge/".to_string(),
        (a, Some(b)) => format!("/forge/{a}/{b}"),
        (a, None) => format!("/forge/{a}"),
    };
    Some(route.chars().take(48).collect())
}

pub fn classify_forge_repo(vhost: &str, path: &str) -> Option<String> {
    let sub = forge_subpath(vhost, path)?;
    let mut segs = sub.split('/').filter(|s| !s.is_empty());
    let org = segs.next()?;
    let repo = segs.next()?;
    const RESERVED: [&str; 12] = [
        "api", "assets", "avatars", "user", "login", "explore", "org", "admin", "repo", "-",
        "metrics", "swagger",
    ];
    if RESERVED.contains(&org.to_ascii_lowercase().as_str()) {
        return None;
    }
    let clean_repo = repo.strip_suffix(".git").unwrap_or(repo);
    if clean_repo.is_empty() {
        return None;
    }
    Some(truncate_str(&format!("{org}/{clean_repo}"), 64))
}

fn classify_forge_kind(path: &str, ua: &str) -> ForgeKind {
    let lower_path = path.to_ascii_lowercase();
    let lower_ua = ua.to_ascii_lowercase();
    if lower_ua.starts_with("git/")
        || lower_path.contains("/info/refs")
        || lower_path.contains("/git-upload-pack")
        || lower_path.contains("/git-receive-pack")
        || lower_path.ends_with(".git")
    {
        ForgeKind::Git
    } else if lower_path.starts_with("/forge/api/") || lower_path.starts_with("/api/") {
        ForgeKind::Api
    } else {
        ForgeKind::Web
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "ygg-nginx-test-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn nginx_log_parser_and_logrotate() {
        let dir = temp_dir("rot");
        let log_path = dir.join("access.log");
        let geoip = GeoIpLookup::open(None, None);

        let line1 = "203.0.113.9 - - [28/Dec/2026:20:00:00 +0000] \"GET /index.html HTTP/1.1\" 200 512 \"https://example.org/foo\" \"Mozilla/5.0\"\n";
        let line2 = "eureka.gamecult.org 2001:db8::42 - - [28/Dec/2026:20:00:10 +0000] \"GET /forge/GameCult/Eve/pulls?state=open HTTP/2.0\" 301 - \"-\" \"git/2.43\"\n";
        let line3 = "erycina.org 10.77.0.5 - - [28/Dec/2026:20:00:12 +0000] \"GET /missing HTTP/1.1\" 404 64 \"-\" \"curl/8.5\"\n";
        let line4 = "erycina.org 192.168.1.9 - - [28/Dec/2026:20:00:14 +0000] \"POST /err HTTP/1.1\" 502 32 \"http://news.ycombinator.com/item\" \"ClaudeBot/1.0\"\n";
        let partial = "erycina.org 10.77.0.5 - - [28/Dec/2026:20:00:20 +0000] \"GET /live";

        {
            let mut f = File::options()
                .create_new(true)
                .write(true)
                .open(&log_path)
                .unwrap();
            f.write_all(line1.as_bytes()).unwrap();
            f.write_all(line2.as_bytes()).unwrap();
            f.write_all(line3.as_bytes()).unwrap();
            f.write_all(line4.as_bytes()).unwrap();
            f.write_all(partial.as_bytes()).unwrap();
        }

        let mut tailer = NginxTailer::new(log_path.clone(), geoip);
        assert_eq!(tailer.geoip_status(), "disabled");
        let read1 = tailer.poll().unwrap();
        assert_eq!(read1, 4);
        assert_eq!(tailer.lines_parsed, 4);

        let now_s = DateTime::parse_from_str("28/Dec/2026:20:00:30 +0000", "%d/%b/%Y:%H:%M:%S %z")
            .unwrap()
            .timestamp();
        let sum = tailer.rings.summarize(TimeWindow::M5, now_s);
        assert_eq!(sum.total_requests, 4);
        assert_eq!(sum.human_requests, 2);
        assert_eq!(sum.bot_requests, 2);
        assert_eq!(sum.unique_ips, 4);
        assert_eq!(sum.s2xx, 1);
        assert_eq!(sum.s3xx, 1);
        assert_eq!(sum.s4xx, 1);
        assert_eq!(sum.s5xx, 1);
        assert_eq!(sum.bytes, 512 + 64 + 32);
        assert!((sum.req_per_sec - (4.0 / 300.0)).abs() < 1e-6);
        assert_eq!(sum.rpm_series.len(), 30);
        assert_eq!(sum.human_rpm_series.len(), 30);
        assert_eq!(sum.bot_rpm_series.len(), 30);
        assert_eq!(sum.forge_rpm_series.len(), 30);
        assert!(sum.rpm_series.iter().any(|&v| v == 18.0));
        assert!(sum.rpm_series.iter().any(|&v| v == 6.0));
        assert!(sum.forge_rpm_series.iter().any(|&v| v == 6.0));
        assert_eq!(sum.forge_total, 1);
        assert_eq!(sum.forge_git, 1);
        assert_eq!(sum.forge_repos[0].label, "GameCult/Eve");
        assert_eq!(sum.forge_routes[0].label, "/forge/GameCult/Eve");
        assert!(sum.vhosts.iter().any(|r| r.label == "(default)"));
        assert!(sum.vhosts.iter().any(|r| r.label == "eureka.gamecult.org"));
        assert!(sum.referers.iter().any(|r| r.label == "example.org"));
        assert!(sum.referers.iter().any(|r| r.label == "(direct)" && r.value == "2"));
        assert!(sum.countries.iter().any(|r| r.label == "local" && r.value == "2"));
        assert!(sum.countries.iter().any(|r| r.label == "unknown" && r.value == "2"));
        assert_eq!(sum.error_paths.len(), 2);

        // Finish partial line
        {
            let mut f = File::options().append(true).open(&log_path).unwrap();
            f.write_all(b" HTTP/1.1\" 200 100 \"-\" \"curl\"\n").unwrap();
        }
        let read2 = tailer.poll().unwrap();
        assert_eq!(read2, 1);
        assert_eq!(tailer.lines_parsed, 5);

        // Simulate logrotate
        let rotated_path = dir.join("access.log.1");
        std::fs::rename(&log_path, &rotated_path).unwrap();
        std::fs::write(
            &log_path,
            "rtd.gamecult.org 198.51.100.7 - - [28/Dec/2026:20:00:25 +0000] \"POST /join HTTP/1.1\" 201 64 \"-\" \"rtd\"\n",
        )
        .unwrap();

        let read3 = tailer.poll().unwrap();
        assert_eq!(read3, 1);
        assert_eq!(tailer.lines_parsed, 6);
        let sum2 = tailer.rings.summarize(TimeWindow::M5, now_s);
        assert_eq!(sum2.total_requests, 6, "rolling buckets must survive rotation");

        // Simulate copytruncate
        std::fs::write(
            &log_path,
            "a 1.2.3.4 - - [28/Dec/2026:20:00:29 +0000] \"GET /\" 200 1 \"-\" \"x\"\n",
        )
        .unwrap();
        let read4 = tailer.poll().unwrap();
        assert_eq!(read4, 1);
        assert_eq!(tailer.lines_parsed, 7);

        let sum_1h = tailer.rings.summarize(TimeWindow::H1, now_s);
        assert_eq!(sum_1h.total_requests, 7);
        assert_eq!(sum_1h.rpm_series.len(), 48);
        assert!((sum_1h.req_per_sec - (7.0 / 3600.0)).abs() < 1e-6);
        let sum_24h = tailer.rings.summarize(TimeWindow::H24, now_s);
        assert_eq!(sum_24h.total_requests, 7);
        assert_eq!(sum_24h.rpm_series.len(), 48);
        assert!((sum_24h.req_per_sec - (7.0 / 86400.0)).abs() < 1e-6);

        let mut bucket = TrafficBucket::new(now_s);
        let mut bucket2 = TrafficBucket::new(now_s + 10);
        let base_ev = ParsedAccess {
            vhost: String::new(),
            ip: "203.0.113.1".parse().unwrap(),
            ts_s: now_s,
            method: "GET".into(),
            path: "/".into(),
            hit_path: "/".into(),
            status: 200,
            bytes: 10,
            referer: "(direct)".into(),
            user_agent: "Mozilla/5.0".into(),
            is_bot: false,
            country: "US".into(),
            asn: "AS1".into(),
            forge_route: None,
            forge_repo: None,
            forge_kind: None,
        };
        for i in 0..200 {
            let mut ev = base_ev.clone();
            ev.vhost = format!("host-{i}.example.org");
            bucket.record(&ev);
        }
        assert_eq!(bucket.vhosts.len(), MAX_BUCKET_KEYS);
        assert!(bucket.vhosts.get("(other)") > 0);
        assert_eq!(bucket.vhosts.get("never-seen.example.org"), 0);

        let mut ev_sum = base_ev.clone();
        ev_sum.vhost = "host-0.example.org".to_string();
        bucket2.record(&ev_sum);
        let mut merged = HashMap::new();
        bucket.vhosts.merge_into(&mut merged);
        bucket2.vhosts.merge_into(&mut merged);
        assert_eq!(merged.get("host-0.example.org").copied(), Some(2));

        let mut ring = TrafficRings::default();
        for i in 0..35 {
            let mut ev = base_ev.clone();
            ev.vhost = "erycina.org".to_string();
            ev.ts_s = now_s + i * 10;
            ring.record(&ev);
        }
        assert_eq!(ring.buckets_10s.len(), 30);

        assert!(is_local_ip("127.0.0.1".parse().unwrap()));
        assert!(is_local_ip("10.77.0.1".parse().unwrap()));
        assert!(is_local_ip("::1".parse().unwrap()));
        assert!(is_local_ip("fd00::1".parse().unwrap()));
        assert!(!is_local_ip("8.8.8.8".parse().unwrap()));
        assert!(!is_local_ip("2001:db8::1".parse().unwrap()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nginx_spike_bots_sha_and_subreddit_referer() {
        let geoip = GeoIpLookup::open(None, None);
        let sha_line = "eureka.gamecult.org 203.0.113.55 - - [28/Dec/2026:20:00:05 +0000] \"GET /forge/GameCult/Aetheria/src/commit/0123456789abcdef0123456789abcdef01234567?raw=1 HTTP/2.0\" 200 4096 \"https://www.reddit.com/r/rust/comments/abc123/foo\" \"ClaudeBot/1.0\"\n";
        let ev = parse_nginx_line(sha_line, &geoip).expect("parse sha line");
        assert!(ev.is_bot);
        assert_eq!(ev.referer, "reddit.com/r/rust");
        assert_eq!(ev.forge_repo.as_deref(), Some("GameCult/Aetheria"));
        assert!(ev.hit_path.contains(":sha"));
        assert!(!ev.hit_path.contains("0123456789abcdef"));

        assert_eq!(
            normalize_referer("https://old.reddit.com/r/GameDev/comments/xyz"),
            "reddit.com/r/gamedev"
        );
        assert!(is_bot_ua("Mozilla/5.0 (compatible; GPTBot/1.2)"));
        assert!(is_bot_ua("Bytespider"));
        assert!(is_bot_ua("python-requests/2.31"));
        assert!(is_bot_ua("Go-http-client/1.1"));
        assert!(!is_bot_ua("Mozilla/5.0 (Windows NT 10.0; Win64; x64) Firefox/132.0"));
        assert!(!is_bot_ua("git/2.43.0"));

        // Spike detection: flat baseline 30 rpm -> recent jump to 150 rpm => SPIKE
        let mut series = vec![30.0; 22];
        series.extend([120.0, 140.0, 150.0, 160.0, 155.0, 150.0, 150.0, 150.0]);
        let (cur, peak, base, is_spike, label) = detect_spike(&series);
        assert!(is_spike, "expected spike, got {label}");
        assert!(label.starts_with("SPIKE +"));
        assert!(cur > base * 3.0);
        assert_eq!(peak, 160.0);

        // Steady series -> not a spike
        let steady = vec![42.0; 30];
        let (_, _, _, s_flag, s_label) = detect_spike(&steady);
        assert!(!s_flag);
        assert_eq!(s_label, "steady");

        // Share bar formatting
        let bar = format_share_bar(50, 100);
        assert_eq!(bar, "50% · 50");
        assert_eq!(format_share_bar(3, 0), "0% · 3");
    }

    #[test]
    fn nginx_ipv6_vhost_slashless_referer_and_oversized_line() {
        let geoip = GeoIpLookup::open(None, None);

        let ipv6_port = "[2001:db8::1]:443 203.0.113.10 - - [28/Dec/2026:20:00:00 +0000] \"GET / HTTP/1.1\" 200 128 \"https://example.com?a=1&secret=xyz\" \"curl\"";
        let ev1 = parse_nginx_line(ipv6_port, &geoip).expect("ipv6 with port");
        assert_eq!(ev1.vhost, "2001:db8::1");
        assert_eq!(ev1.referer, "example.com");

        let ipv6_bare = "[2001:DB8::2] 203.0.113.11 - - [28/Dec/2026:20:00:01 +0000] \"GET / HTTP/1.1\" 200 64 \"https://example.com:8443?q=secret\" \"curl\"";
        let ev2 = parse_nginx_line(ipv6_bare, &geoip).expect("bare bracketed ipv6");
        assert_eq!(ev2.vhost, "2001:db8::2");
        assert_eq!(ev2.referer, "example.com");

        let frag_ref = "erycina.org:443 203.0.113.12 - - [28/Dec/2026:20:00:02 +0000] \"GET / HTTP/1.1\" 200 64 \"https://[2001:db8::3]:8443#top\" \"curl\"";
        let ev3 = parse_nginx_line(frag_ref, &geoip).expect("fragment + ipv6 referer");
        assert_eq!(ev3.vhost, "erycina.org");
        assert_eq!(ev3.referer, "2001:db8::3");

        let dir = temp_dir("oversized");
        let log_path = dir.join("access.log");
        std::fs::write(&log_path, "").unwrap();

        let mut tailer = NginxTailer::new(log_path.clone(), GeoIpLookup::open(None, None));
        assert_eq!(tailer.poll().unwrap(), 0);

        {
            let mut f = File::options().append(true).open(&log_path).unwrap();
            let chunk = vec![b'A'; 1024 * 1024];
            for _ in 0..17 {
                f.write_all(&chunk).unwrap();
            }
            f.write_all(b"\n").unwrap();
            f.write_all(b"erycina.org 203.0.113.5 - - [28/Dec/2026:20:00:10 +0000] \"GET /ok HTTP/1.1\" 200 42 \"-\" \"curl\"\n").unwrap();
        }

        assert_eq!(tailer.poll().unwrap(), 0);
        assert_eq!(tailer.offset, MAX_READ_BYTES_PER_TICK);
        assert_eq!(tailer.lines_skipped, 1);

        assert_eq!(tailer.poll().unwrap(), 1);
        assert_eq!(tailer.lines_skipped, 1);
        assert_eq!(tailer.lines_parsed, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_combined_forge_traffic_and_segment_boundaries() {
        let geoip = GeoIpLookup::open(None, None);
        let live_combined = r#"47.82.14.96 - - [29/Dec/2026:02:21:10 +0000] "GET /forge/GameCult/Aetheria/src/commit/78c6c78e60e896ce46bce1a2f8e2f2ebddef4edc/tests/Aetheria.Shared.Tests/ShipFixture.cs HTTP/1.1" 200 15907 "-" "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/152.0.0.0 Safari/537.36""#;
        let ev = parse_nginx_line(live_combined, &geoip).expect("parse live combined line");
        assert_eq!(ev.vhost, "(default)");
        assert_eq!(ev.forge_route.as_deref(), Some("/forge/GameCult/Aetheria"));
        assert_eq!(ev.forge_repo.as_deref(), Some("GameCult/Aetheria"));
        assert_eq!(ev.forge_kind, Some(ForgeKind::Web));
        assert!(ev.hit_path.contains(":sha"));

        let root_forge = r#"47.82.14.96 - - [29/Dec/2026:02:21:10 +0000] "GET /forge HTTP/1.1" 200 1024 "-" "Mozilla/5.0""#;
        let ev_root = parse_nginx_line(root_forge, &geoip).expect("parse /forge");
        assert_eq!(ev_root.forge_route.as_deref(), Some("/forge/"));
        assert_eq!(ev_root.forge_repo, None);

        // Negative boundary checks: /forged and /forge-docs must NOT match as Forge traffic
        for vhost in ["(default)", "eureka.gamecult.org"] {
            for bad_path in ["/forged", "/forged/repo", "/forge-docs", "/forge-docs/intro"] {
                assert_eq!(forge_subpath(vhost, bad_path), None, "{vhost} {bad_path}");
                assert_eq!(classify_forge_route(vhost, bad_path), None);
                assert_eq!(classify_forge_repo(vhost, bad_path), None);
            }
        }
        assert_eq!(forge_subpath("forge.gamecult.org", "/GameCult/Thing"), Some("/GameCult/Thing"));
    }

    #[test]
    fn unbounded_key_inputs_truncated_to_64_chars() {
        let big_seg = "x".repeat(10 * 1024);
        let vhost = normalize_vhost(&format!("{big_seg}.example.org:443"));
        assert!(vhost.chars().count() <= 64, "vhost len={}", vhost.chars().count());

        let ref_host = normalize_referer(&format!("https://{big_seg}.example.org/path?q=1"));
        assert!(ref_host.chars().count() <= 64, "ref_host len={}", ref_host.chars().count());

        let ref_sub = normalize_referer(&format!("https://www.reddit.com/r/{big_seg}/comments/1"));
        assert!(ref_sub.chars().count() <= 64, "ref_sub len={}", ref_sub.chars().count());

        let repo = classify_forge_repo("eureka.gamecult.org", &format!("/forge/{big_seg}/{big_seg}"))
            .expect("repo classified");
        assert!(repo.chars().count() <= 64, "repo len={}", repo.chars().count());
    }

    #[test]
    fn detect_spike_smooth_baseline_and_consistent_current_rpm() {
        // Adding a 3rd nonzero bucket to baseline must never drop baseline by 7x.
        let mut s2 = vec![0.0; 22];
        s2[0] = 6.0;
        s2[5] = 6.0;
        s2.extend([12.0; 8]);
        let (_, _, base2, _, _) = detect_spike(&s2);

        let mut s3 = s2.clone();
        s3[10] = 6.0;
        let (_, _, base3, _, _) = detect_spike(&s3);
        assert!(base3 >= base2, "adding 3rd nonzero bucket dropped baseline {base2} -> {base3}");

        // Earlier tail burst followed by 3 zero buckets: current_rpm is 0/m so is_spike must be false.
        let mut stale_burst = vec![6.0; 22];
        stale_burst.extend([60.0, 60.0, 60.0, 60.0, 60.0, 0.0, 0.0, 0.0]);
        let (cur, _, _, is_spike, label) = detect_spike(&stale_burst);
        assert_eq!(cur, 0.0);
        assert!(!is_spike, "0/m must never sit next to SPIKE badge (got {label})");
        assert_eq!(label, "steady");
    }

    #[test]
    fn anubis_internal_pow_paths_filtered_from_top_pages_repos_and_humans() {
        let geoip = GeoIpLookup::open(None, None);
        let anubis_forge_js = r#"eureka.gamecult.org 203.0.113.55 - - [28/Dec/2026:20:00:05 +0000] "GET /forge/.within.website/x/cmd/anubis/static/js/main.mjs?cacheBuster=1 HTTP/2.0" 200 18432 "-" "Mozilla/5.0""#;
        let anubis_pass = r#"gamecult.org 203.0.113.56 - - [28/Dec/2026:20:00:06 +0000] "POST /.within.website/x/cmd/anubis/api/pass-challenge HTTP/2.0" 302 0 "-" "Mozilla/5.0""#;
        let real_forge = r#"eureka.gamecult.org 203.0.113.57 - - [28/Dec/2026:20:00:07 +0000] "GET /forge/GameCult/Thing HTTP/2.0" 200 4096 "-" "Mozilla/5.0""#;

        assert!(is_anubis_internal_path("/forge/.within.website/x/cmd/anubis/static/js/main.mjs"));
        assert!(is_anubis_internal_path("/.within.website/x/cmd/anubis/api/pass-challenge"));
        assert_eq!(
            classify_forge_repo("eureka.gamecult.org", "/forge/.within.website/x/cmd/anubis/static/js/main.mjs"),
            None
        );

        let mut rings = TrafficRings::default();
        for line in [anubis_forge_js, anubis_pass, real_forge] {
            let ev = parse_nginx_line(line, &geoip).expect("parse line");
            rings.record(&ev);
        }

        let now_s = DateTime::parse_from_str("28/Dec/2026:20:00:30 +0000", "%d/%b/%Y:%H:%M:%S %z")
            .unwrap()
            .timestamp();
        let sum = rings.summarize(TimeWindow::M5, now_s);
        assert_eq!(sum.total_requests, 1);
        assert_eq!(sum.human_requests, 1);
        assert_eq!(sum.forge_total, 1);
        assert_eq!(sum.top_paths.len(), 1);
        assert_eq!(sum.top_paths[0].label, "eureka.gamecult.org/forge/GameCult/Thing");
        assert_eq!(sum.forge_repos.len(), 1);
        assert_eq!(sum.forge_repos[0].label, "GameCult/Thing");
        assert!(
            !sum.top_paths.iter().any(|r| r.label.contains(".within.website")),
            "Anubis assets must never appear in Top Pages Hit: {:?}",
            sum.top_paths
        );
        assert!(
            !sum.forge_repos.iter().any(|r| r.label.contains(".within.website")),
            "Anubis assets must never appear in Top Repos: {:?}",
            sum.forge_repos
        );
    }

    #[test]
    fn forge_passed_log_separation_git_erycina_and_fallback_filtering() {
        let dir = temp_dir("forge-passed");
        let raw_log = dir.join("access.log");
        let passed_log = dir.join("forge-passed.log");

        let raw_lines = concat!(
            "203.0.113.10 - - [28/Dec/2026:20:00:05 +0000] \"GET /forge/GameCult/Aetheria HTTP/2.0\" 403 128 \"-\" \"ClaudeBot/1.0\"\n",
            "203.0.113.11 - - [28/Dec/2026:20:00:06 +0000] \"GET /forge/GameCult/Aetheria HTTP/2.0\" 429 64 \"-\" \"Mozilla/5.0\"\n",
            "203.0.113.12 - - [28/Dec/2026:20:00:07 +0000] \"GET /forge/GameCult/Thing HTTP/2.0\" 200 4096 \"-\" \"Mozilla/5.0\"\n",
            "git.erycina.org 203.0.113.13 - - [28/Dec/2026:20:00:08 +0000] \"GET /Erycina/Site/info/refs?service=git-upload-pack HTTP/1.1\" 200 512 \"-\" \"git/2.43.0\"\n",
        );
        let passed_lines = concat!(
            "203.0.113.12 - - [28/Dec/2026:20:00:07 +0000] \"GET /forge/GameCult/Thing HTTP/2.0\" 200 4096 \"-\" \"Mozilla/5.0\"\n",
            "203.0.113.13 - - [28/Dec/2026:20:00:08 +0000] \"GET /Erycina/Site/info/refs?service=git-upload-pack HTTP/1.1\" 200 512 \"-\" \"git/2.43.0\"\n",
        );
        std::fs::write(&raw_log, raw_lines).unwrap();
        std::fs::write(&passed_log, passed_lines).unwrap();

        let mut raw_tailer = NginxTailer::new(raw_log, GeoIpLookup::open(None, None));
        let mut passed_tailer = NginxTailer::new_forge_passed(passed_log);
        assert_eq!(raw_tailer.poll().unwrap(), 4);
        assert_eq!(passed_tailer.poll().unwrap(), 2);

        let now_s = DateTime::parse_from_str("28/Dec/2026:20:00:30 +0000", "%d/%b/%Y:%H:%M:%S %z")
            .unwrap()
            .timestamp();

        let mut combined = WindowSummaries::from_rings(&raw_tailer.rings, now_s);
        let raw_view = combined.get(TimeWindow::M5).forge_view(ForgeFilterMode::Raw);
        assert_eq!(raw_view.total, 4);
        assert_eq!(raw_view.bot, 1);
        assert_eq!(raw_view.git, 1);
        assert_eq!(raw_view.web_api, 3);

        // Fallback filtered view (before applying passed_tailer) excludes 403, 429, and bots.
        let fallback_filtered = combined
            .get(TimeWindow::M5)
            .forge_view(ForgeFilterMode::Filtered);
        assert_eq!(fallback_filtered.total, 2);
        assert_eq!(fallback_filtered.bot, 0);
        assert_eq!(fallback_filtered.git, 1);
        assert_eq!(fallback_filtered.web_api, 1);

        // Dedicated --forge-passed-log overrides filtered view cleanly, including root git.erycina.org combined lines.
        let passed_sums = WindowSummaries::from_rings(&passed_tailer.rings, now_s);
        combined.apply_forge_passed(&passed_sums);
        let dedicated_filtered = combined
            .get(TimeWindow::M5)
            .forge_view(ForgeFilterMode::Filtered);
        assert_eq!(dedicated_filtered.total, 2);
        assert_eq!(dedicated_filtered.git, 1);
        assert_eq!(dedicated_filtered.web_api, 1);
        assert!(dedicated_filtered.repos.iter().any(|r| r.label == "GameCult/Thing"));
        assert!(dedicated_filtered.repos.iter().any(|r| r.label == "Erycina/Site"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
