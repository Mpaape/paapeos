//! The second factor of a user (ADR 90): the code after the password, who
//! turns it on and off and from where, and what ends with what.

use super::home_tests::Home;
use super::password_tests::{give, lab, lab_and_its_requests, let_in, program, types};
use super::password_tests::{page, GOOD, KEY, NEAR};
use super::*;
use paapeos_app::second_factor::SIGN_IN_TRIES;
use paapeos_core::model::AuditEvent;
use paapeos_core::ports::StateStore;
use totp_rs::Totp;

const KEPT: &str = "second-factor/ana";

/// The telephone of a user, with their authenticator app and what they wrote
/// down.
pub(super) struct Phone {
    app: Totp,
    key: String,
    pub(super) recovery: Vec<String>,
}

impl Phone {
    /// The code it shows now. The step before it is forgotten first: each is
    /// good once, and a test does not wait half a minute.
    pub(super) async fn shows(&self, store: &MemoryStore) -> String {
        let kept = store.get(KEPT).await.unwrap().unwrap();
        let mut kept: Value = serde_json::from_slice(&kept).unwrap();
        kept["last_step"] = 0.into();
        store.put(KEPT, kept.to_string().into()).await.unwrap();
        self.app.generate(time::now_unix()).to_string()
    }
}

pub(super) async fn send(server: &Router, cookie: &str, path: &str, fields: &str) -> Answer {
    let headers = [("cookie", cookie), FORM, SECURE_PAGE, ("user-agent", PHONE)];
    call_from(server, NEAR, "POST", path, &headers, fields).await
}

/// One step of the page that turns it on and off, for the browser of `cookie`.
pub(super) async fn step(server: &Router, cookie: &str, fields: &str) -> Answer {
    let csrf = csrf_in(&page(server, "/sessions", cookie).await.body);
    let fields = format!("csrf={csrf}&{fields}");
    send(server, cookie, "/second-factor", &fields).await
}

pub(super) fn password_step(password: &str) -> String {
    format!("step=password&password={}", crate::percent_encode(password))
}

/// The address that the page of the key opens an authenticator app with.
pub(super) fn address_in(shown: &str) -> String {
    let from = shown.find("otpauth://").expect("an address for the app");
    let end = shown[from..].find('"').unwrap();
    shown[from..from + end].replace("&amp;", "&")
}

/// Turns the second factor of whoever holds `cookie` on.
pub(super) async fn turns_on(server: &Router, cookie: &str, password: &str) -> Phone {
    let asked = step(server, cookie, &password_step(password)).await;
    assert_eq!(asked.location(), "/second-factor", "{}", asked.body);
    let shown = page(server, "/second-factor", cookie).await.body;
    let address = address_in(&shown);
    let app = Totp::from_url(&address).unwrap();
    let code = app.generate(time::now_unix()).to_string();
    let on = step(server, cookie, &format!("step=on&code={code}")).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.body);
    let key = address.split("secret=").nth(1).unwrap();
    Phone {
        app,
        key: key.split('&').next().unwrap().to_string(),
        recovery: recovery_in(&on.body),
    }
}

pub(super) fn recovery_in(shown: &str) -> Vec<String> {
    let list = shown.split("<ul class=\"kept\">").nth(1);
    let list = list.expect("the recovery codes").split("</ul>").next();
    let codes: Vec<String> = list
        .unwrap()
        .split("<li>")
        .skip(1)
        .map(|one| one.trim_end_matches("</li>").to_string())
        .collect();
    assert_eq!(codes.len(), 10, "{shown}");
    codes
}

/// Ana, signed in with her password, and her telephone with it on.
async fn ana_with_it(server: &Router) -> (String, Phone) {
    let given = give(server, "ana", GOOD).await;
    assert_eq!(given.status, StatusCode::NO_CONTENT, "{}", given.body);
    let entered = types(server, NEAR, "ana", GOOD).await;
    let (cookie, _) = entered.cookie(auth::SESSION_COOKIE).expect("signed in");
    let phone = turns_on(server, &cookie, GOOD).await;
    (cookie, phone)
}

