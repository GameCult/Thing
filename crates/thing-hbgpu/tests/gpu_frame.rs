use std::f32::consts::FRAC_PI_2;
use std::path::PathBuf;

use thing_contract::{
    AssetCatalog, AssetEntry, Bind, EmbedNode, ImageFit, ImageNode, Node, PlotMark, PlotNode,
    StateRef, StateSource, SurfaceDocument,
};
use thing_core::layout::{FontAxis, FontId, FontTag, Glyph, Rect};
use thing_core::render::{
    Affine2D, CornerRadii, DropShadow, FillPaint, Gradient, GradientKind, GradientStop, PathOp,
    RenderIr, RenderIrError, RenderOp, StrokeCap, StrokeJoin, StrokeStyle, TextRunRef,
};
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_hbgpu::{
    AtlasConfig, AtlasDelta, AtlasError, AtlasLayout, AtlasTexelFormat, CompileError,
    GpuBatchKind, GpuFrame, GpuFrameCompiler, HbGpuAtlas, HbGpuEncoder, HbGpuMeasure,
    GPU_INSTANCE_FLAG_RADIAL_GRADIENT, GPU_INSTANCE_FLAG_SHADOW,
};
use thing_testkit::build::{boxed, common, count, lit_text, non_neg, path, rgba_u8, seg, ver};
use thing_testkit::ids::SeqIds;
use thing_testkit::mem_state::MemState;
use thing_testkit::state::Series;

