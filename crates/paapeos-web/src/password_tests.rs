//! Signing in with a name and a password (ADR 89): who gets in, what
//! everybody else is told, and how a user comes to have one.

use super::gate_ways_tests::asked;
use super::*;
use paapeos_app::passwords::TRIES_PER_PLACE;
use paapeos_core::ports::SessionStore;

const NEAR: &str = "10.0.0.7:4000";
const KEY: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
const PEOPLE: &str = "[people.ana]\nrole = \"member\"\ndisplay = \"Ana Souza\"\n\
                      [people.bo]\nrole = \"operator\"\n";
const GOOD: &str = "a long walk home";

async fn lab(store: &Arc<MemoryStore>) -> Router {
    lab_and_its_requests(store).await.0
}

/// The same, with what holds the requests that wait.
async fn lab_and_its_requests(store: &Arc<MemoryStore>) -> (Router, Auth) {
    let mut held = None;
    let with = |auth: Auth| {
        let auth = auth
            .with_credentials(store.clone(), store.clone())
            .with_passwords(store.clone(), store.clone())
            .with_command(auth::ServerCommand {
                key: Some(KEY.to_string()),
                own_address: None,
                lines: vec![auth::CommandLine {
                    on: auth::Installation::Service,
                    line: "sudo paaped approve".to_string(),
                }],
            });
        held = Some(auth.clone());
        auth
    };
    let server = server_of(store, &both_tokens(), with, PEOPLE, Providers::default()).await;
    (server, held.unwrap())
}

/// The server's own command gives `user` the password `password`.
async fn give(server: &Router, user: &str, password: &str) -> Answer {
    let key = format!("Local {KEY}");
    let headers = [("authorization", key.as_str())];
    let body = serde_json::json!({"user": user, "password": password}).to_string();
    let path = "/local/v1/password";
    call_from(server, "127.0.0.1:5000", "POST", path, &headers, &body).await
}

/// The form of the sign-in page, sent from `peer`.
async fn types(server: &Router, peer: &str, name: &str, password: &str) -> Answer {
    let body = format!(
        "name={}&password={}&next=/&remember=on",
        crate::percent_encode(name),
        crate::percent_encode(password)
    );
    let headers = [FORM, SECURE_PAGE, ("user-agent", PHONE)];
    call_from(server, peer, "POST", "/login", &headers, &body).await
}

async fn page(server: &Router, path: &str, cookie: &str) -> Answer {
    let headers = [("cookie", cookie), SECURE_PAGE];
    call_from(server, NEAR, "GET", path, &headers, "").await
}

async fn program(server: &Router, name: &str, password: &str) -> Answer {
    let body = serde_json::json!({
        "name": name, "password": password, "device": "paapeOS Android",
    });
    let headers = [("content-type", "application/json"), HTTPS];
    let path = "/api/v1/session/password";
    call_from(server, NEAR, "POST", path, &headers, &body.to_string()).await
}

async fn announced(server: &Router) -> bool {
    let version = call(server, "GET", "/api/v1/version", &[], "").await.json();
    let features = version["features"].as_array().unwrap();
    features.contains(&"password".into())
}

