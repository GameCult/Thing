//! Binary entrypoint for `yggdrasil-dash`.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use chrono::Utc;
use thing_yggdrasil_dash::collect::anubis::parse_anubis_endpoint;
use thing_yggdrasil_dash::collect::demo::DemoGenerator;
use thing_yggdrasil_dash::collect::mind_telemetry::DEFAULT_MIND_TELEMETRY_DIR;
use thing_yggdrasil_dash::collect::{CollectorConfig, LiveCollector, spawn_collector_loop};
use thing_yggdrasil_dash::net_guard::validate_bind_addr;
use thing_yggdrasil_dash::provider::{DashboardProvider, WidgetModeProvider};
use thing_yggdrasil_dash::server::{
    ClientHub, DashProviders, ServerConfig, WsMode, is_valid_allowed_origin, serve_with_config,
};

struct CliArgs {
    bind: SocketAddr,
    allow_non_private: bool,
    allowed_origins: Vec<String>,
    demo: bool,
    web_root: PathBuf,
    nginx_log: PathBuf,
    forge_passed_log: Option<PathBuf>,
    anubis_metrics: Vec<String>,
    geoip_country: Option<PathBuf>,
    geoip_asn: Option<PathBuf>,
    heartbeat_cc: PathBuf,
    incidents_cc: PathBuf,
    mind_telemetry_dir: PathBuf,
    no_face_journal: bool,
    stale_after_s: u64,
}

fn parse_args() -> Result<Option<CliArgs>> {
    let mut bind: SocketAddr = "127.0.0.1:18890".parse().unwrap();
    let mut allow_non_private = false;
    let mut allowed_origins = Vec::new();
    let mut demo = false;
    let mut web_root = PathBuf::from("packages/thing-web");
    let mut nginx_log = PathBuf::from("/var/log/nginx/access.log");
    let mut forge_passed_log: Option<PathBuf> = None;
    let mut anubis_metrics: Vec<String> = Vec::new();
    let mut geoip_country: Option<PathBuf> = None;
    let mut geoip_asn: Option<PathBuf> = None;
    let mut heartbeat_cc = PathBuf::from("/var/lib/mind-heartbeat/heartbeat.cc");
    let mut incidents_cc = PathBuf::from("/var/lib/gamecult/idunn-projection/incidents.cc");
    let mut mind_telemetry_dir = PathBuf::from(DEFAULT_MIND_TELEMETRY_DIR);
    let mut no_face_journal = false;
    let mut stale_after_s: u64 = 30;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                print_help();
                return Ok(None);
            }
            "--allow-non-private" => allow_non_private = true,
            "--allowed-origin" => {
                let val = args.next().context("--allowed-origin requires <ORIGIN>")?;
                if !is_valid_allowed_origin(&val) {
                    bail!(
                        "invalid --allowed-origin {val:?}: expected bare http:// or https:// origin"
                    );
                }
                allowed_origins.push(val);
            }
            "--demo" => demo = true,
            "--bind" => {
                let val = args.next().context("--bind requires <addr:port>")?;
                bind = val.parse().with_context(|| format!("invalid --bind address {val:?}"))?;
            }
            "--web-root" => {
                let val = args.next().context("--web-root requires <path>")?;
                web_root = PathBuf::from(val);
            }
            "--nginx-log" => {
                let val = args.next().context("--nginx-log requires <path>")?;
                nginx_log = PathBuf::from(val);
            }
            "--forge-passed-log" => {
                let val = args.next().context("--forge-passed-log requires <path>")?;
                forge_passed_log = Some(PathBuf::from(val));
            }
            "--anubis-metrics" => {
                let val = args.next().context("--anubis-metrics requires <url>")?;
                if let Err(err) = parse_anubis_endpoint(&val) {
                    bail!("invalid --anubis-metrics {val:?}: {err}");
                }
                anubis_metrics.push(val);
            }
            "--geoip-country" => {
                let val = args.next().context("--geoip-country requires <path>")?;
                geoip_country = Some(PathBuf::from(val));
            }
            "--geoip-asn" => {
                let val = args.next().context("--geoip-asn requires <path>")?;
                geoip_asn = Some(PathBuf::from(val));
            }
            "--heartbeat-cc" => {
                let val = args.next().context("--heartbeat-cc requires <path>")?;
                heartbeat_cc = PathBuf::from(val);
            }
            "--incidents-cc" => {
                let val = args.next().context("--incidents-cc requires <path>")?;
                incidents_cc = PathBuf::from(val);
            }
            "--mind-telemetry-dir" => {
                let val = args.next().context("--mind-telemetry-dir requires <path>")?;
                mind_telemetry_dir = PathBuf::from(val);
            }
            "--no-face-journal" => no_face_journal = true,
            "--stale-after-s" => {
                let val = args.next().context("--stale-after-s requires <seconds>")?;
                stale_after_s = val
                    .parse()
                    .with_context(|| format!("invalid --stale-after-s {val:?}"))?;
            }
            other => bail!("unknown argument {other:?} (try --help)"),
        }
    }

    Ok(Some(CliArgs {
        bind,
        allow_non_private,
        allowed_origins,
        demo,
        web_root,
        nginx_log,
        forge_passed_log,
        anubis_metrics,
        geoip_country,
        geoip_asn,
        heartbeat_cc,
        incidents_cc,
        mind_telemetry_dir,
        no_face_journal,
        stale_after_s,
    }))
}

