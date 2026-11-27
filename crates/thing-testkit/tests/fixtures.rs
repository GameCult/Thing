//! The committed fixture stores: they open through the contract, the builders reproduce them
//! byte for byte, and each holds the shapes its row of the fixture table names.
//! `THING_BLESS=1` on this test rewrites them; any other run compares.

use thing_contract::*;
use thing_testkit::fixture::{Fixture, FixtureSet};
use thing_testkit::mem_state::MemState;
use thing_core::port::{Address, Lookup, StatePort};

/// Decoding runs on a 16 MiB thread until the workspace pin of cultcache-rs carries
/// decode-stack-safety.
fn on_big_stack<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new().stack_size(16 * 1024 * 1024).spawn(work).unwrap().join().unwrap()
}

fn load(fixture: Fixture) -> FixtureSet {
    on_big_stack(move || fixture.load())
}

#[test]
fn every_fixture_round_trips_through_the_contract() {
    on_big_stack(|| {
        for fixture in Fixture::ALL {
            // The builders reproduce the committed file byte for byte (or bless it).
            let committed = fixture.write();
            assert_eq!(committed, std::fs::read(Fixture::dir().join(fixture.file_name())).unwrap());
            assert!(!committed.is_empty());
            let built = fixture.build();
            let loaded = fixture.load();
            assert_eq!(loaded, built, "{}: the store decodes to the built documents", fixture.file_name());

            // Each record re-encodes to its stored payload.
            let cache = fixture.open();
            let stored = cache.snapshot_envelopes();
            let payload = |kind: &str, key: String| {
                stored.iter().find(|envelope| envelope.r#type == kind && envelope.key == key).unwrap().payload.clone()
            };
            for surface in &loaded.surfaces {
                assert_eq!(rmp_serde::to_vec(surface).unwrap(), payload("gamecult.thing.surface", surface.record_key()));
            }
            for composition in &loaded.compositions {
                let key = composition.record_key();
                assert_eq!(rmp_serde::to_vec(composition).unwrap(), payload("gamecult.thing.composition", key));
            }
            assert_eq!(
                stored.len(),
                loaded.surfaces.len() + loaded.compositions.len() + loaded.catalogs.len(),
                "{}: the store holds the documents and nothing else",
                fixture.file_name()
            );
        }
    });
}

fn commands_declared(surface: &SurfaceDocument) -> Vec<&str> {
    surface.commands.iter().map(|decl| decl.id.as_str()).collect()
}

fn box_children(node: &Node) -> &[Node] {
    match node {
        Node::Box(node) => &node.children,
        other => panic!("not a Box: {other:?}"),
    }
}

#[test]
fn f01_is_the_swarm_dashboard() {
    let set = load(Fixture::F01SwarmDashboard);
    assert_eq!(set.surfaces.len(), 1);
    let surface = &set.surfaces[0];
    let Node::Box(root) = &surface.root else { panic!("root is not a Box") };
    assert_eq!(root.style.display, Display::Grid);
    let [load, minds, restart] = &root.children[..] else { panic!("three children expected") };

    let Node::Text(load) = load else { panic!("not a Text") };
    let TextSource::Bound(bind) = &load.content else { panic!("Text is not bound") };
    assert!(matches!(bind.format, Some(Format::Number(_))));

    let Node::Repeat(minds) = minds else { panic!("not a Repeat") };
    assert!(matches!(minds.collection, CollectionSource::Records(_)));

    let Node::Button(restart) = restart else { panic!("not a Button") };
    let CommandRef::Id(command) = &restart.on_activate else { panic!("not a command id") };
    assert_eq!(commands_declared(surface), [command.id.as_str()]);
}

#[test]
fn f09_stacks_compositions_with_every_argument_arm() {
    let set = load(Fixture::F09CompositionStack);
    assert_eq!((set.surfaces.len(), set.compositions.len()), (1, 1));
    let surface = &set.surfaces[0];
    let [outer] = box_children(&surface.root) else { panic!("one Use expected") };
    let Node::Use(outer) = outer else { panic!("not a Use") };
    assert_eq!(outer.composition.publisher, set.compositions[0].publisher);
    assert_eq!(outer.composition.name, set.compositions[0].name);
    assert_eq!(outer.composition.version, set.compositions[0].version);

    let arms: Vec<&str> = outer
        .args
        .iter()
        .map(|arg| match arg.value {
            ArgValue::Text(_) => "text",
            ArgValue::Number(_) => "number",
            ArgValue::Bool(_) => "bool",
            ArgValue::Bind(_) => "bind",
            ArgValue::Collection(_) => "collection",
            ArgValue::Command(_) => "command",
            ArgValue::Slot(_) => "slot",
        })
        .collect();
    assert_eq!(arms, ["text", "number", "bool", "bind", "collection", "command", "slot"]);

    // The slot holds a second Use of the same composition: two levels.
    let ArgValue::Slot(slot) = &outer.args[6].value else { unreachable!() };
    assert!(slot.nodes.iter().any(|node| matches!(node, Node::Use(inner) if inner.composition == outer.composition)));
}

#[test]
fn f10_holds_exactly_the_four_hostile_surfaces() {
    let set = load(Fixture::F10Hostile);
    let labels: Vec<&str> = set.surfaces.iter().map(|surface| surface.label.as_str()).collect();
    assert_eq!(labels, ["duplicate-id", "schema-mismatch", "undeclared-command", "unresolved-use"]);

    let by = |label: &str| set.surfaces.iter().find(|surface| surface.label.as_str() == label).unwrap();

    let undeclared = by("undeclared-command");
    let Node::Button(button) = &box_children(&undeclared.root)[0] else { panic!("not a Button") };
    let CommandRef::Id(command) = &button.on_activate else { panic!("not a command id") };
    assert!(!commands_declared(undeclared).contains(&command.id.as_str()));

    // The surface uses `shared-id` and so does the composition its Use expands to.
    let dup = by("duplicate-id");
    let children = box_children(&dup.root);
    assert!(children.iter().any(|node| matches!(node, Node::Text(text) if text.common.id.as_str() == "shared-id")));
    let Node::Use(used) = &children[0] else { panic!("not a Use") };
    let composition = set.compositions.iter().find(|composition| composition.name == used.composition.name).unwrap();
    assert!(box_children(&composition.body).iter().any(|node| matches!(node, Node::Text(text) if text.common.id.as_str() == "shared-id")));

    // The unresolved Use names a composition no document holds.
    let Node::Use(ghost) = &box_children(&by("unresolved-use").root)[0] else { panic!("not a Use") };
    assert!(set.compositions.iter().all(|composition| composition.name != ghost.composition.name));

    // The Bind names a schema none of the fixtures use for state.
    let Node::Text(text) = &box_children(&by("schema-mismatch").root)[0] else { panic!("not a Text") };
    let TextSource::Bound(Bind { source: StateSource::Record(state), .. }) = &text.content else {
        panic!("Text is not bound to a record")
    };
    let f01 = load(Fixture::F01SwarmDashboard);
    let Node::Box(root) = &f01.surfaces[0].root else { unreachable!() };
    let Node::Text(f01_text) = &root.children[0] else { unreachable!() };
    let TextSource::Bound(Bind { source: StateSource::Record(f01_state), .. }) = &f01_text.content else { unreachable!() };
    assert_ne!(state.schema, f01_state.schema);
}

#[test]
fn a_state_holds_every_fixture_document_under_its_publisher() {
    let state = on_big_stack(|| MemState::from_fixture(Fixture::F09CompositionStack));
    let set = load(Fixture::F09CompositionStack);
    let at = Address {
        provider: ProviderId::new(set.compositions[0].publisher.clone()),
        schema: SchemaId::new("gamecult.thing.composition.v1"),
        key: RecordKey::new(set.compositions[0].record_key()),
    };
    assert!(matches!(state.read(&at), Lookup::Present(_)));
}

#[test]
fn loading_a_fixture_writes_nothing_in_the_fixtures_directory() {
    let listing = || {
        let mut names: Vec<_> = std::fs::read_dir(Fixture::dir())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    let before = listing();
    // Restores the directory's permissions even when the test panics.
    struct Restore(std::fs::Permissions);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(Fixture::dir(), self.0.clone());
        }
    }
    let mut permissions = std::fs::metadata(Fixture::dir()).unwrap().permissions();
    let _restore = Restore(permissions.clone());
    permissions.set_readonly(true);
    std::fs::set_permissions(Fixture::dir(), permissions).unwrap();
    for fixture in Fixture::ALL {
        load(fixture);
    }
    assert_eq!(listing(), before);
}
