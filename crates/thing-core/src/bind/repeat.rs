//! Repeat: a collection's items become instances of the template, keyed so identity follows the
//! item. An instance's ids derive from (repeat id, key, template id) by one scheme:
//! `<repeat>#<key byte length>:<key>/<template id>`; an item the port refused has no key to read,
//! so its identity is its record key in the distinct form `<repeat>!<length>:<record key>/<template id>`.
//! A Repeat that cannot be instantiated is an error of that Repeat alone.

use std::collections::HashSet;

use thing_contract::*;

use super::walk::{Item, SiteFlags, Walker, children, common, fault, tooltip_node, walk};
use super::{BindError, Instance};
use crate::diagnostic::Code;
use crate::port::{Lookup, Prefix, Record, StateValue};
use crate::resolve::grow;

/// One item of a collection. `record_key` is set for an item that is a record of its own.
pub(super) struct Entry {
    pub record_key: Option<String>,
    pub item: Item,
}

/// The key of an item: Text as it is, an Int in decimal.
fn key_of(value: &StateValue, path: &MemberPath) -> Result<String, BindError> {
    match walk(value, path)? {
        Some(StateValue::Text(text)) => Ok(text.clone()),
        Some(StateValue::Int(n)) => Ok(n.to_string()),
        Some(_) => Err(fault(Code::BindTypeMismatch, "an item key is not Text or Int")),
        None => Err(fault(Code::BindTypeMismatch, "an item key is nil")),
    }
}

fn collect_ids(node: &Node, out: &mut Vec<String>) {
    grow(|| {
        out.extend(common(node).map(|common| common.id.clone()));
        if let Node::Repeat(repeat) = node {
            collect_ids(&repeat.template, out);
        }
        children(node).iter().for_each(|child| collect_ids(child, out));
        if let Some(tip) = tooltip_node(node) {
            collect_ids(tip, out);
        }
    })
}

/// Give every id of the template, and every anchor that names one of them, the instance prefix.
fn rewrite(node: &mut Node, prefix: &str, inside: &HashSet<String>) {
    grow(|| {
        let derive = |id: &mut String| *id = format!("{prefix}{id}");
        match node {
            Node::Box(n) => {
                derive(&mut n.common.id);
                n.children.iter_mut().for_each(|child| rewrite(child, prefix, inside));
                if let Some(tip) = &mut n.tooltip_node {
                    rewrite(tip, prefix, inside);
                }
            }
            Node::Button(n) => {
                derive(&mut n.common.id);
                n.content.iter_mut().for_each(|child| rewrite(child, prefix, inside));
                if let Some(tip) = &mut n.tooltip_node {
                    rewrite(tip, prefix, inside);
                }
            }
            Node::Overlay(n) => {
                derive(&mut n.common.id);
                if let Anchor::Node(anchor) = &mut n.anchor {
                    if inside.contains(&anchor.node) {
                        derive(&mut anchor.node);
                    }
                }
                n.children.iter_mut().for_each(|child| rewrite(child, prefix, inside));
            }
            Node::Repeat(n) => {
                derive(&mut n.common.id);
                rewrite(&mut n.template, prefix, inside);
            }
            Node::Text(n) => derive(&mut n.common.id),
            Node::Image(n) => {
                derive(&mut n.common.id);
                if let Some(tip) = &mut n.tooltip_node {
                    rewrite(tip, prefix, inside);
                }
            }
            Node::Toggle(n) => derive(&mut n.common.id),
            Node::Slider(n) => derive(&mut n.common.id),
            Node::TextInput(n) => derive(&mut n.common.id),
            Node::Select(n) => derive(&mut n.common.id),
            Node::Plot(n) => derive(&mut n.common.id),
            Node::Embed(n) => derive(&mut n.common.id),
            Node::Use(n) => derive(&mut n.common.id),
            Node::Path(n) => {
                derive(&mut n.common.id);
                if let Some(tip) = &mut n.tooltip_node {
                    rewrite(tip, prefix, inside);
                }
            }
            Node::Slot(_) => {}
        }
    })
}

