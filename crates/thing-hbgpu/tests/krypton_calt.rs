use thing_hbgpu::{
    FontAxis, FontFeature, FontTag, HbFontStore, HbGpuEncoder, ShapedGlyph, TextDir,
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
    assert!(metrics.cap_height > 0);
    assert!(metrics.x_height > 0);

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
}
