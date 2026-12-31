use super::*;
use axum::body::Body;
use axum::http::{HeaderMap, Response, StatusCode};
use axum::routing::get;
use axum::Router;
use paapeos_client::ClientConfig;
use std::sync::Mutex;

#[test]
fn only_the_servers_downloads_are_downloads() {
    for path in [
        "/api/v1/files/home/content?path=films%2Fa.mkv&download=1",
        "/api/v1/files/home/content?download=true&path=a",
        "/api/v1/tasks/42/artifacts/1/report.pdf",
        "/api/v1/tasks/42/artifacts/1/out/report.pdf",
        "/api/v1/updates/programs/android/files/android-arm64",
        "/trust/house.crt",
        "/trust/house.mobileconfig",
        "/infra/topology?svg=true&view=network",
    ] {
        assert!(is_download(path), "{path}");
    }
    for path in [
        // Opened in place.
        "/api/v1/files/home/content?path=films%2Fa.mkv",
        "/api/v1/files/home/content?path=download=1",
        "/api/v1/files/home/content?path=a&download=0",
        "/api/v1/files/home?download=1",
        "/api/v1/files//content?download=1",
        "/api/v1/tasks/42/artifacts",
        "/api/v1/tasks/42/artifacts/1",
        "/api/v1/tasks/42/artifacts/1/",
        "/api/v1/updates/programs/android",
        "/trust",
        "/infra/topology?view=network",
        "/shell",
        "/",
        "",
    ] {
        assert!(!is_download(path), "{path}");
    }
}

/// The routes of the server that answer an attachment, by the controller
/// that sets the header: how many times it does, and an address of each.
const ATTACHMENTS: [(&str, usize, &[&str]); 5] = [
    (
        "files.rs",
        2,
        &[
            "/api/v1/files/home/content?path=a.pdf&download=1",
            "/api/v1/files/archive?source=home&path=a",
        ],
    ),
    ("pool.rs", 1, &["/api/v1/tasks/42/artifacts/1/report.pdf"]),
    (
        "security.rs",
        2,
        &["/trust/house.crt", "/trust/house.mobileconfig"],
    ),
    ("topology.rs", 1, &["/infra/topology?svg=true"]),
    (
        "updates.rs",
        1,
        &["/api/v1/updates/programs/android/files/android-arm64"],
    ),
];

/// [`is_download`] is a list kept by hand: a route that starts to answer an
/// attachment has to be added there, and here.
#[test]
fn every_route_that_answers_an_attachment_is_a_download() {
    let controllers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../paapeos-web/src/controllers");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(controllers).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "rs") {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        let times = source.matches("CONTENT_DISPOSITION").count();
        if times > 0 {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            found.push((name, times));
        }
    }
    found.sort();
    let listed: Vec<(String, usize)> = ATTACHMENTS
        .iter()
        .map(|(file, times, _)| ((*file).to_string(), *times))
        .collect();
    assert_eq!(
        found, listed,
        "a controller answers an attachment that is not listed: add its address here and to is_download"
    );
    for path in ATTACHMENTS.iter().flat_map(|(_, _, paths)| *paths) {
        assert!(is_download(path), "{path}");
    }
}

#[test]
fn a_name_from_the_server_becomes_a_plain_file_name() {
    for (name, cleaned) in [
        ("film.mkv", "film.mkv"),
        ("Férias em família.jpg", "Férias em família.jpg"),
        ("../../../etc/passwd", "passwd"),
        ("..\\..\\Windows\\win.ini", "win.ini"),
        ("C:\\x.txt", "x.txt"),
        ("a:b.txt", "a_b.txt"),
        ("a\nb\0.txt", "ab.txt"),
        ("photo\u{202e}gpj.exe", "photogpj.exe"),
        (".bashrc", "bashrc"),
        ("..", NAMELESS),
        ("", NAMELESS),
        ("folder/", NAMELESS),
        ("  spaces .txt. ", "spaces .txt"),
        ("CON", "_CON"),
        ("nul.tar.gz", "_nul.tar.gz"),
        ("com1.txt", "_com1.txt"),
        ("comet.txt", "comet.txt"),
        ("coma", "coma"),
        ("com²", "_com²"),
    ] {
        assert_eq!(clean_name(name), cleaned, "{name:?}");
    }
    let long = clean_name(&format!("{}.mkv", "é".repeat(300)));
    assert!(long.len() <= NAME_MAX && long.ends_with("é.mkv"), "{long}");
}

#[test]
fn the_name_is_the_one_the_server_says_or_the_addresss() {
    // As the server writes it.
    let disposition = paapeos_core::files::content_disposition("a b; \"ç\"+&#1.pdf", false);
    assert_eq!(
        name_said(&disposition).as_deref(),
        Some("a b; \"ç\"+&#1.pdf"),
        "{disposition}"
    );
    for (disposition, name) in [
        ("attachment; filename=\"a;b.txt\"", Some("a;b.txt")),
        ("attachment; filename=plain.txt; size=3", Some("plain.txt")),
        ("Attachment; FileName*=utf-8''x%2Fy.txt", Some("x/y.txt")),
        ("attachment", None),
        ("", None),
    ] {
        assert_eq!(name_said(disposition).as_deref(), name, "{disposition}");
    }
    for (path, name) in [
        (
            "/api/v1/files/home/content?path=films%2FA%20b+c%26d.mkv&download=1",
            "A b c&d.mkv",
        ),
        ("/api/v1/tasks/4/artifacts/1/out/r%20one.pdf", "r one.pdf"),
        ("/", NAMELESS),
    ] {
        assert_eq!(name_in(path), name, "{path}");
    }
}

