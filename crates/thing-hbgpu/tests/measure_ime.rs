//! Ported pixel IME click/caret placement tests using HbGpuMeasure.

use std::path::PathBuf;

use thing_contract::*;
use thing_core::bind::Binder;
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton};
use thing_core::layout::{LayoutFrame, Measure, Rect, TextDir, TextRequest, layout};
use thing_core::port::Ledger;
use thing_core::render::{FillPaint, Placed, RenderInput, RenderOp, ScrollOffsets, Session, render};
use thing_core::resolve::{Limits, resolve};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, FrameOutput, Ports};
use thing_hbgpu::{HbGpuMeasure, RichSpan, ShapeParagraph};
use thing_testkit::build::*;
use thing_testkit::ids::SeqIds;
use thing_testkit::mem_state::MemState;

fn font_bytes(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../Resources/Fonts")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn pixel_measure() -> HbGpuMeasure {
    let mut m = HbGpuMeasure::new();
    m.register_font(font_bytes("UbuntuSansMono.ttf"), 400.0, 100.0, 0.0)
        .unwrap();
    m
}

fn down(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerDown {
        at,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    }
}

fn up(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerUp {
        at,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    }
}

fn key(k: Key) -> InputEvent {
    InputEvent::Key {
        key: k,
        modifiers: Modifiers::default(),
        repeat: false,
    }
}

fn single_input_doc(id: &str, initial: &str, multiline: bool) -> SurfaceDocument {
    let ti = Node::TextInput(TextInputNode {
        common: common(id),
        multiline,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text(initial),
        submit: command("go"),
        on_change: None,
        enabled: None,
        read_only: None,
        max_length: None,
    });
    let mut root = BoxNode {
        common: common("root"),
        style: BoxStyle {
            size: size2(pct(100.0), DimensionVal::Content),
            overflow: Overflow::Visible,
            padding: edges(px(0.0)),
            gap: size2(px(0.0), px(0.0)),
            grow: non_neg(0.0),
            justify_content: ContentAlign::Start,
            ..style()
        },
        paint: plain_paint(),
        role: Role::Group,
        children: vec![ti],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    };
    root.style.padding.left = px(16.0);
    let decl = CommandDecl {
        id: "go".into(),
        payload_schema: "gamecult.thing3.test.go.v1".into(),
        captures: vec![nid(id)],
        confirm: None,
    };
    SurfaceDocument {
        provider_id: "provider.pointer".into(),
        label: seg("pointer"),
        version: ver(1),
        title: "t".into(),
        root: Node::Box(root),
        commands: vec![decl],
        shortcuts: vec![],
        styles: None,
    }
}

fn placed_for(
    doc: &SurfaceDocument,
    scale: f32,
    mut measure: Box<dyn Measure>,
) -> Vec<Placed> {
    let mut state = MemState::new();
    state.put(&doc.provider_id, doc);
    let limits = Limits::default();
    let resolved = resolve(doc, &state, &limits).tree.expect("resolves");
    let mut ledger = Ledger::new();
    let mut binder = Binder::new(limits);
    binder.bind(resolved, &mut state, &mut ledger);
    let tree = binder.tree(&doc.record_key()).expect("bound");
    let laid = layout(
        tree,
        &LayoutFrame {
            viewport: (800.0, 600.0),
            scale,
        },
        measure.as_mut(),
    )
    .expect("lays out");
    let theme = Theme::std();
    let input = RenderInput {
        scale,
        viewport: (800.0, 600.0),
        scroll: &ScrollOffsets::default(),
        theme: &theme,
        session: Session::EMPTY,
    };
    render(tree, &laid, &input, measure.as_mut()).placed
}

fn placed_node<'a>(placed: &'a [Placed], id: &str) -> &'a Placed {
    placed
        .iter()
        .find(|p| p.id.as_str() == id)
        .unwrap_or_else(|| panic!("no node {id}"))
}

fn fill_rects_of(output: &FrameOutput, token: &str) -> Vec<Rect> {
    let color = Theme::std().colors[token];
    output
        .ir
        .ops
        .iter()
        .filter_map(|cmd| match cmd {
            RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == color => Some(*rect),
            _ => None,
        })
        .collect()
}

