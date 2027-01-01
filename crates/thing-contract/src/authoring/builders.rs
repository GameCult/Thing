use super::{
    IntoColorVal, IntoCommandRef, IntoCornerRadii, IntoDimensionVal, IntoEdges, IntoFillPaint,
    IntoOptionList, IntoStaticCornerRadii, IntoStaticFillPaint, IntoValBool, IntoValF64,
    IntoValOpacity, IntoValString, auto, px,
};
use crate::{
    Anchor, Arg, ArgValue, Bind, Border, BoxNode, BoxStyle, ButtonNode, CollectionSource,
    ColorRef, CompositionRef, ContentAlign, Count, CursorIcon, DimensionVal, Direction, Display,
    DragConfig, DropShadow, Edges, EmbedNode, FillPaint, FiniteF64, FlexWrap, FontAxis, FontFeature,
    FontTag, Gradient, GradientKind, GradientStop, GradientUnits, GridAutoFlow, HitMode, ImageFit,
    ImageNode, InputKind, InsetVal, InteractionStyles, ItemAlign, LinearGradient, MemberPath, Node,
    NodeCommon, NonNegF64, Opacity, OptionList, Overflow, OverlayNode, Paint, ParamName, PathArc,
    PathCircle, PathCubicTo, PathLine, PathLineTo, PathMoveTo, PathNode, PathOp, PathQuadTo,
    PathRect, PathRoundedRect, PlotMark, PlotNode, PlotSeries, Position, RadialGradient,
    RepeatNode, Role, SelectNode, Size2, SliderNode, SlotNode, StaticBorder, StaticDropShadow,
    StrokeCap, StrokeJoin, StrokeStyle, StyleClass, StyleOverride, TextInputNode, TextNode,
    TextSpan, ToggleNode, TranslateVal, UseNode,
};

pub(crate) const AUTO_ID: &str = "__thing_auto_id__";

fn next_id() -> String { AUTO_ID.to_owned() }
fn fin(v: f64) -> FiniteF64 { FiniteF64::try_new(v).expect("expected finite f64") }
fn nn(v: f64) -> NonNegF64 { NonNegF64::try_new(v).expect("expected non-negative finite f64") }

fn default_common() -> NodeCommon {
    NodeCommon {
        id: next_id(),
        visible: true.into_val_bool(),
        opacity: 1.0.into_val_opacity(),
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
    }
}

fn zero_edges() -> Edges {
    let z = px(0.0);
    Edges { top: z.clone(), right: z.clone(), bottom: z.clone(), left: z }
}

fn default_box_style(display: Display, direction: Direction) -> BoxStyle {
    BoxStyle {
        display, direction, wrap: FlexWrap::NoWrap,
        gap: Size2 { width: px(0.0), height: px(0.0) },
        padding: zero_edges(), margin: zero_edges(),
        size: Size2 { width: auto(), height: auto() },
        min_size: Size2 { width: auto(), height: auto() },
        max_size: Size2 { width: auto(), height: auto() },
        position: Position::Relative,
        inset: InsetVal { top: None, right: None, bottom: None, left: None },
        overflow: Overflow::Visible,
        align_items: ItemAlign::Stretch, align_self: ItemAlign::Auto,
        align_content: ContentAlign::Auto, justify_content: ContentAlign::Start,
        grow: nn(0.0), shrink: nn(1.0), basis: auto(),
        grid_columns: Vec::new(), grid_rows: Vec::new(),
        grid_auto_flow: GridAutoFlow::Row, grid_auto_rows: auto(), grid_auto_fill_min: auto(),
        grid_column_span: Count::try_new(1).expect("1"), grid_row_span: Count::try_new(1).expect("1"),
    }
}

pub trait IntoDragConfig {
    fn into_drag_config(self) -> DragConfig;
}

impl IntoDragConfig for DragConfig {
    fn into_drag_config(self) -> DragConfig { self }
}

#[derive(Clone, Debug)]
pub struct DragBuilder {
    payload: crate::ValString,
    hide_off_surface: bool,
    threshold_px: NonNegF64,
    on_drop: crate::CommandRef,
    ghost_opacity: Option<Opacity>,
    on_drag_start: Option<crate::CommandRef>,
    on_cancel: Option<crate::CommandRef>,
}

pub fn drag(payload: impl IntoValString, on_drop: impl IntoCommandRef) -> DragBuilder {
    DragBuilder {
        payload: payload.into_val_string(),
        hide_off_surface: false,
        threshold_px: nn(4.0),
        on_drop: on_drop.into_command_ref(),
        ghost_opacity: None,
        on_drag_start: None,
        on_cancel: None,
    }
}

impl DragBuilder {
    pub fn hide_off_surface(mut self, hide: bool) -> Self { self.hide_off_surface = hide; self }
    pub fn threshold_px(mut self, px: f64) -> Self { self.threshold_px = nn(px); self }
    pub fn ghost_opacity(mut self, opacity: f64) -> Self {
        self.ghost_opacity = Some(Opacity::try_new(opacity).expect("opacity in 0..=1"));
        self
    }
    pub fn on_drag_start(mut self, cmd: impl IntoCommandRef) -> Self {
        self.on_drag_start = Some(cmd.into_command_ref());
        self
    }
    pub fn on_cancel(mut self, cmd: impl IntoCommandRef) -> Self {
        self.on_cancel = Some(cmd.into_command_ref());
        self
    }
    pub fn build(self) -> DragConfig { self.into() }
}

impl From<DragBuilder> for DragConfig {
    fn from(d: DragBuilder) -> Self {
        DragConfig {
            payload: d.payload,
            hide_off_surface: d.hide_off_surface,
            threshold_px: d.threshold_px,
            on_drop: d.on_drop,
            ghost_opacity: d.ghost_opacity,
            on_drag_start: d.on_drag_start,
            on_cancel: d.on_cancel,
        }
    }
}

impl IntoDragConfig for DragBuilder {
    fn into_drag_config(self) -> DragConfig { self.into() }
}

fn ensure_states(common: &mut NodeCommon) -> &mut InteractionStyles {
    common.states.get_or_insert(InteractionStyles { hover: None, active: None, focus: None, disabled: None, drag_over: None, dragging: None, selected: None })
}

