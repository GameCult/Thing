use std::io::Write;
use std::process::ExitCode;

use log::{Level, LevelFilter, Metadata, Record};
use thing_native::app;
use thing_native::cli::{CliOptions, USAGE};

struct StderrLogger {
    max_level: LevelFilter,
}

impl log::Log for StderrLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= self.max_level
    }

    fn log(&self, record: &Record<'_>) {
        if self.enabled(record.metadata()) {
            let mut stderr = std::io::stderr().lock();
            let _ = writeln!(
                stderr,
                "[{} {}] {}",
                record.level(),
                record.target(),
                record.args()
            );
        }
    }

    fn flush(&self) {
        let _ = std::io::stderr().flush();
    }
}

fn init_logger() {
    let level = match std::env::var("RUST_LOG")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "off" => LevelFilter::Off,
        "error" => LevelFilter::Error,
        "info" => LevelFilter::Info,
        "debug" => LevelFilter::Debug,
        "trace" => LevelFilter::Trace,
        _ => LevelFilter::Warn,
    };
    let logger = Box::leak(Box::new(StderrLogger { max_level: level }));
    let _ = log::set_logger(logger);
    log::set_max_level(if level == LevelFilter::Off {
        LevelFilter::Off
    } else {
        let _ = Level::Error;
        level
    });
}

fn main() -> ExitCode {
    init_logger();
    let opts = match CliOptions::parse(std::env::args().skip(1)) {
        Ok(o) => o,
        Err(err) => {
            eprintln!("error: {err}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if opts.help {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if let Err(err) = app::run(opts) {
        eprintln!("thing-native failed: {err:#}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