fn caret_rects(output: &FrameOutput) -> Vec<Rect> {
    fill_rects_of(output, "thing.caret")
}

fn selection_fill_rects(output: &FrameOutput) -> Vec<Rect> {
    fill_rects_of(output, "thing.selection")
}

fn composition_fill_rects(output: &FrameOutput) -> Vec<Rect> {
    fill_rects_of(output, "thing.composition")
}

fn drag(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerMove {
        at,
        buttons: 1,
        modifiers: Modifiers::default(),
    }
}

fn sized_input_doc(id: &str, initial: &str, multiline: bool, box_w: f64) -> SurfaceDocument {
    let mut doc = single_input_doc(id, initial, multiline);
    if let Node::Box(root) = &mut doc.root {
        root.style.size = size2(px(box_w), DimensionVal::Content);
    }
    doc
}

struct Host {
    core: Core,
    state: MemState,
    ids: SeqIds,
    scale: f32,
    now: i64,
}

impl Host {
    fn new(
        mut state: MemState,
        doc: &SurfaceDocument,
        scale: f32,
        measure: Box<dyn Measure>,
    ) -> Self {
        state.put(&doc.provider_id, doc);
        let mut core = Core::new(Config::new("renderer.test"), measure);
        core.show(doc.provider_id.clone(), doc.record_key());
        let mut host = Self {
            core,
            state,
            ids: SeqIds::new(),
            scale,
            now: 0,
        };
        host.frame(vec![]);
        host
    }

    fn frame(&mut self, events: Vec<InputEvent>) -> FrameOutput {
        self.now += 1;
        self.core.frame(
            FrameInput {
                now: Timestamp(self.now),
                viewport: (800.0, 600.0),
                scale: self.scale,
                events,
            },
            Ports {
                state: &mut self.state,
                ids: &mut self.ids,
            },
        )
    }
}

#[test]
fn press_places_caret_with_hbgpu_measure() {
    let text = "a漢e\u{0301}z";
    for (label, scale) in [("Pixel@1.0", 1.0_f32), ("Pixel@1.5", 1.5_f32)] {
        let doc = single_input_doc("field", text, false);
        let placed = placed_for(&doc, scale, Box::new(pixel_measure()));
        let p = placed_node(&placed, "field");
        let content = p.content.expect("content");

        let mut stop_m = pixel_measure();
        stop_m.set_theme(&Theme::std());
        let id = nid("field");
        let tl = stop_m.text(
            &TextRequest {
                node: &id,
                text,
                style_token: "thing.text",
                wrap: false,
                max_lines: Some(1),
                ellipsis: false,
                geometry: true,
                axes: &[],
                features: &[],
                spans: &[],
            },
            content.w,
        );
        let stops = &tl.lines[0].stops;
        let target_byte = 4_u32;
        let stop = stops
            .iter()
            .find(|s| s.byte == target_byte)
            .expect("stop at byte 4");
        let mid_y = content.y + tl.lines[0].height * 0.5;

        let mut host = Host::new(MemState::new(), &doc, scale, Box::new(pixel_measure()));
        let clicked = host.frame(vec![
            down((content.x + stop.x, mid_y)),
            up((content.x + stop.x, mid_y)),
        ]);
        let ime = clicked.ime.as_ref().expect("ime after click");
        assert_eq!(ime.window.selection, (target_byte, target_byte), "{label}");
        assert_eq!(caret_rects(&clicked), vec![ime.caret], "{label}");

        host.frame(vec![InputEvent::Text("!".into())]);
        let sub = host.frame(vec![key(Key::Enter)]);
        assert_eq!(
            sub.outbound[0].captured[0].value,
            InputValue::Text(TextValue {
                value: "a漢!e\u{0301}z".into(),
            }),
            "{label}"
        );
    }
}

