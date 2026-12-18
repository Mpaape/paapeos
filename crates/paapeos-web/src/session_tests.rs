//! Sessions end to end (ADR 12): remembering a device across a restart of
//! the server, the Devices page and its API, and signing in on a new device
//! by approving it from another, with every refusal.

use super::*;
use axum::body::Body;
use axum::http::Request;
use paapeos_app::Providers;
use paapeos_core::ports::{AuditLog, ProviderResult, SessionStore};
use paapeos_core::session::SessionRecord;
use paapeos_store::{MemoryStore, RedbStore};
use serde_json::Value;
use std::time::Duration;
use tower::ServiceExt;

const OPERATOR: &str = "paapeos_operator-token-0123456789abcdef";
const VIEWER: &str = "paapeos_viewer-token-0123456789abcdef";
const PHONE: &str = "Mozilla/5.0 (Android 14; Mobile; rv:133.0) Gecko/133.0 Firefox/133.0";
const TV: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0";
const FORM: (&str, &str) = ("content-type", "application/x-www-form-urlencoded");
const DAY: u64 = 86_400;

fn auth_toml(tokens: &[(&str, &str, &str)]) -> String {
    let mut raw = "mode = \"token\"\n".to_string();
    for (name, role, token) in tokens {
        raw.push_str(&format!(
            "[[tokens]]\nname = \"{name}\"\nrole = \"{role}\"\nsha256 = \"{}\"\n",
            auth::hash_token(token)
        ));
    }
    raw
}

fn both_tokens() -> String {
    auth_toml(&[("phone", "operator", OPERATOR), ("tv", "viewer", VIEWER)])
}

/// The server, with its sessions and audit log in `store`.
fn server<S>(store: &Arc<S>, persistent: bool, raw: &str) -> Router
where
    S: SessionStore + AuditLog + 'static,
{
    let settings: auth::AuthSettings = toml::from_str(raw).unwrap();
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
        .with_audit(store.clone());
    router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&settings).unwrap().with_sessions(
            store.clone(),
            store.clone(),
            persistent,
        ),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    })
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

    /// The `name=value` the answer sets for cookie `name`, and the whole
    /// `Set-Cookie` header.
    fn cookie(&self, name: &str) -> Option<(String, String)> {
        self.headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .find(|value| value.starts_with(&format!("{name}=")))
            .map(|value| {
                (
                    value.split(';').next().unwrap().to_string(),
                    value.to_string(),
                )
            })
    }

    fn location(&self) -> &str {
        self.headers
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
    }
}

