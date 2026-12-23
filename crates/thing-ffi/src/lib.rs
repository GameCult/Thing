//! Thin C99 FFI host over `thing-core`, `thing-state`, and `thing-contract`.
//! Every `ThingHost` is isolated and `Send` with zero process-global mutable state.

use std::collections::HashMap;
use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::slice;

use cultcache_rs::{SchemaCatalogMember, check_payload_depth};
use thing_contract::{CommandId, NodeId, ProviderId, RecordKey, Rgba, SchemaId};
use thing_core::command::{HostEffect, Resume};
use thing_core::diagnostic::Code;
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton, WheelUnit};
use thing_core::layout::{CellStyle, FontId, Metrics};
use thing_core::port::{Address, IdSource};
use thing_core::render::{CornerRadii, FillPaint, RenderIr, RenderOp, TextRunRef, validate};
use thing_core::theme::{TextStyle, Theme};
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_hbgpu::{FontError, HbGpuMeasure};
use thing_state::RecordStore;

pub const THING_FFI_ABI_VERSION: u32 = 1;

pub const THING_OK: i32 = 0;
pub const THING_ERR_NULL: i32 = -1;
pub const THING_ERR_INVALID_ARG: i32 = -2;
pub const THING_ERR_INVALID_UTF8: i32 = -3;
pub const THING_ERR_INVALID_FONT: i32 = -4;
pub const THING_ERR_CODEC: i32 = -5;
pub const THING_ERR_PANIC: i32 = -6;
pub const THING_ERR_INTERNAL: i32 = -7;

pub const THING_CMD_FILL_RECT: u32 = 0;
pub const THING_CMD_STROKE_RECT: u32 = 1;
pub const THING_CMD_TEXT: u32 = 2;
pub const THING_CMD_IMAGE: u32 = 3;
pub const THING_CMD_CLIP_PUSH: u32 = 4;
pub const THING_CMD_CLIP_POP: u32 = 5;
pub const THING_CMD_POLYLINE: u32 = 6;
pub const THING_CMD_POLYGON: u32 = 7;
pub const THING_CMD_EMBED: u32 = 8;

pub const THING_EFFECT_OPEN_SURFACE: u32 = 0;
pub const THING_EFFECT_OPEN_EXTERNAL: u32 = 1;

pub const THING_CURSOR_DEFAULT: u32 = 0;
pub const THING_CURSOR_POINTER: u32 = 1;
pub const THING_CURSOR_TEXT: u32 = 2;
pub const THING_CURSOR_EW_RESIZE: u32 = 3;
pub const THING_CURSOR_NS_RESIZE: u32 = 4;

pub const THING_INPUT_KEY: u32 = 0;
pub const THING_INPUT_TEXT: u32 = 1;
pub const THING_INPUT_COMPOSE: u32 = 2;
pub const THING_INPUT_POINTER_DOWN: u32 = 3;
pub const THING_INPUT_POINTER_MOVE: u32 = 4;
pub const THING_INPUT_POINTER_UP: u32 = 5;
pub const THING_INPUT_POINTER_CANCEL: u32 = 6;
pub const THING_INPUT_WHEEL: u32 = 7;
pub const THING_INPUT_FOCUS: u32 = 8;

pub const THING_MOD_SHIFT: u32 = 1;
pub const THING_MOD_CTRL: u32 = 2;
pub const THING_MOD_ALT: u32 = 4;
pub const THING_MOD_META: u32 = 8;

pub const THING_BUTTON_PRIMARY: u32 = 0;
pub const THING_BUTTON_SECONDARY: u32 = 1;
pub const THING_BUTTON_MIDDLE: u32 = 2;

pub const THING_WHEEL_UNITS: u32 = 0;
pub const THING_WHEEL_LINES: u32 = 1;

pub const THING_KEY_CHAR: u32 = 0;
pub const THING_KEY_ENTER: u32 = 1;
pub const THING_KEY_TAB: u32 = 2;
pub const THING_KEY_BACKSPACE: u32 = 3;
pub const THING_KEY_DELETE: u32 = 4;
pub const THING_KEY_ESCAPE: u32 = 5;
pub const THING_KEY_LEFT: u32 = 6;
pub const THING_KEY_RIGHT: u32 = 7;
pub const THING_KEY_UP: u32 = 8;
pub const THING_KEY_DOWN: u32 = 9;
pub const THING_KEY_HOME: u32 = 10;
pub const THING_KEY_END: u32 = 11;
pub const THING_KEY_PAGE_UP: u32 = 12;
pub const THING_KEY_PAGE_DOWN: u32 = 13;
pub const THING_KEY_INSERT: u32 = 14;
pub const THING_KEY_F: u32 = 15;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThingRgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThingSpan {
    pub off: u32,
    pub len: u32,
}

