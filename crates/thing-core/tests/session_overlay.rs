//! Public BoundTree::with_overlay seam: splicing one core-owned Overlay into a copy of a bound
//! tree, laying it out, rendering it, refusing sentinel dismissals, and rejecting id collisions.

use thing_contract::*;
use thing_core::bind::{Binder, Bound, Field};
use thing_core::command::{Activation, ActivationKind, Commands};
use thing_core::diagnostic::Code;
use thing_core::layout::{LayoutFrame, Metrics, layout};
use thing_core::port::Ledger;
use thing_core::render::{RenderInput, ScrollOffsets, Session, balanced, render};
use thing_core::resolve::{Limits, resolve};
use thing_core::theme::Theme;
use thing_core::time::Timestamp;
use thing_testkit::build::*;
use thing_testkit::ids::SeqIds;
use thing_testkit::measure::FixedMeasure;
use thing_testkit::mem_state::MemState;

const PROVIDER: &str = "provider.session";

fn select_node(id: &str) -> Node {
    Node::Select(SelectNode {
        common: common(id),
        options: OptionList::Literal(LiteralOptions {
            options: vec![
                SelectOption { value: "a".into(), label: "Alpha".into() },
                SelectOption { value: "b".into(), label: "Beta".into() },
            ],
        }),
        value: record_bind(path(&["Choice"]), None),
        on_change: command("choose"),
    })
}

fn sample_surface() -> SurfaceDocument {
    let root = boxed("root", vec![select_node("pick"), boxed("save", vec![text("save-label", "Save")])]);
    SurfaceDocument {
        provider_id: ProviderId::new(PROVIDER),
        label: seg("main"),
        version: ver(1),
        title: "session-test".into(),
        root,
        commands: vec![CommandDecl {
            id: CommandId::new("choose"),
            payload_schema: SchemaId::new("gamecult.thing.test.choose.v1"),
            captures: vec![],
            confirm: None,
        }],
        shortcuts: vec![],
    }
}

fn test_overlay(owner: &str, scroll_id: &str, row_id: &str, text_id: &str) -> (OverlayNode, Vec<(NodeId, String)>) {
    let text_node = Node::Text(TextNode {
        common: common(text_id),
        content: lit_text(""),
        style_token: "thing.text".into(),
        wrap: false,
        max_lines: None,
        selectable: false,
        axes: vec![],
        features: vec![],
        palette: None,
    });
    let row_box = Node::Box(BoxNode {
        common: common(row_id),
        style: BoxStyle {
            size: size2(Dimension::Percent(Scalar { value: 100.0 }), Dimension::Content),
            min_size: size2(px(0.0), px(16.0)),
            ..style()
        },
        paint: plain_paint(),
        role: Role::ListItem,
        children: vec![text_node],
        on_pointer: None,
        on_wheel: None,
    });
    let scroll_box = Node::Box(BoxNode {
        common: common(scroll_id),
        style: BoxStyle {
            size: size2(Dimension::Percent(Scalar { value: 100.0 }), px(24.0)),
            overflow: Overflow::Scroll,
            ..style()
        },
        paint: Paint {
            background: Some(solid(ColorRef::Token(ThemeToken { name: "thing.surface".into() }))),
            border: None,
            radii: radii(0.0),
            shadow: None,
        },
        role: Role::List,
        children: vec![row_box],
        on_pointer: None,
        on_wheel: None,
    });
    let overlay = OverlayNode {
        common: common(&format!("{owner}/session/0")),
        anchor: Anchor::Node(AnchorNode { node: nid(owner) }),
        modal: false,
        dismiss: CommandRef::Param(param("__session_dismiss")),
        children: vec![scroll_box],
    };
    (overlay, vec![(nid(text_id), "Alpha".into())])
}

