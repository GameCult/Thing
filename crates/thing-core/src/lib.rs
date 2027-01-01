//! Thing's core: a function of documents, state, input and time. It touches the world only
//! through ports; it reads no clock, spawns nothing and awaits nothing.

pub mod bind;
pub mod command;
pub mod diagnostic;
pub mod frame;
pub mod input;
pub mod layout;
pub mod port;
pub mod render;
pub mod resolve;
pub mod theme;
pub mod time;

pub use frame::{
    ActiveDrag, Config, Core, CursorShape, FrameInput, FrameOutput, HostHints,
    NodeTransformOverride, Ports, TOOLTIP_DELAY_MS,
};
