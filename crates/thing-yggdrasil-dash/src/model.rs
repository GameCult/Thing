//! Typed provider state models, canonical `[W x H]` widget spans, and CultCache schemas for Yggdrasil.
//!
//! Every `DatabaseEntry` state record enforces `TYPE == SCHEMA_NAME` (`thing_contract::wire::encode_state`),
//! nested row structs derive `CultSlots + ThingFields` (`FieldStep::Index`), and all timestamps
//! are Unix seconds (`i64`) for `Format::Timestamp`. Zero dollar fields are ever represented.

use cultcache_rs::{CultSlots, DatabaseEntry};
use thing_contract::ThingFields;

pub const KEY_META: &str = "meta";
pub const KEY_TRAFFIC: &str = "traffic";
pub const KEY_ORIGINS: &str = "origins";
pub const KEY_FORGE: &str = "forge";
pub const KEY_GAMES: &str = "games";
pub const KEY_MIND: &str = "mind";
pub const KEY_HOST: &str = "host";
pub const KEY_INSPECTOR: &str = "yggdrasil:inspector";

/// Active tab inside the System Inspector modal overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum InspectorTab {
    Alerts,
    Incidents,
    Failed,
}

impl InspectorTab {
    pub const ALL: [Self; 3] = [Self::Alerts, Self::Incidents, Self::Failed];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Alerts => "alerts",
            Self::Incidents => "incidents",
            Self::Failed => "failed",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Alerts => "Mind & Face Alerts",
            Self::Incidents => "Idunn Operator Incidents",
            Self::Failed => "Failed Systemd Units",
        }
    }

    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::Alerts => "Active Mind unit failures and heartbeat alerts",
            Self::Incidents => "Structured idunn.operator_incident.v1 entries from incidents.cc",
            Self::Failed => "Full untruncated systemd unit state, exit reason, and timestamp",
        }
    }

    pub const fn empty_message(self) -> &'static str {
        match self {
            Self::Alerts => "All clear — no active Mind alerts",
            Self::Incidents => "All clear — no active operator incidents",
            Self::Failed => "All clear — no failed systemd units",
        }
    }
}

/// Closed dashboard time-window selector.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TimeWindow {
    M5,
    H1,
    H24,
}

/// Closed Forge Traffic filter mode (`Filtered` excludes nginx/Anubis stops; `Raw` shows all).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ForgeFilterMode {
    #[default]
    Filtered,
    Raw,
}

impl ForgeFilterMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Filtered => "Filtered",
            Self::Raw => "Raw",
        }
    }
}

impl TimeWindow {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::M5 => "5m",
            Self::H1 => "1h",
            Self::H24 => "24h",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::M5 => "Window: Last 5m",
            Self::H1 => "Window: Last 1h",
            Self::H24 => "Window: Last 24h",
        }
    }

    pub const fn seconds(self) -> i64 {
        match self {
            Self::M5 => 300,
            Self::H1 => 3_600,
            Self::H24 => 86_400,
        }
    }
}

/// Closed identifier for the six dashboard bento widgets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WidgetId {
    Traffic = 0,
    Origins = 1,
    Forge = 2,
    Games = 3,
    Mind = 4,
    Host = 5,
}

impl WidgetId {
    /// Ordered so dense Tetris packs a hole-free `5×3` layout at `1280×760`:
    /// - Rows 1–2 (`5×2`): `Traffic (2×2)` | `Mind (2×2)` | `Origins (1×2)`
    /// - Row 3    (`5×1`): `Forge (2×1)`   | `Games (2×1)` | `Host (1×1)`
    pub const ALL: [Self; 6] = [
        Self::Traffic,
        Self::Mind,
        Self::Origins,
        Self::Forge,
        Self::Games,
        Self::Host,
    ];

