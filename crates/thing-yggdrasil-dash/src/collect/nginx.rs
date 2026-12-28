//! Incremental read-only nginx access log tailer with logrotate tracking, dual combined/$host
//! parsing, Forge path splitting, bounded 64-key ring buffers, and optional GeoIP enrichment.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use chrono::DateTime;

use crate::model::{KVRow, TimeWindow};

const STARTUP_TAIL_BYTES: u64 = 8 * 1024 * 1024;
const MAX_LINES_PER_TICK: usize = 50_000;
const MAX_READ_BYTES_PER_TICK: u64 = 16 * 1024 * 1024;
pub const MAX_BUCKET_KEYS: usize = 64;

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

    pub fn get(&self, key: &str) -> u64 {
        self.counts.get(key).copied().unwrap_or(0)
    }
}

#[derive(Clone, Debug, Default)]
pub struct TrafficBucket {
    pub start_s: i64,
    pub total: u64,
    pub s2xx: u64,
    pub s3xx: u64,
    pub s4xx: u64,
    pub s5xx: u64,
    pub bytes: u64,
    pub vhosts: BoundedMap,
    pub countries: BoundedMap,
    pub asns: BoundedMap,
    pub referers: BoundedMap,
    pub forge_total: u64,
    pub forge_routes: BoundedMap,
}

impl TrafficBucket {
    fn new(start_s: i64) -> Self {
        Self {
            start_s,
            ..Self::default()
        }
    }

