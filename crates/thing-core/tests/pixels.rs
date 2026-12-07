//! PixelMeasure: deterministic font registration, variation axes, glyph coordinate parity,
//! measure/text agreement, 9b-2a stops invariants over f12, and Core::set_theme round-trip.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::thread;

use thing_contract::{
    AssetEntry, Border, BoxNode, BoxStyle, ButtonNode, ColorRef, CommandDecl, CommandId,
    Dimension, Direction, InputKind, ItemAlign, LiteralOptions, Node, NodeId, OptionList,
    ProviderId, RecordKey, Rgba, Role, SchemaId, SelectNode, SelectOption, SurfaceDocument,
    TextInputNode, TextNode, TextSource,
};
use thing_core::bind::{Binder, Bound};
use thing_core::layout::{
    layout, Avail, CellStyle, Constraint, FontId, LayoutFrame, Leaf, Measure, Metrics, Run, Stop,
    TextLayout, TextRequest,
};
use thing_core::port::{Address, Ledger, StateValue};
use thing_core::render::RenderCommand;
use thing_core::resolve::{resolve, Limits};
use thing_core::text::{FontError, PixelMeasure};
use thing_core::theme::{TextStyle, Theme};
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_testkit::build::{
    boxed, command, common, count, edges, lit_bool, lit_text, nid, path, plain_paint, px,
    record_bind, seg, style, text as text_node, ver,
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

fn measure_with_ubuntu() -> (PixelMeasure, FontId, FontId) {
    let mut m = PixelMeasure::new();
    let mono = m.register_font(font_bytes("UbuntuSansMono.ttf"), 400.0, 100.0, 0.0).unwrap();
    let var = m.register_font(font_bytes("UbuntuSans[wdth,wght].ttf"), 400.0, 100.0, 0.0).unwrap();
    (m, mono, var)
}

#[test]
fn deterministic_font_registration_and_validation() {
    let mono = font_bytes("UbuntuSansMono.ttf");
    let var = font_bytes("UbuntuSans[wdth,wght].ttf");

    let mut m = PixelMeasure::default();
    assert_eq!(m.register_font(vec![], 400.0, 100.0, 0.0), Err(FontError::InvalidFont));
    assert_eq!(m.register_font(b"not a valid font".to_vec(), 400.0, 100.0, 0.0), Err(FontError::InvalidFont));
    assert_eq!(m.register_font(mono.clone(), f32::NAN, 100.0, 0.0), Err(FontError::InvalidAxis));
    assert_eq!(m.register_font(mono.clone(), 400.0, f32::INFINITY, 0.0), Err(FontError::InvalidAxis));
    assert_eq!(m.register_font(mono.clone(), 400.0, 100.0, f32::NEG_INFINITY), Err(FontError::InvalidAxis));
    assert!(!FontError::InvalidFont.to_string().is_empty());
    assert!(!FontError::InvalidAxis.to_string().is_empty());

    let id0 = m.register_font(mono.clone(), 400.0, 100.0, 0.0).unwrap();
    let id1 = m.register_font(var.clone(), 200.0, 100.0, 0.0).unwrap();
    let id2 = m.register_font(var.clone(), 800.0, 100.0, 0.0).unwrap();
    let id3 = m.register_font(var.clone(), 400.0, 100.0, -12.0).unwrap();
    assert_eq!(id0, FontId(0));
    assert_eq!(id1, FontId(1));
    assert_eq!(id2, FontId(2));
    assert_eq!(id3, FontId(3));

    // Exact (bytes, wght, wdth, slnt) deduplicates; -0.0 equals 0.0.
    assert_eq!(m.register_font(mono.clone(), 400.0, 100.0, -0.0).unwrap(), FontId(0));
    assert_eq!(m.register_font(var.clone(), 200.0, 100.0, 0.0).unwrap(), FontId(1));
    assert_eq!(m.register_font(var.clone(), 400.0, 100.0, -12.0).unwrap(), FontId(3));

    // Multi-thread determinism: separate PixelMeasure instances get identical sequential FontIds.
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let mono = mono.clone();
            let var = var.clone();
            thread::spawn(move || {
                let mut pm = PixelMeasure::new();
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
    let mut m = PixelMeasure::new();
    let light = m.register_font(var.clone(), 200.0, 100.0, 0.0).unwrap();
    let heavy = m.register_font(var.clone(), 800.0, 100.0, 0.0).unwrap();
    let condensed = m.register_font(var.clone(), 400.0, 75.0, 0.0).unwrap();
    let slanted = m.register_font(var, 400.0, 100.0, -12.0).unwrap();

    let mut theme = Theme::std();
    theme.text.get_mut("body").unwrap().font = Some(light);
    theme.text.insert(
        "heavy".to_string(),
        TextStyle { color: Rgba { r: 255, g: 255, b: 255, a: 255 }, font: Some(heavy), size: 16.0, cells: CellStyle::default() },
    );
    theme.text.insert(
        "condensed".to_string(),
        TextStyle { color: Rgba { r: 255, g: 255, b: 255, a: 255 }, font: Some(condensed), size: 16.0, cells: CellStyle::default() },
    );
    theme.text.insert(
        "slanted".to_string(),
        TextStyle { color: Rgba { r: 255, g: 255, b: 255, a: 255 }, font: Some(slanted), size: 16.0, cells: CellStyle::default() },
    );
    m.set_theme(&theme);

    let node = NodeId::new("n");
    let sample = "MMMMMM wwwwww";
    let w_light = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Text(sample.into()), style_token: "body", wrap: false, max_lines: None },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    ).0;
    let w_heavy = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Text(sample.into()), style_token: "heavy", wrap: false, max_lines: None },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    ).0;
    let w_condensed = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Text(sample.into()), style_token: "condensed", wrap: false, max_lines: None },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    ).0;

    assert_ne!(w_light, w_heavy, "wght=200 vs wght=800 must differ: light={w_light} heavy={w_heavy}");
    assert!(w_condensed < w_light, "wdth=75 ({w_condensed}) should be narrower than wdth=100 ({w_light})");

    let laid_heavy = m.text(
        &TextRequest { node: &node, text: sample, style_token: "heavy", wrap: false, max_lines: None, geometry: false },
        500.0,
    );
    let Run::Glyphs { font, size, glyphs } = &laid_heavy.lines[0].run else { panic!("expected glyphs") };
    assert_eq!(*font, heavy);
    assert_eq!(*size, 16.0);
    assert!(!glyphs.is_empty());

    let laid_slanted = m.text(
        &TextRequest { node: &node, text: sample, style_token: "slanted", wrap: false, max_lines: None, geometry: false },
        500.0,
    );
    let Run::Glyphs { font: sf, glyphs: sg, .. } = &laid_slanted.lines[0].run else { panic!("expected glyphs") };
    assert_eq!(*sf, slanted);
    assert!(!sg.is_empty());
}