async fn call(
    router: &Router,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Answer {
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = router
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

/// Signs in on the sign-in page; returns the session cookie's
/// `name=value` and its whole `Set-Cookie` header.
async fn sign_in(router: &Router, token: &str, agent: &str, remember: bool) -> (String, String) {
    let body = format!(
        "token={token}&next=%2F{}",
        if remember { "&remember=on" } else { "" }
    );
    let answer = call(
        router,
        "POST",
        "/login",
        &[FORM, ("user-agent", agent)],
        &body,
    )
    .await;
    assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.body);
    answer
        .cookie(auth::SESSION_COOKIE)
        .expect("a session cookie")
}

fn csrf_in(page: &str) -> String {
    let start = page
        .find("name=\"csrf\" value=\"")
        .expect("a form with a CSRF token")
        + "name=\"csrf\" value=\"".len();
    page[start..start + 64].to_string()
}

fn max_age(set_cookie: &str) -> u64 {
    set_cookie
        .split(';')
        .find_map(|part| part.trim().strip_prefix("Max-Age="))
        .and_then(|age| age.parse().ok())
        .expect("a Max-Age")
}

async fn whoami(router: &Router, credential: (&str, &str)) -> Answer {
    call(router, "GET", "/api/v1/whoami", &[credential], "").await
}

async fn device_post(router: &Router, path: &str, token: &str, body: Value) -> Answer {
    let bearer = format!("Bearer {token}");
    call(
        router,
        "POST",
        path,
        &[
            ("content-type", "application/json"),
            ("authorization", &bearer),
        ],
        &body.to_string(),
    )
    .await
}

#[tokio::test]
async fn device_api_approval_requires_personal_proof_and_obeys_the_role_ceiling() {
    let store = Arc::new(MemoryStore::default());
    let router = server(&store, true, &both_tokens());
    let code = ask_for_a_code(&router, "terminal").await;
    let path = "/api/v1/device/approve";
    let body = serde_json::json!({"code":code["user_code"], "role":"operator", "name":"reader"});
    assert_eq!(
        device_post(&router, path, VIEWER, body.clone())
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    let (cookie, _) = sign_in(&router, OPERATOR, PHONE, true).await;
    let cookie_only = call(
        &router,
        "POST",
        path,
        &[("content-type", "application/json"), ("cookie", &cookie)],
        &body.to_string(),
    )
    .await;
    assert!(!cookie_only.status.is_success());
    let approved = device_post(&router, path, OPERATOR, body.clone()).await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    assert_eq!(
        device_post(&router, path, OPERATOR, body).await.status,
        StatusCode::NOT_FOUND
    );
    let result = poll(&router, code["device_code"].as_str().unwrap())
        .await
        .json();
    assert_eq!(result["role"], "operator");
    assert_eq!(result["name"], "phone/reader");
    let another = ask_for_a_code(&router, "reader").await;
    let request = serde_json::json!({"code":another["user_code"], "role":"operator"});
    assert_eq!(
        device_post(
            &router,
            path,
            result["access_token"].as_str().unwrap(),
            request
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    let default_role = serde_json::json!({"code":another["user_code"]});
    assert_eq!(
        device_post(&router, path, VIEWER, default_role)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        poll(&router, another["device_code"].as_str().unwrap())
            .await
            .json()["role"],
        "viewer"
    );
    assert!(!serde_json::to_string(&store.recent(50).await.unwrap())
        .unwrap()
        .contains(code["user_code"].as_str().unwrap()));
}

const INVITE: &str = "/api/v1/device/invite";
const ENROL: &str = "/api/v1/device/enrol";

async fn invite(router: &Router) -> String {
    let result = device_post(
        router,
        INVITE,
        OPERATOR,
        serde_json::json!({"name":"Pocket","role":"viewer"}),
    )
    .await;
    assert_eq!(result.status, StatusCode::OK, "{}", result.body);
    assert_eq!(result.headers["cache-control"], "no-store");
    assert_eq!(result.json()["expires_in"], 600);
    let uri: axum::http::Uri = result.json()["url"].as_str().unwrap().parse().unwrap();
    uri.path_and_query().unwrap().to_string()
}

/// Opens the invitation at `path` as `agent` does, following its redirect:
/// the cookie that holds the ticket, and the page.
async fn open_invitation(router: &Router, path: &str, agent: &str) -> (String, Answer) {
    let opened = call(router, "GET", path, &[("user-agent", agent)], "").await;
    assert_eq!(opened.status, StatusCode::SEE_OTHER, "{}", opened.body);
    assert_eq!(opened.location(), "/device/enrol");
    let (cookie, _) = opened.cookie(auth::INVITE_COOKIE).unwrap();
    let shown = call(
        router,
        "GET",
        opened.location(),
        &[("user-agent", agent), ("cookie", &cookie)],
        "",
    )
    .await;
    (cookie, shown)
}

/// Opens the invitation at `path` in a browser and presses its button:
/// the answer to the button.
async fn redeem_in_browser(router: &Router, path: &str, agent: &str) -> Answer {
    let (cookie, shown) = open_invitation(router, path, agent).await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.body);
    call(
        router,
        "POST",
        "/device/enrol",
        &[("user-agent", agent), ("cookie", &cookie), FORM],
        "",
    )
    .await
}

#[tokio::test]
async fn opening_an_invitation_only_shows_a_button() {
    let store = Arc::new(MemoryStore::default());
    let router = server(&store, true, &both_tokens());
    let path = invite(&router).await;
    // A fetch with none of the headers of a browser's prefetch: a chat's
    // link preview, a mail scanner, curl. It is shown a page and spends
    // nothing; nor does a second one, nor a HEAD.
    for agent in ["curl/8.5.0", PHONE] {
        let (cookie, shown) = open_invitation(&router, &path, agent).await;
        assert_eq!(shown.status, StatusCode::OK, "{agent}");
        assert!(shown.cookie(auth::SESSION_COOKIE).is_none());
        assert!(shown.body.contains("action=\"/device/enrol\""));
        assert!(shown.body.contains("Pocket"));
        let head = call(&router, "HEAD", "/device/enrol", &[("cookie", &cookie)], "").await;
        assert_eq!(head.status, StatusCode::OK);
    }
    assert!(!actions(store.as_ref())
        .await
        .iter()
        .any(|action| action.starts_with("device.enrol")));
    // The button, from another site, is refused.
    let (cookie, _) = open_invitation(&router, &path, PHONE).await;
    let foreign = call(
        &router,
        "POST",
        "/device/enrol",
        &[
            FORM,
            ("cookie", &cookie),
            ("host", "paapeos.example.org"),
            ("origin", "https://elsewhere.example.org"),
        ],
        "",
    )
    .await;
    assert_eq!(foreign.status, StatusCode::FORBIDDEN);
    assert!(foreign.cookie(auth::SESSION_COOKIE).is_none());
    // The button from the page signs the browser in.
    let pressed = redeem_in_browser(&router, &path, PHONE).await;
    assert_eq!(pressed.status, StatusCode::SEE_OTHER);
    assert!(pressed.cookie(auth::SESSION_COOKIE).is_some());
}

#[tokio::test]
async fn the_ticket_leaves_the_address_at_once() {
    let store = Arc::new(MemoryStore::default());
    let router = server(&store, true, &both_tokens());
    let path = invite(&router).await;
    let ticket = path.split_once("ticket=").unwrap().1.to_string();
    // The link is answered with a redirect to the page without the
    // ticket, which waits in a cookie only that page is sent.
    let opened = call(&router, "GET", &path, &[("user-agent", PHONE)], "").await;
    assert_eq!(opened.status, StatusCode::SEE_OTHER);
    assert_eq!(opened.location(), "/device/enrol");
    assert!(!opened.body.contains(&ticket));
    let (cookie, set) = opened.cookie(auth::INVITE_COOKIE).unwrap();
    assert_eq!(cookie, format!("{}={ticket}", auth::INVITE_COOKIE));
    for part in [
        "Path=/device/enrol",
        "HttpOnly",
        "Secure",
        "SameSite=Lax",
        "Max-Age=600",
    ] {
        assert!(set.contains(part), "{set}");
    }
    assert!(opened.cookie(auth::SESSION_COOKIE).is_none());
    // Neither the page nor its button names the ticket anywhere.
    let shown = call(&router, "GET", "/device/enrol", &[("cookie", &cookie)], "").await;
    assert_eq!(shown.status, StatusCode::OK);
    assert!(!shown.body.contains(&ticket));
    let pressed = call(
        &router,
        "POST",
        "/device/enrol",
        &[("cookie", &cookie), FORM],
        "",
    )
    .await;
    assert_eq!(pressed.status, StatusCode::SEE_OTHER);
    assert_eq!(pressed.location(), "/");
    assert!(pressed.cookie(auth::SESSION_COOKIE).is_some());
    let (cleared, set) = pressed.cookie(auth::INVITE_COOKIE).unwrap();
    assert_eq!(cleared, format!("{}=", auth::INVITE_COOKIE));
    assert!(set.contains("Max-Age=0"));
    for answer in [&opened, &shown, &pressed] {
        for (_, value) in answer.headers.iter() {
            let value = value.to_str().unwrap_or_default();
            assert!(
                !value.contains(&ticket) || value.starts_with(auth::INVITE_COOKIE),
                "{value}"
            );
        }
    }
    // Without the cookie, the page has nothing to offer.
    let bare = call(&router, "GET", "/device/enrol", &[], "").await;
    assert_eq!(bare.status, StatusCode::GONE);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn device_invite_is_private_used_once_and_remembered_after_restart() {
    let file = StateFile::new("invite");
    let (cookie, path) = {
        let store = Arc::new(RedbStore::open(&file.0).unwrap());
        let router = server(&store, true, &both_tokens());
        let path = invite(&router).await;
        let (existing, _) = sign_in(&router, OPERATOR, TV, false).await;
        assert_eq!(
            call(&router, "GET", &path, &[("cookie", &existing)], "")
                .await
                .status,
            StatusCode::CONFLICT
        );
        let ticket = path.strip_prefix("/device/enrol?ticket=").unwrap();
        assert_eq!(ticket.len(), 64);
        let first = redeem_in_browser(&router, &path, PHONE).await;
        assert_eq!(first.status, StatusCode::SEE_OTHER);
        assert_eq!(first.location(), "/");
        assert_eq!(first.headers["cache-control"], "no-store");
        assert_eq!(first.headers["referrer-policy"], "no-referrer");
        let (cookie, set) = first.cookie(auth::SESSION_COOKIE).unwrap();
        assert!(max_age(&set) > DAY && set.contains("HttpOnly"));
        let (_, again) = open_invitation(&router, &path, PHONE).await;
        assert_eq!(again.status, StatusCode::GONE);
        assert!(!again.body.contains(ticket));
        let events = store.recent(50).await.unwrap();
        assert!(!serde_json::to_string(&events).unwrap().contains(ticket));
        for action in ["device.invite", "device.enrol"] {
            assert!(events.iter().any(|event| event.action == action));
        }
        (cookie, path)
    };
    let store = Arc::new(RedbStore::open(&file.0).unwrap());
    let router = server(&store, true, &both_tokens());
    let me = whoami(&router, ("cookie", &cookie)).await;
    assert_eq!(me.json()["role"], "viewer");
    let list = call(
        &router,
        "GET",
        "/api/v1/sessions",
        &[("cookie", &cookie)],
        "",
    )
    .await;
    let data = list.json();
    let mine = data["sessions"]["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|session| session["current"] == true)
        .unwrap();
    assert_eq!(mine["device"], "Pocket");
    assert_eq!(mine["current"], true);
    assert_eq!(
        open_invitation(&router, &path, PHONE).await.1.status,
        StatusCode::GONE
    );
}

#[tokio::test]
async fn device_invite_requires_the_operator_token_and_persistent_sessions() {
    let store = Arc::new(MemoryStore::default());
    let router = server(&store, true, &both_tokens());
    let request = serde_json::json!({"role":"operator","name":"Pocket"});
    let (cookie, _) = sign_in(&router, OPERATOR, PHONE, true).await;
    let delegated =
        approve_a_program(&router, &cookie, "operator", &format!("&token={OPERATOR}")).await;
    for token in [VIEWER, delegated.strip_prefix("Bearer ").unwrap()] {
        assert_eq!(
            device_post(&router, INVITE, token, request.clone())
                .await
                .status,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        call(
            &router,
            "POST",
            INVITE,
            &[("cookie", &cookie), ("content-type", "application/json")],
            &request.to_string()
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    for bad in [
        serde_json::json!({"role":"machine","name":"Pocket"}),
        serde_json::json!({"role":"viewer","name":"  "}),
    ] {
        assert!(device_post(&router, INVITE, OPERATOR, bad)
            .await
            .status
            .is_client_error());
    }
    let ephemeral = server(&store, false, &both_tokens());
    assert_eq!(
        device_post(&ephemeral, INVITE, OPERATOR, request.clone())
            .await
            .status,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let result = device_post(&router, INVITE, OPERATOR, request).await;
    assert_eq!(result.status, StatusCode::OK);
    let ticket = result.json()["url"]
        .as_str()
        .unwrap()
        .split_once("?ticket=")
        .unwrap()
        .1
        .to_string();
    let body = serde_json::json!({"ticket":ticket}).to_string();
    let headers = [("content-type", "application/json")];
    let redeem = || call(&router, "POST", ENROL, &headers, &body);
    let (one, two) = tokio::join!(redeem(), redeem());
    let (ok, used) = if one.status.is_success() {
        (one, two)
    } else {
        (two, one)
    };
    assert_eq!(used.status, StatusCode::GONE);
    assert_eq!(ok.status, StatusCode::OK);
    let result = ok.json();
    assert_eq!(result["role"], "operator");
    assert!(result["name"]
        .as_str()
        .unwrap()
        .starts_with("phone/program-"));
    let bearer = format!("Bearer {}", result["access_token"].as_str().unwrap());
    assert_eq!(
        whoami(&router, ("authorization", &bearer)).await.json()["signed_in"],
        true
    );
    assert_eq!(
        open_invitation(&router, &format!("/device/enrol?ticket={ticket}"), PHONE)
            .await
            .1
            .status,
        StatusCode::GONE
    );
}

async fn actions(store: &dyn AuditLog) -> Vec<String> {
    store
        .recent(200)
        .await
        .unwrap()
        .into_iter()
        .rev()
        .map(|event| format!("{} {}", event.action, event.outcome.slug()))
        .collect()
}

/// A redb file in a fresh directory, removed when dropped.
struct StateFile(std::path::PathBuf);

impl StateFile {
    fn new(name: &str) -> StateFile {
        let dir = std::env::temp_dir().join(format!(
            "paapeos-web-{}-{name}-{}",
            std::process::id(),
            time::now_unix()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        StateFile(dir.join("state.redb"))
    }
}

impl Drop for StateFile {
    fn drop(&mut self) {
        if let Some(dir) = self.0.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_remembered_device_stays_signed_in_when_the_server_restarts() {
    let file = StateFile::new("restart");
    let (cookie, short) = {
        let store = Arc::new(RedbStore::open(&file.0).unwrap());
        let server = server(&store, true, &both_tokens());
        let login = call(&server, "GET", "/login", &[], "").await;
        assert!(
            login.body.contains("name=\"remember\""),
            "the choice is offered"
        );
        assert!(login.body.contains("90 days") && login.body.contains("30 days"));
        let (cookie, header) = sign_in(&server, OPERATOR, PHONE, true).await;
        assert_eq!(max_age(&header), 30 * DAY, "remembered: the idle limit");
        for attribute in ["HttpOnly", "Secure", "SameSite=Strict", "Path=/"] {
            assert!(header.contains(attribute), "{header}");
        }
        let (short, header) = sign_in(&server, OPERATOR, TV, false).await;
        assert!(
            !header.contains("Max-Age"),
            "not remembered: gone when the browser closes: {header}"
        );
        (cookie, short)
        // The server stops: the router, the store and the file are closed.
    };
    let store = Arc::new(RedbStore::open(&file.0).unwrap());
    let server = server(&store, true, &both_tokens());
    for kept in [&cookie, &short] {
        let me = whoami(&server, ("cookie", kept)).await;
        assert_eq!(me.status, StatusCode::OK);
        assert_eq!(me.json()["signed_in"], true, "{}", me.body);
        assert_eq!(me.json()["via"], "session");
        assert_eq!(me.json()["name"], "phone");
    }
    let page = call(&server, "GET", "/sessions", &[("cookie", &cookie)], "").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("Firefox · Android"));
    assert_eq!(page.body.matches("This device").count(), 1);
    assert!(page.body.contains("Remembered"));
    // The secrets are kept as digests only.
    let secret = cookie.split('.').nth(1).unwrap();
    let stored = serde_json::to_string(&store.sessions().await.unwrap()).unwrap();
    assert!(!stored.contains(secret));
}

#[tokio::test]
async fn sessions_in_memory_promise_nothing_they_cannot_keep() {
    let store = Arc::new(MemoryStore::default());
    let server = server(&store, false, &both_tokens());
    let login = call(&server, "GET", "/login", &[], "").await;
    assert!(
        !login.body.contains("name=\"remember\""),
        "no choice offered"
    );
    assert!(login.body.contains("until the server restarts"));
    // A form sent with the box ticked anyway gets a session that is not
    // remembered.
    let (cookie, header) = sign_in(&server, OPERATOR, PHONE, true).await;
    assert!(!header.contains("Max-Age"), "{header}");
    let list = call(
        &server,
        "GET",
        "/api/v1/sessions",
        &[("cookie", &cookie)],
        "",
    )
    .await;
    assert_eq!(list.json()["persistent"], false);
    assert_eq!(list.json()["sessions"]["data"][0]["remember"], false);
}

#[tokio::test]
async fn revoking_one_device_keeps_the_others_signed_in() {
    let store = Arc::new(MemoryStore::default());
    let server = server(&store, true, &both_tokens());
    let (here, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let (other, _) = sign_in(&server, OPERATOR, TV, false).await;
    let (tv, _) = sign_in(&server, VIEWER, TV, false).await;

    let list = call(&server, "GET", "/api/v1/sessions", &[("cookie", &here)], "").await;
    let sessions = list.json()["sessions"]["data"].as_array().cloned().unwrap();
    assert_eq!(sessions.len(), 3, "an operator sees every session");
    assert!(
        !list.body.contains(here.split('.').nth(1).unwrap()),
        "no secret"
    );
    let id_of = |cookie: &str| {
        cookie
            .split_once('=')
            .unwrap()
            .1
            .split('.')
            .next()
            .unwrap()
            .to_string()
    };
    let current: Vec<&Value> = sessions.iter().filter(|s| s["current"] == true).collect();
    assert_eq!(current.len(), 1);
    assert_eq!(current[0]["id"], id_of(&here));

    // A viewer sees its own token's sessions only, and cannot revoke others.
    let viewer_list = call(&server, "GET", "/api/v1/sessions", &[("cookie", &tv)], "").await;
    assert_eq!(
        viewer_list.json()["sessions"]["data"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let bearer = format!("Bearer {VIEWER}");
    let refused = call(
        &server,
        "DELETE",
        &format!("/api/v1/sessions/{}", id_of(&here)),
        &[("authorization", &bearer)],
        "",
    )
    .await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND);

    // The page's form needs the session's CSRF token, from this site.
    let page = call(&server, "GET", "/sessions", &[("cookie", &here)], "").await;
    let csrf = csrf_in(&page.body);
    let revoke = format!("id={}&csrf={csrf}", id_of(&other));
    let forged = format!("id={}&csrf=forged", id_of(&other));
    let no = call(
        &server,
        "POST",
        "/sessions/revoke",
        &[("cookie", &here), FORM],
        &forged,
    )
    .await;
    assert_eq!(no.status, StatusCode::FORBIDDEN);
    let cross = [
        ("cookie", here.as_str()),
        FORM,
        ("host", "lab.test"),
        ("origin", "https://evil.test"),
    ];
    let no = call(&server, "POST", "/sessions/revoke", &cross, &revoke).await;
    assert_eq!(no.status, StatusCode::FORBIDDEN);
    let api_no_csrf = call(
        &server,
        "DELETE",
        &format!("/api/v1/sessions/{}", id_of(&other)),
        &[("cookie", &here)],
        "",
    )
    .await;
    assert_eq!(api_no_csrf.status, StatusCode::FORBIDDEN);
    assert_eq!(
        whoami(&server, ("cookie", &other)).await.status,
        StatusCode::OK
    );

    let done = call(
        &server,
        "POST",
        "/sessions/revoke",
        &[("cookie", &here), FORM],
        &revoke,
    )
    .await;
    assert_eq!(done.status, StatusCode::SEE_OTHER);
    assert_eq!(done.location(), "/sessions");
    assert_eq!(
        whoami(&server, ("cookie", &other)).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        whoami(&server, ("cookie", &here)).await.status,
        StatusCode::OK
    );
    assert_eq!(
        whoami(&server, ("cookie", &tv)).await.status,
        StatusCode::OK
    );

    // Revoking one's own session signs this browser out.
    let own = format!("id={}&csrf={csrf}", id_of(&here));
    let out = call(
        &server,
        "POST",
        "/sessions/revoke",
        &[("cookie", &here), FORM],
        &own,
    )
    .await;
    assert_eq!(out.status, StatusCode::SEE_OTHER);
    assert_eq!(out.location(), "/login");
    assert!(out
        .cookie(auth::SESSION_COOKIE)
        .unwrap()
        .1
        .contains("Max-Age=0"));
    assert_eq!(
        whoami(&server, ("cookie", &here)).await.status,
        StatusCode::UNAUTHORIZED
    );

    let log = actions(store.as_ref()).await;
    assert_eq!(
        log.iter()
            .filter(|a| *a == "session.open succeeded")
            .count(),
        3
    );
    assert_eq!(
        log.iter()
            .filter(|a| *a == "session.revoke requested")
            .count(),
        2
    );
    assert_eq!(
        log.iter()
            .filter(|a| *a == "session.revoke succeeded")
            .count(),
        2
    );
}

/// Asks for a code as a program would; returns the answer's JSON.
async fn ask_for_a_code(server: &Router, device_name: &str) -> Value {
    let answer = call(
        server,
        "POST",
        "/api/v1/device/code",
        &[FORM, ("host", "lab.test"), ("x-forwarded-proto", "https")],
        &format!("client_id=paapeos&device_name={device_name}"),
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    answer.json()
}

async fn poll(server: &Router, device_code: &str) -> Answer {
    call(
        server,
        "POST",
        "/api/v1/device/token",
        &[FORM],
        &format!("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code&device_code={device_code}"),
    )
    .await
}

fn refusal(answer: &Answer) -> String {
    assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{}", answer.body);
    answer.json()["error"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// The person on `cookie` decides on `user_code` with the approval form.
async fn decide(
    server: &Router,
    cookie: &str,
    user_code: &str,
    decision: &str,
    role: &str,
) -> Answer {
    decide_with(server, cookie, user_code, decision, role, "").await
}

/// As [`decide`], with more fields for the form (`&name=value...`): the
/// token typed again, or "remember this device".
async fn decide_with(
    server: &Router,
    cookie: &str,
    user_code: &str,
    decision: &str,
    role: &str,
    more: &str,
) -> Answer {
    let page = call(
        server,
        "GET",
        &format!("/device?code={user_code}"),
        &[("cookie", cookie)],
        "",
    )
    .await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    let csrf = csrf_in(&page.body);
    call(
        server,
        "POST",
        "/device",
        &[("cookie", cookie), FORM],
        &format!("code={user_code}&role={role}&decision={decision}&csrf={csrf}{more}"),
    )
    .await
}

#[tokio::test]
async fn a_program_signs_in_when_a_signed_in_phone_approves_it() {
    let store = Arc::new(MemoryStore::default());
    let server = server(&store, true, &both_tokens());
    let code = ask_for_a_code(&server, "laptop").await;
    let user_code = code["user_code"].as_str().unwrap().to_string();
    let device_code = code["device_code"].as_str().unwrap().to_string();
    assert_eq!(user_code.len(), 9);
    assert_eq!(&user_code[4..5], "-");
    assert_eq!(code["verification_uri"], "https://lab.test/device");
    assert_eq!(
        code["verification_uri_complete"],
        format!("https://lab.test/device?code={user_code}")
    );
    assert!(
        !code.to_string().contains(&format!("code={device_code}")),
        "the secret is in no link"
    );
    assert!(code["qr_svg"].as_str().unwrap().starts_with("<svg"));
    assert_eq!(code["expires_in"], 600);
    assert_eq!(code["interval"], 5);

    // Waiting, then too soon.
    assert_eq!(
        refusal(&poll(&server, &device_code).await),
        "authorization_pending"
    );
    assert_eq!(refusal(&poll(&server, &device_code).await), "slow_down");
    // What is not a device code of this server.
    let (id, _) = device_code.split_once('.').unwrap();
    let forged = format!("{id}.{}", "0".repeat(64));
    assert_eq!(refusal(&poll(&server, &forged).await), "invalid_grant");
    assert_eq!(
        refusal(&poll(&server, &user_code).await),
        "invalid_grant",
        "the user code alone is nothing"
    );
    let wrong_grant = call(
        &server,
        "POST",
        "/api/v1/device/token",
        &[FORM],
        &format!("grant_type=password&device_code={device_code}"),
    )
    .await;
    assert_eq!(refusal(&wrong_grant), "unsupported_grant_type");
    let no_code = call(
        &server,
        "POST",
        "/api/v1/device/token",
        &[FORM],
        "grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code",
    )
    .await;
    assert_eq!(refusal(&no_code), "invalid_request");

    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    // Looking at the request changes nothing.
    let page = call(
        &server,
        "GET",
        &format!("/device?code={}", user_code.to_lowercase()),
        &[("cookie", &phone)],
        "",
    )
    .await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("laptop") && page.body.contains(&user_code));
    assert!(page.body.contains("value=\"operator\"") && page.body.contains("value=\"viewer\""));
    assert!(!page.body.contains(&device_code));
    assert_eq!(
        refusal(&poll(&server, &device_code).await),
        "slow_down",
        "still waiting"
    );
    // Approving needs the form's CSRF token.
    let forged = call(
        &server,
        "POST",
        "/device",
        &[("cookie", &phone), FORM],
        &format!("code={user_code}&role=viewer&decision=approve&csrf=forged"),
    )
    .await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    let with_token = call(
        &server,
        "POST",
        "/device",
        &[("authorization", &format!("Bearer {OPERATOR}")), FORM],
        &format!("code={user_code}&role=viewer&decision=approve&csrf="),
    )
    .await;
    assert_eq!(
        with_token.status,
        StatusCode::FORBIDDEN,
        "a page form, for browser sessions only"
    );

    let approved = decide_with(
        &server,
        &phone,
        &user_code,
        "approve",
        "operator",
        &format!("&token={OPERATOR}"),
    )
    .await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    assert!(approved.body.contains("Approved"));
    let collected = poll(&server, &device_code).await;
    assert_eq!(collected.status, StatusCode::OK, "{}", collected.body);
    let credential = collected.json();
    assert_eq!(credential["token_type"], "Bearer");
    // An actor of its own, under its approver (ADR 22).
    let name = credential["name"].as_str().unwrap();
    assert!(name.starts_with("phone/program-"), "{name}");
    assert_eq!(credential["role"], "operator");
    assert_eq!(credential["expires_in"], 30 * DAY);
    let token = credential["access_token"].as_str().unwrap().to_string();
    assert!(token.starts_with(auth::DEVICE_CREDENTIAL_PREFIX));
    assert_eq!(
        refusal(&poll(&server, &device_code).await),
        "invalid_grant",
        "collected once"
    );

    // The credential is a bearer token like an API token.
    let bearer = format!("Bearer {token}");
    let me = whoami(&server, ("authorization", &bearer)).await;
    assert_eq!(me.json()["signed_in"], true, "{}", me.body);
    assert_eq!(me.json()["role"], "operator");
    assert_eq!(me.json()["via"], "token");
    let list = call(
        &server,
        "GET",
        "/api/v1/sessions",
        &[("authorization", &bearer)],
        "",
    )
    .await;
    let sessions = list.json()["sessions"]["data"].as_array().cloned().unwrap();
    let mine = sessions
        .iter()
        .find(|s| s["current"] == true)
        .expect("its own");
    assert_eq!(mine["kind"], "device");
    assert_eq!(mine["device"], "laptop");
    assert_eq!(mine["approved_from"], "Firefox · Android");
    assert_eq!(mine["id"], credential["session"]);

    // Revoked from the phone, it no longer works.
    let id = mine["id"].as_str().unwrap();
    let page = call(&server, "GET", "/sessions", &[("cookie", &phone)], "").await;
    let csrf = csrf_in(&page.body);
    let revoked = call(
        &server,
        "DELETE",
        &format!("/api/v1/sessions/{id}"),
        &[("cookie", &phone), ("x-csrf-token", &csrf)],
        "",
    )
    .await;
    assert_eq!(revoked.status, StatusCode::OK, "{}", revoked.body);
    let after = whoami(&server, ("authorization", &bearer)).await;
    assert_eq!(after.status, StatusCode::UNAUTHORIZED);

    let log = actions(store.as_ref()).await;
    for action in [
        "device.request requested",
        "device.approve succeeded",
        "session.revoke succeeded",
    ] {
        assert!(log.iter().any(|a| a == action), "{action}: {log:?}");
    }
    let events = store.recent(200).await.unwrap();
    assert!(
        !serde_json::to_string(&events).unwrap().contains(&user_code),
        "the code is not logged whole"
    );
}

#[tokio::test]
async fn a_viewer_grants_no_more_than_viewer_and_a_denial_is_final() {
    let store = Arc::new(MemoryStore::default());
    let server = server(&store, true, &both_tokens());
    let code = ask_for_a_code(&server, "laptop").await;
    let user_code = code["user_code"].as_str().unwrap().to_string();
    let device_code = code["device_code"].as_str().unwrap().to_string();
    let (tv, _) = sign_in(&server, VIEWER, TV, true).await;
    let page = call(
        &server,
        "GET",
        &format!("/device?code={user_code}"),
        &[("cookie", &tv)],
        "",
    )
    .await;
    assert!(page.body.contains("value=\"viewer\""));
    assert!(
        !page.body.contains("value=\"operator\""),
        "only roles the viewer has"
    );
    let above = decide(&server, &tv, &user_code, "approve", "operator").await;
    assert_eq!(above.status, StatusCode::FORBIDDEN);
    assert_eq!(
        refusal(&poll(&server, &device_code).await),
        "authorization_pending"
    );
    let unknown = call(
        &server,
        "GET",
        "/device?code=BCDF-GHJK",
        &[("cookie", &tv)],
        "",
    )
    .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);

    let denied = decide(&server, &tv, &user_code, "deny", "viewer").await;
    assert_eq!(denied.status, StatusCode::OK);
    assert!(denied.body.contains("Denied"));
    assert_eq!(refusal(&poll(&server, &device_code).await), "access_denied");
    assert_eq!(refusal(&poll(&server, &device_code).await), "invalid_grant");
    let again = call(
        &server,
        "GET",
        &format!("/device?code={user_code}"),
        &[("cookie", &tv)],
        "",
    )
    .await;
    assert_eq!(again.status, StatusCode::NOT_FOUND, "a code is used once");
    let log = actions(store.as_ref()).await;
    assert!(log.iter().any(|a| a == "device.deny succeeded"), "{log:?}");
}

#[tokio::test]
async fn a_browser_signs_in_from_another_device_and_is_remembered() {
    let store = Arc::new(MemoryStore::default());
    let server = server(&store, true, &both_tokens());
    let first = call(&server, "GET", "/login/device", &[], "").await;
    assert_eq!(first.status, StatusCode::OK);
    assert!(first.body.contains("action=\"/login/device\""));
    let cross = call(
        &server,
        "POST",
        "/login/device",
        &[("host", "lab.test"), ("origin", "https://evil.test")],
        "",
    )
    .await;
    assert_eq!(cross.status, StatusCode::FORBIDDEN);

    let asked = call(&server, "POST", "/login/device", &[("user-agent", TV)], "").await;
    assert_eq!(asked.status, StatusCode::SEE_OTHER);
    assert_eq!(asked.location(), "/login/device");
    let (waiting, header) = asked
        .cookie("paapeos_device_login")
        .expect("the device code's cookie");
    for attribute in [
        "HttpOnly",
        "Secure",
        "SameSite=Strict",
        "Path=/login/device",
        "Max-Age=600",
    ] {
        assert!(header.contains(attribute), "{header}");
    }
    let page = call(
        &server,
        "GET",
        "/login/device",
        &[("cookie", &waiting), ("host", "lab.test")],
        "",
    )
    .await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("<svg"), "a QR code");
    assert!(page.body.contains("http-equiv=\"refresh\" content=\"6\""));
    assert!(page.body.contains("http://lab.test/device"));
    let start = page.body.find("class=\"user-code\"").unwrap();
    let start = start + page.body[start..].find('>').unwrap() + 1;
    let user_code = page.body[start..start + 9].to_string();
    assert!(
        !page.body.contains(
            waiting
                .split_once('=')
                .unwrap()
                .1
                .split('.')
                .nth(1)
                .unwrap()
        ),
        "the secret is not in the page"
    );

    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let approved = decide_with(
        &server,
        &phone,
        &user_code,
        "approve",
        "viewer",
        "&remember=on",
    )
    .await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);

    let done = call(&server, "GET", "/login/device", &[("cookie", &waiting)], "").await;
    assert_eq!(done.status, StatusCode::SEE_OTHER, "{}", done.body);
    assert_eq!(done.location(), "/");
    let (session, header) = done.cookie(auth::SESSION_COOKIE).expect("signed in");
    assert_eq!(max_age(&header), 30 * DAY, "remembered");
    assert!(done
        .cookie("paapeos_device_login")
        .unwrap()
        .1
        .contains("Max-Age=0"));
    let me = whoami(&server, ("cookie", &session)).await;
    assert_eq!(me.json()["name"], "phone");
    assert_eq!(
        me.json()["role"],
        "viewer",
        "the role granted, not the approver's"
    );
    // The waiting cookie is used up.
    let again = call(&server, "GET", "/login/device", &[("cookie", &waiting)], "").await;
    assert_eq!(again.status, StatusCode::OK);
    assert!(again.cookie(auth::SESSION_COOKIE).is_none());
}

#[tokio::test]
async fn a_device_ends_when_the_token_that_approved_it_leaves() {
    let store = Arc::new(MemoryStore::default());
    let before = server(&store, true, &both_tokens());
    let code = ask_for_a_code(&before, "laptop").await;
    let user_code = code["user_code"].as_str().unwrap().to_string();
    let device_code = code["device_code"].as_str().unwrap().to_string();
    let (phone, _) = sign_in(&before, OPERATOR, PHONE, true).await;
    decide(&before, &phone, &user_code, "approve", "viewer").await;
    let token = poll(&before, &device_code).await.json()["access_token"]
        .as_str()
        .unwrap()
        .to_string();
    let bearer = format!("Bearer {token}");
    assert_eq!(
        whoami(&before, ("authorization", &bearer)).await.status,
        StatusCode::OK
    );
    // The server restarts with the operator's token replaced.
    let after = server(
        &store,
        true,
        &auth_toml(&[
            ("phone", "operator", "paapeos_another-token-0123456789"),
            ("tv", "viewer", VIEWER),
        ]),
    );
    assert_eq!(
        whoami(&after, ("authorization", &bearer)).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        whoami(&after, ("cookie", &phone)).await.status,
        StatusCode::UNAUTHORIZED
    );
    let log = actions(store.as_ref()).await;
    assert_eq!(
        log.iter().filter(|a| *a == "session.use refused").count(),
        2,
        "{log:?}"
    );
}

/// A program asks for a code and the person on `approver` approves it as
/// `role`, with `more` fields in the form; returns the program's
/// `Authorization` header.
async fn approve_a_program(server: &Router, approver: &str, role: &str, more: &str) -> String {
    let code = ask_for_a_code(server, "laptop").await;
    let user_code = code["user_code"].as_str().unwrap().to_string();
    let device_code = code["device_code"].as_str().unwrap().to_string();
    let approved = decide_with(server, approver, &user_code, "approve", role, more).await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    let collected = poll(server, &device_code).await;
    assert_eq!(collected.status, StatusCode::OK, "{}", collected.body);
    format!(
        "Bearer {}",
        collected.json()["access_token"].as_str().unwrap()
    )
}

/// The id of the session `cookie` signs in with.
async fn session_id(server: &Router, cookie: &str) -> String {
    let list = call(server, "GET", "/api/v1/sessions", &[("cookie", cookie)], "").await;
    list.json()["sessions"]["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|session| session["current"] == true)
        .expect("its own session")["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The user code a waiting page shows.
fn user_code_in(page: &str) -> String {
    let start = page.find("class=\"user-code\"").expect("a user code");
    let start = start + page[start..].find('>').unwrap() + 1;
    page[start..start + 9].to_string()
}

#[tokio::test]
async fn granting_operator_needs_the_token_typed_again() {
    let store = Arc::new(MemoryStore::default());
    let server = server(&store, true, &both_tokens());
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let code = ask_for_a_code(&server, "laptop").await;
    let user_code = code["user_code"].as_str().unwrap().to_string();
    let device_code = code["device_code"].as_str().unwrap().to_string();
    let page = call(
        &server,
        "GET",
        &format!("/device?code={user_code}"),
        &[("cookie", &phone)],
        "",
    )
    .await;
    assert!(
        page.body.contains("name=\"token\"") && page.body.contains("type=\"password\""),
        "the form asks for the token"
    );
    // A copy of the phone's cookie alone does not make an operator.
    let without = decide(&server, &phone, &user_code, "approve", "operator").await;
    assert_eq!(without.status, StatusCode::FORBIDDEN, "{}", without.body);
    let wrong = decide_with(
        &server,
        &phone,
        &user_code,
        "approve",
        "operator",
        &format!("&token={VIEWER}"),
    )
    .await;
    assert_eq!(wrong.status, StatusCode::FORBIDDEN, "another token");
    assert_eq!(
        refusal(&poll(&server, &device_code).await),
        "authorization_pending"
    );
    let typed = decide_with(
        &server,
        &phone,
        &user_code,
        "approve",
        "operator",
        &format!("&token={OPERATOR}"),
    )
    .await;
    assert_eq!(typed.status, StatusCode::OK, "{}", typed.body);
    let credential = poll(&server, &device_code).await.json();
    assert_eq!(credential["role"], "operator");
}

#[tokio::test]
async fn revoking_a_device_ends_the_devices_it_approved() {
    let store = Arc::new(MemoryStore::default());
    let server = server(&store, true, &both_tokens());
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let (laptop, _) = sign_in(&server, OPERATOR, TV, true).await;
    let program = approve_a_program(&server, &phone, "viewer", "").await;
    assert_eq!(
        whoami(&server, ("authorization", &program)).await.status,
        StatusCode::OK
    );
    // The phone is lost: the laptop revokes it, and what it approved.
    let phone_id = session_id(&server, &phone).await;
    let page = call(&server, "GET", "/sessions", &[("cookie", &laptop)], "").await;
    let csrf = csrf_in(&page.body);
    let revoked = call(
        &server,
        "DELETE",
        &format!("/api/v1/sessions/{phone_id}"),
        &[("cookie", &laptop), ("x-csrf-token", &csrf)],
        "",
    )
    .await;
    assert_eq!(revoked.status, StatusCode::OK, "{}", revoked.body);
    assert_eq!(
        whoami(&server, ("authorization", &program)).await.status,
        StatusCode::UNAUTHORIZED,
        "the program the lost phone approved is out too"
    );
    assert_eq!(
        whoami(&server, ("cookie", &laptop)).await.json()["signed_in"],
        true,
        "the laptop stays"
    );
    let log = actions(store.as_ref()).await;
    assert!(log.iter().any(|a| a == "session.use refused"), "{log:?}");
}

#[tokio::test]
async fn signing_in_again_ends_the_session_the_browser_had() {
    let store = Arc::new(MemoryStore::default());
    let server = server(&store, true, &both_tokens());
    let (first, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let again = call(
        &server,
        "POST",
        "/login",
        &[FORM, ("user-agent", PHONE), ("cookie", &first)],
        &format!("token={VIEWER}&next=%2F&remember=on"),
    )
    .await;
    assert_eq!(again.status, StatusCode::SEE_OTHER, "{}", again.body);
    let (second, _) = again.cookie(auth::SESSION_COOKIE).expect("a new cookie");
    assert_eq!(
        whoami(&server, ("cookie", &first)).await.status,
        StatusCode::UNAUTHORIZED,
        "the old session is over, not left behind"
    );
    assert_eq!(
        whoami(&server, ("cookie", &second)).await.json()["name"],
        "tv"
    );

    // The same when the browser signs in from another device.
    let asked = call(
        &server,
        "POST",
        "/login/device",
        &[("user-agent", TV), ("cookie", &second)],
        "",
    )
    .await;
    let (waiting, _) = asked.cookie("paapeos_device_login").unwrap();
    let both = format!("{waiting}; {second}");
    let page = call(&server, "GET", "/login/device", &[("cookie", &both)], "").await;
    let user_code = user_code_in(&page.body);
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let approved = decide(&server, &phone, &user_code, "approve", "viewer").await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    let done = call(&server, "GET", "/login/device", &[("cookie", &both)], "").await;
    let (third, _) = done.cookie(auth::SESSION_COOKIE).expect("signed in");
    assert_ne!(third, second);
    assert_eq!(
        whoami(&server, ("cookie", &second)).await.status,
        StatusCode::UNAUTHORIZED
    );
    let log = actions(store.as_ref()).await;
    assert_eq!(
        log.iter().filter(|a| *a == "session.end succeeded").count(),
        2,
        "{log:?}"
    );
}

#[tokio::test]
async fn a_browser_approved_without_remembering_keeps_its_cookie_only_while_open() {
    let store = Arc::new(MemoryStore::default());
    let server = server(&store, true, &both_tokens());
    let asked = call(&server, "POST", "/login/device", &[("user-agent", TV)], "").await;
    let (waiting, _) = asked.cookie("paapeos_device_login").unwrap();
    let page = call(&server, "GET", "/login/device", &[("cookie", &waiting)], "").await;
    let user_code = user_code_in(&page.body);
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let approval = call(
        &server,
        "GET",
        &format!("/device?code={user_code}"),
        &[("cookie", &phone)],
        "",
    )
    .await;
    assert!(
        approval.body.contains("name=\"remember\""),
        "the approver chooses"
    );
    let approved = decide(&server, &phone, &user_code, "approve", "viewer").await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    let done = call(&server, "GET", "/login/device", &[("cookie", &waiting)], "").await;
    let (session, header) = done.cookie(auth::SESSION_COOKIE).expect("signed in");
    assert!(!header.contains("Max-Age"), "{header}");
    let list = call(
        &server,
        "GET",
        "/api/v1/sessions",
        &[("cookie", &session)],
        "",
    )
    .await;
    let mine = list.json()["sessions"]["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["current"] == true)
        .cloned()
        .unwrap();
    assert_eq!(mine["remember"], false);
}

#[tokio::test]
async fn where_a_request_came_from_is_not_taken_from_its_own_headers() {
    let store = Arc::new(MemoryStore::default());
    let server = server(&store, true, &both_tokens());
    let ask = |address: &'static str| {
        let server = server.clone();
        async move {
            call(
                &server,
                "POST",
                "/api/v1/device/code",
                &[FORM, ("x-forwarded-for", address)],
                "device_name=laptop",
            )
            .await
        }
    };
    let first = ask("198.51.100.7").await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    let user_code = first.json()["user_code"].as_str().unwrap().to_string();
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let page = call(
        &server,
        "GET",
        &format!("/device?code={user_code}"),
        &[("cookie", &phone)],
        "",
    )
    .await;
    assert!(
        !page.body.contains("198.51.100.7"),
        "an address the request wrote itself is not shown"
    );
    // A new address in the header is not a new place either.
    for address in ["198.51.100.8", "198.51.100.9"] {
        assert_eq!(ask(address).await.status, StatusCode::OK);
    }
    assert_eq!(
        ask("198.51.100.10").await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
}

/// A store whose audit log cannot record a sign-in while `failing` is set.
struct Flaky {
    inner: MemoryStore,
    failing: std::sync::atomic::AtomicBool,
}

#[paapeos_core::async_trait]
impl SessionStore for Flaky {
    async fn session(&self, id: &str) -> ProviderResult<Option<SessionRecord>> {
        self.inner.session(id).await
    }
    async fn sessions(&self) -> ProviderResult<Vec<SessionRecord>> {
        self.inner.sessions().await
    }
    async fn save(&self, record: &SessionRecord, expected: Option<u64>) -> ProviderResult<bool> {
        self.inner.save(record, expected).await
    }
    async fn remove(&self, id: &str) -> ProviderResult<bool> {
        self.inner.remove(id).await
    }
    async fn prune(&self, now: u64) -> ProviderResult<usize> {
        SessionStore::prune(&self.inner, now).await
    }
}

#[paapeos_core::async_trait]
impl AuditLog for Flaky {
    async fn record(&self, event: paapeos_core::model::AuditEvent) -> ProviderResult<()> {
        let failing = self.failing.load(std::sync::atomic::Ordering::SeqCst);
        if failing && event.action == "session.open" {
            return Err(paapeos_core::ports::ProviderError::Unreachable(
                "disk full".into(),
            ));
        }
        self.inner.record(event).await
    }
    async fn recent(&self, limit: usize) -> ProviderResult<Vec<paapeos_core::model::AuditEvent>> {
        self.inner.recent(limit).await
    }
}

#[tokio::test]
async fn an_approval_is_not_lost_when_the_session_cannot_be_opened_yet() {
    let store = Arc::new(Flaky {
        inner: MemoryStore::default(),
        failing: std::sync::atomic::AtomicBool::new(false),
    });
    let server = server(&store, true, &both_tokens());
    let code = ask_for_a_code(&server, "laptop").await;
    let user_code = code["user_code"].as_str().unwrap().to_string();
    let device_code = code["device_code"].as_str().unwrap().to_string();
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let approved = decide(&server, &phone, &user_code, "approve", "viewer").await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    store
        .failing
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let failed = poll(&server, &device_code).await;
    assert_eq!(refusal(&failed), "slow_down", "keep asking");
    store
        .failing
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let collected = poll(&server, &device_code).await;
    assert_eq!(collected.status, StatusCode::OK, "{}", collected.body);
    assert_eq!(collected.json()["role"], "viewer");
}

#[test]
fn no_new_secret_rides_on_what_the_app_or_a_cache_keeps() {
    for kept in [
        "/offline",
        "/sw.js",
        "/manifest.webmanifest",
        "/assets/app.css",
    ] {
        assert!(kept_by_the_app(kept), "{kept}");
    }
    for page in ["/", "/infra", "/api/v1/infra", "/sessions", "/offline-not"] {
        assert!(!kept_by_the_app(page), "{page}");
    }
    let answer = |cache: Option<&str>, cookie: Option<&str>| {
        let mut response = StatusCode::OK.into_response();
        if let Some(cache) = cache {
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_str(cache).unwrap());
        }
        if let Some(cookie) = cookie {
            response
                .headers_mut()
                .insert(header::SET_COOKIE, HeaderValue::from_str(cookie).unwrap());
        }
        response
    };
    assert!(may_carry_a_session(&answer(None, None)));
    assert!(may_carry_a_session(&answer(Some("no-store"), None)));
    assert!(!may_carry_a_session(&answer(
        Some("public, max-age=3600"),
        None
    )));
    assert!(!may_carry_a_session(&answer(Some("no-cache"), None)));
    assert!(!may_carry_a_session(&answer(
        None,
        Some("paapeos_session=; Max-Age=0")
    )));
}

#[tokio::test]
async fn the_offline_page_the_app_keeps_says_nothing_about_the_caller() {
    let store = Arc::new(MemoryStore::default());
    let server = server(&store, true, &both_tokens());
    let (cookie, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let offline = call(&server, "GET", "/offline", &[("cookie", &cookie)], "").await;
    assert_eq!(offline.status, StatusCode::OK);
    assert!(offline.headers.get(header::SET_COOKIE).is_none());
    assert!(!offline.body.contains("name=\"csrf\""));
    assert!(!offline.body.contains("phone"));
}

#[path = "credentials_tests.rs"]
mod credentials;
