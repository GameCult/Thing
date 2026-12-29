//! End-to-end integration test feeding `yggdrasil-dash`'s real `wire::ws` binary stream
//! directly into `thing_state::RecordStore` and `thing_core::Core::frame` across 1-col,
//! 2-col, 4-col, and 6-col viewports, plus PixelMeasure zero-text-overlap checks for both
//! the default 4x3 layout and monster 3x3 / 2x4 layouts.

use thing_contract::wire::ws::{self, Frame};
use thing_contract::{
    CommandId, CommandInvocation, CommandRef, DatabaseEntry, Node, NodeId, ProviderId, RecordKey,
    RecordPayload, SchemaId, TextSource, Version, wire,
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

fn find_card_box<'a>(node: &'a Node, card_title: &str) -> Option<&'a Node> {
    match node {
        Node::Box(b) => {
            if b.style.grid_column_span.get() > 0
                && b.style.grid_row_span.get() > 0
                && contains_literal(node, card_title)
            {
                return Some(node);
            }
            b.children
                .iter()
                .find_map(|c| find_card_box(c, card_title))
        }
        Node::Overlay(o) => o
            .children
            .iter()
            .find_map(|c| find_card_box(c, card_title)),
        _ => None,
    }
}

fn find_literal_id(node: &Node, text: &str) -> Option<NodeId> {
    match node {
        Node::Text(t) => matches!(&t.content, TextSource::Literal(l) if l.value == text)
            .then(|| t.common.id.clone()),
        Node::Box(b) => b.children.iter().find_map(|c| find_literal_id(c, text)),
        Node::Button(b) => b.content.iter().find_map(|c| find_literal_id(c, text)),
        Node::Repeat(r) => find_literal_id(&r.template, text),
        Node::Overlay(o) => o.children.iter().find_map(|c| find_literal_id(c, text)),
        _ => None,
    }
}

fn find_card_button_cmd(node: &Node, card_title: &str, label: &str) -> Option<CommandId> {
    find_card_box(node, card_title).and_then(|card| find_button_cmd(card, label))
}

