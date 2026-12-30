//! Declarative Ansuz / Yggdrasil Thing 2 `surface.v2` vector dashboard built via
//! `thing_contract::authoring`.
//!
//! Features obsidian glass cards, specular linear-gradient borders, elevation shadows, a live
//! 5-facet Escher Ansuz rune (`Resources/Icons/ansuz.svg`) in the header bar, vector radial arc
//! gauges (`PathOp::Arc`), proportional gradient bars, glowing gradient area sparklines, OpenType
//! `wght`/`tnum` typography, and an explicit 5-column gapless bento grid (`5×3`, 15/15 cells).
//!
//! All `PathNode`s strictly use `stroke: None` with `fill: Some(...)` and pre-expanded analytic
//! `PathOp`s (never `StrokeCap::Round` on `PathOp::Line`, never `PathNode { stroke: Some(_) }`)
//! to satisfy `thing-hbgpu` v2b and `RenderIr::validate`.

use std::f64::consts::{FRAC_PI_2, TAU};

use thing_contract::authoring::{
    ColorToken, FieldRef, IntoTextSource, ProviderSurface, Reply, StateHandle, TextToken,
    TreeScope, Ui, border_fill, border_solid, drop_shadow, edges, edges_xy, font_axis,
    font_feature, fr, linear_gradient, pct, px, rgba, size2, solid_fill,
};
use thing_contract::{
    Anchor, BoxStyle, ColorRef, ContentAlign, CornerRadii, Count, Dimension, DropShadow, Edges,
    FillPaint, FontAxis, FontFeature, ItemAlign, Overflow, Paint, PathArc, PathCircle, PathLine,
    PathLineTo, PathMoveTo, PathOp, PathRoundedRect, PlotMark, Position, ProviderId, Segment,
    StrokeCap, Version, Wrap,
};

use crate::model::{
    BadgeRow, CardSpan, DashboardMeta, DashboardSnapshot, ForgeFilterMode, ForgeWidget,
    GameServerRow, GamesWidget, HiddenWidgetRow, HostWidget, InspectorItemRow, InspectorState,
    InspectorTab, KEY_FORGE, KEY_GAMES, KEY_HOST, KEY_INSPECTOR, KEY_META, KEY_MIND,
    KEY_ORIGINS, KEY_TRAFFIC, KVRow, LayoutState, MindActivityRow, MindWidget, OriginsWidget,
    StatusRow, TimeWindow, TrafficWidget, WidgetId,
};
use crate::{PROVIDER_ID, SURFACE_LABEL};

pub const WIDGET_INSPECTOR_SURFACE_KEY: &str = "thing:surface:yggdrasil.dash.inspector";

// Deterministic static cache keys (disjoint namespaces; live sparklines/bars use `None`).
const CACHE_ANSUZ_BASE: i64 = 0x414E_5355_5A00_0001_u64 as i64;
const CACHE_ANSUZ_BG: i64 = 0x414E_5355_5A00_0010_u64 as i64;
const CACHE_ANSUZ_RIM: i64 = 0x414E_5355_5A00_0011_u64 as i64;
const CACHE_GAUGE_TRACK: i64 = 0x414E_5355_5A00_0100_u64 as i64;
const CACHE_GAUGE_ARC_BASE: i64 = 0x414E_5355_5A00_0200_u64 as i64;

/// Vector-driven surface snapshot subset whose change triggers a `SurfaceDocument` version bump.
#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceVectorState {
    pub active_window: TimeWindow,
    pub active_forge_filter: ForgeFilterMode,
    pub active_inspector: Option<InspectorTab>,
    pub alerts_count: u64,
    pub incidents_count: u64,
    pub failed_count: u64,
    pub traffic_rpm: Vec<f64>,
    pub traffic_human_pct: u8,
    pub forge_rpm: Vec<f64>,
    pub host_load: Vec<f64>,
    pub host_ram_pct: u8,
    pub host_disk_pct: u8,
    pub host_degraded: bool,
}

impl SurfaceVectorState {
    pub fn from_snapshot(
        window: TimeWindow,
        forge_filter: ForgeFilterMode,
        active_inspector: Option<InspectorTab>,
        snap: &DashboardSnapshot,
    ) -> Self {
        Self {
            active_window: window,
            active_forge_filter: forge_filter,
            active_inspector,
            alerts_count: snap.inspector.alerts_count,
            incidents_count: snap.inspector.incidents_count,
            failed_count: snap.inspector.failed_count,
            traffic_rpm: snap.traffic.rpm_series.clone(),
            traffic_human_pct: parse_pct_u8(&snap.traffic.human_pct_kpi),
            forge_rpm: snap.forge.rpm_series.clone(),
            host_load: snap.host.load_series.clone(),
            host_ram_pct: parse_pct_u8(&snap.host.ram_bar),
            host_disk_pct: parse_pct_u8(&snap.host.disk_bar),
            host_degraded: snap.host.has_failed_units,
        }
    }

    pub fn card_surface_equal(&self, id: WidgetId, other: &Self) -> bool {
        match id {
            WidgetId::Traffic => {
                self.active_window == other.active_window
                    && self.traffic_rpm == other.traffic_rpm
                    && self.traffic_human_pct == other.traffic_human_pct
            }
            WidgetId::Mind => self.alerts_count == other.alerts_count,
            WidgetId::Origins => true,
            WidgetId::Forge => {
                self.active_forge_filter == other.active_forge_filter
                    && self.forge_rpm == other.forge_rpm
            }
            WidgetId::Games => self.incidents_count == other.incidents_count,
            WidgetId::Host => {
                self.failed_count == other.failed_count
                    && self.host_load == other.host_load
                    && self.host_ram_pct == other.host_ram_pct
                    && self.host_disk_pct == other.host_disk_pct
                    && self.host_degraded == other.host_degraded
            }
        }
    }

    pub fn inspector_surface_equal(&self, other: &Self) -> bool {
        self.active_inspector.unwrap_or(InspectorTab::Alerts)
            == other.active_inspector.unwrap_or(InspectorTab::Alerts)
            && self.alerts_count == other.alerts_count
            && self.incidents_count == other.incidents_count
            && self.failed_count == other.failed_count
    }
}

fn parse_pct_u8(raw: &str) -> u8 {
    let trimmed = raw.trim().trim_end_matches('%').trim();
    trimmed
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v.round().clamp(0.0, 100.0) as u8)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Obsidian / Ice-Cyan / Cobalt / Indigo Material Palette
// ---------------------------------------------------------------------------

fn obsidian_glass_paint(grad_end_y: f64) -> Paint {
    Paint {
        background: Some(linear_gradient(
            0.0,
            0.0,
            0.0,
            grad_end_y,
            vec![
                (0.0, rgba(14, 20, 38, 184)),
                (1.0, rgba(8, 11, 22, 204)),
            ],
        )),
        border: Some(border_fill(
            linear_gradient(
                0.0,
                0.0,
                1920.0,
                1080.0,
                vec![
                    (0.0, rgba(125, 211, 252, 130)),
                    (0.5, rgba(59, 130, 246, 75)),
                    (1.0, rgba(99, 102, 241, 48)),
                ],
            ),
            1.0,
        )),
        radii: CornerRadii::uniform(14.0),
        shadow: Some(drop_shadow(0.0, 8.0, 18.0, rgba(0, 0, 0, 145))),
    }
}

fn header_glass_paint() -> Paint {
    obsidian_glass_paint(60.0)
}

fn card_glass_paint() -> Paint {
    obsidian_glass_paint(1080.0)
}

fn kpi_well_paint() -> Paint {
    Paint {
        background: Some(solid_fill(rgba(6, 9, 19, 185))),
        border: Some(border_solid(rgba(82, 108, 168, 80), 1.0)),
        radii: CornerRadii::uniform(8.0),
        shadow: None,
    }
}

fn plot_well_paint() -> Paint {
    Paint {
        background: Some(solid_fill(rgba(6, 9, 19, 195))),
        border: Some(border_solid(rgba(74, 98, 158, 78), 1.0)),
        radii: CornerRadii::uniform(8.0),
        shadow: None,
    }
}

fn service_chip_paint() -> Paint {
    Paint {
        background: Some(solid_fill(rgba(16, 22, 42, 210))),
        border: Some(border_solid(rgba(84, 110, 172, 95), 1.0)),
        radii: CornerRadii::uniform(5.0),
        shadow: None,
    }
}

fn widget_accent_colors(widget_id: WidgetId, host_degraded: bool) -> (ColorRef, ColorRef) {
    match widget_id {
        WidgetId::Traffic => (rgba(56, 189, 248, 255), rgba(2, 132, 199, 255)),
        WidgetId::Mind => (rgba(129, 140, 248, 255), rgba(79, 70, 229, 255)),
        WidgetId::Origins => (rgba(45, 212, 191, 255), rgba(14, 165, 233, 255)),
        WidgetId::Forge => (rgba(96, 165, 250, 255), rgba(59, 130, 246, 255)),
        WidgetId::Games => (rgba(251, 191, 36, 255), rgba(245, 158, 11, 255)),
        WidgetId::Host if host_degraded => (rgba(251, 113, 133, 255), rgba(225, 29, 72, 255)),
        WidgetId::Host => (rgba(52, 211, 153, 255), rgba(16, 185, 129, 255)),
    }
}

fn accent_bar_paint(c0: ColorRef, c1: ColorRef) -> Paint {
    Paint {
        background: Some(linear_gradient(
            0.0,
            0.0,
            1920.0,
            0.0,
            vec![(0.0, c0.clone()), (0.5, c1), (1.0, c0)],
        )),
        border: None,
        radii: CornerRadii::ZERO,
        shadow: None,
    }
}

fn emerald() -> ColorRef {
    rgba(16, 185, 129, 230)
}

fn amber() -> ColorRef {
    rgba(217, 119, 6, 235)
}

fn crimson() -> ColorRef {
    rgba(225, 29, 72, 235)
}

fn slate() -> ColorRef {
    rgba(42, 54, 92, 220)
}

fn one_line() -> Option<Count> {
    Count::new(1).ok()
}

fn wght_axis(weight: f64) -> Vec<FontAxis> {
    vec![font_axis("wght", weight)]
}

fn tnum_features() -> Vec<FontFeature> {
    vec![font_feature("tnum", 1)]
}

fn wght_tnum(weight: f64) -> (Vec<FontAxis>, Vec<FontFeature>) {
    (wght_axis(weight), tnum_features())
}

/// Typed command dispatched by the Forge Traffic filter toggle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForgeCommand {
    SetForgeFilter(ForgeFilterMode),
}

/// Shared mutable authoring context passed into `ProviderSurface::handle_invocation`.
#[derive(Clone, Debug)]
pub struct DashCtx {
    pub window: TimeWindow,
    pub forge_filter: ForgeFilterMode,
    pub layout: LayoutState,
    pub active_inspector: Option<InspectorTab>,
    pub widget_mode: bool,
    pub window_changed: bool,
    pub forge_filter_changed: bool,
    pub inspector_changed: bool,
    pub needs_rebuild: bool,
}

