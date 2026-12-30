//! Declarative Starfire Thing 2.1 frosted-glass bento widget cards (`surface.v2`).
//!
//! Matches Ansuz's obsidian-indigo frosted-glass card aesthetic (translucent gradient alpha
//! `184..204` for `BackdropCompositor` acrylic blur, specular border, 2px top accent bar,
//! OpenType `wght`/`tnum` typography, `ButtonNode.active` toggles, and `PathOp::Arc` gauges).

use std::f64::consts::{FRAC_PI_2, TAU};

use thing_contract::authoring::{
    ButtonOptions, FieldRef, IntoTextSource, ProviderSurface, Reply, StateHandle, TextToken,
    TreeScope, Ui, border_fill, border_solid, drop_shadow, edges, edges_xy, font_axis,
    font_feature, linear_gradient, pct, px, rgba, size2, solid_fill,
};
use thing_contract::{
    BoxStyle, ColorRef, ContentAlign, CornerRadii, Count, FontAxis, FontFeature, ItemAlign,
    Overflow, Paint, PathArc, PathCircle, PathOp, Position, ProviderId, Segment, Version,
};

use crate::PROVIDER_ID;
use crate::model::{
    AgentFilterMode, AgentRow, AgentsWidget, HostWidget, JobRow, JobsWidget, KEY_AGENTS, KEY_HOST,
    KEY_JOBS, StarfireSnapshot, WidgetId,
};

// Distinct static vector cache keys for Starfire radial gauges.
const CACHE_GAUGE_TRACK: i64 = 0x5354_4152_4600_0100_u64 as i64;
const CACHE_GAUGE_ARC_BASE: i64 = 0x5354_4152_4600_0200_u64 as i64;

/// Vector-driven surface subset whose change triggers a `Host` `SurfaceDocument` version bump.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostVectorState {
    pub ram_pct: u8,
    pub second_pct: u8,
    pub second_label: &'static str,
}

impl HostVectorState {
    pub fn from_snapshot(snap: &StarfireSnapshot) -> Self {
        Self {
            ram_pct: snap.host_ram_pct,
            second_pct: snap.host_second_pct,
            second_label: snap.host_second_label,
        }
    }
}

/// Shared mutable authoring context passed into `ProviderSurface::handle_invocation`.
#[derive(Clone, Debug, Default)]
pub struct StarfireCtx {
    pub agent_filter: AgentFilterMode,
    pub hide_done: bool,
    pub agents_changed: bool,
    pub jobs_changed: bool,
}

impl StarfireCtx {
    pub fn clear_flags(&mut self) {
        self.agents_changed = false;
        self.jobs_changed = false;
    }
}

pub fn build_card_surface(
    widget_id: WidgetId,
    version: Version,
    host_vec: &HostVectorState,
) -> ProviderSurface<StarfireCtx> {
    let provider_id = ProviderId::new(PROVIDER_ID);
    let label = Segment::new(widget_id.key()).expect("valid widget surface segment");

    ProviderSurface::build(provider_id, label, version, widget_id.manifest_title(), |ui| {
        match widget_id {
            WidgetId::Agents => build_agents_card(ui),
            WidgetId::Jobs => build_jobs_card(ui),
            WidgetId::Host => build_host_card(ui, host_vec),
        }
    })
}

// ---------------------------------------------------------------------------
// Obsidian / Ice-Cyan / Indigo Glass Palette
// ---------------------------------------------------------------------------

