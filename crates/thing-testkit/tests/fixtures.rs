//! The committed fixture stores: they open through the contract, the builders reproduce them
//! byte for byte, and each holds the shapes its row of the fixture table names.
//! `THING_BLESS=1` on this test rewrites them; any other run compares.

use cultcache_rs::{
    CultCacheEnvelope, PayloadTooDeep, SingleFileMessagePackBackingStore, check_payload_depth,
    resolve_schema_entry,
};
use thing_contract::*;
use thing_testkit::fixture::{Fixture, FixtureSet};
use thing_testkit::golden;
use thing_testkit::mem_state::MemState;
use thing_testkit::store;
use thing_core::port::{Address, Lookup, StatePort};

fn load(fixture: Fixture) -> FixtureSet {
    fixture.load()
}

#[test]
fn every_fixture_round_trips_through_the_contract() {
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
            assert_eq!(rmp_serde::to_vec(surface).unwrap(), payload(SurfaceDocument::TYPE, surface.record_key()));
        }
        for composition in &loaded.compositions {
            let key = composition.record_key();
            assert_eq!(rmp_serde::to_vec(composition).unwrap(), payload(CompositionDocument::TYPE, key));
        }
        for catalog in &loaded.catalogs {
            assert_eq!(rmp_serde::to_vec(catalog).unwrap(), payload(AssetCatalog::TYPE, catalog.record_key()));
        }
        for invocation in &loaded.invocations {
            let key = invocation.record_key();
            assert_eq!(rmp_serde::to_vec(invocation).unwrap(), payload(CommandInvocation::TYPE, key));
        }
        for result in &loaded.results {
            assert_eq!(rmp_serde::to_vec(result).unwrap(), payload(CommandResult::TYPE, result.record_key()));
        }
        assert_eq!(
            stored.len(),
            loaded.document_count(),
            "{}: the store holds the documents and nothing else",
            fixture.file_name()
        );
        // Persisted .cc store catalog must stamp gamecult.thing3.surface.v1 schemaVersion on disk.
        assert!(
            committed.windows(b"gamecult.thing3.surface.v1".len()).any(|w| w == b"gamecult.thing3.surface.v1"),
            "{}: on-disk bytes must carry gamecult.thing3.surface.v1",
            fixture.file_name()
        );
        let cat_dir = std::env::temp_dir().join(format!("thing-fixture-cat-{}-{}", std::process::id(), fixture.file_name()));
        std::fs::create_dir_all(&cat_dir).unwrap();
        let cat_copy = cat_dir.join(fixture.file_name());
        std::fs::write(&cat_copy, &committed).unwrap();
        let catalog = SingleFileMessagePackBackingStore::new(&cat_copy).pull_schema_catalog().unwrap();
        let _ = std::fs::remove_dir_all(&cat_dir);
        assert_eq!(
            resolve_schema_entry(&catalog, SurfaceDocument::TYPE).unwrap().schema_version,
            "gamecult.thing3.surface.v1",
            "{}: catalog surface schemaVersion",
            fixture.file_name()
        );
        if !loaded.compositions.is_empty() {
            assert!(
                committed.windows(b"gamecult.thing3.composition.v1".len()).any(|w| w == b"gamecult.thing3.composition.v1"),
                "{}: on-disk bytes must carry gamecult.thing3.composition.v1",
                fixture.file_name()
            );
            assert_eq!(
                resolve_schema_entry(&catalog, CompositionDocument::TYPE).unwrap().schema_version,
                "gamecult.thing3.composition.v1",
                "{}: catalog composition schemaVersion",
                fixture.file_name()
            );
        }
    }
    // The payload one Box level past f11's chain is a raw file, not a store.
    assert_eq!(Fixture::write_deep_refused(), Fixture::deep_refused_payload());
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
    let ValString::Bind(bind) = &load.content else { panic!("Text is not bound") };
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
    let [std_stat, outer] = box_children(&surface.root) else { panic!("two Uses expected") };
    let Node::Use(std_stat) = std_stat else { panic!("not a Use") };
    assert_eq!((std_stat.composition.publisher.as_str(), std_stat.composition.name.as_str()), ("thing.std", "stat"));
    let Node::Use(outer) = outer else { panic!("not a Use") };
    assert_eq!(outer.composition.publisher, set.compositions[0].publisher);
    assert_eq!(outer.composition.name, set.compositions[0].name);
    assert_eq!(outer.composition.version, set.compositions[0].version);

    let arms: Vec<&str> = outer
        .args
        .iter()
        .map(|arg| match &*arg.value {
            ArgValue::Text(_) => "text",
            ArgValue::Number(_) => "number",
            ArgValue::Bool(_) => "bool",
            ArgValue::Bind(_) => "bind",
            ArgValue::Collection(_) => "collection",
            ArgValue::Command(_) => "command",
            ArgValue::Slot(_) => "slot",
            ArgValue::Color(_) => "color",
            ArgValue::Dimension(_) => "dimension",
            ArgValue::Opacity(_) => "opacity",
        })
        .collect();
    assert_eq!(arms, ["text", "number", "bool", "bind", "collection", "command", "slot"]);

    // The slot holds a second Use of the same composition: two levels.
    let ArgValue::Slot(slot) = &*outer.args[6].value else { unreachable!() };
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

    // The composition emits `shared-id`, which expands to `dup-use/shared-id`: the surface authors that id.
    let dup = by("duplicate-id");
    let children = box_children(&dup.root);
    assert!(children.iter().any(|node| matches!(node, Node::Text(text) if text.common.id.as_str() == "dup-use/shared-id")));
    let Node::Use(used) = &children[0] else { panic!("not a Use") };
    let composition = set.compositions.iter().find(|composition| composition.name == used.composition.name).unwrap();
    assert!(box_children(&composition.body).iter().any(|node| matches!(node, Node::Text(text) if text.common.id.as_str() == "shared-id")));

    // The unresolved Use names a composition no document holds.
    let Node::Use(ghost) = &box_children(&by("unresolved-use").root)[0] else { panic!("not a Use") };
    assert!(set.compositions.iter().all(|composition| composition.name != ghost.composition.name));

    // The Bind names a schema none of the fixtures use for state.
    let Node::Text(text) = &box_children(&by("schema-mismatch").root)[0] else { panic!("not a Text") };
    let ValString::Bind(Bind { source: StateSource::Record(state), .. }) = &text.content else {
        panic!("Text is not bound to a record")
    };
    let f01 = load(Fixture::F01SwarmDashboard);
    let Node::Box(root) = &f01.surfaces[0].root else { unreachable!() };
    let Node::Text(f01_text) = &root.children[0] else { unreachable!() };
    let ValString::Bind(Bind { source: StateSource::Record(f01_state), .. }) = &f01_text.content else { unreachable!() };
    assert_ne!(state.schema, f01_state.schema);
}

