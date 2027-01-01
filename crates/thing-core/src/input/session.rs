//! Core-owned session overlay state (`Input.session`): the transient UI attached to an owning
//! node (a Select chooser, later a confirm dialog), built each frame into a non-modal `OverlayNode`
//! without touching `Binder` or `ResolvedTree`.

use thing_contract::{
    Anchor, AnchorNode, Border, BoxNode, BoxStyle, ColorVal, CommandRef, ContentAlign,
    CornerRadii, Count, CursorIcon, DimensionVal, DimensionValPercent, DimensionValPx, Direction,
    Display, Edges, FillPaint, FlexWrap, GridAutoFlow, InsetVal, ItemAlign, Node,
    NodeCommon, NonNegF64, Opacity, Overflow, OverlayNode, Paint, ParamName, Position, Role, Size2,
    SolidFill, TextNode, ThemeToken, ValBool, ValBoolConst, ValFiniteF64, ValFiniteF64Const,
    ValOpacity, ValOpacityConst, ValString, ValStringConst,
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
    pub(crate) owner: String,
    pub(crate) kind: SessionKind,
    pub(crate) rows: Vec<(String, Row)>,
    pub(crate) highlight: usize,
    pub(crate) selected: Option<usize>,
    pub(crate) reveal: bool,
}

fn non_neg(value: f64) -> NonNegF64 {
    NonNegF64::try_new(value).expect("non-negative")
}

fn val_f64(value: f64) -> ValFiniteF64 {
    ValFiniteF64::Const(ValFiniteF64Const { value: thing_contract::FiniteF64::try_new(value).expect("finite") })
}

fn px(value: f64) -> DimensionVal {
    DimensionVal::Px(DimensionValPx { value: val_f64(value) })
}

fn pct(value: f64) -> DimensionVal {
    DimensionVal::Percent(DimensionValPercent { value: val_f64(value) })
}

fn size2(width: DimensionVal, height: DimensionVal) -> Size2 {
    Size2 { width, height }
}

fn edges(all: DimensionVal) -> Edges {
    Edges { top: all.clone(), right: all.clone(), bottom: all.clone(), left: all }
}

fn common(id: String) -> NodeCommon {
    NodeCommon {
        id,
        visible: ValBool::Const(ValBoolConst { value: true }),
        opacity: ValOpacity::Const(ValOpacityConst { value: Opacity::try_new(1.0).expect("1.0") }),
        a11y_label: None,
        tooltip: None,
        hit_mode: thing_contract::HitMode::Auto,
        cursor: CursorIcon::Default,
        states: None,
        translate: None,
        z_order: None,
        drag: None,
        selected: None,
        style_class: None,
    }
}

fn column_style(size: Size2, min_size: Size2, position: Position, inset: InsetVal, overflow: Overflow) -> BoxStyle {
    BoxStyle {
        display: Display::Flex,
        direction: Direction::Column,
        wrap: FlexWrap::NoWrap,
        gap: size2(px(0.0), px(0.0)),
        padding: edges(px(0.0)),
        margin: edges(px(0.0)),
        size,
        min_size,
        max_size: size2(DimensionVal::Auto, DimensionVal::Auto),
        position,
        inset,
        overflow,
        align_items: ItemAlign::Stretch,
        align_self: ItemAlign::Start,
        align_content: ContentAlign::Start,
        justify_content: ContentAlign::Start,
        grow: non_neg(0.0),
        shrink: non_neg(0.0),
        basis: DimensionVal::Auto,
        grid_columns: Vec::new(),
        grid_rows: Vec::new(),
        grid_auto_flow: GridAutoFlow::Row,
        grid_auto_rows: DimensionVal::Auto,
        grid_auto_fill_min: DimensionVal::Auto,
        grid_column_span: Count::try_new(0).expect("0 >= 0"),
        grid_row_span: Count::try_new(0).expect("0 >= 0"),
    }
}

const ROW_HEIGHT_PX: f64 = 16.0;

impl SessionOverlay {
    /// Construct a Select chooser overlay for `owner` with `(value, label)` options and optional
    /// pre-selected row index.
    pub(crate) fn select_with(owner: String, options: Vec<(String, String)>, selected: Option<usize>) -> Self {
        let rows: Vec<_> = options
            .into_iter()
            .enumerate()
            .map(|(idx, (value, label))| {
                let row_id = format!("{owner}/session/{}", 2 + idx * 2);
                (row_id, Row { value, label })
            })
            .collect();
        let highlight = selected.unwrap_or(0);
        let reveal = !rows.is_empty();
        Self { owner, kind: SessionKind::Select, rows, highlight, selected, reveal }
    }

    /// Construct a Select chooser overlay for `owner` with `(value, label)` options.
    #[cfg(test)]
    pub(crate) fn select(owner: String, options: Vec<(String, String)>) -> Self {
        Self::select_with(owner, options, None)
    }

