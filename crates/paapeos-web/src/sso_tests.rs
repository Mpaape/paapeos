//! Single sign-on end to end (ADR 17), against a fake identity provider
//! that signs real tokens: the button, the redirect, the callback and the
//! session it opens, the attempts to send the browser elsewhere or to replay
//! an answer, approving a device from a session opened this way, and the
//! provider ending sessions, event streams included. With the app platform
//! on, every credential is one kind of caller, and the provider's groups
//! decide who manages apps.

use super::*;
use axum::body::Body;
use axum::http::Request;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ed25519_dalek::Signer as _;
use paapeos_app::apps::{Apps, AppsSettings};
use paapeos_app::events::{Bus, Notifier};
use paapeos_app::sso::{Sso, BACKCHANNEL_EVENT};
use paapeos_app::{ActionLimit, Providers};
use paapeos_core::async_trait;
use paapeos_core::config::AppPlatform;
use paapeos_core::events::EventKind;
use paapeos_core::identity::{
    Claims, CodeExchange, IdentityProvider, Jwk, JwkSet, ProviderMetadata, TokenResponse,
};
use paapeos_core::model::AuditOutcome;
use paapeos_core::ports::{
    AuditLog, EventSink, ManualClock, ProviderError, ProviderResult, StateStore,
};
use paapeos_store::MemoryStore;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;
use tower::ServiceExt;

const ISSUER: &str = "https://id.example.com";
const OPERATOR: &str = "paapeos_operator-token-0123456789abcdef";
/// A configured token that happens to start as an app's secret does.
const KIOSK: &str = "paapeos_app_kiosk-token-0123456789abcdef";
const FORM: (&str, &str) = ("content-type", "application/x-www-form-urlencoded");
const PHONE: &str = "Mozilla/5.0 (Android 14; Mobile; rv:133.0) Gecko/133.0 Firefox/133.0";
const SUBJECT: &str = "0b5e7a1c-0000-4000-8000-00000000000a";

/// A provider on paper: it publishes one Ed25519 key and answers a code
/// with the token prepared for it.
struct Fake {
    key: ed25519_dalek::SigningKey,
    tokens: Mutex<HashMap<String, String>>,
    /// The claims its metadata lists, when it does.
    claims: Option<Vec<String>>,
    /// Whether it prescribes its own button.
    branded: bool,
}

impl Fake {
    fn new() -> Fake {
        Fake {
            key: ed25519_dalek::SigningKey::from_bytes(&[3; 32]),
            tokens: Mutex::new(HashMap::new()),
            claims: None,
            branded: false,
        }
    }

    fn sign(&self, header: &Value, claims: &Value) -> String {
        let signed = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(header.to_string()),
            URL_SAFE_NO_PAD.encode(claims.to_string())
        );
        let signature = self.key.sign(signed.as_bytes()).to_bytes();
        format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature))
    }

    /// The ID token of someone who typed their password at the provider
    /// just now.
    fn id_token(&self, nonce: &str, groups: Value, name: &str) -> String {
        self.id_token_at(nonce, groups, name, Some(time::now_unix()))
    }

    /// The ID token of someone who authenticated at the provider at
    /// `auth_time` (`None`: the provider does not say).
    fn id_token_at(
        &self,
        nonce: &str,
        groups: Value,
        name: &str,
        auth_time: Option<u64>,
    ) -> String {
        let now = time::now_unix();
        let mut claims = json!({
            "iss": ISSUER, "aud": "paapeos", "sub": SUBJECT, "sid": "idp-session-1",
            "exp": now + 300, "iat": now, "nonce": nonce,
            "preferred_username": name, "groups": groups,
        });
        if let Some(at) = auth_time {
            claims["auth_time"] = json!(at);
        }
        self.sign(&json!({"alg": "EdDSA", "kid": "k1"}), &claims)
    }
}

#[async_trait]
impl IdentityProvider for Fake {
    fn button(&self, _issuer: &str) -> Option<paapeos_core::identity::ProviderButton> {
        self.branded
            .then_some(paapeos_core::identity::ProviderButton {
                name: "Example",
                mark: b"a mark",
                font: b"a font",
                font_licence: "a licence",
            })
    }

    async fn metadata(&self, _issuer: &str) -> ProviderResult<ProviderMetadata> {
        Ok(ProviderMetadata {
            issuer: ISSUER.into(),
            authorization_endpoint: format!("{ISSUER}/authorize"),
            token_endpoint: format!("{ISSUER}/token"),
            jwks_uri: format!("{ISSUER}/keys"),
            userinfo_endpoint: None,
            end_session_endpoint: Some(format!("{ISSUER}/logout")),
            code_challenge_methods_supported: Some(vec!["S256".into()]),
            id_token_signing_alg_values_supported: None,
            authorization_response_iss_parameter_supported: Some(true),
            backchannel_logout_supported: Some(true),
            claims_supported: self.claims.clone(),
        })
    }

    async fn keys(&self, _jwks_uri: &str) -> ProviderResult<JwkSet> {
        Ok(JwkSet {
            keys: vec![Jwk {
                kty: "OKP".into(),
                kid: Some("k1".into()),
                alg: None,
                usage: Some("sig".into()),
                n: None,
                e: None,
                crv: Some("Ed25519".into()),
                x: Some(URL_SAFE_NO_PAD.encode(self.key.verifying_key().as_bytes())),
                y: None,
            }],
        })
    }

    async fn exchange(&self, request: &CodeExchange) -> ProviderResult<TokenResponse> {
        let token = self
            .tokens
            .lock()
            .unwrap()
            .remove(&request.code)
            .ok_or_else(|| ProviderError::Unauthorized("invalid_grant".into()))?;
        Ok(TokenResponse {
            id_token: Some(token),
            access_token: None,
            token_type: Some("Bearer".into()),
        })
    }

    async fn userinfo(&self, _endpoint: &str, _token: &str) -> ProviderResult<Claims> {
        Err(ProviderError::Unsupported("not used".into()))
    }
}

const OIDC: &str = r#"
mode = "oidc"

[[tokens]]
name = "owner"
role = "operator"
sha256 = "HASH"

[[tokens]]
name = "kiosk"
role = "viewer"
sha256 = "KIOSK"

[oidc]
provider_name = "Example ID"
issuer = "https://id.example.com"
client_id = "paapeos"
operator_groups = ["lab-admins"]
viewer_groups = ["family"]
"#;

/// A server with single sign-on through `fake`, its sessions and audit log
/// in `store`; `with_sso` false builds the same server with it turned off.
fn server(store: &Arc<MemoryStore>, fake: &Arc<Fake>, with_sso: bool) -> Router {
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
        .with_audit(store.clone());
    router(state(store, fake, with_sso, service))
}

/// The state of a server with single sign-on through `fake` (turned off
/// when `with_sso` is false) and the use cases of `service`.
fn state(store: &Arc<MemoryStore>, fake: &Arc<Fake>, with_sso: bool, service: Service) -> AppState {
    state_from(OIDC, store, fake, with_sso, service)
}

