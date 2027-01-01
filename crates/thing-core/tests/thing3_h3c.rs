//! Cut H3c integration tests: `ValueTransform` evaluation, `-0.0` `BindKey` normalization,
//! `Expander::bind` transform preservation, `ButtonNode.arg` -> `CommandInvocation.arg`
//! (literal, bound, Repeat item, `Use` `Param`, keyboard Enter, pointer, and `confirm` gate).

use thing_contract::*;
use thing_core::bind::{Applied, Binder, Bound, Field};
use thing_core::diagnostic::Code;
use thing_core::input::{InputEvent, Key, Modifiers, PointerButton};
use thing_core::layout::{LayoutFrame, layout};
use thing_core::port::{Address, Ledger, StatePort, StateValue};
use thing_core::render::{
    FillPaint as IrFillPaint, RenderInput, RenderOp, ScrollOffsets, Session, render,
};
use thing_core::resolve::{Limits, resolve};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_testkit::build::*;
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;
use thing_testkit::store::PINNED_NOW;

const PUB: &str = "pub.h3c";
const PROV: &str = "provider.h3c";
const SCHEMA: &str = "gamecult.thing3.test.h3c.v1";

fn addr(key: &str) -> Address {
    Address { provider: PROV.into(), schema: SCHEMA.into(), key: key.into() }
}

fn state_bind(
    key: &str,
    member: &str,
    format: Option<Format>,
    transform: Option<ValueTransform>,
) -> Bind {
    Bind {
        source: StateSource::Record(StateRef {
            provider: Some(PROV.into()),
            schema: SCHEMA.into(),
            key: key.into(),
        }),
        member: path(&[member]),
        format,
        transform,
    }
}

fn rec(fields: &[(&str, StateValue)]) -> StateValue {
    StateValue::Record(fields.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect())
}

fn surface_of(root: Node, commands: Vec<CommandDecl>) -> SurfaceDocument {
    SurfaceDocument {
        provider_id: PROV.into(),
        label: seg("main"),
        version: ver(1),
        title: "h3c".into(),
        root,
        commands,
        shortcuts: vec![],
        styles: None,
    }
}

fn bind_doc(
    doc: &SurfaceDocument,
    state: &mut MemState,
) -> (thing_core::bind::BoundTree, Vec<thing_core::diagnostic::Diagnostic>) {
    let res = resolve(doc, state, &Limits::default());
    let tree = res.tree.unwrap_or_else(|| panic!("resolve failed: {:?}", res.diagnostics));
    let mut binder = Binder::new(Limits::default());
    let mut ledger = Ledger::new();
    let applied = binder.bind(tree, state, &mut ledger);
    let bound = binder.tree(&doc.record_key()).expect("bound tree").clone();
    (bound, applied.diagnostics)
}

fn number_box(id: &str, x: ValFiniteF64) -> Node {
    let mut c = common(id);
    c.translate = Some(TranslateVal { x, y: val_f64(0.0) });
    Node::Box(BoxNode {
        common: c,
        style: style(),
        paint: plain_paint(),
        role: Role::Group,
        children: vec![],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    })
}

fn color_box(id: &str, c: ColorVal) -> Node {
    let mut s = style();
    s.size = size2(px(20.0), px(20.0));
    Node::Box(BoxNode {
        common: common(id),
        style: s,
        paint: Paint {
            background: Some(solid(c)),
            border: None,
            radii: radii(0.0),
            shadow: None,
        },
        role: Role::Group,
        children: vec![],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    })
}

fn bool_box(id: &str, visible: ValBool) -> Node {
    let mut c = common(id);
    c.visible = visible;
    Node::Box(BoxNode {
        common: c,
        style: style(),
        paint: plain_paint(),
        role: Role::Group,
        children: vec![],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    })
}

