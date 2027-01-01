//! Declarative Starfire Thing 3 frosted-glass bento widget cards (`gamecult.thing3.surface.v1`).
//!
//! Matches Ansuz's obsidian-indigo frosted-glass card aesthetic (translucent gradient alpha
//! `184..204` for `BackdropCompositor` acrylic blur, specular border, 2px top accent bar,
//! OpenType `wght`/`tnum` typography, `ButtonNode.active` toggles, native `:hover`/`:active`
//! + `CursorIcon::Pointer` + `tooltip` ergonomics, and reactive `PathOp::Arc` gauges).
//!
//! Every card `SurfaceDocument` is built ONCE and NEVER rebuilt on telemetry ticks:
//! - Radial gauge sweep angles bind `PathArc.end_rad: ValFiniteF64::Bind` with `cache_key: None`.
//! - Gauge 3-tier threshold colors & badge colors bind `ColorVal::Bind` (`#RRGGBB` / `#RRGGBBAA`).
//! - Conditional arcs, optional row metadata, and empty-state footers bind `NodeCommon.visible: ValBool::Bind`.

use std::f64::consts::FRAC_PI_2;

use thing_contract::authoring::{
    BoxBuilder, FieldBind, FieldRef, IntoColorVal, IntoFillPaint, IntoValString, ProviderSurface,
    StateRef, Ui, button, col, hex, item, linear_grad, path, pct, px, repeat, rgba, row, text,
};
use thing_contract::{
    ColorRef, ContentAlign, CursorIcon, EMPTY_PAYLOAD_SCHEMA, ItemAlign, Overflow,
    Position, Version,
};

use crate::PROVIDER_ID;
use crate::model::{
    AgentRow, AgentsWidget, HostWidget, JobRow, JobsWidget, KEY_AGENTS, KEY_HOST, KEY_JOBS,
    WidgetId,
};

pub const CMD_AGENT_FILTER: &str = "agent_filter";
pub const CMD_TOGGLE_HIDE_DONE: &str = "toggle_hide_done";

// Deterministic static vector cache key for the constant gauge background track ONLY.
// Reactive `PathArc` nodes MUST keep `cache_key: None` (Thing 3 Invariant 4).
const CACHE_GAUGE_TRACK: i64 = 0x5354_4152_4600_0100_u64 as i64;

