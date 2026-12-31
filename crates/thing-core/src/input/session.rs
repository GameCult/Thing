//! Core-owned session overlay state (`Input.session`): the transient UI attached to an owning
//! node (a Select chooser, later a confirm dialog), built each frame into a non-modal `OverlayNode`
//! without touching `Binder` or `ResolvedTree`.

use thing_contract::{
    Anchor, AnchorNode, BoolLiteral, BoolSource, Border, BoxNode, BoxStyle, ColorRef, CommandRef,
    ContentAlign, CornerRadii, Count, Dimension, Direction, Display, Edges, FillPaint, GridAutoFlow, ItemAlign, Node,
    NodeCommon, NodeId, Overflow, OverlayNode, Paint, ParamName, Position, Role, Scalar, Size2,
    SolidFill, TextLiteral, TextNode, TextSource, ThemeToken, Wrap,
};

use crate::layout::{CELL_PX, LaidTree, Metrics};

/// What kind of core-owned transient overlay is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SessionKind {
    Select,
}

/// One selectable row inside a session overlay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) value: String,
    pub(crate) label: String,
}

/// The active core-owned overlay, owned by `Input` and anchored to `owner`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionOverlay {
    pub(crate) owner: NodeId,
    pub(crate) kind: SessionKind,
    pub(crate) rows: Vec<(NodeId, Row)>,
    pub(crate) highlight: usize,
    pub(crate) selected: Option<usize>,
    pub(crate) reveal: bool,
}

fn px(value: f64) -> Dimension {
    Dimension::Px(Scalar { value })
}

fn size2(width: Dimension, height: Dimension) -> Size2 {
    Size2 { width, height }
}

fn edges(all: Dimension) -> Edges {
    Edges { top: all.clone(), right: all.clone(), bottom: all.clone(), left: all }
}

fn common(id: NodeId) -> NodeCommon {
    NodeCommon { id, visible: BoolSource::Literal(BoolLiteral { value: true }), a11y_label: None, hit_mode: thing_contract::HitMode::Auto }
}

fn column_style(size: Size2, min_size: Size2, position: Position, inset: Edges, overflow: Overflow) -> BoxStyle {
    BoxStyle {
        display: Display::Flex,
        direction: Direction::Column,
        wrap: Wrap::NoWrap,
        gap: size2(px(0.0), px(0.0)),
        padding: edges(px(0.0)),
        margin: edges(px(0.0)),
        size,
        min_size,
        max_size: size2(Dimension::Auto, Dimension::Auto),
        position,
        inset,
        overflow,
        align_items: ItemAlign::Stretch,
        align_self: ItemAlign::Start,
        align_content: ContentAlign::Start,
        justify_content: ContentAlign::Start,
        grow: 0.0,
        shrink: 0.0,
        basis: Dimension::Auto,
        grid_columns: Vec::new(),
        grid_rows: Vec::new(),
        grid_auto_flow: GridAutoFlow::Row,
        grid_auto_rows: Dimension::Auto,
        grid_auto_fill_min: Dimension::Auto,
        grid_column_span: Count::new(0).expect("0 >= 0"),
        grid_row_span: Count::new(0).expect("0 >= 0"),
    }
}

const ROW_HEIGHT_PX: f64 = 16.0;

impl SessionOverlay {
    /// Construct a Select chooser overlay for `owner` with `(value, label)` options and optional
    /// pre-selected row index.
    pub(crate) fn select_with(owner: NodeId, options: Vec<(String, String)>, selected: Option<usize>) -> Self {
        let rows: Vec<_> = options
            .into_iter()
            .enumerate()
            .map(|(idx, (value, label))| {
                let row_id = NodeId::new(format!("{}/session/{}", owner.as_str(), 2 + idx * 2));
                (row_id, Row { value, label })
            })
            .collect();
        let highlight = selected.unwrap_or(0);
        let reveal = !rows.is_empty();
        Self { owner, kind: SessionKind::Select, rows, highlight, selected, reveal }
    }

    /// Construct a Select chooser overlay for `owner` with `(value, label)` options.
    #[cfg(test)]
    pub(crate) fn select(owner: NodeId, options: Vec<(String, String)>) -> Self {
        Self::select_with(owner, options, None)
    }

    /// The core-minted id of this overlay's root `OverlayNode`.
    pub(crate) fn overlay_id(&self) -> NodeId {
        NodeId::new(format!("{}/session/0", self.owner.as_str()))
    }

    /// The core-minted id of the list container for `owner`.
    pub(crate) fn list_id_for(owner: &NodeId) -> NodeId {
        NodeId::new(format!("{}/session/1", owner.as_str()))
    }

    /// Build the non-modal `OverlayNode` and `(NodeId, String)` content pairs for `BoundTree::with_overlay`,
    /// unconstrained by viewport room.
    #[cfg(test)]
    pub(crate) fn build_overlay(&self) -> (OverlayNode, Vec<(NodeId, String)>) {
        self.build_overlay_in(None, Metrics::Pixels)
    }

