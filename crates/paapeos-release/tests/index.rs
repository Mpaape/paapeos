//! The project's update index, as a release writes it (ADR 59).

use paapeos_core::updates::index::{Entry, EntryKind, Index, PLATFORMS};
use paapeos_release::index::{write, AppManifest, Inputs, ReleaseFile, Written};
use std::path::{Path, PathBuf};
use std::process::Command;

/// What release 0.12.0 published. Its Debian packages were listed twice in
/// `SHA256SUMS`: the tool reads the files, not that list.
const RELEASE_0_12_0: [&str; 24] = [
    "config.example.toml",
    "paaped-amd64",
    "paaped-arm64",
    "paapeos-0.12.0-aarch64-apple-darwin.tar.gz",
    "paapeos-0.12.0-aarch64-unknown-linux-musl.tar.gz",
    "paapeos-0.12.0-x86_64-apple-darwin.tar.gz",
    "paapeos-0.12.0-x86_64-pc-windows-msvc.zip",
    "paapeos-0.12.0-x86_64-unknown-linux-musl.tar.gz",
    "paapeos-agent-0.12.0-aarch64-apple-darwin.tar.gz",
    "paapeos-agent-0.12.0-aarch64-unknown-linux-musl.tar.gz",
    "paapeos-agent-0.12.0-x86_64-apple-darwin.tar.gz",
    "paapeos-agent-0.12.0-x86_64-pc-windows-msvc.zip",
    "paapeos-agent-0.12.0-x86_64-unknown-linux-musl.tar.gz",
    "paapeos-agent_0.12.0_amd64.deb",
    "paapeos-agent_0.12.0_arm64.deb",
    "paapeos-image-0.12.0-amd64.tar",
    "paapeos-image-0.12.0-arm64.tar",
    "paapeos-server_0.12.0_amd64.deb",
    "paapeos-server_0.12.0_arm64.deb",
    "paapeos_0.12.0_amd64.deb",
    "paapeos_0.12.0_arm64.deb",
    "SHA256SUMS",
    "SHA256SUMS.sigstore.json",
    "image-digest.txt",
];

fn android(version: &str) -> [String; 2] {
    ["arm64-v8a", "x86_64"].map(|abi| format!("paapeos-android-{version}-{abi}.apk"))
}

/// A file whose contents are its name.
fn file(name: &str) -> ReleaseFile {
    ReleaseFile::new(name, name.as_bytes())
}

/// The files of a release at `version`, those of 0.12.0 renamed.
fn files(version: &str) -> Vec<ReleaseFile> {
    RELEASE_0_12_0
        .iter()
        .map(|name| file(&name.replace("0.12.0", version)))
        .chain(android(version).iter().map(|name| file(name)))
        .collect()
}

fn manifest(version: &str, requirement: &str, name: &str) -> AppManifest {
    AppManifest {
        path: "apps/router/paapeos-app.toml".to_string(),
        text: format!(
            "manifest_version = 1\n[app]\nid = \"router\"\nversion = \"{version}\"\n\
             name = \"{name}\"\nsummary = \"The router's page.\"\nsection = \"network\"\n\
             icon = \"router\"\nlevels = [\"shortcut\"]\n{requirement}\
             [entry]\nkind = \"link\"\nurl = \"http://192.0.2.1/\"\n"
        ),
    }
}

fn release(
    version: &str,
    files: &[ReleaseFile],
    apps: &[AppManifest],
    previous: Option<&Index>,
) -> Result<Written, String> {
    write(&Inputs {
        version,
        tag: &format!("v{version}"),
        repository: "owner/paapeos",
        files,
        apps,
        previous,
    })
}

fn entry<'a>(index: &'a Index, key: &str) -> &'a Entry {
    index.entry(key).unwrap_or_else(|| panic!("no entry {key}"))
}

fn keys(index: &Index) -> Vec<&str> {
    index.entries.iter().map(|e| e.key.as_str()).collect()
}

/// The text of the entry `key` as `index.json` holds it.
fn text(written: &Written, key: &str) -> String {
    let marker = format!("\"key\": \"{key}\"");
    let start = written.json.find(&marker).expect("the entry is written");
    let rest = &written.json[start..];
    let end = rest.find("\n    }").expect("the entry ends");
    rest[..end].to_string()
}