/// [`state`], from the `[auth]` section `raw` instead of [`OIDC`].
fn state_from(
    raw: &str,
    store: &Arc<MemoryStore>,
    fake: &Arc<Fake>,
    with_sso: bool,
    service: Service,
) -> AppState {
    let raw = raw
        .replace("HASH", &auth::hash_token(OPERATOR))
        .replace("KIOSK", &auth::hash_token(KIOSK));
    let raw = if with_sso {
        raw
    } else {
        raw.replace("mode = \"oidc\"", "mode = \"token\"")
            .split("[oidc]")
            .next()
            .unwrap()
            .to_string()
    };
    let settings: auth::AuthSettings = toml::from_str(&raw).unwrap();
    let mut auth =
        Auth::from_settings(&settings)
            .unwrap()
            .with_sessions(store.clone(), store.clone(), true);
    if let Some(oidc) = &settings.oidc {
        let config = oidc.config(Some("https://paapeos.example.com")).unwrap();
        auth = auth.with_sso(Sso::new(config, fake.clone(), store.clone(), store.clone()));
    }
    AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth,
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    }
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

    fn set_cookie(&self, name: &str) -> Option<String> {
        self.headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .find(|value| value.starts_with(&format!("{name}=")))
            .map(str::to_string)
    }

    fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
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

fn param(url: &str, name: &str) -> String {
    url.split_once('?')
        .map(|(_, query)| query)
        .unwrap_or_default()
        .split('&')
        .find_map(|pair| pair.strip_prefix(&format!("{name}=")))
        .unwrap_or_default()
        .to_string()
}

/// Percent-encodes everything but the unreserved characters.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// The `name=value` of a `Set-Cookie` value.
fn pair(set_cookie: &str) -> String {
    set_cookie.split(';').next().unwrap().to_string()
}

/// Presses the button with `next`; returns the provider's address and the
/// state cookie.
async fn start(server: &Router, next: &str) -> (String, String) {
    start_in(server, next, None).await
}

/// Presses the button with `next` in a browser that has the session
/// `cookie`, if any.
async fn start_in(server: &Router, next: &str, cookie: Option<&str>) -> (String, String) {
    let mut headers = vec![FORM, ("user-agent", PHONE)];
    if let Some(cookie) = cookie {
        headers.push(("cookie", cookie));
    }
    let pressed = call(
        server,
        "POST",
        "/login/sso",
        &headers,
        &format!("next={}&remember=on", encode(next)),
    )
    .await;
    // Not a redirect: a page that moves on by itself, so that no redirect
    // after the form leaves this site (`form-action 'self'`), whatever
    // hosts the provider sends the browser through.
    assert_eq!(pressed.status, StatusCode::OK, "{}", pressed.body);
    let url = pressed
        .header("refresh")
        .strip_prefix("0;url=")
        .expect("a page that moves on")
        .to_string();
    assert!(url.starts_with(&format!("{ISSUER}/authorize?")), "{url}");
    assert!(
        pressed.body.contains(&url.replace('&', "&amp;")),
        "and a link: {}",
        pressed.body
    );
    assert!(pressed.body.contains("On the way to Example ID"));
    assert!(pressed.header("location").is_empty());
    let cookie = pressed
        .set_cookie(controllers::sso::SSO_COOKIE)
        .expect("a state cookie");
    assert!(
        cookie.contains("SameSite=Lax") && cookie.contains("HttpOnly") && cookie.contains("Secure")
    );
    // `__Host-`: only this host can set it, so a sibling host under the
    // same domain cannot plant a state of its own.
    assert!(cookie.starts_with("__Host-paapeos_sso="), "{cookie}");
    assert!(cookie.contains("; Path=/;") && !cookie.contains("Domain"));
    (url, pair(&cookie))
}

/// Comes back from the provider with `token` for the sign-in at `url`.
async fn come_back(
    server: &Router,
    fake: &Fake,
    url: &str,
    state_cookie: &str,
    token: String,
) -> Answer {
    let code = format!("code-{}", &param(url, "state")[..8]);
    fake.tokens.lock().unwrap().insert(code.clone(), token);
    call(
        server,
        "GET",
        &format!(
            "/login/sso/callback?state={}&code={code}&iss={}",
            param(url, "state"),
            encode(ISSUER)
        ),
        &[("cookie", state_cookie), ("user-agent", PHONE)],
        "",
    )
    .await
}

/// A full sign-in of a member of `groups`; returns the session cookie.
async fn sign_in(server: &Router, fake: &Fake, groups: Value) -> String {
    let (url, state) = start(server, "/infra").await;
    let token = fake.id_token(&param(&url, "nonce"), groups, "alex");
    let back = come_back(server, fake, &url, &state, token).await;
    assert_eq!(back.status, StatusCode::OK, "{}", back.body);
    pair(&back.set_cookie(auth::SESSION_COOKIE).expect("a session"))
}

async fn whoami(server: &Router, cookie: &str) -> Value {
    call(server, "GET", "/api/v1/whoami", &[("cookie", cookie)], "")
        .await
        .json()
}

#[tokio::test]
async fn a_provider_that_prescribes_its_button_gets_it() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake {
        branded: true,
        ..Fake::new()
    });
    let branded = server(&store, &fake, true);
    let page = call(&branded, "GET", "/login", &[("accept-language", "pt")], "").await;
    assert!(page.body.contains("class=\"button branded\""));
    assert!(page.body.contains("src=\"/login/provider/mark.png\""));
    assert!(page.body.contains("href=\"/login/provider/button.css\""));
    assert!(page.body.contains("Fazer login com o Example"));
    for (file, kind, body) in [
        ("mark.png", "image/png", "a mark"),
        (
            "button.css",
            "text/css; charset=utf-8",
            crate::controllers::sso::BUTTON_STYLE,
        ),
        ("font.woff2", "font/woff2", "a font"),
        ("font-OFL.txt", "text/plain; charset=utf-8", "a licence"),
    ] {
        let path = format!("/login/provider/{file}");
        let held = call(&branded, "GET", &path, &[], "").await;
        assert_eq!((held.status, held.body.as_str()), (StatusCode::OK, body));
        assert_eq!(held.header("content-type"), kind);
    }
    let none = call(&branded, "GET", "/login/provider/else", &[], "").await;
    assert_eq!(none.status, StatusCode::NOT_FOUND);
    let plain = server(&store, &Arc::new(Fake::new()), true);
    let page = call(&plain, "GET", "/login", &[], "").await;
    assert!(!page.body.contains("branded"), "{}", page.body);
    let none = call(&plain, "GET", "/login/provider/mark.png", &[], "").await;
    assert_eq!(none.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_sign_in_page_offers_the_provider_with_the_strict_policy() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let server = server(&store, &fake, true);
    let page = call(&server, "GET", "/login?next=/infra", &[], "").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(
        page.body.contains("Sign in with Example ID"),
        "{}",
        page.body
    );
    assert!(page.body.contains("action=\"/login/sso\""));
    let token = "href=\"/login?with=token&amp;next=/infra\"";
    assert!(page.body.contains(token), "tokens keep working");
    // The policy stays strict: the way to the provider is not a form's
    // redirect but a page that moves on by itself (see `start`).
    let policy = page.header("content-security-policy");
    assert!(policy.contains("form-action 'self'"), "{policy}");
    assert!(!policy.contains("id.example.com"), "{policy}");
    assert!(policy.contains("script-src 'self'"));
    for lang in ["es", "pt"] {
        let page = call(&server, "GET", "/login", &[("accept-language", lang)], "").await;
        assert!(
            page.body.contains("Example ID") && !page.body.contains("Sign in with"),
            "{lang}"
        );
    }
    // Every other page keeps the strict policy.
    let other = call(&server, "GET", "/healthz", &[], "").await;
    assert!(!other
        .header("content-security-policy")
        .contains("id.example.com"));
}

