//! Pointer input: a press, a drag and a wheel reach the node the user saw drawn, in Pixels (at several
//! scales) and in Cells, and end in the one activation primitive, in drafts or in scroll offsets.
//! Hit-testing reads the geometry render placed, so every test derives its points from `Placed`
//! and never from authored numbers. These tests live in the crate because `Input`, `Seen` and `Owners`
//! are not public; for the same reason they cannot use `thing-testkit`'s state port (its types name the
//! library build of this crate, not this test build), so `Port`, `Counter` and `Boxes` below are the three
//! small doubles they need. The contract documents they press are `tests/support`, shared with the host tests.

use std::collections::{HashMap, HashSet};

use thing_contract::*;
use thing_testkit::build::*;

use super::hit::{Reach, Target, reach, target};
use super::pointer::{Owners, Seen};
use super::{Drafts, Input, InputEvent, Key, Modifiers, PointerButton, WheelUnit};
use crate::bind::{Binder, BoundTree, Instance};
use crate::command::Commands;
use crate::diagnostic::{Code, Diagnostic};
use crate::layout::{Constraint, LaidTree, LayoutFrame, Leaf, Measure, Rect, TextLayout, TextRequest, layout};
use crate::port::{Address, Change, Entry, IdSource, Interest, Ledger, Lookup, Prefix, Record, StatePort, StateValue, SubscriptionId};
use crate::render::{RenderInput, Rendered, ScrollOffsets, Session, render};
use crate::resolve::{Limits, resolve};
use crate::theme::Theme;
use crate::time::Timestamp;

#[path = "../../tests/support/mod.rs"]
mod support;
use support::*;

/// Records by address, the interests asked of the port and the changes queued for a drain.
#[derive(Clone, Default)]
struct Port {
    records: HashMap<Address, Entry>,
    interests: Vec<(SubscriptionId, Interest)>,
    queue: Vec<Change>,
}

impl Port {
    fn new() -> Self {
        Self::default()
    }

    fn put(&mut self, provider: &str, document: &SurfaceDocument) {
        let address = Address { provider: provider.into(), schema: SurfaceDocument::SCHEMA_NAME.into(), key: document.record_key() };
        self.records.insert(address.clone(), Entry { address, record: Record::Surface(document.clone()) });
    }

    fn put_item(&mut self, provider: &str, id: &str, title: &str) {
        let address = Address { provider: provider.into(), schema: "gamecult.thing3.test.item.v1".into(), key: id.into() };
        let value = StateValue::Record(vec![("Id".into(), StateValue::Text(id.into())), ("Title".into(), StateValue::Text(title.into()))]);
        let record = Record::State { schema: address.schema.clone(), value };
        self.records.insert(address.clone(), Entry { address, record });
    }
}

impl StatePort for Port {
    fn read(&self, address: &Address) -> Lookup {
        self.records.get(address).map_or(Lookup::Absent, |entry| Lookup::Present(entry.clone()))
    }

    fn list(&self, prefix: &Prefix) -> Vec<Lookup> {
        let mut held: Vec<_> = self.records.values().filter(|entry| prefix.matches(&entry.address)).collect();
        held.sort_by(|a, b| a.address.key.as_str().cmp(b.address.key.as_str()));
        held.into_iter().map(|entry| Lookup::Present(entry.clone())).collect()
    }

    fn subscribe(&mut self, interest: Interest) -> SubscriptionId {
        let id = SubscriptionId(self.interests.len() as u64);
        self.interests.push((id, interest));
        id
    }

    fn unsubscribe(&mut self, id: SubscriptionId) {
        self.interests.retain(|(held, _)| *held != id);
    }

    fn drain(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.queue)
    }
}

/// Ids that differ by a counter.
#[derive(Default)]
struct Counter(u128);

impl IdSource for Counter {
    fn fill(&mut self, bytes: &mut [u8; 16]) {
        self.0 += 1;
        *bytes = self.0.to_be_bytes();
    }
}

/// Fixed control sizes and no text: these documents hold boxes and controls only.
struct Boxes;

impl Measure for Boxes {
    fn measure(&mut self, leaf: &Leaf, _: Constraint) -> (f32, f32) {
        match leaf {
            Leaf::TextInput { multiline, .. } => (200.0, if *multiline { 72.0 } else { 24.0 }),
            Leaf::Toggle { .. } => (40.0, 20.0),
            Leaf::Slider { .. } => (160.0, 20.0),
            Leaf::Select { .. } => (160.0, 24.0),
            Leaf::Text { .. } | Leaf::Image { .. } => (0.0, 0.0),
        }
    }

    fn text(&mut self, _: &TextRequest, _: f32) -> TextLayout {
        TextLayout { lines: vec![] }
    }
}

/// Scales the pointer must agree with the laid geometry at.
const MODES: [f32; 2] = [1.0, 1.5];

const VIEWPORT: (f32, f32) = (400.0, 320.0);

fn row_id(item: &str, node: &str) -> String {
    format!("{}{node}", Instance::scope_prefix("rows", item, false))
}

fn feed() -> Port {
    let mut state = Port::new();
    for n in 0..20 {
        let id = format!("item-{n:04}");
        state.put_item(FEED, &id, &id);
    }
    state
}

// ----- the rig: the stages composed by hand, with the owners input writes through -----

struct Rig {
    tree: BoundTree,
    laid: LaidTree,
    rendered: Rendered,
    scale: f32,
    surface: String,
    state: Port,
    ledger: Ledger,
    input: Input,
    commands: Commands,
    drafts: Drafts,
    scroll: ScrollOffsets,
    ids: Counter,
    now: Timestamp,
}

impl Rig {
    fn new(mut state: Port, document: &SurfaceDocument, scale: f32) -> Self {
        state.put(&document.provider_id, document);
        let limits = Limits::default();
        let resolved = resolve(document, &state, &limits).tree.expect("resolves");
        let mut ledger = Ledger::new();
        let mut binder = Binder::new(limits);
        binder.bind(resolved, &mut state, &mut ledger);
        let tree = binder.tree(&document.record_key()).expect("bound").clone();
        let mut rig = Self {
            laid: LaidTree { nodes: vec![], diagnostics: vec![] },
            rendered: Rendered { ir: crate::render::RenderIr::default(), placed: vec![], diagnostics: vec![], hidden_by_host: Default::default(), clips: vec![] },
            tree,
            scale,
            surface: document.record_key(),
            state,
            ledger,
            input: Input::new(),
            commands: Commands::new("renderer.test", 15_000, 500),
            drafts: Drafts::new(),
            scroll: ScrollOffsets::default(),
            ids: Counter::default(),
            now: Timestamp(0),
        };
        rig.draw();
        rig
    }

    fn frame(&self) -> LayoutFrame {
        LayoutFrame { viewport: VIEWPORT, scale: self.scale }
    }

    /// The frame the user sees: layout, then render over the scroll offsets, drafts and node states.
    fn draw(&mut self) {
        self.laid = layout(&self.tree, &self.frame(), &mut Boxes).expect("lays out");
        self.input.reconcile(&self.tree, &self.laid, &mut self.scroll, &mut self.drafts, &mut self.commands, &HashSet::new());
        let states = self.commands.view(&self.surface);
        let theme = Theme::std();
        let input = RenderInput {
            scale: self.scale,
            viewport: VIEWPORT,
            scroll: &self.scroll,
            theme: &theme,
            session: Session::new(&self.drafts, &states).with_focus(self.input.focus_view()),
        };
        self.rendered = render(&self.tree, &self.laid, &input, &mut Boxes);
    }

    fn rect(&self, id: &str) -> Rect {
        self.rendered.placed.iter().find(|placed| placed.id.as_str() == id).unwrap_or_else(|| panic!("no node {id}")).rect
    }

    fn send(&mut self, event: InputEvent) -> Vec<Diagnostic> {
        let theme = Theme::std();
        let seen = Seen { rendered: &self.rendered, laid: &self.laid, tree: &self.tree, scale: self.scale, line: theme.text["body"].size, scrollbar: theme.scrollbar, theme: &theme };
        let mut text_measure = Boxes;
        let mut clipboard = None;
        let mut owners = Owners {
            commands: &mut self.commands,
            drafts: &mut self.drafts,
            scroll: &mut self.scroll,
            ids: &mut self.ids,
            port: &mut self.state,
            ledger: &mut self.ledger,
            measure: &mut text_measure,
            clipboard: &mut clipboard,
        };
        self.input.event(&event, &seen, &mut owners, self.now)
    }

    fn click(&mut self, at: (f32, f32)) -> Vec<Diagnostic> {
        let mut said = self.send(down(at));
        said.extend(self.send(up(at)));
        said
    }

    fn minted(&mut self) -> Vec<CommandInvocation> {
        self.commands.take_outbound()
    }

    fn draft(&self, node: &str) -> Option<InputValue> {
        self.drafts.get(&self.surface, &nid(node)).cloned()
    }

    fn offset(&self, node: &str) -> Option<(f32, f32)> {
        self.scroll.get(&nid(node))
    }

    fn max_scroll(&self, node: &str) -> (f32, f32) {
        self.laid.nodes.iter().find(|laid| laid.id.as_str() == node).and_then(|laid| laid.max_scroll).expect("scrolls")
    }
}

fn mods() -> Modifiers {
    Modifiers::default()
}

fn down(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerDown { at, button: PointerButton::Primary, modifiers: mods() }
}

fn up(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerUp { at, button: PointerButton::Primary, modifiers: mods() }
}

fn mv(at: (f32, f32)) -> InputEvent {
    InputEvent::PointerMove { at, buttons: 0, modifiers: mods() }
}

fn wheel(at: (f32, f32), delta: (f32, f32), unit: WheelUnit) -> InputEvent {
    InputEvent::Wheel { at, delta, unit, modifiers: mods() }
}

/// The top-left cell (or, in Pixels, the half-pixel) of a rect: a point that is inside it in every mode.
fn inside(rect: Rect) -> (f32, f32) {
    (rect.x + 0.5, rect.y + 0.5)
}

fn commands_of(invocations: &[CommandInvocation]) -> Vec<&str> {
    invocations.iter().map(|invocation| invocation.command.as_str()).collect()
}

fn index_of(rig: &Rig) -> std::collections::HashMap<&String, &Node> {
    rig.tree.index()
}

/// Device px per logical px, as input holds it.
fn device_k(rig: &Rig) -> f32 {
    rig.scale
}

/// The node, or the modal whose scrim it is, that a point reaches.
fn hit_node(rig: &Rig, at: (f32, f32)) -> Option<String> {
    let theme = Theme::std();
    match reach(&rig.rendered, &rig.laid, &rig.tree, &theme, &index_of(rig), None, at, device_k(rig))? {
        Reach::Node(i) | Reach::Scrim(i) => Some(rig.laid.nodes[i].id.as_str().to_string()),
    }
}

fn rig_target(rig: &Rig, at: (f32, f32)) -> Option<Target> {
    let theme = Theme::std();
    target(&rig.rendered, &rig.laid, &rig.tree, &theme, &index_of(rig), None, at, device_k(rig))
}

// ----- hit-testing agrees with the laid geometry -----

#[test]
fn a_point_inside_the_absolute_target_hits_target_and_one_on_the_board_only_hits_board() {
    for mode in MODES {
        let rig = Rig::new(Port::new(), &target_surface(), mode);
        let (target, board) = (rig.rect("target"), rig.rect("board"));
        // The far corner of the target.
        let corner = (target.x + target.w - 0.5, target.y + target.h - 0.5);
        assert_eq!(hit_node(&rig, corner).as_deref(), Some("target"), "{mode:?}");
        assert_eq!(hit_node(&rig, inside(board)).as_deref(), Some("board"), "{mode:?}");
        assert!(target.x > board.x && target.y > board.y, "{mode:?}: the target stands inside the board, away from its corner");
    }
}

#[test]
fn a_rect_is_half_open_so_a_shared_edge_belongs_to_the_second_node() {
    for mode in MODES {
        let rig = Rig::new(Port::new(), &surface(column("root", None, Overflow::Visible, vec![button("a", "x", 160.0, 48.0), button("b", "x", 160.0, 48.0)]), vec![decl("x", &[])]), mode);
        let (a, b) = (rig.rect("a"), rig.rect("b"));
        assert_eq!(a.y + a.h, b.y, "{mode:?}: the buttons touch");
        let edge = (a.x + 0.5, b.y);
        assert!(rig_target(&rig, edge).is_some_and(|hit| hit.node.as_str() == "b"), "{mode:?}");
        let last = (a.x + 0.5, b.y - 0.25);
        assert!(rig_target(&rig, last).is_some_and(|hit| hit.node.as_str() == "a"), "{mode:?}");
        let under = (b.x + 0.5, b.y + b.h);
        assert_eq!(rig_target(&rig, under), None, "{mode:?}: the bottom edge is outside");
        let beyond = (a.x + a.w, a.y + 0.5);
        assert_ne!(rig_target(&rig, beyond).map(|hit| hit.node), Some(nid("a")), "{mode:?}: the right edge is outside");
    }
}

#[test]
fn every_visible_node_is_reached_inside_its_own_visible_rect() {
    let documents = [
        (modal_surface(), Port::new()),
        (rows_surface(), feed()),
        (controls_surface(), Port::new()),
        (nested_surface(), Port::new()),
        (clip_surface(), Port::new()),
        (nonmodal_surface(Anchor::Viewport), Port::new()),
        (target_surface(), Port::new()),
    ];
    for mode in MODES {
        for (document, state) in &documents {
            let rig = Rig::new(state.clone(), document, mode);
            let index = index_of(&rig);
            let mut checked_claimed = 0usize;
            for (i, placed) in rig.rendered.placed.iter().enumerate() {
                let Some(seen) = placed.visible.filter(|r| r.w >= 1.0 && r.h >= 1.0) else { continue };
                let at = inside(seen);
                let hit = hit_node(&rig, at);
                let over = super::hit::pointer_hit(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), device_k(&rig), at, None).0;
                assert_eq!(hit.is_some(), over, "{mode:?} {}: hit_node and pointer_hit.over_surface disagree at {at:?}", document.label.as_str());
                if let Some(hit) = hit {
                    checked_claimed += 1;
                    let reached = rig.rendered.placed.iter().find(|p| p.id.as_str() == hit).unwrap();
                    let within = reached.visible.is_some_and(|r| at.0 >= r.x && at.0 < r.x + r.w && at.1 >= r.y && at.1 < r.y + r.h);
                    assert!(within, "{mode:?} {}: {hit} reached at {at:?} is not drawn there", document.label.as_str());
                } else {
                    // Only transparent overlays, ignored subtrees, or nodes that do not claim a
                    // surface (unpainted non-scrollable boxes, unselectable text, etc.) pass through.
                    let laid_node = &rig.laid.nodes[i];
                    let node = index.get(&placed.id).copied().expect("placed node in bound tree");
                    let is_transparent_overlay = laid_node.parent.is_none() && matches!(node, Node::Overlay(_));
                    let style_map = crate::render::build_style_map(rig.tree.resolved().document().styles.as_deref());
                    assert!(
                        is_transparent_overlay
                            || super::hit::in_ignored_subtree(&rig.laid, &index, i)
                            || !super::hit::node_claims_surface(&rig.tree, &Theme::std(), &style_map, laid_node, placed.rect, node, device_k(&rig)),
                        "{mode:?} {}: claimed node {} was not hit at {at:?}",
                        document.label.as_str(),
                        placed.id.as_str()
                    );
                }
            }
            assert!(checked_claimed > 0, "{mode:?} {}: expected at least one claimed hit", document.label.as_str());
        }
    }
}

#[test]
fn a_node_outside_its_clip_is_not_hit_where_its_rect_reaches_past_the_clip() {
    for mode in MODES {
        let rig = Rig::new(Port::new(), &clip_surface(), mode);
        let (frame, tall) = (rig.rect("frame"), rig.rect("tall"));
        assert!(tall.y + tall.h > frame.y + frame.h, "{mode:?}: the button runs past the clip");
        let below = (tall.x + 0.5, frame.y + frame.h + 0.5);
        assert!(below.1 < tall.y + tall.h);
        assert_eq!(rig_target(&rig, below), None, "{mode:?}");
        assert_ne!(hit_node(&rig, below).as_deref(), Some("tall"), "{mode:?}");
        // Inside the clip it is hit.
        let inside_clip = rig_target(&rig, inside(frame));
        assert_eq!(inside_clip.map(|hit| hit.node.as_str().to_string()).as_deref(), Some("tall"), "{mode:?}");
    }
}

// ----- the edge of a node, at a scale that does not divide -----

/// Rows of odd widths and heights, so edges fall between whole logical px at a fractional scale.
fn seam_surface() -> SurfaceDocument {
    let row = |id: &str, h: f64, widths: &[f64]| {
        let mut row = column(id, None, Overflow::Visible, widths.iter().enumerate().map(|(i, w)| painted(&format!("{id}-{i}"), *w, h)).collect());
        if let Node::Box(b) = &mut row {
            b.style.direction = Direction::Row;
            b.style.size = size2(pct(100.0), px(h));
            b.style.justify_content = ContentAlign::Start;
        }
        row
    };
    surface(
        column("root", None, Overflow::Visible, vec![
            row("r0", 7.0, &[9.0, 14.0, 5.0, 31.0]),
            row("r1", 13.0, &[11.0, 3.0, 17.0]),
            row("r2", 5.0, &[6.0, 6.0, 6.0, 6.0, 7.0]),
            row("r3", 19.0, &[23.0, 29.0, 13.0]),
        ]),
        vec![],
    )
}

#[test]
fn the_first_device_pixel_past_a_nodes_right_or_bottom_edge_is_not_the_node_at_every_scale() {
    let scales = [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];
    for mode in scales {
        let rig = Rig::new(Port::new(), &seam_surface(), mode);
        let k = device_k(&rig);
        let mut leaves = 0;
        for node in rig.laid.nodes.iter().filter(|node| node.id.as_str().contains('-')) {
            leaves += 1;
            let (id, r) = (node.id.as_str(), node.rect);
            assert!(r.w >= 1.0 && r.h >= 1.0 && r.x.fract() == 0.0 && r.y.fract() == 0.0, "{mode:?} {id}: laid in whole device px, {r:?}");
            // Device pixels, as a host at this scale reports a pointer: the pixel's corner and its centre.
            let at = |dx: f32, dy: f32, off: f32| ((dx + off) / k, (dy + off) / k);
            for off in [0.0, 0.5] {
                let last = at(r.x + r.w - 1.0, r.y + r.h - 1.0, off);
                assert_eq!(hit_node(&rig, last).as_deref(), Some(id), "{mode:?} {id} the last pixel of the node, +{off}");
                let right = at(r.x + r.w, r.y, off);
                assert_ne!(hit_node(&rig, right).as_deref(), Some(id), "{mode:?} {id} the pixel right of the node, +{off}");
                let below = at(r.x, r.y + r.h, off);
                assert_ne!(hit_node(&rig, below).as_deref(), Some(id), "{mode:?} {id} the pixel below the node, +{off}");
                let first = at(r.x, r.y, off);
                assert_eq!(hit_node(&rig, first).as_deref(), Some(id), "{mode:?} {id} the first pixel of the node, +{off}");
            }
        }
        assert_eq!(leaves, 15, "{mode:?}");
    }
}

// ----- a non-modal overlay -----

fn nonmodal_surface(anchor: Anchor) -> SurfaceDocument {
    let pop = Node::Overlay(OverlayNode { common: common("pop"), anchor, modal: false, dismiss: command("dismiss"), children: vec![button("pop-button", "inside", 80.0, 48.0)] });
    surface(
        column("root", None, Overflow::Visible, vec![button("behind", "behind", 320.0, 48.0), button("other", "other", 320.0, 48.0), pop]),
        vec![decl("behind", &[]), decl("other", &[]), decl("inside", &[]), decl("dismiss", &[])],
    )
}

#[test]
fn a_press_passes_through_a_non_modal_overlays_root_to_what_lies_beneath_and_its_own_content_still_takes_it() {
    let node = Anchor::Node(AnchorNode { node: nid("behind") });
    for mode in MODES {
        for anchor in [Anchor::Viewport, node.clone()] {
            let mut rig = Rig::new(Port::new(), &nonmodal_surface(anchor.clone()), mode);
            let (behind, other, inner) = (rig.rect("behind"), rig.rect("other"), rig.rect("pop-button"));
            let (a, b) = ((behind.x + behind.w - 0.5, behind.y + 0.5), (other.x + other.w - 0.5, other.y + 0.5));
            for at in [a, b] {
                assert!(!(at.0 >= inner.x && at.0 < inner.x + inner.w && at.1 >= inner.y && at.1 < inner.y + inner.h), "{mode:?} {anchor:?}: {at:?} is clear of the overlay's content");
                assert_eq!(hit_node(&rig, at).as_deref().map(|id| id != "pop"), Some(true), "{mode:?} {anchor:?}: the overlay's root is not what is hit at {at:?}");
            }
            rig.click(a);
            assert_eq!(commands_of(&rig.minted()), ["behind"], "{mode:?} {anchor:?}: the press reaches the anchor or the node under the viewport overlay");
            rig.click(b);
            assert_eq!(commands_of(&rig.minted()), ["other"], "{mode:?} {anchor:?}");
            // The overlay's own content is drawn over them and takes its press.
            rig.click(inside(inner));
            assert_eq!(commands_of(&rig.minted()), ["inside"], "{mode:?} {anchor:?}");
        }
    }
}

#[test]
fn a_wheel_over_a_non_modal_overlays_root_reaches_the_pane_beneath() {
    let pane = column("pane", Some((160.0, 80.0)), Overflow::Scroll, vec![fixed("fill", 160.0, 400.0)]);
    let document = surface(column("root", None, Overflow::Visible, vec![pane, overlay("pop", false, vec![fixed("pop-body", 8.0, 16.0)])]), vec![decl("dismiss", &[])]);
    for mode in MODES {
        let mut rig = Rig::new(Port::new(), &document, mode);
        let pane = rig.rect("pane");
        rig.send(wheel((pane.x + pane.w - 0.5, pane.y + pane.h - 0.5), (0.0, 16.0), WheelUnit::Units));
        assert!(rig.offset("pane").is_some_and(|o| o.1 > 0.0), "{mode:?}");
    }
}

