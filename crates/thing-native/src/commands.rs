//! Pure-Rust lowering of `thing_core::render::RenderCommand` into ordered GPU batches,
//! clip chains, ear-clipped polygons, capsule polylines, and cached PNG/data-URI images.
//!
//! Zero `wgpu` or `winit` handle is required here so unit tests verify all 9 render commands
//! headlessly.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{BufReader, Cursor};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use thing_contract::{NodeId, Rgba};
use thing_core::layout::{Rect, Run, TextLayout, TextRequest};
use thing_core::render::RenderCommand;
use thing_core::theme::{Theme, fallback as fallback_color};

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq)]
pub struct ClipEntry {
    pub rect: [f32; 4],
    pub radius: f32,
    pub parent: i32,
    pub _pad0: u32,
    pub _pad1: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq)]
pub struct ShapeInstance {
    pub rect: [f32; 4],
    pub color: [f32; 4],
    pub param0: f32,
    pub param1: f32,
    pub kind: u32,
    pub clip_idx: i32,
}

pub const SHAPE_FILL_RECT: u32 = 0;
pub const SHAPE_STROKE_RECT: u32 = 1;
pub const SHAPE_CAPSULE: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq)]
pub struct GlyphInstance {
    pub origin_dev: [f32; 2],
    pub scale_dev: f32,
    pub meta_idx: u32,
    pub color: [f32; 4],
    pub clip_idx: i32,
    pub _pad: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq)]
pub struct PolyVertex {
    pub pos_dev: [f32; 2],
    pub color: [f32; 4],
    pub clip_idx: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq)]
pub struct ImageInstance {
    pub rect: [f32; 4],
    pub clip_idx: i32,
    pub _pad: [u32; 3],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DrawBatchKind {
    Shapes(Range<u32>),
    Glyphs(Range<u32>),
    Polys(Range<u32>),
    Images { range: Range<u32>, tex_id: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawBatch {
    pub scissor: [u32; 4],
    pub kind: DrawBatchKind,
}

pub const MAX_IMAGE_DIM: u32 = 4096;
pub const MAX_IMAGE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_IMAGE_CACHE_BYTES: usize = 128 * 1024 * 1024;
const MAX_NEGATIVE_CACHE_ENTRIES: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

struct CachedImage {
    id: u32,
    image: Arc<DecodedImage>,
    last_used: u64,
}

pub struct ImageCache {
    next_id: u32,
    tick: u64,
    asset_dir: Option<PathBuf>,
    max_bytes: usize,
    total_bytes: usize,
    positive: HashMap<String, CachedImage>,
    id_to_uri: HashMap<u32, String>,
    negative: VecDeque<String>,
    evicted_ids: Vec<u32>,
}

impl Default for ImageCache {
    fn default() -> Self {
        Self::new(None)
    }
}

impl ImageCache {
    pub fn new(asset_dir: Option<PathBuf>) -> Self {
        Self::with_limits(asset_dir, MAX_IMAGE_CACHE_BYTES)
    }

    pub fn with_limits(asset_dir: Option<PathBuf>, max_bytes: usize) -> Self {
        Self {
            next_id: 0,
            tick: 0,
            asset_dir,
            max_bytes,
            total_bytes: 0,
            positive: HashMap::new(),
            id_to_uri: HashMap::new(),
            negative: VecDeque::new(),
            evicted_ids: Vec::new(),
        }
    }

    pub fn set_asset_dir(&mut self, asset_dir: Option<PathBuf>) {
        if self.asset_dir != asset_dir {
            self.asset_dir = asset_dir;
            self.negative.clear();
        }
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn get_by_id(&self, tex_id: u32) -> Option<Arc<DecodedImage>> {
        let uri = self.id_to_uri.get(&tex_id)?;
        self.positive.get(uri).map(|entry| entry.image.clone())
    }

    pub fn take_evicted(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.evicted_ids)
    }

    fn evict_if_needed(&mut self, incoming_bytes: usize) {
        while self.total_bytes.saturating_add(incoming_bytes) > self.max_bytes {
            let Some(oldest_uri) = self
                .positive
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(removed) = self.positive.remove(&oldest_uri) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.image.rgba.len());
                self.id_to_uri.remove(&removed.id);
                self.evicted_ids.push(removed.id);
            }
        }
    }

    pub fn resolve(&mut self, uri: &str) -> Option<(u32, Arc<DecodedImage>)> {
        self.tick = self.tick.wrapping_add(1);
        if let Some(entry) = self.positive.get_mut(uri) {
            entry.last_used = self.tick;
            return Some((entry.id, entry.image.clone()));
        }
        if self.negative.iter().any(|bad| bad == uri) {
            return None;
        }
        let Some(img) = load_image_uri_with_asset_dir(uri, self.asset_dir.as_deref()) else {
            if self.negative.len() >= MAX_NEGATIVE_CACHE_ENTRIES {
                self.negative.pop_front();
            }
            self.negative.push_back(uri.to_owned());
            return None;
        };
        let img_bytes = img.rgba.len();
        if img_bytes > self.max_bytes {
            return None;
        }
        self.evict_if_needed(img_bytes);
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let arc = Arc::new(img);
        self.total_bytes = self.total_bytes.saturating_add(img_bytes);
        self.id_to_uri.insert(id, uri.to_owned());
        self.positive.insert(
            uri.to_owned(),
            CachedImage {
                id,
                image: arc.clone(),
                last_used: self.tick,
            },
        );
        Some((id, arc))
    }

    pub fn insert_decoded(&mut self, uri: &str, image: DecodedImage) -> u32 {
        self.tick = self.tick.wrapping_add(1);
        if let Some(entry) = self.positive.get_mut(uri) {
            entry.last_used = self.tick;
            return entry.id;
        }
        self.negative.retain(|bad| bad != uri);
        let img_bytes = image.rgba.len();
        if img_bytes <= self.max_bytes {
            self.evict_if_needed(img_bytes);
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let arc = Arc::new(image);
        self.total_bytes = self.total_bytes.saturating_add(img_bytes);
        self.id_to_uri.insert(id, uri.to_owned());
        self.positive.insert(
            uri.to_owned(),
            CachedImage {
                id,
                image: arc,
                last_used: self.tick,
            },
        );
        id
    }
}

pub fn decode_base64(input: &str) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }

    let cleaned: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if cleaned.len() % 4 != 0 {
        return None;
    }
    if cleaned.is_empty() {
        return Some(Vec::new());
    }

    let mut out = Vec::with_capacity((cleaned.len() / 4) * 3);
    for (idx, chunk) in cleaned.chunks_exact(4).enumerate() {
        let is_last = idx + 1 == cleaned.len() / 4;
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        let pad_c = chunk[2] == b'=';
        let pad_d = chunk[3] == b'=';
        if (pad_c || pad_d) && !is_last {
            return None;
        }
        if pad_c && !pad_d {
            return None;
        }
        let c = if pad_c { 0 } else { val(chunk[2])? };
        let d = if pad_d { 0 } else { val(chunk[3])? };
        let triple =
            (u32::from(a) << 18) | (u32::from(b) << 12) | (u32::from(c) << 6) | u32::from(d);
        out.push((triple >> 16) as u8);
        if !pad_c {
            out.push((triple >> 8) as u8);
        }
        if !pad_d {
            out.push(triple as u8);
        }
    }
    Some(out)
}

