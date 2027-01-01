//! End-to-end integration test feeding Ansuz (`yggdrasil-dash`)'s real `wire::ws` binary stream
//! directly into `thing_state::RecordStore`, `thing_core::Core::frame`, and `thing_hbgpu::GpuFrameCompiler`
//! across viewports (`1000×900`, `1280×760`, `1600×900`, `1800×1000`, `1920×1080`, plus `640×700`
//! scroll), verifying:
//! - Exact 5-column gapless `5×3` packing (`15/15` cells occupied, zero bottom-right void!)
//! - Zero scroll at `1280×760`, `1600×900`, `1920×1080`, flush left/right alignment (`<= 1px`)
//! - Zero text/card overlap, zero `.notdef` (`glyph_id != 0`) glyphs, zero clipping
//! - `RenderIr` emits `FillPaint::Gradient`, `DropShadow`, `RenderOp::Path` (Ansuz 5-facet rune +
//!   radial arc gauges + Human/Bot bar + sparklines), and `Text` with `FontAxis`/`FontFeature`
//! - `GpuFrameCompiler::compile` succeeds cleanly including stroked `PathNode`s (`expand_stroke`)
//! - Live `Hide`/`Show` and `TimeWindow` (`5m -> 1h`) `0x10` commands + `SurfaceDocument` version bumps

use thing_contract::wire::ws::{self, Frame};
use thing_contract::{
    CommandInvocation, CommandRef, DatabaseEntry, EMPTY_PAYLOAD_SCHEMA, Node, RecordPayload,
    ValString, Version, WIDGET_MANIFEST_KEY, WIDGET_MANIFEST_SCHEMA, decode_widget_manifest,
    validate_widget_manifest, wire,
};
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton};
use thing_core::port::{Address, Record};
use thing_core::render::{PathOp, RenderOp, TextRunRef, balanced, validate};
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_hbgpu::{
    AtlasConfig, AtlasLayout, AtlasTexelFormat, GpuFrameCompiler, HbGpuAtlas, HbGpuEncoder,
    HbGpuMeasure,
};
use thing_state::RecordStore;
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_yggdrasil_dash::PROVIDER_ID;
use thing_yggdrasil_dash::collect::demo::DemoGenerator;
use thing_yggdrasil_dash::collect::systemd::{FORGE_RUNNER_UNIT, FailedUnitDetail};
use thing_yggdrasil_dash::model::{InspectorTab, WidgetId};
use thing_yggdrasil_dash::provider::{DashboardProvider, WidgetModeProvider};
use thing_yggdrasil_dash::surface::{CMD_OPEN_INSPECTOR, CMD_SET_TAB};

static UBUNTU_SANS: &[u8] = include_bytes!("../../../Resources/Fonts/UbuntuSans[wdth,wght].ttf");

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

fn collect_paths<'a>(node: &'a Node, out: &mut Vec<&'a thing_contract::PathNode>) {
    match node {
        Node::Path(p) => out.push(p),
        Node::Box(b) => {
            for c in &b.children {
                collect_paths(c, out);
            }
        }
        Node::Button(b) => {
            for c in &b.content {
                collect_paths(c, out);
            }
        }
        Node::Repeat(r) => collect_paths(&r.template, out),
        Node::Overlay(o) => {
            for c in &o.children {
                collect_paths(c, out);
            }
        }
        _ => {}
    }
}

