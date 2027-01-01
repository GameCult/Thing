//! HbGpuMeasure: deterministic font registration, variation axes, glyph coordinate parity,
//! measure/text agreement, 9b-2a stops invariants over f12, Core::set_theme round-trip,
//! rich ShapeParagraph (UAX #9/#14/#24, feature slicing, per-grapheme FontFallbackChain).

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::thread;

use thing_contract::{
    AssetEntry, Border, BoxNode, BoxStyle, ButtonNode, ColorVal, CommandDecl, DimensionVal,
    Direction, FillPaint, Gradient, GradientKind, GradientStop, InputKind, ItemAlign,
    LinearGradient, LiteralOptions, Node, OptionList, Role, SelectNode, SelectOption,
    SurfaceDocument, TextInputNode, TextNode, ThemeToken, ValString,
};
use thing_contract::authoring::{ProviderSurface, Ui, token};
use thing_core::bind::{Binder, Bound};
use thing_core::layout::{
    layout, Avail, Constraint, FontId, LayoutFrame, Leaf, Measure, Run, Stop,
    TextLayout, TextRequest,
};
use thing_core::port::{Address, Ledger, StateValue};
use thing_core::render::{RenderInput, RenderOp, ScrollOffsets, Session, TextRunRef, render, validate};
use thing_core::resolve::{resolve, Limits};
use thing_core::theme::{TextStyle, Theme};
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_hbgpu::{
    AtlasConfig, AtlasLayout, AtlasTexelFormat, GpuBatchKind, GpuFrameCompiler, HbGpuAtlas,
    HbGpuEncoder, HbGpuMeasure, RichSpan, ShapeParagraph, TextDir, FontAxis, FontError,
    FontFallbackChain, FontFeature, FontTag, merge_axes,
};
use thing_testkit::build::{
    boxed, command, common, count, edges, fin, lit_bool, lit_text, nid, path, plain_paint, px,
    record_bind, rgba_u8, seg, solid, style, text as text_node, val_f64, ver,
};
use thing_testkit::fixture::Fixture;
use thing_testkit::ids::SeqIds;
use thing_testkit::mem_state::MemState;
use unicode_segmentation::UnicodeSegmentation;

fn font_bytes(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../Resources/Fonts")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn measure_with_ubuntu() -> (HbGpuMeasure, FontId, FontId) {
    let mut m = HbGpuMeasure::new();
    let mono = m.register_font(font_bytes("UbuntuSansMono.ttf"), 400.0, 100.0, 0.0).unwrap();
    let var = m.register_font(font_bytes("UbuntuSans[wdth,wght].ttf"), 400.0, 100.0, 0.0).unwrap();
    (m, mono, var)
}

#[test]
fn deterministic_font_registration_and_validation() {
    let mono = font_bytes("UbuntuSansMono.ttf");
    let var = font_bytes("UbuntuSans[wdth,wght].ttf");

    let mut m = HbGpuMeasure::default();
    assert_eq!(m.register_font(vec![], 400.0, 100.0, 0.0), Err(FontError::InvalidFont));
    assert_eq!(m.register_font(b"not a valid font".to_vec(), 400.0, 100.0, 0.0), Err(FontError::InvalidFont));
    assert_eq!(m.register_font(mono.clone(), f32::NAN, 100.0, 0.0), Err(FontError::InvalidAxis));
    assert_eq!(m.register_font(mono.clone(), 400.0, f32::INFINITY, 0.0), Err(FontError::InvalidAxis));
    assert_eq!(m.register_font(mono.clone(), 400.0, 100.0, f32::NEG_INFINITY), Err(FontError::InvalidAxis));
    assert!(!FontError::InvalidFont.to_string().is_empty());
    assert!(!FontError::InvalidAxis.to_string().is_empty());
    assert!(!FontError::InvalidSize.to_string().is_empty());
    assert!(!FontError::InvalidFeature.to_string().is_empty());

    let id0 = m.register_font(mono.clone(), 400.0, 100.0, 0.0).unwrap();
    let id1 = m.register_font(var.clone(), 200.0, 100.0, 0.0).unwrap();
    let id2 = m.register_font(var.clone(), 800.0, 100.0, 0.0).unwrap();
    let id3 = m.register_font(var.clone(), 400.0, 100.0, -12.0).unwrap();
    assert_eq!(id0, FontId(0));
    assert_eq!(id1, FontId(1));
    assert_eq!(id2, FontId(2));
    assert_eq!(id3, FontId(3));

    // Exact (FaceId, QuantizedAxes) deduplicates; -0.0 equals 0.0.
    assert_eq!(m.register_font(mono.clone(), 400.0, 100.0, -0.0).unwrap(), FontId(0));
    assert_eq!(m.register_font(var.clone(), 200.0, 100.0, 0.0).unwrap(), FontId(1));
    assert_eq!(m.register_font(var.clone(), 400.0, 100.0, -12.0).unwrap(), FontId(3));
    assert!(m.font_face(id0).is_some());
    assert!(m.font_face(FontId(99)).is_none());

    // Multi-thread determinism: separate HbGpuMeasure instances get identical sequential FontIds.
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let mono = mono.clone();
            let var = var.clone();
            thread::spawn(move || {
                let mut pm = HbGpuMeasure::new();
                let a = pm.register_font(mono, 400.0, 100.0, 0.0).unwrap();
                let b = pm.register_font(var.clone(), 200.0, 100.0, 0.0).unwrap();
                let c = pm.register_font(var, 800.0, 100.0, 0.0).unwrap();
                (a, b, c)
            })
        })
        .collect();
    for h in handles {
        assert_eq!(h.join().unwrap(), (FontId(0), FontId(1), FontId(2)));
    }
}

#[test]
fn variation_axes_change_advances() {
    let var = font_bytes("UbuntuSans[wdth,wght].ttf");
    let mut m = HbGpuMeasure::new();
    let light = m.register_font(var.clone(), 200.0, 100.0, 0.0).unwrap();
    let heavy = m.register_font(var.clone(), 800.0, 100.0, 0.0).unwrap();
    let condensed = m.register_font(var.clone(), 400.0, 75.0, 0.0).unwrap();
    let slanted = m.register_font(var, 400.0, 100.0, -12.0).unwrap();

    let mut theme = Theme::std();
    theme.text.get_mut("body").unwrap().font = Some(light);
    theme.text.insert(
        "heavy".to_string(),
        TextStyle { color: rgba_u8(255, 255, 255, 255 ), font: Some(heavy), size: 16.0, axes: Vec::new(), features: Vec::new(), palette: None, shadow: None, underline: false, bold: false, italic: false },
    );
    theme.text.insert(
        "condensed".to_string(),
        TextStyle { color: rgba_u8(255, 255, 255, 255 ), font: Some(condensed), size: 16.0, axes: Vec::new(), features: Vec::new(), palette: None, shadow: None, underline: false, bold: false, italic: false },
    );
    theme.text.insert(
        "slanted".to_string(),
        TextStyle { color: rgba_u8(255, 255, 255, 255 ), font: Some(slanted), size: 16.0, axes: Vec::new(), features: Vec::new(), palette: None, shadow: None, underline: false, bold: false, italic: false },
    );
    m.set_theme(&theme);

    let node = nid("n");
    let sample = "MMMMMM wwwwww";
    let w_light = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Text(sample.into()), style_token: "body", wrap: false, max_lines: None, ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    ).0;
    let w_heavy = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Text(sample.into()), style_token: "heavy", wrap: false, max_lines: None, ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    ).0;
    let w_condensed = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Text(sample.into()), style_token: "condensed", wrap: false, max_lines: None, ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    ).0;

    assert_ne!(w_light, w_heavy, "wght=200 vs wght=800 must differ: light={w_light} heavy={w_heavy}");
    assert!(w_condensed < w_light, "wdth=75 ({w_condensed}) should be narrower than wdth=100 ({w_light})");

    let laid_heavy = m.text(
        &TextRequest { node: &node, text: sample, style_token: "heavy", wrap: false, max_lines: None, ellipsis: false, geometry: false, axes: &[], features: &[], spans: &[] },
        500.0,
    );
    let Run::Glyphs { font, size, glyphs, .. } = &laid_heavy.lines[0].runs[0];
    assert_eq!(*font, heavy);
    assert_eq!(*size, 16.0);
    assert!(!glyphs.is_empty());

    let laid_slanted = m.text(
        &TextRequest { node: &node, text: sample, style_token: "slanted", wrap: false, max_lines: None, ellipsis: false, geometry: false, axes: &[], features: &[], spans: &[] },
        500.0,
    );
    let Run::Glyphs { font: sf, glyphs: sg, .. } = &laid_slanted.lines[0].runs[0];
    assert_eq!(*sf, slanted);
    assert!(!sg.is_empty());
}

#[test]
fn glyph_coordinate_parity_and_bidi_merge() {
    let (mut m, mono, _) = measure_with_ubuntu();
    let node = nid("n");

    let laid = m.text(
        &TextRequest { node: &node, text: "AB\nCD", style_token: "body", wrap: false, max_lines: None, ellipsis: false, geometry: false, axes: &[], features: &[], spans: &[] },
        400.0,
    );
    assert_eq!(laid.lines.len(), 2);
    assert_eq!(laid.lines[0].y, 0.0);
    assert!(laid.lines[0].height > 0.0);
    assert!(laid.lines[1].y > 0.0);
    assert!((laid.lines[1].y - laid.lines[0].height).abs() < 1e-4);

    for (idx, line) in laid.lines.iter().enumerate() {
        let Run::Glyphs { font, size, glyphs, .. } = &line.runs[0];
        assert_eq!(*font, mono);
        assert_eq!(*size, 16.0);
        assert_eq!(glyphs.len(), 2, "line {idx} glyphs");
        assert!(glyphs[0].id != 0 && glyphs[0].id != 'A' as u32 && glyphs[0].id != 'C' as u32, "expected real OpenType glyph id, got {}", glyphs[0].id);
        assert!(glyphs[0].x < glyphs[1].x, "glyph x must advance");
        assert!(glyphs[0].y > 0.0 && glyphs[0].y < line.height, "glyph y={} must be baseline relative to line top-left (height={})", glyphs[0].y, line.height);
    }
    // Line 1 glyphs have baseline-relative-to-line-top-left y, NOT cumulative layout y.
    let Run::Glyphs { glyphs: g0, .. } = &laid.lines[0].runs[0];
    let Run::Glyphs { glyphs: g1, .. } = &laid.lines[1].runs[0];
    assert!((g0[0].y - g1[0].y).abs() < 1e-4, "line 0 y={} vs line 1 y={}", g0[0].y, g1[0].y);

    // Mixed bidi runs on one line stay one TextLine with one merged Run::Glyphs.
    let bidi = m.text(
        &TextRequest { node: &node, text: "Hello \u{5e9}\u{5dc}\u{5d5}\u{5dd} end", style_token: "body", wrap: false, max_lines: None, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] },
        600.0,
    );
    assert_eq!(bidi.lines.len(), 1);
    assert_eq!(bidi.lines[0].runs.len(), 1);
    let Run::Glyphs { font, glyphs, .. } = &bidi.lines[0].runs[0];
    assert_eq!(*font, mono);
    assert!(glyphs.len() >= 10);
}

