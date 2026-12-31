//! Declarative Ansuz / Yggdrasil Thing 3 vector dashboard built via `thing_contract::authoring`.
//!
//! Features obsidian glass cards, specular linear-gradient borders, elevation shadows, a live
//! 5-facet Escher Ansuz rune (`Resources/Icons/ansuz.svg`) in the header bar, reactive radial arc
//! gauges (`PathArc.end_rad: ValFiniteF64::Bind` + `ColorVal::Bind` + `cache_key: None`), reactive
//! `DimensionVal::Percent` Human/Bot bar, reactive `ValBool::Bind` alert/incident/failed pills,
//! 0ms `:hover`/`:active` `InteractionStyles`, `CursorIcon::Pointer`, native `tooltip`s, glowing
//! gradient area sparklines, OpenType `wght`/`tnum` typography, and an explicit 5-column gapless
//! bento grid (`5×3`, 15/15 cells).

use std::f64::consts::FRAC_PI_2;

use thing_contract::authoring::{
    BoxBuilder, FieldBind, FieldRef, IntoColorVal, IntoValString, PathBuilder, StateRecord,
    StateRef, SurfaceBuilder, Ui, button, col, fr, grid, hex, item, path, pct, plot, px, repeat,
    rgba, row, text,
};
use thing_contract::{
    Anchor, ColorVal, CommandInvocation, CommandResult, ContentAlign, CursorIcon,
    EMPTY_PAYLOAD_SCHEMA, Effect, FillPaint, FiniteF64, FlexWrap, Gradient, GradientKind,
    GradientStop, ItemAlign, LinearGradient, Node, OpenSurfaceEffect, Overflow, PlotMark, Position,
    Seq, StrokeCap, SurfaceDocument, Version,
};

use crate::model::{
    BadgeRow, CardSpan, DashboardMeta, ForgeFilterMode, ForgeWidget, GameServerRow, GamesWidget,
    HiddenWidgetRow, HostWidget, InspectorItemRow, InspectorState, InspectorTab, KEY_FORGE,
    KEY_GAMES, KEY_HOST, KEY_INSPECTOR, KEY_META, KEY_MIND, KEY_ORIGINS, KEY_TRAFFIC, KVRow,
    LayoutState, MindActivityRow, MindWidget, OriginsWidget, StatusRow, TimeWindow, TrafficWidget,
    WidgetId,
};
use crate::{PROVIDER_ID, SURFACE_LABEL};

pub const WIDGET_INSPECTOR_SURFACE_KEY: &str = "thing:surface:yggdrasil.dash.inspector";

// Explicit Thing 3 command IDs.
pub const CMD_WINDOW_5M: &str = "window.5m";
pub const CMD_WINDOW_1H: &str = "window.1h";
pub const CMD_WINDOW_24H: &str = "window.24h";
pub const CMD_FORGE_FILTERED: &str = "forge_filter.filtered";
pub const CMD_FORGE_RAW: &str = "forge_filter.raw";
pub const CMD_HIDE_TRAFFIC: &str = "hide.traffic";
pub const CMD_HIDE_MIND: &str = "hide.mind";
pub const CMD_HIDE_ORIGINS: &str = "hide.origins";
pub const CMD_HIDE_FORGE: &str = "hide.forge";
pub const CMD_HIDE_GAMES: &str = "hide.games";
pub const CMD_HIDE_HOST: &str = "hide.host";
pub const CMD_SHOW: &str = "show";
pub const CMD_OPEN_ALERTS: &str = "inspector.open.alerts";
pub const CMD_OPEN_INCIDENTS: &str = "inspector.open.incidents";
pub const CMD_OPEN_FAILED: &str = "inspector.open.failed";
pub const CMD_TAB_ALERTS: &str = "inspector.tab.alerts";
pub const CMD_TAB_INCIDENTS: &str = "inspector.tab.incidents";
pub const CMD_TAB_FAILED: &str = "inspector.tab.failed";
pub const CMD_INSPECTOR_CLOSE: &str = "inspector.close";

// Deterministic static cache keys ONLY for static paths (never on reactive Val::Bind paths).
const CACHE_ANSUZ_BASE: i64 = 0x414E_5355_5A00_0001_u64 as i64;
const CACHE_ANSUZ_BG: i64 = 0x414E_5355_5A00_0010_u64 as i64;
const CACHE_ANSUZ_RIM: i64 = 0x414E_5355_5A00_0011_u64 as i64;
const CACHE_GAUGE_TRACK: i64 = 0x414E_5355_5A00_0100_u64 as i64;

/// Structural surface identity for sparkline polyline geometry and layout/tab/window swaps.
/// Pure telemetry values (percentages, gauge angles, threshold colors, text, pill booleans) are
/// deliberately excluded so they update via `0x03 AdmitState` with ZERO `0x02` rebuilds.
#[derive(Clone, Debug, PartialEq)]
pub struct StructuralKey {
    pub window: TimeWindow,
    pub forge_filter: ForgeFilterMode,
    pub layout: LayoutState,
    pub active_inspector: Option<InspectorTab>,
    pub traffic_rpm: Vec<f64>,
    pub forge_rpm: Vec<f64>,
    pub host_load: Vec<f64>,
}

impl StructuralKey {
    pub fn for_main(
        ctx: &DashCtx,
        traffic_rpm: &[f64],
        forge_rpm: &[f64],
        host_load: &[f64],
    ) -> Self {
        Self {
            window: ctx.window,
            forge_filter: ctx.forge_filter,
            layout: ctx.layout.clone(),
            active_inspector: ctx.active_inspector,
            traffic_rpm: traffic_rpm.to_vec(),
            forge_rpm: forge_rpm.to_vec(),
            host_load: host_load.to_vec(),
        }
    }

    pub fn for_card(
        id: WidgetId,
        ctx: &DashCtx,
        traffic_rpm: &[f64],
        forge_rpm: &[f64],
        host_load: &[f64],
    ) -> Self {
        match id {
            WidgetId::Traffic => Self {
                window: ctx.window,
                forge_filter: ForgeFilterMode::Filtered,
                layout: LayoutState::default(),
                active_inspector: None,
                traffic_rpm: traffic_rpm.to_vec(),
                forge_rpm: Vec::new(),
                host_load: Vec::new(),
            },
            WidgetId::Forge => Self {
                window: TimeWindow::M5,
                forge_filter: ctx.forge_filter,
                layout: LayoutState::default(),
                active_inspector: None,
                traffic_rpm: Vec::new(),
                forge_rpm: forge_rpm.to_vec(),
                host_load: Vec::new(),
            },
            WidgetId::Host => Self {
                window: TimeWindow::M5,
                forge_filter: ForgeFilterMode::Filtered,
                layout: LayoutState::default(),
                active_inspector: None,
                traffic_rpm: Vec::new(),
                forge_rpm: Vec::new(),
                host_load: host_load.to_vec(),
            },
            WidgetId::Mind | WidgetId::Origins | WidgetId::Games => Self {
                window: TimeWindow::M5,
                forge_filter: ForgeFilterMode::Filtered,
                layout: LayoutState::default(),
                active_inspector: None,
                traffic_rpm: Vec::new(),
                forge_rpm: Vec::new(),
                host_load: Vec::new(),
            },
        }
    }

    pub fn for_inspector(active_tab: InspectorTab) -> Self {
        Self {
            window: TimeWindow::M5,
            forge_filter: ForgeFilterMode::Filtered,
            layout: LayoutState::default(),
            active_inspector: Some(active_tab),
            traffic_rpm: Vec::new(),
            forge_rpm: Vec::new(),
            host_load: Vec::new(),
        }
    }
}

/// Shared mutable provider context updated by command invocations.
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

pub const fn hide_command_for(id: WidgetId) -> &'static str {
    match id {
        WidgetId::Traffic => CMD_HIDE_TRAFFIC,
        WidgetId::Mind => CMD_HIDE_MIND,
        WidgetId::Origins => CMD_HIDE_ORIGINS,
        WidgetId::Forge => CMD_HIDE_FORGE,
        WidgetId::Games => CMD_HIDE_GAMES,
        WidgetId::Host => CMD_HIDE_HOST,
    }
}

