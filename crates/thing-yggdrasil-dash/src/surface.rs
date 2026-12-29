//! Declarative Thing 2 bento dashboard surface built purely via `thing_contract::authoring`.
//!
//! Features translucent dark glass cards over a transparent root canvas (for Cut 1's frameless
//! desktop window) and one hand-crafted canonical layout per widget packing hole-free into a
//! `5×3` bento grid at `1280×760` (`Traffic 2×2`, `Mind 2×2`, `Origins 1×2`, `Forge 2×1`,
//! `Games 2×1`, `Host 1×1`), with dense Tetris responsive reflow on narrower viewports.

use thing_contract::authoring::{
    ColorToken, FieldRef, IntoTextSource, ProviderSurface, Reply, StateHandle, TextToken,
    TreeScope, Ui, edges, edges_xy, fr, pct, px, rgba, size2,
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

fn service_chip_paint() -> Paint {
    Paint {
        background: Some(rgba(32, 38, 58, 225)),
        border: Some(Border {
            color: rgba(88, 102, 140, 120),
            width: 1.0,
        }),
        radius: 4.0,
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
                        grid_auto_fill_min: px(236.0),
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
                            let span = widget_id.canonical_span();
                            match widget_id {
                                WidgetId::Traffic => build_glass_card(
                                    ui,
                                    widget_id,
                                    span,
                                    |ui| {
                                        conditional_badge(
                                            ui,
                                            &traffic,
                                            TrafficWidget::SPIKE_BADGES,
                                            amber(),
                                        );
                                    },
                                    |ui| build_traffic_body(ui, &traffic),
                                ),
                                WidgetId::Mind => build_glass_card(
                                    ui,
                                    widget_id,
                                    span,
                                    |ui| {
                                        conditional_badge(
                                            ui,
                                            &mind,
                                            MindWidget::ALERT_BADGES,
                                            coral(),
                                        );
                                    },
                                    |ui| build_mind_body(ui, &mind),
                                ),
                                WidgetId::Origins => build_glass_card(
                                    ui,
                                    widget_id,
                                    span,
                                    |_| {},
                                    |ui| build_origins_body(ui, &origins),
                                ),
                                WidgetId::Forge => build_glass_card(
                                    ui,
                                    widget_id,
                                    span,
                                    |ui| {
                                        conditional_badge(
                                            ui,
                                            &forge,
                                            ForgeWidget::SCRAPER_BADGES,
                                            amber(),
                                        );
                                    },
                                    |ui| build_forge_body(ui, &forge),
                                ),
                                WidgetId::Games => build_glass_card(
                                    ui,
                                    widget_id,
                                    span,
                                    |ui| {
                                        conditional_badge(
                                            ui,
                                            &games,
                                            GamesWidget::INCIDENT_BADGES,
                                            amber(),
                                        );
                                    },
                                    |ui| build_games_body(ui, &games),
                                ),
                                WidgetId::Host => build_glass_card(
                                    ui,
                                    widget_id,
                                    span,
                                    |_| {},
                                    |ui| build_host_body(ui, &host),
                                ),
                            }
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
    header_pill: impl FnOnce(&mut Ui<'_, DashCtx>),
    body: impl FnOnce(&mut Ui<'_, DashCtx>),
) {
    ui.column_styled(
        BoxStyle {
            padding: edges(px(10.0)),
            gap: size2(px(0.0), px(4.0)),
            overflow: Overflow::Clip,
            ..BoxStyle::default()
        }
        .span(span.cols(), span.rows()),
        glass_surface(),
        |ui| {
            build_card_header(ui, widget_id, span, header_pill);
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
}

fn build_header(ui: &mut Ui<'_, DashCtx>, meta: &StateHandle<DashboardMeta>) {
    ui.row_styled(
        BoxStyle {
            wrap: Wrap::Wrap,
            gap: size2(px(6.0), px(4.0)),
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
                            gap: size2(px(4.0), px(0.0)),
                            padding: edges_xy(px(5.0), px(1.0)),
                            align_items: ItemAlign::Center,
                            shrink: 0.0,
                            overflow: Overflow::Clip,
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

fn build_card_header(
    ui: &mut Ui<'_, DashCtx>,
    id: WidgetId,
    span: CardSpan,
    header_pill: impl FnOnce(&mut Ui<'_, DashCtx>),
) {
    let title_token = if span.cols() == 1 {
        TextToken::Body
    } else {
        TextToken::Title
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
                    single_line(ui, id.title(), title_token);
                    header_pill(ui);
                },
            );
            ui.button("Hide", move |ctx| {
                if ctx.layout.hide(id) {
                    ctx.needs_rebuild = true;
                }
                Reply::ok()
            });
        },
    );
}

// ---------------------------------------------------------------------------
// Shared Glass Primitives (Strict shrink: 0.0 + Overflow::Clip hygiene)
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
            background: Some(bg),
            border: None,
            radius: 5.0,
        },
        |ui| {
            ui.text_styled(text, TextToken::Text, false, one_line(), false);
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
            background: Some(bg),
            border: None,
            radius: 4.0,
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
        tight_badge(ui, item.field(BadgeRow::TEXT), bg.clone());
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
            padding: edges_xy(px(8.0), px(4.0)),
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

fn compact_kpi_tile(ui: &mut Ui<'_, DashCtx>, label: &'static str, value: impl IntoTextSource) {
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
            single_line(ui, heading, TextToken::Placeholder);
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
// 1. Website Traffic (Canonical 2×2 — ~492×430 px)
// ---------------------------------------------------------------------------

fn build_traffic_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<TrafficWidget>) {
    kpi_strip(ui, |ui| {
        kpi_tile(ui, "Rate", state.field(TrafficWidget::CURRENT_RPM_KPI));
        kpi_tile(ui, "Peak", state.field(TrafficWidget::PEAK_RPM_KPI));
        kpi_tile(ui, "Humans", state.field(TrafficWidget::HUMAN_PCT_KPI));
        kpi_tile(ui, "Unique IPs", state.field(TrafficWidget::UNIQUE_IPS_KPI));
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
            plot_box(ui, state, TrafficWidget::RPM_SERIES, PlotMark::Area, 76.0);
            single_line(ui, state.field(TrafficWidget::STATUS_SUMMARY), TextToken::Placeholder);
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
// 2. Face & Mind Activity (Canonical 2×2 — ~492×430 px)
// ---------------------------------------------------------------------------

fn build_mind_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<MindWidget>) {
    kpi_strip(ui, |ui| {
        kpi_tile(ui, "Busy", state.field(MindWidget::BUSY_KPI));
        kpi_tile(ui, "Released", state.field(MindWidget::RELEASED_KPI));
        kpi_tile(ui, "Launches", state.field(MindWidget::LAUNCHES_KPI));
        kpi_tile(ui, "Huginn", state.field(MindWidget::HUGINN_KPI));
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
            plot_box(ui, state, MindWidget::URGENCY_SERIES, PlotMark::Bar, 44.0);
            hero_strip(ui, |ui| {
                flex_line(ui, state.field(MindWidget::HEARTBEAT_SUMMARY), TextToken::Placeholder);
                single_line(ui, state.field(MindWidget::QDRANT_SUMMARY), TextToken::Placeholder);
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
                    single_line(ui, "Resident Minds", TextToken::Placeholder);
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
                                    single_line(ui, item.field(MindActivityRow::NAME), TextToken::Body);
                                    tight_badge(ui, item.field(MindActivityRow::STATE), slate());
                                    flex_line(
                                        ui,
                                        item.field(MindActivityRow::ACTIVITY),
                                        TextToken::Text,
                                    );
                                    single_line(
                                        ui,
                                        item.field(MindActivityRow::TIMING),
                                        TextToken::Placeholder,
                                    );
                                },
                            );
                        },
                    );
                },
            );
        });
        weighted_pane(ui, 1.0, |ui| {
            tight_kv_section(ui, "Recent Launches", state, MindWidget::RECENT_LAUNCHES);
            tight_status_section(ui, "Systemd Units", state, MindWidget::UNITS, slate());
        });
    });
}

// ---------------------------------------------------------------------------
// 3. Traffic Origins (Canonical 1×2 — ~241×430 px)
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
                single_line(ui, state.field(OriginsWidget::UNIQUE_ORIGINS_KPI), TextToken::Text);
            });
            hero_strip(ui, |ui| {
                single_line(ui, "Cloud", TextToken::Placeholder);
                single_line(ui, state.field(OriginsWidget::CLOUD_SHARE_KPI), TextToken::Text);
            });
            plot_box(ui, state, OriginsWidget::COUNTRY_SERIES, PlotMark::Bar, 42.0);
            tight_kv_section(ui, "Countries", state, OriginsWidget::COUNTRIES);
            tight_kv_section(ui, "Referers", state, OriginsWidget::REFERERS);
            tight_kv_section(ui, "Top ASNs", state, OriginsWidget::ASNS);
        },
    );
}

