//! CultCache single-file stores of contract documents, written under a pinned clock so the
//! bytes are reproducible.

use std::path::{Path, PathBuf};

use cultcache_rs::{CultCache, CultCacheRegistry, DatabaseEntry, SingleFileMessagePackBackingStore};
use thing_contract::ThingContract;

pub const PINNED_CLOCK: &str = "2026-01-01T00:00:00Z";

/// `PINNED_CLOCK` as core is told time: Unix milliseconds.
pub const PINNED_NOW: thing_core::time::Timestamp = thing_core::time::Timestamp(1_767_225_600_000);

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
    // From cultcache-rs 0.4 a cache that attached a store refuses writes until it pulls; the file
    // was just removed, so the pull is empty.
    cache.pull_all_backing_stores().unwrap();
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

/// A fresh directory of its own under the temp directory (process id and a serial), so the lock
/// file a store creates beside its file goes when the directory does.
pub(crate) fn scratch_dir(purpose: &str) -> PathBuf {
    static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let serial = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let work = std::env::temp_dir().join(format!("thing-testkit-{purpose}-{}-{serial}", std::process::id()));
    std::fs::create_dir_all(&work).unwrap();
    work
}

/// The bytes of a scratch single-file store that `fill` filled under the pinned clock. The scratch
/// store and its lock file are removed.
pub fn bytes(fill: impl FnOnce(&mut CultCache)) -> Vec<u8> {
    let work = scratch_dir("write");
    let scratch = work.join("store.cc");
    let mut cache = create(&scratch);
    fill(&mut cache);
    drop(cache);
    let bytes = std::fs::read(&scratch).unwrap();
    let _ = std::fs::remove_dir_all(&work);
    bytes
}

/// The payload the contract writes for `value`, as a store would hold it.
pub fn payload<T: DatabaseEntry>(value: &T) -> Vec<u8> {
    memory().prepare_entry("payload", value).unwrap().0.payload
}