#[test]
fn a_state_holds_every_fixture_document_under_its_publisher() {
    let state = MemState::from_fixture(Fixture::F09CompositionStack);
    let set = load(Fixture::F09CompositionStack);
    let at = Address {
        provider: set.compositions[0].publisher.clone(),
        schema: CompositionDocument::SCHEMA_NAME.into(),
        key: set.compositions[0].record_key(),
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

fn arm(node: &Node) -> &'static str {
    match node {
        Node::Box(_) => "Box",
        Node::Text(_) => "Text",
        Node::Image(_) => "Image",
        Node::Button(_) => "Button",
        Node::Toggle(_) => "Toggle",
        Node::Slider(_) => "Slider",
        Node::TextInput(_) => "TextInput",
        Node::Select(_) => "Select",
        Node::Repeat(_) => "Repeat",
        Node::Overlay(_) => "Overlay",
        Node::Plot(_) => "Plot",
        Node::Embed(_) => "Embed",
        Node::Use(_) => "Use",
        Node::Slot(_) => "Slot",
        Node::Path(_) => "Path",
    }
}

// The fourteen arms the fixtures place; the Slot stands in f09's composition body.
const ALL_ARMS: [&str; 14] = [
    "Box", "Button", "Embed", "Image", "Overlay", "Plot", "Repeat", "Select", "Slider", "Slot", "Text", "TextInput",
    "Toggle", "Use",
];

/// Every node under `node`, itself first, through every child position the union has.
fn walk<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
    out.push(node);
    match node {
        Node::Box(node) => node.children.iter().for_each(|child| walk(child, out)),
        Node::Button(node) => node.content.iter().for_each(|child| walk(child, out)),
        Node::Repeat(node) => walk(&node.template, out),
        Node::Overlay(node) => node.children.iter().for_each(|child| walk(child, out)),
        Node::Use(node) => {
            for arg in &node.args {
                if let ArgValue::Slot(slot) = &*arg.value {
                    slot.nodes.iter().for_each(|child| walk(child, out));
                }
            }
        }
        _ => {}
    }
}

