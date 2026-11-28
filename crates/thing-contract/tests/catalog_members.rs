//! The catalog rows the five document kinds publish are the rows the C# package declares:
//! `tests/thing-contract-parity/catalog-members.tsv`, which NameSetTests (C#) and parity.test.ts
//! (TypeScript) are held to as well. Schema ids differ by writer, so the comparison is by group,
//! as `catalogGroups` in parity.test.ts makes it.

use std::path::PathBuf;

use cultcache_rs::{DatabaseEntry, SchemaCatalogMember, SingleFileMessagePackBackingStore};
use thing_contract::*;

fn tsv_groups() -> Vec<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/thing-contract-parity/catalog-members.tsv");
    let text = std::fs::read_to_string(path).unwrap();
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for row in text.lines().filter(|line| !line.trim().is_empty()) {
        let (schema, rest) = row.split_once('\t').unwrap();
        match groups.iter_mut().find(|(id, _)| id == schema) {
            Some((_, rows)) => rows.push(rest.to_string()),
            None => groups.push((schema.to_string(), vec![rest.to_string()])),
        }
    }
    sorted(groups.into_iter().map(|(_, rows)| rows.join("\n")).collect())
}

fn group(members: &[SchemaCatalogMember]) -> String {
    members.iter().map(|m| format!("{}\t{}\t{}", m.slot, m.member_name, m.type_name)).collect::<Vec<_>>().join("\n")
}

fn sorted(mut groups: Vec<String>) -> Vec<String> {
    groups.sort();
    groups
}

#[test]
fn rows_equal_the_csharp_file() {
    let mine = sorted(vec![
        group(&SurfaceDocument::schema_members()),
        group(&CompositionDocument::schema_members()),
        group(&CommandInvocation::schema_members()),
        group(&CommandResult::schema_members()),
        group(&AssetCatalog::schema_members()),
    ]);
    assert_eq!(mine, tsv_groups());
}

#[test]
fn the_written_store_carries_the_rows() {
    // goldens.rs writes a store of one record per kind and compares it byte for byte with the
    // committed surface.cc, so the committed file's catalog is the catalog the crate writes. It is
    // copied first: reading a store creates a lock file beside it.
    let committed = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/surface.cc");
    let work = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("catalog-members");
    std::fs::create_dir_all(&work).unwrap();
    let copy = work.join("surface.cc");
    std::fs::copy(committed, &copy).unwrap();
    let catalog = SingleFileMessagePackBackingStore::new(&copy).pull_schema_catalog().unwrap();
    let from_store = sorted(catalog.iter().map(|entry| group(&entry.members)).collect());
    assert_eq!(from_store, tsv_groups());
    let _ = std::fs::remove_dir_all(&work);
}
