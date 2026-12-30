//! Zero-dep loopback-only Anubis Prometheus `/metrics` scraper and monotonic
//! ring-buffer delta tracker (`5m`, `1h`, `24h`).

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use crate::collect::http::probe_http_with_timeout;
use crate::model::TimeWindow;

const ANUBIS_SCRAPE_TIMEOUT: Duration = Duration::from_millis(500);
const MAX_BUCKETS_10S: usize = 30;
const MAX_BUCKETS_1M: usize = 1440;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnubisEndpoint {
    pub url: String,
    pub addr: SocketAddr,
    pub host_header: String,
    pub path: String,
}

/// Parses and validates an Anubis `--anubis-metrics` URL, strictly enforcing `http://` and
/// loopback hosts (`127.0.0.0/8`, `::1`, or `localhost`).
pub fn parse_anubis_endpoint(raw: &str) -> Result<AnubisEndpoint, String> {
    let trimmed = raw.trim();
    let rest = trimmed
        .strip_prefix("http://")
        .ok_or_else(|| format!("anubis metrics URL {raw:?} must use http:// loopback"))?;
    if rest.is_empty() {
        return Err(format!("anubis metrics URL {raw:?} is missing host"));
    }

    let (authority, path) = match rest.find('/') {
        Some(idx) => {
            let p = &rest[idx..];
            (&rest[..idx], if p.is_empty() { "/" } else { p })
        }
        None => (rest, "/metrics"),
    };

    if authority.contains('@') || authority.is_empty() {
        return Err(format!("invalid anubis metrics authority in {raw:?}"));
    }

    let (host, port) = if let Some(after_open) = authority.strip_prefix('[') {
        let close = after_open
            .find(']')
            .ok_or_else(|| format!("invalid IPv6 host in {raw:?}"))?;
        let host = &after_open[..close];
        let tail = &after_open[close + 1..];
        let port = if tail.is_empty() {
            80
        } else if let Some(p) = tail.strip_prefix(':') {
            p.parse::<u16>()
                .map_err(|_| format!("invalid port in {raw:?}"))?
        } else {
            return Err(format!("invalid authority in {raw:?}"));
        };
        (host, port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        let port = p
            .parse::<u16>()
            .map_err(|_| format!("invalid port in {raw:?}"))?;
        (h, port)
    } else {
        (authority, 80)
    };

    let ip = if host.eq_ignore_ascii_case("localhost") {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else {
        let parsed: IpAddr = host
            .parse()
            .map_err(|_| format!("anubis metrics host {host:?} must be a loopback IP"))?;
        if !parsed.is_loopback() {
            return Err(format!(
                "anubis metrics host {host:?} refused (loopback-only)"
            ));
        }
        parsed
    };

    let addr = SocketAddr::new(ip, port);
    let host_header = match ip {
        IpAddr::V6(v6) if v6 == Ipv6Addr::LOCALHOST => format!("[::1]:{port}"),
        _ => format!("{host}:{port}"),
    };

    Ok(AnubisEndpoint {
        url: trimmed.to_string(),
        addr,
        host_header,
        path: path.to_string(),
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AnubisRawCounters {
    pub challenges_issued: u64,
    pub challenges_validated: u64,
    pub policy_denied: u64,
    pub proxied_requests: u64,
}

/// Parses Prometheus text exposition output for Anubis counters, ignoring comments, unrelated
/// metrics, and malformed lines cleanly.
pub fn parse_prometheus_metrics(body: &[u8]) -> AnubisRawCounters {
    let text = String::from_utf8_lossy(body);
    let mut out = AnubisRawCounters::default();

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((metric, labels, val)) = parse_prometheus_sample(line) else {
            continue;
        };
        if !val.is_finite() || val < 0.0 {
            continue;
        }
        let count = val.round().min(u64::MAX as f64) as u64;
        match metric {
            "anubis_challenges_issued" => {
                out.challenges_issued = out.challenges_issued.saturating_add(count);
            }
            "anubis_challenges_validated" => {
                out.challenges_validated = out.challenges_validated.saturating_add(count);
            }
            "anubis_policy_results" => {
                if labels_have_value(labels, "action", "DENY") {
                    out.policy_denied = out.policy_denied.saturating_add(count);
                }
            }
            "anubis_proxied_requests_total" => {
                out.proxied_requests = out.proxied_requests.saturating_add(count);
            }
            _ => {}
        }
    }

    out
}

fn parse_prometheus_sample(line: &str) -> Option<(&str, &str, f64)> {
    if let Some(open) = line.find('{') {
        let metric = line[..open].trim();
        if metric.is_empty() || metric.chars().any(char::is_whitespace) {
            return None;
        }
        let after_open = &line[open + 1..];
        let close = find_closing_brace(after_open)?;
        let labels = &after_open[..close];
        let rest = after_open[close + 1..].trim_start();
        let val_tok = rest.split_whitespace().next()?;
        let val = val_tok.parse::<f64>().ok()?;
        Some((metric, labels, val))
    } else {
        let mut parts = line.split_whitespace();
        let metric = parts.next()?;
        let val_tok = parts.next()?;
        let val = val_tok.parse::<f64>().ok()?;
        Some((metric, "", val))
    }
}

fn find_closing_brace(s: &str) -> Option<usize> {
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_quotes {
            match ch {
                '\\' => escaped = true,
                '"' => in_quotes = false,
                _ => {}
            }
            continue;
        }
        match ch {
            '"' => in_quotes = true,
            '}' => return Some(idx),
            _ => {}
        }
    }
    None
}

fn labels_have_value(labels: &str, wanted_key: &str, wanted_val: &str) -> bool {
    let bytes = labels.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] == b',' || bytes[i].is_ascii_whitespace()) {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let key_start = i;
        while i < bytes.len() && bytes[i] != b'=' && bytes[i] != b',' {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            return false;
        }
        let key = labels[key_start..i].trim();
        i += 1; // skip '='
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'"' {
            return false;
        }
        i += 1; // skip opening '"'
        let mut val = String::new();
        let mut escaped = false;
        let mut closed = false;
        while i < bytes.len() {
            let ch = labels[i..].chars().next().unwrap();
            i += ch.len_utf8();
            if escaped {
                val.push(ch);
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                closed = true;
                break;
            } else {
                val.push(ch);
            }
        }
        if !closed {
            return false;
        }
        if key == wanted_key && val == wanted_val {
            return true;
        }
    }
    false
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AnubisDelta {
    pub challenged: u64,
    pub denied: u64,
    pub solved: u64,
    pub proxied: u64,
}

impl AnubisDelta {
    pub fn add_assign(&mut self, other: Self) {
        self.challenged = self.challenged.saturating_add(other.challenged);
        self.denied = self.denied.saturating_add(other.denied);
        self.solved = self.solved.saturating_add(other.solved);
        self.proxied = self.proxied.saturating_add(other.proxied);
    }

    pub fn stopped(self) -> u64 {
        self.challenged.saturating_add(self.denied)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnubisWindowSummary {
    pub available: bool,
    pub challenged: u64,
    pub denied: u64,
    pub solved: u64,
    pub proxied: u64,
    pub stopped: u64,
    pub stopped_rpm: f64,
    pub solved_rpm: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnubisWindowSummaries {
    pub m5: AnubisWindowSummary,
    pub h1: AnubisWindowSummary,
    pub h24: AnubisWindowSummary,
}

impl AnubisWindowSummaries {
    pub fn get(&self, window: TimeWindow) -> &AnubisWindowSummary {
        match window {
            TimeWindow::M5 => &self.m5,
            TimeWindow::H1 => &self.h1,
            TimeWindow::H24 => &self.h24,
        }
    }
}

#[derive(Clone, Debug)]
struct EndpointState {
    endpoint: AnubisEndpoint,
    prev: Option<AnubisRawCounters>,
    last_ok_at_s: Option<i64>,
    last_err: Option<String>,
}

/// Tracks monotonic Prometheus counter samples across one or more Anubis instances and
/// aggregates rolling `5m`, `1h`, and `24h` delta windows.
#[derive(Clone, Debug, Default)]
pub struct AnubisTracker {
    endpoints: Vec<EndpointState>,
    buckets_10s: BTreeMap<i64, AnubisDelta>,
    buckets_1m: BTreeMap<i64, AnubisDelta>,
    first_sample_s: Option<i64>,
    last_sample_s: Option<i64>,
}

impl AnubisTracker {
    pub fn new(urls: &[String]) -> Self {
        let mut endpoints = Vec::new();
        for raw in urls {
            match parse_anubis_endpoint(raw) {
                Ok(endpoint) => endpoints.push(EndpointState {
                    endpoint,
                    prev: None,
                    last_ok_at_s: None,
                    last_err: None,
                }),
                Err(err) => {
                    // Preserve visibility as an errored placeholder if constructed directly.
                    endpoints.push(EndpointState {
                        endpoint: AnubisEndpoint {
                            url: raw.clone(),
                            addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
                            host_header: "localhost".to_string(),
                            path: "/metrics".to_string(),
                        },
                        prev: None,
                        last_ok_at_s: None,
                        last_err: Some(err),
                    });
                }
            }
        }
        Self {
            endpoints,
            ..Self::default()
        }
    }

    pub fn is_configured(&self) -> bool {
        !self.endpoints.is_empty()
    }

    pub fn poll(&mut self, now_s: i64) -> (usize, usize, Option<String>) {
        let mut ok_count = 0usize;
        let mut first_err: Option<String> = None;

        for idx in 0..self.endpoints.len() {
            if self.endpoints[idx].endpoint.addr.port() == 0 {
                if first_err.is_none() {
                    first_err = self.endpoints[idx].last_err.clone();
                }
                continue;
            }
            let ep = self.endpoints[idx].endpoint.clone();
            match probe_http_with_timeout(ep.addr, &ep.host_header, &ep.path, ANUBIS_SCRAPE_TIMEOUT)
            {
                Ok(resp) if (200..300).contains(&resp.status) => {
                    let counters = parse_prometheus_metrics(&resp.body);
                    self.record_counters(idx, now_s, counters);
                    ok_count += 1;
                }
                Ok(resp) => {
                    let msg = format!("{} -> http-{}", ep.url, resp.status);
                    self.endpoints[idx].last_err = Some(msg.clone());
                    if first_err.is_none() {
                        first_err = Some(msg);
                    }
                }
                Err(err) => {
                    self.endpoints[idx].last_err = Some(err.clone());
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
            }
        }

        (ok_count, self.endpoints.len(), first_err)
    }

    pub fn record_counters(&mut self, endpoint_idx: usize, now_s: i64, cur: AnubisRawCounters) {
        let Some(ep) = self.endpoints.get_mut(endpoint_idx) else {
            return;
        };
        let delta = if let Some(prev) = ep.prev {
            AnubisDelta {
                challenged: counter_delta(prev.challenges_issued, cur.challenges_issued),
                denied: counter_delta(prev.policy_denied, cur.policy_denied),
                solved: counter_delta(prev.challenges_validated, cur.challenges_validated),
                proxied: counter_delta(prev.proxied_requests, cur.proxied_requests),
            }
        } else {
            AnubisDelta::default()
        };
        ep.prev = Some(cur);
        ep.last_ok_at_s = Some(now_s);
        ep.last_err = None;

        if self.first_sample_s.is_none() {
            self.first_sample_s = Some(now_s);
        }
        self.last_sample_s = Some(now_s);

        let k10 = now_s.div_euclid(10) * 10;
        self.buckets_10s
            .entry(k10)
            .or_default()
            .add_assign(delta);
        while self.buckets_10s.len() > MAX_BUCKETS_10S {
            if let Some(&oldest) = self.buckets_10s.keys().next() {
                self.buckets_10s.remove(&oldest);
            }
        }

        let k1m = now_s.div_euclid(60) * 60;
        self.buckets_1m.entry(k1m).or_default().add_assign(delta);
        while self.buckets_1m.len() > MAX_BUCKETS_1M {
            if let Some(&oldest) = self.buckets_1m.keys().next() {
                self.buckets_1m.remove(&oldest);
            }
        }
    }

    pub fn summarize(
        &self,
        window: TimeWindow,
        now_s: i64,
        stale_after_s: u64,
    ) -> AnubisWindowSummary {
        let available = self.endpoints.iter().any(|e| {
            e.last_ok_at_s.is_some_and(|ok_at| {
                u64::try_from(now_s.saturating_sub(ok_at))
                    .is_ok_and(|age| age <= stale_after_s)
            })
        });
        if !available {
            return AnubisWindowSummary::default();
        }

        let mut total = AnubisDelta::default();
        match window {
            TimeWindow::M5 => {
                let end_b = now_s.div_euclid(10) * 10;
                let start_b = end_b - 29 * 10;
                for (&ts, d) in self.buckets_10s.range(start_b..=end_b) {
                    let _ = ts;
                    total.add_assign(*d);
                }
            }
            TimeWindow::H1 => {
                let end_b = now_s.div_euclid(60) * 60;
                let start_b = end_b - 59 * 60;
                for (&_, d) in self.buckets_1m.range(start_b..=end_b) {
                    total.add_assign(*d);
                }
            }
            TimeWindow::H24 => {
                let end_b = now_s.div_euclid(60) * 60;
                let start_b = end_b - 1439 * 60;
                for (&_, d) in self.buckets_1m.range(start_b..=end_b) {
                    total.add_assign(*d);
                }
            }
        }

        let stopped = total.stopped();
        let elapsed_s = match (self.first_sample_s, self.last_sample_s) {
            (Some(first), Some(last)) => last.saturating_sub(first).max(5).min(window.seconds()),
            _ => window.seconds(),
        };
        let stopped_rpm = (stopped as f64) * 60.0 / (elapsed_s as f64);
        let solved_rpm = (total.solved as f64) * 60.0 / (elapsed_s as f64);

        AnubisWindowSummary {
            available: true,
            challenged: total.challenged,
            denied: total.denied,
            solved: total.solved,
            proxied: total.proxied,
            stopped,
            stopped_rpm,
            solved_rpm,
        }
    }

    pub fn summaries(&self, now_s: i64, stale_after_s: u64) -> AnubisWindowSummaries {
        AnubisWindowSummaries {
            m5: self.summarize(TimeWindow::M5, now_s, stale_after_s),
            h1: self.summarize(TimeWindow::H1, now_s, stale_after_s),
            h24: self.summarize(TimeWindow::H24, now_s, stale_after_s),
        }
    }
}

fn counter_delta(prev: u64, cur: u64) -> u64 {
    if cur >= prev {
        cur - prev
    } else {
        // Anubis restarted and reset counter downward: treat `cur` as new post-restart delta.
        cur
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn prometheus_text_parser_handles_labels_multi_instances_and_malformed_lines() {
        let payload = br#"
# HELP anubis_challenges_issued Total number of challenges issued
# TYPE anubis_challenges_issued counter
anubis_challenges_issued{method="metarefresh",instance="forge-1"} 310
anubis_challenges_issued{method="fast"} 42 1735416000000
anubis_challenges_validated{method="metarefresh"} 14
anubis_challenges_validated 3
anubis_policy_results{rule="ai-bots",action="DENY",vhost="eureka"} 85
anubis_policy_results{action="DENY"} 15
anubis_policy_results{note="action=\"DENY\"",action="ALLOW"} 999
anubis_policy_results{action="CHALLENGE"} 500
anubis_proxied_requests_total{upstream="forgejo"} 120
anubis_proxied_requests_total{upstream="git"} 30.0
# malformed / negative / NaN lines must be ignored cleanly
anubis_challenges_issued{method="bad"} NaN
anubis_challenges_issued{method="neg"} -5
anubis_challenges_issued{unclosed="brace" 99
not_a_number_line abc
anubis_unrelated_metric{foo="bar"} 12345
"#;
        let parsed = parse_prometheus_metrics(payload);
        assert_eq!(parsed.challenges_issued, 352);
        assert_eq!(parsed.challenges_validated, 17);
        assert_eq!(parsed.policy_denied, 100);
        assert_eq!(parsed.proxied_requests, 150);
    }

    #[test]
    fn tracker_handles_windows_multi_instance_and_counter_reset_on_restart() {
        let mut tracker = AnubisTracker::new(&[
            "http://127.0.0.1:9093/metrics".to_string(),
            "http://127.0.0.1:9094/metrics".to_string(),
        ]);

        // Initial baseline at t = 1000
        tracker.record_counters(
            0,
            1000,
            AnubisRawCounters {
                challenges_issued: 1000,
                challenges_validated: 50,
                policy_denied: 200,
                proxied_requests: 500,
            },
        );
        tracker.record_counters(
            1,
            1000,
            AnubisRawCounters {
                challenges_issued: 500,
                challenges_validated: 20,
                policy_denied: 100,
                proxied_requests: 300,
            },
        );

        // t = 1060: both instances advance
        tracker.record_counters(
            0,
            1060,
            AnubisRawCounters {
                challenges_issued: 1200,
                challenges_validated: 55,
                policy_denied: 260,
                proxied_requests: 540,
            },
        );
        tracker.record_counters(
            1,
            1060,
            AnubisRawCounters {
                challenges_issued: 600,
                challenges_validated: 23,
                policy_denied: 140,
                proxied_requests: 320,
            },
        );

        let sum_5m = tracker.summarize(TimeWindow::M5, 1060, 60);
        assert!(sum_5m.available);
        assert_eq!(sum_5m.challenged, 300);
        assert_eq!(sum_5m.denied, 100);
        assert_eq!(sum_5m.stopped, 400);
        assert_eq!(sum_5m.solved, 8);
        assert_eq!(sum_5m.proxied, 60);
        assert!((sum_5m.stopped_rpm - 400.0).abs() < 1e-6);
        assert!((sum_5m.solved_rpm - 8.0).abs() < 1e-6);

        // t = 1120: instance 0 restarts and resets downward; instance 1 advances normally
        tracker.record_counters(
            0,
            1120,
            AnubisRawCounters {
                challenges_issued: 12,
                challenges_validated: 1,
                policy_denied: 4,
                proxied_requests: 3,
            },
        );
        tracker.record_counters(
            1,
            1120,
            AnubisRawCounters {
                challenges_issued: 650,
                challenges_validated: 25,
                policy_denied: 150,
                proxied_requests: 330,
            },
        );

        let sum_after_reset = tracker.summarize(TimeWindow::M5, 1120, 60);
        assert_eq!(sum_after_reset.challenged, 300 + 12 + 50);
        assert_eq!(sum_after_reset.denied, 100 + 4 + 10);
        assert_eq!(sum_after_reset.solved, 8 + 1 + 2);
        assert_eq!(sum_after_reset.proxied, 60 + 3 + 10);

        // At t = 1500 (with generous stale bound), 5m window rolls off while 1h and 24h retain the samples
        let rolled_5m = tracker.summarize(TimeWindow::M5, 1500, 600);
        assert_eq!(rolled_5m.stopped, 0);
        let retained_1h = tracker.summarize(TimeWindow::H1, 1500, 600);
        assert_eq!(retained_1h.stopped, sum_after_reset.stopped);
        let retained_24h = tracker.summarize(TimeWindow::H24, 1500, 600);
        assert_eq!(retained_24h.stopped, sum_after_reset.stopped);
    }

    #[test]
    fn summarize_warmup_rate_stays_steady_between_6s_polls() {
        let mut tracker = AnubisTracker::new(&["http://127.0.0.1:9093/metrics".to_string()]);
        tracker.record_counters(
            0,
            1000,
            AnubisRawCounters {
                challenges_issued: 100,
                challenges_validated: 10,
                policy_denied: 20,
                proxied_requests: 50,
            },
        );
        // 6s later: +48 issued, +12 denied (=60 stopped -> 600/m), +6 solved (-> 60/m)
        tracker.record_counters(
            0,
            1006,
            AnubisRawCounters {
                challenges_issued: 148,
                challenges_validated: 16,
                policy_denied: 32,
                proxied_requests: 60,
            },
        );

        for now_s in [1006, 1008, 1010] {
            let sum = tracker.summarize(TimeWindow::M5, now_s, 60);
            assert!(sum.available);
            assert!(
                (sum.stopped_rpm - 600.0).abs() < 1e-6,
                "sawtooth decay at now_s={now_s}: got {}",
                sum.stopped_rpm
            );
            assert!(
                (sum.solved_rpm - 60.0).abs() < 1e-6,
                "sawtooth decay at now_s={now_s}: got {}",
                sum.solved_rpm
            );
        }
    }

    #[test]
    fn summarize_marks_available_false_after_stale_expiry() {
        let mut tracker = AnubisTracker::new(&[
            "http://127.0.0.1:9093/metrics".to_string(),
            "http://127.0.0.1:9094/metrics".to_string(),
        ]);
        tracker.record_counters(
            0,
            1000,
            AnubisRawCounters {
                challenges_issued: 100,
                challenges_validated: 5,
                policy_denied: 10,
                proxied_requests: 20,
            },
        );
        tracker.record_counters(
            0,
            1010,
            AnubisRawCounters {
                challenges_issued: 130,
                challenges_validated: 7,
                policy_denied: 15,
                proxied_requests: 25,
            },
        );

        assert!(tracker.summaries(1070, 60).m5.available);
        let expired = tracker.summaries(1071, 60);
        assert!(!expired.m5.available);
        assert!(!expired.h1.available);
        assert!(!expired.h24.available);
        assert_eq!(expired.m5.stopped_rpm, 0.0);

        // Endpoint 1 refreshing revives tracker availability
        tracker.record_counters(1, 1071, AnubisRawCounters::default());
        assert!(tracker.summaries(1071, 60).m5.available);
    }

    #[test]
    fn prometheus_text_parser_handles_scientific_notation_and_float_timestamps() {
        let payload = br#"
anubis_challenges_issued{method="fast"} 1.94786e+06
anubis_challenges_issued{method="legacy"} 52140.0 1735416000000
anubis_challenges_validated{method="pow"} 2.5e3 1735416000123
anubis_policy_results{action="DENY",rule="bots"} 4.2e+02
anubis_proxied_requests_total{upstream="forgejo"} 1.5e2 1735416000000
"#;
        let parsed = parse_prometheus_metrics(payload);
        assert_eq!(parsed.challenges_issued, 1_947_860 + 52_140);
        assert_eq!(parsed.challenges_validated, 2_500);
        assert_eq!(parsed.policy_denied, 420);
        assert_eq!(parsed.proxied_requests, 150);
    }

    #[test]
    fn endpoint_validation_enforces_loopback_and_scrapes_metrics() {
        assert!(parse_anubis_endpoint("http://127.0.0.1:9093/metrics").is_ok());
        assert!(parse_anubis_endpoint("http://localhost:9094/metrics").is_ok());
        assert!(parse_anubis_endpoint("http://[::1]:9095/metrics").is_ok());
        assert!(parse_anubis_endpoint("https://127.0.0.1:9093/metrics").is_err());
        assert!(parse_anubis_endpoint("http://10.77.0.1:9093/metrics").is_err());
        assert!(parse_anubis_endpoint("http://example.com:9093/metrics").is_err());

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((mut sock, _)) = listener.accept() {
                    let mut req = [0u8; 512];
                    let _ = sock.read(&mut req);
                    let body = "anubis_challenges_issued{a=\"1\"} 50\nanubis_policy_results{action=\"DENY\"} 10\nanubis_challenges_validated 2\n";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes());
                }
            }
        });

        let mut tracker = AnubisTracker::new(&[format!("http://{addr}/metrics")]);
        let (ok, total, err) = tracker.poll(2000);
        assert_eq!(ok, 1);
        assert_eq!(total, 1);
        assert!(err.is_none());
        assert!(tracker.summarize(TimeWindow::M5, 2000, 60).available);
    }

    #[test]
    fn scrape_handles_large_multi_chunk_transfer_encoding() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            for poll_idx in 0..2u64 {
                let (mut sock, _) = listener.accept().unwrap();
                let mut req = [0u8; 512];
                let _ = sock.read(&mut req);

                let mut body = String::from(
                    "anubis_challenges_issued{method=\"metarefresh\"} 100\n",
                );
                // Pad past 32 KiB with unrelated Go/Prometheus lines across multiple chunks.
                for i in 0..900 {
                    body.push_str(&format!(
                        "go_memstats_dummy_metric{{bucket=\"b{i:03}\"}} {i}\n"
                    ));
                }
                let final_issued = 100 + poll_idx * 40;
                let final_denied = 20 + poll_idx * 10;
                let final_solved = 5 + poll_idx * 2;
                body.push_str(&format!(
                    "anubis_challenges_issued{{method=\"fast\"}} {final_issued}\n\
                     anubis_policy_results{{action=\"DENY\"}} {final_denied}\n\
                     anubis_challenges_validated {final_solved}\n"
                ));
                assert!(body.len() > 32 * 1024, "body must exceed 32 KiB");

                let mut resp = Vec::from(
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
                        .as_slice(),
                );
                for chunk in body.as_bytes().chunks(4096) {
                    resp.extend_from_slice(format!("{:x}\r\n", chunk.len()).as_bytes());
                    resp.extend_from_slice(chunk);
                    resp.extend_from_slice(b"\r\n");
                }
                resp.extend_from_slice(b"0\r\n\r\n");
                sock.write_all(&resp).unwrap();
            }
        });

        let mut tracker = AnubisTracker::new(&[format!("http://{addr}/metrics")]);
        let (ok1, total1, err1) = tracker.poll(3000);
        assert_eq!((ok1, total1, err1), (1, 1, None));
        let (ok2, total2, err2) = tracker.poll(3010);
        assert_eq!((ok2, total2, err2), (1, 1, None));

        let sum = tracker.summarize(TimeWindow::M5, 3010, 60);
        assert!(sum.available);
        assert_eq!(sum.challenged, 40);
        assert_eq!(sum.denied, 10);
        assert_eq!(sum.stopped, 50);
        assert_eq!(sum.solved, 2);
        handle.join().unwrap();
    }
}
