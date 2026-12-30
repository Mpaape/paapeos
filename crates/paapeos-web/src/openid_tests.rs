//! Applications that sign people in with paapeOS (OpenID Connect, ADR 85).
//! The application is a client of the crate `openidconnect`, which checks
//! what any other does; the test is the browser between the two.

use super::connecting_tests::drawn;
use super::password_tests::{give, page, types, GOOD, KEY, NEAR};
use super::second_factor_tests::{address_in, send, step, turns_on, Phone};
use super::*;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use openidconnect::core::{
    CoreAuthenticationFlow, CoreClient, CoreIdTokenClaims, CoreProviderMetadata, CoreUserInfoClaims,
};
use openidconnect::{
    http, AccessToken, AuthorizationCode, ClientId, ClientSecret, CsrfToken, EndpointMaybeSet,
    EndpointNotSet, EndpointSet, IssuerUrl, Nonce, OAuth2TokenResponse, PkceCodeChallenge,
    PkceCodeVerifier, RedirectUrl, Scope, TokenResponse,
};
use paapeos_app::openid::OpenId;
use paapeos_core::model::AuditEvent;
use paapeos_core::ports::StateStore;
use std::collections::BTreeMap;

const BASE: &str = "https://paapeos.home.example.org";
const MODELS: &str = "https://models.home.example.org/auth/oidc/paapeos/callback";
const CODE: &str = "https://code.home.example.org/user/oauth2/paapeos/callback";

/// Members open the models; the code is open to who may read the system.
const FILE: &str = r#"
    [[apps]]
    name = "Models"
    url = "https://models.home.example.org"

    [[apps]]
    name = "Code"
    url = "https://code.home.example.org"

    [access.links.models]
    household = "open"

    [openid_provider.clients.models]
    name = "Models"
    secret_file = "/run/secrets/models"
    redirect_uris = ["https://models.home.example.org/auth/oidc/paapeos/callback"]
    sign_out_uris = ["https://models.home.example.org/"]
    link = "models"

    [openid_provider.clients.code]
    secret_file = "/run/secrets/code"
    redirect_uris = ["https://code.home.example.org/user/oauth2/paapeos/callback"]
    link = "code"
"#;
const PEOPLE: &str =
    "[people.ana]\nrole = \"member\"\ndisplay = \"Ana Souza\"\naccounts = [\"ana@example.org\"]\n\
                      [people.bo]\nrole = \"operator\"\n";

fn secret(id: &str) -> String {
    format!("{id}-0123456789abcdef0123456789abcdef")
}

/// A server with those applications, whose state outlives it.
struct Lab {
    store: Arc<MemoryStore>,
    auth: Auth,
}

impl Lab {
    fn new(file: &str) -> Lab {
        Lab::on(&Arc::default(), file)
    }

    fn on(store: &Arc<MemoryStore>, file: &str) -> Lab {
        let store = store.clone();
        let raw = both_tokens();
        let settings: auth::AuthSettings = toml::from_str(&raw).unwrap();
        let clients = Config::from_toml(file).unwrap().openid_provider.unwrap();
        let secrets: BTreeMap<_, _> = clients
            .clients
            .keys()
            .map(|id| (id.clone(), secret(id)))
            .collect();
        let openid = OpenId::new(BASE, clients, &secrets, store.clone(), store.clone());
        let auth = Auth::from_settings(&settings)
            .unwrap()
            .with_sessions(store.clone(), store.clone(), true)
            .with_passwords(store.clone(), store.clone())
            .with_openid(openid.unwrap())
            .with_command(auth::ServerCommand {
                key: Some(KEY.to_string()),
                own_address: None,
                lines: Vec::new(),
            });
        let mut table: toml::Table = toml::from_str(PEOPLE).unwrap();
        table.insert(
            "auth".into(),
            toml::Value::Table(toml::from_str(&raw).unwrap()),
        );
        auth.set_roster(paapeos_core::roster::Roster::from_table(&table).unwrap());
        Lab { store, auth }
    }

    fn router(&self, file: &str) -> Router {
        let config = Config::from_toml(file).unwrap();
        let service = Service::new(
            Providers::default(),
            config.apps.clone(),
            Duration::from_millis(200),
        )
        .with_access(config.access.clone())
        .with_audit(self.store.clone());
        router(AppState {
            service: Arc::new(service),
            adapters: Vec::new(),
            config,
            server: ServerSettings {
                public_url: Some(BASE.into()),
                ..ServerSettings::default()
            },
            auth: self.auth.clone(),
            i18n: I18n::load().unwrap(),
            sections: paapeos_core::sections::SectionCatalog::default(),
            version: "test",
        })
    }

    async fn audited(&self, action: &str) -> Vec<AuditEvent> {
        let mut events = self.store.recent(100).await.unwrap();
        events.retain(|event| event.action == action);
        events
    }
}