fn load_repo_font(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../Resources/Fonts")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

fn make_atlas(sm5_unity: bool) -> HbGpuAtlas {
    if sm5_unity {
        HbGpuAtlas::new(AtlasConfig {
            total_texels: 262_144,
            persistent_texels: 196_608,
            reset_watermark_texels: 163_840,
            layout: AtlasLayout::Linear,
            texel_format: AtlasTexelFormat::Rgba32I,
        })
        .unwrap()
    } else {
        HbGpuAtlas::new(AtlasConfig {
            total_texels: 262_144,
            persistent_texels: 196_608,
            reset_watermark_texels: 163_840,
            layout: AtlasLayout::Tex2D { width: 1024 },
            texel_format: AtlasTexelFormat::Rgba16I,
        })
        .unwrap()
    }
}

fn read_atlas_texels(delta: &AtlasDelta<'_>, total_texels: u32) -> Vec<[i16; 4]> {
    let mut mem = vec![[0i16; 4]; total_texels as usize];
    for chunk in delta.chunks {
        let slice = &delta.staging_bytes
            [chunk.byte_offset as usize..(chunk.byte_offset + chunk.byte_len) as usize];
        match delta.texel_format {
            AtlasTexelFormat::Rgba16I => {
                for (i, tex) in slice.chunks_exact(8).enumerate() {
                    mem[chunk.dst_texel_offset as usize + i] = [
                        i16::from_le_bytes([tex[0], tex[1]]),
                        i16::from_le_bytes([tex[2], tex[3]]),
                        i16::from_le_bytes([tex[4], tex[5]]),
                        i16::from_le_bytes([tex[6], tex[7]]),
                    ];
                }
            }
            AtlasTexelFormat::Rgba32I => {
                for (i, tex) in slice.chunks_exact(16).enumerate() {
                    let lane = |off: usize| -> i16 {
                        let v = i32::from_le_bytes([
                            tex[off],
                            tex[off + 1],
                            tex[off + 2],
                            tex[off + 3],
                        ]);
                        i16::try_from(v).expect("Rgba32I lane must sign-extend from i16")
                    };
                    mem[chunk.dst_texel_offset as usize + i] =
                        [lane(0), lane(4), lane(8), lane(12)];
                }
            }
        }
    }
    mem
}

/// Decodes all Q2 curve control points `(p1, p2, p3)` in encoding space from a HarfBuzz
/// `hb-gpu-draw` blob starting at `atlas_offset`.
fn decode_draw_curve_points(mem: &[[i16; 4]], atlas_offset: u32) -> Vec<(f32, f32)> {
    let base = atlas_offset as usize;
    let num_hbands = mem[base + 1][0] as usize;
    let num_vbands = mem[base + 1][1] as usize;
    let mut curve_offsets = std::collections::BTreeSet::new();
    for b in 0..(num_hbands + num_vbands) {
        let hdr = mem[base + 2 + b];
        let count = hdr[0] as usize;
        let desc_off = (i32::from(hdr[1]) + 32768) as usize;
        for ci in 0..count {
            let curve_off = (i32::from(mem[base + desc_off + ci][0]) + 32768) as usize;
            curve_offsets.insert(curve_off);
        }
    }
    let mut pts = Vec::new();
    for off in curve_offsets {
        let t0 = mem[base + off];
        let t1 = mem[base + off + 1];
        pts.push((f32::from(t0[0]) / 4.0, f32::from(t0[1]) / 4.0));
        pts.push((f32::from(t0[2]) / 4.0, f32::from(t0[3]) / 4.0));
        pts.push((f32::from(t1[0]) / 4.0, f32::from(t1[1]) / 4.0));
    }
    pts
}

fn setup_ubuntu_measure() -> (HbGpuMeasure, FontId, Vec<Glyph>) {
    let bytes = load_repo_font("UbuntuSans[wdth,wght].ttf");
    let mut measure = HbGpuMeasure::new();
    let font_id = measure.register_font(bytes, 700.0, 100.0, 0.0).unwrap();
    let mut shaped = Vec::new();
    let (face, q_axes) = measure.font_face(font_id).unwrap();
    let axes = q_axes.to_font_axes();
    measure
        .store_mut()
        .shape_utf8(
            face,
            &axes,
            "HUD 01",
            thing_hbgpu::TextDir::Ltr,
            FontTag(*b"Latn"),
            &[],
            &mut shaped,
        )
        .unwrap();
    let mut pen_x = 0.0f32;
    let upem = measure.store().face_upem(face).unwrap() as f32;
    let scale = 15.0 / upem;
    let glyphs: Vec<Glyph> = shaped
        .into_iter()
        .map(|g| {
            let out = Glyph {
                id: g.glyph_id,
                x: pen_x + (g.x_off as f32) * scale,
                y: 12.0 - (g.y_off as f32) * scale,
            };
            pen_x += (g.x_adv as f32) * scale;
            out
        })
        .collect();
    (measure, font_id, glyphs)
}

fn build_aetheria_hud_ir(
    font_id: FontId,
    shaped_glyphs: &[Glyph],
    hull_hash: u64,
    heading_rad: f32,
    confidence: f32,
) -> RenderIr {
    let mut ir = RenderIr::default();
    let card = Rect {
        x: 24.0,
        y: 24.0,
        w: 320.0,
        h: 180.0,
    };
    let radii = CornerRadii {
        tl: 12.0,
        tr: 4.0,
        br: 10.0,
        bl: 2.0,
    };
    let shadow = ir.push_shadow(DropShadow {
        offset: (0.0, 2.0),
        blur_px: 4.0,
        color: rgba_u8(0, 0, 0, 180),
    });
    let stops = ir.push_stops(&[
        GradientStop {
            offset: 0.0,
            color: rgba_u8(40, 200, 255, 255),
        },
        GradientStop {
            offset: 1.0,
            color: rgba_u8(255, 72, 48, 255),
        },
    ]);
    let heat_grad = ir.push_gradient(Gradient {
        kind: GradientKind::Linear {
            start: (0.0, 0.0),
            end: (120.0, 0.0),
        },
        stops,
    });

    ir.push_op(RenderOp::ClipPush { rect: card, radii });
    ir.push_op(RenderOp::FillRect {
        rect: card,
        radii,
        fill: FillPaint::Solid(rgba_u8(16, 20, 30, 220)),
        shadow: Some(shadow),
    });
    let shield_ops = ir.push_path_ops(&[PathOp::Arc {
        cx: 64.0,
        cy: 64.0,
        radius: 44.0,
        start_rad: -1.57,
        end_rad: 1.12,
        stroke_width: 6.0,
    }]);
    ir.push_op(RenderOp::Path {
        origin: (card.x + 12.0, card.y + 20.0),
        ops: shield_ops,
        cache_key: None,
        fill: Some(FillPaint::Gradient(heat_grad)),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });
    ir.push_op(RenderOp::TransformPush {
        matrix: Affine2D::rotate(heading_rad).then(Affine2D::translate(220.0, 96.0)),
    });
    ir.push_op(RenderOp::OpacityPush { alpha: confidence });
    let hull_ops = ir.push_path_ops(&[
        PathOp::MoveTo { x: -24.0, y: 18.0 },
        PathOp::LineTo { x: 0.0, y: -26.0 },
        PathOp::LineTo { x: 24.0, y: 18.0 },
        PathOp::Close,
    ]);
    ir.push_op(RenderOp::Path {
        origin: (0.0, 0.0),
        ops: hull_ops,
        cache_key: Some(hull_hash),
        fill: Some(FillPaint::Solid(rgba_u8(80, 220, 140, 255))),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });
    ir.push_op(RenderOp::OpacityPop);
    ir.push_op(RenderOp::TransformPop);
    let axes = ir.push_axes(&[FontAxis {
        tag: FontTag::SLNT,
        value: -8.0,
    }]);
    let glyphs = ir.push_glyphs(shaped_glyphs);
    ir.push_op(RenderOp::Text {
        origin: (card.x + 120.0, card.y + 32.0),
        run: TextRunRef::Glyphs {
            font: font_id,
            size: 15.0,
            glyphs,
            axes,
            palette: Some(0),
            synth: 0,
        },
        color: rgba_u8(238, 244, 255, 255),
        shadow: Some(shadow),
    });
    ir.push_op(RenderOp::ClipPop);
    ir
}

#[test]
fn aetheria_hud_rgba32i_and_rgba16i() {
    let (mut measure32, font_id, glyphs) = setup_ubuntu_measure();
    let (mut measure16, _, _) = setup_ubuntu_measure();
    let ir = build_aetheria_hud_ir(font_id, &glyphs, 0xA374_E91A_0001, 0.45, 0.85);

    let mut enc32 = HbGpuEncoder::new().unwrap();
    let mut enc16 = HbGpuEncoder::new().unwrap();
    let mut atlas32 = make_atlas(true);
    let mut atlas16 = make_atlas(false);
    let mut comp32 = GpuFrameCompiler::new();
    let mut comp16 = GpuFrameCompiler::new();

    let (frame32, mem32, texels32, chunks32_len) = {
        let c32 = comp32
            .compile(&ir, &mut measure32, &mut enc32, &mut atlas32, 1, 0)
            .unwrap();
        assert_eq!(c32.frame.atlas_layout, AtlasLayout::Linear);
        assert_eq!(c32.atlas_delta.texel_format, AtlasTexelFormat::Rgba32I);
        assert_eq!(c32.atlas_delta.frame_id, 1);
        for ch in c32.atlas_delta.chunks {
            assert_eq!(ch.byte_len, ch.texel_len * 16);
        }
        let texels = c32
            .atlas_delta
            .chunks
            .iter()
            .map(|c| c.texel_len)
            .sum::<u32>();
        let mem = read_atlas_texels(&c32.atlas_delta, 262_144);
        (c32.frame, mem, texels, c32.atlas_delta.chunks.len())
    };

    let (frame16, mem16, texels16, chunks16) = {
        let c16 = comp16
            .compile(&ir, &mut measure16, &mut enc16, &mut atlas16, 1, 0)
            .unwrap();
        assert_eq!(
            c16.frame.atlas_layout,
            AtlasLayout::Tex2D { width: 1024 }
        );
        assert_eq!(c16.atlas_delta.texel_format, AtlasTexelFormat::Rgba16I);
        let chunks = c16.atlas_delta.chunks.to_vec();
        let texels = chunks.iter().map(|c| c.texel_len).sum::<u32>();
        let mem = read_atlas_texels(&c16.atlas_delta, 262_144);
        (c16.frame, mem, texels, chunks)
    };
    let chunks16_len = chunks16.len();
    for ch in &chunks16 {
        assert_eq!(ch.byte_len, ch.texel_len * 8);
        let (_, r0) = atlas16.texel_to_2d(ch.dst_texel_offset).unwrap();
        let (_, r1) = atlas16
            .texel_to_2d(ch.dst_texel_offset + ch.texel_len - 1)
            .unwrap();
        assert_eq!(r0, r1, "Tex2D chunk crossed row boundary");
    }

    assert_eq!(texels32, texels16);
    assert!(chunks16_len >= chunks32_len);
    assert_eq!(mem32, mem16);
    assert_eq!(frame32.batches, frame16.batches);
    assert_eq!(frame32.instances, frame16.instances);
    assert_eq!(frame32.clips, frame16.clips);
    assert_eq!(frame32.stops, frame16.stops);

    // Check expected batch sequence: SolidRect(2: shadow+main), HbGpuDraw(2: shield+hull), HbGpuPaint(10: 5 shadow + 5 main)
    assert_eq!(frame32.batches.len(), 3);
    assert_eq!(frame32.batches[0].kind, GpuBatchKind::SolidRect);
    assert_eq!(frame32.batches[0].count, 2);
    assert_eq!(frame32.batches[1].kind, GpuBatchKind::HbGpuDraw);
    assert_eq!(frame32.batches[1].count, 2);
    assert_eq!(frame32.batches[2].kind, GpuBatchKind::HbGpuPaint);
    // "HUD 01" has 5 non-space glyphs -> 5 shadow + 5 main = 10 instances
    assert_eq!(frame32.batches[2].count, 10);
}

#[test]
fn static_path_cache_hit_across_frames_and_origins() {
    let mut measure = HbGpuMeasure::new();
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut atlas = make_atlas(true);
    let mut compiler = GpuFrameCompiler::new();

    let mut ir1 = RenderIr::default();
    let ops1 = ir1.push_path_ops(&[
        PathOp::MoveTo { x: -10.0, y: 10.0 },
        PathOp::LineTo { x: 0.0, y: -15.0 },
        PathOp::LineTo { x: 10.0, y: 10.0 },
        PathOp::Close,
    ]);
    ir1.push_op(RenderOp::Path {
        origin: (40.0, 50.0),
        ops: ops1,
        cache_key: Some(42),
        fill: Some(FillPaint::Solid(rgba_u8(255, 255, 255, 255))),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });

    let (offset1, xform1) = {
        let c1 = compiler
            .compile(&ir1, &mut measure, &mut enc, &mut atlas, 1, 0)
            .unwrap();
        assert!(!c1.atlas_delta.chunks.is_empty());
        (c1.frame.instances[0].atlas_offset, c1.frame.instances[0].transform)
    };

    let mut ir2 = RenderIr::default();
    let ops2 = ir2.push_path_ops(&[
        PathOp::MoveTo { x: -10.0, y: 10.0 },
        PathOp::LineTo { x: 0.0, y: -15.0 },
        PathOp::LineTo { x: 10.0, y: 10.0 },
        PathOp::Close,
    ]);
    ir2.push_op(RenderOp::Path {
        origin: (340.0, 450.0),
        ops: ops2,
        cache_key: Some(42),
        fill: Some(FillPaint::Solid(rgba_u8(20, 200, 80, 255))),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });

    let c2 = compiler
        .compile(&ir2, &mut measure, &mut enc, &mut atlas, 2, 1)
        .unwrap();
    assert!(
        c2.atlas_delta.chunks.is_empty(),
        "frame 2 static path cache hit must emit 0 atlas chunks"
    );
    assert_eq!(c2.frame.instances[0].atlas_offset, offset1);
    assert!((c2.frame.instances[0].transform.tx - (xform1.tx + 300.0)).abs() < 1e-4);
    assert!((c2.frame.instances[0].transform.ty - (xform1.ty + 400.0)).abs() < 1e-4);
}

#[test]
fn dynamic_arc_y_up_q1_reflection_and_rounded_rect_corners() {
    let mut measure = HbGpuMeasure::new();
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut atlas = make_atlas(true);
    let mut compiler = GpuFrameCompiler::new();

    let mut ir = RenderIr::default();
    let arc_ops = ir.push_path_ops(&[PathOp::Arc {
        cx: 0.0,
        cy: 0.0,
        radius: 50.0,
        start_rad: -FRAC_PI_2,
        end_rad: 0.0,
        stroke_width: 6.0,
    }]);
    ir.push_op(RenderOp::Path {
        origin: (100.0, 200.0),
        ops: arc_ops,
        cache_key: None,
        fill: Some(FillPaint::Solid(rgba_u8(255, 255, 255, 255))),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });

    // Asymmetric RoundedRect: only top-left corner has large radius (30.0); others 0.0.
    // Must stay top-left in Y-down after Y-up reflection (no tl <-> bl corner swap).
    let rr_ops = ir.push_path_ops(&[PathOp::RoundedRect {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 80.0,
        radii: CornerRadii {
            tl: 30.0,
            tr: 0.0,
            br: 0.0,
            bl: 0.0,
        },
        stroke_width: None,
    }]);
    ir.push_op(RenderOp::Path {
        origin: (10.0, 20.0),
        ops: rr_ops,
        cache_key: None,
        fill: Some(FillPaint::Solid(rgba_u8(255, 255, 255, 255))),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });

    let c = compiler
        .compile(&ir, &mut measure, &mut enc, &mut atlas, 1, 0)
        .unwrap();
    let mem = read_atlas_texels(&c.atlas_delta, 262_144);

    // 1. Arc [-pi/2, 0] in Y-down is centered around (26.5, -26.5) with radius 50;
    // in Y-up encoding space centered at pivot=(0,0) (symmetric bbox around cx=0,cy=0),
    // the arc lies strictly in Y-up Q1 (min_x >= 0, min_y >= 0).
    let arc_inst = c.frame.instances[0];
    let arc_pts = decode_draw_curve_points(&mem, arc_inst.atlas_offset);
    assert!(!arc_pts.is_empty());
    for &(ex, ey) in &arc_pts {
        assert!(ex >= -1.0, "expected arc Q1 ex >= 0, got {ex}");
        assert!(ey >= -1.0, "expected arc Q1 ey >= 0, got {ey}");
        let (sx, sy) = arc_inst.transform.transform_point((ex, ey));
        // In screen Y-down relative to origin (100, 200): x >= 100, y <= 200 (top-right).
        assert!(sx >= 99.5, "screen x={sx} should be >= 100");
        assert!(sy <= 200.5, "screen y={sy} should be <= 200");
    }

    // 2. Asymmetric RoundedRect: screen corner (10, 20) (tl) is rounded (no point near (10, 20)),
    // while screen (10, 100) (bl), (110, 20) (tr), (110, 100) (br) ARE reached!
    let rr_inst = c.frame.instances[1];
    let rr_pts = decode_draw_curve_points(&mem, rr_inst.atlas_offset);
    let screen_pts: Vec<(f32, f32)> = rr_pts
        .iter()
        .map(|&p| rr_inst.transform.transform_point(p))
        .collect();
    let has_near = |tx: f32, ty: f32| {
        screen_pts
            .iter()
            .any(|&(x, y)| (x - tx).abs() < 0.5 && (y - ty).abs() < 0.5)
    };
    assert!(!has_near(10.0, 20.0), "top-left corner must be rounded");
    assert!(has_near(110.0, 20.0), "top-right corner must remain sharp");
    assert!(has_near(110.0, 100.0), "bottom-right corner must remain sharp");
    assert!(has_near(10.0, 100.0), "bottom-left corner must remain sharp");
}

#[test]
fn gradient_linear_radial_y_up_parity_dedup_and_bounds_safe_stops() {
    let mut measure = HbGpuMeasure::new();
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut atlas = make_atlas(true);
    let mut compiler = GpuFrameCompiler::new();

    let mut ir = RenderIr::default();
    let stops1 = ir.push_stops(&[
        GradientStop {
            offset: 0.0,
            color: rgba_u8(255, 0, 0, 255),
        },
        GradientStop {
            offset: 1.0,
            color: rgba_u8(0, 0, 255, 255),
        },
    ]);
    let stops2 = ir.push_stops(&[
        GradientStop {
            offset: 0.0,
            color: rgba_u8(0, 255, 0, 255),
        },
        GradientStop {
            offset: 1.0,
            color: rgba_u8(255, 255, 0, 255),
        },
    ]);
    let lin = ir.push_gradient(Gradient {
        kind: GradientKind::Linear {
            start: (10.0, 20.0),
            end: (110.0, 120.0),
        },
        stops: stops1,
    });
    let rad = ir.push_gradient(Gradient {
        kind: GradientKind::Radial {
            center: (60.0, 70.0),
            radius: 40.0,
        },
        stops: stops2,
    });
    let culled_stops = ir.push_stops(&[GradientStop {
        offset: 0.5,
        color: rgba_u8(1, 2, 3, 4),
    }]);
    let culled_grad = ir.push_gradient(Gradient {
        kind: GradientKind::Linear {
            start: (0.0, 0.0),
            end: (1.0, 1.0),
        },
        stops: culled_stops,
    });

    // 1. SDF FillRect keeps Y-down local gradient coords
    ir.push_op(RenderOp::FillRect {
        rect: Rect {
            x: 10.0,
            y: 20.0,
            w: 100.0,
            h: 100.0,
        },
        radii: CornerRadii::ZERO,
        fill: FillPaint::Gradient(lin),
        shadow: None,
    });
    // 2. Second visible use of `lin` (on Path) must dedup stops in frame.stops AND transform gradient to Y-up encoding space!
    let path_ops = ir.push_path_ops(&[PathOp::Rect {
        x: 10.0,
        y: 20.0,
        w: 100.0,
        h: 100.0,
        stroke_width: None,
    }]);
    ir.push_op(RenderOp::Path {
        origin: (200.0, 10.0),
        ops: path_ops,
        cache_key: None,
        fill: Some(FillPaint::Gradient(lin)),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });
    // 3. Polygon with radial gradient
    let poly_pts = ir.push_points(&[(10.0, 20.0), (110.0, 20.0), (110.0, 120.0), (10.0, 120.0)]);
    ir.push_op(RenderOp::Polygon {
        points: poly_pts,
        fill: FillPaint::Gradient(rad),
    });
    // 4. Culled gradient must NOT copy stops into frame.stops
    ir.push_op(RenderOp::OpacityPush { alpha: 0.0 });
    ir.push_op(RenderOp::FillRect {
        rect: Rect {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: 10.0,
        },
        radii: CornerRadii::ZERO,
        fill: FillPaint::Gradient(culled_grad),
        shadow: None,
    });
    ir.push_op(RenderOp::OpacityPop);

    let c = compiler
        .compile(&ir, &mut measure, &mut enc, &mut atlas, 1, 0)
        .unwrap();
    let frame = &c.frame;
    assert_eq!(frame.instances.len(), 3);
    assert_eq!(frame.stops.len(), 4, "culled gradient stops must not be copied and lin must be deduped");

    // Instance 0: SDF linear rect
    let i0 = frame.instances[0];
    assert_eq!(i0.flags & GPU_INSTANCE_FLAG_RADIAL_GRADIENT, 0);
    assert_eq!(i0.gradient, [10.0, 20.0, 110.0, 120.0]);
    assert_eq!(i0.data_len, 2);
    assert_eq!(frame.stops(&i0).len(), 2);

    // Instance 1: Path linear gradient -> deduped stops + Y-up encoding coords
    let i1 = frame.instances[1];
    assert_eq!(i1.data_offset, i0.data_offset);
    assert_eq!(i1.data_len, 2);
    // Rect [10..110, 20..120]: pivot=(60, 70), extent=50, q_scale=80.
    // start (10,20) -> (-50*80, +50*80) = (-4000, 4000); end (110,120) -> (4000, -4000).
    assert_eq!(i1.gradient, [-4000.0, 4000.0, 4000.0, -4000.0]);

    // Instance 2: Polygon radial gradient
    let i2 = frame.instances[2];
    assert_ne!(i2.flags & GPU_INSTANCE_FLAG_RADIAL_GRADIENT, 0);
    // center (60,70) == pivot -> (0, 0), radius 40 * 80 = 3200
    assert_eq!(i2.gradient, [0.0, 0.0, 3200.0, 0.0]);
    assert_eq!(frame.stops(&i2).len(), 2);

    // Bounds-safe GpuFrame::stops on malformed indices
    let mut bad = i0;
    bad.data_offset = u32::MAX - 1;
    bad.data_len = 10;
    assert!(frame.stops(&bad).is_empty());
    bad.data_offset = 999;
    bad.data_len = 2;
    assert!(frame.stops(&bad).is_empty());
    bad.data_offset = 0;
    bad.data_len = 0;
    assert!(frame.stops(&bad).is_empty());

    // Frame with no Default check: construct explicitly works, verify str() bounds safety too
    let empty_frame = GpuFrame {
        atlas_layout: AtlasLayout::Linear,
        atlas_epoch: 1,
        batches: Vec::new(),
        instances: Vec::new(),
        clips: Vec::new(),
        stops: Vec::new(),
        strings: "hi".to_string(),
        images: Vec::new(),
        embeds: Vec::new(),
        bitmap_uploads: Vec::new(),
        bitmap_staging: Vec::new(),
    };
    assert_eq!(empty_frame.str(thing_core::render::IrSpan::new(u32::MAX, 2)), None);
}

#[test]
fn drop_shadow_sdf_dilation_css_preclamp_and_two_pass_hbgpu() {
    let (mut measure, font_id, glyphs) = setup_ubuntu_measure();
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut atlas = make_atlas(true);
    let mut compiler = GpuFrameCompiler::new();

    let mut ir = RenderIr::default();
    let blur_shadow = ir.push_shadow(DropShadow {
        offset: (3.0, 5.0),
        blur_px: 4.0,
        color: rgba_u8(10, 20, 30, 200),
    });
    let crisp_shadow = ir.push_shadow(DropShadow {
        offset: (2.0, 3.0),
        blur_px: 0.0,
        color: rgba_u8(0, 0, 0, 255),
    });
    let stops = ir.push_stops(&[
        GradientStop {
            offset: 0.0,
            color: rgba_u8(255, 0, 0, 255),
        },
        GradientStop {
            offset: 1.0,
            color: rgba_u8(0, 255, 0, 255),
        },
    ]);
    let rad_grad = ir.push_gradient(Gradient {
        kind: GradientKind::Radial {
            center: (20.0, 20.0),
            radius: 15.0,
        },
        stops,
    });

    // 1. FillRect with oversized tl=100 on 100x40 -> CSS §5.5 pre-clamp to 40 before + 4.0 blur!
    ir.push_op(RenderOp::FillRect {
        rect: Rect {
            x: 10.0,
            y: 20.0,
            w: 100.0,
            h: 40.0,
        },
        radii: CornerRadii {
            tl: 100.0,
            tr: 0.0,
            br: 0.0,
            bl: 0.0,
        },
        fill: FillPaint::Gradient(rad_grad),
        shadow: Some(blur_shadow),
    });

    // 2. StrokeRect with width=3.0 and shadow
    ir.push_op(RenderOp::StrokeRect {
        rect: Rect {
            x: 10.0,
            y: 80.0,
            w: 50.0,
            h: 30.0,
        },
        radii: CornerRadii::uniform(6.0),
        width: 3.0,
        fill: FillPaint::Solid(rgba_u8(255, 255, 255, 255)),
        shadow: Some(blur_shadow),
    });

    // 3. Radial gradient Path with crisp (blur_px == 0.0) shadow: must clear RADIAL_GRADIENT & set SHADOW
    let pops = ir.push_path_ops(&[PathOp::Circle {
        cx: 20.0,
        cy: 20.0,
        r: 18.0,
        stroke_width: None,
    }]);
    ir.push_op(RenderOp::Path {
        origin: (200.0, 50.0),
        ops: pops,
        cache_key: None,
        fill: Some(FillPaint::Gradient(rad_grad)),
        stroke: None,
        stroke_paint: None,
        shadow: Some(crisp_shadow),
    });

    // 4. Text with crisp shadow (two-pass: all shadows before main, reusing BlobRef)
    let g_span = ir.push_glyphs(&glyphs[..2]);
    ir.push_op(RenderOp::Text {
        origin: (50.0, 150.0),
        run: TextRunRef::Glyphs {
            font: font_id,
            size: 15.0,
            glyphs: g_span,
            axes: thing_core::render::IrSpan::EMPTY,
            palette: None,
            synth: 0,
        },
        color: rgba_u8(255, 255, 255, 255),
        shadow: Some(crisp_shadow),
    });

    let c = compiler
        .compile(&ir, &mut measure, &mut enc, &mut atlas, 1, 0)
        .unwrap();
    let insts = &c.frame.instances;
    // FillRect (shadow + main = 2), StrokeRect (shadow + main = 2), Path (shadow + main = 2), Text 2 glyphs (2 shadow + 2 main = 4) => 10
    assert_eq!(insts.len(), 10);

    // FillRect shadow
    let fr_s = insts[0];
    assert_ne!(fr_s.flags & GPU_INSTANCE_FLAG_SHADOW, 0);
    assert_eq!(fr_s.stroke_width, 0.0);
    assert_eq!(fr_s.shadow_blur_px, 4.0);
    assert_eq!(fr_s.data_len, 0);
    assert_eq!(fr_s.gradient, [0.0; 4]);
    assert_eq!(fr_s.bounds, [13.0 - 4.0, 25.0 - 4.0, 113.0 + 4.0, 65.0 + 4.0]);
    assert_eq!(fr_s.radii, [44.0, 4.0, 4.0, 4.0]);

    // StrokeRect shadow keeps stroke_width = 3.0
    let sr_s = insts[2];
    assert_ne!(sr_s.flags & GPU_INSTANCE_FLAG_SHADOW, 0);
    assert_eq!(sr_s.stroke_width, 3.0);
    assert_eq!(sr_s.radii, [10.0, 10.0, 10.0, 10.0]);

    // Path shadow (inst 4) + Path main (inst 5)
    let p_s = insts[4];
    let p_m = insts[5];
    assert_eq!(p_s.atlas_offset, p_m.atlas_offset);
    assert_eq!(p_s.bounds, p_m.bounds);
    assert_ne!(p_s.flags & GPU_INSTANCE_FLAG_SHADOW, 0);
    assert_eq!(p_s.flags & GPU_INSTANCE_FLAG_RADIAL_GRADIENT, 0);
    assert_eq!(p_s.data_offset, 0);
    assert_eq!(p_s.data_len, 0);
    assert_eq!(p_s.gradient, [0.0; 4]);
    assert_eq!(p_s.shadow_blur_px, 0.0);
    assert!((p_s.transform.tx - (p_m.transform.tx + 2.0)).abs() < 1e-4);
    assert!((p_s.transform.ty - (p_m.transform.ty + 3.0)).abs() < 1e-4);
    assert_ne!(p_m.flags & GPU_INSTANCE_FLAG_RADIAL_GRADIENT, 0);

    // Text two-pass: insts[6], insts[7] are shadows, insts[8], insts[9] are mains
    assert_ne!(insts[6].flags & GPU_INSTANCE_FLAG_SHADOW, 0);
    assert_ne!(insts[7].flags & GPU_INSTANCE_FLAG_SHADOW, 0);
    assert_eq!(insts[8].flags & GPU_INSTANCE_FLAG_SHADOW, 0);
    assert_eq!(insts[9].flags & GPU_INSTANCE_FLAG_SHADOW, 0);
    assert_eq!(insts[6].atlas_offset, insts[8].atlas_offset);
    assert_eq!(insts[7].atlas_offset, insts[9].atlas_offset);
    assert!((insts[6].transform.tx - (insts[8].transform.tx + 2.0)).abs() < 1e-4);
    assert!((insts[6].transform.ty - (insts[8].transform.ty + 3.0)).abs() < 1e-4);
}

#[test]
fn stacks_affine2d_opacity_clip_culling_and_singular_transform() {
    let mut measure = HbGpuMeasure::new();
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut atlas = make_atlas(true);
    let mut compiler = GpuFrameCompiler::new();

    let mut ir = RenderIr::default();

    // Transform M1 (translate(100, 50)) then M2 (scale(2, 3)) => M2.then(M1) = M1 * M2
    let m1 = Affine2D::translate(100.0, 50.0);
    let m2 = Affine2D::scale(2.0, 3.0);
    ir.push_op(RenderOp::TransformPush { matrix: m1 });
    ir.push_op(RenderOp::TransformPush { matrix: m2 });

    // Opacity 0.5 * 0.4 = 0.2, color alpha remains 1.0 (255/255)
    ir.push_op(RenderOp::OpacityPush { alpha: 0.5 });
    ir.push_op(RenderOp::OpacityPush { alpha: 0.4 });

    // Outer rounded clip -> allocates clips[0]
    ir.push_op(RenderOp::ClipPush {
        rect: Rect {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
        },
        radii: CornerRadii::uniform(8.0),
    });
    // Inner sharp axis-aligned clip -> narrows scissor, inherits clip_id=Some(0), does NOT allocate clips[1]
    ir.push_op(RenderOp::ClipPush {
        rect: Rect {
            x: 10.0,
            y: 10.0,
            w: 50.0,
            h: 40.0,
        },
        radii: CornerRadii::ZERO,
    });
    // Nested rotated clip -> allocates clips[1] with parent: Some(0)
    ir.push_op(RenderOp::TransformPush {
        matrix: Affine2D::rotate(0.25),
    });
    ir.push_op(RenderOp::ClipPush {
        rect: Rect {
            x: 0.0,
            y: 0.0,
            w: 20.0,
            h: 20.0,
        },
        radii: CornerRadii::ZERO,
    });
    ir.push_op(RenderOp::FillRect {
        rect: Rect {
            x: 2.0,
            y: 3.0,
            w: 10.0,
            h: 10.0,
        },
        radii: CornerRadii::ZERO,
        fill: FillPaint::Solid(rgba_u8(255, 128, 0, 255)),
        shadow: None,
    });
    ir.push_op(RenderOp::ClipPop);
    ir.push_op(RenderOp::TransformPop);

    // Empty disjoint clip -> must skip atlas encode for Path inside!
    let culled_ops = ir.push_path_ops(&[PathOp::Rect {
        x: 0.0,
        y: 0.0,
        w: 20.0,
        h: 20.0,
        stroke_width: None,
    }]);
    ir.push_op(RenderOp::ClipPush {
        rect: Rect {
            x: 900.0,
            y: 900.0,
            w: 10.0,
            h: 10.0,
        },
        radii: CornerRadii::ZERO,
    });
    ir.push_op(RenderOp::Path {
        origin: (0.0, 0.0),
        ops: culled_ops,
        cache_key: Some(777),
        fill: Some(FillPaint::Solid(rgba_u8(255, 0, 0, 255))),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });
    ir.push_op(RenderOp::ClipPop);

    // Opacity == 0.0 -> must skip atlas encode
    ir.push_op(RenderOp::OpacityPush { alpha: 0.0 });
    ir.push_op(RenderOp::Path {
        origin: (0.0, 0.0),
        ops: culled_ops,
        cache_key: Some(778),
        fill: Some(FillPaint::Solid(rgba_u8(255, 0, 0, 255))),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });
    ir.push_op(RenderOp::OpacityPop);

    // Singular transform scale(0.0, 1.0) -> must skip draw and atlas encode
    ir.push_op(RenderOp::TransformPush {
        matrix: Affine2D::scale(0.0, 1.0),
    });
    ir.push_op(RenderOp::FillRect {
        rect: Rect {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: 10.0,
        },
        radii: CornerRadii::ZERO,
        fill: FillPaint::Solid(rgba_u8(1, 2, 3, 255)),
        shadow: None,
    });
    ir.push_op(RenderOp::Path {
        origin: (0.0, 0.0),
        ops: culled_ops,
        cache_key: Some(779),
        fill: Some(FillPaint::Solid(rgba_u8(255, 0, 0, 255))),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });
    ir.push_op(RenderOp::TransformPop);

    ir.push_op(RenderOp::ClipPop);
    ir.push_op(RenderOp::ClipPop);
    ir.push_op(RenderOp::OpacityPop);
    ir.push_op(RenderOp::OpacityPop);
    ir.push_op(RenderOp::TransformPop);
    ir.push_op(RenderOp::TransformPop);

    let c = compiler
        .compile(&ir, &mut measure, &mut enc, &mut atlas, 1, 0)
        .unwrap();
    assert!(
        c.atlas_delta.chunks.is_empty(),
        "all culled paths must skip atlas encoding"
    );
    assert_eq!(c.frame.instances.len(), 1);
    assert_eq!(c.frame.clips.len(), 2);
    assert_eq!(c.frame.clips[0].parent, None);
    assert_eq!(c.frame.clips[1].parent, Some(0));
    assert_eq!(c.frame.batches[0].clip_id, Some(1));

    let expected_xform = Affine2D::rotate(0.25).then(m2.then(m1));
    assert_eq!(c.frame.instances[0].transform, expected_xform);
    assert!((c.frame.instances[0].opacity - 0.2).abs() < 1e-6);
    assert_eq!(c.frame.instances[0].color[3], 1.0);
}

#[test]
fn colr_paint_routing_and_live_font_axis_merge() {
    let bytes = load_repo_font("UbuntuSans[wdth,wght].ttf");
    let mut measure = HbGpuMeasure::new();
    // Register at wght=700, wdth=100, slnt=0
    let font_id = measure.register_font(bytes, 700.0, 100.0, 0.0).unwrap();
    let (face, q_axes) = measure.font_face(font_id).unwrap();
    let reg_axes = q_axes.to_font_axes();

    let mut shaped = Vec::new();
    measure
        .store_mut()
        .shape_utf8(
            face,
            &reg_axes,
            "A",
            thing_hbgpu::TextDir::Ltr,
            FontTag(*b"Latn"),
            &[],
            &mut shaped,
        )
        .unwrap();
    let gid_a = shaped[0].glyph_id;
    let glyphs_vec = [Glyph {
        id: gid_a,
        x: 0.0,
        y: 12.0,
    }];

    // Direct reference encode for wght=700 + wdth=75 (preserving wght=700!) vs wght=400 + wdth=75
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut ref_700_75 = Vec::new();
    let mut ref_400_75 = Vec::new();
    measure
        .store_mut()
        .encode_glyph(
            &mut enc,
            face,
            gid_a,
            &[
                FontAxis {
                    tag: FontTag::WGHT,
                    value: 700.0,
                },
                FontAxis {
                    tag: FontTag::WDTH,
                    value: 75.0,
                },
            ],
            &mut ref_700_75,
        )
        .unwrap();
    measure
        .store_mut()
        .encode_glyph(
            &mut enc,
            face,
            gid_a,
            &[
                FontAxis {
                    tag: FontTag::WGHT,
                    value: 400.0,
                },
                FontAxis {
                    tag: FontTag::WDTH,
                    value: 75.0,
                },
            ],
            &mut ref_400_75,
        )
        .unwrap();
    assert_ne!(ref_700_75, ref_400_75);

    let mut atlas = make_atlas(true);
    let mut compiler = GpuFrameCompiler::new();
    let mut ir = RenderIr::default();
    let axes = ir.push_axes(&[FontAxis {
        tag: FontTag::WDTH,
        value: 75.0,
    }]);
    let gspan = ir.push_glyphs(&glyphs_vec);
    let shadow = ir.push_shadow(DropShadow {
        offset: (1.0, 2.0),
        blur_px: 0.0,
        color: rgba_u8(0, 0, 0, 255),
    });

    // 1. Draw glyph with live WDTH=75 override (must preserve WGHT=700!)
    ir.push_op(RenderOp::Text {
        origin: (10.0, 20.0),
        run: TextRunRef::Glyphs {
            font: font_id,
            size: 16.0,
            glyphs: gspan,
            axes,
            palette: None,
            synth: 0,
        },
        color: rgba_u8(255, 255, 255, 255),
        shadow: None,
    });
    // 2. Paint glyph (palette: Some(0)) with shadow -> both shadow & main stay HbGpuPaint
    ir.push_op(RenderOp::Text {
        origin: (40.0, 20.0),
        run: TextRunRef::Glyphs {
            font: font_id,
            size: 16.0,
            glyphs: gspan,
            axes,
            palette: Some(0),
            synth: 0,
        },
        color: rgba_u8(255, 255, 255, 255),
        shadow: Some(shadow),
    });

    let c = compiler
        .compile(&ir, &mut measure, &mut enc, &mut atlas, 1, 0)
        .unwrap();
    assert_eq!(c.frame.batches.len(), 2);
    assert_eq!(c.frame.batches[0].kind, GpuBatchKind::HbGpuDraw);
    assert_eq!(c.frame.batches[1].kind, GpuBatchKind::HbGpuPaint);
    assert_eq!(c.frame.batches[1].count, 2);
    assert_ne!(c.frame.instances[1].flags & GPU_INSTANCE_FLAG_SHADOW, 0);
    assert_eq!(c.frame.instances[2].flags & GPU_INSTANCE_FLAG_SHADOW, 0);

    let mem = read_atlas_texels(&c.atlas_delta, 262_144);
    let draw_off = c.frame.instances[0].atlas_offset as usize;
    let draw_len = ref_700_75.len() / 4;
    let encoded_draw: Vec<i16> = mem[draw_off..draw_off + draw_len]
        .iter()
        .flat_map(|t| t.iter().copied())
        .collect();
    assert_eq!(
        encoded_draw, ref_700_75,
        "live WDTH override must preserve registered WGHT=700"
    );

    let paint_off = c.frame.instances[2].atlas_offset as usize;
    assert_eq!(
        mem[paint_off + 2][0], 3,
        "paint blob header texel2.r must equal 3"
    );
}

#[test]
fn q2_autoscale_decoded_control_points_huge_and_unit() {
    let mut measure = HbGpuMeasure::new();
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut atlas = make_atlas(true);
    let mut compiler = GpuFrameCompiler::new();

    let mut ir = RenderIr::default();
    // Huge non-integer rect with h != w (so non-extent-determining coordinate h is verified too)
    let huge_rect = (50000.37f32, 12000.19f32, 20000.43f32, 8000.11f32);
    let huge_origin = (15.25f32, -40.5f32);
    let huge_ops = ir.push_path_ops(&[PathOp::Rect {
        x: huge_rect.0,
        y: huge_rect.1,
        w: huge_rect.2,
        h: huge_rect.3,
        stroke_width: None,
    }]);
    ir.push_op(RenderOp::Path {
        origin: huge_origin,
        ops: huge_ops,
        cache_key: None,
        fill: Some(FillPaint::Solid(rgba_u8(255, 255, 255, 255))),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });

    // Unit path [0.13..0.74] x [0.21..0.59]
    let unit_rect = (0.13f32, 0.21f32, 0.61f32, 0.38f32);
    let unit_ops = ir.push_path_ops(&[PathOp::Rect {
        x: unit_rect.0,
        y: unit_rect.1,
        w: unit_rect.2,
        h: unit_rect.3,
        stroke_width: None,
    }]);
    ir.push_op(RenderOp::Path {
        origin: (0.0, 0.0),
        ops: unit_ops,
        cache_key: None,
        fill: Some(FillPaint::Solid(rgba_u8(255, 255, 255, 255))),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });

    let c = compiler
        .compile(&ir, &mut measure, &mut enc, &mut atlas, 1, 0)
        .unwrap();
    let mem = read_atlas_texels(&c.atlas_delta, 262_144);

    // Huge rect decoded curve control points vs expected screen coords
    let h_inst = c.frame.instances[0];
    let h_pts = decode_draw_curve_points(&mem, h_inst.atlas_offset);
    let h_q_scale = 4000.0 / (0.5 * f64::from(huge_rect.2));
    let h_tol = 0.5 * (0.25 / h_q_scale as f32) + 0.02;
    let hx0 = huge_origin.0 + huge_rect.0;
    let hx1 = hx0 + huge_rect.2;
    let hy0 = huge_origin.1 + huge_rect.1;
    let hy1 = hy0 + huge_rect.3;
    let (mut min_sx, mut max_sx) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut min_sy, mut max_sy) = (f32::INFINITY, f32::NEG_INFINITY);
    for &(ex, ey) in &h_pts {
        let (sx, sy) = h_inst.transform.transform_point((ex, ey));
        min_sx = min_sx.min(sx);
        max_sx = max_sx.max(sx);
        min_sy = min_sy.min(sy);
        max_sy = max_sy.max(sy);
    }
    assert!((min_sx - hx0).abs() <= h_tol, "huge min_sx {min_sx} vs {hx0} (tol {h_tol})");
    assert!((max_sx - hx1).abs() <= h_tol, "huge max_sx {max_sx} vs {hx1} (tol {h_tol})");
    assert!((min_sy - hy0).abs() <= h_tol, "huge min_sy {min_sy} vs {hy0} (tol {h_tol})");
    assert!((max_sy - hy1).abs() <= h_tol, "huge max_sy {max_sy} vs {hy1} (tol {h_tol})");

    // Unit rect decoded curve control points
    let u_inst = c.frame.instances[1];
    let u_pts = decode_draw_curve_points(&mem, u_inst.atlas_offset);
    let u_q_scale = 4000.0 / (0.5 * f64::from(unit_rect.2));
    let u_tol = (0.5 * (0.25 / u_q_scale as f32) + 1e-4).min(0.01);
    let (mut umin_x, mut umax_x) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut umin_y, mut umax_y) = (f32::INFINITY, f32::NEG_INFINITY);
    for &(ex, ey) in &u_pts {
        let (sx, sy) = u_inst.transform.transform_point((ex, ey));
        umin_x = umin_x.min(sx);
        umax_x = umax_x.max(sx);
        umin_y = umin_y.min(sy);
        umax_y = umax_y.max(sy);
    }
    assert!((umin_x - unit_rect.0).abs() <= u_tol);
    assert!((umax_x - (unit_rect.0 + unit_rect.2)).abs() <= u_tol);
    assert!((umin_y - unit_rect.1).abs() <= u_tol);
    assert!((umax_y - (unit_rect.1 + unit_rect.3)).abs() <= u_tol);
}