#[test]
fn multiline_press_selects_correct_line_hbgpu() {
    let doc = single_input_doc("field", "first\nsecond", true);
    let placed = placed_for(&doc, 1.0_f32, Box::new(pixel_measure()));
    let content = placed_node(&placed, "field").content.expect("content");
    let mut m = pixel_measure();
    m.set_theme(&Theme::std());
    let id = nid("field");
    let tl = m.text(
        &TextRequest {
            node: &id,
            text: "first\nsecond",
            style_token: "thing.text",
            wrap: true,
            max_lines: None,
            ellipsis: false,
            geometry: true,
            axes: &[],
            features: &[],
            spans: &[],
        },
        content.w,
    );
    assert!(tl.lines.len() >= 2);
    let line1 = &tl.lines[1];
    let stop = line1
        .stops
        .iter()
        .find(|s| s.byte == 8)
        .expect("byte 8 on line 1");
    let click_pt = (content.x + stop.x, content.y + line1.y + line1.height * 0.5);

    let mut host = Host::new(MemState::new(), &doc, 1.0_f32, Box::new(pixel_measure()));
    let out = host.frame(vec![down(click_pt), up(click_pt)]);
    let ime = out.ime.expect("ime");
    assert!(ime.multiline);
    assert_eq!(ime.window.selection, (8, 8));
}

#[test]
fn pure_rtl_selection_and_caret_with_hbgpu_measure() {
    let text = "שלום";
    let doc = single_input_doc("field", text, false);
    let placed = placed_for(&doc, 1.0_f32, Box::new(pixel_measure()));
    let content = placed_node(&placed, "field").content.expect("content");

    let mut m = pixel_measure();
    m.set_theme(&Theme::std());
    let id = nid("field");
    let tl = m.text(
        &TextRequest {
            node: &id,
            text,
            style_token: "thing.text",
            wrap: false,
            max_lines: Some(1),
            ellipsis: false,
            geometry: true,
            axes: &[],
            features: &[],
            spans: &[],
        },
        content.w,
    );
    assert_eq!(tl.lines.len(), 1);
    let line = &tl.lines[0];
    assert_eq!(line.spans.len(), 1);
    assert_eq!(line.spans[0].dir, TextDir::Rtl);
    assert_eq!(line.spans[0].byte_range, (0, 8));

    let stop0 = line.stops.iter().find(|s| s.byte == 0).unwrap().x;
    let stop4 = line.stops.iter().find(|s| s.byte == 4).unwrap().x;
    let stop8 = line.stops.iter().find(|s| s.byte == 8).unwrap().x;
    assert!(stop0 > stop4 && stop4 > stop8);

    let mid_y = content.y + line.height * 0.5;
    let mut host = Host::new(MemState::new(), &doc, 1.0_f32, Box::new(pixel_measure()));

    // Click middle stop (byte 4).
    let clicked = host.frame(vec![down((content.x + stop4, mid_y)), up((content.x + stop4, mid_y))]);
    let ime = clicked.ime.as_ref().expect("ime");
    assert_eq!(ime.window.selection, (4, 4));
    assert_eq!(caret_rects(&clicked), vec![ime.caret]);

    // Drag-select entire RTL word (0..8) -> positive-width selection FillRect matching span.
    let selected = host.frame(vec![
        down((content.x + stop0, mid_y)),
        drag((content.x + stop8, mid_y)),
        up((content.x + stop8, mid_y)),
    ]);
    let sel_rects = selection_fill_rects(&selected);
    assert_eq!(sel_rects.len(), 1);
    let span = line.spans[0];
    assert!((sel_rects[0].x - (content.x + span.x_min)).abs() < 1e-3);
    assert!((sel_rects[0].w - (span.x_max - span.x_min)).abs() < 1e-3);
}