#[test]
fn a_first_release_lists_every_program_it_has_files_of() {
    let written = release("0.12.0", &files("0.12.0"), &[], None).unwrap();
    let index = Index::from_json(written.json.as_bytes()).unwrap();
    assert_eq!(index, written.index);
    assert_eq!(
        (index.id.as_str(), index.name.as_str()),
        ("paapeos", "paapeOS")
    );
    assert_eq!(index.release.as_deref(), Some("v0.12.0"));
    assert_eq!(keys(&index), ["server", "command", "agent", "android"]);
    assert!(written.files.is_empty());

    let platforms = |key: &str| {
        entry(&index, key)
            .files
            .iter()
            .map(|f| f.platform.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(platforms("server"), ["linux-aarch64", "linux-x86_64"]);
    for key in ["command", "agent"] {
        assert_eq!(
            platforms(key),
            [
                "linux-aarch64",
                "linux-x86_64",
                "macos-aarch64",
                "macos-x86_64",
                "windows-x86_64"
            ]
        );
    }
    assert_eq!(platforms("android"), ["android-arm64", "android-x86_64"]);

    // Each file has the address, size and sum of the file it names.
    let mut listed = 0;
    for entry in &index.entries {
        assert_eq!(entry.kind, EntryKind::Program);
        assert_eq!(entry.version.to_string(), "0.12.0");
        assert_eq!(entry.server.min.to_string(), "0.12.0");
        assert_eq!(entry.server.before, None);
        assert_eq!(
            entry.page.as_deref(),
            Some("https://github.com/owner/paapeos/releases/tag/v0.12.0")
        );
        assert!(entry.names.es.is_some() && entry.names.pt.is_some());
        for listed_file in &entry.files {
            let name = listed_file
                .url
                .strip_prefix("https://github.com/owner/paapeos/releases/download/v0.12.0/")
                .expect("an address under the release");
            assert_eq!(listed_file.size, name.len() as u64);
            assert_eq!(listed_file.sha256, file(name).sha256);
            assert!(!name.ends_with(".deb") && !name.ends_with(".tar"), "{name}");
            listed += 1;
        }
    }
    assert_eq!(listed, 2 + 5 + 5 + 2);
}

#[test]
fn the_other_targets_have_their_platforms() {
    let names = [
        "paapeos-agent-0.14.0-aarch64-linux-android.tar.gz",
        "paapeos-desktop-0.14.0-x86_64-unknown-linux-gnu.tar.gz",
        "paapeos-desktop-0.14.0-x86_64-pc-windows-msvc.zip",
        "paapeos-desktop-0.14.0-x86_64-pc-windows-msvc.msi",
        "paapeos-desktop-0.14.0-x86_64.msi",
        "paapeos-0.14.0-riscv64gc-unknown-linux-musl.tar.gz",
        "paapeos-repositories-0.14.0.tar.gz",
    ];
    let index = release("0.14.0", &names.map(file), &[], None)
        .unwrap()
        .index;
    assert_eq!(keys(&index), ["agent", "desktop"]);
    assert_eq!(entry(&index, "agent").files[0].platform, "android-arm64");
    let desktop: Vec<&str> = entry(&index, "desktop")
        .files
        .iter()
        .map(|f| f.platform.as_str())
        .collect();
    assert_eq!(desktop, ["linux-x86_64", "windows-x86_64"]);
}

#[test]
fn the_television_has_two_programs_and_the_phone_neither() {
    let names = [
        "paapeos-android-0.14.0-arm64-v8a.apk",
        "paapeos-android-tv-0.14.0.apk",
        "paapeos-tv-module-0.14.0.zip",
        // Of another version, or not signed.
        "paapeos-android-tv-0.13.0.apk",
        "paapeos-android-tv-0.14.0-unsigned.apk",
    ];
    let index = release("0.14.0", &names.map(file), &[], None)
        .unwrap()
        .index;
    assert_eq!(keys(&index), ["android", "android-tv", "tv-module"]);
    for (key, platform, name) in [
        ("android", "android-arm64", names[0]),
        ("android-tv", "android-tv", names[1]),
        ("tv-module", "television", names[2]),
    ] {
        let files = &entry(&index, key).files;
        assert_eq!(files.len(), 1, "{key}");
        assert_eq!(files[0].platform, platform);
        assert!(files[0].url.ends_with(&format!("/v0.14.0/{name}")));
        assert!(PLATFORMS.contains(&platform), "{platform}");
    }
    // The phone's client alone has no television in it.
    let phone = android_files("0.14.1");
    let next = alone("0.14.1", &phone, &[], Some(&index)).unwrap().index;
    assert_eq!(entry(&next, "android-tv").version.to_string(), "0.14.0");
    let mut both = phone;
    both.push(file("paapeos-android-tv-0.14.1.apk"));
    let why = alone("0.14.1", &both, &[], Some(&index)).unwrap_err();
    assert!(why.contains("files of android-tv"), "{why}");
}

#[test]
fn a_patch_works_with_its_minor_and_a_first_candidate_with_itself() {
    for (version, min) in [
        ("0.14.2", "0.14.0"),
        ("0.14.0-rc.1", "0.14.0-rc.1"),
        ("0.14.1-rc.1", "0.14.0"),
    ] {
        let written = release(version, &files(version), &[], None).unwrap();
        assert_eq!(
            entry(&written.index, "server").server.min.to_string(),
            min,
            "{version}"
        );
    }
}

#[test]
fn a_program_without_files_keeps_its_entry() {
    let first = release("0.14.0", &files("0.14.0"), &[], None).unwrap();
    let without: Vec<ReleaseFile> = files("0.15.0")
        .into_iter()
        .filter(|file| !file.name.ends_with(".apk"))
        .collect();
    let next = release("0.15.0", &without, &[], Some(&first.index)).unwrap();
    assert_eq!(text(&next, "android"), text(&first, "android"));
    assert_eq!(entry(&next.index, "server").version.to_string(), "0.15.0");
}

#[test]
fn a_release_without_macos_lists_no_platform_of_it() {
    let first = release("0.14.0", &files("0.14.0"), &[], None).unwrap();
    let without: Vec<ReleaseFile> = files("0.15.0")
        .into_iter()
        .filter(|file| !file.name.contains("-apple-darwin"))
        .collect();
    let next = release("0.15.0", &without, &[], Some(&first.index)).unwrap();
    for key in ["command", "agent"] {
        let entry = entry(&next.index, key);
        assert_eq!(entry.version.to_string(), "0.15.0");
        assert!(!entry.files.is_empty());
        for file in &entry.files {
            assert!(!file.platform.starts_with("macos"), "{key}: {file:?}");
            assert!(file.url.contains("/v0.15.0/"), "{key}: {file:?}");
        }
    }
}

#[test]
fn an_app_keeps_its_file_until_its_version_changes() {
    let requirement = "paapeos = \">=0.10.0, <0.13\"\n";
    let apps = [manifest("1.0.0", requirement, "Router")];
    let first = release("0.14.0", &files("0.14.0"), &apps, None).unwrap();
    let router = entry(&first.index, "router");
    assert_eq!(router.kind, EntryKind::App);
    assert_eq!(router.name, "Router");
    assert_eq!(router.description, "The router's page.");
    assert_eq!(router.server.min.to_string(), "0.10.0");
    assert_eq!(router.server.before.as_ref().unwrap().to_string(), "0.13.0");
    assert_eq!(router.files[0].platform, "any");
    assert_eq!(
        router.files[0].url,
        "https://github.com/owner/paapeos/releases/download/v0.14.0/app-router-1.0.0.toml"
    );
    assert_eq!(first.files.len(), 1);
    assert_eq!(first.files[0].name, "app-router-1.0.0.toml");
    assert_eq!(first.files[0].text, apps[0].text);

    // The same manifest: the same entry, and nothing to publish.
    let next = release("0.15.0", &files("0.15.0"), &apps, Some(&first.index)).unwrap();
    assert_eq!(text(&next, "router"), text(&first, "router"));
    assert!(next.files.is_empty());

    // Other contents under the same version.
    let changed = [manifest("1.0.0", requirement, "Gateway")];
    let refused = release("0.15.0", &files("0.15.0"), &changed, Some(&first.index)).unwrap_err();
    assert!(
        refused.contains("apps/router/paapeos-app.toml"),
        "{refused}"
    );
    assert!(refused.contains("raise app.version"), "{refused}");

    let raised = [manifest("1.0.1", "", "Gateway")];
    let next = release("0.15.0", &files("0.15.0"), &raised, Some(&first.index)).unwrap();
    assert_eq!(entry(&next.index, "router").server.min.to_string(), "0.0.0");
    assert_eq!(next.files[0].name, "app-router-1.0.1.toml");
}

#[test]
fn a_requirement_an_index_cannot_say_is_refused() {
    for requirement in [">0.10", "=0.14.0", "<1.0", ">=0.10, <=0.14"] {
        let apps = [manifest(
            "1.0.0",
            &format!("paapeos = \"{requirement}\"\n"),
            "Router",
        )];
        let refused = release("0.14.0", &files("0.14.0"), &apps, None).unwrap_err();
        assert!(
            refused.contains("apps/router/paapeos-app.toml: app.paapeos"),
            "{refused}"
        );
    }
}

#[test]
fn nothing_goes_down_or_changes_under_its_version() {
    let apps = [manifest("1.1.0", "", "Router")];
    let first = release("0.14.0", &files("0.14.0"), &apps, None).unwrap();

    let older = release("0.13.0", &files("0.13.0"), &apps, Some(&first.index)).unwrap_err();
    assert!(older.contains("lower than 0.14.0"), "{older}");

    let lowered = [manifest("1.0.0", "", "Router")];
    let refused = release("0.15.0", &files("0.15.0"), &lowered, Some(&first.index)).unwrap_err();
    assert!(
        refused.contains("of router is lower than 1.1.0"),
        "{refused}"
    );

    let mut rebuilt = files("0.14.0");
    for file in &mut rebuilt {
        file.size += 1;
    }
    let refused = release("0.14.0", &rebuilt, &apps, Some(&first.index)).unwrap_err();
    assert!(refused.contains("need a higher version"), "{refused}");
}

/// A directory of this test's own, empty.
fn scratch(name: &str) -> PathBuf {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

fn run(root: &Path, version: &str, previous: Option<&Path>, out: &str) -> Index {
    let dist = root.join(format!("dist-{version}"));
    std::fs::create_dir_all(&dist).unwrap();
    for file in files(version) {
        std::fs::write(dist.join(&file.name), &file.name).unwrap();
    }
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut command = Command::new(env!("CARGO_BIN_EXE_paapeos-index"));
    command
        .args(["--release", version, "--tag", &format!("v{version}")])
        .args(["--repository", "owner/paapeos"])
        .arg("--dist")
        .arg(&dist)
        .arg("--apps")
        .arg(examples.join("widgets"))
        .arg("--apps")
        .arg(examples.join("apps"))
        .arg("--out")
        .arg(root.join(out));
    if let Some(previous) = previous {
        command.arg("--previous").arg(previous);
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Index::from_json(&std::fs::read(root.join(out).join("index.json")).unwrap()).unwrap()
}

#[test]
fn the_program_writes_the_index_and_the_manifests_of_the_examples() {
    let root = scratch("paapeos-index");
    let first = run(&root, "0.14.0", None, "first");
    let apps: Vec<&Entry> = first
        .entries
        .iter()
        .filter(|entry| entry.kind == EntryKind::App)
        .collect();
    assert!(apps.len() >= 4, "{:?}", keys(&first));
    for app in &apps {
        let name = format!("app-{}-{}.toml", app.key, app.version);
        let written = std::fs::read(root.join("first").join(&name)).unwrap();
        assert_eq!(ReleaseFile::new(name, &written).sha256, app.files[0].sha256);
    }

    // The next release publishes no manifest that did not change.
    let previous = root.join("first/index.json");
    let next = run(&root, "0.15.0", Some(&previous), "next");
    assert_eq!(keys(&next), keys(&first));
    let written: Vec<String> = std::fs::read_dir(root.join("next"))
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(written, ["index.json"]);
}

/// What the job that signs leaves for a release of the Android client.
fn android_files(version: &str) -> Vec<ReleaseFile> {
    let mut files: Vec<ReleaseFile> = android(version).iter().map(|name| file(name)).collect();
    files.push(file("android-certificate.txt"));
    files
}

fn alone(
    version: &str,
    files: &[ReleaseFile],
    apps: &[AppManifest],
    previous: Option<&Index>,
) -> Result<Written, String> {
    write(&Inputs {
        version,
        tag: &format!("android-v{version}"),
        repository: "owner/paapeos",
        files,
        apps,
        previous,
    })
}

#[test]
fn the_android_client_alone_changes_its_entry_and_no_other() {
    let apps = [manifest("1.0.0", "", "Router")];
    let first = release("0.14.0", &files("0.14.0"), &apps, None).unwrap();
    // The unchanged manifests, or none at all: the same index.
    for apps in [&apps[..], &[]] {
        let next = alone("0.14.1", &android_files("0.14.1"), apps, Some(&first.index)).unwrap();
        assert!(next.files.is_empty());
        assert_eq!(next.index.release.as_deref(), Some("android-v0.14.1"));
        assert_eq!(keys(&next.index), keys(&first.index));
        for key in ["server", "command", "agent", "router"] {
            assert_eq!(text(&next, key), text(&first, key), "{key}");
        }
        let client = entry(&next.index, "android");
        assert_eq!(client.version.to_string(), "0.14.1");
        assert_eq!(client.server.min.to_string(), "0.14.0");
        assert_eq!(
            client.page.as_deref(),
            Some("https://github.com/owner/paapeos/releases/tag/android-v0.14.1")
        );
        let urls: Vec<&str> = client.files.iter().map(|file| file.url.as_str()).collect();
        assert_eq!(
            urls,
            android("0.14.1").map(|name| format!(
                "https://github.com/owner/paapeos/releases/download/android-v0.14.1/{name}"
            ))
        );
        // The rest of the document, but the release's name, is the same.
        let rest = |written: &Written| {
            written
                .json
                .replace(&text(written, "android"), "")
                .replace("android-v0.14.1", "v0.14.0")
        };
        assert_eq!(rest(&next), rest(&first));

        // The next full release takes over from it, above it only.
        let full = release("0.15.0", &files("0.15.0"), apps, Some(&next.index)).unwrap();
        assert_eq!(entry(&full.index, "android").version.to_string(), "0.15.0");
        let refused = release("0.14.0", &files("0.14.0"), apps, Some(&next.index)).unwrap_err();
        assert!(
            refused.contains("of android is lower than 0.14.1"),
            "{refused}"
        );
    }
}

#[test]
fn a_release_of_one_program_is_refused_in_words() {
    let apps = [manifest("1.0.0", "", "Router")];
    let first = release("0.14.0", &files("0.14.0"), &apps, None).unwrap();
    let previous = Some(&first.index);
    let packages = android_files("0.14.1");
    let refused = |answer: Result<Written, String>, says: &str| {
        let why = answer.unwrap_err();
        assert!(why.contains(says), "{why}");
    };

    refused(
        alone("0.14.1", &packages, &[], None),
        "make a full release first",
    );
    refused(
        alone("0.13.1", &android_files("0.13.1"), &[], previous),
        "of android is lower than 0.14.0",
    );
    let mut rebuilt = android_files("0.14.0");
    rebuilt[0].size += 1;
    refused(
        alone("0.14.0", &rebuilt, &[], previous),
        "need a higher version",
    );
    refused(alone("0.14.1", &[], &[], previous), "no file of android");
    refused(
        alone("0.14.1", &files("0.14.1"), &[], previous),
        "files of server, which belong to a full release",
    );
    // A manifest that changed, under its version or a new one, and a new app.
    refused(
        alone(
            "0.14.1",
            &packages,
            &[manifest("1.0.0", "", "Gateway")],
            previous,
        ),
        "raise app.version",
    );
    refused(
        alone(
            "0.14.1",
            &packages,
            &[manifest("1.0.1", "", "Gateway")],
            previous,
        ),
        "it belongs to a full release",
    );
    // A tag of another version, or of no shape a server reads.
    for tag in ["android-v0.14.2", "v0.14.2", "server-v0.14.1", "0.14.1"] {
        let answer = write(&Inputs {
            version: "0.14.1",
            tag,
            repository: "owner/paapeos",
            files: &packages,
            apps: &[],
            previous,
        });
        refused(answer, "is not one of the version 0.14.1");
    }
}

#[test]
fn the_program_writes_the_index_of_the_android_client_alone() {
    let root = scratch("paapeos-index-alone");
    let first = run(&root, "0.14.0", None, "first");
    let dist = root.join("android");
    std::fs::create_dir_all(&dist).unwrap();
    for name in android("0.14.1") {
        std::fs::write(dist.join(&name), &name).unwrap();
    }
    let mut command = Command::new(env!("CARGO_BIN_EXE_paapeos-index"));
    command
        .args(["--release", "0.14.1", "--tag", "android-v0.14.1"])
        .args(["--repository", "owner/paapeos"])
        .arg("--dist")
        .arg(&dist)
        .arg("--out")
        .arg(root.join("next"));
    let output = command.output().unwrap();
    assert!(!output.status.success());
    let why = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(why.contains("make a full release first"), "{why}");
    assert!(!root.join("next").exists());

    command.arg("--previous").arg(root.join("first/index.json"));
    assert!(command.output().unwrap().status.success());
    let bytes = std::fs::read(root.join("next/index.json")).unwrap();
    let next = Index::from_json(&bytes).unwrap();
    assert_eq!(next.release.as_deref(), Some("android-v0.14.1"));
    assert_eq!(entry(&next, "android").version.to_string(), "0.14.1");
    let others = |index: &Index| -> Vec<Entry> {
        let mut entries = index.entries.clone();
        entries.retain(|entry| entry.key != "android");
        entries
    };
    assert_eq!(others(&next), others(&first));
}