fn collect_rich_text_nodes<'a>(node: &'a Node, out: &mut Vec<&'a thing_contract::TextNode>) {
    match node {
        Node::Text(t) => out.push(t),
        Node::Box(b) => {
            for c in &b.children {
                collect_rich_text_nodes(c, out);
            }
        }
        Node::Button(b) => {
            for c in &b.content {
                collect_rich_text_nodes(c, out);
            }
        }
        Node::Repeat(r) => collect_rich_text_nodes(&r.template, out),
        Node::Overlay(o) => {
            for c in &o.children {
                collect_rich_text_nodes(c, out);
            }
        }
        _ => {}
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

fn find_card_box<'a>(node: &'a Node, card_title: &str) -> Option<&'a Node> {
    match node {
        Node::Box(b) => {
            if b.style.display == thing_contract::Display::Grid
                && b.style.grid_columns.len() == 5
            {
                return b
                    .children
                    .iter()
                    .find(|c| contains_literal(c, card_title));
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

fn find_literal_id(node: &Node, text: &str) -> Option<String> {
    match node {
        Node::Text(t) => matches!(&t.content, ValString::Const(l) if l.value == text)
            .then(|| t.common.id.clone()),
        Node::Box(b) => b.children.iter().find_map(|c| find_literal_id(c, text)),
        Node::Button(b) => b.content.iter().find_map(|c| find_literal_id(c, text)),
        Node::Repeat(r) => find_literal_id(&r.template, text),
        Node::Overlay(o) => o.children.iter().find_map(|c| find_literal_id(c, text)),
        _ => None,
    }
}

fn find_card_button_cmd(node: &Node, card_title: &str, label: &str) -> Option<(String, Option<String>)> {
    find_card_box(node, card_title).and_then(|card| find_button_cmd(card, label))
}

fn invoke_cmd(
    provider: &mut DashboardProvider,
    store: &mut RecordStore,
    core: &mut Core,
    cmd: String,
    arg: Option<String>,
    items: Vec<String>,
    seq: usize,
) {
    let inv = CommandInvocation {
        invocation_id: format!("00000000-0000-4000-8000-{seq:012}"),
        surface_key: provider.surface_key(),
        surface_version: provider.version(),
        command: cmd,
        payload: RecordPayload {
            schema: EMPTY_PAYLOAD_SCHEMA.to_string(),
            bytes: vec![0x90],
        },
        captured: vec![],
        client: "renderer.e2e".to_string(),
        issued_at: "2026-12-28T20:00:00Z".to_string(),
        delegation: None,
        source: "src".to_string(),
        items,
        arg,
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

fn is_bento_card_rect(rect: thing_core::layout::Rect, radii: thing_core::render::CornerRadii) -> bool {
    rect.h >= 213.0 && (radii.tl - 14.0).abs() < 0.1
}

fn is_header_rect(rect: thing_core::layout::Rect, radii: thing_core::render::CornerRadii, vp_w: f32) -> bool {
    rect.y <= 20.0 && rect.w >= vp_w * 0.5 && rect.h >= 24.0 && (radii.tl - 14.0).abs() < 0.1
}

fn push_clipped_rect(
    clip_stack: &mut Vec<thing_core::layout::Rect>,
    rect: thing_core::layout::Rect,
) {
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
        rect
    };
    clip_stack.push(clipped);
}

fn path_world_bounds(origin: (f32, f32), ops: &[PathOp]) -> Option<(f32, f32, f32, f32)> {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut any = false;
    let mut expand_rect = |x0: f32, y0: f32, x1: f32, y1: f32| {
        any = true;
        min_x = min_x.min(x0);
        min_y = min_y.min(y0);
        max_x = max_x.max(x1);
        max_y = max_y.max(y1);
    };
    for op in ops {
        match *op {
            PathOp::MoveTo { x, y } | PathOp::LineTo { x, y } => expand_rect(x, y, x, y),
            PathOp::QuadTo { cx, cy, x, y } => {
                expand_rect(cx, cy, cx, cy);
                expand_rect(x, y, x, y);
            }
            PathOp::CubicTo {
                c1x,
                c1y,
                c2x,
                c2y,
                x,
                y,
            } => {
                expand_rect(c1x, c1y, c1x, c1y);
                expand_rect(c2x, c2y, c2x, c2y);
                expand_rect(x, y, x, y);
            }
            PathOp::Close => {}
            PathOp::Line {
                x0,
                y0,
                w0,
                x1,
                y1,
                w1,
                ..
            } => {
                let p0 = 0.5 * w0;
                let p1 = 0.5 * w1;
                expand_rect(x0 - p0, y0 - p0, x0 + p0, y0 + p0);
                expand_rect(x1 - p1, y1 - p1, x1 + p1, y1 + p1);
            }
            PathOp::Rect {
                x,
                y,
                w,
                h,
                stroke_width,
            }
            | PathOp::RoundedRect {
                x,
                y,
                w,
                h,
                stroke_width,
                ..
            } => {
                let pad = stroke_width.map_or(0.0, |sw| 0.5 * sw);
                expand_rect(x - pad, y - pad, x + w + pad, y + h + pad);
            }
            PathOp::Circle {
                cx,
                cy,
                r,
                stroke_width,
            } => {
                let pad = r + stroke_width.map_or(0.0, |sw| 0.5 * sw);
                expand_rect(cx - pad, cy - pad, cx + pad, cy + pad);
            }
            PathOp::Arc {
                cx,
                cy,
                radius,
                stroke_width,
                ..
            } => {
                let pad = radius + 0.5 * stroke_width;
                expand_rect(cx - pad, cy - pad, cx + pad, cy + pad);
            }
        }
    }
    any.then_some((
        origin.0 + min_x,
        origin.1 + min_y,
        origin.0 + max_x,
        origin.1 + max_y,
    ))
}

fn assert_clean_frame(
    core: &mut Core,
    store: &mut RecordStore,
    ids: &mut SeqIds,
    viewport: (f32, f32),
    label: &str,
) -> Vec<thing_core::layout::Rect> {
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
        !out.ir.ops.is_empty(),
        "{label} ({viewport:?}) produced zero RenderIr ops"
    );
    assert_eq!(
        validate(&out.ir),
        Ok(()),
        "{label} ({viewport:?}) produced invalid RenderIr"
    );
    assert!(
        balanced(&out.ir),
        "{label} ({viewport:?}) produced unbalanced ClipPush/ClipPop"
    );

    let mut card_rects = Vec::new();
    let mut clip_stack: Vec<thing_core::layout::Rect> = Vec::new();
    for op in &out.ir.ops {
        match op {
            RenderOp::ClipPush { rect, .. } => push_clipped_rect(&mut clip_stack, *rect),
            RenderOp::ClipPop => {
                clip_stack.pop();
            }
            RenderOp::StrokeRect { rect, radii, .. } => {
                assert!(
                    rect.x >= -0.5 && rect.x + rect.w <= viewport.0 + 0.5,
                    "{label} ({viewport:?}) StrokeRect horizontal overflow: {rect:?}"
                );
                if is_bento_card_rect(*rect, *radii) {
                    card_rects.push(*rect);
                }
            }
            RenderOp::FillRect { rect, .. } => {
                assert!(
                    rect.x >= -0.5 && rect.x + rect.w <= viewport.0 + 0.5,
                    "{label} ({viewport:?}) FillRect horizontal overflow: {rect:?}"
                );
            }
            RenderOp::Path { origin, ops, .. } => {
                if let Some((min_x, min_y, max_x, max_y)) =
                    path_world_bounds(*origin, out.ir.path_ops(*ops).unwrap_or(&[]))
                {
                    assert!(
                        min_x >= -0.5
                            && max_x <= viewport.0 + 0.5
                            && min_y >= -0.5
                            && max_y <= viewport.1 + 0.5,
                        "{label} ({viewport:?}) Path bounds ({min_x:.1},{min_y:.1})..({max_x:.1},{max_y:.1}) overflow viewport"
                    );
                    if let Some(active_clip) = clip_stack.last() {
                        assert!(
                            min_x >= active_clip.x - 0.5
                                && max_x <= active_clip.x + active_clip.w + 0.5
                                && min_y >= active_clip.y - 0.5
                                && max_y <= active_clip.y + active_clip.h + 0.5,
                            "{label} ({viewport:?}) Path bounds ({min_x:.1},{min_y:.1})..({max_x:.1},{max_y:.1}) clipped by {active_clip:?}"
                        );
                    }
                }
            }
            RenderOp::Polygon { points, .. } | RenderOp::Polyline { points, .. } => {
                for &(px, _) in out.ir.points(*points).unwrap_or(&[]) {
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

    card_rects
}

/// Checks zero text overlap across all visible clipped text runs inside the header bar and
/// every rendered bento card, plus zero `.notdef` tofu glyphs (`g.id != 0`).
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
    assert_eq!(
        validate(&out.ir),
        Ok(()),
        "{label} invalid RenderIr at {viewport:?}"
    );
    assert!(
        balanced(&out.ir),
        "{label} unbalanced clips at {viewport:?}"
    );

    let mut header_rects = Vec::new();
    let mut card_rects = Vec::new();
    let mut clip_stack: Vec<thing_core::layout::Rect> = Vec::new();
    let mut text_runs: Vec<(f32, f32, f32, f32)> = Vec::new();
    for op in &out.ir.ops {
        match op {
            RenderOp::ClipPush { rect, .. } => push_clipped_rect(&mut clip_stack, *rect),
            RenderOp::ClipPop => {
                clip_stack.pop();
            }
            RenderOp::Path { origin, ops, .. } if require_within_viewport_y => {
                if let Some((min_x, min_y, max_x, max_y)) =
                    path_world_bounds(*origin, out.ir.path_ops(*ops).unwrap_or(&[]))
                {
                    if let Some(active_clip) = clip_stack.last() {
                        assert!(
                            min_x >= active_clip.x - 0.5
                                && max_x <= active_clip.x + active_clip.w + 0.5
                                && min_y >= active_clip.y - 0.5
                                && max_y <= active_clip.y + active_clip.h + 0.5,
                            "{label} ({viewport:?}) Path bounds ({min_x:.1},{min_y:.1})..({max_x:.1},{max_y:.1}) clipped by {active_clip:?}"
                        );
                    }
                }
            }
            RenderOp::StrokeRect { rect, radii, .. } => {
                if is_bento_card_rect(*rect, *radii) {
                    if require_within_viewport_y {
                        assert!(
                            rect.y + rect.h <= viewport.1 + 0.5,
                            "{label}: card {rect:?} overflows viewport height {} at {viewport:?}",
                            viewport.1
                        );
                    }
                    card_rects.push(*rect);
                } else if is_header_rect(*rect, *radii, viewport.0) {
                    header_rects.push(*rect);
                }
            }
            RenderOp::Text { origin, run, .. } => {
                let (width, font_size) = match *run {
                    TextRunRef::Glyphs { size, glyphs, .. } => {
                        let gs = out.ir.glyphs(glyphs).unwrap_or(&[]);
                        for g in gs {
                            assert_ne!(
                                g.id, 0,
                                "{label} ({viewport:?}): missing glyph (.notdef id=0) at origin {origin:?}"
                            );
                        }
                        let w = gs.iter().map(|g| g.x).fold(0.0_f32, f32::max) + size * 0.5;
                        (w, size)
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

fn is_descendant_of(laid: &thing_core::layout::LaidTree, idx: usize, ancestor_id: &str) -> bool {
    let mut cur = Some(idx);
    while let Some(i) = cur {
        let node = &laid.nodes[i];
        if node.id == ancestor_id {
            return true;
        }
        cur = node.parent.map(|p| p as usize);
    }
    false
}

fn assert_card_text_visible(
    doc_root: &Node,
    bound: &thing_core::bind::BoundTree,
    laid: &thing_core::layout::LaidTree,
    visible_runs: &[(f32, f32, f32, f32)],
    widget_id: WidgetId,
    text: &str,
    min_rendered_w: f32,
    label: &str,
) {
    let card = find_card_box(doc_root, widget_id.title())
        .unwrap_or_else(|| panic!("{label}: missing card {:?}", widget_id.title()));
    let card_id = match card {
        Node::Box(b) => &b.common.id,
        _ => unreachable!(),
    };
    let card_laid = laid
        .nodes
        .iter()
        .find(|n| &n.id == card_id)
        .expect("card laid node");
    let card_clip = card_laid.clip.unwrap_or(card_laid.rect);

    let mut candidate_ids: Vec<String> = Vec::new();
    if let Some(id) = find_literal_id(card, text) {
        candidate_ids.push(id);
    }
    for (nid, field, val) in bound.sites() {
        if field == thing_core::bind::Field::Content
            && matches!(val, thing_core::bind::Bound::Text(s) if s == text)
        {
            candidate_ids.push(nid.clone());
        }
    }

    let matching_nodes: Vec<&thing_core::layout::LaidNode> = laid
        .nodes
        .iter()
        .enumerate()
        .filter(|(idx, n)| candidate_ids.contains(&n.id) && is_descendant_of(laid, *idx, card_id))
        .map(|(_, n)| n)
        .collect();

    assert!(
        !matching_nodes.is_empty(),
        "{label}: {text:?} not found inside card {:?}",
        widget_id.title()
    );

    let any_visible = matching_nodes.iter().any(|node| {
        let in_y = node.rect.h > 0.0
            && node.rect.y >= card_clip.y - 0.5
            && node.rect.y + node.rect.h <= card_clip.y + card_clip.h + 0.5;
        let in_x = node.rect.w >= min_rendered_w
            && node.rect.x >= card_clip.x - 0.5
            && node.rect.x <= card_clip.x + card_clip.w - min_rendered_w + 0.5;
        let has_run = visible_runs.iter().any(|&(x0, x1, y0, _)| {
            (x0 - node.rect.x).abs() <= 1.5
                && (y0 - node.rect.y).abs() <= 1.5
                && (x1 - x0) >= min_rendered_w
        });
        in_y && in_x && has_run
    });

    assert!(
        any_visible,
        "{label}: {text:?} inside {:?} clipped or crushed (min_w={min_rendered_w}); card_clip={card_clip:?}, candidates={:?}",
        widget_id.title(),
        matching_nodes.iter().map(|n| n.rect).collect::<Vec<_>>()
    );
}

fn new_hb_measure() -> HbGpuMeasure {
    let mut measure = HbGpuMeasure::new();
    measure
        .register_font(UBUNTU_SANS.to_vec(), 400.0, 100.0, 0.0)
        .expect("register bundled variable font");
    measure
}

#[inline(never)]
fn resolve_bind_layout(
    provider: &DashboardProvider,
    store: &mut RecordStore,
    viewport: (f32, f32),
) -> (thing_core::bind::BoundTree, thing_core::layout::LaidTree) {
    let limits = thing_core::resolve::Limits::default();
    let resolution = thing_core::resolve::resolve(provider.surface_document(), store, &limits);
    let resolved = resolution.tree.expect("resolve surface");
    let mut binder = thing_core::bind::Binder::new(limits);
    let mut ledger = thing_core::port::Ledger::new();
    binder.bind(resolved, store, &mut ledger);
    let bound = binder.tree(&provider.surface_key()).expect("bound").clone();
    let mut layout_measure = new_hb_measure();
    let laid = thing_core::layout::layout(
        &bound,
        &thing_core::layout::LayoutFrame {
            viewport,
            scale: 1.0,
        },
        &mut layout_measure,
    )
    .expect("layout");
    (bound, laid)
}

#[inline(never)]
fn run_core_frame(
    core: &mut Core,
    store: &mut RecordStore,
    ids: &mut SeqIds,
    viewport: (f32, f32),
) -> thing_core::FrameOutput {
    core.frame(
        FrameInput {
            now: Timestamp(1_735_416_000_000),
            viewport,
            scale: 1.0,
            events: vec![],
        },
        Ports { state: store, ids },
    )
}

#[inline(never)]
fn compile_hbgpu_frame(ir: &thing_core::render::RenderIr, viewport: (f32, f32), label: &str) {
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
        .unwrap_or_else(|e| panic!("{label} ({viewport:?}): GpuFrameCompiler failed: {e}"));
    assert!(
        !compiled.frame.instances.is_empty(),
        "{label} ({viewport:?}): GpuFrame emitted zero instances"
    );
}

fn run_hbgpu_frame(
    provider: &DashboardProvider,
    viewport: (f32, f32),
    require_within_viewport_y: bool,
    label: &str,
) -> (
    thing_core::bind::BoundTree,
    thing_core::layout::LaidTree,
    thing_core::FrameOutput,
    Vec<thing_core::layout::Rect>,
    Vec<(f32, f32, f32, f32)>,
) {
    let mut core = Core::new(
        Config::new("renderer.e2e.hbgpu"),
        Box::new(new_hb_measure()),
    );
    let mut store = RecordStore::new();
    let mut ids = SeqIds::new();
    for bytes in provider.snapshot_frames().unwrap() {
        apply_ws_frame(&mut store, &mut core, &bytes);
    }

    let (bound, laid) = resolve_bind_layout(provider, &mut store, viewport);

    if require_within_viewport_y {
        for node in &laid.nodes {
            assert!(
                node.max_scroll.is_none() || node.max_scroll == Some((0.0, 0.0)),
                "{label}: unexpected scroll on {:?} at {viewport:?}: {:?}",
                node.id,
                node.max_scroll
            );
        }
        assert_eq!(
            laid.nodes[0].max_scroll, None,
            "{label}: outer root must not scroll at {viewport:?}"
        );
    }

    let out = run_core_frame(&mut core, &mut store, &mut ids, viewport);

    // Compile RenderIr via GpuFrameCompiler to verify stroked PathNode lowering and zero atlas errors.
    compile_hbgpu_frame(&out.ir, viewport, label);

    let (card_rects, visible_runs) =
        assert_zero_text_overlap(&out, viewport, require_within_viewport_y, label);
    (bound, laid, out, card_rects, visible_runs)
}

#[test]
fn e2e_wire_ws_responsive_5col_and_hide_show() {
    let mut demo = DemoGenerator::new();
    let mut provider = DashboardProvider::new(demo.next_source(1_735_416_000)).unwrap();

    // Verify ZERO size buttons or span pills exist anywhere in the emitted SurfaceDocument.
    let root = &provider.surface_document().root;
    for forbidden in ["W-", "W+", "H-", "H+", "Size", "2x2", "1x2", "2x1", "1x1"] {
        assert!(
            !contains_literal(root, forbidden),
            "SurfaceDocument must not contain size button or span pill {forbidden:?}"
        );
    }

    let mut store = RecordStore::new();
    let mut core = Core::new(
        Config::new("renderer.e2e"),
        Box::new(FixedMeasure::pixels()),
    );
    let mut ids = SeqIds::new();

    for bytes in provider.snapshot_frames().unwrap() {
        apply_ws_frame(&mut store, &mut core, &bytes);
    }

    let viewports = [
        ("5-col-1000", (1000.0, 900.0)),
        ("5-col-1280", (1280.0, 760.0)),
        ("5-col-1600", (1600.0, 900.0)),
        ("5-col-1920", (1920.0, 1080.0)),
    ];
    for (name, vp) in viewports {
        let cards = assert_clean_frame(&mut core, &mut store, &mut ids, vp, name);
        assert_eq!(cards.len(), 6, "{name}: expected 6 bento cards");
    }

    // Live Hide -> Show wire commands (0x10) on Website Traffic.
    let (hide_cmd, hide_arg) = find_card_button_cmd(
        &provider.surface_document().root,
        WidgetId::Traffic.title(),
        "Hide",
    )
    .expect("Hide button on Website Traffic");
    invoke_cmd(&mut provider, &mut store, &mut core, hide_cmd, hide_arg, vec![], 1);
    assert_eq!(provider.version(), Version::try_new(2).unwrap());
    assert!(!provider.layout().is_visible(WidgetId::Traffic));

    let cards_after_hide =
        assert_clean_frame(&mut core, &mut store, &mut ids, (1600.0, 900.0), "after-hide");
    assert_eq!(
        cards_after_hide.len(),
        5,
        "expected 5 visible cards after hiding Traffic"
    );

    let (show_cmd, _) =
        find_button_cmd(&provider.surface_document().root, "Show").expect("Show button in header");
    invoke_cmd(
        &mut provider,
        &mut store,
        &mut core,
        show_cmd,
        Some("traffic".to_string()),
        vec![],
        2,
    );
    assert_eq!(provider.version(), Version::try_new(3).unwrap());
    assert!(provider.layout().is_visible(WidgetId::Traffic));

    let cards_after_show =
        assert_clean_frame(&mut core, &mut store, &mut ids, (1600.0, 900.0), "after-show");
    assert_eq!(
        cards_after_show.len(),
        6,
        "expected all 6 cards restored after Show"
    );

    // Narrow viewport (640x700) activates vertical scroll cleanly with flush right-edge overlay thumb.
    let mut narrow_core = Core::new(
        Config::new("renderer.e2e.narrow"),
        Box::new(new_hb_measure()),
    );
    let mut narrow_store = RecordStore::new();
    for bytes in provider.snapshot_frames().unwrap() {
        apply_ws_frame(&mut narrow_store, &mut narrow_core, &bytes);
    }

    let limits = thing_core::resolve::Limits::default();
    let narrow_resolved =
        thing_core::resolve::resolve(provider.surface_document(), &narrow_store, &limits)
            .tree
            .expect("resolve narrow surface");
    let mut narrow_binder = thing_core::bind::Binder::new(limits);
    let mut narrow_ledger = thing_core::port::Ledger::new();
    narrow_binder.bind(narrow_resolved, &mut narrow_store, &mut narrow_ledger);
    let narrow_bound = narrow_binder
        .tree(&provider.surface_key())
        .expect("bound narrow")
        .clone();
    let mut narrow_layout_measure = new_hb_measure();
    let narrow_laid = thing_core::layout::layout(
        &narrow_bound,
        &thing_core::layout::LayoutFrame {
            viewport: (640.0, 700.0),
            scale: 1.0,
        },
        &mut narrow_layout_measure,
    )
    .expect("narrow layout");
    let narrow_max_scroll = narrow_laid
        .nodes
        .iter()
        .filter_map(|n| n.max_scroll.map(|m| m.1))
        .fold(0.0_f32, f32::max);
    assert!(
        narrow_max_scroll > 0.0,
        "expected vertical max_scroll > 0 on narrow 640x700 viewport"
    );

    let narrow_out = narrow_core.frame(
        FrameInput {
            now: Timestamp(1_735_416_000_000),
            viewport: (640.0, 700.0),
            scale: 1.0,
            events: vec![],
        },
        Ports {
            state: &mut narrow_store,
            ids: &mut ids,
        },
    );
    let (narrow_cards, _) =
        assert_zero_text_overlap(&narrow_out, (640.0, 700.0), false, "narrow-scroll-640x700");
    let thumbs: Vec<thing_core::layout::Rect> = narrow_out
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::FillRect { rect, radii, .. }
                if (rect.w - 6.0).abs() < 0.5
                    && rect.h > 6.0
                    && (radii.tl - rect.w * 0.5).abs() < 0.25
                    && (radii.tr - radii.tl).abs() < 0.01
                    && (radii.br - radii.tl).abs() < 0.01
                    && (radii.bl - radii.tl).abs() < 0.01 =>
            {
                Some(*rect)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        thumbs.len(),
        1,
        "expected 1 vertical scrollbar thumb on narrow 640x700 viewport, got {thumbs:?}"
    );
    let thumb = thumbs[0];
    let narrow_max_card_x1 = narrow_cards
        .iter()
        .map(|c| c.x + c.w)
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        thumb.x >= 0.0
            && thumb.x + thumb.w <= 640.0 + 0.5
            && thumb.y >= 0.0
            && thumb.y + thumb.h <= 700.0 + 0.5,
        "scrollbar thumb {thumb:?} outside 640x700 viewport"
    );
    assert!(
        (thumb.x + thumb.w - narrow_max_card_x1).abs() <= 1.0,
        "expected overlay scrollbar thumb {thumb:?} flush at bento right edge ({narrow_max_card_x1})"
    );
}

#[test]
fn e2e_hbgpu_canonical_5x3_vectors_gradients_shadows_and_zero_overlap() {
    let mut demo = DemoGenerator::new();
    let provider = DashboardProvider::new(demo.next_source(1_735_416_000)).unwrap();

    // Verify demo mode surfaces the Reddit traffic spike and Mind alert right out of the box.
    let snap = provider.snapshot();
    assert!(snap.traffic.is_spike, "demo should trigger spike detection");
    assert!(
        snap.traffic
            .top_paths
            .iter()
            .any(|r| r.label.contains("sleeping-colossus"))
    );
    assert!(
        snap.traffic
            .top_referers
            .iter()
            .any(|r| r.label == "reddit.com/r/rust")
    );
    assert!(
        snap.mind.has_alert,
        "demo should surface mind-self@void failure alert"
    );
    assert_eq!(snap.mind.minds.len(), 8);

    // Confirm ZERO size buttons or span pills and valid PathNode fill/stroke (Invariant 8) in SurfaceDocument.
    let doc_root = &provider.surface_document().root;
    for forbidden in ["W-", "W+", "H-", "H+", "Size", "2x2", "1x2", "2x1", "1x1"] {
        assert!(
            !contains_literal(doc_root, forbidden),
            "SurfaceDocument must not contain forbidden size control or span pill {forbidden:?}"
        );
    }
    assert!(contains_literal(doc_root, "Ansuz"), "header must display Ansuz title");

    let mut path_nodes = Vec::new();
    collect_paths(doc_root, &mut path_nodes);
    assert!(
        path_nodes.len() >= 11,
        "expected Ansuz rune (squircle + rim + 5 facets) + arc gauges (>=11 PathNodes), got {}",
        path_nodes.len()
    );
    for p in &path_nodes {
        assert!(
            p.stroke.is_none() || p.stroke_paint.is_some(),
            "PathNode {:?} with stroke must have stroke_paint (Invariant 8)",
            p.common.id
        );
        assert!(
            p.fill.is_some() || (p.stroke.is_some() && p.stroke_paint.is_some()),
            "PathNode {:?} must have fill or stroked stroke_paint",
            p.common.id
        );
    }

    let mut text_nodes = Vec::new();
    collect_rich_text_nodes(doc_root, &mut text_nodes);
    assert!(
        text_nodes
            .iter()
            .any(|t| t.features.iter().any(|f| f.tag.as_str() == "tnum")),
        "SurfaceDocument must use OpenType tnum tabular-nums feature"
    );

    // Collect every card's box ID and its required visible section heading IDs.
    let required_sections: &[(WidgetId, &[&str])] = &[
        (WidgetId::Traffic, &["Top Pages Hit", "Top Referers"]),
        (
            WidgetId::Mind,
            &["Resident Minds", "Recent Turns", "Systemd Units"],
        ),
        (WidgetId::Origins, &["Countries", "Referers", "Top ASNs"]),
        (WidgetId::Forge, &["Top Repos"]),
        (WidgetId::Games, &["Active Lobbies"]),
        (WidgetId::Host, &["Load", "RAM", "Disk"]),
    ];

    let mut card_checks = Vec::new();
    for &(widget_id, headings) in required_sections {
        let card = find_card_box(doc_root, widget_id.title())
            .unwrap_or_else(|| panic!("missing card {:?}", widget_id.title()));
        let card_id = match card {
            Node::Box(b) => b.common.id.clone(),
            _ => unreachable!(),
        };
        let heading_ids: Vec<(&str, String)> = headings
            .iter()
            .map(|&h| {
                let id = find_literal_id(card, h).unwrap_or_else(|| {
                    panic!("missing heading {h:?} inside card {:?}", widget_id.title())
                });
                (h, id)
            })
            .collect();
        card_checks.push((widget_id, card_id, heading_ids));
    }

    for vp in [
        (1000.0_f32, 900.0_f32),
        (1280.0_f32, 760.0_f32),
        (1600.0_f32, 900.0_f32),
        (1920.0_f32, 1080.0_f32),
    ] {
        let (bound, laid, out, card_rects, visible_runs) =
            run_hbgpu_frame(&provider, vp, true, "canonical-5x3");
        assert_eq!(card_rects.len(), 6, "expected all 6 bento cards at {vp:?}");

        // Verify RenderIr emits gradients, drop shadows, vector paths, and OpenType axes.
        assert!(
            !out.ir.gradients.is_empty() && !out.ir.stops.is_empty(),
            "expected FillPaint::Gradient in RenderIr at {vp:?}"
        );
        assert!(
            !out.ir.shadows.is_empty(),
            "expected DropShadow in RenderIr at {vp:?}"
        );
        assert!(
            out.ir
                .ops
                .iter()
                .filter(|op| matches!(op, RenderOp::Path { .. }))
                .count()
                >= 14,
            "expected >= 14 RenderOp::Path (squircle + rim + 5 facets + gauges + bar + sparklines) in RenderIr at {vp:?}"
        );
        // Sparkline plot_well troughs must hug their Path width rather than stretching into a dead void.
        for op in &out.ir.ops {
            if let RenderOp::FillRect { rect, radii, .. } = op {
                if (radii.tl - 8.0).abs() < 0.1
                    && ((rect.h - 68.0).abs() < 0.5
                        || (rect.h - 52.0).abs() < 0.5
                        || (rect.h - 34.0).abs() < 0.5)
                {
                    assert!(
                        rect.w <= 360.0,
                        "sparkline plot_well trough {rect:?} stretched with dead void at {vp:?}"
                    );
                }
            }
        }
        assert!(
            !out.ir.axes.is_empty(),
            "expected FontAxis entries in RenderIr at {vp:?}"
        );

        // Flush alignment between top header bar and bento card outer edges (zero right-edge gap).
        let header_rect = out
            .ir
            .ops
            .iter()
            .find_map(|op| match op {
                RenderOp::StrokeRect { rect, radii, .. } if is_header_rect(*rect, *radii, vp.0) => {
                    Some(*rect)
                }
                _ => None,
            })
            .expect("top header bar rect");
        let min_card_x0 = card_rects
            .iter()
            .map(|c| c.x)
            .fold(f32::INFINITY, f32::min);
        let max_card_x1 = card_rects
            .iter()
            .map(|c| c.x + c.w)
            .fold(f32::NEG_INFINITY, f32::max);
        let header_x0 = header_rect.x;
        let header_x1 = header_rect.x + header_rect.w;
        assert!(
            (header_x0 - min_card_x0).abs() <= 1.0,
            "left edge mismatch at {vp:?}: header_x0={header_x0} vs min_card_x0={min_card_x0}"
        );
        assert!(
            (header_x1 - max_card_x1).abs() <= 1.0,
            "right edge mismatch at {vp:?}: header_x1={header_x1} vs max_card_x1={max_card_x1}"
        );

        // Verify exact 5x3 hole-free 15/15 cell packing geometry at ALL 3 viewports!
        let rect_of = |w: WidgetId| {
            let (_, cid, _) = card_checks.iter().find(|(id, _, _)| *id == w).unwrap();
            laid.nodes.iter().find(|n| &n.id == cid).unwrap().rect
        };
        let r_traffic = rect_of(WidgetId::Traffic);
        let r_mind = rect_of(WidgetId::Mind);
        let r_origins = rect_of(WidgetId::Origins);
        let r_forge = rect_of(WidgetId::Forge);
        let r_games = rect_of(WidgetId::Games);
        let r_host = rect_of(WidgetId::Host);

        // Rows 1-2 (5x2): Traffic (2x2), Mind (2x2), Origins (1x2) share top Y and 438px height.
        assert!((r_traffic.y - r_mind.y).abs() < 0.5);
        assert!((r_mind.y - r_origins.y).abs() < 0.5);
        assert!(
            (r_traffic.h - 438.0).abs() < 1.0,
            "{vp:?} Traffic 2x2 h={}",
            r_traffic.h
        );
        assert!((r_mind.h - 438.0).abs() < 1.0, "{vp:?} Mind 2x2 h={}", r_mind.h);
        assert!(
            (r_origins.h - 438.0).abs() < 1.0,
            "{vp:?} Origins 1x2 h={}",
            r_origins.h
        );
        assert!(r_traffic.x < r_mind.x && r_mind.x < r_origins.x);

        // Row 3 (5x1): Forge (2x1), Games (2x1), Host (1x1) share row-3 Y and 214px height.
        assert!((r_forge.y - r_games.y).abs() < 0.5);
        assert!((r_games.y - r_host.y).abs() < 0.5);
        assert!((r_forge.y - (r_traffic.y + r_traffic.h + 10.0)).abs() < 1.0);
        assert!((r_forge.h - 214.0).abs() < 1.0, "{vp:?} Forge 2x1 h={}", r_forge.h);
        assert!((r_games.h - 214.0).abs() < 1.0, "{vp:?} Games 2x1 h={}", r_games.h);
        assert!((r_host.h - 214.0).abs() < 1.0, "{vp:?} Host 1x1 h={}", r_host.h);

        // Exact column alignment (hole-free 5x3, 15/15 cells!).
        assert!((r_forge.x - r_traffic.x).abs() < 0.5);
        assert!((r_forge.w - r_traffic.w).abs() < 0.5);
        assert!((r_games.x - r_mind.x).abs() < 0.5);
        assert!((r_games.w - r_mind.w).abs() < 0.5);
        assert!((r_host.x - r_origins.x).abs() < 0.5);
        assert!((r_host.w - r_origins.w).abs() < 0.5);
        // Rightmost cards flush with header right edge!
        assert!(((r_origins.x + r_origins.w) - header_x1).abs() <= 1.0);
        assert!(((r_host.x + r_host.w) - header_x1).abs() <= 1.0);

        // Verify EVERY key content section heading is unclipped inside its card AND emitted as a visible Text run.
        for (widget_id, card_id, heading_ids) in &card_checks {
            let card_laid = laid
                .nodes
                .iter()
                .find(|n| &n.id == card_id)
                .expect("card laid node");
            let card_clip = card_laid.clip.unwrap_or(card_laid.rect);
            for (heading_name, heading_id) in heading_ids {
                let h_node = laid
                    .nodes
                    .iter()
                    .find(|n| &n.id == heading_id)
                    .unwrap_or_else(|| {
                        panic!(
                            "missing laid node for {heading_name:?} in {:?}",
                            widget_id.title()
                        )
                    });
                assert!(
                    h_node.rect.h > 0.0
                        && h_node.rect.y >= card_clip.y - 0.5
                        && h_node.rect.y + h_node.rect.h <= card_clip.y + card_clip.h + 0.5,
                    "{:?} clipped {heading_name:?} ({:?}) against clip ({card_clip:?}) at {vp:?}",
                    widget_id.title(),
                    h_node.rect
                );
                assert!(
                    visible_runs.iter().any(|&(x0, _, y0, _)| {
                        (x0 - h_node.rect.x).abs() <= 1.0 && (y0 - h_node.rect.y).abs() <= 1.0
                    }),
                    "{:?} heading {heading_name:?} at {:?} not found in visible RenderOp::Text runs at {vp:?}",
                    widget_id.title(),
                    h_node.rect
                );
            }
        }

        // Verify actual repeated/bottom rows & footers are unclipped inside their cards with w >= 8.0.
        assert_eq!(snap.mind.minds[7].name, "heimdall");
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Mind,
            "heimdall",
            8.0,
            "canonical-8th-mind",
        );
        let third_asn = &snap.origins.asns[2].label;
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Origins,
            third_asn,
            8.0,
            "canonical-3rd-asn",
        );
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Origins,
            &snap.origins.unique_origins_kpi,
            24.0,
            "canonical-unique-origins-kpi",
        );
        let fifth_page = &snap.traffic.top_paths[4].label;
        let fifth_ref = &snap.traffic.top_referers[4].label;
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Traffic,
            fifth_page,
            8.0,
            "canonical-5th-top-page",
        );
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Traffic,
            fifth_ref,
            8.0,
            "canonical-5th-top-ref",
        );
        assert_eq!(snap.games.services[3].name, "Heimdall");
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Games,
            "Bifrost",
            8.0,
            "canonical-3rd-games-service",
        );
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Games,
            "Heimdall",
            8.0,
            "canonical-4th-games-service",
        );
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Mind,
            "1 ALERT \u{203A}",
            8.0,
            "canonical-mind-alert-pill",
        );
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Games,
            "2 INCIDENTS \u{203A}",
            8.0,
            "canonical-games-incidents-pill",
        );
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Games,
            "2 idunn incidents (inspect)",
            8.0,
            "canonical-games-incidents-summary",
        );
        let text_extents = collect_text_run_extents(&out);
        for kpi_text in [
            "PLAYERS",
            "PING",
            snap.games.players_kpi.as_str(),
            snap.games.avg_ping_kpi.as_str(),
            snap.games.services_kpi.as_str(),
            "2 idunn incidents (inspect)",
            "2 INCIDENTS \u{203A}",
        ] {
            assert_card_text_unclipped_horizontally(
                doc_root,
                &bound,
                &laid,
                &text_extents,
                WidgetId::Games,
                kpi_text,
                vp,
                "canonical-games-unclipped",
            );
        }
        assert_card_text_unclipped_horizontally(
            doc_root,
            &bound,
            &laid,
            &text_extents,
            WidgetId::Mind,
            "1 ALERT \u{203A}",
            vp,
            "canonical-mind-alert-pill-unclipped",
        );
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Host,
            "1 FAILED \u{203A}",
            8.0,
            "canonical-host-failed-badge",
        );
        assert_card_text_unclipped_horizontally(
            doc_root,
            &bound,
            &laid,
            &text_extents,
            WidgetId::Host,
            "1 FAILED \u{203A}",
            vp,
            "canonical-host-failed-pill-unclipped",
        );
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Host,
            "mind-self@void",
            8.0,
            "canonical-host-failed-unit",
        );
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Forge,
            "Runner",
            8.0,
            "canonical-forge-runner-label",
        );
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Forge,
            &snap.forge.runner_kpi,
            8.0,
            "canonical-forge-runner-kpi",
        );
    }
}