impl ThingSpan {
    const EMPTY: Self = Self { off: 0, len: 0 };
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThingGlyph {
    pub id: u32,
    pub x: f32,
    pub y: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThingPoint {
    pub x: f32,
    pub y: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThingCmd {
    pub kind: u32,
    pub color: ThingRgba,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius_or_size: f32,
    pub stroke_width: f32,
    pub off1: u32,
    pub len1: u32,
    pub off2: u32,
    pub len2: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThingIme {
    pub active: u32,
    pub multiline: u32,
    pub caret_x: f32,
    pub caret_y: f32,
    pub caret_w: f32,
    pub caret_h: f32,
    pub node: ThingSpan,
    pub text: ThingSpan,
    pub window_start: u32,
    pub selection_start: u32,
    pub selection_end: u32,
    pub has_composition: u32,
    pub composition_start: u32,
    pub composition_end: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThingEffect {
    pub kind: u32,
    pub target: ThingSpan,
    pub resume_bytes: ThingSpan,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThingDiagnostic {
    pub code: u32,
    pub has_node: u32,
    pub surface: ThingSpan,
    pub node: ThingSpan,
    pub detail: ThingSpan,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThingConfirming {
    pub surface_ptr: *const u8,
    pub node_ptr: *const u8,
    pub command_ptr: *const u8,
    pub text_ptr: *const u8,
    pub active: u32,
    pub surface_len: u32,
    pub node_len: u32,
    pub command_len: u32,
    pub text_len: u32,
    pub _pad: u32,
}

impl Default for ThingConfirming {
    fn default() -> Self {
        Self {
            surface_ptr: ptr::null(),
            node_ptr: ptr::null(),
            command_ptr: ptr::null(),
            text_ptr: ptr::null(),
            active: 0,
            surface_len: 0,
            node_len: 0,
            command_len: 0,
            text_len: 0,
            _pad: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThingInput {
    pub text_ptr: *const u8,
    pub kind: u32,
    pub text_len: u32,
    pub x: f32,
    pub y: f32,
    pub dx: f32,
    pub dy: f32,
    pub modifiers: u32,
    pub button: u32,
    pub wheel_unit: u32,
    pub key_kind: u32,
    pub key_code: u32,
    pub repeat: u32,
    pub focused: u32,
    pub has_cursor: u32,
    pub cursor_start: u32,
    pub cursor_end: u32,
}

impl Default for ThingInput {
    fn default() -> Self {
        Self {
            text_ptr: ptr::null(),
            kind: 0,
            text_len: 0,
            x: 0.0,
            y: 0.0,
            dx: 0.0,
            dy: 0.0,
            modifiers: 0,
            button: 0,
            wheel_unit: 0,
            key_kind: 0,
            key_code: 0,
            repeat: 0,
            focused: 0,
            has_cursor: 0,
            cursor_start: 0,
            cursor_end: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThingThemeColor {
    pub name_ptr: *const u8,
    pub name_len: u32,
    pub color: ThingRgba,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThingThemeStyle {
    pub name_ptr: *const u8,
    pub name_len: u32,
    pub color: ThingRgba,
    pub has_font: u32,
    pub font_id: u32,
    pub size: f32,
    pub bold: u32,
    pub italic: u32,
    pub underline: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThingStateMember {
    pub name_ptr: *const u8,
    pub name_len: u32,
    pub slot: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThingFrameView {
    pub commands_ptr: *const ThingCmd,
    pub glyphs_ptr: *const ThingGlyph,
    pub points_ptr: *const ThingPoint,
    pub bytes_ptr: *const u8,
    pub outbound_ptr: *const ThingSpan,
    pub effects_ptr: *const ThingEffect,
    pub diagnostics_ptr: *const ThingDiagnostic,
    pub next_wake_ms: i64,
    pub commands_len: u32,
    pub glyphs_len: u32,
    pub points_len: u32,
    pub bytes_len: u32,
    pub outbound_len: u32,
    pub effects_len: u32,
    pub diagnostics_len: u32,
    pub has_next_wake: u32,
    pub has_clipboard: u32,
    pub clipboard: ThingSpan,
    pub wants_pointer: u32,
    pub wants_keyboard: u32,
    pub cursor_shape: u32,
    pub is_confirming: u32,
    pub _pad: u32,
    pub ime: ThingIme,
}

impl Default for ThingFrameView {
    fn default() -> Self {
        Self {
            commands_ptr: ptr::null(),
            glyphs_ptr: ptr::null(),
            points_ptr: ptr::null(),
            bytes_ptr: ptr::null(),
            outbound_ptr: ptr::null(),
            effects_ptr: ptr::null(),
            diagnostics_ptr: ptr::null(),
            next_wake_ms: 0,
            commands_len: 0,
            glyphs_len: 0,
            points_len: 0,
            bytes_len: 0,
            outbound_len: 0,
            effects_len: 0,
            diagnostics_len: 0,
            has_next_wake: 0,
            has_clipboard: 0,
            clipboard: ThingSpan::EMPTY,
            wants_pointer: 0,
            wants_keyboard: 0,
            cursor_shape: THING_CURSOR_DEFAULT,
            is_confirming: 0,
            _pad: 0,
            ime: ThingIme::default(),
        }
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

#[derive(Default)]
struct FrameCache(ThingFrameView);

// SAFETY: Every pointer inside `ThingFrameView` borrows only `ThingHost`'s own heap-allocated
// `Vec` arenas (never thread-local state), and all other `ThingHost` fields are `Send`.
unsafe impl Send for FrameCache {}

pub struct ThingHost {
    core: Core,
    store: RecordStore,
    ids: SeqIds,
    schemas: HashMap<SchemaId, Vec<SchemaCatalogMember>>,
    pending: Vec<InputEvent>,
    commands: Vec<ThingCmd>,
    glyphs: Vec<ThingGlyph>,
    points: Vec<ThingPoint>,
    bytes: Vec<u8>,
    outbound: Vec<ThingSpan>,
    effects: Vec<ThingEffect>,
    diagnostics: Vec<ThingDiagnostic>,
    frame_view: FrameCache,
    last_error: String,
}

const _: fn() = || {
    fn assert_send<T: Send>() {}
    assert_send::<ThingHost>();
};

#[derive(Debug)]
enum FfiError {
    Null(&'static str),
    InvalidArg(String),
    InvalidUtf8(&'static str),
    InvalidFont(String),
    Codec(String),
    Internal(String),
}

impl FfiError {
    fn status(&self) -> i32 {
        match self {
            Self::Null(_) => THING_ERR_NULL,
            Self::InvalidArg(_) => THING_ERR_INVALID_ARG,
            Self::InvalidUtf8(_) => THING_ERR_INVALID_UTF8,
            Self::InvalidFont(_) => THING_ERR_INVALID_FONT,
            Self::Codec(_) => THING_ERR_CODEC,
            Self::Internal(_) => THING_ERR_INTERNAL,
        }
    }

    fn into_message(self) -> String {
        match self {
            Self::Null(msg) => msg.to_string(),
            Self::InvalidArg(msg) | Self::InvalidFont(msg) | Self::Codec(msg) | Self::Internal(msg) => msg,
            Self::InvalidUtf8(msg) => msg.to_string(),
        }
    }
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "rust panic across FFI boundary".to_string()
    }
}

fn ffi_call<F>(host: *mut ThingHost, f: F) -> i32
where
    F: FnOnce(&mut ThingHost) -> Result<(), FfiError>,
{
    if host.is_null() {
        return THING_ERR_NULL;
    }
    // SAFETY: Caller guarantees `host` came from `thing_host_create` and is not aliased.
    let host = unsafe { &mut *host };
    match catch_unwind(AssertUnwindSafe(|| {
        host.last_error.clear();
        f(host)
    })) {
        Ok(Ok(())) => THING_OK,
        Ok(Err(err)) => {
            let code = err.status();
            host.last_error = err.into_message();
            code
        }
        Err(payload) => {
            host.last_error = panic_message(&payload);
            THING_ERR_PANIC
        }
    }
}

unsafe fn slice_from_raw<'a, T>(ptr: *const T, len: u32, label: &'static str) -> Result<&'a [T], FfiError> {
    if len == 0 {
        return Ok(&[]);
    }
    if ptr.is_null() {
        return Err(FfiError::Null(label));
    }
    // SAFETY: Non-null pointer and positive `len` checked above; caller owns slice for call duration.
    Ok(unsafe { slice::from_raw_parts(ptr, len as usize) })
}

unsafe fn utf8_from_raw<'a>(ptr: *const u8, len: u32, label: &'static str) -> Result<&'a str, FfiError> {
    let bytes = unsafe { slice_from_raw(ptr, len, label)? };
    std::str::from_utf8(bytes).map_err(|_| FfiError::InvalidUtf8(label))
}

fn u32_len(len: usize) -> Result<u32, FfiError> {
    u32::try_from(len).map_err(|_| FfiError::Internal("arena size exceeds u32::MAX".into()))
}

fn slice_ptr<T>(slice: &[T]) -> *const T {
    if slice.is_empty() { ptr::null() } else { slice.as_ptr() }
}

fn str_ptr_len(s: &str) -> Result<(*const u8, u32), FfiError> {
    let len = u32_len(s.len())?;
    let ptr = if len == 0 { ptr::null() } else { s.as_ptr() };
    Ok((ptr, len))
}

fn push_bytes(arena: &mut Vec<u8>, bytes: &[u8]) -> Result<ThingSpan, FfiError> {
    if bytes.is_empty() {
        return Ok(ThingSpan::EMPTY);
    }
    let off = u32_len(arena.len())?;
    let len = u32_len(bytes.len())?;
    arena.extend_from_slice(bytes);
    Ok(ThingSpan { off, len })
}

fn push_str(arena: &mut Vec<u8>, s: &str) -> Result<ThingSpan, FfiError> {
    push_bytes(arena, s.as_bytes())
}

fn rgba_to_ffi(c: Rgba) -> ThingRgba {
    ThingRgba { r: c.r, g: c.g, b: c.b, a: c.a }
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

fn decode_modifiers(bits: u32) -> Result<Modifiers, FfiError> {
    if (bits & !0xF) != 0 {
        return Err(FfiError::InvalidArg("invalid modifier flags".into()));
    }
    Ok(Modifiers {
        shift: (bits & THING_MOD_SHIFT) != 0,
        ctrl: (bits & THING_MOD_CTRL) != 0,
        alt: (bits & THING_MOD_ALT) != 0,
        meta: (bits & THING_MOD_META) != 0,
    })
}

fn decode_button(button: u32) -> Result<PointerButton, FfiError> {
    match button {
        THING_BUTTON_PRIMARY => Ok(PointerButton::Primary),
        THING_BUTTON_SECONDARY => Ok(PointerButton::Secondary),
        THING_BUTTON_MIDDLE => Ok(PointerButton::Middle),
        _ => Err(FfiError::InvalidArg("invalid pointer button".into())),
    }
}

fn decode_wheel_unit(unit: u32) -> Result<WheelUnit, FfiError> {
    match unit {
        THING_WHEEL_UNITS => Ok(WheelUnit::Units),
        THING_WHEEL_LINES => Ok(WheelUnit::Lines),
        _ => Err(FfiError::InvalidArg("invalid wheel unit".into())),
    }
}

fn decode_key(key_kind: u32, key_code: u32) -> Result<Key, FfiError> {
    match key_kind {
        THING_KEY_CHAR => char::from_u32(key_code)
            .map(Key::Char)
            .ok_or_else(|| FfiError::InvalidArg("invalid Unicode scalar value in key_code".into())),
        THING_KEY_ENTER => Ok(Key::Enter),
        THING_KEY_TAB => Ok(Key::Tab),
        THING_KEY_BACKSPACE => Ok(Key::Backspace),
        THING_KEY_DELETE => Ok(Key::Delete),
        THING_KEY_ESCAPE => Ok(Key::Escape),
        THING_KEY_LEFT => Ok(Key::Left),
        THING_KEY_RIGHT => Ok(Key::Right),
        THING_KEY_UP => Ok(Key::Up),
        THING_KEY_DOWN => Ok(Key::Down),
        THING_KEY_HOME => Ok(Key::Home),
        THING_KEY_END => Ok(Key::End),
        THING_KEY_PAGE_UP => Ok(Key::PageUp),
        THING_KEY_PAGE_DOWN => Ok(Key::PageDown),
        THING_KEY_INSERT => Ok(Key::Insert),
        THING_KEY_F => {
            if (1..=255).contains(&key_code) {
                Ok(Key::F(key_code as u8))
            } else {
                Err(FfiError::InvalidArg("function key index must be 1..=255".into()))
            }
        }
        _ => Err(FfiError::InvalidArg("invalid key_kind".into())),
    }
}

unsafe fn decode_input_event(input: &ThingInput) -> Result<InputEvent, FfiError> {
    match input.kind {
        THING_INPUT_KEY => Ok(InputEvent::Key {
            key: decode_key(input.key_kind, input.key_code)?,
            modifiers: decode_modifiers(input.modifiers)?,
            repeat: input.repeat != 0,
        }),
        THING_INPUT_TEXT => {
            let text = unsafe { utf8_from_raw(input.text_ptr, input.text_len, "input text_ptr is null")? };
            Ok(InputEvent::Text(text.to_string()))
        }
        THING_INPUT_COMPOSE => {
            let text = unsafe { utf8_from_raw(input.text_ptr, input.text_len, "input text_ptr is null")? };
            let cursor = if input.has_cursor != 0 { Some((input.cursor_start, input.cursor_end)) } else { None };
            Ok(InputEvent::Compose { text: text.to_string(), cursor })
        }
        THING_INPUT_POINTER_DOWN => {
            if !input.x.is_finite() || !input.y.is_finite() {
                return Err(FfiError::InvalidArg("pointer coordinates must be finite".into()));
            }
            Ok(InputEvent::PointerDown {
                at: (input.x, input.y),
                button: decode_button(input.button)?,
                modifiers: decode_modifiers(input.modifiers)?,
            })
        }
        THING_INPUT_POINTER_MOVE => {
            if !input.x.is_finite() || !input.y.is_finite() {
                return Err(FfiError::InvalidArg("pointer coordinates must be finite".into()));
            }
            Ok(InputEvent::PointerMove {
                at: (input.x, input.y),
                modifiers: decode_modifiers(input.modifiers)?,
            })
        }
        THING_INPUT_POINTER_UP => {
            if !input.x.is_finite() || !input.y.is_finite() {
                return Err(FfiError::InvalidArg("pointer coordinates must be finite".into()));
            }
            Ok(InputEvent::PointerUp {
                at: (input.x, input.y),
                button: decode_button(input.button)?,
                modifiers: decode_modifiers(input.modifiers)?,
            })
        }
        THING_INPUT_POINTER_CANCEL => Ok(InputEvent::PointerCancel),
        THING_INPUT_WHEEL => {
            if !input.x.is_finite() || !input.y.is_finite() || !input.dx.is_finite() || !input.dy.is_finite() {
                return Err(FfiError::InvalidArg("wheel coordinates and deltas must be finite".into()));
            }
            Ok(InputEvent::Wheel {
                at: (input.x, input.y),
                delta: (input.dx, input.dy),
                unit: decode_wheel_unit(input.wheel_unit)?,
                modifiers: decode_modifiers(input.modifiers)?,
            })
        }
        THING_INPUT_FOCUS => Ok(InputEvent::Focus(input.focused != 0)),
        _ => Err(FfiError::InvalidArg("invalid input event kind".into())),
    }
}

impl ThingHost {
    fn new(client: String, timeout_ms: u32) -> Self {
        let mut config = Config::new(Metrics::Pixels, client);
        if timeout_ms > 0 {
            config.invocation_timeout_ms = timeout_ms;
        }
        let core = Core::new(config, Box::new(HbGpuMeasure::new()));
        Self {
            core,
            store: RecordStore::new(),
            ids: SeqIds::default(),
            schemas: HashMap::new(),
            pending: Vec::new(),
            commands: Vec::new(),
            glyphs: Vec::new(),
            points: Vec::new(),
            bytes: Vec::new(),
            outbound: Vec::new(),
            effects: Vec::new(),
            diagnostics: Vec::new(),
            frame_view: FrameCache::default(),
            last_error: String::new(),
        }
    }

    pub(crate) fn lower_ir_v1(&mut self, ir: &RenderIr) -> Result<(), FfiError> {
        validate(ir).map_err(|err| FfiError::Internal(format!("invalid RenderIr: {err}")))?;
        self.commands.clear();
        self.glyphs.clear();
        self.points.clear();

        let fill_color = |fill: FillPaint| -> Result<Rgba, FfiError> {
            match fill {
                FillPaint::Solid(color) => Ok(color),
                FillPaint::Gradient(idx) => ir
                    .gradient(idx)
                    .and_then(|g| ir.stops(g.stops))
                    .and_then(|stops| stops.first())
                    .map(|stop| stop.color)
                    .ok_or_else(|| FfiError::Internal("missing gradient stop".into())),
            }
        };

        let uniform_radius = |radii: CornerRadii, op: &str| -> Result<f32, FfiError> {
            if !radii.is_uniform() {
                return Err(FfiError::Internal(format!(
                    "non-uniform CornerRadii unsupported in ABI v1 ({op})"
                )));
            }
            Ok(radii.tl)
        };

        for &op in &ir.ops {
            let packed = match op {
                RenderOp::FillRect { rect, radii, fill, shadow: _ } => {
                    let radius = uniform_radius(radii, "FillRect")?;
                    let color = fill_color(fill)?;
                    ThingCmd {
                        kind: THING_CMD_FILL_RECT,
                        color: rgba_to_ffi(color),
                        x: rect.x,
                        y: rect.y,
                        w: rect.w,
                        h: rect.h,
                        radius_or_size: radius,
                        ..ThingCmd::default()
                    }
                }
                RenderOp::StrokeRect { rect, radii, width, fill, shadow: _ } => {
                    let radius = uniform_radius(radii, "StrokeRect")?;
                    let color = fill_color(fill)?;
                    ThingCmd {
                        kind: THING_CMD_STROKE_RECT,
                        color: rgba_to_ffi(color),
                        x: rect.x,
                        y: rect.y,
                        w: rect.w,
                        h: rect.h,
                        radius_or_size: radius,
                        stroke_width: width,
                        ..ThingCmd::default()
                    }
                }
                RenderOp::Text { origin, run, color, shadow: _ } => match run {
                    TextRunRef::Glyphs { font, size, glyphs, axes: _, palette: _ } => {
                        let glyphs = ir
                            .glyphs(glyphs)
                            .ok_or_else(|| FfiError::Internal("invalid glyph span".into()))?;
                        let len1 = u32_len(glyphs.len())?;
                        let off1 = if len1 == 0 { 0 } else { u32_len(self.glyphs.len())? };
                        self.glyphs.extend(glyphs.iter().map(|g| ThingGlyph { id: g.id, x: g.x, y: g.y }));
                        ThingCmd {
                            kind: THING_CMD_TEXT,
                            color: rgba_to_ffi(color),
                            x: origin.0,
                            y: origin.1,
                            radius_or_size: size,
                            off1,
                            len1,
                            off2: font.0,
                            ..ThingCmd::default()
                        }
                    }
                    TextRunRef::Cells { .. } => {
                        return Err(FfiError::Internal("unexpected cell text run in Pixels host".into()));
                    }
                },
                RenderOp::Image { rect, uri, alt } => {
                    let uri = ir
                        .str(uri)
                        .ok_or_else(|| FfiError::Internal("invalid image uri span".into()))?;
                    let alt = ir
                        .str(alt)
                        .ok_or_else(|| FfiError::Internal("invalid image alt span".into()))?;
                    let s1 = push_str(&mut self.bytes, uri)?;
                    let s2 = push_str(&mut self.bytes, alt)?;
                    ThingCmd {
                        kind: THING_CMD_IMAGE,
                        x: rect.x,
                        y: rect.y,
                        w: rect.w,
                        h: rect.h,
                        off1: s1.off,
                        len1: s1.len,
                        off2: s2.off,
                        len2: s2.len,
                        ..ThingCmd::default()
                    }
                }
                RenderOp::ClipPush { rect, radii } => {
                    let radius = uniform_radius(radii, "ClipPush")?;
                    ThingCmd {
                        kind: THING_CMD_CLIP_PUSH,
                        x: rect.x,
                        y: rect.y,
                        w: rect.w,
                        h: rect.h,
                        radius_or_size: radius,
                        ..ThingCmd::default()
                    }
                }
                RenderOp::ClipPop => ThingCmd { kind: THING_CMD_CLIP_POP, ..ThingCmd::default() },
                RenderOp::Polyline { points, width, cap: _, join: _, color } => {
                    let points = ir
                        .points(points)
                        .ok_or_else(|| FfiError::Internal("invalid polyline points span".into()))?;
                    let len1 = u32_len(points.len())?;
                    let off1 = if len1 == 0 { 0 } else { u32_len(self.points.len())? };
                    self.points.extend(points.iter().map(|&(x, y)| ThingPoint { x, y }));
                    ThingCmd {
                        kind: THING_CMD_POLYLINE,
                        color: rgba_to_ffi(color),
                        stroke_width: width,
                        off1,
                        len1,
                        ..ThingCmd::default()
                    }
                }
                RenderOp::Polygon { points, fill } => {
                    let points = ir
                        .points(points)
                        .ok_or_else(|| FfiError::Internal("invalid polygon points span".into()))?;
                    let color = fill_color(fill)?;
                    let len1 = u32_len(points.len())?;
                    let off1 = if len1 == 0 { 0 } else { u32_len(self.points.len())? };
                    self.points.extend(points.iter().map(|&(x, y)| ThingPoint { x, y }));
                    ThingCmd {
                        kind: THING_CMD_POLYGON,
                        color: rgba_to_ffi(color),
                        off1,
                        len1,
                        ..ThingCmd::default()
                    }
                }
                RenderOp::Embed { rect, slot_kind, slot_id } => {
                    let slot_kind = ir
                        .str(slot_kind)
                        .ok_or_else(|| FfiError::Internal("invalid embed slot_kind span".into()))?;
                    let slot_id = ir
                        .str(slot_id)
                        .ok_or_else(|| FfiError::Internal("invalid embed slot_id span".into()))?;
                    let s1 = push_str(&mut self.bytes, slot_kind)?;
                    let s2 = push_str(&mut self.bytes, slot_id)?;
                    ThingCmd {
                        kind: THING_CMD_EMBED,
                        x: rect.x,
                        y: rect.y,
                        w: rect.w,
                        h: rect.h,
                        off1: s1.off,
                        len1: s1.len,
                        off2: s2.off,
                        len2: s2.len,
                        ..ThingCmd::default()
                    }
                }
                RenderOp::Path { .. }
                | RenderOp::TransformPush { .. }
                | RenderOp::TransformPop
                | RenderOp::OpacityPush { .. }
                | RenderOp::OpacityPop => {
                    return Err(FfiError::Internal("v2 RenderOp unsupported in ABI v1".into()));
                }
            };
            self.commands.push(packed);
        }
        Ok(())
    }

    fn run_frame(&mut self, now_ms: i64, viewport_w: f32, viewport_h: f32, scale: f32) -> Result<*const ThingFrameView, FfiError> {
        if !viewport_w.is_finite() || !viewport_h.is_finite() || !scale.is_finite() {
            return Err(FfiError::InvalidArg("viewport and scale must be finite".into()));
        }
        self.commands.clear();
        self.glyphs.clear();
        self.points.clear();
        self.bytes.clear();
        self.outbound.clear();
        self.effects.clear();
        self.diagnostics.clear();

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

        self.lower_ir_v1(&output.ir)?;

        for inv in &output.outbound {
            let off = u32_len(self.bytes.len())?;
            rmp_serde::encode::write(&mut self.bytes, inv)
                .map_err(|e| FfiError::Internal(format!("outbound encode failed: {e}")))?;
            let len = u32_len(self.bytes.len() - off as usize)?;
            self.outbound.push(ThingSpan { off, len });
        }

        for effect in output.effects {
            let packed = match effect {
                HostEffect::OpenSurface { key } => ThingEffect {
                    kind: THING_EFFECT_OPEN_SURFACE,
                    target: push_str(&mut self.bytes, &key)?,
                    resume_bytes: ThingSpan::EMPTY,
                },
                HostEffect::OpenExternal { url, resume } => {
                    let target = push_str(&mut self.bytes, &url)?;
                    let off = u32_len(self.bytes.len())?;
                    let wire = (&resume.surface_key, resume.command.as_str(), resume.source.as_str(), &resume.items);
                    rmp_serde::encode::write(&mut self.bytes, &wire)
                        .map_err(|e| FfiError::Internal(format!("resume encode failed: {e}")))?;
                    let len = u32_len(self.bytes.len() - off as usize)?;
                    ThingEffect {
                        kind: THING_EFFECT_OPEN_EXTERNAL,
                        target,
                        resume_bytes: ThingSpan { off, len },
                    }
                }
            };
            self.effects.push(packed);
        }

        for diag in output.diagnostics {
            let surface = push_str(&mut self.bytes, &diag.surface)?;
            let (has_node, node) = match diag.node {
                Some(n) => (1, push_str(&mut self.bytes, n.as_str())?),
                None => (0, ThingSpan::EMPTY),
            };
            let detail = push_str(&mut self.bytes, &diag.detail)?;
            self.diagnostics.push(ThingDiagnostic {
                code: diag_code(diag.code),
                has_node,
                surface,
                node,
                detail,
            });
        }

        let ime = match output.ime {
            Some(ime) => {
                let node = push_str(&mut self.bytes, ime.node.as_str())?;
                let text = push_str(&mut self.bytes, &ime.window.text)?;
                let (has_composition, composition_start, composition_end) = match ime.window.composition {
                    Some((s, e)) => (1, s, e),
                    None => (0, 0, 0),
                };
                ThingIme {
                    active: 1,
                    multiline: u32::from(ime.multiline),
                    caret_x: ime.caret.x,
                    caret_y: ime.caret.y,
                    caret_w: ime.caret.w,
                    caret_h: ime.caret.h,
                    node,
                    text,
                    window_start: ime.window.start,
                    selection_start: ime.window.selection.0,
                    selection_end: ime.window.selection.1,
                    has_composition,
                    composition_start,
                    composition_end,
                }
            }
            None => ThingIme::default(),
        };

        let (has_clipboard, clipboard) = match output.clipboard {
            Some(text) => (1, push_str(&mut self.bytes, &text)?),
            None => (0, ThingSpan::EMPTY),
        };
        let (has_next_wake, next_wake_ms) = match output.next_wake {
            Some(ts) => (1, ts.0),
            None => (0, 0),
        };

        self.frame_view.0 = ThingFrameView {
            commands_ptr: slice_ptr(&self.commands),
            glyphs_ptr: slice_ptr(&self.glyphs),
            points_ptr: slice_ptr(&self.points),
            bytes_ptr: slice_ptr(&self.bytes),
            outbound_ptr: slice_ptr(&self.outbound),
            effects_ptr: slice_ptr(&self.effects),
            diagnostics_ptr: slice_ptr(&self.diagnostics),
            next_wake_ms,
            commands_len: u32_len(self.commands.len())?,
            glyphs_len: u32_len(self.glyphs.len())?,
            points_len: u32_len(self.points.len())?,
            bytes_len: u32_len(self.bytes.len())?,
            outbound_len: u32_len(self.outbound.len())?,
            effects_len: u32_len(self.effects.len())?,
            diagnostics_len: u32_len(self.diagnostics.len())?,
            has_next_wake,
            has_clipboard,
            clipboard,
            wants_pointer: u32::from(hints.wants_pointer),
            wants_keyboard: u32::from(hints.wants_keyboard),
            cursor_shape: hints.cursor_shape as u32,
            is_confirming: u32::from(self.core.confirming().is_some()),
            _pad: 0,
            ime,
        };
        Ok(&self.frame_view.0 as *const ThingFrameView)
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn thing_ffi_abi_version() -> u32 {
    THING_FFI_ABI_VERSION
}

/// # Safety
/// `out_host` must be a valid non-null writable pointer, and `client_ptr` (when `client_len > 0`)
/// must point to `client_len` readable UTF-8 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_create(
    client_ptr: *const u8,
    client_len: u32,
    timeout_ms: u32,
    out_host: *mut *mut ThingHost,
) -> i32 {
    if out_host.is_null() {
        return THING_ERR_NULL;
    }
    // SAFETY: Non-null pointer checked above.
    unsafe { *out_host = ptr::null_mut() };
    match catch_unwind(AssertUnwindSafe(|| {
        let client = unsafe { utf8_from_raw(client_ptr, client_len, "client_ptr is null")? }.to_string();
        let host = Box::new(ThingHost::new(client, timeout_ms));
        // SAFETY: Non-null `out_host` checked above.
        unsafe { *out_host = Box::into_raw(host) };
        Ok::<(), FfiError>(())
    })) {
        Ok(Ok(())) => THING_OK,
        Ok(Err(err)) => err.status(),
        Err(_) => THING_ERR_PANIC,
    }
}

/// # Safety
/// `host` must be null or a pointer returned by `thing_host_create` that has not yet been destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_destroy(host: *mut ThingHost) {
    if host.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees `host` was created by `thing_host_create` and is destroyed once.
        drop(unsafe { Box::from_raw(host) });
    }));
}

/// # Safety
/// `host`, `out_ptr`, and `out_len` must be valid non-null pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_last_error(
    host: *const ThingHost,
    out_ptr: *mut *const u8,
    out_len: *mut u32,
) -> i32 {
    if host.is_null() || out_ptr.is_null() || out_len.is_null() {
        return THING_ERR_NULL;
    }
    match catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Non-null pointers checked above.
        let host = unsafe { &*host };
        let (p, len) = str_ptr_len(&host.last_error)?;
        unsafe {
            *out_ptr = p;
            *out_len = len;
        }
        Ok::<(), FfiError>(())
    })) {
        Ok(Ok(())) => THING_OK,
        Ok(Err(err)) => err.status(),
        Err(_) => THING_ERR_PANIC,
    }
}

/// # Safety
/// `host` and `out_font_id` must be valid non-null pointers; `bytes_ptr` (when `bytes_len > 0`)
/// must point to `bytes_len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_register_font(
    host: *mut ThingHost,
    bytes_ptr: *const u8,
    bytes_len: u32,
    wght: f32,
    wdth: f32,
    slnt: f32,
    out_font_id: *mut u32,
) -> i32 {
    ffi_call(host, |host| {
        if out_font_id.is_null() {
            return Err(FfiError::Null("out_font_id is null"));
        }
        let bytes = unsafe { slice_from_raw(bytes_ptr, bytes_len, "bytes_ptr is null")? };
        let measure = host
            .core
            .measure_as_mut::<HbGpuMeasure>()
            .ok_or_else(|| FfiError::Internal("expected HbGpuMeasure".into()))?;
        let id = measure.register_font(bytes.to_vec(), wght, wdth, slnt).map_err(|err| match err {
            FontError::InvalidFont | FontError::InvalidFaceIndex => FfiError::InvalidFont(err.to_string()),
            FontError::InvalidAxis | FontError::InvalidSize | FontError::InvalidFeature | FontError::UnknownFace(_) => {
                FfiError::InvalidArg(err.to_string())
            }
        })?;
        // SAFETY: Non-null `out_font_id` checked above.
        unsafe { *out_font_id = id.0 };
        Ok(())
    })
}

/// # Safety
/// `host` must be valid; `colors_ptr`/`styles_ptr` (when their lengths > 0) must point to valid arrays.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_set_theme(
    host: *mut ThingHost,
    colors_ptr: *const ThingThemeColor,
    colors_len: u32,
    styles_ptr: *const ThingThemeStyle,
    styles_len: u32,
    scrollbar: f32,
) -> i32 {
    ffi_call(host, |host| {
        if !scrollbar.is_finite() {
            return Err(FfiError::InvalidArg("scrollbar must be finite".into()));
        }
        let colors = unsafe { slice_from_raw(colors_ptr, colors_len, "colors_ptr is null")? };
        let styles = unsafe { slice_from_raw(styles_ptr, styles_len, "styles_ptr is null")? };
        let mut theme = Theme::std();
        if scrollbar >= 0.0 {
            theme.scrollbar = scrollbar;
        }
        for c in colors {
            let name = unsafe { utf8_from_raw(c.name_ptr, c.name_len, "theme color name_ptr is null")? };
            theme.colors.insert(name.to_string(), Rgba { r: c.color.r, g: c.color.g, b: c.color.b, a: c.color.a });
        }
        for s in styles {
            let name = unsafe { utf8_from_raw(s.name_ptr, s.name_len, "theme style name_ptr is null")? };
            if !s.size.is_finite() || s.size <= 0.0 {
                return Err(FfiError::InvalidArg("theme style size must be finite and positive".into()));
            }
            theme.text.insert(
                name.to_string(),
                TextStyle {
                    color: Rgba { r: s.color.r, g: s.color.g, b: s.color.b, a: s.color.a },
                    font: (s.has_font != 0).then_some(FontId(s.font_id)),
                    size: s.size,
                    cells: CellStyle {
                        bold: s.bold != 0,
                        italic: s.italic != 0,
                        underline: s.underline != 0,
                    },
                    axes: Vec::new(),
                    features: Vec::new(),
                    palette: None,
                    shadow: None,
                },
            );
        }
        host.core.set_theme(theme);
        Ok(())
    })
}

/// # Safety
/// `host` must be valid; `schema_ptr` and `members_ptr` slices must be readable for their lengths.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_register_schema(
    host: *mut ThingHost,
    schema_ptr: *const u8,
    schema_len: u32,
    members_ptr: *const ThingStateMember,
    members_len: u32,
) -> i32 {
    ffi_call(host, |host| {
        let schema = unsafe { utf8_from_raw(schema_ptr, schema_len, "schema_ptr is null")? };
        if schema.is_empty() {
            return Err(FfiError::InvalidArg("schema id cannot be empty".into()));
        }
        let members = unsafe { slice_from_raw(members_ptr, members_len, "members_ptr is null")? };
        let mut catalog = Vec::with_capacity(members.len());
        for m in members {
            let name = unsafe { utf8_from_raw(m.name_ptr, m.name_len, "member name_ptr is null")? };
            if name.is_empty() {
                return Err(FfiError::InvalidArg("member name cannot be empty".into()));
            }
            catalog.push(SchemaCatalogMember {
                slot: m.slot,
                member_name: name.to_string(),
                type_name: "System.Object".into(),
                is_reference: false,
                is_many: false,
                target_schema_name: None,
                is_name: false,
                index_alias: None,
            });
        }
        host.schemas.insert(SchemaId::new(schema), catalog);
        Ok(())
    })
}

/// # Safety
/// `host` must be valid; every pointer/length pair must point to readable bytes for its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_admit_contract(
    host: *mut ThingHost,
    provider_ptr: *const u8,
    provider_len: u32,
    schema_ptr: *const u8,
    schema_len: u32,
    key_ptr: *const u8,
    key_len: u32,
    payload_ptr: *const u8,
    payload_len: u32,
    stored_at_ptr: *const u8,
    stored_at_len: u32,
) -> i32 {
    ffi_call(host, |host| {
        let provider = unsafe { utf8_from_raw(provider_ptr, provider_len, "provider_ptr is null")? };
        let schema = unsafe { utf8_from_raw(schema_ptr, schema_len, "schema_ptr is null")? };
        let key = unsafe { utf8_from_raw(key_ptr, key_len, "key_ptr is null")? };
        let payload = unsafe { slice_from_raw(payload_ptr, payload_len, "payload_ptr is null")? };
        let stored_at = unsafe { utf8_from_raw(stored_at_ptr, stored_at_len, "stored_at_ptr is null")? };
        let address = Address {
            provider: ProviderId::new(provider),
            schema: SchemaId::new(schema),
            key: RecordKey::new(key),
        };
        host.store.admit_contract(address, payload.to_vec(), stored_at, |_| Ok(()));
        Ok(())
    })
}

/// # Safety
/// `host` must be valid; every pointer/length pair must point to readable bytes for its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_admit_state(
    host: *mut ThingHost,
    provider_ptr: *const u8,
    provider_len: u32,
    schema_ptr: *const u8,
    schema_len: u32,
    key_ptr: *const u8,
    key_len: u32,
    payload_ptr: *const u8,
    payload_len: u32,
) -> i32 {
    ffi_call(host, |host| {
        let provider = unsafe { utf8_from_raw(provider_ptr, provider_len, "provider_ptr is null")? };
        let schema = unsafe { utf8_from_raw(schema_ptr, schema_len, "schema_ptr is null")? };
        let key = unsafe { utf8_from_raw(key_ptr, key_len, "key_ptr is null")? };
        let payload = unsafe { slice_from_raw(payload_ptr, payload_len, "payload_ptr is null")? };
        let schema_id = SchemaId::new(schema);
        let address = Address {
            provider: ProviderId::new(provider),
            schema: schema_id.clone(),
            key: RecordKey::new(key),
        };
        let rows = host.schemas.get(&schema_id).map_or(&[][..], Vec::as_slice);
        host.store.admit_state(address, payload.to_vec(), rows);
        Ok(())
    })
}

/// # Safety
/// `host` must be valid; every pointer/length pair must point to readable UTF-8 bytes for its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_delete_record(
    host: *mut ThingHost,
    provider_ptr: *const u8,
    provider_len: u32,
    schema_ptr: *const u8,
    schema_len: u32,
    key_ptr: *const u8,
    key_len: u32,
) -> i32 {
    ffi_call(host, |host| {
        let provider = unsafe { utf8_from_raw(provider_ptr, provider_len, "provider_ptr is null")? };
        let schema = unsafe { utf8_from_raw(schema_ptr, schema_len, "schema_ptr is null")? };
        let key = unsafe { utf8_from_raw(key_ptr, key_len, "key_ptr is null")? };
        let address = Address {
            provider: ProviderId::new(provider),
            schema: SchemaId::new(schema),
            key: RecordKey::new(key),
        };
        host.store.remove(&address);
        Ok(())
    })
}

/// # Safety
/// `host` must be valid; every pointer/length pair must point to readable UTF-8 bytes for its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_refuse_record(
    host: *mut ThingHost,
    provider_ptr: *const u8,
    provider_len: u32,
    schema_ptr: *const u8,
    schema_len: u32,
    key_ptr: *const u8,
    key_len: u32,
    detail_ptr: *const u8,
    detail_len: u32,
) -> i32 {
    ffi_call(host, |host| {
        let provider = unsafe { utf8_from_raw(provider_ptr, provider_len, "provider_ptr is null")? };
        let schema = unsafe { utf8_from_raw(schema_ptr, schema_len, "schema_ptr is null")? };
        let key = unsafe { utf8_from_raw(key_ptr, key_len, "key_ptr is null")? };
        let detail = unsafe { utf8_from_raw(detail_ptr, detail_len, "detail_ptr is null")? };
        let address = Address {
            provider: ProviderId::new(provider),
            schema: SchemaId::new(schema),
            key: RecordKey::new(key),
        };
        host.store.refuse(address, detail.to_string());
        Ok(())
    })
}

/// # Safety
/// `host` must be valid; every pointer/length pair must point to readable UTF-8 bytes for its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_purge_records(
    host: *mut ThingHost,
    provider_ptr: *const u8,
    provider_len: u32,
    schema_ptr: *const u8,
    schema_len: u32,
) -> i32 {
    ffi_call(host, |host| {
        let provider = unsafe { utf8_from_raw(provider_ptr, provider_len, "provider_ptr is null")? };
        let schema = unsafe { utf8_from_raw(schema_ptr, schema_len, "schema_ptr is null")? };
        host.store.purge(&ProviderId::new(provider), &SchemaId::new(schema));
        Ok(())
    })
}

/// # Safety
/// `host` must be valid; `provider_ptr` and `key_ptr` must point to readable UTF-8 bytes for their lengths.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_show_surface(
    host: *mut ThingHost,
    provider_ptr: *const u8,
    provider_len: u32,
    key_ptr: *const u8,
    key_len: u32,
) -> i32 {
    ffi_call(host, |host| {
        let provider = unsafe { utf8_from_raw(provider_ptr, provider_len, "provider_ptr is null")? };
        let key = unsafe { utf8_from_raw(key_ptr, key_len, "key_ptr is null")? };
        host.core.show(ProviderId::new(provider), RecordKey::new(key));
        Ok(())
    })
}