/// Somebody opens an application behind the reverse proxy (ADR 85) and
/// signs in with the provider: they arrive at the application.
#[tokio::test]
async fn signing_in_for_an_application_goes_on_to_it() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200));
    let mut state = state(&store, &fake, true, service);
    state.config = Config::from_toml(
        "[[apps]]\nname = \"Wiki\"\nurl = \"https://wiki.example.com\"\n\
         [forward_auth.apps.wiki]\nhost = \"wiki.example.com\"\nname = \"Wiki\"\nlink = \"wiki\"\n",
    )
    .unwrap();
    state.server.public_url = Some("https://paapeos.example.com".into());
    state.auth = state.auth.with_passes(store.clone(), store.clone());
    let server = router(state);
    // The server is set up: an administrator has signed in (ADR 86).
    let (url, cookie) = start(&server, "/").await;
    let token = fake.id_token(&param(&url, "nonce"), json!(["lab-admins"]), "ops");
    come_back(&server, &fake, &url, &cookie, token).await;
    let own = format!(
        "/login/continue?to=https%3A//wiki.example.com/page%3Fx%3D1&try={}",
        "A".repeat(43)
    );
    let (url, cookie) = start(&server, &own).await;
    let token = fake.id_token(&param(&url, "nonce"), json!(["lab-admins"]), "alex");
    let back = come_back(&server, &fake, &url, &cookie, token).await;
    assert_eq!(back.header("refresh"), format!("0;url={own}&sent=1"));
    // The next to come reads what they sign in for.
    let page = call(
        &server,
        "GET",
        &format!("/login?next={}", encode(&own)),
        &[],
        "",
    )
    .await;
    assert!(
        page.body.contains("<h1>Continue to Wiki</h1>"),
        "{}",
        page.body
    );
    let session = pair(&back.set_cookie(auth::SESSION_COOKIE).unwrap());
    let ready = call(&server, "GET", &own, &[("cookie", &session)], "").await;
    assert!(
        ready
            .header("refresh")
            .starts_with("0;url=https://wiki.example.com/.paapeos/enter?ticket="),
        "{}",
        ready.body
    );
}

#[tokio::test]
async fn a_member_signs_in_and_gets_the_same_session_a_token_gives() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let server = server(&store, &fake, true);
    let (url, state) = start(&server, "/infra").await;
    assert!(url.starts_with("https://id.example.com/authorize?"));
    assert_eq!(param(&url, "code_challenge_method"), "S256");
    assert_eq!(param(&url, "state"), state.split_once('=').unwrap().1);
    let token = fake.id_token(&param(&url, "nonce"), json!(["lab-admins"]), "alex");
    let back = come_back(&server, &fake, &url, &state, token).await;
    assert_eq!(back.status, StatusCode::OK, "{}", back.body);
    assert_eq!(
        back.header("refresh"),
        "0;url=/infra?sent=1",
        "a same-site navigation"
    );
    assert!(back.body.contains("href=\"/infra?sent=1\""));
    let session = back.set_cookie(auth::SESSION_COOKIE).unwrap();
    assert!(
        session.contains("SameSite=Strict") && session.contains("Max-Age="),
        "remembered: {session}"
    );
    let cleared = back.set_cookie(controllers::sso::SSO_COOKIE).unwrap();
    assert!(cleared.contains("Max-Age=0"), "the state cookie goes");
    let me = whoami(&server, &pair(&session)).await;
    assert_eq!(me["name"], "alex");
    assert_eq!(me["role"], "operator");
    assert_eq!(me["via"], "session");
    assert_eq!(me["mode"], "oidc");
    let list = call(
        &server,
        "GET",
        "/api/v1/sessions",
        &[("cookie", &pair(&session))],
        "",
    )
    .await;
    let sessions = list.json()["sessions"]["data"].as_array().cloned().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["device"], "Firefox · Android");
    // An API token still works next to it.
    let bearer = format!("Bearer {OPERATOR}");
    let me = call(
        &server,
        "GET",
        "/api/v1/whoami",
        &[("authorization", &bearer)],
        "",
    )
    .await;
    assert_eq!(me.json()["name"], "owner");
}

#[tokio::test]
async fn a_member_the_provider_signs_in_lands_on_a_page_they_may_open() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let raw = format!("{OIDC}member_groups = [\"kids\"]\n");
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200));
    let server = router(state_from(&raw, &store, &fake, true, service));
    // Pressed on the sign-in page itself: no page was asked for.
    let (url, state) = start(&server, "/").await;
    let token = fake.id_token(&param(&url, "nonce"), json!(["kids"]), "alex");
    let back = come_back(&server, &fake, &url, &state, token).await;
    let cookie = pair(&back.set_cookie(auth::SESSION_COOKIE).expect("a session"));
    assert_eq!(whoami(&server, &cookie).await["role"], "member");
    let to = back.header("refresh").strip_prefix("0;url=").unwrap();
    let to = to.strip_suffix("?sent=1").unwrap();
    assert_ne!(to, "/", "a member's home is not the overview");
    let home = call(&server, "GET", to, &[("cookie", &cookie)], "").await;
    assert_eq!(home.status, StatusCode::OK, "{to}: {}", home.body);
}

#[tokio::test]
async fn signing_in_again_with_the_provider_ends_the_session_the_browser_had() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let server = server(&store, &fake, true);
    let first = sign_in(&server, &fake, json!(["lab-admins"])).await;
    assert_eq!(whoami(&server, &first).await["name"], "alex");
    // The button is pressed in the same browser, which sends its session
    // cookie (same site); the provider's answer comes back without it
    // (another site, `SameSite=Strict`).
    let (url, state) = start_in(&server, "/", Some(&first)).await;
    let token = fake.id_token(&param(&url, "nonce"), json!(["lab-admins"]), "alex");
    let back = come_back(&server, &fake, &url, &state, token).await;
    assert_eq!(back.status, StatusCode::OK, "{}", back.body);
    let second = pair(&back.set_cookie(auth::SESSION_COOKIE).unwrap());
    assert_eq!(whoami(&server, &second).await["name"], "alex");
    assert_ne!(
        whoami(&server, &first).await["name"],
        "alex",
        "the old session is over"
    );
    let list = call(
        &server,
        "GET",
        "/api/v1/sessions",
        &[("cookie", &second)],
        "",
    )
    .await;
    let sessions = list.json()["sessions"]["data"].as_array().cloned().unwrap();
    assert_eq!(sessions.len(), 1, "{sessions:?}");
}

