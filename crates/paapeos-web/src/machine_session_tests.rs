//! The machine pool and sessions together: a machine's credential (ADR 10)
//! is a bearer token like a person's, but it never opens a browser session,
//! never sees or revokes one, and never looks at or decides on a device
//! that asks to sign in (ADR 12). The session rules for people hold with
//! the extra role.

use super::*;
use axum::body::Body;
use axum::http::Request;
use paapeos_app::pool::Pool;
use paapeos_app::Providers;
use paapeos_core::api::pool::{EnrolmentCreated, JoinResponse};
use paapeos_core::pool::{Arch, Os, PoolSettings, Registration, RunnerKind};
use paapeos_core::ports::{ManualClock, SessionStore};
use paapeos_store::MemoryStore;
use serde_json::{json, Value};
use std::time::Duration;
use tower::ServiceExt;

const OPERATOR: &str = "paapeos_operator-token-0123456789abcdef";
const VIEWER: &str = "paapeos_viewer-token-0123456789abcdef";
const BROWSER: &str = "Mozilla/5.0 (Android 14; Mobile; rv:133.0) Gecko/133.0 Firefox/133.0";
const FORM: (&str, &str) = ("content-type", "application/x-www-form-urlencoded");

struct Lab {
    router: Router,
    store: Arc<MemoryStore>,
}

/// A server with the pool on and its sessions in `store`.
fn lab() -> Lab {
    let raw = format!(
        "mode = \"token\"\n\
         [[tokens]]\nname = \"phone\"\nrole = \"operator\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"tv\"\nrole = \"viewer\"\nsha256 = \"{}\"\n",
        auth::hash_token(OPERATOR),
        auth::hash_token(VIEWER)
    );
    let settings: auth::AuthSettings = toml::from_str(&raw).unwrap();
    let store = Arc::new(MemoryStore::default());
    let clock = Arc::new(ManualClock::new(1_000_000));
    let pool_settings = PoolSettings {
        enabled: true,
        ..PoolSettings::default()
    };
    let pool = Arc::new(Pool::new(
        store.clone(),
        store.clone(),
        clock,
        pool_settings,
    ));
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
        .with_audit(store.clone())
        .with_pool(pool);
    let router = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&settings).unwrap().with_sessions(
            store.clone(),
            store.clone(),
            true,
        ),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    });
    Lab { router, store }
}

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }

    fn read<T: serde::de::DeserializeOwned>(&self) -> T {
        assert_eq!(self.status, StatusCode::OK, "{}", self.body);
        serde_json::from_str(&self.body).unwrap()
    }

    fn sets_a_session(&self) -> bool {
        self.headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .any(|value| {
                value.starts_with(&format!("{}=", auth::SESSION_COOKIE))
                    && !value.contains("Max-Age=0")
            })
    }

    fn location(&self) -> &str {
        self.headers
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
    }
}

async fn call(lab: &Lab, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Answer {
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = lab
        .router
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    Answer {
        status,
        headers,
        body: String::from_utf8_lossy(&bytes).to_string(),
    }
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

/// Signs in on the sign-in page; returns the cookie's `name=value`.
async fn sign_in(lab: &Lab, token: &str) -> String {
    let answer = call(
        lab,
        "POST",
        "/login",
        &[FORM, ("user-agent", BROWSER)],
        &format!("token={token}&next=%2F&remember=on"),
    )
    .await;
    assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.body);
    let set = answer
        .headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with(&format!("{}=", auth::SESSION_COOKIE)))
        .expect("a session cookie")
        .to_string();
    set.split(';').next().unwrap().to_string()
}

fn registration() -> Registration {
    let mut registration = Registration::new(
        "builder",
        "identity-of-builder-000000",
        Arch::Amd64,
        Os::Linux,
        4,
        8 << 30,
        vec![RunnerKind::Process],
    );
    registration.disk_bytes = 100 << 30;
    registration
}

/// A machine joins the pool with an operator's enrolment token; returns its
/// credential.
async fn machine(lab: &Lab) -> String {
    let operator = bearer(OPERATOR);
    let created: EnrolmentCreated = call(
        lab,
        "POST",
        "/api/v1/pool/enrolments",
        &[
            ("authorization", &operator),
            ("content-type", "application/json"),
        ],
        &json!({ "note": "test" }).to_string(),
    )
    .await
    .read();
    let joined: JoinResponse = call(
        lab,
        "POST",
        "/api/v1/pool/join",
        &[("content-type", "application/json")],
        &json!({ "token": created.token, "registration": registration() }).to_string(),
    )
    .await
    .read();
    joined.credential
}