/// A user signed in with the password alone, and the server.
async fn signed_in(server: &Router, name: &str) -> String {
    let given = give(server, name, GOOD).await;
    assert_eq!(given.status, StatusCode::NO_CONTENT, "{}", given.body);
    let entered = types(server, NEAR, name, GOOD).await;
    let (cookie, _) = entered.cookie(auth::SESSION_COOKIE).expect("signed in");
    cookie
}

type Client = CoreClient<
    EndpointSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointMaybeSet,
    EndpointMaybeSet,
>;

/// An application: a client of the protocol that knows the server's address,
/// its own id and its secret, and nothing else.
struct App {
    server: Router,
    client: Client,
}

/// What an application keeps while its person is away.
struct Away {
    url: String,
    state: CsrfToken,
    nonce: Nonce,
    verifier: PkceCodeVerifier,
}

/// Who signed in, as the application was told.
struct Told {
    claims: CoreIdTokenClaims,
    raw: Value,
    access: AccessToken,
}

/// The wire between an application and the server.
async fn carried(
    server: &Router,
    request: openidconnect::HttpRequest,
) -> Result<openidconnect::HttpResponse, std::convert::Infallible> {
    let (parts, body) = request.into_parts();
    let uri = parts.uri.to_string();
    let path = uri.strip_prefix(BASE).expect("only the server is asked");
    let headers: Vec<(&str, &str)> = parts
        .headers
        .iter()
        .map(|(name, value)| (name.as_str(), value.to_str().unwrap()))
        .chain([HTTPS])
        .collect();
    let body = String::from_utf8(body).unwrap();
    let method = parts.method.as_str();
    let answer = call_from(server, "192.0.2.30:9000", method, path, &headers, &body).await;
    assert_eq!(answer.headers["cache-control"], "no-store");
    let mut response = http::Response::new(answer.body.into_bytes());
    *response.status_mut() = answer.status;
    *response.headers_mut() = answer.headers;
    Ok(response)
}

impl App {
    async fn new(server: &Router, id: &str, redirect: &str) -> App {
        let issuer = IssuerUrl::new(BASE.to_string()).unwrap();
        let http = |request| carried(server, request);
        let metadata = CoreProviderMetadata::discover_async(issuer, &http)
            .await
            .expect("discovery");
        let client = CoreClient::from_provider_metadata(
            metadata,
            ClientId::new(id.to_string()),
            Some(ClientSecret::new(secret(id))),
        )
        .set_redirect_uri(RedirectUrl::new(redirect.to_string()).unwrap());
        App {
            server: server.clone(),
            client,
        }
    }

    /// Sends its person to sign in, with `more` in the request.
    fn sends(&self, more: &[(&str, &str)]) -> Away {
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let mut request = self
            .client
            .authorize_url(
                CoreAuthenticationFlow::AuthorizationCode,
                CsrfToken::new_random,
                Nonce::new_random,
            )
            .add_scope(Scope::new("email".into()))
            .add_scope(Scope::new("profile".into()))
            .add_scope(Scope::new("groups".into()))
            .set_pkce_challenge(challenge);
        for (name, value) in more {
            request = request.add_extra_param(name.to_string(), value.to_string());
        }
        let (url, state, nonce) = request.url();
        Away {
            url: url.to_string(),
            state,
            nonce,
            verifier,
        }
    }

    /// Its person is back at `url`: the code, checked as a client does.
    async fn takes(&self, away: Away, url: &str) -> Result<Told, String> {
        let back = queried(url);
        assert_eq!(back["state"], *away.state.secret());
        assert_eq!(back["iss"], BASE);
        let http = |request| carried(&self.server, request);
        let answer = self
            .client
            .exchange_code(AuthorizationCode::new(back["code"].clone()))
            .unwrap()
            .set_pkce_verifier(away.verifier)
            .request_async(&http)
            .await
            .map_err(|error| format!("{error:?}"))?;
        let id = answer.id_token().expect("an ID token");
        let claims = id
            .claims(&self.client.id_token_verifier(), &away.nonce)
            .map_err(|error| error.to_string())?
            .clone();
        let raw = serde_json::to_value(id).unwrap();
        Ok(Told {
            claims,
            raw,
            access: answer.access_token().clone(),
        })
    }

    async fn reads(&self, access: &AccessToken) -> Result<CoreUserInfoClaims, String> {
        let http = |request| carried(&self.server, request);
        let asked = self.client.user_info(access.clone(), None).unwrap();
        asked
            .request_async(&http)
            .await
            .map_err(|error| format!("{error:?}"))
    }

    /// The whole way in for whoever holds `cookie`, with nothing to type.
    async fn enters(&self, cookie: &str) -> Told {
        let away = self.sends(&[]);
        let ready = arrives(&self.server, &away.url, cookie).await;
        self.takes(away, &ready).await.unwrap()
    }
}

fn queried(url: &str) -> BTreeMap<String, String> {
    let uri: axum::http::Uri = url.parse().unwrap();
    axum::extract::Query::try_from_uri(&uri).unwrap().0
}