macro_rules! impl_common_setters {
    ($($ty:ident),* $(,)?) => {
        $(impl $ty {
            pub fn id(mut self, id: impl Into<String>) -> Self { self.common.id = id.into(); self }
            pub fn visible(mut self, visible: impl IntoValBool) -> Self { self.common.visible = visible.into_val_bool(); self }
            pub fn opacity(mut self, opacity: impl IntoValOpacity) -> Self { self.common.opacity = opacity.into_val_opacity(); self }
            pub fn a11y_label(mut self, label: impl IntoValString) -> Self { self.common.a11y_label = Some(label.into_val_string()); self }
            pub fn tooltip(mut self, tip: impl IntoValString) -> Self { self.common.tooltip = Some(tip.into_val_string()); self }
            pub fn hit_mode(mut self, mode: HitMode) -> Self { self.common.hit_mode = mode; self }
            pub fn cursor(mut self, cursor: CursorIcon) -> Self { self.common.cursor = cursor; self }
            pub fn hover(mut self, f: impl FnOnce(StyleOverrideBuilder) -> StyleOverrideBuilder) -> Self {
                ensure_states(&mut self.common).hover = Some(f(StyleOverrideBuilder::new()).build()); self
            }
            pub fn active(mut self, f: impl FnOnce(StyleOverrideBuilder) -> StyleOverrideBuilder) -> Self {
                ensure_states(&mut self.common).active = Some(f(StyleOverrideBuilder::new()).build()); self
            }
            pub fn focus(mut self, f: impl FnOnce(StyleOverrideBuilder) -> StyleOverrideBuilder) -> Self {
                ensure_states(&mut self.common).focus = Some(f(StyleOverrideBuilder::new()).build()); self
            }
            pub fn disabled(mut self, f: impl FnOnce(StyleOverrideBuilder) -> StyleOverrideBuilder) -> Self {
                ensure_states(&mut self.common).disabled = Some(f(StyleOverrideBuilder::new()).build()); self
            }
            pub fn drag_over(mut self, f: impl FnOnce(StyleOverrideBuilder) -> StyleOverrideBuilder) -> Self {
                ensure_states(&mut self.common).drag_over = Some(f(StyleOverrideBuilder::new()).build()); self
            }
            pub fn dragging(mut self, f: impl FnOnce(StyleOverrideBuilder) -> StyleOverrideBuilder) -> Self {
                ensure_states(&mut self.common).dragging = Some(f(StyleOverrideBuilder::new()).build()); self
            }
            pub fn selected_style(mut self, f: impl FnOnce(StyleOverrideBuilder) -> StyleOverrideBuilder) -> Self {
                ensure_states(&mut self.common).selected = Some(f(StyleOverrideBuilder::new()).build()); self
            }
            pub fn translate(mut self, x: impl IntoValF64, y: impl IntoValF64) -> Self {
                self.common.translate = Some(TranslateVal { x: x.into_val_f64(), y: y.into_val_f64() }); self
            }
            pub fn z_order(mut self, z: impl IntoValF64) -> Self {
                self.common.z_order = Some(z.into_val_f64()); self
            }
            pub fn drag(mut self, drag: impl IntoDragConfig) -> Self {
                self.common.drag = Some(drag.into_drag_config()); self
            }
            pub fn selected(mut self, selected: impl IntoValBool) -> Self {
                self.common.selected = Some(selected.into_val_bool()); self
            }
            pub fn style_class(mut self, name: impl Into<String>) -> Self {
                self.common.style_class = Some(name.into()); self
            }
        })*
    };
}

// ---------------------------------------------------------------------------
// StyleOverrideBuilder (strictly static paint/compositor/cursor overrides)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct StyleOverrideBuilder(Option<StyleOverride>);

impl Default for StyleOverrideBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl StyleOverrideBuilder {
    pub fn new() -> Self {
        Self(Some(StyleOverride {
            background: None, border: None, radii: None, shadow: None, opacity: None,
            text_color: None, path_fill: None, path_stroke_paint: None, cursor: None,
        }))
    }
    fn slot(&mut self) -> &mut StyleOverride { self.0.as_mut().expect("StyleOverride initialized") }
    pub fn bg(mut self, fill: impl IntoStaticFillPaint) -> Self { self.slot().background = Some(fill.into_static_fill_paint()); self }
    pub fn border(mut self, width: f64, fill: impl IntoStaticFillPaint) -> Self {
        self.slot().border = Some(StaticBorder { fill: fill.into_static_fill_paint(), width: nn(width) }); self
    }
    pub fn radius(mut self, radii: impl IntoStaticCornerRadii) -> Self { self.slot().radii = Some(radii.into_static_corner_radii()); self }
    pub fn shadow(mut self, ox: f64, oy: f64, blur_px: f64, color: ColorRef) -> Self {
        self.slot().shadow = Some(StaticDropShadow { offset_x: fin(ox), offset_y: fin(oy), blur_px: nn(blur_px), color }); self
    }
    pub fn opacity(mut self, opacity: f64) -> Self { self.slot().opacity = Some(Opacity::try_new(opacity).expect("opacity in 0..=1")); self }
    pub fn text_color(mut self, color: ColorRef) -> Self { self.slot().text_color = Some(color); self }
    pub fn path_fill(mut self, fill: impl IntoStaticFillPaint) -> Self { self.slot().path_fill = Some(fill.into_static_fill_paint()); self }
    pub fn path_stroke(mut self, fill: impl IntoStaticFillPaint) -> Self { self.slot().path_stroke_paint = Some(fill.into_static_fill_paint()); self }
    pub fn cursor(mut self, cursor: CursorIcon) -> Self { self.slot().cursor = Some(cursor); self }
    pub fn build(self) -> StyleOverride { self.0.expect("StyleOverride initialized") }
}

// ---------------------------------------------------------------------------
// StyleClassBuilder (named reusable paint + interaction-state bundle)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct StyleClassBuilder {
    name: String,
    base: Option<StyleOverrideBuilder>,
    states: Option<InteractionStyles>,
}

pub fn style_class(name: impl Into<String>) -> StyleClassBuilder {
    StyleClassBuilder::new(name)
}