#[tokio::test]
async fn a_name_and_a_password_open_a_session_with_no_other_device() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    sign_in(&server, OPERATOR, TV, true).await;
    // Nobody has one: nobody is asked for one.
    let before = page(&server, "/login", "").await.body;
    assert!(!before.contains("name=\"password\""), "{before}");
    assert!(!announced(&server).await);
    let given = give(&server, "ana", GOOD).await;
    assert_eq!(given.status, StatusCode::NO_CONTENT, "{}", given.body);
    assert!(announced(&server).await);
    let asked = page(&server, "/login", "").await.body;
    for part in [
        "name=\"name\"",
        "autocomplete=\"username\"",
        "name=\"password\"",
        "autocomplete=\"current-password\"",
        "href=\"/login?with=device\"",
    ] {
        assert!(asked.contains(part), "{part}: {asked}");
    }
    // The way of before is one step behind.
    let device = page(&server, "/login?with=device", "").await.body;
    assert!(device.contains("action=\"/login/device\""));
    assert!(!device.contains("name=\"password\""));
    // By the name people read, by the other one, whatever the case.
    for name in ["ana", "Ana Souza", " ANA "] {
        let entered = types(&server, NEAR, name, GOOD).await;
        assert_eq!(entered.status, StatusCode::SEE_OTHER, "{}", entered.body);
        let (cookie, set) = entered.cookie(auth::SESSION_COOKIE).expect("signed in");
        assert!(set.contains("Max-Age"), "remembered: {set}");
        let me = whoami(&server, ("cookie", &cookie)).await.json();
        assert_eq!(
            (&me["name"], &me["role"]),
            (&"ana".into(), &"member".into())
        );
        // Who has a password is not asked to choose one.
        assert!(!entered.location().contains("/password"), "{name}");
    }
    // The same after a restart.
    let again = lab(&store).await;
    assert!(!announced(&again).await);
    let settings: auth::AuthSettings = toml::from_str(&both_tokens()).unwrap();
    let after = Auth::from_settings(&settings)
        .unwrap()
        .with_sessions(store.clone(), store.clone(), true)
        .with_passwords(store.clone(), store.clone());
    assert!(!after.takes_passwords());
    after.remember_passwords().await;
    assert!(after.takes_passwords());
}

#[tokio::test]
async fn a_wrong_password_and_a_name_of_nobody_are_told_the_same() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    sign_in(&server, OPERATOR, TV, true).await;
    give(&server, "ana", GOOD).await;
    let mut said = Vec::new();
    // A wrong one, a user who has none, and nobody.
    for name in ["ana", "bo", "zed"] {
        let refused = types(&server, NEAR, name, "not this one").await;
        assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
        assert!(refused.cookie(auth::SESSION_COOKIE).is_none());
        assert!(refused.body.contains("Wrong name or password."));
        assert!(refused.body.contains(&format!("value=\"{name}\"")), "kept");
        assert!(!refused.body.contains("not this one"));
        said.push(refused.body.replace(&format!("value=\"{name}\""), ""));
        let program = program(&server, name, "not this one").await;
        assert_eq!(program.status, StatusCode::UNAUTHORIZED);
        assert_eq!(program.json()["error"], "wrong_password");
        said.push(program.body);
    }
    assert_eq!((&said[0], &said[1]), (&said[2], &said[3]));
    assert_eq!((&said[0], &said[1]), (&said[4], &said[5]));
    // Recorded, without what was typed.
    let audit = format!("{:?}", store.recent(50).await.unwrap());
    assert!(audit.contains("sign-in from"), "{audit}");
    assert!(!audit.contains("not this one") && !audit.contains("zed"));
}

