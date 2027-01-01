use thing_hbgpu::{
    FontAxis, FontFeature, FontTag, HbFontStore, HbGpuEncoder, HbGpuMeasure, RichSpan,
    ShapeParagraph, ShapedGlyph, TextDir,
};

#[test]
#[ignore = "requires THING_KRYPTON_TTF"]
fn krypton_calt_texture_healing_and_ligatures() {
    let path = std::env::var("THING_KRYPTON_TTF")
        .expect("THING_KRYPTON_TTF must be set when running ignored krypton_calt test");
    let bytes = std::fs::read(&path)
        .unwrap_or_else(|e| panic!("failed to read THING_KRYPTON_TTF='{path}': {e}"));

    let mut store = HbFontStore::new();
    let face = store
        .register_face(&bytes, 0)
        .expect("register Monaspace Krypton");

    let metrics = store.font_metrics(face, &[]).expect("krypton metrics");
    assert!(metrics.upem > 0);
    assert!(metrics.cap_height > 0.0);
    assert!(metrics.x_height > 0.0);

    let sample = "-> !== === ilil mm";
    let axes = [FontAxis {
        tag: FontTag::WGHT,
        value: 500.0,
    }];

    let mut glyphs_on: Vec<ShapedGlyph> = Vec::new();
    store
        .shape_utf8(
            face,
            &axes,
            sample,
            TextDir::Ltr,
            FontTag(*b"Latn"),
            &[FontFeature {
                tag: FontTag::CALT,
                value: 1,
                start: 0,
                end: u32::MAX,
            }],
            &mut glyphs_on,
        )
        .expect("shape calt=1");

    let mut glyphs_off: Vec<ShapedGlyph> = Vec::new();
    store
        .shape_utf8(
            face,
            &axes,
            sample,
            TextDir::Ltr,
            FontTag(*b"Latn"),
            &[FontFeature {
                tag: FontTag::CALT,
                value: 0,
                start: 0,
                end: u32::MAX,
            }],
            &mut glyphs_off,
        )
        .expect("shape calt=0");

    assert_eq!(glyphs_on.len(), glyphs_off.len());
    assert_ne!(
        glyphs_on, glyphs_off,
        "GSUB calt=1 vs calt=0 must alter glyph IDs or positions in Monaspace Krypton"
    );

    let mut enc = HbGpuEncoder::new().expect("encoder");
    let mut rgba16i = Vec::new();
    let ext = store
        .encode_glyph(&mut enc, face, glyphs_on[0].glyph_id, &axes, &mut rgba16i)
        .expect("encode krypton glyph");
    assert!(!rgba16i.is_empty());
    assert_eq!(ext.upem, metrics.upem);

    // Also verify HbGpuMeasure::shape_paragraph feature slicing with CALT across sub-runs.
    let mut measure = HbGpuMeasure::new();
    let m_face = measure.register_face(&bytes, 0).expect("register krypton in HbGpuMeasure");
    let calt_text = "a -> !== === ilil mm \u{5e9} a -> !== === ilil mm";
    let calt_off = measure
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan {
                text: calt_text,
                face: m_face,
                size_px: 16.0,
                axes: &axes,
                features: &[FontFeature { tag: FontTag::CALT, value: 0, start: 0, end: u32::MAX }],
                bold: false,
                italic: false,
            }],
            wrap_width: None,
            max_lines: None,
            base_dir: None,
        })
        .expect("shape_paragraph calt=0");
    let calt_sliced = measure
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan {
                text: calt_text,
                face: m_face,
                size_px: 16.0,
                axes: &axes,
                features: &[
                    FontFeature { tag: FontTag::CALT, value: 0, start: 0, end: 20 },
                    FontFeature { tag: FontTag::CALT, value: 1, start: 24, end: u32::MAX },
                ],
                bold: false,
                italic: false,
            }],
            wrap_width: None,
            max_lines: None,
            base_dir: None,
        })
        .expect("shape_paragraph calt sliced");
    assert!(calt_sliced.lines[0].runs.len() >= 3);
    let sig = |r: &thing_hbgpu::ShapedRun| -> Vec<(u32, u32, u32)> {
        r.glyphs
            .iter()
            .map(|g| (g.glyph_id, ((g.x - r.x_offset) * 100.0).round() as u32, (g.advance * 100.0).round() as u32))
            .collect()
    };
    assert_eq!(
        sig(&calt_off.lines[0].runs[0]),
        sig(&calt_sliced.lines[0].runs[0]),
        "calt=0 (0..20) must keep first run unhealed"
    );
    assert_ne!(
        sig(calt_off.lines[0].runs.last().unwrap()),
        sig(calt_sliced.lines[0].runs.last().unwrap()),
        "calt=1 (24..u32::MAX) must alter trailing run glyph IDs or positions"
    );
}
