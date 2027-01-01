//! The substitution: depth first, order preserving. A surface and a composition body go through
//! the same functions; the scope says whether a Param is bound.
//!
//! Expanded ids: inside the expansion of Use `u`, the body root takes `u`'s id and every other
//! body id `b` becomes `u/b`. Arguments are expanded in the caller's scope before the body sees
//! them, so a Slot argument's nodes keep the ids they had in the caller.

use std::collections::{HashMap, HashSet};

use thing_contract::*;

use crate::diagnostic::{Code, Diagnostic};
use crate::port::{Address, Lookup, Record, StatePort};

use super::{Limits, std as thing_std, validate};

/// The deepest input the expander recurses into. This is a stack bound and not the depth rule: the
/// rule (`Limits::max_tree_depth`) is judged by validate on the finished tree, where a slot argument
/// the body never places does not count. It exists because an in-memory tree from a Rust caller can
/// be deeper than any decoded document (CultCache bounds decoded nesting at 256), and recursion
/// over it would overflow the stack. The recursion grows its own stack (`super::grow`), so the bound
/// holds on any thread.
const STACK_BOUND: usize = 1024;

/// A fault the nearest enclosing Use turns into a placeholder (`Invalid`), or one that ends the
/// whole expansion (`Limit`, or `Stack` for input too deep to recurse into).
pub(super) enum Fault {
    Invalid(String),
    Limit(String),
    Stack(String),
}

type Res<T> = Result<T, Fault>;

fn invalid<T>(detail: String) -> Res<T> {
    Err(Fault::Invalid(detail))
}

/// The expansion of one composition body: the Use's id and common, and the finished arguments.
struct Scope {
    use_id: String,
    root_id: String,
    use_visible: ValBool,
    use_opacity: ValOpacity,
    use_a11y: Option<ValString>,
    use_tooltip: Option<ValString>,
    use_hit_mode: HitMode,
    use_cursor: CursorIcon,
    use_states: Option<InteractionStyles>,
    use_translate: Option<TranslateVal>,
    use_z_order: Option<ValFiniteF64>,
    use_drag: Option<DragConfig>,
    use_selected: Option<ValBool>,
    use_style_class: Option<String>,
    args: HashMap<String, ArgValue>,
}

pub(super) struct Expander<'a> {
    port: &'a dyn StatePort,
    limits: &'a Limits,
    surface: String,
    provider: &'a str,
    commands: HashSet<&'a str>,
    pub diagnostics: Vec<Diagnostic>,
    pub reads: HashSet<Address>,
    nodes: usize,
    stack: Vec<CompositionRef>,
    current: Option<String>,
}

fn arm_name(value: &ArgValue) -> &'static str {
    match value {
        ArgValue::Text(_) => "Text",
        ArgValue::Number(_) => "Number",
        ArgValue::Bool(_) => "Bool",
        ArgValue::Bind(_) => "Bind",
        ArgValue::Collection(_) => "Collection",
        ArgValue::Command(_) => "Command",
        ArgValue::Slot(_) => "Slot",
        ArgValue::Color(_) => "Color",
        ArgValue::Dimension(_) => "Dimension",
        ArgValue::Opacity(_) => "Opacity",
    }
}

fn kind_name(kind: &ParamKind) -> &'static str {
    match kind {
        ParamKind::Text => "Text",
        ParamKind::Number => "Number",
        ParamKind::Bool => "Bool",
        ParamKind::Bind => "Bind",
        ParamKind::Collection => "Collection",
        ParamKind::Command => "Command",
        ParamKind::Slot => "Slot",
        ParamKind::Color => "Color",
        ParamKind::Dimension => "Dimension",
        ParamKind::Opacity => "Opacity",
    }
}

fn wrong_kind<T>(name: &ParamName, value: &ArgValue, position: &str) -> Res<T> {
    invalid(format!("param '{}' is a {} argument, used as {position}", name.name, arm_name(value)))
}

impl<'a> Expander<'a> {
    pub fn new(document: &'a SurfaceDocument, port: &'a dyn StatePort, limits: &'a Limits) -> Self {
        Self {
            port,
            limits,
            surface: document.record_key(),
            provider: &document.provider_id,
            commands: document.commands.iter().map(|declared| declared.id.as_str()).collect(),
            diagnostics: Vec::new(),
            reads: HashSet::new(),
            nodes: 0,
            stack: Vec::new(),
            current: None,
        }
    }

    pub fn diag(&mut self, code: Code, node: Option<String>, detail: impl Into<String>) {
        self.diagnostics.push(Diagnostic { code, surface: self.surface.clone(), node, detail: detail.into() });
    }

    fn unbound(&mut self, what: &str) {
        let node = self.current.clone();
        self.diag(Code::UnboundParam, node, format!("{what} outside a composition"));
    }

    /// The surface root: no scope, no Use above it.
    pub fn root(&mut self, root: &Node) -> Res<Node> {
        self.node(root, None, 1, false)
    }

    // ---- positions ----------------------------------------------------------------------

    fn id(&self, id: &str, scope: Option<&Scope>) -> String {
        match scope {
            None => id.to_string(),
            Some(scope) if id == scope.root_id => scope.use_id.clone(),
            Some(scope) => format!("{}/{id}", scope.use_id),
        }
    }

    fn fill(&self, provider: &Option<String>) -> Option<String> {
        Some(provider.clone().unwrap_or_else(|| self.provider.to_string()))
    }

    fn bind(&self, bind: &Bind) -> Bind {
        let source = match &bind.source {
            StateSource::Record(state) => StateSource::Record(StateRef {
                provider: self.fill(&state.provider),
                schema: state.schema.clone(),
                key: state.key.clone(),
            }),
            StateSource::Item => StateSource::Item,
        };
        Bind { source, member: bind.member.clone(), format: bind.format.clone(), transform: bind.transform.clone() }
    }

