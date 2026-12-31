//! The path that turns the second factor on (ADR 90): who is offered it and
//! when, where the password is asked and where it is not, what whoever may
//! not yet is told, and where it ends.

use super::home_tests::Home;
use super::password_tests::{give, lab, let_in, page, program, types, GOOD, NEAR};
use super::second_factor_tests::{address_in, password_step, recovery_in, send, step};
use super::*;
use paapeos_core::ports::StateStore;
use totp_rs::Totp;

pub(super) const OFFER: &str = "/second-factor?why=offer&next=";

/// Where whoever signs in as `name` is sent, and their session.
pub(super) async fn enters(server: &Router, name: &str) -> (String, String) {
    let entered = types(server, NEAR, name, GOOD).await;
    assert_eq!(entered.status, StatusCode::SEE_OTHER, "{}", entered.body);
    let (cookie, _) = entered.cookie(auth::SESSION_COOKIE).expect("signed in");
    (cookie, entered.location().to_string())
}

/// The first code of the key that `cookie` is shown at `path`.
pub(super) async fn first_code(server: &Router, cookie: &str, path: &str) -> String {
    let shown = page(server, path, cookie).await;
    let app = Totp::from_url(address_in(&shown.body)).unwrap();
    app.generate(time::now_unix()).to_string()
}

async fn operator_s_home(server: &Router) -> String {
    sign_in(server, OPERATOR, PHONE, true).await.0
}

/// Right after signing in, one question; "Turn on now" leads to the key with
/// nothing typed again, and the end is where they were going.
#[tokio::test]
async fn whoever_signs_in_is_offered_it_and_types_the_password_once() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    let (cookie, to) = enters(&server, "ana").await;
    assert!(to.starts_with(OFFER) && to.ends_with("&sent=1"), "{to}");
    let home = to.strip_prefix(OFFER).unwrap().trim_end_matches("&sent=1");
    let home = home.to_string();
    let marked = page(&server, &to, &cookie).await;
    let offered = page(&server, marked.location(), &cookie).await;
    assert_eq!(offered.status, StatusCode::OK, "{}", offered.body);
    for part in [
        "Two-step verification",
        "a password that somebody else knows opens nothing",
        "value=\"begin\"",
        "Turn on now",
        "value=\"later\"",
        "Later: in Settings and in the control centre.",
    ] {
        assert!(offered.body.contains(part), "{part}: {}", offered.body);
    }
    assert!(!offered.body.contains("name=\"password\""));
    // Reading it makes no key and answers nothing.
    assert!(!page(&server, "/second-factor", &cookie)
        .await
        .body
        .contains("otpauth"));
    assert!(enters(&server, "ana").await.1.starts_with(OFFER));

    let yes = step(&server, &cookie, &format!("step=begin&next={home}")).await;
    let key = yes.location().to_string();
    assert_eq!(key, format!("/second-factor?next={home}"));
    let code = first_code(&server, &cookie, &key).await;
    let on = step(
        &server,
        &cookie,
        &format!("step=on&code={code}&next={home}"),
    )
    .await;
    recovery_in(&on.body);
    assert!(on.body.contains("Two-step verification is on"));
    let end = format!("href=\"{home}\" data-ends");
    assert!(on.body.contains(&end), "{end}: {}", on.body);
}

#[tokio::test]
async fn a_user_who_said_later_is_not_asked_again_anywhere() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    let (cookie, _) = enters(&server, "ana").await;
    let forged = send(&server, &cookie, "/second-factor", "step=later&csrf=0").await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    assert!(enters(&server, "ana").await.1.starts_with(OFFER));
    let later = step(&server, &cookie, "step=later&next=/sessions").await;
    assert_eq!(later.location(), "/sessions");
    // Nor in another browser, nor after a restart.
    let again = lab(&store).await;
    again_reads_passwords(&again).await;
    for server in [&server, &again] {
        let (cookie, to) = enters(server, "ana").await;
        assert!(!to.contains("second-factor"), "{to}");
        // It is there for who looks for it.
        let devices = page(server, "/sessions", &cookie).await.body;
        assert!(devices.contains("href=\"/second-factor\""));
        assert!(devices.contains("Off. Signing in asks for the password alone."));
    }
}

/// A server that started again knows who has a password once one is set.
async fn again_reads_passwords(server: &Router) {
    give(server, "ana", GOOD).await;
}

