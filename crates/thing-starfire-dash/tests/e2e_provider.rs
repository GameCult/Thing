//! End-to-end integration tests for `thing-starfire-dash` on Thing 3:
//! - `WidgetManifest` schema + ownership + validation
//! - Binary WebSocket handshake stream decoding into `RecordStore` + `Core`
//! - Full `thing-core` layout/IR + `thing-hbgpu::GpuFrameCompiler` rendering on all 3 cards
//! - `Active`/`All` filter toggle (`ButtonNode.active`) & `Hide Done` toggle (`NodeCommon.visible`)
//! - Zero-`0x02`-rebuild Host telemetry updates across 3-tier threshold crossings (`10% -> 85% -> 95%`)
//!   and `0%` arc hiding, with reactive `PathArc.end_rad` + `ColorVal::Bind` + `GpuFrameCompiler`
//! - Native Thing 3 `0ms` `:hover`/`:active`, `CursorIcon::Pointer` -> `HostHints`, and `450ms` `tooltip`
//! - Live loopback HTTP `/healthz` + WebSocket `/ws` and `/ws?mode=widgets` roundtrip

use std::f64::consts::{FRAC_PI_2, TAU};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use thing_contract::wire::ws::{self, Frame};
use thing_contract::{
    Channel, CommandInvocation, CommandRef, DatabaseEntry, EMPTY_PAYLOAD_SCHEMA, Node, Outcome,
    RecordPayload, Rgba, ValString, Version, WIDGET_MANIFEST_KEY, WIDGET_MANIFEST_SCHEMA,
    decode_widget_manifest, validate_widget_manifest, wire,
};
use thing_core::diagnostic::Code;
use thing_core::input::{InputEvent, Modifiers, PointerButton};
use thing_core::port::{Address, Record};
use thing_core::render::{
    FillPaint as IrFillPaint, PathOp as IrPathOp, RenderIr, RenderOp, TextRunRef, balanced,
    validate,
};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, CursorShape, FrameInput, Ports, TOOLTIP_DELAY_MS};
use thing_hbgpu::{
    AtlasConfig, AtlasLayout, AtlasTexelFormat, GpuFrameCompiler, HbGpuAtlas, HbGpuEncoder,
    HbGpuMeasure,
};
use thing_starfire_dash::PROVIDER_ID;
use thing_starfire_dash::collect::demo::DemoGenerator;
use thing_starfire_dash::model::{
    AgentBadge, AgentFilterMode, AgentsWidget, AgyCollection, CollectedAgent, CollectedJob,
    CollectorStatus, GpuInfo, HostCollection, JobState, JobsCollection, JobsWidget, StarfireSource,
    WidgetId,
};
use thing_starfire_dash::provider::StarfireWidgetProvider;
use thing_starfire_dash::server::{ClientHub, serve_listener};
use thing_state::RecordStore;
use thing_testkit::ids::SeqIds;
use tungstenite::protocol::Role;
use tungstenite::{Message, WebSocket};

static UBUNTU_SANS: &[u8] = include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf");

fn new_hb_measure() -> HbGpuMeasure {
    let mut measure = HbGpuMeasure::new();
    measure
        .register_font(UBUNTU_SANS.to_vec(), 400.0, 100.0, 0.0)
        .expect("register bundled variable font");
    measure
}

fn rgba_lit(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    Rgba {
        r: Channel::try_new(r).unwrap(),
        g: Channel::try_new(g).unwrap(),
        b: Channel::try_new(b).unwrap(),
        a: Channel::try_new(a).unwrap(),
    }
}

fn apply_ws_frame(store: &mut RecordStore, core: &mut Core, bytes: &[u8]) {
    let frame = ws::decode(bytes).expect("valid ws frame");
    match frame {
        Frame::SchemaCatalog {
            schema_name,
            members,
        } => {
            store
                .register_schema(schema_name, members)
                .expect("register schema");
        }
        Frame::AdmitContract {
            provider_id,
            schema_name,
            record_key,
            stored_at,
            payload,
        } => {
            let addr = Address {
                provider: provider_id.clone(),
                schema: schema_name,
                key: record_key.clone(),
            };
            store.admit_contract(addr, payload, &stored_at, |record| match record {
                Record::Surface(doc) => {
                    assert_eq!(doc.provider_id, provider_id);
                    assert_eq!(doc.record_key(), record_key);
                    Ok(())
                }
                Record::Result(res) => {
                    assert_eq!(res.record_key(), record_key);
                    Ok(())
                }
                _ => Ok(()),
            });
        }
        Frame::AdmitState {
            provider_id,
            schema_name,
            record_key,
            payload,
        } => {
            let addr = Address {
                provider: provider_id,
                schema: schema_name,
                key: record_key,
            };
            store.admit_registered_state(addr, payload);
        }
        Frame::RemoveRecord {
            provider_id,
            schema_name,
            record_key,
        } => {
            let addr = Address {
                provider: provider_id,
                schema: schema_name,
                key: record_key,
            };
            store.remove(&addr);
        }
        Frame::MountSurface {
            provider_id,
            surface_key,
        } => {
            core.show(provider_id, surface_key);
        }
        Frame::CommandInvocation { .. } => panic!("unexpected inbound 0x10 frame"),
    }
}