fn invoke_card_button(
    provider: &mut DashboardProvider,
    store: &mut RecordStore,
    core: &mut Core,
    widget: WidgetId,
    btn_label: &str,
    seq: usize,
) {
    let cmd = find_card_button_cmd(
        &provider.surface_document().root,
        widget.title(),
        btn_label,
    )
    .unwrap_or_else(|| panic!("missing button {btn_label:?} on card {:?}", widget.title()));
    let inv = CommandInvocation {
        invocation_id: format!("00000000-0000-4000-8000-{seq:012}"),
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
    assert!(matches!(
        ws::decode(&disp.reply).unwrap(),
        Frame::AdmitContract { schema_name, .. } if schema_name == thing_contract::CommandResult::SCHEMA_NAME
    ));
    apply_ws_frame(store, core, &disp.reply);
    for b in &disp.broadcasts {
        apply_ws_frame(store, core, b);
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

    let mut card_rects = Vec::new();
    for cmd in &out.commands {
        match cmd {
            RenderCommand::StrokeRect { rect, .. } => {
                assert!(
                    rect.x >= -0.5 && rect.x + rect.w <= viewport.0 + 0.5,
                    "{label} ({viewport:?}) StrokeRect horizontal overflow: {rect:?}"
                );
                if rect.h >= 209.0 && rect.w >= 200.0 {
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

/// Checks zero text overlap across all visible clipped text runs inside the header bar and
/// every rendered bento card, using each run's actual font size.
fn assert_zero_text_overlap(
    out: &thing_core::FrameOutput,
    viewport: (f32, f32),
    require_within_viewport_y: bool,
    label: &str,
) -> (Vec<thing_core::layout::Rect>, Vec<(f32, f32, f32, f32)>) {
    assert!(
        out.diagnostics.is_empty(),
        "{label} diagnostics at {viewport:?}: {:?}",
        out.diagnostics
    );
    assert!(balanced(&out.commands), "{label} unbalanced clips at {viewport:?}");

    let mut header_rects = Vec::new();
    let mut card_rects = Vec::new();
    let mut clip_stack: Vec<thing_core::layout::Rect> = Vec::new();
    let mut text_runs: Vec<(f32, f32, f32, f32)> = Vec::new();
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
                if rect.h >= 209.0 && rect.w >= 200.0 {
                    if require_within_viewport_y {
                        assert!(
                            rect.y + rect.h <= viewport.1 + 0.5,
                            "{label}: card {rect:?} overflows viewport height {} at {viewport:?}",
                            viewport.1
                        );
                    }
                    card_rects.push(*rect);
                } else if rect.y <= 20.0 && rect.w >= viewport.0 * 0.5 && rect.h >= 24.0 {
                    header_rects.push(*rect);
                }
            }
            RenderCommand::Text { origin, run, .. } => {
                let (width, font_size) = match run {
                    thing_core::layout::Run::Glyphs { size, glyphs, .. } => {
                        for g in glyphs {
                            assert_ne!(
                                g.id, 0,
                                "{label} ({viewport:?}): missing glyph (.notdef id=0) at origin {origin:?}"
                            );
                        }
                        let w = glyphs.iter().map(|g| g.x).fold(0.0_f32, f32::max) + size * 0.5;
                        (w, *size)
                    }
                    thing_core::layout::Run::Cells { text, .. } => {
                        (text.as_str().chars().count() as f32 * 8.0, 12.0)
                    }
                };
                let mut x0 = origin.0;
                let mut x1 = origin.0 + width.max(4.0);
                let y0 = origin.1;
                let y1 = origin.1 + font_size;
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
                    x0 = x0.max(active_clip.x);
                    x1 = x1.min(active_clip.x + active_clip.w);
                    if x1 <= x0 + 0.5 {
                        continue;
                    }
                }
                text_runs.push((x0, x1, y0, font_size));
            }
            _ => {}
        }
    }

    assert!(
        !header_rects.is_empty(),
        "{label}: expected top header bar StrokeRect at {viewport:?}"
    );

    let panels: Vec<(&str, usize, thing_core::layout::Rect)> = header_rects
        .iter()
        .enumerate()
        .map(|(i, r)| ("header", i, *r))
        .chain(card_rects.iter().enumerate().map(|(i, r)| ("card", i, *r)))
        .collect();

    for (kind, idx, panel) in panels {
        let mut inside: Vec<(f32, f32, f32, f32)> = text_runs
            .iter()
            .copied()
            .filter(|&(x0, _, y, _)| {
                x0 >= panel.x - 0.5
                    && x0 <= panel.x + panel.w + 0.5
                    && y >= panel.y - 0.5
                    && y <= panel.y + panel.h + 0.5
            })
            .collect();
        inside.sort_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.0.total_cmp(&b.0)));

        for i in 0..inside.len() {
            for j in (i + 1)..inside.len() {
                let (ax0, ax1, ay, asize) = inside[i];
                let (bx0, bx1, by, bsize) = inside[j];
                let overlap_x = ax0 < bx1 - 0.5 && bx0 < ax1 - 0.5;
                let min_sep = asize.min(bsize) * 0.85;
                if overlap_x {
                    assert!(
                        by >= ay + min_sep,
                        "{label}: vertical text overlap in {kind} #{idx} ({panel:?}) at {viewport:?}: runA=({ax0:.1}..{ax1:.1}, y={ay:.1}, size={asize:.1}) vs runB=({bx0:.1}..{bx1:.1}, y={by:.1}, size={bsize:.1}, min_sep={min_sep:.1})"
                    );
                }
            }
        }
    }

    (card_rects, text_runs)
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

    // Resize Traffic: 2x1 -> 1x1 -> 1x2 -> 2x2 -> 1x1 via real 0x10 W-/W+/H-/H+ commands
    assert_eq!(provider.layout().span(WidgetId::Traffic), CardSpan::S2X1);
    for (seq, (btn, expected_span, expected_ver)) in [
        ("W-", CardSpan::S1X1, 2),
        ("H+", CardSpan::S1X2, 3),
        ("W+", CardSpan::S2X2, 4),
        ("W-", CardSpan::S1X2, 5),
        ("H-", CardSpan::S1X1, 6),
    ]
    .into_iter()
    .enumerate()
    {
        invoke_card_button(&mut provider, &mut store, &mut core, WidgetId::Traffic, btn, seq + 1);
        assert_eq!(provider.version(), Version::new(expected_ver).unwrap());
        assert_eq!(provider.layout().span(WidgetId::Traffic), expected_span);
    }

    // Verify Traffic at 1x1 across all viewports
    for (name, vp) in viewports {
        assert_clean_frame(
            &mut core,
            &mut store,
            &mut ids,
            vp,
            &format!("after-1x1-{name}"),
        );
    }

    // Verify PixelMeasure with bundled UbuntuSans frames cleanly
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

    // Verify demo mode surfaces the Reddit traffic spike and Mind alert right out of the box.
    let snap = provider.snapshot();
    assert!(snap.traffic.is_spike, "demo should trigger spike detection");
    assert!(snap.traffic.top_paths.iter().any(|r| r.label.contains("sleeping-colossus")));
    assert!(snap.traffic.top_referers.iter().any(|r| r.label == "reddit.com/r/rust"));
    assert!(snap.mind.has_alert, "demo should surface mind-self@void failure alert");
    assert_eq!(snap.mind.minds.len(), 8);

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

    let origins_card = find_card_box(&provider.surface_document().root, WidgetId::Origins.title())
        .expect("Origins card in surface");
    let origins_card_id = match origins_card {
        Node::Box(b) => b.common.id.clone(),
        _ => unreachable!(),
    };
    let origins_referers_id =
        find_literal_id(origins_card, "Referers").expect("Referers heading in Origins");
    let origins_asns_id =
        find_literal_id(origins_card, "Top ASNs").expect("Top ASNs heading in Origins");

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

        let origins_laid = laid
            .nodes
            .iter()
            .find(|n| n.id == origins_card_id)
            .expect("Origins laid node");
        let origins_clip = origins_laid.clip.unwrap_or(origins_laid.rect);
        for (heading_name, heading_id) in [
            ("Referers", &origins_referers_id),
            ("Top ASNs", &origins_asns_id),
        ] {
            let h_node = laid
                .nodes
                .iter()
                .find(|n| &n.id == heading_id)
                .unwrap_or_else(|| panic!("missing laid node for {heading_name}"));
            assert!(
                h_node.rect.h > 0.0
                    && h_node.rect.y >= origins_clip.y - 0.5
                    && h_node.rect.y + h_node.rect.h <= origins_clip.y + origins_clip.h + 0.5,
                "Origins (1x2) clipped {heading_name:?} ({:?}) against clip ({origins_clip:?}) at {vp:?}",
                h_node.rect
            );
        }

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
        let (card_rects, visible_runs) = assert_zero_text_overlap(&out, vp, true, "default-4x3");
        assert_eq!(card_rects.len(), 6, "expected all 6 bento cards at {vp:?}");

        // Confirm Origins (1x2) Referers heading was actually emitted as a non-clipped Text run
        let ref_laid = laid.nodes.iter().find(|n| n.id == origins_referers_id).unwrap();
        assert!(
            visible_runs.iter().any(|&(x0, _, y0, _)| {
                (x0 - ref_laid.rect.x).abs() <= 1.0 && (y0 - ref_laid.rect.y).abs() <= 1.0
            }),
            "Origins (1x2) Referers heading at {:?} not found in visible RenderCommand::Text runs at {vp:?}",
            ref_laid.rect
        );
    }
}

