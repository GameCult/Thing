//! Minimal CLI argument parser for `thing-native` (std::env::args only, zero `clap`).

use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct CliOptions {
    pub url: Option<String>,
    pub config: Option<PathBuf>,
    pub providers: Option<crate::mosaic::ProvidersConfig>,
    pub demo: bool,
    pub fonts: Vec<PathBuf>,
    pub asset_dir: Option<PathBuf>,
    pub widget: bool,
    pub acrylic: bool,
    pub opacity: f32,
    pub always_on_top: bool,
    pub always_on_bottom: bool,
    pub skip_taskbar: bool,
    pub width: u32,
    pub height: u32,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub title: String,
    pub app_id: Option<String>,
    pub use_ansuz_icon: bool,
    pub help: bool,
}

impl Default for CliOptions {
    fn default() -> Self {
        Self {
            url: None,
            config: None,
            providers: None,
            demo: false,
            fonts: Vec::new(),
            asset_dir: None,
            widget: false,
            acrylic: false,
            opacity: 1.0,
            always_on_top: false,
            always_on_bottom: false,
            skip_taskbar: false,
            width: 960,
            height: 640,
            x: None,
            y: None,
            title: "Thing".to_owned(),
            app_id: None,
            use_ansuz_icon: false,
            help: false,
        }
    }
}

