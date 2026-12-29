//! Pure-Rust `WebMeasure` implementing `thing_core::layout::Measure` via `harfrust`,
//! `icu_segmenter`, `icu_properties`, `unicode-bidi`, and `unicode-segmentation`.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use harfrust::font::{Blob, Font};
use harfrust::{Buffer, Direction, Feature, Script as HbScript, ShapeOptions, ShaperFont, Tag};
use icu_properties::props::Script;
use icu_properties::script::{ScriptWithExtensions, ScriptWithExtensionsBorrowed};
use icu_properties::{PropertyNamesShort, PropertyNamesShortBorrowed};
use icu_segmenter::options::LineBreakOptions;
use icu_segmenter::{LineSegmenter, LineSegmenterBorrowed};
use thing_core::bind::Bound;
use thing_core::layout::{
    Avail, Constraint, FontAxis, FontFeature, FontId, FontTag, Glyph, Leaf, Measure, Run, Stop,
    TextDir, TextLayout, TextLine, TextRequest, TextRunSpan,
};
use thing_core::theme::Theme;
use unicode_bidi::{BidiClass, BidiInfo, Level, bidi_class};
use unicode_segmentation::UnicodeSegmentation;

use crate::glyphs::BoundedCache;

pub const MAX_VARIED_ENTRIES: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FaceId(pub u32);

/// Quantized axis tag/value pair (1/16 unit, sorted ascending by tag, last-writer-wins).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct QuantizedAxis {
    pub tag: FontTag,
    pub q_value: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct QuantizedAxes(Vec<QuantizedAxis>);

impl QuantizedAxes {
    pub fn from_axes(axes: &[FontAxis]) -> Result<Self, FontError> {
        let mut indexed: Vec<(FontTag, Reverse<usize>, i32)> = Vec::with_capacity(axes.len());
        for (idx, axis) in axes.iter().enumerate() {
            if !axis.value.is_finite() {
                return Err(FontError::InvalidAxis);
            }
            let normalized = if axis.value == 0.0 { 0.0 } else { axis.value };
            let scaled = (f64::from(normalized) * 16.0).round();
            if scaled < f64::from(i32::MIN) || scaled > f64::from(i32::MAX) {
                return Err(FontError::InvalidAxis);
            }
            indexed.push((axis.tag, Reverse(idx), scaled as i32));
        }
        indexed.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        indexed.dedup_by(|a, b| a.0 == b.0);
        Ok(Self(
            indexed
                .into_iter()
                .map(|(tag, _, q_value)| QuantizedAxis { tag, q_value })
                .collect(),
        ))
    }

    pub fn as_slice(&self) -> &[QuantizedAxis] {
        &self.0
    }

    pub fn to_font_axes(&self) -> Vec<FontAxis> {
        self.0
            .iter()
            .map(|qa| FontAxis { tag: qa.tag, value: (qa.q_value as f32) / 16.0 })
            .collect()
    }
}