impl DashCtx {
    pub fn new(window: TimeWindow, layout: LayoutState) -> Self {
        Self {
            window,
            forge_filter: ForgeFilterMode::Filtered,
            layout,
            active_inspector: None,
            widget_mode: false,
            window_changed: false,
            forge_filter_changed: false,
            inspector_changed: false,
            needs_rebuild: false,
        }
    }

    pub fn new_widget_mode(window: TimeWindow) -> Self {
        Self {
            window,
            forge_filter: ForgeFilterMode::Filtered,
            layout: LayoutState::default(),
            active_inspector: None,
            widget_mode: true,
            window_changed: false,
            forge_filter_changed: false,
            inspector_changed: false,
            needs_rebuild: false,
        }
    }

    pub fn clear_flags(&mut self) {
        self.window_changed = false;
        self.forge_filter_changed = false;
        self.inspector_changed = false;
        self.needs_rebuild = false;
    }
}

pub fn build_surface(
    version: Version,
    layout: &LayoutState,
    vec_state: &SurfaceVectorState,
) -> ProviderSurface<DashCtx> {
    let provider_id = ProviderId::new(PROVIDER_ID);
    let label = Segment::new(SURFACE_LABEL).expect("valid surface label");

    let meta = StateHandle::<DashboardMeta>::new(KEY_META);
    let inspector = StateHandle::<InspectorState>::new(KEY_INSPECTOR);

    ProviderSurface::build(provider_id, label, version, "Ansuz — Yggdrasil Live Dashboard", |ui| {
        // Transparent root canvas (alpha = 0) so desktop shows through gaps & rounded corners.
        ui.column_styled(
            BoxStyle {
                size: size2(pct(100.0), pct(100.0)),
                overflow: Overflow::Clip,
                padding: edges(px(12.0)),
                gap: size2(px(0.0), px(10.0)),
                ..BoxStyle::default()
            },
            Paint::default(),
            |ui| {
                build_header(ui, &meta, vec_state.active_window);

                ui.bento_styled(
                    BoxStyle {
                        grid_columns: vec![fr(1.0), fr(1.0), fr(1.0), fr(1.0), fr(1.0)],
                        grid_auto_rows: px(214.0),
                        gap: size2(px(10.0), px(10.0)),
                        grow: 1.0,
                        overflow: Overflow::Scroll,
                        ..BoxStyle::default()
                    },
                    Paint::default(),
                    |ui| {
                        for widget_id in WidgetId::ALL {
                            if !layout.is_visible(widget_id) {
                                continue;
                            }
                            build_card_by_id(ui, widget_id, vec_state, true, true, false);
                        }
                    },
                );

                if let Some(active_tab) = vec_state.active_inspector {
                    build_inspector_overlay(ui, &inspector, active_tab, vec_state);
                }
            },
        );
    })
}

pub fn build_widget_card_surface(
    widget_id: WidgetId,
    version: Version,
    vec_state: &SurfaceVectorState,
) -> ProviderSurface<DashCtx> {
    let provider_id = ProviderId::new(PROVIDER_ID);
    let label = Segment::new(widget_id.key()).expect("valid widget surface segment");

    ProviderSurface::build(provider_id, label, version, widget_id.title(), |ui| {
        build_card_by_id(ui, widget_id, vec_state, false, false, true);
    })
}

pub fn build_widget_inspector_surface(
    version: Version,
    active_tab: InspectorTab,
    vec_state: &SurfaceVectorState,
) -> ProviderSurface<DashCtx> {
    let provider_id = ProviderId::new(PROVIDER_ID);
    let label = Segment::new("inspector").expect("valid inspector segment");
    let inspector = StateHandle::<InspectorState>::new(KEY_INSPECTOR);

    ProviderSurface::build(provider_id, label, version, "System Inspector", |ui| {
        build_inspector_panel_card(
            ui,
            &inspector,
            active_tab,
            vec_state,
            BoxStyle {
                size: size2(pct(100.0), pct(100.0)),
                padding: edges(px(0.0)),
                gap: size2(px(0.0), px(0.0)),
                overflow: Overflow::Clip,
                ..BoxStyle::default()
            },
            false,
        );
    })
}

fn build_card_by_id(
    ui: &mut Ui<'_, DashCtx>,
    widget_id: WidgetId,
    vec_state: &SurfaceVectorState,
    apply_grid_span: bool,
    show_hide_button: bool,
    widget_mode: bool,
) {
    let span = widget_id.canonical_span();
    let (c0, c1) = widget_accent_colors(widget_id, vec_state.host_degraded);
    match widget_id {
        WidgetId::Traffic => {
            let traffic = StateHandle::<TrafficWidget>::new(KEY_TRAFFIC);
            build_glass_card(
                ui,
                widget_id,
                span,
                (c0, c1),
                apply_grid_span,
                show_hide_button,
                |ui| {
                    conditional_badge(ui, &traffic, TrafficWidget::SPIKE_BADGES, amber());
                },
                |ui| {
                    if widget_mode {
                        window_button(
                            ui,
                            "5m",
                            TimeWindow::M5,
                            vec_state.active_window == TimeWindow::M5,
                        );
                        window_button(
                            ui,
                            "1h",
                            TimeWindow::H1,
                            vec_state.active_window == TimeWindow::H1,
                        );
                        window_button(
                            ui,
                            "24h",
                            TimeWindow::H24,
                            vec_state.active_window == TimeWindow::H24,
                        );
                    }
                },
                |ui| build_traffic_body(ui, &traffic, vec_state),
            );
        }
        WidgetId::Mind => {
            let mind = StateHandle::<MindWidget>::new(KEY_MIND);
            build_glass_card(
                ui,
                widget_id,
                span,
                (c0, c1),
                apply_grid_span,
                show_hide_button,
                |ui| {
                    if vec_state.alerts_count > 0 {
                        let label = if vec_state.alerts_count == 1 {
                            "1 ALERT \u{203A}".to_string()
                        } else {
                            format!("{} ALERTS \u{203A}", vec_state.alerts_count)
                        };
                        inspector_pill_button(
                            ui,
                            label,
                            InspectorTab::Alerts,
                            crimson(),
                            rgba(251, 113, 133, 210),
                        );
                    }
                },
                |_| {},
                |ui| build_mind_body(ui, &mind),
            );
        }
        WidgetId::Origins => {
            let origins = StateHandle::<OriginsWidget>::new(KEY_ORIGINS);
            build_glass_card(
                ui,
                widget_id,
                span,
                (c0, c1),
                apply_grid_span,
                show_hide_button,
                |_| {},
                |_| {},
                |ui| build_origins_body(ui, &origins),
            );
        }
        WidgetId::Forge => {
            let forge = StateHandle::<ForgeWidget>::new(KEY_FORGE);
            build_glass_card(
                ui,
                widget_id,
                span,
                (c0, c1),
                apply_grid_span,
                show_hide_button,
                |_| {},
                |ui| {
                    forge_filter_button(
                        ui,
                        "Filtered",
                        ForgeFilterMode::Filtered,
                        vec_state.active_forge_filter == ForgeFilterMode::Filtered,
                    );
                    forge_filter_button(
                        ui,
                        "Raw",
                        ForgeFilterMode::Raw,
                        vec_state.active_forge_filter == ForgeFilterMode::Raw,
                    );
                },
                |ui| build_forge_body(ui, &forge, vec_state),
            );
        }
        WidgetId::Games => {
            let games = StateHandle::<GamesWidget>::new(KEY_GAMES);
            build_glass_card(
                ui,
                widget_id,
                span,
                (c0, c1),
                apply_grid_span,
                show_hide_button,
                |ui| {
                    if vec_state.incidents_count > 0 {
                        let label = if vec_state.incidents_count == 1 {
                            "1 INCIDENT \u{203A}".to_string()
                        } else {
                            format!("{} INCIDENTS \u{203A}", vec_state.incidents_count)
                        };
                        inspector_pill_button(
                            ui,
                            label,
                            InspectorTab::Incidents,
                            amber(),
                            rgba(251, 191, 36, 210),
                        );
                    }
                },
                |_| {},
                |ui| build_games_body(ui, &games),
            );
        }
        WidgetId::Host => {
            let host = StateHandle::<HostWidget>::new(KEY_HOST);
            build_glass_card(
                ui,
                widget_id,
                span,
                (c0, c1),
                apply_grid_span,
                show_hide_button,
                |_| {},
                |_| {},
                |ui| build_host_body(ui, &host, vec_state),
            );
        }
    }
}

