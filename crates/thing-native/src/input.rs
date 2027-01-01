//! Pure event translation between `winit 0.30.13` and `thing-core::input::InputEvent`,
//! plus `--widget` resize/drag hit-testing and host hotkey interception.

use thing_core::input::{
    CursorShape, HostHints, InputEvent, Key as ThingKey, Modifiers, PointerButton, WheelUnit,
};
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta};
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};
use winit::window::{CursorIcon, ResizeDirection};

pub const WIDGET_RESIZE_BORDER_PX: f32 = 6.0;
pub const WIDGET_DRAG_TOP_PX: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostAction {
    ToggleDecorations,
    ToggleAlwaysOnTop,
    ReconnectOrReset,
    Exit,
    Paste,
    ConfirmAccept,
    ConfirmCancel,
    FocusNextTile,
    FocusPrevTile,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeyTranslation {
    pub host_action: Option<HostAction>,
    pub events: Vec<InputEvent>,
}

#[derive(Clone, Copy, Debug)]
pub struct KeyInput<'a> {
    pub logical_key: &'a WinitKey,
    pub text: Option<&'a str>,
    pub pressed: bool,
    pub repeat: bool,
}

impl<'a> From<&'a KeyEvent> for KeyInput<'a> {
    fn from(ev: &'a KeyEvent) -> Self {
        Self {
            logical_key: &ev.logical_key,
            text: ev.text.as_deref(),
            pressed: ev.state == ElementState::Pressed,
            repeat: ev.repeat,
        }
    }
}

pub fn translate_modifiers(state: ModifiersState) -> Modifiers {
    Modifiers {
        shift: state.shift_key(),
        ctrl: state.control_key(),
        alt: state.alt_key(),
        meta: state.super_key(),
    }
}

pub fn translate_mouse_button(button: MouseButton) -> Option<PointerButton> {
    match button {
        MouseButton::Left => Some(PointerButton::Primary),
        MouseButton::Right => Some(PointerButton::Secondary),
        MouseButton::Middle => Some(PointerButton::Middle),
        MouseButton::Back | MouseButton::Forward | MouseButton::Other(_) => None,
    }
}

pub fn physical_to_logical(pos: PhysicalPosition<f64>, scale_factor: f64) -> (f32, f32) {
    let s = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    ((pos.x / s) as f32, (pos.y / s) as f32)
}

pub fn translate_wheel(
    at_logical: (f32, f32),
    delta: MouseScrollDelta,
    scale_factor: f64,
    modifiers: Modifiers,
) -> InputEvent {
    let s = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor as f32
    } else {
        1.0
    };
    match delta {
        MouseScrollDelta::LineDelta(dx, dy) => InputEvent::Wheel {
            at: at_logical,
            delta: (-dx, -dy),
            unit: WheelUnit::Lines,
            modifiers,
        },
        MouseScrollDelta::PixelDelta(pos) => InputEvent::Wheel {
            at: at_logical,
            delta: (-(pos.x as f32) / s, -(pos.y as f32) / s),
            unit: WheelUnit::Units,
            modifiers,
        },
    }
}

pub fn translate_ime(ime: Ime) -> Option<InputEvent> {
    match ime {
        Ime::Enabled => None,
        Ime::Preedit(text, cursor) => Some(InputEvent::Compose {
            text,
            cursor: cursor.map(|(start, end)| (start as u32, end as u32)),
        }),
        Ime::Commit(text) => Some(InputEvent::Text(text)),
        Ime::Disabled => Some(InputEvent::Compose {
            text: String::new(),
            cursor: None,
        }),
    }
}

pub fn cursor_shape_to_winit(shape: CursorShape) -> CursorIcon {
    match shape {
        CursorShape::Default => CursorIcon::Default,
        CursorShape::Pointer => CursorIcon::Pointer,
        CursorShape::Text => CursorIcon::Text,
        CursorShape::EwResize => CursorIcon::EwResize,
        CursorShape::NsResize => CursorIcon::NsResize,
        CursorShape::Grab => CursorIcon::Grab,
        CursorShape::Grabbing => CursorIcon::Grabbing,
        CursorShape::Move => CursorIcon::Move,
        CursorShape::NotAllowed => CursorIcon::NotAllowed,
        CursorShape::Crosshair => CursorIcon::Crosshair,
        CursorShape::NeswResize => CursorIcon::NeswResize,
        CursorShape::NwseResize => CursorIcon::NwseResize,
    }
}

