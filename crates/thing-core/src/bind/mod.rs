//! Bind: a `ResolvedTree` and provider state become a `BoundTree`, the value of every source
//! site of every node, the instances of every Repeat and the typed faults between. The Binder is
//! handed trees and the changes the frame owner drained; it never drains, never decodes and keeps
//! no state value beside the port: a changed address is read again. The state interests it holds
//! are exactly the ones the bound trees read, held through the shared `Ledger`.
//!
//! A bound tree is a side table over the resolved document, not a second node tree.

mod format;
mod repeat;
mod scope;
mod walk;

pub use scope::Located;
pub(crate) use walk::{Want, common, tooltip_node};

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};

use thing_contract::{
    AssetEntry, Bind, ColorVal, Opacity, Rgba, SelectOption, TranslateVal, ValFiniteF64,
    ValOpacity, ValueTransform,
};

use crate::diagnostic::{Code, Diagnostic};
use crate::port::{Address, Change, Interest, Ledger, StatePort};
use crate::resolve::{Limits, ResolvedTree};
use walk::{SiteFlags, Unit, Walker};

/// Every source site a node can carry. Closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Field {
    Visible,
    Opacity,
    A11yLabel,
    Tooltip,
    Content,
    SpanText(usize),
    Alt,
    Enabled,
    Active,
    ButtonArg,
    Checked,
    Value,
    Placeholder,
    Initial,
    Selected,
    NodeSelected,
    Options,
    Series,
    Asset,
    TranslateX,
    TranslateY,
    ZOrder,
    DragPayload,
}

impl Field {
    pub fn name(self) -> &'static str {
        match self {
            Field::Visible => "visible",
            Field::Opacity => "opacity",
            Field::A11yLabel => "a11y_label",
            Field::Tooltip => "tooltip",
            Field::Content => "content",
            Field::SpanText(_) => "spans.text",
            Field::Alt => "alt",
            Field::Enabled => "enabled",
            Field::Active => "active",
            Field::ButtonArg => "arg",
            Field::Checked => "checked",
            Field::Value => "value",
            Field::Placeholder => "placeholder",
            Field::Initial => "initial",
            Field::Selected => "selected",
            Field::NodeSelected => "selected",
            Field::Options => "options",
            Field::Series => "series",
            Field::Asset => "asset",
            Field::TranslateX => "translate.x",
            Field::TranslateY => "translate.y",
            Field::ZOrder => "z_order",
            Field::DragPayload => "drag.payload",
        }
    }

    pub(crate) fn needs_layout(self) -> bool {
        matches!(
            self,
            Field::Visible
                | Field::Content
                | Field::SpanText(_)
                | Field::Placeholder
                | Field::Initial
                | Field::Selected
                | Field::Asset
        )
    }
}

/// Text shown for a single `TextSpan`: `Bound::Error` renders inline replacement character
/// (painted in `thing.error` color by `render`), while `Bound::Absent` / unbound omits text
/// without poisoning sibling spans.
pub(crate) fn span_text(bound: Option<&Bound>) -> &str {
    match bound {
        Some(Bound::Text(s)) => s.as_str(),
        Some(Bound::Error(_)) => "\u{FFFD}",
        _ => "",
    }
}

/// Why a site or a Repeat has no value. `detail` names the fault and never carries a state value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindError {
    pub code: Code,
    pub detail: String,
}

/// What one site shows. A value is never coerced into another site type.
#[derive(Clone, Debug, PartialEq)]
pub enum Bound {
    Text(String),
    Number(f64),
    Bool(bool),
    Color(Rgba),
    Series(Vec<f64>),
    Options(Vec<SelectOption>),
    /// The catalog entry an Image names.
    Asset(AssetEntry),
    /// The record or the member is not there (or is nil).
    Absent,
    Error(BindError),
}

/// Outcome of reading a reactive `Val*` slot on a node: either a concrete value (`Value`) or
/// `Missing` (unbound/absent/bind-error — falls back to initial without double-reporting `StyleValueInvalid`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ResolvedVal<T> {
    Value(T),
    Missing,
}

