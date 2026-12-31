//! Signing in against a real paapeOS router on a loopback port: the
//! program sends a name and a password, or asks for a code that a person
//! approves from a browser; the credential lands in the vault, and a revoked
//! credential is forgotten. What such a router does not answer at will, a
//! server of the test's own does ([`answers`]).

use axum::routing::{get, post};
use axum::{http::StatusCode, Json, Router};
use paapeos_app::Service;
use paapeos_client::{Client, ClientConfig, ClientError};
use paapeos_core::config::Config;
use paapeos_core::presentation::i18n::I18n;
use paapeos_core::roster::Roster;
use paapeos_core::session::{ApplicationSignIn, CodeSignIn, PasswordSignIn};
use paapeos_desktop::links::{Declared, DeclaredApp};
use paapeos_desktop::signin::{
    self, AsksCode, CodeError, CodeRefused, Credential, PasswordError, Refused, Standing, Start,
    TypedCode, Wake,
};
use paapeos_desktop::vault::{Keeper, Kept, MemoryVault, Vault};
use paapeos_store::MemoryStore;
use paapeos_web::auth::{hash_token, Auth, AuthSettings, ServerCommand};
use paapeos_web::{router, AppState, ServerSettings};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const OPERATOR: &str = "paapeos_operator-token-0123456789abcdef";
/// What the server's own command shows to be answered.
const KEY: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
/// The password of the user `ana`.
const PASSWORD: &str = "a long walk home";

/// Serves a lab on a loopback port, in token mode or open, and returns its
/// address.
async fn serve(open: bool) -> String {
    let settings: AuthSettings = if open {
        AuthSettings::default()
    } else {
        toml::from_str(&format!(
            "mode = \"token\"\n[[tokens]]\nname = \"owner\"\nrole = \"operator\"\nsha256 = \"{}\"\n",
            hash_token(OPERATOR)
        ))
        .unwrap()
    };
    let store = Arc::new(MemoryStore::default());
    let service = Service::new(Default::default(), Vec::new(), Duration::from_millis(500))
        .with_audit(store.clone());
    let auth = Auth::from_settings(&settings)
        .unwrap()
        .with_sessions(store.clone(), store.clone(), true)
        .with_credentials(store.clone(), store.clone())
        .with_passwords(store.clone(), store)
        .with_command(ServerCommand {
            key: Some(KEY.to_string()),
            ..ServerCommand::default()
        });
    let people = "[people.ana]\nrole = \"member\"\n".parse().unwrap();
    auth.set_roster(Roster::from_table(&people).unwrap());
    let app = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth,
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    // The server's own command is known by where it asks from.
    let app = app.into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{address}")
}

/// The server's own command gives the user `ana` her password.
async fn give_a_password(url: &str) {
    let given = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .post(format!("{url}/local/v1/password"))
        .header("authorization", format!("Local {KEY}"))
        .json(&json!({ "user": "ana", "password": PASSWORD }))
        .send()
        .await
        .unwrap();
    assert!(given.status().is_success(), "{given:?}");
}

/// A server of the test's own, with these routes.
async fn answers(routes: Router) -> ClientConfig {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    config(&url)
}

/// What the page sends: this name with this password.
fn typed(name: &str, password: &str) -> PasswordSignIn {
    PasswordSignIn {
        name: name.into(),
        password: password.into(),
        device: signin::device_name(),
    }
}

fn config(url: &str) -> ClientConfig {
    ClientConfig::new(url)
        .unwrap()
        .system_proxy(false)
        .with_timeout(Duration::from_secs(5))
}