impl StyleClassBuilder {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), base: None, states: None }
    }
    fn base_slot(&mut self) -> &mut StyleOverrideBuilder {
        self.base.get_or_insert_with(StyleOverrideBuilder::new)
    }
    fn states_slot(&mut self) -> &mut InteractionStyles {
        self.states.get_or_insert(InteractionStyles {
            hover: None, active: None, focus: None, disabled: None, drag_over: None, dragging: None, selected: None,
        })
    }
    fn edit_base(mut self, f: impl FnOnce(StyleOverrideBuilder) -> StyleOverrideBuilder) -> Self {
        let b = self.base.take().unwrap_or_else(StyleOverrideBuilder::new);
        self.base = Some(f(b));
        self
    }
    pub fn bg(self, fill: impl IntoStaticFillPaint) -> Self { self.edit_base(|b| b.bg(fill)) }
    pub fn border(self, width: f64, fill: impl IntoStaticFillPaint) -> Self { self.edit_base(|b| b.border(width, fill)) }
    pub fn radius(self, radii: impl IntoStaticCornerRadii) -> Self { self.edit_base(|b| b.radius(radii)) }
    pub fn shadow(self, ox: f64, oy: f64, blur_px: f64, color: ColorRef) -> Self { self.edit_base(|b| b.shadow(ox, oy, blur_px, color)) }
    pub fn opacity(self, opacity: f64) -> Self { self.edit_base(|b| b.opacity(opacity)) }
    pub fn text_color(self, color: ColorRef) -> Self { self.edit_base(|b| b.text_color(color)) }
    pub fn path_fill(self, fill: impl IntoStaticFillPaint) -> Self { self.edit_base(|b| b.path_fill(fill)) }
    pub fn path_stroke(self, fill: impl IntoStaticFillPaint) -> Self { self.edit_base(|b| b.path_stroke(fill)) }
    pub fn cursor(mut self, cursor: CursorIcon) -> Self {
        let b = self.base_slot();
        let next = std::mem::take(b).cursor(cursor);
        *b = next;
        self
    }
    pub fn hover(mut self, f: impl FnOnce(StyleOverrideBuilder) -> StyleOverrideBuilder) -> Self {
        self.states_slot().hover = Some(f(StyleOverrideBuilder::new()).build()); self
    }
    pub fn active(mut self, f: impl FnOnce(StyleOverrideBuilder) -> StyleOverrideBuilder) -> Self {
        self.states_slot().active = Some(f(StyleOverrideBuilder::new()).build()); self
    }
    pub fn focus(mut self, f: impl FnOnce(StyleOverrideBuilder) -> StyleOverrideBuilder) -> Self {
        self.states_slot().focus = Some(f(StyleOverrideBuilder::new()).build()); self
    }
    pub fn disabled(mut self, f: impl FnOnce(StyleOverrideBuilder) -> StyleOverrideBuilder) -> Self {
        self.states_slot().disabled = Some(f(StyleOverrideBuilder::new()).build()); self
    }
    pub fn drag_over(mut self, f: impl FnOnce(StyleOverrideBuilder) -> StyleOverrideBuilder) -> Self {
        self.states_slot().drag_over = Some(f(StyleOverrideBuilder::new()).build()); self
    }
    pub fn dragging(mut self, f: impl FnOnce(StyleOverrideBuilder) -> StyleOverrideBuilder) -> Self {
        self.states_slot().dragging = Some(f(StyleOverrideBuilder::new()).build()); self
    }
    pub fn selected(mut self, f: impl FnOnce(StyleOverrideBuilder) -> StyleOverrideBuilder) -> Self {
        self.states_slot().selected = Some(f(StyleOverrideBuilder::new()).build()); self
    }
    pub fn build(self) -> StyleClass {
        StyleClass {
            name: self.name,
            base: self.base.map(StyleOverrideBuilder::build),
            states: self.states,
        }
    }
}

// ---------------------------------------------------------------------------
// BoxBuilder (col / row / grid / box_)
// ---------------------------------------------------------------------------

pub struct BoxBuilder {
    common: NodeCommon,
    style: BoxStyle,
    paint: Paint,
    role: Role,
    children: Vec<Node>,
    on_pointer: Option<crate::CommandRef>,
    on_wheel: Option<crate::CommandRef>,
    tooltip_node: Option<Box<Node>>,
}

pub fn col() -> BoxBuilder { BoxBuilder::new(Display::Flex, Direction::Column) }
pub fn row() -> BoxBuilder { BoxBuilder::new(Display::Flex, Direction::Row) }
pub fn grid() -> BoxBuilder { BoxBuilder::new(Display::Grid, Direction::Row) }
pub fn box_() -> BoxBuilder { BoxBuilder::new(Display::Flex, Direction::Column) }

impl BoxBuilder {
    fn new(display: Display, direction: Direction) -> Self {
        Self {
            common: default_common(),
            style: default_box_style(display, direction),
            paint: Paint { background: None, border: None, radii: 0.0.into_corner_radii(), shadow: None },
            role: Role::Group,
            children: Vec::new(),
            on_pointer: None,
            on_wheel: None,
            tooltip_node: None,
        }
    }
    pub fn display(mut self, display: Display) -> Self { self.style.display = display; self }
    pub fn direction(mut self, dir: Direction) -> Self { self.style.direction = dir; self }
    pub fn wrap(mut self, wrap: FlexWrap) -> Self { self.style.wrap = wrap; self }
    pub fn width(mut self, w: impl IntoDimensionVal) -> Self { self.style.size.width = w.into_dimension_val(); self }
    pub fn height(mut self, h: impl IntoDimensionVal) -> Self { self.style.size.height = h.into_dimension_val(); self }
    pub fn size(mut self, w: impl IntoDimensionVal, h: impl IntoDimensionVal) -> Self {
        self.style.size = Size2 { width: w.into_dimension_val(), height: h.into_dimension_val() }; self
    }
    pub fn min_size(mut self, w: impl IntoDimensionVal, h: impl IntoDimensionVal) -> Self {
        self.style.min_size = Size2 { width: w.into_dimension_val(), height: h.into_dimension_val() }; self
    }
    pub fn max_size(mut self, w: impl IntoDimensionVal, h: impl IntoDimensionVal) -> Self {
        self.style.max_size = Size2 { width: w.into_dimension_val(), height: h.into_dimension_val() }; self
    }
    pub fn gap(mut self, g: impl IntoDimensionVal) -> Self {
        let d = g.into_dimension_val(); self.style.gap = Size2 { width: d.clone(), height: d }; self
    }
    pub fn gap_xy(mut self, x: impl IntoDimensionVal, y: impl IntoDimensionVal) -> Self {
        self.style.gap = Size2 { width: x.into_dimension_val(), height: y.into_dimension_val() }; self
    }
    pub fn padding(mut self, p: impl IntoEdges) -> Self { self.style.padding = p.into_edges(); self }
    pub fn margin(mut self, m: impl IntoEdges) -> Self { self.style.margin = m.into_edges(); self }
    pub fn inset(mut self, top: impl Into<Option<DimensionVal>>, right: impl Into<Option<DimensionVal>>, bottom: impl Into<Option<DimensionVal>>, left: impl Into<Option<DimensionVal>>) -> Self {
        self.style.inset = InsetVal { top: top.into(), right: right.into(), bottom: bottom.into(), left: left.into() }; self
    }
    pub fn position(mut self, pos: Position) -> Self { self.style.position = pos; self }
    pub fn overflow(mut self, overflow: Overflow) -> Self { self.style.overflow = overflow; self }
    pub fn align_items(mut self, align: ItemAlign) -> Self { self.style.align_items = align; self }
    pub fn align_self(mut self, align: ItemAlign) -> Self { self.style.align_self = align; self }
    pub fn align_content(mut self, align: ContentAlign) -> Self { self.style.align_content = align; self }
    pub fn justify_content(mut self, align: ContentAlign) -> Self { self.style.justify_content = align; self }
    pub fn grow(mut self, grow: f64) -> Self { self.style.grow = nn(grow); self }
    pub fn shrink(mut self, shrink: f64) -> Self { self.style.shrink = nn(shrink); self }
    pub fn basis(mut self, basis: impl IntoDimensionVal) -> Self { self.style.basis = basis.into_dimension_val(); self }
    pub fn grid_columns(mut self, cols: Vec<DimensionVal>) -> Self { self.style.grid_columns = cols; self }
    pub fn grid_rows(mut self, rows: Vec<DimensionVal>) -> Self { self.style.grid_rows = rows; self }
    pub fn grid_auto_flow(mut self, flow: GridAutoFlow) -> Self { self.style.grid_auto_flow = flow; self }
    pub fn grid_auto_rows(mut self, d: impl IntoDimensionVal) -> Self { self.style.grid_auto_rows = d.into_dimension_val(); self }
    pub fn grid_auto_fill_min(mut self, d: impl IntoDimensionVal) -> Self { self.style.grid_auto_fill_min = d.into_dimension_val(); self }
    pub fn grid_span(mut self, cols: i32, rows: i32) -> Self {
        self.style.grid_column_span = Count::try_new(cols).expect("cols >= 0");
        self.style.grid_row_span = Count::try_new(rows).expect("rows >= 0");
        self
    }
    pub fn role(mut self, role: Role) -> Self { self.role = role; self }
    pub fn bg(mut self, fill: impl IntoFillPaint) -> Self { self.paint.background = Some(fill.into_fill_paint()); self }
    pub fn border(mut self, width: impl IntoValF64, fill: impl IntoFillPaint) -> Self {
        self.paint.border = Some(Border { fill: fill.into_fill_paint(), width: width.into_val_f64() }); self
    }
    pub fn radius(mut self, radii: impl IntoCornerRadii) -> Self { self.paint.radii = radii.into_corner_radii(); self }
    pub fn shadow(mut self, ox: impl IntoValF64, oy: impl IntoValF64, blur_px: impl IntoValF64, color: impl IntoColorVal) -> Self {
        self.paint.shadow = Some(DropShadow { offset_x: ox.into_val_f64(), offset_y: oy.into_val_f64(), blur_px: blur_px.into_val_f64(), color: color.into_color_val() });
        self
    }
    pub fn on_pointer(mut self, cmd: impl IntoCommandRef) -> Self { self.on_pointer = Some(cmd.into_command_ref()); self }
    pub fn on_wheel(mut self, cmd: impl IntoCommandRef) -> Self { self.on_wheel = Some(cmd.into_command_ref()); self }
    pub fn tooltip_node(mut self, node: impl Into<Node>) -> Self { self.tooltip_node = Some(Box::new(node.into())); self }
    pub fn child(mut self, node: impl Into<Node>) -> Self { self.children.push(node.into()); self }
    pub fn children(mut self, iter: impl IntoIterator<Item = impl Into<Node>>) -> Self { self.children.extend(iter.into_iter().map(Into::into)); self }
    pub fn build(self) -> Node { self.into() }
}