#[test]
fn abort_frame_rollback_and_deadlock_free_recovery() {
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut raw = Vec::new();
    let rect_cmd = [thing_hbgpu::PathCmd::Rect {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        stroke_width: None,
    }];
    enc.encode_path(8000, &rect_cmd, &mut raw).unwrap();
    let unit = (raw.len() / 4) as u32;
    assert!(unit > 0);

    let mut measure = HbGpuMeasure::new();
    let mut compiler = GpuFrameCompiler::new();

    // Case A: Frame 1 PersistentAtlasFull must rewrite wait_for_frame_id to 0 (no deadlock)
    // and roll back frame 1's partial allocations & cache keys.
    let mut atlas_f1 = HbGpuAtlas::new(AtlasConfig {
        total_texels: 3 * unit,
        persistent_texels: 2 * unit - 1,
        reset_watermark_texels: 2 * unit - 1,
        layout: AtlasLayout::Linear,
        texel_format: AtlasTexelFormat::Rgba16I,
    })
    .unwrap();
    let mut ir_two = RenderIr::default();
    let p_a = ir_two.push_path_ops(&[PathOp::Rect {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        stroke_width: None,
    }]);
    let p_b = ir_two.push_path_ops(&[PathOp::Rect {
        x: 0.0,
        y: 0.0,
        w: 120.0,
        h: 100.0,
        stroke_width: None,
    }]);
    let white = FillPaint::Solid(rgba_u8(255, 255, 255, 255));
    ir_two.push_op(RenderOp::Path {
        origin: (0.0, 0.0),
        ops: p_a,
        cache_key: Some(101),
        fill: Some(white),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });
    ir_two.push_op(RenderOp::Path {
        origin: (0.0, 0.0),
        ops: p_b,
        cache_key: Some(102),
        fill: Some(white),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });

    let err_f1 = compiler
        .compile(&ir_two, &mut measure, &mut enc, &mut atlas_f1, 1, 0)
        .unwrap_err();
    assert!(matches!(
        err_f1,
        CompileError::Atlas(AtlasError::PersistentAtlasFull {
            wait_for_frame_id: 0,
            retiring_epoch: 1,
            ..
        })
    ));
    // Rolled-back pending_chunks must be empty
    assert!(atlas_f1.drain_delta().chunks.is_empty());

    // Frame 2 with completed_frame_id = 0 immediately resets without deadlock, and key 101 must re-encode cleanly
    let mut ir_one = RenderIr::default();
    let p_one = ir_one.push_path_ops(&[PathOp::Rect {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        stroke_width: None,
    }]);
    ir_one.push_op(RenderOp::Path {
        origin: (0.0, 0.0),
        ops: p_one,
        cache_key: Some(101),
        fill: Some(white),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });
    let ok_f2 = compiler
        .compile(&ir_one, &mut measure, &mut enc, &mut atlas_f1, 2, 0)
        .unwrap();
    assert!(ok_f2.atlas_delta.full_reset);
    assert_eq!(ok_f2.atlas_delta.epoch, 2);
    assert!(!ok_f2.atlas_delta.chunks.is_empty());

    // Case B: Frame 1 succeeds (served=1), Frame 2 hits PersistentAtlasFull after 1 new static + 1 dynamic alloc ->
    // wait_for_frame_id is rewritten to 1 (not 2!), pending_chunks empty, frame 2 cache key removed.
    let mut atlas_f2 = HbGpuAtlas::new(AtlasConfig {
        total_texels: 4 * unit,
        persistent_texels: 3 * unit - 1,
        reset_watermark_texels: 3 * unit - 1,
        layout: AtlasLayout::Linear,
        texel_format: AtlasTexelFormat::Rgba16I,
    })
    .unwrap();
    {
        let c1 = compiler
            .compile(&ir_one, &mut measure, &mut enc, &mut atlas_f2, 1, 0)
            .unwrap();
        assert_eq!(c1.atlas_delta.epoch, 1);
    }

    let mut ir_f2_fail = RenderIr::default();
    let f2_a = ir_f2_fail.push_path_ops(&[PathOp::Rect {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        stroke_width: None,
    }]);
    let f2_b = ir_f2_fail.push_path_ops(&[PathOp::Rect {
        x: 0.0,
        y: 0.0,
        w: 140.0,
        h: 100.0,
        stroke_width: None,
    }]);
    // Dynamic path + new static key 202 + overflowing static key 203
    ir_f2_fail.push_op(RenderOp::Path {
        origin: (0.0, 0.0),
        ops: f2_a,
        cache_key: None,
        fill: Some(white),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });
    ir_f2_fail.push_op(RenderOp::Path {
        origin: (0.0, 0.0),
        ops: f2_a,
        cache_key: Some(202),
        fill: Some(white),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });
    ir_f2_fail.push_op(RenderOp::Path {
        origin: (0.0, 0.0),
        ops: f2_b,
        cache_key: Some(203),
        fill: Some(white),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });
    let err_f2 = compiler
        .compile(&ir_f2_fail, &mut measure, &mut enc, &mut atlas_f2, 2, 0)
        .unwrap_err();
    assert!(matches!(
        err_f2,
        CompileError::Atlas(AtlasError::PersistentAtlasFull {
            wait_for_frame_id: 1,
            retiring_epoch: 1,
            ..
        })
    ));
    assert!(atlas_f2.drain_delta().chunks.is_empty());

    // Frame 3 with completed=0 returns ResetPending(wait=1); Frame 4 with completed=1 triggers Reset(epoch=2)
    let err_f3 = compiler
        .compile(&ir_one, &mut measure, &mut enc, &mut atlas_f2, 3, 0)
        .unwrap_err();
    assert!(matches!(
        err_f3,
        CompileError::Atlas(AtlasError::ResetPending {
            wait_for_frame_id: 1,
            ..
        })
    ));
    let ok_f4 = compiler
        .compile(&ir_one, &mut measure, &mut enc, &mut atlas_f2, 4, 1)
        .unwrap();
    assert!(ok_f4.atlas_delta.full_reset);
    assert_eq!(ok_f4.atlas_delta.epoch, 2);

    // Case C: DynamicRingFull right after Reset preserves `full_reset` latch & removes aborted static cache key!
    let mut atlas_dyn = HbGpuAtlas::new(AtlasConfig {
        total_texels: 3 * unit - 1,
        persistent_texels: 2 * unit - 1,
        reset_watermark_texels: 2 * unit - 1,
        layout: AtlasLayout::Linear,
        texel_format: AtlasTexelFormat::Rgba16I,
    })
    .unwrap();
    // Frame 1 succeeds (1 persistent), hitting watermark? No, 1u < 2u-1. Force PendingReset on Frame 1 via two paths:
    let _ = compiler
        .compile(&ir_two, &mut measure, &mut enc, &mut atlas_dyn, 1, 0)
        .unwrap_err();
    // Frame 2 (completed=0) triggers Reset{epoch=2}, inserts static key 301, then overflows dynamic ring (cap=unit) on 2nd dynamic path!
    let mut ir_dyn_fail = RenderIr::default();
    let d_ops = ir_dyn_fail.push_path_ops(&[PathOp::Rect {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        stroke_width: None,
    }]);
    ir_dyn_fail.push_op(RenderOp::Path {
        origin: (0.0, 0.0),
        ops: d_ops,
        cache_key: Some(301),
        fill: Some(white),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });
    ir_dyn_fail.push_op(RenderOp::Path {
        origin: (0.0, 0.0),
        ops: d_ops,
        cache_key: None,
        fill: Some(white),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });
    ir_dyn_fail.push_op(RenderOp::Path {
        origin: (0.0, 0.0),
        ops: d_ops,
        cache_key: None,
        fill: Some(white),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });
    let err_dyn = compiler
        .compile(&ir_dyn_fail, &mut measure, &mut enc, &mut atlas_dyn, 2, 0)
        .unwrap_err();
    assert!(matches!(
        err_dyn,
        CompileError::Atlas(AtlasError::DynamicRingFull { .. })
    ));

    // Now Frame 3 succeeds with key 301: must STILL carry full_reset=true AND re-encode key 301 (not a dangling cache hit)!
    let mut ir_k301 = RenderIr::default();
    let k_ops = ir_k301.push_path_ops(&[PathOp::Rect {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        stroke_width: None,
    }]);
    ir_k301.push_op(RenderOp::Path {
        origin: (0.0, 0.0),
        ops: k_ops,
        cache_key: Some(301),
        fill: Some(white),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });
    let ok_f3 = compiler
        .compile(&ir_k301, &mut measure, &mut enc, &mut atlas_dyn, 3, 0)
        .unwrap();
    assert!(
        ok_f3.atlas_delta.full_reset,
        "full_reset latch from Reset frame must survive DynamicRingFull abort"
    );
    assert_eq!(ok_f3.atlas_delta.epoch, 2);
    assert!(
        !ok_f3.atlas_delta.chunks.is_empty(),
        "aborted static key 301 must not leave dangling cache hit"
    );
}