fn moves_on(answer: &Answer) -> String {
    let refresh = answer.headers.get("refresh");
    let refresh = refresh.and_then(|to| to.to_str().ok()?.strip_prefix("0;url="));
    let to = refresh.unwrap_or_else(|| panic!("{}: {}", answer.status, answer.body));
    to.to_string()
}

/// A browser opens `url` of the server from another site: the page that
/// comes back to itself, and what is there then for whoever holds `cookie`.
async fn opens(server: &Router, url: &str, cookie: &str) -> Answer {
    let path = url.strip_prefix(BASE).unwrap();
    let first = call_from(server, NEAR, "GET", path, &[HTTPS], "").await;
    let again = moves_on(&first);
    assert!(
        again.starts_with("/openid/") && again.ends_with("&again=1"),
        "{again}"
    );
    page(server, &again, cookie).await
}

/// As [`opens`], when the browser goes straight back to the application.
async fn arrives(server: &Router, url: &str, cookie: &str) -> String {
    let ready = opens(server, url, cookie).await;
    assert_eq!(ready.status, StatusCode::OK, "{}", ready.body);
    assert_eq!(ready.headers["cache-control"], "no-store");
    moves_on(&ready)
}

/// Types a code of `phone` on the page of the code at `path`.
async fn types_a_code(
    lab: &Lab,
    server: &Router,
    cookie: &str,
    path: &str,
    phone: &Phone,
) -> Answer {
    let csrf = csrf_in(&page(server, path, cookie).await.body);
    let code = phone.shows(&lab.store).await;
    send(server, cookie, path, &format!("csrf={csrf}&code={code}")).await
}

/// Ana, with a second factor since long ago, whose session typed no code yet.
async fn ana(lab: &Lab, server: &Router) -> (String, Phone) {
    let cookie = signed_in(server, "ana").await;
    let phone = turns_on(server, &cookie, GOOD).await;
    let key = "second-factor/ana";
    let kept = lab.store.get(key).await.unwrap().unwrap();
    let mut kept: Value = serde_json::from_slice(&kept).unwrap();
    assert!(kept["set_at"].is_u64());
    kept["set_at"] = 1.into();
    lab.store.put(key, kept.to_string().into()).await.unwrap();
    // The code that turned it on counts for the applications (ADR 90).
    let openid = lab.auth.openid.clone().unwrap();
    openid.forget(session_of(&cookie));
    (cookie, phone)
}

fn session_of(cookie: &str) -> &str {
    let value = cookie.split_once('=').unwrap().1;
    value.split_once('.').unwrap().0
}

#[tokio::test]
async fn somebody_signs_in_once_and_the_application_knows_who_they_are() {
    let lab = Lab::new(FILE);
    let server = lab.router(FILE);
    let (_, phone) = ana(&lab, &server).await;
    let models = App::new(&server, "models", MODELS).await;

    // Nobody is signed in: the page says where it goes on to.
    let away = models.sends(&[]);
    let sent = opens(&server, &away.url, "").await;
    let login = sent.location().to_string();
    assert!(
        login.starts_with("/login?next=/openid/authorize"),
        "{login}"
    );
    let form = page(&server, &login, "").await.body;
    assert!(form.contains("Continue to Models"), "{form}");
    assert!(form.contains("models.home.example.org"), "{form}");
    let next = queried(&login)["next"].clone();
    let fields = format!(
        "name=ana&password={}&next={}",
        percent_encode(GOOD),
        percent_encode(&next)
    );
    let asks = send(&server, "", "/login", &fields).await;
    let (waits, _) = asks.cookie(auth::CODE_COOKIE).expect("a code is asked");
    let code = format!("code={}", phone.shows(&lab.store).await);
    let entered = send(&server, &waits, "/login/code", &code).await;
    let (cookie, _) = entered.cookie(auth::SESSION_COOKIE).expect("signed in");
    // The code of the sign-in is the one the application wants.
    let on = page(&server, entered.location(), &cookie).await;
    let on = match on.location() {
        "" => on,
        there => page(&server, there, &cookie).await,
    };
    let url = moves_on(&on);
    assert!(url.starts_with(&format!("{MODELS}?code=")), "{url}");
    let told = models.takes(away, &url).await.unwrap();
    assert_eq!(told.claims.subject().as_str(), "ana");
    assert_eq!(told.claims.email().unwrap().as_str(), "ana@example.org");
    assert_eq!(told.claims.email_verified(), Some(true));
    assert_eq!(told.claims.auth_method_refs().unwrap()[0].as_str(), "otp");
    assert!(told.raw.is_string());
    let who = models.reads(&told.access).await.unwrap();
    assert_eq!(who.subject().as_str(), "ana");
    assert_eq!(who.preferred_username().unwrap().as_str(), "ana");

    // The next time nothing is typed.
    let again = models.enters(&cookie).await;
    assert_eq!(again.claims.subject().as_str(), "ana");
    let entries = lab.audited("openid.enter").await;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].actor, "ana");
    assert_eq!(entries[0].target, "Models (models) from 10.0.0.7");
}

