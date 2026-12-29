//! Declarative Thing 2 bento dashboard surface built purely via `thing_contract::authoring`.
//!
//! Uses only `Theme::std()` tokens (`Title`, `Body`, `Text`, `Placeholder`, `ControlFill`,
//! `ControlBorder`) and `rgba()` status badges. Never computes expressions in the surface.

use thing_contract::authoring::{
    ColorToken, FieldRef, ProviderSurface, Reply, StateHandle, TextToken, Ui, edges, edges_xy,
    pct, px, rgba, size2,
};
use thing_contract::{
    Border, BoxStyle, ContentAlign, Count, ItemAlign, Overflow, Paint, PlotMark, ProviderId,
    Segment, Version, Wrap,
};

use crate::model::{
    DashboardMeta, ForgeWidget, GameServerRow, GamesWidget, HiddenWidgetRow, HostWidget,
    KEY_FORGE, KEY_GAMES, KEY_HOST, KEY_META, KEY_MIND, KEY_ORIGINS, KEY_TRAFFIC, KVRow,
    LayoutState, MindWidget, OriginsWidget, StatusRow, TimeWindow, TrafficWidget, WidgetId,
};
use crate::{PROVIDER_ID, SURFACE_LABEL};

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
                        grid_auto_rows: px(212.0),
                        gap: size2(px(10.0), px(10.0)),
                        grow: 1.0,
                        ..BoxStyle::default()
                    },
                    Paint::default(),
                    |ui| {
                        for widget_id in WidgetId::ALL {
                            if !layout.is_visible(widget_id) {
                                continue;
                            }
                            let span = layout.span(widget_id);
                            ui.card_span(span.cols(), span.rows(), |ui| {
                                build_card_header(ui, widget_id, span.label());
                                ui.column_styled(
                                    BoxStyle {
                                        overflow: Overflow::Clip,
                                        grow: 1.0,
                                        gap: size2(px(0.0), px(3.0)),
                                        ..BoxStyle::default()
                                    },
                                    Paint::default(),
                                    |ui| match widget_id {
                                        WidgetId::Traffic => build_traffic_body(ui, &traffic),
                                        WidgetId::Origins => build_origins_body(ui, &origins),
                                        WidgetId::Forge => build_forge_body(ui, &forge),
                                        WidgetId::Games => build_games_body(ui, &games),
                                        WidgetId::Mind => build_mind_body(ui, &mind),
                                        WidgetId::Host => build_host_body(ui, &host),
                                    },
                                );
                            });
                        }
                    },
                );
            },
        );
    })
}

