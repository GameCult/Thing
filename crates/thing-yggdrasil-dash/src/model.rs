//! Typed provider state models, closed layout enums, and CultCache schemas for Yggdrasil.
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
        Self::Origins,
        Self::Forge,
        Self::Games,
        Self::Mind,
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

/// Closed bento tile span (`cols x rows`) cycled in order `1x1 -> 2x1 -> 1x2 -> 2x2 -> 1x1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CardSpan {
    S1x1,
    S2x1,
    S1x2,
    S2x2,
}

impl CardSpan {
    pub const fn cols(self) -> u16 {
        match self {
            Self::S1x1 | Self::S1x2 => 1,
            Self::S2x1 | Self::S2x2 => 2,
        }
    }

    pub const fn rows(self) -> u16 {
        match self {
            Self::S1x1 | Self::S2x1 => 1,
            Self::S1x2 | Self::S2x2 => 2,
        }
    }

    pub const fn cycle(self) -> Self {
        match self {
            Self::S1x1 => Self::S2x1,
            Self::S2x1 => Self::S1x2,
            Self::S1x2 => Self::S2x2,
            Self::S2x2 => Self::S1x1,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::S1x1 => "1x1",
            Self::S2x1 => "2x1",
            Self::S1x2 => "1x2",
            Self::S2x2 => "2x2",
        }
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
                CardSpan::S2x1, // Traffic
                CardSpan::S1x2, // Origins
                CardSpan::S2x1, // Forge
                CardSpan::S2x1, // Games
                CardSpan::S2x2, // Mind
                CardSpan::S1x1, // Host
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

    pub fn cycle_span(&mut self, id: WidgetId) -> CardSpan {
        let idx = id as usize;
        let next = self.spans[idx].cycle();
        self.spans[idx] = next;
        next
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

#[derive(Clone, Debug, PartialEq, CultSlots, ThingFields)]
#[thing(no_inspect)]
pub struct GameServerRow {
    #[cultcache(key = 0)]
    pub key: String,
    #[cultcache(key = 1)]
    pub name: String,
    #[cultcache(key = 2)]
    pub summary: String,
    #[cultcache(key = 3)]
    pub detail: String,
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
    pub detail: String,
    #[cultcache(key = 3)]
    pub rpm_series: Vec<f64>,
    #[cultcache(key = 4)]
    pub vhosts: Vec<KVRow>,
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
    pub countries: Vec<KVRow>,
    #[cultcache(key = 3)]
    pub asns: Vec<KVRow>,
    #[cultcache(key = 4)]
    pub referers: Vec<KVRow>,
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
    pub rpm_series: Vec<f64>,
    #[cultcache(key = 3)]
    pub routes: Vec<KVRow>,
    #[cultcache(key = 4)]
    pub checks: Vec<StatusRow>,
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
    pub lobbies: Vec<GameServerRow>,
    #[cultcache(key = 3)]
    pub services: Vec<StatusRow>,
    #[cultcache(key = 4)]
    pub incidents_summary: String,
}

#[derive(Clone, Debug, PartialEq, DatabaseEntry, ThingFields)]
#[cultcache(type = "yggdrasil.dash.mind.v1", schema = "yggdrasil.dash.mind.v1")]
#[thing(no_inspect)]
pub struct MindWidget {
    #[cultcache(key = 0)]
    pub headline: String,
    #[cultcache(key = 1)]
    pub heartbeat_summary: String,
    #[cultcache(key = 2)]
    pub units: Vec<StatusRow>,
    #[cultcache(key = 3)]
    pub qdrant_summary: String,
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
    pub collectors: Vec<StatusRow>,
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
