use std::fmt;

use thing_core::layout::{FontId, Rect, SYNTH_BOLD, SYNTH_ITALIC};
use thing_core::render::{
    expand_stroke, validate, Affine2D, CornerRadii, DropShadow, FillPaint, GradientKind,
    GradientStop, IrIndex, IrSpan, PathOp, RenderIr, RenderIrError, RenderOp, StrokeCap,
    StrokeJoin, StrokeStyle, TextRunRef,
};

use crate::{
    merge_axes, AtlasDelta, AtlasError, AtlasLayout, BeginFrameOutcome, BlobRef, FontError,
    HbGpuAtlas, HbGpuEncoder, HbGpuMeasure, PathCmd,
};

/// Marks a shadow instance (emitted prior to the main instance; works even at `shadow_blur_px == 0.0`).
pub const GPU_INSTANCE_FLAG_SHADOW: u32 = 1 << 0;
/// Marks a radial gradient (`gradient = [cx, cy, radius, 0.0]`); unset for linear (`[x0, y0, x1, y1]`).
pub const GPU_INSTANCE_FLAG_RADIAL_GRADIENT: u32 = 1 << 1;
/// Marks synthetic faux-bold on `HbGpuDraw` (`stroke_width` holds `faux_bold_em`).
pub const GPU_INSTANCE_FLAG_FAUX_BOLD: u32 = 1 << 2;

/// Packed `#[repr(C)]` GPU buffer structs matching `shaders/hbgpu.wgsl` byte-for-byte.
pub mod packed {
    use bytemuck::{Pod, Zeroable};

    use super::GpuInstance;

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
    pub struct GpuGlobals {
        pub logical_viewport: [f32; 2],
        pub phys_viewport: [f32; 2],
        pub dpr: f32,
        pub is_srgb: u32,
        pub _pad0: u32,
        pub _pad1: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
    pub struct GpuClipEntry {
        pub rect: [f32; 4],
        pub radii: [f32; 4],
        pub inv_abcd: [f32; 4],
        pub inv_txty: [f32; 2],
        pub parent: i32,
        pub _pad: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
    pub struct GpuInstanceData {
        pub bounds: [f32; 4],
        pub radii: [f32; 4],
        pub xform_abcd: [f32; 4],
        pub xform_txty: [f32; 2],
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

    impl GpuInstanceData {
        pub fn from_instance(inst: GpuInstance, clip_id: i32) -> Self {
            Self {
                bounds: inst.bounds,
                radii: inst.radii,
                xform_abcd: [
                    inst.transform.a,
                    inst.transform.b,
                    inst.transform.c,
                    inst.transform.d,
                ],
                xform_txty: [inst.transform.tx, inst.transform.ty],
                opacity: inst.opacity,
                stroke_width: inst.stroke_width,
                color: inst.color,
                gradient: inst.gradient,
                shadow_blur_px: inst.shadow_blur_px,
                atlas_offset: inst.atlas_offset,
                flags: inst.flags,
                data_offset: inst.data_offset,
                data_len: inst.data_len,
                clip_id,
                _pad0: 0,
                _pad1: 0,
            }
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
    pub struct GpuStopData {
        pub color: [f32; 4],
        pub offset: f32,
        pub _pad: [u32; 3],
    }

    const _: () = {
        assert!(std::mem::size_of::<GpuGlobals>() == 32);
        assert!(std::mem::size_of::<GpuClipEntry>() == 64);
        assert!(std::mem::size_of::<GpuInstanceData>() == 128);
        assert!(std::mem::size_of::<GpuStopData>() == 32);
    };
}

const Q2_TARGET_HALF: f64 = 4000.0;
const ARC_HANDLE_PAD: f64 = 1.16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuBatchKind {
    SolidRect,
    GradientRect,
    HbGpuDraw,
    HbGpuPaint,
    Image,
    Embed,
    BitmapGlyph,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuBitmapUpload {
    pub bitmap_id: u32,
    pub width: u32,
    pub height: u32,
    pub byte_offset: u32,
    pub byte_len: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuClipRect {
    pub rect: Rect,
    pub radii: CornerRadii,
    pub inv_transform: Affine2D,
    pub parent: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuImage {
    pub uri: IrSpan<u8>,
    pub alt: IrSpan<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuEmbed {
    pub slot_kind: IrSpan<u8>,
    pub slot_id: IrSpan<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuBatch {
    pub kind: GpuBatchKind,
    pub start: u32,
    pub count: u32,
    pub atlas_epoch: u64,
    pub scissor: Option<Rect>,
    pub clip_id: Option<u32>,
}

/// Per-draw GPU instance emitted by [`GpuFrameCompiler::compile`].
///
/// # Primary `hb_gpu_dilate` Contract (`HbGpuDraw` / `HbGpuPaint`)
///
/// For `HbGpuDraw`/`HbGpuPaint`, `bounds` is un-dilated Y-up encoding extents
/// `[min_x, min_y, max_x, max_y]` and `transform` maps Y-up encoding coords -> screen Y-down
/// logical px. Vertices stay in em/path-encoding space (`em_to_object = identity`,
/// `position = texcoord = 4 corners of bounds`, `m = ortho * inst.transform`,
/// `jac = float4(1.0, 0.0, 0.0, 1.0)`). (Contrast only: pre-transforming vertices to screen px
/// would instead use `m = ortho` and `jac = inv(transform_2x2)`; that is not the primary contract.)
///
/// # SDF Rect / Image / Embed Layout
///
/// For `SolidRect`, `GradientRect`, `Image`, and `Embed`, `bounds` is `[x, y, x + w, y + h]` in
/// pre-`transform` Y-down local px, `radii` is `[tl, tr, br, bl]`, and `transform` maps local px
/// to screen Y-down logical px.
///
/// # DropShadow Contracts
///
/// - **SDF `SolidRect`/`GradientRect` shadow:** CPU dilates `bounds` by `blur_px` on all 4 sides
///   and adds `blur_px` to all 4 pre-clamped `radii`, keeps `stroke_width` (`0.0` for `FillRect`),
///   sets `GPU_INSTANCE_FLAG_SHADOW`, `color = shadow.color`, `data_len = 0`, `gradient = [0.0; 4]`;
///   host fragment shader computes `sd_orig = sd_dilated + inst.shadow_blur_px` (no double-dilation
///   on `FillRect`, no outward push on `StrokeRect` rings).
/// - **`HbGpuDraw`/`HbGpuPaint` shadow:** `bounds` stays un-dilated Y-up encoding extents; when
///   `shadow_blur_px > 0.0`, host vertex shader expands em-space quad by `shadow_blur_px` converted
///   via `inv(transform_2x2)` prior to `hb_gpu_dilate`. Crisp `blur_px == 0.0` shadows still set
///   `GPU_INSTANCE_FLAG_SHADOW`. `Path` shadows clear `GPU_INSTANCE_FLAG_RADIAL_GRADIENT` and set
///   `data_offset = 0`, `data_len = 0`, `gradient = [0.0; 4]`. Multi-layer `COLR` blurred shadows
///   require scaling `pixelsPerEm` inside `hb_gpu_paint`'s op-stream loop (not a single
///   `_hb_gpu_layer_coverage` call).
///
/// # Gradient & Opacity Packing
///
/// `gradient` packs `[start.0, start.1, end.0, end.1]` for Linear or `[center.0, center.1, radius, 0.0]`
/// for Radial (`[0.0; 4]` otherwise). `data_len == 0` means solid (and on `Image`/`Embed`, where
/// `data_offset` indexes `frame.images`/`frame.embeds`); `data_len > 0` means gradient. Opacity
/// lives solely in `opacity` (never double-multiplied on `color[3]`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuInstance {
    pub bounds: [f32; 4],
    pub radii: [f32; 4],
    pub transform: Affine2D,
    pub color: [f32; 4],
    pub opacity: f32,
    pub stroke_width: f32,
    pub shadow_blur_px: f32,
    pub atlas_offset: u32,
    pub flags: u32,
    pub data_offset: u32,
    pub data_len: u32,
    pub gradient: [f32; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct GpuFrame {
    pub atlas_layout: AtlasLayout,
    pub atlas_epoch: u64,
    pub batches: Vec<GpuBatch>,
    pub instances: Vec<GpuInstance>,
    pub clips: Vec<GpuClipRect>,
    pub stops: Vec<GradientStop>,
    pub strings: String,
    pub images: Vec<GpuImage>,
    pub embeds: Vec<GpuEmbed>,
    pub bitmap_uploads: Vec<GpuBitmapUpload>,
    pub bitmap_staging: Vec<u8>,
}

impl GpuFrame {
    pub fn str(&self, span: IrSpan<u8>) -> Option<&str> {
        let start = u64::from(span.off);
        let end = start.checked_add(u64::from(span.len))?;
        let start_usize = usize::try_from(start).ok()?;
        let end_usize = usize::try_from(end).ok()?;
        self.strings.get(start_usize..end_usize)
    }

    pub fn image(&self, inst: &GpuInstance) -> Option<&GpuImage> {
        let idx = usize::try_from(inst.data_offset).ok()?;
        self.images.get(idx)
    }

    pub fn embed(&self, inst: &GpuInstance) -> Option<&GpuEmbed> {
        let idx = usize::try_from(inst.data_offset).ok()?;
        self.embeds.get(idx)
    }

    pub fn stops(&self, inst: &GpuInstance) -> &[GradientStop] {
        let start = u64::from(inst.data_offset);
        let Some(end) = start.checked_add(u64::from(inst.data_len)) else {
            return &[];
        };
        let (Ok(s), Ok(e)) = (usize::try_from(start), usize::try_from(end)) else {
            return &[];
        };
        self.stops.get(s..e).unwrap_or(&[])
    }
}

#[derive(Debug)]
pub struct CompiledFrame<'a> {
    pub frame: GpuFrame,
    pub atlas_delta: AtlasDelta<'a>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompileError {
    InvalidIr(RenderIrError),
    UnknownFont(FontId),
    InvalidGeometry(&'static str),
    Font(FontError),
    Atlas(AtlasError),
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidIr(err) => write!(f, "invalid RenderIr: {err}"),
            Self::UnknownFont(id) => write!(f, "unknown FontId {}", id.0),
            Self::InvalidGeometry(msg) => write!(f, "invalid geometry: {msg}"),
            Self::Font(err) => write!(f, "font error: {err}"),
            Self::Atlas(err) => write!(f, "atlas error: {err:?}"),
        }
    }
}

impl std::error::Error for CompileError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidIr(err) => Some(err),
            Self::Font(err) => Some(err),
            _ => None,
        }
    }
}

impl From<RenderIrError> for CompileError {
    fn from(err: RenderIrError) -> Self {
        Self::InvalidIr(err)
    }
}

impl From<FontError> for CompileError {
    fn from(err: FontError) -> Self {
        Self::Font(err)
    }
}

impl From<AtlasError> for CompileError {
    fn from(err: AtlasError) -> Self {
        Self::Atlas(err)
    }
}

#[derive(Clone, Copy, Debug)]
struct ClipState {
    empty: bool,
    scissor: Option<Rect>,
    clip_id: Option<u32>,
}

#[derive(Clone, Copy, Debug)]
enum TextGlyphItem {
    Draw {
        blob: BlobRef,
        local_from_em: Affine2D,
        faux_bold_em: f32,
        flags: u32,
    },
    Paint {
        blob: BlobRef,
        local_from_em: Affine2D,
    },
    Bitmap {
        bitmap_id: u32,
        bounds: [f32; 4],
    },
}

/// Lowers validated Y-down [`RenderIr`] frames into painter's-order [`GpuFrame`] batches and
/// [`AtlasDelta`] uploads.
///
/// Caller contract for `RenderOp::Path { cache_key: Some(k), .. }`: `k` must be a content hash of
/// `ops` only (not `origin`, `fill`, `shadow`, or `TransformPush`). Reusing `k` for different
/// geometry is a caller contract violation.
#[derive(Default)]
pub struct GpuFrameCompiler {
    path_cmds: Vec<PathCmd>,
    text_items: Vec<TextGlyphItem>,
    clip_stack: Vec<ClipState>,
    transform_stack: Vec<Affine2D>,
    opacity_stack: Vec<f32>,
    grad_cache: Vec<Option<IrSpan<GradientStop>>>,
}

impl GpuFrameCompiler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn compile<'a>(
        &mut self,
        ir: &RenderIr,
        measure: &mut HbGpuMeasure,
        enc: &mut HbGpuEncoder,
        atlas: &'a mut HbGpuAtlas,
        frame_id: u64,
        completed_frame_id: u64,
    ) -> Result<CompiledFrame<'a>, CompileError> {
        prescan_ir(ir, measure)?;

