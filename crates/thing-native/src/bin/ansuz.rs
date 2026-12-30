#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::process::ExitCode;

use thing_native::app;
use thing_native::cli::{CliOptions, validate_ws_url};

const DEFAULT_ANSUZ_URL: &str = "ws://10.77.0.1:18890/ws";
const ANSUZ_APP_ID: &str = "GameCult.Ansuz";
const UNSET_URL_SENTINEL: &str = "\0ansuz-env-or-default";

const ANSUZ_USAGE: &str = "\
Usage: ansuz [OPTIONS]

Defaults:
  Live widget mode (--widget --acrylic), 1280x760, title \"Ansuz\",
  AppUserModelID \"GameCult.Ansuz\", endpoint ws://10.77.0.1:18890/ws (or $ANSUZ_URL).

Options:
  --url <ws://...>     Connect to a Thing 2 WebSocket provider (default: $ANSUZ_URL or ws://10.77.0.1:18890/ws)
  --demo               Run the offline dense bento showcase instead of connecting
  --font <path>        Register a font file (repeatable)
  --asset-dir <dir>    Allow local file:// / path Image URIs strictly inside <dir>
  --widget             Undecorated transparent widget with 6px edge resize and drag move (default: on)
  --acrylic            Enable Windows 11 Acrylic translucency (default: on)
  --opacity <0..=1>    Window opacity (default: 1.0)
  --always-on-top      Keep window above normal windows
  --always-on-bottom   Keep window below normal windows
  --skip-taskbar       Hide window from taskbar (Windows)
  --width <px>         Initial logical width (default: 1280)
  --height <px>        Initial logical height (default: 760)
  --x <px>             Initial window X position
  --y <px>             Initial window Y position
  --title <text>       Window title (default: Ansuz)
  --app-id <id>        Windows AppUserModelID for taskbar grouping and pinning (default: GameCult.Ansuz)
  -h, --help           Show this help message
";

#[cfg(target_os = "windows")]
fn attach_parent_console() {
    use windows::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
        SetStdHandle,
    };
    unsafe {
        let prev_out = GetStdHandle(STD_OUTPUT_HANDLE)
            .ok()
            .filter(|h| !h.is_invalid());
        let prev_err = GetStdHandle(STD_ERROR_HANDLE)
            .ok()
            .filter(|h| !h.is_invalid());
        if prev_out.is_some() && prev_err.is_some() {
            return;
        }
        if AttachConsole(ATTACH_PARENT_PROCESS).is_ok() {
            if let Some(h) = prev_out {
                let _ = SetStdHandle(STD_OUTPUT_HANDLE, h);
            }
            if let Some(h) = prev_err {
                let _ = SetStdHandle(STD_ERROR_HANDLE, h);
            }
        }
    }
}

fn ansuz_defaults() -> CliOptions {
    CliOptions {
        url: Some(UNSET_URL_SENTINEL.to_owned()),
        widget: true,
        acrylic: true,
        width: 1280,
        height: 760,
        title: "Ansuz".to_owned(),
        app_id: Some(ANSUZ_APP_ID.to_owned()),
        use_ansuz_icon: true,
        ..CliOptions::default()
    }
}

fn parse_ansuz_args<I, S>(args: I, env_url: Option<&str>) -> Result<CliOptions, String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut opts = CliOptions::parse_with_defaults(ansuz_defaults(), args)?;
    if opts.help {
        if opts.url.as_deref() == Some(UNSET_URL_SENTINEL) {
            opts.url = None;
        }
        return Ok(opts);
    }
    if opts.url.as_deref() == Some(UNSET_URL_SENTINEL) {
        let url = match env_url.map(str::trim).filter(|s| !s.is_empty()) {
            Some(v) => {
                validate_ws_url(v).map_err(|e| format!("ANSUZ_URL {e}"))?;
                v.to_owned()
            }
            None => DEFAULT_ANSUZ_URL.to_owned(),
        };
        opts.url = Some(url);
    }
    Ok(opts)
}

fn main() -> ExitCode {
    app::init_logger();
    let env_url = std::env::var("ANSUZ_URL").ok();
    let opts = match parse_ansuz_args(std::env::args().skip(1), env_url.as_deref()) {
        Ok(o) => o,
        Err(err) => {
            #[cfg(target_os = "windows")]
            attach_parent_console();
            eprintln!("error: {err}\n\n{ANSUZ_USAGE}");
            return ExitCode::from(2);
        }
    };
    if opts.help {
        #[cfg(target_os = "windows")]
        attach_parent_console();
        print!("{ANSUZ_USAGE}");
        return ExitCode::SUCCESS;
    }
    if let Err(err) = app::run(opts) {
        #[cfg(target_os = "windows")]
        attach_parent_console();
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
    fn help_demo_and_explicit_url_succeed_when_env_ansuz_url_is_invalid() {
        let help = parse_ansuz_args(["--help"], Some("https://bad")).unwrap();
        assert!(help.help);
        assert!(help.url.is_none());

        let demo = parse_ansuz_args(["--demo"], Some("https://bad")).unwrap();
        assert!(demo.demo);
        assert!(demo.url.is_none());

        let explicit = parse_ansuz_args(["--url", "ws://127.0.0.1:18890/ws"], Some("https://bad"))
            .unwrap();
        assert_eq!(explicit.url.as_deref(), Some("ws://127.0.0.1:18890/ws"));
        assert!(!explicit.demo);

        // Passing the exact default URL explicitly still bypasses invalid ANSUZ_URL.
        let explicit_default =
            parse_ansuz_args(["--url", "ws://10.77.0.1:18890/ws"], Some("https://bad")).unwrap();
        assert_eq!(
            explicit_default.url.as_deref(),
            Some("ws://10.77.0.1:18890/ws")
        );
        assert!(!explicit_default.demo);

        assert!(ANSUZ_USAGE.contains("ws://10.77.0.1:18890/ws"));
        assert!(ANSUZ_USAGE.contains("ANSUZ_URL"));
        assert!(ANSUZ_USAGE.contains("1280"));
        assert!(ANSUZ_USAGE.contains("760"));
        assert!(ANSUZ_USAGE.contains("GameCult.Ansuz"));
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
