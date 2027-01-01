//! Shared color (`COLR`/`CPAL`) and embedded bitmap (`CBDT`/`CBLC`/`sbix`) emoji
//! extraction and variation-axis inspection over `skrifa 0.49.0` and `png 0.18.1`.

use std::io::Cursor;

use skrifa::bitmap::{BitmapData, BitmapStrikes, Origin};
use skrifa::color::{Brush, ColorPainter, CompositeMode, Extend, Transform};
use skrifa::instance::{Location, Size};
use skrifa::outline::{DrawSettings, pen::SvgPen};
use skrifa::raw::TableProvider;
use skrifa::raw::tables::cpal::Cpal;
use skrifa::raw::types::BoundingBox;
use skrifa::{FontRef, GlyphId, MetadataProvider, Tag};
use thing_core::layout::{FontAxis, FontTag};

/// Maximum bitmap emoji width/height accepted from embedded strikes or PNG chunks.
pub const MAX_EMOJI_DIM: u32 = 4096;
/// Maximum decoded RGBA8 buffer size for a single bitmap emoji (64 MiB).
pub const MAX_EMOJI_BYTES: usize = 64 * 1024 * 1024;

/// Decoded straight-alpha RGBA8 bitmap emoji strike with placement metadata.
#[derive(Clone, Debug, PartialEq)]
pub struct BitmapGlyphRgba {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub bearing_x: f32,
    pub bearing_y: f32,
    pub inner_bearing_x: f32,
    pub inner_bearing_y: f32,
    pub ppem_x: f32,
    pub ppem_y: f32,
    pub advance: Option<f32>,
    pub upem: u16,
    pub origin_bottom_left: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColrStop {
    pub offset: f32,
    pub rgba: [u8; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColrExtend {
    Pad,
    Repeat,
    Reflect,
}

impl From<Extend> for ColrExtend {
    fn from(ext: Extend) -> Self {
        match ext {
            Extend::Pad => Self::Pad,
            Extend::Repeat => Self::Repeat,
            Extend::Reflect => Self::Reflect,
            _ => Self::Pad,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ColrBrush {
    Solid {
        rgba: [u8; 4],
    },
    Linear {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        extend: ColrExtend,
        stops: Vec<ColrStop>,
    },
    Radial {
        x0: f32,
        y0: f32,
        r0: f32,
        x1: f32,
        y1: f32,
        r1: f32,
        extend: ColrExtend,
        stops: Vec<ColrStop>,
    },
    Sweep {
        cx: f32,
        cy: f32,
        start_angle_deg: f32,
        end_angle_deg: f32,
        extend: ColrExtend,
        stops: Vec<ColrStop>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum ColrCommand {
    PushTransform([f32; 6]),
    PopTransform,
    PushClipGlyph(String),
    PushClipBox {
        x_min: f32,
        y_min: f32,
        x_max: f32,
        y_max: f32,
    },
    PopClip,
    Fill(ColrBrush),
    FillGlyph {
        svg_path: String,
        brush_transform: Option<[f32; 6]>,
        brush: ColrBrush,
    },
    PushLayer(CompositeMode),
    PopLayer(CompositeMode),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ColorGlyphLayers {
    pub upem: u16,
    pub commands: Vec<ColrCommand>,
}

/// Returns `true` if `bytes[face_index]` defines variation axis `tag`.
pub fn has_axis(bytes: &[u8], face_index: u32, tag: FontTag) -> bool {
    let Ok(font) = FontRef::from_index(bytes, face_index) else {
        return false;
    };
    let target = Tag::from_be_bytes(tag.0);
    font.axes().iter().any(|axis| axis.tag() == target)
}

/// Returns `true` if `bytes[face_index]` has a `COLR` v0 or v1 entry for `glyph_id`.
pub fn has_color_glyph(bytes: &[u8], face_index: u32, glyph_id: u32) -> bool {
    let Ok(font) = FontRef::from_index(bytes, face_index) else {
        return false;
    };
    font.color_glyphs().get(GlyphId::new(glyph_id)).is_some()
}

fn unpremultiply_bgra_to_rgba(bgra: &[u8]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(bgra.len());
    for px in bgra.chunks_exact(4) {
        let b = px[0];
        let g = px[1];
        let r = px[2];
        let a = px[3];
        if a == 0 {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            rgba.extend_from_slice(&[r, g, b, 255]);
        } else {
            let a_u32 = u32::from(a);
            let half_a = a_u32 / 2;
            let unpremul = |c: u8| -> u8 {
                (((u32::from(c) * 255) + half_a) / a_u32).min(255) as u8
            };
            rgba.extend_from_slice(&[unpremul(r), unpremul(g), unpremul(b), a]);
        }
    }
    rgba
}

fn decode_png_straight_rgba(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let header = reader.info();
    if header.width == 0
        || header.height == 0
        || header.width > MAX_EMOJI_DIM
        || header.height > MAX_EMOJI_DIM
    {
        return None;
    }
    let rgba_bytes = u64::from(header.width)
        .checked_mul(u64::from(header.height))?
        .checked_mul(4)?;
    if rgba_bytes > MAX_EMOJI_BYTES as u64 {
        return None;
    }
    let buf_size = reader.output_buffer_size()?;
    if buf_size > MAX_EMOJI_BYTES {
        return None;
    }
    let mut buf = vec![0u8; buf_size];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.width == 0
        || info.height == 0
        || info.width > MAX_EMOJI_DIM
        || info.height > MAX_EMOJI_DIM
    {
        return None;
    }
    let expected_rgba = (info.width as usize)
        .checked_mul(info.height as usize)?
        .checked_mul(4)?;
    if expected_rgba > MAX_EMOJI_BYTES {
        return None;
    }
    let raw = buf.get(..info.buffer_size())?;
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
        png::ColorType::Indexed => return None,
    };
    if rgba.len() != expected_rgba {
        return None;
    }
    Some((info.width, info.height, rgba))
}

/// Whether `bytes[face_index]` contains any embedded bitmap strikes (`CBDT`/`CBLC` or `sbix`).
pub fn has_bitmap_strikes(bytes: &[u8], face_index: u32) -> bool {
    let Some(font) = FontRef::from_index(bytes, face_index).ok() else {
        return false;
    };
    !BitmapStrikes::new(&font).is_empty()
}

/// Extract an embedded bitmap strike (`CBDT`/`CBLC` or `sbix`) for `glyph_id` near `ppem`,
/// returning straight-alpha RGBA8 pixels. Returns `None` for missing, monochrome mask, corrupt,
/// or oversized strikes.
pub fn extract_bitmap_glyph(
    bytes: &[u8],
    face_index: u32,
    glyph_id: u32,
    ppem: f32,
) -> Option<BitmapGlyphRgba> {
    if !ppem.is_finite() || ppem <= 0.0 {
        return None;
    }
    let font = FontRef::from_index(bytes, face_index).ok()?;
    let upem = font.head().ok()?.units_per_em();
    if upem == 0 {
        return None;
    }
    let strikes = BitmapStrikes::new(&font);
    let glyph = strikes.glyph_for_size(Size::new(ppem), GlyphId::new(glyph_id))?;

    let (width, height, rgba) = match glyph.data {
        BitmapData::Png(png_bytes) => decode_png_straight_rgba(png_bytes)?,
        BitmapData::Bgra(bgra_bytes) => {
            if glyph.width == 0
                || glyph.height == 0
                || glyph.width > MAX_EMOJI_DIM
                || glyph.height > MAX_EMOJI_DIM
            {
                return None;
            }
            let expected = (glyph.width as usize)
                .checked_mul(glyph.height as usize)?
                .checked_mul(4)?;
            if expected > MAX_EMOJI_BYTES || bgra_bytes.len() < expected {
                return None;
            }
            (
                glyph.width,
                glyph.height,
                unpremultiply_bgra_to_rgba(&bgra_bytes[..expected]),
            )
        }
        BitmapData::Mask(_) => return None,
    };

    let (ppem_x, ppem_y) = match (
        glyph.ppem_x.is_finite() && glyph.ppem_x > 0.0,
        glyph.ppem_y.is_finite() && glyph.ppem_y > 0.0,
    ) {
        (true, true) => (glyph.ppem_x, glyph.ppem_y),
        (true, false) => (glyph.ppem_x, glyph.ppem_x),
        (false, true) => (glyph.ppem_y, glyph.ppem_y),
        (false, false) => return None,
    };

    Some(BitmapGlyphRgba {
        width,
        height,
        rgba,
        bearing_x: glyph.bearing_x,
        bearing_y: glyph.bearing_y,
        inner_bearing_x: glyph.inner_bearing_x,
        inner_bearing_y: glyph.inner_bearing_y,
        ppem_x,
        ppem_y,
        advance: glyph.advance,
        upem,
        origin_bottom_left: glyph.placement_origin == Origin::BottomLeft,
    })
}

struct ColrCollector<'a> {
    font: &'a FontRef<'a>,
    loc: &'a Location,
    cpal: Option<Cpal<'a>>,
    palette: u32,
    fg_rgba: [u8; 4],
    commands: Vec<ColrCommand>,
    layer_stack: Vec<CompositeMode>,
}

impl<'a> ColrCollector<'a> {
    fn resolve_cpal(&self, palette_index: u16, alpha: f32) -> [u8; 4] {
        let base = if palette_index == 0xFFFF {
            self.fg_rgba
        } else if let Some(cpal) = &self.cpal {
            let num_palettes = u32::from(cpal.num_palettes());
            let pal_idx = if self.palette < num_palettes {
                self.palette as usize
            } else if num_palettes > 0 {
                0
            } else {
                return [0, 0, 0, 0];
            };
            let Some(start) = cpal
                .color_record_indices()
                .get(pal_idx)
                .map(|v| usize::from(v.get()))
            else {
                return [0, 0, 0, 0];
            };
            if usize::from(palette_index) >= usize::from(cpal.num_palette_entries()) {
                return [0, 0, 0, 0];
            }
            let Some(Ok(records)) = cpal.color_records_array() else {
                return [0, 0, 0, 0];
            };
            let Some(rec) = records.get(start + usize::from(palette_index)) else {
                return [0, 0, 0, 0];
            };
            [rec.red(), rec.green(), rec.blue(), rec.alpha()]
        } else {
            return [0, 0, 0, 0];
        };

        let a_mul = if alpha.is_finite() {
            alpha.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let out_a = ((f32::from(base[3]) * a_mul).round() as u32).min(255) as u8;
        [base[0], base[1], base[2], out_a]
    }

    fn convert_stops(&self, stops: &[skrifa::color::ColorStop]) -> Vec<ColrStop> {
        stops
            .iter()
            .map(|s| ColrStop {
                offset: if s.offset.is_finite() {
                    s.offset.clamp(0.0, 1.0)
                } else {
                    0.0
                },
                rgba: self.resolve_cpal(s.palette_index, s.alpha),
            })
            .collect()
    }

    fn convert_brush(&self, brush: Brush<'_>) -> ColrBrush {
        match brush {
            Brush::Solid {
                palette_index,
                alpha,
            } => ColrBrush::Solid {
                rgba: self.resolve_cpal(palette_index, alpha),
            },
            Brush::LinearGradient {
                p0,
                p1,
                color_stops,
                extend,
            } => ColrBrush::Linear {
                x0: p0.x,
                y0: p0.y,
                x1: p1.x,
                y1: p1.y,
                extend: extend.into(),
                stops: self.convert_stops(color_stops),
            },
            Brush::RadialGradient {
                c0,
                r0,
                c1,
                r1,
                color_stops,
                extend,
            } => ColrBrush::Radial {
                x0: c0.x,
                y0: c0.y,
                r0,
                x1: c1.x,
                y1: c1.y,
                r1,
                extend: extend.into(),
                stops: self.convert_stops(color_stops),
            },
            Brush::SweepGradient {
                c0,
                start_angle,
                end_angle,
                color_stops,
                extend,
            } => ColrBrush::Sweep {
                cx: c0.x,
                cy: c0.y,
                start_angle_deg: start_angle,
                end_angle_deg: end_angle,
                extend: extend.into(),
                stops: self.convert_stops(color_stops),
            },
        }
    }

    fn glyph_svg(&self, glyph_id: GlyphId) -> String {
        let Some(outline) = self.font.outline_glyphs().get(glyph_id) else {
            return String::new();
        };
        let mut pen = SvgPen::new();
        if outline
            .draw(DrawSettings::unhinted(Size::unscaled(), self.loc), &mut pen)
            .is_err()
        {
            return String::new();
        }
        String::from(&*pen)
    }
}

impl ColorPainter for ColrCollector<'_> {
    fn push_transform(&mut self, transform: Transform) {
        self.commands.push(ColrCommand::PushTransform([
            transform.xx,
            transform.yx,
            transform.xy,
            transform.yy,
            transform.dx,
            transform.dy,
        ]));
    }

    fn pop_transform(&mut self) {
        self.commands.push(ColrCommand::PopTransform);
    }

    fn push_clip_glyph(&mut self, glyph_id: GlyphId) {
        let svg = self.glyph_svg(glyph_id);
        self.commands.push(ColrCommand::PushClipGlyph(svg));
    }

    fn push_clip_box(&mut self, clip_box: BoundingBox<f32>) {
        self.commands.push(ColrCommand::PushClipBox {
            x_min: clip_box.x_min,
            y_min: clip_box.y_min,
            x_max: clip_box.x_max,
            y_max: clip_box.y_max,
        });
    }

    fn pop_clip(&mut self) {
        self.commands.push(ColrCommand::PopClip);
    }

    fn fill(&mut self, brush: Brush<'_>) {
        let converted = self.convert_brush(brush);
        self.commands.push(ColrCommand::Fill(converted));
    }

    fn fill_glyph(
        &mut self,
        glyph_id: GlyphId,
        brush_transform: Option<Transform>,
        brush: Brush<'_>,
    ) {
        let svg_path = self.glyph_svg(glyph_id);
        if svg_path.is_empty() {
            return;
        }
        let converted = self.convert_brush(brush);
        self.commands.push(ColrCommand::FillGlyph {
            svg_path,
            brush_transform: brush_transform.map(|t| [t.xx, t.yx, t.xy, t.yy, t.dx, t.dy]),
            brush: converted,
        });
    }

    fn push_layer(&mut self, composite_mode: CompositeMode) {
        self.layer_stack.push(composite_mode);
        self.commands.push(ColrCommand::PushLayer(composite_mode));
    }

    fn pop_layer(&mut self) {
        let mode = self
            .layer_stack
            .pop()
            .unwrap_or(CompositeMode::SrcOver);
        self.commands.push(ColrCommand::PopLayer(mode));
    }
}

/// Extract `COLR`/`CPAL` paint commands for `glyph_id` at variation coordinates `axes`, using
/// `palette` (`CPAL` index) and `fg_rgba` for palette entry `0xFFFF`.
pub fn extract_colr_glyph(
    bytes: &[u8],
    face_index: u32,
    glyph_id: u32,
    axes: &[FontAxis],
    palette: u32,
    fg_rgba: [u8; 4],
) -> Option<ColorGlyphLayers> {
    let font = FontRef::from_index(bytes, face_index).ok()?;
    let upem = font.head().ok()?.units_per_em();
    if upem == 0 {
        return None;
    }
    let color_glyph = font.color_glyphs().get(GlyphId::new(glyph_id))?;
    let loc = font.axes().location(
        axes.iter()
            .filter(|a| a.value.is_finite())
            .map(|a| (Tag::from_be_bytes(a.tag.0), a.value)),
    );
    let mut collector = ColrCollector {
        font: &font,
        loc: &loc,
        cpal: font.cpal().ok(),
        palette,
        fg_rgba,
        commands: Vec::new(),
        layer_stack: Vec::new(),
    };
    color_glyph.paint(&loc, &mut collector).ok()?;
    Some(ColorGlyphLayers {
        upem,
        commands: collector.commands,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn be16(v: u16) -> [u8; 2] {
        v.to_be_bytes()
    }
    fn be32(v: u32) -> [u8; 4] {
        v.to_be_bytes()
    }

    fn build_sfnt(tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let num_tables = tables.len() as u16;
        let header_len = 12 + (tables.len() * 16);
        let mut out = Vec::with_capacity(header_len);
        out.extend_from_slice(&be32(0x0001_0000));
        out.extend_from_slice(&be16(num_tables));
        out.extend_from_slice(&be16(0));
        out.extend_from_slice(&be16(0));
        out.extend_from_slice(&be16(0));

        let mut offset = header_len;
        let mut padded_tables: Vec<(usize, usize, Vec<u8>)> = Vec::with_capacity(tables.len());
        for (_, data) in tables {
            let len = data.len();
            let mut padded = data.clone();
            while !padded.len().is_multiple_of(4) {
                padded.push(0);
            }
            let padded_len = padded.len();
            padded_tables.push((offset, len, padded));
            offset += padded_len;
        }
        for ((tag, _), (off, len, _)) in tables.iter().zip(padded_tables.iter()) {
            out.extend_from_slice(*tag);
            out.extend_from_slice(&be32(0));
            out.extend_from_slice(&be32(*off as u32));
            out.extend_from_slice(&be32(*len as u32));
        }
        for (_, _, padded) in padded_tables {
            out.extend_from_slice(&padded);
        }
        out
    }

    fn minimal_head(upem: u16) -> Vec<u8> {
        let mut head = vec![0u8; 54];
        head[0..4].copy_from_slice(&be32(0x0001_0000));
        head[18..20].copy_from_slice(&be16(upem));
        head[50..52].copy_from_slice(&be16(0));
        head
    }

    fn minimal_maxp(num_glyphs: u16) -> Vec<u8> {
        let mut maxp = Vec::new();
        maxp.extend_from_slice(&be32(0x0000_5000));
        maxp.extend_from_slice(&be16(num_glyphs));
        maxp
    }

    fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(rgba).unwrap();
        drop(writer);
        out
    }

    fn build_cbdt_cblc_font(ppem: u8, bit_depth: u8, image_format: u16, raw_data: &[u8]) -> Vec<u8> {
        // Glyph 1 only: format 17 (small metrics + 4-byte len + PNG) or format 6 (big metrics + raw BGRA).
        let mut cbdt = Vec::new();
        cbdt.extend_from_slice(&be32(0x0003_0000)); // CBDT v3.0
        let image_offset = cbdt.len() as u32;
        if image_format == 17 {
            // smallGlyphMetrics: height=1, width=1, bearingX=0, bearingY=1, advance=1
            cbdt.extend_from_slice(&[1, 1, 0, 1u8, 1]);
            cbdt.extend_from_slice(&be32(raw_data.len() as u32));
            cbdt.extend_from_slice(raw_data);
        } else {
            // format 6: bigGlyphMetrics (8 bytes: h, w, hBx, hBy, hAdv, vBx, vBy, vAdv) + raw pixel data
            cbdt.extend_from_slice(&[1, 1, 0, 1u8, 1, 0, 1u8, 1]);
            cbdt.extend_from_slice(raw_data);
        }
        let end_offset = cbdt.len() as u32;

        // CBLC: header (8B) + 1 BitmapSize (48B) + IndexSubTableArray (8B) + IndexSubTable1 (8 + 2*4 = 16B)
        let index_subtable_array_off = 8u32 + 48u32;
        let index_subtable_off = index_subtable_array_off + 8;
        let index_tables_size = 8u32 + 16u32;

        let mut cblc = Vec::new();
        cblc.extend_from_slice(&be32(0x0003_0000)); // CBLC v3.0
        cblc.extend_from_slice(&be32(1)); // numSizes
        // BitmapSize (48 bytes)
        cblc.extend_from_slice(&be32(index_subtable_array_off));
        cblc.extend_from_slice(&be32(index_tables_size));
        cblc.extend_from_slice(&be32(1)); // numberOfIndexSubTables
        cblc.extend_from_slice(&be32(0)); // colorRef
        cblc.extend_from_slice(&[0u8; 12]); // hori sbitLineMetrics
        cblc.extend_from_slice(&[0u8; 12]); // vert sbitLineMetrics
        cblc.extend_from_slice(&be16(1)); // startGlyphIndex
        cblc.extend_from_slice(&be16(1)); // endGlyphIndex
        cblc.push(ppem); // ppemX
        cblc.push(ppem); // ppemY
        cblc.push(bit_depth); // bitDepth
        cblc.push(1); // flags (horizontal)

        // IndexSubTableArray entry (8 bytes)
        cblc.extend_from_slice(&be16(1)); // firstGlyphIndex
        cblc.extend_from_slice(&be16(1)); // lastGlyphIndex
        cblc.extend_from_slice(&be32(8)); // additionalOffsetToIndexSubtable (relative to indexSubTableArrayOffset)

        // IndexSubTable1
        assert_eq!(cblc.len() as u32, index_subtable_off);
        cblc.extend_from_slice(&be16(1)); // indexFormat = 1
        cblc.extend_from_slice(&be16(image_format)); // imageFormat
        cblc.extend_from_slice(&be32(image_offset)); // imageDataOffset
        cblc.extend_from_slice(&be32(0)); // sbitOffsets[0] (glyph 1)
        cblc.extend_from_slice(&be32(end_offset - image_offset)); // sbitOffsets[1] (sentinel)

        build_sfnt(&[
            (b"CBDT", cbdt),
            (b"CBLC", cblc),
            (b"head", minimal_head(1000)),
            (b"maxp", minimal_maxp(2)),
        ])
    }

    fn build_sbix_font(ppem: u16, origin_x: i16, origin_y: i16, graphic_type: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut strike = Vec::new();
        strike.extend_from_slice(&be16(ppem));
        strike.extend_from_slice(&be16(72)); // ppi
        // glyphDataOffsets for numGlyphs=2 -> 3 u32s
        let data_start = 4u32 + 3 * 4;
        let glyph1_off = data_start;
        let glyph1_end = glyph1_off + 8 + payload.len() as u32;
        strike.extend_from_slice(&be32(glyph1_off)); // glyph 0 empty
        strike.extend_from_slice(&be32(glyph1_off)); // glyph 1 start
        strike.extend_from_slice(&be32(glyph1_end)); // glyph 1 end
        strike.extend_from_slice(&origin_x.to_be_bytes());
        strike.extend_from_slice(&origin_y.to_be_bytes());
        strike.extend_from_slice(graphic_type);
        strike.extend_from_slice(payload);

        let mut sbix = Vec::new();
        sbix.extend_from_slice(&be16(1)); // version
        sbix.extend_from_slice(&be16(1)); // flags
        sbix.extend_from_slice(&be32(1)); // numStrikes
        sbix.extend_from_slice(&be32(12)); // strikeOffsets[0]
        sbix.extend_from_slice(&strike);

        build_sfnt(&[
            (b"head", minimal_head(1000)),
            (b"maxp", minimal_maxp(2)),
            (b"sbix", sbix),
        ])
    }

    #[test]
    fn has_axis_distinguishes_variable_and_static_fonts() {
        let var_bytes = include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf");
        let static_font = build_sfnt(&[
            (b"head", minimal_head(1000)),
            (b"maxp", minimal_maxp(2)),
        ]);
        assert!(has_axis(var_bytes, 0, FontTag::WGHT));
        assert!(has_axis(var_bytes, 0, FontTag::WDTH));
        assert!(!has_axis(var_bytes, 0, FontTag::SLNT));
        assert!(!has_axis(&static_font, 0, FontTag::WGHT));
        assert!(!has_axis(var_bytes, 99, FontTag::WGHT));
    }

    #[test]
    fn bgra_cbdt_strike_unpremultiplies_to_straight_rgba() {
        // Premultiplied BGRA: B=64, G=0, R=0, A=128 -> straight RGBA [0, 0, 128, 128]
        let font = build_cbdt_cblc_font(32, 32, 6, &[64, 0, 0, 128]);
        let bmp = extract_bitmap_glyph(&font, 0, 1, 32.0).expect("extract BGRA CBDT glyph");
        assert_eq!(bmp.width, 1);
        assert_eq!(bmp.height, 1);
        assert_eq!(bmp.rgba, vec![0, 0, 128, 128]);
        assert!(!bmp.origin_bottom_left);
        assert_eq!(bmp.ppem_x, 32.0);
        assert_eq!(bmp.ppem_y, 32.0);
    }

    #[test]
    fn cbdt_png_and_sbix_png_origins_and_corrupt_guards() {
        let png_bytes = encode_rgba_png(1, 1, &[200, 40, 20, 255]);
        let cbdt_font = build_cbdt_cblc_font(64, 32, 17, &png_bytes);
        let cbdt_bmp = extract_bitmap_glyph(&cbdt_font, 0, 1, 32.0).expect("CBDT PNG glyph");
        assert!(!cbdt_bmp.origin_bottom_left);
        assert_eq!(cbdt_bmp.rgba, vec![200, 40, 20, 255]);

        let sbix_font = build_sbix_font(64, 2, -8, b"png ", &png_bytes);
        let sbix_bmp = extract_bitmap_glyph(&sbix_font, 0, 1, 32.0).expect("sbix PNG glyph");
        assert!(sbix_bmp.origin_bottom_left);
        assert_eq!(sbix_bmp.inner_bearing_x, 2.0);
        assert_eq!(sbix_bmp.inner_bearing_y, -8.0);
        assert_eq!(sbix_bmp.rgba, vec![200, 40, 20, 255]);

        // Corrupt / truncated PNG inside sbix returns None cleanly without panicking.
        let mut corrupt_png = png_bytes[..24].to_vec();
        let corrupt_font = build_sbix_font(64, 0, 0, b"png ", &corrupt_png);
        assert_eq!(extract_bitmap_glyph(&corrupt_font, 0, 1, 32.0), None);

        // Oversized IHDR dimensions (10000x10000) rejected cleanly before allocation.
        corrupt_png[16..20].copy_from_slice(&10_000u32.to_be_bytes());
        corrupt_png[20..24].copy_from_slice(&10_000u32.to_be_bytes());
        let dos_font = build_sbix_font(64, 0, 0, b"png ", &corrupt_png);
        assert_eq!(extract_bitmap_glyph(&dos_font, 0, 1, 32.0), None);
    }

    #[test]
    fn colr_v0_and_cpal_foreground_lookup() {
        // Minimal glyf/loca with 2 glyphs (glyph 0 empty, glyph 1 simple triangle) + COLR v0 + CPAL
        // COLR v0: version=0, numBaseGlyphRecords=1, baseGlyphRecordsOffset=14, layerRecordsOffset=20, numLayerRecords=2
        let mut colr = Vec::new();
        colr.extend_from_slice(&be16(0)); // version
        colr.extend_from_slice(&be16(1)); // numBaseGlyphRecords
        colr.extend_from_slice(&be32(14)); // baseGlyphRecordsOffset
        colr.extend_from_slice(&be32(20)); // layerRecordsOffset
        colr.extend_from_slice(&be16(2)); // numLayerRecords
        // BaseGlyphRecord: glyphID=1, firstLayerIndex=0, numLayers=2
        colr.extend_from_slice(&be16(1));
        colr.extend_from_slice(&be16(0));
        colr.extend_from_slice(&be16(2));
        // Layer 0: glyphID=1, paletteIndex=0
        colr.extend_from_slice(&be16(1));
        colr.extend_from_slice(&be16(0));
        // Layer 1: glyphID=1, paletteIndex=0xFFFF (foreground!)
        colr.extend_from_slice(&be16(1));
        colr.extend_from_slice(&be16(0xFFFF));

        // CPAL v0: 1 palette, 1 entry: BGRA = (10, 20, 200, 255) -> RGBA [200, 20, 10, 255]
        let mut cpal = Vec::new();
        cpal.extend_from_slice(&be16(0)); // version
        cpal.extend_from_slice(&be16(1)); // numPaletteEntries
        cpal.extend_from_slice(&be16(1)); // numPalettes
        cpal.extend_from_slice(&be16(1)); // numColorRecords
        cpal.extend_from_slice(&be32(14)); // colorRecordsArrayOffset
        cpal.extend_from_slice(&be16(0)); // colorRecordIndices[0]
        cpal.extend_from_slice(&[10, 20, 200, 255]); // ColorRecord (BGRA)

        // Minimal glyf (3 triangle points for glyph 1) & short loca (indexToLocFormat = 0)
        let mut g1 = Vec::new();
        g1.extend_from_slice(&1i16.to_be_bytes()); // numberOfContours = 1
        g1.extend_from_slice(&0i16.to_be_bytes()); // xMin
        g1.extend_from_slice(&0i16.to_be_bytes()); // yMin
        g1.extend_from_slice(&500i16.to_be_bytes()); // xMax
        g1.extend_from_slice(&500i16.to_be_bytes()); // yMax
        g1.extend_from_slice(&be16(2)); // endPtsOfContours[0] = 2
        g1.extend_from_slice(&be16(0)); // instructionLength = 0
        // flags: 3 on-curve points, x positive short, y positive short (0x01 | 0x10 | 0x20 = 0x31; p0 at 0,0: 0x01 | 0x02 | 0x04 | 0x10 | 0x20 = 0x37 -> short positive 0)
        g1.extend_from_slice(&[0x37, 0x37, 0x37]);
        // x deltas: 0, 500 -> wait u8 max 255: use 100!
        g1.extend_from_slice(&[0, 100, 0]);
        g1.extend_from_slice(&[0, 0, 100]);
        if !g1.len().is_multiple_of(2) {
            g1.push(0);
        }
        let mut loca = Vec::new();
        loca.extend_from_slice(&be16(0)); // glyph 0 start = 0
        loca.extend_from_slice(&be16(0)); // glyph 1 start = 0 (glyph 0 empty)
        loca.extend_from_slice(&be16((g1.len() / 2) as u16)); // glyph 1 end

        let mut hhea = vec![0u8; 36];
        hhea[0..4].copy_from_slice(&be32(0x0001_0000));
        hhea[34..36].copy_from_slice(&be16(2)); // numberOfHMetrics
        let mut hmtx = Vec::new();
        hmtx.extend_from_slice(&be16(500));
        hmtx.extend_from_slice(&0i16.to_be_bytes());
        hmtx.extend_from_slice(&be16(500));
        hmtx.extend_from_slice(&0i16.to_be_bytes());

        let font = build_sfnt(&[
            (b"COLR", colr),
            (b"CPAL", cpal),
            (b"glyf", g1),
            (b"head", minimal_head(1000)),
            (b"hhea", hhea),
            (b"hmtx", hmtx),
            (b"loca", loca),
            (b"maxp", minimal_maxp(2)),
        ]);

        assert!(has_color_glyph(&font, 0, 1));
        assert!(!has_color_glyph(&font, 0, 0));

        let layers = extract_colr_glyph(&font, 0, 1, &[], 0, [11, 22, 33, 240]).expect("extract COLR");
        assert_eq!(layers.upem, 1000);
        assert_eq!(layers.commands.len(), 2);
        match &layers.commands[0] {
            ColrCommand::FillGlyph { svg_path, brush, .. } => {
                assert!(svg_path.starts_with('M'));
                assert_eq!(*brush, ColrBrush::Solid { rgba: [200, 20, 10, 255] });
            }
            other => panic!("unexpected command 0: {other:?}"),
        }
        match &layers.commands[1] {
            ColrCommand::FillGlyph { brush, .. } => {
                assert_eq!(*brush, ColrBrush::Solid { rgba: [11, 22, 33, 240] });
            }
            other => panic!("unexpected command 1: {other:?}"),
        }
    }
}
