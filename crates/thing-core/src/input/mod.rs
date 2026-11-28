//! What a host tells core about its user: the closed `InputEvent` vocabulary.

pub mod event;

pub use event::{InputEvent, Key, Modifiers, PointerButton, WheelUnit};