pub fn decode_png_rgba(bytes: &[u8]) -> Option<DecodedImage> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let header = reader.info();
    if header.width == 0
        || header.height == 0
        || header.width > MAX_IMAGE_DIM
        || header.height > MAX_IMAGE_DIM
    {
        return None;
    }
    let rgba_bytes = u64::from(header.width)
        .checked_mul(u64::from(header.height))?
        .checked_mul(4)?;
    if rgba_bytes > MAX_IMAGE_BYTES as u64 {
        return None;
    }
    let buf_size = reader.output_buffer_size()?;
    if buf_size > MAX_IMAGE_BYTES {
        return None;
    }
    let mut buf = vec![0u8; buf_size];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.width == 0
        || info.height == 0
        || info.width > MAX_IMAGE_DIM
        || info.height > MAX_IMAGE_DIM
    {
        return None;
    }
    let raw = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => raw.to_vec(),
        png::ColorType::Rgb => raw
            .chunks_exact(3)
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => raw
            .chunks_exact(2)
            .flat_map(|c| [c[0], c[0], c[0], c[1]])
            .collect(),
        png::ColorType::Grayscale => raw.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    if rgba.len() > MAX_IMAGE_BYTES {
        return None;
    }
    Some(DecodedImage {
        width: info.width,
        height: info.height,
        rgba,
    })
}

fn parse_local_file_uri(uri: &str) -> Option<&str> {
    let raw = if let Some(rest) = uri.strip_prefix("file://") {
        let path_part = if rest.starts_with("localhost/") {
            &rest["localhost".len()..]
        } else if rest.starts_with('/') {
            rest
        } else {
            return None;
        };
        #[cfg(windows)]
        let path_part = {
            let bytes = path_part.as_bytes();
            if bytes.len() >= 3
                && bytes[0] == b'/'
                && bytes[1].is_ascii_alphabetic()
                && bytes[2] == b':'
            {
                &path_part[1..]
            } else {
                path_part
            }
        };
        path_part
    } else if uri.contains("://") || uri.contains(':') && !Path::new(uri).is_absolute() {
        return None;
    } else {
        uri
    };
    if raw.is_empty() {
        return None;
    }
    Some(raw)
}

pub fn load_image_uri(uri: &str) -> Option<DecodedImage> {
    load_image_uri_with_asset_dir(uri, None)
}

pub fn load_image_uri_with_asset_dir(uri: &str, asset_dir: Option<&Path>) -> Option<DecodedImage> {
    if let Some(rest) = uri.strip_prefix("data:") {
        let (meta, payload) = rest.split_once(',')?;
        let meta_lower = meta.to_ascii_lowercase();
        if !meta_lower.starts_with("image/png") || !meta_lower.ends_with(";base64") {
            return None;
        }
        // Encoded PNG payload larger than 2 * MAX_IMAGE_BYTES cannot produce a valid <=64 MiB RGBA image.
        if payload.len() > MAX_IMAGE_BYTES * 2 {
            return None;
        }
        let bytes = decode_base64(payload)?;
        return decode_png_rgba(&bytes);
    }

    let root = asset_dir?;
    let path_str = parse_local_file_uri(uri)?;
    let canon_root = std::fs::canonicalize(root).ok()?;
    let raw_path = Path::new(path_str);
    let candidate = if raw_path.is_absolute() {
        raw_path.to_path_buf()
    } else {
        canon_root.join(raw_path)
    };
    let canon_path = std::fs::canonicalize(&candidate).ok()?;
    if !canon_path.starts_with(&canon_root) || !canon_path.is_file() {
        return None;
    }
    let file = File::open(&canon_path).ok()?;
    let len = file.metadata().ok()?.len();
    if len > MAX_IMAGE_BYTES as u64 {
        return None;
    }
    let mut reader = BufReader::new(file);
    let mut bytes = Vec::with_capacity(len as usize);
    std::io::Read::read_to_end(&mut reader, &mut bytes).ok()?;
    decode_png_rgba(&bytes)
}

pub fn rgba_to_f32(c: &Rgba) -> [f32; 4] {
    [
        f32::from(c.r) / 255.0,
        f32::from(c.g) / 255.0,
        f32::from(c.b) / 255.0,
        f32::from(c.a) / 255.0,
    ]
}

