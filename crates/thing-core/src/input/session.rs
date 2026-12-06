//! Core-owned session overlay state (`Input.session`): the transient UI attached to an owning
//! node (a Select chooser, later a confirm dialog), built each frame into a non-modal `OverlayNode`
//! without touching `Binder` or `ResolvedTree`.

use thing_contract::{
    Anchor, AnchorNode, BoolLiteral, BoolSource, Border, BoxNode, BoxStyle, ColorRef, CommandRef,
    ContentAlign, Dimension, Direction, Edges, ItemAlign, Node, NodeCommon, NodeId, Overflow,
    OverlayNode, Paint, ParamName, Position, Role, Scalar, Size2, TextLiteral, TextNode,
    TextSource, TokenName, Wrap,
};

use crate::layout::LaidTree;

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
    NodeCommon { id, visible: BoolSource::Literal(BoolLiteral { value: true }), a11y_label: None }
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
    }
}

use thing_contract::Display;

impl SessionOverlay {
    /// Construct a Select chooser overlay for `owner` with `(value, label)` options.
    #[cfg(test)]
    pub(crate) fn select(owner: NodeId, options: Vec<(String, String)>) -> Self {
        let rows = options
            .into_iter()
            .enumerate()
            .map(|(idx, (value, label))| {
                let row_id = NodeId::new(format!("{}/session/{}", owner.as_str(), 2 + idx * 2));
                (row_id, Row { value, label })
            })
            .collect();
        Self { owner, kind: SessionKind::Select, rows }
    }

    /// The core-minted id of this overlay's root `OverlayNode`.
    pub(crate) fn overlay_id(&self) -> NodeId {
        NodeId::new(format!("{}/session/0", self.owner.as_str()))
    }

    /// Build the non-modal `OverlayNode` and `(NodeId, String)` content pairs for `BoundTree::with_overlay`.
    pub(crate) fn build_overlay(&self) -> (OverlayNode, Vec<(NodeId, String)>) {
        let mut children = Vec::with_capacity(self.rows.len());
        let mut texts = Vec::with_capacity(self.rows.len());
        for (idx, (row_id, row)) in self.rows.iter().enumerate() {
            let text_id = NodeId::new(format!("{}/session/{}", self.owner.as_str(), 2 + idx * 2 + 1));
            texts.push((text_id.clone(), row.label.clone()));
            let text = Node::Text(TextNode {
                common: common(text_id),
                content: TextSource::Literal(TextLiteral { value: row.label.clone() }),
                style_token: "thing.text".into(),
                wrap: false,
                max_lines: None,
                selectable: false,
            });
            children.push(Node::Box(BoxNode {
                common: common(row_id.clone()),
                style: column_style(
                    size2(Dimension::Percent(Scalar { value: 100.0 }), Dimension::Content),
                    size2(px(0.0), px(16.0)),
                    Position::Relative,
                    edges(Dimension::Auto),
                    Overflow::Visible,
                ),
                paint: Paint { background: None, border: None, radius: 0.0 },
                role: Role::ListItem,
                children: vec![text],
            }));
        }
        let list_id = NodeId::new(format!("{}/session/1", self.owner.as_str()));
        let inset = Edges {
            top: Dimension::Percent(Scalar { value: 100.0 }),
            left: px(0.0),
            right: Dimension::Auto,
            bottom: Dimension::Auto,
        };
        let list = Node::Box(BoxNode {
            common: common(list_id),
            style: column_style(
                size2(Dimension::Percent(Scalar { value: 100.0 }), Dimension::Content),
                size2(px(0.0), px(0.0)),
                Position::Absolute,
                inset,
                Overflow::Scroll,
            ),
            paint: Paint {
                background: Some(ColorRef::Token(TokenName { name: "thing.surface".into() })),
                border: Some(Border { color: ColorRef::Token(TokenName { name: "thing.control.border".into() }), width: 1.0 }),
                radius: 0.0,
            },
            role: Role::List,
            children,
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

    /// Resolve a laid node index (e.g. a row's Text child) to its enclosing session row, if any.
    pub(crate) fn target(&self, laid: &LaidTree, index: usize) -> Option<&(NodeId, Row)> {
        let mut at = Some(index);
        while let Some(i) = at {
            let laid_node = laid.nodes.get(i)?;
            if let Some(found) = self.rows.iter().find(|(id, _)| id == &laid_node.id) {
                return Some(found);
            }
            at = laid_node.parent.map(|p| p as usize);
        }
        None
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