/// Approves `pending` from a browser signed in with the owner's token, as the
/// approval page's form does: with the verification code the program shows,
/// naming it `name`.
async fn approve(url: &str, pending: &signin::Pending, name: &str) {
    let user_code = pending.user_code.as_str();
    let shown = pending
        .verification
        .as_deref()
        .expect("the code to compare");
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .unwrap();
    let signed_in = http
        .post(format!("{url}/login"))
        .form(&[("token", OPERATOR), ("next", "/")])
        .send()
        .await
        .unwrap();
    let cookie = signed_in.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let page = http
        .get(format!("{url}/device?code={user_code}"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let marker = "name=\"csrf\" value=\"";
    let start = page.find(marker).expect("the approval form") + marker.len();
    let csrf = &page[start..start + 64];
    let status = http
        .post(format!("{url}/device"))
        .header("cookie", &cookie)
        .form(&[
            ("code", user_code),
            ("role", "viewer"),
            ("name", name),
            ("typed", shown),
            ("decision", "approve"),
            ("csrf", csrf),
        ])
        .send()
        .await
        .unwrap()
        .status();
    assert!(
        status.is_success() || status.is_redirection(),
        "approval: {status}"
    );
}

#[tokio::test]
async fn a_new_desktop_signs_in_by_approval_and_stays_signed_in() {
    let url = serve(false).await;
    let config = config(&url);
    let vault = Arc::new(MemoryVault::default());
    let keeper = Keeper::new(Box::new(SharedVault(vault.clone())));

    assert_eq!(
        signin::start(&config, &keeper).await.unwrap(),
        Start::SignIn { password: false }
    );

    let client = Client::new(config.clone()).unwrap();
    let pending = signin::ask(&client, &signin::device_name()).await.unwrap();
    assert_eq!(pending.user_code.len(), 9, "{}", pending.user_code);
    assert!(pending
        .verification_uri_complete
        .contains(&pending.user_code));
    assert!(pending
        .qr_svg
        .as_deref()
        .is_some_and(|svg| svg.contains("<svg")));

    approve(&url, &pending, "desktop").await;
    let credential = signin::wait(&client, &pending, &Wake::default())
        .await
        .unwrap();
    assert!(credential.expose().starts_with("paapeos_device_"));
    assert_eq!(
        signin::finish(&config, &keeper, &credential),
        Kept::InTheVault
    );
    let server = config.base().as_str();
    assert_eq!(
        vault.load(server).unwrap().as_deref(),
        Some(credential.expose())
    );

    // The next start finds it, and the server knows who it is.
    match signin::start(&config, &keeper).await.unwrap() {
        Start::SignedIn {
            credential: kept,
            name,
        } => {
            assert_eq!(kept, credential);
            assert_eq!(name, "owner/desktop");
        }
        other => panic!("expected to be signed in, got {other:?}"),
    }

    // Revoked from another device: the next start forgets it and asks again.
    let owner = Client::new(config.clone().with_token(OPERATOR)).unwrap();
    let sessions = owner.sessions().await.unwrap();
    let paapeos_core::Section::Ready(sessions) = sessions.sessions else {
        panic!("the sessions are listed");
    };
    let device = sessions
        .iter()
        .find(|session| session.name == "owner/desktop")
        .expect("the desktop is listed under Devices");
    owner.revoke_session(&device.id).await.unwrap();
    assert_eq!(
        signin::start(&config, &keeper).await.unwrap(),
        Start::SignIn { password: false }
    );
    assert_eq!(vault.load(server).unwrap(), None);
}

#[tokio::test]
async fn a_server_with_no_sign_in_is_opened_as_it_is() {
    let url = serve(true).await;
    let keeper = Keeper::new(Box::new(MemoryVault::default()));
    assert_eq!(
        signin::start(&config(&url), &keeper).await.unwrap(),
        Start::Open
    );
}

#[tokio::test]
async fn an_unreachable_server_keeps_the_credential() {
    let vault = Arc::new(MemoryVault::default());
    let keeper = Keeper::new(Box::new(SharedVault(vault.clone())));
    // A port nothing listens on.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let config = config(&url);
    let server = config.base().as_str().to_string();
    vault.store(&server, "paapeos_device_kept").unwrap();
    assert!(signin::start(&config, &keeper).await.is_err());
    assert_eq!(
        vault.load(&server).unwrap().as_deref(),
        Some("paapeos_device_kept")
    );
}

/// A vault the test keeps a handle on.
struct SharedVault(Arc<MemoryVault>);

impl Vault for SharedVault {
    fn load(&self, server: &str) -> Result<Option<String>, paapeos_desktop::vault::VaultError> {
        self.0.load(server)
    }
    fn store(
        &self,
        server: &str,
        credential: &str,
    ) -> Result<(), paapeos_desktop::vault::VaultError> {
        self.0.store(server, credential)
    }
    fn forget(&self, server: &str) -> Result<(), paapeos_desktop::vault::VaultError> {
        self.0.forget(server)
    }
}

#[tokio::test]
async fn a_refusal_forgets_the_credential_only_once_the_server_confirms_it() {
    let url = serve(false).await;
    let config = config(&url);
    let vault = Arc::new(MemoryVault::default());
    let keeper = Keeper::new(Box::new(SharedVault(vault.clone())));
    let client = Client::new(config.clone()).unwrap();
    let pending = signin::ask(&client, &signin::device_name()).await.unwrap();
    approve(&url, &pending, "desktop").await;
    let credential = signin::wait(&client, &pending, &Wake::default())
        .await
        .unwrap();
    let _ = signin::finish(&config, &keeper, &credential);
    let server = config.base().as_str().to_string();

    // One refused request (a route it may not call, a moment of trouble)
    // does not cost the device its credential.
    let asked = Some(&credential);
    assert_eq!(
        signin::confirm_revoked(&config, asked, &keeper)
            .await
            .unwrap(),
        Standing::Same
    );
    assert_eq!(
        vault.load(&server).unwrap().as_deref(),
        Some(credential.expose())
    );

    // Revoked for real: the server says so, and the credential is forgotten.
    let owner = Client::new(config.clone().with_token(OPERATOR)).unwrap();
    let paapeos_core::Section::Ready(sessions) = owner.sessions().await.unwrap().sessions else {
        panic!("the sessions are listed");
    };
    let device = sessions.iter().find(|s| s.name == "owner/desktop").unwrap();
    owner.revoke_session(&device.id).await.unwrap();
    assert_eq!(
        signin::confirm_revoked(&config, asked, &keeper)
            .await
            .unwrap(),
        Standing::Revoked
    );
    assert_eq!(vault.load(&server).unwrap(), None);
}

#[tokio::test]
async fn a_newer_sign_in_is_not_forgotten_for_the_one_that_was_asked_about() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = config(&format!("http://{}", listener.local_addr().unwrap()));
    let server = config.base().as_str().to_string();
    let vault = Arc::new(MemoryVault::default());
    vault.store(&server, "paapeos_device_old").unwrap();
    // The person signs in again while the server is being asked.
    let again = (vault.clone(), server.clone());
    let app = axum::Router::new().fallback(move || async move {
        again.0.store(&again.1, "paapeos_device_new").unwrap();
        axum::http::StatusCode::UNAUTHORIZED
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let keeper = Keeper::new(Box::new(SharedVault(vault.clone())));
    let old = Credential::new("paapeos_device_old");
    assert_eq!(
        signin::confirm_revoked(&config, Some(&old), &keeper)
            .await
            .unwrap(),
        Standing::Same
    );
    assert_eq!(
        vault.load(&server).unwrap().as_deref(),
        Some("paapeos_device_new")
    );
}

#[tokio::test]
async fn a_server_that_let_everybody_in_is_left_only_when_it_asks_for_a_sign_in() {
    let keeper = Keeper::new(Box::new(MemoryVault::default()));
    // It answers 401 to actions while it is open, and that says nothing.
    for (open, standing) in [(true, Standing::Same), (false, Standing::AsksNow)] {
        let config = config(&serve(open).await);
        assert_eq!(
            signin::confirm_revoked(&config, None, &keeper)
                .await
                .unwrap(),
            standing
        );
    }
}

#[tokio::test]
async fn a_user_with_a_password_signs_in_with_no_other_device() {
    let url = serve(false).await;
    let config = config(&url);
    let vault = Arc::new(MemoryVault::default());
    let keeper = Keeper::new(Box::new(SharedVault(vault.clone())));
    // Nobody has one: the page of before.
    assert_eq!(
        signin::start(&config, &keeper).await.unwrap(),
        Start::SignIn { password: false }
    );
    let nobody = signin::with_password(&config, typed("ana", PASSWORD)).await;
    assert!(
        matches!(nobody, Err(PasswordError::NotOffered)),
        "{nobody:?}"
    );

    give_a_password(&url).await;
    assert_eq!(
        signin::start(&config, &keeper).await.unwrap(),
        Start::SignIn { password: true }
    );
    for (name, password) in [("ana", "another walk home"), ("zed", PASSWORD)] {
        let refused = signin::with_password(&config, typed(name, password)).await;
        assert!(
            matches!(refused, Err(PasswordError::Refused(Refused::Wrong))),
            "{refused:?}"
        );
    }
    assert_eq!(vault.load(config.base().as_str()).unwrap(), None);

    let credential = signin::with_password(&config, typed("ana", PASSWORD))
        .await
        .unwrap();
    assert!(credential.expose().starts_with("paapeos_device_"));
    assert_eq!(
        signin::finish(&config, &keeper, &credential),
        Kept::InTheVault
    );
    match signin::start(&config, &keeper).await.unwrap() {
        Start::SignedIn {
            credential: kept,
            name,
        } => assert_eq!((kept, name.as_str()), (credential, "ana")),
        other => panic!("expected to be signed in, got {other:?}"),
    }
}

/// The server sends the credential only to who sent the password in the body
/// of the request: never in its address.
#[tokio::test]
async fn each_answer_to_a_password_is_told_apart() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let refusal = |status: u16, body: Value| {
        let sent = sent.clone();
        Router::new().route(
            "/api/v1/session/password",
            post(move |uri: axum::http::Uri, body_: String| async move {
                sent.lock().unwrap().push((uri.to_string(), body_));
                (StatusCode::from_u16(status).unwrap(), Json(body))
            }),
        )
    };
    let ask = |routes: Router| async {
        signin::with_password(&answers(routes).await, typed("ana", PASSWORD))
            .await
            .unwrap_err()
    };
    let wait =
        |retry_after: Value| json!({ "error": "too_many_attempts", "retry_after": retry_after });
    for (told, said) in [(json!(90), 90), (Value::Null, 60)] {
        let error = ask(refusal(429, wait(told))).await;
        assert!(
            matches!(error, PasswordError::Refused(Refused::TooMany { wait }) if wait == said),
            "{error:?}"
        );
    }
    let error = ask(refusal(404, json!({ "error": "not_offered" }))).await;
    assert!(matches!(error, PasswordError::NotOffered), "{error:?}");
    // The server is there and cannot now: as one that does not answer, which
    // is asked again.
    let error = ask(refusal(503, json!({ "error": "unavailable" }))).await;
    let PasswordError::Client(error) = error else {
        panic!("{error:?}")
    };
    assert!(error.failure().unwrap().0.recovers(), "{error:?}");
    // What stands before the server, and a word of a newer one.
    let error = ask(refusal(502, json!("<html>"))).await;
    assert!(
        matches!(&error, PasswordError::Client(error) if error.failure().unwrap().0.recovers()),
        "{error:?}"
    );
    let error = ask(refusal(400, json!({ "error": "something_new" }))).await;
    assert!(
        matches!(&error, PasswordError::Client(ClientError::Decode { .. })),
        "{error:?}"
    );
    assert!(!format!("{error:?} {error}").contains(PASSWORD));

    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 6);
    for (address, body) in sent.iter() {
        assert_eq!(address, "/api/v1/session/password");
        let body: PasswordSignIn = serde_json::from_str(body).unwrap();
        assert_eq!(body, typed("ana", PASSWORD));
        assert!(body.device.starts_with("paapeOS desktop"));
    }
}

/// A user with a second factor (ADR 90): the ticket goes with the code, and
/// each answer has its page.
#[tokio::test]
async fn a_code_is_sent_with_the_ticket_of_its_sign_in() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let kept = sent.clone();
    let code = move |Json(ask): Json<CodeSignIn>| async move {
        let refused =
            |status: u16, body: Value| (StatusCode::from_u16(status).unwrap(), Json(body));
        let answer = match ask.code.as_str() {
            "123456" => refused(
                200,
                json!({
                    "access_token": "paapeos_device_a_b", "token_type": "Bearer",
                    "expires_in": 3600, "session": "s1", "name": "ana", "role": "member"
                }),
            ),
            "late" => refused(401, json!({ "error": "sign_in_over" })),
            "often" => refused(
                429,
                json!({ "error": "too_many_attempts", "retry_after": 90 }),
            ),
            "down" => refused(503, json!({ "error": "unavailable" })),
            _ => refused(401, json!({ "error": "wrong_code" })),
        };
        kept.lock().unwrap().push(ask.ticket);
        answer
    };
    let asks = json!({ "error": "second_factor", "ticket": "the ticket" });
    let routes = Router::new()
        .route(
            "/api/v1/session/password",
            post(move || async move { (StatusCode::UNAUTHORIZED, Json(asks)) }),
        )
        .route("/api/v1/session/code", post(code));
    let config = answers(routes).await;
    let asked = signin::with_password(&config, typed("ana", PASSWORD)).await;
    let Err(PasswordError::AsksCode(asks)) = asked else {
        panic!("{asked:?}")
    };
    assert_eq!(asks.name, "ana");
    assert!(!format!("{asks:?}").contains("the ticket"));
    let with = |code: &str| signin::with_code(&config, &asks, TypedCode(code.into()));
    let wrong = with("000000").await;
    assert!(
        matches!(wrong, Err(CodeError::Refused(CodeRefused::Wrong))),
        "{wrong:?}"
    );
    let often = with("often").await;
    assert!(
        matches!(
            often,
            Err(CodeError::Refused(CodeRefused::TooMany { wait: 90 }))
        ),
        "{often:?}"
    );
    assert!(matches!(with("late").await, Err(CodeError::Over)));
    let down = with("down").await;
    assert!(
        matches!(&down, Err(CodeError::Client(error)) if error.failure().unwrap().0.recovers()),
        "{down:?}"
    );
    let credential = with("123456").await.unwrap();
    assert_eq!(credential.expose(), "paapeos_device_a_b");
    assert_eq!(*sent.lock().unwrap(), ["the ticket"; 5]);
}

