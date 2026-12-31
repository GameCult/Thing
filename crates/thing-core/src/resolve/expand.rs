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
    use_id: NodeId,
    root_id: NodeId,
    use_visible: BoolSource,
    use_a11y: Option<TextSource>,
    use_hit_mode: HitMode,
    args: HashMap<String, ArgValue>,
}

pub(super) struct Expander<'a> {
    port: &'a dyn StatePort,
    limits: &'a Limits,
    surface: String,
    provider: &'a ProviderId,
    commands: HashSet<&'a CommandId>,
    pub diagnostics: Vec<Diagnostic>,
    pub reads: HashSet<Address>,
    nodes: usize,
    stack: Vec<CompositionRef>,
    current: Option<NodeId>,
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
            commands: document.commands.iter().map(|declared| &declared.id).collect(),
            diagnostics: Vec::new(),
            reads: HashSet::new(),
            nodes: 0,
            stack: Vec::new(),
            current: None,
        }
    }

    pub fn diag(&mut self, code: Code, node: Option<NodeId>, detail: impl Into<String>) {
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

    fn id(&self, id: &NodeId, scope: Option<&Scope>) -> NodeId {
        match scope {
            None => id.clone(),
            Some(scope) if *id == scope.root_id => scope.use_id.clone(),
            Some(scope) => NodeId::new(format!("{}/{}", scope.use_id.as_str(), id.as_str())),
        }
    }

    fn fill(&self, provider: &Option<ProviderId>) -> Option<ProviderId> {
        Some(provider.clone().unwrap_or_else(|| self.provider.clone()))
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
        Bind { source, member: bind.member.clone(), format: bind.format.clone() }
    }

    fn arg_of<'s>(name: &ParamName, scope: &'s Scope) -> Res<&'s ArgValue> {
        match scope.args.get(&name.name) {
            Some(value) => Ok(value),
            None => invalid(format!("the body names param '{}', which the composition does not declare", name.name)),
        }
    }

    fn text(&mut self, source: &TextSource, scope: Option<&Scope>) -> Res<TextSource> {
        Ok(match (source, scope) {
            (TextSource::Literal(_), _) => source.clone(),
            (TextSource::Bound(bind), _) => TextSource::Bound(self.bind(bind)),
            (TextSource::Param(name), None) => {
                self.unbound(&format!("param '{}'", name.name));
                source.clone()
            }
            (TextSource::Param(name), Some(scope)) => match Self::arg_of(name, scope)? {
                ArgValue::Text(arg) => TextSource::Literal(TextLiteral { value: arg.value.clone() }),
                ArgValue::Bind(bind) => TextSource::Bound(bind.clone()),
                other => return wrong_kind(name, other, "text"),
            },
        })
    }

    fn number(&mut self, source: &NumberSource, scope: Option<&Scope>) -> Res<NumberSource> {
        Ok(match (source, scope) {
            (NumberSource::Literal(_), _) => source.clone(),
            (NumberSource::Bound(bind), _) => NumberSource::Bound(self.bind(bind)),
            (NumberSource::Param(name), None) => {
                self.unbound(&format!("param '{}'", name.name));
                source.clone()
            }
            (NumberSource::Param(name), Some(scope)) => match Self::arg_of(name, scope)? {
                ArgValue::Number(arg) => NumberSource::Literal(NumberLiteral { value: arg.value }),
                ArgValue::Bind(bind) => NumberSource::Bound(bind.clone()),
                other => return wrong_kind(name, other, "a number"),
            },
        })
    }

    fn boolean(&mut self, source: &BoolSource, scope: Option<&Scope>) -> Res<BoolSource> {
        Ok(match (source, scope) {
            (BoolSource::Literal(_), _) => source.clone(),
            (BoolSource::Bound(bind), _) => BoolSource::Bound(self.bind(bind)),
            (BoolSource::Param(name), None) => {
                self.unbound(&format!("param '{}'", name.name));
                source.clone()
            }
            (BoolSource::Param(name), Some(scope)) => match Self::arg_of(name, scope)? {
                ArgValue::Bool(arg) => BoolSource::Literal(BoolLiteral { value: arg.value }),
                ArgValue::Bind(bind) => BoolSource::Bound(bind.clone()),
                other => return wrong_kind(name, other, "a bool"),
            },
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
                    id.id.as_str()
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
            CommandRef::Id(id) if !self.commands.contains(&id.id) => {
                let node = self.current.clone();
                self.diag(Code::UndeclaredCommand, node, format!("command '{}' is not declared", id.id.as_str()));
            }
            CommandRef::Param(name) => self.unbound(&format!("param '{}'", name.name)),
            CommandRef::Id(_) => {}
        }
        Ok(found)
    }

    fn common(&mut self, common: &NodeCommon, scope: Option<&Scope>, root: bool) -> Res<NodeCommon> {
        let id = self.id(&common.id, scope);
        self.current = Some(id.clone());
        match scope {
            // A body root is the Use: its id, visibility, hit_mode, and label unless the body labels it.
            Some(scope) if root => {
                if common.visible != BoolSource::Literal(BoolLiteral { value: true }) {
                    return invalid("the body root's visible is not the literal true; visibility is the Use's".into());
                }
                if common.hit_mode != HitMode::Auto {
                    return invalid("the body root's hit_mode is not Auto; hit_mode is the Use's".into());
                }
                let a11y_label = match (&scope.use_a11y, &common.a11y_label) {
                    (Some(label), _) => Some(label.clone()),
                    (None, Some(label)) => Some(self.text(label, Some(scope))?),
                    (None, None) => None,
                };
                Ok(NodeCommon { id, visible: scope.use_visible.clone(), a11y_label, hit_mode: scope.use_hit_mode })
            }
            _ => {
                let visible = self.boolean(&common.visible, scope)?;
                let a11y_label = common.a11y_label.as_ref().map(|label| self.text(label, scope)).transpose()?;
                Ok(NodeCommon { id, visible, a11y_label, hit_mode: common.hit_mode })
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
                let on_pointer = b.on_pointer.as_ref().map(|c| self.command(c, scope)).transpose()?;
                let on_wheel = b.on_wheel.as_ref().map(|c| self.command(c, scope)).transpose()?;
                let children = self.children(&b.children, scope, depth + 1)?;
                Node::Box(BoxNode {
                    common,
                    style: b.style.clone(),
                    paint: b.paint.clone(),
                    role: b.role.clone(),
                    children,
                    on_pointer,
                    on_wheel,
                })
            }
            Node::Text(t) => {
                let common = self.common(&t.common, scope, root)?;
                let content = self.text(&t.content, scope)?;
                Node::Text(TextNode { common, content, ..t.clone() })
            }
            Node::Image(i) => {
                let common = self.common(&i.common, scope, root)?;
                let alt = self.text(&i.alt, scope)?;
                Node::Image(ImageNode { common, alt, ..i.clone() })
            }
            Node::Button(b) => {
                let common = self.common(&b.common, scope, root)?;
                let on_activate = self.command(&b.on_activate, scope)?;
                let enabled = self.boolean(&b.enabled, scope)?;
                let active = b.active.as_ref().map(|a| self.boolean(a, scope)).transpose()?;
                let content = self.children(&b.content, scope, depth + 1)?;
                Node::Button(ButtonNode { common, content, on_activate, enabled, active })
            }
            Node::Toggle(t) => {
                let common = self.common(&t.common, scope, root)?;
                let checked = self.boolean(&t.checked, scope)?;
                let on_change = self.command(&t.on_change, scope)?;
                Node::Toggle(ToggleNode { common, checked, on_change })
            }
            Node::Slider(s) => {
                let common = self.common(&s.common, scope, root)?;
                let value = self.number(&s.value, scope)?;
                let commit = self.command(&s.commit, scope)?;
                Node::Slider(SliderNode { common, value, commit, ..s.clone() })
            }
            Node::TextInput(t) => {
                let common = self.common(&t.common, scope, root)?;
                let placeholder = self.text(&t.placeholder, scope)?;
                let initial = self.text(&t.initial, scope)?;
                let submit = self.command(&t.submit, scope)?;
                Node::TextInput(TextInputNode { common, placeholder, initial, submit, ..t.clone() })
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
                let on_change = self.command(&s.on_change, scope)?;
                Node::Select(SelectNode { common, options, value, on_change })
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
                let on_pointer = p.on_pointer.as_ref().map(|c| self.command(c, scope)).transpose()?;
                let on_wheel = p.on_wheel.as_ref().map(|c| self.command(c, scope)).transpose()?;
                Node::Plot(PlotNode {
                    common,
                    series,
                    mark: p.mark.clone(),
                    x_min: p.x_min,
                    x_max: p.x_max,
                    y_min: p.y_min,
                    y_max: p.y_max,
                    width: p.width.clone(),
                    height: p.height.clone(),
                    on_pointer,
                    on_wheel,
                })
            }
            Node::Embed(e) => {
                let common = self.common(&e.common, scope, root)?;
                Node::Embed(EmbedNode { common, ..e.clone() })
            }
            Node::Path(p) => {
                let common = self.common(&p.common, scope, root)?;
                let on_pointer = p.on_pointer.as_ref().map(|c| self.command(c, scope)).transpose()?;
                let on_wheel = p.on_wheel.as_ref().map(|c| self.command(c, scope)).transpose()?;
                Node::Path(PathNode {
                    common,
                    width: p.width,
                    height: p.height,
                    ops: p.ops.clone(),
                    cache_key: p.cache_key,
                    fill: p.fill.clone(),
                    stroke: p.stroke.clone(),
                    shadow: p.shadow.clone(),
                    on_pointer,
                    on_wheel,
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
            provider: ProviderId::new(reference.publisher.clone()),
            schema: SchemaId::new(CompositionDocument::SCHEMA_NAME),
            key: RecordKey::new(reference.record_key()),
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
            ArgValue::Text(_) | ArgValue::Number(_) | ArgValue::Bool(_) => value.clone(),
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
            use_a11y: common.a11y_label.clone(),
            use_hit_mode: common.hit_mode,
            args,
        };
        self.stack.push(reference.clone());
        let expanded = self.node(&composition.body, Some(&inner), depth, true);
        self.stack.pop();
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
        }),
        Node::Button(b) => Node::Button(ButtonNode {
            common: b.common.clone(),
            content: b.content.iter().map(clone_deep).collect(),
            on_activate: b.on_activate.clone(),
            enabled: b.enabled.clone(),
            active: b.active.clone(),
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

fn body_id(node: &Node) -> NodeId {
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
        Node::Slot(_) => NodeId::new(""),
    }
}
