//! The walk: a `BoundTree` becomes a Taffy tree, one Taffy node per laid node, Repeats spliced.

use taffy::{Style, TaffyTree};
use thing_contract::{Direction, Node, NodeId, Overflow, OverlayNode};

use super::ControlForm;
use super::measure::{Axis, Device, Leaf, MAX_DEVICE, intrinsic_ratio};
use super::style::{Invalid, box_style, embed_style};
use crate::bind::{Bound, BoundTree, Field};
use crate::diagnostic::{Code, Diagnostic};
use crate::resolve::grow;

static ABSENT: Bound = Bound::Absent;

/// One laid node, in document order. `parent` is the entry of the nearest laid ancestor.
pub(super) struct Entry<'a> {
    pub(super) id: &'a NodeId,
    pub(super) node: taffy::NodeId,
    pub(super) parent: Option<usize>,
    pub(super) clip: bool,
    pub(super) scroll: bool,
    /// A control (Button, TextInput, Select, Toggle): its form and content box are published.
    pub(super) control: Option<Control>,
}

/// What `solve` needs to state a control: whether layout reserves it an inset (every control but a
/// Pixels Button) and, in Cells, the content node inside its shell whose children are placed from
/// the inset origin.
#[derive(Clone, Copy)]
pub(super) struct Control {
    pub(super) inner: Option<taffy::NodeId>,
    pub(super) inset: bool,
}

pub(super) struct AutoFillGrid {
    pub(super) node: taffy::NodeId,
    pub(super) depth: usize,
    pub(super) min_col: f32,
    pub(super) gap_x: taffy::LengthPercentage,
    pub(super) child_spans: Vec<(taffy::NodeId, u16)>,
}

pub(super) struct Built<'a> {
    pub(super) taffy: TaffyTree<usize>,
    pub(super) root: taffy::NodeId,
    pub(super) entries: Vec<Entry<'a>>,
    /// The Taffy context of a measured leaf is its index here.
    pub(super) leaves: Vec<Leaf<'a>>,
    pub(super) diagnostics: Vec<Diagnostic>,
    /// The visible Overlays met in flow, in document order, for the overlay pass.
    pub(super) overlays: Vec<&'a OverlayNode>,
    pub(super) auto_fill_grids: Vec<AutoFillGrid>,
}

struct Builder<'a, 'm> {
    tree: &'a BoundTree,
    surface: String,
    dev: Device,
    measure: &'m mut dyn super::Measure,
    taffy: TaffyTree<usize>,
    entries: Vec<Entry<'a>>,
    leaves: Vec<Leaf<'a>>,
    diagnostics: Vec<Diagnostic>,
    overlays: Vec<&'a OverlayNode>,
    auto_fill_grids: Vec<AutoFillGrid>,
    auto_fill_depth: usize,
    /// The main axis of the container whose children are being visited: the axis a child's flex
    /// basis runs along. The viewport is a block, whose children take no basis; across stands.
    main: Axis,
}

/// What the Taffy tree is rooted at: the viewport holding the document root, or one Overlay.
#[derive(Clone, Copy)]
pub(super) enum Top<'a> {
    Document,
    Overlay(&'a OverlayNode),
}