#[tokio::test]
async fn a_session_ends_when_the_owner_moves_its_group_to_another_role() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let server = server(&store, &fake, true);
    let browser = sign_in(&server, &fake, json!(["lab-admins"])).await;
    assert_eq!(whoami(&server, &browser).await["role"], "operator");
    // The owner makes "lab-admins" viewers and restarts.
    let demoted = OIDC.replace(
        "operator_groups = [\"lab-admins\"]\nviewer_groups = [\"family\"]",
        "operator_groups = []\nviewer_groups = [\"family\", \"lab-admins\"]",
    );
    assert_ne!(demoted, OIDC);
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
        .with_audit(store.clone());
    let restarted = router(state_from(&demoted, &store, &fake, true, service));
    let me = whoami(&restarted, &browser).await;
    assert_ne!(me["name"], "alex", "{me}");
    // Signing in again gives the role the mapping gives now.
    let browser = sign_in(&restarted, &fake, json!(["lab-admins"])).await;
    assert_eq!(whoami(&restarted, &browser).await["role"], "viewer");
}

#[tokio::test]
async fn a_token_given_a_signed_in_name_later_ends_that_name_s_sessions() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let server = server(&store, &fake, true);
    let browser = sign_in(&server, &fake, json!(["family"])).await;
    assert_eq!(whoami(&server, &browser).await["name"], "alex");
    // The owner adds a token named "alex" and restarts.
    let with_token = OIDC.replace(
        "[oidc]",
        &format!(
            "[[tokens]]\nname = \"alex\"\nrole = \"viewer\"\nsha256 = \"{}\"\n\n[oidc]",
            auth::hash_token("paapeos_alex-token-0123456789abcdef")
        ),
    );
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
        .with_audit(store.clone());
    let restarted = router(state_from(&with_token, &store, &fake, true, service));
    assert_ne!(whoami(&restarted, &browser).await["name"], "alex");
}

#[tokio::test]
async fn the_return_address_never_leaves_this_site() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let server = server(&store, &fake, true);
    for next in [
        "https://evil.example.com/",
        "//evil.example.com/",
        "/\\evil.example.com",
        "/\tevil",
        "javascript:alert(1)",
        "evil.example.com",
    ] {
        let (url, state) = start(&server, next).await;
        let token = fake.id_token(&param(&url, "nonce"), json!(["family"]), "alex");
        let back = come_back(&server, &fake, &url, &state, token).await;
        assert_eq!(back.status, StatusCode::OK, "{next}: {}", back.body);
        assert_eq!(back.header("refresh"), "0;url=/?sent=1", "{next}");
        assert!(!back.body.contains("evil"), "{next}");
        assert!(back.header("location").is_empty());
    }
    // The start is a same-site form: another site cannot press the button.
    let forged = call(
        &server,
        "POST",
        "/login/sso",
        &[
            FORM,
            ("origin", "https://evil.example.com"),
            ("host", "paapeos.example.com"),
        ],
        "next=/",
    )
    .await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn an_answer_without_its_browser_replayed_or_from_another_issuer_opens_nothing() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let server = server(&store, &fake, true);

    // Login CSRF: an attacker's answer pushed into a victim's browser,
    // which has no state cookie (or another one).
    let (url, _state) = start(&server, "/").await;
    let token = fake.id_token(&param(&url, "nonce"), json!(["lab-admins"]), "mallory");
    let back = come_back(&server, &fake, &url, "__Host-paapeos_sso=another", token).await;
    assert_eq!(back.status, StatusCode::BAD_REQUEST, "{}", back.body);
    assert!(back.set_cookie(auth::SESSION_COOKIE).is_none());
    assert!(back.body.contains("started in another browser"));

    // A sibling host can set a cookie for the whole domain, but not one
    // whose name starts with `__Host-`: a state planted under the plain
    // name is not the browser's.
    let (url, state) = start(&server, "/").await;
    let planted = state.replace("__Host-paapeos_sso=", "paapeos_sso=");
    let token = fake.id_token(&param(&url, "nonce"), json!(["lab-admins"]), "mallory");
    let back = come_back(&server, &fake, &url, &planted, token).await;
    assert_eq!(back.status, StatusCode::BAD_REQUEST, "{}", back.body);
    assert!(back.set_cookie(auth::SESSION_COOKIE).is_none());

    // A good answer, then the same again.
    let (url, state) = start(&server, "/").await;
    let token = fake.id_token(&param(&url, "nonce"), json!(["family"]), "alex");
    let first = come_back(&server, &fake, &url, &state, token.clone()).await;
    assert_eq!(first.status, StatusCode::OK);
    let again = come_back(&server, &fake, &url, &state, token).await;
    assert_eq!(again.status, StatusCode::BAD_REQUEST);
    assert!(again.set_cookie(auth::SESSION_COOKIE).is_none());

    // Mix-up: the answer names another issuer.
    let (url, state) = start(&server, "/").await;
    let mixed = call(
        &server,
        "GET",
        &format!(
            "/login/sso/callback?state={}&code=x&iss=https%3A%2F%2Fevil.example.com",
            param(&url, "state")
        ),
        &[("cookie", &state)],
        "",
    )
    .await;
    assert_eq!(mixed.status, StatusCode::UNAUTHORIZED);
    assert!(mixed.set_cookie(auth::SESSION_COOKIE).is_none());

    // The provider promises iss; an answer without it is refused.
    let (url, state) = start(&server, "/").await;
    let token = fake.id_token(&param(&url, "nonce"), json!(["family"]), "alex");
    fake.tokens.lock().unwrap().insert("c".into(), token);
    let silent = call(
        &server,
        "GET",
        &format!("/login/sso/callback?state={}&code=c", param(&url, "state")),
        &[("cookie", &state)],
        "",
    )
    .await;
    assert_eq!(silent.status, StatusCode::UNAUTHORIZED);

    let audited: Vec<_> = store
        .recent(50)
        .await
        .unwrap()
        .into_iter()
        .filter(|event| event.action == paapeos_app::sso::SIGN_IN_ACTION)
        .collect();
    // Every refusal is recorded, the replay too (within the limits on
    // refusals anyone can cause).
    assert_eq!(audited.len(), 5, "{audited:?}");
    assert!(audited.iter().any(
        |event| matches!(&event.outcome, AuditOutcome::Refused(why) if why.contains("already used"))
    ));
}

