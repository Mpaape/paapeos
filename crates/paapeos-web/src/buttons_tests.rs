//! The buttons of the household's screens (ADR 32), pressed as a browser
//! and the shell press them: a session, its CSRF token, the classic form
//! route and `POST /api/v1/commands`, through the action catalog. A study
//! deck is made, filled, reviewed one card at a time and removed; nothing
//! is done without the session's token, and another member's button does
//! nothing to someone else's deck.

use super::*;
use axum::body::Body;
use axum::http::Request;
use paapeos_app::Providers;
use paapeos_core::presentation::ui::{Command, Target};
use paapeos_store::MemoryStore;
use serde_json::{json, Value};
use std::time::Duration;
use tower::ServiceExt;

const ANA: &str = "paapeos_member-ana-0123456789abcdef";
const BO: &str = "paapeos_member-bo-0123456789abcdef";
const VIEWER: &str = "paapeos_viewer-token-0123456789abcdef";
const FORM: (&str, &str) = ("content-type", "application/x-www-form-urlencoded");

fn lab() -> (Router, Arc<MemoryStore>) {
    let raw = format!(
        "mode = \"token\"\n\
         [[tokens]]\nname = \"ana\"\nrole = \"member\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"bo\"\nrole = \"member\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"tv\"\nrole = \"viewer\"\nsha256 = \"{}\"\n",
        auth::hash_token(ANA),
        auth::hash_token(BO),
        auth::hash_token(VIEWER),
    );
    let settings: auth::AuthSettings = toml::from_str(&raw).unwrap();
    let store = Arc::new(MemoryStore::default());
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
        .with_audit(store.clone())
        .with_study(store.clone());
    let router = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&settings).unwrap().with_sessions(
            store.clone(),
            store.clone(),
            false,
        ),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    });
    (router, store)
}

struct Answer {
    status: StatusCode,
    location: String,
    body: String,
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
    let location = response
        .headers()
        .get(header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    Answer {
        status,
        location,
        body: String::from_utf8_lossy(&bytes).to_string(),
    }
}

/// A browser session of `token`: its cookie and its CSRF token.
async fn session(router: &Router, token: &str) -> (String, String) {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/login")
                .header(FORM.0, FORM.1)
                .body(Body::from(format!("token={token}&next=%2F")))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let cookie = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with(&format!("{}=", auth::SESSION_COOKIE)))
        .map(|value| value.split(';').next().unwrap().to_string())
        .expect("a session cookie");
    let page = call(router, "GET", "/sessions", &[("cookie", &cookie)], "").await;
    let start = page
        .body
        .find("name=\"csrf\" value=\"")
        .expect("a form with a CSRF token")
        + "name=\"csrf\" value=\"".len();
    (cookie, page.body[start..start + 64].to_string())
}

/// What a form of the page sends: the command, its CSRF token, its fields.
fn form(command: &Command, csrf: &str, fields: &[(&str, &str)]) -> String {
    let mut body = format!(
        "csrf={csrf}&command={}",
        crate::routes::query_value(&serde_json::to_string(command).unwrap())
    );
    for (name, value) in fields {
        body.push_str(&format!("&{name}={}", crate::routes::query_value(value)));
    }
    body
}

async fn decks(router: &Router, token: &str) -> Value {
    let answer = call(
        router,
        "GET",
        "/api/v1/study",
        &[("authorization", &format!("Bearer {token}"))],
        "",
    )
    .await;
    serde_json::from_str(&answer.body).unwrap_or(Value::Null)
}

async fn deck_cards(router: &Router, token: &str, deck: u64) -> Value {
    let answer = call(
        router,
        "GET",
        &format!("/api/v1/study/decks/{deck}/cards"),
        &[("authorization", &format!("Bearer {token}"))],
        "",
    )
    .await;
    serde_json::from_str(&answer.body).unwrap_or(Value::Null)
}