/// Build one Taffy tree of `size` device px. The document's tree is a block container (the
/// viewport) the root flows in, so a root with an auto width fills it and a Repeat at the root has
/// a parent to splice into. An Overlay's tree is the Overlay itself, the first entry: a container
/// of Taffy's default style the anchor's size, so its children are laid against the anchor.
pub(super) fn build<'a>(
    tree: &'a BoundTree,
    dev: Device,
    top: Top<'a>,
    size: (f32, f32),
    measure: &mut dyn super::Measure,
) -> Built<'a> {
    let document = tree.resolved().document();
    let mut builder = Builder {
        tree,
        surface: document.record_key(),
        dev,
        measure,
        taffy: TaffyTree::new(),
        entries: Vec::new(),
        leaves: Vec::new(),
        diagnostics: Vec::new(),
        overlays: Vec::new(),
        auto_fill_grids: Vec::new(),
        auto_fill_depth: 0,
        main: Axis::X,
    };
    let mut kids = Vec::new();
    let mut style = Style {
        size: taffy::Size { width: taffy::Dimension::length(size.0), height: taffy::Dimension::length(size.1) },
        ..Style::default()
    };
    let overlay = match top {
        Top::Document => {
            builder.visit(&document.root, None, &mut kids);
            if let Some(overlay) = tree.session_overlay()
                && !builder.hidden(&overlay.common.id)
            {
                builder.overlays.push(overlay);
            }
            style.display = taffy::Display::Block;
            style.position = taffy::Position::Relative;
            None
        }
        Top::Overlay(overlay) => {
            let index = builder.entry(&overlay.common.id, None, &Overflow::Visible);
            for child in &overlay.children {
                builder.visit(child, Some(index), &mut kids);
            }
            Some(index)
        }
    };
    let root = builder.taffy.new_with_children(style, &kids).expect("taffy: insert");
    if let Some(index) = overlay {
        builder.entries[index].node = root;
    }
    Built {
        taffy: builder.taffy,
        root,
        entries: builder.entries,
        leaves: builder.leaves,
        diagnostics: builder.diagnostics,
        overlays: builder.overlays,
        auto_fill_grids: builder.auto_fill_grids,
    }
}