#[tokio::test]
async fn no_group_no_entry_and_a_token_name_cannot_be_taken() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let server = server(&store, &fake, true);
    let (url, state) = start(&server, "/").await;
    let token = fake.id_token(&param(&url, "nonce"), json!(["guests"]), "alex");
    let back = come_back(&server, &fake, &url, &state, token).await;
    assert_eq!(back.status, StatusCode::FORBIDDEN);
    assert!(back.body.contains("not registered on this server"));
    assert!(back.set_cookie(auth::SESSION_COOKIE).is_none());

    let (url, state) = start(&server, "/").await;
    let token = fake.id_token(&param(&url, "nonce"), json!(["lab-admins"]), "owner");
    let back = come_back(&server, &fake, &url, &state, token).await;
    assert_eq!(back.status, StatusCode::FORBIDDEN);
    assert!(back.set_cookie(auth::SESSION_COOKIE).is_none());
    // Both refusals are in the audit log, the taken name too.
    let refused: Vec<_> = store
        .recent(10)
        .await
        .unwrap()
        .into_iter()
        .filter(|event| event.action == paapeos_app::sso::SIGN_IN_ACTION)
        .collect();
    assert_eq!(refused.len(), 2, "{refused:?}");
    assert_eq!(refused[0].actor, "owner");
    assert!(
        matches!(&refused[0].outcome, AuditOutcome::Refused(why) if why.contains("name of an API token")),
        "{refused:?}"
    );
}

#[tokio::test]
async fn nobody_fills_the_audit_log_by_posting_logout_tokens() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let server = server(&store, &fake, true);
    let alg = "A".repeat(12_000);
    let junk = format!(
        "{}.e30.c2ln",
        URL_SAFE_NO_PAD.encode(json!({ "alg": alg }).to_string())
    );
    for n in 0..40 {
        let token = if n % 2 == 0 {
            junk.clone()
        } else {
            format!("x{n}")
        };
        let refused = call(
            &server,
            "POST",
            "/login/sso/logout",
            &[FORM],
            &format!("logout_token={}", encode(&token)),
        )
        .await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    }
    let recorded: Vec<_> = store
        .recent(100)
        .await
        .unwrap()
        .into_iter()
        .filter(|event| event.action == paapeos_app::sso::LOGOUT_ACTION)
        .collect();
    assert_eq!(
        recorded.len(),
        paapeos_app::sso::REFUSALS_PER_PLACE as usize + 1,
        "{recorded:?}"
    );
    assert!(recorded.iter().all(|event| matches!(
        &event.outcome,
        AuditOutcome::Refused(why) if why.chars().count() <= paapeos_app::sso::REASON_LIMIT
    )));
}

#[path = "sso_accounts_tests.rs"]
mod accounts;

/// Asks for a device code as `paapeos login` does; returns the user code
/// and the device code.
async fn ask_device(server: &Router) -> (String, String) {
    let asked = call(
        server,
        "POST",
        "/api/v1/device/code",
        &[FORM, ("host", "lab.test"), ("x-forwarded-proto", "https")],
        "client_id=paapeos&device_name=laptop",
    )
    .await;
    assert_eq!(asked.status, StatusCode::OK, "{}", asked.body);
    let user_code = asked.json()["user_code"].as_str().unwrap().to_string();
    let device_code = asked.json()["device_code"].as_str().unwrap().to_string();
    (user_code, device_code)
}

/// The approval page for `user_code` in the browser `browser`, and the CSRF
/// token in it.
async fn approval_page(server: &Router, browser: &str, user_code: &str) -> (Answer, String) {
    let page = call(
        server,
        "GET",
        &format!("/device?code={user_code}"),
        &[("cookie", browser)],
        "",
    )
    .await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    let start = page.body.find("name=\"csrf\" value=\"").unwrap() + 19;
    let csrf = page.body[start..start + 64].to_string();
    (page, csrf)
}

/// Approves `user_code` as an operator from the browser `browser`.
async fn approve_operator(server: &Router, browser: &str, user_code: &str, csrf: &str) -> Answer {
    call(
        server,
        "POST",
        "/device",
        &[("cookie", browser), FORM],
        &format!("code={user_code}&typed={user_code}&role=operator&decision=approve&csrf={csrf}"),
    )
    .await
}

/// Asks for a device code as `paapeos login` does, approves it as an
/// operator from the session `browser` (signed in with the provider just
/// now, typing the password there) and collects the device's credential.
async fn approve_device(server: &Router, browser: &str) -> Answer {
    let (user_code, device_code) = ask_device(server).await;
    let (_, csrf) = approval_page(server, browser, &user_code).await;
    // Just authenticated at the provider: operator may be granted without
    // a token to type.
    let approved = call(
        server,
        "POST",
        "/device",
        &[("cookie", browser), FORM],
        &format!("code={user_code}&typed={user_code}&role=operator&decision=approve&csrf={csrf}"),
    )
    .await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    collect(server, &device_code).await
}

/// What the device that holds `device_code` collects.
async fn collect(server: &Router, device_code: &str) -> Answer {
    call(
        server,
        "POST",
        "/api/v1/device/token",
        &[FORM],
        &format!("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code&device_code={device_code}"),
    )
    .await
}

