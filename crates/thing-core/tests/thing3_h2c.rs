//! Behavioral tests for Thing 3 Cut H2c:
//! - Rich `tooltip_node: Option<Node>` on `Box | Image | Button | Path`
//! - RPG item-comparison card inside a `Repeat` row (`Item` bindings, zero `DuplicateNodeId`)
//! - 450 ms hover wake (`TOOLTIP_DELAY_MS`) -> visible -> `next_wake == None` zero-spin
//! - Zero main-tree `Core::layout_count()` increment across unhovered tiles, hover, wake, and tooltip-only reactive updates
//! - Emitted outside all open `ClipPush`es with ZERO `Placed` entries
//! - Viewport clamping (`max_w = 360.0.min(viewport.0 - 8.0)`, right-edge clamp, bottom-edge flip above)
//! - Precedence (`tooltip_node` over plain `tooltip`, hidden `tooltip_node` suppression)
//! - Expansion via `Use` / `SlotArg` (`clone_deep`)
//! - Validation (`Code::InvalidInteraction` for controls, overlays, `on_pointer`, `on_wheel`, `drag`, nested `tooltip_node`)

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use thing_contract::authoring::{self as a, Ui, drag, hex, param, px, slot};
use thing_contract::*;
use thing_core::diagnostic::Code;
use thing_core::input::{InputEvent, Key, Modifiers, TOOLTIP_DELAY_MS};
use thing_core::layout::{Constraint, Leaf, Measure};
use thing_core::port::{Address, Ledger, StateValue};
use thing_core::render::{
    self, FillPaint, RenderInput, RenderOp, ScrollOffsets, Session, TextRunRef, TooltipView, validate,
};
use thing_core::resolve::{Limits, resolve};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_testkit::build::{count, path as member_path, seg, ver};
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;

const PROVIDER: &str = "provider.h2c";
const INV_SCHEMA: &str = "aetheria.inv.v1";
const ITEM_SCHEMA: &str = "aetheria.item.v1";

fn inv_addr(key: &str) -> Address {
    Address { provider: PROVIDER.into(), schema: INV_SCHEMA.into(), key: key.into() }
}

fn item_addr(key: &str) -> Address {
    Address { provider: PROVIDER.into(), schema: ITEM_SCHEMA.into(), key: key.into() }
}

fn frame_at(ms: i64, events: Vec<InputEvent>) -> FrameInput {
    FrameInput { now: Timestamp(ms), viewport: (800.0, 600.0), scale: 1.0, events }
}

fn frame_at_vp(ms: i64, viewport: (f32, f32), events: Vec<InputEvent>) -> FrameInput {
    FrameInput { now: Timestamp(ms), viewport, scale: 1.0, events }
}

fn setup_core(document: &SurfaceDocument, state: &mut MemState) -> (Core, SeqIds) {
    state.put(&document.provider_id, document);
    let mut core = Core::new(Config::new("renderer.h2c"), Box::new(FixedMeasure::pixels()));
    core.show(document.provider_id.clone(), document.record_key());
    (core, SeqIds::new())
}

fn record_bind(schema: &str, key: &str, member: &str) -> Bind {
    Bind {
        source: StateSource::Record(thing_contract::StateRef {
            provider: Some(PROVIDER.into()),
            schema: schema.into(),
            key: key.into(),
        }),
        member: member_path(&[member]),
        format: None,
        transform: None,
    }
}

fn item_bind_member(member: &str) -> Bind {
    Bind { source: StateSource::Item, member: member_path(&[member]), format: None, transform: None }
}

fn has_solid_color(ir: &thing_core::render::RenderIr, color: Rgba) -> bool {
    ir.ops
        .iter()
        .any(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == color))
}

fn decode_text_ops_after(ir: &thing_core::render::RenderIr, start_idx: usize) -> Vec<String> {
    ir.ops
        .iter()
        .skip(start_idx)
        .filter_map(|op| match op {
            RenderOp::Text { run: TextRunRef::Glyphs { glyphs, .. }, .. } => Some(
                ir.glyphs(*glyphs)
                    .unwrap_or(&[])
                    .iter()
                    .filter_map(|g| char::from_u32(g.id))
                    .collect::<String>(),
            ),
            _ => None,
        })
        .collect()
}

struct CountingMeasure {
    inner: FixedMeasure,
    tooltip_measures: Arc<AtomicUsize>,
}

impl Measure for CountingMeasure {
    fn measure(&mut self, leaf: &Leaf<'_>, constraint: Constraint) -> (f32, f32) {
        if let Leaf::Text { node, .. } = leaf
            && node.contains("tip_")
        {
            self.tooltip_measures.fetch_add(1, Ordering::Relaxed);
        }
        self.inner.measure(leaf, constraint)
    }

    fn text(&mut self, request: &thing_core::layout::TextRequest<'_>, width: f32) -> thing_core::layout::TextLayout {
        self.inner.text(request, width)
    }
}

