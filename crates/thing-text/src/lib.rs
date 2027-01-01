//! Shared Unicode / HarfBuzz-compatible 7-stage text shaping, bidi, script resolution,
//! fallback chain, and UAX #14 line-breaking engine.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use icu_properties::props::Script;
use icu_properties::script::{ScriptWithExtensions, ScriptWithExtensionsBorrowed};
use icu_properties::{PropertyNamesShort, PropertyNamesShortBorrowed};
use icu_segmenter::options::LineBreakOptions;
use icu_segmenter::{LineSegmenter, LineSegmenterBorrowed};
use thing_core::bind::Bound;
use thing_core::layout::{
    Avail, Constraint, FontAxis, FontFeature, FontId, FontTag, Glyph, Leaf, Measure, Run,
    SYNTH_BOLD, SYNTH_ITALIC, Stop, TextDir, TextLayout, TextLine, TextRequest, TextRunSpan,
    TextSpanInput,
};
use thing_core::theme::Theme;
use unicode_bidi::{BidiClass, BidiInfo, Level, bidi_class};
use unicode_segmentation::UnicodeSegmentation;

pub mod emoji;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FaceId(pub u32);

/// Quantization: rejects NaN/Inf, normalizes -0.0 -> 0.0, step = 1/16 unit
/// `((v * 16.0).round() as i32` checked against `i32` bounds), sorted ascending
/// by tag, deduplicated last-writer-wins.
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

        // Sort ascending by tag, and descending by original index so `dedup_by`
        // preserves the last-written value for duplicate tags.
        indexed.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        indexed.dedup_by(|a, b| a.0 == b.0);

        let result = indexed
            .into_iter()
            .map(|(tag, _, q_value)| QuantizedAxis { tag, q_value })
            .collect();
        Ok(Self(result))
    }

    pub fn as_slice(&self) -> &[QuantizedAxis] {
        &self.0
    }

    pub fn to_font_axes(&self) -> Vec<FontAxis> {
        self.0
            .iter()
            .map(|qa| FontAxis {
                tag: qa.tag,
                value: (qa.q_value as f32) / 16.0,
            })
            .collect()
    }
}

/// Merge base font axes with per-style overrides using last-writer-wins per tag.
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
    InvalidFaceIndex,
    InvalidAxis,
    InvalidSize,
    InvalidFeature,
    UnknownFace(FaceId),
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFont => f.write_str("empty or unparseable font data"),
            Self::InvalidFaceIndex => f.write_str("font face index out of range"),
            Self::InvalidAxis => f.write_str("font variation axis must be finite and in range"),
            Self::InvalidSize => f.write_str("font size must be finite and positive"),
            Self::InvalidFeature => f.write_str("font feature range invalid"),
            Self::UnknownFace(id) => write!(f, "unknown font face id {}", id.0),
        }
    }
}

impl std::error::Error for FontError {}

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

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SynthStyle(pub u8);