#[tokio::test]
async fn a_code_of_the_app_is_asked_and_again_after_its_time() {
    let lab = Lab::new(FILE);
    let server = lab.router(FILE);
    let (cookie, phone) = ana(&lab, &server).await;
    let models = App::new(&server, "models", MODELS).await;
    let away = models.sends(&[]);
    let asked = opens(&server, &away.url, &cookie).await;
    let path = asked.location().to_string();
    assert!(path.starts_with("/openid/confirm?"), "{path}");
    let shown = page(&server, &path, &cookie).await.body;
    for part in [
        "Models asks for a code from the authenticator app.",
        "inputmode=\"numeric\"",
        "with=recovery",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    // A wrong one, one from another site, and one with no form behind it.
    let csrf = csrf_in(&shown);
    let wrong = send(
        &server,
        &cookie,
        &path,
        &format!("csrf={csrf}&code=BCDFGHJK"),
    )
    .await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert!(wrong.body.contains("Wrong code."), "{}", wrong.body);
    let code = phone.shows(&lab.store).await;
    let good = format!("csrf={csrf}&code={code}");
    let headers = [
        ("cookie", cookie.as_str()),
        FORM,
        ("sec-fetch-site", "cross-site"),
    ];
    let other = call_from(&server, NEAR, "POST", &path, &headers, &good).await;
    assert_eq!(other.status, StatusCode::FORBIDDEN);
    let bare = send(&server, &cookie, &path, &format!("code={code}")).await;
    assert_eq!(bare.status, StatusCode::FORBIDDEN);
    let still = opens(&server, &away.url, &cookie).await;
    assert!(still.location().starts_with("/openid/confirm?"));

    let right = types_a_code(&lab, &server, &cookie, &path, &phone).await;
    assert!(
        right.location().starts_with("/openid/authorize?"),
        "{}",
        right.body
    );
    let url = moves_on(&page(&server, right.location(), &cookie).await);
    models.takes(away, &url).await.unwrap();
    models.enters(&cookie).await;

    // Twelve hours later, and after a restart.
    let openid = lab.auth.openid.clone().unwrap();
    let now = time::now_unix();
    openid.proved(session_of(&cookie), now - 12 * 3600 - 1);
    let late = opens(&server, &models.sends(&[]).url, &cookie).await;
    assert!(late.location().starts_with("/openid/confirm?"));
    // One that a clock which was wrong put in the future.
    openid.proved(session_of(&cookie), now + 24 * 3600);
    let ahead = opens(&server, &models.sends(&[]).url, &cookie).await;
    assert!(ahead.location().starts_with("/openid/confirm?"));
    openid.proved(session_of(&cookie), now);
    let after = Lab::on(&lab.store, FILE).router(FILE);
    let restarted = opens(&after, &models.sends(&[]).url, &cookie).await;
    assert!(restarted.location().starts_with("/openid/confirm?"));

    // A recovery code is one too, once.
    let recovery = format!("{path}&with=recovery");
    let csrf = csrf_in(&page(&after, &recovery, &cookie).await.body);
    let typed = format!("csrf={csrf}&with=recovery&code={}", phone.recovery[0]);
    let used = send(&after, &cookie, &path, &typed).await;
    assert!(used.location().starts_with("/openid/authorize?"));
    let spent = send(&after, &cookie, &path, &typed).await;
    assert_eq!(spent.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_application_may_ask_again_and_never_goes_round() {
    let lab = Lab::new(FILE);
    let server = lab.router(FILE);
    let (cookie, phone) = ana(&lab, &server).await;
    let openid = lab.auth.openid.clone().unwrap();
    openid.proved(session_of(&cookie), time::now_unix());
    let models = App::new(&server, "models", MODELS).await;
    let away = models.sends(&[("prompt", "login")]);
    // One typed a moment ago is not enough.
    let asked = opens(&server, &away.url, &cookie).await;
    let path = asked.location().to_string();
    assert!(path.starts_with("/openid/confirm?"), "{path}");
    assert!(
        path.contains("max_age=0") && !path.contains("prompt="),
        "{path}"
    );
    let right = types_a_code(&lab, &server, &cookie, &path, &phone).await;
    let url = moves_on(&page(&server, right.location(), &cookie).await);
    let told = models.takes(away, &url).await.unwrap();
    assert!(told.claims.auth_time().is_some());
    // An application that says how old it may be.
    openid.proved(session_of(&cookie), time::now_unix() - 300);
    let old = opens(&server, &models.sends(&[("max_age", "120")]).url, &cookie).await;
    assert!(old.location().starts_with("/openid/confirm?"));
}

#[tokio::test]
async fn without_a_second_factor_it_says_how_to_have_one() {
    let lab = Lab::new(FILE);
    let server = lab.router(FILE);
    let cookie = signed_in(&server, "ana").await;
    let models = App::new(&server, "models", MODELS).await;
    let refused = opens(&server, &models.sends(&[]).url, &cookie).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    // What it is for, and the step that turns it on, which comes back here.
    for part in [
        "Models opens only with a code from an authenticator app",
        "action=\"/second-factor\"",
        "name=\"next\" value=\"/openid/authorize?",
        "value=\"begin\"",
    ] {
        assert!(refused.body.contains(part), "{part}: {}", refused.body);
    }

    // An application that asks for none lets them in, and may want them to
    // sign in again after a while.
    let file = FILE.replace(
        "    name = \"Models\"\n    secret_file",
        "    name = \"Models\"\n    second_factor = false\n    secret_file",
    );
    assert_ne!(file, FILE);
    let lab = Lab::on(&lab.store, &file);
    let server = lab.router(&file);
    let models = App::new(&server, "models", MODELS).await;
    let told = models.enters(&cookie).await;
    assert!(told.claims.auth_method_refs().is_none());
    let away = models.sends(&[("prompt", "login")]);
    let again = opens(&server, &away.url, &cookie).await;
    let to = again.location();
    assert!(
        to.starts_with("/login?why=prove&next=/openid/authorize"),
        "{to}"
    );
    // Whoever signed in just now goes on.
    let next = queried(to)["next"].clone();
    let on = page(&server, &next, &cookie).await;
    models.takes(away, &moves_on(&on)).await.unwrap();
}

/// It began in the application, and ends in it: the code that turns the second
/// factor on is the one it asked for.
#[tokio::test]
async fn turning_it_on_ends_in_the_application_that_asked() {
    let lab = Lab::new(FILE);
    let server = lab.router(FILE);
    let cookie = signed_in(&server, "ana").await;
    let models = App::new(&server, "models", MODELS).await;
    let away = models.sends(&[]);
    let refused = opens(&server, &away.url, &cookie).await.body;
    let next = refused.split("name=\"next\" value=\"").nth(1).unwrap();
    let next = next.split('"').next().unwrap().replace("&amp;", "&");
    let sent = |step: &str| format!("{step}&next={}", percent_encode(&next));
    let yes = step(&server, &cookie, &sent("step=begin")).await;
    let key = page(&server, yes.location(), &cookie).await.body;
    let app = totp_rs::Totp::from_url(address_in(&key)).unwrap();
    let code = app.generate(time::now_unix());
    let wrong = step(&server, &cookie, &sent("step=on&code=000")).await;
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);
    let on = step(&server, &cookie, &sent(&format!("step=on&code={code}"))).await;
    assert!(on.body.contains("Continue to Models"), "{}", on.body);
    let back = on.body.split(" data-ends").next().unwrap();
    let back = back.rsplit("href=\"").next().unwrap().trim_end_matches('"');
    let back = back.replace("&amp;", "&");
    assert!(back.starts_with("/openid/authorize?"), "{back}");
    let ends = page(&server, &back, &cookie).await;
    for part in ["Two-step verification is on", "Signed in as Ana Souza"] {
        assert!(ends.body.contains(part), "{part}: {}", ends.body);
    }
    let told = models.takes(away, &moves_on(&ends)).await.unwrap();
    assert!(told.claims.auth_method_refs().is_some(), "with a code");
}

/// A request that names a return address which is not the application's is no
/// request of it: the path names no application, and its end is this server's
/// refusal, which sends the browser nowhere.
#[tokio::test]
async fn a_forged_request_of_an_application_leads_to_no_other_site() {
    let lab = Lab::new(FILE);
    let server = lab.router(FILE);
    let cookie = signed_in(&server, "ana").await;
    let forged = App::new(&server, "models", "https://example.org/callback").await;
    let away = forged.sends(&[]);
    let next = away.url.strip_prefix(BASE).unwrap();
    assert!(next.starts_with("/openid/authorize?"), "{next}");
    let next = percent_encode(next);
    let offered = format!("/second-factor?why=offer&next={next}");
    let offered = page(&server, &offered, &cookie).await.body;
    assert!(offered.contains("value=\"begin\""), "{offered}");
    assert!(!offered.contains("Models opens only"), "{offered}");
    let yes = step(&server, &cookie, &format!("step=begin&next={next}")).await;
    let key = page(&server, yes.location(), &cookie).await.body;
    let app = totp_rs::Totp::from_url(address_in(&key)).unwrap();
    let code = app.generate(time::now_unix());
    let on = format!("step=on&code={code}&next={next}");
    let on = step(&server, &cookie, &on).await;
    assert!(on.body.contains("class=\"kept\""), "{}", on.body);
    assert!(!on.body.contains("Continue to Models"), "{}", on.body);
    let back = on.body.split(" data-ends").next().unwrap();
    let back = back.rsplit("href=\"").next().unwrap().trim_end_matches('"');
    let back = back.replace("&amp;", "&");
    assert!(back.starts_with("/openid/authorize?"), "{back}");
    assert!(!back.contains("turned_on"), "{back}");
    let ends = page(&server, &back, &cookie).await;
    assert!(!ends.status.is_redirection(), "{}", ends.status);
    for (name, value) in &ends.headers {
        let value = value.to_str().unwrap_or_default();
        assert!(!value.contains("example.org/callback"), "{name}: {value}");
    }
}

#[tokio::test]
async fn an_application_that_wants_nothing_shown_is_answered_at_once() {
    let lab = Lab::new(FILE);
    let server = lab.router(FILE);
    let (cookie, _) = ana(&lab, &server).await;
    let models = App::new(&server, "models", MODELS).await;
    let silent = |app: &App| app.sends(&[("prompt", "none")]).url;
    for cookie in ["", cookie.as_str()] {
        let url = arrives(&server, &silent(&models), cookie).await;
        let back = queried(&url);
        assert_eq!(back["error"], "login_required", "{url}");
        assert!(url.starts_with(MODELS) && !back.contains_key("code"));
    }
    let openid = lab.auth.openid.clone().unwrap();
    openid.proved(session_of(&cookie), time::now_unix());
    let url = arrives(&server, &silent(&models), &cookie).await;
    assert!(queried(&url).contains_key("code"));
    let code = App::new(&server, "code", CODE).await;
    let url = arrives(&server, &silent(&code), &cookie).await;
    assert_eq!(queried(&url)["error"], "access_denied");
}

#[tokio::test]
async fn only_who_is_granted_it_enters_now_and_later() {
    let lab = Lab::new(FILE);
    let server = lab.router(FILE);
    let (cookie, _) = ana(&lab, &server).await;
    let openid = lab.auth.openid.clone().unwrap();
    openid.proved(session_of(&cookie), time::now_unix());
    let code = App::new(&server, "code", CODE).await;
    let denied = opens(&server, &code.sends(&[]).url, &cookie).await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert!(denied.body.contains("code is not available to Ana Souza."));
    let refused = lab.audited("openid.refused").await;
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].actor, "ana");

    // The rule is taken away: a code that waits and a token given are over.
    let models = App::new(&server, "models", MODELS).await;
    let told = models.enters(&cookie).await;
    let away = models.sends(&[]);
    let url = arrives(&server, &away.url, &cookie).await;
    let closed = lab.router(&FILE.replace("household = \"open\"", "household = \"none\""));
    let models = App::new(&closed, "models", MODELS).await;
    let error = models.takes(away, &url).await.err().unwrap();
    assert!(error.contains("invalid_grant"), "{error}");
    assert!(models.reads(&told.access).await.is_err());
}