/// An address that somebody asked for is never put off, and the path ends at
/// no other site.
#[tokio::test]
async fn it_stands_in_nobody_s_way_and_ends_on_this_server() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    let body = format!(
        "name=ana&password={}&next=/sessions?x=1",
        crate::percent_encode(GOOD)
    );
    let entered = send(&server, "", "/login", &body).await;
    assert_eq!(entered.location(), "/sessions?x=1&sent=1");
    let (cookie, _) = entered.cookie(auth::SESSION_COOKIE).unwrap();
    for elsewhere in ["https://example.org/", "//example.org/", "/second-factor?x"] {
        let sent = format!("step=begin&next={}", crate::percent_encode(elsewhere));
        let asked = step(&server, &cookie, &sent).await;
        assert_eq!(asked.location(), "/second-factor", "{elsewhere}");
        let later = format!("step=later&next={}", crate::percent_encode(elsewhere));
        let later = step(&server, &cookie, &later).await;
        assert_eq!(later.location(), "/", "{elsewhere}");
    }
}

/// The password is asked again where it was not typed a moment ago in this
/// very session: opened again with a button, or let in by another device.
#[tokio::test]
async fn a_browser_opened_with_a_button_types_the_password() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    let (cookie, _) = enters(&server, "ana").await;
    let csrf = csrf_in(&page(&server, "/sessions", &cookie).await.body);
    let out = send(&server, &cookie, "/logout", &format!("csrf={csrf}")).await;
    let (kept, _) = out.cookie(auth::SESSION_COOKIE).expect("it is kept");
    let known = page(&server, "/login", &kept).await.body;
    let button = format!("csrf={}&next=/", csrf_in(&known));
    let back = send(&server, &kept, "/login/known", &button).await;
    // It is a sign-in too, and the question was never answered.
    assert!(back.location().starts_with(OFFER), "{}", back.location());
    let (cookie, _) = back.cookie(auth::SESSION_COOKIE).expect("open again");
    let yes = step(&server, &cookie, "step=begin").await;
    let asked = page(&server, yes.location(), &cookie).await.body;
    assert!(asked.contains("Type your password to go on."), "{asked}");
    assert!(!asked.contains("otpauth"));
    step(&server, &cookie, &password_step(GOOD)).await;
    first_code(&server, &cookie, "/second-factor").await;
}

/// A user without a password chooses one and goes on, in one go.
#[tokio::test]
async fn whoever_has_no_password_creates_it_on_the_way() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let operator = operator_s_home(&server).await;
    let home = Home::of(&server, &operator).await;
    let [cookie, _, _] = let_in(&server, &home, "ana", serde_json::json!({})).await;
    let shown = page(&server, "/second-factor", &cookie).await.body;
    for part in [
        "Create password",
        "the name Ana Souza and this password",
        "value=\"create\"",
        "autocomplete=\"new-password\"",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    let create = |password: &str| {
        let password = crate::percent_encode(password);
        format!("step=create&next=/sessions&password={password}")
    };
    let short = step(&server, &cookie, &create("short")).await;
    assert_eq!(short.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(short.body.contains("value=\"create\""), "{}", short.body);
    let chosen = step(&server, &cookie, &create(GOOD)).await;
    assert_eq!(chosen.location(), "/second-factor?next=/sessions");
    let code = first_code(&server, &cookie, chosen.location()).await;
    let on = step(&server, &cookie, &format!("step=on&code={code}")).await;
    recovery_in(&on.body);
    let entered = types(&server, NEAR, "ana", GOOD).await;
    assert_eq!(entered.location(), "/login/code?sent=1");
}

/// An application whose person typed the password to sign in goes on to the
/// key, and says which kind of app is needed where none is.
#[tokio::test]
async fn an_application_goes_on_to_the_key_after_its_person_signed_in() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    let hers = program(&server, "ana", GOOD).await.json();
    let bearer = format!("Bearer {}", hers["access_token"].as_str().unwrap());
    let headers = [("authorization", bearer.as_str()), FORM, HTTPS];
    let sent = "csrf=&step=begin&next=/shell";
    let yes = call_from(&server, NEAR, "POST", "/second-factor", &headers, sent).await;
    assert_eq!(yes.location(), "/second-factor?next=/shell");
    let shown = call_from(&server, NEAR, "GET", yes.location(), &headers, "").await;
    // Its password was typed a moment ago, to sign in.
    assert!(shown.body.contains("otpauth://"), "{}", shown.body);
    // Which kind is needed when none is there, and the store of the system.
    let none = "/second-factor?app=none&next=/shell";
    let none = call_from(&server, NEAR, "GET", none, &headers, "")
        .await
        .body;
    for part in [
        "An authenticator app is needed on this telephone.",
        "Install one and come back to this page.",
        "href=\"market://search?q=authenticator&amp;c=apps\"",
        "href=\"/second-factor?next=/shell\"",
        "href=\"/second-factor?app=elsewhere&amp;next=/shell\"",
    ] {
        assert!(none.contains(part), "{part}: {none}");
    }
}

