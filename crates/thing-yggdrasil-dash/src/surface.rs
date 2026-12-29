//! Declarative Thing 2 bento dashboard surface built purely via `thing_contract::authoring`.
//!
//! Features translucent dark glass cards over a transparent root canvas (for Cut 1's frameless
//! desktop window), arbitrary `[W x H]` bento sizing (`W-`/`W+`/`H-`/`H+`), and genuinely bespoke
//! layouts per widget geometry (`1x1`, wide `>=2x1`, tall `1x>=2`, and command-deck `>=2x>=2`).

use thing_contract::authoring::{
    ButtonOptions, ColorToken, FieldRef, IntoTextSource, ProviderSurface, Reply, StateHandle,
    TextToken, TreeScope, Ui, edges, edges_xy, pct, px, rgba, size2,
};
use thing_contract::{
    Border, BoxStyle, ColorRef, ContentAlign, Count, Edges, ItemAlign, Overflow, Paint, PlotMark,
    ProviderId, Segment, Version, Wrap,
};

use crate::model::{
    BadgeRow, CardSpan, DashboardMeta, ForgeWidget, GameServerRow, GamesWidget, HiddenWidgetRow,
    HostWidget, KEY_FORGE, KEY_GAMES, KEY_HOST, KEY_META, KEY_MIND, KEY_ORIGINS, KEY_TRAFFIC,
    KVRow, LayoutState, MindActivityRow, MindWidget, OriginsWidget, StatusRow, TimeWindow,
    TrafficWidget, WidgetId,
};
use crate::{PROVIDER_ID, SURFACE_LABEL};

// Glass & semantic color palette
fn glass_surface() -> Paint {
    Paint {
        background: Some(rgba(16, 18, 29, 232)),
        border: Some(Border {
            color: rgba(92, 108, 152, 115),
            width: 1.0,
        }),
        radius: 10.0,
    }
}

fn kpi_tile_paint() -> Paint {
    Paint {
        background: Some(rgba(26, 30, 48, 215)),
        border: Some(Border {
            color: rgba(74, 88, 128, 95),
            width: 1.0,
        }),
        radius: 6.0,
    }
}

fn plot_well_paint() -> Paint {
    Paint {
        background: Some(rgba(12, 14, 24, 185)),
        border: Some(Border {
            color: rgba(66, 80, 120, 80),
            width: 1.0,
        }),
        radius: 6.0,
    }
}

fn emerald() -> ColorRef {
    rgba(38, 122, 86, 235)
}

fn amber() -> ColorRef {
    rgba(180, 118, 24, 235)
}

fn coral() -> ColorRef {
    rgba(182, 52, 68, 235)
}

fn slate() -> ColorRef {
    rgba(58, 70, 106, 225)
}

fn one_line() -> Option<Count> {
    Count::new(1).ok()
}

/// Shared mutable authoring context passed into `ProviderSurface::handle_invocation`.
#[derive(Clone, Debug)]
pub struct DashCtx {
    pub window: TimeWindow,
    pub layout: LayoutState,
    pub window_changed: bool,
    pub needs_rebuild: bool,
}

impl DashCtx {
    pub fn new(window: TimeWindow, layout: LayoutState) -> Self {
        Self {
            window,
            layout,
            window_changed: false,
            needs_rebuild: false,
        }
    }

    pub fn clear_flags(&mut self) {
        self.window_changed = false;
        self.needs_rebuild = false;
    }
}

pub fn build_surface(version: Version, layout: &LayoutState) -> ProviderSurface<DashCtx> {
    let provider_id = ProviderId::new(PROVIDER_ID);
    let label = Segment::new(SURFACE_LABEL).expect("valid surface label");

    let meta = StateHandle::<DashboardMeta>::new(KEY_META);
    let traffic = StateHandle::<TrafficWidget>::new(KEY_TRAFFIC);
    let origins = StateHandle::<OriginsWidget>::new(KEY_ORIGINS);
    let forge = StateHandle::<ForgeWidget>::new(KEY_FORGE);
    let games = StateHandle::<GamesWidget>::new(KEY_GAMES);
    let mind = StateHandle::<MindWidget>::new(KEY_MIND);
    let host = StateHandle::<HostWidget>::new(KEY_HOST);

    ProviderSurface::build(provider_id, label, version, "Yggdrasil Live Dashboard", |ui| {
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
                build_header(ui, &meta);

                ui.bento_styled(
                    BoxStyle {
                        grid_auto_fill_min: px(280.0),
                        grid_auto_rows: px(210.0),
                        padding: Edges {
                            top: px(0.0),
                            right: px(10.0),
                            bottom: px(0.0),
                            left: px(0.0),
                        },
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
                            let span = layout.span(widget_id);
                            build_glass_card(ui, widget_id, span, |ui| match widget_id {
                                WidgetId::Traffic => build_traffic_body(ui, &traffic, span),
                                WidgetId::Origins => build_origins_body(ui, &origins, span),
                                WidgetId::Forge => build_forge_body(ui, &forge, span),
                                WidgetId::Games => build_games_body(ui, &games, span),
                                WidgetId::Mind => build_mind_body(ui, &mind, span),
                                WidgetId::Host => build_host_body(ui, &host, span),
                            });
                        }
                    },
                );
            },
        );
    })
}

