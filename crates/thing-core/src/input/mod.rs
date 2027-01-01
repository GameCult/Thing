//! What a host tells core about its user: the closed `InputEvent` vocabulary, the `Drafts` table
//! that owns what the user has typed or chosen and not yet sent, hit-testing against the frame the
//! user saw, keyboard focus, and the pointer and key routes that turn an event into an activation,
//! a draft or a scroll offset.

pub(crate) mod caret;
mod chooser;
pub mod drafts;
pub(crate) mod edit;
pub mod event;
mod focus;
pub(crate) mod hit;
mod keys;
mod pointer;
mod session;

#[cfg(test)]
mod tests;

pub use drafts::{Drafts, current};
pub use edit::{IME_WINDOW, ImeRequest, ImeWindow};
pub use event::{InputEvent, Key, Modifiers, PointerButton, WheelUnit};
pub use hit::{CursorShape, HostHints};
pub use pointer::{ActiveDrag, TOOLTIP_DELAY_MS};
pub(crate) use pointer::{Input, Owners, Seen};
pub(crate) use session::SessionOverlay;