#[tokio::test]
async fn a_member_studies_with_buttons_and_nothing_goes_without_the_token() {
    let (router, _store) = lab();
    let (cookie, csrf) = session(&router, ANA).await;
    let with = [FORM, ("cookie", cookie.as_str())];

    // Without the session's token, nothing is made.
    let make = Command::call("study_new_deck", json!({}));
    let forged = call(
        &router,
        "POST",
        "/actions/command",
        &with,
        &form(&make, "forged", &[("name", "Birds")]),
    )
    .await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    assert_eq!(decks(&router, ANA).await["decks"], json!([]));

    // A field may not stand in for what the page itself sends.
    let other = serde_json::to_string(&Command::call("study_new_deck", json!({}))).unwrap();
    for again in [("command", other.as_str()), ("csrf", csrf.as_str())] {
        let twice = form(&make, &csrf, &[("name", "Birds"), again]);
        let answer = call(&router, "POST", "/actions/command", &with, &twice).await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{}", again.0);
    }
    let late = form(&make, "forged", &[("csrf", csrf.as_str())]);
    let answer = call(&router, "POST", "/actions/command", &with, &late).await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN, "the first is read");
    assert_eq!(decks(&router, ANA).await["decks"], json!([]));

    // The deck list's form makes one, and leads to it.
    let made = call(
        &router,
        "POST",
        "/actions/command",
        &with,
        &form(&make, &csrf, &[("name", "Birds")]),
    )
    .await;
    assert_eq!(made.status, StatusCode::SEE_OTHER, "{}", made.body);
    let deck = decks(&router, ANA).await["decks"][0]["deck"]["id"]
        .as_u64()
        .expect("a deck");

    // The deck's page offers a card to add; adding it goes back there.
    let page = call(
        &router,
        "GET",
        &format!("/study/decks/{deck}"),
        &[("cookie", cookie.as_str())],
        "",
    )
    .await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert!(page.body.contains("Add a card"), "{}", page.body);
    // A form is being typed in: the page does not reload over it.
    assert!(
        !page.body.contains("http-equiv=\"refresh\""),
        "{}",
        page.body
    );
    let add = Command::call("study_add", json!({ "deck": deck })).then(Target::StudyDeck { deck });
    let added = call(
        &router,
        "POST",
        "/actions/command",
        &with,
        &form(&add, &csrf, &[("front", "robin"), ("back", "a small bird")]),
    )
    .await;
    assert_eq!(added.status, StatusCode::SEE_OTHER, "{}", added.body);
    assert_eq!(added.location, format!("/study/decks/{deck}?said=done"));
    assert_eq!(made.location, added.location);

    // A review: the front first, never the answer, then the answer and
    // the grades, then the next card.
    let front = call(
        &router,
        "GET",
        &format!("/study/decks/{deck}/review"),
        &[("cookie", cookie.as_str())],
        "",
    )
    .await;
    assert!(
        front.body.contains("robin") && !front.body.contains("a small bird"),
        "{}",
        front.body
    );
    assert!(front
        .body
        .contains(&format!("/study/decks/{deck}/review?card=")));
    let card = decks(&router, ANA).await;
    assert_eq!(card["decks"][0]["due"], 1);
    let answer = call(
        &router,
        "GET",
        &format!("/study/decks/{deck}/review?card=1"),
        &[("cookie", cookie.as_str())],
        "",
    )
    .await;
    assert!(
        answer.body.contains("a small bird") && answer.body.contains("Easy"),
        "{}",
        answer.body
    );
    // The shell presses a grade through the API, with the token in a header.
    let grade = Command::call("study_review", json!({ "card": 1, "grade": "easy" }))
        .then(Target::StudyReview { deck, card: None });
    let pressed = call(
        &router,
        "POST",
        "/api/v1/commands",
        &[
            ("cookie", cookie.as_str()),
            ("x-csrf-token", csrf.as_str()),
            ("content-type", "application/json"),
            ("origin", "http://localhost"),
            ("host", "localhost"),
        ],
        &json!({ "command": grade }).to_string(),
    )
    .await;
    assert_eq!(pressed.status, StatusCode::OK, "{}", pressed.body);
    let pressed: Value = serde_json::from_str(&pressed.body).unwrap();
    assert_eq!(pressed["outcome"], "done");
    assert_eq!(pressed["target"]["kind"], "study_review");
    assert_eq!(decks(&router, ANA).await["decks"][0]["due"], 0);

    // Removing a deck is in a menu of its own: the list carries no such
    // button, and the menu asks first.
    let deck_page = call(
        &router,
        "GET",
        &format!("/study/decks/{deck}"),
        &[("cookie", cookie.as_str())],
        "",
    )
    .await;
    assert_eq!(deck_page.status, StatusCode::OK, "{}", deck_page.body);
    assert!(
        !deck_page.body.contains("study_delete_deck")
            && !deck_page.body.contains("cannot be undone"),
        "{}",
        deck_page.body
    );
    assert!(
        deck_page
            .body
            .contains(&format!("/study/decks/{deck}/manage")),
        "{}",
        deck_page.body
    );
    let page = call(
        &router,
        "GET",
        &format!("/study/decks/{deck}/manage"),
        &[("cookie", cookie.as_str())],
        "",
    )
    .await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert!(page.body.contains("cannot be undone"), "{}", page.body);
    assert!(page.body.contains("study_delete_deck"), "{}", page.body);
    // A call that names no place knows the page it is on.
    assert!(
        page.body.contains(&format!(
            "name=\"_back\" value=\"/study/decks/{deck}/manage\""
        )),
        "{}",
        page.body
    );

    // A card opens on its front and back, changes without losing its
    // schedule, and removes itself after asking.
    let before = deck_cards(&router, ANA, deck).await;
    let card_id = before[0]["id"].as_u64().expect("a card");
    let schedule = before[0]["schedule"].clone();
    let card_page = call(
        &router,
        "GET",
        &format!("/study/decks/{deck}/cards/{card_id}"),
        &[("cookie", cookie.as_str())],
        "",
    )
    .await;
    assert_eq!(card_page.status, StatusCode::OK, "{}", card_page.body);
    assert!(
        card_page.body.contains("robin")
            && card_page.body.contains("a small bird")
            && card_page.body.contains("Edit")
            && card_page.body.contains("Remove"),
        "{}",
        card_page.body
    );
    assert!(
        card_page.body.contains("study_update_card")
            && card_page.body.contains("study_delete_card")
            && card_page.body.contains("Remove this card?"),
        "{}",
        card_page.body
    );
    let update =
        Command::call("study_update_card", json!({ "card": card_id })).then(Target::StudyCard {
            deck,
            card: card_id,
        });
    let changed = call(
        &router,
        "POST",
        "/actions/command",
        &with,
        &form(
            &update,
            &csrf,
            &[("front", "robin!"), ("back", "a red bird")],
        ),
    )
    .await;
    assert_eq!(changed.status, StatusCode::SEE_OTHER, "{}", changed.body);
    assert_eq!(
        changed.location,
        format!("/study/decks/{deck}/cards/{card_id}?said=done")
    );
    let after = deck_cards(&router, ANA, deck).await;
    assert_eq!(after[0]["front"], json!("robin!"));
    assert_eq!(after[0]["back"], json!("a red bird"));
    assert_eq!(after[0]["schedule"], schedule);
    let remove_card = Command::call("study_delete_card", json!({ "card": card_id }))
        .confirmed("Remove?")
        .then(Target::StudyDeck { deck });
    let deleted_card = call(
        &router,
        "POST",
        "/actions/command",
        &with,
        &form(&remove_card, &csrf, &[]),
    )
    .await;
    assert_eq!(
        deleted_card.status,
        StatusCode::SEE_OTHER,
        "{}",
        deleted_card.body
    );
    assert_eq!(
        deleted_card.location,
        format!("/study/decks/{deck}?said=done")
    );
    assert!(deck_cards(&router, ANA, deck)
        .await
        .as_array()
        .unwrap()
        .is_empty());

    // bo's button on ana's deck does nothing to it.
    let (bo_cookie, bo_csrf) = session(&router, BO).await;
    let remove = Command::call("study_delete_deck", json!({ "deck": deck })).confirmed("Remove?");
    let refused = call(
        &router,
        "POST",
        "/actions/command",
        &[FORM, ("cookie", bo_cookie.as_str())],
        &form(&remove, &bo_csrf, &[]),
    )
    .await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND, "{}", refused.body);
    let theirs = call(
        &router,
        "GET",
        &format!("/study/decks/{deck}"),
        &[("cookie", bo_cookie.as_str())],
        "",
    )
    .await;
    assert_eq!(theirs.status, StatusCode::NOT_FOUND);
    assert!(!theirs.body.contains("robin") && !theirs.body.contains("Birds"));
    assert_eq!(
        decks(&router, ANA).await["decks"].as_array().unwrap().len(),
        1
    );

    // ana removes it.
    let removed = call(
        &router,
        "POST",
        "/actions/command",
        &with,
        &form(&remove, &csrf, &[]),
    )
    .await;
    assert_eq!(removed.status, StatusCode::OK, "{}", removed.body);
    // Sent from a page, a call that names no place goes back to it; an
    // address of somewhere else is not taken.
    for (sent, status, location) in [
        ("%2Foutbox", StatusCode::SEE_OTHER, "/outbox?said=done"),
        ("%2F%2Fevil.example", StatusCode::OK, ""),
        ("https%3A%2F%2Fevil.example", StatusCode::OK, ""),
    ] {
        let again = call(
            &router,
            "POST",
            "/actions/command",
            &with,
            &form(&make, &csrf, &[("name", "Trees")]),
        )
        .await;
        let new = again.location.trim_end_matches("?said=done");
        let new: u64 = new.rsplit('/').next().unwrap().parse().unwrap();
        let remove =
            Command::call("study_delete_deck", json!({ "deck": new })).confirmed("Remove?");
        let mut body = form(&remove, &csrf, &[]);
        body.push_str(&format!("&_back={sent}"));
        let went = call(&router, "POST", "/actions/command", &with, &body).await;
        assert_eq!(went.status, status, "{sent}: {}", went.body);
        assert_eq!(went.location, location, "{sent}");
    }
    assert_eq!(decks(&router, ANA).await["decks"], json!([]));
}