impl From<BoxBuilder> for Node {
    fn from(b: BoxBuilder) -> Self {
        Node::Box(BoxNode { common: b.common, style: b.style, paint: b.paint, role: b.role, children: b.children, on_pointer: b.on_pointer, on_wheel: b.on_wheel, tooltip_node: b.tooltip_node })
    }
}

// ---------------------------------------------------------------------------
// PathBuilder
// ---------------------------------------------------------------------------

pub struct PathBuilder {
    common: NodeCommon,
    width: NonNegF64,
    height: NonNegF64,
    ops: Vec<PathOp>,
    cache_key: Option<i64>,
    fill: Option<FillPaint>,
    stroke: Option<StrokeStyle>,
    stroke_paint: Option<FillPaint>,
    shadow: Option<DropShadow>,
    on_pointer: Option<crate::CommandRef>,
    on_wheel: Option<crate::CommandRef>,
    tooltip_node: Option<Box<Node>>,
}

pub fn path(width: f64, height: f64) -> PathBuilder {
    PathBuilder {
        common: default_common(), width: nn(width), height: nn(height), ops: Vec::new(), cache_key: None,
        fill: None, stroke: None, stroke_paint: None, shadow: None, on_pointer: None, on_wheel: None,
        tooltip_node: None,
    }
}

impl PathBuilder {
    pub fn fill(mut self, paint: impl IntoFillPaint) -> Self { self.fill = Some(paint.into_fill_paint()); self }
    pub fn stroke(mut self, width: f64, paint: impl IntoFillPaint) -> Self {
        self.stroke = Some(StrokeStyle { width: nn(width), cap: StrokeCap::Butt, join: StrokeJoin::Miter, miter_limit: fin(4.0) });
        self.stroke_paint = Some(paint.into_fill_paint());
        self
    }
    pub fn stroke_styled(mut self, style: StrokeStyle, paint: impl IntoFillPaint) -> Self {
        self.stroke = Some(style); self.stroke_paint = Some(paint.into_fill_paint()); self
    }
    pub fn cache_key(mut self, key: i64) -> Self { self.cache_key = Some(key); self }
    pub fn shadow(mut self, ox: impl IntoValF64, oy: impl IntoValF64, blur_px: impl IntoValF64, color: impl IntoColorVal) -> Self {
        self.shadow = Some(DropShadow { offset_x: ox.into_val_f64(), offset_y: oy.into_val_f64(), blur_px: blur_px.into_val_f64(), color: color.into_color_val() });
        self
    }
    pub fn move_to(mut self, x: f64, y: f64) -> Self { self.ops.push(PathOp::MoveTo(PathMoveTo { x: fin(x), y: fin(y) })); self }
    pub fn line_to(mut self, x: f64, y: f64) -> Self { self.ops.push(PathOp::LineTo(PathLineTo { x: fin(x), y: fin(y) })); self }
    pub fn quad_to(mut self, cx: f64, cy: f64, x: f64, y: f64) -> Self {
        self.ops.push(PathOp::QuadTo(PathQuadTo { cx: fin(cx), cy: fin(cy), x: fin(x), y: fin(y) })); self
    }
    pub fn cubic_to(mut self, c1x: f64, c1y: f64, c2x: f64, c2y: f64, x: f64, y: f64) -> Self {
        self.ops.push(PathOp::CubicTo(PathCubicTo { c1x: fin(c1x), c1y: fin(c1y), c2x: fin(c2x), c2y: fin(c2y), x: fin(x), y: fin(y) })); self
    }
    pub fn close(mut self) -> Self { self.ops.push(PathOp::Close); self }
    pub fn line(mut self, x0: f64, y0: f64, w0: f64, x1: f64, y1: f64, w1: f64, cap: StrokeCap) -> Self {
        self.ops.push(PathOp::Line(PathLine { x0: fin(x0), y0: fin(y0), w0: nn(w0), x1: fin(x1), y1: fin(y1), w1: nn(w1), cap })); self
    }
    pub fn rect(mut self, x: f64, y: f64, w: f64, h: f64) -> Self {
        self.ops.push(PathOp::Rect(PathRect { x: fin(x), y: fin(y), w: nn(w), h: nn(h), stroke_width: None })); self
    }
    pub fn rect_stroked(mut self, x: f64, y: f64, w: f64, h: f64, stroke_width: f64) -> Self {
        self.ops.push(PathOp::Rect(PathRect { x: fin(x), y: fin(y), w: nn(w), h: nn(h), stroke_width: Some(nn(stroke_width)) })); self
    }
    pub fn circle(mut self, cx: f64, cy: f64, r: f64) -> Self {
        self.ops.push(PathOp::Circle(PathCircle { cx: fin(cx), cy: fin(cy), r: nn(r), stroke_width: None })); self
    }
    pub fn circle_stroked(mut self, cx: f64, cy: f64, r: f64, stroke_width: f64) -> Self {
        self.ops.push(PathOp::Circle(PathCircle { cx: fin(cx), cy: fin(cy), r: nn(r), stroke_width: Some(nn(stroke_width)) })); self
    }
    pub fn rounded_rect(mut self, x: f64, y: f64, w: f64, h: f64, radii: impl IntoCornerRadii) -> Self {
        self.ops.push(PathOp::RoundedRect(PathRoundedRect { x: fin(x), y: fin(y), w: nn(w), h: nn(h), radii: radii.into_corner_radii(), stroke_width: None })); self
    }
    pub fn rounded_rect_stroked(mut self, x: f64, y: f64, w: f64, h: f64, radii: impl IntoCornerRadii, stroke_width: f64) -> Self {
        self.ops.push(PathOp::RoundedRect(PathRoundedRect { x: fin(x), y: fin(y), w: nn(w), h: nn(h), radii: radii.into_corner_radii(), stroke_width: Some(nn(stroke_width)) })); self
    }
    /// Appends a clockwise-positive `PathArc`. Explicit `stroke_width` is required (`None` is invalid in `thing-core`).
    pub fn arc(mut self, cx: f64, cy: f64, radius: f64, start_rad: f64, end_rad: impl IntoValF64, stroke_width: impl IntoValF64) -> Self {
        self.ops.push(PathOp::Arc(PathArc {
            cx: fin(cx), cy: fin(cy), radius: nn(radius), start_rad: fin(start_rad),
            end_rad: end_rad.into_val_f64(), stroke_width: Some(stroke_width.into_val_f64()),
        }));
        self
    }
    pub fn on_pointer(mut self, cmd: impl IntoCommandRef) -> Self { self.on_pointer = Some(cmd.into_command_ref()); self }
    pub fn on_wheel(mut self, cmd: impl IntoCommandRef) -> Self { self.on_wheel = Some(cmd.into_command_ref()); self }
    pub fn tooltip_node(mut self, node: impl Into<Node>) -> Self { self.tooltip_node = Some(Box::new(node.into())); self }
    pub fn build(self) -> Node { self.into() }
}

