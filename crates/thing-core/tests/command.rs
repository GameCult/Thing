//! Commands: one activation mints one invocation, results are judged by core alone, and every
//! transition of the lifecycle is a row here. Time is a parameter and ordering is forced: a test
//! that depends on two results arriving in one drain queues both before the drain.

use thing_contract::*;
use thing_core::bind::{Binder, Instance};
use thing_core::command::{Activation, ActivationKind, Answered, Commands, HostEffect, Mark, Resume};
use thing_core::diagnostic::{Code, Diagnostic};
use thing_core::input::Drafts;
use thing_core::port::{Address, Change, Entry, IdSource, Interest, Ledger, Prefix, Record, Refusal, StatePort};
use thing_core::resolve::{Limits, resolve};
use thing_core::time::Timestamp;
use thing_core::{Config, Core, FrameInput, Ports};
use thing_testkit::build::*;
use thing_testkit::fixture::Fixture;
use thing_testkit::ids::{ScriptedIds, SeqIds};
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;
use thing_testkit::state::{self, Item, Settings};
use thing_testkit::store::{PINNED_CLOCK, PINNED_NOW};

const PROVIDER: &str = "provider.cmd";
const FEED: &str = "provider.feed";

fn at(ms: i64) -> Timestamp {
    Timestamp(PINNED_NOW.0 + ms)
}

// ----- surfaces -----

fn decl(id: &str, captures: &[&str], confirm: Option<&str>) -> CommandDecl {
    CommandDecl {
        id: CommandId::new(id),
        payload_schema: SchemaId::new(format!("gamecult.thing.test.{id}.v1")),
        captures: captures.iter().map(|node| nid(node)).collect(),
        confirm: confirm.map(Into::into),
    }
}

fn button(id: &str, cmd: &str) -> Node {
    Node::Button(ButtonNode { common: common(id), content: vec![], on_activate: command(cmd), enabled: lit_bool(true), active: None })
}

fn toggle(id: &str, cmd: &str, checked: BoolSource) -> Node {
    Node::Toggle(ToggleNode { common: common(id), checked, on_change: command(cmd) })
}

fn input(id: &str, kind: InputKind, initial: &str, cmd: &str) -> Node {
    Node::TextInput(TextInputNode {
        common: common(id),
        multiline: false,
        input_kind: kind,
        placeholder: lit_text(""),
        initial: lit_text(initial),
        submit: command(cmd),
    })
}

fn surface(provider: &str, root: Node, commands: Vec<CommandDecl>) -> SurfaceDocument {
    SurfaceDocument { provider_id: ProviderId::new(provider), label: seg("main"), version: ver(1), title: "t".into(), root, commands, shortcuts: vec![] }
}

fn go_surface() -> SurfaceDocument {
    surface(
        PROVIDER,
        boxed("root", vec![input("name", InputKind::Text, "", "go"), button("go", "go"), button("other", "go"), button("after", "after")]),
        vec![decl("go", &["name"], None), decl("after", &[], None)],
    )
}

/// A Repeat of the feed's items; each row has a note and a button whose command captures the row's
/// note and the one global toggle outside the Repeat.
fn rows_surface() -> SurfaceDocument {
    let row = Node::Box(BoxNode {
        common: common("row"),
        style: style(),
        paint: plain_paint(),
        role: Role::ListItem,
        children: vec![input("note", InputKind::Text, "n", "save-row"), button("save", "save-row")],
        on_pointer: None,
        on_wheel: None,
    });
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
    surface(
        PROVIDER,
        boxed("root", vec![toggle("global", "save-row", lit_bool(true)), rows]),
        vec![decl("save-row", &["note", "global"], None), decl("after", &["note"], None)],
    )
}

fn rows_state() -> MemState {
    let mut state = MemState::new();
    for n in 1..=3 {
        let id = format!("item-{n:04}");
        state.put_state(&ProviderId::new(FEED), &id, &Item { id: id.clone(), title: id.clone() });
    }
    state
}

fn row(item: &str, node: &str) -> NodeId {
    NodeId::new(format!("{}{node}", Instance::scope_prefix("rows", item, false)))
}

// ----- the rig: the stages composed by hand, as Core::frame composes them -----

struct Rig {
    state: MemState,
    ledger: Ledger,
    binder: Binder,
    commands: Commands,
    drafts: Drafts,
    ids: SeqIds,
    surface: String,
    provider: ProviderId,
}

impl Rig {
    fn new(mut state: MemState, document: &SurfaceDocument) -> Self {
        state.put(&document.provider_id, document);
        let tree = resolve(document, &state, &Limits::default()).tree.expect("resolves");
        let mut ledger = Ledger::new();
        let mut binder = Binder::new(Limits::default());
        binder.bind(tree, &mut state, &mut ledger);
        Self {
            state,
            ledger,
            binder,
            commands: Commands::new("renderer.web", 15_000, 500),
            drafts: Drafts::new(),
            ids: SeqIds::new(),
            surface: document.record_key(),
            provider: document.provider_id.clone(),
        }
    }

    fn act(&mut self, node: &NodeId, kind: ActivationKind, now: Timestamp, ids: &mut dyn IdSource) -> Vec<Diagnostic> {
        let tree = self.binder.tree(&self.surface).expect("bound");
        let act = Activation { node: node.clone(), kind };
        self.commands.activate(act, tree, &mut self.drafts, now, ids, &mut self.state, &mut self.ledger)
    }

    fn press(&mut self, node: &str, now: Timestamp, ids: &mut dyn IdSource) -> Vec<Diagnostic> {
        self.act(&nid(node), ActivationKind::Press, now, ids)
    }

    fn mint(&mut self, node: &str, now: Timestamp) -> CommandInvocation {
        let mut ids = std::mem::take(&mut self.ids);
        self.press(node, now, &mut ids);
        self.ids = ids;
        self.commands.take_outbound().pop().expect("minted")
    }

    fn set_draft(&mut self, node: &NodeId, value: InputValue) {
        self.drafts.set(&self.surface, node, value);
    }

    fn draft(&self, node: &NodeId) -> Option<InputValue> {
        self.drafts.get(&self.surface, node).cloned()
    }

    /// Put the result in the port and drain it: it arrives only if core holds the interest.
    fn feed(&mut self, result: &CommandResult, now: Timestamp) -> Answered {
        self.state.put(&self.provider, result);
        self.drain(now)
    }

    fn drain(&mut self, now: Timestamp) -> Answered {
        let mut answered = Answered::default();
        for change in self.state.drain() {
            let one = self.apply(&change, now);
            answered.effects.extend(one.effects);
            answered.diagnostics.extend(one.diagnostics);
        }
        answered
    }

    fn apply(&mut self, change: &Change, now: Timestamp) -> Answered {
        let binder = &self.binder;
        self.commands.apply(change, now, &|key| binder.tree(key), &mut self.drafts, &mut self.state, &mut self.ledger)
    }

    fn feed_direct(&mut self, result: &CommandResult, now: Timestamp) -> Answered {
        let address = self.result_address(&result.record_key());
        let change = Change::Upsert(Entry { address, record: Record::Result(result.clone()) });
        self.apply(&change, now)
    }

    fn result_address(&self, key: &str) -> Address {
        Address { provider: self.provider.clone(), schema: SchemaId::new(CommandResult::SCHEMA_NAME), key: RecordKey::new(key) }
    }

    fn tick(&mut self, now: Timestamp) -> Vec<Diagnostic> {
        self.commands.tick(now, &mut self.state, &mut self.ledger)
    }

    fn readers(&self, invocation: &CommandInvocation) -> usize {
        let prefix = CommandResult::pending(invocation, seq(1), "").record_key();
        let prefix = prefix[..prefix.len() - 1].to_string();
        let interest = Interest::Prefix(Prefix {
            provider: self.provider.clone(),
            schema: SchemaId::new(CommandResult::SCHEMA_NAME),
            key_prefix: prefix,
        });
        self.ledger.readers(&interest)
    }

    fn state_of(&self, node: &str) -> thing_core::command::NodeState {
        self.commands.view(&self.surface).get(&nid(node))
    }
}

fn codes(diagnostics: &[Diagnostic]) -> Vec<Code> {
    diagnostics.iter().map(|diagnostic| diagnostic.code).collect()
}

fn text_value(value: &str) -> InputValue {
    InputValue::Text(TextValue { value: value.into() })
}

fn completed(invocation: &CommandInvocation, n: i32, clear: bool, effect: Option<Effect>) -> CommandResult {
    CommandResult::completed(invocation, seq(n), None, clear, effect)
}

/// A source of one fixed run of bytes.
struct Bytes([u8; 16]);

impl IdSource for Bytes {
    fn fill(&mut self, bytes: &mut [u8; 16]) {
        *bytes = self.0;
    }
}

// ----- ids and time -----

#[test]
fn a_minted_id_is_v4_shaped_for_any_bytes() {
    for bytes in [[0u8; 16], [0xff; 16], std::array::from_fn(|i| i as u8), std::array::from_fn(|i| (i * 37 + 11) as u8)] {
        let mut rig = Rig::new(MemState::new(), &go_surface());
        rig.press("go", PINNED_NOW, &mut Bytes(bytes));
        let id = rig.commands.take_outbound().pop().unwrap().invocation_id;
        let chars: Vec<char> = id.chars().collect();
        assert_eq!(chars.len(), 36, "{id}");
        for dash in [8, 13, 18, 23] {
            assert_eq!(chars[dash], '-', "{id}");
        }
        assert_eq!(chars[14], '4', "{id}");
        assert!(matches!(chars[19], '8' | '9' | 'a' | 'b'), "{id}");
        assert!(chars.iter().enumerate().all(|(i, c)| [8, 13, 18, 23].contains(&i) || (c.is_ascii_hexdigit() && !c.is_ascii_uppercase())), "{id}");
        assert!(!id.contains('.'));
    }
}

