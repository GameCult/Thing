//! `translate`: every crossterm event kind and key kind, with what core is told. Order is part of
//! the contract: a typing key is the key, then its text.

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MediaKeyCode, ModifierKeyCode, MouseButton, MouseEvent, MouseEventKind,
};
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton, WheelUnit};
use thing_tui::translate;

const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, meta: false };

fn key(code: KeyCode, modifiers: KeyModifiers, kind: KeyEventKind) -> Event {
    Event::Key(KeyEvent::new_with_kind(code, modifiers, kind))
}

fn press(code: KeyCode) -> Event {
    key(code, KeyModifiers::NONE, KeyEventKind::Press)
}

fn mouse(kind: MouseEventKind, column: u16, row: u16, modifiers: KeyModifiers) -> Event {
    Event::Mouse(MouseEvent { kind, column, row, modifiers })
}

fn only_key(key: Key) -> Vec<InputEvent> {
    vec![InputEvent::Key { key, modifiers: NONE, repeat: false }]
}

#[test]
fn every_named_key_maps_and_types_no_text() {
    let table = [
        (KeyCode::Enter, Key::Enter),
        (KeyCode::Tab, Key::Tab),
        (KeyCode::Backspace, Key::Backspace),
        (KeyCode::Delete, Key::Delete),
        (KeyCode::Esc, Key::Escape),
        (KeyCode::Left, Key::Left),
        (KeyCode::Right, Key::Right),
        (KeyCode::Up, Key::Up),
        (KeyCode::Down, Key::Down),
        (KeyCode::Home, Key::Home),
        (KeyCode::End, Key::End),
        (KeyCode::PageUp, Key::PageUp),
        (KeyCode::PageDown, Key::PageDown),
        (KeyCode::Insert, Key::Insert),
        (KeyCode::F(1), Key::F(1)),
        (KeyCode::F(12), Key::F(12)),
    ];
    for (code, expected) in table {
        assert_eq!(translate(&press(code)), only_key(expected), "{code:?}");
    }
}

#[test]
fn keys_core_has_no_name_for_map_to_nothing() {
    let unnamed = [
        KeyCode::Null,
        KeyCode::CapsLock,
        KeyCode::ScrollLock,
        KeyCode::NumLock,
        KeyCode::PrintScreen,
        KeyCode::Pause,
        KeyCode::Menu,
        KeyCode::KeypadBegin,
        KeyCode::Media(MediaKeyCode::Play),
        KeyCode::Modifier(ModifierKeyCode::LeftShift),
    ];
    for code in unnamed {
        assert_eq!(translate(&press(code)), Vec::new(), "{code:?}");
    }
}

#[test]
fn press_and_repeat_map_and_release_returns_nothing() {
    let a = KeyCode::Left;
    assert_eq!(translate(&key(a, KeyModifiers::NONE, KeyEventKind::Press)), only_key(Key::Left));
    assert_eq!(
        translate(&key(a, KeyModifiers::NONE, KeyEventKind::Repeat)),
        vec![InputEvent::Key { key: Key::Left, modifiers: NONE, repeat: true }]
    );
    assert_eq!(translate(&key(a, KeyModifiers::NONE, KeyEventKind::Release)), Vec::new());
    // A released typing key types nothing either.
    assert_eq!(translate(&key(KeyCode::Char('a'), KeyModifiers::NONE, KeyEventKind::Release)), Vec::new());
}