pub fn dispatch_command(ctx: &mut DashCtx, inv: &CommandInvocation) -> CommandResult {
    let set_window = |ctx: &mut DashCtx, w: TimeWindow| {
        if ctx.window != w {
            ctx.window = w;
            ctx.window_changed = true;
        }
        CommandResult::completed(inv, Seq::first(), None, false, None)
    };
    let set_filter = |ctx: &mut DashCtx, m: ForgeFilterMode| {
        if ctx.forge_filter != m {
            ctx.forge_filter = m;
            ctx.forge_filter_changed = true;
        }
        CommandResult::completed(inv, Seq::first(), None, false, None)
    };
    let hide_widget = |ctx: &mut DashCtx, id: WidgetId| {
        if ctx.layout.hide(id) {
            ctx.needs_rebuild = true;
        }
        CommandResult::completed(inv, Seq::first(), None, false, None)
    };
    let open_inspector = |ctx: &mut DashCtx, tab: InspectorTab| {
        if ctx.widget_mode {
            if ctx.active_inspector != Some(tab) {
                ctx.active_inspector = Some(tab);
                ctx.inspector_changed = true;
            }
            CommandResult::completed(
                inv,
                Seq::first(),
                None,
                false,
                Some(Effect::OpenSurface(OpenSurfaceEffect {
                    key: WIDGET_INSPECTOR_SURFACE_KEY.to_string(),
                })),
            )
        } else {
            let was_open = ctx.active_inspector.is_some();
            if ctx.active_inspector != Some(tab) {
                ctx.active_inspector = Some(tab);
                ctx.inspector_changed = true;
            }
            if !was_open {
                ctx.needs_rebuild = true;
            }
            CommandResult::completed(inv, Seq::first(), None, false, None)
        }
    };

    match inv.command.as_str() {
        CMD_WINDOW_5M => set_window(ctx, TimeWindow::M5),
        CMD_WINDOW_1H => set_window(ctx, TimeWindow::H1),
        CMD_WINDOW_24H => set_window(ctx, TimeWindow::H24),
        CMD_FORGE_FILTERED => set_filter(ctx, ForgeFilterMode::Filtered),
        CMD_FORGE_RAW => set_filter(ctx, ForgeFilterMode::Raw),
        CMD_HIDE_TRAFFIC => hide_widget(ctx, WidgetId::Traffic),
        CMD_HIDE_MIND => hide_widget(ctx, WidgetId::Mind),
        CMD_HIDE_ORIGINS => hide_widget(ctx, WidgetId::Origins),
        CMD_HIDE_FORGE => hide_widget(ctx, WidgetId::Forge),
        CMD_HIDE_GAMES => hide_widget(ctx, WidgetId::Games),
        CMD_HIDE_HOST => hide_widget(ctx, WidgetId::Host),
        CMD_SHOW => {
            let Some(key) = inv.items.first().map(String::as_str) else {
                return CommandResult::failed(inv, Seq::first(), "show requires widget key in items");
            };
            let Some(id) = WidgetId::from_key(key) else {
                return CommandResult::failed(inv, Seq::first(), format!("unknown widget key {key:?}"));
            };
            if ctx.layout.show(id) {
                ctx.needs_rebuild = true;
            }
            CommandResult::completed(inv, Seq::first(), None, false, None)
        }
        CMD_OPEN_ALERTS => open_inspector(ctx, InspectorTab::Alerts),
        CMD_OPEN_INCIDENTS => open_inspector(ctx, InspectorTab::Incidents),
        CMD_OPEN_FAILED => open_inspector(ctx, InspectorTab::Failed),
        CMD_TAB_ALERTS => {
            if ctx.active_inspector != Some(InspectorTab::Alerts) {
                ctx.active_inspector = Some(InspectorTab::Alerts);
                ctx.inspector_changed = true;
            }
            CommandResult::completed(inv, Seq::first(), None, false, None)
        }
        CMD_TAB_INCIDENTS => {
            if ctx.active_inspector != Some(InspectorTab::Incidents) {
                ctx.active_inspector = Some(InspectorTab::Incidents);
                ctx.inspector_changed = true;
            }
            CommandResult::completed(inv, Seq::first(), None, false, None)
        }
        CMD_TAB_FAILED => {
            if ctx.active_inspector != Some(InspectorTab::Failed) {
                ctx.active_inspector = Some(InspectorTab::Failed);
                ctx.inspector_changed = true;
            }
            CommandResult::completed(inv, Seq::first(), None, false, None)
        }
        CMD_INSPECTOR_CLOSE => {
            if ctx.active_inspector.is_some() {
                ctx.active_inspector = None;
                ctx.inspector_changed = true;
                ctx.needs_rebuild = true;
            }
            CommandResult::completed(inv, Seq::first(), None, false, None)
        }
        other => CommandResult::failed(inv, Seq::first(), format!("unknown command {other:?}")),
    }
}

// ---------------------------------------------------------------------------
// Obsidian / Ice-Cyan / Cobalt / Indigo Material Palette
// ---------------------------------------------------------------------------

fn fin(v: f64) -> FiniteF64 {
    FiniteF64::try_new(v).expect("expected finite f64")
}

fn linear_gradient<C: IntoColorVal>(
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    stops: Vec<(f64, C)>,
) -> FillPaint {
    FillPaint::Gradient(Gradient {
        gradient_kind: GradientKind::Linear(LinearGradient {
            start_x: fin(x1),
            start_y: fin(y1),
            end_x: fin(x2),
            end_y: fin(y2),
        }),
        stops: stops
            .into_iter()
            .map(|(offset, color)| GradientStop {
                offset: fin(offset),
                color: color.into_color_val(),
            })
            .collect(),
    })
}

fn apply_obsidian_glass(b: BoxBuilder, grad_end_y: f64) -> BoxBuilder {
    b.bg(linear_gradient(
        0.0,
        0.0,
        0.0,
        grad_end_y,
        vec![
            (0.0, rgba(14, 20, 38, 184)),
            (1.0, rgba(8, 11, 22, 204)),
        ],
    ))
    .border(
        1.0,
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
    )
    .radius(14.0)
    .shadow(0.0, 8.0, 18.0, rgba(0, 0, 0, 145))
}

fn apply_kpi_well(b: BoxBuilder) -> BoxBuilder {
    b.bg(rgba(6, 9, 19, 185))
        .border(1.0, rgba(82, 108, 168, 80))
        .radius(8.0)
}

fn apply_plot_well(b: BoxBuilder) -> BoxBuilder {
    b.bg(rgba(6, 9, 19, 195))
        .border(1.0, rgba(74, 98, 158, 78))
        .radius(8.0)
}

fn apply_service_chip(b: BoxBuilder) -> BoxBuilder {
    b.bg(rgba(16, 22, 42, 210))
        .border(1.0, rgba(84, 110, 172, 95))
        .radius(5.0)
}

fn static_widget_accent(widget_id: WidgetId) -> (thing_contract::ColorRef, thing_contract::ColorRef) {
    match widget_id {
        WidgetId::Traffic => (rgba(56, 189, 248, 255), rgba(2, 132, 199, 255)),
        WidgetId::Mind => (rgba(129, 140, 248, 255), rgba(79, 70, 229, 255)),
        WidgetId::Origins => (rgba(45, 212, 191, 255), rgba(14, 165, 233, 255)),
        WidgetId::Forge => (rgba(96, 165, 250, 255), rgba(59, 130, 246, 255)),
        WidgetId::Games | WidgetId::Host => (rgba(251, 191, 36, 255), rgba(245, 158, 11, 255)),
    }
}

fn emerald() -> thing_contract::ColorRef {
    rgba(16, 185, 129, 230)
}

fn slate() -> thing_contract::ColorRef {
    rgba(42, 54, 92, 220)
}

fn amber() -> thing_contract::ColorRef {
    rgba(217, 119, 6, 235)
}

fn crimson() -> thing_contract::ColorRef {
    rgba(225, 29, 72, 235)
}

fn declare_commands(mut sb: SurfaceBuilder, cmds: &[&str]) -> SurfaceBuilder {
    for &id in cmds {
        sb = sb.command(id, EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new());
    }
    sb
}

pub fn build_surface(version: Version, key: &StructuralKey) -> SurfaceDocument {
    let meta = StateRef::<DashboardMeta>::new(KEY_META);
    let inspector = StateRef::<InspectorState>::new(KEY_INSPECTOR);

    let mut root = col()
        .size(pct(100.0), pct(100.0))
        .overflow(Overflow::Clip)
        .padding(px(12.0))
        .gap_xy(0.0, 10.0)
        .child(build_header(&meta, key.window));

    let mut bento = grid()
        .grid_columns(vec![fr(1.0), fr(1.0), fr(1.0), fr(1.0), fr(1.0)])
        .grid_auto_rows(px(214.0))
        .gap(px(10.0))
        .grow(1.0)
        .overflow(Overflow::Scroll);

    for widget_id in WidgetId::ALL {
        if !key.layout.is_visible(widget_id) {
            continue;
        }
        bento = bento.child(build_card_by_id(widget_id, key, true, true, false));
    }
    root = root.child(bento);

    if let Some(active_tab) = key.active_inspector {
        root = root.child(build_inspector_overlay(&inspector, active_tab));
    }

    declare_commands(
        Ui::surface(
            PROVIDER_ID,
            SURFACE_LABEL,
            version,
            "Ansuz — Yggdrasil Live Dashboard",
        ),
        &[
            CMD_WINDOW_5M,
            CMD_WINDOW_1H,
            CMD_WINDOW_24H,
            CMD_FORGE_FILTERED,
            CMD_FORGE_RAW,
            CMD_HIDE_TRAFFIC,
            CMD_HIDE_MIND,
            CMD_HIDE_ORIGINS,
            CMD_HIDE_FORGE,
            CMD_HIDE_GAMES,
            CMD_HIDE_HOST,
            CMD_SHOW,
            CMD_OPEN_ALERTS,
            CMD_OPEN_INCIDENTS,
            CMD_OPEN_FAILED,
            CMD_TAB_ALERTS,
            CMD_TAB_INCIDENTS,
            CMD_TAB_FAILED,
            CMD_INSPECTOR_CLOSE,
        ],
    )
    .root(root)
    .build()
}

pub fn build_widget_card_surface(
    widget_id: WidgetId,
    version: Version,
    key: &StructuralKey,
) -> SurfaceDocument {
    let cmds: &[&str] = match widget_id {
        WidgetId::Traffic => &[CMD_WINDOW_5M, CMD_WINDOW_1H, CMD_WINDOW_24H],
        WidgetId::Mind => &[CMD_OPEN_ALERTS],
        WidgetId::Origins => &[],
        WidgetId::Forge => &[CMD_FORGE_FILTERED, CMD_FORGE_RAW],
        WidgetId::Games => &[CMD_OPEN_INCIDENTS],
        WidgetId::Host => &[CMD_OPEN_FAILED],
    };

    declare_commands(
        Ui::surface(PROVIDER_ID, widget_id.key(), version, widget_id.title()),
        cmds,
    )
    .root(build_card_by_id(widget_id, key, false, false, true))
    .build()
}