#[test]
fn linear_map_normal_inverted_clamp_overflow_and_faults() {
    let mut state = MemState::new();
    state.put_value(
        addr("m"),
        rec(&[
            ("v_mid", StateValue::Float(25.0)),
            ("v_over", StateValue::Float(150.0)),
            ("v_zero", StateValue::Float(0.0)),
            ("v_nan", StateValue::Float(f64::NAN)),
            ("v_inf", StateValue::Float(f64::INFINITY)),
            ("v_int", StateValue::Int(50)),
        ]),
    );

    let t_normal = ValueTransform::LinearMap(LinearMap {
        in_min: fin(0.0),
        in_max: fin(100.0),
        out_min: fin(10.0),
        out_max: fin(50.0),
        clamp: true,
    });
    let t_inv_clamped = ValueTransform::LinearMap(LinearMap {
        in_min: fin(0.0),
        in_max: fin(100.0),
        out_min: fin(100.0),
        out_max: fin(0.0),
        clamp: true,
    });
    let t_unclamped = ValueTransform::LinearMap(LinearMap {
        in_min: fin(0.0),
        in_max: fin(100.0),
        out_min: fin(0.0),
        out_max: fin(200.0),
        clamp: false,
    });
    let t_huge_span = ValueTransform::LinearMap(LinearMap {
        in_min: fin(-1.0e308),
        in_max: fin(1.0e308),
        out_min: fin(10.0),
        out_max: fin(20.0),
        clamp: true,
    });
    let t_degenerate = ValueTransform::LinearMap(LinearMap {
        in_min: fin(42.0),
        in_max: fin(42.0),
        out_min: fin(0.0),
        out_max: fin(100.0),
        clamp: true,
    });

    let root = boxed(
        "root",
        vec![
            number_box("norm", ValFiniteF64::Bind(state_bind("m", "v_mid", None, Some(t_normal.clone())))),
            number_box("norm_int", ValFiniteF64::Bind(state_bind("m", "v_int", None, Some(t_normal)))),
            number_box("inv_clamp", ValFiniteF64::Bind(state_bind("m", "v_over", None, Some(t_inv_clamped)))),
            number_box("unclamped", ValFiniteF64::Bind(state_bind("m", "v_over", None, Some(t_unclamped)))),
            number_box("huge", ValFiniteF64::Bind(state_bind("m", "v_zero", None, Some(t_huge_span)))),
            number_box(
                "nan_err",
                ValFiniteF64::Bind(state_bind(
                    "m",
                    "v_nan",
                    None,
                    Some(ValueTransform::LinearMap(LinearMap {
                        in_min: fin(0.0),
                        in_max: fin(1.0),
                        out_min: fin(0.0),
                        out_max: fin(1.0),
                        clamp: true,
                    })),
                )),
            ),
            number_box(
                "inf_err",
                ValFiniteF64::Bind(state_bind(
                    "m",
                    "v_inf",
                    None,
                    Some(ValueTransform::LinearMap(LinearMap {
                        in_min: fin(0.0),
                        in_max: fin(1.0),
                        out_min: fin(0.0),
                        out_max: fin(1.0),
                        clamp: false,
                    })),
                )),
            ),
            number_box("degen_err", ValFiniteF64::Bind(state_bind("m", "v_mid", None, Some(t_degenerate)))),
        ],
    );

    let (bound, diags) = bind_doc(&surface_of(root, vec![]), &mut state);
    assert_eq!(bound.value(&nid("norm"), Field::TranslateX), Some(&Bound::Number(20.0)));
    assert_eq!(bound.value(&nid("norm_int"), Field::TranslateX), Some(&Bound::Number(30.0)));
    // Inverted range clamped: 150 > in_max=100 -> out_max=0.0, clamped within [0.0, 100.0] without panic.
    assert_eq!(bound.value(&nid("inv_clamp"), Field::TranslateX), Some(&Bound::Number(0.0)));
    assert_eq!(bound.value(&nid("unclamped"), Field::TranslateX), Some(&Bound::Number(300.0)));
    // Huge span midpoint via halved() avoids (-1e308..1e308) difference overflow -> 15.0!
    assert_eq!(bound.value(&nid("huge"), Field::TranslateX), Some(&Bound::Number(15.0)));

    for err_id in ["nan_err", "inf_err", "degen_err"] {
        assert!(
            matches!(bound.value(&nid(err_id), Field::TranslateX), Some(Bound::Error(_))),
            "{err_id} should bind to Error, got {:?}",
            bound.value(&nid(err_id), Field::TranslateX)
        );
    }
    assert_eq!(diags.len(), 3, "{diags:?}");
}

