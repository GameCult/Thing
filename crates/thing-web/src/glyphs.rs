//! Unscaled SVG glyph outline extraction and caching via `skrifa`.

use std::collections::HashMap;

use skrifa::instance::Size;
use skrifa::outline::{DrawSettings, pen::SvgPen};
use skrifa::raw::TableProvider;
use skrifa::{FontRef, GlyphId, MetadataProvider, Tag};

/// Validate that `bytes` parses as an OpenType/TrueType font with a non-zero `units_per_em`,
/// returning its `units_per_em`.
pub fn parse_upem(bytes: &[u8]) -> Option<u16> {
    let font = FontRef::new(bytes).ok()?;
    let upem = font.head().ok()?.units_per_em();
    (upem > 0).then_some(upem)
}

/// Extract an unhinted, unscaled SVG path string (`M/L/Q/C/Z`) in font units (Y-up from baseline)
/// for `glyph_id` at `(wght, wdth, slnt)`. Returns `None` for invalid fonts, missing glyphs,
/// non-outline (color/bitmap) glyphs, or empty outlines (e.g. whitespace).
pub fn extract_svg_outline(
    bytes: &[u8],
    wght: f32,
    wdth: f32,
    slnt: f32,
    glyph_id: u32,
) -> Option<String> {
    let font = FontRef::new(bytes).ok()?;
    let upem = font.head().ok()?.units_per_em();
    if upem == 0 {
        return None;
    }
    let loc = font.axes().location([
        (Tag::new(b"wght"), wght),
        (Tag::new(b"wdth"), wdth),
        (Tag::new(b"slnt"), slnt),
    ]);
    let glyph = font.outline_glyphs().get(GlyphId::new(glyph_id))?;
    let mut pen = SvgPen::new();
    glyph.draw(DrawSettings::unhinted(Size::unscaled(), &loc), &mut pen).ok()?;
    let svg: &str = &pen;
    (!svg.is_empty()).then(|| svg.to_owned())
}

/// Per-host cache of font `upem` and extracted SVG glyph path strings keyed by `(font_id, glyph_id)`.
#[derive(Default)]
pub struct GlyphCache {
    upems: HashMap<u32, u16>,
    outlines: HashMap<(u32, u32), Option<String>>,
}

impl GlyphCache {
    pub fn font_upem<'a>(
        &mut self,
        font_id: u32,
        lookup: impl FnOnce(u32) -> Option<(&'a [u8], f32, f32, f32)>,
    ) -> u16 {
        if let Some(&upem) = self.upems.get(&font_id) {
            return upem;
        }
        let upem = lookup(font_id)
            .and_then(|(bytes, _, _, _)| parse_upem(bytes))
            .unwrap_or(0);
        self.upems.insert(font_id, upem);
        upem
    }

    pub fn outline<'a>(
        &mut self,
        font_id: u32,
        glyph_id: u32,
        lookup: impl FnOnce(u32) -> Option<(&'a [u8], f32, f32, f32)>,
    ) -> Option<String> {
        if let Some(cached) = self.outlines.get(&(font_id, glyph_id)) {
            return cached.clone();
        }
        let extracted = lookup(font_id)
            .and_then(|(bytes, wght, wdth, slnt)| extract_svg_outline(bytes, wght, wdth, slnt, glyph_id));
        self.outlines.insert((font_id, glyph_id), extracted.clone());
        extracted
    }
}