#[tokio::test]
async fn a_session_opened_with_the_provider_approves_paapeos_login() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let server = server(&store, &fake, true);
    let browser = sign_in(&server, &fake, json!(["lab-admins"])).await;
    let collected = approve_device(&server, &browser).await;
    assert_eq!(collected.status, StatusCode::OK, "{}", collected.body);
    let name = collected.json()["name"].as_str().unwrap().to_string();
    assert!(name.starts_with("alex/program-"), "{name}");
    assert_eq!(collected.json()["role"], "operator");
    let bearer = format!(
        "Bearer {}",
        collected.json()["access_token"].as_str().unwrap()
    );
    let me = call(
        &server,
        "GET",
        "/api/v1/whoami",
        &[("authorization", &bearer)],
        "",
    )
    .await;
    assert_eq!(me.json()["name"], name.as_str());

    // The device carries the browser's origin, and so the time of that one
    // sign-in with the provider: approving a device, or a device approving
    // another, never starts the time again, so the groups read then are
    // trusted for `reauthenticate_after_hours` at most, along the chain.
    let all = paapeos_core::ports::SessionStore::sessions(store.as_ref())
        .await
        .unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].origin, all[1].origin);
    let router_state = state(
        &store,
        &fake,
        true,
        Service::new(Providers::default(), Vec::new(), Duration::from_millis(200)),
    );
    let sso = router_state.auth.sso().unwrap();
    let week = 168 * 3600;
    let now = time::now_unix();
    assert!(sso.still_trusted(&all[0].origin, now).is_ok());
    assert!(sso.still_trusted(&all[0].origin, now + week).is_err());

    // When single sign-on is turned off, both the browser and the device
    // it approved are signed out.
    let without = self::server(&store, &fake, false);
    assert_ne!(whoami(&without, &browser).await["signed_in"], true);
    let me = call(
        &without,
        "GET",
        "/api/v1/whoami",
        &[("authorization", &bearer)],
        "",
    )
    .await;
    assert_eq!(me.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn granting_operator_needs_a_password_typed_at_the_provider_again() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let whole = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
        .with_audit(store.clone());
    let mut app = state(&store, &fake, true, whole);
    app.auth = app.auth.with_credentials(store.clone(), store.clone());
    let server = router(app);
    // Someone at an owner's unlocked browser signs out and back in: the
    // provider's session is still open, so it answers at once, and its
    // ID token says the owner authenticated hours ago.
    let (url, state) = start(&server, "/").await;
    let hours_ago = time::now_unix() - 4 * 3600;
    let token = fake.id_token_at(
        &param(&url, "nonce"),
        json!(["lab-admins"]),
        "alex",
        Some(hours_ago),
    );
    let back = come_back(&server, &fake, &url, &state, token).await;
    let browser = pair(&back.set_cookie(auth::SESSION_COOKIE).unwrap());
    assert_eq!(whoami(&server, &browser).await["role"], "operator");
    // A program that acts is let in only after a sign-in of now...
    let (user_code, _) = ask_device(&server).await;
    let (page, csrf) = approval_page(&server, &browser, &user_code).await;
    assert!(
        page.body.contains("name=\"typed\""),
        "as a viewer, its code"
    );
    let refused = approve_operator(&server, &browser, &user_code, &csrf).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    assert!(refused.body.contains("why=prove"), "{}", refused.body);
    // ...and so is the credential of one issued.
    let issue = |browser: String, csrf: String| {
        let server = server.clone();
        async move {
            let body = format!("name=helper&kind=agent&role=operator&csrf={csrf}");
            let headers = [FORM, ("cookie", browser.as_str())];
            call(&server, "POST", "/credentials", &headers, &body).await
        }
    };
    let refused = issue(browser.clone(), csrf).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);

    // Signing in again asks the provider for the password (prompt=login,
    // max_age=0)...
    let pressed = call(
        &server,
        "POST",
        "/login/sso",
        &[FORM, ("cookie", &browser)],
        &format!("next={}&fresh=on", encode("/credentials")),
    )
    .await;
    let url = pressed
        .header("refresh")
        .trim_start_matches("0;url=")
        .to_string();
    assert_eq!(param(&url, "prompt"), "login");
    assert_eq!(param(&url, "max_age"), "0");
    let state = pair(&pressed.set_cookie(controllers::sso::SSO_COOKIE).unwrap());
    // ...and a provider that does not do it is refused.
    let token = fake.id_token_at(
        &param(&url, "nonce"),
        json!(["lab-admins"]),
        "alex",
        Some(hours_ago),
    );
    let back = come_back(&server, &fake, &url, &state, token).await;
    assert_eq!(back.status, StatusCode::UNAUTHORIZED, "{}", back.body);
    assert!(back.set_cookie(auth::SESSION_COOKIE).is_none());

    // With the password typed again, the new session may grant operator
    // for five minutes; the old one is over.
    let pressed = call(
        &server,
        "POST",
        "/login/sso",
        &[FORM, ("cookie", &browser)],
        &format!("next={}&fresh=on", encode("/credentials")),
    )
    .await;
    let url = pressed
        .header("refresh")
        .trim_start_matches("0;url=")
        .to_string();
    let state = pair(&pressed.set_cookie(controllers::sso::SSO_COOKIE).unwrap());
    let token = fake.id_token(&param(&url, "nonce"), json!(["lab-admins"]), "alex");
    let back = come_back(&server, &fake, &url, &state, token).await;
    assert_eq!(back.header("refresh"), "0;url=/credentials?sent=1");
    let fresh = pair(&back.set_cookie(auth::SESSION_COOKIE).unwrap());
    assert_ne!(whoami(&server, &browser).await["name"], "alex");
    let (user_code, _) = ask_device(&server).await;
    let (_, csrf) = approval_page(&server, &fresh, &user_code).await;
    let issued = issue(fresh, csrf).await;
    assert_eq!(issued.status, StatusCode::CREATED, "{}", issued.body);
}

#[tokio::test]
async fn a_credential_of_somebody_known_only_through_the_provider_ends_in_thirty_days() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
        .with_audit(store.clone());
    let mut app = state(&store, &fake, true, service);
    app.auth = app.auth.with_credentials(store.clone(), store.clone());
    let server = router(app);
    let browser = sign_in(&server, &fake, json!(["family"])).await;
    let page = call(&server, "GET", "/credentials", &[("cookie", &browser)], "").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert!(page.body.contains("at most 30 days"), "{}", page.body);
    let start = page.body.find("name=\"csrf\" value=\"").unwrap() + 19;
    let csrf = &page.body[start..start + 64];

    let asked = call(
        &server,
        "POST",
        "/api/v1/credentials",
        &[
            ("cookie", &browser),
            ("x-csrf-token", csrf),
            ("content-type", "application/json"),
        ],
        r#"{"name": "hermes", "kind": "agent", "role": "viewer"}"#,
    )
    .await;
    assert_eq!(asked.status, StatusCode::CREATED, "{}", asked.body);
    let id = asked.json()["credential"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let key = format!("credentials/{id}");
    let record = || async {
        let bytes = store.get(&key).await.unwrap().unwrap();
        serde_json::from_slice::<paapeos_core::credentials::CredentialRecord>(&bytes).unwrap()
    };
    let in_thirty_days = || time::now_unix() + 30 * 86_400;
    let end = record()
        .await
        .expires_at
        .expect("an end, though none was asked");
    assert!(end.abs_diff(in_thirty_days()) < 60, "{end}");

    // As if most of the time had gone by: the next sign-in extends it.
    let mut older = record().await;
    older.expires_at = Some(time::now_unix() + 1000);
    store
        .put(&key, serde_json::to_vec(&older).unwrap())
        .await
        .unwrap();
    sign_in(&server, &fake, json!(["family"])).await;
    let end = record().await.expires_at.unwrap();
    assert!(end.abs_diff(in_thirty_days()) < 60, "{end}");
}

