//! Unit tests for Cut 2: interactive lanes, stream coalescing/backpressure, `flush_pending`,
//! `compute_local_coords`, `stream_timeout_ms`, `forget`, shortcuts, and `OpenExternal.resume` guard.

use std::collections::HashMap;

use thing_contract::{wire, *};
use thing_testkit::build::*;

use super::*;
use crate::bind::{Binder, Instance};
use crate::diagnostic::Code;
use crate::layout::Rect;
use crate::port::{Address, Change, Entry, IdSource, Interest, Ledger, Lookup, Prefix, Record, StatePort, StateValue, SubscriptionId};
use crate::render::{Placed, RenderIr, Rendered};
use crate::resolve::{Limits, resolve};

const PROVIDER: &str = "provider.interactive";
const FEED: &str = "provider.feed";
const BASE_MS: i64 = 1_700_000_000_000;

fn at(ms: i64) -> Timestamp {
    Timestamp(BASE_MS + ms)
}

#[derive(Default)]
struct Port {
    records: HashMap<Address, Entry>,
    subs: u64,
}

impl Port {
    fn put_surface(&mut self, doc: &SurfaceDocument) {
        let address = Address {
            provider: doc.provider_id.clone(),
            schema: SchemaId::new(SurfaceDocument::SCHEMA_NAME),
            key: RecordKey::new(doc.record_key()),
        };
        self.records.insert(address.clone(), Entry { address, record: Record::Surface(doc.clone()) });
    }

    fn put_item(&mut self, id: &str) {
        let address = Address {
            provider: ProviderId::new(FEED),
            schema: SchemaId::new("gamecult.thing.test.item.v1"),
            key: RecordKey::new(id),
        };
        let entry = Entry {
            address: address.clone(),
            record: Record::State {
                schema: address.schema.clone(),
                value: StateValue::Record(vec![
                    ("Id".into(), StateValue::Text(id.into())),
                    ("Title".into(), StateValue::Text(id.into())),
                ]),
            },
        };
        self.records.insert(address, entry);
    }
}

impl StatePort for Port {
    fn read(&self, address: &Address) -> Lookup {
        self.records.get(address).map_or(Lookup::Absent, |e| Lookup::Present(e.clone()))
    }

    fn list(&self, prefix: &Prefix) -> Vec<Lookup> {
        let mut found: Vec<_> = self
            .records
            .values()
            .filter(|e| prefix.matches(&e.address))
            .cloned()
            .collect();
        found.sort_by(|a, b| a.address.key.as_str().cmp(b.address.key.as_str()));
        found.into_iter().map(Lookup::Present).collect()
    }

    fn subscribe(&mut self, _: Interest) -> SubscriptionId {
        self.subs += 1;
        SubscriptionId(self.subs)
    }

    fn unsubscribe(&mut self, _: SubscriptionId) {}

    fn drain(&mut self) -> Vec<Change> {
        Vec::new()
    }
}

#[derive(Default)]
struct Counter(u128);

impl IdSource for Counter {
    fn fill(&mut self, bytes: &mut [u8; 16]) {
        self.0 += 1;
        *bytes = self.0.to_be_bytes();
    }
}

fn ptr_decl(id: &str) -> CommandDecl {
    CommandDecl {
        id: CommandId::new(id),
        payload_schema: SchemaId::new(PointerEventPayload::SCHEMA_NAME),
        captures: vec![],
        confirm: None,
    }
}

fn wheel_decl(id: &str) -> CommandDecl {
    CommandDecl {
        id: CommandId::new(id),
        payload_schema: SchemaId::new(WheelEventPayload::SCHEMA_NAME),
        captures: vec![],
        confirm: None,
    }
}

fn ctrl_decl(id: &str, confirm: Option<&str>) -> CommandDecl {
    CommandDecl {
        id: CommandId::new(id),
        payload_schema: SchemaId::new(format!("gamecult.thing.test.{id}.v1")),
        captures: vec![],
        confirm: confirm.map(Into::into),
    }
}

fn canvas_box(id: &str, on_pointer: Option<&str>, on_wheel: Option<&str>, children: Vec<Node>) -> Node {
    Node::Box(BoxNode {
        common: common(id),
        style: style(),
        paint: plain_paint(),
        role: Role::Group,
        children,
        on_pointer: on_pointer.map(command),
        on_wheel: on_wheel.map(command),
    })
}

fn btn(id: &str, cmd: &str) -> Node {
    Node::Button(ButtonNode {
        common: common(id),
        content: vec![],
        on_activate: command(cmd),
        enabled: lit_bool(true),
        active: None,
    })
}

fn surface_doc(version: i64, root: Node, commands: Vec<CommandDecl>) -> SurfaceDocument {
    SurfaceDocument {
        provider_id: ProviderId::new(PROVIDER),
        label: seg("main"),
        version: ver(version),
        title: "interactive".into(),
        root,
        commands,
        shortcuts: vec![],
    }
}

fn default_surface(version: i64) -> SurfaceDocument {
    surface_doc(
        version,
        boxed(
            "root",
            vec![
                canvas_box("canvas", Some("ptr"), Some("whl"), vec![]),
                btn("go", "go"),
                btn("ask", "ask"),
            ],
        ),
        vec![ptr_decl("ptr"), wheel_decl("whl"), ctrl_decl("go", None), ctrl_decl("ask", Some("Really?"))],
    )
}