pub fn build_card_surface(widget_id: WidgetId, version: Version) -> ProviderSurface {
    let mut builder = Ui::surface(
        PROVIDER_ID,
        widget_id.key(),
        version,
        widget_id.manifest_title(),
    )
    .style_class("kpi-well", |c| {
        c.bg(rgba(6, 9, 19, 185))
            .border(1.0, rgba(82, 108, 168, 80))
            .radius(8.0)
    })
    .style_class("row-well", |c| {
        c.bg(rgba(12, 17, 34, 150))
            .border(1.0, rgba(74, 98, 158, 52))
            .radius(6.0)
    });

    match widget_id {
        WidgetId::Agents => {
            builder = builder
                .style_class("filter-btn", |c| {
                    c.cursor(CursorIcon::Pointer)
                        .hover(|s| s.bg(hex("#283458")).border(1.0, hex("#6366f1")))
                        .selected(|s| {
                            s.bg(rgba(56, 189, 248, 36))
                                .border(1.0, rgba(125, 211, 252, 190))
                        })
                        .active(|s| s.bg(hex("#3b4a7a")))
                })
                .command(CMD_AGENT_FILTER, EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
                .root(build_agents_card());
        }
        WidgetId::Jobs => {
            builder = builder
                .style_class("hide-done-btn", |c| {
                    c.cursor(CursorIcon::Pointer)
                        .hover(|s| s.bg(hex("#283458")).border(1.0, hex("#38bdf8")))
                        .selected(|s| {
                            s.bg(rgba(56, 189, 248, 36))
                                .border(1.0, rgba(125, 211, 252, 190))
                        })
                        .active(|s| s.bg(hex("#3b4a7a")))
                })
                .command(CMD_TOGGLE_HIDE_DONE, EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
                .root(build_jobs_card());
        }
        WidgetId::Host => {
            builder = builder.root(build_host_card());
        }
    }

    builder.into_provider_surface()
}

// ---------------------------------------------------------------------------
// Obsidian / Ice-Cyan / Indigo Glass Palette
// ---------------------------------------------------------------------------

fn style_kpi_well(b: BoxBuilder) -> BoxBuilder {
    b.style_class("kpi-well")
}

fn style_row_well(b: BoxBuilder) -> BoxBuilder {
    b.style_class("row-well")
}

fn widget_accent_colors(widget_id: WidgetId) -> (ColorRef, ColorRef) {
    match widget_id {
        WidgetId::Agents => (rgba(129, 140, 248, 255), rgba(79, 70, 229, 255)),
        WidgetId::Jobs => (rgba(56, 189, 248, 255), rgba(2, 132, 199, 255)),
        WidgetId::Host => (rgba(52, 211, 153, 255), rgba(16, 185, 129, 255)),
    }
}

fn build_glass_card(
    widget_id: WidgetId,
    header_badge: BoxBuilder,
    header_actions: Vec<thing_contract::Node>,
    body: Vec<thing_contract::Node>,
) -> BoxBuilder {
    let accent = widget_accent_colors(widget_id);
    let title = widget_id.card_title();
    let (title_token, weight) = if widget_id == WidgetId::Host || title.len() > 16 {
        ("body", 700.0)
    } else {
        ("title", 650.0)
    };

    col()
        .id(format!("card-{}", widget_id.key()))
        .size(pct(100.0), pct(100.0))
        .padding(0.0)
        .gap(0.0)
        .overflow(Overflow::Clip)
        .bg(linear_grad(
            0.0,
            0.0,
            0.0,
            1.0,
            vec![
                (0.0, rgba(14, 20, 38, 186).into_color_val()),
                (1.0, rgba(8, 11, 22, 204).into_color_val()),
            ],
        ))
        .border(
            1.0,
            linear_grad(
                0.0,
                0.0,
                1.0,
                1.0,
                vec![
                    (0.0, rgba(125, 211, 252, 130).into_color_val()),
                    (0.5, rgba(59, 130, 246, 75).into_color_val()),
                    (1.0, rgba(99, 102, 241, 48).into_color_val()),
                ],
            ),
        )
        .radius(14.0)
        .shadow(0.0, 8.0, 18.0, rgba(0, 0, 0, 145))
        .child(
            col()
                .size(pct(100.0), px(2.0))
                .shrink(0.0)
                .overflow(Overflow::Clip)
                .bg(linear_grad(
                    0.0,
                    0.0,
                    1.0,
                    0.0,
                    vec![
                        (0.0, accent.0.clone().into_color_val()),
                        (0.5, accent.1.into_color_val()),
                        (1.0, accent.0.into_color_val()),
                    ],
                )),
        )
        .child(
            col()
                .padding((px(8.0), px(10.0)))
                .gap_xy(px(0.0), px(5.0))
                .grow(1.0)
                .overflow(Overflow::Clip)
                .child(
                    row()
                        .gap_xy(px(6.0), px(0.0))
                        .align_items(ItemAlign::Center)
                        .justify_content(ContentAlign::SpaceBetween)
                        .shrink(0.0)
                        .overflow(Overflow::Clip)
                        .child(
                            row()
                                .gap_xy(px(6.0), px(0.0))
                                .align_items(ItemAlign::Center)
                                .grow(1.0)
                                .basis(px(0.0))
                                .shrink(1.0)
                                .overflow(Overflow::Clip)
                                .child(single_line_rich(title, title_token, weight, false))
                                .child(header_badge),
                        )
                        .child(
                            row()
                                .gap_xy(px(4.0), px(0.0))
                                .align_items(ItemAlign::Center)
                                .shrink(0.0)
                                .overflow(Overflow::Clip)
                                .children(header_actions),
                        ),
                )
                .child(
                    col()
                        .overflow(Overflow::Clip)
                        .grow(1.0)
                        .gap_xy(px(0.0), px(5.0))
                        .children(body),
                ),
        )
}

fn filter_button(
    id: &'static str,
    arg: &'static str,
    label: &'static str,
    tooltip: &'static str,
    selected: FieldBind<bool>,
) -> thing_contract::Node {
    button(
        CMD_AGENT_FILTER,
        text(label)
            .id(format!("{id}-lbl"))
            .style_token("thing.text")
            .wrap(false)
            .max_lines(1)
            .axis("wght", 600.0),
    )
    .arg(arg)
    .id(id)
    .style_class("filter-btn")
    .selected(selected)
    .tooltip(tooltip)
    .build()
}

// ---------------------------------------------------------------------------
// 1. Antigravity Agents (2x2)
// ---------------------------------------------------------------------------

fn build_agents_card() -> BoxBuilder {
    let state = StateRef::<AgentsWidget>::new(KEY_AGENTS);

    let kpi_row = row()
        .gap_xy(px(6.0), px(0.0))
        .align_items(ItemAlign::Stretch)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .child(kpi_tile_hero("RUNNING", state.field(AgentsWidget::RUNNING_KPI)))
        .child(kpi_tile_hero("ACTIVE", state.field(AgentsWidget::ACTIVE_KPI)))
        .child(kpi_tile_hero("SUBAGENTS", state.field(AgentsWidget::SUBAGENTS_KPI)))
        .child(kpi_tile_hero("TASKS", state.field(AgentsWidget::TASKS_KPI)));

    let list_scroll = col()
        .gap_xy(px(0.0), px(4.0))
        .grow(1.0)
        .basis(px(0.0))
        .shrink(1.0)
        .overflow(Overflow::Scroll)
        .child(repeat(
            state.field(AgentsWidget::ROWS),
            AgentRow::KEY,
            style_row_well(
                row()
                    .gap_xy(px(6.0), px(0.0))
                    .padding((px(3.0), px(6.0)))
                    .align_items(ItemAlign::Center)
                    .shrink(0.0)
                    .overflow(Overflow::Clip),
            )
            .child(tight_badge(
                item(AgentRow::BADGE),
                item(AgentRow::BADGE_COLOR),
            ))
            .child(flex_line_rich(
                item(AgentRow::TITLE),
                "thing.text",
                550.0,
                false,
            ))
            .child(
                single_line_rich(
                    item(AgentRow::META),
                    "thing.text.placeholder",
                    500.0,
                    true,
                )
                .visible(item(AgentRow::META).neq_str("")),
            )
            .child(single_line_rich(
                item(AgentRow::AGE),
                "thing.text.placeholder",
                600.0,
                true,
            )),
        ));

    let summary_row = single_line_rich(
        state.field(AgentsWidget::SUMMARY),
        "thing.text.placeholder",
        500.0,
        true,
    );

    build_glass_card(
        WidgetId::Agents,
        tight_badge(
            state.field(AgentsWidget::STATUS),
            state.field(AgentsWidget::STATUS_COLOR),
        ),
        vec![
            filter_button(
                "agents-active-btn",
                "active",
                "Active",
                "Show active Antigravity conversations",
                state.field(AgentsWidget::FILTER_MODE).eq_str("active"),
            ),
            filter_button(
                "agents-all-btn",
                "all",
                "All",
                "Show all recorded Antigravity conversations",
                state.field(AgentsWidget::FILTER_MODE).eq_str("all"),
            ),
        ],
        vec![kpi_row.into(), list_scroll.into(), summary_row.into()],
    )
}

// ---------------------------------------------------------------------------
// 2. Background Jobs (2x1)
// ---------------------------------------------------------------------------

fn build_jobs_card() -> BoxBuilder {
    let state = StateRef::<JobsWidget>::new(KEY_JOBS);

    let hide_done_btn = button(
        CMD_TOGGLE_HIDE_DONE,
        text("Hide Done")
            .id("jobs-hide-done-lbl")
            .style_token("thing.text")
            .wrap(false)
            .max_lines(1)
            .axis("wght", 600.0),
    )
    .id("jobs-hide-done-btn")
    .style_class("hide-done-btn")
    .selected(state.field(JobsWidget::HIDE_DONE))
    .tooltip("Hide or show completed background jobs")
    .build();

    let list_scroll = col()
        .gap_xy(px(0.0), px(3.0))
        .grow(1.0)
        .basis(px(0.0))
        .shrink(1.0)
        .overflow(Overflow::Scroll)
        .child(repeat(
            state.field(JobsWidget::ROWS),
            JobRow::KEY,
            style_row_well(
                row()
                    .gap_xy(px(6.0), px(0.0))
                    .padding((px(2.0), px(6.0)))
                    .align_items(ItemAlign::Center)
                    .shrink(0.0)
                    .overflow(Overflow::Clip),
            )
            .child(tight_badge(
                item(JobRow::BADGE),
                item(JobRow::BADGE_COLOR),
            ))
            .child(flex_line_rich(
                item(JobRow::LABEL),
                "thing.text",
                550.0,
                false,
            ))
            .child(
                col()
                    .shrink(1.0)
                    .min_size(px(0.0), px(0.0))
                    .max_size(px(150.0), thing_contract::DimensionVal::Auto)
                    .overflow(Overflow::Clip)
                    .visible(item(JobRow::DETAIL).neq_str(""))
                    .child(
                        text(item(JobRow::DETAIL))
                            .style_token("thing.text.placeholder")
                            .wrap(false)
                            .max_lines(1)
                            .ellipsis(true)
                            .axis("wght", 500.0)
                            .feature("tnum", 1, 0, None),
                    ),
            )
            .child(single_line_rich(
                item(JobRow::AGE),
                "thing.text.placeholder",
                600.0,
                true,
            )),
        ));

    let summary_row = single_line_rich(
        state.field(JobsWidget::SUMMARY),
        "thing.text.placeholder",
        500.0,
        true,
    )
    .visible(state.field(JobsWidget::SUMMARY).neq_str(""));

    build_glass_card(
        WidgetId::Jobs,
        tight_badge(
            state.field(JobsWidget::COUNT_BADGE),
            state.field(JobsWidget::COUNT_BADGE_COLOR),
        ),
        vec![hide_done_btn],
        vec![list_scroll.into(), summary_row.into()],
    )
}

// ---------------------------------------------------------------------------
// 3. Starfire Host (1x1)
// ---------------------------------------------------------------------------

fn build_host_card() -> BoxBuilder {
    let state = StateRef::<HostWidget>::new(KEY_HOST);

    let gauges_row = row()
        .gap_xy(px(6.0), px(0.0))
        .align_items(ItemAlign::Stretch)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .child(radial_arc_gauge(
            "host-ram",
            "RAM",
            HostWidget::RAM_PCT,
            HostWidget::RAM_DETAIL,
            (hex("#38bdf8"), hex("#3b82f6"), hex("#38bdf88c")),
        ))
        .child(radial_arc_gauge(
            "host-second",
            state.field(HostWidget::SECOND_LABEL),
            HostWidget::SECOND_PCT,
            HostWidget::SECOND_DETAIL,
            (hex("#34d399"), hex("#10b981"), hex("#34d3998c")),
        ));

    let info_rows = col()
        .gap_xy(px(0.0), px(3.0))
        .grow(1.0)
        .overflow(Overflow::Clip)
        .child(compact_info_row("Sys", state.field(HostWidget::CPU_DISK_LINE)))
        .child(compact_info_row("GPU", state.field(HostWidget::GPU_LINE)))
        .child(compact_info_row("Top", state.field(HostWidget::TOP_PROC_LINE)));

    build_glass_card(
        WidgetId::Host,
        tight_badge(
            state.field(HostWidget::STATUS),
            state.field(HostWidget::STATUS_COLOR),
        ),
        Vec::new(),
        vec![gauges_row.into(), info_rows.into()],
    )
}

fn compact_info_row(label: &'static str, value: impl IntoValString) -> BoxBuilder {
    style_row_well(
        row()
            .gap_xy(px(5.0), px(0.0))
            .padding((px(2.0), px(6.0)))
            .align_items(ItemAlign::Center)
            .shrink(0.0)
            .overflow(Overflow::Clip),
    )
    .child(single_line_rich(label, "thing.text.placeholder", 600.0, false))
    .child(flex_line_rich(value, "thing.text", 550.0, true))
}

// ---------------------------------------------------------------------------
// Shared Primitives
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn radial_arc_gauge(
    id_prefix: &'static str,
    label: impl IntoValString,
    pct_field: FieldRef<HostWidget, f64>,
    detail_field: FieldRef<HostWidget, String>,
    nominal: (ColorRef, ColorRef, ColorRef),
) -> BoxBuilder {
    const SIZE: f64 = 36.0;
    const CENTER: f64 = 18.0;
    const RADIUS: f64 = 13.5;
    const SW: f64 = 4.5;

    let state = StateRef::<HostWidget>::new(KEY_HOST);

    style_kpi_well(
        row()
            .grow(1.0)
            .basis(px(0.0))
            .shrink(1.0)
            .padding((px(4.0), px(5.0)))
            .gap_xy(px(4.0), px(0.0))
            .align_items(ItemAlign::Center)
            .overflow(Overflow::Clip),
    )
    .child(
        col()
            .size(px(SIZE), px(SIZE))
            .shrink(0.0)
            .overflow(Overflow::Clip)
            .child(
                col()
                    .position(Position::Absolute)
                    .inset(Some(px(0.0)), Some(px(0.0)), Some(px(0.0)), Some(px(0.0)))
                    .size(px(SIZE), px(SIZE))
                    .child(
                        path(SIZE, SIZE)
                            .id(format!("{id_prefix}-track"))
                            .cache_key(CACHE_GAUGE_TRACK)
                            .fill(rgba(30, 41, 72, 165))
                            .circle_stroked(CENTER, CENTER, RADIUS, SW),
                    ),
            )
            .child(
                col()
                    .position(Position::Absolute)
                    .inset(Some(px(0.0)), Some(px(0.0)), Some(px(0.0)), Some(px(0.0)))
                    .size(px(SIZE), px(SIZE))
                    .child(
                        path(SIZE, SIZE)
                            .id(format!("{id_prefix}-arc"))
                            .visible(state.field(pct_field).gt(0.0))
                            .fill(linear_grad(
                                0.0,
                                0.0,
                                1.0,
                                1.0,
                                vec![
                                    (
                                        0.0,
                                        state
                                            .field(pct_field)
                                            .threshold_color(
                                                nominal.0,
                                                &[(0.75, hex("#fbbf24")), (0.90, hex("#fb7185"))],
                                            )
                                            .into_color_val(),
                                    ),
                                    (
                                        1.0,
                                        state
                                            .field(pct_field)
                                            .threshold_color(
                                                nominal.1,
                                                &[(0.75, hex("#f59e0b")), (0.90, hex("#e11d48"))],
                                            )
                                            .into_color_val(),
                                    ),
                                ],
                            ))
                            .shadow(
                                0.0,
                                0.0,
                                5.0,
                                state.field(pct_field).threshold_color(
                                    nominal.2,
                                    &[(0.75, hex("#fbbf248c")), (0.90, hex("#fb71858c"))],
                                ),
                            )
                            .arc(
                                CENTER,
                                CENTER,
                                RADIUS,
                                -FRAC_PI_2,
                                state
                                    .field(pct_field)
                                    .map_range(0.0, 1.0, -FRAC_PI_2, 3.0 * FRAC_PI_2),
                                SW,
                            ),
                    ),
            ),
    )
    .child(
        col()
            .grow(1.0)
            .basis(px(0.0))
            .shrink(1.0)
            .gap_xy(px(0.0), px(0.0))
            .overflow(Overflow::Clip)
            .child(single_line_rich(label, "thing.text.placeholder", 600.0, false))
            .child(single_line_rich(
                state.field(pct_field).number_format(0, true, None),
                "thing.text",
                700.0,
                true,
            ))
            .child(single_line_rich(
                state.field(detail_field),
                "thing.text.placeholder",
                500.0,
                true,
            )),
    )
}

fn kpi_tile_hero(label: &'static str, value: impl IntoValString) -> BoxBuilder {
    style_kpi_well(
        col()
            .grow(1.0)
            .basis(px(0.0))
            .shrink(1.0)
            .padding((px(4.0), px(8.0)))
            .gap_xy(px(0.0), px(1.0))
            .overflow(Overflow::Clip),
    )
    .child(single_line_rich(label, "thing.text.placeholder", 600.0, false))
    .child(single_line_rich(value, "title", 700.0, true))
}

fn tight_badge(content: impl IntoValString, bg: impl IntoFillPaint) -> BoxBuilder {
    row()
        .padding((px(1.0), px(5.0)))
        .align_items(ItemAlign::Center)
        .shrink(0.0)
        .overflow(Overflow::Clip)
        .bg(bg)
        .radius(4.0)
        .child({
            text(content)
                .style_token("thing.text")
                .wrap(false)
                .max_lines(1)
                .axis("wght", 600.0)
                .feature("tnum", 1, 0, None)
        })
}

fn single_line_rich(
    content: impl IntoValString,
    style_token: &'static str,
    weight: f64,
    tnum: bool,
) -> BoxBuilder {
    let mut t = text(content)
        .style_token(style_token)
        .wrap(false)
        .max_lines(1)
        .ellipsis(true)
        .axis("wght", weight);
    if tnum {
        t = t.feature("tnum", 1, 0, None);
    }
    col().shrink(0.0).overflow(Overflow::Clip).child(t)
}

fn flex_line_rich(
    content: impl IntoValString,
    style_token: &'static str,
    weight: f64,
    tnum: bool,
) -> BoxBuilder {
    let mut t = text(content)
        .style_token(style_token)
        .wrap(false)
        .max_lines(1)
        .ellipsis(true)
        .axis("wght", weight);
    if tnum {
        t = t.feature("tnum", 1, 0, None);
    }
    col()
        .grow(1.0)
        .basis(px(0.0))
        .shrink(1.0)
        .overflow(Overflow::Clip)
        .child(t)
}
