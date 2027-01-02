//! Thin C99 FFI host over `thing-core`, `thing-state`, `thing-contract`, and `thing-hbgpu`.
//! Every `ThingHost` is isolated and `Send` with zero process-global mutable state.

use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::slice;

use cultcache_rs::{SchemaCatalogMember, check_payload_depth};
use thing_contract::{Channel, Rgba};
use thing_core::command::{HostEffect, Resume};
use thing_core::diagnostic::Code;
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton, WheelUnit};
use thing_core::layout::{FontId, Rect};
use thing_core::port::{Address, IdSource, Record};
use thing_core::render::{Affine2D, CornerRadii, DropShadow, RenderIr};
use thing_core::theme::{TextStyle, Theme};
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, NodeTransformOverride, Ports};
use thing_hbgpu::{
    AtlasConfig, AtlasError, AtlasLayout, AtlasTexelFormat, CompileError, FaceId,
    FontAxis, FontError, FontFallbackChain, FontFeature, FontTag, GpuBatchKind, GpuFrame,
    GpuFrameCompiler, HbGpuAtlas, HbGpuEncoder, HbGpuMeasure, QuantizedAxes, ShaderKind,
    ShaderLang, ShaderStage, harfbuzz_version, packed as hbgpu_packed, shader_source,
};
use thing_state::{RecordStore, StateAdmitError, is_contract};

pub const THING_FFI_ABI_VERSION: u32 = 7;

pub const THING_OK: i32 = 0;
pub const THING_ERR_NULL: i32 = -1;
pub const THING_ERR_INVALID_ARG: i32 = -2;
pub const THING_ERR_INVALID_UTF8: i32 = -3;
pub const THING_ERR_INVALID_FONT: i32 = -4;
pub const THING_ERR_CODEC: i32 = -5;
pub const THING_ERR_PANIC: i32 = -6;
pub const THING_ERR_INTERNAL: i32 = -7;
pub const THING_ERR_COMPILE: i32 = -8;
pub const THING_ERR_NO_FRAME: i32 = -9;

pub const THING_SHADER_STAGE_VERTEX: u32 = 0;
pub const THING_SHADER_STAGE_FRAGMENT: u32 = 1;

pub const THING_SHADER_KIND_SHARED: u32 = 0;
pub const THING_SHADER_KIND_DRAW: u32 = 1;
pub const THING_SHADER_KIND_PAINT: u32 = 2;

pub const THING_SHADER_LANG_GLSL: u32 = 0;
pub const THING_SHADER_LANG_HLSL: u32 = 1;
pub const THING_SHADER_LANG_MSL: u32 = 2;
pub const THING_SHADER_LANG_WGSL: u32 = 3;

pub const THING_UI_SHADER_ALL: u32 = 0;
pub const THING_UI_SHADER_VS_RECT: u32 = 1;
pub const THING_UI_SHADER_FS_RECT: u32 = 2;
pub const THING_UI_SHADER_VS_HBGPU: u32 = 3;
pub const THING_UI_SHADER_FS_HBGPU_DRAW: u32 = 4;
pub const THING_UI_SHADER_FS_HBGPU_PAINT: u32 = 5;
pub const THING_UI_SHADER_VS_IMAGE: u32 = 6;
pub const THING_UI_SHADER_FS_IMAGE: u32 = 7;

const UI_SHADER_WGSL: &str = include_str!(concat!(env!("OUT_DIR"), "/ui_shader.wgsl"));
const UI_SHADER_HLSL: &str = include_str!(concat!(env!("OUT_DIR"), "/ui_shader.hlsl"));
const UI_SHADER_MSL: &str = include_str!(concat!(env!("OUT_DIR"), "/ui_shader.msl"));
const UI_GLSL_VS_RECT: &str = include_str!(concat!(env!("OUT_DIR"), "/ui_vs_rect.glsl"));
const UI_GLSL_FS_RECT: &str = include_str!(concat!(env!("OUT_DIR"), "/ui_fs_rect.glsl"));
const UI_GLSL_VS_HBGPU: &str = include_str!(concat!(env!("OUT_DIR"), "/ui_vs_hbgpu.glsl"));
const UI_GLSL_FS_HBGPU_DRAW: &str = include_str!(concat!(env!("OUT_DIR"), "/ui_fs_hbgpu_draw.glsl"));
const UI_GLSL_FS_HBGPU_PAINT: &str = include_str!(concat!(env!("OUT_DIR"), "/ui_fs_hbgpu_paint.glsl"));
const UI_GLSL_VS_IMAGE: &str = include_str!(concat!(env!("OUT_DIR"), "/ui_vs_image.glsl"));
const UI_GLSL_FS_IMAGE: &str = include_str!(concat!(env!("OUT_DIR"), "/ui_fs_image.glsl"));

pub const THING_ATLAS_LAYOUT_LINEAR: u32 = 0;
pub const THING_ATLAS_LAYOUT_TEX2D: u32 = 1;

pub const THING_ATLAS_FORMAT_RGBA16I: u32 = 0;
pub const THING_ATLAS_FORMAT_RGBA32I: u32 = 1;

pub const THING_BATCH_SOLID_RECT: u32 = 0;
pub const THING_BATCH_GRADIENT_RECT: u32 = 1;
pub const THING_BATCH_HBGPU_DRAW: u32 = 2;
pub const THING_BATCH_HBGPU_PAINT: u32 = 3;
pub const THING_BATCH_IMAGE: u32 = 4;
pub const THING_BATCH_EMBED: u32 = 5;
pub const THING_BATCH_BITMAP_GLYPH: u32 = 6;

pub const THING_GPU_INSTANCE_FLAG_SHADOW: u32 = 1 << 0;
pub const THING_GPU_INSTANCE_FLAG_RADIAL_GRADIENT: u32 = 1 << 1;
pub const THING_GPU_INSTANCE_FLAG_FAUX_BOLD: u32 = 1 << 2;

pub const THING_TRANSFORM_HAS_TRANSLATE: u32 = 1 << 0;
pub const THING_TRANSFORM_HAS_Z_ORDER: u32 = 1 << 1;
pub const THING_TRANSFORM_HAS_VISIBLE: u32 = 1 << 2;
pub const THING_TRANSFORM_HAS_ROTATION: u32 = 1 << 3;
pub const THING_TRANSFORM_HAS_SCALE: u32 = 1 << 4;

pub const THING_COMPILE_ERR_NONE: u32 = 0;
pub const THING_COMPILE_ERR_INVALID_IR: u32 = 1;
/// Reserved/unused in ABI v3 (stroked paths now lower via `expand_stroke`; numbering preserved).
pub const THING_COMPILE_ERR_UNSUPPORTED_STROKED: u32 = 2;
/// Reserved/unused in ABI v3 (Cells text mode removed; numbering preserved).
pub const THING_COMPILE_ERR_UNSUPPORTED_CELLS: u32 = 3;
pub const THING_COMPILE_ERR_UNKNOWN_FONT: u32 = 4;
pub const THING_COMPILE_ERR_INVALID_GEOMETRY: u32 = 5;
pub const THING_COMPILE_ERR_FONT: u32 = 6;
pub const THING_COMPILE_ERR_ATLAS_CONFIG: u32 = 7;
pub const THING_COMPILE_ERR_FRAME_NOT_STARTED: u32 = 8;
pub const THING_COMPILE_ERR_COMPLETED_AHEAD: u32 = 9;
pub const THING_COMPILE_ERR_NON_MONOTONIC_FRAME: u32 = 10;
pub const THING_COMPILE_ERR_NON_MONOTONIC_DONE: u32 = 11;
pub const THING_COMPILE_ERR_RESET_PENDING: u32 = 12;
pub const THING_COMPILE_ERR_PERSISTENT_FULL: u32 = 13;
pub const THING_COMPILE_ERR_DYNAMIC_RING_FULL: u32 = 14;
pub const THING_COMPILE_ERR_BLOB_TOO_LARGE: u32 = 15;
pub const THING_COMPILE_ERR_OUT_OF_BOUNDS: u32 = 16;
pub const THING_COMPILE_ERR_ENCODE: u32 = 17;

pub const THING_EFFECT_OPEN_SURFACE: u32 = 0;
pub const THING_EFFECT_OPEN_EXTERNAL: u32 = 1;

pub const THING_CURSOR_DEFAULT: u32 = 0;
pub const THING_CURSOR_POINTER: u32 = 1;
pub const THING_CURSOR_TEXT: u32 = 2;
pub const THING_CURSOR_EW_RESIZE: u32 = 3;
pub const THING_CURSOR_NS_RESIZE: u32 = 4;
pub const THING_CURSOR_GRAB: u32 = 5;
pub const THING_CURSOR_GRABBING: u32 = 6;
pub const THING_CURSOR_MOVE: u32 = 7;
pub const THING_CURSOR_NOT_ALLOWED: u32 = 8;
pub const THING_CURSOR_CROSSHAIR: u32 = 9;
pub const THING_CURSOR_NESW_RESIZE: u32 = 10;
pub const THING_CURSOR_NWSE_RESIZE: u32 = 11;

pub const THING_INPUT_KEY: u32 = 0;
pub const THING_INPUT_TEXT: u32 = 1;
pub const THING_INPUT_COMPOSE: u32 = 2;
pub const THING_INPUT_POINTER_DOWN: u32 = 3;
pub const THING_INPUT_POINTER_MOVE: u32 = 4;
pub const THING_INPUT_POINTER_UP: u32 = 5;
pub const THING_INPUT_POINTER_CANCEL: u32 = 6;
pub const THING_INPUT_WHEEL: u32 = 7;
pub const THING_INPUT_FOCUS: u32 = 8;
pub const THING_INPUT_CURSOR_LEFT: u32 = 9;

pub const THING_MOD_SHIFT: u32 = 1;
pub const THING_MOD_CTRL: u32 = 2;
pub const THING_MOD_ALT: u32 = 4;
pub const THING_MOD_META: u32 = 8;

pub const THING_BUTTON_PRIMARY: u32 = 0;
pub const THING_BUTTON_SECONDARY: u32 = 1;
pub const THING_BUTTON_MIDDLE: u32 = 2;

