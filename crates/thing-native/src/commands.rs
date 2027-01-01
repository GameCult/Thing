//! Image decoding/caching and `RenderIr` overlay builders (`widget_chrome_*` and `confirm_bar_*`).

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{BufReader, Cursor};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use thing_contract::{Channel, Rgba};
use thing_core::layout::{FontAxis, Rect, Run, TextLayout, TextRequest};
use thing_core::render::{
    CornerRadii, DropShadow, FillPaint, IrIndex, IrSpan, RenderIr, RenderOp, StrokeCap,
    StrokeJoin, TextRunRef,
};
use thing_core::theme::{Theme, fallback as fallback_color};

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
        _ => return None,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormatHint {
    Png,
    Jpeg,
    Webp,
    Gif,
    Bmp,
}

impl ImageFormatHint {
    fn to_image_format(self) -> image::ImageFormat {
        match self {
            Self::Png => image::ImageFormat::Png,
            Self::Jpeg => image::ImageFormat::Jpeg,
            Self::Webp => image::ImageFormat::WebP,
            Self::Gif => image::ImageFormat::Gif,
            Self::Bmp => image::ImageFormat::Bmp,
        }
    }
}

fn gif_frames_within_limits(bytes: &[u8]) -> bool {
    // GIF87a / GIF89a header (6B) + Logical Screen Descriptor (7B)
    if bytes.len() < 13 || (&bytes[0..6] != b"GIF87a" && &bytes[0..6] != b"GIF89a") {
        return false;
    }
    let packed = bytes[10];
    let mut pos = 13usize;
    if (packed & 0x80) != 0 {
        let gct_bytes = 3usize * (1usize << ((packed & 0x07) + 1));
        let Some(next) = pos.checked_add(gct_bytes) else {
            return false;
        };
        pos = next;
    }
    let mut saw_frame = false;
    while pos < bytes.len() {
        let block = bytes[pos];
        pos += 1;
        match block {
            0x3B => return saw_frame,
            0x21 => {
                // Extension block: 1-byte label + sub-blocks
                if pos >= bytes.len() {
                    return false;
                }
                pos += 1;
                loop {
                    if pos >= bytes.len() {
                        return false;
                    }
                    let sub_len = usize::from(bytes[pos]);
                    pos += 1;
                    if sub_len == 0 {
                        break;
                    }
                    let Some(next) = pos.checked_add(sub_len) else {
                        return false;
                    };
                    if next > bytes.len() {
                        return false;
                    }
                    pos = next;
                }
            }
            0x2C => {
                // Image Descriptor: left(2), top(2), width(2), height(2), packed(1)
                if pos.checked_add(9).is_none_or(|end| end > bytes.len()) {
                    return false;
                }
                let frame_w = u32::from(u16::from_le_bytes([bytes[pos + 4], bytes[pos + 5]]));
                let frame_h = u32::from(u16::from_le_bytes([bytes[pos + 6], bytes[pos + 7]]));
                if frame_w == 0
                    || frame_h == 0
                    || frame_w > MAX_IMAGE_DIM
                    || frame_h > MAX_IMAGE_DIM
                {
                    return false;
                }
                let Some(rgba_bytes) = u64::from(frame_w)
                    .checked_mul(u64::from(frame_h))
                    .and_then(|px| px.checked_mul(4))
                else {
                    return false;
                };
                if rgba_bytes > MAX_IMAGE_BYTES as u64 {
                    return false;
                }
                let img_packed = bytes[pos + 8];
                pos += 9;
                if (img_packed & 0x80) != 0 {
                    let lct_bytes = 3usize * (1usize << ((img_packed & 0x07) + 1));
                    let Some(next) = pos.checked_add(lct_bytes) else {
                        return false;
                    };
                    if next > bytes.len() {
                        return false;
                    }
                    pos = next;
                }
                // LZW minimum code size (1B) + image data sub-blocks
                if pos >= bytes.len() {
                    return false;
                }
                pos += 1;
                loop {
                    if pos >= bytes.len() {
                        return false;
                    }
                    let sub_len = usize::from(bytes[pos]);
                    pos += 1;
                    if sub_len == 0 {
                        break;
                    }
                    let Some(next) = pos.checked_add(sub_len) else {
                        return false;
                    };
                    if next > bytes.len() {
                        return false;
                    }
                    pos = next;
                }
                saw_frame = true;
            }
            _ => return false,
        }
    }
    saw_frame
}

