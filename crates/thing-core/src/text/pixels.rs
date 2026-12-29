//! Pixel text: Parley 0.13 over host-registered font bytes and variation axes, behind `Measure`.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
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

struct SharedFontBytes(Arc<[u8]>);

impl AsRef<[u8]> for SharedFontBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

struct RegisteredFont {
    bytes: Arc<[u8]>,
    wght: f32,
    wdth: f32,
    slnt: f32,
    family_name: String,
}

const SHAPE_CACHE_CAP: usize = 2048;
const MAX_CACHED_TEXT_BYTES: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum RoomKey {
    MinContent,
    MaxContent,
    Definite(u32),
    DefiniteNonFinite,
}

impl RoomKey {
    fn from_avail(room: Avail) -> Self {
        match room {
            Avail::MinContent => Self::MinContent,
            Avail::MaxContent => Self::MaxContent,
            Avail::Definite(w) if w.is_finite() => {
                let clamped = w.max(0.0);
                let norm = if clamped == 0.0 { 0.0 } else { clamped };
                Self::Definite(norm.to_bits())
            }
            Avail::Definite(_) => Self::DefiniteNonFinite,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct ShapeStyleKey(FontId, u32, bool, Option<u32>, RoomKey, bool, bool);

type ShapeCacheValue = ((f32, f32), Arc<[TextLine]>);

#[derive(Default)]
struct ShapeCacheGen {
    entries: HashMap<ShapeStyleKey, HashMap<Box<str>, ShapeCacheValue>>,
    count: usize,
}

struct ShapeCache {
    hot: ShapeCacheGen,
    warm: ShapeCacheGen,
    empty_lines: Arc<[TextLine]>,
}

impl ShapeCache {
    fn new() -> Self {
        Self {
            hot: ShapeCacheGen::default(),
            warm: ShapeCacheGen::default(),
            empty_lines: Arc::from([]),
        }
    }

    fn clear(&mut self) {
        self.hot.entries.clear();
        self.hot.count = 0;
        self.warm.entries.clear();
        self.warm.count = 0;
    }

    fn rotate_if_full(&mut self) {
        if self.hot.count >= SHAPE_CACHE_CAP {
            self.warm = std::mem::take(&mut self.hot);
        }
    }

    fn get(&mut self, style: ShapeStyleKey, text: &str) -> Option<&ShapeCacheValue> {
        if self.hot.entries.get(&style).is_some_and(|inner| inner.contains_key(text)) {
            return self.hot.entries.get(&style).and_then(|inner| inner.get(text));
        }
        if let Some(warm_inner) = self.warm.entries.get_mut(&style)
            && let Some((boxed_text, val)) = warm_inner.remove_entry(text)
        {
            self.warm.count -= 1;
            if warm_inner.is_empty() {
                self.warm.entries.remove(&style);
            }
            self.rotate_if_full();
            let hot_inner = self.hot.entries.entry(style).or_default();
            if hot_inner.insert(boxed_text, val).is_none() {
                self.hot.count += 1;
            }
            return self.hot.entries.get(&style).and_then(|inner| inner.get(text));
        }
        None
    }

    fn insert(&mut self, style: ShapeStyleKey, text: &str, val: ShapeCacheValue) {
        self.rotate_if_full();
        let inner = self.hot.entries.entry(style).or_default();
        if let Some(existing) = inner.get_mut(text) {
            *existing = val;
        } else {
            inner.insert(Box::from(text), val);
            self.hot.count += 1;
        }
    }
}

/// The shipped Pixels engine: Parley 0.13 shaping over host-registered font bytes in logical px,
/// with OS font discovery disabled.
pub struct PixelMeasure {
    font_cx: FontContext,
    layout_cx: LayoutContext<()>,
    fonts: Vec<RegisteredFont>,
    styles: BTreeMap<String, (FontId, f32)>,
    cache: ShapeCache,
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
            cache: ShapeCache::new(),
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
            f.bytes.as_ref() == bytes.as_slice() && f.wght == wght && f.wdth == wdth && f.slnt == slnt
        }) {
            return Ok(FontId(idx as u32));
        }
        let id = FontId(self.fonts.len() as u32);
        let family_name = format!("thing-font-{}", id.0);
        let bytes: Arc<[u8]> = Arc::from(bytes);
        let blob = Blob::new(Arc::new(SharedFontBytes(Arc::clone(&bytes))));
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
        self.cache.clear();
        Ok(id)
    }

