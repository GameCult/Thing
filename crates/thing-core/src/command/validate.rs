//! What core will run for a provider's result: the closed effects, judged before any is emitted.
//! A provider decides what to ask; core decides whether it is allowed.

use thing_contract::{CommandId, CommandRef, Effect};

use super::{HostEffect, Live, Resume};
use crate::bind::BoundTree;

/// Whether `url` is absolute with the scheme http or https (ASCII case-insensitive) and a host.
fn web_url(url: &str) -> bool {
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && !rest.starts_with(['/', '?', '#'])
        && !rest.is_empty()
}

/// The effect as data for the host, or why core refuses it. `tree` is the invocation's surface as
/// held now: a resume names a command that surface declares.
pub(super) fn effect(effect: &Effect, tree: Option<&BoundTree>, live: &Live) -> Result<HostEffect, String> {
    match effect {
        Effect::OpenSurface(open) => {
            if open.key.starts_with("thing:surface:") {
                Ok(HostEffect::OpenSurface { key: open.key.clone() })
            } else {
                Err("OpenSurface names a key that is not a surface".into())
            }
        }
        Effect::OpenExternal(open) => {
            if !web_url(&open.url) {
                return Err("OpenExternal names a url that is not absolute http or https".into());
            }
            let CommandRef::Id(resume) = &open.resume else {
                return Err("OpenExternal resumes through a parameter".into());
            };
            let declared = tree.is_some_and(|tree| declares(tree, &resume.id));
            if !declared {
                return Err("OpenExternal resumes a command the surface does not declare".into());
            }
            Ok(HostEffect::OpenExternal {
                url: open.url.clone(),
                resume: Resume {
                    surface_key: live.surface.clone(),
                    command: resume.id.clone(),
                    source: live.source.clone(),
                    items: live.items.clone(),
                },
            })
        }
    }
}

pub(super) fn declares(tree: &BoundTree, command: &CommandId) -> bool {
    tree.resolved().document().commands.iter().any(|decl| &decl.id == command)
}