// ----- the modal -----

#[test]
fn a_modal_confirms_inside_the_dialog_and_dismisses_outside_it_and_never_reaches_beneath() {
    for mode in MODES {
        let mut rig = Rig::new(Port::new(), &modal_surface(), mode);
        // Inside the dialog: the confirm button.
        rig.click(inside(rig.rect("confirm")));
        assert_eq!(commands_of(&rig.minted()), ["confirm"], "{mode:?}");
        // Over a main-tree button under the scrim: the scrim's dismissal, once, and not the button's command.
        let behind = rig.rect("behind");
        rig.click((behind.x + behind.w - 0.5, behind.y + 0.5));
        assert_eq!(commands_of(&rig.minted()), ["dismiss"], "{mode:?}");
        // The dialog's own body is not the scrim: nothing.
        let dialog = rig.rect("dialog");
        rig.click((dialog.x + dialog.w - 0.5, dialog.y + dialog.h - 0.5));
        assert_eq!(rig.minted(), vec![], "{mode:?}");
        // The scrim is the whole viewport: a corner far from everything dismisses.
        let (w, h) = VIEWPORT;
        let far = (w - 1.0, h - 1.0);
        assert_eq!(hit_node(&rig, far).as_deref(), Some("modal"), "{mode:?}");
        // (The overlay that dismissed above still waits on its result, so it is silent: a fresh surface.)
        let mut fresh = Rig::new(Port::new(), &modal_surface(), mode);
        fresh.click(far);
        assert_eq!(commands_of(&fresh.minted()), ["dismiss"], "{mode:?}");
        // And the same press again, while the first waits, mints nothing more.
        fresh.click(far);
        assert_eq!(fresh.minted(), vec![], "{mode:?}");
    }
}

#[test]
fn a_press_on_the_scrim_released_on_a_button_activates_nothing() {
    let mut rig = Rig::new(Port::new(), &modal_surface(), MODES[0]);
    let behind = rig.rect("behind");
    let (scrim, confirm) = ((behind.x + behind.w - 0.5, behind.y + 0.5), inside(rig.rect("confirm")));
    rig.send(down(scrim));
    rig.send(up(confirm));
    assert_eq!(rig.minted(), vec![]);
}

// ----- scroll -----

#[test]
fn a_click_hits_the_row_drawn_there_after_a_scroll_and_not_a_row_scrolled_out() {
    for mode in MODES {
        let mut rig = Rig::new(feed(), &rows_surface(), mode);
        let (first, second) = (row_id("item-0000", "row"), row_id("item-0001", "row"));
        let (r0, r1) = (rig.rect(first.as_str()), rig.rect(second.as_str()));
        let step = r1.y - r0.y;
        assert!(step > 0.0);
        // At rest the click at row 0's corner is row 0, whose invocation names it in `items`.
        rig.click(inside(r0));
        let minted = rig.minted();
        assert_eq!((minted[0].source.as_str(), minted[0].items.clone()), ("row", vec!["item-0000".to_string()]), "{mode:?}");
        // Scrolled by one row (offsets are device px): row 1 is drawn where row 0 was.
        let k = mode;
        rig.scroll.set(nid("pane"), (0.0, step * k));
        rig.draw();
        assert_eq!(rig.rect(second.as_str()).y, r0.y, "{mode:?}");
        rig.click(inside(r0));
        assert_eq!(rig.minted()[0].items, vec!["item-0001".to_string()], "{mode:?}");
        // Row 0 is above the pane's clip now: its rect is not hit anywhere, though a point there is drawn.
        let gone = rig.rendered.placed.iter().find(|p| p.id == first).unwrap();
        let pane = rig.rect("pane");
        let over = (pane.x + 0.5, gone.rect.y + 0.5);
        assert!(over.1 < pane.y, "{mode:?}: the scrolled-out row is above the pane");
        assert_ne!(hit_node(&rig, over).as_deref(), Some(first.as_str()), "{mode:?}");
        assert_eq!(rig_target(&rig, over), None, "{mode:?}");
    }
}

#[test]
fn a_wheel_moves_the_pane_and_clamps_at_the_end_then_goes_to_the_next_pane() {
    for mode in MODES {
        let mut rig = Rig::new(Port::new(), &nested_surface(), mode);
        let k = mode;
        let (inner, outer) = (rig.rect("inner"), rig.rect("outer"));
        let over = inside(inner);
        let (inner_max, _) = (rig.max_scroll("inner"), 0);
        assert!(inner_max.1 > 0.0 && rig.max_scroll("outer").1 > 0.0, "{mode:?}");
        // Far past the end: the inner pane clamps at its travel, the outer stays.
        rig.send(wheel(over, (0.0, 100_000.0), WheelUnit::Units));
        assert_eq!((rig.offset("inner"), rig.offset("outer")), (Some((0.0, inner_max.1)), None), "{mode:?}");
        // At the end of travel the same wheel goes to the pane around it.
        rig.send(wheel(over, (0.0, 16.0), WheelUnit::Units));
        assert_eq!((rig.offset("inner"), rig.offset("outer")), (Some((0.0, inner_max.1)), Some((0.0, 16.0 * k))), "{mode:?}");
        // The other way the inner pane has room, so it takes it and the outer holds.
        rig.send(wheel(over, (0.0, -8.0), WheelUnit::Units));
        assert_eq!(rig.offset("inner"), Some((0.0, inner_max.1 - 8.0 * k)), "{mode:?}");
        assert_eq!(rig.offset("outer"), Some((0.0, 16.0 * k)), "{mode:?}");
        // Back to the start, then further: clamps at zero and the outer takes the rest of the way back.
        rig.send(wheel(over, (0.0, -100_000.0), WheelUnit::Units));
        assert_eq!(rig.offset("inner"), Some((0.0, 0.0)), "{mode:?}");
        rig.send(wheel(over, (0.0, -4.0), WheelUnit::Units));
        assert_eq!(rig.offset("outer"), Some((0.0, 12.0 * k)), "{mode:?}");
        // A wheel off every pane moves nothing; the horizontal axis has no travel here.
        let before = (rig.offset("inner"), rig.offset("outer"));
        rig.send(wheel((outer.x - 0.5, outer.y - 0.5), (0.0, 10.0), WheelUnit::Units));
        rig.send(wheel(over, (10.0, 0.0), WheelUnit::Units));
        assert_eq!((rig.offset("inner"), rig.offset("outer")), before, "{mode:?}");
    }
}

#[test]
fn a_wheel_line_is_the_body_text_size() {
    for scale in [1.0, 1.5] {
        let mut pixels = Rig::new(Port::new(), &nested_surface(), scale);
        pixels.send(wheel(inside(pixels.rect("inner")), (0.0, 2.0), WheelUnit::Lines));
        assert_eq!(pixels.offset("inner"), Some((0.0, 2.0 * 16.0 * scale)));
    }
}

#[test]
fn a_wheel_over_a_modal_never_scrolls_the_tree_beneath() {
    let pane = column("pane", Some((160.0, 80.0)), Overflow::Scroll, vec![fixed("fill", 160.0, 400.0)]);
    let document = surface(column("root", None, Overflow::Visible, vec![pane, overlay("modal", true, vec![fixed("dialog", 80.0, 48.0)])]), vec![decl("dismiss", &[])]);
    for mode in MODES {
        let mut rig = Rig::new(Port::new(), &document, mode);
        rig.send(wheel(inside(rig.rect("pane")), (0.0, 16.0), WheelUnit::Units));
        assert_eq!(rig.offset("pane"), None, "{mode:?}");
    }
}

// ----- press semantics -----

#[test]
fn a_press_released_elsewhere_or_with_another_button_or_after_a_cancel_activates_nothing() {
    for mode in MODES {
        let mut rig = Rig::new(Port::new(), &controls_surface(), mode);
        let (a, b) = (inside(rig.rect("a")), inside(rig.rect("b")));
        // Down on a, up on b.
        rig.send(down(a));
        rig.send(up(b));
        // Secondary and middle buttons never press.
        for button in [PointerButton::Secondary, PointerButton::Middle] {
            rig.send(InputEvent::PointerDown { at: a, button, modifiers: mods() });
            rig.send(InputEvent::PointerUp { at: a, button, modifiers: mods() });
        }
        // Down, the platform takes the pointer, a stray up.
        rig.send(down(a));
        rig.send(InputEvent::PointerCancel);
        rig.send(up(a));
        // An up with no press.
        rig.send(up(a));
        assert_eq!(rig.minted(), vec![], "{mode:?}");
        // And the same button down and up mints once.
        rig.click(a);
        assert_eq!(commands_of(&rig.minted()), ["go"], "{mode:?}");
    }
}

#[test]
fn a_secondary_up_does_not_release_a_primary_press() {
    let mut rig = Rig::new(Port::new(), &controls_surface(), MODES[0]);
    let a = inside(rig.rect("a"));
    rig.send(down(a));
    rig.send(InputEvent::PointerUp { at: a, button: PointerButton::Secondary, modifiers: mods() });
    assert_eq!(rig.minted(), vec![]);
    rig.send(up(a));
    assert_eq!(commands_of(&rig.minted()), ["go"]);
}

#[test]
fn a_busy_button_mints_once_however_often_it_is_pressed() {
    for mode in MODES {
        let mut rig = Rig::new(Port::new(), &controls_surface(), mode);
        let a = inside(rig.rect("a"));
        assert_eq!(rig.click(a), vec![]);
        assert_eq!(rig.click(a), vec![], "{mode:?}: a busy press is silent, not a refusal");
        assert_eq!(commands_of(&rig.minted()), ["go"], "{mode:?}");
        // The user sees it: the busy button is drawn disabled.
        rig.draw();
        let disabled = Theme::std().colors["thing.control.disabled"].clone();
        assert!(rig.rendered.ir.ops.iter().any(|c| matches!(c, crate::render::RenderOp::FillRect { fill: crate::render::FillPaint::Solid(color), .. } if *color == disabled)), "{mode:?}");
    }
}

#[test]
fn a_toggle_flips_its_draft_and_fires_on_change_once_per_press() {
    for mode in MODES {
        let mut rig = Rig::new(Port::new(), &controls_surface(), mode);
        let flag = inside(rig.rect("flag"));
        rig.click(flag);
        let first = rig.minted();
        assert_eq!(commands_of(&first), ["flip"], "{mode:?}");
        assert_eq!(first[0].captured[0].value, InputValue::Bool(BoolValue { value: true }), "{mode:?}");
        assert_eq!(rig.draft("flag"), Some(InputValue::Bool(BoolValue { value: true })));
        // A second press is a change to a control with an invocation waiting: it is refused and says so, it
        // fires nothing more, and it leaves the draft that was sent (a busy control holds no unsent value).
        let said = rig.click(flag);
        assert_eq!(said.iter().map(|d| (d.code, d.node.as_deref())).collect::<Vec<_>>(), vec![(Code::ActivationBlocked, Some("flag"))], "{mode:?}");
        assert_eq!(rig.minted(), vec![], "{mode:?}");
        assert_eq!(rig.draft("flag"), Some(InputValue::Bool(BoolValue { value: true })), "{mode:?}");
    }
}

#[test]
fn a_slider_drag_writes_snapped_drafts_and_commits_once_wherever_it_is_released() {
    for mode in MODES {
        let mut rig = Rig::new(Port::new(), &controls_surface(), mode);
        let track = rig.rect("level");
        let along = |fraction: f32| (track.x + fraction * track.w, track.y + 0.5);
        let value = |v: f64| Some(InputValue::Number(NumberValue { value: fin(v) }));
        rig.send(down(along(0.34)));
        assert_eq!(rig.draft("level"), value(30.0), "{mode:?}: 34 snaps to the step from min");
        rig.send(mv(along(0.76)));
        assert_eq!(rig.draft("level"), value(80.0), "{mode:?}");
        // The drag is shown while it is made.
        rig.draw();
        let thumb = |rig: &Rig| rig.rendered.ir.ops.iter().filter_map(|c| match c {
            crate::render::RenderOp::FillRect { rect, .. } if rect.w <= track.h.max(1.0) + 0.01 && rect.h > 0.0 => Some(rect.x),
            _ => None,
        }).last();
        assert!(thumb(&rig).is_some());
        // Released far outside the track, even outside the pane: one commit of the last draft.
        rig.send(mv((track.x + track.w * 3.0, track.y + 500.0)));
        assert_eq!(rig.draft("level"), value(100.0), "{mode:?}: past the end clamps");
        rig.send(up((track.x - 900.0, track.y - 900.0)));
        let minted = rig.minted();
        assert_eq!(commands_of(&minted), ["set"], "{mode:?}");
        assert_eq!(minted[0].captured[0].value, InputValue::Number(NumberValue { value: fin(100.0) }), "{mode:?}");
        // Moving after the up changes nothing.
        rig.send(mv(along(0.1)));
        assert_eq!(rig.draft("level"), value(100.0), "{mode:?}");
    }
}

#[test]
fn a_cancelled_slider_press_leaves_the_draft_it_found_and_fires_nothing() {
    for mode in MODES {
        let mut rig = Rig::new(Port::new(), &controls_surface(), mode);
        let track = rig.rect("level");
        let along = |fraction: f32| (track.x + fraction * track.w, track.y + 0.5);
        // No draft before: a press then a cancel leaves none, and a stray up commits nothing.
        rig.send(down(along(0.5)));
        assert!(rig.draft("level").is_some());
        rig.send(InputEvent::PointerCancel);
        rig.send(up(along(0.5)));
        assert_eq!((rig.draft("level"), rig.minted()), (None, vec![]), "{mode:?}");
        // A draft that is already waiting on a result comes back as it was.
        rig.send(down(along(0.3)));
        rig.send(up(along(0.3)));
        assert_eq!(commands_of(&rig.minted()), ["set"]);
        let held = rig.draft("level");
        rig.send(down(along(0.9)));
        rig.send(mv(along(0.2)));
        rig.send(InputEvent::PointerCancel);
        assert_eq!((rig.draft("level"), rig.minted()), (held, vec![]), "{mode:?}");
    }
}

#[test]
fn a_press_on_a_text_input_focuses_and_writes_edit_caret_without_minting() {
    for mode in MODES {
        let mut rig = Rig::new(Port::new(), &fields_surface(), mode);
        assert_eq!(rig.click(inside(rig.rect("field"))), vec![], "{mode:?} field");
        assert!(rig.input.session().is_none(), "{mode:?}");
        assert_eq!(rig.input.focus().node().map(String::as_str), Some("field"), "{mode:?}");
        let edit = rig.drafts.edit(&rig.surface, "field").expect("edit row");
        assert_eq!((edit.anchor, edit.focus, edit.compose.as_ref()), (0, 0, None), "{mode:?}");
        assert_eq!((rig.minted(), rig.drafts.is_empty()), (vec![], true), "{mode:?}");
    }
}

#[test]
fn a_click_while_a_command_waits_for_confirmation_is_a_refusal_the_event_returns() {
    for mode in MODES {
        let mut document = surface(column("root", None, Overflow::Visible, vec![button("a", "ask", 160.0, 48.0), button("b", "go", 160.0, 48.0)]), vec![decl("ask", &[]), decl("go", &[])]);
        document.commands[0].confirm = Some("Sure?".into());
        let mut rig = Rig::new(Port::new(), &document, mode);
        assert_eq!(rig.click(inside(rig.rect("a"))), vec![]);
        assert!(rig.commands.confirming().is_some() && rig.minted().is_empty(), "{mode:?}");
        let said = rig.click(inside(rig.rect("b")));
        assert_eq!(said.iter().map(|d| d.code).collect::<Vec<_>>(), vec![Code::ActivationBlocked], "{mode:?}");
        assert_eq!(said[0].node.as_deref(), Some("b"));
    }
}

// ----- a control that takes no change holds no unsent value -----

fn result_change(sent: &CommandInvocation, clear: bool) -> Change {
    let result = CommandResult::completed(sent, seq(1), None, clear, None);
    let address = Address { provider: PROVIDER.into(), schema: CommandResult::SCHEMA_NAME.into(), key: result.record_key() };
    Change::Upsert(Entry { address, record: Record::Result(result) })
}

fn refusals(said: &[Diagnostic]) -> Vec<(Code, Option<&str>)> {
    said.iter().map(|d| (d.code, d.node.as_deref())).collect()
}

#[test]
fn a_slider_that_waits_for_its_result_takes_no_press_or_drag_and_a_completion_leaves_no_stray_draft() {
    for mode in MODES {
        let mut rig = Rig::new(Port::new(), &controls_surface(), mode);
        let track = rig.rect("level");
        let along = |fraction: f32| (track.x + fraction * track.w, track.y + 0.5);
        let value = |v: f64| Some(InputValue::Number(NumberValue { value: fin(v) }));
        rig.send(down(along(0.3)));
        rig.send(up(along(0.3)));
        let sent = rig.minted().remove(0);
        assert_eq!(rig.draft("level"), value(30.0), "{mode:?}");
        // The slider waits: a second press and its drag are refused, say so, and write nothing.
        assert_eq!(refusals(&rig.send(down(along(0.8)))), vec![(Code::ActivationBlocked, Some("level"))], "{mode:?}");
        assert_eq!(rig.draft("level"), value(30.0), "{mode:?}: the press wrote nothing");
        rig.send(mv(along(0.9)));
        assert_eq!(rig.draft("level"), value(30.0), "{mode:?}: a refused press starts no drag");
        assert_eq!(rig.send(up(along(0.9))), vec![], "{mode:?}");
        assert_eq!(rig.minted(), vec![], "{mode:?}");
        // The result clears the draft that was sent, and nothing else is left drawn on the slider.
        let tree = &rig.tree;
        rig.commands.apply(&result_change(&sent, true), Timestamp(5), &|_| Some(tree), &mut rig.drafts, &mut rig.state, &mut rig.ledger);
        assert_eq!(rig.draft("level"), None, "{mode:?}");
    }
}

#[test]
fn a_toggle_pressed_while_it_waits_is_refused_and_a_completion_leaves_the_provider_true() {
    for mode in MODES {
        let mut rig = Rig::new(Port::new(), &controls_surface(), mode);
        let flag = inside(rig.rect("flag"));
        rig.click(flag);
        let sent = rig.minted().remove(0);
        assert_eq!(refusals(&rig.click(flag)), vec![(Code::ActivationBlocked, Some("flag"))], "{mode:?}");
        let tree = &rig.tree;
        rig.commands.apply(&result_change(&sent, true), Timestamp(5), &|_| Some(tree), &mut rig.drafts, &mut rig.state, &mut rig.ledger);
        assert_eq!(rig.draft("flag"), None, "{mode:?}: nothing survives to show a checked box the provider does not hold");
    }
}

#[test]
fn a_slider_press_while_a_command_waits_for_confirmation_writes_no_draft() {
    for mode in MODES {
        let mut document = controls_surface();
        document.commands.iter_mut().find(|c| c.id.as_str() == "go").unwrap().confirm = Some("Sure?".into());
        let mut rig = Rig::new(Port::new(), &document, mode);
        rig.click(inside(rig.rect("a")));
        assert!(rig.commands.confirming().is_some(), "{mode:?}");
        let track = rig.rect("level");
        let said = rig.send(down((track.x + 0.5 * track.w, track.y + 0.5)));
        assert_eq!(refusals(&said), vec![(Code::ActivationBlocked, Some("level"))], "{mode:?}");
        assert_eq!((rig.draft("level"), rig.drafts.is_empty()), (None, true), "{mode:?}");
    }
}

#[test]
fn input_other_than_the_pointer_changes_nothing() {
    let mut rig = Rig::new(Port::new(), &controls_surface(), MODES[0]);
    let before = (rig.rendered.clone(), rig.drafts.len());
    for event in [
        InputEvent::Key { key: crate::input::Key::Enter, modifiers: mods(), repeat: false },
        InputEvent::Text("x".into()),
        InputEvent::Compose { text: "か".into(), cursor: None },
        InputEvent::Focus(true),
    ] {
        assert_eq!(rig.send(event), vec![]);
    }
    assert_eq!((rig.minted(), rig.drafts.len()), (vec![], before.1));
}

#[test]
fn a_slider_snaps_from_its_own_minimum_and_follows_its_own_track() {
    for mode in MODES {
        let mut rig = Rig::new(Port::new(), &lone_slider(20.0, 120.0, 10.0), mode);
        let track = rig.rect("level");
        assert!(track.x > 0.0, "{mode:?}: the track does not start at the root's edge");
        let along = |fraction: f32| (track.x + fraction * track.w, track.y + 0.5);
        let value = |v: f64| Some(InputValue::Number(NumberValue { value: fin(v) }));
        rig.send(down(along(0.0)));
        assert_eq!(rig.draft("level"), value(20.0), "{mode:?}: the track's left edge is the minimum");
        rig.send(mv(along(0.47)));
        assert_eq!(rig.draft("level"), value(70.0), "{mode:?}: 20 + 47 = 67 snaps to 70 from 20");
        rig.send(mv(along(1.0)));
        assert_eq!(rig.draft("level"), value(120.0), "{mode:?}");
        // A move that is not a position is not a value.
        rig.send(mv((f32::NAN, track.y)));
        assert_eq!(rig.draft("level"), value(120.0), "{mode:?}");
    }
}