/// Merge base font axes with overrides using last-writer-wins per tag.
pub fn merge_axes(base: &[FontAxis], overrides: &[FontAxis]) -> Result<Vec<FontAxis>, FontError> {
    let mut combined = Vec::with_capacity(base.len() + overrides.len());
    combined.extend_from_slice(base);
    combined.extend_from_slice(overrides);
    Ok(QuantizedAxes::from_axes(&combined)?.to_font_axes())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontMetrics {
    pub upem: u16,
    pub ascender: f32,
    pub descender: f32,
    pub line_gap: f32,
    pub cap_height: f32,
    pub x_height: f32,
}

impl FontMetrics {
    fn from_font(font: &Font) -> Self {
        let m = font.metrics();
        let upem = m.units_per_em;
        let line_box = if m.use_typo_metrics {
            m.typo_line.or(m.hhea_line)
        } else {
            m.hhea_line.or(m.typo_line)
        };
        let (ascender, descender, line_gap) = match line_box {
            Some(lb) => (lb.ascender.to_f32(), lb.descender.to_f32(), lb.line_gap.to_f32()),
            None => match m.win_line {
                Some(wl) => (wl.ascender.to_f32(), wl.descender.to_f32(), 0.0),
                None => (f32::from(upem) * 0.8, -(f32::from(upem) * 0.2), 0.0),
            },
        };
        let cap_height = m.cap_height.map_or(ascender * 0.7, |v| v.to_f32());
        let x_height = m.x_height.map_or(ascender * 0.5, |v| v.to_f32());
        Self { upem, ascender, descender, line_gap, cap_height, x_height }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShapedGlyph {
    pub glyph_id: u32,
    pub cluster: u32,
    pub x_adv: i32,
    pub y_adv: i32,
    pub x_off: i32,
    pub y_off: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontError {
    InvalidFont,
    InvalidAxis,
    InvalidSize,
    InvalidFeature,
    UnknownFace(FaceId),
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFont => f.write_str("empty or unparseable font data"),
            Self::InvalidAxis => f.write_str("font variation axis must be finite and in range"),
            Self::InvalidSize => f.write_str("font size must be finite and positive"),
            Self::InvalidFeature => f.write_str("font feature range invalid"),
            Self::UnknownFace(id) => write!(f, "unknown font face id {}", id.0),
        }
    }
}

impl std::error::Error for FontError {}

struct FaceEntry {
    bytes: Arc<Vec<u8>>,
    base_font: Font,
    upem: u16,
}

struct VariedEntry {
    font: Font,
    metrics: FontMetrics,
}

#[derive(Default)]
struct FontStore {
    faces: Vec<FaceEntry>,
    varied: BoundedCache<(FaceId, QuantizedAxes), VariedEntry, MAX_VARIED_ENTRIES>,
}

impl FontStore {
    fn register_face(&mut self, bytes: Vec<u8>) -> Result<FaceId, FontError> {
        if bytes.is_empty() {
            return Err(FontError::InvalidFont);
        }
        if let Some((idx, _)) = self
            .faces
            .iter()
            .enumerate()
            .find(|(_, f)| f.bytes.as_slice() == bytes.as_slice())
        {
            return Ok(FaceId(idx as u32));
        }
        let arc: Arc<Vec<u8>> = Arc::new(bytes);
        let blob: Arc<dyn AsRef<[u8]> + Send + Sync> = arc.clone();
        let font = Font::new(Blob::Shared(blob), 0).ok_or(FontError::InvalidFont)?;
        let raw_upem = font.metrics().raw_units_per_em;
        if raw_upem == 0 {
            return Err(FontError::InvalidFont);
        }
        let upem = font.units_per_em();
        let id = FaceId(self.faces.len() as u32);
        self.faces.push(FaceEntry { bytes: arc, base_font: font, upem });
        Ok(id)
    }

    fn face_upem(&self, face: FaceId) -> Result<u16, FontError> {
        self.faces
            .get(face.0 as usize)
            .map(|f| f.upem)
            .ok_or(FontError::UnknownFace(face))
    }

    fn face_bytes(&self, face: FaceId) -> Option<&[u8]> {
        self.faces.get(face.0 as usize).map(|f| f.bytes.as_slice())
    }

    fn get_or_build(&mut self, face: FaceId, axes: &[FontAxis]) -> Result<&VariedEntry, FontError> {
        let q_axes = QuantizedAxes::from_axes(axes)?;
        let key = (face, q_axes.clone());
        let faces = &self.faces;
        self.varied.get_or_try_insert_with(key, || {
            let base = &faces
                .get(face.0 as usize)
                .ok_or(FontError::UnknownFace(face))?
                .base_font;
            let font = if q_axes.as_slice().is_empty() {
                base.clone()
            } else {
                base.instance_builder()
                    .variations(q_axes.as_slice().iter().map(|qa| {
                        (Tag::from_be_bytes(qa.tag.0), (qa.q_value as f32) / 16.0)
                    }))
                    .build()
            };
            let metrics = FontMetrics::from_font(&font);
            Ok(VariedEntry { font, metrics })
        })
    }

    fn font_metrics(&mut self, face: FaceId, axes: &[FontAxis]) -> Result<FontMetrics, FontError> {
        Ok(self.get_or_build(face, axes)?.metrics)
    }

    fn nominal_glyph(&self, face: FaceId, ch: char) -> Result<Option<u32>, FontError> {
        let entry = self
            .faces
            .get(face.0 as usize)
            .ok_or(FontError::UnknownFace(face))?;
        Ok(entry.base_font.charmap().map_unicode(ch).map(|g| g.to_u32()))
    }

    #[allow(clippy::too_many_arguments)]
    fn shape_utf8(
        &mut self,
        face: FaceId,
        axes: &[FontAxis],
        text: &str,
        dir: TextDir,
        script: FontTag,
        features: &[FontFeature],
        buf: &mut Buffer,
        out: &mut Vec<ShapedGlyph>,
    ) -> Result<(), FontError> {
        out.clear();
        if text.is_empty() {
            return Ok(());
        }
        let entry = self.get_or_build(face, axes)?;
        let shaper_font = ShaperFont::new(&entry.font);

        buf.clear();
        buf.push_str(text);
        buf.set_direction(match dir {
            TextDir::Ltr => Direction::LeftToRight,
            TextDir::Rtl => Direction::RightToLeft,
        });
        buf.set_script(HbScript::from_iso15924_tag(Tag::from_be_bytes(script.0)));
        buf.guess_segment_properties();

        let hb_feats: Vec<Feature> = features
            .iter()
            .map(|f| Feature {
                tag: Tag::from_be_bytes(f.tag.0),
                value: f.value,
                start: f.start,
                end: f.end,
            })
            .collect();

        let _ = harfrust::shape(&shaper_font, buf, ShapeOptions::new().features(&hb_feats));

        let infos = buf.glyph_infos();
        let positions = buf.glyph_positions();
        out.reserve(infos.len());
        for (info, pos) in infos.iter().zip(positions.iter()) {
            out.push(ShapedGlyph {
                glyph_id: info.glyph_id,
                cluster: info.cluster,
                x_adv: pos.x_advance,
                y_adv: pos.y_advance,
                x_off: pos.x_offset,
                y_off: pos.y_offset,
            });
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FallbackFont {
    pub face: FaceId,
    pub axes: Option<Vec<FontAxis>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FontFallbackChain {
    entries: Vec<FallbackFont>,
}

impl FontFallbackChain {
    pub fn new() -> Self {
        Self { entries: Vec::new() }
    }

    pub fn push_inheriting(&mut self, face: FaceId) {
        self.entries.push(FallbackFont { face, axes: None });
    }

    pub fn push_pinned(&mut self, face: FaceId, axes: &[FontAxis]) -> Result<(), FontError> {
        let _ = QuantizedAxes::from_axes(axes)?;
        self.entries.push(FallbackFont { face, axes: Some(axes.to_vec()) });
        Ok(())
    }

    pub fn entries(&self) -> &[FallbackFont] {
        &self.entries
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RichSpan<'a> {
    pub text: &'a str,
    pub face: FaceId,
    pub size_px: f32,
    pub axes: &'a [FontAxis],
    pub features: &'a [FontFeature],
}

#[derive(Clone, Copy, Debug)]
pub struct ShapeParagraph<'a> {
    pub spans: &'a [RichSpan<'a>],
    pub wrap_width: Option<f32>,
    pub max_lines: Option<u32>,
    pub base_dir: Option<TextDir>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextLineMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
    pub cap_height: f32,
    pub x_height: f32,
    pub baseline_y: f32,
    pub line_height: f32,
}

impl TextLineMetrics {
    fn from_font_metrics(m: FontMetrics, size_px: f32) -> Self {
        let scale = size_px / f32::from(m.upem);
        let ascent = m.ascender * scale;
        let descent = m.descender * scale;
        let line_gap = m.line_gap.max(0.0) * scale;
        let cap_height = m.cap_height * scale;
        let x_height = m.x_height * scale;
        Self {
            ascent,
            descent,
            line_gap,
            cap_height,
            x_height,
            baseline_y: ascent + line_gap * 0.5,
            line_height: ascent - descent + line_gap,
        }
    }

    fn merge(&mut self, other: Self) {
        self.ascent = self.ascent.max(other.ascent);
        self.descent = self.descent.min(other.descent);
        self.line_gap = self.line_gap.max(other.line_gap);
        self.cap_height = self.cap_height.max(other.cap_height);
        self.x_height = self.x_height.max(other.x_height);
        self.baseline_y = self.ascent + self.line_gap * 0.5;
        self.line_height = self.ascent - self.descent + self.line_gap;
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapedLineGlyph {
    pub glyph_id: u32,
    pub cluster: u32,
    pub x: f32,
    pub y: f32,
    pub advance: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShapedRun {
    pub span_index: usize,
    pub face: FaceId,
    pub axes: QuantizedAxes,
    pub size_px: f32,
    pub dir: TextDir,
    pub source: (u32, u32),
    pub x_offset: f32,
    pub advance: f32,
    pub glyphs: Vec<ShapedLineGlyph>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShapedLine {
    pub y: f32,
    pub metrics: TextLineMetrics,
    pub source: (u32, u32),
    pub base_dir: TextDir,
    pub width: f32,
    pub x_origin: f32,
    pub runs: Vec<ShapedRun>,
    pub stops: Vec<Stop>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShapedParagraph {
    pub width: f32,
    pub height: f32,
    pub lines: Vec<ShapedLine>,
}

#[derive(Clone)]
struct RegisteredFont {
    face: FaceId,
    q_axes: QuantizedAxes,
    axes: Vec<FontAxis>,
}

#[derive(Clone, Debug, PartialEq)]
struct ResolvedStyle {
    font: FontId,
    size: f32,
    axes: Vec<FontAxis>,
    features: Vec<FontFeature>,
}

pub struct WebMeasure {
    store: FontStore,
    fonts: Vec<RegisteredFont>,
    styles: BTreeMap<String, ResolvedStyle>,
    theme_errors: Vec<(String, FontError)>,
    fallback: FontFallbackChain,
    shape_buffer: Buffer,
    shape_scratch: Vec<ShapedGlyph>,
}

impl Default for WebMeasure {
    fn default() -> Self {
        Self::new()
    }
}

impl WebMeasure {
    pub fn new() -> Self {
        let mut measure = Self {
            store: FontStore::default(),
            fonts: Vec::new(),
            styles: BTreeMap::new(),
            theme_errors: Vec::new(),
            fallback: FontFallbackChain::new(),
            shape_buffer: Buffer::new(),
            shape_scratch: Vec::new(),
        };
        measure.set_theme(&Theme::std());
        measure
    }

    pub fn theme_errors(&self) -> &[(String, FontError)] {
        &self.theme_errors
    }

    /// Register raw font bytes (Arc-backed, zero per-call cloning) at default variation axes.
    /// Returns `None` if `bytes` is empty or unparseable.
    pub fn register_font(&mut self, bytes: Vec<u8>) -> Option<FontId> {
        self.register_font_with_axes(bytes, &[]).ok()
    }

    /// Register raw font bytes with explicit variation coordinates and assign a deterministic
    /// [`FontId`] (deduplicating identical `(FaceId, QuantizedAxes)`).
    pub fn register_font_with_axes(
        &mut self,
        bytes: Vec<u8>,
        axes: &[FontAxis],
    ) -> Result<FontId, FontError> {
        let q_axes = QuantizedAxes::from_axes(axes)?;
        let face = self.store.register_face(bytes)?;
        if let Some((idx, _)) = self
            .fonts
            .iter()
            .enumerate()
            .find(|(_, f)| f.face == face && f.q_axes == q_axes)
        {
            return Ok(FontId(idx as u32));
        }
        let id = FontId(self.fonts.len() as u32);
        self.fonts.push(RegisteredFont {
            face,
            q_axes: q_axes.clone(),
            axes: q_axes.to_font_axes(),
        });
        Ok(id)
    }

    pub fn font_data(&self, id: FontId) -> Option<(&[u8], &[FontAxis])> {
        let reg = self.fonts.get(id.0 as usize)?;
        let bytes = self.store.face_bytes(reg.face)?;
        Some((bytes, reg.axes.as_slice()))
    }

    pub fn font_face(&self, id: FontId) -> Option<(FaceId, &QuantizedAxes)> {
        self.fonts.get(id.0 as usize).map(|f| (f.face, &f.q_axes))
    }

    pub fn set_fallback_chain(&mut self, chain: FontFallbackChain) {
        self.fallback = chain;
    }

    pub fn fallback_chain(&self) -> &FontFallbackChain {
        &self.fallback
    }

    pub fn font_line_metrics(
        &mut self,
        face: FaceId,
        axes: &[FontAxis],
        size_px: f32,
    ) -> Result<TextLineMetrics, FontError> {
        if !size_px.is_finite() || size_px <= 0.0 {
            return Err(FontError::InvalidSize);
        }
        let m = self.store.font_metrics(face, axes)?;
        Ok(TextLineMetrics::from_font_metrics(m, size_px))
    }

    pub fn shape_paragraph(&mut self, req: &ShapeParagraph<'_>) -> Result<ShapedParagraph, FontError> {
        self.shape_paragraph_inner(req, false, true)
    }

    /// Shape `request` within `width` logical px and return positioned `TextLine` glyph runs.
    pub fn glyphs(&mut self, request: &TextRequest, width: f32) -> Vec<TextLine> {
        let (_, lines) = self.measure_text_impl(
            request.text,
            request.style_token,
            request.wrap,
            request.max_lines,
            request.axes,
            request.features,
            Avail::Definite(width),
            Some(request.geometry),
        );
        lines
    }

    /// Caret rectangle `(x, y, w, h)` in text-local coordinates for UTF-8 `byte` offset.
    pub fn caret_rect(&self, layout: &TextLayout, byte: usize, caret_w: f32) -> Option<(f32, f32, f32, f32)> {
        let lines = &layout.lines;
        if lines.is_empty() {
            return None;
        }
        let found = lines
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, l)| l.stops.iter().rfind(|s| s.byte as usize == byte).map(|s| (i, s)))
            .or_else(|| {
                lines
                    .iter()
                    .enumerate()
                    .rev()
                    .find_map(|(i, l)| l.stops.iter().rfind(|s| (s.byte as usize) <= byte).map(|s| (i, s)))
            })
            .or_else(|| lines.iter().enumerate().find_map(|(i, l)| l.stops.first().map(|s| (i, s))));
        let (idx, stop) = found?;
        let line = &lines[idx];
        Some((stop.x, line.y, caret_w, line.height))
    }

    /// UTF-8 byte offset nearest to text-local `(x, y)`.
    pub fn hit_test(&self, layout: &TextLayout, x: f32, y: f32) -> usize {
        let lines = &layout.lines;
        if lines.is_empty() {
            return 0;
        }
        let idx = if !y.is_finite() || y < lines[0].y {
            0
        } else {
            lines
                .iter()
                .position(|l| y < l.y + l.height)
                .unwrap_or(lines.len() - 1)
        };
        let stops = &lines[idx].stops;
        let usable = if idx + 1 < lines.len()
            && stops.len() > 1
            && stops.last().is_some_and(|s| s.byte == lines[idx + 1].source.0)
        {
            &stops[..stops.len() - 1]
        } else {
            stops.as_slice()
        };
        usable
            .iter()
            .min_by(|a, b| {
                let da = (a.x - x).abs();
                let db = (b.x - x).abs();
                da.total_cmp(&db).then_with(|| a.byte.cmp(&b.byte))
            })
            .map_or(lines[idx].source.0 as usize, |s| s.byte as usize)
    }

    fn resolve_style(&self, token: &str) -> Option<&ResolvedStyle> {
        self.styles.get(token)
    }

    fn line_height(&mut self, style_token: &str) -> f32 {
        let (font_id, font_size, style_axes) = match self.resolve_style(style_token) {
            Some(s) => (s.font, s.size, s.axes.clone()),
            None => (FontId(0), 16.0, Vec::new()),
        };
        if let Some(reg) = self.fonts.get(font_id.0 as usize).cloned() {
            let merged_axes = merge_axes(&reg.axes, &style_axes).unwrap_or_else(|_| reg.axes.clone());
            if let Ok(metrics) = self.font_line_metrics(reg.face, &merged_axes, font_size) {
                return metrics.line_height;
            }
        }
        font_size
    }

    fn fallback_lines(
        text: &str,
        font_id: FontId,
        font_size: f32,
        cap: usize,
        collect_lines: bool,
        boundaries: Option<&BTreeSet<u32>>,
    ) -> ((f32, f32), Vec<TextLine>) {
        if cap == 0 {
            return ((0.0, 0.0), Vec::new());
        }
        let paragraphs = split_hard_paragraphs(text);
        let count = paragraphs.len().min(cap);
        let total_h = count as f32 * font_size;
        let mut lines = Vec::new();
        if collect_lines {
            for (idx, p) in paragraphs.into_iter().take(cap).enumerate() {
                let start_u32 = p.full_range.start as u32;
                let end_u32 = p.full_range.end as u32;
                let stops = match boundaries {
                    Some(boundaries) => {
                        let mut out: Vec<Stop> = boundaries
                            .range(start_u32..end_u32)
                            .map(|&byte| Stop { byte, x: 0.0 })
                            .collect();
                        if !p.has_hard_break && p.full_range.end == text.len() {
                            out.push(Stop { byte: end_u32, x: 0.0 });
                        }
                        out
                    }
                    None => Vec::new(),
                };
                lines.push(TextLine {
                    y: idx as f32 * font_size,
                    height: font_size,
                    run: Run::Glyphs { font: font_id, size: font_size, glyphs: Vec::new() },
                    source: (start_u32, end_u32),
                    stops,
                    spans: Vec::new(),
                });
            }
        }
        ((0.0, total_h), lines)
    }

    fn shape_paragraph_inner(
        &mut self,
        req: &ShapeParagraph<'_>,
        min_content: bool,
        collect_stops: bool,
    ) -> Result<ShapedParagraph, FontError> {
        for fb in self.fallback.entries() {
            let _ = self.store.face_upem(fb.face)?;
            if let Some(axes) = &fb.axes {
                let _ = QuantizedAxes::from_axes(axes)?;
            }
        }
        for span in req.spans {
            let _ = self.store.face_upem(span.face)?;
            if !span.size_px.is_finite() || span.size_px <= 0.0 {
                return Err(FontError::InvalidSize);
            }
            let _ = QuantizedAxes::from_axes(span.axes)?;
            for feat in span.features {
                if feat.start > feat.end {
                    return Err(FontError::InvalidFeature);
                }
            }
        }

        if req.spans.is_empty() || req.max_lines == Some(0) {
            return Ok(ShapedParagraph::default());
        }

        let total_cap: usize = req.spans.iter().map(|s| s.text.len()).sum();
        let mut full_text = String::with_capacity(total_cap);
        let mut span_ranges: Vec<(usize, usize)> = Vec::with_capacity(req.spans.len());
        for span in req.spans {
            let start = full_text.len();
            full_text.push_str(span.text);
            let end = full_text.len();
            span_ranges.push((start, end));
        }

        let effective_wrap = if min_content {
            None
        } else {
            match req.wrap_width {
                Some(w) if w.is_finite() => Some(w.max(0.0)),
                _ => None,
            }
        };
        let cap = req.max_lines.map_or(usize::MAX, |n| n as usize);

        let mut variants: Vec<ResolvedVariant> = Vec::new();
        let mut span_variants: Vec<usize> = Vec::with_capacity(req.spans.len());
        let mut span_fb_variants: Vec<Vec<usize>> = Vec::with_capacity(req.spans.len());

        let fallback_entries = self.fallback.entries().to_vec();
        for span in req.spans {
            let primary_idx = intern_variant(&mut variants, &self.store, span.face, span.axes)?;
            span_variants.push(primary_idx);
            let mut fb_idxs = Vec::with_capacity(fallback_entries.len());
            for fb in &fallback_entries {
                let fb_axes = fb.axes.as_deref().unwrap_or(span.axes);
                let idx = intern_variant(&mut variants, &self.store, fb.face, fb_axes)?;
                fb_idxs.push(idx);
            }
            span_fb_variants.push(fb_idxs);
        }

        let hard_paras = split_hard_paragraphs(&full_text);
        let swe = ScriptWithExtensions::new();
        let prop_names = PropertyNamesShort::<Script>::new();
        let segmenter = LineSegmenter::new_dictionary(LineBreakOptions::default());

        let mut prev_para_rtl = false;
        let mut shaped_lines: Vec<ShapedLine> = Vec::new();
        let mut line_hanging_ws: Vec<f32> = Vec::new();
        let mut computed_min_w = 0.0f32;
        let mut pending_min_paragraphs: Vec<PreparedParagraph<'_>> = Vec::new();

        for para in &hard_paras {
            let para_content = &full_text[para.content_range.clone()];
            let para_global_start = para.content_range.start;

            let explicit_level = match req.base_dir {
                Some(TextDir::Ltr) => Some(Level::ltr()),
                Some(TextDir::Rtl) => Some(Level::rtl()),
                None => {
                    if para_content.is_empty() {
                        Some(if prev_para_rtl { Level::rtl() } else { Level::ltr() })
                    } else {
                        None
                    }
                }
            };

            if para_content.is_empty() {
                let base_dir = match explicit_level {
                    Some(l) if l.is_rtl() => TextDir::Rtl,
                    _ => TextDir::Ltr,
                };
                if min_content {
                    pending_min_paragraphs.push(PreparedParagraph::Empty {
                        global_start: para.full_range.start as u32,
                        global_end: para.full_range.end as u32,
                        base_dir,
                    });
                } else if shaped_lines.len() < cap {
                    let span_idx = span_index_for_byte(&span_ranges, para.full_range.start);
                    let var = &variants[span_variants[span_idx]];
                    let fm = self.store.font_metrics(var.face, &var.axes)?;
                    let metrics = TextLineMetrics::from_font_metrics(fm, req.spans[span_idx].size_px);
                    let byte = para.full_range.start as u32;
                    shaped_lines.push(ShapedLine {
                        y: 0.0,
                        metrics,
                        source: (byte, para.full_range.end as u32),
                        base_dir,
                        width: 0.0,
                        x_origin: 0.0,
                        runs: Vec::new(),
                        stops: if collect_stops { vec![Stop { byte, x: 0.0 }] } else { Vec::new() },
                    });
                    line_hanging_ws.push(0.0);
                }
                continue;
            }

            let bidi = BidiInfo::new(para_content, explicit_level);
            debug_assert_eq!(bidi.paragraphs.len(), 1);
            let bidi_para = &bidi.paragraphs[0];
            let base_dir = if bidi_para.level.is_rtl() {
                TextDir::Rtl
            } else {
                TextDir::Ltr
            };
            if req.base_dir.is_none() {
                prev_para_rtl = base_dir == TextDir::Rtl;
            }

            let char_scripts = resolve_paragraph_scripts(para_content, swe, prop_names);

            let mut clusters: Vec<ClusterInfo> = Vec::new();
            let mut char_cursor = 0usize;
            for (g_start, g_str) in para_content.grapheme_indices(true) {
                let g_end = g_start + g_str.len();
                let global_start = para_global_start + g_start;
                let global_end = para_global_start + g_end;
                let span_index = span_index_for_byte(&span_ranges, global_start);

                while char_cursor < char_scripts.len() && char_scripts[char_cursor].0 < g_start {
                    char_cursor += 1;
                }
                let mut script_tag = FontTag(*b"Latn");
                let mut found_non_ignorable_script = false;
                let mut scan = char_cursor;
                while scan < char_scripts.len() && char_scripts[scan].0 < g_end {
                    let (_, ch, tag) = char_scripts[scan];
                    if scan == char_cursor {
                        script_tag = tag;
                    }
                    if !is_default_ignorable(ch) && !found_non_ignorable_script {
                        script_tag = tag;
                        found_non_ignorable_script = true;
                    }
                    scan += 1;
                }
                char_cursor = scan;

                let is_line_sep = g_str == "\u{2028}";
                let is_whitespace = !is_line_sep && g_str.chars().all(is_hanging_whitespace);

                let variant_idx = if is_line_sep {
                    span_variants[span_index]
                } else {
                    resolve_cluster_variant(
                        &self.store,
                        &variants,
                        span_variants[span_index],
                        &span_fb_variants[span_index],
                        g_str,
                    )?
                };

                clusters.push(ClusterInfo {
                    para_range: g_start..g_end,
                    global_range: (global_start as u32, global_end as u32),
                    span_index,
                    bidi_level: bidi.levels[g_start],
                    script_tag,
                    variant_idx,
                    advance: 0.0,
                    is_whitespace,
                    is_line_sep,
                });
            }

            shape_clusters_logical(
                &mut self.store,
                &mut self.shape_buffer,
                &mut self.shape_scratch,
                para_content,
                para_global_start,
                req.spans,
                &span_ranges,
                &variants,
                &mut clusters,
            )?;

            if min_content {
                let seg_min = max_unbreakable_width(para_content, &clusters, segmenter);
                computed_min_w = computed_min_w.max(seg_min);
                pending_min_paragraphs.push(PreparedParagraph::Text {
                    para_content,
                    para_global_start,
                    para_full_end: para.full_range.end,
                    has_hard_break: para.has_hard_break,
                    base_dir,
                    bidi,
                    clusters,
                });
            } else if shaped_lines.len() < cap {
                let broken = break_paragraph_lines(
                    para_content,
                    para_global_start,
                    para.full_range.end,
                    para.has_hard_break,
                    &clusters,
                    segmenter,
                    effective_wrap,
                );
                let remaining = cap - shaped_lines.len();
                for line in broken.into_iter().take(remaining) {
                    let (shaped, hanging_w) = build_shaped_line(
                        &mut self.store,
                        &mut self.shape_buffer,
                        &mut self.shape_scratch,
                        &full_text,
                        para_content,
                        para_global_start,
                        &bidi,
                        bidi_para,
                        base_dir,
                        req.spans,
                        &span_ranges,
                        &span_variants,
                        &variants,
                        &clusters,
                        &line,
                        collect_stops,
                    )?;
                    shaped_lines.push(shaped);
                    line_hanging_ws.push(hanging_w);
                }
            }
        }

        if min_content {
            let wrap_w = Some(computed_min_w);
            for prep in pending_min_paragraphs {
                if shaped_lines.len() >= cap {
                    break;
                }
                match prep {
                    PreparedParagraph::Empty { global_start, global_end, base_dir } => {
                        let span_idx = span_index_for_byte(&span_ranges, global_start as usize);
                        let var = &variants[span_variants[span_idx]];
                        let fm = self.store.font_metrics(var.face, &var.axes)?;
                        let metrics = TextLineMetrics::from_font_metrics(fm, req.spans[span_idx].size_px);
                        shaped_lines.push(ShapedLine {
                            y: 0.0,
                            metrics,
                            source: (global_start, global_end),
                            base_dir,
                            width: 0.0,
                            x_origin: 0.0,
                            runs: Vec::new(),
                            stops: if collect_stops { vec![Stop { byte: global_start, x: 0.0 }] } else { Vec::new() },
                        });
                        line_hanging_ws.push(0.0);
                    }
                    PreparedParagraph::Text {
                        para_content,
                        para_global_start,
                        para_full_end,
                        has_hard_break,
                        base_dir,
                        bidi,
                        clusters,
                    } => {
                        let bidi_para = &bidi.paragraphs[0];
                        let broken = break_paragraph_lines(
                            para_content,
                            para_global_start,
                            para_full_end,
                            has_hard_break,
                            &clusters,
                            segmenter,
                            wrap_w,
                        );
                        let remaining = cap - shaped_lines.len();
                        for line in broken.into_iter().take(remaining) {
                            let (shaped, hanging_w) = build_shaped_line(
                                &mut self.store,
                                &mut self.shape_buffer,
                                &mut self.shape_scratch,
                                &full_text,
                                para_content,
                                para_global_start,
                                &bidi,
                                bidi_para,
                                base_dir,
                                req.spans,
                                &span_ranges,
                                &span_variants,
                                &variants,
                                &clusters,
                                &line,
                                collect_stops,
                            )?;
                            shaped_lines.push(shaped);
                            line_hanging_ws.push(hanging_w);
                        }
                    }
                }
            }
        }

        let max_line_w = shaped_lines.iter().map(|l| l.width).fold(0.0f32, f32::max);
        let align_w = if min_content {
            computed_min_w.max(max_line_w)
        } else {
            effective_wrap.unwrap_or(max_line_w)
        };
        let mut cur_y = 0.0f32;
        for (line, hanging_w) in shaped_lines.iter_mut().zip(line_hanging_ws.iter().copied()) {
            line.y = cur_y;
            cur_y += line.metrics.line_height;
            line.x_origin = if line.base_dir == TextDir::Rtl {
                (align_w - line.width).max(0.0) - hanging_w
            } else {
                0.0
            };
            if line.x_origin != 0.0 {
                for run in &mut line.runs {
                    for g in &mut run.glyphs {
                        g.x += line.x_origin;
                    }
                }
                for stop in &mut line.stops {
                    stop.x += line.x_origin;
                }
            }
        }

        let total_width = if min_content {
            max_line_w.max(computed_min_w)
        } else {
            max_line_w
        };

        Ok(ShapedParagraph { width: total_width, height: cur_y, lines: shaped_lines })
    }

    #[allow(clippy::too_many_arguments)]
    fn measure_text_impl(
        &mut self,
        text: &str,
        style_token: &str,
        wrap: bool,
        max_lines: Option<u32>,
        node_axes: &[FontAxis],
        node_features: &[FontFeature],
        room: Avail,
        collect: Option<bool>,
    ) -> ((f32, f32), Vec<TextLine>) {
        let collect_lines = collect.is_some();
        let geometry = collect.unwrap_or(false);
        let (font_id, font_size, style_axes, style_features) = match self.resolve_style(style_token) {
            Some(s) => (s.font, s.size, s.axes.clone(), s.features.clone()),
            None => (FontId(0), 16.0, Vec::new(), Vec::new()),
        };
        let cap = max_lines.map_or(usize::MAX, |n| n as usize);
        let Some(reg) = self.fonts.get(font_id.0 as usize).cloned() else {
            let boundaries = (collect_lines && geometry).then(|| {
                text.grapheme_indices(true)
                    .map(|(i, _)| i as u32)
                    .chain(std::iter::once(text.len() as u32))
                    .collect()
            });
            return Self::fallback_lines(
                text,
                font_id,
                font_size,
                cap,
                collect_lines,
                boundaries.as_ref(),
            );
        };

        let min_content = wrap && room == Avail::MinContent;
        let wrap_width = if wrap {
            match room {
                Avail::Definite(w) if w.is_finite() => Some(w.max(0.0)),
                _ => None,
            }
        } else {
            None
        };

        let base = merge_axes(&reg.axes, &style_axes).unwrap_or_else(|_| reg.axes.clone());
        let merged_axes = merge_axes(&base, node_axes).unwrap_or(base);
        let mut features = style_features;
        features.extend(node_features.iter().filter(|f| f.start <= f.end).copied());
        let spans = [RichSpan {
            text,
            face: reg.face,
            size_px: font_size,
            axes: &merged_axes,
            features: &features,
        }];
        let req = ShapeParagraph {
            spans: &spans,
            wrap_width,
            max_lines,
            base_dir: None,
        };
        let shaped = match self.shape_paragraph_inner(&req, min_content, collect_lines && geometry) {
            Ok(s) => s,
            Err(_) => return ((0.0, 0.0), Vec::new()),
        };

        let lines = if collect_lines {
            shaped
                .lines
                .into_iter()
                .map(|line| {
                    let mut glyphs = Vec::new();
                    let mut spans = if geometry {
                        Vec::with_capacity(line.runs.len())
                    } else {
                        Vec::new()
                    };
                    for run in line.runs {
                        if geometry {
                            let a = line.x_origin + run.x_offset;
                            let b = a + run.advance;
                            spans.push(TextRunSpan {
                                dir: run.dir,
                                byte_range: run.source,
                                x_min: a.min(b),
                                x_max: a.max(b),
                            });
                        }
                        glyphs.extend(run.glyphs.into_iter().map(|g| Glyph {
                            id: g.glyph_id,
                            x: g.x,
                            y: g.y,
                        }));
                    }
                    TextLine {
                        y: line.y,
                        height: line.metrics.line_height,
                        run: Run::Glyphs { font: font_id, size: font_size, glyphs },
                        source: line.source,
                        stops: if geometry { line.stops } else { Vec::new() },
                        spans,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };

        ((shaped.width, shaped.height), lines)
    }
}

impl Measure for WebMeasure {
    fn set_theme(&mut self, theme: &Theme) {
        self.styles.clear();
        self.theme_errors.clear();
        for (token, style) in &theme.text {
            let font = style.font.unwrap_or(FontId(0));
            let size = if style.size.is_finite() && style.size > 0.0 {
                style.size
            } else {
                16.0
            };
            let axes = match QuantizedAxes::from_axes(&style.axes) {
                Ok(qa) => qa.to_font_axes(),
                Err(err) => {
                    self.theme_errors.push((token.clone(), err));
                    Vec::new()
                }
            };
            let features = if style.features.iter().all(|f| f.start <= f.end) {
                style.features.clone()
            } else {
                self.theme_errors.push((token.clone(), FontError::InvalidFeature));
                Vec::new()
            };
            self.styles.insert(
                token.clone(),
                ResolvedStyle { font, size, axes, features },
            );
        }
    }

    fn measure(&mut self, leaf: &Leaf, constraint: Constraint) -> (f32, f32) {
        match leaf {
            Leaf::Text { content, style_token, wrap, max_lines, axes, features, .. } => {
                let text = match content {
                    Bound::Text(text) => text.as_str(),
                    _ => "",
                };
                let room = constraint.known[0]
                    .map(Avail::Definite)
                    .unwrap_or(constraint.available[0]);
                let (size, _) = self.measure_text_impl(
                    text,
                    style_token,
                    *wrap,
                    *max_lines,
                    axes,
                    features,
                    room,
                    None,
                );
                size
            }
            Leaf::TextInput { multiline, .. } => {
                let lh = self
                    .line_height("thing.text")
                    .max(self.line_height("thing.text.placeholder"));
                if *multiline {
                    (200.0, (3.0 * lh + 5.0).ceil().max(72.0))
                } else {
                    (200.0, (lh + 5.0).ceil().max(24.0))
                }
            }
            Leaf::Select { .. } => {
                let lh = self.line_height("thing.text");
                (160.0, (lh + 5.0).ceil().max(24.0))
            }
            Leaf::Toggle { .. } => (40.0, 20.0),
            Leaf::Slider { .. } => (160.0, 20.0),
            Leaf::Image { asset, .. } => match asset {
                Bound::Asset(entry) => (entry.width.get() as f32, entry.height.get() as f32),
                _ => (0.0, 0.0),
            },
        }
    }

    fn text(&mut self, request: &TextRequest, width: f32) -> TextLayout {
        TextLayout { lines: self.glyphs(request, width) }
    }
}

// ============================================================================
// Internal 7-Stage Pipeline Helpers
// ============================================================================

struct HardParagraph {
    content_range: Range<usize>,
    full_range: Range<usize>,
    has_hard_break: bool,
}

#[derive(Clone)]
struct ResolvedVariant {
    face: FaceId,
    q_axes: QuantizedAxes,
    axes: Vec<FontAxis>,
    upem: u16,
}

struct ClusterInfo {
    para_range: Range<usize>,
    global_range: (u32, u32),
    span_index: usize,
    bidi_level: Level,
    script_tag: FontTag,
    variant_idx: usize,
    advance: f32,
    is_whitespace: bool,
    is_line_sep: bool,
}

struct BrokenLine {
    content_ci: Range<usize>,
    source: (u32, u32),
    has_hard_break: bool,
    newline_global: u32,
}

enum PreparedParagraph<'a> {
    Empty {
        global_start: u32,
        global_end: u32,
        base_dir: TextDir,
    },
    Text {
        para_content: &'a str,
        para_global_start: usize,
        para_full_end: usize,
        has_hard_break: bool,
        base_dir: TextDir,
        bidi: BidiInfo<'a>,
        clusters: Vec<ClusterInfo>,
    },
}

fn split_hard_paragraphs(text: &str) -> Vec<HardParagraph> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut para_start = 0usize;
    let mut idx = 0usize;

    while idx < text.len() {
        let ch = text[idx..].chars().next().expect("valid utf8");
        let ch_len = ch.len_utf8();
        let sep_len = match ch {
            '\r' if bytes.get(idx + 1) == Some(&b'\n') => Some(2),
            '\r' | '\n' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{0085}' | '\u{2029}' => {
                Some(ch_len)
            }
            _ if bidi_class(ch) == BidiClass::B => Some(ch_len),
            _ => None,
        };
        if let Some(sep_len) = sep_len {
            out.push(HardParagraph {
                content_range: para_start..idx,
                full_range: para_start..(idx + sep_len),
                has_hard_break: true,
            });
            idx += sep_len;
            para_start = idx;
        } else {
            idx += ch_len;
        }
    }

    out.push(HardParagraph {
        content_range: para_start..text.len(),
        full_range: para_start..text.len(),
        has_hard_break: false,
    });
    out
}

fn intern_variant(
    variants: &mut Vec<ResolvedVariant>,
    store: &FontStore,
    face: FaceId,
    axes: &[FontAxis],
) -> Result<usize, FontError> {
    let q_axes = QuantizedAxes::from_axes(axes)?;
    if let Some((idx, _)) = variants
        .iter()
        .enumerate()
        .find(|(_, v)| v.face == face && v.q_axes == q_axes)
    {
        return Ok(idx);
    }
    let upem = store.face_upem(face)?;
    let idx = variants.len();
    variants.push(ResolvedVariant {
        face,
        q_axes: q_axes.clone(),
        axes: q_axes.to_font_axes(),
        upem,
    });
    Ok(idx)
}

fn span_index_for_byte(span_ranges: &[(usize, usize)], byte: usize) -> usize {
    if let Some(idx) = span_ranges.iter().position(|&(s, e)| byte >= s && byte < e) {
        return idx;
    }
    span_ranges.len().saturating_sub(1)
}

fn is_common_or_inherited(s: Script) -> bool {
    s == Script::Common || s == Script::Inherited || s == Script::Unknown
}

fn is_hanging_whitespace(ch: char) -> bool {
    ch.is_whitespace() && !matches!(ch, '\u{00A0}' | '\u{2007}' | '\u{202F}')
}

fn is_default_ignorable(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '\u{200C}' | '\u{200D}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}'
        )
}

fn script_to_tag(
    script: Script,
    prop_names: PropertyNamesShortBorrowed<'_, Script>,
) -> FontTag {
    prop_names
        .get_locale_script(script)
        .and_then(|ls| <[u8; 4]>::try_from(ls.as_str().as_bytes()).ok())
        .map(FontTag)
        .unwrap_or(FontTag(*b"Latn"))
}

fn pick_forward_script(tail: &str, swe: ScriptWithExtensionsBorrowed<'_>) -> Script {
    let mut cands: Vec<Script> = Vec::new();
    for ch in tail.chars() {
        let set = swe.get_script_extensions_val(ch);
        if !set.iter().any(|s| !is_common_or_inherited(s)) {
            continue;
        }
        if cands.is_empty() {
            cands.extend(set.iter().filter(|&s| !is_common_or_inherited(s)));
        } else {
            if !cands.iter().any(|s| set.contains(s)) {
                break;
            }
            cands.retain(|s| set.contains(s));
        }
        if cands.len() == 1 {
            break;
        }
    }
    cands.first().copied().unwrap_or(Script::Latin)
}

fn resolve_paragraph_scripts(
    para_content: &str,
    swe: ScriptWithExtensionsBorrowed<'_>,
    prop_names: PropertyNamesShortBorrowed<'_, Script>,
) -> Vec<(usize, char, FontTag)> {
    let mut active = pick_forward_script(para_content, swe);
    let mut out = Vec::new();
    for (byte_idx, ch) in para_content.char_indices() {
        let set = swe.get_script_extensions_val(ch);
        if set.iter().any(|s| !is_common_or_inherited(s)) && !set.contains(&active) {
            active = pick_forward_script(&para_content[byte_idx..], swe);
        }
        out.push((byte_idx, ch, script_to_tag(active, prop_names)));
    }
    out
}

fn resolve_cluster_variant(
    store: &FontStore,
    variants: &[ResolvedVariant],
    primary_idx: usize,
    fb_idxs: &[usize],
    grapheme: &str,
) -> Result<usize, FontError> {
    let mut non_ignorables: [char; 8] = ['\0'; 8];
    let mut non_ig_len = 0usize;
    let mut extra_non_ignorables: Vec<char> = Vec::new();
    for ch in grapheme.chars().filter(|&c| !is_default_ignorable(c)) {
        if non_ig_len < non_ignorables.len() && extra_non_ignorables.is_empty() {
            non_ignorables[non_ig_len] = ch;
            non_ig_len += 1;
        } else {
            if extra_non_ignorables.is_empty() {
                extra_non_ignorables.extend_from_slice(&non_ignorables[..non_ig_len]);
            }
            extra_non_ignorables.push(ch);
        }
    }
    let slice: &[char] = if extra_non_ignorables.is_empty() {
        &non_ignorables[..non_ig_len]
    } else {
        &extra_non_ignorables
    };

    if slice.is_empty() {
        return Ok(primary_idx);
    }

    let candidates = std::iter::once(primary_idx).chain(fb_idxs.iter().copied());
    for cand in candidates.clone() {
        let v = &variants[cand];
        let mut all_ok = true;
        for &ch in slice {
            if store.nominal_glyph(v.face, ch)?.is_none() {
                all_ok = false;
                break;
            }
        }
        if all_ok {
            return Ok(cand);
        }
    }

    let base_ch = slice[0];
    for cand in candidates {
        let v = &variants[cand];
        if store.nominal_glyph(v.face, base_ch)?.is_some() {
            return Ok(cand);
        }
    }

    Ok(primary_idx)
}

fn slice_features(
    features: &[FontFeature],
    rel_start: u32,
    rel_end: u32,
    out: &mut Vec<FontFeature>,
) {
    out.clear();
    for f in features {
        if f.start == f.end || f.end <= rel_start || f.start >= rel_end {
            continue;
        }
        let start = f.start.saturating_sub(rel_start);
        let end = if f.end == u32::MAX {
            u32::MAX
        } else {
            f.end.min(rel_end) - rel_start
        };
        out.push(FontFeature { tag: f.tag, value: f.value, start, end });
    }
}

#[allow(clippy::too_many_arguments)]
fn shape_clusters_logical(
    store: &mut FontStore,
    buf: &mut Buffer,
    scratch: &mut Vec<ShapedGlyph>,
    para_content: &str,
    para_global_start: usize,
    spans: &[RichSpan<'_>],
    span_ranges: &[(usize, usize)],
    variants: &[ResolvedVariant],
    clusters: &mut [ClusterInfo],
) -> Result<(), FontError> {
    let mut feat_buf = Vec::new();
    let mut i = 0usize;
    while i < clusters.len() {
        if clusters[i].is_line_sep {
            clusters[i].advance = 0.0;
            i += 1;
            continue;
        }
        let span_index = clusters[i].span_index;
        let bidi_level = clusters[i].bidi_level;
        let script_tag = clusters[i].script_tag;
        let variant_idx = clusters[i].variant_idx;

        let mut end_ci = i + 1;
        while end_ci < clusters.len()
            && !clusters[end_ci].is_line_sep
            && clusters[end_ci].span_index == span_index
            && clusters[end_ci].bidi_level == bidi_level
            && clusters[end_ci].script_tag == script_tag
            && clusters[end_ci].variant_idx == variant_idx
        {
            end_ci += 1;
        }

        let para_start = clusters[i].para_range.start;
        let para_end = clusters[end_ci - 1].para_range.end;
        let sub_text = &para_content[para_start..para_end];
        let span_global_start = span_ranges[span_index].0;
        let rel_start = (para_global_start + para_start - span_global_start) as u32;
        let rel_end = (para_global_start + para_end - span_global_start) as u32;
        slice_features(spans[span_index].features, rel_start, rel_end, &mut feat_buf);

        let dir = if bidi_level.is_rtl() { TextDir::Rtl } else { TextDir::Ltr };
        let var = &variants[variant_idx];
        store.shape_utf8(
            var.face,
            &var.axes,
            sub_text,
            dir,
            script_tag,
            &feat_buf,
            buf,
            scratch,
        )?;
        let scale = spans[span_index].size_px / f32::from(var.upem);
        let sub_clusters = &mut clusters[i..end_ci];
        for g in scratch.iter() {
            let para_byte = para_start + (g.cluster as usize);
            let idx = sub_clusters
                .partition_point(|c| c.para_range.start <= para_byte)
                .saturating_sub(1);
            sub_clusters[idx].advance += (g.x_adv as f32) * scale;
        }
        i = end_ci;
    }
    Ok(())
}

fn non_hanging_width(clusters: &[ClusterInfo], start_ci: usize, end_ci: usize) -> f32 {
    let mut trimmed = end_ci;
    while trimmed > start_ci && clusters[trimmed - 1].is_whitespace {
        trimmed -= 1;
    }
    clusters[start_ci..trimmed].iter().map(|c| c.advance).sum()
}

fn uax14_break_clusters(
    para_content: &str,
    clusters: &[ClusterInfo],
    seg_ci_start: usize,
    seg_ci_end: usize,
    segmenter: LineSegmenterBorrowed<'_>,
) -> Vec<usize> {
    let seg_byte_start = clusters[seg_ci_start].para_range.start;
    let seg_byte_end = clusters[seg_ci_end - 1].para_range.end;
    let seg_slice = &para_content[seg_byte_start..seg_byte_end];

    let sub = &clusters[seg_ci_start..seg_ci_end];
    let mut breaks = Vec::new();
    for rel_byte in segmenter.segment_str(seg_slice) {
        if rel_byte == 0 {
            continue;
        }
        if rel_byte == seg_slice.len() {
            if breaks.last().copied() != Some(seg_ci_end) {
                breaks.push(seg_ci_end);
            }
            continue;
        }
        let abs_para_byte = seg_byte_start + rel_byte;
        let idx = sub.partition_point(|c| c.para_range.start < abs_para_byte);
        if idx < sub.len() && sub[idx].para_range.start == abs_para_byte {
            let ci = seg_ci_start + idx;
            if ci > seg_ci_start && breaks.last().copied() != Some(ci) {
                breaks.push(ci);
            }
        }
    }
    if breaks.last().copied() != Some(seg_ci_end) {
        breaks.push(seg_ci_end);
    }
    breaks
}

fn split_s_segments(clusters: &[ClusterInfo]) -> Vec<(Range<usize>, Option<usize>)> {
    let mut segments = Vec::new();
    let mut start = 0usize;
    for (i, c) in clusters.iter().enumerate() {
        if c.is_line_sep {
            segments.push((start..i, Some(i)));
            start = i + 1;
        }
    }
    segments.push((start..clusters.len(), None));
    segments
}

fn max_unbreakable_width(
    para_content: &str,
    clusters: &[ClusterInfo],
    segmenter: LineSegmenterBorrowed<'_>,
) -> f32 {
    let mut max_w = 0.0f32;
    for (seg_range, _) in split_s_segments(clusters) {
        if seg_range.is_empty() {
            continue;
        }
        let breaks = uax14_break_clusters(
            para_content,
            clusters,
            seg_range.start,
            seg_range.end,
            segmenter,
        );
        let mut prev = seg_range.start;
        for b in breaks {
            max_w = max_w.max(non_hanging_width(clusters, prev, b));
            prev = b;
        }
    }
    max_w
}

fn break_paragraph_lines(
    para_content: &str,
    para_global_start: usize,
    para_full_end: usize,
    has_hard_break: bool,
    clusters: &[ClusterInfo],
    segmenter: LineSegmenterBorrowed<'_>,
    effective_wrap: Option<f32>,
) -> Vec<BrokenLine> {
    let mut out = Vec::new();
    let segments = split_s_segments(clusters);
    let last_seg_idx = segments.len() - 1;

    for (seg_idx, (seg_range, sep_ci)) in segments.into_iter().enumerate() {
        let is_last_seg = seg_idx == last_seg_idx;
        let seg_end_global = match sep_ci {
            Some(sci) => clusters[sci].global_range.1,
            None if is_last_seg => para_full_end as u32,
            None => (para_global_start + para_content.len()) as u32,
        };
        let seg_hard_break = sep_ci.is_some() || (is_last_seg && has_hard_break);
        let seg_newline_global = match sep_ci {
            Some(sci) => clusters[sci].global_range.0,
            None => (para_global_start + para_content.len()) as u32,
        };

        if seg_range.is_empty() {
            let byte = if let Some(sci) = sep_ci {
                clusters[sci].global_range.0
            } else if is_last_seg && seg_idx > 0 {
                (para_global_start + para_content.len()) as u32
            } else {
                para_global_start as u32
            };
            out.push(BrokenLine {
                content_ci: seg_range.start..seg_range.start,
                source: (byte, seg_end_global),
                has_hard_break: seg_hard_break,
                newline_global: byte,
            });
            continue;
        }

        let breaks = uax14_break_clusters(
            para_content,
            clusters,
            seg_range.start,
            seg_range.end,
            segmenter,
        );

        let mut line_start_ci = seg_range.start;
        let mut break_idx = 0usize;
        while line_start_ci < seg_range.end {
            let line_end_ci = match effective_wrap {
                None => seg_range.end,
                Some(max_w) => {
                    while break_idx < breaks.len() && breaks[break_idx] <= line_start_ci {
                        break_idx += 1;
                    }
                    let first_uax14 = breaks[break_idx];
                    if non_hanging_width(clusters, line_start_ci, first_uax14) <= max_w + 1e-5 {
                        let mut best = first_uax14;
                        let mut bi = break_idx + 1;
                        while bi < breaks.len() {
                            let cand = breaks[bi];
                            if non_hanging_width(clusters, line_start_ci, cand) <= max_w + 1e-5 {
                                best = cand;
                                bi += 1;
                            } else {
                                break;
                            }
                        }
                        best
                    } else {
                        let mut best = line_start_ci + 1;
                        while best < first_uax14
                            && non_hanging_width(clusters, line_start_ci, best + 1) <= max_w + 1e-5
                        {
                            best += 1;
                        }
                        best
                    }
                }
            };

            let is_seg_tail = line_end_ci == seg_range.end;
            let src_start = clusters[line_start_ci].global_range.0;
            let src_end = if is_seg_tail {
                seg_end_global
            } else {
                clusters[line_end_ci].global_range.0
            };
            out.push(BrokenLine {
                content_ci: line_start_ci..line_end_ci,
                source: (src_start, src_end),
                has_hard_break: is_seg_tail && seg_hard_break,
                newline_global: if is_seg_tail { seg_newline_global } else { src_end },
            });
            line_start_ci = line_end_ci;
        }
    }

    out
}

#[allow(clippy::too_many_arguments)]
fn build_shaped_line(
    store: &mut FontStore,
    buf: &mut Buffer,
    scratch: &mut Vec<ShapedGlyph>,
    full_text: &str,
    para_content: &str,
    para_global_start: usize,
    bidi: &BidiInfo<'_>,
    bidi_para: &unicode_bidi::ParagraphInfo,
    base_dir: TextDir,
    spans: &[RichSpan<'_>],
    span_ranges: &[(usize, usize)],
    span_variants: &[usize],
    variants: &[ResolvedVariant],
    clusters: &[ClusterInfo],
    line: &BrokenLine,
    collect_stops: bool,
) -> Result<(ShapedLine, f32), FontError> {
    if line.content_ci.is_empty() {
        let span_idx = span_index_for_byte(span_ranges, line.source.0 as usize);
        let var = &variants[span_variants[span_idx]];
        let fm = store.font_metrics(var.face, &var.axes)?;
        let metrics = TextLineMetrics::from_font_metrics(fm, spans[span_idx].size_px);
        return Ok((
            ShapedLine {
                y: 0.0,
                metrics,
                source: line.source,
                base_dir,
                width: 0.0,
                x_origin: 0.0,
                runs: Vec::new(),
                stops: if collect_stops {
                    vec![Stop { byte: line.newline_global, x: 0.0 }]
                } else {
                    Vec::new()
                },
            },
            0.0,
        ));
    }

    let line_clusters = &clusters[line.content_ci.clone()];
    let line_para_start = line_clusters[0].para_range.start;
    let line_para_end = line_clusters[line_clusters.len() - 1].para_range.end;
    let line_para_range = line_para_start..line_para_end;

    let (levels, level_runs) = bidi.visual_runs(bidi_para, line_para_range);

    let mut runs_out: Vec<ShapedRun> = Vec::new();
    let mut line_metrics: Option<TextLineMetrics> = None;
    let mut cursor_x = 0.0f32;
    let mut feat_buf = Vec::new();

    let mut cluster_visual: Vec<Option<(f32, f32, TextDir)>> = vec![None; line_clusters.len()];
    let mut cluster_visual_adv: Vec<f32> = vec![0.0; line_clusters.len()];

    for level_run in level_runs {
        if level_run.is_empty() {
            continue;
        }
        let lr_ci_start = line_clusters.partition_point(|c| c.para_range.start < level_run.start);
        let lr_ci_end = line_clusters.partition_point(|c| c.para_range.start < level_run.end);
        if lr_ci_start >= lr_ci_end {
            continue;
        }

        let dir = if levels[level_run.start].is_rtl() { TextDir::Rtl } else { TextDir::Ltr };

        let mut sub_ranges: Vec<Range<usize>> = Vec::new();
        let mut cur = lr_ci_start;
        while cur < lr_ci_end {
            let sp = line_clusters[cur].span_index;
            let sc = line_clusters[cur].script_tag;
            let vr = line_clusters[cur].variant_idx;
            let mut nxt = cur + 1;
            while nxt < lr_ci_end
                && line_clusters[nxt].span_index == sp
                && line_clusters[nxt].script_tag == sc
                && line_clusters[nxt].variant_idx == vr
            {
                nxt += 1;
            }
            sub_ranges.push(cur..nxt);
            cur = nxt;
        }

        if dir == TextDir::Rtl {
            sub_ranges.reverse();
        }

        for sub in sub_ranges {
            let sub_clusters = &line_clusters[sub.clone()];
            let first_c = &sub_clusters[0];
            let last_c = &sub_clusters[sub_clusters.len() - 1];
            let sub_para_start = first_c.para_range.start;
            let sub_para_end = last_c.para_range.end;
            let sub_global_start = first_c.global_range.0;
            let sub_global_end = last_c.global_range.1;

            let span_index = first_c.span_index;
            let script_tag = first_c.script_tag;
            let variant_idx = first_c.variant_idx;
            let var = &variants[variant_idx];
            let size_px = spans[span_index].size_px;
            let scale = size_px / f32::from(var.upem);

            let fm = store.font_metrics(var.face, &var.axes)?;
            let run_metrics = TextLineMetrics::from_font_metrics(fm, size_px);
            match &mut line_metrics {
                Some(m) => m.merge(run_metrics),
                None => line_metrics = Some(run_metrics),
            }

            let span_global_start = span_ranges[span_index].0;
            let rel_start = (para_global_start + sub_para_start - span_global_start) as u32;
            let rel_end = (para_global_start + sub_para_end - span_global_start) as u32;
            slice_features(spans[span_index].features, rel_start, rel_end, &mut feat_buf);

            let sub_text = &para_content[sub_para_start..sub_para_end];
            store.shape_utf8(
                var.face,
                &var.axes,
                sub_text,
                dir,
                script_tag,
                &feat_buf,
                buf,
                scratch,
            )?;

            let run_x_offset = cursor_x;
            let mut pen_x = 0.0f32;
            let mut glyphs = Vec::with_capacity(scratch.len());
            let mut local_bounds: Vec<Option<(f32, f32)>> = vec![None; sub_clusters.len()];

            for sg in scratch.iter() {
                let adv = (sg.x_adv as f32) * scale;
                let x_off = (sg.x_off as f32) * scale;
                let y_off = (sg.y_off as f32) * scale;
                let para_byte = sub_para_start + (sg.cluster as usize);
                let global_cluster = sub_global_start + sg.cluster;

                glyphs.push(ShapedLineGlyph {
                    glyph_id: sg.glyph_id,
                    cluster: global_cluster,
                    x: run_x_offset + pen_x + x_off,
                    y: y_off,
                    advance: adv,
                });

                let local_ci = sub_clusters
                    .partition_point(|c| c.para_range.start <= para_byte)
                    .saturating_sub(1);
                cluster_visual_adv[sub.start + local_ci] += adv;
                let g_left = pen_x;
                let g_right = pen_x + adv;
                local_bounds[local_ci] = Some(match local_bounds[local_ci] {
                    Some((l, r)) => (l.min(g_left), r.max(g_right)),
                    None => (g_left, g_right),
                });

                pen_x += adv;
            }

            let mut ci = 0usize;
            while ci < sub_clusters.len() {
                if let Some((l, r)) = local_bounds[ci] {
                    let mut next = ci + 1;
                    while next < sub_clusters.len() && local_bounds[next].is_none() {
                        next += 1;
                    }
                    let count = next - ci;
                    if count > 1 {
                        let slice_w = (r - l) / (count as f32);
                        for k in 0..count {
                            let vis_idx = if dir == TextDir::Rtl { count - 1 - k } else { k };
                            let cl = l + (vis_idx as f32) * slice_w;
                            let cr = cl + slice_w;
                            cluster_visual[sub.start + ci + k] =
                                Some((run_x_offset + cl, run_x_offset + cr, dir));
                        }
                    } else {
                        cluster_visual[sub.start + ci] =
                            Some((run_x_offset + l, run_x_offset + r, dir));
                    }
                    ci = next;
                } else {
                    let edge = if dir == TextDir::Rtl { pen_x } else { 0.0 };
                    cluster_visual[sub.start + ci] =
                        Some((run_x_offset + edge, run_x_offset + edge, dir));
                    ci += 1;
                }
            }

            runs_out.push(ShapedRun {
                span_index,
                face: var.face,
                axes: var.q_axes.clone(),
                size_px,
                dir,
                source: (sub_global_start, sub_global_end),
                x_offset: run_x_offset,
                advance: pen_x,
                glyphs,
            });
            cursor_x += pen_x;
        }
    }

    let metrics = line_metrics.expect("non-empty line has at least one run");
    for run in &mut runs_out {
        for g in &mut run.glyphs {
            let y_off = g.y;
            g.y = metrics.baseline_y - y_off;
        }
    }

    let stops = if collect_stops {
        let mut by_byte = BTreeMap::<u32, f32>::new();
        for (i, c) in line_clusters.iter().enumerate() {
            let (left, right, dir) = cluster_visual[i].unwrap_or((0.0, 0.0, base_dir));
            let x = if dir == TextDir::Rtl { right } else { left };
            by_byte.entry(c.global_range.0).or_insert(x);
        }

        let (last_left, last_right, last_dir) =
            cluster_visual[line_clusters.len() - 1].unwrap_or((0.0, 0.0, base_dir));
        let end_x = if last_dir == TextDir::Rtl { last_left } else { last_right };

        if line.has_hard_break {
            by_byte.entry(line.newline_global).or_insert(end_x);
        } else if line.source.1 == full_text.len() as u32 {
            by_byte.entry(line.source.1).or_insert(end_x);
        }

        by_byte.into_iter().map(|(byte, x)| Stop { byte, x }).collect()
    } else {
        Vec::new()
    };

    let mut trimmed_len = line_clusters.len();
    while trimmed_len > 0 && line_clusters[trimmed_len - 1].is_whitespace {
        trimmed_len -= 1;
    }
    let raw_hanging_w: f32 = cluster_visual_adv[trimmed_len..].iter().sum();
    let width = if trimmed_len == 0 { 0.0 } else { (cursor_x - raw_hanging_w).max(0.0) };
    let hanging_w = (cursor_x - width).max(0.0);

    Ok((
        ShapedLine {
            y: 0.0,
            metrics,
            source: line.source,
            base_dir,
            width,
            x_origin: 0.0,
            runs: runs_out,
            stops,
        },
        hanging_w,
    ))
}

#[cfg(test)]
mod tests {
    use thing_contract::NodeId;

    use super::*;

    fn ubuntu_sans() -> Vec<u8> {
        include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf").to_vec()
    }

    fn ubuntu_mono() -> Vec<u8> {
        include_bytes!("../../../Resources/Fonts/UbuntuSansMono.ttf").to_vec()
    }

    #[test]
    fn register_font_validates_and_deduplicates_arc_bytes() {
        let mut m = WebMeasure::new();
        assert_eq!(m.register_font(Vec::new()), None);
        assert_eq!(m.register_font(vec![1, 2, 3, 4]), None);

        let bytes = ubuntu_sans();
        let f0 = m.register_font(bytes.clone()).expect("valid ttf");
        let f1 = m.register_font(bytes.clone()).expect("deduped ttf");
        assert_eq!(f0, f1);

        let f_bold = m
            .register_font_with_axes(bytes, &[FontAxis { tag: FontTag::WGHT, value: 700.0 }])
            .expect("varied wght");
        assert_ne!(f0, f_bold);
        assert_eq!(m.font_face(f0).unwrap().0, m.font_face(f_bold).unwrap().0);
    }

    #[test]
    fn variable_font_axis_wght_changes_shaped_width_and_glyphs() {
        let mut m = WebMeasure::new();
        let fid = m.register_font(ubuntu_sans()).unwrap();
        let mut theme = Theme::std();
        theme.text.get_mut("body").unwrap().font = Some(fid);
        m.set_theme(&theme);

        let node = NodeId::new("txt");
        let light = [FontAxis { tag: FontTag::WGHT, value: 300.0 }];
        let heavy = [FontAxis { tag: FontTag::WGHT, value: 800.0 }];
        let req_light = TextRequest {
            node: &node,
            text: "MMMMMM",
            style_token: "body",
            wrap: false,
            max_lines: None,
            geometry: true,
            axes: &light,
            features: &[],
        };
        let req_heavy = TextRequest { axes: &heavy, ..req_light };

        let lay_light = m.text(&req_light, 1000.0);
        let lay_heavy = m.text(&req_heavy, 1000.0);
        let w_light = lay_light.lines[0].spans[0].x_max;
        let w_heavy = lay_heavy.lines[0].spans[0].x_max;
        assert!(w_heavy > w_light, "wght=800 ({w_heavy}) should be wider than wght=300 ({w_light})");

        let glyphs_out = m.glyphs(&req_heavy, 1000.0);
        assert_eq!(glyphs_out, lay_heavy.lines);
        match &glyphs_out[0].run {
            Run::Glyphs { font, glyphs, .. } => {
                assert_eq!(*font, fid);
                assert_eq!(glyphs.len(), 6);
            }
            other => panic!("expected Run::Glyphs, got {other:?}"),
        }
    }

    #[test]
    fn opentype_feature_liga_toggles_ligature_shaping() {
        let mut m = WebMeasure::new();
        let fid = m.register_font(ubuntu_sans()).unwrap();
        let mut theme = Theme::std();
        theme.text.get_mut("body").unwrap().font = Some(fid);
        m.set_theme(&theme);

        let node = NodeId::new("lig");
        let liga_on = [FontFeature { tag: FontTag::LIGA, value: 1, start: 0, end: u32::MAX }];
        let liga_off = [FontFeature { tag: FontTag::LIGA, value: 0, start: 0, end: u32::MAX }];

        let req_on = TextRequest {
            node: &node,
            text: "fi",
            style_token: "body",
            wrap: false,
            max_lines: None,
            geometry: true,
            axes: &[],
            features: &liga_on,
        };
        let req_off = TextRequest { features: &liga_off, ..req_on };

        let lay_on = m.text(&req_on, 200.0);
        let lay_off = m.text(&req_off, 200.0);
        let count_on = match &lay_on.lines[0].run {
            Run::Glyphs { glyphs, .. } => glyphs.len(),
            _ => panic!("expected glyphs"),
        };
        let count_off = match &lay_off.lines[0].run {
            Run::Glyphs { glyphs, .. } => glyphs.len(),
            _ => panic!("expected glyphs"),
        };
        assert_eq!(count_on, 1, "liga=1 should merge 'fi' into 1 ligature glyph");
        assert_eq!(count_off, 2, "liga=0 should emit 2 separate glyphs for 'fi'");
    }

    #[test]
    fn bidi_reordering_and_wrapping_produce_visual_spans_and_multiple_lines() {
        let mut m = WebMeasure::new();
        let fid = m.register_font(ubuntu_sans()).unwrap();
        let mut theme = Theme::std();
        theme.text.get_mut("body").unwrap().font = Some(fid);
        m.set_theme(&theme);

        let node = NodeId::new("bidi");
        let wrapped = m.text(
            &TextRequest {
                node: &node,
                text: "alpha beta gamma delta",
                style_token: "body",
                wrap: true,
                max_lines: None,
                geometry: true,
                axes: &[],
                features: &[],
            },
            70.0,
        );
        assert!(wrapped.lines.len() >= 2, "narrow width must wrap into multiple lines");
        for pair in wrapped.lines.windows(2) {
            assert!(pair[1].y > pair[0].y);
            assert_eq!(pair[0].source.1, pair[1].source.0);
        }

        // Mixed LTR + RTL (Hebrew) with explicit Rtl base paragraph via shape_paragraph.
        let face = m.font_face(fid).unwrap().0;
        let rtl_para = m
            .shape_paragraph(&ShapeParagraph {
                spans: &[RichSpan {
                    text: "abc \u{05D0}\u{05D1}\u{05D2}",
                    face,
                    size_px: 16.0,
                    axes: &[],
                    features: &[],
                }],
                wrap_width: Some(200.0),
                max_lines: None,
                base_dir: Some(TextDir::Rtl),
            })
            .unwrap();
        assert_eq!(rtl_para.lines.len(), 1);
        assert_eq!(rtl_para.lines[0].base_dir, TextDir::Rtl);
        assert!(rtl_para.lines[0].runs.iter().any(|r| r.dir == TextDir::Ltr));
        assert!(rtl_para.lines[0].runs.iter().any(|r| r.dir == TextDir::Rtl));
    }

    #[test]
    fn caret_and_hit_test_round_trip_across_wrapped_lines() {
        let mut m = WebMeasure::new();
        let fid = m.register_font(ubuntu_mono()).unwrap();
        let mut theme = Theme::std();
        theme.text.get_mut("body").unwrap().font = Some(fid);
        m.set_theme(&theme);

        let node = NodeId::new("edit");
        let text = "hello world";
        let layout = m.text(
            &TextRequest {
                node: &node,
                text,
                style_token: "body",
                wrap: true,
                max_lines: None,
                geometry: true,
                axes: &[],
                features: &[],
            },
            60.0,
        );
        assert!(layout.lines.len() >= 2);

        let c0 = m.caret_rect(&layout, 0, 1.0).unwrap();
        let c_end = m.caret_rect(&layout, text.len(), 1.0).unwrap();
        assert_eq!(c0.1, layout.lines[0].y);
        assert!(c_end.1 >= layout.lines[1].y);

        // Hit-testing at each caret's (x, mid-y) returns the corresponding byte offset.
        assert_eq!(m.hit_test(&layout, c0.0, c0.1 + c0.3 * 0.5), 0);
        let hit_end = m.hit_test(&layout, c_end.0 + 100.0, c_end.1 + c_end.3 * 0.5);
        assert_eq!(hit_end, text.len());

        // Mid-word caret on line 0 ("hello", byte 2 = 'l').
        let c2 = m.caret_rect(&layout, 2, 1.0).unwrap();
        assert!(c2.0 > c0.0);
        assert_eq!(m.hit_test(&layout, c2.0, c2.1 + c2.3 * 0.5), 2);
    }

    #[test]
    fn font_store_bounds_varied_cache_at_max_entries() {
        let mut m = WebMeasure::new();
        let fid = m.register_font(ubuntu_sans()).unwrap();
        let mut theme = Theme::std();
        theme.text.get_mut("body").unwrap().font = Some(fid);
        m.set_theme(&theme);

        let node = NodeId::new("var-cap");
        let total = MAX_VARIED_ENTRIES + 64;
        for i in 0..total {
            let axes = [FontAxis { tag: FontTag::WGHT, value: 100.0 + (i as f32) }];
            let _ = m.text(
                &TextRequest {
                    node: &node,
                    text: "A",
                    style_token: "body",
                    wrap: false,
                    max_lines: None,
                    geometry: false,
                    axes: &axes,
                    features: &[],
                },
                500.0,
            );
            assert!(
                m.store.varied.len() <= MAX_VARIED_ENTRIES,
                "varied cache exceeded bound: {} > {}",
                m.store.varied.len(),
                MAX_VARIED_ENTRIES
            );
        }
        assert!(m.store.varied.len() > 0);
        assert!(m.store.varied.len() <= MAX_VARIED_ENTRIES);
    }
}