fn build_header(
    ui: &mut Ui<'_, DashCtx>,
    meta: &StateHandle<DashboardMeta>,
) {
    ui.row_styled(
        BoxStyle {
            wrap: Wrap::Wrap,
            gap: size2(px(8.0), px(6.0)),
            padding: edges_xy(px(8.0), px(6.0)),
            align_items: ItemAlign::Center,
            shrink: 0.0,
            ..BoxStyle::default()
        },
        Paint {
            background: Some(ColorToken::Surface.into_color_ref()),
            border: Some(Border {
                color: ColorToken::ControlBorder.into_color_ref(),
                width: 1.0,
            }),
            radius: 4.0,
        },
        |ui| {
            ui.title("Yggdrasil");
            badge(ui, meta.field(DashboardMeta::MODE_LABEL), rgba(46, 125, 91, 255));
            ui.text(meta.field(DashboardMeta::WINDOW_LABEL));

            window_button(ui, "5m", TimeWindow::M5);
            window_button(ui, "1h", TimeWindow::H1);
            window_button(ui, "24h", TimeWindow::H24);

            ui.text(meta.field(DashboardMeta::OBSERVED_AT_S).timestamp());
            ui.text_styled(
                meta.field(DashboardMeta::SUMMARY),
                TextToken::Placeholder,
                true,
                None,
                false,
            );

            ui.repeat(
                meta.collection(DashboardMeta::HIDDEN_WIDGETS),
                HiddenWidgetRow::KEY,
                |ui, item| {
                    ui.row_styled(
                        BoxStyle {
                            gap: size2(px(6.0), px(0.0)),
                            padding: edges_xy(px(6.0), px(2.0)),
                            align_items: ItemAlign::Center,
                            ..BoxStyle::default()
                        },
                        Paint {
                            background: Some(ColorToken::ControlFill.into_color_ref()),
                            border: Some(Border {
                                color: ColorToken::ControlBorder.into_color_ref(),
                                width: 1.0,
                            }),
                            radius: 4.0,
                        },
                        |ui| {
                            ui.text_styled(
                                item.field(HiddenWidgetRow::TITLE),
                                TextToken::Text,
                                false,
                                None,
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

fn build_card_header(ui: &mut Ui<'_, DashCtx>, id: WidgetId, span_label: &'static str) {
    ui.row_styled(
        BoxStyle {
            wrap: Wrap::Wrap,
            gap: size2(px(6.0), px(4.0)),
            align_items: ItemAlign::Center,
            justify_content: ContentAlign::SpaceBetween,
            shrink: 0.0,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            ui.title(id.title());
            ui.row_styled(
                BoxStyle {
                    gap: size2(px(6.0), px(0.0)),
                    align_items: ItemAlign::Center,
                    ..BoxStyle::default()
                },
                Paint::default(),
                |ui| {
                    ui.button(format!("Size {span_label}"), move |ctx| {
                        ctx.layout.cycle_span(id);
                        ctx.needs_rebuild = true;
                        Reply::ok()
                    });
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

fn badge<S: thing_contract::authoring::TreeScope>(
    ui: &mut Ui<'_, DashCtx, S>,
    text: impl thing_contract::authoring::IntoTextSource,
    bg: thing_contract::ColorRef,
) {
    ui.row_styled(
        BoxStyle {
            padding: edges_xy(px(6.0), px(2.0)),
            align_items: ItemAlign::Center,
            shrink: 0.0,
            ..BoxStyle::default()
        },
        Paint {
            background: Some(bg),
            border: None,
            radius: 4.0,
        },
        |ui| {
            ui.text_styled(text, TextToken::Text, false, None, false);
        },
    );
}

fn no_shrink_text(
    ui: &mut Ui<'_, DashCtx>,
    content: impl thing_contract::authoring::IntoTextSource,
    style: TextToken,
    wrap: bool,
    max_lines: Option<Count>,
) {
    ui.column_styled(
        BoxStyle {
            shrink: 0.0,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            ui.text_styled(content, style, wrap, max_lines, false);
        },
    );
}

fn plot_box<Doc: thing_contract::DatabaseEntry>(
    ui: &mut Ui<'_, DashCtx>,
    state: &StateHandle<Doc>,
    field: FieldRef<Doc, Vec<f64>>,
    mark: PlotMark,
) {
    ui.column_styled(
        BoxStyle {
            size: size2(pct(100.0), px(46.0)),
            overflow: Overflow::Clip,
            shrink: 0.0,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            ui.plot(state.field(field), mark);
        },
    );
}

fn kv_section<Doc: thing_contract::DatabaseEntry>(
    ui: &mut Ui<'_, DashCtx>,
    heading: &'static str,
    state: &StateHandle<Doc>,
    field: FieldRef<Doc, Vec<KVRow>>,
) {
    no_shrink_text(ui, heading, TextToken::Placeholder, false, None);
    ui.repeat(state.collection(field), KVRow::KEY, |ui, item| {
        ui.row_styled(
            BoxStyle {
                gap: size2(px(8.0), px(0.0)),
                justify_content: ContentAlign::SpaceBetween,
                shrink: 0.0,
                ..BoxStyle::default()
            },
            Paint::default(),
            |ui| {
                ui.text(item.field(KVRow::LABEL));
                ui.text_styled(item.field(KVRow::VALUE), TextToken::Text, false, None, false);
            },
        );
    });
}

fn status_section<Doc: thing_contract::DatabaseEntry>(
    ui: &mut Ui<'_, DashCtx>,
    heading: &'static str,
    state: &StateHandle<Doc>,
    field: FieldRef<Doc, Vec<StatusRow>>,
) {
    no_shrink_text(ui, heading, TextToken::Placeholder, false, None);
    ui.repeat(state.collection(field), StatusRow::KEY, |ui, item| {
        ui.row_styled(
            BoxStyle {
                wrap: Wrap::Wrap,
                gap: size2(px(8.0), px(2.0)),
                align_items: ItemAlign::Center,
                shrink: 0.0,
                ..BoxStyle::default()
            },
            Paint::default(),
            |ui| {
                ui.text(item.field(StatusRow::NAME));
                badge(ui, item.field(StatusRow::STATUS), rgba(62, 74, 108, 255));
                ui.text_styled(
                    item.field(StatusRow::DETAIL),
                    TextToken::Placeholder,
                    true,
                    None,
                    false,
                );
            },
        );
    });
}

fn status_section_compact<Doc: thing_contract::DatabaseEntry>(
    ui: &mut Ui<'_, DashCtx>,
    heading: &'static str,
    state: &StateHandle<Doc>,
    field: FieldRef<Doc, Vec<StatusRow>>,
) {
    no_shrink_text(ui, heading, TextToken::Placeholder, false, None);
    ui.repeat(state.collection(field), StatusRow::KEY, |ui, item| {
        ui.row_styled(
            BoxStyle {
                gap: size2(px(8.0), px(0.0)),
                align_items: ItemAlign::Center,
                justify_content: ContentAlign::SpaceBetween,
                shrink: 0.0,
                ..BoxStyle::default()
            },
            Paint::default(),
            |ui| {
                ui.text(item.field(StatusRow::NAME));
                badge(ui, item.field(StatusRow::STATUS), rgba(62, 74, 108, 255));
            },
        );
    });
}

fn build_traffic_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<TrafficWidget>) {
    ui.row_styled(
        BoxStyle {
            wrap: Wrap::Wrap,
            gap: size2(px(6.0), px(4.0)),
            align_items: ItemAlign::Center,
            shrink: 0.0,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            badge(ui, state.field(TrafficWidget::STATUS), rgba(46, 125, 91, 255));
            ui.text(state.field(TrafficWidget::HEADLINE));
        },
    );
    no_shrink_text(
        ui,
        state.field(TrafficWidget::DETAIL),
        TextToken::Placeholder,
        true,
        None,
    );
    plot_box(ui, state, TrafficWidget::RPM_SERIES, PlotMark::Area);
    kv_section(ui, "Top Vhosts", state, TrafficWidget::VHOSTS);
}

fn build_origins_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<OriginsWidget>) {
    ui.row_styled(
        BoxStyle {
            wrap: Wrap::Wrap,
            gap: size2(px(6.0), px(4.0)),
            align_items: ItemAlign::Center,
            shrink: 0.0,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            badge(ui, state.field(OriginsWidget::GEOIP_STATUS), rgba(62, 74, 108, 255));
            ui.text(state.field(OriginsWidget::HEADLINE));
        },
    );
    kv_section(ui, "Countries", state, OriginsWidget::COUNTRIES);
    kv_section(ui, "ASNs", state, OriginsWidget::ASNS);
    kv_section(ui, "Referers", state, OriginsWidget::REFERERS);
}

fn build_forge_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<ForgeWidget>) {
    ui.row_styled(
        BoxStyle {
            wrap: Wrap::Wrap,
            gap: size2(px(6.0), px(4.0)),
            align_items: ItemAlign::Center,
            shrink: 0.0,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            badge(ui, state.field(ForgeWidget::STATUS), rgba(46, 125, 91, 255));
            ui.text(state.field(ForgeWidget::HEADLINE));
        },
    );
    plot_box(ui, state, ForgeWidget::RPM_SERIES, PlotMark::Area);
    kv_section(ui, "Top Forge Routes", state, ForgeWidget::ROUTES);
    status_section(ui, "Forgejo & Runner", state, ForgeWidget::CHECKS);
}

fn build_games_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<GamesWidget>) {
    ui.row_styled(
        BoxStyle {
            wrap: Wrap::Wrap,
            gap: size2(px(6.0), px(4.0)),
            align_items: ItemAlign::Center,
            shrink: 0.0,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            badge(ui, state.field(GamesWidget::STATUS), rgba(46, 125, 91, 255));
            ui.text(state.field(GamesWidget::HEADLINE));
        },
    );
    no_shrink_text(
        ui,
        state.field(GamesWidget::INCIDENTS_SUMMARY),
        TextToken::Placeholder,
        true,
        Count::new(2).ok(),
    );
    ui.repeat(state.collection(GamesWidget::LOBBIES), GameServerRow::KEY, |ui, item| {
        ui.column_styled(
            BoxStyle {
                gap: size2(px(0.0), px(1.0)),
                shrink: 0.0,
                ..BoxStyle::default()
            },
            Paint::default(),
            |ui| {
                ui.text_styled(
                    item.field(GameServerRow::NAME),
                    TextToken::Body,
                    false,
                    Count::new(1).ok(),
                    false,
                );
                ui.text_styled(
                    item.field(GameServerRow::SUMMARY),
                    TextToken::Text,
                    false,
                    Count::new(1).ok(),
                    false,
                );
            },
        );
    });
    status_section_compact(ui, "Game Services", state, GamesWidget::SERVICES);
}

fn build_mind_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<MindWidget>) {
    no_shrink_text(ui, state.field(MindWidget::HEADLINE), TextToken::Body, true, None);
    no_shrink_text(
        ui,
        state.field(MindWidget::HEARTBEAT_SUMMARY),
        TextToken::Text,
        true,
        None,
    );
    no_shrink_text(
        ui,
        state.field(MindWidget::QDRANT_SUMMARY),
        TextToken::Placeholder,
        true,
        None,
    );
    status_section(ui, "Minds, Face & Huginn", state, MindWidget::UNITS);
}

fn build_host_body(ui: &mut Ui<'_, DashCtx>, state: &StateHandle<HostWidget>) {
    ui.row_styled(
        BoxStyle {
            wrap: Wrap::Wrap,
            gap: size2(px(6.0), px(4.0)),
            align_items: ItemAlign::Center,
            shrink: 0.0,
            ..BoxStyle::default()
        },
        Paint::default(),
        |ui| {
            badge(ui, state.field(HostWidget::STATUS), rgba(46, 125, 91, 255));
            ui.text(state.field(HostWidget::HOSTNAME));
        },
    );
    no_shrink_text(ui, state.field(HostWidget::HEADLINE), TextToken::Body, true, None);
    status_section_compact(ui, "Collectors", state, HostWidget::COLLECTORS);
}