#[test]
fn a_track_that_shrinks_to_nothing_mid_drag_leaves_the_draft_as_it_was() {
    for mode in MODES {
        let mut rig = Rig::new(Port::new(), &controls_surface(), mode);
        let track = rig.rect("level");
        let value = |v: f64| Some(InputValue::Number(NumberValue { value: fin(v) }));
        rig.send(down((track.x + 0.5 * track.w, track.y + 0.5)));
        assert_eq!(rig.draft("level"), value(50.0), "{mode:?}");
        // The surface shrinks under the pointer: the slider's rect is now zero wide.
        for placed in rig.rendered.placed.iter_mut().filter(|placed| placed.id.as_str() == "level") {
            placed.rect.w = 0.0;
        }
        // At the track's left edge (0 over 0) and past it (n over 0): neither is a value.
        for x in [track.x, track.x + 10.0] {
            rig.send(mv((x, track.y + 0.5)));
            assert_eq!(rig.draft("level"), value(50.0), "{mode:?}: a move over a zero-width track at {x}");
        }
        rig.send(up((track.x, track.y)));
        let minted = rig.minted();
        assert_eq!(minted.len(), 1, "{mode:?}");
        assert_eq!(minted[0].captured[0].value, InputValue::Number(NumberValue { value: fin(50.0) }), "{mode:?}");
    }
}

#[test]
fn a_slider_with_no_range_or_a_step_of_zero_is_handled_by_what_it_declares() {
    for mode in MODES {
        for (min, max) in [(5.0, 5.0), (9.0, 3.0)] {
            let mut rig = Rig::new(Port::new(), &lone_slider(min, max, 1.0), mode);
            let at = inside(rig.rect("level"));
            rig.click(at);
            assert_eq!((rig.draft("level"), rig.minted()), (None, vec![]), "{mode:?} {min}..{max}");
        }
        assert!(FiniteF64::try_new(f64::INFINITY).is_err());
        // No step: the raw position, unsnapped.
        let mut rig = Rig::new(Port::new(), &lone_slider(0.0, 100.0, 0.0), mode);
        let track = rig.rect("level");
        rig.send(down((track.x + 0.25 * track.w, track.y + 0.5)));
        assert_eq!(rig.draft("level"), Some(InputValue::Number(NumberValue { value: fin(25.0) })), "{mode:?}");
    }
}

#[test]
fn a_press_on_a_text_input_or_a_select_does_not_fall_through_to_the_button_around_it() {
    let (input, select) = fields();
    let card = Node::Button(ButtonNode {
        common: common("card"),
        content: vec![fixed("pad", 16.0, 16.0), input, select],
        on_activate: command("go"),
        enabled: lit_bool(true),
        active: None,
        tooltip_node: None,
        arg: None,
    });
    for mode in MODES {
        let document = surface(column("root", None, Overflow::Visible, vec![card.clone()]), vec![decl("go", &[])]);
        let mut rig = Rig::new(Port::new(), &document, mode);
        let (card_r, pad_r) = (rig.rect("card"), rig.rect("pad"));
        assert!(pad_r.x >= card_r.x && pad_r.x + pad_r.w <= card_r.x + card_r.w, "{mode:?}: pad {pad_r:?} must lie inside card {card_r:?}");
        for id in ["field", "choice"] {
            let r = rig.rect(id);
            assert!(r.w >= 1.0 && r.h >= 1.0, "{mode:?} {id}");
            assert_eq!(rig.click(inside(r)), vec![], "{mode:?} {id}");
        }
        assert_eq!(rig.minted(), vec![], "{mode:?}: the card around them was not pressed");
        // Clicking "choice" opened its chooser; the first click on "pad" light-dismisses it without
        // activating "card", and the second click presses "card".
        rig.click(inside(rig.rect("pad")));
        assert_eq!(rig.minted(), vec![], "{mode:?}: light dismiss must not click through");
        rig.click(inside(rig.rect("pad")));
        assert_eq!(commands_of(&rig.minted()), ["go"], "{mode:?}");
    }
}

#[test]
fn a_wheel_that_is_not_a_number_or_runs_on_a_bad_scale_is_ignored_or_taken_at_one() {
    let mut rig = Rig::new(Port::new(), &nested_surface(), 1.5);
    let over = inside(rig.rect("inner"));
    // The scale the host gave is not usable: the offset is the wheel's units as they are.
    for bad in [0.0, f32::INFINITY, f32::NAN, -2.0] {
        rig.scroll = ScrollOffsets::default();
        rig.scale = bad;
        rig.send(wheel(over, (0.0, 10.0), WheelUnit::Units));
        assert_eq!(rig.offset("inner"), Some((0.0, 10.0)), "scale {bad}");
    }
    // A delta that is not a number moves nothing, and does not reset what is scrolled.
    rig.scale = 1.5;
    rig.scroll.set(nid("inner"), (0.0, 30.0));
    for bad in [f32::NAN, f32::INFINITY] {
        rig.send(wheel(over, (0.0, bad), WheelUnit::Units));
        rig.send(wheel(over, (bad, 0.0), WheelUnit::Units));
        assert_eq!(rig.offset("inner"), Some((0.0, 30.0)), "delta {bad}");
    }
}

#[test]
fn a_wheel_scrolls_the_horizontal_axis_by_its_own_delta() {
    let pane = column("pane", Some((160.0, 80.0)), Overflow::Scroll, vec![fixed("wide", 400.0, 400.0)]);
    let document = surface(column("root", None, Overflow::Visible, vec![pane]), vec![]);
    for mode in MODES {
        let mut rig = Rig::new(Port::new(), &document, mode);
        let k = mode;
        let over = inside(rig.rect("pane"));
        assert!(rig.max_scroll("pane").0 > 0.0 && rig.max_scroll("pane").1 > 0.0, "{mode:?}");
        rig.send(wheel(over, (8.0, 4.0), WheelUnit::Units));
        assert_eq!(rig.offset("pane"), Some((8.0 * k, 4.0 * k)), "{mode:?}");
        rig.send(wheel(over, (-2.0, 0.0), WheelUnit::Units));
        assert_eq!(rig.offset("pane"), Some((6.0 * k, 4.0 * k)), "{mode:?}");
    }
}

fn tab(shift: bool) -> InputEvent {
    InputEvent::Key {
        key: crate::input::Key::Tab,
        modifiers: Modifiers { shift, ..mods() },
        repeat: false,
    }
}

#[test]
fn focus_order_follows_laid_order_respects_modal_floor_and_includes_empty_scrollers() {
    // controls_surface: a, b, flag, level
    for mode in MODES {
        let rig = Rig::new(Port::new(), &controls_surface(), mode);
        let order: Vec<_> = rig.input.focus().order().iter().map(|id| id.as_str()).collect();
        assert_eq!(order, ["a", "b", "flag", "level"], "{mode:?}");
    }

    // nested_surface: inner scroller has no focusables under it (stop), outer has inner (not a stop)
    let rig = Rig::new(Port::new(), &nested_surface(), MODES[0]);
    let order: Vec<_> = rig.input.focus().order().iter().map(|id| id.as_str()).collect();
    assert_eq!(order, ["inner"]);

    // rows_surface: pane has focusable buttons under it, so pane is NOT a stop
    let rig = Rig::new(feed(), &rows_surface(), MODES[0]);
    let order: Vec<_> = rig.input.focus().order().iter().map(|id| id.as_str()).collect();
    assert_eq!(order.len(), 21);
    assert_eq!(order.first().copied(), Some(row_id("item-0000", "row").as_str()));
    assert_eq!(order.last().copied(), Some("below"));

    // modal_surface: order only includes nodes >= hit::modal_floor
    let rig = Rig::new(Port::new(), &modal_surface(), MODES[0]);
    let order: Vec<_> = rig.input.focus().order().iter().map(|id| id.as_str()).collect();
    assert_eq!(order, ["confirm"]);
    assert_eq!(rig.input.focus().node().map(|n| n.as_str()), Some("confirm"));

    // Non-overflowing Overflow::Scroll box (max_scroll == (0, 0)) is NOT a focus stop.
    let fit_scroll = surface(
        column("root", None, Overflow::Visible, vec![column("fit", Some((160.0, 80.0)), Overflow::Scroll, vec![fixed("small", 40.0, 20.0)])]),
        vec![],
    );
    let rig = Rig::new(Port::new(), &fit_scroll, MODES[0]);
    assert!(rig.input.focus().order().is_empty());

    // Horizontal-only empty scroller (max_scroll.0 > 0, max_scroll.1 == 0) IS a focus stop.
    let horiz_scroll = surface(
        column("root", None, Overflow::Visible, vec![column("h", Some((160.0, 80.0)), Overflow::Scroll, vec![fixed("wide", 400.0, 40.0)])]),
        vec![],
    );
    let rig = Rig::new(Port::new(), &horiz_scroll, MODES[0]);
    assert_eq!(rig.input.focus().order().iter().map(|id| id.as_str()).collect::<Vec<_>>(), ["h"]);
}

#[test]
fn disabled_button_is_skipped_in_order_but_keeps_focus_until_next_traversal() {
    let mut b_disabled = button("b", "go", 160.0, 48.0);
    if let Node::Button(btn) = &mut b_disabled {
        btn.enabled = ValBool::Bind(Bind {
            source: StateSource::Record(StateRef {
                provider: Some(PROVIDER.into()),
                schema: "gamecult.thing3.test.flag.v1".into(),
                key: "flag".into(),
            }),
            member: path(&["Enabled"]),
            format: None,
            transform: None,
        });
    }
    let doc = surface(
        indented("root", vec![button("a", "go", 160.0, 48.0), b_disabled, button("c", "go", 160.0, 48.0)]),
        vec![decl("go", &[])],
    );
    let mut port = Port::new();
    let flag_addr = Address {
        provider: PROVIDER.into(),
        schema: "gamecult.thing3.test.flag.v1".into(),
        key: "flag".into(),
    };
    let put_enabled = |port: &mut Port, enabled: bool| {
        let value = StateValue::Record(vec![("Enabled".into(), StateValue::Bool(enabled))]);
        let record = Record::State { schema: flag_addr.schema.clone(), value };
        port.records.insert(flag_addr.clone(), Entry { address: flag_addr.clone(), record });
    };
    put_enabled(&mut port, true);
    let mut rig = Rig::new(port, &doc, MODES[0]);
    assert_eq!(rig.input.focus().order().iter().map(|id| id.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);

    // Focus b via Tab twice
    rig.send(tab(false));
    rig.send(tab(false));
    assert_eq!(rig.input.focus().node().map(|n| n.as_str()), Some("b"));

    // Disable b and rebind: b leaves order, but keeps focus until the next traversal
    put_enabled(&mut rig.state, false);
    let limits = Limits::default();
    let resolved = resolve(&doc, &rig.state, &limits).tree.unwrap();
    let mut binder = Binder::new(limits);
    binder.bind(resolved, &mut rig.state, &mut rig.ledger);
    rig.tree = binder.tree(&rig.surface).unwrap().clone();
    rig.draw();
    assert_eq!(rig.input.focus().order().iter().map(|id| id.as_str()).collect::<Vec<_>>(), ["a", "c"]);
    assert_eq!(rig.input.focus().node().map(|n| n.as_str()), Some("b"));

    // Shift+Tab when unfocused lands on the last stop ("c").
    let mut rig0 = Rig::new(Port::new(), &surface(indented("root", vec![button("a", "go", 160.0, 48.0), button("c", "go", 160.0, 48.0)]), vec![decl("go", &[])]), MODES[0]);
    rig0.send(tab(true));
    assert_eq!(rig0.input.focus().node().map(|n| n.as_str()), Some("c"));

    // Next Tab steps from b's laid position forward to c; Shift+Tab from disabled b goes to a.
    rig.send(tab(false));
    assert_eq!(rig.input.focus().node().map(|n| n.as_str()), Some("c"));

    put_enabled(&mut rig.state, true);
    let resolved = resolve(&doc, &rig.state, &Limits::default()).tree.unwrap();
    let mut binder = Binder::new(Limits::default());
    binder.bind(resolved, &mut rig.state, &mut rig.ledger);
    rig.tree = binder.tree(&rig.surface).unwrap().clone();
    rig.draw();
    rig.send(tab(true));
    assert_eq!(rig.input.focus().node().map(|n| n.as_str()), Some("b"));
    put_enabled(&mut rig.state, false);
    let resolved = resolve(&doc, &rig.state, &Limits::default()).tree.unwrap();
    let mut binder = Binder::new(Limits::default());
    binder.bind(resolved, &mut rig.state, &mut rig.ledger);
    rig.tree = binder.tree(&rig.surface).unwrap().clone();
    rig.draw();
    rig.send(tab(true));
    assert_eq!(rig.input.focus().node().map(|n| n.as_str()), Some("a"));

    // Disabled first button ("a") wrapping backward on Shift+Tab lands on last ("c").
    let mut a_disabled = button("a", "go", 160.0, 48.0);
    if let Node::Button(btn) = &mut a_disabled {
        btn.enabled = ValBool::Bind(Bind {
            source: StateSource::Record(StateRef {
                provider: Some(PROVIDER.into()),
                schema: "gamecult.thing3.test.flag.v1".into(),
                key: "flag".into(),
            }),
            member: path(&["Enabled"]),
            format: None,
            transform: None,
        });
    }
    let doc_a = surface(
        indented("root", vec![a_disabled, button("c", "go", 160.0, 48.0)]),
        vec![decl("go", &[])],
    );
    let mut port_a = Port::new();
    put_enabled(&mut port_a, true);
    let mut rig_a = Rig::new(port_a, &doc_a, MODES[0]);
    rig_a.send(tab(false));
    assert_eq!(rig_a.input.focus().node().map(|n| n.as_str()), Some("a"));
    put_enabled(&mut rig_a.state, false);
    let resolved = resolve(&doc_a, &rig_a.state, &Limits::default()).tree.unwrap();
    let mut binder = Binder::new(Limits::default());
    binder.bind(resolved, &mut rig_a.state, &mut rig_a.ledger);
    rig_a.tree = binder.tree(&rig_a.surface).unwrap().clone();
    rig_a.draw();
    rig_a.send(tab(true));
    assert_eq!(rig_a.input.focus().node().map(|n| n.as_str()), Some("c"));
}

#[test]
fn slider_press_ignores_zero_width_track_and_nan_x() {
    let slider = Node::Slider(SliderNode { common: common("level"), min: fin(0.0), max: fin(100.0), step: non_neg(10.0), value: lit_number(0.0), commit: command("set"), on_scrub: None, enabled: None });
    let zero_doc = surface(column("root", Some((0.0, 40.0)), Overflow::Visible, vec![slider]), vec![decl("set", &["level"])]);
    let mut zero_rig = Rig::new(Port::new(), &zero_doc, MODES[0]);
    zero_rig.click((0.0, 5.0));
    assert!(zero_rig.draft("level").is_none());
    assert!(zero_rig.minted().is_empty());

    let mut rig = Rig::new(Port::new(), &lone_slider(0.0, 100.0, 10.0), MODES[0]);
    let y = rig.rect("level").y + 0.5;
    rig.click((f32::NAN, y));
    assert!(rig.draft("level").is_none());
    assert!(rig.minted().is_empty());
}

fn select_control(id: &str, cmd: &str) -> Node {
    Node::Select(SelectNode {
        common: common(id),
        options: OptionList::Literal(LiteralOptions {
            options: vec![
                SelectOption { value: "a".into(), label: "Alpha".into() },
                SelectOption { value: "b".into(), label: "Beta".into() },
            ],
        }),
        value: record_bind(path(&["Choice"]), None),
        on_change: command(cmd),
        enabled: None,
    })
}

fn select_session(owner: &str) -> crate::input::SessionOverlay {
    crate::input::SessionOverlay::select(
        nid(owner),
        vec![("a".into(), "Alpha".into()), ("b".into(), "Beta".into())],
    )
}

#[test]
fn session_overlay_skips_focus_order_hits_rows_without_blurring_and_light_dismisses() {
    let document = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![select_control("pick", "choose"), fixed("blank", 160.0, 80.0), button("other", "other", 160.0, 32.0)],
        ),
        vec![decl("choose", &[]), decl("other", &[])],
    );
    for mode in MODES {
        let mut rig = Rig::new(Port::new(), &document, mode);
        let session = select_session("pick");
        let (overlay, texts) = session.build_overlay();
        rig.input.open_session(session);
        rig.tree = rig.tree.with_overlay(overlay, texts).expect("splices");
        rig.draw();

        // Focus stays on owner, and no session node (including the scrollable list box) enters Focus::order.
        assert_eq!(rig.input.focus().node(), Some(&nid("pick")), "{mode:?}");
        let order: Vec<_> = rig.input.focus().order().iter().map(|id| id.as_str()).collect();
        assert_eq!(order, ["pick", "other"], "{mode:?}");

        // Also check a scrollable session Box with max_scroll > 0 is absent from Focus::order.
        let scroll_overlay = OverlayNode {
            common: common("pick/session/0"),
            anchor: Anchor::Node(AnchorNode { node: nid("pick") }),
            modal: false,
            dismiss: CommandRef::Param(param("__session_dismiss")),
            children: vec![column("pick/session/scroll", Some((160.0, 16.0)), Overflow::Scroll, vec![fixed("pick/session/tall", 160.0, 128.0)])],
        };
        let scroll_tree = rig.tree.resolved();
        let _ = scroll_tree;
        let base_tree = {
            let mut b = Binder::new(Limits::default());
            b.bind(rig.tree.resolved().clone(), &mut rig.state, &mut rig.ledger);
            b.tree(&rig.surface).unwrap().clone()
        };
        let with_scroll = base_tree.with_overlay(scroll_overlay, vec![]).unwrap();
        let laid_scroll = layout(&with_scroll, &rig.frame(), &mut Boxes).unwrap();
        assert!(laid_scroll.nodes.iter().find(|n| n.id.as_str() == "pick/session/scroll").unwrap().max_scroll.unwrap().1 > 0.0, "{mode:?}");
        let mut scroll_focus = super::focus::Focus::default();
        scroll_focus.reconcile(&with_scroll, &laid_scroll, &mut ScrollOffsets::default(), &HashSet::new(), None);
        assert!(!scroll_focus.order().iter().any(|id| id.as_str().contains("/session/")), "{mode:?}");

        // Clicking row 1 ("Beta") resolves to Choice("b"), keeps focus on owner, and closes session.
        let row1 = rig.rect("pick/session/4");
        assert_eq!(rig.click(inside(row1)), vec![], "{mode:?}");
        assert!(rig.input.session().is_none(), "{mode:?}");
        assert_eq!(rig.input.focus().node(), Some(&nid("pick")), "{mode:?}: focus stays on owner");
        assert_eq!(commands_of(&rig.minted()), ["choose"], "{mode:?}");
        assert_eq!(rig.draft("pick"), Some(InputValue::Choice(ChoiceValue { value: "b".into() })), "{mode:?}");

        // Re-open session: clicking outside (bottom of blank, below the overlay) light-dismisses
        // without clicking through; a second click outside clears focus.
        rig.input.open_session(select_session("pick"));
        let blank = rig.rect("blank");
        rig.click((blank.x + 0.5, blank.y + blank.h - 0.5));
        assert!(rig.input.session().is_none(), "{mode:?}");
        assert_eq!(rig.input.focus().node(), Some(&nid("pick")), "{mode:?}");
        rig.click((blank.x + 0.5, blank.y + blank.h - 0.5));
        assert!(rig.input.focus().node().is_none(), "{mode:?}");

        // Re-open session: clicking outside on another button light-dismisses without activating
        // that button; a second click activates it.
        rig.input.open_session(select_session("pick"));
        let other = rig.rect("other");
        rig.click((other.x + 0.5, other.y + other.h - 0.5));
        assert!(rig.input.session().is_none(), "{mode:?}");
        assert_eq!(rig.minted(), vec![], "{mode:?}: light dismiss must not click through");
        rig.click((other.x + 0.5, other.y + other.h - 0.5));
        assert_eq!(rig.input.focus().node(), Some(&nid("other")), "{mode:?}");
        assert_eq!(commands_of(&rig.minted()), ["other"], "{mode:?}");
    }
}

#[test]
fn session_overlay_escape_closes_before_modal_floor_and_tab_closes_when_owner_is_sole_stop() {
    // Inside a modal: Escape closes session without dismissing the modal.
    let dialog = column("dialog", Some((200.0, 96.0)), Overflow::Visible, vec![select_control("pick", "choose")]);
    let modal_doc = surface(
        column("root", None, Overflow::Visible, vec![button("behind", "behind", 200.0, 32.0), overlay("modal", true, vec![dialog])]),
        vec![decl("behind", &[]), decl("choose", &[]), decl("dismiss", &[])],
    );
    let mut rig = Rig::new(Port::new(), &modal_doc, MODES[0]);
    let session = select_session("pick");
    let (overlay_node, texts) = session.build_overlay();
    rig.input.open_session(session);
    rig.tree = rig.tree.with_overlay(overlay_node, texts).unwrap();
    rig.draw();
    assert_eq!(rig.input.focus().node(), Some(&nid("pick")));

    // First Escape closes only the session overlay, leaving the modal open.
    let esc = InputEvent::Key { key: crate::input::Key::Escape, modifiers: mods(), repeat: false };
    assert_eq!(rig.send(esc.clone()), vec![]);
    assert!(rig.input.session().is_none());
    assert!(rig.minted().is_empty(), "modal dismiss must not fire on first Escape");
    assert_eq!(rig.input.focus().node(), Some(&nid("pick")));

    // Second Escape dismisses the modal.
    assert_eq!(rig.send(esc), vec![]);
    assert_eq!(commands_of(&rig.minted()), ["dismiss"]);

    // Tab closes session even when owner is the sole stop in Focus::order.
    let sole_doc = surface(column("root", None, Overflow::Visible, vec![select_control("pick", "choose")]), vec![decl("choose", &[])]);
    let mut sole = Rig::new(Port::new(), &sole_doc, MODES[0]);
    let session = select_session("pick");
    let (overlay_node, texts) = session.build_overlay();
    sole.input.open_session(session);
    sole.tree = sole.tree.with_overlay(overlay_node, texts).unwrap();
    sole.draw();
    assert_eq!(sole.input.focus().order(), &[nid("pick")]);
    sole.send(tab(false));
    assert!(sole.input.session().is_none(), "Tab must close session even when owner is sole stop");
    assert_eq!(sole.input.focus().node(), Some(&nid("pick")));
}

