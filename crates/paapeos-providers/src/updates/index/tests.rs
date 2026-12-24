//! A site on this computer serves the index and its files; a stand-in for
//! the release's signed sums lists what each test says. The signature
//! itself is tested where it is verified (`releases.rs`).

use super::*;
use axum::body::{Body, Bytes};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response as Answer};
use axum::Router;
use paapeos_core::pool::{CheckedRelease, FileSum, ReleaseError};
use serde_json::json;
use std::collections::HashMap;
use std::convert::Infallible;

/// What the signed sums give `index.json`; `None` for a release that cannot
/// be checked.
struct Sums(Option<Vec<FileSum>>);

#[paapeos_core::async_trait]
impl Releases for Sums {
    async fn checked(&self, version: &str) -> Result<CheckedRelease, ReleaseError> {
        assert_eq!(version, "0.14.0");
        self.of(version)
    }
}

impl Sums {
    fn of(&self, version: &str) -> Result<CheckedRelease, ReleaseError> {
        match &self.0 {
            Some(sums) => Ok(CheckedRelease {
                version: version.into(),
                source: String::new(),
                signer: "https://example.org/workflow".into(),
                sums: sums.clone(),
            }),
            None => Err(ReleaseError::NotTrusted("no such signer".into())),
        }
    }
}

/// A source where only the release `android-v0.14.1` is signed, with these
/// sums.
struct Alone(Sums);

#[paapeos_core::async_trait]
impl Releases for Alone {
    async fn checked(&self, version: &str) -> Result<CheckedRelease, ReleaseError> {
        panic!("the release {version} of everything is asked for");
    }

    async fn checked_program(&self, tag: &str) -> Result<CheckedRelease, ReleaseError> {
        assert_eq!(tag, "android-v0.14.1");
        self.0.of("0.14.1")
    }
}