#[test]
fn measure_agrees_with_text_and_controls() {
    let (mut m, _, _) = measure_with_ubuntu();
    let node = nid("n");

    let cases = [
        "",
        "hello",
        "hello world this wraps cleanly across multiple lines",
        "alpha\nbeta\ngamma",
        "supercalifragilisticexpialidocious",
    ];
    for text in cases {
        for wrap in [false, true] {
            for max_lines in [None, Some(1), Some(2)] {
                for width in [40.0, 120.0, 400.0] {
                    let measured = m.measure(
                        &Leaf::Text { node: &node, content: &Bound::Text(text.into()), style_token: "body", wrap, max_lines, ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
                        Constraint { known: [None, None], available: [Avail::Definite(width), Avail::MaxContent] },
                    );
                    let laid = m.text(
                        &TextRequest { node: &node, text, style_token: "body", wrap, max_lines, ellipsis: false, geometry: false, axes: &[], features: &[], spans: &[] },
                        width,
                    );
                    let max_line_w = laid
                        .lines
                        .iter()
                        .map(|l| {
                            let slice = text[l.source.0 as usize..l.source.1 as usize].trim_end_matches(|c: char| c.is_whitespace());
                            m.measure(
                                &Leaf::Text { node: &node, content: &Bound::Text(slice.into()), style_token: "body", wrap: false, max_lines: None, ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
                                Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
                            )
                            .0
                        })
                        .fold(0.0f32, f32::max);
                    assert!((measured.0 - max_line_w).abs() < 1e-3, "{text:?} wrap={wrap} max_lines={max_lines:?} w={width}: measured_w={} max_line_w={max_line_w}", measured.0);
                    let total_h = laid.lines.last().map_or(0.0, |l| l.y + l.height);
                    assert!((measured.1 - total_h).abs() < 1e-3, "{text:?} wrap={wrap} max_lines={max_lines:?} w={width}: measured={} text={total_h}", measured.1);
                }

                // MinContent <= MaxContent width.
                let min_m = m.measure(
                    &Leaf::Text { node: &node, content: &Bound::Text(text.into()), style_token: "body", wrap, max_lines, ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
                    Constraint { known: [None, None], available: [Avail::MinContent, Avail::MaxContent] },
                );
                let max_m = m.measure(
                    &Leaf::Text { node: &node, content: &Bound::Text(text.into()), style_token: "body", wrap, max_lines, ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
                    Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
                );
                assert!(min_m.0 <= max_m.0 + 1e-4, "{text:?}: min={} max={}", min_m.0, max_m.0);
                if max_lines.is_none() {
                    let laid_max = m.text(
                        &TextRequest { node: &node, text, style_token: "body", wrap, max_lines, ellipsis: false, geometry: false, axes: &[], features: &[], spans: &[] },
                        f32::INFINITY,
                    );
                    let laid_max_h = laid_max.lines.last().map_or(0.0, |l| l.y + l.height);
                    assert!((max_m.1 - laid_max_h).abs() < 1e-3);
                }
            }
        }
    }

    // Controls: TextInput, Select, Toggle, Slider, Image.
    let single = m.measure(
        &Leaf::TextInput { node: &node, multiline: false, placeholder: &Bound::Absent, value: &Bound::Absent },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    );
    let multi = m.measure(
        &Leaf::TextInput { node: &node, multiline: true, placeholder: &Bound::Absent, value: &Bound::Absent },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    );
    let select = m.measure(
        &Leaf::Select { node: &node, selected: &Bound::Absent },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    );
    let toggle = m.measure(
        &Leaf::Toggle { node: &node },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    );
    let slider = m.measure(
        &Leaf::Slider { node: &node },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    );
    let asset = AssetEntry {
        id: "icon".into(),
        media_type: "image/png".into(),
        uri: "asset://icon".into(),
        width: count(64),
        height: count(48),
    };
    let image = m.measure(
        &Leaf::Image { node: &node, asset: &Bound::Asset(asset) },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    );
    let missing_image = m.measure(
        &Leaf::Image { node: &node, asset: &Bound::Absent },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    );

    let line_h = m.text(&TextRequest { node: &node, text: "A", style_token: "thing.text", wrap: false, max_lines: Some(1), ellipsis: false, geometry: false, axes: &[], features: &[], spans: &[] }, 200.0).lines[0].height;
    assert_eq!(single.0, 200.0);
    assert!(single.1 >= line_h + 4.0 && single.1 >= 24.0);
    assert_eq!(multi.0, 200.0);
    assert!(multi.1 >= 3.0 * line_h + 4.0 && multi.1 >= 72.0);
    assert_eq!(select.0, 160.0);
    assert_eq!(select.1, single.1);
    assert_eq!(toggle, (40.0, 20.0));
    assert_eq!(slider, (160.0, 20.0));
    assert_eq!(image, (64.0, 48.0));
    assert_eq!(missing_image, (0.0, 0.0));

    // Edge cases: max_lines = Some(0), negative/infinite width, Bound::Absent, unknown token, invalid theme size.
    assert_eq!(
        m.measure(
            &Leaf::Text { node: &node, content: &Bound::Text("hello".into()), style_token: "body", wrap: true, max_lines: Some(0), ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
            Constraint { known: [None, None], available: [Avail::Definite(100.0), Avail::MaxContent] },
        ),
        (0.0, 0.0)
    );
    let absent_w = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Absent, style_token: "unknown.token", wrap: true, max_lines: None, ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
        Constraint { known: [None, None], available: [Avail::Definite(-10.0), Avail::MaxContent] },
    );
    assert_eq!(absent_w.0, 0.0);
    assert!(absent_w.1 > 0.0);

    let min_capped = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Text("hi supercalifragilistic".into()), style_token: "body", wrap: true, max_lines: Some(1), ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
        Constraint { known: [None, None], available: [Avail::MinContent, Avail::MaxContent] },
    );
    let word_w = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Text("supercalifragilistic".into()), style_token: "body", wrap: false, max_lines: None, ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    );
    assert!((min_capped.0 - word_w.0).abs() < 1e-3);

    let mut bad_theme = Theme::std();
    bad_theme.text.insert("zero".into(), TextStyle { color: rgba_u8(0, 0, 0, 255 ), font: None, size: 0.0, axes: Vec::new(), features: Vec::new(), palette: None, shadow: None, underline: false, bold: false, italic: false });
    bad_theme.text.insert("nan".into(), TextStyle { color: rgba_u8(0, 0, 0, 255 ), font: None, size: f32::NAN, axes: Vec::new(), features: Vec::new(), palette: None, shadow: None, underline: false, bold: false, italic: false });
    m.set_theme(&bad_theme);
    let laid_zero = m.text(&TextRequest { node: &node, text: "A", style_token: "zero", wrap: false, max_lines: None, ellipsis: false, geometry: false, axes: &[], features: &[], spans: &[] }, 100.0);
    let laid_nan = m.text(&TextRequest { node: &node, text: "A", style_token: "nan", wrap: false, max_lines: None, ellipsis: false, geometry: false, axes: &[], features: &[], spans: &[] }, 100.0);
    let Run::Glyphs { size: s0, .. } = laid_zero.lines[0].runs[0];
    let Run::Glyphs { size: s1, .. } = laid_nan.lines[0].runs[0];
    assert_eq!(s0, 16.0);
    assert_eq!(s1, 16.0);

    // Control heights at 28px exceed the 24/72 floors with rounding headroom and bounded formula.
    let mut big_theme = Theme::std();
    big_theme.text.get_mut("thing.text").unwrap().size = 28.0;
    m.set_theme(&big_theme);
    let big_lh = m.text(&TextRequest { node: &node, text: "A", style_token: "thing.text", wrap: false, max_lines: Some(1), ellipsis: false, geometry: false, axes: &[], features: &[], spans: &[] }, 200.0).lines[0].height;
    let big_single = m.measure(
        &Leaf::TextInput { node: &node, multiline: false, placeholder: &Bound::Absent, value: &Bound::Absent },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    );
    let big_multi = m.measure(
        &Leaf::TextInput { node: &node, multiline: true, placeholder: &Bound::Absent, value: &Bound::Absent },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    );
    let big_select = m.measure(
        &Leaf::Select { node: &node, selected: &Bound::Absent },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    );
    assert!(big_single.1 > 24.0 && big_single.1 >= big_lh + 4.5 && big_single.1 <= (big_lh + 5.0).ceil() + 1e-4, "single={big_single:?} lh={big_lh}");
    assert!(big_multi.1 > 72.0 && big_multi.1 >= 3.0 * big_lh + 4.5 && big_multi.1 <= (3.0 * big_lh + 5.0).ceil() + 1e-4, "multi={big_multi:?} lh={big_lh}");
    assert_eq!(big_select.1, big_single.1);

    // Non-finite definite width with wrap=true must NOT collapse wrap to 0 width.
    m.set_theme(&Theme::std());
    let nan_sample = "hello world this wraps cleanly";
    let max_m = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Text(nan_sample.into()), style_token: "body", wrap: true, max_lines: None, ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    );
    let nan_m = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Text(nan_sample.into()), style_token: "body", wrap: true, max_lines: None, ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
        Constraint { known: [None, None], available: [Avail::Definite(f32::NAN), Avail::MaxContent] },
    );
    let nan_laid = m.text(
        &TextRequest { node: &node, text: nan_sample, style_token: "body", wrap: true, max_lines: None, ellipsis: false, geometry: false, axes: &[], features: &[], spans: &[] },
        f32::NAN,
    );
    assert_eq!(nan_m, max_m);
    assert_eq!(nan_laid.lines.len(), 1);
}

fn check_stops_invariants(m: &mut HbGpuMeasure, text: &str, wrap: bool, max_lines: Option<u32>, width: f32) {
    let node = nid("n");
    let off = m.text(&TextRequest { node: &node, text, style_token: "body", wrap, max_lines, ellipsis: false, geometry: false, axes: &[], features: &[], spans: &[] }, width);
    let on = m.text(&TextRequest { node: &node, text, style_token: "body", wrap, max_lines, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] }, width);
    assert_eq!(off.lines.len(), on.lines.len(), "{text:?} at {width}");

    let boundaries: BTreeSet<u32> = text
        .grapheme_indices(true)
        .map(|(i, _)| i as u32)
        .chain(std::iter::once(text.len() as u32))
        .collect();

    let mut prev_end = 0u32;
    let mut seen_stop_bytes = BTreeSet::new();
    for (idx, (lo, hi)) in off.lines.iter().zip(&on.lines).enumerate() {
        assert_eq!((lo.y, lo.height, &lo.runs, lo.source), (hi.y, hi.height, &hi.runs, hi.source));
        assert!(lo.stops.is_empty(), "geometry=false must emit empty stops");
        assert!(hi.source.0 <= hi.source.1 && hi.source.1 <= text.len() as u32);
        assert!(boundaries.contains(&hi.source.0), "source.0 {} not a boundary in {text:?}", hi.source.0);
        assert!(boundaries.contains(&hi.source.1), "source.1 {} not a boundary in {text:?}", hi.source.1);
        if idx == 0 {
            assert_eq!(hi.source.0, 0, "{text:?}");
        } else {
            assert_eq!(hi.source.0, prev_end, "{text:?} line {idx}");
        }
        prev_end = hi.source.1;
        for s in &hi.stops {
            assert!(boundaries.contains(&s.byte), "non-grapheme stop {} in {text:?}", s.byte);
            assert!(s.byte >= hi.source.0 && s.byte <= hi.source.1, "stop {} out of {:?} in {text:?}", s.byte, hi.source);
            assert!(s.x.is_finite() && s.x >= 0.0, "invalid stop x in {text:?}: {s:?}");
            assert!(seen_stop_bytes.insert(s.byte), "duplicate stop byte {} across lines in {text:?}", s.byte);
        }
        if idx + 1 < on.lines.len() {
            assert!(
                hi.stops.iter().all(|s| s.byte < hi.source.1),
                "non-final line emitted trailing source.1 stop in {text:?}: {:?}",
                hi.stops
            );
        }
        for w in hi.stops.windows(2) {
            assert!(w[0].byte < w[1].byte, "stops not strictly increasing in {text:?}: {:?}", hi.stops);
        }
    }
    if max_lines.is_none() && !on.lines.is_empty() {
        assert_eq!(prev_end, text.len() as u32, "{text:?}");
    }
}

#[test]
fn stops_invariants_over_f12_and_edges() {
    let (mut m, _, _) = measure_with_ubuntu();
    let node = nid("n");

    // Empty string: one line 0..0 with Stop { byte: 0, x: 0.0 }.
    let empty = m.text(&TextRequest { node: &node, text: "", style_token: "body", wrap: true, max_lines: None, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] }, 200.0);
    assert_eq!(empty.lines.len(), 1);
    assert_eq!(empty.lines[0].source, (0, 0));
    assert_eq!(empty.lines[0].stops, [Stop { byte: 0, x: 0.0 }]);

    // Soft-wrap downstream affinity: trailing source.1 is on next line, not previous.
    let wrapped = m.text(&TextRequest { node: &node, text: "hello world", style_token: "body", wrap: true, max_lines: None, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] }, 60.0);
    assert_eq!(wrapped.lines.len(), 2, "expected 2 wrapped lines: {:?}", wrapped.lines);
    assert_ne!(wrapped.lines[0].stops.last().map(|s| s.byte), Some(wrapped.lines[0].source.1));
    assert_eq!(wrapped.lines[1].stops.first().map(|s| s.byte), Some(wrapped.lines[1].source.0));
    assert_eq!(wrapped.lines[1].stops.last().map(|s| s.byte), Some(11));

    // Paragraph ends before newline kept on line; trailing newline keeps line 0 without duplicate stop 2.
    let para = m.text(&TextRequest { node: &node, text: "a\nb", style_token: "body", wrap: true, max_lines: None, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] }, 200.0);
    assert_eq!(para.lines.len(), 2);
    assert_eq!(para.lines[0].stops.iter().map(|s| s.byte).collect::<Vec<_>>(), vec![0, 1]);
    assert_eq!(para.lines[1].stops.iter().map(|s| s.byte).collect::<Vec<_>>(), vec![2, 3]);
    assert!(para.lines[1].stops[1].x > 0.0, "non-empty LTR end_x must be > 0");

    let trailing_nl = m.text(&TextRequest { node: &node, text: "a\n", style_token: "body", wrap: true, max_lines: None, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] }, 200.0);
    assert_eq!(trailing_nl.lines.len(), 2);
    assert_eq!(trailing_nl.lines[0].source, (0, 2));
    assert_eq!(trailing_nl.lines[0].stops.iter().map(|s| s.byte).collect::<Vec<_>>(), vec![0, 1]);
    assert!(trailing_nl.lines[0].stops[1].x > 0.0);
    assert_eq!(trailing_nl.lines[1].source, (2, 2));
    assert_eq!(trailing_nl.lines[1].stops, [Stop { byte: 2, x: 0.0 }]);

    let f12 = Fixture::F12TextEdge.build();
    let mut corpus: Vec<String> = Vec::new();
    let mut stack = vec![&f12.surfaces[0].root];
    while let Some(n) = stack.pop() {
        match n {
            Node::Text(t) => {
                if let ValString::Const(lit) = &t.content {
                    corpus.push(lit.value.clone());
                }
            }
            Node::Box(b) => stack.extend(&b.children),
            _ => {}
        }
    }
    assert_eq!(corpus.len(), 5);
    corpus.extend([
        "".to_string(),
        "hello world".to_string(),
        "a\nb\nc".to_string(),
        "a\r\nb".to_string(),
        "a\n".to_string(),
    ]);

    for text in &corpus {
        for width in [32.0, 80.0, 240.0] {
            for wrap in [false, true] {
                for max_lines in [None, Some(2)] {
                    check_stops_invariants(&mut m, text, wrap, max_lines, width);
                }
            }
        }
    }
}

#[test]
fn core_frame_and_set_theme_round_trip() {
    let mut m = HbGpuMeasure::new();
    let f0 = m.register_font(font_bytes("UbuntuSansMono.ttf"), 400.0, 100.0, 0.0).unwrap();
    let f1 = m.register_font(font_bytes("UbuntuSans[wdth,wght].ttf"), 700.0, 100.0, 0.0).unwrap();

    let mut core = Core::new(Config::new("renderer.pixels"), Box::new(m));
    let doc = SurfaceDocument {
        provider_id: String::from("provider.pixels"),
        label: seg("main"),
        version: ver(1),
        title: "pixels".into(),
        root: boxed("root", vec![text_node("greeting", "Hello Pixels")]),
        commands: vec![],
        shortcuts: vec![],
        styles: None,
    };
    let mut state = MemState::new();
    state.put(&doc.provider_id, &doc);
    core.show(doc.provider_id.clone(), doc.record_key());

    let out1 = core.frame(
        FrameInput { now: Timestamp(0), viewport: (800.0, 600.0), scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut SeqIds::new() },
    );
    let text_cmds1: Vec<_> = out1
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::Text { run: TextRunRef::Glyphs { font, size, glyphs, .. }, color, .. } => {
                Some((*font, *size, out1.ir.glyphs(*glyphs).unwrap().len(), *color))
            }
            _ => None,
        })
        .collect();
    assert_eq!(text_cmds1.len(), 1);
    assert_eq!(text_cmds1[0].0, f0);
    assert_eq!(text_cmds1[0].1, 16.0);
    assert!(text_cmds1[0].2 > 0);

    let mut theme = Theme::std();
    let custom_color = rgba_u8(0x11, 0x22, 0x33, 0xff );
    theme.text.insert(
        "body".to_string(),
        TextStyle { color: custom_color, font: Some(f1), size: 22.0, axes: Vec::new(), features: Vec::new(), palette: None, shadow: None, underline: false, bold: false, italic: false },
    );
    core.set_theme(theme);

    let out2 = core.frame(
        FrameInput { now: Timestamp(1), viewport: (800.0, 600.0), scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut SeqIds::new() },
    );
    let text_cmds2: Vec<_> = out2
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::Text { run: TextRunRef::Glyphs { font, size, glyphs, .. }, color, .. } => {
                Some((*font, *size, out2.ir.glyphs(*glyphs).unwrap().len(), *color))
            }
            _ => None,
        })
        .collect();
    assert_eq!(text_cmds2.len(), 1);
    assert_eq!(text_cmds2[0].0, f1);
    assert_eq!(text_cmds2[0].1, 22.0);
    assert_eq!(text_cmds2[0].3, custom_color);
    assert!(text_cmds2[0].2 > 0);
}