fn print_help() {
    println!(
        "yggdrasil-dash — private-over-WireGuard Thing 3 Yggdrasil live dashboard\n\
         \n\
         USAGE:\n\
         \tyggdrasil-dash [OPTIONS]\n\
         \n\
         OPTIONS:\n\
         \t--bind <addr:port>         Bind address (default: 127.0.0.1:18890)\n\
         \t--allow-non-private        Permit binding non-private / wildcard IP\n\
         \t--allowed-origin <origin>  Repeatable WebSocket origin allowlist entry (e.g. https://dash.example.com)\n\
         \t--demo                     Emit animated synthetic telemetry\n\
         \t--web-root <path>          Static web assets root (default: packages/thing-web)\n\
         \t--nginx-log <path>         Nginx access log (default: /var/log/nginx/access.log)\n\
         \t--forge-passed-log <path>  Optional nginx forge-passed log (default: none)\n\
         \t--anubis-metrics <url>     Repeatable loopback Anubis /metrics URL (e.g. http://127.0.0.1:9093/metrics)\n\
         \t--geoip-country <path>     MaxMind/DB-IP Country .mmdb (requires --features geoip)\n\
         \t--geoip-asn <path>         MaxMind/DB-IP ASN .mmdb (requires --features geoip)\n\
         \t--heartbeat-cc <path>      Read-only heartbeat.cc path\n\
         \t--incidents-cc <path>      Read-only incidents.cc path\n\
         \t--mind-telemetry-dir <p>   Read-only mind-telemetry dir (default: /var/lib/gamecult/mind-telemetry)\n\
         \t--no-face-journal          Disable journalctl FaceActivityTracker polling\n\
         \t--stale-after-s <secs>     Stale threshold in seconds (default: 30)"
    );
}

fn main() -> Result<()> {
    let Some(cli) = parse_args()? else {
        return Ok(());
    };

    let bind_addr = validate_bind_addr(cli.bind, cli.allow_non_private)?;

    #[cfg(not(feature = "geoip"))]
    if cli.geoip_country.is_some() || cli.geoip_asn.is_some() {
        bail!(
            "--geoip-country / --geoip-asn passed, but yggdrasil-dash was built without \
             `--features geoip`; rebuild with `cargo build --release -p thing-yggdrasil-dash --features geoip`"
        );
    }

    let cfg = CollectorConfig {
        demo: cli.demo,
        nginx_log: cli.nginx_log,
        forge_passed_log: cli.forge_passed_log,
        anubis_metrics: cli.anubis_metrics,
        geoip_country: cli.geoip_country,
        geoip_asn: cli.geoip_asn,
        heartbeat_cc: cli.heartbeat_cc,
        incidents_cc: cli.incidents_cc,
        mind_telemetry_dir: cli.mind_telemetry_dir,
        no_face_journal: cli.no_face_journal,
        stale_after_s: cli.stale_after_s,
    };

    let now_s = Utc::now().timestamp();
    let initial_source = if cfg.demo {
        DemoGenerator::new().next_source(now_s)
    } else {
        LiveCollector::new(cfg.clone()).poll_once(now_s)
    };

    let standard_provider = Arc::new(Mutex::new(DashboardProvider::new(initial_source.clone())?));
    let widget_provider = Arc::new(Mutex::new(WidgetModeProvider::new(initial_source)?));
    let providers = DashProviders {
        standard: Arc::clone(&standard_provider),
        widgets: Arc::clone(&widget_provider),
    };
    let hub = Arc::new(ClientHub::new());
    let shutdown = Arc::new(AtomicBool::new(false));

    let std_for_collector = Arc::clone(&standard_provider);
    let wid_for_collector = Arc::clone(&widget_provider);
    let hub_for_collector = Arc::clone(&hub);
    let collector_handle =
        spawn_collector_loop(cfg, Arc::clone(&shutdown), move |source| {
            {
                let mut guard = std_for_collector.lock().unwrap_or_else(|e| e.into_inner());
                if let Ok(frames) = guard.apply_source(source.clone()) {
                    hub_for_collector.broadcast_mode(WsMode::Standard, &frames);
                }
            }
            {
                let mut guard = wid_for_collector.lock().unwrap_or_else(|e| e.into_inner());
                if let Ok(frames) = guard.apply_source(source) {
                    hub_for_collector.broadcast_mode(WsMode::Widgets, &frames);
                }
            }
        });

    eprintln!(
        "yggdrasil-dash listening on http://{bind_addr}/ (ws://{bind_addr}/ws, ws://{bind_addr}/ws?mode=widgets, demo={})",
        cli.demo
    );
    let serve_res = serve_with_config(
        bind_addr,
        cli.web_root,
        providers,
        hub,
        Arc::clone(&shutdown),
        ServerConfig {
            allowed_origins: cli.allowed_origins,
            ..ServerConfig::default()
        },
    );
    shutdown.store(true, Ordering::Relaxed);
    let _ = collector_handle.join();
    serve_res
}