#[test]
fn glyph_coordinate_parity_and_bidi_merge() {
    let (mut m, mono, _) = measure_with_ubuntu();
    let node = NodeId::new("n");

    let laid = m.text(
        &TextRequest { node: &node, text: "AB\nCD", style_token: "body", wrap: false, max_lines: None, geometry: false },
        400.0,
    );
    assert_eq!(laid.lines.len(), 2);
    assert_eq!(laid.lines[0].y, 0.0);
    assert!(laid.lines[0].height > 0.0);
    assert!(laid.lines[1].y > 0.0);
    assert!((laid.lines[1].y - laid.lines[0].height).abs() < 1e-4);

    for (idx, line) in laid.lines.iter().enumerate() {
        let Run::Glyphs { font, size, glyphs } = &line.run else { panic!("expected glyphs") };
        assert_eq!(*font, mono);
        assert_eq!(*size, 16.0);
        assert_eq!(glyphs.len(), 2, "line {idx} glyphs");
        assert!(glyphs[0].id != 0 && glyphs[0].id != 'A' as u32 && glyphs[0].id != 'C' as u32, "expected real OpenType glyph id, got {}", glyphs[0].id);
        assert!(glyphs[0].x < glyphs[1].x, "glyph x must advance");
        assert!(glyphs[0].y > 0.0 && glyphs[0].y < line.height, "glyph y={} must be baseline relative to line top-left (height={})", glyphs[0].y, line.height);
    }
    // Line 1 glyphs have baseline-relative-to-line-top-left y, NOT cumulative layout y.
    let Run::Glyphs { glyphs: g0, .. } = &laid.lines[0].run else { panic!() };
    let Run::Glyphs { glyphs: g1, .. } = &laid.lines[1].run else { panic!() };
    assert!((g0[0].y - g1[0].y).abs() < 1e-4, "line 0 y={} vs line 1 y={}", g0[0].y, g1[0].y);

    // Mixed bidi runs on one line stay one TextLine with one merged Run::Glyphs.
    let bidi = m.text(
        &TextRequest { node: &node, text: "Hello \u{5e9}\u{5dc}\u{5d5}\u{5dd} end", style_token: "body", wrap: false, max_lines: None, geometry: true },
        600.0,
    );
    assert_eq!(bidi.lines.len(), 1);
    let Run::Glyphs { font, glyphs, .. } = &bidi.lines[0].run else { panic!() };
    assert_eq!(*font, mono);
    assert!(glyphs.len() >= 10);
}

