use super::*;
use serde_json::{json, Value};

const SUM: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const OTHER_SUM: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

fn file(platform: &str) -> Value {
    json!({"platform": platform, "url": "files/notes-1.2.0.zip", "size": 10, "sha256": SUM})
}

fn sample() -> Value {
    json!({
        "format": 1,
        "id": "example",
        "name": "Example",
        "entries": [{
            "key": "notes",
            "kind": "program",
            "name": "Notes",
            "version": "1.2.0",
            "server": {"min": "0.14.0", "before": "1.0.0"},
            "files": [file("linux-x86_64"), file("any")]
        }]
    })
}

fn read(value: &Value) -> Result<Index, IndexError> {
    Index::from_json(value.to_string().as_bytes())
}

fn index() -> Index {
    read(&sample()).unwrap()
}

/// The sample with `value` at the JSON pointer `at`.
fn with(at: &str, value: Value) -> Value {
    let mut sample = sample();
    let (parent, key) = at.rsplit_once('/').unwrap();
    let parent = sample.pointer_mut(parent).unwrap();
    match parent {
        Value::Array(items) => items[key.parse::<usize>().unwrap()] = value,
        parent => parent[key] = value,
    }
    sample
}

#[test]
fn the_example_of_the_reference_page_reads() {
    let page = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/reference/update-index.md");
    let page = std::fs::read_to_string(page).unwrap().replace('\r', "");
    let example = page
        .split("```json\n")
        .nth(1)
        .and_then(|rest| rest.split("\n```").next())
        .expect("the page has one JSON example");
    let index = Index::from_json(example.as_bytes()).unwrap();
    assert_eq!(
        index.entries.iter().map(|e| e.kind).collect::<Vec<_>>(),
        [EntryKind::Program, EntryKind::App]
    );
    for platform in PLATFORMS {
        assert!(page.contains(&format!("`{platform}`")), "{platform}");
    }
}

#[test]
fn keys_it_does_not_know_are_ignored() {
    let index = read(&with("/entries/0/colour", json!("blue"))).unwrap();
    assert_eq!(index, self::index());
}

#[test]
fn each_rule_refuses_with_the_path_of_the_field() {
    let long = "x".repeat(121);
    let entry = sample()["entries"][0].clone();
    let cases = [
        ("/format", json!(2), "format"),
        ("/id", json!("No"), "id"),
        ("/name", json!(""), "name"),
        ("/names", json!({"pt": "a\u{7}"}), "names.pt"),
        ("/release", json!(""), "release"),
        ("/entries", json!([entry, entry]), "entries[1].key"),
        ("/entries/0/key", json!("../x"), "entries[0].key"),
        ("/entries/0/kind", json!("driver"), "entries[0].kind"),
        ("/entries/0/name", json!(long), "entries[0].name"),
        (
            "/entries/0/description",
            json!("a\nb"),
            "entries[0].description",
        ),
        (
            "/entries/0/descriptions",
            json!({"es": "a\u{202e}"}),
            "entries[0].descriptions.es",
        ),
        (
            "/entries/0/server/before",
            json!("0.14.0"),
            "entries[0].server.before",
        ),
        (
            "/entries/0/page",
            json!("http://example.org/"),
            "entries[0].page",
        ),
        ("/entries/0/files", json!([]), "entries[0].files"),
        (
            "/entries/0/files",
            json!(vec![file("any"); FILES_MAX + 1]),
            "entries[0].files",
        ),
        (
            "/entries/0/files/1/platform",
            json!("linux-x86_64"),
            "entries[0].files[1].platform",
        ),
        (
            "/entries/0/files/0/platform",
            json!("a/b"),
            "entries[0].files[0].platform",
        ),
        (
            "/entries/0/files/0/size",
            json!(0),
            "entries[0].files[0].size",
        ),
        (
            "/entries/0/files/0/sha256",
            json!(&SUM[1..]),
            "entries[0].files[0].sha256",
        ),
        (
            "/entries/0/files/0/sha256",
            json!(SUM.to_uppercase()),
            "entries[0].files[0].sha256",
        ),
    ];
    for (at, value, field) in cases {
        let refused = read(&with(at, value.clone())).unwrap_err();
        assert_eq!(refused.field, field, "{at} {value}: {refused}");
    }
}

#[test]
fn file_addresses_are_https_or_plain_names() {
    for good in [
        "notes.zip",
        "a/b/notes-1.0.0+build.zip",
        "https://example.org/get?file=notes",
        "http://127.0.0.1:9/notes.zip",
        "http://[::1]/notes.zip",
        "http://localhost/notes.zip",
    ] {
        assert!(
            read(&with("/entries/0/files/0/url", json!(good))).is_ok(),
            "{good}"
        );
    }
    for bad in [
        "",
        "../x",
        "a/../x",
        "/x",
        "x/",
        "a//b",
        "./x",
        "a\\b",
        "x?y",
        "x#y",
        "%2e%2e/x",
        "data:text",
        "file:///etc/passwd",
        "ftp://example.org/x",
        "http://192.0.2.10/x",
        "http://localhost.example.org/x",
        "http://127.0.0.1.example.org/x",
        "http://localhost:x/x",
        "https://user@example.org/x",
        "https://user:secret@example.org/x",
    ] {
        let refused = read(&with("/entries/0/files/0/url", json!(bad))).unwrap_err();
        assert_eq!(refused.field, "entries[0].files[0].url", "{bad}");
    }
}

