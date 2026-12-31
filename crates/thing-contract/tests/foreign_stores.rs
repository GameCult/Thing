//! Historical v1 and v2 stores and live v3 stores written by the other two runtimes.
//! `written-by-{cs,ts}.cc` (v1) and `written-by-{cs,ts}-v2.cc` (v2) are preserved read-only:
//! v3 `SurfaceDocument` and `CompositionDocument` reject their older `schemaVersion` and wire
//! shapes, while unchanged `CommandInvocation`, `CommandResult`, and `AssetCatalog` decode
//! identically to their goldens. `written-by-{cs,ts}-v3.cc` must open cleanly to all five v3
//! records. The file is copied first: reading a store creates a lock file beside it.

use std::fmt::Debug;
use std::path::PathBuf;

use cultcache_rs::{DatabaseEntry, SingleFileMessagePackBackingStore, resolve_schema_entry};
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

fn assert_historical_store_refusal(
    cache: &cultcache_rs::CultCache,
    copy: &std::path::Path,
    expected_surface_version: &str,
    expected_composition_version: &str,
) {
    let catalog = SingleFileMessagePackBackingStore::new(copy).pull_schema_catalog().unwrap();
    let find_entry = |schema_id: &str| {
        resolve_schema_entry(&catalog, schema_id)
            .or_else(|| catalog.iter().find(|e| e.schema_name == schema_id))
            .unwrap_or_else(|| panic!("historical catalog entry for {schema_id}"))
    };
    let surf_entry = find_entry(SurfaceDocument::TYPE);
    assert_eq!(surf_entry.schema_version, expected_surface_version);
    assert_ne!(surf_entry.schema_version, SurfaceDocument::schema_version());
    let comp_entry = find_entry(CompositionDocument::TYPE);
    assert_eq!(comp_entry.schema_version, expected_composition_version);
    assert_ne!(comp_entry.schema_version, CompositionDocument::schema_version());

    let surf_err = format!("{:#}", cache.get_all_with_keys::<SurfaceDocument>().unwrap_err());
    assert!(
        surf_err.contains("gamecult.thing.surface")
            && (surf_err.contains("MessagePack") || surf_err.contains("missing field"))
            && !surf_err.contains("All arms"),
        "historical surface must be refused naming kind without echoing title: {surf_err}"
    );
    let comp_err = format!("{:#}", cache.get_all_with_keys::<CompositionDocument>().unwrap_err());
    assert!(
        comp_err.contains("gamecult.thing.composition")
            && (comp_err.contains("MessagePack") || comp_err.contains("missing field"))
            && !comp_err.contains("All arms"),
        "historical composition must be refused naming kind without echoing payload: {comp_err}"
    );
    assert_record::<CommandInvocation>(cache, "thing:invocation:3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b", "invocation-all-inputs");
    assert_record::<CommandResult>(cache, "thing:result:3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b.1", "result-pending");
    assert_record::<AssetCatalog>(cache, "thing:asset_catalog:provider.a.icons", "asset-catalog");
    assert_eq!(cache.snapshot().len(), 5, "no record beyond the five");
}

fn assert_v3_store_compatibility(cache: &cultcache_rs::CultCache, copy: &std::path::Path) {
    let catalog = SingleFileMessagePackBackingStore::new(copy).pull_schema_catalog().unwrap();
    let find_entry = |schema_id: &str| {
        resolve_schema_entry(&catalog, schema_id)
            .or_else(|| catalog.iter().find(|e| e.schema_name == schema_id))
            .unwrap_or_else(|| panic!("v3 catalog entry for {schema_id}"))
    };
    let surf_entry = find_entry(SurfaceDocument::TYPE);
    assert_eq!(surf_entry.schema_version, SurfaceDocument::schema_version());
    let comp_entry = find_entry(CompositionDocument::TYPE);
    assert_eq!(comp_entry.schema_version, CompositionDocument::schema_version());

    assert_record::<SurfaceDocument>(cache, "thing:surface:provider.a.main", "surface-v3-all-arms");
    assert_record::<CompositionDocument>(cache, "thing:composition:provider.a.panel.v3", "composition-v3-all-params");
    assert_record::<CommandInvocation>(cache, "thing:invocation:3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b", "invocation-all-inputs");
    assert_record::<CommandResult>(cache, "thing:result:3f2b8c1e-5d44-4a6b-9a07-1c2d3e4f5a6b.1", "result-pending");
    assert_record::<AssetCatalog>(cache, "thing:asset_catalog:provider.a.icons", "asset-catalog");
    assert_eq!(cache.snapshot().len(), 5, "no record beyond the five");
}

fn open_foreign_historical(file: &str, surface_version: &str, composition_version: &str) {
    let copy = scratch("foreign-hist", &std::fs::read(parity_dir().join(file)).unwrap());
    assert_historical_store_refusal(&store::open(&copy), &copy, surface_version, composition_version);
    let _ = std::fs::remove_dir_all(copy.parent().unwrap());
}

fn open_foreign_v3(file: &str) {
    let copy = scratch("foreign-v3", &std::fs::read(parity_dir().join(file)).unwrap());
    assert_v3_store_compatibility(&store::open(&copy), &copy);
    let _ = std::fs::remove_dir_all(copy.parent().unwrap());
}

#[test]
fn the_v1_store_csharp_wrote_is_refused_for_surface_and_composition() {
    open_foreign_historical("written-by-cs.cc", "gamecult.thing.surface.v1", "gamecult.thing.composition.v1");
}

#[test]
fn the_v1_store_typescript_wrote_is_refused_for_surface_and_composition() {
    open_foreign_historical("written-by-ts.cc", "gamecult.thing.surface.v1", "gamecult.thing.composition.v1");
}

#[test]
fn the_v2_store_csharp_wrote_is_refused_for_surface_and_composition() {
    open_foreign_historical("written-by-cs-v2.cc", "gamecult.thing.surface.v2", "gamecult.thing.composition.v2");
}

#[test]
fn the_v2_store_typescript_wrote_is_refused_for_surface_and_composition() {
    open_foreign_historical("written-by-ts-v2.cc", "gamecult.thing.surface.v2", "gamecult.thing.composition.v2");
}

#[test]
fn the_v3_store_csharp_wrote_opens_to_five_records_that_re_encode_to_the_goldens() {
    open_foreign_v3("written-by-cs-v3.cc");
}

#[test]
fn the_v3_store_typescript_wrote_opens_to_five_records_that_re_encode_to_the_goldens() {
    open_foreign_v3("written-by-ts-v3.cc");
}