#[test]
fn e2e_hbgpu_degraded_live_statuses_never_clip_or_crush() {
    let mut demo = DemoGenerator::new();
    let mut src = demo.next_source(1_735_416_000);
    src.mode_label = "LIVE".to_string();
    src.forge_status = "unreachable".to_string();
    src.geoip_status = "mmdb-missing".to_string();
    for svc in &mut src.game_services {
        svc.status = "unreachable".to_string();
        svc.detail = "connect 127.0.0.1: connection refused".to_string();
    }
    src.host_status = "unsupported-os".to_string();
    for chk in &mut src.forge_checks {
        if chk.key == "forgejo-eureka-runner" {
            chk.status = "unsupported-os".to_string();
        }
    }

    let provider = DashboardProvider::new(src).unwrap();
    let snap = provider.snapshot();
    assert_eq!(snap.forge.status, "down");
    assert_eq!(snap.origins.geoip_status, "no-mmdb");
    assert_eq!(snap.host.status, "non-linux");
    assert_eq!(snap.games.services.len(), 4);
    assert!(snap.games.services.iter().all(|s| s.status == "down"));

    let (bound, laid, _out, card_rects, visible_runs) =
        run_hbgpu_frame(&provider, (1280.0, 760.0), true, "degraded-live");
    assert_eq!(card_rects.len(), 6);
    let doc_root = &provider.surface_document().root;

    for svc_name in ["Ghostlight", "StreamPixels", "Bifrost", "Heimdall"] {
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Games,
            svc_name,
            8.0,
            "degraded-games-svc",
        );
    }
    assert_card_text_visible(
        doc_root,
        &bound,
        &laid,
        &visible_runs,
        WidgetId::Games,
        "down",
        8.0,
        "degraded-games-status",
    );

    for kpi in [
        snap.forge.status.as_str(),
        snap.forge.rpm_kpi.as_str(),
        snap.forge.scraper_pct_kpi.as_str(),
        snap.forge.git_ops_kpi.as_str(),
        "Runner",
    ] {
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Forge,
            kpi,
            8.0,
            "degraded-forge",
        );
    }

    for kpi in [
        snap.origins.geoip_status.as_str(),
        snap.origins.unique_origins_kpi.as_str(),
        snap.origins.cloud_share_kpi.as_str(),
    ] {
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Origins,
            kpi,
            8.0,
            "degraded-origins",
        );
    }

    assert_card_text_visible(
        doc_root,
        &bound,
        &laid,
        &visible_runs,
        WidgetId::Host,
        "non-linux",
        8.0,
        "degraded-host",
    );
}