fn nodes(set: &FixtureSet) -> Vec<&Node> {
    let mut out = Vec::new();
    set.surfaces.iter().for_each(|surface| walk(&surface.root, &mut out));
    set.compositions.iter().for_each(|composition| walk(&composition.body, &mut out));
    out
}

fn arms_of(fixture: Fixture) -> std::collections::BTreeSet<&'static str> {
    nodes(&load(fixture)).into_iter().map(arm).collect()
}

fn holds(fixture: Fixture, wanted: &[&str]) {
    let arms = arms_of(fixture);
    for name in wanted {
        assert!(arms.contains(name), "{}: no {name} node", fixture.file_name());
    }
}

#[test]
fn the_twelve_fixtures_cover_all_fourteen_node_arms() {
    let mut covered = std::collections::BTreeSet::new();
    for fixture in Fixture::ALL {
        covered.extend(arms_of(fixture));
    }
    assert_eq!(covered.into_iter().collect::<Vec<_>>(), ALL_ARMS);

    holds(Fixture::F02LoginEffect, &["TextInput", "Button"]);
    holds(Fixture::F03InputTarget, &["Image", "Box", "Text"]);
    holds(Fixture::F04Form, &["Toggle", "Slider", "Select", "TextInput"]);
    holds(Fixture::F05ModalOverlay, &["Overlay", "Button"]);
    holds(Fixture::F06ScrollList, &["Box", "Repeat"]);
    holds(Fixture::F07Plot, &["Plot"]);
    holds(Fixture::F08EmbedViewport, &["Embed", "Text"]);
    holds(Fixture::F11Deep, &["Box"]);
    holds(Fixture::F12TextEdge, &["Text"]);
}

fn single_surface(fixture: Fixture) -> (FixtureSet, SurfaceDocument) {
    let set = load(fixture);
    assert_eq!(set.surfaces.len(), 1, "{}", fixture.file_name());
    let surface = set.surfaces[0].clone();
    (set, surface)
}

#[test]
fn f02_completes_with_an_external_step_whose_resume_command_the_surface_declares() {
    let (set, surface) = single_surface(Fixture::F02LoginEffect);
    let [invocation] = &set.invocations[..] else { panic!("one invocation expected") };
    assert_eq!(invocation.surface_key, surface.record_key());
    assert!(commands_declared(&surface).contains(&invocation.command.as_str()));
    let decl = surface.commands.iter().find(|decl| decl.id == invocation.command).unwrap();
    assert_eq!(decl.captures.len(), 1);
    assert_eq!(invocation.captured.len(), 1);
    assert_eq!(invocation.captured[0].node, decl.captures[0]);

    let [pending, completed] = &set.results[..] else { panic!("two results expected") };
    assert!(pending.seq().get() < completed.seq().get(), "Pending precedes Completed in seq");
    assert!(matches!(pending.outcome(), Outcome::Pending(_)));
    let Outcome::Completed(done) = completed.outcome() else { panic!("not Completed") };
    let Some(Effect::OpenExternal(external)) = &done.effect else { panic!("not OpenExternal") };
    let CommandRef::Id(resume) = &external.resume else { panic!("resume is not a command id") };
    assert!(commands_declared(&surface).contains(&resume.id.as_str()), "the resume command is declared");
    for result in &set.results {
        assert_eq!(result.invocation_id(), invocation.invocation_id);
    }
}