#[test]
fn threshold_color_last_stop_wins_and_nan_fault() {
    let mut state = MemState::new();
    state.put_value(
        addr("t"),
        rec(&[
            ("low", StateValue::Float(10.0)),
            ("tie", StateValue::Float(75.0)),
            ("mid_unsorted", StateValue::Float(60.0)),
            ("nan", StateValue::Float(f64::NAN)),
        ]),
    );

    let def = rgba_u8(1, 2, 3, 255);
    let c_first = rgba_u8(10, 10, 10, 255);
    let c_last = rgba_u8(20, 20, 20, 255);
    let c_unsorted = rgba_u8(30, 30, 30, 255);
    let tf = ValueTransform::ThresholdColor(ThresholdColor {
        default_color: def,
        stops: vec![
            ColorStop { min: fin(75.0), color: c_first },
            ColorStop { min: fin(75.0), color: c_last },
            ColorStop { min: fin(50.0), color: c_unsorted },
        ],
    });

    let root = boxed(
        "root",
        vec![
            color_box("c_low", ColorVal::Bind(state_bind("t", "low", None, Some(tf.clone())))),
            color_box("c_tie", ColorVal::Bind(state_bind("t", "tie", None, Some(tf.clone())))),
            color_box("c_mid", ColorVal::Bind(state_bind("t", "mid_unsorted", None, Some(tf.clone())))),
            color_box("c_nan", ColorVal::Bind(state_bind("t", "nan", None, Some(tf)))),
        ],
    );

    let (bound, diags) = bind_doc(&surface_of(root, vec![]), &mut state);
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert_eq!(diags[0].code, Code::BindTypeMismatch);
    assert_eq!(diags[0].node.as_deref(), Some("c_nan"));

    let laid = layout(
        &bound,
        &LayoutFrame { viewport: (200.0, 200.0), scale: 1.0 },
        &mut FixedMeasure::pixels(),
    )
    .expect("layout");
    let theme = Theme::std();
    let ir = render(
        &bound,
        &laid,
        &RenderInput {
            scale: 1.0,
            viewport: (200.0, 200.0),
            scroll: &ScrollOffsets::default(),
            theme: &theme,
            session: Session::EMPTY,
        },
        &mut FixedMeasure::pixels(),
    )
    .ir;

    let fills: Vec<Rgba> = ir
        .ops
        .iter()
        .filter_map(|op| match op {
            RenderOp::FillRect { fill: IrFillPaint::Solid(c), .. } => Some(*c),
            _ => None,
        })
        .collect();
    // c_low -> def, c_tie -> c_last (last duplicate stop wins), c_mid -> c_unsorted, c_nan -> fallback
    assert_eq!(&fills[0..3], &[def, c_last, c_unsorted]);
}

