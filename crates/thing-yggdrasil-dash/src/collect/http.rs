//! Minimal zero-tokio std::net HTTP/1.1 GET probe client + parsers for RTD directory,
//! Forgejo, Qdrant, and local GameCult health endpoints.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use serde::Deserialize;

use crate::model::{GameServerRow, StatusRow};

const CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);
const MAX_BODY_BYTES: usize = 256 * 1024;
const MAX_HEADER_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Issues a bounded HTTP/1.1 GET against `addr` for `path` using the default 1500ms timeout.
pub fn probe_http(addr: SocketAddr, host_header: &str, path: &str) -> Result<HttpResponse, String> {
    probe_http_with_timeout(addr, host_header, path, CONNECT_TIMEOUT)
}

/// Issues a bounded HTTP/1.1 GET against `addr` for `path` with an explicit connect/IO timeout,
/// supporting `Content-Length`, `Transfer-Encoding: chunked`, and connection-close EOF. Never panics.
pub fn probe_http_with_timeout(
    addr: SocketAddr,
    host_header: &str,
    path: &str,
    timeout: Duration,
) -> Result<HttpResponse, String> {
    let mut stream = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|e| format!("connect {addr}: {e}"))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\nAccept: application/json,text/plain,*/*\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("write {addr}: {e}"))?;

    let mut raw = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let mut header_end = None;

    while raw.len() < MAX_HEADER_BYTES + MAX_BODY_BYTES + 64 {
        let n = match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                return Err(format!("read timeout from {addr}"));
            }
            Err(e) => return Err(format!("read {addr}: {e}")),
        };
        raw.extend_from_slice(&chunk[..n]);
        if header_end.is_none() {
            header_end = find_header_end(&raw);
            if header_end.is_none() && raw.len() > MAX_HEADER_BYTES {
                return Err(format!(
                    "response headers from {addr} exceeded {MAX_HEADER_BYTES} bytes"
                ));
            }
        }
        if let Some(end) = header_end {
            if raw.len() - end > MAX_BODY_BYTES {
                break;
            }
        }
    }

    let Some(hdr_end) = header_end.or_else(|| find_header_end(&raw)) else {
        return Err(format!("malformed HTTP response from {addr}"));
    };
    let header_str = std::str::from_utf8(&raw[..hdr_end])
        .map_err(|_| format!("non-UTF8 HTTP headers from {addr}"))?;
    let mut lines = header_str.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| format!("missing status line from {addr}"))?;
    let status = parse_status_code(status_line)
        .ok_or_else(|| format!("invalid HTTP status line from {addr}: {status_line:?}"))?;

    let mut is_chunked = false;
    let mut content_length: Option<usize> = None;
    for line in lines {
        if let Some((name, val)) = line.split_once(':') {
            let name = name.trim();
            let val = val.trim();
            if name.eq_ignore_ascii_case("transfer-encoding")
                && val.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            } else if name.eq_ignore_ascii_case("content-length") {
                if let Ok(len) = val.parse::<usize>() {
                    content_length = Some(len.min(MAX_BODY_BYTES));
                }
            }
        }
    }

    let rest = &raw[hdr_end..];
    let body = if is_chunked {
        decode_chunked(rest)?
    } else if let Some(len) = content_length {
        let take = len.min(rest.len()).min(MAX_BODY_BYTES);
        rest[..take].to_vec()
    } else {
        let take = rest.len().min(MAX_BODY_BYTES);
        rest[..take].to_vec()
    };

    Ok(HttpResponse { status, body })
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| pos + 4)
}

fn parse_status_code(line: &str) -> Option<u16> {
    let mut parts = line.split_whitespace();
    let proto = parts.next()?;
    if !proto.starts_with("HTTP/") {
        return None;
    }
    parts.next()?.parse::<u16>().ok()
}

fn decode_chunked(mut data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let Some(crlf) = data.windows(2).position(|w| w == b"\r\n") else {
            return Err("truncated chunked header".to_string());
        };
        let size_line = std::str::from_utf8(&data[..crlf])
            .map_err(|_| "invalid UTF-8 chunk size".to_string())?;
        let size_hex = size_line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_hex, 16)
            .map_err(|_| format!("invalid chunk size {size_hex:?}"))?;
        data = &data[crlf + 2..];
        if size == 0 {
            break;
        }
        if data.len() < size {
            return Err("truncated chunked body".to_string());
        }
        let room = MAX_BODY_BYTES.saturating_sub(out.len());
        let copy_len = size.min(room);
        out.extend_from_slice(&data[..copy_len]);
        data = &data[size..];
        if data.starts_with(b"\r\n") {
            data = &data[2..];
        } else {
            return Err("missing CRLF after chunk".to_string());
        }
        if out.len() >= MAX_BODY_BYTES {
            break;
        }
    }
    Ok(out)
}

#[derive(Debug, Deserialize)]
struct RtdDirectoryEnvelope {
    servers: Vec<RtdServerEntry>,
}

#[derive(Debug, Deserialize)]
struct RtdServerEntry {
    #[serde(default)]
    name: Option<String>,
    #[serde(default, rename = "serverId", alias = "server_id")]
    server_id: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    address: Option<String>,
    #[serde(default)]
    region: Option<String>,
    #[serde(default, alias = "map")]
    mode: Option<String>,
    #[serde(
        default,
        alias = "currentHumans",
        alias = "current_humans",
        alias = "players"
    )]
    humans: Option<u32>,
    #[serde(default, alias = "maxHumans", alias = "max_humans", alias = "maxPlayers")]
    max_humans: Option<u32>,
    #[serde(default, alias = "pingMs", alias = "ping_ms")]
    ping_ms: Option<u32>,
    #[serde(default)]
    status: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedRtdDirectory {
    pub lobbies: Vec<GameServerRow>,
    pub total_players: u32,
    pub total_capacity: u32,
    pub avg_ping_ms: Option<u32>,
}

pub fn format_capacity_bar(humans: u32, max_humans: u32) -> String {
    if max_humans == 0 {
        format!("{humans}/0")
    } else {
        let pct = (humans as f64 * 100.0 / max_humans as f64).clamp(0.0, 100.0);
        format!("{humans}/{max_humans} ({pct:.0}%)")
    }
}

/// Parses `rtd-directory` JSON (`[...]` or `{"servers": [...]}`).
pub fn parse_rtd_directory_json(bytes: &[u8]) -> Result<ParsedRtdDirectory, String> {
    let entries: Vec<RtdServerEntry> = if let Ok(list) = serde_json::from_slice(bytes) {
        list
    } else if let Ok(env) = serde_json::from_slice::<RtdDirectoryEnvelope>(bytes) {
        env.servers
    } else {
        return Err("parse-error: invalid rtd-directory JSON".to_string());
    };

    let mut total_players = 0u32;
    let mut total_capacity = 0u32;
    let mut ping_sum = 0u64;
    let mut ping_cnt = 0u64;

    let lobbies = entries
        .into_iter()
        .enumerate()
        .map(|(idx, s)| {
            let name = s
                .name
                .filter(|v| !v.trim().is_empty())
                .or_else(|| s.server_id.filter(|v| !v.trim().is_empty()))
                .or_else(|| s.id.filter(|v| !v.trim().is_empty()))
                .or_else(|| s.address.filter(|v| !v.trim().is_empty()))
                .unwrap_or_else(|| "unknown".to_string());
            let humans = s.humans.unwrap_or(0);
            let max_h = s.max_humans.unwrap_or(0);
            total_players = total_players.saturating_add(humans);
            total_capacity = total_capacity.saturating_add(max_h);
            let ping = match s.ping_ms {
                Some(p) => {
                    ping_sum += u64::from(p);
                    ping_cnt += 1;
                    format!("{p}ms")
                }
                None => "-".to_string(),
            };
            let mode = s.mode.unwrap_or_else(|| "standard".to_string());
            let region = s.region.unwrap_or_else(|| "local".to_string());
            let state = s.status.unwrap_or_else(|| "online".to_string());
            GameServerRow {
                key: format!("lobby-{idx}-{name}"),
                name,
                capacity_bar: format_capacity_bar(humans, max_h),
                detail: format!("{mode} · {region} · {state}"),
                ping,
            }
        })
        .collect();

    let avg_ping_ms = (ping_cnt > 0).then(|| (ping_sum / ping_cnt) as u32);
    Ok(ParsedRtdDirectory {
        lobbies,
        total_players,
        total_capacity,
        avg_ping_ms,
    })
}

#[derive(Debug, Deserialize)]
struct ForgejoVersion {
    version: Option<String>,
}

#[derive(Debug, Deserialize)]
struct QdrantCollectionsResp {
    result: Option<QdrantCollectionsResult>,
}

#[derive(Debug, Deserialize)]
struct QdrantCollectionsResult {
    collections: Vec<serde_json::Value>,
}

#[derive(Clone, Debug, Default)]
pub struct HttpProbesSnapshot {
    pub lobbies: Vec<GameServerRow>,
    pub lobbies_status: String,
    pub total_players: u32,
    pub total_capacity: u32,
    pub avg_ping_ms: Option<u32>,
    pub game_services: Vec<StatusRow>,
    pub forgejo_version: Option<String>,
    pub forge_checks: Vec<StatusRow>,
    pub qdrant_summary: String,
    pub qdrant_ok: bool,
    pub probes_ok: usize,
    pub probes_total: usize,
}

pub fn probe_all_local() -> HttpProbesSnapshot {
    let mut snap = HttpProbesSnapshot::default();
    snap.probes_total = 8;

    // 1. rtd-directory (8836)
    let rtd_addr: SocketAddr = "127.0.0.1:8836".parse().unwrap();
    match probe_http(rtd_addr, "127.0.0.1:8836", "/api/v1/servers") {
        Ok(resp) if (200..300).contains(&resp.status) => match parse_rtd_directory_json(&resp.body) {
            Ok(parsed) => {
                snap.lobbies = parsed.lobbies;
                snap.total_players = parsed.total_players;
                snap.total_capacity = parsed.total_capacity;
                snap.avg_ping_ms = parsed.avg_ping_ms;
                snap.lobbies_status = "live".to_string();
                snap.probes_ok += 1;
            }
            Err(err) => {
                snap.lobbies_status = err;
            }
        },
        Ok(resp) => {
            snap.lobbies_status = format!("http-{}", resp.status);
        }
        Err(_) => {
            snap.lobbies_status = "unreachable".to_string();
        }
    }

    // 2..5. GameCult services
    let service_targets = [
        ("ghostlight", "Ghostlight", "127.0.0.1:8831", "/health"),
        ("streampixels", "StreamPixels", "127.0.0.1:8832", "/healthz"),
        ("bifrost", "Bifrost", "127.0.0.1:5080", "/healthz"),
        ("heimdall", "Heimdall", "127.0.0.1:4100", "/healthz"),
    ];
    for (key, label, addr_str, path) in service_targets {
        let addr: SocketAddr = addr_str.parse().unwrap();
        let (status, detail) = match probe_http(addr, addr_str, path) {
            Ok(resp) if (200..300).contains(&resp.status) => {
                snap.probes_ok += 1;
                ("up".to_string(), format!("{addr_str}{path} -> {}", resp.status))
            }
            Ok(resp) => (
                format!("http-{}", resp.status),
                format!("{addr_str}{path} -> {}", resp.status),
            ),
            Err(err) => ("unreachable".to_string(), err),
        };
        snap.game_services.push(StatusRow {
            key: key.to_string(),
            name: label.to_string(),
            status,
            detail,
        });
    }

    // 6..7. Forgejo (3300, 3310)
    for (key, label, addr_str) in [
        ("forgejo-3300", "Forgejo :3300", "127.0.0.1:3300"),
        ("forgejo-3310", "Forgejo :3310", "127.0.0.1:3310"),
    ] {
        let addr: SocketAddr = addr_str.parse().unwrap();
        let (status, detail) = match probe_http(addr, addr_str, "/api/v1/version") {
            Ok(resp) if (200..300).contains(&resp.status) => {
                snap.probes_ok += 1;
                let ver = serde_json::from_slice::<ForgejoVersion>(&resp.body)
                    .ok()
                    .and_then(|v| v.version)
                    .unwrap_or_else(|| "unknown".to_string());
                if snap.forgejo_version.is_none() {
                    snap.forgejo_version = Some(ver.clone());
                }
                ("up".to_string(), format!("v{ver}"))
            }
            Ok(resp) => (
                format!("http-{}", resp.status),
                format!("{addr_str} -> {}", resp.status),
            ),
            Err(err) => ("unreachable".to_string(), err),
        };
        snap.forge_checks.push(StatusRow {
            key: key.to_string(),
            name: label.to_string(),
            status,
            detail,
        });
    }

    // 8. Qdrant (6333)
    let qdrant_addr: SocketAddr = "127.0.0.1:6333".parse().unwrap();
    match probe_http(qdrant_addr, "127.0.0.1:6333", "/collections") {
        Ok(resp) if (200..300).contains(&resp.status) => {
            snap.probes_ok += 1;
            snap.qdrant_ok = true;
            let count = serde_json::from_slice::<QdrantCollectionsResp>(&resp.body)
                .ok()
                .and_then(|r| r.result)
                .map(|r| r.collections.len());
            snap.qdrant_summary = match count {
                Some(n) => format!("Qdrant: {n} collections (green)"),
                None => "Qdrant: reachable (200 OK)".to_string(),
            };
        }
        Ok(resp) => {
            snap.qdrant_summary = format!("Qdrant: http-{}", resp.status);
        }
        Err(_) => {
            snap.qdrant_summary = "Qdrant: unreachable".to_string();
        }
    }

    snap
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn spawn_once(reply: &'static [u8]) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            if let Ok((mut sock, _)) = listener.accept() {
                let mut req = [0u8; 1024];
                let _ = sock.read(&mut req);
                let _ = sock.write_all(reply);
                let _ = sock.flush();
            }
        });
        addr
    }

    #[test]
    fn rtd_directory_json_and_http_probe() {
        let body_arr = r#"[{"name":"EU Dust #1","humans":5,"maxHumans":16,"pingMs":22,"region":"eu-central"}]"#;
        let resp_arr = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body_arr.len(),
            body_arr
        );
        let addr1 = spawn_once(Box::leak(resp_arr.into_boxed_str()).as_bytes());
        let got1 = probe_http(addr1, "127.0.0.1", "/api/v1/servers").unwrap();
        assert_eq!(got1.status, 200);
        let parsed1 = parse_rtd_directory_json(&got1.body).unwrap();
        assert_eq!(parsed1.lobbies.len(), 1);
        assert_eq!(parsed1.lobbies[0].name, "EU Dust #1");
        assert_eq!(parsed1.lobbies[0].capacity_bar, "5/16 (31%)");
        assert_eq!(format_capacity_bar(0, 0), "0/0");
        assert_eq!(parsed1.lobbies[0].ping, "22ms");
        assert_eq!(parsed1.total_players, 5);
        assert_eq!(parsed1.total_capacity, 16);
        assert_eq!(parsed1.avg_ping_ms, Some(22));

        let body_obj = r#"{"servers":[{"id":"na-1","current_humans":3,"max_humans":12,"ping_ms":41}]}"#;
        let chunked = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{}\r\n0\r\n\r\n",
            body_obj.len(),
            body_obj
        );
        let addr2 = spawn_once(Box::leak(chunked.into_boxed_str()).as_bytes());
        let got2 = probe_http(addr2, "127.0.0.1", "/api/v1/servers").unwrap();
        assert_eq!(got2.status, 200);
        let parsed2 = parse_rtd_directory_json(&got2.body).unwrap();
        assert_eq!(parsed2.lobbies.len(), 1);
        assert_eq!(parsed2.lobbies[0].name, "na-1");
        assert!(parsed2.lobbies[0].capacity_bar.contains("3/12"));
        assert_eq!(parsed2.lobbies[0].ping, "41ms");

        let live_json = br#"[
            {"serverId":"55e37149-1111-2222-3333-444455556666","name":"Yggdrasil Sion Lobby","map":"sion","humans":0,"maxHumans":12,"phase":"Lobby"},
            {"serverId":"srv-only-1","humans":2,"maxHumans":8},
            {"humans":1,"maxHumans":4}
        ]"#;
        let live_parsed = parse_rtd_directory_json(live_json).unwrap();
        assert_eq!(live_parsed.lobbies.len(), 3);
        assert_eq!(live_parsed.lobbies[0].name, "Yggdrasil Sion Lobby");
        assert!(live_parsed.lobbies[0].capacity_bar.contains("0/12"));
        assert!(live_parsed.lobbies[0].detail.contains("sion"));
        assert_eq!(live_parsed.lobbies[1].name, "srv-only-1");
        assert_eq!(live_parsed.lobbies[2].name, "unknown");
        assert_eq!(live_parsed.total_players, 3);
        assert_eq!(live_parsed.total_capacity, 24);

        let bad = parse_rtd_directory_json(b"{not-valid-json");
        assert!(bad.is_err());
        assert!(bad.unwrap_err().contains("parse-error"));

        let dead_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_addr = dead_listener.local_addr().unwrap();
        drop(dead_listener);
        assert!(probe_http(dead_addr, "127.0.0.1", "/healthz").is_err());
    }
}