impl From<PathBuilder> for Node {
    fn from(p: PathBuilder) -> Self {
        Node::Path(PathNode {
            common: p.common, width: p.width, height: p.height, ops: p.ops, cache_key: p.cache_key,
            fill: p.fill, stroke: p.stroke, stroke_paint: p.stroke_paint, shadow: p.shadow,
            on_pointer: p.on_pointer, on_wheel: p.on_wheel, tooltip_node: p.tooltip_node,
        })
    }
}

// ---------------------------------------------------------------------------
// Leaf & Container Builders
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct TextSpanBuilder {
    text: crate::ValString,
    style_token: Option<String>,
    color: Option<crate::ColorVal>,
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
}

pub fn text_span(text: impl IntoValString) -> TextSpanBuilder {
    TextSpanBuilder {
        text: text.into_val_string(),
        style_token: None,
        color: None,
        bold: None,
        italic: None,
        underline: None,
    }
}

impl TextSpanBuilder {
    pub fn style_token(mut self, token: impl Into<String>) -> Self { self.style_token = Some(token.into()); self }
    pub fn color(mut self, color: impl IntoColorVal) -> Self { self.color = Some(color.into_color_val()); self }
    pub fn bold(mut self, bold: bool) -> Self { self.bold = Some(bold); self }
    pub fn italic(mut self, italic: bool) -> Self { self.italic = Some(italic); self }
    pub fn underline(mut self, underline: bool) -> Self { self.underline = Some(underline); self }
    pub fn build(self) -> TextSpan { self.into() }
}

impl From<TextSpanBuilder> for TextSpan {
    fn from(s: TextSpanBuilder) -> Self {
        TextSpan {
            text: s.text,
            style_token: s.style_token,
            color: s.color,
            bold: s.bold,
            italic: s.italic,
            underline: s.underline,
        }
    }
}

pub struct TextBuilder {
    common: NodeCommon, content: crate::ValString, style_token: String, wrap: bool,
    max_lines: Option<Count>, selectable: bool, axes: Vec<FontAxis>, features: Vec<FontFeature>, palette: Option<Count>,
    ellipsis: Option<bool>, spans: Option<Vec<TextSpan>>,
}
pub fn text(content: impl IntoValString) -> TextBuilder {
    TextBuilder {
        common: default_common(), content: content.into_val_string(), style_token: "body".into(),
        wrap: true, max_lines: None, selectable: false, axes: Vec::new(), features: Vec::new(), palette: None,
        ellipsis: None, spans: None,
    }
}
pub fn rich_text(spans: impl IntoIterator<Item = impl Into<TextSpan>>) -> TextBuilder {
    text("").spans(spans)
}
impl TextBuilder {
    pub fn style_token(mut self, token: impl Into<String>) -> Self { self.style_token = token.into(); self }
    pub fn wrap(mut self, wrap: bool) -> Self { self.wrap = wrap; self }
    pub fn max_lines(mut self, n: i32) -> Self { self.max_lines = Some(Count::try_new(n).expect("max_lines >= 0")); self }
    pub fn selectable(mut self, selectable: bool) -> Self { self.selectable = selectable; self }
    pub fn ellipsis(mut self, ellipsis: bool) -> Self { self.ellipsis = Some(ellipsis); self }
    pub fn axis(mut self, tag: &str, value: f64) -> Self {
        self.axes.push(FontAxis { tag: FontTag::try_new(tag).expect("4-byte tag"), value: fin(value) }); self
    }
    pub fn feature(mut self, tag: &str, value: i32, start: i32, end: Option<i32>) -> Self {
        self.features.push(FontFeature {
            tag: FontTag::try_new(tag).expect("4-byte tag"),
            value: Count::try_new(value).expect("value >= 0"),
            start: Count::try_new(start).expect("start >= 0"),
            end: end.map(|e| Count::try_new(e).expect("end >= 0")),
        });
        self
    }
    pub fn palette(mut self, palette: i32) -> Self { self.palette = Some(Count::try_new(palette).expect("palette >= 0")); self }
    pub fn spans(mut self, spans: impl IntoIterator<Item = impl Into<TextSpan>>) -> Self {
        self.spans = Some(spans.into_iter().map(Into::into).collect());
        self
    }
    pub fn span(mut self, span: impl Into<TextSpan>) -> Self {
        self.spans.get_or_insert_with(Vec::new).push(span.into());
        self
    }
    pub fn build(self) -> Node { self.into() }
}
impl From<TextBuilder> for Node {
    fn from(t: TextBuilder) -> Self {
        Node::Text(TextNode { common: t.common, content: t.content, style_token: t.style_token, wrap: t.wrap, max_lines: t.max_lines, selectable: t.selectable, axes: t.axes, features: t.features, palette: t.palette, ellipsis: t.ellipsis, spans: t.spans })
    }
}

