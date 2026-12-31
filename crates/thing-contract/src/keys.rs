//! Canonical record key builders and parsers.

use crate::generated::domain::{Segment, Seq, Version};

pub fn surface_key(provider_id: &str, label: &Segment) -> String {
    format!("thing:surface:{provider_id}.{}", label.as_str())
}

/// Inverse of [`surface_key`]: extracts the non-empty, non-whitespace provider id from
/// `thing:surface:<provider>.<label>`.
pub fn provider_of_surface_key(key: &str) -> Option<&str> {
    let rest = key.strip_prefix("thing:surface:")?;
    let (provider, label) = rest.rsplit_once('.')?;
    (!provider.trim().is_empty() && !label.trim().is_empty()).then_some(provider)
}

pub fn composition_key(publisher: &str, name: &Segment, version: Version) -> String {
    format!("thing:composition:{publisher}.{}.v{}", name.as_str(), version.get())
}

pub fn invocation_key(invocation_id: &str) -> String {
    format!("thing:invocation:{invocation_id}")
}

pub fn result_key(invocation_id: &str, seq: Seq) -> String {
    format!("thing:result:{invocation_id}.{}", seq.get())
}

pub fn asset_catalog_key(provider_id: &str, catalog_id: &Segment) -> String {
    format!("thing:asset_catalog:{provider_id}.{}", catalog_id.as_str())
}
