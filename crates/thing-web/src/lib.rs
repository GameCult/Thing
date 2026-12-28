//! Thin WebAssembly host over `thing-core`, `thing-state`, `thing-contract::wire::ws`,
//! and `skrifa` glyph outline extraction.
//!
//! All state, layout, shaping, editing, hit-testing, and WS frame decoding stay in Rust;
//! JS only paints Canvas 2D commands, bridges DOM/IME events, and moves raw WS binary frames.

mod glyphs;

use std::io::Cursor;
use std::sync::{Arc, Mutex};

use cultcache_rs::check_payload_depth;
use thing_contract::wire::ws;
use thing_contract::{
    CommandId, NodeId, ProviderId, RecordKey, Rgba, SchemaId, provider_of_surface_key,
};
use thing_core::command::{HostEffect, Resume};
use thing_core::diagnostic::Code;
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton, WheelUnit};
use thing_core::layout::{CellStyle, Constraint, FontId, Leaf, Measure, Metrics, Run, TextLayout, TextRequest};
use thing_core::port::{Address, IdSource, Record};
use thing_core::render::RenderCommand;
use thing_core::text::PixelMeasure;
use thing_core::theme::{TextStyle, Theme};
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_state::RecordStore;
use wasm_bindgen::prelude::*;

use glyphs::GlyphCache;

pub const CMD_FILL_RECT: u32 = 0;
pub const CMD_STROKE_RECT: u32 = 1;
pub const CMD_TEXT: u32 = 2;
pub const CMD_IMAGE: u32 = 3;
pub const CMD_CLIP_PUSH: u32 = 4;
pub const CMD_CLIP_POP: u32 = 5;
pub const CMD_POLYLINE: u32 = 6;
pub const CMD_POLYGON: u32 = 7;
pub const CMD_EMBED: u32 = 8;

pub const EFFECT_OPEN_SURFACE: u32 = 0;
pub const EFFECT_OPEN_EXTERNAL: u32 = 1;

pub const CURSOR_DEFAULT: u32 = 0;
pub const CURSOR_POINTER: u32 = 1;
pub const CURSOR_TEXT: u32 = 2;
pub const CURSOR_EW_RESIZE: u32 = 3;
pub const CURSOR_NS_RESIZE: u32 = 4;

pub const MOD_SHIFT: u32 = 1;
pub const MOD_CTRL: u32 = 2;
pub const MOD_ALT: u32 = 4;
pub const MOD_META: u32 = 8;

pub const BUTTON_PRIMARY: u32 = 0;
pub const BUTTON_SECONDARY: u32 = 1;
pub const BUTTON_MIDDLE: u32 = 2;

pub const WHEEL_UNITS: u32 = 0;
pub const WHEEL_LINES: u32 = 1;

pub const KEY_CHAR: u32 = 0;
pub const KEY_ENTER: u32 = 1;
pub const KEY_TAB: u32 = 2;
pub const KEY_BACKSPACE: u32 = 3;
pub const KEY_DELETE: u32 = 4;
pub const KEY_ESCAPE: u32 = 5;
pub const KEY_LEFT: u32 = 6;
pub const KEY_RIGHT: u32 = 7;
pub const KEY_UP: u32 = 8;
pub const KEY_DOWN: u32 = 9;
pub const KEY_HOME: u32 = 10;
pub const KEY_END: u32 = 11;
pub const KEY_PAGE_UP: u32 = 12;
pub const KEY_PAGE_DOWN: u32 = 13;
pub const KEY_INSERT: u32 = 14;
pub const KEY_F: u32 = 15;

#[derive(Clone)]
struct SharedPixels(Arc<Mutex<PixelMeasure>>);

impl Measure for SharedPixels {
    fn set_theme(&mut self, theme: &Theme) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).set_theme(theme);
    }

    fn measure(&mut self, leaf: &Leaf, constraint: Constraint) -> (f32, f32) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).measure(leaf, constraint)
    }

    fn text(&mut self, request: &TextRequest, width: f32) -> TextLayout {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).text(request, width)
    }
}

#[derive(Default)]
struct SeqIds(u128);

impl IdSource for SeqIds {
    fn fill(&mut self, bytes: &mut [u8; 16]) {
        self.0 = self.0.wrapping_add(1);
        *bytes = self.0.to_be_bytes();
    }
}

fn pack_rgba(c: Rgba) -> u32 {
    (u32::from(c.r) << 24) | (u32::from(c.g) << 16) | (u32::from(c.b) << 8) | u32::from(c.a)
}

fn unpack_rgba(packed: u32) -> Rgba {
    Rgba {
        r: (packed >> 24) as u8,
        g: (packed >> 16) as u8,
        b: (packed >> 8) as u8,
        a: packed as u8,
    }
}

fn diag_code(code: Code) -> u32 {
    match code {
        Code::DecodeRefused => 0,
        Code::UnresolvedUse => 1,
        Code::CompositionCycle => 2,
        Code::CompositionInvalid => 3,
        Code::UndeclaredCommand => 4,
        Code::DuplicateNodeId => 5,
        Code::UnboundParam => 6,
        Code::ExpansionLimit => 7,
        Code::TooDeepToResolve => 8,
        Code::BindSchemaMismatch => 9,
        Code::AssetMissing => 10,
        Code::BindMemberMissing => 11,
        Code::BindTypeMismatch => 12,
        Code::RepeatKeyDuplicate => 13,
        Code::StaleVersionIgnored => 14,
        Code::StyleValueInvalid => 15,
        Code::LayoutOutOfRange => 16,
        Code::OverlayAnchorMissing => 17,
        Code::ThemeTokenUnknown => 18,
        Code::MalformedResult => 19,
        Code::UnknownInvocation => 20,
        Code::ResultAfterTerminal => 21,
        Code::InvocationTimedOut => 22,
        Code::CaptureUnavailable => 23,
        Code::CaptureUndeclared => 24,
        Code::ActivationRefused => 25,
        Code::ActivationBlocked => 26,
    }
}

fn decode_modifiers(bits: u32) -> Result<Modifiers, String> {
    if (bits & !0xF) != 0 {
        return Err("invalid modifier flags".into());
    }
    Ok(Modifiers {
        shift: (bits & MOD_SHIFT) != 0,
        ctrl: (bits & MOD_CTRL) != 0,
        alt: (bits & MOD_ALT) != 0,
        meta: (bits & MOD_META) != 0,
    })
}

fn decode_button(button: u32) -> Result<PointerButton, String> {
    match button {
        BUTTON_PRIMARY => Ok(PointerButton::Primary),
        BUTTON_SECONDARY => Ok(PointerButton::Secondary),
        BUTTON_MIDDLE => Ok(PointerButton::Middle),
        _ => Err("invalid pointer button".into()),
    }
}

fn decode_wheel_unit(unit: u32) -> Result<WheelUnit, String> {
    match unit {
        WHEEL_UNITS => Ok(WheelUnit::Units),
        WHEEL_LINES => Ok(WheelUnit::Lines),
        _ => Err("invalid wheel unit".into()),
    }
}

fn decode_key(key_kind: u32, key_code: u32) -> Result<Key, String> {
    match key_kind {
        KEY_CHAR => char::from_u32(key_code)
            .map(Key::Char)
            .ok_or_else(|| "invalid Unicode scalar value in key_code".into()),
        KEY_ENTER => Ok(Key::Enter),
        KEY_TAB => Ok(Key::Tab),
        KEY_BACKSPACE => Ok(Key::Backspace),
        KEY_DELETE => Ok(Key::Delete),
        KEY_ESCAPE => Ok(Key::Escape),
        KEY_LEFT => Ok(Key::Left),
        KEY_RIGHT => Ok(Key::Right),
        KEY_UP => Ok(Key::Up),
        KEY_DOWN => Ok(Key::Down),
        KEY_HOME => Ok(Key::Home),
        KEY_END => Ok(Key::End),
        KEY_PAGE_UP => Ok(Key::PageUp),
        KEY_PAGE_DOWN => Ok(Key::PageDown),
        KEY_INSERT => Ok(Key::Insert),
        KEY_F => {
            if (1..=255).contains(&key_code) {
                Ok(Key::F(key_code as u8))
            } else {
                Err("function key index must be 1..=255".into())
            }
        }
        _ => Err("invalid key_kind".into()),
    }
}

/// Convert a UTF-16 code-unit offset inside `text` to a clamped UTF-8 byte offset.
pub fn utf16_to_utf8_offset(text: &str, utf16_offset: u32) -> u32 {
    let mut utf16_seen = 0u32;
    let target = utf16_offset;
    for (byte_idx, ch) in text.char_indices() {
        if utf16_seen >= target {
            return byte_idx as u32;
        }
        utf16_seen = utf16_seen.saturating_add(ch.len_utf16() as u32);
    }
    text.len() as u32
}

/// Convert a UTF-8 byte offset inside `text` to a UTF-16 code-unit offset.
pub fn utf8_to_utf16_offset(text: &str, utf8_offset: u32) -> u32 {
    let clamped = (utf8_offset as usize).min(text.len());
    let mut boundary = clamped;
    while boundary > 0 && !text.is_char_boundary(boundary) {
        boundary -= 1;
    }
    text[..boundary].encode_utf16().count() as u32
}

fn push_bytes(arena: &mut Vec<u8>, slice: &[u8]) -> Result<(u32, u32), String> {
    if slice.is_empty() {
        return Ok((0, 0));
    }
    let off = u32::try_from(arena.len()).map_err(|_| "frame byte arena overflow".to_string())?;
    let len = u32::try_from(slice.len()).map_err(|_| "frame byte slice overflow".to_string())?;
    arena.extend_from_slice(slice);
    Ok((off, len))
}

fn push_str(arena: &mut Vec<u8>, s: &str) -> Result<(u32, u32), String> {
    push_bytes(arena, s.as_bytes())
}

