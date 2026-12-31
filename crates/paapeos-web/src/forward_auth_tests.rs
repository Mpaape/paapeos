//! A reverse proxy that asks who may reach the applications behind it, and
//! a browser that comes through it (ADR 85): the test plays both. First
//! the table of answers row by row, then the way a sign-in goes over to an
//! application, with everything that must not work.

use super::*;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use paapeos_app::forward_auth::{challenge_of, Handover, TICKET_FOR};
use paapeos_app::kept_sessions::KeptSessions;
use paapeos_app::Providers;
use paapeos_core::exposure::reach::{Published, PublishedRoutes, Route, RouteKind};
use paapeos_core::model::AuditOutcome;
use paapeos_core::network::Source;
use paapeos_core::ports::AuditLog;
use paapeos_core::roster::Roster;
use paapeos_core::service::ServiceInfo;
use paapeos_store::MemoryStore;
use serde_json::Value;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::Duration;
use tower::ServiceExt;

const PROXY: &str = "192.0.2.10:4711";
const WAIT: Duration = Duration::from_millis(200);
const WIKI: &str = "wiki.home.example.org";
const NOTES: &str = "notes.home.example.org";
const BASE: &str = "https://paapeos.home.example.org";
const PASS: &str = "__Host-paapeos_pass";
const TRY: &str = "__Host-paapeos_try";

/// Everybody's token ends in the same way.
fn token(name: &str) -> String {
    format!("paapeos_{name}-token-0123456789abcdef")
}

const PEOPLE: [(&str, &str); 3] = [("ops", "operator"), ("eva", "viewer"), ("bo", "member")];

const FILE: &str = r#"
    [[apps]]
    name = "Wiki"
    url = "https://wiki.home.example.org"

    [[services]]
    id = "notes"
    adapter = "web"

    [forward_auth]
    pass_hours = 12

    [forward_auth.apps.wiki]
    host = "wiki.home.example.org"
    name = "Wiki"
    link = "wiki"
    skip = ["/api/"]
    identity_headers = true

    [forward_auth.apps.notes]
    host = "notes.home.example.org"
    service = "notes"
"#;

/// A server behind a proxy, whose state outlives a change of settings.
struct Lab {
    store: Arc<MemoryStore>,
    auth: Auth,
}

impl Lab {
    fn new() -> Lab {
        let mut raw = "mode = \"token\"\n".to_string();
        for (name, role) in PEOPLE {
            raw.push_str(&format!(
                "[[tokens]]\nname = \"{name}\"\nrole = \"{role}\"\nsha256 = \"{}\"\n",
                auth::hash_token(&token(name))
            ));
        }
        let store = Arc::new(MemoryStore::default());
        let settings: auth::AuthSettings = toml::from_str(&raw).unwrap();
        let auth = Auth::from_settings(&settings)
            .unwrap()
            .with_sessions(
                Arc::new(KeptSessions::new(store.clone())),
                store.clone(),
                true,
            )
            .with_passes(store.clone(), store.clone());
        Lab { store, auth }
    }

    fn router(&self) -> Router {
        self.router_of(FILE)
    }

    /// The same server, with `rules` of `[access]` too.
    fn ruled(&self, rules: &str) -> Router {
        self.router_of(&format!("{rules}\n{FILE}"))
    }

    fn router_of(&self, file: &str) -> Router {
        self.router_reading(file, Vec::new())
    }

    /// The same server, whose reverse proxy is read to publish `routes`,
    /// with `rules` of `[access]`.
    fn reading(&self, rules: &str, routes: Vec<Route>) -> Router {
        self.router_reading(&format!("{rules}\n{FILE}"), routes)
    }

    fn router_reading(&self, file: &str, routes: Vec<Route>) -> Router {
        self.router_in_time(file, routes, Duration::ZERO, WAIT)
    }

    /// The same, whose reverse proxy answers after `slow`, where a call may
    /// take `limit`, and a page a second.
    fn router_in_time(
        &self,
        file: &str,
        routes: Vec<Route>,
        slow: Duration,
        limit: Duration,
    ) -> Router {
        let config = Config::from_toml(file).unwrap();
        let mut providers = Providers::default();
        if !routes.is_empty() {
            let routes = Arc::new(Routes(routes, slow));
            providers.routes.push(Source::new("proxy", "Proxy", routes));
        }
        let lines = vec![("Traefik (file)".to_string(), TRAEFIK_LINES.to_string())];
        let registered = config.services.iter().map(|one| ServiceInfo {
            place: None,
            id: one.id.clone(),
            name: one.id.clone(),
            adapter: one.adapter.clone(),
            capabilities: Vec::new(),
            modules: Vec::new(),
            url: None,
            runs_on: None,
            health_url: None,
            url_is_page: true,
        });
        let mut service = Service::new(providers, config.apps.clone(), limit)
            .with_services(registered.collect())
            .with_access(config.access.clone())
            .with_audit(self.store.clone());
        if let Some(forward_auth) = &config.forward_auth {
            service = service.with_sign_in(forward_auth, Some(BASE), lines);
        }
        router(AppState {
            service: Arc::new(service),
            adapters: Vec::new(),
            config,
            server: ServerSettings {
                shell: slow > Duration::ZERO,
                deadline_seconds: 1,
                public_url: Some(BASE.into()),
                trusted_proxies: vec![
                    paapeos_core::exposure::Network::parse("192.0.2.0/28").unwrap()
                ],
                ..ServerSettings::default()
            },
            auth: self.auth.clone(),
            i18n: I18n::load().unwrap(),
            sections: SectionCatalog::default(),
            version: "test",
        })
    }

    async fn audited(&self, action: &str) -> Vec<paapeos_core::model::AuditEvent> {
        let mut events = AuditLog::recent(self.store.as_ref(), 1_000).await.unwrap();
        events.retain(|event| event.action == action);
        events
    }

    /// A pass to `host` made `age` seconds ago for the session of `browser`.
    async fn pass(&self, browser: &Browser, host: &str, age: u64) -> String {
        let made = time::now_unix() - age;
        let passes = self.auth.passes.as_ref().unwrap();
        let pass = passes.pass(&browser.session(), host, made).await.unwrap();
        format!("{PASS}={pass}")
    }
}

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

impl Answer {
    fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
    }

    fn location(&self) -> &str {
        self.header("location")
    }

    fn error(&self) -> String {
        let body: Value = serde_json::from_str(&self.body).unwrap_or_default();
        body["error"].as_str().unwrap_or_default().to_string()
    }

    /// The whole `Set-Cookie` of `name`.
    fn cookie(&self, name: &str) -> Option<&str> {
        self.headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .find(|value| value.starts_with(&format!("{name}=")))
    }

    /// Where the page moves on to by itself.
    fn moves_on(&self) -> &str {
        self.header("refresh")
            .strip_prefix("0;url=")
            .unwrap_or_else(|| panic!("{}: {}", self.status, self.body))
    }
}

async fn call(router: &Router, peer: &str, request: axum::http::request::Builder) -> Answer {
    send(router, peer, request, String::new()).await
}

async fn send(
    router: &Router,
    peer: &str,
    request: axum::http::request::Builder,
    body: String,
) -> Answer {
    let peer: SocketAddr = peer.parse().unwrap();
    let request = request
        .extension(ConnectInfo(peer))
        .body(Body::from(body))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let (status, headers) = (response.status(), response.headers().clone());
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    Answer {
        status,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    }
}

/// What the proxy says of a request of paapeOS's own that came over https.
const HTTPS: (&str, &str) = ("x-forwarded-proto", "https");

