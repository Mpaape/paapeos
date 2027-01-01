//! Credentials of programs (ADR 22), end to end through the router: issued,
//! used, filtered in the audit log and revoked, without a restart. A child
//! of `session_tests`, whose helpers it uses.

use super::*;
use paapeos_core::ports::StateStore;
use paapeos_core::roster::Roster;

const MEMBER: &str = "paapeos_member-token-0123456789abcdef";

/// The server, with sessions, credentials and the audit log in `store`,
/// the audit log stamped as the composition root stamps it.
fn with_credentials<S>(store: &Arc<S>, raw: &str) -> Router
where
    S: SessionStore + AuditLog + StateStore + 'static,
{
    with_credentials_and_people(store, raw).0
}

fn with_credentials_and_people<S>(
    store: &Arc<S>,
    raw: &str,
) -> (Router, Arc<std::sync::RwLock<Roster>>)
where
    S: SessionStore + AuditLog + StateStore + 'static,
{
    let settings: auth::AuthSettings = toml::from_str(raw).unwrap();
    let audit = paapeos_app::audit::stamped(store.clone());
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
        .with_audit(audit.clone());
    let auth = Auth::from_settings(&settings)
        .unwrap()
        .with_sessions(store.clone(), audit.clone(), true)
        .with_credentials(store.clone(), audit);
    let people = auth.roster_handle();
    let server = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth,
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    });
    (server, people)
}

fn three_tokens() -> String {
    auth_toml(&[
        ("phone", "operator", OPERATOR),
        ("tv", "viewer", VIEWER),
        ("kid", "member", MEMBER),
    ])
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

async fn issue(server: &Router, by: &str, body: &str) -> Answer {
    call(
        server,
        "POST",
        "/api/v1/credentials",
        &[
            ("authorization", by),
            ("content-type", "application/json"),
            ("x-paapeos-reason", "for the\tnightly backup"),
        ],
        body,
    )
    .await
}

#[tokio::test]
async fn a_credential_is_issued_used_and_revoked_without_a_restart() {
    let store = Arc::new(MemoryStore::default());
    let server = with_credentials(&store, &three_tokens());
    let operator = bearer(OPERATOR);

    let issued = issue(
        &server,
        &operator,
        r#"{"name":"hermes","kind":"agent","role":"viewer","expires_in_days":30}"#,
    )
    .await;
    assert_eq!(issued.status, StatusCode::CREATED, "{}", issued.body);
    let token = issued.json()["token"].as_str().unwrap().to_string();
    assert!(token.starts_with("paapeos_cred_"));
    let id = issued.json()["credential"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(issued.json()["credential"]["owner"], "phone");

    // whoami gives its name and kind.
    let me = whoami(&server, ("authorization", &bearer(&token))).await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.body);
    assert_eq!(me.json()["name"], "hermes");
    assert_eq!(me.json()["kind"], "agent");
    assert_eq!(me.json()["role"], "viewer");
    let read = call(
        &server,
        "GET",
        "/api/v1/audit",
        &[("authorization", &bearer(&token))],
        "",
    )
    .await;
    assert_eq!(read.status, StatusCode::OK, "a viewer reads");

    // The list never shows a token nor a digest.
    let list = call(
        &server,
        "GET",
        "/api/v1/credentials",
        &[("authorization", &operator)],
        "",
    )
    .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert_eq!(list.json()["credentials"][0]["name"], "hermes");
    assert!(!list.body.contains(&token[token.len() - 64..]));
    assert!(!list.body.contains("secret"), "{}", list.body);

    // Revoked: the very next request is refused, nothing restarted.
    let revoked = call(
        &server,
        "DELETE",
        &format!("/api/v1/credentials/{id}"),
        &[("authorization", &operator)],
        "",
    )
    .await;
    assert_eq!(revoked.status, StatusCode::OK, "{}", revoked.body);
    let after = whoami(&server, ("authorization", &bearer(&token))).await;
    assert_eq!(after.status, StatusCode::UNAUTHORIZED, "{}", after.body);
    let again = call(
        &server,
        "DELETE",
        &format!("/api/v1/credentials/{id}"),
        &[("authorization", &operator)],
        "",
    )
    .await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);

    // The log says who, through which front end, and the reason given,
    // cleaned of control characters.
    let log = AuditLog::recent(store.as_ref(), 10).await.unwrap();
    let created = log
        .iter()
        .find(|event| {
            event.action == "credential.create"
                && event.outcome == paapeos_core::model::AuditOutcome::Succeeded
        })
        .expect("recorded");
    assert_eq!(created.actor, "phone");
    assert_eq!(created.via, Some(paapeos_core::model::AuditVia::Api));
    assert_eq!(created.reason.as_deref(), Some("for the nightly backup"));
    assert!(!created.id.is_empty());
    assert!(log.iter().any(|event| event.action == "credential.revoke"));
}

