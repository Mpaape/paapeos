//! The ways in that stand beside the one a page is about (ADR 86): the
//! server's own command for whoever waits in vain, the token where there is
//! one, the name kept, and the page of a command that stays.

use super::*;
use paapeos_core::ports::NotificationStore;

const LOCAL: &str = "10.0.0.7:4000";
const OUTSIDE: &str = "203.0.113.9:4000";
const BY_SERVER: &str = "href=\"/login?with=server\"";
const BY_TOKEN: &str = "href=\"/login?with=token\"";
const NEW: &str = "mode = \"token\"\n";

/// A server with the line of its own command, and what holds its requests.
async fn gate(store: &Arc<MemoryStore>, raw: &str) -> (Router, Auth) {
    let mut held = None;
    let with = |auth: Auth| {
        let auth = auth.with_command(auth::ServerCommand {
            key: None,
            own_address: None,
            lines: vec![auth::CommandLine {
                on: auth::Installation::Service,
                line: "sudo paaped approve".to_string(),
            }],
        });
        held = Some(auth.clone());
        auth
    };
    let server = server_of(store, raw, with, "", Providers::default()).await;
    (server, held.unwrap())
}

async fn page(server: &Router, peer: &str, path: &str, cookie: &str) -> Answer {
    let headers = [("cookie", cookie), SECURE_PAGE];
    call_from(server, peer, "GET", path, &headers, "").await
}

/// A browser that asked `ago` seconds before now: its waiting cookie.
pub(super) async fn asked(auth: &Auth, name: &str, by_server: bool, ago: u64) -> String {
    let ask = auth::NewAsk {
        kind: paapeos_core::session::SessionKind::Browser,
        device: "Chrome \u{b7} Android".to_string(),
        from: "10.0.0.7".to_string(),
        place: "10.0.0.7".to_string(),
        inside: true,
        name: name.to_string(),
        by_server,
        marker: None,
    };
    let then = paapeos_core::model::time::now_unix() - ago;
    let code = auth.request_device(ask, then).await.unwrap();
    format!(
        "{}={}.{}.%2Fapps",
        auth::DEVICE_LOGIN_COOKIE,
        code.device_code,
        code.user_code.replace('-', "")
    )
}

/// The administrator's session is open somewhere, and their cookie is lost.
#[tokio::test]
async fn whoever_waits_in_vain_is_shown_the_servers_own_command() {
    let store = Arc::new(MemoryStore::default());
    let (server, auth) = gate(&store, &both_tokens()).await;
    sign_in(&server, OPERATOR, PHONE, true).await;
    let first = page(&server, LOCAL, "/login", "").await.body;
    assert!(first.contains("name=\"name\"") && first.contains(BY_SERVER));
    // Nobody answered for a minute, and then for five.
    let onward = "href=\"/login?with=server&amp;next=/apps\"";
    let quiet = asked(&auth, "Ana", false, 70).await;
    let shown = page(&server, LOCAL, "/login/device", &quiet).await.body;
    assert!(shown.contains("No answer so far.") && shown.contains(onward));
    assert!(shown.contains("name=\"cancel\""), "still there: {shown}");
    let over = asked(&auth, "Ana", false, 301).await;
    let shown = page(&server, LOCAL, "/login/device", &over).await.body;
    assert!(
        shown.contains("Request expired") && shown.contains(onward),
        "{shown}"
    );
    // The name is not typed twice.
    let kept = "<input type=\"hidden\" name=\"name\" value=\"Ana\">";
    assert!(shown.contains(kept), "{shown}");
    // How this server is run is said to the local networks alone.
    let outside = page(&server, OUTSIDE, "/login", "").await.body;
    assert!(!outside.contains("with=server"), "{outside}");
    let over = asked(&auth, "Ana", false, 301).await;
    let outside = page(&server, OUTSIDE, "/login/device", &over).await.body;
    assert!(outside.contains("Request expired") && !outside.contains("with=server"));
}

