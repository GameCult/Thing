//! The Resolver: the version rule (M9), the last good tree (M4), a late composition and the
//! interests that follow what the held trees read.

use thing_contract::*;
use thing_core::diagnostic::{Code, Diagnostic};
use thing_core::port::{Address, Change, Entry, Interest, Ledger, Record, Refusal, StatePort, SubscriptionId};
use thing_core::resolve::{Limits, Resolver};
use thing_testkit::build::*;
use thing_testkit::mem_state::{Call, MemState};

const PUB: &str = "pub.t";
const PROVIDER: &str = "provider.t";

struct Rig {
    state: MemState,
    resolver: Resolver,
    ledger: Ledger,
}

fn command_button(id: &str, command_id: &str) -> Node {
    Node::Button(ButtonNode { common: common(id), content: vec![], on_activate: command(command_id), enabled: lit_bool(true), active: None })
}

fn surface(label: &str, version: i64, children: Vec<Node>) -> SurfaceDocument {
    SurfaceDocument {
        provider_id: ProviderId::new(PROVIDER),
        label: seg(label),
        version: ver(version),
        title: format!("{label} v{version}"),
        root: boxed("root", children),
        commands: vec![],
        shortcuts: vec![],
    }
}

fn reference(name: &str) -> CompositionRef {
    CompositionRef { publisher: PUB.into(), name: seg(name), version: ver(1) }
}

fn use_of(id: &str, name: &str) -> Node {
    Node::Use(UseNode { common: common(id), composition: reference(name), args: vec![] })
}

fn composition(name: &str, body_text: &str) -> CompositionDocument {
    CompositionDocument { publisher: PUB.into(), name: seg(name), version: ver(1), params: vec![], body: text(&format!("{name}-body"), body_text) }
}

fn comp_address(name: &str) -> Address {
    Address { provider: ProviderId::new(PUB), schema: SchemaId::new(CompositionDocument::SCHEMA_NAME), key: RecordKey::new(reference(name).record_key()) }
}

fn surface_address(document: &SurfaceDocument) -> Address {
    Address {
        provider: document.provider_id.clone(),
        schema: SchemaId::new(SurfaceDocument::SCHEMA_NAME),
        key: RecordKey::new(document.record_key()),
    }
}

fn codes(diagnostics: &[Diagnostic]) -> Vec<Code> {
    diagnostics.iter().map(|diagnostic| diagnostic.code).collect()
}

impl Rig {
    fn new() -> Self {
        Self { state: MemState::new(), resolver: Resolver::new(Limits::default()), ledger: Ledger::new() }
    }

    fn apply(&mut self, change: Change) -> Vec<Diagnostic> {
        self.resolver.apply(&change, &mut self.state, &mut self.ledger).diagnostics
    }

    fn offer(&mut self, document: &SurfaceDocument) -> Vec<Diagnostic> {
        self.apply(Change::Upsert(Entry { address: surface_address(document), record: Record::Surface(document.clone()) }))
    }

    fn put(&mut self, composition: &CompositionDocument) {
        self.state.put(&ProviderId::new(PUB), composition);
    }

    /// Drain the port and apply each change, as the frame owner does.
    fn settle(&mut self) -> Vec<Diagnostic> {
        let mut diagnostics = Vec::new();
        for change in self.state.drain() {
            diagnostics.extend(self.apply(change));
        }
        diagnostics
    }

    fn title(&self, key: &str) -> Option<String> {
        self.resolver.tree(key).map(|tree| tree.document().title.clone())
    }

    fn shows(&self, key: &str, node: &str) -> bool {
        self.resolver.tree(key).is_some_and(|tree| format!("{:?}", tree.document().root).contains(node))
    }

    /// Subscribes and unsubscribes so far: a subscribe as its address, an unsubscribe as the address
    /// that subscription was made for.
    fn interest_calls(&self) -> Vec<(bool, Address)> {
        let mut made: Vec<Address> = Vec::new();
        let mut out = Vec::new();
        for call in self.state.calls() {
            match call {
                Call::Subscribe(Interest::Record(address)) => {
                    made.push(address.clone());
                    out.push((true, address));
                }
                Call::Subscribe(other) => panic!("not a record interest: {other:?}"),
                Call::Unsubscribe(SubscriptionId(id)) => out.push((false, made[id as usize].clone())),
                _ => {}
            }
        }
        out
    }
}

#[test]
fn a_version_at_or_below_the_highest_offered_is_ignored_once() {
    let mut rig = Rig::new();
    let v1 = surface("main", 1, vec![]);
    let key = v1.record_key();
    assert!(rig.offer(&v1).is_empty());
    assert_eq!(rig.title(&key).as_deref(), Some("main v1"));

    // Equal and lower: one diagnostic per version however often offered; the tree stays.
    let again = surface("main", 1, vec![boxed("other", vec![])]);
    let below = surface("main", 0, vec![]);
    assert_eq!(codes(&rig.offer(&again)), vec![Code::StaleVersionIgnored]);
    assert!(rig.offer(&again).is_empty());
    assert!(rig.offer(&v1).is_empty());
    assert_eq!(codes(&rig.offer(&below)), vec![Code::StaleVersionIgnored]);
    assert!(rig.offer(&below).is_empty());
    assert_eq!(rig.title(&key).as_deref(), Some("main v1"));
    assert!(!rig.shows(&key, "other"));

    // A higher version replaces it.
    assert!(rig.offer(&surface("main", 2, vec![])).is_empty());
    assert_eq!(rig.title(&key).as_deref(), Some("main v2"));
}

