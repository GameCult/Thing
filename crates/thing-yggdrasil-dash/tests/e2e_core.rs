//! End-to-end integration test feeding `yggdrasil-dash`'s real `wire::ws` binary stream
//! directly into `thing_state::RecordStore` and `thing_core::Core::frame` across 1-col,
//! 2-col, 4-col, and 6-col viewports.

use thing_contract::wire::ws::{self, Frame};
use thing_contract::{
    CommandId, CommandInvocation, CommandRef, DatabaseEntry, Node, NodeId, ProviderId, RecordKey,
    RecordPayload, SchemaId, SurfaceDocument, TextSource, Version, wire,
};
use thing_core::layout::Metrics;
use thing_core::port::{Address, Record};
use thing_core::render::{RenderCommand, balanced};
use thing_core::text::PixelMeasure;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_state::RecordStore;
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_yggdrasil_dash::PROVIDER_ID;
use thing_yggdrasil_dash::collect::demo::DemoGenerator;
use thing_yggdrasil_dash::model::{CardSpan, WidgetId};
use thing_yggdrasil_dash::provider::DashboardProvider;

static UBUNTU_SANS: &[u8] = include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf");

fn apply_ws_frame(store: &mut RecordStore, core: &mut Core, bytes: &[u8]) {
    let frame = ws::decode(bytes).expect("valid ws frame");
    match frame {
        Frame::SchemaCatalog {
            schema_name,
            members,
        } => {
            store
                .register_schema(SchemaId::new(schema_name), members)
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
                provider: ProviderId::new(&provider_id),
                schema: SchemaId::new(&schema_name),
                key: RecordKey::new(&record_key),
            };
            store.admit_contract(addr, payload, &stored_at, |record| match record {
                Record::Surface(doc) => {
                    assert_eq!(doc.provider_id.as_str(), provider_id);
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
                provider: ProviderId::new(provider_id),
                schema: SchemaId::new(schema_name),
                key: RecordKey::new(record_key),
            };
            store.admit_registered_state(addr, payload);
        }
        Frame::RemoveRecord {
            provider_id,
            schema_name,
            record_key,
        } => {
            let addr = Address {
                provider: ProviderId::new(provider_id),
                schema: SchemaId::new(schema_name),
                key: RecordKey::new(record_key),
            };
            store.remove(&addr);
        }
        Frame::MountSurface {
            provider_id,
            surface_key,
        } => {
            core.show(ProviderId::new(provider_id), RecordKey::new(surface_key));
        }
        Frame::CommandInvocation { .. } => panic!("unexpected inbound 0x10 frame"),
    }
}

fn contains_literal(node: &Node, text: &str) -> bool {
    match node {
        Node::Text(t) => matches!(&t.content, TextSource::Literal(l) if l.value == text),
        Node::Box(b) => b.children.iter().any(|c| contains_literal(c, text)),
        Node::Button(b) => b.content.iter().any(|c| contains_literal(c, text)),
        Node::Repeat(r) => contains_literal(&r.template, text),
        Node::Overlay(o) => o.children.iter().any(|c| contains_literal(c, text)),
        _ => false,
    }
}

fn find_button_cmd(node: &Node, label: &str) -> Option<CommandId> {
    match node {
        Node::Button(b) => {
            if contains_literal(node, label) {
                if let CommandRef::Id(id_ref) = &b.on_activate {
                    return Some(id_ref.id.clone());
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

fn find_card_button_cmd(node: &Node, card_title: &str, label: &str) -> Option<CommandId> {
    match node {
        Node::Box(b) => {
            if b.common.id.as_str().contains("card.") && contains_literal(node, card_title) {
                return find_button_cmd(node, label);
            }
            b.children
                .iter()
                .find_map(|c| find_card_button_cmd(c, card_title, label))
        }
        Node::Overlay(o) => o
            .children
            .iter()
            .find_map(|c| find_card_button_cmd(c, card_title, label)),
        _ => None,
    }
}

fn assert_clean_frame(
    core: &mut Core,
    store: &mut RecordStore,
    ids: &mut SeqIds,
    viewport: (f32, f32),
    label: &str,
) {
    let out = core.frame(
        FrameInput {
            now: Timestamp(1_735_416_000_000),
            viewport,
            scale: 1.0,
            events: vec![],
        },
        Ports { state: store, ids },
    );
    assert!(
        out.diagnostics.is_empty(),
        "{label} ({viewport:?}) produced diagnostics: {:?}",
        out.diagnostics
    );
    assert!(
        !out.commands.is_empty(),
        "{label} ({viewport:?}) produced zero render commands"
    );
    assert!(
        balanced(&out.commands),
        "{label} ({viewport:?}) produced unbalanced ClipPush/ClipPop"
    );

    // Collect card borders (cards have height >= 211px for 1x1 or >= 433px for 2-row).
    let mut card_rects = Vec::new();
    for cmd in &out.commands {
        match cmd {
            RenderCommand::StrokeRect { rect, .. } => {
                assert!(
                    rect.x >= -0.5 && rect.x + rect.w <= viewport.0 + 0.5,
                    "{label} ({viewport:?}) StrokeRect horizontal overflow: {rect:?}"
                );
                if rect.h >= 211.0 && rect.w >= 200.0 {
                    card_rects.push(*rect);
                }
            }
            RenderCommand::FillRect { rect, .. } => {
                assert!(
                    rect.x >= -0.5 && rect.x + rect.w <= viewport.0 + 0.5,
                    "{label} ({viewport:?}) FillRect horizontal overflow: {rect:?}"
                );
            }
            RenderCommand::Polygon { points, .. } | RenderCommand::Polyline { points, .. } => {
                for &(px, _) in points {
                    assert!(
                        px >= -0.5 && px <= viewport.0 + 0.5,
                        "{label} ({viewport:?}) Plot vertex x={px} overflows viewport {}",
                        viewport.0
                    );
                }
            }
            _ => {}
        }
    }

    assert!(
        !card_rects.is_empty(),
        "{label} ({viewport:?}) expected at least one rendered bento card"
    );

    // Zero pairwise overlap between bento cards.
    for i in 0..card_rects.len() {
        for j in (i + 1)..card_rects.len() {
            let a = card_rects[i];
            let b = card_rects[j];
            let overlap_x = a.x < b.x + b.w - 0.5 && a.x + a.w > b.x + 0.5;
            let overlap_y = a.y < b.y + b.h - 0.5 && a.y + a.h > b.y + 0.5;
            assert!(
                !(overlap_x && overlap_y),
                "{label} ({viewport:?}) overlapping bento cards: {a:?} vs {b:?}"
            );
        }
    }
}

#[test]
fn e2e_wire_ws_into_thing_core_bento() {
    let mut demo = DemoGenerator::new();
    let mut provider = DashboardProvider::new(demo.next_source(1_735_416_000)).unwrap();

    let mut store = RecordStore::new();
    let mut core = Core::new(
        Config::new(Metrics::Pixels, "renderer.e2e"),
        Box::new(FixedMeasure::pixels()),
    );
    let mut ids = SeqIds::new();

    for bytes in provider.snapshot_frames().unwrap() {
        apply_ws_frame(&mut store, &mut core, &bytes);
    }

    let viewports = [
        ("1-col-narrow", (360.0, 800.0)),
        ("2-col-medium", (640.0, 900.0)),
        ("4-col-wide", (1240.0, 900.0)),
        ("6-col-ultrawide", (1800.0, 1000.0)),
    ];
    for (name, vp) in viewports {
        assert_clean_frame(&mut core, &mut store, &mut ids, vp, name);
    }

    // Cycle Traffic 2x1 -> 1x2 -> 2x2 -> 1x1 via real 0x10 wire frames, verifying live re-Tetris on v2+
    assert_eq!(provider.layout().span(WidgetId::Traffic), CardSpan::S2x1);
    for (btn_label, expected_span, expected_ver) in [
        ("Size 2x1", CardSpan::S1x2, 2),
        ("Size 1x2", CardSpan::S2x2, 3),
        ("Size 2x2", CardSpan::S1x1, 4),
    ] {
        let cmd = find_card_button_cmd(
            &provider.surface_document().root,
            WidgetId::Traffic.title(),
            btn_label,
        )
        .unwrap();
        let inv = CommandInvocation {
            invocation_id: format!("00000000-0000-4000-8000-00000000000{expected_ver}"),
            surface_key: provider.surface_key(),
            surface_version: provider.version(),
            command: cmd,
            payload: RecordPayload {
                schema: SchemaId::new("gamecult.thing.empty.v1"),
                bytes: vec![0x90],
            },
            captured: vec![],
            client: "renderer.e2e".to_string(),
            issued_at: "2026-12-28T20:00:00Z".to_string(),
            delegation: None,
            source: NodeId::new("src"),
            items: vec![],
        };
        let (_, payload) = wire::encode_invocation(&inv).unwrap();
        let ws_inv = ws::encode(&Frame::CommandInvocation {
            provider_id: PROVIDER_ID.to_string(),
            payload,
        })
        .unwrap();

        let disp = provider.handle_invocation_frame(&ws_inv).unwrap();
        assert_eq!(provider.version(), Version::new(expected_ver).unwrap());
        assert_eq!(provider.layout().span(WidgetId::Traffic), expected_span);

        // Apply CommandResult reply first, then broadcasts (AdmitContract vN + AdmitState diffs)
        assert!(matches!(
            ws::decode(&disp.reply).unwrap(),
            Frame::AdmitContract { schema_name, .. } if schema_name == thing_contract::CommandResult::SCHEMA_NAME
        ));
        assert!(matches!(
            ws::decode(&disp.broadcasts[0]).unwrap(),
            Frame::AdmitContract { schema_name, .. } if schema_name == SurfaceDocument::SCHEMA_NAME
        ));

        apply_ws_frame(&mut store, &mut core, &disp.reply);
        for b in &disp.broadcasts {
            apply_ws_frame(&mut store, &mut core, b);
        }
    }

    // Now Traffic is 1x1 (including PlotMark::Area inside 280px 1x1 card): assert zero overflow & zero diags
    for (name, vp) in viewports {
        assert_clean_frame(
            &mut core,
            &mut store,
            &mut ids,
            vp,
            &format!("after-1x1-{name}"),
        );
    }

    // Verify PixelMeasure with real bundled UbuntuSans font also frames cleanly with zero diagnostics
    let mut px_measure = PixelMeasure::new();
    px_measure
        .register_font(UBUNTU_SANS.to_vec(), 400.0, 100.0, 0.0)
        .expect("register bundled font");
    let mut real_core = Core::new(
        Config::new(Metrics::Pixels, "renderer.e2e.pixel"),
        Box::new(px_measure),
    );
    let mut real_store = RecordStore::new();
    for bytes in provider.snapshot_frames().unwrap() {
        apply_ws_frame(&mut real_store, &mut real_core, &bytes);
    }
    assert_clean_frame(
        &mut real_core,
        &mut real_store,
        &mut ids,
        (1240.0, 900.0),
        "pixel-measure-wide",
    );
}

#[test]
fn e2e_pixel_measure_zero_text_overlap_and_hole_free_4x3() {
    let mut demo = DemoGenerator::new();
    let provider = DashboardProvider::new(demo.next_source(1_735_416_000)).unwrap();

    let mut px_measure = PixelMeasure::new();
    px_measure
        .register_font(UBUNTU_SANS.to_vec(), 400.0, 100.0, 0.0)
        .expect("register bundled font");
    let mut core = Core::new(
        Config::new(Metrics::Pixels, "renderer.e2e.pixel.overlap"),
        Box::new(px_measure),
    );
    let mut store = RecordStore::new();
    let mut ids = SeqIds::new();
    for bytes in provider.snapshot_frames().unwrap() {
        apply_ws_frame(&mut store, &mut core, &bytes);
    }

    // Verify outer root has zero scroll (max_scroll == None / 0) via thing_core::layout directly.
    let limits = thing_core::resolve::Limits::default();
    let resolution = thing_core::resolve::resolve(provider.surface_document(), &store, &limits);
    let resolved = resolution.tree.expect("resolve surface");
    let mut binder = thing_core::bind::Binder::new(limits);
    let mut ledger = thing_core::port::Ledger::new();
    binder.bind(resolved, &mut store, &mut ledger);
    let bound = binder.tree(&provider.surface_key()).expect("bound").clone();
    let mut layout_measure = PixelMeasure::new();
    layout_measure
        .register_font(UBUNTU_SANS.to_vec(), 400.0, 100.0, 0.0)
        .expect("register bundled font");
    for vp in [(1280.0_f32, 760.0_f32), (1920.0_f32, 1080.0_f32)] {
        let laid = thing_core::layout::layout(
            &bound,
            &thing_core::layout::LayoutFrame {
                viewport: vp,
                scale: 1.0,
                metrics: Metrics::Pixels,
            },
            &mut layout_measure,
        )
        .expect("layout");
        for node in &laid.nodes {
            assert!(
                node.max_scroll.is_none() || node.max_scroll == Some((0.0, 0.0)),
                "unexpected scroll on {:?} at {vp:?}: {:?}",
                node.id,
                node.max_scroll
            );
        }
        let root_node = &laid.nodes[0];
        assert_eq!(root_node.max_scroll, None, "outer root must not scroll at {vp:?}");

        let out = core.frame(
            FrameInput {
                now: Timestamp(1_735_416_000_000),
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
            "diagnostics at {vp:?}: {:?}",
            out.diagnostics
        );
        assert!(balanced(&out.commands), "unbalanced clips at {vp:?}");

        let mut card_rects = Vec::new();
        let mut clip_stack: Vec<thing_core::layout::Rect> = Vec::new();
        let mut text_runs: Vec<(f32, f32, f32)> = Vec::new(); // (x0, x1, y)
        for cmd in &out.commands {
            match cmd {
                RenderCommand::ClipPush { rect, .. } => {
                    let clipped = if let Some(prev) = clip_stack.last() {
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
                    clip_stack.push(clipped);
                }
                RenderCommand::ClipPop => {
                    clip_stack.pop();
                }
                RenderCommand::StrokeRect { rect, .. } => {
                    if rect.h >= 211.0 && rect.w >= 200.0 {
                        assert!(
                            rect.y + rect.h <= vp.1 + 0.5,
                            "card {rect:?} overflows viewport height {} at {vp:?}",
                            vp.1
                        );
                        card_rects.push(*rect);
                    }
                }
                RenderCommand::Text { origin, run, .. } => {
                    let width = match run {
                        thing_core::layout::Run::Glyphs { size, glyphs, .. } => glyphs
                            .iter()
                            .map(|g| g.x)
                            .fold(0.0_f32, f32::max)
                            + size * 0.5,
                        thing_core::layout::Run::Cells { text, .. } => {
                            text.as_str().chars().count() as f32 * 8.0
                        }
                    };
                    let x0 = origin.0;
                    let x1 = origin.0 + width.max(4.0);
                    let y0 = origin.1;
                    let y1 = origin.1 + 12.0;
                    if let Some(active_clip) = clip_stack.last() {
                        if active_clip.w <= 0.0
                            || active_clip.h <= 0.0
                            || x1 <= active_clip.x
                            || x0 >= active_clip.x + active_clip.w
                            || y1 <= active_clip.y
                            || y0 >= active_clip.y + active_clip.h
                        {
                            continue;
                        }
                    }
                    text_runs.push((x0, x1, y0));
                }
                _ => {}
            }
        }

        assert_eq!(card_rects.len(), 6, "expected all 6 bento cards at {vp:?}");

        // Check zero vertical overlap inside every card whenever two text runs share horizontal X overlap.
        for (card_idx, card) in card_rects.iter().enumerate() {
            let mut inside: Vec<(f32, f32, f32)> = text_runs
                .iter()
                .copied()
                .filter(|&(x0, _, y)| {
                    x0 >= card.x - 0.5
                        && x0 <= card.x + card.w + 0.5
                        && y >= card.y - 0.5
                        && y <= card.y + card.h + 0.5
                })
                .collect();
            inside.sort_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.0.total_cmp(&b.0)));

            for i in 0..inside.len() {
                for j in (i + 1)..inside.len() {
                    let (ax0, ax1, ay) = inside[i];
                    let (bx0, bx1, by) = inside[j];
                    let overlap_x = ax0 < bx1 - 0.5 && bx0 < ax1 - 0.5;
                    if overlap_x {
                        assert!(
                            by >= ay + 12.0,
                            "vertical text overlap in card #{card_idx} ({card:?}) at {vp:?}: runA=({ax0:.1}..{ax1:.1}, y={ay:.1}) vs runB=({bx0:.1}..{bx1:.1}, y={by:.1})"
                        );
                    }
                }
            }
        }
    }
}