impl Walker<'_> {
    /// The items of a collection, each a value or the fault that stands for it. Records read the
    /// prefix, a Member reads the list of its holder; both leave their interest.
    pub(super) fn collection(&mut self, source: &CollectionSource, item: Option<&Item>) -> Result<Vec<Entry>, BindError> {
        match source {
            CollectionSource::Records(records) => {
                let provider = records.provider.clone().unwrap_or_else(|| self.provider.to_string());
                let prefix = Prefix { provider, schema: records.schema.clone(), key_prefix: records.key_prefix.clone() };
                self.part.interests.insert(crate::port::Interest::Prefix(prefix.clone()));
                Ok(self
                    .port
                    .list(&prefix)
                    .into_iter()
                    .filter_map(|lookup| match lookup {
                        Lookup::Present(entry) => {
                            let record_key = Some(entry.address.key.clone());
                            Some(match entry.record {
                                Record::State { schema, value } if schema == records.schema => {
                                    Entry { record_key, item: Item::Value(value) }
                                }
                                _ => Entry {
                                    record_key,
                                    item: Item::Fault(fault(
                                        Code::BindSchemaMismatch,
                                        format!("the record is not held under {}", records.schema),
                                    )),
                                },
                            })
                        }
                        Lookup::Refused(refusal) => Some(Entry {
                            record_key: Some(refusal.address.key),
                            item: Item::Fault(fault(Code::DecodeRefused, refusal.detail)),
                        }),
                        Lookup::Absent => None,
                    })
                    .collect())
            }
            CollectionSource::Member(bind) => self.with_source(&bind.source, item, |held| match held? {
                None => Ok(Vec::new()),
                Some(holder) => match walk(holder, &bind.member)? {
                    None => Ok(Vec::new()),
                    Some(StateValue::List(items)) => Ok(items
                        .iter()
                        .map(|value| Entry { record_key: None, item: Item::Value(value.clone()) })
                        .collect()),
                    Some(_) => Err(fault(Code::BindTypeMismatch, "a collection member is not a list")),
                },
            }),
            CollectionSource::Param(_) => {
                Err(fault(Code::BindTypeMismatch, "a parameter that resolve left in the tree"))
            }
        }
    }

    /// Bind the instances of one Repeat, whole or not at all.
    pub(super) fn repeat(&mut self, repeat: &RepeatNode, outer: Option<&Item>, in_tooltip: bool) {
        let id = repeat.common.id.clone();
        match self.instances(repeat, outer, in_tooltip) {
            Ok(instances) => self.part.instances.push((id, instances, SiteFlags { needs_layout: !in_tooltip, in_tooltip })),
            Err(error) => {
                self.part.errors.push((id.clone(), error));
                self.part.instances.push((id, Vec::new(), SiteFlags { needs_layout: !in_tooltip, in_tooltip }));
            }
        }
    }

    fn instances(&mut self, repeat: &RepeatNode, outer: Option<&Item>, in_tooltip: bool) -> Result<Vec<Instance>, BindError> {
        let entries = self.collection(&repeat.collection, outer)?;
        let id = repeat.common.id.as_str();
        let mut template_ids = Vec::new();
        collect_ids(&repeat.template, &mut template_ids);
        let inside: HashSet<String> = template_ids.into_iter().collect();

        let mut keys = HashSet::new();
        let mut built: Vec<(Instance, Item)> = Vec::with_capacity(entries.len());
        for entry in entries {
            let (key, prefix) = match &entry.item {
                Item::Fault(_) => {
                    let record = entry.record_key.clone().unwrap_or_default();
                    let prefix = Instance::scope_prefix(id, &record, true);
                    (format!("!{record}"), prefix)
                }
                Item::Value(value) => {
                    let key = key_of(value, &repeat.key_member)?;
                    if !keys.insert(key.clone()) {
                        return Err(fault(Code::RepeatKeyDuplicate, format!("two items of {id} share one key")));
                    }
                    let prefix = Instance::scope_prefix(id, &key, false);
                    (key, prefix)
                }
            };
            let mut root = (*repeat.template).clone();
            rewrite(&mut root, &prefix, &inside);
            built.push((Instance { key, prefix, root }, entry.item));
        }

        let mut ids = Vec::new();
        for (instance, _) in &built {
            collect_ids(&instance.root, &mut ids);
        }
        if ids.len() > self.budget.min(self.limits.max_nodes) {
            return Err(fault(Code::ExpansionLimit, format!("the instances of {id} are past the node limit")));
        }
        let mut local = HashSet::new();
        if ids.iter().any(|derived| self.taken.contains(derived) || !local.insert(derived)) {
            return Err(fault(Code::DuplicateNodeId, format!("an instance id of {id} is already an id of the tree")));
        }

        self.budget -= ids.len();
        self.part.nodes += ids.len();
        self.taken.extend(ids.iter().cloned());
        self.part.ids.extend(ids);
        for (instance, item) in &built {
            self.instance(&instance.root, item, in_tooltip);
        }
        Ok(built.into_iter().map(|(instance, _)| instance).collect())
    }
}