fn build_glass_card(
    ui: &mut Ui<'_, DashCtx>,
    widget_id: WidgetId,
    span: CardSpan,
    body: impl FnOnce(&mut Ui<'_, DashCtx>),
) {
    ui.column_styled(
        BoxStyle {
            padding: edges(px(10.0)),
            gap: size2(px(0.0), px(5.0)),
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        }
        .span(span.cols(), span.rows()),
        glass_surface(),
        |ui| {
            build_card_header(ui, widget_id, span);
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
}

fn build_header(ui: &mut Ui<'_, DashCtx>, meta: &StateHandle<DashboardMeta>) {
    ui.row_styled(
        BoxStyle {
            wrap: Wrap::Wrap,
            gap: size2(px(8.0), px(6.0)),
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
        glass_surface(),
        |ui| {
            single_line(ui, "Yggdrasil", TextToken::Title);
            badge(ui, meta.field(DashboardMeta::MODE_LABEL), emerald());
            single_line(ui, meta.field(DashboardMeta::WINDOW_LABEL), TextToken::Body);

            window_button(ui, "5m", TimeWindow::M5);
            window_button(ui, "1h", TimeWindow::H1);
            window_button(ui, "24h", TimeWindow::H24);

            single_line(
                ui,
                meta.field(DashboardMeta::OBSERVED_AT_S).timestamp(),
                TextToken::Body,
            );
            single_line(ui, meta.field(DashboardMeta::SUMMARY), TextToken::Placeholder);

            ui.repeat(
                meta.collection(DashboardMeta::HIDDEN_WIDGETS),
                HiddenWidgetRow::KEY,
                |ui, item| {
                    ui.row_styled(
                        BoxStyle {
                            gap: size2(px(6.0), px(0.0)),
                            padding: edges_xy(px(6.0), px(2.0)),
                            align_items: ItemAlign::Center,
                            shrink: 0.0,
                            ..BoxStyle::default()
                        },
                        Paint {
                            background: Some(ColorToken::ControlFill.into_color_ref()),
                            border: Some(Border {
                                color: ColorToken::ControlBorder.into_color_ref(),
                                width: 1.0,
                            }),
                            radius: 6.0,
                        },
                        |ui| {
                            ui.text_styled(
                                item.field(HiddenWidgetRow::TITLE),
                                TextToken::Text,
                                false,
                                one_line(),
                                false,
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

fn window_button(ui: &mut Ui<'_, DashCtx>, label: &'static str, window: TimeWindow) {
    ui.button(label, move |ctx| {
        if ctx.window != window {
            ctx.window = window;
            ctx.window_changed = true;
        }
        Reply::ok()
    });
}

fn build_card_header(ui: &mut Ui<'_, DashCtx>, id: WidgetId, span: CardSpan) {
    let title_token = if span.cols() == 1 {
        TextToken::Body
    } else {
        TextToken::Title
    };
    ui.row_styled(
        BoxStyle {
            wrap: Wrap::Wrap,
            gap: size2(px(6.0), px(4.0)),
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
                    shrink: 0.0,
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    single_line(ui, id.title(), title_token);
                    badge(ui, span.label(), slate());
                },
            );
            ui.row_styled(
                BoxStyle {
                    gap: size2(px(4.0), px(0.0)),
                    align_items: ItemAlign::Center,
                    shrink: 0.0,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    span_button(ui, "W-", id, -1, 0, span.can_shrink_w());
                    span_button(ui, "W+", id, 1, 0, span.can_grow_w());
                    span_button(ui, "H-", id, 0, -1, span.can_shrink_h());
                    span_button(ui, "H+", id, 0, 1, span.can_grow_h());
                    ui.button("Hide", move |ctx| {
                        if ctx.layout.hide(id) {
                            ctx.needs_rebuild = true;
                        }
                        Reply::ok()
                    });
                },
            );
        },
    );
}

fn span_button(
    ui: &mut Ui<'_, DashCtx>,
    label: &'static str,
    id: WidgetId,
    dw: i16,
    dh: i16,
    enabled: bool,
) {
    ui.button_with(ButtonOptions::new(label).enabled(enabled), (), move |ctx, ()| {
        if ctx.layout.adjust_span(id, dw, dh) {
            ctx.needs_rebuild = true;
        }
        Reply::ok()
    });
}

// ---------------------------------------------------------------------------
// Shared Glass Primitives (Strict shrink: 0.0 + Overflow::Clip hygiene)
// ---------------------------------------------------------------------------

fn badge<S: TreeScope>(
    ui: &mut Ui<'_, DashCtx, S>,
    text: impl IntoTextSource,
    bg: ColorRef,
) {
    ui.row_styled(
        BoxStyle {
            padding: edges_xy(px(6.0), px(2.0)),
            align_items: ItemAlign::Center,
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint {
            background: Some(bg),
            border: None,
            radius: 5.0,
        },
        |ui| {
            ui.text_styled(text, TextToken::Text, false, one_line(), false);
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
        badge(ui, item.field(BadgeRow::TEXT), bg.clone());
    });
}

fn single_line<S: TreeScope>(
    ui: &mut Ui<'_, DashCtx, S>,
    content: impl IntoTextSource,
    style: TextToken,
) {
    ui.column_styled(
        BoxStyle {
            shrink: 0.0,
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            ui.text_styled(content, style, false, one_line(), false);
        },
    );
}

fn flex_line<S: TreeScope>(
    ui: &mut Ui<'_, DashCtx, S>,
    content: impl IntoTextSource,
    style: TextToken,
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
            ui.text_styled(content, style, false, one_line(), false);
        },
    );
}

fn kpi_tile(ui: &mut Ui<'_, DashCtx>, label: &'static str, value: impl IntoTextSource) {
    ui.column_styled(
        BoxStyle {
            grow: 1.0,
            basis: px(0.0),
            shrink: 1.0,
            padding: edges_xy(px(8.0), px(5.0)),
            gap: size2(px(0.0), px(1.0)),
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        },
        kpi_tile_paint(),
        |ui| {
            single_line(ui, label, TextToken::Placeholder);
            single_line(ui, value, TextToken::Text);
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

fn pane(ui: &mut Ui<'_, DashCtx>, build: impl FnOnce(&mut Ui<'_, DashCtx>)) {
    ui.column_styled(
        BoxStyle {
            grow: 1.0,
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

fn split_row(ui: &mut Ui<'_, DashCtx>, grow: bool, build: impl FnOnce(&mut Ui<'_, DashCtx>)) {
    ui.row_styled(
        BoxStyle {
            gap: size2(px(10.0), px(0.0)),
            grow: if grow { 1.0 } else { 0.0 },
            shrink: if grow { 1.0 } else { 0.0 },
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

fn titled_plot<Doc: thing_contract::DatabaseEntry>(
    ui: &mut Ui<'_, DashCtx>,
    title: &'static str,
    state: &StateHandle<Doc>,
    field: FieldRef<Doc, Vec<f64>>,
    mark: PlotMark,
    height_px: f64,
) {
    pane(ui, |ui| {
        single_line(ui, title, TextToken::Placeholder);
        plot_box(ui, state, field, mark, height_px);
    });
}

fn kv_section_inner<Doc: thing_contract::DatabaseEntry>(
    ui: &mut Ui<'_, DashCtx>,
    heading: &'static str,
    state: &StateHandle<Doc>,
    field: FieldRef<Doc, Vec<KVRow>>,
) {
    single_line(ui, heading, TextToken::Placeholder);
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
                single_line(ui, item.field(KVRow::VALUE), TextToken::Text);
            },
        );
    });
}

fn kv_section<Doc: thing_contract::DatabaseEntry>(
    ui: &mut Ui<'_, DashCtx>,
    heading: &'static str,
    state: &StateHandle<Doc>,
    field: FieldRef<Doc, Vec<KVRow>>,
) {
    kv_section_inner(ui, heading, state, field);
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
            kv_section_inner(ui, heading, state, field);
        },
    );
}

fn status_section<Doc: thing_contract::DatabaseEntry>(
    ui: &mut Ui<'_, DashCtx>,
    heading: &'static str,
    state: &StateHandle<Doc>,
    field: FieldRef<Doc, Vec<StatusRow>>,
    badge_bg: ColorRef,
    show_detail: bool,
) {
    single_line(ui, heading, TextToken::Placeholder);
    ui.repeat(state.collection(field), StatusRow::KEY, |ui, item| {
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
                flex_line(ui, item.field(StatusRow::NAME), TextToken::Body);
                badge(ui, item.field(StatusRow::STATUS), badge_bg.clone());
                if show_detail {
                    flex_line(ui, item.field(StatusRow::DETAIL), TextToken::Placeholder);
                }
            },
        );
    });
}

fn mind_activity_section(
    ui: &mut Ui<'_, DashCtx>,
    heading: &'static str,
    state: &StateHandle<MindWidget>,
    show_timing: bool,
) {
    single_line(ui, heading, TextToken::Placeholder);
    ui.repeat(
        state.collection(MindWidget::MINDS),
        MindActivityRow::KEY,
        |ui, item| {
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
                    single_line(ui, item.field(MindActivityRow::NAME), TextToken::Body);
                    badge(ui, item.field(MindActivityRow::STATE), slate());
                    flex_line(ui, item.field(MindActivityRow::ACTIVITY), TextToken::Text);
                    if show_timing {
                        single_line(ui, item.field(MindActivityRow::TIMING), TextToken::Placeholder);
                    }
                },
            );
        },
    );
}

fn lobby_section(
    ui: &mut Ui<'_, DashCtx>,
    heading: &'static str,
    state: &StateHandle<GamesWidget>,
    show_detail: bool,
) {
    single_line(ui, heading, TextToken::Placeholder);
    ui.repeat(
        state.collection(GamesWidget::LOBBIES),
        GameServerRow::KEY,
        |ui, item| {
            ui.column_styled(
                BoxStyle {
                    gap: size2(px(0.0), px(1.0)),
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
                            flex_line(ui, item.field(GameServerRow::NAME), TextToken::Body);
                            single_line(ui, item.field(GameServerRow::PING), TextToken::Placeholder);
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
                            single_line(ui, item.field(GameServerRow::CAPACITY_BAR), TextToken::Text);
                            if show_detail {
                                flex_line(
                                    ui,
                                    item.field(GameServerRow::DETAIL),
                                    TextToken::Placeholder,
                                );
                            }
                        },
                    );
                },
            );
        },
    );
}

fn chart_height_for_deck(rows: u16) -> f64 {
    match rows {
        0..=2 => 68.0,
        3 => 90.0,
        _ => 110.0,
    }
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

// ---------------------------------------------------------------------------
// 1. Website Traffic (Bespoke per [W x H])
// ---------------------------------------------------------------------------

fn build_traffic_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<TrafficWidget>, span: CardSpan) {
    match (span.cols(), span.rows()) {
        // 1x1 Compact Glance
        (1, 1) => {
            hero_strip(ui, |ui| {
                badge(ui, state.field(TrafficWidget::STATUS), emerald());
                conditional_badge(ui, state, TrafficWidget::SPIKE_BADGES, amber());
                flex_line(ui, state.field(TrafficWidget::CURRENT_RPM_KPI), TextToken::Text);
            });
            plot_box(ui, state, TrafficWidget::RPM_SERIES, PlotMark::Area, 38.0);
            single_line(ui, state.field(TrafficWidget::TOP_HIT_CALLOUT), TextToken::Body);
            single_line(ui, state.field(TrafficWidget::TOP_REF_CALLOUT), TextToken::Placeholder);
        }

        // Wide >=2 x 1 (Default 2x1 lives here!)
        (cols, 1) => {
            split_row(ui, true, |ui| {
                pane(ui, |ui| {
                    hero_strip(ui, |ui| {
                        badge(ui, state.field(TrafficWidget::STATUS), emerald());
                        conditional_badge(ui, state, TrafficWidget::SPIKE_BADGES, amber());
                        flex_line(ui, state.field(TrafficWidget::HEADLINE), TextToken::Text);
                    });
                    plot_box(ui, state, TrafficWidget::RPM_SERIES, PlotMark::Area, 50.0);
                    hero_strip(ui, |ui| {
                        single_line(ui, "Human", TextToken::Placeholder);
                        single_line(ui, state.field(TrafficWidget::HUMAN_PCT_KPI), TextToken::Text);
                        single_line(ui, "Bot", TextToken::Placeholder);
                        single_line(ui, state.field(TrafficWidget::BOT_PCT_KPI), TextToken::Text);
                        single_line(ui, "IPs", TextToken::Placeholder);
                        flex_line(ui, state.field(TrafficWidget::UNIQUE_IPS_KPI), TextToken::Text);
                    });
                    single_line(ui, state.field(TrafficWidget::TOP_REF_CALLOUT), TextToken::Placeholder);
                });
                pane(ui, |ui| {
                    kv_section(ui, "Top Pages Hit", state, TrafficWidget::TOP_PATHS);
                });
                if cols >= 3 {
                    pane(ui, |ui| {
                        kv_section(ui, "Top Referers", state, TrafficWidget::TOP_REFERERS);
                    });
                }
            });
        }

        // Tall 1 x >=2
        (1, rows) => {
            hero_strip(ui, |ui| {
                badge(ui, state.field(TrafficWidget::STATUS), emerald());
                conditional_badge(ui, state, TrafficWidget::SPIKE_BADGES, amber());
                flex_line(ui, state.field(TrafficWidget::CURRENT_RPM_KPI), TextToken::Text);
            });
            kpi_strip(ui, |ui| {
                kpi_tile(ui, "Human", state.field(TrafficWidget::HUMAN_PCT_KPI));
                kpi_tile(ui, "Bot", state.field(TrafficWidget::BOT_PCT_KPI));
            });
            let plot_h = if rows >= 3 { 74.0 } else { 52.0 };
            plot_box(ui, state, TrafficWidget::RPM_SERIES, PlotMark::Area, plot_h);
            kv_section(ui, "Top Pages Hit", state, TrafficWidget::TOP_PATHS);
            if rows >= 3 {
                kv_section(ui, "Top Referers", state, TrafficWidget::TOP_REFERERS);
            }
            if rows >= 4 {
                kv_section(ui, "Error Paths", state, TrafficWidget::ERROR_PATHS);
            }
        }

        // Command Deck >=2 x >=2 (2x2, 3x2, 2x3, 3x3, 2x4, 4x2, 6x4)
        (cols, rows) => {
            hero_strip(ui, |ui| {
                badge(ui, state.field(TrafficWidget::STATUS), emerald());
                conditional_badge(ui, state, TrafficWidget::SPIKE_BADGES, coral());
                flex_line(ui, state.field(TrafficWidget::STATUS_SUMMARY), TextToken::Placeholder);
            });
            kpi_strip(ui, |ui| {
                kpi_tile(ui, "Rate", state.field(TrafficWidget::CURRENT_RPM_KPI));
                kpi_tile(ui, "Peak", state.field(TrafficWidget::PEAK_RPM_KPI));
                kpi_tile(ui, "Baseline", state.field(TrafficWidget::BASELINE_KPI));
                kpi_tile(ui, "Human", state.field(TrafficWidget::HUMAN_PCT_KPI));
                kpi_tile(ui, "Bot", state.field(TrafficWidget::BOT_PCT_KPI));
                if cols >= 3 {
                    kpi_tile(ui, "Unique IPs", state.field(TrafficWidget::UNIQUE_IPS_KPI));
                    kpi_tile(ui, "4xx/5xx", state.field(TrafficWidget::ERROR_RATE_KPI));
                }
            });
            let chart_h = chart_height_for_deck(rows);
            if cols >= 3 || rows >= 3 {
                split_row(ui, false, |ui| {
                    titled_plot(
                        ui,
                        "Human Traffic (req/m)",
                        state,
                        TrafficWidget::HUMAN_RPM_SERIES,
                        PlotMark::Area,
                        chart_h,
                    );
                    titled_plot(
                        ui,
                        "Bot / Scraper Traffic (req/m)",
                        state,
                        TrafficWidget::BOT_RPM_SERIES,
                        PlotMark::Line,
                        chart_h,
                    );
                });
            } else {
                plot_box(ui, state, TrafficWidget::RPM_SERIES, PlotMark::Area, chart_h);
            }

            split_row(ui, true, |ui| {
                pane(ui, |ui| {
                    kv_section(ui, "Top Pages Hit", state, TrafficWidget::TOP_PATHS);
                    if cols == 2 && rows >= 3 {
                        kv_section(ui, "Top Vhosts", state, TrafficWidget::VHOSTS);
                    }
                });
                pane(ui, |ui| {
                    kv_section(ui, "Top Referers", state, TrafficWidget::TOP_REFERERS);
                    if cols == 2 && rows >= 3 {
                        kv_section(ui, "Error Routes (4xx/5xx)", state, TrafficWidget::ERROR_PATHS);
                    }
                });
                if cols >= 3 {
                    pane(ui, |ui| {
                        kv_section(ui, "Top Vhosts", state, TrafficWidget::VHOSTS);
                        kv_section(ui, "Error Routes (4xx/5xx)", state, TrafficWidget::ERROR_PATHS);
                    });
                }
            });
        }
    }
}

// ---------------------------------------------------------------------------
// 2. Forge Traffic (Bespoke per [W x H])
// ---------------------------------------------------------------------------

fn build_forge_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<ForgeWidget>, span: CardSpan) {
    match (span.cols(), span.rows()) {
        (1, 1) => {
            hero_strip(ui, |ui| {
                badge(ui, state.field(ForgeWidget::STATUS), emerald());
                conditional_badge(ui, state, ForgeWidget::SCRAPER_BADGES, amber());
                flex_line(ui, state.field(ForgeWidget::RPM_KPI), TextToken::Text);
            });
            plot_box(ui, state, ForgeWidget::RPM_SERIES, PlotMark::Area, 38.0);
            single_line(ui, state.field(ForgeWidget::TOP_REPO_CALLOUT), TextToken::Body);
            hero_strip(ui, |ui| {
                single_line(ui, state.field(ForgeWidget::GIT_OPS_KPI), TextToken::Placeholder);
                single_line(ui, "·", TextToken::Placeholder);
                flex_line(ui, state.field(ForgeWidget::RUNNER_KPI), TextToken::Placeholder);
            });
        }

        // Default 2x1 lives here!
        (cols, 1) => {
            split_row(ui, true, |ui| {
                pane(ui, |ui| {
                    hero_strip(ui, |ui| {
                        badge(ui, state.field(ForgeWidget::STATUS), emerald());
                        conditional_badge(ui, state, ForgeWidget::SCRAPER_BADGES, amber());
                        flex_line(ui, state.field(ForgeWidget::HEADLINE), TextToken::Text);
                    });
                    plot_box(ui, state, ForgeWidget::RPM_SERIES, PlotMark::Area, 50.0);
                    hero_strip(ui, |ui| {
                        single_line(ui, "Scrapers", TextToken::Placeholder);
                        single_line(ui, state.field(ForgeWidget::SCRAPER_PCT_KPI), TextToken::Text);
                        single_line(ui, state.field(ForgeWidget::GIT_OPS_KPI), TextToken::Placeholder);
                        flex_line(ui, state.field(ForgeWidget::RUNNER_KPI), TextToken::Placeholder);
                    });
                });
                pane(ui, |ui| {
                    kv_section(ui, "Top Repos", state, ForgeWidget::TOP_REPOS);
                });
                if cols >= 3 {
                    pane(ui, |ui| {
                        status_section(ui, "Forgejo & Runner", state, ForgeWidget::CHECKS, emerald(), false);
                    });
                }
            });
        }

        (1, rows) => {
            hero_strip(ui, |ui| {
                badge(ui, state.field(ForgeWidget::STATUS), emerald());
                conditional_badge(ui, state, ForgeWidget::SCRAPER_BADGES, amber());
                flex_line(ui, state.field(ForgeWidget::RPM_KPI), TextToken::Text);
            });
            kpi_strip(ui, |ui| {
                kpi_tile(ui, "Scrapers", state.field(ForgeWidget::SCRAPER_PCT_KPI));
                kpi_tile(ui, "Runner", state.field(ForgeWidget::RUNNER_KPI));
            });
            let plot_h = if rows >= 3 { 74.0 } else { 52.0 };
            plot_box(ui, state, ForgeWidget::RPM_SERIES, PlotMark::Area, plot_h);
            kv_section(ui, "Top Repos", state, ForgeWidget::TOP_REPOS);
            if rows >= 3 {
                status_section(ui, "Forgejo & Runner", state, ForgeWidget::CHECKS, emerald(), false);
            }
        }

        (cols, rows) => {
            hero_strip(ui, |ui| {
                badge(ui, state.field(ForgeWidget::STATUS), emerald());
                conditional_badge(ui, state, ForgeWidget::SCRAPER_BADGES, amber());
                flex_line(ui, state.field(ForgeWidget::HEADLINE), TextToken::Placeholder);
            });
            kpi_strip(ui, |ui| {
                kpi_tile(ui, "Rate", state.field(ForgeWidget::RPM_KPI));
                kpi_tile(ui, "Scrapers", state.field(ForgeWidget::SCRAPER_PCT_KPI));
                kpi_tile(ui, "Git Ops", state.field(ForgeWidget::GIT_OPS_KPI));
                kpi_tile(ui, "Runner", state.field(ForgeWidget::RUNNER_KPI));
                if cols >= 3 {
                    kpi_tile(ui, "Web / API", state.field(ForgeWidget::WEB_API_KPI));
                }
            });
            let chart_h = chart_height_for_deck(rows);
            if cols >= 3 || rows >= 3 {
                split_row(ui, false, |ui| {
                    titled_plot(
                        ui,
                        "Forge Requests (req/m)",
                        state,
                        ForgeWidget::RPM_SERIES,
                        PlotMark::Area,
                        chart_h,
                    );
                    titled_plot(
                        ui,
                        "Scraper Hits (req/m)",
                        state,
                        ForgeWidget::BOT_RPM_SERIES,
                        PlotMark::Line,
                        chart_h,
                    );
                });
            } else {
                plot_box(ui, state, ForgeWidget::RPM_SERIES, PlotMark::Area, chart_h);
            }
            split_row(ui, true, |ui| {
                pane(ui, |ui| {
                    kv_section(ui, "Top Repos", state, ForgeWidget::TOP_REPOS);
                });
                pane(ui, |ui| {
                    status_section(
                        ui,
                        "Forgejo & Runner",
                        state,
                        ForgeWidget::CHECKS,
                        emerald(),
                        cols >= 3,
                    );
                    if cols == 2 && rows >= 3 {
                        kv_section(ui, "Top Routes", state, ForgeWidget::ROUTES);
                    }
                });
                if cols >= 3 {
                    pane(ui, |ui| {
                        kv_section(ui, "Top Routes", state, ForgeWidget::ROUTES);
                    });
                }
            });
        }
    }
}

// ---------------------------------------------------------------------------
// 3. Traffic Origins (Bespoke per [W x H])
// ---------------------------------------------------------------------------

fn build_origins_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<OriginsWidget>, span: CardSpan) {
    match (span.cols(), span.rows()) {
        (1, 1) => {
            hero_strip(ui, |ui| {
                badge(ui, state.field(OriginsWidget::GEOIP_STATUS), slate());
                flex_line(ui, state.field(OriginsWidget::TOP_COUNTRY_KPI), TextToken::Text);
            });
            plot_box(ui, state, OriginsWidget::COUNTRY_SERIES, PlotMark::Bar, 38.0);
            hero_strip(ui, |ui| {
                single_line(ui, "Ref:", TextToken::Placeholder);
                flex_line(ui, state.field(OriginsWidget::TOP_REFERER_KPI), TextToken::Body);
            });
            hero_strip(ui, |ui| {
                single_line(ui, "Cloud:", TextToken::Placeholder);
                single_line(ui, state.field(OriginsWidget::CLOUD_SHARE_KPI), TextToken::Text);
                flex_line(ui, state.field(OriginsWidget::UNIQUE_ORIGINS_KPI), TextToken::Placeholder);
            });
        }

        (cols, 1) => {
            split_row(ui, true, |ui| {
                pane(ui, |ui| {
                    hero_strip(ui, |ui| {
                        badge(ui, state.field(OriginsWidget::GEOIP_STATUS), slate());
                        flex_line(ui, state.field(OriginsWidget::HEADLINE), TextToken::Text);
                    });
                    plot_box(ui, state, OriginsWidget::COUNTRY_SERIES, PlotMark::Bar, 52.0);
                    hero_strip(ui, |ui| {
                        single_line(ui, "Top Ref:", TextToken::Placeholder);
                        flex_line(ui, state.field(OriginsWidget::TOP_REFERER_KPI), TextToken::Body);
                    });
                });
                pane(ui, |ui| {
                    kv_section(ui, "Countries", state, OriginsWidget::COUNTRIES);
                });
                if cols >= 3 {
                    pane(ui, |ui| {
                        kv_section(ui, "Referers", state, OriginsWidget::REFERERS);
                    });
                }
            });
        }

        // Default 1x2 lives here!
        (1, rows) => {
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
                        badge(ui, state.field(OriginsWidget::GEOIP_STATUS), slate());
                        flex_line(ui, state.field(OriginsWidget::UNIQUE_ORIGINS_KPI), TextToken::Text);
                    });
                    kpi_strip(ui, |ui| {
                        kpi_tile(ui, "Top Geo", state.field(OriginsWidget::TOP_COUNTRY_KPI));
                        kpi_tile(ui, "Cloud", state.field(OriginsWidget::CLOUD_SHARE_KPI));
                    });
                    let plot_h = if rows >= 3 { 64.0 } else { 32.0 };
                    plot_box(ui, state, OriginsWidget::COUNTRY_SERIES, PlotMark::Bar, plot_h);
                    tight_kv_section(ui, "Countries", state, OriginsWidget::COUNTRIES);
                    tight_kv_section(ui, "Referers", state, OriginsWidget::REFERERS);
                    tight_kv_section(ui, "Top ASNs", state, OriginsWidget::ASNS);
                },
            );
        }

        (cols, rows) => {
            kpi_strip(ui, |ui| {
                kpi_tile(ui, "Top Country", state.field(OriginsWidget::TOP_COUNTRY_KPI));
                kpi_tile(ui, "Top Referer", state.field(OriginsWidget::TOP_REFERER_KPI));
                kpi_tile(ui, "Cloud / Bot ASN", state.field(OriginsWidget::CLOUD_SHARE_KPI));
                kpi_tile(ui, "Origins", state.field(OriginsWidget::UNIQUE_ORIGINS_KPI));
            });
            plot_box(
                ui,
                state,
                OriginsWidget::COUNTRY_SERIES,
                PlotMark::Bar,
                chart_height_for_deck(rows),
            );
            split_row(ui, true, |ui| {
                pane(ui, |ui| {
                    kv_section(ui, "Countries", state, OriginsWidget::COUNTRIES);
                    if cols == 2 && rows >= 3 {
                        kv_section(ui, "Top ASNs", state, OriginsWidget::ASNS);
                    }
                });
                pane(ui, |ui| {
                    kv_section(ui, "Referers", state, OriginsWidget::REFERERS);
                });
                if cols >= 3 {
                    pane(ui, |ui| {
                        kv_section(ui, "Top ASNs", state, OriginsWidget::ASNS);
                    });
                }
            });
        }
    }
}

