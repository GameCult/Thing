use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use thing_hbgpu::{
    harfbuzz_version, shader_source, EncodeError, FaceId, FontAxis, FontError, FontFeature,
    FontTag, HbFontStore, HbGpuEncoder, PathCmd, QuantizedAxes, ShaderKind, ShaderLang,
    ShaderStage, TextDir,
};

fn load_repo_font(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../Resources/Fonts")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

fn hash_of<T: Hash>(v: &T) -> u64 {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

#[test]
fn harfbuzz_version_is_15_2() {
    let ver = harfbuzz_version();
    assert!(
        ver.starts_with("15.2."),
        "expected HarfBuzz 15.2.x, got {ver:?}"
    );
}

#[test]
fn shader_sources_verbatim_all_langs_and_paint() {
    let langs = [ShaderLang::Glsl, ShaderLang::Hlsl, ShaderLang::Msl];

    for lang in langs {
        let frag_shared =
            shader_source(ShaderStage::Fragment, ShaderKind::Shared, lang).expect("frag shared");
        assert!(
            frag_shared.contains("#ifndef HB_GPU_NO_MSAA"),
            "{lang:?} fragment shared must contain #ifndef HB_GPU_NO_MSAA"
        );
        assert!(
            !frag_shared.starts_with("#define HB_GPU_NO_MSAA"),
            "{lang:?} fragment shared must be verbatim upstream without prepended define"
        );

        let vert_shared =
            shader_source(ShaderStage::Vertex, ShaderKind::Shared, lang).expect("vert shared");
        assert!(
            vert_shared.contains("hb_gpu_dilate"),
            "{lang:?} vertex shared must define hb_gpu_dilate"
        );

        let frag_draw =
            shader_source(ShaderStage::Fragment, ShaderKind::Draw, lang).expect("frag draw");
        assert!(
            frag_draw.contains("hb_gpu_draw"),
            "{lang:?} fragment draw must define hb_gpu_draw"
        );

        let vert_draw =
            shader_source(ShaderStage::Vertex, ShaderKind::Draw, lang).expect("vert draw");
        assert_eq!(vert_draw, "", "{lang:?} vertex draw should be empty string");

        let frag_paint =
            shader_source(ShaderStage::Fragment, ShaderKind::Paint, lang).expect("frag paint");
        assert!(
            frag_paint.contains("hb_gpu_paint") || frag_paint.contains("_hb_gpu_stop_color"),
            "{lang:?} fragment paint must contain paint shader helpers"
        );

        let vert_paint =
            shader_source(ShaderStage::Vertex, ShaderKind::Paint, lang).expect("vert paint");
        assert_eq!(
            vert_paint, "",
            "{lang:?} vertex paint should be empty string"
        );
    }
}

#[test]
fn quantized_axes_canonicalization_and_errors() {
    assert_eq!(
        QuantizedAxes::from_axes(&[FontAxis {
            tag: FontTag::WGHT,
            value: f32::NAN
        }]),
        Err(FontError::InvalidAxis)
    );
    assert_eq!(
        QuantizedAxes::from_axes(&[FontAxis {
            tag: FontTag::WGHT,
            value: f32::INFINITY
        }]),
        Err(FontError::InvalidAxis)
    );
    assert_eq!(
        QuantizedAxes::from_axes(&[FontAxis {
            tag: FontTag::WGHT,
            value: f32::NEG_INFINITY
        }]),
        Err(FontError::InvalidAxis)
    );
    assert_eq!(
        QuantizedAxes::from_axes(&[FontAxis {
            tag: FontTag::WGHT,
            value: 1e12
        }]),
        Err(FontError::InvalidAxis)
    );

    // -0.0 == 0.0
    let neg_zero = QuantizedAxes::from_axes(&[FontAxis {
        tag: FontTag::SLNT,
        value: -0.0,
    }])
    .unwrap();
    let pos_zero = QuantizedAxes::from_axes(&[FontAxis {
        tag: FontTag::SLNT,
        value: 0.0,
    }])
    .unwrap();
    assert_eq!(neg_zero, pos_zero);
    assert_eq!(hash_of(&neg_zero), hash_of(&pos_zero));
    assert_eq!(neg_zero.as_slice()[0].q_value, 0);

    // 1/16 step quantization
    let q_step = QuantizedAxes::from_axes(&[FontAxis {
        tag: FontTag::WGHT,
        value: 400.0 + 1.0 / 16.0,
    }])
    .unwrap();
    assert_eq!(q_step.as_slice()[0].q_value, 400 * 16 + 1);

    // Sorted ascending by tag + last-writer-wins deduplication
    let a = QuantizedAxes::from_axes(&[
        FontAxis {
            tag: FontTag::WGHT,
            value: 400.0,
        },
        FontAxis {
            tag: FontTag::WDTH,
            value: 100.0,
        },
        FontAxis {
            tag: FontTag::WGHT,
            value: 700.0,
        },
    ])
    .unwrap();
    assert_eq!(a.as_slice().len(), 2);
    assert_eq!(a.as_slice()[0].tag, FontTag::WDTH);
    assert_eq!(a.as_slice()[0].q_value, 100 * 16);
    assert_eq!(a.as_slice()[1].tag, FontTag::WGHT);
    assert_eq!(a.as_slice()[1].q_value, 700 * 16);

    let b = QuantizedAxes::from_axes(&[
        FontAxis {
            tag: FontTag::WGHT,
            value: 700.0,
        },
        FontAxis {
            tag: FontTag::WDTH,
            value: 100.0,
        },
        FontAxis {
            tag: FontTag::WGHT,
            value: 400.0,
        },
    ])
    .unwrap();
    assert_eq!(b.as_slice()[1].q_value, 400 * 16);
}

#[test]
fn font_store_face_once_metrics_shaping_live_reencode_and_paint() {
    let ubuntu_vf = load_repo_font("UbuntuSans[wdth,wght].ttf");
    let mut store = HbFontStore::new();

    assert_eq!(store.register_face(&[], 0), Err(FontError::InvalidFont));
    assert_eq!(
        store.register_face(b"not a valid font file", 0),
        Err(FontError::InvalidFont)
    );
    assert_eq!(
        store.register_face(&ubuntu_vf, 5),
        Err(FontError::InvalidFaceIndex)
    );
    assert_eq!(
        store.font_metrics(FaceId(99), &[]),
        Err(FontError::UnknownFace(FaceId(99)))
    );

    let face = store.register_face(&ubuntu_vf, 0).expect("register face");
    let face_again = store
        .register_face(&ubuntu_vf, 0)
        .expect("re-register same face");
    assert_eq!(face, face_again);

    let metrics = store.font_metrics(face, &[]).expect("metrics");
    assert!(metrics.upem > 0);
    assert!(metrics.ascender > 0.0);
    assert!(metrics.descender < 0.0);
    assert!(metrics.line_gap >= 0.0);
    assert!(metrics.cap_height > 0.0);
    assert!(metrics.x_height > 0.0);

    let mut shaped = Vec::new();
    store
        .shape_utf8(
            face,
            &[],
            "AVATAR",
            TextDir::Ltr,
            FontTag(*b"Latn"),
            &[FontFeature {
                tag: FontTag::KERN,
                value: 1,
                start: 0,
                end: u32::MAX,
            }],
            &mut shaped,
        )
        .expect("shape ltr");
    assert_eq!(shaped.len(), 6);
    assert!(shaped.iter().all(|g| g.x_adv > 0 && g.glyph_id != 0));

    let mut shaped_rtl = Vec::new();
    store
        .shape_utf8(
            face,
            &[],
            "ABC",
            TextDir::Rtl,
            FontTag(*b"Latn"),
            &[],
            &mut shaped_rtl,
        )
        .expect("shape rtl");
    assert_eq!(shaped_rtl.len(), 3);
    // RTL orders clusters reversed: 2, 1, 0
    assert_eq!(shaped_rtl[0].cluster, 2);
    assert_eq!(shaped_rtl[2].cluster, 0);

    // Live re-encode on same FaceId across axes
    let gid_a = shaped[0].glyph_id;
    let mut enc = HbGpuEncoder::new().expect("encoder");
    let mut light_buf = Vec::new();
    let mut bold_buf = Vec::new();

    let ext_light = store
        .encode_glyph(
            &mut enc,
            face,
            gid_a,
            &[FontAxis {
                tag: FontTag::WGHT,
                value: 300.0,
            }],
            &mut light_buf,
        )
        .expect("encode light");
    let ext_bold = store
        .encode_glyph(
            &mut enc,
            face,
            gid_a,
            &[FontAxis {
                tag: FontTag::WGHT,
                value: 800.0,
            }],
            &mut bold_buf,
        )
        .expect("encode bold");

    assert!(!light_buf.is_empty());
    assert!(!bold_buf.is_empty());
    assert_eq!(light_buf.len() % 4, 0);
    assert_eq!(bold_buf.len() % 4, 0);
    assert_ne!(light_buf, bold_buf);
    assert_eq!(ext_light.upem, metrics.upem);
    assert!(ext_bold.max_x > ext_bold.min_x);
    assert!(ext_bold.max_y > ext_bold.min_y);

    // Space glyph encodes to 0 texels
    let mut space_shaped = Vec::new();
    store
        .shape_utf8(
            face,
            &[],
            " ",
            TextDir::Ltr,
            FontTag(*b"Latn"),
            &[],
            &mut space_shaped,
        )
        .unwrap();
    let space_gid = space_shaped[0].glyph_id;
    let mut space_buf = vec![1, 2, 3, 4];
    store
        .encode_glyph(&mut enc, face, space_gid, &[], &mut space_buf)
        .expect("space draw");
    assert!(space_buf.is_empty());

    // Ruling 2B: hb_gpu_paint_t encode path
    let mut paint_buf = Vec::new();
    let paint_ext = store
        .encode_paint_glyph(&mut enc, face, gid_a, &[], 0, &mut paint_buf)
        .expect("encode paint glyph");
    assert!(!paint_buf.is_empty());
    assert_eq!(paint_buf.len() % 4, 0);
    // Paint header is 3 texels: texel 0 .r = num_ops >= 1, texel 2 .r = header_texels (3)
    assert!(paint_buf.len() >= 12);
    assert!(paint_buf[0] >= 1);
    assert_eq!(paint_buf[8], 3);
    assert_ne!(paint_buf, light_buf);
    assert!(paint_ext.max_x > paint_ext.min_x);

    // Space glyph under paint also produces 0 texels
    store
        .encode_paint_glyph(&mut enc, face, space_gid, &[], 0, &mut paint_buf)
        .expect("space paint");
    assert!(paint_buf.is_empty());
}

#[test]
fn path_encoding_scales_primitives_and_guardrails() {
    let mut enc = HbGpuEncoder::new().expect("encoder");
    let mut buf = Vec::new();

    assert_eq!(
        enc.encode_path(0, &[PathCmd::Close], &mut buf),
        Err(EncodeError::InvalidScale(0))
    );
    assert_eq!(
        enc.encode_path(32768, &[PathCmd::Close], &mut buf),
        Err(EncodeError::InvalidScale(32768))
    );
    assert_eq!(
        enc.encode_path(1000, &[], &mut buf),
        Err(EncodeError::InvalidPath)
    );

    // Valid extreme design_upem 1 and 32767
    enc.encode_path(
        1,
        &[PathCmd::Rect {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
            stroke_width: None,
        }],
        &mut buf,
    )
    .expect("upem=1");
    assert!(!buf.is_empty());

    enc.encode_path(
        32767,
        &[PathCmd::Rect {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            stroke_width: None,
        }],
        &mut buf,
    )
    .expect("upem=32767");
    assert!(!buf.is_empty());

    // Raw triangle + Line
    let tri_ext = enc
        .encode_path(
            1000,
            &[
                PathCmd::MoveTo { x: 0.0, y: 0.0 },
                PathCmd::LineTo { x: 200.0, y: 0.0 },
                PathCmd::LineTo { x: 100.0, y: 300.0 },
                PathCmd::Close,
            ],
            &mut buf,
        )
        .expect("triangle");
    assert_eq!(
        (tri_ext.min_x, tri_ext.min_y, tri_ext.max_x, tri_ext.max_y),
        (0, 0, 200, 300)
    );

    let line_butt = enc
        .encode_path(
            1000,
            &[PathCmd::Line {
                x0: 100.0,
                y0: 100.0,
                w0: 20.0,
                x1: 300.0,
                y1: 100.0,
                w1: 20.0,
                square_cap: false,
            }],
            &mut buf,
        )
        .expect("line butt");
    let line_sq = enc
        .encode_path(
            1000,
            &[PathCmd::Line {
                x0: 100.0,
                y0: 100.0,
                w0: 20.0,
                x1: 300.0,
                y1: 100.0,
                w1: 20.0,
                square_cap: true,
            }],
            &mut buf,
        )
        .expect("line square");
    assert!(line_sq.min_x < line_butt.min_x);
    assert!(line_sq.max_x > line_butt.max_x);

    // Invalid stroke widths on Rect / Circle / RoundedRect
    for bad_sw in [0.0, -2.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(
            enc.encode_path(
                1000,
                &[PathCmd::Rect {
                    x: 0.0,
                    y: 0.0,
                    w: 100.0,
                    h: 100.0,
                    stroke_width: Some(bad_sw),
                }],
                &mut buf,
            ),
            Err(EncodeError::InvalidPath)
        );
        assert_eq!(
            enc.encode_path(
                1000,
                &[PathCmd::Circle {
                    cx: 50.0,
                    cy: 50.0,
                    r: 40.0,
                    stroke_width: Some(bad_sw),
                }],
                &mut buf,
            ),
            Err(EncodeError::InvalidPath)
        );
        assert_eq!(
            enc.encode_path(
                1000,
                &[PathCmd::RoundedRect {
                    x: 0.0,
                    y: 0.0,
                    w: 100.0,
                    h: 100.0,
                    radii: [10.0; 4],
                    stroke_width: Some(bad_sw),
                }],
                &mut buf,
            ),
            Err(EncodeError::InvalidPath)
        );
    }

    // RoundedRect: Y-up y = min_y, CSS §5.5 clamp, centered stroke +/- sw/2, sw >= min(w,h) fallback
    let rr_fill = enc
        .encode_path(
            1000,
            &[PathCmd::RoundedRect {
                x: 100.0,
                y: 200.0,
                w: 400.0,
                h: 300.0,
                radii: [500.0, 500.0, 500.0, 500.0], // CSS §5.5 clamp must keep inside [100..500, 200..500]
                stroke_width: None,
            }],
            &mut buf,
        )
        .expect("rr filled");
    assert_eq!(
        (rr_fill.min_x, rr_fill.min_y, rr_fill.max_x, rr_fill.max_y),
        (100, 200, 500, 500)
    );

    let rr_stroke = enc
        .encode_path(
            1000,
            &[PathCmd::RoundedRect {
                x: 100.0,
                y: 200.0,
                w: 400.0,
                h: 300.0,
                radii: [40.0; 4],
                stroke_width: Some(40.0),
            }],
            &mut buf,
        )
        .expect("rr stroked");
    assert_eq!(
        (
            rr_stroke.min_x,
            rr_stroke.min_y,
            rr_stroke.max_x,
            rr_stroke.max_y
        ),
        (80, 180, 520, 520)
    );

    let rr_thick = enc
        .encode_path(
            1000,
            &[PathCmd::RoundedRect {
                x: 100.0,
                y: 200.0,
                w: 400.0,
                h: 300.0,
                radii: [40.0; 4],
                stroke_width: Some(300.0), // sw >= min(w, h): filled outer contour only
            }],
            &mut buf,
        )
        .expect("rr thick fallback");
    assert_eq!(
        (
            rr_thick.min_x,
            rr_thick.min_y,
            rr_thick.max_x,
            rr_thick.max_y
        ),
        (-50, 50, 650, 650)
    );

    // Arc: negative sweep CCW, |sweep| >= 2pi ring, r - sw/2 <= 0 sector, invalid <= 0 / non-finite
    let mut arc_pos = Vec::new();
    let mut arc_neg = Vec::new();
    let ext_pos = enc
        .encode_path(
            1000,
            &[PathCmd::Arc {
                cx: 0.0,
                cy: 0.0,
                radius: 200.0,
                start_rad: 0.0,
                end_rad: std::f32::consts::FRAC_PI_2,
                stroke_width: 40.0,
            }],
            &mut arc_pos,
        )
        .expect("arc pos");
    let ext_neg = enc
        .encode_path(
            1000,
            &[PathCmd::Arc {
                cx: 0.0,
                cy: 0.0,
                radius: 200.0,
                start_rad: std::f32::consts::FRAC_PI_2,
                end_rad: 0.0,
                stroke_width: 40.0,
            }],
            &mut arc_neg,
        )
        .expect("arc neg");
    assert!(!arc_pos.is_empty());
    assert_eq!(arc_pos, arc_neg);
    assert_eq!(ext_pos, ext_neg);

    let ring_ext = enc
        .encode_path(
            1000,
            &[PathCmd::Arc {
                cx: 0.0,
                cy: 0.0,
                radius: 200.0,
                start_rad: 0.0,
                end_rad: 7.0,
                stroke_width: 40.0,
            }],
            &mut buf,
        )
        .expect("arc full ring");
    assert!(ring_ext.min_x <= -215 && ring_ext.max_x >= 215);
    assert!(ring_ext.min_y <= -215 && ring_ext.max_y >= 215);

    let sector_ext = enc
        .encode_path(
            1000,
            &[PathCmd::Arc {
                cx: 0.0,
                cy: 0.0,
                radius: 50.0,
                start_rad: 0.0,
                end_rad: std::f32::consts::FRAC_PI_2,
                stroke_width: 120.0, // r - sw/2 = -10 <= 0 -> filled sector
            }],
            &mut buf,
        )
        .expect("arc sector");
    assert!(
        (-1..=0).contains(&sector_ext.min_x),
        "expected sector min_x near 0, got {}",
        sector_ext.min_x
    );
    assert!(
        (-1..=0).contains(&sector_ext.min_y),
        "expected sector min_y near 0, got {}",
        sector_ext.min_y
    );
    assert!(sector_ext.max_x >= 105 && sector_ext.max_y >= 105);

    for bad_arc in [
        PathCmd::Arc {
            cx: 0.0,
            cy: 0.0,
            radius: 0.0,
            start_rad: 0.0,
            end_rad: 1.0,
            stroke_width: 10.0,
        },
        PathCmd::Arc {
            cx: 0.0,
            cy: 0.0,
            radius: -10.0,
            start_rad: 0.0,
            end_rad: 1.0,
            stroke_width: 10.0,
        },
        PathCmd::Arc {
            cx: 0.0,
            cy: 0.0,
            radius: 100.0,
            start_rad: 0.0,
            end_rad: 1.0,
            stroke_width: 0.0,
        },
        PathCmd::Arc {
            cx: 0.0,
            cy: 0.0,
            radius: 100.0,
            start_rad: 0.0,
            end_rad: 1.0,
            stroke_width: -5.0,
        },
        PathCmd::Arc {
            cx: f32::NAN,
            cy: 0.0,
            radius: 100.0,
            start_rad: 0.0,
            end_rad: 1.0,
            stroke_width: 10.0,
        },
    ] {
        assert_eq!(
            enc.encode_path(1000, &[bad_arc], &mut buf),
            Err(EncodeError::InvalidPath)
        );
    }

    // Exceeding HB_GPU_UNITS_PER_EM=4 Q2 bound [-8192, +8191.75] within i16 fails cleanly as InvalidPath
    assert_eq!(
        enc.encode_path(
            1000,
            &[PathCmd::Rect {
                x: 0.0,
                y: 0.0,
                w: 9000.0,
                h: 100.0,
                stroke_width: None,
            }],
            &mut buf,
        ),
        Err(EncodeError::InvalidPath)
    );

    // Extents overflow check (> i16::MAX)
    assert_eq!(
        enc.encode_path(
            1000,
            &[PathCmd::Rect {
                x: 0.0,
                y: 0.0,
                w: 40000.0,
                h: 100.0,
                stroke_width: None,
            }],
            &mut buf,
        ),
        Err(EncodeError::ExtentsOverflow)
    );

    // Negative-dimension Rect normalization (filled and stroked match canonical CCW positive w/h)
    for stroke_width in [None, Some(10.0)] {
        let mut pos_buf = Vec::new();
        let pos_ext = enc
            .encode_path(
                1000,
                &[PathCmd::Rect {
                    x: 0.0,
                    y: 0.0,
                    w: 100.0,
                    h: 100.0,
                    stroke_width,
                }],
                &mut pos_buf,
            )
            .expect("canonical rect");
        for (x, y, w, h) in [
            (100.0, 0.0, -100.0, 100.0),
            (0.0, 100.0, 100.0, -100.0),
            (100.0, 100.0, -100.0, -100.0),
        ] {
            let mut neg_buf = Vec::new();
            let neg_ext = enc
                .encode_path(
                    1000,
                    &[PathCmd::Rect {
                        x,
                        y,
                        w,
                        h,
                        stroke_width,
                    }],
                    &mut neg_buf,
                )
                .expect("neg-dim rect");
            assert_eq!(neg_ext, pos_ext);
            assert_eq!(neg_buf, pos_buf);
        }
    }
}
