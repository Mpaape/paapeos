//! Signing in with a name and a password (ADR 89): who gets in, what
//! everybody else is told, and how a user comes to have one.

use super::gate_ways_tests::asked;
use super::home_tests::{asks, Home};
use super::*;
use paapeos_app::passwords::{TRIES_PER_PLACE, TRIES_PER_USER};
use paapeos_core::ports::SessionStore;

pub(super) const NEAR: &str = "10.0.0.7:4000";
pub(super) const KEY: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
const PEOPLE: &str = "[people.ana]\nrole = \"member\"\ndisplay = \"Ana Souza\"\n\
                      [people.bo]\nrole = \"operator\"\n";
pub(super) const GOOD: &str = "a long walk home";

pub(super) async fn lab(store: &Arc<MemoryStore>) -> Router {
    lab_and_its_requests(store).await.0
}

/// The same, with what holds the requests that wait.
pub(super) async fn lab_and_its_requests(store: &Arc<MemoryStore>) -> (Router, Auth) {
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
pub(super) async fn give(server: &Router, user: &str, password: &str) -> Answer {
    let key = format!("Local {KEY}");
    let headers = [("authorization", key.as_str())];
    let body = serde_json::json!({"user": user, "password": password}).to_string();
    let path = "/local/v1/password";
    call_from(server, "127.0.0.1:5000", "POST", path, &headers, &body).await
}

/// The form of the sign-in page, sent from `peer`.
pub(super) async fn types(server: &Router, peer: &str, name: &str, password: &str) -> Answer {
    let body = format!(
        "name={}&password={}&next=/&remember=on",
        crate::percent_encode(name),
        crate::percent_encode(password)
    );
    let headers = [FORM, SECURE_PAGE, ("user-agent", PHONE)];
    call_from(server, peer, "POST", "/login", &headers, &body).await
}

pub(super) async fn page(server: &Router, path: &str, cookie: &str) -> Answer {
    let headers = [("cookie", cookie), SECURE_PAGE];
    call_from(server, NEAR, "GET", path, &headers, "").await
}

pub(super) async fn program(server: &Router, name: &str, password: &str) -> Answer {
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
        // The address of an account fits, as in the applications.
        "maxlength=\"254\"",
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
    let people = |raw: &str| {
        let table = toml::from_str(raw).unwrap();
        after.set_roster(paapeos_core::roster::Roster::from_table(&table).unwrap());
    };
    people(PEOPLE);
    assert!(!after.takes_passwords());
    after.remember_passwords().await;
    assert!(after.takes_passwords());
    // Whose password it was is gone: nobody is asked for one.
    people("[people.bo]\nrole = \"operator\"\n");
    assert!(!after.takes_passwords());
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
        // The name is in its field, and goes along to another device.
        let other = format!("with=device&amp;name={name}");
        assert!(refused.body.contains(&other), "{}", refused.body);
        let field = format!("value=\"{name}\"");
        said.push(refused.body.replace(&field, "").replace(&other, ""));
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
    assert!(audit.contains("the name or the password is not right"));
    assert!(!audit.contains("the token is not valid"), "{audit}");
    assert!(!audit.contains("not this one") && !audit.contains("zed"));
}

/// A telephone's keyboard leaves a space after a word it completed or a text
/// that was pasted, and writes the first letter in the other case.
#[tokio::test]
async fn a_password_opens_as_a_telephone_s_keyboard_writes_it() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    sign_in(&server, OPERATOR, TV, true).await;
    give(&server, "ana", GOOD).await;
    let (first, rest) = GOOD.split_at(1);
    let other = match first == first.to_uppercase() {
        true => first.to_lowercase(),
        false => first.to_uppercase(),
    };
    for typed in [
        format!("{GOOD} "),
        format!("{other}{rest}"),
        format!(" {other}{rest} "),
    ] {
        let entered = types(&server, NEAR, "Ana ", &typed).await;
        assert_eq!(entered.status, StatusCode::SEE_OTHER, "{typed:?}");
        assert!(entered.cookie(auth::SESSION_COOKIE).is_some());
        assert_eq!(program(&server, "ana", &typed).await.status, StatusCode::OK);
    }
}