#[test]
fn measure_agrees_with_text_and_controls() {
    let (mut m, _, _) = measure_with_ubuntu();
    let node = NodeId::new("n");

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
                        &Leaf::Text { node: &node, content: &Bound::Text(text.into()), style_token: "body", wrap, max_lines },
                        Constraint { known: [None, None], available: [Avail::Definite(width), Avail::MaxContent] },
                    );
                    let laid = m.text(
                        &TextRequest { node: &node, text, style_token: "body", wrap, max_lines, geometry: false },
                        width,
                    );
                    let max_line_w = laid
                        .lines
                        .iter()
                        .map(|l| {
                            let slice = text[l.source.0 as usize..l.source.1 as usize].trim_end_matches(|c: char| c.is_whitespace());
                            m.measure(
                                &Leaf::Text { node: &node, content: &Bound::Text(slice.into()), style_token: "body", wrap: false, max_lines: None },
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
                    &Leaf::Text { node: &node, content: &Bound::Text(text.into()), style_token: "body", wrap, max_lines },
                    Constraint { known: [None, None], available: [Avail::MinContent, Avail::MaxContent] },
                );
                let max_m = m.measure(
                    &Leaf::Text { node: &node, content: &Bound::Text(text.into()), style_token: "body", wrap, max_lines },
                    Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
                );
                assert!(min_m.0 <= max_m.0 + 1e-4, "{text:?}: min={} max={}", min_m.0, max_m.0);
                if max_lines.is_none() {
                    let laid_max = m.text(
                        &TextRequest { node: &node, text, style_token: "body", wrap, max_lines, geometry: false },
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

    let line_h = m.text(&TextRequest { node: &node, text: "A", style_token: "thing.text", wrap: false, max_lines: Some(1), geometry: false }, 200.0).lines[0].height;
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
            &Leaf::Text { node: &node, content: &Bound::Text("hello".into()), style_token: "body", wrap: true, max_lines: Some(0) },
            Constraint { known: [None, None], available: [Avail::Definite(100.0), Avail::MaxContent] },
        ),
        (0.0, 0.0)
    );
    let absent_w = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Absent, style_token: "unknown.token", wrap: true, max_lines: None },
        Constraint { known: [None, None], available: [Avail::Definite(-10.0), Avail::MaxContent] },
    );
    assert_eq!(absent_w.0, 0.0);
    assert!(absent_w.1 > 0.0);

    let min_capped = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Text("hi supercalifragilistic".into()), style_token: "body", wrap: true, max_lines: Some(1) },
        Constraint { known: [None, None], available: [Avail::MinContent, Avail::MaxContent] },
    );
    let word_w = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Text("supercalifragilistic".into()), style_token: "body", wrap: false, max_lines: None },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    );
    assert!((min_capped.0 - word_w.0).abs() < 1e-3);

    let mut bad_theme = Theme::std();
    bad_theme.text.insert("zero".into(), TextStyle { color: Rgba { r: 0, g: 0, b: 0, a: 255 }, font: None, size: 0.0, cells: CellStyle::default() });
    bad_theme.text.insert("nan".into(), TextStyle { color: Rgba { r: 0, g: 0, b: 0, a: 255 }, font: None, size: f32::NAN, cells: CellStyle::default() });
    m.set_theme(&bad_theme);
    let laid_zero = m.text(&TextRequest { node: &node, text: "A", style_token: "zero", wrap: false, max_lines: None, geometry: false }, 100.0);
    let laid_nan = m.text(&TextRequest { node: &node, text: "A", style_token: "nan", wrap: false, max_lines: None, geometry: false }, 100.0);
    let Run::Glyphs { size: s0, .. } = laid_zero.lines[0].run else { panic!() };
    let Run::Glyphs { size: s1, .. } = laid_nan.lines[0].run else { panic!() };
    assert_eq!(s0, 16.0);
    assert_eq!(s1, 16.0);

    // Control heights at 28px exceed the 24/72 floors with rounding headroom and bounded formula.
    let mut big_theme = Theme::std();
    big_theme.text.get_mut("thing.text").unwrap().size = 28.0;
    m.set_theme(&big_theme);
    let big_lh = m.text(&TextRequest { node: &node, text: "A", style_token: "thing.text", wrap: false, max_lines: Some(1), geometry: false }, 200.0).lines[0].height;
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
        &Leaf::Text { node: &node, content: &Bound::Text(nan_sample.into()), style_token: "body", wrap: true, max_lines: None },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    );
    let nan_m = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Text(nan_sample.into()), style_token: "body", wrap: true, max_lines: None },
        Constraint { known: [None, None], available: [Avail::Definite(f32::NAN), Avail::MaxContent] },
    );
    let nan_laid = m.text(
        &TextRequest { node: &node, text: nan_sample, style_token: "body", wrap: true, max_lines: None, geometry: false },
        f32::NAN,
    );
    assert_eq!(nan_m, max_m);
    assert_eq!(nan_laid.lines.len(), 1);
}