    /// Read-only access to the registered font bytes and `(wght, wdth, slnt)` axes for `id`.
    pub fn font_data(&self, id: FontId) -> Option<(&[u8], f32, f32, f32)> {
        self.fonts.get(id.0 as usize).map(|f| (f.bytes.as_ref(), f.wght, f.wdth, f.slnt))
    }

    fn resolve_style(&self, token: &str) -> (FontId, f32) {
        self.styles.get(token).copied().unwrap_or((FontId(0), 16.0))
    }

    #[allow(clippy::too_many_arguments)]
    fn build_layout(
        font_cx: &mut FontContext,
        layout_cx: &mut LayoutContext<()>,
        text: &str,
        font_size: f32,
        family_name: &str,
        wght: f32,
        wdth: f32,
        slnt: f32,
        wrap: bool,
    ) -> Layout<()> {
        let mut builder = layout_cx.ranged_builder(font_cx, text, 1.0, false);
        builder.push_default(StyleProperty::FontSize(font_size));
        builder.push_default(StyleProperty::FontFamily(FontFamily::named(family_name)));
        builder.push_default(StyleProperty::FontWeight(FontWeight::new(wght)));
        builder.push_default(StyleProperty::FontWidth(FontWidth::from_percentage(wdth)));
        let style = if slnt == 0.0 {
            FontStyle::Normal
        } else {
            FontStyle::Oblique(Some(slnt))
        };
        builder.push_default(StyleProperty::FontStyle(style));
        let vars = [
            FontVariation { tag: Tag::new(b"wght"), value: wght },
            FontVariation { tag: Tag::new(b"wdth"), value: wdth },
            FontVariation { tag: Tag::new(b"slnt"), value: slnt },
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
    ) -> ((f32, f32), Arc<[TextLine]>) {
        let (font_id, font_size) = self.resolve_style(style_token);
        let cap = max_lines.map_or(usize::MAX, |n| n as usize);
        let Some(font) = self.fonts.get(font_id.0 as usize) else {
            let boundaries: Option<BTreeSet<u32>> = (collect_lines && geometry).then(|| {
                text.grapheme_indices(true)
                    .map(|(i, _)| i as u32)
                    .chain(std::iter::once(text.len() as u32))
                    .collect()
            });
            let (size, lines) =
                Self::fallback_lines(text, font_id, font_size, cap, collect_lines, boundaries.as_ref());
            let arc_lines = if collect_lines {
                Arc::from(lines)
            } else {
                Arc::clone(&self.cache.empty_lines)
            };
            return (size, arc_lines);
        };

        let cacheable = text.len() <= MAX_CACHED_TEXT_BYTES;
        let style_key = ShapeStyleKey(
            font_id,
            font_size.to_bits(),
            wrap,
            max_lines,
            RoomKey::from_avail(room),
            collect_lines,
            geometry,
        );
        if cacheable && let Some((size, lines)) = self.cache.get(style_key, text) {
            return (*size, Arc::clone(lines));
        }

        let boundaries: Option<BTreeSet<u32>> = (collect_lines && geometry).then(|| {
            text.grapheme_indices(true)
                .map(|(i, _)| i as u32)
                .chain(std::iter::once(text.len() as u32))
                .collect()
        });
        let wght = font.wght;
        let wdth = font.wdth;
        let slnt = font.slnt;
        let mut layout = Self::build_layout(
            &mut self.font_cx,
            &mut self.layout_cx,
            text,
            font_size,
            &font.family_name,
            wght,
            wdth,
            slnt,
            wrap,
        );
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
        let size = (max_w, total_h);
        let arc_lines = if collect_lines {
            Arc::from(lines)
        } else {
            Arc::clone(&self.cache.empty_lines)
        };
        if cacheable {
            self.cache.insert(style_key, text, (size, Arc::clone(&arc_lines)));
        }
        (size, arc_lines)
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
        TextLayout { lines: lines.to_vec() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use thing_contract::NodeId;

    fn ubuntu_sans() -> Vec<u8> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../Resources/Fonts/UbuntuSans[wdth,wght].ttf");
        std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    fn assert_layout_bits_eq(a: &TextLayout, b: &TextLayout) {
        assert_eq!(a.lines.len(), b.lines.len());
        for (la, lb) in a.lines.iter().zip(b.lines.iter()) {
            assert_eq!(la.y.to_bits(), lb.y.to_bits());
            assert_eq!(la.height.to_bits(), lb.height.to_bits());
            assert_eq!(la.source, lb.source);
            assert_eq!(la.stops.len(), lb.stops.len());
            for (sa, sb) in la.stops.iter().zip(lb.stops.iter()) {
                assert_eq!(sa.byte, sb.byte);
                assert_eq!(sa.x.to_bits(), sb.x.to_bits());
            }
            match (&la.run, &lb.run) {
                (
                    Run::Glyphs { font: fa, size: sa, glyphs: ga },
                    Run::Glyphs { font: fb, size: sb, glyphs: gb },
                ) => {
                    assert_eq!(fa, fb);
                    assert_eq!(sa.to_bits(), sb.to_bits());
                    assert_eq!(ga.len(), gb.len());
                    for (gpa, gpb) in ga.iter().zip(gb.iter()) {
                        assert_eq!(gpa.id, gpb.id);
                        assert_eq!(gpa.x.to_bits(), gpb.x.to_bits());
                        assert_eq!(gpa.y.to_bits(), gpb.y.to_bits());
                    }
                }
                _ => assert_eq!(la.run, lb.run),
            }
        }
    }

    #[test]
    fn shape_cache_matches_fresh_across_modes_themes_and_invalidates_before_register() {
        let font = ubuntu_sans();
        let node = NodeId::new("n");
        let text_val = Bound::Text("Hello world from PixelMeasure cache test".into());

        // (b) Measuring BEFORE register_font must not cache fallback and poison post-register results.
        let mut cached = PixelMeasure::new();
        let leaf = Leaf::Text {
            node: &node,
            content: &text_val,
            style_token: "thing.text",
            wrap: true,
            max_lines: None,
        };
        let fallback_sz = cached.measure(
            &leaf,
            Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
        );
        assert_eq!(fallback_sz.0, 0.0);
        assert_eq!(cached.cache.hot.count, 0);
        assert_eq!(cached.cache.warm.count, 0);

        cached.register_font(font.clone(), 400.0, 100.0, 0.0).unwrap();

        let mut fresh = PixelMeasure::new();
        fresh.register_font(font, 400.0, 100.0, 0.0).unwrap();

        // (a) Bit-for-bit identical across MinContent, MaxContent, Definite (including -0.0, neg, NaN),
        // repeated calls, text() with geometry true/false, and set_theme() font-size changes.
        let cases = [
            (true, None, Avail::MinContent),
            (true, None, Avail::MaxContent),
            (true, None, Avail::Definite(120.0)),
            (true, Some(1), Avail::Definite(120.0)),
            (true, None, Avail::Definite(-0.0)),
            (true, None, Avail::Definite(0.0)),
            (true, None, Avail::Definite(-10.0)),
            (true, None, Avail::Definite(f32::NAN)),
            (true, None, Avail::Definite(f32::INFINITY)),
            (false, None, Avail::Definite(80.0)),
        ];

        for &(wrap, max_lines, room) in &cases {
            let l = Leaf::Text {
                node: &node,
                content: &text_val,
                style_token: "thing.text",
                wrap,
                max_lines,
            };
            let c = Constraint { known: [None, None], available: [room, Avail::MaxContent] };
            let m1 = cached.measure(&l, c);
            let m2 = cached.measure(&l, c);
            let mf = fresh.measure(&l, c);
            assert_eq!(m1.0.to_bits(), mf.0.to_bits());
            assert_eq!(m1.1.to_bits(), mf.1.to_bits());
            assert_eq!(m1.0.to_bits(), m2.0.to_bits());
            assert_eq!(m1.1.to_bits(), m2.1.to_bits());
            assert!(m1.0 > 0.0, "registered font must not serve stale 0-width fallback");
        }

        for geometry in [false, true] {
            let req = TextRequest {
                node: &node,
                text: "Hello world from PixelMeasure cache test",
                style_token: "thing.text",
                wrap: true,
                max_lines: None,
                geometry,
            };
            let t1 = cached.text(&req, 120.0);
            let t2 = cached.text(&req, 120.0);
            let tf = fresh.text(&req, 120.0);
            assert_layout_bits_eq(&t1, &tf);
            assert_layout_bits_eq(&t1, &t2);
        }

        // Theme font-size change must invalidate resolved size cleanly.
        let mut big_theme = Theme::std();
        big_theme.text.get_mut("thing.text").unwrap().size = 28.0;
        cached.set_theme(&big_theme);
        fresh.set_theme(&big_theme);

        let sized_c = Constraint {
            known: [Some(140.0), None],
            available: [Avail::Definite(140.0), Avail::MaxContent],
        };
        let mb1 = cached.measure(&leaf, sized_c);
        let mb2 = cached.measure(&leaf, sized_c);
        let mbf = fresh.measure(&leaf, sized_c);
        assert_eq!(mb1.0.to_bits(), mbf.0.to_bits());
        assert_eq!(mb1.1.to_bits(), mbf.1.to_bits());
        assert_eq!(mb1.0.to_bits(), mb2.0.to_bits());
        assert_eq!(mb1.1.to_bits(), mb2.1.to_bits());

        let req_big = TextRequest {
            node: &node,
            text: "Hello world from PixelMeasure cache test",
            style_token: "thing.text",
            wrap: true,
            max_lines: None,
            geometry: true,
        };
        let tb1 = cached.text(&req_big, 140.0);
        let tb2 = cached.text(&req_big, 140.0);
        let tbf = fresh.text(&req_big, 140.0);
        assert_layout_bits_eq(&tb1, &tbf);
        assert_layout_bits_eq(&tb1, &tb2);

        // (c) Cache stays bounded across >2500 distinct strings.
        for i in 0..2600usize {
            let s = Bound::Text(format!("unique-item-{i}"));
            let l = Leaf::Text {
                node: &node,
                content: &s,
                style_token: "thing.text",
                wrap: false,
                max_lines: None,
            };
            cached.measure(
                &l,
                Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
            );
        }
        assert!(cached.cache.hot.count <= SHAPE_CACHE_CAP);
        assert!(cached.cache.warm.count <= SHAPE_CACHE_CAP);
        assert!(cached.cache.warm.count > 0, "rotation should populate warm generation");
    }

    #[test]
    fn shape_cache_skips_oversized_strings_and_hits_return_identical_layouts() {
        let font = ubuntu_sans();
        let node = NodeId::new("n");

        let mut cached = PixelMeasure::new();
        cached.register_font(font.clone(), 400.0, 100.0, 0.0).unwrap();

        let mut fresh = PixelMeasure::new();
        fresh.register_font(font, 400.0, 100.0, 0.0).unwrap();

        // Exactly at MAX_CACHED_TEXT_BYTES is cached; repeated hot & promoted warm hits match.
        let at_limit = "a".repeat(MAX_CACHED_TEXT_BYTES);
        let req_at = TextRequest {
            node: &node,
            text: &at_limit,
            style_token: "thing.text",
            wrap: true,
            max_lines: None,
            geometry: true,
        };
        let first = cached.text(&req_at, 180.0);
        assert_eq!(cached.cache.hot.count, 1);
        let second = cached.text(&req_at, 180.0);
        assert_eq!(cached.cache.hot.count, 1);
        assert_layout_bits_eq(&first, &second);

        // Strings > MAX_CACHED_TEXT_BYTES bypass ShapeCache without increasing entry counts.
        let over_limit = format!("{}\n{}", "word ".repeat(210), "tail".repeat(40));
        assert!(over_limit.len() > MAX_CACHED_TEXT_BYTES);
        let over_bound = Bound::Text(over_limit.clone());
        let leaf_over = Leaf::Text {
            node: &node,
            content: &over_bound,
            style_token: "thing.text",
            wrap: true,
            max_lines: None,
        };
        let c = Constraint {
            known: [None, None],
            available: [Avail::Definite(220.0), Avail::MaxContent],
        };
        let m1 = cached.measure(&leaf_over, c);
        let m2 = fresh.measure(&leaf_over, c);
        assert_eq!(m1.0.to_bits(), m2.0.to_bits());
        assert_eq!(m1.1.to_bits(), m2.1.to_bits());
        assert_eq!(cached.cache.hot.count, 1);
        assert_eq!(cached.cache.warm.count, 0);

        let req_over = TextRequest {
            node: &node,
            text: &over_limit,
            style_token: "thing.text",
            wrap: true,
            max_lines: None,
            geometry: true,
        };
        let t1 = cached.text(&req_over, 220.0);
        let t2 = cached.text(&req_over, 220.0);
        let tf = fresh.text(&req_over, 220.0);
        assert_layout_bits_eq(&t1, &tf);
        assert_layout_bits_eq(&t1, &t2);
        assert_eq!(cached.cache.hot.count, 1);
        assert_eq!(cached.cache.warm.count, 0);

        // Rotate `at_limit` into `warm`, then verify warm->hot promotion hit matches identically.
        for i in 0..SHAPE_CACHE_CAP {
            let s = Bound::Text(format!("rotate-{i}"));
            let l = Leaf::Text {
                node: &node,
                content: &s,
                style_token: "thing.text",
                wrap: false,
                max_lines: None,
            };
            cached.measure(
                &l,
                Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
            );
        }
        assert!(cached.cache.warm.count > 0);
        let promoted = cached.text(&req_at, 180.0);
        assert_layout_bits_eq(&first, &promoted);
    }
}