#[test]
fn a_typing_key_is_the_key_then_its_text() {
    let events = translate(&press(KeyCode::Char('a')));
    assert_eq!(events, vec![InputEvent::Key { key: Key::Char('a'), modifiers: NONE, repeat: false }, InputEvent::Text("a".into())]);
    // A repeat types again, and says it repeats.
    let events = translate(&key(KeyCode::Char('a'), KeyModifiers::NONE, KeyEventKind::Repeat));
    assert_eq!(events[0], InputEvent::Key { key: Key::Char('a'), modifiers: NONE, repeat: true });
    assert_eq!(events[1], InputEvent::Text("a".into()));
    // Shift+a: the layout's character, shift carried.
    let events = translate(&key(KeyCode::Char('A'), KeyModifiers::SHIFT, KeyEventKind::Press));
    assert_eq!(
        events,
        vec![InputEvent::Key { key: Key::Char('A'), modifiers: Modifiers { shift: true, ..NONE }, repeat: false }, InputEvent::Text("A".into())]
    );
    // A character outside the BMP is one Text.
    let events = translate(&press(KeyCode::Char('\u{1F600}')));
    assert_eq!(events[1], InputEvent::Text("\u{1F600}".into()));
}

#[test]
fn a_ctrl_or_alt_chord_is_the_key_alone() {
    let ctrl = translate(&key(KeyCode::Char('c'), KeyModifiers::CONTROL, KeyEventKind::Press));
    assert_eq!(ctrl, vec![InputEvent::Key { key: Key::Char('c'), modifiers: Modifiers { ctrl: true, ..NONE }, repeat: false }]);
    let alt = translate(&key(KeyCode::Char('x'), KeyModifiers::ALT, KeyEventKind::Press));
    assert_eq!(alt, vec![InputEvent::Key { key: Key::Char('x'), modifiers: Modifiers { alt: true, ..NONE }, repeat: false }]);
    // Super alone does not stop the text: only Ctrl and Alt make a chord.
    let meta = translate(&key(KeyCode::Char('m'), KeyModifiers::SUPER, KeyEventKind::Press));
    assert_eq!(meta.len(), 2);
}

#[test]
fn modifiers_are_carried_each_on_its_own() {
    let held = KeyModifiers::SHIFT | KeyModifiers::CONTROL;
    let events = translate(&key(KeyCode::Up, held, KeyEventKind::Press));
    assert_eq!(events, vec![InputEvent::Key { key: Key::Up, modifiers: Modifiers { shift: true, ctrl: true, ..NONE }, repeat: false }]);
    for (flag, expected) in [
        (KeyModifiers::SHIFT, Modifiers { shift: true, ..NONE }),
        (KeyModifiers::CONTROL, Modifiers { ctrl: true, ..NONE }),
        (KeyModifiers::ALT, Modifiers { alt: true, ..NONE }),
        (KeyModifiers::SUPER, Modifiers { meta: true, ..NONE }),
        (KeyModifiers::META, Modifiers { meta: true, ..NONE }),
        (KeyModifiers::SUPER | KeyModifiers::META, Modifiers { meta: true, ..NONE }),
        (KeyModifiers::HYPER, NONE),
    ] {
        let events = translate(&key(KeyCode::Down, flag, KeyEventKind::Press));
        assert_eq!(events, vec![InputEvent::Key { key: Key::Down, modifiers: expected, repeat: false }], "{flag:?}");
    }
}

#[test]
fn back_tab_is_tab_with_shift() {
    let events = translate(&press(KeyCode::BackTab));
    assert_eq!(events, vec![InputEvent::Key { key: Key::Tab, modifiers: Modifiers { shift: true, ..NONE }, repeat: false }]);
    // Shift already held stays shift, and is not doubled into anything else.
    let events = translate(&key(KeyCode::BackTab, KeyModifiers::SHIFT, KeyEventKind::Press));
    assert_eq!(events, vec![InputEvent::Key { key: Key::Tab, modifiers: Modifiers { shift: true, ..NONE }, repeat: false }]);
}