/// One instance of a Repeat's template: its key, and the template with derived ids, whose sites
/// are in the same table. A refused item's key is `!` and its record key.
///
/// The one id scheme is `scope_prefix`: an id inside an instance is its prefix followed by the
/// template's id, so a node in nested instances is the inner prefix, then the outer, then its declared id.
#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    pub key: String,
    /// What `Instance::scope_prefix` derived for this instance: each of the template's ids is this followed by the template id.
    pub prefix: String,
    pub root: thing_contract::Node,
}

/// Per-`TextNode` typography overrides converted once from wire fields in `bind::walk`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextOverrides {
    pub axes: Vec<crate::layout::FontAxis>,
    pub features: Vec<crate::layout::FontFeature>,
    pub palette: Option<u32>,
    pub had_invalid: bool,
}

#[inline]
fn canon_f64_bits(v: f64) -> u64 {
    if v == 0.0 { 0.0f64.to_bits() } else { v.to_bits() }
}

fn eq_transform(a: &ValueTransform, b: &ValueTransform) -> bool {
    match (a, b) {
        (ValueTransform::LinearMap(x), ValueTransform::LinearMap(y)) => {
            canon_f64_bits(x.in_min.get()) == canon_f64_bits(y.in_min.get())
                && canon_f64_bits(x.in_max.get()) == canon_f64_bits(y.in_max.get())
                && canon_f64_bits(x.out_min.get()) == canon_f64_bits(y.out_min.get())
                && canon_f64_bits(x.out_max.get()) == canon_f64_bits(y.out_max.get())
                && x.clamp == y.clamp
        }
        (ValueTransform::ThresholdColor(x), ValueTransform::ThresholdColor(y)) => {
            x.default_color == y.default_color
                && x.stops.len() == y.stops.len()
                && x.stops.iter().zip(y.stops.iter()).all(|(sx, sy)| {
                    canon_f64_bits(sx.min.get()) == canon_f64_bits(sy.min.get())
                        && sx.color == sy.color
                })
        }
        (ValueTransform::CompareBool(x), ValueTransform::CompareBool(y)) => {
            x.op == y.op && canon_f64_bits(x.value.get()) == canon_f64_bits(y.value.get())
        }
        (ValueTransform::StringEq(x), ValueTransform::StringEq(y)) => x == y,
        _ => false,
    }
}

fn hash_transform<H: Hasher>(t: &ValueTransform, state: &mut H) {
    std::mem::discriminant(t).hash(state);
    match t {
        ValueTransform::LinearMap(x) => {
            canon_f64_bits(x.in_min.get()).hash(state);
            canon_f64_bits(x.in_max.get()).hash(state);
            canon_f64_bits(x.out_min.get()).hash(state);
            canon_f64_bits(x.out_max.get()).hash(state);
            x.clamp.hash(state);
        }
        ValueTransform::ThresholdColor(x) => {
            x.default_color.hash(state);
            x.stops.len().hash(state);
            for stop in &x.stops {
                canon_f64_bits(stop.min.get()).hash(state);
                stop.color.hash(state);
            }
        }
        ValueTransform::CompareBool(x) => {
            x.op.hash(state);
            canon_f64_bits(x.value.get()).hash(state);
        }
        ValueTransform::StringEq(x) => x.hash(state),
    }
}

/// Canonical `Bind` map/set key normalizing `-0.0 -> 0.0` in both `PartialEq`/`Eq` and `Hash`.
#[derive(Clone, Debug)]
pub(crate) struct BindKey(pub(crate) Bind);

impl PartialEq for BindKey {
    fn eq(&self, other: &Self) -> bool {
        self.0.source == other.0.source
            && self.0.member == other.0.member
            && self.0.format == other.0.format
            && match (&self.0.transform, &other.0.transform) {
                (None, None) => true,
                (Some(a), Some(b)) => eq_transform(a, b),
                _ => false,
            }
    }
}

impl Eq for BindKey {}

impl Hash for BindKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.source.hash(state);
        self.0.member.hash(state);
        self.0.format.hash(state);
        match &self.0.transform {
            None => 0u8.hash(state),
            Some(t) => {
                1u8.hash(state);
                hash_transform(t, state);
            }
        }
    }
}