pub fn validate_ws_url(v: &str) -> Result<(), String> {
    if v.chars().any(char::is_whitespace) {
        return Err(format!("must be a ws:// or wss:// endpoint (got {v:?})"));
    }
    let rest = v
        .strip_prefix("ws://")
        .or_else(|| v.strip_prefix("wss://"))
        .ok_or_else(|| format!("must be a ws:// or wss:// endpoint (got {v:?})"))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = match authority.rsplit_once('@') {
        Some((_userinfo, after_at)) => after_at,
        None => authority,
    };
    let host = if let Some(after_open) = host_port.strip_prefix('[') {
        let Some((inside, after_close)) = after_open.split_once(']') else {
            return Err(format!("must be a ws:// or wss:// endpoint (got {v:?})"));
        };
        if !after_close.is_empty() && !after_close.starts_with(':') {
            return Err(format!("must be a ws:// or wss:// endpoint (got {v:?})"));
        }
        inside
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    if host.is_empty() {
        return Err(format!("must be a ws:// or wss:// endpoint (got {v:?})"));
    }
    Ok(())
}

pub const USAGE: &str = "\
Usage: thing-native [OPTIONS]

Options:
  --url <ws://|wss://...>  Connect to a Thing 3 WebSocket provider (e.g. ws://10.77.0.1:8080/ws or wss://host/ws)
  --config <path>      Load multi-provider configuration from TOML file
  --demo               Run the offline dense bento showcase (default when --url and --config are omitted)
  --font <path>        Register a font file (repeatable)
  --asset-dir <dir>    Allow local file:// / path Image URIs strictly inside <dir>
  --widget             Undecorated transparent widget with 6px edge resize and drag move
  --acrylic            Enable Windows 11 Acrylic translucency (graceful fallback elsewhere)
  --opacity <0..=1>    Window opacity (default: 1.0)
  --always-on-top      Keep window above normal windows
  --always-on-bottom   Keep window below normal windows
  --skip-taskbar       Hide window from taskbar (Windows)
  --width <px>         Initial logical width (default: 960)
  --height <px>        Initial logical height (default: 640)
  --x <px>             Initial window X position
  --y <px>             Initial window Y position
  --title <text>       Window title (default: Thing)
  --app-id <id>        Windows AppUserModelID for taskbar grouping and pinning
  -h, --help           Show this help message
";

impl CliOptions {
    pub fn parse<I, S>(args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::parse_with_defaults(Self::default(), args)
    }

    pub fn parse_with_defaults<I, S>(defaults: Self, args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut opts = Self::parse_flags_with_defaults(defaults, args)?;
        if !opts.help && opts.url.is_none() && opts.config.is_none() && opts.providers.is_none() {
            opts.demo = true;
        }
        Ok(opts)
    }

    pub fn parse_flags_with_defaults<I, S>(defaults: Self, args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut opts = defaults;
        let mut saw_url = false;
        let mut saw_demo = false;
        let mut saw_config = false;
        let raw: Vec<String> = args.into_iter().map(Into::into).collect();
        let mut i = 0usize;
        while i < raw.len() {
            let arg = &raw[i];
            let (flag, inline_val) = match arg.split_once('=') {
                Some((k, v)) if k.starts_with("--") => (k, Some(v.to_owned())),
                _ => (arg.as_str(), None),
            };

            let take_val = |i: &mut usize, inline: Option<String>, name: &str| -> Result<String, String> {
                if let Some(v) = inline {
                    return Ok(v);
                }
                *i += 1;
                raw.get(*i)
                    .cloned()
                    .ok_or_else(|| format!("missing value for {name}"))
            };

            match flag {
                "-h" | "--help" => {
                    if inline_val.is_some() {
                        return Err(format!("{flag} does not take a value"));
                    }
                    opts.help = true;
                }
                "--demo" => {
                    if inline_val.is_some() {
                        return Err("--demo does not take a value".into());
                    }
                    saw_demo = true;
                    opts.demo = true;
                    opts.url = None;
                }
                "--widget" => {
                    if inline_val.is_some() {
                        return Err("--widget does not take a value".into());
                    }
                    opts.widget = true;
                }
                "--acrylic" => {
                    if inline_val.is_some() {
                        return Err("--acrylic does not take a value".into());
                    }
                    opts.acrylic = true;
                }
                "--always-on-top" => {
                    if inline_val.is_some() {
                        return Err("--always-on-top does not take a value".into());
                    }
                    opts.always_on_top = true;
                }
                "--always-on-bottom" => {
                    if inline_val.is_some() {
                        return Err("--always-on-bottom does not take a value".into());
                    }
                    opts.always_on_bottom = true;
                }
                "--skip-taskbar" => {
                    if inline_val.is_some() {
                        return Err("--skip-taskbar does not take a value".into());
                    }
                    opts.skip_taskbar = true;
                }
                "--url" => {
                    let v = take_val(&mut i, inline_val, "--url")?;
                    validate_ws_url(&v).map_err(|e| format!("--url {e}"))?;
                    saw_url = true;
                    opts.url = Some(v);
                    opts.demo = false;
                }
                "--config" => {
                    let v = take_val(&mut i, inline_val, "--config")?;
                    if v.trim().is_empty() {
                        return Err("--config path cannot be empty".into());
                    }
                    saw_config = true;
                    opts.config = Some(PathBuf::from(v));
                    opts.demo = false;
                }
                "--font" => {
                    let v = take_val(&mut i, inline_val, "--font")?;
                    if v.is_empty() {
                        return Err("--font path cannot be empty".into());
                    }
                    opts.fonts.push(PathBuf::from(v));
                }
                "--asset-dir" => {
                    let v = take_val(&mut i, inline_val, "--asset-dir")?;
                    if v.is_empty() {
                        return Err("--asset-dir path cannot be empty".into());
                    }
                    opts.asset_dir = Some(PathBuf::from(v));
                }
                "--opacity" => {
                    let v = take_val(&mut i, inline_val, "--opacity")?;
                    let parsed: f32 = v
                        .parse()
                        .map_err(|_| format!("invalid --opacity value {v:?}"))?;
                    if !parsed.is_finite() || !(0.0..=1.0).contains(&parsed) {
                        return Err(format!("--opacity must be within 0.0..=1.0 (got {v:?})"));
                    }
                    opts.opacity = parsed;
                }
                "--width" => {
                    let v = take_val(&mut i, inline_val, "--width")?;
                    let parsed: u32 = v
                        .parse()
                        .map_err(|_| format!("invalid --width value {v:?}"))?;
                    if parsed == 0 {
                        return Err("--width must be greater than 0".into());
                    }
                    opts.width = parsed;
                }
                "--height" => {
                    let v = take_val(&mut i, inline_val, "--height")?;
                    let parsed: u32 = v
                        .parse()
                        .map_err(|_| format!("invalid --height value {v:?}"))?;
                    if parsed == 0 {
                        return Err("--height must be greater than 0".into());
                    }
                    opts.height = parsed;
                }
                "--x" => {
                    let v = take_val(&mut i, inline_val, "--x")?;
                    let parsed: i32 = v.parse().map_err(|_| format!("invalid --x value {v:?}"))?;
                    opts.x = Some(parsed);
                }
                "--y" => {
                    let v = take_val(&mut i, inline_val, "--y")?;
                    let parsed: i32 = v.parse().map_err(|_| format!("invalid --y value {v:?}"))?;
                    opts.y = Some(parsed);
                }
                "--title" => {
                    let v = take_val(&mut i, inline_val, "--title")?;
                    opts.title = v;
                }
                "--app-id" => {
                    let v = take_val(&mut i, inline_val, "--app-id")?;
                    if v.is_empty() {
                        return Err("--app-id cannot be empty".into());
                    }
                    opts.app_id = Some(v);
                }
                other => {
                    return Err(format!("unknown argument {other:?}"));
                }
            }
            i += 1;
        }

        if opts.always_on_top && opts.always_on_bottom {
            return Err("--always-on-top and --always-on-bottom cannot both be set".into());
        }
        if (saw_url && saw_demo) || (opts.url.is_some() && opts.demo) {
            return Err("--url and --demo cannot both be set".into());
        }
        if (saw_url && saw_config) || (opts.url.is_some() && opts.config.is_some()) {
            return Err("--url and --config cannot both be set".into());
        }
        if (saw_config && saw_demo) || (opts.config.is_some() && opts.demo) {
            return Err("--config and --demo cannot both be set".into());
        }
        if opts.app_id.as_deref() == Some("GameCult.Ansuz") {
            opts.use_ansuz_icon = true;
        }

        Ok(opts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_demo_when_no_url() {
        let opts = CliOptions::parse(Vec::<String>::new()).unwrap();
        assert!(opts.demo);
        assert!(opts.url.is_none());
        assert!(opts.fonts.is_empty());
        assert!(opts.asset_dir.is_none());
        assert_eq!(opts.width, 960);
        assert_eq!(opts.height, 640);
        assert_eq!(opts.opacity, 1.0);
        assert_eq!(opts.title, "Thing");
        assert!(opts.app_id.is_none());
        assert!(!opts.use_ansuz_icon);
        assert!(!opts.widget);
        assert!(!opts.acrylic);
        assert!(!opts.help);
    }

    #[test]
    fn parses_all_flags_and_equals_syntax() {
        let opts = CliOptions::parse([
            "--url=ws://10.77.0.1:18080/ws",
            "--font",
            "/tmp/a.ttf",
            "--font=/tmp/b.ttf",
            "--asset-dir=/tmp/assets",
            "--widget",
            "--acrylic",
            "--opacity=0.85",
            "--always-on-top",
            "--skip-taskbar",
            "--width",
            "1280",
            "--height=720",
            "--x",
            "-40",
            "--y=120",
            "--title",
            "Yggdrasil",
        ])
        .unwrap();
        assert_eq!(opts.url.as_deref(), Some("ws://10.77.0.1:18080/ws"));
        assert!(!opts.demo);
        assert_eq!(opts.fonts, vec![PathBuf::from("/tmp/a.ttf"), PathBuf::from("/tmp/b.ttf")]);
        assert_eq!(opts.asset_dir, Some(PathBuf::from("/tmp/assets")));
        assert!(opts.widget);
        assert!(opts.acrylic);
        assert!((opts.opacity - 0.85).abs() < 1e-6);
        assert!(opts.always_on_top);
        assert!(!opts.always_on_bottom);
        assert!(opts.skip_taskbar);
        assert_eq!(opts.width, 1280);
        assert_eq!(opts.height, 720);
        assert_eq!(opts.x, Some(-40));
        assert_eq!(opts.y, Some(120));
        assert_eq!(opts.title, "Yggdrasil");
    }

    #[test]
    fn rejects_invalid_combinations_and_values() {
        assert!(CliOptions::parse(["--help"]).unwrap().help);
        assert!(!CliOptions::parse(["-h"]).unwrap().demo);
        let wss = CliOptions::parse(["--url", "wss://example.com/ws"]).unwrap();
        assert_eq!(wss.url.as_deref(), Some("wss://example.com/ws"));
        assert!(!wss.demo);
        let wss_v6 = CliOptions::parse(["--url=wss://[::1]:8443/ws"]).unwrap();
        assert_eq!(wss_v6.url.as_deref(), Some("wss://[::1]:8443/ws"));
        assert!(CliOptions::parse(["--url", "http://example.com/ws"]).is_err());
        assert!(CliOptions::parse(["--url", "https://example.com/ws"]).is_err());
        assert!(CliOptions::parse(["--url", "ftp://example.com/ws"]).is_err());
        assert!(CliOptions::parse(["--url", "ws://"]).is_err());
        assert!(CliOptions::parse(["--url", "wss://"]).is_err());
        assert!(CliOptions::parse(["--url", "ws:///ws"]).is_err());
        assert!(CliOptions::parse(["--url", "wss:///ws"]).is_err());
        assert!(CliOptions::parse(["--url", "wss://:8443/ws"]).is_err());
        assert!(CliOptions::parse(["--url", "wss://[::1/ws"]).is_err());
        assert!(CliOptions::parse(["--url", "wss://[::1]evil/ws"]).is_err());
        assert!(CliOptions::parse(["--url", "wss://[]/ws"]).is_err());
        assert!(CliOptions::parse(["--url", "wss://user@:443/ws"]).is_err());
        assert!(CliOptions::parse(["--url", "wss://user@/ws"]).is_err());
        assert!(CliOptions::parse(["--url", "wss://example.com/a b"]).is_err());
        assert!(CliOptions::parse(["--url"]).is_err());
        assert!(CliOptions::parse(["--url", "ws://10.77.0.1:80/ws", "--demo"]).is_err());
        assert!(CliOptions::parse(["--always-on-top", "--always-on-bottom"]).is_err());
        assert!(CliOptions::parse(["--opacity", "1.5"]).is_err());
        assert!(CliOptions::parse(["--opacity", "-0.1"]).is_err());
        assert!(CliOptions::parse(["--opacity", "NaN"]).is_err());
        assert!(CliOptions::parse(["--width", "0"]).is_err());
        assert!(CliOptions::parse(["--height", "0"]).is_err());
        assert!(CliOptions::parse(["--x", "abc"]).is_err());
        assert!(CliOptions::parse(["--y", "abc"]).is_err());
        assert!(CliOptions::parse(["--font", ""]).is_err());
        assert!(CliOptions::parse(["--asset-dir", ""]).is_err());
        assert!(CliOptions::parse(["--asset-dir"]).is_err());
        assert!(CliOptions::parse(["--widget=1"]).is_err());
        assert!(CliOptions::parse(["-h=1"]).is_err());
        assert!(CliOptions::parse(["foo=bar"]).is_err());
        assert!(CliOptions::parse(["--unknown"]).is_err());
        assert!(CliOptions::parse(["--app-id", ""]).is_err());
        assert!(CliOptions::parse(["--app-id"]).is_err());
        assert!(CliOptions::parse(["--config", ""]).is_err());
        assert!(CliOptions::parse(["--config"]).is_err());

        let cfg = CliOptions::parse(["--config", "providers.toml"]).unwrap();
        assert_eq!(cfg.config, Some(PathBuf::from("providers.toml")));
        assert!(!cfg.demo);

        assert!(CliOptions::parse(["--url", "ws://10.77.0.1:80/ws", "--config", "p.toml"]).is_err());
        assert!(CliOptions::parse(["--config", "p.toml", "--demo"]).is_err());
    }

    #[test]
    fn app_id_controls_ansuz_icon_and_demo_clears_default_url() {
        let generic = CliOptions::parse(["--app-id", "GameCult.Custom"]).unwrap();
        assert_eq!(generic.app_id.as_deref(), Some("GameCult.Custom"));
        assert!(!generic.use_ansuz_icon);

        let ansuz = CliOptions::parse(["--app-id=GameCult.Ansuz"]).unwrap();
        assert_eq!(ansuz.app_id.as_deref(), Some("GameCult.Ansuz"));
        assert!(ansuz.use_ansuz_icon);

        let defaults = CliOptions {
            url: Some("ws://10.77.0.1:18890/ws".into()),
            widget: true,
            acrylic: true,
            width: 1280,
            height: 760,
            title: "Ansuz".into(),
            app_id: Some("GameCult.Ansuz".into()),
            use_ansuz_icon: true,
            ..CliOptions::default()
        };
        let demo_override = CliOptions::parse_with_defaults(defaults.clone(), ["--demo"]).unwrap();
        assert!(demo_override.demo);
        assert!(demo_override.url.is_none());
        assert!(demo_override.widget);
        assert!(demo_override.acrylic);

        assert!(CliOptions::parse_with_defaults(defaults, ["--demo", "--url", "ws://127.0.0.1:8080/ws"]).is_err());
    }
}
