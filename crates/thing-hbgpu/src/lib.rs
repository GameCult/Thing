use std::collections::{HashMap, VecDeque};
use std::ffi::CStr;
use std::os::raw::c_char;
use std::ptr::{self, NonNull};

pub mod gpu_frame;
pub mod measure;

pub use gpu_frame::{
    CompileError, CompiledFrame, GpuBatch, GpuBatchKind, GpuBitmapUpload, GpuClipRect, GpuEmbed,
    GpuFrame, GpuFrameCompiler, GpuImage, GpuInstance, GPU_INSTANCE_FLAG_FAUX_BOLD,
    GPU_INSTANCE_FLAG_RADIAL_GRADIENT, GPU_INSTANCE_FLAG_SHADOW, packed,
};

/// Canonical composite UI WGSL shader source shared by `thing-native` and `thing-ffi`.
pub const UI_SHADER_WGSL: &str = include_str!("../shaders/hbgpu.wgsl");
pub use measure::{
    FallbackFont, FontFallbackChain, HbGpuMeasure, RichSpan, ShapeParagraph, ShapedLine,
    ShapedLineGlyph, ShapedParagraph, ShapedRun, TextLineMetrics,
};

// ============================================================================
// Native FFI bindings (private to crate)
// ============================================================================

#[repr(C)]
struct ThingHbFace {
    _private: [u8; 0],
}

#[repr(C)]
struct ThingHbFont {
    _private: [u8; 0],
}

