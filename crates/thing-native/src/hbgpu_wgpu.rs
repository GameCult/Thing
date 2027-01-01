//! `wgpu 30` renderer over `thing-hbgpu` (`GpuFrameCompiler` + `HbGpuAtlas` + `HbGpuEncoder`).
//!
//! Allocates all GPU buffers unmapped and updates them via `queue.write_buffer` /
//! `queue.write_texture` to avoid DX12 TDR stalls.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use thing_core::layout::Rect;
use thing_core::render::RenderIr;
use thing_core::theme::{Theme, fallback as fallback_color};
use thing_hbgpu::packed::{GpuClipEntry, GpuGlobals, GpuInstanceData, GpuStopData};
use thing_hbgpu::{
    AtlasConfig, AtlasDelta, AtlasError, AtlasLayout, AtlasTexelFormat, CompileError,
    CompiledFrame, GpuBatchKind, GpuFrame, GpuFrameCompiler, GpuInstance, HbGpuAtlas,
    HbGpuEncoder, HbGpuMeasure, UI_SHADER_WGSL,
};

use crate::commands::{EmbedEvent, ImageCache, rgba_to_f32};

pub const ATLAS_TOTAL_TEXELS: u32 = 262_144;
pub const ATLAS_PERSISTENT_TEXELS: u32 = 196_608;
pub const ATLAS_RESET_WATERMARK_TEXELS: u32 = 163_840;
pub const ATLAS_MAX_TEXELS: u32 = 4_194_304;

fn scaled_watermark(old_persistent: u32, old_watermark: u32, new_persistent: u32) -> u32 {
    if old_persistent == 0 || old_watermark == 0 {
        return new_persistent.saturating_mul(5) / 6;
    }
    let scaled = (u64::from(new_persistent) * u64::from(old_watermark)) / u64::from(old_persistent);
    (scaled.min(u64::from(new_persistent)) as u32).max(1.min(new_persistent))
}

fn align_tex2d_total(total: u32, layout: AtlasLayout, max_texels: u32) -> Option<u32> {
    match layout {
        AtlasLayout::Linear => Some(total.min(max_texels)),
        AtlasLayout::Tex2D { width } => {
            if width == 0 {
                return None;
            }
            let rem = total % width;
            let aligned = if rem == 0 { total } else { total.saturating_add(width - rem) };
            if aligned <= max_texels {
                Some(aligned)
            } else {
                let floored = max_texels - (max_texels % width);
                (floored > 0).then_some(floored)
            }
        }
    }
}

/// Compute a grown [`AtlasConfig`] when `err` indicates atlas exhaustion, clamping total texels
/// to `max_texels`. Returns `None` if `err` is not an overflow error or no further growth fits.
pub(crate) fn next_atlas_config(
    cfg: AtlasConfig,
    err: &AtlasError,
    max_texels: u32,
) -> Option<AtlasConfig> {
    if max_texels <= cfg.total_texels {
        return None;
    }
    let dyn_cap = cfg.total_texels.saturating_sub(cfg.persistent_texels);

    let (new_total, new_persistent, new_watermark) = match *err {
        AtlasError::DynamicRingFull { needed, .. } => {
            let min_dyn = dyn_cap.saturating_add(needed).max(1);
            let target_dyn = dyn_cap.max(1).saturating_mul(2).max(min_dyn);
            let raw_total = cfg.persistent_texels.saturating_add(target_dyn);
            let new_total = align_tex2d_total(raw_total, cfg.layout, max_texels)?;
            let new_dyn = new_total.saturating_sub(cfg.persistent_texels);
            if new_total <= cfg.total_texels || new_dyn < needed {
                return None;
            }
            (new_total, cfg.persistent_texels, cfg.reset_watermark_texels)
        }
        AtlasError::PersistentAtlasFull { needed, .. } => {
            let min_persistent = cfg.persistent_texels.saturating_add(needed).max(1);
            let target_persistent = cfg.persistent_texels.max(1).saturating_mul(2).max(min_persistent);
            let raw_total = target_persistent.saturating_add(dyn_cap);
            let new_total = align_tex2d_total(raw_total, cfg.layout, max_texels)?;
            let new_persistent = new_total.saturating_sub(dyn_cap);
            if new_total <= cfg.total_texels || new_persistent <= cfg.persistent_texels {
                return None;
            }
            let new_watermark =
                scaled_watermark(cfg.persistent_texels, cfg.reset_watermark_texels, new_persistent);
            (new_total, new_persistent, new_watermark)
        }
        AtlasError::BlobTooLarge { texels, cap } => {
            if cfg.persistent_texels == dyn_cap && cap == dyn_cap {
                let target_half = dyn_cap.max(1).saturating_mul(2).max(texels);
                let raw_total = target_half.saturating_mul(2);
                let new_total = align_tex2d_total(raw_total, cfg.layout, max_texels)?;
                if new_total <= cfg.total_texels {
                    return None;
                }
                let (new_persistent, new_dyn) = if new_total / 2 >= texels {
                    let half = new_total / 2;
                    (half, new_total - half)
                } else {
                    // When clamping near max_texels (e.g. texels > max_texels / 2), bias toward
                    // new_dyn >= texels so dynamic-ring blobs are never starved while keeping
                    // 0 < watermark < persistent < total.
                    if texels.saturating_add(2) > new_total {
                        return None;
                    }
                    (new_total - texels, texels)
                };
                if new_persistent < texels && new_dyn < texels {
                    return None;
                }
                let mut new_watermark =
                    scaled_watermark(cfg.persistent_texels, cfg.reset_watermark_texels, new_persistent);
                if new_watermark >= new_persistent {
                    new_watermark = new_persistent.saturating_sub(1);
                }
                (new_total, new_persistent, new_watermark)
            } else if cap == dyn_cap {
                let target_dyn = dyn_cap.max(1).saturating_mul(2).max(texels);
                let raw_total = cfg.persistent_texels.saturating_add(target_dyn);
                let new_total = align_tex2d_total(raw_total, cfg.layout, max_texels)?;
                let (new_persistent, new_dyn, new_watermark) =
                    if new_total.saturating_sub(cfg.persistent_texels) >= texels {
                        (
                            cfg.persistent_texels,
                            new_total - cfg.persistent_texels,
                            cfg.reset_watermark_texels,
                        )
                    } else {
                        if texels.saturating_add(2) > new_total {
                            return None;
                        }
                        let np = new_total - texels;
                        let mut nw =
                            scaled_watermark(cfg.persistent_texels, cfg.reset_watermark_texels, np);
                        if nw >= np {
                            nw = np.saturating_sub(1);
                        }
                        (np, texels, nw)
                    };
                if new_total <= cfg.total_texels || new_dyn < texels {
                    return None;
                }
                (new_total, new_persistent, new_watermark)
            } else {
                let target_persistent = cfg.persistent_texels.max(1).saturating_mul(2).max(texels);
                let raw_total = target_persistent.saturating_add(dyn_cap);
                let new_total = align_tex2d_total(raw_total, cfg.layout, max_texels)?;
                let new_persistent = new_total.saturating_sub(dyn_cap);
                if new_total <= cfg.total_texels || new_persistent < texels {
                    return None;
                }
                let mut new_watermark =
                    scaled_watermark(cfg.persistent_texels, cfg.reset_watermark_texels, new_persistent);
                if new_watermark >= new_persistent {
                    new_watermark = new_persistent.saturating_sub(1);
                }
                (new_total, new_persistent, new_watermark)
            }
        }
        _ => return None,
    };

    Some(AtlasConfig {
        total_texels: new_total,
        persistent_texels: new_persistent,
        reset_watermark_texels: new_watermark,
        layout: cfg.layout,
        texel_format: cfg.texel_format,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum RenderBatchKind {
    Rect,
    HbGpuDraw,
    HbGpuPaint,
    Image { tex_id: u32 },
    BitmapGlyph { bitmap_id: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RenderBatch {
    scissor: [u32; 4],
    kind: RenderBatchKind,
    range: Range<u32>,
}

struct StorageBuf {
    buf: wgpu::Buffer,
    cap_bytes: usize,
}

impl StorageBuf {
    fn new(device: &wgpu::Device, label: &str, min_bytes: usize, usage: wgpu::BufferUsages) -> Self {
        let cap_bytes = min_bytes.max(256);
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: cap_bytes as u64,
            usage,
            mapped_at_creation: false,
        });
        Self { buf, cap_bytes }
    }

    fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        label: &str,
        bytes: &[u8],
    ) -> bool {
        let needed = bytes.len().max(256);
        let mut reallocated = false;
        if needed > self.cap_bytes {
            let new_cap = needed.next_power_of_two();
            let usage = self.buf.usage();
            self.buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: new_cap as u64,
                usage,
                mapped_at_creation: false,
            });
            self.cap_bytes = new_cap;
            reallocated = true;
        }
        if !bytes.is_empty() {
            queue.write_buffer(&self.buf, 0, bytes);
        }
        reallocated
    }
}