/// A password typed where a token goes: the page says where it belongs, and
/// only where somebody has one.
#[tokio::test]
async fn a_password_typed_as_a_token_is_told_where_it_goes() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    sign_in(&server, OPERATOR, TV, true).await;
    let as_a_token = || async {
        let body = format!("token={}&next=/", crate::percent_encode(GOOD));
        let headers = [FORM, SECURE_PAGE, ("user-agent", PHONE)];
        call_from(&server, NEAR, "POST", "/login", &headers, &body).await
    };
    let before = as_a_token().await;
    assert!(before.body.contains("Invalid token."), "{}", before.body);
    give(&server, "ana", GOOD).await;
    let refused = as_a_token().await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
    assert!(refused
        .body
        .contains("If it is your password, sign in with your name"));
    assert!(refused.body.contains("href=\"/login\""), "{}", refused.body);
    assert!(!refused.body.contains(GOOD));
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
    let json = [HTTPS, ("content-type", "application/json")];
    let bad = call(&server, "POST", "/api/v1/session/password", &json, "{}").await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
}

/// A page of another site sends a form without asking first, from the address
/// of whoever reads it: it is no attempt of theirs.
#[tokio::test]
async fn a_form_of_another_site_spends_no_attempt() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    let body = serde_json::json!({"name": "ana", "password": "not this one"}).to_string();
    for sent_as in [Some("text/plain"), Some(FORM.1), None] {
        for _ in 0..TRIES_PER_PLACE {
            let mut headers = vec![HTTPS, ("origin", "https://elsewhere.example")];
            headers.extend(sent_as.map(|kind| ("content-type", kind)));
            let path = "/api/v1/session/password";
            let refused = call_from(&server, NEAR, "POST", path, &headers, &body).await;
            assert_eq!(refused.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        }
    }
    let hers = program(&server, "ana", GOOD).await;
    assert_eq!(hers.status, StatusCode::OK, "{}", hers.body);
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
    let whom = serde_json::json!({"person": "ana"}).to_string();
    let invited = call_from(&server, OPERATOR_AT, "POST", INVITE, &headers, &whom).await;
    let url = invited.json()["url"].as_str().unwrap().to_string();
    let pressed = press(&server, url.split_once('#').unwrap().1).await;
    assert_eq!(pressed.status, StatusCode::SEE_OTHER, "{}", pressed.body);
    assert_eq!(pressed.location(), "/password?next=/sessions&sent=1");
    let (cookie, _) = pressed.cookie(auth::SESSION_COOKIE).unwrap();
    let asked = page(&server, "/password?next=/", &cookie).await.body;
    assert!(asked.contains("Create password"), "{asked}");
    assert!(asked.contains("Not now") && !asked.contains("name=\"current\""));
    assert!(asked.contains("autocomplete=\"new-password\""));
    // Which name goes with it, and the one rule, are read before typing; and
    // the page says what is too short itself, in its own language.
    for said in [
        "Use the name Ana Souza and this password to sign in on any device.",
        "New password · at least 8 characters",
    ] {
        assert!(asked.contains(said), "{said}: {asked}");
    }
    assert!(!asked.contains("minlength"), "{asked}");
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
    // On the way home, the question of the second factor (ADR 90), once.
    assert_eq!(saved.location(), "/second-factor?why=offer&next=/sessions");
    // On another device, alone.
    let entered = types(&server, "10.0.0.9:4000", "ana", GOOD).await;
    assert_eq!(entered.status, StatusCode::SEE_OTHER, "{}", entered.body);
    let audit = store.recent(50).await.unwrap();
    assert!(audit
        .iter()
        .any(|event| event.action == "password.set" && event.actor == "ana"));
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
    // A wrong password leaves the page as it was, with the same way beside.
    let refused = types(&server, NEAR, "ana", "not this one").await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
    assert!(
        refused.body.contains(by_server) && !refused.body.contains("with=device"),
        "{}",
        refused.body
    );
    // The name goes along, and where the person was going.
    let asks = page(&server, "/login?name=Ana&next=%2Fapps", "").await.body;
    for part in ["name=\"password\"", "value=\"Ana\"", "value=\"/apps\""] {
        assert!(asks.contains(part), "{part}: {asks}");
    }
}