#[test]
fn rfc3339_formats_whole_seconds_in_utc() {
    assert_eq!(PINNED_NOW.rfc3339(), PINNED_CLOCK);
    assert_eq!(Timestamp(0).rfc3339(), "1970-01-01T00:00:00Z");
    // A leap day, a century that is not a leap year, a leap century.
    assert_eq!(Timestamp(1_709_210_096_000).rfc3339(), "2024-02-29T12:34:56Z");
    assert_eq!(Timestamp(951_782_400_000).rfc3339(), "2000-02-29T00:00:00Z");
    assert_eq!(Timestamp(4_107_542_400_000).rfc3339(), "2100-03-01T00:00:00Z");
    // Before 1970 the second is floored, never rounded toward zero.
    assert_eq!(Timestamp(-1000).rfc3339(), "1969-12-31T23:59:59Z");
    assert_eq!(Timestamp(-1).rfc3339(), "1969-12-31T23:59:59Z");
    assert_eq!(Timestamp(999).rfc3339(), "1970-01-01T00:00:00Z");
    assert_eq!(Timestamp(-62_135_596_800_000).rfc3339(), "0001-01-01T00:00:00Z");
}

// ----- drafts -----

#[test]
fn drafts_are_per_surface_and_clear_or_retain_exactly_what_is_named() {
    let mut drafts = Drafts::new();
    for node in ["a", "b", "c"] {
        drafts.set("s1", &nid(node), text_value(node));
    }
    drafts.set("s2", &nid("a"), text_value("other"));
    drafts.clear_held("s1", &[(nid("a"), text_value("a")), (nid("missing"), text_value("x"))]);
    // A draft edited since it was held is newer: it stays.
    drafts.clear_held("s1", &[(nid("b"), text_value("older"))]);
    assert_eq!(drafts.get("s1", &nid("a")), None);
    assert_eq!(drafts.get("s1", &nid("b")), Some(&text_value("b")));
    assert_eq!(drafts.get("s2", &nid("a")), Some(&text_value("other")));
    drafts.retain("s1", &[nid("c")].into_iter().collect());
    assert_eq!(drafts.get("s1", &nid("b")), None);
    assert_eq!(drafts.get("s1", &nid("c")), Some(&text_value("c")));
    assert_eq!(drafts.get("s2", &nid("a")), Some(&text_value("other")));
    assert_eq!(drafts.len(), 2);
}

// ----- smokes: the fixtures' invocations are the expected output -----

#[test]
fn f02_login_mints_the_fixture_invocation_and_runs_its_effect() {
    let set = Fixture::F02LoginEffect.load();
    let login = set.surfaces[0].clone();
    let expected = set.invocations[0].clone();
    let mut rig = Rig::new(MemState::from_fixture(Fixture::F02LoginEffect), &login);
    rig.set_draft(&nid("username"), text_value("ada"));
    let mut ids = ScriptedIds::new([expected.invocation_id.as_str()]);

    assert!(rig.press("sign-in-button", PINNED_NOW, &mut ids).is_empty());
    let minted = rig.commands.take_outbound();
    assert_eq!(minted, vec![expected.clone()]);
    assert_eq!(minted[0].payload.bytes, vec![0x90]);
    assert_eq!(rig.readers(&expected), 1);
    assert!(rig.state_of("sign-in-button").busy);

    // A second press while the first is waiting mints nothing and draws no id.
    let mut spare = ScriptedIds::new(["00000000-0000-4000-8000-000000000000"]);
    rig.press("sign-in-button", at(1), &mut spare);
    assert!(rig.commands.take_outbound().is_empty());
    assert_eq!(spare.remaining(), 1);

    let answered = rig.feed(&set.results[0], at(10_000));
    assert!(answered.diagnostics.is_empty() && answered.effects.is_empty());
    let state = rig.state_of("sign-in-button");
    assert!(state.busy);
    assert_eq!(state.pending.as_deref(), Some("waiting for the identity provider"));
    // The heartbeat renewed the deadline from the time of the Pending, not of the mint.
    assert_eq!(rig.commands.next_deadline(), Some(at(25_000)));

    let answered = rig.feed(&set.results[1], at(11_000));
    assert!(answered.diagnostics.is_empty());
    assert_eq!(
        answered.effects,
        vec![HostEffect::OpenExternal {
            url: "https://login.example.test/authorize".into(),
            resume: Resume {
                surface_key: login.record_key(),
                command: CommandId::new("login-resume"),
                source: nid("sign-in-button"),
                items: vec![],
            },
        }]
    );
    assert_eq!(rig.readers(&expected), 0);
    assert!(!rig.state_of("sign-in-button").busy);
    assert_eq!(rig.commands.next_deadline(), None);
}

fn settings_state(enabled: bool) -> MemState {
    let mut state = MemState::new();
    state.put_state(&ProviderId::new("provider.settings"), "current", &Settings { enabled, volume: 0.75, theme: "dark".into() });
    state
}

#[test]
fn f04_form_captures_in_declared_order_and_clears_exactly_those_drafts() {
    let set = Fixture::F04Form.load();
    let form = set.surfaces[0].clone();
    let expected = set.invocations[0].clone();
    let mut rig = Rig::new(settings_state(false), &form);
    // Drafts held at the press are what the press captures, and what the result clears.
    for (node, value) in [
        ("volume", InputValue::Number(NumberValue { value: 0.75 })),
        ("theme", InputValue::Choice(ChoiceValue { value: "dark".into() })),
        ("port", text_value("8080")),
    ] {
        rig.set_draft(&nid(node), value);
    }
    let mut ids = ScriptedIds::new([expected.invocation_id.as_str()]);

    rig.act(&nid("enabled"), ActivationKind::Change(InputValue::Bool(BoolValue { value: true })), PINNED_NOW, &mut ids);
    assert_eq!(rig.commands.take_outbound(), vec![expected.clone()]);
    // The change was written to Drafts before the command fired.
    assert_eq!(rig.draft(&nid("enabled")), Some(InputValue::Bool(BoolValue { value: true })));
    rig.set_draft(&nid("root"), text_value("not captured"));

    rig.feed(&set.results[0], at(1));
    for node in ["enabled", "volume", "theme", "port"] {
        assert_eq!(rig.draft(&nid(node)), None, "{node}");
    }
    assert_eq!(rig.draft(&nid("root")), Some(text_value("not captured")));
}

#[test]
fn clear_drafts_false_clears_none() {
    let set = Fixture::F04Form.load();
    let mut rig = Rig::new(settings_state(false), &set.surfaces[0]);
    let invocation = rig.mint_change_enabled();
    rig.set_draft(&nid("volume"), InputValue::Number(NumberValue { value: 0.5 }));
    rig.feed(&completed(&invocation, 1, false, None), at(1));
    assert!(rig.draft(&nid("enabled")).is_some() && rig.draft(&nid("volume")).is_some());
}

impl Rig {
    fn mint_change_enabled(&mut self) -> CommandInvocation {
        self.act(&nid("enabled"), ActivationKind::Change(InputValue::Bool(BoolValue { value: true })), PINNED_NOW, &mut SeqIds::new());
        self.commands.take_outbound().pop().expect("minted")
    }
}

// ----- gates -----

#[test]
fn nothing_mints_for_a_mismatch_a_disabled_button_or_a_double_press() {
    let mut disabled = go_surface();
    let Node::Box(root) = &mut disabled.root else { unreachable!() };
    root.children.push(Node::Button(ButtonNode { common: common("off"), content: vec![], on_activate: command("go"), enabled: lit_bool(false), active: None }));
    root.children.push(toggle("flag", "go", lit_bool(false)));
    let mut rig = Rig::new(MemState::new(), &disabled);
    let mut ids = SeqIds::new();

    rig.press("off", PINNED_NOW, &mut ids);
    // A kind the node does not take, a value of the wrong kind, an unknown node: caller bugs that mint
    // nothing and write no draft.
    rig.act(&nid("go"), ActivationKind::Submit, PINNED_NOW, &mut ids);
    rig.act(&nid("flag"), ActivationKind::Press, PINNED_NOW, &mut ids);
    rig.act(&nid("flag"), ActivationKind::Change(text_value("x")), PINNED_NOW, &mut ids);
    rig.press("no-such-node", PINNED_NOW, &mut ids);
    assert!(rig.commands.take_outbound().is_empty());
    assert_eq!(rig.draft(&nid("flag")), None);

    // One press mints; the same button is busy; a different button of the same command is not.
    rig.press("go", PINNED_NOW, &mut ids);
    rig.press("go", at(5), &mut ids);
    assert_eq!(rig.commands.take_outbound().len(), 1);
    rig.press("other", at(6), &mut ids);
    assert_eq!(rig.commands.take_outbound().len(), 1);
}

#[test]
fn a_button_is_free_again_once_its_invocation_is_terminal() {
    let mut rig = Rig::new(MemState::new(), &go_surface());
    let first = rig.mint("go", PINNED_NOW);
    assert!(rig.state_of("go").busy);
    rig.feed(&CommandResult::failed(&first, seq(1), "no"), at(1));
    assert!(!rig.state_of("go").busy);
    assert_eq!(rig.state_of("go").mark, Some(Mark::Failed { reason: "no".into() }));
    // Minting again clears the mark.
    let mut ids = ScriptedIds::new(["11111111-1111-4111-8111-111111111111"]);
    rig.press("go", at(2), &mut ids);
    assert_eq!(rig.commands.take_outbound().len(), 1);
    assert_eq!(rig.state_of("go").mark, None);
}

// ----- confirm -----