#[tokio::test]
async fn too_many_attempts_wait_and_the_page_says_how_long() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    sign_in(&server, OPERATOR, TV, true).await;
    give(&server, "ana", GOOD).await;
    for _ in 0..TRIES_PER_PLACE {
        types(&server, NEAR, "ana", "not this one").await;
    }
    let refused = types(&server, NEAR, "ana", GOOD).await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(refused.headers.contains_key(header::RETRY_AFTER));
    assert!(
        refused
            .body
            .contains("Too many attempts. Try again in 10 min."),
        "{}",
        refused.body
    );
    let refused = program(&server, "ana", GOOD).await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
    let body = refused.json();
    assert_eq!(body["error"], "too_many_attempts");
    assert!(body["retry_after"].as_u64().unwrap() > 500, "{body}");
    // The rest of the network goes on.
    let other = types(&server, "10.0.0.8:4000", "ana", GOOD).await;
    assert_eq!(other.status, StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn a_program_gets_a_credential_of_its_own() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let none = program(&server, "ana", GOOD).await;
    assert_eq!(none.status, StatusCode::NOT_FOUND);
    assert_eq!(none.json()["error"], "not_offered");
    give(&server, "ana", GOOD).await;
    let answer = program(&server, "Ana Souza", GOOD).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    assert_eq!(answer.headers["cache-control"], "no-store");
    let credential = answer.json();
    assert_eq!(credential["name"], "ana");
    let bearer = format!("Bearer {}", credential["access_token"].as_str().unwrap());
    let me = whoami(&server, ("authorization", &bearer)).await.json();
    assert_eq!(
        (&me["name"], &me["role"]),
        (&"ana".into(), &"member".into())
    );
    let listed = call(
        &server,
        "GET",
        "/api/v1/sessions",
        &[("authorization", &bearer)],
        "",
    )
    .await;
    assert!(listed.body.contains("paapeOS Android"), "{}", listed.body);
    let bad = call(&server, "POST", "/api/v1/session/password", &[HTTPS], "{}").await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn whoever_was_let_in_chooses_a_password_and_needs_nobody_after() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let bearer = format!("Bearer {OPERATOR}");
    let headers = [
        ("content-type", "application/json"),
        ("authorization", bearer.as_str()),
    ];
    let whom = serde_json::json!({"person": "bo"}).to_string();
    let invited = call_from(&server, OPERATOR_AT, "POST", INVITE, &headers, &whom).await;
    let url = invited.json()["url"].as_str().unwrap().to_string();
    let pressed = press(&server, url.split_once('#').unwrap().1).await;
    assert_eq!(pressed.status, StatusCode::SEE_OTHER, "{}", pressed.body);
    assert_eq!(pressed.location(), "/password?next=/&sent=1");
    let (cookie, _) = pressed.cookie(auth::SESSION_COOKIE).unwrap();
    let asked = page(&server, "/password?next=/", &cookie).await.body;
    assert!(asked.contains("Create password"), "{asked}");
    assert!(asked.contains("Not now") && !asked.contains("name=\"current\""));
    assert!(asked.contains("autocomplete=\"new-password\""));
    let csrf = csrf_in(&asked);
    let save = |password: &'static str, csrf: String| {
        let (server, cookie) = (server.clone(), cookie.clone());
        async move {
            let headers = [("cookie", cookie.as_str()), FORM, SECURE_PAGE];
            let body = format!(
                "csrf={csrf}&next=/&password={}",
                crate::percent_encode(password)
            );
            call_from(&server, NEAR, "POST", "/password", &headers, &body).await
        }
    };
    let forged = save(GOOD, "0".repeat(64)).await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    for (password, why) in [
        ("short", "At least 8 characters."),
        ("password123", "This password is too common."),
    ] {
        let refused = save(password, csrf.clone()).await;
        assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(refused.body.contains(why), "{}", refused.body);
        assert!(!refused.body.contains(&format!("value=\"{password}\"")));
    }
    let saved = save(GOOD, csrf).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    assert_eq!(saved.location(), "/");
    // On another device, alone.
    let entered = types(&server, "10.0.0.9:4000", "bo", GOOD).await;
    assert_eq!(entered.status, StatusCode::SEE_OTHER, "{}", entered.body);
    let audit = store.recent(50).await.unwrap();
    assert!(audit
        .iter()
        .any(|event| event.action == "password.set" && event.actor == "bo"));
    assert!(!format!("{audit:?}").contains(GOOD));
}

