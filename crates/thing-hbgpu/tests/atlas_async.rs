use std::path::PathBuf;
use thing_hbgpu::{
    AtlasConfig, AtlasError, AtlasLayout, AtlasTexelFormat, BeginFrameOutcome, FontTag,
    HbFontStore, HbGpuAtlas, HbGpuEncoder, PathCmd, TextDir,
};

fn load_repo_font(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../Resources/Fonts")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

fn rect_cmd(w: f32) -> [PathCmd; 1] {
    [PathCmd::Rect {
        x: 0.0,
        y: 0.0,
        w,
        h: 100.0,
        stroke_width: None,
    }]
}

#[test]
fn atlas_config_validation_and_texel_to_2d() {
    assert!(matches!(
        HbGpuAtlas::new(AtlasConfig {
            total_texels: 0,
            persistent_texels: 0,
            reset_watermark_texels: 0,
            layout: AtlasLayout::Linear,
            texel_format: AtlasTexelFormat::Rgba16I,
        }),
        Err(AtlasError::InvalidConfig(_))
    ));

    // total_texels * 16 > u32::MAX
    assert!(matches!(
        HbGpuAtlas::new(AtlasConfig {
            total_texels: 300_000_000,
            persistent_texels: 0,
            reset_watermark_texels: 0,
            layout: AtlasLayout::Linear,
            texel_format: AtlasTexelFormat::Rgba32I,
        }),
        Err(AtlasError::InvalidConfig(_))
    ));

    // persistent > total
    assert!(matches!(
        HbGpuAtlas::new(AtlasConfig {
            total_texels: 1024,
            persistent_texels: 2048,
            reset_watermark_texels: 0,
            layout: AtlasLayout::Linear,
            texel_format: AtlasTexelFormat::Rgba16I,
        }),
        Err(AtlasError::InvalidConfig(_))
    ));

    // watermark > persistent
    assert!(matches!(
        HbGpuAtlas::new(AtlasConfig {
            total_texels: 1024,
            persistent_texels: 512,
            reset_watermark_texels: 600,
            layout: AtlasLayout::Linear,
            texel_format: AtlasTexelFormat::Rgba16I,
        }),
        Err(AtlasError::InvalidConfig(_))
    ));

    // Tex2D non-pow2
    assert!(matches!(
        HbGpuAtlas::new(AtlasConfig {
            total_texels: 900,
            persistent_texels: 0,
            reset_watermark_texels: 0,
            layout: AtlasLayout::Tex2D { width: 300 },
            texel_format: AtlasTexelFormat::Rgba16I,
        }),
        Err(AtlasError::InvalidConfig(_))
    ));

    // Tex2D indivisible
    assert!(matches!(
        HbGpuAtlas::new(AtlasConfig {
            total_texels: 1500,
            persistent_texels: 0,
            reset_watermark_texels: 0,
            layout: AtlasLayout::Tex2D { width: 1024 },
            texel_format: AtlasTexelFormat::Rgba16I,
        }),
        Err(AtlasError::InvalidConfig(_))
    ));

    let linear = HbGpuAtlas::new(AtlasConfig {
        total_texels: 4096,
        persistent_texels: 2048,
        reset_watermark_texels: 1536,
        layout: AtlasLayout::Linear,
        texel_format: AtlasTexelFormat::Rgba16I,
    })
    .unwrap();
    assert_eq!(linear.texel_to_2d(0), Ok((0, 0)));
    assert_eq!(linear.texel_to_2d(4095), Ok((4095, 0)));
    assert_eq!(
        linear.texel_to_2d(4096),
        Err(AtlasError::OutOfBounds {
            offset: 4096,
            total_texels: 4096
        })
    );

    let tex2d = HbGpuAtlas::new(AtlasConfig {
        total_texels: 4096,
        persistent_texels: 2048,
        reset_watermark_texels: 1536,
        layout: AtlasLayout::Tex2D { width: 1024 },
        texel_format: AtlasTexelFormat::Rgba32I,
    })
    .unwrap();
    assert_eq!(tex2d.texel_to_2d(1023), Ok((1023, 0)));
    assert_eq!(tex2d.texel_to_2d(1024), Ok((0, 1)));
    assert_eq!(tex2d.texel_to_2d(2053), Ok((5, 2)));
    assert_eq!(
        tex2d.texel_to_2d(4096),
        Err(AtlasError::OutOfBounds {
            offset: 4096,
            total_texels: 4096
        })
    );
}

#[test]
fn rgba16i_and_rgba32i_sign_extension_and_tex2d_row_splits() {
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut raw_i16 = Vec::new();
    enc.encode_path(
        1000,
        &[PathCmd::Rect {
            x: -300.0,
            y: -200.0,
            w: 600.0,
            h: 400.0,
            stroke_width: None,
        }],
        &mut raw_i16,
    )
    .unwrap();
    assert!(raw_i16.iter().any(|&v| v < 0), "expected negative i16 lane");

    let mut a16 = HbGpuAtlas::new(AtlasConfig {
        total_texels: 4096,
        persistent_texels: 4096,
        reset_watermark_texels: 4096,
        layout: AtlasLayout::Linear,
        texel_format: AtlasTexelFormat::Rgba16I,
    })
    .unwrap();
    let mut a32 = HbGpuAtlas::new(AtlasConfig {
        total_texels: 4096,
        persistent_texels: 4096,
        reset_watermark_texels: 4096,
        layout: AtlasLayout::Linear,
        texel_format: AtlasTexelFormat::Rgba32I,
    })
    .unwrap();

    a16.begin_frame(1, 0).unwrap();
    a32.begin_frame(1, 0).unwrap();

    let cmd = [PathCmd::Rect {
        x: -300.0,
        y: -200.0,
        w: 600.0,
        h: 400.0,
        stroke_width: None,
    }];
    let b16 = a16
        .get_or_encode_static_path(&mut enc, 1, 1000, &cmd)
        .unwrap()
        .unwrap();
    let b32 = a32
        .get_or_encode_static_path(&mut enc, 1, 1000, &cmd)
        .unwrap()
        .unwrap();
    assert_eq!(b16.texel_len, b32.texel_len);

    let d16 = a16.drain_delta();
    let d32 = a32.drain_delta();
    assert_eq!(d16.staging_bytes.len(), (b16.texel_len as usize) * 8);
    assert_eq!(d32.staging_bytes.len(), (b32.texel_len as usize) * 16);

    for (c16, c32) in d16
        .staging_bytes
        .chunks_exact(2)
        .zip(d32.staging_bytes.chunks_exact(4))
    {
        let v16 = i16::from_le_bytes([c16[0], c16[1]]);
        let v32 = i32::from_le_bytes([c32[0], c32[1], c32[2], c32[3]]);
        assert_eq!(v32, v16 as i32);
    }

    // Tex2D row-split test across width = 1024
    let mut tex2d = HbGpuAtlas::new(AtlasConfig {
        total_texels: 4096,
        persistent_texels: 4096,
        reset_watermark_texels: 4096,
        layout: AtlasLayout::Tex2D { width: 1024 },
        texel_format: AtlasTexelFormat::Rgba32I,
    })
    .unwrap();
    tex2d.begin_frame(1, 0).unwrap();

    let mut total_texels_allocated = 0u32;
    let mut key = 0u64;
    while total_texels_allocated < 2100 {
        key += 1;
        let b = tex2d
            .get_or_encode_static_path(&mut enc, key, 1000, &rect_cmd(100.0 + key as f32))
            .unwrap()
            .unwrap();
        total_texels_allocated += b.texel_len;
    }

    let (chunks, staging_len) = {
        let delta = tex2d.drain_delta();
        (delta.chunks.to_vec(), delta.staging_bytes.len())
    };
    assert!(chunks.len() > key as usize, "expected row-split chunks");
    for c in chunks {
        let (_, row_start) = tex2d.texel_to_2d(c.dst_texel_offset).unwrap();
        let (_, row_end) = tex2d
            .texel_to_2d(c.dst_texel_offset + c.texel_len - 1)
            .unwrap();
        assert_eq!(row_start, row_end, "chunk crossed Tex2D row boundary");
        assert_eq!(c.byte_len, c.texel_len * 16);
        let end = (c.byte_offset + c.byte_len) as usize;
        assert!(end <= staging_len);
    }
}

#[test]
fn frame_guards_monotonicity_watermark_blob_too_large_and_reset_latch() {
    let ubuntu_vf = load_repo_font("UbuntuSans[wdth,wght].ttf");
    let mut store = HbFontStore::new();
    let face = store.register_face(&ubuntu_vf, 0).unwrap();
    let mut shaped = Vec::new();
    store
        .shape_utf8(
            face,
            &[],
            "A ",
            TextDir::Ltr,
            FontTag(*b"Latn"),
            &[],
            &mut shaped,
        )
        .unwrap();
    let gid_a = shaped[0].glyph_id;
    let gid_space = shaped[1].glyph_id;

    let mut enc = HbGpuEncoder::new().unwrap();

    // FrameNotStarted before first begin_frame
    let mut atlas = HbGpuAtlas::new(AtlasConfig {
        total_texels: 512,
        persistent_texels: 256,
        reset_watermark_texels: 200,
        layout: AtlasLayout::Linear,
        texel_format: AtlasTexelFormat::Rgba16I,
    })
    .unwrap();
    assert_eq!(
        atlas.get_or_encode_glyph(&mut store, &mut enc, face, gid_a, &[]),
        Err(AtlasError::FrameNotStarted)
    );
    assert_eq!(
        atlas.get_or_encode_paint_glyph(&mut store, &mut enc, face, gid_a, &[], 0),
        Err(AtlasError::FrameNotStarted)
    );
    assert_eq!(
        atlas.get_or_encode_static_path(&mut enc, 1, 1000, &rect_cmd(100.0)),
        Err(AtlasError::FrameNotStarted)
    );
    assert_eq!(
        atlas.allocate_dynamic_path(&mut enc, 1000, &rect_cmd(100.0)),
        Err(AtlasError::FrameNotStarted)
    );

    // Monotonicity checks
    assert_eq!(
        atlas.begin_frame(1, 2),
        Err(AtlasError::CompletedAheadOfFrame {
            frame_id: 1,
            completed_frame_id: 2
        })
    );
    assert_eq!(
        atlas.begin_frame(1, 0),
        Ok(BeginFrameOutcome::Active { epoch: 1 })
    );
    assert_eq!(
        atlas.begin_frame(1, 0),
        Err(AtlasError::NonMonotonicFrameId { prev: 1, got: 1 })
    );
    assert_eq!(
        atlas.begin_frame(2, 1),
        Ok(BeginFrameOutcome::Active { epoch: 1 })
    );
    assert_eq!(
        atlas.begin_frame(3, 0),
        Err(AtlasError::NonMonotonicCompletedFrameId { prev: 1, got: 0 })
    );

    // BlobTooLarge checked BEFORE PersistentAtlasFull, does NOT trigger PendingReset
    let mut raw = Vec::new();
    enc.encode_path(1000, &rect_cmd(100.0), &mut raw).unwrap();
    let rect_texels = (raw.len() / 4) as u32;
    assert!(rect_texels >= 4);

    let mut tiny_persistent = HbGpuAtlas::new(AtlasConfig {
        total_texels: 100,
        persistent_texels: rect_texels - 1,
        reset_watermark_texels: 0,
        layout: AtlasLayout::Linear,
        texel_format: AtlasTexelFormat::Rgba16I,
    })
    .unwrap();
    assert_eq!(
        tiny_persistent.begin_frame(1, 0),
        Ok(BeginFrameOutcome::Active { epoch: 1 })
    );
    // Soul L5: drain_delta on empty frame with reset_watermark_texels == 0 must NOT enter PendingReset
    assert!(!tiny_persistent.drain_delta().full_reset);
    assert_eq!(
        tiny_persistent.begin_frame(2, 0),
        Ok(BeginFrameOutcome::Active { epoch: 1 })
    );
    assert_eq!(
        tiny_persistent.get_or_encode_static_path(&mut enc, 1, 1000, &rect_cmd(100.0)),
        Err(AtlasError::BlobTooLarge {
            texels: rect_texels,
            cap: rect_texels - 1
        })
    );
    // Must STILL be Active on frame 3!
    assert_eq!(
        tiny_persistent.begin_frame(3, 0),
        Ok(BeginFrameOutcome::Active { epoch: 1 })
    );

    // PersistentAtlasFull + ResetPending across all allocators + latched full_reset across double begin_frame
    let mut exact = HbGpuAtlas::new(AtlasConfig {
        total_texels: 100,
        persistent_texels: rect_texels + 1,
        reset_watermark_texels: rect_texels + 1,
        layout: AtlasLayout::Linear,
        texel_format: AtlasTexelFormat::Rgba16I,
    })
    .unwrap();
    exact.begin_frame(1, 0).unwrap();
    let first = exact
        .get_or_encode_static_path(&mut enc, 10, 1000, &rect_cmd(100.0))
        .unwrap()
        .unwrap();
    assert_eq!(first.epoch, 1);
    assert_eq!(first.atlas_offset, 0);

    // Space glyph returns Ok(None) cleanly
    assert_eq!(
        exact
            .get_or_encode_glyph(&mut store, &mut enc, face, gid_space, &[])
            .unwrap(),
        None
    );

    // Second persistent path overflows persistent_texels -> PersistentAtlasFull, retiring_epoch=1, wait=1
    assert_eq!(
        exact.get_or_encode_static_path(&mut enc, 11, 1000, &rect_cmd(120.0)),
        Err(AtlasError::PersistentAtlasFull {
            needed: rect_texels,
            free: 1,
            retiring_epoch: 1,
            wait_for_frame_id: 1
        })
    );
    // Already-cached hit STILL renders cleanly during frame 1!
    assert_eq!(
        exact
            .get_or_encode_static_path(&mut enc, 10, 1000, &rect_cmd(100.0))
            .unwrap()
            .unwrap(),
        first
    );
    let _ = exact.drain_delta();

    // Frame 2 with completed_frame_id = 0 (< wait_for_frame_id 1) -> ResetPending!
    assert_eq!(
        exact.begin_frame(2, 0),
        Err(AtlasError::ResetPending {
            retiring_epoch: 1,
            wait_for_frame_id: 1,
            completed_frame_id: 0
        })
    );
    // All allocators must reject with ResetPending when !current_frame_active
    assert!(matches!(
        exact.get_or_encode_glyph(&mut store, &mut enc, face, gid_a, &[]),
        Err(AtlasError::ResetPending { .. })
    ));
    assert!(matches!(
        exact.get_or_encode_paint_glyph(&mut store, &mut enc, face, gid_a, &[], 0),
        Err(AtlasError::ResetPending { .. })
    ));
    assert!(matches!(
        exact.get_or_encode_static_path(&mut enc, 10, 1000, &rect_cmd(100.0)),
        Err(AtlasError::ResetPending { .. })
    ));
    assert!(matches!(
        exact.allocate_dynamic_path(&mut enc, 1000, &rect_cmd(100.0)),
        Err(AtlasError::ResetPending { .. })
    ));

    // Frame 3 completes frame 1 -> Reset { new_epoch: 2 }!
    assert_eq!(
        exact.begin_frame(3, 1),
        Ok(BeginFrameOutcome::Reset { new_epoch: 2 })
    );
    // Do NOT call drain_delta() yet; call begin_frame(4, 3) -> full_reset must remain latched!
    assert_eq!(
        exact.begin_frame(4, 3),
        Ok(BeginFrameOutcome::Active { epoch: 2 })
    );
    assert!(exact.drain_delta().full_reset);
    assert!(!exact.drain_delta().full_reset);

    // Dynamic-only atlas (persistent_texels == 0) never enters PendingReset
    let mut dyn_only = HbGpuAtlas::new(AtlasConfig {
        total_texels: 256,
        persistent_texels: 0,
        reset_watermark_texels: 0,
        layout: AtlasLayout::Linear,
        texel_format: AtlasTexelFormat::Rgba16I,
    })
    .unwrap();
    dyn_only.begin_frame(1, 0).unwrap();
    assert!(dyn_only
        .allocate_dynamic_path(&mut enc, 1000, &rect_cmd(100.0))
        .unwrap()
        .is_some());
    assert!(!dyn_only.drain_delta().full_reset);
    assert_eq!(
        dyn_only.begin_frame(2, 1),
        Ok(BeginFrameOutcome::Active { epoch: 1 })
    );

    // Paint glyph caching in HbGpuAtlas
    let mut paint_atlas = HbGpuAtlas::new(AtlasConfig {
        total_texels: 4096,
        persistent_texels: 4096,
        reset_watermark_texels: 4096,
        layout: AtlasLayout::Linear,
        texel_format: AtlasTexelFormat::Rgba16I,
    })
    .unwrap();
    paint_atlas.begin_frame(1, 0).unwrap();
    let p1 = paint_atlas
        .get_or_encode_paint_glyph(&mut store, &mut enc, face, gid_a, &[], 0)
        .unwrap()
        .unwrap();
    let p2 = paint_atlas
        .get_or_encode_paint_glyph(&mut store, &mut enc, face, gid_a, &[], 0)
        .unwrap()
        .unwrap();
    assert_eq!(p1, p2);
    assert!(!paint_atlas.drain_delta().staging_bytes.is_empty());
}

#[test]
fn dynamic_ring_traces_a_and_b_and_zero_texel_guard() {
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut raw = Vec::new();
    enc.encode_path(1000, &rect_cmd(100.0), &mut raw).unwrap();
    let unit = (raw.len() / 4) as u32;
    assert!(unit > 0);

    // Scale ring capacity to exactly 5 * unit (so [0..3u] + [3u..5u] fills ring, wrap [0..2u], then [2u..3u] hits tail==head==3u!)
    let mut atlas = HbGpuAtlas::new(AtlasConfig {
        total_texels: 5 * unit,
        persistent_texels: 0,
        reset_watermark_texels: 0,
        layout: AtlasLayout::Linear,
        texel_format: AtlasTexelFormat::Rgba16I,
    })
    .unwrap();

    // Trace A: 2-frame wrap
    atlas.begin_frame(1, 0).unwrap();
    // Soul L2: zero-texel dynamic path returns Ok(None) and never poisons dyn_in_flight
    assert_eq!(
        atlas
            .allocate_dynamic_path(&mut enc, 1000, &rect_cmd(0.0))
            .unwrap(),
        None
    );

    // f1: 3 units -> [0 .. 3u]
    for i in 0..3u32 {
        let b = atlas
            .allocate_dynamic_path(&mut enc, 1000, &rect_cmd(100.0))
            .unwrap()
            .unwrap();
        assert_eq!(b.atlas_offset, i * unit);
        assert!(b.is_dynamic);
    }

    // f2: 2 units -> [3u .. 5u]
    atlas.begin_frame(2, 0).unwrap();
    for i in 3..5u32 {
        let b = atlas
            .allocate_dynamic_path(&mut enc, 1000, &rect_cmd(100.0))
            .unwrap()
            .unwrap();
        assert_eq!(b.atlas_offset, i * unit);
    }

    // f3 retires f1 (completed=1) -> head advances to 3u; allocates 2 units wrapping to [0 .. 2u]
    atlas.begin_frame(3, 1).unwrap();
    for i in 0..2u32 {
        let b = atlas
            .allocate_dynamic_path(&mut enc, 1000, &rect_cmd(100.0))
            .unwrap()
            .unwrap();
        assert_eq!(b.atlas_offset, i * unit);
    }

    // Trace B: fill-to-head after wrap: [2u .. 3u] -> tail == head == 3u
    let last_slot = atlas
        .allocate_dynamic_path(&mut enc, 1000, &rect_cmd(100.0))
        .unwrap()
        .unwrap();
    assert_eq!(last_slot.atlas_offset, 2 * unit);

    // Next alloc hits tail == head -> DynamicRingFull { free: 0 }!
    assert_eq!(
        atlas.allocate_dynamic_path(&mut enc, 1000, &rect_cmd(100.0)),
        Err(AtlasError::DynamicRingFull {
            needed: unit,
            free: 0
        })
    );
}

#[test]
fn reset_clears_undrained_chunks_and_pending_reset_rejects_same_frame_alloc() {
    let mut enc = HbGpuEncoder::new().unwrap();
    let mut raw = Vec::new();
    enc.encode_path(1000, &rect_cmd(100.0), &mut raw).unwrap();
    let unit = (raw.len() / 4) as u32;
    assert!(unit > 0);

    // 1. Undrained epoch-1 persistent + dynamic chunks must not leak across Reset into epoch 2.
    let mut atlas = HbGpuAtlas::new(AtlasConfig {
        total_texels: 4 * unit,
        persistent_texels: 2 * unit - 1,
        reset_watermark_texels: 2 * unit - 1,
        layout: AtlasLayout::Linear,
        texel_format: AtlasTexelFormat::Rgba16I,
    })
    .unwrap();

    atlas.begin_frame(1, 0).unwrap();
    let p1 = atlas
        .get_or_encode_static_path(&mut enc, 1, 1000, &rect_cmd(100.0))
        .unwrap()
        .unwrap();
    assert_eq!(p1.epoch, 1);
    assert_eq!(p1.atlas_offset, 0);
    let d1 = atlas
        .allocate_dynamic_path(&mut enc, 1000, &rect_cmd(100.0))
        .unwrap()
        .unwrap();
    assert!(d1.is_dynamic);

    // Trigger PendingReset without calling drain_delta() on frame 1.
    assert_eq!(
        atlas.get_or_encode_static_path(&mut enc, 2, 1000, &rect_cmd(100.0)),
        Err(AtlasError::PersistentAtlasFull {
            needed: unit,
            free: unit - 1,
            retiring_epoch: 1,
            wait_for_frame_id: 1,
        })
    );
    // Subsequent persistent alloc in frame 1 while already PendingReset returns ResetPending, not PersistentAtlasFull.
    assert_eq!(
        atlas.get_or_encode_static_path(&mut enc, 3, 1000, &rect_cmd(100.0)),
        Err(AtlasError::ResetPending {
            retiring_epoch: 1,
            wait_for_frame_id: 1,
            completed_frame_id: 0,
        })
    );

    // Frame 2 retires frame 1 -> Reset { new_epoch: 2 } clears stale epoch-1 pending chunks/staging.
    assert_eq!(
        atlas.begin_frame(2, 1),
        Ok(BeginFrameOutcome::Reset { new_epoch: 2 })
    );
    let p2 = atlas
        .get_or_encode_static_path(&mut enc, 4, 1000, &rect_cmd(100.0))
        .unwrap()
        .unwrap();
    assert_eq!(p2.epoch, 2);
    assert_eq!(p2.atlas_offset, 0);

    let delta = atlas.drain_delta();
    assert_eq!(delta.epoch, 2);
    assert!(delta.full_reset);
    assert_eq!(delta.chunks.len(), 1);
    assert_eq!(delta.chunks[0].dst_texel_offset, 0);
    assert_eq!(delta.chunks[0].texel_len, unit);
    assert_eq!(delta.staging_bytes.len(), (unit as usize) * 8);

    // 2. Post-drain watermark transition to PendingReset rejects later same-frame persistent alloc with ResetPending.
    let mut wm = HbGpuAtlas::new(AtlasConfig {
        total_texels: 2 * unit,
        persistent_texels: 2 * unit,
        reset_watermark_texels: unit,
        layout: AtlasLayout::Linear,
        texel_format: AtlasTexelFormat::Rgba16I,
    })
    .unwrap();
    wm.begin_frame(1, 0).unwrap();
    assert!(wm
        .get_or_encode_static_path(&mut enc, 10, 1000, &rect_cmd(100.0))
        .unwrap()
        .is_some());
    let wm_delta = wm.drain_delta();
    assert!(!wm_delta.full_reset);

    assert_eq!(
        wm.get_or_encode_static_path(&mut enc, 11, 1000, &rect_cmd(100.0)),
        Err(AtlasError::ResetPending {
            retiring_epoch: 1,
            wait_for_frame_id: 1,
            completed_frame_id: 0,
        })
    );
    assert_eq!(
        wm.begin_frame(2, 0),
        Err(AtlasError::ResetPending {
            retiring_epoch: 1,
            wait_for_frame_id: 1,
            completed_frame_id: 0,
        })
    );
    assert_eq!(
        wm.begin_frame(3, 1),
        Ok(BeginFrameOutcome::Reset { new_epoch: 2 })
    );
}
