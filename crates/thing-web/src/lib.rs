//! Thin WebAssembly host over `thing-core`, `thing-state`, `thing-contract::wire::ws`,
//! pure-Rust `harfrust` text shaping (`WebMeasure`), and `skrifa` glyph outline extraction.
//!
//! All state, layout, shaping, editing, hit-testing, and WS frame decoding stay in Rust;
//! JS only paints `RenderIr` v3 Canvas 2D ops, bridges DOM/IME events, and moves raw WS binary frames.

mod glyphs;
pub mod measure;

use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Cursor;
use std::sync::{Arc, Mutex};

use cultcache_rs::check_payload_depth;
use thing_contract::wire::ws;
use thing_contract::{
    Channel, CommandResult, DatabaseEntry, Rgba, Seq, is_timestamp_text, provider_of_surface_key,
};
use thing_core::command::{HostEffect, Resume};
use thing_core::diagnostic::Code;
use thing_core::input::{CursorShape, InputEvent, Key, Modifiers, PointerButton, WheelUnit};
use thing_core::layout::{
    Constraint, FontAxis, FontFeature, FontId, FontTag, Leaf, Measure, TextLayout, TextRequest,
};
use thing_core::port::{Address, IdSource, Record};
use thing_core::render::{
    DropShadow, FillPaint, GradientKind, PathOp, RenderOp, StrokeCap, StrokeJoin, StrokeStyle,
    TextRunRef, expand_stroke, validate,
};
use thing_core::theme::{TextStyle, Theme};
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_state::RecordStore;
use wasm_bindgen::prelude::*;

use glyphs::GlyphCache;
pub use measure::WebMeasure;

pub const RENDER_IR_VERSION: u32 = 3;

pub const COLR_CMD_PUSH_TRANSFORM: u32 = 0;
pub const COLR_CMD_POP_TRANSFORM: u32 = 1;
pub const COLR_CMD_PUSH_CLIP_GLYPH: u32 = 2;
pub const COLR_CMD_PUSH_CLIP_BOX: u32 = 3;
pub const COLR_CMD_POP_CLIP: u32 = 4;
pub const COLR_CMD_FILL: u32 = 5;
pub const COLR_CMD_FILL_GLYPH: u32 = 6;
pub const COLR_CMD_PUSH_LAYER: u32 = 7;
pub const COLR_CMD_POP_LAYER: u32 = 8;

pub const COLR_BRUSH_SOLID: u32 = 0;
pub const COLR_BRUSH_LINEAR: u32 = 1;
pub const COLR_BRUSH_RADIAL: u32 = 2;
pub const COLR_BRUSH_SWEEP: u32 = 3;

pub const COLR_EXTEND_PAD: u32 = 0;
pub const COLR_EXTEND_REPEAT: u32 = 1;
pub const COLR_EXTEND_REFLECT: u32 = 2;

pub const OP_FILL_RECT: u32 = 0;
pub const OP_STROKE_RECT: u32 = 1;
pub const OP_POLYLINE: u32 = 2;
pub const OP_POLYGON: u32 = 3;
pub const OP_PATH: u32 = 4;
pub const OP_TEXT: u32 = 5;
pub const OP_IMAGE: u32 = 6;
pub const OP_EMBED: u32 = 7;
pub const OP_CLIP_PUSH: u32 = 8;
pub const OP_CLIP_POP: u32 = 9;
pub const OP_TRANSFORM_PUSH: u32 = 10;
pub const OP_TRANSFORM_POP: u32 = 11;
pub const OP_OPACITY_PUSH: u32 = 12;
pub const OP_OPACITY_POP: u32 = 13;

pub const PAINT_NONE: u32 = 0;
pub const PAINT_SOLID: u32 = 1;
pub const PAINT_GRADIENT: u32 = 2;

pub const GRADIENT_LINEAR: u32 = 0;
pub const GRADIENT_RADIAL: u32 = 1;

pub const CAP_BUTT: u32 = 0;
pub const CAP_SQUARE: u32 = 1;
pub const CAP_ROUND: u32 = 2;

pub const JOIN_MITER: u32 = 0;
pub const JOIN_ROUND: u32 = 1;
pub const JOIN_BEVEL: u32 = 2;

pub const PATH_MOVE_TO: u32 = 0;
pub const PATH_LINE_TO: u32 = 1;
pub const PATH_QUAD_TO: u32 = 2;
pub const PATH_CUBIC_TO: u32 = 3;
pub const PATH_CLOSE: u32 = 4;
pub const PATH_LINE: u32 = 5;
pub const PATH_RECT: u32 = 6;
pub const PATH_CIRCLE: u32 = 7;
pub const PATH_ROUNDED_RECT: u32 = 8;
pub const PATH_ARC: u32 = 9;

pub const NO_INDEX: u32 = u32::MAX;

pub const EFFECT_OPEN_SURFACE: u32 = 0;
pub const EFFECT_OPEN_EXTERNAL: u32 = 1;

pub const CURSOR_DEFAULT: u32 = 0;
pub const CURSOR_POINTER: u32 = 1;
pub const CURSOR_TEXT: u32 = 2;
pub const CURSOR_EW_RESIZE: u32 = 3;
pub const CURSOR_NS_RESIZE: u32 = 4;
pub const CURSOR_GRAB: u32 = 5;
pub const CURSOR_GRABBING: u32 = 6;
pub const CURSOR_MOVE: u32 = 7;
pub const CURSOR_NOT_ALLOWED: u32 = 8;
pub const CURSOR_CROSSHAIR: u32 = 9;
pub const CURSOR_NESW_RESIZE: u32 = 10;
pub const CURSOR_NWSE_RESIZE: u32 = 11;

pub const BUTTON_MASK_PRIMARY: u32 = 1;
pub const BUTTON_MASK_SECONDARY: u32 = 2;
pub const BUTTON_MASK_MIDDLE: u32 = 4;

fn encode_cursor(shape: CursorShape) -> u32 {
    match shape {
        CursorShape::Default => CURSOR_DEFAULT,
        CursorShape::Pointer => CURSOR_POINTER,
        CursorShape::Text => CURSOR_TEXT,
        CursorShape::EwResize => CURSOR_EW_RESIZE,
        CursorShape::NsResize => CURSOR_NS_RESIZE,
        CursorShape::Grab => CURSOR_GRAB,
        CursorShape::Grabbing => CURSOR_GRABBING,
        CursorShape::Move => CURSOR_MOVE,
        CursorShape::NotAllowed => CURSOR_NOT_ALLOWED,
        CursorShape::Crosshair => CURSOR_CROSSHAIR,
        CursorShape::NeswResize => CURSOR_NESW_RESIZE,
        CursorShape::NwseResize => CURSOR_NWSE_RESIZE,
    }
}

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

pub const STYLE_FLAG_BOLD: u8 = 1;
pub const STYLE_FLAG_ITALIC: u8 = 2;
pub const STYLE_FLAG_UNDERLINE: u8 = 4;
pub const STYLE_FLAG_SHADOW: u8 = 8;

pub const TRANSFORM_HAS_TRANSLATE: u32 = 1;
pub const TRANSFORM_HAS_Z_ORDER: u32 = 2;
pub const TRANSFORM_HAS_VISIBLE: u32 = 4;
pub const TRANSFORM_HAS_ROTATION: u32 = 8;
pub const TRANSFORM_HAS_SCALE: u32 = 16;

#[derive(Clone)]
struct SharedMeasure(Arc<Mutex<WebMeasure>>);

