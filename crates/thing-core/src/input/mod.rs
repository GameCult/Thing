//! What a host tells core about its user: the closed `InputEvent` vocabulary, the `Drafts` table
//! that owns what the user has typed or chosen and not yet sent, hit-testing against the frame the
//! user saw, and the pointer routes that turn a press, a drag or a wheel into an activation, a draft
//! or a scroll offset.

pub mod drafts;
pub mod event;
mod hit;
mod pointer;

#[cfg(test)]
mod tests;

pub use drafts::{Drafts, current};
pub use event::{InputEvent, Key, Modifiers, PointerButton, WheelUnit};
pub(crate) use pointer::{Input, Owners, Seen};
