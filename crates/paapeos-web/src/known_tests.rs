//! A browser the server knows (ADR 86): signed out and kept, opened again
//! with one button, forgotten, and what a device let in today may not do.

use super::connecting_tests::{drawn, house, open};
use super::*;

const BACK: &str = "/login/known";

/// Signs `cookie` out from its own Devices page, with `more` pressed;
/// returns the answer.
async fn sign_out(server: &Router, cookie: &str, more: &str) -> Answer {
    let page = open(server, cookie, "/sessions").await;
    let sent = format!("csrf={}{more}", csrf_in(&page.body));
    call(
        server,
        "POST",
        "/logout",
        &[("cookie", cookie), FORM],
        &sent,
    )
    .await
}

async fn press(server: &Router, cookie: &str, sent: &str) -> Answer {
    call(server, "POST", BACK, &[("cookie", cookie), FORM], sent).await
}

async fn is_in(server: &Router, cookie: &str) -> bool {
    whoami(server, ("cookie", cookie)).await.status == StatusCode::OK
}

#[tokio::test]
async fn a_remembered_browser_signs_out_and_comes_back_with_one_button() {
    let (server, phone, store) =
        house("[people.phone]\nrole = \"operator\"\ndisplay = \"Ana\"\n").await;
    let out = sign_out(&server, &phone, "").await;
    assert_eq!(out.location(), "/login");
    let (kept, set) = out.cookie(auth::SESSION_COOKIE).expect("kept");
    assert_ne!(kept, phone, "the secret from before opens nothing");
    assert!(max_age(&set) > 89 * 86_400, "until the total limit: {set}");
    for cookie in [&phone, &kept] {
        assert!(!is_in(&server, cookie).await, "it identifies nobody");
    }

    // Any page brings them to who they are here, and to one button.
    let asked = open(&server, &kept, "/sessions").await;
    let page = open(&server, &kept, asked.location()).await;
    for text in [
        "Signed out",
        "Ana",
        "Firefox · Android",
        "Forget this device",
    ] {
        assert!(page.body.contains(text), "{text}: {}", page.body);
    }
    let sent = drawn(&page.body, BACK, "", "");
    let back = press(&server, &kept, &sent).await;
    assert_eq!(back.location(), "/sessions", "{}", back.body);
    let (open_again, _) = back.cookie(auth::SESSION_COOKIE).expect("a new secret");
    assert!(is_in(&server, &open_again).await);
    // Pressed twice, the second does no harm and says nothing.
    let twice = press(&server, &kept, &sent).await;
    assert_eq!(twice.location(), "/sessions");
    assert!(is_in(&server, &open_again).await);
    let log = store.recent(20).await.unwrap();
    for action in ["session.lock", "session.unlock"] {
        assert!(log.iter().any(|event| event.action == action), "{action}");
    }
}

#[tokio::test]
async fn only_the_page_of_that_browser_opens_it_again() {
    let (server, phone, _) = house("").await;
    let out = sign_out(&server, &phone, "").await;
    let (kept, _) = out.cookie(auth::SESSION_COOKIE).unwrap();
    let page = open(&server, &kept, "/login").await;
    let sent = drawn(&page.body, BACK, "", "");
    for foreign in [
        ("origin", "https://elsewhere.example"),
        ("sec-fetch-site", "cross-site"),
        ("sec-fetch-site", "same-site"),
    ] {
        let headers = [("cookie", kept.as_str()), FORM, foreign];
        let refused = call(&server, "POST", BACK, &headers, &sent).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{foreign:?}");
    }
    let wrong = press(&server, &kept, "csrf=0000&next=%2F").await;
    assert!(wrong.cookie(auth::SESSION_COOKIE).is_none());
    // A link opens nothing.
    let link = open(&server, &kept, BACK).await;
    assert!(link.cookie(auth::SESSION_COOKIE).is_none());
    // Nor does the page without the cookie.
    let without = call(&server, "POST", BACK, &[FORM], &sent).await;
    assert!(without.cookie(auth::SESSION_COOKIE).is_none());
    assert!(!is_in(&server, &kept).await);
}

