//! What somebody who should not tries on the path that turns the second factor
//! on (ADR 90): a page of another site, a cookie whose session was signed
//! out, the password that was typed in another session, an address that
//! leads away, and what a browser keeps of the key and of the recovery codes.

use super::home_tests::Home;
use super::password_tests::{give, lab, let_in, page, GOOD, NEAR};
use super::second_factor_tests::{address_in, recovery_in, send, step};
use super::two_steps_tests::{enters, first_code, OFFER};
use super::*;
use paapeos_core::ports::StateStore;
use totp_rs::Totp;

const KEPT: &str = "second-factor/ana";
const KEPT_BO: &str = "second-factor/bo";

/// No page of another site starts or answers anything, with the token of the
/// form too; nor does a link, which only reads.
#[tokio::test]
async fn a_page_of_another_site_starts_nothing() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    let (cookie, _) = enters(&server, "ana").await;
    let csrf = csrf_in(&page(&server, "/sessions", &cookie).await.body);
    let elsewhere: [&[(&str, &str)]; 3] = [
        &[("sec-fetch-site", "cross-site")],
        &[("sec-fetch-site", "same-site")],
        &[("origin", "https://example.org"), SECURE_PAGE],
    ];
    for from in elsewhere {
        for what in ["begin", "later"] {
            let mut headers = vec![("cookie", cookie.as_str()), FORM, ("user-agent", PHONE)];
            headers.extend_from_slice(from);
            let body = format!("csrf={csrf}&step={what}");
            let sent = call_from(&server, NEAR, "POST", "/second-factor", &headers, &body).await;
            assert_eq!(sent.status, StatusCode::FORBIDDEN, "{from:?} {what}");
            assert!(!sent.body.contains("otpauth"), "{from:?} {what}");
        }
    }
    for link in [
        "/second-factor?step=begin",
        "/second-factor?why=offer&step=later",
    ] {
        let read = page(&server, link, &cookie).await;
        assert_eq!(read.status, StatusCode::OK, "{link}");
        assert!(
            read.body.contains("value=\"begin\""),
            "{link}: the question"
        );
        assert!(!read.body.contains("otpauth"), "{link}");
    }
    // No key waits, and the question was never answered.
    let read = page(&server, "/second-factor", &cookie).await;
    assert!(!read.body.contains("otpauth"), "{}", read.body);
    assert!(enters(&server, "ana").await.1.starts_with(OFFER));
}

/// The password that was typed in one session is typed in no other one of the
/// same user, and the key that one is shown turns nothing on from the other.
#[tokio::test]
async fn the_password_of_one_session_is_not_typed_in_another() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    let operator = sign_in(&server, OPERATOR, PHONE, true).await.0;
    let home = Home::of(&server, &operator).await;
    // Another device of hers, which may turn it on: nobody typed anything
    // in it.
    let [other, _, _] = let_in(&server, &home, "ana", serde_json::json!({})).await;
    let (cookie, _) = enters(&server, "ana").await;
    let yes = step(&server, &cookie, "step=begin").await;
    let code = first_code(&server, &cookie, yes.location()).await;

    let asked = step(&server, &other, "step=begin").await;
    let asked = page(&server, asked.location(), &other).await.body;
    assert!(asked.contains("Type your password to go on."), "{asked}");
    assert!(!asked.contains("otpauth"), "{asked}");
    let on = step(&server, &other, &format!("step=on&code={code}")).await;
    assert_eq!(on.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", on.body);
    assert!(!on.body.contains("class=\"kept\""), "{}", on.body);
    assert!(store.get(KEPT).await.unwrap().is_none());

    // Where it was typed, that code turns it on.
    let on = step(&server, &cookie, &format!("step=on&code={code}")).await;
    recovery_in(&on.body);
    assert!(store.get(KEPT).await.unwrap().is_some());
}