        let outcome = atlas.begin_frame(frame_id, completed_frame_id)?;
        let atlas_epoch = match outcome {
            BeginFrameOutcome::Active { epoch } | BeginFrameOutcome::Reset { new_epoch: epoch } => {
                epoch
            }
        };
        let atlas_layout = atlas.config().layout;

        match self.compile_ops(ir, measure, enc, atlas, atlas_layout, atlas_epoch) {
            Ok(mut frame) => {
                atlas.take_pending_bitmaps(&mut frame.bitmap_uploads, &mut frame.bitmap_staging);
                let atlas_delta = atlas.drain_delta();
                Ok(CompiledFrame { frame, atlas_delta })
            }
            Err(mut err) => {
                let wait = atlas.abort_frame();
                if let (
                    Some(w),
                    CompileError::Atlas(AtlasError::PersistentAtlasFull {
                        wait_for_frame_id, ..
                    }),
                ) = (wait, &mut err)
                {
                    *wait_for_frame_id = w;
                }
                Err(err)
            }
        }
    }

    fn compile_ops(
        &mut self,
        ir: &RenderIr,
        measure: &mut HbGpuMeasure,
        enc: &mut HbGpuEncoder,
        atlas: &mut HbGpuAtlas,
        atlas_layout: AtlasLayout,
        atlas_epoch: u64,
    ) -> Result<GpuFrame, CompileError> {
        let mut frame = GpuFrame {
            atlas_layout,
            atlas_epoch,
            batches: Vec::new(),
            instances: Vec::new(),
            clips: Vec::new(),
            stops: Vec::new(),
            strings: String::new(),
            images: Vec::new(),
            embeds: Vec::new(),
            bitmap_uploads: Vec::new(),
            bitmap_staging: Vec::new(),
        };

        self.clip_stack.clear();
        self.transform_stack.clear();
        self.opacity_stack.clear();
        self.grad_cache.clear();
        self.grad_cache.resize(ir.gradients.len(), None);

        let mut current_transform = Affine2D::IDENTITY;
        let mut current_opacity = 1.0f32;
        let mut current_clip = ClipState {
            empty: false,
            scissor: None,
            clip_id: None,
        };

        for &op in &ir.ops {
            match op {
                RenderOp::ClipPush { rect, radii } => {
                    self.clip_stack.push(current_clip);
                    if current_clip.empty {
                        continue;
                    }
                    let corners = [
                        current_transform.transform_point((rect.x, rect.y)),
                        current_transform.transform_point((rect.x + rect.w, rect.y)),
                        current_transform.transform_point((rect.x, rect.y + rect.h)),
                        current_transform.transform_point((rect.x + rect.w, rect.y + rect.h)),
                    ];
                    let min_x = corners.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
                    let min_y = corners.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
                    let max_x = corners.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
                    let max_y = corners.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
                    if !min_x.is_finite()
                        || !min_y.is_finite()
                        || !max_x.is_finite()
                        || !max_y.is_finite()
                    {
                        return Err(CompileError::InvalidGeometry("clip bounds overflow"));
                    }
                    let (ix0, iy0, ix1, iy1) = match current_clip.scissor {
                        Some(ps) => (
                            min_x.max(ps.x),
                            min_y.max(ps.y),
                            max_x.min(ps.x + ps.w),
                            max_y.min(ps.y + ps.h),
                        ),
                        None => (min_x, min_y, max_x, max_y),
                    };
                    if ix1 <= ix0 || iy1 <= iy0 {
                        current_clip = ClipState {
                            empty: true,
                            scissor: Some(Rect {
                                x: ix0,
                                y: iy0,
                                w: 0.0,
                                h: 0.0,
                            }),
                            clip_id: current_clip.clip_id,
                        };
                        continue;
                    }
                    let scissor = Rect {
                        x: ix0,
                        y: iy0,
                        w: ix1 - ix0,
                        h: iy1 - iy0,
                    };
                    let clip_id = if radii.any_positive()
                        || !current_transform.is_axis_aligned_rect()
                    {
                        let Some(inv_transform) = current_transform.inverse() else {
                            current_clip = ClipState {
                                empty: true,
                                scissor: Some(Rect {
                                    x: ix0,
                                    y: iy0,
                                    w: 0.0,
                                    h: 0.0,
                                }),
                                clip_id: current_clip.clip_id,
                            };
                            continue;
                        };
                        let id = u32::try_from(frame.clips.len())
                            .map_err(|_| CompileError::InvalidGeometry("clip count overflow u32"))?;
                        frame.clips.push(GpuClipRect {
                            rect,
                            radii,
                            inv_transform,
                            parent: current_clip.clip_id,
                        });
                        Some(id)
                    } else {
                        current_clip.clip_id
                    };
                    current_clip = ClipState {
                        empty: false,
                        scissor: Some(scissor),
                        clip_id,
                    };
                }
                RenderOp::ClipPop => {
                    current_clip = self.clip_stack.pop().expect("validated balanced ClipPop");
                }
                RenderOp::TransformPush { matrix } => {
                    self.transform_stack.push(current_transform);
                    current_transform = matrix.then(current_transform);
                }
                RenderOp::TransformPop => {
                    current_transform = self
                        .transform_stack
                        .pop()
                        .expect("validated balanced TransformPop");
                }
                RenderOp::OpacityPush { alpha } => {
                    self.opacity_stack.push(current_opacity);
                    current_opacity *= alpha;
                }
                RenderOp::OpacityPop => {
                    current_opacity = self
                        .opacity_stack
                        .pop()
                        .expect("validated balanced OpacityPop");
                }
                RenderOp::FillRect {
                    rect,
                    radii,
                    fill,
                    shadow,
                } => {
                    if current_clip.empty
                        || current_opacity == 0.0
                        || current_transform.inverse().is_none()
                        || rect.w == 0.0
                        || rect.h == 0.0
                    {
                        continue;
                    }
                    if let Some(s_idx) = shadow {
                        let s = *ir.shadow(s_idx).expect("validated shadow");
                        emit_sdf_rect_shadow(
                            &mut frame,
                            atlas_epoch,
                            current_clip.scissor,
                            current_clip.clip_id,
                            current_transform,
                            current_opacity,
                            rect,
                            radii,
                            0.0,
                            s,
                        );
                    }
                    let (kind, color, flags, data_offset, data_len, gradient) =
                        resolve_fill_local(ir, &mut frame.stops, &mut self.grad_cache, fill, None)?;
                    let inst = GpuInstance {
                        bounds: [rect.x, rect.y, rect.x + rect.w, rect.y + rect.h],
                        radii: [radii.tl, radii.tr, radii.br, radii.bl],
                        transform: current_transform,
                        color,
                        opacity: current_opacity,
                        stroke_width: 0.0,
                        shadow_blur_px: 0.0,
                        atlas_offset: 0,
                        flags,
                        data_offset,
                        data_len,
                        gradient,
                    };
                    push_instance(
                        &mut frame,
                        kind,
                        atlas_epoch,
                        current_clip.scissor,
                        current_clip.clip_id,
                        inst,
                    );
                }
                RenderOp::StrokeRect {
                    rect,
                    radii,
                    width,
                    fill,
                    shadow,
                } => {
                    if current_clip.empty
                        || current_opacity == 0.0
                        || current_transform.inverse().is_none()
                        || (rect.w == 0.0 && rect.h == 0.0)
                    {
                        continue;
                    }
                    if let Some(s_idx) = shadow {
                        let s = *ir.shadow(s_idx).expect("validated shadow");
                        emit_sdf_rect_shadow(
                            &mut frame,
                            atlas_epoch,
                            current_clip.scissor,
                            current_clip.clip_id,
                            current_transform,
                            current_opacity,
                            rect,
                            radii,
                            width,
                            s,
                        );
                    }
                    let (kind, color, flags, data_offset, data_len, gradient) =
                        resolve_fill_local(ir, &mut frame.stops, &mut self.grad_cache, fill, None)?;
                    let inst = GpuInstance {
                        bounds: [rect.x, rect.y, rect.x + rect.w, rect.y + rect.h],
                        radii: [radii.tl, radii.tr, radii.br, radii.bl],
                        transform: current_transform,
                        color,
                        opacity: current_opacity,
                        stroke_width: width,
                        shadow_blur_px: 0.0,
                        atlas_offset: 0,
                        flags,
                        data_offset,
                        data_len,
                        gradient,
                    };
                    push_instance(
                        &mut frame,
                        kind,
                        atlas_epoch,
                        current_clip.scissor,
                        current_clip.clip_id,
                        inst,
                    );
                }
                RenderOp::Polyline {
                    points,
                    width,
                    cap,
                    join: _,
                    color,
                } => {
                    if current_clip.empty
                        || current_opacity == 0.0
                        || current_transform.inverse().is_none()
                    {
                        continue;
                    }
                    let pts = ir.points(points).expect("validated points");
                    if pts.len() < 2 || !pts.windows(2).any(|w| w[0] != w[1]) {
                        continue;
                    }
                    let Some(q2) = compute_path_q2_polyline(pts, width)? else {
                        continue;
                    };
                    self.path_cmds.clear();
                    let square_cap = cap == StrokeCap::Square;
                    let w_scaled = (f64::from(width) * q2.q_scale) as f32;
                    for seg in pts.windows(2) {
                        if seg[0] == seg[1] {
                            continue;
                        }
                        self.path_cmds.push(PathCmd::Line {
                            x0: ((f64::from(seg[0].0) - q2.pivot_x) * q2.q_scale) as f32,
                            y0: (-(f64::from(seg[0].1) - q2.pivot_y) * q2.q_scale) as f32,
                            w0: w_scaled,
                            x1: ((f64::from(seg[1].0) - q2.pivot_x) * q2.q_scale) as f32,
                            y1: (-(f64::from(seg[1].1) - q2.pivot_y) * q2.q_scale) as f32,
                            w1: w_scaled,
                            square_cap,
                        });
                    }
                    let Some(blob) =
                        atlas.allocate_dynamic_path(enc, q2.design_upem, &self.path_cmds)?
                    else {
                        continue;
                    };
                    let inst = GpuInstance {
                        bounds: extents_bounds(blob),
                        radii: [0.0; 4],
                        transform: q2.local_from_em.then(current_transform),
                        color: rgba_bytes_to_f32(color.r.get(), color.g.get(), color.b.get(), color.a.get()),
                        opacity: current_opacity,
                        stroke_width: 0.0,
                        shadow_blur_px: 0.0,
                        atlas_offset: blob.atlas_offset,
                        flags: 0,
                        data_offset: 0,
                        data_len: 0,
                        gradient: [0.0; 4],
                    };
                    push_instance(
                        &mut frame,
                        GpuBatchKind::HbGpuDraw,
                        blob.epoch,
                        current_clip.scissor,
                        current_clip.clip_id,
                        inst,
                    );
                }
                RenderOp::Polygon { points, fill } => {
                    if current_clip.empty
                        || current_opacity == 0.0
                        || current_transform.inverse().is_none()
                    {
                        continue;
                    }
                    let pts = ir.points(points).expect("validated points");
                    if pts.len() < 3 {
                        continue;
                    }
                    let Some(q2) = compute_path_q2_polygon(pts)? else {
                        continue;
                    };
                    self.path_cmds.clear();
                    self.path_cmds.push(lower_path_op(
                        &PathOp::MoveTo {
                            x: pts[0].0,
                            y: pts[0].1,
                        },
                        q2.pivot_x,
                        q2.pivot_y,
                        q2.q_scale,
                    ));
                    for &(x, y) in &pts[1..] {
                        self.path_cmds.push(lower_path_op(
                            &PathOp::LineTo { x, y },
                            q2.pivot_x,
                            q2.pivot_y,
                            q2.q_scale,
                        ));
                    }
                    self.path_cmds.push(PathCmd::Close);
                    let Some(blob) =
                        atlas.allocate_dynamic_path(enc, q2.design_upem, &self.path_cmds)?
                    else {
                        continue;
                    };
                    let (_, color, flags, data_offset, data_len, gradient) = resolve_fill_local(
                        ir,
                        &mut frame.stops,
                        &mut self.grad_cache,
                        fill,
                        Some((q2.pivot_x, q2.pivot_y, q2.q_scale)),
                    )?;
                    let inst = GpuInstance {
                        bounds: extents_bounds(blob),
                        radii: [0.0; 4],
                        transform: q2.local_from_em.then(current_transform),
                        color,
                        opacity: current_opacity,
                        stroke_width: 0.0,
                        shadow_blur_px: 0.0,
                        atlas_offset: blob.atlas_offset,
                        flags,
                        data_offset,
                        data_len,
                        gradient,
                    };
                    push_instance(
                        &mut frame,
                        GpuBatchKind::HbGpuDraw,
                        blob.epoch,
                        current_clip.scissor,
                        current_clip.clip_id,
                        inst,
                    );
                }
                RenderOp::Path {
                    origin,
                    ops,
                    cache_key,
                    fill,
                    stroke,
                    stroke_paint,
                    shadow,
                } => {
                    if current_clip.empty
                        || current_opacity == 0.0
                        || current_transform.inverse().is_none()
                    {
                        continue;
                    }
                    let stroke_pair = stroke.zip(stroke_paint);
                    if fill.is_none() && stroke_pair.is_none() {
                        continue;
                    }
                    let raw_ops = ir.path_ops(ops).expect("validated path_ops");
                    if raw_ops.is_empty() {
                        continue;
                    }
                    if let Some(fill_paint) = fill {
                        emit_path_pass(
                            &mut self.path_cmds,
                            &mut frame,
                            &mut self.grad_cache,
                            ir,
                            enc,
                            atlas,
                            raw_ops,
                            origin,
                            cache_key,
                            fill_paint,
                            shadow,
                            current_transform,
                            current_opacity,
                            current_clip,
                        )?;
                    }
                    if let Some((s, s_paint)) = stroke_pair {
                        let expanded = expand_stroke(raw_ops, s);
                        emit_path_pass(
                            &mut self.path_cmds,
                            &mut frame,
                            &mut self.grad_cache,
                            ir,
                            enc,
                            atlas,
                            &expanded,
                            origin,
                            cache_key.map(|k| hash_stroked_key(k, s)),
                            s_paint,
                            if fill.is_none() { shadow } else { None },
                            current_transform,
                            current_opacity,
                            current_clip,
                        )?;
                    }
                }
                RenderOp::Text {
                    origin,
                    run,
                    color,
                    shadow,
                } => {
                    if current_clip.empty
                        || current_opacity == 0.0
                        || current_transform.inverse().is_none()
                    {
                        continue;
                    }
                    let TextRunRef::Glyphs {
                        font,
                        size,
                        glyphs,
                        axes,
                        palette,
                        synth,
                    } = run;
                    let glyph_slice = ir.glyphs(glyphs).expect("validated glyphs");
                    if glyph_slice.is_empty() {
                        continue;
                    }
                    let (face, reg_axes) = {
                        let (face, q_axes) = measure
                            .font_face(font)
                            .ok_or(CompileError::UnknownFont(font))?;
                        (face, q_axes.to_font_axes())
                    };
                    let merged = merge_axes(&reg_axes, ir.axes(axes).expect("validated axes"))?;
                    let store = measure.store_mut();
                    let do_bold = (synth & SYNTH_BOLD) != 0;
                    let do_italic = (synth & SYNTH_ITALIC) != 0;

                    self.text_items.clear();
                    for g in glyph_slice {
                        let palette_eff =
                            palette.or_else(|| store.has_color_glyph(face, g.id).then_some(0));
                        if let Some(p) = palette_eff
                            && let Some(blob) = atlas.get_or_encode_paint_glyph(
                                store, enc, face, g.id, &merged, p,
                            )?
                        {
                            let s = size / f32::from(blob.extents.upem);
                            let local_from_em = Affine2D {
                                a: s,
                                b: 0.0,
                                c: if do_italic { 0.2125 * s } else { 0.0 },
                                d: -s,
                                tx: origin.0 + g.x,
                                ty: origin.1 + g.y,
                            };
                            self.text_items
                                .push(TextGlyphItem::Paint { blob, local_from_em });
                            continue;
                        }
                        if let Some(bmp) =
                            atlas.get_or_extract_bitmap_glyph(store, face, g.id, size)?
                        {
                            let upem_f = f32::from(bmp.upem.max(1));
                            let ppem_x = if bmp.ppem_x > 0.0 {
                                bmp.ppem_x
                            } else {
                                size.max(1.0)
                            };
                            let ppem_y = if bmp.ppem_y > 0.0 { bmp.ppem_y } else { ppem_x };
                            let sx = size / ppem_x;
                            let sy = size / ppem_y;
                            let bw = (bmp.width as f32) * sx;
                            let bh = (bmp.height as f32) * sy;
                            let x0 = origin.0
                                + g.x
                                + (bmp.bearing_x / upem_f) * size
                                + bmp.inner_bearing_x * sx;
                            let y0 = if bmp.origin_bottom_left {
                                origin.1
                                    + g.y
                                    - (bmp.bearing_y / upem_f) * size
                                    - bmp.inner_bearing_y * sy
                                    - bh
                            } else {
                                origin.1
                                    + g.y
                                    - (bmp.bearing_y / upem_f) * size
                                    - bmp.inner_bearing_y * sy
                            };
                            self.text_items.push(TextGlyphItem::Bitmap {
                                bitmap_id: bmp.bitmap_id,
                                bounds: [x0, y0, x0 + bw, y0 + bh],
                            });
                            continue;
                        }
                        if let Some(blob) =
                            atlas.get_or_encode_glyph(store, enc, face, g.id, &merged)?
                        {
                            let s = size / f32::from(blob.extents.upem);
                            let local_from_em = Affine2D {
                                a: s,
                                b: 0.0,
                                c: if do_italic { 0.2125 * s } else { 0.0 },
                                d: -s,
                                tx: origin.0 + g.x,
                                ty: origin.1 + g.y,
                            };
                            let (faux_bold_em, flags) = if do_bold {
                                (
                                    0.035 * f32::from(blob.extents.upem),
                                    GPU_INSTANCE_FLAG_FAUX_BOLD,
                                )
                            } else {
                                (0.0, 0)
                            };
                            self.text_items.push(TextGlyphItem::Draw {
                                blob,
                                local_from_em,
                                faux_bold_em,
                                flags,
                            });
                        }
                    }
                    if self.text_items.is_empty() {
                        continue;
                    }

                    if let Some(s_idx) = shadow {
                        let s = *ir.shadow(s_idx).expect("validated shadow");
                        let shadow_color = rgba_bytes_to_f32(
                            s.color.r.get(),
                            s.color.g.get(),
                            s.color.b.get(),
                            s.color.a.get(),
                        );
                        let offset_xform = Affine2D::translate(s.offset.0, s.offset.1);
                        for &item in &self.text_items {
                            match item {
                                TextGlyphItem::Draw {
                                    blob,
                                    local_from_em,
                                    faux_bold_em,
                                    flags,
                                } => {
                                    let inst = GpuInstance {
                                        bounds: extents_bounds(blob),
                                        radii: [0.0; 4],
                                        transform: local_from_em
                                            .then(offset_xform)
                                            .then(current_transform),
                                        color: shadow_color,
                                        opacity: current_opacity,
                                        stroke_width: faux_bold_em,
                                        shadow_blur_px: s.blur_px,
                                        atlas_offset: blob.atlas_offset,
                                        flags: GPU_INSTANCE_FLAG_SHADOW | flags,
                                        data_offset: 0,
                                        data_len: 0,
                                        gradient: [0.0; 4],
                                    };
                                    push_instance(
                                        &mut frame,
                                        GpuBatchKind::HbGpuDraw,
                                        blob.epoch,
                                        current_clip.scissor,
                                        current_clip.clip_id,
                                        inst,
                                    );
                                }
                                TextGlyphItem::Paint {
                                    blob,
                                    local_from_em,
                                } => {
                                    let inst = GpuInstance {
                                        bounds: extents_bounds(blob),
                                        radii: [0.0; 4],
                                        transform: local_from_em
                                            .then(offset_xform)
                                            .then(current_transform),
                                        color: shadow_color,
                                        opacity: current_opacity,
                                        stroke_width: 0.0,
                                        shadow_blur_px: s.blur_px,
                                        atlas_offset: blob.atlas_offset,
                                        flags: GPU_INSTANCE_FLAG_SHADOW,
                                        data_offset: 0,
                                        data_len: 0,
                                        gradient: [0.0; 4],
                                    };
                                    push_instance(
                                        &mut frame,
                                        GpuBatchKind::HbGpuPaint,
                                        blob.epoch,
                                        current_clip.scissor,
                                        current_clip.clip_id,
                                        inst,
                                    );
                                }
                                TextGlyphItem::Bitmap { .. } => {
                                    // Skip drop shadow on bitmap emoji glyphs (no untinted duplicate).
                                }
                            }
                        }
                    }

                    let text_color = rgba_bytes_to_f32(
                        color.r.get(),
                        color.g.get(),
                        color.b.get(),
                        color.a.get(),
                    );
                    for &item in &self.text_items {
                        match item {
                            TextGlyphItem::Draw {
                                blob,
                                local_from_em,
                                faux_bold_em,
                                flags,
                            } => {
                                let inst = GpuInstance {
                                    bounds: extents_bounds(blob),
                                    radii: [0.0; 4],
                                    transform: local_from_em.then(current_transform),
                                    color: text_color,
                                    opacity: current_opacity,
                                    stroke_width: faux_bold_em,
                                    shadow_blur_px: 0.0,
                                    atlas_offset: blob.atlas_offset,
                                    flags,
                                    data_offset: 0,
                                    data_len: 0,
                                    gradient: [0.0; 4],
                                };
                                push_instance(
                                    &mut frame,
                                    GpuBatchKind::HbGpuDraw,
                                    blob.epoch,
                                    current_clip.scissor,
                                    current_clip.clip_id,
                                    inst,
                                );
                            }
                            TextGlyphItem::Paint {
                                blob,
                                local_from_em,
                            } => {
                                let inst = GpuInstance {
                                    bounds: extents_bounds(blob),
                                    radii: [0.0; 4],
                                    transform: local_from_em.then(current_transform),
                                    color: text_color,
                                    opacity: current_opacity,
                                    stroke_width: 0.0,
                                    shadow_blur_px: 0.0,
                                    atlas_offset: blob.atlas_offset,
                                    flags: 0,
                                    data_offset: 0,
                                    data_len: 0,
                                    gradient: [0.0; 4],
                                };
                                push_instance(
                                    &mut frame,
                                    GpuBatchKind::HbGpuPaint,
                                    blob.epoch,
                                    current_clip.scissor,
                                    current_clip.clip_id,
                                    inst,
                                );
                            }
                            TextGlyphItem::Bitmap { bitmap_id, bounds } => {
                                let inst = GpuInstance {
                                    bounds,
                                    radii: [0.0; 4],
                                    transform: current_transform,
                                    color: [1.0; 4],
                                    opacity: current_opacity,
                                    stroke_width: 0.0,
                                    shadow_blur_px: 0.0,
                                    atlas_offset: 0,
                                    flags: 0,
                                    data_offset: bitmap_id,
                                    data_len: 0,
                                    gradient: [0.0; 4],
                                };
                                push_instance(
                                    &mut frame,
                                    GpuBatchKind::BitmapGlyph,
                                    atlas_epoch,
                                    current_clip.scissor,
                                    current_clip.clip_id,
                                    inst,
                                );
                            }
                        }
                    }
                }
                RenderOp::Image { rect, uri, alt } => {
                    if current_clip.empty
                        || current_opacity == 0.0
                        || current_transform.inverse().is_none()
                        || rect.w == 0.0
                        || rect.h == 0.0
                    {
                        continue;
                    }
                    let uri_span = push_gpu_str(
                        &mut frame.strings,
                        ir.str(uri).expect("validated image uri"),
                    )?;
                    let alt_span = push_gpu_str(
                        &mut frame.strings,
                        ir.str(alt).expect("validated image alt"),
                    )?;
                    let idx = u32::try_from(frame.images.len())
                        .map_err(|_| CompileError::InvalidGeometry("image count overflow u32"))?;
                    frame.images.push(GpuImage {
                        uri: uri_span,
                        alt: alt_span,
                    });
                    let inst = GpuInstance {
                        bounds: [rect.x, rect.y, rect.x + rect.w, rect.y + rect.h],
                        radii: [0.0; 4],
                        transform: current_transform,
                        color: [1.0; 4],
                        opacity: current_opacity,
                        stroke_width: 0.0,
                        shadow_blur_px: 0.0,
                        atlas_offset: 0,
                        flags: 0,
                        data_offset: idx,
                        data_len: 0,
                        gradient: [0.0; 4],
                    };
                    push_instance(
                        &mut frame,
                        GpuBatchKind::Image,
                        atlas_epoch,
                        current_clip.scissor,
                        current_clip.clip_id,
                        inst,
                    );
                }
                RenderOp::Embed {
                    rect,
                    slot_kind,
                    slot_id,
                } => {
                    if current_clip.empty
                        || current_opacity == 0.0
                        || current_transform.inverse().is_none()
                        || rect.w == 0.0
                        || rect.h == 0.0
                    {
                        continue;
                    }
                    let kind_span = push_gpu_str(
                        &mut frame.strings,
                        ir.str(slot_kind).expect("validated embed slot_kind"),
                    )?;
                    let id_span = push_gpu_str(
                        &mut frame.strings,
                        ir.str(slot_id).expect("validated embed slot_id"),
                    )?;
                    let idx = u32::try_from(frame.embeds.len())
                        .map_err(|_| CompileError::InvalidGeometry("embed count overflow u32"))?;
                    frame.embeds.push(GpuEmbed {
                        slot_kind: kind_span,
                        slot_id: id_span,
                    });
                    let inst = GpuInstance {
                        bounds: [rect.x, rect.y, rect.x + rect.w, rect.y + rect.h],
                        radii: [0.0; 4],
                        transform: current_transform,
                        color: [1.0; 4],
                        opacity: current_opacity,
                        stroke_width: 0.0,
                        shadow_blur_px: 0.0,
                        atlas_offset: 0,
                        flags: 0,
                        data_offset: idx,
                        data_len: 0,
                        gradient: [0.0; 4],
                    };
                    push_instance(
                        &mut frame,
                        GpuBatchKind::Embed,
                        atlas_epoch,
                        current_clip.scissor,
                        current_clip.clip_id,
                        inst,
                    );
                }
            }
        }

        Ok(frame)
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_path_pass(
    path_cmds: &mut Vec<PathCmd>,
    frame: &mut GpuFrame,
    grad_cache: &mut [Option<IrSpan<GradientStop>>],
    ir: &RenderIr,
    enc: &mut HbGpuEncoder,
    atlas: &mut HbGpuAtlas,
    path_ops: &[PathOp],
    origin: (f32, f32),
    cache_key: Option<u64>,
    paint: FillPaint,
    shadow: Option<IrIndex<DropShadow>>,
    current_transform: Affine2D,
    current_opacity: f32,
    current_clip: ClipState,
) -> Result<(), CompileError> {
    if path_ops.is_empty() {
        return Ok(());
    }
    let Some(q2) = compute_path_q2_ops(path_ops, origin)? else {
        return Ok(());
    };
    path_cmds.clear();
    path_cmds.reserve(path_ops.len());
    for pop in path_ops {
        path_cmds.push(lower_path_op(pop, q2.pivot_x, q2.pivot_y, q2.q_scale));
    }
    let blob_opt = match cache_key {
        Some(k) => atlas.get_or_encode_static_path(enc, k, q2.design_upem, path_cmds)?,
        None => atlas.allocate_dynamic_path(enc, q2.design_upem, path_cmds)?,
    };
    let Some(blob) = blob_opt else {
        return Ok(());
    };
    let bounds = extents_bounds(blob);
    if let Some(s_idx) = shadow {
        let s = *ir.shadow(s_idx).expect("validated shadow");
        let shadow_inst = GpuInstance {
            bounds,
            radii: [0.0; 4],
            transform: q2
                .local_from_em
                .then(Affine2D::translate(s.offset.0, s.offset.1))
                .then(current_transform),
            color: rgba_bytes_to_f32(s.color.r.get(), s.color.g.get(), s.color.b.get(), s.color.a.get()),
            opacity: current_opacity,
            stroke_width: 0.0,
            shadow_blur_px: s.blur_px,
            atlas_offset: blob.atlas_offset,
            flags: GPU_INSTANCE_FLAG_SHADOW,
            data_offset: 0,
            data_len: 0,
            gradient: [0.0; 4],
        };
        push_instance(
            frame,
            GpuBatchKind::HbGpuDraw,
            blob.epoch,
            current_clip.scissor,
            current_clip.clip_id,
            shadow_inst,
        );
    }
    let (_, color, flags, data_offset, data_len, gradient) = resolve_fill_local(
        ir,
        &mut frame.stops,
        grad_cache,
        paint,
        Some((q2.pivot_x, q2.pivot_y, q2.q_scale)),
    )?;
    let inst = GpuInstance {
        bounds,
        radii: [0.0; 4],
        transform: q2.local_from_em.then(current_transform),
        color,
        opacity: current_opacity,
        stroke_width: 0.0,
        shadow_blur_px: 0.0,
        atlas_offset: blob.atlas_offset,
        flags,
        data_offset,
        data_len,
        gradient,
    };
    push_instance(
        frame,
        GpuBatchKind::HbGpuDraw,
        blob.epoch,
        current_clip.scissor,
        current_clip.clip_id,
        inst,
    );
    Ok(())
}

fn prescan_ir(ir: &RenderIr, measure: &HbGpuMeasure) -> Result<(), CompileError> {
    validate(ir)?;
    for &op in &ir.ops {
        match op {
            RenderOp::Path {
                origin,
                ops,
                fill,
                stroke,
                stroke_paint,
                ..
            } => {
                let path_ops = ir.path_ops(ops).expect("validated path_ops");
                if fill.is_some() {
                    let _ = compute_path_q2_ops(path_ops, origin)?;
                }
                if let (Some(s), Some(_)) = (stroke, stroke_paint) {
                    let expanded = expand_stroke(path_ops, s);
                    let _ = compute_path_q2_ops(&expanded, origin)?;
                }
            }
            RenderOp::Polygon { points, .. } => {
                let pts = ir.points(points).expect("validated points");
                if pts.len() >= 3 {
                    let _ = compute_path_q2_polygon(pts)?;
                }
            }
            RenderOp::Polyline { points, width, .. } => {
                let pts = ir.points(points).expect("validated points");
                if pts.len() >= 2 && pts.windows(2).any(|w| w[0] != w[1]) {
                    let _ = compute_path_q2_polyline(pts, width)?;
                }
            }
            RenderOp::Text { run, .. } => match run {
                TextRunRef::Glyphs {
                    font,
                    glyphs,
                    axes,
                    ..
                } => {
                    if !ir.glyphs(glyphs).expect("validated glyphs").is_empty() {
                        let (_, q_axes) = measure
                            .font_face(font)
                            .ok_or(CompileError::UnknownFont(font))?;
                        let _ = merge_axes(
                            &q_axes.to_font_axes(),
                            ir.axes(axes).expect("validated axes"),
                        )?;
                    }
                }
            },
            _ => {}
        }
    }
    Ok(())
}

fn hash_stroked_key(cache_key: u64, stroke: StrokeStyle) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3u64);
        }
    };
    feed(b"STRK");
    feed(&cache_key.to_le_bytes());
    feed(&stroke.width.to_bits().to_le_bytes());
    feed(&[match stroke.cap {
        StrokeCap::Butt => 0,
        StrokeCap::Square => 1,
        StrokeCap::Round => 2,
    }]);
    feed(&[match stroke.join {
        StrokeJoin::Miter => 0,
        StrokeJoin::Round => 1,
        StrokeJoin::Bevel => 2,
    }]);
    feed(&stroke.miter_limit.to_bits().to_le_bytes());
    h
}

#[derive(Clone, Copy, Debug)]
struct BBoxF64 {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

impl BBoxF64 {
    fn empty() -> Self {
        Self {
            min_x: f64::INFINITY,
            min_y: f64::INFINITY,
            max_x: f64::NEG_INFINITY,
            max_y: f64::NEG_INFINITY,
        }
    }