#[test]
fn scrolled_interactive_node_uses_scrolled_placed_rect_and_hit_helpers_across_modes() {
    let mut canvas_box = match fixed("canvas", 160.0, 80.0) {
        Node::Box(b) => b,
        _ => unreachable!(),
    };
    canvas_box.on_pointer = Some(command("ptr"));
    canvas_box.on_wheel = Some(command("whl"));
    let spacer = fixed("top-spacer", 160.0, 60.0);
    let tail = fixed("tail", 160.0, 200.0);
    let scroller = column("scroller", Some((200.0, 100.0)), Overflow::Scroll, vec![spacer, Node::Box(canvas_box), tail]);
    let mut document = surface(
        column("root", None, Overflow::Visible, vec![scroller]),
        vec![
            CommandDecl {
                id: "ptr".into(),
                payload_schema: PointerEventPayload::SCHEMA_NAME.into(),
                captures: vec![],
                confirm: None,
            },
            CommandDecl {
                id: "whl".into(),
                payload_schema: WheelEventPayload::SCHEMA_NAME.into(),
                captures: vec![],
                confirm: None,
            },
        ],
    );
    document.shortcuts = vec![];

    for mode in MODES {
        let mut rig = Rig::new(Port::new(), &document, mode);
        // Scroll scroller down partially so canvas shifts upward inside scroller while remaining visible.
        let k = mode;
        let scroll_step = 40.0;
        let top_pt = inside(rig.rect("top-spacer"));
        rig.send(wheel(top_pt, (0.0, scroll_step), WheelUnit::Units));
        rig.draw();
        let scrolled_rect = rig.rect("canvas");
        let visible_rect = rig.rendered.placed.iter().find(|p| p.id == nid("canvas")).and_then(|p| p.visible).expect("canvas visible");
        let click_at = (visible_rect.x + visible_rect.w * 0.25, visible_rect.y + visible_rect.h * 0.5);
        let expected_x = f64::from(click_at.0 - scrolled_rect.x) / f64::from(scrolled_rect.w);
        let expected_y = f64::from(click_at.1 - scrolled_rect.y) / f64::from(scrolled_rect.h);

        assert!(
            super::hit::would_start_pointer_press(
                &rig.rendered,
                &rig.laid,
                &rig.tree,
                &Theme::std(),
                k,
                click_at,
                PointerButton::Primary,
                rig.input.session(),
                false,
            ),
            "{mode:?}"
        );
        assert!(
            super::hit::wheel_hits_node(
                &rig.rendered,
                &rig.laid,
                &rig.tree,
                &Theme::std(),
                &rig.scroll,
                k,
                16.0,
                click_at,
                0.0,
                10.0,
                thing_contract::WheelUnit::Units,
                &nid("canvas"),
                rig.input.session(),
            ),
            "{mode:?}"
        );

        rig.send(down(click_at));
        assert!(rig.input.has_active_pointer_press(), "{mode:?}");
        let minted = rig.minted();
        assert_eq!(minted.len(), 1, "{mode:?}");
        let payload = wire::decode_pointer_event(&minted[0].payload).unwrap();
        assert!(
            (payload.x.get() - expected_x).abs() < 1e-3 && (payload.y.get() - expected_y).abs() < 1e-3,
            "{mode:?}: {payload:?} vs ({expected_x}, {expected_y})"
        );

        // Silent drop clears active Press::Pointer without emitting Cancel.
        let surface_key = rig.surface.clone();
        rig.input.drop_press_silently(Some(&surface_key), &mut rig.drafts, &mut rig.commands);
        assert!(!rig.input.has_active_pointer_press(), "{mode:?}");
        assert!(rig.minted().is_empty(), "{mode:?}: drop_press_silently must not emit Cancel");

        // Scroll canvas completely out of scroller clip -> wheel_hits_node becomes false!
        rig.scroll.set(nid("scroller"), (0.0, 200.0 * k));
        rig.draw();
        assert!(
            !super::hit::wheel_hits_node(
                &rig.rendered,
                &rig.laid,
                &rig.tree,
                &Theme::std(),
                &rig.scroll,
                k,
                16.0,
                click_at,
                0.0,
                10.0,
                thing_contract::WheelUnit::Units,
                &nid("canvas"),
                rig.input.session(),
            ),
            "{mode:?}: scrolled out of Placed::visible must fail wheel_hits_node"
        );
    }
}

#[test]
fn wheel_hits_node_respects_nearer_child_on_wheel_and_modal_floor() {
    let mut inner_box = match fixed("inner", 80.0, 40.0) {
        Node::Box(b) => b,
        _ => unreachable!(),
    };
    inner_box.on_wheel = Some(command("whl2"));
    let mut outer_box = match column("outer", Some((160.0, 80.0)), Overflow::Visible, vec![Node::Box(inner_box)]) {
        Node::Box(b) => b,
        _ => unreachable!(),
    };
    outer_box.on_wheel = Some(command("whl1"));

    let whl_decl = |id: &str| CommandDecl {
        id: id.into(),
        payload_schema: WheelEventPayload::SCHEMA_NAME.into(),
        captures: vec![],
        confirm: None,
    };
    let doc_nested = surface(column("root", None, Overflow::Visible, vec![Node::Box(outer_box)]), vec![whl_decl("whl1"), whl_decl("whl2")]);
    let rig = Rig::new(Port::new(), &doc_nested, MODES[0]);
    let inner_pt = inside(rig.rect("inner"));
    // Nearer child on_wheel shadows parent on_wheel at inner_pt.
    assert!(super::hit::wheel_hits_node(
        &rig.rendered,
        &rig.laid,
        &rig.tree,
        &Theme::std(),
        &rig.scroll,
        1.0,
        16.0,
        inner_pt,
        0.0,
        10.0,
        thing_contract::WheelUnit::Units,
        &nid("inner"),
        None,
    ));
    assert!(!super::hit::wheel_hits_node(
        &rig.rendered,
        &rig.laid,
        &rig.tree,
        &Theme::std(),
        &rig.scroll,
        1.0,
        16.0,
        inner_pt,
        0.0,
        10.0,
        thing_contract::WheelUnit::Units,
        &nid("outer"),
        None,
    ));
}

#[test]
fn pointer_hit_handles_session_overlay_ghost_guard_and_modal_floor_ignore_defense_in_depth() {
    // 1. Open SessionOverlay covering a DropTarget Box underneath:
    //    - with session Some(_): returns (true, None) over dropdown (never a drop target!), (false, None) over empty space;
    //    - with session None (ghost overlay before redraw): sees through to underlying DropTarget!
    let sel = Node::Select(SelectNode {
        common: common("pick"),
        options: OptionList::Literal(LiteralOptions {
            options: vec![
                SelectOption { value: "a".into(), label: "Alpha".into() },
                SelectOption { value: "b".into(), label: "Beta".into() },
            ],
        }),
        value: record_bind(path(&["Choice"]), None),
        on_change: command("choose"),
        enabled: None,
    });
    let mut drop_box = painted("under-drop", 160.0, 80.0);
    if let Node::Box(b) = &mut drop_box {
        b.common.hit_mode = HitMode::DropTarget;
    }
    let d = surface(column("root", None, Overflow::Visible, vec![sel, drop_box]), vec![decl("choose", &[])]);
    let mut rig = Rig::new(Port::new(), &d, MODES[0]);
    let session = super::SessionOverlay::select(nid("pick"), vec![("a".into(), "Alpha".into()), ("b".into(), "Beta".into())]);
    let (ov, texts) = session.build_overlay();
    rig.tree = rig.tree.with_overlay(ov, texts).expect("splice session overlay");
    rig.input.open_session(session.clone());
    rig.draw();

    let row1 = rig.rect("pick/session/4");
    let under = rig.rect("under-drop");
    // Pick a point inside both session row 1 and under-drop below the Select control.
    let row_pt = (under.x + 4.0, under.y + 2.0);
    assert!(
        row_pt.0 >= row1.x && row_pt.0 < row1.x + row1.w && row_pt.1 >= row1.y && row_pt.1 < row1.y + row1.h,
        "point {row_pt:?} must be inside session row 1 {row1:?}"
    );
    let empty_pt = (350.0, 280.0);

    // Open session: dropdown reports (true, None) and never leaks under-drop!
    assert_eq!(super::hit::pointer_hit(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), 1.0, row_pt, Some(&session)), (true, None));
    assert_eq!(super::hit::pointer_hit(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), 1.0, empty_pt, Some(&session)), (false, None));

    // Ghost session (session = None before redraw): ignores ghost overlay and hits under-drop!
    let (over_ghost, target_ghost) = super::hit::pointer_hit(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), 1.0, row_pt, None);
    assert!(over_ghost);
    assert_eq!(target_ghost.expect("under-drop visible when session closed").node, "under-drop");

    // 2. modal_floor skips Overlay { modal: true, hit_mode: Ignore } (defense-in-depth).
    let mut modal_ign = overlay("modal-ign", true, vec![]);
    if let Node::Overlay(o) = &mut modal_ign {
        o.common.hit_mode = HitMode::Ignore;
    }
    let mut idx = HashMap::new();
    let laid = LaidTree {
        nodes: vec![
            crate::layout::LaidNode { id: nid("root"), parent: None, rect: Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 }, content: None, clip: None, max_scroll: None, control: None },
            crate::layout::LaidNode { id: nid("modal-ign"), parent: None, rect: Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 }, content: None, clip: None, max_scroll: None, control: None },
        ],
        diagnostics: vec![],
    };
    let root_node = fixed("root", 100.0, 100.0);
    idx.insert(&laid.nodes[0].id, &root_node);
    idx.insert(&laid.nodes[1].id, &modal_ign);
    assert_eq!(super::hit::modal_floor(&laid, &idx, &HashSet::new()), 0, "modal Overlay with HitMode::Ignore must not establish modal_floor");
}

#[test]
fn wants_wheel_delta_respects_scroll_boundaries_on_wheel_and_session() {
    // 1. Vertical + horizontal scrollable containers, plus an on_wheel sibling.
    let v_child = fixed("v-child", 100.0, 200.0);
    let v_scroller = column("v-scroll", Some((100.0, 60.0)), Overflow::Scroll, vec![v_child]);

    let h_child = fixed("h-child", 200.0, 40.0);
    let h_scroller = column("h-scroll", Some((100.0, 40.0)), Overflow::Scroll, vec![h_child]);

    let mut whl_box = match fixed("whl-box", 80.0, 40.0) {
        Node::Box(b) => b,
        _ => unreachable!(),
    };
    whl_box.on_wheel = Some(command("whl"));
    let whl_decl = CommandDecl {
        id: "whl".into(),
        payload_schema: WheelEventPayload::SCHEMA_NAME.into(),
        captures: vec![],
        confirm: None,
    };

    let sel = Node::Select(SelectNode {
        common: common("pick"),
        options: OptionList::Literal(LiteralOptions {
            options: vec![
                SelectOption { value: "a".into(), label: "Alpha".into() },
                SelectOption { value: "b".into(), label: "Beta".into() },
            ],
        }),
        value: record_bind(path(&["Choice"]), None),
        on_change: command("choose"),
        enabled: None,
    });

    // Nested scrollers: inner at bottom + outer scrollable -> true; both at bottom -> false.
    let nested_leaf = fixed("nested-leaf", 80.0, 120.0);
    let nested_inner = column("nested-inner", Some((80.0, 40.0)), Overflow::Scroll, vec![nested_leaf]);
    let nested_outer = column("nested-outer", Some((100.0, 30.0)), Overflow::Scroll, vec![nested_inner]);

    let doc = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![v_scroller, h_scroller, Node::Box(whl_box), sel, nested_outer],
        ),
        vec![whl_decl, decl("choose", &[])],
    );
    let mut rig = Rig::new(Port::new(), &doc, MODES[0]);
    let k = 1.0;

    let v_pt = inside(rig.rect("v-scroll"));
    let h_pt = inside(rig.rect("h-scroll"));
    let whl_pt = inside(rig.rect("whl-box"));
    let nested_pt = inside(rig.rect("nested-inner"));
    let outside_pt = (380.0, 280.0);

    // Zero delta (0.0, 0.0) always returns false, even over on_wheel or scrollable boxes.
    assert!(!super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, whl_pt, 0.0, 0.0, None));
    assert!(!super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, v_pt, 0.0, 0.0, None));

    // At top (scroll.y == 0): scrolling up (dy < 0) returns false; scrolling down (dy > 0) returns true.
    assert!(!super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, v_pt, 0.0, -10.0, None));
    assert!(super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, v_pt, 0.0, 10.0, None));

    // Mid-scroll: both up and down return true.
    let v_max = rig.laid.nodes.iter().find(|n| n.id == "v-scroll").unwrap().max_scroll.unwrap();
    rig.scroll.set(nid("v-scroll"), (0.0, v_max.1 * 0.5));
    assert!(super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, v_pt, 0.0, -10.0, None));
    assert!(super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, v_pt, 0.0, 10.0, None));

    // At bottom (scroll.y == max): scrolling down (dy > 0) returns false; scrolling up (dy < 0) returns true.
    rig.scroll.set(nid("v-scroll"), (0.0, v_max.1));
    assert!(super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, v_pt, 0.0, -10.0, None));
    assert!(!super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, v_pt, 0.0, 10.0, None));

    // Horizontal boundaries (dx < 0 at left, dx > 0 at right).
    let h_max = rig.laid.nodes.iter().find(|n| n.id == "h-scroll").unwrap().max_scroll.unwrap();
    assert!(!super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, h_pt, -10.0, 0.0, None));
    assert!(super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, h_pt, 10.0, 0.0, None));
    rig.scroll.set(nid("h-scroll"), (h_max.0, 0.0));
    assert!(super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, h_pt, -10.0, 0.0, None));
    assert!(!super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, h_pt, 10.0, 0.0, None));

    // Nested scrollers: inner at bottom + outer scrollable -> dy > 0 returns true; both at bottom -> false.
    let inner_max = rig.laid.nodes.iter().find(|n| n.id == "nested-inner").unwrap().max_scroll.unwrap();
    let outer_max = rig.laid.nodes.iter().find(|n| n.id == "nested-outer").unwrap().max_scroll.unwrap();
    rig.scroll.set(nid("nested-inner"), (0.0, inner_max.1));
    assert!(super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, nested_pt, 0.0, 10.0, None));
    rig.scroll.set(nid("nested-outer"), (0.0, outer_max.1));
    assert!(!super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, nested_pt, 0.0, 10.0, None));

    // on_wheel handler consumes non-zero wheel regardless of direction.
    assert!(super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, whl_pt, 0.0, -10.0, None));
    assert!(super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, whl_pt, 0.0, 10.0, None));

    // Off-surface returns false.
    assert!(!super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, outside_pt, 0.0, 10.0, None));

    // Open visible SessionOverlay consumes non-zero wheel over dropdown rows only, and rejects (0, 0).
    let session = super::SessionOverlay::select(nid("pick"), vec![("a".into(), "Alpha".into()), ("b".into(), "Beta".into())]);
    let (ov, texts) = session.build_overlay();
    rig.tree = rig.tree.with_overlay(ov, texts).expect("splice session overlay");
    rig.input.open_session(session.clone());
    rig.draw();
    let row0_pt = inside(rig.rect("pick/session/3"));
    assert!(!super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, row0_pt, 0.0, 0.0, Some(&session)));
    assert!(super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, row0_pt, 0.0, -10.0, Some(&session)));
    assert!(!super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, outside_pt, 0.0, 10.0, Some(&session)));

    // Hidden SessionOverlay returns false over dropdown row when nothing scrollable lies underneath.
    rig.rendered.hidden_by_host.insert(nid("pick"));
    assert!(!super::hit::wants_wheel_delta(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), &rig.scroll, k, row0_pt, 0.0, -10.0, Some(&session)));
}

#[test]
fn escape_blurs_focused_text_input_and_drops_wants_keyboard() {
    let make_ti = |id: &str| {
        Node::TextInput(TextInputNode {
            common: common(id),
            input_kind: InputKind::Text,
            placeholder: lit_text("Search..."),
            initial: lit_text("query"),
            multiline: false,
            submit: command("submit_search"),
            on_change: None,
            enabled: None,
            read_only: None,
            max_length: None,
        })
    };
    let doc = surface(
        column("root", None, Overflow::Visible, vec![make_ti("search")]),
        vec![decl("submit_search", &[])],
    );
    let mut rig = Rig::new(Port::new(), &doc, MODES[0]);
    let pt = inside(rig.rect("search"));

    // 1. Clicking TextInput focuses it and sets wants_keyboard == true.
    rig.click(pt);
    assert_eq!(rig.input.focus().node(), Some(&nid("search")));
    let hints_focused = rig.input.hints(
        &rig.rendered,
        &rig.laid,
        &rig.tree,
        &Theme::std(),
        1.0,
        Some(pt),
        &rig.surface,
        &rig.commands,
        false,
    );
    assert!(hints_focused.wants_keyboard);

    // 2. Modified Escape (Ctrl+Escape) must NOT blur the TextInput.
    let ctrl_esc = InputEvent::Key {
        key: crate::input::Key::Escape,
        modifiers: Modifiers { ctrl: true, ..mods() },
        repeat: false,
    };
    assert_eq!(rig.send(ctrl_esc), vec![]);
    assert_eq!(rig.input.focus().node(), Some(&nid("search")));

    // 3. Unmodified Escape blurs focus, ends any composition, and drops wants_keyboard to false.
    let esc = InputEvent::Key {
        key: crate::input::Key::Escape,
        modifiers: mods(),
        repeat: false,
    };
    assert_eq!(rig.send(esc), vec![]);
    assert_eq!(rig.input.focus().node(), None);
    let hints_blurred = rig.input.hints(
        &rig.rendered,
        &rig.laid,
        &rig.tree,
        &Theme::std(),
        1.0,
        Some(pt),
        &rig.surface,
        &rig.commands,
        false,
    );
    assert!(!hints_blurred.wants_keyboard);

    // 4. Inside a modal with a focused TextInput, Escape dismisses the modal FIRST instead of blurring only.
    let modal_doc = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![overlay("modal", true, vec![make_ti("modal-search")])],
        ),
        vec![decl("dismiss", &[]), decl("submit_search", &[])],
    );
    let mut modal_rig = Rig::new(Port::new(), &modal_doc, MODES[0]);
    let m_pt = inside(modal_rig.rect("modal-search"));
    modal_rig.click(m_pt);
    assert_eq!(modal_rig.input.focus().node(), Some(&nid("modal-search")));
    modal_rig.send(InputEvent::Key {
        key: crate::input::Key::Escape,
        modifiers: mods(),
        repeat: false,
    });
    assert_eq!(commands_of(&modal_rig.minted()), ["dismiss"]);
}

#[test]
fn path_node_transparent_fill_and_stroke_do_not_claim_surface() {
    let f64_fin = |v: f64| FiniteF64::try_new(v).unwrap();
    let rect_ops = vec![
        PathOp::MoveTo(PathMoveTo { x: f64_fin(0.0), y: f64_fin(0.0) }),
        PathOp::LineTo(PathLineTo { x: f64_fin(40.0), y: f64_fin(0.0) }),
        PathOp::LineTo(PathLineTo { x: f64_fin(40.0), y: f64_fin(40.0) }),
        PathOp::Close,
    ];
    let transparent = solid(ColorVal::Rgba(rgba_u8(0, 0, 0, 0)));
    let opaque = solid(ColorVal::Rgba(rgba_u8(200, 50, 50, 255)));
    let stroke_style = StrokeStyle {
        width: NonNegF64::try_new(2.0).unwrap(),
        cap: StrokeCap::Butt,
        join: StrokeJoin::Miter,
        miter_limit: FiniteF64::try_new(4.0).unwrap(),
    };
    let zero_stroke = StrokeStyle {
        width: NonNegF64::try_new(0.0).unwrap(),
        cap: StrokeCap::Butt,
        join: StrokeJoin::Miter,
        miter_limit: FiniteF64::try_new(4.0).unwrap(),
    };

    // 1. Alpha-0 fill and no stroke -> over_surface == false (passes clicks through to 3D).
    let p_alpha0 = path_node("p-alpha0", 40.0, 40.0, rect_ops.clone(), None, Some(transparent.clone()), None, None, None);

    // 2. Alpha-0 fill overriding an opaque StyleClass.base.path_fill -> over_surface == false.
    let mut p_override = match path_node("p-override", 40.0, 40.0, rect_ops.clone(), None, Some(transparent.clone()), None, None, None) {
        Node::Path(p) => p,
        _ => unreachable!(),
    };
    p_override.common.style_class = Some("opaque-path".into());

    // 3. Zero-width stroke with opaque stroke_paint and no fill -> over_surface == false.
    let p_zero_stroke = path_node("p-zero-stroke", 40.0, 40.0, rect_ops.clone(), None, None, Some(zero_stroke), Some(opaque.clone()), None);

    // 4. Positive-width stroke with alpha-0 stroke_paint overriding opaque StyleClass.base.path_stroke_paint -> over_surface == false.
    let mut p_alpha0_stroke = match path_node("p-alpha0-stroke", 40.0, 40.0, rect_ops.clone(), None, None, Some(stroke_style.clone()), Some(transparent), None) {
        Node::Path(p) => p,
        _ => unreachable!(),
    };
    p_alpha0_stroke.common.style_class = Some("opaque-stroke-path".into());

    // 5. Opaque fill -> over_surface == true.
    let p_opaque_fill = path_node("p-opaque-fill", 40.0, 40.0, rect_ops.clone(), None, Some(opaque.clone()), None, None, None);

    // 6. Visible opaque stroke (width > 0) with no fill -> over_surface == true.
    let p_opaque_stroke = path_node("p-opaque-stroke", 40.0, 40.0, rect_ops.clone(), None, None, Some(stroke_style.clone()), Some(opaque), None);

    // 7. Inherited opaque StyleClass.base.path_fill with p.fill == None -> over_surface == true.
    let mut p_class_fill = match path_node("p-class-fill", 40.0, 40.0, rect_ops, None, None, None, None, None) {
        Node::Path(p) => p,
        _ => unreachable!(),
    };
    p_class_fill.common.style_class = Some("opaque-path".into());

    let mut doc = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![
                p_alpha0,
                Node::Path(p_override),
                p_zero_stroke,
                Node::Path(p_alpha0_stroke),
                p_opaque_fill,
                p_opaque_stroke,
                Node::Path(p_class_fill),
            ],
        ),
        vec![],
    );
    doc.styles = Some(vec![
        StyleClass {
            name: "opaque-path".into(),
            base: Some(StyleOverride {
                background: None,
                border: None,
                radii: None,
                shadow: None,
                opacity: None,
                text_color: None,
                path_fill: Some(StaticFillPaint::Solid(StaticSolidFill {
                    color: ColorRef::Rgba(rgba_u8(10, 200, 10, 255)),
                })),
                path_stroke_paint: None,
                cursor: None,
            }),
            states: None,
        },
        StyleClass {
            name: "opaque-stroke-path".into(),
            base: Some(StyleOverride {
                background: None,
                border: None,
                radii: None,
                shadow: None,
                opacity: None,
                text_color: None,
                path_fill: None,
                path_stroke_paint: Some(StaticFillPaint::Solid(StaticSolidFill {
                    color: ColorRef::Rgba(rgba_u8(10, 10, 200, 255)),
                })),
                cursor: None,
            }),
            states: None,
        },
    ]);

    let rig = Rig::new(Port::new(), &doc, MODES[0]);
    let hints_at = |id: &str| {
        let pt = inside(rig.rect(id));
        rig.input.hints(
            &rig.rendered,
            &rig.laid,
            &rig.tree,
            &Theme::std(),
            1.0,
            Some(pt),
            &rig.surface,
            &rig.commands,
            false,
        )
    };

    assert!(!hints_at("p-alpha0").over_surface, "alpha-0 PathNode fill must not steal clicks");
    assert!(!hints_at("p-alpha0").wants_pointer);
    assert!(!hints_at("p-override").over_surface, "alpha-0 PathNode fill overriding opaque class path_fill must pass through");
    assert!(!hints_at("p-zero-stroke").over_surface, "zero-width PathNode stroke must not claim surface");
    assert!(!hints_at("p-alpha0-stroke").over_surface, "alpha-0 PathNode stroke_paint overriding opaque class path_stroke_paint must pass through");
    assert!(hints_at("p-opaque-fill").over_surface, "opaque PathNode fill must claim surface");
    assert!(hints_at("p-opaque-stroke").over_surface, "visible opaque PathNode stroke (width > 0) must claim surface");
    assert!(hints_at("p-class-fill").over_surface, "inherited opaque class path_fill must claim surface");
}