pub struct ButtonBuilder {
    common: NodeCommon, content: Vec<Node>, on_activate: crate::CommandRef,
    enabled: crate::ValBool, active_flag: Option<crate::ValBool>, tooltip_node: Option<Box<Node>>,
    arg: Option<crate::ValString>,
}
pub fn button(on_activate: impl IntoCommandRef, content: impl Into<Node>) -> ButtonBuilder {
    ButtonBuilder { common: default_common(), content: vec![content.into()], on_activate: on_activate.into_command_ref(), enabled: true.into_val_bool(), active_flag: None, tooltip_node: None, arg: None }
}
impl ButtonBuilder {
    pub fn enabled(mut self, enabled: impl IntoValBool) -> Self { self.enabled = enabled.into_val_bool(); self }
    pub fn active_flag(mut self, active: impl IntoValBool) -> Self { self.active_flag = Some(active.into_val_bool()); self }
    pub fn child(mut self, node: impl Into<Node>) -> Self { self.content.push(node.into()); self }
    pub fn tooltip_node(mut self, node: impl Into<Node>) -> Self { self.tooltip_node = Some(Box::new(node.into())); self }
    pub fn arg(mut self, arg: impl IntoValString) -> Self { self.arg = Some(arg.into_val_string()); self }
    pub fn build(self) -> Node { self.into() }
}
impl From<ButtonBuilder> for Node {
    fn from(b: ButtonBuilder) -> Self { Node::Button(ButtonNode { common: b.common, content: b.content, on_activate: b.on_activate, enabled: b.enabled, active: b.active_flag, tooltip_node: b.tooltip_node, arg: b.arg }) }
}

pub struct ToggleBuilder {
    common: NodeCommon,
    checked: crate::ValBool,
    on_change: crate::CommandRef,
    enabled: Option<crate::ValBool>,
}
pub fn toggle(checked: impl IntoValBool, on_change: impl IntoCommandRef) -> ToggleBuilder {
    ToggleBuilder {
        common: default_common(),
        checked: checked.into_val_bool(),
        on_change: on_change.into_command_ref(),
        enabled: None,
    }
}
impl ToggleBuilder {
    pub fn enabled(mut self, enabled: impl IntoValBool) -> Self {
        self.enabled = Some(enabled.into_val_bool());
        self
    }
}
impl From<ToggleBuilder> for Node {
    fn from(t: ToggleBuilder) -> Self {
        Node::Toggle(ToggleNode {
            common: t.common,
            checked: t.checked,
            on_change: t.on_change,
            enabled: t.enabled,
        })
    }
}

pub struct SliderBuilder {
    common: NodeCommon,
    min: FiniteF64,
    max: FiniteF64,
    step: NonNegF64,
    value: crate::ValFiniteF64,
    commit: crate::CommandRef,
    on_scrub: Option<crate::CommandRef>,
    enabled: Option<crate::ValBool>,
}
pub fn slider(min: f64, max: f64, step: f64, value: impl IntoValF64, commit: impl IntoCommandRef) -> SliderBuilder {
    SliderBuilder {
        common: default_common(),
        min: fin(min),
        max: fin(max),
        step: nn(step),
        value: value.into_val_f64(),
        commit: commit.into_command_ref(),
        on_scrub: None,
        enabled: None,
    }
}
impl SliderBuilder {
    pub fn on_scrub(mut self, cmd: impl IntoCommandRef) -> Self { self.on_scrub = Some(cmd.into_command_ref()); self }
    pub fn enabled(mut self, enabled: impl IntoValBool) -> Self {
        self.enabled = Some(enabled.into_val_bool());
        self
    }
}
impl From<SliderBuilder> for Node {
    fn from(s: SliderBuilder) -> Self {
        Node::Slider(SliderNode {
            common: s.common,
            min: s.min,
            max: s.max,
            step: s.step,
            value: s.value,
            commit: s.commit,
            on_scrub: s.on_scrub,
            enabled: s.enabled,
        })
    }
}

pub struct TextInputBuilder {
    common: NodeCommon,
    multiline: bool,
    input_kind: InputKind,
    placeholder: crate::ValString,
    initial: crate::ValString,
    submit: crate::CommandRef,
    on_change: Option<crate::CommandRef>,
    enabled: Option<crate::ValBool>,
    read_only: Option<bool>,
    max_length: Option<Count>,
}
pub fn text_input(initial: impl IntoValString, submit: impl IntoCommandRef) -> TextInputBuilder {
    TextInputBuilder {
        common: default_common(),
        multiline: false,
        input_kind: InputKind::Text,
        placeholder: "".into_val_string(),
        initial: initial.into_val_string(),
        submit: submit.into_command_ref(),
        on_change: None,
        enabled: None,
        read_only: None,
        max_length: None,
    }
}
impl TextInputBuilder {
    pub fn multiline(mut self, multiline: bool) -> Self { self.multiline = multiline; self }
    pub fn input_kind(mut self, kind: InputKind) -> Self { self.input_kind = kind; self }
    pub fn password(mut self) -> Self { self.input_kind = InputKind::Password; self }
    pub fn placeholder(mut self, placeholder: impl IntoValString) -> Self { self.placeholder = placeholder.into_val_string(); self }
    pub fn on_change(mut self, cmd: impl IntoCommandRef) -> Self { self.on_change = Some(cmd.into_command_ref()); self }
    pub fn enabled(mut self, enabled: impl IntoValBool) -> Self {
        self.enabled = Some(enabled.into_val_bool());
        self
    }
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = Some(read_only);
        self
    }
    pub fn max_length(mut self, max_length: u32) -> Self {
        let count = i32::try_from(max_length).expect("max_length fits in i32");
        self.max_length = Some(Count::try_new(count).expect("max_length >= 0"));
        self
    }
}
impl From<TextInputBuilder> for Node {
    fn from(t: TextInputBuilder) -> Self {
        Node::TextInput(TextInputNode {
            common: t.common,
            multiline: t.multiline,
            input_kind: t.input_kind,
            placeholder: t.placeholder,
            initial: t.initial,
            submit: t.submit,
            on_change: t.on_change,
            enabled: t.enabled,
            read_only: t.read_only,
            max_length: t.max_length,
        })
    }
}