#[test]
fn compare_bool_exact_int_precision_and_string_eq() {
    let exact_target = 9_007_199_254_740_992.0_f64; // 2^53
    let exact_int_plus_one: i128 = 9_007_199_254_740_993; // 2^53 + 1 (rounds to 2^53 in f64!)

    let mut state = MemState::new();
    state.put_value(
        addr("cmp"),
        rec(&[
            ("big_p1", StateValue::Int(exact_int_plus_one)),
            ("big_eq", StateValue::Int(9_007_199_254_740_992)),
            ("f", StateValue::Float(12.5)),
            ("nan", StateValue::Float(f64::NAN)),
            ("mode", StateValue::Text("raw".into())),
        ]),
    );

    let cmp_tf = |op: CompareOp, val: f64| ValueTransform::CompareBool(CompareBool { op, value: fin(val) });
    let seq_tf = |s: &str, invert: bool| ValueTransform::StringEq(StringEq { value: s.into(), invert });

    let root = boxed(
        "root",
        vec![
            bool_box("int_eq_p1", ValBool::Bind(state_bind("cmp", "big_p1", None, Some(cmp_tf(CompareOp::Eq, exact_target))))),
            bool_box("int_neq_p1", ValBool::Bind(state_bind("cmp", "big_p1", None, Some(cmp_tf(CompareOp::Neq, exact_target))))),
            bool_box("int_gt_p1", ValBool::Bind(state_bind("cmp", "big_p1", None, Some(cmp_tf(CompareOp::Gt, exact_target))))),
            bool_box("int_eq_exact", ValBool::Bind(state_bind("cmp", "big_eq", None, Some(cmp_tf(CompareOp::Eq, exact_target))))),
            bool_box("f_gte", ValBool::Bind(state_bind("cmp", "f", None, Some(cmp_tf(CompareOp::Gte, 12.5))))),
            bool_box("f_lt", ValBool::Bind(state_bind("cmp", "f", None, Some(cmp_tf(CompareOp::Lt, 12.5))))),
            bool_box("cmp_nan", ValBool::Bind(state_bind("cmp", "nan", None, Some(cmp_tf(CompareOp::Gt, 0.0))))),
            bool_box("str_hit", ValBool::Bind(state_bind("cmp", "mode", None, Some(seq_tf("raw", false))))),
            bool_box("str_miss", ValBool::Bind(state_bind("cmp", "mode", None, Some(seq_tf("filtered", false))))),
            bool_box("str_inv_hit", ValBool::Bind(state_bind("cmp", "mode", None, Some(seq_tf("raw", true))))),
            bool_box("str_inv_miss", ValBool::Bind(state_bind("cmp", "mode", None, Some(seq_tf("filtered", true))))),
        ],
    );

    let (bound, diags) = bind_doc(&surface_of(root, vec![]), &mut state);
    assert_eq!(bound.value(&nid("int_eq_p1"), Field::Visible), Some(&Bound::Bool(false)));
    assert_eq!(bound.value(&nid("int_neq_p1"), Field::Visible), Some(&Bound::Bool(true)));
    assert_eq!(bound.value(&nid("int_gt_p1"), Field::Visible), Some(&Bound::Bool(true)));
    assert_eq!(bound.value(&nid("int_eq_exact"), Field::Visible), Some(&Bound::Bool(true)));
    assert_eq!(bound.value(&nid("f_gte"), Field::Visible), Some(&Bound::Bool(true)));
    assert_eq!(bound.value(&nid("f_lt"), Field::Visible), Some(&Bound::Bool(false)));
    assert!(matches!(bound.value(&nid("cmp_nan"), Field::Visible), Some(Bound::Error(_))));
    assert_eq!(bound.value(&nid("str_hit"), Field::Visible), Some(&Bound::Bool(true)));
    assert_eq!(bound.value(&nid("str_miss"), Field::Visible), Some(&Bound::Bool(false)));
    assert_eq!(bound.value(&nid("str_inv_hit"), Field::Visible), Some(&Bound::Bool(false)));
    assert_eq!(bound.value(&nid("str_inv_miss"), Field::Visible), Some(&Bound::Bool(true)));
    assert_eq!(diags.len(), 1, "{diags:?}");
}

