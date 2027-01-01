//! Pure-Rust `WebMeasure` implementing `thing_core::layout::Measure` via `harfrust`
//! over `thing_text::TextEngine`.

use std::sync::Arc;

use harfrust::font::{Blob, Font};
use harfrust::{Buffer, Direction, Feature, Script as HbScript, ShapeOptions, ShaperFont, Tag};
use thing_core::layout::{
    Constraint, FontAxis, FontFeature, FontId, FontTag, Leaf, Measure, TextDir, TextLayout,
    TextLine, TextRequest,
};
use thing_core::theme::Theme;
use thing_text::{FontBackend, TextEngine};

pub use thing_text::{
    FaceId, FallbackFont, FontError, FontFallbackChain, FontMetrics, QuantizedAxes, QuantizedAxis,
    RichSpan, ShapeParagraph, ShapedGlyph, ShapedLine, ShapedLineGlyph, ShapedParagraph, ShapedRun,
    TextLineMetrics, merge_axes,
};

use crate::glyphs::BoundedCache;

pub const MAX_VARIED_ENTRIES: usize = 256;

fn font_metrics_from_harfrust(font: &Font) -> FontMetrics {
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
    FontMetrics {
        upem,
        ascender,
        descender,
        line_gap,
        cap_height,
        x_height,
    }
}

struct FaceEntry {
    bytes: Arc<Vec<u8>>,
    face_index: u32,
    base_font: Font,
    upem: u16,
}

struct VariedEntry {
    font: Font,
    metrics: FontMetrics,
}

pub struct HarfRustBackend {
    faces: Vec<FaceEntry>,
    varied: BoundedCache<(FaceId, QuantizedAxes), VariedEntry, MAX_VARIED_ENTRIES>,
    shape_buffer: Buffer,
}

impl Default for HarfRustBackend {
    fn default() -> Self {
        Self {
            faces: Vec::new(),
            varied: BoundedCache::default(),
            shape_buffer: Buffer::new(),
        }
    }
}

impl HarfRustBackend {
    fn register_face(&mut self, bytes: Vec<u8>, face_index: u32) -> Result<FaceId, FontError> {
        if bytes.is_empty() {
            return Err(FontError::InvalidFont);
        }
        if let Some((idx, _)) = self
            .faces
            .iter()
            .enumerate()
            .find(|(_, f)| f.face_index == face_index && f.bytes.as_slice() == bytes.as_slice())
        {
            return Ok(FaceId(idx as u32));
        }
        let arc: Arc<Vec<u8>> = Arc::new(bytes);
        let blob: Arc<dyn AsRef<[u8]> + Send + Sync> = arc.clone();
        let font = match Font::new(Blob::Shared(blob.clone()), face_index) {
            Some(f) => f,
            None => {
                if face_index > 0 && Font::new(Blob::Shared(blob), 0).is_some() {
                    return Err(FontError::InvalidFaceIndex);
                }
                return Err(FontError::InvalidFont);
            }
        };
        let raw_upem = font.metrics().raw_units_per_em;
        if raw_upem == 0 {
            return Err(FontError::InvalidFont);
        }
        let upem = font.units_per_em();
        let id = FaceId(self.faces.len() as u32);
        self.faces.push(FaceEntry {
            bytes: arc,
            face_index,
            base_font: font,
            upem,
        });
        Ok(id)
    }

    fn face_bytes(&self, face: FaceId) -> Option<(&[u8], u32)> {
        self.faces
            .get(face.0 as usize)
            .map(|f| (f.bytes.as_slice(), f.face_index))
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
            let metrics = font_metrics_from_harfrust(&font);
            Ok(VariedEntry { font, metrics })
        })
    }
}

impl FontBackend for HarfRustBackend {
    fn face_upem(&self, face: FaceId) -> Result<u16, FontError> {
        self.faces
            .get(face.0 as usize)
            .map(|f| f.upem)
            .ok_or(FontError::UnknownFace(face))
    }

    fn has_axis(&self, face: FaceId, tag: FontTag) -> Result<bool, FontError> {
        let entry = self
            .faces
            .get(face.0 as usize)
            .ok_or(FontError::UnknownFace(face))?;
        Ok(thing_text::emoji::has_axis(&entry.bytes, entry.face_index, tag))
    }

    fn font_metrics(&mut self, face: FaceId, axes: &[FontAxis]) -> Result<FontMetrics, FontError> {
        Ok(self.get_or_build(face, axes)?.metrics)
    }

    fn nominal_glyph(
        &mut self,
        face: FaceId,
        _axes: &[FontAxis],
        ch: char,
    ) -> Result<Option<u32>, FontError> {
        let entry = self
            .faces
            .get(face.0 as usize)
            .ok_or(FontError::UnknownFace(face))?;
        Ok(entry.base_font.charmap().map_unicode(ch).map(|g| g.to_u32()))
    }