#[tokio::test]
async fn signing_out_ends_what_an_application_was_given() {
    let lab = Lab::new(FILE);
    let server = lab.router(FILE);
    let (cookie, _) = ana(&lab, &server).await;
    let openid = lab.auth.openid.clone().unwrap();
    openid.proved(session_of(&cookie), time::now_unix());
    let models = App::new(&server, "models", MODELS).await;
    let told = models.enters(&cookie).await;
    let away = models.sends(&[]);
    let url = arrives(&server, &away.url, &cookie).await;

    // The application sends its person to sign out: they are asked.
    let home = "https://models.home.example.org/";
    let out = |to: &str| {
        format!(
            "{BASE}/openid/sign-out?client_id=models&state=s&post_logout_redirect_uri={}",
            percent_encode(to)
        )
    };
    let asked = opens(&server, &out(home), &cookie).await;
    assert!(
        asked.body.contains("Sign out of paapeOS?"),
        "{}",
        asked.body
    );
    assert!(models.reads(&told.access).await.is_ok(), "not yet");
    // An address that is not declared is not gone to.
    let elsewhere = opens(&server, &out("https://evil.example/"), &cookie).await;
    assert!(!elsewhere.body.contains("href=\"https://evil.example"));

    let path = out(home);
    let path = path.strip_prefix(BASE).unwrap();
    let forged = send(&server, &cookie, path, "csrf=x").await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    let csrf = csrf_in(&asked.body);
    let gone = send(&server, &cookie, path, &format!("csrf={csrf}")).await;
    assert_eq!(moves_on(&gone), format!("{home}?state=s"));
    assert!(
        gone.cookie(auth::SESSION_COOKIE).is_some(),
        "it is replaced"
    );
    let me = whoami(&server, ("cookie", &cookie)).await;
    assert_eq!(me.status, StatusCode::UNAUTHORIZED);
    assert!(models.reads(&told.access).await.is_err());
    let error = models.takes(away, &url).await.err().unwrap();
    assert!(error.contains("invalid_grant"), "{error}");
    // Nobody is signed in: straight on.
    assert_eq!(
        arrives(&server, &out(home), "").await,
        format!("{home}?state=s")
    );
}

