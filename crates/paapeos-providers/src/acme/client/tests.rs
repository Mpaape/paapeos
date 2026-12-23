//! The files of a certificate, when it is due, and what an authority that
//! refuses leaves behind. Issuing from a real authority is
//! `tests/live_acme.rs`.

use super::*;
use rcgen::{date_time_ymd, CertificateParams, KeyPair};

/// 2026-01-01, 2026-03-02 and 2026-04-01 (60 and 90 days later).
const START: u64 = 1_767_225_600;
const TWO_THIRDS: u64 = START + 60 * 86_400;

/// A directory of the test's own, removed at the end.
struct Dir(
    PathBuf,
    #[expect(dead_code, reason = "removed when dropped")] tempfile::TempDir,
);

impl Dir {
    fn new(name: &str) -> Dir {
        let guard = tempfile::TempDir::with_prefix(format!("paapeos-acme-{name}-")).unwrap();
        let path = guard.path().join("d");
        std::fs::create_dir_all(&path).unwrap();
        Dir(path, guard)
    }
}

/// A zone nobody can write.
struct NoZone;

#[async_trait]
impl DnsChallenge for NoZone {
    async fn present(&self, _: &str, _: &str) -> ProviderResult<()> {
        Err(refused("no zone"))
    }
    async fn clean(&self, _: &str, _: &str) -> ProviderResult<()> {
        Ok(())
    }
}

fn settings(state_dir: &Path, names: &[&str]) -> Settings {
    Settings::new(
        "house",
        "House",
        names.iter().map(ToString::to_string).collect(),
        None,
        None,
        state_dir.to_path_buf(),
        "192.0.2.53:53".parse().unwrap(),
    )
    .unwrap()
}

fn client(settings: Settings) -> AcmeClient {
    AcmeClient::new(reqwest::Client::new(), settings, Box::new(NoZone))
}

/// A key and a certificate of 90 days for `names`.
fn made(names: &[&str]) -> (String, String) {
    let names: Vec<String> = names.iter().map(ToString::to_string).collect();
    let mut params = CertificateParams::new(names).unwrap();
    params.not_before = date_time_ymd(2026, 1, 1);
    params.not_after = date_time_ymd(2026, 4, 1);
    let key = KeyPair::generate().unwrap();
    let certificate = params.self_signed(&key).unwrap();
    (key.serialize_pem(), certificate.pem())
}

const NAMES: [&str; 2] = ["home.example.org", "*.home.example.org"];

#[tokio::test]
async fn it_is_due_without_a_certificate_after_two_thirds_and_when_the_order_changes() {
    let dir = Dir::new("due");
    let acme = client(settings(&dir.0, &NAMES));
    assert!(acme.due(START).await.unwrap(), "there is none yet");
    let before = acme.view().await.unwrap();
    assert_eq!(before.issued[0].ready, Some(false));
    assert_eq!(before.issued[0].hosts, NAMES);
    assert_eq!(before.issuers[0].kind, IssuerKind::Acme);
    let account = before.issuers[0].acme.as_ref().unwrap();
    assert!(account.staging, "the directory it starts with");
    assert_eq!(account.challenge, Challenge::Dns);

    acme.prepare().unwrap();
    let (key, chain) = made(&NAMES);
    acme.install(&key, &chain).unwrap();
    assert!(!acme.due(START).await.unwrap());
    assert!(!acme.due(TWO_THIRDS - 1).await.unwrap());
    assert!(acme.due(TWO_THIRDS).await.unwrap());
    assert_eq!(acme.renew(START, false).await.unwrap(), Renewal::NotDue);
    let issued = &acme.view().await.unwrap().issued[0];
    assert_eq!(issued.renew_at, Some(TWO_THIRDS));
    assert_eq!(issued.not_after, Some(START + 90 * 86_400));
    assert_eq!((issued.name.as_str(), issued.ready), ("house", Some(true)));

    // Another name, or another authority: the one in place no longer fits.
    let more = client(settings(&dir.0, &[NAMES[0], NAMES[1], "example.org"]));
    assert!(more.due(START).await.unwrap());
    let mut other = settings(&dir.0, &NAMES);
    other.directory = "https://acme.example.org/directory".into();
    let other = client(other);
    assert!(other.due(START).await.unwrap());
    assert_eq!(other.view().await.unwrap().issued[0].ready, Some(false));
    // A name taken out waits for the next renewal.
    assert!(!client(settings(&dir.0, &NAMES[..1]))
        .due(START)
        .await
        .unwrap());
}