/// A device that another one let in today, as one let in by mistake would be,
/// sends every step of the path itself, with the password that was chosen on
/// it too: none shows it a key, none chooses a password, nothing is turned on.
#[tokio::test]
async fn a_device_let_in_today_is_shown_no_key_whatever_it_sends() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    let operator = sign_in(&server, OPERATOR, PHONE, true).await.0;
    let home = Home::of(&server, &operator).await;
    let [cookie, _, _] = let_in(&server, &home, "bo", serde_json::json!({})).await;
    let chosen = crate::percent_encode(GOOD);
    let steps = [
        "step=begin".to_string(),
        "step=later".to_string(),
        format!("step=create&password={chosen}"),
        format!("step=password&password={chosen}"),
        "step=on&code=482913".to_string(),
    ];
    // Without a password: this is no place to choose one.
    for sent in &steps {
        let answer = step(&server, &cookie, sent).await;
        assert!(!answer.body.contains("otpauth"), "{sent}: {}", answer.body);
        assert!(answer.cookie(auth::SESSION_COOKIE).is_none(), "{sent}");
    }
    assert!(store.get("password/bo").await.unwrap().is_none());

    // With one that was chosen under the approval of that same device.
    give(&server, "bo", GOOD).await;
    let record = store.sessions().await.unwrap();
    let approval = record
        .iter()
        .find(|one| one.principal.name == "bo")
        .and_then(|one| one.approval.as_ref())
        .map(|given| given.id.clone())
        .expect("let in by an approval");
    let kept = store.get("password/bo").await.unwrap().unwrap();
    let mut kept: serde_json::Value = serde_json::from_slice(&kept).unwrap();
    kept["came_of"] = approval.into();
    let kept = kept.to_string();
    store.put("password/bo", kept.into()).await.unwrap();
    // The form that the page does not offer, sent all the same.
    let proved = step(&server, &cookie, &format!("step=prove&password={chosen}")).await;
    assert!(!proved.body.contains("otpauth"), "{}", proved.body);
    // Whatever that opened is of the same day.
    let opened = proved.cookie(auth::SESSION_COOKIE);
    let own = opened.map_or_else(|| cookie.clone(), |(own, _)| own);
    for sent in &steps {
        let answer = step(&server, &own, sent).await;
        assert!(!answer.body.contains("otpauth"), "{sent}: {}", answer.body);
    }
    let shown = page(&server, "/second-factor", &own).await.body;
    assert!(shown.contains("Not yet from this device"), "{shown}");
    assert!(!shown.contains("otpauth"), "{shown}");
    assert!(store.get(KEPT_BO).await.unwrap().is_none());
}

/// A cookie is worth what its session is: once that one was signed out, a copy
/// of it reads no page and starts nothing, a moment after the password too.
#[tokio::test]
async fn the_cookie_of_a_session_that_was_signed_out_starts_nothing() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    let (cookie, _) = enters(&server, "ana").await;
    let csrf = csrf_in(&page(&server, "/sessions", &cookie).await.body);
    let out = send(&server, &cookie, "/logout", &format!("csrf={csrf}")).await;
    assert_eq!(out.status, StatusCode::SEE_OTHER, "{}", out.body);
    let begin = format!("csrf={csrf}&step=begin");
    let sent = send(&server, &cookie, "/second-factor", &begin).await;
    assert_ne!(sent.status, StatusCode::OK, "{}", sent.body);
    assert!(!sent.location().starts_with("/second-factor"));
    assert!(!sent.body.contains("otpauth"), "{}", sent.body);
    let read = page(&server, "/second-factor", &cookie).await;
    assert_eq!(read.status, StatusCode::SEE_OTHER, "{}", read.body);
    assert!(read.location().starts_with("/login"), "{}", read.location());
}

/// A key that was shown waits in its session for as long as the password that
/// was typed there counts. Signed out and opened again with its button, that
/// browser was given nothing typed: the key is gone, and its code turns
/// nothing on.
#[tokio::test]
async fn a_browser_opened_again_with_its_button_is_shown_no_key() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    let (cookie, _) = enters(&server, "ana").await;
    let yes = step(&server, &cookie, "step=begin").await;
    let code = first_code(&server, &cookie, yes.location()).await;
    let csrf = csrf_in(&page(&server, "/sessions", &cookie).await.body);
    let out = send(&server, &cookie, "/logout", &format!("csrf={csrf}")).await;
    let (kept, _) = out.cookie(auth::SESSION_COOKIE).expect("it is kept");
    let known = page(&server, "/login", &kept).await.body;
    let button = format!("csrf={}&next=/", csrf_in(&known));
    let back = send(&server, &kept, "/login/known", &button).await;
    let (cookie, _) = back.cookie(auth::SESSION_COOKIE).expect("open again");

    let read = page(&server, "/second-factor", &cookie).await;
    assert!(!read.body.contains("otpauth"), "{}", read.body);
    assert!(
        read.body.contains("Type your password to go on."),
        "{}",
        read.body
    );
    let on = step(&server, &cookie, &format!("step=on&code={code}")).await;
    assert_eq!(on.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", on.body);
    assert!(!on.body.contains("class=\"kept\""), "{}", on.body);
    assert!(store.get(KEPT).await.unwrap().is_none());
}