    fn expand_point(&mut self, x: f64, y: f64) {
        self.min_x = self.min_x.min(x);
        self.min_y = self.min_y.min(y);
        self.max_x = self.max_x.max(x);
        self.max_y = self.max_y.max(y);
    }

    fn expand_rect(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) {
        self.expand_point(x0, y0);
        self.expand_point(x1, y1);
    }

    fn is_valid(&self) -> bool {
        self.min_x <= self.max_x && self.min_y <= self.max_y
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct PathQ2 {
    pivot_x: f64,
    pivot_y: f64,
    q_scale: f64,
    design_upem: u16,
    local_from_em: Affine2D,
}

fn finalize_q2(bbox: BBoxF64, origin: (f32, f32)) -> Result<Option<PathQ2>, CompileError> {
    if !bbox.is_valid() {
        return Ok(None);
    }
    let half_w = 0.5 * (bbox.max_x - bbox.min_x);
    let half_h = 0.5 * (bbox.max_y - bbox.min_y);
    let extent = half_w.max(half_h);
    if !extent.is_finite() {
        return Err(CompileError::InvalidGeometry("path bounding box overflow"));
    }
    if extent == 0.0 {
        return Ok(None);
    }
    let pivot_x = 0.5 * (bbox.min_x + bbox.max_x);
    let pivot_y = 0.5 * (bbox.min_y + bbox.max_y);
    let q_scale = Q2_TARGET_HALF / extent;
    let inv_s = 1.0 / q_scale;

    let q_scale_f32 = q_scale as f32;
    if !q_scale_f32.is_finite() || q_scale_f32 == 0.0 {
        return Err(CompileError::InvalidGeometry(
            "path Q2 scale overflows or underflows f32",
        ));
    }
    let inv_s_f32 = inv_s as f32;
    if !inv_s_f32.is_finite() || inv_s_f32 == 0.0 {
        return Err(CompileError::InvalidGeometry(
            "path inverse scale overflows or underflows f32",
        ));
    }
    let local_from_em = Affine2D {
        a: inv_s_f32,
        b: 0.0,
        c: 0.0,
        d: -inv_s_f32,
        tx: (f64::from(origin.0) + pivot_x) as f32,
        ty: (f64::from(origin.1) + pivot_y) as f32,
    };
    if !local_from_em.is_finite() {
        return Err(CompileError::InvalidGeometry(
            "path local_from_em transform overflows f32",
        ));
    }
    let design_upem = (2.0 * extent * q_scale).round().clamp(1.0, 32767.0) as u16;
    Ok(Some(PathQ2 {
        pivot_x,
        pivot_y,
        q_scale,
        design_upem,
        local_from_em,
    }))
}

fn compute_path_q2_ops(
    ops: &[PathOp],
    origin: (f32, f32),
) -> Result<Option<PathQ2>, CompileError> {
    let mut bbox = BBoxF64::empty();
    for op in ops {
        match *op {
            PathOp::MoveTo { x, y } | PathOp::LineTo { x, y } => {
                bbox.expand_point(f64::from(x), f64::from(y));
            }
            PathOp::QuadTo { cx, cy, x, y } => {
                bbox.expand_point(f64::from(cx), f64::from(cy));
                bbox.expand_point(f64::from(x), f64::from(y));
            }
            PathOp::CubicTo {
                c1x,
                c1y,
                c2x,
                c2y,
                x,
                y,
            } => {
                bbox.expand_point(f64::from(c1x), f64::from(c1y));
                bbox.expand_point(f64::from(c2x), f64::from(c2y));
                bbox.expand_point(f64::from(x), f64::from(y));
            }
            PathOp::Close => {}
            PathOp::Line {
                x0,
                y0,
                w0,
                x1,
                y1,
                w1,
                ..
            } => {
                let pad = f64::from(w0).max(f64::from(w1));
                bbox.expand_rect(
                    f64::from(x0) - pad,
                    f64::from(y0) - pad,
                    f64::from(x0) + pad,
                    f64::from(y0) + pad,
                );
                bbox.expand_rect(
                    f64::from(x1) - pad,
                    f64::from(y1) - pad,
                    f64::from(x1) + pad,
                    f64::from(y1) + pad,
                );
            }
            PathOp::Rect {
                x,
                y,
                w,
                h,
                stroke_width,
            }
            | PathOp::RoundedRect {
                x,
                y,
                w,
                h,
                stroke_width,
                ..
            } => {
                let pad = stroke_width.map_or(0.0, |sw| 0.5 * f64::from(sw));
                let x0 = f64::from(x) - pad;
                let y0 = f64::from(y) - pad;
                let x1 = f64::from(x) + f64::from(w) + pad;
                let y1 = f64::from(y) + f64::from(h) + pad;
                bbox.expand_rect(x0, y0, x1, y1);
            }
            PathOp::Circle {
                cx,
                cy,
                r,
                stroke_width,
            } => {
                let pad =
                    ARC_HANDLE_PAD * (f64::from(r) + stroke_width.map_or(0.0, |sw| 0.5 * f64::from(sw)));
                bbox.expand_rect(
                    f64::from(cx) - pad,
                    f64::from(cy) - pad,
                    f64::from(cx) + pad,
                    f64::from(cy) + pad,
                );
            }
            PathOp::Arc {
                cx,
                cy,
                radius,
                stroke_width,
                ..
            } => {
                let pad = ARC_HANDLE_PAD * (f64::from(radius) + 0.5 * f64::from(stroke_width));
                bbox.expand_rect(
                    f64::from(cx) - pad,
                    f64::from(cy) - pad,
                    f64::from(cx) + pad,
                    f64::from(cy) + pad,
                );
            }
        }
    }
    finalize_q2(bbox, origin)
}

fn compute_path_q2_polygon(pts: &[(f32, f32)]) -> Result<Option<PathQ2>, CompileError> {
    let mut bbox = BBoxF64::empty();
    for &(x, y) in pts {
        bbox.expand_point(f64::from(x), f64::from(y));
    }
    finalize_q2(bbox, (0.0, 0.0))
}

fn compute_path_q2_polyline(
    pts: &[(f32, f32)],
    width: f32,
) -> Result<Option<PathQ2>, CompileError> {
    let mut bbox = BBoxF64::empty();
    let pad = f64::from(width);
    for &(x, y) in pts {
        bbox.expand_rect(
            f64::from(x) - pad,
            f64::from(y) - pad,
            f64::from(x) + pad,
            f64::from(y) + pad,
        );
    }
    finalize_q2(bbox, (0.0, 0.0))
}

fn lower_path_op(op: &PathOp, pivot_x: f64, pivot_y: f64, q_scale: f64) -> PathCmd {
    let sx = |v: f32| -> f32 { ((f64::from(v) - pivot_x) * q_scale) as f32 };
    let sy = |v: f32| -> f32 { (-(f64::from(v) - pivot_y) * q_scale) as f32 };
    let sd = |v: f32| -> f32 { (f64::from(v) * q_scale) as f32 };
    match *op {
        PathOp::MoveTo { x, y } => PathCmd::MoveTo {
            x: sx(x),
            y: sy(y),
        },
        PathOp::LineTo { x, y } => PathCmd::LineTo {
            x: sx(x),
            y: sy(y),
        },
        PathOp::QuadTo { cx, cy, x, y } => PathCmd::QuadTo {
            cx: sx(cx),
            cy: sy(cy),
            x: sx(x),
            y: sy(y),
        },
        PathOp::CubicTo {
            c1x,
            c1y,
            c2x,
            c2y,
            x,
            y,
        } => PathCmd::CubicTo {
            c1x: sx(c1x),
            c1y: sy(c1y),
            c2x: sx(c2x),
            c2y: sy(c2y),
            x: sx(x),
            y: sy(y),
        },
        PathOp::Close => PathCmd::Close,
        PathOp::Line {
            x0,
            y0,
            w0,
            x1,
            y1,
            w1,
            cap,
        } => PathCmd::Line {
            x0: sx(x0),
            y0: sy(y0),
            w0: sd(w0),
            x1: sx(x1),
            y1: sy(y1),
            w1: sd(w1),
            square_cap: cap == StrokeCap::Square,
        },
        PathOp::Rect {
            x,
            y,
            w,
            h,
            stroke_width,
        } => PathCmd::Rect {
            x: sx(x),
            y: (-((f64::from(y) + f64::from(h)) - pivot_y) * q_scale) as f32,
            w: sd(w),
            h: sd(h),
            stroke_width: stroke_width.map(sd),
        },
        PathOp::Circle {
            cx,
            cy,
            r,
            stroke_width,
        } => PathCmd::Circle {
            cx: sx(cx),
            cy: sy(cy),
            r: sd(r),
            stroke_width: stroke_width.map(sd),
        },
        PathOp::RoundedRect {
            x,
            y,
            w,
            h,
            radii,
            stroke_width,
        } => PathCmd::RoundedRect {
            x: sx(x),
            y: (-((f64::from(y) + f64::from(h)) - pivot_y) * q_scale) as f32,
            w: sd(w),
            h: sd(h),
            radii: [sd(radii.tl), sd(radii.tr), sd(radii.br), sd(radii.bl)],
            stroke_width: stroke_width.map(sd),
        },
        PathOp::Arc {
            cx,
            cy,
            radius,
            start_rad,
            end_rad,
            stroke_width,
        } => PathCmd::Arc {
            cx: sx(cx),
            cy: sy(cy),
            radius: sd(radius),
            start_rad: -start_rad,
            end_rad: -end_rad,
            stroke_width: sd(stroke_width),
        },
    }
}

fn clamp_css_radii(w: f32, h: f32, r: [f32; 4]) -> [f32; 4] {
    let mut f = 1.0f32;
    for (sum, side) in [
        (r[0] + r[1], w),
        (r[3] + r[2], w),
        (r[0] + r[3], h),
        (r[1] + r[2], h),
    ] {
        if sum > side && sum > 0.0 {
            f = f.min(side / sum);
        }
    }
    if f < 1.0 {
        [r[0] * f, r[1] * f, r[2] * f, r[3] * f]
    } else {
        r
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_sdf_rect_shadow(
    frame: &mut GpuFrame,
    atlas_epoch: u64,
    scissor: Option<Rect>,
    clip_id: Option<u32>,
    transform: Affine2D,
    opacity: f32,
    rect: Rect,
    radii: CornerRadii,
    stroke_width: f32,
    shadow: DropShadow,
) {
    let b = shadow.blur_px;
    let sx = rect.x + shadow.offset.0;
    let sy = rect.y + shadow.offset.1;
    let clamped = clamp_css_radii(rect.w, rect.h, [radii.tl, radii.tr, radii.br, radii.bl]);
    let inst = GpuInstance {
        bounds: [sx - b, sy - b, sx + rect.w + b, sy + rect.h + b],
        radii: [
            clamped[0] + b,
            clamped[1] + b,
            clamped[2] + b,
            clamped[3] + b,
        ],
        transform,
        color: rgba_bytes_to_f32(shadow.color.r.get(), shadow.color.g.get(), shadow.color.b.get(), shadow.color.a.get()),
        opacity,
        stroke_width,
        shadow_blur_px: b,
        atlas_offset: 0,
        flags: GPU_INSTANCE_FLAG_SHADOW,
        data_offset: 0,
        data_len: 0,
        gradient: [0.0; 4],
    };
    push_instance(
        frame,
        GpuBatchKind::SolidRect,
        atlas_epoch,
        scissor,
        clip_id,
        inst,
    );
}

#[allow(clippy::type_complexity)]
fn resolve_fill_local(
    ir: &RenderIr,
    stops_out: &mut Vec<GradientStop>,
    grad_cache: &mut [Option<IrSpan<GradientStop>>],
    fill: FillPaint,
    y_up_map: Option<(f64, f64, f64)>,
) -> Result<(GpuBatchKind, [f32; 4], u32, u32, u32, [f32; 4]), CompileError> {
    match fill {
        FillPaint::Solid(rgba) => Ok((
            GpuBatchKind::SolidRect,
            rgba_bytes_to_f32(rgba.r.get(), rgba.g.get(), rgba.b.get(), rgba.a.get()),
            0,
            0,
            0,
            [0.0; 4],
        )),
        FillPaint::Gradient(idx) => {
            let grad = ir.gradient(idx).expect("validated gradient");
            let span = if let Some(cached) = grad_cache[idx.index as usize] {
                cached
            } else {
                let src = ir.stops(grad.stops).expect("validated gradient stops");
                let off = u32::try_from(stops_out.len())
                    .map_err(|_| CompileError::InvalidGeometry("gradient stops overflow u32"))?;
                let len = u32::try_from(src.len())
                    .map_err(|_| CompileError::InvalidGeometry("gradient stop len overflow u32"))?;
                off.checked_add(len)
                    .ok_or(CompileError::InvalidGeometry("gradient stop span overflow"))?;
                stops_out.extend_from_slice(src);
                let s = IrSpan::new(off, len);
                grad_cache[idx.index as usize] = Some(s);
                s
            };
            let (flags, gradient) = match grad.kind {
                GradientKind::Linear { start, end } => {
                    let packed = match y_up_map {
                        Some((px, py, qs)) => [
                            ((f64::from(start.0) - px) * qs) as f32,
                            (-(f64::from(start.1) - py) * qs) as f32,
                            ((f64::from(end.0) - px) * qs) as f32,
                            (-(f64::from(end.1) - py) * qs) as f32,
                        ],
                        None => [start.0, start.1, end.0, end.1],
                    };
                    (0, packed)
                }
                GradientKind::Radial { center, radius } => {
                    let packed = match y_up_map {
                        Some((px, py, qs)) => [
                            ((f64::from(center.0) - px) * qs) as f32,
                            (-(f64::from(center.1) - py) * qs) as f32,
                            (f64::from(radius) * qs) as f32,
                            0.0,
                        ],
                        None => [center.0, center.1, radius, 0.0],
                    };
                    (GPU_INSTANCE_FLAG_RADIAL_GRADIENT, packed)
                }
            };
            Ok((
                GpuBatchKind::GradientRect,
                [1.0, 1.0, 1.0, 1.0],
                flags,
                span.off,
                span.len,
                gradient,
            ))
        }
    }
}

fn push_gpu_str(dst: &mut String, s: &str) -> Result<IrSpan<u8>, CompileError> {
    let off = u32::try_from(dst.len())
        .map_err(|_| CompileError::InvalidGeometry("string table overflow u32"))?;
    let len = u32::try_from(s.len())
        .map_err(|_| CompileError::InvalidGeometry("string span overflow u32"))?;
    off.checked_add(len)
        .ok_or(CompileError::InvalidGeometry("string span end overflow"))?;
    dst.push_str(s);
    Ok(IrSpan::new(off, len))
}

fn push_instance(
    frame: &mut GpuFrame,
    kind: GpuBatchKind,
    atlas_epoch: u64,
    scissor: Option<Rect>,
    clip_id: Option<u32>,
    inst: GpuInstance,
) {
    let start = u32::try_from(frame.instances.len()).expect("GpuFrame instance count overflow");
    frame.instances.push(inst);
    let scissor_key = scissor.map(norm_rect_bits);
    if let Some(last) = frame.batches.last_mut()
        && last.kind == kind
        && last.atlas_epoch == atlas_epoch
        && last.scissor.map(norm_rect_bits) == scissor_key
        && last.clip_id == clip_id
    {
        last.count += 1;
    } else {
        frame.batches.push(GpuBatch {
            kind,
            start,
            count: 1,
            atlas_epoch,
            scissor,
            clip_id,
        });
    }
}

fn extents_bounds(blob: BlobRef) -> [f32; 4] {
    [
        f32::from(blob.extents.min_x),
        f32::from(blob.extents.min_y),
        f32::from(blob.extents.max_x),
        f32::from(blob.extents.max_y),
    ]
}

fn rgba_bytes_to_f32(r: u8, g: u8, b: u8, a: u8) -> [f32; 4] {
    [
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        f32::from(a) / 255.0,
    ]
}

fn norm_f32_bits(v: f32) -> u32 {
    if v == 0.0 {
        0.0f32.to_bits()
    } else {
        v.to_bits()
    }
}

fn norm_rect_bits(r: Rect) -> [u32; 4] {
    [
        norm_f32_bits(r.x),
        norm_f32_bits(r.y),
        norm_f32_bits(r.w),
        norm_f32_bits(r.h),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use thing_core::render::StrokeCap;

    #[test]
    fn lower_path_op_reflects_and_scales_all_variants() {
        let px = 10.0;
        let py = 20.0;
        let qs = 2.0;

        assert_eq!(
            lower_path_op(&PathOp::MoveTo { x: 15.0, y: 12.0 }, px, py, qs),
            PathCmd::MoveTo { x: 10.0, y: 16.0 }
        );
        assert_eq!(
            lower_path_op(&PathOp::LineTo { x: 5.0, y: 30.0 }, px, py, qs),
            PathCmd::LineTo { x: -10.0, y: -20.0 }
        );
        assert_eq!(
            lower_path_op(
                &PathOp::QuadTo {
                    cx: 11.0,
                    cy: 18.0,
                    x: 14.0,
                    y: 25.0
                },
                px,
                py,
                qs
            ),
            PathCmd::QuadTo {
                cx: 2.0,
                cy: 4.0,
                x: 8.0,
                y: -10.0
            }
        );
        assert_eq!(
            lower_path_op(
                &PathOp::CubicTo {
                    c1x: 11.0,
                    c1y: 19.0,
                    c2x: 12.0,
                    c2y: 21.0,
                    x: 13.0,
                    y: 22.0,
                },
                px,
                py,
                qs
            ),
            PathCmd::CubicTo {
                c1x: 2.0,
                c1y: 2.0,
                c2x: 4.0,
                c2y: -2.0,
                x: 6.0,
                y: -4.0,
            }
        );
        assert_eq!(lower_path_op(&PathOp::Close, px, py, qs), PathCmd::Close);

        // Rect and RoundedRect: y' = -((y + h) - py) * qs; radii [tl, tr, br, bl] WITHOUT swap
        assert_eq!(
            lower_path_op(
                &PathOp::Rect {
                    x: 12.0,
                    y: 14.0,
                    w: 6.0,
                    h: 10.0,
                    stroke_width: Some(1.5),
                },
                px,
                py,
                qs
            ),
            PathCmd::Rect {
                x: 4.0,
                y: -8.0,
                w: 12.0,
                h: 20.0,
                stroke_width: Some(3.0),
            }
        );
        assert_eq!(
            lower_path_op(
                &PathOp::RoundedRect {
                    x: 12.0,
                    y: 14.0,
                    w: 6.0,
                    h: 10.0,
                    radii: CornerRadii {
                        tl: 1.0,
                        tr: 2.0,
                        br: 3.0,
                        bl: 4.0,
                    },
                    stroke_width: Some(0.5),
                },
                px,
                py,
                qs
            ),
            PathCmd::RoundedRect {
                x: 4.0,
                y: -8.0,
                w: 12.0,
                h: 20.0,
                radii: [2.0, 4.0, 6.0, 8.0],
                stroke_width: Some(1.0),
            }
        );

        // Circle
        assert_eq!(
            lower_path_op(
                &PathOp::Circle {
                    cx: 13.0,
                    cy: 15.0,
                    r: 4.0,
                    stroke_width: Some(2.0),
                },
                px,
                py,
                qs
            ),
            PathCmd::Circle {
                cx: 6.0,
                cy: 10.0,
                r: 8.0,
                stroke_width: Some(4.0),
            }
        );

        // Line
        assert_eq!(
            lower_path_op(
                &PathOp::Line {
                    x0: 8.0,
                    y0: 16.0,
                    w0: 1.0,
                    x1: 14.0,
                    y1: 24.0,
                    w1: 2.5,
                    cap: StrokeCap::Square,
                },
                px,
                py,
                qs
            ),
            PathCmd::Line {
                x0: -4.0,
                y0: 8.0,
                w0: 2.0,
                x1: 8.0,
                y1: -8.0,
                w1: 5.0,
                square_cap: true,
            }
        );

        // Arc: negated unscaled angles
        assert_eq!(
            lower_path_op(
                &PathOp::Arc {
                    cx: 12.0,
                    cy: 22.0,
                    radius: 5.0,
                    start_rad: -1.5,
                    end_rad: 0.25,
                    stroke_width: 1.5,
                },
                px,
                py,
                qs
            ),
            PathCmd::Arc {
                cx: 4.0,
                cy: -4.0,
                radius: 10.0,
                start_rad: 1.5,
                end_rad: -0.25,
                stroke_width: 3.0,
            }
        );
    }

    #[test]
    fn f64_q2_autoscale_bounds_cover_huge_and_unit_paths() {
        let huge = compute_path_q2_ops(
            &[PathOp::Rect {
                x: 50000.37,
                y: 12000.19,
                w: 20000.43,
                h: 8000.11,
                stroke_width: None,
            }],
            (10.0, 20.0),
        )
        .unwrap()
        .unwrap();
        assert_eq!(huge.design_upem, 8000);
        assert!(huge.q_scale < 1.0);
        assert!(huge.local_from_em.is_finite());

        let unit = compute_path_q2_ops(
            &[PathOp::Arc {
                cx: 0.5,
                cy: 0.5,
                radius: 0.3,
                start_rad: -1.57,
                end_rad: 0.0,
                stroke_width: 0.1,
            }],
            (0.0, 0.0),
        )
        .unwrap()
        .unwrap();
        assert_eq!(unit.design_upem, 8000);
        assert!(unit.q_scale > 1000.0);
        let pad = ARC_HANDLE_PAD * (0.3 + 0.05);
        assert!((pad * unit.q_scale) <= 4000.0 + 1e-6);

        // Zero-area path skips cleanly
        let zero = compute_path_q2_ops(
            &[PathOp::MoveTo { x: 5.0, y: 5.0 }, PathOp::Close],
            (0.0, 0.0),
        )
        .unwrap();
        assert!(zero.is_none());

        // Extreme f32 narrowing failure caught cleanly
        let tiny_overflow = compute_path_q2_ops(
            &[PathOp::Rect {
                x: 0.0,
                y: 0.0,
                w: 1e-42,
                h: 1e-42,
                stroke_width: None,
            }],
            (0.0, 0.0),
        );
        assert!(matches!(tiny_overflow, Err(CompileError::InvalidGeometry(_))));
    }
}