    fn arg_of<'s>(name: &ParamName, scope: &'s Scope) -> Res<&'s ArgValue> {
        match scope.args.get(&name.name) {
            Some(value) => Ok(value),
            None => invalid(format!("the body names param '{}', which the composition does not declare", name.name)),
        }
    }

    fn val_string(&mut self, source: &ValString, scope: Option<&Scope>) -> Res<ValString> {
        Ok(match (source, scope) {
            (ValString::Const(_), _) => source.clone(),
            (ValString::Bind(bind), _) => ValString::Bind(self.bind(bind)),
            (ValString::Param(name), None) => {
                self.unbound(&format!("param '{}'", name.name));
                source.clone()
            }
            (ValString::Param(name), Some(scope)) => match Self::arg_of(name, scope)? {
                ArgValue::Text(arg) => ValString::Const(ValStringConst { value: arg.value.clone() }),
                ArgValue::Bind(bind) => ValString::Bind(bind.clone()),
                other => return wrong_kind(name, other, "text"),
            },
        })
    }

    fn val_f64(&mut self, source: &ValFiniteF64, scope: Option<&Scope>) -> Res<ValFiniteF64> {
        Ok(match (source, scope) {
            (ValFiniteF64::Const(_), _) => source.clone(),
            (ValFiniteF64::Bind(bind), _) => ValFiniteF64::Bind(self.bind(bind)),
            (ValFiniteF64::Param(name), None) => {
                self.unbound(&format!("param '{}'", name.name));
                source.clone()
            }
            (ValFiniteF64::Param(name), Some(scope)) => match Self::arg_of(name, scope)? {
                ArgValue::Number(arg) => ValFiniteF64::Const(ValFiniteF64Const { value: arg.value }),
                ArgValue::Bind(bind) => ValFiniteF64::Bind(bind.clone()),
                other => return wrong_kind(name, other, "a number"),
            },
        })
    }

    fn val_bool(&mut self, source: &ValBool, scope: Option<&Scope>) -> Res<ValBool> {
        Ok(match (source, scope) {
            (ValBool::Const(_), _) => source.clone(),
            (ValBool::Bind(bind), _) => ValBool::Bind(self.bind(bind)),
            (ValBool::Param(name), None) => {
                self.unbound(&format!("param '{}'", name.name));
                source.clone()
            }
            (ValBool::Param(name), Some(scope)) => match Self::arg_of(name, scope)? {
                ArgValue::Bool(arg) => ValBool::Const(ValBoolConst { value: arg.value }),
                ArgValue::Bind(bind) => ValBool::Bind(bind.clone()),
                other => return wrong_kind(name, other, "a bool"),
            },
        })
    }

    fn val_opacity(&mut self, source: &ValOpacity, scope: Option<&Scope>) -> Res<ValOpacity> {
        Ok(match (source, scope) {
            (ValOpacity::Const(_), _) => source.clone(),
            (ValOpacity::Bind(bind), _) => ValOpacity::Bind(self.bind(bind)),
            (ValOpacity::Param(name), None) => {
                self.unbound(&format!("param '{}'", name.name));
                source.clone()
            }
            (ValOpacity::Param(name), Some(scope)) => match Self::arg_of(name, scope)? {
                ArgValue::Opacity(arg) => ValOpacity::Const(ValOpacityConst { value: arg.value }),
                ArgValue::Bind(bind) => ValOpacity::Bind(bind.clone()),
                other => return wrong_kind(name, other, "an opacity"),
            },
        })
    }

    fn color_val(&mut self, source: &ColorVal, scope: Option<&Scope>) -> Res<ColorVal> {
        Ok(match (source, scope) {
            (ColorVal::Token(_) | ColorVal::Rgba(_), _) => source.clone(),
            (ColorVal::Bind(bind), _) => ColorVal::Bind(self.bind(bind)),
            (ColorVal::Param(name), None) => {
                self.unbound(&format!("param '{}'", name.name));
                source.clone()
            }
            (ColorVal::Param(name), Some(scope)) => match Self::arg_of(name, scope)? {
                ArgValue::Color(arg) => match &arg.value {
                    ColorRef::Token(t) => ColorVal::Token(t.clone()),
                    ColorRef::Rgba(r) => ColorVal::Rgba(*r),
                },
                ArgValue::Bind(bind) => ColorVal::Bind(bind.clone()),
                other => return wrong_kind(name, other, "a color"),
            },
        })
    }

    fn dimension(&mut self, dim: &DimensionVal, scope: Option<&Scope>) -> Res<DimensionVal> {
        Ok(match dim {
            DimensionVal::Px(p) => DimensionVal::Px(DimensionValPx { value: self.val_f64(&p.value, scope)? }),
            DimensionVal::Percent(p) => {
                DimensionVal::Percent(DimensionValPercent { value: self.val_f64(&p.value, scope)? })
            }
            DimensionVal::Fr(f) => DimensionVal::Fr(DimensionValFr { value: self.val_f64(&f.value, scope)? }),
            DimensionVal::Auto => DimensionVal::Auto,
            DimensionVal::Content => DimensionVal::Content,
        })
    }

    fn size2(&mut self, s: &Size2, scope: Option<&Scope>) -> Res<Size2> {
        Ok(Size2 { width: self.dimension(&s.width, scope)?, height: self.dimension(&s.height, scope)? })
    }

    fn edges(&mut self, e: &Edges, scope: Option<&Scope>) -> Res<Edges> {
        Ok(Edges {
            top: self.dimension(&e.top, scope)?,
            right: self.dimension(&e.right, scope)?,
            bottom: self.dimension(&e.bottom, scope)?,
            left: self.dimension(&e.left, scope)?,
        })
    }

    fn inset_val(&mut self, i: &InsetVal, scope: Option<&Scope>) -> Res<InsetVal> {
        Ok(InsetVal {
            top: i.top.as_ref().map(|d| self.dimension(d, scope)).transpose()?,
            right: i.right.as_ref().map(|d| self.dimension(d, scope)).transpose()?,
            bottom: i.bottom.as_ref().map(|d| self.dimension(d, scope)).transpose()?,
            left: i.left.as_ref().map(|d| self.dimension(d, scope)).transpose()?,
        })
    }

    fn box_style(&mut self, s: &BoxStyle, scope: Option<&Scope>) -> Res<BoxStyle> {
        Ok(BoxStyle {
            display: s.display,
            direction: s.direction,
            wrap: s.wrap,
            gap: self.size2(&s.gap, scope)?,
            padding: self.edges(&s.padding, scope)?,
            margin: self.edges(&s.margin, scope)?,
            size: self.size2(&s.size, scope)?,
            min_size: self.size2(&s.min_size, scope)?,
            max_size: self.size2(&s.max_size, scope)?,
            position: s.position,
            inset: self.inset_val(&s.inset, scope)?,
            overflow: s.overflow,
            align_items: s.align_items,
            align_self: s.align_self,
            align_content: s.align_content,
            justify_content: s.justify_content,
            grow: s.grow,
            shrink: s.shrink,
            basis: self.dimension(&s.basis, scope)?,
            grid_columns: s.grid_columns.iter().map(|d| self.dimension(d, scope)).collect::<Res<_>>()?,
            grid_rows: s.grid_rows.iter().map(|d| self.dimension(d, scope)).collect::<Res<_>>()?,
            grid_auto_flow: s.grid_auto_flow,
            grid_auto_rows: self.dimension(&s.grid_auto_rows, scope)?,
            grid_auto_fill_min: self.dimension(&s.grid_auto_fill_min, scope)?,
            grid_column_span: s.grid_column_span,
            grid_row_span: s.grid_row_span,
        })
    }

    fn fill_paint(&mut self, fill: &FillPaint, scope: Option<&Scope>) -> Res<FillPaint> {
        Ok(match fill {
            FillPaint::Solid(s) => FillPaint::Solid(SolidFill { color: self.color_val(&s.color, scope)? }),
            FillPaint::Gradient(g) => FillPaint::Gradient(Gradient {
                gradient_kind: g.gradient_kind,
                stops: g
                    .stops
                    .iter()
                    .map(|stop| {
                        Ok(GradientStop {
                            offset: stop.offset,
                            color: self.color_val(&stop.color, scope)?,
                        })
                    })
                    .collect::<Res<_>>()?,
            }),
        })
    }

    fn radii(&mut self, r: &CornerRadii, scope: Option<&Scope>) -> Res<CornerRadii> {
        Ok(CornerRadii {
            tl: self.val_f64(&r.tl, scope)?,
            tr: self.val_f64(&r.tr, scope)?,
            br: self.val_f64(&r.br, scope)?,
            bl: self.val_f64(&r.bl, scope)?,
        })
    }

    fn shadow(&mut self, s: &DropShadow, scope: Option<&Scope>) -> Res<DropShadow> {
        Ok(DropShadow {
            offset_x: self.val_f64(&s.offset_x, scope)?,
            offset_y: self.val_f64(&s.offset_y, scope)?,
            blur_px: self.val_f64(&s.blur_px, scope)?,
            color: self.color_val(&s.color, scope)?,
        })
    }

    fn paint(&mut self, p: &Paint, scope: Option<&Scope>) -> Res<Paint> {
        Ok(Paint {
            background: p.background.as_ref().map(|f| self.fill_paint(f, scope)).transpose()?,
            border: p
                .border
                .as_ref()
                .map(|b| {
                    Ok(Border {
                        fill: self.fill_paint(&b.fill, scope)?,
                        width: self.val_f64(&b.width, scope)?,
                    })
                })
                .transpose()?,
            radii: self.radii(&p.radii, scope)?,
            shadow: p.shadow.as_ref().map(|s| self.shadow(s, scope)).transpose()?,
        })
    }

    fn path_op(&mut self, op: &PathOp, scope: Option<&Scope>) -> Res<PathOp> {
        Ok(match op {
            PathOp::RoundedRect(rr) => PathOp::RoundedRect(PathRoundedRect {
                x: rr.x,
                y: rr.y,
                w: rr.w,
                h: rr.h,
                radii: self.radii(&rr.radii, scope)?,
                stroke_width: rr.stroke_width,
            }),
            PathOp::Arc(a) => PathOp::Arc(PathArc {
                cx: a.cx,
                cy: a.cy,
                radius: a.radius,
                start_rad: a.start_rad,
                end_rad: self.val_f64(&a.end_rad, scope)?,
                stroke_width: a.stroke_width.as_ref().map(|sw| self.val_f64(sw, scope)).transpose()?,
            }),
            other => other.clone(),
        })
    }

    /// Substitution only: the form an argument takes, before any position judges it.
    fn subst_collection(&mut self, source: &CollectionSource, scope: Option<&Scope>) -> Res<CollectionSource> {
        Ok(match (source, scope) {
            (CollectionSource::Records(records), _) => CollectionSource::Records(RecordsSource {
                provider: self.fill(&records.provider),
                schema: records.schema.clone(),
                key_prefix: records.key_prefix.clone(),
            }),
            (CollectionSource::Member(bind), _) => CollectionSource::Member(self.bind(bind)),
            (CollectionSource::Param(_), None) => source.clone(),
            (CollectionSource::Param(name), Some(scope)) => match Self::arg_of(name, scope)? {
                ArgValue::Collection(arg) => arg.source.clone(),
                other => return wrong_kind(name, other, "a collection"),
            },
        })
    }

    fn collection(&mut self, source: &CollectionSource, scope: Option<&Scope>) -> Res<CollectionSource> {
        let found = self.subst_collection(source, scope)?;
        if let CollectionSource::Param(name) = &found {
            self.unbound(&format!("param '{}'", name.name));
        }
        Ok(found)
    }

    fn subst_command(&mut self, command: &CommandRef, scope: Option<&Scope>) -> Res<CommandRef> {
        Ok(match (command, scope) {
            (_, None) => command.clone(),
            (CommandRef::Id(id), Some(_)) => {
                return invalid(format!(
                    "the body names command '{}'; a composition takes its commands as params",
                    id.id
                ));
            }
            (CommandRef::Param(name), Some(scope)) => match Self::arg_of(name, scope)? {
                ArgValue::Command(arg) => arg.command.clone(),
                other => return wrong_kind(name, other, "a command"),
            },
        })
    }

    /// A command at its final position: declared by the surface, and no Param.
    fn command(&mut self, command: &CommandRef, scope: Option<&Scope>) -> Res<CommandRef> {
        let found = self.subst_command(command, scope)?;
        match &found {
            CommandRef::Id(id) if !self.commands.contains(id.id.as_str()) => {
                let node = self.current.clone();
                self.diag(Code::UndeclaredCommand, node, format!("command '{}' is not declared", id.id));
            }
            CommandRef::Param(name) => self.unbound(&format!("param '{}'", name.name)),
            CommandRef::Id(_) => {}
        }
        Ok(found)
    }

    fn drag_config(&mut self, drag: &DragConfig, scope: Option<&Scope>) -> Res<DragConfig> {
        let payload = self.val_string(&drag.payload, scope)?;
        let on_drop = self.command(&drag.on_drop, scope)?;
        let on_drag_start = drag.on_drag_start.as_ref().map(|c| self.command(c, scope)).transpose()?;
        let on_cancel = drag.on_cancel.as_ref().map(|c| self.command(c, scope)).transpose()?;
        Ok(DragConfig {
            payload,
            hide_off_surface: drag.hide_off_surface,
            threshold_px: drag.threshold_px,
            on_drop,
            ghost_opacity: drag.ghost_opacity,
            on_drag_start,
            on_cancel,
        })
    }

    fn common(&mut self, common: &NodeCommon, scope: Option<&Scope>, root: bool) -> Res<NodeCommon> {
        let id = self.id(&common.id, scope);
        self.current = Some(id.clone());
        match scope {
            // A body root is the Use: its id, visibility, hit_mode, and label unless the body labels it.
            Some(scope) if root => {
                if common.visible != ValBool::Const(ValBoolConst { value: true }) {
                    return invalid("the body root's visible is not the literal true; visibility is the Use's".into());
                }
                if common.hit_mode != HitMode::Auto {
                    return invalid("the body root's hit_mode is not Auto; hit_mode is the Use's".into());
                }
                let a11y_label = match (&scope.use_a11y, &common.a11y_label) {
                    (Some(label), _) => Some(label.clone()),
                    (None, Some(label)) => Some(self.val_string(label, Some(scope))?),
                    (None, None) => None,
                };
                let tooltip = match (&scope.use_tooltip, &common.tooltip) {
                    (Some(tip), _) => Some(tip.clone()),
                    (None, Some(tip)) => Some(self.val_string(tip, Some(scope))?),
                    (None, None) => None,
                };
                let default_opacity = ValOpacity::Const(ValOpacityConst {
                    value: Opacity::try_new(1.0).expect("1.0"),
                });
                let opacity = if scope.use_opacity != default_opacity {
                    scope.use_opacity.clone()
                } else {
                    self.val_opacity(&common.opacity, Some(scope))?
                };
                let cursor = if scope.use_cursor != CursorIcon::Default {
                    scope.use_cursor
                } else {
                    common.cursor
                };
                let states = scope.use_states.clone().or_else(|| common.states.clone());
                let translate = match (&scope.use_translate, &common.translate) {
                    (Some(tr), _) => Some(tr.clone()),
                    (None, Some(tr)) => Some(TranslateVal {
                        x: self.val_f64(&tr.x, Some(scope))?,
                        y: self.val_f64(&tr.y, Some(scope))?,
                    }),
                    (None, None) => None,
                };
                let z_order = match (&scope.use_z_order, &common.z_order) {
                    (Some(z), _) => Some(z.clone()),
                    (None, Some(z)) => Some(self.val_f64(z, Some(scope))?),
                    (None, None) => None,
                };
                let drag = match (&scope.use_drag, &common.drag) {
                    (Some(d), _) => Some(d.clone()),
                    (None, Some(d)) => Some(self.drag_config(d, Some(scope))?),
                    (None, None) => None,
                };
                let selected = match (&scope.use_selected, &common.selected) {
                    (Some(sel), _) => Some(sel.clone()),
                    (None, Some(sel)) => Some(self.val_bool(sel, Some(scope))?),
                    (None, None) => None,
                };
                let style_class = scope.use_style_class.clone().or_else(|| common.style_class.clone());
                Ok(NodeCommon {
                    id,
                    visible: scope.use_visible.clone(),
                    opacity,
                    a11y_label,
                    tooltip,
                    hit_mode: scope.use_hit_mode,
                    cursor,
                    states,
                    translate,
                    z_order,
                    drag,
                    selected,
                    style_class,
                })
            }
            _ => {
                let visible = self.val_bool(&common.visible, scope)?;
                let opacity = self.val_opacity(&common.opacity, scope)?;
                let a11y_label = common.a11y_label.as_ref().map(|label| self.val_string(label, scope)).transpose()?;
                let tooltip = common.tooltip.as_ref().map(|tip| self.val_string(tip, scope)).transpose()?;
                let translate = common
                    .translate
                    .as_ref()
                    .map(|tr| {
                        Ok(TranslateVal {
                            x: self.val_f64(&tr.x, scope)?,
                            y: self.val_f64(&tr.y, scope)?,
                        })
                    })
                    .transpose()?;
                let z_order = common.z_order.as_ref().map(|z| self.val_f64(z, scope)).transpose()?;
                let drag = common.drag.as_ref().map(|d| self.drag_config(d, scope)).transpose()?;
                let selected = common.selected.as_ref().map(|sel| self.val_bool(sel, scope)).transpose()?;
                Ok(NodeCommon {
                    id,
                    visible,
                    opacity,
                    a11y_label,
                    tooltip,
                    hit_mode: common.hit_mode,
                    cursor: common.cursor,
                    states: common.states.clone(),
                    translate,
                    z_order,
                    drag,
                    selected,
                    style_class: common.style_class.clone(),
                })
            }
        }
    }

    // ---- nodes --------------------------------------------------------------------------

    fn count(&mut self, added: usize) -> Res<()> {
        self.nodes += added;
        if self.nodes > self.limits.max_nodes {
            return Err(Fault::Limit(format!("the expansion passed {} nodes", self.limits.max_nodes)));
        }
        Ok(())
    }

    /// A child list. In a composition body a Slot is replaced by the nodes passed for it.
    fn children(&mut self, list: &[Node], scope: Option<&Scope>, depth: usize) -> Res<Vec<Node>> {
        let mut out = Vec::with_capacity(list.len());
        for node in list {
            match (node, scope) {
                (Node::Slot(slot), Some(scope)) => match Self::arg_of(&slot.param, scope)? {
                    ArgValue::Slot(arg) => {
                        self.count(arg.nodes.iter().map(validate::size).sum())?;
                        out.extend(arg.nodes.iter().map(clone_deep));
                    }
                    other => return wrong_kind(&slot.param, other, "a slot"),
                },
                _ => out.push(self.node(node, scope, depth, false)?),
            }
        }
        Ok(out)
    }

    fn node(&mut self, node: &Node, scope: Option<&Scope>, depth: usize, root: bool) -> Res<Node> {
        super::grow(|| self.node_at(node, scope, depth, root))
    }

    fn node_at(&mut self, node: &Node, scope: Option<&Scope>, depth: usize, root: bool) -> Res<Node> {
        if depth > STACK_BOUND {
            return Err(Fault::Stack(format!("the input nests deeper than {STACK_BOUND} levels")));
        }
        self.count(1)?;
        // Each arm settles its own positions first and its child lists last: a diagnostic names the
        // node being expanded, and a child list moves `current` on.
        Ok(match node {
            Node::Slot(slot) => match scope {
                Some(_) => {
                    return invalid(format!(
                        "Slot '{}' is not in a child list of the body; a slot stands only in Box.children, \
                         Button.content or Overlay.children",
                        slot.param.name
                    ));
                }
                None => {
                    self.current = None;
                    self.unbound(&format!("Slot '{}'", slot.param.name));
                    node.clone()
                }
            },
            Node::Use(used) => self.expand_use(used, scope, depth, root)?,
            Node::Box(b) => {
                let common = self.common(&b.common, scope, root)?;
                let style = self.box_style(&b.style, scope)?;
                let paint = self.paint(&b.paint, scope)?;
                let on_pointer = b.on_pointer.as_ref().map(|c| self.command(c, scope)).transpose()?;
                let on_wheel = b.on_wheel.as_ref().map(|c| self.command(c, scope)).transpose()?;
                let children = self.children(&b.children, scope, depth + 1)?;
                let tooltip_node = b
                    .tooltip_node
                    .as_deref()
                    .map(|t| self.node(t, scope, depth + 1, false).map(std::boxed::Box::new))
                    .transpose()?;
                Node::Box(BoxNode {
                    common,
                    style,
                    paint,
                    role: b.role,
                    children,
                    on_pointer,
                    on_wheel,
                    tooltip_node,
                })
            }
            Node::Text(t) => {
                let common = self.common(&t.common, scope, root)?;
                let content = self.val_string(&t.content, scope)?;
                let spans = t
                    .spans
                    .as_ref()
                    .map(|spans| {
                        spans
                            .iter()
                            .map(|sp| {
                                Ok(TextSpan {
                                    text: self.val_string(&sp.text, scope)?,
                                    color: sp.color.as_ref().map(|c| self.color_val(c, scope)).transpose()?,
                                    ..sp.clone()
                                })
                            })
                            .collect::<Res<Vec<_>>>()
                    })
                    .transpose()?;
                Node::Text(TextNode { common, content, spans, ..t.clone() })
            }
            Node::Image(i) => {
                let common = self.common(&i.common, scope, root)?;
                let alt = self.val_string(&i.alt, scope)?;
                let tooltip_node = i
                    .tooltip_node
                    .as_deref()
                    .map(|t| self.node(t, scope, depth + 1, false).map(std::boxed::Box::new))
                    .transpose()?;
                Node::Image(ImageNode { common, alt, tooltip_node, ..i.clone() })
            }
            Node::Button(b) => {
                let common = self.common(&b.common, scope, root)?;
                let on_activate = self.command(&b.on_activate, scope)?;
                let enabled = self.val_bool(&b.enabled, scope)?;
                let active = b.active.as_ref().map(|a| self.val_bool(a, scope)).transpose()?;
                let content = self.children(&b.content, scope, depth + 1)?;
                let tooltip_node = b
                    .tooltip_node
                    .as_deref()
                    .map(|t| self.node(t, scope, depth + 1, false).map(std::boxed::Box::new))
                    .transpose()?;
                let arg = b.arg.as_ref().map(|a| self.val_string(a, scope)).transpose()?;
                Node::Button(ButtonNode { common, content, on_activate, enabled, active, tooltip_node, arg })
            }
            Node::Toggle(t) => {
                let common = self.common(&t.common, scope, root)?;
                let checked = self.val_bool(&t.checked, scope)?;
                let enabled = t.enabled.as_ref().map(|e| self.val_bool(e, scope)).transpose()?;
                let on_change = self.command(&t.on_change, scope)?;
                Node::Toggle(ToggleNode { common, checked, on_change, enabled })
            }
            Node::Slider(s) => {
                let common = self.common(&s.common, scope, root)?;
                let value = self.val_f64(&s.value, scope)?;
                let enabled = s.enabled.as_ref().map(|e| self.val_bool(e, scope)).transpose()?;
                let commit = self.command(&s.commit, scope)?;
                let on_scrub = s.on_scrub.as_ref().map(|c| self.command(c, scope)).transpose()?;
                Node::Slider(SliderNode { common, value, commit, on_scrub, enabled, ..s.clone() })
            }
            Node::TextInput(t) => {
                let common = self.common(&t.common, scope, root)?;
                let placeholder = self.val_string(&t.placeholder, scope)?;
                let initial = self.val_string(&t.initial, scope)?;
                let enabled = t.enabled.as_ref().map(|e| self.val_bool(e, scope)).transpose()?;
                let submit = self.command(&t.submit, scope)?;
                let on_change = t.on_change.as_ref().map(|c| self.command(c, scope)).transpose()?;
                Node::TextInput(TextInputNode { common, placeholder, initial, submit, on_change, enabled, ..t.clone() })
            }
            Node::Select(s) => {
                let common = self.common(&s.common, scope, root)?;
                let options = match &s.options {
                    OptionList::Literal(_) => s.options.clone(),
                    OptionList::Bound(bound) => OptionList::Bound(BoundOptions {
                        collection: self.collection(&bound.collection, scope)?,
                        value_member: bound.value_member.clone(),
                        label_member: bound.label_member.clone(),
                    }),
                };
                let value = self.bind(&s.value);
                let enabled = s.enabled.as_ref().map(|e| self.val_bool(e, scope)).transpose()?;
                let on_change = self.command(&s.on_change, scope)?;
                Node::Select(SelectNode { common, options, value, on_change, enabled })
            }
            Node::Repeat(r) => {
                let common = self.common(&r.common, scope, root)?;
                let collection = self.collection(&r.collection, scope)?;
                let template = std::boxed::Box::new(self.node(&r.template, scope, depth + 1, false)?);
                Node::Repeat(RepeatNode { common, collection, key_member: r.key_member.clone(), template })
            }
            Node::Overlay(o) => {
                let common = self.common(&o.common, scope, root)?;
                let anchor = match &o.anchor {
                    Anchor::Viewport => Anchor::Viewport,
                    Anchor::Node(anchor) => Anchor::Node(AnchorNode { node: self.id(&anchor.node, scope) }),
                };
                let dismiss = self.command(&o.dismiss, scope)?;
                let children = self.children(&o.children, scope, depth + 1)?;
                Node::Overlay(OverlayNode { common, anchor, modal: o.modal, dismiss, children })
            }
            Node::Plot(p) => {
                let common = self.common(&p.common, scope, root)?;
                let series = self.bind(&p.series);
                let width = p.width.as_ref().map(|d| self.dimension(d, scope)).transpose()?;
                let height = p.height.as_ref().map(|d| self.dimension(d, scope)).transpose()?;
                let on_pointer = p.on_pointer.as_ref().map(|c| self.command(c, scope)).transpose()?;
                let on_wheel = p.on_wheel.as_ref().map(|c| self.command(c, scope)).transpose()?;
                let stroke_paint = p.stroke_paint.as_ref().map(|f| self.fill_paint(f, scope)).transpose()?;
                let fill_paint = p.fill_paint.as_ref().map(|f| self.fill_paint(f, scope)).transpose()?;
                let stroke_width = p.stroke_width.as_ref().map(|w| self.val_f64(w, scope)).transpose()?;
                let glow = p.glow.as_ref().map(|s| self.shadow(s, scope)).transpose()?;
                let guide_color = p.guide_color.as_ref().map(|c| self.color_val(c, scope)).transpose()?;
                let extra_series = p
                    .extra_series
                    .as_ref()
                    .map(|list| {
                        list.iter()
                            .map(|es| {
                                Ok(PlotSeries {
                                    series: self.bind(&es.series),
                                    mark: es.mark,
                                    stroke_paint: es.stroke_paint.as_ref().map(|f| self.fill_paint(f, scope)).transpose()?,
                                    fill_paint: es.fill_paint.as_ref().map(|f| self.fill_paint(f, scope)).transpose()?,
                                    stroke_width: es.stroke_width.as_ref().map(|w| self.val_f64(w, scope)).transpose()?,
                                })
                            })
                            .collect::<Res<Vec<_>>>()
                    })
                    .transpose()?;
                Node::Plot(PlotNode {
                    common,
                    series,
                    mark: p.mark,
                    x_min: p.x_min,
                    x_max: p.x_max,
                    y_min: p.y_min,
                    y_max: p.y_max,
                    width,
                    height,
                    on_pointer,
                    on_wheel,
                    stroke_paint,
                    fill_paint,
                    stroke_width,
                    glow,
                    guide_color,
                    peak_marker: p.peak_marker,
                    extra_series,
                })
            }
            Node::Embed(e) => {
                let common = self.common(&e.common, scope, root)?;
                Node::Embed(EmbedNode { common, ..e.clone() })
            }
            Node::Path(p) => {
                let common = self.common(&p.common, scope, root)?;
                let ops = p.ops.iter().map(|op| self.path_op(op, scope)).collect::<Res<_>>()?;
                let cache_key = if p.cache_key.is_some() && path_ops_has_param(&p.ops) {
                    self.diag(Code::StyleValueInvalid, Some(common.id.clone()), "cache_key");
                    None
                } else {
                    p.cache_key
                };
                let fill = p.fill.as_ref().map(|f| self.fill_paint(f, scope)).transpose()?;
                let stroke_paint = p.stroke_paint.as_ref().map(|f| self.fill_paint(f, scope)).transpose()?;
                let shadow = p.shadow.as_ref().map(|s| self.shadow(s, scope)).transpose()?;
                let on_pointer = p.on_pointer.as_ref().map(|c| self.command(c, scope)).transpose()?;
                let on_wheel = p.on_wheel.as_ref().map(|c| self.command(c, scope)).transpose()?;
                let tooltip_node = p
                    .tooltip_node
                    .as_deref()
                    .map(|t| self.node(t, scope, depth + 1, false).map(std::boxed::Box::new))
                    .transpose()?;
                Node::Path(PathNode {
                    common,
                    width: p.width,
                    height: p.height,
                    ops,
                    cache_key,
                    fill,
                    stroke: p.stroke,
                    stroke_paint,
                    shadow,
                    on_pointer,
                    on_wheel,
                    tooltip_node,
                })
            }
        })
    }

    // ---- compositions -------------------------------------------------------------------

    fn load(&mut self, reference: &CompositionRef) -> Result<CompositionDocument, (Code, String)> {
        let name = format!("{}.{}.v{}", reference.publisher, reference.name.as_str(), reference.version.get());
        if reference.publisher == thing_std::PUBLISHER {
            return thing_std::lookup(reference.name.as_str(), reference.version)
                .ok_or((Code::UnresolvedUse, format!("no compiled-in composition {name}")));
        }
        let address = Address {
            provider: reference.publisher.clone(),
            schema: CompositionDocument::SCHEMA_NAME.into(),
            key: reference.record_key(),
        };
        self.reads.insert(address.clone());
        match self.port.read(&address) {
            Lookup::Present(entry) => match entry.record {
                Record::Composition(composition) => Ok(composition),
                _ => Err((Code::CompositionInvalid, format!("the record at {name} is not a composition"))),
            },
            Lookup::Absent => Err((Code::UnresolvedUse, format!("no composition published at {name}"))),
            Lookup::Refused(refusal) => Err((Code::DecodeRefused, format!("{name}: {}", refusal.detail))),
        }
    }

    /// The first thing wrong with the composition against its Use, if anything.
    fn misfit(reference: &CompositionRef, composition: &CompositionDocument, args: &[Arg]) -> Option<String> {
        if composition.publisher != reference.publisher
            || composition.name != reference.name
            || composition.version != reference.version
        {
            return Some("the composition record's publisher, name or version differs from the Use's reference".into());
        }
        let mut declared: HashMap<&str, &ParamKind> = HashMap::new();
        for param in &composition.params {
            if declared.insert(&param.name, &param.kind).is_some() {
                return Some(format!("the composition declares param '{}' twice", param.name));
            }
        }
        let mut given: HashSet<&str> = HashSet::new();
        for arg in args {
            if !given.insert(&arg.name) {
                return Some(format!("argument '{}' is given twice", arg.name));
            }
            match declared.get(arg.name.as_str()) {
                None => return Some(format!("argument '{}' names no param of the composition", arg.name)),
                Some(kind) if kind_name(kind) != arm_name(&arg.value) => {
                    return Some(format!(
                        "argument '{}' is a {} but the param is a {}",
                        arg.name,
                        arm_name(&arg.value),
                        kind_name(kind)
                    ));
                }
                Some(_) => {}
            }
        }
        composition
            .params
            .iter()
            .find(|param| !given.contains(param.name.as_str()))
            .map(|param| format!("param '{}' has no argument", param.name))
    }

    /// An argument in the caller's scope: the form the body will place.
    fn arg(&mut self, value: &ArgValue, scope: Option<&Scope>, depth: usize) -> Res<ArgValue> {
        Ok(match value {
            ArgValue::Text(_) | ArgValue::Number(_) | ArgValue::Bool(_) | ArgValue::Color(_) | ArgValue::Opacity(_) => {
                value.clone()
            }
            ArgValue::Dimension(arg) => {
                ArgValue::Dimension(DimensionArg { value: self.dimension(&arg.value, scope)? })
            }
            ArgValue::Bind(bind) => ArgValue::Bind(self.bind(bind)),
            ArgValue::Collection(arg) => {
                ArgValue::Collection(CollectionArg { source: self.subst_collection(&arg.source, scope)? })
            }
            ArgValue::Command(arg) => ArgValue::Command(CommandArg { command: self.subst_command(&arg.command, scope)? }),
            ArgValue::Slot(arg) => ArgValue::Slot(SlotArg { nodes: self.children(&arg.nodes, scope, depth + 1)? }),
        })
    }

    fn expand_use(&mut self, used: &UseNode, scope: Option<&Scope>, depth: usize, root: bool) -> Res<Node> {
        let common = self.common(&used.common, scope, root)?;
        let here = common.id.clone();
        let reference = &used.composition;
        let placeholder = |common: NodeCommon| Node::Use(UseNode { common, composition: reference.clone(), args: vec![] });

        let repeats = self.stack.contains(reference);
        if repeats || self.stack.len() >= self.limits.max_use_depth {
            let why = if repeats { "uses itself" } else { "is nested too deep" };
            self.diag(Code::CompositionCycle, Some(here), format!("the composition {why}"));
            return Ok(placeholder(common));
        }
        let composition = match self.load(reference) {
            Ok(composition) => composition,
            Err((code, detail)) => {
                self.diag(code, Some(here), detail);
                return Ok(placeholder(common));
            }
        };
        if let Some(detail) = Self::misfit(reference, &composition, &used.args) {
            self.diag(Code::CompositionInvalid, Some(here), detail);
            return Ok(placeholder(common));
        }

        let mark = self.diagnostics.len();
        let mut args = HashMap::new();
        for arg in &used.args {
            args.insert(arg.name.clone(), self.arg(&arg.value, scope, depth)?);
        }
        let inner = Scope {
            use_id: here.clone(),
            root_id: body_id(&composition.body),
            use_visible: common.visible.clone(),
            use_opacity: common.opacity.clone(),
            use_a11y: common.a11y_label.clone(),
            use_tooltip: common.tooltip.clone(),
            use_hit_mode: common.hit_mode,
            use_cursor: common.cursor,
            use_states: common.states.clone(),
            use_translate: common.translate.clone(),
            use_z_order: common.z_order.clone(),
            use_drag: common.drag.clone(),
            use_selected: common.selected.clone(),
            use_style_class: common.style_class.clone(),
            args,
        };
        self.stack.push(reference.clone());
        let expanded = self.node(&composition.body, Some(&inner), depth, true);
        self.stack.pop();
        drop_scope_iteratively(inner);
        match expanded {
            Ok(node) => Ok(node),
            Err(Fault::Invalid(detail)) => {
                self.diagnostics.truncate(mark);
                self.diag(Code::CompositionInvalid, Some(here), detail);
                Ok(placeholder(common))
            }
            Err(limit) => Err(limit),
        }
    }
}

