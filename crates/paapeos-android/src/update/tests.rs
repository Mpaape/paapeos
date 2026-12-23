use super::*;
use axum::body::Body;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use paapeos_client::ClientConfig;
use std::sync::Mutex;
use tokio::io::AsyncWriteExt;

const ARM: &str = "android-arm64";
const PACKAGE: &[u8] = b"a synthetic package, a little longer than one piece of it";

/// A directory of this test's own, removed when it is dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let path = std::env::temp_dir().join(format!(
            "paapeos-android-update-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        Scratch(path)
    }

    /// The names of the files in it.
    fn files(&self) -> Vec<String> {
        fs::read_dir(&self.0)
            .into_iter()
            .flatten()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn version(text: &str) -> Version {
    text.parse().unwrap()
}

/// An offer of `offered` for 64-bit ARM, whose package is [`PACKAGE`].
fn offer(offered: &str) -> Offer {
    Offer {
        key: "android".into(),
        name: "paapeOS for Android".into(),
        index: "paapeos".into(),
        version: version(offered),
        page: Some("https://example.org/releases/1".into()),
        files: vec![OfferFile {
            platform: ARM.into(),
            name: format!("paapeos-android-{offered}-arm64-v8a.apk"),
            url: "/api/v1/updates/programs/android/files/android-arm64".into(),
            size: PACKAGE.len() as u64,
            sha256: hex(&Sha256::digest(PACKAGE)),
        }],
    }
}

fn found(offer: Offer) -> Found {
    let file = offer.files[0].clone();
    Found { offer, file }
}

/// Whether a device that runs 1.2.0 is offered `offer`.
fn offered(offer: Offer, platform: &str, kept: &Kept, by_hand: bool) -> bool {
    matches!(
        decide(&version("1.2.0"), offer, platform, kept, by_hand),
        Step::Offer(_)
    )
}

/// A client of a server that answers with `routes`.
async fn against(routes: Router) -> Client {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    Client::new(ClientConfig::new(&format!("http://{address}/")).unwrap()).unwrap()
}

/// A server whose package has the bytes of `body`.
async fn serving(body: impl Fn() -> Body + Clone + Send + Sync + 'static) -> Client {
    against(Router::new().route(
        "/api/v1/updates/programs/android/files/android-arm64",
        get(move || {
            let body = body.clone();
            async move { body() }
        }),
    ))
    .await
}

async fn fetched(client: &Client, scratch: &Scratch, cancel: &Cancel) -> Result<PathBuf, Failure> {
    fetch(
        client,
        &found(offer("1.3.0")),
        &scratch.0,
        cancel,
        |_, _| {},
    )
    .await
}

#[test]
fn only_a_higher_version_for_this_platform_is_offered() {
    let kept = Kept::default();
    for newer in ["1.2.1", "1.10.0", "2.0.0-rc.1"] {
        assert!(offered(offer(newer), ARM, &kept, false), "{newer}");
    }
    for not_newer in ["1.2.0", "1.2.0-rc.1", "1.1.9"] {
        assert!(!offered(offer(not_newer), ARM, &kept, true), "{not_newer}");
    }
    assert!(!offered(offer("1.3.0"), "android-x86_64", &kept, true));
    let mut another = offer("1.3.0");
    another.key = "desktop".into();
    assert!(!offered(another, ARM, &kept, true));
}

#[test]
fn a_file_outside_the_servers_api_is_no_file() {
    for address in [
        "https://example.org/a.apk",
        "/https://example.org/a.apk",
        "//example.org/a.apk",
        "api/v1/updates/programs/android/files/android-arm64",
        "",
    ] {
        let mut elsewhere = offer("1.3.0");
        elsewhere.files[0].url = address.into();
        assert!(
            !offered(elsewhere, ARM, &Kept::default(), true),
            "{address}"
        );
    }
}

#[test]
fn it_looks_every_twelve_hours() {
    let mut kept = Kept::default();
    let now = 1_800_000_000;
    assert!(due(now, &kept));
    kept.looked_at = now;
    assert!(!due(now, &kept));
    assert!(!due(now + 12 * 3600 - 1, &kept));
    assert!(due(now + 12 * 3600, &kept));
    // A clock that was ahead does not stop the looks until it is reached.
    assert!(due(now - 1, &kept));
}

#[test]
fn a_silenced_version_is_offered_only_by_hand_and_a_later_one_again() {
    let mut kept = Kept::default();
    kept.silence(&version("1.3.0"));
    assert!(!offered(offer("1.3.0"), ARM, &kept, false));
    assert!(offered(offer("1.3.0"), ARM, &kept, true));
    assert!(offered(offer("1.3.1"), ARM, &kept, false));
}

#[test]
fn what_is_kept_comes_back_and_a_damaged_file_is_an_empty_one() {
    let scratch = Scratch::new("kept");
    assert_eq!(Kept::load(&scratch.0), Kept::default());
    let mut kept = Kept {
        looked_at: 1_800_000_000,
        silenced: Vec::new(),
    };
    for patch in 0..MAX_SILENCED + 5 {
        kept.silence(&version(&format!("1.3.{patch}")));
        kept.silence(&version(&format!("1.3.{patch}")));
    }
    assert_eq!(kept.silenced.len(), MAX_SILENCED);
    kept.save(&scratch.0).unwrap();
    assert_eq!(Kept::load(&scratch.0), kept);
    let too_long = format!("{{\"silenced\":[\"{}\"]}}", "1".repeat(MAX_BYTES));
    for damaged in ["", "[]", "{\"looked_at\":\"yesterday\"}", &too_long] {
        fs::write(scratch.0.join(FILE), damaged).unwrap();
        assert_eq!(Kept::load(&scratch.0), Kept::default());
    }
}

#[tokio::test]
async fn an_offer_is_read_from_the_server() {
    let client = against(Router::new().route(
        "/api/v1/updates/programs/android",
        get(|| async { Json(offer("1.3.0")) }),
    ))
    .await;
    let kept = Kept::default();
    let own = version("1.2.0");
    assert_eq!(
        ask(&client, &own, ARM, &kept, false).await,
        Answer::Offer(Box::new(found(offer("1.3.0"))))
    );
    let own = version("1.3.0");
    assert_eq!(ask(&client, &own, ARM, &kept, false).await, Answer::Quiet);
    assert_eq!(ask(&client, &own, ARM, &kept, true).await, Answer::Nothing);
}

#[tokio::test]
async fn a_server_that_offers_nothing_changes_nothing_on_the_screen() {
    let refusing = |status: StatusCode| {
        Router::new().route(
            "/api/v1/updates/programs/android",
            get(move || async move { (status, "synthetic") }),
        )
    };
    let own = version("1.2.0");
    let kept = Kept::default();
    // An older server has no such route.
    let old = against(Router::new()).await;
    assert_eq!(ask(&old, &own, ARM, &kept, false).await, Answer::Quiet);
    assert_eq!(ask(&old, &own, ARM, &kept, true).await, Answer::Nothing);
    for status in [
        StatusCode::UNAUTHORIZED,
        StatusCode::FORBIDDEN,
        StatusCode::INTERNAL_SERVER_ERROR,
        // An answer that is no offer.
        StatusCode::OK,
    ] {
        let client = against(refusing(status)).await;
        assert_eq!(ask(&client, &own, ARM, &kept, false).await, Answer::Quiet);
        assert!(matches!(
            ask(&client, &own, ARM, &kept, true).await,
            Answer::Failed(Failure::Look(_))
        ));
    }
}

#[tokio::test]
async fn a_whole_package_is_kept_under_its_version() {
    let scratch = Scratch::new("whole");
    let client = serving(|| Body::from(PACKAGE)).await;
    let told = Mutex::new(Vec::new());
    let path = fetch(
        &client,
        &found(offer("1.3.0")),
        &scratch.0,
        &Cancel::default(),
        |done, total| told.lock().unwrap().push((done, total)),
    )
    .await
    .unwrap();
    assert_eq!(path, scratch.0.join("paapeos-android-1.3.0.apk"));
    assert_eq!(fs::read(&path).unwrap(), PACKAGE);
    assert_eq!(scratch.files().len(), 1);
    let told = told.into_inner().unwrap();
    assert!(!told.is_empty());
    assert!(told
        .iter()
        .all(|(done, total)| done <= total && *total == PACKAGE.len() as u64));
}

#[tokio::test]
async fn a_package_that_is_not_the_one_offered_leaves_no_file_and_can_be_tried_again() {
    let scratch = Scratch::new("wrong");
    let cancel = Cancel::default();
    let mut other = PACKAGE.to_vec();
    other[0] ^= 1;
    for (body, failure) in [
        (other, Failure::Sum),
        (PACKAGE[1..].to_vec(), Failure::Size),
        ([PACKAGE, b"!"].concat(), Failure::Size),
    ] {
        let client = serving(move || Body::from(body.clone())).await;
        assert_eq!(fetched(&client, &scratch, &cancel).await, Err(failure));
        assert_eq!(scratch.files(), Vec::<String>::new());
    }
    let refusing = against(Router::new()).await;
    assert!(matches!(
        fetched(&refusing, &scratch, &cancel).await,
        Err(Failure::Download(_))
    ));
    assert_eq!(scratch.files(), Vec::<String>::new());

    let client = serving(|| Body::from(PACKAGE)).await;
    fetched(&client, &scratch, &cancel).await.unwrap();
    assert_eq!(scratch.files(), ["paapeos-android-1.3.0.apk"]);
}

/// A client of a server that sends the start of a package and then nothing,
/// without closing the connection.
async fn stalling() -> Client {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\nstart",
            PACKAGE.len()
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        std::future::pending::<()>().await;
    });
    Client::new(ClientConfig::new(&format!("http://{address}/")).unwrap()).unwrap()
}