fn contains_literal(node: &Node, text: &str) -> bool {
    match node {
        Node::Text(t) => matches!(&t.content, ValString::Const(l) if l.value == text),
        Node::Box(b) => b.children.iter().any(|c| contains_literal(c, text)),
        Node::Button(b) => b.content.iter().any(|c| contains_literal(c, text)),
        Node::Repeat(r) => contains_literal(&r.template, text),
        Node::Overlay(o) => o.children.iter().any(|c| contains_literal(c, text)),
        _ => false,
    }
}

fn find_button_cmd(node: &Node, label: &str) -> Option<(String, Option<String>)> {
    match node {
        Node::Button(b) => {
            if contains_literal(node, label) {
                if let CommandRef::Id(id_ref) = &b.on_activate {
                    let arg = match &b.arg {
                        Some(ValString::Const(c)) => Some(c.value.clone()),
                        _ => None,
                    };
                    return Some((id_ref.id.clone(), arg));
                }
            }
            None
        }
        Node::Box(b) => b.children.iter().find_map(|c| find_button_cmd(c, label)),
        Node::Repeat(r) => find_button_cmd(&r.template, label),
        Node::Overlay(o) => o.children.iter().find_map(|c| find_button_cmd(c, label)),
        _ => None,
    }
}

fn make_ws_cmd(
    surface_key: &str,
    version: Version,
    command: String,
    arg: Option<String>,
    seq: usize,
) -> Vec<u8> {
    let inv = CommandInvocation {
        invocation_id: format!("00000000-0000-4000-8000-{seq:012}"),
        surface_key: surface_key.to_string(),
        surface_version: version,
        command,
        payload: RecordPayload {
            schema: EMPTY_PAYLOAD_SCHEMA.to_string(),
            bytes: vec![],
        },
        captured: Vec::new(),
        client: "renderer.e2e.starfire".to_string(),
        issued_at: "2026-12-30T18:15:00Z".to_string(),
        delegation: None,
        source: "src".to_string(),
        items: Vec::new(),
        arg,
    };
    let (_, payload) = wire::encode_invocation(&inv).unwrap();
    ws::encode(&Frame::CommandInvocation {
        provider_id: PROVIDER_ID.to_string(),
        payload,
    })
    .unwrap()
}

fn compile_with_hbgpu(card_id: &str, ir: &RenderIr) {
    let mut gpu_measure = new_hb_measure();
    let mut enc = HbGpuEncoder::new().expect("HbGpuEncoder");
    let mut atlas = HbGpuAtlas::new(AtlasConfig {
        total_texels: 262_144,
        persistent_texels: 131_072,
        reset_watermark_texels: 114_688,
        layout: AtlasLayout::Linear,
        texel_format: AtlasTexelFormat::Rgba32I,
    })
    .expect("HbGpuAtlas");
    let mut compiler = GpuFrameCompiler::new();
    let compiled = compiler
        .compile(ir, &mut gpu_measure, &mut enc, &mut atlas, 1, 0)
        .unwrap_or_else(|e| panic!("card {card_id} GpuFrameCompiler failed: {e}"));
    assert!(!compiled.frame.instances.is_empty());
}

