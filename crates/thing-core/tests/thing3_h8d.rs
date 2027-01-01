//! Behavioral tests for Thing 3 Cut H8d:
//! - `TextSpan` resolution (`Param` expansion in `text` & `color`)
//! - `Field::SpanText(_)` in `needs_layout()`, reactive color binds via `reactive_binds` +
//!   `BoundTree::resolve_color`, and unconditional `text_overrides` on spans-only `TextNode`s
//! - Per-span `Bound::Error` (inline `"\u{FFFD}"` in `thing.error`) and `Bound::Absent` (omitted cleanly)
//! - Per-span color and per-span underline `FillRect` bounds (`x_min..x_max` for underlined spans only)
//! - Multi-span ellipsis preserving per-span colors across kept runs

use thing_contract::authoring::{Ui, box_, col, hex, param, rgba, rich_text, text_span, use_};
use thing_contract::*;
use thing_core::bind::{Binder, Bound, Field};
use thing_core::diagnostic::Code;
use thing_core::layout::{
    Constraint, FontAxis, FontId, FontTag, Glyph, Leaf, Measure, Rect, Run, TextDir, TextLayout,
    TextLine, TextRequest, TextRunSpan, layout,
};
use thing_core::port::{Address, Change, Entry, Ledger, Record, StateValue};
use thing_core::render::{
    FillPaint, RenderInput, RenderOp, ScrollOffsets, Session, TextRunRef, render, validate,
};
use thing_core::resolve::{Limits, resolve};
use thing_core::theme::{TextStyle, Theme};
use thing_testkit::build::{path as mpath, seg, ver};
use thing_testkit::mem_state::MemState;

const PROVIDER: &str = "provider.h8d";
const SCHEMA: &str = "gamecult.thing3.test.h8d.v1";

fn addr(key: &str) -> Address {
    Address { provider: PROVIDER.into(), schema: SCHEMA.into(), key: key.into() }
}

fn bind_member(key: &str, member: &str) -> Bind {
    Bind {
        source: StateSource::Record(StateRef {
            provider: Some(PROVIDER.into()),
            schema: SCHEMA.into(),
            key: key.into(),
        }),
        member: mpath(&[member]),
        format: None,
        transform: None,
    }
}

fn rgba_u8(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    Rgba {
        r: Channel::try_new(r).unwrap(),
        g: Channel::try_new(g).unwrap(),
        b: Channel::try_new(b).unwrap(),
        a: Channel::try_new(a).unwrap(),
    }
}

struct RichSpanMockMeasure;

impl Measure for RichSpanMockMeasure {
    fn measure(&mut self, leaf: &Leaf, constraint: Constraint) -> (f32, f32) {
        match leaf {
            Leaf::Text { content, ellipsis, spans, .. } => {
                let total_chars: usize = if spans.is_empty() {
                    match content {
                        Bound::Text(s) => s.chars().count(),
                        _ => 0,
                    }
                } else {
                    spans.iter().map(|s| s.text.chars().count()).sum()
                };
                let w = total_chars as f32 * 8.0;
                let max_w = match constraint.available[0] {
                    thing_core::layout::Avail::Definite(avail) => avail,
                    _ => w,
                };
                let out_w = if *ellipsis { w.min(max_w) } else { w };
                (out_w, 16.0)
            }
            _ => (0.0, 0.0),
        }
    }

