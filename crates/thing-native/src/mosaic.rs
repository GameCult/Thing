//! Multi-provider tile mosaic: `providers.toml` configuration, startup precedence,
//! isolated per-card `CardPort`, greedy `RowDense` bento layout, `RenderIr` composition,
//! host header bar, and `PromotedModal` geometry/overlays.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use thing_contract::{Rgba, WidgetSpan};
use crate::commands::rgba_u8;
use thing_core::layout::{Rect, TextLayout, TextRequest};
use thing_core::port::{
    Address, Change, Interest, Lookup, Prefix, StatePort, SubscriptionId,
};
use thing_core::render::{
    Affine2D, CornerRadii, FillPaint, Gradient, GradientKind, GradientStop, IrIndex, IrSpan,
    RenderIr, RenderOp, StrokeCap, StrokeJoin, TextRunRef,
};
use thing_core::theme::{Theme, fallback as fallback_color};
use thing_state::RecordStore;

use crate::backdrop::BackdropPanel;
use crate::cli::validate_ws_url;
use crate::commands::push_text_line_op;

pub const DEFAULT_GRID_COLUMNS: u16 = 5;
pub const DEFAULT_GRID_ROW_HEIGHT_PX: f32 = 214.0;
pub const DEFAULT_GRID_GAP_PX: f32 = 10.0;

pub const HOST_HEADER_TOP: f32 = 12.0;
pub const HOST_HEADER_MARGIN_X: f32 = 12.0;
pub const HOST_HEADER_HEIGHT: f32 = 48.0;
pub const HOST_HEADER_GAP: f32 = 10.0;
pub const HOST_HEADER_RIGHT_RESERVE: f32 = 164.0;
pub const HOST_HEADER_BOTTOM: f32 = HOST_HEADER_TOP + HOST_HEADER_HEIGHT;

#[derive(Clone, Debug, PartialEq)]
pub struct GridConfig {
    pub columns: u16,
    pub row_height_px: f32,
    pub gap_px: f32,
}

