//! Pixel text: Parley 0.13 over host-registered font bytes and variation axes, behind `Measure`.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use parley::fontique::{Blob, Collection, CollectionOptions, FontInfoOverride};
use parley::setting::{FontVariation, Tag};
use parley::style::{
    FontFamily, FontStyle, FontVariations, FontWeight, FontWidth, OverflowWrap, StyleProperty,
    TextWrapMode,
};
use parley::{BreakReason, FontContext, Layout, LayoutContext, PositionedLayoutItem};
use unicode_segmentation::UnicodeSegmentation;

use crate::bind::Bound;
use crate::layout::{
    Avail, Constraint, FontId, Glyph, Leaf, Measure, Run, Stop, TextLayout, TextLine, TextRequest,
};
use crate::theme::Theme;

/// Why registering font bytes with [`PixelMeasure`] failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontError {
    InvalidFont,
    InvalidAxis,
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFont => f.write_str("empty or unparseable font data"),
            Self::InvalidAxis => f.write_str("font variation axis must be finite"),
        }
    }
}

impl std::error::Error for FontError {}

#[derive(Clone)]
struct RegisteredFont {
    bytes: Vec<u8>,
    wght: f32,
    wdth: f32,
    slnt: f32,
    family_name: String,
}

/// The shipped Pixels engine: Parley 0.13 shaping over host-registered font bytes in logical px,
/// with OS font discovery disabled.
pub struct PixelMeasure {
    font_cx: FontContext,
    layout_cx: LayoutContext<()>,
    fonts: Vec<RegisteredFont>,
    styles: BTreeMap<String, (FontId, f32)>,
}

impl Default for PixelMeasure {
    fn default() -> Self {
        Self::new()
    }
}

impl PixelMeasure {
    pub fn new() -> Self {
        let font_cx = FontContext {
            collection: Collection::new(CollectionOptions { shared: false, system_fonts: false }),
            source_cache: Default::default(),
        };
        let mut measure = Self {
            font_cx,
            layout_cx: LayoutContext::new(),
            fonts: Vec::new(),
            styles: BTreeMap::new(),
        };
        measure.set_theme(&Theme::std());
        measure
    }

    /// Register raw font bytes at the given `(wght, wdth, slnt)` variation coordinates and assign a
    /// deterministic sequential [`FontId`] (deduplicating identical `(bytes, wght, wdth, slnt)`).
    pub fn register_font(
        &mut self,
        bytes: Vec<u8>,
        wght: f32,
        wdth: f32,
        slnt: f32,
    ) -> Result<FontId, FontError> {
        if !wght.is_finite() || !wdth.is_finite() || !slnt.is_finite() {
            return Err(FontError::InvalidAxis);
        }
        if bytes.is_empty() {
            return Err(FontError::InvalidFont);
        }
        if let Some((idx, _)) = self.fonts.iter().enumerate().find(|(_, f)| {
            f.bytes == bytes && f.wght == wght && f.wdth == wdth && f.slnt == slnt
        }) {
            return Ok(FontId(idx as u32));
        }
        let id = FontId(self.fonts.len() as u32);
        let family_name = format!("thing-font-{}", id.0);
        let blob = Blob::new(Arc::new(bytes.clone()));
        let registered = self.font_cx.collection.register_fonts(
            blob,
            Some(FontInfoOverride {
                family_name: Some(&family_name),
                width: None,
                style: None,
                weight: None,
                axes: None,
            }),
        );
        if registered.is_empty() {
            return Err(FontError::InvalidFont);
        }
        self.fonts.push(RegisteredFont { bytes, wght, wdth, slnt, family_name });
        Ok(id)
    }

    /// Read-only access to the registered font bytes and `(wght, wdth, slnt)` axes for `id`.
    pub fn font_data(&self, id: FontId) -> Option<(&[u8], f32, f32, f32)> {
        self.fonts.get(id.0 as usize).map(|f| (f.bytes.as_slice(), f.wght, f.wdth, f.slnt))
    }

    fn resolve_style(&self, token: &str) -> (FontId, f32) {
        self.styles.get(token).copied().unwrap_or((FontId(0), 16.0))
    }

