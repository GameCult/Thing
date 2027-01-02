#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::path::Path;
use std::process::ExitCode;

use thing_native::app;
use thing_native::cli::CliOptions;
use thing_native::mosaic::{StartupMode, default_providers_toml_path, resolve_startup_mode};

const DEFAULT_ANSUZ_URL: &str = "ws://10.77.0.1:18890/ws";
const ANSUZ_APP_ID: &str = "GameCult.Ansuz";

const ANSUZ_USAGE: &str = "\
Usage: ansuz [OPTIONS]

Defaults:
  Live widget mode (--widget --acrylic), 1280x760, title \"Ansuz\",
  AppUserModelID \"GameCult.Ansuz\", platform providers.toml
  (%LOCALAPPDATA%\\GameCult\\Ansuz\\providers.toml on Windows,
  $XDG_CONFIG_HOME or ~/.config/GameCult/Ansuz/providers.toml on Linux,
  ~/Library/Application Support/GameCult/Ansuz/providers.toml on macOS)
  if present, else $ANSUZ_URL or ws://10.77.0.1:18890/ws.

Options:
  --url <ws://|wss://...>  Connect to a single Thing 3 WebSocket provider
  --config <path>      Load multi-provider configuration from TOML file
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

fn parse_ansuz_args_with<I, S, F>(
    args: I,
    env_url: Option<&str>,
    default_config_path: Option<&Path>,
    default_config_exists: bool,
    read_file: F,
) -> Result<CliOptions, String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
    F: FnOnce(&Path) -> Result<String, String>,
{
    let mut opts = CliOptions::parse_flags_with_defaults(ansuz_defaults(), args)?;
    if opts.help {
        return Ok(opts);
    }

    match resolve_startup_mode(
        opts.demo,
        opts.url.as_deref(),
        opts.config.as_deref(),
        default_config_path,
        default_config_exists,
        env_url,
        DEFAULT_ANSUZ_URL,
        read_file,
    )? {
        StartupMode::Demo => {
            opts.demo = true;
            opts.url = None;
            opts.providers = None;
        }
        StartupMode::Providers(cfg) => {
            opts.demo = false;
            if cfg.providers.len() == 1 && cfg.providers[0].id == "default" {
                opts.url = Some(cfg.providers[0].url.clone());
            } else {
                opts.url = None;
            }
            opts.providers = Some(cfg);
        }
    }

    Ok(opts)
}

