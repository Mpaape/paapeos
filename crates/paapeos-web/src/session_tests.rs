//! Sessions end to end (ADR 12): remembering a device across a restart of
//! the server, the Devices page and its API, and signing in on a new device
//! by approving it from another, with every refusal.

use super::*;
use axum::body::Body;
use axum::http::Request;
use paapeos_app::Providers;
use paapeos_core::ports::{AuditLog, ProviderResult, SessionStore, Sourced};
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
/// What the proxy in front says of a request that came over https.
const HTTPS: (&str, &str) = ("x-forwarded-proto", "https");
/// What a browser sends only to an address it counts as secure. A request with
/// it and nothing of a proxy's came over https through something that says
/// nothing of itself: its sender is the peer.
const SECURE_PAGE: (&str, &str) = ("sec-fetch-site", "same-origin");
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
    server_with_providers(store, persistent, raw, Providers::default())
}

fn server_with_providers<S>(
    store: &Arc<S>,
    persistent: bool,
    raw: &str,
    providers: Providers,
) -> Router
where
    S: SessionStore + AuditLog + 'static,
{
    server_with_requests(store, persistent, raw, providers, "")
}

fn server_with_requests<S>(
    store: &Arc<S>,
    persistent: bool,
    raw: &str,
    providers: Providers,
    sessions: &str,
) -> Router
where
    S: SessionStore + AuditLog + 'static,
{
    let settings: auth::AuthSettings = toml::from_str(raw).unwrap();
    let service = Service::new(providers, Vec::new(), Duration::from_millis(200))
        .with_audit(store.clone())
        .with_media_request_sessions(sessions);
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

struct MediaFixture;

#[paapeos_core::async_trait]
impl paapeos_core::ports::MediaProvider for MediaFixture {
    fn name(&self) -> String {
        "Fixture".into()
    }
    async fn libraries(&self) -> ProviderResult<Vec<paapeos_core::model::Library>> {
        Ok(Vec::new())
    }
    async fn playing(&self) -> ProviderResult<Vec<paapeos_core::model::Playback>> {
        Ok(Vec::new())
    }
    async fn players(&self) -> ProviderResult<Vec<paapeos_core::media_players::Player>> {
        Ok(vec![paapeos_core::media_players::Player {
            id: "p1".into(),
            name: "Living room".into(),
            product: "Fixture for TV".into(),
            platform: Some("tizen".into()),
            controllable: true,
        }])
    }
    async fn play_on(&self, _player: &str, item: &str, _resume: bool) -> ProviderResult<()> {
        match item {
            "2" => Ok(()),
            _ => Err(paapeos_core::ports::ProviderError::NotFound(
                "unavailable".into(),
            )),
        }
    }
    async fn plays(&self, player: &str, item: &str) -> ProviderResult<bool> {
        Ok((player, item) == ("p1", "2"))
    }
    fn player_apps(&self) -> Vec<paapeos_core::media_players::PlayerApp> {
        vec![paapeos_core::media_players::PlayerApp {
            platform: "tizen".into(),
            id: "example.app".into(),
        }]
    }
    fn catalog_id(&self) -> Option<&str> {
        Some("media")
    }
    async fn catalog_libraries(
        &self,
    ) -> ProviderResult<Vec<paapeos_core::media_catalog::CatalogLibrary>> {
        Ok(vec![paapeos_core::media_catalog::CatalogLibrary {
            id: "1".into(),
            title: "Films".into(),
            kind: "movie".into(),
        }])
    }
    async fn catalog_items(
        &self,
        library: &str,
        _offset: usize,
        _limit: usize,
    ) -> ProviderResult<paapeos_core::media_catalog::CatalogPage> {
        assert_eq!(library, "1");
        Ok(paapeos_core::media_catalog::CatalogPage {
            items: vec![paapeos_core::media_catalog::CatalogItem {
                id: "2".into(),
                title: "Film".into(),
                year: Some(2024),
                minutes: Some(97),
                summary: Some("A film.".into()),
            }],
            next_offset: None,
        })
    }
    async fn open_media(
        &self,
        library: &str,
        item: &str,
    ) -> ProviderResult<paapeos_core::media_catalog::MediaContent> {
        if (library, item) != ("1", "2") {
            return Err(paapeos_core::ports::ProviderError::NotFound(
                "unavailable".into(),
            ));
        }
        Ok(paapeos_core::media_catalog::MediaContent {
            size: 10,
            content_type: "video/x-matroska".into(),
            reader: Arc::new(MediaFixture),
        })
    }
}

#[paapeos_core::async_trait]
impl paapeos_core::media_catalog::MediaReader for MediaFixture {
    async fn read(&self, offset: u64, length: usize) -> ProviderResult<Vec<u8>> {
        let start = usize::try_from(offset).unwrap();
        Ok(b"abcdefghij"[start..start + length].to_vec())
    }
}

#[tokio::test]
async fn native_media_ticket_is_scoped_to_one_stream_and_live_device() {
    let store = Arc::new(MemoryStore::default());
    let providers = Providers {
        media: vec![Sourced::new("media", Arc::new(MediaFixture))],
        ..Providers::default()
    };
    let router = server_with_providers(&store, true, &both_tokens(), providers);
    let selection = serde_json::json!({"library": "1", "item": "2"});
    let play = "/api/v1/media/catalog/media/play";
    assert_eq!(
        device_post(&router, play, VIEWER, selection.clone())
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    let code = ask_for_a_code(&router, "media-tv").await;
    assert_eq!(
        device_post(
            &router,
            "/api/v1/device/approve",
            OPERATOR,
            serde_json::json!({"code": code["user_code"], "role": "viewer", "name": "media-tv"})
        )
        .await
        .status,
        StatusCode::OK
    );
    let credential = poll(&router, code["device_code"].as_str().unwrap())
        .await
        .json();
    let token = credential["access_token"].as_str().unwrap();
    let bearer = format!("Bearer {token}");
    let catalog = call(
        &router,
        "GET",
        "/api/v1/media/catalog",
        &[("authorization", &bearer)],
        "",
    )
    .await;
    assert_eq!(
        catalog.json()["sources"][0]["libraries"][0]["title"],
        "Films"
    );
    let items = call(
        &router,
        "GET",
        "/api/v1/media/catalog/media/1",
        &[("authorization", &bearer)],
        "",
    )
    .await;
    assert_eq!(items.json()["items"][0]["title"], "Film");
    let browser = device_post(
        &router,
        play,
        token,
        serde_json::json!({"library":"1","item":"2","browser":true}),
    )
    .await;
    assert_eq!(browser.status, StatusCode::OK);
    assert!(browser.json().get("cookie").is_none());
    let set = browser.headers["set-cookie"].to_str().unwrap();
    let route = browser.json()["path"].as_str().unwrap().to_owned();
    assert!(set.contains(&format!("Path={route}; Secure; HttpOnly; SameSite=Strict")));
    assert!(!set.contains(token));
    let ticket = device_post(&router, play, token, selection.clone()).await;
    assert_eq!(ticket.status, StatusCode::OK, "{}", ticket.body);
    let ticket = ticket.json();
    let path = ticket["path"].as_str().unwrap();
    let cookie = ticket["cookie"].as_str().unwrap();
    assert!(!path.contains(token));
    assert!(!cookie.contains(token));
    assert_eq!(
        call(
            &router,
            "GET",
            "/api/v1/media/catalog",
            &[("cookie", cookie)],
            ""
        )
        .await
        .status,
        StatusCode::UNAUTHORIZED,
    );
    assert_eq!(
        call(&router, "GET", path, &[], "").await.status,
        StatusCode::UNAUTHORIZED
    );
    let part = call(
        &router,
        "GET",
        path,
        &[("cookie", cookie), ("range", "bytes=3-5")],
        "",
    )
    .await;
    assert_eq!(part.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.headers[header::CONTENT_RANGE], "bytes 3-5/10");
    assert_eq!(part.body, "def");
    assert_eq!(
        call(
            &router,
            "GET",
            path,
            &[("cookie", cookie), ("range", "bytes=12-")],
            ""
        )
        .await
        .status,
        StatusCode::RANGE_NOT_SATISFIABLE
    );
    let replacement = device_post(&router, play, token, selection).await.json();
    assert_eq!(
        call(&router, "GET", path, &[("cookie", cookie)], "")
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    let new_path = replacement["path"].as_str().unwrap();
    let new_cookie = replacement["cookie"].as_str().unwrap();
    assert_eq!(
        call(&router, "GET", new_path, &[("cookie", cookie)], "")
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&router, "GET", new_path, &[("cookie", new_cookie)], "")
            .await
            .body,
        "abcdefghij"
    );
    let id = credential["session"].as_str().unwrap();
    let (operator_cookie, _) = sign_in(&router, OPERATOR, PHONE, true).await;
    let page = call(
        &router,
        "GET",
        "/sessions",
        &[("cookie", &operator_cookie)],
        "",
    )
    .await;
    let csrf = csrf_in(&page.body);
    assert_eq!(
        call(
            &router,
            "DELETE",
            &format!("/api/v1/sessions/{id}"),
            &[("cookie", &operator_cookie), ("x-csrf-token", &csrf)],
            ""
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        call(&router, "GET", new_path, &[("cookie", new_cookie)], "")
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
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
const ENROL_PAGE: &str = "/device/enrol";
/// The address the operator invites from, and the one the device opens the
/// link from, as the server's peer sees them.
const OPERATOR_AT: &str = "192.0.2.5:40000";
const DEVICE_AT: &str = "192.0.2.20:40000";

/// As [`call`], from the peer `peer`, as the server's listener records it.
async fn call_from(
    router: &Router,
    peer: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Answer {
    let peer: std::net::SocketAddr = peer.parse().unwrap();
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .extension(axum::extract::ConnectInfo(peer));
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

/// An invitation for `Pocket`, as a viewer, by the operator's own token:
/// the answer's JSON.
async fn invite_json(router: &Router) -> Value {
    let bearer = format!("Bearer {OPERATOR}");
    let result = call_from(
        router,
        OPERATOR_AT,
        "POST",
        INVITE,
        &[
            ("content-type", "application/json"),
            ("authorization", &bearer),
        ],
        &serde_json::json!({"name":"Pocket","role":"viewer"}).to_string(),
    )
    .await;
    assert_eq!(result.status, StatusCode::OK, "{}", result.body);
    assert_eq!(result.headers["cache-control"], "no-store");
    assert_eq!(result.json()["expires_in"], 600);
    result.json()
}

/// The ticket of a new invitation: what follows the `#` of its link, the
/// only place it is written.
async fn invite(router: &Router) -> String {
    let url = invite_json(router).await["url"]
        .as_str()
        .unwrap()
        .to_string();
    let (address, ticket) = url.split_once('#').expect("the ticket in the fragment");
    assert_eq!(address, "http://localhost/device/enrol");
    assert!(!address.contains('?'));
    assert_eq!(ticket.len(), 64);
    ticket.to_string()
}

/// The button of the page, pressed in a phone's browser: a form from this
/// site with the ticket in its body.
async fn press(router: &Router, ticket: &str) -> Answer {
    call_from(
        router,
        DEVICE_AT,
        "POST",
        ENROL_PAGE,
        &[
            FORM,
            ("user-agent", PHONE),
            ("host", "localhost"),
            ("origin", "http://localhost"),
            ("sec-fetch-site", "same-origin"),
        ],
        &format!("ticket={ticket}"),
    )
    .await
}

/// The button that downloads the application, as [`press`] is the one that
/// signs in, with `more` headers after those of this site.
async fn press_app(router: &Router, peer: &str, body: &str, more: &[(&str, &str)]) -> Answer {
    let mut headers = vec![FORM, ("user-agent", PHONE), ("host", "localhost")];
    headers.extend(more.iter().copied());
    call_from(router, peer, "POST", "/device/enrol/app", &headers, body).await
}

#[tokio::test]
async fn asking_for_the_application_tells_nothing_and_leaves_the_invitation_good() {
    const HERE: &[(&str, &str)] = &[
        ("origin", "http://localhost"),
        ("sec-fetch-site", "same-origin"),
    ];
    let store = Arc::new(MemoryStore::default());
    let router = server(&store, true, &both_tokens());
    let ticket = invite(&router).await;
    let before = actions(store.as_ref()).await;
    let live = format!("ticket={ticket}&platform=android-arm64");
    let unknown = format!("ticket={}&platform=android-arm64", "ab".repeat(32));
    // Nothing is kept here: a live ticket gets the page of any other.
    let nothing = press_app(&router, DEVICE_AT, &live, HERE).await;
    assert_eq!(nothing.status, StatusCode::GONE);
    assert!(nothing
        .body
        .contains("The server does not have the application."));
    assert!(nothing.body.contains("/releases/latest"));
    assert!(nothing.body.contains("action=\"/device/enrol\""), "sign in");
    assert!(!nothing.body.contains(&ticket));
    for (body, headers) in [
        (unknown.as_str(), HERE),
        ("ticket=nonsense&platform=android-arm64", HERE),
        ("", HERE),
        (
            live.as_str(),
            &[("origin", "https://elsewhere.example.org")],
        ),
        (live.as_str(), &[("sec-fetch-site", "cross-site")]),
    ] {
        let other = press_app(&router, DEVICE_AT, body, headers).await;
        assert_eq!(other.status, nothing.status, "{body} {headers:?}");
        assert_eq!(other.body, nothing.body, "{body} {headers:?}");
    }
    // Ten a minute from one address, whatever they show.
    for _ in 0..6 {
        let tried = press_app(&router, DEVICE_AT, &unknown, HERE).await;
        assert_eq!(tried.status, StatusCode::GONE);
    }
    for body in [&live, &unknown] {
        let over = press_app(&router, DEVICE_AT, body, HERE).await;
        assert_eq!(over.status, StatusCode::TOO_MANY_REQUESTS);
    }
    let elsewhere = press_app(&router, "192.0.2.21:40000", &unknown, HERE).await;
    assert_eq!(elsewhere.status, StatusCode::GONE);
    // Nothing was spent or written.
    assert_eq!(actions(store.as_ref()).await, before);
    let pressed = press(&router, &ticket).await;
    assert_eq!(pressed.status, StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn a_signed_in_browser_is_led_from_an_invitation_to_the_applications() {
    let store = Arc::new(MemoryStore::default());
    let router = server(&store, true, &both_tokens());
    let (cookie, _) = sign_in(&router, VIEWER, PHONE, false).await;
    let headers = [("cookie", cookie.as_str()), ("user-agent", PHONE)];
    let shown = call(&router, "GET", ENROL_PAGE, &headers, "").await;
    assert_eq!(shown.status, StatusCode::CONFLICT);
    // How each device installs it is said there.
    assert!(shown.body.contains("href=\"/get\""));
    assert!(shown.body.contains("already signed in"));
    assert!(shown
        .body
        .contains("data-enrol-app=\"org.paapeos.android\" hidden"));
    let page = call(&router, "GET", "/get", &[("cookie", &cookie)], "").await;
    assert_eq!(page.status, StatusCode::OK);
    // The way in is taken before anybody signed in.
    let nobody = call(&router, "GET", "/get", &[("accept", "text/html")], "").await;
    assert_eq!(nobody.status, StatusCode::OK);
}

#[tokio::test]
async fn a_member_who_redeems_an_invitation_lands_on_their_home() {
    let store = Arc::new(MemoryStore::default());
    let router = server(&store, true, &both_tokens());
    let bearer = format!("Bearer {OPERATOR}");
    let invited = call_from(
        &router,
        OPERATOR_AT,
        "POST",
        INVITE,
        &[
            ("content-type", "application/json"),
            ("authorization", &bearer),
        ],
        &serde_json::json!({"name":"Kid","role":"member"}).to_string(),
    )
    .await;
    assert_eq!(invited.status, StatusCode::OK, "{}", invited.body);
    let url = invited.json()["url"].as_str().unwrap().to_string();
    let pressed = press(&router, url.split_once('#').unwrap().1).await;
    assert_eq!(pressed.status, StatusCode::SEE_OTHER, "{}", pressed.body);
    // No section is shown to members here: their devices.
    assert_eq!(pressed.location(), "/sessions?sent=1");
}

/// User agents of the programs that fetch a link pasted in a chat or a
/// mail, to preview or scan it, and of a phone's browser.
const FETCHERS: &[&str] = &[
    "curl/8.5.0",
    "Slackbot-LinkExpanding 1.0 (+https://api.slack.com/robots)",
    "WhatsApp/2.23.20.0",
    "TelegramBot (like TwitterBot)",
    "facebookexternalhit/1.1 (+http://www.facebook.com/externalhit_uatext.php)",
    "Mozilla/5.0 (compatible; Discordbot/2.0; +https://discordapp.com)",
    "Microsoft Office/16.0 (Windows NT 10.0; Microsoft Outlook 16.0.17126; Pro)",
    PHONE,
];

#[tokio::test]
async fn opening_an_invitation_spends_and_reveals_nothing() {
    let store = Arc::new(MemoryStore::default());
    let router = server(&store, true, &both_tokens());
    let ticket = invite(&router).await;
    let blank = call(&router, "GET", ENROL_PAGE, &[], "").await.body;
    assert!(blank.contains("<title>Invitation · paapeOS</title>"));
    // Whatever fetches the page (a chat's link preview, a mail scanner,
    // curl, a browser's prefetch, a phone), and even with the ticket in a
    // query the way the link once carried it, it gets the same page as
    // without any invitation: a button, no cookie, nothing of the ticket.
    for agent in FETCHERS {
        for path in [
            ENROL_PAGE.to_string(),
            format!("{ENROL_PAGE}?ticket={ticket}"),
        ] {
            for method in ["GET", "HEAD"] {
                let shown = call(&router, method, &path, &[("user-agent", agent)], "").await;
                assert_eq!(shown.status, StatusCode::OK, "{agent} {method} {path}");
                assert!(shown.headers.get(header::SET_COOKIE).is_none(), "{agent}");
                assert!(shown.headers.get(header::LOCATION).is_none(), "{agent}");
                assert_eq!(shown.headers["referrer-policy"], "same-origin");
                assert_eq!(shown.headers["cache-control"], "no-store");
                if method == "GET" {
                    assert_eq!(shown.body, blank, "{agent}: the same page for all");
                    assert!(!shown.body.contains(&ticket));
                    assert!(shown.body.contains("action=\"/device/enrol\""));
                    assert!(shown.body.contains("name=\"ticket\" value=\"\""));
                    assert!(!shown.body.contains("Pocket"), "reveals nothing");
                }
            }
        }
    }
    assert!(!actions(store.as_ref())
        .await
        .iter()
        .any(|action| action.starts_with("device.enrol")));
    // The invitation is still there for the person, whose button spends it.
    let pressed = press(&router, &ticket).await;
    assert_eq!(pressed.status, StatusCode::SEE_OTHER, "{}", pressed.body);
    assert_eq!(pressed.location(), "/?sent=1");
    assert!(pressed.cookie(auth::SESSION_COOKIE).is_some());
}

#[tokio::test]
async fn the_page_reads_the_ticket_from_the_fragment_and_posts_it() {
    let store = Arc::new(MemoryStore::default());
    let router = server(&store, true, &both_tokens());
    // The script every page loads fills the form from the fragment, takes
    // the fragment off the address and only then enables the button.
    let script = call(&router, "GET", "/assets/pwa.js", &[], "").await.body;
    for part in [
        "form[data-enrol]",
        "window.location.hash",
        "history.replaceState",
        "window.sessionStorage.setItem",
        "input[name=ticket]",
        "disabled = false",
    ] {
        assert!(script.contains(part), "{part}");
    }
    let page = call(&router, "GET", ENROL_PAGE, &[], "").await.body;
    assert!(page.contains("data-enrol=\"\""));
    assert!(page.contains("disabled"));
    // The Android application is offered hidden; the script shows it, with
    // the ticket where only the phone reads it (tests/shell_browser.rs of
    // paaped runs it).
    assert!(page.contains("data-enrol-app=\"org.paapeos.android\" hidden"));
    assert!(page.contains("Open in the application"));
    assert!(
        !page.contains("intent:"),
        "the server builds no such address"
    );
    assert!(script.contains("scheme=paapeos;package="));
    // Only the body counts: a ticket in the address, or none at all, is
    // the same as an unknown one, and leaves the invitation unspent.
    let ticket = invite(&router).await;
    let in_the_query = call_from(
        &router,
        DEVICE_AT,
        "POST",
        &format!("{ENROL_PAGE}?ticket={ticket}"),
        &[
            FORM,
            HTTPS,
            ("host", "localhost"),
            ("origin", "https://localhost"),
        ],
        "",
    )
    .await;
    assert_eq!(in_the_query.status, StatusCode::GONE);
    let pressed = press(&router, &ticket).await;
    assert_eq!(pressed.status, StatusCode::SEE_OTHER);
    for (_, value) in pressed.headers.iter() {
        assert!(!value.to_str().unwrap_or_default().contains(&ticket));
    }
    assert!(!pressed.body.contains(&ticket));
}

#[tokio::test]
async fn the_button_works_only_from_this_site() {
    let store = Arc::new(MemoryStore::default());
    let router = server(&store, true, &both_tokens());
    let ticket = invite(&router).await;
    let body = format!("ticket={ticket}");
    for foreign in [
        vec![("origin", "https://elsewhere.example.org")],
        vec![("sec-fetch-site", "cross-site")],
        vec![("sec-fetch-site", "same-site")],
        vec![("origin", "null")],
    ] {
        let mut headers = vec![FORM, ("host", "localhost")];
        headers.extend(foreign.iter().copied());
        let refused = call(&router, "POST", ENROL_PAGE, &headers, &body).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{foreign:?}");
        assert!(refused.cookie(auth::SESSION_COOKIE).is_none());
    }
    assert!(!actions(store.as_ref())
        .await
        .iter()
        .any(|action| action.starts_with("device.enrol")));
    assert_eq!(press(&router, &ticket).await.status, StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn an_unknown_or_spent_ticket_gets_the_same_answer() {
    let store = Arc::new(MemoryStore::default());
    let router = server(&store, true, &both_tokens());
    let ticket = invite(&router).await;
    assert_eq!(press(&router, &ticket).await.status, StatusCode::SEE_OTHER);
    let spent = press(&router, &ticket).await;
    let unknown = press(&router, &"ab".repeat(32)).await;
    let malformed = press(&router, "not-a-ticket").await;
    for answer in [&spent, &unknown, &malformed] {
        assert_eq!(answer.status, StatusCode::GONE);
        assert!(answer.cookie(auth::SESSION_COOKIE).is_none());
        assert_eq!(answer.body, spent.body);
    }
    // An expired ticket is refused by the use case as an unknown one
    // (`paapeos_app::device_login`, its tests).
}

#[tokio::test]
async fn the_audit_says_which_invitation_and_who_redeemed_it_never_the_ticket() {
    let store = Arc::new(MemoryStore::default());
    let router = server(&store, true, &both_tokens());
    let invitation = invite_json(&router).await;
    let id = invitation["id"].as_str().unwrap().to_string();
    assert_eq!(id.len(), 8);
    let ticket = invitation["url"]
        .as_str()
        .unwrap()
        .split_once('#')
        .unwrap()
        .1
        .to_string();
    assert!(!ticket.contains(&id));
    assert_eq!(press(&router, &ticket).await.status, StatusCode::SEE_OTHER);
    let events = store.recent(50).await.unwrap();
    assert!(!serde_json::to_string(&events).unwrap().contains(&ticket));
    let invited = events
        .iter()
        .find(|event| event.action == "device.invite")
        .unwrap();
    assert_eq!(invited.actor, "phone");
    assert_eq!(
        invited.target,
        format!("invitation {id}: device Pocket as viewer")
    );
    let enrolled = events
        .iter()
        .find(|event| event.action == "device.enrol")
        .unwrap();
    assert_eq!(
        enrolled.target,
        format!(
            "invitation {id}: device Pocket as viewer, redeemed by a browser \
             (Firefox · Android) from 192.0.2.20"
        )
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn device_invite_is_private_used_once_and_remembered_after_restart() {
    let file = StateFile::new("invite");
    let cookie = {
        let store = Arc::new(RedbStore::open(&file.0).unwrap());
        let router = server(&store, true, &both_tokens());
        let ticket = invite(&router).await;
        let (existing, _) = sign_in(&router, OPERATOR, TV, false).await;
        assert_eq!(
            call(&router, "GET", ENROL_PAGE, &[("cookie", &existing)], "")
                .await
                .status,
            StatusCode::CONFLICT
        );
        let first = press(&router, &ticket).await;
        assert_eq!(first.status, StatusCode::SEE_OTHER);
        assert_eq!(first.location(), "/?sent=1");
        assert_eq!(first.headers["cache-control"], "no-store");
        assert_eq!(first.headers["referrer-policy"], "same-origin");
        let (cookie, set) = first.cookie(auth::SESSION_COOKIE).unwrap();
        assert!(max_age(&set) > DAY && set.contains("HttpOnly"));
        assert_eq!(press(&router, &ticket).await.status, StatusCode::GONE);
        cookie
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
    assert_eq!(mine["approved_from"], "API (192.0.2.5)");
}

#[tokio::test]
async fn an_invited_session_is_tied_to_the_token_that_invited_it() {
    let store = Arc::new(MemoryStore::default());
    let router = server(&store, true, &both_tokens());
    let ticket = invite(&router).await;
    let (cookie, _) = press(&router, &ticket)
        .await
        .cookie(auth::SESSION_COOKIE)
        .unwrap();
    let sessions = SessionStore::sessions(store.as_ref()).await.unwrap();
    let record = sessions
        .iter()
        .find(|record| record.device == "Pocket")
        .unwrap();
    assert!(record.origin.starts_with("token:"));
    assert_eq!(record.approved_by.as_deref(), Some(record.origin.as_str()));
    // So is a device a token approves.
    let code = ask_for_a_code(&router, "terminal").await;
    let approved = device_post(
        &router,
        "/api/v1/device/approve",
        OPERATOR,
        serde_json::json!({"code":code["user_code"]}),
    )
    .await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    assert_eq!(
        poll(&router, code["device_code"].as_str().unwrap())
            .await
            .status,
        StatusCode::OK
    );
    let sessions = SessionStore::sessions(store.as_ref()).await.unwrap();
    let program = sessions
        .iter()
        .find(|record| record.kind == paapeos_core::session::SessionKind::Device)
        .unwrap();
    assert_eq!(program.approved_by.as_deref(), Some(record.origin.as_str()));
    // When the token that invited it leaves the configuration, the
    // session ends with it.
    let without = server(&store, true, &auth_toml(&[("tv", "viewer", VIEWER)]));
    let ended = whoami(&without, ("cookie", &cookie)).await;
    assert_ne!(ended.json()["signed_in"], true, "{}", ended.body);
    assert!(SessionStore::sessions(store.as_ref())
        .await
        .unwrap()
        .iter()
        .all(|record| record.device != "Pocket"));
}

#[tokio::test]
async fn an_invitation_outlives_a_reload_of_the_settings() {
    let store = Arc::new(MemoryStore::default());
    let settings: auth::AuthSettings = toml::from_str(&both_tokens()).unwrap();
    let auth =
        Auth::from_settings(&settings)
            .unwrap()
            .with_sessions(store.clone(), store.clone(), true);
    let serve = |auth: Auth| {
        let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
            .with_audit(store.clone());
        router(AppState {
            service: Arc::new(service),
            adapters: Vec::new(),
            config: Config::default(),
            server: ServerSettings::default(),
            auth,
            i18n: I18n::load().unwrap(),
            sections: paapeos_core::sections::SectionCatalog::default(),
            version: "test",
        })
    };
    let before = serve(auth.clone());
    let ticket = invite(&before).await;
    // The settings are applied live: the state is built again around the
    // same sign-in, as the composition root does.
    let after = serve(auth);
    let pressed = press(&after, &ticket).await;
    assert_eq!(pressed.status, StatusCode::SEE_OTHER, "{}", pressed.body);
    assert_eq!(press(&before, &ticket).await.status, StatusCode::GONE);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn device_invite_requires_the_operator_token_and_persistent_sessions() {
    let store = Arc::new(MemoryStore::default());
    let member = "paapeos_member-token-0123456789abcdef";
    let router = server(
        &store,
        true,
        &auth_toml(&[
            ("phone", "operator", OPERATOR),
            ("tv", "viewer", VIEWER),
            ("kid", "member", member),
        ]),
    );
    let request = serde_json::json!({"role":"operator","name":"Pocket"});
    let (cookie, _) = sign_in(&router, OPERATOR, PHONE, true).await;
    let delegated =
        approve_a_program(&router, &cookie, "operator", &format!("&token={OPERATOR}")).await;
    for token in [VIEWER, member, delegated.strip_prefix("Bearer ").unwrap()] {
        let refused = device_post(&router, INVITE, token, request.clone()).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{token}");
    }
    let member_role = serde_json::json!({"role":"member","name":"Pocket"});
    assert_eq!(
        device_post(&router, INVITE, member, member_role)
            .await
            .status,
        StatusCode::FORBIDDEN
    );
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
        .split_once('#')
        .unwrap()
        .1
        .to_string();
    // Eight redemptions at once, on as many threads: one wins.
    let body = serde_json::json!({"ticket":ticket}).to_string();
    let mut racing = Vec::new();
    for _ in 0..8 {
        let router = router.clone();
        let body = body.clone();
        racing.push(tokio::spawn(async move {
            call(
                &router,
                "POST",
                ENROL,
                &[("content-type", "application/json")],
                &body,
            )
            .await
        }));
    }
    let mut won = Vec::new();
    for task in racing {
        let answer = task.await.unwrap();
        if answer.status == StatusCode::OK {
            won.push(answer);
        } else {
            assert_eq!(answer.status, StatusCode::GONE);
        }
    }
    assert_eq!(won.len(), 1);
    let result = won[0].json();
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
    assert_eq!(press(&router, &ticket).await.status, StatusCode::GONE);
    let enrolled = store
        .recent(100)
        .await
        .unwrap()
        .into_iter()
        .filter(|event| event.action == "device.enrol")
        .collect::<Vec<_>>();
    assert_eq!(enrolled.len(), 1);
    assert!(enrolled[0].target.contains("redeemed by a program"));
}

#[tokio::test]
async fn a_token_sees_what_asks_before_approving_it() {
    let store = Arc::new(MemoryStore::default());
    let router = server(&store, true, &both_tokens());
    let code = ask_for_a_code(&router, "terminal").await;
    let path = "/api/v1/device/lookup";
    let asking = device_post(
        &router,
        path,
        VIEWER,
        serde_json::json!({"code":code["user_code"]}),
    )
    .await;
    assert_eq!(asking.status, StatusCode::OK, "{}", asking.body);
    let asking = asking.json();
    assert_eq!(asking["user_code"], code["user_code"]);
    assert_eq!(asking["kind"], "device");
    assert_eq!(asking["device"], "terminal");
    assert!(asking["requested_at"].as_str().unwrap().ends_with('Z'));
    assert!(asking["expires_at"].as_str().is_some());
    assert!(asking.get("device_code").is_none());
    // Looking spends nothing: the code can still be approved.
    assert_eq!(
        device_post(
            &router,
            "/api/v1/device/approve",
            OPERATOR,
            serde_json::json!({"code":code["user_code"]})
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        device_post(
            &router,
            path,
            OPERATOR,
            serde_json::json!({"code":code["user_code"]})
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    let (cookie, _) = sign_in(&router, OPERATOR, PHONE, true).await;
    let cookie_only = call(
        &router,
        "POST",
        path,
        &[("content-type", "application/json"), ("cookie", &cookie)],
        &serde_json::json!({"code":"BCDF-GHJK"}).to_string(),
    )
    .await;
    assert!(!cookie_only.status.is_success());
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
struct StateFile(
    std::path::PathBuf,
    #[expect(dead_code, reason = "removed when dropped")] tempfile::TempDir,
);

impl StateFile {
    fn new(name: &str) -> StateFile {
        let guard = tempfile::TempDir::with_prefix(format!("paapeos-web-{name}-")).unwrap();
        let dir = guard.path().join("d");
        std::fs::create_dir_all(&dir).unwrap();
        StateFile(dir.join("state.redb"), guard)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_remembered_device_stays_signed_in_when_the_server_restarts() {
    let file = StateFile::new("restart");
    let (cookie, short) = {
        let store = Arc::new(RedbStore::open(&file.0).unwrap());
        let server = server(&store, true, &both_tokens());
        let login = call(&server, "GET", "/login", &[], "").await;
        assert!(login.body.contains("Initial setup"), "nobody was here yet");
        let login = call(&server, "GET", "/login?with=token", &[], "").await;
        assert!(login.body.contains("name=\"remember\" value=\"on\""));
        let (cookie, header) = sign_in(&server, OPERATOR, PHONE, true).await;
        // Left unused it is signed out and kept there, until its limit.
        assert_eq!(max_age(&header), 90 * DAY, "remembered: the total limit");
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
    assert_eq!(page.body.matches(">This device<").count(), 1);
    assert!(page.body.contains("Remembered"));
    // Whichever came in last, the device that reads the page stands first.
    for reader in [&cookie, &short] {
        let page = call(&server, "GET", "/sessions", &[("cookie", reader)], "").await;
        let first = page.body.split("<th scope=\"row\">").nth(1).unwrap();
        let first = first.split("</th>").next().unwrap();
        assert!(first.contains(">This device<"), "{first}");
    }
    // The secrets are kept as digests only.
    let secret = cookie.split('.').nth(1).unwrap();
    let stored = serde_json::to_string(&store.sessions().await.unwrap()).unwrap();
    assert!(!stored.contains(secret));
}

#[tokio::test]
async fn sessions_of_one_device_are_one_group_in_the_api_and_the_page() {
    let store = Arc::new(MemoryStore::default());
    let server = server(&store, true, &both_tokens());
    let (first, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let _second = sign_in(&server, OPERATOR, PHONE, true).await;
    let _other = sign_in(&server, OPERATOR, TV, false).await;
    let list = call(
        &server,
        "GET",
        "/api/v1/sessions",
        &[("cookie", &first)],
        "",
    )
    .await;
    let json = list.json();
    let groups = json["groups"].as_array().expect("the groups");
    assert_eq!(groups.len(), 2, "{json}");
    let phone = groups
        .iter()
        .find(|group| {
            group["sessions"]
                .as_array()
                .is_some_and(|sessions| sessions.iter().any(|one| one["current"] == true))
        })
        .expect("the device in use");
    assert_eq!(phone["sessions"].as_array().unwrap().len(), 2);
    assert!(
        phone["sessions"][0]["current"] == true,
        "the one in use first"
    );
    let page = call(&server, "GET", "/sessions", &[("cookie", &first)], "").await;
    assert_eq!(
        page.body.matches("<th scope=\"row\">").count(),
        2,
        "one row per device: {}",
        page.body
    );
    assert!(page.body.contains("2 sessions"), "{}", page.body);
}

#[tokio::test]
async fn sessions_in_memory_promise_nothing_they_cannot_keep() {
    let store = Arc::new(MemoryStore::default());
    let server = server(&store, false, &both_tokens());
    // No user could be kept either, and the page says what to set.
    let login = call(&server, "GET", "/login", &[], "").await;
    assert!(login.body.contains("Set [state] path"), "{}", login.body);
    assert!(!login.body.contains("data-ask"), "it asks for nothing");
    let login = call(&server, "GET", "/login?with=token", &[], "").await;
    assert!(!login.body.contains("name=\"remember\""));
    // A form sent asking for it anyway gets a session that is not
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
    let devices = call(&server, "GET", "/sessions", &[("cookie", &cookie)], "").await;
    assert!(
        devices
            .body
            .contains("Sign-ins are kept in memory: each lasts 12 hours"),
        "{}",
        devices.body
    );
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
    assert_eq!(done.location(), "/sessions?said=done");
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
    assert_eq!(out.location(), "/login?why=out");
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

/// As [`decide`], with more fields for the form (`&name=value...`): whom the
/// device is for, or until when. The code typed is what the device shows: a
/// program's user code, or what [`codes_of`] gives for a browser.
async fn decide_with(
    server: &Router,
    cookie: &str,
    user_code: &str,
    decision: &str,
    role: &str,
    more: &str,
) -> Answer {
    let (user_code, typed) = user_code.split_once(' ').unwrap_or((user_code, user_code));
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
        &format!(
            "code={user_code}&typed={typed}&role={role}&decision={decision}&csrf={csrf}{more}"
        ),
    )
    .await
}

/// The user code and the verification code of a browser that waits with the
/// cookie `waiting`, as [`decide_with`] takes them.
async fn codes_of(server: &Router, waiting: &str) -> String {
    let user_code = waiting
        .split_once('=')
        .unwrap()
        .1
        .split('.')
        .nth(2)
        .unwrap();
    let page = call(server, "GET", "/login/device", &[("cookie", waiting)], "").await;
    format!("{user_code} {}", verification_in(&page.body))
}

/// The verification code a waiting page shows, its digits together.
fn verification_in(page: &str) -> String {
    let said = page.split("aria-label=\"Verification code ").nth(1);
    let said = said.unwrap_or_else(|| panic!("a verification code: {page}"));
    said.split('"').next().unwrap().replace(' ', "")
}

/// A browser asks to be let in as Bo; its waiting cookie.
async fn bo_asks(server: &Router, cookie: &str) -> String {
    let headers = [("user-agent", TV), ("cookie", cookie), FORM];
    let asked = call(server, "POST", "/login/device", &headers, "name=Bo").await;
    assert_eq!(asked.status, StatusCode::SEE_OTHER, "{}", asked.body);
    asked.cookie(auth::DEVICE_LOGIN_COOKIE).unwrap().0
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
    assert_eq!(code["expires_in"], 300);
    // Where it comes from cannot be told here: six digits.
    assert_eq!(code["verification_code"].as_str().unwrap().len(), 6);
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
    assert!(page.body.contains("laptop") && page.body.contains("external network"));
    // What the device shows is what the approver types: it is not told here.
    assert!(!page.body.contains(&user_code), "{}", page.body);
    assert!(!page
        .body
        .contains(code["verification_code"].as_str().unwrap()));
    assert!(!page.body.contains(&device_code));
    let change = format!("/device?code={user_code}&change=on");
    let change = call(&server, "GET", &change, &[("cookie", &phone)], "").await;
    assert!(change.body.contains("value=\"operator\"") && change.body.contains("value=\"viewer\""));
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

    let approved = decide(&server, &phone, &user_code, "approve", "operator").await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    assert!(approved.body.contains("Access approved"));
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
        &format!("/device?code={user_code}&change=on"),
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
    assert!(denied.body.contains("Access refused"));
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

    // A name says whose it is; without one nothing is asked, but of a
    // server that nobody set up yet.
    sign_in(&server, OPERATOR, PHONE, true).await;
    let headers = [("user-agent", TV), FORM];
    let nameless = call(&server, "POST", "/login/device", &headers, "name=+").await;
    assert_eq!(nameless.status, StatusCode::BAD_REQUEST);
    assert!(nameless.cookie(auth::DEVICE_LOGIN_COOKIE).is_none());
    let asked = call(&server, "POST", "/login/device", &headers, "name=Bo").await;
    assert_eq!(asked.status, StatusCode::SEE_OTHER);
    assert_eq!(asked.location(), "/login/device?sent=1");
    let (waiting, header) = asked
        .cookie(auth::DEVICE_LOGIN_COOKIE)
        .expect("the device code's cookie");
    for attribute in [
        "HttpOnly",
        "Secure",
        "SameSite=Strict",
        "Path=/;",
        "Max-Age=1200",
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
    assert!(page
        .body
        .contains("<noscript><meta http-equiv=\"refresh\" content=\"6\"></noscript>"));
    // Six digits are said by phone: no other telephone reads them here.
    assert_eq!(verification_in(&page.body).len(), 6);
    assert!(!page.body.contains("<svg class=\"qr"));
    let user_code = codes_of(&server, &waiting).await;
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
    let approved = decide_with(&server, &phone, &user_code, "approve", "viewer", "&who=me").await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);

    let done = call(&server, "GET", "/login/device", &[("cookie", &waiting)], "").await;
    assert_eq!(done.status, StatusCode::SEE_OTHER, "{}", done.body);
    assert_eq!(done.location(), "/?sent=1");
    let (session, header) = done.cookie(auth::SESSION_COOKIE).expect("signed in");
    assert_eq!(max_age(&header), 30 * DAY, "remembered");
    assert!(done
        .cookie(auth::DEVICE_LOGIN_COOKIE)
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

#[tokio::test]
async fn granting_operator_needs_the_code_typed_once() {
    let store = Arc::new(MemoryStore::default());
    let server = server(&store, true, &both_tokens());
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let waiting = bo_asks(&server, "").await;
    let codes = codes_of(&server, &waiting).await;
    let (user_code, right) = codes.split_once(' ').unwrap();
    let path = format!("/device?code={user_code}&who=me&role=operator");
    let page = call(&server, "GET", &path, &[("cookie", &phone)], "").await;
    assert!(page.body.contains("name=\"typed\""), "{}", page.body);
    assert!(!page.body.contains("name=\"choice\""), "{}", page.body);
    assert!(!page.body.contains("type=\"password\""), "no other proof");
    // The right code, sent as if it had been chosen: refused, and over.
    let csrf = csrf_in(&page.body);
    let headers = [("cookie", phone.as_str()), FORM];
    let body = format!("code={user_code}&choice={right}&who=me&role=operator&csrf={csrf}");
    let chosen = call(&server, "POST", "/device", &headers, &body).await;
    assert_eq!(chosen.status, StatusCode::FORBIDDEN, "{}", chosen.body);
    assert!(chosen.body.contains("Wrong code"), "{}", chosen.body);
    let body = format!("code={user_code}&typed={right}&who=me&role=operator&csrf={csrf}");
    let late = call(&server, "POST", "/device", &headers, &body).await;
    assert_eq!(
        late.status,
        StatusCode::NOT_FOUND,
        "one answer: {}",
        late.body
    );
    let told = call(&server, "GET", "/login/device", &[("cookie", &waiting)], "").await;
    let why = "The code given does not match.";
    assert!(told.body.contains(why), "{}", told.body);
    assert!(told.body.contains("name=\"name\" value=\"Bo\""), "kept");
    // Its place waits a minute before it asks again.
    let again = call(&server, "POST", "/login/device", &[FORM], "name=Bo").await;
    assert_eq!(again.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(again.body.contains("Wait 1 minute."), "{}", again.body);
}

#[tokio::test]
async fn a_typed_code_grants_operator_to_the_approvers_own_browser() {
    let store = Arc::new(MemoryStore::default());
    let server = server(&store, true, &both_tokens());
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let waiting = bo_asks(&server, "").await;
    let codes = codes_of(&server, &waiting).await;
    let typed = decide_with(&server, &phone, &codes, "approve", "operator", "&who=me").await;
    assert_eq!(typed.status, StatusCode::OK, "{}", typed.body);
    let entered = call(&server, "GET", "/login/device", &[("cookie", &waiting)], "").await;
    let (cookie, _) = entered.cookie(auth::SESSION_COOKIE).expect("signed in");
    let me = whoami(&server, ("cookie", &cookie)).await.json();
    assert_eq!(
        (&me["name"], &me["role"]),
        (&"phone".into(), &"operator".into())
    );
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
    let waiting = bo_asks(&server, &second).await;
    let both = format!("{waiting}; {second}");
    let codes = codes_of(&server, &waiting).await;
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let approved = decide_with(&server, &phone, &codes, "approve", "viewer", "&who=me").await;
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
    let waiting = bo_asks(&server, "").await;
    let codes = codes_of(&server, &waiting).await;
    let user_code = codes.split(' ').next().unwrap();
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let approval = call(
        &server,
        "GET",
        &format!("/device?code={user_code}&change=on"),
        &[("cookie", &phone)],
        "",
    )
    .await;
    assert!(
        approval.body.contains("name=\"term\" value=\"today\""),
        "the approver chooses"
    );
    let today = "&who=me&term=today";
    let approved = decide_with(&server, &phone, &codes, "approve", "viewer", today).await;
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
    for address in ["198.51.100.8", "198.51.100.9", "198.51.100.10"] {
        assert_eq!(ask(address).await.status, StatusCode::OK);
    }
    // The place holds three: its fourth took the place of its first.
    let first = format!("/device?code={user_code}");
    let gone = call(&server, "GET", &first, &[("cookie", &phone)], "").await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
    assert_eq!(ask("198.51.100.11").await.status, StatusCode::OK);
    assert_eq!(
        ask("198.51.100.12").await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
}

/// A store whose audit log cannot record a sign-in while `failing` is set.
#[derive(Default)]
struct Flaky {
    inner: MemoryStore,
    failing: std::sync::atomic::AtomicBool,
    /// Whether its sessions cannot be read.
    unreadable: std::sync::atomic::AtomicBool,
}

#[paapeos_core::async_trait]
impl SessionStore for Flaky {
    async fn session(&self, id: &str) -> ProviderResult<Option<SessionRecord>> {
        self.inner.session(id).await
    }
    async fn sessions(&self) -> ProviderResult<Vec<SessionRecord>> {
        if self.unreadable.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(paapeos_core::ports::ProviderError::Unreachable(
                "disk gone".into(),
            ));
        }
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
    let store = Arc::new(Flaky::default());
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
        Some("__Host-paapeos_session=; Max-Age=0")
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

#[path = "access_view_tests.rs"]
mod access_view_tests;
#[path = "credentials_tests.rs"]
mod credentials;

/// The server of [`server`], with `roster` as the people of the house.
async fn server_with_people(store: &Arc<MemoryStore>, roster: &str) -> Router {
    server_with_people_and(store, roster, Providers::default()).await
}

async fn server_with_people_and(
    store: &Arc<MemoryStore>,
    roster: &str,
    providers: Providers,
) -> Router {
    let as_is = |auth: Auth| auth;
    server_of(store, &both_tokens(), as_is, roster, providers).await
}

/// A server that keeps its sessions in `store`, with the tokens of `raw`, an
/// `[auth]` section, and the people of `roster`.
async fn server_of(
    store: &Arc<MemoryStore>,
    raw: &str,
    with: impl FnOnce(Auth) -> Auth,
    roster: &str,
    providers: Providers,
) -> Router {
    let settings: auth::AuthSettings = toml::from_str(raw).unwrap();
    let auth =
        Auth::from_settings(&settings)
            .unwrap()
            .with_sessions(store.clone(), store.clone(), true);
    let auth = with(auth);
    let mut table: toml::Table = toml::from_str(roster).unwrap();
    let auth_table: toml::Table = toml::from_str(raw).unwrap();
    table.insert("auth".into(), toml::Value::Table(auth_table));
    auth.set_roster(paapeos_core::roster::Roster::from_table(&table).unwrap());
    let bus = Arc::new(
        paapeos_app::events::Bus::new(
            store.clone(),
            Arc::new(paapeos_core::ports::SystemClock),
            100,
            8,
        )
        .await
        .unwrap(),
    );
    // It knows the people, as the real server's does, and tells the
    // administrators of who is let in.
    let notifier = paapeos_app::events::Notifier::new(bus, store.clone(), None);
    let notifier = Arc::new(notifier.with_roster(auth.roster_handle()));
    let service = Service::new(providers, Vec::new(), Duration::from_millis(200))
        .with_audit(store.clone())
        .with_notifier(notifier);
    router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth,
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    })
}

#[tokio::test]
async fn an_operator_lets_a_device_in_for_a_person_with_their_role() {
    let store = Arc::new(MemoryStore::default());
    let server = server_with_people(
        &store,
        "[people.ana]\nrole = \"member\"\n[people.bea]\nrole = \"operator\"\n",
    )
    .await;
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    // The page names whom it is for.
    let code = ask_for_a_code(&server, "ana-phone").await;
    let user_code = code["user_code"].as_str().unwrap().to_string();
    let device_code = code["device_code"].as_str().unwrap().to_string();
    let page = call(
        &server,
        "GET",
        &format!("/device?code={user_code}&for=ana"),
        &[("cookie", &phone)],
        "",
    )
    .await;
    assert!(
        page.body.contains("name=\"who\" value=\"person:ana\""),
        "{}",
        page.body
    );
    // Somebody else's device takes the code typed, whatever their role.
    assert!(page.body.contains("name=\"typed\""), "{}", page.body);
    // The role asked in the form is not what it gets: never more than the
    // person's own.
    let approved = decide_with(
        &server,
        &phone,
        &user_code,
        "approve",
        "operator",
        "&who=person:ana",
    )
    .await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    let credential = poll(&server, &device_code).await.json();
    assert_eq!(credential["name"], "ana");
    assert_eq!(credential["role"], "member");
    let ana = format!("Bearer {}", credential["access_token"].as_str().unwrap());
    let whoami = call(
        &server,
        "GET",
        "/api/v1/whoami",
        &[("authorization", &ana)],
        "",
    )
    .await;
    assert_eq!(whoami.status, StatusCode::OK, "{}", whoami.body);
    // The local centre works with communications disabled and no subscriptions.
    let notes = call(
        &server,
        "GET",
        "/api/v1/notifications",
        &[("authorization", &ana)],
        "",
    )
    .await;
    assert_eq!(notes.status, StatusCode::OK, "{}", notes.body);
    let notes = notes.json();
    let events = notes["notifications"].as_array().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["event"]["kind"], "device_admitted");
    assert_eq!(events[0]["event"]["by"], "phone");
    assert!(events[0]["event"]["text"]
        .as_str()
        .unwrap()
        .contains("ana-phone"));
    let other = call(
        &server,
        "GET",
        "/api/v1/notifications",
        &[("authorization", &format!("Bearer {OPERATOR}"))],
        "",
    )
    .await;
    assert_eq!(other.status, StatusCode::OK, "{}", other.body);
    // An administrator is told that it asked and whom it was let in for, and
    // never what is said to that person.
    let theirs = other.json()["notifications"].as_array().unwrap().clone();
    assert_eq!(theirs.len(), 2, "{theirs:?}");
    assert_eq!(theirs[0]["event"]["person"], "ana");
    assert_eq!(theirs[1]["event"]["kind"], "device_asking");
    let events = paapeos_core::ports::EventLog::read(store.as_ref(), 0, 100)
        .await
        .unwrap();
    assert!(events.events.is_empty());
    // Every refusal and the admission are in the audit log, with who let
    // what in for whom.
    let audit = store.recent(50).await.unwrap();
    assert!(audit.iter().any(|e| e.action == "device.admit"
        && e.actor == "phone"
        && e.target.contains("for ana as member")
        && e.target.contains("ana-phone")));
    // An operator's device, with the role they have.
    let code = ask_for_a_code(&server, "bea-phone").await;
    let user_code = code["user_code"].as_str().unwrap().to_string();
    let device_code = code["device_code"].as_str().unwrap().to_string();
    let typed = decide_with(
        &server,
        &phone,
        &user_code,
        "approve",
        "operator",
        "&who=person:bea",
    )
    .await;
    assert_eq!(typed.status, StatusCode::OK, "{}", typed.body);
    let credential = poll(&server, &device_code).await.json();
    assert_eq!(credential["name"], "bea");
    assert_eq!(credential["role"], "operator");
    // A viewer lets nobody in for someone else.
    let (tv, _) = sign_in(&server, VIEWER, PHONE, true).await;
    let code = ask_for_a_code(&server, "zoe").await;
    let user_code = code["user_code"].as_str().unwrap().to_string();
    let refused = decide_with(
        &server,
        &tv,
        &user_code,
        "approve",
        "viewer",
        "&who=person:ana",
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    // Her device does not fall when the operator who let it in signs out.
    let sessions = call(&server, "GET", "/sessions", &[("cookie", &phone)], "").await;
    let csrf = csrf_in(&sessions.body);
    let out = call(
        &server,
        "POST",
        "/logout",
        &[("cookie", &phone), FORM],
        &format!("csrf={csrf}"),
    )
    .await;
    assert!(
        out.status.is_redirection() || out.status.is_success(),
        "{}",
        out.body
    );
    let whoami = call(
        &server,
        "GET",
        "/api/v1/whoami",
        &[("authorization", &ana)],
        "",
    )
    .await;
    assert_eq!(whoami.status, StatusCode::OK, "{}", whoami.body);
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    // Nor is a name outside the roster let in.
    let refused = decide_with(
        &server,
        &phone,
        &user_code,
        "approve",
        "viewer",
        "&who=person:zoe",
    )
    .await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND, "{}", refused.body);
}

#[tokio::test]
async fn media_requests_are_granted_to_one_live_viewer_device_only() {
    use paapeos_core::media_requests::{Availability, Kind, Match};
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Requests(AtomicUsize);
    #[paapeos_core::async_trait]
    impl paapeos_core::ports::RequestProvider for Requests {
        fn name(&self) -> String {
            "Library requests".into()
        }
        fn request_id(&self) -> Option<&str> {
            Some("films")
        }
        async fn requests(&self) -> ProviderResult<paapeos_core::model::Requests> {
            unreachable!()
        }
        async fn search_titles(&self, q: &str) -> ProviderResult<Vec<Match>> {
            Ok(vec![Match {
                id: 5,
                kind: Kind::Tv,
                title: q.into(),
                year: "2025".into(),
                summary: String::new(),
                state: Availability::Missing,
                tmdb: None,
                tvdb: None,
                open: None,
                poster: false,
                picture: None,
            }])
        }
        async fn request_title(&self, kind: Kind, id: u64) -> ProviderResult<Availability> {
            assert_eq!((kind, id), (Kind::Tv, 5));
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(Availability::Requested)
        }
    }
    async fn approve(router: &Router, name: &str) -> Value {
        let code = ask_for_a_code(router, name).await;
        let approval = device_post(
            router,
            "/api/v1/device/approve",
            OPERATOR,
            json!({"code":code["user_code"],"role":"viewer","name":name}),
        )
        .await;
        assert_eq!(approval.status, StatusCode::OK);
        poll(router, code["device_code"].as_str().unwrap())
            .await
            .json()
    }
    let store = Arc::new(MemoryStore::default());
    let requests = Arc::new(Requests(AtomicUsize::new(0)));
    let build = |sessions: &str| {
        server_with_requests(
            &store,
            true,
            &both_tokens(),
            Providers {
                requests: vec![Sourced::new("requests", requests.clone())],
                ..Providers::default()
            },
            sessions,
        )
    };
    let initial = build("");
    let first = approve(&initial, "home-tv").await;
    let second = approve(&initial, "other-tv").await;
    let token = first["access_token"].as_str().unwrap();
    let session = first["session"].as_str().unwrap();
    let path = "/api/v1/media/requests/films";
    let selection = json!({"id":5,"kind":"tv","confirm":true,"all_seasons":true});
    assert_eq!(
        device_post(&initial, path, token, selection.clone())
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    let router = build(&format!(" other, {session} "));
    for (reader, allowed) in [
        (VIEWER, false),
        (second["access_token"].as_str().unwrap(), false),
        (token, true),
        (OPERATOR, true),
    ] {
        let found = call(
            &router,
            "GET",
            "/api/v1/media/requests/search?q=Example",
            &[("authorization", &format!("Bearer {reader}"))],
            "",
        )
        .await;
        assert_eq!(found.status, StatusCode::OK, "{}", found.body);
        assert_eq!(found.json()["can_request"], allowed);
        assert_eq!(found.json()["sources"][0]["items"][0]["state"], "missing");
        if !allowed {
            assert_eq!(
                device_post(&router, path, reader, selection.clone())
                    .await
                    .status,
                StatusCode::FORBIDDEN
            );
        }
    }
    for missing in ["confirm", "all_seasons"] {
        let mut invalid = selection.clone();
        invalid[missing] = false.into();
        assert_eq!(
            device_post(&router, path, token, invalid).await.status,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(requests.0.load(Ordering::SeqCst), 0);
    let sent = device_post(&router, path, token, selection.clone()).await;
    assert_eq!(sent.status, StatusCode::OK, "{}", sent.body);
    assert_eq!(sent.json(), json!({"id":5,"state":"requested"}));
    assert_eq!(
        call(
            &router,
            "DELETE",
            &format!("/api/v1/sessions/{session}"),
            &[("authorization", &format!("Bearer {OPERATOR}"))],
            ""
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        device_post(&router, path, token, selection).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(requests.0.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn media_requests_are_followed_over_the_api() {
    use paapeos_core::media_requests::{Fetching, Kind, Progress, Tracked};
    use serde_json::json;
    struct Follows(bool);
    #[paapeos_core::async_trait]
    impl paapeos_core::ports::RequestProvider for Follows {
        fn name(&self) -> String {
            "Library requests".into()
        }
        fn request_id(&self) -> Option<&str> {
            Some("asks")
        }
        async fn requests(&self) -> ProviderResult<paapeos_core::model::Requests> {
            unreachable!()
        }
        async fn tracked(&self) -> ProviderResult<Vec<Tracked>> {
            Ok(vec![Tracked {
                id: "42".into(),
                kind: Kind::Movie,
                title: "A Film".into(),
                year: "2024".into(),
                tmdb: Some(603),
                tvdb: None,
                state: Progress::Approved,
                asked_by: Some("ana".into()),
                asked_at: Some("2026-12-20T18:00:00Z".into()),
                poster: true,
                seasons: Vec::new(),
                date: None,
            }])
        }
    }
    #[paapeos_core::async_trait]
    impl paapeos_core::ports::DownloadProvider for Follows {
        fn name(&self) -> String {
            "Films".into()
        }
        async fn downloads(&self) -> ProviderResult<paapeos_core::model::Downloads> {
            unreachable!()
        }
        async fn fetching(&self) -> ProviderResult<Vec<Fetching>> {
            if !self.0 {
                return Err(paapeos_core::ports::ProviderError::Unreachable(
                    "no route".into(),
                ));
            }
            Ok(vec![Fetching {
                tmdb: Some(603),
                percent: Some(37),
                eta_secs: Some(1260),
                ..Fetching::default()
            }])
        }
    }
    let router = server_with_requests(
        &Arc::new(MemoryStore::default()),
        true,
        &both_tokens(),
        Providers {
            requests: vec![Sourced::new("asks", Arc::new(Follows(true)))],
            downloads: vec![
                Sourced::new("films-manager", Arc::new(Follows(true))),
                Sourced::new("series-manager", Arc::new(Follows(false))),
            ],
            ..Providers::default()
        },
        "",
    );
    let path = "/api/v1/media/requests";
    let bearer = format!("Bearer {VIEWER}");
    let found = call(&router, "GET", path, &[("authorization", &bearer)], "").await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.body);
    assert_eq!(found.headers["cache-control"], "no-store");
    assert_eq!(
        found.json(),
        json!({
            "can_request": false,
            "items": [{
                "id": "asks/42", "source": "asks", "kind": "movie", "title": "A Film",
                "year": "2024", "state": "downloading", "percent": 37, "eta_secs": 1260,
                "reason": null, "detail": null, "asked_by": "ana",
                "asked_at": "2026-12-20T18:00:00Z", "tmdb": 603, "tvdb": null, "open": null,
                "picture": "/api/v1/media/requests/asks/picture/movie-603?kind=poster&width=320",
                "can_cancel": false
            }],
            "errors": [{"source": "series-manager", "error": "queue unavailable"}]
        })
    );
    let anonymous = call(&router, "GET", path, &[], "").await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn only_an_operator_s_own_proof_invites_a_device_for_someone() {
    let store = Arc::new(MemoryStore::default());
    let server = server_with_people(&store, "[people.ana]\nrole = \"member\"\n").await;
    let invite = |bearer: String, body: Value| {
        let server = server.clone();
        async move {
            call(
                &server,
                "POST",
                INVITE,
                &[
                    ("content-type", "application/json"),
                    ("authorization", &format!("Bearer {bearer}")),
                ],
                &body.to_string(),
            )
            .await
        }
    };
    let ana = serde_json::json!({ "person": "ana" });

    // A program the operator approved is no proof, nor is a viewer's token.
    let code = ask_for_a_code(&server, "laptop").await;
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let approved = decide_with(
        &server,
        &phone,
        code["user_code"].as_str().unwrap(),
        "approve",
        "operator",
        "",
    )
    .await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    let program = poll(&server, code["device_code"].as_str().unwrap())
        .await
        .json()["access_token"]
        .as_str()
        .unwrap()
        .to_string();
    for bearer in [program, VIEWER.to_string()] {
        let refused = invite(bearer, ana.clone()).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
        assert!(!refused.body.contains("/device/enrol#"));
    }
    // Each refusal says who asked, the program by its own name.
    let audit = store.recent(50).await.unwrap();
    let refused: Vec<&str> = audit
        .iter()
        .filter(|e| e.action == "device.admit" && e.target == "ana")
        .map(|e| e.actor.as_str())
        .collect();
    assert_eq!(refused.len(), 2, "{refused:?}");
    assert!(refused.iter().any(|actor| actor.starts_with("phone/")));
    assert!(refused.contains(&"tv"), "{refused:?}");
    // Nobody by that name, and a request that says both.
    let nobody = invite(OPERATOR.into(), serde_json::json!({ "person": "zoe" })).await;
    assert_eq!(nobody.status, StatusCode::FORBIDDEN, "{}", nobody.body);
    let both = invite(
        OPERATOR.into(),
        serde_json::json!({ "person": "ana", "role": "operator" }),
    )
    .await;
    assert_eq!(both.status, StatusCode::BAD_REQUEST, "{}", both.body);

    // The page of an operator's own browser invites; nobody else's does.
    let path = "/device/invite?for=ana";
    let shown = call(&server, "GET", path, &[("cookie", &phone)], "").await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.body);
    assert_eq!(shown.headers["cache-control"], "no-store");
    assert!(
        !shown.body.contains("/device/enrol#"),
        "looking makes nothing"
    );
    let csrf = csrf_in(&shown.body);
    let headers = [FORM, ("cookie", phone.as_str())];
    let made = format!("csrf={csrf}&person=ana");
    let made = call(&server, "POST", "/device/invite", &headers, &made).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    assert!(made.body.contains("/device/enrol#"));
    let body = "csrf=forged&person=ana";
    let forged = call(&server, "POST", "/device/invite", &headers, body).await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    assert!(!forged.body.contains("/device/enrol#"));
    let again = format!("href=\"{path}\"");
    assert!(forged.body.contains(&again), "{}", forged.body);
    let (tv, _) = sign_in(&server, VIEWER, PHONE, true).await;
    let viewer = call(&server, "GET", path, &[("cookie", &tv)], "").await;
    assert_eq!(viewer.status, StatusCode::FORBIDDEN);
    let sessions = call(&server, "GET", "/sessions", &[("cookie", &tv)], "").await;
    let body = format!("csrf={}&person=ana", csrf_in(&sessions.body));
    let headers = [FORM, ("cookie", tv.as_str())];
    let refused = call(&server, "POST", "/device/invite", &headers, &body).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert!(!refused.body.contains("/device/enrol#"));

    // With the operator's token it is made; a program that redeems it is
    // the person themselves, not a program of theirs.
    let made = invite(OPERATOR.into(), ana).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    assert_eq!(made.headers["cache-control"], "no-store");
    let url = made.json()["url"].as_str().unwrap().to_string();
    let ticket = url.split_once('#').unwrap().1;
    let redeemed = call(
        &server,
        "POST",
        ENROL,
        &[("content-type", "application/json")],
        &serde_json::json!({ "ticket": ticket }).to_string(),
    )
    .await;
    assert_eq!(redeemed.status, StatusCode::OK, "{}", redeemed.body);
    assert_eq!(redeemed.json()["name"], "ana");
    assert_eq!(redeemed.json()["role"], "member");
}

// ------------------------- what a program approved from a device reads

/// An inbox and a photo library that are `person`'s.
struct Theirs(&'static str);

#[paapeos_core::async_trait]
impl paapeos_core::messages::InboxProvider for Theirs {
    fn id(&self) -> String {
        "chat".into()
    }
    fn name(&self) -> String {
        "Matrix".into()
    }
    fn person(&self) -> String {
        self.0.into()
    }
    async fn inbox(&self) -> ProviderResult<paapeos_core::messages::Inbox> {
        Ok(paapeos_core::messages::Inbox {
            conversations: Vec::new(),
        })
    }
    async fn thread(&self, _: &str) -> ProviderResult<paapeos_core::messages::Thread> {
        Err(paapeos_core::ports::ProviderError::NotFound("none".into()))
    }
    async fn mark_read(&self, _: &str, _: &str) -> ProviderResult<()> {
        Ok(())
    }
    async fn reply(&self, _: &str, _: &str) -> ProviderResult<String> {
        Ok("$new".into())
    }
}

#[paapeos_core::async_trait]
impl paapeos_core::studio::photos::PhotoLibrary for Theirs {
    async fn counts(&self) -> ProviderResult<paapeos_core::studio::photos::PhotoCounts> {
        Ok(paapeos_core::studio::photos::PhotoCounts {
            photos: 41,
            videos: 1,
        })
    }
    async fn recent(&self, _: usize) -> ProviderResult<Vec<paapeos_core::studio::photos::Photo>> {
        Ok(Vec::new())
    }
    async fn albums(&self) -> ProviderResult<Vec<paapeos_core::studio::photos::Album>> {
        Ok(Vec::new())
    }
    async fn search(
        &self,
        _: &str,
        _: usize,
    ) -> ProviderResult<Vec<paapeos_core::studio::photos::Photo>> {
        Ok(Vec::new())
    }
    async fn thumbnail(&self, _: &str) -> ProviderResult<paapeos_core::studio::photos::Thumbnail> {
        Err(paapeos_core::ports::ProviderError::NotFound("none".into()))
    }
}

/// An inbox and a photo library, both `person`'s.
fn belongings(person: &'static str) -> Providers {
    Providers {
        inboxes: vec![Sourced::new("chat", Arc::new(Theirs(person)))],
        photos: vec![paapeos_core::studio::photos::PhotoAccount {
            service: "photos".into(),
            name: "Immich".into(),
            person: person.into(),
            library: Arc::new(Theirs(person)),
        }],
        ..Providers::default()
    }
}

async fn read_as(server: &Router, program: &str, path: &str) -> Value {
    let answer = call(server, "GET", path, &[("authorization", program)], "").await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    answer.json()
}

async fn inboxes_of(server: &Router, program: &str) -> usize {
    read_as(server, program, "/api/v1/messages").await["inboxes"]
        .as_array()
        .unwrap()
        .len()
}

async fn libraries_of(server: &Router, program: &str) -> usize {
    read_as(server, program, "/api/v1/studio/photos").await["libraries"]
        .as_array()
        .unwrap()
        .len()
}

#[tokio::test]
async fn a_program_reads_what_was_ticked_and_nothing_else_until_its_approver_goes() {
    let store = Arc::new(MemoryStore::default());
    let router = server_with_providers(&store, true, &both_tokens(), belongings("phone"));
    let (phone, _) = sign_in(&router, OPERATOR, PHONE, true).await;

    // Offered for a program, nothing ticked; never for a browser.
    for (kind, offered) in [("program", true), ("browser", false)] {
        let user_code = if offered {
            let code = ask_for_a_code(&router, "laptop").await;
            code["user_code"].as_str().unwrap().to_string()
        } else {
            let codes = codes_of(&router, &bo_asks(&router, "").await).await;
            codes.split(' ').next().unwrap().to_string()
        };
        let page = call(
            &router,
            "GET",
            &format!("/device?code={user_code}&change=on"),
            &[("cookie", &phone)],
            "",
        )
        .await;
        for own in ["messages", "photos", "study", "files", "apps"] {
            let field = format!("name=\"reads_{own}\"");
            assert_eq!(page.body.contains(&field), offered, "{kind} {own}");
        }
        assert!(
            !page
                .body
                .contains("type=\"checkbox\" name=\"reads_messages\" value=\"on\" checked"),
            "{}",
            page.body
        );
    }

    let reader = approve_a_program(&router, &phone, "viewer", "&reads_messages=on").await;
    let plain = approve_a_program(&router, &phone, "viewer", "").await;
    assert_eq!(inboxes_of(&router, &reader).await, 1);
    assert_eq!(libraries_of(&router, &reader).await, 0);
    assert_eq!(inboxes_of(&router, &plain).await, 0);
    assert_eq!(libraries_of(&router, &plain).await, 0);

    // The devices list says what it reads, and the log who granted it.
    let devices = call(
        &router,
        "GET",
        "/api/v1/sessions",
        &[("cookie", &phone)],
        "",
    )
    .await
    .json();
    let reads: Vec<&Value> = devices["sessions"]["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|session| &session["reads"])
        .filter(|reads| !reads.as_array().unwrap().is_empty())
        .collect();
    assert_eq!(reads, [&serde_json::json!(["messages"])]);
    let page = call(&router, "GET", "/sessions", &[("cookie", &phone)], "").await;
    assert!(page.body.contains("Reads phone"), "{}", page.body);
    let audit = AuditLog::recent(store.as_ref(), 100).await.unwrap();
    assert!(audit.iter().any(|event| event.action == "device.approve"
        && event.target.ends_with("reading phone's messages")));

    // The approver's token leaves the configuration: so do its programs.
    let after = server_with_providers(
        &store,
        true,
        &auth_toml(&[("tv", "viewer", VIEWER)]),
        belongings("phone"),
    );
    let gone = call(
        &after,
        "GET",
        "/api/v1/messages",
        &[("authorization", &reader)],
        "",
    )
    .await;
    assert_eq!(gone.status, StatusCode::UNAUTHORIZED, "{}", gone.body);
}

#[tokio::test]
async fn the_api_grants_only_the_approvers_own_to_their_own_program() {
    let store = Arc::new(MemoryStore::default());
    let router = server_with_people_and(
        &store,
        "[people.ana]\nrole = \"member\"\n",
        belongings("phone"),
    )
    .await;
    let code = ask_for_a_code(&router, "laptop").await;
    let user_code = code["user_code"].as_str().unwrap();
    for body in [
        serde_json::json!({"code": user_code, "reads": ["diary"]}),
        serde_json::json!({"code": user_code, "person": "ana", "reads": ["messages"]}),
    ] {
        let refused = device_post(&router, "/api/v1/device/approve", OPERATOR, body).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    }
    let approved = device_post(
        &router,
        "/api/v1/device/approve",
        OPERATOR,
        serde_json::json!({"code": user_code, "reads": ["messages"]}),
    )
    .await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    let collected = poll(&router, code["device_code"].as_str().unwrap()).await;
    let program = format!(
        "Bearer {}",
        collected.json()["access_token"].as_str().unwrap()
    );
    assert_eq!(inboxes_of(&router, &program).await, 1);
    assert_eq!(libraries_of(&router, &program).await, 0);
}

#[tokio::test]
async fn a_member_let_in_grants_their_own_program_their_messages() {
    let store = Arc::new(MemoryStore::default());
    let router = server_with_people_and(
        &store,
        "[people.ana]\nrole = \"member\"\n",
        belongings("ana"),
    )
    .await;
    let invited = device_post(
        &router,
        "/api/v1/device/invite",
        OPERATOR,
        serde_json::json!({"person": "ana"}),
    )
    .await;
    assert_eq!(invited.status, StatusCode::OK, "{}", invited.body);
    let url = invited.json()["url"].as_str().unwrap().to_string();
    let (_, ticket) = url.split_once('#').unwrap();
    let (ana, _) = press(&router, ticket)
        .await
        .cookie(auth::SESSION_COOKIE)
        .expect("ana signed in");
    // Her program is a program, though her device is herself: it reads
    // only what she ticks.
    let plain = approve_a_program(&router, &ana, "member", "").await;
    assert_eq!(inboxes_of(&router, &plain).await, 0);
    let reader = approve_a_program(&router, &ana, "member", "&reads_messages=on").await;
    assert_eq!(inboxes_of(&router, &reader).await, 1);
}

#[path = "clients_tests.rs"]
mod clients_tests;
#[path = "connecting_tests.rs"]
mod connecting_tests;
#[path = "gate_tests.rs"]
mod gate_tests;
#[path = "gate_ways_tests.rs"]
mod gate_ways_tests;
#[path = "home_tests.rs"]
mod home_tests;
#[path = "known_tests.rs"]
mod known_tests;
#[path = "openid_tests.rs"]
mod openid_tests;
#[path = "password_tests.rs"]
mod password_tests;
#[path = "second_factor_tests.rs"]
mod second_factor_tests;
#[path = "two_steps_guard_tests.rs"]
mod two_steps_guard_tests;
#[path = "two_steps_tests.rs"]
mod two_steps_tests;