pub const THING_BUTTON_MASK_PRIMARY: u32 = 1;
pub const THING_BUTTON_MASK_SECONDARY: u32 = 2;
pub const THING_BUTTON_MASK_MIDDLE: u32 = 4;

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
    pub buttons: u32,
    pub _pad: u32,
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
            buttons: 0,
            _pad: 0,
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
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThingFontAxis {
    pub tag: u32,
    pub value: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThingFontFeature {
    pub tag: u32,
    pub value: u32,
    pub start: u32,
    pub end: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThingFallbackFont {
    pub axes_ptr: *const ThingFontAxis,
    pub face_id: u32,
    pub inherit_axes: u32,
    pub axes_len: u32,
    pub _pad: u32,
}

impl Default for ThingFallbackFont {
    fn default() -> Self {
        Self {
            axes_ptr: ptr::null(),
            face_id: 0,
            inherit_axes: 0,
            axes_len: 0,
            _pad: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThingDropShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur_px: f32,
    pub color: ThingRgba,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThingThemeStyle {
    pub name_ptr: *const u8,
    pub axes_ptr: *const ThingFontAxis,
    pub features_ptr: *const ThingFontFeature,
    pub name_len: u32,
    pub color: ThingRgba,
    pub has_font: u32,
    pub font_id: u32,
    pub size: f32,
    pub bold: u32,
    pub italic: u32,
    pub underline: u32,
    pub axes_len: u32,
    pub features_len: u32,
    pub has_palette: u32,
    pub palette: u32,
    pub has_shadow: u32,
    pub shadow: ThingDropShadow,
    pub _pad: u32,
}

impl Default for ThingThemeStyle {
    fn default() -> Self {
        Self {
            name_ptr: ptr::null(),
            axes_ptr: ptr::null(),
            features_ptr: ptr::null(),
            name_len: 0,
            color: ThingRgba::default(),
            has_font: 0,
            font_id: 0,
            size: 0.0,
            bold: 0,
            italic: 0,
            underline: 0,
            axes_len: 0,
            features_len: 0,
            has_palette: 0,
            palette: 0,
            has_shadow: 0,
            shadow: ThingDropShadow::default(),
            _pad: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThingStateMember {
    pub name_ptr: *const u8,
    pub type_name_ptr: *const u8,
    pub target_schema_ptr: *const u8,
    pub index_alias_ptr: *const u8,
    pub name_len: u32,
    pub type_name_len: u32,
    pub target_schema_len: u32,
    pub index_alias_len: u32,
    pub slot: u32,
    pub is_reference: u32,
    pub is_many: u32,
    pub is_name: u32,
}

impl Default for ThingStateMember {
    fn default() -> Self {
        Self {
            name_ptr: ptr::null(),
            type_name_ptr: ptr::null(),
            target_schema_ptr: ptr::null(),
            index_alias_ptr: ptr::null(),
            name_len: 0,
            type_name_len: 0,
            target_schema_len: 0,
            index_alias_len: 0,
            slot: 0,
            is_reference: 0,
            is_many: 0,
            is_name: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThingNodeTransform {
    pub node_id_ptr: *const u8,
    pub node_id_len: u32,
    pub flags: u32,
    pub tx: f32,
    pub ty: f32,
    pub z_order: f64,
    pub visible: u8,
    pub _pad0: [u8; 3],
    pub rotation_rad: f32,
    pub scale_x: f32,
    pub scale_y: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThingStrSlice {
    pub ptr: *const u8,
    pub len: u32,
    pub _pad: u32,
}

impl Default for ThingStrSlice {
    fn default() -> Self {
        Self { ptr: ptr::null(), len: 0, _pad: 0 }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThingAtlasConfig {
    pub total_texels: u32,
    pub persistent_texels: u32,
    pub reset_watermark_texels: u32,
    pub layout: u32,
    pub tex2d_width: u32,
    pub texel_format: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThingHostConfig {
    pub client_ptr: *const u8,
    pub client_len: u32,
    pub timeout_ms: u32,
    pub atlas: ThingAtlasConfig,
    pub text_change_debounce_ms: u32,
    pub stream_timeout_ms: u32,
}

impl Default for ThingHostConfig {
    fn default() -> Self {
        Self {
            client_ptr: ptr::null(),
            client_len: 0,
            timeout_ms: 0,
            atlas: ThingAtlasConfig::default(),
            text_change_debounce_ms: 0,
            stream_timeout_ms: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThingRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThingRadii {
    pub tl: f32,
    pub tr: f32,
    pub br: f32,
    pub bl: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThingAffine2D {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub tx: f32,
    pub ty: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThingGpuGlobals {
    pub logical_viewport: [f32; 2],
    pub phys_viewport: [f32; 2],
    pub dpr: f32,
    pub is_srgb: u32,
    pub _pad0: u32,
    pub _pad1: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThingGpuStop {
    pub color: [f32; 4],
    pub offset: f32,
    pub _pad: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThingGpuImage {
    pub uri: ThingSpan,
    pub alt: ThingSpan,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThingGpuEmbed {
    pub slot_kind: ThingSpan,
    pub slot_id: ThingSpan,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThingGpuClipRect {
    pub rect: ThingRect,
    pub radii: ThingRadii,
    pub inv_transform: ThingAffine2D,
    pub parent: i32,
    pub _pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThingGpuBatch {
    pub atlas_epoch: u64,
    pub scissor: ThingRect,
    pub kind: u32,
    pub start: u32,
    pub count: u32,
    pub has_scissor: u32,
    pub has_clip: u32,
    pub clip_id: u32,
}

/// 128 bytes, align 4 — byte-identical to `GpuInstanceData` in `hbgpu.wgsl`.
/// HLSL binds `ByteAddressBuffer` (Unity `GraphicsBuffer.Target.Raw`), NOT `StructuredBuffer` and
/// NOT `cbuffer`; GLSL/MSL/WGSL bind storage buffer (`readonly buffer` / `device const` / `var<storage, read>`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThingGpuInstance {
    pub bounds: [f32; 4],
    pub radii: [f32; 4],
    pub transform: ThingAffine2D,
    pub opacity: f32,
    pub stroke_width: f32,
    pub color: [f32; 4],
    pub gradient: [f32; 4],
    pub shadow_blur_px: f32,
    pub atlas_offset: u32,
    pub flags: u32,
    pub data_offset: u32,
    pub data_len: u32,
    pub clip_id: i32,
    pub _pad0: u32,
    pub _pad1: u32,
}

const _: () = {
    assert!(std::mem::size_of::<ThingGpuGlobals>() == std::mem::size_of::<hbgpu_packed::GpuGlobals>());
    assert!(std::mem::size_of::<ThingGpuClipRect>() == std::mem::size_of::<hbgpu_packed::GpuClipEntry>());
    assert!(std::mem::size_of::<ThingGpuInstance>() == std::mem::size_of::<hbgpu_packed::GpuInstanceData>());
    assert!(std::mem::size_of::<ThingGpuStop>() == std::mem::size_of::<hbgpu_packed::GpuStopData>());
};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThingAtlasChunk {
    pub dst_texel_offset: u32,
    pub texel_len: u32,
    pub byte_offset: u32,
    pub byte_len: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThingAtlasDelta {
    pub chunks_ptr: *const ThingAtlasChunk,
    pub staging_bytes_ptr: *const u8,
    pub epoch: u64,
    pub frame_id: u64,
    pub chunks_len: u32,
    pub staging_bytes_len: u32,
    pub full_reset: u32,
    pub texel_format: u32,
}

impl Default for ThingAtlasDelta {
    fn default() -> Self {
        Self {
            chunks_ptr: ptr::null(),
            staging_bytes_ptr: ptr::null(),
            epoch: 0,
            frame_id: 0,
            chunks_len: 0,
            staging_bytes_len: 0,
            full_reset: 0,
            texel_format: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThingBitmapGlyphUpload {
    pub bitmap_id: u32,
    pub width: u32,
    pub height: u32,
    pub byte_offset: u32,
    pub byte_len: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThingGpuFrameView {
    pub batches_ptr: *const ThingGpuBatch,
    pub instances_ptr: *const ThingGpuInstance,
    pub clips_ptr: *const ThingGpuClipRect,
    pub stops_ptr: *const ThingGpuStop,
    pub strings_ptr: *const u8,
    pub images_ptr: *const ThingGpuImage,
    pub embeds_ptr: *const ThingGpuEmbed,
    pub bitmap_uploads_ptr: *const ThingBitmapGlyphUpload,
    pub bitmap_staging_ptr: *const u8,
    pub atlas_epoch: u64,
    pub atlas_layout: u32,
    pub atlas_tex2d_width: u32,
    pub batches_len: u32,
    pub instances_len: u32,
    pub clips_len: u32,
    pub stops_len: u32,
    pub strings_len: u32,
    pub images_len: u32,
    pub embeds_len: u32,
    pub bitmap_uploads_len: u32,
    pub bitmap_staging_len: u32,
    pub _pad: u32,
    pub atlas_delta: ThingAtlasDelta,
}

impl Default for ThingGpuFrameView {
    fn default() -> Self {
        Self {
            batches_ptr: ptr::null(),
            instances_ptr: ptr::null(),
            clips_ptr: ptr::null(),
            stops_ptr: ptr::null(),
            strings_ptr: ptr::null(),
            images_ptr: ptr::null(),
            embeds_ptr: ptr::null(),
            bitmap_uploads_ptr: ptr::null(),
            bitmap_staging_ptr: ptr::null(),
            atlas_epoch: 0,
            atlas_layout: 0,
            atlas_tex2d_width: 0,
            batches_len: 0,
            instances_len: 0,
            clips_len: 0,
            stops_len: 0,
            strings_len: 0,
            images_len: 0,
            embeds_len: 0,
            bitmap_uploads_len: 0,
            bitmap_staging_len: 0,
            _pad: 0,
            atlas_delta: ThingAtlasDelta::default(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThingCompileError {
    pub retiring_epoch: u64,
    pub wait_for_frame_id: u64,
    pub frame_id: u64,
    pub completed_frame_id: u64,
    pub prev_id: u64,
    pub got_id: u64,
    pub kind: u32,
    pub font_id: u32,
    pub needed: u32,
    pub free_texels: u32,
    pub texels: u32,
    pub cap: u32,
    pub offset: u32,
    pub total_texels: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThingHostHints {
    pub wants_pointer: u32,
    pub wants_wheel: u32,
    pub wants_pointer_handler: u32,
    pub over_surface: u32,
    pub wants_keyboard: u32,
    pub cursor_shape: u32,
    pub dragging: u32,
    pub drag_over_surface: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThingActiveDrag {
    pub payload_ptr: *const u8,
    pub source_node_ptr: *const u8,
    pub active: u32,
    pub over_surface: u32,
    pub payload_len: u32,
    pub source_node_len: u32,
    pub x: f32,
    pub y: f32,
}

impl Default for ThingActiveDrag {
    fn default() -> Self {
        Self {
            payload_ptr: ptr::null(),
            source_node_ptr: ptr::null(),
            active: 0,
            over_surface: 0,
            payload_len: 0,
            source_node_len: 0,
            x: 0.0,
            y: 0.0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThingFrameView {
    pub bytes_ptr: *const u8,
    pub outbound_ptr: *const ThingSpan,
    pub effects_ptr: *const ThingEffect,
    pub diagnostics_ptr: *const ThingDiagnostic,
    pub next_wake_ms: i64,
    pub bytes_len: u32,
    pub outbound_len: u32,
    pub effects_len: u32,
    pub diagnostics_len: u32,
    pub has_next_wake: u32,
    pub has_clipboard: u32,
    pub clipboard: ThingSpan,
    pub wants_pointer: u32,
    pub wants_wheel: u32,
    pub wants_pointer_handler: u32,
    pub over_surface: u32,
    pub dragging: u32,
    pub drag_over_surface: u32,
    pub wants_keyboard: u32,
    pub cursor_shape: u32,
    pub is_confirming: u32,
    pub ime: ThingIme,
    pub _pad: u32,
}

impl Default for ThingFrameView {
    fn default() -> Self {
        Self {
            bytes_ptr: ptr::null(),
            outbound_ptr: ptr::null(),
            effects_ptr: ptr::null(),
            diagnostics_ptr: ptr::null(),
            next_wake_ms: 0,
            bytes_len: 0,
            outbound_len: 0,
            effects_len: 0,
            diagnostics_len: 0,
            has_next_wake: 0,
            has_clipboard: 0,
            clipboard: ThingSpan::EMPTY,
            wants_pointer: 0,
            wants_wheel: 0,
            wants_pointer_handler: 0,
            over_surface: 0,
            dragging: 0,
            drag_over_surface: 0,
            wants_keyboard: 0,
            cursor_shape: THING_CURSOR_DEFAULT,
            is_confirming: 0,
            ime: ThingIme::default(),
            _pad: 0,
        }
    }
}

struct SeqIds(u128);

impl Default for SeqIds {
    fn default() -> Self {
        Self::new()
    }
}

impl SeqIds {
    fn new() -> Self {
        use std::collections::hash_map::RandomState;
        use std::hash::{BuildHasher, Hasher};
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{SystemTime, UNIX_EPOCH};

        static HOST_SEQ_NONCE: AtomicU64 = AtomicU64::new(1);

        let nonce = HOST_SEQ_NONCE.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        let mut h1 = RandomState::new().build_hasher();
        h1.write_u64(nanos);
        let mut h2 = RandomState::new().build_hasher();
        h2.write_u64(nanos ^ 0xA076_1D64_78BD_642F);
        // Combine two independent RandomState SipHashes + wall nanos across all 60 non-version
        // bits of the upper half, XORed with an odd-multiplier host nonce so consecutive hosts in
        // the same nanosecond remain strictly disjoint while preserving cross-process entropy.
        let upper = h1.finish()
            ^ h2.finish().rotate_left(17)
            ^ nanos
            ^ nonce.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        Self(u128::from(upper) << 64)
    }
}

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

#[derive(Default)]
struct GpuFrameCache(ThingGpuFrameView);

// SAFETY: Every pointer inside `ThingGpuFrameView` borrows only `ThingHost`'s own heap-allocated
// `Vec` arenas or `HbGpuAtlas`'s drained staging buffers (never thread-local state), and
// `ThingHost` owns them exclusively.
unsafe impl Send for GpuFrameCache {}

pub struct ThingHost {
    core: Core,
    store: RecordStore,
    ids: SeqIds,
    pending: Vec<InputEvent>,
    bytes: Vec<u8>,
    outbound: Vec<ThingSpan>,
    effects: Vec<ThingEffect>,
    diagnostics: Vec<ThingDiagnostic>,
    frame_view: FrameCache,
    last_ir: Option<RenderIr>,
    encoder: HbGpuEncoder,
    atlas: HbGpuAtlas,
    compiler: GpuFrameCompiler,
    gpu_batches: Vec<ThingGpuBatch>,
    gpu_instances: Vec<ThingGpuInstance>,
    gpu_clips: Vec<ThingGpuClipRect>,
    gpu_stops: Vec<ThingGpuStop>,
    gpu_strings: Vec<u8>,
    gpu_images: Vec<ThingGpuImage>,
    gpu_embeds: Vec<ThingGpuEmbed>,
    gpu_bitmap_uploads: Vec<ThingBitmapGlyphUpload>,
    gpu_bitmap_staging: Vec<u8>,
    gpu_chunks: Vec<ThingAtlasChunk>,
    gpu_frame_view: GpuFrameCache,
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
    Compile(String),
    NoFrame(&'static str),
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
            Self::Compile(_) => THING_ERR_COMPILE,
            Self::NoFrame(_) => THING_ERR_NO_FRAME,
            Self::Internal(_) => THING_ERR_INTERNAL,
        }
    }

    fn into_message(self) -> String {
        match self {
            Self::Null(msg) | Self::NoFrame(msg) => msg.to_string(),
            Self::InvalidArg(msg)
            | Self::InvalidFont(msg)
            | Self::Codec(msg)
            | Self::Compile(msg)
            | Self::Internal(msg) => msg,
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

#[cfg(test)]
fn rgba_to_ffi(c: Rgba) -> ThingRgba {
    ThingRgba { r: c.r.get(), g: c.g.get(), b: c.b.get(), a: c.a.get() }
}

fn rgba_to_f32(c: Rgba) -> [f32; 4] {
    [
        f32::from(c.r.get()) / 255.0,
        f32::from(c.g.get()) / 255.0,
        f32::from(c.b.get()) / 255.0,
        f32::from(c.a.get()) / 255.0,
    ]
}

fn rgba_from_ffi(c: ThingRgba) -> Rgba {
    Rgba {
        r: Channel::try_new(c.r).expect("u8 fits Channel"),
        g: Channel::try_new(c.g).expect("u8 fits Channel"),
        b: Channel::try_new(c.b).expect("u8 fits Channel"),
        a: Channel::try_new(c.a).expect("u8 fits Channel"),
    }
}

fn rect_to_ffi(r: Rect) -> ThingRect {
    ThingRect { x: r.x, y: r.y, w: r.w, h: r.h }
}

fn radii_to_ffi(r: CornerRadii) -> ThingRadii {
    ThingRadii { tl: r.tl, tr: r.tr, br: r.br, bl: r.bl }
}

fn affine_to_ffi(m: Affine2D) -> ThingAffine2D {
    ThingAffine2D { a: m.a, b: m.b, c: m.c, d: m.d, tx: m.tx, ty: m.ty }
}

fn u32_to_font_tag(tag: u32) -> FontTag {
    FontTag(tag.to_be_bytes())
}

fn decode_shader_args(stage: u32, kind: u32, lang: u32) -> Result<(ShaderStage, ShaderKind, ShaderLang), FfiError> {
    let stage = match stage {
        THING_SHADER_STAGE_VERTEX => ShaderStage::Vertex,
        THING_SHADER_STAGE_FRAGMENT => ShaderStage::Fragment,
        _ => return Err(FfiError::InvalidArg("invalid shader stage".into())),
    };
    let kind = match kind {
        THING_SHADER_KIND_SHARED => ShaderKind::Shared,
        THING_SHADER_KIND_DRAW => ShaderKind::Draw,
        THING_SHADER_KIND_PAINT => ShaderKind::Paint,
        _ => return Err(FfiError::InvalidArg("invalid shader kind".into())),
    };
    let lang = match lang {
        THING_SHADER_LANG_GLSL => ShaderLang::Glsl,
        THING_SHADER_LANG_HLSL => ShaderLang::Hlsl,
        THING_SHADER_LANG_MSL => ShaderLang::Msl,
        _ => return Err(FfiError::InvalidArg("invalid or unsupported shader lang".into())),
    };
    Ok((stage, kind, lang))
}

fn decode_atlas_config(cfg: &ThingAtlasConfig) -> Result<AtlasConfig, FfiError> {
    let layout = match cfg.layout {
        THING_ATLAS_LAYOUT_LINEAR => {
            if cfg.tex2d_width != 0 {
                return Err(FfiError::InvalidArg(
                    "tex2d_width must be 0 when atlas layout is LINEAR".into(),
                ));
            }
            AtlasLayout::Linear
        }
        THING_ATLAS_LAYOUT_TEX2D => AtlasLayout::Tex2D { width: cfg.tex2d_width },
        _ => return Err(FfiError::InvalidArg("invalid atlas layout".into())),
    };
    let texel_format = match cfg.texel_format {
        THING_ATLAS_FORMAT_RGBA16I => AtlasTexelFormat::Rgba16I,
        THING_ATLAS_FORMAT_RGBA32I => AtlasTexelFormat::Rgba32I,
        _ => return Err(FfiError::InvalidArg("invalid atlas texel_format".into())),
    };
    Ok(AtlasConfig {
        total_texels: cfg.total_texels,
        persistent_texels: cfg.persistent_texels,
        reset_watermark_texels: cfg.reset_watermark_texels,
        layout,
        texel_format,
    })
}

fn batch_kind_to_ffi(kind: GpuBatchKind) -> u32 {
    match kind {
        GpuBatchKind::SolidRect => THING_BATCH_SOLID_RECT,
        GpuBatchKind::GradientRect => THING_BATCH_GRADIENT_RECT,
        GpuBatchKind::HbGpuDraw => THING_BATCH_HBGPU_DRAW,
        GpuBatchKind::HbGpuPaint => THING_BATCH_HBGPU_PAINT,
        GpuBatchKind::Image => THING_BATCH_IMAGE,
        GpuBatchKind::Embed => THING_BATCH_EMBED,
        GpuBatchKind::BitmapGlyph => THING_BATCH_BITMAP_GLYPH,
    }
}

fn texel_format_to_ffi(fmt: AtlasTexelFormat) -> u32 {
    match fmt {
        AtlasTexelFormat::Rgba16I => THING_ATLAS_FORMAT_RGBA16I,
        AtlasTexelFormat::Rgba32I => THING_ATLAS_FORMAT_RGBA32I,
    }
}

fn map_compile_error(err: &CompileError) -> ThingCompileError {
    match err {
        CompileError::InvalidIr(_) => ThingCompileError {
            kind: THING_COMPILE_ERR_INVALID_IR,
            ..ThingCompileError::default()
        },
        CompileError::UnknownFont(id) => ThingCompileError {
            kind: THING_COMPILE_ERR_UNKNOWN_FONT,
            font_id: id.0,
            ..ThingCompileError::default()
        },
        CompileError::InvalidGeometry(_) => ThingCompileError {
            kind: THING_COMPILE_ERR_INVALID_GEOMETRY,
            ..ThingCompileError::default()
        },
        CompileError::Font(_) => ThingCompileError {
            kind: THING_COMPILE_ERR_FONT,
            ..ThingCompileError::default()
        },
        CompileError::Atlas(atlas_err) => match atlas_err {
            AtlasError::InvalidConfig(_) => ThingCompileError {
                kind: THING_COMPILE_ERR_ATLAS_CONFIG,
                ..ThingCompileError::default()
            },
            AtlasError::FrameNotStarted => ThingCompileError {
                kind: THING_COMPILE_ERR_FRAME_NOT_STARTED,
                ..ThingCompileError::default()
            },
            AtlasError::CompletedAheadOfFrame { frame_id, completed_frame_id } => ThingCompileError {
                kind: THING_COMPILE_ERR_COMPLETED_AHEAD,
                frame_id: *frame_id,
                completed_frame_id: *completed_frame_id,
                ..ThingCompileError::default()
            },
            AtlasError::NonMonotonicFrameId { prev, got } => ThingCompileError {
                kind: THING_COMPILE_ERR_NON_MONOTONIC_FRAME,
                prev_id: *prev,
                got_id: *got,
                ..ThingCompileError::default()
            },
            AtlasError::NonMonotonicCompletedFrameId { prev, got } => ThingCompileError {
                kind: THING_COMPILE_ERR_NON_MONOTONIC_DONE,
                prev_id: *prev,
                got_id: *got,
                ..ThingCompileError::default()
            },
            AtlasError::ResetPending { retiring_epoch, wait_for_frame_id, completed_frame_id } => ThingCompileError {
                kind: THING_COMPILE_ERR_RESET_PENDING,
                retiring_epoch: *retiring_epoch,
                wait_for_frame_id: *wait_for_frame_id,
                completed_frame_id: *completed_frame_id,
                ..ThingCompileError::default()
            },
            AtlasError::PersistentAtlasFull { needed, free, retiring_epoch, wait_for_frame_id } => ThingCompileError {
                kind: THING_COMPILE_ERR_PERSISTENT_FULL,
                needed: *needed,
                free_texels: *free,
                retiring_epoch: *retiring_epoch,
                wait_for_frame_id: *wait_for_frame_id,
                ..ThingCompileError::default()
            },
            AtlasError::DynamicRingFull { needed, free } => ThingCompileError {
                kind: THING_COMPILE_ERR_DYNAMIC_RING_FULL,
                needed: *needed,
                free_texels: *free,
                ..ThingCompileError::default()
            },
            AtlasError::BlobTooLarge { texels, cap } => ThingCompileError {
                kind: THING_COMPILE_ERR_BLOB_TOO_LARGE,
                texels: *texels,
                cap: *cap,
                ..ThingCompileError::default()
            },
            AtlasError::OutOfBounds { offset, total_texels } => ThingCompileError {
                kind: THING_COMPILE_ERR_OUT_OF_BOUNDS,
                offset: *offset,
                total_texels: *total_texels,
                ..ThingCompileError::default()
            },
            AtlasError::Font(_) => ThingCompileError {
                kind: THING_COMPILE_ERR_FONT,
                ..ThingCompileError::default()
            },
            AtlasError::Encode(_) => ThingCompileError {
                kind: THING_COMPILE_ERR_ENCODE,
                ..ThingCompileError::default()
            },
        },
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
                buttons: input.buttons,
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
        THING_INPUT_CURSOR_LEFT => Ok(InputEvent::CursorLeft),
        _ => Err(FfiError::InvalidArg("invalid input event kind".into())),
    }
}

enum RunCompileError {
    Compile(String, ThingCompileError),
    Ffi(FfiError),
}

impl ThingHost {
    fn new(
        client: String,
        timeout_ms: u32,
        text_change_debounce_ms: u32,
        stream_timeout_ms: u32,
        atlas_cfg: AtlasConfig,
    ) -> Result<Self, FfiError> {
        let encoder = HbGpuEncoder::new()
            .map_err(|err| FfiError::Internal(format!("HbGpuEncoder::new failed: {err:?}")))?;
        let atlas = HbGpuAtlas::new(atlas_cfg)
            .map_err(|err| FfiError::InvalidArg(format!("invalid atlas config: {err:?}")))?;
        let mut config = Config::new(client);
        if timeout_ms > 0 {
            config.invocation_timeout_ms = timeout_ms;
        }
        config.text_change_debounce_ms = text_change_debounce_ms;
        if stream_timeout_ms > 0 {
            config.stream_timeout_ms = stream_timeout_ms;
        }
        let core = Core::new(config, Box::new(HbGpuMeasure::new()));
        Ok(Self {
            core,
            store: RecordStore::new(),
            ids: SeqIds::default(),
            pending: Vec::new(),
            bytes: Vec::new(),
            outbound: Vec::new(),
            effects: Vec::new(),
            diagnostics: Vec::new(),
            frame_view: FrameCache::default(),
            last_ir: None,
            encoder,
            atlas,
            compiler: GpuFrameCompiler::new(),
            gpu_batches: Vec::new(),
            gpu_instances: Vec::new(),
            gpu_clips: Vec::new(),
            gpu_stops: Vec::new(),
            gpu_strings: Vec::new(),
            gpu_images: Vec::new(),
            gpu_embeds: Vec::new(),
            gpu_bitmap_uploads: Vec::new(),
            gpu_bitmap_staging: Vec::new(),
            gpu_chunks: Vec::new(),
            gpu_frame_view: GpuFrameCache::default(),
            last_error: String::new(),
        })
    }

    fn run_step(&mut self, now_ms: i64, viewport_w: f32, viewport_h: f32, scale: f32) -> Result<*const ThingFrameView, FfiError> {
        if !viewport_w.is_finite()
            || !viewport_h.is_finite()
            || !scale.is_finite()
            || viewport_w <= 0.0
            || viewport_h <= 0.0
            || scale <= 0.0
        {
            return Err(FfiError::InvalidArg(
                "viewport_w, viewport_h, and scale must be finite and > 0".into(),
            ));
        }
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
        self.last_ir = Some(output.ir);
        let hints = self.core.host_hints(None);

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
            bytes_ptr: slice_ptr(&self.bytes),
            outbound_ptr: slice_ptr(&self.outbound),
            effects_ptr: slice_ptr(&self.effects),
            diagnostics_ptr: slice_ptr(&self.diagnostics),
            next_wake_ms,
            bytes_len: u32_len(self.bytes.len())?,
            outbound_len: u32_len(self.outbound.len())?,
            effects_len: u32_len(self.effects.len())?,
            diagnostics_len: u32_len(self.diagnostics.len())?,
            has_next_wake,
            has_clipboard,
            clipboard,
            wants_pointer: u32::from(hints.wants_pointer),
            wants_wheel: u32::from(hints.wants_wheel),
            wants_pointer_handler: u32::from(hints.wants_pointer_handler),
            over_surface: u32::from(hints.over_surface),
            dragging: u32::from(hints.dragging),
            drag_over_surface: u32::from(hints.drag_over_surface),
            wants_keyboard: u32::from(hints.wants_keyboard),
            cursor_shape: hints.cursor_shape as u32,
            is_confirming: u32::from(self.core.confirming().is_some()),
            ime,
            _pad: 0,
        };
        Ok(&self.frame_view.0 as *const ThingFrameView)
    }

    fn pack_gpu_frame(
        &mut self,
        frame: GpuFrame,
        mut atlas_delta: ThingAtlasDelta,
    ) -> Result<*const ThingGpuFrameView, FfiError> {
        self.gpu_batches.clear();
        self.gpu_instances.clear();
        self.gpu_clips.clear();
        self.gpu_stops.clear();
        self.gpu_strings.clear();
        self.gpu_images.clear();
        self.gpu_embeds.clear();
        self.gpu_bitmap_uploads.clear();
        self.gpu_bitmap_staging.clear();

        self.gpu_batches.extend(frame.batches.iter().map(|b| ThingGpuBatch {
            atlas_epoch: b.atlas_epoch,
            scissor: b.scissor.map(rect_to_ffi).unwrap_or_default(),
            kind: batch_kind_to_ffi(b.kind),
            start: b.start,
            count: b.count,
            has_scissor: u32::from(b.scissor.is_some()),
            has_clip: u32::from(b.clip_id.is_some()),
            clip_id: b.clip_id.unwrap_or(0),
        }));
        self.gpu_instances.extend(frame.instances.into_iter().map(|inst| ThingGpuInstance {
            bounds: inst.bounds,
            radii: inst.radii,
            transform: affine_to_ffi(inst.transform),
            opacity: inst.opacity,
            stroke_width: inst.stroke_width,
            color: inst.color,
            gradient: inst.gradient,
            shadow_blur_px: inst.shadow_blur_px,
            atlas_offset: inst.atlas_offset,
            flags: inst.flags,
            data_offset: inst.data_offset,
            data_len: inst.data_len,
            clip_id: -1,
            _pad0: 0,
            _pad1: 0,
        }));
        for b in &frame.batches {
            let clip_id = b.clip_id.map_or(-1, |id| id as i32);
            let start = (b.start as usize).min(self.gpu_instances.len());
            let end = start.saturating_add(b.count as usize).min(self.gpu_instances.len());
            for inst in &mut self.gpu_instances[start..end] {
                inst.clip_id = clip_id;
            }
        }
        self.gpu_clips.extend(frame.clips.into_iter().map(|c| ThingGpuClipRect {
            rect: rect_to_ffi(c.rect),
            radii: radii_to_ffi(c.radii),
            inv_transform: affine_to_ffi(c.inv_transform),
            parent: c.parent.map_or(-1, |id| id as i32),
            _pad: 0,
        }));
        self.gpu_stops.extend(frame.stops.into_iter().map(|s| ThingGpuStop {
            color: rgba_to_f32(s.color),
            offset: s.offset,
            _pad: [0; 3],
        }));
        self.gpu_strings.extend_from_slice(frame.strings.as_bytes());
        self.gpu_images.extend(frame.images.into_iter().map(|img| ThingGpuImage {
            uri: ThingSpan { off: img.uri.off, len: img.uri.len },
            alt: ThingSpan { off: img.alt.off, len: img.alt.len },
        }));
        self.gpu_embeds.extend(frame.embeds.into_iter().map(|emb| ThingGpuEmbed {
            slot_kind: ThingSpan { off: emb.slot_kind.off, len: emb.slot_kind.len },
            slot_id: ThingSpan { off: emb.slot_id.off, len: emb.slot_id.len },
        }));
        self.gpu_bitmap_uploads.extend(frame.bitmap_uploads.into_iter().map(|up| {
            ThingBitmapGlyphUpload {
                bitmap_id: up.bitmap_id,
                width: up.width,
                height: up.height,
                byte_offset: up.byte_offset,
                byte_len: up.byte_len,
            }
        }));
        self.gpu_bitmap_staging.extend_from_slice(&frame.bitmap_staging);

        let (atlas_layout, atlas_tex2d_width) = match frame.atlas_layout {
            AtlasLayout::Linear => (THING_ATLAS_LAYOUT_LINEAR, 0),
            AtlasLayout::Tex2D { width } => (THING_ATLAS_LAYOUT_TEX2D, width),
        };

        atlas_delta.chunks_ptr = slice_ptr(&self.gpu_chunks);
        atlas_delta.chunks_len = u32_len(self.gpu_chunks.len())?;

        self.gpu_frame_view.0 = ThingGpuFrameView {
            batches_ptr: slice_ptr(&self.gpu_batches),
            instances_ptr: slice_ptr(&self.gpu_instances),
            clips_ptr: slice_ptr(&self.gpu_clips),
            stops_ptr: slice_ptr(&self.gpu_stops),
            strings_ptr: slice_ptr(&self.gpu_strings),
            images_ptr: slice_ptr(&self.gpu_images),
            embeds_ptr: slice_ptr(&self.gpu_embeds),
            bitmap_uploads_ptr: slice_ptr(&self.gpu_bitmap_uploads),
            bitmap_staging_ptr: slice_ptr(&self.gpu_bitmap_staging),
            atlas_epoch: frame.atlas_epoch,
            atlas_layout,
            atlas_tex2d_width,
            batches_len: u32_len(self.gpu_batches.len())?,
            instances_len: u32_len(self.gpu_instances.len())?,
            clips_len: u32_len(self.gpu_clips.len())?,
            stops_len: u32_len(self.gpu_stops.len())?,
            strings_len: u32_len(self.gpu_strings.len())?,
            images_len: u32_len(self.gpu_images.len())?,
            embeds_len: u32_len(self.gpu_embeds.len())?,
            bitmap_uploads_len: u32_len(self.gpu_bitmap_uploads.len())?,
            bitmap_staging_len: u32_len(self.gpu_bitmap_staging.len())?,
            _pad: 0,
            atlas_delta,
        };
        Ok(&self.gpu_frame_view.0 as *const ThingGpuFrameView)
    }

    fn run_compile_gpu(
        &mut self,
        frame_id: u64,
        completed_frame_id: u64,
    ) -> Result<*const ThingGpuFrameView, RunCompileError> {
        self.gpu_frame_view.0 = ThingGpuFrameView::default();
        self.gpu_chunks.clear();

        if frame_id == 0 {
            return Err(RunCompileError::Ffi(FfiError::InvalidArg(
                "frame_id must be >= 1 (0 is reserved as none-completed sentinel)".into(),
            )));
        }

        let Some(ir) = self.last_ir.as_ref() else {
            return Err(RunCompileError::Ffi(FfiError::NoFrame(
                "no stepped frame available; call thing_host_step first",
            )));
        };
        let measure = self
            .core
            .measure_as_mut::<HbGpuMeasure>()
            .ok_or_else(|| RunCompileError::Ffi(FfiError::Internal("expected HbGpuMeasure".into())))?;

        let compiled = self
            .compiler
            .compile(ir, measure, &mut self.encoder, &mut self.atlas, frame_id, completed_frame_id)
            .map_err(|err| {
                let mapped = map_compile_error(&err);
                RunCompileError::Compile(err.to_string(), mapped)
            })?;

        let delta = compiled.atlas_delta;
        self.gpu_chunks.extend(delta.chunks.iter().map(|c| ThingAtlasChunk {
            dst_texel_offset: c.dst_texel_offset,
            texel_len: c.texel_len,
            byte_offset: c.byte_offset,
            byte_len: c.byte_len,
        }));
        let atlas_delta = ThingAtlasDelta {
            chunks_ptr: ptr::null(),
            staging_bytes_ptr: slice_ptr(delta.staging_bytes),
            epoch: delta.epoch,
            frame_id: delta.frame_id,
            chunks_len: 0,
            staging_bytes_len: u32_len(delta.staging_bytes.len()).map_err(RunCompileError::Ffi)?,
            full_reset: u32::from(delta.full_reset),
            texel_format: texel_format_to_ffi(delta.texel_format),
        };
        let frame = compiled.frame;

        self.pack_gpu_frame(frame, atlas_delta)
            .map_err(RunCompileError::Ffi)
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn thing_ffi_abi_version() -> u32 {
    THING_FFI_ABI_VERSION
}

/// # Safety
/// `out_ptr` and `out_len` must be valid non-null writable pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_ffi_harfbuzz_version(
    out_ptr: *mut *const u8,
    out_len: *mut u32,
) -> i32 {
    if !out_ptr.is_null() {
        // SAFETY: Non-null `out_ptr` checked above.
        unsafe { *out_ptr = ptr::null() };
    }
    if !out_len.is_null() {
        // SAFETY: Non-null `out_len` checked above.
        unsafe { *out_len = 0 };
    }
    if out_ptr.is_null() || out_len.is_null() {
        return THING_ERR_NULL;
    }
    match catch_unwind(AssertUnwindSafe(|| {
        let (p, len) = str_ptr_len(harfbuzz_version())?;
        // SAFETY: Non-null pointers checked above.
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
/// `out_ptr` and `out_len` must be valid non-null writable pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_ffi_shader_source(
    stage: u32,
    kind: u32,
    lang: u32,
    out_ptr: *mut *const u8,
    out_len: *mut u32,
) -> i32 {
    if !out_ptr.is_null() {
        // SAFETY: Non-null `out_ptr` checked above.
        unsafe { *out_ptr = ptr::null() };
    }
    if !out_len.is_null() {
        // SAFETY: Non-null `out_len` checked above.
        unsafe { *out_len = 0 };
    }
    if out_ptr.is_null() || out_len.is_null() {
        return THING_ERR_NULL;
    }
    match catch_unwind(AssertUnwindSafe(|| {
        let (s, k, l) = decode_shader_args(stage, kind, lang)?;
        let src = shader_source(s, k, l)
            .ok_or_else(|| FfiError::InvalidArg("unsupported shader combination".into()))?;
        let (p, len) = str_ptr_len(src)?;
        // SAFETY: Non-null pointers checked above.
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

/// Returns the composite Thing 3 UI shader source (`hbgpu.wgsl` or naga-generated HLSL/MSL/GLSL).
///
/// # Safety
/// `out_ptr` and `out_len` must be valid non-null writable pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_ffi_ui_shader_source(
    entry_point: u32,
    lang: u32,
    out_ptr: *mut *const u8,
    out_len: *mut u32,
) -> i32 {
    if !out_ptr.is_null() {
        // SAFETY: Non-null `out_ptr` checked above.
        unsafe { *out_ptr = ptr::null() };
    }
    if !out_len.is_null() {
        // SAFETY: Non-null `out_len` checked above.
        unsafe { *out_len = 0 };
    }
    if out_ptr.is_null() || out_len.is_null() {
        return THING_ERR_NULL;
    }
    match catch_unwind(AssertUnwindSafe(|| {
        let src: &'static str = match (lang, entry_point) {
            (THING_SHADER_LANG_WGSL, THING_UI_SHADER_ALL..=THING_UI_SHADER_FS_IMAGE) => UI_SHADER_WGSL,
            (THING_SHADER_LANG_HLSL, THING_UI_SHADER_ALL..=THING_UI_SHADER_FS_IMAGE) => UI_SHADER_HLSL,
            (THING_SHADER_LANG_MSL, THING_UI_SHADER_ALL..=THING_UI_SHADER_FS_IMAGE) => UI_SHADER_MSL,
            (THING_SHADER_LANG_GLSL, THING_UI_SHADER_VS_RECT) => UI_GLSL_VS_RECT,
            (THING_SHADER_LANG_GLSL, THING_UI_SHADER_FS_RECT) => UI_GLSL_FS_RECT,
            (THING_SHADER_LANG_GLSL, THING_UI_SHADER_VS_HBGPU) => UI_GLSL_VS_HBGPU,
            (THING_SHADER_LANG_GLSL, THING_UI_SHADER_FS_HBGPU_DRAW) => UI_GLSL_FS_HBGPU_DRAW,
            (THING_SHADER_LANG_GLSL, THING_UI_SHADER_FS_HBGPU_PAINT) => UI_GLSL_FS_HBGPU_PAINT,
            (THING_SHADER_LANG_GLSL, THING_UI_SHADER_VS_IMAGE) => UI_GLSL_VS_IMAGE,
            (THING_SHADER_LANG_GLSL, THING_UI_SHADER_FS_IMAGE) => UI_GLSL_FS_IMAGE,
            (THING_SHADER_LANG_GLSL, THING_UI_SHADER_ALL) => {
                return Err(FfiError::InvalidArg(
                    "GLSL requires a specific entry_point (THING_UI_SHADER_VS_RECT..FS_IMAGE)".into(),
                ));
            }
            _ => {
                return Err(FfiError::InvalidArg(
                    "invalid UI shader entry_point or lang".into(),
                ));
            }
        };
        let (p, len) = str_ptr_len(src)?;
        // SAFETY: Non-null pointers checked above.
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
/// `config` and `out_host` must be valid non-null pointers, and `config.client_ptr` (when `client_len > 0`)
/// must point to `client_len` readable UTF-8 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_create(
    config: *const ThingHostConfig,
    out_host: *mut *mut ThingHost,
) -> i32 {
    if !out_host.is_null() {
        // SAFETY: Non-null `out_host` checked above.
        unsafe { *out_host = ptr::null_mut() };
    }
    if out_host.is_null() || config.is_null() {
        return THING_ERR_NULL;
    }
    match catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Non-null `config` checked above.
        let cfg = unsafe { &*config };
        let client = unsafe { utf8_from_raw(cfg.client_ptr, cfg.client_len, "client_ptr is null")? }.to_string();
        let atlas_cfg = decode_atlas_config(&cfg.atlas)?;
        let host = Box::new(ThingHost::new(
            client,
            cfg.timeout_ms,
            cfg.text_change_debounce_ms,
            cfg.stream_timeout_ms,
            atlas_cfg,
        )?);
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
    if !out_ptr.is_null() {
        // SAFETY: Non-null `out_ptr` checked above.
        unsafe { *out_ptr = ptr::null() };
    }
    if !out_len.is_null() {
        // SAFETY: Non-null `out_len` checked above.
        unsafe { *out_len = 0 };
    }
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
/// `host`, `out_face_id`, and `out_font_id` must be valid non-null pointers; `bytes_ptr` (when
/// `bytes_len > 0`) must point to `bytes_len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_register_face(
    host: *mut ThingHost,
    bytes_ptr: *const u8,
    bytes_len: u32,
    face_index: u32,
    out_face_id: *mut u32,
    out_font_id: *mut u32,
) -> i32 {
    if !out_face_id.is_null() {
        // SAFETY: Non-null `out_face_id` checked above.
        unsafe { *out_face_id = 0 };
    }
    if !out_font_id.is_null() {
        // SAFETY: Non-null `out_font_id` checked above.
        unsafe { *out_font_id = 0 };
    }
    ffi_call(host, |host| {
        if out_face_id.is_null() {
            return Err(FfiError::Null("out_face_id is null"));
        }
        if out_font_id.is_null() {
            return Err(FfiError::Null("out_font_id is null"));
        }
        let bytes = unsafe { slice_from_raw(bytes_ptr, bytes_len, "bytes_ptr is null")? };
        let measure = host
            .core
            .measure_as_mut::<HbGpuMeasure>()
            .ok_or_else(|| FfiError::Internal("expected HbGpuMeasure".into()))?;
        let (face_id, font_id) = measure.register_face_font(bytes, face_index).map_err(|err| match err {
            FontError::InvalidFont | FontError::InvalidFaceIndex => FfiError::InvalidFont(err.to_string()),
            FontError::InvalidAxis | FontError::InvalidSize | FontError::InvalidFeature | FontError::UnknownFace(_) => {
                FfiError::InvalidArg(err.to_string())
            }
        })?;
        // SAFETY: Non-null pointers checked above.
        unsafe {
            *out_face_id = face_id.0;
            *out_font_id = font_id.0;
        }
        Ok(())
    })
}

/// Registers a bold/italic static font face variant for `base_font_id`.
///
/// # Safety
/// `host` must be valid; `bytes_ptr` (when `bytes_len > 0`) must point to `bytes_len` readable
/// bytes. `out_face_id` may be null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_register_font_variant(
    host: *mut ThingHost,
    base_font_id: u32,
    bold: u32,
    italic: u32,
    bytes_ptr: *const u8,
    bytes_len: u32,
    face_index: u32,
    out_face_id: *mut u32,
) -> i32 {
    if !out_face_id.is_null() {
        // SAFETY: Non-null `out_face_id` checked above.
        unsafe { *out_face_id = 0 };
    }
    ffi_call(host, |host| {
        let bytes = unsafe { slice_from_raw(bytes_ptr, bytes_len, "bytes_ptr is null")? };
        let measure = host
            .core
            .measure_as_mut::<HbGpuMeasure>()
            .ok_or_else(|| FfiError::Internal("expected HbGpuMeasure".into()))?;
        let face_id = measure
            .register_font_variant(
                FontId(base_font_id),
                bold != 0,
                italic != 0,
                bytes,
                face_index,
            )
            .map_err(|err| match err {
                FontError::InvalidFont | FontError::InvalidFaceIndex => {
                    FfiError::InvalidFont(err.to_string())
                }
                FontError::InvalidAxis
                | FontError::InvalidSize
                | FontError::InvalidFeature
                | FontError::UnknownFace(_) => FfiError::InvalidArg(err.to_string()),
            })?;
        if !out_face_id.is_null() {
            // SAFETY: Non-null `out_face_id` checked above.
            unsafe { *out_face_id = face_id.0 };
        }
        host.core.invalidate_layout();
        Ok(())
    })
}

/// # Safety
/// `host` must be valid; `entries_ptr` (when `entries_len > 0`) and each entry's `axes_ptr` (when
/// `axes_len > 0`) must point to valid arrays.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_set_font_fallback(
    host: *mut ThingHost,
    entries_ptr: *const ThingFallbackFont,
    entries_len: u32,
) -> i32 {
    ffi_call(host, |host| {
        let entries = unsafe { slice_from_raw(entries_ptr, entries_len, "entries_ptr is null")? };
        let measure = host
            .core
            .measure_as_mut::<HbGpuMeasure>()
            .ok_or_else(|| FfiError::Internal("expected HbGpuMeasure".into()))?;
        let mut chain = FontFallbackChain::new();
        for entry in entries {
            let face = FaceId(entry.face_id);
            measure
                .store()
                .face_upem(face)
                .map_err(|err| FfiError::InvalidArg(err.to_string()))?;
            if entry.inherit_axes != 0 {
                if entry.axes_len != 0 {
                    return Err(FfiError::InvalidArg(
                        "fallback entry cannot set both inherit_axes and axes_len".into(),
                    ));
                }
                chain.push_inheriting(face);
            } else {
                let raw_axes = unsafe {
                    slice_from_raw(entry.axes_ptr, entry.axes_len, "fallback axes_ptr is null")?
                };
                let axes: Vec<FontAxis> = raw_axes
                    .iter()
                    .map(|a| FontAxis {
                        tag: u32_to_font_tag(a.tag),
                        value: a.value,
                    })
                    .collect();
                chain
                    .push_pinned(face, &axes)
                    .map_err(|err| FfiError::InvalidArg(err.to_string()))?;
            }
        }
        measure.set_fallback_chain(chain);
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
            theme.colors.insert(name.to_string(), rgba_from_ffi(c.color));
        }
        {
            let measure = host
                .core
                .measure_as_mut::<HbGpuMeasure>()
                .ok_or_else(|| FfiError::Internal("expected HbGpuMeasure".into()))?;
            for s in styles {
                let name = unsafe { utf8_from_raw(s.name_ptr, s.name_len, "theme style name_ptr is null")? };
                if !s.size.is_finite() || s.size <= 0.0 {
                    return Err(FfiError::InvalidArg("theme style size must be finite and positive".into()));
                }
                let font = if s.has_font != 0 {
                    let fid = FontId(s.font_id);
                    if measure.font_face(fid).is_none() {
                        return Err(FfiError::InvalidArg(format!("unknown font_id {}", s.font_id)));
                    }
                    Some(fid)
                } else {
                    None
                };

                let raw_axes = unsafe {
                    slice_from_raw(s.axes_ptr, s.axes_len, "theme style axes_ptr is null")?
                };
                let axes: Vec<FontAxis> = raw_axes
                    .iter()
                    .map(|a| FontAxis {
                        tag: u32_to_font_tag(a.tag),
                        value: a.value,
                    })
                    .collect();
                let _ = QuantizedAxes::from_axes(&axes)
                    .map_err(|err| FfiError::InvalidArg(err.to_string()))?;

                let raw_features = unsafe {
                    slice_from_raw(s.features_ptr, s.features_len, "theme style features_ptr is null")?
                };
                let mut features = Vec::with_capacity(raw_features.len());
                for f in raw_features {
                    if f.start > f.end {
                        return Err(FfiError::InvalidArg(
                            "theme style feature start exceeds end".into(),
                        ));
                    }
                    features.push(FontFeature {
                        tag: u32_to_font_tag(f.tag),
                        value: f.value,
                        start: f.start,
                        end: f.end,
                    });
                }

                let palette = (s.has_palette != 0).then_some(s.palette);
                let shadow = if s.has_shadow != 0 {
                    if !s.shadow.offset_x.is_finite()
                        || !s.shadow.offset_y.is_finite()
                        || !s.shadow.blur_px.is_finite()
                        || s.shadow.blur_px < 0.0
                    {
                        return Err(FfiError::InvalidArg(
                            "theme style shadow offsets must be finite and blur_px >= 0".into(),
                        ));
                    }
                    Some(DropShadow {
                        offset: (s.shadow.offset_x, s.shadow.offset_y),
                        blur_px: s.shadow.blur_px,
                        color: rgba_from_ffi(s.shadow.color),
                    })
                } else {
                    None
                };

                theme.text.insert(
                    name.to_string(),
                    TextStyle {
                        color: rgba_from_ffi(s.color),
                        font,
                        size: s.size,
                        axes,
                        features,
                        palette,
                        shadow,
                        underline: s.underline != 0,
                        bold: s.bold != 0,
                        italic: s.italic != 0,
                    },
                );
            }
        }
        host.core.set_theme(theme);
        let measure = host
            .core
            .measure_as_mut::<HbGpuMeasure>()
            .ok_or_else(|| FfiError::Internal("expected HbGpuMeasure".into()))?;
        debug_assert!(measure.theme_errors().is_empty());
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
        let members = unsafe { slice_from_raw(members_ptr, members_len, "members_ptr is null")? };
        let mut catalog = Vec::with_capacity(members.len());
        for m in members {
            let name = unsafe { utf8_from_raw(m.name_ptr, m.name_len, "member name_ptr is null")? };
            let type_name = if m.type_name_len == 0 {
                "System.Object".to_string()
            } else {
                unsafe { utf8_from_raw(m.type_name_ptr, m.type_name_len, "member type_name_ptr is null")? }
                    .to_string()
            };
            let target_schema_name = if m.target_schema_len == 0 {
                None
            } else {
                Some(
                    unsafe {
                        utf8_from_raw(
                            m.target_schema_ptr,
                            m.target_schema_len,
                            "member target_schema_ptr is null",
                        )?
                    }
                    .to_string(),
                )
            };
            let index_alias = if m.index_alias_len == 0 {
                None
            } else {
                Some(
                    unsafe {
                        utf8_from_raw(
                            m.index_alias_ptr,
                            m.index_alias_len,
                            "member index_alias_ptr is null",
                        )?
                    }
                    .to_string(),
                )
            };
            catalog.push(SchemaCatalogMember {
                slot: m.slot,
                member_name: name.to_string(),
                type_name,
                is_reference: m.is_reference != 0,
                is_many: m.is_many != 0,
                target_schema_name,
                is_name: m.is_name != 0,
                index_alias,
            });
        }
        let _ = host
            .store
            .register_schema(schema.to_string(), catalog)
            .map_err(|e| FfiError::InvalidArg(e.to_string()))?;
        Ok(())
    })
}

fn verify_contract_record(
    provider_id: &str,
    record_key: &str,
    record: &Record,
) -> Result<(), String> {
    match record {
        Record::Surface(doc) => {
            if doc.provider_id.as_str() != provider_id {
                return Err(format!(
                    "surface provider_id {:?} does not match envelope provider {:?}",
                    doc.provider_id.as_str(),
                    provider_id
                ));
            }
            if doc.record_key() != record_key {
                return Err(format!(
                    "surface record_key {:?} does not match envelope key {:?}",
                    doc.record_key(),
                    record_key
                ));
            }
            Ok(())
        }
        Record::Composition(doc) => {
            if doc.publisher != provider_id {
                return Err(format!(
                    "composition publisher {:?} does not match envelope provider {:?}",
                    doc.publisher, provider_id
                ));
            }
            if doc.record_key() != record_key {
                return Err(format!(
                    "composition record_key {:?} does not match envelope key {:?}",
                    doc.record_key(),
                    record_key
                ));
            }
            Ok(())
        }
        Record::Catalog(doc) => {
            if doc.provider_id.as_str() != provider_id {
                return Err(format!(
                    "catalog provider_id {:?} does not match envelope provider {:?}",
                    doc.provider_id.as_str(),
                    provider_id
                ));
            }
            if doc.record_key() != record_key {
                return Err(format!(
                    "catalog record_key {:?} does not match envelope key {:?}",
                    doc.record_key(),
                    record_key
                ));
            }
            Ok(())
        }
        Record::Result(doc) => {
            if provider_id.is_empty() {
                return Err("result envelope provider_id cannot be empty".into());
            }
            if doc.invocation_id().is_empty() {
                return Err("result invocation_id cannot be empty".into());
            }
            if doc.record_key() != record_key {
                return Err(format!(
                    "result record_key {:?} does not match envelope key {:?}",
                    doc.record_key(),
                    record_key
                ));
            }
            Ok(())
        }
        Record::State { .. } => Err("state record is not a contract record".into()),
    }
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
            provider: provider.to_string(),
            schema: schema.to_string(),
            key: key.to_string(),
        };
        host.store
            .admit_contract_checked(address, payload.to_vec(), stored_at, |record| {
                verify_contract_record(provider, key, record)
            })
            .map_err(|detail| {
                if !is_contract(schema) {
                    FfiError::InvalidArg(detail)
                } else {
                    FfiError::Codec(detail)
                }
            })?;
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
        let address = Address {
            provider: provider.to_string(),
            schema: schema.to_string(),
            key: key.to_string(),
        };
        host.store
            .admit_registered_state_checked(address, payload.to_vec())
            .map_err(|err| match err {
                StateAdmitError::UnregisteredSchema { .. } => FfiError::InvalidArg(err.to_string()),
                StateAdmitError::Decode(msg) => FfiError::Codec(msg),
            })?;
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
            provider: provider.to_string(),
            schema: schema.to_string(),
            key: key.to_string(),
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
            provider: provider.to_string(),
            schema: schema.to_string(),
            key: key.to_string(),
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
        host.store.purge(provider, schema);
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
        host.core.show(provider.to_string(), key.to_string());
        Ok(())
    })
}

/// # Safety
/// `host` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_clear_surface(host: *mut ThingHost, purge_drafts: u32) -> i32 {
    ffi_call(host, |host| {
        host.core.clear_surface_with_drafts(purge_drafts != 0);
        Ok(())
    })
}

/// # Safety
/// `host` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_clear_focus(host: *mut ThingHost) -> i32 {
    ffi_call(host, |host| {
        host.core.clear_focus();
        Ok(())
    })
}

/// Clears `RecordStore` and resets `Core`'s `shown`/`wanted`/drafts/focus/`host_transforms`
/// without clearing registered fonts, font variants, fallback chain, `HbGpuAtlas`, or theme.
///
/// # Safety
/// `host` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_reset_store(host: *mut ThingHost) -> i32 {
    ffi_call(host, |host| {
        host.core.reset();
        host.store = RecordStore::new();
        host.pending.clear();
        host.bytes.clear();
        host.outbound.clear();
        host.effects.clear();
        host.diagnostics.clear();
        host.frame_view.0 = ThingFrameView::default();
        host.gpu_batches.clear();
        host.gpu_instances.clear();
        host.gpu_clips.clear();
        host.gpu_stops.clear();
        host.gpu_strings.clear();
        host.gpu_images.clear();
        host.gpu_embeds.clear();
        host.gpu_bitmap_uploads.clear();
        host.gpu_bitmap_staging.clear();
        host.gpu_chunks.clear();
        host.gpu_frame_view.0 = ThingGpuFrameView::default();
        host.last_ir = None;
        Ok(())
    })
}

/// Invalidates/resets `HbGpuAtlas` after GPU device loss, forcing a full re-upload
/// (`atlas_delta.full_reset != 0`) on the next compiled frame while preserving `RecordStore`,
/// `Core` state (drafts, focus, open surfaces, scroll, pending commands), registered fonts,
/// font variants, fallback chain, and theme.
///
/// # Safety
/// `host` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_reset_atlas(host: *mut ThingHost) -> i32 {
    ffi_call(host, |host| {
        host.atlas.reset();
        host.gpu_batches.clear();
        host.gpu_instances.clear();
        host.gpu_clips.clear();
        host.gpu_stops.clear();
        host.gpu_strings.clear();
        host.gpu_images.clear();
        host.gpu_embeds.clear();
        host.gpu_bitmap_uploads.clear();
        host.gpu_bitmap_staging.clear();
        host.gpu_chunks.clear();
        host.gpu_frame_view.0 = ThingGpuFrameView::default();
        Ok(())
    })
}

/// # Safety
/// `host` must be valid; when `all_surfaces == 0`, `surface_ptr` must point to `surface_len`
/// readable UTF-8 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_reset_drafts(
    host: *mut ThingHost,
    surface_ptr: *const u8,
    surface_len: u32,
    all_surfaces: u32,
) -> i32 {
    ffi_call(host, |host| {
        if all_surfaces != 0 {
            if surface_len > 0 {
                return Err(FfiError::InvalidArg(
                    "surface_len must be 0 when all_surfaces != 0".into(),
                ));
            }
            host.core.reset_drafts(None);
        } else {
            if surface_len == 0 {
                return Err(FfiError::InvalidArg(
                    "surface_len must be > 0 when all_surfaces == 0".into(),
                ));
            }
            let key = unsafe { utf8_from_raw(surface_ptr, surface_len, "surface_ptr is null")? };
            host.core.reset_drafts(Some(key));
        }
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
/// `host` and `out_hints` must be valid non-null pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_host_hints_at(
    host: *mut ThingHost,
    x: f32,
    y: f32,
    out_hints: *mut ThingHostHints,
) -> i32 {
    if !out_hints.is_null() {
        // SAFETY: Non-null `out_hints` checked above.
        unsafe { *out_hints = ThingHostHints::default() };
    }
    ffi_call(host, |host| {
        if out_hints.is_null() {
            return Err(FfiError::Null("out_hints is null"));
        }
        if !x.is_finite() || !y.is_finite() {
            return Err(FfiError::InvalidArg("pointer coordinates must be finite".into()));
        }
        let mut hints = host.core.host_hints(Some((x, y)));
        if !host.pending.is_empty() {
            hints.wants_keyboard = host.core.pending_wants_keyboard(&host.pending, hints.wants_keyboard);
        }
        let packed = ThingHostHints {
            wants_pointer: u32::from(hints.wants_pointer),
            wants_wheel: u32::from(hints.wants_wheel),
            wants_pointer_handler: u32::from(hints.wants_pointer_handler),
            over_surface: u32::from(hints.over_surface),
            wants_keyboard: u32::from(hints.wants_keyboard),
            cursor_shape: hints.cursor_shape as u32,
            dragging: u32::from(hints.dragging),
            drag_over_surface: u32::from(hints.drag_over_surface),
        };
        // SAFETY: Non-null `out_hints` checked above.
        unsafe { *out_hints = packed };
        Ok(())
    })
}

/// # Safety
/// `host` and `out_wants` must be valid non-null pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_wants_wheel_delta(
    host: *const ThingHost,
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
    out_wants: *mut u8,
) -> i32 {
    if !out_wants.is_null() {
        // SAFETY: Non-null `out_wants` checked above.
        unsafe { *out_wants = 0 };
    }
    if host.is_null() || out_wants.is_null() {
        return THING_ERR_NULL;
    }
    match catch_unwind(AssertUnwindSafe(|| {
        if !x.is_finite() || !y.is_finite() || !dx.is_finite() || !dy.is_finite() {
            return Err(FfiError::InvalidArg("wheel coordinates and deltas must be finite".into()));
        }
        // SAFETY: Non-null pointers checked above.
        let host = unsafe { &*host };
        let wants = host.core.wants_wheel_delta(x, y, dx, dy);
        // SAFETY: Non-null `out_wants` checked above.
        unsafe { *out_wants = u8::from(wants) };
        Ok::<(), FfiError>(())
    })) {
        Ok(Ok(())) => THING_OK,
        Ok(Err(err)) => err.status(),
        Err(_) => THING_ERR_PANIC,
    }
}

/// # Safety
/// `host` and `out_would` must be valid non-null pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_would_start_pointer_press(
    host: *const ThingHost,
    x: f32,
    y: f32,
    button: u32,
    fresh: u32,
    out_would: *mut u32,
) -> i32 {
    if !out_would.is_null() {
        // SAFETY: Non-null `out_would` checked above.
        unsafe { *out_would = 0 };
    }
    if host.is_null() || out_would.is_null() {
        return THING_ERR_NULL;
    }
    match catch_unwind(AssertUnwindSafe(|| {
        if !x.is_finite() || !y.is_finite() {
            return Err(FfiError::InvalidArg("pointer coordinates must be finite".into()));
        }
        let btn = decode_button(button)?;
        // SAFETY: Non-null pointers checked above.
        let host = unsafe { &*host };
        let would = if fresh != 0 {
            host.core.would_start_pointer_press_fresh((x, y), btn)
        } else {
            host.core.would_start_pointer_press((x, y), btn)
        };
        // SAFETY: Non-null `out_would` checked above.
        unsafe { *out_would = u32::from(would) };
        Ok::<(), FfiError>(())
    })) {
        Ok(Ok(())) => THING_OK,
        Ok(Err(err)) => err.status(),
        Err(_) => THING_ERR_PANIC,
    }
}

/// # Safety
/// `host` and `out_applied` must be valid non-null pointers; `surface_ptr` and `node_ptr` must
/// point to readable UTF-8 bytes for their lengths.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_scroll_to(
    host: *mut ThingHost,
    surface_ptr: *const u8,
    surface_len: u32,
    node_ptr: *const u8,
    node_len: u32,
    x: f32,
    y: f32,
    out_applied: *mut u32,
) -> i32 {
    if !out_applied.is_null() {
        // SAFETY: Non-null `out_applied` checked above.
        unsafe { *out_applied = 0 };
    }
    ffi_call(host, |host| {
        if out_applied.is_null() {
            return Err(FfiError::Null("out_applied is null"));
        }
        let surface = unsafe { utf8_from_raw(surface_ptr, surface_len, "surface_ptr is null")? };
        let node = unsafe { utf8_from_raw(node_ptr, node_len, "node_ptr is null")? };
        let applied = host
            .core
            .scroll_to(surface, node, x, y)
            .map_err(|e| FfiError::InvalidArg(e.to_string()))?;
        // SAFETY: Non-null `out_applied` checked above.
        unsafe { *out_applied = u32::from(applied) };
        Ok(())
    })
}

/// # Safety
/// `host` must be valid; `surface_ptr` and `transforms_ptr` (and each entry's `node_id_ptr`) must
/// point to readable memory for their lengths.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_set_node_transforms(
    host: *mut ThingHost,
    surface_ptr: *const u8,
    surface_len: u32,
    transforms_ptr: *const ThingNodeTransform,
    transforms_len: u32,
) -> i32 {
    ffi_call(host, |host| {
        let surface = unsafe { utf8_from_raw(surface_ptr, surface_len, "surface_ptr is null")? };
        let transforms =
            unsafe { slice_from_raw(transforms_ptr, transforms_len, "transforms_ptr is null")? };
        let valid_flags = THING_TRANSFORM_HAS_TRANSLATE
            | THING_TRANSFORM_HAS_Z_ORDER
            | THING_TRANSFORM_HAS_VISIBLE
            | THING_TRANSFORM_HAS_ROTATION
            | THING_TRANSFORM_HAS_SCALE;
        let mut updates = Vec::with_capacity(transforms.len());
        for t in transforms {
            if (t.flags & !valid_flags) != 0 {
                return Err(FfiError::InvalidArg("invalid transform flags".into()));
            }
            let id = unsafe { utf8_from_raw(t.node_id_ptr, t.node_id_len, "node_id_ptr is null")? };
            let ov = NodeTransformOverride {
                translate: ((t.flags & THING_TRANSFORM_HAS_TRANSLATE) != 0).then_some((t.tx, t.ty)),
                rotation_rad: ((t.flags & THING_TRANSFORM_HAS_ROTATION) != 0)
                    .then_some(t.rotation_rad),
                scale: ((t.flags & THING_TRANSFORM_HAS_SCALE) != 0)
                    .then_some((t.scale_x, t.scale_y)),
                z_order: ((t.flags & THING_TRANSFORM_HAS_Z_ORDER) != 0).then_some(t.z_order),
                visible: ((t.flags & THING_TRANSFORM_HAS_VISIBLE) != 0).then_some(t.visible != 0),
            };
            updates.push((id, ov));
        }
        host.core
            .set_node_transforms(surface, &updates)
            .map_err(|e| FfiError::InvalidArg(e.to_string()))?;
        Ok(())
    })
}

/// # Safety
/// `host` must be valid; `surface_ptr` (when `all_surfaces == 0`) and `node_ids_ptr` (when
/// `node_ids_len > 0`) must point to readable memory for their lengths.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_clear_node_transforms(
    host: *mut ThingHost,
    surface_ptr: *const u8,
    surface_len: u32,
    all_surfaces: u32,
    node_ids_ptr: *const ThingStrSlice,
    node_ids_len: u32,
) -> i32 {
    ffi_call(host, |host| {
        let surface_key = if all_surfaces != 0 {
            if surface_len > 0 {
                return Err(FfiError::InvalidArg(
                    "surface_len must be 0 when all_surfaces != 0".into(),
                ));
            }
            if node_ids_len > 0 {
                return Err(FfiError::InvalidArg(
                    "node_ids_len must be 0 when all_surfaces != 0".into(),
                ));
            }
            None
        } else {
            if surface_len == 0 {
                return Err(FfiError::InvalidArg(
                    "surface_len must be > 0 when all_surfaces == 0".into(),
                ));
            }
            Some(unsafe { utf8_from_raw(surface_ptr, surface_len, "surface_ptr is null")? })
        };
        if node_ids_len == 0 {
            host.core.clear_node_transforms(surface_key, None);
        } else {
            let slices =
                unsafe { slice_from_raw(node_ids_ptr, node_ids_len, "node_ids_ptr is null")? };
            let mut ids = Vec::with_capacity(slices.len());
            for s in slices {
                let id = unsafe { utf8_from_raw(s.ptr, s.len, "node_id slice ptr is null")? };
                if id.is_empty() {
                    return Err(FfiError::InvalidArg("node_id cannot be empty".into()));
                }
                ids.push(id);
            }
            host.core.clear_node_transforms(surface_key, Some(&ids));
        }
        Ok(())
    })
}

/// # Safety
/// `host` and `out_confirming` must be valid non-null pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_confirming(host: *mut ThingHost, out_confirming: *mut ThingConfirming) -> i32 {
    if !out_confirming.is_null() {
        // SAFETY: Non-null `out_confirming` checked above.
        unsafe { *out_confirming = ThingConfirming::default() };
    }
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
/// `host` and `out_drag` must be valid non-null pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_active_drag(
    host: *const ThingHost,
    out_drag: *mut ThingActiveDrag,
) -> i32 {
    if !out_drag.is_null() {
        // SAFETY: Non-null `out_drag` checked above.
        unsafe { *out_drag = ThingActiveDrag::default() };
    }
    if host.is_null() || out_drag.is_null() {
        return THING_ERR_NULL;
    }
    match catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Non-null pointers checked above.
        let host = unsafe { &*host };
        let packed = match host.core.active_drag_ref() {
            Some((source_node, payload, over_surface, x, y)) => {
                let (payload_ptr, payload_len) = str_ptr_len(payload)?;
                let (source_node_ptr, source_node_len) = str_ptr_len(source_node)?;
                ThingActiveDrag {
                    payload_ptr,
                    source_node_ptr,
                    active: 1,
                    over_surface: u32::from(over_surface),
                    payload_len,
                    source_node_len,
                    x,
                    y,
                }
            }
            None => ThingActiveDrag::default(),
        };
        // SAFETY: Non-null `out_drag` checked above.
        unsafe { *out_drag = packed };
        Ok::<(), FfiError>(())
    })) {
        Ok(Ok(())) => THING_OK,
        Ok(Err(err)) => err.status(),
        Err(_) => THING_ERR_PANIC,
    }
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
            command,
            source,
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
pub unsafe extern "C" fn thing_host_step(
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
        let view_ptr = host.run_step(now_ms, viewport_w, viewport_h, scale)?;
        // SAFETY: Non-null `out_frame` checked above.
        unsafe { *out_frame = view_ptr };
        Ok(())
    })
}

/// # Safety
/// `host` and `out_gpu` must be valid non-null pointers; `out_err` may be null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thing_host_compile_gpu(
    host: *mut ThingHost,
    frame_id: u64,
    completed_frame_id: u64,
    out_gpu: *mut *const ThingGpuFrameView,
    out_err: *mut ThingCompileError,
) -> i32 {
    if !out_gpu.is_null() {
        // SAFETY: Non-null `out_gpu` checked above.
        unsafe { *out_gpu = ptr::null() };
    }
    if !out_err.is_null() {
        // SAFETY: Non-null `out_err` checked above.
        unsafe { *out_err = ThingCompileError::default() };
    }
    ffi_call(host, |host| {
        if out_gpu.is_null() {
            return Err(FfiError::Null("out_gpu is null"));
        }
        match host.run_compile_gpu(frame_id, completed_frame_id) {
            Ok(gpu_ptr) => {
                // SAFETY: Non-null `out_gpu` checked above.
                unsafe { *out_gpu = gpu_ptr };
                Ok(())
            }
            Err(RunCompileError::Compile(msg, err)) => {
                if !out_err.is_null() {
                    // SAFETY: Non-null `out_err` checked above.
                    unsafe { *out_err = err };
                }
                Err(FfiError::Compile(msg))
            }
            Err(RunCompileError::Ffi(err)) => Err(err),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_cover_every_enum_modifier_and_error_arm() {
        assert_eq!(rgba_to_ffi(rgba_from_ffi(ThingRgba { r: 1, g: 2, b: 3, a: 4 })), ThingRgba { r: 1, g: 2, b: 3, a: 4 });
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

        // All 29 diagnostic codes.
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
    fn map_compile_error_covers_all_18_variants() {
        use thing_core::render::RenderIrError;
        use thing_hbgpu::EncodeError;

        let default = ThingCompileError::default();
        assert_eq!(default.kind, THING_COMPILE_ERR_NONE);

        let err_ir = map_compile_error(&CompileError::InvalidIr(RenderIrError::UnbalancedStack));
        assert_eq!(err_ir.kind, THING_COMPILE_ERR_INVALID_IR);

        let err_font_id = map_compile_error(&CompileError::UnknownFont(FontId(42)));
        assert_eq!(err_font_id.kind, THING_COMPILE_ERR_UNKNOWN_FONT);
        assert_eq!(err_font_id.font_id, 42);

        assert_eq!(
            map_compile_error(&CompileError::InvalidGeometry("bad")).kind,
            THING_COMPILE_ERR_INVALID_GEOMETRY
        );
        assert_eq!(
            map_compile_error(&CompileError::Font(FontError::InvalidAxis)).kind,
            THING_COMPILE_ERR_FONT
        );
        assert_eq!(
            map_compile_error(&CompileError::Atlas(AtlasError::InvalidConfig("cfg"))).kind,
            THING_COMPILE_ERR_ATLAS_CONFIG
        );
        assert_eq!(
            map_compile_error(&CompileError::Atlas(AtlasError::FrameNotStarted)).kind,
            THING_COMPILE_ERR_FRAME_NOT_STARTED
        );

        let err_ahead = map_compile_error(&CompileError::Atlas(AtlasError::CompletedAheadOfFrame {
            frame_id: 5,
            completed_frame_id: 9,
        }));
        assert_eq!(err_ahead.kind, THING_COMPILE_ERR_COMPLETED_AHEAD);
        assert_eq!((err_ahead.frame_id, err_ahead.completed_frame_id), (5, 9));

        let err_non_mono_frame = map_compile_error(&CompileError::Atlas(AtlasError::NonMonotonicFrameId {
            prev: 10,
            got: 8,
        }));
        assert_eq!(err_non_mono_frame.kind, THING_COMPILE_ERR_NON_MONOTONIC_FRAME);
        assert_eq!((err_non_mono_frame.prev_id, err_non_mono_frame.got_id), (10, 8));

        let err_non_mono_done = map_compile_error(&CompileError::Atlas(AtlasError::NonMonotonicCompletedFrameId {
            prev: 7,
            got: 4,
        }));
        assert_eq!(err_non_mono_done.kind, THING_COMPILE_ERR_NON_MONOTONIC_DONE);
        assert_eq!((err_non_mono_done.prev_id, err_non_mono_done.got_id), (7, 4));

        let err_reset = map_compile_error(&CompileError::Atlas(AtlasError::ResetPending {
            retiring_epoch: 2,
            wait_for_frame_id: 11,
            completed_frame_id: 6,
        }));
        assert_eq!(err_reset.kind, THING_COMPILE_ERR_RESET_PENDING);
        assert_eq!(
            (err_reset.retiring_epoch, err_reset.wait_for_frame_id, err_reset.completed_frame_id),
            (2, 11, 6)
        );

        let err_full = map_compile_error(&CompileError::Atlas(AtlasError::PersistentAtlasFull {
            needed: 120,
            free: 40,
            retiring_epoch: 3,
            wait_for_frame_id: 15,
        }));
        assert_eq!(err_full.kind, THING_COMPILE_ERR_PERSISTENT_FULL);
        assert_eq!(
            (err_full.needed, err_full.free_texels, err_full.retiring_epoch, err_full.wait_for_frame_id),
            (120, 40, 3, 15)
        );

        let err_dyn = map_compile_error(&CompileError::Atlas(AtlasError::DynamicRingFull {
            needed: 90,
            free: 12,
        }));
        assert_eq!(err_dyn.kind, THING_COMPILE_ERR_DYNAMIC_RING_FULL);
        assert_eq!((err_dyn.needed, err_dyn.free_texels), (90, 12));

        let err_blob = map_compile_error(&CompileError::Atlas(AtlasError::BlobTooLarge {
            texels: 500,
            cap: 256,
        }));
        assert_eq!(err_blob.kind, THING_COMPILE_ERR_BLOB_TOO_LARGE);
        assert_eq!((err_blob.texels, err_blob.cap), (500, 256));

        let err_oob = map_compile_error(&CompileError::Atlas(AtlasError::OutOfBounds {
            offset: 300,
            total_texels: 256,
        }));
        assert_eq!(err_oob.kind, THING_COMPILE_ERR_OUT_OF_BOUNDS);
        assert_eq!((err_oob.offset, err_oob.total_texels), (300, 256));

        assert_eq!(
            map_compile_error(&CompileError::Atlas(AtlasError::Font(FontError::UnknownFace(FaceId(1))))).kind,
            THING_COMPILE_ERR_FONT
        );
        assert_eq!(
            map_compile_error(&CompileError::Atlas(AtlasError::Encode(EncodeError::InvalidPath))).kind,
            THING_COMPILE_ERR_ENCODE
        );
    }

    #[test]
    fn decode_atlas_config_and_shader_args_validate_boundaries() {
        let valid_linear = ThingAtlasConfig {
            total_texels: 1024,
            persistent_texels: 768,
            reset_watermark_texels: 512,
            layout: THING_ATLAS_LAYOUT_LINEAR,
            tex2d_width: 0,
            texel_format: THING_ATLAS_FORMAT_RGBA32I,
        };
        assert_eq!(
            decode_atlas_config(&valid_linear).unwrap(),
            AtlasConfig {
                total_texels: 1024,
                persistent_texels: 768,
                reset_watermark_texels: 512,
                layout: AtlasLayout::Linear,
                texel_format: AtlasTexelFormat::Rgba32I,
            }
        );
        let valid_tex2d = ThingAtlasConfig {
            layout: THING_ATLAS_LAYOUT_TEX2D,
            tex2d_width: 64,
            texel_format: THING_ATLAS_FORMAT_RGBA16I,
            ..valid_linear
        };
        assert_eq!(
            decode_atlas_config(&valid_tex2d).unwrap().layout,
            AtlasLayout::Tex2D { width: 64 }
        );

        let bad_layout = ThingAtlasConfig { layout: 2, ..valid_linear };
        assert!(matches!(decode_atlas_config(&bad_layout), Err(FfiError::InvalidArg(_))));

        let bad_fmt = ThingAtlasConfig { texel_format: 2, ..valid_linear };
        assert!(matches!(decode_atlas_config(&bad_fmt), Err(FfiError::InvalidArg(_))));

        let bad_linear_w = ThingAtlasConfig { tex2d_width: 64, ..valid_linear };
        assert!(matches!(decode_atlas_config(&bad_linear_w), Err(FfiError::InvalidArg(_))));

        assert_eq!(
            decode_shader_args(THING_SHADER_STAGE_FRAGMENT, THING_SHADER_KIND_SHARED, THING_SHADER_LANG_HLSL).unwrap(),
            (ShaderStage::Fragment, ShaderKind::Shared, ShaderLang::Hlsl)
        );
        // Reject unsupported shader lang (>= 3) and invalid stage/kind.
        assert!(matches!(decode_shader_args(0, 0, 3), Err(FfiError::InvalidArg(_))));
        assert!(matches!(decode_shader_args(2, 0, 0), Err(FfiError::InvalidArg(_))));
        assert!(matches!(decode_shader_args(0, 3, 0), Err(FfiError::InvalidArg(_))));
    }

    #[test]
    fn pack_gpu_frame_projects_all_gpu_tables_and_delta() {
        use thing_hbgpu::{AtlasChunk, GpuBatch, GpuClipRect, GpuEmbed, GpuImage, GpuInstance};
        use thing_core::render::GradientStop;

        let mut host = ThingHost::new(
            "test".into(),
            1000,
            0,
            0,
            AtlasConfig {
                total_texels: 1024,
                persistent_texels: 768,
                reset_watermark_texels: 512,
                layout: AtlasLayout::Tex2D { width: 64 },
                texel_format: AtlasTexelFormat::Rgba16I,
            },
        )
        .unwrap();

        let frame = GpuFrame {
            atlas_layout: AtlasLayout::Tex2D { width: 64 },
            atlas_epoch: 3,
            batches: vec![GpuBatch {
                kind: GpuBatchKind::HbGpuPaint,
                start: 0,
                count: 1,
                atlas_epoch: 3,
                scissor: Some(Rect { x: 1.0, y: 2.0, w: 30.0, h: 40.0 }),
                clip_id: Some(0),
            }],
            instances: vec![GpuInstance {
                bounds: [0.0, 0.0, 10.0, 10.0],
                radii: [1.0, 2.0, 3.0, 4.0],
                transform: Affine2D::IDENTITY,
                color: [1.0, 0.5, 0.25, 1.0],
                opacity: 0.75,
                stroke_width: 0.0,
                shadow_blur_px: 2.0,
                atlas_offset: 12,
                flags: THING_GPU_INSTANCE_FLAG_SHADOW | THING_GPU_INSTANCE_FLAG_RADIAL_GRADIENT,
                data_offset: 0,
                data_len: 1,
                gradient: [5.0, 6.0, 7.0, 0.0],
            }],
            clips: vec![GpuClipRect {
                rect: Rect { x: 0.0, y: 0.0, w: 20.0, h: 20.0 },
                radii: CornerRadii::uniform(4.0),
                inv_transform: Affine2D::IDENTITY,
                parent: None,
            }],
            stops: vec![GradientStop {
                offset: 0.5,
                color: rgba_from_ffi(ThingRgba { r: 10, g: 20, b: 30, a: 255 }),
            }],
            strings: "asset://a".into(),
            images: vec![GpuImage {
                uri: thing_core::render::IrSpan::new(0, 9),
                alt: thing_core::render::IrSpan::EMPTY,
            }],
            embeds: vec![GpuEmbed {
                slot_kind: thing_core::render::IrSpan::new(0, 5),
                slot_id: thing_core::render::IrSpan::new(8, 1),
            }],
            bitmap_uploads: Vec::new(),
            bitmap_staging: Vec::new(),
        };

        let staging = [0xAAu8; 16];
        let chunks = [AtlasChunk {
            dst_texel_offset: 12,
            texel_len: 2,
            byte_offset: 0,
            byte_len: 16,
        }];
        host.gpu_chunks.extend(chunks.iter().map(|c| ThingAtlasChunk {
            dst_texel_offset: c.dst_texel_offset,
            texel_len: c.texel_len,
            byte_offset: c.byte_offset,
            byte_len: c.byte_len,
        }));
        let view_ptr = host
            .pack_gpu_frame(
                frame,
                ThingAtlasDelta {
                    chunks_ptr: ptr::null(),
                    staging_bytes_ptr: staging.as_ptr(),
                    epoch: 3,
                    frame_id: 9,
                    chunks_len: 0,
                    staging_bytes_len: staging.len() as u32,
                    full_reset: 1,
                    texel_format: THING_ATLAS_FORMAT_RGBA16I,
                },
            )
            .unwrap();

        let view = unsafe { &*view_ptr };
        assert_eq!(view.atlas_epoch, 3);
        assert_eq!(view.atlas_layout, THING_ATLAS_LAYOUT_TEX2D);
        assert_eq!(view.atlas_tex2d_width, 64);
        assert_eq!(view.batches_len, 1);
        assert_eq!(view.instances_len, 1);
        assert_eq!(view.clips_len, 1);
        assert_eq!(view.stops_len, 1);
        assert_eq!(view.strings_len, 9);
        assert_eq!(view.images_len, 1);
        assert_eq!(view.embeds_len, 1);
        assert_eq!(view.atlas_delta.epoch, 3);
        assert_eq!(view.atlas_delta.frame_id, 9);
        assert_eq!(view.atlas_delta.full_reset, 1);
        assert_eq!(view.atlas_delta.texel_format, THING_ATLAS_FORMAT_RGBA16I);
        assert_eq!(view.atlas_delta.chunks_len, 1);
        assert_eq!(view.atlas_delta.staging_bytes_len, 16);
        let inst = unsafe { &*view.instances_ptr };
        assert_eq!(inst.gradient, [5.0, 6.0, 7.0, 0.0]);
        assert_eq!(inst.opacity, 0.75);
        assert_eq!(inst.clip_id, 0);
        assert_eq!(inst.flags, THING_GPU_INSTANCE_FLAG_SHADOW | THING_GPU_INSTANCE_FLAG_RADIAL_GRADIENT);
        let clip = unsafe { &*view.clips_ptr };
        assert_eq!(clip.parent, -1);
        let stop = unsafe { &*view.stops_ptr };
        assert_eq!(stop.offset, 0.5);
        assert!((stop.color[0] - 10.0 / 255.0).abs() < 1e-6);
    }
}