#[test]
fn e2e_pixel_measure_monster_3x3_and_2x4_zero_overlap() {
    let mut demo = DemoGenerator::new();
    let mut provider = DashboardProvider::new(demo.next_source(1_735_416_000)).unwrap();

    let mut px_measure = PixelMeasure::new();
    px_measure
        .register_font(UBUNTU_SANS.to_vec(), 400.0, 100.0, 0.0)
        .expect("register bundled font");
    let mut core = Core::new(
        Config::new(Metrics::Pixels, "renderer.e2e.pixel.monster"),
        Box::new(px_measure),
    );
    let mut store = RecordStore::new();
    let mut ids = SeqIds::new();
    for bytes in provider.snapshot_frames().unwrap() {
        apply_ws_frame(&mut store, &mut core, &bytes);
    }

    // Dial Website Traffic from 2x1 -> 3x3 (W+, H+, H+) via real 0x10 wire frames
    invoke_card_button(&mut provider, &mut store, &mut core, WidgetId::Traffic, "W+", 101);
    invoke_card_button(&mut provider, &mut store, &mut core, WidgetId::Traffic, "H+", 102);
    invoke_card_button(&mut provider, &mut store, &mut core, WidgetId::Traffic, "H+", 103);
    assert_eq!(provider.layout().span(WidgetId::Traffic), CardSpan::S3X3);

    // Dial Face & Mind Activity from 2x2 -> 2x4 (H+, H+) via real 0x10 wire frames
    invoke_card_button(&mut provider, &mut store, &mut core, WidgetId::Mind, "H+", 104);
    invoke_card_button(&mut provider, &mut store, &mut core, WidgetId::Mind, "H+", 105);
    assert_eq!(provider.layout().span(WidgetId::Mind), CardSpan::S2X4);

    // Dial Host from 1x1 -> 3x2 (W+, W+, H+) to exercise 3-column command deck on Host too
    invoke_card_button(&mut provider, &mut store, &mut core, WidgetId::Host, "W+", 106);
    invoke_card_button(&mut provider, &mut store, &mut core, WidgetId::Host, "W+", 107);
    invoke_card_button(&mut provider, &mut store, &mut core, WidgetId::Host, "H+", 108);
    assert_eq!(provider.layout().span(WidgetId::Host), CardSpan::S3X2);

    // Verify the bento grid scrolls cleanly when monster cards exceed 760px height
    let limits = thing_core::resolve::Limits::default();
    let resolution = thing_core::resolve::resolve(provider.surface_document(), &store, &limits);
    let resolved = resolution.tree.expect("resolve monster surface");
    let mut binder = thing_core::bind::Binder::new(limits);
    let mut ledger = thing_core::port::Ledger::new();
    binder.bind(resolved, &mut store, &mut ledger);
    let bound = binder.tree(&provider.surface_key()).expect("bound").clone();
    let mut layout_measure = PixelMeasure::new();
    layout_measure
        .register_font(UBUNTU_SANS.to_vec(), 400.0, 100.0, 0.0)
        .expect("register bundled font");
    let laid = thing_core::layout::layout(
        &bound,
        &thing_core::layout::LayoutFrame {
            viewport: (1280.0, 760.0),
            scale: 1.0,
            metrics: Metrics::Pixels,
        },
        &mut layout_measure,
    )
    .expect("layout monster");
    let has_vertical_scroll = laid
        .nodes
        .iter()
        .any(|n| n.max_scroll.is_some_and(|(_, sy)| sy > 100.0));
    assert!(
        has_vertical_scroll,
        "monster 3x3 + 2x4 layout must activate vertical scroll on bento grid at 1280x760"
    );

    // Assert zero diagnostics, balanced clips, and ZERO text overlap on monster layouts!
    // Include a tall (1920x1800) viewport so all 6 cards including 3x3 and 2x4 render unclipped.
    for (vp, require_all_6) in [
        ((1280.0_f32, 760.0_f32), false),
        ((1920.0_f32, 1080.0_f32), false),
        ((1920.0_f32, 1800.0_f32), true),
    ] {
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
        let (cards, _) = assert_zero_text_overlap(&out, vp, require_all_6, "monster-3x3-2x4");
        if vp == (1280.0, 760.0) {
            let thumbs: Vec<thing_core::layout::Rect> = out
                .commands
                .iter()
                .filter_map(|cmd| match cmd {
                    RenderCommand::FillRect { rect, radius, .. }
                        if *radius == 0.0 && (rect.w - 6.0).abs() < 0.5 && rect.h > 6.0 =>
                    {
                        Some(*rect)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(thumbs.len(), 1, "expected 1 vertical scrollbar thumb at {vp:?}, got {thumbs:?}");
            let thumb = thumbs[0];
            for card in &cards {
                assert!(
                    card.x + card.w <= thumb.x - 0.5 || thumb.x + thumb.w <= card.x,
                    "scrollbar thumb {thumb:?} overlaps card {card:?} at {vp:?}"
                );
            }
        }
        if require_all_6 {
            assert_eq!(
                cards.len(),
                6,
                "expected all 6 monster bento cards rendered unclipped at {vp:?}, got {}",
                cards.len()
            );
        } else {
            assert!(
                cards.len() >= 3,
                "expected multiple monster bento cards rendered at {vp:?}, got {}",
                cards.len()
            );
        }
    }
}