/// The password alone: the cookie of the sign-in that waits for a code.
async fn waits(server: &Router) -> String {
    let asks = types(server, NEAR, "ana", GOOD).await;
    assert_eq!(asks.status, StatusCode::SEE_OTHER, "{}", asks.body);
    assert_eq!(asks.location(), "/login/code?sent=1");
    assert!(
        asks.cookie(auth::SESSION_COOKIE).is_none(),
        "no session yet"
    );
    let (cookie, set) = asks.cookie(auth::CODE_COOKIE).expect("it waits");
    for part in ["__Host-", "HttpOnly", "Secure", "SameSite=Strict"] {
        assert!(set.contains(part), "{part}: {set}");
    }
    cookie
}

async fn api(server: &Router, body: Value) -> Answer {
    let headers = [("content-type", "application/json"), HTTPS];
    let path = "/api/v1/session/code";
    call_from(server, NEAR, "POST", path, &headers, &body.to_string()).await
}

#[tokio::test]
async fn the_code_of_the_app_is_asked_after_the_password_and_no_session_before() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let (_, phone) = ana_with_it(&server).await;
    let sessions = store.sessions().await.unwrap().len();
    let body = format!(
        "name=ana&password={}&next=/apps&remember=on",
        crate::percent_encode(GOOD)
    );
    let asks = send(&server, "", "/login", &body).await;
    assert_eq!(asks.location(), "/login/code?sent=1");
    let (cookie, _) = asks.cookie(auth::CODE_COOKIE).unwrap();
    let marked = page(&server, "/login/code?sent=1", &cookie).await;
    assert_eq!(marked.location(), "/login/code");
    let shown = page(&server, "/login/code", &cookie).await;
    assert_eq!(shown.status, StatusCode::OK);
    assert_eq!(shown.headers["cache-control"], "no-store");
    for part in [
        "Two-step verification",
        "Code from the authenticator app",
        "inputmode=\"numeric\"",
        "autocomplete=\"one-time-code\"",
        "href=\"/login/code?with=recovery\"",
    ] {
        assert!(shown.body.contains(part), "{part}: {}", shown.body);
    }
    // The cookie of the wait opens nothing.
    let ticket = cookie.split_once('=').unwrap().1;
    for cookie in [cookie.clone(), format!("{}={ticket}", auth::SESSION_COOKIE)] {
        let who = whoami(&server, ("cookie", &cookie)).await;
        assert_eq!(who.status, StatusCode::UNAUTHORIZED);
    }
    let wrong = send(&server, &cookie, "/login/code", "code=BCDF-GHJK").await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert!(wrong
        .body
        .contains("Wrong code. Type the one the app shows now."));
    assert!(wrong.cookie(auth::SESSION_COOKIE).is_none());
    assert_eq!(store.sessions().await.unwrap().len(), sessions);
    // Another site cannot send it.
    let code = phone.shows(&store).await;
    let field = format!("code={}+{}", &code[..3], &code[3..]);
    let headers = [
        ("cookie", cookie.as_str()),
        FORM,
        ("sec-fetch-site", "cross-site"),
    ];
    let elsewhere = call_from(&server, NEAR, "POST", "/login/code", &headers, &field).await;
    assert_eq!(elsewhere.status, StatusCode::FORBIDDEN);
    let entered = send(&server, &cookie, "/login/code", &field).await;
    assert_eq!(entered.status, StatusCode::SEE_OTHER, "{}", entered.body);
    assert_eq!(entered.location(), "/apps?sent=1");
    let (session, set) = entered.cookie(auth::SESSION_COOKIE).expect("signed in");
    assert!(set.contains("Max-Age"), "remembered: {set}");
    let me = whoami(&server, ("cookie", &session)).await.json();
    assert_eq!(me["name"], "ana");
    let (_, gone) = entered.cookie(auth::CODE_COOKIE).unwrap();
    assert!(gone.contains("Max-Age=0"), "{gone}");
    // The same code, and the same sign-in, are spent.
    let again = send(&server, &cookie, "/login/code", &field).await;
    assert_eq!(again.status, StatusCode::UNAUTHORIZED);
    assert!(again.body.contains("The sign-in was not completed."));
    let other = waits(&server).await;
    let spent = send(&server, &other, "/login/code", &field).await;
    assert_eq!(spent.status, StatusCode::UNAUTHORIZED);
}