#[test]
fn path_node_invalid_cross_channel_aborts_draw_and_passes_through() {
    let f64_fin = |v: f64| FiniteF64::try_new(v).unwrap();
    let rect_ops = vec![
        PathOp::MoveTo(PathMoveTo { x: f64_fin(0.0), y: f64_fin(0.0) }),
        PathOp::LineTo(PathLineTo { x: f64_fin(40.0), y: f64_fin(0.0) }),
        PathOp::LineTo(PathLineTo { x: f64_fin(40.0), y: f64_fin(40.0) }),
        PathOp::Close,
    ];
    let opaque = solid(ColorVal::Rgba(rgba_u8(200, 50, 50, 255)));
    let valid_stroke = StrokeStyle {
        width: NonNegF64::try_new(2.0).unwrap(),
        cap: StrokeCap::Butt,
        join: StrokeJoin::Miter,
        miter_limit: FiniteF64::try_new(4.0).unwrap(),
    };
    let zero_stroke = StrokeStyle {
        width: NonNegF64::try_new(0.0).unwrap(),
        cap: StrokeCap::Butt,
        join: StrokeJoin::Miter,
        miter_limit: FiniteF64::try_new(4.0).unwrap(),
    };
    let invalid_gradient = FillPaint::Gradient(Gradient {
        gradient_kind: GradientKind::Linear(LinearGradient {
            start_x: f64_fin(0.0),
            start_y: f64_fin(0.0),
            end_x: f64_fin(1.0),
            end_y: f64_fin(0.0),
            units: None,
        }),
        stops: vec![],
    });
    let pre_expanded_ops = vec![PathOp::Line(PathLine {
        x0: f64_fin(0.0),
        y0: f64_fin(0.0),
        w0: NonNegF64::try_new(2.0).unwrap(),
        x1: f64_fin(40.0),
        y1: f64_fin(0.0),
        w1: NonNegF64::try_new(2.0).unwrap(),
        cap: StrokeCap::Butt,
    })];

    // 1. Opaque fill + stroke width 0 -> lower_path aborts early and draws nothing.
    let p_opaque_fill_zero_stroke = path_node(
        "p-fill-zero-stroke",
        40.0,
        40.0,
        rect_ops.clone(),
        None,
        Some(opaque.clone()),
        Some(zero_stroke),
        Some(opaque.clone()),
        None,
    );
    // 2. Opaque fill + invalid stroke gradient -> lower_path aborts early and draws nothing.
    let p_opaque_fill_bad_stroke_grad = path_node(
        "p-fill-bad-stroke-grad",
        40.0,
        40.0,
        rect_ops.clone(),
        None,
        Some(opaque.clone()),
        Some(valid_stroke.clone()),
        Some(invalid_gradient.clone()),
        None,
    );
    // 3. Invalid fill gradient + opaque stroke -> lower_path aborts early and draws nothing.
    let p_bad_fill_grad_opaque_stroke = path_node(
        "p-bad-fill-grad-stroke",
        40.0,
        40.0,
        rect_ops,
        None,
        Some(invalid_gradient),
        Some(valid_stroke.clone()),
        Some(opaque.clone()),
        None,
    );
    // 4. Pre-expanded op + stroke -> split-lowered and painted with stroke_paint (claims surface).
    let p_pre_expanded_with_stroke = path_node(
        "p-pre-expanded-stroke",
        40.0,
        40.0,
        pre_expanded_ops.clone(),
        None,
        Some(opaque.clone()),
        Some(valid_stroke.clone()),
        Some(opaque.clone()),
        None,
    );
    // 5. Pre-expanded op + stroke + alpha-0 stroke_paint -> opaque fill unused, passes through.
    let transparent = solid(ColorVal::Rgba(rgba_u8(200, 50, 50, 0)));
    let p_pre_expanded_transparent_stroke = path_node(
        "p-pre-expanded-transparent-stroke",
        40.0,
        40.0,
        pre_expanded_ops,
        None,
        Some(opaque),
        Some(valid_stroke),
        Some(transparent),
        None,
    );

    let doc = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![
                p_opaque_fill_zero_stroke,
                p_opaque_fill_bad_stroke_grad,
                p_bad_fill_grad_opaque_stroke,
                p_pre_expanded_with_stroke,
                p_pre_expanded_transparent_stroke,
            ],
        ),
        vec![],
    );
    let rig = Rig::new(Port::new(), &doc, MODES[0]);
    let hints_at = |id: &str| {
        let pt = inside(rig.rect(id));
        rig.input.hints(
            &rig.rendered,
            &rig.laid,
            &rig.tree,
            &Theme::std(),
            1.0,
            Some(pt),
            &rig.surface,
            &rig.commands,
            false,
        )
    };

    assert!(!hints_at("p-fill-zero-stroke").over_surface, "opaque fill + zero-width stroke aborts lower_path and must pass through");
    assert!(!hints_at("p-fill-bad-stroke-grad").over_surface, "opaque fill + invalid stroke gradient aborts lower_path and must pass through");
    assert!(!hints_at("p-bad-fill-grad-stroke").over_surface, "invalid fill gradient + opaque stroke aborts lower_path and must pass through");
    assert!(hints_at("p-pre-expanded-stroke").over_surface, "pre-expanded op + stroke split-lowers and claims surface");
    assert!(!hints_at("p-pre-expanded-transparent-stroke").over_surface, "pre-expanded op + stroke with alpha-0 stroke_paint passes through");
}

// ----- H15b: double/triple-click selection & TextNode.selectable tests -----

struct MonoMeasure;

impl MonoMeasure {
    fn full_text(req: &TextRequest) -> String {
        if !req.spans.is_empty() {
            req.spans.iter().map(|s| s.text).collect()
        } else {
            req.text.to_string()
        }
    }
}

impl Measure for MonoMeasure {
    fn measure(&mut self, leaf: &Leaf, _: Constraint) -> (f32, f32) {
        match leaf {
            Leaf::TextInput { multiline, .. } => (240.0, if *multiline { 72.0 } else { 24.0 }),
            Leaf::Text { content, spans, .. } => {
                let s = if !spans.is_empty() {
                    spans.iter().map(|sp| sp.text).collect::<String>()
                } else if let crate::bind::Bound::Text(t) = content {
                    t.clone()
                } else {
                    String::new()
                };
                let lines: Vec<&str> = s.split('\n').collect();
                let max_chars = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
                ((max_chars as f32 * 8.0).max(8.0), lines.len() as f32 * 16.0)
            }
            Leaf::Toggle { .. } => (40.0, 20.0),
            Leaf::Slider { .. } => (160.0, 20.0),
            Leaf::Select { .. } => (160.0, 24.0),
            Leaf::Image { .. } => (0.0, 0.0),
        }
    }

    fn text(&mut self, req: &TextRequest, _: f32) -> TextLayout {
        use crate::layout::{Stop, TextDir, TextLine, TextRunSpan};
        let full = Self::full_text(req);
        let mut lines = Vec::new();
        let mut offset = 0usize;
        for (row, seg) in full.split('\n').enumerate() {
            let line_start = offset;
            let line_end = line_start + seg.len();
            let mut stops = Vec::new();
            let mut spans = Vec::new();
            if req.geometry {
                for (col, (rel, _)) in seg.char_indices().enumerate() {
                    stops.push(Stop { byte: (line_start + rel) as u32, x: col as f32 * 8.0 });
                }
                let end_x = seg.chars().count() as f32 * 8.0;
                stops.push(Stop { byte: line_end as u32, x: end_x });
                if end_x > 0.0 {
                    spans.push(TextRunSpan {
                        dir: TextDir::Ltr,
                        byte_range: (line_start as u32, line_end as u32),
                        x_min: 0.0,
                        x_max: end_x,
                        span_index: None,
                    });
                }
            }
            lines.push(TextLine {
                y: row as f32 * 16.0,
                height: 16.0,
                runs: Vec::new(),
                source: (line_start as u32, line_end as u32),
                stops,
                spans,
            });
            offset = line_end + 1;
        }
        TextLayout { lines }
    }
}

struct TextRig {
    tree: BoundTree,
    laid: LaidTree,
    rendered: Rendered,
    scale: f32,
    surface: String,
    state: Port,
    ledger: Ledger,
    input: Input,
    commands: Commands,
    drafts: Drafts,
    scroll: ScrollOffsets,
    ids: Counter,
    now: Timestamp,
}

impl TextRig {
    fn new(mut state: Port, document: &SurfaceDocument, scale: f32) -> Self {
        state.put(&document.provider_id, document);
        let limits = Limits::default();
        let resolved = resolve(document, &state, &limits).tree.expect("resolves");
        let mut ledger = Ledger::new();
        let mut binder = Binder::new(limits);
        binder.bind(resolved, &mut state, &mut ledger);
        let tree = binder.tree(&document.record_key()).expect("bound").clone();
        let mut rig = Self {
            laid: LaidTree { nodes: vec![], diagnostics: vec![] },
            rendered: Rendered {
                ir: crate::render::RenderIr::default(),
                placed: vec![],
                diagnostics: vec![],
                hidden_by_host: Default::default(),
                clips: vec![],
            },
            tree,
            scale,
            surface: document.record_key(),
            state,
            ledger,
            input: Input::new(),
            commands: Commands::new("renderer.test", 15_000, 500),
            drafts: Drafts::new(),
            scroll: ScrollOffsets::default(),
            ids: Counter::default(),
            now: Timestamp(1_000),
        };
        rig.draw();
        rig
    }

    fn draw(&mut self) {
        let frame = LayoutFrame { viewport: VIEWPORT, scale: self.scale };
        let mut m = MonoMeasure;
        self.laid = layout(&self.tree, &frame, &mut m).expect("lays out");
        self.input.reconcile(
            &self.tree,
            &self.laid,
            &mut self.scroll,
            &mut self.drafts,
            &mut self.commands,
            &HashSet::new(),
        );
        let states = self.commands.view(&self.surface);
        let theme = Theme::std();
        let input = RenderInput {
            scale: self.scale,
            viewport: VIEWPORT,
            scroll: &self.scroll,
            theme: &theme,
            session: Session::new(&self.drafts, &states)
                .with_focus(self.input.focus_view())
                .with_text_selection(self.input.text_selection_view()),
        };
        self.rendered = render(&self.tree, &self.laid, &input, &mut m);
    }

    fn rebind(&mut self, doc: &SurfaceDocument) {
        self.state.put(&doc.provider_id, doc);
        let limits = Limits::default();
        let resolved = resolve(doc, &self.state, &limits).tree.expect("resolves");
        let mut binder = Binder::new(limits);
        binder.bind(resolved, &mut self.state, &mut self.ledger);
        self.tree = binder.tree(&doc.record_key()).expect("bound").clone();
        self.draw();
    }

    fn placed(&self, id: &str) -> crate::render::Placed {
        self.rendered
            .placed
            .iter()
            .find(|p| p.id.as_str() == id)
            .unwrap_or_else(|| panic!("no placed {id}"))
            .clone()
    }

    fn send(&mut self, event: InputEvent) -> (Vec<Diagnostic>, Option<String>) {
        let theme = Theme::std();
        let seen = Seen {
            rendered: &self.rendered,
            laid: &self.laid,
            tree: &self.tree,
            scale: self.scale,
            line: theme.text["body"].size,
            scrollbar: theme.scrollbar,
            theme: &theme,
        };
        let mut m = MonoMeasure;
        let mut clipboard = None;
        let mut owners = Owners {
            commands: &mut self.commands,
            drafts: &mut self.drafts,
            scroll: &mut self.scroll,
            ids: &mut self.ids,
            port: &mut self.state,
            ledger: &mut self.ledger,
            measure: &mut m,
            clipboard: &mut clipboard,
        };
        let said = self.input.event(&event, &seen, &mut owners, self.now);
        (said, clipboard)
    }

    fn click_at(&mut self, at: (f32, f32)) {
        self.send(down(at));
        self.send(up(at));
    }

    fn edit(&self, id: &str) -> (u32, u32) {
        let e = self.drafts.edit(&self.surface, &nid(id)).expect("edit");
        (e.anchor, e.focus)
    }

    fn hints_at(&self, pt: Option<(f32, f32)>) -> super::HostHints {
        self.input.hints(
            &self.rendered,
            &self.laid,
            &self.tree,
            &Theme::std(),
            self.scale,
            pt,
            &self.surface,
            &self.commands,
            false,
        )
    }
}

fn ti_with(id: &str, initial: &str, multiline: bool) -> Node {
    Node::TextInput(TextInputNode {
        common: common(id),
        multiline,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text(initial),
        submit: command("submit"),
        on_change: None,
        enabled: None,
        read_only: None,
        max_length: None,
    })
}

fn selectable_text(id: &str, s: &str) -> Node {
    Node::Text(TextNode {
        common: common(id),
        content: lit_text(s),
        style_token: "body".into(),
        wrap: false,
        max_lines: None,
        selectable: true,
        ellipsis: None,
        axes: vec![],
        features: vec![],
        palette: None,
        spans: None,
    })
}

#[test]
fn text_input_multi_click_word_line_cycle_slop_window_and_drag_extend() {
    let doc = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![
                ti_with("single", "foo_bar   --- café", false),
                ti_with("multi", "alpha beta\ngamma delta\nomega", true),
            ],
        ),
        vec![decl("submit", &[])],
    );
    let mut rig = TextRig::new(Port::new(), &doc, 1.0);
    let single_c = rig.placed("single").content.unwrap();
    let multi_c = rig.placed("multi").content.unwrap();

    // 1. Double-click on "foo_bar" (char 2 = 'o' at x = 16) selects whole identifier (0..7)
    let p_word = (single_c.x + 16.0, single_c.y + 4.0);
    rig.click_at(p_word);
    assert_eq!(rig.edit("single"), (2, 2));
    rig.now = Timestamp(1_200);
    rig.click_at(p_word);
    assert_eq!(rig.edit("single"), (0, 7));

    // 2. Triple-click (within 500ms) selects whole single-line text (0..len)
    rig.now = Timestamp(1_700); // exact 500ms boundary still counts!
    rig.click_at(p_word);
    let single_len = "foo_bar   --- café".len() as u32;
    assert_eq!(rig.edit("single"), (0, single_len));

    // 3. 4th click cycles back to single-click caret
    rig.now = Timestamp(1_800);
    rig.click_at(p_word);
    assert_eq!(rig.edit("single"), (2, 2));

    // 4. >500ms resets streak to 1
    rig.now = Timestamp(2_301);
    rig.click_at(p_word);
    assert_eq!(rig.edit("single"), (2, 2));

    // 5. Spatial slop: <= 4.0px keeps streak; > 4.0px resets streak
    rig.now = Timestamp(2_400);
    rig.click_at((p_word.0 + 3.0, p_word.1 + 2.0)); // 9 + 4 = 13 <= 16 -> dbl-click!
    assert_eq!(rig.edit("single"), (0, 7));

    rig.now = Timestamp(2_500);
    rig.click_at((p_word.0 + 8.0, p_word.1 + 2.0)); // dx=5 -> 25 > 16 -> resets to 1
    assert_eq!(rig.edit("single"), (3, 3));

    // 6. Whitespace run & punctuation run & multi-byte UTF-8 double-click
    rig.now = Timestamp(4_000);
    let p_space = (single_c.x + 8.0 * 8.0, single_c.y + 4.0); // index 8 in "   "
    rig.click_at(p_space);
    rig.now = Timestamp(4_100);
    rig.click_at(p_space);
    assert_eq!(rig.edit("single"), (7, 10));

    rig.now = Timestamp(5_000);
    let p_punct = (single_c.x + 11.0 * 8.0, single_c.y + 4.0); // index 11 in "---"
    rig.click_at(p_punct);
    rig.now = Timestamp(5_100);
    rig.click_at(p_punct);
    assert_eq!(rig.edit("single"), (10, 13));

    rig.now = Timestamp(6_000);
    let p_utf8 = (single_c.x + 17.0 * 8.0, single_c.y + 4.0); // 'é' in "café"
    rig.click_at(p_utf8);
    rig.now = Timestamp(6_100);
    rig.click_at(p_utf8);
    assert_eq!(rig.edit("single"), (14, single_len));

    // 7. Non-monotonic clock resets streak to 1
    rig.now = Timestamp(5_900);
    rig.click_at(p_utf8);
    assert_eq!(rig.edit("single"), (17, 17));

    // 8. Double-click + drag backward past anchor word keeps original anchor word selected!
    // In "alpha beta\ngamma delta\nomega", "delta" is bytes 17..22 (cols 6..11 on line 1)
    rig.now = Timestamp(7_000);
    let p_delta = (multi_c.x + 8.0 * 8.0, multi_c.y + 20.0); // inside "delta"
    rig.click_at(p_delta);
    rig.now = Timestamp(7_100);
    rig.send(down(p_delta)); // 2nd click -> word "delta" (17..22)
    assert_eq!(rig.edit("multi"), (17, 22));
    // Drag backward to "gamma" (col 1 on line 1 -> byte 12 in 11..16)
    rig.send(InputEvent::PointerMove {
        at: (multi_c.x + 8.0, multi_c.y + 20.0),
        buttons: 1,
        modifiers: mods(),
    });
    assert_eq!(rig.edit("multi"), (22, 11)); // anchor stays at end of "delta" (22), caret at start of "gamma" (11)
    rig.send(up((multi_c.x + 8.0, multi_c.y + 20.0)));

    // 9. Triple-click line select on multiline + drag backward to line 0 keeps line 1 selected
    rig.now = Timestamp(8_000);
    rig.click_at(p_delta);
    rig.now = Timestamp(8_100);
    rig.click_at(p_delta);
    rig.now = Timestamp(8_200);
    rig.send(down(p_delta)); // 3rd click -> line 1 "gamma delta" (11..22)
    assert_eq!(rig.edit("multi"), (11, 22));
    rig.send(InputEvent::PointerMove {
        at: (multi_c.x + 8.0, multi_c.y + 4.0), // line 0 "alpha beta" (0..10)
        buttons: 1,
        modifiers: mods(),
    });
    assert_eq!(rig.edit("multi"), (22, 0));
    rig.send(up((multi_c.x + 8.0, multi_c.y + 4.0)));

    // 10. clear_focus resets click streak
    rig.now = Timestamp(9_000);
    rig.click_at(p_word);
    rig.input.clear_focus(&rig.surface, &mut rig.drafts);
    rig.now = Timestamp(9_100);
    rig.click_at(p_word);
    assert_eq!(rig.edit("single"), (2, 2));
}

