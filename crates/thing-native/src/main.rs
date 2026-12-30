use std::process::ExitCode;

use thing_native::app;
use thing_native::cli::{CliOptions, USAGE};

fn main() -> ExitCode {
    app::init_logger();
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