/// Nobody learns from the first page who has a second factor.
#[tokio::test]
async fn a_wrong_password_is_answered_the_same_with_and_without_it() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    ana_with_it(&server).await;
    give(&server, "bo", GOOD).await;
    let mut said = Vec::new();
    for name in ["ana", "bo", "zed"] {
        let refused = types(&server, NEAR, name, "not this one").await;
        assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
        assert!(refused.cookie(auth::CODE_COOKIE).is_none());
        let page = refused.body.replace(&format!("value=\"{name}\""), "");
        let page = page.replace(&format!("name={name}"), "");
        let program = program(&server, name, "not this one").await;
        said.push((page, program.status, program.body));
    }
    assert!(said[0] == said[1] && said[1] == said[2], "{said:?}");
}

#[tokio::test]
async fn five_wrong_codes_and_the_password_is_typed_again() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let (_, phone) = ana_with_it(&server).await;
    let cookie = waits(&server).await;
    for _ in 1..SIGN_IN_TRIES {
        let wrong = send(
            &server,
            &cookie,
            "/login/code",
            "code=BCDFGHJK&with=recovery",
        )
        .await;
        assert!(wrong.body.contains("Wrong code, or one already used."));
        // The page of a recovery code stays the one of a recovery code.
        assert!(
            wrong.body.contains("href=\"/login/code\""),
            "{}",
            wrong.body
        );
    }
    let last = send(&server, &cookie, "/login/code", "code=BCDFGHJK").await;
    assert_eq!(last.status, StatusCode::UNAUTHORIZED);
    // The first page again, with the name in its field.
    for part in [
        "The sign-in was not completed.",
        "name=\"password\"",
        "value=\"ana\"",
    ] {
        assert!(last.body.contains(part), "{part}: {}", last.body);
    }
    let code = format!("code={}", phone.shows(&store).await);
    let late = send(&server, &cookie, "/login/code", &code).await;
    assert!(late.cookie(auth::SESSION_COOKIE).is_none(), "it is over");
    // They count with the passwords: one, five codes, and four more.
    for _ in 0..4 {
        types(&server, NEAR, "ana", "not this one").await;
    }
    let refused = types(&server, NEAR, "ana", GOOD).await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
    let audit = format!("{:?}", store.recent(50).await.unwrap());
    assert!(audit.contains("the password is right, and the code after it is not"));
}

/// Whoever has the password and guesses the code is held by the limit of
/// their address, with a new sign-in for every five codes too.
#[tokio::test]
async fn the_right_password_forgets_no_attempt_before_its_code() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let (_, phone) = ana_with_it(&server).await;
    let first = waits(&server).await;
    for _ in 0..SIGN_IN_TRIES {
        send(&server, &first, "/login/code", "code=BCDFGHJK").await;
    }
    let second = waits(&server).await;
    for _ in 0..3 {
        send(&server, &second, "/login/code", "code=BCDFGHJK").await;
    }
    let code = format!("code={}", phone.shows(&store).await);
    let refused = send(&server, &second, "/login/code", &code).await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(refused.headers.contains_key(header::RETRY_AFTER));
    assert!(
        refused.body.contains("Too many attempts."),
        "{}",
        refused.body
    );
    assert!(refused.cookie(auth::SESSION_COOKIE).is_none());
}