/// The pages of signing in stand in nobody else's way: a token of the API is
/// none of an application's, and the other way round.
#[tokio::test]
async fn programs_with_tokens_go_on_as_before() {
    let lab = Lab::new(FILE);
    let server = lab.router(FILE);
    let (cookie, _) = ana(&lab, &server).await;
    let openid = lab.auth.openid.clone().unwrap();
    openid.proved(session_of(&cookie), time::now_unix());
    let models = App::new(&server, "models", MODELS).await;
    let told = models.enters(&cookie).await;

    let bearer = format!("Bearer {OPERATOR}");
    let me = whoami(&server, ("authorization", &bearer)).await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.body);
    let api = AccessToken::new(OPERATOR.to_string());
    assert!(models.reads(&api).await.is_err());
    let theirs = format!("Bearer {}", told.access.secret());
    let me = whoami(&server, ("authorization", &theirs)).await;
    assert_eq!(me.status, StatusCode::UNAUTHORIZED);
    // Whoever holds a credential is no browser.
    let url = models.sends(&[]).url;
    let path = url.strip_prefix(BASE).unwrap();
    let headers = [("authorization", bearer.as_str()), HTTPS];
    let program = call_from(&server, NEAR, "GET", path, &headers, "").await;
    assert_eq!(program.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn an_application_that_is_wrong_is_told_and_recorded() {
    let lab = Lab::new(FILE);
    let server = lab.router(FILE);
    let token = |headers: Vec<(&'static str, String)>, body: String| {
        let server = &server;
        async move {
            let mut all = vec![FORM];
            all.extend(headers.iter().map(|(name, value)| (*name, value.as_str())));
            call_from(server, NEAR, "POST", "/openid/token", &all, &body).await
        }
    };
    let https = || ("x-forwarded-proto", "https".to_string());
    let post = |id: &str, secret: &str, more: &str| {
        format!("grant_type=authorization_code&client_id={id}&client_secret={secret}&{more}")
    };
    let good = secret("models");
    let unknown = token(vec![https()], post("models", "wrong", "code=x")).await;
    assert_eq!(unknown.status, StatusCode::UNAUTHORIZED);
    assert_eq!(unknown.json()["error"], "invalid_client");
    assert!(unknown.headers.contains_key("www-authenticate"));
    let bad = token(vec![https()], post("models", &good, "code=x")).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad.json()["error"], "invalid_grant");
    let kind = format!("grant_type=password&client_id=models&client_secret={good}");
    let other = token(vec![https()], kind).await;
    assert_eq!(other.json()["error"], "unsupported_grant_type");
    let mixed = ("authorization", "Basic not-base64".to_string());
    let mixed = token(vec![https(), mixed], post("models", &good, "code=x")).await;
    assert_eq!(mixed.json()["error"], "invalid_client");
    // In clear nothing is read.
    let clear = ("x-forwarded-proto", "http".to_string());
    let clear = token(vec![clear], post("models", &good, "code=x")).await;
    assert_eq!(clear.status, StatusCode::BAD_REQUEST);
    assert!(clear.body.contains("https"), "{}", clear.body);
    let refused = lab.audited("openid.refused").await;
    assert_eq!(refused.len(), 4);
    let written = format!("{refused:?}");
    assert!(!written.contains(&good) && !written.contains("wrong\""));

    // Nobody is sent to an address that is not the application's, and what
    // else is wrong is told at the one that is.
    let models = App::new(&server, "models", MODELS).await;
    let url = models.sends(&[]).url;
    let evil = url.replace("models.home.example.org", "evil.example");
    let stays = page(&server, evil.strip_prefix(BASE).unwrap(), "").await;
    assert_eq!(stays.status, StatusCode::BAD_REQUEST);
    assert!(stays.headers.get("refresh").is_none());
    assert!(stays.body.contains("Unknown application"));
    let plain = url.replace("code_challenge_method=S256", "code_challenge_method=plain");
    let back = page(&server, plain.strip_prefix(BASE).unwrap(), "").await;
    assert_eq!(queried(&moves_on(&back))["error"], "invalid_request");

    // Asked with a form of the application's page.
    let (path, query) = url.strip_prefix(BASE).unwrap().split_once('?').unwrap();
    let headers = [FORM, HTTPS];
    let posted = call_from(&server, NEAR, "POST", path, &headers, query).await;
    let on = moves_on(&posted);
    assert!(
        on.starts_with("/openid/authorize?") && on.ends_with("&again=1"),
        "{on}"
    );
    let login = page(&server, &on, "").await;
    assert!(login.location().starts_with("/login?next="));
}