// ---------------------------------------------------------------------------
// 4. Face & Mind Activity (Bespoke per [W x H])
// ---------------------------------------------------------------------------

fn build_mind_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<MindWidget>, span: CardSpan) {
    match (span.cols(), span.rows()) {
        (1, 1) => {
            hero_strip(ui, |ui| {
                badge(ui, state.field(MindWidget::BUSY_KPI), emerald());
                conditional_badge(ui, state, MindWidget::ALERT_BADGES, coral());
            });
            plot_box(ui, state, MindWidget::URGENCY_SERIES, PlotMark::Bar, 38.0);
            hero_strip(ui, |ui| {
                single_line(ui, "Huginn:", TextToken::Placeholder);
                single_line(ui, state.field(MindWidget::HUGINN_KPI), TextToken::Text);
                flex_line(ui, state.field(MindWidget::LAUNCHES_KPI), TextToken::Placeholder);
            });
            single_line(ui, state.field(MindWidget::QDRANT_SUMMARY), TextToken::Placeholder);
        }

        (cols, 1) => {
            split_row(ui, true, |ui| {
                pane(ui, |ui| {
                    hero_strip(ui, |ui| {
                        badge(ui, state.field(MindWidget::BUSY_KPI), emerald());
                        conditional_badge(ui, state, MindWidget::ALERT_BADGES, coral());
                        flex_line(ui, state.field(MindWidget::HUGINN_KPI), TextToken::Text);
                    });
                    plot_box(ui, state, MindWidget::URGENCY_SERIES, PlotMark::Bar, 50.0);
                    single_line(ui, state.field(MindWidget::QDRANT_SUMMARY), TextToken::Placeholder);
                });
                pane(ui, |ui| {
                    mind_activity_section(ui, "Minds Right Now", state, false);
                });
                if cols >= 3 {
                    pane(ui, |ui| {
                        kv_section(ui, "Recent Launches", state, MindWidget::RECENT_LAUNCHES);
                    });
                }
            });
        }

        (1, rows) => {
            hero_strip(ui, |ui| {
                badge(ui, state.field(MindWidget::BUSY_KPI), emerald());
                conditional_badge(ui, state, MindWidget::ALERT_BADGES, coral());
            });
            kpi_strip(ui, |ui| {
                kpi_tile(ui, "Huginn", state.field(MindWidget::HUGINN_KPI));
                kpi_tile(ui, "Runs", state.field(MindWidget::LAUNCHES_KPI));
            });
            let plot_h = if rows >= 3 { 66.0 } else { 44.0 };
            plot_box(ui, state, MindWidget::URGENCY_SERIES, PlotMark::Bar, plot_h);
            mind_activity_section(ui, "Minds Right Now", state, false);
            if rows >= 3 {
                kv_section(ui, "Recent Launches", state, MindWidget::RECENT_LAUNCHES);
            }
        }

        // Default 2x2 lives here! (Also 3x2, 2x3, 3x3, 2x4, 6x4)
        (cols, rows) => {
            hero_strip(ui, |ui| {
                badge(ui, state.field(MindWidget::BUSY_KPI), emerald());
                conditional_badge(ui, state, MindWidget::ALERT_BADGES, coral());
                flex_line(ui, state.field(MindWidget::HEARTBEAT_SUMMARY), TextToken::Placeholder);
            });
            kpi_strip(ui, |ui| {
                kpi_tile(ui, "Busy", state.field(MindWidget::BUSY_KPI));
                kpi_tile(ui, "Released", state.field(MindWidget::RELEASED_KPI));
                kpi_tile(ui, "Launches", state.field(MindWidget::LAUNCHES_KPI));
                kpi_tile(ui, "Huginn", state.field(MindWidget::HUGINN_KPI));
            });
            plot_box(
                ui,
                state,
                MindWidget::URGENCY_SERIES,
                PlotMark::Bar,
                chart_height_for_deck(rows),
            );
            split_row(ui, true, |ui| {
                pane(ui, |ui| {
                    mind_activity_section(ui, "Minds Live Activity", state, cols >= 3 || rows >= 3);
                });
                pane(ui, |ui| {
                    kv_section(ui, "Recent Launches", state, MindWidget::RECENT_LAUNCHES);
                    single_line(ui, state.field(MindWidget::QDRANT_SUMMARY), TextToken::Placeholder);
                    if cols == 2 {
                        status_section(ui, "Units", state, MindWidget::UNITS, slate(), false);
                    }
                });
                if cols >= 3 {
                    pane(ui, |ui| {
                        status_section(ui, "Systemd Units", state, MindWidget::UNITS, slate(), true);
                    });
                }
            });
        }
    }
}

