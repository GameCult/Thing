//! Unscaled SVG glyph outline extraction and caching via `skrifa`.

use std::cmp::Reverse;
use std::collections::HashMap;

use skrifa::instance::Size;
use skrifa::outline::{DrawSettings, pen::SvgPen};
use skrifa::raw::TableProvider;
use skrifa::{FontRef, GlyphId, MetadataProvider, Tag};
use thing_core::layout::{FontAxis, FontTag};

/// Canonicalized variation key `(tag_be_u32, q16_value)` sorted ascending by tag,
/// last-writer-wins for duplicate tags, matching 1/16-unit quantization.
pub type QuantizedAxesKey = Vec<(u32, i32)>;

/// Quantize and merge `base` and `overrides` into a canonical key and `FontAxis` list.
/// Non-finite axis values are ignored.
pub fn quantize_axes(base: &[FontAxis], overrides: &[FontAxis]) -> QuantizedAxesKey {
    let mut indexed: Vec<(u32, Reverse<usize>, i32)> = Vec::with_capacity(base.len() + overrides.len());
    for (idx, axis) in base.iter().chain(overrides.iter()).enumerate() {
        if !axis.value.is_finite() {
            continue;
        }
        let normalized = if axis.value == 0.0 { 0.0 } else { axis.value };
        let scaled = (f64::from(normalized) * 16.0).round();
        if scaled < f64::from(i32::MIN) || scaled > f64::from(i32::MAX) {
            continue;
        }
        indexed.push((axis.tag.to_be_u32(), Reverse(idx), scaled as i32));
    }
    indexed.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    indexed.dedup_by(|a, b| a.0 == b.0);
    indexed.into_iter().map(|(tag, _, q)| (tag, q)).collect()
}

pub fn key_to_axes(key: &[(u32, i32)]) -> Vec<FontAxis> {
    key.iter()
        .map(|&(tag, q)| FontAxis {
            tag: FontTag(tag.to_be_bytes()),
            value: (q as f32) / 16.0,
        })
        .collect()
}

/// Validate that `bytes` parses as an OpenType/TrueType font with a non-zero `units_per_em`,
/// returning its `units_per_em`.
pub fn parse_upem(bytes: &[u8]) -> Option<u16> {
    let font = FontRef::new(bytes).ok()?;
    let upem = font.head().ok()?.units_per_em();
    (upem > 0).then_some(upem)
}

/// Extract an unhinted, unscaled SVG path string (`M/L/Q/C/Z`) in font units (Y-up from baseline)
/// for `glyph_id` at `axes`. Returns `None` for invalid fonts, missing glyphs, non-outline
/// (color/bitmap) glyphs, or empty outlines (e.g. whitespace).
pub fn extract_svg_outline(
    bytes: &[u8],
    axes: &[FontAxis],
    glyph_id: u32,
) -> Option<String> {
    let font = FontRef::new(bytes).ok()?;
    let upem = font.head().ok()?.units_per_em();
    if upem == 0 {
        return None;
    }
    let loc = font.axes().location(
        axes.iter()
            .filter(|a| a.value.is_finite())
            .map(|a| (Tag::from_be_bytes(a.tag.0), a.value)),
    );
    let glyph = font.outline_glyphs().get(GlyphId::new(glyph_id))?;
    let mut pen = SvgPen::new();
    glyph.draw(DrawSettings::unhinted(Size::unscaled(), &loc), &mut pen).ok()?;
    let svg: &str = &pen;
    (!svg.is_empty()).then(|| svg.to_owned())
}

/// Per-host cache of font `upem`, base axes, and extracted SVG glyph path strings keyed by
/// `(font_id, quantized_axes, glyph_id)`.
#[derive(Default)]
pub struct GlyphCache {
    upems: HashMap<u32, u16>,
    base_axes: HashMap<u32, Vec<FontAxis>>,
    outlines: HashMap<(u32, QuantizedAxesKey, u32), Option<String>>,
}