#[repr(C)]
struct ThingHbEncoder {
    _private: [u8; 0],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ThingHbAxis {
    tag: u32,
    value: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ThingHbFeature {
    tag: u32,
    value: u32,
    start: u32,
    end: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ThingHbFontMetrics {
    upem: i32,
    ascender: i32,
    descender: i32,
    line_gap: i32,
    cap_height: i32,
    x_height: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ThingHbExtents {
    min_x: i32,
    min_y: i32,
    max_x: i32,
    max_y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ThingHbShapedGlyph {
    glyph_id: u32,
    cluster: u32,
    x_adv: i32,
    y_adv: i32,
    x_off: i32,
    y_off: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ThingHbPathCmd {
    verb: u32,
    args: [f32; 9],
}

const THING_HB_STAGE_VERTEX: u32 = 0;
const THING_HB_STAGE_FRAGMENT: u32 = 1;

const THING_HB_SHADER_SHARED: u32 = 0;
const THING_HB_SHADER_DRAW: u32 = 1;
const THING_HB_SHADER_PAINT: u32 = 2;

const THING_HB_LANG_GLSL: u32 = 0;
const THING_HB_LANG_HLSL: u32 = 1;
const THING_HB_LANG_MSL: u32 = 2;

const THING_HB_DIR_LTR: u32 = 0;
const THING_HB_DIR_RTL: u32 = 1;

const THING_HB_VERB_MOVE_TO: u32 = 0;
const THING_HB_VERB_LINE_TO: u32 = 1;
const THING_HB_VERB_QUAD_TO: u32 = 2;
const THING_HB_VERB_CUBIC_TO: u32 = 3;
const THING_HB_VERB_CLOSE: u32 = 4;
const THING_HB_VERB_LINE: u32 = 5;
const THING_HB_VERB_RECT: u32 = 6;
const THING_HB_VERB_CIRCLE: u32 = 7;
const THING_HB_VERB_ROUNDED_RECT: u32 = 8;
const THING_HB_VERB_ARC: u32 = 9;

unsafe extern "C" {
    fn thing_hb_version_string() -> *const c_char;
    fn thing_hb_shader_source(stage: u32, kind: u32, lang: u32) -> *const c_char;

    fn thing_hb_face_create(data: *const u8, len: u32, face_index: u32) -> *mut ThingHbFace;
    fn thing_hb_face_destroy(face: *mut ThingHbFace);
    fn thing_hb_face_get_upem(face: *const ThingHbFace) -> u32;
    fn thing_hb_face_get_count(data: *const u8, len: u32) -> u32;

    fn thing_hb_font_create(face: *mut ThingHbFace) -> *mut ThingHbFont;
    fn thing_hb_font_destroy(font: *mut ThingHbFont);
    fn thing_hb_font_set_variations(font: *mut ThingHbFont, axes: *const ThingHbAxis, count: u32);
    fn thing_hb_font_get_metrics(font: *mut ThingHbFont, out_metrics: *mut ThingHbFontMetrics);
    fn thing_hb_font_nominal_glyph(font: *mut ThingHbFont, unicode: u32) -> u32;

    fn thing_hb_shape_utf8(
        font: *mut ThingHbFont,
        utf8: *const u8,
        len: u32,
        direction: u32,
        script_tag: u32,
        feats: *const ThingHbFeature,
        n_feats: u32,
        out: *mut ThingHbShapedGlyph,
        cap: u32,
    ) -> u32;

    fn thing_hb_encoder_create() -> *mut ThingHbEncoder;
    fn thing_hb_encoder_destroy(enc: *mut ThingHbEncoder);

    fn thing_hb_encode_glyph(
        enc: *mut ThingHbEncoder,
        font: *mut ThingHbFont,
        glyph_id: u32,
        out_rgba16i: *mut i16,
        cap_texels: u32,
        out_ext: *mut ThingHbExtents,
    ) -> i32;

    fn thing_hb_encode_paint_glyph(
        enc: *mut ThingHbEncoder,
        font: *mut ThingHbFont,
        glyph_id: u32,
        palette: u32,
        out_rgba16i: *mut i16,
        cap_texels: u32,
        out_ext: *mut ThingHbExtents,
    ) -> i32;

    fn thing_hb_encode_path(
        enc: *mut ThingHbEncoder,
        design_upem: u32,
        cmds: *const ThingHbPathCmd,
        n_cmds: u32,
        out_rgba16i: *mut i16,
        cap_texels: u32,
        out_ext: *mut ThingHbExtents,
    ) -> i32;
}

// ============================================================================
// Public Types
// ============================================================================

pub use thing_core::layout::{FontAxis, FontFeature, FontTag, TextDir};
pub use thing_text::{
    FaceId, FontError, FontMetrics, QuantizedAxes, QuantizedAxis, ShapedGlyph, merge_axes,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncodedExtents {
    pub min_x: i16,
    pub min_y: i16,
    pub max_x: i16,
    pub max_y: i16,
    pub upem: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EncodeError {
    InvalidScale(u16),
    InvalidPath,
    ExtentsOverflow,
    BackendFailure(i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderStage {
    Vertex,
    Fragment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderKind {
    Shared,
    Draw,
    Paint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderLang {
    Glsl,
    Hlsl,
    Msl,
}

/// Returns upstream HarfBuzz 15.2.0 shader source verbatim. Caller prepends `#define HB_GPU_NO_MSAA`.
pub fn shader_source(stage: ShaderStage, kind: ShaderKind, lang: ShaderLang) -> Option<&'static str> {
    let c_stage = match stage {
        ShaderStage::Vertex => THING_HB_STAGE_VERTEX,
        ShaderStage::Fragment => THING_HB_STAGE_FRAGMENT,
    };
    let c_kind = match kind {
        ShaderKind::Shared => THING_HB_SHADER_SHARED,
        ShaderKind::Draw => THING_HB_SHADER_DRAW,
        ShaderKind::Paint => THING_HB_SHADER_PAINT,
    };
    let c_lang = match lang {
        ShaderLang::Glsl => THING_HB_LANG_GLSL,
        ShaderLang::Hlsl => THING_HB_LANG_HLSL,
        ShaderLang::Msl => THING_HB_LANG_MSL,
    };

    let ptr = unsafe { thing_hb_shader_source(c_stage, c_kind, c_lang) };
    if ptr.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(ptr) }.to_str().ok()
}

pub fn harfbuzz_version() -> &'static str {
    let ptr = unsafe { thing_hb_version_string() };
    if ptr.is_null() {
        return "";
    }
    unsafe { CStr::from_ptr(ptr) }.to_str().unwrap_or("")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtlasTexelFormat {
    Rgba16I,
    Rgba32I,
}

impl AtlasTexelFormat {
    pub const fn bytes_per_texel(self) -> u32 {
        match self {
            Self::Rgba16I => 8,
            Self::Rgba32I => 16,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtlasLayout {
    Linear,
    Tex2D { width: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtlasConfig {
    pub total_texels: u32,
    pub persistent_texels: u32,
    pub reset_watermark_texels: u32,
    pub layout: AtlasLayout,
    pub texel_format: AtlasTexelFormat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtlasChunk {
    pub dst_texel_offset: u32,
    pub texel_len: u32,
    pub byte_offset: u32,
    pub byte_len: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct AtlasDelta<'a> {
    pub epoch: u64,
    pub frame_id: u64,
    pub full_reset: bool,
    pub texel_format: AtlasTexelFormat,
    pub chunks: &'a [AtlasChunk],
    pub staging_bytes: &'a [u8],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlobRef {
    pub atlas_offset: u32,
    pub texel_len: u32,
    pub epoch: u64,
    pub is_dynamic: bool,
    pub extents: EncodedExtents,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BeginFrameOutcome {
    Active { epoch: u64 },
    Reset { new_epoch: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AtlasError {
    InvalidConfig(&'static str),
    FrameNotStarted,
    CompletedAheadOfFrame {
        frame_id: u64,
        completed_frame_id: u64,
    },
    NonMonotonicFrameId {
        prev: u64,
        got: u64,
    },
    NonMonotonicCompletedFrameId {
        prev: u64,
        got: u64,
    },
    ResetPending {
        retiring_epoch: u64,
        wait_for_frame_id: u64,
        completed_frame_id: u64,
    },
    PersistentAtlasFull {
        needed: u32,
        free: u32,
        retiring_epoch: u64,
        wait_for_frame_id: u64,
    },
    DynamicRingFull {
        needed: u32,
        free: u32,
    },
    BlobTooLarge {
        texels: u32,
        cap: u32,
    },
    OutOfBounds {
        offset: u32,
        total_texels: u32,
    },
    Font(FontError),
    Encode(EncodeError),
}

impl From<FontError> for AtlasError {
    fn from(err: FontError) -> Self {
        Self::Font(err)
    }
}

impl From<EncodeError> for AtlasError {
    fn from(err: EncodeError) -> Self {
        Self::Encode(err)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCmd {
    /// Filled raw outline verbs (caller owns winding/non-overlap; hb-gpu.h:137-143).
    /// HB_GPU_UNITS_PER_EM = 4 gives vertex coord bound [-8192.0, +8191.75] (16-bit Q2).
    MoveTo { x: f32, y: f32 },
    LineTo { x: f32, y: f32 },
    QuadTo { cx: f32, cy: f32, x: f32, y: f32 },
    CubicTo { c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32 },
    Close,
    /// Single tapered line segment (hb_draw_line; zero self-overlap).
    Line { x0: f32, y0: f32, w0: f32, x1: f32, y1: f32, w1: f32, square_cap: bool },
    /// Analytic opposite-winding non-overlapping contours (`Some(sw)` with `sw <= 0.0 || !sw.is_finite()` -> `Err(InvalidPath)`).
    Rect { x: f32, y: f32, w: f32, h: f32, stroke_width: Option<f32> },
    Circle { cx: f32, cy: f32, r: f32, stroke_width: Option<f32> },
    /// Y-up `y = min_y` (bottom-left `(x, y)` to `(x+w, y+h)`); CSS §5.5 radius-sum clamp; centered stroke +/- sw/2; `sw >= min(w,h)` falls back to filled.
    RoundedRect { x: f32, y: f32, w: f32, h: f32, radii: [f32; 4], stroke_width: Option<f32> },
    /// Negative sweep normalized CCW; `|sweep| >= 2π` becomes full ring; `r - sw/2 <= 0` becomes filled sector.
    Arc { cx: f32, cy: f32, radius: f32, start_rad: f32, end_rad: f32, stroke_width: f32 },
}

// ============================================================================
// Helpers
// ============================================================================

fn check_extents(ext: ThingHbExtents, upem: u16) -> Result<EncodedExtents, EncodeError> {
    let min_x = i16::try_from(ext.min_x).map_err(|_| EncodeError::ExtentsOverflow)?;
    let min_y = i16::try_from(ext.min_y).map_err(|_| EncodeError::ExtentsOverflow)?;
    let max_x = i16::try_from(ext.max_x).map_err(|_| EncodeError::ExtentsOverflow)?;
    let max_y = i16::try_from(ext.max_y).map_err(|_| EncodeError::ExtentsOverflow)?;
    Ok(EncodedExtents {
        min_x,
        min_y,
        max_x,
        max_y,
        upem,
    })
}

fn validate_opt_stroke(sw: Option<f32>) -> Result<f32, EncodeError> {
    match sw {
        None => Ok(-1.0),
        Some(v) => {
            if v <= 0.0 || !v.is_finite() {
                Err(EncodeError::InvalidPath)
            } else {
                Ok(v)
            }
        }
    }
}

fn encode_path_cmd(cmd: &PathCmd) -> Result<ThingHbPathCmd, EncodeError> {
    match *cmd {
        PathCmd::MoveTo { x, y } => {
            if !x.is_finite() || !y.is_finite() {
                return Err(EncodeError::InvalidPath);
            }
            Ok(ThingHbPathCmd {
                verb: THING_HB_VERB_MOVE_TO,
                args: [x, y, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            })
        }
        PathCmd::LineTo { x, y } => {
            if !x.is_finite() || !y.is_finite() {
                return Err(EncodeError::InvalidPath);
            }
            Ok(ThingHbPathCmd {
                verb: THING_HB_VERB_LINE_TO,
                args: [x, y, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            })
        }
        PathCmd::QuadTo { cx, cy, x, y } => {
            if !cx.is_finite() || !cy.is_finite() || !x.is_finite() || !y.is_finite() {
                return Err(EncodeError::InvalidPath);
            }
            Ok(ThingHbPathCmd {
                verb: THING_HB_VERB_QUAD_TO,
                args: [cx, cy, x, y, 0.0, 0.0, 0.0, 0.0, 0.0],
            })
        }
        PathCmd::CubicTo {
            c1x,
            c1y,
            c2x,
            c2y,
            x,
            y,
        } => {
            if !c1x.is_finite()
                || !c1y.is_finite()
                || !c2x.is_finite()
                || !c2y.is_finite()
                || !x.is_finite()
                || !y.is_finite()
            {
                return Err(EncodeError::InvalidPath);
            }
            Ok(ThingHbPathCmd {
                verb: THING_HB_VERB_CUBIC_TO,
                args: [c1x, c1y, c2x, c2y, x, y, 0.0, 0.0, 0.0],
            })
        }
        PathCmd::Close => Ok(ThingHbPathCmd {
            verb: THING_HB_VERB_CLOSE,
            args: [0.0; 9],
        }),
        PathCmd::Line {
            x0,
            y0,
            w0,
            x1,
            y1,
            w1,
            square_cap,
        } => {
            if !x0.is_finite()
                || !y0.is_finite()
                || !w0.is_finite()
                || w0 < 0.0
                || !x1.is_finite()
                || !y1.is_finite()
                || !w1.is_finite()
                || w1 < 0.0
            {
                return Err(EncodeError::InvalidPath);
            }
            Ok(ThingHbPathCmd {
                verb: THING_HB_VERB_LINE,
                args: [
                    x0,
                    y0,
                    w0,
                    x1,
                    y1,
                    w1,
                    if square_cap { 1.0 } else { 0.0 },
                    0.0,
                    0.0,
                ],
            })
        }
        PathCmd::Rect {
            x,
            y,
            w,
            h,
            stroke_width,
        } => {
            if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
                return Err(EncodeError::InvalidPath);
            }
            let sw = validate_opt_stroke(stroke_width)?;
            Ok(ThingHbPathCmd {
                verb: THING_HB_VERB_RECT,
                args: [x, y, w, h, sw, 0.0, 0.0, 0.0, 0.0],
            })
        }
        PathCmd::Circle {
            cx,
            cy,
            r,
            stroke_width,
        } => {
            if !cx.is_finite() || !cy.is_finite() || !r.is_finite() || r <= 0.0 {
                return Err(EncodeError::InvalidPath);
            }
            let sw = validate_opt_stroke(stroke_width)?;
            Ok(ThingHbPathCmd {
                verb: THING_HB_VERB_CIRCLE,
                args: [cx, cy, r, sw, 0.0, 0.0, 0.0, 0.0, 0.0],
            })
        }
        PathCmd::RoundedRect {
            x,
            y,
            w,
            h,
            radii,
            stroke_width,
        } => {
            if !x.is_finite()
                || !y.is_finite()
                || !w.is_finite()
                || !h.is_finite()
                || radii.iter().any(|r| !r.is_finite())
            {
                return Err(EncodeError::InvalidPath);
            }
            let sw = validate_opt_stroke(stroke_width)?;
            Ok(ThingHbPathCmd {
                verb: THING_HB_VERB_ROUNDED_RECT,
                args: [x, y, w, h, radii[0], radii[1], radii[2], radii[3], sw],
            })
        }
        PathCmd::Arc {
            cx,
            cy,
            radius,
            start_rad,
            end_rad,
            stroke_width,
        } => {
            if !cx.is_finite()
                || !cy.is_finite()
                || !radius.is_finite()
                || radius <= 0.0
                || !start_rad.is_finite()
                || !end_rad.is_finite()
                || !stroke_width.is_finite()
                || stroke_width <= 0.0
            {
                return Err(EncodeError::InvalidPath);
            }
            Ok(ThingHbPathCmd {
                verb: THING_HB_VERB_ARC,
                args: [cx, cy, radius, start_rad, end_rad, stroke_width, 0.0, 0.0, 0.0],
            })
        }
    }
}

// ============================================================================
// HbGpuEncoder
// ============================================================================

pub struct HbGpuEncoder {
    raw: NonNull<ThingHbEncoder>,
}

unsafe impl Send for HbGpuEncoder {}

impl HbGpuEncoder {
    pub fn new() -> Result<Self, EncodeError> {
        let ptr = unsafe { thing_hb_encoder_create() };
        NonNull::new(ptr)
            .map(|raw| Self { raw })
            .ok_or(EncodeError::BackendFailure(-1))
    }

    /// `design_upem` must be in `1..=32767`. Calls `hb_gpu_draw_set_scale(design_upem, design_upem)`.
    pub fn encode_path(
        &mut self,
        design_upem: u16,
        cmds: &[PathCmd],
        dst_rgba16i: &mut Vec<i16>,
    ) -> Result<EncodedExtents, EncodeError> {
        if design_upem == 0 || design_upem > 32767 {
            return Err(EncodeError::InvalidScale(design_upem));
        }
        if cmds.is_empty() {
            return Err(EncodeError::InvalidPath);
        }

        let mut c_cmds = Vec::with_capacity(cmds.len());
        for cmd in cmds {
            c_cmds.push(encode_path_cmd(cmd)?);
        }

        dst_rgba16i.clear();
        let initial_cap_texels = (dst_rgba16i.capacity() / 4).max(256);
        dst_rgba16i.resize(initial_cap_texels * 4, 0);

        let mut ext = ThingHbExtents::default();
        let n_cmds = u32::try_from(c_cmds.len()).map_err(|_| EncodeError::InvalidPath)?;
        let mut written = unsafe {
            thing_hb_encode_path(
                self.raw.as_ptr(),
                design_upem as u32,
                c_cmds.as_ptr(),
                n_cmds,
                dst_rgba16i.as_mut_ptr(),
                initial_cap_texels as u32,
                &mut ext,
            )
        };

        if written < -1 {
            let needed = (-written) as usize;
            dst_rgba16i.resize(needed * 4, 0);
            written = unsafe {
                thing_hb_encode_path(
                    self.raw.as_ptr(),
                    design_upem as u32,
                    c_cmds.as_ptr(),
                    n_cmds,
                    dst_rgba16i.as_mut_ptr(),
                    needed as u32,
                    &mut ext,
                )
            };
        }

        if written < 0 {
            dst_rgba16i.clear();
            check_extents(ext, design_upem)?;
            return Err(EncodeError::InvalidPath);
        }

        dst_rgba16i.truncate((written as usize) * 4);
        if written == 0 {
            return Ok(EncodedExtents {
                min_x: 0,
                min_y: 0,
                max_x: 0,
                max_y: 0,
                upem: design_upem,
            });
        }

        check_extents(ext, design_upem)
    }
}

impl Drop for HbGpuEncoder {
    fn drop(&mut self) {
        unsafe {
            thing_hb_encoder_destroy(self.raw.as_ptr());
        }
    }
}

// ============================================================================
// HbFontStore
// ============================================================================

pub const MAX_VARIED_ENTRIES: usize = 256;

struct VariantEntry {
    font: NonNull<ThingHbFont>,
    last_used: u64,
}

struct FaceEntry {
    raw_face: NonNull<ThingHbFace>,
    bytes: Box<[u8]>,
    face_index: u32,
    upem: u16,
    has_bitmap_strikes: bool,
    variants: HashMap<QuantizedAxes, VariantEntry>,
    access_seq: u64,
}

impl Drop for FaceEntry {
    fn drop(&mut self) {
        for (_, entry) in self.variants.drain() {
            unsafe {
                thing_hb_font_destroy(entry.font.as_ptr());
            }
        }
        unsafe {
            thing_hb_face_destroy(self.raw_face.as_ptr());
        }
    }
}

pub struct HbFontStore {
    faces: Vec<FaceEntry>,
    shape_scratch: Vec<ThingHbShapedGlyph>,
}

unsafe impl Send for HbFontStore {}

impl Default for HbFontStore {
    fn default() -> Self {
        Self::new()
    }
}

impl HbFontStore {
    pub fn new() -> Self {
        Self {
            faces: Vec::new(),
            shape_scratch: Vec::new(),
        }
    }

    pub fn register_face(&mut self, bytes: &[u8], face_index: u32) -> Result<FaceId, FontError> {
        let len_u32 = u32::try_from(bytes.len()).map_err(|_| FontError::InvalidFont)?;
        if len_u32 == 0 {
            return Err(FontError::InvalidFont);
        }

        for (idx, entry) in self.faces.iter().enumerate() {
            if entry.face_index == face_index && entry.bytes.as_ref() == bytes {
                return Ok(FaceId(idx as u32));
            }
        }

        let face_count = unsafe { thing_hb_face_get_count(bytes.as_ptr(), len_u32) };
        if face_count == 0 {
            return Err(FontError::InvalidFont);
        }
        if face_index >= face_count {
            return Err(FontError::InvalidFaceIndex);
        }

        let raw_face = unsafe { thing_hb_face_create(bytes.as_ptr(), len_u32, face_index) };
        let Some(raw_face) = NonNull::new(raw_face) else {
            return Err(FontError::InvalidFont);
        };

        let upem_u32 = unsafe { thing_hb_face_get_upem(raw_face.as_ptr()) };
        let Ok(upem) = u16::try_from(upem_u32) else {
            unsafe { thing_hb_face_destroy(raw_face.as_ptr()) };
            return Err(FontError::InvalidFont);
        };
        if upem == 0 {
            unsafe { thing_hb_face_destroy(raw_face.as_ptr()) };
            return Err(FontError::InvalidFont);
        }

        let has_bitmap_strikes = thing_text::emoji::has_bitmap_strikes(bytes, face_index);
        let id = FaceId(self.faces.len() as u32);
        self.faces.push(FaceEntry {
            raw_face,
            bytes: bytes.to_vec().into_boxed_slice(),
            face_index,
            upem,
            has_bitmap_strikes,
            variants: HashMap::new(),
            access_seq: 0,
        });
        Ok(id)
    }

    fn get_or_create_font(
        &mut self,
        face: FaceId,
        axes: &[FontAxis],
    ) -> Result<(NonNull<ThingHbFont>, u16), FontError> {
        let q_axes = QuantizedAxes::from_axes(axes)?;
        let entry = self
            .faces
            .get_mut(face.0 as usize)
            .ok_or(FontError::UnknownFace(face))?;
        let upem = entry.upem;

        entry.access_seq = entry.access_seq.wrapping_add(1);
        let seq = entry.access_seq;
        if let Some(variant) = entry.variants.get_mut(&q_axes) {
            variant.last_used = seq;
            return Ok((variant.font, upem));
        }

        let raw_font = unsafe { thing_hb_font_create(entry.raw_face.as_ptr()) };
        let Some(font) = NonNull::new(raw_font) else {
            return Err(FontError::InvalidFont);
        };

        let c_axes: Vec<ThingHbAxis> = q_axes
            .as_slice()
            .iter()
            .map(|qa| ThingHbAxis {
                tag: qa.tag.to_be_u32(),
                value: (qa.q_value as f32) / 16.0,
            })
            .collect();

        unsafe {
            thing_hb_font_set_variations(
                font.as_ptr(),
                if c_axes.is_empty() {
                    ptr::null()
                } else {
                    c_axes.as_ptr()
                },
                c_axes.len() as u32,
            );
        }

        if entry.variants.len() >= MAX_VARIED_ENTRIES
            && let Some(victim_key) = entry
                .variants
                .iter()
                .min_by_key(|(_, v)| v.last_used)
                .map(|(k, _)| k.clone())
            && let Some(victim) = entry.variants.remove(&victim_key)
        {
            // Safe to destroy immediately: `get_or_create_font` takes `&mut self` and every
            // caller consumes the returned `ThingHbFont` handle synchronously without storing it.
            unsafe {
                thing_hb_font_destroy(victim.font.as_ptr());
            }
        }

        entry.variants.insert(
            q_axes,
            VariantEntry {
                font,
                last_used: seq,
            },
        );
        Ok((font, upem))
    }

    pub fn face_upem(&self, face: FaceId) -> Result<u16, FontError> {
        self.faces
            .get(face.0 as usize)
            .map(|entry| entry.upem)
            .ok_or(FontError::UnknownFace(face))
    }

    pub fn face_bytes(&self, face: FaceId) -> Option<(&[u8], u32)> {
        self.faces
            .get(face.0 as usize)
            .map(|entry| (entry.bytes.as_ref(), entry.face_index))
    }

    pub fn face_has_bitmap_strikes(&self, face: FaceId) -> Result<bool, FontError> {
        self.faces
            .get(face.0 as usize)
            .map(|entry| entry.has_bitmap_strikes)
            .ok_or(FontError::UnknownFace(face))
    }

    pub fn has_axis(&self, face: FaceId, tag: FontTag) -> Result<bool, FontError> {
        let entry = self
            .faces
            .get(face.0 as usize)
            .ok_or(FontError::UnknownFace(face))?;
        Ok(thing_text::emoji::has_axis(&entry.bytes, entry.face_index, tag))
    }

    pub fn has_color_glyph(&self, face: FaceId, glyph_id: u32) -> bool {
        self.faces.get(face.0 as usize).is_some_and(|entry| {
            thing_text::emoji::has_color_glyph(&entry.bytes, entry.face_index, glyph_id)
        })
    }

    pub fn nominal_glyph(
        &mut self,
        face: FaceId,
        axes: &[FontAxis],
        ch: char,
    ) -> Result<Option<u32>, FontError> {
        let (font, _) = self.get_or_create_font(face, axes)?;
        let gid = unsafe { thing_hb_font_nominal_glyph(font.as_ptr(), ch as u32) };
        Ok((gid != 0).then_some(gid))
    }

    pub fn font_metrics(
        &mut self,
        face: FaceId,
        axes: &[FontAxis],
    ) -> Result<FontMetrics, FontError> {
        let (font, upem) = self.get_or_create_font(face, axes)?;
        let mut raw = ThingHbFontMetrics::default();
        unsafe {
            thing_hb_font_get_metrics(font.as_ptr(), &mut raw);
        }
        Ok(FontMetrics {
            upem,
            ascender: raw.ascender as f32,
            descender: raw.descender as f32,
            line_gap: raw.line_gap as f32,
            cap_height: raw.cap_height as f32,
            x_height: raw.x_height as f32,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn shape_utf8(
        &mut self,
        face: FaceId,
        axes: &[FontAxis],
        text: &str,
        dir: TextDir,
        script: FontTag,
        features: &[FontFeature],
        out: &mut Vec<ShapedGlyph>,
    ) -> Result<(), FontError> {
        out.clear();
        let (font, _) = self.get_or_create_font(face, axes)?;
        if text.is_empty() {
            return Ok(());
        }
        let len_u32 = u32::try_from(text.len()).map_err(|_| FontError::InvalidFont)?;
        let c_dir = match dir {
            TextDir::Ltr => THING_HB_DIR_LTR,
            TextDir::Rtl => THING_HB_DIR_RTL,
        };

        let c_feats: Vec<ThingHbFeature> = features
            .iter()
            .map(|f| ThingHbFeature {
                tag: f.tag.to_be_u32(),
                value: f.value,
                start: f.start,
                end: f.end,
            })
            .collect();
        let feats_ptr = if c_feats.is_empty() {
            ptr::null()
        } else {
            c_feats.as_ptr()
        };
        let n_feats = u32::try_from(c_feats.len()).unwrap_or(u32::MAX);

        let initial_cap = self.shape_scratch.capacity().max(text.len()).max(16);
        self.shape_scratch
            .resize(initial_cap, ThingHbShapedGlyph::default());

        let mut count = unsafe {
            thing_hb_shape_utf8(
                font.as_ptr(),
                text.as_ptr(),
                len_u32,
                c_dir,
                script.to_be_u32(),
                feats_ptr,
                n_feats,
                self.shape_scratch.as_mut_ptr(),
                initial_cap as u32,
            )
        };

        if (count as usize) > initial_cap {
            self.shape_scratch
                .resize(count as usize, ThingHbShapedGlyph::default());
            count = unsafe {
                thing_hb_shape_utf8(
                    font.as_ptr(),
                    text.as_ptr(),
                    len_u32,
                    c_dir,
                    script.to_be_u32(),
                    feats_ptr,
                    n_feats,
                    self.shape_scratch.as_mut_ptr(),
                    count,
                )
            };
        }

        let n = count as usize;
        out.reserve(n);
        for g in &self.shape_scratch[..n] {
            out.push(ShapedGlyph {
                glyph_id: g.glyph_id,
                cluster: g.cluster,
                x_adv: g.x_adv,
                y_adv: g.y_adv,
                x_off: g.x_off,
                y_off: g.y_off,
            });
        }
        Ok(())
    }

    pub fn encode_glyph(
        &mut self,
        enc: &mut HbGpuEncoder,
        face: FaceId,
        glyph_id: u32,
        axes: &[FontAxis],
        dst_rgba16i: &mut Vec<i16>,
    ) -> Result<EncodedExtents, AtlasError> {
        let (font, upem) = self.get_or_create_font(face, axes)?;
        Self::encode_with(dst_rgba16i, upem, |buf, cap, ext| unsafe {
            thing_hb_encode_glyph(enc.raw.as_ptr(), font.as_ptr(), glyph_id, buf, cap, ext)
        })
    }

    pub fn encode_paint_glyph(
        &mut self,
        enc: &mut HbGpuEncoder,
        face: FaceId,
        glyph_id: u32,
        axes: &[FontAxis],
        palette: u32,
        dst_rgba16i: &mut Vec<i16>,
    ) -> Result<EncodedExtents, AtlasError> {
        let (font, upem) = self.get_or_create_font(face, axes)?;
        Self::encode_with(dst_rgba16i, upem, |buf, cap, ext| unsafe {
            thing_hb_encode_paint_glyph(
                enc.raw.as_ptr(),
                font.as_ptr(),
                glyph_id,
                palette,
                buf,
                cap,
                ext,
            )
        })
    }

    fn encode_with<F>(
        dst_rgba16i: &mut Vec<i16>,
        upem: u16,
        mut call: F,
    ) -> Result<EncodedExtents, AtlasError>
    where
        F: FnMut(*mut i16, u32, *mut ThingHbExtents) -> i32,
    {
        dst_rgba16i.clear();
        let initial_cap = (dst_rgba16i.capacity() / 4).max(256);
        dst_rgba16i.resize(initial_cap * 4, 0);

        let mut ext = ThingHbExtents::default();
        let mut written = call(dst_rgba16i.as_mut_ptr(), initial_cap as u32, &mut ext);

        if written < -1 {
            let needed = (-written) as usize;
            dst_rgba16i.resize(needed * 4, 0);
            written = call(dst_rgba16i.as_mut_ptr(), needed as u32, &mut ext);
        }

        if written < 0 {
            dst_rgba16i.clear();
            check_extents(ext, upem)?;
            return Err(AtlasError::Encode(EncodeError::BackendFailure(written)));
        }

        dst_rgba16i.truncate((written as usize) * 4);
        if written == 0 {
            return Ok(EncodedExtents {
                min_x: 0,
                min_y: 0,
                max_x: 0,
                max_y: 0,
                upem,
            });
        }

        Ok(check_extents(ext, upem)?)
    }
}

// ============================================================================
// HbGpuAtlas
// ============================================================================

pub const MAX_CACHED_BITMAP_GLYPHS: usize = 512;
pub const MAX_BITMAP_CACHE_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BitmapBlob {
    pub bitmap_id: u32,
    pub width: u32,
    pub height: u32,
    pub bearing_x: f32,
    pub bearing_y: f32,
    pub inner_bearing_x: f32,
    pub inner_bearing_y: f32,
    pub ppem_x: f32,
    pub ppem_y: f32,
    pub upem: u16,
    pub origin_bottom_left: bool,
}

#[derive(Clone, Copy, Debug)]
struct CachedBitmapEntry {
    blob: BitmapBlob,
    last_used_frame: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PersistentState {
    Active,
    PendingReset {
        retiring_epoch: u64,
        last_served_frame_id: u64,
    },
}

struct DynFrameSpan {
    frame_id: u64,
    ranges: Vec<(u32, u32)>,
}

struct FrameRollback {
    prev_last_frame_id: Option<u64>,
    prev_persistent_cursor: u32,
    prev_pending_chunks_len: usize,
    prev_pending_staging_len: usize,
    prev_pending_full_reset: bool,
    prev_dyn_head: u32,
    prev_dyn_tail: u32,
    prev_dyn_in_flight_len: usize,
    prev_next_bitmap_id: u32,
    prev_pending_bitmap_uploads_len: usize,
    prev_pending_bitmap_staging_len: usize,
    prev_bitmap_cache_bytes: usize,
    added_glyph_keys: Vec<(FaceId, u32, QuantizedAxes)>,
    added_paint_keys: Vec<(FaceId, u32, QuantizedAxes, u32)>,
    added_static_path_keys: Vec<u64>,
    added_bitmap_keys: Vec<(FaceId, u32, u16)>,
}

pub struct HbGpuAtlas {
    config: AtlasConfig,
    last_frame_id: Option<u64>,
    last_completed_frame_id: Option<u64>,
    last_served_frame_id: u64,
    current_frame_active: bool,
    frame_rollback: Option<FrameRollback>,
    epoch: u64,
    pending_full_reset: bool,
    persistent_state: PersistentState,
    persistent_cursor: u32,
    next_bitmap_id: u32,

    glyph_cache: HashMap<(FaceId, u32, QuantizedAxes), Option<BlobRef>>,
    paint_cache: HashMap<(FaceId, u32, QuantizedAxes, u32), Option<BlobRef>>,
    static_path_cache: HashMap<u64, Option<BlobRef>>,
    bitmap_cache: HashMap<(FaceId, u32, u16), CachedBitmapEntry>,
    bitmap_cache_bytes: usize,

    dyn_cap: u32,
    dyn_head: u32,
    dyn_tail: u32,
    dyn_in_flight: VecDeque<DynFrameSpan>,

    pending_chunks: Vec<AtlasChunk>,
    pending_staging_bytes: Vec<u8>,
    drained_chunks: Vec<AtlasChunk>,
    drained_staging_bytes: Vec<u8>,
    pending_bitmap_uploads: Vec<GpuBitmapUpload>,
    pending_bitmap_staging: Vec<u8>,
    drained_bitmap_uploads: Vec<GpuBitmapUpload>,
    drained_bitmap_staging: Vec<u8>,
    scratch_rgba16i: Vec<i16>,
}

unsafe impl Send for HbGpuAtlas {}

impl HbGpuAtlas {
    pub fn new(config: AtlasConfig) -> Result<Self, AtlasError> {
        if config.total_texels == 0 {
            return Err(AtlasError::InvalidConfig("total_texels must be > 0"));
        }
        let bpt = config.texel_format.bytes_per_texel();
        if config.total_texels.checked_mul(bpt).is_none() {
            return Err(AtlasError::InvalidConfig(
                "total_texels * bytes_per_texel overflows u32",
            ));
        }
        if config.persistent_texels > config.total_texels {
            return Err(AtlasError::InvalidConfig(
                "persistent_texels exceeds total_texels",
            ));
        }
        if config.reset_watermark_texels > config.persistent_texels {
            return Err(AtlasError::InvalidConfig(
                "reset_watermark_texels exceeds persistent_texels",
            ));
        }
        if let AtlasLayout::Tex2D { width } = config.layout {
            if width == 0 || !width.is_power_of_two() {
                return Err(AtlasError::InvalidConfig(
                    "Tex2D width must be a power of 2",
                ));
            }
            if !config.total_texels.is_multiple_of(width) {
                return Err(AtlasError::InvalidConfig(
                    "total_texels must be divisible by Tex2D width",
                ));
            }
        }

        let dyn_cap = config.total_texels - config.persistent_texels;
        Ok(Self {
            config,
            last_frame_id: None,
            last_completed_frame_id: None,
            last_served_frame_id: 0,
            current_frame_active: false,
            frame_rollback: None,
            epoch: 1,
            pending_full_reset: false,
            persistent_state: PersistentState::Active,
            persistent_cursor: 0,
            next_bitmap_id: 1,
            glyph_cache: HashMap::new(),
            paint_cache: HashMap::new(),
            static_path_cache: HashMap::new(),
            bitmap_cache: HashMap::new(),
            bitmap_cache_bytes: 0,
            dyn_cap,
            dyn_head: 0,
            dyn_tail: 0,
            dyn_in_flight: VecDeque::new(),
            pending_chunks: Vec::new(),
            pending_staging_bytes: Vec::new(),
            drained_chunks: Vec::new(),
            drained_staging_bytes: Vec::new(),
            pending_bitmap_uploads: Vec::new(),
            pending_bitmap_staging: Vec::new(),
            drained_bitmap_uploads: Vec::new(),
            drained_bitmap_staging: Vec::new(),
            scratch_rgba16i: Vec::new(),
        })
    }

    pub fn config(&self) -> AtlasConfig {
        self.config
    }

    /// Invalidates all GPU-resident atlas state after GPU device loss, forcing a full re-upload
    /// (`full_reset = true`) on the next frame while keeping configuration intact.
    pub fn reset(&mut self) {
        self.last_frame_id = None;
        self.last_completed_frame_id = None;
        self.last_served_frame_id = 0;
        self.current_frame_active = false;
        self.frame_rollback = None;
        self.epoch += 1;
        self.pending_full_reset = true;
        self.persistent_state = PersistentState::Active;
        self.persistent_cursor = 0;
        self.glyph_cache.clear();
        self.paint_cache.clear();
        self.static_path_cache.clear();
        self.bitmap_cache.clear();
        self.bitmap_cache_bytes = 0;
        self.dyn_head = 0;
        self.dyn_tail = 0;
        self.dyn_in_flight.clear();
        self.pending_chunks.clear();
        self.pending_staging_bytes.clear();
        self.drained_chunks.clear();
        self.drained_staging_bytes.clear();
        self.pending_bitmap_uploads.clear();
        self.pending_bitmap_staging.clear();
        self.drained_bitmap_uploads.clear();
        self.drained_bitmap_staging.clear();
    }

    pub fn begin_frame(
        &mut self,
        frame_id: u64,
        completed_frame_id: u64,
    ) -> Result<BeginFrameOutcome, AtlasError> {
        if completed_frame_id > frame_id {
            return Err(AtlasError::CompletedAheadOfFrame {
                frame_id,
                completed_frame_id,
            });
        }
        if let Some(prev) = self.last_frame_id
            && frame_id <= prev
        {
            return Err(AtlasError::NonMonotonicFrameId {
                prev,
                got: frame_id,
            });
        }
        if let Some(prev_c) = self.last_completed_frame_id
            && completed_frame_id < prev_c
        {
            return Err(AtlasError::NonMonotonicCompletedFrameId {
                prev: prev_c,
                got: completed_frame_id,
            });
        }

        let prev_last_frame_id = self.last_frame_id;

        // Retire dynamic ring spans completed by the GPU.
        while let Some(front) = self.dyn_in_flight.front() {
            if front.frame_id <= completed_frame_id {
                self.dyn_in_flight.pop_front();
            } else {
                break;
            }
        }
        if let Some(front) = self.dyn_in_flight.front() {
            self.dyn_head = front.ranges[0].0;
        } else {
            self.dyn_head = 0;
            self.dyn_tail = 0;
        }

        self.last_frame_id = Some(frame_id);
        self.last_completed_frame_id = Some(completed_frame_id);

        let outcome = match self.persistent_state {
            PersistentState::PendingReset {
                retiring_epoch,
                last_served_frame_id,
            } => {
                if completed_frame_id < last_served_frame_id {
                    self.current_frame_active = false;
                    self.frame_rollback = None;
                    return Err(AtlasError::ResetPending {
                        retiring_epoch,
                        wait_for_frame_id: last_served_frame_id,
                        completed_frame_id,
                    });
                }

                self.epoch = retiring_epoch + 1;
                self.persistent_cursor = 0;
                self.glyph_cache.clear();
                self.paint_cache.clear();
                self.static_path_cache.clear();
                self.bitmap_cache.clear();
                self.bitmap_cache_bytes = 0;
                self.pending_chunks.clear();
                self.pending_staging_bytes.clear();
                self.pending_bitmap_uploads.clear();
                self.pending_bitmap_staging.clear();
                self.pending_full_reset = true;
                self.persistent_state = PersistentState::Active;
                self.current_frame_active = true;
                BeginFrameOutcome::Reset {
                    new_epoch: self.epoch,
                }
            }
            PersistentState::Active => {
                self.current_frame_active = true;
                BeginFrameOutcome::Active { epoch: self.epoch }
            }
        };

        self.frame_rollback = Some(FrameRollback {
            prev_last_frame_id,
            prev_persistent_cursor: self.persistent_cursor,
            prev_pending_chunks_len: self.pending_chunks.len(),
            prev_pending_staging_len: self.pending_staging_bytes.len(),
            prev_pending_full_reset: self.pending_full_reset,
            prev_dyn_head: self.dyn_head,
            prev_dyn_tail: self.dyn_tail,
            prev_dyn_in_flight_len: self.dyn_in_flight.len(),
            prev_next_bitmap_id: self.next_bitmap_id,
            prev_pending_bitmap_uploads_len: self.pending_bitmap_uploads.len(),
            prev_pending_bitmap_staging_len: self.pending_bitmap_staging.len(),
            prev_bitmap_cache_bytes: self.bitmap_cache_bytes,
            added_glyph_keys: Vec::new(),
            added_paint_keys: Vec::new(),
            added_static_path_keys: Vec::new(),
            added_bitmap_keys: Vec::new(),
        });

        Ok(outcome)
    }

    /// Roll back all allocations, pending chunks, cache inserts, and `last_frame_id` from the
    /// active frame, keeping `last_completed_frame_id` and prior `Reset` state intact. If a
    /// `PendingReset` was armed during the aborted frame, its `wait_for_frame_id` is rewritten to
    /// `last_served_frame_id` (the last actually drained GPU frame, or 0 if none) so fence-driven
    /// callers never deadlock on an unsubmitted `frame_id`.
    pub fn abort_frame(&mut self) -> Option<u64> {
        if let Some(snap) = self.frame_rollback.take() {
            self.persistent_cursor = snap.prev_persistent_cursor;
            self.next_bitmap_id = snap.prev_next_bitmap_id;
            for key in snap.added_glyph_keys {
                self.glyph_cache.remove(&key);
            }
            for key in snap.added_paint_keys {
                self.paint_cache.remove(&key);
            }
            for key in snap.added_static_path_keys {
                self.static_path_cache.remove(&key);
            }
            for key in snap.added_bitmap_keys {
                self.bitmap_cache.remove(&key);
            }
            self.bitmap_cache_bytes = snap.prev_bitmap_cache_bytes;
            self.pending_chunks.truncate(snap.prev_pending_chunks_len);
            self.pending_staging_bytes
                .truncate(snap.prev_pending_staging_len);
            self.pending_bitmap_uploads
                .truncate(snap.prev_pending_bitmap_uploads_len);
            self.pending_bitmap_staging
                .truncate(snap.prev_pending_bitmap_staging_len);
            self.dyn_head = snap.prev_dyn_head;
            self.dyn_tail = snap.prev_dyn_tail;
            self.dyn_in_flight.truncate(snap.prev_dyn_in_flight_len);
            self.pending_full_reset = snap.prev_pending_full_reset;
            self.last_frame_id = snap.prev_last_frame_id;
            self.current_frame_active = false;
        }
        if let PersistentState::PendingReset { retiring_epoch, .. } = self.persistent_state {
            self.persistent_state = PersistentState::PendingReset {
                retiring_epoch,
                last_served_frame_id: self.last_served_frame_id,
            };
            Some(self.last_served_frame_id)
        } else {
            None
        }
    }

    fn ensure_frame_active(&self) -> Result<u64, AtlasError> {
        let Some(frame_id) = self.last_frame_id else {
            return Err(AtlasError::FrameNotStarted);
        };
        if !self.current_frame_active {
            if let PersistentState::PendingReset {
                retiring_epoch,
                last_served_frame_id,
            } = self.persistent_state
            {
                return Err(AtlasError::ResetPending {
                    retiring_epoch,
                    wait_for_frame_id: last_served_frame_id,
                    completed_frame_id: self.last_completed_frame_id.unwrap_or(0),
                });
            }
            return Err(AtlasError::FrameNotStarted);
        }
        Ok(frame_id)
    }

    fn alloc_persistent(
        &mut self,
        frame_id: u64,
        extents: EncodedExtents,
    ) -> Result<BlobRef, AtlasError> {
        let texels = (self.scratch_rgba16i.len() / 4) as u32;
        if texels > self.config.persistent_texels {
            return Err(AtlasError::BlobTooLarge {
                texels,
                cap: self.config.persistent_texels,
            });
        }

        if let PersistentState::PendingReset {
            retiring_epoch,
            last_served_frame_id,
        } = self.persistent_state
        {
            return Err(AtlasError::ResetPending {
                retiring_epoch,
                wait_for_frame_id: last_served_frame_id,
                completed_frame_id: self.last_completed_frame_id.unwrap_or(0),
            });
        }

        let free = self.config.persistent_texels - self.persistent_cursor;
        if texels > free {
            self.persistent_state = PersistentState::PendingReset {
                retiring_epoch: self.epoch,
                last_served_frame_id: frame_id,
            };
            return Err(AtlasError::PersistentAtlasFull {
                needed: texels,
                free,
                retiring_epoch: self.epoch,
                wait_for_frame_id: frame_id,
            });
        }

        let offset = self.persistent_cursor;
        self.persistent_cursor += texels;
        self.stage_scratch_texels(offset);

        Ok(BlobRef {
            atlas_offset: offset,
            texel_len: texels,
            epoch: self.epoch,
            is_dynamic: false,
            extents,
        })
    }

    pub fn get_or_encode_glyph(
        &mut self,
        store: &mut HbFontStore,
        enc: &mut HbGpuEncoder,
        face: FaceId,
        glyph_id: u32,
        axes: &[FontAxis],
    ) -> Result<Option<BlobRef>, AtlasError> {
        let frame_id = self.ensure_frame_active()?;
        let q_axes = QuantizedAxes::from_axes(axes)?;
        let key = (face, glyph_id, q_axes);

        if let Some(&cached) = self.glyph_cache.get(&key) {
            return Ok(cached);
        }

        let extents =
            store.encode_glyph(enc, face, glyph_id, axes, &mut self.scratch_rgba16i)?;
        if self.scratch_rgba16i.is_empty() {
            self.glyph_cache.insert(key.clone(), None);
            if let Some(rb) = self.frame_rollback.as_mut() {
                rb.added_glyph_keys.push(key);
            }
            return Ok(None);
        }

        let blob = self.alloc_persistent(frame_id, extents)?;
        self.glyph_cache.insert(key.clone(), Some(blob));
        if let Some(rb) = self.frame_rollback.as_mut() {
            rb.added_glyph_keys.push(key);
        }
        Ok(Some(blob))
    }

    pub fn get_or_encode_paint_glyph(
        &mut self,
        store: &mut HbFontStore,
        enc: &mut HbGpuEncoder,
        face: FaceId,
        glyph_id: u32,
        axes: &[FontAxis],
        palette: u32,
    ) -> Result<Option<BlobRef>, AtlasError> {
        let frame_id = self.ensure_frame_active()?;
        let q_axes = QuantizedAxes::from_axes(axes)?;
        let key = (face, glyph_id, q_axes, palette);

        if let Some(&cached) = self.paint_cache.get(&key) {
            return Ok(cached);
        }

        let extents = store.encode_paint_glyph(
            enc,
            face,
            glyph_id,
            axes,
            palette,
            &mut self.scratch_rgba16i,
        )?;
        if self.scratch_rgba16i.is_empty() {
            self.paint_cache.insert(key.clone(), None);
            if let Some(rb) = self.frame_rollback.as_mut() {
                rb.added_paint_keys.push(key);
            }
            return Ok(None);
        }

        let blob = self.alloc_persistent(frame_id, extents)?;
        self.paint_cache.insert(key.clone(), Some(blob));
        if let Some(rb) = self.frame_rollback.as_mut() {
            rb.added_paint_keys.push(key);
        }
        Ok(Some(blob))
    }

    pub fn get_or_extract_bitmap_glyph(
        &mut self,
        store: &HbFontStore,
        face: FaceId,
        glyph_id: u32,
        ppem: f32,
    ) -> Result<Option<BitmapBlob>, AtlasError> {
        let frame_id = self.ensure_frame_active()?;
        if !store.face_has_bitmap_strikes(face)? {
            return Ok(None);
        }
        let ppem_q = if ppem.is_finite() {
            ppem.clamp(1.0, 4096.0).round() as u16
        } else {
            16
        };
        let key = (face, glyph_id, ppem_q);
        if let Some(cached) = self.bitmap_cache.get_mut(&key) {
            cached.last_used_frame = frame_id;
            return Ok(Some(cached.blob));
        }
        let (bytes, face_index) = store
            .face_bytes(face)
            .ok_or(AtlasError::Font(FontError::UnknownFace(face)))?;
        let Some(bmp) = thing_text::emoji::extract_bitmap_glyph(
            bytes,
            face_index,
            glyph_id,
            f32::from(ppem_q),
        ) else {
            return Ok(None);
        };

        let byte_offset = u32::try_from(self.pending_bitmap_staging.len())
            .map_err(|_| AtlasError::InvalidConfig("bitmap staging buffer overflow u32"))?;
        let byte_len = u32::try_from(bmp.rgba.len())
            .map_err(|_| AtlasError::InvalidConfig("bitmap byte length overflow u32"))?;
        let bitmap_id = self.next_bitmap_id;
        self.next_bitmap_id = self.next_bitmap_id.wrapping_add(1).max(1);
        self.pending_bitmap_staging.extend_from_slice(&bmp.rgba);
        self.pending_bitmap_uploads.push(GpuBitmapUpload {
            bitmap_id,
            width: bmp.width,
            height: bmp.height,
            byte_offset,
            byte_len,
        });

        let blob = BitmapBlob {
            bitmap_id,
            width: bmp.width,
            height: bmp.height,
            bearing_x: bmp.bearing_x,
            bearing_y: bmp.bearing_y,
            inner_bearing_x: bmp.inner_bearing_x,
            inner_bearing_y: bmp.inner_bearing_y,
            ppem_x: bmp.ppem_x,
            ppem_y: bmp.ppem_y,
            upem: bmp.upem,
            origin_bottom_left: bmp.origin_bottom_left,
        };
        let bmp_bytes = bmp.rgba.len();
        self.bitmap_cache.insert(
            key,
            CachedBitmapEntry {
                blob,
                last_used_frame: frame_id,
            },
        );
        self.bitmap_cache_bytes += bmp_bytes;
        if let Some(rb) = self.frame_rollback.as_mut() {
            rb.added_bitmap_keys.push(key);
        }
        Ok(Some(blob))
    }

    /// No spurious `HbFontStore` parameter: paths do not read font faces.
    pub fn get_or_encode_static_path(
        &mut self,
        enc: &mut HbGpuEncoder,
        key: u64,
        design_upem: u16,
        cmds: &[PathCmd],
    ) -> Result<Option<BlobRef>, AtlasError> {
        let frame_id = self.ensure_frame_active()?;
        if let Some(&cached) = self.static_path_cache.get(&key) {
            return Ok(cached);
        }

        let extents = enc.encode_path(design_upem, cmds, &mut self.scratch_rgba16i)?;
        if self.scratch_rgba16i.is_empty() {
            self.static_path_cache.insert(key, None);
            if let Some(rb) = self.frame_rollback.as_mut() {
                rb.added_static_path_keys.push(key);
            }
            return Ok(None);
        }

        let blob = self.alloc_persistent(frame_id, extents)?;
        self.static_path_cache.insert(key, Some(blob));
        if let Some(rb) = self.frame_rollback.as_mut() {
            rb.added_static_path_keys.push(key);
        }
        Ok(Some(blob))
    }

    pub fn allocate_dynamic_path(
        &mut self,
        enc: &mut HbGpuEncoder,
        design_upem: u16,
        cmds: &[PathCmd],
    ) -> Result<Option<BlobRef>, AtlasError> {
        let frame_id = self.ensure_frame_active()?;

        let extents = enc.encode_path(design_upem, cmds, &mut self.scratch_rgba16i)?;
        let texels = (self.scratch_rgba16i.len() / 4) as u32;
        if texels == 0 {
            return Ok(None);
        }

        if texels > self.dyn_cap {
            return Err(AtlasError::BlobTooLarge {
                texels,
                cap: self.dyn_cap,
            });
        }

        let (local_start, new_tail) = if self.dyn_in_flight.is_empty() {
            self.dyn_head = 0;
            self.dyn_tail = 0;
            (0, texels)
        } else if self.dyn_tail == self.dyn_head {
            return Err(AtlasError::DynamicRingFull {
                needed: texels,
                free: 0,
            });
        } else if self.dyn_tail > self.dyn_head {
            let tail_free = self.dyn_cap - self.dyn_tail;
            if texels <= tail_free {
                (self.dyn_tail, self.dyn_tail + texels)
            } else if texels <= self.dyn_head {
                (0, texels)
            } else {
                return Err(AtlasError::DynamicRingFull {
                    needed: texels,
                    free: tail_free.max(self.dyn_head),
                });
            }
        } else {
            let mid_free = self.dyn_head - self.dyn_tail;
            if texels <= mid_free {
                (self.dyn_tail, self.dyn_tail + texels)
            } else {
                return Err(AtlasError::DynamicRingFull {
                    needed: texels,
                    free: mid_free,
                });
            }
        };

        let local_end = local_start + texels;
        self.dyn_tail = new_tail;

        match self.dyn_in_flight.back_mut() {
            Some(back) if back.frame_id == frame_id => {
                if let Some(last_range) = back.ranges.last_mut()
                    && last_range.1 == local_start
                {
                    last_range.1 = local_end;
                } else {
                    back.ranges.push((local_start, local_end));
                }
            }
            _ => {
                self.dyn_in_flight.push_back(DynFrameSpan {
                    frame_id,
                    ranges: vec![(local_start, local_end)],
                });
            }
        }

        let atlas_offset = self.config.persistent_texels + local_start;
        self.stage_scratch_texels(atlas_offset);

        Ok(Some(BlobRef {
            atlas_offset,
            texel_len: texels,
            epoch: self.epoch,
            is_dynamic: true,
            extents,
        }))
    }

    fn stage_scratch_texels(&mut self, dst_texel_offset: u32) {
        let texel_len = (self.scratch_rgba16i.len() / 4) as u32;
        if texel_len == 0 {
            return;
        }

        let byte_offset_base = self.pending_staging_bytes.len() as u32;
        let bpt = self.config.texel_format.bytes_per_texel();

        match self.config.texel_format {
            AtlasTexelFormat::Rgba16I => {
                self.pending_staging_bytes
                    .reserve((texel_len as usize) * 8);
                for &v in &self.scratch_rgba16i {
                    self.pending_staging_bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
            AtlasTexelFormat::Rgba32I => {
                self.pending_staging_bytes
                    .reserve((texel_len as usize) * 16);
                for &v in &self.scratch_rgba16i {
                    self.pending_staging_bytes
                        .extend_from_slice(&(v as i32).to_le_bytes());
                }
            }
        }

        match self.config.layout {
            AtlasLayout::Linear => {
                self.pending_chunks.push(AtlasChunk {
                    dst_texel_offset,
                    texel_len,
                    byte_offset: byte_offset_base,
                    byte_len: texel_len * bpt,
                });
            }
            AtlasLayout::Tex2D { width } => {
                let mut cur_texel = dst_texel_offset;
                let mut cur_byte = byte_offset_base;
                let mut rem = texel_len;
                while rem > 0 {
                    let col = cur_texel & (width - 1);
                    let take = rem.min(width - col);
                    let byte_len = take * bpt;
                    self.pending_chunks.push(AtlasChunk {
                        dst_texel_offset: cur_texel,
                        texel_len: take,
                        byte_offset: cur_byte,
                        byte_len,
                    });
                    cur_texel += take;
                    cur_byte += byte_len;
                    rem -= take;
                }
            }
        }
    }

    pub fn drain_delta(&mut self) -> AtlasDelta<'_> {
        self.frame_rollback = None;
        if self.current_frame_active
            && let Some(frame_id) = self.last_frame_id
        {
            self.last_served_frame_id = frame_id;
        }
        self.drained_chunks.clear();
        self.drained_staging_bytes.clear();
        self.drained_bitmap_uploads.clear();
        self.drained_bitmap_staging.clear();
        std::mem::swap(&mut self.drained_chunks, &mut self.pending_chunks);
        std::mem::swap(
            &mut self.drained_staging_bytes,
            &mut self.pending_staging_bytes,
        );
        std::mem::swap(
            &mut self.drained_bitmap_uploads,
            &mut self.pending_bitmap_uploads,
        );
        std::mem::swap(
            &mut self.drained_bitmap_staging,
            &mut self.pending_bitmap_staging,
        );

        let full_reset = std::mem::take(&mut self.pending_full_reset);

        let current_frame = self.last_frame_id.unwrap_or(0);
        let texel_watermark = self.config.persistent_texels > 0
            && self.persistent_cursor > 0
            && self.persistent_cursor >= self.config.reset_watermark_texels;
        let over_bitmap_cap = self.bitmap_cache.len() > MAX_CACHED_BITMAP_GLYPHS
            || self.bitmap_cache_bytes > MAX_BITMAP_CACHE_BYTES;
        let has_stale_bitmap = over_bitmap_cap
            && self
                .bitmap_cache
                .values()
                .any(|e| e.last_used_frame < current_frame);
        if (texel_watermark || has_stale_bitmap)
            && matches!(self.persistent_state, PersistentState::Active)
            && let Some(frame_id) = self.last_frame_id
        {
            self.persistent_state = PersistentState::PendingReset {
                retiring_epoch: self.epoch,
                last_served_frame_id: frame_id,
            };
        }

        AtlasDelta {
            epoch: self.epoch,
            frame_id: self.last_frame_id.unwrap_or(0),
            full_reset,
            texel_format: self.config.texel_format,
            chunks: &self.drained_chunks,
            staging_bytes: &self.drained_staging_bytes,
        }
    }

    pub fn take_pending_bitmaps(
        &mut self,
        dst_uploads: &mut Vec<GpuBitmapUpload>,
        dst_staging: &mut Vec<u8>,
    ) {
        dst_uploads.clear();
        dst_staging.clear();
        std::mem::swap(dst_uploads, &mut self.pending_bitmap_uploads);
        std::mem::swap(dst_staging, &mut self.pending_bitmap_staging);
    }

    pub fn drained_bitmap_uploads(&self) -> &[GpuBitmapUpload] {
        &self.drained_bitmap_uploads
    }

    pub fn drained_bitmap_staging(&self) -> &[u8] {
        &self.drained_bitmap_staging
    }

    pub fn texel_to_2d(&self, texel_offset: u32) -> Result<(u32, u32), AtlasError> {
        if texel_offset >= self.config.total_texels {
            return Err(AtlasError::OutOfBounds {
                offset: texel_offset,
                total_texels: self.config.total_texels,
            });
        }
        match self.config.layout {
            AtlasLayout::Linear => Ok((texel_offset, 0)),
            AtlasLayout::Tex2D { width } => {
                Ok((texel_offset & (width - 1), texel_offset >> width.trailing_zeros()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_cbdt_font() -> Vec<u8> {
        let be16 = |v: u16| v.to_be_bytes();
        let be32 = |v: u32| v.to_be_bytes();

        let mut head = vec![0u8; 54];
        head[0..4].copy_from_slice(&be32(0x0001_0000));
        head[18..20].copy_from_slice(&be16(1000));

        let mut maxp = Vec::new();
        maxp.extend_from_slice(&be32(0x0000_5000));
        maxp.extend_from_slice(&be16(2));

        // Format 6 (glyph 1, 1x1 premul BGRA -> straight [0, 0, 128, 128])
        let mut cbdt = Vec::new();
        cbdt.extend_from_slice(&be32(0x0003_0000));
        let image_off = cbdt.len() as u32;
        cbdt.extend_from_slice(&[1, 1, 0, 1, 1, 0, 1, 1]);
        cbdt.extend_from_slice(&[64, 0, 0, 128]);
        let end_off = cbdt.len() as u32;

        let mut cblc = Vec::new();
        cblc.extend_from_slice(&be32(0x0003_0000));
        cblc.extend_from_slice(&be32(1));
        cblc.extend_from_slice(&be32(56));
        cblc.extend_from_slice(&be32(24));
        cblc.extend_from_slice(&be32(1));
        cblc.extend_from_slice(&be32(0));
        cblc.extend_from_slice(&[0u8; 24]);
        cblc.extend_from_slice(&be16(1));
        cblc.extend_from_slice(&be16(1));
        cblc.push(32);
        cblc.push(32);
        cblc.push(32);
        cblc.push(1);
        cblc.extend_from_slice(&be16(1));
        cblc.extend_from_slice(&be16(1));
        cblc.extend_from_slice(&be32(8));
        cblc.extend_from_slice(&be16(1));
        cblc.extend_from_slice(&be16(6));
        cblc.extend_from_slice(&be32(image_off));
        cblc.extend_from_slice(&be32(0));
        cblc.extend_from_slice(&be32(end_off - image_off));

        let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
            (b"CBDT", cbdt),
            (b"CBLC", cblc),
            (b"head", head),
            (b"maxp", maxp),
        ];
        tables.sort_by_key(|(tag, _)| *tag);
        let n = tables.len();
        let header_len = 12 + n * 16;
        let mut out = Vec::new();
        out.extend_from_slice(&be32(0x0001_0000));
        out.extend_from_slice(&be16(n as u16));
        out.extend_from_slice(&be16(0));
        out.extend_from_slice(&be16(0));
        out.extend_from_slice(&be16(0));
        let mut offset = header_len;
        let mut padded = Vec::new();
        for (tag, data) in &tables {
            let mut p = data.clone();
            while !p.len().is_multiple_of(4) {
                p.push(0);
            }
            out.extend_from_slice(*tag);
            out.extend_from_slice(&be32(0));
            out.extend_from_slice(&be32(offset as u32));
            out.extend_from_slice(&be32(data.len() as u32));
            offset += p.len();
            padded.extend_from_slice(&p);
        }
        out.extend_from_slice(&padded);
        out
    }

    fn minimal_outline_font() -> Vec<u8> {
        let be16 = |v: u16| v.to_be_bytes();
        let be32 = |v: u32| v.to_be_bytes();

        let mut head = vec![0u8; 54];
        head[0..4].copy_from_slice(&be32(0x0001_0000));
        head[18..20].copy_from_slice(&be16(1000));

        let mut maxp = Vec::new();
        maxp.extend_from_slice(&be32(0x0000_5000));
        maxp.extend_from_slice(&be16(2));

        let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![(b"head", head), (b"maxp", maxp)];
        tables.sort_by_key(|(tag, _)| *tag);
        let n = tables.len();
        let header_len = 12 + n * 16;
        let mut out = Vec::new();
        out.extend_from_slice(&be32(0x0001_0000));
        out.extend_from_slice(&be16(n as u16));
        out.extend_from_slice(&be16(0));
        out.extend_from_slice(&be16(0));
        out.extend_from_slice(&be16(0));
        let mut offset = header_len;
        let mut padded = Vec::new();
        for (tag, data) in &tables {
            let mut p = data.clone();
            while !p.len().is_multiple_of(4) {
                p.push(0);
            }
            out.extend_from_slice(*tag);
            out.extend_from_slice(&be32(0));
            out.extend_from_slice(&be32(offset as u32));
            out.extend_from_slice(&be32(data.len() as u32));
            offset += p.len();
            padded.extend_from_slice(&p);
        }
        out.extend_from_slice(&padded);
        out
    }

    #[test]
    fn outline_fonts_never_enter_bitmap_cache_or_trigger_reset() {
        let mut store = HbFontStore::new();
        let outline_face = store.register_face(&minimal_outline_font(), 0).unwrap();
        assert!(!store.face_has_bitmap_strikes(outline_face).unwrap());

        let mut atlas = HbGpuAtlas::new(AtlasConfig {
            total_texels: 4096,
            persistent_texels: 3072,
            reset_watermark_texels: 2048,
            layout: AtlasLayout::Linear,
            texel_format: AtlasTexelFormat::Rgba32I,
        })
        .unwrap();

        for frame_id in 1..=3u64 {
            atlas.begin_frame(frame_id, frame_id - 1).unwrap();
            for gid in 1..=600u32 {
                assert!(
                    atlas
                        .get_or_extract_bitmap_glyph(&store, outline_face, gid, 16.0)
                        .unwrap()
                        .is_none()
                );
            }
            assert_eq!(atlas.bitmap_cache.len(), 0);
            assert_eq!(atlas.bitmap_cache_bytes, 0);
            let delta = atlas.drain_delta();
            assert!(!delta.full_reset, "outline glyphs must never trigger full_reset");
            assert_eq!(delta.epoch, 1);
        }
    }

    #[test]
    fn live_bitmap_emojis_do_not_thrash_and_stale_ppem_churn_reclaims_cleanly() {
        let mut store = HbFontStore::new();
        let face = store.register_face(&minimal_cbdt_font(), 0).unwrap();
        assert!(store.face_has_bitmap_strikes(face).unwrap());

        let mut atlas = HbGpuAtlas::new(AtlasConfig {
            total_texels: 4096,
            persistent_texels: 3072,
            reset_watermark_texels: 2048,
            layout: AtlasLayout::Linear,
            texel_format: AtlasTexelFormat::Rgba32I,
        })
        .unwrap();

        // 1. Render 520 live bitmap entries on Frame 1 AND re-render the exact same 520 on Frame 2:
        // zero stale entries -> no PendingReset thrash loop!
        for frame_id in 1..=2u64 {
            atlas.begin_frame(frame_id, frame_id - 1).unwrap();
            for ppem in 1..=520u32 {
                let blob = atlas
                    .get_or_extract_bitmap_glyph(&store, face, 1, ppem as f32)
                    .unwrap()
                    .expect("bitmap glyph must extract");
                assert_eq!((blob.width, blob.height), (1, 1));
            }
            assert_eq!(atlas.bitmap_cache.len(), 520);
            let delta = atlas.drain_delta();
            assert!(
                !delta.full_reset,
                "steady-state 520 live emojis must not thrash full_reset on frame {frame_id}"
            );
            assert_eq!(delta.epoch, 1);
        }

        // Non-bitmap glyph_id on a bitmap-strike face must also NOT insert `None` into bitmap_cache.
        atlas.begin_frame(3, 2).unwrap();
        assert!(atlas.get_or_extract_bitmap_glyph(&store, face, 99, 16.0).unwrap().is_none());
        assert_eq!(atlas.bitmap_cache.len(), 520);

        // 2. Change ppem on Frame 3 so Frame 2 entries become stale -> drain_delta arms PendingReset ->
        // Frame 4 runs full_reset cleanly and reclaims all stale ppem entries!
        let _ = atlas.get_or_extract_bitmap_glyph(&store, face, 1, 700.0).unwrap().unwrap();
        assert_eq!(atlas.bitmap_cache.len(), 521);
        let d3 = atlas.drain_delta();
        assert!(!d3.full_reset);

        atlas.begin_frame(4, 3).unwrap();
        let _ = atlas.get_or_extract_bitmap_glyph(&store, face, 1, 700.0).unwrap().unwrap();
        let d4 = atlas.drain_delta();
        assert!(d4.full_reset, "stale bitmap entries past cap must trigger full_reset");
        assert_eq!(d4.epoch, 2);
        assert_eq!(atlas.bitmap_cache.len(), 1);
        assert_eq!(atlas.bitmap_cache_bytes, 4);

        // 3. Byte cap (> 32 MiB) with stale entry triggers reset, and abort_frame rolls back bytes.
        atlas.bitmap_cache_bytes = MAX_BITMAP_CACHE_BYTES - 2;
        atlas.begin_frame(5, 4).unwrap();
        let _ = atlas.get_or_extract_bitmap_glyph(&store, face, 1, 701.0).unwrap().unwrap();
        assert_eq!(atlas.bitmap_cache_bytes, MAX_BITMAP_CACHE_BYTES + 2);
        atlas.abort_frame();
        assert_eq!(atlas.bitmap_cache_bytes, MAX_BITMAP_CACHE_BYTES - 2);
        assert_eq!(atlas.bitmap_cache.len(), 1);

        // Complete frame 5 -> stale entry (frame 4 < 5) + over byte cap arms PendingReset -> frame 6 resets.
        atlas.begin_frame(5, 4).unwrap();
        let _ = atlas.get_or_extract_bitmap_glyph(&store, face, 1, 701.0).unwrap().unwrap();
        let _ = atlas.drain_delta();
        atlas.begin_frame(6, 5).unwrap();
        let d6 = atlas.drain_delta();
        assert!(d6.full_reset);
        assert_eq!(d6.epoch, 3);
        assert_eq!(atlas.bitmap_cache.len(), 0);
        assert_eq!(atlas.bitmap_cache_bytes, 0);
    }

    #[test]
    fn font_store_variants_evicts_lru_above_max_varied_entries() {
        let mut store = HbFontStore::new();
        let face = store.register_face(&minimal_outline_font(), 0).unwrap();
        let mut shaped = Vec::new();

        for i in 0..MAX_VARIED_ENTRIES {
            let axes = [FontAxis {
                tag: FontTag::WGHT,
                value: 100.0 + (i as f32),
            }];
            let metrics = store.font_metrics(face, &axes).unwrap();
            assert_eq!(metrics.upem, 1000);
        }
        assert_eq!(store.faces[face.0 as usize].variants.len(), MAX_VARIED_ENTRIES);

        // Touch the earliest axis (100.0) so it becomes MRU and 101.0 becomes LRU.
        let first_axes = [FontAxis {
            tag: FontTag::WGHT,
            value: 100.0,
        }];
        let _ = store.nominal_glyph(face, &first_axes, ' ').unwrap();

        // Insert 64 more distinct quantized axes beyond MAX_VARIED_ENTRIES.
        for i in MAX_VARIED_ENTRIES..(MAX_VARIED_ENTRIES + 64) {
            let axes = [FontAxis {
                tag: FontTag::WGHT,
                value: 100.0 + (i as f32),
            }];
            store
                .shape_utf8(face, &axes, " ", TextDir::Ltr, FontTag(*b"Latn"), &[], &mut shaped)
                .unwrap();
            assert!(
                store.faces[face.0 as usize].variants.len() <= MAX_VARIED_ENTRIES,
                "variants cache exceeded MAX_VARIED_ENTRIES"
            );
        }

        assert_eq!(store.faces[face.0 as usize].variants.len(), MAX_VARIED_ENTRIES);
        let q_first = QuantizedAxes::from_axes(&first_axes).unwrap();
        assert!(
            store.faces[face.0 as usize].variants.contains_key(&q_first),
            "recently used axis 100.0 should stay in cache"
        );
        let q_evicted = QuantizedAxes::from_axes(&[FontAxis {
            tag: FontTag::WGHT,
            value: 101.0,
        }])
        .unwrap();
        assert!(
            !store.faces[face.0 as usize].variants.contains_key(&q_evicted),
            "LRU axis 101.0 should have been evicted"
        );
    }
}
