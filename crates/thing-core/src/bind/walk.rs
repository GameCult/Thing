//! The walk: every source site of a node, read from the state port, a member path and a terminal
//! type. Nothing here keeps a value: the port is the truth.

use std::collections::HashSet;

use thing_contract::*;

use super::format;
use super::{BindError, Bound, Field, Instance, TextOverrides};
use crate::diagnostic::Code;
use crate::layout::{FontAxis as LayoutFontAxis, FontFeature as LayoutFontFeature, FontTag as LayoutFontTag};
use crate::port::{Address, Entry, Interest, Lookup, Record, StatePort, StateValue};
use crate::resolve::{Limits, grow};

/// What a surface's values are re-evaluated by: one site, or one outermost Repeat (`None`).
pub(super) type Unit = (NodeId, Option<Field>);

/// What one unit bound: its values, its instance lists, its Repeat faults, the ids and node count
/// its instances take, and the interests it read.
#[derive(Default)]
pub(super) struct Part {
    pub values: Vec<((NodeId, Field), Bound)>,
    pub instances: Vec<(NodeId, Vec<Instance>)>,
    pub errors: Vec<(NodeId, BindError)>,
    pub text_overrides: Vec<(NodeId, TextOverrides)>,
    pub ids: Vec<NodeId>,
    pub nodes: usize,
    pub interests: HashSet<Interest>,
}

/// The value a Repeat's template reads through `Item`.
pub(super) enum Item {
    Value(StateValue),
    Fault(BindError),
}