fn check_stops_invariants(m: &mut PixelMeasure, text: &str, wrap: bool, max_lines: Option<u32>, width: f32) {
    let node = NodeId::new("n");
    let off = m.text(&TextRequest { node: &node, text, style_token: "body", wrap, max_lines, geometry: false }, width);
    let on = m.text(&TextRequest { node: &node, text, style_token: "body", wrap, max_lines, geometry: true }, width);
    assert_eq!(off.lines.len(), on.lines.len(), "{text:?} at {width}");

    let boundaries: BTreeSet<u32> = text
        .grapheme_indices(true)
        .map(|(i, _)| i as u32)
        .chain(std::iter::once(text.len() as u32))
        .collect();

    let mut prev_end = 0u32;
    let mut seen_stop_bytes = BTreeSet::new();
    for (idx, (lo, hi)) in off.lines.iter().zip(&on.lines).enumerate() {
        assert_eq!((lo.y, lo.height, &lo.run, lo.source), (hi.y, hi.height, &hi.run, hi.source));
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
    let node = NodeId::new("n");

    // Empty string: one line 0..0 with Stop { byte: 0, x: 0.0 }.
    let empty = m.text(&TextRequest { node: &node, text: "", style_token: "body", wrap: true, max_lines: None, geometry: true }, 200.0);
    assert_eq!(empty.lines.len(), 1);
    assert_eq!(empty.lines[0].source, (0, 0));
    assert_eq!(empty.lines[0].stops, [Stop { byte: 0, x: 0.0 }]);

    // Soft-wrap downstream affinity: trailing source.1 is on next line, not previous.
    let wrapped = m.text(&TextRequest { node: &node, text: "hello world", style_token: "body", wrap: true, max_lines: None, geometry: true }, 60.0);
    assert_eq!(wrapped.lines.len(), 2, "expected 2 wrapped lines: {:?}", wrapped.lines);
    assert_ne!(wrapped.lines[0].stops.last().map(|s| s.byte), Some(wrapped.lines[0].source.1));
    assert_eq!(wrapped.lines[1].stops.first().map(|s| s.byte), Some(wrapped.lines[1].source.0));
    assert_eq!(wrapped.lines[1].stops.last().map(|s| s.byte), Some(11));

    // Paragraph ends before newline kept on line; trailing newline keeps line 0 without duplicate stop 2.
    let para = m.text(&TextRequest { node: &node, text: "a\nb", style_token: "body", wrap: true, max_lines: None, geometry: true }, 200.0);
    assert_eq!(para.lines.len(), 2);
    assert_eq!(para.lines[0].stops.iter().map(|s| s.byte).collect::<Vec<_>>(), vec![0, 1]);
    assert_eq!(para.lines[1].stops.iter().map(|s| s.byte).collect::<Vec<_>>(), vec![2, 3]);
    assert!(para.lines[1].stops[1].x > 0.0, "non-empty LTR end_x must be > 0");

    let trailing_nl = m.text(&TextRequest { node: &node, text: "a\n", style_token: "body", wrap: true, max_lines: None, geometry: true }, 200.0);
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
                if let TextSource::Literal(lit) = &t.content {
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
    let mut m = PixelMeasure::new();
    let f0 = m.register_font(font_bytes("UbuntuSansMono.ttf"), 400.0, 100.0, 0.0).unwrap();
    let f1 = m.register_font(font_bytes("UbuntuSans[wdth,wght].ttf"), 700.0, 100.0, 0.0).unwrap();

    let mut core = Core::new(Config::new(Metrics::Pixels, "renderer.pixels"), Box::new(m));
    let doc = SurfaceDocument {
        provider_id: ProviderId::new("provider.pixels"),
        label: seg("main"),
        version: ver(1),
        title: "pixels".into(),
        root: boxed("root", vec![text_node("greeting", "Hello Pixels")]),
        commands: vec![],
    };
    let mut state = MemState::new();
    state.put(&doc.provider_id, &doc);
    core.show(doc.provider_id.clone(), RecordKey::new(doc.record_key()));

    let out1 = core.frame(
        FrameInput { now: Timestamp(0), viewport: (800.0, 600.0), scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut SeqIds::new() },
    );
    let text_cmds1: Vec<_> = out1
        .commands
        .iter()
        .filter_map(|c| match c {
            RenderCommand::Text { run: Run::Glyphs { font, size, glyphs }, color, .. } => Some((*font, *size, glyphs.len(), color.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(text_cmds1.len(), 1);
    assert_eq!(text_cmds1[0].0, f0);
    assert_eq!(text_cmds1[0].1, 16.0);
    assert!(text_cmds1[0].2 > 0);

    let mut theme = Theme::std();
    let custom_color = Rgba { r: 0x11, g: 0x22, b: 0x33, a: 0xff };
    theme.text.insert(
        "body".to_string(),
        TextStyle { color: custom_color.clone(), font: Some(f1), size: 22.0, cells: CellStyle::default() },
    );
    core.set_theme(theme);

    let out2 = core.frame(
        FrameInput { now: Timestamp(1), viewport: (800.0, 600.0), scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut SeqIds::new() },
    );
    let text_cmds2: Vec<_> = out2
        .commands
        .iter()
        .filter_map(|c| match c {
            RenderCommand::Text { run: Run::Glyphs { font, size, glyphs }, color, .. } => Some((*font, *size, glyphs.len(), color.clone())),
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
        provider_id: ProviderId::new("provider.pixels"),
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
                }),
                Node::TextInput(TextInputNode {
                    common: common("multi-in"),
                    multiline: true,
                    input_kind: InputKind::Text,
                    placeholder: lit_text("placeholder"),
                    initial: lit_text("L1\nL2\nL3"),
                    submit: command("go"),
                }),
                Node::Select(SelectNode {
                    common: common("pick"),
                    options: OptionList::Literal(LiteralOptions {
                        options: vec![SelectOption { value: "dark".into(), label: "Dark".into() }],
                    }),
                    value: record_bind(path(&["Theme"]), None),
                    on_change: command("go"),
                }),
            ],
        ),
        commands: vec![CommandDecl {
            id: CommandId::new("go"),
            payload_schema: SchemaId::new("gamecult.thing.test.go.v1"),
            captures: vec![nid("single-in"), nid("multi-in"), nid("pick")],
            confirm: None,
        }],
    };

    for (font_label, bytes) in [("mono", mono), ("var", var)] {
        for size in [16.0, 21.0, 22.0, 24.0, 25.0, 28.0] {
            for scale in [1.0, 1.25, 1.5, 2.0] {
                let mut m = PixelMeasure::new();
                let fid = m.register_font(bytes.clone(), 400.0, 100.0, 0.0).unwrap();
                let mut theme = Theme::std();
                theme.text.get_mut("body").unwrap().font = Some(fid);
                theme.text.get_mut("body").unwrap().size = size;
                theme.text.get_mut("thing.text").unwrap().font = Some(fid);
                theme.text.get_mut("thing.text").unwrap().size = size;

                let mut core = Core::new(Config::new(Metrics::Pixels, "renderer.pixels"), Box::new(m));
                core.set_theme(theme);
                let mut state = MemState::new();
                state.put(&doc.provider_id, &doc);
                state.put_value(
                    Address {
                        provider: ProviderId::new("provider.a"),
                        schema: SchemaId::new("gamecult.thing.test.v1"),
                        key: RecordKey::new("row-1"),
                    },
                    StateValue::Record(vec![("Theme".into(), StateValue::Text("dark".into()))]),
                );
                core.show(doc.provider_id.clone(), RecordKey::new(doc.record_key()));

                let out = core.frame(
                    FrameInput { now: Timestamp(0), viewport: (800.0, 600.0), scale, events: vec![] },
                    Ports { state: &mut state, ids: &mut SeqIds::new() },
                );
                assert!(out.diagnostics.is_empty(), "unexpected diagnostics: {:?}", out.diagnostics);
                let text_count = out.commands.iter().filter(|c| matches!(c, RenderCommand::Text { .. })).count();
                // 2 lines (Leaf::Text) + 1 (single TextInput) + 3 (multiline TextInput) + 1 (Select) = 7.
                assert_eq!(text_count, 7, "font={font_label} size={size} scale={scale} clipped text: {:?}", out.commands);

                if size >= 28.0 {
                    let stroke_heights: Vec<f32> = out
                        .commands
                        .iter()
                        .filter_map(|c| match c {
                            RenderCommand::StrokeRect { rect, .. } => Some(rect.h),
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
    let node = NodeId::new("n");

    // Pure RTL: logical byte 0 sits at right edge (line width), descending to byte 8 at x = 0.0.
    let rtl = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}";
    let rtl_w = m.measure(
        &Leaf::Text { node: &node, content: &Bound::Text(rtl.into()), style_token: "body", wrap: false, max_lines: None },
        Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] },
    ).0;
    let rtl_laid = m.text(
        &TextRequest { node: &node, text: rtl, style_token: "body", wrap: false, max_lines: None, geometry: true },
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
        &TextRequest { node: &node, text: mixed, style_token: "body", wrap: false, max_lines: None, geometry: true },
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
        &TextRequest { node: &node, text: tail_rtl, style_token: "body", wrap: false, max_lines: None, geometry: true },
        600.0,
    );
    let tail_x = |b: u32| tail_laid.lines[0].stops.iter().find(|s| s.byte == b).unwrap().x;
    assert!(tail_x(6) > tail_x(8) && tail_x(8) > tail_x(10) && tail_x(10) > tail_x(12));
    assert!(tail_x(14) < tail_x(12) && tail_x(14) > tail_x(5));
}

#[test]
fn unregistered_font_fallback_preserves_source_and_stops() {
    let node = NodeId::new("n");
    let mut empty_m = PixelMeasure::new();

    let (mut unknown_m, _, _) = measure_with_ubuntu();
    let mut bad_font_theme = Theme::std();
    bad_font_theme.text.get_mut("body").unwrap().font = Some(FontId(99));
    unknown_m.set_theme(&bad_font_theme);

    for m in [&mut empty_m, &mut unknown_m] {
        let meas_abc = m.measure(
            &Leaf::Text { node: &node, content: &Bound::Text("abc".into()), style_token: "body", wrap: true, max_lines: None },
            Constraint { known: [None, None], available: [Avail::Definite(200.0), Avail::MaxContent] },
        );
        assert_eq!(meas_abc, (0.0, 16.0));
        let laid_abc = m.text(
            &TextRequest { node: &node, text: "abc", style_token: "body", wrap: true, max_lines: None, geometry: true },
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
            &Leaf::Text { node: &node, content: &Bound::Text("a\nb".into()), style_token: "body", wrap: true, max_lines: None },
            Constraint { known: [None, None], available: [Avail::Definite(200.0), Avail::MaxContent] },
        );
        assert_eq!(meas_para, (0.0, 32.0));
        let laid_para = m.text(
            &TextRequest { node: &node, text: "a\nb", style_token: "body", wrap: true, max_lines: None, geometry: true },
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
            &TextRequest { node: &node, text: "a\r\n\nb", style_token: "body", wrap: true, max_lines: None, geometry: true },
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
            &TextRequest { node: &node, text: "", style_token: "body", wrap: true, max_lines: None, geometry: true },
            200.0,
        );
        assert_eq!(laid_empty.lines.len(), 1);
        assert_eq!(laid_empty.lines[0].source, (0, 0));
        assert_eq!(laid_empty.lines[0].stops, vec![Stop { byte: 0, x: 0.0 }]);

        let laid_cap0 = m.text(
            &TextRequest { node: &node, text: "abc", style_token: "body", wrap: true, max_lines: Some(0), geometry: true },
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
    content_box_style.size = thing_testkit::build::size2(Dimension::Content, Dimension::Content);
    content_box_style.align_items = ItemAlign::Start;
    content_box_style.padding = edges(px(0.0));
    let mut border_paint = plain_paint();
    border_paint.border = Some(Border {
        color: ColorRef::Rgba(Rgba { r: 255, g: 255, b: 255, a: 255 }),
        width: 1.0,
    });

    let doc = SurfaceDocument {
        provider_id: ProviderId::new("provider.pixels"),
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
                            })],
                            on_activate: command("go"),
                            enabled: lit_bool(true),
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
                            })],
                            on_activate: command("go"),
                            enabled: lit_bool(true),
                        }),
                    ],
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
                    })],
                }),
                Node::Text(TextNode {
                    common: common("text-max1"),
                    content: lit_text("Hello World"),
                    style_token: "body".into(),
                    wrap: true,
                    max_lines: Some(count(1)),
                    selectable: false,
                }),
                Node::TextInput(TextInputNode {
                    common: common("single-in"),
                    multiline: false,
                    input_kind: InputKind::Text,
                    placeholder: lit_text("placeholder"),
                    initial: lit_text("Single"),
                    submit: command("go"),
                }),
                Node::TextInput(TextInputNode {
                    common: common("multi-in"),
                    multiline: true,
                    input_kind: InputKind::Text,
                    placeholder: lit_text("placeholder"),
                    initial: lit_text("L1\nL2\nL3"),
                    submit: command("go"),
                }),
                Node::Select(SelectNode {
                    common: common("pick"),
                    options: OptionList::Literal(LiteralOptions {
                        options: vec![SelectOption { value: "dark".into(), label: "Dark".into() }],
                    }),
                    value: record_bind(path(&["Theme"]), None),
                    on_change: command("go"),
                }),
            ],
        }),
        commands: vec![CommandDecl {
            id: CommandId::new("go"),
            payload_schema: SchemaId::new("gamecult.thing.test.go.v1"),
            captures: vec![nid("single-in"), nid("multi-in"), nid("pick")],
            confirm: None,
        }],
    };

    for (fname, bytes) in &fonts {
        for size in 11..=33 {
            let size = size as f32;
            for scale in [0.5f32, 0.75, 1.0, 1.25, 1.333, 1.5, 1.75, 2.0] {
                let mut m = PixelMeasure::new();
                let fid = m.register_font(bytes.clone(), 400.0, 100.0, 0.0).unwrap();
                let mut theme = Theme::std();
                for token in ["body", "thing.text", "thing.text.placeholder"] {
                    let s = theme.text.get_mut(token).unwrap();
                    s.font = Some(fid);
                    s.size = size;
                }
                let mut core = Core::new(Config::new(Metrics::Pixels, "renderer.pixels"), Box::new(m));
                core.set_theme(theme);

                let mut state = MemState::new();
                state.put(&doc.provider_id, &doc);
                state.put_value(
                    Address {
                        provider: ProviderId::new("provider.a"),
                        schema: SchemaId::new("gamecult.thing.test.v1"),
                        key: RecordKey::new("row-1"),
                    },
                    StateValue::Record(vec![("Theme".into(), StateValue::Text("dark".into()))]),
                );
                core.show(doc.provider_id.clone(), RecordKey::new(doc.record_key()));

                let out = core.frame(
                    FrameInput { now: Timestamp(0), viewport: (800.0, 1200.0), scale, events: vec![] },
                    Ports { state: &mut state, ids: &mut SeqIds::new() },
                );
                assert!(out.diagnostics.is_empty(), "{fname} size={size} scale={scale} diag={:?}", out.diagnostics);

                // Expected Text commands:
                // 1 (btn-wrap) + 1 (btn-max1) + 1 (wrap-box) + 1 (text-max1)
                // + 1 (single-in) + 3 (multi-in) + 1 (pick) = 9
                let texts: Vec<_> = out
                    .commands
                    .iter()
                    .filter_map(|c| match c {
                        RenderCommand::Text { origin, run: Run::Glyphs { glyphs, .. }, .. } => {
                            Some((*origin, glyphs.len()))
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
                    .commands
                    .iter()
                    .filter_map(|c| match c {
                        RenderCommand::StrokeRect { rect, .. } => Some(*rect),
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
        provider_id: ProviderId::new("provider.pixels"),
        label: seg("frac"),
        version: ver(1),
        title: "frac".into(),
        root: Node::Box(BoxNode {
            common: common("root"),
            style: BoxStyle { align_items: ItemAlign::Start, ..style() },
            paint: plain_paint(),
            role: Role::Group,
            children: vec![text_node("lbl", "x")],
        }),
        commands: vec![],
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
            &LayoutFrame { viewport: (400.0, 400.0), scale, metrics: Metrics::Pixels },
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
    let node = NodeId::new("n");

    // "שלום\n": trailing empty RTL line keeps RTL start origin (not 0.0) under wrap=true and wrap=false.
    let rtl_nl = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}\n";
    for wrap in [true, false] {
        let laid = m.text(
            &TextRequest { node: &node, text: rtl_nl, style_token: "body", wrap, max_lines: None, geometry: true },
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
        &TextRequest { node: &node, text: rtl_blank, style_token: "body", wrap: true, max_lines: None, geometry: true },
        400.0,
    );
    assert_eq!(laid_blank.lines.len(), 3);
    assert_eq!(laid_blank.lines[1].stops, vec![Stop { byte: 9, x: 400.0 }]);
    assert!((laid_blank.lines[2].stops[0].x - 400.0).abs() < 1e-3);
    check_stops_invariants(&mut m, rtl_blank, true, None, 400.0);

    // LTR trailing newline: "hello\n" ends at x = 0.0 on line 1.
    let ltr_nl = "hello\n";
    let laid_ltr = m.text(
        &TextRequest { node: &node, text: ltr_nl, style_token: "body", wrap: true, max_lines: None, geometry: true },
        200.0,
    );
    assert_eq!(laid_ltr.lines.len(), 2);
    assert_eq!(laid_ltr.lines[1].source, (6, 6));
    assert_eq!(laid_ltr.lines[1].stops, vec![Stop { byte: 6, x: 0.0 }]);
    check_stops_invariants(&mut m, ltr_nl, true, None, 200.0);

    // "" and "\n": clusterless empty lines sit at x = 0.0.
    let laid_empty = m.text(
        &TextRequest { node: &node, text: "", style_token: "body", wrap: true, max_lines: None, geometry: true },
        200.0,
    );
    assert_eq!(laid_empty.lines.len(), 1);
    assert_eq!(laid_empty.lines[0].stops, vec![Stop { byte: 0, x: 0.0 }]);

    let laid_just_nl = m.text(
        &TextRequest { node: &node, text: "\n", style_token: "body", wrap: true, max_lines: None, geometry: true },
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
    let mut m = PixelMeasure::new();
    let fid = m.register_font(mont, 400.0, 100.0, 0.0).unwrap();

    let mut theme = Theme::std();
    theme.text.get_mut("thing.text").unwrap().font = Some(fid);
    theme.text.get_mut("thing.text").unwrap().size = 20.0;
    theme.text.get_mut("thing.text.placeholder").unwrap().font = Some(fid);
    theme.text.get_mut("thing.text.placeholder").unwrap().size = 24.0;

    let mut core = Core::new(Config::new(Metrics::Pixels, "renderer.pixels"), Box::new(m));
    core.set_theme(theme);

    let doc = SurfaceDocument {
        provider_id: ProviderId::new("provider.pixels"),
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
                }),
                Node::TextInput(TextInputNode {
                    common: common("multi-ph"),
                    multiline: true,
                    input_kind: InputKind::Text,
                    placeholder: lit_text("P1\nP2\nP3"),
                    initial: lit_text(""),
                    submit: command("go"),
                }),
            ],
        ),
        commands: vec![CommandDecl {
            id: CommandId::new("go"),
            payload_schema: SchemaId::new("gamecult.thing.test.go.v1"),
            captures: vec![nid("single-ph"), nid("multi-ph")],
            confirm: None,
        }],
    };

    let mut state = MemState::new();
    state.put(&doc.provider_id, &doc);
    core.show(doc.provider_id.clone(), RecordKey::new(doc.record_key()));

    let out = core.frame(
        FrameInput { now: Timestamp(0), viewport: (800.0, 600.0), scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut SeqIds::new() },
    );
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);

    let text_cmds: Vec<_> = out
        .commands
        .iter()
        .filter_map(|c| match c {
            RenderCommand::Text { run: Run::Glyphs { size, glyphs, .. }, .. } => Some((*size, glyphs.len())),
            _ => None,
        })
        .collect();
    // 1 single-line placeholder + 3 multiline placeholder lines = 4 Text commands, all at 24.0px.
    assert_eq!(text_cmds.len(), 4, "placeholder clipped: {:?}", out.commands);
    for (sz, count) in text_cmds {
        assert_eq!(sz, 24.0);
        assert!(count > 0);
    }

    let strokes: Vec<f32> = out
        .commands
        .iter()
        .filter_map(|c| match c {
            RenderCommand::StrokeRect { rect, .. } => Some(rect.h),
            _ => None,
        })
        .collect();
    assert_eq!(strokes.len(), 2);
    assert!(strokes[0] > 30.0, "single-line height {} ignored 24px placeholder", strokes[0]);
    assert!(strokes[1] > 80.0, "multiline height {} ignored 24px placeholder", strokes[1]);
}
