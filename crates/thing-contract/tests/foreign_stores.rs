//! The stores the other two runtimes wrote. `written-by-cs.cc` and `written-by-ts.cc` in
//! `tests/thing-contract-parity` are read here, never written: each opens to exactly the five
//! records, each re-encodes to its value golden, and each sits under the key the other runtimes
//! key it by. The file is copied first: reading a store creates a lock file beside it.

use std::fmt::Debug;
use std::path::PathBuf;

use cultcache_rs::DatabaseEntry;
use thing_contract::*;
use thing_testkit::{golden, store};

fn parity_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/thing-contract-parity")
}

fn goldens_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens")
}

fn scratch(purpose: &str, bytes: &[u8]) -> PathBuf {
    static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let serial = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let work = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("foreign-{purpose}-{serial}"));
    std::fs::create_dir_all(&work).unwrap();
    let copy = work.join("store.cc");
    std::fs::write(&copy, bytes).unwrap();
    copy
}

fn assert_record<T: DatabaseEntry + Debug>(cache: &cultcache_rs::CultCache, key: &str, golden_name: &str) {
    let records = cache.get_all_with_keys::<T>().unwrap();
    assert_eq!(records.len(), 1, "{golden_name}: one record of the kind");
    let (found, value) = &records[0];
    assert_eq!(found, key, "{golden_name}: keyed as the other runtimes key it");
    let expected = golden::read(&goldens_dir(), &format!("{golden_name}.bin"));
    assert_eq!(rmp_serde::to_vec(value).unwrap(), expected, "{golden_name}: re-encodes to its golden");
}

fn assert_v1_store_compatibility(cache: &cultcache_rs::CultCache) {
    assert!(cache.get_all_with_keys::<SurfaceDocument>().is_err(), "v1 surface must be refused by v2 contract");
    assert!(
        cache.get_all_with_keys::<CompositionDocument>().is_err(),
        "v1 composition must be refused by v2 contract"
    );
    assert_record::<CommandInvocation>(cache, "thing:invocation:3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b", "invocation-all-inputs");
    assert_record::<CommandResult>(cache, "thing:result:3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b.1", "result-pending");
    assert_record::<AssetCatalog>(cache, "thing:asset_catalog:provider.a.icons", "asset-catalog");
    assert_eq!(cache.snapshot().len(), 5, "no record beyond the five");
}

fn open_foreign(file: &str) {
    let copy = scratch("foreign", &std::fs::read(parity_dir().join(file)).unwrap());
    assert_v1_store_compatibility(&store::open(&copy));
    let _ = std::fs::remove_dir_all(copy.parent().unwrap());
}

#[test]
fn the_store_csharp_wrote_opens_to_five_records_that_re_encode_to_the_goldens() {
    open_foreign("written-by-cs.cc");
}

#[test]
fn the_store_typescript_wrote_opens_to_five_records_that_re_encode_to_the_goldens() {
    open_foreign("written-by-ts.cc");
}