impl GlyphCache {
    pub fn font_upem<'a>(
        &mut self,
        font_id: u32,
        lookup: impl FnOnce(u32) -> Option<(&'a [u8], &'a [FontAxis])>,
    ) -> u16 {
        if let Some(&upem) = self.upems.get(&font_id) {
            return upem;
        }
        let Some((bytes, base)) = lookup(font_id) else {
            return 0;
        };
        let Some(upem) = parse_upem(bytes) else {
            return 0;
        };
        self.upems.insert(font_id, upem);
        self.base_axes.entry(font_id).or_insert_with(|| base.to_vec());
        upem
    }

    pub fn outline<'a>(
        &mut self,
        font_id: u32,
        glyph_id: u32,
        run_axes: &[FontAxis],
        lookup: impl FnOnce(u32) -> Option<(&'a [u8], &'a [FontAxis])>,
    ) -> Option<String> {
        if let Some(base) = self.base_axes.get(&font_id) {
            let key = quantize_axes(base, run_axes);
            if let Some(cached) = self.outlines.get(&(font_id, key, glyph_id)) {
                return cached.clone();
            }
        }
        let Some((bytes, base)) = lookup(font_id) else {
            return None;
        };
        let Some(upem) = parse_upem(bytes) else {
            return None;
        };
        self.upems.entry(font_id).or_insert(upem);
        self.base_axes.entry(font_id).or_insert_with(|| base.to_vec());

        let key = quantize_axes(base, run_axes);
        if let Some(cached) = self.outlines.get(&(font_id, key.clone(), glyph_id)) {
            return cached.clone();
        }
        let merged = key_to_axes(&key);
        let extracted = extract_svg_outline(bytes, &merged, glyph_id);
        self.outlines.insert((font_id, key, glyph_id), extracted.clone());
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
        let base = [
            FontAxis { tag: FontTag::WGHT, value: 400.0 },
            FontAxis { tag: FontTag::WDTH, value: 100.0 },
            FontAxis { tag: FontTag::SLNT, value: 0.0 },
        ];

        let mut cache = GlyphCache::default();

        // Unregistered lookups must return 0 / None without poisoning cache.
        assert_eq!(cache.font_upem(0, |_| None), 0);
        assert_eq!(cache.outline(0, gid_a, &[], |_| None), None);
        assert!(!cache.upems.contains_key(&0));
        assert!(cache.outlines.is_empty());

        // Invalid font bytes with zero/missing upem also must not poison cache.
        assert_eq!(cache.font_upem(1, |_| Some((&[][..], &base[..]))), 0);
        assert!(!cache.upems.contains_key(&1));

        // Once registered, font_upem and outline succeed and subsequent hits use the cache.
        let mut upem_lookups = 0usize;
        assert_eq!(
            cache.font_upem(0, |_| {
                upem_lookups += 1;
                Some((&font_bytes[..], &base[..]))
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
            .outline(0, gid_a, &[], |_| {
                outline_lookups += 1;
                Some((&font_bytes[..], &base[..]))
            })
            .expect("glyph A outline");
        assert!(first_a.starts_with('M'));
        assert_eq!(
            cache.outline(0, gid_a, &[], |_| {
                outline_lookups += 1;
                None
            }),
            Some(first_a.clone())
        );
        assert_eq!(outline_lookups, 1);

        // Per-run axis override produces a distinct outline and separate cache entry.
        let bold_override = [FontAxis { tag: FontTag::WGHT, value: 700.0 }];
        let bold_a = cache
            .outline(0, gid_a, &bold_override, |_| {
                outline_lookups += 1;
                Some((&font_bytes[..], &base[..]))
            })
            .expect("bold glyph A outline");
        assert_ne!(bold_a, first_a);
        assert_eq!(outline_lookups, 2);
        assert_eq!(
            cache.outline(0, gid_a, &bold_override, |_| {
                outline_lookups += 1;
                None
            }),
            Some(bold_a)
        );
        assert_eq!(outline_lookups, 2);

        // Space glyph on a registered font caches None without re-extracting.
        let mut space_lookups = 0usize;
        assert_eq!(
            cache.outline(0, gid_space, &[], |_| {
                space_lookups += 1;
                Some((&font_bytes[..], &base[..]))
            }),
            None
        );
        assert_eq!(
            cache.outline(0, gid_space, &[], |_| {
                space_lookups += 1;
                Some((&font_bytes[..], &base[..]))
            }),
            None
        );
        assert_eq!(space_lookups, 1);
    }
}