impl Measure for SharedMeasure {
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

fn ch(v: u8) -> Channel {
    Channel::try_new(v).expect("u8 fits Channel 0..=255")
}

fn pack_rgba(c: Rgba) -> u32 {
    (u32::from(c.r.get()) << 24)
        | (u32::from(c.g.get()) << 16)
        | (u32::from(c.b.get()) << 8)
        | u32::from(c.a.get())
}

fn unpack_rgba(packed: u32) -> Rgba {
    Rgba {
        r: ch((packed >> 24) as u8),
        g: ch((packed >> 16) as u8),
        b: ch((packed >> 8) as u8),
        a: ch(packed as u8),
    }
}

fn encode_cap(cap: StrokeCap) -> u32 {
    match cap {
        StrokeCap::Butt => CAP_BUTT,
        StrokeCap::Square => CAP_SQUARE,
        StrokeCap::Round => CAP_ROUND,
    }
}

fn encode_join(join: StrokeJoin) -> u32 {
    match join {
        StrokeJoin::Miter => JOIN_MITER,
        StrokeJoin::Round => JOIN_ROUND,
        StrokeJoin::Bevel => JOIN_BEVEL,
    }
}

fn encode_fill(fill: Option<FillPaint>) -> (u32, u32) {
    match fill {
        None => (PAINT_NONE, 0),
        Some(FillPaint::Solid(c)) => (PAINT_SOLID, pack_rgba(c)),
        Some(FillPaint::Gradient(idx)) => (PAINT_GRADIENT, idx.index),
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
        Code::InvalidInteraction => 27,
        Code::DuplicateShortcut => 28,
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

fn push_web_path_op(frame: &mut WebFrame, pop: &PathOp) {
    match *pop {
        PathOp::MoveTo { x, y } => {
            frame.path_kinds.push(PATH_MOVE_TO);
            frame.path_flags.push(0);
            frame.path_floats.extend_from_slice(&[x, y, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        }
        PathOp::LineTo { x, y } => {
            frame.path_kinds.push(PATH_LINE_TO);
            frame.path_flags.push(0);
            frame.path_floats.extend_from_slice(&[x, y, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        }
        PathOp::QuadTo { cx, cy, x, y } => {
            frame.path_kinds.push(PATH_QUAD_TO);
            frame.path_flags.push(0);
            frame.path_floats.extend_from_slice(&[cx, cy, x, y, 0.0, 0.0, 0.0, 0.0, 0.0]);
        }
        PathOp::CubicTo { c1x, c1y, c2x, c2y, x, y } => {
            frame.path_kinds.push(PATH_CUBIC_TO);
            frame.path_flags.push(0);
            frame.path_floats.extend_from_slice(&[c1x, c1y, c2x, c2y, x, y, 0.0, 0.0, 0.0]);
        }
        PathOp::Close => {
            frame.path_kinds.push(PATH_CLOSE);
            frame.path_flags.push(0);
            frame.path_floats.extend_from_slice(&[0.0; 9]);
        }
        PathOp::Line { x0, y0, w0, x1, y1, w1, cap } => {
            frame.path_kinds.push(PATH_LINE);
            frame.path_flags.push(encode_cap(cap));
            frame.path_floats.extend_from_slice(&[x0, y0, w0, x1, y1, w1, 0.0, 0.0, 0.0]);
        }
        PathOp::Rect { x, y, w, h, stroke_width } => {
            frame.path_kinds.push(PATH_RECT);
            frame.path_flags.push(u32::from(stroke_width.is_some()));
            frame.path_floats.extend_from_slice(&[
                x,
                y,
                w,
                h,
                stroke_width.unwrap_or(0.0),
                0.0,
                0.0,
                0.0,
                0.0,
            ]);
        }
        PathOp::Circle { cx, cy, r, stroke_width } => {
            frame.path_kinds.push(PATH_CIRCLE);
            frame.path_flags.push(u32::from(stroke_width.is_some()));
            frame.path_floats.extend_from_slice(&[
                cx,
                cy,
                r,
                stroke_width.unwrap_or(0.0),
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
            ]);
        }
        PathOp::RoundedRect { x, y, w, h, radii, stroke_width } => {
            frame.path_kinds.push(PATH_ROUNDED_RECT);
            frame.path_flags.push(u32::from(stroke_width.is_some()));
            frame.path_floats.extend_from_slice(&[
                x,
                y,
                w,
                h,
                radii.tl,
                radii.tr,
                radii.br,
                radii.bl,
                stroke_width.unwrap_or(0.0),
            ]);
        }
        PathOp::Arc { cx, cy, radius, start_rad, end_rad, stroke_width } => {
            frame.path_kinds.push(PATH_ARC);
            frame.path_flags.push(0);
            frame.path_floats.extend_from_slice(&[
                cx,
                cy,
                radius,
                start_rad,
                end_rad,
                stroke_width,
                0.0,
                0.0,
                0.0,
            ]);
        }
    }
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

#[derive(Default)]
struct ThemeStyleExtras<'a> {
    axis_counts: &'a [u32],
    axis_tags: &'a [u32],
    axis_values: &'a [f32],
    feature_counts: &'a [u32],
    feature_tags: &'a [u32],
    feature_values: &'a [u32],
    feature_starts: &'a [u32],
    feature_ends: &'a [u32],
    palettes: &'a [i32],
    shadow_offsets_blur: &'a [f32],
    shadow_rgba: &'a [u32],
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
    extras: &ThemeStyleExtras<'_>,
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
    if extras.axis_tags.len() != extras.axis_values.len() {
        return Err("style axis_tags and axis_values lengths differ".into());
    }
    if !extras.axis_counts.is_empty() && extras.axis_counts.len() != n_styles {
        return Err("style axis_counts length differs from style count".into());
    }
    if extras.axis_counts.is_empty() && !extras.axis_tags.is_empty() {
        return Err("style axis_counts must be provided when axis_tags is non-empty".into());
    }
    let expected_axes = extras
        .axis_counts
        .iter()
        .try_fold(0usize, |acc, &c| acc.checked_add(c as usize))
        .ok_or_else(|| String::from("style axis_counts sum overflows usize"))?;
    if expected_axes != extras.axis_tags.len() {
        return Err("style axis_counts sum does not match axis_tags length".into());
    }

    if extras.feature_tags.len() != extras.feature_values.len()
        || extras.feature_tags.len() != extras.feature_starts.len()
        || extras.feature_tags.len() != extras.feature_ends.len()
    {
        return Err("style feature array lengths differ".into());
    }
    if !extras.feature_counts.is_empty() && extras.feature_counts.len() != n_styles {
        return Err("style feature_counts length differs from style count".into());
    }
    if extras.feature_counts.is_empty() && !extras.feature_tags.is_empty() {
        return Err("style feature_counts must be provided when feature_tags is non-empty".into());
    }
    let expected_features = extras
        .feature_counts
        .iter()
        .try_fold(0usize, |acc, &c| acc.checked_add(c as usize))
        .ok_or_else(|| String::from("style feature_counts sum overflows usize"))?;
    if expected_features != extras.feature_tags.len() {
        return Err("style feature_counts sum does not match feature_tags length".into());
    }

    if !extras.palettes.is_empty() && extras.palettes.len() != n_styles {
        return Err("style palettes length differs from style count".into());
    }
    let expected_shadow_floats = n_styles
        .checked_mul(3)
        .ok_or_else(|| String::from("style shadow_offsets_blur length overflows usize"))?;
    if !extras.shadow_offsets_blur.is_empty()
        && extras.shadow_offsets_blur.len() != expected_shadow_floats
    {
        return Err("style shadow_offsets_blur length must equal style count * 3".into());
    }
    if !extras.shadow_rgba.is_empty() && extras.shadow_rgba.len() != n_styles {
        return Err("style shadow_rgba length differs from style count".into());
    }
    if extras.shadow_offsets_blur.is_empty() != extras.shadow_rgba.is_empty() {
        return Err("style shadow_offsets_blur and shadow_rgba must both be present or empty".into());
    }

    let mut axis_cursor = 0usize;
    let mut feat_cursor = 0usize;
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

        let axis_count = extras.axis_counts.get(i).copied().unwrap_or(0) as usize;
        let mut axes = Vec::with_capacity(axis_count);
        for j in 0..axis_count {
            let value = extras.axis_values[axis_cursor + j];
            if !value.is_finite() {
                return Err("theme style axis value must be finite".into());
            }
            axes.push(FontAxis {
                tag: FontTag(extras.axis_tags[axis_cursor + j].to_be_bytes()),
                value,
            });
        }
        axis_cursor += axis_count;

        let feat_count = extras.feature_counts.get(i).copied().unwrap_or(0) as usize;
        let mut features = Vec::with_capacity(feat_count);
        for j in 0..feat_count {
            let start = extras.feature_starts[feat_cursor + j];
            let end = extras.feature_ends[feat_cursor + j];
            if start > end {
                return Err("theme style feature start exceeds end".into());
            }
            features.push(FontFeature {
                tag: FontTag(extras.feature_tags[feat_cursor + j].to_be_bytes()),
                value: extras.feature_values[feat_cursor + j],
                start,
                end,
            });
        }
        feat_cursor += feat_count;

        let palette = extras
            .palettes
            .get(i)
            .copied()
            .filter(|&p| p >= 0)
            .map(|p| p as u32);

        let shadow = if (flags & STYLE_FLAG_SHADOW) != 0 {
            if extras.shadow_offsets_blur.is_empty() {
                return Err("theme style shadow arrays missing for STYLE_FLAG_SHADOW".into());
            }
            let base = i
                .checked_mul(3)
                .ok_or_else(|| String::from("style shadow offset index overflows usize"))?;
            let offset_x = extras.shadow_offsets_blur[base];
            let offset_y = extras.shadow_offsets_blur[base + 1];
            let blur_px = extras.shadow_offsets_blur[base + 2];
            if !offset_x.is_finite()
                || !offset_y.is_finite()
                || !blur_px.is_finite()
                || blur_px < 0.0
            {
                return Err("theme style shadow offsets must be finite and blur_px >= 0".into());
            }
            Some(DropShadow {
                offset: (offset_x, offset_y),
                blur_px,
                color: unpack_rgba(extras.shadow_rgba[i]),
            })
        } else {
            None
        };

        theme.text.insert(
            s_names[i].to_owned(),
            TextStyle {
                color: unpack_rgba(style_rgba[i]),
                font,
                size,
                axes,
                features,
                palette,
                shadow,
                underline: (flags & STYLE_FLAG_UNDERLINE) != 0,
                bold: (flags & STYLE_FLAG_BOLD) != 0,
                italic: (flags & STYLE_FLAG_ITALIC) != 0,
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

#[wasm_bindgen]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WebHostHints {
    wants_pointer: bool,
    wants_wheel: bool,
    wants_pointer_handler: bool,
    over_surface: bool,
    wants_keyboard: bool,
    cursor_shape: u32,
    dragging: bool,
    drag_over_surface: bool,
}

#[wasm_bindgen]
impl WebHostHints {
    #[wasm_bindgen(getter)]
    pub fn wants_pointer(&self) -> bool {
        self.wants_pointer
    }

    #[wasm_bindgen(getter)]
    pub fn wants_wheel(&self) -> bool {
        self.wants_wheel
    }

    #[wasm_bindgen(getter)]
    pub fn wants_pointer_handler(&self) -> bool {
        self.wants_pointer_handler
    }

    #[wasm_bindgen(getter)]
    pub fn over_surface(&self) -> bool {
        self.over_surface
    }

    #[wasm_bindgen(getter)]
    pub fn wants_keyboard(&self) -> bool {
        self.wants_keyboard
    }

    #[wasm_bindgen(getter)]
    pub fn cursor_shape(&self) -> u32 {
        self.cursor_shape
    }

    #[wasm_bindgen(getter)]
    pub fn dragging(&self) -> bool {
        self.dragging
    }

    #[wasm_bindgen(getter)]
    pub fn drag_over_surface(&self) -> bool {
        self.drag_over_surface
    }
}

/// Owned, packed `RenderIr` v3 frame snapshot returned to JS. Every getter copies out owned
/// `Vec<T>` arrays so mid-draw `glyph_outline()` calls never detach a linear-memory view.
#[wasm_bindgen]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WebFrame {
    op_kinds: Vec<u32>,
    op_data: Vec<u32>,
    op_floats: Vec<f32>,
    text_meta: Vec<u32>,
    glyph_ids: Vec<u32>,
    glyph_xy: Vec<f32>,
    points_xy: Vec<f32>,
    path_kinds: Vec<u32>,
    path_flags: Vec<u32>,
    path_floats: Vec<f32>,
    gradient_kinds: Vec<u32>,
    gradient_floats: Vec<f32>,
    gradient_spans: Vec<u32>,
    stop_offsets: Vec<f32>,
    stop_colors: Vec<u32>,
    shadow_floats: Vec<f32>,
    shadow_colors: Vec<u32>,
    axis_tags: Vec<u32>,
    axis_values: Vec<f32>,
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
    wants_wheel: bool,
    wants_pointer_handler: bool,
    over_surface: bool,
    wants_keyboard: bool,
    cursor_shape: u32,
    dragging: bool,
    drag_over_surface: bool,
    active_drag_payload: String,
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
    pub fn version(&self) -> u32 {
        RENDER_IR_VERSION
    }

    pub fn ops_len(&self) -> u32 {
        self.op_kinds.len() as u32
    }

    pub fn op_kinds(&self) -> Vec<u32> {
        self.op_kinds.clone()
    }

    pub fn op_data(&self) -> Vec<u32> {
        self.op_data.clone()
    }

    pub fn op_floats(&self) -> Vec<f32> {
        self.op_floats.clone()
    }

    pub fn text_meta(&self) -> Vec<u32> {
        self.text_meta.clone()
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

    pub fn path_kinds(&self) -> Vec<u32> {
        self.path_kinds.clone()
    }

    pub fn path_flags(&self) -> Vec<u32> {
        self.path_flags.clone()
    }

    pub fn path_floats(&self) -> Vec<f32> {
        self.path_floats.clone()
    }

    pub fn gradient_kinds(&self) -> Vec<u32> {
        self.gradient_kinds.clone()
    }

    pub fn gradient_floats(&self) -> Vec<f32> {
        self.gradient_floats.clone()
    }

    pub fn gradient_spans(&self) -> Vec<u32> {
        self.gradient_spans.clone()
    }

    pub fn stop_offsets(&self) -> Vec<f32> {
        self.stop_offsets.clone()
    }

    pub fn stop_colors(&self) -> Vec<u32> {
        self.stop_colors.clone()
    }

    pub fn shadow_floats(&self) -> Vec<f32> {
        self.shadow_floats.clone()
    }

    pub fn shadow_colors(&self) -> Vec<u32> {
        self.shadow_colors.clone()
    }

    pub fn axis_tags(&self) -> Vec<u32> {
        self.axis_tags.clone()
    }

    pub fn axis_values(&self) -> Vec<f32> {
        self.axis_values.clone()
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

    pub fn wants_wheel(&self) -> bool {
        self.wants_wheel
    }

    pub fn wants_pointer_handler(&self) -> bool {
        self.wants_pointer_handler
    }

    pub fn over_surface(&self) -> bool {
        self.over_surface
    }

    pub fn wants_keyboard(&self) -> bool {
        self.wants_keyboard
    }

    pub fn cursor_shape(&self) -> u32 {
        self.cursor_shape
    }

    pub fn dragging(&self) -> bool {
        self.dragging
    }

    pub fn drag_over_surface(&self) -> bool {
        self.drag_over_surface
    }

    pub fn active_drag_payload(&self) -> String {
        self.active_drag_payload.clone()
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

const MAX_STROKE_CACHE_ENTRIES: usize = 512;

fn f32_key_bits(v: f32) -> u32 {
    if v == 0.0 { 0 } else { v.to_bits() }
}

fn opt_f32_key_bits(v: Option<f32>) -> (u8, u32) {
    match v {
        None => (0, 0),
        Some(f) => (1, f32_key_bits(f)),
    }
}

fn cap_tag(c: StrokeCap) -> u8 {
    match c {
        StrokeCap::Butt => 0,
        StrokeCap::Square => 1,
        StrokeCap::Round => 2,
    }
}

fn join_tag(j: StrokeJoin) -> u8 {
    match j {
        StrokeJoin::Miter => 0,
        StrokeJoin::Round => 1,
        StrokeJoin::Bevel => 2,
    }
}

fn hash_path_op(op: &PathOp, state: &mut DefaultHasher) {
    match *op {
        PathOp::MoveTo { x, y } => {
            0u8.hash(state);
            f32_key_bits(x).hash(state);
            f32_key_bits(y).hash(state);
        }
        PathOp::LineTo { x, y } => {
            1u8.hash(state);
            f32_key_bits(x).hash(state);
            f32_key_bits(y).hash(state);
        }
        PathOp::QuadTo { cx, cy, x, y } => {
            2u8.hash(state);
            f32_key_bits(cx).hash(state);
            f32_key_bits(cy).hash(state);
            f32_key_bits(x).hash(state);
            f32_key_bits(y).hash(state);
        }
        PathOp::CubicTo { c1x, c1y, c2x, c2y, x, y } => {
            3u8.hash(state);
            f32_key_bits(c1x).hash(state);
            f32_key_bits(c1y).hash(state);
            f32_key_bits(c2x).hash(state);
            f32_key_bits(c2y).hash(state);
            f32_key_bits(x).hash(state);
            f32_key_bits(y).hash(state);
        }
        PathOp::Close => 4u8.hash(state),
        PathOp::Line { x0, y0, w0, x1, y1, w1, cap } => {
            5u8.hash(state);
            f32_key_bits(x0).hash(state);
            f32_key_bits(y0).hash(state);
            f32_key_bits(w0).hash(state);
            f32_key_bits(x1).hash(state);
            f32_key_bits(y1).hash(state);
            f32_key_bits(w1).hash(state);
            cap_tag(cap).hash(state);
        }
        PathOp::Rect { x, y, w, h, stroke_width } => {
            6u8.hash(state);
            f32_key_bits(x).hash(state);
            f32_key_bits(y).hash(state);
            f32_key_bits(w).hash(state);
            f32_key_bits(h).hash(state);
            opt_f32_key_bits(stroke_width).hash(state);
        }
        PathOp::Circle { cx, cy, r, stroke_width } => {
            7u8.hash(state);
            f32_key_bits(cx).hash(state);
            f32_key_bits(cy).hash(state);
            f32_key_bits(r).hash(state);
            opt_f32_key_bits(stroke_width).hash(state);
        }
        PathOp::RoundedRect { x, y, w, h, radii, stroke_width } => {
            8u8.hash(state);
            f32_key_bits(x).hash(state);
            f32_key_bits(y).hash(state);
            f32_key_bits(w).hash(state);
            f32_key_bits(h).hash(state);
            f32_key_bits(radii.tl).hash(state);
            f32_key_bits(radii.tr).hash(state);
            f32_key_bits(radii.br).hash(state);
            f32_key_bits(radii.bl).hash(state);
            opt_f32_key_bits(stroke_width).hash(state);
        }
        PathOp::Arc { cx, cy, radius, start_rad, end_rad, stroke_width } => {
            9u8.hash(state);
            f32_key_bits(cx).hash(state);
            f32_key_bits(cy).hash(state);
            f32_key_bits(radius).hash(state);
            f32_key_bits(start_rad).hash(state);
            f32_key_bits(end_rad).hash(state);
            f32_key_bits(stroke_width).hash(state);
        }
    }
}

fn eq_path_op(a: &PathOp, b: &PathOp) -> bool {
    match (*a, *b) {
        (PathOp::MoveTo { x: ax, y: ay }, PathOp::MoveTo { x: bx, y: by }) => {
            f32_key_bits(ax) == f32_key_bits(bx) && f32_key_bits(ay) == f32_key_bits(by)
        }
        (PathOp::LineTo { x: ax, y: ay }, PathOp::LineTo { x: bx, y: by }) => {
            f32_key_bits(ax) == f32_key_bits(bx) && f32_key_bits(ay) == f32_key_bits(by)
        }
        (
            PathOp::QuadTo { cx: acx, cy: acy, x: ax, y: ay },
            PathOp::QuadTo { cx: bcx, cy: bcy, x: bx, y: by },
        ) => {
            f32_key_bits(acx) == f32_key_bits(bcx)
                && f32_key_bits(acy) == f32_key_bits(bcy)
                && f32_key_bits(ax) == f32_key_bits(bx)
                && f32_key_bits(ay) == f32_key_bits(by)
        }
        (
            PathOp::CubicTo { c1x: ac1x, c1y: ac1y, c2x: ac2x, c2y: ac2y, x: ax, y: ay },
            PathOp::CubicTo { c1x: bc1x, c1y: bc1y, c2x: bc2x, c2y: bc2y, x: bx, y: by },
        ) => {
            f32_key_bits(ac1x) == f32_key_bits(bc1x)
                && f32_key_bits(ac1y) == f32_key_bits(bc1y)
                && f32_key_bits(ac2x) == f32_key_bits(bc2x)
                && f32_key_bits(ac2y) == f32_key_bits(bc2y)
                && f32_key_bits(ax) == f32_key_bits(bx)
                && f32_key_bits(ay) == f32_key_bits(by)
        }
        (PathOp::Close, PathOp::Close) => true,
        (
            PathOp::Line { x0: ax0, y0: ay0, w0: aw0, x1: ax1, y1: ay1, w1: aw1, cap: ac },
            PathOp::Line { x0: bx0, y0: by0, w0: bw0, x1: bx1, y1: by1, w1: bw1, cap: bc },
        ) => {
            f32_key_bits(ax0) == f32_key_bits(bx0)
                && f32_key_bits(ay0) == f32_key_bits(by0)
                && f32_key_bits(aw0) == f32_key_bits(bw0)
                && f32_key_bits(ax1) == f32_key_bits(bx1)
                && f32_key_bits(ay1) == f32_key_bits(by1)
                && f32_key_bits(aw1) == f32_key_bits(bw1)
                && ac == bc
        }
        (
            PathOp::Rect { x: ax, y: ay, w: aw, h: ah, stroke_width: asw },
            PathOp::Rect { x: bx, y: by, w: bw, h: bh, stroke_width: bsw },
        ) => {
            f32_key_bits(ax) == f32_key_bits(bx)
                && f32_key_bits(ay) == f32_key_bits(by)
                && f32_key_bits(aw) == f32_key_bits(bw)
                && f32_key_bits(ah) == f32_key_bits(bh)
                && opt_f32_key_bits(asw) == opt_f32_key_bits(bsw)
        }
        (
            PathOp::Circle { cx: acx, cy: acy, r: ar, stroke_width: asw },
            PathOp::Circle { cx: bcx, cy: bcy, r: br, stroke_width: bsw },
        ) => {
            f32_key_bits(acx) == f32_key_bits(bcx)
                && f32_key_bits(acy) == f32_key_bits(bcy)
                && f32_key_bits(ar) == f32_key_bits(br)
                && opt_f32_key_bits(asw) == opt_f32_key_bits(bsw)
        }
        (
            PathOp::RoundedRect { x: ax, y: ay, w: aw, h: ah, radii: ar, stroke_width: asw },
            PathOp::RoundedRect { x: bx, y: by, w: bw, h: bh, radii: br, stroke_width: bsw },
        ) => {
            f32_key_bits(ax) == f32_key_bits(bx)
                && f32_key_bits(ay) == f32_key_bits(by)
                && f32_key_bits(aw) == f32_key_bits(bw)
                && f32_key_bits(ah) == f32_key_bits(bh)
                && f32_key_bits(ar.tl) == f32_key_bits(br.tl)
                && f32_key_bits(ar.tr) == f32_key_bits(br.tr)
                && f32_key_bits(ar.br) == f32_key_bits(br.br)
                && f32_key_bits(ar.bl) == f32_key_bits(br.bl)
                && opt_f32_key_bits(asw) == opt_f32_key_bits(bsw)
        }
        (
            PathOp::Arc { cx: acx, cy: acy, radius: ar, start_rad: asr, end_rad: aer, stroke_width: asw },
            PathOp::Arc { cx: bcx, cy: bcy, radius: br, start_rad: bsr, end_rad: ber, stroke_width: bsw },
        ) => {
            f32_key_bits(acx) == f32_key_bits(bcx)
                && f32_key_bits(acy) == f32_key_bits(bcy)
                && f32_key_bits(ar) == f32_key_bits(br)
                && f32_key_bits(asr) == f32_key_bits(bsr)
                && f32_key_bits(aer) == f32_key_bits(ber)
                && f32_key_bits(asw) == f32_key_bits(bsw)
        }
        _ => false,
    }
}

fn eq_stroke_key(a_ops: &[PathOp], a_style: StrokeStyle, b_ops: &[PathOp], b_style: StrokeStyle) -> bool {
    a_ops.len() == b_ops.len()
        && f32_key_bits(a_style.width) == f32_key_bits(b_style.width)
        && a_style.cap == b_style.cap
        && a_style.join == b_style.join
        && f32_key_bits(a_style.miter_limit) == f32_key_bits(b_style.miter_limit)
        && a_ops.iter().zip(b_ops).all(|(x, y)| eq_path_op(x, y))
}

fn hash_stroke_key(ops: &[PathOp], style: StrokeStyle) -> u64 {
    let mut hasher = DefaultHasher::new();
    ops.len().hash(&mut hasher);
    for op in ops {
        hash_path_op(op, &mut hasher);
    }
    f32_key_bits(style.width).hash(&mut hasher);
    cap_tag(style.cap).hash(&mut hasher);
    join_tag(style.join).hash(&mut hasher);
    f32_key_bits(style.miter_limit).hash(&mut hasher);
    hasher.finish()
}

struct StrokeCacheEntry {
    ops: Vec<PathOp>,
    style: StrokeStyle,
    expanded: Vec<PathOp>,
}

#[derive(Default)]
struct StrokeCache {
    buckets: HashMap<u64, Vec<StrokeCacheEntry>>,
    order: VecDeque<u64>,
    len: usize,
    #[cfg(test)]
    hits: usize,
    #[cfg(test)]
    misses: usize,
}

impl StrokeCache {
    fn clear(&mut self) {
        self.buckets.clear();
        self.order.clear();
        self.len = 0;
    }

    fn get_or_expand(&mut self, path_ops: &[PathOp], style: StrokeStyle) -> &[PathOp] {
        let hash = hash_stroke_key(path_ops, style);
        if let Some(bucket) = self.buckets.get(&hash)
            && let Some(pos) = bucket
                .iter()
                .position(|e| eq_stroke_key(&e.ops, e.style, path_ops, style))
        {
            #[cfg(test)]
            {
                self.hits += 1;
            }
            return &self.buckets[&hash][pos].expanded;
        }
        #[cfg(test)]
        {
            self.misses += 1;
        }
        while self.len >= MAX_STROKE_CACHE_ENTRIES {
            let Some(oldest_hash) = self.order.pop_front() else {
                break;
            };
            if let Some(bucket) = self.buckets.get_mut(&oldest_hash) {
                if !bucket.is_empty() {
                    bucket.remove(0);
                    self.len = self.len.saturating_sub(1);
                }
                if bucket.is_empty() {
                    self.buckets.remove(&oldest_hash);
                }
            }
        }
        let expanded = expand_stroke(path_ops, style);
        let bucket = self.buckets.entry(hash).or_default();
        bucket.push(StrokeCacheEntry {
            ops: path_ops.to_vec(),
            style,
            expanded,
        });
        let idx = bucket.len() - 1;
        self.order.push_back(hash);
        self.len += 1;
        &self.buckets[&hash][idx].expanded
    }
}

/// Pure-Rust web host (zero `JsValue`, rlib-testable).
pub struct WebHost {
    core: Core,
    measure: SharedMeasure,
    store: RecordStore,
    ids: SeqIds,
    pending: Vec<InputEvent>,
    glyphs: GlyphCache,
    stroke_cache: StrokeCache,
}

impl WebHost {
    pub fn new(client: impl Into<String>, timeout_ms: u32) -> Self {
        let measure = SharedMeasure(Arc::new(Mutex::new(WebMeasure::new())));
        let mut config = Config::new(client.into());
        if timeout_ms > 0 {
            config.invocation_timeout_ms = timeout_ms;
        }
        let core = Core::new(config, Box::new(measure.clone()));
        Self {
            core,
            measure,
            store: RecordStore::new(),
            ids: SeqIds::default(),
            pending: Vec::new(),
            glyphs: GlyphCache::default(),
            stroke_cache: StrokeCache::default(),
        }
    }

    pub fn set_text_change_debounce_ms(&mut self, ms: u32) {
        self.core.set_text_change_debounce_ms(ms);
    }

    pub fn set_stream_timeout_ms(&mut self, ms: u32) {
        self.core.set_stream_timeout_ms(ms);
    }

    pub fn register_font(
        &mut self,
        bytes: Vec<u8>,
        wght: f32,
        wdth: f32,
        slnt: f32,
    ) -> Result<u32, String> {
        if glyphs::parse_upem(&bytes, 0).is_none() {
            return Err("invalid font bytes or zero units_per_em".into());
        }
        let axes = [
            FontAxis { tag: FontTag::WGHT, value: wght },
            FontAxis { tag: FontTag::WDTH, value: wdth },
            FontAxis { tag: FontTag::SLNT, value: slnt },
        ];
        let mut guard = self.measure.0.lock().unwrap_or_else(|e| e.into_inner());
        let id = guard
            .register_font_with_axes(bytes, &axes)
            .map_err(|e| e.to_string())?;
        Ok(id.0)
    }

    pub fn register_face(&mut self, bytes: Vec<u8>, face_index: u32) -> Result<u32, String> {
        let mut guard = self.measure.0.lock().unwrap_or_else(|e| e.into_inner());
        let (_, id) = guard
            .register_face_font(bytes, face_index)
            .map_err(|e| e.to_string())?;
        Ok(id.0)
    }

    pub fn register_font_variant(
        &mut self,
        base_font_id: u32,
        bold: bool,
        italic: bool,
        bytes: Vec<u8>,
        face_index: u32,
    ) -> Result<u32, String> {
        let face_id = {
            let mut guard = self.measure.0.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .register_font_variant(FontId(base_font_id), bold, italic, bytes, face_index)
                .map_err(|e| e.to_string())?
        };
        self.core.invalidate_layout();
        Ok(face_id.0)
    }

    pub fn set_font_fallback(&mut self, font_ids: &[u32], inherit_axes: bool) -> Result<(), String> {
        let ids: Vec<FontId> = font_ids.iter().copied().map(FontId).collect();
        let mut guard = self.measure.0.lock().unwrap_or_else(|e| e.into_inner());
        guard.set_font_fallback(&ids, inherit_axes)
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.core.set_theme(theme);
    }

    /// Decode and apply one inbound binary WebSocket frame (`0x01..=0x05`).
    /// Returns `true` when the frame mutated store state or surface selection.
    pub fn apply_ws_frame(&mut self, bytes: &[u8]) -> Result<bool, String> {
        let frame = ws::decode(bytes).map_err(|e| e.to_string())?;
        match frame {
            ws::Frame::SchemaCatalog { schema_name, members } => self
                .store
                .register_schema(schema_name, members)
                .map_err(|e| e.to_string()),
            ws::Frame::AdmitContract {
                provider_id,
                schema_name,
                record_key,
                stored_at,
                payload,
            } => {
                let address = Address {
                    provider: provider_id.clone(),
                    schema: schema_name,
                    key: record_key.clone(),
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
                    provider: provider_id,
                    schema: schema_name,
                    key: record_key,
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
                    provider: provider_id,
                    schema: schema_name,
                    key: record_key,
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
                self.core.show(provider_id, surface_key);
                Ok(true)
            }
            ws::Frame::CommandInvocation { .. } => {
                Err("inbound CommandInvocation (0x10) frame is invalid on client".into())
            }
        }
    }

    /// Fail an outbound `CommandInvocation` locally when the WebSocket is disconnected so `Core`
    /// unlocks `:disabled` and surfaces `reason` on the very next frame instead of waiting for the
    /// 15-second invocation timeout. Accepts either an outbound `0x10` WS frame or raw MessagePack
    /// `CommandInvocation` bytes.
    pub fn fail_disconnected_invocation(
        &mut self,
        invocation_bytes: &[u8],
        reason: &str,
    ) -> Result<bool, String> {
        if invocation_bytes.is_empty() {
            return Err("empty invocation bytes".into());
        }
        let inv = match ws::decode(invocation_bytes) {
            Ok(ws::Frame::CommandInvocation { provider_id, payload }) => {
                let decoded = thing_contract::wire::decode_invocation(&payload)
                    .map_err(|e| format!("invocation decode failed: {e}"))?;
                let expected_provider = provider_of_surface_key(&decoded.surface_key)
                    .ok_or_else(|| {
                        format!(
                            "invocation surface key {:?} has no provider",
                            decoded.surface_key
                        )
                    })?;
                if expected_provider != provider_id {
                    return Err(format!(
                        "invocation provider_id {:?} does not match surface key provider {:?}",
                        provider_id, expected_provider
                    ));
                }
                decoded
            }
            Ok(_) => return Ok(false),
            Err(_) => thing_contract::wire::decode_invocation(invocation_bytes)
                .map_err(|e| format!("invocation decode failed: {e}"))?,
        };
        let provider = provider_of_surface_key(&inv.surface_key)
            .ok_or_else(|| {
                format!(
                    "invocation surface key {:?} has no provider",
                    inv.surface_key
                )
            })?
            .to_owned();
        let result = CommandResult::failed(&inv, Seq::first(), reason);
        let (result_key, result_payload) = thing_contract::wire::encode_result(&result)
            .map_err(|e| format!("result encode failed: {e}"))?;
        let stored_at = if is_timestamp_text(&inv.issued_at) {
            inv.issued_at.as_str()
        } else {
            "2026-01-01T00:00:00Z"
        };
        let address = Address {
            provider,
            schema: CommandResult::SCHEMA_NAME.to_owned(),
            key: result_key,
        };
        self.store
            .admit_contract_checked(address, result_payload, stored_at, |_| Ok(()))?;
        Ok(true)
    }

    /// Reset `Core` and `RecordStore` on WebSocket reconnect while retaining loaded fonts
    /// (`SharedMeasure`), `Theme`, and timing config so `Ledger` and `RecordStore` never desync.
    pub fn reset_store(&mut self) {
        self.core.reset();
        self.store = RecordStore::new();
        self.pending.clear();
        self.stroke_cache.clear();
    }

    pub fn show_surface_key(&mut self, key: &str) -> Result<(), String> {
        let Some(provider) = provider_of_surface_key(key) else {
            return Err(format!("invalid surface key {key:?}"));
        };
        self.core.show(provider.to_owned(), key.to_owned());
        Ok(())
    }

    pub fn clear_surface(&mut self) {
        self.core.clear_surface();
    }

    pub fn clear_focus(&mut self) {
        self.core.clear_focus();
    }

    pub fn reset_drafts(&mut self) {
        self.core.reset_drafts(None);
    }

    pub fn would_start_pointer_press(&self, x: f32, y: f32, button: u8, fresh: bool) -> bool {
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        let Ok(btn) = decode_button(u32::from(button)) else {
            return false;
        };
        if fresh {
            self.core.would_start_pointer_press_fresh((x, y), btn)
        } else {
            self.core.would_start_pointer_press((x, y), btn)
        }
    }

    pub fn wants_wheel_delta(&self, x: f32, y: f32, dx: f32, dy: f32) -> bool {
        self.core.wants_wheel_delta(x, y, dx, dy)
    }

    pub fn scroll_to(
        &mut self,
        surface_key: &str,
        node_id: &str,
        x: f32,
        y: f32,
    ) -> Result<bool, String> {
        self.core
            .scroll_to(surface_key, node_id, x, y)
            .map_err(str::to_owned)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_node_transforms(
        &mut self,
        surface_key: &str,
        ids_nul: &str,
        flags: &[u32],
        tx_ty: &[f32],
        rotation_rad: &[f32],
        scale_x_y: &[f32],
        z_order: &[f64],
        visible: &[u8],
    ) -> Result<(), String> {
        let ids: Vec<&str> = if ids_nul.is_empty() {
            Vec::new()
        } else {
            ids_nul.split('\0').collect()
        };
        let n = ids.len();
        if flags.len() != n
            || tx_ty.len() != n * 2
            || rotation_rad.len() != n
            || scale_x_y.len() != n * 2
            || z_order.len() != n
            || visible.len() != n
        {
            return Err("transform array lengths differ".into());
        }
        let valid_flags = TRANSFORM_HAS_TRANSLATE
            | TRANSFORM_HAS_Z_ORDER
            | TRANSFORM_HAS_VISIBLE
            | TRANSFORM_HAS_ROTATION
            | TRANSFORM_HAS_SCALE;
        let mut updates = Vec::with_capacity(n);
        for (i, &id) in ids.iter().enumerate() {
            let f = flags[i];
            if (f & !valid_flags) != 0 {
                return Err("invalid transform flags".into());
            }
            let ov = thing_core::NodeTransformOverride {
                translate: ((f & TRANSFORM_HAS_TRANSLATE) != 0)
                    .then_some((tx_ty[i * 2], tx_ty[i * 2 + 1])),
                rotation_rad: ((f & TRANSFORM_HAS_ROTATION) != 0).then_some(rotation_rad[i]),
                scale: ((f & TRANSFORM_HAS_SCALE) != 0)
                    .then_some((scale_x_y[i * 2], scale_x_y[i * 2 + 1])),
                z_order: ((f & TRANSFORM_HAS_Z_ORDER) != 0).then_some(z_order[i]),
                visible: ((f & TRANSFORM_HAS_VISIBLE) != 0).then_some(visible[i] != 0),
            };
            updates.push((id, ov));
        }
        self.core
            .set_node_transforms(surface_key, &updates)
            .map_err(str::to_owned)
    }

    pub fn clear_node_transforms(
        &mut self,
        surface_key: Option<&str>,
        ids_nul: Option<&str>,
    ) -> Result<(), String> {
        if matches!(surface_key, Some("")) {
            return Err("surface_key cannot be empty".into());
        }
        if surface_key.is_none() && ids_nul.is_some() {
            return Err("node_ids require surface_key".into());
        }
        match ids_nul {
            Some("") => Ok(()),
            Some(s) => {
                let ids: Vec<&str> = s.split('\0').collect();
                if ids.iter().any(|id| id.is_empty()) {
                    return Err("node_id cannot be empty".into());
                }
                self.core.clear_node_transforms(surface_key, Some(&ids));
                Ok(())
            }
            None => {
                self.core.clear_node_transforms(surface_key, None);
                Ok(())
            }
        }
    }

    pub fn push_key(
        &mut self,
        key_kind: u32,
        key_code: u32,
        modifiers: u32,
        repeat: bool,
    ) -> Result<(), String> {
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

    pub fn push_pointer_down(
        &mut self,
        x: f32,
        y: f32,
        button: u32,
        modifiers: u32,
    ) -> Result<(), String> {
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

    pub fn push_pointer_move(
        &mut self,
        x: f32,
        y: f32,
        buttons: u32,
        modifiers: u32,
    ) -> Result<(), String> {
        if !x.is_finite() || !y.is_finite() {
            return Err("pointer coordinates must be finite".into());
        }
        let event = InputEvent::PointerMove {
            at: (x, y),
            buttons,
            modifiers: decode_modifiers(modifiers)?,
        };
        if let Some(last @ InputEvent::PointerMove { .. }) = self.pending.last_mut() {
            *last = event;
        } else {
            self.pending.push(event);
        }
        Ok(())
    }

    pub fn push_pointer_up(
        &mut self,
        x: f32,
        y: f32,
        button: u32,
        modifiers: u32,
    ) -> Result<(), String> {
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

    pub fn push_cursor_left(&mut self) {
        self.pending.push(InputEvent::CursorLeft);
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

    pub fn host_hints_at(&self, x: f32, y: f32) -> Result<WebHostHints, String> {
        if !x.is_finite() || !y.is_finite() {
            return Err("pointer coordinates must be finite".into());
        }
        let mut hints = self.core.host_hints(Some((x, y)));
        if !self.pending.is_empty() {
            hints.wants_keyboard = self.core.pending_wants_keyboard(&self.pending, hints.wants_keyboard);
        }
        Ok(WebHostHints {
            wants_pointer: hints.wants_pointer,
            wants_wheel: hints.wants_wheel,
            wants_pointer_handler: hints.wants_pointer_handler,
            over_surface: hints.over_surface,
            wants_keyboard: hints.wants_keyboard,
            cursor_shape: encode_cursor(hints.cursor_shape),
            dragging: hints.dragging,
            drag_over_surface: hints.drag_over_surface,
        })
    }

    pub fn active_drag_payload(&self) -> String {
        self.core
            .active_drag_ref()
            .map(|(_, payload, _, _, _)| payload.to_owned())
            .unwrap_or_default()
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
        check_payload_depth(resume_bytes)
            .map_err(|e| format!("resume token depth refused: {e}"))?;
        let mut cursor = Cursor::new(resume_bytes);
        let (surface_key, command, source, items): (String, String, String, Vec<String>) =
            rmp_serde::from_read(&mut cursor)
                .map_err(|e| format!("malformed resume token: {e}"))?;
        if cursor.position() as usize != resume_bytes.len() {
            return Err("trailing bytes in resume token".into());
        }
        let resume = Resume {
            surface_key,
            command,
            source,
            items,
        };
        self.core.resume(
            &resume,
            Timestamp(now_ms),
            Ports { state: &mut self.store, ids: &mut self.ids },
        );
        Ok(())
    }

    pub fn frame(
        &mut self,
        now_ms: i64,
        viewport_w: f32,
        viewport_h: f32,
        scale: f32,
    ) -> Result<WebFrame, String> {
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
        validate(&output.ir).map_err(|e| format!("invalid RenderIr: {e}"))?;

        let ir = &output.ir;
        let mut frame = WebFrame::default();

        // Populate flat RenderIr side tables preserving exact IrSpan/IrIndex offsets.
        frame.glyph_ids.reserve(ir.glyphs.len());
        frame.glyph_xy.reserve(ir.glyphs.len() * 2);
        for g in &ir.glyphs {
            frame.glyph_ids.push(g.id);
            frame.glyph_xy.extend_from_slice(&[g.x, g.y]);
        }

        frame.points_xy.reserve(ir.points.len() * 2);
        for &(px, py) in &ir.points {
            frame.points_xy.extend_from_slice(&[px, py]);
        }

        frame.path_kinds.reserve(ir.paths.len());
        frame.path_flags.reserve(ir.paths.len());
        frame.path_floats.reserve(ir.paths.len() * 9);
        for pop in &ir.paths {
            push_web_path_op(&mut frame, pop);
        }

        frame.stop_offsets.reserve(ir.stops.len());
        frame.stop_colors.reserve(ir.stops.len());
        for stop in &ir.stops {
            frame.stop_offsets.push(stop.offset);
            frame.stop_colors.push(pack_rgba(stop.color));
        }

        frame.gradient_kinds.reserve(ir.gradients.len());
        frame.gradient_floats.reserve(ir.gradients.len() * 4);
        frame.gradient_spans.reserve(ir.gradients.len() * 2);
        for grad in &ir.gradients {
            match grad.kind {
                GradientKind::Linear { start, end } => {
                    frame.gradient_kinds.push(GRADIENT_LINEAR);
                    frame.gradient_floats.extend_from_slice(&[start.0, start.1, end.0, end.1]);
                }
                GradientKind::Radial { center, radius } => {
                    frame.gradient_kinds.push(GRADIENT_RADIAL);
                    frame.gradient_floats.extend_from_slice(&[center.0, center.1, radius, 0.0]);
                }
            }
            frame.gradient_spans.extend_from_slice(&[grad.stops.off, grad.stops.len]);
        }

        frame.shadow_floats.reserve(ir.shadows.len() * 3);
        frame.shadow_colors.reserve(ir.shadows.len());
        for shadow in &ir.shadows {
            frame.shadow_floats.extend_from_slice(&[shadow.offset.0, shadow.offset.1, shadow.blur_px]);
            frame.shadow_colors.push(pack_rgba(shadow.color));
        }

        frame.axis_tags.reserve(ir.axes.len());
        frame.axis_values.reserve(ir.axes.len());
        for axis in &ir.axes {
            frame.axis_tags.push(axis.tag.to_be_u32());
            frame.axis_values.push(axis.value);
        }

        frame.op_kinds.reserve(ir.ops.len());
        frame.op_data.reserve(ir.ops.len() * 8);
        frame.op_floats.reserve(ir.ops.len() * 9);

        for &op in &ir.ops {
            match op {
                RenderOp::FillRect { rect, radii, fill, shadow } => {
                    let (pk, pd) = encode_fill(Some(fill));
                    let sh = shadow.map_or(NO_INDEX, |s| s.index);
                    frame.op_kinds.push(OP_FILL_RECT);
                    frame.op_data.extend_from_slice(&[pk, pd, sh, 0, 0, 0, 0, 0]);
                    frame.op_floats.extend_from_slice(&[
                        rect.x, rect.y, rect.w, rect.h, radii.tl, radii.tr, radii.br, radii.bl, 0.0,
                    ]);
                }
                RenderOp::StrokeRect { rect, radii, width, fill, shadow } => {
                    let (pk, pd) = encode_fill(Some(fill));
                    let sh = shadow.map_or(NO_INDEX, |s| s.index);
                    frame.op_kinds.push(OP_STROKE_RECT);
                    frame.op_data.extend_from_slice(&[pk, pd, sh, 0, 0, 0, 0, 0]);
                    frame.op_floats.extend_from_slice(&[
                        rect.x, rect.y, rect.w, rect.h, radii.tl, radii.tr, radii.br, radii.bl, width,
                    ]);
                }
                RenderOp::Polyline { points, width, cap, join, color } => {
                    frame.op_kinds.push(OP_POLYLINE);
                    frame.op_data.extend_from_slice(&[
                        PAINT_SOLID,
                        pack_rgba(color),
                        NO_INDEX,
                        points.off,
                        points.len,
                        encode_cap(cap),
                        encode_join(join),
                        0,
                    ]);
                    frame.op_floats.extend_from_slice(&[width, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
                }
                RenderOp::Polygon { points, fill } => {
                    let (pk, pd) = encode_fill(Some(fill));
                    frame.op_kinds.push(OP_POLYGON);
                    frame.op_data.extend_from_slice(&[
                        pk, pd, NO_INDEX, points.off, points.len, 0, 0, 0,
                    ]);
                    frame.op_floats.extend_from_slice(&[0.0; 9]);
                }
                RenderOp::Path { origin, ops, cache_key: _, fill, stroke, stroke_paint, shadow } => {
                    let sh = shadow.map_or(NO_INDEX, |s| s.index);
                    if let Some(fill_paint) = fill {
                        let (pk, pd) = encode_fill(Some(fill_paint));
                        frame.op_kinds.push(OP_PATH);
                        frame.op_data.extend_from_slice(&[
                            pk, pd, sh, ops.off, ops.len, 0, CAP_BUTT, JOIN_MITER,
                        ]);
                        frame.op_floats.extend_from_slice(&[
                            origin.0, origin.1, 0.0, 4.0, 0.0, 0.0, 0.0, 0.0, 0.0,
                        ]);
                    }
                    if let (Some(s), Some(s_paint)) = (stroke, stroke_paint) {
                        let path_ops = ir.path_ops(ops).ok_or("invalid Path ops span")?;
                        let expanded = self.stroke_cache.get_or_expand(path_ops, s);
                        if !expanded.is_empty() {
                            let off = u32::try_from(frame.path_kinds.len())
                                .map_err(|_| "path_kinds overflow")?;
                            let len = u32::try_from(expanded.len())
                                .map_err(|_| "expanded path len overflow")?;
                            for pop in expanded {
                                push_web_path_op(&mut frame, pop);
                            }
                            let (spk, spd) = encode_fill(Some(s_paint));
                            let s_sh = if fill.is_none() { sh } else { NO_INDEX };
                            frame.op_kinds.push(OP_PATH);
                            frame.op_data.extend_from_slice(&[
                                spk, spd, s_sh, off, len, 0, CAP_BUTT, JOIN_MITER,
                            ]);
                            frame.op_floats.extend_from_slice(&[
                                origin.0, origin.1, 0.0, 4.0, 0.0, 0.0, 0.0, 0.0, 0.0,
                            ]);
                        }
                    }
                }
                RenderOp::Text { origin, run, color, shadow } => match run {
                    TextRunRef::Glyphs { font, size, glyphs, axes, palette, synth } => {
                        let sh = shadow.map_or(NO_INDEX, |s| s.index);
                        frame.op_kinds.push(OP_TEXT);
                        frame.op_data.extend_from_slice(&[
                            PAINT_SOLID,
                            pack_rgba(color),
                            sh,
                            glyphs.off,
                            glyphs.len,
                            font.0,
                            axes.off,
                            axes.len,
                        ]);
                        frame.op_floats.extend_from_slice(&[
                            origin.0, origin.1, size, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
                        ]);
                        frame.text_meta.extend_from_slice(&[
                            palette.unwrap_or(NO_INDEX),
                            u32::from(synth),
                        ]);
                    }
                },
                RenderOp::Image { rect, uri, alt } => {
                    let uri_str = ir.str(uri).ok_or("invalid Image uri span")?;
                    let alt_str = ir.str(alt).ok_or("invalid Image alt span")?;
                    let (off1, len1) = push_str(&mut frame.bytes, uri_str)?;
                    let (off2, len2) = push_str(&mut frame.bytes, alt_str)?;
                    frame.op_kinds.push(OP_IMAGE);
                    frame.op_data.extend_from_slice(&[
                        PAINT_NONE, 0, NO_INDEX, off1, len1, off2, len2, 0,
                    ]);
                    frame.op_floats.extend_from_slice(&[
                        rect.x, rect.y, rect.w, rect.h, 0.0, 0.0, 0.0, 0.0, 0.0,
                    ]);
                }
                RenderOp::Embed { rect, slot_kind, slot_id } => {
                    let kind_str = ir.str(slot_kind).ok_or("invalid Embed slot_kind span")?;
                    let id_str = ir.str(slot_id).ok_or("invalid Embed slot_id span")?;
                    let (off1, len1) = push_str(&mut frame.bytes, kind_str)?;
                    let (off2, len2) = push_str(&mut frame.bytes, id_str)?;
                    frame.op_kinds.push(OP_EMBED);
                    frame.op_data.extend_from_slice(&[
                        PAINT_NONE, 0, NO_INDEX, off1, len1, off2, len2, 0,
                    ]);
                    frame.op_floats.extend_from_slice(&[
                        rect.x, rect.y, rect.w, rect.h, 0.0, 0.0, 0.0, 0.0, 0.0,
                    ]);
                }
                RenderOp::ClipPush { rect, radii } => {
                    frame.op_kinds.push(OP_CLIP_PUSH);
                    frame.op_data.extend_from_slice(&[PAINT_NONE, 0, NO_INDEX, 0, 0, 0, 0, 0]);
                    frame.op_floats.extend_from_slice(&[
                        rect.x, rect.y, rect.w, rect.h, radii.tl, radii.tr, radii.br, radii.bl, 0.0,
                    ]);
                }
                RenderOp::ClipPop => {
                    frame.op_kinds.push(OP_CLIP_POP);
                    frame.op_data.extend_from_slice(&[PAINT_NONE, 0, NO_INDEX, 0, 0, 0, 0, 0]);
                    frame.op_floats.extend_from_slice(&[0.0; 9]);
                }
                RenderOp::TransformPush { matrix } => {
                    frame.op_kinds.push(OP_TRANSFORM_PUSH);
                    frame.op_data.extend_from_slice(&[PAINT_NONE, 0, NO_INDEX, 0, 0, 0, 0, 0]);
                    frame.op_floats.extend_from_slice(&[
                        matrix.a, matrix.b, matrix.c, matrix.d, matrix.tx, matrix.ty, 0.0, 0.0, 0.0,
                    ]);
                }
                RenderOp::TransformPop => {
                    frame.op_kinds.push(OP_TRANSFORM_POP);
                    frame.op_data.extend_from_slice(&[PAINT_NONE, 0, NO_INDEX, 0, 0, 0, 0, 0]);
                    frame.op_floats.extend_from_slice(&[0.0; 9]);
                }
                RenderOp::OpacityPush { alpha } => {
                    frame.op_kinds.push(OP_OPACITY_PUSH);
                    frame.op_data.extend_from_slice(&[PAINT_NONE, 0, NO_INDEX, 0, 0, 0, 0, 0]);
                    frame.op_floats.extend_from_slice(&[alpha, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
                }
                RenderOp::OpacityPop => {
                    frame.op_kinds.push(OP_OPACITY_POP);
                    frame.op_data.extend_from_slice(&[PAINT_NONE, 0, NO_INDEX, 0, 0, 0, 0, 0]);
                    frame.op_floats.extend_from_slice(&[0.0; 9]);
                }
            }
        }

        for inv in &output.outbound {
            let provider = provider_of_surface_key(&inv.surface_key).ok_or_else(|| {
                format!("outbound invocation surface key {:?} has no provider", inv.surface_key)
            })?;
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
        frame.wants_wheel = hints.wants_wheel;
        frame.wants_pointer_handler = hints.wants_pointer_handler;
        frame.over_surface = hints.over_surface;
        frame.wants_keyboard = hints.wants_keyboard;
        frame.cursor_shape = encode_cursor(hints.cursor_shape);
        frame.dragging = hints.dragging;
        frame.drag_over_surface = hints.drag_over_surface;
        frame.active_drag_payload = self
            .core
            .active_drag_ref()
            .map(|(_, payload, _, _, _)| payload.to_owned())
            .unwrap_or_default();
        frame.is_confirming = self.core.confirming().is_some();

        Ok(frame)
    }

    pub fn font_upem(&mut self, font_id: u32) -> u16 {
        let guard = self.measure.0.lock().unwrap_or_else(|e| e.into_inner());
        self.glyphs.font_upem(font_id, |id| guard.font_data(FontId(id)))
    }

    pub fn glyph_outline(&mut self, font_id: u32, glyph_id: u32) -> Option<String> {
        self.glyph_outline_with_axes(font_id, glyph_id, &[])
    }

    pub fn glyph_outline_with_axes(
        &mut self,
        font_id: u32,
        glyph_id: u32,
        axes: &[FontAxis],
    ) -> Option<String> {
        let guard = self.measure.0.lock().unwrap_or_else(|e| e.into_inner());
        self.glyphs
            .outline(font_id, glyph_id, axes, |id| guard.font_data(FontId(id)))
    }

    pub fn bitmap_glyph(
        &self,
        font_id: u32,
        glyph_id: u32,
        ppem: f32,
    ) -> Option<WebBitmapGlyph> {
        let guard = self.measure.0.lock().unwrap_or_else(|e| e.into_inner());
        let (bytes, face_index, _) = guard.font_data(FontId(font_id))?;
        let bmp = thing_text::emoji::extract_bitmap_glyph(bytes, face_index, glyph_id, ppem)?;
        Some(WebBitmapGlyph {
            width: bmp.width,
            height: bmp.height,
            rgba: bmp.rgba,
            bearing_x: bmp.bearing_x,
            bearing_y: bmp.bearing_y,
            inner_bearing_x: bmp.inner_bearing_x,
            inner_bearing_y: bmp.inner_bearing_y,
            ppem_x: bmp.ppem_x,
            ppem_y: bmp.ppem_y,
            upem: bmp.upem,
            origin_bottom_left: bmp.origin_bottom_left,
        })
    }

    pub fn color_glyph(
        &self,
        font_id: u32,
        glyph_id: u32,
        palette: u32,
        fg_rgba: u32,
        axis_tags: &[u32],
        axis_values: &[f32],
    ) -> Result<Option<WebColorGlyph>, String> {
        if axis_tags.len() != axis_values.len() {
            return Err("axis_tags and axis_values lengths differ".into());
        }
        let mut run_axes = Vec::with_capacity(axis_tags.len());
        for (&tag, &val) in axis_tags.iter().zip(axis_values.iter()) {
            if !val.is_finite() {
                return Err("axis value must be finite".into());
            }
            run_axes.push(FontAxis {
                tag: FontTag(tag.to_be_bytes()),
                value: val,
            });
        }
        let guard = self.measure.0.lock().unwrap_or_else(|e| e.into_inner());
        let Some((bytes, face_index, base_axes)) = guard.font_data(FontId(font_id)) else {
            return Ok(None);
        };
        let merged = thing_text::merge_axes(base_axes, &run_axes).map_err(|e| e.to_string())?;
        let fg = [
            (fg_rgba >> 24) as u8,
            (fg_rgba >> 16) as u8,
            (fg_rgba >> 8) as u8,
            fg_rgba as u8,
        ];
        let Some(layers) = thing_text::emoji::extract_colr_glyph(
            bytes,
            face_index,
            glyph_id,
            &merged,
            palette,
            fg,
        ) else {
            return Ok(None);
        };
        if layers.commands.is_empty() {
            return Ok(None);
        }
        Ok(Some(pack_web_color_glyph(layers)))
    }
}

#[wasm_bindgen]
#[derive(Clone, Debug, PartialEq)]
pub struct WebBitmapGlyph {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    bearing_x: f32,
    bearing_y: f32,
    inner_bearing_x: f32,
    inner_bearing_y: f32,
    ppem_x: f32,
    ppem_y: f32,
    upem: u16,
    origin_bottom_left: bool,
}

#[wasm_bindgen]
impl WebBitmapGlyph {
    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    pub fn rgba(&self) -> Vec<u8> {
        self.rgba.clone()
    }
    pub fn bearing_x(&self) -> f32 {
        self.bearing_x
    }
    pub fn bearing_y(&self) -> f32 {
        self.bearing_y
    }
    pub fn inner_bearing_x(&self) -> f32 {
        self.inner_bearing_x
    }
    pub fn inner_bearing_y(&self) -> f32 {
        self.inner_bearing_y
    }
    pub fn ppem_x(&self) -> f32 {
        self.ppem_x
    }
    pub fn ppem_y(&self) -> f32 {
        self.ppem_y
    }
    pub fn upem(&self) -> u16 {
        self.upem
    }
    pub fn origin_bottom_left(&self) -> bool {
        self.origin_bottom_left
    }
}

#[wasm_bindgen]
#[derive(Clone, Debug, PartialEq)]
pub struct WebColorGlyph {
    upem: u16,
    cmd_kinds: Vec<u32>,
    cmd_u32: Vec<u32>,
    cmd_floats: Vec<f32>,
    brush_kinds: Vec<u32>,
    brush_data: Vec<u32>,
    brush_floats: Vec<f32>,
    stop_offsets: Vec<f32>,
    stop_colors: Vec<u32>,
    strings: Vec<u8>,
}

#[wasm_bindgen]
impl WebColorGlyph {
    pub fn upem(&self) -> u16 {
        self.upem
    }
    pub fn cmd_kinds(&self) -> Vec<u32> {
        self.cmd_kinds.clone()
    }
    pub fn cmd_u32(&self) -> Vec<u32> {
        self.cmd_u32.clone()
    }
    pub fn cmd_floats(&self) -> Vec<f32> {
        self.cmd_floats.clone()
    }
    pub fn brush_kinds(&self) -> Vec<u32> {
        self.brush_kinds.clone()
    }
    pub fn brush_data(&self) -> Vec<u32> {
        self.brush_data.clone()
    }
    pub fn brush_floats(&self) -> Vec<f32> {
        self.brush_floats.clone()
    }
    pub fn stop_offsets(&self) -> Vec<f32> {
        self.stop_offsets.clone()
    }
    pub fn stop_colors(&self) -> Vec<u32> {
        self.stop_colors.clone()
    }
    pub fn strings(&self) -> Vec<u8> {
        self.strings.clone()
    }
}

fn encode_colr_extend(ext: thing_text::emoji::ColrExtend) -> u32 {
    match ext {
        thing_text::emoji::ColrExtend::Pad => COLR_EXTEND_PAD,
        thing_text::emoji::ColrExtend::Repeat => COLR_EXTEND_REPEAT,
        thing_text::emoji::ColrExtend::Reflect => COLR_EXTEND_REFLECT,
    }
}

fn encode_composite_mode(mode: skrifa::color::CompositeMode) -> u32 {
    use skrifa::color::CompositeMode as M;
    match mode {
        M::Clear => 0,
        M::Src => 1,
        M::Dest => 2,
        M::SrcOver => 3,
        M::DestOver => 4,
        M::SrcIn => 5,
        M::DestIn => 6,
        M::SrcOut => 7,
        M::DestOut => 8,
        M::SrcAtop => 9,
        M::DestAtop => 10,
        M::Xor => 11,
        M::Plus => 12,
        M::Screen => 13,
        M::Overlay => 14,
        M::Darken => 15,
        M::Lighten => 16,
        M::ColorDodge => 17,
        M::ColorBurn => 18,
        M::HardLight => 19,
        M::SoftLight => 20,
        M::Difference => 21,
        M::Exclusion => 22,
        M::Multiply => 23,
        M::HslHue => 24,
        M::HslSaturation => 25,
        M::HslColor => 26,
        M::HslLuminosity => 27,
        _ => 3,
    }
}

fn pack_rgba_bytes(c: [u8; 4]) -> u32 {
    (u32::from(c[0]) << 24) | (u32::from(c[1]) << 16) | (u32::from(c[2]) << 8) | u32::from(c[3])
}

fn pack_web_color_glyph(layers: thing_text::emoji::ColorGlyphLayers) -> WebColorGlyph {
    use thing_text::emoji::{ColrBrush, ColrCommand};
    let mut out = WebColorGlyph {
        upem: layers.upem,
        cmd_kinds: Vec::with_capacity(layers.commands.len()),
        cmd_u32: Vec::new(),
        cmd_floats: Vec::new(),
        brush_kinds: Vec::new(),
        brush_data: Vec::new(),
        brush_floats: Vec::new(),
        stop_offsets: Vec::new(),
        stop_colors: Vec::new(),
        strings: Vec::new(),
    };

    let push_brush = |out: &mut WebColorGlyph, brush: ColrBrush| -> u32 {
        let idx = out.brush_kinds.len() as u32;
        match brush {
            ColrBrush::Solid { rgba } => {
                out.brush_kinds.push(COLR_BRUSH_SOLID);
                out.brush_data.extend_from_slice(&[pack_rgba_bytes(rgba), 0, 0, 0]);
                out.brush_floats.extend_from_slice(&[0.0; 6]);
            }
            ColrBrush::Linear {
                x0,
                y0,
                x1,
                y1,
                extend,
                stops,
            } => {
                let off = out.stop_offsets.len() as u32;
                let len = stops.len() as u32;
                for s in stops {
                    out.stop_offsets.push(s.offset);
                    out.stop_colors.push(pack_rgba_bytes(s.rgba));
                }
                out.brush_kinds.push(COLR_BRUSH_LINEAR);
                out.brush_data
                    .extend_from_slice(&[encode_colr_extend(extend), off, len, 0]);
                out.brush_floats.extend_from_slice(&[x0, y0, x1, y1, 0.0, 0.0]);
            }
            ColrBrush::Radial {
                x0,
                y0,
                r0,
                x1,
                y1,
                r1,
                extend,
                stops,
            } => {
                let off = out.stop_offsets.len() as u32;
                let len = stops.len() as u32;
                for s in stops {
                    out.stop_offsets.push(s.offset);
                    out.stop_colors.push(pack_rgba_bytes(s.rgba));
                }
                out.brush_kinds.push(COLR_BRUSH_RADIAL);
                out.brush_data
                    .extend_from_slice(&[encode_colr_extend(extend), off, len, 0]);
                out.brush_floats.extend_from_slice(&[x0, y0, r0, x1, y1, r1]);
            }
            ColrBrush::Sweep {
                cx,
                cy,
                start_angle_deg,
                end_angle_deg,
                extend,
                stops,
            } => {
                let off = out.stop_offsets.len() as u32;
                let len = stops.len() as u32;
                for s in stops {
                    out.stop_offsets.push(s.offset);
                    out.stop_colors.push(pack_rgba_bytes(s.rgba));
                }
                out.brush_kinds.push(COLR_BRUSH_SWEEP);
                out.brush_data
                    .extend_from_slice(&[encode_colr_extend(extend), off, len, 0]);
                out.brush_floats
                    .extend_from_slice(&[cx, cy, start_angle_deg, end_angle_deg, 0.0, 0.0]);
            }
        }
        idx
    };

    for cmd in layers.commands {
        match cmd {
            ColrCommand::PushTransform(m) => {
                out.cmd_kinds.push(COLR_CMD_PUSH_TRANSFORM);
                out.cmd_floats.extend_from_slice(&m);
            }
            ColrCommand::PopTransform => {
                out.cmd_kinds.push(COLR_CMD_POP_TRANSFORM);
            }
            ColrCommand::PushClipGlyph(svg) => {
                let off = out.strings.len() as u32;
                let len = svg.len() as u32;
                out.strings.extend_from_slice(svg.as_bytes());
                out.cmd_kinds.push(COLR_CMD_PUSH_CLIP_GLYPH);
                out.cmd_u32.extend_from_slice(&[off, len]);
            }
            ColrCommand::PushClipBox {
                x_min,
                y_min,
                x_max,
                y_max,
            } => {
                out.cmd_kinds.push(COLR_CMD_PUSH_CLIP_BOX);
                out.cmd_floats.extend_from_slice(&[x_min, y_min, x_max, y_max]);
            }
            ColrCommand::PopClip => {
                out.cmd_kinds.push(COLR_CMD_POP_CLIP);
            }
            ColrCommand::Fill(brush) => {
                let b_idx = push_brush(&mut out, brush);
                out.cmd_kinds.push(COLR_CMD_FILL);
                out.cmd_u32.push(b_idx);
            }
            ColrCommand::FillGlyph {
                svg_path,
                brush_transform,
                brush,
            } => {
                let off = out.strings.len() as u32;
                let len = svg_path.len() as u32;
                out.strings.extend_from_slice(svg_path.as_bytes());
                let b_idx = push_brush(&mut out, brush);
                let has_xform = u32::from(brush_transform.is_some());
                if let Some(m) = brush_transform {
                    out.cmd_floats.extend_from_slice(&m);
                }
                out.cmd_kinds.push(COLR_CMD_FILL_GLYPH);
                out.cmd_u32.extend_from_slice(&[off, len, has_xform, b_idx]);
            }
            ColrCommand::PushLayer(mode) => {
                out.cmd_kinds.push(COLR_CMD_PUSH_LAYER);
                out.cmd_u32.push(encode_composite_mode(mode));
            }
            ColrCommand::PopLayer(mode) => {
                out.cmd_kinds.push(COLR_CMD_POP_LAYER);
                out.cmd_u32.push(encode_composite_mode(mode));
            }
        }
    }
    out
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

    pub fn register_font(
        &mut self,
        bytes: &[u8],
        wght: f32,
        wdth: f32,
        slnt: f32,
    ) -> Result<u32, JsError> {
        self.0
            .register_font(bytes.to_vec(), wght, wdth, slnt)
            .map_err(|e| JsError::new(&e))
    }

    pub fn register_face(&mut self, bytes: &[u8], face_index: u32) -> Result<u32, JsError> {
        self.0
            .register_face(bytes.to_vec(), face_index)
            .map_err(|e| JsError::new(&e))
    }

    pub fn register_font_variant(
        &mut self,
        base_font_id: u32,
        bold: bool,
        italic: bool,
        bytes: &[u8],
        face_index: u32,
    ) -> Result<u32, JsError> {
        self.0
            .register_font_variant(base_font_id, bold, italic, bytes.to_vec(), face_index)
            .map_err(|e| JsError::new(&e))
    }

    pub fn set_font_fallback(
        &mut self,
        font_ids: &[u32],
        inherit_axes: bool,
    ) -> Result<(), JsError> {
        self.0
            .set_font_fallback(font_ids, inherit_axes)
            .map_err(|e| JsError::new(&e))
    }

    pub fn set_text_change_debounce_ms(&mut self, ms: u32) {
        self.0.set_text_change_debounce_ms(ms);
    }

    pub fn set_stream_timeout_ms(&mut self, ms: u32) {
        self.0.set_stream_timeout_ms(ms);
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
            &ThemeStyleExtras::default(),
        )
        .map_err(|e| JsError::new(&e))?;
        self.0.set_theme(theme);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_theme_ex(
        &mut self,
        scrollbar: f32,
        color_names: &str,
        color_rgba: &[u32],
        style_names: &str,
        style_rgba: &[u32],
        style_fonts: &[i32],
        style_sizes: &[f32],
        style_flags: &[u8],
        style_axis_counts: &[u32],
        style_axis_tags: &[u32],
        style_axis_values: &[f32],
        style_feature_counts: &[u32],
        style_feature_tags: &[u32],
        style_feature_values: &[u32],
        style_feature_starts: &[u32],
        style_feature_ends: &[u32],
        style_palettes: &[i32],
        style_shadow_offsets_blur: &[f32],
        style_shadow_rgba: &[u32],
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
            &ThemeStyleExtras {
                axis_counts: style_axis_counts,
                axis_tags: style_axis_tags,
                axis_values: style_axis_values,
                feature_counts: style_feature_counts,
                feature_tags: style_feature_tags,
                feature_values: style_feature_values,
                feature_starts: style_feature_starts,
                feature_ends: style_feature_ends,
                palettes: style_palettes,
                shadow_offsets_blur: style_shadow_offsets_blur,
                shadow_rgba: style_shadow_rgba,
            },
        )
        .map_err(|e| JsError::new(&e))?;
        self.0.set_theme(theme);
        Ok(())
    }

    pub fn apply_ws_frame(&mut self, bytes: &[u8]) -> Result<bool, JsError> {
        self.0.apply_ws_frame(bytes).map_err(|e| JsError::new(&e))
    }

    pub fn fail_disconnected_invocation(
        &mut self,
        invocation_bytes: &[u8],
        reason: &str,
    ) -> Result<bool, JsError> {
        self.0
            .fail_disconnected_invocation(invocation_bytes, reason)
            .map_err(|e| JsError::new(&e))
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

    pub fn clear_focus(&mut self) {
        self.0.clear_focus();
    }

    pub fn reset_drafts(&mut self) {
        self.0.reset_drafts();
    }

    pub fn would_start_pointer_press(&self, x: f32, y: f32, button: u8, fresh: bool) -> bool {
        self.0.would_start_pointer_press(x, y, button, fresh)
    }

    pub fn wants_wheel_delta(&self, x: f32, y: f32, dx: f32, dy: f32) -> bool {
        self.0.wants_wheel_delta(x, y, dx, dy)
    }

    pub fn scroll_to(
        &mut self,
        surface_key: &str,
        node_id: &str,
        x: f32,
        y: f32,
    ) -> Result<bool, JsError> {
        self.0
            .scroll_to(surface_key, node_id, x, y)
            .map_err(|e| JsError::new(&e))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_node_transforms(
        &mut self,
        surface_key: &str,
        ids_nul: &str,
        flags: &[u32],
        tx_ty: &[f32],
        rotation_rad: &[f32],
        scale_x_y: &[f32],
        z_order: &[f64],
        visible: &[u8],
    ) -> Result<(), JsError> {
        self.0
            .set_node_transforms(surface_key, ids_nul, flags, tx_ty, rotation_rad, scale_x_y, z_order, visible)
            .map_err(|e| JsError::new(&e))
    }

    pub fn clear_node_transforms(
        &mut self,
        surface_key: Option<String>,
        ids_nul: Option<String>,
    ) -> Result<(), JsError> {
        self.0
            .clear_node_transforms(surface_key.as_deref(), ids_nul.as_deref())
            .map_err(|e| JsError::new(&e))
    }

    pub fn push_key(
        &mut self,
        key_kind: u32,
        key_code: u32,
        modifiers: u32,
        repeat: bool,
    ) -> Result<(), JsError> {
        self.0
            .push_key(key_kind, key_code, modifiers, repeat)
            .map_err(|e| JsError::new(&e))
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

    pub fn push_pointer_down(
        &mut self,
        x: f32,
        y: f32,
        button: u32,
        modifiers: u32,
    ) -> Result<(), JsError> {
        self.0
            .push_pointer_down(x, y, button, modifiers)
            .map_err(|e| JsError::new(&e))
    }

    pub fn push_pointer_move(
        &mut self,
        x: f32,
        y: f32,
        buttons: u32,
        modifiers: u32,
    ) -> Result<(), JsError> {
        self.0
            .push_pointer_move(x, y, buttons, modifiers)
            .map_err(|e| JsError::new(&e))
    }

    pub fn push_pointer_up(
        &mut self,
        x: f32,
        y: f32,
        button: u32,
        modifiers: u32,
    ) -> Result<(), JsError> {
        self.0
            .push_pointer_up(x, y, button, modifiers)
            .map_err(|e| JsError::new(&e))
    }

    pub fn push_pointer_cancel(&mut self) {
        self.0.push_pointer_cancel();
    }

    pub fn push_cursor_left(&mut self) {
        self.0.push_cursor_left();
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

    pub fn host_hints_at(&self, x: f32, y: f32) -> Result<WebHostHints, JsError> {
        self.0.host_hints_at(x, y).map_err(|e| JsError::new(&e))
    }

    pub fn active_drag_payload(&self) -> String {
        self.0.active_drag_payload()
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

    pub fn frame(
        &mut self,
        now_ms: f64,
        viewport_w: f32,
        viewport_h: f32,
        scale: f32,
    ) -> Result<WebFrame, JsError> {
        let now = check_now_ms(now_ms).map_err(|e| JsError::new(&e))?;
        self.0
            .frame(now, viewport_w, viewport_h, scale)
            .map_err(|e| JsError::new(&e))
    }

    pub fn font_upem(&mut self, font_id: u32) -> u16 {
        self.0.font_upem(font_id)
    }

    pub fn glyph_outline(&mut self, font_id: u32, glyph_id: u32) -> Option<String> {
        self.0.glyph_outline(font_id, glyph_id)
    }

    pub fn glyph_outline_varied(
        &mut self,
        font_id: u32,
        glyph_id: u32,
        axis_tags: &[u32],
        axis_values: &[f32],
    ) -> Result<Option<String>, JsError> {
        if axis_tags.len() != axis_values.len() {
            return Err(JsError::new("axis_tags and axis_values lengths differ"));
        }
        let mut axes = Vec::with_capacity(axis_tags.len());
        for (&tag, &val) in axis_tags.iter().zip(axis_values.iter()) {
            if !val.is_finite() {
                return Err(JsError::new("axis value must be finite"));
            }
            axes.push(FontAxis {
                tag: FontTag(tag.to_be_bytes()),
                value: val,
            });
        }
        Ok(self.0.glyph_outline_with_axes(font_id, glyph_id, &axes))
    }

    pub fn bitmap_glyph(
        &self,
        font_id: u32,
        glyph_id: u32,
        ppem: f32,
    ) -> Option<WebBitmapGlyph> {
        self.0.bitmap_glyph(font_id, glyph_id, ppem)
    }

    pub fn color_glyph(
        &self,
        font_id: u32,
        glyph_id: u32,
        palette: u32,
        fg_rgba: u32,
        axis_tags: &[u32],
        axis_values: &[f32],
    ) -> Result<Option<WebColorGlyph>, JsError> {
        self.0
            .color_glyph(font_id, glyph_id, palette, fg_rgba, axis_tags, axis_values)
            .map_err(|e| JsError::new(&e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cultcache_rs::{DatabaseEntry, SchemaCatalogMember};
    use skrifa::MetadataProvider;
    use thing_contract::{
        BoxNode, ButtonNode, ColorVal, CommandDecl, CommandInvocation, Count, DropShadow,
        EMPTY_PAYLOAD_SCHEMA, Gradient, GradientKind, GradientStop, LinearGradient, Node, Paint,
        PathArc, PathCircle, PathCubicTo, PathLine, PathLineTo, PathMoveTo,
        PathOp as ContractPathOp, PathQuadTo, PathRect, PathRoundedRect, Role, Segment,
        StrokeCap as ContractCap, StrokeJoin as ContractJoin, StrokeStyle, SurfaceDocument,
        Version, wire,
    };
    use thing_testkit::{build, store};

    fn ubuntu_sans() -> Vec<u8> {
        include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf").to_vec()
    }

    fn simple_surface(provider: &str, label: &str) -> SurfaceDocument {
        let style = build::style();
        let btn = Node::Button(ButtonNode {
            common: build::common("go"),
            content: vec![build::text("go-label", "Go")],
            on_activate: build::command("run"),
            enabled: build::lit_bool(true),
            active: None,
            tooltip_node: None,
            arg: None,
        });
        SurfaceDocument {
            provider_id: String::from(provider),
            label: Segment::try_new(label).unwrap(),
            version: Version::try_new(1).unwrap(),
            title: "Home".into(),
            commands: vec![CommandDecl {
                id: String::from("run"),
                payload_schema: String::from(EMPTY_PAYLOAD_SCHEMA),
                captures: vec![],
                confirm: None,
            }],
            root: Node::Box(BoxNode {
                common: build::common("root"),
                style,
                paint: build::plain_paint(),
                role: Role::Region,
                children: vec![btn],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            shortcuts: vec![],
            styles: None,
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
        let outline_varied = host
            .glyph_outline_with_axes(
                regular,
                gid_a,
                &[FontAxis { tag: FontTag::WGHT, value: 700.0 }],
            )
            .expect("varied A has outline");
        assert!(outline_reg.starts_with('M'));
        assert_ne!(outline_reg, outline_bold, "variable wght must alter outline coordinates");
        assert_eq!(outline_varied, outline_bold, "per-run axis override matches bold font");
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
            schema_name: SurfaceDocument::SCHEMA_NAME.into(),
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
        assert_eq!(frame1.version(), RENDER_IR_VERSION);
        assert!(frame1.ops_len() > 0);
        assert!(frame1.op_kinds().contains(&OP_TEXT));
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
                assert_eq!(inv.command, "run");
            }
            other => panic!("unexpected frame {other:?}"),
        }
    }

    #[test]
    fn spoofed_admit_contract_provider_or_key_is_refused() {
        let mut host = WebHost::new("renderer.web", 15_000);
        let doc = simple_surface("real.provider", "home");
        let (real_key, payload) = wire::encode_surface(&doc).unwrap();

        let spoofed = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "evil.provider".into(),
            schema_name: SurfaceDocument::SCHEMA_NAME.into(),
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
        assert_eq!(frame.ops_len(), 0, "spoofed surface must not render");

        let wrong_key = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "real.provider".into(),
            schema_name: SurfaceDocument::SCHEMA_NAME.into(),
            record_key: "thing:surface:real.provider.other".into(),
            stored_at: store::PINNED_CLOCK.into(),
            payload,
        })
        .unwrap();
        assert!(host.apply_ws_frame(&wrong_key).unwrap());
        host.show_surface_key("thing:surface:real.provider.other").unwrap();
        let frame2 = host.frame(1_767_225_600_010, 320.0, 200.0, 1.0).unwrap();
        assert_eq!(frame2.ops_len(), 0, "mismatched record_key must be refused");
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
                schema_name: SurfaceDocument::SCHEMA_NAME.into(),
                record_key: key.clone(),
                stored_at: store::PINNED_CLOCK.into(),
                payload,
            })
            .unwrap(),
        )
        .unwrap();
        host.show_surface_key(&key).unwrap();
        let before = host.frame(1_767_225_600_000, 320.0, 200.0, 1.0).unwrap();
        assert!(before.ops_len() > 0);

        host.reset_store();
        assert!(host.font_upem(fid) > 0, "fonts survive reset_store");
        assert_eq!(host.core.theme().scrollbar, 12.0, "theme survives reset_store");
        let after = host.frame(1_767_225_600_010, 320.0, 200.0, 1.0).unwrap();
        assert_eq!(after.ops_len(), 0, "old surface cleared on reset_store");
    }

    #[test]
    fn utf16_utf8_offset_conversions_handle_surrogate_pairs_and_multibyte() {
        let s = "a😀bか";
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
            common: build::common("go"),
            content: vec![build::text("go-label", "Go")],
            on_activate: build::command("ask"),
            enabled: build::lit_bool(true),
            active: None,
            tooltip_node: None,
            arg: None,
        });
        let input = Node::TextInput(thing_contract::TextInputNode {
            common: build::common("box-in"),
            multiline: false,
            input_kind: thing_contract::InputKind::Text,
            placeholder: build::lit_text(""),
            initial: build::lit_text("a😀"),
            submit: build::command("ask"),
            on_change: None,
            enabled: None,
            read_only: None,
            max_length: None,
        });
        let doc = SurfaceDocument {
            provider_id: String::from("ygg.dash"),
            label: Segment::try_new("ime").unwrap(),
            version: Version::try_new(1).unwrap(),
            title: "IME".into(),
            commands: vec![CommandDecl {
                id: String::from("ask"),
                payload_schema: String::from(EMPTY_PAYLOAD_SCHEMA),
                captures: vec![],
                confirm: Some("Proceed?".into()),
            }],
            root: Node::Box(BoxNode {
                common: build::common("root"),
                style,
                paint: build::plain_paint(),
                role: Role::Region,
                children: vec![btn, input],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            shortcuts: vec![],
            styles: None,
        };
        let (key, payload) = wire::encode_surface(&doc).unwrap();
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::AdmitContract {
                provider_id: "ygg.dash".into(),
                schema_name: SurfaceDocument::SCHEMA_NAME.into(),
                record_key: key.clone(),
                stored_at: store::PINNED_CLOCK.into(),
                payload,
            })
            .unwrap(),
        )
        .unwrap();
        host.show_surface_key(&key).unwrap();
        let _ = host.frame(1_767_225_600_000, 400.0, 200.0, 1.0).unwrap();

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

        host.push_focus(true);
        host.push_key(KEY_TAB, 0, 0, false).unwrap();
        host.push_compose("😀x".into(), true, 0, 2);
        let f_ime = host.frame(1_767_225_600_040, 400.0, 200.0, 1.0).unwrap();
        assert!(f_ime.ime_active());
        assert_eq!(f_ime.ime_node(), "box-in");
        assert!(f_ime.ime_has_composition());
        assert_eq!(f_ime.ime_text(), "a😀😀x");
        assert_eq!(f_ime.ime_composition_start(), 3);
        assert_eq!(f_ime.ime_composition_end(), 6);
        assert_eq!(f_ime.ime_selection_start(), 5);
        assert_eq!(f_ime.ime_selection_end(), 5);

        assert!(host.resume(&[], 1_767_225_600_050).is_err());
        let mut valid_resume = rmp_serde::to_vec(&(&key, "ask", "go", Vec::<String>::new())).unwrap();
        host.resume(&valid_resume, 1_767_225_600_055).unwrap();
        valid_resume.push(0x00);
        assert!(host.resume(&valid_resume, 1_767_225_600_060).is_err());
        host.push_wheel(10.0, 10.0, 0.0, 12.0, WHEEL_UNITS, 0).unwrap();
        host.push_pointer_move(12.0, 12.0, 0, 0).unwrap();
        host.push_pointer_cancel();
        host.clear_surface();
        let f_cleared = host.frame(1_767_225_600_070, 400.0, 200.0, 1.0).unwrap();
        assert_eq!(f_cleared.ops_len(), 0);
    }

    #[test]
    fn color_key_modifier_and_button_decoders_round_trip() {
        let font_bytes = ubuntu_sans();
        assert_eq!(glyphs::parse_upem(&font_bytes, 0), Some(1000));
        assert_eq!(glyphs::parse_upem(&[], 0), None);

        let rgba = build::rgba_u8(0x12, 0x34, 0x56, 0x78);
        assert_eq!(unpack_rgba(pack_rgba(rgba.clone())), rgba);
        assert_eq!(
            decode_modifiers(MOD_SHIFT | MOD_CTRL | MOD_ALT | MOD_META).unwrap(),
            Modifiers { shift: true, ctrl: true, alt: true, meta: true }
        );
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
            (Code::InvalidInteraction, 27),
            (Code::DuplicateShortcut, 28),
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
            &ThemeStyleExtras::default(),
        )
        .unwrap();
        assert_eq!(t.scrollbar, 9.0);
        assert_eq!(t.colors.get("accent").unwrap().a.get(), 0x80);
        let bs = t.text.get("body").unwrap();
        assert_eq!(bs.font, Some(FontId(2)));
        assert_eq!(bs.size, 18.0);
        assert!(build_theme(f32::NAN, "", &[], "", &[], &[], &[], &[], &ThemeStyleExtras::default()).is_err());
        assert!(build_theme(6.0, "a", &[], "", &[], &[], &[], &[], &ThemeStyleExtras::default()).is_err());
        assert!(build_theme(6.0, "", &[], "s", &[0], &[-1], &[0.0], &[0], &ThemeStyleExtras::default()).is_err());
    }

    #[test]
    fn build_theme_propagates_axes_features_palette_and_shadow() {
        let wght = u32::from_be_bytes(*b"wght");
        let wdth = u32::from_be_bytes(*b"wdth");
        let liga = u32::from_be_bytes(*b"liga");
        let extras = ThemeStyleExtras {
            axis_counts: &[2, 0],
            axis_tags: &[wght, wdth],
            axis_values: &[650.0, 90.0],
            feature_counts: &[1, 0],
            feature_tags: &[liga],
            feature_values: &[1],
            feature_starts: &[0],
            feature_ends: &[u32::MAX],
            palettes: &[3, -1],
            shadow_offsets_blur: &[1.5, -2.5, 4.0, 0.0, 0.0, 0.0],
            shadow_rgba: &[0x12345678, 0],
        };
        let theme = build_theme(
            8.0,
            "",
            &[],
            "hero\0plain",
            &[0xeeeeeeee, 0xccccccff],
            &[0, -1],
            &[24.0, 14.0],
            &[STYLE_FLAG_BOLD | STYLE_FLAG_SHADOW, 0],
            &extras,
        )
        .expect("build_theme with extras succeeds");

        let hero = theme.text.get("hero").expect("hero style");
        assert_eq!(
            hero.axes,
            vec![
                FontAxis { tag: FontTag::WGHT, value: 650.0 },
                FontAxis { tag: FontTag::WDTH, value: 90.0 },
            ]
        );
        assert_eq!(
            hero.features,
            vec![FontFeature {
                tag: FontTag::LIGA,
                value: 1,
                start: 0,
                end: u32::MAX,
            }]
        );
        assert_eq!(hero.palette, Some(3));
        assert_eq!(
            hero.shadow,
            Some(thing_core::render::DropShadow {
                offset: (1.5, -2.5),
                blur_px: 4.0,
                color: unpack_rgba(0x12345678),
            })
        );

        let plain = theme.text.get("plain").expect("plain style");
        assert!(plain.axes.is_empty());
        assert!(plain.features.is_empty());
        assert_eq!(plain.palette, None);
        assert_eq!(plain.shadow, None);
    }

    #[test]
    fn build_theme_rejects_overflowing_counts_without_panicking_or_allocating() {
        let axis_overflow = ThemeStyleExtras {
            axis_counts: &[u32::MAX, 1],
            ..ThemeStyleExtras::default()
        };
        assert!(
            build_theme(
                6.0,
                "",
                &[],
                "a\0b",
                &[0xffffffff, 0xffffffff],
                &[-1, -1],
                &[14.0, 14.0],
                &[0, 0],
                &axis_overflow,
            )
            .is_err()
        );

        let feat_overflow = ThemeStyleExtras {
            feature_counts: &[u32::MAX, 1],
            ..ThemeStyleExtras::default()
        };
        assert!(
            build_theme(
                6.0,
                "",
                &[],
                "a\0b",
                &[0xffffffff, 0xffffffff],
                &[-1, -1],
                &[14.0, 14.0],
                &[0, 0],
                &feat_overflow,
            )
            .is_err()
        );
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
        assert!(host.apply_ws_frame(&cat2).unwrap());
    }

    fn format_real_webframe_json(host: &mut WebHost, frame: &WebFrame, font_id: u32) -> String {
        use std::collections::BTreeMap;
        use std::fmt::Write;

        let upem = host.font_upem(font_id);
        // Collect SVG outlines keyed by "gid" (default axes) and "gid@wght=700" when varied.
        let mut outlines: BTreeMap<String, String> = BTreeMap::new();
        for op_i in 0..frame.op_kinds.len() {
            if frame.op_kinds[op_i] != OP_TEXT {
                continue;
            }
            let d = &frame.op_data[op_i * 8..op_i * 8 + 8];
            let (g_off, g_len, fid, ax_off, ax_len) =
                (d[3] as usize, d[4] as usize, d[5], d[6] as usize, d[7] as usize);
            if fid != font_id {
                continue;
            }
            let axes: Vec<FontAxis> = (0..ax_len)
                .map(|ai| FontAxis {
                    tag: FontTag(frame.axis_tags[ax_off + ai].to_be_bytes()),
                    value: frame.axis_values[ax_off + ai],
                })
                .collect();
            let qkey = thing_text::QuantizedAxes::from_axes(&axes).unwrap_or_default();
            let suffix = if qkey.as_slice().is_empty() {
                String::new()
            } else {
                let parts: Vec<String> = qkey
                    .as_slice()
                    .iter()
                    .map(|qa| {
                        let s = std::str::from_utf8(&qa.tag.0).unwrap_or("????").to_owned();
                        format!("{s}={}", qa.q_value)
                    })
                    .collect();
                format!("@{}", parts.join(","))
            };
            for g in 0..g_len {
                let gid = frame.glyph_ids[g_off + g];
                let map_key = format!("{gid}{suffix}");
                if !outlines.contains_key(&map_key)
                    && let Some(path) = host.glyph_outline_with_axes(font_id, gid, &axes)
                {
                    outlines.insert(map_key, path);
                }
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
        let _ = writeln!(out, "  \"version\": {},", frame.version());
        let _ = writeln!(out, "  \"fontId\": {font_id},");
        let _ = writeln!(out, "  \"fontUpem\": {upem},");
        out.push_str("  \"glyphOutlines\": {\n");
        for (i, (k, path)) in outlines.iter().enumerate() {
            let _ = write!(out, "    \"{k}\": ");
            push_json_str(&mut out, path);
            if i + 1 < outlines.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("  },\n");
        out.push_str("  \"opKinds\": ");
        push_u32s(&mut out, &frame.op_kinds);
        out.push_str(",\n  \"opData\": ");
        push_u32s(&mut out, &frame.op_data);
        out.push_str(",\n  \"opFloats\": ");
        push_f32s(&mut out, &frame.op_floats);
        out.push_str(",\n  \"textMeta\": ");
        push_u32s(&mut out, &frame.text_meta);
        out.push_str(",\n  \"glyphIds\": ");
        push_u32s(&mut out, &frame.glyph_ids);
        out.push_str(",\n  \"glyphXy\": ");
        push_f32s(&mut out, &frame.glyph_xy);
        out.push_str(",\n  \"pointsXy\": ");
        push_f32s(&mut out, &frame.points_xy);
        out.push_str(",\n  \"pathKinds\": ");
        push_u32s(&mut out, &frame.path_kinds);
        out.push_str(",\n  \"pathFlags\": ");
        push_u32s(&mut out, &frame.path_flags);
        out.push_str(",\n  \"pathFloats\": ");
        push_f32s(&mut out, &frame.path_floats);
        out.push_str(",\n  \"gradientKinds\": ");
        push_u32s(&mut out, &frame.gradient_kinds);
        out.push_str(",\n  \"gradientFloats\": ");
        push_f32s(&mut out, &frame.gradient_floats);
        out.push_str(",\n  \"gradientSpans\": ");
        push_u32s(&mut out, &frame.gradient_spans);
        out.push_str(",\n  \"stopOffsets\": ");
        push_f32s(&mut out, &frame.stop_offsets);
        out.push_str(",\n  \"stopColors\": ");
        push_u32s(&mut out, &frame.stop_colors);
        out.push_str(",\n  \"shadowFloats\": ");
        push_f32s(&mut out, &frame.shadow_floats);
        out.push_str(",\n  \"shadowColors\": ");
        push_u32s(&mut out, &frame.shadow_colors);
        out.push_str(",\n  \"axisTags\": ");
        push_u32s(&mut out, &frame.axis_tags);
        out.push_str(",\n  \"axisValues\": ");
        push_f32s(&mut out, &frame.axis_values);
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
            provider_id: String::from("ygg.dash"),
            catalog_id: Segment::try_new("icons").unwrap(),
            version: Version::try_new(1).unwrap(),
            assets: vec![thing_contract::AssetEntry {
                id: "logo".into(),
                media_type: "image/png".into(),
                uri: "asset://ygg.dash/logo.png".into(),
                width: Count::try_new(32).unwrap(),
                height: Count::try_new(32).unwrap(),
            }],
        };
        let (cat_key, cat_payload) = wire::encode_asset_catalog(&catalog).unwrap();
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::AdmitContract {
                provider_id: "ygg.dash".into(),
                schema_name: thing_contract::AssetCatalog::SCHEMA_NAME.into(),
                record_key: cat_key,
                stored_at: store::PINNED_CLOCK.into(),
                payload: cat_payload,
            })
            .unwrap(),
        )
        .unwrap();

        let mut root_style = build::style();
        root_style.size = build::size2(build::px(320.0), build::px(240.0));
        root_style.overflow = thing_contract::Overflow::Clip;

        let btn = Node::Button(ButtonNode {
            common: build::common("go"),
            content: vec![Node::Text(thing_contract::TextNode {
                common: build::common("go-label"),
                content: build::lit_text("Go"),
                style_token: "body".into(),
                wrap: false,
                max_lines: None,
                selectable: false,
                axes: vec![thing_contract::FontAxis {
                    tag: thing_contract::FontTag::try_new("wght").unwrap(),
                    value: build::fin(700.0),
                }],
                features: vec![],
                palette: None,
                ellipsis: None,
                spans: None,
            })],
            on_activate: build::command("run"),
            enabled: build::lit_bool(true),
            active: None,
            tooltip_node: None,
            arg: None,
        });
        let img = Node::Image(thing_contract::ImageNode {
            common: build::common("logo"),
            catalog: "icons".into(),
            asset: "logo".into(),
            fit: thing_contract::ImageFit::Contain,
            alt: build::lit_text("Logo"),
            tooltip_node: None,
        });
        let p_filled = build::path_node(
            "badge-path",
            40.0,
            40.0,
            vec![
                ContractPathOp::Line(PathLine {
                    x0: build::fin(2.0),
                    y0: build::fin(2.0),
                    w0: build::non_neg(2.0),
                    x1: build::fin(18.0),
                    y1: build::fin(2.0),
                    w1: build::non_neg(3.0),
                    cap: ContractCap::Square,
                }),
                ContractPathOp::Rect(PathRect {
                    x: build::fin(4.0),
                    y: build::fin(6.0),
                    w: build::non_neg(10.0),
                    h: build::non_neg(8.0),
                    stroke_width: None,
                }),
                ContractPathOp::Circle(PathCircle {
                    cx: build::fin(28.0),
                    cy: build::fin(12.0),
                    r: build::non_neg(6.0),
                    stroke_width: Some(build::non_neg(2.0)),
                }),
                ContractPathOp::RoundedRect(PathRoundedRect {
                    x: build::fin(2.0),
                    y: build::fin(20.0),
                    w: build::non_neg(16.0),
                    h: build::non_neg(12.0),
                    radii: thing_contract::CornerRadii {
                        tl: build::val_f64(2.0),
                        tr: build::val_f64(4.0),
                        br: build::val_f64(3.0),
                        bl: build::val_f64(1.0),
                    },
                    stroke_width: None,
                }),
                ContractPathOp::Arc(PathArc {
                    cx: build::fin(30.0),
                    cy: build::fin(28.0),
                    radius: build::non_neg(6.0),
                    start_rad: build::fin(0.0),
                    end_rad: build::val_f64(1.5),
                    stroke_width: Some(build::val_f64(2.0)),
                }),
            ],
            None,
            Some(build::solid(ColorVal::Rgba(build::rgba_u8(80, 200, 120, 255)))),
            None,
            None,
            Some(DropShadow {
                offset_x: build::val_f64(1.0),
                offset_y: build::val_f64(2.0),
                blur_px: build::val_f64(3.0),
                color: ColorVal::Rgba(build::rgba_u8(0, 0, 0, 128)),
            }),
        );
        let p_stroked = build::path_node(
            "curve-path",
            40.0,
            24.0,
            vec![
                ContractPathOp::MoveTo(PathMoveTo { x: build::fin(2.0), y: build::fin(20.0) }),
                ContractPathOp::LineTo(PathLineTo { x: build::fin(10.0), y: build::fin(4.0) }),
                ContractPathOp::QuadTo(PathQuadTo {
                    cx: build::fin(18.0),
                    cy: build::fin(2.0),
                    x: build::fin(24.0),
                    y: build::fin(12.0),
                }),
                ContractPathOp::CubicTo(PathCubicTo {
                    c1x: build::fin(28.0),
                    c1y: build::fin(18.0),
                    c2x: build::fin(32.0),
                    c2y: build::fin(6.0),
                    x: build::fin(38.0),
                    y: build::fin(20.0),
                }),
                ContractPathOp::Close,
            ],
            None,
            None,
            Some(StrokeStyle {
                width: build::non_neg(2.0),
                cap: ContractCap::Round,
                join: ContractJoin::Round,
                miter_limit: build::fin(4.0),
            }),
            Some(build::solid(ColorVal::Rgba(build::rgba_u8(240, 180, 40, 255)))),
            None,
        );
        let doc = SurfaceDocument {
            provider_id: String::from("ygg.dash"),
            label: Segment::try_new("parity").unwrap(),
            version: Version::try_new(1).unwrap(),
            title: "Parity".into(),
            commands: vec![CommandDecl {
                id: String::from("run"),
                payload_schema: String::from(EMPTY_PAYLOAD_SCHEMA),
                captures: vec![],
                confirm: None,
            }],
            root: Node::Box(BoxNode {
                common: build::common("root"),
                style: root_style,
                paint: Paint {
                    background: Some(thing_contract::FillPaint::Gradient(Gradient {
                        gradient_kind: GradientKind::Linear(LinearGradient {
                            start_x: build::fin(0.0),
                            start_y: build::fin(0.0),
                            end_x: build::fin(1.0),
                            end_y: build::fin(1.0),
                            units: None,
                        }),
                        stops: vec![
                            GradientStop {
                                offset: build::fin(0.0),
                                color: ColorVal::Rgba(build::rgba_u8(16, 24, 32, 255)),
                            },
                            GradientStop {
                                offset: build::fin(1.0),
                                color: ColorVal::Rgba(build::rgba_u8(32, 48, 72, 255)),
                            },
                        ],
                    })),
                    border: Some(thing_contract::Border {
                        fill: build::solid(ColorVal::Rgba(build::rgba_u8(64, 128, 255, 255))),
                        width: build::val_f64(2.0),
                    }),
                    radii: thing_contract::CornerRadii {
                        tl: build::val_f64(4.0),
                        tr: build::val_f64(8.0),
                        br: build::val_f64(12.0),
                        bl: build::val_f64(16.0),
                    },
                    shadow: Some(DropShadow {
                        offset_x: build::val_f64(2.0),
                        offset_y: build::val_f64(4.0),
                        blur_px: build::val_f64(6.0),
                        color: ColorVal::Rgba(build::rgba_u8(0, 0, 0, 160)),
                    }),
                },
                role: Role::Region,
                children: vec![btn, img, p_filled, p_stroked],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            shortcuts: vec![],
            styles: None,
        };
        let (surf_key, surf_payload) = wire::encode_surface(&doc).unwrap();
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::AdmitContract {
                provider_id: "ygg.dash".into(),
                schema_name: SurfaceDocument::SCHEMA_NAME.into(),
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

        let _ = host.frame(1_767_225_600_000, 320.0, 240.0, 2.0).unwrap();
        host.push_pointer_down(12.0, 12.0, BUTTON_PRIMARY, 0).unwrap();
        host.push_pointer_up(12.0, 12.0, BUTTON_PRIMARY, 0).unwrap();
        let frame = host.frame(1_767_225_600_050, 320.0, 240.0, 2.0).unwrap();

        assert!(frame.op_kinds().contains(&OP_FILL_RECT));
        assert!(frame.op_kinds().contains(&OP_STROKE_RECT));
        assert!(frame.op_kinds().contains(&OP_PATH));
        assert!(frame.op_kinds().contains(&OP_TEXT));
        assert!(frame.op_kinds().contains(&OP_IMAGE));
        assert!(frame.op_kinds().contains(&OP_CLIP_PUSH));
        assert!(frame.op_kinds().contains(&OP_CLIP_POP));
        assert!(!frame.gradient_kinds().is_empty());
        assert!(!frame.shadow_colors().is_empty());
        assert!(!frame.axis_tags().is_empty());
        assert_eq!(frame.outbound_spans().len(), 2);

        let actual = format_real_webframe_json(&mut host, &frame, font_id);
        let expected = include_str!("../../../packages/thing-web/test/fixtures/real-webframe.json");
        if actual != expected {
            panic!("real-webframe.json mismatch; actual:\n{actual}");
        }
    }

    #[test]
    fn push_pointer_move_coalesces_consecutive_moves_only() {
        let mut host = WebHost::new("renderer.web", 15_000);
        host.push_pointer_move(1.0, 2.0, 0, 0).unwrap();
        host.push_pointer_move(3.0, 4.0, BUTTON_MASK_PRIMARY, MOD_SHIFT).unwrap();
        host.push_pointer_move(5.0, 6.0, BUTTON_MASK_PRIMARY | BUTTON_MASK_SECONDARY, MOD_CTRL)
            .unwrap();
        assert_eq!(
            host.pending,
            vec![InputEvent::PointerMove {
                at: (5.0, 6.0),
                buttons: BUTTON_MASK_PRIMARY | BUTTON_MASK_SECONDARY,
                modifiers: Modifiers {
                    ctrl: true,
                    ..Default::default()
                },
            }]
        );

        // Non-consecutive moves separated by PointerDown do NOT coalesce.
        host.push_pointer_down(5.0, 6.0, BUTTON_PRIMARY, 0).unwrap();
        host.push_pointer_move(10.0, 12.0, BUTTON_MASK_PRIMARY, 0).unwrap();
        host.push_pointer_move(20.0, 24.0, BUTTON_MASK_PRIMARY, 0).unwrap();
        host.push_cursor_left();
        assert_eq!(host.pending.len(), 4);
        assert_eq!(
            host.pending[2],
            InputEvent::PointerMove {
                at: (20.0, 24.0),
                buttons: BUTTON_MASK_PRIMARY,
                modifiers: Modifiers::default(),
            }
        );
        assert_eq!(host.pending[3], InputEvent::CursorLeft);

        // Non-finite coords fail without clobbering the previous pending move.
        assert!(host.push_pointer_move(f32::NAN, 1.0, 0, 0).is_err());
        assert_eq!(
            host.pending[2],
            InputEvent::PointerMove {
                at: (20.0, 24.0),
                buttons: BUTTON_MASK_PRIMARY,
                modifiers: Modifiers::default(),
            }
        );
    }

    #[test]
    fn host_hints_at_reports_wants_wheel_and_wants_pointer_handler() {
        let mut host = WebHost::new("renderer.web", 15_000);
        host.register_font(ubuntu_sans(), 400.0, 100.0, 0.0).unwrap();

        let doc = SurfaceDocument {
            provider_id: String::from("ygg.dash"),
            label: Segment::try_new("interactive").unwrap(),
            version: Version::try_new(1).unwrap(),
            title: "Interactive".into(),
            commands: vec![
                CommandDecl {
                    id: String::from("ptr"),
                    payload_schema: String::from(thing_contract::PointerEventPayload::SCHEMA_NAME),
                    captures: vec![],
                    confirm: None,
                },
                CommandDecl {
                    id: String::from("whl"),
                    payload_schema: String::from(thing_contract::WheelEventPayload::SCHEMA_NAME),
                    captures: vec![],
                    confirm: None,
                },
            ],
            root: Node::Box(BoxNode {
                common: build::common("root"),
                style: build::style(),
                paint: build::plain_paint(),
                role: Role::Region,
                children: vec![Node::Box(BoxNode {
                    common: build::common("canvas"),
                    style: thing_contract::BoxStyle {
                        margin: build::edges(build::px(0.0)),
                        size: build::size2(build::px(100.0), build::px(80.0)),
                        ..build::style()
                    },
                    paint: build::plain_paint(),
                    role: Role::Region,
                    children: vec![],
                    on_pointer: Some(build::command("ptr")),
                    on_wheel: Some(build::command("whl")),
                    tooltip_node: None,
                })],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            shortcuts: vec![],
            styles: None,
        };

        let (key, payload) = wire::encode_surface(&doc).unwrap();
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::AdmitContract {
                provider_id: "ygg.dash".into(),
                schema_name: SurfaceDocument::SCHEMA_NAME.into(),
                record_key: key.clone(),
                stored_at: store::PINNED_CLOCK.into(),
                payload,
            })
            .unwrap(),
        )
        .unwrap();
        host.show_surface_key(&key).unwrap();
        let _ = host.frame(1_767_225_600_000, 400.0, 200.0, 1.0).unwrap();

        let inside = host.host_hints_at(20.0, 20.0).unwrap();
        assert!(inside.wants_pointer());
        assert!(inside.wants_wheel());
        assert!(inside.wants_pointer_handler());

        let outside = host.host_hints_at(350.0, 150.0).unwrap();
        assert!(!outside.wants_wheel());
        assert!(!outside.wants_pointer_handler());

        // Frame snapshot also reflects wants_wheel / wants_pointer_handler at current pointer_at.
        host.push_pointer_move(20.0, 20.0, 0, 0).unwrap();
        let frame_over = host.frame(1_767_225_600_010, 400.0, 200.0, 1.0).unwrap();
        assert!(frame_over.wants_wheel());
        assert!(frame_over.wants_pointer_handler());

        assert!(host.host_hints_at(f32::NAN, 10.0).is_err());
        assert!(host.host_hints_at(10.0, f32::INFINITY).is_err());
    }

    #[test]
    fn host_hints_at_over_surface_tracks_drag_ghost_drop_target_and_empty_canvas() {
        let mut host = WebHost::new("renderer.web", 15_000);
        host.register_font(ubuntu_sans(), 400.0, 100.0, 0.0).unwrap();

        let abs_box = |id: &str,
                       x: f64,
                       y: f64,
                       w: f64,
                       h: f64,
                       bg: Option<Rgba>,
                       hit_mode: thing_contract::HitMode,
                       on_pointer: Option<&str>| {
            let mut common = build::common(id);
            common.hit_mode = hit_mode;
            Node::Box(BoxNode {
                common,
                style: thing_contract::BoxStyle {
                    position: thing_contract::Position::Absolute,
                    inset: thing_contract::InsetVal {
                        top: Some(build::px(y)),
                        right: None,
                        bottom: None,
                        left: Some(build::px(x)),
                    },
                    size: build::size2(build::px(w), build::px(h)),
                    ..build::style()
                },
                paint: Paint {
                    background: bg.map(|c| build::solid(ColorVal::Rgba(c))),
                    ..build::plain_paint()
                },
                role: Role::Region,
                children: vec![],
                on_pointer: on_pointer.map(build::command),
                on_wheel: None,
                tooltip_node: None,
            })
        };

        let solid_bg = Some(build::rgba_u8(64, 96, 140, 255));
        let ghost_bg = Some(build::rgba_u8(200, 120, 40, 220));
        let doc = SurfaceDocument {
            provider_id: String::from("ygg.dash"),
            label: Segment::try_new("dnd_hints").unwrap(),
            version: Version::try_new(1).unwrap(),
            title: "DnD Hints".into(),
            commands: vec![CommandDecl {
                id: String::from("drag"),
                payload_schema: String::from(thing_contract::PointerEventPayload::SCHEMA_NAME),
                captures: vec![],
                confirm: None,
            }],
            root: Node::Box(BoxNode {
                common: build::common("root"),
                style: thing_contract::BoxStyle {
                    size: build::size2(build::px(400.0), build::px(200.0)),
                    ..build::style()
                },
                paint: build::plain_paint(),
                role: Role::Region,
                children: vec![
                    abs_box("src", 0.0, 0.0, 80.0, 80.0, solid_bg, thing_contract::HitMode::Auto, Some("drag")),
                    abs_box("drop", 100.0, 0.0, 100.0, 80.0, None, thing_contract::HitMode::DropTarget, None),
                    abs_box("ghost", 100.0, 0.0, 220.0, 80.0, ghost_bg, thing_contract::HitMode::Ignore, None),
                ],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            shortcuts: vec![],
            styles: None,
        };

        let (key, payload) = wire::encode_surface(&doc).unwrap();
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::AdmitContract {
                provider_id: "ygg.dash".into(),
                schema_name: SurfaceDocument::SCHEMA_NAME.into(),
                record_key: key.clone(),
                stored_at: store::PINNED_CLOCK.into(),
                payload,
            })
            .unwrap(),
        )
        .unwrap();
        host.show_surface_key(&key).unwrap();
        let _ = host.frame(1_767_225_600_000, 400.0, 200.0, 1.0).unwrap();

        // Idle: HitMode::Ignore ghost covering DropTarget -> over_surface == true.
        let idle_ghost_drop = host.host_hints_at(140.0, 40.0).unwrap();
        assert!(idle_ghost_drop.over_surface());
        assert!(idle_ghost_drop.wants_pointer());
        assert!(!idle_ghost_drop.wants_pointer_handler());

        // Idle: HitMode::Ignore ghost covering empty canvas -> over_surface == false, wants_pointer == false.
        let idle_ghost_empty = host.host_hints_at(260.0, 40.0).unwrap();
        assert!(!idle_ghost_empty.over_surface());
        assert!(!idle_ghost_empty.wants_pointer());
        assert!(!idle_ghost_empty.wants_pointer_handler());

        // Start active Press::Pointer drag on src (20, 20).
        host.push_pointer_down(20.0, 20.0, BUTTON_PRIMARY, 0).unwrap();
        let _ = host.frame(1_767_225_600_010, 400.0, 200.0, 1.0).unwrap();

        // Active drag over empty canvas (both uncovered and under HitMode::Ignore ghost):
        // wants_pointer == true, wants_pointer_handler == true, over_surface == false.
        for pt in [(360.0, 150.0), (260.0, 40.0)] {
            let h = host.host_hints_at(pt.0, pt.1).unwrap();
            assert!(h.wants_pointer());
            assert!(h.wants_pointer_handler());
            assert!(!h.over_surface());
        }

        // Active drag over HitMode::Ignore ghost covering DropTarget -> over_surface == true.
        let drag_ghost_drop = host.host_hints_at(140.0, 40.0).unwrap();
        assert!(drag_ghost_drop.wants_pointer());
        assert!(drag_ghost_drop.wants_pointer_handler());
        assert!(drag_ghost_drop.over_surface());

        // WebFrame::over_surface tracks current pointer_at during active drag as well.
        host.push_pointer_move(360.0, 150.0, BUTTON_MASK_PRIMARY, 0).unwrap();
        let f_empty = host.frame(1_767_225_600_020, 400.0, 200.0, 1.0).unwrap();
        assert!(f_empty.wants_pointer());
        assert!(f_empty.wants_pointer_handler());
        assert!(!f_empty.over_surface());

        host.push_pointer_move(140.0, 40.0, BUTTON_MASK_PRIMARY, 0).unwrap();
        let f_drop = host.frame(1_767_225_600_030, 400.0, 200.0, 1.0).unwrap();
        assert!(f_drop.wants_pointer());
        assert!(f_drop.wants_pointer_handler());
        assert!(f_drop.over_surface());
    }

    #[test]
    fn host_hints_and_frame_report_dragging_drag_over_surface_and_active_drag_payload() {
        let mut host = WebHost::new("renderer.web", 15_000);
        host.register_font(ubuntu_sans(), 400.0, 100.0, 0.0).unwrap();

        let mut src_common = build::common("src");
        src_common.drag = Some(thing_contract::DragConfig {
            payload: thing_contract::ValString::Const(thing_contract::ValStringConst {
                value: String::from("item:sword"),
            }),
            hide_off_surface: true,
            threshold_px: thing_contract::NonNegF64::try_new(6.0).unwrap(),
            on_drop: build::command("inv.drop"),
            ghost_opacity: Some(thing_contract::Opacity::try_new(0.6).unwrap()),
            on_drag_start: Some(build::command("inv.drag_start")),
            on_cancel: Some(build::command("inv.drag_cancel")),
        });

        let mut drop_common = build::common("drop");
        drop_common.hit_mode = thing_contract::HitMode::DropTarget;

        let doc = SurfaceDocument {
            provider_id: String::from("aetheria.hud"),
            label: Segment::try_new("drag_hints").unwrap(),
            version: Version::try_new(1).unwrap(),
            title: "Drag Hints".into(),
            commands: vec![
                CommandDecl {
                    id: String::from("inv.drag_start"),
                    payload_schema: String::from(thing_contract::DragEventPayload::SCHEMA_NAME),
                    captures: vec![],
                    confirm: None,
                },
                CommandDecl {
                    id: String::from("inv.drop"),
                    payload_schema: String::from(thing_contract::DragEventPayload::SCHEMA_NAME),
                    captures: vec![],
                    confirm: None,
                },
                CommandDecl {
                    id: String::from("inv.drag_cancel"),
                    payload_schema: String::from(thing_contract::DragEventPayload::SCHEMA_NAME),
                    captures: vec![],
                    confirm: None,
                },
            ],
            root: Node::Box(BoxNode {
                common: build::common("root"),
                style: thing_contract::BoxStyle {
                    size: build::size2(build::px(400.0), build::px(200.0)),
                    ..build::style()
                },
                paint: build::plain_paint(),
                role: Role::Region,
                children: vec![
                    Node::Box(BoxNode {
                        common: src_common,
                        style: thing_contract::BoxStyle {
                            position: thing_contract::Position::Absolute,
                            inset: thing_contract::InsetVal {
                                top: Some(build::px(0.0)),
                                right: None,
                                bottom: None,
                                left: Some(build::px(0.0)),
                            },
                            size: build::size2(build::px(80.0), build::px(80.0)),
                            ..build::style()
                        },
                        paint: Paint {
                            background: Some(build::solid(ColorVal::Rgba(build::rgba_u8(64, 96, 140, 255)))),
                            ..build::plain_paint()
                        },
                        role: Role::Region,
                        children: vec![],
                        on_pointer: None,
                        on_wheel: None,
                        tooltip_node: None,
                    }),
                    Node::Box(BoxNode {
                        common: drop_common,
                        style: thing_contract::BoxStyle {
                            position: thing_contract::Position::Absolute,
                            inset: thing_contract::InsetVal {
                                top: Some(build::px(0.0)),
                                right: None,
                                bottom: None,
                                left: Some(build::px(100.0)),
                            },
                            size: build::size2(build::px(100.0), build::px(80.0)),
                            ..build::style()
                        },
                        paint: build::plain_paint(),
                        role: Role::Region,
                        children: vec![],
                        on_pointer: None,
                        on_wheel: None,
                        tooltip_node: None,
                    }),
                ],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            shortcuts: vec![],
            styles: None,
        };

        let (key, payload) = wire::encode_surface(&doc).unwrap();
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::AdmitContract {
                provider_id: "aetheria.hud".into(),
                schema_name: SurfaceDocument::SCHEMA_NAME.into(),
                record_key: key.clone(),
                stored_at: store::PINNED_CLOCK.into(),
                payload,
            })
            .unwrap(),
        )
        .unwrap();
        host.show_surface_key(&key).unwrap();

        let idle_frame = host.frame(1_767_225_600_000, 400.0, 200.0, 1.0).unwrap();
        assert!(!idle_frame.dragging());
        assert!(!idle_frame.drag_over_surface());
        assert_eq!(idle_frame.active_drag_payload(), "");
        assert_eq!(host.active_drag_payload(), "");

        let idle_hints = host.host_hints_at(20.0, 20.0).unwrap();
        assert!(!idle_hints.dragging());
        assert!(!idle_hints.drag_over_surface());

        // Press down + move 2px (< 6px threshold) -> PendingDrag: dragging stays false.
        host.push_pointer_down(20.0, 20.0, BUTTON_PRIMARY, 0).unwrap();
        host.push_pointer_move(22.0, 20.0, BUTTON_MASK_PRIMARY, 0).unwrap();
        let pending_frame = host.frame(1_767_225_600_010, 400.0, 200.0, 1.0).unwrap();
        assert!(!pending_frame.dragging());
        assert!(!pending_frame.drag_over_surface());
        assert_eq!(pending_frame.active_drag_payload(), "");
        let pending_hints = host.host_hints_at(22.0, 20.0).unwrap();
        assert!(!pending_hints.dragging());
        assert!(!pending_hints.drag_over_surface());

        // Move past threshold onto empty canvas (350, 150) -> ItemDrag active, drag_over_surface == false.
        host.push_pointer_move(350.0, 150.0, BUTTON_MASK_PRIMARY, 0).unwrap();
        let off_frame = host.frame(1_767_225_600_020, 400.0, 200.0, 1.0).unwrap();
        assert!(off_frame.dragging());
        assert!(!off_frame.drag_over_surface());
        assert!(!off_frame.over_surface());
        assert_eq!(off_frame.active_drag_payload(), "item:sword");
        assert_eq!(host.active_drag_payload(), "item:sword");

        let off_hints = host.host_hints_at(350.0, 150.0).unwrap();
        assert!(off_hints.dragging());
        assert!(!off_hints.drag_over_surface());
        assert!(!off_hints.over_surface());

        // Probe DropTarget (140, 40) while active ItemDrag -> drag_over_surface == true.
        let drop_hints = host.host_hints_at(140.0, 40.0).unwrap();
        assert!(drop_hints.dragging());
        assert!(drop_hints.drag_over_surface());
        assert!(drop_hints.over_surface());

        host.push_pointer_move(140.0, 40.0, BUTTON_MASK_PRIMARY, 0).unwrap();
        let drop_frame = host.frame(1_767_225_600_030, 400.0, 200.0, 1.0).unwrap();
        assert!(drop_frame.dragging());
        assert!(drop_frame.drag_over_surface());
        assert!(drop_frame.over_surface());
        assert_eq!(drop_frame.active_drag_payload(), "item:sword");

        // Release pointer -> drag ends.
        host.push_pointer_up(140.0, 40.0, BUTTON_PRIMARY, 0).unwrap();
        let done_frame = host.frame(1_767_225_600_040, 400.0, 200.0, 1.0).unwrap();
        assert!(!done_frame.dragging());
        assert!(!done_frame.drag_over_surface());
        assert_eq!(done_frame.active_drag_payload(), "");
        let done_hints = host.host_hints_at(140.0, 40.0).unwrap();
        assert!(!done_hints.dragging());
        assert!(!done_hints.drag_over_surface());
    }

    fn build_outlined_ttf(codepoints: &[(u32, u16)]) -> Vec<u8> {
        let mut cps = codepoints.to_vec();
        cps.sort_by_key(|&(cp, _)| cp);
        let num_glyphs = (cps.len() + 1) as u16;

        let mut head = vec![0u8; 54];
        head[0..4].copy_from_slice(&0x00010000u32.to_be_bytes());
        head[12..16].copy_from_slice(&0x5F0F3CF5u32.to_be_bytes());
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        head[50..52].copy_from_slice(&0i16.to_be_bytes());

        let mut hhea = vec![0u8; 36];
        hhea[0..4].copy_from_slice(&0x00010000u32.to_be_bytes());
        hhea[4..6].copy_from_slice(&800i16.to_be_bytes());
        hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
        hhea[8..10].copy_from_slice(&0i16.to_be_bytes());
        hhea[34..36].copy_from_slice(&num_glyphs.to_be_bytes());

        let mut maxp = vec![0u8; 6];
        maxp[0..4].copy_from_slice(&0x00005000u32.to_be_bytes());
        maxp[4..6].copy_from_slice(&num_glyphs.to_be_bytes());

        let mut hmtx = Vec::with_capacity(num_glyphs as usize * 4);
        hmtx.extend_from_slice(&500u16.to_be_bytes());
        hmtx.extend_from_slice(&0i16.to_be_bytes());
        for &(_, adv) in &cps {
            hmtx.extend_from_slice(&adv.to_be_bytes());
            hmtx.extend_from_slice(&0i16.to_be_bytes());
        }

        let n_groups = cps.len() as u32;
        let fmt12_len = 16u32 + n_groups * 12;
        let mut cmap = Vec::with_capacity(4 + 8 + fmt12_len as usize);
        cmap.extend_from_slice(&0u16.to_be_bytes());
        cmap.extend_from_slice(&1u16.to_be_bytes());
        cmap.extend_from_slice(&3u16.to_be_bytes());
        cmap.extend_from_slice(&10u16.to_be_bytes());
        cmap.extend_from_slice(&12u32.to_be_bytes());
        cmap.extend_from_slice(&12u16.to_be_bytes());
        cmap.extend_from_slice(&0u16.to_be_bytes());
        cmap.extend_from_slice(&fmt12_len.to_be_bytes());
        cmap.extend_from_slice(&0u32.to_be_bytes());
        cmap.extend_from_slice(&n_groups.to_be_bytes());
        for (idx, &(cp, _)) in cps.iter().enumerate() {
            cmap.extend_from_slice(&cp.to_be_bytes());
            cmap.extend_from_slice(&cp.to_be_bytes());
            cmap.extend_from_slice(&((idx + 1) as u32).to_be_bytes());
        }

        let mut box_glyph = Vec::with_capacity(36);
        box_glyph.extend_from_slice(&1i16.to_be_bytes());
        box_glyph.extend_from_slice(&100i16.to_be_bytes());
        box_glyph.extend_from_slice(&100i16.to_be_bytes());
        box_glyph.extend_from_slice(&400i16.to_be_bytes());
        box_glyph.extend_from_slice(&600i16.to_be_bytes());
        box_glyph.extend_from_slice(&3u16.to_be_bytes());
        box_glyph.extend_from_slice(&0u16.to_be_bytes());
        box_glyph.extend_from_slice(&[0x01, 0x01, 0x01, 0x01]);
        for dx in [100i16, 300, 0, -300] {
            box_glyph.extend_from_slice(&dx.to_be_bytes());
        }
        for dy in [100i16, 0, 500, 0] {
            box_glyph.extend_from_slice(&dy.to_be_bytes());
        }
        box_glyph.extend_from_slice(&[0u8; 2]);

        let mut glyf = Vec::new();
        let mut loca = Vec::with_capacity((num_glyphs as usize + 1) * 2);
        loca.extend_from_slice(&0u16.to_be_bytes());
        for &(cp, _) in &cps {
            loca.extend_from_slice(&((glyf.len() / 2) as u16).to_be_bytes());
            if cp != ' ' as u32 {
                glyf.extend_from_slice(&box_glyph);
            }
        }
        loca.extend_from_slice(&((glyf.len() / 2) as u16).to_be_bytes());
        if glyf.is_empty() {
            glyf.resize(4, 0);
        }

        let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
            (b"cmap", cmap),
            (b"glyf", glyf),
            (b"head", head),
            (b"hhea", hhea),
            (b"hmtx", hmtx),
            (b"loca", loca),
            (b"maxp", maxp),
        ];
        tables.sort_by_key(|&(tag, _)| *tag);

        let num_tables = tables.len() as u16;
        let header_len = 12 + num_tables as usize * 16;
        let mut out = vec![0u8; header_len];
        out[0..4].copy_from_slice(&0x00010000u32.to_be_bytes());
        out[4..6].copy_from_slice(&num_tables.to_be_bytes());
        for (i, (tag, data)) in tables.into_iter().enumerate() {
            let offset = out.len() as u32;
            let length = data.len() as u32;
            out.extend_from_slice(&data);
            while !out.len().is_multiple_of(4) {
                out.push(0);
            }
            let rec = 12 + i * 16;
            out[rec..rec + 4].copy_from_slice(tag);
            out[rec + 8..rec + 12].copy_from_slice(&offset.to_be_bytes());
            out[rec + 12..rec + 16].copy_from_slice(&length.to_be_bytes());
        }
        out
    }

    #[test]
    fn mixed_script_fallback_emits_distinct_font_ids_and_resolves_outlines() {
        let primary_ttf = build_outlined_ttf(&[('a' as u32, 500), (' ' as u32, 300)]);
        let fallback_ttf = build_outlined_ttf(&[(0x05D0, 600)]); // Hebrew Alef

        let mut host = WebHost::new("renderer.web", 15_000);
        let primary_id = host.register_font(primary_ttf, 400.0, 100.0, 0.0).unwrap();
        let fb_reg_id = host.register_font(fallback_ttf, 700.0, 100.0, 0.0).unwrap();
        assert!(host.set_font_fallback(&[999], false).is_err());
        host.set_font_fallback(&[fb_reg_id], false).unwrap();

        let doc = SurfaceDocument {
            provider_id: String::from("ygg.dash"),
            label: Segment::try_new("fb").unwrap(),
            version: Version::try_new(1).unwrap(),
            title: "Fallback".into(),
            commands: vec![],
            root: Node::Box(BoxNode {
                common: build::common("root"),
                style: build::style(),
                paint: build::plain_paint(),
                role: Role::Region,
                children: vec![Node::Text(thing_contract::TextNode {
                    common: build::common("mixed"),
                    content: build::lit_text("a \u{05D0}"),
                    style_token: "body".into(),
                    wrap: false,
                    max_lines: None,
                    selectable: false,
                    axes: vec![],
                    features: vec![],
                    palette: None,
                    ellipsis: None,
                    spans: None,
                })],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            shortcuts: vec![],
            styles: None,
        };

        let (key, payload) = wire::encode_surface(&doc).unwrap();
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::AdmitContract {
                provider_id: "ygg.dash".into(),
                schema_name: SurfaceDocument::SCHEMA_NAME.into(),
                record_key: key.clone(),
                stored_at: store::PINNED_CLOCK.into(),
                payload,
            })
            .unwrap(),
        )
        .unwrap();
        host.show_surface_key(&key).unwrap();

        let frame = host.frame(1_767_225_600_000, 400.0, 200.0, 1.0).unwrap();
        let text_ops: Vec<(u32, u32, u32, u32, u32)> = (0..frame.op_kinds.len())
            .filter(|&i| frame.op_kinds[i] == OP_TEXT)
            .map(|i| {
                let d = &frame.op_data[i * 8..i * 8 + 8];
                (d[5], d[3], d[4], d[6], d[7]) // (font_id, glyph_off, glyph_len, axes_off, axes_len)
            })
            .collect();
        assert!(text_ops.len() >= 2, "expected multiple OP_TEXT ops, got {text_ops:?}");
        assert!(text_ops.iter().any(|&(fid, ..)| fid == primary_id));

        // Glyph x positions must strictly increase across runs.
        let mut all_xs = Vec::new();
        for &(_, g_off, g_len, _, _) in &text_ops {
            for k in 0..g_len as usize {
                all_xs.push(frame.glyph_xy[(g_off as usize + k) * 2]);
            }
        }
        assert!(all_xs.len() >= 3);
        for w in all_xs.windows(2) {
            assert!(w[1] > w[0], "glyph.x must strictly increase across runs: {all_xs:?}");
        }

        let fb_op = text_ops
            .iter()
            .find(|&&(fid, ..)| fid != primary_id)
            .copied()
            .expect("interned fallback OP_TEXT op");
        let fb_interned_id = fb_op.0;
        assert_ne!(fb_interned_id, fb_reg_id, "fallback run uses interned default FontId");
        assert_eq!(host.font_upem(fb_interned_id), 1000);

        // OP_TEXT axes span carries the fallback font's axes (wght=700.0) without primary (wght=400.0) clobbering.
        let ax_off = fb_op.3 as usize;
        let ax_len = fb_op.4 as usize;
        let fb_axes: Vec<FontAxis> = (0..ax_len)
            .map(|k| FontAxis {
                tag: FontTag(frame.axis_tags[ax_off + k].to_be_bytes()),
                value: frame.axis_values[ax_off + k],
            })
            .collect();
        let wght = fb_axes
            .iter()
            .find(|a| a.tag == FontTag::WGHT)
            .expect("fallback wght axis")
            .value;
        assert_eq!(wght, 700.0, "fallback axes must not be clobbered by primary wght=400.0: {fb_axes:?}");

        let fb_gid = frame.glyph_ids[fb_op.1 as usize];
        let outline = host
            .glyph_outline(fb_interned_id, fb_gid)
            .expect("interned fallback FontId must resolve glyph outline");
        assert!(outline.starts_with('M'));
        let outline_axes = host
            .glyph_outline_with_axes(fb_interned_id, fb_gid, &fb_axes)
            .expect("glyph_outline_with_axes on interned fallback FontId must resolve");
        assert!(outline_axes.starts_with('M'));
    }

    #[test]
    fn stroked_and_simultaneous_path_lowers_to_two_op_paths_with_single_shadow() {
        let mut host = WebHost::new("renderer.web", 15_000);
        let raw_ops = vec![
            ContractPathOp::MoveTo(PathMoveTo { x: build::fin(10.0), y: build::fin(20.0) }),
            ContractPathOp::LineTo(PathLineTo { x: build::fin(50.0), y: build::fin(20.0) }),
            ContractPathOp::LineTo(PathLineTo { x: build::fin(50.0), y: build::fin(60.0) }),
        ];
        let stroke_cfg = StrokeStyle {
            width: build::non_neg(4.0),
            cap: ContractCap::Round,
            join: ContractJoin::Round,
            miter_limit: build::fin(4.0),
        };
        let shadow = DropShadow {
            offset_x: build::val_f64(2.0),
            offset_y: build::val_f64(2.0),
            blur_px: build::val_f64(4.0),
            color: ColorVal::Rgba(build::rgba_u8(0, 0, 0, 128)),
        };
        let doc = SurfaceDocument {
            provider_id: String::from("ygg.dash"),
            label: Segment::try_new("stroked").unwrap(),
            version: Version::try_new(1).unwrap(),
            title: "Stroked".into(),
            commands: vec![],
            root: Node::Box(BoxNode {
                common: build::common("root"),
                style: build::style(),
                paint: build::plain_paint(),
                role: Role::Region,
                children: vec![
                    build::path_node(
                        "both",
                        80.0,
                        80.0,
                        raw_ops,
                        None,
                        Some(build::solid(ColorVal::Rgba(build::rgba_u8(0, 0, 255, 255)))),
                        Some(stroke_cfg.clone()),
                        Some(build::solid(ColorVal::Rgba(build::rgba_u8(255, 0, 0, 255)))),
                        Some(shadow.clone()),
                    ),
                    build::path_node(
                        "stroke-only",
                        40.0,
                        40.0,
                        vec![
                            ContractPathOp::MoveTo(PathMoveTo { x: build::fin(0.0), y: build::fin(0.0) }),
                            ContractPathOp::LineTo(PathLineTo { x: build::fin(10.0), y: build::fin(10.0) }),
                        ],
                        None,
                        None,
                        Some(stroke_cfg),
                        Some(build::solid(ColorVal::Rgba(build::rgba_u8(0, 255, 0, 255)))),
                        Some(shadow),
                    ),
                    build::path_node(
                        "empty",
                        20.0,
                        20.0,
                        vec![
                            ContractPathOp::MoveTo(PathMoveTo { x: build::fin(0.0), y: build::fin(0.0) }),
                            ContractPathOp::LineTo(PathLineTo { x: build::fin(5.0), y: build::fin(5.0) }),
                        ],
                        None,
                        None,
                        None,
                        None,
                        None,
                    ),
                ],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            shortcuts: vec![],
            styles: None,
        };

        let (key, payload) = wire::encode_surface(&doc).unwrap();
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::AdmitContract {
                provider_id: "ygg.dash".into(),
                schema_name: SurfaceDocument::SCHEMA_NAME.into(),
                record_key: key.clone(),
                stored_at: store::PINNED_CLOCK.into(),
                payload,
            })
            .unwrap(),
        )
        .unwrap();
        host.show_surface_key(&key).unwrap();

        let frame = host.frame(1_767_225_600_000, 400.0, 200.0, 1.0).unwrap();
        let path_ops_indices: Vec<usize> = (0..frame.op_kinds.len())
            .filter(|&i| frame.op_kinds[i] == OP_PATH)
            .collect();
        assert_eq!(path_ops_indices.len(), 3, "both(fill+stroke) + stroke-only + empty(skipped) == 3");

        let d0 = &frame.op_data[path_ops_indices[0] * 8..path_ops_indices[0] * 8 + 8];
        let d1 = &frame.op_data[path_ops_indices[1] * 8..path_ops_indices[1] * 8 + 8];
        let d2 = &frame.op_data[path_ops_indices[2] * 8..path_ops_indices[2] * 8 + 8];

        // 1st OP_PATH: blue fill carrying shadow.
        assert_eq!(d0[1], pack_rgba(build::rgba_u8(0, 0, 255, 255)));
        assert_ne!(d0[2], NO_INDEX, "fill pass must carry shadow when fill is Some");
        assert_eq!(d0[5], 0);

        // 2nd OP_PATH: red stroke expanded via expand_stroke with NO_INDEX shadow.
        assert_eq!(d1[1], pack_rgba(build::rgba_u8(255, 0, 0, 255)));
        assert_eq!(d1[2], NO_INDEX, "stroke pass must NOT duplicate shadow when fill is Some");
        assert_eq!(d1[5], 0);
        let (off, len) = (d1[3] as usize, d1[4] as usize);
        let expected = expand_stroke(
            &[
                PathOp::MoveTo { x: 10.0, y: 20.0 },
                PathOp::LineTo { x: 50.0, y: 20.0 },
                PathOp::LineTo { x: 50.0, y: 60.0 },
            ],
            thing_core::render::StrokeStyle {
                width: 4.0,
                cap: StrokeCap::Round,
                join: StrokeJoin::Round,
                miter_limit: 4.0,
            },
        );
        let expected_kinds: Vec<u32> = expected
            .iter()
            .map(|op| match op {
                PathOp::MoveTo { .. } => PATH_MOVE_TO,
                PathOp::LineTo { .. } => PATH_LINE_TO,
                PathOp::QuadTo { .. } => PATH_QUAD_TO,
                PathOp::CubicTo { .. } => PATH_CUBIC_TO,
                PathOp::Close => PATH_CLOSE,
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(&frame.path_kinds[off..off + len], expected_kinds.as_slice());

        // 3rd OP_PATH: green stroke-only carrying shadow because fill is None.
        assert_eq!(d2[1], pack_rgba(build::rgba_u8(0, 255, 0, 255)));
        assert_ne!(d2[2], NO_INDEX, "stroke-only pass must carry shadow when fill is None");
        assert_eq!(d2[5], 0);
    }

    #[test]
    fn encode_cursor_maps_all_12_variants() {
        let pairs = [
            (CursorShape::Default, CURSOR_DEFAULT),
            (CursorShape::Pointer, CURSOR_POINTER),
            (CursorShape::Text, CURSOR_TEXT),
            (CursorShape::EwResize, CURSOR_EW_RESIZE),
            (CursorShape::NsResize, CURSOR_NS_RESIZE),
            (CursorShape::Grab, CURSOR_GRAB),
            (CursorShape::Grabbing, CURSOR_GRABBING),
            (CursorShape::Move, CURSOR_MOVE),
            (CursorShape::NotAllowed, CURSOR_NOT_ALLOWED),
            (CursorShape::Crosshair, CURSOR_CROSSHAIR),
            (CursorShape::NeswResize, CURSOR_NESW_RESIZE),
            (CursorShape::NwseResize, CURSOR_NWSE_RESIZE),
        ];
        for (i, (shape, expected)) in pairs.into_iter().enumerate() {
            assert_eq!(expected, i as u32);
            assert_eq!(encode_cursor(shape), expected);
        }
    }

    #[test]
    fn path_gradient_stroke_paint_emits_gradient_op_path() {
        let mut host = WebHost::new("renderer.web", 15_000);
        let grad_stroke = thing_contract::FillPaint::Gradient(Gradient {
            gradient_kind: GradientKind::Linear(LinearGradient {
                start_x: build::fin(0.0),
                start_y: build::fin(0.0),
                end_x: build::fin(1.0),
                end_y: build::fin(1.0),
                units: None,
            }),
            stops: vec![
                GradientStop {
                    offset: build::fin(0.0),
                    color: ColorVal::Rgba(build::rgba_u8(255, 20, 20, 255)),
                },
                GradientStop {
                    offset: build::fin(1.0),
                    color: ColorVal::Rgba(build::rgba_u8(20, 200, 255, 255)),
                },
            ],
        });
        let doc = SurfaceDocument {
            provider_id: String::from("ygg.dash"),
            label: Segment::try_new("gradstroke").unwrap(),
            version: Version::try_new(1).unwrap(),
            title: "GradStroke".into(),
            commands: vec![],
            root: Node::Box(BoxNode {
                common: build::common("root"),
                style: build::style(),
                paint: build::plain_paint(),
                role: Role::Region,
                children: vec![build::path_node(
                    "gp",
                    40.0,
                    40.0,
                    vec![
                        ContractPathOp::MoveTo(PathMoveTo { x: build::fin(4.0), y: build::fin(4.0) }),
                        ContractPathOp::LineTo(PathLineTo { x: build::fin(36.0), y: build::fin(36.0) }),
                    ],
                    None,
                    None,
                    Some(StrokeStyle {
                        width: build::non_neg(4.0),
                        cap: ContractCap::Round,
                        join: ContractJoin::Round,
                        miter_limit: build::fin(4.0),
                    }),
                    Some(grad_stroke),
                    None,
                )],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            shortcuts: vec![],
            styles: None,
        };
        let (key, payload) = wire::encode_surface(&doc).unwrap();
        host.apply_ws_frame(
            &ws::encode(&ws::Frame::AdmitContract {
                provider_id: "ygg.dash".into(),
                schema_name: SurfaceDocument::SCHEMA_NAME.into(),
                record_key: key.clone(),
                stored_at: store::PINNED_CLOCK.into(),
                payload,
            })
            .unwrap(),
        )
        .unwrap();
        host.show_surface_key(&key).unwrap();

        let frame = host.frame(1_767_225_600_000, 400.0, 200.0, 1.0).unwrap();
        let idx = (0..frame.op_kinds.len())
            .find(|&i| frame.op_kinds[i] == OP_PATH)
            .expect("expected OP_PATH for gradient stroke");
        let d = &frame.op_data[idx * 8..idx * 8 + 8];
        assert_eq!(d[0], PAINT_GRADIENT, "stroke OP_PATH must use PAINT_GRADIENT");
        assert_eq!(d[5], 0, "expanded stroke OP_PATH must emit has_stroke == 0");
        assert_eq!(frame.stop_colors.len(), 2);
        assert_eq!(frame.stop_offsets, vec![0.0, 1.0]);
    }

    #[test]
    fn build_theme_wires_bold_italic_underline_and_timing_setters_persist_across_reset() {
        let font_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../Resources/Fonts/UbuntuSans[wdth,wght].ttf");
        let font_bytes = std::fs::read(&font_path).unwrap();

        let theme = build_theme(
            6.0,
            "",
            &[],
            "fancy",
            &[0x112233ff],
            &[0],
            &[18.0],
            &[STYLE_FLAG_BOLD | STYLE_FLAG_ITALIC | STYLE_FLAG_UNDERLINE],
            &ThemeStyleExtras::default(),
        )
        .expect("build_theme succeeds");
        let fancy = theme.text.get("fancy").expect("fancy style");
        assert!(fancy.underline);
        assert!(fancy.bold);
        assert!(fancy.italic);
        assert!(fancy.axes.is_empty());

        let mut host = WebHost::new("renderer.web", 15_000);
        let fid = host.register_face(font_bytes, 0).unwrap();
        assert_eq!(fid, 0);
        host.set_theme(theme);
        host.set_text_change_debounce_ms(125);
        host.set_stream_timeout_ms(225);

        let doc = SurfaceDocument {
            provider_id: String::from("ygg.dash"),
            label: Segment::try_new("theme_h5a").unwrap(),
            version: Version::try_new(1).unwrap(),
            title: "Theme H5a".into(),
            commands: vec![
                CommandDecl {
                    id: "changed".into(),
                    payload_schema: "gamecult.thing3.test.changed.v1".into(),
                    captures: vec![build::nid("ti")],
                    confirm: None,
                },
                CommandDecl {
                    id: "submit".into(),
                    payload_schema: "gamecult.thing3.test.submit.v1".into(),
                    captures: vec![build::nid("ti")],
                    confirm: None,
                },
            ],
            root: Node::Box(BoxNode {
                common: build::common("root"),
                style: build::style(),
                paint: build::plain_paint(),
                role: Role::Region,
                children: vec![
                    Node::Text(thing_contract::TextNode {
                        common: build::common("lbl"),
                        content: build::lit_text("Hello"),
                        style_token: "fancy".into(),
                        wrap: false,
                        max_lines: None,
                        selectable: false,
                        axes: vec![],
                        features: vec![],
                        palette: None,
                        ellipsis: None,
                        spans: None,
                    }),
                    Node::TextInput(thing_contract::TextInputNode {
                        common: build::common("ti"),
                        input_kind: thing_contract::InputKind::Text,
                        placeholder: build::lit_text(""),
                        initial: build::lit_text("a"),
                        multiline: false,
                        submit: build::command("submit"),
                        on_change: Some(build::command("changed")),
                        enabled: None,
                        read_only: None,
                        max_length: None,
                    }),
                ],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            shortcuts: vec![],
            styles: None,
        };
        let (key, payload) = wire::encode_surface(&doc).unwrap();
        let admit_bytes = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "ygg.dash".into(),
            schema_name: SurfaceDocument::SCHEMA_NAME.into(),
            record_key: key.clone(),
            stored_at: store::PINNED_CLOCK.into(),
            payload,
        })
        .unwrap();
        host.apply_ws_frame(&admit_bytes).unwrap();
        host.show_surface_key(&key).unwrap();

        let frame = host.frame(1000, 400.0, 200.0, 1.0).unwrap();
        assert!(frame.op_kinds.contains(&OP_TEXT));
        assert!(
            frame.axis_tags.contains(&FontTag::WGHT.to_be_u32()),
            "bold on variable wght font must resolve wght=700 axis in WebFrame"
        );
        assert!(
            !frame.axis_tags.contains(&FontTag::SLNT.to_be_u32()),
            "UbuntuSans[wdth,wght] lacks slnt/ital axis so it must NOT inject slnt"
        );
        assert_eq!(
            frame.text_meta,
            vec![NO_INDEX, u32::from(thing_core::layout::SYNTH_ITALIC), NO_INDEX, 0],
            "missing italic axis must fall back to SYNTH_ITALIC in text_meta for lbl and 0 for TextInput"
        );
        // Verify underline 1px FillRect with 0x112233ff was emitted.
        assert!(
            (0..frame.op_kinds.len()).any(|i| {
                frame.op_kinds[i] == OP_FILL_RECT && frame.op_data[i * 8 + 1] == 0x112233ff
            }),
            "underline style flag must emit FillRect with text color"
        );

        // Reset store (reconnect) preserves debounce setting!
        host.reset_store();
        host.apply_ws_frame(&admit_bytes).unwrap();
        host.show_surface_key(&key).unwrap();
        let after_reset = host.frame(2000, 400.0, 200.0, 1.0).unwrap();
        let ti_idx = (0..after_reset.op_kinds.len())
            .find(|&i| after_reset.op_kinds[i] == OP_STROKE_RECT)
            .expect("expected TextInput OP_STROKE_RECT");
        let ti_f = ti_idx * 9;
        let ti_x = after_reset.op_floats[ti_f] + 4.0;
        let ti_y = after_reset.op_floats[ti_f + 1] + 4.0;
        host.push_pointer_down(ti_x, ti_y, BUTTON_PRIMARY, 0).unwrap();
        host.push_pointer_up(ti_x, ti_y, BUTTON_PRIMARY, 0).unwrap();
        host.push_text("b".into());
        let debounced = host.frame(2000, 400.0, 200.0, 1.0).unwrap();
        assert_eq!(debounced.outbound_spans.len(), 0);
        assert!(debounced.has_next_wake);
        assert_eq!(debounced.next_wake_ms, 2125);
        let fired = host.frame(2125, 400.0, 200.0, 1.0).unwrap();
        assert_eq!(fired.outbound_spans.len(), 2);
    }

    #[test]
    fn web_host_scroll_to_node_transforms_and_multiread_frame_bytes() {
        let mut host = WebHost::new("test-client", 0);
        let mut s_child = build::style();
        s_child.size = build::size2(build::px(80.0), build::px(240.0));
        s_child.grow = build::non_neg(0.0);
        let mut s_scroller = build::style();
        s_scroller.size = build::size2(build::px(100.0), build::px(80.0));
        s_scroller.grow = build::non_neg(0.0);
        s_scroller.overflow = thing_contract::Overflow::Scroll;
        let mut s_marker = build::style();
        s_marker.size = build::size2(build::px(20.0), build::px(20.0));
        s_marker.grow = build::non_neg(0.0);

        let doc = SurfaceDocument {
            provider_id: "ygg.dash".into(),
            label: Segment::try_new("web-h8c").unwrap(),
            version: Version::try_new(1).unwrap(),
            title: "H8c".into(),
            commands: vec![],
            root: Node::Box(BoxNode {
                common: build::common("root"),
                style: build::style(),
                paint: build::plain_paint(),
                role: Role::Region,
                children: vec![
                    Node::Box(BoxNode {
                        common: build::common("scroller"),
                        style: s_scroller,
                        paint: Paint {
                            background: Some(build::solid(ColorVal::Rgba(build::rgba_u8(20, 30, 40, 255)))),
                            ..build::plain_paint()
                        },
                        role: Role::Group,
                        children: vec![Node::Box(BoxNode {
                            common: build::common("inner"),
                            style: s_child,
                            paint: build::plain_paint(),
                            role: Role::Group,
                            children: vec![],
                            on_pointer: None,
                            on_wheel: None,
                            tooltip_node: None,
                        })],
                        on_pointer: None,
                        on_wheel: None,
                        tooltip_node: None,
                    }),
                    Node::Box(BoxNode {
                        common: build::common("marker"),
                        style: s_marker,
                        paint: Paint {
                            background: Some(build::solid(ColorVal::Rgba(build::rgba_u8(220, 50, 50, 255)))),
                            ..build::plain_paint()
                        },
                        role: Role::Group,
                        children: vec![],
                        on_pointer: None,
                        on_wheel: None,
                        tooltip_node: None,
                    }),
                ],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            shortcuts: vec![],
            styles: None,
        };
        let (key, payload) = wire::encode_surface(&doc).unwrap();
        let admit = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "ygg.dash".into(),
            schema_name: SurfaceDocument::SCHEMA_NAME.into(),
            record_key: key.clone(),
            stored_at: store::PINNED_CLOCK.into(),
            payload,
        })
        .unwrap();
        host.apply_ws_frame(&admit).unwrap();
        host.show_surface_key(&key).unwrap();

        let frame0 = host.frame(100, 300.0, 200.0, 1.0).unwrap();
        // Multi-read safety on WebFrame getters: calling bytes()/op_kinds() twice returns identical data.
        assert_eq!(frame0.bytes(), frame0.bytes());
        assert_eq!(frame0.op_kinds(), frame0.op_kinds());

        // scroll_to applies on next frame and rejects bad surface or NaN.
        assert!(host.scroll_to(&key, "scroller", 0.0, 50.0).unwrap());
        assert!(host.scroll_to(&key, "scroller", 0.0, f32::NAN).is_err());
        assert!(host.scroll_to("wrong.provider/x", "scroller", 0.0, 10.0).is_err());

        // set_node_transforms moves marker to (150, 90) and validates mismatched/unknown flags.
        assert!(host.set_node_transforms(&key, "marker", &[32], &[0.0, 0.0], &[0.0], &[1.0, 1.0], &[0.0], &[1]).is_err());
        assert!(host.set_node_transforms(&key, "marker", &[1], &[0.0], &[0.0], &[1.0, 1.0], &[0.0], &[1]).is_err());
        assert!(host.set_node_transforms(&key, "marker", &[TRANSFORM_HAS_ROTATION], &[0.0, 0.0], &[f32::NAN], &[1.0, 1.0], &[0.0], &[1]).is_err());
        assert!(host.set_node_transforms(&key, "marker", &[TRANSFORM_HAS_SCALE], &[0.0, 0.0], &[0.0], &[f32::INFINITY, 1.0], &[0.0], &[1]).is_err());
        host.set_node_transforms(
            &key,
            "marker",
            &[TRANSFORM_HAS_TRANSLATE | TRANSFORM_HAS_VISIBLE],
            &[150.0, 90.0],
            &[0.0],
            &[1.0, 1.0],
            &[0.0],
            &[1],
        )
        .unwrap();
        let frame1 = host.frame(200, 300.0, 200.0, 1.0).unwrap();
        let marker_rect = (0..frame1.op_kinds.len()).find_map(|i| {
            if frame1.op_kinds[i] == OP_FILL_RECT && frame1.op_data[i * 8 + 1] == 0xdc32_32ff {
                Some((frame1.op_floats[i * 9], frame1.op_floats[i * 9 + 1]))
            } else {
                None
            }
        });
        assert!(marker_rect.is_some());
        let (mx, my) = marker_rect.unwrap();
        assert!(mx >= 150.0 && my >= 90.0, "expected shifted marker, got ({mx}, {my})");

        // Rotation + scale emits OP_TRANSFORM_PUSH / OP_TRANSFORM_POP around marker and hits rotated coords.
        host.set_node_transforms(
            &key,
            "marker",
            &[TRANSFORM_HAS_ROTATION | TRANSFORM_HAS_SCALE],
            &[0.0, 0.0],
            &[std::f32::consts::FRAC_PI_4],
            &[2.0, 2.0],
            &[0.0],
            &[1],
        )
        .unwrap();
        let frame_rot = host.frame(250, 300.0, 200.0, 1.0).unwrap();
        assert!(frame_rot.op_kinds.contains(&OP_TRANSFORM_PUSH));
        assert!(frame_rot.op_kinds.contains(&OP_TRANSFORM_POP));

        // Hide via visible=0 -> marker omitted; clear_node_transforms restores it.
        host.set_node_transforms(&key, "marker", &[TRANSFORM_HAS_VISIBLE], &[0.0, 0.0], &[0.0], &[1.0, 1.0], &[0.0], &[0]).unwrap();
        let frame2 = host.frame(300, 300.0, 200.0, 1.0).unwrap();
        assert!(!(0..frame2.op_kinds.len()).any(|i| frame2.op_kinds[i] == OP_FILL_RECT && frame2.op_data[i * 8 + 1] == 0xdc32_32ff));

        host.clear_node_transforms(Some(&key), Some("marker")).unwrap();
        let frame3 = host.frame(400, 300.0, 200.0, 1.0).unwrap();
        assert!((0..frame3.op_kinds.len()).any(|i| frame3.op_kinds[i] == OP_FILL_RECT && frame3.op_data[i * 8 + 1] == 0xdc32_32ff));
    }

    #[test]
    fn register_face_variant_and_emoji_extractors_work() {
        let mut host = WebHost::new("renderer.web", 15_000);
        let font = ubuntu_sans();
        let base_id = host.register_face(font.clone(), 0).unwrap();
        assert_eq!(base_id, 0);
        assert!(host.register_face(font.clone(), 99).is_err());

        // Register a static variant on base_id
        let var_face = host
            .register_font_variant(base_id, true, true, font.clone(), 0)
            .unwrap();
        assert_eq!(var_face, 0);
        assert!(host.register_font_variant(999, true, false, font, 0).is_err());

        // Synthetic COLR v0 + CPAL font for color_glyph with 0xFFFF fg and axis support
        let be16 = |v: u16| v.to_be_bytes();
        let be32 = |v: u32| v.to_be_bytes();
        let build_sfnt = |tables: &[(&[u8; 4], Vec<u8>)]| -> Vec<u8> {
            let header_len = 12 + tables.len() * 16;
            let mut out = Vec::with_capacity(header_len);
            out.extend_from_slice(&be32(0x0001_0000));
            out.extend_from_slice(&be16(tables.len() as u16));
            out.extend_from_slice(&be16(0));
            out.extend_from_slice(&be16(0));
            out.extend_from_slice(&be16(0));
            let mut off = header_len;
            let mut padded = Vec::new();
            for (tag, data) in tables {
                let mut p = data.clone();
                while !p.len().is_multiple_of(4) {
                    p.push(0);
                }
                out.extend_from_slice(*tag);
                out.extend_from_slice(&be32(0));
                out.extend_from_slice(&be32(off as u32));
                out.extend_from_slice(&be32(data.len() as u32));
                off += p.len();
                padded.extend_from_slice(&p);
            }
            out.extend_from_slice(&padded);
            out
        };
        let mut head = vec![0u8; 54];
        head[0..4].copy_from_slice(&be32(0x0001_0000));
        head[18..20].copy_from_slice(&be16(1000));
        let mut maxp = Vec::new();
        maxp.extend_from_slice(&be32(0x0000_5000));
        maxp.extend_from_slice(&be16(2));
        let mut hhea = vec![0u8; 36];
        hhea[0..4].copy_from_slice(&be32(0x0001_0000));
        hhea[34..36].copy_from_slice(&be16(2));
        let hmtx = vec![0u8; 8];
        let mut g1 = Vec::new();
        g1.extend_from_slice(&1i16.to_be_bytes());
        g1.extend_from_slice(&0i16.to_be_bytes());
        g1.extend_from_slice(&0i16.to_be_bytes());
        g1.extend_from_slice(&100i16.to_be_bytes());
        g1.extend_from_slice(&100i16.to_be_bytes());
        g1.extend_from_slice(&be16(2));
        g1.extend_from_slice(&be16(0));
        g1.extend_from_slice(&[0x37, 0x37, 0x37, 0, 100, 0, 0, 0, 100]);
        if !g1.len().is_multiple_of(2) {
            g1.push(0);
        }
        let mut loca = Vec::new();
        loca.extend_from_slice(&be16(0));
        loca.extend_from_slice(&be16(0));
        loca.extend_from_slice(&be16((g1.len() / 2) as u16));
        let mut colr = Vec::new();
        colr.extend_from_slice(&be16(0));
        colr.extend_from_slice(&be16(1));
        colr.extend_from_slice(&be32(14));
        colr.extend_from_slice(&be32(20));
        colr.extend_from_slice(&be16(1));
        colr.extend_from_slice(&be16(1));
        colr.extend_from_slice(&be16(0));
        colr.extend_from_slice(&be16(1));
        colr.extend_from_slice(&be16(1));
        colr.extend_from_slice(&be16(0xFFFF));
        let mut cpal = Vec::new();
        cpal.extend_from_slice(&be16(0));
        cpal.extend_from_slice(&be16(1));
        cpal.extend_from_slice(&be16(1));
        cpal.extend_from_slice(&be16(1));
        cpal.extend_from_slice(&be32(14));
        cpal.extend_from_slice(&be16(0));
        cpal.extend_from_slice(&[0, 0, 0, 255]);
        let colr_font = build_sfnt(&[
            (b"COLR", colr),
            (b"CPAL", cpal),
            (b"glyf", g1),
            (b"head", head),
            (b"hhea", hhea),
            (b"hmtx", hmtx),
            (b"loca", loca),
            (b"maxp", maxp),
        ]);
        let colr_fid = host.register_face(colr_font, 0).unwrap();
        let colr_glyph = host
            .color_glyph(colr_fid, 1, 0, 0x1122_3344, &[], &[])
            .unwrap()
            .expect("expected WebColorGlyph");
        assert_eq!(colr_glyph.upem(), 1000);
        assert_eq!(colr_glyph.cmd_kinds(), vec![COLR_CMD_FILL_GLYPH]);
        assert_eq!(colr_glyph.brush_data()[0], 0x1122_3344);
        assert!(host.bitmap_glyph(colr_fid, 1, 32.0).is_none());
    }

    #[test]
    fn clear_focus_and_wants_wheel_delta_expose_core_helpers() {
        let mut host = WebHost::new("renderer.web", 15_000);
        let mut s_child = build::style();
        s_child.size = build::size2(build::px(80.0), build::px(200.0));
        s_child.grow = build::non_neg(0.0);
        let mut s_scroller = build::style();
        s_scroller.margin = build::edges(build::px(0.0));
        s_scroller.padding = build::edges(build::px(0.0));
        s_scroller.size = build::size2(build::px(100.0), build::px(60.0));
        s_scroller.grow = build::non_neg(0.0);
        s_scroller.overflow = thing_contract::Overflow::Scroll;
        let mut s_root = build::style();
        s_root.margin = build::edges(build::px(0.0));
        s_root.padding = build::edges(build::px(0.0));
        s_root.size = build::size2(build::px(300.0), build::px(200.0));

        let ti = Node::TextInput(thing_contract::TextInputNode {
            common: build::common("ti"),
            input_kind: thing_contract::InputKind::Text,
            placeholder: build::lit_text(""),
            initial: build::lit_text("abc"),
            multiline: false,
            submit: build::command("sub"),
            on_change: None,
            enabled: None,
            read_only: None,
            max_length: None,
        });
        let doc = SurfaceDocument {
            provider_id: "ygg.dash".into(),
            label: Segment::try_new("web-h9b").unwrap(),
            version: Version::try_new(1).unwrap(),
            title: "H9b".into(),
            commands: vec![CommandDecl {
                id: "sub".into(),
                payload_schema: EMPTY_PAYLOAD_SCHEMA.into(),
                captures: vec![build::nid("ti")],
                confirm: None,
            }],
            root: Node::Box(BoxNode {
                common: build::common("root"),
                style: s_root,
                paint: build::plain_paint(),
                role: Role::Region,
                children: vec![
                    Node::Box(BoxNode {
                        common: build::common("scroller"),
                        style: s_scroller,
                        paint: build::plain_paint(),
                        role: Role::Group,
                        children: vec![Node::Box(BoxNode {
                            common: build::common("inner"),
                            style: s_child,
                            paint: build::plain_paint(),
                            role: Role::Group,
                            children: vec![],
                            on_pointer: None,
                            on_wheel: None,
                            tooltip_node: None,
                        })],
                        on_pointer: None,
                        on_wheel: None,
                        tooltip_node: None,
                    }),
                    ti,
                ],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            shortcuts: vec![],
            styles: None,
        };
        let (key, payload) = wire::encode_surface(&doc).unwrap();
        let admit = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "ygg.dash".into(),
            schema_name: SurfaceDocument::SCHEMA_NAME.into(),
            record_key: key.clone(),
            stored_at: store::PINNED_CLOCK.into(),
            payload,
        })
        .unwrap();
        host.apply_ws_frame(&admit).unwrap();
        host.show_surface_key(&key).unwrap();

        let f0 = host.frame(100, 300.0, 200.0, 1.0).unwrap();
        let ti_idx = (0..f0.op_kinds.len())
            .find(|&i| f0.op_kinds[i] == OP_STROKE_RECT)
            .unwrap();
        let ti_x = f0.op_floats[ti_idx * 9] + 4.0;
        let ti_y = f0.op_floats[ti_idx * 9 + 1] + 4.0;

        // Focus TextInput, then clear_focus() drops wants_keyboard & IME immediately on next frame.
        host.push_pointer_down(ti_x, ti_y, BUTTON_PRIMARY, 0).unwrap();
        host.push_pointer_up(ti_x, ti_y, BUTTON_PRIMARY, 0).unwrap();
        let f1 = host.frame(200, 300.0, 200.0, 1.0).unwrap();
        assert!(f1.wants_keyboard());
        assert!(f1.ime_active());

        host.clear_focus();
        let f2 = host.frame(300, 300.0, 200.0, 1.0).unwrap();
        assert!(!f2.wants_keyboard());
        assert!(!f2.ime_active());

        // Scroller at top: dy < 0 -> false; dy > 0 -> true.
        assert!(!host.wants_wheel_delta(10.0, 10.0, 0.0, -10.0));
        assert!(host.wants_wheel_delta(10.0, 10.0, 0.0, 10.0));
        assert!(!host.wants_wheel_delta(f32::NAN, 10.0, 0.0, 10.0));

        // Synchronous host_hints_at reflects pending PointerDown on TextInput BEFORE frame() runs!
        assert!(!host.host_hints_at(ti_x, ti_y).unwrap().wants_keyboard());
        host.push_pointer_down(ti_x, ti_y, BUTTON_PRIMARY, 0).unwrap();
        assert!(
            host.host_hints_at(ti_x, ti_y).unwrap().wants_keyboard(),
            "host_hints_at must reflect pending TextInput focus without 1-frame rAF lag"
        );
        let _ = host.frame(400, 300.0, 200.0, 1.0).unwrap();
        host.push_text("draft".into());
        let f_draft = host.frame(416, 300.0, 200.0, 1.0).unwrap();
        assert_eq!(f_draft.ime_text(), "draftabc");

        // reset_drafts clears typed draft back to initial while keeping focus & surface.
        host.reset_drafts();
        let f_cleared = host.frame(432, 300.0, 200.0, 1.0).unwrap();
        assert!(f_cleared.ime_active());
        assert_eq!(f_cleared.ime_text(), "abc");

        // would_start_pointer_press rejects TextInput (control) and non-finite coords,
        // and reports true only over on_pointer targets.
        assert!(!host.would_start_pointer_press(ti_x, ti_y, BUTTON_PRIMARY as u8, false));
        assert!(!host.would_start_pointer_press(f32::NAN, ti_y, BUTTON_PRIMARY as u8, false));
        assert!(!host.would_start_pointer_press(ti_x, ti_y, 99, false));
    }

    #[test]
    fn fail_disconnected_invocation_unlocks_disabled_button_on_next_frame() {
        let mut host = WebHost::new("renderer.web", 15_000);
        host.register_font(ubuntu_sans(), 400.0, 100.0, 0.0).unwrap();

        let doc = simple_surface("ygg.dash", "disc");
        let (key, payload) = wire::encode_surface(&doc).unwrap();
        let f_admit = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "ygg.dash".into(),
            schema_name: SurfaceDocument::SCHEMA_NAME.into(),
            record_key: key.clone(),
            stored_at: store::PINNED_CLOCK.into(),
            payload,
        })
        .unwrap();
        host.apply_ws_frame(&f_admit).unwrap();
        host.show_surface_key(&key).unwrap();

        let frame1 = host.frame(1_767_225_600_000, 400.0, 200.0, 1.0).unwrap();
        assert!(frame1.ops_len() > 0);

        // Click button at (10, 10): mints invocation and locks button as :disabled while in-flight.
        host.push_pointer_down(10.0, 10.0, BUTTON_PRIMARY, 0).unwrap();
        host.push_pointer_up(10.0, 10.0, BUTTON_PRIMARY, 0).unwrap();
        let frame2 = host.frame(1_767_225_600_050, 400.0, 200.0, 1.0).unwrap();
        let out_spans = frame2.outbound_spans();
        assert_eq!(out_spans.len(), 2, "expected 1 outbound 0x10 invocation frame");
        let raw_bytes = frame2.bytes();
        let ws_out = &raw_bytes[out_spans[0] as usize..(out_spans[0] + out_spans[1]) as usize];

        // While invocation is in-flight, clicking again must NOT emit another invocation (:disabled).
        host.push_pointer_down(10.0, 10.0, BUTTON_PRIMARY, 0).unwrap();
        host.push_pointer_up(10.0, 10.0, BUTTON_PRIMARY, 0).unwrap();
        let frame3 = host.frame(1_767_225_600_100, 400.0, 200.0, 1.0).unwrap();
        assert!(
            frame3.outbound_spans().is_empty(),
            "button must remain :disabled while invocation is in-flight"
        );

        // Fail the disconnected invocation immediately and step one frame (before 15s timeout).
        assert!(
            host.fail_disconnected_invocation(ws_out, "disconnected")
                .unwrap()
        );
        let _frame4 = host.frame(1_767_225_600_150, 400.0, 200.0, 1.0).unwrap();

        // Button is unlocked on frame4 -> clicking immediately on the next tick mints a new invocation.
        host.push_pointer_down(10.0, 10.0, BUTTON_PRIMARY, 0).unwrap();
        host.push_pointer_up(10.0, 10.0, BUTTON_PRIMARY, 0).unwrap();
        let frame5 = host.frame(1_767_225_600_200, 400.0, 200.0, 1.0).unwrap();
        assert_eq!(
            frame5.outbound_spans().len(),
            2,
            "button :disabled must unlock on the very next frame after fail_disconnected_invocation"
        );

        // Also accept raw MessagePack CommandInvocation bytes (not wrapped in 0x10 WS frame).
        let raw_bytes5 = frame5.bytes();
        let spans5 = frame5.outbound_spans();
        let ws_out5 = &raw_bytes5[spans5[0] as usize..(spans5[0] + spans5[1]) as usize];
        let raw_inv_payload = match ws::decode(ws_out5).unwrap() {
            ws::Frame::CommandInvocation { payload, .. } => payload,
            other => panic!("unexpected frame {other:?}"),
        };
        assert!(
            host.fail_disconnected_invocation(&raw_inv_payload, "disconnected")
                .unwrap()
        );
        let _frame6 = host.frame(1_767_225_600_250, 400.0, 200.0, 1.0).unwrap();
        host.push_pointer_down(10.0, 10.0, BUTTON_PRIMARY, 0).unwrap();
        host.push_pointer_up(10.0, 10.0, BUTTON_PRIMARY, 0).unwrap();
        let frame7 = host.frame(1_767_225_600_300, 400.0, 200.0, 1.0).unwrap();
        assert_eq!(frame7.outbound_spans().len(), 2);

        // Empty / invalid bytes fail cleanly.
        assert!(host.fail_disconnected_invocation(&[], "disconnected").is_err());
        assert!(host.fail_disconnected_invocation(&[0xff, 0x00], "disconnected").is_err());
    }

    #[test]
    fn stroke_cache_reuses_hits_and_evicts_fifo_past_512() {
        let mut host = WebHost::new("renderer.web", 15_000);
        host.register_font(ubuntu_sans(), 400.0, 100.0, 0.0).unwrap();

        let styled_path = build::path_node(
            "stroked-circle",
            40.0,
            40.0,
            vec![ContractPathOp::Circle(PathCircle {
                cx: build::fin(20.0),
                cy: build::fin(20.0),
                r: build::non_neg(12.0),
                stroke_width: None,
            })],
            None,
            None,
            Some(thing_contract::StrokeStyle {
                width: build::non_neg(2.0),
                cap: thing_contract::StrokeCap::Round,
                join: thing_contract::StrokeJoin::Round,
                miter_limit: build::fin(4.0),
            }),
            Some(build::solid(ColorVal::Rgba(build::rgba_u8(56, 189, 248, 255)))),
            None,
        );
        let doc = SurfaceDocument {
            provider_id: String::from("ygg.dash"),
            label: Segment::try_new("stroke-cache").unwrap(),
            version: Version::try_new(1).unwrap(),
            title: "StrokeCache".into(),
            commands: vec![],
            root: styled_path,
            shortcuts: vec![],
            styles: None,
        };
        let (key, payload) = wire::encode_surface(&doc).unwrap();
        let f_admit = ws::encode(&ws::Frame::AdmitContract {
            provider_id: "ygg.dash".into(),
            schema_name: SurfaceDocument::SCHEMA_NAME.into(),
            record_key: key.clone(),
            stored_at: store::PINNED_CLOCK.into(),
            payload,
        })
        .unwrap();
        host.apply_ws_frame(&f_admit).unwrap();
        host.show_surface_key(&key).unwrap();

        let f1 = host.frame(1_767_225_600_000, 200.0, 200.0, 1.0).unwrap();
        assert_eq!(host.stroke_cache.misses, 1);
        assert_eq!(host.stroke_cache.hits, 0);
        assert_eq!(host.stroke_cache.len, 1);

        let f2 = host.frame(1_767_225_600_016, 200.0, 200.0, 1.0).unwrap();
        assert_eq!(host.stroke_cache.misses, 1);
        assert_eq!(host.stroke_cache.hits, 1);
        assert_eq!(host.stroke_cache.len, 1);
        assert_eq!(f1.path_kinds(), f2.path_kinds());
        assert_eq!(f1.path_floats(), f2.path_floats());

        host.reset_store();
        assert_eq!(host.stroke_cache.len, 0);

        // Bounded FIFO eviction past MAX_STROKE_CACHE_ENTRIES (512).
        let style = thing_core::render::StrokeStyle {
            width: 2.0,
            cap: StrokeCap::Round,
            join: StrokeJoin::Round,
            miter_limit: 4.0,
        };
        let mut cache = StrokeCache::default();
        for i in 0..(MAX_STROKE_CACHE_ENTRIES + 8) {
            let ops = [PathOp::Circle {
                cx: 20.0,
                cy: 20.0,
                r: 1.0 + i as f32,
                stroke_width: None,
            }];
            let expanded = cache.get_or_expand(&ops, style);
            assert!(!expanded.is_empty());
        }
        assert_eq!(cache.len, MAX_STROKE_CACHE_ENTRIES);
        assert_eq!(cache.misses, MAX_STROKE_CACHE_ENTRIES + 8);
        assert_eq!(cache.hits, 0);

        // Newest entry (519) hits; evicted oldest entry (0) misses.
        let newest = [PathOp::Circle {
            cx: 20.0,
            cy: 20.0,
            r: 1.0 + (MAX_STROKE_CACHE_ENTRIES + 7) as f32,
            stroke_width: None,
        }];
        let _ = cache.get_or_expand(&newest, style);
        assert_eq!(cache.hits, 1);

        let oldest = [PathOp::Circle { cx: 20.0, cy: 20.0, r: 1.0, stroke_width: None }];
        let _ = cache.get_or_expand(&oldest, style);
        assert_eq!(cache.misses, MAX_STROKE_CACHE_ENTRIES + 9);
        assert_eq!(cache.len, MAX_STROKE_CACHE_ENTRIES);
    }
}