    fn text(&mut self, request: &TextRequest, width: f32) -> TextLayout {
        let cw = 8.0_f32;
        if request.spans.is_empty() {
            let glyphs: Vec<Glyph> = request
                .text
                .chars()
                .enumerate()
                .map(|(i, c)| Glyph { id: c as u32, x: i as f32 * cw, y: 12.0 })
                .collect();
            let spans = if request.geometry && !request.text.is_empty() {
                vec![TextRunSpan {
                    dir: TextDir::Ltr,
                    byte_range: (0, request.text.len() as u32),
                    x_min: 0.0,
                    x_max: glyphs.len() as f32 * cw,
                    span_index: None,
                }]
            } else {
                Vec::new()
            };
            return TextLayout {
                lines: vec![TextLine {
                    y: 0.0,
                    height: 16.0,
                    runs: vec![Run::Glyphs {
                        font: FontId(0),
                        size: 16.0,
                        axes: None,
                        glyphs,
                        synth: 0,
                        span_index: None,
                    }],
                    source: (0, request.text.len() as u32),
                    stops: Vec::new(),
                    spans,
                }],
            };
        }

        let mut runs = Vec::new();
        let mut line_spans = Vec::new();
        let mut x = 0.0_f32;
        let mut byte_cursor = 0_u32;
        let total_w: f32 = request
            .spans
            .iter()
            .map(|s| s.text.chars().count() as f32 * cw)
            .sum();
        let truncating = request.ellipsis && total_w > width + 1e-5;
        let budget_chars = if truncating {
            ((width / cw).floor() as usize).saturating_sub(1)
        } else {
            usize::MAX
        };
        let mut emitted_chars = 0usize;

        for (idx, sp) in request.spans.iter().enumerate() {
            let mut glyphs = Vec::new();
            let start_x = x;
            let start_b = byte_cursor;
            for ch in sp.text.chars() {
                if emitted_chars >= budget_chars {
                    break;
                }
                glyphs.push(Glyph { id: ch as u32, x, y: 12.0 });
                x += cw;
                emitted_chars += 1;
                byte_cursor += ch.len_utf8() as u32;
            }
            if truncating && emitted_chars == budget_chars && idx == request.spans.len() - 1 {
                glyphs.push(Glyph { id: '\u{2026}' as u32, x, y: 12.0 });
                x += cw;
            }
            if !glyphs.is_empty() {
                if request.geometry {
                    line_spans.push(TextRunSpan {
                        dir: TextDir::Ltr,
                        byte_range: (start_b, byte_cursor),
                        x_min: start_x,
                        x_max: x,
                        span_index: Some(idx as u32),
                    });
                }
                runs.push(Run::Glyphs {
                    font: FontId(0),
                    size: 16.0,
                    axes: None,
                    glyphs,
                    synth: 0,
                    span_index: Some(idx as u32),
                });
            }
        }

        TextLayout {
            lines: vec![TextLine {
                y: 0.0,
                height: 16.0,
                runs,
                source: (0, byte_cursor),
                stops: Vec::new(),
                spans: line_spans,
            }],
        }
    }
}

#[test]
fn rich_text_ellipsis_and_per_span_underline_preserve_span_colors_and_bounds() {
    let red = rgba_u8(255, 0, 0, 255);
    let green = rgba_u8(0, 255, 0, 255);
    let blue = rgba_u8(0, 128, 255, 255);

    let doc = Ui::surface(PROVIDER, "rich", 1, "Rich")
        .root(
            col().child(
                box_().width(48.0).child(
                    rich_text([
                        text_span("A").color(red),
                        text_span("B").color(green).underline(true),
                        text_span("C long tail").color(blue),
                    ])
                    .wrap(false)
                    .ellipsis(true),
                ),
            ),
        )
        .build();

    let res = resolve(&doc, &MemState::new(), &Limits::default());
    let mut binder = Binder::new(Limits::default());
    let mut port = MemState::new();
    let mut ledger = Ledger::new();
    binder.bind(res.tree.unwrap(), &mut port, &mut ledger);
    let tree = binder.tree(&doc.record_key()).unwrap();
    let frame = thing_core::layout::LayoutFrame { scale: 1.0, viewport: (200.0, 100.0) };
    let mut measure = RichSpanMockMeasure;
    let laid = layout(tree, &frame, &mut measure).unwrap();
    let scroll = ScrollOffsets::default();
    let theme = Theme::std();
    let rendered = render(
        tree,
        &laid,
        &RenderInput { scale: 1.0, viewport: (200.0, 100.0), scroll: &scroll, theme: &theme, session: Session::EMPTY },
        &mut measure,
    );
    assert_eq!(validate(&rendered.ir), Ok(()));

    let text_runs: Vec<(Rgba, String)> = rendered
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::Text { run: TextRunRef::Glyphs { glyphs, .. }, color, .. } => {
                let s: String = rendered
                    .ir
                    .glyphs(*glyphs)
                    .unwrap()
                    .iter()
                    .map(|g| char::from_u32(g.id).unwrap())
                    .collect();
                Some((*color, s))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        text_runs,
        vec![
            (red, "A".to_string()),
            (green, "B".to_string()),
            (blue, "C l\u{2026}".to_string()),
        ]
    );

    // Only span 1 ("B", x: 8.0..16.0) is underlined!
    let underlines: Vec<(Rect, Rgba)> = rendered
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } => Some((*rect, *c)),
            _ => None,
        })
        .collect();
    assert_eq!(underlines.len(), 1);
    assert_eq!(underlines[0].0.x, 8.0);
    assert_eq!(underlines[0].0.w, 8.0);
    assert_eq!(underlines[0].1, green);
}