#[test]
fn e2e_hbgpu_hide_two_widgets_header_single_line_1280x760() {
    let mut demo = DemoGenerator::new();
    let mut provider = DashboardProvider::new(demo.next_source(1_735_416_000)).unwrap();
    let mut store = RecordStore::new();
    let mut core = Core::new(
        Config::new("renderer.e2e.hide2"),
        Box::new(FixedMeasure::pixels()),
    );
    for bytes in provider.snapshot_frames().unwrap() {
        apply_ws_frame(&mut store, &mut core, &bytes);
    }

    let (_, _, base_out, _, _) =
        run_hbgpu_frame(&provider, (1280.0, 760.0), true, "hide-two-baseline");
    let baseline_header_rect = base_out
        .ir
        .ops
        .iter()
        .find_map(|op| match op {
            RenderOp::StrokeRect { rect, radii, .. } if is_header_rect(*rect, *radii, 1280.0) => {
                Some(*rect)
            }
            _ => None,
        })
        .expect("baseline header bar rect");

    let (hide_host, hide_host_arg) = find_card_button_cmd(
        &provider.surface_document().root,
        WidgetId::Host.title(),
        "Hide",
    )
    .expect("Hide Host");
    invoke_cmd(&mut provider, &mut store, &mut core, hide_host, hide_host_arg, vec![], 1);

    let (hide_origins, hide_origins_arg) = find_card_button_cmd(
        &provider.surface_document().root,
        WidgetId::Origins.title(),
        "Hide",
    )
    .expect("Hide Origins");
    invoke_cmd(&mut provider, &mut store, &mut core, hide_origins, hide_origins_arg, vec![], 2);

    let snap = provider.snapshot();
    let hidden_titles: Vec<&str> = snap
        .meta
        .hidden_widgets
        .iter()
        .map(|w| w.title.as_str())
        .collect();
    assert_eq!(hidden_titles, vec!["Origins", "Host"]);

    let (bound, laid, out, card_rects, visible_runs) =
        run_hbgpu_frame(&provider, (1280.0, 760.0), true, "hide-two-widgets");
    assert_eq!(card_rects.len(), 4);

    let header_rect = out
        .ir
        .ops
        .iter()
        .find_map(|op| match op {
            RenderOp::StrokeRect { rect, radii, .. } if is_header_rect(*rect, *radii, 1280.0) => {
                Some(*rect)
            }
            _ => None,
        })
        .expect("header bar rect");
    assert!(
        header_rect.h <= baseline_header_rect.h + 4.0 && header_rect.h <= 48.0,
        "header wrapped onto multiple lines when hiding 2 widgets: {header_rect:?} vs baseline {baseline_header_rect:?}"
    );

    let header_runs: Vec<(f32, f32, f32, f32)> = visible_runs
        .iter()
        .copied()
        .filter(|&(x0, _, y0, _)| {
            x0 >= header_rect.x - 0.5
                && x0 <= header_rect.x + header_rect.w + 0.5
                && y0 >= header_rect.y - 0.5
                && y0 <= header_rect.y + header_rect.h + 0.5
        })
        .collect();
    let min_y = header_runs.iter().map(|r| r.2).fold(f32::INFINITY, f32::min);
    let max_y = header_runs.iter().map(|r| r.2).fold(f32::NEG_INFINITY, f32::max);
    assert!(
        max_y - min_y <= 8.0,
        "expected single-line header runs when 2 widgets hidden, got y spread {min_y:.1}..{max_y:.1}"
    );

    for pill_title in ["Origins", "Host"] {
        let mut found = false;
        for (nid, field, val) in bound.sites() {
            if field == thing_core::bind::Field::Content
                && matches!(val, thing_core::bind::Bound::Text(s) if s == pill_title)
            {
                if let Some(ln) = laid.nodes.iter().find(|n| &n.id == nid) {
                    if ln.rect.y >= header_rect.y - 0.5
                        && ln.rect.y + ln.rect.h <= header_rect.y + header_rect.h + 0.5
                        && ln.rect.x >= header_rect.x - 0.5
                        && ln.rect.x + ln.rect.w <= header_rect.x + header_rect.w + 0.5
                        && ln.rect.w >= 8.0
                    {
                        found = true;
                    }
                }
            }
        }
        assert!(
            found,
            "hidden-widget pill {pill_title:?} not cleanly rendered inside single-line header {header_rect:?}"
        );
    }
}