/// The values of one resolved document.
#[derive(Clone, Debug, PartialEq)]
pub struct BoundTree {
    tree: ResolvedTree,
    values: HashMap<(String, Field), Bound>,
    reactive: HashMap<(String, Want, BindKey), Bound>,
    instances: HashMap<String, Vec<Instance>>,
    repeat_errors: HashMap<String, BindError>,
    text_overrides: HashMap<String, TextOverrides>,
    session_overlay: Option<thing_contract::Node>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResolvedColor {
    Rgba(Rgba),
    Absent,
    Error,
}

impl BoundTree {
    pub fn resolved(&self) -> &ResolvedTree {
        &self.tree
    }

    pub fn value(&self, node: &str, field: Field) -> Option<&Bound> {
        self.values.get(&(node.to_string(), field))
    }

    pub(crate) fn reactive(&self, node: &str, want: Want, bind: &Bind) -> Option<&Bound> {
        self.reactive.get(&(node.to_string(), want, BindKey(bind.clone())))
    }

    pub(crate) fn resolve_f64(&self, node: &str, value: &ValFiniteF64) -> ResolvedVal<f64> {
        match value {
            ValFiniteF64::Const(c) => ResolvedVal::Value(c.value.get()),
            ValFiniteF64::Bind(b) => match self.reactive(node, Want::Number, b) {
                Some(Bound::Number(n)) => ResolvedVal::Value(*n),
                _ => ResolvedVal::Missing,
            },
            ValFiniteF64::Param(_) => ResolvedVal::Missing,
        }
    }

    pub(crate) fn resolve_opacity(&self, node: &str, value: &ValOpacity) -> ResolvedVal<f64> {
        match value {
            ValOpacity::Const(c) => ResolvedVal::Value(c.value.get()),
            ValOpacity::Bind(_) => match self.value(node, Field::Opacity) {
                Some(Bound::Number(n)) => ResolvedVal::Value(*n),
                _ => ResolvedVal::Missing,
            },
            ValOpacity::Param(_) => ResolvedVal::Missing,
        }
    }

    pub(crate) fn resolve_translate(&self, node: &str, tr: &TranslateVal) -> (ResolvedVal<f64>, ResolvedVal<f64>) {
        let x = match &tr.x {
            ValFiniteF64::Const(c) => ResolvedVal::Value(c.value.get()),
            ValFiniteF64::Bind(_) => match self.value(node, Field::TranslateX) {
                Some(Bound::Number(n)) => ResolvedVal::Value(*n),
                _ => ResolvedVal::Missing,
            },
            ValFiniteF64::Param(_) => ResolvedVal::Missing,
        };
        let y = match &tr.y {
            ValFiniteF64::Const(c) => ResolvedVal::Value(c.value.get()),
            ValFiniteF64::Bind(_) => match self.value(node, Field::TranslateY) {
                Some(Bound::Number(n)) => ResolvedVal::Value(*n),
                _ => ResolvedVal::Missing,
            },
            ValFiniteF64::Param(_) => ResolvedVal::Missing,
        };
        (x, y)
    }

    pub(crate) fn resolve_z_order(&self, node: &str, z: &ValFiniteF64) -> ResolvedVal<f64> {
        match z {
            ValFiniteF64::Const(c) => ResolvedVal::Value(c.value.get()),
            ValFiniteF64::Bind(_) => match self.value(node, Field::ZOrder) {
                Some(Bound::Number(n)) => ResolvedVal::Value(*n),
                _ => ResolvedVal::Missing,
            },
            ValFiniteF64::Param(_) => ResolvedVal::Missing,
        }
    }

