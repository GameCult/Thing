//! What a host tells core about its user: the closed `InputEvent` vocabulary, and the `Drafts`
//! table that owns what the user has typed or chosen and not yet sent.

pub mod drafts;
pub mod event;

pub use drafts::Drafts;
pub use event::{InputEvent, Key, Modifiers, PointerButton, WheelUnit};