fn card_glass_paint() -> Paint {
    Paint {
        background: Some(linear_gradient(
            0.0,
            0.0,
            0.0,
            600.0,
            vec![
                (0.0, rgba(14, 20, 38, 186)),
                (1.0, rgba(8, 11, 22, 204)),
            ],
        )),
        border: Some(border_fill(
            linear_gradient(
                0.0,
                0.0,
                640.0,
                480.0,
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

fn kpi_well_paint() -> Paint {
    Paint {
        background: Some(solid_fill(rgba(6, 9, 19, 185))),
        border: Some(border_solid(rgba(82, 108, 168, 80), 1.0)),
        radii: CornerRadii::uniform(8.0),
        shadow: None,
    }
}

fn row_well_paint() -> Paint {
    Paint {
        background: Some(solid_fill(rgba(12, 17, 34, 150))),
        border: Some(border_solid(rgba(74, 98, 158, 52), 1.0)),
        radii: CornerRadii::uniform(6.0),
        shadow: None,
    }
}

fn accent_bar_paint(c0: ColorRef, c1: ColorRef) -> Paint {
    Paint {
        background: Some(linear_gradient(
            0.0,
            0.0,
            640.0,
            0.0,
            vec![(0.0, c0.clone()), (0.5, c1), (1.0, c0)],
        )),
        border: None,
        radii: CornerRadii::ZERO,
        shadow: None,
    }
}

fn widget_accent_colors(widget_id: WidgetId) -> (ColorRef, ColorRef) {
    match widget_id {
        WidgetId::Agents => (rgba(129, 140, 248, 255), rgba(79, 70, 229, 255)),
        WidgetId::Jobs => (rgba(56, 189, 248, 255), rgba(2, 132, 199, 255)),
        WidgetId::Host => (rgba(52, 211, 153, 255), rgba(16, 185, 129, 255)),
    }
}

fn indigo() -> ColorRef {
    rgba(79, 70, 229, 215)
}

fn emerald() -> ColorRef {
    rgba(16, 185, 129, 225)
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

fn build_glass_card(
    ui: &mut Ui<'_, StarfireCtx>,
    widget_id: WidgetId,
    header_badge: impl FnOnce(&mut Ui<'_, StarfireCtx>),
    header_actions: impl FnOnce(&mut Ui<'_, StarfireCtx>),
    body: impl FnOnce(&mut Ui<'_, StarfireCtx>),
) {
    let accent = widget_accent_colors(widget_id);
    let title = widget_id.card_title();
    let (title_token, weight) = if widget_id == WidgetId::Host || title.len() > 16 {
        (TextToken::Body, 700.0)
    } else {
        (TextToken::Title, 650.0)
    };

    ui.column_styled(
        BoxStyle {
            size: size2(pct(100.0), pct(100.0)),
            padding: edges(px(0.0)),
            gap: size2(px(0.0), px(0.0)),
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        card_glass_paint(),
        |ui| {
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
                    gap: size2(px(0.0), px(5.0)),
                    grow: 1.0,
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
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
                                    single_line_rich(
                                        ui,
                                        title,
                                        title_token,
                                        wght_axis(weight),
                                        Vec::new(),
                                    );
                                    header_badge(ui);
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
                                header_actions,
                            );
                        },
                    );

                    ui.column_styled(
                        BoxStyle {
                            overflow: Overflow::Clip,
                            grow: 1.0,
                            gap: size2(px(0.0), px(5.0)),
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
// 1. Antigravity Agents (2×2)
// ---------------------------------------------------------------------------

fn build_agents_card(ui: &mut Ui<'_, StarfireCtx>) {
    let state = StateHandle::<AgentsWidget>::new(KEY_AGENTS);

    build_glass_card(
        ui,
        WidgetId::Agents,
        |ui| {
            tight_badge(ui, state.field(AgentsWidget::STATUS), indigo());
        },
        |ui| {
            ui.button_with(
                ButtonOptions::new("Active")
                    .active(state.field(AgentsWidget::FILTER_ACTIVE)),
                (),
                |ctx, ()| {
                    if ctx.agent_filter != AgentFilterMode::Active {
                        ctx.agent_filter = AgentFilterMode::Active;
                        ctx.agents_changed = true;
                    }
                    Reply::ok()
                },
            );
            ui.button_with(
                ButtonOptions::new("All")
                    .active(state.field(AgentsWidget::FILTER_ALL)),
                (),
                |ctx, ()| {
                    if ctx.agent_filter != AgentFilterMode::All {
                        ctx.agent_filter = AgentFilterMode::All;
                        ctx.agents_changed = true;
                    }
                    Reply::ok()
                },
            );
        },
        |ui| {
            ui.row_styled(
                BoxStyle {
                    gap: size2(px(6.0), px(0.0)),
                    align_items: ItemAlign::Stretch,
                    shrink: 0.0,
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    kpi_tile_hero(ui, "RUNNING", state.field(AgentsWidget::RUNNING_KPI));
                    kpi_tile_hero(ui, "ACTIVE", state.field(AgentsWidget::ACTIVE_KPI));
                    kpi_tile_hero(ui, "SUBAGENTS", state.field(AgentsWidget::SUBAGENTS_KPI));
                    kpi_tile_hero(ui, "TASKS", state.field(AgentsWidget::TASKS_KPI));
                },
            );

            ui.column_styled(
                BoxStyle {
                    gap: size2(px(0.0), px(4.0)),
                    grow: 1.0,
                    basis: px(0.0),
                    shrink: 1.0,
                    overflow: Overflow::Scroll,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    ui.repeat(
                        state.collection(AgentsWidget::ROWS),
                        AgentRow::KEY,
                        |ui, item| {
                            ui.row_styled(
                                BoxStyle {
                                    gap: size2(px(6.0), px(0.0)),
                                    padding: edges_xy(px(6.0), px(3.0)),
                                    align_items: ItemAlign::Center,
                                    shrink: 0.0,
                                    overflow: Overflow::Clip,
                                    ..BoxStyle::default()
                                },
                                row_well_paint(),
                                |ui| {
                                    tight_badge(ui, item.field(AgentRow::BADGE), slate());
                                    flex_line_rich(
                                        ui,
                                        item.field(AgentRow::TITLE),
                                        TextToken::Text,
                                        wght_axis(550.0),
                                        Vec::new(),
                                    );
                                    single_line_rich(
                                        ui,
                                        item.field(AgentRow::META),
                                        TextToken::Placeholder,
                                        wght_axis(500.0),
                                        tnum_features(),
                                    );
                                    single_line_rich(
                                        ui,
                                        item.field(AgentRow::AGE),
                                        TextToken::Placeholder,
                                        wght_axis(600.0),
                                        tnum_features(),
                                    );
                                },
                            );
                        },
                    );
                },
            );

            single_line_rich(
                ui,
                state.field(AgentsWidget::SUMMARY),
                TextToken::Placeholder,
                wght_axis(500.0),
                tnum_features(),
            );
        },
    );
}

// ---------------------------------------------------------------------------
// 2. Background Jobs (2×1)
// ---------------------------------------------------------------------------

fn build_jobs_card(ui: &mut Ui<'_, StarfireCtx>) {
    let state = StateHandle::<JobsWidget>::new(KEY_JOBS);

    build_glass_card(
        ui,
        WidgetId::Jobs,
        |ui| {
            tight_badge(ui, state.field(JobsWidget::COUNT_BADGE), slate());
        },
        |ui| {
            ui.button_with(
                ButtonOptions::new("Hide Done")
                    .active(state.field(JobsWidget::HIDE_DONE)),
                (),
                |ctx, ()| {
                    ctx.hide_done = !ctx.hide_done;
                    ctx.jobs_changed = true;
                    Reply::ok()
                },
            );
        },
        |ui| {
            ui.column_styled(
                BoxStyle {
                    gap: size2(px(0.0), px(3.0)),
                    grow: 1.0,
                    basis: px(0.0),
                    shrink: 1.0,
                    overflow: Overflow::Scroll,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    ui.repeat(
                        state.collection(JobsWidget::ROWS),
                        JobRow::KEY,
                        |ui, item| {
                            ui.row_styled(
                                BoxStyle {
                                    gap: size2(px(6.0), px(0.0)),
                                    padding: edges_xy(px(6.0), px(2.0)),
                                    align_items: ItemAlign::Center,
                                    shrink: 0.0,
                                    overflow: Overflow::Clip,
                                    ..BoxStyle::default()
                                },
                                row_well_paint(),
                                |ui| {
                                    tight_badge(ui, item.field(JobRow::BADGE), slate());
                                    flex_line_rich(
                                        ui,
                                        item.field(JobRow::LABEL),
                                        TextToken::Text,
                                        wght_axis(550.0),
                                        Vec::new(),
                                    );
                                    single_line_rich(
                                        ui,
                                        item.field(JobRow::DETAIL),
                                        TextToken::Placeholder,
                                        wght_axis(500.0),
                                        tnum_features(),
                                    );
                                    single_line_rich(
                                        ui,
                                        item.field(JobRow::AGE),
                                        TextToken::Placeholder,
                                        wght_axis(600.0),
                                        tnum_features(),
                                    );
                                },
                            );
                        },
                    );
                },
            );

            single_line_rich(
                ui,
                state.field(JobsWidget::SUMMARY),
                TextToken::Placeholder,
                wght_axis(500.0),
                tnum_features(),
            );
        },
    );
}

// ---------------------------------------------------------------------------
// 3. Starfire Host (1×1)
// ---------------------------------------------------------------------------

fn build_host_card(ui: &mut Ui<'_, StarfireCtx>, host_vec: &HostVectorState) {
    let state = StateHandle::<HostWidget>::new(KEY_HOST);

    let second_colors = if host_vec.second_pct >= 90 {
        (
            (rgba(251, 113, 133, 255), rgba(225, 29, 72, 255)),
            rgba(251, 113, 133, 140),
        )
    } else if host_vec.second_pct >= 75 {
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

    build_glass_card(
        ui,
        WidgetId::Host,
        |ui| {
            tight_badge(ui, state.field(HostWidget::STATUS), emerald());
        },
        |_| {},
        |ui| {
            ui.row_styled(
                BoxStyle {
                    gap: size2(px(6.0), px(0.0)),
                    align_items: ItemAlign::Stretch,
                    shrink: 0.0,
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    radial_arc_gauge(
                        ui,
                        "RAM",
                        HostWidget::RAM_PCT_TEXT,
                        HostWidget::RAM_DETAIL,
                        host_vec.ram_pct,
                        (rgba(56, 189, 248, 255), rgba(59, 130, 246, 255)),
                        rgba(56, 189, 248, 140),
                    );
                    radial_arc_gauge(
                        ui,
                        host_vec.second_label,
                        HostWidget::SECOND_PCT_TEXT,
                        HostWidget::SECOND_DETAIL,
                        host_vec.second_pct,
                        second_colors.0,
                        second_colors.1,
                    );
                },
            );

            ui.column_styled(
                BoxStyle {
                    gap: size2(px(0.0), px(3.0)),
                    grow: 1.0,
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    compact_info_row(ui, "Sys", state.field(HostWidget::CPU_DISK_LINE));
                    compact_info_row(ui, "GPU", state.field(HostWidget::GPU_LINE));
                    compact_info_row(ui, "Top", state.field(HostWidget::TOP_PROC_LINE));
                },
            );
        },
    );
}

fn compact_info_row(
    ui: &mut Ui<'_, StarfireCtx>,
    label: &'static str,
    value: impl IntoTextSource,
) {
    ui.row_styled(
        BoxStyle {
            gap: size2(px(5.0), px(0.0)),
            padding: edges_xy(px(6.0), px(2.0)),
            align_items: ItemAlign::Center,
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        row_well_paint(),
        |ui| {
            single_line_rich(
                ui,
                label,
                TextToken::Placeholder,
                wght_axis(600.0),
                Vec::new(),
            );
            flex_line_rich(
                ui,
                value,
                TextToken::Text,
                wght_axis(550.0),
                tnum_features(),
            );
        },
    );
}

// ---------------------------------------------------------------------------
// Shared Primitives
// ---------------------------------------------------------------------------

fn radial_arc_gauge(
    ui: &mut Ui<'_, StarfireCtx>,
    label: &'static str,
    pct_field: FieldRef<HostWidget, String>,
    detail_field: FieldRef<HostWidget, String>,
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
            padding: edges_xy(px(5.0), px(4.0)),
            gap: size2(px(4.0), px(0.0)),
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
                    let (axes, features) = wght_tnum(700.0);
                    single_line_rich(ui, label, TextToken::Placeholder, wght_axis(600.0), Vec::new());
                    single_line_rich(
                        ui,
                        StateHandle::<HostWidget>::new(KEY_HOST).field(pct_field),
                        TextToken::Text,
                        axes,
                        features,
                    );
                    single_line_rich(
                        ui,
                        StateHandle::<HostWidget>::new(KEY_HOST).field(detail_field),
                        TextToken::Placeholder,
                        wght_axis(500.0),
                        tnum_features(),
                    );
                },
            );
        },
    );
}

fn kpi_tile_hero(ui: &mut Ui<'_, StarfireCtx>, label: &'static str, value: impl IntoTextSource) {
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

fn tight_badge<S: TreeScope>(
    ui: &mut Ui<'_, StarfireCtx, S>,
    text: impl IntoTextSource,
    bg: ColorRef,
) {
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

fn single_line_rich<S: TreeScope>(
    ui: &mut Ui<'_, StarfireCtx, S>,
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

fn flex_line_rich<S: TreeScope>(
    ui: &mut Ui<'_, StarfireCtx, S>,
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