#[test]
fn prescan_guards_degenerate_polyline_empty_glyph_plot_image_embed_and_coalescing() {
    let mut measure = HbGpuMeasure::new();
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut atlas = make_atlas(true);
    let mut compiler = GpuFrameCompiler::new();

    // 1. Pre-scan rejections (even inside OpacityPush { alpha: 0.0 }!) do NOT advance atlas.last_frame_id
    let mut ir_unknown_font = RenderIr::default();
    let g1 = ir_unknown_font.push_glyphs(&[Glyph {
        id: 1,
        x: 0.0,
        y: 0.0,
    }]);
    ir_unknown_font.push_op(RenderOp::OpacityPush { alpha: 0.0 });
    ir_unknown_font.push_op(RenderOp::Text {
        origin: (0.0, 0.0),
        run: TextRunRef::Glyphs {
            font: FontId(77),
            size: 14.0,
            glyphs: g1,
            axes: thing_core::render::IrSpan::EMPTY,
            palette: None,
            synth: 0,
        },
        color: rgba_u8(255, 255, 255, 255),
        shadow: None,
    });
    ir_unknown_font.push_op(RenderOp::OpacityPop);
    assert_eq!(
        compiler
            .compile(&ir_unknown_font, &mut measure, &mut enc, &mut atlas, 1, 0)
            .unwrap_err(),
        CompileError::UnknownFont(FontId(77))
    );

    let mut ir_bad_geom = RenderIr::default();
    let tiny_ops = ir_bad_geom.push_path_ops(&[PathOp::Rect {
        x: 0.0,
        y: 0.0,
        w: 1e-42,
        h: 1e-42,
        stroke_width: None,
    }]);
    ir_bad_geom.push_op(RenderOp::Path {
        origin: (0.0, 0.0),
        ops: tiny_ops,
        cache_key: None,
        fill: Some(FillPaint::Solid(rgba_u8(255, 255, 255, 255))),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });
    assert!(matches!(
        compiler
            .compile(&ir_bad_geom, &mut measure, &mut enc, &mut atlas, 1, 0)
            .unwrap_err(),
        CompileError::InvalidGeometry(_)
    ));

    // Invalid IR error
    let mut ir_unbalanced = RenderIr::default();
    ir_unbalanced.push_op(RenderOp::ClipPop);
    assert_eq!(
        compiler
            .compile(&ir_unbalanced, &mut measure, &mut enc, &mut atlas, 1, 0)
            .unwrap_err(),
        CompileError::InvalidIr(RenderIrError::UnbalancedStack)
    );

    // Confirm frame_id=1 still works because pre-scan never touched atlas.begin_frame!
    // Also check: degenerate Polyline + empty glyph run with unknown FontId(999) + Image + Embed + batch coalescing!
    let mut ir_mix = RenderIr::default();
    let deg_pts = ir_mix.push_points(&[(5.0, 5.0), (5.0, 5.0), (5.0, 5.0)]);
    ir_mix.push_op(RenderOp::Polyline {
        points: deg_pts,
        width: 2.0,
        cap: StrokeCap::Round,
        join: StrokeJoin::Miter,
        color: rgba_u8(255, 255, 255, 255),
    });
    ir_mix.push_op(RenderOp::Text {
        origin: (0.0, 0.0),
        run: TextRunRef::Glyphs {
            font: FontId(999),
            size: 14.0,
            glyphs: thing_core::render::IrSpan::EMPTY,
            axes: thing_core::render::IrSpan::EMPTY,
            palette: None,
            synth: 0,
        },
        color: rgba_u8(255, 255, 255, 255),
        shadow: None,
    });
    // Two consecutive SolidRects -> 1 batch
    for x in [10.0, 30.0] {
        ir_mix.push_op(RenderOp::FillRect {
            rect: Rect { x, y: 10.0, w: 12.0, h: 12.0 },
            radii: CornerRadii::ZERO,
            fill: FillPaint::Solid(rgba_u8(200, 100, 50, 255)),
            shadow: None,
        });
    }
    let uri = ir_mix.push_str("asset://ship/radar.png");
    let alt = ir_mix.push_str("Radar");
    ir_mix.push_op(RenderOp::Image {
        rect: Rect { x: 50.0, y: 10.0, w: 32.0, h: 32.0 },
        uri,
        alt,
    });
    let kind = ir_mix.push_str("viewport3d");
    let sid = ir_mix.push_str("tactical_cam");
    ir_mix.push_op(RenderOp::Embed {
        rect: Rect { x: 100.0, y: 10.0, w: 128.0, h: 96.0 },
        slot_kind: kind,
        slot_id: sid,
    });

    {
        let c = compiler
            .compile(&ir_mix, &mut measure, &mut enc, &mut atlas, 1, 0)
            .unwrap();
        assert_eq!(c.frame.batches.len(), 3);
        assert_eq!(c.frame.batches[0].kind, GpuBatchKind::SolidRect);
        assert_eq!(c.frame.batches[0].count, 2);
        assert_eq!(c.frame.batches[1].kind, GpuBatchKind::Image);
        let img = c.frame.image(&c.frame.instances[2]).unwrap();
        assert_eq!(c.frame.str(img.uri), Some("asset://ship/radar.png"));
        assert_eq!(c.frame.str(img.alt), Some("Radar"));
        assert_eq!(c.frame.batches[2].kind, GpuBatchKind::Embed);
        let emb = c.frame.embed(&c.frame.instances[3]).unwrap();
        assert_eq!(c.frame.str(emb.slot_kind), Some("viewport3d"));
        assert_eq!(c.frame.str(emb.slot_id), Some("tactical_cam"));
    }

    // Core::frame Plot (Line + Area emitting Polyline + Polygon) + Image + Embed through GpuFrameCompiler
    let provider_id = "provider.hud".to_string();
    let series_bind = |key: &str| Bind {
        source: StateSource::Record(StateRef {
            provider: Some(provider_id.clone()),
            schema: "gamecult.thing3.test.series.v1".into(),
            key: key.into(),
        }),
        member: path(&["Values"]),
        format: None,
        transform: None,
    };
    let doc = SurfaceDocument {
        provider_id: provider_id.clone(),
        label: seg("hud"),
        version: ver(1),
        title: "hud".into(),
        root: boxed(
            "root",
            vec![
                Node::Plot(PlotNode {
                    common: common("line_plot"),
                    series: series_bind("series_line"),
                    mark: PlotMark::Line,
                    x_min: None,
                    x_max: None,
                    y_min: None,
                    y_max: None,
                    width: None,
                    height: None,
                    on_pointer: None,
                    on_wheel: None,
                    stroke_paint: None,
                    fill_paint: None,
                    stroke_width: None,
                    glow: None,
                    guide_color: None,
                    peak_marker: None,
                    extra_series: None,
                }),
                Node::Plot(PlotNode {
                    common: common("area_plot"),
                    series: series_bind("series_area"),
                    mark: PlotMark::Area,
                    x_min: None,
                    x_max: None,
                    y_min: None,
                    y_max: None,
                    width: None,
                    height: None,
                    on_pointer: None,
                    on_wheel: None,
                    stroke_paint: None,
                    fill_paint: None,
                    stroke_width: None,
                    glow: None,
                    guide_color: None,
                    peak_marker: None,
                    extra_series: None,
                }),
                Node::Image(ImageNode {
                    common: common("img"),
                    catalog: "icons".into(),
                    asset: "icon".into(),
                    fit: ImageFit::Contain,
                    alt: lit_text("Icon"),
                    tooltip_node: None,
                }),
                Node::Embed(EmbedNode {
                    common: common("emb"),
                    slot_kind: "canvas".into(),
                    slot_id: "main".into(),
                    width: non_neg(64.0),
                    height: non_neg(48.0),
                }),
            ],
        ),
        commands: vec![],
        shortcuts: vec![],
        styles: None,
    };

    let mut state = MemState::new();
    state.put(&provider_id, &doc);
    state.put_state(
        &provider_id,
        "series_line",
        &Series {
            values: vec![1.0, 4.0, 2.0, 5.0],
        },
    );
    state.put_state(
        &provider_id,
        "series_area",
        &Series {
            values: vec![0.0, 3.0, 1.0, 4.0],
        },
    );
    state.put(
        &provider_id,
        &AssetCatalog {
            provider_id: provider_id.clone(),
            catalog_id: seg("icons"),
            version: ver(1),
            assets: vec![AssetEntry {
                id: "icon".into(),
                media_type: "image/png".into(),
                uri: "asset://hud/icon.png".into(),
                width: count(32),
                height: count(32),
            }],
        },
    );

    let mut core = Core::new(Config::new("renderer.hud"), Box::new(measure));
    core.show(provider_id, doc.record_key());
    let out = core.frame(
        FrameInput {
            now: Timestamp(0),
            viewport: (320.0, 240.0),
            scale: 1.0,
            events: vec![],
        },
        Ports {
            state: &mut state,
            ids: &mut SeqIds::new(),
        },
    );
    assert!(out.diagnostics.is_empty(), "diags: {:?}", out.diagnostics);

    let core_measure = core.measure_as_mut::<HbGpuMeasure>().unwrap();
    {
        let compiled = compiler
            .compile(&out.ir, core_measure, &mut enc, &mut atlas, 2, 1)
            .unwrap();
        let hbgpu_count = compiled
            .frame
            .batches
            .iter()
            .filter(|b| b.kind == GpuBatchKind::HbGpuDraw)
            .map(|b| b.count)
            .sum::<u32>();
        assert!(hbgpu_count >= 2, "expected both Polyline and Polygon HbGpuDraw instances");
        assert!(compiled
            .frame
            .batches
            .iter()
            .any(|b| b.kind == GpuBatchKind::Image));
        assert!(compiled
            .frame
            .batches
            .iter()
            .any(|b| b.kind == GpuBatchKind::Embed));
    }

    // Batch coalescing boundaries: kind change (Solid -> Gradient -> Solid) and scissor change split batches
    let mut ir_coal = RenderIr::default();
    let cstops = ir_coal.push_stops(&[
        GradientStop {
            offset: 0.0,
            color: rgba_u8(255, 0, 0, 255),
        },
        GradientStop {
            offset: 1.0,
            color: rgba_u8(0, 0, 255, 255),
        },
    ]);
    let cgrad = ir_coal.push_gradient(Gradient {
        kind: GradientKind::Linear {
            start: (0.0, 0.0),
            end: (10.0, 0.0),
        },
        stops: cstops,
    });
    let r = Rect { x: 0.0, y: 0.0, w: 10.0, h: 10.0 };
    let solid = FillPaint::Solid(rgba_u8(1, 2, 3, 255));
    ir_coal.push_op(RenderOp::FillRect { rect: r, radii: CornerRadii::ZERO, fill: solid, shadow: None });
    ir_coal.push_op(RenderOp::FillRect { rect: r, radii: CornerRadii::ZERO, fill: FillPaint::Gradient(cgrad), shadow: None });
    ir_coal.push_op(RenderOp::FillRect { rect: r, radii: CornerRadii::ZERO, fill: solid, shadow: None });
    ir_coal.push_op(RenderOp::ClipPush { rect: r, radii: CornerRadii::ZERO });
    ir_coal.push_op(RenderOp::FillRect { rect: r, radii: CornerRadii::ZERO, fill: solid, shadow: None });
    ir_coal.push_op(RenderOp::ClipPop);
    let coal = compiler
        .compile(&ir_coal, core_measure, &mut enc, &mut atlas, 3, 2)
        .unwrap();
    assert_eq!(coal.frame.batches.len(), 4);
    assert_eq!(coal.frame.batches[0].kind, GpuBatchKind::SolidRect);
    assert_eq!(coal.frame.batches[1].kind, GpuBatchKind::GradientRect);
    assert_eq!(coal.frame.batches[2].kind, GpuBatchKind::SolidRect);
    assert_eq!(coal.frame.batches[3].kind, GpuBatchKind::SolidRect);
    assert_ne!(coal.frame.batches[2].scissor, coal.frame.batches[3].scissor);
}