    /// Build the non-modal `OverlayNode` and `(NodeId, String)` content pairs for `BoundTree::with_overlay`,
    /// bounding height to `room_below` (authored logical px) with `Overflow::Scroll` when rows exceed it.
    pub(crate) fn build_overlay_in(&self, room_below: Option<f32>, metrics: Metrics) -> (OverlayNode, Vec<(NodeId, String)>) {
        let mut children = Vec::with_capacity(self.rows.len());
        let mut texts = Vec::with_capacity(self.rows.len());
        for (idx, (row_id, row)) in self.rows.iter().enumerate() {
            let text_id = NodeId::new(format!("{}/session/{}", self.owner.as_str(), 2 + idx * 2 + 1));
            let display = if self.selected == Some(idx) {
                format!("{} *", row.label)
            } else {
                row.label.clone()
            };
            texts.push((text_id.clone(), display.clone()));
            let text = Node::Text(TextNode {
                common: common(text_id),
                content: TextSource::Literal(TextLiteral { value: display }),
                style_token: "thing.text".into(),
                wrap: false,
                max_lines: None,
                selectable: false,
                axes: vec![],
                features: vec![],
                palette: None,
            });
            let background = (idx == self.highlight).then(|| {
                FillPaint::Solid(SolidFill { color: ColorRef::Token(ThemeToken { name: "thing.selection".into() }) })
            });
            // Non-highlighted rows are unpainted interactive chooser rows; mark them as claiming
            // hits directly so `reach()` resolves the row instead of falling through to `list`.
            let mut row_common = common(row_id.clone());
            row_common.hit_mode = thing_contract::HitMode::DropTarget;
            children.push(Node::Box(BoxNode {
                common: row_common,
                style: column_style(
                    size2(Dimension::Percent(Scalar { value: 100.0 }), Dimension::Content),
                    size2(px(0.0), px(ROW_HEIGHT_PX)),
                    Position::Relative,
                    edges(Dimension::Auto),
                    Overflow::Visible,
                ),
                paint: Paint {
                    background,
                    border: None,
                    radii: CornerRadii { tl: 0.0, tr: 0.0, br: 0.0, bl: 0.0 },
                    shadow: None,
                },
                role: Role::ListItem,
                children: vec![text],
                on_pointer: None,
                on_wheel: None,
            }));
        }
        let border_h = match metrics {
            Metrics::Pixels => 2.0,
            Metrics::Cells => 2.0 * f64::from(CELL_PX.1),
        };
        let content_h = self.rows.len() as f64 * ROW_HEIGHT_PX + border_h;
        let (height, overflow) = match room_below {
            Some(room) if content_h > f64::from(room) => (px(f64::from(room).max(0.0)), Overflow::Scroll),
            _ => (Dimension::Content, Overflow::Visible),
        };
        let list_id = Self::list_id_for(&self.owner);
        let inset = Edges {
            top: px(0.0),
            left: px(0.0),
            right: Dimension::Auto,
            bottom: Dimension::Auto,
        };
        let list = Node::Box(BoxNode {
            common: common(list_id),
            style: column_style(
                size2(Dimension::Percent(Scalar { value: 100.0 }), height),
                size2(px(0.0), px(0.0)),
                Position::Absolute,
                inset,
                overflow,
            ),
            paint: Paint {
                background: Some(FillPaint::Solid(SolidFill {
                    color: ColorRef::Token(ThemeToken { name: "thing.surface".into() }),
                })),
                border: Some(Border {
                    fill: FillPaint::Solid(SolidFill {
                        color: ColorRef::Token(ThemeToken { name: "thing.control.border".into() }),
                    }),
                    width: 1.0,
                }),
                radii: CornerRadii { tl: 0.0, tr: 0.0, br: 0.0, bl: 0.0 },
                shadow: None,
            },
            role: Role::List,
            children,
            on_pointer: None,
            on_wheel: None,
        });
        let overlay = OverlayNode {
            common: common(self.overlay_id()),
            anchor: Anchor::Node(AnchorNode { node: self.owner.clone() }),
            modal: false,
            dismiss: CommandRef::Param(ParamName { name: "__session_dismiss".into() }),
            children: vec![list],
        };
        (overlay, texts)
    }

    /// Resolve a laid node index (e.g. a row's Text child) to its row index in `self.rows`, if any.
    pub(crate) fn row_index(&self, laid: &LaidTree, index: usize) -> Option<usize> {
        let mut at = Some(index);
        while let Some(i) = at {
            let laid_node = laid.nodes.get(i)?;
            if let Some(found) = self.rows.iter().position(|(id, _)| id == &laid_node.id) {
                return Some(found);
            }
            at = laid_node.parent.map(|p| p as usize);
        }
        None
    }

    /// Resolve a laid node index (e.g. a row's Text child) to its enclosing session row, if any.
    pub(crate) fn target(&self, laid: &LaidTree, index: usize) -> Option<&(NodeId, Row)> {
        self.row_index(laid, index).map(|idx| &self.rows[idx])
    }

    /// Whether laid node `index` sits inside this session overlay.
    pub(crate) fn contains(&self, laid: &LaidTree, index: usize) -> bool {
        let root_id = self.overlay_id();
        let mut at = Some(index);
        while let Some(i) = at {
            let Some(laid_node) = laid.nodes.get(i) else { return false };
            if laid_node.id == root_id {
                return true;
            }
            at = laid_node.parent.map(|p| p as usize);
        }
        false
    }
}
