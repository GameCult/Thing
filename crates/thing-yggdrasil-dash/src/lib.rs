//! Live private-over-WireGuard Yggdrasil dashboard provider on Thing 3's typed authoring API
//! and dense Tetris bento grid.

pub const PROVIDER_ID: &str = "yggdrasil.dash";
pub const SURFACE_LABEL: &str = "main";

pub mod collect;
pub mod model;
pub mod net_guard;
pub mod provider;
pub mod server;
pub mod surface;