    /// The core-minted id of this overlay's root `OverlayNode`.
    pub(crate) fn overlay_id(&self) -> String {
        format!("{}/session/0", self.owner)
    }

    /// The core-minted id of the list container for `owner`.
    pub(crate) fn list_id_for(owner: &str) -> String {
        format!("{owner}/session/1")
    }

    /// Build the non-modal `OverlayNode` and `(String, String)` content pairs for `BoundTree::with_overlay`,
    /// unconstrained by viewport room.
    #[cfg(test)]
    pub(crate) fn build_overlay(&self) -> (OverlayNode, Vec<(String, String)>) {
        self.build_overlay_in(None)
    }

    /// Text `(node_id, content)` overrides for all rows of this session overlay.
    pub(crate) fn overlay_texts(&self) -> Vec<(String, String)> {
        self.rows
            .iter()
            .enumerate()
            .map(|(idx, (_, row))| {
                let text_id = format!("{}/session/{}", self.owner, 2 + idx * 2 + 1);
                let display = if self.selected == Some(idx) {
                    format!("{} *", row.label)
                } else {
                    row.label.clone()
                };
                (text_id, display)
            })
            .collect()
    }

    /// Build the non-modal `OverlayNode` and `(String, String)` content pairs for `BoundTree::with_overlay`,
    /// bounding height to `room_below` (authored logical px) with `Overflow::Scroll` when rows exceed it.
    pub(crate) fn build_overlay_in(&self, room_below: Option<f32>) -> (OverlayNode, Vec<(String, String)>) {
        let texts = self.overlay_texts();
        let mut children = Vec::with_capacity(self.rows.len());
        for (idx, (row_id, _)) in self.rows.iter().enumerate() {
            let (text_id, display) = &texts[idx];
            let text = Node::Text(TextNode {
                common: common(text_id.clone()),
                content: ValString::Const(ValStringConst { value: display.clone() }),
                style_token: "thing.text".into(),
                wrap: false,
                max_lines: None,
                selectable: false,
                axes: vec![],
                features: vec![],
                palette: None,
                ellipsis: None,
                spans: None,
            });
            let background = (idx == self.highlight).then(|| {
                FillPaint::Solid(SolidFill {
                    color: ColorVal::Token(ThemeToken { name: "thing.selection".into() }),
                })
            });
            // Non-highlighted rows are unpainted interactive chooser rows; mark them as claiming
            // hits directly so `reach()` resolves the row instead of falling through to `list`.
            let mut row_common = common(row_id.clone());
            row_common.hit_mode = thing_contract::HitMode::DropTarget;
            children.push(Node::Box(BoxNode {
                common: row_common,
                style: column_style(
                    size2(pct(100.0), DimensionVal::Content),
                    size2(px(0.0), px(ROW_HEIGHT_PX)),
                    Position::Relative,
                    InsetVal { top: None, right: None, bottom: None, left: None },
                    Overflow::Visible,
                ),
                paint: Paint {
                    background,
                    border: None,
                    radii: CornerRadii {
                        tl: val_f64(0.0),
                        tr: val_f64(0.0),
                        br: val_f64(0.0),
                        bl: val_f64(0.0),
                    },
                    shadow: None,
                },
                role: Role::ListItem,
                children: vec![text],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }));
        }
        let border_h = 2.0;
        let content_h = self.rows.len() as f64 * ROW_HEIGHT_PX + border_h;
        let (height, overflow) = match room_below {
            Some(room) if content_h > f64::from(room) => (px(f64::from(room).max(0.0)), Overflow::Scroll),
            _ => (DimensionVal::Content, Overflow::Visible),
        };
        let list_id = Self::list_id_for(&self.owner);
        let inset = InsetVal {
            top: Some(px(0.0)),
            left: Some(px(0.0)),
            right: None,
            bottom: None,
        };
        let list = Node::Box(BoxNode {
            common: common(list_id),
            style: column_style(
                size2(pct(100.0), height),
                size2(px(0.0), px(0.0)),
                Position::Absolute,
                inset,
                overflow,
            ),
            paint: Paint {
                background: Some(FillPaint::Solid(SolidFill {
                    color: ColorVal::Token(ThemeToken { name: "thing.surface".into() }),
                })),
                border: Some(Border {
                    fill: FillPaint::Solid(SolidFill {
                        color: ColorVal::Token(ThemeToken { name: "thing.control.border".into() }),
                    }),
                    width: val_f64(1.0),
                }),
                radii: CornerRadii {
                    tl: val_f64(0.0),
                    tr: val_f64(0.0),
                    br: val_f64(0.0),
                    bl: val_f64(0.0),
                },
                shadow: None,
            },
            role: Role::List,
            children,
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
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
    pub(crate) fn target(&self, laid: &LaidTree, index: usize) -> Option<&(String, Row)> {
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