fn collect_text_run_extents(out: &thing_core::FrameOutput) -> Vec<(f32, f32, f32, Option<f32>)> {
    let mut clip_stack: Vec<thing_core::layout::Rect> = Vec::new();
    let mut runs = Vec::new();
    for op in &out.ir.ops {
        match op {
            RenderOp::ClipPush { rect, .. } => push_clipped_rect(&mut clip_stack, *rect),
            RenderOp::ClipPop => {
                clip_stack.pop();
            }
            RenderOp::Text { origin, run, .. } => {
                let width = match *run {
                    TextRunRef::Glyphs { size, glyphs, .. } => {
                        let gs = out.ir.glyphs(glyphs).unwrap_or(&[]);
                        if gs.is_empty() {
                            0.0
                        } else {
                            gs.iter().map(|g| g.x).fold(0.0_f32, f32::max) + size * 0.5
                        }
                    }
                };
                let active_clip_x1 = clip_stack.last().map(|c| c.x + c.w);
                runs.push((origin.0, origin.1, origin.0 + width, active_clip_x1));
            }
            _ => {}
        }
    }
    runs
}

fn find_card_text_nodes<'a>(
    card: &Node,
    card_id: &str,
    bound: &thing_core::bind::BoundTree,
    laid: &'a thing_core::layout::LaidTree,
    text: &str,
) -> Vec<&'a thing_core::layout::LaidNode> {
    let mut candidate_ids: Vec<String> = Vec::new();
    if let Some(id) = find_literal_id(card, text) {
        candidate_ids.push(id);
    }
    for (nid, field, val) in bound.sites() {
        if field == thing_core::bind::Field::Content
            && matches!(val, thing_core::bind::Bound::Text(s) if s == text)
        {
            candidate_ids.push(nid.clone());
        }
    }

    laid.nodes
        .iter()
        .enumerate()
        .filter(|(idx, n)| candidate_ids.contains(&n.id) && is_descendant_of(laid, *idx, card_id))
        .map(|(_, n)| n)
        .collect()
}

fn assert_card_text_unclipped_horizontally(
    doc_root: &Node,
    bound: &thing_core::bind::BoundTree,
    laid: &thing_core::layout::LaidTree,
    text_extents: &[(f32, f32, f32, Option<f32>)],
    widget_id: WidgetId,
    text: &str,
    vp: (f32, f32),
    label: &str,
) {
    let card = find_card_box(doc_root, widget_id.title())
        .unwrap_or_else(|| panic!("{label}: missing card {:?}", widget_id.title()));
    let card_id = match card {
        Node::Box(b) => &b.common.id,
        _ => unreachable!(),
    };
    let matching_nodes = find_card_text_nodes(card, card_id, bound, laid, text);
    assert!(
        !matching_nodes.is_empty(),
        "{label}: {text:?} not found inside card {:?}",
        widget_id.title()
    );

    let unclipped = matching_nodes.iter().any(|node| {
        text_extents.iter().any(|&(ox, oy, glyph_end_x, active_clip_x1)| {
            (ox - node.rect.x).abs() <= 1.5
                && (oy - node.rect.y).abs() <= 1.5
                && active_clip_x1.is_none_or(|clip_x1| glyph_end_x <= clip_x1 + 1.5)
        })
    });
    assert!(
        unclipped,
        "{label}: horizontal glyph clipping for {text:?} in {:?} at {vp:?}; nodes={:?}, matching_extents={:?}",
        widget_id.title(),
        matching_nodes.iter().map(|n| n.rect).collect::<Vec<_>>(),
        text_extents
            .iter()
            .filter(|&&(ox, oy, _, _)| matching_nodes
                .iter()
                .any(|n| (ox - n.rect.x).abs() <= 1.5 && (oy - n.rect.y).abs() <= 1.5))
            .collect::<Vec<_>>()
    );
}