/// # Safety
/// `host` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_clear_surface(host: *mut ThingHost) -> i32 {
    ffi_call(host, |host| {
        host.core.clear_surface();
        Ok(())
    })
}

/// # Safety
/// `host` and `input` must be valid non-null pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_push_input(host: *mut ThingHost, input: *const ThingInput) -> i32 {
    ffi_call(host, |host| {
        if input.is_null() {
            return Err(FfiError::Null("input is null"));
        }
        // SAFETY: Non-null `input` checked above.
        let event = unsafe { decode_input_event(&*input)? };
        host.pending.push(event);
        Ok(())
    })
}

/// # Safety
/// `host` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_confirm(host: *mut ThingHost, accept: u32, now_ms: i64) -> i32 {
    ffi_call(host, |host| {
        host.core.confirm(
            accept != 0,
            Timestamp(now_ms),
            Ports { state: &mut host.store, ids: &mut host.ids },
        );
        Ok(())
    })
}

/// # Safety
/// `host` and `out_confirming` must be valid non-null pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_confirming(host: *mut ThingHost, out_confirming: *mut ThingConfirming) -> i32 {
    ffi_call(host, |host| {
        if out_confirming.is_null() {
            return Err(FfiError::Null("out_confirming is null"));
        }
        let packed = match host.core.confirming() {
            Some(c) => {
                let (surface_ptr, surface_len) = str_ptr_len(&c.surface)?;
                let (node_ptr, node_len) = str_ptr_len(c.node.as_str())?;
                let (command_ptr, command_len) = str_ptr_len(c.command.as_str())?;
                let (text_ptr, text_len) = str_ptr_len(&c.text)?;
                ThingConfirming {
                    surface_ptr,
                    node_ptr,
                    command_ptr,
                    text_ptr,
                    active: 1,
                    surface_len,
                    node_len,
                    command_len,
                    text_len,
                    _pad: 0,
                }
            }
            None => ThingConfirming::default(),
        };
        // SAFETY: Non-null `out_confirming` checked above.
        unsafe { *out_confirming = packed };
        Ok(())
    })
}