#[test]
fn stroked_cubic_compiles_with_bounds_and_separates_cache_key_from_fill() {
    let mut measure = HbGpuMeasure::new();
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut atlas = make_atlas(true);
    let mut compiler = GpuFrameCompiler::new();

    let cubic_ops = [
        PathOp::MoveTo { x: 0.0, y: 20.0 },
        PathOp::CubicTo {
            c1x: 10.0,
            c1y: 0.0,
            c2x: 30.0,
            c2y: 40.0,
            x: 40.0,
            y: 20.0,
        },
        PathOp::LineTo { x: 0.0, y: 20.0 },
        PathOp::Close,
    ];
    let stroke = StrokeStyle {
        width: 4.0,
        cap: StrokeCap::Round,
        join: StrokeJoin::Round,
        miter_limit: 4.0,
    };
    let shared_key = Some(0xDEAD_BEEF_CAFE_0001);
    let paint = FillPaint::Solid(rgba_u8(220, 230, 255, 255));

    // Frame 1: filled path with shared_key.
    let mut ir_fill = RenderIr::default();
    let span_fill = ir_fill.push_path_ops(&cubic_ops);
    ir_fill.push_op(RenderOp::Path {
        origin: (10.0, 10.0),
        ops: span_fill,
        cache_key: shared_key,
        fill: Some(paint),
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });
    let compiled_fill = compiler
        .compile(&ir_fill, &mut measure, &mut enc, &mut atlas, 1, 0)
        .expect("filled path compiles");
    assert_eq!(compiled_fill.frame.batches.len(), 1);
    assert_eq!(compiled_fill.frame.batches[0].kind, GpuBatchKind::HbGpuDraw);
    let fill_offset = compiled_fill.frame.instances[0].atlas_offset;

    // Frame 2: stroked path with the SAME cache_key must NOT collide in the atlas!
    let mut ir_stroke = RenderIr::default();
    let span_stroke = ir_stroke.push_path_ops(&cubic_ops);
    ir_stroke.push_op(RenderOp::Path {
        origin: (10.0, 10.0),
        ops: span_stroke,
        cache_key: shared_key,
        fill: None,
        stroke: Some(stroke),
        stroke_paint: Some(paint),
        shadow: None,
    });
    let compiled_stroke = compiler
        .compile(&ir_stroke, &mut measure, &mut enc, &mut atlas, 2, 1)
        .expect("stroked cubic path compiles");
    assert!(!compiled_stroke.atlas_delta.chunks.is_empty());
    assert!(!compiled_stroke.atlas_delta.staging_bytes.is_empty());
    let draw_batch = compiled_stroke
        .frame
        .batches
        .iter()
        .find(|b| b.kind == GpuBatchKind::HbGpuDraw)
        .expect("stroked path emits HbGpuDraw");
    assert_eq!(draw_batch.count, 1);
    let inst = compiled_stroke.frame.instances[draw_batch.start as usize];
    assert_ne!(
        inst.atlas_offset, fill_offset,
        "stroked path sharing cache_key with filled path must occupy distinct atlas blob"
    );
    let p_min = inst.transform.transform_point((inst.bounds[0], inst.bounds[3]));
    let p_max = inst.transform.transform_point((inst.bounds[2], inst.bounds[1]));
    let min_x = p_min.0.min(p_max.0);
    let max_x = p_min.0.max(p_max.0);
    assert!(
        min_x <= 10.0 - 2.0 + 0.25 && max_x >= 50.0 + 2.0 - 0.25,
        "stroked bounds must cover +/- width/2: min_x={min_x}, max_x={max_x}"
    );

    // Frame 3: fill: None, stroke: None, stroke_paint: None compiles Ok and emits 0 draws;
    // fill: None, stroke: Some(_), stroke_paint: None is rejected by IR validation.
    let mut ir_no_fill = RenderIr::default();
    let span_nf = ir_no_fill.push_path_ops(&cubic_ops);
    ir_no_fill.push_op(RenderOp::Path {
        origin: (0.0, 0.0),
        ops: span_nf,
        cache_key: None,
        fill: None,
        stroke: None,
        stroke_paint: None,
        shadow: None,
    });
    let compiled_nf = compiler
        .compile(&ir_no_fill, &mut measure, &mut enc, &mut atlas, 3, 2)
        .expect("fill: None with stroke: None must compile Ok");
    assert!(compiled_nf.frame.batches.is_empty());
    assert!(compiled_nf.atlas_delta.chunks.is_empty());

    let mut ir_invalid_stroke = RenderIr::default();
    let span_is = ir_invalid_stroke.push_path_ops(&cubic_ops);
    ir_invalid_stroke.push_op(RenderOp::Path {
        origin: (0.0, 0.0),
        ops: span_is,
        cache_key: None,
        fill: None,
        stroke: Some(stroke),
        stroke_paint: None,
        shadow: None,
    });
    assert!(matches!(
        compiler.compile(&ir_invalid_stroke, &mut measure, &mut enc, &mut atlas, 4, 3),
        Err(CompileError::InvalidIr(RenderIrError::InvalidStroke(_)))
    ));
}