impl<'a> Builder<'a, '_> {
    /// The shell of a Cells control: a grid of three rows (an edge row of up to one row above and
    /// below, the content row between) one cell in on each side, the inset rule's numbers
    /// (`Device::inset`). The content node takes the middle row, at least its children's height of it (one row if it has none). The edge
    /// rows give way first, so the shell lays anywhere from one row up and the form is read off the
    /// height it ends with (`Device::form`).
    fn shell(&mut self, content: taffy::NodeId) -> taffy::NodeId {
        use taffy::style_helpers::{auto, length, line, minmax};
        let (across, down) = self.dev.inset(ControlForm::Bordered, f32::INFINITY, f32::INFINITY);
        let mut seat = self.taffy.style(content).expect("taffy: node is in the tree").clone();
        // A content node with children is never laid shorter than they are (its automatic minimum),
        // so the row the form reads is the content's own height; a leaf or an empty Button holds one row.
        if self.taffy.children(content).expect("taffy: node is in the tree").is_empty() {
            seat.min_size.height = taffy::LengthPercentageAuto::length(1.0);
        }
        seat.grid_row = taffy::Line { start: line(2), end: auto() };
        self.taffy.set_style(content, seat).expect("taffy: style");
        let edge = || -> taffy::GridTemplateComponent<String> { minmax::<taffy::TrackSizingFunction>(length(0.0), length(down)).into() };
        let content_row: taffy::GridTemplateComponent<String> = minmax::<taffy::TrackSizingFunction>(auto(), auto()).into();
        let style = Style {
            display: taffy::Display::Grid,
            grid_template_rows: vec![edge(), content_row, edge()],
            padding: taffy::Rect {
                left: taffy::LengthPercentage::length(across),
                right: taffy::LengthPercentage::length(across),
                top: taffy::LengthPercentage::length(0.0),
                bottom: taffy::LengthPercentage::length(0.0),
            },
            ..Style::default()
        };
        self.taffy.new_with_children(style, &[content]).expect("taffy: insert")
    }

    fn hidden(&self, id: &NodeId) -> bool {
        matches!(self.tree.value(id, Field::Visible), Some(Bound::Bool(false)))
    }

    fn value(&self, id: &NodeId, field: Field) -> &'a Bound {
        self.tree.value(id, field).unwrap_or(&ABSENT)
    }

    fn report(&mut self, id: &NodeId, invalid: Invalid) {
        for field in invalid {
            self.diagnostics.push(Diagnostic {
                code: Code::StyleValueInvalid,
                surface: self.surface.clone(),
                node: Some(id.clone()),
                detail: field.to_string(),
            });
        }
    }

    fn entry(&mut self, id: &'a NodeId, parent: Option<usize>, overflow: &Overflow) -> usize {
        let clip = !matches!(overflow, Overflow::Visible);
        let scroll = matches!(overflow, Overflow::Scroll);
        self.entries.push(Entry { id, node: taffy::NodeId::from(0u64), parent, clip, scroll, control: None });
        self.entries.len() - 1
    }

    fn leaf(&mut self, id: &'a NodeId, parent: Option<usize>, leaf: Leaf<'a>, out: &mut Vec<taffy::NodeId>) {
        let mut style = Style::default();
        if matches!(leaf, Leaf::Image { .. }) {
            // A stretched image keeps its shape: the ratio is what the measure says it is unconstrained.
            // Whatever its ratio derives, a side of the image stays within the length bound.
            let bound = taffy::LengthPercentageAuto::length(MAX_DEVICE);
            style.max_size = taffy::Size { width: bound, height: bound };
            // An invalid measure leaves the image unconstrained (no ratio, not replaced) and is named.
            match intrinsic_ratio(self.measure, &leaf, self.dev) {
                Ok(ratio) => {
                    style.item_is_replaced = true;
                    style.aspect_ratio = ratio;
                }
                Err(()) => self.report(id, vec!["measure"]),
            }
        }
        let control = matches!(leaf, Leaf::TextInput { .. } | Leaf::Toggle { .. } | Leaf::Select { .. });
        let index = self.entry(id, parent, &Overflow::Visible);
        let context = self.leaves.len();
        self.leaves.push(leaf);
        let mut node = self.taffy.new_leaf_with_context(style, context).expect("taffy: insert");
        if control {
            // In Cells the leaf sits in its shell, which is the control's laid node.
            let inner = self.dev.cells().then_some(node);
            if inner.is_some() {
                node = self.shell(node);
            }
            self.entries[index].control = Some(Control { inner, inset: true });
        }
        self.entries[index].node = node;
        out.push(node);
    }

    fn container(
        &mut self,
        id: &'a NodeId,
        parent: Option<usize>,
        style: (Style, Option<f32>, Invalid),
        overflow: &Overflow,
        main: Axis,
        children: &'a [Node],
        out: &mut Vec<taffy::NodeId>,
    ) {
        let (index, node) = self.contain(id, parent, style, overflow, main, children);
        self.entries[index].node = node;
        out.push(node);
    }

    /// The entry and Taffy node of a container, its children visited; the caller seats the node.
    fn contain(
        &mut self,
        id: &'a NodeId,
        parent: Option<usize>,
        (style, auto_fill_min, invalid): (Style, Option<f32>, Invalid),
        overflow: &Overflow,
        main: Axis,
        children: &'a [Node],
    ) -> (usize, taffy::NodeId) {
        self.report(id, invalid);
        let index = self.entry(id, parent, overflow);
        let grid_slot = auto_fill_min.map(|_| {
            let slot = self.auto_fill_grids.len();
            self.auto_fill_grids.push(AutoFillGrid {
                node: taffy::NodeId::from(0u64),
                depth: self.auto_fill_depth,
                min_col: 0.0,
                gap_x: taffy::LengthPercentage::length(0.0),
                child_spans: Vec::new(),
            });
            self.auto_fill_depth += 1;
            slot
        });
        let mut kids = Vec::new();
        let outer = std::mem::replace(&mut self.main, main);
        for child in children {
            self.visit(child, Some(index), &mut kids);
        }
        self.main = outer;
        if grid_slot.is_some() {
            self.auto_fill_depth -= 1;
        }
        let gap_x = style.gap.width;
        let mut child_spans = Vec::new();
        if auto_fill_min.is_some() {
            for &kid in &kids {
                let mut kid_style = self.taffy.style(kid).expect("taffy: node is in the tree").clone();
                if let taffy::GridPlacement::Span(n) = kid_style.grid_column.start
                    && n > 1
                {
                    child_spans.push((kid, n));
                    kid_style.grid_column.start = taffy::GridPlacement::Span(1);
                    self.taffy.set_style(kid, kid_style).expect("taffy: style");
                }
            }
        }
        let node = self.taffy.new_with_children(style, &kids).expect("taffy: insert");
        if let (Some(slot), Some(min_col)) = (grid_slot, auto_fill_min) {
            self.auto_fill_grids[slot] = AutoFillGrid {
                node,
                depth: self.auto_fill_depth,
                min_col,
                gap_x,
                child_spans,
            };
        }
        (index, node)
    }

    /// Append the Taffy nodes `node` contributes to its parent's children: one, none (hidden,
    /// Overlay, a Repeat with no instances) or one per Repeat instance.
    fn visit(&mut self, node: &'a Node, parent: Option<usize>, out: &mut Vec<taffy::NodeId>) {
        grow(|| match node {
            Node::Box(b) => {
                if !self.hidden(&b.common.id) {
                    let style = box_style(&b.style, &b.paint, self.dev, self.main);
                    let main = match b.style.direction {
                        Direction::Row | Direction::RowReverse => Axis::X,
                        Direction::Column | Direction::ColumnReverse => Axis::Y,
                    };
                    self.container(&b.common.id, parent, style, &b.style.overflow, main, &b.children, out);
                }
            }
            Node::Button(b) => {
                if !self.hidden(&b.common.id) {
                    // In Cells the Button is a shell (`Builder::shell`) around a row of its content, the
                    // items centred in it, so a content-sized Button's box includes its border rows and
                    // a short one squeezes to one compact row. Pixels: render draws the chrome behind
                    // the content and no inset applies; layout owns the default padding and centering.
                    if self.dev.cells() {
                        let row = Style { align_items: taffy::AlignItems::CENTER, ..Style::default() };
                        let (index, inner) = self.contain(&b.common.id, parent, (row, None, Vec::new()), &Overflow::Visible, Axis::X, &b.content);
                        let shell = self.shell(inner);
                        self.entries[index].node = shell;
                        self.entries[index].control = Some(Control { inner: Some(inner), inset: true });
                        out.push(shell);
                    } else {
                        let pad_x = taffy::LengthPercentage::length(self.dev.px(8.0));
                        let pad_y = taffy::LengthPercentage::length(self.dev.px(4.0));
                        let style = Style {
                            align_items: taffy::AlignItems::CENTER,
                            justify_content: taffy::JustifyContent::CENTER,
                            padding: taffy::Rect { left: pad_x, right: pad_x, top: pad_y, bottom: pad_y },
                            ..Style::default()
                        };
                        let index = self.entries.len();
                        self.container(&b.common.id, parent, (style, None, Vec::new()), &Overflow::Visible, Axis::X, &b.content, out);
                        self.entries[index].control = Some(Control { inner: None, inset: false });
                    }
                }
            }
            // A Repeat has no box: its instances are its parent's children, in instance order.
            Node::Repeat(r) => {
                if !self.hidden(&r.common.id) {
                    for instance in self.tree.instances(&r.common.id) {
                        self.visit(&instance.root, parent, out);
                    }
                }
            }
            // An Overlay is out of flow: nothing here; the overlay pass lays it out against its anchor.
            Node::Overlay(o) => {
                if !self.hidden(&o.common.id) {
                    self.overlays.push(o);
                }
            }
            // A Use that stayed is resolve's placeholder (beside its diagnostic): a childless leaf
            // that keeps its place so render can draw the error. A Slot never survives resolve.
            Node::Use(u) => {
                if !self.hidden(&u.common.id) {
                    let index = self.entry(&u.common.id, parent, &Overflow::Visible);
                    let (width, height) = self.dev.placeholder();
                    let least = taffy::Size { width: taffy::LengthPercentageAuto::length(width), height: taffy::LengthPercentageAuto::length(height) };
                    let style = Style { min_size: least, ..Style::default() };
                    let id = self.taffy.new_leaf(style).expect("taffy: insert");
                    self.entries[index].node = id;
                    out.push(id);
                }
            }
            Node::Slot(_) => debug_assert!(false, "resolve expands Slot"),
            Node::Embed(e) => {
                if !self.hidden(&e.common.id) {
                    let (style, invalid) = embed_style(e.width, e.height, self.dev);
                    self.report(&e.common.id, invalid);
                    let index = self.entry(&e.common.id, parent, &Overflow::Visible);
                    let id = self.taffy.new_leaf(style).expect("taffy: insert");
                    self.entries[index].node = id;
                    out.push(id);
                }
            }
            Node::Text(n) => {
                let id = &n.common.id;
                if !self.hidden(id) {
                    let overrides = self.tree.text_overrides(id);
                    let leaf = Leaf::Text {
                        node: id,
                        content: self.value(id, Field::Content),
                        style_token: &n.style_token,
                        wrap: n.wrap,
                        max_lines: n.max_lines.map(|lines| lines.get().max(0) as u32),
                        axes: overrides.map_or(&[], |o| o.axes.as_slice()),
                        features: overrides.map_or(&[], |o| o.features.as_slice()),
                    };
                    self.leaf(id, parent, leaf, out);
                }
            }
            Node::TextInput(n) => {
                let id = &n.common.id;
                if !self.hidden(id) {
                    let leaf = Leaf::TextInput {
                        node: id,
                        multiline: n.multiline,
                        placeholder: self.value(id, Field::Placeholder),
                        value: self.value(id, Field::Initial),
                    };
                    self.leaf(id, parent, leaf, out);
                }
            }
            Node::Toggle(n) => {
                if !self.hidden(&n.common.id) {
                    self.leaf(&n.common.id, parent, Leaf::Toggle { node: &n.common.id }, out);
                }
            }
            Node::Slider(n) => {
                if !self.hidden(&n.common.id) {
                    self.leaf(&n.common.id, parent, Leaf::Slider { node: &n.common.id }, out);
                }
            }
            Node::Select(n) => {
                let id = &n.common.id;
                if !self.hidden(id) {
                    self.leaf(id, parent, Leaf::Select { node: id, selected: self.value(id, Field::Selected) }, out);
                }
            }
            Node::Image(n) => {
                if !self.hidden(&n.common.id) {
                    let leaf = Leaf::Image { node: &n.common.id, asset: self.value(&n.common.id, Field::Asset) };
                    self.leaf(&n.common.id, parent, leaf, out);
                }
            }
            Node::Plot(n) => {
                if !self.hidden(&n.common.id) {
                    // A plot declares no size: layout gives it the default object size, capped at
                    // 100% of its parent so it shrinks cleanly inside narrower 1x1 bento cards.
                    let (width, height) = self.dev.plot();
                    let style = Style {
                        size: taffy::Size { width: taffy::Dimension::length(width), height: taffy::Dimension::length(height) },
                        max_size: taffy::Size {
                            width: taffy::LengthPercentageAuto::percent(1.0),
                            height: taffy::LengthPercentageAuto::percent(1.0),
                        },
                        ..Style::default()
                    };
                    let index = self.entry(&n.common.id, parent, &Overflow::Visible);
                    let id = self.taffy.new_leaf(style).expect("taffy: insert");
                    self.entries[index].node = id;
                    out.push(id);
                }
            }
            Node::Path(p) => {
                if !self.hidden(&p.common.id) {
                    let (style, invalid) = embed_style(p.width, p.height, self.dev);
                    self.report(&p.common.id, invalid);
                    let index = self.entry(&p.common.id, parent, &Overflow::Visible);
                    let id = self.taffy.new_leaf(style).expect("taffy: insert");
                    self.entries[index].node = id;
                    out.push(id);
                }
            }
        })
    }
}