#[test]
fn a_surface_that_fails_to_resolve_leaves_the_last_good_tree_displayed() {
    let mut rig = Rig::new();
    let v1 = surface("main", 1, vec![]);
    let key = v1.record_key();
    rig.offer(&v1);

    let bad = surface("main", 2, vec![command_button("go", "undeclared")]);
    assert_eq!(codes(&rig.offer(&bad)), vec![Code::UndeclaredCommand]);
    assert_eq!(rig.title(&key).as_deref(), Some("main v1"));
    // The refused version was offered: it is stale now, not tried again. (The same document again is
    // a replay and is silent.)
    assert!(rig.offer(&bad).is_empty());
    let other = surface("main", 2, vec![command_button("go", "also-undeclared")]);
    assert_eq!(codes(&rig.offer(&other)), vec![Code::StaleVersionIgnored]);
    assert_eq!(rig.title(&key).as_deref(), Some("main v1"));

    assert!(rig.offer(&surface("main", 3, vec![])).is_empty());
    assert_eq!(rig.title(&key).as_deref(), Some("main v3"));
}

#[test]
fn a_first_offer_that_fails_displays_nothing() {
    let mut rig = Rig::new();
    let bad = surface("main", 1, vec![command_button("go", "undeclared")]);
    rig.offer(&bad);
    assert!(rig.resolver.tree(&bad.record_key()).is_none());
}

#[test]
fn a_refused_surface_keeps_the_held_tree_and_is_not_a_delete() {
    let mut rig = Rig::new();
    let v1 = surface("main", 1, vec![]);
    let key = v1.record_key();
    rig.offer(&v1);
    let address = surface_address(&v1);
    let refusal = Refusal { kind: address.schema.clone(), address, detail: "unknown arm".into() };
    let diagnostics = rig.apply(Change::Refused(refusal));
    assert_eq!(codes(&diagnostics), vec![Code::DecodeRefused]);
    assert_eq!(diagnostics[0].surface, key);
    assert_eq!(rig.title(&key).as_deref(), Some("main v1"));
    // The version it was refused at was never taken: the same version is still the highest.
    assert!(rig.offer(&v1).is_empty(), "the same document again is a replay");
    let other = surface("main", 1, vec![command_button("go", "go")]);
    assert_eq!(codes(&rig.offer(&other)), vec![Code::StaleVersionIgnored]);
}


#[test]
fn a_composition_published_late_replaces_the_placeholder_without_a_republish() {
    let mut rig = Rig::new();
    let document = surface("main", 1, vec![use_of("ghost-use", "ghost")]);
    let key = document.record_key();
    assert_eq!(codes(&rig.offer(&document)), vec![Code::UnresolvedUse]);
    assert!(!rig.shows(&key, "\"boo\""));

    rig.put(&composition("ghost", "boo"));
    assert!(rig.settle().is_empty());
    assert!(rig.shows(&key, "\"boo\""));

    // It goes away: the placeholder returns, and the interest stays.
    rig.state.delete(&comp_address("ghost"));
    assert_eq!(codes(&rig.settle()), vec![Code::UnresolvedUse]);
    assert!(!rig.shows(&key, "\"boo\""));

    // It comes back refused: a refusal is not absence.
    rig.state.put_raw(comp_address("ghost"), vec![0xc1]);
    assert_eq!(codes(&rig.settle()), vec![Code::DecodeRefused]);
    assert_eq!(rig.interest_calls().len(), 1);
}

#[test]
fn interests_follow_what_the_held_trees_read() {
    let mut rig = Rig::new();
    let a1 = surface("a", 1, vec![use_of("u1", "one"), use_of("u2", "two")]);
    let b1 = surface("b", 1, vec![use_of("u1", "one")]);
    rig.put(&composition("one", "1"));
    rig.put(&composition("two", "2"));
    rig.offer(&a1);
    rig.offer(&b1);
    let (one, two) = (comp_address("one"), comp_address("two"));
    // One subscription per address however many surfaces read it.
    let held = rig.interest_calls();
    assert_eq!(held.len(), 2);
    assert!(held.contains(&(true, one.clone())) && held.contains(&(true, two.clone())));

    // Changes and re-applies never resubscribe what is held.
    rig.put(&composition("one", "1b"));
    rig.settle();
    rig.offer(&a1);
    assert_eq!(rig.interest_calls().len(), 2);

    // A new version that stops reading `two` lets it go; `one` is untouched.
    rig.offer(&surface("a", 2, vec![use_of("u1", "one")]));
    let mut expected = held.clone();
    expected.push((false, two.clone()));
    assert_eq!(rig.interest_calls(), expected);

    // A shared address is released only when its last reader goes.
    rig.apply(Change::Delete(surface_address(&a1)));
    assert_eq!(rig.interest_calls().len(), 3);
    rig.apply(Change::Delete(surface_address(&b1)));
    assert_eq!(rig.interest_calls().last(), Some(&(false, one)));
    assert_eq!(rig.interest_calls().len(), 4);
}

