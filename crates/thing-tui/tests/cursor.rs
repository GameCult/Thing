//! Cut 9b-2d: Core::frame + paint ime.caret cell parity on Screen in Cells mode.

use thing_contract::*;
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton, WheelUnit};
use thing_core::layout::Metrics;
use thing_core::render::{FillPaint, RenderOp};
use thing_core::text::CellMeasure;
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, FrameOutput, Ports};
use thing_testkit::build::*;
use thing_testkit::ids::SeqIds;
use thing_testkit::mem_state::MemState;
use thing_tui::{Screen, paint};

const PROVIDER: &str = "provider.tui.cursor";

fn text_input_surface() -> SurfaceDocument {
    let field = Node::TextInput(TextInputNode {
        common: common("field"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("ab"),
        submit: command("go"),
    });
    let btn = Node::Button(ButtonNode {
        common: common("btn"),
        content: vec![text("btn-lbl", "OK")],
        on_activate: command("go"),
        enabled: lit_bool(true),
        active: None,
    });
    let mut root_style = style();
    root_style.padding = edges(px(16.0));
    let root = Node::Box(BoxNode {
        common: common("root"),
        style: root_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![field, btn],
        on_pointer: None,
        on_wheel: None,
    });
    SurfaceDocument {
        provider_id: ProviderId::new(PROVIDER),
        label: seg("cursor"),
        version: ver(1),
        title: "cursor".into(),
        root,
        commands: vec![CommandDecl {
            id: CommandId::new("go"),
            payload_schema: SchemaId::new("gamecult.thing.test.go.v1"),
            captures: vec![],
            confirm: None,
        }],
        shortcuts: vec![],
    }
}

fn painted_caret_cell(output: &FrameOutput) -> Option<(usize, usize)> {
    let color = Theme::std().colors["thing.caret"];
    output.ir.ops.iter().find_map(|cmd| match cmd {
        RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == color => Some((rect.x as usize, rect.y as usize)),
        _ => None,
    })
}

#[test]
fn core_frame_plus_paint_ime_caret_cell_matches_painted_caret_and_clears_on_blur() {
    let doc = text_input_surface();
    let mut state = MemState::new();
    state.put(&doc.provider_id, &doc);
    let mut ids = SeqIds::new();
    let mut core = Core::new(Config::new(Metrics::Cells, "renderer.tui"), Box::new(CellMeasure));
    core.show(doc.provider_id.clone(), RecordKey::new(doc.record_key()));

    let mut step = |now: i64, events: Vec<InputEvent>| -> (FrameOutput, Screen) {
        let out = core.frame(
            FrameInput { now: Timestamp(now), viewport: (80.0, 24.0), scale: 1.0, events },
            Ports { state: &mut state, ids: &mut ids },
        );
        let mut screen = Screen::new(80, 24);
        paint(&out.ir, &mut screen);
        (out, screen)
    };

    // Unfocused: ime is None and no painted caret
    let (out0, scr0) = step(1, vec![]);
    assert_eq!(out0.ime, None);
    assert_eq!(painted_caret_cell(&out0), None);

    // Tab focuses TextInput: ime.caret top-left cell matches painted caret cell on Screen
    let (out1, scr1) = step(2, vec![InputEvent::Key { key: Key::Tab, modifiers: Modifiers::default(), repeat: false }]);
    let ime1 = out1.ime.as_ref().expect("focused ime");
    let cell1 = (ime1.caret.x as usize, ime1.caret.y as usize);
    assert_eq!(painted_caret_cell(&out1), Some(cell1));
    assert_ne!(scr1.cell(cell1.0, cell1.1).unwrap().bg, scr0.cell(cell1.0, cell1.1).unwrap().bg, "painted caret cell bg must match screen");

    // Type CJK wide char ("漢", 2 cells): caret moves right by 2 cells and matches Screen
    let (out2, scr2) = step(3, vec![InputEvent::Text("漢".into())]);
    let ime2 = out2.ime.as_ref().expect("ime after wide char");
    let cell2 = (ime2.caret.x as usize, ime2.caret.y as usize);
    assert_eq!(cell2, (cell1.0 + 2, cell1.1));
    assert_eq!(painted_caret_cell(&out2), Some(cell2));
    assert_ne!(scr2.cell(cell2.0, cell2.1).unwrap().bg, scr0.cell(cell2.0, cell2.1).unwrap().bg);

    // Focus(false): ime is None and painted caret is gone
    let (out3, _) = step(4, vec![InputEvent::Focus(false)]);
    assert_eq!(out3.ime, None);
    assert_eq!(painted_caret_cell(&out3), None);

    // Focus(true): ime and painted caret restored
    let (out4, _) = step(5, vec![InputEvent::Focus(true)]);
    let ime4 = out4.ime.as_ref().expect("ime restored");
    assert_eq!((ime4.caret.x as usize, ime4.caret.y as usize), cell2);
    assert_eq!(painted_caret_cell(&out4), Some(cell2));

    // Tab to Button -> unfocused TextInput -> ime is None
    let (out5, _) = step(6, vec![InputEvent::Key { key: Key::Tab, modifiers: Modifiers::default(), repeat: false }]);
    assert_eq!(out5.ime, None);

    // Pointer click on TextInput restores ime at clicked cell
    let click_x = ime1.caret.x - 1.0 + 0.5;
    let click_y = ime1.caret.y + 0.5;
    let (out6, _) = step(
        7,
        vec![
            InputEvent::PointerDown { at: (click_x, click_y), button: PointerButton::Primary, modifiers: Modifiers::default() },
            InputEvent::PointerUp { at: (click_x, click_y), button: PointerButton::Primary, modifiers: Modifiers::default() },
        ],
    );
    let ime6 = out6.ime.as_ref().expect("pointer-focused ime");
    assert_eq!((ime6.caret.x as usize, ime6.caret.y as usize), (cell1.0 - 1, cell1.1));
    assert_eq!(painted_caret_cell(&out6), Some((cell1.0 - 1, cell1.1)));
}

#[test]
fn tui_ime_none_and_no_painted_caret_when_clipped_by_outer_scroller_and_resumes_when_scrolled_back() {
    let field = Node::TextInput(TextInputNode {
        common: common("field"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("ab"),
        submit: command("go"),
    });
    let fixed_box = |id: &str, h: f64| {
        let mut s = style();
        s.size = size2(px(160.0), px(h));
        s.margin = edges(px(0.0));
        s.padding = edges(px(0.0));
        s.gap = size2(px(0.0), px(0.0));
        s.grow = 0.0;
        s.justify_content = ContentAlign::Start;
        Node::Box(BoxNode { common: common(id), style: s, paint: plain_paint(), role: Role::Group, children: vec![], on_pointer: None, on_wheel: None })
    };
    let mut pane_style = style();
    pane_style.size = size2(px(320.0), px(80.0)); // 40x5 cells
    pane_style.margin = edges(px(0.0));
    pane_style.padding = edges(px(0.0));
    pane_style.gap = size2(px(0.0), px(0.0));
    pane_style.grow = 0.0;
    pane_style.justify_content = ContentAlign::Start;
    pane_style.overflow = Overflow::Scroll;
    let pane = Node::Box(BoxNode {
        common: common("pane"),
        style: pane_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![fixed_box("top-pad", 144.0), field, fixed_box("bot-pad", 144.0)],
        on_pointer: None,
        on_wheel: None,
    });
    let footer = Node::Button(ButtonNode {
        common: common("footer"),
        content: vec![text("footer-lbl", "Footer")],
        on_activate: command("go"),
        enabled: lit_bool(true),
        active: None,
    });
    let mut root_style = style();
    root_style.margin = edges(px(0.0));
    root_style.padding = edges(px(0.0));
    root_style.justify_content = ContentAlign::Start;
    let root = Node::Box(BoxNode {
        common: common("root"),
        style: root_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![pane, footer],
        on_pointer: None,
        on_wheel: None,
    });
    let doc = SurfaceDocument {
        provider_id: ProviderId::new(PROVIDER),
        label: seg("cursor-scroll"),
        version: ver(1),
        title: "cursor-scroll".into(),
        root,
        commands: vec![CommandDecl {
            id: CommandId::new("go"),
            payload_schema: SchemaId::new("gamecult.thing.test.go.v1"),
            captures: vec![],
            confirm: None,
        }],
        shortcuts: vec![],
    };

    let mut state = MemState::new();
    state.put(&doc.provider_id, &doc);
    let mut ids = SeqIds::new();
    let mut core = Core::new(Config::new(Metrics::Cells, "renderer.tui"), Box::new(CellMeasure));
    core.show(doc.provider_id.clone(), RecordKey::new(doc.record_key()));

    let mut step = |now: i64, events: Vec<InputEvent>| -> (FrameOutput, Screen) {
        let out = core.frame(
            FrameInput { now: Timestamp(now), viewport: (80.0, 24.0), scale: 1.0, events },
            Ports { state: &mut state, ids: &mut ids },
        );
        let mut screen = Screen::new(80, 24);
        paint(&out.ir, &mut screen);
        (out, screen)
    };

    let has_caret_on_screen = |scr: &Screen| {
        let caret_color = Theme::std().colors["thing.caret"].clone();
        (0..24).any(|r| (0..80).any(|c| scr.cell(c, r).unwrap().bg.as_ref() == Some(&caret_color)))
    };

    // Frame 0: initial draw before input routing
    let (out0, scr0) = step(0, vec![]);
    assert_eq!(out0.ime, None);
    assert!(!has_caret_on_screen(&scr0));

    // Frame 1: Tab focuses "field" -> Focus::reconcile reveals it inside 5-row pane
    let (out1, scr1) = step(1, vec![InputEvent::Key { key: Key::Tab, modifiers: Modifiers::default(), repeat: false }]);
    let ime1 = out1.ime.as_ref().expect("focused field inside pane must emit ime");
    let cell1 = (ime1.caret.x as usize, ime1.caret.y as usize);
    assert!(ime1.caret.y < 5.0, "caret {:?} must be inside 5-row pane", ime1.caret);
    assert_eq!(painted_caret_cell(&out1), Some(cell1));
    assert_ne!(scr1.cell(cell1.0, cell1.1).unwrap().bg, scr0.cell(cell1.0, cell1.1).unwrap().bg);

    // Frame 2: wheel-scroll pane back to top -> field is at row >= 9 (below 0..5 pane clip, inside 80x24 screen)
    let (out2, scr2) = step(
        2,
        vec![InputEvent::Wheel {
            at: (5.0, 2.0),
            delta: (0.0, -20.0),
            unit: WheelUnit::Lines,
            modifiers: Modifiers::default(),
        }],
    );
    assert_eq!(out2.ime, None, "clipped-out TextInput must emit ime == None instead of parking cursor over footer/unrelated UI");
    assert!(!has_caret_on_screen(&scr2), "clipped-out TextInput must have no painted caret on Screen");

    // Frame 3: wheel-scroll pane back down -> field returns into 0..5 pane and ime + painted caret resume
    let (out3, scr3) = step(
        3,
        vec![InputEvent::Wheel {
            at: (5.0, 2.0),
            delta: (0.0, 9.0),
            unit: WheelUnit::Lines,
            modifiers: Modifiers::default(),
        }],
    );
    let ime3 = out3.ime.as_ref().expect("scrolled-back field must resume ime");
    let cell3 = (ime3.caret.x as usize, ime3.caret.y as usize);
    assert!(ime3.caret.y < 5.0, "caret {:?} must be back inside 5-row pane", ime3.caret);
    assert_eq!(painted_caret_cell(&out3), Some(cell3));
    assert_ne!(scr3.cell(cell3.0, cell3.1).unwrap().bg, scr0.cell(cell3.0, cell3.1).unwrap().bg);
}