#[test]
fn a_platform_this_build_does_not_know_is_read_and_not_chosen() {
    let index = read(&with("/entries/0/files/1/platform", json!("linux-riscv64"))).unwrap();
    assert!(index.entries[0].file("linux-aarch64").is_none());
}

#[test]
fn too_large_too_many_and_not_json_are_refused() {
    let mut large = sample().to_string().into_bytes();
    large.resize(INDEX_MAX_BYTES + 1, b' ');
    assert_eq!(
        Index::from_json(&large).unwrap_err().rule,
        IndexRule::TooLarge
    );
    large.truncate(INDEX_MAX_BYTES);
    assert!(Index::from_json(&large).is_ok());

    let entry = sample()["entries"][0].clone();
    let entries: Vec<Value> = (0..=ENTRIES_MAX)
        .map(|number| {
            let mut entry = entry.clone();
            entry["key"] = json!(format!("notes-{number}"));
            entry["files"] = json!([file("any")]);
            entry
        })
        .collect();
    let refused = read(&with("/entries", json!(entries))).unwrap_err();
    assert_eq!(
        refused.rule,
        IndexRule::TooMany { max: ENTRIES_MAX },
        "{refused}"
    );

    for bad in ["", "[", "{}", r#"{"format":"1"}"#, r#"{"format":1}"#] {
        let refused = Index::from_json(bad.as_bytes()).unwrap_err();
        assert_eq!(refused.field, "index", "{bad}");
    }
}

#[test]
fn a_successor_never_lowers_a_version_or_changes_its_files() {
    let old = index();
    assert_eq!(old.successor(&old), Ok(()));

    let mut next = old.clone();
    next.entries[0].version = "1.1.9".parse().unwrap();
    let refused = old.successor(&next).unwrap_err();
    assert_eq!(refused.field, "entries[0].version");
    assert!(refused.to_string().contains("notes"), "{refused}");

    let mut next = old.clone();
    next.entries[0].files[0].sha256 = OTHER_SUM.to_string();
    let refused = old.successor(&next).unwrap_err();
    assert_eq!(refused.field, "entries[0].files");
    assert!(refused.to_string().contains("notes"), "{refused}");
    next.entries[0].version = "1.3.0".parse().unwrap();
    assert_eq!(old.successor(&next), Ok(()));

    // A file that only moved, and files listed in another order, are the same.
    let mut next = old.clone();
    next.entries[0].files[0].url = "elsewhere.zip".to_string();
    next.entries[0].files.reverse();
    assert_eq!(old.successor(&next), Ok(()));

    let mut next = old.clone();
    next.entries[0].key = "other".to_string();
    assert_eq!(old.successor(&next), Ok(()), "removed, and another added");
}

#[test]
fn a_range_holds_from_min_up_to_before() {
    let entry = &index().entries[0];
    let fit = |version: &str| entry.fit(&version.parse().unwrap());
    assert_eq!(fit("0.13.9"), Fit::ServerTooOld);
    assert_eq!(fit("0.14.0"), Fit::Fits);
    assert_eq!(fit("0.99.9"), Fit::Fits);
    assert_eq!(fit("1.0.0"), Fit::ServerTooNew);
    let open = ServerRange {
        before: None,
        ..entry.server.clone()
    };
    assert_eq!(open.fit(&"9.0.0".parse().unwrap()), Fit::Fits);
}

#[test]
fn exact_names_the_version_and_the_files() {
    let entry = index().entries[0].clone();
    // The sorted lines, by hand.
    let lines = format!("any 10 {SUM}\nlinux-x86_64 10 {SUM}\n");
    let digest: String = Sha256::digest(lines.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(entry.digest(), digest);
    assert_eq!(entry.exact(), format!("notes:1.2.0@sha256:{digest}"));
    assert_eq!(
        read_exact(&entry.exact()),
        Some(("notes".to_string(), entry.version.clone(), digest))
    );
    for bad in [
        "notes:1.2.0".to_string(),
        format!("Notes:1.2.0@sha256:{SUM}"),
        format!("notes:1.2@sha256:{SUM}"),
        format!("notes@sha256:{SUM}"),
        "notes:1.2.0@sha256:00".to_string(),
    ] {
        assert_eq!(read_exact(&bad), None, "{bad}");
    }
}

#[test]
fn the_file_of_the_platform_is_preferred_to_any() {
    let entry = &index().entries[0];
    assert_eq!(entry.file("linux-x86_64").unwrap().platform, "linux-x86_64");
    assert_eq!(entry.file("android-arm64").unwrap().platform, "any");
}