fn build_glass_card(
    ui: &mut Ui<'_, DashCtx>,
    widget_id: WidgetId,
    span: CardSpan,
    accent: (ColorRef, ColorRef),
    apply_grid_span: bool,
    show_hide_button: bool,
    header_pill: impl FnOnce(&mut Ui<'_, DashCtx>),
    header_actions: impl FnOnce(&mut Ui<'_, DashCtx>),
    body: impl FnOnce(&mut Ui<'_, DashCtx>),
) {
    let base_style = BoxStyle {
        padding: edges(px(0.0)),
        gap: size2(px(0.0), px(0.0)),
        overflow: Overflow::Clip,
        ..BoxStyle::default()
    };
    let card_style = if apply_grid_span {
        base_style.span(span.cols(), span.rows())
    } else {
        BoxStyle {
            size: size2(pct(100.0), pct(100.0)),
            ..base_style
        }
    };
    ui.column_styled(
        card_style,
        card_glass_paint(),
        |ui| {
            // 2px luminous top semantic accent bar clipped cleanly to the 14px card radii.
            ui.column_styled(
                BoxStyle {
                    size: size2(pct(100.0), px(2.0)),
                    shrink: 0.0,
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                accent_bar_paint(accent.0, accent.1),
                |_| {},
            );

            ui.column_styled(
                BoxStyle {
                    padding: edges_xy(px(10.0), px(8.0)),
                    gap: size2(px(0.0), px(4.0)),
                    grow: 1.0,
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    build_card_header(
                        ui,
                        widget_id,
                        span,
                        show_hide_button,
                        header_pill,
                        header_actions,
                    );
                    ui.column_styled(
                        BoxStyle {
                            overflow: Overflow::Clip,
                            grow: 1.0,
                            gap: size2(px(0.0), px(4.0)),
                            ..BoxStyle::default()
                        },
                        Paint::default(),
                        body,
                    );
                },
            );
        },
    );
}

// ---------------------------------------------------------------------------
// Live Vector Escher Ansuz Rune (exact 5 edge-shared facets from ansuz.svg)
// ---------------------------------------------------------------------------

fn ansuz_rune_badge(ui: &mut Ui<'_, DashCtx>) {
    const ICON_PX: f64 = 22.0;
    const SCALE: f64 = ICON_PX / 256.0;
    let pt = |x: f64, y: f64| -> (f64, f64) { (x * SCALE, y * SCALE) };

    let poly_ops = |pts: &[(f64, f64)]| -> Vec<PathOp> {
        let mut ops = Vec::with_capacity(pts.len() + 1);
        let (x0, y0) = pt(pts[0].0, pts[0].1);
        ops.push(PathOp::MoveTo(PathMoveTo { x: x0, y: y0 }));
        for &(x, y) in &pts[1..] {
            let (sx, sy) = pt(x, y);
            ops.push(PathOp::LineTo(PathLineTo { x: sx, y: sy }));
        }
        ops.push(PathOp::Close);
        ops
    };

    let grad = |x1: f64, y1: f64, x2: f64, y2: f64, stops: Vec<(f64, ColorRef)>| -> FillPaint {
        let (sx, sy) = pt(x1, y1);
        let (ex, ey) = pt(x2, y2);
        linear_gradient(sx, sy, ex, ey, stops)
    };

    // Facets ordered identically to Resources/Icons/ansuz.svg: B, C, E, D, A
    let facets: [(i64, Vec<PathOp>, FillPaint); 5] = [
        // 1. Ribbon B: Upper branch top face + recessed upper-right stave wall
        (
            CACHE_ANSUZ_BASE,
            poly_ops(&[
                (103.0, 32.0),
                (188.0, 86.0),
                (181.0, 98.0),
                (116.0, 57.0),
                (116.0, 104.0),
                (102.0, 95.1),
            ]),
            grad(
                188.0,
                86.0,
                104.0,
                112.0,
                vec![
                    (0.0, rgba(239, 249, 255, 255)),
                    (0.42, rgba(154, 216, 255, 255)),
                    (0.78, rgba(75, 112, 221, 255)),
                    (1.0, rgba(34, 47, 120, 255)),
                ],
            ),
        ),
        // 2. Ribbon C: Upper branch underside bevel
        (
            CACHE_ANSUZ_BASE + 1,
            poly_ops(&[(116.0, 57.0), (181.0, 98.0), (175.0, 109.0), (116.0, 72.0)]),
            grad(
                116.0,
                66.0,
                180.0,
                106.0,
                vec![
                    (0.0, rgba(32, 46, 116, 255)),
                    (0.48, rgba(76, 123, 232, 255)),
                    (1.0, rgba(196, 238, 255, 255)),
                ],
            ),
        ),
        // 3. Ribbon E: Lower-left stave wall
        (
            CACHE_ANSUZ_BASE + 2,
            poly_ops(&[(88.0, 103.5), (102.0, 112.4), (102.0, 224.0), (88.0, 208.0)]),
            grad(
                88.0,
                108.0,
                102.0,
                224.0,
                vec![
                    (0.0, rgba(30, 42, 107, 255)),
                    (0.45, rgba(77, 121, 230, 255)),
                    (0.82, rgba(170, 225, 255, 255)),
                    (1.0, rgba(242, 250, 255, 255)),
                ],
            ),
        ),
        // 4. Ribbon D: Lower branch underside + lower-right stave wall
        (
            CACHE_ANSUZ_BASE + 3,
            poly_ops(&[
                (102.0, 112.4),
                (177.0, 159.8),
                (171.0, 170.0),
                (116.0, 135.0),
                (116.0, 208.0),
                (102.0, 224.0),
            ]),
            grad(
                176.0,
                165.0,
                102.0,
                224.0,
                vec![
                    (0.0, rgba(240, 250, 255, 255)),
                    (0.38, rgba(156, 219, 255, 255)),
                    (0.76, rgba(88, 124, 255, 255)),
                    (1.0, rgba(54, 66, 180, 255)),
                ],
            ),
        ),
        // 5. Ribbon A: Sunlit upper-left stave folding across into lower-branch top face
        (
            CACHE_ANSUZ_BASE + 4,
            poly_ops(&[
                (88.0, 48.0),
                (103.0, 32.0),
                (102.0, 95.1),
                (116.0, 104.0),
                (184.0, 147.0),
                (177.0, 159.8),
                (102.0, 112.4),
                (88.0, 103.5),
            ]),
            grad(
                88.0,
                40.0,
                184.0,
                158.0,
                vec![
                    (0.0, rgba(247, 252, 255, 255)),
                    (0.38, rgba(182, 231, 255, 255)),
                    (0.74, rgba(99, 153, 255, 255)),
                    (1.0, rgba(49, 71, 176, 255)),
                ],
            ),
        ),
    ];

    const BADGE_PX: f64 = 28.0;
    let bg_ops = vec![PathOp::RoundedRect(PathRoundedRect {
        x: 0.0,
        y: 0.0,
        w: BADGE_PX,
        h: BADGE_PX,
        radii: CornerRadii::uniform(8.0),
        stroke_width: None,
    })];
    let bg_fill = linear_gradient(
        0.0,
        0.0,
        BADGE_PX,
        BADGE_PX,
        vec![
            (0.0, rgba(30, 39, 71, 245)),
            (0.5, rgba(16, 20, 37, 248)),
            (1.0, rgba(8, 11, 21, 250)),
        ],
    );
    let rim_ops = vec![PathOp::RoundedRect(PathRoundedRect {
        x: 0.5,
        y: 0.5,
        w: BADGE_PX - 1.0,
        h: BADGE_PX - 1.0,
        radii: CornerRadii::uniform(7.5),
        stroke_width: Some(1.0),
    })];
    let rim_fill = linear_gradient(
        0.0,
        0.0,
        BADGE_PX,
        BADGE_PX,
        vec![
            (0.0, rgba(180, 212, 255, 158)),
            (0.45, rgba(94, 118, 184, 56)),
            (1.0, rgba(137, 173, 255, 107)),
        ],
    );

    ui.column_styled(
        BoxStyle {
            size: size2(px(BADGE_PX), px(BADGE_PX)),
            align_items: ItemAlign::Center,
            justify_content: ContentAlign::Center,
            shrink: 0.0,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            ui.column_styled(
                BoxStyle {
                    position: Position::Absolute,
                    inset: edges(px(0.0)),
                    size: size2(px(BADGE_PX), px(BADGE_PX)),
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    ui.path(
                        BADGE_PX,
                        BADGE_PX,
                        bg_ops,
                        Some(CACHE_ANSUZ_BG),
                        Some(bg_fill),
                        None,
                        Some(drop_shadow(0.0, 2.0, 8.0, rgba(56, 189, 248, 72))),
                    );
                },
            );
            ui.column_styled(
                BoxStyle {
                    position: Position::Absolute,
                    inset: edges(px(0.0)),
                    size: size2(px(BADGE_PX), px(BADGE_PX)),
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    ui.path(
                        BADGE_PX,
                        BADGE_PX,
                        rim_ops,
                        Some(CACHE_ANSUZ_RIM),
                        Some(rim_fill),
                        None,
                        None,
                    );
                },
            );
            ui.column_styled(
                BoxStyle {
                    size: size2(px(ICON_PX), px(ICON_PX)),
                    shrink: 0.0,
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    for (cache_key, ops, fill) in facets {
                        ui.column_styled(
                            BoxStyle {
                                position: Position::Absolute,
                                inset: edges(px(0.0)),
                                size: size2(px(ICON_PX), px(ICON_PX)),
                                ..BoxStyle::default()
                            },
                            Paint::default(),
                            |ui| {
                                ui.path(ICON_PX, ICON_PX, ops, Some(cache_key), Some(fill), None, None);
                            },
                        );
                    }
                },
            );
        },
    );
}

fn build_header(
    ui: &mut Ui<'_, DashCtx>,
    meta: &StateHandle<DashboardMeta>,
    active_window: TimeWindow,
) {
    ui.row_styled(
        BoxStyle {
            wrap: Wrap::Wrap,
            gap: size2(px(8.0), px(4.0)),
            padding: Edges {
                top: px(6.0),
                right: px(164.0),
                bottom: px(6.0),
                left: px(10.0),
            },
            align_items: ItemAlign::Center,
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        header_glass_paint(),
        |ui| {
            ansuz_rune_badge(ui);
            single_line_rich(ui, "Ansuz", TextToken::Title, wght_axis(700.0), Vec::new());
            single_line_rich(
                ui,
                "· Yggdrasil",
                TextToken::Placeholder,
                wght_axis(500.0),
                Vec::new(),
            );
            badge(ui, meta.field(DashboardMeta::MODE_LABEL), emerald());

            ui.row_styled(
                BoxStyle {
                    gap: size2(px(4.0), px(0.0)),
                    align_items: ItemAlign::Center,
                    shrink: 0.0,
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    window_button(ui, "5m", TimeWindow::M5, active_window == TimeWindow::M5);
                    window_button(ui, "1h", TimeWindow::H1, active_window == TimeWindow::H1);
                    window_button(ui, "24h", TimeWindow::H24, active_window == TimeWindow::H24);
                },
            );

            single_line_rich(
                ui,
                meta.field(DashboardMeta::OBSERVED_AT_S).timestamp(),
                TextToken::Body,
                wght_axis(500.0),
                tnum_features(),
            );
            single_line_rich(
                ui,
                meta.field(DashboardMeta::SUMMARY),
                TextToken::Placeholder,
                wght_axis(500.0),
                tnum_features(),
            );

            ui.repeat(
                meta.collection(DashboardMeta::HIDDEN_WIDGETS),
                HiddenWidgetRow::KEY,
                |ui, item| {
                    ui.row_styled(
                        BoxStyle {
                            gap: size2(px(4.0), px(0.0)),
                            padding: edges_xy(px(6.0), px(2.0)),
                            align_items: ItemAlign::Center,
                            shrink: 0.0,
                            overflow: Overflow::Clip,
                            ..BoxStyle::default()
                        },
                        Paint {
                            background: Some(solid_fill(ColorToken::ControlFill.into_color_ref())),
                            border: Some(border_solid(ColorToken::ControlBorder.into_color_ref(), 1.0)),
                            radii: CornerRadii::uniform(6.0),
                            shadow: None,
                        },
                        |ui| {
                            ui.text_rich(
                                item.field(HiddenWidgetRow::TITLE),
                                TextToken::Text,
                                false,
                                one_line(),
                                false,
                                wght_axis(600.0),
                                Vec::new(),
                                None,
                            );
                            ui.button("Show", |ctx, key| {
                                let Some(id) = WidgetId::from_key(key) else {
                                    return Reply::fail(format!("unknown widget key {key:?}"));
                                };
                                if ctx.layout.show(id) {
                                    ctx.needs_rebuild = true;
                                }
                                Reply::ok()
                            });
                        },
                    );
                },
            );
        },
    );
}

fn window_button(
    ui: &mut Ui<'_, DashCtx>,
    label: &'static str,
    window: TimeWindow,
    active: bool,
) {
    let paint = if active {
        Paint {
            background: Some(solid_fill(rgba(56, 189, 248, 36))),
            border: Some(border_solid(rgba(125, 211, 252, 190), 1.0)),
            radii: CornerRadii::uniform(6.0),
            shadow: Some(drop_shadow(0.0, 0.0, 8.0, rgba(56, 189, 248, 95))),
        }
    } else {
        Paint::default()
    };
    ui.row_styled(
        BoxStyle {
            padding: edges(px(1.0)),
            align_items: ItemAlign::Center,
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        paint,
        |ui| {
            ui.button(label, move |ctx| {
                if ctx.window != window {
                    ctx.window = window;
                    ctx.window_changed = true;
                }
                Reply::ok()
            });
        },
    );
}

fn forge_filter_button(
    ui: &mut Ui<'_, DashCtx>,
    label: &'static str,
    mode: ForgeFilterMode,
    active: bool,
) {
    let paint = if active {
        Paint {
            background: Some(linear_gradient(
                0.0,
                0.0,
                72.0,
                28.0,
                vec![
                    (0.0, rgba(96, 165, 250, 86)),
                    (1.0, rgba(37, 99, 235, 118)),
                ],
            )),
            border: Some(border_solid(rgba(96, 165, 250, 215), 1.0)),
            radii: CornerRadii::uniform(6.0),
            shadow: Some(drop_shadow(0.0, 0.0, 8.0, rgba(59, 130, 246, 115))),
        }
    } else {
        Paint::default()
    };
    ui.row_styled(
        BoxStyle {
            padding: edges(px(1.0)),
            align_items: ItemAlign::Center,
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        paint,
        |ui| {
            ui.button(label, move |ctx| {
                let cmd = ForgeCommand::SetForgeFilter(mode);
                match cmd {
                    ForgeCommand::SetForgeFilter(next_mode) => {
                        if ctx.forge_filter != next_mode {
                            ctx.forge_filter = next_mode;
                            ctx.forge_filter_changed = true;
                        }
                    }
                }
                Reply::ok()
            });
        },
    );
}

fn build_card_header(
    ui: &mut Ui<'_, DashCtx>,
    id: WidgetId,
    span: CardSpan,
    show_hide_button: bool,
    header_pill: impl FnOnce(&mut Ui<'_, DashCtx>),
    header_actions: impl FnOnce(&mut Ui<'_, DashCtx>),
) {
    let (title_token, weight) = if span.cols() == 1 || id.title().len() > 16 {
        (TextToken::Body, 700.0)
    } else {
        (TextToken::Title, 650.0)
    };
    ui.row_styled(
        BoxStyle {
            gap: size2(px(6.0), px(0.0)),
            align_items: ItemAlign::Center,
            justify_content: ContentAlign::SpaceBetween,
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            ui.row_styled(
                BoxStyle {
                    gap: size2(px(6.0), px(0.0)),
                    align_items: ItemAlign::Center,
                    grow: 1.0,
                    basis: px(0.0),
                    shrink: 1.0,
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    single_line_rich(ui, id.title(), title_token, wght_axis(weight), Vec::new());
                    header_pill(ui);
                },
            );
            ui.row_styled(
                BoxStyle {
                    gap: size2(px(4.0), px(0.0)),
                    align_items: ItemAlign::Center,
                    shrink: 0.0,
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    header_actions(ui);
                    if show_hide_button {
                        ui.button("Hide", move |ctx| {
                            if ctx.layout.hide(id) {
                                ctx.needs_rebuild = true;
                            }
                            Reply::ok()
                        });
                    }
                },
            );
        },
    );
}

// ---------------------------------------------------------------------------
// Shared Vector & Typography Primitives
// ---------------------------------------------------------------------------

fn badge<S: TreeScope>(ui: &mut Ui<'_, DashCtx, S>, text: impl IntoTextSource, bg: ColorRef) {
    ui.row_styled(
        BoxStyle {
            padding: edges_xy(px(6.0), px(2.0)),
            align_items: ItemAlign::Center,
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint {
            background: Some(solid_fill(bg)),
            border: Some(border_solid(rgba(255, 255, 255, 48), 1.0)),
            radii: CornerRadii::uniform(6.0),
            shadow: None,
        },
        |ui| {
            ui.text_rich(
                text,
                TextToken::Text,
                false,
                one_line(),
                false,
                wght_axis(700.0),
                tnum_features(),
                None,
            );
        },
    );
}

fn tight_badge<S: TreeScope>(ui: &mut Ui<'_, DashCtx, S>, text: impl IntoTextSource, bg: ColorRef) {
    ui.row_styled(
        BoxStyle {
            padding: edges_xy(px(5.0), px(1.0)),
            align_items: ItemAlign::Center,
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint {
            background: Some(solid_fill(bg)),
            border: None,
            radii: CornerRadii::uniform(4.0),
            shadow: None,
        },
        |ui| {
            ui.text_rich(
                text,
                TextToken::Text,
                false,
                one_line(),
                false,
                wght_axis(600.0),
                tnum_features(),
                None,
            );
        },
    );
}

fn conditional_badge<Doc: thing_contract::DatabaseEntry>(
    ui: &mut Ui<'_, DashCtx>,
    state: &StateHandle<Doc>,
    field: FieldRef<Doc, Vec<BadgeRow>>,
    bg: ColorRef,
) {
    ui.repeat(state.collection(field), BadgeRow::KEY, |ui, item| {
        tight_badge(ui, item.field(BadgeRow::TEXT), bg.clone());
    });
}

fn single_line<S: TreeScope>(
    ui: &mut Ui<'_, DashCtx, S>,
    content: impl IntoTextSource,
    style: TextToken,
) {
    single_line_rich(ui, content, style, Vec::new(), Vec::new());
}

fn single_line_rich<S: TreeScope>(
    ui: &mut Ui<'_, DashCtx, S>,
    content: impl IntoTextSource,
    style: TextToken,
    axes: Vec<FontAxis>,
    features: Vec<FontFeature>,
) {
    ui.column_styled(
        BoxStyle {
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            ui.text_rich(content, style, false, one_line(), false, axes, features, None);
        },
    );
}

fn flex_line<S: TreeScope>(
    ui: &mut Ui<'_, DashCtx, S>,
    content: impl IntoTextSource,
    style: TextToken,
) {
    flex_line_rich(ui, content, style, Vec::new(), Vec::new());
}

fn flex_line_rich<S: TreeScope>(
    ui: &mut Ui<'_, DashCtx, S>,
    content: impl IntoTextSource,
    style: TextToken,
    axes: Vec<FontAxis>,
    features: Vec<FontFeature>,
) {
    ui.column_styled(
        BoxStyle {
            grow: 1.0,
            basis: px(0.0),
            shrink: 1.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            ui.text_rich(content, style, false, one_line(), false, axes, features, None);
        },
    );
}

fn kpi_tile_hero(ui: &mut Ui<'_, DashCtx>, label: &'static str, value: impl IntoTextSource) {
    let (axes, features) = wght_tnum(700.0);
    ui.column_styled(
        BoxStyle {
            grow: 1.0,
            basis: px(0.0),
            shrink: 1.0,
            padding: edges_xy(px(8.0), px(4.0)),
            gap: size2(px(0.0), px(1.0)),
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        kpi_well_paint(),
        |ui| {
            single_line_rich(ui, label, TextToken::Placeholder, wght_axis(600.0), Vec::new());
            single_line_rich(ui, value, TextToken::Title, axes, features);
        },
    );
}

fn kpi_tile(ui: &mut Ui<'_, DashCtx>, label: &'static str, value: impl IntoTextSource) {
    let (axes, features) = wght_tnum(700.0);
    ui.column_styled(
        BoxStyle {
            grow: 1.0,
            basis: px(0.0),
            shrink: 1.0,
            padding: edges_xy(px(8.0), px(4.0)),
            gap: size2(px(0.0), px(1.0)),
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        kpi_well_paint(),
        |ui| {
            single_line_rich(ui, label, TextToken::Placeholder, wght_axis(600.0), Vec::new());
            single_line_rich(ui, value, TextToken::Text, axes, features);
        },
    );
}

fn compact_kpi_tile(ui: &mut Ui<'_, DashCtx>, label: &'static str, value: impl IntoTextSource) {
    let (axes, features) = wght_tnum(700.0);
    ui.column_styled(
        BoxStyle {
            grow: 1.0,
            basis: px(0.0),
            shrink: 1.0,
            padding: edges_xy(px(6.0), px(2.0)),
            gap: size2(px(0.0), px(0.0)),
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        kpi_well_paint(),
        |ui| {
            single_line_rich(ui, label, TextToken::Placeholder, wght_axis(600.0), Vec::new());
            single_line_rich(ui, value, TextToken::Text, axes, features);
        },
    );
}

fn kpi_strip(ui: &mut Ui<'_, DashCtx>, build: impl FnOnce(&mut Ui<'_, DashCtx>)) {
    ui.row_styled(
        BoxStyle {
            gap: size2(px(6.0), px(0.0)),
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint::default(),
        build,
    );
}

fn weighted_pane(ui: &mut Ui<'_, DashCtx>, weight: f64, build: impl FnOnce(&mut Ui<'_, DashCtx>)) {
    ui.column_styled(
        BoxStyle {
            grow: weight,
            basis: px(0.0),
            shrink: 1.0,
            overflow: Overflow::Clip,
            gap: size2(px(0.0), px(3.0)),
            ..BoxStyle::default()
        },
        Paint::default(),
        build,
    );
}

fn pane(ui: &mut Ui<'_, DashCtx>, build: impl FnOnce(&mut Ui<'_, DashCtx>)) {
    weighted_pane(ui, 1.0, build);
}

fn split_row(ui: &mut Ui<'_, DashCtx>, build: impl FnOnce(&mut Ui<'_, DashCtx>)) {
    ui.row_styled(
        BoxStyle {
            gap: size2(px(10.0), px(0.0)),
            grow: 1.0,
            shrink: 1.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint::default(),
        build,
    );
}

fn hero_strip(ui: &mut Ui<'_, DashCtx>, build: impl FnOnce(&mut Ui<'_, DashCtx>)) {
    ui.row_styled(
        BoxStyle {
            gap: size2(px(6.0), px(0.0)),
            align_items: ItemAlign::Center,
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint::default(),
        build,
    );
}

fn plot_box<Doc: thing_contract::DatabaseEntry>(
    ui: &mut Ui<'_, DashCtx>,
    state: &StateHandle<Doc>,
    field: FieldRef<Doc, Vec<f64>>,
    mark: PlotMark,
    height_px: f64,
) {
    ui.column_styled(
        BoxStyle {
            size: size2(pct(100.0), px(height_px)),
            padding: edges_xy(px(4.0), px(3.0)),
            overflow: Overflow::Clip,
            shrink: 0.0,
            ..BoxStyle::default()
        },
        plot_well_paint(),
        |ui| {
            ui.plot(state.field(field), mark);
        },
    );
}

/// Glowing vector area sparkline (`cache_key: None` dynamic ring) with baseline guide,
/// vertical `LinearGradient` area fill, crisp `2.0px` top crest ribbon (`StrokeCap::Square`),
/// and peak dot (`PathOp::Circle`). Never emits `StrokeStyle` or `StrokeCap::Round`.
fn vector_sparkline(
    ui: &mut Ui<'_, DashCtx>,
    series: &[f64],
    width: f64,
    height: f64,
    accent_hi: ColorRef,
    area_top: ColorRef,
    area_bot: ColorRef,
    peak_glow: DropShadow,
) {
    let pts: Vec<f64> = if series.is_empty() {
        vec![0.0, 0.0]
    } else if series.len() == 1 {
        vec![series[0], series[0]]
    } else {
        series
            .iter()
            .copied()
            .map(|v| if v.is_finite() { v } else { 0.0 })
            .collect()
    };

    let min_v = pts.iter().copied().fold(f64::INFINITY, f64::min).min(0.0);
    let max_v = pts.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let span_v = if (max_v - min_v).abs() < 1e-6 {
        1.0
    } else {
        max_v - min_v
    };

    let pad_x = 5.0;
    let pad_top = 5.0;
    let pad_bot = 5.0;
    let plot_w = (width - pad_x * 2.0).max(4.0);
    let plot_h = (height - pad_top - pad_bot).max(4.0);
    let base_y = pad_top + plot_h;
    let mid_y = pad_top + plot_h * 0.5;

    let coords: Vec<(f64, f64)> = pts
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let t = (i as f64) / ((pts.len() - 1) as f64);
            let x = pad_x + t * plot_w;
            let norm = ((v - min_v) / span_v).clamp(0.0, 1.0);
            let y = base_y - norm * plot_h;
            (x, y)
        })
        .collect();

    let (peak_x, peak_y) = coords
        .iter()
        .copied()
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or((pad_x + plot_w, base_y));

    let mut area_ops = Vec::with_capacity(coords.len() + 3);
    area_ops.push(PathOp::MoveTo(PathMoveTo {
        x: coords[0].0,
        y: base_y,
    }));
    for &(x, y) in &coords {
        area_ops.push(PathOp::LineTo(PathLineTo { x, y }));
    }
    area_ops.push(PathOp::LineTo(PathLineTo {
        x: coords[coords.len() - 1].0,
        y: base_y,
    }));
    area_ops.push(PathOp::Close);

    let guide_ops = vec![
        PathOp::Line(PathLine {
            x0: pad_x,
            y0: base_y,
            w0: 0.75,
            x1: pad_x + plot_w,
            y1: base_y,
            w1: 0.75,
            cap: StrokeCap::Butt,
        }),
        PathOp::Line(PathLine {
            x0: pad_x,
            y0: mid_y,
            w0: 0.75,
            x1: pad_x + plot_w,
            y1: mid_y,
            w1: 0.75,
            cap: StrokeCap::Butt,
        }),
    ];

    let mut crest_ops = Vec::with_capacity(coords.len());
    for seg in coords.windows(2) {
        if (seg[1].0 - seg[0].0).abs() > 1e-4 || (seg[1].1 - seg[0].1).abs() > 1e-4 {
            crest_ops.push(PathOp::Line(PathLine {
                x0: seg[0].0,
                y0: seg[0].1,
                w0: 2.0,
                x1: seg[1].0,
                y1: seg[1].1,
                w1: 2.0,
                cap: StrokeCap::Square,
            }));
        }
    }

    let halo_ops = vec![PathOp::Circle(PathCircle {
        cx: peak_x,
        cy: peak_y,
        r: 5.0,
        stroke_width: None,
    })];
    let dot_ops = vec![PathOp::Circle(PathCircle {
        cx: peak_x,
        cy: peak_y,
        r: 2.5,
        stroke_width: None,
    })];

    ui.column_styled(
        BoxStyle {
            size: size2(px(width + 8.0), px(height + 6.0)),
            padding: edges_xy(px(4.0), px(3.0)),
            align_self: ItemAlign::Center,
            overflow: Overflow::Clip,
            shrink: 0.0,
            ..BoxStyle::default()
        },
        plot_well_paint(),
        |ui| {
            ui.column_styled(
                BoxStyle {
                    size: size2(px(width), px(height)),
                    shrink: 0.0,
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    let layer = |ui: &mut Ui<'_, DashCtx>, ops: Vec<PathOp>, fill: FillPaint, sh: Option<DropShadow>| {
                        if ops.is_empty() {
                            return;
                        }
                        ui.column_styled(
                            BoxStyle {
                                position: Position::Absolute,
                                inset: edges(px(0.0)),
                                size: size2(px(width), px(height)),
                                ..BoxStyle::default()
                            },
                            Paint::default(),
                            |ui| {
                                ui.path(width, height, ops, None, Some(fill), None, sh);
                            },
                        );
                    };

                    layer(ui, guide_ops, solid_fill(rgba(125, 211, 252, 28)), None);
                    layer(
                        ui,
                        area_ops,
                        linear_gradient(
                            0.0,
                            pad_top,
                            0.0,
                            base_y,
                            vec![(0.0, area_top), (1.0, area_bot)],
                        ),
                        None,
                    );
                    layer(ui, crest_ops, solid_fill(accent_hi.clone()), Some(peak_glow));
                    layer(ui, halo_ops, solid_fill(rgba(125, 211, 252, 70)), None);
                    layer(ui, dot_ops, solid_fill(rgba(244, 248, 255, 255)), None);
                },
            );
        },
    );
}

/// Proportional gradient bar (`cache_key: None`) for Human vs Bot share.
fn human_bot_bar(ui: &mut Ui<'_, DashCtx>, human_pct: u8, width: f64) {
    const H: f64 = 8.0;
    let frac = f64::from(human_pct) / 100.0;
    let fill_w = (width * frac).clamp(0.0, width);
    let track_ops = vec![PathOp::RoundedRect(PathRoundedRect {
        x: 0.0,
        y: 1.0,
        w: width,
        h: 6.0,
        radii: CornerRadii::uniform(3.0),
        stroke_width: None,
    })];

    ui.column_styled(
        BoxStyle {
            size: size2(px(width), px(H)),
            align_self: ItemAlign::Center,
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            ui.column_styled(
                BoxStyle {
                    position: Position::Absolute,
                    inset: edges(px(0.0)),
                    size: size2(px(width), px(H)),
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    ui.path(
                        width,
                        H,
                        track_ops,
                        None,
                        Some(solid_fill(rgba(245, 158, 11, 70))),
                        None,
                        None,
                    );
                },
            );
            if fill_w >= 2.0 {
                let fill_ops = vec![PathOp::RoundedRect(PathRoundedRect {
                    x: 0.0,
                    y: 1.0,
                    w: fill_w,
                    h: 6.0,
                    radii: CornerRadii::uniform(3.0),
                    stroke_width: None,
                })];
                ui.column_styled(
                    BoxStyle {
                        position: Position::Absolute,
                        inset: edges(px(0.0)),
                        size: size2(px(width), px(H)),
                        ..BoxStyle::default()
                    },
                    Paint::default(),
                    |ui| {
                        ui.path(
                            width,
                            H,
                            fill_ops,
                            None,
                            Some(linear_gradient(
                                0.0,
                                0.0,
                                width,
                                0.0,
                                vec![
                                    (0.0, rgba(56, 189, 248, 245)),
                                    (1.0, rgba(45, 212, 191, 245)),
                                ],
                            )),
                            None,
                            None,
                        );
                    },
                );
            }
        },
    );
}

/// Vector radial arc gauge (`PathOp::Arc` + `PathOp::Circle`) quantized to `0..=100`
/// so `cache_key` never leaks persistent atlas entries.
fn radial_arc_gauge(
    ui: &mut Ui<'_, DashCtx>,
    label: &'static str,
    bar_field: FieldRef<HostWidget, String>,
    pct_val: u8,
    grad_colors: (ColorRef, ColorRef),
    glow_color: ColorRef,
) {
    const SIZE: f64 = 36.0;
    const CENTER: f64 = 18.0;
    const RADIUS: f64 = 13.5;
    const SW: f64 = 4.5;

    let pct_clamped = pct_val.min(100);
    let track_ops = vec![PathOp::Circle(PathCircle {
        cx: CENTER,
        cy: CENTER,
        r: RADIUS,
        stroke_width: Some(SW),
    })];

    ui.row_styled(
        BoxStyle {
            grow: 1.0,
            basis: px(0.0),
            shrink: 1.0,
            padding: edges_xy(px(6.0), px(4.0)),
            gap: size2(px(6.0), px(0.0)),
            align_items: ItemAlign::Center,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        kpi_well_paint(),
        |ui| {
            ui.column_styled(
                BoxStyle {
                    size: size2(px(SIZE), px(SIZE)),
                    shrink: 0.0,
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    ui.column_styled(
                        BoxStyle {
                            position: Position::Absolute,
                            inset: edges(px(0.0)),
                            size: size2(px(SIZE), px(SIZE)),
                            ..BoxStyle::default()
                        },
                        Paint::default(),
                        |ui| {
                            ui.path(
                                SIZE,
                                SIZE,
                                track_ops,
                                Some(CACHE_GAUGE_TRACK),
                                Some(solid_fill(rgba(30, 41, 72, 165))),
                                None,
                                None,
                            );
                        },
                    );
                    if pct_clamped > 0 {
                        let sweep = (f64::from(pct_clamped) / 100.0) * TAU;
                        let end_rad = -FRAC_PI_2 + sweep;
                        let arc_ops = vec![PathOp::Arc(PathArc {
                            cx: CENTER,
                            cy: CENTER,
                            radius: RADIUS,
                            start_rad: -FRAC_PI_2,
                            end_rad,
                            stroke_width: SW,
                        })];
                        let key = CACHE_GAUGE_ARC_BASE + i64::from(pct_clamped);
                        ui.column_styled(
                            BoxStyle {
                                position: Position::Absolute,
                                inset: edges(px(0.0)),
                                size: size2(px(SIZE), px(SIZE)),
                                ..BoxStyle::default()
                            },
                            Paint::default(),
                            |ui| {
                                ui.path(
                                    SIZE,
                                    SIZE,
                                    arc_ops,
                                    Some(key),
                                    Some(linear_gradient(
                                        0.0,
                                        0.0,
                                        SIZE,
                                        SIZE,
                                        vec![(0.0, grad_colors.0), (1.0, grad_colors.1)],
                                    )),
                                    None,
                                    Some(drop_shadow(0.0, 0.0, 5.0, glow_color)),
                                );
                            },
                        );
                    }
                },
            );

            ui.column_styled(
                BoxStyle {
                    grow: 1.0,
                    basis: px(0.0),
                    shrink: 1.0,
                    gap: size2(px(0.0), px(0.0)),
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    single_line_rich(ui, label, TextToken::Placeholder, wght_axis(600.0), Vec::new());
                    let (axes, features) = wght_tnum(700.0);
                    single_line_rich(ui, StateHandle::<HostWidget>::new(KEY_HOST).field(bar_field), TextToken::Text, axes, features);
                },
            );
        },
    );
}

fn tight_kv_section<Doc: thing_contract::DatabaseEntry>(
    ui: &mut Ui<'_, DashCtx>,
    heading: &'static str,
    state: &StateHandle<Doc>,
    field: FieldRef<Doc, Vec<KVRow>>,
) {
    ui.column_styled(
        BoxStyle {
            gap: size2(px(0.0), px(1.5)),
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            single_line_rich(ui, heading, TextToken::Placeholder, wght_axis(600.0), Vec::new());
            ui.repeat(state.collection(field), KVRow::KEY, |ui, item| {
                ui.row_styled(
                    BoxStyle {
                        gap: size2(px(8.0), px(0.0)),
                        align_items: ItemAlign::Center,
                        shrink: 0.0,
                        overflow: Overflow::Clip,
                        ..BoxStyle::default()
                    },
                    Paint::default(),
                    |ui| {
                        flex_line(ui, item.field(KVRow::LABEL), TextToken::Body);
                        single_line_rich(
                            ui,
                            item.field(KVRow::VALUE),
                            TextToken::Text,
                            wght_axis(600.0),
                            tnum_features(),
                        );
                    },
                );
            });
        },
    );
}

fn tight_status_section<Doc: thing_contract::DatabaseEntry>(
    ui: &mut Ui<'_, DashCtx>,
    heading: &'static str,
    state: &StateHandle<Doc>,
    field: FieldRef<Doc, Vec<StatusRow>>,
    badge_bg: ColorRef,
) {
    ui.column_styled(
        BoxStyle {
            gap: size2(px(0.0), px(2.0)),
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            single_line_rich(ui, heading, TextToken::Placeholder, wght_axis(600.0), Vec::new());
            ui.repeat(state.collection(field), StatusRow::KEY, |ui, item| {
                ui.row_styled(
                    BoxStyle {
                        gap: size2(px(5.0), px(0.0)),
                        align_items: ItemAlign::Center,
                        shrink: 0.0,
                        overflow: Overflow::Clip,
                        ..BoxStyle::default()
                    },
                    Paint::default(),
                    |ui| {
                        flex_line(ui, item.field(StatusRow::NAME), TextToken::Body);
                        tight_badge(ui, item.field(StatusRow::STATUS), badge_bg.clone());
                    },
                );
            });
        },
    );
}

// ---------------------------------------------------------------------------
// 1. Website Traffic (Canonical 2×2 — ~496×438 px)
// ---------------------------------------------------------------------------

fn build_traffic_body(
    ui: &mut Ui<'_, DashCtx>,
    state: &StateHandle<TrafficWidget>,
    vec_state: &SurfaceVectorState,
) {
    kpi_strip(ui, |ui| {
        kpi_tile_hero(ui, "RATE", state.field(TrafficWidget::CURRENT_RPM_KPI));
        kpi_tile_hero(ui, "PEAK", state.field(TrafficWidget::PEAK_RPM_KPI));
        kpi_tile_hero(ui, "HUMANS", state.field(TrafficWidget::HUMAN_PCT_KPI));
        kpi_tile_hero(ui, "UNIQUE IPS", state.field(TrafficWidget::UNIQUE_IPS_KPI));
    });

    ui.column_styled(
        BoxStyle {
            gap: size2(px(0.0), px(3.0)),
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            human_bot_bar(ui, vec_state.traffic_human_pct, 358.0);
            vector_sparkline(
                ui,
                &vec_state.traffic_rpm,
                350.0,
                62.0,
                rgba(125, 211, 252, 255),
                rgba(56, 189, 248, 140),
                rgba(56, 189, 248, 10),
                drop_shadow(0.0, 0.0, 6.0, rgba(56, 189, 248, 145)),
            );
            single_line_rich(
                ui,
                state.field(TrafficWidget::STATUS_SUMMARY),
                TextToken::Placeholder,
                wght_axis(500.0),
                tnum_features(),
            );
        },
    );

    split_row(ui, |ui| {
        pane(ui, |ui| {
            tight_kv_section(ui, "Top Pages Hit", state, TrafficWidget::TOP_PATHS);
        });
        pane(ui, |ui| {
            tight_kv_section(ui, "Top Referers", state, TrafficWidget::TOP_REFERERS);
        });
    });
}

// ---------------------------------------------------------------------------
// 2. Face & Mind Activity (Canonical 2×2 — ~496×438 px)
// ---------------------------------------------------------------------------

fn build_mind_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<MindWidget>) {
    kpi_strip(ui, |ui| {
        kpi_tile(ui, "FACES", state.field(MindWidget::BUSY_KPI));
        kpi_tile(ui, "TURNS", state.field(MindWidget::RELEASED_KPI));
        kpi_tile(ui, "TOOLS", state.field(MindWidget::LAUNCHES_KPI));
        kpi_tile(ui, "HUGINN", state.field(MindWidget::HUGINN_KPI));
    });

    ui.column_styled(
        BoxStyle {
            gap: size2(px(0.0), px(2.0)),
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            plot_box(ui, state, MindWidget::URGENCY_SERIES, PlotMark::Bar, 40.0);
            hero_strip(ui, |ui| {
                flex_line_rich(
                    ui,
                    state.field(MindWidget::HEARTBEAT_SUMMARY),
                    TextToken::Placeholder,
                    wght_axis(500.0),
                    tnum_features(),
                );
                single_line_rich(
                    ui,
                    state.field(MindWidget::QDRANT_SUMMARY),
                    TextToken::Placeholder,
                    wght_axis(500.0),
                    tnum_features(),
                );
            });
        },
    );

    split_row(ui, |ui| {
        weighted_pane(ui, 1.75, |ui| {
            ui.column_styled(
                BoxStyle {
                    gap: size2(px(0.0), px(2.0)),
                    shrink: 0.0,
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    single_line_rich(
                        ui,
                        "Resident Minds",
                        TextToken::Placeholder,
                        wght_axis(600.0),
                        Vec::new(),
                    );
                    ui.repeat(
                        state.collection(MindWidget::MINDS),
                        MindActivityRow::KEY,
                        |ui, item| {
                            ui.row_styled(
                                BoxStyle {
                                    gap: size2(px(5.0), px(0.0)),
                                    align_items: ItemAlign::Center,
                                    shrink: 0.0,
                                    overflow: Overflow::Clip,
                                    ..BoxStyle::default()
                                },
                                Paint::default(),
                                |ui| {
                                    single_line_rich(
                                        ui,
                                        item.field(MindActivityRow::NAME),
                                        TextToken::Body,
                                        wght_axis(600.0),
                                        Vec::new(),
                                    );
                                    tight_badge(ui, item.field(MindActivityRow::STATE), slate());
                                    flex_line(
                                        ui,
                                        item.field(MindActivityRow::ACTIVITY),
                                        TextToken::Text,
                                    );
                                    single_line_rich(
                                        ui,
                                        item.field(MindActivityRow::TIMING),
                                        TextToken::Placeholder,
                                        wght_axis(500.0),
                                        tnum_features(),
                                    );
                                },
                            );
                        },
                    );
                },
            );
        });
        weighted_pane(ui, 1.0, |ui| {
            tight_kv_section(ui, "Recent Turns", state, MindWidget::RECENT_LAUNCHES);
            tight_status_section(ui, "Systemd Units", state, MindWidget::UNITS, slate());
        });
    });
}

// ---------------------------------------------------------------------------
// 3. Traffic Origins (Canonical 1×2 — ~243×438 px)
// ---------------------------------------------------------------------------

fn build_origins_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<OriginsWidget>) {
    ui.column_styled(
        BoxStyle {
            gap: size2(px(0.0), px(3.0)),
            grow: 1.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            hero_strip(ui, |ui| {
                tight_badge(ui, state.field(OriginsWidget::GEOIP_STATUS), slate());
                let (axes, features) = wght_tnum(700.0);
                single_line_rich(
                    ui,
                    state.field(OriginsWidget::UNIQUE_ORIGINS_KPI),
                    TextToken::Text,
                    axes,
                    features,
                );
            });
            hero_strip(ui, |ui| {
                single_line_rich(ui, "Cloud", TextToken::Placeholder, wght_axis(600.0), Vec::new());
                let (axes, features) = wght_tnum(700.0);
                single_line_rich(
                    ui,
                    state.field(OriginsWidget::CLOUD_SHARE_KPI),
                    TextToken::Text,
                    axes,
                    features,
                );
            });
            plot_box(ui, state, OriginsWidget::COUNTRY_SERIES, PlotMark::Bar, 40.0);
            tight_kv_section(ui, "Countries", state, OriginsWidget::COUNTRIES);
            tight_kv_section(ui, "Referers", state, OriginsWidget::REFERERS);
            tight_kv_section(ui, "Top ASNs", state, OriginsWidget::ASNS);
        },
    );
}

// ---------------------------------------------------------------------------
// 4. Forge Traffic (Canonical 2×1 — ~496×214 px)
// ---------------------------------------------------------------------------

fn build_forge_body(
    ui: &mut Ui<'_, DashCtx>,
    state: &StateHandle<ForgeWidget>,
    vec_state: &SurfaceVectorState,
) {
    split_row(ui, |ui| {
        weighted_pane(ui, 1.0, |ui| {
            hero_strip(ui, |ui| {
                tight_badge(ui, state.field(ForgeWidget::STATUS), slate());
                let (axes, features) = wght_tnum(700.0);
                single_line_rich(
                    ui,
                    state.field(ForgeWidget::RPM_KPI),
                    TextToken::Text,
                    axes,
                    features,
                );
            });
            vector_sparkline(
                ui,
                &vec_state.forge_rpm,
                152.0,
                40.0,
                rgba(96, 165, 250, 255),
                rgba(59, 130, 246, 140),
                rgba(59, 130, 246, 10),
                drop_shadow(0.0, 0.0, 6.0, rgba(59, 130, 246, 145)),
            );
            hero_strip(ui, |ui| {
                single_line_rich(ui, "Scrapers", TextToken::Placeholder, wght_axis(600.0), Vec::new());
                let (axes, features) = wght_tnum(700.0);
                single_line_rich(
                    ui,
                    state.field(ForgeWidget::SCRAPER_PCT_KPI),
                    TextToken::Text,
                    axes,
                    features,
                );
                single_line(ui, "·", TextToken::Placeholder);
                single_line_rich(
                    ui,
                    state.field(ForgeWidget::GIT_OPS_KPI),
                    TextToken::Placeholder,
                    wght_axis(500.0),
                    tnum_features(),
                );
            });
            hero_strip(ui, |ui| {
                flex_line_rich(
                    ui,
                    state.field(ForgeWidget::WEB_API_KPI),
                    TextToken::Placeholder,
                    wght_axis(500.0),
                    tnum_features(),
                );
            });
        });
        weighted_pane(ui, 1.15, |ui| {
            tight_kv_section(ui, "Top Repos", state, ForgeWidget::TOP_REPOS);
        });
    });

    ui.row_styled(
        BoxStyle {
            gap: size2(px(8.0), px(0.0)),
            align_items: ItemAlign::Center,
            justify_content: ContentAlign::SpaceBetween,
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            flex_line_rich(
                ui,
                state.field(ForgeWidget::ANUBIS_SUMMARY),
                TextToken::Placeholder,
                wght_axis(500.0),
                tnum_features(),
            );
            hero_strip(ui, |ui| {
                single_line_rich(ui, "Runner", TextToken::Placeholder, wght_axis(600.0), Vec::new());
                tight_badge(ui, state.field(ForgeWidget::RUNNER_KPI), slate());
            });
        },
    );
}

fn inspector_pill_button(
    ui: &mut Ui<'_, DashCtx>,
    label: String,
    tab: InspectorTab,
    bg: ColorRef,
    border_color: ColorRef,
) {
    ui.row_styled(
        BoxStyle {
            padding: edges(px(1.0)),
            align_items: ItemAlign::Center,
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint {
            background: Some(solid_fill(bg)),
            border: Some(border_solid(border_color, 1.0)),
            radii: CornerRadii::uniform(6.0),
            shadow: None,
        },
        |ui| {
            ui.button(label, move |ctx| {
                if ctx.widget_mode {
                    if ctx.active_inspector != Some(tab) {
                        ctx.active_inspector = Some(tab);
                        ctx.inspector_changed = true;
                    }
                    Reply::open_surface(WIDGET_INSPECTOR_SURFACE_KEY)
                } else {
                    let was_open = ctx.active_inspector.is_some();
                    if ctx.active_inspector != Some(tab) {
                        ctx.active_inspector = Some(tab);
                        ctx.inspector_changed = true;
                    }
                    if !was_open {
                        ctx.needs_rebuild = true;
                    }
                    Reply::ok()
                }
            });
        },
    );
}

fn inspector_tab_button(
    ui: &mut Ui<'_, DashCtx>,
    label: String,
    tab: InspectorTab,
    active: bool,
) {
    let paint = if active {
        Paint {
            background: Some(linear_gradient(
                0.0,
                0.0,
                110.0,
                28.0,
                vec![
                    (0.0, rgba(56, 189, 248, 86)),
                    (1.0, rgba(37, 99, 235, 118)),
                ],
            )),
            border: Some(border_solid(rgba(125, 211, 252, 215), 1.0)),
            radii: CornerRadii::uniform(6.0),
            shadow: Some(drop_shadow(0.0, 0.0, 8.0, rgba(56, 189, 248, 105))),
        }
    } else {
        Paint::default()
    };
    ui.row_styled(
        BoxStyle {
            padding: edges(px(1.0)),
            align_items: ItemAlign::Center,
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        paint,
        |ui| {
            ui.button(label, move |ctx| {
                if ctx.active_inspector != Some(tab) {
                    ctx.active_inspector = Some(tab);
                    ctx.inspector_changed = true;
                }
                Reply::ok()
            });
        },
    );
}

fn build_inspector_overlay(
    ui: &mut Ui<'_, DashCtx>,
    inspector: &StateHandle<InspectorState>,
    active_tab: InspectorTab,
    vec_state: &SurfaceVectorState,
) {
    let dismiss_cmd = ui.command("close_inspector", |ctx| {
        if ctx.active_inspector.is_some() {
            ctx.active_inspector = None;
            ctx.inspector_changed = true;
            ctx.needs_rebuild = true;
        }
        Reply::ok()
    });

    ui.overlay(Anchor::Viewport, true, &dismiss_cmd, |ui| {
        build_inspector_panel_card(
            ui,
            inspector,
            active_tab,
            vec_state,
            BoxStyle {
                size: size2(px(820.0), Dimension::Content),
                min_size: size2(px(540.0), px(280.0)),
                max_size: size2(pct(90.0), pct(82.0)),
                margin: edges(Dimension::Auto),
                padding: edges(px(0.0)),
                gap: size2(px(0.0), px(0.0)),
                overflow: Overflow::Clip,
                ..BoxStyle::default()
            },
            true,
        );
    });
}

fn build_inspector_panel_card(
    ui: &mut Ui<'_, DashCtx>,
    inspector: &StateHandle<InspectorState>,
    active_tab: InspectorTab,
    vec_state: &SurfaceVectorState,
    outer_style: BoxStyle,
    show_close_button: bool,
) {
    let active_tab_has_rows = match active_tab {
        InspectorTab::Alerts => vec_state.alerts_count > 0,
        InspectorTab::Incidents => vec_state.incidents_count > 0,
        InspectorTab::Failed => vec_state.failed_count > 0,
    };

    let row_badge_bg = match active_tab {
        InspectorTab::Alerts | InspectorTab::Failed => crimson(),
        InspectorTab::Incidents => amber(),
    };

    let overlay_paint = Paint {
        background: Some(linear_gradient(
            0.0,
            0.0,
            0.0,
            720.0,
            vec![
                (0.0, rgba(14, 20, 38, 240)),
                (1.0, rgba(8, 11, 22, 248)),
            ],
        )),
        border: Some(border_fill(
            linear_gradient(
                0.0,
                0.0,
                820.0,
                620.0,
                vec![
                    (0.0, rgba(125, 211, 252, 185)),
                    (0.5, rgba(59, 130, 246, 125)),
                    (1.0, rgba(99, 102, 241, 80)),
                ],
            ),
            1.0,
        )),
        radii: CornerRadii::uniform(14.0),
        shadow: Some(drop_shadow(0.0, 12.0, 28.0, rgba(0, 0, 0, 200))),
    };

    ui.column_styled(
        outer_style,
        overlay_paint,
        |ui| {
            ui.column_styled(
                BoxStyle {
                    size: size2(pct(100.0), px(2.0)),
                    shrink: 0.0,
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                accent_bar_paint(rgba(56, 189, 248, 255), rgba(59, 130, 246, 255)),
                |_| {},
            );

            ui.column_styled(
                BoxStyle {
                    padding: edges_xy(px(16.0), px(12.0)),
                    gap: size2(px(0.0), px(8.0)),
                    grow: 1.0,
                    shrink: 1.0,
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    ui.row_styled(
                        BoxStyle {
                            gap: size2(px(10.0), px(0.0)),
                            align_items: ItemAlign::Center,
                            justify_content: ContentAlign::SpaceBetween,
                            shrink: 0.0,
                            overflow: Overflow::Clip,
                            ..BoxStyle::default()
                        },
                        Paint::default(),
                        |ui| {
                            ui.row_styled(
                                BoxStyle {
                                    gap: size2(px(8.0), px(0.0)),
                                    align_items: ItemAlign::Center,
                                    grow: 1.0,
                                    basis: px(0.0),
                                    shrink: 1.0,
                                    overflow: Overflow::Clip,
                                    ..BoxStyle::default()
                                },
                                Paint::default(),
                                |ui| {
                                    single_line_rich(
                                        ui,
                                        "System Inspector",
                                        TextToken::Title,
                                        wght_axis(700.0),
                                        Vec::new(),
                                    );
                                    single_line_rich(
                                        ui,
                                        "\u{00B7}",
                                        TextToken::Placeholder,
                                        wght_axis(500.0),
                                        Vec::new(),
                                    );
                                    flex_line_rich(
                                        ui,
                                        inspector.field(InspectorState::TITLE),
                                        TextToken::Body,
                                        wght_axis(600.0),
                                        Vec::new(),
                                    );
                                },
                            );
                            ui.row_styled(
                                BoxStyle {
                                    gap: size2(px(6.0), px(0.0)),
                                    align_items: ItemAlign::Center,
                                    shrink: 0.0,
                                    overflow: Overflow::Clip,
                                    ..BoxStyle::default()
                                },
                                Paint::default(),
                                |ui| {
                                    inspector_tab_button(
                                        ui,
                                        format!("Alerts ({})", vec_state.alerts_count),
                                        InspectorTab::Alerts,
                                        active_tab == InspectorTab::Alerts,
                                    );
                                    inspector_tab_button(
                                        ui,
                                        format!("Incidents ({})", vec_state.incidents_count),
                                        InspectorTab::Incidents,
                                        active_tab == InspectorTab::Incidents,
                                    );
                                    inspector_tab_button(
                                        ui,
                                        format!("Failed ({})", vec_state.failed_count),
                                        InspectorTab::Failed,
                                        active_tab == InspectorTab::Failed,
                                    );
                                    if show_close_button {
                                        ui.button("Close", |ctx| {
                                            if ctx.active_inspector.is_some() {
                                                ctx.active_inspector = None;
                                                ctx.inspector_changed = true;
                                                ctx.needs_rebuild = true;
                                            }
                                            Reply::ok()
                                        });
                                    }
                                },
                            );
                        },
                    );

                    single_line_rich(
                        ui,
                        inspector.field(InspectorState::SUBTITLE),
                        TextToken::Placeholder,
                        wght_axis(500.0),
                        Vec::new(),
                    );

                    if active_tab_has_rows {
                        ui.scroll(|ui| {
                            ui.column_styled(
                                BoxStyle {
                                    gap: size2(px(0.0), px(6.0)),
                                    padding: edges_xy(px(0.0), px(2.0)),
                                    ..BoxStyle::default()
                                },
                                Paint::default(),
                                |ui| {
                                    ui.repeat(
                                        inspector.collection(InspectorState::ROWS),
                                        InspectorItemRow::KEY,
                                        |ui, item| {
                                            ui.column_styled(
                                                BoxStyle {
                                                    padding: edges_xy(px(10.0), px(8.0)),
                                                    gap: size2(px(0.0), px(4.0)),
                                                    shrink: 0.0,
                                                    overflow: Overflow::Clip,
                                                    ..BoxStyle::default()
                                                },
                                                kpi_well_paint(),
                                                |ui| {
                                                    ui.row_styled(
                                                        BoxStyle {
                                                            gap: size2(px(8.0), px(0.0)),
                                                            align_items: ItemAlign::Center,
                                                            justify_content:
                                                                ContentAlign::SpaceBetween,
                                                            shrink: 0.0,
                                                            overflow: Overflow::Clip,
                                                            ..BoxStyle::default()
                                                        },
                                                        Paint::default(),
                                                        |ui| {
                                                            ui.row_styled(
                                                                BoxStyle {
                                                                    gap: size2(px(8.0), px(0.0)),
                                                                    align_items: ItemAlign::Center,
                                                                    grow: 1.0,
                                                                    basis: px(0.0),
                                                                    shrink: 1.0,
                                                                    overflow: Overflow::Clip,
                                                                    ..BoxStyle::default()
                                                                },
                                                                Paint::default(),
                                                                |ui| {
                                                                    tight_badge(
                                                                        ui,
                                                                        item.field(
                                                                            InspectorItemRow::BADGE,
                                                                        ),
                                                                        row_badge_bg.clone(),
                                                                    );
                                                                    ui.column_styled(
                                                                        BoxStyle {
                                                                            grow: 1.0,
                                                                            basis: px(0.0),
                                                                            shrink: 1.0,
                                                                            overflow:
                                                                                Overflow::Clip,
                                                                            ..BoxStyle::default()
                                                                        },
                                                                        Paint::default(),
                                                                        |ui| {
                                                                            ui.text_rich(
                                                                                item.field(
                                                                                    InspectorItemRow::SUBJECT,
                                                                                ),
                                                                                TextToken::Text,
                                                                                true,
                                                                                None,
                                                                                false,
                                                                                wght_axis(650.0),
                                                                                Vec::new(),
                                                                                None,
                                                                            );
                                                                        },
                                                                    );
                                                                },
                                                            );
                                                            single_line_rich(
                                                                ui,
                                                                item.field(
                                                                    InspectorItemRow::AGE,
                                                                ),
                                                                TextToken::Placeholder,
                                                                wght_axis(600.0),
                                                                tnum_features(),
                                                            );
                                                        },
                                                    );
                                                    ui.text_rich(
                                                        item.field(InspectorItemRow::DETAIL),
                                                        TextToken::Placeholder,
                                                        true,
                                                        None,
                                                        false,
                                                        wght_axis(500.0),
                                                        tnum_features(),
                                                        None,
                                                    );
                                                },
                                            );
                                        },
                                    );
                                },
                            );
                        });
                    } else {
                        ui.column_styled(
                            BoxStyle {
                                padding: edges_xy(px(16.0), px(28.0)),
                                align_items: ItemAlign::Center,
                                justify_content: ContentAlign::Center,
                                shrink: 0.0,
                                overflow: Overflow::Clip,
                                ..BoxStyle::default()
                            },
                            kpi_well_paint(),
                            |ui| {
                                single_line_rich(
                                    ui,
                                    inspector.field(InspectorState::EMPTY_MESSAGE),
                                    TextToken::Body,
                                    wght_axis(600.0),
                                    Vec::new(),
                                );
                            },
                        );
                    }
                },
            );
        },
    );
}

// ---------------------------------------------------------------------------
// 5. Game Lobbies (Canonical 2×1 — ~496×214 px)
// ---------------------------------------------------------------------------

fn build_games_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<GamesWidget>) {
    ui.row_styled(
        BoxStyle {
            gap: size2(px(8.0), px(0.0)),
            grow: 1.0,
            shrink: 1.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            weighted_pane(ui, 0.98, |ui| {
                kpi_strip(ui, |ui| {
                    compact_kpi_tile(ui, "PLAYERS", state.field(GamesWidget::PLAYERS_KPI));
                    compact_kpi_tile(ui, "PING", state.field(GamesWidget::AVG_PING_KPI));
                });
                plot_box(ui, state, GamesWidget::PLAYER_SERIES, PlotMark::Area, 38.0);
                ui.row_styled(
                    BoxStyle {
                        wrap: Wrap::Wrap,
                        gap: size2(px(4.0), px(0.0)),
                        align_items: ItemAlign::Center,
                        shrink: 0.0,
                        overflow: Overflow::Clip,
                        ..BoxStyle::default()
                    },
                    Paint::default(),
                    |ui| {
                        single_line_rich(
                            ui,
                            state.field(GamesWidget::SERVICES_KPI),
                            TextToken::Text,
                            wght_axis(600.0),
                            tnum_features(),
                        );
                        single_line(ui, "\u{00B7}", TextToken::Placeholder);
                        ui.text_rich(
                            state.field(GamesWidget::INCIDENTS_SUMMARY),
                            TextToken::Placeholder,
                            true,
                            None,
                            false,
                            wght_axis(500.0),
                            tnum_features(),
                            None,
                        );
                    },
                );
            });
            weighted_pane(ui, 1.02, |ui| {
                ui.column_styled(
                    BoxStyle {
                        gap: size2(px(0.0), px(2.0)),
                        shrink: 0.0,
                        overflow: Overflow::Clip,
                        ..BoxStyle::default()
                    },
                    Paint::default(),
                    |ui| {
                        single_line_rich(
                            ui,
                            "Active Lobbies",
                            TextToken::Placeholder,
                            wght_axis(600.0),
                            Vec::new(),
                        );
                        ui.repeat(
                            state.collection(GamesWidget::LOBBIES),
                            GameServerRow::KEY,
                            |ui, item| {
                                ui.column_styled(
                                    BoxStyle {
                                        gap: size2(px(0.0), px(0.0)),
                                        shrink: 0.0,
                                        overflow: Overflow::Clip,
                                        ..BoxStyle::default()
                                    },
                                    Paint::default(),
                                    |ui| {
                                        ui.row_styled(
                                            BoxStyle {
                                                gap: size2(px(6.0), px(0.0)),
                                                align_items: ItemAlign::Center,
                                                shrink: 0.0,
                                                overflow: Overflow::Clip,
                                                ..BoxStyle::default()
                                            },
                                            Paint::default(),
                                            |ui| {
                                                flex_line_rich(
                                                    ui,
                                                    item.field(GameServerRow::NAME),
                                                    TextToken::Body,
                                                    wght_axis(600.0),
                                                    Vec::new(),
                                                );
                                                single_line_rich(
                                                    ui,
                                                    item.field(GameServerRow::PING),
                                                    TextToken::Placeholder,
                                                    wght_axis(500.0),
                                                    tnum_features(),
                                                );
                                            },
                                        );
                                        ui.row_styled(
                                            BoxStyle {
                                                gap: size2(px(6.0), px(0.0)),
                                                align_items: ItemAlign::Center,
                                                shrink: 0.0,
                                                overflow: Overflow::Clip,
                                                ..BoxStyle::default()
                                            },
                                            Paint::default(),
                                            |ui| {
                                                single_line_rich(
                                                    ui,
                                                    item.field(GameServerRow::CAPACITY_BAR),
                                                    TextToken::Text,
                                                    wght_axis(600.0),
                                                    tnum_features(),
                                                );
                                                flex_line(
                                                    ui,
                                                    item.field(GameServerRow::DETAIL),
                                                    TextToken::Placeholder,
                                                );
                                            },
                                        );
                                    },
                                );
                            },
                        );
                    },
                );
                ui.bento_styled(
                    BoxStyle {
                        grid_columns: vec![fr(1.0), fr(1.0)],
                        gap: size2(px(3.0), px(3.0)),
                        shrink: 0.0,
                        overflow: Overflow::Clip,
                        ..BoxStyle::default()
                    },
                    Paint::default(),
                    |ui| {
                        ui.repeat(
                            state.collection(GamesWidget::SERVICES),
                            StatusRow::KEY,
                            |ui, item| {
                                ui.row_styled(
                                    BoxStyle {
                                        gap: size2(px(3.0), px(0.0)),
                                        padding: edges_xy(px(4.0), px(1.0)),
                                        align_items: ItemAlign::Center,
                                        justify_content: ContentAlign::SpaceBetween,
                                        shrink: 0.0,
                                        overflow: Overflow::Clip,
                                        ..BoxStyle::default()
                                    },
                                    service_chip_paint(),
                                    |ui| {
                                        flex_line(ui, item.field(StatusRow::NAME), TextToken::Text);
                                        single_line_rich(
                                            ui,
                                            item.field(StatusRow::STATUS),
                                            TextToken::Placeholder,
                                            wght_axis(600.0),
                                            Vec::new(),
                                        );
                                    },
                                );
                            },
                        );
                    },
                );
            });
        },
    );
}

// ---------------------------------------------------------------------------
// 6. Host & Services (Canonical 1×1 — ~243×214 px)
// ---------------------------------------------------------------------------

fn build_host_body(
    ui: &mut Ui<'_, DashCtx>,
    state: &StateHandle<HostWidget>,
    vec_state: &SurfaceVectorState,
) {
    let disk_colors = if vec_state.host_disk_pct >= 90 {
        (
            (rgba(251, 113, 133, 255), rgba(225, 29, 72, 255)),
            rgba(251, 113, 133, 140),
        )
    } else if vec_state.host_disk_pct >= 75 {
        (
            (rgba(251, 191, 36, 255), rgba(245, 158, 11, 255)),
            rgba(251, 191, 36, 140),
        )
    } else {
        (
            (rgba(52, 211, 153, 255), rgba(16, 185, 129, 255)),
            rgba(52, 211, 153, 140),
        )
    };

    let (spark_crest, spark_top, spark_bot, spark_glow) = if vec_state.host_degraded {
        (
            rgba(251, 113, 133, 255),
            rgba(251, 113, 133, 140),
            rgba(225, 29, 72, 10),
            drop_shadow(0.0, 0.0, 5.0, rgba(251, 113, 133, 145)),
        )
    } else {
        (
            rgba(52, 211, 153, 255),
            rgba(52, 211, 153, 140),
            rgba(16, 185, 129, 10),
            drop_shadow(0.0, 0.0, 5.0, rgba(52, 211, 153, 145)),
        )
    };

    ui.column_styled(
        BoxStyle {
            gap: size2(px(0.0), px(3.0)),
            grow: 1.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            ui.row_styled(
                BoxStyle {
                    gap: size2(px(4.0), px(0.0)),
                    align_items: ItemAlign::Center,
                    shrink: 0.0,
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    ui.row_styled(
                        BoxStyle {
                            padding: edges_xy(px(4.0), px(1.0)),
                            align_items: ItemAlign::Center,
                            shrink: 0.0,
                            overflow: Overflow::Clip,
                            ..BoxStyle::default()
                        },
                        Paint {
                            background: Some(solid_fill(slate())),
                            border: None,
                            radii: CornerRadii::uniform(4.0),
                            shadow: None,
                        },
                        |ui| {
                            ui.text_rich(
                                state.field(HostWidget::STATUS),
                                TextToken::Text,
                                false,
                                one_line(),
                                false,
                                wght_axis(600.0),
                                tnum_features(),
                                None,
                            );
                        },
                    );
                    ui.column_styled(
                        BoxStyle {
                            grow: 1.0,
                            basis: px(0.0),
                            min_size: size2(px(72.0), px(0.0)),
                            shrink: 1.0,
                            overflow: Overflow::Clip,
                            ..BoxStyle::default()
                        },
                        Paint::default(),
                        |ui| {
                            ui.text_rich(
                                state.field(HostWidget::HOSTNAME),
                                TextToken::Text,
                                false,
                                one_line(),
                                false,
                                wght_axis(600.0),
                                Vec::new(),
                                None,
                            );
                        },
                    );
                    single_line_rich(
                        ui,
                        state.field(HostWidget::UPTIME_KPI),
                        TextToken::Placeholder,
                        wght_axis(500.0),
                        tnum_features(),
                    );
                },
            );
            kpi_strip(ui, |ui| {
                radial_arc_gauge(
                    ui,
                    "RAM",
                    HostWidget::RAM_BAR,
                    vec_state.host_ram_pct,
                    (rgba(56, 189, 248, 255), rgba(59, 130, 246, 255)),
                    rgba(56, 189, 248, 140),
                );
                radial_arc_gauge(
                    ui,
                    "Disk",
                    HostWidget::DISK_BAR,
                    vec_state.host_disk_pct,
                    disk_colors.0,
                    disk_colors.1,
                );
            });
            hero_strip(ui, |ui| {
                single_line_rich(ui, "Load", TextToken::Placeholder, wght_axis(600.0), Vec::new());
                let (axes, features) = wght_tnum(600.0);
                flex_line_rich(
                    ui,
                    state.field(HostWidget::LOAD_KPI),
                    TextToken::Text,
                    axes,
                    features,
                );
            });
            vector_sparkline(
                ui,
                &vec_state.host_load,
                156.0,
                28.0,
                spark_crest,
                spark_top,
                spark_bot,
                spark_glow,
            );
            hero_strip(ui, |ui| {
                if vec_state.failed_count > 0 {
                    inspector_pill_button(
                        ui,
                        format!("{} FAILED \u{203A}", vec_state.failed_count),
                        InspectorTab::Failed,
                        crimson(),
                        rgba(251, 113, 133, 210),
                    );
                }
                flex_line_rich(
                    ui,
                    state.field(HostWidget::FAILED_KPI),
                    TextToken::Placeholder,
                    wght_axis(500.0),
                    tnum_features(),
                );
            });
        },
    );
}
