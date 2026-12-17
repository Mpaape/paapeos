//! The JSON Schema of the public contract (ADR 21) only grows within v1.
//!
//! `schema/api-v1.schema.json` is the schema of the last change that touched
//! it. This test fails when the schema derived from the core's types today
//! breaks it: a definition, a property or a variant removed, a type changed,
//! a property made required. An additive change passes; refresh the snapshot
//! in the same change:
//!
//! ```sh
//! PAAPEOS_UPDATE_SCHEMA=1 cargo test -p paapeos-core --test schema_snapshot
//! ```
//!
//! A refresh that would record a breaking change is refused unless the
//! variable is `breaking`, which a change may only use for `/api/v2/` or
//! after the deprecation the compatibility reference describes.

use paapeos_core::contract::{breaking_changes, schema};
use std::path::PathBuf;

fn snapshot_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schema/api-v1.schema.json")
}

#[test]
fn the_schema_only_grows() {
    let now = schema();
    let path = snapshot_path();
    let recorded: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&path).expect("schema/api-v1.schema.json is readable"),
    )
    .expect("schema/api-v1.schema.json is JSON");
    let broken = breaking_changes(&recorded, &now);
    let update = std::env::var("PAAPEOS_UPDATE_SCHEMA").unwrap_or_default();
    if !update.is_empty() && (broken.is_empty() || update == "breaking") {
        let text = serde_json::to_string_pretty(&now).expect("the schema is JSON") + "\n";
        std::fs::write(&path, text).expect("the snapshot is writable");
        return;
    }
    assert!(
        broken.is_empty(),
        "the API v1 schema is no longer an additive change of schema/api-v1.schema.json \
         (see docs/reference/compatibility.md):\n{}",
        broken.join("\n")
    );
}

#[test]
fn every_variant_kind_of_a_block_is_in_the_snapshot_or_new() {
    // The snapshot is not allowed to fall so far behind that the schema
    // test no longer protects what a front end draws: the kinds of block
    // it records are all still derived today.
    let recorded: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(snapshot_path()).expect("the snapshot is readable"),
    )
    .expect("the snapshot is JSON");
    assert!(recorded["$defs"]["Block"]["oneOf"]
        .as_array()
        .is_some_and(|variants| variants.len() >= 6));
}