    /// Canonical fixed `(cols, rows)` bento span this widget's layout is designed for.
    pub const fn canonical_span(self) -> CardSpan {
        match self {
            Self::Traffic => CardSpan::S2X2,
            Self::Mind => CardSpan::S2X2,
            Self::Origins => CardSpan::S1X2,
            Self::Forge => CardSpan::S2X1,
            Self::Games => CardSpan::S2X1,
            Self::Host => CardSpan::S1X1,
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Traffic => "traffic",
            Self::Origins => "origins",
            Self::Forge => "forge",
            Self::Games => "games",
            Self::Mind => "mind",
            Self::Host => "host",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Traffic => "Website Traffic",
            Self::Origins => "Traffic Origins",
            Self::Forge => "Forge Traffic",
            Self::Games => "Game Lobbies",
            Self::Mind => "Face & Mind Activity",
            Self::Host => "Host & Services",
        }
    }

    pub const fn short_title(self) -> &'static str {
        match self {
            Self::Traffic => "Traffic",
            Self::Origins => "Origins",
            Self::Forge => "Forge",
            Self::Games => "Games",
            Self::Mind => "Minds",
            Self::Host => "Host",
        }
    }

    pub fn from_key(raw: &str) -> Option<Self> {
        match raw {
            "traffic" => Some(Self::Traffic),
            "origins" => Some(Self::Origins),
            "forge" => Some(Self::Forge),
            "games" => Some(Self::Games),
            "mind" => Some(Self::Mind),
            "host" => Some(Self::Host),
            _ => None,
        }
    }
}

/// Fixed canonical bento tile span (`cols × rows`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CardSpan {
    cols: u16,
    rows: u16,
}

impl CardSpan {
    pub const S1X1: Self = Self::new(1, 1);
    pub const S2X1: Self = Self::new(2, 1);
    pub const S1X2: Self = Self::new(1, 2);
    pub const S2X2: Self = Self::new(2, 2);

    pub const fn new(cols: u16, rows: u16) -> Self {
        Self {
            cols: if cols < 1 { 1 } else { cols },
            rows: if rows < 1 { 1 } else { rows },
        }
    }

    pub const fn cols(self) -> u16 {
        self.cols
    }

    pub const fn rows(self) -> u16 {
        self.rows
    }
}

/// Authoritative widget visibility state owned by `DashboardProvider`.
/// Each widget's span is fixed by `WidgetId::canonical_span`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayoutState {
    hidden: [bool; 6],
}

impl LayoutState {
    pub fn span(&self, id: WidgetId) -> CardSpan {
        id.canonical_span()
    }

    pub fn is_visible(&self, id: WidgetId) -> bool {
        !self.hidden[id as usize]
    }

    pub fn visible_count(&self) -> usize {
        self.hidden.iter().filter(|&&h| !h).count()
    }

    pub fn hide(&mut self, id: WidgetId) -> bool {
        let idx = id as usize;
        if self.hidden[idx] {
            return false;
        }
        self.hidden[idx] = true;
        true
    }

    pub fn show(&mut self, id: WidgetId) -> bool {
        let idx = id as usize;
        if !self.hidden[idx] {
            return false;
        }
        self.hidden[idx] = false;
        true
    }

    pub fn hidden_rows(&self) -> Vec<HiddenWidgetRow> {
        WidgetId::ALL
            .into_iter()
            .filter(|&id| !self.is_visible(id))
            .map(|id| HiddenWidgetRow {
                key: id.key().to_string(),
                title: id.short_title().to_string(),
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Nested CultSlots + ThingFields row types
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, CultSlots, ThingFields)]
#[thing(no_inspect)]
pub struct KVRow {
    #[cultcache(key = 0)]
    pub key: String,
    #[cultcache(key = 1)]
    pub label: String,
    #[cultcache(key = 2)]
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, CultSlots, ThingFields)]
#[thing(no_inspect)]
pub struct StatusRow {
    #[cultcache(key = 0)]
    pub key: String,
    #[cultcache(key = 1)]
    pub name: String,
    #[cultcache(key = 2)]
    pub status: String,
    #[cultcache(key = 3)]
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, CultSlots, ThingFields)]
#[thing(no_inspect)]
pub struct GameServerRow {
    #[cultcache(key = 0)]
    pub key: String,
    #[cultcache(key = 1)]
    pub name: String,
    #[cultcache(key = 2)]
    pub capacity_bar: String,
    #[cultcache(key = 3)]
    pub detail: String,
    #[cultcache(key = 4)]
    pub ping: String,
}