#[tokio::test]
async fn a_recovery_code_signs_in_once_and_its_user_is_told() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let (_, phone) = ana_with_it(&server).await;
    let typed = format!("with=recovery&code={}", phone.recovery[3].to_lowercase());
    let cookie = waits(&server).await;
    let shown = page(&server, "/login/code?with=recovery", &cookie)
        .await
        .body;
    assert!(
        shown.contains("Recovery code") && !shown.contains("inputmode"),
        "{shown}"
    );
    let entered = send(&server, &cookie, "/login/code", &typed).await;
    let (session, _) = entered.cookie(auth::SESSION_COOKIE).expect("signed in");
    let again = waits(&server).await;
    let spent = send(&server, &again, "/login/code", &typed).await;
    assert_eq!(spent.status, StatusCode::UNAUTHORIZED);
    assert!(spent.cookie(auth::SESSION_COOKIE).is_none());
    let stands = page(&server, "/second-factor", &session).await.body;
    assert!(stands.contains("Turned on just now."), "{stands}");
    assert!(stands.contains("Recovery codes left: 9."), "{stands}");
    let said = told(&server, &session).await;
    assert!(said[0].starts_with("Recovery code used. On "), "{said:?}");
    assert!(said[0].ends_with("from 10.0.0.7."), "{said:?}");
    assert!(said[1].starts_with("Two-step verification turned on. "));
    let audit = store.recent(50).await.unwrap();
    let used = |event: &&AuditEvent| event.action == "second_factor.recovery_used";
    assert_eq!(audit.iter().filter(used).count(), 1);
}

/// What was done to the second factor of whoever holds `cookie`, as they are
/// told, the newest first.
async fn told(server: &Router, cookie: &str) -> Vec<String> {
    let csrf = csrf_in(&page(server, "/sessions", cookie).await.body);
    let headers = [("cookie", cookie), ("x-csrf-token", csrf.as_str())];
    let path = "/api/v1/notifications";
    let list = call(server, "GET", path, &headers, "").await.json();
    let list = list["notifications"].as_array().unwrap().clone();
    let events = list.iter().map(|one| &one["event"]);
    events
        .filter(|event| event["kind"] == "second_factor_changed")
        .map(|event| {
            let part = |key: &str| event[key].as_str().unwrap().to_string();
            format!("{}. {}", part("subject"), part("text"))
        })
        .collect()
}

