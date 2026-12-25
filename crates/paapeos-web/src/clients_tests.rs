//! The programs people sign in with, as they meet the server: the terminal,
//! the television and the applications of a phone and of a computer (ADR 86).

use super::*;
use paapeos_core::session::PHONE_CLIENT;

const COMPUTER: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0";

/// Asks as the client `device`, for `person`, from the local network.
async fn ask_as(server: &Router, device: &str, person: &str) -> Value {
    let answer = call_from(
        server,
        "192.168.77.20:40000",
        "POST",
        "/api/v1/device/code",
        // No header of a proxy's: with one, what asks could be anywhere.
        &[FORM, ("host", "lab.test")],
        &format!(
            "client_id=paapeos-cli&device_name={}&name={}",
            percent_encode(device),
            percent_encode(person)
        ),
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    answer.json()
}

/// Gives `code` to the request of `asked`, in the browser `agent` signed in
/// with `cookie`; the page that answers.
async fn give(server: &Router, cookie: &str, agent: &str, asked: &Value, code: &str) -> Answer {
    let path = format!("/device?code={}", asked["user_code"].as_str().unwrap());
    let headers = [("cookie", cookie), ("user-agent", agent)];
    let page = call(server, "GET", &path, &headers, "").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    let id = page
        .body
        .split("name=\"code\" value=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("the request")
        .to_owned();
    let body = format!(
        "csrf={}&code={id}&decision=approve&typed={code}",
        csrf_in(&page.body)
    );
    let headers = [
        ("cookie", cookie),
        ("user-agent", agent),
        FORM,
        ("host", "lab.test"),
        ("x-forwarded-proto", "https"),
    ];
    call(server, "POST", "/device", &headers, &body).await
}

#[tokio::test]
async fn a_program_is_told_the_code_and_whoever_reads_its_request_is_not() {
    let server = server(&Arc::new(MemoryStore::default()), true, &both_tokens());
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let asked = ask_as(&server, "Television QN55", "").await;
    let code = asked["verification_code"].as_str().unwrap();
    assert!(
        matches!(code.len(), 2 | 6) && code.bytes().all(|byte| byte.is_ascii_digit()),
        "{code}"
    );
    let path = format!("/device?code={}", asked["user_code"].as_str().unwrap());
    let page = call(&server, "GET", &path, &[("cookie", &phone)], "").await;
    // A program's code is typed: the page never shows it.
    assert!(page.body.contains("name=\"typed\""), "{}", page.body);
    assert!(!page.body.contains(&format!(">{code}<")));
}

#[tokio::test]
async fn the_application_of_this_phone_is_one_tap_away_after_the_approval() {
    let link = "intent:#Intent;action=org.paapeos.android.OPEN;package=org.paapeos.android;\
                S.browser_fallback_url=https%3A%2F%2Flab.test;end";
    for (device, agent, back) in [
        (PHONE_CLIENT, PHONE, true),
        // Approved on another device, or something else asks.
        (PHONE_CLIENT, COMPUTER, false),
        ("paapeos", PHONE, false),
    ] {
        let server = server(&Arc::new(MemoryStore::default()), true, &both_tokens());
        let (cookie, _) = sign_in(&server, OPERATOR, agent, true).await;
        let asked = ask_as(&server, device, "").await;
        let code = asked["verification_code"].as_str().unwrap();
        let done = give(&server, &cookie, agent, &asked, code).await;
        assert_eq!(done.status, StatusCode::OK, "{}", done.body);
        assert_eq!(done.body.contains("Back to the application"), back);
        assert_eq!(done.body.contains(link), back, "{}", done.body);
        // The approval may be taken back either way.
        assert!(done.body.contains("name=\"undo\""));
        let secret = asked["device_code"].as_str().unwrap();
        assert!(!done.body.contains(secret));
        assert_eq!(poll(&server, secret).await.status, StatusCode::OK);
    }
}

/// Bo asks on the phone and answers in its browser, signed in as Bo.
#[tokio::test]
async fn whoever_asked_by_name_in_the_application_chooses_the_code_it_shows() {
    const BO: &str = "paapeos_member-token-0123456789abcdef";
    let tokens = auth_toml(&[("phone", "operator", OPERATOR), ("bo", "member", BO)]);
    let server = server(&Arc::new(MemoryStore::default()), true, &tokens);
    let (cookie, _) = sign_in(&server, BO, PHONE, true).await;
    let headers = [("cookie", cookie.as_str()), ("user-agent", PHONE)];
    let form = |body: String| {
        let headers = [
            ("cookie", cookie.as_str()),
            ("user-agent", PHONE),
            FORM,
            ("host", "lab.test"),
            ("x-forwarded-proto", "https"),
        ];
        let server = &server;
        async move { call(server, "POST", "/device", &headers, &body).await }
    };
    // Without a name, the program may show no such code: it is typed.
    let nameless = ask_as(&server, PHONE_CLIENT, "").await;
    let path = format!("/device?code={}", nameless["user_code"].as_str().unwrap());
    let page = call(&server, "GET", &path, &headers, "").await;
    assert!(!page.body.contains("name=\"choice\""), "{}", page.body);

    let asked = ask_as(&server, PHONE_CLIENT, "bo").await;
    let code = asked["verification_code"].as_str().unwrap();
    let path = format!("/device?code={}", asked["user_code"].as_str().unwrap());
    let page = call(&server, "GET", &path, &headers, "").await;
    assert_eq!(
        page.body.matches("name=\"choice\"").count(),
        3,
        "{}",
        page.body
    );
    for said in [
        "Select the code shown in the application",
        "paapeOS application",
        "bo · you",
    ] {
        assert!(page.body.contains(said), "{said}: {}", page.body);
    }
    let user_code = asked["user_code"].as_str().unwrap();
    let done = form(format!(
        "csrf={}&code={user_code}&choice={code}",
        csrf_in(&page.body)
    ))
    .await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    assert!(done.body.contains("paapeOS application · bo · Member"));
    assert!(done.body.contains("Back to the application"));
    let let_in = poll(&server, asked["device_code"].as_str().unwrap()).await;
    assert_eq!(let_in.json()["role"], "member", "{}", let_in.body);
}

#[tokio::test]
async fn a_program_learns_that_the_code_given_was_another() {
    let server = server(&Arc::new(MemoryStore::default()), true, &both_tokens());
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let asked = ask_as(&server, PHONE_CLIENT, "").await;
    let right = asked["verification_code"].as_str().unwrap();
    // As long, and never the same.
    let wrong = if right.starts_with('1') { "2" } else { "1" }.repeat(right.len());
    let answered = give(&server, &phone, PHONE, &asked, &wrong).await;
    assert_eq!(answered.status, StatusCode::FORBIDDEN, "{}", answered.body);
    assert!(!answered.body.contains("intent:"));
    let ended = poll(&server, asked["device_code"].as_str().unwrap()).await;
    assert_eq!(ended.json()["error"], "access_denied");
    assert_eq!(ended.json()["mismatch"], true);
    // Refused by the approver's own hand, it says nothing of a code.
    let asked = call_from(
        &server,
        "192.168.77.21:40000",
        "POST",
        "/api/v1/device/code",
        &[FORM, ("host", "lab.test")],
        "device_name=laptop",
    )
    .await
    .json();
    let path = format!("/device?code={}", asked["user_code"].as_str().unwrap());
    let page = call(&server, "GET", &path, &[("cookie", &phone)], "").await;
    let body = format!(
        "csrf={}&code={}&decision=deny",
        csrf_in(&page.body),
        asked["user_code"].as_str().unwrap()
    );
    let headers = [("cookie", phone.as_str()), FORM];
    let denied = call(&server, "POST", "/device", &headers, &body).await;
    assert_eq!(denied.status, StatusCode::OK, "{}", denied.body);
    let ended = poll(&server, asked["device_code"].as_str().unwrap()).await;
    assert_eq!(ended.json()["error"], "access_denied");
    assert_eq!(ended.json()["mismatch"], Value::Null);
}

#[tokio::test]
async fn the_name_typed_on_a_phone_is_whom_its_application_is_let_in_for() {
    let store = Arc::new(MemoryStore::default());
    let server = server_with_people(&store, "[people.ana]\nrole = \"member\"\n").await;
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let asked = ask_as(&server, PHONE_CLIENT, "ana").await;
    let path = format!("/device?code={}", asked["user_code"].as_str().unwrap());
    let page = call(&server, "GET", &path, &[("cookie", &phone)], "").await;
    assert!(page.body.contains("ana"), "{}", page.body);
    let code = asked["verification_code"].as_str().unwrap();
    let done = give(&server, &phone, PHONE, &asked, code).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    let credential = poll(&server, asked["device_code"].as_str().unwrap()).await;
    assert_eq!(credential.json()["name"], "ana");
    assert_eq!(credential.json()["role"], "member");
    // What no person could be called is no name: it asks for its approver.
    let asked = ask_as(&server, PHONE_CLIENT, "a\nb").await;
    let path = format!("/device?code={}", asked["user_code"].as_str().unwrap());
    let page = call(&server, "GET", &path, &[("cookie", &phone)], "").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(!page.body.contains("a\nb"));
}
