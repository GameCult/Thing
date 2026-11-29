//! crossterm events into core's closed `InputEvent`: pure, one event in, zero or more out. The
//! mapping decides nothing about focus, hit-testing or activation; those are core's.

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton, WheelUnit};

/// The `InputEvent`s one terminal event stands for, in the order core must see them. An event with
/// none (a key release, a resize, a key core has no name for) gives an empty list: a resize is not
/// input, the host reads the terminal size into the next `FrameInput::viewport`. `Compose` and
/// `PointerCancel` are never produced: a terminal composes in the emulator and sends committed text.
pub fn translate(event: &Event) -> Vec<InputEvent> {
    match event {
        Event::Key(key) => key_events(key),
        Event::Mouse(mouse) => vec![mouse_event(mouse)],
        Event::FocusGained => vec![InputEvent::Focus(true)],
        Event::FocusLost => vec![InputEvent::Focus(false)],
        Event::Paste(text) => vec![InputEvent::Text(text.clone())],
        Event::Resize(..) => Vec::new(),
    }
}

fn modifiers(held: KeyModifiers) -> Modifiers {
    Modifiers {
        shift: held.contains(KeyModifiers::SHIFT),
        ctrl: held.contains(KeyModifiers::CONTROL),
        alt: held.contains(KeyModifiers::ALT),
        meta: held.intersects(KeyModifiers::SUPER | KeyModifiers::META),
    }
}

fn key_events(event: &KeyEvent) -> Vec<InputEvent> {
    // crossterm reports releases on Windows; a release never reaches core.
    let repeat = match event.kind {
        KeyEventKind::Press => false,
        KeyEventKind::Repeat => true,
        KeyEventKind::Release => return Vec::new(),
    };
    let mut modifiers = modifiers(event.modifiers);
    let key = match event.code {
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Enter => Key::Enter,
        KeyCode::Tab => Key::Tab,
        // The terminal's Shift+Tab: core has Tab with shift.
        KeyCode::BackTab => {
            modifiers.shift = true;
            Key::Tab
        }
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Delete => Key::Delete,
        KeyCode::Esc => Key::Escape,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        KeyCode::Insert => Key::Insert,
        KeyCode::F(n) => Key::F(n),
        _ => return Vec::new(),
    };
    let mut out = vec![InputEvent::Key { key, modifiers, repeat }];
    // A typing key is the key, then the text it typed; a Ctrl or Alt chord is the key alone.
    if let KeyCode::Char(c) = event.code
        && !modifiers.ctrl
        && !modifiers.alt
    {
        out.push(InputEvent::Text(c.to_string()));
    }
    out
}

fn button(button: MouseButton) -> PointerButton {
    match button {
        MouseButton::Left => PointerButton::Primary,
        MouseButton::Right => PointerButton::Secondary,
        MouseButton::Middle => PointerButton::Middle,
    }
}

fn mouse_event(event: &MouseEvent) -> InputEvent {
    // A terminal cell (col, row) is the point at its centre, the point paint covers a cell by.
    let at = (f32::from(event.column) + 0.5, f32::from(event.row) + 0.5);
    let modifiers = modifiers(event.modifiers);
    let wheel = |delta| InputEvent::Wheel { at, delta, unit: WheelUnit::Lines, modifiers };
    match event.kind {
        MouseEventKind::Down(b) => InputEvent::PointerDown { at, button: button(b), modifiers },
        MouseEventKind::Up(b) => InputEvent::PointerUp { at, button: button(b), modifiers },
        MouseEventKind::Drag(_) | MouseEventKind::Moved => InputEvent::PointerMove { at, modifiers },
        MouseEventKind::ScrollDown => wheel((0.0, 1.0)),
        MouseEventKind::ScrollUp => wheel((0.0, -1.0)),
        MouseEventKind::ScrollRight => wheel((1.0, 0.0)),
        MouseEventKind::ScrollLeft => wheel((-1.0, 0.0)),
    }
}