pub fn decode_raster_rgba(bytes: &[u8], hint: Option<ImageFormatHint>) -> Option<DecodedImage> {
    let format = match hint {
        Some(h) => h.to_image_format(),
        None => {
            let guessed = image::guess_format(bytes).ok()?;
            match guessed {
                image::ImageFormat::Png
                | image::ImageFormat::Jpeg
                | image::ImageFormat::WebP
                | image::ImageFormat::Gif
                | image::ImageFormat::Bmp => guessed,
                _ => return None,
            }
        }
    };
    if format == image::ImageFormat::Png {
        return decode_png_rgba(bytes);
    }
    if format == image::ImageFormat::Gif && !gif_frames_within_limits(bytes) {
        return None;
    }

    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIM);
    limits.max_image_height = Some(MAX_IMAGE_DIM);
    limits.max_alloc = Some(MAX_IMAGE_BYTES as u64);

    // Check header dimensions with strict limits BEFORE allocating/decoding pixels.
    let mut dim_reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    dim_reader.limits(limits.clone());
    let (w, h) = dim_reader.into_dimensions().ok()?;
    if w == 0 || h == 0 || w > MAX_IMAGE_DIM || h > MAX_IMAGE_DIM {
        return None;
    }
    let rgba_bytes = u64::from(w).checked_mul(u64::from(h))?.checked_mul(4)?;
    if rgba_bytes > MAX_IMAGE_BYTES as u64 {
        return None;
    }

    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    let dyn_img = reader.decode().ok()?;
    if dyn_img.width() == 0
        || dyn_img.height() == 0
        || dyn_img.width() > MAX_IMAGE_DIM
        || dyn_img.height() > MAX_IMAGE_DIM
    {
        return None;
    }
    let rgba_img = dyn_img.into_rgba8();
    let (width, height) = rgba_img.dimensions();
    if width == 0 || height == 0 || width > MAX_IMAGE_DIM || height > MAX_IMAGE_DIM {
        return None;
    }
    let rgba = rgba_img.into_raw();
    if rgba.len() > MAX_IMAGE_BYTES {
        return None;
    }
    Some(DecodedImage { width, height, rgba })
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
        let mut parts = meta_lower.split(';');
        let mime = parts.next()?.trim();
        let hint = match mime {
            "image/png" => ImageFormatHint::Png,
            "image/jpeg" | "image/jpg" => ImageFormatHint::Jpeg,
            "image/webp" => ImageFormatHint::Webp,
            "image/gif" => ImageFormatHint::Gif,
            "image/bmp" => ImageFormatHint::Bmp,
            _ => return None,
        };
        let rest_parts: Vec<&str> = parts.map(str::trim).collect();
        if rest_parts.last().copied() != Some("base64") {
            return None;
        }
        if !rest_parts[..rest_parts.len() - 1]
            .iter()
            .all(|p| p.starts_with("charset="))
        {
            return None;
        }
        const MAX_BASE64_PAYLOAD_LEN: usize = (MAX_IMAGE_BYTES / 3 + 1) * 4;
        if payload.len() > MAX_BASE64_PAYLOAD_LEN {
            return None;
        }
        let bytes = decode_base64(payload)?;
        if bytes.len() > MAX_IMAGE_BYTES {
            return None;
        }
        return decode_raster_rgba(&bytes, Some(hint));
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
    decode_raster_rgba(&bytes, None)
}