/// The telephone keeps it while the person reads the code in another
/// application, and no longer than the server does.
/// The window of an application goes only where that application takes a
/// ticket, whatever a server answers, and the credential goes to the server.
#[tokio::test]
async fn a_window_is_let_in_at_its_own_application_alone() {
    let apps = [paapeos_core::model::App {
        place: None,
        name: "Tasks".into(),
        url: "https://tasks.homelab.example".into(),
        category: "apps".into(),
        source: paapeos_core::model::AppSource::Declared,
        health: paapeos_core::model::Health::Up,
        sign_in: None,
        found: Default::default(),
        checked_at: None,
    }];
    let page = "https://tasks.homelab.example/week";
    let server = "https://paapeos.homelab.example".parse().unwrap();
    let declared = Declared::from_lists(&server, &[], &apps);
    let app: DeclaredApp = declared.find(&page.parse().unwrap()).unwrap().clone();
    let asked = ApplicationSignIn {
        to: page.into(),
        attempt: "A".repeat(43),
    };
    let own = "https://tasks.homelab.example/.paapeos/enter?ticket=x";
    for (answer, taken) in [
        (own, true),
        (
            "https://notes.homelab.example/.paapeos/enter?ticket=x",
            false,
        ),
        ("https://tasks.homelab.example/other?ticket=x", false),
        (
            "http://tasks.homelab.example/.paapeos/enter?ticket=x",
            false,
        ),
        ("javascript:alert(1)", false),
        ("", false),
    ] {
        let heard: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
        let kept = heard.clone();
        let hears = move |headers: axum::http::HeaderMap, Json(body): Json<Value>| async move {
            let who = headers["authorization"].to_str().unwrap().to_string();
            kept.lock().unwrap().push((who, body));
            Json(json!({ "enter": answer }))
        };
        let routes = Router::new().route("/api/v1/session/application", post(hears));
        let config = answers(routes).await.with_token("synthetic");
        let entrance = signin::enter(config, &app, &asked).await;
        assert_eq!(entrance.is_some(), taken, "{answer}");
        let sent = json!({ "to": page, "try": asked.attempt });
        assert_eq!(
            *heard.lock().unwrap(),
            [("Bearer synthetic".to_string(), sent)]
        );
    }
    // A server that refuses, or is older than the question, lets nobody in.
    for status in [StatusCode::FORBIDDEN, StatusCode::NOT_FOUND] {
        let refuses = move || async move { (status, Json(json!({ "error": "no" }))) };
        let routes = Router::new().route("/api/v1/session/application", post(refuses));
        let config = answers(routes).await.with_token("synthetic");
        assert_eq!(signin::enter(config, &app, &asked).await, None);
    }
}