#[tokio::test]
async fn a_cancelled_download_ends_at_once_and_leaves_no_file() {
    let scratch = Scratch::new("cancelled");
    let client = stalling().await;
    let cancel = Cancel::default();
    let stop = cancel.clone();
    let result = fetch(
        &client,
        &found(offer("1.3.0")),
        &scratch.0,
        &cancel,
        // The first piece arrived: the server sends no other.
        move |_, _| stop.cancel(),
    )
    .await;
    assert_eq!(result, Err(Failure::Cancelled));
    assert_eq!(scratch.files(), Vec::<String>::new());
}

#[test]
fn each_check_refuses_a_package_on_its_own() {
    let own = Package {
        name: "org.example.client".into(),
        version_name: "1.2.0".into(),
        version_code: 1_020_099,
        certificates: vec!["aa".into()],
    };
    let good = Package {
        version_name: "1.3.0".into(),
        version_code: 1_030_099,
        ..own.clone()
    };
    let offer = offer("1.3.0");
    assert_eq!(admit(&own, &good, &offer), Ok(()));
    let with = |change: fn(&mut Package)| {
        let mut package = good.clone();
        change(&mut package);
        admit(&own, &package, &offer).unwrap_err()
    };
    let refusals = [
        with(|package| package.name.push('x')),
        with(|package| package.version_name = "1.4.0".into()),
        with(|package| package.version_code = 1_020_099),
        with(|package| package.certificates = vec!["bb".into()]),
        with(|package| package.certificates.clear()),
    ];
    assert_eq!(
        refusals,
        [
            Refusal::Package,
            Refusal::Version,
            Refusal::Code,
            Refusal::Certificate,
            Refusal::Unsigned,
        ]
    );
    let untold = Package {
        certificates: Vec::new(),
        ..own.clone()
    };
    assert_eq!(admit(&untold, &good, &offer), Err(Refusal::Unsigned));
    let i18n = I18n::load().unwrap();
    let sentences: std::collections::BTreeSet<String> = refusals
        .into_iter()
        .map(|refusal| Failure::Refused(refusal).text(&i18n, Lang::En))
        .collect();
    assert_eq!(sentences.len(), refusals.len());
}

#[test]
fn only_the_messages_of_these_pages_are_read() {
    for (kind, message) in [
        ("update_start", Message::Start),
        ("update_later", Message::Later),
        ("update_silence", Message::Silence),
        ("update_cancel", Message::Cancel),
        ("update_retry", Message::Retry),
        ("update_look", Message::Look),
    ] {
        assert_eq!(
            read_message(&format!("{{\"kind\":\"{kind}\"}}")),
            Some(message)
        );
    }
    for other in ["", "{\"kind\":\"retry\"}", "{\"kind\":\"Start\"}"] {
        assert_eq!(read_message(other), None);
    }
}

/// Run with `PAAPEOS_ANDROID_VERSION=0.14.1`, it is the client of a release
/// of its own.
#[test]
fn the_client_says_the_version_it_was_built_as() {
    let built = option_env!("PAAPEOS_ANDROID_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"));
    assert_eq!(own_version().to_string(), built);

    // Exported before the client is compiled.
    let script = include_str!("../../../../packaging/android/build.sh");
    let exported = script.find("export PAAPEOS_ANDROID_VERSION=$version\n");
    let compiled = script.find("cargo build --release");
    assert!(exported.is_some() && exported < compiled);
}