// ---------------------------------------------------------------------------
// 4. Forge Traffic (Canonical 2×1 — ~492×210 px)
// ---------------------------------------------------------------------------

fn build_forge_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<ForgeWidget>) {
    split_row(ui, |ui| {
        weighted_pane(ui, 1.0, |ui| {
            hero_strip(ui, |ui| {
                tight_badge(ui, state.field(ForgeWidget::STATUS), slate());
                single_line(ui, state.field(ForgeWidget::RPM_KPI), TextToken::Text);
            });
            plot_box(ui, state, ForgeWidget::RPM_SERIES, PlotMark::Area, 52.0);
            hero_strip(ui, |ui| {
                single_line(ui, "Scrapers", TextToken::Placeholder);
                single_line(ui, state.field(ForgeWidget::SCRAPER_PCT_KPI), TextToken::Text);
                single_line(ui, "·", TextToken::Placeholder);
                single_line(ui, state.field(ForgeWidget::GIT_OPS_KPI), TextToken::Placeholder);
            });
            hero_strip(ui, |ui| {
                flex_line(ui, state.field(ForgeWidget::WEB_API_KPI), TextToken::Placeholder);
            });
        });
        weighted_pane(ui, 1.05, |ui| {
            tight_kv_section(ui, "Top Repos", state, ForgeWidget::TOP_REPOS);
            hero_strip(ui, |ui| {
                single_line(ui, "Runner", TextToken::Placeholder);
                tight_badge(ui, state.field(ForgeWidget::RUNNER_KPI), slate());
            });
        });
    });
}