#[test]
fn selectable_text_node_select_copy_shortcuts_cursor_modal_escape_and_cleanup() {
    let custom_cursor_text = match selectable_text("custom-cursor", "custom") {
        Node::Text(mut t) => {
            t.common.cursor = CursorIcon::Pointer;
            Node::Text(t)
        }
        _ => unreachable!(),
    };
    let card_with_selectable = Node::Box(BoxNode {
        common: common("card"),
        style: BoxStyle {
            size: size2(px(120.0), px(24.0)),
            padding: edges(px(0.0)),
            gap: size2(px(0.0), px(0.0)),
            grow: non_neg(0.0),
            ..style()
        },
        paint: plain_paint(),
        role: Role::Group,
        children: vec![selectable_text("card-text", "inside card")],
        on_pointer: Some(command("ptr")),
        on_wheel: None,
        tooltip_node: None,
    });
    let mut btn_child = selectable_text("btn-label", "Click");
    if let Node::Text(ref mut t) = btn_child {
        t.selectable = true;
    }
    let btn = Node::Button(ButtonNode {
        common: common("btn"),
        content: vec![btn_child],
        on_activate: command("submit"),
        enabled: lit_bool(true),
        active: None,
        tooltip_node: None,
        arg: None,
    });
    let doc = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![
                ti_with("ti", "editme", false),
                selectable_text("sel", "hello world\nsecond line"),
                custom_cursor_text,
                card_with_selectable,
                btn,
            ],
        ),
        vec![
            decl("submit", &[]),
            decl("dismiss", &[]),
            CommandDecl {
                id: "ptr".into(),
                payload_schema: PointerEventPayload::SCHEMA_NAME.into(),
                captures: vec![],
                confirm: None,
            },
        ],
    );

    let mut rig = TextRig::new(Port::new(), &doc, 1.0);
    let sel_rect = rig.placed("sel").rect;
    let ti_c = rig.placed("ti").content.unwrap();

    // Hovering selectable text yields CursorShape::Text without setting wants_keyboard
    let p_sel = (sel_rect.x + 2.0 * 8.0, sel_rect.y + 4.0);
    let hover_hints = rig.hints_at(Some(p_sel));
    assert_eq!(hover_hints.cursor_shape, super::CursorShape::Text);
    assert!(!hover_hints.wants_keyboard);

    // Explicit common.cursor on TextNode is NOT overridden by CursorShape::Text
    let custom_rect = rig.placed("custom-cursor").rect;
    assert_eq!(
        rig.hints_at(Some((custom_rect.x + 4.0, custom_rect.y + 4.0))).cursor_shape,
        super::CursorShape::Pointer
    );

    // Ancestor Control (Button) beats selectable TextNode child on both cursor and click!
    let btn_rect = rig.placed("btn-label").rect;
    assert_eq!(
        rig.hints_at(Some((btn_rect.x + 4.0, btn_rect.y + 4.0))).cursor_shape,
        super::CursorShape::Pointer
    );
    rig.click_at((btn_rect.x + 4.0, btn_rect.y + 4.0));
    assert!(rig.input.text_selection().is_none());
    assert_eq!(commands_of(&rig.commands.take_outbound()), ["submit"]);

    // Selectable TextNode inside clickable Box(on_pointer) selects text instead of firing Box.on_pointer
    let card_text_rect = rig.placed("card-text").rect;
    rig.send(down((card_text_rect.x + 4.0, card_text_rect.y + 4.0)));
    assert!(rig.input.text_selection().is_some());
    assert!(rig.commands.take_outbound().is_empty());
    rig.send(up((card_text_rect.x + 4.0, card_text_rect.y + 4.0)));

    // Focus TextInput first, then click selectable TextNode -> blurs TextInput & never sets focus/wants_keyboard
    rig.click_at((ti_c.x + 8.0, ti_c.y + 4.0));
    assert_eq!(rig.input.focus().node(), Some(&nid("ti")));

    // Click-drag across "hello world" (bytes 0..5)
    rig.now = Timestamp(2_000);
    rig.send(down((sel_rect.x, sel_rect.y + 4.0)));
    assert_eq!(rig.input.focus().node(), None);
    rig.send(InputEvent::PointerMove {
        at: (sel_rect.x + 5.0 * 8.0, sel_rect.y + 4.0),
        buttons: 1,
        modifiers: mods(),
    });
    rig.send(up((sel_rect.x + 5.0 * 8.0, sel_rect.y + 4.0)));
    assert!(!rig.hints_at(Some(p_sel)).wants_keyboard);

    let (_, clip) = rig.send(InputEvent::Key {
        key: Key::Char('c'),
        modifiers: Modifiers { ctrl: true, ..mods() },
        repeat: false,
    });
    assert_eq!(clip.as_deref(), Some("hello"));

    // Double-click "world" (cols 6..11) + Cmd+C copy
    rig.now = Timestamp(3_000);
    let p_world = (sel_rect.x + 8.0 * 8.0, sel_rect.y + 4.0);
    rig.click_at(p_world);
    rig.now = Timestamp(3_100);
    rig.click_at(p_world);
    let (_, clip) = rig.send(InputEvent::Key {
        key: Key::Char('c'),
        modifiers: Modifiers { meta: true, ..mods() },
        repeat: false,
    });
    assert_eq!(clip.as_deref(), Some("world"));

    // Triple-click line 1 ("second line") + Ctrl+C copy
    rig.now = Timestamp(4_000);
    let p_line2 = (sel_rect.x + 2.0 * 8.0, sel_rect.y + 20.0);
    rig.click_at(p_line2);
    rig.now = Timestamp(4_100);
    rig.click_at(p_line2);
    rig.now = Timestamp(4_200);
    rig.click_at(p_line2);
    let (_, clip) = rig.send(InputEvent::Key {
        key: Key::Char('c'),
        modifiers: Modifiers { ctrl: true, ..mods() },
        repeat: false,
    });
    assert_eq!(clip.as_deref(), Some("second line"));

    // Ctrl+A selects entire TextNode content + Ctrl+C copies all
    rig.send(InputEvent::Key {
        key: Key::Char('a'),
        modifiers: Modifiers { ctrl: true, ..mods() },
        repeat: false,
    });
    let (_, clip) = rig.send(InputEvent::Key {
        key: Key::Char('c'),
        modifiers: Modifiers { ctrl: true, ..mods() },
        repeat: false,
    });
    assert_eq!(clip.as_deref(), Some("hello world\nsecond line"));

    // Click empty space clears selection
    rig.click_at((390.0, 310.0));
    assert!(rig.input.text_selection().is_none());

    // Rebind with selectable flipped to false clears active text_selection in reconcile
    rig.now = Timestamp(5_000);
    rig.click_at(p_world);
    rig.now = Timestamp(5_100);
    rig.click_at(p_world);
    assert!(rig.input.text_selection().is_some());
    let mut doc_non_sel = doc.clone();
    if let Node::Box(ref mut b) = doc_non_sel.root
        && let Node::Text(ref mut t) = b.children[1]
    {
        t.selectable = false;
    }
    rig.rebind(&doc_non_sel);
    assert!(rig.input.text_selection().is_none());

    // Inside a modal: Escape clears text_selection BEFORE dismissing modal!
    let modal_doc = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![overlay("modal", true, vec![selectable_text("modal-txt", "copy inside modal")])],
        ),
        vec![decl("dismiss", &[])],
    );
    let mut m_rig = TextRig::new(Port::new(), &modal_doc, 1.0);
    let m_rect = m_rig.placed("modal-txt").rect;
    m_rig.now = Timestamp(1_000);
    m_rig.click_at((m_rect.x + 8.0, m_rect.y + 4.0));
    m_rig.now = Timestamp(1_100);
    m_rig.click_at((m_rect.x + 8.0, m_rect.y + 4.0));
    assert!(m_rig.input.text_selection().is_some());

    // Ctrl+C works inside modal; Ctrl+Shift+C and Alt+C do NOT copy
    let (_, c_shift) = m_rig.send(InputEvent::Key {
        key: Key::Char('c'),
        modifiers: Modifiers { ctrl: true, shift: true, ..mods() },
        repeat: false,
    });
    assert_eq!(c_shift, None);
    let (_, c_alt) = m_rig.send(InputEvent::Key {
        key: Key::Char('c'),
        modifiers: Modifiers { alt: true, ..mods() },
        repeat: false,
    });
    assert_eq!(c_alt, None);
    let (_, m_clip) = m_rig.send(InputEvent::Key {
        key: Key::Char('c'),
        modifiers: Modifiers { ctrl: true, ..mods() },
        repeat: false,
    });
    assert_eq!(m_clip.as_deref(), Some("copy"));

    // 1st Escape clears selection ONLY (modal stays open, dismiss NOT fired)
    m_rig.send(InputEvent::Key { key: Key::Escape, modifiers: mods(), repeat: false });
    assert!(m_rig.input.text_selection().is_none());
    assert!(m_rig.commands.take_outbound().is_empty());

    // 2nd Escape dismisses modal
    m_rig.send(InputEvent::Key { key: Key::Escape, modifiers: mods(), repeat: false });
    assert_eq!(commands_of(&m_rig.commands.take_outbound()), ["dismiss"]);

    // Zero-width single-click on TextNode.selectable inside modal does NOT swallow Escape!
    let mut m_rig2 = TextRig::new(Port::new(), &modal_doc, 1.0);
    let m_rect2 = m_rig2.placed("modal-txt").rect;
    m_rig2.now = Timestamp(1_000);
    m_rig2.click_at((m_rect2.x + 8.0, m_rect2.y + 4.0));
    assert!(
        m_rig2
            .input
            .text_selection()
            .is_some_and(|s| s.anchor == s.caret),
        "single click creates zero-width selection"
    );
    m_rig2.send(InputEvent::Key { key: Key::Escape, modifiers: mods(), repeat: false });
    assert!(m_rig2.input.text_selection().is_none());
    assert_eq!(
        commands_of(&m_rig2.commands.take_outbound()),
        ["dismiss"],
        "1st Escape on zero-width selection must dismiss modal"
    );
}

#[test]
fn non_primary_click_and_wheel_reset_click_streak() {
    let doc = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![
                ti_with("ti", "alpha beta", false),
                selectable_text("sel", "gamma delta"),
            ],
        ),
        vec![decl("submit", &[])],
    );
    let mut rig = TextRig::new(Port::new(), &doc, 1.0);
    let ti_c = rig.placed("ti").content.unwrap();
    let sel_r = rig.placed("sel").rect;
    let p_ti = (ti_c.x + 16.0, ti_c.y + 4.0);
    let p_sel = (sel_r.x + 16.0, sel_r.y + 4.0);

    // Left -> Right -> Left within 500ms/4px resets streak on TextInput
    rig.now = Timestamp(1_000);
    rig.click_at(p_ti);
    assert_eq!(rig.edit("ti"), (2, 2));
    rig.now = Timestamp(1_100);
    rig.send(InputEvent::PointerDown { at: p_ti, button: PointerButton::Secondary, modifiers: mods() });
    rig.send(InputEvent::PointerUp { at: p_ti, button: PointerButton::Secondary, modifiers: mods() });
    rig.now = Timestamp(1_200);
    rig.click_at(p_ti);
    assert_eq!(rig.edit("ti"), (2, 2), "Right click must break click streak");

    // Left -> Middle -> Left within 500ms/4px resets streak on TextInput
    rig.now = Timestamp(1_300);
    rig.send(InputEvent::PointerDown { at: p_ti, button: PointerButton::Middle, modifiers: mods() });
    rig.send(InputEvent::PointerUp { at: p_ti, button: PointerButton::Middle, modifiers: mods() });
    rig.now = Timestamp(1_400);
    rig.click_at(p_ti);
    assert_eq!(rig.edit("ti"), (2, 2), "Middle click must break click streak");

    // Left -> Wheel -> Left within 500ms/4px resets streak on selectable TextNode
    rig.now = Timestamp(2_000);
    rig.click_at(p_sel);
    let s1 = rig.input.text_selection().unwrap().clone();
    assert_eq!((s1.anchor, s1.caret), (2, 2));
    rig.now = Timestamp(2_100);
    rig.send(wheel(p_sel, (0.0, 10.0), WheelUnit::Units));
    rig.now = Timestamp(2_200);
    rig.click_at(p_sel);
    let s2 = rig.input.text_selection().unwrap().clone();
    assert_eq!((s2.anchor, s2.caret), (2, 2), "Wheel must break click streak");
}

