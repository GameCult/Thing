//! The pure half of the terminal backend: render commands become a headless cell `Screen`, and two
//! screens become the minimal terminal operations between them. Nothing here touches a terminal,
//! measures a width or breaks a line: every width arrives in a `CellText`, and the layout the
//! commands were made from is thing-core's.

mod diff;
mod paint;
mod screen;

pub use diff::{Op, diff};
pub use paint::{Painted, Representation, paint, representation};
pub use screen::{Cell, Screen};