#[test]
fn with_overlay_splices_for_layout_and_render_without_mutating_binder_or_resolved() {
    let document = sample_surface();
    let mut state = MemState::new();
    let limits = Limits::default();
    let resolved = resolve(&document, &state, &limits).tree.expect("resolves");
    let mut binder = Binder::new(limits);
    let mut ledger = Ledger::new();
    binder.bind(resolved, &mut state, &mut ledger);
    let bound = binder.tree(&document.record_key()).expect("bound");
    assert!(bound.session_overlay().is_none());

    let (overlay, texts) = test_overlay("pick", "pick/session/1", "pick/session/2", "pick/session/3");
    let spliced = bound.with_overlay(overlay.clone(), texts).expect("no id collisions");

    // Binder's tree and ResolvedTree stay untouched.
    assert!(bound.session_overlay().is_none());
    assert!(bound.locate(&nid("pick/session/0")).is_none());
    assert_eq!(spliced.session_overlay(), Some(&overlay));
    assert_eq!(spliced.resolved(), bound.resolved());
    assert!(spliced.index().contains_key(&nid("pick/session/0")));
    assert_eq!(spliced.value(&nid("pick/session/3"), Field::Content), Some(&Bound::Text("Alpha".into())));

    // Layout and render agree on the spliced overlay nodes and Placed rects.
    let frame = LayoutFrame { viewport: (400.0, 300.0), scale: 1.0, metrics: Metrics::Pixels };
    let mut measure = FixedMeasure::pixels();
    let laid = layout(&spliced, &frame, &mut measure).expect("lays out");
    assert!(laid.diagnostics.is_empty(), "{:?}", laid.diagnostics);

    let scroll = ScrollOffsets::default();
    let theme = Theme::std();
    let input = RenderInput { scale: 1.0, metrics: Metrics::Pixels, viewport: (400.0, 300.0), scroll: &scroll, theme: &theme, session: Session::EMPTY };
    let rendered = render(&spliced, &laid, &input, &mut measure);
    assert!(rendered.diagnostics.is_empty(), "{:?}", rendered.diagnostics);
    assert!(balanced(&rendered.ir));

    for id in ["pick/session/0", "pick/session/1", "pick/session/2", "pick/session/3"] {
        let laid_node = laid.nodes.iter().find(|n| n.id.as_str() == id).unwrap_or_else(|| panic!("missing laid {id}"));
        let placed = rendered.placed.iter().find(|p| p.id.as_str() == id).unwrap_or_else(|| panic!("missing placed {id}"));
        assert_eq!(placed.rect, laid_node.rect, "rect agrees for {id}");
        assert!(placed.visible.is_some(), "visible placed rect for {id}");
    }

    // Sentinel CommandRef::Param("__session_dismiss") is refused by Commands::activate.
    let mut commands = Commands::new("renderer.test", 15_000, 500);
    let mut drafts = thing_core::input::Drafts::new();
    let said = commands.activate(
        Activation { node: nid("pick/session/0"), kind: ActivationKind::Press },
        &spliced,
        &mut drafts,
        Timestamp(0),
        &mut SeqIds::new(),
        &mut state,
        &mut ledger,
    );
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].code, Code::ActivationRefused);
    assert!(commands.take_outbound().is_empty());
}

#[test]
fn with_overlay_rejects_colliding_and_duplicate_node_ids() {
    let document = sample_surface();
    let mut state = MemState::new();
    let limits = Limits::default();
    let resolved = resolve(&document, &state, &limits).tree.expect("resolves");
    let mut binder = Binder::new(limits);
    binder.bind(resolved, &mut state, &mut Ledger::new());
    let bound = binder.tree(&document.record_key()).expect("bound");

    // Collides with existing document node id "save".
    let (colliding, texts) = test_overlay("pick", "save", "pick/session/2", "pick/session/3");
    assert_eq!(bound.with_overlay(colliding, texts), Err(nid("save")));
    assert!(bound.session_overlay().is_none());

    // Duplicate id inside the overlay itself.
    let (dup_inner, texts) = test_overlay("pick", "pick/session/1", "pick/session/1", "pick/session/3");
    assert_eq!(bound.with_overlay(dup_inner, texts), Err(nid("pick/session/1")));
    assert!(bound.session_overlay().is_none());
}