#[test]
fn confirm_holds_the_activation_time_captures_and_a_reject_draws_no_id() {
    let mut document = go_surface();
    document.commands[0] = decl("go", &["name"], Some("Send it?"));
    let mut rig = Rig::new(MemState::new(), &document);
    let mut ids = ScriptedIds::new(["22222222-2222-4222-8222-222222222222"]);
    rig.set_draft(&nid("name"), text_value("first"));

    rig.press("go", PINNED_NOW, &mut ids);
    assert!(rig.commands.take_outbound().is_empty());
    let confirming = rig.commands.confirming().expect("waiting").clone();
    assert_eq!(confirming.text, "Send it?");
    assert_eq!(confirming.node, nid("go"));
    assert_eq!(confirming.captured()[0].value, text_value("first"));

    // The draft moves on and a second activation arrives: neither changes what is confirmed or mints.
    rig.set_draft(&nid("name"), text_value("second"));
    rig.press("other", at(1), &mut ids);
    assert_eq!(rig.commands.confirming(), Some(&confirming));

    rig.commands.confirm(false, at(2), &mut ids, &mut rig.state, &mut rig.ledger);
    assert!(rig.commands.confirming().is_none() && rig.commands.take_outbound().is_empty());
    assert_eq!(ids.remaining(), 1);

    rig.press("go", at(3), &mut ids);
    rig.set_draft(&nid("name"), text_value("third"));
    rig.commands.confirm(true, at(4), &mut ids, &mut rig.state, &mut rig.ledger);
    let minted = rig.commands.take_outbound();
    assert_eq!(minted.len(), 1);
    assert_eq!(minted[0].captured[0].value, text_value("second"));
    assert_eq!(minted[0].issued_at, at(4).rfc3339());
    assert_eq!(ids.remaining(), 0);
    // With nothing waiting, confirming again does nothing.
    rig.commands.confirm(true, at(5), &mut ids, &mut rig.state, &mut rig.ledger);
    assert!(rig.commands.take_outbound().is_empty());
}

#[test]
fn f01_restart_waits_for_confirmation() {
    let set = Fixture::F01SwarmDashboard.load();
    let mut state = MemState::from_fixture(Fixture::F01SwarmDashboard);
    state::script(Fixture::F01SwarmDashboard, &mut state);
    let mut rig = Rig::new(state, &set.surfaces[0]);
    rig.press("restart", PINNED_NOW, &mut SeqIds::new());
    assert!(rig.commands.take_outbound().is_empty());
    assert_eq!(rig.commands.confirming().unwrap().text, "Restart the swarm?");
}

// ----- the lifecycle table -----

#[test]
fn a_result_after_terminal_is_a_diagnostic_and_changes_nothing() {
    let mut rig = Rig::new(MemState::new(), &go_surface());
    let invocation = rig.mint("go", PINNED_NOW);
    // Both results are queued before either is delivered: the second arrives after the first was
    // terminal, whatever order the host's frames fall in.
    rig.state.put(&rig.provider.clone(), &completed(&invocation, 1, false, None));
    rig.state.put(&rig.provider.clone(), &CommandResult::pending(&invocation, seq(2), "late"));
    let answered = rig.drain(at(1));
    assert_eq!(codes(&answered.diagnostics), vec![Code::ResultAfterTerminal]);
    assert!(!rig.state_of("go").busy);
    assert_eq!(rig.state_of("go").pending, None);
    assert_eq!(rig.readers(&invocation), 0);

    // Failed then Completed likewise.
    let second = rig.mint("other", at(2));
    rig.state.put(&rig.provider.clone(), &CommandResult::failed(&second, seq(1), "x"));
    rig.state.put(&rig.provider.clone(), &completed(&second, 2, true, None));
    assert_eq!(codes(&rig.drain(at(3)).diagnostics), vec![Code::ResultAfterTerminal]);
    assert_eq!(rig.state_of("other").mark, Some(Mark::Failed { reason: "x".into() }));
}

#[test]
fn a_regressed_seq_is_ignored_silently() {
    let mut rig = Rig::new(MemState::new(), &go_surface());
    let invocation = rig.mint("go", PINNED_NOW);
    rig.feed(&CommandResult::pending(&invocation, seq(2), "newer"), at(1));
    let answered = rig.feed(&CommandResult::pending(&invocation, seq(1), "older"), at(5_000));
    assert_eq!(answered, Answered::default());
    assert_eq!(rig.state_of("go").pending.as_deref(), Some("newer"));
    // Not renewed by the stale one.
    assert_eq!(rig.commands.next_deadline(), Some(at(15_001)));
    // The same seq again is a re-delivery.
    assert_eq!(rig.feed_direct(&CommandResult::pending(&invocation, seq(2), "newer"), at(6_000)), Answered::default());
}

#[test]
fn a_result_that_is_not_what_its_key_says_is_malformed() {
    let cases: Vec<(&str, Box<dyn Fn(&mut Rig, &CommandInvocation) -> Change>)> = vec![
        // A body naming another invocation at this invocation's key.
        ("another invocation's body", Box::new(|rig, mine| {
            let theirs = CommandResult::pending(&stranger(), seq(1), "x");
            Change::Upsert(Entry { address: rig.result_address(&CommandResult::pending(mine, seq(1), "").record_key()), record: Record::Result(theirs) })
        })),
        // A seq that is not the key's.
        ("another seq", Box::new(|rig, mine| {
            let body = CommandResult::pending(mine, seq(1), "x");
            Change::Upsert(Entry { address: rig.result_address(&CommandResult::pending(mine, seq(2), "").record_key()), record: Record::Result(body) })
        })),
        ("a record that is not a result", Box::new(|rig, mine| {
            let address = rig.result_address(&CommandResult::pending(mine, seq(1), "").record_key());
            Change::Upsert(Entry { address, record: Record::Surface(go_surface()) })
        })),
        ("refused at decode", Box::new(|rig, mine| {
            let address = rig.result_address(&CommandResult::pending(mine, seq(1), "").record_key());
            Change::Refused(Refusal { kind: SchemaId::new(CommandResult::SCHEMA_NAME), address, detail: "extra field".into() })
        })),
    ];
    for (name, make) in cases {
        let mut rig = Rig::new(MemState::new(), &go_surface());
        let invocation = rig.mint("go", PINNED_NOW);
        let change = make(&mut rig, &invocation);
        let answered = rig.apply(&change, at(1));
        assert_eq!(codes(&answered.diagnostics), vec![Code::MalformedResult], "{name}");
        assert_eq!(answered.effects, vec![], "{name}");
        assert_eq!(rig.state_of("go").mark, Some(Mark::Malformed), "{name}");
        assert!(!rig.state_of("go").busy, "{name}");
        assert_eq!(rig.readers(&invocation), 0, "{name}");
        // Malformed is final.
        let late = rig.feed_direct(&completed(&invocation, 3, false, None), at(2));
        assert_eq!(codes(&late.diagnostics), vec![Code::ResultAfterTerminal], "{name}");
    }
}

#[test]
fn a_delete_is_ignored_and_an_unknown_invocation_is_logged() {
    let mut rig = Rig::new(MemState::new(), &go_surface());
    let invocation = rig.mint("go", PINNED_NOW);
    let address = rig.result_address(&CommandResult::pending(&invocation, seq(1), "").record_key());
    assert_eq!(rig.apply(&Change::Delete(address), at(1)), Answered::default());
    assert!(rig.state_of("go").busy);

    let mut stranger = invocation.clone();
    stranger.invocation_id = "44444444-4444-4444-8444-444444444444".into();
    let answered = rig.feed_direct(&CommandResult::pending(&stranger, seq(1), "x"), at(2));
    assert_eq!(codes(&answered.diagnostics), vec![Code::UnknownInvocation]);
    assert!(rig.state_of("go").busy);
    // An address that is not a command result is not this module's.
    let elsewhere = Address { provider: rig.provider.clone(), schema: SchemaId::new(SurfaceDocument::SCHEMA_NAME), key: RecordKey::new("x") };
    assert_eq!(rig.apply(&Change::Delete(elsewhere), at(3)), Answered::default());
}

// ----- timeouts -----

#[test]
fn an_invocation_times_out_at_exactly_issued_plus_the_timeout() {
    let mut rig = Rig::new(MemState::new(), &go_surface());
    let invocation = rig.mint("go", PINNED_NOW);
    assert_eq!(rig.commands.next_deadline(), Some(at(15_000)));
    assert!(rig.tick(at(14_999)).is_empty());
    assert!(rig.state_of("go").busy);
    let fired = rig.tick(at(15_000));
    assert_eq!(codes(&fired), vec![Code::InvocationTimedOut]);
    assert_eq!(fired[0].node, Some(nid("go")));
    assert_eq!(rig.state_of("go").mark, Some(Mark::TimedOut));
    assert!(!rig.state_of("go").busy);
    assert_eq!(rig.readers(&invocation), 0);
    assert_eq!(rig.commands.next_deadline(), None);
    // A result after the timeout is judged, not taken.
    let late = rig.feed_direct(&completed(&invocation, 1, false, None), at(16_000));
    assert_eq!(codes(&late.diagnostics), vec![Code::ResultAfterTerminal]);
    assert_eq!(rig.state_of("go").mark, Some(Mark::TimedOut));
    assert!(rig.tick(at(99_000)).is_empty());
}

#[test]
fn a_pending_result_renews_the_deadline_and_the_earliest_deadline_wins() {
    let mut rig = Rig::new(MemState::new(), &go_surface());
    let first = rig.mint("go", PINNED_NOW);
    let _second = rig.mint("other", at(5_000));
    assert_eq!(rig.commands.next_deadline(), Some(at(15_000)));
    rig.feed(&CommandResult::pending(&first, seq(1), "working"), at(10_000));
    // The first moved to +25 000; the second, at +20 000, is now the earliest.
    assert_eq!(rig.commands.next_deadline(), Some(at(20_000)));
    assert!(rig.tick(at(19_999)).is_empty());
    let fired = rig.tick(at(20_000));
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].node, Some(nid("other")));
    assert!(rig.state_of("go").busy);
    assert_eq!(rig.commands.next_deadline(), Some(at(25_000)));
    // A clock that went backward fires nothing early.
    assert!(rig.tick(at(1)).is_empty());
}

// ----- effects -----

