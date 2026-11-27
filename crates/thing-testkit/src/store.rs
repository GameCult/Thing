//! CultCache single-file stores of contract documents, written under a pinned clock so the
//! bytes are reproducible.

use std::path::Path;

use cultcache_rs::{CultCache, CultCacheRegistry, DatabaseEntry, SingleFileMessagePackBackingStore};
use thing_contract::ThingContract;

pub const PINNED_CLOCK: &str = "2026-01-01T00:00:00Z";

/// A cache with the contract registered and no backing store.
pub fn memory() -> CultCache {
    let mut cache = CultCache::new();
    ThingContract.register_entries(&mut cache).unwrap();
    cache
}

/// An empty cache with the contract registered over a fresh single-file store at `path`.
pub fn create(path: &Path) -> CultCache {
    let _ = std::fs::remove_file(path);
    let mut cache = memory();
    cache.add_generic_backing_store(SingleFileMessagePackBackingStore::new(path)).unwrap();
    cache
}

/// Store `value` under `key` with `stored_at` pinned.
pub fn put_pinned<T: DatabaseEntry>(cache: &mut CultCache, key: &str, value: &T) {
    let (mut envelope, _) = cache.prepare_entry(key, value).unwrap();
    envelope.stored_at = PINNED_CLOCK.into();
    cache.put_envelope::<T>(envelope).unwrap();
}

/// A cache with the contract registered, pulled from the store at `path`.
pub fn open(path: &Path) -> CultCache {
    let mut cache = memory();
    cache.add_generic_backing_store(SingleFileMessagePackBackingStore::new(path)).unwrap();
    cache.pull_all_backing_stores().unwrap();
    cache
}
