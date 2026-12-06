//! PixelMeasure: deterministic font registration, variation axes, glyph coordinate parity,
//! measure/text agreement, 9b-2a stops invariants over f12, and Core::set_theme round-trip.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::thread;

use thing_contract::{
    AssetEntry, Node, NodeId, ProviderId, RecordKey, Rgba, SurfaceDocument, TextSource,
};
use thing_core::bind::Bound;
use thing_core::layout::{
    Avail, CellStyle, Constraint, FontId, Leaf, Measure, Metrics, Run, Stop, TextRequest,
};
use thing_core::render::RenderCommand;
use thing_core::text::{FontError, PixelMeasure};
use thing_core::theme::{TextStyle, Theme};
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_testkit::build::{boxed, count, seg, text as text_node, ver};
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
            assert!(s.x.is_finite(), "non-finite stop x in {text:?}");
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

    // Paragraph ends before newline kept on line.
    let para = m.text(&TextRequest { node: &node, text: "a\nb", style_token: "body", wrap: true, max_lines: None, geometry: true }, 200.0);
    assert_eq!(para.lines.len(), 2);
    assert_eq!(para.lines[0].stops.iter().map(|s| s.byte).collect::<Vec<_>>(), vec![0, 1]);
    assert_eq!(para.lines[1].stops.iter().map(|s| s.byte).collect::<Vec<_>>(), vec![2, 3]);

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