#[test]
fn set_node_transforms_revealing_modal_clears_background_text_selection_so_escape_dismisses_modal() {
    use crate::{Config, Core, FrameInput, NodeTransformOverride, Ports};
    let doc = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![
                selectable_text("bg", "background text"),
                overlay("modal", true, vec![fixed("modal-box", 80.0, 40.0)]),
            ],
        ),
        vec![decl("dismiss", &[])],
    );
    let mut state = Port::new();
    state.put(&doc.provider_id, &doc);
    let mut core = Core::new(Config::new("renderer.test"), Box::new(MonoMeasure));
    core.show(doc.provider_id.clone(), doc.record_key());
    let mut ids = Counter::default();

    // Hide modal initially via set_node_transforms
    core.set_node_transforms(
        &doc.record_key(),
        &[("modal", NodeTransformOverride { visible: Some(false), ..Default::default() })],
    )
    .unwrap();
    core.frame(
        FrameInput { now: Timestamp(100), viewport: VIEWPORT, scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut ids },
    );

    // Double-click background selectable text to create a non-empty text_selection
    let p_bg = (8.0, 8.0);
    core.frame(
        FrameInput {
            now: Timestamp(200),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![down(p_bg), up(p_bg)],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    let out_dbl = core.frame(
        FrameInput {
            now: Timestamp(300),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![down(p_bg), up(p_bg)],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    let sel_color = Theme::std().colors["thing.selection"];
    assert!(
        out_dbl.ir.ops.iter().any(|op| matches!(
            op,
            crate::render::RenderOp::FillRect { fill: crate::render::FillPaint::Solid(c), .. } if *c == sel_color
        )),
        "background text_selection must be active before modal opens"
    );

    // Reveal modal via set_node_transforms (background selection becomes unreachable below modal_floor)
    core.set_node_transforms(
        &doc.record_key(),
        &[("modal", NodeTransformOverride { visible: Some(true), ..Default::default() })],
    )
    .unwrap();
    core.frame(
        FrameInput { now: Timestamp(400), viewport: VIEWPORT, scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut ids },
    );

    // Escape must dismiss the modal on 1st press (not swallowed by unreachable background selection)
    let out_esc = core.frame(
        FrameInput {
            now: Timestamp(500),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![InputEvent::Key { key: Key::Escape, modifiers: mods(), repeat: false }],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(commands_of(&out_esc.outbound), ["dismiss"]);
}

#[test]
fn selectable_text_with_drag_starts_item_drag_not_text_select() {
    let mut drag_text = selectable_text("drag-sel", "draggable selectable");
    if let Node::Text(ref mut t) = drag_text {
        t.common.drag = Some(DragConfig {
            payload: lit_text("drag-payload"),
            threshold_px: NonNegF64::try_new(4.0).unwrap(),
            ghost_opacity: None,
            hide_off_surface: false,
            on_drag_start: None,
            on_drop: command("drop"),
            on_cancel: None,
        });
    }
    let doc = surface(
        column("root", None, Overflow::Visible, vec![drag_text]),
        vec![CommandDecl {
            id: "drop".into(),
            payload_schema: DragEventPayload::SCHEMA_NAME.into(),
            captures: vec![],
            confirm: None,
        }],
    );
    let surface_key = doc.record_key();
    let mut state = Port::new();
    state.put(&doc.provider_id, &doc);
    let resolved = crate::resolve::ResolvedTree::from_document_unchecked(doc);
    let mut ledger = Ledger::new();
    let mut binder = Binder::new(Limits::default());
    binder.bind(resolved, &mut state, &mut ledger);
    let tree = binder.tree(&surface_key).unwrap().clone();
    let mut rig = TextRig {
        laid: LaidTree { nodes: vec![], diagnostics: vec![] },
        rendered: Rendered {
            ir: crate::render::RenderIr::default(),
            placed: vec![],
            diagnostics: vec![],
            hidden_by_host: Default::default(),
            clips: vec![],
        },
        tree,
        scale: 1.0,
        surface: surface_key,
        state,
        ledger,
        input: Input::new(),
        commands: Commands::new("renderer.test", 15_000, 500),
        drafts: Drafts::new(),
        scroll: ScrollOffsets::default(),
        ids: Counter::default(),
        now: Timestamp(1_000),
    };
    rig.draw();
    let r = rig.placed("drag-sel").rect;
    let p0 = (r.x + 4.0, r.y + 4.0);
    let p1 = (r.x + 20.0, r.y + 4.0);

    rig.send(down(p0));
    assert!(rig.input.text_selection().is_none(), "drag TextNode must enter PendingDrag, not TextSelect");
    rig.send(InputEvent::PointerMove { at: p1, buttons: 1, modifiers: mods() });
    assert_eq!(rig.input.dragging_node(), Some("drag-sel"));
    assert!(rig.input.text_selection().is_none());
    rig.send(up(p1));
    assert_eq!(commands_of(&rig.commands.take_outbound()), ["drop"]);
}

#[test]
fn password_masks_blocks_copy_cut_compose_selects_all_on_dblclick_and_forces_single_line() {
    use super::edit::{mask_password, masked_to_raw_byte, raw_to_masked_byte};
    use crate::{Config, Core, FrameInput, Ports};

    // 1. Uniform bullet masking & exact bidirectional byte mapping across ASCII, 4-byte emoji, 3-byte CJK
    let secret = "a😀漢";
    assert_eq!(mask_password(secret), "•••");
    assert_eq!(raw_to_masked_byte(secret, 0), 0);
    assert_eq!(raw_to_masked_byte(secret, 1), 3);
    assert_eq!(raw_to_masked_byte(secret, 5), 6);
    assert_eq!(raw_to_masked_byte(secret, 8), 9);
    assert_eq!(masked_to_raw_byte(secret, 0), 0);
    assert_eq!(masked_to_raw_byte(secret, 3), 1);
    assert_eq!(masked_to_raw_byte(secret, 6), 5);
    assert_eq!(masked_to_raw_byte(secret, 9), 8);

    // 2. Password with multiline: true authored -> forced single-line, Enter submits, Compose ignored,
    //    ImeRequest == None, wants_keyboard == true, Ctrl+C/X blocked, dblclick selects all.
    let pw = Node::TextInput(TextInputNode {
        common: common("pw"),
        multiline: true,
        input_kind: InputKind::Password,
        placeholder: lit_text(""),
        initial: lit_text("ab cde"),
        submit: command("login"),
        on_change: Some(command("live")),
        enabled: None,
        read_only: None,
        max_length: None,
    });
    let doc = surface(
        column("root", Some((100.0, 48.0)), Overflow::Visible, vec![pw]),
        vec![decl("login", &["pw"]), decl("live", &[])],
    );
    let mut state = Port::new();
    state.put(&doc.provider_id, &doc);
    let mut core = Core::new(Config::new("renderer.test"), Box::new(MonoMeasure));
    core.show(doc.provider_id.clone(), doc.record_key());
    let mut ids = Counter::default();

    let f0 = core.frame(
        FrameInput { now: Timestamp(10), viewport: VIEWPORT, scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut ids },
    );
    let pw_box = f0
        .ir
        .ops
        .iter()
        .find_map(|op| match *op {
            crate::render::RenderOp::StrokeRect { rect, .. } => Some(rect),
            _ => None,
        })
        .expect("pw stroke rect");
    let content = Rect { x: pw_box.x + 2.0, y: pw_box.y + 2.0, w: pw_box.w - 4.0, h: pw_box.h - 4.0 };
    assert!(f0.ime.is_none());

    // Click at 16px (2 bullets in) -> focuses, sets wants_keyboard = true, ime = None
    let click_2 = (content.x + 16.0, content.y + 4.0);
    let f1 = core.frame(
        FrameInput {
            now: Timestamp(20),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![down(click_2), up(click_2)],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f1.ime.is_none(), "Password must never emit ImeRequest");
    assert!(core.host_hints(None).wants_keyboard, "focused Password must report wants_keyboard == true");

    // Compose is ignored on Password
    let f_comp = core.frame(
        FrameInput {
            now: Timestamp(30),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![InputEvent::Compose { text: "か".into(), cursor: None }],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f_comp.ime.is_none());

    // Insert at clicked offset 2 ("ab| cde") with embedded '\n' (stripped because forced single-line)
    let f_ins = core.frame(
        FrameInput {
            now: Timestamp(40),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![InputEvent::Text("!\n?".into())],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(f_ins.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "ab!? cde".into() }));

    // Double-click at bullet 0 selects ENTIRE input (0..8), NOT just word "ab!?", and Ctrl+C / Ctrl+X are blocked
    let click_0 = (content.x + 2.0, content.y + 4.0);
    core.frame(
        FrameInput { now: Timestamp(100), viewport: VIEWPORT, scale: 1.0, events: vec![down(click_0), up(click_0)] },
        Ports { state: &mut state, ids: &mut ids },
    );
    let f_dbl = core.frame(
        FrameInput {
            now: Timestamp(200),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![
                down(click_0),
                InputEvent::PointerMove { at: (content.x + 24.0, content.y + 4.0), buttons: 1, modifiers: mods() },
                up((content.x + 24.0, content.y + 4.0)),
                InputEvent::Key { key: Key::Char('c'), modifiers: Modifiers { ctrl: true, ..mods() }, repeat: false },
            ],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(f_dbl.clipboard, None, "Ctrl+C must be blocked on Password");

    let f_cut = core.frame(
        FrameInput {
            now: Timestamp(210),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![InputEvent::Key { key: Key::Char('x'), modifiers: Modifiers { ctrl: true, ..mods() }, repeat: false }],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(f_cut.clipboard, None, "Ctrl+X must be blocked on Password");
    assert!(f_cut.outbound.is_empty(), "Ctrl+X on Password must not mutate or fire on_change");

    // Plain Enter submits unmasked secret (does NOT insert newline despite multiline: true!)
    let f_sub = core.frame(
        FrameInput {
            now: Timestamp(220),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![InputEvent::Key { key: Key::Enter, modifiers: mods(), repeat: false }],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(commands_of(&f_sub.outbound), ["login"]);
    assert_eq!(f_sub.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "ab!? cde".into() }));

    // Horizontal scroll reveal still runs on narrow Password input (40 chars > 100px) while ime stays None
    let long_pw = "0123456789abcdefghijklmnopqrstuvwxyzABCD";
    let f_long = core.frame(
        FrameInput {
            now: Timestamp(230),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![
                InputEvent::Text(long_pw.into()),
                InputEvent::Key { key: Key::End, modifiers: mods(), repeat: false },
            ],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f_long.ime.is_none());
    let mut rig_scroll = TextRig::new(Port::new(), &doc, 1.0);
    let r_content = rig_scroll.placed("pw").content.unwrap();
    rig_scroll.click_at((r_content.x + 4.0, r_content.y + 4.0));
    rig_scroll.send(InputEvent::Text(long_pw.into()));
    rig_scroll.send(InputEvent::Key { key: Key::End, modifiers: mods(), repeat: false });
    let (_, scroll_ime) = super::edit::reconcile_views(
        &rig_scroll.tree,
        &rig_scroll.rendered,
        &mut rig_scroll.drafts,
        rig_scroll.input.focus_view(),
        1.0,
        &mut MonoMeasure,
    );
    assert!(scroll_ime.is_none());
    let view = super::edit::view(&rig_scroll.tree, Some(&rig_scroll.drafts), "pw");
    assert!(view.0 > 0.0, "horizontal scroll reveal must update Edit.view.0 for long Password, got {view:?}");

    // Word navigation & word deletion must treat Password as a single opaque unit (never reveal word boundaries)
    let mut pw_word = TextRig::new(Port::new(), &doc, 1.0);
    let pw_rect = pw_word.placed("pw").content.unwrap();
    pw_word.click_at((pw_rect.x + 2.0, pw_rect.y + 4.0));
    pw_word.send(InputEvent::Key { key: Key::Char('a'), modifiers: Modifiers { ctrl: true, ..mods() }, repeat: false });
    pw_word.send(InputEvent::Text("alpha beta".into()));
    assert_eq!(super::edit::shown_clamped(&pw_word.tree, Some(&pw_word.drafts), "pw"), "alpha beta");
    // Ctrl+Left from end (10) must jump straight to 0 (not to "beta" at 6)
    pw_word.send(InputEvent::Key { key: Key::Left, modifiers: Modifiers { ctrl: true, ..mods() }, repeat: false });
    assert_eq!(pw_word.edit("pw").1, 0, "Ctrl+Left on Password must jump to 0 without leaking word boundary");
    // Ctrl+Right from 0 must jump straight to end (10)
    pw_word.send(InputEvent::Key { key: Key::Right, modifiers: Modifiers { ctrl: true, ..mods() }, repeat: false });
    assert_eq!(pw_word.edit("pw").1, 10, "Ctrl+Right on Password must jump to end without leaking word boundary");
    // Ctrl+Backspace at end must delete entire password, not just "beta"
    pw_word.send(InputEvent::Key { key: Key::Backspace, modifiers: Modifiers { ctrl: true, ..mods() }, repeat: false });
    assert_eq!(super::edit::shown_clamped(&pw_word.tree, Some(&pw_word.drafts), "pw"), "", "Ctrl+Backspace on Password must delete the entire secret");
    // Ctrl+Delete at 0 must delete entire password
    pw_word.send(InputEvent::Text("alpha beta".into()));
    pw_word.send(InputEvent::Key { key: Key::Home, modifiers: mods(), repeat: false });
    pw_word.send(InputEvent::Key { key: Key::Delete, modifiers: Modifiers { ctrl: true, ..mods() }, repeat: false });
    assert_eq!(super::edit::shown_clamped(&pw_word.tree, Some(&pw_word.drafts), "pw"), "", "Ctrl+Delete on Password must delete the entire secret");

    // pending_wants_keyboard must NOT treat Compose as blocking Escape on Password
    let mut core_pending = Core::new(Config::new("renderer.test"), Box::new(MonoMeasure));
    core_pending.show(doc.provider_id.clone(), doc.record_key());
    let mut p_state = Port::new();
    p_state.put(&doc.provider_id, &doc);
    let mut p_ids = Counter::default();
    core_pending.frame(FrameInput { now: Timestamp(1), viewport: VIEWPORT, scale: 1.0, events: vec![] }, Ports { state: &mut p_state, ids: &mut p_ids });
    core_pending.frame(FrameInput { now: Timestamp(2), viewport: VIEWPORT, scale: 1.0, events: vec![down(click_0), up(click_0)] }, Ports { state: &mut p_state, ids: &mut p_ids });
    assert!(core_pending.host_hints(None).wants_keyboard);
    assert!(
        !core_pending.pending_wants_keyboard(
            &[
                InputEvent::Compose { text: "か".into(), cursor: None },
                InputEvent::Key { key: Key::Escape, modifiers: mods(), repeat: false },
            ],
            true,
        ),
        "Compose on Password must not block Escape in pending_wants_keyboard"
    );
}

#[test]
fn enabled_on_all_four_controls_blocks_input_skips_tab_and_reconciles_dynamic_disable() {
    let flag_bind = |key: &str| {
        ValBool::Bind(Bind {
            source: StateSource::Record(StateRef {
                provider: Some(PROVIDER.into()),
                schema: "gamecult.thing3.test.flag.v1".into(),
                key: key.into(),
            }),
            member: path(&["Enabled"]),
            format: None,
            transform: None,
        })
    };
    let set_flag = |port: &mut Port, key: &str, enabled: bool| {
        let addr = Address {
            provider: PROVIDER.into(),
            schema: "gamecult.thing3.test.flag.v1".into(),
            key: key.into(),
        };
        let value = StateValue::Record(vec![("Enabled".into(), StateValue::Bool(enabled))]);
        let record = Record::State { schema: addr.schema.clone(), value };
        port.records.insert(addr.clone(), Entry { address: addr, record });
    };

    // 1. Const-disabled controls + reactive controls + CompositionDocument Param("on") expansion
    let comp_doc = CompositionDocument {
        publisher: PROVIDER.into(),
        name: seg("comp-controls"),
        version: ver(1),
        params: vec![
            ParamDecl { name: "on".into(), kind: ParamKind::Bool },
            ParamDecl { name: "flip".into(), kind: ParamKind::Command },
            ParamDecl { name: "slide".into(), kind: ParamKind::Command },
            ParamDecl { name: "scrub".into(), kind: ParamKind::Command },
            ParamDecl { name: "sub".into(), kind: ParamKind::Command },
            ParamDecl { name: "pick".into(), kind: ParamKind::Command },
        ],
        body: boxed(
            "croot",
            vec![
                Node::Toggle(ToggleNode {
                    common: common("ctog"),
                    checked: lit_bool(false),
                    on_change: CommandRef::Param(param("flip")),
                    enabled: Some(ValBool::Param(param("on"))),
                }),
                Node::Slider(SliderNode {
                    common: common("csld"),
                    min: fin(0.0),
                    max: fin(100.0),
                    step: non_neg(10.0),
                    value: lit_number(20.0),
                    commit: CommandRef::Param(param("slide")),
                    on_scrub: Some(CommandRef::Param(param("scrub"))),
                    enabled: Some(ValBool::Param(param("on"))),
                }),
                Node::TextInput(TextInputNode {
                    common: common("cti"),
                    multiline: false,
                    input_kind: InputKind::Text,
                    placeholder: lit_text(""),
                    initial: lit_text("hi"),
                    submit: CommandRef::Param(param("sub")),
                    on_change: None,
                    enabled: Some(ValBool::Param(param("on"))),
                    read_only: None,
                    max_length: None,
                }),
                Node::Select(SelectNode {
                    common: common("csel"),
                    options: OptionList::Literal(LiteralOptions {
                        options: vec![
                            SelectOption { value: "a".into(), label: "Alpha".into() },
                            SelectOption { value: "b".into(), label: "Beta".into() },
                        ],
                    }),
                    value: record_bind(path(&["Choice"]), None),
                    on_change: CommandRef::Param(param("pick")),
                    enabled: Some(ValBool::Param(param("on"))),
                }),
            ],
        ),
    };
    let cmd_arg = |name: &str, cmd_name: &str| Arg {
        name: name.into(),
        value: std::boxed::Box::new(ArgValue::Command(CommandArg { command: command(cmd_name) })),
    };
    let use_off = Node::Use(UseNode {
        common: common("off"),
        composition: CompositionRef { publisher: PROVIDER.into(), name: seg("comp-controls"), version: ver(1) },
        args: vec![
            Arg {
                name: "on".into(),
                value: std::boxed::Box::new(ArgValue::Bool(BoolArg { value: false })),
            },
            cmd_arg("flip", "flip"),
            cmd_arg("slide", "slide"),
            cmd_arg("scrub", "scrub"),
            cmd_arg("sub", "sub"),
            cmd_arg("pick", "pick"),
        ],
    });
    let dyn_tog = Node::Toggle(ToggleNode {
        common: common("dtog"),
        checked: lit_bool(false),
        on_change: command("flip"),
        enabled: Some(flag_bind("f_tog")),
    });
    let dyn_sld = Node::Slider(SliderNode {
        common: common("dsld"),
        min: fin(0.0),
        max: fin(100.0),
        step: non_neg(10.0),
        value: lit_number(10.0),
        commit: command("slide"),
        on_scrub: Some(command("scrub")),
        enabled: Some(flag_bind("f_sld")),
    });
    let dyn_ti = Node::TextInput(TextInputNode {
        common: common("dti"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("abc"),
        submit: command("sub"),
        on_change: None,
        enabled: Some(flag_bind("f_ti")),
        read_only: None,
        max_length: None,
    });
    let dyn_sel = Node::Select(SelectNode {
        common: common("dsel"),
        options: OptionList::Literal(LiteralOptions {
            options: vec![
                SelectOption { value: "a".into(), label: "Alpha".into() },
                SelectOption { value: "b".into(), label: "Beta".into() },
            ],
        }),
        value: record_bind(path(&["Choice"]), None),
        on_change: command("pick"),
        enabled: Some(flag_bind("f_sel")),
    });
    let doc = surface(
        column("root", None, Overflow::Visible, vec![use_off, dyn_tog, dyn_sld, dyn_ti, dyn_sel]),
        vec![
            decl("flip", &[]),
            decl("slide", &[]),
            decl("scrub", &[]),
            decl("sub", &["dti"]),
            decl("pick", &[]),
        ],
    );

    let mut port = Port::new();
    let comp_addr = Address {
        provider: comp_doc.publisher.clone(),
        schema: CompositionDocument::SCHEMA_NAME.into(),
        key: comp_doc.record_key(),
    };
    port.records.insert(comp_addr.clone(), Entry { address: comp_addr, record: Record::Composition(comp_doc) });
    for k in ["f_tog", "f_sld", "f_ti", "f_sel"] {
        set_flag(&mut port, k, true);
    }
    let mut rig = Rig::new(port, &doc, MODES[0]);
    let res_diag = resolve(&doc, &rig.state, &Limits::default()).diagnostics;
    assert!(res_diag.is_empty(), "resolve diagnostics: {res_diag:?}");

    // Const-disabled composition controls are skipped in Tab order
    assert_eq!(
        rig.input.focus().order().iter().map(|s| s.as_str()).collect::<Vec<_>>(),
        ["dtog", "dsld", "dti", "dsel"]
    );

    // Clicking disabled controls does not focus, open session, scrub slider, or mint commands
    for id in ["off/ctog", "off/csld", "off/cti", "off/csel"] {
        let pt = inside(rig.rect(id));
        let hints = rig.input.hints(&rig.rendered, &rig.laid, &rig.tree, &Theme::std(), 1.0, Some(pt), &rig.surface, &rig.commands, false);
        assert_eq!(hints.cursor_shape, super::CursorShape::Default, "disabled {id} cursor must be Default");
        let said = rig.click(pt);
        assert!(said.is_empty());
        assert!(rig.minted().is_empty());
        assert!(rig.input.session().is_none());
        assert_eq!(rig.input.focus().node(), None);
    }

    // Dynamic disable while Slider is actively dragging -> cancels drag, restores draft, drops scrub, blurs focus!
    let sld_pt = (rig.rect("dsld").x + 80.0, rig.rect("dsld").y + 10.0);
    rig.send(down(sld_pt));
    assert_eq!(rig.input.focus().node().map(|s| s.as_str()), Some("dsld"));
    assert!(rig.draft("dsld").is_some());
    assert_eq!(commands_of(&rig.minted()), ["scrub"]);
    set_flag(&mut rig.state, "f_sld", false);
    let resolved = resolve(&doc, &rig.state, &Limits::default()).tree.unwrap();
    let mut binder = Binder::new(Limits::default());
    binder.bind(resolved, &mut rig.state, &mut rig.ledger);
    rig.tree = binder.tree(&rig.surface).unwrap().clone();
    rig.draw();
    assert_eq!(rig.input.focus().node(), None, "disabled Slider must blur immediately");
    assert_eq!(rig.draft("dsld"), None, "disabled Slider must restore prior draft");
    rig.send(up(sld_pt));
    assert!(rig.minted().is_empty(), "releasing cancelled Slider drag must not commit");

    // Dynamic disable while Select SessionOverlay is open -> closes session and blurs focus
    let sel_pt = inside(rig.rect("dsel"));
    rig.click(sel_pt);
    assert!(rig.input.session().is_some());
    assert_eq!(rig.input.focus().node().map(|s| s.as_str()), Some("dsel"));
    set_flag(&mut rig.state, "f_sel", false);
    let resolved = resolve(&doc, &rig.state, &Limits::default()).tree.unwrap();
    let mut binder = Binder::new(Limits::default());
    binder.bind(resolved, &mut rig.state, &mut rig.ledger);
    rig.tree = binder.tree(&rig.surface).unwrap().clone();
    rig.draw();
    assert!(rig.input.session().is_none(), "disabled Select must close open SessionOverlay");
    assert_eq!(rig.input.focus().node(), None, "disabled Select must blur immediately");

    // Dynamic disable while TextInput is focused + composing -> ends compose and blurs focus
    let ti_pt = inside(rig.rect("dti"));
    rig.click(ti_pt);
    rig.send(InputEvent::Compose { text: "あ".into(), cursor: None });
    assert_eq!(rig.input.focus().node().map(|s| s.as_str()), Some("dti"));
    set_flag(&mut rig.state, "f_ti", false);
    let resolved = resolve(&doc, &rig.state, &Limits::default()).tree.unwrap();
    let mut binder = Binder::new(Limits::default());
    binder.bind(resolved, &mut rig.state, &mut rig.ledger);
    rig.tree = binder.tree(&rig.surface).unwrap().clone();
    rig.draw();
    assert_eq!(rig.input.focus().node(), None, "disabled TextInput must blur immediately");
    assert!(rig.drafts.edit(&rig.surface, "dti").is_none_or(|e| e.compose.is_none()));

    // Dynamic disable while Toggle is focused -> blurs focus
    let tog_pt = inside(rig.rect("dtog"));
    rig.send(down(tog_pt));
    assert_eq!(rig.input.focus().node().map(|s| s.as_str()), Some("dtog"));
    set_flag(&mut rig.state, "f_tog", false);
    let resolved = resolve(&doc, &rig.state, &Limits::default()).tree.unwrap();
    let mut binder = Binder::new(Limits::default());
    binder.bind(resolved, &mut rig.state, &mut rig.ledger);
    rig.tree = binder.tree(&rig.surface).unwrap().clone();
    rig.draw();
    assert_eq!(rig.input.focus().node(), None, "disabled Toggle must blur immediately");
    rig.send(up(tog_pt));
    assert!(rig.minted().is_empty());
}

#[test]
fn read_only_allows_navigation_selection_copy_and_blocks_all_mutations_and_submit() {
    use crate::{Config, Core, FrameInput, Ports};
    let ro = Node::TextInput(TextInputNode {
        common: common("ro"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("hello world 0123456789abcdefghijklmnopqrstuvwxyz"),
        submit: command("sub"),
        on_change: Some(command("live")),
        enabled: None,
        read_only: Some(true),
        max_length: None,
    });
    let ro_pw = Node::TextInput(TextInputNode {
        common: common("ropw"),
        multiline: false,
        input_kind: InputKind::Password,
        placeholder: lit_text(""),
        initial: lit_text("secret"),
        submit: command("sub"),
        on_change: None,
        enabled: None,
        read_only: Some(true),
        max_length: None,
    });
    let doc = surface(
        column("root", Some((100.0, 96.0)), Overflow::Visible, vec![ro, ro_pw]),
        vec![decl("sub", &["ro"]), decl("live", &[])],
    );
    let mut state = Port::new();
    state.put(&doc.provider_id, &doc);
    let mut core = Core::new(Config::new("renderer.test"), Box::new(MonoMeasure));
    core.show(doc.provider_id.clone(), doc.record_key());
    let mut ids = Counter::default();

    let f_init = core.frame(
        FrameInput { now: Timestamp(10), viewport: VIEWPORT, scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut ids },
    );
    let ro_box = f_init
        .ir
        .ops
        .iter()
        .find_map(|op| match *op {
            crate::render::RenderOp::StrokeRect { rect, .. } => Some(rect),
            _ => None,
        })
        .expect("ro stroke rect");
    let ro_content = Rect { x: ro_box.x + 2.0, y: ro_box.y + 2.0, w: ro_box.w - 4.0, h: ro_box.h - 4.0 };
    let click_ro = (ro_content.x + 16.0, ro_content.y + 4.0);

    // Focus, double-click word "hello", Ctrl+C copies "hello", ImeRequest == None, wants_keyboard == true
    core.frame(
        FrameInput { now: Timestamp(20), viewport: VIEWPORT, scale: 1.0, events: vec![down(click_ro), up(click_ro)] },
        Ports { state: &mut state, ids: &mut ids },
    );
    let f_copy = core.frame(
        FrameInput {
            now: Timestamp(100),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![
                down(click_ro),
                up(click_ro),
                InputEvent::Key { key: Key::Char('c'), modifiers: Modifiers { ctrl: true, ..mods() }, repeat: false },
            ],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(f_copy.clipboard.as_deref(), Some("hello"));
    assert!(f_copy.ime.is_none(), "read_only TextInput must suppress ImeRequest");
    assert!(core.host_hints(None).wants_keyboard);

    // Typing, Backspace, Delete, Ctrl+X, Compose, Enter submit all blocked
    let f_blocked = core.frame(
        FrameInput {
            now: Timestamp(150),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![
                InputEvent::Text("INSERT".into()),
                InputEvent::Compose { text: "か".into(), cursor: None },
                InputEvent::Key { key: Key::Backspace, modifiers: mods(), repeat: false },
                InputEvent::Key { key: Key::Delete, modifiers: mods(), repeat: false },
                InputEvent::Key { key: Key::Char('x'), modifiers: Modifiers { ctrl: true, ..mods() }, repeat: false },
                InputEvent::Key { key: Key::Enter, modifiers: mods(), repeat: false },
            ],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(f_blocked.clipboard, None, "Ctrl+X must be blocked on read_only");
    assert!(f_blocked.outbound.is_empty(), "read_only must block submit and edits");
    assert!(f_blocked.ime.is_none());

    // End moves caret and horizontal scroll reveal updates Edit.view.0 on read_only
    let mut ro_rig = TextRig::new(Port::new(), &doc, 1.0);
    let r_c = ro_rig.placed("ro").content.unwrap();
    ro_rig.click_at((r_c.x + 4.0, r_c.y + 4.0));
    ro_rig.send(InputEvent::Key { key: Key::End, modifiers: mods(), repeat: false });
    let (_, ro_ime) = super::edit::reconcile_views(
        &ro_rig.tree,
        &ro_rig.rendered,
        &mut ro_rig.drafts,
        ro_rig.input.focus_view(),
        1.0,
        &mut MonoMeasure,
    );
    assert!(ro_ime.is_none());
    let view = super::edit::view(&ro_rig.tree, Some(&ro_rig.drafts), "ro");
    assert!(view.0 > 0.0, "read_only must still reveal caret horizontally: {view:?}");

    // Tab to read_only Password -> Ctrl+A + Ctrl+C must STILL be blocked
    let f_ropw = core.frame(
        FrameInput {
            now: Timestamp(250),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![
                InputEvent::Key { key: Key::Tab, modifiers: mods(), repeat: false },
                InputEvent::Key { key: Key::Char('a'), modifiers: Modifiers { ctrl: true, ..mods() }, repeat: false },
                InputEvent::Key { key: Key::Char('c'), modifiers: Modifiers { ctrl: true, ..mods() }, repeat: false },
            ],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(f_ropw.clipboard, None, "read_only Password must still block Ctrl+C");

    // pending_wants_keyboard must NOT treat Compose as blocking Escape on read_only TextInput
    assert!(
        !core.pending_wants_keyboard(
            &[
                InputEvent::Key { key: Key::Tab, modifiers: mods(), repeat: false },
                InputEvent::Compose { text: "か".into(), cursor: None },
                InputEvent::Key { key: Key::Escape, modifiers: mods(), repeat: false },
            ],
            false,
        ),
        "Compose on read_only TextInput must not block Escape in pending_wants_keyboard"
    );
}

#[test]
fn max_length_enforces_scalar_limits_across_typing_paste_replacement_initial_and_zero() {
    use crate::{Config, Core, FrameInput, Ports};
    // 1. Typing / paste truncation at Unicode scalar boundary + selection replacement + initial clamping
    let ti_limit = Node::TextInput(TextInputNode {
        common: common("lim"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("abcdef"), // 6 chars > max_length 5 -> clamped to "abcde"
        submit: command("sub"),
        on_change: Some(command("live")),
        enabled: None,
        read_only: None,
        max_length: Some(Count::try_new(5).unwrap()),
    });
    let ti_emoji = Node::TextInput(TextInputNode {
        common: common("emo"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text(""),
        submit: command("sub"),
        on_change: Some(command("live")),
        enabled: None,
        read_only: None,
        max_length: Some(Count::try_new(2).unwrap()),
    });
    let ti_zero = Node::TextInput(TextInputNode {
        common: common("zero"),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: lit_text(""),
        initial: lit_text("abc"),
        submit: command("sub"),
        on_change: Some(command("live")),
        enabled: None,
        read_only: None,
        max_length: Some(Count::try_new(0).unwrap()),
    });
    let doc = surface(
        column("root", None, Overflow::Visible, vec![ti_limit, ti_emoji, ti_zero]),
        vec![decl("sub", &["lim", "emo", "zero"]), decl("live", &[])],
    );
    let mut state = Port::new();
    state.put(&doc.provider_id, &doc);
    let mut core = Core::new(Config::new("renderer.test"), Box::new(MonoMeasure));
    core.show(doc.provider_id.clone(), doc.record_key());
    let mut ids = Counter::default();

    core.frame(
        FrameInput { now: Timestamp(1), viewport: VIEWPORT, scale: 1.0, events: vec![] },
        Ports { state: &mut state, ids: &mut ids },
    );

    // Focus "lim" (initial "abcdef" clamped to "abcde"):
    // Typing at end is blocked; selecting 3 middle chars ("bcd") and inserting "12345" replaces with "123" -> "a123e"!
    let f_tab1 = core.frame(
        FrameInput { now: Timestamp(2), viewport: VIEWPORT, scale: 1.0, events: vec![tab(false)] },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(f_tab1.ime.as_ref().unwrap().window.text, "abcde");
    let f_full = core.frame(
        FrameInput { now: Timestamp(3), viewport: VIEWPORT, scale: 1.0, events: vec![InputEvent::Text("Z".into())] },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f_full.outbound.is_empty(), "typing at max_length must not fire on_change");

    // Move left once (before 'e'), Shift+Left 3 times (select "bcd"), paste "12345" -> "a123e"
    let f_rep = core.frame(
        FrameInput {
            now: Timestamp(4),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![
                InputEvent::Key { key: Key::Left, modifiers: mods(), repeat: false },
                InputEvent::Key { key: Key::Left, modifiers: Modifiers { shift: true, ..mods() }, repeat: false },
                InputEvent::Key { key: Key::Left, modifiers: Modifiers { shift: true, ..mods() }, repeat: false },
                InputEvent::Key { key: Key::Left, modifiers: Modifiers { shift: true, ..mods() }, repeat: false },
                InputEvent::Text("12345".into()),
            ],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(f_rep.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "a123e".into() }));

    // Tab to "emo" (max_length = 2): insert "a😀b" -> truncates cleanly at UTF-8 scalar boundary to "a😀"
    let f_emo = core.frame(
        FrameInput {
            now: Timestamp(5),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![tab(false), InputEvent::Text("a😀b".into())],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(f_emo.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "a😀".into() }));

    // Tab to "zero" (max_length = 0): displays "", blocks inserts, submits ""
    let f_zero_tab = core.frame(
        FrameInput { now: Timestamp(6), viewport: VIEWPORT, scale: 1.0, events: vec![tab(false)] },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(f_zero_tab.ime.as_ref().unwrap().window.text, "");
    let f_zero_ins = core.frame(
        FrameInput { now: Timestamp(7), viewport: VIEWPORT, scale: 1.0, events: vec![InputEvent::Text("abc".into())] },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(f_zero_ins.outbound.is_empty());
    let f_zero_sub = core.frame(
        FrameInput {
            now: Timestamp(8),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![InputEvent::Key { key: Key::Enter, modifiers: mods(), repeat: false }],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(f_zero_sub.outbound[0].captured[0].value, InputValue::Text(TextValue { value: "a123e".into() }));
    assert_eq!(f_zero_sub.outbound[0].captured[1].value, InputValue::Text(TextValue { value: "a😀".into() }));
    assert_eq!(f_zero_sub.outbound[0].captured[2].value, InputValue::Text(TextValue { value: "".into() }));

    // 2. Narrowing max_length leaves raw Drafts untouched if no edit occurs (widening restores raw draft)
    let mut wide_doc = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![Node::TextInput(TextInputNode {
                common: common("w"),
                multiline: false,
                input_kind: InputKind::Text,
                placeholder: lit_text(""),
                initial: lit_text(""),
                submit: command("sub"),
                on_change: None,
                enabled: None,
                read_only: None,
                max_length: Some(Count::try_new(10).unwrap()),
            })],
        ),
        vec![decl("sub", &["w"])],
    );
    let mut drafts = Drafts::new();
    let resolve_tree = |d: &SurfaceDocument| {
        let mut p = Port::new();
        p.put(&d.provider_id, d);
        let r = resolve(d, &p, &Limits::default()).tree.unwrap();
        let mut b = Binder::new(Limits::default());
        b.bind(r, &mut p, &mut Ledger::new());
        b.tree(&d.record_key()).unwrap().clone()
    };
    let tree_wide = resolve_tree(&wide_doc);
    assert!(super::edit::insert_text(&tree_wide, &mut drafts, "w", false, "abcdefgh"));
    assert_eq!(super::edit::shown_clamped(&tree_wide, Some(&drafts), "w"), "abcdefgh");

    // Narrow to 3 without editing -> shown_clamped returns "abc", raw draft stays "abcdefgh"
    if let Node::Box(ref mut b) = wide_doc.root
        && let Node::TextInput(ref mut ti) = b.children[0]
    {
        ti.max_length = Some(Count::try_new(3).unwrap());
    }
    let tree_narrow = resolve_tree(&wide_doc);
    assert_eq!(super::edit::shown_clamped(&tree_narrow, Some(&drafts), "w"), "abc");
    assert_eq!(drafts.get(&wide_doc.record_key(), "w"), Some(&InputValue::Text(TextValue { value: "abcdefgh".into() })));

    // Widen back to 10 -> full "abcdefgh" reappears intact
    assert_eq!(super::edit::shown_clamped(&tree_wide, Some(&drafts), "w"), "abcdefgh");
}

#[test]
fn h15c_rotated_selectable_text_and_clipped_rotated_hit() {
    use std::f32::consts::FRAC_PI_4;
    use crate::{Config, Core, FrameInput, NodeTransformOverride, Ports};

    let abs_box = |id: &str, x: f64, y: f64, w: f64, h: f64, overflow: Overflow, children: Vec<Node>| {
        Node::Box(BoxNode {
            common: common(id),
            style: BoxStyle {
                position: Position::Absolute,
                inset: InsetVal { left: Some(px(x)), top: Some(px(y)), right: None, bottom: None },
                size: size2(px(w), px(h)),
                margin: edges(px(0.0)),
                padding: edges(px(0.0)),
                gap: size2(px(0.0), px(0.0)),
                grow: non_neg(0.0),
                align_items: ItemAlign::Stretch,
                justify_content: ContentAlign::Start,
                overflow,
                ..style()
            },
            paint: plain_paint(),
            role: Role::Group,
            children,
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        })
    };

    let sel_text = abs_box(
        "note-box",
        40.0,
        100.0,
        120.0,
        24.0,
        Overflow::Visible,
        vec![Node::Text(TextNode {
            common: common("note"),
            content: lit_text("hello world"),
            style_token: "body".into(),
            wrap: false,
            max_lines: None,
            selectable: true,
            axes: vec![],
            features: vec![],
            palette: None,
            ellipsis: None,
            spans: None,
        })],
    );
    // Clipped box (200..280, 100..180, center=(240, 140)) containing a 100x40 box+button clipped at x=280.
    let clipped_btn = Node::Button(ButtonNode {
        common: common("clip-btn"),
        content: vec![Node::Box(BoxNode {
            common: common("cb-fill"),
            style: BoxStyle {
                size: size2(px(84.0), px(32.0)),
                margin: edges(px(0.0)),
                padding: edges(px(0.0)),
                ..style()
            },
            paint: plain_paint(),
            role: Role::Group,
            children: vec![text("cb-lbl", "Clip")],
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        })],
        on_activate: command("cb"),
        enabled: lit_bool(true),
        active: None,
        tooltip_node: None,
        arg: None,
    });
    let clip_box = abs_box("clip-box", 200.0, 100.0, 80.0, 80.0, Overflow::Clip, vec![clipped_btn]);
    let doc = surface(
        abs_box("root", 0.0, 0.0, 500.0, 400.0, Overflow::Visible, vec![sel_text, clip_box]),
        vec![decl("cb", &[])],
    );
    let mut state = Port::new();
    state.put(&doc.provider_id, &doc);
    let mut core = Core::new(Config::new("renderer.test"), Box::new(MonoMeasure));
    core.show(doc.provider_id.clone(), doc.record_key());
    let mut ids = Counter::default();
    let key = doc.record_key();

    core.frame(FrameInput { now: Timestamp(1), viewport: VIEWPORT, scale: 1.0, events: vec![] }, Ports { state: &mut state, ids: &mut ids });

    // 1. Rotate selectable TextNode box by 90 deg around (100, 112): local x=[40..160] becomes vertical y=[52..172] at x=100!
    core.set_node_transforms(
        &key,
        &[
            ("note-box", NodeTransformOverride { rotation_rad: Some(std::f32::consts::FRAC_PI_2), ..Default::default() }),
            ("clip-box", NodeTransformOverride { rotation_rad: Some(FRAC_PI_4), ..Default::default() }),
        ],
    )
    .unwrap();
    core.frame(FrameInput { now: Timestamp(2), viewport: VIEWPORT, scale: 1.0, events: vec![] }, Ports { state: &mut state, ids: &mut ids });

    // Drag vertically along rotated TextNode from y=60 to y=130 at x=100, then Ctrl+C!
    let copy_out = core.frame(
        FrameInput {
            now: Timestamp(3),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: (100.0, 60.0), button: PointerButton::Primary, modifiers: mods() },
                InputEvent::PointerMove { at: (100.0, 130.0), buttons: 1, modifiers: mods() },
                InputEvent::PointerUp { at: (100.0, 130.0), button: PointerButton::Primary, modifiers: mods() },
                InputEvent::Key { key: Key::Char('c'), modifiers: Modifiers { ctrl: true, ..mods() }, repeat: false },
            ],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(copy_out.clipboard.as_deref().is_some_and(|s| !s.is_empty()), "rotated selectable TextNode must copy selected text: {:?}", copy_out.clipboard);

    // 2. Rotated clip_box (45 deg around (240, 140)):
    //    Local point (220, 120) -> inside clip (200..280, 100..180) AND button -> screen (240, 111.7) HITS!
    //    Local point (290, 120) -> inside button yet OUTSIDE clip (200..280) -> screen (289.5, 161.2) MISSES!
    let hit_in_clip = core.frame(
        FrameInput {
            now: Timestamp(4),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: (240.0, 112.0), button: PointerButton::Primary, modifiers: mods() },
                InputEvent::PointerUp { at: (240.0, 112.0), button: PointerButton::Primary, modifiers: mods() },
            ],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(hit_in_clip.outbound.len(), 1);

    let miss_outside_clip = core.frame(
        FrameInput {
            now: Timestamp(5),
            viewport: VIEWPORT,
            scale: 1.0,
            events: vec![
                InputEvent::PointerDown { at: (289.5, 161.2), button: PointerButton::Primary, modifiers: mods() },
                InputEvent::PointerUp { at: (289.5, 161.2), button: PointerButton::Primary, modifiers: mods() },
            ],
        },
        Ports { state: &mut state, ids: &mut ids },
    );
    assert!(miss_outside_clip.outbound.is_empty(), "clipped portion of rotated child must NOT hit");
}

#[test]
fn tab_focus_skips_hidden_by_host_nodes() {
    let doc = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![
                button("a", "cmd_a", 120.0, 40.0),
                button("b", "cmd_b", 120.0, 40.0),
                button("c", "cmd_c", 120.0, 40.0),
            ],
        ),
        vec![decl("cmd_a", &[]), decl("cmd_b", &[]), decl("cmd_c", &[])],
    );
    let mut state = Port::new();
    state.put(&doc.provider_id, &doc);
    let mut core = crate::Core::new(crate::Config::new("renderer.test"), Box::new(MonoMeasure));
    core.show(doc.provider_id.clone(), doc.record_key());
    let mut ids = Counter::default();
    let key = doc.record_key();
    let enter = InputEvent::Key { key: Key::Enter, modifiers: mods(), repeat: false };

    core.frame(
        crate::FrameInput { now: Timestamp(1), viewport: VIEWPORT, scale: 1.0, events: vec![] },
        crate::Ports { state: &mut state, ids: &mut ids },
    );
    core.set_node_transforms(
        &key,
        &[("b", crate::NodeTransformOverride { visible: Some(false), ..Default::default() })],
    )
    .unwrap();
    core.frame(
        crate::FrameInput { now: Timestamp(2), viewport: VIEWPORT, scale: 1.0, events: vec![] },
        crate::Ports { state: &mut state, ids: &mut ids },
    );

    // Tab 1 -> "a"; Tab 2 -> skips host-hidden "b" and lands on "c"
    let out1 = core.frame(
        crate::FrameInput { now: Timestamp(3), viewport: VIEWPORT, scale: 1.0, events: vec![tab(false)] },
        crate::Ports { state: &mut state, ids: &mut ids },
    );
    assert!(out1.outbound.is_empty());

    let out2 = core.frame(
        crate::FrameInput { now: Timestamp(4), viewport: VIEWPORT, scale: 1.0, events: vec![tab(false), enter.clone()] },
        crate::Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(commands_of(&out2.outbound), ["cmd_c"]);

    // Shift+Tab -> skips host-hidden "b" and returns to "a"
    let out3 = core.frame(
        crate::FrameInput { now: Timestamp(5), viewport: VIEWPORT, scale: 1.0, events: vec![tab(true), enter] },
        crate::Ports { state: &mut state, ids: &mut ids },
    );
    assert_eq!(commands_of(&out3.outbound), ["cmd_a"]);
}

#[test]
fn hiding_focused_node_or_modal_opener_or_open_select_never_deadlocks_keyboard() {
    let enter = InputEvent::Key { key: Key::Enter, modifiers: mods(), repeat: false };
    let down_key = InputEvent::Key { key: Key::Down, modifiers: mods(), repeat: false };

    // (a) Hiding an ordinary focused node ("b") moves focus off "b" (no keyboard trap),
    //     and Tab continues cleanly across visible nodes.
    let doc_a = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![
                button("a", "cmd_a", 120.0, 40.0),
                button("b", "cmd_b", 120.0, 40.0),
                button("c", "cmd_c", 120.0, 40.0),
            ],
        ),
        vec![decl("cmd_a", &[]), decl("cmd_b", &[]), decl("cmd_c", &[])],
    );
    let mut state_a = Port::new();
    state_a.put(&doc_a.provider_id, &doc_a);
    let mut core_a = crate::Core::new(crate::Config::new("renderer.test"), Box::new(MonoMeasure));
    core_a.show(doc_a.provider_id.clone(), doc_a.record_key());
    let mut ids = Counter::default();
    let key_a = doc_a.record_key();

    core_a.frame(
        crate::FrameInput { now: Timestamp(1), viewport: VIEWPORT, scale: 1.0, events: vec![] },
        crate::Ports { state: &mut state_a, ids: &mut ids },
    );
    // Focus "a" then "b".
    core_a.frame(
        crate::FrameInput { now: Timestamp(2), viewport: VIEWPORT, scale: 1.0, events: vec![tab(false), tab(false)] },
        crate::Ports { state: &mut state_a, ids: &mut ids },
    );
    // Hide currently focused "b".
    core_a
        .set_node_transforms(
            &key_a,
            &[("b", crate::NodeTransformOverride { visible: Some(false), ..Default::default() })],
        )
        .unwrap();
    core_a.frame(
        crate::FrameInput { now: Timestamp(3), viewport: VIEWPORT, scale: 1.0, events: vec![] },
        crate::Ports { state: &mut state_a, ids: &mut ids },
    );
    // Focus cleared off hidden "b" (no spurious wants_keyboard, no keyboard trap);
    // Tab immediately visits visible "a", then "c".
    assert!(!core_a.host_hints(None).wants_keyboard);
    let out_tab1 = core_a.frame(
        crate::FrameInput { now: Timestamp(4), viewport: VIEWPORT, scale: 1.0, events: vec![tab(false), enter.clone()] },
        crate::Ports { state: &mut state_a, ids: &mut ids },
    );
    assert_eq!(commands_of(&out_tab1.outbound), ["cmd_a"]);
    let out_tab2 = core_a.frame(
        crate::FrameInput { now: Timestamp(5), viewport: VIEWPORT, scale: 1.0, events: vec![tab(false), enter.clone()] },
        crate::Ports { state: &mut state_a, ids: &mut ids },
    );
    assert_eq!(commands_of(&out_tab2.outbound), ["cmd_c"]);

    // (b) Modal-exit restore_or_first skips a host-hidden opener.
    let modal = Node::Overlay(OverlayNode {
        common: NodeCommon {
            id: nid("modal"),
            visible: ValBool::Bind(Bind {
                source: StateSource::Record(StateRef {
                    provider: Some(PROVIDER.into()),
                    schema: "gamecult.thing3.test.flag.v1".into(),
                    key: "modal".into(),
                }),
                member: path(&["Open"]),
                format: None,
                transform: None,
            }),
            opacity: lit_opacity(1.0),
            a11y_label: None,
            tooltip: None,
            hit_mode: HitMode::Auto,
            cursor: CursorIcon::Default,
            states: None,
            translate: None,
            z_order: None,
            drag: None,
            selected: None,
            style_class: None,
        },
        anchor: Anchor::Viewport,
        modal: true,
        dismiss: command("dismiss"),
        children: vec![button("in_modal", "cmd_m", 120.0, 40.0)],
    });
    let doc_b = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![
                button("before", "cmd_before", 120.0, 40.0),
                button("opener", "cmd_opener", 120.0, 40.0),
                modal,
            ],
        ),
        vec![decl("cmd_before", &[]), decl("cmd_opener", &[]), decl("cmd_m", &[]), decl("dismiss", &[])],
    );
    let mut state_b = Port::new();
    state_b.put(&doc_b.provider_id, &doc_b);
    let modal_addr = Address {
        provider: PROVIDER.into(),
        schema: "gamecult.thing3.test.flag.v1".into(),
        key: "modal".into(),
    };
    let set_modal = |st: &mut Port, open: bool| {
        let entry = Entry {
            address: modal_addr.clone(),
            record: Record::State {
                schema: modal_addr.schema.clone(),
                value: StateValue::Record(vec![(String::from("Open"), StateValue::Bool(open))]),
            },
        };
        st.records.insert(modal_addr.clone(), entry.clone());
        st.queue.push(Change::Upsert(entry));
    };
    set_modal(&mut state_b, false);
    let mut core_b = crate::Core::new(crate::Config::new("renderer.test"), Box::new(MonoMeasure));
    core_b.show(doc_b.provider_id.clone(), doc_b.record_key());
    let key_b = doc_b.record_key();

    core_b.frame(
        crate::FrameInput { now: Timestamp(10), viewport: VIEWPORT, scale: 1.0, events: vec![] },
        crate::Ports { state: &mut state_b, ids: &mut ids },
    );
    // Focus "opener".
    core_b.frame(
        crate::FrameInput { now: Timestamp(11), viewport: VIEWPORT, scale: 1.0, events: vec![tab(false), tab(false)] },
        crate::Ports { state: &mut state_b, ids: &mut ids },
    );
    // Open modal (saves "opener"), hide "opener", then close modal.
    set_modal(&mut state_b, true);
    core_b.frame(
        crate::FrameInput { now: Timestamp(12), viewport: VIEWPORT, scale: 1.0, events: vec![] },
        crate::Ports { state: &mut state_b, ids: &mut ids },
    );
    core_b
        .set_node_transforms(
            &key_b,
            &[("opener", crate::NodeTransformOverride { visible: Some(false), ..Default::default() })],
        )
        .unwrap();
    set_modal(&mut state_b, false);
    core_b.frame(
        crate::FrameInput { now: Timestamp(13), viewport: VIEWPORT, scale: 1.0, events: vec![] },
        crate::Ports { state: &mut state_b, ids: &mut ids },
    );
    // restore_or_first skipped host-hidden "opener" and fell back to "before".
    let out_restored = core_b.frame(
        crate::FrameInput { now: Timestamp(14), viewport: VIEWPORT, scale: 1.0, events: vec![enter.clone()] },
        crate::Ports { state: &mut state_b, ids: &mut ids },
    );
    assert_eq!(commands_of(&out_restored.outbound), ["cmd_before"]);

    // (c) Pressing Tab while an open Select session is host-hidden escapes to the next visible node.
    let doc_c = surface(
        column(
            "root",
            None,
            Overflow::Visible,
            vec![
                select_control("pick", "choose"),
                button("after", "cmd_after", 120.0, 40.0),
            ],
        ),
        vec![decl("choose", &[]), decl("cmd_after", &[])],
    );
    let mut state_c = Port::new();
    state_c.put(&doc_c.provider_id, &doc_c);
    let mut core_c = crate::Core::new(crate::Config::new("renderer.test"), Box::new(MonoMeasure));
    core_c.show(doc_c.provider_id.clone(), doc_c.record_key());
    let key_c = doc_c.record_key();

    core_c.frame(
        crate::FrameInput { now: Timestamp(20), viewport: VIEWPORT, scale: 1.0, events: vec![] },
        crate::Ports { state: &mut state_c, ids: &mut ids },
    );
    // Tab to "pick" and Enter to open Select session.
    core_c.frame(
        crate::FrameInput { now: Timestamp(21), viewport: VIEWPORT, scale: 1.0, events: vec![tab(false), enter.clone()] },
        crate::Ports { state: &mut state_c, ids: &mut ids },
    );
    assert!(core_c.host_hints(None).wants_keyboard);

    // Hide "pick" via host transforms: Down/Enter must not commit, Tab escapes to "after"!
    core_c
        .set_node_transforms(
            &key_c,
            &[("pick", crate::NodeTransformOverride { visible: Some(false), ..Default::default() })],
        )
        .unwrap();
    core_c.frame(
        crate::FrameInput { now: Timestamp(22), viewport: VIEWPORT, scale: 1.0, events: vec![] },
        crate::Ports { state: &mut state_c, ids: &mut ids },
    );
    assert!(!core_c.host_hints(None).wants_keyboard);

    let out_suppressed = core_c.frame(
        crate::FrameInput { now: Timestamp(23), viewport: VIEWPORT, scale: 1.0, events: vec![down_key, enter.clone()] },
        crate::Ports { state: &mut state_c, ids: &mut ids },
    );
    assert!(out_suppressed.outbound.is_empty());

    let out_escape = core_c.frame(
        crate::FrameInput { now: Timestamp(24), viewport: VIEWPORT, scale: 1.0, events: vec![tab(false), enter] },
        crate::Ports { state: &mut state_c, ids: &mut ids },
    );
    assert_eq!(commands_of(&out_escape.outbound), ["cmd_after"]);
}