#[tokio::test]
async fn a_device_is_forgotten_from_the_page_the_menu_and_another_device() {
    let (server, phone, _) = house("").await;
    let (laptop, _) = sign_in(&server, OPERATOR, TV, true).await;
    let sessions = || async {
        let list = call(
            &server,
            "GET",
            "/api/v1/sessions",
            &[("cookie", &laptop)],
            "",
        )
        .await;
        list.json()["sessions"]["data"].as_array().unwrap().clone()
    };
    // From the menu.
    let out = sign_out(&server, &phone, "&forget=on").await;
    assert_eq!(max_age(&out.cookie(auth::SESSION_COOKIE).unwrap().1), 0);
    assert_eq!(sessions().await.len(), 1);

    // From its own page.
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let out = sign_out(&server, &phone, "").await;
    let (kept, _) = out.cookie(auth::SESSION_COOKIE).unwrap();
    let listed = sessions().await;
    let locked = listed.iter().find(|session| session["signed_out"] == true);
    assert!(locked.is_some(), "{listed:?}");
    let page = open(&server, &laptop, "/sessions").await;
    assert!(page.body.contains("Signed out"), "{}", page.body);
    let page = open(&server, &kept, "/login").await;
    let gone = press(&server, &kept, &drawn(&page.body, BACK, "", "&forget=on")).await;
    assert_eq!(max_age(&gone.cookie(auth::SESSION_COOKIE).unwrap().1), 0);
    assert_eq!(sessions().await.len(), 1);

    // From another device: its page is the ordinary one.
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let out = sign_out(&server, &phone, "").await;
    let (kept, _) = out.cookie(auth::SESSION_COOKIE).unwrap();
    let listed = sessions().await;
    let locked = listed.iter().find(|session| session["signed_out"] == true);
    let id = locked.unwrap()["id"].as_str().unwrap();
    let bearer = format!("Bearer {OPERATOR}");
    let path = format!("/api/v1/sessions/{id}");
    let headers = [("authorization", bearer.as_str())];
    let revoked = call(&server, "DELETE", &path, &headers, "").await;
    assert_eq!(revoked.status, StatusCode::OK, "{}", revoked.body);
    let page = open(&server, &kept, "/login").await;
    assert!(!page.body.contains(BACK), "{}", page.body);
}

#[tokio::test]
async fn somebody_else_who_signs_in_there_ends_what_was_kept() {
    let (server, phone, _) = house("").await;
    let out = sign_out(&server, &phone, "").await;
    let (kept, _) = out.cookie(auth::SESSION_COOKIE).unwrap();
    let page = open(&server, &kept, "/login").await;
    assert!(page.body.contains("/login?as=other"), "{}", page.body);
    let page = open(&server, &kept, "/login?as=other").await;
    assert!(!page.body.contains(BACK), "{}", page.body);
    assert!(
        page.body.contains("action=\"/login/device\""),
        "{}",
        page.body
    );
    let headers = [("cookie", kept.as_str()), FORM];
    let body = format!("token={VIEWER}&next=%2F");
    let entered = call(&server, "POST", "/login", &headers, &body).await;
    let (tv, _) = entered.cookie(auth::SESSION_COOKIE).unwrap();
    assert!(is_in(&server, &tv).await);
    // The one that was kept opens no more.
    let page = open(&server, &kept, "/login").await;
    assert!(!page.body.contains(BACK), "{}", page.body);
}

#[tokio::test]
async fn a_session_that_is_not_remembered_ends_when_it_signs_out() {
    let (server, _, _) = house("").await;
    let (today, _) = sign_in(&server, OPERATOR, PHONE, false).await;
    let out = sign_out(&server, &today, "").await;
    assert_eq!(max_age(&out.cookie(auth::SESSION_COOKIE).unwrap().1), 0);
    assert_eq!(out.location(), "/login?why=out");
}