#[test]
fn rich_text_span_param_expansion_reactive_color_and_unconditional_overrides() {
    let comp = Ui::composition(PROVIDER, "card", 1)
        .param("label", ParamKind::Text)
        .body(
            col().child(
                rich_text([
                    text_span(param("label")).color(bind_member("item:1", "Tint")),
                    text_span(" tail"),
                ])
                .axis("wght", 650.0)
                .palette(2),
            ),
        )
        .build();
    let doc = Ui::surface(PROVIDER, "card_host", 1, "Host")
        .root(use_(
            CompositionRef { publisher: PROVIDER.into(), name: seg("card"), version: ver(1) },
            [Arg {
                name: "label".into(),
                value: Box::new(ArgValue::Text(TextArg { value: "Sword".into() })),
            }],
        ))
        .build();

    let mut state = MemState::new();
    state.put(&comp.publisher, &comp);
    state.put_value(
        addr("item:1"),
        StateValue::Record(vec![(String::from("Tint"), StateValue::Text("#112233ff".into()))]),
    );

    let res = resolve(&doc, &state, &Limits::default());
    assert!(res.diagnostics.is_empty(), "unexpected diagnostics: {:?}", res.diagnostics);
    let mut binder = Binder::new(Limits::default());
    let mut ledger = Ledger::new();
    binder.bind(res.tree.unwrap(), &mut state, &mut ledger);

    let key = doc.record_key();
    let tree = binder.tree(&key).unwrap();
    // Spans-only TextNode must still emit text_overrides!
    let ov = tree.text_overrides("n0/n1").expect("spans-only TextNode must have text_overrides");
    assert_eq!(ov.axes.len(), 1);
    assert_eq!(ov.axes[0].value, 650.0);
    assert_eq!(ov.palette, Some(2));
    assert_eq!(tree.value("n0/n1", Field::SpanText(0)), Some(&Bound::Text("Sword".into())));

    let frame = thing_core::layout::LayoutFrame { scale: 1.0, viewport: (300.0, 100.0) };
    let mut measure = RichSpanMockMeasure;
    let laid = layout(tree, &frame, &mut measure).unwrap();
    let scroll = ScrollOffsets::default();
    let theme = Theme::std();
    let r1 = render(
        tree,
        &laid,
        &RenderInput { scale: 1.0, viewport: (300.0, 100.0), scroll: &scroll, theme: &theme, session: Session::EMPTY },
        &mut measure,
    );
    let first_color = match r1.ir.ops[0] {
        RenderOp::Text { color, .. } => color,
        other => panic!("expected Text op, got {other:?}"),
    };
    assert_eq!(first_color, rgba_u8(0x11, 0x22, 0x33, 0xff));

    // Mutating reactive Tint updates via Binder::apply without requiring layout!
    let new_val = StateValue::Record(vec![(String::from("Tint"), StateValue::Text("#445566ff".into()))]);
    state.put_value(addr("item:1"), new_val.clone());
    let applied = binder.apply(
        &Change::Upsert(Entry {
            address: addr("item:1"),
            record: Record::State { schema: SCHEMA.into(), value: new_val },
        }),
        &mut state,
        &mut ledger,
    );
    assert!(!applied.needs_layout.contains(&key), "color bind must not trigger layout");
    let tree2 = binder.tree(&key).unwrap();
    let r2 = render(
        tree2,
        &laid,
        &RenderInput { scale: 1.0, viewport: (300.0, 100.0), scroll: &scroll, theme: &theme, session: Session::EMPTY },
        &mut measure,
    );
    let updated_color = match r2.ir.ops[0] {
        RenderOp::Text { color, .. } => color,
        other => panic!("expected Text op, got {other:?}"),
    };
    assert_eq!(updated_color, rgba_u8(0x44, 0x55, 0x66, 0xff));
}

