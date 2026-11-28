//! Thing's core: a function of documents, state, input and time. It touches the world only
//! through ports; it reads no clock, spawns nothing and awaits nothing.

pub mod bind;
pub mod diagnostic;
pub mod layout;
pub mod port;
pub mod render;
pub mod resolve;
pub mod theme;