fn assert_no_glyph_clipping(card_id: &str, ir: &RenderIr, vp: (f32, f32)) {
    let mut clip_stack: Vec<thing_core::layout::Rect> = Vec::new();
    let mut text_count = 0usize;

    for op in &ir.ops {
        match op {
            RenderOp::ClipPush { rect, .. } => {
                let intersected = if let Some(prev) = clip_stack.last() {
                    let x0 = prev.x.max(rect.x);
                    let y0 = prev.y.max(rect.y);
                    let x1 = (prev.x + prev.w).min(rect.x + rect.w);
                    let y1 = (prev.y + prev.h).min(rect.y + rect.h);
                    thing_core::layout::Rect {
                        x: x0,
                        y: y0,
                        w: (x1 - x0).max(0.0),
                        h: (y1 - y0).max(0.0),
                    }
                } else {
                    *rect
                };
                clip_stack.push(intersected);
            }
            RenderOp::ClipPop => {
                clip_stack.pop();
            }
            RenderOp::Text { origin, run, .. } => {
                text_count += 1;
                let (width, font_size) = match *run {
                    TextRunRef::Glyphs { size, glyphs, .. } => {
                        let gs = ir.glyphs(glyphs).unwrap_or(&[]);
                        for g in gs {
                            assert_ne!(
                                g.id, 0,
                                "card {card_id} ({vp:?}): missing glyph (.notdef id=0) at origin {origin:?}"
                            );
                        }
                        let w = if gs.is_empty() {
                            0.0
                        } else {
                            gs.iter().map(|g| g.x).fold(0.0_f32, f32::max) + size * 0.35
                        };
                        (w, size)
                    }
                };

                assert!(
                    origin.0 >= -0.5
                        && origin.0 + width <= vp.0 + 1.0
                        && origin.1 >= -0.5
                        && origin.1 + font_size <= vp.1 + 1.5,
                    "card {card_id} text extent ({:.1}..{:.1}, {:.1}..{:.1}) overflows viewport {:?}",
                    origin.0,
                    origin.0 + width,
                    origin.1,
                    origin.1 + font_size,
                    vp
                );

                if let Some(clip) = clip_stack.last() {
                    assert!(
                        origin.0 >= clip.x - 0.5
                            && origin.0 + width <= clip.x + clip.w + 1.5
                            && origin.1 >= clip.y - 0.5
                            && origin.1 + font_size <= clip.y + clip.h + 1.5,
                        "card {card_id} text extent ({:.1}..{:.1}, {:.1}..{:.1}) clipped by ClipPush {:?}",
                        origin.0,
                        origin.0 + width,
                        origin.1,
                        origin.1 + font_size,
                        clip
                    );
                }
            }
            _ => {}
        }
    }
    assert!(text_count > 0, "card {card_id} emitted zero text runs");
}

fn collect_arc_end_rads_and_gradient_colors(ir: &RenderIr) -> Vec<(f32, Vec<Rgba>)> {
    let mut out = Vec::new();
    for op in &ir.ops {
        if let RenderOp::Path { ops, fill, .. } = op {
            if let Some(slice) = ir.path_ops(ops.clone()) {
                for p in slice {
                    if let IrPathOp::Arc { end_rad, .. } = p {
                        let stop_colors = match fill {
                            Some(IrFillPaint::Gradient(idx)) => ir
                                .gradient(*idx)
                                .and_then(|g| ir.stops(g.stops.clone()))
                                .map(|stops| stops.iter().map(|s| s.color).collect())
                                .unwrap_or_default(),
                            _ => Vec::new(),
                        };
                        out.push((*end_rad, stop_colors));
                    }
                }
            }
        }
    }
    out
}