#[test]
fn absent_bypass_fault_guards_signed_zero_dedup_and_use_expander() {
    let mut state = MemState::new();
    state.put_value(addr("vals"), rec(&[("n", StateValue::Float(50.0))]));

    let comp = CompositionDocument {
        publisher: PUB.into(),
        name: seg("gauge"),
        version: ver(1),
        params: vec![],
        body: number_box(
            "inner",
            ValFiniteF64::Bind(Bind {
                source: StateSource::Record(StateRef { provider: None, schema: SCHEMA.into(), key: "vals".into() }),
                member: path(&["n"]),
                format: None,
                transform: Some(ValueTransform::LinearMap(LinearMap {
                    in_min: fin(0.0),
                    in_max: fin(100.0),
                    out_min: fin(0.0),
                    out_max: fin(10.0),
                    clamp: true,
                })),
            }),
        ),
    };
    state.put(PUB, &comp);

    let tf_pos_zero = ValueTransform::CompareBool(CompareBool { op: CompareOp::Gt, value: fin(0.0) });
    let tf_neg_zero = ValueTransform::CompareBool(CompareBool { op: CompareOp::Gt, value: fin(-0.0) });
    let tf_thresh = ValueTransform::ThresholdColor(ThresholdColor {
        default_color: rgba_u8(0, 0, 0, 255),
        stops: vec![ColorStop { min: fin(10.0), color: rgba_u8(255, 0, 0, 255) }],
    });
    let tf_linear = ValueTransform::LinearMap(LinearMap {
        in_min: fin(0.0),
        in_max: fin(100.0),
        out_min: fin(0.0),
        out_max: fin(10.0),
        clamp: true,
    });

    let root = boxed(
        "root",
        vec![
            // Absent bypasses LinearMap cleanly.
            number_box("absent_num", ValFiniteF64::Bind(state_bind("missing_rec", "n", None, Some(tf_linear.clone())))),
            // Format + transform both set -> BindError.
            number_box(
                "both_err",
                ValFiniteF64::Bind(state_bind(
                    "vals",
                    "n",
                    Some(Format::Number(NumberFormat { precision: count(0), percent: false, unit: None })),
                    Some(tf_linear),
                )),
            ),
            // Mismatched Want: ThresholdColor on Number site -> BindError.
            number_box("want_err", ValFiniteF64::Bind(state_bind("vals", "n", None, Some(tf_thresh)))),
            // +0.0 vs -0.0 CompareBool dedup via BindKey (must resolve and update together on state change).
            bool_box("pos0", ValBool::Bind(state_bind("vals", "n", None, Some(tf_pos_zero)))),
            bool_box("neg0", ValBool::Bind(state_bind("vals", "n", None, Some(tf_neg_zero)))),
            // Use expanding composition body preserves transform and fills provider.
            Node::Use(UseNode {
                common: common("used_gauge"),
                composition: CompositionRef { publisher: PUB.into(), name: seg("gauge"), version: ver(1) },
                args: vec![],
            }),
        ],
    );

    let doc = surface_of(root, vec![]);
    let res = resolve(&doc, &state, &Limits::default());
    let tree = res.tree.expect("resolves");
    let mut binder = Binder::new(Limits::default());
    let mut ledger = Ledger::new();
    let applied = binder.bind(tree, &mut state, &mut ledger);

    let bound = binder.tree(&doc.record_key()).expect("bound");
    assert_eq!(bound.value(&nid("absent_num"), Field::TranslateX), Some(&Bound::Absent));
    assert!(matches!(bound.value(&nid("both_err"), Field::TranslateX), Some(Bound::Error(_))));
    assert!(matches!(bound.value(&nid("want_err"), Field::TranslateX), Some(Bound::Error(_))));
    assert_eq!(bound.value(&nid("pos0"), Field::Visible), Some(&Bound::Bool(true)));
    assert_eq!(bound.value(&nid("neg0"), Field::Visible), Some(&Bound::Bool(true)));
    assert_eq!(bound.value(&nid("used_gauge"), Field::TranslateX), Some(&Bound::Number(5.0)));
    assert_eq!(applied.diagnostics.len(), 2, "{:?}", applied.diagnostics);
    assert!(applied.diagnostics.iter().all(|d| d.code == Code::BindTypeMismatch));

    // Update vals.n = -1.0 -> drain & apply must dirty both pos0 and neg0 cleanly and flip both to false.
    let _ = state.drain();
    state.put_value(addr("vals"), rec(&[("n", StateValue::Float(-1.0))]));
    let mut dirty = Applied::default();
    for ch in state.drain() {
        let a = binder.apply(&ch, &mut state, &mut ledger);
        for (s, ids) in a.dirty {
            dirty.dirty.entry(s).or_default().extend(ids);
        }
    }
    let updated = binder.tree(&doc.record_key()).expect("updated");
    assert_eq!(updated.value(&nid("pos0"), Field::Visible), Some(&Bound::Bool(false)));
    assert_eq!(updated.value(&nid("neg0"), Field::Visible), Some(&Bound::Bool(false)));
    assert_eq!(updated.value(&nid("used_gauge"), Field::TranslateX), Some(&Bound::Number(0.0)));
    let dirty_ids = dirty.dirty.get(&doc.record_key()).expect("dirty surface");
    assert!(dirty_ids.contains(&nid("pos0")));
    assert!(dirty_ids.contains(&nid("neg0")));
}