/// The ids and names of the sessions `credential` may list; every one is a
/// person's.
async fn listed(lab: &Lab, credential: (&str, &str)) -> Vec<(String, String)> {
    let answer = call(lab, "GET", "/api/v1/sessions", &[credential], "").await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    let data = answer.json()["sessions"]["data"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut sessions: Vec<(String, String)> = Vec::new();
    for session in &data {
        let role = session["role"].as_str().unwrap_or_default();
        assert!(role == "viewer" || role == "operator", "{session}");
        sessions.push((
            session["id"].as_str().unwrap_or_default().to_string(),
            session["name"].as_str().unwrap_or_default().to_string(),
        ));
    }
    sessions.sort();
    sessions
}

fn id_of(cookie: &str) -> String {
    cookie
        .split_once('=')
        .unwrap()
        .1
        .split('.')
        .next()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn a_machine_neither_sees_nor_revokes_a_session() {
    let lab = lab();
    let phone = sign_in(&lab, OPERATOR).await;
    let tv = sign_in(&lab, VIEWER).await;
    let credential = machine(&lab).await;
    let machine = bearer(&credential);

    let list = call(
        &lab,
        "GET",
        "/api/v1/sessions",
        &[("authorization", &machine)],
        "",
    )
    .await;
    assert_eq!(list.status, StatusCode::FORBIDDEN, "{}", list.body);
    assert!(!list.body.contains(&id_of(&phone)));
    for target in [id_of(&phone), id_of(&tv)] {
        let revoke = call(
            &lab,
            "DELETE",
            &format!("/api/v1/sessions/{target}"),
            &[("authorization", &machine)],
            "",
        )
        .await;
        assert_eq!(revoke.status, StatusCode::FORBIDDEN, "{}", revoke.body);
    }
    // The Devices page sends it to sign in, as a person, and shows nothing.
    let page = call(&lab, "GET", "/sessions", &[("authorization", &machine)], "").await;
    assert_eq!(page.status, StatusCode::SEE_OTHER);
    assert!(page.location().starts_with("/login"), "{}", page.location());
    assert!(!page.body.contains(&id_of(&phone)));
    let form = call(
        &lab,
        "POST",
        "/sessions/revoke",
        &[("authorization", &machine), FORM],
        &format!("id={}&csrf=none", id_of(&phone)),
    )
    .await;
    assert_ne!(form.status, StatusCode::OK);
    assert!(form.location().starts_with("/login"), "{}", form.location());

    // Both people are still signed in, and still see what they saw.
    assert_eq!(lab.store.sessions().await.unwrap().len(), 2);
    let operator_sees = listed(&lab, ("cookie", &phone)).await;
    assert_eq!(operator_sees.len(), 2, "an operator sees every session");
    let viewer_sees = listed(&lab, ("cookie", &tv)).await;
    assert_eq!(
        viewer_sees,
        vec![(id_of(&tv), "tv".to_string())],
        "a viewer sees only its own token's sessions"
    );
    let viewer_bearer = bearer(VIEWER);
    assert_eq!(
        listed(&lab, ("authorization", &viewer_bearer)).await,
        viewer_sees
    );
    assert!(
        operator_sees
            .iter()
            .chain(&viewer_sees)
            .all(|(_, name)| name == "phone" || name == "tv"),
        "a machine never has a session: {operator_sees:?}"
    );
}

#[tokio::test]
async fn a_machine_cannot_approve_a_device_or_sign_in_as_a_person() {
    let lab = lab();
    let credential = machine(&lab).await;
    let machine = bearer(&credential);
    let code = call(
        &lab,
        "POST",
        "/api/v1/device/code",
        &[FORM, ("host", "lab.test"), ("x-forwarded-proto", "https")],
        "client_id=paapeos&device_name=laptop",
    )
    .await;
    assert_eq!(code.status, StatusCode::OK, "{}", code.body);
    let code = code.json();
    let user_code = code["user_code"].as_str().unwrap().to_string();
    let device_code = code["device_code"].as_str().unwrap().to_string();

    let approve_page = call(
        &lab,
        "GET",
        &format!("/device?code={user_code}"),
        &[("authorization", &machine)],
        "",
    )
    .await;
    assert_eq!(approve_page.status, StatusCode::SEE_OTHER);
    assert!(approve_page.location().starts_with("/login"));
    assert!(!approve_page.body.contains("laptop"));
    for role in ["operator", "viewer", "machine"] {
        let decided = call(
            &lab,
            "POST",
            "/device",
            &[("authorization", &machine), FORM],
            &format!("code={user_code}&role={role}&decision=approve&csrf=none"),
        )
        .await;
        assert_eq!(decided.status, StatusCode::SEE_OTHER, "{}", decided.body);
        assert!(decided.location().starts_with("/login"));
    }
    let poll = call(
        &lab,
        "POST",
        "/api/v1/device/token",
        &[FORM],
        &format!(
            "grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code&device_code={device_code}"
        ),
    )
    .await;
    assert_eq!(poll.status, StatusCode::BAD_REQUEST, "{}", poll.body);
    assert_eq!(
        poll.json()["error"],
        "authorization_pending",
        "the device still waits for a person"
    );

    // Its credential is not a token of `[[auth.tokens]]`: typed on the
    // sign-in page it opens nothing.
    let signed_in = call(
        &lab,
        "POST",
        "/login",
        &[FORM, ("user-agent", BROWSER)],
        &format!("token={credential}&next=%2F&remember=on"),
    )
    .await;
    assert!(!signed_in.sets_a_session(), "{:?}", signed_in.headers);
    assert!(lab.store.sessions().await.unwrap().is_empty());

    // A device credential is never taken for a machine's, and a machine's
    // for a device's.
    let forged = bearer(&format!("{}{credential}", auth::DEVICE_CREDENTIAL_PREFIX));
    let whoami = call(
        &lab,
        "GET",
        "/api/v1/whoami",
        &[("authorization", &forged)],
        "",
    )
    .await;
    assert_eq!(whoami.status, StatusCode::UNAUTHORIZED, "{}", whoami.body);
    // The machine still works on its own routes, and only there.
    let session = call(
        &lab,
        "POST",
        "/api/v1/pool/session",
        &[
            ("authorization", &machine),
            ("content-type", "application/json"),
        ],
        &json!({ "registration": registration() }).to_string(),
    )
    .await;
    assert_eq!(session.status, StatusCode::OK, "{}", session.body);
    assert!(!session.sets_a_session());
    let read = call(
        &lab,
        "GET",
        "/api/v1/pool/machines",
        &[("authorization", &machine)],
        "",
    )
    .await;
    assert_eq!(read.status, StatusCode::FORBIDDEN, "{}", read.body);
}
