//! Eric Lengyel's Slug quadratic-Bezier GPU text rendering algorithm
//! (US Patent 10,373,352, dedicated to the public domain 2026-03-17),
//! paired with SDF rounded-rect/capsule instancing, ear-clipped polygons,
//! textured images, and rounded clip-stack evaluation on `wgpu 30`.

use std::collections::HashMap;
use std::path::PathBuf;

use bytemuck::{Pod, Zeroable};
use skrifa::instance::{Location, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::TableProvider;
use skrifa::{FontRef, GlyphId, MetadataProvider, Tag};
use thing_core::layout::FontId;
use thing_core::render::RenderCommand;
use wgpu::util::DeviceExt;

use crate::commands::{
    ClipEntry, DrawBatchKind, EmbedEvent, GlyphInstance, GlyphResolver, ImageCache, ImageInstance,
    LoweredScene, LoweringColors, PolyVertex, ShapeInstance, lower_commands,
};
use crate::host::NativeHost;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Globals {
    pub viewport: [f32; 2],
    pub is_srgb: u32,
    pub _pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq)]
pub struct Curve {
    pub p0: [f32; 2],
    pub p1: [f32; 2],
    pub p2: [f32; 2],
    pub max_xy: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq, Eq)]
pub struct Band {
    pub offset: u32,
    pub count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq)]
pub struct GlyphMeta {
    pub bbox: [f32; 4],
    pub h_band_offset: u32,
    pub h_band_count: u32,
    pub v_band_offset: u32,
    pub v_band_count: u32,
}

pub struct QuadPen {
    pub curves: Vec<Curve>,
    start: [f32; 2],
    cur: [f32; 2],
    has_subpath: bool,
}

impl Default for QuadPen {
    fn default() -> Self {
        Self::new()
    }
}

impl QuadPen {
    pub fn new() -> Self {
        Self {
            curves: Vec::new(),
            start: [0.0, 0.0],
            cur: [0.0, 0.0],
            has_subpath: false,
        }
    }

    fn pt_finite(p: [f32; 2]) -> bool {
        p[0].is_finite() && p[1].is_finite()
    }

    fn push_quad(&mut self, p0: [f32; 2], p1: [f32; 2], p2: [f32; 2]) {
        if !Self::pt_finite(p0) || !Self::pt_finite(p1) || !Self::pt_finite(p2) {
            return;
        }
        let max_x = p0[0].max(p1[0]).max(p2[0]);
        let max_y = p0[1].max(p1[1]).max(p2[1]);
        self.curves.push(Curve {
            p0,
            p1,
            p2,
            max_xy: [max_x, max_y],
        });
    }

    fn push_line(&mut self, p0: [f32; 2], p2: [f32; 2]) {
        if !Self::pt_finite(p0) || !Self::pt_finite(p2) {
            return;
        }
        if (p2[0] - p0[0]).abs() < 1e-6 && (p2[1] - p0[1]).abs() < 1e-6 {
            return;
        }
        let p1 = [0.5 * (p0[0] + p2[0]), 0.5 * (p0[1] + p2[1])];
        self.push_quad(p0, p1, p2);
    }