fn rendered_with(placed: Vec<(NodeId, Rect)>) -> Rendered {
    Rendered {
        ir: RenderIr::default(),
        placed: placed
            .into_iter()
            .map(|(id, rect)| Placed { id, rect, visible: Some(rect), content: None })
            .collect(),
        diagnostics: vec![],
    }
}

struct Rig {
    state: Port,
    ledger: Ledger,
    binder: Binder,
    commands: Commands,
    drafts: Drafts,
    ids: Counter,
    surface: String,
    provider: ProviderId,
}

impl Rig {
    fn new(mut state: Port, doc: &SurfaceDocument) -> Self {
        state.put_surface(doc);
        let tree = resolve(doc, &state, &Limits::default()).tree.expect("resolves");
        let mut ledger = Ledger::new();
        let mut binder = Binder::new(Limits::default());
        binder.bind(tree, &mut state, &mut ledger);
        Self {
            state,
            ledger,
            binder,
            commands: Commands::new("renderer.test", 15_000, 500),
            drafts: Drafts::new(),
            ids: Counter::default(),
            surface: doc.record_key(),
            provider: doc.provider_id.clone(),
        }
    }

    fn rebind(&mut self, doc: &SurfaceDocument) {
        self.state.put_surface(doc);
        let tree = resolve(doc, &self.state, &Limits::default()).tree.expect("resolves");
        self.binder.bind(tree, &mut self.state, &mut self.ledger);
    }

    fn result_change(&self, result: CommandResult) -> Change {
        let address = Address {
            provider: self.provider.clone(),
            schema: SchemaId::new(CommandResult::SCHEMA_NAME),
            key: RecordKey::new(result.record_key()),
        };
        Change::Upsert(Entry { address, record: Record::Result(result) })
    }

    fn deliver(&mut self, change: &Change, now: Timestamp) -> Answered {
        let binder = &self.binder;
        self.commands.apply(change, now, &|key| binder.tree(key), &mut self.drafts, &mut self.state, &mut self.ledger)
    }

    fn complete(&mut self, inv: &CommandInvocation, seq: i32, now: Timestamp) -> Answered {
        let res = CommandResult::completed(inv, Seq::new(seq).unwrap(), None, false, None);
        self.deliver(&self.result_change(res), now)
    }

    fn flush(&mut self, rendered: &Rendered, now: Timestamp, wheel_still_hits: impl Fn((f32, f32), &NodeId) -> bool) -> Vec<Diagnostic> {
        let tree = self.binder.tree(&self.surface).expect("bound");
        self.commands.flush_pending(
            tree,
            rendered,
            &self.drafts,
            now,
            &mut self.ids,
            &mut self.state,
            &mut self.ledger,
            |at, _, _, _, id| wheel_still_hits(at, id),
        )
    }
}

#[test]
fn compute_local_coords_handles_normal_unclamped_degenerate_and_non_finite() {
    let rect = Rect { x: 100.0, y: 50.0, w: 200.0, h: 100.0 };
    assert_eq!(compute_local_coords((150.0, 100.0), rect), (0.25, 0.5, 50.0, 50.0, 200.0, 100.0));

    // Drag outside rect: unclamped negative and > 1.0 normalized coordinates.
    assert_eq!(compute_local_coords((50.0, 200.0), rect), (-0.25, 1.5, -50.0, 150.0, 200.0, 100.0));

    // Degenerate width/height <= 0 -> 0.0 for normalized x/y and 0.0 for width/height.
    let zero_w = Rect { x: 10.0, y: 20.0, w: 0.0, h: 100.0 };
    assert_eq!(compute_local_coords((15.0, 70.0), zero_w), (0.0, 0.5, 5.0, 50.0, 0.0, 100.0));
    let neg_h = Rect { x: 10.0, y: 20.0, w: 50.0, h: -4.0 };
    assert_eq!(compute_local_coords((35.0, 30.0), neg_h), (0.5, 0.0, 25.0, 10.0, 50.0, 0.0));

    // Non-finite inputs fall back to 0.0 without NaN/Inf.
    let (x, y, lx, ly, w, h) = compute_local_coords((f32::NAN, f32::INFINITY), rect);
    assert_eq!((x, y, lx, ly, w, h), (0.0, 0.0, 0.0, 0.0, 200.0, 100.0));
}