#[test]
fn a_key_is_taken_only_with_its_own_chain_for_every_name() {
    let dir = Dir::new("pair");
    let acme = client(settings(&dir.0, &NAMES));
    acme.prepare().unwrap();
    let (key, chain) = made(&NAMES);
    acme.install(&key, &chain).unwrap();
    let (new_key, new_chain) = made(&NAMES);
    let (few_key, few_chain) = made(&NAMES[..1]);
    for (key, chain) in [
        (&key, &new_chain),
        (&new_key, &chain),
        (&few_key, &few_chain),
        (&new_key, &String::new()),
        (&String::new(), &new_chain),
    ] {
        let error = acme.install(key, chain).unwrap_err().to_string();
        assert!(!error.contains("PRIVATE"), "{error}");
    }
    let read = |file: &str| std::fs::read_to_string(dir.0.join("house").join(file)).unwrap();
    assert_eq!((read(KEY), read(CHAIN)), (key, chain), "nothing changed");
    acme.install(&new_key, &new_chain).unwrap();
    assert_eq!((read(KEY), read(CHAIN)), (new_key, new_chain));
    let left: Vec<_> = std::fs::read_dir(dir.0.join("house"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left.len(), 2, "{left:?}");
}

#[test]
fn a_swap_that_stopped_halfway_is_finished_or_dropped() {
    let dir = Dir::new("half");
    let at = |file: &str| dir.0.join(file);
    let read = |file: &str| std::fs::read_to_string(at(file)).unwrap();
    swap(&dir.0, "key 1", "chain 1").unwrap();

    // Before the first rename: the old pair stays.
    std::fs::write(next(&at(KEY)), "key 2").unwrap();
    std::fs::write(next(&at(CHAIN)), "cha").unwrap();
    finish_swap(&dir.0).unwrap();
    assert_eq!((read(KEY), read(CHAIN)), ("key 1".into(), "chain 1".into()));
    assert!(!next(&at(KEY)).exists() && !next(&at(CHAIN)).exists());

    // Between the two: the new pair is completed.
    std::fs::write(at(KEY), "key 3").unwrap();
    std::fs::write(next(&at(CHAIN)), "chain 3").unwrap();
    finish_swap(&dir.0).unwrap();
    assert_eq!((read(KEY), read(CHAIN)), ("key 3".into(), "chain 3".into()));
    finish_swap(&dir.0).unwrap();
}

#[cfg(unix)]
#[test]
fn only_the_servers_user_reads_the_files() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Dir::new("mode");
    let acme = client(settings(&dir.0, &NAMES));
    acme.prepare().unwrap();
    // A file somebody left there open to all is not written into.
    let stale = next(&dir.0.join("house").join(KEY));
    std::fs::write(&stale, "old").unwrap();
    std::fs::set_permissions(&stale, std::fs::Permissions::from_mode(0o644)).unwrap();
    let (key, chain) = made(&NAMES);
    acme.install(&key, &chain).unwrap();
    let mode = |path: &str| {
        let path = dir.0.join(path);
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    };
    for file in [
        "house/privkey.pem",
        "house/fullchain.pem",
        ".acme/house.issued.json",
    ] {
        assert_eq!(mode(file), 0o600, "{file}");
    }
    assert_eq!((mode("house"), mode(".acme")), (0o700, 0o700));
}

/// An authority that makes accounts and refuses every order.
async fn refusing() -> String {
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::{get, head, post};
    use axum::{Json, Router};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let directory = serde_json::json!({
        "newNonce": format!("{base}/nonce"),
        "newAccount": format!("{base}/account"),
        "newOrder": format!("{base}/order"),
    });
    let nonce = || HeaderMap::from_iter([("replay-nonce".parse().unwrap(), "n".parse().unwrap())]);
    let account = format!("{base}/account/1");
    let app = Router::new()
        .route("/directory", get(move || async move { Json(directory) }))
        .route("/nonce", head(move || async move { nonce() }))
        .route(
            "/account",
            post(move || async move {
                let mut headers = nonce();
                headers.insert("location", account.parse().unwrap());
                let body = Json(serde_json::json!({ "status": "valid" }));
                (StatusCode::CREATED, headers, body)
            }),
        )
        .route(
            "/order",
            post(|| async {
                let body = serde_json::json!({
                    "type": "urn:ietf:params:acme:error:rejectedIdentifier",
                    "detail": "home.example.org is on a list",
                });
                (StatusCode::FORBIDDEN, Json(body))
            }),
        );
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("{base}/directory")
}