fn verify_contract_record(provider_id: &str, record_key: &str, record: &Record) -> Result<(), String> {
    match record {
        Record::Surface(doc) => {
            if doc.provider_id.as_str() != provider_id {
                return Err(format!(
                    "surface provider_id {:?} does not match frame provider {:?}",
                    doc.provider_id.as_str(),
                    provider_id
                ));
            }
            if doc.record_key() != record_key {
                return Err(format!(
                    "surface record_key {:?} does not match frame key {:?}",
                    doc.record_key(),
                    record_key
                ));
            }
            Ok(())
        }
        Record::Composition(doc) => {
            if doc.publisher != provider_id {
                return Err(format!(
                    "composition publisher {:?} does not match frame provider {:?}",
                    doc.publisher, provider_id
                ));
            }
            if doc.record_key() != record_key {
                return Err(format!(
                    "composition record_key {:?} does not match frame key {:?}",
                    doc.record_key(),
                    record_key
                ));
            }
            Ok(())
        }
        Record::Catalog(doc) => {
            if doc.provider_id.as_str() != provider_id {
                return Err(format!(
                    "catalog provider_id {:?} does not match frame provider {:?}",
                    doc.provider_id.as_str(),
                    provider_id
                ));
            }
            if doc.record_key() != record_key {
                return Err(format!(
                    "catalog record_key {:?} does not match frame key {:?}",
                    doc.record_key(),
                    record_key
                ));
            }
            Ok(())
        }
        Record::Result(doc) => {
            if doc.record_key() != record_key {
                return Err(format!(
                    "result record_key {:?} does not match frame key {:?}",
                    doc.record_key(),
                    record_key
                ));
            }
            Ok(())
        }
        Record::State { .. } => Err("state record is not a contract record".into()),
    }
}

fn check_now_ms(now_ms: f64) -> Result<i64, String> {
    if !now_ms.is_finite() {
        return Err("now_ms must be finite".into());
    }
    Ok(now_ms.trunc() as i64)
}

#[allow(clippy::too_many_arguments)]
fn build_theme(
    scrollbar: f32,
    color_names: &str,
    color_rgba: &[u32],
    style_names: &str,
    style_rgba: &[u32],
    style_fonts: &[i32],
    style_sizes: &[f32],
    style_flags: &[u8],
) -> Result<Theme, String> {
    if !scrollbar.is_finite() {
        return Err("scrollbar must be finite".into());
    }
    let mut theme = Theme::std();
    if scrollbar >= 0.0 {
        theme.scrollbar = scrollbar;
    }
    let c_names: Vec<&str> = if color_names.is_empty() {
        Vec::new()
    } else {
        color_names.split('\0').collect()
    };
    if c_names.len() != color_rgba.len() {
        return Err("color_names and color_rgba lengths differ".into());
    }
    for (name, &rgba) in c_names.into_iter().zip(color_rgba.iter()) {
        theme.colors.insert(name.to_owned(), unpack_rgba(rgba));
    }

    let s_names: Vec<&str> = if style_names.is_empty() {
        Vec::new()
    } else {
        style_names.split('\0').collect()
    };
    let n_styles = s_names.len();
    if style_rgba.len() != n_styles
        || style_fonts.len() != n_styles
        || style_sizes.len() != n_styles
        || style_flags.len() != n_styles
    {
        return Err("style array lengths differ".into());
    }
    for i in 0..n_styles {
        let size = style_sizes[i];
        if !size.is_finite() || size <= 0.0 {
            return Err("theme style size must be finite and positive".into());
        }
        let font = if style_fonts[i] >= 0 {
            Some(FontId(style_fonts[i] as u32))
        } else {
            None
        };
        let flags = style_flags[i];
        theme.text.insert(
            s_names[i].to_owned(),
            TextStyle {
                color: unpack_rgba(style_rgba[i]),
                font,
                size,
                cells: CellStyle {
                    bold: (flags & 1) != 0,
                    italic: (flags & 2) != 0,
                    underline: (flags & 4) != 0,
                },
            },
        );
    }
    Ok(theme)
}

#[wasm_bindgen]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebConfirming {
    surface: String,
    node: String,
    command: String,
    text: String,
}