/// # Safety
/// `host` must be valid; `resume_ptr` must point to `resume_len` readable MessagePack bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_resume(
    host: *mut ThingHost,
    resume_ptr: *const u8,
    resume_len: u32,
    now_ms: i64,
) -> i32 {
    ffi_call(host, |host| {
        let bytes = unsafe { slice_from_raw(resume_ptr, resume_len, "resume_ptr is null")? };
        if bytes.is_empty() {
            return Err(FfiError::Codec("empty resume token".into()));
        }
        check_payload_depth(bytes).map_err(|e| FfiError::Codec(format!("resume token depth refused: {e}")))?;
        let mut cursor = Cursor::new(bytes);
        let (surface_key, command, source, items): (String, String, String, Vec<String>) =
            rmp_serde::from_read(&mut cursor).map_err(|e| FfiError::Codec(format!("malformed resume token: {e}")))?;
        if cursor.position() as usize != bytes.len() {
            return Err(FfiError::Codec("trailing bytes in resume token".into()));
        }
        let resume = Resume {
            surface_key,
            command: CommandId::new(command),
            source: NodeId::new(source),
            items,
        };
        host.core.resume(
            &resume,
            Timestamp(now_ms),
            Ports { state: &mut host.store, ids: &mut host.ids },
        );
        Ok(())
    })
}