/// A directory of this test's own, removed when it is dropped.
struct Scratch(
    PathBuf,
    #[expect(dead_code, reason = "removed when dropped")] tempfile::TempDir,
);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let guard = tempfile::TempDir::with_prefix(format!("paapeos-desktop-{name}-")).unwrap();
        let path = guard.path().join("d");
        Scratch(path, guard)
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.0)
            .map(|entries| {
                entries
                    .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }
}

async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    address
}

fn client(server: &str) -> Client {
    let config = ClientConfig::new(server)
        .unwrap()
        .system_proxy(false)
        .with_token("synthetic-credential");
    Client::new(config).unwrap()
}

async fn take(server: &str, path: &str, to: &Scratch) -> Result<Saved, Failure> {
    fetch(
        &client(server),
        path,
        &to.0,
        None,
        &Cancel::default(),
        |_, _| {},
    )
    .await
}

#[tokio::test]
async fn a_download_carries_the_credential_and_writes_over_nothing() {
    let app = Router::new().route(
        "/file",
        get(|headers: HeaderMap| async move {
            assert_eq!(headers["authorization"], "Bearer synthetic-credential");
            Response::builder()
                .header("content-disposition", "attachment; filename=\"../r.txt\"")
                .body(Body::from("hello"))
                .unwrap()
        }),
    );
    let server = serve(app).await;
    let to = Scratch::new("names");
    for name in ["r.txt", "r (1).txt", "r (2).txt"] {
        let saved = take(&server, "/file", &to).await.unwrap();
        assert_eq!(saved.name, name);
        assert_eq!(saved.path, to.0.join(name));
        assert_eq!(fs::read(&saved.path).unwrap(), b"hello");
        fs::write(&saved.path, "changed").unwrap();
    }
    assert_eq!(to.files(), ["r (1).txt", "r (2).txt", "r.txt"]);
    assert_eq!(fs::read(to.0.join("r.txt")).unwrap(), b"changed");
}

#[tokio::test]
async fn a_redirect_takes_the_credential_nowhere() {
    let reached = Arc::new(Mutex::new(0));
    let seen = reached.clone();
    let elsewhere = serve(Router::new().fallback(move || async move {
        *seen.lock().unwrap() += 1;
        "stolen"
    }))
    .await;
    let server = serve(Router::new().fallback(move || async move {
        Response::builder()
            .status(StatusCode::FOUND)
            .header("location", elsewhere)
            .body(Body::empty())
            .unwrap()
    }))
    .await;
    let to = Scratch::new("redirect");
    let failed = take(&server, "/file", &to).await.unwrap_err();
    assert!(matches!(failed, Failure::Download(_)), "{failed:?}");
    assert_eq!(*reached.lock().unwrap(), 0);
    assert!(to.files().is_empty());
}

#[tokio::test]
async fn a_download_that_does_not_end_leaves_nothing() {
    /// One piece, then nothing for ever, or an end too soon.
    fn begun(ends: bool) -> Response<Body> {
        let first = futures::stream::once(async { Ok::<_, std::io::Error>("begun") });
        let rest = futures::stream::once(async move {
            if !ends {
                std::future::pending::<()>().await;
            }
            Err(std::io::Error::other("cut"))
        });
        let body = Body::from_stream(futures::StreamExt::chain(first, rest));
        Response::builder()
            .header("content-length", 1_000_000)
            .body(body)
            .unwrap()
    }
    let app = Router::new()
        .route("/cut", get(|| async { begun(true) }))
        .route("/stalled", get(|| async { begun(false) }));
    let server = serve(app).await;
    let to = Scratch::new("unfinished");
    let failed = take(&server, "/cut", &to).await.unwrap_err();
    assert!(matches!(failed, Failure::Download(_)), "{failed:?}");
    assert!(to.files().is_empty(), "{:?}", to.files());

    let failed = take(&server, "/gone", &to).await.unwrap_err();
    assert!(matches!(failed, Failure::Download(_)), "{failed:?}");

    // More than there is room for: not one byte is written.
    let room = Some(SPARE + 999_999);
    let cancel = Cancel::default();
    let client = client(&server);
    let failed = fetch(&client, "/stalled", &to.0, room, &cancel, |_, _| {}).await;
    assert_eq!(failed, Err(Failure::Space));

    // Cancelled by the person as soon as something arrives.
    let stop = cancel.clone();
    let failed = fetch(
        &client,
        "/stalled",
        &to.0,
        None,
        &cancel,
        move |done, of| {
            assert_eq!((done, of), (5, Some(1_000_000)));
            stop.cancel();
        },
    )
    .await;
    assert_eq!(failed, Err(Failure::Cancelled));
    assert!(to.files().is_empty(), "{:?}", to.files());
}

#[test]
fn every_reason_is_said_in_three_languages() {
    let i18n = I18n::load().unwrap();
    for failure in [
        Failure::Download("synthetic".into()),
        Failure::Cancelled,
        Failure::Size,
        Failure::Space,
        Failure::File("synthetic".into()),
    ] {
        let texts = Lang::ALL.map(|lang| failure.text(&i18n, lang));
        assert!(texts[0] != texts[1] && texts[1] != texts[2]);
        for text in texts {
            assert!(!text.contains("why.") && !text.contains('{'), "{text}");
        }
    }
}