pub(crate) fn ch(v: u8) -> Channel {
    Channel::try_new(v).expect("u8 fits Channel")
}

pub(crate) fn rgba_u8(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    Rgba { r: ch(r), g: ch(g), b: ch(b), a: ch(a) }
}

pub fn rgba_to_f32(c: &Rgba) -> [f32; 4] {
    [
        f32::from(c.r.get()) / 255.0,
        f32::from(c.g.get()) / 255.0,
        f32::from(c.b.get()) / 255.0,
        f32::from(c.a.get()) / 255.0,
    ]
}

#[derive(Clone, Debug, PartialEq)]
pub struct EmbedEvent {
    pub rect: Rect,
    pub slot_kind: String,
    pub slot_id: String,
}

pub(crate) fn push_text_line_op(
    ir: &mut RenderIr,
    origin: (f32, f32),
    runs: Vec<Run>,
    primary_axes: &[FontAxis],
    palette: Option<u32>,
    color: Rgba,
    shadow: Option<IrIndex<DropShadow>>,
) {
    let mut primary_span: Option<IrSpan<FontAxis>> = None;
    for run in runs {
        match run {
            Run::Glyphs { font, size, axes, glyphs, synth, .. } => {
                let glyphs = ir.push_glyphs(&glyphs);
                let axes = match axes {
                    Some(v) => {
                        if v.is_empty() {
                            IrSpan::EMPTY
                        } else {
                            ir.push_axes(&v)
                        }
                    }
                    None => *primary_span.get_or_insert_with(|| {
                        if primary_axes.is_empty() {
                            IrSpan::EMPTY
                        } else {
                            ir.push_axes(primary_axes)
                        }
                    }),
                };
                ir.push_op(RenderOp::Text {
                    origin,
                    run: TextRunRef::Glyphs {
                        font,
                        size,
                        glyphs,
                        axes,
                        palette,
                        synth,
                    },
                    color,
                    shadow,
                });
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

/// Append bottom-edge confirmation bar `RenderOp`s onto `ir` when `core.confirming().is_some()`.
pub fn confirm_bar_ops(
    ir: &mut RenderIr,
    viewport_w: f32,
    viewport_h: f32,
    prompt: &str,
    theme: &Theme,
    mut measure_text: impl FnMut(&TextRequest, f32) -> TextLayout,
) {
    if !viewport_w.is_finite() || !viewport_h.is_finite() || viewport_w <= 0.0 || viewport_h <= 0.0
    {
        return;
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
    let (text_color, text_axes, text_palette, text_shadow) = match theme.text.get("thing.text") {
        Some(s) => (s.color, s.axes.as_slice(), s.palette, s.shadow),
        None => (fallback_color(), &[][..], None, None),
    };

    ir.push_op(RenderOp::ClipPush {
        rect,
        radii: CornerRadii::ZERO,
    });
    ir.push_op(RenderOp::FillRect {
        rect,
        radii: CornerRadii::ZERO,
        fill: FillPaint::Solid(fill),
        shadow: None,
    });
    ir.push_op(RenderOp::StrokeRect {
        rect,
        radii: CornerRadii::ZERO,
        width: 1.5,
        fill: FillPaint::Solid(border),
        shadow: None,
    });

    let label = format!("Confirm: {prompt}   [Enter] Accept   [Esc] Cancel");
    let node = String::from("__thing_native_confirm_bar");
    let req = TextRequest {
        node: &node,
        text: &label,
        style_token: "thing.text",
        wrap: false,
        max_lines: Some(1),
        ellipsis: false,
        geometry: false,
        axes: &[],
        features: &[],
        spans: &[],
    };
    let layout: TextLayout = measure_text(&req, (viewport_w - 24.0).max(1.0));
    if let Some(line) = layout.lines.into_iter().next() {
        let ty = y + ((bar_h - line.height) * 0.5).max(4.0);
        let shadow_idx = text_shadow.map(|s| ir.push_shadow(s));
        push_text_line_op(
            ir,
            (12.0, ty),
            line.runs,
            text_axes,
            text_palette,
            text_color,
            shadow_idx,
        );
    }
    ir.push_op(RenderOp::ClipPop);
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

/// Append top-right rounded pill window controls (`[Pin] [−] [□] [×]`) onto `ir` for `--widget` mode.
pub fn widget_chrome_ops(
    ir: &mut RenderIr,
    viewport_w: f32,
    viewport_h: f32,
    state: WidgetChromeState,
    theme: &Theme,
    mut measure_text: impl FnMut(&TextRequest, f32) -> TextLayout,
) {
    let Some(buttons) = widget_chrome_buttons(viewport_w, viewport_h) else {
        return;
    };
    let mut base_fill = theme.color("thing.control.fill").unwrap_or_else(|| rgba_u8(22, 25, 40, 225));
    base_fill.a = ch(base_fill.a.get().min(225));
    let hover_fill = rgba_u8(
        base_fill.r.get().saturating_add(24),
        base_fill.g.get().saturating_add(26),
        base_fill.b.get().saturating_add(34),
        245,
    );
    let close_hover_fill = rgba_u8(196, 58, 68, 245);
    let accent_fill = theme
        .color("thing.control.accent")
        .unwrap_or_else(|| rgba_u8(86, 132, 224, 245));
    let base_border = theme
        .color("thing.control.border")
        .unwrap_or_else(fallback_color);
    let focus_border = theme.color("thing.focus").unwrap_or_else(fallback_color);
    let (base_fg, text_axes, text_palette) = match theme.text.get("thing.text") {
        Some(s) => (s.color, s.axes.as_slice(), s.palette),
        None => (fallback_color(), &[][..], None),
    };
    let bright_fg = rgba_u8(245, 247, 255, 255);
    let pill_radii = CornerRadii::uniform(WIDGET_CHROME_RADIUS);

    for btn in buttons {
        let hovered = state.hovered == Some(btn.control);
        let pinned_btn = btn.control == WidgetControl::Pin && state.pinned;
        let fill = match btn.control {
            WidgetControl::Close if hovered => close_hover_fill,
            WidgetControl::Pin if pinned_btn => accent_fill,
            _ if hovered => hover_fill,
            _ => base_fill,
        };
        let border = if hovered || pinned_btn {
            focus_border
        } else {
            base_border
        };
        let fg = if pinned_btn || (btn.control == WidgetControl::Close && hovered) {
            bright_fg
        } else {
            base_fg
        };

        ir.push_op(RenderOp::ClipPush {
            rect: btn.rect,
            radii: pill_radii,
        });
        ir.push_op(RenderOp::FillRect {
            rect: btn.rect,
            radii: pill_radii,
            fill: FillPaint::Solid(fill),
            shadow: None,
        });
        ir.push_op(RenderOp::StrokeRect {
            rect: btn.rect,
            radii: pill_radii,
            width: 1.0,
            fill: FillPaint::Solid(border),
            shadow: None,
        });

        let cx = btn.rect.x + btn.rect.w * 0.5;
        let cy = btn.rect.y + btn.rect.h * 0.5;
        match btn.control {
            WidgetControl::Pin => {
                let node = String::from("__thing_native_widget_pin");
                let req = TextRequest {
                    node: &node,
                    text: "Pin",
                    style_token: "thing.text",
                    wrap: false,
                    max_lines: Some(1),
                    ellipsis: false,
                    geometry: true,
                    axes: &[],
                    features: &[],
                    spans: &[],
                };
                let layout = measure_text(&req, btn.rect.w);
                if let Some(line) = layout.lines.into_iter().next() {
                    let tw = line.stops.last().map(|s| s.x).unwrap_or(18.0);
                    let tx = btn.rect.x + ((btn.rect.w - tw) * 0.5).max(4.0);
                    let ty = btn.rect.y + ((btn.rect.h - line.height) * 0.5).max(0.0);
                    push_text_line_op(
                        ir,
                        (tx, ty),
                        line.runs,
                        text_axes,
                        text_palette,
                        fg,
                        None,
                    );
                }
            }
            WidgetControl::Minimize => {
                ir.push_op(RenderOp::FillRect {
                    rect: Rect {
                        x: cx - 4.5,
                        y: cy - 0.75,
                        w: 9.0,
                        h: 1.5,
                    },
                    radii: CornerRadii::uniform(0.75),
                    fill: FillPaint::Solid(fg),
                    shadow: None,
                });
            }
            WidgetControl::Maximize => {
                let icon_radii = CornerRadii::uniform(1.0);
                if state.maximized {
                    ir.push_op(RenderOp::StrokeRect {
                        rect: Rect {
                            x: cx - 3.0,
                            y: cy - 4.5,
                            w: 7.0,
                            h: 7.0,
                        },
                        radii: icon_radii,
                        width: 1.25,
                        fill: FillPaint::Solid(fg),
                        shadow: None,
                    });
                    ir.push_op(RenderOp::StrokeRect {
                        rect: Rect {
                            x: cx - 4.5,
                            y: cy - 2.5,
                            w: 7.0,
                            h: 7.0,
                        },
                        radii: icon_radii,
                        width: 1.25,
                        fill: FillPaint::Solid(fg),
                        shadow: None,
                    });
                } else {
                    ir.push_op(RenderOp::StrokeRect {
                        rect: Rect {
                            x: cx - 4.5,
                            y: cy - 4.5,
                            w: 9.0,
                            h: 9.0,
                        },
                        radii: icon_radii,
                        width: 1.5,
                        fill: FillPaint::Solid(fg),
                        shadow: None,
                    });
                }
            }
            WidgetControl::Close => {
                let p1 = ir.push_points(&[(cx - 4.0, cy - 4.0), (cx + 4.0, cy + 4.0)]);
                ir.push_op(RenderOp::Polyline {
                    points: p1,
                    width: 1.5,
                    cap: StrokeCap::Square,
                    join: StrokeJoin::Miter,
                    color: fg,
                });
                let p2 = ir.push_points(&[(cx + 4.0, cy - 4.0), (cx - 4.0, cy + 4.0)]);
                ir.push_op(RenderOp::Polyline {
                    points: p2,
                    width: 1.5,
                    cap: StrokeCap::Square,
                    join: StrokeJoin::Miter,
                    color: fg,
                });
            }
        }
        ir.push_op(RenderOp::ClipPop);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use thing_core::layout::Measure;
    use thing_hbgpu::HbGpuMeasure;

    fn encode_b64(buf: &[u8]) -> String {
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
        b64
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
        format!("data:image/png;base64,{}", encode_b64(&buf))
    }

    #[test]
    fn confirm_bar_appends_valid_bounded_overlay() {
        let mut m = HbGpuMeasure::new();
        m.register_font(
            include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf").to_vec(),
            400.0,
            100.0,
            0.0,
        )
        .unwrap();
        let mut ir = RenderIr::default();
        confirm_bar_ops(&mut ir, 800.0, 600.0, "Restart?", &Theme::std(), |req, w| {
            m.text(req, w)
        });
        assert!(thing_core::render::validate(&ir).is_ok());
        assert!(ir.ops.iter().any(|op| matches!(
            op,
            RenderOp::FillRect { rect, .. } if rect.y == 600.0 - CONFIRM_BAR_HEIGHT
        )));
        assert!(ir.ops.iter().any(|op| matches!(op, RenderOp::Text { .. })));
        assert!(confirm_bar_contains((400.0, 580.0), (800.0, 600.0)));
        assert!(!confirm_bar_contains((400.0, 560.0), (800.0, 600.0)));
    }

    #[test]
    fn image_uri_lfi_refusal_asset_dir_containment_and_png_bomb_limits() {
        let valid_uri = tiny_png_data_uri();
        assert!(load_image_uri(&valid_uri).is_some());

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

        assert!(load_image_uri(&inside_str).is_none());
        assert!(load_image_uri(&inside_file_uri).is_none());
        assert!(load_image_uri(&outside_str).is_none());
        assert!(load_image_uri(&outside_file_uri).is_none());

        assert!(load_image_uri_with_asset_dir(&inside_str, Some(&assets)).is_some());
        assert!(load_image_uri_with_asset_dir(&inside_file_uri, Some(&assets)).is_some());
        assert!(load_image_uri_with_asset_dir("ok.png", Some(&assets)).is_some());
        assert!(load_image_uri_with_asset_dir("../secret.png", Some(&assets)).is_none());
        assert!(load_image_uri_with_asset_dir(&outside_str, Some(&assets)).is_none());
        assert!(load_image_uri_with_asset_dir(&outside_file_uri, Some(&assets)).is_none());
        assert!(load_image_uri_with_asset_dir("file://evil-host/share/ok.png", Some(&assets)).is_none());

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

        let mut bounded = ImageCache::with_limits(None, 32);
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
    fn widget_chrome_hit_testing_and_valid_ir_ops() {
        let buttons = widget_chrome_buttons(1280.0, 760.0).expect("chrome buttons fit 1280x760");
        assert_eq!(buttons[0].control, WidgetControl::Pin);
        assert_eq!(buttons[1].control, WidgetControl::Minimize);
        assert_eq!(buttons[2].control, WidgetControl::Maximize);
        assert_eq!(buttons[3].control, WidgetControl::Close);

        for btn in buttons {
            assert!(btn.rect.x >= 6.0 && btn.rect.x + btn.rect.w <= 1280.0 - 6.0);
            assert!(btn.rect.y >= 6.0 && btn.rect.y + btn.rect.h <= 760.0 - 6.0);
            let center = (
                btn.rect.x + btn.rect.w * 0.5,
                btn.rect.y + btn.rect.h * 0.5,
            );
            assert_eq!(widget_chrome_hit_test(center, (1280.0, 760.0)), Some(btn.control));
        }

        assert_eq!(widget_chrome_hit_test((1278.0, 15.0), (1280.0, 760.0)), None);
        assert_eq!(widget_chrome_hit_test((200.0, 15.0), (1280.0, 760.0)), None);
        assert_eq!(widget_chrome_buttons(100.0, 100.0), None);

        let theme = Theme::std();
        let mut measure = HbGpuMeasure::new();
        measure
            .register_font(
                include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf").to_vec(),
                400.0,
                100.0,
                0.0,
            )
            .unwrap();
        let mut ir = RenderIr::default();
        widget_chrome_ops(
            &mut ir,
            1280.0,
            760.0,
            WidgetChromeState {
                pinned: true,
                maximized: false,
                hovered: Some(WidgetControl::Close),
            },
            &theme,
            |req, w| measure.text(req, w),
        );
        assert!(!ir.ops.is_empty());
        assert!(thing_core::render::validate(&ir).is_ok());

        let mut light_theme = Theme::std();
        light_theme.colors.insert(
            "thing.control.fill".to_string(),
            rgba_u8(240, 242, 248, 255),
        );
        let mut light_ir = RenderIr::default();
        widget_chrome_ops(
            &mut light_ir,
            1280.0,
            760.0,
            WidgetChromeState::default(),
            &light_theme,
            |req, w| measure.text(req, w),
        );
        assert!(light_ir.ops.iter().any(|op| matches!(
            op,
            RenderOp::FillRect { fill: FillPaint::Solid(color), .. }
                if *color == rgba_u8(240, 242, 248, 225)
        )));
    }

    #[test]
    fn push_text_line_op_preserves_empty_fallback_axes_against_primary_axes() {
        use thing_core::layout::{FontAxis, FontId, FontTag, Glyph, Run};
        use thing_core::render::IrSpan;

        let mut ir = RenderIr::default();
        let primary_axes = [FontAxis { tag: FontTag::WGHT, value: 700.0 }];
        let runs = vec![
            Run::Glyphs {
                font: FontId(0),
                size: 16.0,
                axes: None,
                glyphs: vec![Glyph { id: 1, x: 0.0, y: 12.0 }],
                synth: 0,
                span_index: None,
            },
            Run::Glyphs {
                font: FontId(1),
                size: 16.0,
                axes: Some(Vec::new()),
                glyphs: vec![Glyph { id: 2, x: 8.0, y: 12.0 }],
                synth: 0,
                span_index: None,
            },
        ];
        push_text_line_op(
            &mut ir,
            (10.0, 20.0),
            runs,
            &primary_axes,
            None,
            rgba_u8(255, 255, 255, 255),
            None,
        );
        assert_eq!(ir.ops.len(), 2);
        match ir.ops[0] {
            RenderOp::Text {
                run: TextRunRef::Glyphs { font, axes, .. },
                ..
            } => {
                assert_eq!(font, FontId(0));
                assert_eq!(ir.axes(axes).unwrap(), &primary_axes);
            }
            other => panic!("expected Text op 0, got {other:?}"),
        }
        match ir.ops[1] {
            RenderOp::Text {
                run: TextRunRef::Glyphs { font, axes, .. },
                ..
            } => {
                assert_eq!(font, FontId(1));
                assert_eq!(axes, IrSpan::EMPTY);
                assert!(ir.axes(axes).unwrap().is_empty());
            }
            other => panic!("expected Text op 1, got {other:?}"),
        }
    }

    #[test]
    fn raster_image_parity_data_uris_asset_dir_and_bomb_rejection() {
        let img_rgb = image::RgbImage::from_fn(2, 2, |x, y| {
            image::Rgb([(x * 100) as u8, (y * 100) as u8, 200])
        });
        let dyn_img = image::DynamicImage::ImageRgb8(img_rgb);

        let encode_fmt = |fmt: image::ImageFormat| -> Vec<u8> {
            let mut out = Cursor::new(Vec::new());
            dyn_img.write_to(&mut out, fmt).unwrap();
            out.into_inner()
        };

        let jpeg_bytes = encode_fmt(image::ImageFormat::Jpeg);
        let gif_bytes = encode_fmt(image::ImageFormat::Gif);
        let bmp_bytes = encode_fmt(image::ImageFormat::Bmp);
        let webp_bytes = encode_fmt(image::ImageFormat::WebP);

        // PNG, JPEG, JPG, GIF, BMP, WebP data: URIs all decode cleanly to 2x2 RGBA8.
        assert!(load_image_uri(&tiny_png_data_uri()).is_some());
        for (mime, bytes) in [
            ("image/jpeg", &jpeg_bytes),
            ("image/jpg", &jpeg_bytes),
            ("image/gif", &gif_bytes),
            ("image/bmp", &bmp_bytes),
            ("image/webp", &webp_bytes),
        ] {
            let uri = format!("data:{mime};base64,{}", encode_b64(bytes));
            let decoded = load_image_uri(&uri).unwrap_or_else(|| panic!("expected {mime} to decode"));
            assert_eq!((decoded.width, decoded.height), (2, 2));
            assert_eq!(decoded.rgba.len(), 16);
        }

        // Standard optional charset before ;base64 is allowed; non-raster SVG is rejected.
        let charset_uri = format!("data:image/bmp;charset=utf-8;base64,{}", encode_b64(&bmp_bytes));
        assert!(load_image_uri(&charset_uri).is_some());
        let svg_uri = format!(
            "data:image/svg+xml;base64,{}",
            encode_b64(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>")
        );
        assert!(load_image_uri(&svg_uri).is_none());

        // Local --asset-dir JPEG, BMP, extensionless/mixed-case files work via magic bytes; SVG rejected.
        let base = std::env::temp_dir().join(format!("thing-native-raster-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("photo.JPG"), &jpeg_bytes).unwrap();
        std::fs::write(base.join("icon_no_ext"), &bmp_bytes).unwrap();
        std::fs::write(base.join("vector.svg"), b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>").unwrap();

        let jpg_loaded = load_image_uri_with_asset_dir("photo.JPG", Some(&base)).unwrap();
        assert_eq!((jpg_loaded.width, jpg_loaded.height), (2, 2));
        let bmp_loaded = load_image_uri_with_asset_dir("icon_no_ext", Some(&base)).unwrap();
        assert_eq!((bmp_loaded.width, bmp_loaded.height), (2, 2));
        assert!(load_image_uri_with_asset_dir("vector.svg", Some(&base)).is_none());

        // Oversized header dimensions (e.g. 8192x8192 BMP header) rejected BEFORE pixel decode.
        let mut bomb_bmp = vec![0u8; 54];
        bomb_bmp[0..2].copy_from_slice(b"BM");
        bomb_bmp[2..6].copy_from_slice(&(54u32).to_le_bytes());
        bomb_bmp[10..14].copy_from_slice(&(54u32).to_le_bytes());
        bomb_bmp[14..18].copy_from_slice(&(40u32).to_le_bytes());
        bomb_bmp[18..22].copy_from_slice(&(8192i32).to_le_bytes());
        bomb_bmp[22..26].copy_from_slice(&(8192i32).to_le_bytes());
        bomb_bmp[26..28].copy_from_slice(&(1u16).to_le_bytes());
        bomb_bmp[28..30].copy_from_slice(&(24u16).to_le_bytes());
        assert!(decode_raster_rgba(&bomb_bmp, Some(ImageFormatHint::Bmp)).is_none());
        let bomb_uri = format!("data:image/bmp;base64,{}", encode_b64(&bomb_bmp));
        assert!(load_image_uri(&bomb_uri).is_none());

        // Crafted ~40-byte GIF: 1x1 logical screen descriptor + 5600x5600 first image descriptor
        // (would allocate ~125 MiB if unchecked) must be rejected without decoding pixels.
        let mut bomb_gif = Vec::new();
        bomb_gif.extend_from_slice(b"GIF89a");
        bomb_gif.extend_from_slice(&1u16.to_le_bytes()); // logical screen width = 1
        bomb_gif.extend_from_slice(&1u16.to_le_bytes()); // logical screen height = 1
        bomb_gif.push(0x00); // no GCT
        bomb_gif.push(0x00); // background color
        bomb_gif.push(0x00); // pixel aspect ratio
        bomb_gif.push(0x2C); // Image Descriptor
        bomb_gif.extend_from_slice(&0u16.to_le_bytes()); // left
        bomb_gif.extend_from_slice(&0u16.to_le_bytes()); // top
        bomb_gif.extend_from_slice(&5600u16.to_le_bytes()); // frame width = 5600
        bomb_gif.extend_from_slice(&5600u16.to_le_bytes()); // frame height = 5600
        bomb_gif.push(0x00); // no LCT
        bomb_gif.push(0x02); // LZW min code size
        bomb_gif.push(0x00); // empty data sub-blocks
        bomb_gif.push(0x3B); // trailer
        assert!(decode_raster_rgba(&bomb_gif, Some(ImageFormatHint::Gif)).is_none());
        assert!(decode_raster_rgba(&bomb_gif, None).is_none());
        let bomb_gif_uri = format!("data:image/gif;base64,{}", encode_b64(&bomb_gif));
        assert!(load_image_uri(&bomb_gif_uri).is_none());

        let _ = std::fs::remove_dir_all(&base);
    }
}