#[test]
fn a_click_lands_on_its_cells_centre() {
    let at = (3.5, 4.5);
    let down = translate(&mouse(MouseEventKind::Down(MouseButton::Left), 3, 4, KeyModifiers::NONE));
    assert_eq!(down, vec![InputEvent::PointerDown { at, button: PointerButton::Primary, modifiers: NONE }]);
    let up = translate(&mouse(MouseEventKind::Up(MouseButton::Right), 3, 4, KeyModifiers::CONTROL));
    assert_eq!(up, vec![InputEvent::PointerUp { at, button: PointerButton::Secondary, modifiers: Modifiers { ctrl: true, ..NONE } }]);
    let middle = translate(&mouse(MouseEventKind::Down(MouseButton::Middle), 0, 0, KeyModifiers::NONE));
    assert_eq!(middle, vec![InputEvent::PointerDown { at: (0.5, 0.5), button: PointerButton::Middle, modifiers: NONE }]);
}

#[test]
fn drag_and_move_are_pointer_moves() {
    let at = (10.5, 2.5);
    for kind in [MouseEventKind::Drag(MouseButton::Left), MouseEventKind::Drag(MouseButton::Right), MouseEventKind::Moved] {
        let events = translate(&mouse(kind, 10, 2, KeyModifiers::SHIFT));
        assert_eq!(events, vec![InputEvent::PointerMove { at, modifiers: Modifiers { shift: true, ..NONE } }], "{kind:?}");
    }
}

#[test]
fn the_wheel_is_lines_with_the_dom_sign() {
    let at = (5.5, 6.5);
    for (kind, delta) in [
        (MouseEventKind::ScrollDown, (0.0, 1.0)),
        (MouseEventKind::ScrollUp, (0.0, -1.0)),
        (MouseEventKind::ScrollRight, (1.0, 0.0)),
        (MouseEventKind::ScrollLeft, (-1.0, 0.0)),
    ] {
        let events = translate(&mouse(kind, 5, 6, KeyModifiers::ALT));
        assert_eq!(events, vec![InputEvent::Wheel { at, delta, unit: WheelUnit::Lines, modifiers: Modifiers { alt: true, ..NONE } }], "{kind:?}");
    }
}

#[test]
fn focus_paste_and_resize() {
    assert_eq!(translate(&Event::FocusGained), vec![InputEvent::Focus(true)]);
    assert_eq!(translate(&Event::FocusLost), vec![InputEvent::Focus(false)]);
    assert_eq!(translate(&Event::Paste("two\nlines".into())), vec![InputEvent::Text("two\nlines".into())]);
    assert_eq!(translate(&Event::Resize(80, 24)), Vec::new());
}

#[test]
fn a_terminal_never_composes_or_cancels() {
    let everything = [
        press(KeyCode::Char('a')),
        mouse(MouseEventKind::Moved, 1, 1, KeyModifiers::NONE),
        Event::FocusLost,
        Event::Paste("p".into()),
        Event::Resize(1, 1),
    ];
    for event in &everything {
        for produced in translate(event) {
            assert!(!matches!(produced, InputEvent::Compose { .. } | InputEvent::PointerCancel), "{event:?} gave {produced:?}");
        }
    }
}

/// A burst in the order the terminal sent it comes out in that order, with a resize between two
/// keys leaving no trace, so the host's drain keeps the user's order and loses only the resize.
#[test]
fn a_burst_keeps_its_order() {
    let burst = [
        press(KeyCode::Char('a')),
        Event::Resize(90, 30),
        mouse(MouseEventKind::Down(MouseButton::Left), 1, 1, KeyModifiers::NONE),
        key(KeyCode::Char('a'), KeyModifiers::NONE, KeyEventKind::Release),
        press(KeyCode::Enter),
    ];
    let events: Vec<InputEvent> = burst.iter().flat_map(translate).collect();
    assert_eq!(events.len(), 4);
    assert!(matches!(events[0], InputEvent::Key { key: Key::Char('a'), .. }));
    assert_eq!(events[1], InputEvent::Text("a".into()));
    assert!(matches!(events[2], InputEvent::PointerDown { .. }));
    assert!(matches!(events[3], InputEvent::Key { key: Key::Enter, .. }));
}