// ---------------------------------------------------------------------------
// 5. Game Lobbies (Bespoke per [W x H])
// ---------------------------------------------------------------------------

fn build_games_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<GamesWidget>, span: CardSpan) {
    match (span.cols(), span.rows()) {
        // Default 1x1 lives here!
        (1, 1) => {
            hero_strip(ui, |ui| {
                badge(ui, state.field(GamesWidget::STATUS), emerald());
                conditional_badge(ui, state, GamesWidget::INCIDENT_BADGES, amber());
                flex_line(ui, state.field(GamesWidget::PLAYERS_KPI), TextToken::Text);
            });
            plot_box(ui, state, GamesWidget::PLAYER_SERIES, PlotMark::Area, 38.0);
            hero_strip(ui, |ui| {
                single_line(ui, state.field(GamesWidget::LOBBIES_KPI), TextToken::Body);
                single_line(ui, "·", TextToken::Placeholder);
                single_line(ui, state.field(GamesWidget::AVG_PING_KPI), TextToken::Text);
                flex_line(ui, state.field(GamesWidget::SERVICES_KPI), TextToken::Placeholder);
            });
            single_line(ui, state.field(GamesWidget::INCIDENTS_SUMMARY), TextToken::Placeholder);
        }

        (cols, 1) => {
            split_row(ui, true, |ui| {
                pane(ui, |ui| {
                    hero_strip(ui, |ui| {
                        badge(ui, state.field(GamesWidget::STATUS), emerald());
                        conditional_badge(ui, state, GamesWidget::INCIDENT_BADGES, amber());
                        flex_line(ui, state.field(GamesWidget::HEADLINE), TextToken::Text);
                    });
                    plot_box(ui, state, GamesWidget::PLAYER_SERIES, PlotMark::Area, 50.0);
                    single_line(ui, state.field(GamesWidget::INCIDENTS_SUMMARY), TextToken::Placeholder);
                });
                pane(ui, |ui| {
                    lobby_section(ui, "Active Lobbies", state, false);
                });
                if cols >= 3 {
                    pane(ui, |ui| {
                        status_section(ui, "Game Services", state, GamesWidget::SERVICES, emerald(), false);
                    });
                }
            });
        }

        (1, rows) => {
            hero_strip(ui, |ui| {
                badge(ui, state.field(GamesWidget::STATUS), emerald());
                conditional_badge(ui, state, GamesWidget::INCIDENT_BADGES, amber());
            });
            kpi_strip(ui, |ui| {
                kpi_tile(ui, "Players", state.field(GamesWidget::PLAYERS_KPI));
                kpi_tile(ui, "Ping", state.field(GamesWidget::AVG_PING_KPI));
            });
            let plot_h = if rows >= 3 { 72.0 } else { 48.0 };
            plot_box(ui, state, GamesWidget::PLAYER_SERIES, PlotMark::Area, plot_h);
            lobby_section(ui, "Active Lobbies", state, false);
            if rows >= 3 {
                status_section(ui, "Game Services", state, GamesWidget::SERVICES, emerald(), false);
            }
        }

        (cols, rows) => {
            hero_strip(ui, |ui| {
                badge(ui, state.field(GamesWidget::STATUS), emerald());
                conditional_badge(ui, state, GamesWidget::INCIDENT_BADGES, amber());
                flex_line(ui, state.field(GamesWidget::INCIDENTS_SUMMARY), TextToken::Placeholder);
            });
            kpi_strip(ui, |ui| {
                kpi_tile(ui, "Players", state.field(GamesWidget::PLAYERS_KPI));
                kpi_tile(ui, "Lobbies", state.field(GamesWidget::LOBBIES_KPI));
                kpi_tile(ui, "Avg Ping", state.field(GamesWidget::AVG_PING_KPI));
                kpi_tile(ui, "Services", state.field(GamesWidget::SERVICES_KPI));
            });
            plot_box(
                ui,
                state,
                GamesWidget::PLAYER_SERIES,
                PlotMark::Area,
                chart_height_for_deck(rows),
            );
            split_row(ui, true, |ui| {
                pane(ui, |ui| {
                    lobby_section(ui, "Active Lobbies", state, true);
                });
                pane(ui, |ui| {
                    status_section(
                        ui,
                        "Game Services",
                        state,
                        GamesWidget::SERVICES,
                        emerald(),
                        cols >= 3,
                    );
                });
                if cols >= 3 {
                    pane(ui, |ui| {
                        single_line(ui, "Incidents & Notes", TextToken::Placeholder);
                        single_line(ui, state.field(GamesWidget::INCIDENTS_SUMMARY), TextToken::Body);
                        single_line(ui, state.field(GamesWidget::HEADLINE), TextToken::Placeholder);
                    });
                }
            });
        }
    }
}