fn sum(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// The sums of a release that lists `name` with the SHA-256 of `bytes`.
fn listing(name: &str, bytes: &[u8]) -> Sums {
    Sums(Some(vec![FileSum {
        name: name.into(),
        sha256: sum(bytes),
    }]))
}

/// An answer that goes on for ever, without a length.
fn endless() -> Answer {
    let piece = Bytes::from(vec![b'a'; 64 * 1024]);
    Body::from_stream(futures::stream::repeat_with(move || {
        Ok::<_, Infallible>(piece.clone())
    }))
    .into_response()
}

/// `bytes`, without saying how many they are.
fn unannounced(bytes: &'static [u8]) -> Answer {
    Body::from_stream(futures::stream::iter([Ok::<_, Infallible>(bytes)])).into_response()
}

type Page = Arc<dyn Fn() -> Answer + Send + Sync>;

fn page(bytes: impl Into<Vec<u8>>) -> Page {
    let bytes = bytes.into();
    Arc::new(move || bytes.clone().into_response())
}

fn moved(to: &str) -> Page {
    let to = to.to_string();
    Arc::new(move || (StatusCode::FOUND, [(header::LOCATION, to.clone())]).into_response())
}

/// Serves `pages` by path on this computer and answers its address.
async fn site(pages: Vec<(&str, Page)>) -> String {
    let pages: HashMap<String, Page> = pages.into_iter().map(|(p, a)| (p.into(), a)).collect();
    let app = Router::new().fallback(move |uri: axum::http::Uri| {
        let answer = pages
            .get(uri.path())
            .map_or_else(|| StatusCode::NOT_FOUND.into_response(), |page| page());
        async move { answer }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://{address}")
}

fn adapter(source: Option<&str>, releases: impl Releases + 'static) -> HttpIndexes {
    let mut settings = UpdatesSettings::default();
    settings.limits.file_mib = 2;
    HttpIndexes::new(
        &settings,
        source,
        Some("owner/name"),
        Arc::new(releases),
        &HttpSettings::default(),
    )
    .unwrap()
}

/// An index with one file at `url`.
fn index(id: &str, release: &str, url: &str) -> Vec<u8> {
    json!({
        "format": 1, "id": id, "name": "An index", "release": release,
        "entries": [{
            "key": "notes", "kind": "program", "name": "Notes", "version": "1.2.0",
            "server": { "min": "0.14.0" },
            "files": [{ "platform": "any", "url": url, "size": 5, "sha256": sum(b"notes") }],
        }],
    })
    .to_string()
    .into_bytes()
}

fn first(read: &ReadIndex) -> &str {
    &read.index.entries[0].files[0].url
}

const PUBLISHED: &str = "https://github.com/owner/name/releases/download/v0.14.0/notes.zip";

async fn project(
    bytes: &[u8],
    releases: impl Releases + 'static,
) -> Result<ReadIndex, IndexFailure> {
    let source = site(vec![("/index.json", page(bytes))]).await;
    adapter(Some(&source), releases)
        .read(&IndexPlace::Project)
        .await
}

async fn other(bytes: &[u8]) -> Result<ReadIndex, IndexFailure> {
    let address = format!(
        "{}/index.json",
        site(vec![("/index.json", page(bytes))]).await
    );
    adapter(None, Sums(None))
        .read(&IndexPlace::Other { address })
        .await
}

fn not_trusted(answer: Result<ReadIndex, IndexFailure>, says: &str) {
    match answer {
        Err(IndexFailure::NotTrusted(why)) => assert!(why.contains(says), "{why}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_projects_index_is_beside_its_releases() {
    let at = |source| adapter(source, Sums(None)).project.to_string();
    assert_eq!(
        at(None),
        "https://github.com/owner/name/releases/latest/download/index.json"
    );
    assert_eq!(
        at(Some("https://git.example.org/a/b/releases/download/")),
        "https://git.example.org/a/b/releases/latest/download/index.json"
    );
    assert_eq!(
        at(Some("http://192.0.2.10/files/")),
        "http://192.0.2.10/files/index.json"
    );
}

#[test]
fn nothing_is_built_while_updates_are_off_and_no_client_is_kept() {
    let build = |enabled, keep_clients| {
        let settings = UpdatesSettings {
            enabled,
            keep_clients,
            ..UpdatesSettings::default()
        };
        let releases = Arc::new(Sums(None));
        build(&settings, None, None, releases, &HttpSettings::default()).unwrap()
    };
    assert!(build(false, false).is_none());
    assert!(build(true, false).is_some());
    assert!(build(false, true).is_some());
}

#[tokio::test]
async fn the_index_of_one_release_is_read_from_that_release_and_no_other() {
    let bytes = index("paapeos", "v0.14.0", PUBLISHED);
    let other = index("paapeos", "v0.13.0", PUBLISHED);
    let source = site(vec![
        ("/v0.14.0/index.json", page(bytes.clone())),
        ("/v0.15.0/index.json", page(other)),
    ])
    .await;
    let at = |version: &str| IndexPlace::Release {
        version: version.into(),
    };
    let indexes = adapter(Some(&source), listing("index.json", &bytes));
    let read = indexes.read(&at("0.14.0")).await.unwrap();
    // Told by the address of every release's, so that the next updates it.
    assert_eq!(read.address, format!("{source}/index.json"));
    assert!(matches!(read.trust, Trust::Signed { .. }));
    not_trusted(indexes.read(&at("0.15.0")).await, "of another");
    assert!(matches!(
        indexes.read(&at("0.16.0")).await,
        Err(IndexFailure::Unreachable(_))
    ));
    // Its sums must list it.
    let unsigned = adapter(Some(&source), Sums(None));
    not_trusted(unsigned.read(&at("0.14.0")).await, "cannot be checked");
}

#[tokio::test]
async fn the_projects_index_is_believed_through_the_signed_sums() {
    let bytes = index("paapeos", "v0.14.0", PUBLISHED);
    let source = site(vec![("/files/index.json", page(bytes.clone()))]).await + "/files";
    let read = adapter(Some(&source), listing("index.json", &bytes))
        .read(&IndexPlace::Project)
        .await
        .unwrap();
    assert_eq!(
        read.trust,
        Trust::Signed {
            signer: "https://example.org/workflow".into(),
            release: "v0.14.0".into(),
        }
    );
    assert_eq!(read.address, format!("{source}/index.json"));
    // A mirror is set: the project's files are read from it.
    assert_eq!(first(&read), format!("{source}/v0.14.0/notes.zip"));
}

#[tokio::test]
async fn the_projects_index_is_refused_when_the_release_does_not_vouch_for_it() {
    let bytes = index("paapeos", "v0.14.0", PUBLISHED);
    let answer = project(&bytes, listing("notes.zip", &bytes)).await;
    not_trusted(answer, "do not list index.json");

    let mut changed = bytes.clone();
    let at = changed.iter().position(|b| *b == b'N').unwrap();
    changed[at] = b'n';
    let answer = project(&changed, listing("index.json", &bytes)).await;
    not_trusted(answer, &sum(&bytes));

    let answer = project(&bytes, Sums(None)).await;
    not_trusted(answer, "no such signer");

    for tag in [
        "0.14.0",
        "app-notes-v1.2.0",
        "server-v0.14.0",
        "android-v0.14.1/../v0.1.0",
        "v0.14.0/../v0.1.0",
        "v",
    ] {
        let bytes = index("paapeos", tag, PUBLISHED);
        let answer = project(&bytes, listing("index.json", &bytes)).await;
        not_trusted(answer, "not v<version>");
    }

    let bytes = index("example", "v0.14.0", PUBLISHED);
    let answer = project(&bytes, listing("index.json", &bytes)).await;
    not_trusted(answer, "has the id example");
}

#[tokio::test]
async fn the_index_of_one_program_alone_is_believed_through_the_sums_of_its_tag() {
    let bytes = index("paapeos", "android-v0.14.1", PUBLISHED);
    let read = project(&bytes, Alone(listing("index.json", &bytes)))
        .await
        .unwrap();
    assert_eq!(
        read.trust,
        Trust::Signed {
            signer: "https://example.org/workflow".into(),
            release: "android-v0.14.1".into(),
        }
    );

    let answer = project(&bytes, Alone(listing("notes.zip", &bytes))).await;
    not_trusted(answer, "android-v0.14.1 do not list index.json");
    let answer = project(&bytes, Alone(listing("index.json", b"another"))).await;
    not_trusted(answer, &sum(b"another"));
    let answer = project(&bytes, Alone(Sums(None))).await;
    not_trusted(answer, "no such signer");
    // A source that reads no such release refuses, and nothing is believed.
    let answer = project(&bytes, listing("index.json", &bytes)).await;
    not_trusted(answer, "of one program alone");
}

#[tokio::test]
async fn a_mirrors_address_cannot_be_left_by_a_file() {
    let url = "https://github.com/owner/name/releases/download/../../notes.zip";
    let mut bytes = index("paapeos", "v0.14.0", url);
    let mut adapter = adapter(Some("http://192.0.2.10/files"), Sums(None));
    let base = adapter.project.clone();
    let mut read = Index::from_json(&bytes).unwrap();
    assert!(adapter.resolve(&mut read, &base, true).is_err());

    // A plain `http` mirror is the operator's choice, and its files are
    // read from it.
    bytes = index("paapeos", "v0.14.0", PUBLISHED);
    let mut read = Index::from_json(&bytes).unwrap();
    adapter.resolve(&mut read, &base, true).unwrap();
    let file = FileAt::from(&read.entries[0].files[0]);
    assert_eq!(file.address, "http://192.0.2.10/files/v0.14.0/notes.zip");
    assert!(adapter.allowed(&Url::parse(&file.address).unwrap()));
    adapter.source = Url::parse("https://example.org/").unwrap();
    assert!(!adapter.allowed(&Url::parse(&file.address).unwrap()));
}

#[tokio::test]
async fn another_index_is_read_unsigned() {
    let read = other(&index("example", "v1", "files/notes.zip"))
        .await
        .unwrap();
    assert_eq!(read.trust, Trust::Unsigned);
    let home = read.address.strip_suffix("/index.json").unwrap();
    assert_eq!(first(&read), format!("{home}/files/notes.zip"));
    // Only the project's index has its files read from the mirror.
    let read = other(&index("example", "v1", PUBLISHED)).await.unwrap();
    assert_eq!(first(&read), PUBLISHED);
}

#[tokio::test]
async fn another_index_may_not_be_anything() {
    let answer = other(&index("paapeos", "v0.14.0", "notes.zip")).await;
    not_trusted(answer, "the project's own");

    for url in [
        "http://192.0.2.10/notes.zip",
        "https://user:secret@example.org/notes.zip",
        "file:///etc/passwd",
        "../notes.zip",
        "//example.org/notes.zip",
    ] {
        let answer = other(&index("example", "v1", url)).await;
        assert!(matches!(answer, Err(IndexFailure::Invalid(_))), "{url}");
    }

    let adapter = adapter(None, Sums(None));
    for address in [
        "http://192.0.2.10/index.json",
        "https://user:secret@example.org/index.json",
        "ftp://example.org/index.json",
        "index.json",
    ] {
        let place = IndexPlace::Other {
            address: address.into(),
        };
        match adapter.read(&place).await {
            Err(IndexFailure::Invalid(why)) => assert!(!why.contains("secret"), "{why}"),
            other => panic!("{address}: {other:?}"),
        }
    }

    // An index of another machine may not send the server to itself.
    let local = index("example", "v1", "http://127.0.0.1:9000/notes.zip");
    let mut read = Index::from_json(&local).unwrap();
    let base = Url::parse("https://example.org/index.json").unwrap();
    assert!(adapter.resolve(&mut read, &base, false).is_err());
}

#[tokio::test]
async fn an_index_past_the_limit_is_never_read_whole() {
    let long: Page = page(vec![b' '; INDEX_MAX_BYTES + 1]);
    for answer in [long, Arc::new(endless)] {
        let address = format!("{}/index.json", site(vec![("/index.json", answer)]).await);
        let adapter = adapter(None, Sums(None));
        let place = IndexPlace::Other { address };
        let read = tokio::time::timeout(Duration::from_secs(10), adapter.read(&place))
            .await
            .expect("an index past the limit was read on");
        assert!(matches!(read, Err(IndexFailure::TooLarge(_))), "{read:?}");
    }
}

#[test]
fn a_redirect_never_leaves_https_nor_reaches_this_computer() {
    let follows =
        |from: &str, to: &str| may_follow(&Url::parse(from).unwrap(), &Url::parse(to).unwrap());
    assert!(follows(
        "https://example.org/a",
        "https://cdn.example.org/b"
    ));
    assert!(follows("http://192.0.2.10/a", "https://example.org/b"));
    assert!(follows("http://192.0.2.10/a", "http://192.0.2.11/b"));
    assert!(follows("http://127.0.0.1/a", "http://127.0.0.1:8080/b"));
    assert!(!follows("https://example.org/a", "http://example.org/a"));
    assert!(!follows("https://example.org/a", "http://127.0.0.1/a"));
    assert!(!follows("http://192.0.2.10/a", "http://127.0.0.1/a"));
    assert!(!follows("http://127.0.0.1/a", "http://192.0.2.10/a"));
}

/// A directory of one test, removed with it.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("paapeos-index-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn names(&self) -> Vec<String> {
        std::fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn notes(address: String) -> FileAt {
    FileAt {
        address,
        size: 5,
        sha256: sum(b"notes"),
    }
}

#[tokio::test]
async fn a_file_is_kept_once_its_size_and_sum_hold() {
    let dir = Dir::new("kept");
    let to = dir.0.join("notes.zip");
    let site = site(vec![
        ("/notes.zip", page("notes")),
        ("/unannounced", Arc::new(|| unannounced(b"notes"))),
        ("/moved", moved("/notes.zip")),
    ])
    .await;
    let adapter = adapter(None, Sums(None));
    for path in ["/notes.zip", "/unannounced", "/moved"] {
        let file = notes(format!("{site}{path}"));
        assert_eq!(adapter.bytes(&file).await.unwrap(), b"notes", "{path}");
        adapter.save(&file, &to).await.unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"notes", "{path}");
        assert_eq!(dir.names(), ["notes.zip"], "{path}");
        std::fs::remove_file(&to).unwrap();
    }
}

#[tokio::test]
async fn a_file_that_is_not_the_listed_one_leaves_nothing() {
    let dir = Dir::new("refused");
    let to = dir.0.join("notes.zip");
    let site = site(vec![
        ("/changed", page("nodes")),
        ("/short", page("not")),
        ("/short-unannounced", Arc::new(|| unannounced(b"not"))),
        ("/long", page("notes and more")),
        ("/endless", Arc::new(endless)),
        ("/away", moved("http://192.0.2.10/notes.zip")),
    ])
    .await;
    let adapter = adapter(None, Sums(None));
    // First with nothing at the destination, then with a file already there.
    for before in [None, Some("an earlier version")] {
        if let Some(text) = before {
            std::fs::write(&to, text).unwrap();
        }
        for (path, says) in [
            ("/changed", sum(b"nodes")),
            ("/changed", sum(b"notes")),
            ("/changed", "/changed: its SHA-256 is".to_string()),
            (
                "/short",
                "it has 3 bytes, and the index gives 5".to_string(),
            ),
            ("/short-unannounced", "it has 3 bytes".to_string()),
            ("/long", "it has 14 bytes".to_string()),
            ("/endless", "longer than the 5 bytes".to_string()),
        ] {
            let file = notes(format!("{site}{path}"));
            let saved = tokio::time::timeout(Duration::from_secs(10), adapter.save(&file, &to))
                .await
                .expect("a file past its size was read on");
            for answer in [saved, adapter.bytes(&file).await.map(|_| ())] {
                match answer {
                    Err(IndexFailure::Mismatch(why)) => assert!(why.contains(&says), "{why}"),
                    other => panic!("{path}: {other:?}"),
                }
            }
        }
        for path in ["/missing", "/away"] {
            let answer = adapter.save(&notes(format!("{site}{path}")), &to).await;
            assert!(
                matches!(answer, Err(IndexFailure::Unreachable(_))),
                "{path}"
            );
        }
        assert_eq!(std::fs::read_to_string(&to).ok().as_deref(), before);
        assert_eq!(dir.names().len(), usize::from(before.is_some()));
    }
}

#[tokio::test]
async fn a_server_that_goes_silent_is_given_up_long_before_the_files_limit() {
    use futures::StreamExt;
    let dir = Dir::new("silent");
    let to = dir.0.join("notes.zip");
    // One piece, and then nothing, with the connection left open.
    let silent: Page = Arc::new(|| {
        let piece = futures::stream::iter([Ok::<_, Infallible>("no")]);
        Body::from_stream(piece.chain(futures::stream::pending())).into_response()
    });
    let site = site(vec![("/silent", silent)]).await;
    let mut adapter = adapter(None, Sums(None));
    adapter.http = client(Duration::from_millis(200), &[]).unwrap();
    let mut file = notes(format!("{site}/silent"));
    // The limit of the whole request is more than a minute with this size.
    file.size = 2 * 1024 * 1024;
    let answer = tokio::time::timeout(Duration::from_secs(10), adapter.save(&file, &to))
        .await
        .expect("a silent server was waited for");
    match answer {
        Err(IndexFailure::Unreachable(why)) => {
            assert!(why.contains("took too long after 2 of"), "{why}")
        }
        other => panic!("{other:?}"),
    }
    assert!(dir.names().is_empty());
}

#[tokio::test]
async fn a_file_is_refused_before_it_is_asked_for() {
    let dir = Dir::new("asked");
    let to = dir.0.join("notes.zip");
    let adapter = adapter(None, Sums(None));
    // Nothing listens there: a request would answer `Unreachable`.
    let mut file = notes("http://127.0.0.1:1/notes.zip".into());
    file.size = 2 * 1024 * 1024 + 1;
    let answer = adapter.save(&file, &to).await;
    assert!(matches!(answer, Err(IndexFailure::TooLarge(_))));
    file.size = INDEX_MAX_BYTES as u64 + 1;
    let answer = adapter.bytes(&file).await;
    assert!(matches!(answer, Err(IndexFailure::TooLarge(_))));
    for address in [
        "http://192.0.2.10/notes.zip",
        "https://user:secret@example.org/notes.zip",
        "file:///etc/passwd",
        "notes.zip",
    ] {
        let answer = adapter.save(&notes(address.into()), &to).await;
        assert!(matches!(answer, Err(IndexFailure::Invalid(_))), "{address}");
    }
    assert!(dir.names().is_empty());
}