/// Whoever typed a name and has no password does not type it again to ask
/// another device.
#[tokio::test]
async fn the_name_typed_goes_along_to_the_other_device() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    sign_in(&server, OPERATOR, TV, true).await;
    give(&server, "ana", GOOD).await;
    let refused = types(&server, NEAR, "Bo Lima", "not this one").await.body;
    let other = "href=\"/login?with=device&amp;name=Bo%20Lima\"";
    assert!(refused.contains(other), "{refused}");
    let asks = page(&server, "/login?with=device&name=Bo%20Lima", "")
        .await
        .body;
    assert!(asks.contains("action=\"/login/device\""), "{asks}");
    assert!(asks.contains("value=\"Bo Lima\""), "{asks}");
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

/// A browser that asked as `name` is let in by `home` with `how`: its
/// session, where it was sent, and the id that undoes it.
pub(super) async fn let_in(
    server: &Router,
    home: &Home<'_>,
    name: &str,
    how: Value,
) -> [String; 3] {
    let (waiting, code) = asks(server, &format!("name={name}")).await;
    let id = home.look().await["requests"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let mut body = how;
    body["answer"] = code.into();
    let given = home.answer(&id, body).await;
    assert_eq!(given.status, StatusCode::OK, "{}", given.body);
    let entered = page(server, "/login/device", &waiting).await;
    let (cookie, _) = entered.cookie(auth::SESSION_COOKIE).expect("signed in");
    [cookie, entered.location().to_string(), id]
}

/// What the page of the password and its form answer to `cookie`.
pub(super) async fn chooses(server: &Router, cookie: &str, fields: &str) -> (Answer, Answer) {
    let shown = page(server, "/password", cookie).await;
    let csrf = csrf_in(&page(server, "/sessions", cookie).await.body);
    let headers = [("cookie", cookie), FORM, SECURE_PAGE];
    let body = format!("csrf={csrf}&{fields}");
    let sent = call_from(server, NEAR, "POST", "/password", &headers, &body).await;
    (shown, sent)
}

/// A password signs in with all that its user may do. A device that was let
/// in with less, or that another one let in today to read the whole system,
/// would make itself more with one.
#[tokio::test]
async fn a_device_with_less_than_its_user_never_chooses_their_password() {
    let as_a_member = serde_json::json!({"user": "me", "role": "member"});
    let today = serde_json::json!({});
    for (why, how) in [("as a member", as_a_member), ("on its first day", today)] {
        // Neither the first one, nor another in the place of one they have.
        for has in [false, true] {
            let store = Arc::new(MemoryStore::default());
            let server = lab(&store).await;
            let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
            let home = Home::of(&server, &phone).await;
            if has {
                give(&server, "phone", "the one they have").await;
            }
            let [cookie, sent_to, _] = let_in(&server, &home, "phone", how.clone()).await;
            assert!(!sent_to.contains("/password"), "{why}: {sent_to}");
            let devices = page(&server, "/sessions", &cookie).await.body;
            assert!(!devices.contains("href=\"/password\""), "{why}");
            let new = "password=a+long+walk+home&current=a+long+walk+home";
            let (shown, sent) = chooses(&server, &cookie, new).await;
            assert_eq!(shown.status, StatusCode::SEE_OTHER, "{why}");
            assert_eq!(sent.status, StatusCode::SEE_OTHER, "{why}");
            let tried = types(&server, NEAR, "phone", GOOD).await;
            assert_eq!(tried.status, StatusCode::UNAUTHORIZED, "{why}");
            let kept = types(&server, NEAR, "phone", "the one they have").await;
            assert_eq!(kept.status == StatusCode::SEE_OTHER, has, "{why}");
        }
    }
}

/// Undoing an approval undoes the way in that its device made for itself.
#[tokio::test]
async fn an_undone_device_keeps_no_password_and_nothing_opened_with_it() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let home = Home::of(&server, &phone).await;
    give(&server, "bo", "the one of bo").await;
    let [ana, sent_to, id] = let_in(&server, &home, "ana", serde_json::json!({})).await;
    // A member is offered one on the first day: it is no more than they are.
    assert!(sent_to.starts_with("/password?next="), "{sent_to}");
    let (_, sent) = chooses(&server, &ana, "password=a+long+walk+home&next=/").await;
    assert_eq!(sent.status, StatusCode::SEE_OTHER, "{}", sent.body);
    // On that day another one asks for the one they have, however fresh.
    let (shown, sent) = chooses(&server, &ana, "password=another+long+walk").await;
    assert!(shown.body.contains("name=\"current\""), "{}", shown.body);
    assert_eq!(sent.status, StatusCode::UNPROCESSABLE_ENTITY);
    let elsewhere = types(&server, "10.0.0.9:4000", "ana", GOOD).await;
    let (elsewhere, _) = elsewhere.cookie(auth::SESSION_COOKIE).expect("in");
    let of_bo = types(&server, "10.0.0.9:4000", "bo", "the one of bo").await;
    let (of_bo, _) = of_bo.cookie(auth::SESSION_COOKIE).expect("in");

    let undo = format!("/api/v1/device/approvals/{id}/undo");
    let undone = home.ask("POST", &undo, serde_json::json!({})).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    for (cookie, status) in [
        (&ana, StatusCode::UNAUTHORIZED),
        (&elsewhere, StatusCode::UNAUTHORIZED),
        (&of_bo, StatusCode::OK),
        (&phone, StatusCode::OK),
    ] {
        assert_eq!(whoami(&server, ("cookie", cookie)).await.status, status);
    }
    let again = types(&server, NEAR, "ana", GOOD).await;
    assert_eq!(again.status, StatusCode::UNAUTHORIZED);
    let bo = types(&server, NEAR, "bo", "the one of bo").await;
    assert_eq!(bo.status, StatusCode::SEE_OTHER);
}