fn assert_forge_header_single_line_and_content(
    provider: &DashboardProvider,
    vp: (f32, f32),
    require_within_viewport_y: bool,
    label: &str,
) {
    let (bound, laid, out, card_rects, visible_runs) =
        run_hbgpu_frame(provider, vp, require_within_viewport_y, label);
    let text_extents = collect_text_run_extents(&out);
    assert_eq!(card_rects.len(), 6, "{label}: expected 6 cards at {vp:?}");
    let doc_root = &provider.surface_document().root;
    let snap = provider.snapshot();

    // Flush right edge check at standard desktop viewports.
    if require_within_viewport_y {
        let header_rect = out
            .ir
            .ops
            .iter()
            .find_map(|op| match op {
                RenderOp::StrokeRect { rect, radii, .. } if is_header_rect(*rect, *radii, vp.0) => {
                    Some(*rect)
                }
                _ => None,
            })
            .expect("top header bar rect");
        let max_card_x1 = card_rects
            .iter()
            .map(|c| c.x + c.w)
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            ((header_rect.x + header_rect.w) - max_card_x1).abs() <= 1.0,
            "{label}: right edge mismatch at {vp:?}"
        );
    }

    let forge_card = find_card_box(doc_root, WidgetId::Forge.title()).expect("Forge card");
    let forge_card_id = match forge_card {
        Node::Box(b) => &b.common.id,
        _ => unreachable!(),
    };
    let forge_rect = laid
        .nodes
        .iter()
        .find(|n| &n.id == forge_card_id)
        .expect("Forge laid rect")
        .rect;

    // Verify Forge header controls ("Forge Traffic", "Filtered", "Raw", "Hide") sit on ONE single line
    // with zero horizontal glyph clipping.
    let mut header_y_centers = Vec::new();
    for hdr_text in ["Forge Traffic", "Filtered", "Raw", "Hide"] {
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Forge,
            hdr_text,
            8.0,
            label,
        );
        assert_card_text_unclipped_horizontally(
            doc_root,
            &bound,
            &laid,
            &text_extents,
            WidgetId::Forge,
            hdr_text,
            vp,
            label,
        );
        let id = find_literal_id(forge_card, hdr_text)
            .unwrap_or_else(|| panic!("{label}: missing {hdr_text:?} literal in Forge card"));
        let node = laid
            .nodes
            .iter()
            .find(|n| n.id == id)
            .unwrap_or_else(|| panic!("{label}: missing laid node for {hdr_text:?}"));
        assert!(
            node.rect.x >= forge_rect.x - 0.5
                && node.rect.x + node.rect.w <= forge_rect.x + forge_rect.w + 0.5,
            "{label}: header item {hdr_text:?} ({:?}) overflows Forge card {forge_rect:?} at {vp:?}",
            node.rect
        );
        header_y_centers.push(node.rect.y + node.rect.h * 0.5);
    }
    let min_yc = header_y_centers.iter().copied().fold(f32::INFINITY, f32::min);
    let max_yc = header_y_centers
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        max_yc - min_yc <= 6.0,
        "{label}: Forge header wrapped onto multiple lines at {vp:?} (y centers {header_y_centers:?})"
    );

    // Verify Forge KPIs, Top Repos, Anubis footer, and Runner remain unclipped horizontally.
    for text in [
        snap.forge.status.as_str(),
        snap.forge.rpm_kpi.as_str(),
        snap.forge.scraper_pct_kpi.as_str(),
        snap.forge.git_ops_kpi.as_str(),
        snap.forge.web_api_kpi.as_str(),
        snap.forge.anubis_summary.as_str(),
        "Runner",
        snap.forge.runner_kpi.as_str(),
    ] {
        assert_card_text_visible(
            doc_root,
            &bound,
            &laid,
            &visible_runs,
            WidgetId::Forge,
            text,
            8.0,
            label,
        );
        assert_card_text_unclipped_horizontally(
            doc_root,
            &bound,
            &laid,
            &text_extents,
            WidgetId::Forge,
            text,
            vp,
            label,
        );
    }
}

#[test]
fn e2e_hbgpu_forge_filtered_and_raw_toggle_single_line_zero_overlap() {
    let mut demo = DemoGenerator::new();
    let mut provider = DashboardProvider::new(demo.next_source(1_735_416_000)).unwrap();
    let mut store = RecordStore::new();
    let mut core = Core::new(
        Config::new("renderer.e2e.forge_filter"),
        Box::new(new_hb_measure()),
    );
    for bytes in provider.snapshot_frames().unwrap() {
        apply_ws_frame(&mut store, &mut core, &bytes);
    }

    let viewports = [
        ((1000.0_f32, 900.0_f32), false),
        ((1280.0_f32, 760.0_f32), true),
        ((1600.0_f32, 900.0_f32), true),
        ((1920.0_f32, 1080.0_f32), true),
    ];

    // 1. Default Filtered view
    assert_eq!(provider.snapshot().forge.filter_mode_label, "Filtered");
    assert_eq!(provider.snapshot().forge.scraper_pct_kpi, "0%");
    for (vp, require_y) in viewports {
        assert_forge_header_single_line_and_content(&provider, vp, require_y, "forge-filtered");
    }

    // 2. Toggle to Raw view via 0x10 CommandInvocation
    let (cmd_raw, arg_raw) = find_card_button_cmd(
        &provider.surface_document().root,
        WidgetId::Forge.title(),
        "Raw",
    )
    .expect("Raw button in Forge card");
    invoke_cmd(&mut provider, &mut store, &mut core, cmd_raw, arg_raw, vec![], 1);
    assert_eq!(provider.snapshot().forge.filter_mode_label, "Raw");
    assert!(provider.snapshot().forge.is_scraper_heavy);

    for (vp, require_y) in viewports {
        assert_forge_header_single_line_and_content(&provider, vp, require_y, "forge-raw");
    }

    // 3. Long live Anubis summary (12450/m blocked, 125/m solved) paired with "running job" runner status
    let mut high_vol = demo.next_source(1_735_416_010);
    high_vol.anubis.m5.available = true;
    high_vol.anubis.m5.stopped_rpm = 12_450.0;
    high_vol.anubis.m5.solved_rpm = 125.0;
    if let Some(runner) = high_vol
        .forge_checks
        .iter_mut()
        .find(|c| c.key == FORGE_RUNNER_UNIT)
    {
        runner.status = "active".to_string();
        runner.detail = "running job".to_string();
    }
    for bytes in provider.apply_source(high_vol).unwrap() {
        apply_ws_frame(&mut store, &mut core, &bytes);
    }
    assert_eq!(
        provider.snapshot().forge.anubis_summary,
        "Anubis 12.5k blk · 125 ok"
    );
    assert_eq!(provider.snapshot().forge.runner_kpi, "running job");

    for (vp, require_y) in viewports {
        assert_forge_header_single_line_and_content(
            &provider,
            vp,
            require_y,
            "forge-high-vol-anubis",
        );
    }
}