fn main() -> ExitCode {
    app::init_logger();
    let env_url = std::env::var("ANSUZ_URL").ok();
    let default_cfg_path = default_providers_toml_path();
    let default_cfg_exists = default_cfg_path.as_ref().is_some_and(|p| p.is_file());

    let opts = match parse_ansuz_args_with(
        std::env::args().skip(1),
        env_url.as_deref(),
        default_cfg_path.as_deref(),
        default_cfg_exists,
        |path| {
            std::fs::read_to_string(path)
                .map_err(|e| format!("failed to read {}: {e}", path.display()))
        },
    ) {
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
        let opts = parse_ansuz_args_with(
            Vec::<String>::new(),
            None,
            None,
            false,
            |_| unreachable!("no config file"),
        )
        .unwrap();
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
        let opts = parse_ansuz_args_with(
            ["--demo"],
            None,
            Some(Path::new("Z:\\fake\\providers.toml")),
            true,
            |_| unreachable!("--demo must not read providers.toml"),
        )
        .unwrap();
        assert!(opts.demo);
        assert!(opts.url.is_none());
        assert!(opts.providers.is_none());
        assert!(opts.widget);
        assert!(opts.acrylic);
        assert_eq!(opts.title, "Ansuz");
        assert_eq!(opts.app_id.as_deref(), Some("GameCult.Ansuz"));
        assert!(opts.use_ansuz_icon);
    }

    #[test]
    fn url_flag_overrides_config_env_and_default() {
        let opts = parse_ansuz_args_with(
            ["--url", "ws://127.0.0.1:19999/ws"],
            Some("ws://10.77.0.2:18890/ws"),
            Some(Path::new("Z:\\fake\\providers.toml")),
            true,
            |_| unreachable!("--url must not read providers.toml"),
        )
        .unwrap();
        assert_eq!(opts.url.as_deref(), Some("ws://127.0.0.1:19999/ws"));
        assert!(!opts.demo);
    }

    #[test]
    fn config_flag_and_localappdata_precedence() {
        let explicit_p = Path::new("Z:\\fake\\custom.toml");
        let appdata_p = Path::new("Z:\\fake\\GameCult\\Ansuz\\providers.toml");
        let toml_body = r#"
[[provider]]
id = "ygg"
label = "Yggdrasil"
url = "ws://10.77.0.1:18890/ws?mode=widgets"
"#;
        let opts_cfg = parse_ansuz_args_with(
            ["--config", "Z:\\fake\\custom.toml"],
            Some("ws://10.77.0.9:18890/ws"),
            Some(appdata_p),
            true,
            |p| {
                assert_eq!(p, explicit_p);
                Ok(toml_body.to_owned())
            },
        )
        .unwrap();
        assert!(!opts_cfg.demo);
        assert_eq!(opts_cfg.providers.as_ref().unwrap().providers[0].id, "ygg");

        let opts_appdata = parse_ansuz_args_with(
            Vec::<String>::new(),
            Some("ws://10.77.0.9:18890/ws"),
            Some(appdata_p),
            true,
            |p| {
                assert_eq!(p, appdata_p);
                Ok(toml_body.to_owned())
            },
        )
        .unwrap();
        assert!(!opts_appdata.demo);
        assert_eq!(opts_appdata.providers.as_ref().unwrap().providers[0].id, "ygg");
    }

    #[test]
    fn env_ansuz_url_overrides_default_and_rejects_invalid() {
        let opts = parse_ansuz_args_with(
            Vec::<String>::new(),
            Some("ws://10.77.0.9:18890/ws"),
            None,
            false,
            |_| unreachable!("no config"),
        )
        .unwrap();
        assert_eq!(opts.url.as_deref(), Some("ws://10.77.0.9:18890/ws"));
        assert!(!opts.demo);

        let blank = parse_ansuz_args_with(
            Vec::<String>::new(),
            Some("  "),
            None,
            false,
            |_| unreachable!("no config"),
        )
        .unwrap();
        assert_eq!(blank.url.as_deref(), Some("ws://10.77.0.1:18890/ws"));

        assert!(
            parse_ansuz_args_with(
                Vec::<String>::new(),
                Some("https://bad"),
                None,
                false,
                |_| unreachable!("no config"),
            )
            .is_err()
        );
    }

    #[test]
    fn help_demo_and_explicit_url_succeed_when_env_ansuz_url_is_invalid() {
        let help = parse_ansuz_args_with(
            ["--help"],
            Some("https://bad"),
            None,
            false,
            |_| unreachable!("help"),
        )
        .unwrap();
        assert!(help.help);
        assert!(help.url.is_none());

        let demo = parse_ansuz_args_with(
            ["--demo"],
            Some("https://bad"),
            None,
            false,
            |_| unreachable!("demo"),
        )
        .unwrap();
        assert!(demo.demo);
        assert!(demo.url.is_none());

        let explicit = parse_ansuz_args_with(
            ["--url", "ws://127.0.0.1:18890/ws"],
            Some("https://bad"),
            None,
            false,
            |_| unreachable!("url"),
        )
        .unwrap();
        assert_eq!(explicit.url.as_deref(), Some("ws://127.0.0.1:18890/ws"));
        assert!(!explicit.demo);

        let explicit_wss = parse_ansuz_args_with(
            ["--url", "wss://eureka.gamecult.org/ws"],
            Some("https://bad"),
            None,
            false,
            |_| unreachable!("url"),
        )
        .unwrap();
        assert_eq!(
            explicit_wss.url.as_deref(),
            Some("wss://eureka.gamecult.org/ws")
        );
        assert!(!explicit_wss.demo);

        assert!(ANSUZ_USAGE.contains("ws://10.77.0.1:18890/ws"));
        assert!(ANSUZ_USAGE.contains("ANSUZ_URL"));
        assert!(ANSUZ_USAGE.contains("providers.toml"));
        assert!(ANSUZ_USAGE.contains("--config"));
    }

    #[test]
    fn width_and_height_flags_override_defaults() {
        let opts = parse_ansuz_args_with(
            ["--width", "640", "--height=400", "--demo"],
            None,
            None,
            false,
            |_| unreachable!("demo"),
        )
        .unwrap();
        assert_eq!(opts.width, 640);
        assert_eq!(opts.height, 400);
        assert!(opts.demo);
        assert!(opts.url.is_none());
    }
}