#[test]
fn controls_and_text_never_clip_under_device_rounding() {
    let mono = font_bytes("UbuntuSansMono.ttf");
    let var = font_bytes("UbuntuSans[wdth,wght].ttf");
    let doc = SurfaceDocument {
        provider_id: String::from("provider.pixels"),
        label: seg("controls"),
        version: ver(1),
        title: "controls".into(),
        root: boxed(
            "root",
            vec![
                text_node("leaf-text", "Line A\nLine B"),
                Node::TextInput(TextInputNode {
                    common: common("single-in"),
                    multiline: false,
                    input_kind: InputKind::Text,
                    placeholder: lit_text("placeholder"),
                    initial: lit_text("Single"),
                    submit: command("go"),
                    on_change: None,
                    enabled: None,
                    read_only: None,
                    max_length: None,
                }),
                Node::TextInput(TextInputNode {
                    common: common("multi-in"),
                    multiline: true,
                    input_kind: InputKind::Text,
                    placeholder: lit_text("placeholder"),
                    initial: lit_text("L1\nL2\nL3"),
                    submit: command("go"),
                    on_change: None,
                    enabled: None,
                    read_only: None,
                    max_length: None,
                }),
                Node::Select(SelectNode {
                    common: common("pick"),
                    options: OptionList::Literal(LiteralOptions {
                        options: vec![SelectOption { value: "dark".into(), label: "Dark".into() }],
                    }),
                    value: record_bind(path(&["Theme"]), None),
                    on_change: command("go"),
                    enabled: None,
                }),
            ],
        ),
        commands: vec![CommandDecl {
            id: String::from("go"),
            payload_schema: String::from("gamecult.thing.test.go.v1"),
            captures: vec![nid("single-in"), nid("multi-in"), nid("pick")],
            confirm: None,
        }],
        shortcuts: vec![],
    styles: None,
    };

    for (font_label, bytes) in [("mono", mono), ("var", var)] {
        for size in [16.0, 21.0, 22.0, 24.0, 25.0, 28.0] {
            for scale in [1.0, 1.25, 1.5, 2.0] {
                let mut m = HbGpuMeasure::new();
                let fid = m.register_font(bytes.clone(), 400.0, 100.0, 0.0).unwrap();
                let mut theme = Theme::std();
                theme.text.get_mut("body").unwrap().font = Some(fid);
                theme.text.get_mut("body").unwrap().size = size;
                theme.text.get_mut("thing.text").unwrap().font = Some(fid);
                theme.text.get_mut("thing.text").unwrap().size = size;

                let mut core = Core::new(Config::new("renderer.pixels"), Box::new(m));
                core.set_theme(theme);
                let mut state = MemState::new();
                state.put(&doc.provider_id, &doc);
                state.put_value(
                    Address {
                        provider: String::from("provider.a"),
                        schema: String::from("gamecult.thing3.test.v1"),
                        key: String::from("row-1"),
                    },
                    StateValue::Record(vec![("Theme".into(), StateValue::Text("dark".into()))]),
                );
                core.show(doc.provider_id.clone(), doc.record_key());

                let out = core.frame(
                    FrameInput { now: Timestamp(0), viewport: (800.0, 600.0), scale, events: vec![] },
                    Ports { state: &mut state, ids: &mut SeqIds::new() },
                );
                assert!(out.diagnostics.is_empty(), "unexpected diagnostics: {:?}", out.diagnostics);
                let text_count = out.ir.ops.iter().filter(|c| matches!(c, RenderOp::Text { .. })).count();
                // 2 lines (Leaf::Text) + 1 (single TextInput) + 3 (multiline TextInput) + 1 (Select) = 7.
                assert_eq!(text_count, 7, "font={font_label} size={size} scale={scale} clipped text: {:?}", out.ir.ops);

                if size >= 28.0 {
                    let stroke_heights: Vec<f32> = out
                        .ir
                        .ops
                        .iter()
                        .filter_map(|c| match c {
                            RenderOp::StrokeRect { rect, .. } => Some(rect.h),
                            _ => None,
                        })
                        .collect();
                    assert_eq!(stroke_heights.len(), 3);
                    assert!(stroke_heights[0] > 24.0, "single TextInput did not scale above 24.0: {:?}", stroke_heights);
                    assert!(stroke_heights[1] > 72.0, "multi TextInput did not scale above 72.0: {:?}", stroke_heights);
                    assert!(stroke_heights[2] > 24.0, "Select did not scale above 24.0: {:?}", stroke_heights);
                }
            }
        }
    }
}

#[test]
fn rtl_and_mixed_bidi_stops_match_visual_edges() {
    let (mut m, _, _) = measure_with_ubuntu();
    let node = nid("n");

    // Pure RTL: logical byte 0 sits at right edge (line width), descending to byte 8 at x = 0.0.
    let rtl = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}";
    let rtl_w = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Text(rtl.into()), style_token: "body", wrap: false, max_lines: None, ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    ).0;
    let rtl_laid = m.text(
        &TextRequest { node: &node, text: rtl, style_token: "body", wrap: false, max_lines: None, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] },
        400.0,
    );
    assert_eq!(rtl_laid.lines.len(), 1);
    let rtl_stops = &rtl_laid.lines[0].stops;
    assert_eq!(rtl_stops.iter().map(|s| s.byte).collect::<Vec<_>>(), vec![0, 2, 4, 6, 8]);
    assert!((rtl_stops[0].x - rtl_w).abs() < 1e-3, "byte 0 should be at right edge {rtl_w}: {rtl_stops:?}");
    assert_eq!(rtl_stops[4].x, 0.0, "trailing byte 8 of RTL must be at left edge 0.0: {rtl_stops:?}");
    for w in rtl_stops.windows(2) {
        assert!(w[0].x > w[1].x, "RTL visual stops must descend monotonically: {rtl_stops:?}");
    }

    // Mixed bidi: "Hello " (0..6) + RTL (6..14) + " end" (14..18).
    // Byte 6 (logical start of RTL) and byte 14 (logical start of " end") share the LTR->RTL seam x.
    let mixed = "Hello \u{5e9}\u{5dc}\u{5d5}\u{5dd} end";
    let mixed_laid = m.text(
        &TextRequest { node: &node, text: mixed, style_token: "body", wrap: false, max_lines: None, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] },
        600.0,
    );
    assert_eq!(mixed_laid.lines.len(), 1);
    let stop_x = |b: u32| mixed_laid.lines[0].stops.iter().find(|s| s.byte == b).unwrap().x;
    assert!((stop_x(6) - stop_x(14)).abs() < 1e-3, "LTR->RTL seam mismatch: byte6={} byte14={}", stop_x(6), stop_x(14));
    assert!(stop_x(6) > stop_x(8) && stop_x(8) > stop_x(10) && stop_x(10) > stop_x(12));
    assert!(stop_x(12) > stop_x(5) && stop_x(5) > stop_x(0));
    assert!(stop_x(18) > stop_x(14));

    // Trailing RTL: "Hello \u{5e9}\u{5dc}\u{5d5}\u{5dd}" (0..14).
    // Byte 14 sits at the left edge of the RTL run (< stop_x(12) and > stop_x(5)).
    let tail_rtl = "Hello \u{5e9}\u{5dc}\u{5d5}\u{5dd}";
    let tail_laid = m.text(
        &TextRequest { node: &node, text: tail_rtl, style_token: "body", wrap: false, max_lines: None, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] },
        600.0,
    );
    let tail_x = |b: u32| tail_laid.lines[0].stops.iter().find(|s| s.byte == b).unwrap().x;
    assert!(tail_x(6) > tail_x(8) && tail_x(8) > tail_x(10) && tail_x(10) > tail_x(12));
    assert!(tail_x(14) < tail_x(12) && tail_x(14) > tail_x(5));
}

#[test]
fn unregistered_font_fallback_preserves_source_and_stops() {
    let node = nid("n");
    let mut empty_m = HbGpuMeasure::new();

    let (mut unknown_m, _, _) = measure_with_ubuntu();
    let mut bad_font_theme = Theme::std();
    bad_font_theme.text.get_mut("body").unwrap().font = Some(FontId(99));
    unknown_m.set_theme(&bad_font_theme);

    for m in [&mut empty_m, &mut unknown_m] {
        let meas_abc = m.measure(
            &Leaf::Text { node: &node, content: &Bound::Text("abc".into()), style_token: "body", wrap: true, max_lines: None, ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
            Constraint { known: [None, None], available: [Avail::Definite(200.0), Avail::MaxContent] },
        );
        assert_eq!(meas_abc, (0.0, 16.0));
        let laid_abc = m.text(
            &TextRequest { node: &node, text: "abc", style_token: "body", wrap: true, max_lines: None, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] },
            200.0,
        );
        assert_eq!(laid_abc.lines.len(), 1);
        assert_eq!(laid_abc.lines[0].source, (0, 3));
        assert_eq!(laid_abc.lines[0].height, 16.0);
        assert_eq!(
            laid_abc.lines[0].stops,
            vec![
                Stop { byte: 0, x: 0.0 },
                Stop { byte: 1, x: 0.0 },
                Stop { byte: 2, x: 0.0 },
                Stop { byte: 3, x: 0.0 },
            ]
        );

        let meas_para = m.measure(
            &Leaf::Text { node: &node, content: &Bound::Text("a\nb".into()), style_token: "body", wrap: true, max_lines: None, ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
            Constraint { known: [None, None], available: [Avail::Definite(200.0), Avail::MaxContent] },
        );
        assert_eq!(meas_para, (0.0, 32.0));
        let laid_para = m.text(
            &TextRequest { node: &node, text: "a\nb", style_token: "body", wrap: true, max_lines: None, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] },
            200.0,
        );
        assert_eq!(laid_para.lines.len(), 2);
        assert_eq!(laid_para.lines[0].y, 0.0);
        assert_eq!(laid_para.lines[0].source, (0, 2));
        assert_eq!(laid_para.lines[0].stops, vec![Stop { byte: 0, x: 0.0 }, Stop { byte: 1, x: 0.0 }]);
        assert_eq!(laid_para.lines[1].y, 16.0);
        assert_eq!(laid_para.lines[1].source, (2, 3));
        assert_eq!(laid_para.lines[1].stops, vec![Stop { byte: 2, x: 0.0 }, Stop { byte: 3, x: 0.0 }]);

        let laid_crlf = m.text(
            &TextRequest { node: &node, text: "a\r\n\nb", style_token: "body", wrap: true, max_lines: None, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] },
            200.0,
        );
        assert_eq!(laid_crlf.lines.len(), 3);
        assert_eq!(laid_crlf.lines[0].source, (0, 3));
        assert_eq!(laid_crlf.lines[0].stops, vec![Stop { byte: 0, x: 0.0 }, Stop { byte: 1, x: 0.0 }]);
        assert_eq!(laid_crlf.lines[1].y, 16.0);
        assert_eq!(laid_crlf.lines[1].source, (3, 4));
        assert_eq!(laid_crlf.lines[1].stops, vec![Stop { byte: 3, x: 0.0 }]);
        assert_eq!(laid_crlf.lines[2].y, 32.0);
        assert_eq!(laid_crlf.lines[2].source, (4, 5));
        assert_eq!(laid_crlf.lines[2].stops, vec![Stop { byte: 4, x: 0.0 }, Stop { byte: 5, x: 0.0 }]);

        let laid_empty = m.text(
            &TextRequest { node: &node, text: "", style_token: "body", wrap: true, max_lines: None, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] },
            200.0,
        );
        assert_eq!(laid_empty.lines.len(), 1);
        assert_eq!(laid_empty.lines[0].source, (0, 0));
        assert_eq!(laid_empty.lines[0].stops, vec![Stop { byte: 0, x: 0.0 }]);

        let laid_cap0 = m.text(
            &TextRequest { node: &node, text: "abc", style_token: "body", wrap: true, max_lines: Some(0), ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] },
            200.0,
        );
        assert!(laid_cap0.lines.is_empty());

        for sample in ["", "abc", "a\nb", "a\r\nb", "a\n"] {
            check_stops_invariants(m, sample, true, None, 200.0);
            check_stops_invariants(m, sample, false, Some(1), 200.0);
        }
    }
}