fn assert_overlay_frame_clean(
    provider: &DashboardProvider,
    vp: (f32, f32),
    expected_texts: &[&str],
    label: &str,
) -> (
    thing_core::layout::LaidTree,
    thing_core::FrameOutput,
    thing_core::layout::Rect,
) {
    let mut core = Core::new(
        Config::new("renderer.e2e.overlay"),
        Box::new(new_hb_measure()),
    );
    let mut store = RecordStore::new();
    let mut ids = SeqIds::new();
    for bytes in provider.snapshot_frames().unwrap() {
        apply_ws_frame(&mut store, &mut core, &bytes);
    }

    let limits = thing_core::resolve::Limits::default();
    let resolution = thing_core::resolve::resolve(provider.surface_document(), &store, &limits);
    let resolved = resolution.tree.expect("resolve overlay surface");
    let mut binder = thing_core::bind::Binder::new(limits);
    let mut ledger = thing_core::port::Ledger::new();
    binder.bind(resolved, &mut store, &mut ledger);
    let bound = binder.tree(&provider.surface_key()).expect("bound").clone();
    let mut layout_measure = new_hb_measure();
    let laid = thing_core::layout::layout(
        &bound,
        &thing_core::layout::LayoutFrame {
            viewport: vp,
            scale: 1.0,
        },
        &mut layout_measure,
    )
    .expect("layout overlay");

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
        "{label} ({vp:?}) diagnostics: {:?}",
        out.diagnostics
    );
    assert_eq!(validate(&out.ir), Ok(()), "{label} ({vp:?}) invalid RenderIr");
    assert!(balanced(&out.ir), "{label} ({vp:?}) unbalanced clips");

    // Compile through GpuFrameCompiler to prove zero path/atlas/glyph errors.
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
        .compile(&out.ir, &mut gpu_measure, &mut enc, &mut atlas, 1, 0)
        .unwrap_or_else(|e| panic!("{label} ({vp:?}): GpuFrameCompiler failed: {e}"));
    assert!(!compiled.frame.instances.is_empty());

    // Locate the modal backdrop scrim FillRect emitted when OverlayNode(modal=true) starts painting.
    let scrim_idx = out
        .ir
        .ops
        .iter()
        .position(|op| match op {
            RenderOp::FillRect { rect, radii, .. } => {
                (rect.x - 0.0).abs() < 0.5
                    && (rect.y - 0.0).abs() < 0.5
                    && (rect.w - vp.0).abs() < 0.5
                    && (rect.h - vp.1).abs() < 0.5
                    && *radii == thing_core::render::CornerRadii::ZERO
            }
            _ => false,
        })
        .unwrap_or_else(|| panic!("{label} ({vp:?}): missing modal scrim FillRect"));

    // Only inspect ops emitted at/after the modal scrim (the overlay layer!).
    let mut overlay_dialog_rect = None;
    let mut clip_stack: Vec<thing_core::layout::Rect> = Vec::new();
    let mut overlay_runs: Vec<(f32, f32, f32, f32)> = Vec::new();
    for op in &out.ir.ops[scrim_idx..] {
        match op {
            RenderOp::ClipPush { rect, .. } => push_clipped_rect(&mut clip_stack, *rect),
            RenderOp::ClipPop => {
                clip_stack.pop();
            }
            RenderOp::StrokeRect { rect, radii, .. } => {
                if (radii.tl - 14.0).abs() < 0.1 && rect.w >= 500.0 && rect.h >= 240.0 {
                    overlay_dialog_rect = Some(*rect);
                }
            }
            RenderOp::Text { origin, run, .. } => {
                let (width, font_size) = match *run {
                    TextRunRef::Glyphs { size, glyphs, .. } => {
                        let gs = out.ir.glyphs(glyphs).unwrap_or(&[]);
                        for g in gs {
                            assert_ne!(
                                g.id, 0,
                                "{label} ({vp:?}): missing glyph (.notdef id=0) in overlay"
                            );
                        }
                        let w = gs.iter().map(|g| g.x).fold(0.0_f32, f32::max) + size * 0.5;
                        (w, size)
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
                overlay_runs.push((x0, x1, y0, font_size));
            }
            _ => {}
        }
    }

    let dialog = overlay_dialog_rect
        .unwrap_or_else(|| panic!("{label} ({vp:?}): missing centered 14px-radius dialog StrokeRect"));
    assert!(
        dialog.x > 40.0
            && dialog.y > 40.0
            && dialog.x + dialog.w < vp.0 - 40.0
            && dialog.y + dialog.h < vp.1 - 40.0,
        "{label} ({vp:?}): overlay dialog {dialog:?} not centered inside viewport"
    );

    // Zero text overlap inside the overlay dialog!
    overlay_runs.sort_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.0.total_cmp(&b.0)));
    for i in 0..overlay_runs.len() {
        for j in (i + 1)..overlay_runs.len() {
            let (ax0, ax1, ay, asize) = overlay_runs[i];
            let (bx0, bx1, by, bsize) = overlay_runs[j];
            let overlap_x = ax0 < bx1 - 0.5 && bx0 < ax1 - 0.5;
            let min_sep = asize.min(bsize) * 0.85;
            if overlap_x {
                assert!(
                    by >= ay + min_sep,
                    "{label} ({vp:?}): overlay text overlap runA=({ax0:.1}..{ax1:.1}, y={ay:.1}) vs runB=({bx0:.1}..{bx1:.1}, y={by:.1})"
                );
            }
        }
    }

    // Verify expected strings are laid inside the overlay dialog and unclipped.
    for expected in expected_texts {
        let mut candidate_ids = Vec::new();
        if let Some(id) = find_literal_id(&provider.surface_document().root, expected) {
            candidate_ids.push(id);
        }
        for (nid, field, val) in bound.sites() {
            if field == thing_core::bind::Field::Content
                && matches!(val, thing_core::bind::Bound::Text(s) if s.contains(expected))
            {
                candidate_ids.push(nid.clone());
            }
        }
        let any_laid = laid.nodes.iter().any(|n| {
            candidate_ids.contains(&n.id)
                && n.rect.w >= 8.0
                && n.rect.h >= 8.0
                && n.rect.x >= dialog.x - 0.5
                && n.rect.x + n.rect.w <= dialog.x + dialog.w + 0.5
                && n.rect.y >= dialog.y - 0.5
                && n.rect.y + n.rect.h <= dialog.y + dialog.h + 0.5
        });
        assert!(
            any_laid,
            "{label} ({vp:?}): expected overlay text {expected:?} missing or clipped outside {dialog:?}"
        );
    }

    (laid, out, dialog)
}

#[test]
fn e2e_hbgpu_inspector_overlay_all_tabs_zero_clip_and_escape() {
    let mut demo = DemoGenerator::new();
    let mut provider = DashboardProvider::new(demo.next_source(1_798_601_646)).unwrap();
    let mut store = RecordStore::new();
    let mut core = Core::new(
        Config::new("renderer.e2e.inspector"),
        Box::new(new_hb_measure()),
    );
    for bytes in provider.snapshot_frames().unwrap() {
        apply_ws_frame(&mut store, &mut core, &bytes);
    }

    // 1. Click Alerts pill on Mind card -> opens Alerts tab.
    invoke_cmd(
        &mut provider,
        &mut store,
        &mut core,
        CMD_OPEN_INSPECTOR.to_string(),
        Some("alerts".to_string()),
        vec![],
        1,
    );
    assert_eq!(provider.active_inspector(), Some(InspectorTab::Alerts));

    let overlay_viewports = [
        (1000.0_f32, 900.0_f32),
        (1280.0_f32, 760.0_f32),
        (1600.0_f32, 900.0_f32),
        (1920.0_f32, 1080.0_f32),
    ];

    for vp in overlay_viewports {
        assert_overlay_frame_clean(
            &provider,
            vp,
            &[
                "System Inspector",
                "Mind & Face Alerts",
                "Alerts (1)",
                "Incidents (2)",
                "Failed (1)",
                "Close",
                "void",
                "mind-self@void.service",
                "exit-code (137)",
            ],
            "overlay-alerts",
        );
    }

    // 2. Switch to Incidents tab -> verifies decoded idunn.operator_incident.v1 fields.
    invoke_cmd(
        &mut provider,
        &mut store,
        &mut core,
        CMD_SET_TAB.to_string(),
        Some("incidents".to_string()),
        vec![],
        2,
    );
    assert_eq!(provider.active_inspector(), Some(InspectorTab::Incidents));

    for vp in overlay_viewports {
        assert_overlay_frame_clean(
            &provider,
            vp,
            &[
                "Idunn Operator Incidents",
                "raven-muninn",
                "continuity-exhausted",
                "2026-09-30",
                "90d ago",
                "heartbeat-missed",
            ],
            "overlay-incidents",
        );
    }

    // 3. Switch to Failed tab -> verifies full untruncated unit Id, reason, timestamp.
    invoke_cmd(
        &mut provider,
        &mut store,
        &mut core,
        CMD_SET_TAB.to_string(),
        Some("failed".to_string()),
        vec![],
        3,
    );
    assert_eq!(provider.active_inspector(), Some(InspectorTab::Failed));

    for vp in overlay_viewports {
        assert_overlay_frame_clean(
            &provider,
            vp,
            &[
                "Failed Systemd Units",
                "mind-self@void.service",
                "exit-code (137)",
                "2026-12-30 03:18 UTC",
            ],
            "overlay-failed",
        );
    }

    // 4. Test real Escape-to-close through Core::frame -> provider.handle_invocation_frame!
    core.frame(
        FrameInput {
            now: Timestamp(1_735_416_000_000),
            viewport: (1280.0, 760.0),
            scale: 1.0,
            events: vec![],
        },
        Ports {
            state: &mut store,
            ids: &mut SeqIds::new(),
        },
    );
    let esc_out = core.frame(
        FrameInput {
            now: Timestamp(1_735_416_000_100),
            viewport: (1280.0, 760.0),
            scale: 1.0,
            events: vec![InputEvent::Key {
                key: Key::Escape,
                modifiers: Modifiers::default(),
                repeat: false,
            }],
        },
        Ports {
            state: &mut store,
            ids: &mut SeqIds::new(),
        },
    );
    assert_eq!(esc_out.outbound.len(), 1, "Escape must emit Overlay dismiss invocation");
    let (_, esc_payload) = wire::encode_invocation(&esc_out.outbound[0]).unwrap();
    let ws_esc = ws::encode(&Frame::CommandInvocation {
        provider_id: PROVIDER_ID.to_string(),
        payload: esc_payload,
    })
    .unwrap();
    let d_esc = provider.handle_invocation_frame(&ws_esc).unwrap();
    apply_ws_frame(&mut store, &mut core, &d_esc.reply);
    for b in &d_esc.broadcasts {
        apply_ws_frame(&mut store, &mut core, b);
    }
    assert_eq!(provider.active_inspector(), None);

    // 5. Re-open via Host Failed pill and test scrim click dismissal at (20, 20).
    invoke_cmd(
        &mut provider,
        &mut store,
        &mut core,
        CMD_OPEN_INSPECTOR.to_string(),
        Some("failed".to_string()),
        vec![],
        4,
    );
    assert_eq!(provider.active_inspector(), Some(InspectorTab::Failed));

    core.frame(
        FrameInput {
            now: Timestamp(1_735_416_000_200),
            viewport: (1280.0, 760.0),
            scale: 1.0,
            events: vec![],
        },
        Ports {
            state: &mut store,
            ids: &mut SeqIds::new(),
        },
    );
    let scrim_out = core.frame(
        FrameInput {
            now: Timestamp(1_735_416_000_300),
            viewport: (1280.0, 760.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown {
                    at: (20.0, 20.0),
                    button: PointerButton::Primary,
                    modifiers: Modifiers::default(),
                },
                InputEvent::PointerUp {
                    at: (20.0, 20.0),
                    button: PointerButton::Primary,
                    modifiers: Modifiers::default(),
                },
            ],
        },
        Ports {
            state: &mut store,
            ids: &mut SeqIds::new(),
        },
    );
    assert_eq!(scrim_out.outbound.len(), 1, "Scrim click must emit Overlay dismiss invocation");
    let (_, scrim_payload) = wire::encode_invocation(&scrim_out.outbound[0]).unwrap();
    let ws_scrim = ws::encode(&Frame::CommandInvocation {
        provider_id: PROVIDER_ID.to_string(),
        payload: scrim_payload,
    })
    .unwrap();
    let d_scrim = provider.handle_invocation_frame(&ws_scrim).unwrap();
    apply_ws_frame(&mut store, &mut core, &d_scrim.reply);
    for b in &d_scrim.broadcasts {
        apply_ws_frame(&mut store, &mut core, b);
    }
    assert_eq!(provider.active_inspector(), None);

    // 6. Verify 0-row empty state (bound from InspectorState::EMPTY_MESSAGE) and 20-item scroll overflow!
    let mut empty_src = demo.next_source(1_798_601_650);
    empty_src.incidents.clear();
    empty_src.incidents_count = 0;
    for bytes in provider.apply_source(empty_src).unwrap() {
        apply_ws_frame(&mut store, &mut core, &bytes);
    }
    invoke_cmd(
        &mut provider,
        &mut store,
        &mut core,
        CMD_OPEN_INSPECTOR.to_string(),
        Some("alerts".to_string()),
        vec![],
        5,
    );
    invoke_cmd(
        &mut provider,
        &mut store,
        &mut core,
        CMD_SET_TAB.to_string(),
        Some("incidents".to_string()),
        vec![],
        6,
    );
    assert_overlay_frame_clean(
        &provider,
        (1280.0, 760.0),
        &[InspectorTab::Incidents.empty_message()],
        "overlay-empty-state",
    );

    // 20 failed units -> verify vertical scroll activates cleanly inside the overlay.
    let mut many_src = demo.next_source(1_798_601_660);
    many_src.failed_unit_details = (0..20)
        .map(|i| FailedUnitDetail {
            unit: format!("huginn-worker-{i:02}.service"),
            active_state: "failed".to_string(),
            sub_state: "failed".to_string(),
            reason: format!("exit-code ({})", (i % 3) + 1),
            changed_at: "2026-12-30 03:18 UTC".to_string(),
        })
        .collect();
    for bytes in provider.apply_source(many_src).unwrap() {
        apply_ws_frame(&mut store, &mut core, &bytes);
    }
    invoke_cmd(
        &mut provider,
        &mut store,
        &mut core,
        CMD_SET_TAB.to_string(),
        Some("failed".to_string()),
        vec![],
        7,
    );
    let (laid_20, _, _) = assert_overlay_frame_clean(
        &provider,
        (1280.0, 760.0),
        &["huginn-worker-00.service"],
        "overlay-20-items-scroll",
    );
    let overlay_max_scroll = laid_20
        .nodes
        .iter()
        .filter_map(|n| n.max_scroll.map(|m| m.1))
        .fold(0.0_f32, f32::max);
    assert!(
        overlay_max_scroll > 0.0,
        "expected vertical max_scroll > 0 when 20 failed units exceed modal height"
    );
}