/// Whoever typed no password in this session: another device let it in.
#[tokio::test]
async fn it_is_turned_on_by_the_password_and_the_first_code() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    let (operator, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let home = Home::of(&server, &operator).await;
    let [cookie, _, _] = let_in(&server, &home, "ana", serde_json::json!({})).await;
    let first = page(&server, "/second-factor", &cookie).await.body;
    assert!(first.contains("Type your password to go on."), "{first}");
    assert!(first.contains("name=\"password\"") && !first.contains("otpauth"));
    assert!(!first.contains("The paapeOS applications need version"));
    // The yes alone asks for the password: nobody typed it here.
    let yes = step(&server, &cookie, "step=begin").await;
    assert_eq!(yes.location(), "/second-factor");
    // Neither without the password, nor with a wrong one.
    let skipped = step(&server, &cookie, "step=on&code=123456").await;
    assert_eq!(skipped.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(skipped.body.contains("Type the password again."));
    let wrong = step(&server, &cookie, &password_step("not this one")).await;
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(wrong.body.contains("The password is wrong."));
    let forged = format!("csrf={}&{}", "0".repeat(64), password_step(GOOD));
    let forged = send(&server, &cookie, "/second-factor", &forged).await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    assert!(!page(&server, "/second-factor", &cookie)
        .await
        .body
        .contains("otpauth"));
    step(&server, &cookie, &password_step(GOOD)).await;
    let shown = page(&server, "/second-factor", &cookie).await.body;
    let address = address_in(&shown);
    assert!(
        address.starts_with("otpauth://totp/paapeOS:Ana%20Souza"),
        "{address}"
    );
    for part in [
        "class=\"qr\"",
        "data-send=\"",
        "Open in the authenticator app",
        // The field stays above the keyboard of a telephone.
        "interactive-widget=resizes-content",
        "autocomplete=\"one-time-code\"",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    let wrong = step(&server, &cookie, "step=on&code=BCDFGH").await;
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(address_in(&wrong.body), address, "the same key");
    // Nothing is on yet: the password alone signs in.
    let alone = types(&server, NEAR, "ana", GOOD).await;
    assert!(alone.cookie(auth::SESSION_COOKIE).is_some());
    let app = Totp::from_url(&address).unwrap();
    let code = format!("step=on&code={}", app.generate(time::now_unix()));
    let on = step(&server, &cookie, &code).await;
    recovery_in(&on.body);
    // The codes are shown this once, and the key never again.
    for again in [
        page(&server, "/second-factor", &cookie).await,
        step(&server, &cookie, &code).await,
    ] {
        for secret in recovery_in(&on.body) {
            assert!(!again.body.contains(&secret));
        }
        assert!(!again.body.contains("otpauth"));
    }
    waits(&server).await;
}

#[tokio::test]
async fn it_is_turned_off_by_the_password_and_a_code() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let (cookie, phone) = ana_with_it(&server).await;
    let off = |password: &str, code: &str| {
        let password = crate::percent_encode(password);
        format!("step=off&password={password}&code={code}")
    };
    let wrong = step(&server, &cookie, &off("not this one", &phone.recovery[0])).await;
    assert!(
        wrong.body.contains("The password is wrong."),
        "{}",
        wrong.body
    );
    let wrong = step(&server, &cookie, &off(GOOD, "BCDFGHJK")).await;
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);
    waits(&server).await;
    // The code was not looked at with a wrong password: it is good still.
    let done = step(&server, &cookie, &off(GOOD, &phone.recovery[0])).await;
    assert_eq!(done.status, StatusCode::SEE_OTHER, "{}", done.body);
    let entered = types(&server, NEAR, "ana", GOOD).await;
    assert!(entered.cookie(auth::SESSION_COOKIE).is_some(), "off");
    assert!(told(&server, &cookie).await[0].starts_with("Two-step verification turned off."));
    // And on again, with another key.
    let other = turns_on(&server, &cookie, GOOD).await;
    assert_ne!(other.key, phone.key);
}

/// The same rule as for the password: a session with all its user has, and
/// not one that another device let in today to read the whole system.
#[tokio::test]
async fn a_device_with_less_than_its_user_never_turns_it_on_or_off() {
    let as_a_member = serde_json::json!({"user": "me", "role": "member"});
    for (why, how, said) in [
        ("as a member", as_a_member, "less than your role"),
        (
            "on its first day",
            serde_json::json!({}),
            "On its first day a device does not change how you sign in.",
        ),
    ] {
        let store = Arc::new(MemoryStore::default());
        let server = lab(&store).await;
        let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
        let home = Home::of(&server, &phone).await;
        give(&server, "phone", GOOD).await;
        let [cookie, _, _] = let_in(&server, &home, "phone", how).await;
        let shown = page(&server, "/second-factor", &cookie).await;
        // Told, and never sent home without a word.
        assert_eq!(shown.status, StatusCode::OK, "{why}");
        for part in ["Not yet from this device", said, "value=\"prove\""] {
            assert!(shown.body.contains(part), "{why}: {part}: {}", shown.body);
        }
        for fields in [
            "step=begin".to_string(),
            password_step(GOOD),
            "step=on&code=123456".to_string(),
            format!("step=off&code=123456&{}", &password_step(GOOD)[14..]),
        ] {
            let sent = step(&server, &cookie, &fields).await;
            assert!(sent.body.contains("Not yet from this device"), "{why}");
            for secret in ["otpauth", "class=\"kept\""] {
                assert!(!sent.body.contains(secret), "{why}: {}", sent.body);
            }
        }
        let devices = page(&server, "/sessions", &cookie).await.body;
        assert!(!devices.contains("href=\"/second-factor\""), "{why}");
        assert!(store.keys("second-factor/").await.unwrap().is_empty());
    }
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let nobody = page(&server, "/second-factor", "").await;
    assert_eq!(nobody.location(), "/login?next=/second-factor");
}

