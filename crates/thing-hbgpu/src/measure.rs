use thing_core::layout::{Constraint, FontAxis, FontFeature, FontId, FontTag, Leaf, Measure, TextDir, TextLayout, TextRequest};
use thing_core::theme::Theme;
use thing_text::{FontBackend, TextEngine};

pub use thing_text::{
    FallbackFont, FontFallbackChain, RichSpan, ShapeParagraph, ShapedLine, ShapedLineGlyph,
    ShapedParagraph, ShapedRun, TextLineMetrics,
};

use crate::{FaceId, FontError, FontMetrics, HbFontStore, QuantizedAxes, ShapedGlyph};

impl FontBackend for HbFontStore {
    fn face_upem(&self, face: FaceId) -> Result<u16, FontError> {
        HbFontStore::face_upem(self, face)
    }

    fn has_axis(&self, face: FaceId, tag: FontTag) -> Result<bool, FontError> {
        HbFontStore::has_axis(self, face, tag)
    }

    fn font_metrics(&mut self, face: FaceId, axes: &[FontAxis]) -> Result<FontMetrics, FontError> {
        HbFontStore::font_metrics(self, face, axes)
    }

    fn nominal_glyph(
        &mut self,
        face: FaceId,
        axes: &[FontAxis],
        ch: char,
    ) -> Result<Option<u32>, FontError> {
        HbFontStore::nominal_glyph(self, face, axes, ch)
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
        HbFontStore::shape_utf8(self, face, axes, text, dir, script, features, out)
    }
}

pub struct HbGpuMeasure(TextEngine<HbFontStore>);

impl Default for HbGpuMeasure {
    fn default() -> Self {
        Self::new()
    }
}

impl HbGpuMeasure {
    pub fn new() -> Self {
        Self(TextEngine::new(HbFontStore::new()))
    }

    pub fn theme_errors(&self) -> &[(String, FontError)] {
        self.0.theme_errors()
    }

    pub fn register_face(&mut self, bytes: &[u8], face_index: u32) -> Result<FaceId, FontError> {
        self.0.backend_mut().register_face(bytes, face_index)
    }

    /// Register raw font bytes at `face_index` and bind an empty-axis default [`FontId`],
    /// deduplicating by `(FaceId, QuantizedAxes::default())`.
    pub fn register_face_font(
        &mut self,
        bytes: &[u8],
        face_index: u32,
    ) -> Result<(FaceId, FontId), FontError> {
        let face = self.0.backend_mut().register_face(bytes, face_index)?;
        let id = self.0.intern_default_font_id(face);
        Ok((face, id))
    }

    /// Register a static bold/italic variant face for an existing registered `base_font_id`.
    pub fn register_font_variant(
        &mut self,
        base_font_id: FontId,
        bold: bool,
        italic: bool,
        bytes: &[u8],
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

    /// Register raw font bytes at the given `(wght, wdth, slnt)` variation coordinates and assign a
    /// deterministic sequential [`FontId`] (deduplicating identical `(FaceId, QuantizedAxes)`).
    pub fn register_font(
        &mut self,
        bytes: Vec<u8>,
        wght: f32,
        wdth: f32,
        slnt: f32,
    ) -> Result<FontId, FontError> {
        let axes = [
            FontAxis { tag: FontTag::WGHT, value: wght },
            FontAxis { tag: FontTag::WDTH, value: wdth },
            FontAxis { tag: FontTag::SLNT, value: slnt },
        ];
        let _ = QuantizedAxes::from_axes(&axes)?;
        let face = self.0.backend_mut().register_face(&bytes, 0)?;
        self.0.register_face_axes(face, &axes)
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

    pub fn store(&self) -> &HbFontStore {
        self.0.backend()
    }

    pub fn store_mut(&mut self) -> &mut HbFontStore {
        self.0.backend_mut()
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
}

impl Measure for HbGpuMeasure {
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