/// What was done to a user's password is told to them, in their language and
/// with where from, whoever did it; and to nobody else.
#[tokio::test]
async fn whoevers_password_changed_is_told_and_nobody_else() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let home = Home::of(&server, &phone).await;
    let told = |cookie: String, language: &'static str| {
        let server = server.clone();
        async move {
            let csrf = csrf_in(&page(&server, "/sessions", &cookie).await.body);
            let headers = [
                ("cookie", cookie.as_str()),
                ("x-csrf-token", csrf.as_str()),
                ("accept-language", language),
            ];
            let path = "/api/v1/notifications";
            let list = call(&server, "GET", path, &headers, "").await.json();
            let list = list["notifications"].as_array().unwrap().clone();
            let mine = list.iter().map(|one| &one["event"]);
            let mine = mine.filter(|event| event["kind"] == "password_changed");
            mine.map(|event| {
                let part = |key: &str| event[key].as_str().unwrap().to_string();
                format!("{}. {}", part("subject"), part("text"))
            })
            .collect::<Vec<_>>()
        }
    };
    let [ana, _, id] = let_in(&server, &home, "ana", serde_json::json!({})).await;
    let (_, sent) = chooses(&server, &ana, "password=a+long+walk+home").await;
    assert_eq!(sent.status, StatusCode::SEE_OTHER, "{}", sent.body);
    let here = "Senha criada. Em Dispositivo não identificado, de 10.0.0.7.";
    assert_eq!(told(ana.clone(), "pt-BR").await, [here]);
    // Another one, by the server's own command.
    give(&server, "ana", "another long walk").await;
    let there = "Password changed. With the server's command.";
    assert_eq!(told(ana.clone(), "en").await[0], there);

    // One that is taken back with the approval it came of.
    let sent = "current=another+long+walk&password=a+long+walk+home";
    let (_, sent) = chooses(&server, &ana, sent).await;
    assert_eq!(sent.status, StatusCode::SEE_OTHER, "{}", sent.body);
    let undo = format!("/api/v1/device/approvals/{id}/undo");
    let undone = home.ask("POST", &undo, serde_json::json!({})).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    let [again, _, _] = let_in(&server, &home, "ana", serde_json::json!({})).await;
    let said = told(again, "es").await;
    assert!(
        said[0].starts_with("Contraseña eliminada. phone deshizo el acceso"),
        "{said:?}"
    );
    assert_eq!(said.len(), 4);
    assert!(told(phone, "en").await.is_empty(), "hers alone");
}

/// Ten attempts from one address: the one of the connection, whatever a header
/// says, and the network of an IPv6 one.
#[tokio::test]
async fn an_address_is_the_connections_and_no_header_makes_it_another() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    for at in 0..TRIES_PER_PLACE {
        let peer = format!("[2001:db8:0:1::{at}]:4000");
        let written = format!("198.51.100.{at}");
        let headers = [FORM, SECURE_PAGE, ("x-forwarded-for", written.as_str())];
        let sent = "name=ana&password=not+this+one";
        let refused = call_from(&server, &peer, "POST", "/login", &headers, sent).await;
        assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
    }
    let more = types(&server, "[2001:db8:0:1::ff]:4000", "ana", GOOD).await;
    assert_eq!(more.status, StatusCode::TOO_MANY_REQUESTS);
    let elsewhere = types(&server, "[2001:db8:0:2::1]:4000", "ana", GOOD).await;
    assert_eq!(elsewhere.status, StatusCode::SEE_OTHER);
}