#[test]
fn button_arg_literal_bound_repeat_param_keyboard_and_confirm_populate_invocation() {
    let mut state = MemState::new();
    state.put_value(addr("btn"), rec(&[("tab", StateValue::Text("incidents".into()))]));
    state.put_value(
        Address { provider: PROV.into(), schema: SCHEMA.into(), key: "item-1".into() },
        rec(&[("key", StateValue::Text("row-alpha".into()))]),
    );

    let comp = CompositionDocument {
        publisher: PUB.into(),
        name: seg("argbtn"),
        version: ver(1),
        params: vec![
            ParamDecl { name: "cmd".into(), kind: ParamKind::Command },
            ParamDecl { name: "arg_val".into(), kind: ParamKind::Text },
        ],
        body: Node::Button(ButtonNode {
            common: common("inner"),
            content: vec![text("lbl", "ParamBtn")],
            on_activate: CommandRef::Param(param("cmd")),
            enabled: lit_bool(true),
            active: None,
            tooltip_node: None,
            arg: Some(ValString::Param(param("arg_val"))),
        }),
    };
    state.put(PUB, &comp);

    let mk_btn = |id: &str, cmd: &str, lbl: &str, arg: Option<ValString>| {
        Node::Button(ButtonNode {
            common: common(id),
            content: vec![text(&format!("{id}_t"), lbl)],
            on_activate: command(cmd),
            enabled: lit_bool(true),
            active: None,
            tooltip_node: None,
            arg,
        })
    };

    let row_btn = mk_btn("rbtn", "act", "Row", Some(ValString::Bind(item_bind(path(&["key"])))));
    let rep = Node::Repeat(RepeatNode {
        common: common("rows"),
        collection: CollectionSource::Records(RecordsSource {
            provider: Some(PROV.into()),
            schema: SCHEMA.into(),
            key_prefix: "item-".into(),
        }),
        key_member: path(&["key"]),
        template: Box::new(row_btn),
    });

    let mut root_style = style();
    root_style.gap = size2(px(0.0), px(4.0));
    let root_node = Node::Box(BoxNode {
        common: common("root"),
        style: root_style,
        paint: plain_paint(),
        role: Role::Group,
        children: vec![
            mk_btn("b_lit", "act", "Lit", Some(lit_text("alerts"))),
            mk_btn("b_bind", "act", "Bind", Some(ValString::Bind(state_bind("btn", "tab", None, None)))),
            mk_btn("b_none", "act", "NoArg", None),
            mk_btn("b_confirm", "danger", "Danger", Some(lit_text("drop-cache"))),
            Node::Use(UseNode {
                common: common("b_use"),
                composition: CompositionRef { publisher: PUB.into(), name: seg("argbtn"), version: ver(1) },
                args: vec![
                    Arg { name: "cmd".into(), value: Box::new(ArgValue::Command(CommandArg { command: command("act") })) },
                    Arg { name: "arg_val".into(), value: Box::new(ArgValue::Text(TextArg { value: "from-param".into() })) },
                ],
            }),
            rep,
        ],
        on_pointer: None,
        on_wheel: None,
        tooltip_node: None,
    });

    let doc = surface_of(
        root_node,
        vec![
            CommandDecl {
                id: "act".into(),
                payload_schema: EMPTY_PAYLOAD_SCHEMA.into(),
                captures: vec![],
                confirm: None,
            },
            CommandDecl {
                id: "danger".into(),
                payload_schema: EMPTY_PAYLOAD_SCHEMA.into(),
                captures: vec![],
                confirm: Some("Confirm?".into()),
            },
        ],
    );
    let surf_key = doc.record_key();
    state.put(PROV, &doc);

    let mut core = Core::new(Config::new("test.h3c"), Box::new(FixedMeasure::pixels()));
    core.show(PROV.into(), surf_key);
    let mut ids = SeqIds::new();

    let f0 = core.frame(
        FrameInput { now: PINNED_NOW, viewport: (400.0, 400.0), scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f0.diagnostics.is_empty(), "{:?}", f0.diagnostics);

    let press_enter = |core: &mut Core, state: &mut MemState, ids: &mut SeqIds, ms: i64| {
        core.frame(
            FrameInput {
                now: Timestamp(PINNED_NOW.0 + ms),
                viewport: (400.0, 400.0),
                scale: 1.0,
                events: vec![InputEvent::Key { key: Key::Enter, modifiers: Modifiers::default(), repeat: false }],
            },
            Ports { state, ids },
        )
    };
    let press_tab = |core: &mut Core, state: &mut MemState, ids: &mut SeqIds, ms: i64| {
        core.frame(
            FrameInput {
                now: Timestamp(PINNED_NOW.0 + ms),
                viewport: (400.0, 400.0),
                scale: 1.0,
                events: vec![InputEvent::Key { key: Key::Tab, modifiers: Modifiers::default(), repeat: false }],
            },
            Ports { state, ids },
        );
    };

    // Focus 1: b_lit (const arg)
    press_tab(&mut core, &mut state, &mut ids, 10);
    let o1 = press_enter(&mut core, &mut state, &mut ids, 20);
    assert_eq!(o1.outbound.len(), 1);
    assert_eq!(o1.outbound[0].command, "act");
    assert_eq!(o1.outbound[0].arg.as_deref(), Some("alerts"));
    state.put(PROV, &CommandResult::completed(&o1.outbound[0], seq(1), None, false, None));

    // Focus 2: b_bind (bound arg) + complete + live update!
    press_tab(&mut core, &mut state, &mut ids, 30);
    let o2 = press_enter(&mut core, &mut state, &mut ids, 40);
    assert_eq!(o2.outbound[0].arg.as_deref(), Some("incidents"));
    state.put(PROV, &CommandResult::completed(&o2.outbound[0], seq(1), None, false, None));
    state.put_value(addr("btn"), rec(&[("tab", StateValue::Text("failed".into()))]));
    // Drain state update in one frame so the new bound value is drawn, then press Enter on the next frame.
    let _ = core.frame(
        FrameInput { now: Timestamp(PINNED_NOW.0 + 45), viewport: (400.0, 400.0), scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut ids },
    );
    let o2b = press_enter(&mut core, &mut state, &mut ids, 50);
    assert_eq!(o2b.outbound[0].arg.as_deref(), Some("failed"));

    // Focus 3: b_none (None arg)
    press_tab(&mut core, &mut state, &mut ids, 60);
    let o3 = press_enter(&mut core, &mut state, &mut ids, 70);
    assert_eq!(o3.outbound[0].arg, None);

    // Focus 4: b_confirm (confirm gate preserves arg!)
    press_tab(&mut core, &mut state, &mut ids, 80);
    let o4_hold = press_enter(&mut core, &mut state, &mut ids, 90);
    assert!(o4_hold.outbound.is_empty(), "confirm gate must hold first activation");
    assert!(core.confirming().is_some());
    core.confirm(true, Timestamp(PINNED_NOW.0 + 100), Ports { state: &mut state, ids: &mut ids });
    let o4_confirmed = core.frame(
        FrameInput { now: Timestamp(PINNED_NOW.0 + 101), viewport: (400.0, 400.0), scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(o4_confirmed.outbound.len(), 1);
    assert_eq!(o4_confirmed.outbound[0].command, "danger");
    assert_eq!(o4_confirmed.outbound[0].arg.as_deref(), Some("drop-cache"));

    // Focus 5: b_use (expanded Param arg)
    press_tab(&mut core, &mut state, &mut ids, 110);
    let o5 = press_enter(&mut core, &mut state, &mut ids, 120);
    assert_eq!(o5.outbound.len(), 1);
    assert_eq!(o5.outbound[0].arg.as_deref(), Some("from-param"));

    // Focus 6: Repeat item button (StateSource::Item on ButtonNode.arg)
    press_tab(&mut core, &mut state, &mut ids, 130);
    let o6 = press_enter(&mut core, &mut state, &mut ids, 140);
    assert_eq!(o6.outbound.len(), 1);
    assert_eq!(o6.outbound[0].command, "act");
    assert_eq!(o6.outbound[0].arg.as_deref(), Some("row-alpha"));

    // Also verify pointer click on b_lit emits arg cleanly.
    let pointer_out = core.frame(
        FrameInput {
            now: Timestamp(PINNED_NOW.0 + 150),
            viewport: (400.0, 400.0),
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: (10.0, 6.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
                InputEvent::PointerUp { at: (10.0, 6.0), button: PointerButton::Primary, modifiers: Modifiers::default() },
            ],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(pointer_out.outbound.len(), 1);
    assert_eq!(pointer_out.outbound[0].command, "act");
    assert_eq!(pointer_out.outbound[0].arg.as_deref(), Some("alerts"));
}