#[test]
fn repeat_rpg_item_comparison_tooltip_node_lifecycle_zero_relayout_and_clip_escape() {
    let card_bg = Rgba {
        r: Channel::try_new(18).unwrap(),
        g: Channel::try_new(24).unwrap(),
        b: Channel::try_new(40).unwrap(),
        a: Channel::try_new(245).unwrap(),
    };
    let dmg_color = Rgba {
        r: Channel::try_new(250).unwrap(),
        g: Channel::try_new(204).unwrap(),
        b: Channel::try_new(21).unwrap(),
        a: Channel::try_new(255).unwrap(),
    };

    let tooltip_card = a::col()
        .id("tip_card")
        .padding(8.0)
        .gap(4.0)
        .bg(card_bg)
        .border(1.0, hex("#38bdf8"))
        .radius(6.0)
        .child(
            a::text(item_bind_member("Name"))
                .id("tip_name")
                .style_token("thing.heading")
                .wrap(true),
        )
        .child(
            a::row()
                .id("tip_stats")
                .gap(8.0)
                .child(a::text(item_bind_member("DamageText")).id("tip_dmg"))
                .child(a::box_().id("tip_badge").width(24.0).height(12.0).bg(dmg_color)),
        )
        .child(
            // State bound ONLY inside tooltip_node (absent from main tree) to verify
            // zero main-tree relayout when tooltip-only state updates.
            a::text(record_bind(INV_SCHEMA, "compare", "EquippedNote"))
                .id("tip_compare_note")
                .wrap(true),
        )
        .build();

    let row_btn = a::button("inv.equip", a::text(item_bind_member("Name")).id("row_label"))
        .id("row_btn")
        .tooltip_node(tooltip_card)
        .build();

    let inv_repeat = a::repeat(
        CollectionSource::Records(RecordsSource {
            provider: Some(PROVIDER.into()),
            schema: ITEM_SCHEMA.into(),
            key_prefix: "slot:".into(),
        }),
        member_path(&["SlotId"]),
        row_btn,
    )
    .id("inv_rows");

    let scroller = a::col()
        .id("inv_scroll")
        .width(240.0)
        .height(200.0)
        .overflow(Overflow::Scroll)
        .child(inv_repeat)
        .build();

    let document = Ui::surface(PROVIDER, "rpg_inv", 1, "Inventory")
        .command("inv.equip", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
        .root(a::col().id("root").width(800.0).height(600.0).child(scroller))
        .build();

    let mut state = MemState::new();
    for i in 0..10 {
        state.put_value(
            item_addr(&format!("slot:{i:02}")),
            StateValue::Record(vec![
                ("SlotId".into(), StateValue::Text(format!("{i:02}"))),
                ("Name".into(), StateValue::Text(format!("Blade #{i}"))),
                ("DamageText".into(), StateValue::Text(format!("+{} dmg", 10 + i * 5))),
            ]),
        );
    }
    state.put_value(
        inv_addr("compare"),
        StateValue::Record(vec![("EquippedNote".into(), StateValue::Text("vs Iron Dagger (+5 dmg)".into()))]),
    );
    state.put(&document.provider_id, &document);

    let tooltip_measures = Arc::new(AtomicUsize::new(0));
    let mut core = Core::new(
        Config::new("renderer.h2c"),
        Box::new(CountingMeasure {
            inner: FixedMeasure::pixels(),
            tooltip_measures: Arc::clone(&tooltip_measures),
        }),
    );
    core.show(document.provider_id.clone(), document.record_key());
    let mut ids = SeqIds::new();

    // Initial draw: 10 rows exist, ZERO tooltip layouts/measures happened!
    let f0 = core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(f0.diagnostics.is_empty(), "expected 0 diagnostics (no DuplicateNodeId), got: {:?}", f0.diagnostics);
    assert_eq!(core.layout_count(), 1);
    assert_eq!(tooltip_measures.load(Ordering::Relaxed), 0, "unhovered rows must perform 0 tooltip layouts");
    assert!(!has_solid_color(&f0.ir, card_bg));

    // Verify all 10 Repeat rows have distinct tooltip node IDs in BoundTree.
    let res = resolve(&document, &state, &Limits::default()).tree.unwrap();
    let mut binder = thing_core::bind::Binder::new(Limits::default());
    binder.bind(res, &mut state, &mut Ledger::new());
    let bound = binder.tree(&document.record_key()).unwrap();
    let index = bound.index();
    assert!(index.contains_key(&"inv_rows#2:02/tip_card".to_string()));
    assert!(index.contains_key(&"inv_rows#2:09/tip_name".to_string()));
    assert_eq!(
        bound.value("inv_rows#2:02/tip_dmg", thing_core::bind::Field::Content),
        Some(&thing_core::bind::Bound::Text("+20 dmg".into()))
    );

    let laid = thing_core::layout::layout(
        bound,
        &thing_core::layout::LayoutFrame { viewport: (800.0, 600.0), scale: 1.0 },
        &mut FixedMeasure::pixels(),
    )
    .unwrap();
    let row2_rect = laid
        .nodes
        .iter()
        .find(|n| n.id == "inv_rows#2:02/row_btn")
        .unwrap()
        .rect;
    let hover_pt = (row2_rect.x + 10.0, row2_rect.y + 8.0);

    // Hover row 2 at t=100 -> next_wake == 550, tooltip NOT shown yet, 0 tooltip measures!
    let f1 = core.frame(
        frame_at(100, vec![InputEvent::PointerMove { at: hover_pt, buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(f1.next_wake, Some(Timestamp(100 + TOOLTIP_DELAY_MS as i64)));
    assert!(!has_solid_color(&f1.ir, card_bg));
    assert_eq!(tooltip_measures.load(Ordering::Relaxed), 0);
    assert_eq!(core.layout_count(), 1);

    // Move slightly inside same row at t=300 -> keeps deadline 550 (no flicker/reset)
    let f2 = core.frame(
        frame_at(300, vec![InputEvent::PointerMove { at: (hover_pt.0 + 4.0, hover_pt.1), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(f2.next_wake, Some(Timestamp(550)));
    assert!(!has_solid_color(&f2.ir, card_bg));

    // At t=549 -> still not visible, next_wake == 550
    let f3 = core.frame(frame_at(549, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(f3.next_wake, Some(Timestamp(550)));
    assert!(!has_solid_color(&f3.ir, card_bg));

    // At t=550 -> rich tooltip_node renders AND next_wake == None (zero-spin!) AND main layout_count == 1!
    let f4 = core.frame(frame_at(550, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(f4.next_wake, None, "visible rich tooltip must not spin");
    assert_eq!(core.layout_count(), 1, "showing rich tooltip must NEVER relayout main tree");
    assert!(has_solid_color(&f4.ir, card_bg), "rich tooltip card bg must render");
    assert!(has_solid_color(&f4.ir, dmg_color), "rich tooltip child badge must render");
    assert_eq!(validate(&f4.ir), Ok(()));

    // Verify tooltip ops were emitted AFTER all ClipPop ops (outside scroll container's ClipPush)!
    let last_clip_pop = f4.ir.ops.iter().rposition(|op| matches!(op, RenderOp::ClipPop)).unwrap();
    let tip_bg_idx = f4.ir.ops.iter().position(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == card_bg)).unwrap();
    let tip_dmg_idx = f4.ir.ops.iter().position(|op| matches!(op, RenderOp::FillRect { fill: FillPaint::Solid(c), .. } if *c == dmg_color)).unwrap();
    assert!(tip_bg_idx > last_clip_pop && tip_dmg_idx > tip_bg_idx, "tooltip_node must emit outside all open ClipPushes");

    // Verify Item-bound text inside tooltip_node ("+20 dmg") and comparison note are in the rendered text ops!
    let tip_strings = decode_text_ops_after(&f4.ir, last_clip_pop + 1);
    assert!(tip_strings.iter().any(|s| s.contains("+20 dmg")), "expected Item-bound DamageText in tooltip, got {tip_strings:?}");
    assert!(tip_strings.iter().any(|s| s.contains("Iron Dagger")), "expected comparison note in tooltip, got {tip_strings:?}");

    // Update state bound ONLY inside tooltip_node -> updates tooltip text with ZERO main-tree relayouts!
    state.put_value(
        inv_addr("compare"),
        StateValue::Record(vec![("EquippedNote".into(), StateValue::Text("vs Mythril Blade (+42 dmg)".into()))]),
    );
    let f5 = core.frame(frame_at(560, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.layout_count(), 1, "tooltip-only reactive update must NOT increment layout_count");
    let last_clip_pop_5 = f5.ir.ops.iter().rposition(|op| matches!(op, RenderOp::ClipPop)).unwrap();
    let tip_strings_5 = decode_text_ops_after(&f5.ir, last_clip_pop_5 + 1);
    assert!(tip_strings_5.iter().any(|s| s.contains("Mythril Blade")), "updated tooltip-only binding must render: {tip_strings_5:?}");

    // Direct render() check: ZERO Placed entries added by rich tooltip_node!
    let rendered = render::render(
        bound,
        &laid,
        &RenderInput {
            scale: 1.0,
            viewport: (800.0, 600.0),
            scroll: &ScrollOffsets::default(),
            theme: &Theme::std(),
            session: Session::EMPTY.with_tooltip(Some(TooltipView::Node {
                anchor: "inv_rows#2:02/row_btn",
                node: match index.get(&"inv_rows#2:02/row_btn".to_string()).unwrap() {
                    Node::Button(b) => b.tooltip_node.as_deref().unwrap(),
                    _ => unreachable!(),
                },
            })),
        },
        &mut FixedMeasure::pixels(),
    );
    assert_eq!(rendered.placed.len(), laid.nodes.len(), "rich tooltip_node must add ZERO Placed entries");

    // Dismiss on Escape
    let f6 = core.frame(
        frame_at(570, vec![InputEvent::Key { key: Key::Escape, modifiers: Modifiers::default(), repeat: false }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(!has_solid_color(&f6.ir, card_bg));
    assert_eq!(f6.next_wake, None);
}

#[test]
fn rich_tooltip_clamping_all_four_host_kinds_and_precedence() {
    let tip_bg_box = Rgba { r: Channel::try_new(11).unwrap(), g: Channel::try_new(22).unwrap(), b: Channel::try_new(33).unwrap(), a: Channel::try_new(255).unwrap() };
    let tip_bg_img = Rgba { r: Channel::try_new(44).unwrap(), g: Channel::try_new(55).unwrap(), b: Channel::try_new(66).unwrap(), a: Channel::try_new(255).unwrap() };
    let tip_bg_btn = Rgba { r: Channel::try_new(77).unwrap(), g: Channel::try_new(88).unwrap(), b: Channel::try_new(99).unwrap(), a: Channel::try_new(255).unwrap() };
    let tip_bg_path = Rgba { r: Channel::try_new(111).unwrap(), g: Channel::try_new(122).unwrap(), b: Channel::try_new(133).unwrap(), a: Channel::try_new(255).unwrap() };

    let make_tip = |id: &str, bg: Rgba, label: &str| {
        a::box_()
            .id(format!("{id}_card"))
            .width(120.0)
            .height(50.0)
            .bg(bg)
            .child(a::text(label).id(format!("{id}_txt")))
            .build()
    };

    // Anchor 1: Box at bottom-right edge (760, 560, 40x40) with BOTH tooltip_node AND plain tooltip!
    let edge_box = a::box_()
        .id("edge_box")
        .position(Position::Absolute)
        .inset(Some(px(560.0)), None, None, Some(px(760.0)))
        .size(40.0, 40.0)
        .tooltip("Plain fallback should NOT win")
        .tooltip_node(make_tip("bx", tip_bg_box, "Rich box tip"))
        .build();

    // Anchor 2: Image inside an absolute wrapper at (10, 10, 40x40) with bound visible tooltip_node
    let tip_img_card = a::box_()
        .id("img_card")
        .visible(record_bind(INV_SCHEMA, "ui", "TipVisible"))
        .width(100.0)
        .height(40.0)
        .bg(tip_bg_img)
        .child(a::text("Image rich tip").id("img_tip_txt"))
        .build();
    let img_wrap = a::box_()
        .id("img_wrap")
        .position(Position::Absolute)
        .inset(Some(px(10.0)), None, None, Some(px(10.0)))
        .child(
            a::image("icons", "sword")
                .id("img_anchor")
                .tooltip_node(tip_img_card),
        )
        .build();

    // Anchor 3: Button inside an absolute wrapper at (100, 10)
    let btn_wrap = a::box_()
        .id("btn_wrap")
        .position(Position::Absolute)
        .inset(Some(px(10.0)), None, None, Some(px(100.0)))
        .child(
            a::button("noop", a::text("Click").id("btn_lbl"))
                .id("btn_anchor")
                .tooltip_node(make_tip("btn", tip_bg_btn, "Rich button tip")),
        )
        .build();

    // Anchor 4: Path inside an absolute wrapper at (220, 10)
    let path_wrap = a::box_()
        .id("path_wrap")
        .position(Position::Absolute)
        .inset(Some(px(10.0)), None, None, Some(px(220.0)))
        .child(
            a::path(40.0, 40.0)
                .id("path_anchor")
                .fill(hex("#334155"))
                .circle(20.0, 20.0, 16.0)
                .tooltip_node(make_tip("pth", tip_bg_path, "Rich path tip")),
        )
        .build();

    // Anchor 5: Box with wide wrapping text (should clamp width <= 360.0)
    let wide_tip = a::box_()
        .id("wide_card")
        .bg(tip_bg_box)
        .child(
            a::text("This is an extraordinarily long RPG item lore paragraph intended to exceed 360 logical pixels so Taffy wraps it cleanly.")
                .id("wide_txt")
                .wrap(true),
        )
        .build();
    let wide_anchor = a::box_()
        .id("wide_anchor")
        .position(Position::Absolute)
        .inset(Some(px(100.0)), None, None, Some(px(10.0)))
        .size(60.0, 30.0)
        .bg(hex("#475569"))
        .tooltip_node(wide_tip)
        .build();

    let document = Ui::surface(PROVIDER, "all_four", 1, "All Four")
        .command("noop", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
        .root(
            a::box_()
                .id("root")
                .size(800.0, 600.0)
                .children([edge_box, img_wrap, btn_wrap, path_wrap, wide_anchor]),
        )
        .build();

    let mut state = MemState::new();
    state.put_value(
        inv_addr("ui"),
        StateValue::Record(vec![("TipVisible".into(), StateValue::Bool(true))]),
    );
    state.put(
        PROVIDER,
        &AssetCatalog {
            provider_id: PROVIDER.into(),
            catalog_id: seg("icons"),
            version: ver(1),
            assets: vec![AssetEntry {
                id: "sword".into(),
                media_type: "image/png".into(),
                uri: "asset://icons/sword.png".into(),
                width: count(40),
                height: count(40),
            }],
        },
    );
    let (mut core, mut ids) = setup_core(&document, &mut state);
    core.frame(frame_at(1, vec![]), Ports { state: &mut state, ids: &mut ids });

    // 1. Edge Box -> clamps X <= 800 - 120 - 4 and flips Y above 560! Also beats plain tooltip!
    core.frame(
        frame_at(100, vec![InputEvent::PointerMove { at: (775.0, 575.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let f_edge = core.frame(frame_at(550, vec![]), Ports { state: &mut state, ids: &mut ids });
    let edge_tip_rect = f_edge
        .ir
        .ops
        .iter()
        .find_map(|op| match op {
            RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == tip_bg_box => Some(*rect),
            _ => None,
        })
        .expect("Box rich tooltip rendered");
    assert!(edge_tip_rect.x + edge_tip_rect.w <= 800.0 - 4.0 + 0.01, "right clamp failed: {edge_tip_rect:?}");
    assert!(edge_tip_rect.y + edge_tip_rect.h <= 560.0, "flip above bottom edge failed: {edge_tip_rect:?}");
    let plain_bg = Theme::std().color("thing.tooltip.bg").unwrap();
    assert!(!has_solid_color(&f_edge.ir, plain_bg), "tooltip_node must take precedence over plain tooltip");

    // 2. Image anchor (visible = true -> shows; visible = false -> suppressed + next_wake = None)
    core.frame(
        frame_at(600, vec![InputEvent::PointerMove { at: (20.0, 20.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let f_img = core.frame(frame_at(1050, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(has_solid_color(&f_img.ir, tip_bg_img));
    state.put_value(
        inv_addr("ui"),
        StateValue::Record(vec![("TipVisible".into(), StateValue::Bool(false))]),
    );
    let f_img_hidden = core.frame(frame_at(1060, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(!has_solid_color(&f_img_hidden.ir, tip_bg_img), "hidden tooltip_node must not render");
    assert_eq!(f_img_hidden.next_wake, None);

    // 3. Button anchor
    core.frame(
        frame_at(1100, vec![InputEvent::PointerMove { at: (120.0, 20.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let f_btn = core.frame(frame_at(1550, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(has_solid_color(&f_btn.ir, tip_bg_btn));

    // 4. Path anchor
    core.frame(
        frame_at(1600, vec![InputEvent::PointerMove { at: (235.0, 25.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let f_path = core.frame(frame_at(2050, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert!(has_solid_color(&f_path.ir, tip_bg_path));

    // 5. Wide wrapping tooltip clamps width <= 360.0 (and <= viewport - 8.0 when narrow)
    core.frame(
        frame_at_vp(2100, (800.0, 600.0), vec![InputEvent::PointerMove { at: (20.0, 110.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let f_wide = core.frame(frame_at_vp(2550, (800.0, 600.0), vec![]), Ports { state: &mut state, ids: &mut ids });
    let wide_rect = f_wide
        .ir
        .ops
        .iter()
        .find_map(|op| match op {
            RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == tip_bg_box => Some(*rect),
            _ => None,
        })
        .expect("wide rich tooltip rendered");
    assert!(wide_rect.w <= 360.0 + 0.01, "rich tooltip width must clamp to 360px, got {}", wide_rect.w);

    // Narrow 200px viewport -> clamps max_w to 192.0!
    let f_narrow = core.frame(frame_at_vp(2560, (200.0, 400.0), vec![]), Ports { state: &mut state, ids: &mut ids });
    let narrow_rect = f_narrow
        .ir
        .ops
        .iter()
        .find_map(|op| match op {
            RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == tip_bg_box => Some(*rect),
            _ => None,
        })
        .expect("narrow rich tooltip rendered");
    assert!(narrow_rect.w <= 192.0 + 0.01, "rich tooltip width must clamp to viewport - 8, got {}", narrow_rect.w);
    assert_eq!(core.layout_count(), 2, "only viewport resize caused layout, not tooltips");
}

#[test]
fn composition_use_and_slot_clone_deep_expand_tooltip_node() {
    let comp = Ui::composition(PROVIDER, "tip_comp", 1)
        .param("lbl", ParamKind::Text)
        .param("slot", ParamKind::Slot)
        .body(
            a::col()
                .id("body")
                .child(
                    a::box_()
                        .id("inner_box")
                        .tooltip_node(
                            a::box_()
                                .id("comp_tip")
                                .child(a::text(param("lbl")).id("comp_tip_lbl")),
                        ),
                )
                .child(slot("slot")),
        )
        .build();

    let slot_tip = a::box_()
        .id("slot_host")
        .tooltip_node(a::text("Slot tip").id("slot_tip_txt"))
        .build();

    let doc = Ui::surface(PROVIDER, "comp_surface", 1, "Comp")
        .root(
            a::col()
                .id("root")
                .child(
                    a::use_(
                        CompositionRef { publisher: PROVIDER.into(), name: seg("tip_comp"), version: ver(1) },
                        [],
                    )
                    .id("u1")
                    .arg("lbl", ArgValue::Text(TextArg { value: "Expanded!".into() }))
                    .arg("slot", ArgValue::Slot(SlotArg { nodes: vec![slot_tip] })),
                ),
        )
        .build();

    let mut state = MemState::new();
    state.put(PROVIDER, &comp);
    let resolution = resolve(&doc, &state, &Limits::default());
    assert!(resolution.diagnostics.is_empty(), "unexpected diagnostics: {:?}", resolution.diagnostics);
    let tree = resolution.tree.unwrap();

    let mut binder = thing_core::bind::Binder::new(Limits::default());
    binder.bind(tree, &mut state, &mut Ledger::new());
    let bound = binder.tree(&doc.record_key()).unwrap();
    let index = bound.index();
    assert!(index.contains_key(&"u1/comp_tip_lbl".to_string()));
    assert!(index.contains_key(&"slot_tip_txt".to_string()));
    assert_eq!(
        bound.value("u1/comp_tip_lbl", thing_core::bind::Field::Content),
        Some(&thing_core::bind::Bound::Text("Expanded!".into()))
    );
}

#[test]
fn validate_rejects_forbidden_nodes_and_nested_tooltip_node_inside_tooltip_node() {
    let state = MemState::new();
    let make_doc = |tip: Node| {
        Ui::surface(PROVIDER, "bad_tip", 1, "Bad")
            .command("act", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .command("ptr", POINTER_EVENT_SCHEMA, Vec::<String>::new())
            .command("whl", WHEEL_EVENT_SCHEMA, Vec::<String>::new())
            .command("drg", DRAG_EVENT_SCHEMA, Vec::<String>::new())
            .root(a::box_().id("host").tooltip_node(tip))
            .build()
    };

    // 1. Nested tooltip_node
    let nested = a::box_()
        .id("outer_tip")
        .tooltip_node(a::text("Inner").id("inner_tip"))
        .build();
    let r1 = resolve(&make_doc(nested), &state, &Limits::default());
    assert!(r1.tree.is_none());
    assert!(r1.diagnostics.iter().any(|d| d.code == Code::InvalidInteraction));

    // 2. Interactive controls (Button, Toggle, Slider, TextInput, Select)
    for ctrl in [
        a::button("act", a::text("B").id("b_lbl")).id("bad_btn").build(),
        Node::from(a::toggle(false, "act").id("bad_tog")),
        Node::from(a::slider(0.0, 1.0, 0.1, 0.5, "act").id("bad_sld")),
        Node::from(a::text_input("", "act").id("bad_ti")),
        Node::from(a::select([("a", "A")], record_bind(INV_SCHEMA, "s", "V"), "act").id("bad_sel")),
    ] {
        let r = resolve(&make_doc(ctrl), &state, &Limits::default());
        assert!(r.tree.is_none());
        assert!(r.diagnostics.iter().any(|d| d.code == Code::InvalidInteraction));
    }

    // 3. Overlay inside tooltip_node
    let ovl: Node = a::overlay(Anchor::Viewport, "act").id("bad_ovl").into();
    let r3 = resolve(&make_doc(ovl), &state, &Limits::default());
    assert!(r3.tree.is_none());
    assert!(r3.diagnostics.iter().any(|d| d.code == Code::InvalidInteraction));

    // 4. on_pointer / on_wheel inside tooltip_node
    let ptr_box = a::box_().id("bad_ptr").on_pointer("ptr").build();
    let r4 = resolve(&make_doc(ptr_box), &state, &Limits::default());
    assert!(r4.tree.is_none());
    assert!(r4.diagnostics.iter().any(|d| d.code == Code::InvalidInteraction));

    let whl_box = a::box_().id("bad_whl").on_wheel("whl").build();
    let r5 = resolve(&make_doc(whl_box), &state, &Limits::default());
    assert!(r5.tree.is_none());
    assert!(r5.diagnostics.iter().any(|d| d.code == Code::InvalidInteraction));

    // 5. drag inside tooltip_node
    let drg_box = a::box_().id("bad_drg").drag(drag("item", "drg")).build();
    let r6 = resolve(&make_doc(drg_box), &state, &Limits::default());
    assert!(r6.tree.is_none());
    assert!(r6.diagnostics.iter().any(|d| d.code == Code::InvalidInteraction));

    // 6. Duplicate ID between main tree and tooltip_node
    let dup: Node = a::text("collides").id("host").into();
    let r7 = resolve(&make_doc(dup), &state, &Limits::default());
    assert!(r7.tree.is_none());
    assert!(r7.diagnostics.iter().any(|d| d.code == Code::DuplicateNodeId));

    // 7. Depth limit enforced inside tooltip_node
    let mut deep: Node = a::text("leaf").id("leaf").into();
    for i in 0..5 {
        deep = a::box_().id(format!("d{i}")).child(deep).build();
    }
    let r8 = resolve(&make_doc(deep), &state, &Limits { max_tree_depth: 4, ..Limits::default() });
    assert!(r8.tree.is_none());
    assert!(r8.diagnostics.iter().any(|d| d.code == Code::ExpansionLimit));
}

#[test]
fn tooltip_node_layout_cached_and_invalidated_cleanly() {
    let mut state = MemState::new();
    let tip_addr = Address {
        provider: PROVIDER.into(),
        schema: INV_SCHEMA.into(),
        key: "tip_state".into(),
    };
    state.put_value(
        tip_addr.clone(),
        StateValue::Record(vec![("Label".into(), StateValue::Text("First Tip".into()))]),
    );

    let bound_label = ValString::Bind(record_bind(INV_SCHEMA, "tip_state", "Label"));
    let btn1 = a::button("act", a::text("One").id("lbl1"))
        .id("btn1")
        .tooltip_node(
            a::box_()
                .id("tip1_box")
                .child(a::text(bound_label).id("tip1_txt"))
                .build(),
        )
        .build();
    let btn2 = a::button("act", a::text("Two").id("lbl2"))
        .id("btn2")
        .tooltip_node(
            a::box_()
                .id("tip2_box")
                .child(a::text("Second Tip").id("tip2_txt"))
                .build(),
        )
        .build();
    let doc = SurfaceDocument {
        provider_id: PROVIDER.into(),
        label: seg("tip_cache"),
        version: ver(1),
        title: "Tip Cache".into(),
        root: a::box_().id("root").direction(Direction::Column).child(btn1).child(btn2).build(),
        commands: vec![CommandDecl {
            id: "act".into(),
            payload_schema: "gamecult.thing3.test.act.v1".into(),
            captures: vec![],
            confirm: None,
        }],
        shortcuts: vec![],
        styles: None,
    };
    state.put(&doc.provider_id, &doc);

    let mut core = Core::new(Config::new("test.h5a"), Box::new(FixedMeasure::pixels()));
    core.show(doc.provider_id.clone(), doc.record_key());
    let mut ids = SeqIds::default();
    let frame_at = |ms: i64, vp: (f32, f32), scale: f32, events: Vec<InputEvent>| FrameInput {
        now: Timestamp(ms),
        viewport: vp,
        scale,
        events,
    };
    core.frame(frame_at(0, (800.0, 600.0), 1.0, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.tooltip_layout_count(), 0);

    // Hover btn1 (y=10) and pass delay -> tooltip_layout_count becomes 1.
    core.frame(
        frame_at(100, (800.0, 600.0), 1.0, vec![InputEvent::PointerMove { at: (10.0, 10.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    core.frame(frame_at(600, (800.0, 600.0), 1.0, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.tooltip_layout_count(), 1);

    // Subsequent frames while hovering unchanged btn1 must hit cache (tooltip_layout_count stays 1).
    for ms in [616, 632, 648] {
        core.frame(frame_at(ms, (800.0, 600.0), 1.0, vec![]), Ports { state: &mut state, ids: &mut ids });
    }
    assert_eq!(core.tooltip_layout_count(), 1);

    // Bound state change invalidates cache -> tooltip_layout_count becomes 2.
    state.put_value(
        tip_addr,
        StateValue::Record(vec![("Label".into(), StateValue::Text("Updated Tip".into()))]),
    );
    core.frame(frame_at(664, (800.0, 600.0), 1.0, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.tooltip_layout_count(), 2);

    // Viewport change invalidates cache -> tooltip_layout_count becomes 3.
    core.frame(frame_at(680, (640.0, 480.0), 1.0, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.tooltip_layout_count(), 3);

    // Scale change invalidates cache -> tooltip_layout_count becomes 4.
    core.frame(frame_at(696, (640.0, 480.0), 2.0, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.tooltip_layout_count(), 4);

    // Hover btn2 (y=34) -> new node invalidates cache -> tooltip_layout_count becomes 5.
    core.frame(
        frame_at(710, (640.0, 480.0), 2.0, vec![InputEvent::PointerMove { at: (10.0, 34.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    core.frame(frame_at(1200, (640.0, 480.0), 2.0, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.tooltip_layout_count(), 5);
}

#[test]
fn tooltip_layout_cache_skips_unrelated_surface_telemetry_and_invalidates_on_tooltip_change() {
    let mut state = MemState::new();
    let hud_addr = inv_addr("hud");
    let tip_addr = inv_addr("tip_state");
    state.put_value(
        hud_addr.clone(),
        StateValue::Record(vec![("Hp".into(), StateValue::Text("HP 100".into()))]),
    );
    state.put_value(
        tip_addr.clone(),
        StateValue::Record(vec![("Lore".into(), StateValue::Text("Initial Lore".into()))]),
    );

    let hud_hp = a::text(ValString::Bind(record_bind(INV_SCHEMA, "hud", "Hp"))).id("hud_hp");
    let item_btn = a::button("act", a::text("Sword").id("sword_lbl"))
        .id("sword_btn")
        .tooltip_node(
            a::box_()
                .id("tip_box")
                .child(a::text(ValString::Bind(record_bind(INV_SCHEMA, "tip_state", "Lore"))).id("tip_lore"))
                .build(),
        )
        .build();
    let doc = Ui::surface(PROVIDER, "tip_hud_isolation", 1, "HUD Isolation")
        .command("act", EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
        .root(a::col().id("root").child(hud_hp).child(item_btn))
        .build();
    state.put(&doc.provider_id, &doc);

    let mut core = Core::new(Config::new("test.h6b"), Box::new(FixedMeasure::pixels()));
    core.show(doc.provider_id.clone(), doc.record_key());
    let mut ids = SeqIds::default();

    core.frame(frame_at(0, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.tooltip_layout_count(), 0);

    // Hover sword_btn (row 2, below hud_hp at y~16..34) and pass delay.
    core.frame(
        frame_at(100, vec![InputEvent::PointerMove { at: (10.0, 24.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let f_shown = core.frame(frame_at(600, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.tooltip_layout_count(), 1);
    let before_texts = decode_text_ops_after(&f_shown.ir, 0);
    assert!(before_texts.iter().any(|s| s.contains("Initial Lore")));

    // Tick unrelated surface telemetry (HP) 10 times: main layout_count advances,
    // yet tooltip_layout_count delta MUST stay == 0!
    let main_layouts_before = core.layout_count();
    for i in 1..=10 {
        state.put_value(
            hud_addr.clone(),
            StateValue::Record(vec![("Hp".into(), StateValue::Text(format!("HP {}", 100 - i)))]),
        );
        let f_tick = core.frame(frame_at(600 + i * 16, vec![]), Ports { state: &mut state, ids: &mut ids });
        assert_eq!(core.tooltip_layout_count(), 1, "unrelated HUD telemetry tick #{i} must not re-layout tooltip");
        let tick_texts = decode_text_ops_after(&f_tick.ir, 0);
        assert!(tick_texts.iter().any(|s| s.contains("Initial Lore")));
    }
    assert!(core.layout_count() > main_layouts_before);

    // Now update a bound field INSIDE tooltip_node: tooltip_layout_count MUST increment and render new text.
    state.put_value(
        tip_addr,
        StateValue::Record(vec![("Lore".into(), StateValue::Text("Updated Lore".into()))]),
    );
    let f_updated = core.frame(frame_at(800, vec![]), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.tooltip_layout_count(), 2);
    let updated_texts = decode_text_ops_after(&f_updated.ir, 0);
    assert!(updated_texts.iter().any(|s| s.contains("Updated Lore")));
}

#[test]
fn rich_tooltip_horizontal_flip_when_neither_below_nor_above_fits() {
    let bg_left_anchor = Rgba {
        r: Channel::try_new(21).unwrap(),
        g: Channel::try_new(42).unwrap(),
        b: Channel::try_new(63).unwrap(),
        a: Channel::try_new(255).unwrap(),
    };
    let bg_right_anchor = Rgba {
        r: Channel::try_new(84).unwrap(),
        g: Channel::try_new(105).unwrap(),
        b: Channel::try_new(126).unwrap(),
        a: Channel::try_new(255).unwrap(),
    };

    let make_tall_tip = |id: &str, bg: Rgba| {
        a::box_()
            .id(format!("{id}_card"))
            .size(180.0, 260.0)
            .bg(bg)
            .child(a::text("Tall comparison card").id(format!("{id}_txt")))
            .build()
    };

    // Viewport is 800x400; anchors at y=160..220 leave 180px below and 160px above,
    // so a 260px-tall tooltip fits neither below nor above and must flip horizontally!
    let left_anchor = a::box_()
        .id("left_anchor")
        .position(Position::Absolute)
        .inset(Some(px(160.0)), None, None, Some(px(100.0)))
        .size(60.0, 60.0)
        .bg(hex("#334155"))
        .tooltip_node(make_tall_tip("left", bg_left_anchor))
        .build();

    let right_anchor = a::box_()
        .id("right_anchor")
        .position(Position::Absolute)
        .inset(Some(px(160.0)), None, None, Some(px(680.0)))
        .size(60.0, 60.0)
        .bg(hex("#334155"))
        .tooltip_node(make_tall_tip("right", bg_right_anchor))
        .build();

    let doc = Ui::surface(PROVIDER, "hflip", 1, "Horizontal Flip")
        .root(
            a::box_()
                .id("root")
                .size(800.0, 400.0)
                .children([left_anchor, right_anchor]),
        )
        .build();

    let mut state = MemState::new();
    let (mut core, mut ids) = setup_core(&doc, &mut state);
    core.frame(frame_at_vp(1, (800.0, 400.0), vec![]), Ports { state: &mut state, ids: &mut ids });

    // 1. Hover left_anchor (100..160) -> flips to the RIGHT (x >= 100 + 60 + 6 = 166).
    core.frame(
        frame_at_vp(100, (800.0, 400.0), vec![InputEvent::PointerMove { at: (120.0, 180.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let f_left = core.frame(frame_at_vp(600, (800.0, 400.0), vec![]), Ports { state: &mut state, ids: &mut ids });
    let left_tip_rect = f_left
        .ir
        .ops
        .iter()
        .find_map(|op| match op {
            RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == bg_left_anchor => Some(*rect),
            _ => None,
        })
        .expect("left_anchor tall tooltip rendered");
    assert!(
        left_tip_rect.x >= 166.0 - 0.01 && left_tip_rect.x + left_tip_rect.w <= 800.0 - 4.0 + 0.01,
        "expected right-flipped tooltip next to left_anchor (x>=166), got {left_tip_rect:?}"
    );
    assert!(left_tip_rect.y >= 4.0 && left_tip_rect.y + left_tip_rect.h <= 400.0 - 4.0 + 0.01);

    // 2. Hover right_anchor (680..740) -> right doesn't fit -> flips to the LEFT (x + w <= 680 - 6 = 674).
    core.frame(
        frame_at_vp(700, (800.0, 400.0), vec![InputEvent::PointerMove { at: (700.0, 180.0), buttons: 0, modifiers: Modifiers::default() }]),
        Ports { state: &mut state, ids: &mut ids },
    );
    let f_right = core.frame(frame_at_vp(1200, (800.0, 400.0), vec![]), Ports { state: &mut state, ids: &mut ids });
    let right_tip_rect = f_right
        .ir
        .ops
        .iter()
        .find_map(|op| match op {
            RenderOp::FillRect { rect, fill: FillPaint::Solid(c), .. } if *c == bg_right_anchor => Some(*rect),
            _ => None,
        })
        .expect("right_anchor tall tooltip rendered");
    assert!(
        right_tip_rect.x >= 4.0 - 0.01 && right_tip_rect.x + right_tip_rect.w <= 674.0 + 0.01,
        "expected left-flipped tooltip next to right_anchor (right<=674), got {right_tip_rect:?}"
    );
    assert!(right_tip_rect.y >= 4.0 && right_tip_rect.y + right_tip_rect.h <= 400.0 - 4.0 + 0.01);
}