/// The answer is the same to the end: the limit of a user does not tell that
/// the name is somebody's.
#[tokio::test]
async fn the_limit_of_a_name_does_not_say_that_it_is_somebodys() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    let mut said = Vec::new();
    for (net, name) in ["ana", "zed"].into_iter().enumerate() {
        for at in 0..TRIES_PER_USER {
            let peer = format!("10.1.{net}.{at}:4000");
            types(&server, &peer, name, "not this one").await;
        }
        let peer = format!("10.2.{net}.1:4000");
        said.push(types(&server, &peer, name, "not this one").await.status);
    }
    assert_eq!(said[0], said[1]);
}

/// Fifteen minutes after signing in, the password they have is asked: by the
/// page, and of whatever is sent without it.
#[tokio::test]
async fn the_current_password_is_asked_a_quarter_of_an_hour_after_signing_in() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    let entered = types(&server, NEAR, "ana", GOOD).await;
    let (cookie, _) = entered.cookie(auth::SESSION_COOKIE).unwrap();
    let send = |csrf: String, password: &'static str| {
        let (server, cookie) = (server.clone(), cookie.clone());
        async move {
            let headers = [("cookie", cookie.as_str()), FORM, SECURE_PAGE];
            let password = crate::percent_encode(password);
            let sent = format!("csrf={csrf}&password={password}&next=//elsewhere.example/");
            call_from(&server, NEAR, "POST", "/password", &headers, &sent).await
        }
    };
    for (age, status, now) in [
        (14 * 60, StatusCode::SEE_OTHER, "another long walk"),
        (
            16 * 60,
            StatusCode::UNPROCESSABLE_ENTITY,
            "another long walk",
        ),
    ] {
        let mut record = store.sessions().await.unwrap().remove(0);
        record.created_at = paapeos_core::model::time::now_unix() - age;
        let at = record.version;
        assert!(store.save(&record, Some(at)).await.unwrap());
        let shown = page(&server, "/password", &cookie).await.body;
        let asked = status != StatusCode::SEE_OTHER;
        assert_eq!(shown.contains("name=\"current\""), asked, "{age}: {shown}");
        let password = if asked { "a third long walk" } else { now };
        let sent = send(csrf_in(&shown), password).await;
        assert_eq!(sent.status, status, "{age}: {}", sent.body);
        assert!(
            !sent.location().contains("elsewhere"),
            "{}",
            sent.location()
        );
        let entered = types(&server, NEAR, "ana", now).await;
        assert_eq!(entered.status, StatusCode::SEE_OTHER, "{age}");
        // Only the first session is looked at.
        for other in store.sessions().await.unwrap() {
            if other.id != record.id {
                store.remove(&other.id).await.unwrap();
            }
        }
    }
}

/// A program of hers, the token of an administrator and whoever is not at the
/// server set nobody's password.
#[tokio::test]
async fn only_the_user_and_the_servers_command_set_a_password() {
    const OTHER: &str = "another long walk";
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    let hers = program(&server, "ana", GOOD).await.json();
    let hers = format!("Bearer {}", hers["access_token"].as_str().unwrap());
    let owner = format!("Bearer {OPERATOR}");
    let typed = format!(
        "csrf=&current={}&password={}",
        crate::percent_encode(GOOD),
        crate::percent_encode(OTHER)
    );
    for bearer in [&hers, &owner] {
        let headers = [("authorization", bearer.as_str()), FORM];
        let refused = call_from(&server, NEAR, "POST", "/password", &headers, &typed).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    }
    let key = format!("Local {KEY}");
    let body = serde_json::json!({ "user": "ana", "password": OTHER }).to_string();
    for (peer, by) in [(NEAR, &key), ("127.0.0.1:5000", &owner)] {
        let headers = [("authorization", by.as_str())];
        let path = "/local/v1/password";
        let refused = call_from(&server, peer, "POST", path, &headers, &body).await;
        assert_eq!(refused.status, StatusCode::NOT_FOUND, "{peer}");
    }
    let kept = types(&server, NEAR, "ana", GOOD).await;
    assert_eq!(kept.status, StatusCode::SEE_OTHER, "the one she has");
}