#[test]
fn simultaneous_path_fill_and_stroke_paint_emits_two_draws_and_single_shadow() {
    use thing_contract::{
        ColorVal, DropShadow as ContractDropShadow, PathLineTo, PathMoveTo,
        PathOp as ContractPathOp, StrokeCap as ContractCap, StrokeJoin as ContractJoin,
        StrokeStyle as ContractStrokeStyle,
    };
    use thing_testkit::build::{fin, path_node, solid, val_f64};

    let measure = HbGpuMeasure::new();
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut atlas = make_atlas(true);
    let mut compiler = GpuFrameCompiler::new();

    let blue = rgba_u8(20, 80, 240, 255);
    let red = rgba_u8(240, 30, 40, 255);
    let shadow = ContractDropShadow {
        offset_x: val_f64(2.0),
        offset_y: val_f64(3.0),
        blur_px: val_f64(4.0),
        color: ColorVal::Rgba(rgba_u8(0, 0, 0, 160)),
    };
    let ops = vec![
        ContractPathOp::MoveTo(PathMoveTo { x: fin(4.0), y: fin(4.0) }),
        ContractPathOp::LineTo(PathLineTo { x: fin(36.0), y: fin(4.0) }),
        ContractPathOp::LineTo(PathLineTo { x: fin(36.0), y: fin(36.0) }),
        ContractPathOp::Close,
    ];
    let stroke = ContractStrokeStyle {
        width: non_neg(3.0),
        cap: ContractCap::Round,
        join: ContractJoin::Round,
        miter_limit: fin(4.0),
    };

    let p_both = path_node(
        "both",
        40.0,
        40.0,
        ops.clone(),
        Some(0x1234_5678),
        Some(solid(ColorVal::Rgba(blue))),
        Some(stroke.clone()),
        Some(solid(ColorVal::Rgba(red))),
        Some(shadow.clone()),
    );
    let p_stroke_only = path_node(
        "stroke-only",
        40.0,
        40.0,
        ops,
        Some(0x8765_4321),
        None,
        Some(stroke),
        Some(solid(ColorVal::Rgba(red))),
        Some(shadow),
    );

    let provider_id = "provider.vec".to_string();
    let doc = SurfaceDocument {
        provider_id: provider_id.clone(),
        label: seg("vec"),
        version: ver(1),
        title: "vec".into(),
        root: boxed("root", vec![p_both, p_stroke_only]),
        commands: vec![],
        shortcuts: vec![],
        styles: None,
    };

    let mut state = MemState::new();
    state.put(&provider_id, &doc);
    let mut core = Core::new(Config::new("renderer.vec"), Box::new(measure));
    core.show(provider_id, doc.record_key());
    let out = core.frame(
        FrameInput {
            now: Timestamp(0),
            viewport: (320.0, 240.0),
            scale: 1.0,
            events: vec![],
        },
        Ports {
            state: &mut state,
            ids: &mut SeqIds::new(),
        },
    );
    assert!(out.diagnostics.is_empty(), "unexpected diagnostics: {:?}", out.diagnostics);

    let mut measure2 = HbGpuMeasure::new();
    let compiled = compiler
        .compile(&out.ir, &mut measure2, &mut enc, &mut atlas, 1, 0)
        .expect("simultaneous fill+stroke_paint compiles");
    let draw_batches: Vec<_> = compiled
        .frame
        .batches
        .iter()
        .filter(|b| b.kind == GpuBatchKind::HbGpuDraw)
        .collect();
    assert!(!draw_batches.is_empty());

    // p_both: 1 shadow (on fill) + 1 fill (blue) + 1 stroke (red) = 3 instances
    // p_stroke_only: 1 shadow (on stroke, because fill is None) + 1 stroke (red) = 2 instances
    let draws: Vec<_> = compiled
        .frame
        .instances
        .iter()
        .filter(|i| (i.flags & GPU_INSTANCE_FLAG_SHADOW) == 0)
        .collect();
    let shadows: Vec<_> = compiled
        .frame
        .instances
        .iter()
        .filter(|i| (i.flags & GPU_INSTANCE_FLAG_SHADOW) != 0)
        .collect();
    assert_eq!(draws.len(), 3, "expected 2 draws for p_both + 1 draw for p_stroke_only");
    assert_eq!(shadows.len(), 2, "expected 1 shadow for p_both (fill only) + 1 shadow for p_stroke_only");

    let fill_inst = draws[0];
    let stroke_inst = draws[1];
    assert_ne!(
        fill_inst.atlas_offset, stroke_inst.atlas_offset,
        "fill and stroke passes must occupy distinct atlas offsets"
    );
    assert_eq!(shadows[0].atlas_offset, fill_inst.atlas_offset, "p_both shadow belongs to fill");
    assert_eq!(shadows[1].atlas_offset, draws[2].atlas_offset, "p_stroke_only shadow belongs to stroke");

    assert!((fill_inst.color[2] - 240.0 / 255.0).abs() < 1e-4 && fill_inst.color[0] < 0.2, "fill must be blue: {:?}", fill_inst.color);
    assert!((stroke_inst.color[0] - 240.0 / 255.0).abs() < 1e-4 && stroke_inst.color[2] < 0.2, "stroke must be red: {:?}", stroke_inst.color);
}