    fn build_layout(
        &mut self,
        text: &str,
        font_size: f32,
        font: &RegisteredFont,
        wrap: bool,
    ) -> Layout<()> {
        let mut builder = self.layout_cx.ranged_builder(&mut self.font_cx, text, 1.0, false);
        builder.push_default(StyleProperty::FontSize(font_size));
        builder.push_default(StyleProperty::FontFamily(FontFamily::named(&font.family_name)));
        builder.push_default(StyleProperty::FontWeight(FontWeight::new(font.wght)));
        builder.push_default(StyleProperty::FontWidth(FontWidth::from_percentage(font.wdth)));
        let style = if font.slnt == 0.0 {
            FontStyle::Normal
        } else {
            FontStyle::Oblique(Some(font.slnt))
        };
        builder.push_default(StyleProperty::FontStyle(style));
        let vars = [
            FontVariation { tag: Tag::new(b"wght"), value: font.wght },
            FontVariation { tag: Tag::new(b"wdth"), value: font.wdth },
            FontVariation { tag: Tag::new(b"slnt"), value: font.slnt },
        ];
        builder.push_default(StyleProperty::FontVariations(FontVariations::List(Cow::Borrowed(&vars))));
        if wrap {
            builder.push_default(StyleProperty::TextWrapMode(TextWrapMode::Wrap));
            builder.push_default(StyleProperty::OverflowWrap(OverflowWrap::BreakWord));
        } else {
            builder.push_default(StyleProperty::TextWrapMode(TextWrapMode::NoWrap));
        }
        builder.build(text)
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
        let mut spans = Vec::new();
        let bytes = text.as_bytes();
        let mut line_start = 0usize;
        let mut skip_until = 0usize;
        for (i, &b) in bytes.iter().enumerate() {
            if i < skip_until {
                continue;
            }
            if bytes[i..].starts_with(b"\r\n") {
                spans.push((line_start, i + 2, true));
                line_start = i + 2;
                skip_until = line_start;
            } else if b == b'\n' || b == b'\r' {
                spans.push((line_start, i + 1, true));
                line_start = i + 1;
                skip_until = line_start;
            }
        }
        spans.push((line_start, text.len(), false));

        let count = spans.len().min(cap);
        let total_h = count as f32 * font_size;
        let mut lines = Vec::new();
        if collect_lines {
            for (idx, (s, e, explicit)) in spans.into_iter().take(cap).enumerate() {
                let start_u32 = s as u32;
                let end_u32 = e as u32;
                let stops = match boundaries {
                    Some(boundaries) => {
                        let mut out: Vec<Stop> = boundaries
                            .range(start_u32..end_u32)
                            .map(|&byte| Stop { byte, x: 0.0 })
                            .collect();
                        if !explicit && e == text.len() {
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
                });
            }
        }
        ((0.0, total_h), lines)
    }

    /// One shared layout/truncation path serving both `Measure::measure` and `Measure::text`.
    fn shape_lines(
        &mut self,
        text: &str,
        style_token: &str,
        wrap: bool,
        max_lines: Option<u32>,
        room: Avail,
        collect_lines: bool,
        geometry: bool,
    ) -> ((f32, f32), Vec<TextLine>) {
        let (font_id, font_size) = self.resolve_style(style_token);
        let cap = max_lines.map_or(usize::MAX, |n| n as usize);
        let boundaries: Option<BTreeSet<u32>> = (collect_lines && geometry).then(|| {
            text.grapheme_indices(true)
                .map(|(i, _)| i as u32)
                .chain(std::iter::once(text.len() as u32))
                .collect()
        });
        let Some(font) = self.fonts.get(font_id.0 as usize).cloned() else {
            return Self::fallback_lines(text, font_id, font_size, cap, collect_lines, boundaries.as_ref());
        };
        let mut layout = self.build_layout(text, font_size, &font, wrap);
        let min_content = if wrap && room == Avail::MinContent {
            let min_w = layout.calculate_content_widths().min;
            layout.break_all_lines(Some(min_w));
            Some(min_w)
        } else {
            let max_advance = match room {
                Avail::Definite(w) if wrap && w.is_finite() => Some(w.max(0.0)),
                _ => None,
            };
            layout.break_all_lines(max_advance);
            None
        };

        let mut max_w = 0.0f32;
        let mut total_h = 0.0f32;
        let mut lines = Vec::new();
        for line in layout.lines().take(cap) {
            let m = line.metrics();
            let line_w = (m.advance - m.hanging_advance).max(0.0);
            max_w = max_w.max(line_w);
            total_h = m.block_max_coord;

            if collect_lines {
                let mut glyphs = Vec::new();
                for item in line.items() {
                    if let PositionedLayoutItem::GlyphRun(glyph_run) = item {
                        glyphs.extend(glyph_run.positioned_glyphs().map(|g| Glyph {
                            id: g.id,
                            x: g.x,
                            y: g.y - m.block_min_coord,
                        }));
                    }
                }
                let range = line.text_range();
                let stops = match &boundaries {
                    Some(boundaries) => {
                        let mut by_byte = BTreeMap::<u32, f32>::new();
                        let end = range.end as u32;
                        let mut last_cluster: Option<(usize, f32, f32, bool)> = None;
                        for run in line.runs() {
                            for cluster in run.visual_clusters() {
                                let Some(left) = cluster.visual_offset() else { continue };
                                let c_range = cluster.text_range();
                                let adv = cluster.advance();
                                let rtl = cluster.is_rtl();
                                if last_cluster.is_none_or(|(prev_end, _, _, _)| c_range.end > prev_end) {
                                    last_cluster = Some((c_range.end, left, adv, rtl));
                                }
                                let byte = c_range.start as u32;
                                if boundaries.contains(&byte) {
                                    let x = if rtl { left + adv } else { left };
                                    by_byte.entry(byte).or_insert(x);
                                }
                            }
                        }
                        if line.break_reason() == BreakReason::None && range.end == text.len() {
                            let end_x = last_cluster.map_or(m.offset + m.inline_min_coord, |(_, left, adv, rtl)| {
                                if rtl { left } else { left + adv }
                            });
                            by_byte.entry(end).or_insert(end_x);
                        }
                        by_byte.into_iter().map(|(byte, x)| Stop { byte, x }).collect()
                    }
                    None => Vec::new(),
                };
                lines.push(TextLine {
                    y: m.block_min_coord,
                    height: m.line_height,
                    run: Run::Glyphs { font: font_id, size: font_size, glyphs },
                    source: (range.start as u32, range.end as u32),
                    stops,
                });
            }
        }

        if let Some(min_w) = min_content {
            max_w = max_w.max(min_w);
        }
        ((max_w, total_h), lines)
    }

    fn line_height(&mut self, style_token: &str) -> f32 {
        let ((_, h), _) = self.shape_lines(" ", style_token, false, Some(1), Avail::MaxContent, false, false);
        h
    }
}

impl Measure for PixelMeasure {
    fn set_theme(&mut self, theme: &Theme) {
        self.styles.clear();
        for (token, style) in &theme.text {
            let font = style.font.unwrap_or(FontId(0));
            let size = if style.size.is_finite() && style.size > 0.0 { style.size } else { 16.0 };
            self.styles.insert(token.clone(), (font, size));
        }
    }

    fn measure(&mut self, leaf: &Leaf, constraint: Constraint) -> (f32, f32) {
        match leaf {
            Leaf::Text { content, style_token, wrap, max_lines, .. } => {
                let text = match content {
                    Bound::Text(text) => text.as_str(),
                    _ => "",
                };
                let room = constraint.known[0].map(Avail::Definite).unwrap_or(constraint.available[0]);
                let (size, _) = self.shape_lines(text, style_token, *wrap, *max_lines, room, false, false);
                size
            }
            Leaf::TextInput { multiline, .. } => {
                let lh = self.line_height("thing.text").max(self.line_height("thing.text.placeholder"));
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
        let (_, lines) = self.shape_lines(
            request.text,
            request.style_token,
            request.wrap,
            request.max_lines,
            Avail::Definite(width),
            true,
            request.geometry,
        );
        TextLayout { lines }
    }
}