/// On a telephone the page is opened in the application: its user turns it on
/// and off there with the password, as in a browser. No other program does.
#[tokio::test]
async fn an_application_of_its_user_turns_it_on_and_off() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    let hers = program(&server, "ana", GOOD).await.json();
    let bearer = format!("Bearer {}", hers["access_token"].as_str().unwrap());
    let owner = format!("Bearer {OPERATOR}");
    let ask = |bearer: String, method: &'static str, path: &'static str, fields: String| {
        let server = &server;
        async move {
            let headers = [("authorization", bearer.as_str()), FORM, HTTPS];
            call_from(server, NEAR, method, path, &headers, &fields).await
        }
    };
    let devices = ask(bearer.clone(), "GET", "/sessions", String::new()).await;
    assert!(devices.body.contains("href=\"/second-factor\""));
    assert!(
        !devices.body.contains("href=\"/password\""),
        "a page that takes nothing from an application"
    );
    let send = |fields: String| ask(bearer.clone(), "POST", "/second-factor", fields);
    let wrong = send(format!("csrf=&{}", password_step("not this one"))).await;
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);
    let asked = send(format!("csrf=&{}", password_step(GOOD))).await;
    assert_eq!(asked.location(), "/second-factor", "{}", asked.body);
    let shown = ask(bearer.clone(), "GET", "/second-factor", String::new()).await;
    let app = Totp::from_url(address_in(&shown.body)).unwrap();
    let code = app.generate(time::now_unix());
    // The key is this session's: nobody else is shown it, nor turns it on.
    let elsewhere = ask(
        owner,
        "POST",
        "/second-factor",
        format!("step=on&code={code}"),
    )
    .await;
    assert_ne!(elsewhere.status, StatusCode::OK);
    let on = send(format!("csrf=&step=on&code={code}")).await;
    let recovery = recovery_in(&on.body);
    assert!(on.body.contains("data-how=\"copy\""));
    assert!(!on.body.contains("data-keep"), "it saves no such file");
    waits(&server).await;
    let entered = types(&server, NEAR, "ana", GOOD).await;
    assert!(entered.cookie(auth::SESSION_COOKIE).is_none());
    let password = crate::percent_encode(GOOD);
    let off = format!("csrf=&step=off&password={password}&code={}", recovery[0]);
    let off = send(off).await;
    assert_eq!(off.status, StatusCode::SEE_OTHER, "{}", off.body);
    let entered = types(&server, NEAR, "ana", GOOD).await;
    let (cookie, _) = entered.cookie(auth::SESSION_COOKIE).expect("off");
    let told = told(&server, &cookie).await;
    assert!(told[0].contains("paapeOS Android"), "{told:?}");
}

#[tokio::test]
async fn an_undone_device_takes_the_second_factor_it_turned_on_with_it() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let (operator, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let home = Home::of(&server, &operator).await;
    give(&server, "ana", GOOD).await;
    let [ana, _, id] = let_in(&server, &home, "ana", serde_json::json!({})).await;
    // A password from before: only what came of the approval ends with it.
    turns_on(&server, &ana, GOOD).await;
    waits(&server).await;
    let undo = format!("/api/v1/device/approvals/{id}/undo");
    let undone = home.ask("POST", &undo, serde_json::json!({})).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    assert!(store.get(KEPT).await.unwrap().is_none());
    let entered = types(&server, NEAR, "ana", GOOD).await;
    let (cookie, _) = entered.cookie(auth::SESSION_COOKIE).expect("no code asked");
    let said = told(&server, &cookie).await;
    assert!(
        said[0].contains("undid the access of the device"),
        "{said:?}"
    );
}