pub fn build_widget_inspector_surface(
    version: Version,
    active_tab: InspectorTab,
) -> SurfaceDocument {
    let inspector = StateRef::<InspectorState>::new(KEY_INSPECTOR);
    let outer = col()
        .size(pct(100.0), pct(100.0))
        .padding(px(0.0))
        .gap(px(0.0))
        .overflow(Overflow::Clip);

    declare_commands(
        Ui::surface(PROVIDER_ID, "inspector", version, "System Inspector"),
        &[CMD_TAB_ALERTS, CMD_TAB_INCIDENTS, CMD_TAB_FAILED],
    )
    .root(build_inspector_panel_card(&inspector, active_tab, outer, false))
    .build()
}

fn build_card_by_id(
    widget_id: WidgetId,
    key: &StructuralKey,
    apply_grid_span: bool,
    show_hide_button: bool,
    widget_mode: bool,
) -> Node {
    let span = widget_id.canonical_span();
    match widget_id {
        WidgetId::Traffic => {
            let traffic = StateRef::<TrafficWidget>::new(KEY_TRAFFIC);
            let (c0, c1) = static_widget_accent(widget_id);
            let mut actions = Vec::new();
            if widget_mode {
                actions.push(window_button("5m", CMD_WINDOW_5M, key.window == TimeWindow::M5));
                actions.push(window_button("1h", CMD_WINDOW_1H, key.window == TimeWindow::H1));
                actions.push(window_button("24h", CMD_WINDOW_24H, key.window == TimeWindow::H24));
            }
            build_glass_card(
                widget_id,
                span,
                c0,
                c1,
                apply_grid_span,
                show_hide_button,
                vec![conditional_badge(&traffic, TrafficWidget::SPIKE_BADGES, amber())],
                actions,
                build_traffic_body(&traffic, &key.traffic_rpm),
            )
        }
        WidgetId::Mind => {
            let mind = StateRef::<MindWidget>::new(KEY_MIND);
            let (c0, c1) = static_widget_accent(widget_id);
            build_glass_card(
                widget_id,
                span,
                c0,
                c1,
                apply_grid_span,
                show_hide_button,
                vec![inspector_pill_button(
                    mind.field(MindWidget::ALERT_PILL_LABEL),
                    mind.field(MindWidget::HAS_ALERT),
                    CMD_OPEN_ALERTS,
                    crimson(),
                    rgba(251, 113, 133, 210),
                    "Inspect active Mind & Face alerts",
                )],
                Vec::new(),
                build_mind_body(&mind),
            )
        }
        WidgetId::Origins => {
            let origins = StateRef::<OriginsWidget>::new(KEY_ORIGINS);
            let (c0, c1) = static_widget_accent(widget_id);
            build_glass_card(
                widget_id,
                span,
                c0,
                c1,
                apply_grid_span,
                show_hide_button,
                Vec::new(),
                Vec::new(),
                build_origins_body(&origins),
            )
        }
        WidgetId::Forge => {
            let forge = StateRef::<ForgeWidget>::new(KEY_FORGE);
            let (c0, c1) = static_widget_accent(widget_id);
            build_glass_card(
                widget_id,
                span,
                c0,
                c1,
                apply_grid_span,
                show_hide_button,
                Vec::new(),
                vec![
                    forge_filter_button(
                        "Filtered",
                        CMD_FORGE_FILTERED,
                        key.forge_filter == ForgeFilterMode::Filtered,
                    ),
                    forge_filter_button(
                        "Raw",
                        CMD_FORGE_RAW,
                        key.forge_filter == ForgeFilterMode::Raw,
                    ),
                ],
                build_forge_body(&forge, &key.forge_rpm),
            )
        }
        WidgetId::Games => {
            let games = StateRef::<GamesWidget>::new(KEY_GAMES);
            let (c0, c1) = static_widget_accent(widget_id);
            build_glass_card(
                widget_id,
                span,
                c0,
                c1,
                apply_grid_span,
                show_hide_button,
                vec![inspector_pill_button(
                    games.field(GamesWidget::INCIDENT_PILL_LABEL),
                    games.field(GamesWidget::HAS_INCIDENTS),
                    CMD_OPEN_INCIDENTS,
                    amber(),
                    rgba(251, 191, 36, 210),
                    "Inspect Idunn operator incidents",
                )],
                Vec::new(),
                build_games_body(&games),
            )
        }
        WidgetId::Host => {
            let host = StateRef::<HostWidget>::new(KEY_HOST);
            build_glass_card(
                widget_id,
                span,
                host.field(HostWidget::ACCENT_HI_COLOR),
                host.field(HostWidget::ACCENT_LO_COLOR),
                apply_grid_span,
                show_hide_button,
                Vec::new(),
                Vec::new(),
                build_host_body(&host, &key.host_load),
            )
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_glass_card(
    widget_id: WidgetId,
    span: CardSpan,
    accent_hi: impl IntoColorVal + Clone,
    accent_lo: impl IntoColorVal,
    apply_grid_span: bool,
    show_hide_button: bool,
    header_pills: Vec<Node>,
    header_actions: Vec<Node>,
    body_children: Vec<Node>,
) -> Node {
    let mut card = apply_obsidian_glass(
        col()
            .min_size(px(0.0), px(0.0))
            .padding(px(0.0))
            .gap(px(0.0))
            .overflow(Overflow::Clip),
        1080.0,
    );
    card = if apply_grid_span {
        card.grid_span(i32::from(span.cols()), i32::from(span.rows()))
    } else {
        card.size(pct(100.0), pct(100.0))
    };

    let accent_bar = col()
        .size(pct(100.0), px(2.0))
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .bg(linear_gradient(
            0.0,
            0.0,
            1920.0,
            0.0,
            vec![
                (0.0, accent_hi.clone().into_color_val()),
                (0.5, accent_lo.into_color_val()),
                (1.0, accent_hi.into_color_val()),
            ],
        ));

    let body_box = col()
        .overflow(Overflow::Clip)
        .grow(1.0)
        .gap_xy(0.0, 4.0)
        .children(body_children);

    let inner = col()
        .padding((px(8.0), px(10.0)))
        .gap_xy(0.0, 4.0)
        .grow(1.0)
        .overflow(Overflow::Clip)
        .child(build_card_header(
            widget_id,
            span,
            show_hide_button,
            header_pills,
            header_actions,
        ))
        .child(body_box);

    card.child(accent_bar).child(inner).build()
}

// ---------------------------------------------------------------------------
// Live Vector Escher Ansuz Rune (exact 5 edge-shared facets from ansuz.svg)
// ---------------------------------------------------------------------------

fn ansuz_rune_badge() -> Node {
    const ICON_PX: f64 = 22.0;
    const SCALE: f64 = ICON_PX / 256.0;
    let pt = |x: f64, y: f64| -> (f64, f64) { (x * SCALE, y * SCALE) };

    let poly_path = |cache_key: i64, pts: &[(f64, f64)], fill: FillPaint| -> Node {
        let mut pb = path(ICON_PX, ICON_PX)
            .cache_key(cache_key)
            .fill(fill)
            .move_to(pt(pts[0].0, pts[0].1).0, pt(pts[0].0, pts[0].1).1);
        for &(x, y) in &pts[1..] {
            let (sx, sy) = pt(x, y);
            pb = pb.line_to(sx, sy);
        }
        let p_node = pb.close().build();
        col()
            .position(Position::Absolute)
            .inset(Some(px(0.0)), Some(px(0.0)), Some(px(0.0)), Some(px(0.0)))
            .size(px(ICON_PX), px(ICON_PX))
            .child(p_node)
            .build()
    };

    let grad = |x1: f64,
                y1: f64,
                x2: f64,
                y2: f64,
                stops: Vec<(f64, thing_contract::ColorRef)>|
     -> FillPaint {
        let (sx, sy) = pt(x1, y1);
        let (ex, ey) = pt(x2, y2);
        linear_gradient(sx, sy, ex, ey, stops)
    };

    const BADGE_PX: f64 = 28.0;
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

    let bg_layer = col()
        .position(Position::Absolute)
        .inset(Some(px(0.0)), Some(px(0.0)), Some(px(0.0)), Some(px(0.0)))
        .size(px(BADGE_PX), px(BADGE_PX))
        .child(
            path(BADGE_PX, BADGE_PX)
                .rounded_rect(0.0, 0.0, BADGE_PX, BADGE_PX, 8.0)
                .cache_key(CACHE_ANSUZ_BG)
                .fill(bg_fill)
                .shadow(0.0, 2.0, 8.0, rgba(56, 189, 248, 72)),
        );

    let rim_layer = col()
        .position(Position::Absolute)
        .inset(Some(px(0.0)), Some(px(0.0)), Some(px(0.0)), Some(px(0.0)))
        .size(px(BADGE_PX), px(BADGE_PX))
        .child(
            path(BADGE_PX, BADGE_PX)
                .rounded_rect_stroked(0.5, 0.5, BADGE_PX - 1.0, BADGE_PX - 1.0, 7.5, 1.0)
                .cache_key(CACHE_ANSUZ_RIM)
                .fill(rim_fill),
        );

    let facets_layer = col()
        .size(px(ICON_PX), px(ICON_PX))
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .child(poly_path(
            CACHE_ANSUZ_BASE,
            &[
                (103.0, 32.0),
                (188.0, 86.0),
                (181.0, 98.0),
                (116.0, 57.0),
                (116.0, 104.0),
                (102.0, 95.1),
            ],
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
        ))
        .child(poly_path(
            CACHE_ANSUZ_BASE + 1,
            &[(116.0, 57.0), (181.0, 98.0), (175.0, 109.0), (116.0, 72.0)],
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
        ))
        .child(poly_path(
            CACHE_ANSUZ_BASE + 2,
            &[(88.0, 103.5), (102.0, 112.4), (102.0, 224.0), (88.0, 208.0)],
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
        ))
        .child(poly_path(
            CACHE_ANSUZ_BASE + 3,
            &[
                (102.0, 112.4),
                (177.0, 159.8),
                (171.0, 170.0),
                (116.0, 135.0),
                (116.0, 208.0),
                (102.0, 224.0),
            ],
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
        ))
        .child(poly_path(
            CACHE_ANSUZ_BASE + 4,
            &[
                (88.0, 48.0),
                (103.0, 32.0),
                (102.0, 95.1),
                (116.0, 104.0),
                (184.0, 147.0),
                (177.0, 159.8),
                (102.0, 112.4),
                (88.0, 103.5),
            ],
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
        ));

    col()
        .size(px(BADGE_PX), px(BADGE_PX))
        .align_items(ItemAlign::Center)
        .justify_content(ContentAlign::Center)
        .shrink(0.0)
        .child(bg_layer)
        .child(rim_layer)
        .child(facets_layer)
        .build()
}

fn build_header(meta: &StateRef<DashboardMeta>, active_window: TimeWindow) -> Node {
    let window_group = row()
        .gap_xy(4.0, 0.0)
        .align_items(ItemAlign::Center)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .child(window_button("5m", CMD_WINDOW_5M, active_window == TimeWindow::M5))
        .child(window_button("1h", CMD_WINDOW_1H, active_window == TimeWindow::H1))
        .child(window_button(
            "24h",
            CMD_WINDOW_24H,
            active_window == TimeWindow::H24,
        ));

    let hidden_repeat = repeat(
        meta.field(DashboardMeta::HIDDEN_WIDGETS),
        HiddenWidgetRow::KEY,
        row()
            .gap_xy(4.0, 0.0)
            .padding((px(2.0), px(6.0)))
            .align_items(ItemAlign::Center)
            .shrink(0.0)
            .overflow(Overflow::Clip)
            .bg(hex("#2c2c3e"))
            .border(1.0, hex("#4a4a60"))
            .radius(6.0)
            .child(
                text(item(HiddenWidgetRow::TITLE))
                    .style_token("thing.text")
                    .wrap(false)
                    .max_lines(1)
                    .axis("wght", 600.0),
            )
            .child(
                button(
                    CMD_SHOW,
                    text("Show")
                        .style_token("thing.text")
                        .wrap(false)
                        .max_lines(1),
                )
                .cursor(CursorIcon::Pointer)
                .tooltip("Restore hidden card to bento grid")
                .hover(|s| s.bg(hex("#1f3b5c")).border(1.0, hex("#7dd3fc99")))
                .active(|s| s.bg(hex("#0f2540")).border(1.0, hex("#38bdf8cc"))),
            ),
    );

    apply_obsidian_glass(
        row()
            .wrap(FlexWrap::Wrap)
            .gap_xy(8.0, 4.0)
            .padding((px(6.0), px(164.0), px(6.0), px(10.0)))
            .align_items(ItemAlign::Center)
            .shrink(0.0)
            .overflow(Overflow::Clip),
        60.0,
    )
    .child(ansuz_rune_badge())
    .child(single_line_rich("Ansuz", "title", Some(700.0), false))
    .child(single_line_rich(
        "· Yggdrasil",
        "thing.text.placeholder",
        Some(500.0),
        false,
    ))
    .child(badge(meta.field(DashboardMeta::MODE_LABEL), emerald()))
    .child(window_group)
    .child(single_line_rich(
        meta.field(DashboardMeta::OBSERVED_AT_S).timestamp(),
        "body",
        Some(500.0),
        true,
    ))
    .child(single_line_rich(
        meta.field(DashboardMeta::SUMMARY),
        "thing.text.placeholder",
        Some(500.0),
        true,
    ))
    .child(hidden_repeat)
    .build()
}

fn window_button(label: &'static str, cmd: &'static str, active: bool) -> Node {
    let mut wrap = row()
        .padding(px(1.0))
        .align_items(ItemAlign::Center)
        .shrink(0.0)
        .overflow(Overflow::Clip);
    if active {
        wrap = wrap
            .bg(rgba(56, 189, 248, 36))
            .border(1.0, rgba(125, 211, 252, 190))
            .radius(6.0)
            .shadow(0.0, 0.0, 8.0, rgba(56, 189, 248, 95));
    }
    wrap.child(
        button(
            cmd,
            text(label)
                .style_token("thing.text")
                .wrap(false)
                .max_lines(1),
        )
        .active_flag(active)
        .cursor(CursorIcon::Pointer)
        .hover(|s| s.bg(hex("#1f3b5c")).border(1.0, hex("#7dd3fc99")))
        .active(|s| s.bg(hex("#0f2540")).border(1.0, hex("#38bdf8cc"))),
    )
    .build()
}

fn forge_filter_button(label: &'static str, cmd: &'static str, active: bool) -> Node {
    let mut wrap = row()
        .padding(px(1.0))
        .align_items(ItemAlign::Center)
        .shrink(0.0)
        .overflow(Overflow::Clip);
    if active {
        wrap = wrap
            .bg(linear_gradient(
                0.0,
                0.0,
                72.0,
                28.0,
                vec![
                    (0.0, rgba(96, 165, 250, 86)),
                    (1.0, rgba(37, 99, 235, 118)),
                ],
            ))
            .border(1.0, rgba(96, 165, 250, 215))
            .radius(6.0)
            .shadow(0.0, 0.0, 8.0, rgba(59, 130, 246, 115));
    }
    wrap.child(
        button(
            cmd,
            text(label)
                .style_token("thing.text")
                .wrap(false)
                .max_lines(1),
        )
        .active_flag(active)
        .cursor(CursorIcon::Pointer)
        .hover(|s| s.bg(hex("#1f3b5c")).border(1.0, hex("#60a5facc")))
        .active(|s| s.bg(hex("#172b4d")).border(1.0, hex("#3b82f6ff"))),
    )
    .build()
}

fn build_card_header(
    id: WidgetId,
    span: CardSpan,
    show_hide_button: bool,
    header_pills: Vec<Node>,
    header_actions: Vec<Node>,
) -> Node {
    let (title_token, weight) = if span.cols() == 1 || id.title().len() > 16 {
        ("body", 700.0)
    } else {
        ("title", 650.0)
    };

    let mut right = row()
        .gap_xy(4.0, 0.0)
        .align_items(ItemAlign::Center)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .children(header_actions);
    if show_hide_button {
        right = right.child(
            button(
                hide_command_for(id),
                text("Hide")
                    .style_token("thing.text")
                    .wrap(false)
                    .max_lines(1),
            )
            .cursor(CursorIcon::Pointer)
            .tooltip("Hide card (restore from header bar)")
            .hover(|s| s.bg(hex("#1f3b5c")).border(1.0, hex("#7dd3fc99")))
            .active(|s| s.bg(hex("#0f2540")).border(1.0, hex("#38bdf8cc"))),
        );
    }

    let left = row()
        .gap_xy(6.0, 0.0)
        .align_items(ItemAlign::Center)
        .grow(1.0)
        .basis(px(0.0))
        .shrink(1.0)
        .min_size(px(0.0), px(0.0))
        .overflow(Overflow::Clip)
        .child(single_line_rich(id.title(), title_token, Some(weight), false))
        .children(header_pills);

    row()
        .gap_xy(6.0, 0.0)
        .align_items(ItemAlign::Center)
        .justify_content(ContentAlign::SpaceBetween)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .child(left)
        .child(right)
        .build()
}

// ---------------------------------------------------------------------------
// Shared Vector & Typography Primitives
// ---------------------------------------------------------------------------

fn rich_text_node(
    content: impl IntoValString,
    style_token: &'static str,
    wrap: bool,
    max_lines: Option<i32>,
    weight: Option<f64>,
    tnum: bool,
) -> Node {
    let mut tb = text(content).style_token(style_token).wrap(wrap);
    if let Some(n) = max_lines {
        tb = tb.max_lines(n);
    }
    if let Some(w) = weight {
        tb = tb.axis("wght", w);
    }
    if tnum {
        tb = tb.feature("tnum", 1, 0, None);
    }
    tb.build()
}

fn badge(content: impl IntoValString, bg: impl IntoColorVal) -> Node {
    row()
        .padding((px(2.0), px(6.0)))
        .align_items(ItemAlign::Center)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .bg(bg)
        .border(1.0, rgba(255, 255, 255, 48))
        .radius(6.0)
        .child(rich_text_node(
            content,
            "thing.text",
            false,
            Some(1),
            Some(700.0),
            true,
        ))
        .build()
}

fn tight_badge(content: impl IntoValString, bg: impl IntoColorVal) -> Node {
    row()
        .padding((px(1.0), px(5.0)))
        .align_items(ItemAlign::Center)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .bg(bg)
        .radius(4.0)
        .child(rich_text_node(
            content,
            "thing.text",
            false,
            Some(1),
            Some(600.0),
            true,
        ))
        .build()
}

fn tight_badge_tip(
    content: impl IntoValString,
    bg: impl IntoColorVal,
    tip: &'static str,
) -> Node {
    row()
        .padding((px(1.0), px(5.0)))
        .align_items(ItemAlign::Center)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .bg(bg)
        .radius(4.0)
        .tooltip(tip)
        .child(rich_text_node(
            content,
            "thing.text",
            false,
            Some(1),
            Some(600.0),
            true,
        ))
        .build()
}

fn conditional_badge<Doc: StateRecord>(
    state: &StateRef<Doc>,
    field: FieldRef<Doc, Vec<BadgeRow>>,
    bg: impl IntoColorVal + Clone,
) -> Node {
    repeat(
        state.field(field),
        BadgeRow::KEY,
        tight_badge(item(BadgeRow::TEXT), bg.clone()),
    )
    .into()
}

fn single_line(content: impl IntoValString, style_token: &'static str) -> Node {
    single_line_rich(content, style_token, None, false)
}

fn single_line_rich(
    content: impl IntoValString,
    style_token: &'static str,
    weight: Option<f64>,
    tnum: bool,
) -> Node {
    col()
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .child(rich_text_node(content, style_token, false, Some(1), weight, tnum))
        .build()
}

fn flex_line(content: impl IntoValString, style_token: &'static str) -> Node {
    flex_line_rich(content, style_token, None, false)
}

fn flex_line_rich(
    content: impl IntoValString,
    style_token: &'static str,
    weight: Option<f64>,
    tnum: bool,
) -> Node {
    col()
        .grow(1.0)
        .basis(px(0.0))
        .shrink(1.0)
        .overflow(Overflow::Clip)
        .child(rich_text_node(content, style_token, false, Some(1), weight, tnum))
        .build()
}

fn kpi_tile_hero(label: &'static str, value: impl IntoValString) -> Node {
    apply_kpi_well(
        col()
            .grow(1.0)
            .basis(px(0.0))
            .shrink(1.0)
            .padding((px(4.0), px(8.0)))
            .gap_xy(0.0, 1.0)
            .overflow(Overflow::Clip),
    )
    .child(single_line_rich(
        label,
        "thing.text.placeholder",
        Some(600.0),
        false,
    ))
    .child(single_line_rich(value, "title", Some(700.0), true))
    .build()
}

fn kpi_tile(label: &'static str, value: impl IntoValString) -> Node {
    apply_kpi_well(
        col()
            .grow(1.0)
            .basis(px(0.0))
            .shrink(1.0)
            .padding((px(4.0), px(8.0)))
            .gap_xy(0.0, 1.0)
            .overflow(Overflow::Clip),
    )
    .child(single_line_rich(
        label,
        "thing.text.placeholder",
        Some(600.0),
        false,
    ))
    .child(single_line_rich(value, "thing.text", Some(700.0), true))
    .build()
}

fn compact_kpi_tile(label: &'static str, value: impl IntoValString) -> Node {
    apply_kpi_well(
        col()
            .grow(1.0)
            .basis(px(0.0))
            .shrink(1.0)
            .padding((px(2.0), px(6.0)))
            .gap(px(0.0))
            .overflow(Overflow::Clip),
    )
    .child(single_line_rich(
        label,
        "thing.text.placeholder",
        Some(600.0),
        false,
    ))
    .child(single_line_rich(value, "thing.text", Some(700.0), true))
    .build()
}

fn kpi_strip(children: impl IntoIterator<Item = Node>) -> Node {
    row()
        .gap_xy(6.0, 0.0)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .children(children)
        .build()
}

fn weighted_pane(weight: f64, children: impl IntoIterator<Item = Node>) -> Node {
    col()
        .grow(weight)
        .basis(px(0.0))
        .shrink(1.0)
        .min_size(px(0.0), px(0.0))
        .overflow(Overflow::Clip)
        .gap_xy(0.0, 3.0)
        .children(children)
        .build()
}

fn pane(children: impl IntoIterator<Item = Node>) -> Node {
    weighted_pane(1.0, children)
}

fn split_row(children: impl IntoIterator<Item = Node>) -> Node {
    row()
        .gap_xy(10.0, 0.0)
        .grow(1.0)
        .shrink(1.0)
        .overflow(Overflow::Clip)
        .children(children)
        .build()
}

fn hero_strip(children: impl IntoIterator<Item = Node>) -> Node {
    row()
        .gap_xy(6.0, 0.0)
        .align_items(ItemAlign::Center)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .children(children)
        .build()
}

fn plot_box<Doc: StateRecord>(
    state: &StateRef<Doc>,
    field: FieldRef<Doc, Vec<f64>>,
    mark: PlotMark,
    height_px: f64,
) -> Node {
    apply_plot_well(
        col()
            .size(pct(100.0), px(height_px))
            .padding((px(3.0), px(4.0)))
            .overflow(Overflow::Clip)
            .shrink(0.0),
    )
    .child(plot(state.field(field), mark))
    .build()
}

/// Glowing vector area sparkline (`cache_key: None` dynamic ring) with baseline guide,
/// vertical `LinearGradient` area fill, crisp `2.0px` top crest ribbon (`StrokeCap::Square`),
/// and peak dot (`PathOp::Circle`). Supports reactive `ColorVal::Bind` colors.
#[allow(clippy::too_many_arguments)]
fn vector_sparkline(
    series: &[f64],
    width: f64,
    height: f64,
    accent_hi: impl IntoColorVal,
    area_top: impl IntoColorVal,
    area_bot: impl IntoColorVal,
    glow_color: impl IntoColorVal,
    glow_blur: f64,
) -> Node {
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

    let wrap_layer = |pb: PathBuilder| -> Node {
        col()
            .position(Position::Absolute)
            .inset(Some(px(0.0)), Some(px(0.0)), Some(px(0.0)), Some(px(0.0)))
            .size(px(width), px(height))
            .child(pb)
            .build()
    };

    let guides = path(width, height)
        .line(pad_x, base_y, 0.75, pad_x + plot_w, base_y, 0.75, StrokeCap::Butt)
        .line(pad_x, mid_y, 0.75, pad_x + plot_w, mid_y, 0.75, StrokeCap::Butt)
        .fill(rgba(125, 211, 252, 28));

    let area_stops: Vec<(f64, ColorVal)> = vec![
        (0.0, area_top.into_color_val()),
        (1.0, area_bot.into_color_val()),
    ];
    let mut area_pb = path(width, height)
        .move_to(coords[0].0, base_y)
        .fill(linear_gradient(0.0, pad_top, 0.0, base_y, area_stops));
    for &(x, y) in &coords {
        area_pb = area_pb.line_to(x, y);
    }
    area_pb = area_pb.line_to(coords[coords.len() - 1].0, base_y).close();

    let mut crest_pb = path(width, height)
        .fill(accent_hi)
        .shadow(0.0, 0.0, glow_blur, glow_color);
    let mut has_crest = false;
    for seg in coords.windows(2) {
        if (seg[1].0 - seg[0].0).abs() > 1e-4 || (seg[1].1 - seg[0].1).abs() > 1e-4 {
            crest_pb = crest_pb.line(
                seg[0].0,
                seg[0].1,
                2.0,
                seg[1].0,
                seg[1].1,
                2.0,
                StrokeCap::Square,
            );
            has_crest = true;
        }
    }

    let halo = path(width, height)
        .circle(peak_x, peak_y, 5.0)
        .fill(rgba(125, 211, 252, 70));
    let dot = path(width, height)
        .circle(peak_x, peak_y, 2.5)
        .fill(rgba(244, 248, 255, 255));

    let mut inner = col()
        .size(px(width), px(height))
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .child(wrap_layer(guides))
        .child(wrap_layer(area_pb));
    if has_crest {
        inner = inner.child(wrap_layer(crest_pb));
    }
    inner = inner.child(wrap_layer(halo)).child(wrap_layer(dot));

    apply_plot_well(
        col()
            .size(px(width + 8.0), px(height + 6.0))
            .padding((px(3.0), px(4.0)))
            .align_self(ItemAlign::Center)
            .overflow(Overflow::Clip)
            .shrink(0.0),
    )
    .child(inner)
    .build()
}

/// Reactive Human vs Bot share bar using `BoxNode` `DimensionVal::Percent` (`ValFiniteF64::Bind`)
/// and `ValBool::Bind` — zero `SurfaceDocument` rebuilds when percentages change.
fn human_bot_bar(traffic: &StateRef<TrafficWidget>, width: f64) -> Node {
    row()
        .size(px(width), px(6.0))
        .margin((px(1.0), px(0.0)))
        .align_self(ItemAlign::Center)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .bg(traffic.field(TrafficWidget::BAR_TRACK_COLOR))
        .radius(3.0)
        .tooltip("Human (cyan-teal) vs Bot (amber) request share")
        .child(
            col()
                .width(pct(traffic.field(TrafficWidget::HUMAN_PCT)))
                .height(px(6.0))
                .visible(traffic.field(TrafficWidget::HAS_HUMAN_TRAFFIC))
                .radius(3.0)
                .bg(linear_gradient(
                    0.0,
                    0.0,
                    width,
                    0.0,
                    vec![
                        (0.0, rgba(56, 189, 248, 245)),
                        (1.0, rgba(45, 212, 191, 245)),
                    ],
                )),
        )
        .build()
}

/// Reactive radial arc gauge:
/// - Static background track keeps `cache_key: Some(CACHE_GAUGE_TRACK)` (Invariant 4).
/// - Dynamic reactive arc binds `PathArc.end_rad` (`ValFiniteF64::Bind`), `ColorVal::Bind` gradient
///   + glow shadow, and `visible: ValBool::Bind`, with **`cache_key: None`** (Invariant 4).
#[allow(clippy::too_many_arguments)]
fn radial_arc_gauge(
    host: &StateRef<HostWidget>,
    label: &'static str,
    bar_field: FieldRef<HostWidget, String>,
    end_rad_field: FieldRef<HostWidget, f64>,
    has_arc_field: FieldRef<HostWidget, bool>,
    color_hi_field: FieldRef<HostWidget, String>,
    color_lo_field: FieldRef<HostWidget, String>,
    glow_color_field: FieldRef<HostWidget, String>,
) -> Node {
    const SIZE: f64 = 36.0;
    const CENTER: f64 = 18.0;
    const RADIUS: f64 = 13.5;
    const SW: f64 = 4.5;

    let track_layer = col()
        .position(Position::Absolute)
        .inset(Some(px(0.0)), Some(px(0.0)), Some(px(0.0)), Some(px(0.0)))
        .size(px(SIZE), px(SIZE))
        .child(
            path(SIZE, SIZE)
                .circle_stroked(CENTER, CENTER, RADIUS, SW)
                .cache_key(CACHE_GAUGE_TRACK)
                .fill(rgba(30, 41, 72, 165)),
        );

    let arc_layer = col()
        .position(Position::Absolute)
        .inset(Some(px(0.0)), Some(px(0.0)), Some(px(0.0)), Some(px(0.0)))
        .size(px(SIZE), px(SIZE))
        .visible(host.field(has_arc_field))
        .child(
            path(SIZE, SIZE)
                .visible(host.field(has_arc_field))
                .arc(
                    CENTER,
                    CENTER,
                    RADIUS,
                    -FRAC_PI_2,
                    host.field(end_rad_field),
                    SW,
                )
                .fill(linear_gradient(
                    0.0,
                    0.0,
                    SIZE,
                    SIZE,
                    vec![
                        (0.0, host.field(color_hi_field)),
                        (1.0, host.field(color_lo_field)),
                    ],
                ))
                .shadow(0.0, 0.0, 5.0, host.field(glow_color_field)),
        );

    let gauge_stack = col()
        .size(px(SIZE), px(SIZE))
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .child(track_layer)
        .child(arc_layer);

    let readout = col()
        .grow(1.0)
        .basis(px(0.0))
        .shrink(1.0)
        .min_size(px(0.0), px(0.0))
        .gap(px(0.0))
        .overflow(Overflow::Clip)
        .child(single_line_rich(
            label,
            "thing.text.placeholder",
            Some(600.0),
            false,
        ))
        .child(single_line_rich(
            host.field(bar_field),
            "thing.text",
            Some(700.0),
            true,
        ));

    apply_kpi_well(
        row()
            .grow(1.0)
            .basis(px(0.0))
            .shrink(1.0)
            .min_size(px(0.0), px(0.0))
            .padding((px(4.0), px(6.0)))
            .gap_xy(6.0, 0.0)
            .align_items(ItemAlign::Center)
            .overflow(Overflow::Clip),
    )
    .child(gauge_stack)
    .child(readout)
    .build()
}

fn tight_kv_section<Doc: StateRecord>(
    heading: &'static str,
    state: &StateRef<Doc>,
    field: FieldRef<Doc, Vec<KVRow>>,
) -> Node {
    col()
        .gap_xy(0.0, 1.5)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .child(single_line_rich(
            heading,
            "thing.text.placeholder",
            Some(600.0),
            false,
        ))
        .child(repeat(
            state.field(field),
            KVRow::KEY,
            row()
                .gap_xy(8.0, 0.0)
                .align_items(ItemAlign::Center)
                .shrink(0.0)
                .overflow(Overflow::Clip)
                .child(flex_line(item(KVRow::LABEL), "body"))
                .child(single_line_rich(
                    item(KVRow::VALUE),
                    "thing.text",
                    Some(600.0),
                    true,
                )),
        ))
        .build()
}

fn tight_status_section<Doc: StateRecord>(
    heading: &'static str,
    state: &StateRef<Doc>,
    field: FieldRef<Doc, Vec<StatusRow>>,
    badge_bg: impl IntoColorVal + Clone,
) -> Node {
    col()
        .gap_xy(0.0, 2.0)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .child(single_line_rich(
            heading,
            "thing.text.placeholder",
            Some(600.0),
            false,
        ))
        .child(repeat(
            state.field(field),
            StatusRow::KEY,
            row()
                .gap_xy(5.0, 0.0)
                .align_items(ItemAlign::Center)
                .shrink(0.0)
                .overflow(Overflow::Clip)
                .child(flex_line(item(StatusRow::NAME), "body"))
                .child(tight_badge(item(StatusRow::STATUS), badge_bg.clone())),
        ))
        .build()
}

// ---------------------------------------------------------------------------
// 1. Website Traffic (Canonical 2×2 — ~496×438 px)
// ---------------------------------------------------------------------------

fn build_traffic_body(state: &StateRef<TrafficWidget>, rpm_series: &[f64]) -> Vec<Node> {
    vec![
        kpi_strip([
            kpi_tile_hero("RATE", state.field(TrafficWidget::CURRENT_RPM_KPI)),
            kpi_tile_hero("PEAK", state.field(TrafficWidget::PEAK_RPM_KPI)),
            kpi_tile_hero("HUMANS", state.field(TrafficWidget::HUMAN_PCT_KPI)),
            kpi_tile_hero("UNIQUE IPS", state.field(TrafficWidget::UNIQUE_IPS_KPI)),
        ]),
        col()
            .gap_xy(0.0, 3.0)
            .shrink(0.0)
            .overflow(Overflow::Clip)
            .child(human_bot_bar(state, 358.0))
            .child(vector_sparkline(
                rpm_series,
                350.0,
                62.0,
                rgba(125, 211, 252, 255),
                rgba(56, 189, 248, 140),
                rgba(56, 189, 248, 10),
                rgba(56, 189, 248, 145),
                6.0,
            ))
            .child(single_line_rich(
                state.field(TrafficWidget::STATUS_SUMMARY),
                "thing.text.placeholder",
                Some(500.0),
                true,
            ))
            .build(),
        split_row([
            pane([tight_kv_section("Top Pages Hit", state, TrafficWidget::TOP_PATHS)]),
            pane([tight_kv_section("Top Referers", state, TrafficWidget::TOP_REFERERS)]),
        ]),
    ]
}

// ---------------------------------------------------------------------------
// 2. Face & Mind Activity (Canonical 2×2 — ~496×438 px)
// ---------------------------------------------------------------------------

fn build_mind_body(state: &StateRef<MindWidget>) -> Vec<Node> {
    let minds_section = col()
        .gap_xy(0.0, 2.0)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .child(single_line_rich(
            "Resident Minds",
            "thing.text.placeholder",
            Some(600.0),
            false,
        ))
        .child(repeat(
            state.field(MindWidget::MINDS),
            MindActivityRow::KEY,
            row()
                .gap_xy(5.0, 0.0)
                .align_items(ItemAlign::Center)
                .shrink(0.0)
                .overflow(Overflow::Clip)
                .child(single_line_rich(
                    item(MindActivityRow::NAME),
                    "body",
                    Some(600.0),
                    false,
                ))
                .child(tight_badge(item(MindActivityRow::STATE), slate()))
                .child(flex_line(item(MindActivityRow::ACTIVITY), "thing.text"))
                .child(single_line_rich(
                    item(MindActivityRow::TIMING),
                    "thing.text.placeholder",
                    Some(500.0),
                    true,
                )),
        ))
        .build();

    vec![
        kpi_strip([
            kpi_tile("FACES", state.field(MindWidget::BUSY_KPI)),
            kpi_tile("TURNS", state.field(MindWidget::RELEASED_KPI)),
            kpi_tile("TOOLS", state.field(MindWidget::LAUNCHES_KPI)),
            kpi_tile("HUGINN", state.field(MindWidget::HUGINN_KPI)),
        ]),
        col()
            .gap_xy(0.0, 2.0)
            .shrink(0.0)
            .overflow(Overflow::Clip)
            .child(plot_box(state, MindWidget::URGENCY_SERIES, PlotMark::Bar, 40.0))
            .child(hero_strip([
                flex_line_rich(
                    state.field(MindWidget::HEARTBEAT_SUMMARY),
                    "thing.text.placeholder",
                    Some(500.0),
                    true,
                ),
                single_line_rich(
                    state.field(MindWidget::QDRANT_SUMMARY),
                    "thing.text.placeholder",
                    Some(500.0),
                    true,
                ),
            ]))
            .build(),
        split_row([
            weighted_pane(1.75, [minds_section]),
            weighted_pane(
                1.0,
                [
                    tight_kv_section("Recent Turns", state, MindWidget::RECENT_LAUNCHES),
                    tight_status_section("Systemd Units", state, MindWidget::UNITS, slate()),
                ],
            ),
        ]),
    ]
}

// ---------------------------------------------------------------------------
// 3. Traffic Origins (Canonical 1×2 — ~243×438 px)
// ---------------------------------------------------------------------------

fn build_origins_body(state: &StateRef<OriginsWidget>) -> Vec<Node> {
    vec![col()
        .gap_xy(0.0, 3.0)
        .grow(1.0)
        .overflow(Overflow::Clip)
        .child(hero_strip([
            tight_badge_tip(
                state.field(OriginsWidget::GEOIP_STATUS),
                state.field(OriginsWidget::STATUS_COLOR),
                "MaxMind / DB-IP GeoIP database status",
            ),
            single_line_rich(
                state.field(OriginsWidget::UNIQUE_ORIGINS_KPI),
                "thing.text",
                Some(700.0),
                true,
            ),
        ]))
        .child(hero_strip([
            single_line_rich("Cloud", "thing.text.placeholder", Some(600.0), false),
            single_line_rich(
                state.field(OriginsWidget::CLOUD_SHARE_KPI),
                "thing.text",
                Some(700.0),
                true,
            ),
        ]))
        .child(plot_box(
            state,
            OriginsWidget::COUNTRY_SERIES,
            PlotMark::Bar,
            40.0,
        ))
        .child(tight_kv_section("Countries", state, OriginsWidget::COUNTRIES))
        .child(tight_kv_section("Referers", state, OriginsWidget::REFERERS))
        .child(tight_kv_section("Top ASNs", state, OriginsWidget::ASNS))
        .build()]
}

// ---------------------------------------------------------------------------
// 4. Forge Traffic (Canonical 2×1 — ~496×214 px)
// ---------------------------------------------------------------------------

fn build_forge_body(state: &StateRef<ForgeWidget>, rpm_series: &[f64]) -> Vec<Node> {
    vec![
        split_row([
            weighted_pane(
                1.0,
                [
                    hero_strip([
                        tight_badge_tip(
                            state.field(ForgeWidget::STATUS),
                            state.field(ForgeWidget::STATUS_COLOR),
                            "Forgejo HTTP probe status",
                        ),
                        single_line_rich(
                            state.field(ForgeWidget::RPM_KPI),
                            "thing.text",
                            Some(700.0),
                            true,
                        ),
                    ]),
                    vector_sparkline(
                        rpm_series,
                        152.0,
                        40.0,
                        rgba(96, 165, 250, 255),
                        rgba(59, 130, 246, 140),
                        rgba(59, 130, 246, 10),
                        rgba(59, 130, 246, 145),
                        6.0,
                    ),
                    hero_strip([
                        single_line_rich(
                            "Scrapers",
                            "thing.text.placeholder",
                            Some(600.0),
                            false,
                        ),
                        single_line_rich(
                            state.field(ForgeWidget::SCRAPER_PCT_KPI),
                            "thing.text",
                            Some(700.0),
                            true,
                        ),
                        single_line("·", "thing.text.placeholder"),
                        single_line_rich(
                            state.field(ForgeWidget::GIT_OPS_KPI),
                            "thing.text.placeholder",
                            Some(500.0),
                            true,
                        ),
                    ]),
                    hero_strip([flex_line_rich(
                        state.field(ForgeWidget::WEB_API_KPI),
                        "thing.text.placeholder",
                        Some(500.0),
                        true,
                    )]),
                ],
            ),
            weighted_pane(1.15, [tight_kv_section("Top Repos", state, ForgeWidget::TOP_REPOS)]),
        ]),
        row()
            .gap_xy(8.0, 0.0)
            .align_items(ItemAlign::Center)
            .justify_content(ContentAlign::SpaceBetween)
            .shrink(0.0)
            .overflow(Overflow::Clip)
            .child(flex_line_rich(
                state.field(ForgeWidget::ANUBIS_SUMMARY),
                "thing.text.placeholder",
                Some(500.0),
                true,
            ))
            .child(hero_strip([
                single_line_rich("Runner", "thing.text.placeholder", Some(600.0), false),
                tight_badge(state.field(ForgeWidget::RUNNER_KPI), slate()),
            ]))
            .build(),
    ]
}

fn inspector_pill_button(
    label: FieldBind<String>,
    visible: FieldBind<bool>,
    cmd: &'static str,
    bg: thing_contract::ColorRef,
    border_color: thing_contract::ColorRef,
    tip: &'static str,
) -> Node {
    row()
        .visible(visible)
        .padding(px(1.0))
        .align_items(ItemAlign::Center)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .bg(bg)
        .border(1.0, border_color)
        .radius(6.0)
        .child(
            button(
                cmd,
                text(label)
                    .style_token("thing.text")
                    .wrap(false)
                    .max_lines(1),
            )
            .cursor(CursorIcon::Pointer)
            .tooltip(tip)
            .hover(|s| s.bg(hex("#2c385a")).border(1.0, hex("#f8fafc99")))
            .active(|s| s.bg(hex("#182036")).border(1.0, hex("#f8fafccc"))),
        )
        .build()
}

fn inspector_tab_button(
    label: FieldBind<String>,
    cmd: &'static str,
    active: bool,
) -> Node {
    let mut wrap = row()
        .padding(px(1.0))
        .align_items(ItemAlign::Center)
        .shrink(0.0)
        .overflow(Overflow::Clip);
    if active {
        wrap = wrap
            .bg(linear_gradient(
                0.0,
                0.0,
                110.0,
                28.0,
                vec![
                    (0.0, rgba(56, 189, 248, 86)),
                    (1.0, rgba(37, 99, 235, 118)),
                ],
            ))
            .border(1.0, rgba(125, 211, 252, 215))
            .radius(6.0)
            .shadow(0.0, 0.0, 8.0, rgba(56, 189, 248, 105));
    }
    wrap.child(
        button(
            cmd,
            text(label)
                .style_token("thing.text")
                .wrap(false)
                .max_lines(1),
        )
        .active_flag(active)
        .cursor(CursorIcon::Pointer)
        .hover(|s| s.bg(hex("#1f3b5c")).border(1.0, hex("#7dd3fc99")))
        .active(|s| s.bg(hex("#0f2540")).border(1.0, hex("#38bdf8cc"))),
    )
    .build()
}

fn build_inspector_overlay(
    inspector: &StateRef<InspectorState>,
    active_tab: InspectorTab,
) -> Node {
    let outer = col()
        .size(px(820.0), thing_contract::authoring::content())
        .min_size(px(540.0), px(280.0))
        .max_size(pct(90.0), pct(82.0))
        .margin(thing_contract::authoring::auto())
        .padding(px(0.0))
        .gap(px(0.0))
        .overflow(Overflow::Clip);

    Ui::overlay(Anchor::Viewport, CMD_INSPECTOR_CLOSE)
        .modal(true)
        .child(build_inspector_panel_card(inspector, active_tab, outer, true))
        .into()
}

fn build_inspector_panel_card(
    inspector: &StateRef<InspectorState>,
    active_tab: InspectorTab,
    outer_box: BoxBuilder,
    show_close_button: bool,
) -> Node {
    let mut tabs = row()
        .gap_xy(6.0, 0.0)
        .align_items(ItemAlign::Center)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .child(inspector_tab_button(
            inspector.field(InspectorState::ALERTS_TAB_LABEL),
            CMD_TAB_ALERTS,
            active_tab == InspectorTab::Alerts,
        ))
        .child(inspector_tab_button(
            inspector.field(InspectorState::INCIDENTS_TAB_LABEL),
            CMD_TAB_INCIDENTS,
            active_tab == InspectorTab::Incidents,
        ))
        .child(inspector_tab_button(
            inspector.field(InspectorState::FAILED_TAB_LABEL),
            CMD_TAB_FAILED,
            active_tab == InspectorTab::Failed,
        ));
    if show_close_button {
        tabs = tabs.child(
            button(
                CMD_INSPECTOR_CLOSE,
                text("Close")
                    .style_token("thing.text")
                    .wrap(false)
                    .max_lines(1),
            )
            .cursor(CursorIcon::Pointer)
            .hover(|s| s.bg(hex("#1f3b5c")).border(1.0, hex("#7dd3fc99")))
            .active(|s| s.bg(hex("#0f2540")).border(1.0, hex("#38bdf8cc"))),
        );
    }

    let title_row = row()
        .gap_xy(10.0, 0.0)
        .align_items(ItemAlign::Center)
        .justify_content(ContentAlign::SpaceBetween)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .child(
            row()
                .gap_xy(8.0, 0.0)
                .align_items(ItemAlign::Center)
                .grow(1.0)
                .basis(px(0.0))
                .shrink(1.0)
                .overflow(Overflow::Clip)
                .child(single_line_rich("System Inspector", "title", Some(700.0), false))
                .child(single_line_rich("\u{00B7}", "thing.text.placeholder", Some(500.0), false))
                .child(flex_line_rich(
                    inspector.field(InspectorState::TITLE),
                    "body",
                    Some(600.0),
                    false,
                )),
        )
        .child(tabs);

    let row_card = apply_kpi_well(
        col()
            .padding((px(8.0), px(10.0)))
            .gap_xy(0.0, 4.0)
            .shrink(0.0)
            .overflow(Overflow::Clip),
    )
    .child(
        row()
            .gap_xy(8.0, 0.0)
            .align_items(ItemAlign::Center)
            .justify_content(ContentAlign::SpaceBetween)
            .shrink(0.0)
            .overflow(Overflow::Clip)
            .child(
                row()
                    .gap_xy(8.0, 0.0)
                    .align_items(ItemAlign::Center)
                    .grow(1.0)
                    .basis(px(0.0))
                    .shrink(1.0)
                    .overflow(Overflow::Clip)
                    .child(tight_badge(
                        item(InspectorItemRow::BADGE),
                        inspector.field(InspectorState::ROW_BADGE_COLOR),
                    ))
                    .child(
                        col()
                            .grow(1.0)
                            .basis(px(0.0))
                            .shrink(1.0)
                            .overflow(Overflow::Clip)
                            .child(rich_text_node(
                                item(InspectorItemRow::SUBJECT),
                                "thing.text",
                                true,
                                None,
                                Some(650.0),
                                false,
                            )),
                    ),
            )
            .child(single_line_rich(
                item(InspectorItemRow::AGE),
                "thing.text.placeholder",
                Some(600.0),
                true,
            )),
    )
    .child(rich_text_node(
        item(InspectorItemRow::DETAIL),
        "thing.text.placeholder",
        true,
        None,
        Some(500.0),
        true,
    ));

    let rows_scroll = col()
        .visible(inspector.field(InspectorState::HAS_ROWS))
        .grow(1.0)
        .basis(px(0.0))
        .shrink(1.0)
        .min_size(px(0.0), px(0.0))
        .overflow(Overflow::Scroll)
        .child(
            col()
                .gap_xy(0.0, 6.0)
                .padding((px(2.0), px(0.0)))
                .child(repeat(
                    inspector.field(InspectorState::ROWS),
                    InspectorItemRow::KEY,
                    row_card,
                )),
        );

    let empty_box = apply_kpi_well(
        col()
            .visible(inspector.field(InspectorState::IS_EMPTY))
            .padding((px(28.0), px(16.0)))
            .align_items(ItemAlign::Center)
            .justify_content(ContentAlign::Center)
            .shrink(0.0)
            .overflow(Overflow::Clip),
    )
    .child(single_line_rich(
        inspector.field(InspectorState::EMPTY_MESSAGE),
        "body",
        Some(600.0),
        false,
    ));

    let top_accent = col()
        .size(pct(100.0), px(2.0))
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .bg(linear_gradient(
            0.0,
            0.0,
            1920.0,
            0.0,
            vec![
                (0.0, rgba(56, 189, 248, 255)),
                (0.5, rgba(59, 130, 246, 255)),
                (1.0, rgba(56, 189, 248, 255)),
            ],
        ));

    let inner = col()
        .padding((px(12.0), px(16.0)))
        .gap_xy(0.0, 8.0)
        .grow(1.0)
        .shrink(1.0)
        .overflow(Overflow::Clip)
        .child(title_row)
        .child(single_line_rich(
            inspector.field(InspectorState::SUBTITLE),
            "thing.text.placeholder",
            Some(500.0),
            false,
        ))
        .child(rows_scroll)
        .child(empty_box);

    outer_box
        .bg(linear_gradient(
            0.0,
            0.0,
            0.0,
            720.0,
            vec![
                (0.0, rgba(14, 20, 38, 240)),
                (1.0, rgba(8, 11, 22, 248)),
            ],
        ))
        .border(
            1.0,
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
        )
        .radius(14.0)
        .shadow(0.0, 12.0, 28.0, rgba(0, 0, 0, 200))
        .child(top_accent)
        .child(inner)
        .build()
}

// ---------------------------------------------------------------------------
// 5. Game Lobbies (Canonical 2×1 — ~496×214 px)
// ---------------------------------------------------------------------------

fn build_games_body(state: &StateRef<GamesWidget>) -> Vec<Node> {
    let lobbies_list = col()
        .gap_xy(0.0, 2.0)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .child(single_line_rich(
            "Active Lobbies",
            "thing.text.placeholder",
            Some(600.0),
            false,
        ))
        .child(repeat(
            state.field(GamesWidget::LOBBIES),
            GameServerRow::KEY,
            col()
                .gap(px(0.0))
                .shrink(0.0)
                .overflow(Overflow::Clip)
                .child(
                    row()
                        .gap_xy(6.0, 0.0)
                        .align_items(ItemAlign::Center)
                        .shrink(0.0)
                        .overflow(Overflow::Clip)
                        .child(flex_line_rich(
                            item(GameServerRow::NAME),
                            "body",
                            Some(600.0),
                            false,
                        ))
                        .child(single_line_rich(
                            item(GameServerRow::PING),
                            "thing.text.placeholder",
                            Some(500.0),
                            true,
                        )),
                )
                .child(
                    row()
                        .gap_xy(6.0, 0.0)
                        .align_items(ItemAlign::Center)
                        .shrink(0.0)
                        .overflow(Overflow::Clip)
                        .child(single_line_rich(
                            item(GameServerRow::CAPACITY_BAR),
                            "thing.text",
                            Some(600.0),
                            true,
                        ))
                        .child(flex_line(
                            item(GameServerRow::DETAIL),
                            "thing.text.placeholder",
                        )),
                ),
        ))
        .build();

    let services_grid = grid()
        .grid_columns(vec![fr(1.0), fr(1.0)])
        .width(pct(100.0))
        .min_size(px(0.0), px(0.0))
        .gap(px(3.0))
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .child(repeat(
            state.field(GamesWidget::SERVICES),
            StatusRow::KEY,
            apply_service_chip(
                row()
                    .gap_xy(3.0, 0.0)
                    .padding((px(1.0), px(4.0)))
                    .min_size(px(0.0), px(0.0))
                    .align_items(ItemAlign::Center)
                    .justify_content(ContentAlign::SpaceBetween)
                    .overflow(Overflow::Clip),
            )
            .child(flex_line(item(StatusRow::NAME), "thing.text"))
            .child(single_line_rich(
                item(StatusRow::STATUS),
                "thing.text.placeholder",
                Some(600.0),
                false,
            )),
        ))
        .build();

    vec![split_row([
        weighted_pane(
            0.98,
            [
                kpi_strip([
                    compact_kpi_tile("PLAYERS", state.field(GamesWidget::PLAYERS_KPI)),
                    compact_kpi_tile("PING", state.field(GamesWidget::AVG_PING_KPI)),
                ]),
                plot_box(state, GamesWidget::PLAYER_SERIES, PlotMark::Area, 38.0),
                row()
                    .wrap(FlexWrap::Wrap)
                    .gap_xy(4.0, 0.0)
                    .align_items(ItemAlign::Center)
                    .shrink(0.0)
                    .overflow(Overflow::Clip)
                    .child(single_line_rich(
                        state.field(GamesWidget::SERVICES_KPI),
                        "thing.text",
                        Some(600.0),
                        true,
                    ))
                    .child(single_line("\u{00B7}", "thing.text.placeholder"))
                    .child(rich_text_node(
                        state.field(GamesWidget::INCIDENTS_SUMMARY),
                        "thing.text.placeholder",
                        true,
                        None,
                        Some(500.0),
                        true,
                    ))
                    .build(),
            ],
        ),
        weighted_pane(1.02, [lobbies_list, services_grid]),
    ])]
}

// ---------------------------------------------------------------------------
// 6. Host & Services (Canonical 1×1 — ~243×214 px)
// ---------------------------------------------------------------------------

fn build_host_body(state: &StateRef<HostWidget>, load_series: &[f64]) -> Vec<Node> {
    let header_strip = row()
        .gap_xy(4.0, 0.0)
        .align_items(ItemAlign::Center)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .child(
            row()
                .padding((px(1.0), px(4.0)))
                .align_items(ItemAlign::Center)
                .shrink(0.0)
                .overflow(Overflow::Clip)
                .bg(state.field(HostWidget::STATUS_COLOR))
                .radius(4.0)
                .tooltip("Host systemd & OS health status")
                .child(rich_text_node(
                    state.field(HostWidget::STATUS),
                    "thing.text",
                    false,
                    Some(1),
                    Some(600.0),
                    true,
                )),
        )
        .child(
            col()
                .grow(1.0)
                .basis(px(0.0))
                .min_size(px(72.0), px(0.0))
                .shrink(1.0)
                .overflow(Overflow::Clip)
                .child(rich_text_node(
                    state.field(HostWidget::HOSTNAME),
                    "thing.text",
                    false,
                    Some(1),
                    Some(600.0),
                    false,
                )),
        )
        .child(single_line_rich(
            state.field(HostWidget::UPTIME_KPI),
            "thing.text.placeholder",
            Some(500.0),
            true,
        ))
        .build();

    vec![col()
        .gap_xy(0.0, 3.0)
        .grow(1.0)
        .overflow(Overflow::Clip)
        .child(header_strip)
        .child(kpi_strip([
            radial_arc_gauge(
                state,
                "RAM",
                HostWidget::RAM_BAR,
                HostWidget::RAM_ARC_END_RAD,
                HostWidget::HAS_RAM_ARC,
                HostWidget::RAM_COLOR_HI,
                HostWidget::RAM_COLOR_LO,
                HostWidget::RAM_GLOW_COLOR,
            ),
            radial_arc_gauge(
                state,
                "Disk",
                HostWidget::DISK_BAR,
                HostWidget::DISK_ARC_END_RAD,
                HostWidget::HAS_DISK_ARC,
                HostWidget::DISK_COLOR_HI,
                HostWidget::DISK_COLOR_LO,
                HostWidget::DISK_GLOW_COLOR,
            ),
        ]))
        .child(hero_strip([
            single_line_rich("Load", "thing.text.placeholder", Some(600.0), false),
            flex_line_rich(
                state.field(HostWidget::LOAD_KPI),
                "thing.text",
                Some(600.0),
                true,
            ),
        ]))
        .child(vector_sparkline(
            load_series,
            156.0,
            28.0,
            state.field(HostWidget::SPARK_CREST_COLOR),
            state.field(HostWidget::SPARK_AREA_TOP_COLOR),
            state.field(HostWidget::SPARK_AREA_BOT_COLOR),
            state.field(HostWidget::SPARK_GLOW_COLOR),
            5.0,
        ))
        .child(hero_strip([
            inspector_pill_button(
                state.field(HostWidget::FAILED_PILL_LABEL),
                state.field(HostWidget::HAS_FAILED_UNITS),
                CMD_OPEN_FAILED,
                crimson(),
                rgba(251, 113, 133, 210),
                "Inspect failed systemd units",
            ),
            flex_line_rich(
                state.field(HostWidget::FAILED_KPI),
                "thing.text.placeholder",
                Some(500.0),
                true,
            ),
        ]))
        .build()]
}
