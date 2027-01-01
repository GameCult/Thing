//! Resolve: the pure expansion of a surface document into a tree with no composition left in it.
//! This is the only code that reads Thing Script structure (Use, Param, CommandRef, node ids).
//! It reads compositions through `StatePort::read` and `thing.std` from a compiled-in table,
//! holds no state, subscribes to nothing and never drains; `Resolver` is the stateful half.

mod expand;
mod intake;
pub mod std;
mod validate;

use thing_contract::{CharKey, ShortcutKey, ShortcutKeyChar, SurfaceDocument};

pub use intake::{Intake, Resolver};

/// Canonicalize a `ShortcutKey` for collision detection and runtime key matching:
/// ASCII-lowercase `ShortcutKey::Char` so `'z'` and `'Z'` share one key identity.
pub(crate) fn canonical_shortcut_key(key: &ShortcutKey) -> ShortcutKey {
    match key {
        ShortcutKey::Char(ch) => ShortcutKey::Char(ShortcutKeyChar {
            ch: CharKey::try_new(ch.ch.as_str().to_ascii_lowercase())
                .expect("ASCII-lowercasing a valid CharKey remains a single non-control non-space scalar"),
        }),
        other => other.clone(),
    }
}

use crate::diagnostic::{Code, Diagnostic};
use crate::port::{Address, StatePort};

/// Stack left below which recursion moves to a fresh segment, and the segment's size: the values
/// cultcache-rs uses for decode. Every recursion over a tree runs through `grow`, so a tree as deep
/// as `STACK_BOUND` resolves on a default thread.
#[cfg(not(target_arch = "wasm32"))]
const RED_ZONE: usize = 1536 * 1024;
#[cfg(not(target_arch = "wasm32"))]
const SEGMENT: usize = 4 * 1024 * 1024;

/// Runs one recursive step with room for the next, growing the stack when it is nearly spent.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn grow<R>(step: impl FnOnce() -> R) -> R {
    stacker::maybe_grow(RED_ZONE, SEGMENT, step)
}

/// Pass-through on wasm32 where linear memory stack cannot be swapped via psm.
#[cfg(target_arch = "wasm32")]
pub(crate) fn grow<R>(step: impl FnOnce() -> R) -> R {
    step()
}

/// The bounds of one expansion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Compositions nested in one another; a Use deeper than this is a placeholder.
    pub max_use_depth: usize,
    /// The contract's decode bound; a deeper expanded tree is refused.
    pub max_tree_depth: usize,
    /// Nodes in the expanded tree; more is refused.
    pub max_nodes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_use_depth: 32, max_tree_depth: 256, max_nodes: 65_536 }
    }
}

/// A surface document expanded: no Param of any kind remains, every command is declared, every
/// state reference names its provider, node ids are unique, and a Use remains only as a
/// placeholder leaf (its arguments emptied) beside a diagnostic. Only `resolve` builds one.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedTree {
    document: SurfaceDocument,
}

impl ResolvedTree {
    pub fn document(&self) -> &SurfaceDocument {
        &self.document
    }

    #[cfg(test)]
    pub(crate) fn from_document_unchecked(document: SurfaceDocument) -> Self {
        Self { document }
    }
}

/// What one expansion found. `tree` is `None` when a fault refuses the whole document.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolution {
    pub tree: Option<ResolvedTree>,
    /// Expansion faults in expansion pre-order, then the finished tree's faults (duplicate ids, depth)
    /// in tree pre-order.
    pub diagnostics: Vec<Diagnostic>,
    /// Every non-std composition address consulted, whether present, absent or refused, once each, ordered
    /// by provider, schema and key.
    pub reads: Vec<Address>,
}

pub fn resolve(document: &SurfaceDocument, port: &dyn StatePort, limits: &Limits) -> Resolution {
    let mut expander = expand::Expander::new(document, port, limits);
    let root = match expander.root(&document.root) {
        Ok(root) => Some(root),
        Err(expand::Fault::Limit(detail)) => {
            expander.diag(Code::ExpansionLimit, None, detail);
            None
        }
        Err(expand::Fault::Stack(detail)) => {
            expander.diag(Code::TooDeepToResolve, None, detail);
            None
        }
        Err(expand::Fault::Invalid(detail)) => {
            expander.diag(Code::CompositionInvalid, None, detail);
            None
        }
    };
    let mut diagnostics = ::std::mem::take(&mut expander.diagnostics);
    let mut reads: Vec<Address> = ::std::mem::take(&mut expander.reads).into_iter().collect();
    reads.sort_by(|a, b| (&a.provider, &a.schema, &a.key).cmp(&(&b.provider, &b.schema, &b.key)));
    let tree = root.and_then(|root| {
        diagnostics.extend(validate::check(
            &root,
            &document.commands,
            &document.shortcuts,
            document.styles.as_deref(),
            limits,
            &document.record_key(),
        ));
        let refused = diagnostics.iter().any(|diagnostic| diagnostic.code.refuses_document());
        if refused {
            expand::drop_nodes_iteratively(vec![root]);
            return None;
        }
        // Field by field: `..document.clone()` would clone the whole input tree to discard it.
        Some(ResolvedTree {
            document: SurfaceDocument {
                provider_id: document.provider_id.clone(),
                label: document.label.clone(),
                version: document.version,
                title: document.title.clone(),
                root,
                commands: document.commands.clone(),
                shortcuts: document.shortcuts.clone(),
                styles: document.styles.clone(),
            },
        })
    });
    Resolution { tree, diagnostics, reads }
}