#[test]
fn rich_text_span_absent_omits_cleanly_error_renders_inline_and_span_text_triggers_layout() {
    let doc = Ui::surface(PROVIDER, "faults", 1, "Faults")
        .root(
            col().child(
                rich_text([
                    text_span("A").color(rgba(255, 255, 255, 255)),
                    text_span(bind_member("item:1", "Mid")).color(rgba(0, 255, 0, 255)),
                    text_span("Z").color(hex("#38bdf8")),
                ]),
            ),
        )
        .build();

    let mut state = MemState::new();
    // item:1 absent -> span 1 omitted cleanly; span 0 & span 2 render!
    let res = resolve(&doc, &state, &Limits::default());
    let mut binder = Binder::new(Limits::default());
    let mut ledger = Ledger::new();
    binder.bind(res.tree.unwrap(), &mut state, &mut ledger);
    let key = doc.record_key();
    let frame = thing_core::layout::LayoutFrame { scale: 1.0, viewport: (300.0, 100.0) };
    let mut measure = RichSpanMockMeasure;
    let theme = Theme::std();
    let scroll = ScrollOffsets::default();

    let laid_absent = layout(binder.tree(&key).unwrap(), &frame, &mut measure).unwrap();
    let r_absent = render(
        binder.tree(&key).unwrap(),
        &laid_absent,
        &RenderInput { scale: 1.0, viewport: (300.0, 100.0), scroll: &scroll, theme: &theme, session: Session::EMPTY },
        &mut measure,
    );
    let texts_absent: Vec<String> = r_absent
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::Text { run: TextRunRef::Glyphs { glyphs, .. }, .. } => {
                Some(r_absent.ir.glyphs(*glyphs).unwrap().iter().map(|g| char::from_u32(g.id).unwrap()).collect())
            }
            _ => None,
        })
        .collect();
    assert_eq!(texts_absent, vec!["A", "Z"]);

    // Now Mid is a type-mismatched Int (Bound::Error) -> triggers needs_layout and renders inline "\u{FFFD}" in thing.error!
    let bad_val = StateValue::Record(vec![(String::from("Mid"), StateValue::Int(42))]);
    state.put_value(addr("item:1"), bad_val.clone());
    let applied = binder.apply(
        &Change::Upsert(Entry {
            address: addr("item:1"),
            record: Record::State { schema: SCHEMA.into(), value: bad_val },
        }),
        &mut state,
        &mut ledger,
    );
    assert!(applied.needs_layout.contains(&key), "Field::SpanText change must trigger needs_layout");
    assert!(
        applied.diagnostics.iter().any(|d| d.code == Code::BindTypeMismatch),
        "expected BindTypeMismatch diagnostic for Bound::Error span, got {:?}",
        applied.diagnostics
    );

    let laid_err = layout(binder.tree(&key).unwrap(), &frame, &mut measure).unwrap();
    let r_err = render(
        binder.tree(&key).unwrap(),
        &laid_err,
        &RenderInput { scale: 1.0, viewport: (300.0, 100.0), scroll: &scroll, theme: &theme, session: Session::EMPTY },
        &mut measure,
    );
    let texts_err: Vec<(String, Rgba)> = r_err
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::Text { run: TextRunRef::Glyphs { glyphs, .. }, color, .. } => {
                let s: String = r_err.ir.glyphs(*glyphs).unwrap().iter().map(|g| char::from_u32(g.id).unwrap()).collect();
                Some((s, *color))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        texts_err,
        vec![
            ("A".to_string(), rgba_u8(255, 255, 255, 255)),
            ("\u{FFFD}".to_string(), theme.color("thing.error").unwrap()),
            ("Z".to_string(), rgba_u8(0x38, 0xbd, 0xf8, 0xff)),
        ]
    );
}

#[test]
fn rich_text_per_span_style_token_emits_axes_and_palette() {
    let mut theme = Theme::std();
    theme.text.insert(
        "var_body".into(),
        TextStyle {
            color: rgba_u8(220, 220, 230, 255),
            font: None,
            size: 16.0,
            axes: vec![FontAxis { tag: FontTag::WGHT, value: 400.0 }],
            features: Vec::new(),
            palette: None,
            shadow: None,
            underline: false,
            bold: false,
            italic: false,
        },
    );
    theme.text.insert(
        "var_heading".into(),
        TextStyle {
            color: rgba_u8(255, 200, 100, 255),
            font: None,
            size: 20.0,
            axes: vec![FontAxis { tag: FontTag::WGHT, value: 800.0 }],
            features: Vec::new(),
            palette: Some(1),
            shadow: None,
            underline: false,
            bold: false,
            italic: false,
        },
    );

    let doc = Ui::surface(PROVIDER, "span_styles", 1, "SpanStyles")
        .root(
            col().child(
                rich_text([
                    text_span("var ").style_token("var_body"),
                    text_span("head").style_token("var_heading"),
                ])
                .style_token("var_body"),
            ),
        )
        .build();

    let res = resolve(&doc, &MemState::new(), &Limits::default());
    let mut binder = Binder::new(Limits::default());
    let mut port = MemState::new();
    let mut ledger = Ledger::new();
    binder.bind(res.tree.unwrap(), &mut port, &mut ledger);
    let tree = binder.tree(&doc.record_key()).unwrap();
    let frame = thing_core::layout::LayoutFrame { scale: 1.0, viewport: (300.0, 100.0) };
    let mut measure = RichSpanMockMeasure;
    let laid = layout(tree, &frame, &mut measure).unwrap();
    let scroll = ScrollOffsets::default();
    let rendered = render(
        tree,
        &laid,
        &RenderInput { scale: 1.0, viewport: (300.0, 100.0), scroll: &scroll, theme: &theme, session: Session::EMPTY },
        &mut measure,
    );
    assert_eq!(validate(&rendered.ir), Ok(()));

    let emitted: Vec<(Vec<FontAxis>, Option<u32>)> = rendered
        .ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::Text { run: TextRunRef::Glyphs { axes, palette, .. }, .. } => {
                let ax = rendered.ir.axes(*axes).unwrap().to_vec();
                Some((ax, *palette))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        emitted,
        vec![
            (vec![FontAxis { tag: FontTag::WGHT, value: 400.0 }], None),
            (vec![FontAxis { tag: FontTag::WGHT, value: 800.0 }], Some(1)),
        ]
    );
}