#[test]
fn matrix_button_content_box_max_lines_and_controls_never_overflow_or_clip() {
    let fonts = [
        ("UbuntuSansMono", font_bytes("UbuntuSansMono.ttf")),
        ("UbuntuSansVar", font_bytes("UbuntuSans[wdth,wght].ttf")),
        ("Montserrat", font_bytes("Montserrat[wght].ttf")),
    ];

    let mut content_box_style = style();
    content_box_style.size = thing_testkit::build::size2(DimensionVal::Content, DimensionVal::Content);
    content_box_style.align_items = ItemAlign::Start;
    content_box_style.padding = edges(px(0.0));
    let mut border_paint = plain_paint();
    border_paint.border = Some(Border {
        fill: solid(ColorVal::Rgba(rgba_u8(255, 255, 255, 255))),
        width: val_f64(1.0),
    });

    let doc = SurfaceDocument {
        provider_id: String::from("provider.pixels"),
        label: seg("matrix"),
        version: ver(1),
        title: "matrix".into(),
        root: Node::Box(BoxNode {
            common: common("root"),
            style: BoxStyle { align_items: ItemAlign::Start, ..style() },
            paint: plain_paint(),
            role: Role::Group,
            children: vec![
                Node::Box(BoxNode {
                    common: common("btn-row"),
                    style: BoxStyle {
                        direction: Direction::Row,
                        align_items: ItemAlign::Start,
                        ..style()
                    },
                    paint: plain_paint(),
                    role: Role::Group,
                    children: vec![
                        Node::Button(ButtonNode {
                            common: common("btn-wrap"),
                            content: vec![Node::Text(TextNode {
                                common: common("btn-wrap-lbl"),
                                content: lit_text("Hello World"),
                                style_token: "body".into(),
                                wrap: true,
                                max_lines: None,
                                selectable: false,
                                axes: vec![],
                                features: vec![],
                                palette: None,
                                ellipsis: None,
                                spans: None,
                            })],
                            on_activate: command("go"),
                            enabled: lit_bool(true),
                            active: None,
                            tooltip_node: None,
                            arg: None,
                        }),
                        Node::Button(ButtonNode {
                            common: common("btn-max1"),
                            content: vec![Node::Text(TextNode {
                                common: common("btn-max1-lbl"),
                                content: lit_text("Hello World"),
                                style_token: "body".into(),
                                wrap: true,
                                max_lines: Some(count(1)),
                                selectable: false,
                                axes: vec![],
                                features: vec![],
                                palette: None,
                                ellipsis: None,
                                spans: None,
                            })],
                            on_activate: command("go"),
                            enabled: lit_bool(true),
                            active: None,
                            tooltip_node: None,
                            arg: None,
                        }),
                    ],
                    on_pointer: None,
                    on_wheel: None,
                    tooltip_node: None,
                }),
                Node::Box(BoxNode {
                    common: common("wrap-box"),
                    style: content_box_style,
                    paint: border_paint,
                    role: Role::Group,
                    children: vec![Node::Text(TextNode {
                        common: common("wrap-box-lbl"),
                        content: lit_text("Hello World"),
                        style_token: "body".into(),
                        wrap: true,
                        max_lines: None,
                        selectable: false,
                        axes: vec![],
                        features: vec![],
                        palette: None,
                        ellipsis: None,
                        spans: None,
                    })],
                    on_pointer: None,
                    on_wheel: None,
                    tooltip_node: None,
                }),
                Node::Text(TextNode {
                    common: common("text-max1"),
                    content: lit_text("Hello World"),
                    style_token: "body".into(),
                    wrap: true,
                    max_lines: Some(count(1)),
                    selectable: false,
                    axes: vec![],
                    features: vec![],
                    palette: None,
                    ellipsis: None,
                    spans: None,
                }),
                Node::TextInput(TextInputNode {
                    common: common("single-in"),
                    multiline: false,
                    input_kind: InputKind::Text,
                    placeholder: lit_text("placeholder"),
                    initial: lit_text("Single"),
                    submit: command("go"),
                    on_change: None,
                    enabled: None,
                    read_only: None,
                    max_length: None,
                }),
                Node::TextInput(TextInputNode {
                    common: common("multi-in"),
                    multiline: true,
                    input_kind: InputKind::Text,
                    placeholder: lit_text("placeholder"),
                    initial: lit_text("L1\nL2\nL3"),
                    submit: command("go"),
                    on_change: None,
                    enabled: None,
                    read_only: None,
                    max_length: None,
                }),
                Node::Select(SelectNode {
                    common: common("pick"),
                    options: OptionList::Literal(LiteralOptions {
                        options: vec![SelectOption { value: "dark".into(), label: "Dark".into() }],
                    }),
                    value: record_bind(path(&["Theme"]), None),
                    on_change: command("go"),
                    enabled: None,
                }),
            ],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        }),
        commands: vec![CommandDecl {
            id: String::from("go"),
            payload_schema: String::from("gamecult.thing.test.go.v1"),
            captures: vec![nid("single-in"), nid("multi-in"), nid("pick")],
            confirm: None,
        }],
        shortcuts: vec![],
    styles: None,
    };

    for (fname, bytes) in &fonts {
        for size in 11..=33 {
            let size = size as f32;
            for scale in [0.5f32, 0.75, 1.0, 1.25, 1.333, 1.5, 1.75, 2.0] {
                let mut m = HbGpuMeasure::new();
                let fid = m.register_font(bytes.clone(), 400.0, 100.0, 0.0).unwrap();
                let mut theme = Theme::std();
                for token in ["body", "thing.text", "thing.text.placeholder"] {
                    let s = theme.text.get_mut(token).unwrap();
                    s.font = Some(fid);
                    s.size = size;
                }
                let mut core = Core::new(Config::new("renderer.pixels"), Box::new(m));
                core.set_theme(theme);

                let mut state = MemState::new();
                state.put(&doc.provider_id, &doc);
                state.put_value(
                    Address {
                        provider: String::from("provider.a"),
                        schema: String::from("gamecult.thing3.test.v1"),
                        key: String::from("row-1"),
                    },
                    StateValue::Record(vec![("Theme".into(), StateValue::Text("dark".into()))]),
                );
                core.show(doc.provider_id.clone(), doc.record_key());

                let out = core.frame(
                    FrameInput { now: Timestamp(0), viewport: (800.0, 1200.0), scale, events: vec![] },
                    Ports { state: &mut state, ids: &mut SeqIds::new() },
                );
                assert!(out.diagnostics.is_empty(), "{fname} size={size} scale={scale} diag={:?}", out.diagnostics);

                // Expected Text commands:
                // 1 (btn-wrap) + 1 (btn-max1) + 1 (wrap-box) + 1 (text-max1)
                // + 1 (single-in) + 3 (multi-in) + 1 (pick) = 9
                let texts: Vec<_> = out
                    .ir
                    .ops
                    .iter()
                    .filter_map(|c| match c {
                        RenderOp::Text { origin, run: TextRunRef::Glyphs { glyphs, .. }, .. } => {
                            Some((*origin, out.ir.glyphs(*glyphs).unwrap().len()))
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    texts.len(),
                    9,
                    "{fname} size={size} scale={scale}: expected 9 Text commands (no re-wrap, no clip), got {}",
                    texts.len()
                );

                // First 4 Text commands are the 4 "Hello World" labels (11 glyphs each, never dropped).
                for (idx, &(_, glyph_count)) in texts[..4].iter().enumerate() {
                    assert_eq!(
                        glyph_count, 11,
                        "{fname} size={size} scale={scale} text[{idx}] dropped glyphs: {glyph_count}"
                    );
                }

                // StrokeRects in paint order: btn-wrap (0), btn-max1 (1), wrap-box (2), single-in (3), multi-in (4), pick (5).
                let strokes: Vec<_> = out
                    .ir
                    .ops
                    .iter()
                    .filter_map(|c| match c {
                        RenderOp::StrokeRect { rect, .. } => Some(*rect),
                        _ => None,
                    })
                    .collect();
                assert_eq!(strokes.len(), 6);
                // Text origin for btn-wrap, btn-max1, wrap-box must stay inside their border boxes.
                for (t_idx, s_idx) in [(0, 0), (1, 1), (2, 2)] {
                    let (ox, oy) = texts[t_idx].0;
                    let r = strokes[s_idx];
                    assert!(
                        ox >= r.x && ox < r.x + r.w && oy >= r.y && oy < r.y + r.h,
                        "{fname} size={size} scale={scale}: text[{t_idx}] ({ox},{oy}) outside border {r:?}"
                    );
                }
            }
        }
    }

    // Precision roundtrip boundary in Device::ceil_device: when (v * k).ceil() / k < v by 1 ULP
    // (e.g. k=0.75, v=6.666667), layout still reserves enough device pixels that laid.w / k >= v.
    struct ExactFrac(f32, f32);
    impl Measure for ExactFrac {
        fn measure(&mut self, _: &Leaf, _: Constraint) -> (f32, f32) {
            (self.0, self.1)
        }
        fn text(&mut self, _: &TextRequest, _: f32) -> TextLayout {
            TextLayout::default()
        }
    }
    let frac_doc = SurfaceDocument {
        provider_id: String::from("provider.pixels"),
        label: seg("frac"),
        version: ver(1),
        title: "frac".into(),
        root: Node::Box(BoxNode {
            common: common("root"),
            style: BoxStyle { align_items: ItemAlign::Start, ..style() },
            paint: plain_paint(),
            role: Role::Group,
            children: vec![text_node("lbl", "x")],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        }),
        commands: vec![],
        shortcuts: vec![],
        styles: None,
    };
    let mut st = MemState::new();
    let limits = Limits::default();
    let res = resolve(&frac_doc, &st, &limits);
    let mut binder = Binder::new(limits);
    binder.bind(res.tree.unwrap(), &mut st, &mut Ledger::new());
    let frac_tree = binder.tree(&frac_doc.record_key()).unwrap();
    for (scale, w, h) in [
        (0.75f32, 6.666667f32, 13.333334f32),
        (1.25f32, 14.400001f32, 15.200001f32),
        (1.5f32, 11.333334f32, 6.666667f32),
    ] {
        let laid = layout(
            frac_tree,
            &LayoutFrame { viewport: (400.0, 400.0), scale },
            &mut ExactFrac(w, h),
        )
        .unwrap();
        let lbl = laid.nodes.iter().find(|n| n.id.as_str() == "lbl").unwrap();
        assert!(lbl.rect.w / scale >= w, "scale={scale}: {}/{} < {w}", lbl.rect.w, scale);
        assert!(lbl.rect.h / scale >= h, "scale={scale}: {}/{} < {h}", lbl.rect.h, scale);
    }
}

#[test]
fn rtl_trailing_newline_and_empty_line_stops() {
    let (mut m, _, _) = measure_with_ubuntu();
    let node = nid("n");

    // "שלום\n": trailing empty RTL line keeps RTL start origin (not 0.0) under wrap=true and wrap=false.
    let rtl_nl = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}\n";
    for wrap in [true, false] {
        let laid = m.text(
            &TextRequest { node: &node, text: rtl_nl, style_token: "body", wrap, max_lines: None, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] },
            400.0,
        );
        assert_eq!(laid.lines.len(), 2, "wrap={wrap}");
        assert_eq!(laid.lines[0].source, (0, 9));
        assert_eq!(laid.lines[1].source, (9, 9));
        let line0_origin = laid.lines[0].stops[0].x;
        assert!(line0_origin > 30.0, "wrap={wrap} line0_origin={line0_origin}");
        assert_eq!(laid.lines[1].stops.len(), 1);
        assert_eq!(laid.lines[1].stops[0].byte, 9);
        assert!(
            (laid.lines[1].stops[0].x - line0_origin).abs() < 1e-3,
            "wrap={wrap}: trailing empty RTL line stop {:?} should match line 0 RTL origin {line0_origin}",
            laid.lines[1].stops[0]
        );
        check_stops_invariants(&mut m, rtl_nl, wrap, None, 400.0);
    }

    // Mid-text blank RTL line and trailing RTL paragraph: "שלום\n\nעולם".
    let rtl_blank = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}\n\n\u{5e2}\u{5d5}\u{5dc}\u{5dd}";
    let laid_blank = m.text(
        &TextRequest { node: &node, text: rtl_blank, style_token: "body", wrap: true, max_lines: None, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] },
        400.0,
    );
    assert_eq!(laid_blank.lines.len(), 3);
    assert_eq!(laid_blank.lines[1].stops, vec![Stop { byte: 9, x: 400.0 }]);
    assert!((laid_blank.lines[2].stops[0].x - 400.0).abs() < 1e-3);
    check_stops_invariants(&mut m, rtl_blank, true, None, 400.0);

    // LTR trailing newline: "hello\n" ends at x = 0.0 on line 1.
    let ltr_nl = "hello\n";
    let laid_ltr = m.text(
        &TextRequest { node: &node, text: ltr_nl, style_token: "body", wrap: true, max_lines: None, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] },
        200.0,
    );
    assert_eq!(laid_ltr.lines.len(), 2);
    assert_eq!(laid_ltr.lines[1].source, (6, 6));
    assert_eq!(laid_ltr.lines[1].stops, vec![Stop { byte: 6, x: 0.0 }]);
    check_stops_invariants(&mut m, ltr_nl, true, None, 200.0);

    // "" and "\n": clusterless empty lines sit at x = 0.0.
    let laid_empty = m.text(
        &TextRequest { node: &node, text: "", style_token: "body", wrap: true, max_lines: None, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] },
        200.0,
    );
    assert_eq!(laid_empty.lines.len(), 1);
    assert_eq!(laid_empty.lines[0].stops, vec![Stop { byte: 0, x: 0.0 }]);

    let laid_just_nl = m.text(
        &TextRequest { node: &node, text: "\n", style_token: "body", wrap: true, max_lines: None, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] },
        200.0,
    );
    assert_eq!(laid_just_nl.lines.len(), 2);
    assert_eq!(laid_just_nl.lines[0].source, (0, 1));
    assert_eq!(laid_just_nl.lines[0].stops, vec![Stop { byte: 0, x: 0.0 }]);
    assert_eq!(laid_just_nl.lines[1].source, (1, 1));
    assert_eq!(laid_just_nl.lines[1].stops, vec![Stop { byte: 1, x: 0.0 }]);
    check_stops_invariants(&mut m, "\n", true, None, 200.0);
}

#[test]
fn textinput_height_respects_larger_placeholder_style() {
    let mont = font_bytes("Montserrat[wght].ttf");
    let mut m = HbGpuMeasure::new();
    let fid = m.register_font(mont, 400.0, 100.0, 0.0).unwrap();

    let mut theme = Theme::std();
    theme.text.get_mut("thing.text").unwrap().font = Some(fid);
    theme.text.get_mut("thing.text").unwrap().size = 20.0;
    theme.text.get_mut("thing.text.placeholder").unwrap().font = Some(fid);
    theme.text.get_mut("thing.text.placeholder").unwrap().size = 24.0;

    let mut core = Core::new(Config::new("renderer.pixels"), Box::new(m));
    core.set_theme(theme);

    let doc = SurfaceDocument {
        provider_id: String::from("provider.pixels"),
        label: seg("placeholder"),
        version: ver(1),
        title: "placeholder".into(),
        root: boxed(
            "root",
            vec![
                Node::TextInput(TextInputNode {
                    common: common("single-ph"),
                    multiline: false,
                    input_kind: InputKind::Text,
                    placeholder: lit_text("Placeholder"),
                    initial: lit_text(""),
                    submit: command("go"),
                    on_change: None,
                    enabled: None,
                    read_only: None,
                    max_length: None,
                }),
                Node::TextInput(TextInputNode {
                    common: common("multi-ph"),
                    multiline: true,
                    input_kind: InputKind::Text,
                    placeholder: lit_text("P1\nP2\nP3"),
                    initial: lit_text(""),
                    submit: command("go"),
                    on_change: None,
                    enabled: None,
                    read_only: None,
                    max_length: None,
                }),
            ],
        ),
        commands: vec![CommandDecl {
            id: String::from("go"),
            payload_schema: String::from("gamecult.thing.test.go.v1"),
            captures: vec![nid("single-ph"), nid("multi-ph")],
            confirm: None,
        }],
        shortcuts: vec![],
    styles: None,
    };

    let mut state = MemState::new();
    state.put(&doc.provider_id, &doc);
    core.show(doc.provider_id.clone(), doc.record_key());

    let out = core.frame(
        FrameInput { now: Timestamp(0), viewport: (800.0, 600.0), scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut SeqIds::new() },
    );
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);

    let text_cmds: Vec<_> = out
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::Text { run: TextRunRef::Glyphs { size, glyphs, .. }, .. } => {
                Some((*size, out.ir.glyphs(*glyphs).unwrap().len()))
            }
            _ => None,
        })
        .collect();
    // 1 single-line placeholder + 3 multiline placeholder lines = 4 Text commands, all at 24.0px.
    assert_eq!(text_cmds.len(), 4, "placeholder clipped: {:?}", out.ir.ops);
    for (sz, count) in text_cmds {
        assert_eq!(sz, 24.0);
        assert!(count > 0);
    }

    let strokes: Vec<f32> = out
        .ir
        .ops
        .iter()
        .filter_map(|c| match c {
            RenderOp::StrokeRect { rect, .. } => Some(rect.h),
            _ => None,
        })
        .collect();
    assert_eq!(strokes.len(), 2);
    assert!(strokes[0] > 30.0, "single-line height {} ignored 24px placeholder", strokes[0]);
    assert!(strokes[1] > 80.0, "multiline height {} ignored 24px placeholder", strokes[1]);
}

// ============================================================================
// Synthetic minimal TTF builder for deterministic cmap/metrics fallback tests
// ============================================================================