fn effect_outcome(effect: Effect) -> (Rig, CommandInvocation, Answered) {
    let mut rig = Rig::new(MemState::new(), &go_surface());
    rig.set_draft(&nid("name"), text_value("keep me"));
    let invocation = rig.mint("go", PINNED_NOW);
    let answered = rig.feed(&completed(&invocation, 1, true, Some(effect)), at(1));
    (rig, invocation, answered)
}

fn open_external(url: &str, resume: CommandRef) -> Effect {
    Effect::OpenExternal(OpenExternalEffect { url: url.into(), resume })
}

#[test]
fn an_effect_core_will_not_run_makes_the_result_malformed_and_clears_nothing() {
    let refused = [
        open_external("javascript:alert(1)", command("after")),
        open_external("data:text/html,x", command("after")),
        open_external("/relative/path", command("after")),
        open_external("file:///etc/passwd", command("after")),
        open_external("https://", command("after")),
        open_external("https://ok.test/\nx", command("after")),
        open_external("https://ok.test/a b", command("after")),
        open_external("https://ok.test/\u{7f}", command("after")),
        open_external("https://ok.test/", CommandRef::Param(param("p"))),
        open_external("https://ok.test/", command("undeclared")),
        Effect::OpenSurface(OpenSurfaceEffect { key: "thing:asset_catalog:x.y".into() }),
        Effect::OpenSurface(OpenSurfaceEffect { key: "javascript:1".into() }),
    ];
    for effect in refused {
        let (rig, invocation, answered) = effect_outcome(effect.clone());
        assert_eq!(codes(&answered.diagnostics), vec![Code::MalformedResult], "{effect:?}");
        assert_eq!(answered.effects, vec![], "{effect:?}");
        assert_eq!(rig.draft(&nid("name")), Some(text_value("keep me")), "{effect:?}");
        assert_eq!(rig.state_of("go").mark, Some(Mark::Malformed), "{effect:?}");
        assert_eq!(rig.readers(&invocation), 0);
    }
}

#[test]
fn a_valid_effect_is_emitted_once_with_the_invocations_source_and_items() {
    let (rig, _, answered) = effect_outcome(open_external("HTTPS://Example.test/a?b=c", command("after")));
    assert!(answered.diagnostics.is_empty());
    assert_eq!(answered.effects.len(), 1);
    let HostEffect::OpenExternal { url, resume } = &answered.effects[0] else { panic!("{:?}", answered.effects) };
    assert_eq!(url, "HTTPS://Example.test/a?b=c");
    assert_eq!((resume.command.as_str(), resume.source.as_str(), resume.items.len()), ("after", "go", 0));
    // clear_drafts cleared the captured draft.
    assert_eq!(rig.draft(&nid("name")), None);

    let (_, _, answered) = effect_outcome(Effect::OpenSurface(OpenSurfaceEffect { key: "thing:surface:provider.x.main".into() }));
    assert_eq!(answered.effects, vec![HostEffect::OpenSurface { key: "thing:surface:provider.x.main".into() }]);
}

#[test]
fn a_resume_mints_the_declared_command_for_the_same_row_and_only_when_declared() {
    let mut rig = Rig::new(rows_state(), &rows_surface());
    rig.set_draft(&row("item-0002", "note"), text_value("two"));
    rig.set_draft(&row("item-0001", "note"), text_value("one"));
    let mut ids = SeqIds::new();
    let resume = Resume {
        surface_key: rig.surface.clone(),
        command: CommandId::new("after"),
        source: nid("save"),
        items: vec!["item-0002".into()],
    };
    let tree = rig.binder.tree(&rig.surface.clone()).unwrap();
    let diagnostics = rig.commands.resume(&resume, tree, &rig.drafts, PINNED_NOW, &mut ids, &mut rig.state, &mut rig.ledger);
    assert!(diagnostics.is_empty());
    let minted = rig.commands.take_outbound();
    assert_eq!(minted.len(), 1);
    assert_eq!((minted[0].source.as_str(), minted[0].items.clone()), ("save", vec!["item-0002".to_string()]));
    assert_eq!(minted[0].captured[0].value, text_value("two"));
    // No issuing node, so nothing is busy.
    assert!(!rig.state_of(row("item-0002", "save").as_str()).busy);

    let undeclared = Resume { command: CommandId::new("gone"), ..resume.clone() };
    let tree = rig.binder.tree(&rig.surface.clone()).unwrap();
    let diagnostics = rig.commands.resume(&undeclared, tree, &rig.drafts, PINNED_NOW, &mut ids, &mut rig.state, &mut rig.ledger);
    assert_eq!(codes(&diagnostics), vec![Code::UndeclaredCommand]);
    assert!(rig.commands.take_outbound().is_empty());
}

// ----- captures -----

#[test]
fn a_button_in_a_row_captures_its_own_rows_input_and_names_its_row() {
    let mut rig = Rig::new(rows_state(), &rows_surface());
    rig.set_draft(&row("item-0001", "note"), text_value("one"));
    rig.set_draft(&row("item-0002", "note"), text_value("two"));
    rig.set_draft(&nid("global"), InputValue::Bool(BoolValue { value: false }));
    let mut ids = SeqIds::new();
    rig.act(&row("item-0002", "save"), ActivationKind::Press, PINNED_NOW, &mut ids);
    let minted = rig.commands.take_outbound().pop().unwrap();
    // The declared ids, the row's value for the row's input, the top-level one for the id outside any row.
    assert_eq!(
        minted.captured,
        vec![
            CapturedInput { node: nid("note"), value: text_value("two") },
            CapturedInput { node: nid("global"), value: InputValue::Bool(BoolValue { value: false }) },
        ]
    );
    assert_eq!((minted.source.clone(), minted.items.clone()), (nid("save"), vec!["item-0002".to_string()]));
    // A row with no draft sends what its input is bound to.
    rig.act(&row("item-0003", "save"), ActivationKind::Press, PINNED_NOW, &mut ids);
    let third = rig.commands.take_outbound().pop().unwrap();
    assert_eq!(third.captured[0].value, text_value("n"));
    assert_eq!(third.items, vec!["item-0003".to_string()]);
    assert_eq!(third.captured[1].value, InputValue::Bool(BoolValue { value: false }));
    // Completed clears the row's draft and no other row's.
    let answered = rig.feed(&completed(&minted, 1, true, None), at(1));
    assert!(answered.diagnostics.is_empty());
    assert_eq!(rig.draft(&row("item-0002", "note")), None);
    assert_eq!(rig.draft(&row("item-0001", "note")), Some(text_value("one")));
}

#[test]
fn a_capture_with_nothing_to_send_mints_nothing() {
    let settings_ref = |member: &str| Bind {
        source: StateSource::Record(StateRef {
            provider: Some(ProviderId::new("provider.settings")),
            schema: SchemaId::new("gamecult.thing.test.settings.v1"),
            key: RecordKey::new("current"),
        }),
        member: path(&[member]),
        format: None,
    };
    let broken: [(&str, Node); 4] = [
        ("a bound error", toggle("c", "go", BoolSource::Bound(settings_ref("Nope")))),
        ("an absent record", toggle("c", "go", BoolSource::Bound(record_bind(path(&["Enabled"]), None)))),
        ("an unparseable number", input("c", InputKind::Number, "abc", "go")),
        ("a number that is not finite", input("c", InputKind::Number, "NaN", "go")),
    ];
    for (name, node) in broken {
        let document = surface(PROVIDER, boxed("root", vec![node, button("go", "go")]), vec![decl("go", &["c"], None)]);
        let mut rig = Rig::new(settings_state(true), &document);
        let diagnostics = rig.press("go", PINNED_NOW, &mut SeqIds::new());
        assert_eq!(codes(&diagnostics), vec![Code::CaptureUnavailable], "{name}");
        assert_eq!(diagnostics[0].node, Some(nid("c")), "{name}");
        assert!(rig.commands.take_outbound().is_empty(), "{name}");
        assert!(!rig.state_of("go").busy, "{name}");
    }
    // A Number input reads its Text draft; one that does not parse is the same fault.
    let document = surface(PROVIDER, boxed("root", vec![input("n", InputKind::Number, "1", "go"), button("go", "go")]), vec![decl("go", &["n"], None)]);
    let mut rig = Rig::new(MemState::new(), &document);
    rig.set_draft(&nid("n"), text_value("12x"));
    assert_eq!(codes(&rig.press("go", PINNED_NOW, &mut SeqIds::new())), vec![Code::CaptureUnavailable]);
    rig.set_draft(&nid("n"), text_value(" 12.5 "));
    rig.press("go", PINNED_NOW, &mut SeqIds::new());
    assert_eq!(rig.commands.take_outbound()[0].captured[0].value, InputValue::Number(NumberValue { value: 12.5 }));
}

#[test]
fn a_capture_naming_no_input_refuses_the_document() {
    for (name, commands) in [
        ("a missing id", vec![decl("go", &["nowhere"], None)]),
        ("a node that holds no input", vec![decl("go", &["label"], None)]),
    ] {
        let document = surface(PROVIDER, boxed("root", vec![text("label", "hi"), button("go", "go")]), commands);
        let resolution = resolve(&document, &MemState::new(), &Limits::default());
        assert!(resolution.tree.is_none(), "{name}");
        let faults: Vec<_> = resolution.diagnostics.iter().filter(|d| d.code == Code::CaptureUndeclared).collect();
        assert_eq!(faults.len(), 1, "{name}");
        assert!(Code::CaptureUndeclared.refuses_document());
    }
    // A template's ids count, so the rows surface resolves.
    assert!(resolve(&rows_surface(), &rows_state(), &Limits::default()).tree.is_some());
}

// ----- denied -----

fn denied_surface() -> SurfaceDocument {
    surface(
        PROVIDER,
        boxed("root", vec![button("go", "go"), input("field", InputKind::Text, "", "go")]),
        vec![decl("go", &[], None)],
    )
}

