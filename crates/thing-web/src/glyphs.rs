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
        let Some((bytes, _, _, _)) = lookup(font_id) else {
            return 0;
        };
        let Some(upem) = parse_upem(bytes) else {
            return 0;
        };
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
        let Some((bytes, wght, wdth, slnt)) = lookup(font_id) else {
            return None;
        };
        let extracted = extract_svg_outline(bytes, wght, wdth, slnt, glyph_id);
        self.outlines.insert((font_id, glyph_id), extracted.clone());
        extracted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skrifa::MetadataProvider;

    #[test]
    fn glyph_cache_skips_unregistered_fonts_and_caches_registered_hits_and_empty_glyphs() {
        let font_bytes = include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf");
        let font = FontRef::new(font_bytes).unwrap();
        let gid_a = font.charmap().map('A').unwrap().to_u32();
        let gid_space = font.charmap().map(' ').unwrap().to_u32();

        let mut cache = GlyphCache::default();

        // Unregistered lookups must return 0 / None without poisoning cache.
        assert_eq!(cache.font_upem(0, |_| None), 0);
        assert_eq!(cache.outline(0, gid_a, |_| None), None);
        assert!(!cache.upems.contains_key(&0));
        assert!(!cache.outlines.contains_key(&(0, gid_a)));

        // Invalid font bytes with zero/missing upem also must not poison cache.
        assert_eq!(cache.font_upem(1, |_| Some((&[][..], 400.0, 100.0, 0.0))), 0);
        assert!(!cache.upems.contains_key(&1));

        // Once registered, font_upem and outline succeed and subsequent hits use the cache.
        let mut upem_lookups = 0usize;
        assert_eq!(
            cache.font_upem(0, |_| {
                upem_lookups += 1;
                Some((&font_bytes[..], 400.0, 100.0, 0.0))
            }),
            1000
        );
        assert_eq!(
            cache.font_upem(0, |_| {
                upem_lookups += 1;
                None
            }),
            1000
        );
        assert_eq!(upem_lookups, 1);

        let mut outline_lookups = 0usize;
        let first_a = cache
            .outline(0, gid_a, |_| {
                outline_lookups += 1;
                Some((&font_bytes[..], 400.0, 100.0, 0.0))
            })
            .expect("glyph A outline");
        assert!(first_a.starts_with('M'));
        assert_eq!(
            cache.outline(0, gid_a, |_| {
                outline_lookups += 1;
                None
            }),
            Some(first_a)
        );
        assert_eq!(outline_lookups, 1);

        // Space glyph on a registered font caches None without re-extracting.
        let mut space_lookups = 0usize;
        assert_eq!(
            cache.outline(0, gid_space, |_| {
                space_lookups += 1;
                Some((&font_bytes[..], 400.0, 100.0, 0.0))
            }),
            None
        );
        assert_eq!(
            cache.outline(0, gid_space, |_| {
                space_lookups += 1;
                Some((&font_bytes[..], 400.0, 100.0, 0.0))
            }),
            None
        );
        assert_eq!(space_lookups, 1);
    }
}