/// The key and the recovery codes are in one answer each, which nothing
/// keeps: no address holds them, and no page shows them a second time.
#[tokio::test]
async fn the_key_and_the_codes_are_shown_once_and_kept_nowhere() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    let (cookie, _) = enters(&server, "ana").await;
    let yes = step(&server, &cookie, "step=begin").await;
    assert_eq!(yes.location(), "/second-factor");
    let shown = page(&server, yes.location(), &cookie).await;
    assert_eq!(shown.headers["cache-control"], "no-store");
    // A browser that kept the page asks for it again (`gate.js`).
    assert!(shown.body.contains("data-once"), "{}", shown.body);
    let address = address_in(&shown.body);
    let secret = address.split("secret=").nth(1).expect("the key");
    let secret = secret.split('&').next().unwrap().to_string();
    let app = Totp::from_url(address).unwrap();
    let code = app.generate(time::now_unix()).to_string();
    let turn_on = format!("step=on&code={code}");
    let on = step(&server, &cookie, &turn_on).await;
    assert_eq!(on.headers["cache-control"], "no-store");
    assert!(on.body.contains("data-once"), "{}", on.body);
    let codes = recovery_in(&on.body);
    assert!(!on.body.contains(&secret), "the key is in the app by now");

    // Sent again, read again, or come back to: neither is there.
    let mut later = vec![step(&server, &cookie, &turn_on).await];
    for path in [
        "/second-factor",
        "/second-factor?why=offer",
        "/second-factor?app=elsewhere",
        "/sessions",
    ] {
        later.push(page(&server, path, &cookie).await);
    }
    for answer in &later {
        let all = format!("{:?} {}", answer.headers, answer.body);
        assert!(!all.contains(&secret) && !all.contains("otpauth"), "{all}");
        for code in &codes {
            assert!(!all.contains(code.as_str()), "{code}: {all}");
        }
    }
}

/// Whatever is sent as the place to end at, every answer and every link of the
/// path leads to a page of this server.
#[tokio::test]
async fn no_step_of_the_path_leads_to_another_site() {
    let store = Arc::new(MemoryStore::default());
    let server = lab(&store).await;
    give(&server, "ana", GOOD).await;
    let (cookie, _) = enters(&server, "ana").await;
    let away = [
        "https://example.org/",
        "//example.org/",
        "/\\example.org/",
        "\\\\example.org/",
        "/\t/example.org/",
        "/\r\nlocation: https://example.org/",
        "javascript:location='https://example.org/'",
        "example.org",
    ];
    for next in away {
        let next = crate::percent_encode(next);
        let offered = format!("/second-factor?why=offer&next={next}");
        let offered = page(&server, &offered, &cookie).await;
        assert_eq!(offered.status, StatusCode::OK, "{next}");
        assert!(!offered.body.contains("example.org"), "{}", offered.body);
        let yes = step(&server, &cookie, &format!("step=begin&next={next}")).await;
        assert_eq!(yes.location(), "/second-factor", "{next}");
        let key = format!("/second-factor?next={next}");
        let key = page(&server, &key, &cookie).await;
        assert!(key.body.contains("otpauth://"), "{next}: {}", key.body);
        assert!(!key.body.contains("example.org"), "{next}: {}", key.body);
    }
    let code = first_code(&server, &cookie, "/second-factor").await;
    let next = crate::percent_encode(away[1]);
    let on = step(
        &server,
        &cookie,
        &format!("step=on&code={code}&next={next}"),
    )
    .await;
    recovery_in(&on.body);
    assert!(on.body.contains("href=\"/\" data-ends"), "{}", on.body);
    assert!(!on.body.contains("example.org"), "{}", on.body);
}