#[test]
fn denied_marks_the_named_node_only_and_the_issuing_node_when_none_or_unknown() {
    // Some(node): that node is marked, the issuing one is not.
    let mut rig = Rig::new(MemState::new(), &denied_surface());
    let invocation = rig.mint("go", PINNED_NOW);
    let answered = rig.feed(&CommandResult::denied(&invocation, seq(1), "no", Some(nid("field"))), at(1));
    assert!(answered.diagnostics.is_empty());
    assert_eq!(rig.state_of("field").mark, Some(Mark::Denied { reason: "no".into() }));
    assert_eq!(rig.state_of("go").mark, None);
    assert!(!rig.state_of("go").busy);

    // None: the issuing node.
    let mut rig = Rig::new(MemState::new(), &denied_surface());
    let invocation = rig.mint("go", PINNED_NOW);
    rig.feed(&CommandResult::denied(&invocation, seq(1), "nope", None), at(1));
    assert_eq!(rig.state_of("go").mark, Some(Mark::Denied { reason: "nope".into() }));
    assert_eq!(rig.state_of("field").mark, None);

    // A node the surface does not have: the issuing node, and a diagnostic.
    let mut rig = Rig::new(MemState::new(), &denied_surface());
    let invocation = rig.mint("go", PINNED_NOW);
    let answered = rig.feed(&CommandResult::denied(&invocation, seq(1), "huh", Some(nid("ghost"))), at(1));
    assert_eq!(codes(&answered.diagnostics), vec![Code::MalformedResult]);
    assert_eq!(answered.diagnostics[0].detail, "denied node not in the surface");
    assert_eq!(rig.state_of("go").mark, Some(Mark::Denied { reason: "huh".into() }));
    assert_eq!(rig.state_of("ghost").mark, None);
}

#[test]
fn denied_in_a_row_marks_that_rows_node() {
    let mut rig = Rig::new(rows_state(), &rows_surface());
    rig.act(&row("item-0003", "save"), ActivationKind::Press, PINNED_NOW, &mut SeqIds::new());
    let invocation = rig.commands.take_outbound().pop().unwrap();
    rig.feed(&CommandResult::denied(&invocation, seq(1), "bad note", Some(nid("note"))), at(1));
    assert_eq!(rig.state_of(row("item-0003", "note").as_str()).mark, Some(Mark::Denied { reason: "bad note".into() }));
    assert_eq!(rig.state_of(row("item-0001", "note").as_str()).mark, None);
}

// ----- the frame -----

fn core() -> Core {
    Core::new(Config::new(thing_core::layout::Metrics::Cells, "renderer.web"), Box::new(FixedMeasure::cells()))
}

fn frame_at(core: &mut Core, state: &mut MemState, now: Timestamp) -> thing_core::FrameOutput {
    let input = FrameInput { now, viewport: (80.0, 24.0), scale: 1.0, events: vec![] };
    core.frame(input, Ports { state, ids: &mut SeqIds::new() })
}

#[test]
fn f02_through_the_frame() {
    let set = Fixture::F02LoginEffect.load();
    let login = set.surfaces[0].clone();
    // Core has no text-edit route yet, so the username is what the node is bound to: empty.
    let mut expected = set.invocations[0].clone();
    expected.captured[0].value = text_value("");
    let mut state = MemState::from_fixture(Fixture::F02LoginEffect);
    let mut core = core();
    core.show(login.provider_id.clone(), RecordKey::new(login.record_key()));
    let first = frame_at(&mut core, &mut state, PINNED_NOW);
    assert!(first.outbound.is_empty() && first.effects.is_empty() && first.next_wake.is_none());

    let mut ids = ScriptedIds::new([expected.invocation_id.as_str()]);
    let act = Activation { node: nid("sign-in-button"), kind: ActivationKind::Press };
    core.activate(act, PINNED_NOW, Ports { state: &mut state, ids: &mut ids });

    let minted = frame_at(&mut core, &mut state, at(1));
    assert_eq!(minted.outbound, vec![expected.clone()]);
    assert_eq!(minted.next_wake, Some(at(15_000)));
    // The button is busy: a second press mints nothing and draws no id.
    let mut spare = ScriptedIds::new(["00000000-0000-4000-8000-000000000000"]);
    core.activate(Activation { node: nid("sign-in-button"), kind: ActivationKind::Press }, at(1), Ports { state: &mut state, ids: &mut spare });
    assert_eq!(spare.remaining(), 1);
    // The invocation left once.
    assert!(frame_at(&mut core, &mut state, at(2)).outbound.is_empty());

    // The results reach Commands::apply through the frame's drain; Pending renews the deadline.
    state.put(&login.provider_id, &set.results[0]);
    let pending = frame_at(&mut core, &mut state, at(1_000));
    assert_eq!(pending.next_wake, Some(at(16_000)));
    assert!(pending.effects.is_empty());
    state.put(&login.provider_id, &set.results[1]);
    let done = frame_at(&mut core, &mut state, at(2_000));
    assert_eq!(done.effects.len(), 1);
    assert_eq!(done.next_wake, None);

    // The host runs the effect, the session survives or not, and the resume comes back through Core.
    let HostEffect::OpenExternal { resume, .. } = &done.effects[0] else { panic!() };
    let mut ids = ScriptedIds::new(["55555555-5555-4555-8555-555555555555"]);
    core.resume(resume, at(3_000), Ports { state: &mut state, ids: &mut ids });
    let resumed = frame_at(&mut core, &mut state, at(3_001));
    assert_eq!(resumed.outbound.len(), 1);
    assert_eq!(resumed.outbound[0].command, CommandId::new("login-resume"));
    assert_eq!(resumed.outbound[0].source, nid("sign-in-button"));
}

#[test]
fn the_frame_fires_a_timeout_once_and_leaving_the_surface_forgets_its_invocations() {
    let set = Fixture::F02LoginEffect.load();
    let login = set.surfaces[0].clone();
    let mut state = MemState::from_fixture(Fixture::F02LoginEffect);
    let mut core = core();
    core.show(login.provider_id.clone(), RecordKey::new(login.record_key()));
    frame_at(&mut core, &mut state, PINNED_NOW);
    let act = Activation { node: nid("sign-in-button"), kind: ActivationKind::Press };
    core.activate(act, PINNED_NOW, Ports { state: &mut state, ids: &mut SeqIds::new() });
    frame_at(&mut core, &mut state, at(1));

    assert!(frame_at(&mut core, &mut state, at(14_999)).diagnostics.is_empty());
    let late = frame_at(&mut core, &mut state, at(15_000));
    assert_eq!(codes(&late.diagnostics), vec![Code::InvocationTimedOut]);
    assert_eq!(late.next_wake, None);
    assert!(frame_at(&mut core, &mut state, at(16_000)).diagnostics.is_empty());

    // Showing nothing forgets the surface's marks.
    core.show(login.provider_id.clone(), RecordKey::new("thing:surface:provider.login.none"));
    frame_at(&mut core, &mut state, at(17_000));
    core.show(login.provider_id.clone(), RecordKey::new(login.record_key()));
    frame_at(&mut core, &mut state, at(18_000));
    // The timed-out invocation went with the surface: the button is free and mints again.
    core.activate(Activation { node: nid("sign-in-button"), kind: ActivationKind::Press }, at(18_001), Ports { state: &mut state, ids: &mut SeqIds::new() });
    assert_eq!(frame_at(&mut core, &mut state, at(18_002)).outbound.len(), 1);
}

/// An invocation core never issued.
fn stranger() -> CommandInvocation {
    let mut invocation = invocation();
    invocation.invocation_id = "33333333-3333-4333-8333-333333333333".into();
    invocation
}

#[test]
fn every_command_source_kind_fires_its_command_and_captures_its_own_draft_kind() {
    let slider = Node::Slider(SliderNode { common: common("vol"), min: 0.0, max: 1.0, step: 0.1, value: lit_number(0.2), commit: command("go") });
    let select = Node::Select(SelectNode {
        common: common("pick"),
        options: OptionList::Literal(LiteralOptions { options: vec![SelectOption { value: "a".into(), label: "A".into() }] }),
        value: record_bind(path(&["Theme"]), None),
        on_change: command("go"),
    });
    let overlay = Node::Overlay(OverlayNode {
        common: common("dialog"),
        anchor: Anchor::Viewport,
        modal: true,
        dismiss: command("go"),
        children: vec![],
    });
    let number = input("num", InputKind::Number, "1", "go");
    let document = surface(
        PROVIDER,
        boxed("root", vec![slider, select, overlay, number, input("txt", InputKind::Text, "t", "go")]),
        vec![decl("go", &["vol", "pick", "num"], None)],
    );
    let mut rig = Rig::new(MemState::new(), &document);
    // Drafts of each kind are what the captures send.
    rig.set_draft(&nid("vol"), InputValue::Number(NumberValue { value: 0.9 }));
    rig.set_draft(&nid("pick"), InputValue::Choice(ChoiceValue { value: "a".into() }));
    rig.set_draft(&nid("num"), InputValue::Number(NumberValue { value: 7.0 }));
    let mut ids = SeqIds::new();
    rig.act(&nid("dialog"), ActivationKind::Press, PINNED_NOW, &mut ids);
    rig.act(&nid("txt"), ActivationKind::Submit, PINNED_NOW, &mut ids);
    let minted = rig.commands.take_outbound();
    assert_eq!(minted.len(), 2);
    assert_eq!(minted[0].source, nid("dialog"));
    assert_eq!(minted[0].captured[0].value, InputValue::Number(NumberValue { value: 0.9 }));
    assert_eq!(minted[0].captured[1].value, InputValue::Choice(ChoiceValue { value: "a".into() }));
    assert_eq!(minted[0].captured[2].value, InputValue::Number(NumberValue { value: 7.0 }));
    assert_eq!(minted[1].source, nid("txt"));
    rig.act(&nid("vol"), ActivationKind::Change(InputValue::Number(NumberValue { value: 0.4 })), PINNED_NOW, &mut ids);
    rig.act(&nid("pick"), ActivationKind::Change(InputValue::Choice(ChoiceValue { value: "a".into() })), PINNED_NOW, &mut ids);
    let changed = rig.commands.take_outbound();
    assert_eq!(changed.len(), 2);
    assert_eq!(changed[0].source, nid("vol"));
    assert_eq!(changed[0].captured[0].value, InputValue::Number(NumberValue { value: 0.4 }));
    assert_eq!(changed[1].source, nid("pick"));
}