fn build_test_ttf(ascender: i16, descender: i16, line_gap: i16, codepoint_advances: &[(u32, u16)]) -> Vec<u8> {
    let mut cps: Vec<(u32, u16)> = codepoint_advances.to_vec();
    cps.sort_by_key(|&(cp, _)| cp);
    let num_glyphs = (cps.len() + 1) as u16; // glyph 0 is .notdef

    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x00010000u32.to_be_bytes()); // version
    head[12..16].copy_from_slice(&0x5F0F3CF5u32.to_be_bytes()); // magicNumber
    head[18..20].copy_from_slice(&1000u16.to_be_bytes()); // unitsPerEm
    head[50..52].copy_from_slice(&0i16.to_be_bytes()); // indexToLocFormat = 0 (short)

    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x00010000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&ascender.to_be_bytes());
    hhea[6..8].copy_from_slice(&descender.to_be_bytes());
    hhea[8..10].copy_from_slice(&line_gap.to_be_bytes());
    hhea[34..36].copy_from_slice(&num_glyphs.to_be_bytes());

    let mut maxp = vec![0u8; 6];
    maxp[0..4].copy_from_slice(&0x00005000u32.to_be_bytes()); // v0.5
    maxp[4..6].copy_from_slice(&num_glyphs.to_be_bytes());

    let mut hmtx = Vec::with_capacity(num_glyphs as usize * 4);
    hmtx.extend_from_slice(&500u16.to_be_bytes()); // glyph 0 .notdef adv
    hmtx.extend_from_slice(&0i16.to_be_bytes());
    for &(_, adv) in &cps {
        hmtx.extend_from_slice(&adv.to_be_bytes());
        hmtx.extend_from_slice(&0i16.to_be_bytes());
    }

    // cmap format 12 supporting BMP + supplementary plane codepoints.
    let n_groups = cps.len() as u32;
    let fmt12_len = 16u32 + n_groups * 12;
    let mut cmap = Vec::with_capacity(4 + 8 + fmt12_len as usize);
    cmap.extend_from_slice(&0u16.to_be_bytes()); // version
    cmap.extend_from_slice(&1u16.to_be_bytes()); // numTables
    cmap.extend_from_slice(&3u16.to_be_bytes()); // platformID (Windows)
    cmap.extend_from_slice(&10u16.to_be_bytes()); // encodingID (UCS-4)
    cmap.extend_from_slice(&12u32.to_be_bytes()); // offset
    cmap.extend_from_slice(&12u16.to_be_bytes()); // format 12
    cmap.extend_from_slice(&0u16.to_be_bytes()); // reserved
    cmap.extend_from_slice(&fmt12_len.to_be_bytes());
    cmap.extend_from_slice(&0u32.to_be_bytes()); // language
    cmap.extend_from_slice(&n_groups.to_be_bytes());
    for (idx, &(cp, _)) in cps.iter().enumerate() {
        cmap.extend_from_slice(&cp.to_be_bytes());
        cmap.extend_from_slice(&cp.to_be_bytes());
        cmap.extend_from_slice(&((idx + 1) as u32).to_be_bytes());
    }

    let mut glyf = Vec::new();
    let mut loca = Vec::with_capacity((num_glyphs as usize + 1) * 2);
    // Simple 4-point box glyph contour (34 bytes + 2 pad = 36 bytes = 18 two-byte words).
    let mut box_glyph = Vec::with_capacity(36);
    box_glyph.extend_from_slice(&1i16.to_be_bytes()); // numberOfContours = 1
    box_glyph.extend_from_slice(&100i16.to_be_bytes()); // xMin
    box_glyph.extend_from_slice(&100i16.to_be_bytes()); // yMin
    box_glyph.extend_from_slice(&400i16.to_be_bytes()); // xMax
    box_glyph.extend_from_slice(&600i16.to_be_bytes()); // yMax
    box_glyph.extend_from_slice(&3u16.to_be_bytes()); // endPtsOfContours[0] = 3
    box_glyph.extend_from_slice(&0u16.to_be_bytes()); // instructionLength = 0
    box_glyph.extend_from_slice(&[0x01, 0x01, 0x01, 0x01]); // on-curve, 16-bit x/y deltas
    for dx in [100i16, 300, 0, -300] {
        box_glyph.extend_from_slice(&dx.to_be_bytes());
    }
    for dy in [100i16, 0, 500, 0] {
        box_glyph.extend_from_slice(&dy.to_be_bytes());
    }
    box_glyph.extend_from_slice(&[0u8; 2]); // 4-byte align

    // Glyph 0 (.notdef): empty outline.
    loca.extend_from_slice(&0u16.to_be_bytes());
    for &(cp, _) in &cps {
        loca.extend_from_slice(&((glyf.len() / 2) as u16).to_be_bytes());
        if cp != ' ' as u32 && cp != 0x00A0 && cp != 0x2007 && cp != 0x202F {
            glyf.extend_from_slice(&box_glyph);
        }
    }
    loca.extend_from_slice(&((glyf.len() / 2) as u16).to_be_bytes());
    if glyf.is_empty() {
        glyf.resize(4, 0);
    }

    let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"cmap", cmap),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
    ];
    tables.sort_by_key(|&(tag, _)| *tag);

    let num_tables = tables.len() as u16;
    let header_len = 12 + num_tables as usize * 16;
    let mut out = vec![0u8; header_len];
    out[0..4].copy_from_slice(&0x00010000u32.to_be_bytes());
    out[4..6].copy_from_slice(&num_tables.to_be_bytes());

    for (i, (tag, data)) in tables.into_iter().enumerate() {
        let offset = out.len() as u32;
        let length = data.len() as u32;
        out.extend_from_slice(&data);
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        let rec = 12 + i * 16;
        out[rec..rec + 4].copy_from_slice(tag);
        out[rec + 8..rec + 12].copy_from_slice(&offset.to_be_bytes());
        out[rec + 12..rec + 16].copy_from_slice(&length.to_be_bytes());
    }
    out
}

// ============================================================================
// New v2a-2 Tests: Rich ShapeParagraph, Fallbacks, Stage Order, Edge Guards
// ============================================================================

#[test]
fn shape_paragraph_rich_spans_features_and_validation() {
    let mut m = HbGpuMeasure::new();
    let mono = m.register_face(&font_bytes("UbuntuSansMono.ttf"), 0).unwrap();
    let var = m.register_face(&font_bytes("UbuntuSans[wdth,wght].ttf"), 0).unwrap();

    // Empty spans -> empty ShapedParagraph.
    let empty = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[],
            wrap_width: Some(400.0),
            max_lines: None,
            base_dir: None,
        })
        .unwrap();
    assert!(empty.lines.is_empty());
    assert_eq!(empty.width, 0.0);
    assert_eq!(empty.height, 0.0);

    // Invalid size / unknown face / invalid feature rejected up front.
    assert_eq!(
        m.shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan { text: "a", face: mono, size_px: 0.0, axes: &[], features: &[], bold: false, italic: false }],
            wrap_width: None,
            max_lines: None,
            base_dir: None,
        }),
        Err(FontError::InvalidSize)
    );
    assert_eq!(
        m.shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan { text: "a", face: mono, size_px: f32::NAN, axes: &[], features: &[], bold: false, italic: false }],
            wrap_width: None,
            max_lines: None,
            base_dir: None,
        }),
        Err(FontError::InvalidSize)
    );
    assert_eq!(
        m.shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan {
                text: "a",
                face: mono,
                size_px: 16.0,
                axes: &[],
                features: &[FontFeature { tag: FontTag::LIGA, value: 1, start: 5, end: 2 }],
                bold: false,
                italic: false,
            }],
            wrap_width: None,
            max_lines: None,
            base_dir: None,
        }),
        Err(FontError::InvalidFeature)
    );
    assert_eq!(
        m.shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan {
                text: "a",
                face: thing_hbgpu::FaceId(99),
                size_px: 16.0,
                axes: &[],
                features: &[],
                bold: false,
                italic: false,
            }],
            wrap_width: None,
            max_lines: None,
            base_dir: None,
        }),
        Err(FontError::UnknownFace(thing_hbgpu::FaceId(99)))
    );

    // Rich multi-span with mixed BiDi and feature slicing across sub-runs.
    let wght_700 = [FontAxis { tag: FontTag::WGHT, value: 700.0 }];
    let feats = [
        FontFeature { tag: FontTag::LIGA, value: 1, start: 0, end: u32::MAX },
        FontFeature { tag: FontTag::KERN, value: 1, start: 0, end: 4 },
        FontFeature { tag: FontTag::CALT, value: 1, start: 4, end: 12 },
    ];
    let shaped = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[
                RichSpan { text: "Title\n", face: var, size_px: 32.0, axes: &wght_700, features: &[], bold: false, italic: false },
                RichSpan { text: "Body שלום end", face: mono, size_px: 16.0, axes: &[], features: &feats, bold: false, italic: false },
            ],
            wrap_width: Some(480.0),
            max_lines: None,
            base_dir: None,
        })
        .unwrap();

    assert_eq!(shaped.lines.len(), 2);
    assert_eq!(shaped.lines[0].y, 0.0);
    assert_eq!(shaped.lines[0].runs.len(), 1);
    assert_eq!(shaped.lines[0].runs[0].span_index, 0);
    assert_eq!(shaped.lines[0].runs[0].size_px, 32.0);
    assert_eq!(shaped.lines[0].runs[0].source, (0, 5));

    // Line 1 has LTR ("Body "), RTL ("שלום"), LTR (" "), LTR ("end") — all retaining span_index = 1 and paragraph-global sources.
    let line1 = &shaped.lines[1];
    assert!(line1.y > 0.0);
    assert_eq!(line1.runs.len(), 4);
    for run in &line1.runs {
        assert_eq!(run.span_index, 1);
        assert_eq!(run.size_px, 16.0);
        for g in &run.glyphs {
            assert!(g.cluster >= run.source.0 && g.cluster < run.source.1);
            assert!(g.y > 0.0 && g.y < line1.metrics.line_height);
        }
    }
    assert_eq!(line1.runs[0].dir, TextDir::Ltr);
    assert_eq!(line1.runs[1].dir, TextDir::Rtl);
    assert_eq!(line1.runs[2].dir, TextDir::Ltr);
    assert_eq!(line1.runs[3].dir, TextDir::Ltr);
    assert_eq!(line1.runs[0].source, (6, 11));
    assert_eq!(line1.runs[1].source, (11, 19));
    assert_eq!(line1.runs[2].source, (19, 20));
    assert_eq!(line1.runs[3].source, (20, 23));
    assert_eq!(line1.runs[0].x_offset, 0.0);
    for w in line1.runs.windows(2) {
        assert!((w[1].x_offset - (w[0].x_offset + w[0].advance)).abs() < 1e-4);
    }
}

#[test]
fn per_grapheme_fallback_keeps_clusters_intact_and_merges_line_metrics() {
    // Primary font: asc=800, desc=-200, gap=0; maps 'a', 'e', ' '.
    let primary_ttf = build_test_ttf(800, -200, 0, &[('a' as u32, 500), ('e' as u32, 500), (' ' as u32, 300)]);
    // Fallback 1: asc=900, desc=-250, gap=50; maps 'e' and U+1F468 (missing U+0301 and U+1F469).
    let fb1_ttf = build_test_ttf(900, -250, 50, &[('e' as u32, 500), (0x1F468, 800)]);
    // Fallback 2: asc=1100, desc=-300, gap=100; maps 'e', U+0301, U+1F468, U+1F469.
    let fb2_ttf = build_test_ttf(
        1100,
        -300,
        100,
        &[('e' as u32, 500), (0x0301, 0), (0x1F468, 700), (0x1F469, 700)],
    );

    let mut m = HbGpuMeasure::new();
    let primary = m.register_face(&primary_ttf, 0).unwrap();
    let fb1 = m.register_face(&fb1_ttf, 0).unwrap();
    let fb2 = m.register_face(&fb2_ttf, 0).unwrap();

    // Eager push_pinned validation.
    let mut chain = FontFallbackChain::new();
    assert_eq!(
        chain.push_pinned(fb1, &[FontAxis { tag: FontTag::WGHT, value: f32::NAN }]),
        Err(FontError::InvalidAxis)
    );
    chain.push_inheriting(fb1);
    chain.push_pinned(fb2, &[FontAxis { tag: FontTag::WGHT, value: 400.0 }]).unwrap();
    m.set_fallback_chain(chain);

    // Line 0: "a" (primary only -> line_height = (800 - (-200) + 0) * 20 / 1000 = 20.0)
    // Line 1: "e\u{0301} \u{1F468}\u{200D}\u{1F469}" -> combining mark & ZWJ clusters resolve whole to fb2 (line_height = (1100 - (-300) + 100) * 20 / 1000 = 30.0)
    let text = "a\ne\u{0301} \u{1F468}\u{200D}\u{1F469}";
    let shaped = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan { text, face: primary, size_px: 20.0, axes: &[], features: &[], bold: false, italic: false }],
            wrap_width: None,
            max_lines: None,
            base_dir: None,
        })
        .unwrap();

    assert_eq!(shaped.lines.len(), 2);
    assert!((shaped.lines[0].metrics.line_height - 20.0).abs() < 1e-4);
    assert_eq!(shaped.lines[0].runs.len(), 1);
    assert_eq!(shaped.lines[0].runs[0].face, primary);

    // Line 1: "e\u{0301}" (fb2), " " (primary), ZWJ emoji (fb2) -> combining mark and ZWJ never split!
    let l1 = &shaped.lines[1];
    assert!((l1.metrics.line_height - 30.0).abs() < 1e-4, "fallback face must expand line metrics envelope: {:?}", l1.metrics);
    assert_eq!(l1.runs.len(), 3);
    assert_eq!(l1.runs[0].face, fb2);
    assert_eq!(&text[l1.runs[0].source.0 as usize..l1.runs[0].source.1 as usize], "e\u{0301}");
    assert_eq!(l1.runs[1].face, primary);
    assert_eq!(&text[l1.runs[1].source.0 as usize..l1.runs[1].source.1 as usize], " ");
    assert_eq!(l1.runs[2].face, fb2);
    assert_eq!(&text[l1.runs[2].source.0 as usize..l1.runs[2].source.1 as usize], "\u{1F468}\u{200D}\u{1F469}");
}

#[test]
fn u2028_keeps_paragraph_base_dir_and_hard_vs_soft_stops() {
    let mut m = HbGpuMeasure::new();
    let mono = m.register_face(&font_bytes("UbuntuSansMono.ttf"), 0).unwrap();

    // U+2028 is class S: breaks line inside the SAME RTL paragraph without resetting base_dir to LTR.
    // "שלום\u{2028}hello": paragraph starts RTL, so line 1 ("hello") keeps base_dir == Rtl (and right-aligns to wrap_width!).
    let ls_text = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}\u{2028}hello";
    let ls_shaped = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan { text: ls_text, face: mono, size_px: 16.0, axes: &[], features: &[], bold: false, italic: false }],
            wrap_width: Some(400.0),
            max_lines: None,
            base_dir: None,
        })
        .unwrap();
    assert_eq!(ls_shaped.lines.len(), 2);
    assert_eq!(ls_shaped.lines[0].base_dir, TextDir::Rtl);
    assert_eq!(ls_shaped.lines[1].base_dir, TextDir::Rtl);
    assert!(ls_shaped.lines[1].x_origin > 300.0, "line 1 after \\u{{2028}} must stay RTL-aligned: x_origin={}", ls_shaped.lines[1].x_origin);
    // Hard-broken line 0 emits pre-newline stop at byte 8 (< source.1 = 11) at line.x_origin.
    assert_eq!(ls_shaped.lines[0].source, (0, 11));
    assert_eq!(ls_shaped.lines[0].stops.last().unwrap().byte, 8);
    assert!((ls_shaped.lines[0].stops.last().unwrap().x - ls_shaped.lines[0].x_origin).abs() < 1e-3);

    // Compare with hard paragraph break U+2029 (class B): resets base_dir for line 1 ("hello" -> Ltr at x_origin 0.0).
    let ps_text = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}\u{2029}hello";
    let ps_shaped = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan { text: ps_text, face: mono, size_px: 16.0, axes: &[], features: &[], bold: false, italic: false }],
            wrap_width: Some(400.0),
            max_lines: None,
            base_dir: None,
        })
        .unwrap();
    assert_eq!(ps_shaped.lines.len(), 2);
    assert_eq!(ps_shaped.lines[0].base_dir, TextDir::Rtl);
    assert_eq!(ps_shaped.lines[1].base_dir, TextDir::Ltr);
    assert_eq!(ps_shaped.lines[1].x_origin, 0.0);

    // Soft wrap omits source.1; wrap_width edge guards (NaN/Inf/negative).
    let soft = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan { text: "hello world", face: mono, size_px: 16.0, axes: &[], features: &[], bold: false, italic: false }],
            wrap_width: Some(60.0),
            max_lines: None,
            base_dir: None,
        })
        .unwrap();
    assert_eq!(soft.lines.len(), 2);
    assert!(soft.lines[0].stops.iter().all(|s| s.byte < soft.lines[0].source.1));

    for non_finite in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let unwrapped = m
            .shape_paragraph(&ShapeParagraph {
                spans: &[RichSpan { text: "hello world again", face: mono, size_px: 16.0, axes: &[], features: &[], bold: false, italic: false }],
                wrap_width: Some(non_finite),
                max_lines: None,
                base_dir: None,
            })
            .unwrap();
        assert_eq!(unwrapped.lines.len(), 1, "non-finite wrap_width {non_finite} must disable wrap");
    }

    let neg_wrap = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan { text: "abc", face: mono, size_px: 16.0, axes: &[], features: &[], bold: false, italic: false }],
            wrap_width: Some(-25.0),
            max_lines: None,
            base_dir: None,
        })
        .unwrap();
    assert_eq!(neg_wrap.lines.len(), 3, "negative wrap_width clamps to 0.0 -> 1 cluster per line");
}