struct LoweringColors {
    placeholder: [f32; 4],
    error: [f32; 4],
}

impl LoweringColors {
    fn from_theme(theme: &Theme) -> Self {
        let placeholder = theme
            .color("thing.placeholder")
            .unwrap_or_else(fallback_color);
        let error = theme.color("thing.error").unwrap_or_else(fallback_color);
        Self {
            placeholder: rgba_to_f32(&placeholder),
            error: rgba_to_f32(&error),
        }
    }
}

pub struct HbGpuWgpuRenderer {
    is_srgb: bool,
    globals_buf: wgpu::Buffer,
    clips_buf: StorageBuf,
    instances_buf: StorageBuf,
    stops_buf: StorageBuf,
    atlas_buf: wgpu::Buffer,
    main_bgl: wgpu::BindGroupLayout,
    image_bgl: wgpu::BindGroupLayout,
    main_bg: wgpu::BindGroup,
    img_sampler: wgpu::Sampler,
    fallback_image_bg: wgpu::BindGroup,
    rect_pipeline: wgpu::RenderPipeline,
    draw_pipeline: wgpu::RenderPipeline,
    paint_pipeline: wgpu::RenderPipeline,
    image_pipeline: wgpu::RenderPipeline,
    encoder: HbGpuEncoder,
    atlas: HbGpuAtlas,
    compiler: GpuFrameCompiler,
    next_frame_id: u64,
    last_compiled_frame_id: u64,
    pending_submit_frame_id: Option<u64>,
    completed_frame_id: Arc<AtomicU64>,
    device_lost: Arc<AtomicBool>,
    cpu_clips: Vec<GpuClipEntry>,
    cpu_instances: Vec<GpuInstanceData>,
    cpu_stops: Vec<GpuStopData>,
    render_batches: Vec<RenderBatch>,
    pub image_cache: ImageCache,
    uploaded_images: HashMap<u32, wgpu::BindGroup>,
    deferred_image_evictions: Vec<u32>,
    uploaded_bitmaps: HashMap<u32, wgpu::BindGroup>,
}

