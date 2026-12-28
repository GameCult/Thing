//! Pure-Rust lowering of `thing_core::render::RenderCommand` into ordered GPU batches,
//! clip chains, ear-clipped polygons, capsule polylines, and cached PNG/data-URI images.
//!
//! Zero `wgpu` or `winit` handle is required here so unit tests verify all 9 render commands
//! headlessly.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Cursor};
use std::ops::Range;
use std::path::Path;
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Default)]
pub struct ImageCache {
    next_id: u32,
    entries: HashMap<String, Option<(u32, Arc<DecodedImage>)>>,
}

impl ImageCache {
    pub fn resolve(&mut self, uri: &str) -> Option<(u32, Arc<DecodedImage>)> {
        if let Some(cached) = self.entries.get(uri) {
            return cached.clone();
        }
        let decoded = load_image_uri(uri).map(|img| {
            let id = self.next_id;
            self.next_id = self.next_id.wrapping_add(1);
            (id, Arc::new(img))
        });
        self.entries.insert(uri.to_owned(), decoded.clone());
        decoded
    }

    pub fn insert_decoded(&mut self, uri: &str, image: DecodedImage) -> u32 {
        if let Some(Some((id, _))) = self.entries.get(uri) {
            return *id;
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.entries
            .insert(uri.to_owned(), Some((id, Arc::new(image))));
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
    let buf_size = reader.output_buffer_size()?;
    let mut buf = vec![0u8; buf_size];
    let info = reader.next_frame(&mut buf).ok()?;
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
    if info.width == 0 || info.height == 0 {
        return None;
    }
    Some(DecodedImage {
        width: info.width,
        height: info.height,
        rgba,
    })
}

pub fn load_image_uri(uri: &str) -> Option<DecodedImage> {
    if let Some(rest) = uri.strip_prefix("data:") {
        let (meta, payload) = rest.split_once(',')?;
        let meta_lower = meta.to_ascii_lowercase();
        if !meta_lower.starts_with("image/png") || !meta_lower.ends_with(";base64") {
            return None;
        }
        let bytes = decode_base64(payload)?;
        return decode_png_rgba(&bytes);
    }

    let path_str = if let Some(p) = uri.strip_prefix("file://") {
        p
    } else if uri.contains("://") {
        return None;
    } else {
        uri
    };
    let path = Path::new(path_str);
    let file = File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    let mut bytes = Vec::new();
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
    let mut poly: Vec<[f32; 2]> = Vec::with_capacity(pts.len());
    for &(x, y) in pts {
        let p = [x * scale, y * scale];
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
    if area2 < 0.0 {
        poly.reverse();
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

    let mut out = Vec::with_capacity((poly.len() - 2) * 3);
    let mut idx: Vec<usize> = (0..poly.len()).collect();
    let mut guard = poly.len() * poly.len();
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
        if cross(a, b, c) > 1e-5 {
            let mut empty = true;
            for &other in &idx {
                if other != prev
                    && other != curr
                    && other != next
                    && point_in_tri(poly[other], a, b, c)
                {
                    empty = false;
                    break;
                }
            }
            if empty {
                out.push(a);
                out.push(b);
                out.push(c);
                idx.remove(i % n);
                if i >= idx.len() {
                    i = 0;
                }
                continue;
            }
        }
        i = (i + 1) % n;
    }
    if idx.len() == 3 {
        out.push(poly[idx[0]]);
        out.push(poly[idx[1]]);
        out.push(poly[idx[2]]);
    } else if idx.len() > 3 {
        for k in 1..(idx.len() - 1) {
            out.push(poly[idx[0]]);
            out.push(poly[idx[k]]);
            out.push(poly[idx[k + 1]]);
        }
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

fn push_placeholder(
    scene: &mut LoweredScene,
    scissor: [u32; 4],
    cur_clip: i32,
    rect: Rect,
    dpr: f32,
    colors: &LoweringColors,
) {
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
                    radius: radius * dpr,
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
                push_shape(
                    scene,
                    scissor,
                    ShapeInstance {
                        rect: [rect.x * dpr, rect.y * dpr, rect.w * dpr, rect.h * dpr],
                        color: rgba_to_f32(color),
                        param0: radius * dpr,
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
                push_shape(
                    scene,
                    scissor,
                    ShapeInstance {
                        rect: [rect.x * dpr, rect.y * dpr, rect.w * dpr, rect.h * dpr],
                        color: rgba_to_f32(color),
                        param0: radius * dpr,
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
                let col = rgba_to_f32(color);
                let half_w = (width * dpr) * 0.5;
                for pair in points.windows(2) {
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
                if scissor[2] == 0 || scissor[3] == 0 {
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
                if scissor[2] == 0 || scissor[3] == 0 {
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
        let _ = Metrics::Pixels;
    }
}