#[test]
fn mixed_bidi_discontinuous_selection_matches_x_origin_plus_run_offset() {
    let text = "Hello שלום end";
    let doc = single_input_doc("field", text, false);
    let placed = placed_for(&doc, 1.0_f32, Box::new(pixel_measure()));
    let content = placed_node(&placed, "field").content.expect("content");

    let mut m = pixel_measure();
    m.set_theme(&Theme::std());
    let (face_id, _) = m.font_face(thing_core::layout::FontId(0)).unwrap();
    let style = Theme::std().text["thing.text"].clone();
    let shaped = m
        .shape_paragraph(&ShapeParagraph {
            spans: &[RichSpan {
                text,
                face: face_id,
                size_px: style.size,
                axes: &[],
                features: &[],
                bold: false,
                italic: false,
            }],
            wrap_width: None,
            max_lines: Some(1),
            base_dir: None,
        })
        .unwrap();
    let sline = &shaped.lines[0];
    assert_eq!(sline.runs.len(), 4);

    let id = nid("field");
    let tl = m.text(
        &TextRequest {
            node: &id,
            text,
            style_token: "thing.text",
            wrap: false,
            max_lines: Some(1),
            ellipsis: false,
            geometry: true,
            axes: &[],
            features: &[],
            spans: &[],
        },
        content.w,
    );
    let line = &tl.lines[0];
    assert_eq!(line.spans.len(), 4);
    for (span, run) in line.spans.iter().zip(&sline.runs) {
        let expected_min = sline.x_origin + run.x_offset;
        let expected_max = expected_min + run.advance;
        assert_eq!(span.dir, run.dir);
        assert_eq!(span.byte_range, run.source);
        assert!((span.x_min - expected_min).abs() < 1e-4);
        assert!((span.x_max - expected_max).abs() < 1e-4);
    }

    // Select logical bytes 3..10 ("lo של") -> TWO discontinuous visual rects.
    let stop3 = line.stops.iter().find(|s| s.byte == 3).unwrap().x;
    let stop10 = line.stops.iter().find(|s| s.byte == 10).unwrap().x;
    let mid_y = content.y + line.height * 0.5;

    let mut host = Host::new(MemState::new(), &doc, 1.0_f32, Box::new(pixel_measure()));
    let selected = host.frame(vec![
        down((content.x + stop3, mid_y)),
        drag((content.x + stop10, mid_y)),
        up((content.x + stop10, mid_y)),
    ]);
    let rects = selection_fill_rects(&selected);
    assert_eq!(rects.len(), 2, "expected 2 discontinuous BiDi selection rects, got {rects:?}");
    let run0_end = sline.x_origin + sline.runs[0].x_offset + sline.runs[0].advance;
    let run1_end = sline.x_origin + sline.runs[1].x_offset + sline.runs[1].advance;
    assert!((rects[0].x - (content.x + stop3)).abs() < 1e-3);
    assert!((rects[0].w - (run0_end - stop3)).abs() < 1e-3);
    assert!((rects[1].x - (content.x + stop10)).abs() < 1e-3);
    assert!((rects[1].w - (run1_end - stop10)).abs() < 1e-3);
}

#[test]
fn rtl_wrapped_preedit_highlight_and_cursor_caret() {
    // Narrow multiline box forces preedit "שלום שלום" or similar to wrap, or verify both single-line
    // preedit (0, 8) and wrapped multi-line preedit.
    let doc = sized_input_doc("field", "", true, 88.0);
    let placed = placed_for(&doc, 1.0_f32, Box::new(pixel_measure()));
    let content = placed_node(&placed, "field").content.expect("content");
    let mid = (content.x + content.w * 0.5, content.y + 8.0);

    let mut host = Host::new(MemState::new(), &doc, 1.0_f32, Box::new(pixel_measure()));
    // Focus empty input first.
    host.frame(vec![down(mid), up(mid)]);

    // Compose "שלום" (8 UTF-8 bytes) with cursor at (0, 4).
    let comp_single = host.frame(vec![InputEvent::Compose {
        text: "שלום".into(),
        cursor: Some((0, 4)),
    }]);
    let comp_rects = composition_fill_rects(&comp_single);
    assert_eq!(comp_rects.len(), 1);
    let ime = comp_single.ime.as_ref().expect("ime during compose");
    assert_eq!(caret_rects(&comp_single), vec![ime.caret]);

    // Verify disp.composition covers (0, 8) and cursor places disp.caret inside the preedit.
    let mut m = pixel_measure();
    m.set_theme(&Theme::std());
    let id = nid("field");
    let tl_single = m.text(
        &TextRequest {
            node: &id,
            text: "שלום",
            style_token: "thing.text",
            wrap: true,
            max_lines: None,
            ellipsis: false,
            geometry: true,
            axes: &[],
            features: &[],
            spans: &[],
        },
        content.w,
    );
    let stop4 = tl_single.lines[0].stops.iter().find(|s| s.byte == 4).unwrap().x;
    assert!((ime.caret.x - (content.x + stop4)).abs() < 1e-3);
    let sp0 = tl_single.lines[0].spans[0];
    assert!((comp_rects[0].x - (content.x + sp0.x_min)).abs() < 1e-3);
    assert!((comp_rects[0].w - (sp0.x_max - sp0.x_min)).abs() < 1e-3);

    // Compose longer RTL preedit that wraps across 2 lines in the narrow box.
    let long_rtl = "שלום שלום שלום";
    let comp_wrapped = host.frame(vec![InputEvent::Compose {
        text: long_rtl.into(),
        cursor: Some((0, 4)),
    }]);
    let tl_wrap = m.text(
        &TextRequest {
            node: &id,
            text: long_rtl,
            style_token: "thing.text",
            wrap: true,
            max_lines: None,
            ellipsis: false,
            geometry: true,
            axes: &[],
            features: &[],
            spans: &[],
        },
        content.w,
    );
    assert!(tl_wrap.lines.len() >= 2, "expected RTL preedit to wrap in narrow box");
    let wrapped_comp_rects = composition_fill_rects(&comp_wrapped);
    assert_eq!(wrapped_comp_rects.len(), tl_wrap.lines.len());
}