impl HbGpuWgpuRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("hbgpu.wgsl"),
            source: wgpu::ShaderSource::Wgsl(UI_SHADER_WGSL.into()),
        });

        let globals_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hbgpu_globals"),
            size: std::mem::size_of::<GpuGlobals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(
            &globals_buf,
            0,
            bytemuck::bytes_of(&GpuGlobals {
                logical_viewport: [1.0, 1.0],
                phys_viewport: [1.0, 1.0],
                dpr: 1.0,
                is_srgb: u32::from(target_format.is_srgb()),
                _pad0: 0,
                _pad1: 0,
            }),
        );

        let ro_storage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        let clips_buf = StorageBuf::new(
            device,
            "hbgpu_clips",
            4096.max(std::mem::size_of::<GpuClipEntry>()),
            ro_storage,
        );
        let instances_buf = StorageBuf::new(
            device,
            "hbgpu_instances",
            131_072.max(std::mem::size_of::<GpuInstanceData>()),
            ro_storage,
        );
        let stops_buf = StorageBuf::new(
            device,
            "hbgpu_stops",
            8192.max(std::mem::size_of::<GpuStopData>()),
            ro_storage,
        );
        let atlas_bytes = u64::from(ATLAS_TOTAL_TEXELS) * 16;
        let atlas_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hbgpu_atlas"),
            size: atlas_bytes,
            usage: ro_storage,
            mapped_at_creation: false,
        });

        let bgl_entry = |binding: u32, ty: wgpu::BufferBindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let main_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hbgpu_main_bgl"),
            entries: &[
                bgl_entry(0, wgpu::BufferBindingType::Uniform),
                bgl_entry(1, wgpu::BufferBindingType::Storage { read_only: true }),
                bgl_entry(2, wgpu::BufferBindingType::Storage { read_only: true }),
                bgl_entry(3, wgpu::BufferBindingType::Storage { read_only: true }),
                bgl_entry(4, wgpu::BufferBindingType::Storage { read_only: true }),
            ],
        });

        let image_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hbgpu_image_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let img_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("hbgpu_img_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let fallback_image_bg = Self::upload_rgba_texture(
            device,
            queue,
            &image_bgl,
            &img_sampler,
            1,
            1,
            &[255, 255, 255, 255],
        );

        let main_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hbgpu_main_layout"),
            bind_group_layouts: &[Some(&main_bgl)],
            immediate_size: 0,
        });
        let img_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hbgpu_img_layout"),
            bind_group_layouts: &[Some(&main_bgl), Some(&image_bgl)],
            immediate_size: 0,
        });

        let target = [Some(wgpu::ColorTargetState {
            format: target_format,
            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        })];

        let mk_pipe = |label, layout: &wgpu::PipelineLayout, vs, fs| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    targets: &target,
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };

        let rect_pipeline = mk_pipe("hbgpu_rect", &main_layout, "vs_rect", "fs_rect");
        let draw_pipeline = mk_pipe("hbgpu_draw", &main_layout, "vs_hbgpu", "fs_hbgpu_draw");
        let paint_pipeline = mk_pipe("hbgpu_paint", &main_layout, "vs_hbgpu", "fs_hbgpu_paint");
        let image_pipeline = mk_pipe("hbgpu_image", &img_layout, "vs_image", "fs_image");

        let main_bg = Self::build_main_bg(
            device,
            &main_bgl,
            &globals_buf,
            &clips_buf.buf,
            &instances_buf.buf,
            &stops_buf.buf,
            &atlas_buf,
        );

        let encoder = HbGpuEncoder::new().expect("create HbGpuEncoder");
        let atlas = HbGpuAtlas::new(AtlasConfig {
            total_texels: ATLAS_TOTAL_TEXELS,
            persistent_texels: ATLAS_PERSISTENT_TEXELS,
            reset_watermark_texels: ATLAS_RESET_WATERMARK_TEXELS,
            layout: AtlasLayout::Linear,
            texel_format: AtlasTexelFormat::Rgba32I,
        })
        .expect("create HbGpuAtlas");

        Self {
            is_srgb: target_format.is_srgb(),
            globals_buf,
            clips_buf,
            instances_buf,
            stops_buf,
            atlas_buf,
            main_bgl,
            image_bgl,
            main_bg,
            img_sampler,
            fallback_image_bg,
            rect_pipeline,
            draw_pipeline,
            paint_pipeline,
            image_pipeline,
            encoder,
            atlas,
            compiler: GpuFrameCompiler::new(),
            next_frame_id: 1,
            last_compiled_frame_id: 0,
            pending_submit_frame_id: None,
            completed_frame_id: Arc::new(AtomicU64::new(0)),
            device_lost: Arc::new(AtomicBool::new(false)),
            cpu_clips: Vec::new(),
            cpu_instances: Vec::new(),
            cpu_stops: Vec::new(),
            render_batches: Vec::new(),
            image_cache: ImageCache::default(),
            uploaded_images: HashMap::new(),
            deferred_image_evictions: Vec::new(),
            uploaded_bitmaps: HashMap::new(),
        }
    }

    fn upload_rgba_texture(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        image_bgl: &wgpu::BindGroupLayout,
        img_sampler: &wgpu::Sampler,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> wgpu::BindGroup {
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hbgpu_image_tex"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            size,
        );
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hbgpu_image_bg"),
            layout: image_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(img_sampler),
                },
            ],
        })
    }

    fn build_main_bg(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        globals: &wgpu::Buffer,
        clips: &wgpu::Buffer,
        instances: &wgpu::Buffer,
        stops: &wgpu::Buffer,
        atlas: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hbgpu_main_bg"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: clips.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: instances.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: stops.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: atlas.as_entire_binding(),
                },
            ],
        })
    }

    pub fn set_asset_dir(&mut self, asset_dir: Option<PathBuf>) {
        self.image_cache.set_asset_dir(asset_dir);
    }

    pub fn set_device_lost(&mut self, device_lost: Arc<AtomicBool>) {
        self.device_lost = device_lost;
    }

    fn alloc_frame_id(&mut self) -> u64 {
        let id = self.next_frame_id;
        self.next_frame_id += 1;
        id
    }

    pub fn mark_submitted(&mut self, queue: &wgpu::Queue) {
        if let Some(frame_id) = self.pending_submit_frame_id.take() {
            let completed = Arc::clone(&self.completed_frame_id);
            queue.on_submitted_work_done(move || {
                completed.fetch_max(frame_id, Ordering::Release);
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn prepare_and_upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        measure: &mut HbGpuMeasure,
        theme: &Theme,
        ir: &RenderIr,
        width_px: u32,
        height_px: u32,
        dpr: f32,
        on_embed: Option<&mut dyn FnMut(EmbedEvent)>,
    ) {
        let max_texels = (device.limits().max_storage_buffer_binding_size / 16)
            .min(u64::from(ATLAS_MAX_TEXELS)) as u32;
        self.prepare_and_upload_with_limit(
            device,
            queue,
            measure,
            theme,
            ir,
            width_px,
            height_px,
            dpr,
            on_embed,
            max_texels,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_and_upload_with_limit(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        measure: &mut HbGpuMeasure,
        theme: &Theme,
        ir: &RenderIr,
        width_px: u32,
        height_px: u32,
        dpr: f32,
        on_embed: Option<&mut dyn FnMut(EmbedEvent)>,
        max_texels: u32,
    ) {
        let _ = device.poll(wgpu::PollType::Poll);
        if self.device_lost.load(Ordering::Acquire) {
            self.render_batches.clear();
            return;
        }

        let w_px = width_px.max(1);
        let h_px = height_px.max(1);
        let dpr_safe = if dpr.is_finite() && dpr > 0.0 { dpr } else { 1.0 };
        let logical_w = (w_px as f32 / dpr_safe).max(1.0);
        let logical_h = (h_px as f32 / dpr_safe).max(1.0);

        queue.write_buffer(
            &self.globals_buf,
            0,
            bytemuck::bytes_of(&GpuGlobals {
                logical_viewport: [logical_w, logical_h],
                phys_viewport: [w_px as f32, h_px as f32],
                dpr: dpr_safe,
                is_srgb: u32::from(self.is_srgb),
                _pad0: 0,
                _pad1: 0,
            }),
        );

        let colors = LoweringColors::from_theme(theme);
        let mut need_rebind = false;
        let mut compiled_frame: Option<GpuFrame> = None;
        let mut pending_err: Option<CompileError> = None;

        let frame_id = self.alloc_frame_id();
        let done = self.completed_frame_id.load(Ordering::Acquire).min(frame_id);

        match self.compiler.compile(
            ir,
            measure,
            &mut self.encoder,
            &mut self.atlas,
            frame_id,
            done,
        ) {
            Ok(CompiledFrame { frame, atlas_delta }) => {
                self.last_compiled_frame_id = frame_id;
                self.pending_submit_frame_id = Some(frame_id);
                if atlas_delta.full_reset {
                    self.uploaded_bitmaps.clear();
                }
                Self::upload_atlas_delta(queue, &self.atlas_buf, &atlas_delta);
                compiled_frame = Some(frame);
            }
            Err(err) => {
                pending_err = Some(err);
            }
        }

        if let Some(err) = pending_err.take() {
            let is_atlas_overflow = matches!(
                err,
                CompileError::Atlas(
                    AtlasError::ResetPending { .. }
                        | AtlasError::PersistentAtlasFull { .. }
                        | AtlasError::DynamicRingFull { .. }
                        | AtlasError::BlobTooLarge { .. }
                )
            );
            if !is_atlas_overflow {
                log::error!("GpuFrameCompiler failed: {err}");
                self.render_batches.clear();
                return;
            }

            // Fast path: desktop `thing-native` uses a bounded 100 ms GPU drain to reclaim the
            // dynamic ring / pending reset without blocking long; 60-120 FPS `thing-ffi` game hosts
            // instead advance `completed_frame_id` non-blockingly from their frame fence.
            match device.poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(Duration::from_millis(100)),
            }) {
                Ok(_) if !self.device_lost.load(Ordering::Acquire) => {
                    let retry_frame_id = self.alloc_frame_id();
                    let retired = self
                        .completed_frame_id
                        .fetch_max(self.last_compiled_frame_id, Ordering::AcqRel)
                        .max(self.last_compiled_frame_id)
                        .min(retry_frame_id);
                    match self.compiler.compile(
                        ir,
                        measure,
                        &mut self.encoder,
                        &mut self.atlas,
                        retry_frame_id,
                        retired,
                    ) {
                        Ok(CompiledFrame { frame, atlas_delta }) => {
                            self.last_compiled_frame_id = retry_frame_id;
                            self.pending_submit_frame_id = Some(retry_frame_id);
                            if atlas_delta.full_reset {
                                self.uploaded_bitmaps.clear();
                            }
                            Self::upload_atlas_delta(queue, &self.atlas_buf, &atlas_delta);
                            compiled_frame = Some(frame);
                        }
                        Err(retry_err) => {
                            pending_err = Some(retry_err);
                        }
                    }
                }
                Ok(_) => {
                    log::warn!("GPU device lost while polling for atlas reset");
                    self.render_batches.clear();
                    return;
                }
                Err(poll_err) => {
                    log::warn!("GPU poll failed during atlas reset retry: {poll_err}");
                    self.render_batches.clear();
                    return;
                }
            }

            // Growth path: grow overflowing region (up to 4 steps) instead of blanking the frame.
            if compiled_frame.is_none() {
                for _ in 0..4 {
                    let Some(err) = pending_err.take() else {
                        break;
                    };
                    let atlas_err = match &err {
                        CompileError::Atlas(
                            e @ (AtlasError::DynamicRingFull { .. }
                            | AtlasError::PersistentAtlasFull { .. }
                            | AtlasError::BlobTooLarge { .. }),
                        ) => e,
                        _ => {
                            log::error!("GpuFrameCompiler failed after GPU poll retry: {err}");
                            self.render_batches.clear();
                            return;
                        }
                    };
                    let cur_cfg = self.atlas.config();
                    let Some(new_cfg) = next_atlas_config(cur_cfg, atlas_err, max_texels) else {
                        log::error!(
                            "GpuFrameCompiler failed after atlas limit ({} texels): {err}",
                            cur_cfg.total_texels
                        );
                        self.render_batches.clear();
                        return;
                    };
                    let new_atlas = match HbGpuAtlas::new(new_cfg) {
                        Ok(a) => a,
                        Err(cfg_err) => {
                            log::error!("HbGpuAtlas resize failed: {cfg_err:?}");
                            self.render_batches.clear();
                            return;
                        }
                    };
                    let new_bytes = u64::from(new_cfg.total_texels)
                        * u64::from(new_cfg.texel_format.bytes_per_texel());
                    self.atlas_buf = device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("hbgpu_atlas"),
                        size: new_bytes,
                        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    self.atlas = new_atlas;
                    self.uploaded_bitmaps.clear();
                    // Rebuild main_bg immediately so it can never stay bound to the replaced
                    // atlas_buf if a subsequent growth step fails and returns early.
                    self.main_bg = Self::build_main_bg(
                        device,
                        &self.main_bgl,
                        &self.globals_buf,
                        &self.clips_buf.buf,
                        &self.instances_buf.buf,
                        &self.stops_buf.buf,
                        &self.atlas_buf,
                    );
                    log::info!(
                        "Grew hbgpu atlas {} -> {} texels (persistent={}, watermark={}, dyn={})",
                        cur_cfg.total_texels,
                        new_cfg.total_texels,
                        new_cfg.persistent_texels,
                        new_cfg.reset_watermark_texels,
                        new_cfg.total_texels - new_cfg.persistent_texels,
                    );

                    let grow_frame_id = self.alloc_frame_id();
                    let grow_done = self
                        .completed_frame_id
                        .load(Ordering::Acquire)
                        .min(grow_frame_id);
                    match self.compiler.compile(
                        ir,
                        measure,
                        &mut self.encoder,
                        &mut self.atlas,
                        grow_frame_id,
                        grow_done,
                    ) {
                        Ok(CompiledFrame { frame, atlas_delta }) => {
                            self.last_compiled_frame_id = grow_frame_id;
                            self.pending_submit_frame_id = Some(grow_frame_id);
                            if atlas_delta.full_reset {
                                self.uploaded_bitmaps.clear();
                            }
                            Self::upload_atlas_delta(queue, &self.atlas_buf, &atlas_delta);
                            compiled_frame = Some(frame);
                            break;
                        }
                        Err(next_err) => {
                            pending_err = Some(next_err);
                        }
                    }
                }
            }
        }

        let Some(frame) = compiled_frame else {
            if let Some(err) = pending_err {
                log::error!("GpuFrameCompiler failed after atlas growth retries: {err}");
            }
            self.render_batches.clear();
            return;
        };

        self.pack_frame(
            device,
            queue,
            &frame,
            &colors,
            w_px,
            h_px,
            dpr_safe,
            on_embed,
        );

        need_rebind |= self.clips_buf.upload(
            device,
            queue,
            "hbgpu_clips",
            bytemuck::cast_slice(&self.cpu_clips),
        );
        need_rebind |= self.instances_buf.upload(
            device,
            queue,
            "hbgpu_instances",
            bytemuck::cast_slice(&self.cpu_instances),
        );
        need_rebind |= self.stops_buf.upload(
            device,
            queue,
            "hbgpu_stops",
            bytemuck::cast_slice(&self.cpu_stops),
        );

        if need_rebind {
            self.main_bg = Self::build_main_bg(
                device,
                &self.main_bgl,
                &self.globals_buf,
                &self.clips_buf.buf,
                &self.instances_buf.buf,
                &self.stops_buf.buf,
                &self.atlas_buf,
            );
        }
    }

    fn upload_atlas_delta(
        queue: &wgpu::Queue,
        atlas_buf: &wgpu::Buffer,
        delta: &AtlasDelta<'_>,
    ) {
        if delta.chunks.is_empty() {
            return;
        }
        let bpt = delta.texel_format.bytes_per_texel() as u64;
        for chunk in delta.chunks {
            let start = chunk.byte_offset as usize;
            let end = start + chunk.byte_len as usize;
            if let Some(slice) = delta.staging_bytes.get(start..end) {
                if !slice.is_empty() {
                    queue.write_buffer(
                        atlas_buf,
                        u64::from(chunk.dst_texel_offset) * bpt,
                        slice,
                    );
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn pack_frame(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &GpuFrame,
        colors: &LoweringColors,
        width_px: u32,
        height_px: u32,
        dpr: f32,
        mut on_embed: Option<&mut dyn FnMut(EmbedEvent)>,
    ) {
        self.cpu_clips.clear();
        self.cpu_instances.clear();
        self.cpu_stops.clear();
        self.render_batches.clear();

        // Drain image evictions deferred from the previous frame and any out-of-band evictions
        // before resolving this frame's image instances.
        for evicted_id in self.deferred_image_evictions.drain(..) {
            self.uploaded_images.remove(&evicted_id);
        }
        for evicted_id in self.image_cache.take_evicted() {
            self.uploaded_images.remove(&evicted_id);
        }
        let mut used_image_ids: HashSet<u32> = HashSet::new();

        self.cpu_clips.extend(frame.clips.iter().map(|c| GpuClipEntry {
            rect: [c.rect.x, c.rect.y, c.rect.w, c.rect.h],
            radii: [c.radii.tl, c.radii.tr, c.radii.br, c.radii.bl],
            inv_abcd: [
                c.inv_transform.a,
                c.inv_transform.b,
                c.inv_transform.c,
                c.inv_transform.d,
            ],
            inv_txty: [c.inv_transform.tx, c.inv_transform.ty],
            parent: c.parent.map_or(-1, |id| id as i32),
            _pad: 0,
        }));

        self.cpu_stops.extend(frame.stops.iter().map(|s| GpuStopData {
            color: rgba_to_f32(&s.color),
            offset: s.offset,
            _pad: [0; 3],
        }));

        for up in &frame.bitmap_uploads {
            let start = up.byte_offset as usize;
            let end = start.saturating_add(up.byte_len as usize);
            if up.width > 0
                && up.height > 0
                && let Some(rgba) = frame.bitmap_staging.get(start..end)
                && rgba.len() == (up.width as usize) * (up.height as usize) * 4
            {
                let bg = Self::upload_rgba_texture(
                    device,
                    queue,
                    &self.image_bgl,
                    &self.img_sampler,
                    up.width,
                    up.height,
                    rgba,
                );
                self.uploaded_bitmaps.insert(up.bitmap_id, bg);
            }
        }

        for batch in &frame.batches {
            let scissor = match batch.scissor {
                Some(r) => {
                    let x0 = ((r.x * dpr).floor().max(0.0) as u32).min(width_px);
                    let y0 = ((r.y * dpr).floor().max(0.0) as u32).min(height_px);
                    let x1 = (((r.x + r.w) * dpr).ceil().max(0.0) as u32).min(width_px);
                    let y1 = (((r.y + r.h) * dpr).ceil().max(0.0) as u32).min(height_px);
                    let w = x1.saturating_sub(x0);
                    let h = y1.saturating_sub(y0);
                    if w == 0 || h == 0 {
                        continue;
                    }
                    [x0, y0, w, h]
                }
                None => [0, 0, width_px, height_px],
            };

            let clip_id = batch.clip_id.map_or(-1, |id| id as i32);
            let start = batch.start as usize;
            let end = start.saturating_add(batch.count as usize).min(frame.instances.len());
            let slice = &frame.instances[start..end];

            match batch.kind {
                GpuBatchKind::SolidRect | GpuBatchKind::GradientRect => {
                    for &inst in slice {
                        self.push_render_instance(
                            scissor,
                            RenderBatchKind::Rect,
                            pack_instance(inst, clip_id),
                        );
                    }
                }
                GpuBatchKind::HbGpuDraw => {
                    for &inst in slice {
                        self.push_render_instance(
                            scissor,
                            RenderBatchKind::HbGpuDraw,
                            pack_instance(inst, clip_id),
                        );
                    }
                }
                GpuBatchKind::HbGpuPaint => {
                    for &inst in slice {
                        self.push_render_instance(
                            scissor,
                            RenderBatchKind::HbGpuPaint,
                            pack_instance(inst, clip_id),
                        );
                    }
                }
                GpuBatchKind::Image => {
                    for &inst in slice {
                        let resolved = frame
                            .image(&inst)
                            .and_then(|img| frame.str(img.uri))
                            .and_then(|uri| self.image_cache.resolve(uri));
                        if let Some((tex_id, _)) = resolved {
                            used_image_ids.insert(tex_id);
                            if let std::collections::hash_map::Entry::Vacant(e) =
                                self.uploaded_images.entry(tex_id)
                            {
                                if let Some(decoded) = self.image_cache.get_by_id(tex_id) {
                                    let bg = Self::upload_rgba_texture(
                                        device,
                                        queue,
                                        &self.image_bgl,
                                        &self.img_sampler,
                                        decoded.width,
                                        decoded.height,
                                        &decoded.rgba,
                                    );
                                    e.insert(bg);
                                }
                            }
                            self.push_render_instance(
                                scissor,
                                RenderBatchKind::Image { tex_id },
                                pack_instance(inst, clip_id),
                            );
                        } else {
                            self.push_placeholder(scissor, clip_id, inst, colors);
                        }
                    }
                }
                GpuBatchKind::Embed => {
                    for &inst in slice {
                        if let Some(hook) = on_embed.as_deref_mut() {
                            if let Some(emb) = frame.embed(&inst) {
                                let slot_kind = frame.str(emb.slot_kind).unwrap_or("").to_string();
                                let slot_id = frame.str(emb.slot_id).unwrap_or("").to_string();
                                hook(EmbedEvent {
                                    rect: transform_embed_rect(&inst),
                                    slot_kind,
                                    slot_id,
                                });
                            }
                        }
                        self.push_placeholder(scissor, clip_id, inst, colors);
                    }
                }
                GpuBatchKind::BitmapGlyph => {
                    for &inst in slice {
                        self.push_render_instance(
                            scissor,
                            RenderBatchKind::BitmapGlyph {
                                bitmap_id: inst.data_offset,
                            },
                            pack_instance(inst, clip_id),
                        );
                    }
                }
            }
        }

        for evicted_id in self.image_cache.take_evicted() {
            if used_image_ids.contains(&evicted_id) {
                self.deferred_image_evictions.push(evicted_id);
            } else {
                self.uploaded_images.remove(&evicted_id);
            }
        }
    }

    fn push_placeholder(
        &mut self,
        scissor: [u32; 4],
        clip_id: i32,
        inst: GpuInstance,
        colors: &LoweringColors,
    ) {
        let mut fill = pack_instance(inst, clip_id);
        fill.color = colors.placeholder;
        fill.stroke_width = 0.0;
        fill.flags = 0;
        fill.data_offset = 0;
        fill.data_len = 0;
        self.push_render_instance(scissor, RenderBatchKind::Rect, fill);

        let mut stroke = fill;
        stroke.color = colors.error;
        stroke.stroke_width = 1.0;
        self.push_render_instance(scissor, RenderBatchKind::Rect, stroke);
    }

    fn push_render_instance(
        &mut self,
        scissor: [u32; 4],
        kind: RenderBatchKind,
        data: GpuInstanceData,
    ) {
        let idx = self.cpu_instances.len() as u32;
        self.cpu_instances.push(data);
        if let Some(last) = self.render_batches.last_mut() {
            if last.scissor == scissor && last.kind == kind {
                last.range.end = idx + 1;
                return;
            }
        }
        self.render_batches.push(RenderBatch {
            scissor,
            kind,
            range: idx..(idx + 1),
        });
    }

    pub fn record_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        clear_color: wgpu::Color,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("hbgpu_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear_color),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        pass.set_bind_group(0, &self.main_bg, &[]);
        for batch in &self.render_batches {
            if batch.scissor[2] == 0 || batch.scissor[3] == 0 {
                continue;
            }
            pass.set_scissor_rect(
                batch.scissor[0],
                batch.scissor[1],
                batch.scissor[2],
                batch.scissor[3],
            );
            match &batch.kind {
                RenderBatchKind::Rect => {
                    pass.set_pipeline(&self.rect_pipeline);
                    pass.draw(0..4, batch.range.clone());
                }
                RenderBatchKind::HbGpuDraw => {
                    pass.set_pipeline(&self.draw_pipeline);
                    pass.draw(0..4, batch.range.clone());
                }
                RenderBatchKind::HbGpuPaint => {
                    pass.set_pipeline(&self.paint_pipeline);
                    pass.draw(0..4, batch.range.clone());
                }
                RenderBatchKind::Image { tex_id } => {
                    let bg = self
                        .uploaded_images
                        .get(tex_id)
                        .unwrap_or(&self.fallback_image_bg);
                    pass.set_pipeline(&self.image_pipeline);
                    pass.set_bind_group(1, bg, &[]);
                    pass.draw(0..4, batch.range.clone());
                }
                RenderBatchKind::BitmapGlyph { bitmap_id } => {
                    let bg = self
                        .uploaded_bitmaps
                        .get(bitmap_id)
                        .unwrap_or(&self.fallback_image_bg);
                    pass.set_pipeline(&self.image_pipeline);
                    pass.set_bind_group(1, bg, &[]);
                    pass.draw(0..4, batch.range.clone());
                }
            }
        }
    }
}

fn transform_embed_rect(inst: &GpuInstance) -> Rect {
    let p0 = inst
        .transform
        .transform_point((inst.bounds[0], inst.bounds[1]));
    let p1 = inst
        .transform
        .transform_point((inst.bounds[2], inst.bounds[1]));
    let p2 = inst
        .transform
        .transform_point((inst.bounds[0], inst.bounds[3]));
    let p3 = inst
        .transform
        .transform_point((inst.bounds[2], inst.bounds[3]));
    let min_x = p0.0.min(p1.0).min(p2.0).min(p3.0);
    let min_y = p0.1.min(p1.1).min(p2.1).min(p3.1);
    let max_x = p0.0.max(p1.0).max(p2.0).max(p3.0);
    let max_y = p0.1.max(p1.1).max(p2.1).max(p3.1);
    Rect {
        x: min_x,
        y: min_y,
        w: (max_x - min_x).max(0.0),
        h: (max_y - min_y).max(0.0),
    }
}

fn pack_instance(inst: GpuInstance, clip_id: i32) -> GpuInstanceData {
    GpuInstanceData::from_instance(inst, clip_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;
    use crate::commands::rgba_u8;
    use thing_core::render::{CornerRadii, FillPaint, PathOp, RenderOp};

    fn create_headless_device() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .ok()?;
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("thing-native-hbgpu-wgpu-test"),
            required_features: wgpu::Features::empty(),
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .ok()
    }

    fn path_ir(cache_key: Option<u64>) -> RenderIr {
        let mut ir = RenderIr::default();
        let ops = ir.push_path_ops(&[PathOp::Arc {
            cx: 40.0,
            cy: 40.0,
            radius: 24.0,
            start_rad: 0.0,
            end_rad: PI,
            stroke_width: 4.0,
        }]);
        ir.push_op(RenderOp::Path {
            origin: (0.0, 0.0),
            ops,
            cache_key,
            fill: Some(FillPaint::Solid(rgba_u8(80, 240, 140, 255))),
            stroke: None,
            stroke_paint: None,
            shadow: None,
        });
        ir
    }

    #[test]
    fn reset_pending_recovers_without_non_monotonic_frame_id_when_adapter_present() {
        let Some((device, queue)) = create_headless_device() else {
            return;
        };

        let mut measure = HbGpuMeasure::new();
        let theme = Theme::std();
        let mut renderer =
            HbGpuWgpuRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb);
        renderer.atlas = HbGpuAtlas::new(AtlasConfig {
            total_texels: 4096,
            persistent_texels: 2048,
            reset_watermark_texels: 1,
            layout: AtlasLayout::Linear,
            texel_format: AtlasTexelFormat::Rgba32I,
        })
        .expect("create small-watermark atlas");

        // Frame 1: persistent path allocation exceeds watermark=1 and arms PendingReset
        // with last_served_frame_id=1 while completed_frame_id remains 0.
        let ir1 = path_ir(Some(0x1111));
        renderer.prepare_and_upload(
            &device,
            &queue,
            &mut measure,
            &theme,
            &ir1,
            200,
            200,
            1.0,
            None,
        );
        assert!(!renderer.render_batches.is_empty());
        assert_eq!(renderer.last_compiled_frame_id, 1);
        assert_eq!(renderer.next_frame_id, 2);
        assert_eq!(renderer.completed_frame_id.load(Ordering::Acquire), 0);

        // Frame 2: completed_frame_id (0) < last_served_frame_id (1) hits ResetPending on
        // frame_id=2; retry must allocate monotonic retry_frame_id=3, retire 1, reset the
        // atlas, and compile non-empty batches.
        let ir2 = path_ir(None);
        renderer.prepare_and_upload(
            &device,
            &queue,
            &mut measure,
            &theme,
            &ir2,
            200,
            200,
            1.0,
            None,
        );
        assert!(!renderer.render_batches.is_empty());
        assert_eq!(renderer.last_compiled_frame_id, 3);
        assert_eq!(renderer.next_frame_id, 4);
        assert!(renderer.completed_frame_id.load(Ordering::Acquire) >= 1);

        // Frame 3: subsequent frame compiles cleanly on the reset atlas without wedging.
        let ir3 = path_ir(Some(0x2222));
        renderer.prepare_and_upload(
            &device,
            &queue,
            &mut measure,
            &theme,
            &ir3,
            200,
            200,
            1.0,
            None,
        );
        assert!(!renderer.render_batches.is_empty());
        assert_eq!(renderer.last_compiled_frame_id, 4);
        assert_eq!(renderer.next_frame_id, 5);
    }

    #[test]
    fn prepare_and_upload_preserves_on_embed_across_multiple_embed_batches() {
        let Some((device, queue)) = create_headless_device() else {
            return;
        };

        let mut measure = HbGpuMeasure::new();
        let theme = Theme::std();
        let mut renderer =
            HbGpuWgpuRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb);

        let mut ir = RenderIr::default();
        let k1 = ir.push_str("webview");
        let id1 = ir.push_str("slot-a");
        ir.push_op(RenderOp::Embed {
            rect: Rect {
                x: 10.0,
                y: 12.0,
                w: 40.0,
                h: 20.0,
            },
            slot_kind: k1,
            slot_id: id1,
        });
        // Intervening SolidRect forces a separate Embed batch in GpuFrame.
        ir.push_op(RenderOp::FillRect {
            rect: Rect {
                x: 0.0,
                y: 0.0,
                w: 10.0,
                h: 10.0,
            },
            radii: CornerRadii::ZERO,
            fill: FillPaint::Solid(rgba_u8(255, 255, 255, 255)),
            shadow: None,
        });
        let k2 = ir.push_str("terminal");
        let id2 = ir.push_str("slot-b");
        ir.push_op(RenderOp::Embed {
            rect: Rect {
                x: 60.0,
                y: 15.0,
                w: 50.0,
                h: 30.0,
            },
            slot_kind: k2,
            slot_id: id2,
        });

        let mut events = Vec::new();
        renderer.prepare_and_upload(
            &device,
            &queue,
            &mut measure,
            &theme,
            &ir,
            200,
            200,
            1.0,
            Some(&mut |ev| events.push(ev)),
        );
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].slot_kind, "webview");
        assert_eq!(events[0].slot_id, "slot-a");
        assert_eq!(events[1].slot_kind, "terminal");
        assert_eq!(events[1].slot_id, "slot-b");
    }

    #[test]
    fn translated_embed_emits_screen_space_rect() {
        use thing_core::render::Affine2D;

        let inst = GpuInstance {
            bounds: [10.0, 12.0, 50.0, 32.0],
            radii: [0.0; 4],
            transform: Affine2D::translate(120.0, 80.0),
            color: [1.0; 4],
            opacity: 1.0,
            stroke_width: 0.0,
            shadow_blur_px: 0.0,
            atlas_offset: 0,
            flags: 0,
            data_offset: 0,
            data_len: 0,
            gradient: [0.0; 4],
        };
        assert_eq!(
            transform_embed_rect(&inst),
            Rect {
                x: 130.0,
                y: 92.0,
                w: 40.0,
                h: 20.0,
            }
        );

        let Some((device, queue)) = create_headless_device() else {
            return;
        };
        let mut measure = HbGpuMeasure::new();
        let theme = Theme::std();
        let mut renderer =
            HbGpuWgpuRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb);

        let mut ir = RenderIr::default();
        let kind = ir.push_str("gl.viewport");
        let id = ir.push_str("lobby");
        ir.push_op(RenderOp::TransformPush {
            matrix: Affine2D::translate(120.0, 80.0),
        });
        ir.push_op(RenderOp::Embed {
            rect: Rect {
                x: 10.0,
                y: 12.0,
                w: 40.0,
                h: 20.0,
            },
            slot_kind: kind,
            slot_id: id,
        });
        ir.push_op(RenderOp::TransformPop);

        let mut events = Vec::new();
        renderer.prepare_and_upload(
            &device,
            &queue,
            &mut measure,
            &theme,
            &ir,
            400,
            300,
            1.0,
            Some(&mut |ev| events.push(ev)),
        );
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].rect,
            Rect {
                x: 130.0,
                y: 92.0,
                w: 40.0,
                h: 20.0,
            }
        );
    }

    #[test]
    fn next_atlas_config_grows_overflowing_region_and_clamps_to_max() {
        let base = AtlasConfig {
            total_texels: ATLAS_TOTAL_TEXELS,
            persistent_texels: ATLAS_PERSISTENT_TEXELS,
            reset_watermark_texels: ATLAS_RESET_WATERMARK_TEXELS,
            layout: AtlasLayout::Linear,
            texel_format: AtlasTexelFormat::Rgba32I,
        };

        // 1. DynamicRingFull doubles dynamic ring (65_536 -> 131_072) and preserves persistent.
        let grown_dyn = next_atlas_config(
            base,
            &AtlasError::DynamicRingFull { needed: 12_000, free: 4_000 },
            ATLAS_MAX_TEXELS,
        )
        .expect("DynamicRingFull grows");
        assert_eq!(grown_dyn.persistent_texels, ATLAS_PERSISTENT_TEXELS);
        assert_eq!(grown_dyn.reset_watermark_texels, ATLAS_RESET_WATERMARK_TEXELS);
        assert_eq!(
            grown_dyn.total_texels - grown_dyn.persistent_texels,
            131_072
        );
        assert!(HbGpuAtlas::new(grown_dyn).is_ok());

        // 2. PersistentAtlasFull doubles persistent region and scales watermark proportionally.
        let grown_pers = next_atlas_config(
            base,
            &AtlasError::PersistentAtlasFull {
                needed: 40_000,
                free: 5_000,
                retiring_epoch: 1,
                wait_for_frame_id: 1,
            },
            ATLAS_MAX_TEXELS,
        )
        .expect("PersistentAtlasFull grows");
        assert_eq!(grown_pers.persistent_texels, ATLAS_PERSISTENT_TEXELS * 2);
        assert_eq!(
            grown_pers.total_texels - grown_pers.persistent_texels,
            65_536
        );
        assert!(grown_pers.reset_watermark_texels <= grown_pers.persistent_texels);
        assert!(grown_pers.reset_watermark_texels > ATLAS_RESET_WATERMARK_TEXELS);
        assert!(HbGpuAtlas::new(grown_pers).is_ok());

        // 3. BlobTooLarge handles both dynamic cap and persistent cap, guaranteeing space for texels.
        let blob_dyn = next_atlas_config(
            base,
            &AtlasError::BlobTooLarge { texels: 200_000, cap: 65_536 },
            ATLAS_MAX_TEXELS,
        )
        .expect("dynamic BlobTooLarge grows to fit texels");
        assert_eq!(blob_dyn.persistent_texels, ATLAS_PERSISTENT_TEXELS);
        assert!(blob_dyn.total_texels - blob_dyn.persistent_texels >= 200_000);
        assert!(HbGpuAtlas::new(blob_dyn).is_ok());

        let blob_pers = next_atlas_config(
            base,
            &AtlasError::BlobTooLarge { texels: 500_000, cap: ATLAS_PERSISTENT_TEXELS },
            ATLAS_MAX_TEXELS,
        )
        .expect("persistent BlobTooLarge grows to fit texels");
        assert!(blob_pers.persistent_texels >= 500_000);
        assert_eq!(blob_pers.total_texels - blob_pers.persistent_texels, 65_536);
        assert!(HbGpuAtlas::new(blob_pers).is_ok());

        // 4. Clamping at max_texels returns None when already at cap or needed exceeds max_texels.
        let at_cap = AtlasConfig {
            total_texels: ATLAS_MAX_TEXELS,
            persistent_texels: ATLAS_PERSISTENT_TEXELS,
            reset_watermark_texels: ATLAS_RESET_WATERMARK_TEXELS,
            layout: AtlasLayout::Linear,
            texel_format: AtlasTexelFormat::Rgba32I,
        };
        assert_eq!(
            next_atlas_config(
                at_cap,
                &AtlasError::DynamicRingFull { needed: 1_000, free: 100 },
                ATLAS_MAX_TEXELS,
            ),
            None
        );
        assert_eq!(
            next_atlas_config(
                base,
                &AtlasError::BlobTooLarge { texels: ATLAS_MAX_TEXELS + 1, cap: 65_536 },
                ATLAS_MAX_TEXELS,
            ),
            None
        );
        assert_eq!(
            next_atlas_config(
                base,
                &AtlasError::ResetPending {
                    retiring_epoch: 1,
                    wait_for_frame_id: 1,
                    completed_frame_id: 0,
                },
                ATLAS_MAX_TEXELS,
            ),
            None
        );

        // 5. BlobTooLarge clamping near max_texels (texels = 3_000_000, max_texels = 4_194_304)
        // must not starve new_dyn below texels on 50/50 or asymmetric splits, keeping watermark < persistent < total.
        let split_50_50 = AtlasConfig {
            total_texels: 262_144,
            persistent_texels: 131_072,
            reset_watermark_texels: 114_688,
            layout: AtlasLayout::Linear,
            texel_format: AtlasTexelFormat::Rgba32I,
        };
        let clamped_50 = next_atlas_config(
            split_50_50,
            &AtlasError::BlobTooLarge { texels: 3_000_000, cap: 131_072 },
            ATLAS_MAX_TEXELS,
        )
        .expect("50/50 BlobTooLarge clamping near max_texels succeeds");
        assert_eq!(clamped_50.total_texels, ATLAS_MAX_TEXELS);
        assert!(clamped_50.total_texels - clamped_50.persistent_texels >= 3_000_000);
        assert!(clamped_50.reset_watermark_texels < clamped_50.persistent_texels);
        assert!(clamped_50.persistent_texels < clamped_50.total_texels);
        assert!(HbGpuAtlas::new(clamped_50).is_ok());

        let asym_full = AtlasConfig {
            total_texels: 2_000_000,
            persistent_texels: 1_500_000,
            reset_watermark_texels: 1_250_000,
            layout: AtlasLayout::Linear,
            texel_format: AtlasTexelFormat::Rgba32I,
        };
        let clamped_asym = next_atlas_config(
            asym_full,
            &AtlasError::BlobTooLarge { texels: 3_000_000, cap: 500_000 },
            ATLAS_MAX_TEXELS,
        )
        .expect("asymmetric dynamic BlobTooLarge clamping near max_texels succeeds");
        assert_eq!(clamped_asym.total_texels, ATLAS_MAX_TEXELS);
        assert!(clamped_asym.total_texels - clamped_asym.persistent_texels >= 3_000_000);
        assert!(clamped_asym.reset_watermark_texels < clamped_asym.persistent_texels);
        assert!(clamped_asym.persistent_texels < clamped_asym.total_texels);
        assert!(HbGpuAtlas::new(clamped_asym).is_ok());
    }

    #[test]
    fn dense_frame_exceeding_initial_dynamic_ring_succeeds_after_next_atlas_config_growth() {
        let mut measure = HbGpuMeasure::new();
        let mut enc = HbGpuEncoder::new().unwrap();
        let mut compiler = GpuFrameCompiler::new();

        // Build a dense frame with many uncached cubic stroked paths exceeding 65_536 dynamic texels.
        let mut ir = RenderIr::default();
        let paint = FillPaint::Solid(rgba_u8(220, 230, 255, 255 ));
        let mut ops_vec = Vec::new();
        for i in 0..8 {
            let y = 10.0 + (i as f32) * 18.0;
            ops_vec.push(PathOp::MoveTo { x: 10.0, y });
            ops_vec.push(PathOp::CubicTo {
                c1x: 40.0,
                c1y: y - 12.0,
                c2x: 80.0,
                c2y: y + 12.0,
                x: 110.0,
                y,
            });
            ops_vec.push(PathOp::CubicTo {
                c1x: 140.0,
                c1y: y - 12.0,
                c2x: 180.0,
                c2y: y + 12.0,
                x: 210.0,
                y,
            });
        }
        let span = ir.push_path_ops(&ops_vec);
        for _ in 0..45 {
            ir.push_op(RenderOp::Path {
                origin: (0.0, 0.0),
                ops: span,
                cache_key: None,
                fill: Some(paint),
                stroke: Some(thing_core::render::StrokeStyle {
                    width: 2.0,
                    cap: thing_core::render::StrokeCap::Round,
                    join: thing_core::render::StrokeJoin::Round,
                    miter_limit: 4.0,
                }),
                stroke_paint: Some(paint),
                shadow: None,
            });
        }

        let mut cfg = AtlasConfig {
            total_texels: ATLAS_TOTAL_TEXELS,
            persistent_texels: ATLAS_PERSISTENT_TEXELS,
            reset_watermark_texels: ATLAS_RESET_WATERMARK_TEXELS,
            layout: AtlasLayout::Linear,
            texel_format: AtlasTexelFormat::Rgba32I,
        };
        let mut atlas = HbGpuAtlas::new(cfg).unwrap();
        let err = match compiler.compile(&ir, &mut measure, &mut enc, &mut atlas, 1, 0) {
            Err(CompileError::Atlas(e @ AtlasError::DynamicRingFull { .. })) => e,
            Ok(_) => panic!("expected dense frame to overflow 65_536-texel dynamic ring"),
            Err(other) => panic!("unexpected error: {other}"),
        };

        let mut frame_id = 2u64;
        let mut last_err = err;
        let compiled_batches = loop {
            cfg = next_atlas_config(cfg, &last_err, ATLAS_MAX_TEXELS)
                .expect("next_atlas_config must grow dynamic ring");
            atlas = HbGpuAtlas::new(cfg).unwrap();
            match compiler.compile(&ir, &mut measure, &mut enc, &mut atlas, frame_id, 0) {
                Ok(c) => break c.frame.batches.len(),
                Err(CompileError::Atlas(e @ AtlasError::DynamicRingFull { .. })) => {
                    last_err = e;
                    frame_id += 1;
                    assert!(frame_id <= 6, "did not converge within 4 growth steps");
                }
                Err(other) => panic!("unexpected error after growth: {other}"),
            }
        };
        assert!(compiled_batches >= 1);
        assert!(cfg.total_texels > ATLAS_TOTAL_TEXELS);
    }

    #[test]
    fn prepare_and_upload_grows_atlas_and_rebinds_main_bg_when_adapter_present() {
        let Some((device, queue)) = create_headless_device() else {
            return;
        };

        let mut measure = HbGpuMeasure::new();
        let theme = Theme::std();
        let mut renderer =
            HbGpuWgpuRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb);

        // Shrink initial atlas dynamic ring to 1024 texels so a moderate uncached frame forces growth.
        renderer.atlas = HbGpuAtlas::new(AtlasConfig {
            total_texels: 3072,
            persistent_texels: 2048,
            reset_watermark_texels: 1536,
            layout: AtlasLayout::Linear,
            texel_format: AtlasTexelFormat::Rgba32I,
        })
        .unwrap();

        let mut ir = RenderIr::default();
        let paint = FillPaint::Solid(rgba_u8(200, 240, 180, 255 ));
        let span = ir.push_path_ops(&[
            PathOp::MoveTo { x: 10.0, y: 10.0 },
            PathOp::CubicTo {
                c1x: 40.0,
                c1y: 0.0,
                c2x: 80.0,
                c2y: 40.0,
                x: 110.0,
                y: 10.0,
            },
            PathOp::CubicTo {
                c1x: 140.0,
                c1y: 0.0,
                c2x: 180.0,
                c2y: 40.0,
                x: 210.0,
                y: 10.0,
            },
        ]);
        for _ in 0..8 {
            ir.push_op(RenderOp::Path {
                origin: (0.0, 0.0),
                ops: span,
                cache_key: None,
                fill: None,
                stroke: Some(thing_core::render::StrokeStyle {
                    width: 2.0,
                    cap: thing_core::render::StrokeCap::Round,
                    join: thing_core::render::StrokeJoin::Round,
                    miter_limit: 4.0,
                }),
                stroke_paint: Some(paint),
                shadow: None,
            });
        }

        renderer.prepare_and_upload(
            &device,
            &queue,
            &mut measure,
            &theme,
            &ir,
            320,
            240,
            1.0,
            None,
        );
        assert!(
            !renderer.render_batches.is_empty(),
            "dense frame must recover via atlas growth instead of blanking"
        );
        let grown_total = renderer.atlas.config().total_texels;
        assert!(grown_total > 3072);
        assert_eq!(renderer.atlas_buf.size(), u64::from(grown_total) * 16);

        // Render pass must succeed against the rebound main_bg + new atlas_buf.
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("growth_test_target"),
            size: wgpu::Extent3d {
                width: 320,
                height: 240,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("growth_test_enc"),
        });
        renderer.record_pass(&mut encoder, &view, wgpu::Color::BLACK);
        queue.submit(Some(encoder.finish()));
        renderer.mark_submitted(&queue);
        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(Duration::from_secs(2)),
        });
    }

    #[test]
    fn failed_growth_retry_never_leaves_main_bg_stranded_on_old_atlas_buf() {
        let Some((device, queue)) = create_headless_device() else {
            return;
        };

        let mut measure = HbGpuMeasure::new();
        let theme = Theme::std();
        let mut renderer =
            HbGpuWgpuRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb);

        // Start with 3072 total (1024 dyn_cap). Limit growth to 4096 (2048 dyn_cap) while submitting
        // a dense frame needing >2048 dyn texels: step 1 grows 3072 -> 4096 and swaps atlas_buf,
        // then step 2 hits the 4096 cap and returns early.
        renderer.atlas = HbGpuAtlas::new(AtlasConfig {
            total_texels: 3072,
            persistent_texels: 2048,
            reset_watermark_texels: 1536,
            layout: AtlasLayout::Linear,
            texel_format: AtlasTexelFormat::Rgba32I,
        })
        .unwrap();

        let mut dense_ir = RenderIr::default();
        let paint = FillPaint::Solid(rgba_u8(200, 240, 180, 255 ));
        let span = dense_ir.push_path_ops(&[
            PathOp::MoveTo { x: 10.0, y: 10.0 },
            PathOp::CubicTo {
                c1x: 40.0,
                c1y: 0.0,
                c2x: 80.0,
                c2y: 40.0,
                x: 110.0,
                y: 10.0,
            },
            PathOp::CubicTo {
                c1x: 140.0,
                c1y: 0.0,
                c2x: 180.0,
                c2y: 40.0,
                x: 210.0,
                y: 10.0,
            },
        ]);
        for _ in 0..20 {
            dense_ir.push_op(RenderOp::Path {
                origin: (0.0, 0.0),
                ops: span,
                cache_key: None,
                fill: Some(paint),
                stroke: Some(thing_core::render::StrokeStyle {
                    width: 2.0,
                    cap: thing_core::render::StrokeCap::Round,
                    join: thing_core::render::StrokeJoin::Round,
                    miter_limit: 4.0,
                }),
                stroke_paint: Some(paint),
                shadow: None,
            });
        }

        let old_buf_size = renderer.atlas_buf.size();
        assert_eq!(old_buf_size, u64::from(ATLAS_TOTAL_TEXELS) * 16);
        renderer.prepare_and_upload_with_limit(
            &device,
            &queue,
            &mut measure,
            &theme,
            &dense_ir,
            320,
            240,
            1.0,
            None,
            4096,
        );
        assert!(renderer.render_batches.is_empty());
        assert_eq!(renderer.atlas.config().total_texels, 4096);
        assert_eq!(renderer.atlas_buf.size(), 4096 * 16);
        assert_ne!(renderer.atlas_buf.size(), old_buf_size);

        // Next frame fits cleanly in the 4096 atlas WITHOUT triggering another rebind; main_bg
        // must already be bound to the new 4096 atlas_buf so record_pass + submit succeed.
        let small_ir = path_ir(None);
        renderer.prepare_and_upload_with_limit(
            &device,
            &queue,
            &mut measure,
            &theme,
            &small_ir,
            320,
            240,
            1.0,
            None,
            4096,
        );
        assert!(!renderer.render_batches.is_empty());

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("stranded_rebind_test_target"),
            size: wgpu::Extent3d {
                width: 320,
                height: 240,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("stranded_rebind_test_enc"),
        });
        renderer.record_pass(&mut encoder, &view, wgpu::Color::BLACK);
        queue.submit(Some(encoder.finish()));
        renderer.mark_submitted(&queue);
        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(Duration::from_secs(2)),
        });
    }

    #[test]
    fn bitmap_glyph_uploads_are_isolated_from_image_cache_eviction() {
        let Some((device, queue)) = create_headless_device() else {
            return;
        };
        let mut renderer = HbGpuWgpuRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb);
        let theme = Theme::std();
        let colors = LoweringColors::from_theme(&theme);

        // Pack a frame with a BitmapGlyph upload
        let frame = GpuFrame {
            atlas_layout: AtlasLayout::Linear,
            atlas_epoch: 1,
            batches: vec![thing_hbgpu::GpuBatch {
                kind: GpuBatchKind::BitmapGlyph,
                start: 0,
                count: 1,
                atlas_epoch: 1,
                scissor: None,
                clip_id: None,
            }],
            instances: vec![GpuInstance {
                bounds: [0.0, 0.0, 16.0, 16.0],
                radii: [0.0; 4],
                transform: thing_core::render::Affine2D::IDENTITY,
                color: [1.0; 4],
                opacity: 1.0,
                stroke_width: 0.0,
                shadow_blur_px: 0.0,
                atlas_offset: 0,
                flags: 0,
                data_offset: 42,
                data_len: 0,
                gradient: [0.0; 4],
            }],
            clips: Vec::new(),
            stops: Vec::new(),
            strings: String::new(),
            images: Vec::new(),
            embeds: Vec::new(),
            bitmap_uploads: vec![thing_hbgpu::GpuBitmapUpload {
                bitmap_id: 42,
                width: 1,
                height: 1,
                byte_offset: 0,
                byte_len: 4,
            }],
            bitmap_staging: vec![255, 128, 0, 255],
        };
        renderer.pack_frame(&device, &queue, &frame, &colors, 64, 64, 1.0, None);
        assert!(renderer.uploaded_bitmaps.contains_key(&42));
        assert_eq!(renderer.render_batches.len(), 1);
        assert!(matches!(renderer.render_batches[0].kind, RenderBatchKind::BitmapGlyph { bitmap_id: 42 }));

        // Even if image_cache evicts ID 42, uploaded_bitmaps must remain intact.
        renderer.uploaded_images.insert(
            42,
            HbGpuWgpuRenderer::upload_rgba_texture(
                &device,
                &queue,
                &renderer.image_bgl,
                &renderer.img_sampler,
                1,
                1,
                &[0, 0, 0, 255],
            ),
        );
        let _ = renderer.image_cache.take_evicted();
        assert!(renderer.uploaded_bitmaps.contains_key(&42));
    }

    #[test]
    fn same_frame_image_eviction_defers_bind_group_removal_to_next_frame() {
        let Some((device, queue)) = create_headless_device() else {
            return;
        };
        let mut renderer = HbGpuWgpuRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb);
        // Cap at 8 bytes (two 1x1 RGBA images); a 3rd 1x1 image in the same frame evicts the 1st.
        renderer.image_cache = ImageCache::with_limits(None, 8);
        let theme = Theme::std();
        let colors = LoweringColors::from_theme(&theme);

        // 1x1 RGBA PNGs (3 distinct URIs so image_cache doesn't dedup them).
        let make_1x1_png_uri = |rgba: [u8; 4]| -> String {
            const B64: &[u8; 64] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut png_bytes = Vec::new();
            {
                let mut enc = png::Encoder::new(&mut png_bytes, 1, 1);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                let mut writer = enc.write_header().unwrap();
                writer.write_image_data(&rgba).unwrap();
            }
            let mut out = String::from("data:image/png;base64,");
            for chunk in png_bytes.chunks(3) {
                let b0 = chunk[0] as usize;
                let b1 = *chunk.get(1).unwrap_or(&0) as usize;
                let b2 = *chunk.get(2).unwrap_or(&0) as usize;
                let n = (b0 << 16) | (b1 << 8) | b2;
                out.push(B64[(n >> 18) & 63] as char);
                out.push(B64[(n >> 12) & 63] as char);
                out.push(if chunk.len() > 1 { B64[(n >> 6) & 63] as char } else { '=' });
                out.push(if chunk.len() > 2 { B64[n & 63] as char } else { '=' });
            }
            out
        };

        let uri1 = make_1x1_png_uri([255, 0, 0, 255]);
        let uri2 = make_1x1_png_uri([0, 255, 0, 255]);
        let uri3 = make_1x1_png_uri([0, 0, 255, 255]);

        let mut strings = String::new();
        let push_span = |s: &mut String, val: &str| -> thing_core::render::IrSpan<u8> {
            let start = s.len() as u32;
            s.push_str(val);
            thing_core::render::IrSpan::new(start, val.len() as u32)
        };
        let s1 = push_span(&mut strings, &uri1);
        let s2 = push_span(&mut strings, &uri2);
        let s3 = push_span(&mut strings, &uri3);

        let mk_img_inst = |idx: u32| GpuInstance {
            bounds: [0.0, 0.0, 16.0, 16.0],
            radii: [0.0; 4],
            transform: thing_core::render::Affine2D::IDENTITY,
            color: [1.0; 4],
            opacity: 1.0,
            stroke_width: 0.0,
            shadow_blur_px: 0.0,
            atlas_offset: 0,
            flags: 0,
            data_offset: idx,
            data_len: 0,
            gradient: [0.0; 4],
        };
        let mk_img = |uri| thing_hbgpu::GpuImage {
            uri,
            alt: thing_core::render::IrSpan::EMPTY,
        };

        let frame1 = GpuFrame {
            atlas_layout: AtlasLayout::Linear,
            atlas_epoch: 1,
            batches: vec![thing_hbgpu::GpuBatch {
                kind: GpuBatchKind::Image,
                start: 0,
                count: 3,
                atlas_epoch: 1,
                scissor: None,
                clip_id: None,
            }],
            instances: vec![mk_img_inst(0), mk_img_inst(1), mk_img_inst(2)],
            clips: Vec::new(),
            stops: Vec::new(),
            strings,
            images: vec![mk_img(s1), mk_img(s2), mk_img(s3)],
            embeds: Vec::new(),
            bitmap_uploads: Vec::new(),
            bitmap_staging: Vec::new(),
        };

        renderer.pack_frame(&device, &queue, &frame1, &colors, 64, 64, 1.0, None);
        // Image 0 was evicted mid-frame by image 2, yet its BindGroup MUST remain in uploaded_images
        // for Frame 1's draw pass!
        assert!(renderer.uploaded_images.contains_key(&0), "same-frame evicted image 0 must survive for draw");
        assert!(renderer.uploaded_images.contains_key(&1));
        assert!(renderer.uploaded_images.contains_key(&2));
        assert_eq!(renderer.deferred_image_evictions, vec![0]);

        // Frame 2 with no images drains deferred_image_evictions and frees image 0's BindGroup.
        let empty_frame = GpuFrame {
            atlas_layout: AtlasLayout::Linear,
            atlas_epoch: 1,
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
        renderer.pack_frame(&device, &queue, &empty_frame, &colors, 64, 64, 1.0, None);
        assert!(!renderer.uploaded_images.contains_key(&0), "deferred eviction must free image 0 on next frame");
        assert!(renderer.deferred_image_evictions.is_empty());
        assert!(renderer.uploaded_images.contains_key(&1));
        assert!(renderer.uploaded_images.contains_key(&2));
    }
}