#[derive(Clone, Debug, PartialEq, CultSlots, ThingFields)]
#[thing(no_inspect)]
pub struct MindActivityRow {
    #[cultcache(key = 0)]
    pub key: String,
    #[cultcache(key = 1)]
    pub name: String,
    #[cultcache(key = 2)]
    pub state: String,
    #[cultcache(key = 3)]
    pub activity: String,
    #[cultcache(key = 4)]
    pub timing: String,
}

#[derive(Clone, Debug, PartialEq, CultSlots, ThingFields)]
#[thing(no_inspect)]
pub struct BadgeRow {
    #[cultcache(key = 0)]
    pub key: String,
    #[cultcache(key = 1)]
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, CultSlots, ThingFields)]
#[thing(no_inspect)]
pub struct HiddenWidgetRow {
    #[cultcache(key = 0)]
    pub key: String,
    #[cultcache(key = 1)]
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq, CultSlots, ThingFields)]
#[thing(no_inspect)]
pub struct InspectorItemRow {
    #[cultcache(key = 0)]
    pub key: String,
    #[cultcache(key = 1)]
    pub badge: String,
    #[cultcache(key = 2)]
    pub subject: String,
    #[cultcache(key = 3)]
    pub detail: String,
    #[cultcache(key = 4)]
    pub age: String,
}

// ---------------------------------------------------------------------------
// 7 DatabaseEntry + ThingFields provider state schemas (TYPE == SCHEMA_NAME)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, DatabaseEntry, ThingFields)]
#[cultcache(type = "yggdrasil.dash.meta.v1", schema = "yggdrasil.dash.meta.v1")]
#[thing(no_inspect)]
pub struct DashboardMeta {
    #[cultcache(key = 0)]
    pub window: String,
    #[cultcache(key = 1)]
    pub window_label: String,
    #[cultcache(key = 2)]
    pub mode_label: String,
    #[cultcache(key = 3)]
    pub observed_at_s: i64,
    #[cultcache(key = 4)]
    pub summary: String,
    #[cultcache(key = 5)]
    pub hidden_widgets: Vec<HiddenWidgetRow>,
    #[cultcache(key = 6)]
    pub window_is_5m: bool,
    #[cultcache(key = 7)]
    pub window_is_1h: bool,
    #[cultcache(key = 8)]
    pub window_is_24h: bool,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry, ThingFields)]
#[cultcache(type = "yggdrasil.dash.traffic.v1", schema = "yggdrasil.dash.traffic.v1")]
#[thing(no_inspect)]
pub struct TrafficWidget {
    #[cultcache(key = 0)]
    pub headline: String,
    #[cultcache(key = 1)]
    pub status: String,
    #[cultcache(key = 2)]
    pub spike_label: String,
    #[cultcache(key = 3)]
    pub is_spike: bool,
    #[cultcache(key = 4)]
    pub current_rpm_kpi: String,
    #[cultcache(key = 5)]
    pub peak_rpm_kpi: String,
    #[cultcache(key = 6)]
    pub baseline_kpi: String,
    #[cultcache(key = 7)]
    pub human_pct_kpi: String,
    #[cultcache(key = 8)]
    pub bot_pct_kpi: String,
    #[cultcache(key = 9)]
    pub unique_ips_kpi: String,
    #[cultcache(key = 10)]
    pub bandwidth_kpi: String,
    #[cultcache(key = 11)]
    pub error_rate_kpi: String,
    #[cultcache(key = 12)]
    pub status_summary: String,
    #[cultcache(key = 13)]
    pub top_hit_callout: String,
    #[cultcache(key = 14)]
    pub top_ref_callout: String,
    #[cultcache(key = 15)]
    pub rpm_series: Vec<f64>,
    #[cultcache(key = 16)]
    pub human_rpm_series: Vec<f64>,
    #[cultcache(key = 17)]
    pub bot_rpm_series: Vec<f64>,
    #[cultcache(key = 18)]
    pub top_paths: Vec<KVRow>,
    #[cultcache(key = 19)]
    pub top_referers: Vec<KVRow>,
    #[cultcache(key = 20)]
    pub vhosts: Vec<KVRow>,
    #[cultcache(key = 21)]
    pub error_paths: Vec<KVRow>,
    #[cultcache(key = 22)]
    pub spike_badges: Vec<BadgeRow>,
    #[cultcache(key = 23)]
    pub human_pct: f64,
    #[cultcache(key = 24)]
    pub bar_track_color: String,
    #[cultcache(key = 25)]
    pub has_human_traffic: bool,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry, ThingFields)]