    pub(crate) fn resolve_color<'a>(&self, node: &str, color: &'a ColorVal) -> Result<ResolvedColor, &'a str> {
        match color {
            ColorVal::Token(token) => Err(&token.name),
            ColorVal::Rgba(rgba) => Ok(ResolvedColor::Rgba(*rgba)),
            ColorVal::Bind(bind) => Ok(match self.reactive(node, Want::Color, bind) {
                Some(Bound::Color(rgba)) => ResolvedColor::Rgba(*rgba),
                Some(Bound::Absent) | None => ResolvedColor::Absent,
                Some(_) => ResolvedColor::Error,
            }),
            ColorVal::Param(_) => Ok(ResolvedColor::Error),
        }
    }

    /// The instances of a Repeat, in collection order; none when the Repeat is in error.
    pub fn instances(&self, repeat: &str) -> &[Instance] {
        self.instances.get(repeat).map_or(&[], Vec::as_slice)
    }

    /// Why a Repeat has no instances, when it is in error.
    pub fn repeat_error(&self, repeat: &str) -> Option<&BindError> {
        self.repeat_errors.get(repeat)
    }

    /// Typography overrides converted once from wire `TextNode` fields.
    pub fn text_overrides(&self, node: &str) -> Option<&TextOverrides> {
        self.text_overrides.get(node)
    }

    /// Every bound site, instances' included, sorted by node id and field.
    pub fn sites(&self) -> Vec<(&String, Field, &Bound)> {
        let mut sites: Vec<_> = self.values.iter().map(|((node, field), bound)| (node, *field, bound)).collect();
        sites.sort_by(|a, b| (a.0.as_str(), a.1).cmp(&(b.0.as_str(), b.1)));
        sites
    }

    /// The core-owned session overlay spliced into this frame's copy of the tree, if any.
    pub fn session_overlay(&self) -> Option<&thing_contract::OverlayNode> {
        match &self.session_overlay {
            Some(thing_contract::Node::Overlay(overlay)) => Some(overlay),
            _ => None,
        }
    }

    /// Move the core-owned session overlay out of this frame's tree, if any.
    pub(crate) fn take_session_overlay(&mut self) -> Option<thing_contract::OverlayNode> {
        match self.session_overlay.take() {
            Some(thing_contract::Node::Overlay(overlay)) => Some(overlay),
            _ => None,
        }
    }

    /// Return a copy of this tree with one core-owned session overlay spliced in and its text
    /// content values populated. Fails with the first colliding or duplicate node id without
    /// modifying `self`.
    pub fn with_overlay(&self, overlay: thing_contract::OverlayNode, texts: Vec<(String, String)>) -> Result<BoundTree, String> {
        fn check(
            node: &thing_contract::Node,
            existing: &HashMap<&String, &thing_contract::Node>,
            seen: &mut HashSet<String>,
        ) -> Result<(), String> {
            crate::resolve::grow(|| {
                if let Some(common) = walk::common(node)
                    && (existing.contains_key(&common.id) || !seen.insert(common.id.clone()))
                {
                    return Err(common.id.clone());
                }
                if let thing_contract::Node::Repeat(repeat) = node {
                    check(&repeat.template, existing, seen)?;
                }
                for child in walk::children(node) {
                    check(child, existing, seen)?;
                }
                if let Some(tip) = walk::tooltip_node(node) {
                    check(tip, existing, seen)?;
                }
                Ok(())
            })
        }
        let existing = self.index();
        let mut seen = HashSet::new();
        let overlay_node = thing_contract::Node::Overlay(overlay);
        check(&overlay_node, &existing, &mut seen)?;
        let mut next = self.clone();
        next.session_overlay = Some(overlay_node);
        let one = Opacity::try_new(1.0).expect("1.0");
        fn fill_overlay_defaults(node: &thing_contract::Node, values: &mut HashMap<(String, Field), Bound>, one: Opacity) {
            if let Some(common) = walk::common(node) {
                values.entry((common.id.clone(), Field::Visible)).or_insert(Bound::Bool(true));
                values.entry((common.id.clone(), Field::Opacity)).or_insert(Bound::Number(one.get()));
            }
            for child in walk::children(node) {
                fill_overlay_defaults(child, values, one);
            }
            if let Some(tip) = walk::tooltip_node(node) {
                fill_overlay_defaults(tip, values, one);
            }
        }
        if let Some(overlay_node) = &next.session_overlay {
            fill_overlay_defaults(overlay_node, &mut next.values, one);
        }
        for (node, text) in texts {
            next.values.insert((node, Field::Content), Bound::Text(text));
        }
        Ok(next)
    }
}

/// What one bind or apply changed: per surface key, the node ids whose value changed (appeared,
/// vanished or differed) or whose Repeat instance set changed; which surfaces need a layout pass;
/// and the diagnostics of sites that entered an error or changed error code.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Applied {
    pub dirty: BTreeMap<String, Vec<String>>,
    pub needs_layout: HashSet<String>,
    pub tooltip_dirty: bool,
    pub diagnostics: Vec<Diagnostic>,
}