#[test]
fn e2e_manifest_hbgpu_render_and_zero_rebuild_reactive_telemetry() {
    let mut demo = DemoGenerator::new();
    let initial = demo.next_source(1_798_650_000);
    let mut provider = StarfireWidgetProvider::new(initial).unwrap();

    validate_widget_manifest(PROVIDER_ID, WIDGET_MANIFEST_KEY, provider.manifest()).unwrap();

    let mut store = RecordStore::new();
    let mut core = Core::new(
        Config::new("renderer.e2e.starfire"),
        Box::new(new_hb_measure()),
    );
    let mut ids = SeqIds::new();

    let frames = provider.snapshot_frames().unwrap();
    assert_eq!(frames.len(), 11);

    let mut manifest_bytes = None;
    for bytes in &frames {
        if let Ok(Frame::AdmitState {
            provider_id,
            schema_name,
            record_key,
            payload,
        }) = ws::decode(bytes)
        {
            if schema_name == WIDGET_MANIFEST_SCHEMA && record_key == WIDGET_MANIFEST_KEY {
                manifest_bytes = Some((provider_id, record_key, payload));
            }
        }
        apply_ws_frame(&mut store, &mut core, bytes);
    }

    let (prov_id, rec_key, payload) = manifest_bytes.expect("widget manifest AdmitState");
    let manifest = decode_widget_manifest(&payload).unwrap();
    validate_widget_manifest(&prov_id, &rec_key, &manifest).unwrap();
    assert_eq!(manifest.widgets.len(), 3);

    // Render every card at both canonical Ansuz cell size and 1280x760-scaled cell size.
    for desc in &manifest.widgets {
        for (scale_w, scale_h) in [(246.0f32, 219.0f32), (256.0f32, 232.0f32)] {
            let vp = (
                desc.span.cols.get() as f32 * scale_w,
                desc.span.rows.get() as f32 * scale_h,
            );
            let mut card_core = Core::new(
                Config::new("renderer.e2e.starfire.card"),
                Box::new(new_hb_measure()),
            );
            card_core.show(PROVIDER_ID.to_string(), desc.surface_key.clone());
            let out = card_core.frame(
                FrameInput {
                    now: Timestamp(1_798_650_000_000),
                    viewport: vp,
                    scale: 1.0,
                    events: vec![],
                },
                Ports {
                    state: &mut store,
                    ids: &mut ids,
                },
            );
            assert!(
                out.diagnostics.is_empty(),
                "card {} ({:?}) diagnostics: {:?}",
                desc.id,
                vp,
                out.diagnostics
            );
            assert_eq!(validate(&out.ir), Ok(()));
            assert!(balanced(&out.ir));
            assert_no_glyph_clipping(&desc.id, &out.ir, vp);
            compile_with_hbgpu(&desc.id, &out.ir);
        }
    }

    // 1. Agents Active -> All toggle uses ButtonNode.active without rebuilding SurfaceDocument
    let agents_surf = provider.card_surface(WidgetId::Agents);
    let agents_ver = agents_surf.version();
    let agents_key = agents_surf.surface_key();
    let (cmd_all, arg_all) = find_button_cmd(&agents_surf.document().root, "All").expect("All button");
    let (cmd_active, arg_active) =
        find_button_cmd(&agents_surf.document().root, "Active").expect("Active button");

    assert_eq!(provider.agent_filter(), AgentFilterMode::Active);
    assert_eq!(provider.snapshot().agents.filter_mode, "active");
    assert_eq!(provider.snapshot().agents.rows.len(), 4);

    let d1 = provider
        .handle_invocation_frame(&make_ws_cmd(&agents_key, agents_ver, cmd_all.clone(), arg_all.clone(), 1))
        .unwrap();
    assert_eq!(d1.broadcasts.len(), 1);
    assert!(matches!(
        ws::decode(&d1.broadcasts[0]).unwrap(),
        Frame::AdmitState { schema_name, .. } if schema_name == AgentsWidget::SCHEMA_NAME
    ));
    assert_eq!(provider.agent_filter(), AgentFilterMode::All);
    assert_eq!(provider.snapshot().agents.filter_mode, "all");
    assert_eq!(provider.snapshot().agents.rows.len(), 6);

    // Toggle back to Active
    let d2 = provider
        .handle_invocation_frame(&make_ws_cmd(&agents_key, agents_ver, cmd_active, arg_active, 2))
        .unwrap();
    assert_eq!(provider.agent_filter(), AgentFilterMode::Active);
    assert_eq!(d2.broadcasts.len(), 1);

    // 2. Jobs Hide Done toggle without SurfaceDocument rebuild
    let jobs_surf = provider.card_surface(WidgetId::Jobs);
    let jobs_ver = jobs_surf.version();
    let jobs_key = jobs_surf.surface_key();
    let (cmd_hide_done, arg_hide_done) =
        find_button_cmd(&jobs_surf.document().root, "Hide Done").expect("Hide Done button");
    assert!(!provider.hide_done());
    assert_eq!(provider.snapshot().jobs.rows.len(), 4);

    let d3 = provider
        .handle_invocation_frame(&make_ws_cmd(&jobs_key, jobs_ver, cmd_hide_done, arg_hide_done, 3))
        .unwrap();
    assert_eq!(d3.broadcasts.len(), 1);
    assert!(matches!(
        ws::decode(&d3.broadcasts[0]).unwrap(),
        Frame::AdmitState { schema_name, .. } if schema_name == JobsWidget::SCHEMA_NAME
    ));
    assert!(provider.hide_done());
    assert_eq!(provider.snapshot().jobs.rows.len(), 3);

    // 3. Zero-rebuild Host telemetry updates across 3-tier threshold crossings:
    //    10% (nominal) -> 85% (amber) -> 95% (rose) -> 0% RAM / Disk 91% (GPU->Disk label switch)
    let mut host_core = Core::new(
        Config::new("renderer.e2e.starfire.host"),
        Box::new(new_hb_measure()),
    );
    host_core.show(
        PROVIDER_ID.to_string(),
        provider.card_surface(WidgetId::Host).surface_key(),
    );

    let expected_end_rad = |pct: u8| (-FRAC_PI_2 + (f64::from(pct) / 100.0) * TAU) as f32;
    let host_vp = (246.0f32, 219.0f32);

    let scenarios = [
        (
            10u8,
            Some((820u64, 8_192u64)), // 10% VRAM
            Some(40u8),
            vec![
                (expected_end_rad(10), vec![rgba_lit(0x38, 0xbd, 0xf8, 0xff), rgba_lit(0x3b, 0x82, 0xf6, 0xff)]),
                (expected_end_rad(10), vec![rgba_lit(0x34, 0xd3, 0x99, 0xff), rgba_lit(0x10, 0xb9, 0x81, 0xff)]),
            ],
        ),
        (
            85u8,
            Some((6_964u64, 8_192u64)), // 85% VRAM
            Some(40u8),
            vec![
                (expected_end_rad(85), vec![rgba_lit(0xfb, 0xbf, 0x24, 0xff), rgba_lit(0xf5, 0x9e, 0x0b, 0xff)]),
                (expected_end_rad(85), vec![rgba_lit(0xfb, 0xbf, 0x24, 0xff), rgba_lit(0xf5, 0x9e, 0x0b, 0xff)]),
            ],
        ),
        (
            95u8,
            Some((7_783u64, 8_192u64)), // 95% VRAM
            Some(40u8),
            vec![
                (expected_end_rad(95), vec![rgba_lit(0xfb, 0x71, 0x85, 0xff), rgba_lit(0xe1, 0x1d, 0x48, 0xff)]),
                (expected_end_rad(95), vec![rgba_lit(0xfb, 0x71, 0x85, 0xff), rgba_lit(0xe1, 0x1d, 0x48, 0xff)]),
            ],
        ),
        (
            0u8,
            None, // GPU absent -> Disk 91%, RAM arc hidden by visible=false
            Some(91u8),
            vec![
                (expected_end_rad(91), vec![rgba_lit(0xfb, 0x71, 0x85, 0xff), rgba_lit(0xe1, 0x1d, 0x48, 0xff)]),
            ],
        ),
    ];

    for (tick_idx, (ram_pct, gpu_vram, disk_c, expected_arcs)) in scenarios.into_iter().enumerate() {
        let mut updated = demo.next_source(1_798_650_010 + tick_idx as i64 * 3);
        updated.host.ram_pct = ram_pct;
        updated.host.disk_c_pct = disk_c;
        updated.host.gpu = gpu_vram.map(|(used, total)| GpuInfo {
            name: "NVIDIA GeForce GTX 1070".to_string(),
            util_pct: 55,
            vram_used_mb: used,
            vram_total_mb: total,
            temp_c: Some(68),
        });

        let delta_frames = provider.apply_source(updated).unwrap();
        assert!(!delta_frames.is_empty());
        for raw in &delta_frames {
            match ws::decode(raw).unwrap() {
                Frame::AdmitState { .. } => {}
                other => panic!("telemetry tick must emit ONLY 0x03 AdmitState, got {other:?}"),
            }
            apply_ws_frame(&mut store, &mut host_core, raw);
        }
        assert_eq!(provider.card_surface(WidgetId::Host).version().get(), 1);
        assert_eq!(provider.card_surface(WidgetId::Agents).version().get(), 1);
        assert_eq!(provider.card_surface(WidgetId::Jobs).version().get(), 1);

        let out = host_core.frame(
            FrameInput {
                now: Timestamp(1_798_650_010_000 + tick_idx as i64 * 3_000),
                viewport: host_vp,
                scale: 1.0,
                events: vec![],
            },
            Ports {
                state: &mut store,
                ids: &mut ids,
            },
        );
        let style_invalid_count = out
            .diagnostics
            .iter()
            .filter(|d| d.code == Code::StyleValueInvalid)
            .count();
        assert_eq!(style_invalid_count, 0, "diagnostics: {:?}", out.diagnostics);
        assert!(out.diagnostics.is_empty(), "diagnostics: {:?}", out.diagnostics);
        assert_eq!(validate(&out.ir), Ok(()));
        assert!(balanced(&out.ir));
        assert_no_glyph_clipping("host", &out.ir, host_vp);
        compile_with_hbgpu("host", &out.ir);

        let actual_arcs = collect_arc_end_rads_and_gradient_colors(&out.ir);
        assert_eq!(
            actual_arcs.len(),
            expected_arcs.len(),
            "ram_pct={ram_pct} arc count mismatch: {actual_arcs:?}"
        );
        for ((actual_end, actual_cols), (exp_end, exp_cols)) in
            actual_arcs.iter().zip(expected_arcs.iter())
        {
            assert!(
                (actual_end - exp_end).abs() < 1e-4,
                "ram_pct={ram_pct} end_rad mismatch: got {actual_end}, expected {exp_end}"
            );
            assert_eq!(actual_cols, exp_cols);
        }
    }

    // 4. Native Thing 3 0ms :hover/:active, CursorIcon::Pointer -> HostHints, and 450ms tooltip
    let mut agents_core = Core::new(
        Config::new("renderer.e2e.starfire.agents"),
        Box::new(new_hb_measure()),
    );
    agents_core.show(PROVIDER_ID.to_string(), agents_key.clone());
    let agents_vp = (492.0f32, 438.0f32);
    let f0 = agents_core.frame(
        FrameInput {
            now: Timestamp(100),
            viewport: agents_vp,
            scale: 1.0,
            events: vec![],
        },
        Ports {
            state: &mut store,
            ids: &mut ids,
        },
    );
    assert!(f0.diagnostics.is_empty());
    assert_eq!(agents_core.layout_count(), 1);
    let all_rect = f0
        .ir
        .ops
        .iter()
        .enumerate()
        .find_map(|(idx, op)| match op {
            RenderOp::Text { .. } => None,
            _ => {
                // Find the second button chrome FillRect near the top-right header.
                if let RenderOp::FillRect { rect, .. } = op {
                    if rect.y < 40.0 && rect.x > 300.0 && rect.w < 120.0 && rect.h > 14.0 {
                        // Prefer the rightmost ("All") button by checking subsequent FillRects.
                        let has_later = f0.ir.ops[idx + 1..].iter().any(|later| {
                            matches!(
                                later,
                                RenderOp::FillRect { rect: r2, .. }
                                if r2.y < 40.0 && r2.x > rect.x && r2.w < 120.0 && r2.h > 14.0
                            )
                        });
                        if !has_later {
                            return Some(*rect);
                        }
                    }
                }
                None
            }
        })
        .expect("All button FillRect");

    let all_center = (all_rect.x + all_rect.w / 2.0, all_rect.y + all_rect.h / 2.0);
    let f_hover = agents_core.frame(
        FrameInput {
            now: Timestamp(110),
            viewport: agents_vp,
            scale: 1.0,
            events: vec![InputEvent::PointerMove {
                at: all_center,
                buttons: 0,
                modifiers: Modifiers::default(),
            }],
        },
        Ports {
            state: &mut store,
            ids: &mut ids,
        },
    );
    assert_eq!(agents_core.layout_count(), 1);
    assert_eq!(agents_core.host_hints(None).cursor_shape, CursorShape::Pointer);
    assert!(f_hover.ir.ops.iter().any(|op| matches!(
        op,
        RenderOp::FillRect { fill: IrFillPaint::Solid(c), .. } if *c == rgba_lit(0x28, 0x34, 0x58, 0xff)
    )));

    let f_tip = agents_core.frame(
        FrameInput {
            now: Timestamp(110 + TOOLTIP_DELAY_MS as i64),
            viewport: agents_vp,
            scale: 1.0,
            events: vec![],
        },
        Ports {
            state: &mut store,
            ids: &mut ids,
        },
    );
    assert_eq!(agents_core.layout_count(), 1);
    let tip_bg = Theme::std().color("thing.tooltip.bg").unwrap();
    assert!(f_tip.ir.ops.iter().any(|op| matches!(
        op,
        RenderOp::FillRect { fill: IrFillPaint::Solid(c), .. } if *c == tip_bg
    )));

    let f_down = agents_core.frame(
        FrameInput {
            now: Timestamp(600),
            viewport: agents_vp,
            scale: 1.0,
            events: vec![InputEvent::PointerDown {
                at: all_center,
                button: PointerButton::Primary,
                modifiers: Modifiers::default(),
            }],
        },
        Ports {
            state: &mut store,
            ids: &mut ids,
        },
    );
    assert_eq!(agents_core.layout_count(), 1);
    assert!(f_down.ir.ops.iter().any(|op| matches!(
        op,
        RenderOp::FillRect { fill: IrFillPaint::Solid(c), .. } if *c == rgba_lit(0x3b, 0x4a, 0x7a, 0xff)
    )));

    let f_up = agents_core.frame(
        FrameInput {
            now: Timestamp(610),
            viewport: agents_vp,
            scale: 1.0,
            events: vec![InputEvent::PointerUp {
                at: all_center,
                button: PointerButton::Primary,
                modifiers: Modifiers::default(),
            }],
        },
        Ports {
            state: &mut store,
            ids: &mut ids,
        },
    );
    assert_eq!(f_up.outbound.len(), 1);
    assert_eq!(f_up.outbound[0].command, cmd_all);
    assert_eq!(f_up.outbound[0].arg, arg_all);

    // Provider command dispatch at version 1 succeeds
    let d4 = provider
        .handle_invocation_frame(&make_ws_cmd(&agents_key, agents_ver, cmd_all, arg_all, 4))
        .unwrap();
    let Frame::AdmitContract {
        payload: res_payload,
        ..
    } = ws::decode(&d4.reply).unwrap()
    else {
        panic!("expected CommandResult AdmitContract");
    };
    let decoded_res = wire::decode_result(&res_payload).unwrap();
    assert!(matches!(decoded_res.outcome(), Outcome::Completed(_)));
}