#[test]
fn a_result_filed_under_the_wrong_key_says_so() {
    let mut rig = Rig::new(MemState::new(), &go_surface());
    let mine = rig.mint("go", PINNED_NOW);
    let body = CommandResult::pending(&mine, seq(1), "x");
    let address = rig.result_address(&CommandResult::pending(&mine, seq(2), "").record_key());
    let answered = rig.apply(&Change::Upsert(Entry { address, record: Record::Result(body) }), at(1));
    assert_eq!(answered.diagnostics[0].detail, "the result is not the one its key names");
}

#[test]
fn forgetting_a_surface_releases_its_waiting_invocations_and_only_its_own() {
    let mut rig = Rig::new(MemState::new(), &go_surface());
    let done = rig.mint("go", PINNED_NOW);
    rig.feed(&completed(&done, 1, false, None), at(1));
    let waiting = rig.mint("other", at(2));
    let failed = rig.mint("after", at(3));
    rig.feed(&CommandResult::failed(&failed, seq(1), "x"), at(4));
    let mut document = go_surface();
    document.commands[0] = decl("go", &["name"], Some("ok?"));
    // Another surface's forget touches nothing here.
    rig.commands.forget("thing:surface:provider.else.main", &mut rig.state, &mut rig.ledger);
    assert!(rig.state_of("other").busy);
    assert_eq!(rig.readers(&waiting), 1);
    assert_eq!(rig.state_of("after").mark, Some(Mark::Failed { reason: "x".into() }));
    rig.commands.forget(&rig.surface.clone(), &mut rig.state, &mut rig.ledger);
    assert!(!rig.state_of("other").busy);
    assert_eq!(rig.state_of("after").mark, None);
    assert_eq!(rig.readers(&waiting), 0);
    assert_eq!(rig.readers(&done), 0);
    assert_eq!(rig.commands.next_deadline(), None);
}

#[test]
fn forgetting_drops_a_confirmation_of_that_surface_only() {
    let mut document = go_surface();
    document.commands[0] = decl("go", &["name"], Some("ok?"));
    let mut rig = Rig::new(MemState::new(), &document);
    rig.press("go", PINNED_NOW, &mut SeqIds::new());
    rig.commands.forget("thing:surface:provider.else.main", &mut rig.state, &mut rig.ledger);
    assert!(rig.commands.confirming().is_some());
    rig.commands.forget(&rig.surface.clone(), &mut rig.state, &mut rig.ledger);
    assert!(rig.commands.confirming().is_none());
}

#[test]
fn locate_source_finds_the_node_declared_in_the_named_row() {
    let rig = Rig::new(rows_state(), &rows_surface());
    let tree = rig.binder.tree(&rig.surface).unwrap();
    let found = tree.locate_source(&nid("save"), &["item-0002".to_string()]).expect("found");
    assert_eq!(found.declared, nid("save"));
    assert_eq!(found.items, vec!["item-0002".to_string()]);
    assert!(tree.locate_source(&nid("save"), &["item-9999".to_string()]).is_none());
    assert!(tree.locate_source(&nid("nothing"), &["item-0002".to_string()]).is_none());
    assert_eq!(tree.locate(&row("item-0001", "note")).unwrap().declared, nid("note"));
}

#[test]
fn the_id_sources_give_what_they_say() {
    let mut scripted = ScriptedIds::new(["6d1c0f52-7a0e-4b53-8f3d-2a9e4c7b1d10", "0b7e44aa-31c9-4e0d-a6f2-95d8c3e1b277"]);
    assert_eq!(scripted.remaining(), 2);
    let mut bytes = [0u8; 16];
    scripted.fill(&mut bytes);
    assert_eq!(bytes[0], 0x6d);
    assert_eq!(bytes[15], 0x10);
    assert_eq!(scripted.remaining(), 1);
    let mut counted = SeqIds::new();
    let mut seen = Vec::new();
    for _ in 0..3 {
        counted.fill(&mut bytes);
        seen.push(u128::from_be_bytes(bytes));
    }
    assert_eq!(seen, vec![1, 2, 3]);
    let mut drafts = Drafts::new();
    assert!(drafts.is_empty());
    drafts.set("s", &nid("a"), text_value("x"));
    assert!(!drafts.is_empty());
}

#[test]
fn a_confirmation_is_answered_through_the_core() {
    let provider = ProviderId::new(PROVIDER);
    let mut document = go_surface();
    document.commands[0] = decl("go", &["name"], Some("ok?"));
    let mut state = MemState::new();
    state.put(&provider, &document);
    let mut core = core();
    core.show(provider, RecordKey::new(document.record_key()));
    frame_at(&mut core, &mut state, PINNED_NOW);
    let mut ids = SeqIds::new();
    let press = || Activation { node: nid("go"), kind: ActivationKind::Press };
    core.activate(press(), PINNED_NOW, Ports { state: &mut state, ids: &mut ids });
    assert_eq!(core.confirming().map(|c| c.text.as_str()), Some("ok?"));
    core.confirm(false, at(1), Ports { state: &mut state, ids: &mut ids });
    assert!(core.confirming().is_none());
    assert!(frame_at(&mut core, &mut state, at(2)).outbound.is_empty());
    core.activate(press(), at(3), Ports { state: &mut state, ids: &mut ids });
    core.confirm(true, at(4), Ports { state: &mut state, ids: &mut ids });
    assert_eq!(frame_at(&mut core, &mut state, at(5)).outbound.len(), 1);
}

// ----- the one drafts table: only commands write it -----

fn bool_value(value: bool) -> InputValue {
    InputValue::Bool(BoolValue { value })
}

fn number_value(value: f64) -> InputValue {
    InputValue::Number(NumberValue { value })
}

fn choice_value(value: &str) -> InputValue {
    InputValue::Choice(ChoiceValue { value: value.into() })
}

/// Two toggles whose change fires `flagged`, and a button whose command captures them.
fn flags_surface(version: i64, with_b: bool) -> SurfaceDocument {
    let mut children = vec![toggle("a", "flagged", lit_bool(false))];
    if with_b {
        children.push(toggle("b", "flagged", lit_bool(false)));
    }
    children.push(button("go", "go"));
    let mut document = surface(
        PROVIDER,
        boxed("root", children),
        vec![decl("flagged", &[], None), decl("go", if with_b { &["a", "b"] } else { &["a"] }, None)],
    );
    document.version = ver(version);
    document
}

fn change(node: &str, value: InputValue) -> Activation {
    Activation { node: nid(node), kind: ActivationKind::Change(value) }
}

fn press(node: &str) -> Activation {
    Activation { node: nid(node), kind: ActivationKind::Press }
}

#[test]
fn a_republish_drops_the_drafts_of_the_nodes_it_removed_and_keeps_the_rest() {
    let provider = ProviderId::new(PROVIDER);
    let mut state = MemState::new();
    state.put(&provider, &flags_surface(1, true));
    let mut core = core();
    core.show(provider.clone(), RecordKey::new(flags_surface(1, true).record_key()));
    frame_at(&mut core, &mut state, PINNED_NOW);
    // The only way into the table is a change input.
    core.activate(change("a", bool_value(true)), at(1), Ports { state: &mut state, ids: &mut SeqIds::new() });
    core.activate(change("b", bool_value(true)), at(1), Ports { state: &mut state, ids: &mut SeqIds::new() });
    // b leaves in a republish and comes back in the next: its old draft must not come back with it.
    state.put(&provider, &flags_surface(2, false));
    frame_at(&mut core, &mut state, at(2));
    state.put(&provider, &flags_surface(3, true));
    frame_at(&mut core, &mut state, at(3));
    core.activate(press("go"), at(4), Ports { state: &mut state, ids: &mut SeqIds::new() });
    let go = frame_at(&mut core, &mut state, at(5)).outbound.pop().expect("go minted");
    let captured: Vec<_> = go.captured.iter().map(|input| input.value.clone()).collect();
    assert_eq!(captured, vec![bool_value(true), bool_value(false)]);
}

#[test]
fn removing_a_row_through_the_frame_drops_its_draft() {
    let flag = Node::Toggle(ToggleNode { common: common("flag"), checked: lit_bool(false), on_change: command("flagged") });
    let row_node = Node::Box(BoxNode {
        common: common("row"),
        style: style(),
        paint: plain_paint(),
        role: Role::ListItem,
        children: vec![flag, button("save", "save")],
        on_pointer: None,
        on_wheel: None,
    });
    let rows = Node::Repeat(RepeatNode {
        common: common("rows"),
        collection: CollectionSource::Records(RecordsSource {
            provider: Some(ProviderId::new(FEED)),
            schema: SchemaId::new("gamecult.thing.test.item.v1"),
            key_prefix: "item-".into(),
        }),
        key_member: path(&["Id"]),
        template: std::boxed::Box::new(row_node),
    });
    let document = surface(PROVIDER, boxed("root", vec![rows]), vec![decl("flagged", &[], None), decl("save", &["flag"], None)]);
    let provider = ProviderId::new(PROVIDER);
    let mut state = rows_state();
    state.put(&provider, &document);
    let mut core = core();
    core.show(provider.clone(), RecordKey::new(document.record_key()));
    frame_at(&mut core, &mut state, PINNED_NOW);
    core.activate(change(row("item-0001", "flag").as_str(), bool_value(true)), at(1), Ports { state: &mut state, ids: &mut SeqIds::new() });
    core.activate(change(row("item-0003", "flag").as_str(), bool_value(true)), at(1), Ports { state: &mut state, ids: &mut SeqIds::new() });
    let feed = ProviderId::new(FEED);
    state.delete(&Address { provider: feed.clone(), schema: SchemaId::new("gamecult.thing.test.item.v1"), key: RecordKey::new("item-0003") });
    frame_at(&mut core, &mut state, at(2));
    state.put_state(&feed, "item-0003", &Item { id: "item-0003".into(), title: "back".into() });
    frame_at(&mut core, &mut state, at(3));
    for item in ["item-0001", "item-0003"] {
        core.activate(press(row(item, "save").as_str()), at(4), Ports { state: &mut state, ids: &mut SeqIds::new() });
    }
    let saved = frame_at(&mut core, &mut state, at(5)).outbound;
    assert_eq!(saved.len(), 2);
    let flags: Vec<_> = saved.iter().map(|invocation| (invocation.items.clone(), invocation.captured[0].value.clone())).collect();
    assert_eq!(
        flags,
        vec![(vec!["item-0001".to_string()], bool_value(true)), (vec!["item-0003".to_string()], bool_value(false))]
    );
}