    pub fn record(&mut self, ev: &ParsedAccess) {
        self.total = self.total.saturating_add(1);
        match ev.status {
            200..=299 => self.s2xx = self.s2xx.saturating_add(1),
            300..=399 => self.s3xx = self.s3xx.saturating_add(1),
            400..=499 => self.s4xx = self.s4xx.saturating_add(1),
            500..=599 => self.s5xx = self.s5xx.saturating_add(1),
            _ => {}
        }
        self.bytes = self.bytes.saturating_add(ev.bytes);
        self.vhosts.add(&ev.vhost, 1);
        self.countries.add(&ev.country, 1);
        self.asns.add(&ev.asn, 1);
        self.referers.add(&ev.referer, 1);
        if let Some(route) = &ev.forge_route {
            self.forge_total = self.forge_total.saturating_add(1);
            self.forge_routes.add(route, 1);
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
    pub status: u16,
    pub bytes: u64,
    pub referer: String,
    pub country: String,
    pub asn: String,
    pub forge_route: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowTrafficSummary {
    pub total_requests: u64,
    pub req_per_sec: f64,
    pub s2xx: u64,
    pub s3xx: u64,
    pub s4xx: u64,
    pub s5xx: u64,
    pub bytes: u64,
    pub rpm_series: Vec<f64>,
    pub vhosts: Vec<KVRow>,
    pub countries: Vec<KVRow>,
    pub asns: Vec<KVRow>,
    pub referers: Vec<KVRow>,
    pub forge_total: u64,
    pub forge_rpm_series: Vec<f64>,
    pub forge_routes: Vec<KVRow>,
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
                "mmdb-missing".to_string()
            } else if missing {
                "mmdb-partial".to_string()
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
                        .and_then(|c| {
                            c.country
                                .and_then(|ct| ct.iso_code.map(str::to_string))
                        })
                })
                .unwrap_or_else(|| "unknown".to_string());
            let asn = self
                .asn
                .as_ref()
                .and_then(|reader| {
                    reader
                        .lookup::<maxminddb::geoip2::Asn>(canonical)
                        .ok()
                        .and_then(|a| match (a.autonomous_system_number, a.autonomous_system_organization) {
                            (Some(num), Some(org)) => Some(format!("AS{num} {org}")),
                            (Some(num), None) => Some(format!("AS{num}")),
                            _ => None,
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
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
    }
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
        let mut vhosts = HashMap::new();
        let mut countries = HashMap::new();
        let mut asns = HashMap::new();
        let mut referers = HashMap::new();
        let mut forge_routes = HashMap::new();
        out.rpm_series = Vec::with_capacity(30);
        out.forge_rpm_series = Vec::with_capacity(30);

        for i in 0..30 {
            let b_ts = start_bucket + i * 10;
            if let Some(b) = self.buckets_10s.get(&b_ts) {
                accumulate_bucket(
                    b,
                    &mut out,
                    &mut vhosts,
                    &mut countries,
                    &mut asns,
                    &mut referers,
                    &mut forge_routes,
                );
                out.rpm_series.push((b.total as f64) * 6.0);
                out.forge_rpm_series.push((b.forge_total as f64) * 6.0);
            } else {
                out.rpm_series.push(0.0);
                out.forge_rpm_series.push(0.0);
            }
        }

        out.req_per_sec = out.total_requests as f64 / 300.0;
        out.vhosts = top_kv(&vhosts, 8);
        out.countries = top_kv(&countries, 8);
        out.asns = top_kv(&asns, 8);
        out.referers = top_kv(&referers, 8);
        out.forge_routes = top_kv(&forge_routes, 8);
        out
    }

    fn summarize_1m(&self, now_s: i64, mins: i64, points: usize) -> WindowTrafficSummary {
        let end_bucket = now_s.div_euclid(60) * 60;
        let start_bucket = end_bucket - (mins - 1) * 60;
        let mut out = WindowTrafficSummary::default();
        let mut vhosts = HashMap::new();
        let mut countries = HashMap::new();
        let mut asns = HashMap::new();
        let mut referers = HashMap::new();
        let mut forge_routes = HashMap::new();

        let mut raw_total = vec![0u64; mins as usize];
        let mut raw_forge = vec![0u64; mins as usize];

        for (idx, b_ts) in (0..mins).map(|i| (i as usize, start_bucket + i * 60)) {
            if let Some(b) = self.buckets_1m.get(&b_ts) {
                accumulate_bucket(
                    b,
                    &mut out,
                    &mut vhosts,
                    &mut countries,
                    &mut asns,
                    &mut referers,
                    &mut forge_routes,
                );
                raw_total[idx] = b.total;
                raw_forge[idx] = b.forge_total;
            }
        }

        out.rpm_series = downsample_rpm(&raw_total, points);
        out.forge_rpm_series = downsample_rpm(&raw_forge, points);
        out.req_per_sec = out.total_requests as f64 / ((mins * 60) as f64);
        out.vhosts = top_kv(&vhosts, 8);
        out.countries = top_kv(&countries, 8);
        out.asns = top_kv(&asns, 8);
        out.referers = top_kv(&referers, 8);
        out.forge_routes = top_kv(&forge_routes, 8);
        out
    }
}

fn accumulate_bucket(
    b: &TrafficBucket,
    out: &mut WindowTrafficSummary,
    vhosts: &mut HashMap<String, u64>,
    countries: &mut HashMap<String, u64>,
    asns: &mut HashMap<String, u64>,
    referers: &mut HashMap<String, u64>,
    forge_routes: &mut HashMap<String, u64>,
) {
    out.total_requests = out.total_requests.saturating_add(b.total);
    out.s2xx = out.s2xx.saturating_add(b.s2xx);
    out.s3xx = out.s3xx.saturating_add(b.s3xx);
    out.s4xx = out.s4xx.saturating_add(b.s4xx);
    out.s5xx = out.s5xx.saturating_add(b.s5xx);
    out.bytes = out.bytes.saturating_add(b.bytes);
    out.forge_total = out.forge_total.saturating_add(b.forge_total);
    b.vhosts.merge_into(vhosts);
    b.countries.merge_into(countries);
    b.asns.merge_into(asns);
    b.referers.merge_into(referers);
    b.forge_routes.merge_into(forge_routes);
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

fn top_kv(map: &HashMap<String, u64>, limit: usize) -> Vec<KVRow> {
    let mut items: Vec<(&String, &u64)> = map.iter().collect();
    items.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    items
        .into_iter()
        .take(limit)
        .map(|(k, v)| KVRow {
            key: k.clone(),
            label: k.clone(),
            value: v.to_string(),
        })
        .collect()
}

pub struct NginxTailer {
    path: PathBuf,
    geoip: GeoIpLookup,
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
        let mut file = File::open(&self.path).map_err(|e| format!("open {}: {e}", self.path.display()))?;
        let meta = file.metadata().map_err(|e| format!("stat {}: {e}", self.path.display()))?;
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
            // If we saturated the 16 MiB per-tick cap without seeing a newline, discard this
            // oversized line chunk instead of stalling at self.offset forever.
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
                // Skip remaining tail of the oversized line already counted in lines_skipped.
                self.discarding_oversized_line = false;
                continue;
            }
            count += 1;
            let line = String::from_utf8_lossy(slice);
            let trimmed = line.trim_end_matches(['\r', '\n']);
            if trimmed.is_empty() {
                continue;
            }
            if let Some(ev) = parse_nginx_line(trimmed, &self.geoip) {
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

    let referer = if let Some((raw_ref, _)) = parse_quoted(after_bytes.trim_start()) {
        normalize_referer(raw_ref)
    } else {
        "(direct)".to_string()
    };

    let mut req_parts = request.split_whitespace();
    let method = req_parts.next().unwrap_or("-").to_string();
    let raw_target = req_parts.next().unwrap_or("/");
    let path = raw_target.split('?').next().unwrap_or(raw_target).to_string();

    let forge_route = classify_forge_route(&vhost, &path);
    let (country, asn) = geoip.lookup(ip);

    Some(ParsedAccess {
        vhost,
        ip,
        ts_s,
        method,
        path,
        status,
        bytes,
        referer,
        country,
        asn,
        forge_route,
    })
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
    if let Some(after_open) = lower.strip_prefix('[') {
        if let Some(close) = after_open.find(']') {
            return after_open[..close].to_string();
        }
    }
    if let Some((host, port)) = lower.rsplit_once(':') {
        if !host.contains(':') && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) {
            return host.to_string();
        }
    }
    lower
}

fn normalize_referer(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "-" {
        return "(direct)".to_string();
    }
    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    let host_port = without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(without_scheme);
    let host = normalize_vhost(host_port);
    if host.is_empty() {
        "(direct)".to_string()
    } else {
        host
    }
}

fn classify_forge_route(vhost: &str, path: &str) -> Option<String> {
    let sub = if vhost == "eureka.gamecult.org" {
        if path == "/forge" {
            Some("/")
        } else {
            path.strip_prefix("/forge")
        }
    } else if vhost == "forge.gamecult.org" {
        Some(path)
    } else {
        None
    }?;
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

        // 1) Standard combined + leading-$host combined + IPv6 + /forge/ split + 3xx/4xx/5xx + "-" bytes + partial trailing line
        let line1 = "203.0.113.9 - - [28/Dec/2026:20:00:00 +0000] \"GET /index.html HTTP/1.1\" 200 512 \"https://example.org/foo\" \"Mozilla/5.0\"\n";
        let line2 = "eureka.gamecult.org 2001:db8::42 - - [28/Dec/2026:20:00:10 +0000] \"GET /forge/GameCult/Eve/pulls?state=open HTTP/2.0\" 301 - \"-\" \"git/2.43\"\n";
        let line3 = "erycina.org 10.77.0.5 - - [28/Dec/2026:20:00:12 +0000] \"GET /missing HTTP/1.1\" 404 64 \"-\" \"curl\"\n";
        let line4 = "erycina.org 192.168.1.9 - - [28/Dec/2026:20:00:14 +0000] \"POST /err HTTP/1.1\" 502 32 \"http://news.ycombinator.com/item\" \"curl\"\n";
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
        assert_eq!(sum.s2xx, 1);
        assert_eq!(sum.s3xx, 1);
        assert_eq!(sum.s4xx, 1);
        assert_eq!(sum.s5xx, 1);
        assert_eq!(sum.bytes, 512 + 64 + 32);
        assert!((sum.req_per_sec - (4.0 / 300.0)).abs() < 1e-6);
        assert_eq!(sum.rpm_series.len(), 30);
        assert_eq!(sum.forge_rpm_series.len(), 30);
        assert!(sum.rpm_series.iter().any(|&v| v == 18.0));
        assert!(sum.rpm_series.iter().any(|&v| v == 6.0));
        assert!(sum.forge_rpm_series.iter().any(|&v| v == 6.0));
        assert_eq!(sum.forge_total, 1);
        assert_eq!(sum.forge_routes[0].label, "/forge/GameCult/Eve");
        assert!(sum.vhosts.iter().any(|r| r.label == "(default)"));
        assert!(sum.vhosts.iter().any(|r| r.label == "eureka.gamecult.org"));
        assert!(sum.referers.iter().any(|r| r.label == "example.org"));
        assert!(sum.referers.iter().any(|r| r.label == "(direct)" && r.value == "2"));
        assert!(sum.countries.iter().any(|r| r.label == "local" && r.value == "2"));
        assert!(sum.countries.iter().any(|r| r.label == "unknown" && r.value == "2"));

        // Finish partial line
        {
            let mut f = File::options().append(true).open(&log_path).unwrap();
            f.write_all(b" HTTP/1.1\" 200 100 \"-\" \"curl\"\n").unwrap();
        }
        let read2 = tailer.poll().unwrap();
        assert_eq!(read2, 1);
        assert_eq!(tailer.lines_parsed, 5);

        // Simulate logrotate (rename old file + write new file at same path)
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

        // Simulate copytruncate (file becomes shorter than prior offset)
        std::fs::write(&log_path, "a 1.2.3.4 - - [28/Dec/2026:20:00:29 +0000] \"GET /\" 200 1 \"-\" \"x\"\n").unwrap();
        let read4 = tailer.poll().unwrap();
        assert_eq!(read4, 1);
        assert_eq!(tailer.lines_parsed, 7);

        // Verify 1h & 24h summarization + downsample_rpm + 30-bucket 10s pruning
        let sum_1h = tailer.rings.summarize(TimeWindow::H1, now_s);
        assert_eq!(sum_1h.total_requests, 7);
        assert_eq!(sum_1h.rpm_series.len(), 48);
        assert!((sum_1h.req_per_sec - (7.0 / 3600.0)).abs() < 1e-6);
        let sum_24h = tailer.rings.summarize(TimeWindow::H24, now_s);
        assert_eq!(sum_24h.total_requests, 7);
        assert_eq!(sum_24h.rpm_series.len(), 48);
        assert!((sum_24h.req_per_sec - (7.0 / 86400.0)).abs() < 1e-6);

        // Verify 64-key per-bucket map cap + get() on missing key + merge_into across 2 buckets
        let mut bucket = TrafficBucket::new(now_s);
        let mut bucket2 = TrafficBucket::new(now_s + 10);
        let base_ev = ParsedAccess {
            vhost: String::new(),
            ip: "203.0.113.1".parse().unwrap(),
            ts_s: now_s,
            method: "GET".into(),
            path: "/".into(),
            status: 200,
            bytes: 10,
            referer: "(direct)".into(),
            country: "US".into(),
            asn: "AS1".into(),
            forge_route: None,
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

        // Verify 10s ring cap at 30 buckets
        let mut ring = TrafficRings::default();
        for i in 0..35 {
            let mut ev = base_ev.clone();
            ev.vhost = "erycina.org".to_string();
            ev.ts_s = now_s + i * 10;
            ring.record(&ev);
        }
        assert_eq!(ring.buckets_10s.len(), 30);

        // Verify is_local_ip & GeoIpLookup::lookup
        assert!(is_local_ip("127.0.0.1".parse().unwrap()));
        assert!(is_local_ip("10.77.0.1".parse().unwrap()));
        assert!(is_local_ip("::1".parse().unwrap()));
        assert!(is_local_ip("fd00::1".parse().unwrap()));
        assert!(!is_local_ip("8.8.8.8".parse().unwrap()));
        assert!(!is_local_ip("2001:db8::1".parse().unwrap()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nginx_ipv6_vhost_slashless_referer_and_oversized_line() {
        let geoip = GeoIpLookup::open(None, None);

        // 1) Bracketed IPv6 $host with and without port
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

        // 2) >16 MiB single line without '\n' must advance offset instead of stalling forever
        //    Wait: write a 17 MiB file, skip past STARTUP_TAIL_BYTES? Let's test incremental append
        //    so poll() starts at offset 0 and hits the >16 MiB single-line branch!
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

        // First poll reads 16 MiB with no '\n' -> skips ahead instead of stalling
        assert_eq!(tailer.poll().unwrap(), 0);
        assert_eq!(tailer.offset, MAX_READ_BYTES_PER_TICK);
        assert_eq!(tailer.lines_skipped, 1);

        // Second poll discards the remaining 1 MiB oversized-line tail and parses the valid line
        assert_eq!(tailer.poll().unwrap(), 1);
        assert_eq!(tailer.lines_skipped, 1);
        assert_eq!(tailer.lines_parsed, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