#[test]
fn a_sign_in_that_waits_for_a_code_is_kept_for_five_minutes() {
    let now = 1_800_000_000;
    let asks = AsksCode::new("ana", "the ticket", now);
    let kept = asks.stored();
    assert_eq!(AsksCode::restore(&kept, now + 299), Some(asks));
    for (text, at) in [(kept.as_str(), now + 300), (&kept, now - 1), ("{}", now)] {
        assert_eq!(AsksCode::restore(text, at), None, "{at}");
    }
}

#[tokio::test]
async fn only_a_server_that_announces_it_is_asked_with_a_password() {
    let version = |body: Value| {
        Router::new().route("/api/v1/version", get(move || async move { Json(body) }))
    };
    let takes = |routes: Router| async {
        let client = Client::new(answers(routes).await).unwrap();
        signin::takes_password(&client).await
    };
    let of = |features: Value| json!({ "name": "paapeos", "version": "0.17.0", "api": 1, "features": features });
    assert!(takes(version(of(json!(["pool", "password"]))))
        .await
        .unwrap());
    assert!(!takes(version(of(json!(["pool"])))).await.unwrap());
    // Older than the features, or than the question.
    let older = json!({ "name": "paapeos", "version": "0.9.0" });
    assert!(!takes(version(older)).await.unwrap());
    assert!(!takes(Router::new()).await.unwrap());
    // One that serves only newer programs says so when a code is asked for.
    let newer = json!({
        "name": "paapeos", "version": "9.1.0", "api": 1, "min_client": "9.0.0",
        "features": ["password"]
    });
    assert!(!takes(version(newer)).await.unwrap());
    // A server that is away is no older server.
    let away = Router::new().fallback(|| async { StatusCode::BAD_GATEWAY });
    assert!(takes(away).await.is_err());
}

