//! Where a node sits in a bound tree: the one id -> node index, and the Repeat instances that
//! enclose a node, which commands read to name a row and to find the inputs beside a button.

use std::collections::HashMap;

use thing_contract::{Node, NodeId};

use super::walk::{children, common};
use super::BoundTree;
use crate::resolve::grow;

/// A node and the Repeat instances around it, read off the tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Located<'a> {
    pub node: &'a Node,
    /// The id the author declared: the laid id with its instance prefixes removed.
    pub declared: NodeId,
    /// The prefix of each enclosing instance, innermost first. An id declared at the top of the
    /// document, reached from here, is these joined in order followed by it.
    pub prefixes: Vec<String>,
    /// The key of each enclosing instance, outermost first.
    pub items: Vec<String>,
}

struct Walk<'a, 'b> {
    tree: &'a BoundTree,
    prefixes: Vec<&'a str>,
    items: Vec<&'a str>,
    visit: &'b mut dyn FnMut(Located<'a>) -> bool,
}

impl<'a> Walk<'a, '_> {
    /// Visit the node, then what it holds; stops (`true`) as soon as a visit says so.
    fn node(&mut self, node: &'a Node) -> bool {
        grow(|| {
            let Some(common) = common(node) else { return false };
            let skip: usize = self.prefixes.iter().map(|prefix| prefix.len()).sum();
            let declared = NodeId::new(common.id.as_str().get(skip..).unwrap_or(common.id.as_str()));
            let located = Located {
                node,
                declared,
                prefixes: self.prefixes.iter().rev().map(|prefix| prefix.to_string()).collect(),
                items: self.items.iter().map(|item| item.to_string()).collect(),
            };
            if (self.visit)(located) {
                return true;
            }
            if let Node::Repeat(repeat) = node {
                for instance in self.tree.instances(&repeat.common.id) {
                    self.prefixes.push(&instance.prefix);
                    self.items.push(&instance.key);
                    let stop = self.node(&instance.root);
                    self.prefixes.pop();
                    self.items.pop();
                    if stop {
                        return true;
                    }
                }
                return false;
            }
            children(node).iter().any(|child| self.node(child))
        })
    }
}

impl BoundTree {
    /// Every node of the document by laid id, Repeat instances included (ids are unique after
    /// resolve). The one index render, hit-test and commands share.
    pub fn index(&self) -> HashMap<&NodeId, &Node> {
        let mut found = HashMap::new();
        self.walk(&mut |located| {
            if let Some(common) = common(located.node) {
                found.insert(&common.id, located.node);
            }
            false
        });
        found
    }

    /// The node with laid id `id`, and where it sits.
    pub fn locate(&self, id: &NodeId) -> Option<Located<'_>> {
        let mut found = None;
        self.walk(&mut |located| {
            let hit = common(located.node).is_some_and(|common| &common.id == id);
            if hit {
                found = Some(located);
            }
            hit
        });
        found
    }

    /// The first node declared as `declared` inside the instances keyed `items` (outermost first).
    pub fn locate_source(&self, declared: &NodeId, items: &[String]) -> Option<Located<'_>> {
        let mut found = None;
        self.walk(&mut |located| {
            let hit = &located.declared == declared && located.items == items;
            if hit {
                found = Some(located);
            }
            hit
        });
        found
    }

    pub(crate) fn session_ids(&self) -> std::collections::HashSet<&NodeId> {
        fn visit<'a>(node: &'a Node, out: &mut std::collections::HashSet<&'a NodeId>) {
            grow(|| {
                if let Some(common) = common(node) {
                    out.insert(&common.id);
                }
                for child in children(node) {
                    visit(child, out);
                }
            })
        }
        let mut out = std::collections::HashSet::new();
        if let Some(overlay) = &self.session_overlay {
            visit(overlay, &mut out);
        }
        out
    }

    fn walk<'a>(&'a self, visit: &mut dyn FnMut(Located<'a>) -> bool) {
        let mut walk = Walk { tree: self, prefixes: Vec::new(), items: Vec::new(), visit };
        if !walk.node(&self.resolved().document().root)
            && let Some(overlay) = &self.session_overlay
        {
            walk.node(overlay);
        }
    }
}

