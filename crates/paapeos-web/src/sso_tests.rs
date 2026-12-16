//! Single sign-on end to end (ADR 17), against a fake identity provider
//! that signs real tokens: the button, the redirect, the callback and the
//! session it opens, the attempts to send the browser elsewhere or to replay
//! an answer, approving a device from a session opened this way, and the
//! provider ending sessions.

use super::*;
use axum::body::Body;
use axum::http::Request;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ed25519_dalek::Signer as _;
use paapeos_app::sso::{Sso, BACKCHANNEL_EVENT};
use paapeos_app::Providers;
use paapeos_core::async_trait;
use paapeos_core::identity::{
    Claims, CodeExchange, IdentityProvider, Jwk, JwkSet, ProviderMetadata, TokenResponse,
};
use paapeos_core::ports::{AuditLog, ProviderError, ProviderResult};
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
}

impl Fake {
    fn new() -> Fake {
        Fake {
            key: ed25519_dalek::SigningKey::from_bytes(&[3; 32]),
            tokens: Mutex::new(HashMap::new()),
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

    fn id_token(&self, nonce: &str, groups: Value, name: &str) -> String {
        let now = time::now_unix();
        self.sign(
            &json!({"alg": "EdDSA", "kid": "k1"}),
            &json!({
                "iss": ISSUER, "aud": "paapeos", "sub": SUBJECT, "sid": "idp-session-1",
                "exp": now + 300, "iat": now, "nonce": nonce,
                "preferred_username": name, "groups": groups,
            }),
        )
    }
}

#[async_trait]
impl IdentityProvider for Fake {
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
    let raw = OIDC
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
        auth = auth.with_sso(Sso::new(config, fake.clone(), store.clone()));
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
    let pressed = call(
        server,
        "POST",
        "/login/sso",
        &[FORM, ("user-agent", PHONE)],
        &format!("next={}&remember=on", encode(next)),
    )
    .await;
    assert_eq!(pressed.status, StatusCode::SEE_OTHER, "{}", pressed.body);
    let cookie = pressed
        .set_cookie(controllers::sso::SSO_COOKIE)
        .expect("a state cookie");
    assert!(
        cookie.contains("SameSite=Lax") && cookie.contains("HttpOnly") && cookie.contains("Secure")
    );
    assert!(cookie.contains("Path=/login/sso"));
    (pressed.header("location").to_string(), pair(&cookie))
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
async fn the_sign_in_page_offers_the_provider_and_allows_its_origin_for_the_form() {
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
    assert!(page.body.contains("name=\"token\""), "tokens keep working");
    let policy = page.header("content-security-policy");
    assert!(
        policy.contains("form-action 'self' https://id.example.com"),
        "{policy}"
    );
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
        "0;url=/infra",
        "a same-site navigation"
    );
    assert!(back.body.contains("href=\"/infra\""));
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
        assert_eq!(back.header("refresh"), "0;url=/", "{next}");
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
    let back = come_back(&server, &fake, &url, "paapeos_sso=another", token).await;
    assert_eq!(back.status, StatusCode::BAD_REQUEST, "{}", back.body);
    assert!(back.set_cookie(auth::SESSION_COOKIE).is_none());
    assert!(back.body.contains("started in another browser"));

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
    // The replay found no sign-in to belong to: nothing to record it
    // against, so it is only refused.
    assert_eq!(audited.len(), 3, "{audited:?}");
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
    assert!(back.body.contains("no group allowed here"));
    assert!(back.set_cookie(auth::SESSION_COOKIE).is_none());

    let (url, state) = start(&server, "/").await;
    let token = fake.id_token(&param(&url, "nonce"), json!(["lab-admins"]), "owner");
    let back = come_back(&server, &fake, &url, &state, token).await;
    assert_eq!(back.status, StatusCode::FORBIDDEN);
    assert!(back.set_cookie(auth::SESSION_COOKIE).is_none());
}

/// Asks for a device code as `paapeos login` does, approves it as an
/// operator from the session `browser` (signed in with the provider just
/// now) and collects the device's credential.
async fn approve_device(server: &Router, browser: &str) -> Answer {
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
    // Just signed in at the provider: operator may be granted without a
    // token to type.
    let approved = call(
        server,
        "POST",
        "/device",
        &[("cookie", browser), FORM],
        &format!("code={user_code}&role=operator&decision=approve&csrf={csrf}"),
    )
    .await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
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
    assert_eq!(collected.json()["name"], "alex");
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
    assert_eq!(me.json()["name"], "alex");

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
    let server = server(&store, &fake, true);
    let browser = sign_in(&server, &fake, json!(["family"])).await;
    let page = call(&server, "GET", "/sessions", &[("cookie", &browser)], "").await;
    let start = page.body.find("name=\"csrf\" value=\"").unwrap() + 19;
    let csrf = page.body[start..start + 64].to_string();
    let out = call(
        &server,
        "POST",
        "/logout",
        &[("cookie", &browser), FORM],
        &format!("csrf={csrf}"),
    )
    .await;
    assert_eq!(out.status, StatusCode::OK, "{}", out.body);
    assert!(out
        .set_cookie(auth::SESSION_COOKIE)
        .unwrap()
        .contains("Max-Age=0"));
    assert!(out.body.contains(
        "href=\"https://id.example.com/logout?client_id=paapeos&amp;post_logout_redirect_uri=https%3A%2F%2Fpaapeos.example.com%2Flogin\""
    ), "{}", out.body);
    assert_ne!(whoami(&server, &browser).await["signed_in"], true);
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