pub struct SelectBuilder {
    common: NodeCommon,
    options: OptionList,
    value: Bind,
    on_change: crate::CommandRef,
    enabled: Option<crate::ValBool>,
}
pub fn select(options: impl IntoOptionList, value: impl Into<Bind>, on_change: impl IntoCommandRef) -> SelectBuilder {
    SelectBuilder {
        common: default_common(),
        options: options.into_option_list(),
        value: value.into(),
        on_change: on_change.into_command_ref(),
        enabled: None,
    }
}
impl SelectBuilder {
    pub fn enabled(mut self, enabled: impl IntoValBool) -> Self {
        self.enabled = Some(enabled.into_val_bool());
        self
    }
}
impl From<SelectBuilder> for Node {
    fn from(s: SelectBuilder) -> Self {
        Node::Select(SelectNode {
            common: s.common,
            options: s.options,
            value: s.value,
            on_change: s.on_change,
            enabled: s.enabled,
        })
    }
}

pub struct ImageBuilder { common: NodeCommon, catalog: String, asset: String, fit: ImageFit, alt: crate::ValString, tooltip_node: Option<Box<Node>> }
pub fn image(catalog: impl Into<String>, asset: impl Into<String>) -> ImageBuilder {
    ImageBuilder { common: default_common(), catalog: catalog.into(), asset: asset.into(), fit: ImageFit::Contain, alt: "".into_val_string(), tooltip_node: None }
}
impl ImageBuilder {
    pub fn fit(mut self, fit: ImageFit) -> Self { self.fit = fit; self }
    pub fn alt(mut self, alt: impl IntoValString) -> Self { self.alt = alt.into_val_string(); self }
    pub fn tooltip_node(mut self, node: impl Into<Node>) -> Self { self.tooltip_node = Some(Box::new(node.into())); self }
    pub fn build(self) -> Node { self.into() }
}
impl From<ImageBuilder> for Node {
    fn from(i: ImageBuilder) -> Self { Node::Image(ImageNode { common: i.common, catalog: i.catalog, asset: i.asset, fit: i.fit, alt: i.alt, tooltip_node: i.tooltip_node }) }
}

pub struct RepeatBuilder { common: NodeCommon, collection: CollectionSource, key_member: MemberPath, template: Node }
pub fn repeat(collection: impl Into<CollectionSource>, key_member: impl Into<MemberPath>, template: impl Into<Node>) -> RepeatBuilder {
    RepeatBuilder { common: default_common(), collection: collection.into(), key_member: key_member.into(), template: template.into() }
}
impl From<RepeatBuilder> for Node {
    fn from(r: RepeatBuilder) -> Self { Node::Repeat(RepeatNode { common: r.common, collection: r.collection, key_member: r.key_member, template: Box::new(r.template) }) }
}

pub struct OverlayBuilder { common: NodeCommon, anchor: Anchor, modal: bool, dismiss: crate::CommandRef, children: Vec<Node> }
pub fn overlay(anchor: Anchor, dismiss: impl IntoCommandRef) -> OverlayBuilder {
    OverlayBuilder { common: default_common(), anchor, modal: true, dismiss: dismiss.into_command_ref(), children: Vec::new() }
}
impl OverlayBuilder {
    pub fn modal(mut self, modal: bool) -> Self { self.modal = modal; self }
    pub fn child(mut self, node: impl Into<Node>) -> Self { self.children.push(node.into()); self }
    pub fn children(mut self, iter: impl IntoIterator<Item = impl Into<Node>>) -> Self { self.children.extend(iter.into_iter().map(Into::into)); self }
}
impl From<OverlayBuilder> for Node {
    fn from(o: OverlayBuilder) -> Self { Node::Overlay(OverlayNode { common: o.common, anchor: o.anchor, modal: o.modal, dismiss: o.dismiss, children: o.children }) }
}

pub struct GradientBuilder {
    kind: GradientKind,
    stops: Vec<GradientStop>,
}

pub fn linear_grad<C: IntoColorVal>(
    start_x: f64,
    start_y: f64,
    end_x: f64,
    end_y: f64,
    stops: impl IntoIterator<Item = (f64, C)>,
) -> GradientBuilder {
    GradientBuilder {
        kind: GradientKind::Linear(LinearGradient {
            start_x: fin(start_x),
            start_y: fin(start_y),
            end_x: fin(end_x),
            end_y: fin(end_y),
            units: None,
        }),
        stops: stops
            .into_iter()
            .map(|(offset, color)| GradientStop {
                offset: fin(offset),
                color: color.into_color_val(),
            })
            .collect(),
    }
}

pub fn radial_grad<C: IntoColorVal>(
    cx: f64,
    cy: f64,
    radius: f64,
    stops: impl IntoIterator<Item = (f64, C)>,
) -> GradientBuilder {
    GradientBuilder {
        kind: GradientKind::Radial(RadialGradient {
            cx: fin(cx),
            cy: fin(cy),
            radius: nn(radius),
            units: None,
        }),
        stops: stops
            .into_iter()
            .map(|(offset, color)| GradientStop {
                offset: fin(offset),
                color: color.into_color_val(),
            })
            .collect(),
    }
}

impl GradientBuilder {
    pub fn units(mut self, units: GradientUnits) -> Self {
        match &mut self.kind {
            GradientKind::Linear(l) => l.units = Some(units),
            GradientKind::Radial(r) => r.units = Some(units),
        }
        self
    }
    pub fn user_space(self) -> Self {
        self.units(GradientUnits::UserSpace)
    }
    pub fn object_bounding_box(self) -> Self {
        self.units(GradientUnits::ObjectBoundingBox)
    }
    pub fn build(self) -> FillPaint {
        self.into()
    }
}

impl From<GradientBuilder> for FillPaint {
    fn from(g: GradientBuilder) -> Self {
        FillPaint::Gradient(Gradient { gradient_kind: g.kind, stops: g.stops })
    }
}

impl IntoFillPaint for GradientBuilder {
    fn into_fill_paint(self) -> FillPaint {
        self.into()
    }
}

pub struct PlotSeriesBuilder {
    series: Bind,
    mark: PlotMark,
    stroke_paint: Option<FillPaint>,
    fill_paint: Option<FillPaint>,
    stroke_width: Option<crate::ValFiniteF64>,
}

pub fn plot_series(series: impl Into<Bind>, mark: PlotMark) -> PlotSeriesBuilder {
    PlotSeriesBuilder {
        series: series.into(),
        mark,
        stroke_paint: None,
        fill_paint: None,
        stroke_width: None,
    }
}

impl PlotSeriesBuilder {
    pub fn stroke_paint(mut self, paint: impl IntoFillPaint) -> Self { self.stroke_paint = Some(paint.into_fill_paint()); self }
    pub fn fill_paint(mut self, paint: impl IntoFillPaint) -> Self { self.fill_paint = Some(paint.into_fill_paint()); self }
    pub fn stroke_width(mut self, width: impl IntoValF64) -> Self { self.stroke_width = Some(width.into_val_f64()); self }
    pub fn build(self) -> PlotSeries { self.into() }
}

