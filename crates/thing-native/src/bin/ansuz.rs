#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::process::ExitCode;

use thing_native::app;
use thing_native::cli::{CliOptions, USAGE, validate_ws_url};

const DEFAULT_ANSUZ_URL: &str = "ws://10.77.0.1:18890/ws";
const ANSUZ_APP_ID: &str = "GameCult.Ansuz";

fn ansuz_defaults(env_url: Option<&str>) -> Result<CliOptions, String> {
    let url = match env_url.map(str::trim).filter(|s| !s.is_empty()) {
        Some(v) => {
            validate_ws_url(v).map_err(|e| format!("ANSUZ_URL {e}"))?;
            v.to_owned()
        }
        None => DEFAULT_ANSUZ_URL.to_owned(),
    };
    Ok(CliOptions {
        url: Some(url),
        widget: true,
        acrylic: true,
        width: 1280,
        height: 760,
        title: "Ansuz".to_owned(),
        app_id: Some(ANSUZ_APP_ID.to_owned()),
        use_ansuz_icon: true,
        ..CliOptions::default()
    })
}

fn parse_ansuz_args<I, S>(args: I, env_url: Option<&str>) -> Result<CliOptions, String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let defaults = ansuz_defaults(env_url)?;
    CliOptions::parse_with_defaults(defaults, args)
}

fn main() -> ExitCode {
    app::init_logger();
    let env_url = std::env::var("ANSUZ_URL").ok();
    let opts = match parse_ansuz_args(std::env::args().skip(1), env_url.as_deref()) {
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
        eprintln!("ansuz failed: {err:#}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_ansuz_live_widget() {
        let opts = parse_ansuz_args(Vec::<String>::new(), None).unwrap();
        assert_eq!(opts.url.as_deref(), Some("ws://10.77.0.1:18890/ws"));
        assert!(!opts.demo);
        assert!(opts.widget);
        assert!(opts.acrylic);
        assert_eq!(opts.title, "Ansuz");
        assert_eq!(opts.width, 1280);
        assert_eq!(opts.height, 760);
        assert_eq!(opts.app_id.as_deref(), Some("GameCult.Ansuz"));
        assert!(opts.use_ansuz_icon);
    }

    #[test]
    fn demo_flag_clears_default_url_cleanly() {
        let opts = parse_ansuz_args(["--demo"], None).unwrap();
        assert!(opts.demo);
        assert!(opts.url.is_none());
        assert!(opts.widget);
        assert!(opts.acrylic);
        assert_eq!(opts.title, "Ansuz");
        assert_eq!(opts.app_id.as_deref(), Some("GameCult.Ansuz"));
        assert!(opts.use_ansuz_icon);
    }

    #[test]
    fn url_flag_overrides_default_and_env_url() {
        let opts = parse_ansuz_args(
            ["--url", "ws://127.0.0.1:19999/ws"],
            Some("ws://10.77.0.2:18890/ws"),
        )
        .unwrap();
        assert_eq!(opts.url.as_deref(), Some("ws://127.0.0.1:19999/ws"));
        assert!(!opts.demo);
    }

    #[test]
    fn env_ansuz_url_overrides_default_and_rejects_invalid() {
        let opts = parse_ansuz_args(Vec::<String>::new(), Some("ws://10.77.0.9:18890/ws")).unwrap();
        assert_eq!(opts.url.as_deref(), Some("ws://10.77.0.9:18890/ws"));
        assert!(!opts.demo);

        // Blank env var falls back to default.
        let blank = parse_ansuz_args(Vec::<String>::new(), Some("  ")).unwrap();
        assert_eq!(blank.url.as_deref(), Some("ws://10.77.0.1:18890/ws"));

        assert!(parse_ansuz_args(Vec::<String>::new(), Some("https://bad")).is_err());
    }

    #[test]
    fn width_and_height_flags_override_defaults() {
        let opts = parse_ansuz_args(["--width", "640", "--height=400", "--demo"], None).unwrap();
        assert_eq!(opts.width, 640);
        assert_eq!(opts.height, 400);
        assert!(opts.demo);
        assert!(opts.url.is_none());
    }
}