#[test]
fn pointer_discrete_never_sets_busy_or_marks_and_up_cancel_bypass_confirming() {
    let mut rig = Rig::new(Port::default(), &default_surface(1));
    let tree = rig.binder.tree(&rig.surface).unwrap().clone();
    let canvas = nid("canvas");

    let down = PointerEventPayload::new(
        PointerPhase::Down,
        PointerButton::Primary,
        0.5,
        0.25,
        50.0,
        25.0,
        100.0,
        100.0,
        KeyModifiers::NONE,
        0.0,
        0.0,
        false,
        None,
    )
    .unwrap();
    let said = rig.commands.activate_pointer_discrete(
        &canvas,
        &CommandId::new("ptr"),
        down.clone(),
        &tree,
        &rig.drafts,
        at(10),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    assert!(said.is_empty(), "{said:?}");
    let inv_down = rig.commands.take_outbound();
    assert_eq!(inv_down.len(), 1);
    assert_eq!(wire::decode_pointer_event(&inv_down[0].payload).unwrap(), down);
    // Pointer lane must never mark the node busy or show up in NodeStates.
    assert!(!rig.commands.busy(&rig.surface, &canvas));
    assert_eq!(rig.commands.view(&rig.surface).get(&canvas), NodeState::default());

    // Enter confirming state on a control button ("ask").
    let said = rig.commands.activate(
        Activation { node: nid("ask"), kind: ActivationKind::Press },
        &tree,
        &mut rig.drafts,
        at(20),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    assert!(said.is_empty());
    assert!(rig.commands.confirming().is_some());

    // Down is blocked by confirming.
    let blocked_down = rig.commands.activate_pointer_discrete(
        &canvas,
        &CommandId::new("ptr"),
        down,
        &tree,
        &rig.drafts,
        at(25),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    assert_eq!(blocked_down.iter().map(|d| d.code).collect::<Vec<_>>(), vec![Code::ActivationBlocked]);
    assert!(rig.commands.take_outbound().is_empty());

    // Up and Cancel bypass confirming so cleanup never deadlocks!
    for phase in [PointerPhase::Up, PointerPhase::Cancel] {
        let p = PointerEventPayload::new(phase, PointerButton::Primary, 0.5, 0.5, 50.0, 50.0, 100.0, 100.0, KeyModifiers::NONE, 0.0, 0.0, false, None).unwrap();
        let said = rig.commands.activate_pointer_discrete(
            &canvas,
            &CommandId::new("ptr"),
            p,
            &tree,
            &rig.drafts,
            at(30),
            &mut rig.ids,
            &mut rig.state,
            &mut rig.ledger,
        );
        assert!(said.is_empty(), "{phase:?}: {said:?}");
        let out = rig.commands.take_outbound();
        assert_eq!(out.len(), 1);
        assert_eq!(wire::decode_pointer_event(&out[0].payload).unwrap().phase(), phase);
    }
}

#[test]
fn move_backpressure_latest_wins_and_recomputes_coords_and_version_on_flush() {
    let mut rig = Rig::new(Port::default(), &default_surface(1));
    let tree_v1 = rig.binder.tree(&rig.surface).unwrap().clone();
    let canvas = nid("canvas");
    let rect_v1 = Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 };

    // Idle Move mints immediately.
    let said = rig.commands.activate_pointer_move(
        &canvas,
        &CommandId::new("ptr"),
        (25.0, 50.0),
        rect_v1,
        PointerButton::Primary,
        KeyModifiers::NONE,
        &tree_v1,
        &rig.drafts,
        at(0),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    assert!(said.is_empty());
    let out1 = rig.commands.take_outbound();
    assert_eq!(out1.len(), 1);
    assert_eq!(out1[0].surface_version, ver(1));
    let p1 = wire::decode_pointer_event(&out1[0].payload).unwrap();
    assert_eq!((p1.x(), p1.y(), p1.local_x(), p1.local_y()), (0.25, 0.5, 25.0, 50.0));

    // Three more Moves while in-flight: 0 outbound; only latest wins.
    for (mx, my) in [(30.0, 30.0), (60.0, 40.0), (75.0, 50.0)] {
        let said = rig.commands.activate_pointer_move(
            &canvas,
            &CommandId::new("ptr"),
            (mx, my),
            rect_v1,
            PointerButton::Secondary,
            KeyModifiers { shift: true, ..KeyModifiers::NONE },
            &tree_v1,
            &rig.drafts,
            at(10),
            &mut rig.ids,
            &mut rig.state,
            &mut rig.ledger,
        );
        assert!(said.is_empty());
    }
    assert!(rig.commands.take_outbound().is_empty());

    // Completing Move #1 enqueues ready_streams but NEVER mints inside apply().
    let ans = rig.complete(&out1[0], 1, at(20));
    assert!(ans.diagnostics.is_empty());
    assert!(rig.commands.take_outbound().is_empty());

    // Rebind v2 with shifted/resized Placed::rect, then flush_pending.
    rig.rebind(&default_surface(2));
    let rect_v2 = Rect { x: 25.0, y: 0.0, w: 200.0, h: 100.0 };
    let rendered_v2 = rendered_with(vec![(canvas.clone(), rect_v2)]);
    let flush_diags = rig.flush(&rendered_v2, at(30), |_, _| true);
    assert!(flush_diags.is_empty());
    let out2 = rig.commands.take_outbound();
    assert_eq!(out2.len(), 1);
    assert_eq!(out2[0].surface_version, ver(2));
    let p2 = wire::decode_pointer_event(&out2[0].payload).unwrap();
    assert_eq!(p2.phase(), PointerPhase::Move);
    assert_eq!(p2.button(), PointerButton::Secondary);
    assert_eq!(p2.modifiers(), KeyModifiers { shift: true, ..KeyModifiers::NONE });
    // at=(75, 50) against rect=(25, 0, 200, 100) -> local=(50, 50), normalized=(0.25, 0.5).
    assert_eq!((p2.x(), p2.y(), p2.local_x(), p2.local_y(), p2.width(), p2.height()), (0.25, 0.5, 50.0, 50.0, 200.0, 100.0));
}

#[test]
fn drop_pending_move_clears_both_pending_and_ready_so_up_and_cancel_never_flush_stale_move() {
    let mut rig = Rig::new(Port::default(), &default_surface(1));
    let tree = rig.binder.tree(&rig.surface).unwrap().clone();
    let canvas = nid("canvas");
    let rect = Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 };
    let rendered = rendered_with(vec![(canvas.clone(), rect)]);

    // Move #1 in-flight, Move #2 pending, Move #1 completes -> key is in BOTH pending_streams and ready_streams.
    rig.commands.activate_pointer_move(
        &canvas,
        &CommandId::new("ptr"),
        (10.0, 10.0),
        rect,
        PointerButton::Primary,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(0),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    let m1 = rig.commands.take_outbound().pop().unwrap();
    rig.commands.activate_pointer_move(
        &canvas,
        &CommandId::new("ptr"),
        (20.0, 20.0),
        rect,
        PointerButton::Primary,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(5),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    rig.complete(&m1, 1, at(10));
    assert!(rig.commands.ready_streams.contains(&(rig.surface.clone(), canvas.clone(), StreamKind::Move)));

    // Up arrives before flush_pending -> drops pending + ready Move, mints Up.
    let up = PointerEventPayload::new(PointerPhase::Up, PointerButton::Primary, 0.2, 0.2, 20.0, 20.0, 100.0, 100.0, KeyModifiers::NONE, 0.0, 0.0, false, None).unwrap();
    rig.commands.activate_pointer_discrete(
        &canvas,
        &CommandId::new("ptr"),
        up,
        &tree,
        &rig.drafts,
        at(12),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    let out_up = rig.commands.take_outbound();
    assert_eq!(out_up.len(), 1);
    assert_eq!(wire::decode_pointer_event(&out_up[0].payload).unwrap().phase(), PointerPhase::Up);
    assert!(rig.commands.ready_streams.is_empty());
    assert!(rig.commands.pending_streams.is_empty());

    // Flush mints nothing (no stale Move after Up!).
    rig.flush(&rendered, at(15), |_, _| true);
    assert!(rig.commands.take_outbound().is_empty());

    // Same invariant for queue_cancel (modal-trap cancel).
    rig.commands.activate_pointer_move(
        &canvas,
        &CommandId::new("ptr"),
        (30.0, 30.0),
        rect,
        PointerButton::Primary,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(20),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    let m2 = rig.commands.take_outbound().pop().unwrap();
    rig.commands.activate_pointer_move(
        &canvas,
        &CommandId::new("ptr"),
        (40.0, 40.0),
        rect,
        PointerButton::Primary,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(25),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    rig.complete(&m2, 1, at(30));

    let cancel_payload = PointerEventPayload::new(PointerPhase::Cancel, PointerButton::Primary, 0.4, 0.4, 40.0, 40.0, 100.0, 100.0, KeyModifiers::NONE, 0.0, 0.0, false, None).unwrap();
    rig.commands.queue_cancel(QueuedCancel {
        surface_key: rig.surface.clone(),
        surface_version: ver(1),
        laid_node: canvas.clone(),
        declared_source: canvas.clone(),
        items: vec![],
        command_id: CommandId::new("ptr"),
        payload: cancel_payload.clone(),
    });
    assert!(rig.commands.pending_streams.is_empty());
    assert!(rig.commands.ready_streams.is_empty());

    rig.flush(&rendered, at(35), |_, _| true);
    let out_cancel = rig.commands.take_outbound();
    assert_eq!(out_cancel.len(), 1);
    assert_eq!(wire::decode_pointer_event(&out_cancel[0].payload).unwrap(), cancel_payload);
}

#[test]
fn wheel_accumulates_matching_overwrites_mismatch_and_skips_zero_or_unhit_on_flush() {
    let mut rig = Rig::new(Port::default(), &default_surface(1));
    let tree = rig.binder.tree(&rig.surface).unwrap().clone();
    let canvas = nid("canvas");
    let rect = Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 };
    let rendered = rendered_with(vec![(canvas.clone(), rect)]);

    // Idle wheel mints immediately.
    rig.commands.activate_wheel(
        &canvas,
        &CommandId::new("whl"),
        (10.0, 10.0),
        rect,
        1.0,
        -2.0,
        WheelUnit::Units,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(0),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    let w1 = rig.commands.take_outbound().pop().unwrap();

    // Matching (unit, modifiers) accumulate deltas and update `at` to latest.
    rig.commands.activate_wheel(
        &canvas,
        &CommandId::new("whl"),
        (20.0, 20.0),
        rect,
        2.0,
        -3.0,
        WheelUnit::Units,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(5),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    rig.commands.activate_wheel(
        &canvas,
        &CommandId::new("whl"),
        (80.0, 60.0),
        rect,
        3.0,
        -4.0,
        WheelUnit::Units,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(10),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    rig.complete(&w1, 1, at(15));
    rig.flush(&rendered, at(20), |_, _| true);
    let w2 = rig.commands.take_outbound().pop().unwrap();
    let wp2 = wire::decode_wheel_event(&w2.payload).unwrap();
    assert_eq!((wp2.delta_x(), wp2.delta_y()), (5.0, -7.0));
    assert_eq!((wp2.local_x(), wp2.local_y()), (80.0, 60.0));

    // Unit/modifier mismatch overwrites instead of summing.
    rig.commands.activate_wheel(
        &canvas,
        &CommandId::new("whl"),
        (10.0, 10.0),
        rect,
        2.0,
        -3.0,
        WheelUnit::Units,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(25),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    rig.commands.activate_wheel(
        &canvas,
        &CommandId::new("whl"),
        (30.0, 40.0),
        rect,
        0.0,
        -1.0,
        WheelUnit::Lines,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(26),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    let ctrl = KeyModifiers { ctrl: true, ..KeyModifiers::NONE };
    rig.commands.activate_wheel(
        &canvas,
        &CommandId::new("whl"),
        (50.0, 50.0),
        rect,
        0.0,
        4.0,
        WheelUnit::Lines,
        ctrl,
        &tree,
        &rig.drafts,
        at(27),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    rig.complete(&w2, 1, at(30));
    rig.flush(&rendered, at(35), |_, _| true);
    let w3 = rig.commands.take_outbound().pop().unwrap();
    let wp3 = wire::decode_wheel_event(&w3.payload).unwrap();
    assert_eq!((wp3.delta_x(), wp3.delta_y(), wp3.unit(), wp3.modifiers()), (0.0, 4.0, WheelUnit::Lines, ctrl));

    // Zero-delta cancellation skips flush.
    rig.commands.activate_wheel(
        &canvas,
        &CommandId::new("whl"),
        (50.0, 50.0),
        rect,
        0.0,
        5.0,
        WheelUnit::Units,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(40),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    rig.commands.activate_wheel(
        &canvas,
        &CommandId::new("whl"),
        (50.0, 50.0),
        rect,
        0.0,
        -5.0,
        WheelUnit::Units,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(41),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    rig.complete(&w3, 1, at(45));
    rig.flush(&rendered, at(50), |_, _| true);
    assert!(rig.commands.take_outbound().is_empty());

    // !wheel_still_hits skips flush.
    rig.commands.activate_wheel(
        &canvas,
        &CommandId::new("whl"),
        (50.0, 50.0),
        rect,
        0.0,
        -2.0,
        WheelUnit::Units,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(55),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    let w4 = rig.commands.take_outbound().pop().unwrap();
    rig.commands.activate_wheel(
        &canvas,
        &CommandId::new("whl"),
        (50.0, 50.0),
        rect,
        0.0,
        -9.0,
        WheelUnit::Units,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(56),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    rig.complete(&w4, 1, at(60));
    rig.flush(&rendered, at(65), |_, _| false);
    assert!(rig.commands.take_outbound().is_empty());
}

#[test]
fn repeat_instances_have_distinct_stream_keys_and_do_not_throttle_each_other() {
    let row = canvas_box("tile", Some("ptr"), Some("whl"), vec![]);
    let rows = Node::Repeat(RepeatNode {
        common: common("rows"),
        collection: CollectionSource::Records(RecordsSource {
            provider: Some(ProviderId::new(FEED)),
            schema: SchemaId::new("gamecult.thing.test.item.v1"),
            key_prefix: "item-".into(),
        }),
        key_member: path(&["Id"]),
        template: std::boxed::Box::new(row),
    });
    let doc = surface_doc(1, boxed("root", vec![rows]), vec![ptr_decl("ptr"), wheel_decl("whl")]);
    let mut state = Port::default();
    for id in ["item-0001", "item-0002"] {
        state.put_item(id);
    }
    let mut rig = Rig::new(state, &doc);
    let tree = rig.binder.tree(&rig.surface).unwrap().clone();
    let row1 = NodeId::new(format!("{}tile", Instance::scope_prefix("rows", "item-0001", false)));
    let row2 = NodeId::new(format!("{}tile", Instance::scope_prefix("rows", "item-0002", false)));
    let rect = Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 };

    rig.commands.activate_pointer_move(
        &row1,
        &CommandId::new("ptr"),
        (10.0, 10.0),
        rect,
        PointerButton::Primary,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(0),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    rig.commands.activate_pointer_move(
        &row2,
        &CommandId::new("ptr"),
        (20.0, 20.0),
        rect,
        PointerButton::Primary,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(5),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    let out = rig.commands.take_outbound();
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].source, nid("tile"));
    assert_eq!(out[0].items, vec!["item-0001"]);
    assert_eq!(out[1].source, nid("tile"));
    assert_eq!(out[1].items, vec!["item-0002"]);

    // Same for wheel across the two instances.
    rig.commands.activate_wheel(
        &row1,
        &CommandId::new("whl"),
        (10.0, 10.0),
        rect,
        0.0,
        -1.0,
        WheelUnit::Units,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(10),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    rig.commands.activate_wheel(
        &row2,
        &CommandId::new("whl"),
        (20.0, 20.0),
        rect,
        0.0,
        -2.0,
        WheelUnit::Units,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(11),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    let out_w = rig.commands.take_outbound();
    assert_eq!(out_w.len(), 2);
    assert_eq!(out_w[0].items, vec!["item-0001"]);
    assert_eq!(out_w[1].items, vec!["item-0002"]);
}

#[test]
fn stream_timeout_500ms_unblocks_pending_while_expire_retains_on_invocation_timeout() {
    let mut rig = Rig::new(Port::default(), &default_surface(1));
    let tree = rig.binder.tree(&rig.surface).unwrap().clone();
    let canvas = nid("canvas");
    let rect = Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 };
    let rendered = rendered_with(vec![(canvas.clone(), rect)]);

    // Mint Move #1 at t=0, queue Move #2 at t=100.
    rig.commands.activate_pointer_move(
        &canvas,
        &CommandId::new("ptr"),
        (10.0, 10.0),
        rect,
        PointerButton::Primary,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(0),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    let m1 = rig.commands.take_outbound().pop().unwrap();
    rig.commands.activate_pointer_move(
        &canvas,
        &CommandId::new("ptr"),
        (80.0, 80.0),
        rect,
        PointerButton::Primary,
        KeyModifiers::NONE,
        &tree,
        &rig.drafts,
        at(100),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );

    assert_eq!(rig.commands.next_deadline(), Some(at(500)));
    assert!(rig.commands.tick(at(499), &mut rig.state, &mut rig.ledger).is_empty());

    // At t=500, stream times out: diagnostic names diag_node, NO marks, does NOT mint inside tick.
    let timed_out = rig.commands.tick(at(500), &mut rig.state, &mut rig.ledger);
    assert_eq!(timed_out.len(), 1);
    assert_eq!(timed_out[0].code, Code::InvocationTimedOut);
    assert_eq!(timed_out[0].node, Some(canvas.clone()));
    assert_eq!(rig.commands.view(&rig.surface).get(&canvas), NodeState::default());
    assert!(rig.commands.take_outbound().is_empty());

    // Post-draw flush now mints Move #2.
    rig.flush(&rendered, at(500), |_, _| true);
    let out2 = rig.commands.take_outbound();
    assert_eq!(out2.len(), 1);
    assert_eq!(wire::decode_pointer_event(&out2[0].payload).unwrap().local_x(), 80.0);

    // Late result for Move #1 at t=1_000 (past 500ms, within 15_000ms retention) diagnoses ResultAfterTerminal!
    let late = rig.complete(&m1, 1, at(1_000));
    assert_eq!(late.diagnostics.len(), 1);
    assert_eq!(late.diagnostics[0].code, Code::ResultAfterTerminal);
    assert_eq!(late.diagnostics[0].node, Some(canvas.clone()));

    // After done(500) + invocation_timeout_ms(15_000) = 15_500, Move #1 has expired -> UnknownInvocation.
    let expired = rig.complete(&m1, 2, at(15_500));
    assert_eq!(expired.diagnostics.len(), 1);
    assert_eq!(expired.diagnostics[0].code, Code::UnknownInvocation);
}

#[test]
fn denied_failed_malformed_on_pointer_wheel_emit_diag_node_and_write_no_marks_while_control_marks_preserved() {
    let mut rig = Rig::new(Port::default(), &default_surface(1));
    let tree = rig.binder.tree(&rig.surface).unwrap().clone();
    let canvas = nid("canvas");
    let rect = Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 };
    let rendered = rendered_with(vec![(canvas.clone(), rect)]);

    // 1. Denied on PointerDiscrete -> ActivationRefused naming canvas, NO mark.
    let down = PointerEventPayload::new(PointerPhase::Down, PointerButton::Primary, 0.1, 0.1, 10.0, 10.0, 100.0, 100.0, KeyModifiers::NONE, 0.0, 0.0, false, None).unwrap();
    rig.commands.activate_pointer_discrete(&canvas, &CommandId::new("ptr"), down, &tree, &rig.drafts, at(0), &mut rig.ids, &mut rig.state, &mut rig.ledger);
    let inv_down = rig.commands.take_outbound().pop().unwrap();
    let denied = CommandResult::denied(&inv_down, Seq::new(1).unwrap(), "locked", None);
    let ans = rig.deliver(&rig.result_change(denied), at(10));
    assert_eq!(ans.diagnostics.len(), 1);
    assert_eq!(ans.diagnostics[0].code, Code::ActivationRefused);
    assert_eq!(ans.diagnostics[0].node, Some(canvas.clone()));
    assert!(ans.diagnostics[0].detail.contains("locked"));
    assert_eq!(rig.commands.view(&rig.surface).get(&canvas).mark, None);

    // 2. Failed on PointerMove -> ActivationRefused naming canvas, NO mark, AND unblocks pending Move.
    rig.commands.activate_pointer_move(&canvas, &CommandId::new("ptr"), (10.0, 10.0), rect, PointerButton::Primary, KeyModifiers::NONE, &tree, &rig.drafts, at(20), &mut rig.ids, &mut rig.state, &mut rig.ledger);
    let inv_m1 = rig.commands.take_outbound().pop().unwrap();
    rig.commands.activate_pointer_move(&canvas, &CommandId::new("ptr"), (90.0, 90.0), rect, PointerButton::Primary, KeyModifiers::NONE, &tree, &rig.drafts, at(25), &mut rig.ids, &mut rig.state, &mut rig.ledger);
    let failed = CommandResult::failed(&inv_m1, Seq::new(1).unwrap(), "boom");
    let ans = rig.deliver(&rig.result_change(failed), at(30));
    assert_eq!(ans.diagnostics.len(), 1);
    assert_eq!(ans.diagnostics[0].code, Code::ActivationRefused);
    assert_eq!(ans.diagnostics[0].node, Some(canvas.clone()));
    assert!(ans.diagnostics[0].detail.contains("boom"));
    assert_eq!(rig.commands.view(&rig.surface).get(&canvas).mark, None);
    rig.flush(&rendered, at(35), |_, _| true);
    assert_eq!(rig.commands.take_outbound().len(), 1);

    // 3. Malformed on Wheel -> MalformedResult naming canvas, NO mark, AND unblocks pending Wheel.
    rig.commands.activate_wheel(&canvas, &CommandId::new("whl"), (10.0, 10.0), rect, 0.0, -1.0, WheelUnit::Units, KeyModifiers::NONE, &tree, &rig.drafts, at(36), &mut rig.ids, &mut rig.state, &mut rig.ledger);
    let inv_w1 = rig.commands.take_outbound().pop().unwrap();
    rig.commands.activate_wheel(&canvas, &CommandId::new("whl"), (20.0, 20.0), rect, 0.0, -2.0, WheelUnit::Units, KeyModifiers::NONE, &tree, &rig.drafts, at(37), &mut rig.ids, &mut rig.state, &mut rig.ledger);
    let bad_key = CommandResult::pending(&inv_w1, Seq::FIRST, "").record_key();
    let bad_change = Change::Refused(crate::port::Refusal {
        address: Address {
            provider: rig.provider.clone(),
            schema: SchemaId::new(CommandResult::SCHEMA_NAME),
            key: RecordKey::new(bad_key),
        },
        kind: SchemaId::new(CommandResult::SCHEMA_NAME),
        detail: "corrupt".into(),
    });
    let ans_w = rig.deliver(&bad_change, at(38));
    assert_eq!(ans_w.diagnostics.len(), 1);
    assert_eq!(ans_w.diagnostics[0].code, Code::MalformedResult);
    assert_eq!(ans_w.diagnostics[0].node, Some(canvas.clone()));
    assert_eq!(rig.commands.view(&rig.surface).get(&canvas).mark, None);
    rig.flush(&rendered, at(39), |_, _| true);
    assert_eq!(rig.commands.take_outbound().len(), 1);

    // 4. Control node Failed STILL writes Mark::Failed as before.
    rig.commands.activate(Activation { node: nid("go"), kind: ActivationKind::Press }, &tree, &mut rig.drafts, at(40), &mut rig.ids, &mut rig.state, &mut rig.ledger);
    let inv_ctrl = rig.commands.take_outbound().pop().unwrap();
    assert!(rig.commands.busy(&rig.surface, &nid("go")));
    let ctrl_failed = CommandResult::failed(&inv_ctrl, Seq::new(1).unwrap(), "ctrl-boom");
    let ans_ctrl = rig.deliver(&rig.result_change(ctrl_failed), at(50));
    assert!(ans_ctrl.diagnostics.is_empty());
    assert_eq!(rig.commands.view(&rig.surface).get(&nid("go")).mark, Some(Mark::Failed { reason: "ctrl-boom".into() }));
}

#[test]
fn open_external_resume_rejects_pointer_and_wheel_commands() {
    let mut rig = Rig::new(Port::default(), &default_surface(1));
    let tree = rig.binder.tree(&rig.surface).unwrap().clone();

    for bad_cmd in ["ptr", "whl"] {
        rig.commands.activate(Activation { node: nid("go"), kind: ActivationKind::Press }, &tree, &mut rig.drafts, at(0), &mut rig.ids, &mut rig.state, &mut rig.ledger);
        let inv = rig.commands.take_outbound().pop().unwrap();
        let effect = Effect::OpenExternal(OpenExternalEffect {
            url: "https://example.com/auth".into(),
            resume: command(bad_cmd),
        });
        let res = CommandResult::completed(&inv, Seq::new(1).unwrap(), None, false, Some(effect));
        let ans = rig.deliver(&rig.result_change(res), at(10));
        assert!(ans.effects.is_empty(), "{bad_cmd}: OpenExternal must be refused");
        assert_eq!(ans.diagnostics.len(), 1);
        assert_eq!(ans.diagnostics[0].code, Code::MalformedResult);

        // Direct Commands::resume also refuses pointer/wheel schema.
        let direct = rig.commands.resume(
            &Resume { surface_key: rig.surface.clone(), command: CommandId::new(bad_cmd), source: nid("go"), items: vec![] },
            &tree,
            &rig.drafts,
            at(20),
            &mut rig.ids,
            &mut rig.state,
            &mut rig.ledger,
        );
        assert_eq!(direct.iter().map(|d| d.code).collect::<Vec<_>>(), vec![Code::ActivationRefused]);
        assert!(rig.commands.take_outbound().is_empty());
    }
}

#[test]
fn forget_clears_pending_streams_ready_streams_and_queued_cancels() {
    let mut rig = Rig::new(Port::default(), &default_surface(1));
    let tree = rig.binder.tree(&rig.surface).unwrap().clone();
    let canvas = nid("canvas");
    let rect = Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 };
    let rendered = rendered_with(vec![(canvas.clone(), rect)]);

    // Create in-flight + pending Move, ready Wheel, and a QueuedCancel.
    rig.commands.activate_pointer_move(&canvas, &CommandId::new("ptr"), (10.0, 10.0), rect, PointerButton::Primary, KeyModifiers::NONE, &tree, &rig.drafts, at(0), &mut rig.ids, &mut rig.state, &mut rig.ledger);
    let _m1 = rig.commands.take_outbound().pop().unwrap();
    rig.commands.activate_pointer_move(&canvas, &CommandId::new("ptr"), (20.0, 20.0), rect, PointerButton::Primary, KeyModifiers::NONE, &tree, &rig.drafts, at(5), &mut rig.ids, &mut rig.state, &mut rig.ledger);

    rig.commands.activate_wheel(&canvas, &CommandId::new("whl"), (10.0, 10.0), rect, 0.0, -1.0, WheelUnit::Units, KeyModifiers::NONE, &tree, &rig.drafts, at(6), &mut rig.ids, &mut rig.state, &mut rig.ledger);
    let w1 = rig.commands.take_outbound().pop().unwrap();
    rig.commands.activate_wheel(&canvas, &CommandId::new("whl"), (10.0, 10.0), rect, 0.0, -2.0, WheelUnit::Units, KeyModifiers::NONE, &tree, &rig.drafts, at(7), &mut rig.ids, &mut rig.state, &mut rig.ledger);
    rig.complete(&w1, 1, at(8));

    let cancel_payload = PointerEventPayload::new(PointerPhase::Cancel, PointerButton::Primary, 0.0, 0.0, 0.0, 0.0, 100.0, 100.0, KeyModifiers::NONE, 0.0, 0.0, false, None).unwrap();
    rig.commands.queue_cancel(QueuedCancel {
        surface_key: rig.surface.clone(),
        surface_version: ver(1),
        laid_node: canvas.clone(),
        declared_source: canvas.clone(),
        items: vec![],
        command_id: CommandId::new("ptr"),
        payload: cancel_payload,
    });

    rig.commands.forget(&rig.surface, &mut rig.state, &mut rig.ledger);
    assert!(rig.commands.pending_streams.is_empty());
    assert!(rig.commands.ready_streams.is_empty());
    assert!(rig.commands.queued_cancels.is_empty());

    rig.flush(&rendered, at(20), |_, _| true);
    assert!(rig.commands.take_outbound().is_empty());
}

#[test]
fn activate_shortcut_uses_root_source_empty_items_and_respects_confirm() {
    let mut rig = Rig::new(Port::default(), &default_surface(1));
    let tree = rig.binder.tree(&rig.surface).unwrap().clone();

    // Immediate shortcut without confirm.
    let said = rig.commands.activate_shortcut(
        &CommandId::new("go"),
        &tree,
        &rig.drafts,
        at(0),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    assert!(said.is_empty());
    let out = rig.commands.take_outbound();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].source, nid("root"));
    assert!(out[0].items.is_empty());
    assert!(!rig.commands.busy(&rig.surface, &nid("root")));

    // Confirming shortcut parks in confirming, blocks a second shortcut, and mints on confirm(true).
    let said = rig.commands.activate_shortcut(
        &CommandId::new("ask"),
        &tree,
        &rig.drafts,
        at(10),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    assert!(said.is_empty());
    assert!(rig.commands.confirming().is_some());
    assert!(rig.commands.take_outbound().is_empty());

    let blocked = rig.commands.activate_shortcut(
        &CommandId::new("go"),
        &tree,
        &rig.drafts,
        at(15),
        &mut rig.ids,
        &mut rig.state,
        &mut rig.ledger,
    );
    assert_eq!(blocked.iter().map(|d| d.code).collect::<Vec<_>>(), vec![Code::ActivationBlocked]);

    rig.commands.confirm(true, at(20), &mut rig.ids, &mut rig.state, &mut rig.ledger);
    let confirmed = rig.commands.take_outbound();
    assert_eq!(confirmed.len(), 1);
    assert_eq!(confirmed[0].command, CommandId::new("ask"));
    assert_eq!(confirmed[0].source, nid("root"));
}

#[test]
fn flush_pending_drops_stale_stream_when_node_removed_or_command_rebound() {
    let mut rig = Rig::new(Port::default(), &default_surface(1));
    let tree = rig.binder.tree(&rig.surface).unwrap().clone();
    let canvas = nid("canvas");
    let rect = Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 };
    let rendered = rendered_with(vec![(canvas.clone(), rect)]);

    rig.commands.activate_pointer_move(&canvas, &CommandId::new("ptr"), (10.0, 10.0), rect, PointerButton::Primary, KeyModifiers::NONE, &tree, &rig.drafts, at(0), &mut rig.ids, &mut rig.state, &mut rig.ledger);
    let m1 = rig.commands.take_outbound().pop().unwrap();
    rig.commands.activate_pointer_move(&canvas, &CommandId::new("ptr"), (40.0, 40.0), rect, PointerButton::Primary, KeyModifiers::NONE, &tree, &rig.drafts, at(5), &mut rig.ids, &mut rig.state, &mut rig.ledger);
    rig.complete(&m1, 1, at(10));

    // Republish v2 where `canvas` binds a different pointer command (`ptr2`).
    let doc_v2 = surface_doc(
        2,
        boxed("root", vec![canvas_box("canvas", Some("ptr2"), None, vec![])]),
        vec![ptr_decl("ptr"), ptr_decl("ptr2")],
    );
    rig.rebind(&doc_v2);
    rig.flush(&rendered, at(15), |_, _| true);
    assert!(rig.commands.take_outbound().is_empty(), "command mismatch must drop pending move");
}