#[test]
fn f03_places_an_absolute_target_over_an_image_from_its_catalog() {
    let (set, surface) = single_surface(Fixture::F03InputTarget);
    let root_children = box_children(&surface.root);
    let Node::Image(image) = &root_children[0] else { panic!("the Image comes first") };
    let [catalog] = &set.catalogs[..] else { panic!("one catalog expected") };
    assert_eq!(catalog.catalog_id.as_str(), image.catalog);
    assert!(catalog.assets.iter().any(|asset| asset.id == image.asset), "the catalog holds the asset");

    let Node::Box(target) = &root_children[1] else { panic!("the target Box follows the Image") };
    assert_eq!(target.style.position, Position::Absolute);
    assert!(target.style.inset.top.is_some());
    assert!(target.style.inset.left.is_some());
    let Node::Text(label) = &target.children[0] else { panic!("not a Text") };
    assert!(matches!(label.content, ValString::Bind(_)), "the label is bound");
}

#[test]
fn f04_one_command_captures_all_four_inputs_and_clears_drafts() {
    let (set, surface) = single_surface(Fixture::F04Form);
    let [save] = &surface.commands[..] else { panic!("one command expected") };
    let inputs: Vec<&str> = nodes(&set)
        .into_iter()
        .filter(|node| matches!(node, Node::Toggle(_) | Node::Slider(_) | Node::Select(_) | Node::TextInput(_)))
        .map(|node| match node {
            Node::Toggle(node) => node.common.id.as_str(),
            Node::Slider(node) => node.common.id.as_str(),
            Node::Select(node) => node.common.id.as_str(),
            Node::TextInput(node) => node.common.id.as_str(),
            _ => unreachable!(),
        })
        .collect();
    let captures: Vec<&str> = save.captures.iter().map(String::as_str).collect();
    assert_eq!(captures, inputs);

    let [invocation] = &set.invocations[..] else { panic!("one invocation expected") };
    let carried: Vec<&str> = invocation.captured.iter().map(|input| input.node.as_str()).collect();
    assert_eq!(carried, captures);
    let [result] = &set.results[..] else { panic!("one result expected") };
    assert!(matches!(result.outcome(), Outcome::Completed(done) if done.clear_drafts));

    let kinds: Vec<&InputKind> = nodes(&set)
        .into_iter()
        .filter_map(|node| if let Node::TextInput(input) = node { Some(&input.input_kind) } else { None })
        .collect();
    assert_eq!(kinds, [&InputKind::Number]);
    let options = nodes(&set).into_iter().find_map(|node| if let Node::Select(select) = node { Some(select) } else { None });
    assert!(matches!(&options.unwrap().options, OptionList::Literal(literal) if literal.options.len() == 2));
}

#[test]
fn f05_is_a_modal_viewport_overlay_with_two_focusable_controls_and_a_declared_dismiss() {
    let (set, surface) = single_surface(Fixture::F05ModalOverlay);
    let all = nodes(&set);
    let Some(Node::Overlay(overlay)) = all.iter().copied().find(|node| matches!(node, Node::Overlay(_))) else {
        panic!("no Overlay")
    };
    assert_eq!(overlay.anchor, Anchor::Viewport);
    assert!(overlay.modal);
    let CommandRef::Id(dismiss) = &overlay.dismiss else { panic!("dismiss is not a command id") };
    assert!(commands_declared(&surface).contains(&dismiss.id.as_str()));
    let mut inside = Vec::new();
    overlay.children.iter().for_each(|child| walk(child, &mut inside));
    assert_eq!(inside.iter().filter(|node| matches!(node, Node::Button(_))).count(), 2);
}

#[test]
fn f06_scrolls_a_repeat_over_a_records_prefix() {
    let (_, surface) = single_surface(Fixture::F06ScrollList);
    let Node::Box(root) = &surface.root else { panic!("root is not a Box") };
    assert_eq!(root.style.overflow, Overflow::Scroll);
    let [Node::Repeat(items)] = &root.children[..] else { panic!("one Repeat expected") };
    assert!(matches!(&items.collection, CollectionSource::Records(records) if !records.key_prefix.is_empty()));
    assert_eq!(items.key_member, thing_testkit::build::path(&["Id"]));
}