/// # Safety
/// `host` and `out_frame` must be valid non-null pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_frame(
    host: *mut ThingHost,
    now_ms: i64,
    viewport_w: f32,
    viewport_h: f32,
    scale: f32,
    out_frame: *mut *const ThingFrameView,
) -> i32 {
    if !out_frame.is_null() {
        // SAFETY: Non-null `out_frame` checked above.
        unsafe { *out_frame = ptr::null() };
    }
    ffi_call(host, |host| {
        if out_frame.is_null() {
            return Err(FfiError::Null("out_frame is null"));
        }
        let view_ptr = host.run_frame(now_ms, viewport_w, viewport_h, scale)?;
        // SAFETY: Non-null `out_frame` checked above.
        unsafe { *out_frame = view_ptr };
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_cover_every_enum_modifier_and_error_arm() {
        assert_eq!(rgba_to_ffi(Rgba { r: 1, g: 2, b: 3, a: 4 }), ThingRgba { r: 1, g: 2, b: 3, a: 4 });
        assert_eq!(FfiError::Internal("boom".into()).status(), -7);
        assert_eq!(FfiError::Internal("boom".into()).into_message(), "boom");
        assert_eq!(FfiError::Null("nil").into_message(), "nil");
        assert_eq!(FfiError::InvalidUtf8("utf8").into_message(), "utf8");
        assert_eq!(panic_message(&"str panic"), "str panic");
        assert_eq!(panic_message(&String::from("owned panic")), "owned panic");
        assert_eq!(panic_message(&42u32), "rust panic across FFI boundary");

        assert_eq!(u32_len(0).ok(), Some(0));
        assert_eq!(u32_len(5).ok(), Some(5));
        assert_eq!(slice_ptr::<u8>(&[]), ptr::null());
        assert_eq!(str_ptr_len("").ok(), Some((ptr::null(), 0)));
        let non_empty = str_ptr_len("hi").unwrap();
        assert!(!non_empty.0.is_null());
        assert_eq!(non_empty.1, 2);
        let mut arena = Vec::new();
        assert_eq!(push_bytes(&mut arena, b"").ok(), Some(ThingSpan::EMPTY));
        assert_eq!(push_bytes(&mut arena, b"ab").ok(), Some(ThingSpan { off: 0, len: 2 }));

        // Modifiers: each single flag toggles exactly its field.
        assert_eq!(decode_modifiers(0).unwrap(), Modifiers::default());
        assert_eq!(decode_modifiers(THING_MOD_SHIFT).unwrap(), Modifiers { shift: true, ctrl: false, alt: false, meta: false });
        assert_eq!(decode_modifiers(THING_MOD_CTRL).unwrap(), Modifiers { shift: false, ctrl: true, alt: false, meta: false });
        assert_eq!(decode_modifiers(THING_MOD_ALT).unwrap(), Modifiers { shift: false, ctrl: false, alt: true, meta: false });
        assert_eq!(decode_modifiers(THING_MOD_META).unwrap(), Modifiers { shift: false, ctrl: false, alt: false, meta: true });

        // Buttons & wheel units.
        assert_eq!(decode_button(THING_BUTTON_PRIMARY).unwrap(), PointerButton::Primary);
        assert_eq!(decode_button(THING_BUTTON_SECONDARY).unwrap(), PointerButton::Secondary);
        assert_eq!(decode_button(THING_BUTTON_MIDDLE).unwrap(), PointerButton::Middle);
        assert_eq!(decode_wheel_unit(THING_WHEEL_UNITS).unwrap(), WheelUnit::Units);
        assert_eq!(decode_wheel_unit(THING_WHEEL_LINES).unwrap(), WheelUnit::Lines);

        // All 16 key variants.
        assert_eq!(decode_key(THING_KEY_CHAR, 'z' as u32).unwrap(), Key::Char('z'));
        assert_eq!(decode_key(THING_KEY_ENTER, 0).unwrap(), Key::Enter);
        assert_eq!(decode_key(THING_KEY_TAB, 0).unwrap(), Key::Tab);
        assert_eq!(decode_key(THING_KEY_BACKSPACE, 0).unwrap(), Key::Backspace);
        assert_eq!(decode_key(THING_KEY_DELETE, 0).unwrap(), Key::Delete);
        assert_eq!(decode_key(THING_KEY_ESCAPE, 0).unwrap(), Key::Escape);
        assert_eq!(decode_key(THING_KEY_LEFT, 0).unwrap(), Key::Left);
        assert_eq!(decode_key(THING_KEY_RIGHT, 0).unwrap(), Key::Right);
        assert_eq!(decode_key(THING_KEY_UP, 0).unwrap(), Key::Up);
        assert_eq!(decode_key(THING_KEY_DOWN, 0).unwrap(), Key::Down);
        assert_eq!(decode_key(THING_KEY_HOME, 0).unwrap(), Key::Home);
        assert_eq!(decode_key(THING_KEY_END, 0).unwrap(), Key::End);
        assert_eq!(decode_key(THING_KEY_PAGE_UP, 0).unwrap(), Key::PageUp);
        assert_eq!(decode_key(THING_KEY_PAGE_DOWN, 0).unwrap(), Key::PageDown);
        assert_eq!(decode_key(THING_KEY_INSERT, 0).unwrap(), Key::Insert);
        assert_eq!(decode_key(THING_KEY_F, 12).unwrap(), Key::F(12));
        assert!(decode_key(THING_KEY_F, 256).is_err());

        // All 27 diagnostic codes.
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
    fn lower_ir_v1_bridges_v1_ops_and_rejects_v2_and_non_uniform_radii() {
        use thing_core::layout::{FontAxis, FontTag, Glyph, Rect};
        use thing_core::render::{
            Affine2D, DropShadow, Gradient, GradientKind, GradientStop, IrSpan, PathOp,
            StrokeCap, StrokeJoin,
        };
        use thing_core::text::CellText;

        let rect = Rect { x: 1.0, y: 2.0, w: 20.0, h: 10.0 };
        let c0 = Rgba { r: 10, g: 20, b: 30, a: 255 };
        let c1 = Rgba { r: 40, g: 50, b: 60, a: 255 };

        // Happy path: uniform radii, Gradient first-stop downgrade, DropShadow/axes/palette/cap/join ignored, bytes preserved.
        let mut host = ThingHost::new("test".into(), 1000);
        host.bytes.extend_from_slice(b"keep");
        let mut ir = RenderIr::default();
        let shadow = ir.push_shadow(DropShadow { offset: (2.0, 2.0), blur_px: 4.0, color: c1 });
        let stops = ir.push_stops(&[
            GradientStop { offset: 0.0, color: c0 },
            GradientStop { offset: 1.0, color: c1 },
        ]);
        let grad = ir.push_gradient(Gradient {
            kind: GradientKind::Linear { start: (0.0, 0.0), end: (10.0, 0.0) },
            stops,
        });
        let glyphs = ir.push_glyphs(&[Glyph { id: 65, x: 1.0, y: 2.0 }]);
        let axes = ir.push_axes(&[FontAxis { tag: FontTag::WGHT, value: 700.0 }]);
        let pts = ir.push_points(&[(0.0, 0.0), (5.0, 5.0), (10.0, 0.0)]);
        let uri = ir.push_str("asset://x");
        let alt = ir.push_str("alt");

        ir.push_op(RenderOp::ClipPush { rect, radii: CornerRadii::uniform(3.0) });
        ir.push_op(RenderOp::FillRect { rect, radii: CornerRadii::uniform(2.0), fill: FillPaint::Gradient(grad), shadow: Some(shadow) });
        ir.push_op(RenderOp::StrokeRect { rect, radii: CornerRadii::uniform(1.0), width: 2.0, fill: FillPaint::Gradient(grad), shadow: Some(shadow) });
        ir.push_op(RenderOp::Text {
            origin: (3.0, 4.0),
            run: TextRunRef::Glyphs { font: FontId(1), size: 14.0, glyphs, axes, palette: Some(0) },
            color: c1,
            shadow: Some(shadow),
        });
        ir.push_op(RenderOp::Polyline { points: pts, width: 1.5, cap: StrokeCap::Round, join: StrokeJoin::Bevel, color: c0 });
        ir.push_op(RenderOp::Polygon { points: pts, fill: FillPaint::Gradient(grad) });
        ir.push_op(RenderOp::Image { rect, uri, alt });
        ir.push_op(RenderOp::ClipPop);

        host.lower_ir_v1(&ir).unwrap();
        assert_eq!(&host.bytes[..4], b"keep", "lower_ir_v1 must not clear self.bytes");
        assert_eq!(host.commands.len(), 8);
        assert_eq!(host.commands[1].kind, THING_CMD_FILL_RECT);
        assert_eq!(host.commands[1].color, rgba_to_ffi(c0));
        assert_eq!(host.commands[1].radius_or_size, 2.0);
        assert_eq!(host.commands[2].kind, THING_CMD_STROKE_RECT);
        assert_eq!(host.commands[2].color, rgba_to_ffi(c0));
        assert_eq!(host.commands[3].kind, THING_CMD_TEXT);
        assert_eq!(host.commands[3].len1, 1);
        assert_eq!(host.commands[5].kind, THING_CMD_POLYGON);
        assert_eq!(host.commands[5].color, rgba_to_ffi(c0));

        // Reject all 5 v2 ops.
        let v2_cases: Vec<Vec<RenderOp>> = vec![
            vec![RenderOp::Path { origin: (0.0, 0.0), ops: IrSpan::EMPTY, cache_key: None, fill: Some(FillPaint::Solid(c0)), stroke: None, shadow: None }],
            vec![RenderOp::TransformPush { matrix: Affine2D::IDENTITY }, RenderOp::TransformPop],
            vec![RenderOp::OpacityPush { alpha: 0.5 }, RenderOp::OpacityPop],
        ];
        for ops in v2_cases {
            let mut bad = RenderIr { ops, ..RenderIr::default() };
            let _ = &mut bad;
            assert!(matches!(host.lower_ir_v1(&bad), Err(FfiError::Internal(_))));
        }
        // Also test TransformPop / OpacityPop individually (fail validate or v2 rejection).
        for pop_op in [RenderOp::TransformPop, RenderOp::OpacityPop] {
            let bad = RenderIr { ops: vec![pop_op], ..RenderIr::default() };
            assert!(matches!(host.lower_ir_v1(&bad), Err(FfiError::Internal(_))));
        }
        // Also Path with non-empty ops.
        let mut path_ir = RenderIr::default();
        let path_ops = path_ir.push_path_ops(&[PathOp::MoveTo { x: 0.0, y: 0.0 }]);
        path_ir.push_op(RenderOp::Path { origin: (0.0, 0.0), ops: path_ops, cache_key: None, fill: Some(FillPaint::Solid(c0)), stroke: None, shadow: None });
        assert!(matches!(host.lower_ir_v1(&path_ir), Err(FfiError::Internal(_))));

        // Reject non-uniform CornerRadii on FillRect, StrokeRect, ClipPush.
        let asym = CornerRadii { tl: 1.0, tr: 2.0, br: 1.0, bl: 1.0 };
        for asym_ops in [
            vec![RenderOp::FillRect { rect, radii: asym, fill: FillPaint::Solid(c0), shadow: None }],
            vec![RenderOp::StrokeRect { rect, radii: asym, width: 1.0, fill: FillPaint::Solid(c0), shadow: None }],
            vec![RenderOp::ClipPush { rect, radii: asym }, RenderOp::ClipPop],
        ] {
            let bad = RenderIr { ops: asym_ops, ..RenderIr::default() };
            assert!(matches!(host.lower_ir_v1(&bad), Err(FfiError::Internal(_))));
        }

        // Reject invalid RenderIr (e.g. out-of-bounds span).
        let invalid_ir = RenderIr {
            ops: vec![RenderOp::Image { rect, uri: IrSpan::new(5, 1), alt: IrSpan::EMPTY }],
            ..RenderIr::default()
        };
        assert!(matches!(host.lower_ir_v1(&invalid_ir), Err(FfiError::Internal(_))));

        // Reject TextRunRef::Cells.
        let mut cells_ir = RenderIr::default();
        let ct = cells_ir.push_cell_text(CellText::new("hi"));
        cells_ir.push_op(RenderOp::Text {
            origin: (0.0, 0.0),
            run: TextRunRef::Cells { text: ct, style: CellStyle::default() },
            color: c0,
            shadow: None,
        });
        assert!(matches!(host.lower_ir_v1(&cells_ir), Err(FfiError::Internal(_))));
    }
}