// ---------------------------------------------------------------------------
// 5. Game Lobbies (Canonical 2×1 — ~492×210 px)
// ---------------------------------------------------------------------------

fn build_games_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<GamesWidget>) {
    split_row(ui, |ui| {
        weighted_pane(ui, 0.95, |ui| {
            kpi_strip(ui, |ui| {
                compact_kpi_tile(ui, "Players", state.field(GamesWidget::PLAYERS_KPI));
                compact_kpi_tile(ui, "Ping", state.field(GamesWidget::AVG_PING_KPI));
            });
            plot_box(ui, state, GamesWidget::PLAYER_SERIES, PlotMark::Area, 64.0);
            hero_strip(ui, |ui| {
                single_line(ui, state.field(GamesWidget::SERVICES_KPI), TextToken::Text);
                flex_line(ui, state.field(GamesWidget::INCIDENTS_SUMMARY), TextToken::Placeholder);
            });
        });
        weighted_pane(ui, 1.05, |ui| {
            ui.column_styled(
                BoxStyle {
                    gap: size2(px(0.0), px(2.0)),
                    shrink: 0.0,
                    overflow: Overflow::Clip,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    single_line(ui, "Active Lobbies", TextToken::Placeholder);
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
                                            flex_line(
                                                ui,
                                                item.field(GameServerRow::NAME),
                                                TextToken::Body,
                                            );
                                            single_line(
                                                ui,
                                                item.field(GameServerRow::PING),
                                                TextToken::Placeholder,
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
                                            single_line(
                                                ui,
                                                item.field(GameServerRow::CAPACITY_BAR),
                                                TextToken::Text,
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
                    gap: size2(px(4.0), px(3.0)),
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
                                    gap: size2(px(4.0), px(0.0)),
                                    padding: edges_xy(px(5.0), px(1.0)),
                                    align_items: ItemAlign::Center,
                                    justify_content: ContentAlign::SpaceBetween,
                                    shrink: 0.0,
                                    overflow: Overflow::Clip,
                                    ..BoxStyle::default()
                                },
                                service_chip_paint(),
                                |ui| {
                                    flex_line(ui, item.field(StatusRow::NAME), TextToken::Text);
                                    single_line(
                                        ui,
                                        item.field(StatusRow::STATUS),
                                        TextToken::Placeholder,
                                    );
                                },
                            );
                        },
                    );
                },
            );
        });
    });
}

// ---------------------------------------------------------------------------
// 6. Host & Services (Canonical 1×1 — ~241×210 px)
// ---------------------------------------------------------------------------

fn build_host_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<HostWidget>) {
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
                tight_badge(ui, state.field(HostWidget::STATUS), slate());
                flex_line(ui, state.field(HostWidget::HOSTNAME), TextToken::Text);
                single_line(ui, state.field(HostWidget::UPTIME_KPI), TextToken::Placeholder);
            });
            hero_strip(ui, |ui| {
                single_line(ui, "Load", TextToken::Placeholder);
                flex_line(ui, state.field(HostWidget::LOAD_KPI), TextToken::Text);
            });
            hero_strip(ui, |ui| {
                single_line(ui, "RAM", TextToken::Placeholder);
                single_line(ui, state.field(HostWidget::RAM_BAR), TextToken::Text);
                single_line(ui, "·", TextToken::Placeholder);
                single_line(ui, "Disk", TextToken::Placeholder);
                flex_line(ui, state.field(HostWidget::DISK_BAR), TextToken::Text);
            });
            plot_box(ui, state, HostWidget::LOAD_SERIES, PlotMark::Line, 42.0);
            hero_strip(ui, |ui| {
                conditional_badge(ui, state, HostWidget::FAILED_BADGES, coral());
                flex_line(ui, state.field(HostWidget::FAILED_KPI), TextToken::Placeholder);
            });
        },
    );
}
