//! The terminal backend. The pure half: render commands become a headless cell `Screen`, and two
//! screens become the minimal terminal operations between them. The live half: `Terminal` owns the
//! terminal's mode and bytes, and `translate` maps terminal events to core's `InputEvent`. Neither
//! half measures a width, breaks a line or composes a pipeline stage, and there is no run loop
//! here: the host owns the loop and the clock (`examples/fixture.rs` is the reference host), and
//! the layout the commands were made from is thing-core's.

mod diff;
mod input;
mod paint;
mod screen;
mod terminal;

pub use diff::{Op, diff};
pub use input::translate;
pub use paint::{Painted, Representation, paint, representation};
pub use screen::{Cell, Screen};
pub use terminal::Terminal;