// ----- completion clears what it captured, no more -----

fn tg_surface() -> SurfaceDocument {
    surface(PROVIDER, boxed("root", vec![toggle("t", "tg", lit_bool(false)), button("b", "bc")]), vec![decl("tg", &["t"], None), decl("bc", &[], None)])
}

#[test]
fn a_change_to_a_node_that_waits_is_refused_writes_no_draft_and_the_completion_clears_what_was_sent() {
    let mut rig = Rig::new(MemState::new(), &tg_surface());
    let mut ids = SeqIds::new();
    rig.act(&nid("t"), ActivationKind::Change(bool_value(true)), PINNED_NOW, &mut ids);
    let first = rig.commands.take_outbound().pop().expect("minted");
    // The node waits for its result: this edit is refused and mints nothing, and it is not a draft.
    let said = rig.act(&nid("t"), ActivationKind::Change(bool_value(false)), at(10), &mut ids);
    assert_eq!(said.iter().map(|d| d.code).collect::<Vec<_>>(), vec![Code::ActivationBlocked]);
    assert!(rig.commands.take_outbound().is_empty());
    assert_eq!(rig.draft(&nid("t")), Some(bool_value(true)));
    rig.feed(&completed(&first, 1, true, None), at(20));
    assert_eq!(rig.draft(&nid("t")), None);
}

#[test]
fn a_typed_draft_edited_after_the_press_survives_the_completion() {
    let mut rig = Rig::new(MemState::new(), &go_surface());
    rig.set_draft(&nid("name"), text_value("sent"));
    let sent = rig.mint("go", PINNED_NOW);
    rig.set_draft(&nid("name"), text_value("typed since"));
    rig.feed(&completed(&sent, 1, true, None), at(1));
    assert_eq!(rig.draft(&nid("name")), Some(text_value("typed since")));
}

// ----- a change is validated before it is drafted -----

fn range_surface() -> SurfaceDocument {
    let slider = Node::Slider(SliderNode { common: common("vol"), min: 0.0, max: 1.0, step: 0.1, value: lit_number(0.2), commit: command("go") });
    let select = Node::Select(SelectNode {
        common: common("pick"),
        options: OptionList::Literal(LiteralOptions { options: vec![SelectOption { value: "a".into(), label: "A".into() }] }),
        value: record_bind(path(&["Theme"]), None),
        on_change: command("pk"),
    });
    surface(PROVIDER, boxed("root", vec![slider, select]), vec![decl("go", &["vol"], None), decl("pk", &["pick"], None)])
}

#[test]
fn a_slider_change_is_refused_when_not_finite_and_clamped_to_its_range() {
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut rig = Rig::new(MemState::new(), &range_surface());
        let refused = rig.act(&nid("vol"), ActivationKind::Change(number_value(value)), PINNED_NOW, &mut SeqIds::new());
        assert_eq!(codes(&refused), vec![Code::ActivationRefused], "{value}");
        assert!(rig.commands.take_outbound().is_empty());
        assert_eq!(rig.draft(&nid("vol")), None);
    }
    for (sent, taken) in [(5.0, 1.0), (-3.0, 0.0), (0.0, 0.0), (1.0, 1.0), (0.4, 0.4)] {
        let mut rig = Rig::new(MemState::new(), &range_surface());
        let answered = rig.act(&nid("vol"), ActivationKind::Change(number_value(sent)), PINNED_NOW, &mut SeqIds::new());
        assert!(answered.is_empty(), "{sent}");
        assert_eq!(rig.draft(&nid("vol")), Some(number_value(taken)));
        assert_eq!(rig.commands.take_outbound()[0].captured[0].value, number_value(taken));
    }
}

#[test]
fn a_select_change_naming_no_declared_option_is_refused() {
    let mut rig = Rig::new(MemState::new(), &range_surface());
    let refused = rig.act(&nid("pick"), ActivationKind::Change(choice_value("nope")), PINNED_NOW, &mut SeqIds::new());
    assert_eq!(codes(&refused), vec![Code::ActivationRefused]);
    assert!(rig.commands.take_outbound().is_empty());
    assert_eq!(rig.draft(&nid("pick")), None);
    assert!(rig.act(&nid("pick"), ActivationKind::Change(choice_value("a")), at(1), &mut SeqIds::new()).is_empty());
    assert_eq!(rig.draft(&nid("pick")), Some(choice_value("a")));
}

// ----- a refusal is said -----

#[test]
fn every_refusal_is_a_diagnostic_naming_the_surface_and_node() {
    let mut confirming = go_surface();
    confirming.commands[1] = decl("after", &[], Some("sure?"));
    let mut rig = Rig::new(MemState::new(), &confirming);
    let mut ids = SeqIds::new();
    let surface_key = rig.surface.clone();
    // A kind the node does not take, a value of the wrong kind, a node nobody laid.
    for (node, kind) in [("go", ActivationKind::Submit), ("name", ActivationKind::Press), ("no-such-node", ActivationKind::Press)] {
        let refused = rig.act(&nid(node), kind, PINNED_NOW, &mut ids);
        assert_eq!(codes(&refused), vec![Code::ActivationRefused], "{node}");
        assert_eq!(refused[0].surface, surface_key);
        assert_eq!(refused[0].node, Some(nid(node)));
    }
    // Waiting on a confirmation blocks every other activation, and says so.
    assert!(rig.press("after", PINNED_NOW, &mut ids).is_empty());
    let blocked = rig.press("go", at(1), &mut ids);
    assert_eq!(codes(&blocked), vec![Code::ActivationBlocked]);
    assert!(rig.commands.take_outbound().is_empty());
    // A busy button stays silent: it is a state the user sees, not a fault.
    let mut rig = Rig::new(MemState::new(), &go_surface());
    rig.press("go", PINNED_NOW, &mut ids);
    assert!(rig.press("go", at(1), &mut ids).is_empty());
}

#[test]
fn each_refusal_site_says_its_code_a_user_state_is_blocked_a_caller_bug_is_refused() {
    // Caller bugs: a node nobody laid, a kind the node does not take, a change value the input rejects.
    let mut rig = Rig::new(MemState::new(), &range_surface());
    let mut ids = SeqIds::new();
    for (node, kind, site) in [
        ("no-such-node", ActivationKind::Press, "not in the surface"),
        ("vol", ActivationKind::Submit, "no command for this kind"),
        ("vol", ActivationKind::Change(number_value(f64::NAN)), "bad change value"),
    ] {
        assert_eq!(codes(&rig.act(&nid(node), kind, PINNED_NOW, &mut ids)), vec![Code::ActivationRefused], "{site}");
    }

    // User states: a control that waits for its own result.
    let mut rig = Rig::new(MemState::new(), &tg_surface());
    rig.act(&nid("t"), ActivationKind::Change(bool_value(true)), PINNED_NOW, &mut ids);
    assert_eq!(codes(&rig.act(&nid("t"), ActivationKind::Change(bool_value(false)), at(1), &mut ids)), vec![Code::ActivationBlocked], "busy control");

    // User states: a command waits for confirmation, and another one that would ask waits behind it.
    let mut document = go_surface();
    document.commands[1] = decl("after", &[], Some("sure?"));
    let mut rig = Rig::new(MemState::new(), &document);
    assert!(rig.press("after", PINNED_NOW, &mut ids).is_empty());
    assert_eq!(codes(&rig.press("go", at(1), &mut ids)), vec![Code::ActivationBlocked], "confirmation waiting");
    let resume = Resume { surface_key: rig.surface.clone(), command: CommandId::new("after"), source: nid("after"), items: vec![] };
    let tree = rig.binder.tree(&rig.surface.clone()).unwrap();
    let behind = rig.commands.resume(&resume, tree, &rig.drafts, at(2), &mut ids, &mut rig.state, &mut rig.ledger);
    assert_eq!(codes(&behind), vec![Code::ActivationBlocked], "another command waiting");

    // Caller bugs at the host: no surface shown, a held resume dropped.
    let provider = ProviderId::new(PROVIDER);
    let document = go_surface();
    let mut state = MemState::new();
    state.put(&provider, &document);
    let mut core = core();
    core.activate(press("go"), PINNED_NOW, Ports { state: &mut state, ids: &mut SeqIds::new() });
    assert_eq!(codes(&frame_at(&mut core, &mut state, at(1)).diagnostics), vec![Code::ActivationRefused], "no surface shown");
    core.show(provider, RecordKey::new(document.record_key()));
    let held = Resume { surface_key: document.record_key(), command: CommandId::new("after"), source: nid("go"), items: vec![] };
    core.resume(&held, at(2), Ports { state: &mut state, ids: &mut SeqIds::new() });
    core.show(ProviderId::new(PROVIDER), RecordKey::new("thing:surface:provider.cmd.elsewhere"));
    assert_eq!(codes(&frame_at(&mut core, &mut state, at(3)).diagnostics), vec![Code::ActivationRefused], "dropped resume");
}