impl SynthStyle {
    pub const NONE: Self = Self(0);
    pub const BOLD: Self = Self(SYNTH_BOLD);
    pub const ITALIC: Self = Self(SYNTH_ITALIC);

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RichSpan<'a> {
    pub text: &'a str,
    pub face: FaceId,
    pub size_px: f32,
    pub axes: &'a [FontAxis],
    pub features: &'a [FontFeature],
    pub bold: bool,
    pub italic: bool,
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
    pub fn from_font_metrics(m: FontMetrics, size_px: f32) -> Self {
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
    pub synth: SynthStyle,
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

/// Backend face operations required by [`TextEngine`].
pub trait FontBackend: Send + 'static {
    fn face_upem(&self, face: FaceId) -> Result<u16, FontError>;
    fn has_axis(&self, _face: FaceId, _tag: FontTag) -> Result<bool, FontError> {
        Ok(false)
    }
    fn font_metrics(&mut self, face: FaceId, axes: &[FontAxis]) -> Result<FontMetrics, FontError>;
    fn nominal_glyph(
        &mut self,
        face: FaceId,
        axes: &[FontAxis],
        ch: char,
    ) -> Result<Option<u32>, FontError>;
    #[allow(clippy::too_many_arguments)]
    fn shape_utf8(
        &mut self,
        face: FaceId,
        axes: &[FontAxis],
        text: &str,
        dir: TextDir,
        script: FontTag,
        features: &[FontFeature],
        out: &mut Vec<ShapedGlyph>,
    ) -> Result<(), FontError>;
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
    bold: bool,
    italic: bool,
}

pub const MAX_SHAPED_CACHE_ENTRIES: usize = 2048;
const MAX_SHAPED_CACHE_BYTES: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum CacheRoom {
    MinContent,
    MaxContent,
    Definite(u32),
}

impl CacheRoom {
    fn from_avail(avail: Avail) -> Self {
        match avail {
            Avail::MinContent => Self::MinContent,
            Avail::MaxContent => Self::MaxContent,
            Avail::Definite(w) => {
                let norm = if w.is_nan() {
                    f32::NAN
                } else if w == 0.0 {
                    0.0
                } else {
                    w
                };
                Self::Definite(norm.to_bits())
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CacheSpan {
    style_token: String,
    text: String,
    bold: Option<bool>,
    italic: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum CacheSpans {
    Single { style_token: String, text: String },
    Multi(Vec<CacheSpan>),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ShapedCacheKey {
    collect: Option<bool>,
    single_style: bool,
    wrap: bool,
    max_lines: Option<u32>,
    ellipsis: bool,
    room: CacheRoom,
    node_axes: Option<QuantizedAxes>,
    node_features: Vec<(FontTag, u32, u32, u32)>,
    spans: CacheSpans,
    cache_epoch: u64,
}

type ShapedCacheValue = Arc<((f32, f32), Vec<TextLine>)>;

struct LruSlot {
    key: ShapedCacheKey,
    val: ShapedCacheValue,
    prev: usize,
    next: usize,
}

struct ShapedLruCache {
    map: HashMap<ShapedCacheKey, usize>,
    slots: Vec<LruSlot>,
    head: usize,
    tail: usize,
}

impl Default for ShapedLruCache {
    fn default() -> Self {
        Self {
            map: HashMap::new(),
            slots: Vec::new(),
            head: usize::MAX,
            tail: usize::MAX,
        }
    }
}

impl ShapedLruCache {
    fn clear(&mut self) {
        self.map.clear();
        self.slots.clear();
        self.head = usize::MAX;
        self.tail = usize::MAX;
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.slots.len()
    }

    fn move_to_front(&mut self, idx: usize) {
        if self.head == idx {
            return;
        }
        let prev = self.slots[idx].prev;
        let next = self.slots[idx].next;
        if prev != usize::MAX {
            self.slots[prev].next = next;
        }
        if next != usize::MAX {
            self.slots[next].prev = prev;
        } else {
            self.tail = prev;
        }
        self.slots[idx].prev = usize::MAX;
        self.slots[idx].next = self.head;
        if self.head != usize::MAX {
            self.slots[self.head].prev = idx;
        }
        self.head = idx;
        if self.tail == usize::MAX {
            self.tail = idx;
        }
    }

    fn get(&mut self, key: &ShapedCacheKey) -> Option<&ShapedCacheValue> {
        let &idx = self.map.get(key)?;
        self.move_to_front(idx);
        Some(&self.slots[idx].val)
    }

    fn insert(&mut self, key: ShapedCacheKey, val: ShapedCacheValue) {
        if let Some(&idx) = self.map.get(&key) {
            self.slots[idx].val = val;
            self.move_to_front(idx);
            return;
        }
        if self.slots.len() >= MAX_SHAPED_CACHE_ENTRIES {
            let evict = self.tail;
            self.map.remove(&self.slots[evict].key);
            self.move_to_front(evict);
            self.slots[evict].key = key.clone();
            self.slots[evict].val = val;
            self.map.insert(key, evict);
            return;
        }
        let idx = self.slots.len();
        self.slots.push(LruSlot {
            key: key.clone(),
            val,
            prev: usize::MAX,
            next: self.head,
        });
        if self.head != usize::MAX {
            self.slots[self.head].prev = idx;
        }
        self.head = idx;
        if self.tail == usize::MAX {
            self.tail = idx;
        }
        self.map.insert(key, idx);
    }
}

pub struct TextEngine<B: FontBackend> {
    backend: B,
    fonts: Vec<RegisteredFont>,
    variants: HashMap<(FaceId, bool, bool), FaceId>,
    styles: BTreeMap<String, ResolvedStyle>,
    theme_errors: Vec<(String, FontError)>,
    fallback: FontFallbackChain,
    shape_scratch: Vec<ShapedGlyph>,
    shaped_cache: ShapedLruCache,
    cache_epoch: u64,
}

impl<B: FontBackend + Default> Default for TextEngine<B> {
    fn default() -> Self {
        Self::new(B::default())
    }
}

impl<B: FontBackend> TextEngine<B> {
    pub fn new(backend: B) -> Self {
        let mut engine = Self {
            backend,
            fonts: Vec::new(),
            variants: HashMap::new(),
            styles: BTreeMap::new(),
            theme_errors: Vec::new(),
            fallback: FontFallbackChain::new(),
            shape_scratch: Vec::new(),
            shaped_cache: ShapedLruCache::default(),
            cache_epoch: 0,
        };
        engine.set_theme(&Theme::std());
        engine
    }

    fn invalidate_shaping_cache(&mut self) {
        self.shaped_cache.clear();
        self.cache_epoch = self.cache_epoch.wrapping_add(1);
    }

    pub fn register_face_variant(
        &mut self,
        base: FaceId,
        bold: bool,
        italic: bool,
        variant: FaceId,
    ) -> Result<(), FontError> {
        let _ = self.backend.face_upem(base)?;
        let _ = self.backend.face_upem(variant)?;
        self.variants.insert((base, bold, italic), variant);
        self.invalidate_shaping_cache();
        Ok(())
    }

    fn resolve_face_style(
        &self,
        base_face: FaceId,
        explicit_axes: &[FontAxis],
        want_bold: bool,
        want_italic: bool,
    ) -> Result<(FaceId, Vec<FontAxis>, SynthStyle), FontError> {
        if !want_bold && !want_italic {
            return Ok((base_face, explicit_axes.to_vec(), SynthStyle::NONE));
        }
        if let Some(&var_face) = self.variants.get(&(base_face, want_bold, want_italic)) {
            return Ok((var_face, explicit_axes.to_vec(), SynthStyle::NONE));
        }
        let (cur_face, need_bold, need_italic) = if want_bold && want_italic {
            if let Some(&bold_face) = self.variants.get(&(base_face, true, false)) {
                (bold_face, false, true)
            } else if let Some(&italic_face) = self.variants.get(&(base_face, false, true)) {
                (italic_face, true, false)
            } else {
                (base_face, true, true)
            }
        } else {
            (base_face, want_bold, want_italic)
        };
        let mut axes = explicit_axes.to_vec();
        let mut synth = SynthStyle::NONE;
        if need_bold && !axes.iter().any(|a| a.tag == FontTag::WGHT) {
            if self.backend.has_axis(cur_face, FontTag::WGHT)? {
                axes.push(FontAxis { tag: FontTag::WGHT, value: 700.0 });
            } else {
                synth = synth.union(SynthStyle::BOLD);
            }
        }
        if need_italic && !axes.iter().any(|a| a.tag == FontTag::ITAL || a.tag == FontTag::SLNT) {
            if self.backend.has_axis(cur_face, FontTag::ITAL)? {
                axes.push(FontAxis { tag: FontTag::ITAL, value: 1.0 });
            } else if self.backend.has_axis(cur_face, FontTag::SLNT)? {
                axes.push(FontAxis { tag: FontTag::SLNT, value: -10.0 });
            } else {
                synth = synth.union(SynthStyle::ITALIC);
            }
        }
        Ok((cur_face, axes, synth))
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    pub fn theme_errors(&self) -> &[(String, FontError)] {
        &self.theme_errors
    }

    /// Bind `(face, axes)` to a sequential [`FontId`], deduplicating `(FaceId, QuantizedAxes)`.
    pub fn register_face_axes(
        &mut self,
        face: FaceId,
        axes: &[FontAxis],
    ) -> Result<FontId, FontError> {
        let q_axes = QuantizedAxes::from_axes(axes)?;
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
        self.invalidate_shaping_cache();
        Ok(id)
    }

    /// Intern `(face, QuantizedAxes::default())` in `self.fonts` and return its [`FontId`].
    ///
    /// Keeps `self.fonts` bounded at `<= |explicit registrations| + |faces|` even when fallback
    /// runs carry animated variable-font axes.
    pub fn intern_default_font_id(&mut self, face: FaceId) -> FontId {
        let q_axes = QuantizedAxes::default();
        if let Some((idx, _)) = self
            .fonts
            .iter()
            .enumerate()
            .find(|(_, f)| f.face == face && f.q_axes == q_axes)
        {
            return FontId(idx as u32);
        }
        let id = FontId(self.fonts.len() as u32);
        self.fonts.push(RegisteredFont {
            face,
            q_axes,
            axes: Vec::new(),
        });
        self.invalidate_shaping_cache();
        id
    }

    pub fn font_face(&self, id: FontId) -> Option<(FaceId, &QuantizedAxes)> {
        self.fonts.get(id.0 as usize).map(|f| (f.face, &f.q_axes))
    }

    pub fn font_axes(&self, id: FontId) -> Option<(FaceId, &[FontAxis])> {
        self.fonts
            .get(id.0 as usize)
            .map(|f| (f.face, f.axes.as_slice()))
    }

    pub fn font_count(&self) -> usize {
        self.fonts.len()
    }

    pub fn set_fallback_chain(&mut self, chain: FontFallbackChain) {
        self.fallback = chain;
        self.invalidate_shaping_cache();
    }

    pub fn set_font_fallback(
        &mut self,
        font_ids: &[FontId],
        inherit_axes: bool,
    ) -> Result<(), String> {
        let mut chain = FontFallbackChain::new();
        for &fid in font_ids {
            let reg = self
                .fonts
                .get(fid.0 as usize)
                .ok_or_else(|| format!("unknown font id {}", fid.0))?;
            if inherit_axes {
                chain.push_inheriting(reg.face);
            } else {
                chain
                    .push_pinned(reg.face, &reg.axes)
                    .map_err(|e| e.to_string())?;
            }
        }
        self.fallback = chain;
        self.invalidate_shaping_cache();
        Ok(())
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
        let m = self.backend.font_metrics(face, axes)?;
        Ok(TextLineMetrics::from_font_metrics(m, size_px))
    }

    pub fn shape_paragraph(&mut self, req: &ShapeParagraph<'_>) -> Result<ShapedParagraph, FontError> {
        self.shape_paragraph_inner(req, false, true, false, true)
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
            let merged_axes =
                merge_axes(&reg.axes, &style_axes).unwrap_or_else(|_| reg.axes.clone());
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
                    runs: vec![Run::Glyphs {
                        font: font_id,
                        size: font_size,
                        axes: None,
                        glyphs: Vec::new(),
                        synth: 0,
                        span_index: None,
                    }],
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
        allow_wrap: bool,
        ellipsis: bool,
        collect_stops: bool,
    ) -> Result<ShapedParagraph, FontError> {
        // Upfront validation of fallback chain and spans.
        for fb in self.fallback.entries() {
            let _ = self.backend.face_upem(fb.face)?;
            if let Some(axes) = &fb.axes {
                let _ = QuantizedAxes::from_axes(axes)?;
            }
        }
        for span in req.spans {
            let _ = self.backend.face_upem(span.face)?;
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

        // Resolve font variants, variable-axis bold/italic, and synthesis flags per span.
        let mut resolved_faces: Vec<FaceId> = Vec::with_capacity(req.spans.len());
        let mut resolved_axes_bufs: Vec<Vec<FontAxis>> = Vec::with_capacity(req.spans.len());
        let mut span_synths: Vec<SynthStyle> = Vec::with_capacity(req.spans.len());
        for span in req.spans {
            let (face, axes, synth) =
                self.resolve_face_style(span.face, span.axes, span.bold, span.italic)?;
            resolved_faces.push(face);
            resolved_axes_bufs.push(axes);
            span_synths.push(synth);
        }
        let resolved_spans: Vec<RichSpan<'_>> = req
            .spans
            .iter()
            .enumerate()
            .map(|(i, span)| RichSpan {
                text: span.text,
                face: resolved_faces[i],
                size_px: span.size_px,
                axes: &resolved_axes_bufs[i],
                features: span.features,
                bold: false,
                italic: false,
            })
            .collect();

        // Concatenate spans and record span byte offsets.
        let total_cap: usize = resolved_spans.iter().map(|s| s.text.len()).sum();
        let mut full_text = String::with_capacity(total_cap);
        let mut span_ranges: Vec<(usize, usize)> = Vec::with_capacity(resolved_spans.len());
        for span in &resolved_spans {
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
        let break_wrap = if allow_wrap { effective_wrap } else { None };
        let ellipsis_bound = if ellipsis { effective_wrap } else { None };
        let cap = req.max_lines.map_or(usize::MAX, |n| n as usize);

        // Palette of resolved (face, QuantizedAxes, axes, upem) variants for this call.
        let mut variants: Vec<ResolvedVariant> = Vec::new();
        let mut span_variants: Vec<usize> = Vec::with_capacity(resolved_spans.len());
        let mut span_fb_variants: Vec<Vec<usize>> = Vec::with_capacity(resolved_spans.len());

        let fallback_entries = self.fallback.entries().to_vec();
        for span in &resolved_spans {
            let primary_idx = intern_variant(&mut variants, &self.backend, span.face, span.axes)?;
            span_variants.push(primary_idx);
            let mut fb_idxs = Vec::with_capacity(fallback_entries.len());
            for fb in &fallback_entries {
                let fb_axes = fb.axes.as_deref().unwrap_or(span.axes);
                let idx = intern_variant(&mut variants, &self.backend, fb.face, fb_axes)?;
                fb_idxs.push(idx);
            }
            span_fb_variants.push(fb_idxs);
        }

        // Stage 1: Split hard paragraphs on UAX #9 class B separators.
        let hard_paras = split_hard_paragraphs(&full_text);
        let swe = ScriptWithExtensions::new();
        let prop_names = PropertyNamesShort::<Script>::new();
        let segmenter = LineSegmenter::new_dictionary(LineBreakOptions::default());

        let mut prev_para_rtl = false;
        let mut shaped_lines: Vec<ShapedLine> = Vec::new();
        let mut line_hanging_ws: Vec<f32> = Vec::new();
        let mut computed_min_w = 0.0f32;
        let mut pending_min_paragraphs: Vec<PreparedParagraph<'_>> = Vec::new();

        for (para_idx, para) in hard_paras.iter().enumerate() {
            let para_content = &full_text[para.content_range.clone()];
            let para_global_start = para.content_range.start;

            // Stage 2: UAX #9 P1-I2 logical embedding levels.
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
                    let has_more_paras = para_idx + 1 < hard_paras.len();
                    let span_idx = span_index_for_byte(&span_ranges, para.full_range.start);
                    if ellipsis && shaped_lines.len() + 1 == cap && has_more_paras {
                        let empty_clusters: [ClusterInfo; 0] = [];
                        let (shaped, hanging_w) = self.build_ellipsized_line(
                            "",
                            para.full_range.start,
                            base_dir,
                            &resolved_spans,
                            &span_ranges,
                            &span_variants,
                            &span_fb_variants,
                            &span_synths,
                            &mut variants,
                            &empty_clusters,
                            0,
                            0,
                            (para.full_range.start as u32, para.full_range.end as u32),
                            para.has_hard_break,
                            para.full_range.start as u32,
                            span_idx,
                            ellipsis_bound,
                            swe,
                            prop_names,
                            collect_stops,
                        )?;
                        shaped_lines.push(shaped);
                        line_hanging_ws.push(hanging_w);
                    } else {
                        let var = &variants[span_variants[span_idx]];
                        let fm = self.backend.font_metrics(var.face, &var.axes)?;
                        let metrics =
                            TextLineMetrics::from_font_metrics(fm, resolved_spans[span_idx].size_px);
                        let byte = para.full_range.start as u32;
                        shaped_lines.push(ShapedLine {
                            y: 0.0,
                            metrics,
                            source: (byte, para.full_range.end as u32),
                            base_dir,
                            width: 0.0,
                            x_origin: 0.0,
                            runs: Vec::new(),
                            stops: if collect_stops {
                                vec![Stop { byte, x: 0.0 }]
                            } else {
                                Vec::new()
                            },
                        });
                        line_hanging_ws.push(0.0);
                    }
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

            // Stage 3: UAX #24 Script_Extensions in logical order, unified per grapheme cluster.
            let char_scripts = resolve_paragraph_scripts(para_content, swe, prop_names);

            // Stage 4: Per-grapheme FontFallbackChain resolution.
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
                        &mut self.backend,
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

            // Stage 5: Logical-order shaping for break measurement.
            shape_clusters_logical(
                &mut self.backend,
                &mut self.shape_scratch,
                para_content,
                para_global_start,
                &resolved_spans,
                &span_ranges,
                &variants,
                &mut clusters,
            )?;

            // Stage 6: UAX #14 line breaking (plus \u{2028} forced breaks).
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
                    break_wrap,
                );
                let remaining = cap - shaped_lines.len();
                let has_more_paras = para_idx + 1 < hard_paras.len();
                let vertical_overflow_on_last =
                    ellipsis && broken.len() >= remaining && (broken.len() > remaining || has_more_paras);
                let take_count = broken.len().min(remaining);
                for (bi, line) in broken.iter().take(take_count).enumerate() {
                    let is_last_kept = bi + 1 == take_count && vertical_overflow_on_last;
                    let horiz_overflow = ellipsis
                        && ellipsis_bound.is_some_and(|w| {
                            non_hanging_width(&clusters, line.content_ci.start, line.content_ci.end)
                                > w + 1e-5
                        });
                    if is_last_kept || horiz_overflow {
                        let cand_start = line.content_ci.start;
                        let cand_end = if is_last_kept {
                            let mut seg_last = bi;
                            while seg_last + 1 < broken.len()
                                && broken[seg_last + 1].content_ci.start
                                    == broken[seg_last].content_ci.end
                            {
                                seg_last += 1;
                            }
                            broken[seg_last].content_ci.end
                        } else {
                            line.content_ci.end
                        };
                        let fallback_span = span_index_for_byte(&span_ranges, line.source.0 as usize);
                        let (shaped, hanging_w) = self.build_ellipsized_line(
                            para_content,
                            para_global_start,
                            base_dir,
                            &resolved_spans,
                            &span_ranges,
                            &span_variants,
                            &span_fb_variants,
                            &span_synths,
                            &mut variants,
                            &clusters,
                            cand_start,
                            cand_end,
                            line.source,
                            line.has_hard_break,
                            line.newline_global,
                            fallback_span,
                            ellipsis_bound,
                            swe,
                            prop_names,
                            collect_stops,
                        )?;
                        shaped_lines.push(shaped);
                        line_hanging_ws.push(hanging_w);
                    } else {
                        let (shaped, hanging_w) = build_shaped_line(
                            &mut self.backend,
                            &mut self.shape_scratch,
                            &full_text,
                            para_content,
                            para_global_start,
                            &bidi,
                            bidi_para,
                            base_dir,
                            &resolved_spans,
                            &span_ranges,
                            &span_variants,
                            &span_synths,
                            &variants,
                            &clusters,
                            line,
                            collect_stops,
                        )?;
                        shaped_lines.push(shaped);
                        line_hanging_ws.push(hanging_w);
                    }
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
                    PreparedParagraph::Empty {
                        global_start,
                        global_end,
                        base_dir,
                    } => {
                        let span_idx = span_index_for_byte(&span_ranges, global_start as usize);
                        let var = &variants[span_variants[span_idx]];
                        let fm = self.backend.font_metrics(var.face, &var.axes)?;
                        let metrics =
                            TextLineMetrics::from_font_metrics(fm, resolved_spans[span_idx].size_px);
                        shaped_lines.push(ShapedLine {
                            y: 0.0,
                            metrics,
                            source: (global_start, global_end),
                            base_dir,
                            width: 0.0,
                            x_origin: 0.0,
                            runs: Vec::new(),
                            stops: if collect_stops {
                                vec![Stop { byte: global_start, x: 0.0 }]
                            } else {
                                Vec::new()
                            },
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
                                &mut self.backend,
                                &mut self.shape_scratch,
                                &full_text,
                                para_content,
                                para_global_start,
                                &bidi,
                                bidi_para,
                                base_dir,
                                &resolved_spans,
                                &span_ranges,
                                &span_variants,
                                &span_synths,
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

        // Stage 7b: Vertical stacking, RTL alignment (x_origin), and final coordinate frame shift.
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

        Ok(ShapedParagraph {
            width: total_width,
            height: cur_y,
            lines: shaped_lines,
        })
    }

    /// Shape a truncated line ending with `U+2026` ("…").
    ///
    /// When `max_w < advance("…")` (too narrow to fit even the ellipsis glyph), emits a 0-width
    /// empty-runs line with preserved `line_height` so ellipsis text never overflows `wrap_width`.
    #[allow(clippy::too_many_arguments)]
    fn build_ellipsized_line(
        &mut self,
        para_content: &str,
        _para_global_start: usize,
        base_dir: TextDir,
        spans: &[RichSpan<'_>],
        span_ranges: &[(usize, usize)],
        span_variants: &[usize],
        span_fb_variants: &[Vec<usize>],
        span_synths: &[SynthStyle],
        variants: &mut Vec<ResolvedVariant>,
        clusters: &[ClusterInfo],
        cand_start_ci: usize,
        cand_end_ci: usize,
        line_source: (u32, u32),
        has_hard_break: bool,
        _newline_global: u32,
        fallback_span: usize,
        max_w: Option<f32>,
        swe: ScriptWithExtensionsBorrowed<'_>,
        prop_names: PropertyNamesShortBorrowed<'_, Script>,
        collect_stops: bool,
    ) -> Result<(ShapedLine, f32), FontError> {
        let initial_span_idx = if cand_end_ci > cand_start_ci {
            clusters[cand_end_ci - 1].span_index
        } else {
            fallback_span
        };
        let ellipsis_str = "\u{2026}";
        let ellipsis_script = resolve_paragraph_scripts(ellipsis_str, swe, prop_names)
            .first()
            .map_or(FontTag(*b"Latn"), |x| x.2);
        let measure_ellipsis = |backend: &mut B,
                                shape_scratch: &mut Vec<_>,
                                variants: &mut Vec<ResolvedVariant>,
                                span_idx: usize|
         -> Result<(usize, f32), FontError> {
            let v_idx = resolve_cluster_variant(
                backend,
                variants,
                span_variants[span_idx],
                &span_fb_variants[span_idx],
                ellipsis_str,
            )?;
            let ev = &variants[v_idx];
            backend.shape_utf8(
                ev.face,
                &ev.axes,
                ellipsis_str,
                base_dir,
                ellipsis_script,
                &[],
                shape_scratch,
            )?;
            let ev_scale = spans[span_idx].size_px / f32::from(ev.upem);
            let adv: f32 = shape_scratch.iter().map(|sg| (sg.x_adv as f32) * ev_scale).sum();
            Ok((v_idx, adv))
        };
        let mut cached_el_span = initial_span_idx;
        let (mut ellipsis_variant_idx, mut ellipsis_adv) = measure_ellipsis(
            &mut self.backend,
            &mut self.shape_scratch,
            variants,
            initial_span_idx,
        )?;

        let empty_line = |backend: &mut B,
                          variants: &[ResolvedVariant],
                          span_variant: usize,
                          size_px: f32|
         -> Result<(ShapedLine, f32), FontError> {
            let var = &variants[span_variant];
            let fm = backend.font_metrics(var.face, &var.axes)?;
            let metrics = TextLineMetrics::from_font_metrics(fm, size_px);
            Ok((
                ShapedLine {
                    y: 0.0,
                    metrics,
                    source: line_source,
                    base_dir,
                    width: 0.0,
                    x_origin: 0.0,
                    runs: Vec::new(),
                    stops: if collect_stops {
                        vec![Stop { byte: line_source.0, x: 0.0 }]
                    } else {
                        Vec::new()
                    },
                },
                0.0,
            ))
        };

        let single_span_cand = cand_start_ci == cand_end_ci
            || clusters[cand_start_ci..cand_end_ci]
                .iter()
                .all(|c| c.span_index == initial_span_idx);
        if single_span_cand && max_w.is_some_and(|w| w + 1e-5 < ellipsis_adv) {
            return empty_line(
                &mut self.backend,
                variants,
                span_variants[initial_span_idx],
                spans[initial_span_idx].size_px,
            );
        }

        let mut trim_end = cand_end_ci;
        if let Some(w) = max_w {
            while trim_end > cand_start_ci {
                let mut non_ws = trim_end;
                while non_ws > cand_start_ci && clusters[non_ws - 1].is_whitespace {
                    non_ws -= 1;
                }
                let prefix_w: f32 = clusters[cand_start_ci..non_ws]
                    .iter()
                    .map(|c| c.advance)
                    .sum();
                let tail_span = if non_ws > cand_start_ci {
                    clusters[non_ws - 1].span_index
                } else if cand_end_ci > cand_start_ci {
                    clusters[cand_start_ci].span_index
                } else {
                    fallback_span
                };
                if tail_span != cached_el_span {
                    (ellipsis_variant_idx, ellipsis_adv) = measure_ellipsis(
                        &mut self.backend,
                        &mut self.shape_scratch,
                        variants,
                        tail_span,
                    )?;
                    cached_el_span = tail_span;
                }
                if prefix_w + ellipsis_adv <= w + 1e-5 {
                    trim_end = non_ws;
                    break;
                }
                trim_end = if non_ws < trim_end {
                    non_ws
                } else {
                    trim_end - 1
                };
            }
        } else {
            while trim_end > cand_start_ci && clusters[trim_end - 1].is_whitespace {
                trim_end -= 1;
            }
        }

        loop {
            let orig_slice = if trim_end > cand_start_ci {
                &clusters[cand_start_ci..trim_end]
            } else {
                &[]
            };
            let last_span_idx = if let Some(last) = orig_slice.last() {
                last.span_index
            } else if cand_end_ci > cand_start_ci {
                clusters[cand_start_ci].span_index
            } else {
                fallback_span
            };
            if last_span_idx != cached_el_span {
                ellipsis_variant_idx = resolve_cluster_variant(
                    &mut self.backend,
                    variants,
                    span_variants[last_span_idx],
                    &span_fb_variants[last_span_idx],
                    ellipsis_str,
                )?;
                cached_el_span = last_span_idx;
            }

            let (kept_str, ks, kept_global_start, kept_global_end) = if !orig_slice.is_empty() {
                let ks = orig_slice[0].para_range.start;
                let ke = orig_slice[orig_slice.len() - 1].para_range.end;
                (
                    &para_content[ks..ke],
                    ks,
                    orig_slice[0].global_range.0 as usize,
                    orig_slice[orig_slice.len() - 1].global_range.1,
                )
            } else {
                ("", 0, line_source.0 as usize, line_source.0)
            };
            let kept_len = kept_str.len();
            let mut trunc_text = String::with_capacity(kept_len + ellipsis_str.len());
            trunc_text.push_str(kept_str);
            trunc_text.push_str(ellipsis_str);

            let mut kept_orig_spans: Vec<usize> = Vec::new();
            let mut trunc_span_ranges: Vec<(usize, usize)> = Vec::new();
            let mut trunc_span_variants: Vec<usize> = Vec::new();
            let mut trunc_span_synths: Vec<SynthStyle> = Vec::new();
            let mut trunc_feature_bufs: Vec<Vec<FontFeature>> = Vec::new();

            if orig_slice.is_empty() {
                kept_orig_spans.push(last_span_idx);
                trunc_span_ranges.push((0, trunc_text.len()));
                trunc_span_variants.push(span_variants[last_span_idx]);
                trunc_span_synths.push(span_synths[last_span_idx]);
                trunc_feature_bufs.push(Vec::new());
            } else {
                let mut grp_start = 0usize;
                while grp_start < orig_slice.len() {
                    let orig_si = orig_slice[grp_start].span_index;
                    let mut grp_end = grp_start + 1;
                    while grp_end < orig_slice.len() && orig_slice[grp_end].span_index == orig_si {
                        grp_end += 1;
                    }
                    let is_last_grp = grp_end == orig_slice.len();
                    let trunc_s = orig_slice[grp_start].para_range.start - ks;
                    let trunc_e = (orig_slice[grp_end - 1].para_range.end - ks)
                        + if is_last_grp { ellipsis_str.len() } else { 0 };
                    let orig_rel_s =
                        orig_slice[grp_start].global_range.0 - span_ranges[orig_si].0 as u32;
                    let orig_rel_e =
                        orig_slice[grp_end - 1].global_range.1 - span_ranges[orig_si].0 as u32;
                    let mut feats = Vec::new();
                    slice_features(spans[orig_si].features, orig_rel_s, orig_rel_e, &mut feats);
                    kept_orig_spans.push(orig_si);
                    trunc_span_ranges.push((trunc_s, trunc_e));
                    trunc_span_variants.push(span_variants[orig_si]);
                    trunc_span_synths.push(span_synths[orig_si]);
                    trunc_feature_bufs.push(feats);
                    grp_start = grp_end;
                }
            }

            let explicit_level = Some(if base_dir == TextDir::Rtl {
                Level::rtl()
            } else {
                Level::ltr()
            });
            let trunc_bidi = BidiInfo::new(&trunc_text, explicit_level);
            let trunc_bidi_para = &trunc_bidi.paragraphs[0];
            let trunc_scripts = resolve_paragraph_scripts(&trunc_text, swe, prop_names);

            let mut trunc_clusters: Vec<ClusterInfo> = Vec::new();
            let mut char_cursor = 0usize;
            for (g_start, g_str) in trunc_text.grapheme_indices(true) {
                let g_end = g_start + g_str.len();
                while char_cursor < trunc_scripts.len() && trunc_scripts[char_cursor].0 < g_start {
                    char_cursor += 1;
                }
                let mut script_tag = FontTag(*b"Latn");
                let mut found_non_ignorable = false;
                let mut scan = char_cursor;
                while scan < trunc_scripts.len() && trunc_scripts[scan].0 < g_end {
                    let (_, ch, tag) = trunc_scripts[scan];
                    if scan == char_cursor {
                        script_tag = tag;
                    }
                    if !is_default_ignorable(ch) && !found_non_ignorable {
                        script_tag = tag;
                        found_non_ignorable = true;
                    }
                    scan += 1;
                }
                char_cursor = scan;

                let is_ellipsis_cluster = g_start >= kept_len;
                let (trunc_span_idx, variant_idx) = if is_ellipsis_cluster {
                    (kept_orig_spans.len() - 1, ellipsis_variant_idx)
                } else {
                    let orig_para_start = ks + g_start;
                    let pos = orig_slice
                        .partition_point(|c| c.para_range.start <= orig_para_start)
                        .saturating_sub(1);
                    let orig_c = &orig_slice[pos];
                    let trunc_si = kept_orig_spans
                        .iter()
                        .position(|&s| s == orig_c.span_index)
                        .expect("kept_orig_spans contains every span in orig_slice");
                    (trunc_si, orig_c.variant_idx)
                };
                trunc_clusters.push(ClusterInfo {
                    para_range: g_start..g_end,
                    global_range: (g_start as u32, g_end as u32),
                    span_index: trunc_span_idx,
                    bidi_level: trunc_bidi.levels[g_start],
                    script_tag,
                    variant_idx,
                    advance: 0.0,
                    is_whitespace: !is_ellipsis_cluster
                        && g_str.chars().all(is_hanging_whitespace),
                    is_line_sep: false,
                });
            }

            let trunc_spans: Vec<RichSpan<'_>> = kept_orig_spans
                .iter()
                .zip(trunc_span_ranges.iter())
                .zip(trunc_feature_bufs.iter())
                .map(|((&orig_si, &(ts, te)), feats)| RichSpan {
                    text: &trunc_text[ts..te],
                    face: spans[orig_si].face,
                    size_px: spans[orig_si].size_px,
                    axes: spans[orig_si].axes,
                    features: feats.as_slice(),
                    bold: false,
                    italic: false,
                })
                .collect();

            shape_clusters_logical(
                &mut self.backend,
                &mut self.shape_scratch,
                &trunc_text,
                0,
                &trunc_spans,
                &trunc_span_ranges,
                variants,
                &mut trunc_clusters,
            )?;

            let broken_line = BrokenLine {
                content_ci: 0..trunc_clusters.len(),
                source: (0, trunc_text.len() as u32),
                has_hard_break,
                newline_global: trunc_text.len() as u32,
            };
            let (mut shaped, hanging_w) = build_shaped_line(
                &mut self.backend,
                &mut self.shape_scratch,
                &trunc_text,
                &trunc_text,
                0,
                &trunc_bidi,
                trunc_bidi_para,
                base_dir,
                &trunc_spans,
                &trunc_span_ranges,
                &trunc_span_variants,
                &trunc_span_synths,
                variants,
                &trunc_clusters,
                &broken_line,
                collect_stops,
            )?;

            if let Some(w) = max_w
                && shaped.width > w + 1e-5
            {
                if trim_end > cand_start_ci {
                    trim_end -= 1;
                    while trim_end > cand_start_ci && clusters[trim_end - 1].is_whitespace {
                        trim_end -= 1;
                    }
                    continue;
                }
                return empty_line(
                    &mut self.backend,
                    variants,
                    span_variants[last_span_idx],
                    spans[last_span_idx].size_px,
                );
            }

            let map_byte = |b: u32| -> u32 {
                let u = b as usize;
                if u <= kept_len {
                    (kept_global_start + u) as u32
                } else {
                    kept_global_end
                }
            };
            for run in &mut shaped.runs {
                run.span_index = kept_orig_spans[run.span_index];
                run.source = (map_byte(run.source.0), map_byte(run.source.1));
                for g in &mut run.glyphs {
                    g.cluster = map_byte(g.cluster);
                }
            }
            for s in &mut shaped.stops {
                s.byte = map_byte(s.byte);
            }
            shaped.source = line_source;
            return Ok((shaped, hanging_w));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn measure_spans_impl(
        &mut self,
        input_spans: &[TextSpanInput<'_>],
        single_style: bool,
        wrap: bool,
        max_lines: Option<u32>,
        ellipsis: bool,
        node_axes: &[FontAxis],
        node_features: &[FontFeature],
        room: Avail,
        collect: Option<bool>,
    ) -> ((f32, f32), Vec<TextLine>) {
        let total_bytes: usize = input_spans.iter().map(|s| s.text.len()).sum();
        let cache_key = (total_bytes <= MAX_SHAPED_CACHE_BYTES).then(|| {
            let spans = if single_style
                && input_spans.len() == 1
                && input_spans[0].bold.is_none()
                && input_spans[0].italic.is_none()
            {
                CacheSpans::Single {
                    style_token: input_spans[0].style_token.to_owned(),
                    text: input_spans[0].text.to_owned(),
                }
            } else {
                CacheSpans::Multi(
                    input_spans
                        .iter()
                        .map(|s| CacheSpan {
                            style_token: s.style_token.to_owned(),
                            text: s.text.to_owned(),
                            bold: s.bold,
                            italic: s.italic,
                        })
                        .collect(),
                )
            };
            ShapedCacheKey {
                collect,
                single_style,
                wrap,
                max_lines,
                ellipsis,
                room: CacheRoom::from_avail(room),
                node_axes: QuantizedAxes::from_axes(node_axes).ok(),
                node_features: node_features
                    .iter()
                    .map(|f| (f.tag, f.value, f.start, f.end))
                    .collect(),
                spans,
                cache_epoch: self.cache_epoch,
            }
        });
        if let Some(key) = cache_key.as_ref()
            && let Some(hit) = self.shaped_cache.get(key)
        {
            return (hit.0, hit.1.clone());
        }

        let result = self.measure_spans_uncached(
            input_spans,
            single_style,
            wrap,
            max_lines,
            ellipsis,
            node_axes,
            node_features,
            room,
            collect,
        );
        if let Some(mut key) = cache_key {
            key.cache_epoch = self.cache_epoch;
            self.shaped_cache.insert(key, Arc::new(result.clone()));
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn measure_spans_uncached(
        &mut self,
        input_spans: &[TextSpanInput<'_>],
        single_style: bool,
        wrap: bool,
        max_lines: Option<u32>,
        ellipsis: bool,
        node_axes: &[FontAxis],
        node_features: &[FontFeature],
        room: Avail,
        collect: Option<bool>,
    ) -> ((f32, f32), Vec<TextLine>) {
        struct SpanPrep<'a> {
            text: &'a str,
            font_id: FontId,
            face: FaceId,
            size_px: f32,
            axes: Vec<FontAxis>,
            q_axes: QuantizedAxes,
            features: Vec<FontFeature>,
            bold: bool,
            italic: bool,
        }

        let collect_lines = collect.is_some();
        let geometry = collect.unwrap_or(false);
        let effective_max_lines = if ellipsis && max_lines.is_none() {
            Some(1)
        } else {
            max_lines
        };
        let cap = effective_max_lines.map_or(usize::MAX, |n| n as usize);

        let mut preps: Vec<SpanPrep<'_>> = Vec::with_capacity(input_spans.len());
        let mut missing_font: Option<(FontId, f32)> = None;
        for sp in input_spans {
            let (font_id, font_size, style_axes, style_features, style_bold, style_italic) =
                match self.resolve_style(sp.style_token) {
                    Some(s) => (
                        s.font,
                        s.size,
                        s.axes.clone(),
                        s.features.clone(),
                        s.bold,
                        s.italic,
                    ),
                    None => (FontId(0), 16.0, Vec::new(), Vec::new(), false, false),
                };
            let Some(reg) = self.fonts.get(font_id.0 as usize).cloned() else {
                missing_font = Some((font_id, font_size));
                break;
            };
            let base = merge_axes(&reg.axes, &style_axes).unwrap_or_else(|_| reg.axes.clone());
            let merged_axes = merge_axes(&base, node_axes).unwrap_or(base);
            let q_axes =
                QuantizedAxes::from_axes(&merged_axes).unwrap_or_else(|_| reg.q_axes.clone());
            let mut features = style_features;
            features.extend(node_features.iter().filter(|f| f.start <= f.end).copied());
            preps.push(SpanPrep {
                text: sp.text,
                font_id,
                face: reg.face,
                size_px: font_size,
                axes: merged_axes,
                q_axes,
                features,
                bold: sp.bold.unwrap_or(style_bold),
                italic: sp.italic.unwrap_or(style_italic),
            });
        }

        if let Some((font_id, font_size)) = missing_font {
            if ellipsis && room == Avail::MinContent {
                let h = if cap == 0 { 0.0 } else { font_size };
                return ((0.0, h), Vec::new());
            }
            let combined: String = input_spans.iter().map(|s| s.text).collect();
            let boundaries = (collect_lines && geometry).then(|| {
                combined
                    .grapheme_indices(true)
                    .map(|(i, _)| i as u32)
                    .chain(std::iter::once(combined.len() as u32))
                    .collect()
            });
            return Self::fallback_lines(
                &combined,
                font_id,
                font_size,
                cap,
                collect_lines,
                boundaries.as_ref(),
            );
        }

        let spans: Vec<RichSpan<'_>> = preps
            .iter()
            .map(|p| RichSpan {
                text: p.text,
                face: p.face,
                size_px: p.size_px,
                axes: &p.axes,
                features: &p.features,
                bold: p.bold,
                italic: p.italic,
            })
            .collect();

        if ellipsis && room == Avail::MinContent {
            let req = ShapeParagraph {
                spans: &spans,
                wrap_width: None,
                max_lines: effective_max_lines,
                base_dir: None,
            };
            return match self.shape_paragraph_inner(&req, false, false, false, false) {
                Ok(s) => ((0.0, s.height), Vec::new()),
                Err(_) => ((0.0, 0.0), Vec::new()),
            };
        }

        let min_content = wrap && !ellipsis && room == Avail::MinContent;
        let wrap_width = if wrap || ellipsis {
            match room {
                Avail::Definite(w) if w.is_finite() => Some(w.max(0.0)),
                _ => None,
            }
        } else {
            None
        };

        let req = ShapeParagraph {
            spans: &spans,
            wrap_width,
            max_lines: effective_max_lines,
            base_dir: None,
        };
        let shaped = match self.shape_paragraph_inner(
            &req,
            min_content,
            wrap,
            ellipsis,
            collect_lines && geometry,
        ) {
            Ok(s) => s,
            Err(_) => return ((0.0, 0.0), Vec::new()),
        };

        let lines = if collect_lines {
            shaped
                .lines
                .into_iter()
                .map(|line| {
                    let mut runs_out: Vec<Run> = Vec::new();
                    let mut line_spans = if geometry {
                        Vec::with_capacity(line.runs.len())
                    } else {
                        Vec::new()
                    };
                    for run in line.runs {
                        let run_span_index = if single_style {
                            None
                        } else {
                            Some(run.span_index as u32)
                        };
                        if geometry {
                            let a = line.x_origin + run.x_offset;
                            let b = a + run.advance;
                            line_spans.push(TextRunSpan {
                                dir: run.dir,
                                byte_range: run.source,
                                x_min: a.min(b),
                                x_max: a.max(b),
                                span_index: run_span_index,
                            });
                        }
                        let prep = &preps[run.span_index];
                        let (run_font, axes_override) =
                            if run.face == prep.face && run.axes == prep.q_axes {
                                (prep.font_id, None)
                            } else {
                                (
                                    self.intern_default_font_id(run.face),
                                    Some(run.axes.to_font_axes()),
                                )
                            };
                        let run_size = run.size_px;
                        let run_synth = run.synth.0;
                        let mapped_glyphs = run.glyphs.into_iter().map(|g| Glyph {
                            id: g.glyph_id,
                            x: g.x,
                            y: g.y,
                        });
                        if let Some(Run::Glyphs {
                            font: prev_font,
                            size: prev_size,
                            axes: prev_axes,
                            synth: prev_synth,
                            span_index: prev_span_index,
                            glyphs: prev_glyphs,
                        }) = runs_out.last_mut()
                            && *prev_font == run_font
                            && *prev_size == run_size
                            && *prev_axes == axes_override
                            && *prev_synth == run_synth
                            && *prev_span_index == run_span_index
                        {
                            prev_glyphs.extend(mapped_glyphs);
                        } else {
                            runs_out.push(Run::Glyphs {
                                font: run_font,
                                size: run_size,
                                axes: axes_override,
                                glyphs: mapped_glyphs.collect(),
                                synth: run_synth,
                                span_index: run_span_index,
                            });
                        }
                    }
                    TextLine {
                        y: line.y,
                        height: line.metrics.line_height,
                        runs: runs_out,
                        source: line.source,
                        stops: if geometry { line.stops } else { Vec::new() },
                        spans: line_spans,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };

        ((shaped.width, shaped.height), lines)
    }
}

impl<B: FontBackend> Measure for TextEngine<B> {
    fn set_theme(&mut self, theme: &Theme) {
        self.styles.clear();
        self.theme_errors.clear();
        self.invalidate_shaping_cache();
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
                self.theme_errors
                    .push((token.clone(), FontError::InvalidFeature));
                Vec::new()
            };
            self.styles.insert(
                token.clone(),
                ResolvedStyle {
                    font,
                    size,
                    axes,
                    features,
                    bold: style.bold,
                    italic: style.italic,
                },
            );
        }
    }

    fn measure(&mut self, leaf: &Leaf, constraint: Constraint) -> (f32, f32) {
        match leaf {
            Leaf::Text {
                content,
                style_token,
                wrap,
                max_lines,
                ellipsis,
                axes,
                features,
                spans,
                ..
            } => {
                let room = constraint.known[0]
                    .map(Avail::Definite)
                    .unwrap_or(constraint.available[0]);
                let single_span;
                let (input_spans, single_style): (&[TextSpanInput<'_>], bool) = if spans.is_empty()
                {
                    let text = match content {
                        Bound::Text(text) => text.as_str(),
                        _ => "",
                    };
                    single_span = [TextSpanInput {
                        text,
                        style_token,
                        bold: None,
                        italic: None,
                    }];
                    (&single_span, true)
                } else {
                    (spans.as_ref(), false)
                };
                let (mut size, _) = self.measure_spans_impl(
                    input_spans,
                    single_style,
                    *wrap,
                    *max_lines,
                    *ellipsis,
                    axes,
                    features,
                    room,
                    None,
                );
                if *ellipsis
                    && let Avail::Definite(w) = room
                    && w.is_finite()
                {
                    size.0 = size.0.min(w.max(0.0));
                }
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
        let single_span;
        let (input_spans, single_style): (&[TextSpanInput<'_>], bool) = if request.spans.is_empty()
        {
            single_span = [TextSpanInput {
                text: request.text,
                style_token: request.style_token,
                bold: None,
                italic: None,
            }];
            (&single_span, true)
        } else {
            (request.spans, false)
        };
        let (_, lines) = self.measure_spans_impl(
            input_spans,
            single_style,
            request.wrap,
            request.max_lines,
            request.ellipsis,
            request.axes,
            request.features,
            Avail::Definite(width),
            Some(request.geometry),
        );
        TextLayout { lines }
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

fn intern_variant<B: FontBackend>(
    variants: &mut Vec<ResolvedVariant>,
    backend: &B,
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
    let upem = backend.face_upem(face)?;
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
    if let Some(idx) = span_ranges
        .iter()
        .position(|&(s, e)| byte >= s && byte < e)
    {
        return idx;
    }
    span_ranges.len().saturating_sub(1)
}

fn is_common_or_inherited(s: Script) -> bool {
    s == Script::Common || s == Script::Inherited || s == Script::Unknown
}

fn is_hanging_whitespace(ch: char) -> bool {
    // Exclude non-breaking spaces (GL in UAX #14): they occupy advance width and must not hang.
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

fn resolve_cluster_variant<B: FontBackend>(
    backend: &mut B,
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
            if backend.nominal_glyph(v.face, &v.axes, ch)?.is_none() {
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
        if backend.nominal_glyph(v.face, &v.axes, base_ch)?.is_some() {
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
        out.push(FontFeature {
            tag: f.tag,
            value: f.value,
            start,
            end,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn shape_clusters_logical<B: FontBackend>(
    backend: &mut B,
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

        let dir = if bidi_level.is_rtl() {
            TextDir::Rtl
        } else {
            TextDir::Ltr
        };
        let var = &variants[variant_idx];
        backend.shape_utf8(
            var.face,
            &var.axes,
            sub_text,
            dir,
            script_tag,
            &feat_buf,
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
                        // Emergency grapheme-cluster break inside overlong segment.
                        let mut best = line_start_ci + 1;
                        while best < first_uax14
                            && non_hanging_width(clusters, line_start_ci, best + 1)
                                <= max_w + 1e-5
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
                newline_global: if is_seg_tail {
                    seg_newline_global
                } else {
                    src_end
                },
            });
            line_start_ci = line_end_ci;
        }
    }

    out
}

#[allow(clippy::too_many_arguments)]
fn build_shaped_line<B: FontBackend>(
    backend: &mut B,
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
    span_synths: &[SynthStyle],
    variants: &[ResolvedVariant],
    clusters: &[ClusterInfo],
    line: &BrokenLine,
    collect_stops: bool,
) -> Result<(ShapedLine, f32), FontError> {
    if line.content_ci.is_empty() {
        let span_idx = span_index_for_byte(span_ranges, line.source.0 as usize);
        let var = &variants[span_variants[span_idx]];
        let fm = backend.font_metrics(var.face, &var.axes)?;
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

    // Stage 7: UAX #9 L1-L2 visual reordering per line.
    let (levels, level_runs) = bidi.visual_runs(bidi_para, line_para_range);

    let mut runs_out: Vec<ShapedRun> = Vec::new();
    let mut line_metrics: Option<TextLineMetrics> = None;
    let mut cursor_x = 0.0f32;
    let mut feat_buf = Vec::new();

    // Cluster visual spans indexed by `ci - line.content_ci.start`: `(left, right, dir)`.
    let mut cluster_visual: Vec<Option<(f32, f32, TextDir)>> =
        vec![None; line_clusters.len()];
    let mut cluster_visual_adv: Vec<f32> = vec![0.0; line_clusters.len()];

    for level_run in level_runs {
        if level_run.is_empty() {
            continue;
        }
        let lr_ci_start = line_clusters
            .partition_point(|c| c.para_range.start < level_run.start);
        let lr_ci_end = line_clusters
            .partition_point(|c| c.para_range.start < level_run.end);
        if lr_ci_start >= lr_ci_end {
            continue;
        }

        let dir = if levels[level_run.start].is_rtl() {
            TextDir::Rtl
        } else {
            TextDir::Ltr
        };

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

            let fm = backend.font_metrics(var.face, &var.axes)?;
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
            backend.shape_utf8(
                var.face,
                &var.axes,
                sub_text,
                dir,
                script_tag,
                &feat_buf,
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
                            let vis_idx = if dir == TextDir::Rtl {
                                count - 1 - k
                            } else {
                                k
                            };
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
                synth: span_synths[span_index],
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
        let end_x = if last_dir == TextDir::Rtl {
            last_left
        } else {
            last_right
        };

        if line.has_hard_break {
            by_byte.entry(line.newline_global).or_insert(end_x);
        } else if line.source.1 == full_text.len() as u32 {
            by_byte.entry(line.source.1).or_insert(end_x);
        }

        by_byte
            .into_iter()
            .map(|(byte, x)| Stop { byte, x })
            .collect()
    } else {
        Vec::new()
    };

    let mut trimmed_len = line_clusters.len();
    while trimmed_len > 0 && line_clusters[trimmed_len - 1].is_whitespace {
        trimmed_len -= 1;
    }
    let raw_hanging_w: f32 = cluster_visual_adv[trimmed_len..].iter().sum();
    let width = if trimmed_len == 0 {
        0.0
    } else {
        (cursor_x - raw_hanging_w).max(0.0)
    };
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
    use std::collections::HashMap;

    use super::*;

    struct MockFace {
        upem: u16,
        metrics: FontMetrics,
        glyphs: HashMap<char, (u32, i32)>,
        axes: Vec<FontTag>,
    }

    #[derive(Default)]
    struct MockBackend {
        faces: Vec<MockFace>,
        shape_calls: usize,
    }

    impl MockBackend {
        fn add_face(&mut self, asc: f32, desc: f32, gap: f32, cmap: &[(char, u32, i32)]) -> FaceId {
            self.add_face_with_axes(asc, desc, gap, cmap, &[])
        }

        fn add_face_with_axes(
            &mut self,
            asc: f32,
            desc: f32,
            gap: f32,
            cmap: &[(char, u32, i32)],
            axes: &[FontTag],
        ) -> FaceId {
            let id = FaceId(self.faces.len() as u32);
            let glyphs = cmap.iter().map(|&(c, gid, adv)| (c, (gid, adv))).collect();
            self.faces.push(MockFace {
                upem: 1000,
                metrics: FontMetrics {
                    upem: 1000,
                    ascender: asc,
                    descender: desc,
                    line_gap: gap,
                    cap_height: asc * 0.7,
                    x_height: asc * 0.5,
                },
                glyphs,
                axes: axes.to_vec(),
            });
            id
        }
    }

    impl FontBackend for MockBackend {
        fn face_upem(&self, face: FaceId) -> Result<u16, FontError> {
            self.faces
                .get(face.0 as usize)
                .map(|f| f.upem)
                .ok_or(FontError::UnknownFace(face))
        }

        fn has_axis(&self, face: FaceId, tag: FontTag) -> Result<bool, FontError> {
            let f = self
                .faces
                .get(face.0 as usize)
                .ok_or(FontError::UnknownFace(face))?;
            Ok(f.axes.contains(&tag))
        }

        fn font_metrics(&mut self, face: FaceId, _axes: &[FontAxis]) -> Result<FontMetrics, FontError> {
            self.faces
                .get(face.0 as usize)
                .map(|f| f.metrics)
                .ok_or(FontError::UnknownFace(face))
        }

        fn nominal_glyph(
            &mut self,
            face: FaceId,
            _axes: &[FontAxis],
            ch: char,
        ) -> Result<Option<u32>, FontError> {
            let f = self
                .faces
                .get(face.0 as usize)
                .ok_or(FontError::UnknownFace(face))?;
            Ok(f.glyphs.get(&ch).map(|&(gid, _)| gid))
        }

        fn shape_utf8(
            &mut self,
            face: FaceId,
            axes: &[FontAxis],
            text: &str,
            dir: TextDir,
            _script: FontTag,
            features: &[FontFeature],
            out: &mut Vec<ShapedGlyph>,
        ) -> Result<(), FontError> {
            self.shape_calls += 1;
            out.clear();
            let f = self
                .faces
                .get(face.0 as usize)
                .ok_or(FontError::UnknownFace(face))?;
            let wght_bonus = axes
                .iter()
                .find(|a| a.tag == FontTag::WGHT)
                .map_or(0, |a| ((a.value - 400.0) * 0.5) as i32);
            let liga_on = features.iter().any(|ft| ft.tag == FontTag::LIGA && ft.value != 0);
            if liga_on && text == "fi" {
                out.push(ShapedGlyph {
                    glyph_id: 999,
                    cluster: 0,
                    x_adv: 700 + wght_bonus,
                    y_adv: 0,
                    x_off: 0,
                    y_off: 0,
                });
                return Ok(());
            }
            for (idx, ch) in text.char_indices() {
                let (gid, adv) = f.glyphs.get(&ch).copied().unwrap_or((0, 500));
                out.push(ShapedGlyph {
                    glyph_id: gid,
                    cluster: idx as u32,
                    x_adv: (adv + wght_bonus).max(0),
                    y_adv: 0,
                    x_off: 0,
                    y_off: 0,
                });
            }
            if dir == TextDir::Rtl {
                out.reverse();
            }
            Ok(())
        }
    }

    #[test]
    fn quantized_axes_merge_and_dedup_last_writer_wins() {
        let base = [
            FontAxis { tag: FontTag::WGHT, value: 400.0 },
            FontAxis { tag: FontTag::WDTH, value: 100.0 },
        ];
        let overrides = [
            FontAxis { tag: FontTag::WGHT, value: 700.0 },
            FontAxis { tag: FontTag::SLNT, value: -10.0 },
            FontAxis { tag: FontTag::WGHT, value: 750.0 },
        ];
        let merged = merge_axes(&base, &overrides).unwrap();
        assert_eq!(
            merged,
            vec![
                FontAxis { tag: FontTag::SLNT, value: -10.0 },
                FontAxis { tag: FontTag::WDTH, value: 100.0 },
                FontAxis { tag: FontTag::WGHT, value: 750.0 },
            ]
        );
        assert_eq!(
            merge_axes(&base, &[FontAxis { tag: FontTag::WGHT, value: f32::NAN }]),
            Err(FontError::InvalidAxis)
        );
    }

    #[test]
    fn fallback_runs_preserve_axes_and_coalesce_with_bounded_font_interning() {
        let mut backend = MockBackend::default();
        let primary = backend.add_face(800.0, -200.0, 0.0, &[('a', 1, 500), (' ', 2, 300)]);
        let fb1 = backend.add_face(900.0, -200.0, 0.0, &[('b', 10, 500)]);
        let fb2 = backend.add_face(900.0, -200.0, 0.0, &[('c', 20, 500)]);

        let mut engine = TextEngine::new(backend);
        let primary_fid = engine.register_face_axes(primary, &[]).unwrap();
        let mut theme = Theme::std();
        theme.text.get_mut("body").unwrap().font = Some(primary_fid);
        engine.set_theme(&theme);

        let mut chain = FontFallbackChain::new();
        chain.push_inheriting(fb1);
        chain
            .push_pinned(fb2, &[FontAxis { tag: FontTag::WGHT, value: 400.0 }])
            .unwrap();
        engine.set_fallback_chain(chain);

        let node = "fb".to_string();
        // measure() must NOT intern fallback FontIds!
        let _ = engine.measure(
            &Leaf::Text {
                node: &node,
                content: &Bound::Text("aa bb cc".into()),
                style_token: "body",
                wrap: false,
                max_lines: None,
                ellipsis: false,
                axes: &[FontAxis { tag: FontTag::WGHT, value: 700.0 }],
                features: &[],
                spans: std::borrow::Cow::Borrowed(&[]),
            },
            Constraint {
                known: [None, None],
                available: [Avail::MaxContent, Avail::MaxContent],
            },
        );
        assert_eq!(engine.font_count(), 1, "measure() must not intern fallback FontIds");

        // text() interns each fallback face at default axes once and preserves resolved axes per run.
        let laid = engine.text(
            &TextRequest {
                node: &node,
                text: "aa bb cc",
                style_token: "body",
                wrap: false,
                max_lines: None,
                ellipsis: false,
                geometry: true,
                axes: &[FontAxis { tag: FontTag::WGHT, value: 700.0 }],
                features: &[],
                spans: &[],
            },
            500.0,
        );
        assert_eq!(engine.font_count(), 3);
        let runs = &laid.lines[0].runs;
        // "aa " (primary), "bb" (fb1), " " (primary), "cc" (fb2) -> 4 runs (spaces around 'bb' stay separate).
        assert_eq!(runs.len(), 4);
        match &runs[0] {
            Run::Glyphs { font, axes, glyphs, .. } => {
                assert_eq!(*font, primary_fid);
                assert_eq!(*axes, None);
                assert_eq!(glyphs.len(), 3);
            }
        }
        let fb1_fid = match &runs[1] {
            Run::Glyphs { font, axes, glyphs, .. } => {
                assert_ne!(*font, primary_fid);
                assert_eq!(
                    *axes,
                    Some(vec![FontAxis { tag: FontTag::WGHT, value: 700.0 }])
                );
                assert_eq!(glyphs.len(), 2);
                *font
            }
        };
        match &runs[2] {
            Run::Glyphs { font, axes, glyphs, .. } => {
                assert_eq!(*font, primary_fid);
                assert_eq!(*axes, None);
                assert_eq!(glyphs.len(), 1);
            }
        }
        let fb2_fid = match &runs[3] {
            Run::Glyphs { font, axes, glyphs, .. } => {
                assert_ne!(*font, primary_fid);
                assert_ne!(*font, fb1_fid);
                assert_eq!(
                    *axes,
                    Some(vec![FontAxis { tag: FontTag::WGHT, value: 400.0 }])
                );
                assert_eq!(glyphs.len(), 2);
                *font
            }
        };
        let all_xs: Vec<f32> = runs
            .iter()
            .flat_map(|Run::Glyphs { glyphs, .. }| glyphs.iter().map(|g| g.x))
            .collect();
        for w in all_xs.windows(2) {
            assert!(w[1] > w[0], "glyph.x must strictly increase across runs: {all_xs:?}");
        }
        assert_eq!(engine.font_axes(fb1_fid), Some((fb1, &[][..])));
        assert_eq!(engine.font_axes(fb2_fid), Some((fb2, &[][..])));

        // Sweeping variable axes across 200..800 keeps font_count bounded at <= 2 * |faces|.
        for wght in (100..=800).step_by(50) {
            let axes = [FontAxis { tag: FontTag::WGHT, value: wght as f32 }];
            let _ = engine.text(
                &TextRequest {
                    node: &node,
                    text: "a b c",
                    style_token: "body",
                    wrap: false,
                    max_lines: None,
                    ellipsis: false,
                    geometry: false,
                    axes: &axes,
                    features: &[],
                    spans: &[],
                },
                500.0,
            );
            assert!(
                engine.font_count() <= 6,
                "font_count grew unboundedly: {}",
                engine.font_count()
            );
        }
        assert_eq!(engine.font_count(), 3);

        // Non-variable fallback (`push_pinned(face, &[])`, inherit_axes: false) emits `axes: Some(vec![])`
        // rather than inheriting primary's `wght=700.0`.
        let fb_nonvar = engine
            .backend_mut()
            .add_face(900.0, -200.0, 0.0, &[('d', 30, 500)]);
        let mut nonvar_chain = FontFallbackChain::new();
        nonvar_chain.push_pinned(fb_nonvar, &[]).unwrap();
        engine.set_fallback_chain(nonvar_chain);
        let nonvar_laid = engine.text(
            &TextRequest {
                node: &node,
                text: "a d",
                style_token: "body",
                wrap: false,
                max_lines: None,
                ellipsis: false,
                geometry: false,
                axes: &[FontAxis { tag: FontTag::WGHT, value: 700.0 }],
                features: &[],
                spans: &[],
            },
            500.0,
        );
        assert_eq!(nonvar_laid.lines[0].runs.len(), 2);
        match &nonvar_laid.lines[0].runs[1] {
            Run::Glyphs { axes, .. } => assert_eq!(*axes, Some(Vec::new())),
        }
        assert_eq!(engine.font_count(), 4);
    }

    #[test]
    fn bidi_wrapping_and_feature_slicing_work_in_pure_engine() {
        let mut backend = MockBackend::default();
        let face = backend.add_face(
            800.0,
            -200.0,
            0.0,
            &[
                ('a', 1, 500),
                ('b', 2, 500),
                ('c', 3, 500),
                ('f', 4, 400),
                ('i', 5, 300),
                (' ', 6, 300),
                ('\u{05D0}', 7, 500),
                ('\u{05D1}', 8, 500),
                ('\u{05D2}', 9, 500),
            ],
        );
        let mut engine = TextEngine::new(backend);
        let fid = engine.register_face_axes(face, &[]).unwrap();
        let mut theme = Theme::std();
        theme.text.get_mut("body").unwrap().font = Some(fid);
        engine.set_theme(&theme);

        // Bidi mixed text coalesces into one Run::Glyphs when same face+axes.
        let node = "bidi".to_string();
        let laid = engine.text(
            &TextRequest {
                node: &node,
                text: "abc \u{05D0}\u{05D1}\u{05D2}",
                style_token: "body",
                wrap: false,
                max_lines: None,
                ellipsis: false,
                geometry: true,
                axes: &[],
                features: &[],
                spans: &[],
            },
            400.0,
        );
        assert_eq!(laid.lines.len(), 1);
        assert_eq!(laid.lines[0].runs.len(), 1);
        assert_eq!(laid.lines[0].spans.len(), 2);

        // Wrapping breaks across multiple lines.
        let wrapped = engine.text(
            &TextRequest {
                node: &node,
                text: "abc abc abc abc",
                style_token: "body",
                wrap: true,
                max_lines: None,
                ellipsis: false,
                geometry: true,
                axes: &[],
                features: &[],
                spans: &[],
            },
            60.0,
        );
        assert!(wrapped.lines.len() >= 2);
        for pair in wrapped.lines.windows(2) {
            assert!(pair[1].y > pair[0].y);
            assert_eq!(pair[0].source.1, pair[1].source.0);
        }

        // OpenType feature toggles ligature glyph count.
        let liga_on = [FontFeature { tag: FontTag::LIGA, value: 1, start: 0, end: u32::MAX }];
        let liga_off = [FontFeature { tag: FontTag::LIGA, value: 0, start: 0, end: u32::MAX }];
        let lay_on = engine.text(
            &TextRequest {
                node: &node,
                text: "fi",
                style_token: "body",
                wrap: false,
                max_lines: None,
                ellipsis: false,
                geometry: false,
                axes: &[],
                features: &liga_on,
                spans: &[],
            },
            200.0,
        );
        let lay_off = engine.text(
            &TextRequest {
                node: &node,
                text: "fi",
                style_token: "body",
                wrap: false,
                max_lines: None,
                ellipsis: false,
                geometry: false,
                axes: &[],
                features: &liga_off,
                spans: &[],
            },
            200.0,
        );
        let Run::Glyphs { glyphs: g_on, .. } = &lay_on.lines[0].runs[0];
        let Run::Glyphs { glyphs: g_off, .. } = &lay_off.lines[0].runs[0];
        assert_eq!(g_on.len(), 1);
        assert_eq!(g_off.len(), 2);
    }

    fn max_glyph_x(line: &thing_core::layout::TextLine) -> f32 {
        line.runs
            .iter()
            .flat_map(|r| match r {
                Run::Glyphs { glyphs, .. } => glyphs.iter().map(|g| g.x).collect::<Vec<_>>(),
            })
            .fold(0.0_f32, f32::max)
    }

    #[test]
    fn ellipsis_single_line_wrap_false_and_measure_min_content() {
        let mut backend = MockBackend::default();
        let face = backend.add_face(
            800.0,
            -200.0,
            100.0,
            &[
                ('a', 1, 500),
                ('b', 2, 500),
                ('c', 3, 500),
                (' ', 4, 300),
                ('\u{2026}', 50, 1000),
            ],
        );
        let mut engine = TextEngine::new(backend);
        let fid = engine.register_face_axes(face, &[]).unwrap();
        let mut theme = Theme::std();
        theme.text.get_mut("body").unwrap().font = Some(fid);
        let body_size = theme.text["body"].size;
        engine.set_theme(&theme);

        let node = "el".to_string();
        let glyph_w = body_size * 0.5;
        let ellip_w = body_size;
        // 1. Text fits without truncation -> no ellipsis glyph emitted.
        let fits = engine.text(
            &TextRequest {
                node: &node,
                text: "abc",
                style_token: "body",
                wrap: false,
                max_lines: None,
                ellipsis: true,
                geometry: false,
                axes: &[],
                features: &[],
                spans: &[],
            },
            glyph_w * 4.0,
        );
        assert_eq!(fits.lines.len(), 1);
        let Run::Glyphs { glyphs: fit_g, .. } = &fits.lines[0].runs[0];
        assert_eq!(fit_g.iter().map(|g| g.id).collect::<Vec<_>>(), vec![1, 2, 3]);

        // 2. Single-line unwrapped overflows wrap_width -> truncated with U+2026.
        let wrap_w = glyph_w * 3.0 + ellip_w + 0.5;
        let ellipsized = engine.text(
            &TextRequest {
                node: &node,
                text: "abcabcabc",
                style_token: "body",
                wrap: false,
                max_lines: None,
                ellipsis: true,
                geometry: false,
                axes: &[],
                features: &[],
                spans: &[],
            },
            wrap_w,
        );
        assert_eq!(ellipsized.lines.len(), 1);
        assert!(max_glyph_x(&ellipsized.lines[0]) <= wrap_w + 0.01);
        let Run::Glyphs { glyphs: el_g, .. } = &ellipsized.lines[0].runs[0];
        assert_eq!(el_g.last().map(|g| g.id), Some(50));
        assert!(el_g.len() >= 2 && el_g.len() <= 4);

        // 3. Measure semantics: MinContent == 0.0, Definite clamps width, MaxContent returns full width.
        let leaf = thing_core::layout::Leaf::Text {
            node: &node,
            content: &thing_core::bind::Bound::Text("abcabcabc".to_string()),
            style_token: "body",
            wrap: false,
            max_lines: None,
            ellipsis: true,
            axes: &[],
            features: &[],
            spans: std::borrow::Cow::Borrowed(&[]),
        };
        let (min_w, min_h) = engine.measure(
            &leaf,
            thing_core::layout::Constraint {
                known: [None, None],
                available: [
                    thing_core::layout::Avail::MinContent,
                    thing_core::layout::Avail::MaxContent,
                ],
            },
        );
        assert_eq!(min_w, 0.0);
        assert!(min_h > 0.0);

        let (def_w, def_h) = engine.measure(
            &leaf,
            thing_core::layout::Constraint {
                known: [None, None],
                available: [
                    thing_core::layout::Avail::Definite(wrap_w),
                    thing_core::layout::Avail::MaxContent,
                ],
            },
        );
        assert!(def_w <= wrap_w + 0.01);
        assert!(def_h > 0.0);

        let (max_w, _) = engine.measure(
            &leaf,
            thing_core::layout::Constraint {
                known: [None, None],
                available: [
                    thing_core::layout::Avail::MaxContent,
                    thing_core::layout::Avail::MaxContent,
                ],
            },
        );
        assert!(max_w > wrap_w);
    }

    #[test]
    fn ellipsis_narrow_width_multiline_fallback_and_clusters() {
        let mut backend = MockBackend::default();
        let primary = backend.add_face(
            800.0,
            -200.0,
            100.0,
            &[
                ('a', 1, 500),
                ('b', 2, 500),
                ('c', 3, 500),
                (' ', 4, 300),
                ('\u{05D0}', 7, 500),
                ('\u{05D1}', 8, 500),
                ('\u{05D2}', 9, 500),
                ('👨', 20, 1000),
                ('\u{200D}', 21, 0),
                ('👩', 22, 1000),
            ],
        );
        let fallback = backend.add_face(
            800.0,
            -200.0,
            100.0,
            &[('\u{2026}', 77, 1000)],
        );
        let mut engine = TextEngine::new(backend);
        let fid_primary = engine.register_face_axes(primary, &[]).unwrap();
        let fid_fallback = engine.register_face_axes(fallback, &[]).unwrap();
        let mut theme = Theme::std();
        theme.text.get_mut("body").unwrap().font = Some(fid_primary);
        engine.set_theme(&theme);
        engine.set_font_fallback(&[fid_fallback], false).unwrap();

        let body_size = theme.text["body"].size;
        let node = "el2".to_string();
        let ellip_w = body_size;

        // 1. Width smaller than advance("…") produces 0-width line preserving line height.
        let tiny = engine.text(
            &TextRequest {
                node: &node,
                text: "abc",
                style_token: "body",
                wrap: false,
                max_lines: None,
                ellipsis: true,
                geometry: false,
                axes: &[],
                features: &[],
                spans: &[],
            },
            ellip_w * 0.4,
        );
        assert_eq!(tiny.lines.len(), 1);
        assert!(tiny.lines[0].runs.is_empty());
        assert!(tiny.lines[0].height > 0.0);

        let empty_el = engine.text(
            &TextRequest {
                node: &node,
                text: "",
                style_token: "body",
                wrap: false,
                max_lines: None,
                ellipsis: true,
                geometry: false,
                axes: &[],
                features: &[],
                spans: &[],
            },
            ellip_w * 0.4,
        );
        assert_eq!(empty_el.lines.len(), 1);
        assert!(empty_el.lines[0].runs.is_empty());

        // 2. Multi-line wrap with max_lines = Some(2) truncates final line using fallback glyph 77.
        let multi = engine.text(
            &TextRequest {
                node: &node,
                text: "abc abc abc abc abc abc",
                style_token: "body",
                wrap: true,
                max_lines: Some(2),
                ellipsis: true,
                geometry: true,
                axes: &[],
                features: &[],
                spans: &[],
            },
            body_size * 2.5,
        );
        assert_eq!(multi.lines.len(), 2);
        assert!(max_glyph_x(&multi.lines[1]) <= body_size * 2.5 + 0.01);
        let has_fallback_ellip = multi.lines[1].runs.iter().any(|r| match r {
            Run::Glyphs { font, glyphs, .. } => {
                *font == fid_fallback && glyphs.iter().any(|g| g.id == 77)
            }
        });
        assert!(has_fallback_ellip, "expected fallback U+2026 glyph");

        // 3. Bidi mixed text and ZWJ emoji cluster truncation never splits clusters or panics.
        let bidi = engine.text(
            &TextRequest {
                node: &node,
                text: "abc \u{05D0}\u{05D1}\u{05D2} abc",
                style_token: "body",
                wrap: false,
                max_lines: None,
                ellipsis: true,
                geometry: true,
                axes: &[],
                features: &[],
                spans: &[],
            },
            body_size * 3.0,
        );
        assert_eq!(bidi.lines.len(), 1);
        assert!(max_glyph_x(&bidi.lines[0]) <= body_size * 3.0 + 0.01);

        let zwj_text = "a\u{1F468}\u{200D}\u{1F469}bc";
        let zwj = engine.text(
            &TextRequest {
                node: &node,
                text: zwj_text,
                style_token: "body",
                wrap: false,
                max_lines: None,
                ellipsis: true,
                geometry: false,
                axes: &[],
                features: &[],
                spans: &[],
            },
            // Only room for 'a' + ellipsis, not the ZWJ cluster (2000 upem = 2 * body_size).
            body_size * 1.8,
        );
        assert_eq!(zwj.lines.len(), 1);
        let gids: Vec<u32> = zwj.lines[0]
            .runs
            .iter()
            .flat_map(|r| match r {
                Run::Glyphs { glyphs, .. } => glyphs.iter().map(|g| g.id).collect::<Vec<_>>(),
            })
            .collect();
        assert!(!gids.contains(&20) && !gids.contains(&21) && !gids.contains(&22));
        assert_eq!(gids.last().copied(), Some(77));

        // 4. DWIM: wrap: true + max_lines: None + ellipsis: true clamps to 1 line with ellipsis.
        let wrap_none = engine.text(
            &TextRequest {
                node: &node,
                text: "abc abc abc abc",
                style_token: "body",
                wrap: true,
                max_lines: None,
                ellipsis: true,
                geometry: true,
                axes: &[],
                features: &[],
                spans: &[],
            },
            body_size * 2.5,
        );
        assert_eq!(wrap_none.lines.len(), 1);
        assert!(max_glyph_x(&wrap_none.lines[0]) <= body_size * 2.5 + 0.01);
        let has_dwim_ellip = wrap_none.lines[0].runs.iter().any(|r| match r {
            Run::Glyphs { font, glyphs, .. } => {
                *font == fid_fallback && glyphs.iter().any(|g| g.id == 77)
            }
        });
        assert!(has_dwim_ellip, "wrap: true + max_lines: None + ellipsis: true must ellipsize on line 1");
    }

    #[test]
    fn build_ellipsized_line_preserves_multi_span_indices_and_features() {
        let mut backend = MockBackend::default();
        let cmap = [
            ('A', 1, 500),
            ('B', 2, 500),
            ('C', 3, 500),
            ('f', 4, 400),
            ('i', 5, 300),
            (' ', 6, 300),
            ('l', 7, 500),
            ('o', 8, 500),
            ('n', 9, 500),
            ('g', 10, 500),
            ('t', 11, 500),
            ('a', 12, 500),
            ('\u{2026}', 50, 1000),
        ];
        let face = backend.add_face(800.0, -200.0, 100.0, &cmap);
        let mut engine = TextEngine::new(backend);
        let fid = engine.register_face_axes(face, &[]).unwrap();
        let mut theme = Theme::std();
        theme.text.get_mut("body").unwrap().font = Some(fid);
        let size = theme.text["body"].size;
        engine.set_theme(&theme);

        // 1. Truncation inside span 2 ("A" + "B" + "C long tail") keeps span_index 0, 1, 2!
        let spans = [
            TextSpanInput { text: "A", style_token: "body", bold: None, italic: None },
            TextSpanInput { text: "B", style_token: "body", bold: None, italic: None },
            TextSpanInput { text: "C long tail", style_token: "body", bold: None, italic: None },
        ];
        // Room for 3 glyphs ("A", "B", "C") * 0.5*size + ellipsis (1.0*size) = 2.5*size
        let wrap_w = size * 2.5 + 0.1;
        let laid = engine.text(
            &TextRequest {
                node: "ms",
                text: "",
                style_token: "body",
                wrap: false,
                max_lines: None,
                ellipsis: true,
                geometry: true,
                axes: &[],
                features: &[],
                spans: &spans,
            },
            wrap_w,
        );
        assert_eq!(laid.lines.len(), 1);
        let runs = &laid.lines[0].runs;
        assert_eq!(runs.len(), 3, "3 kept spans must not clobber or coalesce: {runs:?}");
        let Run::Glyphs { glyphs: g0, span_index: s0, .. } = &runs[0];
        let Run::Glyphs { glyphs: g1, span_index: s1, .. } = &runs[1];
        let Run::Glyphs { glyphs: g2, span_index: s2, .. } = &runs[2];
        assert_eq!(*s0, Some(0));
        assert_eq!(*s1, Some(1));
        assert_eq!(*s2, Some(2));
        assert_eq!(g0.iter().map(|g| g.id).collect::<Vec<_>>(), vec![1]);
        assert_eq!(g1.iter().map(|g| g.id).collect::<Vec<_>>(), vec![2]);
        assert_eq!(g2.iter().map(|g| g.id).collect::<Vec<_>>(), vec![3, 50]);
        assert_eq!(laid.lines[0].spans.len(), 3);
        assert_eq!(laid.lines[0].spans[0].span_index, Some(0));
        assert_eq!(laid.lines[0].spans[1].span_index, Some(1));
        assert_eq!(laid.lines[0].spans[2].span_index, Some(2));

        // 2. Narrower width trims span 2 completely -> ellipsis inherits span 1 (last kept span)!
        let narrower_w = size * 1.5 + 0.1; // room for "A" (0.5) + "…" (1.0)
        let laid2 = engine.text(
            &TextRequest {
                node: "ms2",
                text: "",
                style_token: "body",
                wrap: false,
                max_lines: None,
                ellipsis: true,
                geometry: true,
                axes: &[],
                features: &[],
                spans: &spans,
            },
            narrower_w,
        );
        assert_eq!(laid2.lines.len(), 1);
        assert_eq!(laid2.lines[0].runs.len(), 1);
        let Run::Glyphs { glyphs: g_narrow, span_index: s_narrow, .. } = &laid2.lines[0].runs[0];
        assert_eq!(*s_narrow, Some(0));
        assert_eq!(g_narrow.iter().map(|g| g.id).collect::<Vec<_>>(), vec![1, 50]);
    }

    #[test]
    fn register_face_variant_and_style_resolution_priority() {
        let mut backend = MockBackend::default();
        let cmap = [('a', 1, 500), (' ', 2, 300)];
        let base = backend.add_face(800.0, -200.0, 0.0, &cmap);
        let bold_f = backend.add_face(800.0, -200.0, 0.0, &cmap);
        let italic_f = backend.add_face(800.0, -200.0, 0.0, &cmap);
        let bold_italic_f = backend.add_face(800.0, -200.0, 0.0, &cmap);
        let partial_base = backend.add_face(800.0, -200.0, 0.0, &cmap);
        let partial_bold = backend.add_face(800.0, -200.0, 0.0, &cmap);
        let var_face = backend.add_face_with_axes(
            800.0,
            -200.0,
            0.0,
            &cmap,
            &[FontTag::WGHT, FontTag::SLNT],
        );
        let static_plain = backend.add_face(800.0, -200.0, 0.0, &cmap);

        let mut engine = TextEngine::new(backend);
        engine.register_face_variant(base, true, false, bold_f).unwrap();
        engine.register_face_variant(base, false, true, italic_f).unwrap();
        engine.register_face_variant(base, true, true, bold_italic_f).unwrap();
        engine.register_face_variant(partial_base, true, false, partial_bold).unwrap();

        // 1. Exact variants on `base`
        let r_b = engine
            .shape_paragraph(&ShapeParagraph {
                spans: &[RichSpan { text: "a", face: base, size_px: 16.0, axes: &[], features: &[], bold: true, italic: false }],
                wrap_width: None, max_lines: None, base_dir: None,
            })
            .unwrap();
        assert_eq!(r_b.lines[0].runs[0].face, bold_f);
        assert_eq!(r_b.lines[0].runs[0].synth, SynthStyle::NONE);

        let r_i = engine
            .shape_paragraph(&ShapeParagraph {
                spans: &[RichSpan { text: "a", face: base, size_px: 16.0, axes: &[], features: &[], bold: false, italic: true }],
                wrap_width: None, max_lines: None, base_dir: None,
            })
            .unwrap();
        assert_eq!(r_i.lines[0].runs[0].face, italic_f);
        assert_eq!(r_i.lines[0].runs[0].synth, SynthStyle::NONE);

        let r_bi = engine
            .shape_paragraph(&ShapeParagraph {
                spans: &[RichSpan { text: "a", face: base, size_px: 16.0, axes: &[], features: &[], bold: true, italic: true }],
                wrap_width: None, max_lines: None, base_dir: None,
            })
            .unwrap();
        assert_eq!(r_bi.lines[0].runs[0].face, bold_italic_f);
        assert_eq!(r_bi.lines[0].runs[0].synth, SynthStyle::NONE);

        // 2. Partial variant `(partial_base, true, false)` + `italic=true` -> bold face + SYNTH_ITALIC
        let r_partial = engine
            .shape_paragraph(&ShapeParagraph {
                spans: &[RichSpan { text: "a", face: partial_base, size_px: 16.0, axes: &[], features: &[], bold: true, italic: true }],
                wrap_width: None, max_lines: None, base_dir: None,
            })
            .unwrap();
        assert_eq!(r_partial.lines[0].runs[0].face, partial_bold);
        assert_eq!(r_partial.lines[0].runs[0].synth, SynthStyle::ITALIC);

        // 3. Variable font injects wght=700 & slnt=-10, zero synth, and respects pinned wght=500
        let r_var = engine
            .shape_paragraph(&ShapeParagraph {
                spans: &[RichSpan { text: "a", face: var_face, size_px: 16.0, axes: &[], features: &[], bold: true, italic: true }],
                wrap_width: None, max_lines: None, base_dir: None,
            })
            .unwrap();
        assert_eq!(r_var.lines[0].runs[0].synth, SynthStyle::NONE);
        assert_eq!(
            r_var.lines[0].runs[0].axes.to_font_axes(),
            vec![
                FontAxis { tag: FontTag::SLNT, value: -10.0 },
                FontAxis { tag: FontTag::WGHT, value: 700.0 },
            ]
        );
        let pinned_wght = [FontAxis { tag: FontTag::WGHT, value: 500.0 }];
        let r_pinned = engine
            .shape_paragraph(&ShapeParagraph {
                spans: &[RichSpan { text: "a", face: var_face, size_px: 16.0, axes: &pinned_wght, features: &[], bold: true, italic: false }],
                wrap_width: None, max_lines: None, base_dir: None,
            })
            .unwrap();
        assert_eq!(r_pinned.lines[0].runs[0].synth, SynthStyle::NONE);
        assert_eq!(r_pinned.lines[0].runs[0].axes.to_font_axes(), pinned_wght);

        // 4. Static font with no variants & no axes -> SYNTH_BOLD | SYNTH_ITALIC
        let r_static = engine
            .shape_paragraph(&ShapeParagraph {
                spans: &[RichSpan { text: "a", face: static_plain, size_px: 16.0, axes: &[], features: &[], bold: true, italic: true }],
                wrap_width: None, max_lines: None, base_dir: None,
            })
            .unwrap();
        assert_eq!(r_static.lines[0].runs[0].face, static_plain);
        assert_eq!(
            r_static.lines[0].runs[0].synth,
            SynthStyle::BOLD.union(SynthStyle::ITALIC)
        );
    }

    #[test]
    fn ellipsis_dwim_max_lines_none_preserved_for_rich_spans() {
        let mut backend = MockBackend::default();
        let face = backend.add_face(
            800.0,
            -200.0,
            100.0,
            &[('a', 1, 500), ('b', 2, 500), (' ', 3, 300), ('\u{2026}', 50, 1000)],
        );
        let mut engine = TextEngine::new(backend);
        let fid = engine.register_face_axes(face, &[]).unwrap();
        let mut theme = Theme::std();
        theme.text.get_mut("body").unwrap().font = Some(fid);
        let size = theme.text["body"].size;
        engine.set_theme(&theme);

        let spans = [
            TextSpanInput { text: "ab ", style_token: "body", bold: None, italic: None },
            TextSpanInput { text: "ab ab ab", style_token: "body", bold: None, italic: None },
        ];
        let laid = engine.text(
            &TextRequest {
                node: "dwim",
                text: "",
                style_token: "body",
                wrap: true,
                max_lines: None,
                ellipsis: true,
                geometry: false,
                axes: &[],
                features: &[],
                spans: &spans,
            },
            size * 2.5,
        );
        assert_eq!(laid.lines.len(), 1, "wrap: true + max_lines: None + ellipsis: true must clamp to 1 line");
        let last_gid = laid.lines[0].runs.last().and_then(|r| match r {
            Run::Glyphs { glyphs, .. } => glyphs.last().map(|g| g.id),
        });
        assert_eq!(last_gid, Some(50));
    }

    #[test]
    fn build_ellipsized_line_recomputes_ellipsis_advance_across_span_sizes() {
        let mut backend = MockBackend::default();
        // 'A' = 600 upem (6px at 10px), '\u{2026}' = 1000 upem (10px at 10px, 32px at 32px).
        // With wrap: false and width 32px, candidate line holds "AAAABB".
        // Trimming drops trailing 32px "BB" and enters 10px "AAAA": "AAA…" = 18 + 10 = 28px <= 32px.
        // Without recomputing ellipsis_adv on span change, 32px ellipsis_adv would wipe all 'A's!
        let face = backend.add_face(
            800.0,
            -200.0,
            100.0,
            &[('A', 10, 600), ('B', 20, 1000), ('\u{2026}', 99, 1000)],
        );
        let mut engine = TextEngine::new(backend);
        let fid = engine.register_face_axes(face, &[]).unwrap();
        let mut theme = Theme::std();
        let mut small = theme.text["body"].clone();
        small.font = Some(fid);
        small.size = 10.0;
        let mut big = small.clone();
        big.size = 32.0;
        theme.text.insert("small".into(), small);
        theme.text.insert("big".into(), big);
        engine.set_theme(&theme);

        let spans = [
            TextSpanInput { text: "AAAA", style_token: "small", bold: None, italic: None },
            TextSpanInput { text: "BB", style_token: "big", bold: None, italic: None },
        ];
        let laid = engine.text(
            &TextRequest {
                node: "el_sz",
                text: "",
                style_token: "small",
                wrap: false,
                max_lines: Some(1),
                ellipsis: true,
                geometry: false,
                axes: &[],
                features: &[],
                spans: &spans,
            },
            32.0,
        );

        assert_eq!(laid.lines.len(), 1);
        let glyph_ids: Vec<u32> = laid.lines[0]
            .runs
            .iter()
            .flat_map(|r| match r {
                Run::Glyphs { glyphs, .. } => glyphs.iter().map(|g| g.id),
            })
            .collect();
        assert_eq!(
            glyph_ids,
            vec![10, 10, 10, 99],
            "expected 'AAA…' to survive alongside ellipsis, got {glyph_ids:?}"
        );
    }

    #[test]
    fn shaped_cache_hits_on_identical_measure_and_text_calls() {
        let mut backend = MockBackend::default();
        let face = backend.add_face(
            800.0,
            -200.0,
            100.0,
            &[('a', 1, 500), ('b', 2, 500), (' ', 3, 300)],
        );
        let mut engine = TextEngine::new(backend);
        let fid = engine.register_face_axes(face, &[]).unwrap();
        let mut theme = Theme::std();
        theme.text.get_mut("body").unwrap().font = Some(fid);
        engine.set_theme(&theme);

        let node = "n1".to_string();
        let text = Bound::Text("ab ab".to_string());
        let leaf = Leaf::Text {
            node: &node,
            content: &text,
            style_token: "body",
            wrap: true,
            max_lines: None,
            ellipsis: false,
            axes: &[],
            features: &[],
            spans: std::borrow::Cow::Borrowed(&[]),
        };
        let constraint = Constraint {
            known: [None, None],
            available: [Avail::Definite(200.0), Avail::MaxContent],
        };

        assert_eq!(engine.backend().shape_calls, 0);
        let s1 = engine.measure(&leaf, constraint);
        let calls_after_first_measure = engine.backend().shape_calls;
        assert!(calls_after_first_measure > 0);
        let s2 = engine.measure(&leaf, constraint);
        assert_eq!(s1, s2);
        assert_eq!(
            engine.backend().shape_calls,
            calls_after_first_measure,
            "second identical measure() must hit cache with 0 backend shape calls"
        );

        let req = TextRequest {
            node: &node,
            text: "ab ab",
            style_token: "body",
            wrap: true,
            max_lines: None,
            ellipsis: false,
            geometry: true,
            axes: &[],
            features: &[],
            spans: &[],
        };
        let t1 = engine.text(&req, 200.0);
        let calls_after_first_text = engine.backend().shape_calls;
        assert!(
            calls_after_first_text > calls_after_first_measure,
            "collect=Some(true) must miss measure()'s collect=None entry"
        );
        let t2 = engine.text(&req, 200.0);
        assert_eq!(t1, t2);
        assert_eq!(
            engine.backend().shape_calls,
            calls_after_first_text,
            "second identical text() must hit cache with 0 backend shape calls"
        );

        // Multi-span TextRequest also hits cache on repeat.
        let spans = [
            TextSpanInput { text: "ab", style_token: "body", bold: Some(true), italic: None },
            TextSpanInput { text: " a", style_token: "body", bold: None, italic: Some(true) },
        ];
        let span_req = TextRequest {
            node: &node,
            text: "",
            style_token: "body",
            wrap: false,
            max_lines: None,
            ellipsis: false,
            geometry: false,
            axes: &[],
            features: &[],
            spans: &spans,
        };
        let st1 = engine.text(&span_req, 200.0);
        let calls_after_span = engine.backend().shape_calls;
        assert!(calls_after_span > calls_after_first_text);
        let st2 = engine.text(&span_req, 200.0);
        assert_eq!(st1, st2);
        assert_eq!(engine.backend().shape_calls, calls_after_span);
    }

    #[test]
    fn shaped_cache_invalidates_on_mutations_and_misses_on_key_changes() {
        let mut backend = MockBackend::default();
        let face = backend.add_face(
            800.0,
            -200.0,
            100.0,
            &[('a', 1, 500), ('b', 2, 500), (' ', 3, 300), ('\u{2026}', 9, 900)],
        );
        let bold_face = backend.add_face(
            800.0,
            -200.0,
            100.0,
            &[('a', 11, 600), ('b', 12, 600), (' ', 13, 300)],
        );
        let fb_face = backend.add_face(800.0, -200.0, 100.0, &[('z', 20, 700)]);
        let mut engine = TextEngine::new(backend);
        let fid = engine.register_face_axes(face, &[]).unwrap();
        let fb_fid = engine.register_face_axes(fb_face, &[]).unwrap();
        let mut theme = Theme::std();
        theme.text.get_mut("body").unwrap().font = Some(fid);
        engine.set_theme(&theme);

        let base_req = |text: &'static str, wrap: bool, ellipsis: bool| TextRequest {
            node: "n",
            text,
            style_token: "body",
            wrap,
            max_lines: None,
            ellipsis,
            geometry: false,
            axes: &[],
            features: &[],
            spans: &[],
        };

        let _ = engine.text(&base_req("ab", true, false), 100.0);
        let mut prev_calls = engine.backend().shape_calls;

        // Width change misses.
        let _ = engine.text(&base_req("ab", true, false), 80.0);
        assert!(engine.backend().shape_calls > prev_calls);
        prev_calls = engine.backend().shape_calls;

        // `wrap` change misses.
        let _ = engine.text(&base_req("ab", false, false), 100.0);
        assert!(engine.backend().shape_calls > prev_calls);
        prev_calls = engine.backend().shape_calls;

        // `ellipsis` change misses.
        let _ = engine.text(&base_req("ab", false, true), 100.0);
        assert!(engine.backend().shape_calls > prev_calls);
        prev_calls = engine.backend().shape_calls;

        // Span text change misses.
        let _ = engine.text(&base_req("ba", true, false), 100.0);
        assert!(engine.backend().shape_calls > prev_calls);
        prev_calls = engine.backend().shape_calls;

        // `set_theme` invalidates.
        engine.set_theme(&theme);
        let _ = engine.text(&base_req("ab", true, false), 100.0);
        assert!(engine.backend().shape_calls > prev_calls);
        prev_calls = engine.backend().shape_calls;

        // `register_face_variant` invalidates.
        engine.register_face_variant(face, true, false, bold_face).unwrap();
        let _ = engine.text(&base_req("ab", true, false), 100.0);
        assert!(engine.backend().shape_calls > prev_calls);
        prev_calls = engine.backend().shape_calls;

        // `set_font_fallback` / `set_fallback_chain` invalidates.
        engine.set_font_fallback(&[fb_fid], false).unwrap();
        let _ = engine.text(&base_req("ab", true, false), 100.0);
        assert!(engine.backend().shape_calls > prev_calls);
    }

    #[test]
    fn shaped_cache_stays_bounded_under_churn_and_skips_huge_strings() {
        let mut backend = MockBackend::default();
        let face = backend.add_face(800.0, -200.0, 100.0, &[('a', 1, 500)]);
        let mut engine = TextEngine::new(backend);
        let fid = engine.register_face_axes(face, &[]).unwrap();
        let mut theme = Theme::std();
        theme.text.get_mut("body").unwrap().font = Some(fid);
        engine.set_theme(&theme);

        // Huge string > 4096 bytes must skip caching entirely.
        let huge = "a".repeat(MAX_SHAPED_CACHE_BYTES + 1);
        let huge_req = TextRequest {
            node: "huge",
            text: &huge,
            style_token: "body",
            wrap: false,
            max_lines: None,
            ellipsis: false,
            geometry: false,
            axes: &[],
            features: &[],
            spans: &[],
        };
        let _ = engine.text(&huge_req, 500.0);
        let after_first_huge = engine.backend().shape_calls;
        let _ = engine.text(&huge_req, 500.0);
        assert!(
            engine.backend().shape_calls > after_first_huge,
            "huge strings > 4096 bytes must bypass shaped cache"
        );
        assert_eq!(engine.shaped_cache.len(), 0);

        // Churn beyond MAX_SHAPED_CACHE_ENTRIES (2048): cache stays capped and LRU evicts oldest.
        let total_entries = MAX_SHAPED_CACHE_ENTRIES + 64;
        for i in 0..total_entries {
            let s = format!("a{i}");
            let req = TextRequest {
                node: "churn",
                text: &s,
                style_token: "body",
                wrap: false,
                max_lines: None,
                ellipsis: false,
                geometry: false,
                axes: &[],
                features: &[],
                spans: &[],
            };
            let _ = engine.text(&req, 500.0);
            assert!(engine.shaped_cache.len() <= MAX_SHAPED_CACHE_ENTRIES);
        }
        assert_eq!(engine.shaped_cache.len(), MAX_SHAPED_CACHE_ENTRIES);

        // Newest entry is still cached (0 new backend calls).
        let newest = format!("a{}", total_entries - 1);
        let newest_req = TextRequest {
            node: "churn",
            text: &newest,
            style_token: "body",
            wrap: false,
            max_lines: None,
            ellipsis: false,
            geometry: false,
            axes: &[],
            features: &[],
            spans: &[],
        };
        let before_hit = engine.backend().shape_calls;
        let _ = engine.text(&newest_req, 500.0);
        assert_eq!(engine.backend().shape_calls, before_hit);

        // Evicted oldest entry ("a0") must miss and re-shape.
        let oldest_req = TextRequest {
            node: "churn",
            text: "a0",
            style_token: "body",
            wrap: false,
            max_lines: None,
            ellipsis: false,
            geometry: false,
            axes: &[],
            features: &[],
            spans: &[],
        };
        let _ = engine.text(&oldest_req, 500.0);
        assert!(engine.backend().shape_calls > before_hit);
        assert_eq!(engine.shaped_cache.len(), MAX_SHAPED_CACHE_ENTRIES);
    }
}
