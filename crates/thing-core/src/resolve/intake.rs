//! The Resolver: per surface, the highest version offered, the last good tree and the composition
//! interests that tree's resolution read. It is handed the changes the frame owner drained and
//! never drains itself. Every re-resolve reads the port again; no composition is cached here. The
//! interests are held through the shared `Ledger`, so the Binder and the Resolver count one
//! subscription per address.

use std::collections::{HashMap, HashSet};

use thing_contract::{DatabaseEntry, SurfaceDocument, Version};

use super::{Limits, ResolvedTree, resolve};
use crate::diagnostic::{Code, Diagnostic};
use crate::port::{Address, Change, Interest, Ledger, Record, StatePort};

/// What the Resolver holds of one surface.
struct Held {
    /// The highest version offered, accepted or refused: the only one resolved again.
    document: SurfaceDocument,
    /// The last tree a resolve produced for a version above every earlier one.
    tree: Option<ResolvedTree>,
    /// The interests of the last resolve, which was of `document`.
    interests: HashSet<Interest>,
    /// Versions already reported stale.
    reported: HashSet<Version>,
}

pub struct Resolver {
    limits: Limits,
    surfaces: HashMap<String, Held>,
}

fn is_surface(address: &Address) -> bool {
    address.schema.as_str() == SurfaceDocument::SCHEMA_NAME
}

impl Resolver {
    pub fn new(limits: Limits) -> Self {
        Self { limits, surfaces: HashMap::new() }
    }

    /// The tree displayed for a surface key: the last good one.
    pub fn tree(&self, surface_key: &str) -> Option<&ResolvedTree> {
        self.surfaces.get(surface_key).and_then(|held| held.tree.as_ref())
    }

    /// One drained change. A surface offer is judged by the version rule; a change at a
    /// composition a held surface read resolves that surface again from its held document.
    pub fn apply(&mut self, change: &Change, port: &mut dyn StatePort, ledger: &mut Ledger) -> Vec<Diagnostic> {
        let address = match change {
            Change::Upsert(entry) => &entry.address,
            Change::Delete(address) => address,
            Change::Refused(refusal) => &refusal.address,
        };
        if is_surface(address) {
            return match change {
                Change::Upsert(entry) => match &entry.record {
                    Record::Surface(document) => self.offer(document, port, ledger),
                    _ => Vec::new(),
                },
                Change::Delete(address) => {
                    // A tombstone: the highest version stays so an older one is not taken again,
                    // but the tree and the interests go.
                    if let Some(held) = self.surfaces.get_mut(address.key.as_str()) {
                        held.tree = None;
                        let released = std::mem::take(&mut held.interests);
                        ledger.diff(port, &released, &HashSet::new());
                    }
                    Vec::new()
                }
                Change::Refused(refusal) => vec![Diagnostic {
                    code: Code::DecodeRefused,
                    surface: address.key.as_str().to_string(),
                    node: None,
                    detail: refusal.detail.clone(),
                }],
            };
        }
        let mut readers: Vec<String> = self
            .surfaces
            .iter()
            .filter(|(_, held)| held.interests.iter().any(|interest| interest.matches(address)))
            .map(|(key, _)| key.clone())
            .collect();
        readers.sort();
        let mut diagnostics = Vec::new();
        for key in readers {
            let document = self.surfaces[&key].document.clone();
            diagnostics.extend(self.resolve_held(&key, document, port, ledger));
        }
        diagnostics
    }

    fn offer(&mut self, document: &SurfaceDocument, port: &mut dyn StatePort, ledger: &mut Ledger) -> Vec<Diagnostic> {
        let key = document.record_key();
        if let Some(held) = self.surfaces.get_mut(&key)
            && document.version <= held.document.version
        {
            return if held.reported.insert(document.version) {
                vec![Diagnostic {
                    code: Code::StaleVersionIgnored,
                    surface: key,
                    node: None,
                    detail: "version at or below the held version, which stays".into(),
                }]
            } else {
                Vec::new()
            };
        }
        self.resolve_held(&key, document.clone(), port, ledger)
    }

    /// Resolve `document` as the highest offered for `key`: a tree replaces the held one, no tree
    /// keeps it. The interests become the reads either way.
    fn resolve_held(&mut self, key: &str, document: SurfaceDocument, port: &mut dyn StatePort, ledger: &mut Ledger) -> Vec<Diagnostic> {
        let resolution = resolve(&document, &*port, &self.limits);
        let interests: HashSet<Interest> = resolution.reads.into_iter().map(Interest::Record).collect();
        let held = self.surfaces.entry(key.to_string()).or_insert_with(|| Held {
            document: document.clone(),
            tree: None,
            interests: HashSet::new(),
            reported: HashSet::new(),
        });
        ledger.diff(port, &held.interests, &interests);
        held.interests = interests;
        held.document = document;
        if let Some(tree) = resolution.tree {
            held.tree = Some(tree);
        }
        resolution.diagnostics
    }
}