#[test]
fn rtl_trailing_whitespace_hangs_left_without_overflow() {
    let mut m = HbGpuMeasure::new();
    let mono_bytes = font_bytes("UbuntuSansMono.ttf");
    let mono_face = m.register_face(&mono_bytes, 0).unwrap();
    let mono_id = m.register_font(mono_bytes, 400.0, 100.0, 0.0).unwrap();
    let mut theme = Theme::std();
    theme.text.get_mut("body").unwrap().font = Some(mono_id);
    theme.text.get_mut("body").unwrap().size = 16.0;
    m.set_theme(&theme);

    let base_rtl = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan { text: "\u{5e9}\u{5dc}\u{5d5}\u{5dd}", face: mono_face, size_px: 16.0, axes: &[], features: &[], bold: false, italic: false }],
            wrap_width: None,
            max_lines: None,
            base_dir: None,
        })
        .unwrap();
    let body_w = base_rtl.lines[0].width;
    let space_w = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan { text: "   ", face: mono_face, size_px: 16.0, axes: &[], features: &[], bold: false, italic: false }],
            wrap_width: None,
            max_lines: None,
            base_dir: Some(TextDir::Ltr),
        })
        .unwrap()
        .lines[0]
        .runs[0]
        .advance;

    // 1. Single-line RTL with trailing spaces under wide wrap_width=200.0:
    // spaces hang left of the non-hanging body so body & stop[0] align cleanly to 200.0.
    let wide = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan { text: "\u{5e9}\u{5dc}\u{5d5}\u{5dd}   ", face: mono_face, size_px: 16.0, axes: &[], features: &[], bold: false, italic: false }],
            wrap_width: Some(200.0),
            max_lines: None,
            base_dir: None,
        })
        .unwrap();
    assert_eq!(wide.lines.len(), 1);
    let wl = &wide.lines[0];
    let total_adv: f32 = wl.runs.iter().map(|r| r.advance).sum();
    assert!((wl.width - body_w).abs() < 1e-3);
    assert!((total_adv - (body_w + space_w)).abs() < 1e-3);
    assert!((wl.x_origin - (200.0 - total_adv)).abs() < 1e-3);
    assert!((wl.stops[0].x - 200.0).abs() < 1e-3, "stop[0] must align to 200.0: {:?}", wl.stops);
    let max_gx = wl.runs.iter().flat_map(|r| &r.glyphs).map(|g| g.x + g.advance).fold(f32::NEG_INFINITY, f32::max);
    let min_gx = wl.runs.iter().flat_map(|r| &r.glyphs).map(|g| g.x).fold(f32::INFINITY, f32::min);
    assert!((max_gx - 200.0).abs() < 1e-3, "RTL glyphs overflowed right edge: {max_gx}");
    assert!((min_gx - (200.0 - total_adv)).abs() < 1e-3, "hanging spaces misaligned: {min_gx}");

    // 2. Tight wrap_width == body_w: hanging spaces sit at [-space_w, 0.0], body at [0.0, body_w].
    let tight = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan { text: "\u{5e9}\u{5dc}\u{5d5}\u{5dd}   ", face: mono_face, size_px: 16.0, axes: &[], features: &[], bold: false, italic: false }],
            wrap_width: Some(body_w),
            max_lines: None,
            base_dir: None,
        })
        .unwrap();
    let tl = &tight.lines[0];
    assert!((tl.x_origin + space_w).abs() < 1e-3, "expected x_origin=-space_w, got {}", tl.x_origin);
    assert!((tl.stops[0].x - body_w).abs() < 1e-3, "tight RTL stop[0] overflowed: {:?}", tl.stops);
    let tight_max_gx = tl.runs.iter().flat_map(|r| &r.glyphs).map(|g| g.x + g.advance).fold(f32::NEG_INFINITY, f32::max);
    assert!((tight_max_gx - body_w).abs() < 1e-3);

    // 3. Hard-broken RTL ("שלום   \nעולם") via Measure::text: both lines align right edge to 200.0.
    let node = nid("n");
    let hard = m.text(
        &TextRequest { node: &node, text: "\u{5e9}\u{5dc}\u{5d5}\u{5dd}   \n\u{5e2}\u{5d5}\u{5dc}\u{5dd}", style_token: "body", wrap: true, max_lines: None, ellipsis: false, geometry: true, axes: &[], features: &[], spans: &[] },
        200.0,
    );
    assert_eq!(hard.lines.len(), 2);
    assert!((hard.lines[0].stops[0].x - 200.0).abs() < 1e-3);
    assert!((hard.lines[1].stops[0].x - 200.0).abs() < 1e-3);

    // 4. Soft-wrapped RTL ("שלום   hello" at wrap_width=60.0): line 0 and line 1 both align to 60.0.
    let soft = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan { text: "\u{5e9}\u{5dc}\u{5d5}\u{5dd}   hello", face: mono_face, size_px: 16.0, axes: &[], features: &[], bold: false, italic: false }],
            wrap_width: Some(60.0),
            max_lines: None,
            base_dir: None,
        })
        .unwrap();
    assert_eq!(soft.lines.len(), 2);
    assert!((soft.lines[0].stops[0].x - 60.0).abs() < 1e-3, "soft line 0 overflowed: {:?}", soft.lines[0].stops);
    let l0_max_gx = soft.lines[0].runs.iter().flat_map(|r| &r.glyphs).map(|g| g.x + g.advance).fold(f32::NEG_INFINITY, f32::max);
    assert!((l0_max_gx - 60.0).abs() < 1e-3);
    assert!((soft.lines[1].stops.last().unwrap().x - 60.0).abs() < 1e-3);

    // 5. U+2028 line separator inside RTL paragraph ("שלום  \u{2028}hello" at 300.0): line 0 aligns to 300.0.
    let ls = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan { text: "\u{5e9}\u{5dc}\u{5d5}\u{5dd}  \u{2028}hello", face: mono_face, size_px: 16.0, axes: &[], features: &[], bold: false, italic: false }],
            wrap_width: Some(300.0),
            max_lines: None,
            base_dir: None,
        })
        .unwrap();
    assert_eq!(ls.lines.len(), 2);
    assert_eq!(ls.lines[0].base_dir, TextDir::Rtl);
    assert_eq!(ls.lines[1].base_dir, TextDir::Rtl);
    assert!((ls.lines[0].stops[0].x - 300.0).abs() < 1e-3, "U+2028 line 0 stop[0] overflowed: {:?}", ls.lines[0].stops);
    assert!((ls.lines[1].stops.last().unwrap().x - 300.0).abs() < 1e-3);

    // 6. LTR control: trailing spaces stay right-hanging with x_origin == 0.0 and width == body_w.
    let ltr = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan { text: "abcd   ", face: mono_face, size_px: 16.0, axes: &[], features: &[], bold: false, italic: false }],
            wrap_width: Some(200.0),
            max_lines: None,
            base_dir: None,
        })
        .unwrap();
    assert_eq!(ltr.lines[0].x_origin, 0.0);
    assert!((ltr.lines[0].width - body_w).abs() < 1e-3);
    assert_eq!(ltr.lines[0].stops[0].x, 0.0);
    assert!((ltr.lines[0].stops.last().unwrap().x - (body_w + space_w)).abs() < 1e-3);
}

#[test]
fn uax9_class_b_separators_fs_gs_rs_split_hard_paragraphs() {
    let mut m = HbGpuMeasure::new();
    let mono = m.register_face(&font_bytes("UbuntuSansMono.ttf"), 0).unwrap();

    for sep in ['\x1c', '\x1d', '\x1e'] {
        let ltr_then_rtl = format!("hello{sep}\u{5e9}\u{5dc}\u{5d5}\u{5dd}");
        let res1 = m
            .shape_paragraph(&ShapeParagraph {
                spans: &[RichSpan { text: &ltr_then_rtl, face: mono, size_px: 16.0, axes: &[], features: &[], bold: false, italic: false }],
                wrap_width: Some(200.0),
                max_lines: None,
                base_dir: None,
            })
            .unwrap();
        assert_eq!(res1.lines.len(), 2, "sep {sep:?} must split hard paragraph");
        assert_eq!(res1.lines[0].base_dir, TextDir::Ltr);
        assert_eq!(res1.lines[1].base_dir, TextDir::Rtl);
        assert_eq!(res1.lines[0].source, (0, 6));
        assert!(res1.lines[0].stops.iter().any(|s| s.byte == 5));
        assert!(res1.lines[0].stops.iter().all(|s| s.byte < res1.lines[0].source.1));

        let rtl_then_ltr = format!("\u{5e9}\u{5dc}\u{5d5}\u{5dd}{sep}hello");
        let res2 = m
            .shape_paragraph(&ShapeParagraph {
                spans: &[RichSpan { text: &rtl_then_ltr, face: mono, size_px: 16.0, axes: &[], features: &[], bold: false, italic: false }],
                wrap_width: Some(200.0),
                max_lines: None,
                base_dir: None,
            })
            .unwrap();
        assert_eq!(res2.lines.len(), 2, "sep {sep:?} must split hard paragraph");
        assert_eq!(res2.lines[0].base_dir, TextDir::Rtl);
        assert_eq!(res2.lines[1].base_dir, TextDir::Ltr);
        assert_eq!(res2.lines[1].x_origin, 0.0);
        assert_eq!(res2.lines[0].stops.last().unwrap().byte, 8);
    }
}

#[test]
fn non_breaking_spaces_are_not_treated_as_hanging_whitespace() {
    let ttf = build_test_ttf(
        800,
        -200,
        0,
        &[
            ('a' as u32, 1000),
            (0x00A0, 1000), // NBSP
            (0x2007, 1000), // FIGURE SPACE
            (0x202F, 1000), // NARROW NBSP
        ],
    );
    let mut m = HbGpuMeasure::new();
    let face = m.register_face(&ttf, 0).unwrap();

    for nbsp in ["\u{00A0}", "\u{2007}", "\u{202F}"] {
        let text = format!("aa{nbsp}");
        // At size_px=10.0, each glyph is 10px wide (30px total). Must wrap at 25.0 instead of hanging!
        let wrapped = m
            .shape_paragraph(&ShapeParagraph {
                spans: &[RichSpan { text: &text, face, size_px: 10.0, axes: &[], features: &[], bold: false, italic: false }],
                wrap_width: Some(25.0),
                max_lines: None,
                base_dir: None,
            })
            .unwrap();
        assert_eq!(wrapped.lines.len(), 2, "{nbsp:?} must wrap at 25.0");
        assert!((wrapped.lines[0].width - 20.0).abs() < 1e-3);
        assert!((wrapped.lines[1].width - 10.0).abs() < 1e-3);

        let unwrapped = m
            .shape_paragraph(&ShapeParagraph {
                spans: &[RichSpan { text: &text, face, size_px: 10.0, axes: &[], features: &[], bold: false, italic: false }],
                wrap_width: None,
                max_lines: None,
                base_dir: None,
            })
            .unwrap();
        assert_eq!(unwrapped.lines.len(), 1);
        assert!((unwrapped.lines[0].width - 30.0).abs() < 1e-3, "{nbsp:?} must count toward line.width");
    }
}

#[test]
fn feature_slicing_produces_real_liga_and_kern_deltas() {
    let mut m = HbGpuMeasure::new();
    let var = m.register_face(&font_bytes("UbuntuSans[wdth,wght].ttf"), 0).unwrap();

    // LIGA on "fi \u{5e9} fi": first "fi" (0..2) liga=0, second "fi" (5..u32::MAX) liga=1.
    // Verifies overlapping features take effect, disjoint ranges are ignored, and u32::MAX survives slicing.
    let liga_text = "fi \u{5e9} fi";
    let liga_off = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan {
                text: liga_text,
                face: var,
                size_px: 16.0,
                axes: &[],
                features: &[FontFeature { tag: FontTag::LIGA, value: 0, start: 0, end: u32::MAX }],
                bold: false,
                italic: false,
            }],
            wrap_width: None,
            max_lines: None,
            base_dir: None,
        })
        .unwrap();
    let liga_sliced = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan {
                text: liga_text,
                face: var,
                size_px: 16.0,
                axes: &[],
                features: &[
                    FontFeature { tag: FontTag::LIGA, value: 0, start: 0, end: 2 },
                    FontFeature { tag: FontTag::LIGA, value: 1, start: 5, end: u32::MAX },
                ],
                bold: false,
                italic: false,
            }],
            wrap_width: None,
            max_lines: None,
            base_dir: None,
        })
        .unwrap();
    let runs_off = &liga_off.lines[0].runs;
    let runs_sliced = &liga_sliced.lines[0].runs;
    // First sub-run ("fi ") has liga=0 in both -> 3 glyphs ('f', 'i', ' ').
    assert_eq!(runs_off[0].glyphs.len(), 3);
    assert_eq!(runs_sliced[0].glyphs.len(), 3);
    assert_eq!(
        runs_off[0].glyphs.iter().map(|g| g.glyph_id).collect::<Vec<_>>(),
        runs_sliced[0].glyphs.iter().map(|g| g.glyph_id).collect::<Vec<_>>()
    );
    // Last sub-run ("fi") has liga=0 in off (2 glyphs) vs liga=1 via u32::MAX in sliced (1 ligature glyph).
    let last_off = runs_off.last().unwrap();
    let last_sliced = runs_sliced.last().unwrap();
    assert_eq!(last_off.glyphs.len(), 2, "liga=0 must keep 'f' and 'i' separate");
    assert_eq!(last_sliced.glyphs.len(), 1, "liga=1 with u32::MAX end must ligate 'fi'");
    assert_ne!(last_sliced.glyphs[0].glyph_id, last_off.glyphs[0].glyph_id);

    // KERN on "AV \u{5e9} AV": kern=0 vs kern=1 sliced only onto the first "AV" (0..2).
    let kern_text = "AV \u{5e9} AV";
    let kern_off = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan {
                text: kern_text,
                face: var,
                size_px: 32.0,
                axes: &[],
                features: &[FontFeature { tag: FontTag::KERN, value: 0, start: 0, end: u32::MAX }],
                bold: false,
                italic: false,
            }],
            wrap_width: None,
            max_lines: None,
            base_dir: None,
        })
        .unwrap();
    let kern_sliced = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan {
                text: kern_text,
                face: var,
                size_px: 32.0,
                axes: &[],
                features: &[
                    FontFeature { tag: FontTag::KERN, value: 1, start: 0, end: 2 },
                    FontFeature { tag: FontTag::KERN, value: 0, start: 5, end: u32::MAX },
                ],
                bold: false,
                italic: false,
            }],
            wrap_width: None,
            max_lines: None,
            base_dir: None,
        })
        .unwrap();
    let first_off_adv = kern_off.lines[0].runs[0].advance;
    let first_kern_adv = kern_sliced.lines[0].runs[0].advance;
    assert!(
        first_kern_adv < first_off_adv - 0.5,
        "kern=1 on 'AV' must reduce advance: kern_on={first_kern_adv} vs kern_off={first_off_adv}"
    );
    let last_off_adv = kern_off.lines[0].runs.last().unwrap().advance;
    let last_kern_adv = kern_sliced.lines[0].runs.last().unwrap().advance;
    assert!(
        (last_off_adv - last_kern_adv).abs() < 1e-4,
        "disjoint kern=1 (0..2) must not bleed into trailing 'AV': {last_off_adv} vs {last_kern_adv}"
    );
}