#[test]
fn e2e_http_healthz_and_ws_endpoints_roundtrip() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let source = DemoGenerator::new().next_source(1_798_650_000);
    let provider = Arc::new(Mutex::new(StarfireWidgetProvider::new(source).unwrap()));
    let hub = Arc::new(ClientHub::new());
    let shutdown = Arc::new(AtomicBool::new(false));

    let prov_c = Arc::clone(&provider);
    let hub_c = Arc::clone(&hub);
    let shut_c = Arc::clone(&shutdown);
    let handle = thread::spawn(move || {
        let _ = serve_listener(listener, prov_c, hub_c, shut_c);
    });

    // 1. GET /healthz -> 200 OK "ok\n"
    let mut http = TcpStream::connect(addr).unwrap();
    http.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    http.write_all(b"GET /healthz HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
        .unwrap();
    let mut http_resp = String::new();
    let _ = http.read_to_string(&mut http_resp);
    assert!(http_resp.starts_with("HTTP/1.1 200 OK"));
    assert!(http_resp.ends_with("ok\n"));

    // 2. Both /ws and /ws?mode=widgets emit all 11 WidgetManifest + Surface + State frames
    for path in ["/ws", "/ws?mode=widgets"] {
        let sock = ws_upgrade(addr, path);
        let mut ws = WebSocket::from_raw_socket(sock, Role::Client, None);
        for i in 0..11 {
            let msg = ws.read().unwrap_or_else(|e| panic!("{path} frame {i}: {e}"));
            assert!(matches!(msg, Message::Binary(_)));
        }
        let _ = ws.close(None);
    }

    shutdown.store(true, Ordering::Relaxed);
    let _ = handle.join();
}