impl Default for GridConfig {
    fn default() -> Self {
        Self {
            columns: DEFAULT_GRID_COLUMNS,
            row_height_px: DEFAULT_GRID_ROW_HEIGHT_PX,
            gap_px: DEFAULT_GRID_GAP_PX,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderConfig {
    pub id: String,
    pub label: String,
    pub url: String,
    pub order: i32,
    pub enabled: bool,
    pub default_span: WidgetSpan,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProvidersConfig {
    pub grid: GridConfig,
    pub providers: Vec<ProviderConfig>,
}

#[derive(Deserialize, Default)]
struct RawGridConfig {
    columns: Option<u16>,
    row_height_px: Option<f32>,
    gap_px: Option<f32>,
}

#[derive(Deserialize)]
struct RawProviderConfig {
    id: String,
    label: String,
    url: String,
    order: Option<i32>,
    enabled: Option<bool>,
    default_span: Option<[u16; 2]>,
}

#[derive(Deserialize, Default)]
struct RawProvidersFile {
    #[serde(default)]
    grid: RawGridConfig,
    #[serde(default)]
    provider: Vec<RawProviderConfig>,
}

impl ProvidersConfig {
    pub fn single_url(url: String) -> Result<Self, String> {
        let trimmed = url.trim().to_owned();
        validate_ws_url(&trimmed)?;
        Ok(Self {
            grid: GridConfig::default(),
            providers: vec![ProviderConfig {
                id: "default".to_owned(),
                label: "Ansuz".to_owned(),
                url: trimmed,
                order: 0,
                enabled: true,
                default_span: WidgetSpan::s2x2(),
            }],
        })
    }

    pub fn from_file(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        Self::parse_toml(&text)
            .map_err(|e| format!("invalid providers config {}: {e}", path.display()))
    }

    pub fn parse_toml(src: &str) -> Result<Self, String> {
        let raw: RawProvidersFile =
            toml::from_str(src).map_err(|e| format!("TOML parse error: {e}"))?;

        let columns = raw
            .grid
            .columns
            .unwrap_or(DEFAULT_GRID_COLUMNS)
            .clamp(1, 6);
        let row_height_px = raw
            .grid
            .row_height_px
            .unwrap_or(DEFAULT_GRID_ROW_HEIGHT_PX);
        if !row_height_px.is_finite() {
            return Err("grid.row_height_px must be finite".into());
        }
        let row_height_px = row_height_px.max(64.0);
        let gap_px = raw.grid.gap_px.unwrap_or(DEFAULT_GRID_GAP_PX);
        if !gap_px.is_finite() {
            return Err("grid.gap_px must be finite".into());
        }
        let gap_px = gap_px.max(0.0);

        let mut seen_ids = HashSet::with_capacity(raw.provider.len());
        let mut enabled_providers = Vec::new();
        for (idx, p) in raw.provider.into_iter().enumerate() {
            let id = p.id.trim().to_owned();
            if id.is_empty() {
                return Err(format!("provider[{idx}] id cannot be empty"));
            }
            if !seen_ids.insert(id.clone()) {
                return Err(format!("duplicate provider id {id:?}"));
            }
            let label = p.label.trim().to_owned();
            if label.is_empty() {
                return Err(format!("provider {id:?} label cannot be empty"));
            }
            let url = p.url.trim().to_owned();
            validate_ws_url(&url).map_err(|e| format!("provider {id:?} url {e}"))?;
            let span_arr = p.default_span.unwrap_or([2, 2]);
            let default_span = WidgetSpan::new(i32::from(span_arr[0]), i32::from(span_arr[1]))
                .map_err(|e| format!("provider {id:?} default_span: {e}"))?;
            let order = p.order.unwrap_or(idx as i32);
            let enabled = p.enabled.unwrap_or(true);
            if enabled {
                enabled_providers.push(ProviderConfig {
                    id,
                    label,
                    url,
                    order,
                    enabled,
                    default_span,
                });
            }
        }

        if enabled_providers.is_empty() {
            return Err("providers config must contain at least one enabled provider".into());
        }
        enabled_providers.sort_by_key(|p| p.order);

        Ok(Self {
            grid: GridConfig {
                columns,
                row_height_px,
                gap_px,
            },
            providers: enabled_providers,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum StartupMode {
    Demo,
    Providers(ProvidersConfig),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TargetPlatform {
    Windows,
    Macos,
    Linux,
}

impl TargetPlatform {
    const fn current() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Macos
        } else {
            Self::Linux
        }
    }
}

fn providers_toml_path_for(
    platform: TargetPlatform,
    localappdata: Option<&std::ffi::OsStr>,
    xdg_config_home: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    let non_empty = |v: Option<&std::ffi::OsStr>| v.filter(|s| !s.is_empty()).map(PathBuf::from);
    let base = match platform {
        TargetPlatform::Windows => non_empty(localappdata)?,
        TargetPlatform::Macos => non_empty(home)?.join("Library").join("Application Support"),
        TargetPlatform::Linux => non_empty(xdg_config_home)
            .or_else(|| non_empty(home).map(|h| h.join(".config")))?,
    };
    Some(base.join("GameCult").join("Ansuz").join("providers.toml"))
}

pub fn default_providers_toml_path() -> Option<PathBuf> {
    let localappdata = std::env::var_os("LOCALAPPDATA");
    let xdg_config_home = std::env::var_os("XDG_CONFIG_HOME");
    let home = std::env::var_os("HOME");
    providers_toml_path_for(
        TargetPlatform::current(),
        localappdata.as_deref(),
        xdg_config_home.as_deref(),
        home.as_deref(),
    )
}

/// Resolve startup mode using exact 6-level precedence:
/// 1. `--demo`
/// 2. `--url <ws://|wss://...>`
/// 3. `--config <path>`
/// 4. Platform default `providers.toml` (only if `default_config_exists == true`)
/// 5. `$ANSUZ_URL`
/// 6. `DEFAULT_ANSUZ_URL`
#[allow(clippy::too_many_arguments)]
pub fn resolve_startup_mode<F>(
    demo: bool,
    explicit_url: Option<&str>,
    explicit_config: Option<&Path>,
    default_config_path: Option<&Path>,
    default_config_exists: bool,
    env_url: Option<&str>,
    default_url: &str,
    read_file: F,
) -> Result<StartupMode, String>
where
    F: FnOnce(&Path) -> Result<String, String>,
{
    if demo {
        return Ok(StartupMode::Demo);
    }
    if let Some(url) = explicit_url {
        validate_ws_url(url).map_err(|e| format!("--url {e}"))?;
        return Ok(StartupMode::Providers(ProvidersConfig::single_url(
            url.to_owned(),
        )?));
    }
    if let Some(path) = explicit_config {
        let text = read_file(path)?;
        let cfg = ProvidersConfig::parse_toml(&text)
            .map_err(|e| format!("invalid --config {}: {e}", path.display()))?;
        return Ok(StartupMode::Providers(cfg));
    }
    if default_config_exists {
        if let Some(path) = default_config_path {
            let text = read_file(path)?;
            let cfg = ProvidersConfig::parse_toml(&text)
                .map_err(|e| format!("invalid {}: {e}", path.display()))?;
            return Ok(StartupMode::Providers(cfg));
        }
    }
    if let Some(url) = env_url.map(str::trim).filter(|s| !s.is_empty()) {
        validate_ws_url(url).map_err(|e| format!("ANSUZ_URL {e}"))?;
        return Ok(StartupMode::Providers(ProvidersConfig::single_url(
            url.to_owned(),
        )?));
    }
    validate_ws_url(default_url)?;
    Ok(StartupMode::Providers(ProvidersConfig::single_url(
        default_url.to_owned(),
    )?))
}

#[derive(Clone, Debug, Default)]
pub struct CardPortState {
    pub subs: Vec<(SubscriptionId, Interest)>,
    pub store_subs: HashMap<SubscriptionId, SubscriptionId>,
    pub queue: VecDeque<Change>,
    pub next_sub: u64,
}

impl CardPortState {
    pub fn matches(&self, address: &Address) -> bool {
        self.subs.iter().any(|(_, i)| i.matches(address))
    }

    pub fn release_all(&mut self, store: &mut RecordStore) {
        for (_, store_sub) in self.store_subs.drain() {
            store.unsubscribe(store_sub);
        }
        self.subs.clear();
        self.queue.clear();
    }
}

pub struct CardPort<'a> {
    pub store: &'a mut RecordStore,
    pub state: &'a mut CardPortState,
}

impl StatePort for CardPort<'_> {
    fn read(&self, address: &Address) -> Lookup {
        self.store.read(address)
    }

    fn list(&self, prefix: &Prefix) -> Vec<Lookup> {
        self.store.list(prefix)
    }

    fn subscribe(&mut self, interest: Interest) -> SubscriptionId {
        let card_id = SubscriptionId(self.state.next_sub);
        self.state.next_sub = self.state.next_sub.wrapping_add(1);
        let store_id = self.store.subscribe(interest.clone());
        self.state.subs.push((card_id, interest));
        self.state.store_subs.insert(card_id, store_id);
        card_id
    }

    fn unsubscribe(&mut self, id: SubscriptionId) {
        self.state.subs.retain(|(sub_id, _)| *sub_id != id);
        if let Some(store_id) = self.state.store_subs.remove(&id) {
            self.store.unsubscribe(store_id);
        }
    }

    fn drain(&mut self) -> Vec<Change> {
        self.state.queue.drain(..).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BentoTileSpec<T> {
    pub payload: T,
    pub provider_order: i32,
    pub card_order: i32,
    pub card_id: String,
    pub span: WidgetSpan,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlacedTile<T> {
    pub payload: T,
    pub col: u16,
    pub row: u16,
    pub cols: u16,
    pub rows: u16,
    pub rect: Rect,
}

pub fn layout_bento<T>(
    area: Rect,
    grid: &GridConfig,
    mut tiles: Vec<BentoTileSpec<T>>,
) -> Vec<PlacedTile<T>> {
    tiles.sort_by(|a, b| {
        a.provider_order
            .cmp(&b.provider_order)
            .then_with(|| a.card_order.cmp(&b.card_order))
            .then_with(|| a.card_id.cmp(&b.card_id))
    });

    let total_cols = grid.columns.clamp(1, 6);
    let cols_usize = usize::from(total_cols);
    let gap = if grid.gap_px.is_finite() {
        grid.gap_px.max(0.0)
    } else {
        DEFAULT_GRID_GAP_PX
    };
    let row_h = if grid.row_height_px.is_finite() {
        grid.row_height_px.max(64.0)
    } else {
        DEFAULT_GRID_ROW_HEIGHT_PX
    };
    let area_w = area.w.max(1.0);
    let col_w = ((area_w - gap * f32::from(total_cols.saturating_sub(1))) / f32::from(total_cols))
        .max(1.0);

    let mut occupied: Vec<Vec<bool>> = Vec::new();
    let mut placed = Vec::with_capacity(tiles.len());

    for tile in tiles {
        let w_cols = (tile.span.cols.get() as u16).max(1).min(total_cols);
        let h_rows = (tile.span.rows.get() as u16).clamp(1, 6);
        let w_u = usize::from(w_cols);
        let h_u = usize::from(h_rows);

        let found_row;
        let found_col;
        let mut r = 0usize;
        'search: loop {
            while occupied.len() < r + h_u {
                occupied.push(vec![false; cols_usize]);
            }
            for c in 0..=(cols_usize - w_u) {
                let mut free = true;
                'check: for dr in 0..h_u {
                    for dc in 0..w_u {
                        if occupied[r + dr][c + dc] {
                            free = false;
                            break 'check;
                        }
                    }
                }
                if free {
                    found_row = r;
                    found_col = c;
                    break 'search;
                }
            }
            r += 1;
        }

        for dr in 0..h_u {
            for dc in 0..w_u {
                occupied[found_row + dr][found_col + dc] = true;
            }
        }

        let x = area.x + (found_col as f32) * (col_w + gap);
        let y = area.y + (found_row as f32) * (row_h + gap);
        let w = (w_cols as f32) * col_w + (w_cols.saturating_sub(1) as f32) * gap;
        let h = (h_rows as f32) * row_h + (h_rows.saturating_sub(1) as f32) * gap;

        placed.push(PlacedTile {
            payload: tile.payload,
            col: found_col as u16,
            row: found_row as u16,
            cols: w_cols,
            rows: h_rows,
            rect: Rect { x, y, w, h },
        });
    }

    placed
}

pub fn bento_content_height<T>(placed: &[PlacedTile<T>], area: Rect) -> f32 {
    placed
        .iter()
        .map(|t| (t.rect.y + t.rect.h - area.y).max(0.0))
        .fold(0.0_f32, f32::max)
}

pub fn mosaic_scrollbar_ops(ir: &mut RenderIr, area: Rect, content_h: f32, scroll_y: f32) {
    let max_scroll = (content_h - area.h).max(0.0);
    if max_scroll <= 0.0 || content_h <= 0.0 || area.h < 24.0 || area.w < 12.0 {
        return;
    }
    let thumb_h = ((area.h / content_h) * area.h).clamp(24.0, area.h);
    let ratio = (scroll_y / max_scroll).clamp(0.0, 1.0);
    let thumb_y = area.y + ratio * (area.h - thumb_h);
    let thumb_rect = Rect {
        x: area.x + area.w - 5.0,
        y: thumb_y,
        w: 4.0,
        h: thumb_h,
    };
    ir.push_op(RenderOp::FillRect {
        rect: thumb_rect,
        radii: CornerRadii::uniform(2.0),
        fill: FillPaint::Solid(rgba_u8(168, 188, 238, 130 )),
        shadow: None,
    });
}

pub fn mix_path_cache_key(provider_id: &str, surface_key: &str, k: u64) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;
    for &b in provider_id.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(PRIME);
    }
    h ^= 0xff;
    h = h.wrapping_mul(PRIME);
    for &b in surface_key.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(PRIME);
    }
    h ^= 0xff;
    h = h.wrapping_mul(PRIME);
    for b in k.to_le_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(PRIME);
    }
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

fn shift_span<T>(span: IrSpan<T>, base: u32) -> IrSpan<T> {
    if span.len == 0 {
        IrSpan::EMPTY
    } else {
        IrSpan::new(span.off + base, span.len)
    }
}

fn shift_fill(fill: FillPaint, grad_base: u32) -> FillPaint {
    match fill {
        FillPaint::Solid(c) => FillPaint::Solid(c),
        FillPaint::Gradient(idx) => FillPaint::Gradient(IrIndex::new(idx.index + grad_base)),
    }
}

fn shift_shadow(
    shadow: Option<IrIndex<thing_core::render::DropShadow>>,
    shadow_base: u32,
) -> Option<IrIndex<thing_core::render::DropShadow>> {
    shadow.map(|idx| IrIndex::new(idx.index + shadow_base))
}

pub fn merge_render_ir(
    dst: &mut RenderIr,
    src: &RenderIr,
    clip_rect: Rect,
    tx: f32,
    ty: f32,
    provider_id: &str,
    surface_key: &str,
) {
    let glyph_base = dst.glyphs.len() as u32;
    let point_base = dst.points.len() as u32;
    let path_base = dst.paths.len() as u32;
    let stop_base = dst.stops.len() as u32;
    let grad_base = dst.gradients.len() as u32;
    let shadow_base = dst.shadows.len() as u32;
    let axis_base = dst.axes.len() as u32;
    let str_base = dst.strings.len() as u32;

    dst.glyphs.extend_from_slice(&src.glyphs);
    dst.points.extend_from_slice(&src.points);
    dst.paths.extend_from_slice(&src.paths);
    dst.stops.extend_from_slice(&src.stops);
    for g in &src.gradients {
        dst.gradients.push(Gradient {
            kind: g.kind,
            stops: shift_span(g.stops, stop_base),
        });
    }
    dst.shadows.extend_from_slice(&src.shadows);
    dst.axes.extend_from_slice(&src.axes);
    dst.strings.push_str(&src.strings);

    dst.push_op(RenderOp::TransformPush {
        matrix: Affine2D::translate(tx, ty),
    });
    dst.push_op(RenderOp::ClipPush {
        rect: Rect {
            x: 0.0,
            y: 0.0,
            w: clip_rect.w.max(0.0),
            h: clip_rect.h.max(0.0),
        },
        radii: CornerRadii::ZERO,
    });

    for &op in &src.ops {
        let shifted = match op {
            RenderOp::FillRect {
                rect,
                radii,
                fill,
                shadow,
            } => RenderOp::FillRect {
                rect,
                radii,
                fill: shift_fill(fill, grad_base),
                shadow: shift_shadow(shadow, shadow_base),
            },
            RenderOp::StrokeRect {
                rect,
                radii,
                width,
                fill,
                shadow,
            } => RenderOp::StrokeRect {
                rect,
                radii,
                width,
                fill: shift_fill(fill, grad_base),
                shadow: shift_shadow(shadow, shadow_base),
            },
            RenderOp::Polyline {
                points,
                width,
                cap,
                join,
                color,
            } => RenderOp::Polyline {
                points: shift_span(points, point_base),
                width,
                cap,
                join,
                color,
            },
            RenderOp::Polygon { points, fill } => RenderOp::Polygon {
                points: shift_span(points, point_base),
                fill: shift_fill(fill, grad_base),
            },
            RenderOp::Path {
                origin,
                ops,
                cache_key,
                fill,
                stroke,
                stroke_paint,
                shadow,
            } => RenderOp::Path {
                origin,
                ops: shift_span(ops, path_base),
                cache_key: cache_key.map(|k| mix_path_cache_key(provider_id, surface_key, k)),
                fill: fill.map(|f| shift_fill(f, grad_base)),
                stroke,
                stroke_paint: stroke_paint.map(|f| shift_fill(f, grad_base)),
                shadow: shift_shadow(shadow, shadow_base),
            },
            RenderOp::Text {
                origin,
                run,
                color,
                shadow,
            } => {
                let shifted_run = match run {
                    TextRunRef::Glyphs {
                        font,
                        size,
                        glyphs,
                        axes,
                        palette,
                        synth,
                    } => TextRunRef::Glyphs {
                        font,
                        size,
                        glyphs: shift_span(glyphs, glyph_base),
                        axes: shift_span(axes, axis_base),
                        palette,
                        synth,
                    },
                };
                RenderOp::Text {
                    origin,
                    run: shifted_run,
                    color,
                    shadow: shift_shadow(shadow, shadow_base),
                }
            }
            RenderOp::Image { rect, uri, alt } => RenderOp::Image {
                rect,
                uri: shift_span(uri, str_base),
                alt: shift_span(alt, str_base),
            },
            RenderOp::Embed {
                rect,
                slot_kind,
                slot_id,
            } => RenderOp::Embed {
                rect,
                slot_kind: shift_span(slot_kind, str_base),
                slot_id: shift_span(slot_id, str_base),
            },
            other @ (RenderOp::ClipPush { .. }
            | RenderOp::ClipPop
            | RenderOp::TransformPush { .. }
            | RenderOp::TransformPop
            | RenderOp::OpacityPush { .. }
            | RenderOp::OpacityPop) => other,
        };
        dst.push_op(shifted);
    }

    dst.push_op(RenderOp::ClipPop);
    dst.push_op(RenderOp::TransformPop);
}

pub fn header_rect(vw: f32) -> Rect {
    Rect {
        x: HOST_HEADER_MARGIN_X,
        y: HOST_HEADER_TOP,
        w: (vw - HOST_HEADER_MARGIN_X * 2.0).max(1.0),
        h: HOST_HEADER_HEIGHT,
    }
}

pub fn mosaic_area(vw: f32, vh: f32, show_header: bool) -> Rect {
    if show_header {
        let y = HOST_HEADER_BOTTOM + HOST_HEADER_GAP;
        Rect {
            x: HOST_HEADER_MARGIN_X,
            y,
            w: (vw - HOST_HEADER_MARGIN_X * 2.0).max(1.0),
            h: (vh - y - HOST_HEADER_TOP).max(1.0),
        }
    } else {
        Rect {
            x: 0.0,
            y: 0.0,
            w: vw.max(1.0),
            h: vh.max(1.0),
        }
    }
}

pub fn modal_rect(vw: f32, vh: f32) -> Rect {
    let vw = vw.max(1.0);
    let vh = vh.max(1.0);
    let w = (vw - 80.0).clamp(300.0_f32.min(vw), 980.0).max(1.0);
    let h = (vh - 80.0).clamp(220.0_f32.min(vh), 720.0).max(1.0);
    Rect {
        x: ((vw - w) * 0.5).max(0.0),
        y: ((vh - h) * 0.5).max(0.0),
        w,
        h,
    }
}

pub fn modal_close_button_rect(modal: Rect) -> Rect {
    Rect {
        x: (modal.x + modal.w - 38.0).max(modal.x),
        y: modal.y + 10.0,
        w: 28.0,
        h: 28.0,
    }
}

pub fn rect_contains(rect: Rect, pos: (f32, f32)) -> bool {
    pos.0 >= rect.x
        && pos.0 < rect.x + rect.w
        && pos.1 >= rect.y
        && pos.1 < rect.y + rect.h
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderPillStatus {
    Live,
    Connecting,
    Reconnecting,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderPillInfo {
    pub label: String,
    pub status: ProviderPillStatus,
}

fn draw_text_line(
    ir: &mut RenderIr,
    origin: (f32, f32),
    text: &str,
    style_token: &str,
    color: Rgba,
    max_w: f32,
    theme: &Theme,
    mut measure_text: impl FnMut(&TextRequest, f32) -> TextLayout,
) -> f32 {
    let node = String::from("__ansuz_mosaic_label");
    let req = TextRequest {
        node: &node,
        text,
        style_token,
        wrap: false,
        max_lines: Some(1),
        ellipsis: false,
        geometry: true,
        axes: &[],
        features: &[],
        spans: &[],
    };
    let (axes, palette) = match theme.text.get(style_token) {
        Some(s) => (s.axes.as_slice(), s.palette),
        None => (&[][..], None),
    };
    let layout = measure_text(&req, max_w.max(1.0));
    if let Some(line) = layout.lines.into_iter().next() {
        let w = line.stops.last().map(|s| s.x).unwrap_or(0.0);
        push_text_line_op(ir, origin, line.runs, axes, palette, color, None);
        w
    } else {
        0.0
    }
}

pub fn host_header_ops(
    ir: &mut RenderIr,
    vw: f32,
    pills: &[ProviderPillInfo],
    theme: &Theme,
    mut measure_text: impl FnMut(&TextRequest, f32) -> TextLayout,
) {
    let rect = header_rect(vw);
    let radii = CornerRadii::uniform(14.0);
    let stops = ir.push_stops(&[
        GradientStop {
            offset: 0.0,
            color: rgba_u8(14, 20, 38, 184 ),
        },
        GradientStop {
            offset: 1.0,
            color: rgba_u8(8, 11, 22, 204 ),
        },
    ]);
    let grad = ir.push_gradient(Gradient {
        kind: GradientKind::Linear {
            start: (rect.x, rect.y),
            end: (rect.x, rect.y + rect.h),
        },
        stops,
    });
    let border = theme
        .color("thing.control.border")
        .unwrap_or(rgba_u8(96, 116, 164, 90 ));

    ir.push_op(RenderOp::ClipPush { rect, radii });
    ir.push_op(RenderOp::FillRect {
        rect,
        radii,
        fill: FillPaint::Gradient(grad),
        shadow: None,
    });
    ir.push_op(RenderOp::StrokeRect {
        rect,
        radii,
        width: 1.0,
        fill: FillPaint::Solid(border),
        shadow: None,
    });

    let title_color = rgba_u8(238, 242, 255, 255 );
    let max_right = (rect.x + rect.w - HOST_HEADER_RIGHT_RESERVE).max(rect.x + 80.0);
    let title_w = draw_text_line(
        ir,
        (rect.x + 16.0, rect.y + 14.0),
        "Ansuz",
        "title",
        title_color,
        120.0,
        theme,
        &mut measure_text,
    );

    let mut x = rect.x + 16.0 + title_w + 18.0;
    for pill in pills {
        if x + 64.0 > max_right {
            break;
        }
        let dot_color = match pill.status {
            ProviderPillStatus::Live => rgba_u8(52, 211, 153, 255 ),
            ProviderPillStatus::Connecting | ProviderPillStatus::Reconnecting => {
                rgba_u8(251, 191, 36, 255 )
            }
            ProviderPillStatus::Error => rgba_u8(248, 113, 113, 255 ),
        };
        let avail_w = (max_right - x - 26.0).max(24.0);
        let text_w = (pill.label.len() as f32 * 7.2).clamp(28.0, avail_w.min(150.0));
        let pill_w = (text_w + 28.0).min(max_right - x);
        if pill_w < 44.0 {
            break;
        }
        let pill_rect = Rect {
            x,
            y: rect.y + 11.0,
            w: pill_w,
            h: 26.0,
        };
        let pill_radii = CornerRadii::uniform(13.0);
        ir.push_op(RenderOp::FillRect {
            rect: pill_rect,
            radii: pill_radii,
            fill: FillPaint::Solid(rgba_u8(22, 28, 48, 205 )),
            shadow: None,
        });
        ir.push_op(RenderOp::StrokeRect {
            rect: pill_rect,
            radii: pill_radii,
            width: 1.0,
            fill: FillPaint::Solid(rgba_u8(90, 110, 155, 80 )),
            shadow: None,
        });
        ir.push_op(RenderOp::FillRect {
            rect: Rect {
                x: pill_rect.x + 9.0,
                y: pill_rect.y + 9.0,
                w: 8.0,
                h: 8.0,
            },
            radii: CornerRadii::uniform(4.0),
            fill: FillPaint::Solid(dot_color),
            shadow: None,
        });
        let _ = draw_text_line(
            ir,
            (pill_rect.x + 22.0, pill_rect.y + 5.0),
            &pill.label,
            "thing.text",
            rgba_u8(215, 224, 245, 245 ),
            pill_w - 28.0,
            theme,
            &mut measure_text,
        );
        x += pill_w + 8.0;
    }

    ir.push_op(RenderOp::ClipPop);
}

pub fn offline_tile_ops(
    ir: &mut RenderIr,
    rect: Rect,
    label: &str,
    status_text: &str,
    is_error: bool,
    theme: &Theme,
    mut measure_text: impl FnMut(&TextRequest, f32) -> TextLayout,
) {
    let radii = CornerRadii::uniform(14.0);
    let border = if is_error {
        rgba_u8(248, 113, 113, 180 )
    } else {
        theme
            .color("thing.control.border")
            .unwrap_or(rgba_u8(96, 116, 164, 90 ))
    };
    ir.push_op(RenderOp::ClipPush { rect, radii });
    ir.push_op(RenderOp::FillRect {
        rect,
        radii,
        fill: FillPaint::Solid(rgba_u8(12, 16, 30, 192 )),
        shadow: None,
    });
    ir.push_op(RenderOp::StrokeRect {
        rect,
        radii,
        width: 1.0,
        fill: FillPaint::Solid(border),
        shadow: None,
    });
    let fg = theme.color("thing.text").unwrap_or_else(fallback_color);
    let _ = draw_text_line(
        ir,
        (rect.x + 16.0, rect.y + 16.0),
        label,
        "title",
        fg,
        (rect.w - 32.0).max(1.0),
        theme,
        &mut measure_text,
    );
    let sub_fg = if is_error {
        rgba_u8(248, 150, 150, 245 )
    } else {
        rgba_u8(251, 191, 36, 240 )
    };
    let _ = draw_text_line(
        ir,
        (rect.x + 16.0, rect.y + 44.0),
        status_text,
        "thing.text",
        sub_fg,
        (rect.w - 32.0).max(1.0),
        theme,
        &mut measure_text,
    );
    ir.push_op(RenderOp::ClipPop);
}

pub fn reconnecting_badge_ops(
    ir: &mut RenderIr,
    tile_rect: Rect,
    theme: &Theme,
    mut measure_text: impl FnMut(&TextRequest, f32) -> TextLayout,
) {
    let badge_w = 104.0_f32.min((tile_rect.w - 16.0).max(20.0));
    let badge = Rect {
        x: (tile_rect.x + tile_rect.w - badge_w - 10.0).max(tile_rect.x + 8.0),
        y: tile_rect.y + 10.0,
        w: badge_w,
        h: 22.0,
    };
    let radii = CornerRadii::uniform(6.0);
    ir.push_op(RenderOp::FillRect {
        rect: badge,
        radii,
        fill: FillPaint::Solid(rgba_u8(42, 28, 10, 235 )),
        shadow: None,
    });
    ir.push_op(RenderOp::StrokeRect {
        rect: badge,
        radii,
        width: 1.0,
        fill: FillPaint::Solid(rgba_u8(251, 191, 36, 230 )),
        shadow: None,
    });
    let _ = draw_text_line(
        ir,
        (badge.x + 8.0, badge.y + 4.0),
        "RECONNECTING",
        "thing.text",
        rgba_u8(253, 224, 130, 255 ),
        (badge.w - 12.0).max(1.0),
        theme,
        &mut measure_text,
    );
}

pub fn modal_backdrop_panel(modal_rect_screen: Rect, dpr: f32) -> Option<BackdropPanel> {
    let dpr_safe = if dpr.is_finite() && dpr > 0.0 { dpr } else { 1.0 };
    if modal_rect_screen.w < 60.0 || modal_rect_screen.h < 32.0 {
        return None;
    }
    let pw = modal_rect_screen.w * dpr_safe;
    let ph = modal_rect_screen.h * dpr_safe;
    Some(BackdropPanel {
        x: modal_rect_screen.x * dpr_safe,
        y: modal_rect_screen.y * dpr_safe,
        w: pw,
        h: ph,
        radius: (14.0 * dpr_safe).clamp(0.0, 0.5 * pw.min(ph)),
    })
}

pub fn modal_scrim_ops(ir: &mut RenderIr, vw: f32, vh: f32) {
    ir.push_op(RenderOp::FillRect {
        rect: Rect {
            x: 0.0,
            y: 0.0,
            w: vw.max(1.0),
            h: vh.max(1.0),
        },
        radii: CornerRadii::ZERO,
        fill: FillPaint::Solid(rgba_u8(4, 6, 14, 160 )),
        shadow: None,
    });
}

pub fn modal_surface_ops(
    modal_ir: &mut RenderIr,
    modal_rect_screen: Rect,
    card_ir: &RenderIr,
    provider_id: &str,
    surface_key: &str,
    close_hovered: bool,
    theme: &Theme,
) {
    let local_rect = Rect {
        x: 0.0,
        y: 0.0,
        w: modal_rect_screen.w,
        h: modal_rect_screen.h,
    };
    let radii = CornerRadii::uniform(14.0);
    let border = theme
        .color("thing.focus")
        .unwrap_or(rgba_u8(120, 158, 255, 180 ));

    modal_ir.push_op(RenderOp::TransformPush {
        matrix: Affine2D::translate(modal_rect_screen.x, modal_rect_screen.y),
    });
    modal_ir.push_op(RenderOp::ClipPush {
        rect: local_rect,
        radii,
    });
    modal_ir.push_op(RenderOp::FillRect {
        rect: local_rect,
        radii,
        fill: FillPaint::Solid(rgba_u8(14, 18, 34, 215 )),
        shadow: None,
    });
    modal_ir.push_op(RenderOp::ClipPop);
    modal_ir.push_op(RenderOp::TransformPop);

    merge_render_ir(
        modal_ir,
        card_ir,
        local_rect,
        modal_rect_screen.x,
        modal_rect_screen.y,
        provider_id,
        surface_key,
    );

    let close_screen = modal_close_button_rect(modal_rect_screen);
    let close_local = Rect {
        x: close_screen.x - modal_rect_screen.x,
        y: close_screen.y - modal_rect_screen.y,
        w: close_screen.w,
        h: close_screen.h,
    };
    let close_radii = CornerRadii::uniform(6.0);
    let close_fill = if close_hovered {
        rgba_u8(196, 58, 68, 245 )
    } else {
        rgba_u8(24, 28, 48, 230 )
    };
    let fg = rgba_u8(245, 247, 255, 255 );

    modal_ir.push_op(RenderOp::TransformPush {
        matrix: Affine2D::translate(modal_rect_screen.x, modal_rect_screen.y),
    });
    modal_ir.push_op(RenderOp::StrokeRect {
        rect: local_rect,
        radii,
        width: 1.0,
        fill: FillPaint::Solid(border),
        shadow: None,
    });
    modal_ir.push_op(RenderOp::FillRect {
        rect: close_local,
        radii: close_radii,
        fill: FillPaint::Solid(close_fill),
        shadow: None,
    });
    modal_ir.push_op(RenderOp::StrokeRect {
        rect: close_local,
        radii: close_radii,
        width: 1.0,
        fill: FillPaint::Solid(border),
        shadow: None,
    });
    let cx = close_local.x + close_local.w * 0.5;
    let cy = close_local.y + close_local.h * 0.5;
    let p1 = modal_ir.push_points(&[(cx - 4.5, cy - 4.5), (cx + 4.5, cy + 4.5)]);
    let p2 = modal_ir.push_points(&[(cx + 4.5, cy - 4.5), (cx - 4.5, cy + 4.5)]);
    modal_ir.push_op(RenderOp::Polyline {
        points: p1,
        width: 1.5,
        cap: StrokeCap::Square,
        join: StrokeJoin::Miter,
        color: fg,
    });
    modal_ir.push_op(RenderOp::Polyline {
        points: p2,
        width: 1.5,
        cap: StrokeCap::Square,
        join: StrokeJoin::Miter,
        color: fg,
    });
    modal_ir.push_op(RenderOp::TransformPop);
}

#[cfg(test)]
mod tests {
    use super::*;
        use thing_core::layout::{FontAxis, FontTag, Glyph};
    use thing_core::render::{DropShadow, PathOp, StrokeStyle, validate};

    #[test]
    fn providers_toml_validates_schema_clamps_grid_and_rejects_bad_entries() {
        let valid = r#"
[grid]
columns = 12
row_height_px = 40
gap_px = -5

[[provider]]
id = "  alpha  "
label = " Alpha "
url = "ws://10.77.0.1:18890/ws"
order = 2
default_span = [3, 2]

[[provider]]
id = "beta"
label = "Beta"
url = "ws://10.77.0.2:18890/ws?mode=widgets"
order = 1

[[provider]]
id = "gamma"
label = "Gamma"
url = "ws://10.77.0.3:18890/ws"
enabled = false
"#;
        let cfg = ProvidersConfig::parse_toml(valid).unwrap();
        assert_eq!(cfg.grid.columns, 6);
        assert_eq!(cfg.grid.row_height_px, 64.0);
        assert_eq!(cfg.grid.gap_px, 0.0);
        assert_eq!(cfg.providers.len(), 2);
        assert_eq!(cfg.providers[0].id, "beta");
        assert_eq!(cfg.providers[0].default_span, WidgetSpan::s2x2());
        assert_eq!(cfg.providers[1].id, "alpha");
        assert_eq!(cfg.providers[1].default_span, WidgetSpan::s3x2());

        // Duplicate id
        assert!(
            ProvidersConfig::parse_toml(
                r#"
[[provider]]
id = "dup"
label = "A"
url = "ws://10.0.0.1/ws"
[[provider]]
id = " dup "
label = "B"
url = "ws://10.0.0.2/ws"
"#
            )
            .is_err()
        );
        // Empty id / label
        assert!(
            ProvidersConfig::parse_toml(
                r#"
[[provider]]
id = "   "
label = "A"
url = "ws://10.0.0.1/ws"
"#
            )
            .is_err()
        );
        assert!(
            ProvidersConfig::parse_toml(
                r#"
[[provider]]
id = "a"
label = "  "
url = "ws://10.0.0.1/ws"
"#
            )
            .is_err()
        );
        // Accepts wss:// URL and rejects non-ws/wss schemes
        let wss_cfg = ProvidersConfig::parse_toml(
            r#"
[[provider]]
id = "a"
label = "A"
url = "wss://10.0.0.1/ws"
"#,
        )
        .unwrap();
        assert_eq!(wss_cfg.providers[0].url, "wss://10.0.0.1/ws");

        assert!(
            ProvidersConfig::parse_toml(
                r#"
[[provider]]
id = "a"
label = "A"
url = "https://10.0.0.1/ws"
"#
            )
            .is_err()
        );
        // Invalid default_span (0 or >6)
        assert!(
            ProvidersConfig::parse_toml(
                r#"
[[provider]]
id = "a"
label = "A"
url = "ws://10.0.0.1/ws"
default_span = [0, 2]
"#
            )
            .is_err()
        );
        assert!(
            ProvidersConfig::parse_toml(
                r#"
[[provider]]
id = "a"
label = "A"
url = "ws://10.0.0.1/ws"
default_span = [2, 7]
"#
            )
            .is_err()
        );
        // 0 enabled providers
        assert!(
            ProvidersConfig::parse_toml(
                r#"
[[provider]]
id = "a"
label = "A"
url = "ws://10.0.0.1/ws"
enabled = false
"#
            )
            .is_err()
        );
    }

    #[test]
    fn startup_precedence_covers_all_6_levels_without_touching_real_localappdata() {
        let toml_explicit = r#"
[[provider]]
id = "explicit"
label = "Explicit"
url = "ws://10.77.0.11:18890/ws"
"#;
        let toml_default_cfg = r#"
[[provider]]
id = "appdata"
label = "AppData"
url = "ws://10.77.0.12:18890/ws"
"#;
        let explicit_p = Path::new("Z:\\fake\\explicit.toml");
        let appdata_p = Path::new("Z:\\fake\\GameCult\\Ansuz\\providers.toml");
        let default_url = "ws://10.77.0.1:18890/ws";

        // 1. --demo wins over everything
        let m1 = resolve_startup_mode(
            true,
            Some("ws://10.77.0.2/ws"),
            Some(explicit_p),
            Some(appdata_p),
            true,
            Some("ws://10.77.0.3/ws"),
            default_url,
            |_| unreachable!("--demo must not read config"),
        )
        .unwrap();
        assert_eq!(m1, StartupMode::Demo);

        // 2. --url wins over --config, default config, env, default
        let m2 = resolve_startup_mode(
            false,
            Some("ws://10.77.0.2/ws"),
            Some(explicit_p),
            Some(appdata_p),
            true,
            Some("ws://10.77.0.3/ws"),
            default_url,
            |_| unreachable!("--url must not read config"),
        )
        .unwrap();
        match m2 {
            StartupMode::Providers(cfg) => assert_eq!(cfg.providers[0].url, "ws://10.77.0.2/ws"),
            _ => panic!("expected providers"),
        }

        // 3. --config wins over default config, env, default; parse error fails loudly
        let m3 = resolve_startup_mode(
            false,
            None,
            Some(explicit_p),
            Some(appdata_p),
            true,
            Some("ws://10.77.0.3/ws"),
            default_url,
            |p| {
                assert_eq!(p, explicit_p);
                Ok(toml_explicit.to_owned())
            },
        )
        .unwrap();
        match m3 {
            StartupMode::Providers(cfg) => assert_eq!(cfg.providers[0].id, "explicit"),
            _ => panic!("expected providers"),
        }
        assert!(
            resolve_startup_mode(
                false,
                None,
                Some(explicit_p),
                Some(appdata_p),
                true,
                None,
                default_url,
                |_| Ok("not valid toml {{{".to_owned()),
            )
            .is_err()
        );

        // 4. default providers.toml when exists; parse error fails loudly
        let m4 = resolve_startup_mode(
            false,
            None,
            None,
            Some(appdata_p),
            true,
            Some("ws://10.77.0.3/ws"),
            default_url,
            |p| {
                assert_eq!(p, appdata_p);
                Ok(toml_default_cfg.to_owned())
            },
        )
        .unwrap();
        match m4 {
            StartupMode::Providers(cfg) => assert_eq!(cfg.providers[0].id, "appdata"),
            _ => panic!("expected providers"),
        }
        assert!(
            resolve_startup_mode(
                false,
                None,
                None,
                Some(appdata_p),
                true,
                Some("ws://10.77.0.3/ws"),
                default_url,
                |_| Ok("[[provider]]\nid=\"\"\n".to_owned()),
            )
            .is_err()
        );

        // 5. $ANSUZ_URL when default config does not exist
        let m5 = resolve_startup_mode(
            false,
            None,
            None,
            Some(appdata_p),
            false,
            Some("ws://10.77.0.3/ws"),
            default_url,
            |_| unreachable!("must not read missing default config"),
        )
        .unwrap();
        match m5 {
            StartupMode::Providers(cfg) => assert_eq!(cfg.providers[0].url, "ws://10.77.0.3/ws"),
            _ => panic!("expected providers"),
        }

        // 6. DEFAULT_ANSUZ_URL fallback
        let m6 = resolve_startup_mode(
            false,
            None,
            None,
            Some(appdata_p),
            false,
            None,
            default_url,
            |_| unreachable!("must not read missing default config"),
        )
        .unwrap();
        match m6 {
            StartupMode::Providers(cfg) => assert_eq!(cfg.providers[0].url, default_url),
            _ => panic!("expected providers"),
        }
    }

    #[test]
    fn layout_bento_clamps_wide_tiles_and_packs_row_dense() {
        let grid = GridConfig {
            columns: 3,
            row_height_px: 100.0,
            gap_px: 10.0,
        };
        let area = Rect {
            x: 10.0,
            y: 20.0,
            w: 320.0, // 3 cols * 100 + 2 * 10 = 320
            h: 500.0,
        };
        let tiles = vec![
            BentoTileSpec {
                payload: "wide",
                provider_order: 0,
                card_order: 0,
                card_id: "wide".into(),
                span: WidgetSpan::new(6, 1).unwrap(), // must clamp to 3!
            },
            BentoTileSpec {
                payload: "tall",
                provider_order: 0,
                card_order: 1,
                card_id: "tall".into(),
                span: WidgetSpan::new(1, 2).unwrap(),
            },
            BentoTileSpec {
                payload: "fill",
                provider_order: 0,
                card_order: 2,
                card_id: "fill".into(),
                span: WidgetSpan::new(2, 1).unwrap(),
            },
            BentoTileSpec {
                payload: "row2_fill",
                provider_order: 0,
                card_order: 3,
                card_id: "row2_fill".into(),
                span: WidgetSpan::new(2, 1).unwrap(),
            },
        ];
        let placed = layout_bento(area, &grid, tiles);
        assert_eq!(placed[0].cols, 3);
        assert_eq!((placed[0].col, placed[0].row), (0, 0));
        assert_eq!(placed[0].rect, Rect { x: 10.0, y: 20.0, w: 320.0, h: 100.0 });

        assert_eq!((placed[1].col, placed[1].row), (0, 1));
        assert_eq!(placed[1].rect, Rect { x: 10.0, y: 130.0, w: 100.0, h: 210.0 });

        assert_eq!((placed[2].col, placed[2].row), (1, 1));
        assert_eq!(placed[2].rect, Rect { x: 120.0, y: 130.0, w: 210.0, h: 100.0 });

        assert_eq!((placed[3].col, placed[3].row), (1, 2));
        assert_eq!(placed[3].rect, Rect { x: 120.0, y: 240.0, w: 210.0, h: 100.0 });
    }

    #[test]
    fn merge_render_ir_shifts_all_9_tables_nested_gradient_stops_and_mixes_cache_keys() {
        let mut dst = RenderIr::default();
        // Pre-populate all 9 tables in dst so every base offset is non-zero.
        let _ = dst.push_glyphs(&[Glyph { id: 1, x: 0.0, y: 0.0 }]);
        let _ = dst.push_points(&[(1.0, 2.0), (3.0, 4.0)]);
        let _ = dst.push_path_ops(&[PathOp::Close]);
        let dst_stops = dst.push_stops(&[GradientStop {
            offset: 0.0,
            color: rgba_u8(1, 2, 3, 255 ),
        }]);
        let _ = dst.push_gradient(Gradient {
            kind: GradientKind::Linear { start: (0.0, 0.0), end: (1.0, 0.0) },
            stops: dst_stops,
        });
        let _ = dst.push_shadow(DropShadow {
            offset: (1.0, 1.0),
            blur_px: 2.0,
            color: rgba_u8(0, 0, 0, 128 ),
        });
        let _ = dst.push_axes(&[FontAxis { tag: FontTag::WGHT, value: 400.0 }]);
        let _ = dst.push_str("base_str");

        let mut src = RenderIr::default();
        let src_glyphs = src.push_glyphs(&[Glyph { id: 42, x: 4.0, y: 5.0 }]);
        let src_pts = src.push_points(&[(10.0, 10.0), (20.0, 20.0), (15.0, 30.0)]);
        let src_paths = src.push_path_ops(&[
            PathOp::MoveTo { x: 0.0, y: 0.0 },
            PathOp::LineTo { x: 10.0, y: 10.0 },
            PathOp::Close,
        ]);
        let src_stops = src.push_stops(&[
            GradientStop { offset: 0.0, color: rgba_u8(10, 20, 30, 255 ) },
            GradientStop { offset: 1.0, color: rgba_u8(40, 50, 60, 255 ) },
        ]);
        let src_grad = src.push_gradient(Gradient {
            kind: GradientKind::Linear { start: (0.0, 0.0), end: (10.0, 10.0) },
            stops: src_stops,
        });
        let src_shadow = src.push_shadow(DropShadow {
            offset: (2.0, 3.0),
            blur_px: 4.0,
            color: rgba_u8(9, 9, 9, 200 ),
        });
        let src_axes = src.push_axes(&[FontAxis { tag: FontTag::WDTH, value: 87.5 }]);
        let src_uri = src.push_str("data:image/png;base64,AA==");
        let src_alt = src.push_str("alt");
        let src_kind = src.push_str("gl");
        let src_id = src.push_str("slot1");

        src.push_op(RenderOp::FillRect {
            rect: Rect { x: 0.0, y: 0.0, w: 40.0, h: 40.0 },
            radii: CornerRadii::ZERO,
            fill: FillPaint::Gradient(src_grad),
            shadow: Some(src_shadow),
        });
        src.push_op(RenderOp::Path {
            origin: (1.0, 2.0),
            ops: src_paths,
            cache_key: Some(0x1234_5678),
            fill: Some(FillPaint::Solid(rgba_u8(255, 0, 0, 255 ))),
            stroke: None::<StrokeStyle>,
            stroke_paint: None,
            shadow: Some(src_shadow),
        });
        src.push_op(RenderOp::Polygon {
            points: src_pts,
            fill: FillPaint::Gradient(src_grad),
        });
        src.push_op(RenderOp::Text {
            origin: (5.0, 6.0),
            run: TextRunRef::Glyphs {
                font: thing_core::layout::FontId(0),
                size: 14.0,
                glyphs: src_glyphs,
                axes: src_axes,
                palette: None,
                synth: 0,
            },
            color: rgba_u8(255, 255, 255, 255 ),
            shadow: Some(src_shadow),
        });
        src.push_op(RenderOp::Image {
            rect: Rect { x: 2.0, y: 2.0, w: 12.0, h: 12.0 },
            uri: src_uri,
            alt: src_alt,
        });
        src.push_op(RenderOp::Embed {
            rect: Rect { x: 4.0, y: 4.0, w: 20.0, h: 20.0 },
            slot_kind: src_kind,
            slot_id: src_id,
        });

        let clip = Rect { x: 100.0, y: 200.0, w: 300.0, h: 180.0 };
        merge_render_ir(
            &mut dst,
            &src,
            clip,
            clip.x,
            clip.y,
            "ygg.dash",
            "thing:surface:ygg.dash.traffic",
        );
        validate(&dst).expect("merged RenderIr must validate");

        // Verify nested gradient stops shifted by 1 (dst had 1 stop).
        let shifted_grad = dst.gradient(IrIndex::new(1)).unwrap();
        assert_eq!(shifted_grad.stops, IrSpan::new(1, 2));
        assert_eq!(
            dst.stops(shifted_grad.stops).unwrap()[0].color,
            rgba_u8(10, 20, 30, 255 )
        );

        // Verify deterministic cache_key mixing (same regardless of conn_id, distinct per surface/provider).
        let key_a = match dst.ops[3] {
            RenderOp::Path { cache_key, .. } => cache_key.unwrap(),
            other => panic!("unexpected op {other:?}"),
        };
        assert_eq!(
            key_a,
            mix_path_cache_key("ygg.dash", "thing:surface:ygg.dash.traffic", 0x1234_5678)
        );
        assert_ne!(
            key_a,
            mix_path_cache_key("other", "thing:surface:ygg.dash.traffic", 0x1234_5678)
        );
        assert_ne!(
            key_a,
            mix_path_cache_key("ygg.dash", "thing:surface:ygg.dash.host", 0x1234_5678)
        );
    }

    #[test]
    fn default_providers_toml_path_matches_platform_conventions() {
        use std::ffi::OsStr;

        // Windows: LOCALAPPDATA\GameCult\Ansuz\providers.toml
        assert_eq!(
            providers_toml_path_for(
                TargetPlatform::Windows,
                Some(OsStr::new("C:\\Users\\Alice\\AppData\\Local")),
                Some(OsStr::new("/ignored")),
                Some(OsStr::new("/home/alice")),
            ),
            Some(
                PathBuf::from("C:\\Users\\Alice\\AppData\\Local")
                    .join("GameCult")
                    .join("Ansuz")
                    .join("providers.toml")
            )
        );
        assert_eq!(
            providers_toml_path_for(TargetPlatform::Windows, Some(OsStr::new("")), None, None),
            None
        );

        // Linux: XDG_CONFIG_HOME overrides HOME/.config
        assert_eq!(
            providers_toml_path_for(
                TargetPlatform::Linux,
                None,
                Some(OsStr::new("/tmp/xdg-cfg")),
                Some(OsStr::new("/home/alice")),
            ),
            Some(
                PathBuf::from("/tmp/xdg-cfg")
                    .join("GameCult")
                    .join("Ansuz")
                    .join("providers.toml")
            )
        );
        // Linux: empty XDG_CONFIG_HOME falls back to $HOME/.config
        assert_eq!(
            providers_toml_path_for(
                TargetPlatform::Linux,
                None,
                Some(OsStr::new("")),
                Some(OsStr::new("/home/alice")),
            ),
            Some(
                PathBuf::from("/home/alice")
                    .join(".config")
                    .join("GameCult")
                    .join("Ansuz")
                    .join("providers.toml")
            )
        );
        assert_eq!(
            providers_toml_path_for(TargetPlatform::Linux, None, None, None),
            None
        );

        // macOS: $HOME/Library/Application Support/GameCult/Ansuz/providers.toml
        assert_eq!(
            providers_toml_path_for(
                TargetPlatform::Macos,
                None,
                Some(OsStr::new("/tmp/xdg-ignored")),
                Some(OsStr::new("/Users/alice")),
            ),
            Some(
                PathBuf::from("/Users/alice")
                    .join("Library")
                    .join("Application Support")
                    .join("GameCult")
                    .join("Ansuz")
                    .join("providers.toml")
            )
        );
        assert_eq!(
            providers_toml_path_for(TargetPlatform::Macos, None, None, Some(OsStr::new(""))),
            None
        );
    }
}