/// What a surface's unit read and owns, so a unit can be replaced alone.
struct Owned {
    values: Vec<((String, Field), SiteFlags)>,
    reactive: Vec<((String, Want, BindKey), SiteFlags)>,
    repeats: Vec<(String, SiteFlags)>,
    text_overrides: Vec<String>,
    ids: Vec<String>,
    nodes: usize,
    interests: HashSet<Interest>,
}

struct Surface {
    key: String,
    bound: BoundTree,
    tree_ids: HashSet<String>,
    parts: HashMap<Unit, Owned>,
}

pub struct Binder {
    limits: Limits,
    surfaces: HashMap<String, Surface>,
}

impl Binder {
    pub(crate) fn clear(&mut self) {
        self.surfaces.clear();
    }
}

fn tree_ids(tree: &ResolvedTree) -> HashSet<String> {
    fn visit(node: &thing_contract::Node, out: &mut HashSet<String>) {
        crate::resolve::grow(|| {
            out.extend(walk::common(node).map(|common| common.id.clone()));
            if let thing_contract::Node::Repeat(repeat) = node {
                visit(&repeat.template, out);
            }
            walk::children(node).iter().for_each(|child| visit(child, out));
            if let Some(tip) = walk::tooltip_node(node) {
                visit(tip, out);
            }
        })
    }
    let mut ids = HashSet::new();
    visit(&tree.document().root, &mut ids);
    ids
}

impl Surface {
    fn interests(&self) -> HashSet<Interest> {
        self.parts.values().flat_map(|owned| owned.interests.iter().cloned()).collect()
    }