/// The server's command, for who lost the telephone and the recovery codes.
#[tokio::test]
async fn the_server_s_command_turns_it_off() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let (cookie, _) = ana_with_it(&server).await;
    let key = format!("Local {KEY}");
    let command = |peer: &'static str, user: &'static str| {
        let (server, key) = (server.clone(), key.clone());
        async move {
            let headers = [("authorization", key.as_str())];
            let body = serde_json::json!({ "user": user }).to_string();
            let path = "/local/v1/second-factor";
            call_from(&server, peer, "POST", path, &headers, &body).await
        }
    };
    let here = "127.0.0.1:5000";
    assert_eq!(command(NEAR, "ana").await.status, StatusCode::NOT_FOUND);
    assert_eq!(command(here, "zed").await.status, StatusCode::GONE);
    let waiting = waits(&server).await;
    assert_eq!(command(here, "ana").await.json()["was_on"], true);
    assert_eq!(command(here, "ana").await.json()["was_on"], false);
    // A sign-in that waited for a code begins again, and needs none.
    let over = send(&server, &waiting, "/login/code", "code=123456").await;
    assert!(over.body.contains("The sign-in was not completed."));
    let entered = types(&server, NEAR, "ana", GOOD).await;
    assert!(entered.cookie(auth::SESSION_COOKIE).is_some());
    let said = told(&server, &cookie).await;
    assert_eq!(
        said[0],
        "Two-step verification turned off. With the server's command."
    );
    let audit = store.recent(50).await.unwrap();
    let off = |event: &&AuditEvent| event.action == "second_factor.off" && event.actor == "server";
    assert_eq!(audit.iter().filter(off).count(), 1);
}

#[tokio::test]
async fn a_program_sends_the_code_with_the_ticket_it_was_given() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let (_, phone) = ana_with_it(&server).await;
    let asks = program(&server, "ana", GOOD).await;
    assert_eq!(asks.status, StatusCode::UNAUTHORIZED);
    let asks = asks.json();
    assert_eq!(asks["error"], "second_factor");
    assert!(asks.get("access_token").is_none());
    let ticket = asks["ticket"].as_str().unwrap();
    let sent = |ticket: &str, code: &str| serde_json::json!({"ticket": ticket, "code": code});
    // The ticket is a program's: a browser does nothing with it, nor a
    // program with the one of a browser.
    let code = phone.shows(&store).await;
    let as_browser = format!("{}={ticket}", auth::CODE_COOKIE);
    let field = format!("code={code}");
    let browser = send(&server, &as_browser, "/login/code", &field).await;
    assert!(browser.cookie(auth::SESSION_COOKIE).is_none());
    let of_a_browser = waits(&server).await;
    let of_a_browser = of_a_browser.split_once('=').unwrap().1;
    for (ticket, code, error) in [
        (of_a_browser, code.as_str(), "sign_in_over"),
        ("nothing", code.as_str(), "sign_in_over"),
        (ticket, "BCDFGHJK", "wrong_code"),
    ] {
        let refused = api(&server, sent(ticket, code)).await;
        assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
        assert_eq!(refused.json()["error"], error);
    }
    let answer = api(&server, sent(ticket, &code)).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    assert_eq!(answer.headers["cache-control"], "no-store");
    let credential = answer.json();
    assert_eq!(credential["name"], "ana");
    let bearer = format!("Bearer {}", credential["access_token"].as_str().unwrap());
    let me = whoami(&server, ("authorization", &bearer)).await.json();
    assert_eq!(me["name"], "ana");
    let again = api(&server, sent(ticket, &code)).await;
    assert_eq!(again.json()["error"], "sign_in_over");
    // A form, which another site may send without asking, is no code.
    let headers = [FORM, HTTPS];
    let path = "/api/v1/session/code";
    let form = call_from(&server, NEAR, "POST", path, &headers, "ticket=x&code=1").await;
    assert_eq!(form.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let version = call(&server, "GET", "/api/v1/version", &[], "")
        .await
        .json();
    let features = version["features"].as_array().unwrap();
    assert!(features.contains(&"second_factor".into()), "{version}");
}