#[tokio::test]
async fn the_provider_signs_people_out_with_a_signed_logout_token_only() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let server = server(&store, &fake, true);
    let browser = sign_in(&server, &fake, json!(["family"])).await;
    let now = time::now_unix();
    let claims = json!({
        "iss": ISSUER, "aud": "paapeos", "iat": now, "jti": "j1", "sid": "idp-session-1",
        "events": { BACKCHANNEL_EVENT: {} },
    });
    let forged = ed25519_dalek::SigningKey::from_bytes(&[9; 32]);
    let fake_signer = Fake {
        key: forged,
        tokens: Mutex::new(HashMap::new()),
        claims: None,
        branded: false,
    };
    let bad = fake_signer.sign(
        &json!({"alg": "EdDSA", "kid": "k1", "typ": "logout+jwt"}),
        &claims,
    );
    let refused = call(
        &server,
        "POST",
        "/login/sso/logout",
        &[FORM],
        &format!("logout_token={bad}"),
    )
    .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    assert_eq!(refused.json()["error"], "invalid_request");
    assert_eq!(whoami(&server, &browser).await["signed_in"], true);

    let good = fake.sign(
        &json!({"alg": "EdDSA", "kid": "k1", "typ": "logout+jwt"}),
        &claims,
    );
    let done = call(
        &server,
        "POST",
        "/login/sso/logout",
        &[FORM],
        &format!("logout_token={good}"),
    )
    .await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    assert_eq!(done.json()["ended"], 1);
    assert_eq!(done.header("cache-control"), "no-store");
    assert_ne!(whoami(&server, &browser).await["signed_in"], true);
    let replay = call(
        &server,
        "POST",
        "/login/sso/logout",
        &[FORM],
        &format!("logout_token={good}"),
    )
    .await;
    assert_eq!(replay.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn signing_out_offers_signing_out_at_the_provider_too() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
        .with_audit(store.clone())
        .with_shell(Arc::new(paapeos_app::shell::Shell::new(store.clone())));
    let mut state = state(&store, &fake, true, service);
    state.server.shell = true;
    let server = router(state);
    let browser = sign_in(&server, &fake, json!(["family"])).await;
    let page = call(&server, "GET", "/sessions", &[("cookie", &browser)], "").await;
    let start = page.body.find("name=\"csrf\" value=\"").unwrap() + 19;
    let csrf = page.body[start..start + 64].to_string();
    let kept = call(
        &server,
        "PUT",
        "/api/v1/shell/prefs",
        &[("cookie", &browser), ("x-csrf-token", &csrf)],
        r#"{"theme":"light"}"#,
    )
    .await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.body);
    let out = call(
        &server,
        "POST",
        "/logout",
        &[("cookie", &browser), FORM],
        &format!("csrf={csrf}&forget=on"),
    )
    .await;
    assert_eq!(out.status, StatusCode::OK, "{}", out.body);
    // Already the server's theme, not the one of who just left.
    assert!(out.body.contains("content=\"#08070f\""), "{}", out.body);
    assert!(out
        .set_cookie(auth::SESSION_COOKIE)
        .unwrap()
        .contains("Max-Age=0"));
    assert!(out.body.contains(
        "href=\"https://id.example.com/logout?client_id=paapeos&amp;post_logout_redirect_uri=https%3A%2F%2Fpaapeos.example.com%2Flogin\""
    ), "{}", out.body);
    assert_ne!(whoami(&server, &browser).await["signed_in"], true);
}

/// A browser that is not remembered is the one of a shared computer: there
/// the provider's own session matters most.
#[tokio::test]
async fn signing_out_where_nothing_is_remembered_offers_the_provider_too() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let server = server(&store, &fake, true);
    let headers = [FORM, ("user-agent", PHONE)];
    let pressed = call(&server, "POST", "/login/sso", &headers, "next=/infra").await;
    let url = pressed.header("refresh").replace("0;url=", "");
    let state = pair(&pressed.set_cookie(controllers::sso::SSO_COOKIE).unwrap());
    let token = fake.id_token(&param(&url, "nonce"), json!(["family"]), "alex");
    let back = come_back(&server, &fake, &url, &state, token).await;
    let browser = pair(&back.set_cookie(auth::SESSION_COOKIE).unwrap());
    let page = call(&server, "GET", "/sessions", &[("cookie", &browser)], "").await;
    // The page offers one way out, and it sends only this.
    assert!(!page.body.contains("name=\"forget\""), "{}", page.body);
    let start = page.body.find("name=\"csrf\" value=\"").unwrap() + 19;
    let sent = format!("csrf={}", &page.body[start..start + 64]);
    let headers = [("cookie", browser.as_str()), FORM];
    let out = call(&server, "POST", "/logout", &headers, &sent).await;
    assert!(out
        .set_cookie(auth::SESSION_COOKIE)
        .unwrap()
        .contains("Max-Age=0"));
    assert!(
        out.body.contains("href=\"https://id.example.com/logout?"),
        "{} {}",
        out.status,
        out.header("location")
    );
}

#[test]
fn the_mode_and_the_section_go_together() {
    let parse =
        |raw: &str| Auth::from_settings(&toml::from_str::<auth::AuthSettings>(raw).unwrap());
    let error = parse("mode = \"oidc\"\n").err().unwrap();
    assert!(error.contains("[auth.oidc] is missing"), "{error}");
    let section = "[oidc]\nprovider_name = \"X\"\nissuer = \"https://id.example.com\"\nclient_id = \"c\"\nviewer_groups = [\"v\"]\n";
    let token = format!(
        "[[tokens]]\nname = \"owner\"\nrole = \"operator\"\nsha256 = \"{}\"\n",
        auth::hash_token(OPERATOR)
    );
    let error = parse(&format!("mode = \"token\"\n{token}{section}"))
        .err()
        .unwrap();
    assert!(error.contains("not \"oidc\""), "{error}");
    let auth = parse(&format!("mode = \"oidc\"\n{section}")).unwrap();
    assert_eq!(auth.mode(), auth::AuthMode::Oidc);
    assert!(
        auth.sso_name().is_none(),
        "nothing to show until the provider is wired"
    );
}

// ------------------------------------------------- with the app platform

/// A server with single sign-on, the app platform on (one link app
/// installed by the owner, whose secret is returned) and the event bus.
async fn with_apps(store: &Arc<MemoryStore>, fake: &Arc<Fake>) -> (Router, Arc<Bus>, String) {
    let clock = Arc::new(ManualClock::new(1_000_000));
    let bus = Arc::new(
        Bus::new(store.clone(), clock.clone(), 1000, 8)
            .await
            .unwrap(),
    );
    let notifier = Arc::new(Notifier::new(
        bus.clone(),
        store.clone(),
        Some(store.clone()),
    ));
    let apps = Apps::new(
        store.clone(),
        store.clone(),
        clock,
        AppsSettings {
            platform: AppPlatform {
                enabled: true,
                allowed_hosts: vec!["wiki.example.com".into()],
            },
            sections: paapeos_core::sections::SectionCatalog::default(),
            adapters: Vec::new(),
            services: Vec::new(),
            core: "0.10.0".parse().unwrap(),
            limit: Duration::from_secs(1),
            action_limit: ActionLimit::default(),
        },
    )
    .with_events(bus.clone());
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
        .with_audit(store.clone())
        .with_apps(Arc::new(apps))
        .with_notifier(notifier);
    let server = router(state(store, fake, true, service));
    let manifest = include_str!("../../paapeos-core/src/apps/manifest/fixtures/link.toml");
    let installed = call(
        &server,
        "POST",
        "/api/v1/apps/installed",
        &[
            ("authorization", &format!("Bearer {OPERATOR}")),
            ("content-type", "application/json"),
        ],
        &json!({ "manifest": manifest }).to_string(),
    )
    .await;
    assert_eq!(installed.status, StatusCode::CREATED, "{}", installed.body);
    let secret = installed.json()["secret"].as_str().unwrap().to_string();
    (server, bus, secret)
}