#[test]
fn path_gradient_stroke_paint_packs_gradient_stops_cleanly() {
    use thing_contract::{
        ColorVal, Gradient, GradientKind, GradientStop, LinearGradient, PathLineTo, PathMoveTo,
        PathOp as ContractPathOp, StrokeCap as ContractCap, StrokeJoin as ContractJoin,
        StrokeStyle as ContractStrokeStyle, SurfaceDocument,
    };
    use thing_testkit::build::{fin, path_node};

    let measure = HbGpuMeasure::new();
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut atlas = make_atlas(true);
    let mut compiler = GpuFrameCompiler::new();

    let grad_stroke = thing_contract::FillPaint::Gradient(Gradient {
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
                color: ColorVal::Rgba(rgba_u8(255, 40, 40, 255)),
            },
            GradientStop {
                offset: fin(1.0),
                color: ColorVal::Rgba(rgba_u8(40, 220, 255, 255)),
            },
        ],
    });

    let p = path_node(
        "grad-stroke",
        40.0,
        40.0,
        vec![
            ContractPathOp::MoveTo(PathMoveTo { x: fin(4.0), y: fin(4.0) }),
            ContractPathOp::LineTo(PathLineTo { x: fin(36.0), y: fin(4.0) }),
            ContractPathOp::LineTo(PathLineTo { x: fin(36.0), y: fin(36.0) }),
            ContractPathOp::Close,
        ],
        Some(0xDEAD_BEEF),
        None,
        Some(ContractStrokeStyle {
            width: non_neg(4.0),
            cap: ContractCap::Round,
            join: ContractJoin::Round,
            miter_limit: fin(4.0),
        }),
        Some(grad_stroke),
        None,
    );

    let provider_id = "provider.gradstroke".to_string();
    let doc = SurfaceDocument {
        provider_id: provider_id.clone(),
        label: seg("gs"),
        version: ver(1),
        title: "gs".into(),
        root: boxed("root", vec![p]),
        commands: vec![],
        shortcuts: vec![],
        styles: None,
    };

    let mut state = MemState::new();
    state.put(&provider_id, &doc);
    let mut core = Core::new(Config::new("renderer.gs"), Box::new(measure));
    core.show(provider_id, doc.record_key());
    let out = core.frame(
        FrameInput {
            now: Timestamp(0),
            viewport: (320.0, 240.0),
            scale: 1.0,
            events: vec![],
        },
        Ports {
            state: &mut state,
            ids: &mut SeqIds::new(),
        },
    );
    assert!(out.diagnostics.is_empty(), "unexpected diagnostics: {:?}", out.diagnostics);

    let mut measure2 = HbGpuMeasure::new();
    let compiled = compiler
        .compile(&out.ir, &mut measure2, &mut enc, &mut atlas, 1, 0)
        .expect("gradient stroke_paint compiles");
    let draws: Vec<_> = compiled
        .frame
        .instances
        .iter()
        .filter(|i| (i.flags & GPU_INSTANCE_FLAG_SHADOW) == 0)
        .collect();
    assert_eq!(draws.len(), 1);
    let stroke_inst = draws[0];
    assert_eq!(stroke_inst.data_len, 2);
    assert_ne!(stroke_inst.gradient, [0.0; 4], "gradient coords must be populated");
    let stops = compiled.frame.stops(stroke_inst);
    assert_eq!(stops.len(), 2, "gradient stroke_paint must pack 2 stops cleanly");
}

#[test]
fn two_surfaces_same_caller_cache_key_do_not_collide_in_atlas() {
    use thing_contract::{ColorVal, FillPaint as ContractFill, PathCircle, PathNode, PathOp as ContractPathOp, PathRect, SolidFill};
    use thing_testkit::build::fin;

    let make_surface = |provider_id: &str, label: &str, op: ContractPathOp| -> SurfaceDocument {
        let p = Node::Path(PathNode {
            common: common("shape"),
            width: non_neg(40.0),
            height: non_neg(40.0),
            ops: vec![op],
            cache_key: Some(42),
            fill: Some(ContractFill::Solid(SolidFill {
                color: ColorVal::Rgba(rgba_u8(200, 220, 255, 255)),
            })),
            stroke: None,
            stroke_paint: None,
            shadow: None,
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        });
        SurfaceDocument {
            provider_id: provider_id.into(),
            label: seg(label),
            version: ver(1),
            title: label.into(),
            root: boxed("root", vec![p]),
            commands: vec![],
            shortcuts: vec![],
            styles: None,
        }
    };

    let doc_a = make_surface(
        "provider.a",
        "widget",
        ContractPathOp::Circle(PathCircle {
            cx: fin(20.0),
            cy: fin(20.0),
            r: non_neg(16.0),
            stroke_width: None,
        }),
    );
    let doc_b = make_surface(
        "provider.b",
        "widget",
        ContractPathOp::Rect(PathRect {
            x: fin(4.0),
            y: fin(4.0),
            w: non_neg(32.0),
            h: non_neg(20.0),
            stroke_width: None,
        }),
    );

    let mut state_a = MemState::new();
    state_a.put(&"provider.a".to_string(), &doc_a);
    let mut core_a = Core::new(Config::new("renderer.a"), Box::new(HbGpuMeasure::new()));
    core_a.show("provider.a".to_string(), doc_a.record_key());

    let mut state_b = MemState::new();
    state_b.put(&"provider.b".to_string(), &doc_b);
    let mut core_b = Core::new(Config::new("renderer.b"), Box::new(HbGpuMeasure::new()));
    core_b.show("provider.b".to_string(), doc_b.record_key());

    let out_a = core_a.frame(
        FrameInput { now: Timestamp(0), viewport: (200.0, 200.0), scale: 1.0, events: vec![] },
        Ports { state: &mut state_a, ids: &mut SeqIds::new() },
    );
    let out_b = core_b.frame(
        FrameInput { now: Timestamp(0), viewport: (200.0, 200.0), scale: 1.0, events: vec![] },
        Ports { state: &mut state_b, ids: &mut SeqIds::new() },
    );

    let key_a = out_a.ir.ops.iter().find_map(|op| match op {
        RenderOp::Path { cache_key, .. } => *cache_key,
        _ => None,
    }).expect("path key A");
    let key_b = out_b.ir.ops.iter().find_map(|op| match op {
        RenderOp::Path { cache_key, .. } => *cache_key,
        _ => None,
    }).expect("path key B");
    assert_ne!(key_a, key_b, "RenderOp::Path cache_key must differ per surface");

    let mut measure = HbGpuMeasure::new();
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut atlas = make_atlas(true);
    let mut compiler = GpuFrameCompiler::new();

    let comp_a1 = compiler.compile(&out_a.ir, &mut measure, &mut enc, &mut atlas, 1, 0).unwrap();
    assert!(!comp_a1.atlas_delta.chunks.is_empty());
    let off_a1 = comp_a1.frame.instances[0].atlas_offset;

    let comp_b = compiler.compile(&out_b.ir, &mut measure, &mut enc, &mut atlas, 2, 1).unwrap();
    assert!(!comp_b.atlas_delta.chunks.is_empty(), "surface B must encode its own distinct atlas entry");
    let off_b = comp_b.frame.instances[0].atlas_offset;
    assert_ne!(off_a1, off_b, "surface B must not reuse or overwrite surface A's atlas offset");

    let comp_a2 = compiler.compile(&out_a.ir, &mut measure, &mut enc, &mut atlas, 3, 2).unwrap();
    assert!(comp_a2.atlas_delta.chunks.is_empty(), "surface A entry must still be cached intact");
    assert_eq!(comp_a2.frame.instances[0].atlas_offset, off_a1);
}