    fn subdivide_cubic(
        &mut self,
        p0: [f32; 2],
        p1: [f32; 2],
        p2: [f32; 2],
        p3: [f32; 2],
        depth: u32,
    ) {
        if !Self::pt_finite(p0)
            || !Self::pt_finite(p1)
            || !Self::pt_finite(p2)
            || !Self::pt_finite(p3)
        {
            return;
        }
        // Upper bound on max Euclidean distance between cubic B(t) and midpoint quadratic Q(t):
        // ||p0 - 3*p1 + 3*p2 - p3|| / (18 * sqrt(3)) ~ / 31.17; / 16.0 is safely conservative.
        let dx = p0[0] - 3.0 * p1[0] + 3.0 * p2[0] - p3[0];
        let dy = p0[1] - 3.0 * p1[1] + 3.0 * p2[1] - p3[1];
        let err = (dx * dx + dy * dy).sqrt() / 16.0;
        if !err.is_finite() {
            return;
        }
        if err <= 0.5 || depth >= 8 {
            let q1 = [
                0.75 * (p1[0] + p2[0]) - 0.25 * (p0[0] + p3[0]),
                0.75 * (p1[1] + p2[1]) - 0.25 * (p0[1] + p3[1]),
            ];
            self.push_quad(p0, q1, p3);
            return;
        }
        let mid = |a: [f32; 2], b: [f32; 2]| [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
        let p01 = mid(p0, p1);
        let p12 = mid(p1, p2);
        let p23 = mid(p2, p3);
        let p012 = mid(p01, p12);
        let p123 = mid(p12, p23);
        let p0123 = mid(p012, p123);
        self.subdivide_cubic(p0, p01, p012, p0123, depth + 1);
        self.subdivide_cubic(p0123, p123, p23, p3, depth + 1);
    }
}

impl OutlinePen for QuadPen {
    fn move_to(&mut self, x: f32, y: f32) {
        if !x.is_finite() || !y.is_finite() {
            self.has_subpath = false;
            return;
        }
        self.start = [x, y];
        self.cur = [x, y];
        self.has_subpath = true;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        if !self.has_subpath || !x.is_finite() || !y.is_finite() {
            return;
        }
        let next = [x, y];
        self.push_line(self.cur, next);
        self.cur = next;
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        if !self.has_subpath
            || !cx0.is_finite()
            || !cy0.is_finite()
            || !x.is_finite()
            || !y.is_finite()
        {
            return;
        }
        let next = [x, y];
        self.push_quad(self.cur, [cx0, cy0], next);
        self.cur = next;
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        if !self.has_subpath
            || !cx0.is_finite()
            || !cy0.is_finite()
            || !cx1.is_finite()
            || !cy1.is_finite()
            || !x.is_finite()
            || !y.is_finite()
        {
            return;
        }
        let next = [x, y];
        self.subdivide_cubic(self.cur, [cx0, cy0], [cx1, cy1], next, 0);
        self.cur = next;
    }