    fn shape_utf8(
        &mut self,
        face: FaceId,
        axes: &[FontAxis],
        text: &str,
        dir: TextDir,
        script: FontTag,
        features: &[FontFeature],
        out: &mut Vec<ShapedGlyph>,
    ) -> Result<(), FontError> {
        out.clear();
        if text.is_empty() {
            return Ok(());
        }
        let q_axes = QuantizedAxes::from_axes(axes)?;
        let key = (face, q_axes.clone());
        let faces = &self.faces;
        let entry = self.varied.get_or_try_insert_with(key, || {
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
            let metrics = font_metrics_from_harfrust(&font);
            Ok(VariedEntry { font, metrics })
        })?;
        let shaper_font = ShaperFont::new(&entry.font);

        self.shape_buffer.clear();
        self.shape_buffer.push_str(text);
        self.shape_buffer.set_direction(match dir {
            TextDir::Ltr => Direction::LeftToRight,
            TextDir::Rtl => Direction::RightToLeft,
        });
        self.shape_buffer
            .set_script(HbScript::from_iso15924_tag(Tag::from_be_bytes(script.0)));
        self.shape_buffer.guess_segment_properties();

        let hb_feats: Vec<Feature> = features
            .iter()
            .map(|f| Feature {
                tag: Tag::from_be_bytes(f.tag.0),
                value: f.value,
                start: f.start,
                end: f.end,
            })
            .collect();

        let _ = harfrust::shape(
            &shaper_font,
            &mut self.shape_buffer,
            ShapeOptions::new().features(&hb_feats),
        );

        let infos = self.shape_buffer.glyph_infos();
        let positions = self.shape_buffer.glyph_positions();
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

pub struct WebMeasure(TextEngine<HarfRustBackend>);

impl Default for WebMeasure {
    fn default() -> Self {
        Self::new()
    }
}

impl WebMeasure {
    pub fn new() -> Self {
        Self(TextEngine::new(HarfRustBackend::default()))
    }

    pub fn theme_errors(&self) -> &[(String, FontError)] {
        self.0.theme_errors()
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
        let _ = QuantizedAxes::from_axes(axes)?;
        let face = self.0.backend_mut().register_face(bytes, 0)?;
        self.0.register_face_axes(face, axes)
    }

    pub fn register_face_font(
        &mut self,
        bytes: Vec<u8>,
        face_index: u32,
    ) -> Result<(FaceId, FontId), FontError> {
        let face = self.0.backend_mut().register_face(bytes, face_index)?;
        let id = self.0.intern_default_font_id(face);
        Ok((face, id))
    }

    pub fn register_font_variant(
        &mut self,
        base_font_id: FontId,
        bold: bool,
        italic: bool,
        bytes: Vec<u8>,
        face_index: u32,
    ) -> Result<FaceId, FontError> {
        let (base_face, _) = self
            .0
            .font_face(base_font_id)
            .ok_or(FontError::UnknownFace(FaceId(base_font_id.0)))?;
        let variant_face = self.0.backend_mut().register_face(bytes, face_index)?;
        self.0
            .register_face_variant(base_face, bold, italic, variant_face)?;
        Ok(variant_face)
    }

    pub fn font_data(&self, id: FontId) -> Option<(&[u8], u32, &[FontAxis])> {
        let (face, axes) = self.0.font_axes(id)?;
        let (bytes, face_index) = self.0.backend().face_bytes(face)?;
        Some((bytes, face_index, axes))
    }

    pub fn font_face(&self, id: FontId) -> Option<(FaceId, &QuantizedAxes)> {
        self.0.font_face(id)
    }

    pub fn font_count(&self) -> usize {
        self.0.font_count()
    }

    pub fn set_fallback_chain(&mut self, chain: FontFallbackChain) {
        self.0.set_fallback_chain(chain);
    }

    pub fn set_font_fallback(
        &mut self,
        font_ids: &[FontId],
        inherit_axes: bool,
    ) -> Result<(), String> {
        self.0.set_font_fallback(font_ids, inherit_axes)
    }

    pub fn fallback_chain(&self) -> &FontFallbackChain {
        self.0.fallback_chain()
    }

    pub fn font_line_metrics(
        &mut self,
        face: FaceId,
        axes: &[FontAxis],
        size_px: f32,
    ) -> Result<TextLineMetrics, FontError> {
        self.0.font_line_metrics(face, axes, size_px)
    }

    pub fn shape_paragraph(&mut self, req: &ShapeParagraph<'_>) -> Result<ShapedParagraph, FontError> {
        self.0.shape_paragraph(req)
    }

    /// Shape `request` within `width` logical px and return positioned `TextLine` glyph runs.
    pub fn glyphs(&mut self, request: &TextRequest, width: f32) -> Vec<TextLine> {
        self.0.text(request, width).lines
    }
}

impl Measure for WebMeasure {
    fn set_theme(&mut self, theme: &Theme) {
        self.0.set_theme(theme);
    }

    fn measure(&mut self, leaf: &Leaf, constraint: Constraint) -> (f32, f32) {
        self.0.measure(leaf, constraint)
    }

    fn text(&mut self, request: &TextRequest, width: f32) -> TextLayout {
        self.0.text(request, width)
    }
}

#[cfg(test)]
mod tests {
    use thing_core::layout::Run;

    use super::*;

    fn ubuntu_sans() -> Vec<u8> {
        include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf").to_vec()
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

        let node = String::from("txt");
        let light = [FontAxis { tag: FontTag::WGHT, value: 300.0 }];
        let heavy = [FontAxis { tag: FontTag::WGHT, value: 800.0 }];
        let req_light = TextRequest {
            node: &node,
            text: "MMMMMM",
            style_token: "body",
            wrap: false,
            max_lines: None,
            ellipsis: false,
            geometry: true,
            axes: &light,
            features: &[],
            spans: &[],
        };
        let req_heavy = TextRequest { axes: &heavy, ..req_light };

        let lay_light = m.text(&req_light, 1000.0);
        let lay_heavy = m.text(&req_heavy, 1000.0);
        let w_light = lay_light.lines[0].spans[0].x_max;
        let w_heavy = lay_heavy.lines[0].spans[0].x_max;
        assert!(w_heavy > w_light, "wght=800 ({w_heavy}) should be wider than wght=300 ({w_light})");

        let glyphs_out = m.glyphs(&req_heavy, 1000.0);
        assert_eq!(glyphs_out, lay_heavy.lines);
        let Run::Glyphs { font, glyphs, .. } = &glyphs_out[0].runs[0];
        assert_eq!(*font, fid);
        assert_eq!(glyphs.len(), 6);
    }

    #[test]
    fn opentype_feature_liga_toggles_ligature_shaping() {
        let mut m = WebMeasure::new();
        let fid = m.register_font(ubuntu_sans()).unwrap();
        let mut theme = Theme::std();
        theme.text.get_mut("body").unwrap().font = Some(fid);
        m.set_theme(&theme);

        let node = String::from("lig");
        let liga_on = [FontFeature { tag: FontTag::LIGA, value: 1, start: 0, end: u32::MAX }];
        let liga_off = [FontFeature { tag: FontTag::LIGA, value: 0, start: 0, end: u32::MAX }];

        let req_on = TextRequest {
            node: &node,
            text: "fi",
            style_token: "body",
            wrap: false,
            max_lines: None,
            ellipsis: false,
            geometry: true,
            axes: &[],
            features: &liga_on,
            spans: &[],
        };
        let req_off = TextRequest { features: &liga_off, ..req_on };

        let lay_on = m.text(&req_on, 200.0);
        let lay_off = m.text(&req_off, 200.0);
        let Run::Glyphs { glyphs: g_on, .. } = &lay_on.lines[0].runs[0];
        let Run::Glyphs { glyphs: g_off, .. } = &lay_off.lines[0].runs[0];
        assert_eq!(g_on.len(), 1, "liga=1 should merge 'fi' into 1 ligature glyph");
        assert_eq!(g_off.len(), 2, "liga=0 should emit 2 separate glyphs for 'fi'");
    }

    #[test]
    fn bidi_reordering_and_wrapping_produce_visual_spans_and_multiple_lines() {
        let mut m = WebMeasure::new();
        let fid = m.register_font(ubuntu_sans()).unwrap();
        let mut theme = Theme::std();
        theme.text.get_mut("body").unwrap().font = Some(fid);
        m.set_theme(&theme);

        let node = String::from("bidi");
        let wrapped = m.text(
            &TextRequest {
                node: &node,
                text: "alpha beta gamma delta",
                style_token: "body",
                wrap: true,
                max_lines: None,
                ellipsis: false,
                geometry: true,
                axes: &[],
                features: &[],
                spans: &[],
            },
            70.0,
        );
        assert!(wrapped.lines.len() >= 2, "narrow width must wrap into multiple lines");
        for pair in wrapped.lines.windows(2) {
            assert!(pair[1].y > pair[0].y);
            assert_eq!(pair[0].source.1, pair[1].source.0);
        }

        let face = m.font_face(fid).unwrap().0;
        let rtl_para = m
            .shape_paragraph(&ShapeParagraph {
                spans: &[RichSpan {
                    text: "abc \u{05D0}\u{05D1}\u{05D2}",
                    face,
                    size_px: 16.0,
                    axes: &[],
                    features: &[],
                    bold: false,
                    italic: false,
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
    fn font_store_bounds_varied_cache_at_max_entries() {
        let mut m = WebMeasure::new();
        let fid = m.register_font(ubuntu_sans()).unwrap();
        let mut theme = Theme::std();
        theme.text.get_mut("body").unwrap().font = Some(fid);
        m.set_theme(&theme);

        let node = String::from("var-cap");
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
                    ellipsis: false,
                    geometry: false,
                    axes: &axes,
                    features: &[],
                    spans: &[],
                },
                500.0,
            );
            assert!(
                m.0.backend().varied.len() <= MAX_VARIED_ENTRIES,
                "varied cache exceeded bound: {} > {}",
                m.0.backend().varied.len(),
                MAX_VARIED_ENTRIES
            );
        }
        assert!(m.0.backend().varied.len() > 0);
        assert!(m.0.backend().varied.len() <= MAX_VARIED_ENTRIES);
    }
}