fn ws_upgrade(addr: SocketAddr, path: &str) -> TcpStream {
    let mut sock = TcpStream::connect(addr).unwrap();
    sock.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    sock.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    sock.write_all(req.as_bytes()).unwrap();
    sock.flush().unwrap();

    let mut resp = Vec::new();
    let mut b = [0u8; 1];
    while !resp.ends_with(b"\r\n\r\n") {
        let n = sock.read(&mut b).unwrap();
        assert!(n > 0, "unexpected EOF during 101 handshake");
        resp.push(b[0]);
    }
    let resp_str = std::str::from_utf8(&resp).unwrap();
    assert!(resp_str.starts_with("HTTP/1.1 101 "), "got {resp_str}");
    sock
}

#[test]
fn e2e_worst_case_starfire_live_values_zero_clipping() {
    let now_s = 1_798_650_500;
    let long_note =
        "compiling workspace crate thing-native-renderer-shader-pipeline-pass-with-extra-long-note";
    assert!(long_note.len() >= 80);

    let worst_case = StarfireSource {
        observed_at_s: now_s,
        demo: false,
        agy: AgyCollection {
            status: CollectorStatus::Live,
            running_count: 1,
            active_count: 2,
            subagent_count: 1,
            tasks_count: 2,
            agents: vec![
                CollectedAgent {
                    conversation_id: "live-1".to_string(),
                    title: "Starfire Live Integration".to_string(),
                    badge: AgentBadge::Run,
                    is_running: true,
                    is_active: true,
                    is_subagent: false,
                    agent_name: "Hands".to_string(),
                    step_count: 142,
                    last_modified_s: now_s - 5,
                    active_tasks: 2,
                },
                CollectedAgent {
                    conversation_id: "live-2".to_string(),
                    title: "Soul Verification Sweep".to_string(),
                    badge: AgentBadge::Wait,
                    is_running: false,
                    is_active: true,
                    is_subagent: true,
                    agent_name: "Soul".to_string(),
                    step_count: 28,
                    last_modified_s: now_s - 45,
                    active_tasks: 0,
                },
            ],
            note: String::new(),
        },
        jobs: JobsCollection {
            status: CollectorStatus::Live,
            jobs: vec![CollectedJob {
                key: "long-note-job".to_string(),
                label: "Workspace Release Build".to_string(),
                pid: Some(4242),
                state: JobState::Running,
                progress: None,
                total: None,
                unit: None,
                note: Some(long_note.to_string()),
                updated_s: now_s - 12,
                started_s: Some(now_s - 180),
            }],
            corrupt_files: 0,
        },
        host: HostCollection {
            status: CollectorStatus::Live,
            hostname: "Starfire".to_string(),
            cpu_pct: 99,
            ram_used_bytes: (63.8 * 1024.0 * 1024.0 * 1024.0) as u64,
            ram_total_bytes: 64 * 1024 * 1024 * 1024,
            ram_pct: 99,
            disk_c_pct: Some(80),
            disk_d_pct: Some(93),
            disk_f_pct: Some(97),
            gpu: Some(GpuInfo {
                name: "NVIDIA GeForce GTX 1070".to_string(),
                util_pct: 98,
                vram_used_mb: 7_990,
                vram_total_mb: 8_192,
                temp_c: Some(82),
            }),
            top_proc_name: Some("language_server_windows_x64.exe".to_string()),
            top_proc_bytes: (14.7 * 1024.0 * 1024.0 * 1024.0) as u64,
        },
    };

    let provider = StarfireWidgetProvider::new(worst_case).unwrap();
    let snap = provider.snapshot();
    assert_eq!(snap.host.ram_detail, "64/64G");
    assert_eq!(snap.host.second_detail, "8/8G");
    assert_eq!(snap.host.cpu_disk_line, "CPU 99% · C:80 D:93 F:97");
    assert_eq!(snap.host.gpu_line, "GTX 1070 · 98% · 82°C");
    assert!(snap.host.top_proc_line.starts_with("14.7G · "));
    assert_eq!(snap.jobs.rows[0].detail, long_note);

    let mut store = RecordStore::new();
    let mut core = Core::new(
        Config::new("renderer.e2e.worst_case"),
        Box::new(new_hb_measure()),
    );
    let mut ids = SeqIds::new();
    for bytes in provider.snapshot_frames().unwrap() {
        apply_ws_frame(&mut store, &mut core, &bytes);
    }

    for desc in &provider.manifest().widgets {
        let vp = (
            desc.span.cols.get() as f32 * 246.0,
            desc.span.rows.get() as f32 * 219.0,
        );
        let mut card_core = Core::new(
            Config::new("renderer.e2e.worst_case.card"),
            Box::new(new_hb_measure()),
        );
        card_core.show(PROVIDER_ID.to_string(), desc.surface_key.clone());
        let out = card_core.frame(
            FrameInput {
                now: Timestamp(1_798_650_500_000),
                viewport: vp,
                scale: 1.0,
                events: vec![],
            },
            Ports {
                state: &mut store,
                ids: &mut ids,
            },
        );
        assert!(out.diagnostics.is_empty(), "diagnostics: {:?}", out.diagnostics);
        assert_eq!(validate(&out.ir), Ok(()));
        assert!(balanced(&out.ir));
        assert_no_glyph_clipping(&desc.id, &out.ir, vp);
        compile_with_hbgpu(&desc.id, &out.ir);
    }
}