pub fn ear_clip_triangulate(pts: &[(f32, f32)], scale: f32) -> Vec<[f32; 2]> {
    if !scale.is_finite() || scale <= 0.0 {
        return Vec::new();
    }
    let mut poly: Vec<[f32; 2]> = Vec::with_capacity(pts.len());
    for &(x, y) in pts {
        if !x.is_finite() || !y.is_finite() {
            return Vec::new();
        }
        let p = [x * scale, y * scale];
        if !p[0].is_finite() || !p[1].is_finite() {
            return Vec::new();
        }
        if poly
            .last()
            .is_none_or(|prev| (prev[0] - p[0]).abs() > 1e-4 || (prev[1] - p[1]).abs() > 1e-4)
        {
            poly.push(p);
        }
    }
    if poly.len() >= 2 {
        let first = poly[0];
        let last = poly[poly.len() - 1];
        if (first[0] - last[0]).abs() <= 1e-4 && (first[1] - last[1]).abs() <= 1e-4 {
            poly.pop();
        }
    }
    if poly.len() < 3 {
        return Vec::new();
    }

    let mut area2 = 0.0f32;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        area2 += a[0] * b[1] - b[0] * a[1];
    }
    if !area2.is_finite() || area2.abs() <= 1e-4 {
        return Vec::new();
    }
    if area2 < 0.0 {
        poly.reverse();
    }

    fn same_pt(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() <= 1e-4 && (a[1] - b[1]).abs() <= 1e-4
    }

    fn cross(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    }

    fn point_in_tri(p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> bool {
        let c1 = cross(a, b, p);
        let c2 = cross(b, c, p);
        let c3 = cross(c, a, p);
        c1 >= -1e-5 && c2 >= -1e-5 && c3 >= -1e-5
    }

    fn segments_properly_intersect(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> bool {
        if same_pt(a, c) || same_pt(a, d) || same_pt(b, c) || same_pt(b, d) {
            return false;
        }
        let d1 = cross(a, b, c);
        let d2 = cross(a, b, d);
        let d3 = cross(c, d, a);
        let d4 = cross(c, d, b);
        ((d1 > 1e-5 && d2 < -1e-5) || (d1 < -1e-5 && d2 > 1e-5))
            && ((d3 > 1e-5 && d4 < -1e-5) || (d3 < -1e-5 && d4 > 1e-5))
    }

    // Refuse self-intersecting polygons (e.g. asymmetric bowties) so they never fan outside.
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        for j in (i + 2)..poly.len() {
            if i == 0 && j + 1 == poly.len() {
                continue;
            }
            let c = poly[j];
            let d = poly[(j + 1) % poly.len()];
            if segments_properly_intersect(a, b, c, d) {
                return Vec::new();
            }
        }
    }

    let mut out = Vec::with_capacity((poly.len() - 2) * 3);
    let mut idx: Vec<usize> = (0..poly.len()).collect();
    let mut guard = poly.len() * poly.len();
    let mut no_progress = 0usize;
    let mut i = 0usize;
    while idx.len() > 3 && guard > 0 {
        guard -= 1;
        let n = idx.len();
        let prev = idx[(i + n - 1) % n];
        let curr = idx[i % n];
        let next = idx[(i + 1) % n];
        let a = poly[prev];
        let b = poly[curr];
        let c = poly[next];
        let cr = cross(a, b, c);
        if cr > 1e-5 {
            let mut valid = true;
            for &other in &idx {
                if other != prev && other != curr && other != next {
                    let p = poly[other];
                    if !same_pt(p, a) && !same_pt(p, b) && !same_pt(p, c) && point_in_tri(p, a, b, c) {
                        valid = false;
                        break;
                    }
                }
            }
            if valid {
                for e in 0..n {
                    let u = poly[idx[e]];
                    let v = poly[idx[(e + 1) % n]];
                    if segments_properly_intersect(a, c, u, v) {
                        valid = false;
                        break;
                    }
                }
            }
            if valid {
                out.push(a);
                out.push(b);
                out.push(c);
                idx.remove(i % n);
                no_progress = 0;
                if i >= idx.len() {
                    i = 0;
                }
                continue;
            }
        } else if no_progress >= n && cr.abs() <= 1e-5 {
            // Remove zero-area collinear/foldback spike vertex without emitting degenerate tris.
            idx.remove(i % n);
            no_progress = 0;
            if i >= idx.len() {
                i = 0;
            }
            continue;
        }
        no_progress += 1;
        if no_progress >= n * 2 {
            break;
        }
        i = (i + 1) % n;
    }
    if idx.len() == 3 && cross(poly[idx[0]], poly[idx[1]], poly[idx[2]]).abs() > 1e-5 {
        out.push(poly[idx[0]]);
        out.push(poly[idx[1]]);
        out.push(poly[idx[2]]);
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct EmbedEvent {
    pub rect: Rect,
    pub slot_kind: String,
    pub slot_id: String,
}

#[derive(Default)]
pub struct LoweredScene {
    pub clips: Vec<ClipEntry>,
    pub shapes: Vec<ShapeInstance>,
    pub glyphs: Vec<GlyphInstance>,
    pub poly_verts: Vec<PolyVertex>,
    pub images: Vec<ImageInstance>,
    pub batches: Vec<DrawBatch>,
}

impl LoweredScene {
    pub fn clear(&mut self) {
        self.clips.clear();
        self.shapes.clear();
        self.glyphs.clear();
        self.poly_verts.clear();
        self.images.clear();
        self.batches.clear();
    }
}

pub trait GlyphResolver {
    fn font_upem(&mut self, font_id: u32) -> Option<f32>;
    fn glyph_meta(&mut self, font_id: u32, glyph_id: u32) -> Option<u32>;
}

pub struct LoweringColors {
    pub placeholder: [f32; 4],
    pub error: [f32; 4],
}

impl LoweringColors {
    pub fn from_theme(theme: &Theme) -> Self {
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

fn push_shape(
    scene: &mut LoweredScene,
    scissor: [u32; 4],
    inst: ShapeInstance,
) {
    if scissor[2] == 0 || scissor[3] == 0 {
        return;
    }
    let idx = scene.shapes.len() as u32;
    scene.shapes.push(inst);
    if let Some(last) = scene.batches.last_mut() {
        if last.scissor == scissor {
            if let DrawBatchKind::Shapes(r) = &mut last.kind {
                r.end = idx + 1;
                return;
            }
        }
    }
    scene.batches.push(DrawBatch {
        scissor,
        kind: DrawBatchKind::Shapes(idx..(idx + 1)),
    });
}

fn rect_is_valid(r: &Rect) -> bool {
    r.x.is_finite()
        && r.y.is_finite()
        && r.w.is_finite()
        && r.h.is_finite()
        && r.w > 0.0
        && r.h > 0.0
}

fn push_placeholder(
    scene: &mut LoweredScene,
    scissor: [u32; 4],
    cur_clip: i32,
    rect: Rect,
    dpr: f32,
    colors: &LoweringColors,
) {
    if !rect_is_valid(&rect) {
        return;
    }
    let dev_rect = [rect.x * dpr, rect.y * dpr, rect.w * dpr, rect.h * dpr];
    push_shape(
        scene,
        scissor,
        ShapeInstance {
            rect: dev_rect,
            color: colors.placeholder,
            param0: 0.0,
            param1: 0.0,
            kind: SHAPE_FILL_RECT,
            clip_idx: cur_clip,
        },
    );
    push_shape(
        scene,
        scissor,
        ShapeInstance {
            rect: dev_rect,
            color: colors.error,
            param0: 0.0,
            param1: 1.0 * dpr,
            kind: SHAPE_STROKE_RECT,
            clip_idx: cur_clip,
        },
    );
}

pub fn lower_commands(
    scene: &mut LoweredScene,
    commands: &[RenderCommand],
    width_px: u32,
    height_px: u32,
    dpr: f32,
    colors: &LoweringColors,
    images: &mut ImageCache,
    glyphs: &mut dyn GlyphResolver,
    mut on_embed: Option<&mut dyn FnMut(EmbedEvent)>,
) {
    scene.clear();
    if !dpr.is_finite() || dpr <= 0.0 {
        return;
    }

    let mut clip_stack: Vec<(i32, [f32; 4])> = Vec::new();
    let full_aabb = [0.0f32, 0.0f32, width_px as f32, height_px as f32];

    let current_scissor = |stack: &[(i32, [f32; 4])]| -> [u32; 4] {
        let b = stack.last().map_or(full_aabb, |&(_, aabb)| aabb);
        let x0 = (b[0].floor().max(0.0) as u32).min(width_px);
        let y0 = (b[1].floor().max(0.0) as u32).min(height_px);
        let x1 = (b[2].ceil().max(0.0) as u32).min(width_px);
        let y1 = (b[3].ceil().max(0.0) as u32).min(height_px);
        [x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)]
    };

    for cmd in commands {
        let cur_clip = clip_stack.last().map_or(-1, |&(id, _)| id);
        let scissor = current_scissor(&clip_stack);
        match cmd {
            RenderCommand::ClipPush { rect, radius } => {
                if !rect_is_valid(rect) || !radius.is_finite() {
                    let id = scene.clips.len() as i32;
                    scene.clips.push(ClipEntry {
                        rect: [0.0, 0.0, 0.0, 0.0],
                        radius: 0.0,
                        parent: cur_clip,
                        _pad0: 0,
                        _pad1: 0,
                    });
                    clip_stack.push((id, [0.0, 0.0, 0.0, 0.0]));
                    continue;
                }
                let rx = rect.x * dpr;
                let ry = rect.y * dpr;
                let rw = rect.w * dpr;
                let rh = rect.h * dpr;
                let prev = clip_stack.last().map_or(full_aabb, |&(_, a)| a);
                let next_aabb = [
                    prev[0].max(rx),
                    prev[1].max(ry),
                    prev[2].min(rx + rw),
                    prev[3].min(ry + rh),
                ];
                let id = scene.clips.len() as i32;
                scene.clips.push(ClipEntry {
                    rect: [rx, ry, rw, rh],
                    radius: radius.max(0.0) * dpr,
                    parent: cur_clip,
                    _pad0: 0,
                    _pad1: 0,
                });
                clip_stack.push((id, next_aabb));
            }
            RenderCommand::ClipPop => {
                if clip_stack.pop().is_none() {
                    log::debug!("ignoring unbalanced ClipPop in render command stream");
                }
            }
            RenderCommand::FillRect { rect, radius, color } => {
                if !rect_is_valid(rect) || !radius.is_finite() {
                    continue;
                }
                push_shape(
                    scene,
                    scissor,
                    ShapeInstance {
                        rect: [rect.x * dpr, rect.y * dpr, rect.w * dpr, rect.h * dpr],
                        color: rgba_to_f32(color),
                        param0: radius.max(0.0) * dpr,
                        param1: 0.0,
                        kind: SHAPE_FILL_RECT,
                        clip_idx: cur_clip,
                    },
                );
            }
            RenderCommand::StrokeRect {
                rect,
                radius,
                width,
                color,
            } => {
                if !rect_is_valid(rect) || !radius.is_finite() || !width.is_finite() || *width <= 0.0 {
                    continue;
                }
                push_shape(
                    scene,
                    scissor,
                    ShapeInstance {
                        rect: [rect.x * dpr, rect.y * dpr, rect.w * dpr, rect.h * dpr],
                        color: rgba_to_f32(color),
                        param0: radius.max(0.0) * dpr,
                        param1: width * dpr,
                        kind: SHAPE_STROKE_RECT,
                        clip_idx: cur_clip,
                    },
                );
            }
            RenderCommand::Polyline {
                points,
                width,
                color,
            } => {
                if !width.is_finite() || *width <= 0.0 || points.len() < 2 {
                    continue;
                }
                let col = rgba_to_f32(color);
                let half_w = (width * dpr) * 0.5;
                for pair in points.windows(2) {
                    if !pair[0].0.is_finite()
                        || !pair[0].1.is_finite()
                        || !pair[1].0.is_finite()
                        || !pair[1].1.is_finite()
                    {
                        continue;
                    }
                    push_shape(
                        scene,
                        scissor,
                        ShapeInstance {
                            rect: [
                                pair[0].0 * dpr,
                                pair[0].1 * dpr,
                                pair[1].0 * dpr,
                                pair[1].1 * dpr,
                            ],
                            color: col,
                            param0: half_w,
                            param1: 0.0,
                            kind: SHAPE_CAPSULE,
                            clip_idx: cur_clip,
                        },
                    );
                }
            }
            RenderCommand::Polygon { points, color } => {
                if scissor[2] == 0 || scissor[3] == 0 {
                    continue;
                }
                let tris = ear_clip_triangulate(points, dpr);
                if tris.is_empty() {
                    continue;
                }
                let col = rgba_to_f32(color);
                let start = scene.poly_verts.len() as u32;
                for p in tris {
                    scene.poly_verts.push(PolyVertex {
                        pos_dev: p,
                        color: col,
                        clip_idx: cur_clip,
                    });
                }
                let end = scene.poly_verts.len() as u32;
                if let Some(last) = scene.batches.last_mut() {
                    if last.scissor == scissor {
                        if let DrawBatchKind::Polys(r) = &mut last.kind {
                            r.end = end;
                            continue;
                        }
                    }
                }
                scene.batches.push(DrawBatch {
                    scissor,
                    kind: DrawBatchKind::Polys(start..end),
                });
            }
            RenderCommand::Text { origin, run, color } => {
                if scissor[2] == 0
                    || scissor[3] == 0
                    || !origin.0.is_finite()
                    || !origin.1.is_finite()
                {
                    continue;
                }
                let Run::Glyphs {
                    font,
                    size,
                    glyphs: run_glyphs,
                } = run
                else {
                    log::debug!("ignoring Run::Cells text run in Pixels GPU host");
                    continue;
                };
                if !size.is_finite() || *size <= 0.0 {
                    continue;
                }
                let Some(upem) = glyphs.font_upem(font.0) else {
                    continue;
                };
                if upem <= 0.0 {
                    continue;
                }
                let scale_dev = (size * dpr) / upem;
                let col = rgba_to_f32(color);
                let start = scene.glyphs.len() as u32;
                for g in run_glyphs {
                    if !g.x.is_finite() || !g.y.is_finite() {
                        continue;
                    }
                    if let Some(meta_idx) = glyphs.glyph_meta(font.0, g.id) {
                        scene.glyphs.push(GlyphInstance {
                            origin_dev: [(origin.0 + g.x) * dpr, (origin.1 + g.y) * dpr],
                            scale_dev,
                            meta_idx,
                            color: col,
                            clip_idx: cur_clip,
                            _pad: [0; 3],
                        });
                    }
                }
                let end = scene.glyphs.len() as u32;
                if end > start {
                    if let Some(last) = scene.batches.last_mut() {
                        if last.scissor == scissor {
                            if let DrawBatchKind::Glyphs(r) = &mut last.kind {
                                r.end = end;
                                continue;
                            }
                        }
                    }
                    scene.batches.push(DrawBatch {
                        scissor,
                        kind: DrawBatchKind::Glyphs(start..end),
                    });
                }
            }
            RenderCommand::Image { rect, uri, alt: _ } => {
                if scissor[2] == 0 || scissor[3] == 0 || !rect_is_valid(rect) {
                    continue;
                }
                let Some((tex_id, _)) = images.resolve(uri) else {
                    push_placeholder(scene, scissor, cur_clip, *rect, dpr, colors);
                    continue;
                };
                let idx = scene.images.len() as u32;
                scene.images.push(ImageInstance {
                    rect: [rect.x * dpr, rect.y * dpr, rect.w * dpr, rect.h * dpr],
                    clip_idx: cur_clip,
                    _pad: [0; 3],
                });
                if let Some(last) = scene.batches.last_mut() {
                    if last.scissor == scissor {
                        if let DrawBatchKind::Images {
                            range,
                            tex_id: prev_id,
                        } = &mut last.kind
                        {
                            if *prev_id == tex_id {
                                range.end = idx + 1;
                                continue;
                            }
                        }
                    }
                }
                scene.batches.push(DrawBatch {
                    scissor,
                    kind: DrawBatchKind::Images {
                        range: idx..(idx + 1),
                        tex_id,
                    },
                });
            }
            RenderCommand::Embed {
                rect,
                slot_kind,
                slot_id,
            } => {
                if let Some(hook) = on_embed.as_deref_mut() {
                    hook(EmbedEvent {
                        rect: *rect,
                        slot_kind: slot_kind.clone(),
                        slot_id: slot_id.clone(),
                    });
                }
                push_placeholder(scene, scissor, cur_clip, *rect, dpr, colors);
            }
        }
    }
}

pub const CONFIRM_BAR_HEIGHT: f32 = 36.0;

pub fn confirm_bar_contains(pos_logical: (f32, f32), viewport_logical: (f32, f32)) -> bool {
    if viewport_logical.0 <= 0.0 || viewport_logical.1 <= 0.0 {
        return false;
    }
    let bar_h = CONFIRM_BAR_HEIGHT.min(viewport_logical.1);
    let y0 = (viewport_logical.1 - bar_h).max(0.0);
    pos_logical.0 >= 0.0
        && pos_logical.0 < viewport_logical.0
        && pos_logical.1 >= y0
        && pos_logical.1 < viewport_logical.1
}

/// Build minimal bottom-edge confirmation bar commands when `core.confirming().is_some()`.
pub fn confirm_bar_commands(
    viewport_w: f32,
    viewport_h: f32,
    prompt: &str,
    theme: &Theme,
    mut measure_text: impl FnMut(&TextRequest, f32) -> TextLayout,
) -> Vec<RenderCommand> {
    if viewport_w <= 0.0 || viewport_h <= 0.0 {
        return Vec::new();
    }
    let bar_h = CONFIRM_BAR_HEIGHT.min(viewport_h);
    let y = (viewport_h - bar_h).max(0.0);
    let rect = Rect {
        x: 0.0,
        y,
        w: viewport_w,
        h: bar_h,
    };
    let fill = theme
        .color("thing.control.fill")
        .unwrap_or_else(fallback_color);
    let border = theme.color("thing.focus").unwrap_or_else(fallback_color);
    let text_color = theme
        .text
        .get("thing.text")
        .map(|s| s.color.clone())
        .unwrap_or_else(fallback_color);

    let mut out = vec![
        RenderCommand::ClipPush { rect, radius: 0.0 },
        RenderCommand::FillRect {
            rect,
            radius: 0.0,
            color: fill,
        },
        RenderCommand::StrokeRect {
            rect,
            radius: 0.0,
            width: 1.5,
            color: border,
        },
    ];

    let label = format!("Confirm: {prompt}   [Enter] Accept   [Esc] Cancel");
    let node = NodeId::new("__thing_native_confirm_bar");
    let req = TextRequest {
        node: &node,
        text: &label,
        style_token: "thing.text",
        wrap: false,
        max_lines: Some(1),
        geometry: false,
    };
    let layout: TextLayout = measure_text(&req, (viewport_w - 24.0).max(1.0));
    if let Some(line) = layout.lines.into_iter().next() {
        let ty = y + ((bar_h - line.height) * 0.5).max(4.0);
        out.push(RenderCommand::Text {
            origin: (12.0, ty),
            run: line.run,
            color: text_color,
        });
    }
    out.push(RenderCommand::ClipPop);
    out
}

pub const WIDGET_CHROME_TOP: f32 = 18.0;
pub const WIDGET_CHROME_RIGHT: f32 = 18.0;
pub const WIDGET_CHROME_HEIGHT: f32 = 22.0;
pub const WIDGET_CHROME_PIN_W: f32 = 34.0;
pub const WIDGET_CHROME_ICON_W: f32 = 24.0;
pub const WIDGET_CHROME_GAP: f32 = 4.0;
pub const WIDGET_CHROME_RADIUS: f32 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidgetControl {
    Pin,
    Minimize,
    Maximize,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct WidgetChromeState {
    pub pinned: bool,
    pub maximized: bool,
    pub hovered: Option<WidgetControl>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WidgetControlButton {
    pub control: WidgetControl,
    pub rect: Rect,
}

pub fn widget_chrome_buttons(
    viewport_w: f32,
    viewport_h: f32,
) -> Option<[WidgetControlButton; 4]> {
    let total_w = WIDGET_CHROME_PIN_W
        + WIDGET_CHROME_ICON_W * 3.0
        + WIDGET_CHROME_GAP * 3.0;
    if !viewport_w.is_finite()
        || !viewport_h.is_finite()
        || viewport_w < total_w + WIDGET_CHROME_RIGHT + 12.0
        || viewport_h < WIDGET_CHROME_TOP + WIDGET_CHROME_HEIGHT + 12.0
    {
        return None;
    }
    let x0 = viewport_w - WIDGET_CHROME_RIGHT - total_w;
    let y = WIDGET_CHROME_TOP;
    let h = WIDGET_CHROME_HEIGHT;
    let x1 = x0 + WIDGET_CHROME_PIN_W + WIDGET_CHROME_GAP;
    let x2 = x1 + WIDGET_CHROME_ICON_W + WIDGET_CHROME_GAP;
    let x3 = x2 + WIDGET_CHROME_ICON_W + WIDGET_CHROME_GAP;
    Some([
        WidgetControlButton {
            control: WidgetControl::Pin,
            rect: Rect {
                x: x0,
                y,
                w: WIDGET_CHROME_PIN_W,
                h,
            },
        },
        WidgetControlButton {
            control: WidgetControl::Minimize,
            rect: Rect {
                x: x1,
                y,
                w: WIDGET_CHROME_ICON_W,
                h,
            },
        },
        WidgetControlButton {
            control: WidgetControl::Maximize,
            rect: Rect {
                x: x2,
                y,
                w: WIDGET_CHROME_ICON_W,
                h,
            },
        },
        WidgetControlButton {
            control: WidgetControl::Close,
            rect: Rect {
                x: x3,
                y,
                w: WIDGET_CHROME_ICON_W,
                h,
            },
        },
    ])
}

pub fn widget_chrome_hit_test(
    pos_logical: (f32, f32),
    viewport_logical: (f32, f32),
) -> Option<WidgetControl> {
    let buttons = widget_chrome_buttons(viewport_logical.0, viewport_logical.1)?;
    for btn in buttons {
        let r = btn.rect;
        if pos_logical.0 >= r.x
            && pos_logical.0 < r.x + r.w
            && pos_logical.1 >= r.y
            && pos_logical.1 < r.y + r.h
        {
            return Some(btn.control);
        }
    }
    None
}

/// Build sleek top-right rounded pill window controls (`[Pin] [−] [□] [×]`) for `--widget` mode.
pub fn widget_chrome_commands(
    viewport_w: f32,
    viewport_h: f32,
    state: WidgetChromeState,
    theme: &Theme,
    mut measure_text: impl FnMut(&TextRequest, f32) -> TextLayout,
) -> Vec<RenderCommand> {
    let Some(buttons) = widget_chrome_buttons(viewport_w, viewport_h) else {
        return Vec::new();
    };
    let mut base_fill = theme.color("thing.control.fill").unwrap_or(Rgba {
        r: 22,
        g: 25,
        b: 40,
        a: 225,
    });
    base_fill.a = base_fill.a.min(225);
    let hover_fill = Rgba {
        r: base_fill.r.saturating_add(24),
        g: base_fill.g.saturating_add(26),
        b: base_fill.b.saturating_add(34),
        a: 245,
    };
    let close_hover_fill = Rgba {
        r: 196,
        g: 58,
        b: 68,
        a: 245,
    };
    let accent_fill = theme
        .color("thing.control.accent")
        .unwrap_or(Rgba {
            r: 86,
            g: 132,
            b: 224,
            a: 245,
        });
    let base_border = theme
        .color("thing.control.border")
        .unwrap_or_else(fallback_color);
    let focus_border = theme.color("thing.focus").unwrap_or_else(fallback_color);
    let base_fg = theme
        .text
        .get("thing.text")
        .map(|s| s.color.clone())
        .unwrap_or_else(fallback_color);
    let bright_fg = Rgba {
        r: 245,
        g: 247,
        b: 255,
        a: 255,
    };

    let mut out = Vec::new();
    for btn in buttons {
        let hovered = state.hovered == Some(btn.control);
        let pinned_btn = btn.control == WidgetControl::Pin && state.pinned;
        let fill = match btn.control {
            WidgetControl::Close if hovered => close_hover_fill.clone(),
            WidgetControl::Pin if pinned_btn => accent_fill.clone(),
            _ if hovered => hover_fill.clone(),
            _ => base_fill.clone(),
        };
        let border = if hovered || pinned_btn {
            focus_border.clone()
        } else {
            base_border.clone()
        };
        let fg = if pinned_btn || (btn.control == WidgetControl::Close && hovered) {
            bright_fg.clone()
        } else {
            base_fg.clone()
        };

        out.push(RenderCommand::ClipPush {
            rect: btn.rect,
            radius: WIDGET_CHROME_RADIUS,
        });
        out.push(RenderCommand::FillRect {
            rect: btn.rect,
            radius: WIDGET_CHROME_RADIUS,
            color: fill,
        });
        out.push(RenderCommand::StrokeRect {
            rect: btn.rect,
            radius: WIDGET_CHROME_RADIUS,
            width: 1.0,
            color: border,
        });

        let cx = btn.rect.x + btn.rect.w * 0.5;
        let cy = btn.rect.y + btn.rect.h * 0.5;
        match btn.control {
            WidgetControl::Pin => {
                let node = NodeId::new("__thing_native_widget_pin");
                let req = TextRequest {
                    node: &node,
                    text: "Pin",
                    style_token: "thing.text",
                    wrap: false,
                    max_lines: Some(1),
                    geometry: true,
                };
                let layout = measure_text(&req, btn.rect.w);
                if let Some(line) = layout.lines.into_iter().next() {
                    let tw = line.stops.last().map(|s| s.x).unwrap_or(18.0);
                    let tx = btn.rect.x + ((btn.rect.w - tw) * 0.5).max(4.0);
                    let ty = btn.rect.y + ((btn.rect.h - line.height) * 0.5).max(0.0);
                    out.push(RenderCommand::Text {
                        origin: (tx, ty),
                        run: line.run,
                        color: fg,
                    });
                }
            }
            WidgetControl::Minimize => {
                out.push(RenderCommand::FillRect {
                    rect: Rect {
                        x: cx - 4.5,
                        y: cy - 0.75,
                        w: 9.0,
                        h: 1.5,
                    },
                    radius: 0.75,
                    color: fg,
                });
            }
            WidgetControl::Maximize => {
                if state.maximized {
                    out.push(RenderCommand::StrokeRect {
                        rect: Rect {
                            x: cx - 3.0,
                            y: cy - 4.5,
                            w: 7.0,
                            h: 7.0,
                        },
                        radius: 1.0,
                        width: 1.25,
                        color: fg.clone(),
                    });
                    out.push(RenderCommand::StrokeRect {
                        rect: Rect {
                            x: cx - 4.5,
                            y: cy - 2.5,
                            w: 7.0,
                            h: 7.0,
                        },
                        radius: 1.0,
                        width: 1.25,
                        color: fg,
                    });
                } else {
                    out.push(RenderCommand::StrokeRect {
                        rect: Rect {
                            x: cx - 4.5,
                            y: cy - 4.5,
                            w: 9.0,
                            h: 9.0,
                        },
                        radius: 1.0,
                        width: 1.5,
                        color: fg,
                    });
                }
            }
            WidgetControl::Close => {
                out.push(RenderCommand::Polyline {
                    points: vec![(cx - 4.0, cy - 4.0), (cx + 4.0, cy + 4.0)],
                    width: 1.5,
                    color: fg.clone(),
                });
                out.push(RenderCommand::Polyline {
                    points: vec![(cx + 4.0, cy - 4.0), (cx - 4.0, cy + 4.0)],
                    width: 1.5,
                    color: fg,
                });
            }
        }
        out.push(RenderCommand::ClipPop);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use thing_core::layout::{CellStyle, FontId, Glyph, Measure, Metrics};

    struct MockGlyphs;
    impl GlyphResolver for MockGlyphs {
        fn font_upem(&mut self, font_id: u32) -> Option<f32> {
            (font_id == 0).then_some(1000.0)
        }
        fn glyph_meta(&mut self, _font_id: u32, glyph_id: u32) -> Option<u32> {
            Some(glyph_id)
        }
    }

    fn tiny_png_data_uri() -> String {
        let mut buf = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut buf, 2, 2);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer
                .write_image_data(&[
                    255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
                ])
                .unwrap();
        }
        const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut b64 = String::new();
        for chunk in buf.chunks(3) {
            let b0 = chunk[0] as usize;
            let b1 = *chunk.get(1).unwrap_or(&0) as usize;
            let b2 = *chunk.get(2).unwrap_or(&0) as usize;
            let n = (b0 << 16) | (b1 << 8) | b2;
            b64.push(TBL[(n >> 18) & 63] as char);
            b64.push(TBL[(n >> 12) & 63] as char);
            b64.push(if chunk.len() > 1 { TBL[(n >> 6) & 63] as char } else { '=' });
            b64.push(if chunk.len() > 2 { TBL[n & 63] as char } else { '=' });
        }
        format!("data:image/png;base64,{b64}")
    }

    #[test]
    fn commands_lowering_and_clip_nesting() {
        let theme = Theme::std();
        let colors = LoweringColors::from_theme(&theme);
        let mut cache = ImageCache::default();
        let mut glyphs = MockGlyphs;
        let mut scene = LoweredScene::default();
        let mut embeds = Vec::new();
        let valid_uri = tiny_png_data_uri();

        let cmds = vec![
            RenderCommand::ClipPop, // unbalanced pop saturates cleanly
            RenderCommand::FillRect {
                rect: Rect { x: 10.0, y: 10.0, w: 100.0, h: 40.0 },
                radius: 6.0,
                color: Rgba { r: 20, g: 30, b: 40, a: 255 },
            },
            RenderCommand::ClipPush {
                rect: Rect { x: 10.0, y: 10.0, w: 80.0, h: 80.0 },
                radius: 8.0,
            },
            RenderCommand::ClipPush {
                rect: Rect { x: 30.0, y: 20.0, w: 100.0, h: 100.0 },
                radius: 4.0,
            },
            RenderCommand::StrokeRect {
                rect: Rect { x: 20.0, y: 20.0, w: 50.0, h: 30.0 },
                radius: 4.0,
                width: 2.0,
                color: Rgba { r: 255, g: 255, b: 255, a: 255 },
            },
            RenderCommand::Text {
                origin: (25.0, 35.0),
                run: Run::Glyphs {
                    font: FontId(0),
                    size: 16.0,
                    glyphs: vec![Glyph { id: 1, x: 0.0, y: 0.0 }, Glyph { id: 2, x: 8.0, y: 0.0 }],
                },
                color: Rgba { r: 255, g: 255, b: 255, a: 255 },
            },
            RenderCommand::Text {
                origin: (0.0, 0.0),
                run: Run::Cells {
                    text: thing_core::text::CellText::new("ignored"),
                    style: CellStyle::default(),
                },
                color: Rgba { r: 255, g: 255, b: 255, a: 255 },
            },
            RenderCommand::Polyline {
                points: vec![(0.0, 0.0), (10.0, 10.0), (20.0, 5.0)],
                width: 2.0,
                color: Rgba { r: 100, g: 200, b: 255, a: 255 },
            },
            RenderCommand::Polygon {
                points: vec![(0.0, 0.0), (30.0, 0.0), (30.0, 20.0), (15.0, 10.0), (0.0, 20.0)],
                color: Rgba { r: 80, g: 120, b: 255, a: 128 },
            },
            RenderCommand::Image {
                rect: Rect { x: 35.0, y: 25.0, w: 32.0, h: 32.0 },
                uri: valid_uri,
                alt: "ok".into(),
            },
            RenderCommand::Image {
                rect: Rect { x: 35.0, y: 60.0, w: 32.0, h: 32.0 },
                uri: "https://remote.example/not-allowed.png".into(),
                alt: "missing".into(),
            },
            RenderCommand::Embed {
                rect: Rect { x: 40.0, y: 40.0, w: 40.0, h: 20.0 },
                slot_kind: "gl".into(),
                slot_id: "lobby".into(),
            },
            RenderCommand::ClipPop,
            RenderCommand::ClipPop,
        ];

        lower_commands(
            &mut scene,
            &cmds,
            400,
            300,
            2.0,
            &colors,
            &mut cache,
            &mut glyphs,
            Some(&mut |ev| embeds.push(ev)),
        );

        assert_eq!(scene.clips.len(), 2);
        assert_eq!(scene.clips[0].parent, -1);
        assert_eq!(scene.clips[1].parent, 0);

        // Strict emission order: FillRect (shape 0, unclipped) -> StrokeRect + 2 Polyline capsules (shapes 1..4)
        // -> Text (glyphs 0..2) -> Polygon (3 tris = 9 verts) -> Image valid (1) -> Image missing placeholder (2 shapes)
        // -> Embed placeholder (2 shapes).
        assert_eq!(scene.shapes.len(), 8);
        assert_eq!(scene.shapes[0].clip_idx, -1);
        assert_eq!(scene.shapes[1].clip_idx, 1);
        assert_eq!(scene.shapes[2].kind, SHAPE_CAPSULE);
        assert_eq!(scene.glyphs.len(), 2);
        assert_eq!(scene.poly_verts.len(), 9);
        assert_eq!(scene.images.len(), 1);
        assert_eq!(embeds.len(), 1);
        assert_eq!(embeds[0].slot_kind, "gl");
        assert_eq!(embeds[0].slot_id, "lobby");

        // Tight AABB scissor on nested clip: intersection of [20,20..180,180] and [60,40..260,240] = [60,40,120,140]
        let nested_batch = &scene.batches[1];
        assert_eq!(nested_batch.scissor, [60, 40, 120, 140]);
    }

    #[test]
    fn confirm_bar_emits_bounded_overlay() {
        struct FakeMeasure;
        impl Measure for FakeMeasure {
            fn set_theme(&mut self, _: &Theme) {}
            fn measure(&mut self, _: &thing_core::layout::Leaf, _: thing_core::layout::Constraint) -> (f32, f32) {
                (100.0, 16.0)
            }
            fn text(&mut self, _: &TextRequest, _: f32) -> TextLayout {
                TextLayout { lines: vec![] }
            }
        }
        let mut m = FakeMeasure;
        let cmds = confirm_bar_commands(800.0, 600.0, "Restart?", &Theme::std(), |req, w| m.text(req, w));
        assert!(thing_core::render::balanced(&cmds));
        assert!(cmds.iter().any(|c| matches!(c, RenderCommand::FillRect { rect, .. } if rect.y == 600.0 - CONFIRM_BAR_HEIGHT)));
        assert!(confirm_bar_contains((400.0, 580.0), (800.0, 600.0)));
        assert!(!confirm_bar_contains((400.0, 560.0), (800.0, 600.0)));
        let _ = Metrics::Pixels;
    }

    #[test]
    fn image_uri_lfi_refusal_asset_dir_containment_and_png_bomb_limits() {
        let valid_uri = tiny_png_data_uri();
        assert!(load_image_uri(&valid_uri).is_some());

        // Create a temporary asset dir + sibling secret PNG outside it.
        let base = std::env::temp_dir().join(format!("thing_native_img_test_{}", std::process::id()));
        let assets = base.join("assets");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&assets).unwrap();
        let inside_png = assets.join("ok.png");
        let outside_png = base.join("secret.png");

        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 2, 2);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[255; 16]).unwrap();
        }
        std::fs::write(&inside_png, &png_bytes).unwrap();
        std::fs::write(&outside_png, &png_bytes).unwrap();

        let inside_str = inside_png.to_string_lossy().replace('\\', "/");
        let outside_str = outside_png.to_string_lossy().replace('\\', "/");
        let inside_file_uri = if inside_str.starts_with('/') {
            format!("file://{inside_str}")
        } else {
            format!("file:///{inside_str}")
        };
        let outside_file_uri = if outside_str.starts_with('/') {
            format!("file://{outside_str}")
        } else {
            format!("file:///{outside_str}")
        };

        // Without --asset-dir, ALL local paths and file:// URIs are refused.
        assert!(load_image_uri(&inside_str).is_none());
        assert!(load_image_uri(&inside_file_uri).is_none());
        assert!(load_image_uri(&outside_str).is_none());
        assert!(load_image_uri(&outside_file_uri).is_none());

        // With --asset-dir, paths inside asset_dir succeed (including Windows file:///C:/...);
        // outside paths and ../ traversal are refused.
        assert!(load_image_uri_with_asset_dir(&inside_str, Some(&assets)).is_some());
        assert!(load_image_uri_with_asset_dir(&inside_file_uri, Some(&assets)).is_some());
        assert!(load_image_uri_with_asset_dir("ok.png", Some(&assets)).is_some());
        assert!(load_image_uri_with_asset_dir("../secret.png", Some(&assets)).is_none());
        assert!(load_image_uri_with_asset_dir(&outside_str, Some(&assets)).is_none());
        assert!(load_image_uri_with_asset_dir(&outside_file_uri, Some(&assets)).is_none());
        assert!(load_image_uri_with_asset_dir("file://evil-host/share/ok.png", Some(&assets)).is_none());

        // PNG bomb (> 4096x4096) header is rejected before allocating pixel buffer.
        let mut bomb = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut bomb, 16384, 16384);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            // Write valid IHDR only (or partial header) — read_info() stops immediately.
            let _ = enc.write_header();
        }
        // Build a valid minimal PNG with IHDR 8192x8192 + empty IDAT + IEND.
        let mut ihdr_png = Vec::new();
        ihdr_png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
        let mut ihdr_data = Vec::new();
        ihdr_data.extend_from_slice(&8192u32.to_be_bytes());
        ihdr_data.extend_from_slice(&8192u32.to_be_bytes());
        ihdr_data.extend_from_slice(&[8, 6, 0, 0, 0]);
        fn crc32(tag: &[u8; 4], data: &[u8]) -> u32 {
            let mut crc = 0xffff_ffffu32;
            for &b in tag.iter().chain(data.iter()) {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xedb8_8320 & mask);
                }
            }
            !crc
        }
        ihdr_png.extend_from_slice(&(ihdr_data.len() as u32).to_be_bytes());
        ihdr_png.extend_from_slice(b"IHDR");
        ihdr_png.extend_from_slice(&ihdr_data);
        ihdr_png.extend_from_slice(&crc32(b"IHDR", &ihdr_data).to_be_bytes());
        assert!(decode_png_rgba(&ihdr_png).is_none());

        // Bounded ImageCache evicts oldest entry when memory budget is reached.
        let mut bounded = ImageCache::with_limits(None, 32); // holds at most 2x 2x2 RGBA (16 bytes each)
        let mk_img = || DecodedImage { width: 2, height: 2, rgba: vec![1; 16] };
        let id0 = bounded.insert_decoded("uri:0", mk_img());
        let id1 = bounded.insert_decoded("uri:1", mk_img());
        assert_eq!(bounded.total_bytes(), 32);
        let id2 = bounded.insert_decoded("uri:2", mk_img());
        assert_eq!(bounded.total_bytes(), 32);
        assert!(bounded.get_by_id(id0).is_none());
        assert!(bounded.get_by_id(id1).is_some());
        assert!(bounded.get_by_id(id2).is_some());
        assert_eq!(bounded.take_evicted(), vec![id0]);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn degenerate_sdfs_skipped_and_earclip_pinch_bowtie_safe() {
        let theme = Theme::std();
        let colors = LoweringColors::from_theme(&theme);
        let mut cache = ImageCache::default();
        let mut glyphs = MockGlyphs;
        let mut scene = LoweredScene::default();

        let cmds = vec![
            RenderCommand::FillRect {
                rect: Rect { x: 10.0, y: 10.0, w: 0.0, h: 20.0 },
                radius: 0.0,
                color: Rgba { r: 255, g: 0, b: 0, a: 255 },
            },
            RenderCommand::FillRect {
                rect: Rect { x: 10.0, y: 10.0, w: -5.0, h: 20.0 },
                radius: 0.0,
                color: Rgba { r: 255, g: 0, b: 0, a: 255 },
            },
            RenderCommand::FillRect {
                rect: Rect { x: f32::NAN, y: 10.0, w: 20.0, h: 20.0 },
                radius: 0.0,
                color: Rgba { r: 255, g: 0, b: 0, a: 255 },
            },
            RenderCommand::StrokeRect {
                rect: Rect { x: 10.0, y: 10.0, w: 20.0, h: 20.0 },
                radius: 0.0,
                width: 0.0,
                color: Rgba { r: 0, g: 0, b: 255, a: 255 },
            },
            RenderCommand::StrokeRect {
                rect: Rect { x: 10.0, y: 10.0, w: 20.0, h: 0.0 },
                radius: 0.0,
                width: 2.0,
                color: Rgba { r: 0, g: 0, b: 255, a: 255 },
            },
            RenderCommand::Polyline {
                points: vec![(0.0, 0.0), (50.0, 50.0)],
                width: 0.0,
                color: Rgba { r: 255, g: 255, b: 0, a: 255 },
            },
            RenderCommand::Polyline {
                points: vec![(0.0, f32::INFINITY), (50.0, 50.0)],
                width: 2.0,
                color: Rgba { r: 255, g: 255, b: 0, a: 255 },
            },
            // Offscreen/clipped-out Image must not be decoded or cached.
            RenderCommand::ClipPush {
                rect: Rect { x: 500.0, y: 500.0, w: 50.0, h: 50.0 },
                radius: 0.0,
            },
            RenderCommand::Image {
                rect: Rect { x: 500.0, y: 500.0, w: 40.0, h: 40.0 },
                uri: tiny_png_data_uri(),
                alt: "offscreen".into(),
            },
            RenderCommand::ClipPop,
        ];
        lower_commands(&mut scene, &cmds, 200, 200, 1.0, &colors, &mut cache, &mut glyphs, None);
        assert!(scene.shapes.is_empty());
        assert!(scene.images.is_empty());
        assert_eq!(cache.total_bytes(), 0);

        fn tri_area(tris: &[[f32; 2]]) -> f32 {
            tris.chunks_exact(3)
                .map(|t| {
                    0.5 * ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1])
                        - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1]))
                        .abs()
                })
                .sum()
        }

        // Bowtie (figure-8) must not fan across the 100x100 bounding square.
        let bowtie = ear_clip_triangulate(
            &[(0.0, 0.0), (100.0, 100.0), (100.0, 0.0), (0.0, 100.0)],
            1.0,
        );
        assert!(bowtie.is_empty());

        // Asymmetric bowtie must also refuse self-intersection rather than fanning outside.
        let asym_bowtie = ear_clip_triangulate(
            &[(0.0, 0.0), (100.0, 100.0), (100.0, 0.0), (0.0, 50.0)],
            1.0,
        );
        assert!(asym_bowtie.is_empty());

        // Pinch touching opposite edge: exact area 7500.0, never 9000.0.
        let pinch_edge = ear_clip_triangulate(
            &[
                (0.0, 0.0),
                (100.0, 0.0),
                (100.0, 100.0),
                (75.0, 100.0),
                (50.0, 0.0),
                (25.0, 100.0),
                (0.0, 100.0),
            ],
            1.0,
        );
        assert!((tri_area(&pinch_edge) - 7500.0).abs() < 1e-2, "area={}", tri_area(&pinch_edge));

        // Pinch at shared interior vertex (50,50): exact area 5000.0.
        let pinch_vertex = ear_clip_triangulate(
            &[
                (0.0, 0.0),
                (100.0, 0.0),
                (50.0, 50.0),
                (100.0, 100.0),
                (0.0, 100.0),
                (50.0, 50.0),
            ],
            1.0,
        );
        assert!((tri_area(&pinch_vertex) - 5000.0).abs() < 1e-2, "area={}", tri_area(&pinch_vertex));

        // Non-finite polygon rejected.
        assert!(ear_clip_triangulate(&[(0.0, 0.0), (f32::NAN, 0.0), (10.0, 10.0)], 1.0).is_empty());
    }

    #[test]
    fn widget_chrome_hit_testing_and_balanced_commands() {
        let buttons = widget_chrome_buttons(1280.0, 760.0).expect("chrome buttons fit 1280x760");
        assert_eq!(buttons[0].control, WidgetControl::Pin);
        assert_eq!(buttons[1].control, WidgetControl::Minimize);
        assert_eq!(buttons[2].control, WidgetControl::Maximize);
        assert_eq!(buttons[3].control, WidgetControl::Close);

        // Inside each button hits the exact control and stays strictly inside the 6px resize border.
        for btn in buttons {
            assert!(btn.rect.x >= 6.0 && btn.rect.x + btn.rect.w <= 1280.0 - 6.0);
            assert!(btn.rect.y >= 6.0 && btn.rect.y + btn.rect.h <= 760.0 - 6.0);
            let center = (
                btn.rect.x + btn.rect.w * 0.5,
                btn.rect.y + btn.rect.h * 0.5,
            );
            assert_eq!(widget_chrome_hit_test(center, (1280.0, 760.0)), Some(btn.control));
        }

        // Outer resize edge and adjacent header area do not hit chrome controls.
        assert_eq!(widget_chrome_hit_test((1278.0, 15.0), (1280.0, 760.0)), None);
        assert_eq!(widget_chrome_hit_test((200.0, 15.0), (1280.0, 760.0)), None);
        assert_eq!(widget_chrome_buttons(100.0, 100.0), None);

        let theme = Theme::std();
        let mut pixels = thing_core::text::PixelMeasure::new();
        let cmds = widget_chrome_commands(
            1280.0,
            760.0,
            WidgetChromeState {
                pinned: true,
                maximized: false,
                hovered: Some(WidgetControl::Close),
            },
            &theme,
            |req, w| pixels.text(req, w),
        );
        assert!(!cmds.is_empty());
        assert!(thing_core::render::balanced(&cmds));

        // Base fill follows theme.color("thing.control.fill") with alpha clamped <= 225.
        let mut light_theme = Theme::std();
        light_theme.colors.insert(
            "thing.control.fill".to_string(),
            Rgba { r: 240, g: 242, b: 248, a: 255 },
        );
        let light_cmds = widget_chrome_commands(
            1280.0,
            760.0,
            WidgetChromeState::default(),
            &light_theme,
            |req, w| pixels.text(req, w),
        );
        assert!(light_cmds.iter().any(|c| matches!(
            c,
            RenderCommand::FillRect { color, .. }
                if *color == Rgba { r: 240, g: 242, b: 248, a: 225 }
        )));
    }
}