#[test]
fn a_surface_that_fails_still_holds_the_interests_it_read() {
    let mut rig = Rig::new();
    let bad = surface("main", 1, vec![use_of("ghost-use", "ghost"), command_button("go", "undeclared")]);
    assert_eq!(codes(&rig.offer(&bad)), vec![Code::UnresolvedUse, Code::UndeclaredCommand]);
    assert_eq!(rig.interest_calls(), vec![(true, comp_address("ghost"))]);

    // No tree yet, still re-resolved when its composition arrives.
    rig.put(&composition("ghost", "boo"));
    assert_eq!(codes(&rig.settle()), vec![Code::UndeclaredCommand]);
    assert!(rig.resolver.tree(&bad.record_key()).is_none());
}

#[test]
fn a_deleted_surface_keeps_its_version_as_a_tombstone() {
    let rig_after_delete = || {
        let mut rig = Rig::new();
        rig.put(&composition("one", "1"));
        let v3 = surface("main", 3, vec![use_of("u", "one")]);
        rig.offer(&v3);
        rig.apply(Change::Delete(surface_address(&v3)));
        let key = v3.record_key();
        assert!(rig.resolver.tree(&key).is_none());
        // The tombstone holds no interest: the one subscription made is released.
        let calls = rig.interest_calls();
        assert_eq!(calls.len(), 2);
        assert!(calls[0].0 && !calls[1].0);
        (rig, key)
    };

    let (mut rig, key) = rig_after_delete();
    assert_eq!(codes(&rig.offer(&surface("main", 1, vec![]))), vec![Code::StaleVersionIgnored]);
    assert!(rig.resolver.tree(&key).is_none());

    let (mut rig, key) = rig_after_delete();
    assert_eq!(codes(&rig.offer(&surface("main", 3, vec![]))), vec![Code::StaleVersionIgnored]);
    assert!(rig.resolver.tree(&key).is_none());

    // A composition change does not bring a tombstone back.
    rig.put(&composition("one", "1b"));
    assert!(rig.settle().is_empty());
    assert!(rig.resolver.tree(&key).is_none());

    let (mut rig, key) = rig_after_delete();
    assert!(rig.offer(&surface("main", 4, vec![])).is_empty());
    assert_eq!(rig.title(&key).as_deref(), Some("main v4"));
}

#[test]
fn intake_lists_each_tree_a_change_replaced_or_dropped_and_not_a_failed_resolve() {
    let mut rig = Rig::new();
    let v1 = surface("main", 1, vec![]);
    let key = v1.record_key();
    let offer = |rig: &mut Rig, document: &SurfaceDocument| {
        let change = Change::Upsert(Entry { address: surface_address(document), record: Record::Surface(document.clone()) });
        rig.resolver.apply(&change, &mut rig.state, &mut rig.ledger).changed
    };
    assert_eq!(offer(&mut rig, &v1), vec![(key.clone(), true)]);
    let bad = surface("main", 2, vec![command_button("go", "undeclared")]);
    assert_eq!(offer(&mut rig, &bad), vec![]);
    assert_eq!(offer(&mut rig, &v1), vec![]);
    let gone = rig.resolver.apply(&Change::Delete(surface_address(&v1)), &mut rig.state, &mut rig.ledger);
    assert_eq!(gone.changed, vec![(key.clone(), false)]);
    let again = rig.resolver.apply(&Change::Delete(surface_address(&v1)), &mut rig.state, &mut rig.ledger);
    assert_eq!(again.changed, vec![]);
}

#[test]
fn forget_releases_the_interests_and_leaves_no_tombstone() {
    let mut rig = Rig::new();
    let with_use = surface("main", 1, vec![use_of("u", "card")]);
    rig.put(&composition("card", "body"));
    rig.offer(&with_use);
    let key = with_use.record_key();
    assert!(rig.resolver.tree(&key).is_some());
    let held = rig.ledger.readers(&Interest::Record(comp_address("card")));
    assert_eq!(held, 1);
    rig.resolver.forget(&key, &mut rig.state, &mut rig.ledger);
    assert!(rig.resolver.tree(&key).is_none());
    assert_eq!(rig.ledger.readers(&Interest::Record(comp_address("card"))), 0);
    // Not a tombstone: the same version is taken again.
    assert!(rig.offer(&with_use).is_empty());
    assert!(rig.resolver.tree(&key).is_some());
}