    /// Bind the units `only` selects (all when `None`), replace what they owned, and report what
    /// changed against what they held.
    fn run(
        &mut self,
        limits: &Limits,
        port: &mut dyn StatePort,
        ledger: &mut Ledger,
        only: Option<&HashSet<Unit>>,
    ) -> (Vec<String>, bool, bool, Vec<Diagnostic>) {
        let before = self.interests();
        let mut old_values: HashMap<(String, Field), (Bound, SiteFlags)> = HashMap::new();
        let mut old_reactive: HashMap<(String, Want, BindKey), (Bound, SiteFlags)> = HashMap::new();
        let mut old_keys: HashMap<String, (Vec<String>, SiteFlags)> = HashMap::new();
        let mut old_errors: HashMap<String, Code> = HashMap::new();
        let retired: Vec<Unit> = match only {
            None => self.parts.keys().cloned().collect(),
            Some(only) => only.iter().filter(|unit| self.parts.contains_key(*unit)).cloned().collect(),
        };
        for unit in retired {
            let Some(owned) = self.parts.remove(&unit) else { continue };
            for (key, flags) in owned.values {
                if let Some(bound) = self.bound.values.remove(&key) {
                    old_values.insert(key, (bound, flags));
                }
            }
            for (key, flags) in owned.reactive {
                if let Some(bound) = self.bound.reactive.remove(&key) {
                    old_reactive.insert(key, (bound, flags));
                }
            }
            for (repeat, flags) in owned.repeats {
                if let Some(instances) = self.bound.instances.remove(&repeat) {
                    old_keys.insert(repeat.clone(), (instances.into_iter().map(|instance| instance.key).collect(), flags));
                }
                if let Some(error) = self.bound.repeat_errors.remove(&repeat) {
                    old_errors.insert(repeat, error.code);
                }
            }
            for node_id in owned.text_overrides {
                self.bound.text_overrides.remove(&node_id);
            }
        }

        let mut taken = self.tree_ids.clone();
        let mut spent = 0;
        for owned in self.parts.values() {
            taken.extend(owned.ids.iter().cloned());
            spent += owned.nodes;
        }
        let provider = self.bound.tree.document().provider_id.clone();
        let parts = Walker::new(&*port, &provider, limits, taken, limits.max_nodes.saturating_sub(spent), only)
            .run(&self.bound.tree.document().root);

        let mut diagnostics = Vec::new();
        let mut dirty: Vec<String> = Vec::new();
        let mut needs_layout = false;
        let mut tooltip_dirty = false;
        let mut note = |node: &str, code: Code, detail: &str, was: Option<Code>| {
            if was != Some(code) {
                diagnostics.push(Diagnostic { code, surface: self.key.clone(), node: Some(node.to_string()), detail: detail.to_string() });
            }
        };
        for (unit, part) in parts {
            let mut owned = Owned {
                values: Vec::new(),
                reactive: Vec::new(),
                repeats: Vec::new(),
                text_overrides: Vec::new(),
                ids: part.ids,
                nodes: part.nodes,
                interests: part.interests,
            };
            for (key, bound, flags) in part.values {
                let old = old_values.remove(&key);
                if old.as_ref().map(|(b, _)| b) != Some(&bound) {
                    dirty.push(key.0.clone());
                    if flags.needs_layout || old.as_ref().is_some_and(|(_, f)| f.needs_layout) {
                        needs_layout = true;
                    }
                    if flags.in_tooltip || old.as_ref().is_some_and(|(_, f)| f.in_tooltip) {
                        tooltip_dirty = true;
                    }
                }
                if let Bound::Error(error) = &bound {
                    note(&key.0, error.code, &error.detail, match &old {
                        Some((Bound::Error(was), _)) => Some(was.code),
                        _ => None,
                    });
                }
                owned.values.push((key.clone(), flags));
                self.bound.values.insert(key, bound);
            }
            for (key, bound, flags) in part.reactive {
                let old = old_reactive.remove(&key);
                if old.as_ref().map(|(b, _)| b) != Some(&bound) {
                    dirty.push(key.0.clone());
                    if flags.needs_layout || old.as_ref().is_some_and(|(_, f)| f.needs_layout) {
                        needs_layout = true;
                    }
                    if flags.in_tooltip || old.as_ref().is_some_and(|(_, f)| f.in_tooltip) {
                        tooltip_dirty = true;
                    }
                }
                if let Bound::Error(error) = &bound {
                    note(&key.0, error.code, &error.detail, match &old {
                        Some((Bound::Error(was), _)) => Some(was.code),
                        _ => None,
                    });
                }
                owned.reactive.push((key.clone(), flags));
                self.bound.reactive.insert(key, bound);
            }
            for (repeat, error) in part.errors {
                note(&repeat, error.code, &error.detail, old_errors.get(&repeat).copied());
                self.bound.repeat_errors.insert(repeat, error);
            }
            for (repeat, instances, flags) in part.instances {
                let keys: Vec<String> = instances.iter().map(|instance| instance.key.clone()).collect();
                let old = old_keys.remove(&repeat);
                if old.as_ref().map(|(k, _)| k) != Some(&keys) {
                    dirty.push(repeat.clone());
                    if flags.needs_layout || old.as_ref().is_some_and(|(_, f)| f.needs_layout) {
                        needs_layout = true;
                    }
                    if flags.in_tooltip || old.as_ref().is_some_and(|(_, f)| f.in_tooltip) {
                        tooltip_dirty = true;
                    }
                }
                owned.repeats.push((repeat.clone(), flags));
                self.bound.instances.insert(repeat, instances);
            }
            for (node_id, overrides) in part.text_overrides {
                owned.text_overrides.push(node_id.clone());
                self.bound.text_overrides.insert(node_id, overrides);
            }
            self.parts.insert(unit, owned);
        }
        // What the retired units held and the new ones no longer do has vanished.
        for ((node, _), (_, flags)) in old_values {
            dirty.push(node);
            if flags.needs_layout {
                needs_layout = true;
            }
            if flags.in_tooltip {
                tooltip_dirty = true;
            }
        }
        for (key, (_, flags)) in old_reactive {
            dirty.push(key.0);
            if flags.needs_layout {
                needs_layout = true;
            }
            if flags.in_tooltip {
                tooltip_dirty = true;
            }
        }
        for (repeat, (_, flags)) in old_keys {
            dirty.push(repeat);
            if flags.needs_layout {
                needs_layout = true;
            }
            if flags.in_tooltip {
                tooltip_dirty = true;
            }
        }

        ledger.diff(port, &before, &self.interests());
        let mut seen = HashSet::new();
        dirty.retain(|node| seen.insert(node.clone()));
        dirty.sort();
        (dirty, needs_layout, tooltip_dirty, diagnostics)
    }