#[tokio::test]
async fn the_outbox_is_a_page_for_readers_of_the_lab_only() {
    let (router, _store) = lab();
    let viewer = call(
        &router,
        "GET",
        "/outbox",
        &[("authorization", &format!("Bearer {VIEWER}"))],
        "",
    )
    .await;
    assert_eq!(viewer.status, StatusCode::OK);
    assert!(viewer.body.contains("[comms]"), "says how to turn it on");
    let screen = call(
        &router,
        "GET",
        "/api/v1/comms/outbox/ui?state=dead",
        &[("authorization", &format!("Bearer {VIEWER}"))],
        "",
    )
    .await;
    assert_eq!(screen.status, StatusCode::OK, "{}", screen.body);
    for path in ["/outbox", "/api/v1/comms/outbox/ui"] {
        let member = call(
            &router,
            "GET",
            path,
            &[("authorization", &format!("Bearer {ANA}"))],
            "",
        )
        .await;
        assert_eq!(member.status, StatusCode::FORBIDDEN, "{path}");
    }
}

#[tokio::test]
async fn a_member_reads_the_code_of_a_text_and_no_cache_keeps_it() {
    let (router, _store) = lab();
    let (cookie, csrf) = session(&router, ANA).await;
    let headers = [
        ("cookie", cookie.as_str()),
        ("x-csrf-token", csrf.as_str()),
        ("content-type", "application/json"),
    ];
    let drawn = call(&router, "POST", "/api/v1/qr", &headers, r#"{"text":"abc"}"#).await;
    assert_eq!(drawn.status, StatusCode::OK, "{}", drawn.body);
    let code: Value = serde_json::from_str(&drawn.body).unwrap();
    // The smallest code is 21 modules, with four of margin on each side.
    assert_eq!(code["side"], 29);
    assert!(code["path"].as_str().unwrap().starts_with("M4,4h1v1h-1z"));
    let long = serde_json::json!({ "text": "x".repeat(2048) }).to_string();
    let refused = call(&router, "POST", "/api/v1/qr", &headers, &long).await;
    assert_eq!(refused.status, StatusCode::PAYLOAD_TOO_LARGE);
    let forged = call(
        &router,
        "POST",
        "/api/v1/qr",
        &[("cookie", cookie.as_str())],
        r#"{"text":"abc"}"#,
    )
    .await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    let nobody = call(&router, "POST", "/api/v1/qr", &[], r#"{"text":"abc"}"#).await;
    assert_eq!(nobody.status, StatusCode::UNAUTHORIZED);
}

/// A proxy with one route, whose allow-list can be written, or cannot.
#[derive(Default)]
struct Proxy {
    writes: std::sync::Mutex<usize>,
}

#[paapeos_core::async_trait]
impl paapeos_core::exposure::reach::PublishedRoutes for Proxy {
    async fn published(
        &self,
    ) -> paapeos_core::ports::ProviderResult<paapeos_core::exposure::reach::Published> {
        use paapeos_core::exposure::reach::{Published, Route, RouteKind};
        Ok(Published {
            routes: vec![Route {
                source: String::new(),
                kind: RouteKind::Proxy,
                name: "player".into(),
                hosts: vec!["player.home.example.org".into()],
                service: None,
                addresses: vec!["192.0.2.30".into()],
                backends: vec![],
                public: None,
                sign_in: None,
                allow_list: vec![],
                client_address: Some(true),
                asks: Vec::new(),
                sign_in_by: None,
                tls: None,
                may_take: Vec::new(),
                partial: false,
            }],
            ..Published::default()
        })
    }
}

#[paapeos_core::async_trait]
impl paapeos_core::exposure::enforce::ReachEnforcer for Proxy {
    async fn plan(
        &self,
        target: &paapeos_core::exposure::enforce::Target,
    ) -> paapeos_core::ports::ProviderResult<paapeos_core::exposure::enforce::Plan> {
        use paapeos_core::exposure::enforce::{Change, Plan};
        Ok(Plan {
            service: target.service.clone(),
            reach: target.reach,
            changes: vec![Change {
                object: "Route player".into(),
                before: Some("allow = [\"0.0.0.0/0\"]".into()),
                after: Some("# paapeOS\nallow = [\"192.0.2.0/24\"]\u{202e}<b>".into()),
            }],
            refusal: None,
            cut_off: vec!["198.51.100.0/24".into()],
            until_reload: true,
        })
    }
    async fn apply(
        &self,
        _: &paapeos_core::exposure::enforce::Plan,
    ) -> paapeos_core::ports::ProviderResult<()> {
        *self.writes.lock().unwrap() += 1;
        Err(paapeos_core::ports::ProviderError::Invalid(
            "the proxy said the list is full".into(),
        ))
    }
    async fn undo(
        &self,
        _: &paapeos_core::exposure::enforce::Plan,
    ) -> paapeos_core::ports::ProviderResult<()> {
        Ok(())
    }
}

#[paapeos_core::async_trait]
impl paapeos_core::exposure::reach::PageProber for Proxy {
    async fn probe(&self, url: &str) -> paapeos_core::exposure::reach::PageProbe {
        paapeos_core::exposure::reach::PageProbe {
            url: url.into(),
            answers: true,
            status: Some(200),
            ..Default::default()
        }
    }
}

fn reach_lab() -> (Router, Arc<Proxy>) {
    use paapeos_core::exposure::enforce::ReachEnforcer;
    use paapeos_core::exposure::reach::PublishedRoutes;
    use paapeos_core::network::Source;
    let proxy = Arc::new(Proxy::default());
    let store = Arc::new(MemoryStore::default());
    let mut part = paapeos_app::security::SecurityPart::new(paapeos_core::exposure::Settings {
        house_networks: vec![paapeos_core::exposure::Network::parse("192.0.2.0/24").unwrap()],
        apply: true,
        ..Default::default()
    });
    part.prober = Some(proxy.clone());
    part.store = Some(store.clone());
    part.own_url = Some("https://paapeos.home.example.org".into());
    let providers = Providers {
        routes: vec![Source::new(
            "proxy",
            "Proxy",
            proxy.clone() as Arc<dyn PublishedRoutes>,
        )],
        enforcers: vec![Source::new(
            "proxy",
            "Proxy",
            proxy.clone() as Arc<dyn ReachEnforcer>,
        )],
        ..Providers::default()
    };
    let service = Service::new(providers, Vec::new(), Duration::from_millis(500))
        .with_services(vec![paapeos_core::service::ServiceInfo {
            place: None,
            id: "player".into(),
            name: "Player".into(),
            adapter: "web".into(),
            capabilities: vec![],
            modules: vec![],
            url: Some("https://player.home.example.org".into()),
            runs_on: None,
            health_url: None,
            url_is_page: true,
        }])
        .with_audit(store.clone())
        .with_security(part);
    let settings: auth::AuthSettings = toml::from_str(&format!(
        "mode = \"token\"\n[[tokens]]\nname = \"ana\"\nrole = \"operator\"\nsha256 = \"{}\"\n",
        auth::hash_token(ANA),
    ))
    .unwrap();
    let router = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&settings).unwrap().with_sessions(
            store.clone(),
            store.clone(),
            false,
        ),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    });
    (router, proxy)
}