#[test]
fn rtl_trailing_whitespace_negative_x_min_span_and_single_line_rtl_scroll() {
    let mut m = pixel_measure();
    m.set_theme(&Theme::std());
    let id = nid("field");

    // 1. RTL wrapped line with trailing spaces hangs left of 0.0 -> negative x_min span.
    let text_ws = "שלום     שלום";
    let tl_ws = m.text(
        &TextRequest {
            node: &id,
            text: text_ws,
            style_token: "thing.text",
            wrap: true,
            max_lines: None,
            ellipsis: false,
            geometry: true,
            axes: &[],
            features: &[],
            spans: &[],
        },
        45.0,
    );
    assert!(tl_ws.lines.len() >= 2);
    assert!(
        tl_ws.lines[0].spans.iter().any(|sp| sp.dir == TextDir::Rtl && sp.x_min < 0.0),
        "expected negative x_min on RTL hanging whitespace span, got {:?}",
        tl_ws.lines[0].spans
    );

    // 2. Single-line RTL horizontal scroll: max_view > 0 lets caret reveal scroll horizontally.
    let long_rtl = "שלום שלום שלום שלום שלום";
    let doc = sized_input_doc("field", long_rtl, false, 96.0);
    let placed = placed_for(&doc, 1.0_f32, Box::new(pixel_measure()));
    let content = placed_node(&placed, "field").content.expect("content");
    let tl = m.text(
        &TextRequest {
            node: &id,
            text: long_rtl,
            style_token: "thing.text",
            wrap: false,
            max_lines: Some(1),
            ellipsis: false,
            geometry: true,
            axes: &[],
            features: &[],
            spans: &[],
        },
        content.w,
    );
    let span = tl.lines[0].spans[0];
    assert!(span.x_max > content.w, "test text must overflow content.w");

    let mut host = Host::new(MemState::new(), &doc, 1.0_f32, Box::new(pixel_measure()));
    let mid = (content.x + content.w * 0.5, content.y + content.h * 0.5);
    // Click and press Home (byte 0, which for pure RTL sits at x = span.x_max > content.w).
    let out_home = host.frame(vec![down(mid), up(mid), key(Key::Home)]);
    let ime = out_home.ime.expect("ime after Home on long RTL");
    assert_eq!(ime.window.selection, (0, 0));
    // With max_view > 0, view.0 scrolled right so caret at span.x_max is visible inside content!
    assert!(
        ime.caret.x >= content.x && ime.caret.x + ime.caret.w <= content.x + content.w + 1e-3,
        "RTL Home caret {:?} must stay inside content {:?}",
        ime.caret,
        content
    );
    // Also verify Text render origin shifted left by view.0 > 0.
    let text_origin = out_home
        .ir
        .ops
        .iter()
        .find_map(|c| match c {
            RenderOp::Text { origin, .. } => Some(*origin),
            _ => None,
        })
        .expect("Text op");
    assert!(text_origin.0 < content.x, "expected view.0 > 0 horizontal scroll, got origin {text_origin:?} vs content {content:?}");
}