    fn matching(&self, address: &Address) -> HashSet<Unit> {
        self.parts
            .iter()
            .filter(|(_, owned)| owned.interests.iter().any(|interest| interest.matches(address)))
            .map(|(unit, _)| unit.clone())
            .collect()
    }
}

impl Binder {
    pub fn new(limits: Limits) -> Self {
        Self { limits, surfaces: HashMap::new() }
    }

    /// Bind a resolved tree. A tree for a surface already held replaces its tree: the walk, the
    /// diff against what was bound and the interest diff are the same as an apply's.
    pub fn bind(&mut self, tree: ResolvedTree, port: &mut dyn StatePort, ledger: &mut Ledger) -> Applied {
        let key = tree.document().record_key();
        let ids = tree_ids(&tree);
        let surface = match self.surfaces.get_mut(&key) {
            Some(existing) => {
                existing.bound.tree = tree;
                existing.bound.text_overrides.clear();
                existing.tree_ids = ids;
                existing
            }
            None => self.surfaces.entry(key.clone()).or_insert_with(|| Surface {
                key: key.clone(),
                bound: BoundTree {
                    tree,
                    values: HashMap::new(),
                    reactive: HashMap::new(),
                    instances: HashMap::new(),
                    repeat_errors: HashMap::new(),
                    text_overrides: HashMap::new(),
                    session_overlay: None,
                },
                tree_ids: ids,
                parts: HashMap::new(),
            }),
        };
        let (dirty, needs_layout_flag, tooltip_dirty, diagnostics) = surface.run(&self.limits, port, ledger, None);
        let mut needs_layout = HashSet::new();
        if needs_layout_flag {
            needs_layout.insert(key.clone());
        }
        Applied {
            dirty: BTreeMap::from([(key, dirty)]).into_iter().filter(|(_, ids)| !ids.is_empty()).collect(),
            needs_layout,
            tooltip_dirty,
            diagnostics,
        }
    }

    /// One drained change: nothing is read unless a held interest matches its address; then each
    /// unit that read it is bound again from the port.
    pub fn apply(&mut self, change: &Change, port: &mut dyn StatePort, ledger: &mut Ledger) -> Applied {
        let address = match change {
            Change::Upsert(entry) => &entry.address,
            Change::Delete(address) => address,
            Change::Refused(refusal) => &refusal.address,
        };
        let mut applied = Applied::default();
        let mut keys: Vec<String> = self.surfaces.keys().cloned().collect();
        keys.sort();
        for key in keys {
            let surface = self.surfaces.get_mut(&key).expect("key listed");
            let units = surface.matching(address);
            if units.is_empty() {
                continue;
            }
            let (dirty, needs_layout_flag, tooltip_dirty, diagnostics) = surface.run(&self.limits, port, ledger, Some(&units));
            if !dirty.is_empty() {
                applied.dirty.insert(key.clone(), dirty);
            }
            if needs_layout_flag {
                applied.needs_layout.insert(key);
            }
            if tooltip_dirty {
                applied.tooltip_dirty = true;
            }
            applied.diagnostics.extend(diagnostics);
        }
        applied
    }

    /// Drop a surface: its interests are released.
    pub fn forget(&mut self, surface: &str, port: &mut dyn StatePort, ledger: &mut Ledger) {
        if let Some(surface) = self.surfaces.remove(surface) {
            ledger.diff(port, &surface.interests(), &HashSet::new());
        }
    }

    pub fn tree(&self, surface: &str) -> Option<&BoundTree> {
        self.surfaces.get(surface).map(|surface| &surface.bound)
    }

    pub fn into_tree(mut self, surface: &str) -> Option<BoundTree> {
        self.surfaces.remove(surface).map(|surface| surface.bound)
    }
}

impl Instance {
    /// The prefix of every id of the instance of `repeat` (a laid id) whose key is `key`:
    /// `<repeat>#<key byte length>:<key>/`; an item the port refused has no key to read, so its
    /// identity is its record key in the distinct form `<repeat>!<length>:<record key>/`. Resolve's
    /// instance ids and command captures both derive scope here, so there is one scheme.
    pub fn scope_prefix(repeat: &str, key: &str, refused: bool) -> String {
        if refused {
            format!("{repeat}!{}:{key}/", key.len())
        } else {
            format!("{repeat}#{}:{key}/", key.len())
        }
    }
}