#[test]
fn synth_bold_italic_bitmap_emoji_and_colr_default_palette_h8e() {
    use thing_core::layout::{SYNTH_BOLD, SYNTH_ITALIC};
    use thing_core::render::{DropShadow, TextRunRef};
    use thing_hbgpu::{GPU_INSTANCE_FLAG_FAUX_BOLD, GPU_INSTANCE_FLAG_SHADOW};

    let (mut measure, font_id, glyphs) = setup_ubuntu_measure();
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut atlas = make_atlas(true);
    let mut compiler = GpuFrameCompiler::new();

    // 1. SYNTH_BOLD + SYNTH_ITALIC on outline glyph: +0.2125*s shear and FAUX_BOLD flag + stroke_width
    let mut ir = RenderIr::default();
    let g_span = ir.push_glyphs(&[glyphs[0]]);
    let ax_span = ir.push_axes(&[]);
    let sh_idx = ir.push_shadow(DropShadow {
        offset: (2.0, 2.0),
        blur_px: 0.0,
        color: rgba_u8(0, 0, 0, 128),
    });
    ir.push_op(RenderOp::Text {
        origin: (10.0, 40.0),
        run: TextRunRef::Glyphs {
            font: font_id,
            size: 20.0,
            glyphs: g_span,
            axes: ax_span,
            palette: None,
            synth: SYNTH_BOLD | SYNTH_ITALIC,
        },
        color: rgba_u8(255, 255, 255, 255),
        shadow: Some(sh_idx),
    });
    let comp = compiler.compile(&ir, &mut measure, &mut enc, &mut atlas, 1, 0).unwrap();
    assert_eq!(comp.frame.instances.len(), 2);
    let main_inst = comp.frame.instances[1];
    assert_ne!(main_inst.flags & GPU_INSTANCE_FLAG_FAUX_BOLD, 0);
    let s = 20.0 / 1000.0;
    assert!((main_inst.stroke_width - 35.0).abs() < 1e-4);
    assert!((main_inst.transform.c - 0.2125 * s).abs() < 1e-6, "SYNTH_ITALIC must use +0.2125 * s");
    assert_eq!(comp.frame.instances[0].flags & GPU_INSTANCE_FLAG_SHADOW, GPU_INSTANCE_FLAG_SHADOW);

    // 2. Synthetic CBDT BGRA bitmap emoji + shadow -> emits BitmapGlyph, un-premultiplies, and SKIPS shadow
    let be16 = |v: u16| v.to_be_bytes();
    let be32 = |v: u32| v.to_be_bytes();
    let build_sfnt = |tables: &[(&[u8; 4], Vec<u8>)]| -> Vec<u8> {
        let header_len = 12 + tables.len() * 16;
        let mut out = Vec::with_capacity(header_len);
        out.extend_from_slice(&be32(0x0001_0000));
        out.extend_from_slice(&be16(tables.len() as u16));
        out.extend_from_slice(&be16(0));
        out.extend_from_slice(&be16(0));
        out.extend_from_slice(&be16(0));
        let mut off = header_len;
        let mut padded = Vec::new();
        for (tag, data) in tables {
            let mut p = data.clone();
            while !p.len().is_multiple_of(4) {
                p.push(0);
            }
            out.extend_from_slice(*tag);
            out.extend_from_slice(&be32(0));
            out.extend_from_slice(&be32(off as u32));
            out.extend_from_slice(&be32(data.len() as u32));
            off += p.len();
            padded.extend_from_slice(&p);
        }
        out.extend_from_slice(&padded);
        out
    };
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&be32(0x0001_0000));
    head[18..20].copy_from_slice(&be16(1000));
    let mut maxp = Vec::new();
    maxp.extend_from_slice(&be32(0x0000_5000));
    maxp.extend_from_slice(&be16(2));
    let mut cbdt = Vec::new();
    cbdt.extend_from_slice(&be32(0x0003_0000));
    let image_off = cbdt.len() as u32;
    cbdt.extend_from_slice(&[1, 1, 0, 1, 1, 0, 1, 1]);
    cbdt.extend_from_slice(&[64, 0, 0, 128]); // premul BGRA -> straight [0, 0, 128, 128]
    let end_off = cbdt.len() as u32;
    let mut cblc = Vec::new();
    cblc.extend_from_slice(&be32(0x0003_0000));
    cblc.extend_from_slice(&be32(1));
    cblc.extend_from_slice(&be32(56));
    cblc.extend_from_slice(&be32(24));
    cblc.extend_from_slice(&be32(1));
    cblc.extend_from_slice(&be32(0));
    cblc.extend_from_slice(&[0u8; 24]);
    cblc.extend_from_slice(&be16(1));
    cblc.extend_from_slice(&be16(1));
    cblc.push(32);
    cblc.push(32);
    cblc.push(32);
    cblc.push(1);
    cblc.extend_from_slice(&be16(1));
    cblc.extend_from_slice(&be16(1));
    cblc.extend_from_slice(&be32(8));
    cblc.extend_from_slice(&be16(1));
    cblc.extend_from_slice(&be16(6));
    cblc.extend_from_slice(&be32(image_off));
    cblc.extend_from_slice(&be32(0));
    cblc.extend_from_slice(&be32(end_off - image_off));
    let bmp_font_bytes = build_sfnt(&[
        (b"CBDT", cbdt),
        (b"CBLC", cblc),
        (b"head", head),
        (b"maxp", maxp),
    ]);
    let (_, bmp_fid) = measure.register_face_font(&bmp_font_bytes, 0).unwrap();

    let mut bmp_ir = RenderIr::default();
    let bg_span = bmp_ir.push_glyphs(&[Glyph { id: 1, x: 0.0, y: 0.0 }]);
    let bax_span = bmp_ir.push_axes(&[]);
    let bsh_idx = bmp_ir.push_shadow(DropShadow {
        offset: (3.0, 3.0),
        blur_px: 2.0,
        color: rgba_u8(0, 0, 0, 200),
    });
    bmp_ir.push_op(RenderOp::Text {
        origin: (10.0, 32.0),
        run: TextRunRef::Glyphs {
            font: bmp_fid,
            size: 32.0,
            glyphs: bg_span,
            axes: bax_span,
            palette: None,
            synth: 0,
        },
        color: rgba_u8(255, 255, 255, 255),
        shadow: Some(bsh_idx),
    });
    let bmp_comp = compiler
        .compile(&bmp_ir, &mut measure, &mut enc, &mut atlas, 2, 1)
        .unwrap();
    assert_eq!(bmp_comp.frame.batches.len(), 1);
    assert_eq!(bmp_comp.frame.batches[0].kind, GpuBatchKind::BitmapGlyph);
    assert_eq!(bmp_comp.frame.instances.len(), 1, "bitmap emoji must skip drop shadow");
    assert_eq!(bmp_comp.frame.bitmap_uploads.len(), 1);
    assert_eq!(bmp_comp.frame.bitmap_staging, vec![0, 0, 128, 128]);

    // 3. HbGpuAtlas rollback on abort_frame() removes bitmap_cache + pending_bitmap_uploads
    let (bmp_face, _) = measure.font_face(bmp_fid).unwrap();
    atlas.begin_frame(3, 2).unwrap();
    let mut dummy = vec![0u8; 4];
    assert!(atlas.get_or_extract_bitmap_glyph(measure.store(), bmp_face, 1, 64.0).unwrap().is_some());
    atlas.abort_frame();
    atlas.take_pending_bitmaps(&mut vec![], &mut dummy);
    assert!(dummy.is_empty(), "abort_frame must roll back pending_bitmap_staging");
    atlas.begin_frame(4, 3).unwrap();
    assert!(atlas.get_or_extract_bitmap_glyph(measure.store(), bmp_face, 1, 64.0).unwrap().is_some());
    atlas.take_pending_bitmaps(&mut vec![], &mut dummy);
    assert_eq!(dummy, vec![0, 0, 128, 128], "rolled-back bitmap key must re-stage on retry");
}

#[test]
fn polyline_round_cap_and_joins_lower_via_expand_stroke() {
    let (mut measure, _, _) = setup_ubuntu_measure();
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut compiler = GpuFrameCompiler::new();

    let mut compile_polyline = |cap: StrokeCap, join: StrokeJoin, frame_id: u64| {
        let mut atlas = make_atlas(false);
        let total_texels = atlas.config().total_texels;
        let mut ir = RenderIr::default();
        let pts = ir.push_points(&[(20.0, 20.0), (80.0, 20.0), (50.0, 72.0)]);
        ir.push_op(RenderOp::Polyline {
            points: pts,
            width: 10.0,
            cap,
            join,
            color: rgba_u8(255, 255, 255, 255),
        });
        let compiled = compiler
            .compile(&ir, &mut measure, &mut enc, &mut atlas, frame_id, frame_id - 1)
            .unwrap();
        assert_eq!(compiled.frame.batches.len(), 1);
        assert_eq!(compiled.frame.batches[0].kind, GpuBatchKind::HbGpuDraw);
        let inst = compiled.frame.instances[0];
        let mem = read_atlas_texels(&compiled.atlas_delta, total_texels);
        let pts_encoded = decode_draw_curve_points(&mem, inst.atlas_offset);
        (inst, pts_encoded)
    };

    let (butt_bevel_inst, butt_bevel_pts) = compile_polyline(StrokeCap::Butt, StrokeJoin::Bevel, 2);
    let (round_round_inst, round_round_pts) = compile_polyline(StrokeCap::Round, StrokeJoin::Round, 3);
    let (butt_miter_inst, butt_miter_pts) = compile_polyline(StrokeCap::Butt, StrokeJoin::Miter, 4);

    assert_ne!(
        round_round_pts, butt_bevel_pts,
        "StrokeCap::Round + StrokeJoin::Round must produce distinct contour geometry from Butt + Bevel"
    );
    assert_ne!(
        butt_miter_pts, butt_bevel_pts,
        "StrokeJoin::Miter must produce distinct contour geometry from StrokeJoin::Bevel"
    );
    assert_ne!(round_round_inst.transform, butt_bevel_inst.transform);
    assert_ne!(butt_miter_inst.transform, butt_bevel_inst.transform);
}

#[test]
fn h15c_wgsl_uses_l2_aa_norm_and_compiles_rotated_glyphs() {
    use std::f32::consts::FRAC_PI_4;

    let wgsl = include_str!("../shaders/hbgpu.wgsl");
    assert!(
        !wgsl.contains("abs(dpdx_rc) + abs(dpdy_rc)"),
        "hbgpu.wgsl must not use L1 norm for ems_per_px AA width"
    );
    let l2_count = wgsl.matches("length(vec2<f32>(dpdx_rc.x, dpdy_rc.x))").count();
    assert_eq!(l2_count, 2, "both fs_hbgpu_draw and fs_hbgpu_paint must use L2 norm for ems_per_px");

    // Compile RenderOp::TransformPush (45 deg rotation + negative scale) wrapping rect + glyphs + clip.
    let (mut measure, fid, shaped_glyphs) = setup_ubuntu_measure();
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut atlas = make_atlas(true);
    let mut compiler = GpuFrameCompiler::new();

    let mut ir = RenderIr::default();
    let mat = Affine2D::translate(-50.0, -50.0)
        .then(Affine2D::scale(-1.5, 2.0))
        .then(Affine2D::rotate(FRAC_PI_4))
        .then(Affine2D::translate(50.0, 50.0));
    ir.push_op(RenderOp::TransformPush { matrix: mat });
    ir.push_op(RenderOp::ClipPush {
        rect: Rect { x: 10.0, y: 10.0, w: 80.0, h: 80.0 },
        radii: CornerRadii::uniform(4.0),
    });
    ir.push_op(RenderOp::FillRect {
        rect: Rect { x: 10.0, y: 10.0, w: 80.0, h: 80.0 },
        radii: CornerRadii::ZERO,
        fill: FillPaint::Solid(rgba_u8(20, 40, 80, 255)),
        shadow: None,
    });
    let axes = ir.push_axes(&[]);
    let glyphs = ir.push_glyphs(&shaped_glyphs);
    ir.push_op(RenderOp::Text {
        origin: (14.0, 30.0),
        run: TextRunRef::Glyphs {
            font: fid,
            size: 16.0,
            glyphs,
            axes,
            palette: None,
            synth: 0,
        },
        color: rgba_u8(255, 255, 255, 255),
        shadow: None,
    });
    ir.push_op(RenderOp::ClipPop);
    ir.push_op(RenderOp::TransformPop);

    let compiled = compiler
        .compile(&ir, &mut measure, &mut enc, &mut atlas, 1, 0)
        .unwrap();
    assert!(!compiled.frame.batches.is_empty());
    assert!(!compiled.frame.clips.is_empty(), "non-axis-aligned clip must emit GpuClipRect");
    assert!(compiled.frame.instances.iter().all(|inst| inst.transform.a != 1.0 || inst.transform.b != 0.0));
}