/// What the proxy asks about a page of `host` being opened, with `changed`
/// over it: a header without a value is left out.
fn question(host: &str, uri: &str, changed: &[(&str, &str)]) -> axum::http::request::Builder {
    let mut headers = vec![
        ("x-forwarded-method", "GET"),
        ("x-forwarded-proto", "https"),
        ("x-forwarded-host", host),
        ("x-forwarded-uri", uri),
        ("x-forwarded-for", "198.51.100.7"),
        ("accept", "text/html,application/xhtml+xml,*/*;q=0.8"),
        ("sec-fetch-mode", "navigate"),
        ("sec-fetch-dest", "document"),
        ("user-agent", "Mozilla/5.0 Firefox/133.0"),
    ];
    headers.retain(|(name, _)| !changed.iter().any(|(other, _)| other == name));
    headers.extend(changed.iter().filter(|(_, value)| !value.is_empty()));
    let mut request = Request::builder().uri("/forward-auth");
    for (name, value) in headers {
        request = request.header(name, value);
    }
    request
}

async fn ask(router: &Router, host: &str, uri: &str, changed: &[(&str, &str)]) -> Answer {
    let answer = call(router, PROXY, question(host, uri, changed)).await;
    assert_eq!(answer.header("cache-control"), "no-store");
    answer
}

/// What a script of a page asks with.
const SCRIPT: [(&str, &str); 3] = [
    ("sec-fetch-mode", "cors"),
    ("sec-fetch-dest", "empty"),
    ("accept", "*/*"),
];

/// A person's browser: its cookies by host.
#[derive(Default)]
struct Browser {
    jar: Mutex<Vec<(String, String, String)>>,
}

impl Browser {
    fn keep(&self, host: &str, answer: &Answer) {
        let mut jar = self.jar.lock().unwrap();
        for value in answer.headers.get_all(header::SET_COOKIE) {
            let value = value.to_str().unwrap();
            let (name, content) = value.split(';').next().unwrap().split_once('=').unwrap();
            jar.retain(|(at, known, _)| (at.as_str(), known.as_str()) != (host, name));
            if !value.contains("Max-Age=0") {
                jar.push((host.into(), name.into(), content.into()));
            }
        }
    }

    fn cookies(&self, host: &str) -> String {
        let jar = self.jar.lock().unwrap();
        let of_host = jar.iter().filter(|(at, ..)| at == host);
        let pairs: Vec<String> = of_host.map(|(_, k, v)| format!("{k}={v}")).collect();
        pairs.join("; ")
    }

    fn cookie(&self, host: &str, name: &str) -> Option<String> {
        let jar = self.jar.lock().unwrap();
        jar.iter()
            .find(|(at, known, _)| at == host && known == name)
            .map(|(.., value)| value.clone())
    }

    /// The id of its session at paapeOS.
    fn session(&self) -> String {
        let session = self.cookie("paapeos", SESSION_COOKIE).unwrap();
        session.split('.').next().unwrap().to_string()
    }

    /// Opens a page of paapeOS; `from_here` when the navigation began there,
    /// so that the session cookie comes along.
    async fn open(&self, router: &Router, path: &str, from_here: bool) -> Answer {
        let path = path.strip_prefix(BASE).unwrap_or(path);
        let mut request = Request::builder()
            .uri(path)
            .header(HTTPS.0, HTTPS.1)
            .header("accept", "text/html");
        let cookies = self.cookies("paapeos");
        if from_here && !cookies.is_empty() {
            request = request.header("cookie", cookies);
        }
        let answer = call(router, "198.51.100.7:5000", request).await;
        self.keep("paapeos", &answer);
        answer
    }

    async fn sign_in(&self, router: &Router, name: &str, next: &str) -> Answer {
        self.signs_in(router, name, next, "&remember=on").await
    }

    /// As [`Self::sign_in`], with the box of remembering as `remember` says.
    async fn signs_in(&self, router: &Router, name: &str, next: &str, remember: &str) -> Answer {
        let next = percent_encode(next);
        let body = format!("token={}&next={next}{remember}", token(name));
        let mut request = Request::builder()
            .method("POST")
            .uri("/login")
            .header(HTTPS.0, HTTPS.1)
            .header("content-type", "application/x-www-form-urlencoded");
        let cookies = self.cookies("paapeos");
        if !cookies.is_empty() {
            request = request.header("cookie", cookies);
        }
        let answer = send(router, "198.51.100.7:5000", request, body).await;
        self.keep("paapeos", &answer);
        answer
    }

    /// Opens a page of an application, through the proxy.
    async fn visit(&self, router: &Router, host: &str, uri: &str) -> Answer {
        self.fetch(router, host, uri, &[]).await
    }

    async fn fetch(
        &self,
        router: &Router,
        host: &str,
        uri: &str,
        changed: &[(&str, &str)],
    ) -> Answer {
        let cookies = self.cookies(host);
        let mut changed = changed.to_vec();
        if !cookies.is_empty() {
            changed.push(("cookie", &cookies));
        }
        let answer = ask(router, host, uri, &changed).await;
        self.keep(host, &answer);
        answer
    }

    /// From a page of `host` asked for, with somebody signed in, to the
    /// address the ticket is handed over at.
    async fn to_the_handover(&self, router: &Router, host: &str, uri: &str) -> String {
        let sent = self.visit(router, host, uri).await;
        assert_eq!(sent.status, StatusCode::FOUND, "{}", sent.body);
        let first = self.open(router, sent.location(), false).await;
        let again = first.moves_on().to_string();
        assert!(again.ends_with("&again=1"), "{again}");
        let ready = self.open(router, &again, true).await;
        let enter = ready.moves_on();
        let enter = enter.strip_prefix(&format!("https://{host}")).unwrap();
        assert!(enter.starts_with("/.paapeos/enter?ticket="), "{enter}");
        enter.to_string()
    }

    /// The whole way into `host` for somebody signed in.
    async fn enter(&self, router: &Router, host: &str, uri: &str) {
        let enter = self.to_the_handover(router, host, uri).await;
        let entered = self.visit(router, host, &enter).await;
        assert_eq!(entered.status, StatusCode::FOUND);
        assert_eq!(entered.location(), format!("https://{host}{uri}"));
        assert_eq!(self.visit(router, host, uri).await.status, StatusCode::OK);
    }
}

async fn signed_in(router: &Router, name: &str) -> Browser {
    let browser = Browser::default();
    let answer = browser.sign_in(router, name, "/").await;
    assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.body);
    browser
}

/// That a browser landed on the page about cookies, which leads on and
/// does not go round.
async fn is_told_of_cookies(browser: &Browser, router: &Router, answer: &Answer) {
    assert_eq!(answer.status, StatusCode::FOUND, "{}", answer.body);
    assert!(answer.cookie(PASS).is_none());
    let to = answer.location();
    assert!(
        to.starts_with(&format!("{BASE}/login/continue?to=")),
        "{to}"
    );
    assert!(to.ends_with("&problem=cookie"), "{to}");
    let page = browser.open(router, to, false).await;
    assert_eq!(page.status, StatusCode::BAD_REQUEST);
    assert!(page.body.contains("Cookies blocked"), "{}", page.body);
    assert_eq!(page.header("refresh"), "", "it goes nowhere by itself");
}

// ---- The table, row by row.

