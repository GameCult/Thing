//! Ported pixel IME click/caret placement tests using HbGpuMeasure.

use std::path::PathBuf;

use thing_contract::*;
use thing_core::bind::Binder;
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton};
use thing_core::layout::{LayoutFrame, Measure, Metrics, Rect, TextRequest, layout};
use thing_core::port::Ledger;
use thing_core::render::{Placed, RenderCommand, RenderInput, ScrollOffsets, Session, render};
use thing_core::resolve::{Limits, resolve};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, FrameOutput, Ports};
use thing_hbgpu::HbGpuMeasure;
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
    });
    let mut root = BoxNode {
        common: common("root"),
        style: BoxStyle {
            size: size2(Dimension::Percent(Scalar { value: 100.0 }), Dimension::Content),
            overflow: Overflow::Visible,
            padding: edges(px(0.0)),
            gap: size2(px(0.0), px(0.0)),
            grow: 0.0,
            justify_content: ContentAlign::Start,
            ..style()
        },
        paint: plain_paint(),
        role: Role::Group,
        children: vec![ti],
    };
    root.style.padding.left = px(16.0);
    let decl = CommandDecl {
        id: CommandId::new("go"),
        payload_schema: SchemaId::new("gamecult.thing.test.go.v1"),
        captures: vec![nid(id)],
        confirm: None,
    };
    SurfaceDocument {
        provider_id: ProviderId::new("provider.pointer"),
        label: seg("pointer"),
        version: ver(1),
        title: "t".into(),
        root: Node::Box(root),
        commands: vec![decl],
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
            metrics: Metrics::Pixels,
        },
        measure.as_mut(),
    )
    .expect("lays out");
    let theme = Theme::std();
    let input = RenderInput {
        scale,
        metrics: Metrics::Pixels,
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

fn caret_rects(output: &FrameOutput) -> Vec<Rect> {
    let color = Theme::std().colors["thing.caret"].clone();
    output
        .commands
        .iter()
        .filter_map(|cmd| match cmd {
            RenderCommand::FillRect { rect, color: c, .. } if *c == color => Some(*rect),
            _ => None,
        })
        .collect()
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
        let mut core = Core::new(Config::new(Metrics::Pixels, "renderer.test"), measure);
        core.show(doc.provider_id.clone(), RecordKey::new(doc.record_key()));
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
        let id = NodeId::new("field");
        let tl = stop_m.text(
            &TextRequest {
                node: &id,
                text,
                style_token: "thing.text",
                wrap: false,
                max_lines: Some(1),
                geometry: true,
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
    let id = NodeId::new("field");
    let tl = m.text(
        &TextRequest {
            node: &id,
            text: "first\nsecond",
            style_token: "thing.text",
            wrap: true,
            max_lines: None,
            geometry: true,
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