/// A remembered browser that signed out is opened again with one button
/// (ADR 86): nobody typed anything, so nothing from before counts.
#[tokio::test]
async fn a_browser_that_signed_out_and_came_back_types_a_code_again() {
    let lab = Lab::new(FILE);
    let server = lab.router(FILE);
    let (cookie, phone) = ana(&lab, &server).await;
    let openid = lab.auth.openid.clone().unwrap();
    openid.proved(session_of(&cookie), time::now_unix());
    let models = App::new(&server, "models", MODELS).await;
    let told = models.enters(&cookie).await;
    let away = models.sends(&[]);
    let url = arrives(&server, &away.url, &cookie).await;

    let csrf = csrf_in(&page(&server, "/sessions", &cookie).await.body);
    let out = send(&server, &cookie, "/logout", &format!("csrf={csrf}")).await;
    let (kept, _) = out.cookie(auth::SESSION_COOKIE).expect("it is kept");
    let known = page(&server, "/login", &kept).await.body;
    let button = drawn(&known, "/login/known", "", "");
    let back = send(&server, &kept, "/login/known", &button).await;
    let (cookie, _) = back.cookie(auth::SESSION_COOKIE).expect("it is open again");
    let me = whoami(&server, ("cookie", &cookie)).await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.body);

    let asked = opens(&server, &models.sends(&[]).url, &cookie).await;
    let path = asked.location().to_string();
    assert!(path.starts_with("/openid/confirm?"), "{path}");
    assert!(models.reads(&told.access).await.is_err());
    let error = models.takes(away, &url).await.err().unwrap();
    assert!(error.contains("invalid_grant"), "{error}");
    types_a_code(&lab, &server, &cookie, &path, &phone).await;
    models.enters(&cookie).await;
}