    fn close(&mut self) {
        if self.has_subpath {
            self.push_line(self.cur, self.start);
            self.cur = self.start;
            self.has_subpath = false;
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BuiltGlyph {
    pub bbox: [f32; 4],
    pub curves: Vec<Curve>,
    pub h_bands: Vec<Vec<u32>>,
    pub v_bands: Vec<Vec<u32>>,
}

pub fn build_glyph_outlines(
    font_bytes: &[u8],
    loc: &Location,
    glyph_id: u32,
) -> Option<BuiltGlyph> {
    let font = FontRef::from_index(font_bytes, 0).ok()?;
    let outline = font.outline_glyphs().get(GlyphId::new(glyph_id))?;
    let mut pen = QuadPen::new();
    outline
        .draw(DrawSettings::unhinted(Size::unscaled(), loc), &mut pen)
        .ok()?;
    if pen.curves.is_empty() {
        return None;
    }

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for c in &pen.curves {
        for p in [c.p0, c.p1, c.p2] {
            min_x = min_x.min(p[0]);
            min_y = min_y.min(p[1]);
            max_x = max_x.max(p[0]);
            max_y = max_y.max(p[1]);
        }
    }
    if (max_x - min_x) < 1e-4 && (max_y - min_y) < 1e-4 {
        return None;
    }

    let num_h = pen.curves.len().clamp(1, 16);
    let num_v = pen.curves.len().clamp(1, 16);
    let span_y = (max_y - min_y).max(1e-4);
    let span_x = (max_x - min_x).max(1e-4);

    let mut h_bands = vec![Vec::<u32>::new(); num_h];
    let mut v_bands = vec![Vec::<u32>::new(); num_v];

    for (idx, c) in pen.curves.iter().enumerate() {
        let c_min_y = c.p0[1].min(c.p1[1]).min(c.p2[1]);
        let c_max_y = c.p0[1].max(c.p1[1]).max(c.p2[1]);
        let c_min_x = c.p0[0].min(c.p1[0]).min(c.p2[0]);
        let c_max_x = c.p0[0].max(c.p1[0]).max(c.p2[0]);

        let hy0 = (((c_min_y - min_y) / span_y) * num_h as f32 - 1e-3).floor() as isize;
        let hy1 = (((c_max_y - min_y) / span_y) * num_h as f32 + 1e-3).floor() as isize;
        let h_lo = hy0.clamp(0, num_h as isize - 1) as usize;
        let h_hi = hy1.clamp(0, num_h as isize - 1) as usize;
        for band in &mut h_bands[h_lo..=h_hi] {
            band.push(idx as u32);
        }

        let vx0 = (((c_min_x - min_x) / span_x) * num_v as f32 - 1e-3).floor() as isize;
        let vx1 = (((c_max_x - min_x) / span_x) * num_v as f32 + 1e-3).floor() as isize;
        let v_lo = vx0.clamp(0, num_v as isize - 1) as usize;
        let v_hi = vx1.clamp(0, num_v as isize - 1) as usize;
        for band in &mut v_bands[v_lo..=v_hi] {
            band.push(idx as u32);
        }
    }

    for band in &mut h_bands {
        band.sort_by(|&a, &b| {
            pen.curves[b as usize]
                .max_xy[0]
                .total_cmp(&pen.curves[a as usize].max_xy[0])
        });
    }
    for band in &mut v_bands {
        band.sort_by(|&a, &b| {
            pen.curves[b as usize]
                .max_xy[1]
                .total_cmp(&pen.curves[a as usize].max_xy[1])
        });
    }

    Some(BuiltGlyph {
        bbox: [min_x, min_y, max_x, max_y],
        curves: pen.curves,
        h_bands,
        v_bands,
    })
}

/// CPU-side Slug glyph table keyed by `(font_id, glyph_id)`.
/// Font bytes are borrowed from `NativeHost::with_font_data` (`PixelMeasure`) on cache miss only.
#[derive(Default)]
pub struct GlyphAtlas {
    font_upems: HashMap<u32, f32>,
    glyph_map: HashMap<(u32, u32), Option<u32>>,
    pub curves: Vec<Curve>,
    pub bands: Vec<Band>,
    pub band_indices: Vec<u32>,
    pub glyph_metas: Vec<GlyphMeta>,
    pub dirty: bool,
}

impl GlyphAtlas {
    pub fn font_upem(&mut self, font_id: u32, host: &NativeHost) -> Option<f32> {
        if let Some(&upem) = self.font_upems.get(&font_id) {
            return Some(upem);
        }
        let upem = host.with_font_data(FontId(font_id), |bytes, _, _, _| {
            let font = FontRef::from_index(bytes, 0).ok()?;
            let u = font.head().ok()?.units_per_em();
            (u > 0).then_some(f32::from(u))
        })??;
        self.font_upems.insert(font_id, upem);
        Some(upem)
    }

    pub fn ensure_glyph(&mut self, font_id: u32, glyph_id: u32, host: &NativeHost) -> Option<u32> {
        if let Some(&cached) = self.glyph_map.get(&(font_id, glyph_id)) {
            return cached;
        }
        let built_opt = host.with_font_data(FontId(font_id), |bytes, wght, wdth, slnt| {
            let fref = FontRef::from_index(bytes, 0).ok()?;
            let loc = fref.axes().location([
                (Tag::new(b"wght"), wght),
                (Tag::new(b"wdth"), wdth),
                (Tag::new(b"slnt"), slnt),
            ]);
            build_glyph_outlines(bytes, &loc, glyph_id)
        })?;

        let res = built_opt.map(|g| {
            let curve_base = self.curves.len() as u32;
            self.curves.extend_from_slice(&g.curves);

            let h_band_offset = self.bands.len() as u32;
            let h_band_count = g.h_bands.len() as u32;
            for band in g.h_bands {
                let offset = self.band_indices.len() as u32;
                let count = band.len() as u32;
                self.band_indices
                    .extend(band.into_iter().map(|i| curve_base + i));
                self.bands.push(Band { offset, count });
            }

            let v_band_offset = self.bands.len() as u32;
            let v_band_count = g.v_bands.len() as u32;
            for band in g.v_bands {
                let offset = self.band_indices.len() as u32;
                let count = band.len() as u32;
                self.band_indices
                    .extend(band.into_iter().map(|i| curve_base + i));
                self.bands.push(Band { offset, count });
            }

            let meta_idx = self.glyph_metas.len() as u32;
            self.glyph_metas.push(GlyphMeta {
                bbox: g.bbox,
                h_band_offset,
                h_band_count,
                v_band_offset,
                v_band_count,
            });
            self.dirty = true;
            meta_idx
        });

        self.glyph_map.insert((font_id, glyph_id), res);
        res
    }
}

struct HostGlyphResolver<'a> {
    atlas: &'a mut GlyphAtlas,
    host: &'a NativeHost,
}

impl GlyphResolver for HostGlyphResolver<'_> {
    fn font_upem(&mut self, font_id: u32) -> Option<f32> {
        self.atlas.font_upem(font_id, self.host)
    }

    fn glyph_meta(&mut self, font_id: u32, glyph_id: u32) -> Option<u32> {
        self.atlas.ensure_glyph(font_id, glyph_id, self.host)
    }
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

pub struct SlugRenderer {
    is_srgb: bool,
    globals_buf: wgpu::Buffer,
    clips_buf: StorageBuf,
    shapes_buf: StorageBuf,
    curves_buf: StorageBuf,
    bands_buf: StorageBuf,
    band_indices_buf: StorageBuf,
    glyph_metas_buf: StorageBuf,
    glyphs_buf: StorageBuf,
    images_buf: StorageBuf,
    poly_vbuf: StorageBuf,
    main_bgl: wgpu::BindGroupLayout,
    image_bgl: wgpu::BindGroupLayout,
    main_bg: wgpu::BindGroup,
    img_sampler: wgpu::Sampler,
    image_bgs: HashMap<u32, wgpu::BindGroup>,
    shape_pipeline: wgpu::RenderPipeline,
    glyph_pipeline: wgpu::RenderPipeline,
    poly_pipeline: wgpu::RenderPipeline,
    image_pipeline: wgpu::RenderPipeline,
    pub atlas: GlyphAtlas,
    pub scene: LoweredScene,
    pub image_cache: ImageCache,
    uploaded_images: HashMap<u32, wgpu::BindGroup>,
}

impl SlugRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("slug.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("slug.wgsl").into()),
        });