#[tokio::test]
async fn a_token_is_offered_where_the_configuration_has_one_and_nowhere_else() {
    let store = Arc::new(MemoryStore::default());
    let (with, auth) = gate(&store, &both_tokens()).await;
    // Nobody signed in since the token was made: the setup has it too.
    let setup = page(&with, LOCAL, "/login", "").await.body;
    assert!(setup.contains("Initial setup") && setup.contains(BY_TOKEN));
    let waits = asked(&auth, "", false, 0).await;
    let setup = page(&with, LOCAL, "/login/device", &waits).await.body;
    let link = "href=\"/login?with=token&amp;next=/apps\"";
    assert!(
        setup.contains("sudo paaped approve") && setup.contains(link),
        "{setup}"
    );

    let store = Arc::new(MemoryStore::default());
    let (without, auth) = gate(&store, NEW).await;
    let mut shown = vec![page(&without, LOCAL, "/login", "").await.body];
    auth.administrator_entered().await;
    shown.push(page(&without, LOCAL, "/login", "").await.body);
    shown.push(page(&without, OUTSIDE, "/login", "").await.body);
    let over = asked(&auth, "Ana", false, 301).await;
    shown.push(page(&without, LOCAL, "/login/device", &over).await.body);
    assert!(shown[3].contains("Request expired"));
    for shown in shown {
        assert!(!shown.contains("with=token"), "{shown}");
    }
}

#[tokio::test]
async fn the_page_of_a_command_stays_while_somebody_goes_to_run_it() {
    let store = Arc::new(MemoryStore::default());
    let (server, auth) = gate(&store, &both_tokens()).await;
    let told = || async { store.notifications("phone", true, 50).await.unwrap().len() };
    for by_server in [false, true] {
        if by_server {
            auth.administrator_entered().await;
        }
        let before = told().await;
        let old = asked(&auth, "", by_server, 301).await;
        let renewed = page(&server, LOCAL, "/login/device", &old).await;
        assert_eq!(renewed.location(), "/login/device", "{}", renewed.body);
        let (cookie, _) = renewed.cookie(auth::DEVICE_LOGIN_COOKIE).unwrap();
        assert_ne!(cookie, old);
        let shown = page(&server, LOCAL, "/login/device", &cookie).await.body;
        assert!(shown.contains("sudo paaped approve"), "{shown}");
        assert_eq!(verification_in(&shown).len(), 2);
        // Where the person was going is kept, and nobody is told again.
        assert!(cookie.ends_with("./apps"), "{cookie}");
        assert_eq!(told().await, before);
    }
    // A request made anew is told of.
    let headers = [FORM, SECURE_PAGE];
    let before = told().await;
    let (local, path) = ("10.0.0.9:4000", "/login/device");
    let asks = call_from(&server, local, "POST", path, &headers, "name=Ana").await;
    assert!(
        asks.location().starts_with("/login/device"),
        "{}",
        asks.body
    );
    assert_eq!(told().await, before + 1);
    // What was approved by a person ends as before.
    let old = asked(&auth, "Ana", false, 301).await;
    let over = page(&server, LOCAL, "/login/device", &old).await;
    assert!(over.body.contains("Request expired"), "{}", over.body);
}

#[tokio::test]
async fn a_browser_that_is_in_goes_home_from_the_sign_in_page() {
    let store = Arc::new(MemoryStore::default());
    let (server, _) = gate(&store, &both_tokens()).await;
    let (phone, _) = sign_in(&server, VIEWER, PHONE, true).await;
    let back = page(&server, LOCAL, "/login", &phone).await;
    assert_eq!((back.status, back.location()), (StatusCode::SEE_OTHER, "/"));
    // Somebody who came to prove who they are, or as another, is not sent.
    for path in ["/login?why=prove", "/login?as=other", "/login?with=token"] {
        let shown = page(&server, LOCAL, path, &phone).await;
        assert_eq!(shown.status, StatusCode::OK, "{path}");
    }
}

#[tokio::test]
async fn a_button_that_must_wait_says_for_how_long() {
    let store = Arc::new(MemoryStore::default());
    let (server, auth) = gate(&store, &both_tokens()).await;
    sign_in(&server, OPERATOR, PHONE, true).await;
    let headers = [FORM, SECURE_PAGE];
    let mut last = None;
    for _ in 0..6 {
        let answer = call_from(
            &server,
            LOCAL,
            "POST",
            "/login/device",
            &headers,
            "name=Ana",
        );
        last = Some(answer.await);
    }
    let last = last.unwrap();
    assert_eq!(last.status, StatusCode::TOO_MANY_REQUESTS, "{}", last.body);
    let after = last.body.split("data-after=\"").nth(1).expect("a wait");
    let seconds: u64 = after.split('"').next().unwrap().parse().unwrap();
    assert!((1..=60).contains(&seconds), "{seconds}");
    // An answer that came is no wait.
    let store = Arc::new(MemoryStore::default());
    let (server, auth) = gate(&store, &both_tokens()).await;
    sign_in(&server, OPERATOR, PHONE, true).await;
    let over = asked(&auth, "Ana", false, 301).await;
    let shown = page(&server, LOCAL, "/login/device", &over).await.body;
    assert!(!shown.contains("data-after"));
}