impl From<PlotSeriesBuilder> for PlotSeries {
    fn from(s: PlotSeriesBuilder) -> Self {
        PlotSeries {
            series: s.series,
            mark: s.mark,
            stroke_paint: s.stroke_paint,
            fill_paint: s.fill_paint,
            stroke_width: s.stroke_width,
        }
    }
}

pub struct PlotBuilder {
    common: NodeCommon, series: Bind, mark: PlotMark,
    x_min: Option<FiniteF64>, x_max: Option<FiniteF64>, y_min: Option<FiniteF64>, y_max: Option<FiniteF64>,
    width: Option<DimensionVal>, height: Option<DimensionVal>, on_pointer: Option<crate::CommandRef>, on_wheel: Option<crate::CommandRef>,
    stroke_paint: Option<FillPaint>, fill_paint: Option<FillPaint>, stroke_width: Option<crate::ValFiniteF64>,
    glow: Option<DropShadow>, guide_color: Option<crate::ColorVal>, peak_marker: Option<bool>,
    extra_series: Vec<PlotSeries>,
}
pub fn plot(series: impl Into<Bind>, mark: PlotMark) -> PlotBuilder {
    PlotBuilder {
        common: default_common(), series: series.into(), mark,
        x_min: None, x_max: None, y_min: None, y_max: None,
        width: None, height: None, on_pointer: None, on_wheel: None,
        stroke_paint: None, fill_paint: None, stroke_width: None,
        glow: None, guide_color: None, peak_marker: None, extra_series: Vec::new(),
    }
}
impl PlotBuilder {
    pub fn x_range(mut self, min: f64, max: f64) -> Self { self.x_min = Some(fin(min)); self.x_max = Some(fin(max)); self }
    pub fn y_range(mut self, min: f64, max: f64) -> Self { self.y_min = Some(fin(min)); self.y_max = Some(fin(max)); self }
    pub fn width(mut self, w: impl IntoDimensionVal) -> Self { self.width = Some(w.into_dimension_val()); self }
    pub fn height(mut self, h: impl IntoDimensionVal) -> Self { self.height = Some(h.into_dimension_val()); self }
    pub fn on_pointer(mut self, cmd: impl IntoCommandRef) -> Self { self.on_pointer = Some(cmd.into_command_ref()); self }
    pub fn on_wheel(mut self, cmd: impl IntoCommandRef) -> Self { self.on_wheel = Some(cmd.into_command_ref()); self }
    pub fn stroke_paint(mut self, paint: impl IntoFillPaint) -> Self { self.stroke_paint = Some(paint.into_fill_paint()); self }
    pub fn fill_paint(mut self, paint: impl IntoFillPaint) -> Self { self.fill_paint = Some(paint.into_fill_paint()); self }
    pub fn stroke_width(mut self, width: impl IntoValF64) -> Self { self.stroke_width = Some(width.into_val_f64()); self }
    pub fn glow(mut self, ox: impl IntoValF64, oy: impl IntoValF64, blur_px: impl IntoValF64, color: impl IntoColorVal) -> Self {
        self.glow = Some(DropShadow {
            offset_x: ox.into_val_f64(),
            offset_y: oy.into_val_f64(),
            blur_px: blur_px.into_val_f64(),
            color: color.into_color_val(),
        });
        self
    }
    pub fn guides(mut self, color: impl IntoColorVal) -> Self { self.guide_color = Some(color.into_color_val()); self }
    pub fn guide_color(self, color: impl IntoColorVal) -> Self { self.guides(color) }
    pub fn peak_marker(mut self, enabled: bool) -> Self { self.peak_marker = Some(enabled); self }
    pub fn extra_series(mut self, series: impl Into<PlotSeries>) -> Self { self.extra_series.push(series.into()); self }
    pub fn extra_series_list(mut self, iter: impl IntoIterator<Item = impl Into<PlotSeries>>) -> Self {
        self.extra_series.extend(iter.into_iter().map(Into::into));
        self
    }
    pub fn build(self) -> Node { self.into() }
}
impl From<PlotBuilder> for Node {
    fn from(p: PlotBuilder) -> Self {
        Node::Plot(PlotNode {
            common: p.common, series: p.series, mark: p.mark,
            x_min: p.x_min, x_max: p.x_max, y_min: p.y_min, y_max: p.y_max,
            width: p.width, height: p.height, on_pointer: p.on_pointer, on_wheel: p.on_wheel,
            stroke_paint: p.stroke_paint, fill_paint: p.fill_paint, stroke_width: p.stroke_width,
            glow: p.glow, guide_color: p.guide_color, peak_marker: p.peak_marker,
            extra_series: (!p.extra_series.is_empty()).then_some(p.extra_series),
        })
    }
}

pub struct EmbedBuilder { common: NodeCommon, slot_kind: String, slot_id: String, width: NonNegF64, height: NonNegF64 }
pub fn embed(slot_kind: impl Into<String>, slot_id: impl Into<String>, width: f64, height: f64) -> EmbedBuilder {
    EmbedBuilder { common: default_common(), slot_kind: slot_kind.into(), slot_id: slot_id.into(), width: nn(width), height: nn(height) }
}
impl From<EmbedBuilder> for Node {
    fn from(e: EmbedBuilder) -> Self { Node::Embed(EmbedNode { common: e.common, slot_kind: e.slot_kind, slot_id: e.slot_id, width: e.width, height: e.height }) }
}

pub struct UseBuilder { common: NodeCommon, composition: CompositionRef, args: Vec<Arg> }
pub fn use_(composition: CompositionRef, args: impl IntoIterator<Item = Arg>) -> UseBuilder {
    UseBuilder { common: default_common(), composition, args: args.into_iter().collect() }
}
impl UseBuilder {
    pub fn arg(mut self, name: impl Into<String>, value: ArgValue) -> Self { self.args.push(Arg { name: name.into(), value: Box::new(value) }); self }
}
impl From<UseBuilder> for Node {
    fn from(u: UseBuilder) -> Self { Node::Use(UseNode { common: u.common, composition: u.composition, args: u.args }) }
}

pub struct SlotBuilder(SlotNode);
pub fn slot(param_name: impl Into<String>) -> SlotBuilder { SlotBuilder(SlotNode { param: ParamName { name: param_name.into() } }) }
impl From<SlotBuilder> for Node { fn from(s: SlotBuilder) -> Self { Node::Slot(s.0) } }

impl_common_setters!(
    BoxBuilder, PathBuilder, TextBuilder, ButtonBuilder, ToggleBuilder, SliderBuilder,
    TextInputBuilder, SelectBuilder, ImageBuilder, RepeatBuilder, OverlayBuilder,
    PlotBuilder, EmbedBuilder, UseBuilder,
);