#[test]
fn a_caller_bug_is_refused_even_while_a_command_waits_for_confirmation_or_for_a_result() {
    let bugs = || {
        [
            ("no-such-node", ActivationKind::Press, "not in the surface"),
            ("go", ActivationKind::Submit, "no command for this kind"),
            ("name", ActivationKind::Change(number_value(1.0)), "bad change value"),
        ]
    };
    let mut ids = SeqIds::new();

    // Another command waits for confirmation.
    let mut document = go_surface();
    document.commands[1] = decl("after", &[], Some("sure?"));
    let mut rig = Rig::new(MemState::new(), &document);
    assert!(rig.press("after", PINNED_NOW, &mut ids).is_empty());
    for (node, kind, site) in bugs() {
        assert_eq!(codes(&rig.act(&nid(node), kind, at(1), &mut ids)), vec![Code::ActivationRefused], "confirming: {site}");
    }
    assert_eq!(rig.draft(&nid("name")), None);

    // A command waits for its result.
    let mut rig = Rig::new(MemState::new(), &go_surface());
    rig.press("go", PINNED_NOW, &mut ids);
    for (node, kind, site) in bugs() {
        assert_eq!(codes(&rig.act(&nid(node), kind, at(1), &mut ids)), vec![Code::ActivationRefused], "waiting: {site}");
    }
}

#[test]
fn a_command_param_outside_a_composition_leaves_no_tree_to_activate() {
    let mut document = go_surface();
    let Node::Box(root) = &mut document.root else { unreachable!() };
    root.children.push(Node::Button(ButtonNode {
        common: common("param"),
        content: vec![],
        on_activate: CommandRef::Param(param("cmd")),
        enabled: lit_bool(true),
        active: None,
    }));
    let resolution = resolve(&document, &MemState::new(), &Limits::default());
    assert!(resolution.tree.is_none());
    assert!(codes(&resolution.diagnostics).contains(&Code::UnboundParam));
}

#[test]
fn the_core_says_a_refused_activation_in_the_frame_output() {
    let provider = ProviderId::new(PROVIDER);
    let document = go_surface();
    let mut state = MemState::new();
    state.put(&provider, &document);
    let mut core = core();
    core.show(provider, RecordKey::new(document.record_key()));
    frame_at(&mut core, &mut state, PINNED_NOW);
    core.activate(press("no-such-node"), at(1), Ports { state: &mut state, ids: &mut SeqIds::new() });
    let out = frame_at(&mut core, &mut state, at(2));
    assert_eq!(codes(&out.diagnostics), vec![Code::ActivationRefused]);
    // Said once.
    assert!(frame_at(&mut core, &mut state, at(3)).diagnostics.is_empty());
}

// ----- a resume is an activation of a declared command -----

#[test]
fn a_resumed_command_that_asks_for_confirmation_waits_for_it() {
    let mut document = go_surface();
    document.commands[1] = decl("after", &[], Some("really?"));
    let mut rig = Rig::new(MemState::new(), &document);
    let mut ids = SeqIds::new();
    let resume = Resume { surface_key: rig.surface.clone(), command: CommandId::new("after"), source: nid("after"), items: vec![] };
    let tree = rig.binder.tree(&rig.surface.clone()).unwrap();
    let said = rig.commands.resume(&resume, tree, &rig.drafts, PINNED_NOW, &mut ids, &mut rig.state, &mut rig.ledger);
    assert!(said.is_empty());
    assert!(rig.commands.take_outbound().is_empty());
    assert_eq!(rig.commands.confirming().map(|waiting| waiting.text.as_str()), Some("really?"));
    // One command waits at a time: a second resume that asks is refused, and the first still waits.
    let tree = rig.binder.tree(&rig.surface.clone()).unwrap();
    let blocked = rig.commands.resume(&resume, tree, &rig.drafts, at(1), &mut ids, &mut rig.state, &mut rig.ledger);
    assert_eq!(codes(&blocked), vec![Code::ActivationBlocked]);
    rig.commands.confirm(true, at(1), &mut ids, &mut rig.state, &mut rig.ledger);
    assert_eq!(rig.commands.take_outbound()[0].command, CommandId::new("after"));
}

#[test]
fn a_resume_before_its_surface_binds_is_held_and_runs_at_the_first_bind() {
    let provider = ProviderId::new(PROVIDER);
    let document = go_surface();
    let mut state = MemState::new();
    state.put(&provider, &document);
    let mut core = core();
    core.show(provider.clone(), RecordKey::new(document.record_key()));
    let resume = Resume { surface_key: document.record_key(), command: CommandId::new("after"), source: nid("go"), items: vec![] };
    core.resume(&resume, PINNED_NOW, Ports { state: &mut state, ids: &mut SeqIds::new() });
    let first = frame_at(&mut core, &mut state, at(1_000));
    assert!(first.diagnostics.is_empty());
    assert_eq!(first.outbound.len(), 1);
    assert_eq!(first.outbound[0].command, CommandId::new("after"));
    // It follows the lifecycle from the bind: the timeout counts from the frame that ran it.
    assert_eq!(first.next_wake, Some(at(16_000)));
    // It ran once.
    assert!(frame_at(&mut core, &mut state, at(1_001)).outbound.is_empty());
}

#[test]
fn a_held_resume_for_a_surface_left_before_it_bound_is_dropped_and_said() {
    let provider = ProviderId::new(PROVIDER);
    let document = go_surface();
    let mut state = MemState::new();
    state.put(&provider, &document);
    let mut core = core();
    core.show(provider.clone(), RecordKey::new(document.record_key()));
    let resume = Resume { surface_key: document.record_key(), command: CommandId::new("after"), source: nid("go"), items: vec![] };
    core.resume(&resume, PINNED_NOW, Ports { state: &mut state, ids: &mut SeqIds::new() });
    core.show(provider.clone(), RecordKey::new("thing:surface:provider.cmd.elsewhere"));
    let left = frame_at(&mut core, &mut state, at(1));
    assert_eq!(codes(&left.diagnostics), vec![Code::ActivationRefused]);
    assert!(left.outbound.is_empty());
    core.show(provider, RecordKey::new(document.record_key()));
    let back = frame_at(&mut core, &mut state, at(2));
    assert!(back.outbound.is_empty() && back.diagnostics.is_empty());
}

// ----- terminal invocations are kept as long as a late result could matter -----

#[test]
fn a_terminal_invocation_is_kept_for_one_timeout_and_then_forgotten() {
    // Kept: a result one millisecond short of the timeout after it went terminal is judged against it.
    let mut rig = Rig::new(MemState::new(), &go_surface());
    let invocation = rig.mint("go", PINNED_NOW);
    rig.feed(&completed(&invocation, 1, false, None), at(100));
    let kept = rig.feed_direct(&completed(&invocation, 2, false, None), at(100 + 15_000 - 1));
    assert_eq!(codes(&kept.diagnostics), vec![Code::ResultAfterTerminal]);

    // Forgotten: at the timeout the result is for an invocation core does not hold.
    let mut rig = Rig::new(MemState::new(), &go_surface());
    let invocation = rig.mint("go", PINNED_NOW);
    rig.feed(&completed(&invocation, 1, false, None), at(100));
    let gone = rig.feed_direct(&completed(&invocation, 2, false, None), at(100 + 15_000));
    assert_eq!(codes(&gone.diagnostics), vec![Code::UnknownInvocation]);

    // A timeout is terminal too, and counts from the moment the deadline was taken.
    let mut rig = Rig::new(MemState::new(), &go_surface());
    let invocation = rig.mint("go", PINNED_NOW);
    assert_eq!(codes(&rig.tick(at(15_000))), vec![Code::InvocationTimedOut]);
    let late = rig.feed_direct(&completed(&invocation, 1, false, None), at(29_999));
    assert_eq!(codes(&late.diagnostics), vec![Code::ResultAfterTerminal]);
    let later = rig.feed_direct(&completed(&invocation, 1, false, None), at(30_000));
    assert_eq!(codes(&later.diagnostics), vec![Code::UnknownInvocation]);
}

#[test]
fn a_tick_also_forgets_the_terminal_invocations_past_their_time() {
    let mut rig = Rig::new(MemState::new(), &go_surface());
    let invocation = rig.mint("go", PINNED_NOW);
    rig.feed(&completed(&invocation, 1, false, None), at(100));
    assert!(rig.tick(at(100 + 15_000)).is_empty());
    let gone = rig.feed_direct(&completed(&invocation, 2, false, None), at(100 + 15_000 - 1));
    assert_eq!(codes(&gone.diagnostics), vec![Code::UnknownInvocation]);
}

// ----- a result in the frame its deadline passes wins -----

#[test]
fn a_result_queued_for_the_frame_its_deadline_passes_wins_over_the_timeout() {
    let provider = ProviderId::new(PROVIDER);
    let document = go_surface();
    let mut state = MemState::new();
    state.put(&provider, &document);
    let mut core = core();
    core.show(provider.clone(), RecordKey::new(document.record_key()));
    frame_at(&mut core, &mut state, PINNED_NOW);
    core.activate(press("go"), PINNED_NOW, Ports { state: &mut state, ids: &mut SeqIds::new() });
    let invocation = frame_at(&mut core, &mut state, at(1)).outbound.pop().expect("minted");
    state.put(&provider, &completed(&invocation, 1, false, None));
    let late = frame_at(&mut core, &mut state, at(60_000));
    assert!(late.diagnostics.is_empty(), "{:?}", late.diagnostics);
    assert_eq!(late.next_wake, None);
    // Completed, not timed out: the button is free.
    core.activate(press("go"), at(60_001), Ports { state: &mut state, ids: &mut SeqIds::new() });
    assert_eq!(frame_at(&mut core, &mut state, at(60_002)).outbound.len(), 1);
}