// ---------------------------------------------------------------------------
// 6. Host & Services (Bespoke per [W x H])
// ---------------------------------------------------------------------------

fn build_host_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<HostWidget>, span: CardSpan) {
    match (span.cols(), span.rows()) {
        // Default 1x1 lives here!
        (1, 1) => {
            hero_strip(ui, |ui| {
                badge(ui, state.field(HostWidget::STATUS), emerald());
                conditional_badge(ui, state, HostWidget::FAILED_BADGES, coral());
                flex_line(ui, state.field(HostWidget::HOSTNAME), TextToken::Text);
            });
            plot_box(ui, state, HostWidget::LOAD_SERIES, PlotMark::Line, 38.0);
            hero_strip(ui, |ui| {
                single_line(ui, "RAM", TextToken::Placeholder);
                single_line(ui, state.field(HostWidget::RAM_BAR), TextToken::Text);
                flex_line(ui, state.field(HostWidget::RAM_KPI), TextToken::Placeholder);
            });
            hero_strip(ui, |ui| {
                single_line(ui, "Disk", TextToken::Placeholder);
                single_line(ui, state.field(HostWidget::DISK_BAR), TextToken::Text);
                flex_line(ui, state.field(HostWidget::UPTIME_KPI), TextToken::Placeholder);
            });
        }

        (cols, 1) => {
            split_row(ui, true, |ui| {
                pane(ui, |ui| {
                    hero_strip(ui, |ui| {
                        badge(ui, state.field(HostWidget::STATUS), emerald());
                        conditional_badge(ui, state, HostWidget::FAILED_BADGES, coral());
                        flex_line(ui, state.field(HostWidget::HOSTNAME), TextToken::Text);
                    });
                    plot_box(ui, state, HostWidget::LOAD_SERIES, PlotMark::Line, 50.0);
                    hero_strip(ui, |ui| {
                        single_line(ui, "Load:", TextToken::Placeholder);
                        flex_line(ui, state.field(HostWidget::LOAD_KPI), TextToken::Body);
                    });
                });
                pane(ui, |ui| {
                    status_section(ui, "Failed Units", state, HostWidget::FAILED_UNITS, coral(), false);
                    status_section(ui, "Collectors", state, HostWidget::COLLECTORS, slate(), false);
                });
                if cols >= 3 {
                    pane(ui, |ui| {
                        single_line(ui, "Resource Gauges", TextToken::Placeholder);
                        hero_strip(ui, |ui| {
                            single_line(ui, "RAM", TextToken::Placeholder);
                            flex_line(ui, state.field(HostWidget::RAM_BAR), TextToken::Text);
                        });
                        hero_strip(ui, |ui| {
                            single_line(ui, "Disk", TextToken::Placeholder);
                            flex_line(ui, state.field(HostWidget::DISK_BAR), TextToken::Text);
                        });
                        hero_strip(ui, |ui| {
                            single_line(ui, "Uptime", TextToken::Placeholder);
                            flex_line(ui, state.field(HostWidget::UPTIME_KPI), TextToken::Body);
                        });
                    });
                }
            });
        }

        (1, rows) => {
            hero_strip(ui, |ui| {
                badge(ui, state.field(HostWidget::STATUS), emerald());
                conditional_badge(ui, state, HostWidget::FAILED_BADGES, coral());
            });
            kpi_strip(ui, |ui| {
                kpi_tile(ui, "Load", state.field(HostWidget::LOAD_KPI));
                kpi_tile(ui, "Up", state.field(HostWidget::UPTIME_KPI));
            });
            let plot_h = if rows >= 3 { 72.0 } else { 48.0 };
            plot_box(ui, state, HostWidget::LOAD_SERIES, PlotMark::Line, plot_h);
            hero_strip(ui, |ui| {
                single_line(ui, "RAM", TextToken::Placeholder);
                flex_line(ui, state.field(HostWidget::RAM_BAR), TextToken::Text);
            });
            hero_strip(ui, |ui| {
                single_line(ui, "Disk", TextToken::Placeholder);
                flex_line(ui, state.field(HostWidget::DISK_BAR), TextToken::Text);
            });
            status_section(ui, "Failed Units", state, HostWidget::FAILED_UNITS, coral(), false);
            if rows >= 3 {
                status_section(ui, "Collectors", state, HostWidget::COLLECTORS, slate(), false);
            }
        }

        (cols, rows) => {
            hero_strip(ui, |ui| {
                badge(ui, state.field(HostWidget::STATUS), emerald());
                conditional_badge(ui, state, HostWidget::FAILED_BADGES, coral());
                flex_line(ui, state.field(HostWidget::HOSTNAME), TextToken::Text);
            });
            kpi_strip(ui, |ui| {
                kpi_tile(ui, "Load (1/5/15m)", state.field(HostWidget::LOAD_KPI));
                kpi_tile(ui, "RAM", state.field(HostWidget::RAM_KPI));
                kpi_tile(ui, "Disk /", state.field(HostWidget::DISK_KPI));
                kpi_tile(ui, "Uptime", state.field(HostWidget::UPTIME_KPI));
                if cols >= 3 {
                    kpi_tile(ui, "Failed Units", state.field(HostWidget::FAILED_KPI));
                }
            });
            plot_box(
                ui,
                state,
                HostWidget::LOAD_SERIES,
                PlotMark::Line,
                chart_height_for_deck(rows),
            );
            split_row(ui, true, |ui| {
                pane(ui, |ui| {
                    single_line(ui, "Resource Gauges", TextToken::Placeholder);
                    hero_strip(ui, |ui| {
                        single_line(ui, "RAM ", TextToken::Placeholder);
                        single_line(ui, state.field(HostWidget::RAM_BAR), TextToken::Text);
                        flex_line(ui, state.field(HostWidget::RAM_KPI), TextToken::Placeholder);
                    });
                    hero_strip(ui, |ui| {
                        single_line(ui, "Disk", TextToken::Placeholder);
                        single_line(ui, state.field(HostWidget::DISK_BAR), TextToken::Text);
                        flex_line(ui, state.field(HostWidget::DISK_KPI), TextToken::Placeholder);
                    });
                    status_section(
                        ui,
                        "Failed Systemd Units",
                        state,
                        HostWidget::FAILED_UNITS,
                        coral(),
                        true,
                    );
                });
                pane(ui, |ui| {
                    status_section(
                        ui,
                        "Collectors",
                        state,
                        HostWidget::COLLECTORS,
                        slate(),
                        cols >= 3,
                    );
                });
                if cols >= 3 {
                    pane(ui, |ui| {
                        single_line(ui, "Host Summary", TextToken::Placeholder);
                        single_line(ui, state.field(HostWidget::HEADLINE), TextToken::Body);
                        single_line(ui, state.field(HostWidget::FAILED_KPI), TextToken::Placeholder);
                    });
                }
            });
        }
    }
}