/// A device that another one let in today: its user's password, typed there,
/// opens a session of its own, and that one may.
#[tokio::test]
async fn the_password_lifts_the_first_day_and_goes_on_to_the_key() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let operator = operator_s_home(&server).await;
    let home = Home::of(&server, &operator).await;
    let [cookie, _, _] = let_in(&server, &home, "bo", serde_json::json!({})).await;
    // Without a password: from which device, from when, and the server's word.
    let shown = page(&server, "/second-factor", &cookie).await.body;
    for part in [
        "Not yet from this device",
        "Let in today",
        "approved from phone, Firefox",
        "It can be turned on from here after <time datetime=",
        "paaped password --user bo",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    assert!(!shown.contains("name=\"password\""), "{shown}");

    give(&server, "bo", GOOD).await;
    let shown = page(&server, "/second-factor?next=/sessions", &cookie)
        .await
        .body;
    assert!(shown.contains("Type your password, and it is turned on from here."));
    let prove = |password: &str| {
        let password = crate::percent_encode(password);
        format!("step=prove&next=/sessions&username=ana&password={password}")
    };
    let wrong = step(&server, &cookie, &prove("not this one")).await;
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(wrong.body.contains("The password is wrong."));
    assert!(wrong.cookie(auth::SESSION_COOKIE).is_none());
    let right = step(&server, &cookie, &prove(GOOD)).await;
    assert_eq!(right.location(), "/second-factor?next=/sessions&sent=1");
    let (own, _) = right.cookie(auth::SESSION_COOKIE).expect("its own session");
    // The user of the device, whatever name was sent.
    let me = whoami(&server, ("cookie", &own)).await.json();
    assert_eq!(me["name"], "bo");
    let gone = whoami(&server, ("cookie", &cookie)).await;
    assert_eq!(gone.status, StatusCode::UNAUTHORIZED, "in its place");
    let code = first_code(&server, &own, "/second-factor?next=/sessions").await;
    let on = step(&server, &own, &format!("step=on&code={code}")).await;
    recovery_in(&on.body);
    assert!(store.get("second-factor/bo").await.unwrap().is_some());
}

/// The password that was chosen on that same device does not lift its day.
#[tokio::test]
async fn a_password_of_that_same_day_lifts_nothing() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let operator = operator_s_home(&server).await;
    let home = Home::of(&server, &operator).await;
    let [cookie, _, _] = let_in(&server, &home, "bo", serde_json::json!({})).await;
    give(&server, "bo", GOOD).await;
    // As if it had been chosen under the approval of that device.
    let record = store.sessions().await.unwrap();
    let approval = record
        .iter()
        .find(|one| one.principal.name == "bo")
        .and_then(|one| one.approval.as_ref())
        .map(|given| given.id.clone())
        .expect("let in by an approval");
    let kept = store.get("password/bo").await.unwrap().unwrap();
    let mut kept: Value = serde_json::from_slice(&kept).unwrap();
    kept["came_of"] = approval.into();
    let kept = kept.to_string();
    store.put("password/bo", kept.into()).await.unwrap();
    let shown = page(&server, "/second-factor", &cookie).await.body;
    assert!(shown.contains("Not yet from this device"), "{shown}");
    assert!(!shown.contains("name=\"password\""), "{shown}");
}

/// Whoever may not turn it on yet and has it on is told that it is.
#[tokio::test]
async fn on_its_first_day_a_device_says_that_it_is_on() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "bo", GOOD).await;
    let (own, _) = enters(&server, "bo").await;
    step(&server, &own, "step=begin").await;
    let code = first_code(&server, &own, "/second-factor").await;
    step(&server, &own, &format!("step=on&code={code}")).await;
    let operator = operator_s_home(&server).await;
    let home = Home::of(&server, &operator).await;
    let [cookie, _, _] = let_in(&server, &home, "bo", serde_json::json!({})).await;
    let shown = page(&server, "/second-factor", &cookie).await.body;
    assert!(shown.contains("Two-step verification is on"), "{shown}");
    assert!(!shown.contains("name=\"password\"") && !shown.contains("otpauth"));
}