#[wasm_bindgen]
impl WebConfirming {
    #[wasm_bindgen(getter)]
    pub fn surface(&self) -> String {
        self.surface.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn node(&self) -> String {
        self.node.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn command(&self) -> String {
        self.command.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn text(&self) -> String {
        self.text.clone()
    }
}

/// Owned, packed frame snapshot returned to JS. Every getter copies out owned `Vec<T>` arrays
/// so mid-draw `glyph_outline()` calls can never detach a linear-memory typed-array view.
#[wasm_bindgen]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WebFrame {
    cmd_kinds: Vec<u32>,
    cmd_colors: Vec<u32>,
    cmd_floats: Vec<f32>,
    cmd_spans: Vec<u32>,
    glyph_ids: Vec<u32>,
    glyph_xy: Vec<f32>,
    points_xy: Vec<f32>,
    bytes: Vec<u8>,
    outbound_spans: Vec<u32>,
    effect_kinds: Vec<u32>,
    effect_spans: Vec<u32>,
    diag_codes: Vec<u32>,
    diag_spans: Vec<u32>,
    has_next_wake: bool,
    next_wake_ms: i64,
    has_clipboard: bool,
    clipboard_text: String,
    wants_pointer: bool,
    wants_keyboard: bool,
    cursor_shape: u32,
    is_confirming: bool,
    ime_active: bool,
    ime_multiline: bool,
    ime_caret_x: f32,
    ime_caret_y: f32,
    ime_caret_w: f32,
    ime_caret_h: f32,
    ime_node: String,
    ime_text: String,
    ime_selection_start: u32,
    ime_selection_end: u32,
    ime_has_composition: bool,
    ime_composition_start: u32,
    ime_composition_end: u32,
}

#[wasm_bindgen]
impl WebFrame {
    pub fn commands_len(&self) -> u32 {
        self.cmd_kinds.len() as u32
    }

    pub fn cmd_kinds(&self) -> Vec<u32> {
        self.cmd_kinds.clone()
    }

    pub fn cmd_colors(&self) -> Vec<u32> {
        self.cmd_colors.clone()
    }

    pub fn cmd_floats(&self) -> Vec<f32> {
        self.cmd_floats.clone()
    }

    pub fn cmd_spans(&self) -> Vec<u32> {
        self.cmd_spans.clone()
    }

    pub fn glyph_ids(&self) -> Vec<u32> {
        self.glyph_ids.clone()
    }

    pub fn glyph_xy(&self) -> Vec<f32> {
        self.glyph_xy.clone()
    }

    pub fn points_xy(&self) -> Vec<f32> {
        self.points_xy.clone()
    }

    pub fn bytes(&self) -> Vec<u8> {
        self.bytes.clone()
    }

    pub fn outbound_spans(&self) -> Vec<u32> {
        self.outbound_spans.clone()
    }

    pub fn effect_kinds(&self) -> Vec<u32> {
        self.effect_kinds.clone()
    }

    pub fn effect_spans(&self) -> Vec<u32> {
        self.effect_spans.clone()
    }

    pub fn diag_codes(&self) -> Vec<u32> {
        self.diag_codes.clone()
    }

    pub fn diag_spans(&self) -> Vec<u32> {
        self.diag_spans.clone()
    }

    pub fn has_next_wake(&self) -> bool {
        self.has_next_wake
    }

    pub fn next_wake_ms(&self) -> f64 {
        self.next_wake_ms as f64
    }

    pub fn has_clipboard(&self) -> bool {
        self.has_clipboard
    }

    pub fn clipboard_text(&self) -> String {
        self.clipboard_text.clone()
    }

    pub fn wants_pointer(&self) -> bool {
        self.wants_pointer
    }

    pub fn wants_keyboard(&self) -> bool {
        self.wants_keyboard
    }

    pub fn cursor_shape(&self) -> u32 {
        self.cursor_shape
    }

    pub fn is_confirming(&self) -> bool {
        self.is_confirming
    }

    pub fn ime_active(&self) -> bool {
        self.ime_active
    }

    pub fn ime_multiline(&self) -> bool {
        self.ime_multiline
    }

    pub fn ime_caret_x(&self) -> f32 {
        self.ime_caret_x
    }

    pub fn ime_caret_y(&self) -> f32 {
        self.ime_caret_y
    }

    pub fn ime_caret_w(&self) -> f32 {
        self.ime_caret_w
    }

    pub fn ime_caret_h(&self) -> f32 {
        self.ime_caret_h
    }

    pub fn ime_node(&self) -> String {
        self.ime_node.clone()
    }

    pub fn ime_text(&self) -> String {
        self.ime_text.clone()
    }

    pub fn ime_selection_start(&self) -> u32 {
        self.ime_selection_start
    }

    pub fn ime_selection_end(&self) -> u32 {
        self.ime_selection_end
    }

    pub fn ime_has_composition(&self) -> bool {
        self.ime_has_composition
    }

    pub fn ime_composition_start(&self) -> u32 {
        self.ime_composition_start
    }

    pub fn ime_composition_end(&self) -> u32 {
        self.ime_composition_end
    }
}

/// Pure-Rust web host (zero `JsValue`, rlib-testable).
pub struct WebHost {
    client: String,
    timeout_ms: u32,
    core: Core,
    pixels: SharedPixels,
    theme: Theme,
    store: RecordStore,
    ids: SeqIds,
    pending: Vec<InputEvent>,
    glyphs: GlyphCache,
}

impl WebHost {
    pub fn new(client: impl Into<String>, timeout_ms: u32) -> Self {
        let client = client.into();
        let pixels = SharedPixels(Arc::new(Mutex::new(PixelMeasure::new())));
        let theme = Theme::std();
        let mut config = Config::new(Metrics::Pixels, client.clone());
        if timeout_ms > 0 {
            config.invocation_timeout_ms = timeout_ms;
        }
        let core = Core::new(config, Box::new(pixels.clone()));
        Self {
            client,
            timeout_ms,
            core,
            pixels,
            theme,
            store: RecordStore::new(),
            ids: SeqIds::default(),
            pending: Vec::new(),
            glyphs: GlyphCache::default(),
        }
    }

    pub fn register_font(&mut self, bytes: Vec<u8>, wght: f32, wdth: f32, slnt: f32) -> Result<u32, String> {
        if glyphs::parse_upem(&bytes).is_none() {
            return Err("invalid font bytes or zero units_per_em".into());
        }
        let mut guard = self.pixels.0.lock().unwrap_or_else(|e| e.into_inner());
        let id = guard.register_font(bytes, wght, wdth, slnt).map_err(|e| e.to_string())?;
        Ok(id.0)
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme.clone();
        self.core.set_theme(theme);
    }

    /// Decode and apply one inbound binary WebSocket frame (`0x01..=0x05`).
    /// Returns `true` when the frame mutated store state or surface selection.
    pub fn apply_ws_frame(&mut self, bytes: &[u8]) -> Result<bool, String> {
        let frame = ws::decode(bytes).map_err(|e| e.to_string())?;
        match frame {
            ws::Frame::SchemaCatalog { schema_name, members } => self
                .store
                .register_schema(SchemaId::new(schema_name), members)
                .map_err(|e| e.to_string()),
            ws::Frame::AdmitContract {
                provider_id,
                schema_name,
                record_key,
                stored_at,
                payload,
            } => {
                let address = Address {
                    provider: ProviderId::new(&provider_id),
                    schema: SchemaId::new(&schema_name),
                    key: RecordKey::new(&record_key),
                };
                self.store.admit_contract(address, payload, &stored_at, |record| {
                    verify_contract_record(&provider_id, &record_key, record)
                });
                Ok(true)
            }
            ws::Frame::AdmitState {
                provider_id,
                schema_name,
                record_key,
                payload,
            } => {
                let address = Address {
                    provider: ProviderId::new(provider_id),
                    schema: SchemaId::new(schema_name),
                    key: RecordKey::new(record_key),
                };
                self.store.admit_registered_state(address, payload);
                Ok(true)
            }
            ws::Frame::RemoveRecord {
                provider_id,
                schema_name,
                record_key,
            } => {
                let address = Address {
                    provider: ProviderId::new(provider_id),
                    schema: SchemaId::new(schema_name),
                    key: RecordKey::new(record_key),
                };
                self.store.remove(&address);
                Ok(true)
            }
            ws::Frame::MountSurface {
                provider_id,
                surface_key,
            } => {
                let Some(key_provider) = provider_of_surface_key(&surface_key) else {
                    return Err(format!("invalid surface key {surface_key:?}"));
                };
                if key_provider != provider_id {
                    return Err(format!(
                        "surface key provider {key_provider:?} does not match frame provider {provider_id:?}"
                    ));
                }
                self.core.show(ProviderId::new(provider_id), RecordKey::new(surface_key));
                Ok(true)
            }
            ws::Frame::CommandInvocation { .. } => {
                Err("inbound CommandInvocation (0x10) frame is invalid on client".into())
            }
        }
    }

    /// Rebuild `Core` and `RecordStore` from scratch on WebSocket reconnect while retaining
    /// loaded fonts (`SharedPixels`) and `Theme` so `Ledger` and `RecordStore` never desync.
    pub fn reset_store(&mut self) {
        let mut config = Config::new(Metrics::Pixels, self.client.clone());
        if self.timeout_ms > 0 {
            config.invocation_timeout_ms = self.timeout_ms;
        }
        let mut core = Core::new(config, Box::new(self.pixels.clone()));
        core.set_theme(self.theme.clone());
        self.core = core;
        self.store = RecordStore::new();
        self.pending.clear();
    }

    pub fn show_surface_key(&mut self, key: &str) -> Result<(), String> {
        let Some(provider) = provider_of_surface_key(key) else {
            return Err(format!("invalid surface key {key:?}"));
        };
        self.core.show(ProviderId::new(provider), RecordKey::new(key));
        Ok(())
    }

    pub fn clear_surface(&mut self) {
        self.core.clear_surface();
    }

    pub fn push_key(&mut self, key_kind: u32, key_code: u32, modifiers: u32, repeat: bool) -> Result<(), String> {
        self.pending.push(InputEvent::Key {
            key: decode_key(key_kind, key_code)?,
            modifiers: decode_modifiers(modifiers)?,
            repeat,
        });
        Ok(())
    }

    pub fn push_text(&mut self, text: String) {
        self.pending.push(InputEvent::Text(text));
    }

    pub fn push_compose(
        &mut self,
        text: String,
        has_cursor: bool,
        cursor_start_utf16: u32,
        cursor_end_utf16: u32,
    ) {
        let cursor = if has_cursor {
            let start = utf16_to_utf8_offset(&text, cursor_start_utf16);
            let end = utf16_to_utf8_offset(&text, cursor_end_utf16);
            Some((start.min(end), start.max(end)))
        } else {
            None
        };
        self.pending.push(InputEvent::Compose { text, cursor });
    }

    pub fn push_pointer_down(&mut self, x: f32, y: f32, button: u32, modifiers: u32) -> Result<(), String> {
        if !x.is_finite() || !y.is_finite() {
            return Err("pointer coordinates must be finite".into());
        }
        self.pending.push(InputEvent::PointerDown {
            at: (x, y),
            button: decode_button(button)?,
            modifiers: decode_modifiers(modifiers)?,
        });
        Ok(())
    }

    pub fn push_pointer_move(&mut self, x: f32, y: f32, modifiers: u32) -> Result<(), String> {
        if !x.is_finite() || !y.is_finite() {
            return Err("pointer coordinates must be finite".into());
        }
        self.pending.push(InputEvent::PointerMove {
            at: (x, y),
            modifiers: decode_modifiers(modifiers)?,
        });
        Ok(())
    }

    pub fn push_pointer_up(&mut self, x: f32, y: f32, button: u32, modifiers: u32) -> Result<(), String> {
        if !x.is_finite() || !y.is_finite() {
            return Err("pointer coordinates must be finite".into());
        }
        self.pending.push(InputEvent::PointerUp {
            at: (x, y),
            button: decode_button(button)?,
            modifiers: decode_modifiers(modifiers)?,
        });
        Ok(())
    }

    pub fn push_pointer_cancel(&mut self) {
        self.pending.push(InputEvent::PointerCancel);
    }

    pub fn push_wheel(
        &mut self,
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
        wheel_unit: u32,
        modifiers: u32,
    ) -> Result<(), String> {
        if !x.is_finite() || !y.is_finite() || !dx.is_finite() || !dy.is_finite() {
            return Err("wheel coordinates and deltas must be finite".into());
        }
        self.pending.push(InputEvent::Wheel {
            at: (x, y),
            delta: (dx, dy),
            unit: decode_wheel_unit(wheel_unit)?,
            modifiers: decode_modifiers(modifiers)?,
        });
        Ok(())
    }

    pub fn push_focus(&mut self, focused: bool) {
        self.pending.push(InputEvent::Focus(focused));
    }

    pub fn confirm(&mut self, accept: bool, now_ms: i64) {
        self.core.confirm(
            accept,
            Timestamp(now_ms),
            Ports { state: &mut self.store, ids: &mut self.ids },
        );
    }

    pub fn confirming(&self) -> Option<WebConfirming> {
        self.core.confirming().map(|c| WebConfirming {
            surface: c.surface.clone(),
            node: c.node.as_str().to_owned(),
            command: c.command.as_str().to_owned(),
            text: c.text.clone(),
        })
    }

    pub fn resume(&mut self, resume_bytes: &[u8], now_ms: i64) -> Result<(), String> {
        if resume_bytes.is_empty() {
            return Err("empty resume token".into());
        }
        check_payload_depth(resume_bytes).map_err(|e| format!("resume token depth refused: {e}"))?;
        let mut cursor = Cursor::new(resume_bytes);
        let (surface_key, command, source, items): (String, String, String, Vec<String>) =
            rmp_serde::from_read(&mut cursor).map_err(|e| format!("malformed resume token: {e}"))?;
        if cursor.position() as usize != resume_bytes.len() {
            return Err("trailing bytes in resume token".into());
        }
        let resume = Resume {
            surface_key,
            command: CommandId::new(command),
            source: NodeId::new(source),
            items,
        };
        self.core.resume(
            &resume,
            Timestamp(now_ms),
            Ports { state: &mut self.store, ids: &mut self.ids },
        );
        Ok(())
    }

    pub fn frame(&mut self, now_ms: i64, viewport_w: f32, viewport_h: f32, scale: f32) -> Result<WebFrame, String> {
        if !viewport_w.is_finite() || !viewport_h.is_finite() || !scale.is_finite() {
            return Err("viewport and scale must be finite".into());
        }
        let events = std::mem::take(&mut self.pending);
        let output = self.core.frame(
            FrameInput {
                now: Timestamp(now_ms),
                viewport: (viewport_w, viewport_h),
                scale,
                events,
            },
            Ports { state: &mut self.store, ids: &mut self.ids },
        );
        let hints = self.core.host_hints(None);

        let mut frame = WebFrame::default();
        for cmd in output.commands {
            match cmd {
                RenderCommand::FillRect { rect, radius, color } => {
                    frame.cmd_kinds.push(CMD_FILL_RECT);
                    frame.cmd_colors.push(pack_rgba(color));
                    frame.cmd_floats.extend_from_slice(&[rect.x, rect.y, rect.w, rect.h, radius, 0.0]);
                    frame.cmd_spans.extend_from_slice(&[0, 0, 0, 0]);
                }
                RenderCommand::StrokeRect { rect, radius, width, color } => {
                    frame.cmd_kinds.push(CMD_STROKE_RECT);
                    frame.cmd_colors.push(pack_rgba(color));
                    frame.cmd_floats.extend_from_slice(&[rect.x, rect.y, rect.w, rect.h, radius, width]);
                    frame.cmd_spans.extend_from_slice(&[0, 0, 0, 0]);
                }
                RenderCommand::Text { origin, run, color } => match run {
                    Run::Glyphs { font, size, glyphs } => {
                        let len1 = u32::try_from(glyphs.len()).map_err(|_| "glyph count overflow".to_string())?;
                        let off1 = if len1 == 0 {
                            0
                        } else {
                            u32::try_from(frame.glyph_ids.len()).map_err(|_| "glyph offset overflow".to_string())?
                        };
                        for g in glyphs {
                            frame.glyph_ids.push(g.id);
                            frame.glyph_xy.extend_from_slice(&[g.x, g.y]);
                        }
                        frame.cmd_kinds.push(CMD_TEXT);
                        frame.cmd_colors.push(pack_rgba(color));
                        frame.cmd_floats.extend_from_slice(&[origin.0, origin.1, 0.0, 0.0, size, 0.0]);
                        frame.cmd_spans.extend_from_slice(&[off1, len1, font.0, 0]);
                    }
                    Run::Cells { .. } => {
                        return Err("unexpected cell text run in Pixels host".into());
                    }
                },
                RenderCommand::Image { rect, uri, alt } => {
                    let (off1, len1) = push_str(&mut frame.bytes, &uri)?;
                    let (off2, len2) = push_str(&mut frame.bytes, &alt)?;
                    frame.cmd_kinds.push(CMD_IMAGE);
                    frame.cmd_colors.push(0);
                    frame.cmd_floats.extend_from_slice(&[rect.x, rect.y, rect.w, rect.h, 0.0, 0.0]);
                    frame.cmd_spans.extend_from_slice(&[off1, len1, off2, len2]);
                }
                RenderCommand::ClipPush { rect, radius } => {
                    frame.cmd_kinds.push(CMD_CLIP_PUSH);
                    frame.cmd_colors.push(0);
                    frame.cmd_floats.extend_from_slice(&[rect.x, rect.y, rect.w, rect.h, radius, 0.0]);
                    frame.cmd_spans.extend_from_slice(&[0, 0, 0, 0]);
                }
                RenderCommand::ClipPop => {
                    frame.cmd_kinds.push(CMD_CLIP_POP);
                    frame.cmd_colors.push(0);
                    frame.cmd_floats.extend_from_slice(&[0.0; 6]);
                    frame.cmd_spans.extend_from_slice(&[0, 0, 0, 0]);
                }
                RenderCommand::Polyline { points, width, color } => {
                    let len1 = u32::try_from(points.len()).map_err(|_| "polyline point overflow".to_string())?;
                    let off1 = if len1 == 0 {
                        0
                    } else {
                        u32::try_from(frame.points_xy.len() / 2).map_err(|_| "point offset overflow".to_string())?
                    };
                    for (px, py) in points {
                        frame.points_xy.extend_from_slice(&[px, py]);
                    }
                    frame.cmd_kinds.push(CMD_POLYLINE);
                    frame.cmd_colors.push(pack_rgba(color));
                    frame.cmd_floats.extend_from_slice(&[0.0, 0.0, 0.0, 0.0, 0.0, width]);
                    frame.cmd_spans.extend_from_slice(&[off1, len1, 0, 0]);
                }
                RenderCommand::Polygon { points, color } => {
                    let len1 = u32::try_from(points.len()).map_err(|_| "polygon point overflow".to_string())?;
                    let off1 = if len1 == 0 {
                        0
                    } else {
                        u32::try_from(frame.points_xy.len() / 2).map_err(|_| "point offset overflow".to_string())?
                    };
                    for (px, py) in points {
                        frame.points_xy.extend_from_slice(&[px, py]);
                    }
                    frame.cmd_kinds.push(CMD_POLYGON);
                    frame.cmd_colors.push(pack_rgba(color));
                    frame.cmd_floats.extend_from_slice(&[0.0; 6]);
                    frame.cmd_spans.extend_from_slice(&[off1, len1, 0, 0]);
                }
                RenderCommand::Embed { rect, slot_kind, slot_id } => {
                    let (off1, len1) = push_str(&mut frame.bytes, &slot_kind)?;
                    let (off2, len2) = push_str(&mut frame.bytes, &slot_id)?;
                    frame.cmd_kinds.push(CMD_EMBED);
                    frame.cmd_colors.push(0);
                    frame.cmd_floats.extend_from_slice(&[rect.x, rect.y, rect.w, rect.h, 0.0, 0.0]);
                    frame.cmd_spans.extend_from_slice(&[off1, len1, off2, len2]);
                }
            }
        }

        for inv in &output.outbound {
            let provider = provider_of_surface_key(&inv.surface_key)
                .ok_or_else(|| format!("outbound invocation surface key {:?} has no provider", inv.surface_key))?;
            let (_, payload) = thing_contract::wire::encode_invocation(inv)
                .map_err(|e| format!("outbound invocation encode failed: {e}"))?;
            let ws_bytes = ws::encode(&ws::Frame::CommandInvocation {
                provider_id: provider.to_string(),
                payload,
            })
            .map_err(|e| format!("outbound ws encode failed: {e}"))?;
            let (off, len) = push_bytes(&mut frame.bytes, &ws_bytes)?;
            frame.outbound_spans.extend_from_slice(&[off, len]);
        }

        for effect in output.effects {
            match effect {
                HostEffect::OpenSurface { key } => {
                    let (off, len) = push_str(&mut frame.bytes, &key)?;
                    frame.effect_kinds.push(EFFECT_OPEN_SURFACE);
                    frame.effect_spans.extend_from_slice(&[off, len, 0, 0]);
                }
                HostEffect::OpenExternal { url, resume } => {
                    let (t_off, t_len) = push_str(&mut frame.bytes, &url)?;
                    let wire = (
                        &resume.surface_key,
                        resume.command.as_str(),
                        resume.source.as_str(),
                        &resume.items,
                    );
                    let resume_bytes =
                        rmp_serde::to_vec(&wire).map_err(|e| format!("resume encode failed: {e}"))?;
                    let (r_off, r_len) = push_bytes(&mut frame.bytes, &resume_bytes)?;
                    frame.effect_kinds.push(EFFECT_OPEN_EXTERNAL);
                    frame.effect_spans.extend_from_slice(&[t_off, t_len, r_off, r_len]);
                }
            }
        }

        for diag in output.diagnostics {
            let (s_off, s_len) = push_str(&mut frame.bytes, &diag.surface)?;
            let (has_node, n_off, n_len) = match diag.node {
                Some(n) => {
                    let (off, len) = push_str(&mut frame.bytes, n.as_str())?;
                    (1, off, len)
                }
                None => (0, 0, 0),
            };
            let (d_off, d_len) = push_str(&mut frame.bytes, &diag.detail)?;
            frame.diag_codes.push(diag_code(diag.code));
            frame.diag_spans.extend_from_slice(&[has_node, s_off, s_len, n_off, n_len, d_off, d_len]);
        }

        if let Some(ime) = output.ime {
            frame.ime_active = true;
            frame.ime_multiline = ime.multiline;
            frame.ime_caret_x = ime.caret.x;
            frame.ime_caret_y = ime.caret.y;
            frame.ime_caret_w = ime.caret.w;
            frame.ime_caret_h = ime.caret.h;
            frame.ime_node = ime.node.as_str().to_owned();
            frame.ime_selection_start = utf8_to_utf16_offset(&ime.window.text, ime.window.selection.0);
            frame.ime_selection_end = utf8_to_utf16_offset(&ime.window.text, ime.window.selection.1);
            if let Some((cs, ce)) = ime.window.composition {
                frame.ime_has_composition = true;
                frame.ime_composition_start = utf8_to_utf16_offset(&ime.window.text, cs);
                frame.ime_composition_end = utf8_to_utf16_offset(&ime.window.text, ce);
            }
            frame.ime_text = ime.window.text;
        }

        if let Some(text) = output.clipboard {
            frame.has_clipboard = true;
            frame.clipboard_text = text;
        }
        if let Some(ts) = output.next_wake {
            frame.has_next_wake = true;
            frame.next_wake_ms = ts.0;
        }
        frame.wants_pointer = hints.wants_pointer;
        frame.wants_keyboard = hints.wants_keyboard;
        frame.cursor_shape = hints.cursor_shape as u32;
        frame.is_confirming = self.core.confirming().is_some();

        Ok(frame)
    }

    pub fn font_upem(&mut self, font_id: u32) -> u16 {
        let guard = self.pixels.0.lock().unwrap_or_else(|e| e.into_inner());
        self.glyphs.font_upem(font_id, |id| guard.font_data(FontId(id)))
    }

    pub fn glyph_outline(&mut self, font_id: u32, glyph_id: u32) -> Option<String> {
        let guard = self.pixels.0.lock().unwrap_or_else(|e| e.into_inner());
        self.glyphs.outline(font_id, glyph_id, |id| guard.font_data(FontId(id)))
    }
}

/// Thin `#[wasm_bindgen]` wrapper over [`WebHost`].
#[wasm_bindgen]
pub struct ThingWeb(WebHost);

#[wasm_bindgen]
impl ThingWeb {
    #[wasm_bindgen(constructor)]
    pub fn new(client: &str, timeout_ms: u32) -> Self {
        Self(WebHost::new(client, timeout_ms))
    }

    pub fn register_font(&mut self, bytes: &[u8], wght: f32, wdth: f32, slnt: f32) -> Result<u32, JsError> {
        self.0.register_font(bytes.to_vec(), wght, wdth, slnt).map_err(|e| JsError::new(&e))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_theme(
        &mut self,
        scrollbar: f32,
        color_names: &str,
        color_rgba: &[u32],
        style_names: &str,
        style_rgba: &[u32],
        style_fonts: &[i32],
        style_sizes: &[f32],
        style_flags: &[u8],
    ) -> Result<(), JsError> {
        let theme = build_theme(
            scrollbar,
            color_names,
            color_rgba,
            style_names,
            style_rgba,
            style_fonts,
            style_sizes,
            style_flags,
        )
        .map_err(|e| JsError::new(&e))?;
        self.0.set_theme(theme);
        Ok(())
    }

    pub fn apply_ws_frame(&mut self, bytes: &[u8]) -> Result<bool, JsError> {
        self.0.apply_ws_frame(bytes).map_err(|e| JsError::new(&e))
    }

    pub fn reset_store(&mut self) {
        self.0.reset_store();
    }

    pub fn show_surface_key(&mut self, key: &str) -> Result<(), JsError> {
        self.0.show_surface_key(key).map_err(|e| JsError::new(&e))
    }

    pub fn clear_surface(&mut self) {
        self.0.clear_surface();
    }

    pub fn push_key(&mut self, key_kind: u32, key_code: u32, modifiers: u32, repeat: bool) -> Result<(), JsError> {
        self.0.push_key(key_kind, key_code, modifiers, repeat).map_err(|e| JsError::new(&e))
    }

    pub fn push_text(&mut self, text: &str) {
        self.0.push_text(text.to_owned());
    }

    pub fn push_compose(
        &mut self,
        text: &str,
        has_cursor: bool,
        cursor_start_utf16: u32,
        cursor_end_utf16: u32,
    ) {
        self.0
            .push_compose(text.to_owned(), has_cursor, cursor_start_utf16, cursor_end_utf16);
    }

    pub fn push_pointer_down(&mut self, x: f32, y: f32, button: u32, modifiers: u32) -> Result<(), JsError> {
        self.0.push_pointer_down(x, y, button, modifiers).map_err(|e| JsError::new(&e))
    }

    pub fn push_pointer_move(&mut self, x: f32, y: f32, modifiers: u32) -> Result<(), JsError> {
        self.0.push_pointer_move(x, y, modifiers).map_err(|e| JsError::new(&e))
    }

    pub fn push_pointer_up(&mut self, x: f32, y: f32, button: u32, modifiers: u32) -> Result<(), JsError> {
        self.0.push_pointer_up(x, y, button, modifiers).map_err(|e| JsError::new(&e))
    }

    pub fn push_pointer_cancel(&mut self) {
        self.0.push_pointer_cancel();
    }

    pub fn push_wheel(
        &mut self,
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
        wheel_unit: u32,
        modifiers: u32,
    ) -> Result<(), JsError> {
        self.0
            .push_wheel(x, y, dx, dy, wheel_unit, modifiers)
            .map_err(|e| JsError::new(&e))
    }

    pub fn push_focus(&mut self, focused: bool) {
        self.0.push_focus(focused);
    }

    pub fn confirm(&mut self, accept: bool, now_ms: f64) -> Result<(), JsError> {
        let now = check_now_ms(now_ms).map_err(|e| JsError::new(&e))?;
        self.0.confirm(accept, now);
        Ok(())
    }

    pub fn confirming(&self) -> Option<WebConfirming> {
        self.0.confirming()
    }

    pub fn resume(&mut self, resume_bytes: &[u8], now_ms: f64) -> Result<(), JsError> {
        let now = check_now_ms(now_ms).map_err(|e| JsError::new(&e))?;
        self.0.resume(resume_bytes, now).map_err(|e| JsError::new(&e))
    }

    pub fn frame(&mut self, now_ms: f64, viewport_w: f32, viewport_h: f32, scale: f32) -> Result<WebFrame, JsError> {
        let now = check_now_ms(now_ms).map_err(|e| JsError::new(&e))?;
        self.0.frame(now, viewport_w, viewport_h, scale).map_err(|e| JsError::new(&e))
    }

    pub fn font_upem(&mut self, font_id: u32) -> u16 {
        self.0.font_upem(font_id)
    }

    pub fn glyph_outline(&mut self, font_id: u32, glyph_id: u32) -> Option<String> {
        self.0.glyph_outline(font_id, glyph_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cultcache_rs::SchemaCatalogMember;
    use skrifa::MetadataProvider;
    use thing_contract::{
        BoxNode, ButtonNode, CommandDecl, CommandId, CommandInvocation, Node, NodeCommon, Paint,
        ProviderId, Role, Segment, SurfaceDocument, Version, wire,
    };
    use thing_testkit::{build, store};

    fn ubuntu_sans() -> Vec<u8> {
        include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf").to_vec()
    }

    fn simple_surface(provider: &str, label: &str) -> SurfaceDocument {
        let style = build::style();
        let btn = Node::Button(ButtonNode {
            common: NodeCommon {
                id: NodeId::new("go"),
                visible: build::lit_bool(true),
                a11y_label: None,
            },
            content: vec![build::text("go-label", "Go")],
            on_activate: build::command("run"),
            enabled: build::lit_bool(true),
        });
        SurfaceDocument {
            provider_id: ProviderId::new(provider),
            label: Segment::new(label).unwrap(),
            version: Version::new(1).unwrap(),
            title: "Home".into(),
            commands: vec![CommandDecl {
                id: CommandId::new("run"),
                payload_schema: SchemaId::new("gamecult.thing.empty.v1"),
                captures: vec![],
                confirm: None,
            }],
            root: Node::Box(BoxNode {
                common: NodeCommon {
                    id: NodeId::new("root"),
                    visible: build::lit_bool(true),
                    a11y_label: None,
                },
                style,
                paint: Paint { background: None, border: None, radius: 0.0 },
                role: Role::Region,
                children: vec![btn],
            }),
        }
    }

    #[test]
    fn font_registration_and_variable_glyph_outlines() {
        let mut host = WebHost::new("renderer.web", 15_000);
        let bytes = ubuntu_sans();
        let regular = host.register_font(bytes.clone(), 400.0, 100.0, 0.0).unwrap();
        let bold = host.register_font(bytes, 700.0, 100.0, 0.0).unwrap();
        assert_ne!(regular, bold);
        assert!(host.font_upem(regular) > 0);
        assert_eq!(host.font_upem(99), 0);

        let font_bytes = ubuntu_sans();
        let font = skrifa::FontRef::new(&font_bytes).unwrap();
        let gid_a = font.charmap().map('A').unwrap().to_u32();
        let gid_space = font.charmap().map(' ').unwrap().to_u32();

        let outline_reg = host.glyph_outline(regular, gid_a).expect("A has outline");
        let outline_bold = host.glyph_outline(bold, gid_a).expect("bold A has outline");
        assert!(outline_reg.starts_with('M'));
        assert_ne!(outline_reg, outline_bold, "variable wght must alter outline coordinates");
        assert_eq!(host.glyph_outline(regular, gid_space), None, "space has no outline");
        assert_eq!(host.glyph_outline(regular, u32::MAX), None, "missing glyph returns None");
        assert!(host.register_font(vec![1, 2, 3], 400.0, 100.0, 0.0).is_err());
    }

    #[test]
    fn ws_frame_round_trip_mounts_renders_clicks_and_emits_0x10_invocation() {
        let mut host = WebHost::new("renderer.web", 15_000);
        host.register_font(ubuntu_sans(), 400.0, 100.0, 0.0).unwrap();

        let doc = simple_surface("ygg.dash", "home");
        let (key, payload) = wire::encode_surface(&doc).unwrap();
        let f_admit = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "ygg.dash".into(),
            schema_name: "gamecult.thing.surface.v1".into(),
            record_key: key.clone(),
            stored_at: store::PINNED_CLOCK.into(),
            payload,
        })
        .unwrap();
        assert!(host.apply_ws_frame(&f_admit).unwrap());

        let f_mount = ws::encode(&ws::Frame::MountSurface {
            provider_id: "ygg.dash".into(),
            surface_key: key.clone(),
        })
        .unwrap();
        assert!(host.apply_ws_frame(&f_mount).unwrap());

        let frame1 = host.frame(1_767_225_600_000, 400.0, 200.0, 2.0).unwrap();
        assert!(frame1.commands_len() > 0);
        assert!(frame1.cmd_kinds().contains(&CMD_TEXT));
        assert!(frame1.glyph_ids().len() >= 2);
        assert!(frame1.outbound_spans().is_empty());

        // Click on the button at (10, 10).
        host.push_pointer_down(10.0, 10.0, BUTTON_PRIMARY, 0).unwrap();
        host.push_pointer_up(10.0, 10.0, BUTTON_PRIMARY, 0).unwrap();
        let frame2 = host.frame(1_767_225_600_050, 400.0, 200.0, 2.0).unwrap();
        let out_spans = frame2.outbound_spans();
        assert_eq!(out_spans.len(), 2, "expected 1 outbound 0x10 invocation frame");
        let raw_bytes = frame2.bytes();
        let ws_out = &raw_bytes[out_spans[0] as usize..(out_spans[0] + out_spans[1]) as usize];
        match ws::decode(ws_out).unwrap() {
            ws::Frame::CommandInvocation { provider_id, payload } => {
                assert_eq!(provider_id, "ygg.dash");
                let inv: CommandInvocation = wire::decode_invocation(&payload).unwrap();
                assert_eq!(inv.surface_key, key);
                assert_eq!(inv.command, CommandId::new("run"));
            }
            other => panic!("unexpected frame {other:?}"),
        }
    }

    #[test]
    fn spoofed_admit_contract_provider_or_key_is_refused() {
        let mut host = WebHost::new("renderer.web", 15_000);
        let doc = simple_surface("real.provider", "home");
        let (real_key, payload) = wire::encode_surface(&doc).unwrap();

        // Spoofed provider_id claiming real.provider's surface under "evil.provider".
        let spoofed = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "evil.provider".into(),
            schema_name: "gamecult.thing.surface.v1".into(),
            record_key: real_key.clone(),
            stored_at: store::PINNED_CLOCK.into(),
            payload: payload.clone(),
        })
        .unwrap();
        assert!(host.apply_ws_frame(&spoofed).unwrap());
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::MountSurface {
                provider_id: "evil.provider".into(),
                surface_key: "thing:surface:evil.provider.home".into(),
            })
            .unwrap(),
        )
        .unwrap();
        let frame = host.frame(1_767_225_600_000, 320.0, 200.0, 1.0).unwrap();
        assert_eq!(frame.commands_len(), 0, "spoofed surface must not render");