#[tokio::test]
async fn only_a_trusted_proxy_is_answered() {
    let lab = Lab::new();
    let router = lab.router();
    for stranger in ["198.51.100.7:1", "[2001:db8::7]:1"] {
        // Not even about what the application answers for by itself.
        for uri in ["/", "/api/x"] {
            let answer = call(&router, stranger, question(WIKI, uri, &[])).await;
            assert_eq!(answer.status, StatusCode::FORBIDDEN);
            assert_eq!(answer.error(), "not_a_proxy");
        }
    }
    // An IPv4 peer of a socket that takes both families.
    let mapped = call(
        &router,
        "[::ffff:192.0.2.10]:1",
        question(WIKI, "/api/x", &[]),
    )
    .await;
    assert_eq!(mapped.status, StatusCode::OK);
    // A peer that is not known at all.
    let request = question(WIKI, "/api/x", &[]).body(Body::empty()).unwrap();
    let unknown = router.clone().oneshot(request).await.unwrap();
    assert_eq!(unknown.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn an_unknown_host_gets_no_cookie_and_no_location() {
    let lab = Lab::new();
    let router = lab.router();
    let browser = signed_in(&router, "ops").await;
    let pass = lab.pass(&browser, WIKI, 0).await;
    for host in [
        "forgotten.home.example.org",
        "home.example.org",
        // The server's own host is no application.
        "paapeos.home.example.org",
        "",
    ] {
        for changed in [
            &[][..],
            &[("cookie", pass.as_str())],
            &[("x-forwarded-proto", "http")],
        ] {
            let answer = ask(&router, host, "/api/x", changed).await;
            assert_eq!(answer.status, StatusCode::FORBIDDEN, "{host}");
            assert_eq!(answer.error(), "unknown_host");
            assert_eq!(answer.location(), "");
            assert!(answer.headers.get(header::SET_COOKIE).is_none());
        }
    }
    // Named twice, it is not named.
    let twice = question(WIKI, "/api/x", &[]).header("x-forwarded-host", NOTES);
    assert_eq!(call(&router, PROXY, twice).await.error(), "unknown_host");
}

#[tokio::test]
async fn an_underscore_is_not_a_hyphen() {
    let lab = Lab::new();
    let router = lab.router();
    let other = [("x_forwarded_host", WIKI), ("X_Forwarded_Uri", "/api/x")];
    let answer = ask(&router, "", "/", &other).await;
    assert_eq!(answer.error(), "unknown_host");
    let answer = ask(&router, "forgotten.home.example.org", "/", &other).await;
    assert_eq!(answer.error(), "unknown_host");
    let answer = ask(&router, WIKI, "/", &other).await;
    assert_eq!(answer.status, StatusCode::FOUND, "the path is still /");
}

#[tokio::test]
async fn what_came_by_http_is_sent_to_https() {
    let lab = Lab::new();
    let router = lab.router();
    let http = ("x-forwarded-proto", "http");
    let answer = ask(&router, WIKI, "/api/x?y=1", &[http]).await;
    assert_eq!(answer.status, StatusCode::FOUND);
    assert_eq!(answer.location(), format!("https://{WIKI}/api/x?y=1"));
    assert!(answer.headers.get(header::SET_COOKIE).is_none());
    let away = ask(&router, WIKI, "//evil.example/", &[http]).await;
    assert_eq!(away.location(), format!("https://{WIKI}/"));
    for changed in [
        &[http, ("x-forwarded-method", "POST")][..],
        &[("x-forwarded-proto", "")],
    ] {
        let answer = ask(&router, WIKI, "/api/x", changed).await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
        assert_eq!(answer.location(), "");
    }
}

#[tokio::test]
async fn the_reserved_paths_are_answered_here_whoever_asks() {
    let lab = Lab::new();
    let router = lab.router();
    let browser = signed_in(&router, "ops").await;
    let pass = lab.pass(&browser, WIKI, 0).await;
    for uri in [
        "/.paapeos/",
        "/.paapeos/x",
        "/.paapeos",
        "/.paapeos%2Fenter",
    ] {
        let answer = ask(&router, WIKI, uri, &[("cookie", &pass)]).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{uri}");
    }
    let sent = [("cookie", pass.as_str()), ("x-forwarded-method", "POST")];
    let answer = ask(&router, WIKI, "/.paapeos/enter", &sent).await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn what_the_application_answers_for_passes_without_a_name() {
    let lab = Lab::new();
    let router = lab.router();
    let browser = signed_in(&router, "ops").await;
    let pass = lab.pass(&browser, WIKI, 0).await;
    for cookie in ["", pass.as_str()] {
        let answer = ask(&router, WIKI, "/api/x", &[("cookie", cookie)]).await;
        assert_eq!(answer.status, StatusCode::OK);
        assert!(answer
            .headers
            .keys()
            .all(|name| !name.as_str().starts_with("remote-")));
    }
    for uri in ["/api/../admin", "/api/%2e%2e/admin", "/api//x", "/api%2fx"] {
        let answer = ask(&router, WIKI, uri, &[]).await;
        assert_eq!(answer.status, StatusCode::FOUND, "{uri}");
    }
    // Only where it was said.
    let answer = ask(&router, NOTES, "/api/x", &[]).await;
    assert_eq!(answer.status, StatusCode::FOUND);
}

#[tokio::test]
async fn a_pass_lets_through_with_the_name_only_where_it_was_asked_for() {
    let lab = Lab::new();
    let router = lab.router();
    let browser = signed_in(&router, "eva").await;
    let wiki = lab.pass(&browser, WIKI, 0).await;
    let answer = ask(&router, WIKI, "/x", &[("cookie", &wiki)]).await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(answer.header("remote-user"), "eva");
    assert_eq!(answer.header("remote-name"), "eva");
    assert_eq!(answer.header("remote-groups"), "viewer");
    assert!(answer.headers.get(header::SET_COOKIE).is_none());

    // The name people read may be written in any script; a header may not.
    let shown = "[auth]\n[[auth.tokens]]\nname = \"eva\"\nrole = \"viewer\"\n\
                 [people.eva]\nrole = \"viewer\"\ndisplay = \"Eva Ação\"\n";
    let roster = Roster::from_table(&toml::from_str(shown).unwrap()).unwrap();
    lab.auth.set_roster(roster);
    let answer = ask(&router, WIKI, "/x", &[("cookie", &wiki)]).await;
    assert_eq!(answer.header("remote-user"), "eva");
    assert_eq!(answer.header("remote-name"), "Eva%20A%C3%A7%C3%A3o");

    // An address only for who has an account at the provider.
    assert!(answer.headers.get("remote-email").is_none());
    let with_account = format!("{shown}accounts = [\"Eva@example.com\", \"eva@example.net\"]\n");
    let roster = Roster::from_table(&toml::from_str(&with_account).unwrap()).unwrap();
    lab.auth.set_roster(roster);
    let answer = ask(&router, WIKI, "/x", &[("cookie", &wiki)]).await;
    assert_eq!(answer.header("remote-email"), "eva@example.com");

    let notes = lab.pass(&browser, NOTES, 0).await;
    let answer = ask(&router, NOTES, "/x", &[("cookie", &notes)]).await;
    assert_eq!(answer.status, StatusCode::OK);
    assert!(answer.headers.get("remote-user").is_none());
    assert!(answer.headers.get("remote-email").is_none());
}

#[tokio::test]
async fn a_page_is_sent_to_sign_in_with_a_try_that_is_kept() {
    let lab = Lab::new();
    let router = lab.router();
    let sent = ask(&router, WIKI, "/page?x=1&y=á".trim_end_matches('á'), &[]).await;
    assert_eq!(sent.status, StatusCode::FOUND);
    let cookie = sent.cookie(TRY).unwrap().to_string();
    assert!(
        cookie.ends_with("; Path=/; Max-Age=600; HttpOnly; Secure; SameSite=Lax"),
        "{cookie}"
    );
    let pair = cookie.split(';').next().unwrap();
    let attempt = pair.split_once('=').unwrap().1;
    assert_eq!(
        sent.location(),
        format!(
            "{BASE}/login/continue?to=https%3A//{WIKI}/page%3Fx%3D1%26y%3D&try={}",
            challenge_of(attempt)
        )
    );
    assert!(!sent.location().contains(attempt), "the secret stays here");
    // A second page opened meanwhile keeps it.
    let second = ask(&router, WIKI, "/other", &[("cookie", pair)]).await;
    assert_eq!(second.cookie(TRY), Some(cookie.as_str()));
    // One that is not of ours is not.
    let planted = ask(&router, WIKI, "/", &[("cookie", "__Host-paapeos_try=x")]).await;
    assert_ne!(
        planted.cookie(TRY).unwrap().split(';').next(),
        Some("__Host-paapeos_try=x")
    );
    // A browser that does not say what it opens.
    let old = [("sec-fetch-mode", ""), ("sec-fetch-dest", "")];
    let answer = ask(&router, WIKI, "/", &old).await;
    assert_eq!(answer.status, StatusCode::FOUND);
}

/// nginx reads no redirect of the answer it asks for, so `style=status`
/// says it with 401: the same address and the same cookie.
#[tokio::test]
async fn a_redirect_is_said_with_a_status_when_the_proxy_asks_so() {
    let lab = Lab::new();
    let router = lab.router();
    let styled = |changed: &[(&str, &str)], uri: &str| {
        question(WIKI, uri, changed).uri("/forward-auth?style=status")
    };
    // A page being opened.
    let cookie = "__Host-paapeos_try=";
    let plain = ask(&router, WIKI, "/page", &[]).await;
    assert_eq!(plain.status, StatusCode::FOUND);
    let attempt = plain.cookie(TRY).unwrap().split(';').next().unwrap();
    assert!(attempt.starts_with(cookie), "{attempt}");
    let kept = [("cookie", attempt)];
    let said = call(&router, PROXY, styled(&kept, "/page")).await;
    assert_eq!(said.status, StatusCode::UNAUTHORIZED);
    assert_eq!(said.location(), "");
    assert_eq!(said.header("x-forward-auth-location"), plain.location());
    assert_eq!(said.cookie(TRY), plain.cookie(TRY));
    assert_eq!(said.header("cache-control"), "no-store");
    // What came by http.
    let http = [("x-forwarded-proto", "http")];
    let said = call(&router, PROXY, styled(&http, "/x?y=1")).await;
    assert_eq!(said.status, StatusCode::UNAUTHORIZED);
    let https = format!("https://{WIKI}/x?y=1");
    assert_eq!(said.header("x-forward-auth-location"), https);
    // The rest is answered as before: a script is told to sign in with no
    // address to follow, a skipped path passes, a stranger is refused.
    let said = call(&router, PROXY, styled(&SCRIPT, "/page")).await;
    assert_eq!(said.status, StatusCode::UNAUTHORIZED);
    assert_eq!(said.header("x-forward-auth-location"), "");
    let said = call(&router, PROXY, styled(&[], "/api/x")).await;
    assert_eq!(said.status, StatusCode::OK);
    let said = call(&router, "198.51.100.9:4000", styled(&[], "/page")).await;
    assert_eq!(said.status, StatusCode::FORBIDDEN);
    assert_eq!(said.header("x-forward-auth-location"), "");
}

#[tokio::test]
async fn whatever_is_not_a_page_is_told_to_sign_in_and_never_shown_one() {
    let lab = Lab::new();
    let router = lab.router();
    for changed in [
        &SCRIPT[..],
        &[("sec-fetch-dest", "iframe")],
        &[("sec-websocket-key", "x")],
        &[
            ("sec-fetch-mode", ""),
            ("sec-fetch-dest", ""),
            ("accept", "*/*"),
        ],
        &[("x-forwarded-method", "POST")],
        &[("x-forwarded-method", "HEAD")],
        &[("x-forwarded-method", "")],
    ] {
        let answer = ask(&router, WIKI, "/x", changed).await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{changed:?}");
        assert_eq!(answer.error(), "sign_in_required");
        let body: Value = serde_json::from_str(&answer.body).unwrap();
        assert_eq!(
            body["sign_in"],
            format!("{BASE}/login/continue?to=https://{WIKI}/")
        );
        assert_eq!(answer.location(), "");
        assert!(answer.headers.get(header::SET_COOKIE).is_none());
    }
}

#[tokio::test]
async fn a_request_that_says_it_is_paapeos_passes_nothing() {
    let lab = Lab::new();
    let agent = ("user-agent", "paapeos/1");
    let router = lab.router();
    let page = ask(&router, WIKI, "/", &[agent]).await;
    assert_eq!(page.status, StatusCode::FOUND);
    let script = ask(&router, WIKI, "/", &[agent, SCRIPT[0], SCRIPT[1]]).await;
    assert_eq!(script.status, StatusCode::UNAUTHORIZED);
    // Nor at an address a little wrong, nor by another method, nor on a
    // server that has no such section.
    let off = lab.router_of("");
    for (router, method, path) in [
        (&router, "GET", "/forward-auth/"),
        (&router, "GET", "/forward-auth/x"),
        (&router, "POST", "/forward-auth"),
        (&router, "OPTIONS", "/forward-auth"),
        (&off, "GET", "/forward-auth"),
    ] {
        let request = question(WIKI, "/", &[agent]).method(method).uri(path);
        let answer = call(router, PROXY, request).await;
        assert!(
            answer.status.is_client_error(),
            "{method} {path}: {}",
            answer.status
        );
        assert_eq!(answer.header("cache-control"), "no-store");
    }
}

#[tokio::test]
async fn a_strangers_bearer_token_changes_nothing() {
    let lab = Lab::new();
    let router = lab.router();
    let browser = signed_in(&router, "ops").await;
    let pass = lab.pass(&browser, WIKI, 0).await;
    let of_ops = format!("Bearer {}", token("ops"));
    for bearer in ["Bearer x", "Basic eDp5", &of_ops] {
        let bearer = ("authorization", bearer);
        // Not even an operator's own token opens an application.
        let page = ask(&router, WIKI, "/", &[bearer]).await;
        assert_eq!(page.status, StatusCode::FOUND);
        let script = ask(&router, WIKI, "/", &[bearer, SCRIPT[0], SCRIPT[1]]).await;
        assert_eq!(script.status, StatusCode::UNAUTHORIZED);
        assert_eq!(script.error(), "sign_in_required");
        let passed = ask(&router, WIKI, "/", &[bearer, ("cookie", &pass)]).await;
        assert_eq!(passed.status, StatusCode::OK);
    }
    let sign_ins = lab.audited("session.open").await;
    assert!(
        sign_ins
            .iter()
            .all(|event| event.outcome == AuditOutcome::Succeeded),
        "no refused sign-in is counted: {sign_ins:?}"
    );
}

#[tokio::test]
async fn without_the_section_there_is_nothing() {
    let lab = Lab::new();
    let router = lab.router_of("");
    let answer = call(&router, PROXY, question(WIKI, "/api/x", &[])).await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
    let browser = signed_in(&router, "ops").await;
    let to = format!("/login/continue?to=https://{WIKI}/");
    let answer = browser.open(&router, &to, true).await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
    assert!(!answer.body.contains("Unknown application"));
    let login = browser.open(&router, "/login?as=other", true).await;
    assert!(login.body.contains("<h1>Sign in</h1>"), "{}", login.body);
}

// ---- The handover.

/// On a computer that others use, closing the browser is enough: a sign-in
/// that is not remembered gives passes that go with it.
#[tokio::test]
async fn a_pass_goes_with_the_browser_when_the_sign_in_does() {
    let lab = Lab::new();
    let router = lab.router();
    signed_in(&router, "ops").await;
    for (remember, lasts) in [("&remember=on", " Max-Age=43200;"), ("", "")] {
        let browser = Browser::default();
        let sent = browser.visit(&router, WIKI, "/page").await;
        let first = browser.open(&router, sent.location(), false).await;
        let login = browser.open(&router, first.moves_on(), true).await;
        let next =
            percent_encoding::percent_decode_str(login.location().split_once("next=").unwrap().1)
                .decode_utf8()
                .unwrap()
                .into_owned();
        let signed = browser.signs_in(&router, "eva", &next, remember).await;
        let kept = browser.open(&router, signed.location(), true).await;
        let ready = browser.open(&router, kept.location(), true).await;
        let enter = ready
            .moves_on()
            .strip_prefix(&format!("https://{WIKI}"))
            .unwrap();
        let entered = browser.visit(&router, WIKI, enter).await;
        let pass = entered.cookie(PASS).unwrap();
        assert!(
            pass.ends_with(&format!("; Path=/;{lasts} HttpOnly; Secure; SameSite=Lax")),
            "{pass}"
        );
    }
}

#[tokio::test]
async fn somebody_signs_in_once_and_opens_two_applications() {
    let lab = Lab::new();
    let router = lab.router();
    // The server is set up: an administrator has signed in (ADR 86).
    signed_in(&router, "ops").await;
    let browser = Browser::default();
    let sent = browser.visit(&router, WIKI, "/page?x=1").await;
    let first = browser.open(&router, sent.location(), false).await;
    assert_eq!(first.status, StatusCode::OK);
    assert!(first.body.contains("Continuing to Wiki"), "{}", first.body);
    let login = browser.open(&router, first.moves_on(), true).await;
    assert_eq!(login.status, StatusCode::SEE_OTHER);
    let form = browser.open(&router, login.location(), true).await;
    assert!(
        form.body.contains("<h1>Continue to Wiki</h1>"),
        "{}",
        form.body
    );
    let (title, host) = (form.body.find("<h1>"), form.body.find(WIKI));
    assert!(
        title < host && host < form.body.find("<button"),
        "{}",
        form.body
    );
    // Every form of the page comes back to the application.
    let next =
        percent_encoding::percent_decode_str(login.location().split_once("next=").unwrap().1)
            .decode_utf8()
            .unwrap()
            .into_owned();
    let escaped = next.replace('&', "&amp;");
    assert_eq!(
        form.body.matches("name=\"next\"").count(),
        form.body
            .matches(&format!("name=\"next\" value=\"{escaped}\""))
            .count()
    );

    let signed = browser.sign_in(&router, "eva", &next).await;
    assert_eq!(signed.status, StatusCode::SEE_OTHER);
    // Its cookie is looked for first, and the mark of that taken away.
    assert_eq!(signed.location(), format!("{next}&sent=1"));
    let kept = browser.open(&router, signed.location(), true).await;
    assert_eq!(kept.location(), next);
    let ready = browser.open(&router, kept.location(), true).await;
    assert_eq!(ready.status, StatusCode::OK);
    let enter = ready
        .moves_on()
        .strip_prefix(&format!("https://{WIKI}"))
        .unwrap();
    let entered = browser.visit(&router, WIKI, enter).await;
    assert_eq!(entered.status, StatusCode::FOUND);
    assert_eq!(entered.location(), format!("https://{WIKI}/page?x=1"));
    assert_eq!(entered.header("referrer-policy"), "no-referrer");
    let pass = entered.cookie(PASS).unwrap();
    assert!(
        pass.ends_with("; Path=/; Max-Age=43200; HttpOnly; Secure; SameSite=Lax"),
        "{pass}"
    );
    assert!(entered.cookie(TRY).unwrap().contains("Max-Age=0"));
    let page = browser.visit(&router, WIKI, "/page?x=1").await;
    assert_eq!(page.status, StatusCode::OK);

    // The second one opens with nothing to press.
    browser.enter(&router, NOTES, "/n").await;

    let entries = lab.audited("forward_auth_enter").await;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].actor, "eva");
    assert_eq!(
        entries[1].target,
        format!("Wiki ({WIKI}) from 198.51.100.7")
    );
    // And it is still one session.
    assert_eq!(
        lab.auth
            .list(&Principal {
                name: "eva".into(),
                role: Role::Viewer
            })
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn a_ticket_is_spent_once() {
    let lab = Lab::new();
    let router = lab.router();
    let browser = signed_in(&router, "eva").await;
    let enter = browser.to_the_handover(&router, WIKI, "/page").await;
    let attempt = browser.cookies(WIKI);
    let first = browser.visit(&router, WIKI, &enter).await;
    assert!(first.cookie(PASS).is_some());
    // By somebody who has the address and the cookie, but no pass.
    let copy = ask(&router, WIKI, &enter, &[("cookie", &attempt)]).await;
    is_told_of_cookies(&browser, &router, &copy).await;
    // The browser itself pressed "back": it is in already.
    let back = browser.visit(&router, WIKI, &enter).await;
    assert_eq!(back.location(), format!("https://{WIKI}/"));
}

#[tokio::test]
async fn two_pages_opened_together_both_arrive() {
    let lab = Lab::new();
    let router = lab.router();
    let browser = signed_in(&router, "eva").await;
    let one = browser.to_the_handover(&router, WIKI, "/one").await;
    let two = browser.to_the_handover(&router, WIKI, "/two").await;
    let first = browser.visit(&router, WIKI, &one).await;
    assert_eq!(first.location(), format!("https://{WIKI}/one"));
    let second = browser.visit(&router, WIKI, &two).await;
    assert_eq!(second.location(), format!("https://{WIKI}/two"));
}

#[tokio::test]
async fn a_ticket_that_is_not_for_this_is_refused_without_going_round() {
    let lab = Lab::new();
    let router = lab.router();

    // Made for another host.
    let browser = signed_in(&router, "eva").await;
    let enter = browser.to_the_handover(&router, WIKI, "/page").await;
    browser.visit(&router, NOTES, "/").await;
    let elsewhere = browser.visit(&router, NOTES, &enter).await;
    is_told_of_cookies(&browser, &router, &elsewhere).await;
    // Nor does it say there what was asked for on its own host.
    assert!(!elsewhere.location().contains("page"));

    // Older than a minute.
    let attempt = "A".repeat(43);
    let ticket = lab.auth.passes.as_ref().unwrap().issue(
        Handover {
            session: browser.session(),
            host: WIKI.into(),
            back: "/page".into(),
            challenge: challenge_of(&attempt),
        },
        time::now_unix() - TICKET_FOR - 1,
    );
    let late = format!("/.paapeos/enter?ticket={}", ticket.unwrap());
    let cookie = format!("{TRY}={attempt}");
    let late = ask(&router, WIKI, &late, &[("cookie", &cookie)]).await;
    is_told_of_cookies(&browser, &router, &late).await;

    // Without the cookie of the browser that asked: somebody sent them a
    // link with their own ticket.
    let enter = browser.to_the_handover(&router, WIKI, "/page").await;
    let victim = Browser::default();
    let planted = victim.visit(&router, WIKI, &enter).await;
    is_told_of_cookies(&victim, &router, &planted).await;
    // Nor with another browser's.
    let enter = browser.to_the_handover(&router, WIKI, "/page").await;
    victim.visit(&router, WIKI, "/").await;
    let planted = victim.visit(&router, WIKI, &enter).await;
    is_told_of_cookies(&victim, &router, &planted).await;

    // Whose session was ended meanwhile.
    let enter = browser.to_the_handover(&router, WIKI, "/page").await;
    lab.auth.end_session(&browser.session()).await;
    let ended = browser.visit(&router, WIKI, &enter).await;
    is_told_of_cookies(&browser, &router, &ended).await;

    let nothing = browser.visit(&router, WIKI, "/.paapeos/enter").await;
    is_told_of_cookies(&browser, &router, &nothing).await;
    assert!(lab.audited("forward_auth_enter").await.is_empty());
}

#[tokio::test]
async fn an_address_no_entry_names_gets_no_ticket() {
    let lab = Lab::new();
    let router = lab.router();
    let browser = signed_in(&router, "ops").await;
    let attempt = challenge_of("x");
    for to in [
        "https://evil.example/",
        "http://wiki.home.example.org/",
        "https://wiki.home.example.org@evil.example/",
        "https://paapeos.home.example.org/",
        "/",
        "",
    ] {
        for with in ["", "&problem=cookie", "&again=1"] {
            let path = format!(
                "/login/continue?to={}&try={attempt}{with}",
                percent_encode(to)
            );
            for signed_in in [true, false] {
                let answer = browser.open(&router, &path, signed_in).await;
                assert_eq!(answer.status, StatusCode::NOT_FOUND, "{path}");
                assert!(answer.body.contains("Unknown application"));
                assert_eq!(answer.header("refresh"), "");
                assert!(!answer.body.contains("ticket="));
            }
        }
    }
    // A way back that is another site's becomes the first page.
    let to = percent_encode(&format!("https://{WIKI}//evil.example"));
    let path = format!("/login/continue?to={to}&try={attempt}");
    let answer = browser.open(&router, &path, true).await;
    let ticket = answer.moves_on().split_once("ticket=").unwrap().1;
    let handover = lab
        .auth
        .passes
        .as_ref()
        .unwrap()
        .spend(ticket, time::now_unix());
    assert_eq!(handover.unwrap().back, "/");
    // Without a try nothing is handed over: it starts at the application.
    let answer = browser
        .open(&router, &format!("/login/continue?to={to}"), true)
        .await;
    assert_eq!(answer.moves_on(), format!("https://{WIKI}/"));
}

#[tokio::test]
async fn a_pass_is_of_one_host_and_cannot_be_altered() {
    let lab = Lab::new();
    let router = lab.router();
    let browser = signed_in(&router, "ops").await;
    let pass = lab.pass(&browser, WIKI, 0).await;
    let script = |cookie: String| {
        let router = &router;
        async move {
            let changed = [SCRIPT[0], SCRIPT[1], ("cookie", cookie.as_str())];
            let wiki = ask(router, WIKI, "/", &changed).await.status;
            (wiki, ask(router, NOTES, "/", &changed).await.status)
        }
    };
    let refused = StatusCode::UNAUTHORIZED;
    assert_eq!(script(pass.clone()).await, (StatusCode::OK, refused));
    let last = if pass.ends_with('A') { "E" } else { "A" };
    let altered = format!("{}{last}", &pass[..pass.len() - 1]);
    assert_eq!(script(altered).await, (refused, refused));
    // The session's id alone, and the session's own cookie, open nothing.
    let session = browser.cookie("paapeos", SESSION_COOKIE).unwrap();
    assert_eq!(
        script(format!("{PASS}={session}")).await,
        (refused, refused)
    );
    assert_eq!(
        script(format!("{PASS}={}", browser.session())).await,
        (refused, refused)
    );
    assert_eq!(
        script(format!("{SESSION_COOKIE}={session}")).await,
        (refused, refused)
    );
    // Nor is the pass anything to paapeOS.
    let value = pass.split_once('=').unwrap().1;
    for name in [SESSION_COOKIE, PASS] {
        let request = Request::builder()
            .uri("/api/v1/sessions")
            .header("cookie", format!("{name}={value}"));
        assert_eq!(call(&router, PROXY, request).await.status, refused);
    }
}

#[tokio::test]
async fn a_pass_ends_at_the_next_request_after_its_session_or_its_person() {
    let lab = Lab::new();
    let router = lab.router();
    let checked = |browser: &Browser| {
        let cookies = browser.cookies(WIKI);
        let router = router.clone();
        async move {
            let changed = [SCRIPT[0], SCRIPT[1], ("cookie", cookies.as_str())];
            ask(&router, WIKI, "/", &changed).await.status
        }
    };
    let ops = Principal {
        name: "ops".into(),
        role: Role::Operator,
    };

    // Revoked on Devices.
    let revoked = signed_in(&router, "eva").await;
    revoked.enter(&router, WIKI, "/").await;
    assert_eq!(checked(&revoked).await, StatusCode::OK);
    lab.auth.revoke(&ops, &revoked.session()).await.unwrap();
    assert_eq!(checked(&revoked).await, StatusCode::UNAUTHORIZED);

    // Signed out.
    let out = signed_in(&router, "eva").await;
    out.enter(&router, WIKI, "/").await;
    lab.auth.end_session(&out.session()).await;
    assert_eq!(checked(&out).await, StatusCode::UNAUTHORIZED);
    let page = out.visit(&router, WIKI, "/").await;
    assert_eq!(page.status, StatusCode::FOUND, "sent to sign in again");

    // Signed out and kept on a remembered device (ADR 86): nobody either.
    let kept = signed_in(&router, "eva").await;
    kept.enter(&router, WIKI, "/").await;
    let locked = lab.auth.sign_out(&kept.session()).await;
    assert!(locked.is_some(), "it waits to be opened again");
    assert_eq!(checked(&kept).await, StatusCode::UNAUTHORIZED);

    // A change of role, and a person taken out.
    for roster in [
        "[[auth.tokens]]\nname = \"eva\"\nrole = \"viewer\"\n[people.eva]\nrole = \"member\"\n",
        "[[auth.tokens]]\nname = \"eva\"\nrole = \"viewer\"\n[people.eva]\nremoved = true\n",
    ] {
        let before = lab.auth.roster();
        let browser = signed_in(&router, "eva").await;
        browser.enter(&router, WIKI, "/").await;
        let changed = Roster::from_table(&toml::from_str(roster).unwrap()).unwrap();
        lab.auth.set_roster(changed);
        assert_eq!(
            checked(&browser).await,
            StatusCode::UNAUTHORIZED,
            "{roster}"
        );
        lab.auth.set_roster(before);
        assert_eq!(
            checked(&browser).await,
            StatusCode::UNAUTHORIZED,
            "ended, not paused"
        );
    }
}

#[tokio::test]
async fn the_rule_of_the_application_decides_who_enters() {
    let lab = Lab::new();
    let router = lab.router();
    // A member with no rule.
    let bo = signed_in(&router, "bo").await;
    let sent = bo.visit(&router, WIKI, "/page").await;
    let first = bo.open(&router, sent.location(), false).await;
    let denied = bo.open(&router, first.moves_on(), true).await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert!(denied.body.contains("Access denied"));
    assert!(
        denied.body.contains("Wiki is not available to bo."),
        "{}",
        denied.body
    );
    assert_eq!(denied.header("refresh"), "");
    assert!(!denied.body.contains("ticket="));
    // Nor with a pass, however they got it.
    let pass = lab.pass(&bo, WIKI, 0).await;
    let script = [SCRIPT[0], SCRIPT[1], ("cookie", pass.as_str())];
    let status = |router: Router| async move { ask(&router, WIKI, "/", &script).await.status };
    assert_eq!(status(router.clone()).await, StatusCode::UNAUTHORIZED);
    // "Sign in as another user" keeps the way.
    let other = format!("/login?next={}", percent_encode("/login/continue?to="));
    assert!(denied.body.contains(&other), "{}", denied.body);

    // Granted, and taken away again: at the next request.
    let granted = lab.ruled("[access.links.wiki]\npeople = { bo = \"open\" }");
    assert_eq!(status(granted.clone()).await, StatusCode::OK);
    bo.enter(&granted, WIKI, "/page").await;
    let discovers = lab.ruled("[access.links.wiki]\npeople = { bo = \"discover\" }");
    assert_eq!(status(discovers).await, StatusCode::UNAUTHORIZED);
    // A rule that names somebody else keeps an operator out too.
    let ops = signed_in(&granted, "ops").await;
    let sent = ops.visit(&granted, WIKI, "/").await;
    let first = ops.open(&granted, sent.location(), false).await;
    let denied = ops.open(&granted, first.moves_on(), true).await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_programs_credential_gets_no_ticket() {
    let lab = Lab::new();
    let router = lab.router();
    let path = format!(
        "/login/continue?to=https://{WIKI}/&try={}",
        challenge_of("x")
    );
    let request = Request::builder()
        .uri(&path)
        .header(HTTPS.0, HTTPS.1)
        .header("authorization", format!("Bearer {}", token("ops")));
    let answer = call(&router, PROXY, request).await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);
    assert_eq!(answer.error(), "browser_session_required");
    assert!(!answer.body.contains("ticket"));
}

/// A program signed in on a device as `name`, somebody of the roster or, with
/// a name of its own after theirs, one that acts for them: the id of its
/// session and its credential.
async fn device_of(lab: &Lab, name: &str) -> (String, String) {
    let person = paapeos_core::credentials::holder(name);
    let table = toml::from_str(&format!("[people.{person}]\nrole = \"viewer\"\n")).unwrap();
    lab.auth.set_roster(Roster::from_table(&table).unwrap());
    lab.auth.opened_on_a_device(name, Role::Viewer).await
}

/// What the program of a device is answered when the window of an application
/// was sent to sign in at `sent`.
async fn asks_to_enter(router: &Router, bearer: &str, to: &str, attempt: &str) -> Answer {
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/session/application")
        .header(HTTPS.0, HTTPS.1)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {bearer}"));
    let body = serde_json::json!({ "to": to, "try": attempt }).to_string();
    send(router, "198.51.100.7:5000", request, body).await
}

/// The window of an application on somebody's own telephone: the application
/// sends it to sign in, the program answers with its credential, and only that
/// window, at that host, is let in.
#[tokio::test]
async fn a_window_of_a_persons_own_device_signs_in_once() {
    let lab = Lab::new();
    let router = lab.router();
    let (id, credential) = device_of(&lab, "ana").await;

    // The window has no session of paapeOS, and never the credential.
    let window = Browser::default();
    let sent = window.visit(&router, WIKI, "/page?x=1").await;
    assert_eq!(sent.status, StatusCode::FOUND, "{}", sent.body);
    let attempt = challenge_of(&window.cookie(WIKI, TRY).unwrap());
    let to = format!("https://{WIKI}/page?x=1");
    assert!(sent.location().ends_with(&format!("&try={attempt}")));
    let answer = asks_to_enter(&router, &credential, &to, &attempt).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    assert_eq!(answer.header("cache-control"), "no-store");
    let enter: Value = serde_json::from_str(&answer.body).unwrap();
    let enter = enter["enter"].as_str().unwrap();
    let enter = enter.strip_prefix(&format!("https://{WIKI}")).unwrap();
    assert!(enter.starts_with("/.paapeos/enter?ticket="), "{enter}");

    // Not in another window, nor at another host.
    let copy = ask(&router, WIKI, enter, &[]).await;
    assert!(copy.cookie(PASS).is_none(), "{}", copy.location());
    let answer = asks_to_enter(&router, &credential, &to, &attempt).await;
    let enter: Value = serde_json::from_str(&answer.body).unwrap();
    let enter = enter["enter"].as_str().unwrap().to_string();
    let enter = enter.strip_prefix(&format!("https://{WIKI}")).unwrap();
    let entered = window.visit(&router, WIKI, enter).await;
    assert_eq!(entered.location(), to);
    let seen = window.visit(&router, WIKI, "/page?x=1").await;
    assert_eq!(seen.status, StatusCode::OK);
    assert_eq!(seen.header("remote-user"), "ana");
    assert_eq!(seen.header("remote-groups"), "viewer");
    assert_eq!(
        window.visit(&router, NOTES, "/").await.status,
        StatusCode::FOUND
    );

    // Signing the device out closes it.
    lab.auth.end_session(&id).await;
    assert_eq!(
        window.visit(&router, WIKI, "/page?x=1").await.status,
        StatusCode::FOUND
    );
    let answer = asks_to_enter(&router, &credential, &to, &attempt).await;
    assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
}

/// Nobody else is given a way in: not a program that acts for somebody, a
/// token of the file, nor a browser; and none leads to a host that no entry
/// names, or that the person is not granted.
#[tokio::test]
async fn only_a_persons_own_device_is_let_into_an_application() {
    let lab = Lab::new();
    let router = lab.ruled("[access.services.notes]\npeople = { ana = \"none\" }");
    let attempt = challenge_of("x");
    let wiki = format!("https://{WIKI}/");

    let refused = asks_to_enter(&router, &token("ops"), &wiki, &attempt).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.error(), "device_session_required");
    let browser = signed_in(&router, "eva").await;
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/session/application")
        .header(HTTPS.0, HTTPS.1)
        .header("content-type", "application/json")
        .header("cookie", browser.cookies("paapeos"));
    let body = serde_json::json!({ "to": wiki, "try": attempt }).to_string();
    let refused = send(&router, "198.51.100.7:5000", request, body).await;
    assert!(!refused.body.contains("ticket"), "{}", refused.body);
    assert_eq!(refused.status, StatusCode::FORBIDDEN);

    let (_, program) = device_of(&lab, "ana/laptop").await;
    let refused = asks_to_enter(&router, &program, &wiki, &attempt).await;
    assert_eq!(refused.error(), "device_session_required");

    let (_, own) = device_of(&lab, "ana").await;
    let notes = format!("https://{NOTES}/");
    for (to, attempt, status, error) in [
        (
            "https://evil.example/",
            &attempt[..],
            404,
            "unknown_application",
        ),
        (
            "https://wiki.home.example.org@evil.example/",
            &attempt,
            404,
            "unknown_application",
        ),
        (
            "http://wiki.home.example.org/",
            &attempt,
            404,
            "unknown_application",
        ),
        (&wiki, "short", 400, "bad_try"),
        (&notes, &attempt, 403, "not_granted"),
    ] {
        let answer = asks_to_enter(&router, &own, to, attempt).await;
        assert_eq!(answer.status.as_u16(), status, "{to}");
        assert_eq!(answer.error(), error, "{to}");
    }
    assert!(lab.audited("forward_auth_enter").await.is_empty());
}

#[tokio::test]
async fn an_old_pass_is_renewed_when_a_page_is_opened_and_ends_at_its_time() {
    let lab = Lab::new();
    let router = lab.router();
    let browser = signed_in(&router, "eva").await;
    let hour = 3600;
    for (age, page, script) in [
        (6 * hour - 60, StatusCode::OK, StatusCode::OK),
        (6 * hour + 60, StatusCode::FOUND, StatusCode::OK),
        (12 * hour - 60, StatusCode::FOUND, StatusCode::OK),
        (12 * hour + 60, StatusCode::FOUND, StatusCode::UNAUTHORIZED),
    ] {
        let pass = lab.pass(&browser, WIKI, age).await;
        let cookie = ("cookie", pass.as_str());
        let answer = ask(&router, WIKI, "/", &[cookie]).await;
        assert_eq!(answer.status, page, "{age}");
        let answer = ask(&router, WIKI, "/", &[cookie, SCRIPT[0], SCRIPT[1]]).await;
        assert_eq!(answer.status, script, "{age}");
    }
}

#[tokio::test]
async fn a_long_address_still_comes_back_after_another_device_approved() {
    let lab = Lab::new();
    let router = lab.router();
    let browser = Browser::default();
    let sent = browser
        .visit(&router, WIKI, &format!("/{}?q=a%20b", "folder/".repeat(60)))
        .await;
    let first = browser.open(&router, sent.location(), false).await;
    let login = browser.open(&router, first.moves_on(), true).await;
    let next = login.location().split_once("next=").unwrap().1;
    let request = Request::builder()
        .method("POST")
        .uri("/login/device")
        .header(HTTPS.0, HTTPS.1)
        .header("content-type", "application/x-www-form-urlencoded");
    let body = format!("name=Bo&next={next}");
    let asked = send(&router, "198.51.100.7:1", request, body).await;
    let cookie = asked.cookie(auth::DEVICE_LOGIN_COOKIE).unwrap();
    assert!(cookie.contains("wiki.home.example.org"), "{cookie}");
}

/// The lines for Traefik, as the tree has them and the live test runs them.
const TRAEFIK_LINES: &str = include_str!("../../paapeos-providers/src/exposure/lines/traefik.toml");

/// What a reverse proxy is read to publish, and how long it takes to say.
struct Routes(Vec<Route>, Duration);

#[paapeos_core::async_trait]
impl PublishedRoutes for Routes {
    async fn published(&self) -> paapeos_core::ports::ProviderResult<Published> {
        tokio::time::sleep(self.1).await;
        Ok(Published {
            routes: self.0.clone(),
            ..Published::default()
        })
    }
}

/// A route of `host` over TLS, asking this server or nobody.
fn published(host: &str, asks: bool) -> Route {
    let asked = format!("{BASE}/forward-auth");
    Route {
        source: String::new(),
        kind: RouteKind::Proxy,
        name: host.into(),
        hosts: vec![host.into()],
        service: None,
        addresses: Vec::new(),
        backends: Vec::new(),
        public: None,
        sign_in: Some(asks),
        allow_list: Vec::new(),
        client_address: None,
        asks: if asks { vec![vec![asked]] } else { Vec::new() },
        sign_in_by: None,
        tls: Some(true),
        may_take: Vec::new(),
        partial: false,
    }
}

/// What `who`, signed in, is answered at `path`.
async fn page_of(router: &Router, who: &str, path: &str) -> Answer {
    let browser = signed_in(router, who).await;
    browser.open(router, path, true).await
}

/// The sign-in mark of the app `name` in what `/api/v1/apps` answered:
/// `None` when the app is not there.
fn mark_of(answer: &Answer, name: &str) -> Option<Value> {
    let apps: Value = serde_json::from_str(&answer.body).unwrap();
    let list = apps["data"].as_array()?;
    let app = list.iter().find(|app| app["name"] == name)?;
    Some(app["sign_in"].clone())
}

#[tokio::test]
async fn how_each_application_stands_is_said_where_it_is_listed() {
    let lab = Lab::new();
    // The wiki asks this server; the notes ask nobody.
    let routes = vec![published(WIKI, true), published(NOTES, false)];
    let router = lab.reading("", routes);
    let apps = page_of(&router, "ops", "/api/v1/apps").await;
    assert_eq!(
        mark_of(&apps, "Wiki"),
        Some(serde_json::json!({ "state": "required" }))
    );

    let open = format!("https://{NOTES} answers without sign-in.");
    // The wiki is a link: its tile on the Apps page says it too.
    let page = page_of(&router, "ops", "/apps").await;
    assert!(page.body.contains("Sign-in required"), "{}", page.body);

    let settings = page_of(&router, "ops", "/settings/sign_in").await;
    assert_eq!(settings.status, StatusCode::OK, "{}", settings.body);
    for said in [
        "Wiki",
        NOTES,
        "Sign-in required",
        "Open on the network",
        &open,
        "/assets/sign-in-required.svg",
        "/assets/sign-in-beside.svg",
    ] {
        assert!(settings.body.contains(said), "{said}: {}", settings.body);
    }
    // The lines are, byte for byte, those of the tree, which the live
    // script gives the real proxy.
    let read = settings
        .body
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&");
    assert!(read.contains(TRAEFIK_LINES), "{read}");
    for state in ["required", "beside", "unknown"] {
        let drawing = format!("/assets/sign-in-{state}.svg");
        let drawing = page_of(&router, "ops", &drawing).await;
        assert_eq!(drawing.status, StatusCode::OK, "{state}");
        assert!(drawing.body.starts_with("<svg "), "{state}");
    }

    let overview = page_of(&router, "ops", "/api/v1/overview").await;
    let overview: Value = serde_json::from_str(&overview.body).unwrap();
    let told: Vec<&Value> = overview["attention"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["kind"] == "sign_in")
        .collect();
    assert_eq!(told.len(), 1, "{overview}");
    assert_eq!(told[0]["detail"], format!("https://{NOTES}"));
    let security = page_of(&router, "ops", "/security").await;
    let finding = format!("https://{NOTES} answers without sign-in. {NOTES} is configured");
    assert!(security.body.contains(&finding), "{}", security.body);
}

/// A proxy that is slow to say what it publishes, as an address closed to the
/// server is slow to be told shut, keeps no application off the home page. How
/// its sign-in stands is said in the settings, and never on its icon.
#[tokio::test]
async fn a_slow_proxy_hides_no_application_from_the_home_page() {
    let lab = Lab::new();
    let routes = vec![published(WIKI, true)];
    let (slow, limit) = (Duration::from_millis(1500), Duration::from_secs(5));
    let router = lab.router_in_time(FILE, routes, slow, limit);
    let first = page_of(&router, "ops", "/shell").await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    let tile = "href=\"https://wiki.home.example.org\"";
    assert!(first.body.contains(tile), "{}", first.body);
    assert!(!first.body.contains("Sign-in required"), "{}", first.body);
    tokio::time::sleep(slow).await;
    let next = page_of(&router, "ops", "/shell").await;
    assert!(next.body.contains(tile), "{}", next.body);
    assert!(!next.body.contains("Sign-in required"), "{}", next.body);
    // What was seen in the end is there for the page that says it.
    let settings = page_of(&router, "ops", "/settings/sign_in").await;
    assert!(
        settings.body.contains("Sign-in required"),
        "{}",
        settings.body
    );
}

/// What is open on the network is told where somebody looks for it, in
/// Security and in the settings: no icon of the shell wears it.
#[tokio::test]
async fn an_icon_says_nothing_of_how_a_sign_in_stands() {
    let lab = Lab::new();
    let routes = vec![published(WIKI, false), published(NOTES, false)];
    let router = lab.router_in_time(FILE, routes, Duration::from_millis(1), WAIT);
    let settings = page_of(&router, "ops", "/settings/sign_in").await;
    assert!(settings.body.contains("Open on the network"));
    let shell = page_of(&router, "ops", "/shell").await;
    assert!(
        shell.body.contains("data-key=\"web:wiki\""),
        "{}",
        shell.body
    );
    let launcher = shell
        .body
        .split("<template id=\"launcher\">")
        .nth(1)
        .unwrap();
    let launcher = launcher.split("<template id=\"same\">").next().unwrap();
    assert!(launcher.contains("data-key=\"web:wiki\""));
    for said in ["Open on the network", "answers without sign-in"] {
        assert!(!launcher.contains(said), "{said}");
    }
    assert!(!shell.body.contains("class=\"si si-"));
}

/// Nothing of an application is told to whom it is not granted, and no
/// address to whom only knows that it is there (ADR 49).
#[tokio::test]
async fn what_somebody_is_not_granted_has_no_mark_and_no_finding() {
    let lab = Lab::new();
    let routes = vec![published(WIKI, false), published(NOTES, false)];
    // A viewer who is kept from the notes.
    let kept = lab.reading(
        "[access.services.notes]\npeople = { eva = \"none\" }",
        routes.clone(),
    );
    let settings = page_of(&kept, "eva", "/settings/sign_in").await;
    assert!(settings.body.contains(WIKI), "{}", settings.body);
    assert!(!settings.body.contains(NOTES), "{}", settings.body);
    let security = page_of(&kept, "eva", "/security").await;
    assert!(!security.body.contains(NOTES), "{}", security.body);
    let overview = page_of(&kept, "eva", "/api/v1/overview").await;
    assert!(!overview.body.contains(NOTES), "{}", overview.body);

    // A member who only knows that the wiki is there.
    let discovers = lab.reading(
        "[access.links.wiki]\npeople = { bo = \"discover\" }",
        routes.clone(),
    );
    let apps = page_of(&discovers, "bo", "/api/v1/apps").await;
    assert_eq!(
        mark_of(&apps, "Wiki"),
        Some(serde_json::json!({ "state": "beside" }))
    );
    assert!(!apps.body.contains(WIKI), "{}", apps.body);

    // The settings tell a viewer who only knows them no host either, not even
    // in place of a name, nor which paths let anybody in.
    let discovers = lab.reading(
        "[access.links.wiki]\npeople = { eva = \"discover\" }\n\
         [access.services.notes]\npeople = { eva = \"discover\" }",
        routes.clone(),
    );
    let settings = page_of(&discovers, "eva", "/settings/sign_in").await;
    for said in ["Wiki", "Service notes", "Open on the network"] {
        assert!(settings.body.contains(said), "{said}: {}", settings.body);
    }
    for kept in [WIKI, NOTES, "Without sign-in"] {
        assert!(!settings.body.contains(kept), "{kept}: {}", settings.body);
    }
    // An operator administers them, and reads both.
    let settings = page_of(&discovers, "ops", "/settings/sign_in").await;
    for said in [WIKI, NOTES, "Without sign-in: /api/"] {
        assert!(settings.body.contains(said), "{said}: {}", settings.body);
    }

    // And one who is granted nothing.
    let nothing = lab.reading("", routes);
    let apps = page_of(&nothing, "bo", "/api/v1/apps").await;
    assert_eq!(mark_of(&apps, "Wiki"), None);
    let settings = page_of(&nothing, "bo", "/settings/sign_in").await;
    assert_eq!(settings.status, StatusCode::FORBIDDEN);
}
