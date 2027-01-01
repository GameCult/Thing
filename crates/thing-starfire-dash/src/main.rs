//! Binary entrypoint for `starfire-dash`.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use chrono::Utc;
use thing_starfire_dash::collect::demo::DemoGenerator;
use thing_starfire_dash::collect::{CollectorConfig, LiveCollector, spawn_collector_loop};
use thing_starfire_dash::net_guard::validate_bind_addr;
use thing_starfire_dash::provider::StarfireWidgetProvider;
use thing_starfire_dash::server::{ClientHub, ServerConfig, is_valid_allowed_origin, serve_with_config};

struct CliArgs {
    bind: SocketAddr,
    allow_non_private: bool,
    allowed_origins: Vec<String>,
    demo: bool,
    agy_db: PathBuf,
    agy_brain_dir: PathBuf,
    jobs_dir: PathBuf,
}

fn parse_args() -> Result<Option<CliArgs>> {
    let defaults = CollectorConfig::default();
    let mut bind: SocketAddr = "127.0.0.1:18891".parse().unwrap();
    let mut allow_non_private = false;
    let mut allowed_origins = Vec::new();
    let mut demo = false;
    let mut agy_db = defaults.agy_db;
    let mut agy_brain_dir = defaults.agy_brain_dir;
    let mut jobs_dir = defaults.jobs_dir;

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
                bind = val
                    .parse()
                    .with_context(|| format!("invalid --bind address {val:?}"))?;
            }
            "--agy-db" => {
                let val = args.next().context("--agy-db requires <path>")?;
                agy_db = PathBuf::from(val);
            }
            "--agy-brain-dir" => {
                let val = args.next().context("--agy-brain-dir requires <path>")?;
                agy_brain_dir = PathBuf::from(val);
            }
            "--jobs-dir" => {
                let val = args.next().context("--jobs-dir requires <path>")?;
                jobs_dir = PathBuf::from(val);
            }
            other => bail!("unknown argument {other:?} (try --help)"),
        }
    }

    Ok(Some(CliArgs {
        bind,
        allow_non_private,
        allowed_origins,
        demo,
        agy_db,
        agy_brain_dir,
        jobs_dir,
    }))
}

fn print_help() {
    let defaults = CollectorConfig::default();
    println!(
        "starfire-dash — standalone local Starfire Thing 3 widget provider for Ansuz\n\
         \n\
         USAGE:\n\
         \tstarfire-dash [OPTIONS]\n\
         \n\
         OPTIONS:\n\
         \t--bind <addr:port>      Bind address (default: 127.0.0.1:18891; rejects non-loopback)\n\
         \t--allow-non-private     Permit binding non-loopback address\n\
         \t--allowed-origin <orig> Repeatable WebSocket origin allowlist entry (e.g. https://dash.example.com)\n\
         \t--agy-db <path>         Antigravity conversation_summaries.db (default: {})\n\
         \t--agy-brain-dir <path>  Antigravity brain dir (default: {})\n\
         \t--jobs-dir <path>       Background jobs JSON dir (default: {})\n\
         \t--demo                  Deterministic synthetic telemetry (zero DB/process/GPU IO)\n\
         \t-h, --help              Show this help message",
        defaults.agy_db.display(),
        defaults.agy_brain_dir.display(),
        defaults.jobs_dir.display()
    );
}

fn main() -> Result<()> {
    let Some(cli) = parse_args()? else {
        return Ok(());
    };

    let bind_addr = validate_bind_addr(cli.bind, cli.allow_non_private)?;

    let cfg = CollectorConfig {
        demo: cli.demo,
        agy_db: cli.agy_db,
        agy_brain_dir: cli.agy_brain_dir,
        jobs_dir: cli.jobs_dir,
    };

    let now_s = Utc::now().timestamp();
    let initial_source = if cfg.demo {
        DemoGenerator::new().next_source(now_s)
    } else {
        LiveCollector::new(cfg.clone()).poll_once(now_s)
    };

    let provider = Arc::new(Mutex::new(StarfireWidgetProvider::new(initial_source)?));
    let hub = Arc::new(ClientHub::new());
    let shutdown = Arc::new(AtomicBool::new(false));

    let provider_for_loop = Arc::clone(&provider);
    let hub_for_loop = Arc::clone(&hub);
    let collector_handle = spawn_collector_loop(cfg, Arc::clone(&shutdown), move |source| {
        let mut guard = provider_for_loop.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(frames) = guard.apply_source(source) {
            hub_for_loop.broadcast(&frames);
        }
    });

    eprintln!(
        "starfire-dash listening on http://{bind_addr}/ (ws://{bind_addr}/ws, ws://{bind_addr}/ws?mode=widgets, demo={})",
        cli.demo
    );
    let serve_res = serve_with_config(
        bind_addr,
        provider,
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