/// Opens the event stream with `credential` (a header) and returns its
/// body.
async fn stream(server: &Router, credential: (&str, &str)) -> axum::body::BodyDataStream {
    let request = Request::builder()
        .uri("/api/v1/events/stream")
        .header(credential.0, credential.1)
        .body(Body::empty())
        .unwrap();
    let response = server.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    response.into_body().into_data_stream()
}

/// The next piece the stream sends, or `None` once it ended; waiting more
/// than five seconds fails the test.
async fn next_of(body: &mut axum::body::BodyDataStream) -> Option<String> {
    use futures::StreamExt;
    tokio::time::timeout(Duration::from_secs(5), body.next())
        .await
        .expect("the stream answers or ends rather than waiting")
        .map(|piece| String::from_utf8_lossy(&piece.unwrap()).to_string())
}

#[tokio::test]
async fn a_back_channel_logout_ends_the_event_streams_of_that_session() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let (server, bus, _) = with_apps(&store, &fake).await;
    let browser = sign_in(&server, &fake, json!(["lab-admins"])).await;
    let device = approve_device(&server, &browser).await;
    assert_eq!(device.status, StatusCode::OK, "{}", device.body);
    let device = format!("Bearer {}", device.json()["access_token"].as_str().unwrap());
    let owner = format!("Bearer {OPERATOR}");
    let mut from_browser = stream(&server, ("cookie", &browser)).await;
    let mut from_device = stream(&server, ("authorization", &device)).await;
    let mut from_owner = stream(&server, ("authorization", &owner)).await;
    // While signed in, each of them is sent what happens.
    let finished = EventKind::TaskFinished {
        task: 1,
        state: "succeeded".into(),
    };
    let first = bus.publish(finished.clone()).await.unwrap().seq;
    for body in [&mut from_browser, &mut from_device, &mut from_owner] {
        let piece = next_of(body).await.expect("an event");
        assert!(piece.contains(&format!("id: {first}\n")), "{piece}");
    }

    // The provider ends its session: the browser's and the device it
    // approved.
    let logout = fake.sign(
        &json!({"alg": "EdDSA", "kid": "k1", "typ": "logout+jwt"}),
        &json!({
            "iss": ISSUER, "aud": "paapeos", "iat": time::now_unix(), "jti": "j-streams",
            "sid": "idp-session-1", "events": { BACKCHANNEL_EVENT: {} },
        }),
    );
    let done = call(
        &server,
        "POST",
        "/login/sso/logout",
        &[FORM],
        &format!("logout_token={logout}"),
    )
    .await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    assert_eq!(done.json()["ended"], 2);

    // What happens next reaches neither, and both streams end; the owner's
    // token is not that session and still hears it.
    let second = bus.publish(finished).await.unwrap().seq;
    assert_eq!(
        next_of(&mut from_browser).await,
        None,
        "the browser's stream"
    );
    assert_eq!(next_of(&mut from_device).await, None, "the device's stream");
    let piece = next_of(&mut from_owner).await.expect("the owner's event");
    assert!(piece.contains(&format!("id: {second}\n")), "{piece}");
}

#[tokio::test]
async fn every_credential_is_one_kind_of_caller_under_single_sign_on() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let (server, _, secret) = with_apps(&store, &fake).await;
    let browser = sign_in(&server, &fake, json!(["lab-admins"])).await;
    let device = approve_device(&server, &browser).await;
    let device = format!("Bearer {}", device.json()["access_token"].as_str().unwrap());
    let app = format!("Bearer {secret}");
    let kiosk = format!("Bearer {KIOSK}");
    let own_route = "/api/v1/apps/self/capabilities/machines";

    // The app's secret is the app, and only on its route, even with a
    // session's cookie beside it: the bearer token decides who calls, and
    // the cookie is not a way back in.
    let answer = call(
        &server,
        "GET",
        own_route,
        &[("authorization", &app), ("cookie", &browser)],
        "",
    )
    .await;
    assert_eq!(
        (answer.status, answer.json()["kind"].as_str()),
        (StatusCode::BAD_REQUEST, Some("not_offered")),
        "a link app reads nothing back, but it was heard as the app"
    );
    for path in [
        "/api/v1/whoami",
        "/api/v1/overview",
        "/api/v1/notifications",
    ] {
        let answer = call(
            &server,
            "GET",
            path,
            &[("authorization", &app), ("cookie", &browser)],
            "",
        )
        .await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{path}");
    }

    // A person, however they signed in, is known and is not an app.
    for credential in [
        ("cookie", browser.as_str()),
        ("authorization", &device),
        ("authorization", &kiosk),
    ] {
        let answer = call(&server, "GET", own_route, &[credential], "").await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{}", credential.1);
    }

    // Each is the person it was given to: the provider's, the device it
    // approved, and a configured token, even one that starts as an app's
    // secret does.
    for (credential, name, via) in [
        (("cookie", browser.as_str()), "alex", "session"),
        (("authorization", device.as_str()), "alex/program-", "token"),
        (("authorization", kiosk.as_str()), "kiosk", "token"),
    ] {
        let me = call(&server, "GET", "/api/v1/whoami", &[credential], "").await;
        assert_eq!(me.status, StatusCode::OK, "{name}: {}", me.body);
        let said = me.json()["name"].as_str().unwrap().to_string();
        // A device approved acts as a program of its approver's (ADR 22).
        assert!(
            said == name || (name.ends_with('/') || name.ends_with('-')) && said.starts_with(name),
            "{}",
            me.body
        );
        assert_eq!(me.json()["via"], via, "{}", me.body);
    }
}

#[tokio::test]
async fn the_groups_of_the_provider_decide_who_manages_apps() {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::new());
    let (server, _, _) = with_apps(&store, &fake).await;
    let manifest = include_str!("../../paapeos-core/src/apps/manifest/fixtures/link.toml");
    for (groups, expected) in [
        (json!(["family"]), StatusCode::FORBIDDEN),
        (json!(["lab-admins"]), StatusCode::CONFLICT),
    ] {
        let browser = sign_in(&server, &fake, groups.clone()).await;
        let page = call(&server, "GET", "/sessions", &[("cookie", &browser)], "").await;
        let start = page.body.find("name=\"csrf\" value=\"").unwrap() + 19;
        let csrf = page.body[start..start + 64].to_string();
        let listed = call(
            &server,
            "GET",
            "/api/v1/apps/installed",
            &[("cookie", &browser)],
            "",
        )
        .await;
        assert_eq!(
            listed.status,
            StatusCode::OK,
            "{groups}: anyone signed in reads"
        );
        // The owner installed it already: an operator is told so (409),
        // a viewer is refused before that (403).
        let again = call(
            &server,
            "POST",
            "/api/v1/apps/installed",
            &[
                ("cookie", &browser),
                ("x-csrf-token", &csrf),
                ("content-type", "application/json"),
            ],
            &json!({ "manifest": manifest }).to_string(),
        )
        .await;
        assert_eq!(again.status, expected, "{groups}: {}", again.body);
        assert!(!again.body.contains("CSRF"), "{groups}: {}", again.body);
    }
}