fn drop_scope_iteratively(mut scope: Scope) {
    let mut work = Vec::new();
    for (_, val) in scope.args.drain() {
        if let ArgValue::Slot(slot) = val {
            work.extend(slot.nodes);
        }
    }
    drop_nodes_iteratively(work);
}

/// Drops a potentially deep `Node` tree iteratively so debug builds do not blow the thread stack
/// inside `Drop::drop_in_place` on chains up to `STACK_BOUND`.
pub(super) fn drop_nodes_iteratively(mut work: Vec<Node>) {
    while let Some(node) = work.pop() {
        match node {
            Node::Box(mut b) => {
                work.append(&mut b.children);
                if let Some(tip) = b.tooltip_node.take() {
                    work.push(*tip);
                }
            }
            Node::Button(mut b) => {
                work.append(&mut b.content);
                if let Some(tip) = b.tooltip_node.take() {
                    work.push(*tip);
                }
            }
            Node::Overlay(mut o) => work.append(&mut o.children),
            Node::Repeat(r) => work.push(*r.template),
            Node::Image(mut i) => {
                if let Some(tip) = i.tooltip_node.take() {
                    work.push(*tip);
                }
            }
            Node::Path(mut p) => {
                if let Some(tip) = p.tooltip_node.take() {
                    work.push(*tip);
                }
            }
            Node::Use(mut u) => {
                for arg in u.args.drain(..) {
                    if let ArgValue::Slot(slot) = *arg.value {
                        work.extend(slot.nodes);
                    }
                }
            }
            _ => {}
        }
    }
}