#[test]
fn leading_u3001_before_hiragana_keeps_single_script_run() {
    let ttf = build_test_ttf(
        800,
        -200,
        0,
        &[
            (' ' as u32, 400),
            ('h' as u32, 500),
            ('e' as u32, 500),
            ('l' as u32, 500),
            ('o' as u32, 500),
            (0x3001, 1000),
            (0x3042, 1000),
        ],
    );
    let mut m = HbGpuMeasure::new();
    let face = m.register_face(&ttf, 0).unwrap();

    for single in ["\u{3001}\u{3042}", " \u{3001}\u{3042}", "\u{3042}\u{3001}"] {
        let shaped = m
            .shape_paragraph(&ShapeParagraph {
                spans: &[RichSpan { text: single, face, size_px: 16.0, axes: &[], features: &[], bold: false, italic: false }],
                wrap_width: None,
                max_lines: None,
                base_dir: None,
            })
            .unwrap();
        assert_eq!(shaped.lines.len(), 1);
        assert_eq!(
            shaped.lines[0].runs.len(),
            1,
            "{single:?} must unify into a single script run: {:?}",
            shaped.lines[0].runs
        );
        assert_eq!(shaped.lines[0].runs[0].source, (0, single.len() as u32));
    }

    // Mid-paragraph U+3001 before Hiragana switches once into Hiragana (2 runs, not 3).
    let mixed = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan { text: "hello\u{3001}\u{3042}", face, size_px: 16.0, axes: &[], features: &[], bold: false, italic: false }],
            wrap_width: None,
            max_lines: None,
            base_dir: None,
        })
        .unwrap();
    assert_eq!(mixed.lines[0].runs.len(), 2);
    assert_eq!(mixed.lines[0].runs[0].source, (0, 5));
    assert_eq!(mixed.lines[0].runs[1].source, (5, 11));
}

#[test]
fn merge_axes_preserves_base_and_set_theme_records_validation_errors_with_fallback() {
    let base = [
        FontAxis { tag: FontTag::WGHT, value: 700.0 },
        FontAxis { tag: FontTag::WDTH, value: 100.0 },
        FontAxis { tag: FontTag::SLNT, value: 0.0 },
    ];
    let overrides = [FontAxis { tag: FontTag::SLNT, value: -10.0 }];
    let merged = merge_axes(&base, &overrides).unwrap();
    assert!(merged.contains(&FontAxis { tag: FontTag::WGHT, value: 700.0 }));
    assert!(merged.contains(&FontAxis { tag: FontTag::WDTH, value: 100.0 }));
    assert!(merged.contains(&FontAxis { tag: FontTag::SLNT, value: -10.0 }));
    assert_eq!(
        merge_axes(&base, &[FontAxis { tag: FontTag::SLNT, value: f32::NAN }]),
        Err(FontError::InvalidAxis)
    );

    let var = font_bytes("UbuntuSans[wdth,wght].ttf");
    let mut m = HbGpuMeasure::new();
    let light = m.register_font(var.clone(), 200.0, 100.0, 0.0).unwrap();
    let heavy_reg = m.register_font(var, 800.0, 100.0, 0.0).unwrap();

    // Overriding WGHT via TextStyle on a light registered font matches the heavy registered font,
    // while overriding SLNT on a wght=700 font preserves wght=700 across shaping & line_height.
    let mut theme = Theme::std();
    theme.text.insert(
        "light_base".into(),
        TextStyle {
            color: rgba_u8(255, 255, 255, 255 ),
            font: Some(light),
            size: 16.0,
            axes: vec![],
            features: vec![],
            palette: None,
            shadow: None,
            underline: false,
            bold: false,
            italic: false,
        },
    );
    theme.text.insert(
        "light_plus_slnt".into(),
        TextStyle {
            color: rgba_u8(255, 255, 255, 255 ),
            font: Some(heavy_reg),
            size: 16.0,
            axes: vec![FontAxis { tag: FontTag::SLNT, value: -8.0 }],
            features: vec![],
            palette: None,
            shadow: None,
            underline: false,
            bold: false,
            italic: false,
        },
    );
    theme.text.insert(
        "heavy_direct".into(),
        TextStyle {
            color: rgba_u8(255, 255, 255, 255 ),
            font: Some(heavy_reg),
            size: 16.0,
            axes: vec![],
            features: vec![],
            palette: None,
            shadow: None,
            underline: false,
            bold: false,
            italic: false,
        },
    );
    m.set_theme(&theme);
    assert!(m.theme_errors().is_empty());

    let node = nid("n");
    let sample = "MMMMMM wwwwww";
    let w_light = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Text(sample.into()), style_token: "light_base", wrap: false, max_lines: None, ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    ).0;
    let w_heavy_slnt = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Text(sample.into()), style_token: "light_plus_slnt", wrap: false, max_lines: None, ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    ).0;
    let w_heavy_direct = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Text(sample.into()), style_token: "heavy_direct", wrap: false, max_lines: None, ellipsis: false, axes: &[], features: &[], spans: std::borrow::Cow::Borrowed(&[]) },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    ).0;
    assert!(w_heavy_slnt > w_light, "overriding SLNT must preserve registered wght=800 ({w_heavy_slnt} vs {w_light})");
    assert!((w_heavy_slnt - w_heavy_direct).abs() < 1e-3);

    // Invalid axis and feature range record errors in theme_errors and fall back so text still shapes.
    let mut bad_theme = Theme::std();
    bad_theme.text.insert(
        "bad_axis".into(),
        TextStyle {
            color: rgba_u8(255, 255, 255, 255 ),
            font: Some(light),
            size: 16.0,
            axes: vec![FontAxis { tag: FontTag::WGHT, value: f32::NAN }],
            features: vec![],
            palette: None,
            shadow: None,
            underline: false,
            bold: false,
            italic: false,
        },
    );
    bad_theme.text.insert(
        "bad_feat".into(),
        TextStyle {
            color: rgba_u8(255, 255, 255, 255 ),
            font: Some(light),
            size: 16.0,
            axes: vec![],
            features: vec![FontFeature { tag: FontTag::LIGA, value: 1, start: 5, end: 2 }],
            palette: None,
            shadow: None,
            underline: false,
            bold: false,
            italic: false,
        },
    );
    m.set_theme(&bad_theme);
    assert_eq!(
        m.theme_errors(),
        &[
            ("bad_axis".to_string(), FontError::InvalidAxis),
            ("bad_feat".to_string(), FontError::InvalidFeature),
        ]
    );

    let laid_axis = m.text(&TextRequest { node: &node, text: "Hello", style_token: "bad_axis", wrap: false, max_lines: None, ellipsis: false, geometry: false, axes: &[], features: &[], spans: &[] }, 200.0);
    let laid_feat = m.text(&TextRequest { node: &node, text: "Hello", style_token: "bad_feat", wrap: false, max_lines: None, ellipsis: false, geometry: false, axes: &[], features: &[], spans: &[] }, 200.0);
    assert!(!laid_axis.lines.is_empty());
    assert!(!laid_feat.lines.is_empty());

    // Subsequent clean set_theme clears theme_errors.
    m.set_theme(&theme);
    assert!(m.theme_errors().is_empty());
}

#[test]
fn v2_surface_e2e_gpu_frame_compile_and_two_step_node_axis_feature_overrides() {
    use thing_core::bind::Binder;
    use thing_core::port::Ledger;

    let mut m = HbGpuMeasure::new();
    let regular = m
        .register_font(font_bytes("UbuntuSans[wdth,wght].ttf"), 400.0, 100.0, 0.0)
        .expect("UbuntuSans");
    let mut theme = Theme::std();
    if let Some(style) = theme.text.get_mut("title") {
        style.font = Some(regular);
        style.axes = vec![FontAxis { tag: FontTag::WGHT, value: 700.0 }];
        style.palette = Some(5);
    }
    if let Some(style) = theme.text.get_mut("body") {
        style.font = Some(regular);
        style.axes = vec![FontAxis { tag: FontTag::WGHT, value: 700.0 }];
        style.features = vec![FontFeature { tag: FontTag::LIGA, value: 1, start: 0, end: u32::MAX }];
    }
    m.set_theme(&theme);

    // 1. Two-step merge_axes fallback: invalid node_axes (e.g. NaN) preserves style_axes,
    //    and invalid node_features (start > end) are filtered out while valid ones apply.
    let node = nid("n");
    let valid_style = m.text(
        &TextRequest {
            node: &node,
            text: "Hello",
            style_token: "body",
            wrap: false,
            max_lines: None,
            ellipsis: false, geometry: false,
            axes: &[],
            features: &[],
            spans: &[],
        },
        200.0,
    );
    let bad_node_axes = [FontAxis { tag: FontTag::WGHT, value: f32::NAN }];
    let bad_feat_only = [FontFeature { tag: FontTag::SMCP, value: 1, start: 5, end: 2 }];
    let fallback_preserving_style = m.text(
        &TextRequest {
            node: &node,
            text: "Hello",
            style_token: "body",
            wrap: false,
            max_lines: None,
            ellipsis: false, geometry: false,
            axes: &bad_node_axes,
            features: &bad_feat_only,
            spans: &[],
        },
        200.0,
    );
    let Run::Glyphs { glyphs: g_base, .. } = &valid_style.lines[0].runs[0];
    let Run::Glyphs { glyphs: g_fb, .. } = &fallback_preserving_style.lines[0].runs[0];
    assert_eq!(g_base.len(), g_fb.len());
    for (a, b) in g_base.iter().zip(g_fb.iter()) {
        assert_eq!(a.id, b.id, "invalid node_feature (start > end) must be filtered out");
        assert!((a.x - b.x).abs() < 1e-3, "invalid node_axes must preserve style_axes");
    }

    let good_feat = [FontFeature { tag: FontTag::SMCP, value: 1, start: 0, end: 5 }];
    let with_smcp = m.text(
        &TextRequest {
            node: &node,
            text: "Hello",
            style_token: "body",
            wrap: false,
            max_lines: None,
            ellipsis: false, geometry: false,
            axes: &[],
            features: &good_feat,
            spans: &[],
        },
        200.0,
    );
    let Run::Glyphs { glyphs: g_smcp, .. } = &with_smcp.lines[0].runs[0];
    assert_ne!(g_smcp.iter().map(|g| g.id).collect::<Vec<_>>(), g_base.iter().map(|g| g.id).collect::<Vec<_>>());

    // 2. End-to-end Thing 3 Gauge surface: encode -> decode -> resolve -> bind -> layout -> render -> validate -> GpuFrameCompiler::compile.
    let card_grad = FillPaint::Gradient(Gradient {
        gradient_kind: GradientKind::Linear(LinearGradient {
            start_x: fin(0.0),
            start_y: fin(0.0),
            end_x: fin(1.0),
            end_y: fin(1.0),
            units: None,
        }),
        stops: vec![
            GradientStop {
                offset: fin(0.0),
                color: ColorVal::Token(ThemeToken { name: "thing.surface".into() }),
            },
            GradientStop {
                offset: fin(1.0),
                color: ColorVal::Token(ThemeToken { name: "thing.control.fill".into() }),
            },
        ],
    });
    let built: ProviderSurface = Ui::surface("aetheria.hud", "gauge", 1, "Gauge")
        .root(
            Ui::col()
                .padding(8.0)
                .gap_xy(0.0, 4.0)
                .bg(card_grad)
                .border(1.5, token("thing.control.border"))
                .radius((12.0, 4.0, 12.0, 4.0))
                .shadow(0.0, 4.0, 8.0, token("thing.scrim"))
                .child(
                    Ui::path(48.0, 48.0)
                        .arc(24.0, 24.0, 18.0, -std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2, 4.0)
                        .fill(token("thing.control.accent")),
                )
                .child(
                    Ui::path(24.0, 24.0)
                        .move_to(2.0, 20.0)
                        .quad_to(12.0, 2.0, 22.0, 20.0)
                        .line_to(2.0, 20.0)
                        .close()
                        .cache_key(0x1234_5678_9abc_def0)
                        .fill(token("thing.control.text")),
                )
                .child(
                    Ui::text("Gauge75%")
                        .style_token("title")
                        .wrap(false)
                        .max_lines(1)
                        .axis("wght", 500.0)
                        .feature("liga", 1, 0, None)
                        .palette(0),
                ),
        )
        .into_provider_surface();
    let (_key, payload) = thing_contract::wire::encode_surface(built.document()).unwrap();
    let decoded: SurfaceDocument = thing_contract::authoring::__cultcache::decode_payload(&payload).unwrap();
    let mut state = MemState::new();
    let resolution = resolve(&decoded, &state, &Limits::default());
    assert!(resolution.diagnostics.is_empty(), "{:?}", resolution.diagnostics);
    let resolved = resolution.tree.expect("resolved");
    let mut binder = Binder::new(Limits::default());
    let mut ledger = Ledger::default();
    let applied = binder.bind(resolved, &mut state, &mut ledger);
    assert!(applied.diagnostics.is_empty(), "{:?}", applied.diagnostics);
    let bound = binder.tree(&decoded.record_key()).unwrap();
    let frame = LayoutFrame { viewport: (320.0, 240.0), scale: 2.0 };
    let laid = layout(bound, &frame, &mut m).expect("layout");
    let rendered = render(
        bound,
        &laid,
        &RenderInput {
            scale: 2.0,
            viewport: (320.0, 240.0),
            scroll: &ScrollOffsets::default(),
            theme: &theme,
            session: Session::EMPTY,
        },
        &mut m,
    );
    assert_eq!(validate(&rendered.ir), Ok(()));

    // Verify ui.text_rich node_axes (wght=500.0) overrode style_axes (wght=700.0) and
    // node_palette (Some(0)) overrode style.palette (Some(5)) in RenderIr and shaping!
    let (ir_axes, ir_palette, ir_glyphs) = rendered
        .ir
        .ops
        .iter()
        .find_map(|op| match op {
            RenderOp::Text {
                run: TextRunRef::Glyphs { axes, palette, glyphs, .. },
                ..
            } => Some((
                rendered.ir.axes(*axes).unwrap().to_vec(),
                *palette,
                rendered.ir.glyphs(*glyphs).unwrap().to_vec(),
            )),
            _ => None,
        })
        .expect("RenderOp::Text for Gauge75%");
    assert_eq!(ir_axes, vec![FontAxis { tag: FontTag::WGHT, value: 500.0 }]);
    assert_eq!(ir_palette, Some(0));

    let shaped_500 = m.text(
        &TextRequest {
            node: &node,
            text: "Gauge75%",
            style_token: "title",
            wrap: false,
            max_lines: Some(1),
            ellipsis: false, geometry: false,
            axes: &[FontAxis { tag: FontTag::WGHT, value: 500.0 }],
            features: &[],
            spans: &[],
        },
        200.0,
    );
    let shaped_700 = m.text(
        &TextRequest {
            node: &node,
            text: "Gauge75%",
            style_token: "title",
            wrap: false,
            max_lines: Some(1),
            ellipsis: false, geometry: false,
            axes: &[],
            features: &[],
            spans: &[],
        },
        200.0,
    );
    let Run::Glyphs { glyphs: g500, .. } = &shaped_500.lines[0].runs[0];
    let Run::Glyphs { glyphs: g700, .. } = &shaped_700.lines[0].runs[0];
    assert_eq!(ir_glyphs, *g500, "rendered glyphs must be shaped at node wght=500.0");
    assert!(
        g500.iter().zip(g700.iter()).any(|(a, b)| (a.x - b.x).abs() > 1e-2),
        "wght=500.0 vs wght=700.0 must differ in shaped positions"
    );

    let mut atlas = HbGpuAtlas::new(AtlasConfig {
        total_texels: 262_144,
        persistent_texels: 196_608,
        reset_watermark_texels: 163_840,
        layout: AtlasLayout::Linear,
        texel_format: AtlasTexelFormat::Rgba32I,
    })
    .unwrap();
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut compiler = GpuFrameCompiler::new();
    let compiled = compiler.compile(&rendered.ir, &mut m, &mut enc, &mut atlas, 1, 0).expect("compile");
    assert!(!compiled.frame.batches.is_empty());
    // palette: Some(0) from ui.text_rich routes the non-space glyphs of "Gauge75%" through HbGpuPaint.
    let paint_glyph_count: u32 = compiled
        .frame
        .batches
        .iter()
        .filter(|b| b.kind == GpuBatchKind::HbGpuPaint)
        .map(|b| b.count)
        .sum();
    assert_eq!(paint_glyph_count, ir_glyphs.len() as u32);

    // Verify decoded document label round-trips cleanly.
    assert_eq!(decoded.label.as_str(), "gauge");
}