#[tokio::test]
async fn a_code_counts_for_the_second_factor_it_was_typed_with() {
    let lab = Lab::new(FILE);
    let server = lab.router(FILE);
    let (cookie, phone) = ana(&lab, &server).await;
    let openid = lab.auth.openid.clone().unwrap();
    openid.proved(session_of(&cookie), time::now_unix() - 30);
    let models = App::new(&server, "models", MODELS).await;
    models.enters(&cookie).await;

    // Turned off: whoever is in has none, and does not enter.
    let csrf = csrf_in(&page(&server, "/sessions", &cookie).await.body);
    let code = phone.shows(&lab.store).await;
    let off = format!(
        "csrf={csrf}&step=off&password={}&code={code}",
        percent_encode(GOOD)
    );
    let off = send(&server, &cookie, "/second-factor", &off).await;
    assert!(off.location().starts_with("/sessions"), "{}", off.body);
    let refused = opens(&server, &models.sends(&[]).url, &cookie).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert!(refused.body.contains("value=\"begin\""), "{}", refused.body);
    let silent = models.sends(&[("prompt", "none")]).url;
    let url = arrives(&server, &silent, &cookie).await;
    assert_eq!(queried(&url)["error"], "login_required");

    // Turned on with another telephone: the code that did it is one of it, and
    // the application asks for no second one.
    turns_on(&server, &cookie, GOOD).await;
    models.enters(&cookie).await;
    // A code of the one before is not.
    openid.proved(session_of(&cookie), time::now_unix() - 30);
    let asked = opens(&server, &models.sends(&[]).url, &cookie).await;
    assert!(asked.location().starts_with("/openid/confirm?"));
}

#[tokio::test]
async fn a_request_for_tokens_is_of_one_application_and_from_where_it_came() {
    let lab = Lab::new(FILE);
    let server = lab.router(FILE);
    let (cookie, _) = ana(&lab, &server).await;
    let openid = lab.auth.openid.clone().unwrap();
    openid.proved(session_of(&cookie), time::now_unix());
    let models = App::new(&server, "models", MODELS).await;
    let away = models.sends(&[]);
    let url = arrives(&server, &away.url, &cookie).await;

    // One in the header and another in the form; and the address that a
    // header of nobody's proxy says is not believed.
    let pair = STANDARD.encode(format!("models:{}", secret("models")));
    let basic = format!("Basic {pair}");
    let body = format!(
        "grant_type=authorization_code&client_id=code&code={}&redirect_uri={}&code_verifier={}",
        queried(&url)["code"],
        percent_encode(MODELS),
        away.verifier.secret()
    );
    let headers = [
        FORM,
        HTTPS,
        ("authorization", basic.as_str()),
        ("x-forwarded-for", "10.0.0.99"),
    ];
    let peer = "192.0.2.30:9000";
    let mixed = call_from(&server, peer, "POST", "/openid/token", &headers, &body).await;
    assert_eq!(mixed.status, StatusCode::UNAUTHORIZED, "{}", mixed.body);
    assert_eq!(mixed.json()["error"], "invalid_client");
    let refused = lab.audited("openid.refused").await;
    assert_eq!(refused.len(), 1);
    assert!(refused[0].target.ends_with("from 192.0.2.30"));
    // It was not looked at, so it is still good for whose it is.
    models.takes(away, &url).await.unwrap();
}