#[cultcache(type = "yggdrasil.dash.origins.v1", schema = "yggdrasil.dash.origins.v1")]
#[thing(no_inspect)]
pub struct OriginsWidget {
    #[cultcache(key = 0)]
    pub headline: String,
    #[cultcache(key = 1)]
    pub geoip_status: String,
    #[cultcache(key = 2)]
    pub top_country_kpi: String,
    #[cultcache(key = 3)]
    pub top_referer_kpi: String,
    #[cultcache(key = 4)]
    pub cloud_share_kpi: String,
    #[cultcache(key = 5)]
    pub unique_origins_kpi: String,
    #[cultcache(key = 6)]
    pub country_series: Vec<f64>,
    #[cultcache(key = 7)]
    pub countries: Vec<KVRow>,
    #[cultcache(key = 8)]
    pub referers: Vec<KVRow>,
    #[cultcache(key = 9)]
    pub asns: Vec<KVRow>,
    #[cultcache(key = 10)]
    pub status_color: String,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry, ThingFields)]
#[cultcache(type = "yggdrasil.dash.forge.v1", schema = "yggdrasil.dash.forge.v1")]
#[thing(no_inspect)]
pub struct ForgeWidget {
    #[cultcache(key = 0)]
    pub headline: String,
    #[cultcache(key = 1)]
    pub status: String,
    #[cultcache(key = 2)]
    pub rpm_kpi: String,
    #[cultcache(key = 3)]
    pub scraper_pct_kpi: String,
    #[cultcache(key = 4)]
    pub git_ops_kpi: String,
    #[cultcache(key = 5)]
    pub web_api_kpi: String,
    #[cultcache(key = 6)]
    pub runner_kpi: String,
    #[cultcache(key = 7)]
    pub is_scraper_heavy: bool,
    #[cultcache(key = 8)]
    pub top_repo_callout: String,
    #[cultcache(key = 9)]
    pub rpm_series: Vec<f64>,
    #[cultcache(key = 10)]
    pub bot_rpm_series: Vec<f64>,
    #[cultcache(key = 11)]
    pub top_repos: Vec<KVRow>,
    #[cultcache(key = 12)]
    pub routes: Vec<KVRow>,
    #[cultcache(key = 13)]
    pub checks: Vec<StatusRow>,
    #[cultcache(key = 14)]
    pub scraper_badges: Vec<BadgeRow>,
    #[cultcache(key = 15)]
    pub filter_mode_label: String,
    #[cultcache(key = 16)]
    pub anubis_summary: String,
    #[cultcache(key = 17)]
    pub status_color: String,
    #[cultcache(key = 18)]
    pub is_filtered: bool,
    #[cultcache(key = 19)]
    pub is_raw: bool,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry, ThingFields)]
#[cultcache(type = "yggdrasil.dash.games.v1", schema = "yggdrasil.dash.games.v1")]
#[thing(no_inspect)]
pub struct GamesWidget {
    #[cultcache(key = 0)]
    pub headline: String,
    #[cultcache(key = 1)]
    pub status: String,
    #[cultcache(key = 2)]
    pub players_kpi: String,
    #[cultcache(key = 3)]
    pub lobbies_kpi: String,
    #[cultcache(key = 4)]
    pub avg_ping_kpi: String,
    #[cultcache(key = 5)]
    pub services_kpi: String,
    #[cultcache(key = 6)]
    pub has_incidents: bool,
    #[cultcache(key = 7)]
    pub incidents_summary: String,
    #[cultcache(key = 8)]
    pub player_series: Vec<f64>,
    #[cultcache(key = 9)]
    pub lobbies: Vec<GameServerRow>,
    #[cultcache(key = 10)]
    pub services: Vec<StatusRow>,
    #[cultcache(key = 11)]
    pub incident_badges: Vec<BadgeRow>,
    #[cultcache(key = 12)]
    pub incident_pill_label: String,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry, ThingFields)]