#[tokio::test]
async fn a_refusal_says_why_keeps_the_certificate_and_carries_no_key() {
    let dir = Dir::new("refusal");
    let mut settings = settings(&dir.0, &NAMES);
    settings.directory = refusing().await;
    let acme = client(settings);
    acme.prepare().unwrap();
    let (key, chain) = made(&NAMES);
    acme.install(&key, &chain).unwrap();

    let error = acme.renew(START, true).await.unwrap_err();
    assert!(error.message().contains("is on a list"), "{error}");
    let file = dir.0.join(".acme").join("house.account.json");
    let first = std::fs::read_to_string(&file).unwrap();
    let kept: serde_json::Value = serde_json::from_str(&first).unwrap();
    let account_key = kept["credentials"]["key_pkcs8"].as_str().unwrap();
    assert!(account_key.len() > 40);
    for text in [format!("{error:?}"), format!("{acme:?}")] {
        assert!(!text.contains(account_key), "{text}");
        assert!(!text.contains(key.lines().nth(1).unwrap()), "{text}");
    }
    let place = dir.0.join("house");
    assert_eq!(std::fs::read_to_string(place.join(KEY)).unwrap(), key);
    assert_eq!(std::fs::read_to_string(place.join(CHAIN)).unwrap(), chain);

    // The same account the next time.
    acme.renew(START, true).await.unwrap_err();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), first);

    // An account file that cannot be read says so, without what it holds.
    std::fs::write(&file, format!("{{\"directory\": \"{account_key}\"")).unwrap();
    let error = format!("{:?}", acme.renew(START, true).await.unwrap_err());
    assert!(error.contains("account") && !error.contains(account_key));
}

#[tokio::test]
async fn a_state_dir_that_is_not_there_is_said_before_anything_is_asked() {
    let dir = Dir::new("missing");
    let mut settings = settings(&dir.0.join("not-mounted"), &NAMES);
    settings.directory = "http://127.0.0.1:1/directory".into();
    let error = client(settings).renew(START, true).await.unwrap_err();
    assert!(error.message().contains("options.state_dir"), "{error}");
    assert!(!dir.0.join("not-mounted").exists());
}

#[test]
fn wrong_options_name_the_option() {
    let files = tempfile::TempDir::with_prefix("paapeos-acme-").unwrap();
    let state = files.path().to_path_buf();
    let new = |names: &[&str], directory: Option<&str>, contact: Option<&str>, state: &Path| {
        Settings::new(
            "house",
            "House",
            names.iter().map(ToString::to_string).collect(),
            directory.map(str::to_string),
            contact.map(str::to_string),
            state.to_path_buf(),
            "192.0.2.53:53".parse().unwrap(),
        )
    };
    for names in [
        &[][..],
        &["nas"],
        &["a.*.example.org"],
        &["*.*.example.org"],
        &["https://example.org"],
        &["192.0.2.4"],
    ] {
        let error = new(names, None, None, &state).unwrap_err();
        assert!(error.contains("options.names"), "{names:?}: {error}");
    }
    let names = &["Home.example.org.", "home.example.org"][..];
    let error = new(names, Some("http://acme.example.org"), None, &state).unwrap_err();
    assert!(error.contains("options.directory"));
    let error = new(names, None, Some("ana"), &state).unwrap_err();
    assert!(error.contains("options.contact"));
    let error = new(names, None, None, Path::new("certs")).unwrap_err();
    assert!(error.contains("options.state_dir"));
    let good = new(names, None, Some("ana@example.org"), &state).unwrap();
    assert_eq!(good.names, ["home.example.org"]);
    assert_eq!(good.contact.as_deref(), Some("mailto:ana@example.org"));
}