        // Spoofed record_key under the real provider.
        let wrong_key = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "real.provider".into(),
            schema_name: "gamecult.thing.surface.v1".into(),
            record_key: "thing:surface:real.provider.other".into(),
            stored_at: store::PINNED_CLOCK.into(),
            payload,
        })
        .unwrap();
        assert!(host.apply_ws_frame(&wrong_key).unwrap());
        host.show_surface_key("thing:surface:real.provider.other").unwrap();
        let frame2 = host.frame(1_767_225_600_010, 320.0, 200.0, 1.0).unwrap();
        assert_eq!(frame2.commands_len(), 0, "mismatched record_key must be refused");
    }

    #[test]
    fn reset_store_clears_old_surfaces_and_retains_fonts_and_theme() {
        let mut host = WebHost::new("renderer.web", 15_000);
        let fid = host.register_font(ubuntu_sans(), 400.0, 100.0, 0.0).unwrap();
        let mut theme = Theme::std();
        theme.scrollbar = 12.0;
        host.set_theme(theme);

        let doc = simple_surface("ygg.dash", "stale");
        let (key, payload) = wire::encode_surface(&doc).unwrap();
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::AdmitContract {
                provider_id: "ygg.dash".into(),
                schema_name: "gamecult.thing.surface.v1".into(),
                record_key: key.clone(),
                stored_at: store::PINNED_CLOCK.into(),
                payload,
            })
            .unwrap(),
        )
        .unwrap();
        host.show_surface_key(&key).unwrap();
        let before = host.frame(1_767_225_600_000, 320.0, 200.0, 1.0).unwrap();
        assert!(before.commands_len() > 0);

        host.reset_store();
        assert!(host.font_upem(fid) > 0, "fonts survive reset_store");
        assert_eq!(host.theme.scrollbar, 12.0, "theme survives reset_store");
        let after = host.frame(1_767_225_600_010, 320.0, 200.0, 1.0).unwrap();
        assert_eq!(after.commands_len(), 0, "old surface cleared on reset_store");
    }

    #[test]
    fn utf16_utf8_offset_conversions_handle_surrogate_pairs_and_multibyte() {
        let s = "a😀bか";
        // 'a' = 1 UTF-8, 1 UTF-16
        // '😀' = 4 UTF-8, 2 UTF-16 (bytes 1..5, utf16 1..3)
        // 'b' = 1 UTF-8, 1 UTF-16 (bytes 5..6, utf16 3..4)
        // 'か' = 3 UTF-8, 1 UTF-16 (bytes 6..9, utf16 4..5)
        assert_eq!(utf16_to_utf8_offset(s, 0), 0);
        assert_eq!(utf16_to_utf8_offset(s, 1), 1);
        assert_eq!(utf16_to_utf8_offset(s, 3), 5);
        assert_eq!(utf16_to_utf8_offset(s, 4), 6);
        assert_eq!(utf16_to_utf8_offset(s, 5), 9);

        assert_eq!(utf8_to_utf16_offset(s, 0), 0);
        assert_eq!(utf8_to_utf16_offset(s, 1), 1);
        assert_eq!(utf8_to_utf16_offset(s, 5), 3);
        assert_eq!(utf8_to_utf16_offset(s, 6), 4);
        assert_eq!(utf8_to_utf16_offset(s, 9), 5);
    }

    #[test]
    fn schema_catalog_and_state_frames_update_store() {
        let mut host = WebHost::new("renderer.web", 15_000);
        let cat = ws::encode(&ws::Frame::SchemaCatalog {
            schema_name: "ygg.metrics.v1".into(),
            members: vec![SchemaCatalogMember {
                slot: 0,
                member_name: "count".into(),
                type_name: "System.Int64".into(),
                is_reference: false,
                is_many: false,
                target_schema_name: None,
                is_name: false,
                index_alias: None,
            }],
        })
        .unwrap();
        assert!(!host.apply_ws_frame(&cat).unwrap());
        let payload = rmp_serde::to_vec(&vec![42i64]).unwrap();
        let state = ws::encode(&ws::Frame::AdmitState {
            provider_id: "ygg.dash".into(),
            schema_name: "ygg.metrics.v1".into(),
            record_key: "metrics:live".into(),
            payload,
        })
        .unwrap();
        assert!(host.apply_ws_frame(&state).unwrap());

        let remove = ws::encode(&ws::Frame::RemoveRecord {
            provider_id: "ygg.dash".into(),
            schema_name: "ygg.metrics.v1".into(),
            record_key: "metrics:live".into(),
        })
        .unwrap();
        assert!(host.apply_ws_frame(&remove).unwrap());
    }

    #[test]
    fn confirm_ime_compose_and_helper_codecs() {
        let mut host = WebHost::new("renderer.web", 15_000);
        host.register_font(ubuntu_sans(), 400.0, 100.0, 0.0).unwrap();

        let style = build::style();
        let btn = Node::Button(ButtonNode {
            common: NodeCommon {
                id: NodeId::new("go"),
                visible: build::lit_bool(true),
                a11y_label: None,
            },
            content: vec![build::text("go-label", "Go")],
            on_activate: build::command("ask"),
            enabled: build::lit_bool(true),
        });
        let input = Node::TextInput(thing_contract::TextInputNode {
            common: NodeCommon {
                id: NodeId::new("box-in"),
                visible: build::lit_bool(true),
                a11y_label: None,
            },
            multiline: false,
            input_kind: thing_contract::InputKind::Text,
            placeholder: build::lit_text(""),
            initial: build::lit_text("a😀"),
            submit: build::command("ask"),
        });
        let doc = SurfaceDocument {
            provider_id: ProviderId::new("ygg.dash"),
            label: Segment::new("ime").unwrap(),
            version: Version::new(1).unwrap(),
            title: "IME".into(),
            commands: vec![CommandDecl {
                id: CommandId::new("ask"),
                payload_schema: SchemaId::new("gamecult.thing.empty.v1"),
                captures: vec![],
                confirm: Some("Proceed?".into()),
            }],
            root: Node::Box(BoxNode {
                common: NodeCommon {
                    id: NodeId::new("root"),
                    visible: build::lit_bool(true),
                    a11y_label: None,
                },
                style,
                paint: Paint { background: None, border: None, radius: 0.0 },
                role: Role::Region,
                children: vec![btn, input],
            }),
        };
        let (key, payload) = wire::encode_surface(&doc).unwrap();
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::AdmitContract {
                provider_id: "ygg.dash".into(),
                schema_name: "gamecult.thing.surface.v1".into(),
                record_key: key.clone(),
                stored_at: store::PINNED_CLOCK.into(),
                payload,
            })
            .unwrap(),
        )
        .unwrap();
        host.show_surface_key(&key).unwrap();
        let _ = host.frame(1_767_225_600_000, 400.0, 200.0, 1.0).unwrap();

        // Click button -> enters confirming state -> confirm(true) emits 0x10 invocation.
        host.push_pointer_down(10.0, 10.0, BUTTON_PRIMARY, 0).unwrap();
        host.push_pointer_up(10.0, 10.0, BUTTON_PRIMARY, 0).unwrap();
        let f_confirm = host.frame(1_767_225_600_010, 400.0, 200.0, 1.0).unwrap();
        assert!(f_confirm.is_confirming());
        let c = host.confirming().expect("confirming present");
        assert_eq!(c.text(), "Proceed?");
        assert_eq!(c.command(), "ask");
        host.confirm(true, 1_767_225_600_020);
        let f_sent = host.frame(1_767_225_600_030, 400.0, 200.0, 1.0).unwrap();
        assert!(!f_sent.is_confirming());
        assert_eq!(f_sent.outbound_spans().len(), 2);

        // Tab to focus TextInput, then compose emoji with UTF-16 cursor.
        host.push_focus(true);
        host.push_key(KEY_TAB, 0, 0, false).unwrap();
        host.push_compose("😀x".into(), true, 0, 2);
        let f_ime = host.frame(1_767_225_600_040, 400.0, 200.0, 1.0).unwrap();
        assert!(f_ime.ime_active());
        assert_eq!(f_ime.ime_node(), "box-in");
        assert!(f_ime.ime_has_composition());
        // Initial "a😀" has UTF-16 len 3, compose "😀x" has UTF-16 cursor (0, 2) -> caret at 3 + 2 = 5.
        assert_eq!(f_ime.ime_text(), "a😀😀x");
        assert_eq!(f_ime.ime_composition_start(), 3);
        assert_eq!(f_ime.ime_composition_end(), 6);
        assert_eq!(f_ime.ime_selection_start(), 5);
        assert_eq!(f_ime.ime_selection_end(), 5);

        // Resume error checks + wheel + pointer cancel + clear_surface.
        assert!(host.resume(&[], 1_767_225_600_050).is_err());
        let mut valid_resume = rmp_serde::to_vec(&(&key, "ask", "go", Vec::<String>::new())).unwrap();
        host.resume(&valid_resume, 1_767_225_600_055).unwrap();
        valid_resume.push(0x00);
        assert!(host.resume(&valid_resume, 1_767_225_600_060).is_err());
        host.push_wheel(10.0, 10.0, 0.0, 12.0, WHEEL_UNITS, 0).unwrap();
        host.push_pointer_move(12.0, 12.0, 0).unwrap();
        host.push_pointer_cancel();
        host.clear_surface();
        let f_cleared = host.frame(1_767_225_600_070, 400.0, 200.0, 1.0).unwrap();
        assert_eq!(f_cleared.commands_len(), 0);
    }

    #[test]
    fn color_key_modifier_and_button_decoders_round_trip() {
        let font_bytes = ubuntu_sans();
        assert_eq!(glyphs::parse_upem(&font_bytes), Some(1000));
        assert_eq!(glyphs::parse_upem(&[]), None);

        let rgba = Rgba { r: 0x12, g: 0x34, b: 0x56, a: 0x78 };
        assert_eq!(unpack_rgba(pack_rgba(rgba.clone())), rgba);
        assert_eq!(
            decode_modifiers(MOD_SHIFT | MOD_CTRL | MOD_ALT | MOD_META).unwrap(),
            Modifiers { shift: true, ctrl: true, alt: true, meta: true }
        );
        assert_eq!(decode_modifiers(MOD_SHIFT).unwrap(), Modifiers { shift: true, ctrl: false, alt: false, meta: false });
        assert_eq!(decode_modifiers(MOD_CTRL).unwrap(), Modifiers { shift: false, ctrl: true, alt: false, meta: false });
        assert_eq!(decode_modifiers(MOD_ALT).unwrap(), Modifiers { shift: false, ctrl: false, alt: true, meta: false });
        assert_eq!(decode_modifiers(MOD_META).unwrap(), Modifiers { shift: false, ctrl: false, alt: false, meta: true });
        assert!(decode_modifiers(0x10).is_err());

        assert_eq!(decode_button(BUTTON_SECONDARY).unwrap(), PointerButton::Secondary);
        assert_eq!(decode_button(BUTTON_MIDDLE).unwrap(), PointerButton::Middle);
        assert!(decode_button(9).is_err());
        assert_eq!(decode_wheel_unit(WHEEL_LINES).unwrap(), WheelUnit::Lines);
        assert!(decode_wheel_unit(9).is_err());

        assert_eq!(decode_key(KEY_CHAR, 'q' as u32).unwrap(), Key::Char('q'));
        assert_eq!(decode_key(KEY_ENTER, 0).unwrap(), Key::Enter);
        assert_eq!(decode_key(KEY_TAB, 0).unwrap(), Key::Tab);
        assert_eq!(decode_key(KEY_BACKSPACE, 0).unwrap(), Key::Backspace);
        assert_eq!(decode_key(KEY_DELETE, 0).unwrap(), Key::Delete);
        assert_eq!(decode_key(KEY_ESCAPE, 0).unwrap(), Key::Escape);
        assert_eq!(decode_key(KEY_LEFT, 0).unwrap(), Key::Left);
        assert_eq!(decode_key(KEY_RIGHT, 0).unwrap(), Key::Right);
        assert_eq!(decode_key(KEY_UP, 0).unwrap(), Key::Up);
        assert_eq!(decode_key(KEY_DOWN, 0).unwrap(), Key::Down);
        assert_eq!(decode_key(KEY_HOME, 0).unwrap(), Key::Home);
        assert_eq!(decode_key(KEY_END, 0).unwrap(), Key::End);
        assert_eq!(decode_key(KEY_PAGE_UP, 0).unwrap(), Key::PageUp);
        assert_eq!(decode_key(KEY_PAGE_DOWN, 0).unwrap(), Key::PageDown);
        assert_eq!(decode_key(KEY_INSERT, 0).unwrap(), Key::Insert);
        assert_eq!(decode_key(KEY_F, 5).unwrap(), Key::F(5));
        assert!(decode_key(KEY_F, 0).is_err());
        assert!(decode_key(99, 0).is_err());

        assert_eq!(check_now_ms(1234.9).unwrap(), 1234);
        assert!(check_now_ms(f64::NAN).is_err());
        assert!(check_now_ms(f64::INFINITY).is_err());

        // Mid-surrogate UTF-8 offset clamps inward cleanly.
        assert_eq!(utf8_to_utf16_offset("a😀", 3), 1);

        let codes = [
            (Code::DecodeRefused, 0),
            (Code::UnresolvedUse, 1),
            (Code::CompositionCycle, 2),
            (Code::CompositionInvalid, 3),
            (Code::UndeclaredCommand, 4),
            (Code::DuplicateNodeId, 5),
            (Code::UnboundParam, 6),
            (Code::ExpansionLimit, 7),
            (Code::TooDeepToResolve, 8),
            (Code::BindSchemaMismatch, 9),
            (Code::AssetMissing, 10),
            (Code::BindMemberMissing, 11),
            (Code::BindTypeMismatch, 12),
            (Code::RepeatKeyDuplicate, 13),
            (Code::StaleVersionIgnored, 14),
            (Code::StyleValueInvalid, 15),
            (Code::LayoutOutOfRange, 16),
            (Code::OverlayAnchorMissing, 17),
            (Code::ThemeTokenUnknown, 18),
            (Code::MalformedResult, 19),
            (Code::UnknownInvocation, 20),
            (Code::ResultAfterTerminal, 21),
            (Code::InvocationTimedOut, 22),
            (Code::CaptureUnavailable, 23),
            (Code::CaptureUndeclared, 24),
            (Code::ActivationRefused, 25),
            (Code::ActivationBlocked, 26),
        ];
        for (c, expected) in codes {
            assert_eq!(diag_code(c), expected);
        }
    }

    #[test]
    fn build_theme_and_input_validation_guards() {
        let t = build_theme(
            9.0,
            "accent",
            &[0xff00ff80],
            "body",
            &[0x112233ff],
            &[2],
            &[18.0],
            &[0b111],
        )
        .unwrap();
        assert_eq!(t.scrollbar, 9.0);
        assert_eq!(t.colors.get("accent").unwrap().a, 0x80);
        let bs = t.text.get("body").unwrap();
        assert_eq!(bs.font, Some(FontId(2)));
        assert!(bs.cells.bold && bs.cells.italic && bs.cells.underline);
        assert!(build_theme(f32::NAN, "", &[], "", &[], &[], &[], &[]).is_err());
        assert!(build_theme(6.0, "a", &[], "", &[], &[], &[], &[]).is_err());
        assert!(build_theme(6.0, "", &[], "s", &[0], &[-1], &[0.0], &[0]).is_err());

        let mut host = WebHost::new("renderer.web", 15_000);
        assert!(host.push_pointer_down(f32::NAN, 0.0, 0, 0).is_err());
        assert!(host.push_pointer_down(0.0, f32::INFINITY, 0, 0).is_err());
        assert!(host.push_pointer_move(f32::NAN, 0.0, 0).is_err());
        assert!(host.push_pointer_move(0.0, f32::NAN, 0).is_err());
        assert!(host.push_pointer_up(f32::NAN, 0.0, 0, 0).is_err());
        assert!(host.push_pointer_up(0.0, f32::NAN, 0, 0).is_err());
        assert!(host.push_wheel(f32::NAN, 0.0, 0.0, 0.0, 0, 0).is_err());
        assert!(host.push_wheel(0.0, f32::NAN, 0.0, 0.0, 0, 0).is_err());
        assert!(host.push_wheel(0.0, 0.0, f32::NAN, 0.0, 0, 0).is_err());
        assert!(host.push_wheel(0.0, 0.0, 0.0, f32::NAN, 0, 0).is_err());
        assert!(host.frame(0, f32::NAN, 100.0, 1.0).is_err());
        assert!(host.frame(0, 100.0, f32::NAN, 1.0).is_err());
        assert!(host.frame(0, 100.0, 100.0, f32::NAN).is_err());

        // Verify SeqIds produces unique invocation IDs and verify_contract_record checks providers/keys.
        let mut ids = SeqIds::default();
        let (mut a, mut b) = ([0u8; 16], [0u8; 16]);
        ids.fill(&mut a);
        ids.fill(&mut b);
        assert_ne!(a, b);

        let comp = thing_contract::CompositionDocument {
            publisher: "pub.a".into(),
            name: Segment::new("card").unwrap(),
            version: Version::new(1).unwrap(),
            params: vec![],
            body: build::text("t", "hi"),
        };
        let comp_rec = Record::Composition(comp.clone());
        assert!(verify_contract_record("pub.a", &comp.record_key(), &comp_rec).is_ok());
        assert!(verify_contract_record("pub.b", &comp.record_key(), &comp_rec).is_err());
        assert!(verify_contract_record("pub.a", "wrong", &comp_rec).is_err());

        let cat = thing_contract::AssetCatalog {
            provider_id: ProviderId::new("prov.a"),
            catalog_id: Segment::new("icons").unwrap(),
            version: Version::new(1).unwrap(),
            assets: vec![],
        };
        let cat_rec = Record::Catalog(cat.clone());
        assert!(verify_contract_record("prov.a", &cat.record_key(), &cat_rec).is_ok());
        assert!(verify_contract_record("prov.b", &cat.record_key(), &cat_rec).is_err());
        assert!(verify_contract_record("prov.a", "wrong", &cat_rec).is_err());

        assert!(verify_contract_record(
            "p",
            "k",
            &Record::State { schema: SchemaId::new("s"), value: thing_core::port::StateValue::Nil }
        ).is_err());
    }

    #[test]
    fn unregistered_font_lookup_does_not_poison_web_host_glyph_cache() {
        let mut host = WebHost::new("renderer.web", 15_000);
        let bytes = ubuntu_sans();
        let font = skrifa::FontRef::new(&bytes).unwrap();
        let gid_a = font.charmap().map('A').unwrap().to_u32();

        assert_eq!(host.font_upem(0), 0);
        assert_eq!(host.glyph_outline(0, gid_a), None);

        let fid = host.register_font(bytes, 400.0, 100.0, 0.0).unwrap();
        assert_eq!(fid, 0);
        assert_eq!(host.font_upem(fid), 1000);
        assert!(
            host.glyph_outline(fid, gid_a).is_some_and(|d| d.starts_with('M')),
            "glyph outline must resolve after late font registration"
        );
    }

    #[test]
    fn apply_ws_frame_rejects_invalid_schema_catalog_and_evicts_stale_state() {
        let mut host = WebHost::new("renderer.web", 15_000);
        let bad_empty = ws::encode(&ws::Frame::SchemaCatalog {
            schema_name: "ygg.bad.v1".into(),
            members: vec![],
        })
        .unwrap();
        assert!(host.apply_ws_frame(&bad_empty).is_err());

        let bad_dup = ws::encode(&ws::Frame::SchemaCatalog {
            schema_name: "ygg.bad.v1".into(),
            members: vec![
                SchemaCatalogMember {
                    slot: 0,
                    member_name: "a".into(),
                    type_name: "System.Int64".into(),
                    is_reference: false,
                    is_many: false,
                    target_schema_name: None,
                    is_name: false,
                    index_alias: None,
                },
                SchemaCatalogMember {
                    slot: 0,
                    member_name: "b".into(),
                    type_name: "System.Int64".into(),
                    is_reference: false,
                    is_many: false,
                    target_schema_name: None,
                    is_name: false,
                    index_alias: None,
                },
            ],
        })
        .unwrap();
        assert!(host.apply_ws_frame(&bad_dup).is_err());

        let cat1 = ws::encode(&ws::Frame::SchemaCatalog {
            schema_name: "ygg.metrics.v1".into(),
            members: vec![SchemaCatalogMember {
                slot: 0,
                member_name: "old_count".into(),
                type_name: "System.Int64".into(),
                is_reference: false,
                is_many: false,
                target_schema_name: None,
                is_name: false,
                index_alias: None,
            }],
        })
        .unwrap();
        assert!(!host.apply_ws_frame(&cat1).unwrap());
        let state = ws::encode(&ws::Frame::AdmitState {
            provider_id: "ygg.dash".into(),
            schema_name: "ygg.metrics.v1".into(),
            record_key: "metrics:live".into(),
            payload: rmp_serde::to_vec(&vec![42i64]).unwrap(),
        })
        .unwrap();
        assert!(host.apply_ws_frame(&state).unwrap());

        let cat2 = ws::encode(&ws::Frame::SchemaCatalog {
            schema_name: "ygg.metrics.v1".into(),
            members: vec![SchemaCatalogMember {
                slot: 0,
                member_name: "new_count".into(),
                type_name: "System.Int64".into(),
                is_reference: false,
                is_many: false,
                target_schema_name: None,
                is_name: false,
                index_alias: None,
            }],
        })
        .unwrap();
        assert!(
            host.apply_ws_frame(&cat2).unwrap(),
            "re-registering a changed schema with live records must report store mutation"
        );
    }

    fn format_real_webframe_json(host: &mut WebHost, frame: &WebFrame, font_id: u32) -> String {
        use std::collections::BTreeMap;
        use std::fmt::Write;

        let upem = host.font_upem(font_id);
        let mut outlines: BTreeMap<u32, String> = BTreeMap::new();
        for &gid in &frame.glyph_ids {
            if !outlines.contains_key(&gid)
                && let Some(d) = host.glyph_outline(font_id, gid)
            {
                outlines.insert(gid, d);
            }
        }

        fn push_u32s(out: &mut String, xs: &[u32]) {
            out.push('[');
            for (i, x) in xs.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                let _ = write!(out, "{x}");
            }
            out.push(']');
        }
        fn push_f32s(out: &mut String, xs: &[f32]) {
            out.push('[');
            for (i, x) in xs.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                let _ = write!(out, "{x}");
            }
            out.push(']');
        }
        fn push_u8s(out: &mut String, xs: &[u8]) {
            out.push('[');
            for (i, x) in xs.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                let _ = write!(out, "{x}");
            }
            out.push(']');
        }
        fn push_json_str(out: &mut String, s: &str) {
            out.push('"');
            for ch in s.chars() {
                match ch {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c => out.push(c),
                }
            }
            out.push('"');
        }

        let mut out = String::from("{\n");
        let _ = writeln!(out, "  \"fontId\": {font_id},");
        let _ = writeln!(out, "  \"fontUpem\": {upem},");
        out.push_str("  \"glyphOutlines\": {\n");
        for (i, (gid, path)) in outlines.iter().enumerate() {
            let _ = write!(out, "    \"{gid}\": ");
            push_json_str(&mut out, path);
            if i + 1 < outlines.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("  },\n");
        out.push_str("  \"cmdKinds\": ");
        push_u32s(&mut out, &frame.cmd_kinds);
        out.push_str(",\n  \"cmdColors\": ");
        push_u32s(&mut out, &frame.cmd_colors);
        out.push_str(",\n  \"cmdFloats\": ");
        push_f32s(&mut out, &frame.cmd_floats);
        out.push_str(",\n  \"cmdSpans\": ");
        push_u32s(&mut out, &frame.cmd_spans);
        out.push_str(",\n  \"glyphIds\": ");
        push_u32s(&mut out, &frame.glyph_ids);
        out.push_str(",\n  \"glyphXy\": ");
        push_f32s(&mut out, &frame.glyph_xy);
        out.push_str(",\n  \"pointsXy\": ");
        push_f32s(&mut out, &frame.points_xy);
        out.push_str(",\n  \"bytes\": ");
        push_u8s(&mut out, &frame.bytes);
        out.push_str(",\n  \"outboundSpans\": ");
        push_u32s(&mut out, &frame.outbound_spans);
        out.push_str(",\n  \"imeActive\": ");
        let _ = writeln!(out, "{},", frame.ime_active);
        out.push_str("  \"imeNode\": ");
        push_json_str(&mut out, &frame.ime_node);
        out.push_str(",\n  \"imeText\": ");
        push_json_str(&mut out, &frame.ime_text);
        let _ = writeln!(out, ",\n  \"cursorShape\": {}", frame.cursor_shape);
        out.push_str("}\n");
        out
    }

    #[test]
    fn real_rust_webframe_fixture_matches_web_host_output() {
        let mut host = WebHost::new("renderer.web", 15_000);
        let font_id = host.register_font(ubuntu_sans(), 400.0, 100.0, 0.0).unwrap();

        let catalog = thing_contract::AssetCatalog {
            provider_id: ProviderId::new("ygg.dash"),
            catalog_id: Segment::new("icons").unwrap(),
            version: Version::new(1).unwrap(),
            assets: vec![thing_contract::AssetEntry {
                id: "logo".into(),
                media_type: "image/png".into(),
                uri: "asset://ygg.dash/logo.png".into(),
                width: thing_contract::Count::new(32).unwrap(),
                height: thing_contract::Count::new(32).unwrap(),
            }],
        };
        let (cat_key, cat_payload) = wire::encode_asset_catalog(&catalog).unwrap();
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::AdmitContract {
                provider_id: "ygg.dash".into(),
                schema_name: "gamecult.thing.asset_catalog.v1".into(),
                record_key: cat_key,
                stored_at: store::PINNED_CLOCK.into(),
                payload: cat_payload,
            })
            .unwrap(),
        )
        .unwrap();

        let mut root_style = build::style();
        root_style.size = thing_contract::Size2 {
            width: thing_contract::Dimension::Px(320.0),
            height: thing_contract::Dimension::Px(180.0),
        };
        root_style.overflow = thing_contract::Overflow::Clip;

        let btn = Node::Button(ButtonNode {
            common: NodeCommon {
                id: NodeId::new("go"),
                visible: build::lit_bool(true),
                a11y_label: None,
            },
            content: vec![build::text("go-label", "Go")],
            on_activate: build::command("run"),
            enabled: build::lit_bool(true),
        });
        let img = Node::Image(thing_contract::ImageNode {
            common: NodeCommon {
                id: NodeId::new("logo"),
                visible: build::lit_bool(true),
                a11y_label: None,
            },
            catalog: "icons".into(),
            asset: "logo".into(),
            fit: thing_contract::ImageFit::Contain,
            alt: build::lit_text("Logo"),
        });
        let doc = SurfaceDocument {
            provider_id: ProviderId::new("ygg.dash"),
            label: Segment::new("parity").unwrap(),
            version: Version::new(1).unwrap(),
            title: "Parity".into(),
            commands: vec![CommandDecl {
                id: CommandId::new("run"),
                payload_schema: SchemaId::new("gamecult.thing.empty.v1"),
                captures: vec![],
                confirm: None,
            }],
            root: Node::Box(BoxNode {
                common: NodeCommon {
                    id: NodeId::new("root"),
                    visible: build::lit_bool(true),
                    a11y_label: None,
                },
                style: root_style,
                paint: Paint {
                    background: Some(thing_contract::ColorRef::Rgba(Rgba { r: 16, g: 24, b: 32, a: 255 })),
                    border: Some(thing_contract::Border {
                        color: thing_contract::ColorRef::Rgba(Rgba { r: 64, g: 128, b: 255, a: 255 }),
                        width: 2.0,
                    }),
                    radius: 8.0,
                },
                role: Role::Region,
                children: vec![btn, img],
            }),
        };
        let (surf_key, surf_payload) = wire::encode_surface(&doc).unwrap();
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::AdmitContract {
                provider_id: "ygg.dash".into(),
                schema_name: "gamecult.thing.surface.v1".into(),
                record_key: surf_key.clone(),
                stored_at: store::PINNED_CLOCK.into(),
                payload: surf_payload,
            })
            .unwrap(),
        )
        .unwrap();
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::MountSurface {
                provider_id: "ygg.dash".into(),
                surface_key: surf_key,
            })
            .unwrap(),
        )
        .unwrap();

        let _ = host.frame(1_767_225_600_000, 320.0, 180.0, 2.0).unwrap();
        host.push_pointer_down(12.0, 12.0, BUTTON_PRIMARY, 0).unwrap();
        host.push_pointer_up(12.0, 12.0, BUTTON_PRIMARY, 0).unwrap();
        let frame = host.frame(1_767_225_600_050, 320.0, 180.0, 2.0).unwrap();

        assert!(frame.cmd_kinds().contains(&CMD_FILL_RECT));
        assert!(frame.cmd_kinds().contains(&CMD_STROKE_RECT));
        assert!(frame.cmd_kinds().contains(&CMD_TEXT));
        assert!(frame.cmd_kinds().contains(&CMD_IMAGE));
        assert!(frame.cmd_kinds().contains(&CMD_CLIP_PUSH));
        assert!(frame.cmd_kinds().contains(&CMD_CLIP_POP));
        assert_eq!(frame.outbound_spans().len(), 2);

        let actual = format_real_webframe_json(&mut host, &frame, font_id);
        let expected = include_str!("../../../packages/thing-web/test/fixtures/real-webframe.json");
        if actual != expected {
            panic!("real-webframe.json mismatch; actual:\n{actual}");
        }
    }
}