#[test]
fn multi_font_fallback_preserves_distinct_font_ids_axes_and_compiles_to_gpu() {
    let primary_ttf = build_test_ttf(800, -200, 0, &[('a' as u32, 500), (' ' as u32, 300)]);
    let fb1_ttf = build_test_ttf(900, -250, 50, &[('b' as u32, 600)]);
    let fb2_ttf = build_test_ttf(1000, -300, 50, &[('c' as u32, 700)]);

    let mut m = HbGpuMeasure::new();
    let (primary_face, primary_fid) = m.register_face_font(&primary_ttf, 0).unwrap();
    let fb1_face = m.register_face(&fb1_ttf, 0).unwrap();
    let fb2_face = m.register_face(&fb2_ttf, 0).unwrap();

    let mut chain = FontFallbackChain::new();
    chain.push_inheriting(fb1_face);
    chain
        .push_pinned(fb2_face, &[FontAxis { tag: FontTag::WGHT, value: 400.0 }])
        .unwrap();
    m.set_fallback_chain(chain);

    let mut theme = Theme::std();
    theme.text.get_mut("body").unwrap().font = Some(primary_fid);
    theme.text.get_mut("body").unwrap().axes = vec![FontAxis { tag: FontTag::WGHT, value: 700.0 }];
    m.set_theme(&theme);

    let node = nid("fallback-text");
    let layout_res = m.text(
        &TextRequest {
            node: &node,
            text: "a b c",
            style_token: "body",
            wrap: false,
            max_lines: None,
            ellipsis: false, geometry: true,
            axes: &[FontAxis { tag: FontTag::WGHT, value: 700.0 }],
            features: &[],
            spans: &[],
        },
        500.0,
    );
    assert_eq!(layout_res.lines.len(), 1);
    let runs = &layout_res.lines[0].runs;
    // "a " (primary), "b" (fb1), " " (primary), "c" (fb2) -> 4 runs (>= 3).
    assert!(runs.len() >= 3, "expected >= 3 runs, got {:?}", runs);

    let mut seen_faces = Vec::new();
    let mut all_glyph_xs = Vec::new();
    for run in runs {
        let Run::Glyphs { font, axes, glyphs, .. } = run;
        for g in glyphs {
            all_glyph_xs.push(g.x);
        }
        let (face, _) = m.font_face(*font).expect("every run FontId must be interned");
        seen_faces.push((face, *font, axes.clone()));
    }
    for w in all_glyph_xs.windows(2) {
        assert!(w[1] > w[0], "glyph.x must strictly increase across runs: {all_glyph_xs:?}");
    }
    let fb1_entry = seen_faces.iter().find(|(f, _, _)| *f == fb1_face).expect("fb1 run");
    let fb2_entry = seen_faces.iter().find(|(f, _, _)| *f == fb2_face).expect("fb2 run");
    assert_ne!(fb1_entry.1, primary_fid);
    assert_ne!(fb2_entry.1, primary_fid);
    assert_ne!(fb1_entry.1, fb2_entry.1);
    assert_eq!(
        fb1_entry.2,
        Some(vec![FontAxis { tag: FontTag::WGHT, value: 700.0 }])
    );
    assert_eq!(
        fb2_entry.2,
        Some(vec![FontAxis { tag: FontTag::WGHT, value: 400.0 }])
    );
    let fb1_fid = fb1_entry.1;
    let fb2_fid = fb2_entry.1;

    // Render full document through core render() -> RenderIr and verify RenderOp::Text axes!
    let built: ProviderSurface = Ui::surface("aetheria.hud", "fallback", 1, "Fallback")
        .root(
            Ui::text("a b c")
                .style_token("body")
                .axis("wght", 700.0),
        )
        .into_provider_surface();
    let (_key, payload) = thing_contract::wire::encode_surface(built.document()).unwrap();
    let decoded: SurfaceDocument =
        thing_contract::authoring::__cultcache::decode_payload(&payload).unwrap();
    let mut state = MemState::new();
    let resolution = resolve(&decoded, &state, &Limits::default());
    assert!(resolution.diagnostics.is_empty(), "{:?}", resolution.diagnostics);
    let resolved = resolution.tree.expect("resolved");
    let mut binder = Binder::new(Limits::default());
    let mut ledger = Ledger::default();
    let applied = binder.bind(resolved, &mut state, &mut ledger);
    assert!(applied.diagnostics.is_empty(), "{:?}", applied.diagnostics);
    let bound = binder.tree(&decoded.record_key()).unwrap();
    let frame = LayoutFrame {
        viewport: (400.0, 200.0),
        scale: 1.0,
    };
    let laid = layout(bound, &frame, &mut m).expect("layout");
    let rendered = render(
        bound,
        &laid,
        &RenderInput {
            scale: 1.0,
            viewport: (400.0, 200.0),
            scroll: &ScrollOffsets::default(),
            theme: &theme,
            session: Session::EMPTY,
        },
        &mut m,
    );
    validate(&rendered.ir).unwrap();

    let text_ops: Vec<(FontId, Vec<FontAxis>, usize)> = rendered
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::Text {
                run: TextRunRef::Glyphs { font, glyphs, axes, .. },
                ..
            } => Some((
                *font,
                rendered.ir.axes(*axes).unwrap().to_vec(),
                rendered.ir.glyphs(*glyphs).unwrap().len(),
            )),
            _ => None,
        })
        .collect();
    assert!(text_ops.len() >= 3, "expected >= 3 RenderOp::Text ops: {text_ops:?}");

    let fb2_op = text_ops
        .iter()
        .find(|(f, _, _)| *f == fb2_fid)
        .expect("fb2 RenderOp::Text");
    assert_eq!(
        fb2_op.1,
        vec![FontAxis { tag: FontTag::WGHT, value: 400.0 }],
        "fb2 pinned wght=400.0 must NOT be overwritten by primary wght=700.0"
    );
    let fb1_op = text_ops
        .iter()
        .find(|(f, _, _)| *f == fb1_fid)
        .expect("fb1 RenderOp::Text");
    assert_eq!(
        fb1_op.1,
        vec![FontAxis { tag: FontTag::WGHT, value: 700.0 }]
    );
    let primary_op = text_ops
        .iter()
        .find(|(f, _, _)| *f == primary_fid)
        .expect("primary RenderOp::Text");
    assert_eq!(primary_op.0, primary_fid);
    assert_eq!(m.font_face(primary_op.0).unwrap().0, primary_face);
    assert_eq!(
        primary_op.1,
        vec![FontAxis { tag: FontTag::WGHT, value: 700.0 }]
    );

    let mut atlas = HbGpuAtlas::new(AtlasConfig {
        total_texels: 262_144,
        persistent_texels: 196_608,
        reset_watermark_texels: 163_840,
        layout: AtlasLayout::Linear,
        texel_format: AtlasTexelFormat::Rgba32I,
    })
    .unwrap();
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut compiler = GpuFrameCompiler::new();
    let compiled = compiler
        .compile(&rendered.ir, &mut m, &mut enc, &mut atlas, 1, 0)
        .expect("compile multi-font fallback IR");
    let total_draw_glyphs: u32 = compiled
        .frame
        .batches
        .iter()
        .filter(|b| b.kind == GpuBatchKind::HbGpuDraw)
        .map(|b| b.count)
        .sum();
    // 'a', 'b', 'c' all have real box contours (spaces have empty outlines) -> 3 real atlas blobs.
    assert_eq!(total_draw_glyphs, 3);
    assert!(!compiled.atlas_delta.chunks.is_empty());
    assert!(!compiled.atlas_delta.staging_bytes.is_empty());
}

#[test]
fn variable_axis_sweeps_over_fallback_text_keep_font_count_bounded() {
    let primary_ttf = build_test_ttf(800, -200, 0, &[('a' as u32, 500), (' ' as u32, 300)]);
    let fb1_ttf = build_test_ttf(900, -250, 50, &[('b' as u32, 600)]);
    let fb2_ttf = build_test_ttf(1000, -300, 50, &[('c' as u32, 700)]);

    let mut m = HbGpuMeasure::new();
    let (_, primary_fid) = m.register_face_font(&primary_ttf, 0).unwrap();
    let fb1_face = m.register_face(&fb1_ttf, 0).unwrap();
    let fb2_face = m.register_face(&fb2_ttf, 0).unwrap();

    let mut chain = FontFallbackChain::new();
    chain.push_inheriting(fb1_face);
    chain
        .push_pinned(fb2_face, &[FontAxis { tag: FontTag::WGHT, value: 400.0 }])
        .unwrap();
    m.set_fallback_chain(chain);

    let mut theme = Theme::std();
    theme.text.get_mut("body").unwrap().font = Some(primary_fid);
    m.set_theme(&theme);

    let node = nid("sweep");
    // measure() across animated variable axes must NOT intern fallback FontIds.
    for wght in (100..=800).step_by(50) {
        let axes = [FontAxis { tag: FontTag::WGHT, value: wght as f32 }];
        let _ = m.measure(
            &Leaf::Text {
                node: &node,
                content: &Bound::Text("a b c".into()),
                style_token: "body",
                wrap: false,
                max_lines: None,
                ellipsis: false, axes: &axes,
                features: &[],
                spans: std::borrow::Cow::Borrowed(&[]),
            },
            Constraint {
                known: [None, None],
                available: [Avail::MaxContent, Avail::MaxContent],
            },
        );
        assert_eq!(m.font_count(), 1);
    }

    // text() across animated variable axes interns each fallback face at most once (<= 2 * |faces|).
    let mut initial_count = None;
    for wght in (100..=800).step_by(25) {
        let axes = [FontAxis { tag: FontTag::WGHT, value: wght as f32 }];
        let laid = m.text(
            &TextRequest {
                node: &node,
                text: "a b c",
                style_token: "body",
                wrap: false,
                max_lines: None,
                ellipsis: false, geometry: false,
                axes: &axes,
                features: &[],
                spans: &[],
            },
            500.0,
        );
        assert!(laid.lines[0].runs.len() >= 3);
        let count = m.font_count();
        assert!(count <= 2 * 3, "font_count {count} exceeded 2 * |faces|");
        match initial_count {
            None => initial_count = Some(count),
            Some(c) => assert_eq!(count, c, "font_count must stay constant under axis sweeps"),
        }
    }
    assert_eq!(initial_count, Some(3));
}

#[test]
fn non_variable_fallback_axes_empty_not_clobbered_in_text_and_text_input() {
    use thing_core::render::IrSpan;

    let primary_ttf = build_test_ttf(800, -200, 0, &[('a' as u32, 500), (' ' as u32, 300)]);
    let fb_ttf = build_test_ttf(900, -250, 50, &[('b' as u32, 600)]);

    let mut m = HbGpuMeasure::new();
    let (_, primary_fid) = m.register_face_font(&primary_ttf, 0).unwrap();
    let fb_face = m.register_face(&fb_ttf, 0).unwrap();

    let mut chain = FontFallbackChain::new();
    chain.push_pinned(fb_face, &[]).unwrap();
    m.set_fallback_chain(chain);

    let mut theme = Theme::std();
    let primary_axes = vec![FontAxis { tag: FontTag::WGHT, value: 700.0 }];
    theme.text.get_mut("body").unwrap().font = Some(primary_fid);
    theme.text.get_mut("body").unwrap().axes = primary_axes.clone();
    theme.text.get_mut("thing.text").unwrap().font = Some(primary_fid);
    theme.text.get_mut("thing.text").unwrap().axes = primary_axes.clone();
    m.set_theme(&theme);

    let node_id = nid("ti");
    let laid_text = m.text(
        &TextRequest {
            node: &node_id,
            text: "a b",
            style_token: "thing.text",
            wrap: false,
            max_lines: Some(1),
            ellipsis: false, geometry: true,
            axes: &[],
            features: &[],
            spans: &[],
        },
        400.0,
    );
    let runs = &laid_text.lines[0].runs;
    assert_eq!(runs.len(), 2);
    let Run::Glyphs { font: r0_font, axes: r0_axes, glyphs: r0_glyphs, .. } = &runs[0];
    let Run::Glyphs { font: r1_font, axes: r1_axes, glyphs: r1_glyphs, .. } = &runs[1];
    assert_eq!(*r0_font, primary_fid);
    assert_eq!(*r0_axes, None);
    assert_ne!(*r1_font, primary_fid);
    assert_eq!(*r1_axes, Some(Vec::new()));
    let fb_fid = *r1_font;
    assert!(r1_glyphs[0].x > r0_glyphs.last().unwrap().x);

    // Verify leaf.rs `text_input` path preserves `axes == IrSpan::EMPTY` for non-variable fallback.
    let doc = SurfaceDocument {
        provider_id: String::from("aetheria.hud"),
        label: seg("ti-fb"),
        version: ver(1),
        title: "TextInput Fallback".into(),
        root: boxed(
            "root",
            vec![Node::TextInput(TextInputNode {
                common: common("input"),
                multiline: false,
                input_kind: InputKind::Text,
                placeholder: lit_text(""),
                initial: lit_text("a b"),
                submit: command("go"),
                on_change: None,
                enabled: None,
                read_only: None,
                max_length: None,
            })],
        ),
        commands: vec![CommandDecl {
            id: String::from("go"),
            payload_schema: String::from("gamecult.thing.test.go.v1"),
            captures: vec![nid("input")],
            confirm: None,
        }],
        shortcuts: vec![],
    styles: None,
    };
    let (_key, payload) = thing_contract::wire::encode_surface(&doc).unwrap();
    let decoded: SurfaceDocument =
        thing_contract::authoring::__cultcache::decode_payload(&payload).unwrap();
    let mut state = MemState::new();
    let resolved = resolve(&decoded, &state, &Limits::default()).tree.unwrap();
    let mut binder = Binder::new(Limits::default());
    let mut ledger = Ledger::default();
    let _ = binder.bind(resolved, &mut state, &mut ledger);
    let bound = binder.tree(&decoded.record_key()).unwrap();
    let laid = layout(
        bound,
        &LayoutFrame { viewport: (400.0, 200.0), scale: 1.0 },
        &mut m,
    )
    .unwrap();
    let rendered = render(
        bound,
        &laid,
        &RenderInput {
            scale: 1.0,
            viewport: (400.0, 200.0),
            scroll: &ScrollOffsets::default(),
            theme: &theme,
            session: Session::EMPTY,
        },
        &mut m,
    );
    validate(&rendered.ir).unwrap();

    let text_ops: Vec<(FontId, IrSpan<FontAxis>, Vec<FontAxis>)> = rendered
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::Text {
                run: TextRunRef::Glyphs { font, axes, .. },
                ..
            } => Some((*font, *axes, rendered.ir.axes(*axes).unwrap().to_vec())),
            _ => None,
        })
        .collect();
    assert_eq!(text_ops.len(), 2);
    assert_eq!(text_ops[0].0, primary_fid);
    assert_eq!(text_ops[0].2, primary_axes);
    assert_eq!(text_ops[1].0, fb_fid);
    assert_eq!(text_ops[1].1, IrSpan::EMPTY);
    assert!(text_ops[1].2.is_empty());
}