/// The id of a body root. A Slot has none, and the body fails on it before an id is read.
/// A copy of an expanded subtree that grows its own stack. The derived `Clone` of `Node` costs about
/// 12 KiB of debug stack per level, so a spliced slot argument up to `STACK_BOUND` levels deep would
/// overflow it; each container here recurses through `grow`. An expanded subtree holds no Slot and no
/// Use with arguments, so the four containers are the only nodes that hold nodes.
fn clone_deep(node: &Node) -> Node {
    super::grow(|| match node {
        Node::Box(b) => Node::Box(BoxNode {
            common: b.common.clone(),
            style: b.style.clone(),
            paint: b.paint.clone(),
            role: b.role.clone(),
            children: b.children.iter().map(clone_deep).collect(),
            on_pointer: b.on_pointer.clone(),
            on_wheel: b.on_wheel.clone(),
            tooltip_node: b.tooltip_node.as_deref().map(|t| std::boxed::Box::new(clone_deep(t))),
        }),
        Node::Button(b) => Node::Button(ButtonNode {
            common: b.common.clone(),
            content: b.content.iter().map(clone_deep).collect(),
            on_activate: b.on_activate.clone(),
            enabled: b.enabled.clone(),
            active: b.active.clone(),
            tooltip_node: b.tooltip_node.as_deref().map(|t| std::boxed::Box::new(clone_deep(t))),
            arg: b.arg.clone(),
        }),
        Node::Image(i) => Node::Image(ImageNode {
            common: i.common.clone(),
            catalog: i.catalog.clone(),
            asset: i.asset.clone(),
            fit: i.fit,
            alt: i.alt.clone(),
            tooltip_node: i.tooltip_node.as_deref().map(|t| std::boxed::Box::new(clone_deep(t))),
        }),
        Node::Path(p) => Node::Path(PathNode {
            common: p.common.clone(),
            width: p.width,
            height: p.height,
            ops: p.ops.clone(),
            cache_key: p.cache_key,
            fill: p.fill.clone(),
            stroke: p.stroke,
            stroke_paint: p.stroke_paint.clone(),
            shadow: p.shadow.clone(),
            on_pointer: p.on_pointer.clone(),
            on_wheel: p.on_wheel.clone(),
            tooltip_node: p.tooltip_node.as_deref().map(|t| std::boxed::Box::new(clone_deep(t))),
        }),
        Node::Overlay(o) => Node::Overlay(OverlayNode {
            common: o.common.clone(),
            anchor: o.anchor.clone(),
            modal: o.modal,
            dismiss: o.dismiss.clone(),
            children: o.children.iter().map(clone_deep).collect(),
        }),
        Node::Repeat(r) => Node::Repeat(RepeatNode {
            common: r.common.clone(),
            collection: r.collection.clone(),
            key_member: r.key_member.clone(),
            template: std::boxed::Box::new(clone_deep(&r.template)),
        }),
        other => other.clone(),
    })
}