#[tokio::test]
async fn another_password_is_taken_after_the_one_they_have() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    let entered = types(&server, NEAR, "ana", GOOD).await;
    let (cookie, _) = entered.cookie(auth::SESSION_COOKIE).unwrap();
    // Signed in just now: who forgot it and came in some other way is not
    // asked for what they do not know.
    let fresh = page(&server, "/password", &cookie).await.body;
    assert!(fresh.contains("Change password") && !fresh.contains("name=\"current\""));
    // An hour later it is asked.
    let mut record = store.sessions().await.unwrap().remove(0);
    let at = record.version;
    record.created_at -= 3_600;
    record.version += 1;
    assert!(store.save(&record, Some(at)).await.unwrap());
    let later = page(&server, "/password", &cookie).await.body;
    assert!(later.contains("name=\"current\""), "{later}");
    let csrf = csrf_in(&later);
    let change = |current: &'static str| {
        let (server, cookie, csrf) = (server.clone(), cookie.clone(), csrf.clone());
        async move {
            let headers = [("cookie", cookie.as_str()), FORM, SECURE_PAGE];
            let body = format!(
                "csrf={csrf}&current={}&password={}",
                crate::percent_encode(current),
                crate::percent_encode("another long walk")
            );
            call_from(&server, NEAR, "POST", "/password", &headers, &body).await
        }
    };
    let refused = change("not this one").await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(refused.body.contains("The current password is wrong."));
    let kept = types(&server, NEAR, "ana", GOOD).await;
    assert_eq!(kept.status, StatusCode::SEE_OTHER, "nothing was changed");
    assert_eq!(change(GOOD).await.status, StatusCode::SEE_OTHER);
    let old = types(&server, NEAR, "ana", GOOD).await;
    assert_eq!(old.status, StatusCode::UNAUTHORIZED);
    let new = types(&server, NEAR, "ana", "another long walk").await;
    assert_eq!(new.status, StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn only_a_user_signed_in_themselves_chooses_one() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let nobody = page(&server, "/password", "").await;
    assert_eq!(nobody.location(), "/login?next=/password");
    // A token, whoever holds it, is not a user at a browser.
    let bearer = format!("Bearer {OPERATOR}");
    let by_token = call(
        &server,
        "GET",
        "/password",
        &[("authorization", &bearer)],
        "",
    )
    .await;
    assert_eq!(by_token.status, StatusCode::SEE_OTHER);
    // The command's words for what it cannot do.
    assert_eq!(give(&server, "zed", GOOD).await.status, StatusCode::GONE);
    let short = give(&server, "ana", "short").await;
    assert_eq!(short.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(short.body, "a password has at least 8 characters");
}

/// Another device may be out of reach; the password never is.
#[tokio::test]
async fn whoever_waits_in_vain_is_offered_the_name_and_the_password_first() {
    let store = Arc::new(MemoryStore::default());
    let (server, auth) = lab_and_its_requests(&store).await;
    sign_in(&server, OPERATOR, TV, true).await;
    give(&server, "ana", GOOD).await;
    let first = "class=\"button primary\" href=\"/login?name=Ana&amp;next=/apps\"";
    // Nobody answered for a minute, and then for five.
    for (ago, title, again) in [
        (70, "Waiting for approval", "Notify again"),
        (301, "Request expired", "Request again"),
    ] {
        let waits = asked(&auth, "Ana", false, ago).await;
        let shown = page(&server, "/login/device", &waits).await.body;
        for part in [title, again, first, "href=\"/login?with=server&amp;next"] {
            assert!(shown.contains(part), "{part}: {shown}");
        }
        assert_eq!(shown.matches("button primary").count(), 1, "{shown}");
        assert!(shown.find(first) < shown.find(again), "{shown}");
    }
    // Loaded again, as a phone does with a tab it had put away, the page of
    // the one that ended asks for them.
    let again = page(&server, "/login/device", "").await.body;
    assert!(again.contains("name=\"password\""), "{again}");
    // Somebody is there to approve, and then nobody is: only the server is
    // offered then.
    let (device, by_server) = ("href=\"/login?with=device\"", "href=\"/login?with=server\"");
    let shown = page(&server, "/login", "").await.body;
    assert!(shown.contains(device) && !shown.contains(by_server));
    for record in store.sessions().await.unwrap() {
        assert!(SessionStore::remove(&*store, &record.id).await.is_ok());
    }
    let shown = page(&server, "/login", "").await.body;
    assert!(shown.contains(by_server) && !shown.contains(device));
    // The name goes along, and where the person was going.
    let asks = page(&server, "/login?name=Ana&next=%2Fapps", "").await.body;
    for part in ["name=\"password\"", "value=\"Ana\"", "value=\"/apps\""] {
        assert!(asks.contains(part), "{part}: {asks}");
    }
}

#[tokio::test]
async fn a_request_is_withdrawn_when_its_browser_came_in_by_itself() {
    let store = Arc::new(MemoryStore::default());
    let (server, auth) = lab_and_its_requests(&store).await;
    sign_in(&server, OPERATOR, TV, true).await;
    give(&server, "bo", GOOD).await;
    let bo = Principal {
        name: "bo".into(),
        role: Role::Operator,
    };
    let password = format!("name=bo&password={}", crate::percent_encode(GOOD));
    for body in [password, format!("token={OPERATOR}")] {
        let waits = asked(&auth, "bo", false, 70).await;
        assert_eq!(auth.waiting_for(Some(&bo)).await.len(), 1);
        let headers = [("cookie", waits.as_str()), FORM, SECURE_PAGE];
        let entered = call_from(&server, NEAR, "POST", "/login", &headers, &body).await;
        assert_eq!(entered.status, StatusCode::SEE_OTHER, "{}", entered.body);
        assert!(entered.cookie(auth::SESSION_COOKIE).is_some());
        // Or the home it opens would ask them to approve themselves.
        assert!(auth.waiting_for(Some(&bo)).await.is_empty(), "{body}");
        let (_, gone) = entered.cookie(auth::DEVICE_LOGIN_COOKIE).unwrap();
        assert!(gone.contains("Max-Age=0"), "{gone}");
    }
}

/// `paaped password` on a server where no administrator ever came.
#[tokio::test]
async fn a_new_server_asks_for_a_password_that_somebody_has() {
    let store = Arc::new(MemoryStore::default());
    let (server, auth) = lab_and_its_requests(&store).await;
    let setup = page(&server, "/login", "").await.body;
    assert!(setup.contains("Initial setup"), "{setup}");
    give(&server, "bo", GOOD).await;
    let waits = asked(&auth, "", false, 0).await;
    let asks = page(&server, "/login", &waits).await;
    assert_eq!(asks.status, StatusCode::OK, "{}", asks.location());
    assert!(asks.body.contains("name=\"password\""), "{}", asks.body);
    // Nobody is there to approve: the server's command is, and leads back.
    assert!(asks.body.contains("href=\"/login?with=server\""));
    assert!(!asks.body.contains("with=device"), "{}", asks.body);
    let setup = page(&server, "/login/device", &waits).await.body;
    assert!(setup.contains("sudo paaped approve"), "{setup}");
    assert!(setup.contains("href=\"/login?next=/apps\""), "{setup}");
    let entered = types(&server, NEAR, "bo", GOOD).await;
    assert_eq!(entered.status, StatusCode::SEE_OTHER, "{}", entered.body);
    assert!(!auth.in_setup(), "an administrator came");
}

/// The installed home opens on the home's own address, and not on `/`.
#[tokio::test]
async fn the_offer_of_a_password_comes_before_the_home_by_any_of_its_addresses() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    sign_in(&server, OPERATOR, TV, true).await;
    // Ana has no section here: her devices are her home.
    for (next, to) in [
        ("/", "/password?next=/sessions"),
        ("/sessions", "/password?next=/sessions"),
        ("/apps", "/apps"),
    ] {
        let headers = [FORM, SECURE_PAGE];
        let body = format!("name=Ana&next={next}");
        let asks = call_from(&server, NEAR, "POST", "/login/device", &headers, &body).await;
        let (waits, _) = asks.cookie(auth::DEVICE_LOGIN_COOKIE).unwrap();
        let shown = page(&server, "/login/device", &waits).await.body;
        let key = format!("Local {KEY}");
        let run = |route: &'static str, body: serde_json::Value| {
            let (server, key) = (server.clone(), key.clone());
            async move {
                let headers = [("authorization", key.as_str())];
                let path = format!("/local/v1/{route}");
                let body = body.to_string();
                call_from(&server, "127.0.0.1:5000", "POST", &path, &headers, &body).await
            }
        };
        let code = verification_in(&shown);
        let given = run("answer", serde_json::json!({ "code": code })).await;
        assert_eq!(given.status, StatusCode::OK, "{}", given.body);
        let id = given.json()["id"].clone();
        let let_in = run("approve", serde_json::json!({ "id": id, "user": "ana" })).await;
        assert!(let_in.status.is_success(), "{}", let_in.body);
        let enters = page(&server, "/login/device", &waits).await;
        assert!(enters.location().starts_with(to), "{}", enters.location());
    }
}