/// "Show the change" shows it, on the classic page and through the API of
/// commands, in the reader's language, and writes nothing.
#[tokio::test]
async fn the_change_of_a_reach_is_shown_and_never_told_as_carried_out() {
    let (router, proxy) = reach_lab();
    let (cookie, csrf) = session(&router, ANA).await;
    let pt = ("accept-language", "pt-BR");
    let page = call(
        &router,
        "GET",
        "/security/services/player",
        &[("cookie", cookie.as_str()), pt],
        "",
    )
    .await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert!(page.body.contains("Mostrar a mudança"), "{}", page.body);
    assert!(
        page.body.contains("name=\"dry_run\" value=\"true\""),
        "{}",
        page.body
    );
    let show = Command::call("exposure_apply", json!({ "service": "player" }));
    let texts = |body: &str| {
        for text in [
            "Mudaria um objeto. Nada foi gravado.",
            "Dura até o proxy carregar de novo",
            "Route player",
            "0.0.0.0/0",
            "# paapeOS",
            "192.0.2.0/24",
            "Perde o acesso:",
            "198.51.100.0/24",
        ] {
            assert!(body.contains(text), "{text}: {body}");
        }
        assert!(!body.contains("A ação foi realizada."), "{body}");
        assert!(!body.contains('\u{202e}'), "{body}");
    };
    // As the page sends it, and as one drawn before the form was there did.
    for fields in [&[("dry_run", "true")][..], &[]] {
        let mut body = form(&show, &csrf, fields);
        body.push_str("&_back=%2Fsecurity%2Fservices%2Fplayer");
        let shown = call(
            &router,
            "POST",
            "/actions/command",
            &[FORM, ("cookie", cookie.as_str()), pt],
            &body,
        )
        .await;
        assert_eq!(shown.status, StatusCode::OK, "{}", shown.body);
        texts(&shown.body);
        assert!(!shown.body.contains("<b>"), "{}", shown.body);
        let fields: std::collections::BTreeMap<_, _> = fields.iter().copied().collect();
        let answer = call(
            &router,
            "POST",
            "/api/v1/commands",
            &[
                ("authorization", &format!("Bearer {ANA}")),
                ("content-type", "application/json"),
                pt,
            ],
            &json!({ "command": show, "fields": fields }).to_string(),
        )
        .await;
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
        texts(&answer.body);
    }
    assert_eq!(*proxy.writes.lock().unwrap(), 0);
}

/// A button that failed answers the screen that says why, instead of going
/// back to the page with "that did not work".
#[tokio::test]
async fn a_button_that_failed_says_why_on_the_page() {
    let (router, proxy) = reach_lab();
    let (cookie, csrf) = session(&router, ANA).await;
    let write = Command::call(
        "exposure_apply",
        json!({ "service": "player", "confirm": true }),
    );
    let mut body = form(&write, &csrf, &[]);
    body.push_str("&_back=%2Fsecurity%2Fservices%2Fplayer");
    let failed = call(
        &router,
        "POST",
        "/actions/command",
        &[FORM, ("cookie", cookie.as_str())],
        &body,
    )
    .await;
    assert_eq!(failed.status, StatusCode::BAD_GATEWAY, "{}", failed.body);
    assert_eq!(failed.location, "");
    assert!(
        failed.body.contains("the proxy said the list is full"),
        "{}",
        failed.body
    );
    assert_eq!(*proxy.writes.lock().unwrap(), 1);
}