fn path_ops_has_param(ops: &[PathOp]) -> bool {
    let is_param = |v: &ValFiniteF64| matches!(v, ValFiniteF64::Param(_));
    ops.iter().any(|op| match op {
        PathOp::RoundedRect(rr) => {
            is_param(&rr.radii.tl) || is_param(&rr.radii.tr) || is_param(&rr.radii.br) || is_param(&rr.radii.bl)
        }
        PathOp::Arc(a) => is_param(&a.end_rad) || a.stroke_width.as_ref().is_some_and(is_param),
        _ => false,
    })
}

fn body_id(node: &Node) -> String {
    match node {
        Node::Box(n) => n.common.id.clone(),
        Node::Text(n) => n.common.id.clone(),
        Node::Image(n) => n.common.id.clone(),
        Node::Button(n) => n.common.id.clone(),
        Node::Toggle(n) => n.common.id.clone(),
        Node::Slider(n) => n.common.id.clone(),
        Node::TextInput(n) => n.common.id.clone(),
        Node::Select(n) => n.common.id.clone(),
        Node::Repeat(n) => n.common.id.clone(),
        Node::Overlay(n) => n.common.id.clone(),
        Node::Plot(n) => n.common.id.clone(),
        Node::Embed(n) => n.common.id.clone(),
        Node::Use(n) => n.common.id.clone(),
        Node::Path(n) => n.common.id.clone(),
        Node::Slot(_) => String::new(),
    }
}
