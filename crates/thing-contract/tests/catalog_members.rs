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
fn every_committed_store_carries_the_rows() {
    // Each runtime's committed store, this crate's own included, declares the C# catalog. The Rust
    // reader does not compare member type names when it opens a store, so a drifted name in a
    // store another runtime wrote fails here. A store is copied first: reading it creates a lock
    // file beside it.
    for file in [
        "written-by-rs.cc",
        "written-by-rs-v2.cc",
        "written-by-cs.cc",
        "written-by-cs-v2.cc",
        "written-by-ts.cc",
        "written-by-ts-v2.cc",
    ] {
        let committed = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/thing-contract-parity").join(file);
        let work = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("catalog-members-{file}"));
        std::fs::create_dir_all(&work).unwrap();
        let copy = work.join(file);
        std::fs::copy(committed, &copy).unwrap();
        let catalog = SingleFileMessagePackBackingStore::new(&copy).pull_schema_catalog().unwrap();
        let from_store = sorted(catalog.iter().map(|entry| group(&entry.members)).collect());
        assert_eq!(from_store, tsv_groups(), "{file}");
        let _ = std::fs::remove_dir_all(&work);
    }
}