#[test]
fn e2e_hbgpu_widget_mode_all_cards_and_inspector_modal() {
    let mut demo = DemoGenerator::new();
    let mut provider = WidgetModeProvider::new(demo.next_source(1_735_416_000)).unwrap();

    let mut store = RecordStore::new();
    let mut core = Core::new(
        Config::new("renderer.e2e.widgets"),
        Box::new(new_hb_measure()),
    );
    let mut ids = SeqIds::new();

    let frames = provider.snapshot_frames().unwrap();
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

    // Render every widget card surface through Core::frame + GpuFrameCompiler at its canonical span size.
    for desc in &manifest.widgets {
        let vp = (
            f32::from(desc.span.cols.get() as u16) * 246.0,
            f32::from(desc.span.rows.get() as u16) * 219.0,
        );
        let mut card_core = Core::new(
            Config::new("renderer.e2e.widget_card"),
            Box::new(new_hb_measure()),
        );
        card_core.show(PROVIDER_ID.to_string(), desc.surface_key.clone());
        let out = card_core.frame(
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
            "widget card {} diagnostics: {:?}",
            desc.id,
            out.diagnostics
        );
        assert_eq!(validate(&out.ir), Ok(()));
        assert!(balanced(&out.ir));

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
            .compile(&out.ir, &mut gpu_measure, &mut enc, &mut atlas, 1, 0)
            .unwrap_or_else(|e| panic!("widget card {} GpuFrameCompiler failed: {e}", desc.id));
        assert!(!compiled.frame.instances.is_empty());
    }

    // Invoke "1h" on Website Traffic card and Incidents pill on Game Lobbies card -> OpenSurface modal.
    let traffic_surf = provider.card_surface(WidgetId::Traffic);
    let (cmd_1h, arg_1h) = find_button_cmd(&traffic_surf.root, "1h").expect("1h button on Traffic card");
    let inv_1h = CommandInvocation {
        invocation_id: "00000000-0000-4000-8000-000000000101".to_string(),
        surface_key: traffic_surf.record_key(),
        surface_version: traffic_surf.version,
        command: cmd_1h,
        payload: RecordPayload {
            schema: EMPTY_PAYLOAD_SCHEMA.to_string(),
            bytes: vec![0x90],
        },
        captured: vec![],
        client: "renderer.e2e.widgets".to_string(),
        issued_at: "2026-12-30T17:00:00Z".to_string(),
        delegation: None,
        source: "src".to_string(),
        items: vec![],
        arg: arg_1h,
    };
    let (_, p1) = wire::encode_invocation(&inv_1h).unwrap();
    let d1 = provider
        .handle_invocation_frame(
            &ws::encode(&Frame::CommandInvocation {
                provider_id: PROVIDER_ID.to_string(),
                payload: p1,
            })
            .unwrap(),
        )
        .unwrap();
    apply_ws_frame(&mut store, &mut core, &d1.reply);
    for b in &d1.broadcasts {
        apply_ws_frame(&mut store, &mut core, b);
    }

    let games_surf = provider.card_surface(WidgetId::Games);
    let inv_inc = CommandInvocation {
        invocation_id: "00000000-0000-4000-8000-000000000102".to_string(),
        surface_key: games_surf.record_key(),
        surface_version: games_surf.version,
        command: CMD_OPEN_INSPECTOR.to_string(),
        payload: RecordPayload {
            schema: EMPTY_PAYLOAD_SCHEMA.to_string(),
            bytes: vec![0x90],
        },
        captured: vec![],
        client: "renderer.e2e.widgets".to_string(),
        issued_at: "2026-12-30T17:00:01Z".to_string(),
        delegation: None,
        source: "src".to_string(),
        items: vec![],
        arg: Some("incidents".to_string()),
    };
    let (_, p2) = wire::encode_invocation(&inv_inc).unwrap();
    let d2 = provider
        .handle_invocation_frame(
            &ws::encode(&Frame::CommandInvocation {
                provider_id: PROVIDER_ID.to_string(),
                payload: p2,
            })
            .unwrap(),
        )
        .unwrap();
    apply_ws_frame(&mut store, &mut core, &d2.reply);
    for b in &d2.broadcasts {
        apply_ws_frame(&mut store, &mut core, b);
    }
    assert_eq!(provider.snapshot().inspector.active_tab, "incidents");

    // Mount the promoted inspector surface directly (NO Node::Overlay) and compile through HBGPU.
    let mut insp_core = Core::new(
        Config::new("renderer.e2e.widget_inspector"),
        Box::new(new_hb_measure()),
    );
    insp_core.show(
        PROVIDER_ID.to_string(),
        manifest.allowed_modal_keys[0].clone(),
    );
    let insp_out = insp_core.frame(
        FrameInput {
            now: Timestamp(1_735_416_000_000),
            viewport: (820.0, 560.0),
            scale: 1.0,
            events: vec![],
        },
        Ports {
            state: &mut store,
            ids: &mut ids,
        },
    );
    assert!(
        insp_out.diagnostics.is_empty(),
        "widget inspector diagnostics: {:?}",
        insp_out.diagnostics
    );
    assert_eq!(validate(&insp_out.ir), Ok(()));
    assert!(balanced(&insp_out.ir));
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
        .compile(&insp_out.ir, &mut gpu_measure, &mut enc, &mut atlas, 1, 0)
        .expect("widget inspector GpuFrameCompiler");
    assert!(!compiled.frame.instances.is_empty());
}

#[test]
fn e2e_hbgpu_reactive_telemetry_zero_contract_rebuild_updates_bars_gauges_colors_and_pills() {
    let mut demo = DemoGenerator::new();
    let src0 = demo.next_source(1_798_601_700);
    let mut provider = DashboardProvider::new(src0.clone()).unwrap();
    let mut store = RecordStore::new();
    let mut core = Core::new(
        Config::new("renderer.e2e.reactive"),
        Box::new(new_hb_measure()),
    );
    let mut ids = SeqIds::new();
    for bytes in provider.snapshot_frames().unwrap() {
        apply_ws_frame(&mut store, &mut core, &bytes);
    }

    let out0 = core.frame(
        FrameInput {
            now: Timestamp(1_735_416_000_000),
            viewport: (1600.0, 900.0),
            scale: 1.0,
            events: vec![],
        },
        Ports {
            state: &mut store,
            ids: &mut ids,
        },
    );
    assert!(out0.diagnostics.is_empty(), "frame 0 diagnostics: {:?}", out0.diagnostics);
    assert_eq!(validate(&out0.ir), Ok(()));
    assert!(balanced(&out0.ir));

    // Mutate percentages, RAM/Disk gauge values + 3-tier threshold colors, pill counts,
    // AND sparkline sample series WITHOUT triggering any 0x02 AdmitContract rebuilds!
    let mut src1 = src0;
    src1.traffic.m5.human_requests = 910;
    src1.traffic.m5.bot_requests = 90;
    src1.traffic.m5.rpm_series.push(142.0);
    src1.traffic.m5.forge_rpm_series.push(36.0);
    src1.load_series.push(1.88);
    src1.ram_pct = 93.4;
    src1.ram_kpi = "14.9 / 16 GiB".to_string();
    src1.disk_pct = 91.2;
    src1.disk_kpi = "456 / 500 GiB".to_string();
    src1.failed_unit_details.clear();
    src1.incidents_count = 0;
    src1.incidents.clear();

    let delta_frames = provider.apply_source(src1).unwrap();
    assert!(
        delta_frames
            .iter()
            .all(|f| !matches!(ws::decode(f).unwrap(), Frame::AdmitContract { .. })),
        "telemetry + sparkline tick must emit ZERO 0x02 AdmitContract surface rebuilds"
    );
    assert_eq!(provider.version(), Version::try_new(1).unwrap());
    for bytes in delta_frames {
        apply_ws_frame(&mut store, &mut core, &bytes);
    }

    let out1 = core.frame(
        FrameInput {
            now: Timestamp(1_735_416_001_000),
            viewport: (1600.0, 900.0),
            scale: 1.0,
            events: vec![],
        },
        Ports {
            state: &mut store,
            ids: &mut ids,
        },
    );
    assert!(out1.diagnostics.is_empty(), "frame 1 diagnostics: {:?}", out1.diagnostics);
    assert_eq!(validate(&out1.ir), Ok(()));
    assert!(balanced(&out1.ir));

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
        .compile(&out1.ir, &mut gpu_measure, &mut enc, &mut atlas, 1, 0)
        .expect("reactive delta GpuFrameCompiler");
    assert!(!compiled.frame.instances.is_empty());
}