/// The server's rule of polling is five seconds; here it is ten minutes, so
/// that only being asked at once ends the wait in time.
#[tokio::test]
async fn whoever_comes_back_has_the_server_asked_at_once() {
    let approved = Arc::new(Mutex::new(false));
    let polls = Arc::new(Mutex::new(0));
    let (answer, polled) = (approved.clone(), polls.clone());
    let routes = Router::new()
        .route(
            "/api/v1/device/code",
            post(|| async {
                Json(json!({
                    "device_code": "r1.secret", "user_code": "BCDF-GHJK",
                    "verification_uri": "https://paapeos.homelab.example/device",
                    "verification_uri_complete": "https://paapeos.homelab.example/device?code=BCDF-GHJK",
                    "expires_in": 900, "interval": 600
                }))
            }),
        )
        .route(
            "/api/v1/device/token",
            post(move || async move {
                *polled.lock().unwrap() += 1;
                if *answer.lock().unwrap() {
                    let credential = json!({
                        "access_token": "paapeos_device_a_b", "token_type": "Bearer",
                        "expires_in": 3600, "session": "s1", "name": "ana", "role": "member"
                    });
                    (StatusCode::OK, Json(credential))
                } else {
                    let waits = json!({ "error": "authorization_pending" });
                    (StatusCode::BAD_REQUEST, Json(waits))
                }
            }),
        );
    let client = Client::new(answers(routes).await).unwrap();
    let pending = signin::ask(&client, "a phone").await.unwrap();
    let wake = Wake::default();
    let waits = tokio::spawn({
        let wake = wake.clone();
        async move { signin::wait(&client, &pending, &wake).await }
    });
    // They come back too early: the server is asked, and the wait goes on.
    wake.now();
    let asked = async {
        while *polls.lock().unwrap() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), asked)
        .await
        .expect("the server was asked");
    assert!(!waits.is_finished());
    // Approved while they were away.
    *approved.lock().unwrap() = true;
    wake.now();
    let credential = tokio::time::timeout(Duration::from_secs(20), waits)
        .await
        .expect("asked at once")
        .unwrap()
        .unwrap();
    assert_eq!(credential.expose(), "paapeos_device_a_b");
    assert_eq!(*polls.lock().unwrap(), 2);
}