pub(super) fn fault(code: Code, detail: impl Into<String>) -> BindError {
    BindError { code, detail: detail.into() }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Want {
    Text,
    Number,
    Bool,
    Series,
}

enum Site<'n> {
    Bool(&'n BoolSource),
    Text(&'n TextSource),
    Number(&'n NumberSource),
    Bind(&'n Bind, Want),
    Options(&'n OptionList),
    Asset(&'n ImageNode),
}

fn kind(value: &StateValue) -> &'static str {
    match value {
        StateValue::Nil => "nil",
        StateValue::Bool(_) => "bool",
        StateValue::Int(_) => "int",
        StateValue::Float(_) => "float",
        StateValue::Text(_) => "text",
        StateValue::Bytes(_) => "bytes",
        StateValue::List(_) => "list",
        StateValue::Record(_) => "record",
    }
}

fn number_of(value: &StateValue) -> Option<f64> {
    match value {
        StateValue::Int(n) => Some(*n as f64),
        StateValue::Float(n) => Some(*n),
        _ => None,
    }
}

/// Walk `path` from `value`. `Ok(None)` is a Nil reached, which is absence.
pub(super) fn walk<'v>(mut value: &'v StateValue, path: &MemberPath) -> Result<Option<&'v StateValue>, BindError> {
    for step in &path.steps {
        if matches!(value, StateValue::Nil) {
            return Ok(None);
        }
        value = match (step, value) {
            (MemberStep::Name(step), StateValue::Record(_)) => value
                .member(&step.name)
                .ok_or_else(|| fault(Code::BindMemberMissing, format!("the record has no member {}", step.name)))?,
            (MemberStep::Index(step), StateValue::List(items)) => items.get(step.index.get() as usize).ok_or_else(|| {
                fault(Code::BindMemberMissing, format!("the list has no index {}", step.index.get()))
            })?,
            (MemberStep::Name(step), other) => {
                return Err(fault(Code::BindTypeMismatch, format!("member {} asked of a {}", step.name, kind(other))));
            }
            (MemberStep::Index(step), other) => {
                return Err(fault(Code::BindTypeMismatch, format!("index {} asked of a {}", step.index.get(), kind(other))));
            }
        };
    }
    Ok(if matches!(value, StateValue::Nil) { None } else { Some(value) })
}

/// A value at the type its site takes. No value is coerced; a Format is the only road from a
/// number to text.
fn terminal(value: &StateValue, want: Want, format: Option<&Format>) -> Result<Bound, BindError> {
    let mismatch = |why: &str| Err(fault(Code::BindTypeMismatch, format!("{why}: a {} value", kind(value))));
    if want != Want::Text && format.is_some() {
        return mismatch("a Format on a site that is not text");
    }
    match want {
        Want::Number => match number_of(value) {
            Some(n) => Ok(Bound::Number(n)),
            None => mismatch("a number site"),
        },
        Want::Bool => match value {
            StateValue::Bool(b) => Ok(Bound::Bool(*b)),
            _ => mismatch("a bool site"),
        },
        Want::Series => match value {
            StateValue::List(items) => match items.iter().map(number_of).collect::<Option<Vec<f64>>>() {
                Some(series) => Ok(Bound::Series(series)),
                None => Err(fault(Code::BindTypeMismatch, "a series holds a member that is not a number")),
            },
            _ => mismatch("a series site"),
        },
        Want::Text => {
            let text = match (value, format) {
                (StateValue::Text(text), None) => Ok(text.clone()),
                (StateValue::Text(text), Some(Format::Affix(affix))) => Ok(format::affix(text, affix)),
                (StateValue::Text(text), Some(Format::Timestamp)) => format::stamp(text),
                (StateValue::Int(_) | StateValue::Float(_), Some(Format::Number(spec))) => {
                    Ok(format::number(number_of(value).unwrap(), spec))
                }
                (StateValue::Int(_) | StateValue::Float(_), Some(Format::Duration)) => {
                    format::duration(number_of(value).unwrap())
                }
                (StateValue::Int(_) | StateValue::Float(_), Some(Format::Timestamp)) => {
                    format::timestamp(number_of(value).unwrap())
                }
                _ => Err("the value does not fit the text site and its Format"),
            };
            text.map(Bound::Text).map_err(|why| fault(Code::BindTypeMismatch, format!("{why}: a {} value", kind(value))))
        }
    }
}

/// The Text at `path` of an item, for an option's value or label.
pub(super) fn item_text(value: &StateValue, path: &MemberPath) -> Result<String, BindError> {
    match walk(value, path)? {
        Some(StateValue::Text(text)) => Ok(text.clone()),
        Some(other) => Err(fault(Code::BindTypeMismatch, format!("an option member is a {}", kind(other)))),
        None => Err(fault(Code::BindTypeMismatch, "an option member is nil")),
    }
}

/// The sites of one node, in Field order.
fn sites(node: &Node) -> Vec<(Field, Site<'_>)> {
    let mut found = Vec::new();
    let Some(common) = common(node) else { return found };
    found.push((Field::Visible, Site::Bool(&common.visible)));
    if let Some(label) = &common.a11y_label {
        found.push((Field::A11yLabel, Site::Text(label)));
    }
    match node {
        Node::Text(n) => found.push((Field::Content, Site::Text(&n.content))),
        Node::Image(n) => {
            found.push((Field::Alt, Site::Text(&n.alt)));
            found.push((Field::Asset, Site::Asset(n)));
        }
        Node::Button(n) => {
            found.push((Field::Enabled, Site::Bool(&n.enabled)));
            if let Some(active) = &n.active {
                found.push((Field::Active, Site::Bool(active)));
            }
        }
        Node::Toggle(n) => found.push((Field::Checked, Site::Bool(&n.checked))),
        Node::Slider(n) => found.push((Field::Value, Site::Number(&n.value))),
        Node::TextInput(n) => {
            found.push((Field::Placeholder, Site::Text(&n.placeholder)));
            found.push((Field::Initial, Site::Text(&n.initial)));
        }
        Node::Select(n) => {
            found.push((Field::Options, Site::Options(&n.options)));
            found.push((Field::Selected, Site::Bind(&n.value, Want::Text)));
        }
        Node::Plot(n) => found.push((Field::Series, Site::Bind(&n.series, Want::Series))),
        _ => {}
    }
    found
}

pub(super) fn common(node: &Node) -> Option<&NodeCommon> {
    Some(match node {
        Node::Box(n) => &n.common,
        Node::Text(n) => &n.common,
        Node::Image(n) => &n.common,
        Node::Button(n) => &n.common,
        Node::Toggle(n) => &n.common,
        Node::Slider(n) => &n.common,
        Node::TextInput(n) => &n.common,
        Node::Select(n) => &n.common,
        Node::Repeat(n) => &n.common,
        Node::Overlay(n) => &n.common,
        Node::Plot(n) => &n.common,
        Node::Embed(n) => &n.common,
        Node::Use(n) => &n.common,
        Node::Path(n) => &n.common,
        Node::Slot(_) => return None,
    })
}

/// The children a walk visits: a Repeat's template is instantiated, never visited as itself.
pub(super) fn children(node: &Node) -> &[Node] {
    match node {
        Node::Box(n) => &n.children,
        Node::Button(n) => &n.content,
        Node::Overlay(n) => &n.children,
        _ => &[],
    }
}

pub(super) struct Walker<'a> {
    pub(super) port: &'a dyn StatePort,
    pub(super) provider: &'a ProviderId,
    pub(super) limits: &'a Limits,
    /// Every id of the bound tree outside the units being walked, and the ones walked so far.
    pub(super) taken: HashSet<NodeId>,
    /// Instance nodes still allowed.
    pub(super) budget: usize,
    only: Option<&'a HashSet<Unit>>,
    pub(super) part: Part,
    done: Vec<(Unit, Part)>,
}

impl<'a> Walker<'a> {
    pub(super) fn new(
        port: &'a dyn StatePort,
        provider: &'a ProviderId,
        limits: &'a Limits,
        taken: HashSet<NodeId>,
        budget: usize,
        only: Option<&'a HashSet<Unit>>,
    ) -> Self {
        Self { port, provider, limits, taken, budget, only, part: Part::default(), done: Vec::new() }
    }

    /// Walk the resolved root, binding every unit `only` selects (all when `None`).
    pub(super) fn run(mut self, root: &Node) -> Vec<(Unit, Part)> {
        self.top(root);
        self.done
    }

    fn selects(&self, unit: &Unit) -> bool {
        self.only.is_none_or(|only| only.contains(unit))
    }

    fn end(&mut self, unit: Unit) {
        let part = std::mem::take(&mut self.part);
        self.done.push((unit, part));
    }

    fn top(&mut self, node: &Node) {
        grow(|| {
            let Some(id) = common(node).map(|common| common.id.clone()) else { return };
            for (field, site) in sites(node) {
                let unit = (id.clone(), Some(field));
                if self.selects(&unit) {
                    let value = self.eval(site, None);
                    self.part.values.push(((id.clone(), field), value));
                    if field == Field::Content
                        && let Node::Text(text_node) = node
                    {
                        self.part.text_overrides.push((id.clone(), convert_text_overrides(text_node)));
                    }
                    self.end(unit);
                }
            }
            if let Node::Repeat(repeat) = node {
                let unit = (id, None);
                if self.selects(&unit) {
                    self.repeat(repeat, None);
                    self.end(unit);
                }
            } else {
                children(node).iter().for_each(|child| self.top(child));
            }
        })
    }

    /// An instance's nodes: every site binds, with `item` as the Item.
    pub(super) fn instance(&mut self, node: &Node, item: &Item) {
        grow(|| {
            let Some(id) = common(node).map(|common| common.id.clone()) else { return };
            for (field, site) in sites(node) {
                let value = self.eval(site, Some(item));
                self.part.values.push(((id.clone(), field), value));
            }
            if let Node::Text(text_node) = node {
                self.part.text_overrides.push((id.clone(), convert_text_overrides(text_node)));
            }
            if let Node::Repeat(repeat) = node {
                self.repeat(repeat, Some(item));
            } else {
                children(node).iter().for_each(|child| self.instance(child, item));
            }
        })
    }

    fn eval(&mut self, site: Site<'_>, item: Option<&Item>) -> Bound {
        let unresolved = || Bound::Error(fault(Code::BindTypeMismatch, "a parameter that resolve left in the tree"));
        match site {
            Site::Bool(BoolSource::Literal(literal)) => Bound::Bool(literal.value),
            Site::Bool(BoolSource::Bound(bind)) => self.bind(bind, Want::Bool, item),
            Site::Text(TextSource::Literal(literal)) => Bound::Text(literal.value.clone()),
            Site::Text(TextSource::Bound(bind)) => self.bind(bind, Want::Text, item),
            Site::Number(NumberSource::Literal(literal)) => Bound::Number(literal.value),
            Site::Number(NumberSource::Bound(bind)) => self.bind(bind, Want::Number, item),
            Site::Bool(BoolSource::Param(_)) | Site::Text(TextSource::Param(_)) | Site::Number(NumberSource::Param(_)) => {
                unresolved()
            }
            Site::Bind(bind, want) => self.bind(bind, want, item),
            Site::Options(OptionList::Literal(literal)) => Bound::Options(literal.options.clone()),
            Site::Options(OptionList::Bound(bound)) => self.options(bound, item),
            Site::Asset(image) => self.asset(image),
        }
    }

    /// Hand `then` what `source` holds: a fault, absence, or the value. Records the interest a
    /// Record source reads.
    pub(super) fn with_source<R>(
        &mut self,
        source: &StateSource,
        item: Option<&Item>,
        then: impl FnOnce(Result<Option<&StateValue>, BindError>) -> R,
    ) -> R {
        match source {
            StateSource::Item => match item {
                Some(Item::Value(value)) => then(Ok(Some(value))),
                Some(Item::Fault(error)) => then(Err(error.clone())),
                None => then(Err(fault(Code::BindTypeMismatch, "an Item source outside a Repeat"))),
            },
            StateSource::Record(reference) => {
                let provider = reference.provider.clone().unwrap_or_else(|| self.provider.clone());
                let address = Address { provider, schema: reference.schema.clone(), key: reference.key.clone() };
                self.part.interests.insert(Interest::Record(address.clone()));
                match self.port.read(&address) {
                    Lookup::Present(Entry { record: Record::State { schema, value }, .. }) if schema == reference.schema => {
                        then(Ok(Some(&value)))
                    }
                    Lookup::Present(_) => then(Err(fault(
                        Code::BindSchemaMismatch,
                        format!("the record is not held under {}", reference.schema.as_str()),
                    ))),
                    Lookup::Absent => then(Ok(None)),
                    Lookup::Refused(refusal) => then(Err(fault(Code::DecodeRefused, refusal.detail))),
                }
            }
        }
    }

    fn bind(&mut self, bind: &Bind, want: Want, item: Option<&Item>) -> Bound {
        self.with_source(&bind.source, item, |held| match held {
            Err(error) => Bound::Error(error),
            Ok(None) => Bound::Absent,
            Ok(Some(value)) => match walk(value, &bind.member) {
                Err(error) => Bound::Error(error),
                Ok(None) => Bound::Absent,
                Ok(Some(value)) => terminal(value, want, bind.format.as_ref()).unwrap_or_else(Bound::Error),
            },
        })
    }

    /// The catalog entry an Image names: the catalog record is one more interest of the Image.
    fn asset(&mut self, image: &ImageNode) -> Bound {
        let Ok(catalog) = Segment::new(image.catalog.as_str()) else {
            return Bound::Error(fault(Code::AssetMissing, "catalog id is not one segment"));
        };
        let address = Address {
            provider: self.provider.clone(),
            schema: SchemaId::new(AssetCatalog::SCHEMA_NAME),
            key: RecordKey::new(asset_catalog_key(self.provider, &catalog)),
        };
        self.part.interests.insert(Interest::Record(address.clone()));
        match self.port.read(&address) {
            Lookup::Present(Entry { record: Record::Catalog(held), .. }) => {
                match held.assets.into_iter().find(|entry| entry.id == image.asset) {
                    Some(entry) => Bound::Asset(entry),
                    None => Bound::Error(fault(Code::AssetMissing, format!("no asset {} in the catalog", image.asset))),
                }
            }
            Lookup::Present(_) => Bound::Error(fault(
                Code::BindSchemaMismatch,
                format!("the record is not held under {}", AssetCatalog::SCHEMA_NAME),
            )),
            Lookup::Absent => Bound::Absent,
            Lookup::Refused(refusal) => Bound::Error(fault(Code::DecodeRefused, refusal.detail)),
        }
    }

    fn options(&mut self, bound: &BoundOptions, item: Option<&Item>) -> Bound {
        let entries = match self.collection(&bound.collection, item) {
            Ok(entries) => entries,
            Err(error) => return Bound::Error(error),
        };
        let mut options = Vec::with_capacity(entries.len());
        for entry in entries {
            let value = match entry.item {
                Item::Value(value) => value,
                Item::Fault(error) => return Bound::Error(error),
            };
            match (item_text(&value, &bound.value_member), item_text(&value, &bound.label_member)) {
                (Ok(value), Ok(label)) => options.push(SelectOption { value, label }),
                (Err(error), _) | (_, Err(error)) => return Bound::Error(error),
            }
        }
        Bound::Options(options)
    }
}

fn convert_text_overrides(node: &TextNode) -> TextOverrides {
    let mut axes = Vec::with_capacity(node.axes.len());
    let mut features = Vec::with_capacity(node.features.len());
    let mut had_invalid = false;
    for axis in &node.axes {
        let v = axis.value as f32;
        let v = if v == 0.0 { 0.0 } else { v };
        let scaled = (v as f64 * 16.0).round();
        if !axis.value.is_finite() || !v.is_finite() || scaled < (i32::MIN as f64) || scaled > (i32::MAX as f64) {
            had_invalid = true;
        } else {
            axes.push(LayoutFontAxis { tag: LayoutFontTag(axis.tag.to_bytes()), value: v });
        }
    }
    for feat in &node.features {
        let start = feat.start.get() as u32;
        let end = feat.end.map_or(u32::MAX, |e| e.get() as u32);
        if start > end {
            had_invalid = true;
        } else {
            features.push(LayoutFontFeature {
                tag: LayoutFontTag(feat.tag.to_bytes()),
                value: feat.value.get() as u32,
                start,
                end,
            });
        }
    }
    let palette = node.palette.map(|c| c.get() as u32);
    TextOverrides { axes, features, palette, had_invalid }
}