pub fn resize_direction_to_cursor(dir: ResizeDirection) -> CursorIcon {
    match dir {
        ResizeDirection::North | ResizeDirection::South => CursorIcon::NsResize,
        ResizeDirection::East | ResizeDirection::West => CursorIcon::EwResize,
        ResizeDirection::NorthWest | ResizeDirection::SouthEast => CursorIcon::NwseResize,
        ResizeDirection::NorthEast | ResizeDirection::SouthWest => CursorIcon::NeswResize,
    }
}

pub fn widget_resize_direction(
    pos_logical: (f32, f32),
    size_logical: (f32, f32),
) -> Option<ResizeDirection> {
    if size_logical.0 <= 0.0 || size_logical.1 <= 0.0 {
        return None;
    }
    let (x, y) = pos_logical;
    let (w, h) = size_logical;
    if x < 0.0 || y < 0.0 || x >= w || y >= h {
        return None;
    }
    let border = WIDGET_RESIZE_BORDER_PX;
    let left = x < border;
    let right = x >= (w - border);
    let top = y < border;
    let bottom = y >= (h - border);

    match (left, right, top, bottom) {
        (true, false, true, false) => Some(ResizeDirection::NorthWest),
        (false, true, true, false) => Some(ResizeDirection::NorthEast),
        (true, false, false, true) => Some(ResizeDirection::SouthWest),
        (false, true, false, true) => Some(ResizeDirection::SouthEast),
        (true, false, false, false) => Some(ResizeDirection::West),
        (false, true, false, false) => Some(ResizeDirection::East),
        (false, false, true, false) => Some(ResizeDirection::North),
        (false, false, false, true) => Some(ResizeDirection::South),
        _ => None,
    }
}

pub fn widget_should_drag_window(
    pos_logical: (f32, f32),
    modifiers: Modifiers,
    hints: HostHints,
) -> bool {
    widget_should_drag_window_in_region(pos_logical, modifiers, hints, WIDGET_DRAG_TOP_PX)
}

pub fn widget_should_drag_window_in_region(
    pos_logical: (f32, f32),
    modifiers: Modifiers,
    hints: HostHints,
    drag_top_px: f32,
) -> bool {
    if hints.wants_pointer_handler {
        return false;
    }
    if modifiers.alt {
        return true;
    }
    pos_logical.1 >= 0.0
        && pos_logical.1 < drag_top_px
        && hints.cursor_shape == CursorShape::Default
}

fn named_to_thing_key(named: NamedKey) -> Option<ThingKey> {
    match named {
        NamedKey::Enter => Some(ThingKey::Enter),
        NamedKey::Tab => Some(ThingKey::Tab),
        NamedKey::Backspace => Some(ThingKey::Backspace),
        NamedKey::Delete => Some(ThingKey::Delete),
        NamedKey::Escape => Some(ThingKey::Escape),
        NamedKey::ArrowLeft => Some(ThingKey::Left),
        NamedKey::ArrowRight => Some(ThingKey::Right),
        NamedKey::ArrowUp => Some(ThingKey::Up),
        NamedKey::ArrowDown => Some(ThingKey::Down),
        NamedKey::Home => Some(ThingKey::Home),
        NamedKey::End => Some(ThingKey::End),
        NamedKey::PageUp => Some(ThingKey::PageUp),
        NamedKey::PageDown => Some(ThingKey::PageDown),
        NamedKey::Insert => Some(ThingKey::Insert),
        NamedKey::Space => Some(ThingKey::Char(' ')),
        NamedKey::F1 => Some(ThingKey::F(1)),
        NamedKey::F2 => Some(ThingKey::F(2)),
        NamedKey::F3 => Some(ThingKey::F(3)),
        NamedKey::F4 => Some(ThingKey::F(4)),
        NamedKey::F5 => Some(ThingKey::F(5)),
        NamedKey::F6 => Some(ThingKey::F(6)),
        NamedKey::F7 => Some(ThingKey::F(7)),
        NamedKey::F8 => Some(ThingKey::F(8)),
        NamedKey::F9 => Some(ThingKey::F(9)),
        NamedKey::F10 => Some(ThingKey::F(10)),
        NamedKey::F11 => Some(ThingKey::F(11)),
        NamedKey::F12 => Some(ThingKey::F(12)),
        NamedKey::F13 => Some(ThingKey::F(13)),
        NamedKey::F14 => Some(ThingKey::F(14)),
        NamedKey::F15 => Some(ThingKey::F(15)),
        NamedKey::F16 => Some(ThingKey::F(16)),
        NamedKey::F17 => Some(ThingKey::F(17)),
        NamedKey::F18 => Some(ThingKey::F(18)),
        NamedKey::F19 => Some(ThingKey::F(19)),
        NamedKey::F20 => Some(ThingKey::F(20)),
        NamedKey::F21 => Some(ThingKey::F(21)),
        NamedKey::F22 => Some(ThingKey::F(22)),
        NamedKey::F23 => Some(ThingKey::F(23)),
        NamedKey::F24 => Some(ThingKey::F(24)),
        _ => None,
    }
}

