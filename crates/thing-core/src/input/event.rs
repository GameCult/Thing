//! The closed input model every host speaks to core. It is not `#[non_exhaustive]`: a new
//! variant is a contract revision every host compiles against.
//!
//! The viewport and the scale are not events: they are `FrameInput` fields, and a resize is the
//! next frame's viewport. Time is not an event either (`FrameInput::now`).

/// One thing the user did, in the order the host saw it.
#[derive(Clone, Debug, PartialEq)]
pub enum InputEvent {
    /// A key press or auto-repeat (`repeat: true`). A release never enters: a terminal
    /// reports Release on Windows and the TUI drops it, and the web host drops keyup. `Char` is the
    /// character the keyboard layout produced (Shift+a is `Char('A')` with `shift` set;
    /// Shift+Tab is `Tab` with `shift`). A typing key emits `Key` then `Text`, in that order (DOM
    /// keydown precedes beforeinput; a window system's key event carries text beside the key; egui emits
    /// Event::Key then Event::Text); a Ctrl or Alt chord emits `Key` only. Commands bind to `Key`.
    Key { key: Key, modifiers: Modifiers, repeat: bool },
    /// Committed text to insert; a paste is `Text`. Text inserts only from `Text`, so nothing
    /// inserts twice.
    Text(String),
    /// The IME preedit, replacing any earlier one; empty `text` ends it without commit, and the
    /// commit arrives as `Text` (DOM compositionupdate/compositionend; a window system's IME preedit and commit).
    /// `cursor` is UTF-8 byte offsets into `text`, the window-system convention; the web host converts the
    /// DOM's UTF-16 offsets.
    Compose { text: String, cursor: Option<(u32, u32)> },
    /// `at` is in the space `Placed` is in: logical px, or cells where a terminal cell
    /// `(col, row)` is its centre `(col + 0.5, row + 0.5)`, the point the TUI's paint covers a
    /// cell by, so a hit and a drawn cell agree.
    PointerDown { at: (f32, f32), button: PointerButton, modifiers: Modifiers },
    /// Sent with or without a button held.
    PointerMove { at: (f32, f32), buttons: u32, modifiers: Modifiers },
    PointerUp { at: (f32, f32), button: PointerButton, modifiers: Modifiers },
    /// Pointer left the surface bounds.
    CursorLeft,
    /// The platform took the pointer (DOM pointercancel; the web host uses setPointerCapture so
    /// an up outside the canvas still arrives): a pending press is dropped and no up follows.
    PointerCancel,
    /// `delta` positive y moves content toward its end (the scroll offset grows), positive x
    /// right: the DOM WheelEvent sign. A terminal's ScrollDown is `(0, 1)` `Lines`; a
    /// window system whose line delta has the opposite sign is negated by its host. `Units` are logical px or
    /// cells; `Lines` are converted by core.
    Wheel { at: (f32, f32), delta: (f32, f32), unit: WheelUnit, modifiers: Modifiers },
    /// The host window or terminal gained (`true`) or lost focus.
    Focus(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Enter,
    Tab,
    Backspace,
    Delete,
    Escape,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    F(u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointerButton {
    Primary,
    Secondary,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WheelUnit {
    Units,
    Lines,
}
