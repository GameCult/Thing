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

/// What one `apply` did: its diagnostics, and each surface key whose displayed tree it replaced
/// (`true`) or dropped (`false`), sorted by key. A re-resolve that failed keeps its tree and is
/// not listed, so the frame owner never infers a change by comparing trees.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Intake {
    pub diagnostics: Vec<Diagnostic>,
    pub changed: Vec<(String, bool)>,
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

    pub fn clear(&mut self) {
        self.surfaces.clear();
    }

    /// The tree displayed for a surface key: the last good one.
    pub fn tree(&self, surface_key: &str) -> Option<&ResolvedTree> {
        self.surfaces.get(surface_key).and_then(|held| held.tree.as_ref())
    }

    /// Drop a surface the consumer no longer shows: its interests are released and its entry goes
    /// with no tombstone (the consumer leaving is not the provider deleting).
    pub fn forget(&mut self, surface_key: &str, port: &mut dyn StatePort, ledger: &mut Ledger) {
        if let Some(held) = self.surfaces.remove(surface_key) {
            ledger.diff(port, &held.interests, &HashSet::new());
        }
    }

    /// One drained change. A surface offer is judged by the version rule; a change at a
    /// composition a held surface read resolves that surface again from its held document.
    pub fn apply(&mut self, change: &Change, port: &mut dyn StatePort, ledger: &mut Ledger) -> Intake {
        let address = match change {
            Change::Upsert(entry) => &entry.address,
            Change::Delete(address) => address,
            Change::Refused(refusal) => &refusal.address,
        };
        if is_surface(address) {
            return match change {
                Change::Upsert(entry) => match &entry.record {
                    Record::Surface(document) => self.offer(document, port, ledger),
                    _ => Intake::default(),
                },
                Change::Delete(address) => {
                    // A tombstone: the highest version stays so an older one is not taken again,
                    // but the tree and the interests go.
                    let mut changed = Vec::new();
                    if let Some(held) = self.surfaces.get_mut(address.key.as_str()) {
                        if held.tree.take().is_some() {
                            changed.push((address.key.as_str().to_string(), false));
                        }
                        let released = std::mem::take(&mut held.interests);
                        ledger.diff(port, &released, &HashSet::new());
                    }
                    Intake { diagnostics: Vec::new(), changed }
                }
                Change::Refused(refusal) => Intake {
                    diagnostics: vec![Diagnostic {
                        code: Code::DecodeRefused,
                        surface: address.key.as_str().to_string(),
                        node: None,
                        detail: refusal.detail.clone(),
                    }],
                    changed: Vec::new(),
                },
            };
        }
        let mut readers: Vec<String> = self
            .surfaces
            .iter()
            .filter(|(_, held)| held.interests.iter().any(|interest| interest.matches(address)))
            .map(|(key, _)| key.clone())
            .collect();
        readers.sort();
        let mut intake = Intake::default();
        for key in readers {
            let document = self.surfaces[&key].document.clone();
            let (diagnostics, replaced) = self.resolve_held(&key, document, port, ledger);
            intake.diagnostics.extend(diagnostics);
            if replaced {
                intake.changed.push((key, true));
            }
        }
        intake
    }

    fn offer(&mut self, document: &SurfaceDocument, port: &mut dyn StatePort, ledger: &mut Ledger) -> Intake {
        let key = document.record_key();
        if let Some(held) = self.surfaces.get_mut(&key)
            && document.version <= held.document.version
        {
            // A subscribe replays the current record: the same document again is not news.
            let diagnostics = if document.version == held.document.version && *document == held.document {
                Vec::new()
            } else if held.reported.insert(document.version) {
                vec![Diagnostic {
                    code: Code::StaleVersionIgnored,
                    surface: key,
                    node: None,
                    detail: "version at or below the held version, which stays".into(),
                }]
            } else {
                Vec::new()
            };
            return Intake { diagnostics, changed: Vec::new() };
        }
        let (diagnostics, replaced) = self.resolve_held(&key, document.clone(), port, ledger);
        Intake { diagnostics, changed: if replaced { vec![(key, true)] } else { Vec::new() } }
    }

    /// Resolve `document` as the highest offered for `key`: a tree replaces the held one, no tree
    /// keeps it. The interests become the reads either way. The flag is whether a tree replaced
    /// the held one.
    fn resolve_held(&mut self, key: &str, document: SurfaceDocument, port: &mut dyn StatePort, ledger: &mut Ledger) -> (Vec<Diagnostic>, bool) {
        let resolution = resolve(&document, &*port, &self.limits);
        let interests: HashSet<Interest> = resolution.reads.into_iter().map(Interest::Record).collect();
        let replaced = resolution.tree.is_some();
        match self.surfaces.entry(key.to_string()) {
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                let held = entry.get_mut();
                ledger.diff(port, &held.interests, &interests);
                held.interests = interests;
                held.document = document;
                if let Some(tree) = resolution.tree {
                    held.tree = Some(tree);
                }
            }
            std::collections::hash_map::Entry::Vacant(entry) => {
                ledger.diff(port, &HashSet::new(), &interests);
                entry.insert(Held {
                    document,
                    tree: resolution.tree,
                    interests,
                    reported: HashSet::new(),
                });
            }
        }
        (resolution.diagnostics, replaced)
    }
}