#[cultcache(type = "yggdrasil.dash.mind.v1", schema = "yggdrasil.dash.mind.v1")]
#[thing(no_inspect)]
pub struct MindWidget {
    #[cultcache(key = 0)]
    pub headline: String,
    #[cultcache(key = 1)]
    pub busy_kpi: String,
    #[cultcache(key = 2)]
    pub released_kpi: String,
    #[cultcache(key = 3)]
    pub launches_kpi: String,
    #[cultcache(key = 4)]
    pub huginn_kpi: String,
    #[cultcache(key = 5)]
    pub alert_label: String,
    #[cultcache(key = 6)]
    pub has_alert: bool,
    #[cultcache(key = 7)]
    pub qdrant_summary: String,
    #[cultcache(key = 8)]
    pub heartbeat_summary: String,
    #[cultcache(key = 9)]
    pub urgency_series: Vec<f64>,
    #[cultcache(key = 10)]
    pub minds: Vec<MindActivityRow>,
    #[cultcache(key = 11)]
    pub recent_launches: Vec<KVRow>,
    #[cultcache(key = 12)]
    pub units: Vec<StatusRow>,
    #[cultcache(key = 13)]
    pub alert_badges: Vec<BadgeRow>,
    #[cultcache(key = 14)]
    pub alert_pill_label: String,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry, ThingFields)]
#[cultcache(type = "yggdrasil.dash.host.v1", schema = "yggdrasil.dash.host.v1")]
#[thing(no_inspect)]
pub struct HostWidget {
    #[cultcache(key = 0)]
    pub hostname: String,
    #[cultcache(key = 1)]
    pub headline: String,
    #[cultcache(key = 2)]
    pub status: String,
    #[cultcache(key = 3)]
    pub load_kpi: String,
    #[cultcache(key = 4)]
    pub ram_kpi: String,
    #[cultcache(key = 5)]
    pub ram_bar: String,
    #[cultcache(key = 6)]
    pub disk_kpi: String,
    #[cultcache(key = 7)]
    pub disk_bar: String,
    #[cultcache(key = 8)]
    pub uptime_kpi: String,
    #[cultcache(key = 9)]
    pub failed_kpi: String,
    #[cultcache(key = 10)]
    pub has_failed_units: bool,
    #[cultcache(key = 11)]
    pub load_series: Vec<f64>,
    #[cultcache(key = 12)]
    pub failed_units: Vec<StatusRow>,
    #[cultcache(key = 13)]
    pub collectors: Vec<StatusRow>,
    #[cultcache(key = 14)]
    pub failed_badges: Vec<BadgeRow>,
    #[cultcache(key = 15)]
    pub ram_pct: f64,
    #[cultcache(key = 16)]
    pub ram_arc_end_rad: f64,
    #[cultcache(key = 17)]
    pub has_ram_arc: bool,
    #[cultcache(key = 18)]
    pub ram_color_hi: String,
    #[cultcache(key = 19)]
    pub ram_color_lo: String,
    #[cultcache(key = 20)]
    pub ram_glow_color: String,
    #[cultcache(key = 21)]
    pub disk_pct: f64,
    #[cultcache(key = 22)]
    pub disk_arc_end_rad: f64,
    #[cultcache(key = 23)]
    pub has_disk_arc: bool,
    #[cultcache(key = 24)]
    pub disk_color_hi: String,
    #[cultcache(key = 25)]
    pub disk_color_lo: String,
    #[cultcache(key = 26)]
    pub disk_glow_color: String,
    #[cultcache(key = 27)]
    pub status_color: String,
    #[cultcache(key = 28)]
    pub accent_hi_color: String,
    #[cultcache(key = 29)]
    pub accent_lo_color: String,
    #[cultcache(key = 30)]
    pub spark_crest_color: String,
    #[cultcache(key = 31)]
    pub spark_area_top_color: String,
    #[cultcache(key = 32)]
    pub spark_area_bot_color: String,
    #[cultcache(key = 33)]
    pub spark_glow_color: String,
    #[cultcache(key = 34)]
    pub failed_pill_label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, DatabaseEntry, ThingFields)]