        let globals_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("slug_globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(
            &globals_buf,
            0,
            bytemuck::bytes_of(&Globals {
                viewport: [1.0, 1.0],
                is_srgb: u32::from(target_format.is_srgb()),
                _pad: 0,
            }),
        );

        let ro_storage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        let clips_buf = StorageBuf::new(
            device,
            "slug_clips",
            4096.max(std::mem::size_of::<ClipEntry>()),
            ro_storage,
        );
        let shapes_buf = StorageBuf::new(
            device,
            "slug_shapes",
            65536.max(std::mem::size_of::<ShapeInstance>()),
            ro_storage,
        );
        let curves_buf = StorageBuf::new(device, "slug_curves", 262144, ro_storage);
        let bands_buf = StorageBuf::new(device, "slug_bands", 65536, ro_storage);
        let band_indices_buf = StorageBuf::new(device, "slug_band_indices", 131072, ro_storage);
        let glyph_metas_buf = StorageBuf::new(device, "slug_glyph_metas", 32768, ro_storage);
        let glyphs_buf = StorageBuf::new(
            device,
            "slug_glyphs",
            262144.max(std::mem::size_of::<GlyphInstance>()),
            ro_storage,
        );
        let images_buf = StorageBuf::new(
            device,
            "slug_images",
            4096.max(std::mem::size_of::<ImageInstance>()),
            ro_storage,
        );
        let poly_vbuf = StorageBuf::new(
            device,
            "slug_poly_verts",
            16384.max(std::mem::size_of::<PolyVertex>()),
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        );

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
            label: Some("slug_main_bgl"),
            entries: &[
                bgl_entry(0, wgpu::BufferBindingType::Uniform),
                bgl_entry(1, wgpu::BufferBindingType::Storage { read_only: true }),
                bgl_entry(2, wgpu::BufferBindingType::Storage { read_only: true }),
                bgl_entry(3, wgpu::BufferBindingType::Storage { read_only: true }),
                bgl_entry(4, wgpu::BufferBindingType::Storage { read_only: true }),
                bgl_entry(5, wgpu::BufferBindingType::Storage { read_only: true }),
                bgl_entry(6, wgpu::BufferBindingType::Storage { read_only: true }),
                bgl_entry(7, wgpu::BufferBindingType::Storage { read_only: true }),
                bgl_entry(8, wgpu::BufferBindingType::Storage { read_only: true }),
            ],
        });

        let image_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("slug_image_bgl"),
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
            label: Some("slug_img_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        // Fallback 1x1 transparent white texture so image_bgs always stays initialized if needed.
        let fallback_bg = Self::upload_rgba_texture(
            device,
            queue,
            &image_bgl,
            &img_sampler,
            1,
            1,
            &[255, 255, 255, 255],
        );
        let mut image_bgs = HashMap::new();
        image_bgs.insert(u32::MAX, fallback_bg);

        let main_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("slug_main_layout"),
            bind_group_layouts: &[Some(&main_bgl)],
            immediate_size: 0,
        });
        let img_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("slug_img_layout"),
            bind_group_layouts: &[Some(&main_bgl), Some(&image_bgl)],
            immediate_size: 0,
        });

        let blend = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let target = [Some(wgpu::ColorTargetState {
            format: target_format,
            blend,
            write_mask: wgpu::ColorWrites::ALL,
        })];

        let mk_pipe = |label, layout: &wgpu::PipelineLayout, vs, fs, topology, vbufs| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    buffers: vbufs,
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    targets: &target,
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };

        let shape_pipeline = mk_pipe(
            "slug_shape",
            &main_layout,
            "vs_shape",
            "fs_shape",
            wgpu::PrimitiveTopology::TriangleStrip,
            &[],
        );
        let glyph_pipeline = mk_pipe(
            "slug_glyph",
            &main_layout,
            "vs_glyph",
            "fs_glyph",
            wgpu::PrimitiveTopology::TriangleStrip,
            &[],
        );
        let poly_attrs = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 8,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Sint32,
                offset: 24,
                shader_location: 2,
            },
        ];
        let poly_vbuf_layout = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<PolyVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &poly_attrs,
        })];
        let poly_pipeline = mk_pipe(
            "slug_poly",
            &main_layout,
            "vs_poly",
            "fs_poly",
            wgpu::PrimitiveTopology::TriangleList,
            &poly_vbuf_layout,
        );
        let image_pipeline = mk_pipe(
            "slug_image",
            &img_layout,
            "vs_image",
            "fs_image",
            wgpu::PrimitiveTopology::TriangleStrip,
            &[],
        );

        let main_bg = Self::build_main_bg(
            device,
            &main_bgl,
            &globals_buf,
            &clips_buf.buf,
            &shapes_buf.buf,
            &curves_buf.buf,
            &bands_buf.buf,
            &band_indices_buf.buf,
            &glyph_metas_buf.buf,
            &glyphs_buf.buf,
            &images_buf.buf,
        );

        Self {
            is_srgb: target_format.is_srgb(),
            globals_buf,
            clips_buf,
            shapes_buf,
            curves_buf,
            bands_buf,
            band_indices_buf,
            glyph_metas_buf,
            glyphs_buf,
            images_buf,
            poly_vbuf,
            main_bgl,
            image_bgl,
            main_bg,
            img_sampler,
            image_bgs,
            shape_pipeline,
            glyph_pipeline,
            poly_pipeline,
            image_pipeline,
            atlas: GlyphAtlas::default(),
            scene: LoweredScene::default(),
            image_cache: ImageCache::default(),
            uploaded_images: HashMap::new(),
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
        let tex = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("slug_image_tex"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            rgba,
        );
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("slug_image_bg"),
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

    #[allow(clippy::too_many_arguments)]
    fn build_main_bg(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        globals: &wgpu::Buffer,
        clips: &wgpu::Buffer,
        shapes: &wgpu::Buffer,
        curves: &wgpu::Buffer,
        bands: &wgpu::Buffer,
        band_indices: &wgpu::Buffer,
        glyph_metas: &wgpu::Buffer,
        glyphs: &wgpu::Buffer,
        images: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("slug_main_bg"),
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
                    resource: shapes.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: curves.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: bands.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: band_indices.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: glyph_metas.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: glyphs.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: images.as_entire_binding(),
                },
            ],
        })
    }

    pub fn set_asset_dir(&mut self, asset_dir: Option<PathBuf>) {
        self.image_cache.set_asset_dir(asset_dir);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn prepare_and_upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        host: &NativeHost,
        commands: &[RenderCommand],
        width_px: u32,
        height_px: u32,
        dpr: f32,
        on_embed: Option<&mut dyn FnMut(EmbedEvent)>,
    ) {
        let colors = LoweringColors::from_theme(host.theme());
        let mut resolver = HostGlyphResolver {
            atlas: &mut self.atlas,
            host,
        };
        lower_commands(
            &mut self.scene,
            commands,
            width_px,
            height_px,
            dpr,
            &colors,
            &mut self.image_cache,
            &mut resolver,
            on_embed,
        );

        for evicted_id in self.image_cache.take_evicted() {
            self.uploaded_images.remove(&evicted_id);
        }

        // Upload only image textures referenced by surviving (non-clipped) image batches.
        for batch in &self.scene.batches {
            if let DrawBatchKind::Images { tex_id, .. } = batch.kind {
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
            }
        }

        queue.write_buffer(
            &self.globals_buf,
            0,
            bytemuck::bytes_of(&Globals {
                viewport: [width_px.max(1) as f32, height_px.max(1) as f32],
                is_srgb: u32::from(self.is_srgb),
                _pad: 0,
            }),
        );

        let mut need_rebind = false;
        need_rebind |= self.clips_buf.upload(
            device,
            queue,
            "slug_clips",
            bytemuck::cast_slice(&self.scene.clips),
        );
        need_rebind |= self.shapes_buf.upload(
            device,
            queue,
            "slug_shapes",
            bytemuck::cast_slice(&self.scene.shapes),
        );
        need_rebind |= self.glyphs_buf.upload(
            device,
            queue,
            "slug_glyphs",
            bytemuck::cast_slice(&self.scene.glyphs),
        );
        need_rebind |= self.images_buf.upload(
            device,
            queue,
            "slug_images",
            bytemuck::cast_slice(&self.scene.images),
        );
        self.poly_vbuf.upload(
            device,
            queue,
            "slug_poly_verts",
            bytemuck::cast_slice(&self.scene.poly_verts),
        );

        if self.atlas.dirty {
            need_rebind |= self.curves_buf.upload(
                device,
                queue,
                "slug_curves",
                bytemuck::cast_slice(&self.atlas.curves),
            );
            need_rebind |= self.bands_buf.upload(
                device,
                queue,
                "slug_bands",
                bytemuck::cast_slice(&self.atlas.bands),
            );
            need_rebind |= self.band_indices_buf.upload(
                device,
                queue,
                "slug_band_indices",
                bytemuck::cast_slice(&self.atlas.band_indices),
            );
            need_rebind |= self.glyph_metas_buf.upload(
                device,
                queue,
                "slug_glyph_metas",
                bytemuck::cast_slice(&self.atlas.glyph_metas),
            );
            self.atlas.dirty = false;
        }

        if need_rebind {
            self.main_bg = Self::build_main_bg(
                device,
                &self.main_bgl,
                &self.globals_buf,
                &self.clips_buf.buf,
                &self.shapes_buf.buf,
                &self.curves_buf.buf,
                &self.bands_buf.buf,
                &self.band_indices_buf.buf,
                &self.glyph_metas_buf.buf,
                &self.glyphs_buf.buf,
                &self.images_buf.buf,
            );
        }
    }

    pub fn record_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        clear_color: wgpu::Color,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("slug_pass"),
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
        for batch in &self.scene.batches {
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
                DrawBatchKind::Shapes(r) => {
                    pass.set_pipeline(&self.shape_pipeline);
                    pass.draw(0..4, r.clone());
                }
                DrawBatchKind::Glyphs(r) => {
                    pass.set_pipeline(&self.glyph_pipeline);
                    pass.draw(0..4, r.clone());
                }
                DrawBatchKind::Polys(r) => {
                    pass.set_pipeline(&self.poly_pipeline);
                    pass.set_vertex_buffer(0, self.poly_vbuf.buf.slice(..));
                    pass.draw(r.clone(), 0..1);
                }
                DrawBatchKind::Images { range, tex_id } => {
                    let bg = self
                        .uploaded_images
                        .get(tex_id)
                        .or_else(|| self.image_bgs.get(&u32::MAX))
                        .expect("fallback image bind group exists");
                    pass.set_pipeline(&self.image_pipeline);
                    pass.set_bind_group(1, bg, &[]);
                    pass.draw(0..4, range.clone());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skrifa::MetadataProvider;

    fn ubuntu_sans() -> Vec<u8> {
        include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf").to_vec()
    }

    #[test]
    fn outline_pen_cubic_subdivision_and_degenerate_line() {
        let mut pen = QuadPen::new();
        pen.move_to(0.0, 0.0);
        pen.curve_to(0.0, 200.0, 200.0, 200.0, 200.0, 0.0);
        pen.quad_to(100.0, -50.0, 0.0, 0.0);
        // Zero-length line must be skipped
        pen.line_to(0.0, 0.0);
        pen.close();
        // Second close without subpath must be a no-op
        pen.close();
        assert!(pen.curves.len() >= 3);
        let last = pen.curves.last().unwrap();
        assert_eq!(last.p0, [200.0, 0.0]);
        assert_eq!(last.p1, [100.0, -50.0]);
        assert_eq!(last.p2, [0.0, 0.0]);

        // Collinear cubic stops after 1 subdivision
        let mut flat = QuadPen::new();
        flat.move_to(0.0, 0.0);
        flat.curve_to(100.0, 0.0, 200.0, 0.0, 300.0, 0.0);
        assert_eq!(flat.curves.len(), 1);
        assert_eq!(flat.curves[0].p1, [150.0, 0.0]);

        // Curved cubic subdivision keeps max error <= 0.5 font units against true cubic
        let (p0, p1, p2, p3) = ([0.0f32, 0.0], [0.0, 400.0], [400.0, -200.0], [400.0, 200.0]);
        let mut pen2 = QuadPen::new();
        pen2.move_to(p0[0], p0[1]);
        pen2.curve_to(p1[0], p1[1], p2[0], p2[1], p3[0], p3[1]);
        assert!(pen2.curves.len() >= 4);
        let eval_cubic = |t: f32| -> [f32; 2] {
            let u = 1.0 - t;
            [
                u * u * u * p0[0] + 3.0 * u * u * t * p1[0] + 3.0 * u * t * t * p2[0] + t * t * t * p3[0],
                u * u * u * p0[1] + 3.0 * u * u * t * p1[1] + 3.0 * u * t * t * p2[1] + t * t * t * p3[1],
            ]
        };
        for i in 0..=40 {
            let pt = eval_cubic(i as f32 / 40.0);
            let min_dist = pen2
                .curves
                .iter()
                .flat_map(|c| {
                    (0..=256).map(move |k| {
                        let s = k as f32 / 256.0;
                        let r = 1.0 - s;
                        let q = [
                            r * r * c.p0[0] + 2.0 * r * s * c.p1[0] + s * s * c.p2[0],
                            r * r * c.p0[1] + 2.0 * r * s * c.p1[1] + s * s * c.p2[1],
                        ];
                        ((q[0] - pt[0]).powi(2) + (q[1] - pt[1]).powi(2)).sqrt()
                    })
                })
                .fold(f32::INFINITY, f32::min);
            assert!(min_dist <= 0.6, "cubic subdivision deviated by {min_dist}");
        }
    }

    #[test]
    fn slug_band_invariant_whitespace_and_var_axes() {
        let bytes = ubuntu_sans();
        let fref = FontRef::from_index(&bytes, 0).unwrap();
        let charmap = fref.charmap();

        let space_gid = charmap.map(' ').unwrap();
        let loc_reg = fref.axes().location([("wght", 400.0), ("wdth", 100.0)]);
        assert!(build_glyph_outlines(&bytes, &loc_reg, space_gid.to_u32()).is_none());

        let b_gid = charmap.map('B').unwrap();
        let built_reg = build_glyph_outlines(&bytes, &loc_reg, b_gid.to_u32()).unwrap();
        assert!((1..=16).contains(&built_reg.h_bands.len()));
        assert!((1..=16).contains(&built_reg.v_bands.len()));
        for band in &built_reg.h_bands {
            for w in band.windows(2) {
                assert!(
                    built_reg.curves[w[0] as usize].max_xy[0]
                        >= built_reg.curves[w[1] as usize].max_xy[0]
                );
            }
        }
        for band in &built_reg.v_bands {
            for w in band.windows(2) {
                assert!(
                    built_reg.curves[w[0] as usize].max_xy[1]
                        >= built_reg.curves[w[1] as usize].max_xy[1]
                );
            }
        }

        let loc_bold_cond = fref.axes().location([("wght", 800.0), ("wdth", 75.0)]);
        let built_bold = build_glyph_outlines(&bytes, &loc_bold_cond, b_gid.to_u32()).unwrap();
        assert_ne!(built_reg.bbox, built_bold.bbox);
    }

    #[test]
    fn glyph_atlas_caches_hits_and_differentiates_variable_font_ids() {
        let bytes = ubuntu_sans();
        let fref = FontRef::from_index(&bytes, 0).unwrap();
        let gid_a = fref.charmap().map('A').unwrap().to_u32();
        let gid_space = fref.charmap().map(' ').unwrap().to_u32();

        let mut host = NativeHost::new("renderer.native", 15_000);
        let reg = host.register_font(bytes.clone(), 400.0, 100.0, 0.0).unwrap();
        let bold = host.register_font(bytes, 700.0, 87.5, 0.0).unwrap();
        assert_ne!(reg, bold);

        let mut atlas = GlyphAtlas::default();
        assert_eq!(atlas.font_upem(reg.0, &host), Some(1000.0));
        assert_eq!(atlas.font_upem(99, &host), None);

        let idx_reg = atlas.ensure_glyph(reg.0, gid_a, &host).unwrap();
        let first_curves = atlas.curves.len() as u32;
        let idx_bold = atlas.ensure_glyph(bold.0, gid_a, &host).unwrap();
        assert_ne!(idx_reg, idx_bold);
        assert_ne!(
            atlas.glyph_metas[idx_reg as usize].bbox,
            atlas.glyph_metas[idx_bold as usize].bbox
        );
        // Second glyph band indices must offset by first_curves
        let meta_bold = atlas.glyph_metas[idx_bold as usize];
        let b0 = atlas.bands[meta_bold.h_band_offset as usize];
        assert!(atlas.band_indices[b0.offset as usize] >= first_curves);
        let v0 = atlas.bands[meta_bold.v_band_offset as usize];
        assert!(atlas.band_indices[v0.offset as usize] >= first_curves);
        assert!(atlas.dirty);

        // Cache hit returns identical index and does not grow buffers.
        let curves_before = atlas.curves.len();
        assert_eq!(atlas.ensure_glyph(reg.0, gid_a, &host), Some(idx_reg));
        assert_eq!(atlas.curves.len(), curves_before);

        // HostGlyphResolver delegates cleanly
        let mut resolver = HostGlyphResolver {
            atlas: &mut atlas,
            host: &host,
        };
        assert_eq!(resolver.font_upem(reg.0), Some(1000.0));
        assert_eq!(resolver.glyph_meta(reg.0, gid_a), Some(idx_reg));
        assert_eq!(resolver.font_upem(99), None);
        assert_eq!(resolver.glyph_meta(99, gid_a), None);

        // Whitespace glyph caches None.
        assert_eq!(atlas.ensure_glyph(reg.0, gid_space, &host), None);
        assert_eq!(atlas.ensure_glyph(reg.0, gid_space, &host), None);
        let _ = FontId(0);
    }

    #[test]
    fn quad_pen_rejects_nan_and_inf_coordinates() {
        let mut pen = QuadPen::new();
        pen.move_to(0.0, 0.0);
        pen.curve_to(f32::NAN, 100.0, 200.0, 100.0, 300.0, 0.0);
        pen.quad_to(50.0, f32::INFINITY, 100.0, 0.0);
        pen.line_to(f32::NEG_INFINITY, 10.0);
        pen.close();
        assert!(pen.curves.is_empty(), "expected 0 curves on non-finite input, got {}", pen.curves.len());

        let mut bad_start = QuadPen::new();
        bad_start.move_to(f32::NAN, 0.0);
        bad_start.line_to(10.0, 10.0);
        bad_start.close();
        assert!(bad_start.curves.is_empty());
    }
}