#[tokio::test]
async fn two_programs_approved_by_one_person_are_two_actors_and_the_log_filters_by_actor() {
    let store = Arc::new(MemoryStore::default());
    let server = with_credentials(&store, &three_tokens());
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, false).await;
    let confirm = format!("&token={OPERATOR}");
    let hermes = approve_a_program(
        &server,
        &phone,
        "operator",
        &format!("{confirm}&name=hermes"),
    )
    .await;
    let other = approve_a_program(&server, &phone, "operator", &confirm).await;

    let first = whoami(&server, ("authorization", &hermes)).await;
    let second = whoami(&server, ("authorization", &other)).await;
    assert_eq!(first.json()["name"], "phone/hermes");
    assert_eq!(first.json()["kind"], "client");
    let second_name = second.json()["name"].as_str().unwrap().to_string();
    assert!(second_name.starts_with("phone/program-"), "{second_name}");
    assert_ne!(first.json()["name"], second.json()["name"]);

    // Each does something audited: each is its own actor. They were let in
    // today, so what they add reads no more than a member (ADR 86).
    let full = issue(&server, &hermes, r#"{"name":"c","kind":"agent"}"#).await;
    assert_eq!(full.status, StatusCode::FORBIDDEN, "{}", full.body);
    assert!(full.body.contains("added today"), "{}", full.body);
    for (who, name) in [(&hermes, "a"), (&other, "b")] {
        let issued = issue(
            &server,
            who,
            &format!(r#"{{"name":"{name}","kind":"agent","role":"member"}}"#),
        )
        .await;
        assert_eq!(issued.status, StatusCode::CREATED, "{}", issued.body);
    }
    let operator = bearer(OPERATOR);
    let filtered = call(
        &server,
        "GET",
        "/api/v1/audit?actor=phone%2Fhermes",
        &[("authorization", &operator)],
        "",
    )
    .await;
    assert_eq!(filtered.status, StatusCode::OK, "{}", filtered.body);
    let events = filtered.json()["data"].as_array().cloned().unwrap();
    assert!(!events.is_empty(), "{}", filtered.body);
    assert!(events.iter().all(|event| event["actor"] == "phone/hermes"));
    let narrower = call(
        &server,
        "GET",
        "/api/v1/audit?actor=phone%2Fhermes&action=credential.create&outcome=succeeded&target=agent&since=2000-01-01T00:00:00Z&limit=1",
        &[("authorization", &operator)],
        "",
    )
    .await;
    let events = narrower.json()["data"].as_array().cloned().unwrap();
    assert_eq!(events.len(), 1, "{}", narrower.body);
    assert_eq!(events[0]["outcome"]["result"], "succeeded");
    let future = call(
        &server,
        "GET",
        "/api/v1/audit?since=2999-01-01T00:00:00Z",
        &[("authorization", &operator)],
        "",
    )
    .await;
    assert_eq!(future.json()["data"].as_array().map(Vec::len), Some(0));
}

#[tokio::test]
async fn a_role_is_never_raised_by_issuing_a_credential() {
    let store = Arc::new(MemoryStore::default());
    let server = with_credentials(&store, &three_tokens());
    let operator = bearer(OPERATOR);
    let refused = |answer: &Answer, status: StatusCode| {
        assert_eq!(answer.status, status, "{}", answer.body);
    };

    // Nobody issues above their own role.
    for (who, role) in [
        (VIEWER, "operator"),
        (MEMBER, "viewer"),
        (MEMBER, "operator"),
    ] {
        let body = format!(r#"{{"name":"x","kind":"agent","role":"{role}"}}"#);
        refused(
            &issue(&server, &bearer(who), &body).await,
            StatusCode::FORBIDDEN,
        );
    }
    // No role a person may not hold, and none this build does not know.
    for role in ["machine", "admin", "root"] {
        let body = format!(r#"{{"name":"x","kind":"agent","role":"{role}"}}"#);
        refused(
            &issue(&server, &operator, &body).await,
            StatusCode::FORBIDDEN,
        );
    }
    refused(
        &issue(&server, &operator, r#"{"name":"x","kind":"person"}"#).await,
        StatusCode::BAD_REQUEST,
    );
    refused(
        &issue(&server, &operator, r#"{"name":"tv","kind":"agent"}"#).await,
        StatusCode::CONFLICT,
    );

    // A credential issues nothing above its own role: a viewer one
    // nothing at all, an operator one up to operator.
    let viewer = issue(&server, &operator, r#"{"name":"low","kind":"agent"}"#).await;
    let low = bearer(viewer.json()["token"].as_str().unwrap());
    refused(
        &issue(
            &server,
            &low,
            r#"{"name":"up","kind":"agent","role":"operator"}"#,
        )
        .await,
        StatusCode::FORBIDDEN,
    );
    // A program approved as a viewer by an operator is a viewer.
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, false).await;
    let program = approve_a_program(&server, &phone, "viewer", "&name=tvapp").await;
    refused(
        &issue(
            &server,
            &program,
            r#"{"name":"up2","kind":"agent","role":"operator"}"#,
        )
        .await,
        StatusCode::FORBIDDEN,
    );
    let high = issue(
        &server,
        &operator,
        r#"{"name":"high","kind":"agent","role":"operator"}"#,
    )
    .await;
    let high = bearer(high.json()["token"].as_str().unwrap());
    let child = issue(
        &server,
        &high,
        r#"{"name":"child","kind":"client","role":"member"}"#,
    )
    .await;
    assert_eq!(child.status, StatusCode::CREATED, "{}", child.body);
    let me = whoami(
        &server,
        (
            "authorization",
            &bearer(child.json()["token"].as_str().unwrap()),
        ),
    )
    .await;
    assert_eq!(me.json()["role"], "member");
    // Nothing was issued by a refused request.
    let list = call(
        &server,
        "GET",
        "/api/v1/credentials",
        &[("authorization", &operator)],
        "",
    )
    .await;
    let listed = list.json();
    let names: Vec<&str> = listed["credentials"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str())
        .map(|name| match name {
            "low" | "high" | "child" => name,
            _ => "other",
        })
        .collect();
    assert!(!names.contains(&"other"), "{}", list.body);
    assert_eq!(names.len(), 3);
}

#[tokio::test]
async fn the_programs_page_issues_a_token_once_and_revokes_it() {
    let store = Arc::new(MemoryStore::default());
    let server = with_credentials(&store, &three_tokens());
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, false).await;
    let page = call(&server, "GET", "/credentials", &[("cookie", &phone)], "").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    let csrf = csrf_in(&page.body);
    let issued = call(
        &server,
        "POST",
        "/credentials",
        &[("cookie", &phone), FORM],
        &format!("name=backup&kind=machine&role=viewer&expires_in_days=&csrf={csrf}"),
    )
    .await;
    assert_eq!(issued.status, StatusCode::CREATED, "{}", issued.body);
    let start = issued.body.find("paapeos_cred_").expect("the token, once");
    let token = issued.body[start..start + "paapeos_cred_".len() + 32 + 1 + 64].to_string();
    let me = whoami(&server, ("authorization", &bearer(&token))).await;
    assert_eq!(me.json()["kind"], "machine");
    let again = call(&server, "GET", "/credentials", &[("cookie", &phone)], "").await;
    assert!(!again.body.contains(&token), "shown once only");
    let id = &token["paapeos_cred_".len()..][..32];
    let revoked = call(
        &server,
        "POST",
        "/credentials/revoke",
        &[("cookie", &phone), FORM],
        &format!("id={id}&csrf={csrf}"),
    )
    .await;
    assert_eq!(revoked.status, StatusCode::SEE_OTHER, "{}", revoked.body);
    let after = whoami(&server, ("authorization", &bearer(&token))).await;
    assert_eq!(after.status, StatusCode::UNAUTHORIZED);
    // A form without its CSRF token is refused.
    let forged = call(
        &server,
        "POST",
        "/credentials",
        &[("cookie", &phone), FORM],
        "name=evil&kind=agent&role=operator&csrf=x",
    )
    .await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
}

/// The names of the credentials `token` is shown.
async fn listed(server: &Router, token: &str) -> Vec<String> {
    let list = call(
        server,
        "GET",
        "/api/v1/credentials",
        &[("authorization", &bearer(token))],
        "",
    )
    .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    let mut names: Vec<String> = list.json()["credentials"]
        .as_array()
        .unwrap()
        .iter()
        .map(|credential| credential["name"].as_str().unwrap().to_string())
        .collect();
    names.sort();
    names
}

async fn revoke(server: &Router, by: &str, id: &str) -> StatusCode {
    call(
        server,
        "DELETE",
        &format!("/api/v1/credentials/{id}"),
        &[("authorization", by)],
        "",
    )
    .await
    .status
}

async fn mcp(server: &Router, by: &str, method: &str, params: &str) -> String {
    let body = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"{method}","params":{params}}}"#);
    let answer = call(
        server,
        "POST",
        "/mcp",
        &[
            ("authorization", by),
            ("content-type", "application/json"),
            ("accept", "application/json, text/event-stream"),
        ],
        &body,
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    answer.body
}

fn made(answer: &Answer) -> (String, String) {
    assert_eq!(answer.status, StatusCode::CREATED, "{}", answer.body);
    (
        bearer(answer.json()["token"].as_str().unwrap()),
        answer.json()["credential"]["id"]
            .as_str()
            .unwrap()
            .to_string(),
    )
}

#[tokio::test]
async fn a_member_manages_the_programs_of_their_own_and_no_others() {
    let store = Arc::new(MemoryStore::default());
    let (server, people) = with_credentials_and_people(&store, &three_tokens());
    let operator = bearer(OPERATOR);
    let member = bearer(MEMBER);
    let (lab, lab_id) = made(&issue(&server, &operator, r#"{"name":"lab","kind":"agent"}"#).await);

    let answer = issue(
        &server,
        &member,
        r#"{"name":"helper","kind":"agent","role":"member","reads":["messages"]}"#,
    )
    .await;
    let (helper, helper_id) = made(&answer);
    assert_eq!(answer.json()["credential"]["owner"], "kid");
    assert_eq!(answer.json()["credential"]["reads"][0], "messages");
    for body in [
        r#"{"name":"m","kind":"machine","role":"member"}"#,
        r#"{"name":"a","kind":"app","role":"member"}"#,
        r#"{"name":"v","kind":"agent","role":"viewer"}"#,
    ] {
        let refused = issue(&server, &member, body).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    }

    // Theirs and only theirs: another's is as if it were not there.
    assert_eq!(listed(&server, MEMBER).await, ["helper"]);
    assert_eq!(listed(&server, VIEWER).await, Vec::<String>::new());
    assert_eq!(listed(&server, OPERATOR).await, ["helper", "lab"]);
    assert_eq!(
        revoke(&server, &member, &lab_id).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        revoke(&server, &bearer(VIEWER), &helper_id).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(whoami(&server, ("authorization", &lab)).await.status, 200);

    // A program issues, sees and revokes nothing, not even beside itself.
    let by_program = issue(
        &server,
        &helper,
        r#"{"name":"child","kind":"agent","role":"member"}"#,
    )
    .await;
    assert_eq!(by_program.status, StatusCode::FORBIDDEN);
    let seen = call(
        &server,
        "GET",
        "/api/v1/credentials",
        &[("authorization", &helper)],
        "",
    )
    .await;
    assert_eq!(seen.status, StatusCode::FORBIDDEN, "{}", seen.body);
    assert_eq!(
        revoke(&server, &helper, &helper_id).await,
        StatusCode::FORBIDDEN
    );

    // Over MCP the program has the sections and what it was granted.
    let tools = mcp(&server, &helper, "tools/list", "{}").await;
    for name in ["sections", "messages", "messages_thread"] {
        assert!(
            tools.contains(&format!("\"name\":\"{name}\"")),
            "{name}: {tools}"
        );
    }
    for name in [
        "study",
        "study_due",
        "studio_photos",
        "files_list",
        "credentials_list",
        "credential_create",
    ] {
        assert!(
            !tools.contains(&format!("\"name\":\"{name}\"")),
            "{name}: {tools}"
        );
    }
    let refused = mcp(&server, &helper, "tools/call", r#"{"name":"study"}"#).await;
    assert!(refused.contains("not shown to a member"), "{refused}");
    // Over MCP, credentials stay an operator's, a person's own included.
    let by_viewer = mcp(
        &server,
        &bearer(VIEWER),
        "tools/call",
        r#"{"name":"credential_create","arguments":{"name":"w","kind":"agent"}}"#,
    )
    .await;
    assert!(by_viewer.contains("only an operator"), "{by_viewer}");

    // Eight at most; revoking one of theirs makes room.
    for n in 2..=paapeos_app::credentials::MAX_OWN_CREDENTIALS {
        let body = format!(r#"{{"name":"own-{n}","kind":"client","role":"member"}}"#);
        made(&issue(&server, &member, &body).await);
    }
    let one_more = r#"{"name":"one-more","kind":"agent","role":"member"}"#;
    let full = issue(&server, &member, one_more).await;
    assert_eq!(full.status, StatusCode::CONFLICT, "{}", full.body);
    assert_eq!(revoke(&server, &member, &helper_id).await, StatusCode::OK);
    assert_eq!(
        whoami(&server, ("authorization", &helper)).await.status,
        StatusCode::UNAUTHORIZED
    );
    let (again, _) = made(&issue(&server, &member, one_more).await);

    // Taken out of the roster, their programs end.
    assert_eq!(whoami(&server, ("authorization", &again)).await.status, 200);
    *people.write().unwrap() = Roster::of_tokens([("phone".to_string(), Role::Operator)]);
    assert_eq!(
        whoami(&server, ("authorization", &again)).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn a_members_programs_page_offers_only_what_they_may_issue() {
    let store = Arc::new(MemoryStore::default());
    let server = with_credentials(&store, &three_tokens());
    let (_, lab_id) = made(
        &issue(
            &server,
            &bearer(OPERATOR),
            r#"{"name":"lab","kind":"agent"}"#,
        )
        .await,
    );
    let (kid, _) = sign_in(&server, MEMBER, PHONE, false).await;
    let page = call(&server, "GET", "/credentials", &[("cookie", &kid)], "").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    for offered in [
        "value=\"member\"",
        "value=\"agent\"",
        "value=\"client\"",
        "name=\"reads_messages\"",
        "name=\"reads_photos\"",
        "name=\"reads_study\"",
        "name=\"reads_files\"",
        "name=\"reads_apps\"",
        "href=\"/credentials\"",
    ] {
        assert!(page.body.contains(offered), "{offered}: {}", page.body);
    }
    for kept in [
        "value=\"viewer\"",
        "value=\"operator\"",
        "value=\"machine\"",
        "value=\"app\"",
        ">lab ",
    ] {
        assert!(!page.body.contains(kept), "{kept}: {}", page.body);
    }
    let csrf = csrf_in(&page.body);
    let issued = call(
        &server,
        "POST",
        "/credentials",
        &[("cookie", &kid), FORM],
        &format!(
            "name=reader&kind=agent&role=member&expires_in_days=&reads_study=on&reads_files=on&csrf={csrf}"
        ),
    )
    .await;
    assert_eq!(issued.status, StatusCode::CREATED, "{}", issued.body);
    assert!(issued.body.contains("paapeos_cred_"), "{}", issued.body);
    let list = call(
        &server,
        "GET",
        "/api/v1/credentials",
        &[("authorization", &bearer(MEMBER))],
        "",
    )
    .await;
    let reads = list.json()["credentials"][0]["reads"].clone();
    assert_eq!(
        reads,
        serde_json::json!(["study", "files"]),
        "{}",
        list.body
    );
    // A forged id revokes nothing of another's.
    let revoked = call(
        &server,
        "POST",
        "/credentials/revoke",
        &[("cookie", &kid), FORM],
        &format!("id={lab_id}&csrf={csrf}"),
    )
    .await;
    assert_eq!(revoked.status, StatusCode::SEE_OTHER, "{}", revoked.body);
    assert_eq!(listed(&server, OPERATOR).await, ["lab", "reader"]);
}

#[tokio::test]
async fn a_copied_cookie_does_not_become_an_operators_credential() {
    let store = Arc::new(MemoryStore::default());
    let server = with_credentials(&store, &three_tokens());
    let (cookie, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let headers = [("cookie", cookie.as_str()), FORM];
    let page = call(&server, "GET", "/credentials", &headers, "").await;
    assert!(page.body.contains("name=\"token\" type=\"password\""));
    let csrf = csrf_in(&page.body);
    let form = format!("name=helper&kind=agent&role=operator&expires_in_days=7&csrf={csrf}");
    let refused = call(&server, "POST", "/credentials", &headers, &form).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert!(refused.body.contains("needs your own proof"));
    // What was sent is there to send again.
    assert!(refused.body.contains("value=\"helper\""));
    assert!(refused.body.contains("value=\"operator\" selected"));
    // The API asks for the same.
    let json = [
        ("cookie", cookie.as_str()),
        ("content-type", "application/json"),
        ("x-csrf-token", csrf.as_str()),
    ];
    let body = r#"{"name":"helper","kind":"agent","role":"operator"}"#;
    let refused = call(&server, "POST", "/api/v1/credentials", &json, body).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    assert!(listed(&server, OPERATOR).await.is_empty());
    // One that only reads is issued as before, and one that acts with the
    // proof.
    let form = format!("name=reader&kind=agent&role=viewer&csrf={csrf}");
    let issued = call(&server, "POST", "/credentials", &headers, &form).await;
    assert_eq!(issued.status, StatusCode::CREATED, "{}", issued.body);
    let form = format!("name=helper&kind=agent&role=operator&csrf={csrf}&token={OPERATOR}");
    let issued = call(&server, "POST", "/credentials", &headers, &form).await;
    assert_eq!(issued.status, StatusCode::CREATED, "{}", issued.body);
}

async fn issue_with_cookie(server: &Router, cookie: &str, name: &str) -> Answer {
    let page = super::password_tests::page(server, "/credentials", cookie).await;
    let csrf = csrf_in(&page.body);
    let headers = [
        ("cookie", cookie),
        ("content-type", "application/json"),
        ("x-csrf-token", csrf.as_str()),
    ];
    let body = format!(r#"{{"name":"{name}","kind":"agent","role":"operator"}}"#);
    call(server, "POST", "/api/v1/credentials", &headers, &body).await
}

/// A browser that signed out and came back with the one button typed nothing:
/// what its password confirmed before does not issue a program that acts
/// (ADR 86, 89).
#[tokio::test]
async fn a_browser_reopened_by_its_button_types_its_password_again() {
    let store = Arc::new(MemoryStore::default());
    let server = super::password_tests::lab(&store).await;
    super::password_tests::give(&server, "bo", super::password_tests::GOOD).await;
    let entered = super::password_tests::types(
        &server,
        super::password_tests::NEAR,
        "bo",
        super::password_tests::GOOD,
    )
    .await;
    let (cookie, _) = entered
        .cookie(auth::SESSION_COOKIE)
        .expect("signed in with the password");
    // A moment after the password, it confirms who is there.
    let issued = issue_with_cookie(&server, &cookie, "first").await;
    assert_eq!(issued.status, StatusCode::CREATED, "{}", issued.body);

    // Sign out: the remembered browser is kept for the button.
    let csrf = csrf_in(
        &super::password_tests::page(&server, "/sessions", &cookie)
            .await
            .body,
    );
    let out = call_from(
        &server,
        super::password_tests::NEAR,
        "POST",
        "/logout",
        &[("cookie", cookie.as_str()), FORM],
        &format!("csrf={csrf}"),
    )
    .await;
    assert_eq!(out.location(), "/login", "{}", out.body);
    let (kept, _) = out.cookie(auth::SESSION_COOKIE).expect("kept");
    let known = super::password_tests::page(&server, "/login", &kept).await;
    let sent = super::connecting_tests::drawn(&known.body, "/login/known", "", "");
    let back = call_from(
        &server,
        super::password_tests::NEAR,
        "POST",
        "/login/known",
        &[("cookie", kept.as_str()), FORM],
        &sent,
    )
    .await;
    let (cookie, _) = back.cookie(auth::SESSION_COOKIE).expect("open again");

    // Nothing typed after signing out: the page asks for the password, and a
    // program that acts is not issued.
    let page = super::password_tests::page(&server, "/credentials", &cookie).await;
    assert!(
        page.body.contains("Confirm with your password"),
        "{}",
        page.body
    );
    let refused = issue_with_cookie(&server, &cookie, "second").await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    assert!(
        refused.body.contains("prove first who you are"),
        "{}",
        refused.body
    );
}