pub fn translate_key(
    key: KeyInput<'_>,
    modifiers: Modifiers,
    confirming: bool,
) -> KeyTranslation {
    if !key.pressed {
        return KeyTranslation::default();
    }

    if !key.repeat {
        if confirming {
            match key.logical_key {
                WinitKey::Named(NamedKey::Enter)
                    if !modifiers.ctrl && !modifiers.alt && !modifiers.meta =>
                {
                    return KeyTranslation {
                        host_action: Some(HostAction::ConfirmAccept),
                        events: Vec::new(),
                    };
                }
                WinitKey::Named(NamedKey::Escape)
                    if !modifiers.ctrl && !modifiers.alt && !modifiers.meta =>
                {
                    return KeyTranslation {
                        host_action: Some(HostAction::ConfirmCancel),
                        events: Vec::new(),
                    };
                }
                _ => {}
            }
        }

        if let WinitKey::Named(NamedKey::F11) = key.logical_key {
            if !modifiers.ctrl && !modifiers.alt && !modifiers.meta && !modifiers.shift {
                return KeyTranslation {
                    host_action: Some(HostAction::ToggleDecorations),
                    events: Vec::new(),
                };
            }
        }

        if modifiers.ctrl && !modifiers.alt && !modifiers.meta {
            if let WinitKey::Named(NamedKey::Tab) = key.logical_key {
                return KeyTranslation {
                    host_action: Some(if modifiers.shift {
                        HostAction::FocusPrevTile
                    } else {
                        HostAction::FocusNextTile
                    }),
                    events: Vec::new(),
                };
            }
            if let WinitKey::Character(ch) = key.logical_key {
                if modifiers.shift {
                    if ch.eq_ignore_ascii_case("t") {
                        return KeyTranslation {
                            host_action: Some(HostAction::ToggleAlwaysOnTop),
                            events: Vec::new(),
                        };
                    }
                    if ch.eq_ignore_ascii_case("r") {
                        return KeyTranslation {
                            host_action: Some(HostAction::ReconnectOrReset),
                            events: Vec::new(),
                        };
                    }
                    if ch.eq_ignore_ascii_case("q") {
                        return KeyTranslation {
                            host_action: Some(HostAction::Exit),
                            events: Vec::new(),
                        };
                    }
                } else if ch.eq_ignore_ascii_case("v") {
                    return KeyTranslation {
                        host_action: Some(HostAction::Paste),
                        events: Vec::new(),
                    };
                }
            }
        }
    }

    let is_altgr = modifiers.ctrl && modifiers.alt && !modifiers.meta;
    let is_chord = (modifiers.ctrl || modifiers.alt || modifiers.meta) && !is_altgr;
    let mut events = Vec::new();
    match key.logical_key {
        WinitKey::Character(s) => {
            if let Some(ch) = s.chars().next() {
                events.push(InputEvent::Key {
                    key: ThingKey::Char(ch),
                    modifiers,
                    repeat: key.repeat,
                });
            }
            if !is_chord {
                if is_altgr {
                    if let Some(text) = key.text {
                        if !text.is_empty() && !text.chars().any(char::is_control) {
                            events.push(InputEvent::Text(text.to_owned()));
                        }
                    }
                } else {
                    let text = key.text.unwrap_or(s.as_str());
                    if !text.is_empty() && !text.chars().all(char::is_control) {
                        events.push(InputEvent::Text(text.to_owned()));
                    }
                }
            }
        }
        WinitKey::Named(named) => {
            if let Some(thing_key) = named_to_thing_key(*named) {
                events.push(InputEvent::Key {
                    key: thing_key,
                    modifiers,
                    repeat: key.repeat,
                });
                if *named == NamedKey::Space && !is_chord {
                    if is_altgr {
                        if let Some(text) = key.text {
                            if !text.is_empty() && !text.chars().any(char::is_control) {
                                events.push(InputEvent::Text(text.to_owned()));
                            }
                        }
                    } else {
                        let text = key.text.unwrap_or(" ");
                        if !text.is_empty() {
                            events.push(InputEvent::Text(text.to_owned()));
                        }
                    }
                }
            }
        }
        _ => {}
    }

    KeyTranslation {
        host_action: None,
        events,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::SmolStr;

    #[test]
    fn key_release_dropped_typing_emits_key_then_text_and_chords_drop_text() {
        let mods_none = Modifiers::default();
        let mods_ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };

        // Release dropped
        let rel = translate_key(
            KeyInput {
                logical_key: &WinitKey::Character(SmolStr::new("a")),
                text: Some("a"),
                pressed: false,
                repeat: false,
            },
            mods_none,
            false,
        );
        assert!(rel.events.is_empty());
        assert!(rel.host_action.is_none());

        // Typing key emits Key then Text
        let typed = translate_key(
            KeyInput {
                logical_key: &WinitKey::Character(SmolStr::new("A")),
                text: Some("A"),
                pressed: true,
                repeat: false,
            },
            Modifiers {
                shift: true,
                ..Default::default()
            },
            false,
        );
        assert_eq!(
            typed.events,
            vec![
                InputEvent::Key {
                    key: ThingKey::Char('A'),
                    modifiers: Modifiers {
                        shift: true,
                        ..Default::default()
                    },
                    repeat: false,
                },
                InputEvent::Text("A".into()),
            ]
        );

        // Ctrl+C emits Key only
        let chord = translate_key(
            KeyInput {
                logical_key: &WinitKey::Character(SmolStr::new("c")),
                text: Some("\x03"),
                pressed: true,
                repeat: false,
            },
            mods_ctrl,
            false,
        );
        assert_eq!(
            chord.events,
            vec![InputEvent::Key {
                key: ThingKey::Char('c'),
                modifiers: mods_ctrl,
                repeat: false,
            }]
        );

        // Enter emits Key only even if winit sets text: Some("\r")
        let enter = translate_key(
            KeyInput {
                logical_key: &WinitKey::Named(NamedKey::Enter),
                text: Some("\r"),
                pressed: true,
                repeat: false,
            },
            mods_none,
            false,
        );
        assert_eq!(
            enter.events,
            vec![InputEvent::Key {
                key: ThingKey::Enter,
                modifiers: mods_none,
                repeat: false,
            }]
        );
    }

    #[test]
    fn wheel_negates_signs_and_scales_physical_pixels() {
        let ev_lines = translate_wheel(
            (50.0, 60.0),
            MouseScrollDelta::LineDelta(1.0, -3.0),
            2.0,
            Modifiers::default(),
        );
        assert_eq!(
            ev_lines,
            InputEvent::Wheel {
                at: (50.0, 60.0),
                delta: (-1.0, 3.0),
                unit: WheelUnit::Lines,
                modifiers: Modifiers::default(),
            }
        );

        let ev_px = translate_wheel(
            (50.0, 60.0),
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(20.0, -40.0)),
            2.0,
            Modifiers::default(),
        );
        assert_eq!(
            ev_px,
            InputEvent::Wheel {
                at: (50.0, 60.0),
                delta: (-10.0, 20.0),
                unit: WheelUnit::Units,
                modifiers: Modifiers::default(),
            }
        );

        assert_eq!(
            physical_to_logical(PhysicalPosition::new(300.0, 150.0), 1.5),
            (200.0, 100.0)
        );
    }

    #[test]
    fn ime_utf8_offsets_and_widget_resize_edges() {
        assert_eq!(
            translate_ime(Ime::Preedit("あa".into(), Some((3, 4)))),
            Some(InputEvent::Compose {
                text: "あa".into(),
                cursor: Some((3, 4)),
            })
        );
        assert_eq!(
            translate_ime(Ime::Commit("確定".into())),
            Some(InputEvent::Text("確定".into()))
        );
        assert_eq!(
            translate_ime(Ime::Disabled),
            Some(InputEvent::Compose {
                text: String::new(),
                cursor: None,
            })
        );

        // Outer 6px edge returns ResizeDirection even when a full-window scroll root sets wants_pointer.
        assert_eq!(
            widget_resize_direction((2.0, 2.0), (400.0, 300.0)),
            Some(ResizeDirection::NorthWest)
        );
        assert_eq!(
            widget_resize_direction((396.0, 296.0), (400.0, 300.0)),
            Some(ResizeDirection::SouthEast)
        );
        assert_eq!(
            widget_resize_direction((200.0, 3.0), (400.0, 300.0)),
            Some(ResizeDirection::North)
        );
        assert_eq!(
            widget_resize_direction((200.0, 100.0), (400.0, 300.0)),
            None
        );

        let scroll_root_hints = HostHints {
            wants_pointer: true,
            wants_wheel: false,
            wants_pointer_handler: false,
            wants_keyboard: false,
            cursor_shape: CursorShape::Default,
            over_surface: true,
            dragging: false,
            drag_over_surface: false,
        };
        let button_hints = HostHints {
            wants_pointer: true,
            wants_wheel: false,
            wants_pointer_handler: false,
            wants_keyboard: false,
            cursor_shape: CursorShape::Pointer,
            over_surface: true,
            dragging: false,
            drag_over_surface: false,
        };
        assert!(widget_should_drag_window((200.0, 12.0), Modifiers::default(), scroll_root_hints));
        assert!(!widget_should_drag_window((200.0, 12.0), Modifiers::default(), button_hints));
        assert!(widget_should_drag_window(
            (200.0, 150.0),
            Modifiers { alt: true, ..Default::default() },
            button_hints,
        ));
        assert!(!widget_should_drag_window((200.0, 150.0), Modifiers::default(), scroll_root_hints));
    }

    #[test]
    fn altgr_chords_emit_text_while_ctrl_shortcuts_do_not() {
        let altgr = Modifiers {
            ctrl: true,
            alt: true,
            ..Default::default()
        };
        for ch in ["@", "€", "{", "}"] {
            let tr = translate_key(
                KeyInput {
                    logical_key: &WinitKey::Character(SmolStr::new(ch)),
                    text: Some(ch),
                    pressed: true,
                    repeat: false,
                },
                altgr,
                false,
            );
            assert!(tr.host_action.is_none());
            assert_eq!(
                tr.events,
                vec![
                    InputEvent::Key {
                        key: ThingKey::Char(ch.chars().next().unwrap()),
                        modifiers: altgr,
                        repeat: false,
                    },
                    InputEvent::Text(ch.to_owned()),
                ]
            );
        }

        // Ctrl+Alt without printable text (or with control text) must NOT synthesize Text.
        let ctrl_alt_none = translate_key(
            KeyInput {
                logical_key: &WinitKey::Character(SmolStr::new("f")),
                text: None,
                pressed: true,
                repeat: false,
            },
            altgr,
            false,
        );
        assert_eq!(ctrl_alt_none.events.len(), 1);

        let ctrl_c = translate_key(
            KeyInput {
                logical_key: &WinitKey::Character(SmolStr::new("c")),
                text: Some("\x03"),
                pressed: true,
                repeat: false,
            },
            Modifiers { ctrl: true, ..Default::default() },
            false,
        );
        assert_eq!(ctrl_c.events.len(), 1);
        assert!(matches!(ctrl_c.events[0], InputEvent::Key { .. }));
    }

    #[test]
    fn host_hotkeys_and_confirm_intercepts() {
        let ctrl_shift = Modifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        assert_eq!(
            translate_key(
                KeyInput {
                    logical_key: &WinitKey::Named(NamedKey::F11),
                    text: None,
                    pressed: true,
                    repeat: false,
                },
                Modifiers::default(),
                false,
            )
            .host_action,
            Some(HostAction::ToggleDecorations)
        );
        assert_eq!(
            translate_key(
                KeyInput {
                    logical_key: &WinitKey::Character(SmolStr::new("T")),
                    text: None,
                    pressed: true,
                    repeat: false,
                },
                ctrl_shift,
                false,
            )
            .host_action,
            Some(HostAction::ToggleAlwaysOnTop)
        );
        assert_eq!(
            translate_key(
                KeyInput {
                    logical_key: &WinitKey::Character(SmolStr::new("R")),
                    text: None,
                    pressed: true,
                    repeat: false,
                },
                ctrl_shift,
                false,
            )
            .host_action,
            Some(HostAction::ReconnectOrReset)
        );
        assert_eq!(
            translate_key(
                KeyInput {
                    logical_key: &WinitKey::Character(SmolStr::new("Q")),
                    text: None,
                    pressed: true,
                    repeat: false,
                },
                ctrl_shift,
                false,
            )
            .host_action,
            Some(HostAction::Exit)
        );
        assert_eq!(
            translate_key(
                KeyInput {
                    logical_key: &WinitKey::Character(SmolStr::new("v")),
                    text: None,
                    pressed: true,
                    repeat: false,
                },
                Modifiers {
                    ctrl: true,
                    ..Default::default()
                },
                false,
            )
            .host_action,
            Some(HostAction::Paste)
        );
        assert_eq!(
            translate_key(
                KeyInput {
                    logical_key: &WinitKey::Named(NamedKey::Enter),
                    text: Some("\r"),
                    pressed: true,
                    repeat: false,
                },
                Modifiers::default(),
                true,
            )
            .host_action,
            Some(HostAction::ConfirmAccept)
        );
        assert_eq!(
            translate_key(
                KeyInput {
                    logical_key: &WinitKey::Named(NamedKey::Escape),
                    text: None,
                    pressed: true,
                    repeat: false,
                },
                Modifiers::default(),
                true,
            )
            .host_action,
            Some(HostAction::ConfirmCancel)
        );
        assert_eq!(
            translate_key(
                KeyInput {
                    logical_key: &WinitKey::Named(NamedKey::Tab),
                    text: None,
                    pressed: true,
                    repeat: false,
                },
                Modifiers { ctrl: true, ..Default::default() },
                false,
            )
            .host_action,
            Some(HostAction::FocusNextTile)
        );
        assert_eq!(
            translate_key(
                KeyInput {
                    logical_key: &WinitKey::Named(NamedKey::Tab),
                    text: None,
                    pressed: true,
                    repeat: false,
                },
                ctrl_shift,
                false,
            )
            .host_action,
            Some(HostAction::FocusPrevTile)
        );
        assert!(widget_should_drag_window_in_region(
            (300.0, 36.0),
            Modifiers::default(),
            HostHints::default(),
            60.0,
        ));
    }

    #[test]
    fn widget_drag_blocked_by_wants_pointer_handler_in_top_region_and_with_alt() {
        let canvas_hints = HostHints {
            wants_pointer: true,
            wants_wheel: false,
            wants_pointer_handler: true,
            wants_keyboard: false,
            cursor_shape: CursorShape::Default,
            over_surface: true,
            dragging: false,
            drag_over_surface: false,
        };
        let plain_hints = HostHints {
            wants_pointer: true,
            wants_wheel: false,
            wants_pointer_handler: false,
            wants_keyboard: false,
            cursor_shape: CursorShape::Default,
            over_surface: true,
            dragging: false,
            drag_over_surface: false,
        };
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };

        // Top-24px drag is blocked when wants_pointer_handler is true, allowed when false.
        assert!(!widget_should_drag_window_in_region(
            (100.0, 12.0),
            Modifiers::default(),
            canvas_hints,
            WIDGET_DRAG_TOP_PX,
        ));
        assert!(widget_should_drag_window_in_region(
            (100.0, 12.0),
            Modifiers::default(),
            plain_hints,
            WIDGET_DRAG_TOP_PX,
        ));

        // Alt+drag is ALSO blocked when wants_pointer_handler is true, allowed when false.
        assert!(!widget_should_drag_window_in_region(
            (200.0, 150.0),
            alt,
            canvas_hints,
            WIDGET_DRAG_TOP_PX,
        ));
        assert!(widget_should_drag_window_in_region(
            (200.0, 150.0),
            alt,
            plain_hints,
            WIDGET_DRAG_TOP_PX,
        ));
    }

    #[test]
    fn cursor_shape_to_winit_maps_all_12_variants() {
        let pairs = [
            (CursorShape::Default, CursorIcon::Default),
            (CursorShape::Pointer, CursorIcon::Pointer),
            (CursorShape::Text, CursorIcon::Text),
            (CursorShape::EwResize, CursorIcon::EwResize),
            (CursorShape::NsResize, CursorIcon::NsResize),
            (CursorShape::Grab, CursorIcon::Grab),
            (CursorShape::Grabbing, CursorIcon::Grabbing),
            (CursorShape::Move, CursorIcon::Move),
            (CursorShape::NotAllowed, CursorIcon::NotAllowed),
            (CursorShape::Crosshair, CursorIcon::Crosshair),
            (CursorShape::NeswResize, CursorIcon::NeswResize),
            (CursorShape::NwseResize, CursorIcon::NwseResize),
        ];
        for (i, (shape, icon)) in pairs.iter().enumerate() {
            assert_eq!(*shape as usize, i);
            assert_eq!(cursor_shape_to_winit(*shape), *icon);
        }
    }
}
