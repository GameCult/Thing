//! Typed provider state models, arbitrary `[W x H]` bento spans, and CultCache schemas for Yggdrasil.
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

pub const MIN_SPAN_COLS: u16 = 1;
pub const MAX_SPAN_COLS: u16 = 6;
pub const MIN_SPAN_ROWS: u16 = 1;
pub const MAX_SPAN_ROWS: u16 = 4;

/// Closed dashboard time-window selector.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TimeWindow {
    M5,
    H1,
    H24,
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
    pub const ALL: [Self; 6] = [
        Self::Traffic,
        Self::Forge,
        Self::Origins,
        Self::Mind,
        Self::Games,
        Self::Host,
    ];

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

/// Arbitrary bounded bento tile span (`cols: 1..=6`, `rows: 1..=4`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CardSpan {
    cols: u16,
    rows: u16,
}

impl CardSpan {
    pub const S1X1: Self = Self { cols: 1, rows: 1 };
    pub const S2X1: Self = Self { cols: 2, rows: 1 };
    pub const S1X2: Self = Self { cols: 1, rows: 2 };
    pub const S2X2: Self = Self { cols: 2, rows: 2 };
    pub const S3X2: Self = Self { cols: 3, rows: 2 };
    pub const S2X3: Self = Self { cols: 2, rows: 3 };
    pub const S3X3: Self = Self { cols: 3, rows: 3 };
    pub const S2X4: Self = Self { cols: 2, rows: 4 };
    pub const S4X2: Self = Self { cols: 4, rows: 2 };

    pub const fn new(cols: u16, rows: u16) -> Self {
        let c = if cols < MIN_SPAN_COLS {
            MIN_SPAN_COLS
        } else if cols > MAX_SPAN_COLS {
            MAX_SPAN_COLS
        } else {
            cols
        };
        let r = if rows < MIN_SPAN_ROWS {
            MIN_SPAN_ROWS
        } else if rows > MAX_SPAN_ROWS {
            MAX_SPAN_ROWS
        } else {
            rows
        };
        Self { cols: c, rows: r }
    }

    pub const fn cols(self) -> u16 {
        self.cols
    }

    pub const fn rows(self) -> u16 {
        self.rows
    }

    pub const fn grow_w(self) -> Self {
        Self::new(self.cols.saturating_add(1), self.rows)
    }

    pub const fn shrink_w(self) -> Self {
        Self::new(self.cols.saturating_sub(1), self.rows)
    }

    pub const fn grow_h(self) -> Self {
        Self::new(self.cols, self.rows.saturating_add(1))
    }

    pub const fn shrink_h(self) -> Self {
        Self::new(self.cols, self.rows.saturating_sub(1))
    }

    pub const fn can_grow_w(self) -> bool {
        self.cols < MAX_SPAN_COLS
    }

    pub const fn can_shrink_w(self) -> bool {
        self.cols > MIN_SPAN_COLS
    }

    pub const fn can_grow_h(self) -> bool {
        self.rows < MAX_SPAN_ROWS
    }

    pub const fn can_shrink_h(self) -> bool {
        self.rows > MIN_SPAN_ROWS
    }

    pub fn label(&self) -> String {
        format!("{}x{}", self.cols, self.rows)
    }
}

/// Authoritative bento layout state owned by `DashboardProvider`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutState {
    spans: [CardSpan; 6],
    hidden: [bool; 6],
}

impl Default for LayoutState {
    fn default() -> Self {
        Self {
            spans: [
                CardSpan::S2X1, // Traffic
                CardSpan::S1X2, // Origins
                CardSpan::S2X1, // Forge
                CardSpan::S1X1, // Games
                CardSpan::S2X2, // Mind
                CardSpan::S1X1, // Host
            ],
            hidden: [false; 6],
        }
    }
}

impl LayoutState {
    pub fn span(&self, id: WidgetId) -> CardSpan {
        self.spans[id as usize]
    }

    pub fn is_visible(&self, id: WidgetId) -> bool {
        !self.hidden[id as usize]
    }

    pub fn visible_count(&self) -> usize {
        self.hidden.iter().filter(|&&h| !h).count()
    }

    /// Adjusts a widget's `(cols, rows)` by `(dw, dh)` clamped to `1..=6` × `1..=4`.
    /// Returns `true` only if the span changed.
    pub fn adjust_span(&mut self, id: WidgetId, dw: i16, dh: i16) -> bool {
        let idx = id as usize;
        let cur = self.spans[idx];
        let next_cols = (i32::from(cur.cols()) + i32::from(dw))
            .clamp(i32::from(MIN_SPAN_COLS), i32::from(MAX_SPAN_COLS)) as u16;
        let next_rows = (i32::from(cur.rows()) + i32::from(dh))
            .clamp(i32::from(MIN_SPAN_ROWS), i32::from(MAX_SPAN_ROWS)) as u16;
        let next = CardSpan::new(next_cols, next_rows);
        if next == cur {
            return false;
        }
        self.spans[idx] = next;
        true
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
                title: id.title().to_string(),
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
}

/// Complete typed snapshot published to the 7 state records.
#[derive(Clone, Debug, PartialEq)]
pub struct DashboardSnapshot {
    pub meta: DashboardMeta,
    pub traffic: TrafficWidget,
    pub origins: OriginsWidget,
    pub forge: ForgeWidget,
    pub games: GamesWidget,
    pub mind: MindWidget,
    pub host: HostWidget,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_span_clamps_and_adjusts() {
        assert_eq!(CardSpan::new(0, 0), CardSpan::S1X1);
        assert_eq!(CardSpan::new(99, 99), CardSpan::new(6, 4));
        assert_eq!(CardSpan::S3X3.label(), "3x3");
        assert_eq!(CardSpan::S2X4.label(), "2x4");
        assert_eq!(CardSpan::S1X1.grow_w().grow_h(), CardSpan::S2X2);
        assert_eq!(CardSpan::S1X1.shrink_w().shrink_h(), CardSpan::S1X1);

        let mut layout = LayoutState::default();
        assert_eq!(layout.span(WidgetId::Traffic), CardSpan::S2X1);
        assert_eq!(layout.span(WidgetId::Host), CardSpan::S1X1);
        assert!(!layout.adjust_span(WidgetId::Host, -1, 0));
        assert!(layout.adjust_span(WidgetId::Host, 2, 2));
        assert_eq!(layout.span(WidgetId::Host), CardSpan::S3X3);
        assert!(layout.adjust_span(WidgetId::Host, -1, 1));
        assert_eq!(layout.span(WidgetId::Host), CardSpan::S2X4);
        assert!(!layout.adjust_span(WidgetId::Host, 0, 1));
    }
}