#[cultcache(type = "yggdrasil.dash.inspector.v1", schema = "yggdrasil.dash.inspector.v1")]
#[thing(no_inspect)]
pub struct InspectorState {
    #[cultcache(key = 0)]
    pub active_tab: String,
    #[cultcache(key = 1)]
    pub title: String,
    #[cultcache(key = 2)]
    pub subtitle: String,
    #[cultcache(key = 3)]
    pub empty_message: String,
    #[cultcache(key = 4)]
    pub alerts_count: u64,
    #[cultcache(key = 5)]
    pub incidents_count: u64,
    #[cultcache(key = 6)]
    pub failed_count: u64,
    #[cultcache(key = 7)]
    pub rows: Vec<InspectorItemRow>,
    #[cultcache(key = 8)]
    pub alerts_tab_label: String,
    #[cultcache(key = 9)]
    pub incidents_tab_label: String,
    #[cultcache(key = 10)]
    pub failed_tab_label: String,
    #[cultcache(key = 11)]
    pub has_rows: bool,
    #[cultcache(key = 12)]
    pub is_empty: bool,
    #[cultcache(key = 13)]
    pub row_badge_color: String,
    #[cultcache(key = 14)]
    pub is_alerts_tab: bool,
    #[cultcache(key = 15)]
    pub is_incidents_tab: bool,
    #[cultcache(key = 16)]
    pub is_failed_tab: bool,
}

/// Complete typed snapshot published to the 8 state records.
#[derive(Clone, Debug, PartialEq)]
pub struct DashboardSnapshot {
    pub meta: DashboardMeta,
    pub traffic: TrafficWidget,
    pub origins: OriginsWidget,
    pub forge: ForgeWidget,
    pub games: GamesWidget,
    pub mind: MindWidget,
    pub host: HostWidget,
    pub inspector: InspectorState,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_spans_pack_5x3_and_layout_visibility_tracks_hidden() {
        assert_eq!(CardSpan::new(0, 0), CardSpan::S1X1);

        let mut layout = LayoutState::default();
        assert_eq!(layout.span(WidgetId::Traffic), CardSpan::S2X2);
        assert_eq!(layout.span(WidgetId::Mind), CardSpan::S2X2);
        assert_eq!(layout.span(WidgetId::Origins), CardSpan::S1X2);
        assert_eq!(layout.span(WidgetId::Forge), CardSpan::S2X1);
        assert_eq!(layout.span(WidgetId::Games), CardSpan::S2X1);
        assert_eq!(layout.span(WidgetId::Host), CardSpan::S1X1);

        let total_cells: u16 = WidgetId::ALL
            .into_iter()
            .map(|id| {
                let s = id.canonical_span();
                s.cols() * s.rows()
            })
            .sum();
        assert_eq!(total_cells, 15, "canonical widgets must pack hole-free 5x3 (15 cells)");

        assert_eq!(layout.visible_count(), 6);
        assert!(layout.hide(WidgetId::Host));
        assert!(!layout.hide(WidgetId::Host));
        assert_eq!(layout.visible_count(), 5);
        assert_eq!(layout.hidden_rows().len(), 1);
        assert_eq!(layout.hidden_rows()[0].key, "host");
        assert_eq!(layout.hidden_rows()[0].title, "Host");
        assert!(layout.show(WidgetId::Host));
        assert!(!layout.show(WidgetId::Host));
        assert_eq!(layout.visible_count(), 6);
    }
}