#[test]
fn f07_plots_each_mark_over_a_bound_series() {
    let (set, _) = single_surface(Fixture::F07Plot);
    let marks: Vec<&PlotMark> = nodes(&set)
        .into_iter()
        .filter_map(|node| if let Node::Plot(plot) = node { Some(&plot.mark) } else { None })
        .collect();
    assert_eq!(marks, [&PlotMark::Line, &PlotMark::Bar, &PlotMark::Area]);
    for node in nodes(&set) {
        if let Node::Plot(plot) = node {
            assert!(matches!(plot.series.source, StateSource::Record(_)));
        }
    }
}

#[test]
fn f08_embeds_a_fixed_size_leaf_among_siblings() {
    let (_, surface) = single_surface(Fixture::F08EmbedViewport);
    let children = box_children(&surface.root);
    assert!(children.len() >= 3);
    let embeds: Vec<&EmbedNode> = children.iter().filter_map(|node| if let Node::Embed(e) = node { Some(e) } else { None }).collect();
    let [embed] = &embeds[..] else { panic!("one Embed expected") };
    assert!(embed.width.get() > 0.0 && embed.height.get() > 0.0);
    assert!(children.iter().any(|node| matches!(node, Node::Text(_))), "siblings around the Embed");
}

#[test]
fn f11_is_the_deepest_chain_the_bound_admits_and_one_more_level_is_refused() {
    let set = load(Fixture::F11Deep);
    assert_eq!(set.surfaces.len(), 1);
    let surface = &set.surfaces[0];
    let cache = Fixture::F11Deep.open();
    let stored = cache.snapshot_envelopes();
    assert_eq!(stored.len(), 1);
    // The committed surface passes CultCache's own check and decodes to the built chain.
    assert_eq!(check_payload_depth(&stored[0].payload), Ok(()));
    assert_eq!(rmp_serde::to_vec(surface).unwrap(), stored[0].payload);
    let levels = {
        let mut levels = 0;
        let mut node = &surface.root;
        while let Node::Box(boxed) = node {
            levels += 1;
            match boxed.children.first() {
                Some(child) => node = child,
                None => break,
            }
        }
        levels
    };
    assert!(levels > 1, "a chain, not one Box");
    let surface_key = surface.record_key();
    drop(set);

    // One Box level deeper is refused by the check, naming depth 257, and by CultCache.
    let refused = golden::read(&Fixture::dir(), Fixture::DEEP_REFUSED);
    assert_eq!(refused, Fixture::deep_refused_payload());
    assert_eq!(check_payload_depth(&refused), Err(PayloadTooDeep { depth: 257, limit: 256 }));
    let mut cache = store::memory();
    let envelope = CultCacheEnvelope {
        key: surface_key.clone(),
        r#type: SurfaceDocument::TYPE.into(),
        payload: refused,
        stored_at: store::PINNED_CLOCK.into(),
        schema_id: Some(SurfaceDocument::SCHEMA_NAME.into()),
    };
    let error = cache.put_raw_envelope(envelope).unwrap_err();
    assert!(error.downcast_ref::<PayloadTooDeep>().is_some(), "{error:#}");
    assert!(cache.get::<SurfaceDocument>(&surface_key).unwrap().is_none());
}

#[test]
fn f12_holds_each_text_edge_case_as_its_own_node() {
    let (set, _) = single_surface(Fixture::F12TextEdge);
    let texts: Vec<(&str, &str)> = nodes(&set)
        .into_iter()
        .filter_map(|node| match node {
            Node::Text(text) => match &text.content {
                ValString::Const(literal) => Some((text.common.id.as_str(), literal.value.as_str())),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let ids: Vec<&str> = texts.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, ["bidi", "cjk", "combining", "emoji-zwj", "long-wrap"]);
    let content = |id: &str| texts.iter().find(|(name, _)| *name == id).unwrap().1;
    assert!(content("bidi").chars().any(|c| ('\u{590}'..='\u{6ff}').contains(&c)) && content("bidi").is_ascii() == false);
    assert!(content("bidi").contains("Hello"));
    assert!(content("cjk").chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)));
    assert!(content("combining").chars().any(|c| ('\u{300}'..='\u{36f}').contains(&c)));
    assert!(content("emoji-zwj").contains('\u{200d}'));
    assert!(content("long-wrap").len() > 400);
}