/// Another device, a token and the server's own command let a user in with
/// no code: the approver is in already, and a token is a program's.
#[tokio::test]
async fn a_device_that_is_let_in_is_asked_for_no_code() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    ana_with_it(&server).await;
    let (operator, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let home = Home::of(&server, &operator).await;
    let [cookie, _, _] = let_in(&server, &home, "ana", serde_json::json!({})).await;
    let me = whoami(&server, ("cookie", &cookie)).await.json();
    assert_eq!(me["name"], "ana");
}

/// Nobody comes in with the password alone because the server cannot read
/// whether a code is asked of them.
#[tokio::test]
async fn what_cannot_be_read_lets_nobody_in_without_a_code() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let (cookie, _) = ana_with_it(&server).await;
    store.put(KEPT, b"{".to_vec()).await.unwrap();
    let refused = types(&server, NEAR, "ana", GOOD).await;
    assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(refused.cookie(auth::SESSION_COOKIE).is_none());
    let program = program(&server, "ana", GOOD).await;
    assert_eq!(program.status, StatusCode::SERVICE_UNAVAILABLE);
    let shown = page(&server, "/second-factor", &cookie).await;
    assert_eq!(shown.status, StatusCode::SERVICE_UNAVAILABLE);
}

/// A password that was changed while its sign-in waited opens nothing.
#[tokio::test]
async fn a_password_changed_meanwhile_opens_nothing_with_a_right_code() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let (_, phone) = ana_with_it(&server).await;
    let cookie = waits(&server).await;
    give(&server, "ana", "another long walk").await;
    let code = format!("code={}", phone.shows(&store).await);
    let refused = send(&server, &cookie, "/login/code", &code).await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED, "{}", refused.body);
    assert!(refused.cookie(auth::SESSION_COOKIE).is_none());
    assert!(refused.body.contains("The sign-in was not completed."));
}

/// An application that does not know the answer says that the password is
/// wrong: the page names it before a code is asked of it.
#[tokio::test]
async fn an_application_too_old_to_ask_for_a_code_is_named() {
    let store = Arc::new(MemoryStore::default());
    let (server, _) = lab_and_its_requests(&store).await;
    give(&server, "ana", GOOD).await;
    let entered = types(&server, NEAR, "ana", GOOD).await;
    let (cookie, _) = entered.cookie(auth::SESSION_COOKIE).unwrap();
    let hers = program(&server, "ana", GOOD).await.json();
    let bearer = format!("Bearer {}", hers["access_token"].as_str().unwrap());
    for (agent, named) in [
        ("paapeos-client/0.18.1", true),
        ("paapeos-client/9.0.0", false),
    ] {
        let headers = [("authorization", bearer.as_str()), ("user-agent", agent)];
        call(&server, "GET", "/api/v1/whoami", &headers, "").await;
        let shown = page(&server, "/second-factor", &cookie).await.body;
        let said = "Update before you turn it on: paapeOS Android (0.18.1).";
        assert_eq!(shown.contains(said), named, "{agent}: {shown}");
    }
}

/// Neither the audit log nor the notices hold the key or a code.
#[tokio::test]
async fn no_key_and_no_code_is_in_what_is_recorded_or_told() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let (cookie, phone) = ana_with_it(&server).await;
    let waiting = waits(&server).await;
    let code = phone.shows(&store).await;
    let typed = format!("code={code}");
    send(&server, &waiting, "/login/code", &typed).await;
    let waiting = waits(&server).await;
    let typed = format!("code={}", phone.recovery[0]);
    send(&server, &waiting, "/login/code", &typed).await;
    let audit = format!("{:?}", store.recent(100).await.unwrap());
    assert!(audit.contains("second_factor.on"), "{audit}");
    let told = told(&server, &cookie).await.join(" ");
    let secrets = phone.recovery.iter().chain([&phone.key, &code]);
    for secret in secrets {
        assert!(!audit.contains(secret.as_str()) && !told.contains(secret.as_str()));
    }
}
