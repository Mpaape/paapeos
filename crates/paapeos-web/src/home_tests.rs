//! What the shell does about other devices and people (ADR 86): who may ask,
//! how a request is answered there, an approval undone, a device added, an
//! invitation and its page, and what a device let in today may not do.

use super::connecting_tests::{drawn, house, open};
use super::*;
use serde_json::json;

const REQUESTS: &str = "/api/v1/device/requests";
const LOCAL: &str = "10.0.0.7:4000";
const PEOPLE: &str = "[people.phone]\nrole = \"operator\"\ndisplay = \"Eva\"\n\n[people.ana]\nrole = \"member\"\ndisplay = \"Ana Lima\"\n";

/// A browser of somebody signed in, as its script asks.
pub(super) struct Home<'a> {
    server: &'a Router,
    cookie: String,
    csrf: String,
}

impl<'a> Home<'a> {
    pub(super) async fn of(server: &'a Router, cookie: &str) -> Home<'a> {
        let page = open(server, cookie, "/sessions").await;
        Home {
            server,
            cookie: cookie.to_string(),
            csrf: csrf_in(&page.body),
        }
    }

    pub(super) async fn ask(&self, method: &str, path: &str, body: Value) -> Answer {
        let headers = [
            ("cookie", self.cookie.as_str()),
            ("x-csrf-token", self.csrf.as_str()),
            ("content-type", "application/json"),
        ];
        let body = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        call(self.server, method, path, &headers, &body).await
    }

    pub(super) async fn look(&self) -> Value {
        let now = self.ask("GET", REQUESTS, Value::Null).await;
        assert_eq!(now.status, StatusCode::OK, "{}", now.body);
        now.json()
    }

    pub(super) async fn answer(&self, id: &str, body: Value) -> Answer {
        self.ask("POST", &format!("{REQUESTS}/{id}"), body).await
    }
}

/// A browser that asks from the local network; its cookie and the code its
/// page shows.
pub(super) async fn asks(server: &Router, body: &str) -> (String, String) {
    let headers = [FORM, SECURE_PAGE, ("user-agent", TV)];
    let asked = call_from(server, LOCAL, "POST", "/login/device", &headers, body).await;
    let (cookie, _) = asked
        .cookie(auth::DEVICE_LOGIN_COOKIE)
        .unwrap_or_else(|| panic!("a request: {}", asked.body));
    let shown = open(server, &cookie, "/login/device").await;
    (cookie, verification_in(&shown.body))
}

/// The device collects what it was given: its session.
async fn collects(server: &Router, waiting: &str) -> String {
    let answer = open(server, waiting, "/login/device").await;
    let session = answer.cookie(auth::SESSION_COOKIE);
    session.unwrap_or_else(|| panic!("in: {}", answer.body)).0
}

async fn is_in(server: &Router, cookie: &str) -> bool {
    whoami(server, ("cookie", cookie)).await.status == StatusCode::OK
}

#[tokio::test]
async fn only_a_browser_of_this_site_reads_and_answers_requests() {
    let (server, phone, _) = house(PEOPLE).await;
    let home = Home::of(&server, &phone).await;
    let (waiting, code) = asks(&server, "name=Ana+Lima").await;
    let id = home.look().await["requests"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let path = format!("{REQUESTS}/{id}");
    let right = json!({ "answer": code }).to_string();
    let json_type = ("content-type", "application/json");
    let bearer = format!("Bearer {OPERATOR}");
    let good = ("x-csrf-token", home.csrf.as_str());
    let its = ("cookie", phone.as_str());
    for (why, headers) in [
        (
            "a token",
            vec![("authorization", bearer.as_str()), json_type],
        ),
        ("no CSRF token", vec![its, json_type]),
        (
            "a wrong one",
            vec![its, json_type, ("x-csrf-token", "0000")],
        ),
        (
            "another origin",
            vec![
                its,
                json_type,
                good,
                ("origin", "https://elsewhere.example"),
            ],
        ),
        (
            "another site",
            vec![its, json_type, good, ("sec-fetch-site", "cross-site")],
        ),
        (
            "a sibling site",
            vec![its, json_type, good, ("sec-fetch-site", "same-site")],
        ),
    ] {
        let refused = call(&server, "POST", &path, &headers, &right).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{why}");
    }
    for headers in [
        vec![("authorization", bearer.as_str())],
        vec![its, ("sec-fetch-site", "cross-site")],
        vec![its, ("origin", "https://elsewhere.example")],
    ] {
        let refused = call(&server, "GET", REQUESTS, &headers, "").await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{headers:?}");
        assert!(!refused.body.contains(&id));
    }
    // A link answers nothing.
    let link = call(&server, "GET", &format!("{path}?answer={code}"), &[its], "").await;
    assert_eq!(link.status, StatusCode::OK);
    // None of it was an answer: the right one still is.
    assert_eq!(home.look().await["requests"][0]["id"], id.as_str());
    let given = home.answer(&id, json!({ "answer": code })).await;
    assert_eq!(given.status, StatusCode::OK, "{}", given.body);
    assert!(is_in(&server, &collects(&server, &waiting).await).await);
}

#[tokio::test]
async fn a_request_says_what_asks_and_how_it_is_answered() {
    let (server, phone, _) = house(PEOPLE).await;
    let home = Home::of(&server, &phone).await;
    let empty = home.look().await;
    assert_eq!(empty["requests"], json!([]));
    assert_eq!(
        (&empty["devices"], &empty["offer"]),
        (&json!(1), &Value::Null)
    );

    // Somebody new: three codes, one of them right.
    let (_, code) = asks(&server, "name=Bo").await;
    let now = home.look().await;
    let one = &now["requests"][0];
    assert_eq!(one["whom"], "Bo · new user");
    assert_eq!(one["access"], "Member: applications and media");
    assert_eq!(
        (&one["answer"], &one["local"]),
        (&json!("choose"), &json!(true))
    );
    let meta = one["meta"].as_str().unwrap();
    assert_eq!(meta, "Linux computer · 10.0.0.7 · local network");
    let choices = one["choices"].as_array().unwrap();
    assert!(
        choices.len() == 3 && choices.contains(&json!(code)),
        "{now}"
    );
    // Somebody who exists: the code is typed, and never sent here.
    let (_, code) = asks(&server, "name=ana+lima").await;
    let now = home.look().await;
    assert_eq!(
        (&now["more"], &now["requests"][0]["whom"]),
        (&json!(1), &json!("Ana Lima"))
    );
    assert_eq!(now["requests"][0]["answer"], "type");
    assert_eq!(now["requests"][0]["choices"], Value::Null);
    assert!(!now["requests"][0]
        .to_string()
        .contains(&format!("\"{code}\"")));

    // What may be set, and how that is answered: more than a member is typed.
    let id = now["requests"][1]["id"].as_str().unwrap();
    let set = format!("{REQUESTS}/{id}?who=new&role=viewer&term=today");
    let set = home.ask("GET", &set, Value::Null).await.json();
    assert_eq!(set["request"]["answer"], "type");
    assert_eq!(set["request"]["choices"], Value::Null);
    assert_eq!(set["request"]["today"], true);
    assert_eq!(
        set["request"]["access"],
        "Viewer: reads the whole system · today only"
    );
    let users: Vec<&str> = set["users"]
        .as_array()
        .unwrap()
        .iter()
        .map(|user| user["user"].as_str().unwrap())
        .collect();
    assert!(
        users.starts_with(&["new", "me"]) && users.contains(&"person:ana"),
        "{users:?}"
    );
    assert_eq!(set["roles"].as_array().unwrap().len(), 3);
    let nobody = format!("{REQUESTS}/{id}?who=person:nobody");
    let nobody = home.ask("GET", &nobody, Value::Null).await;
    assert_eq!(nobody.status, StatusCode::NOT_FOUND);

    // A member sees only what names them.
    let (_, _) = asks(&server, "name=Bea").await;
    let ana = redeemed(&server, &home, "Ana Lima").await;
    let hers = Home::of(&server, &ana).await.look().await;
    assert_eq!(hers["requests"].as_array().unwrap().len(), 1, "{hers}");
    assert_eq!(hers["requests"][0]["whom"], "Ana Lima · you");
    assert_eq!(hers["invitations"], json!([]));
}

/// The session of whoever `home` invites as `name`, who exists already.
async fn redeemed(server: &Router, home: &Home<'_>, name: &str) -> String {
    let made = home
        .ask(
            "POST",
            "/api/v1/device/invitations",
            json!({ "name": name, "role": "member" }),
        )
        .await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    let made = made.json();
    let ticket = made["url"].as_str().unwrap().split('#').nth(1).unwrap();
    let sent = format!("ticket={ticket}");
    let headers = [FORM, ("user-agent", PHONE)];
    let entered = call(server, "POST", "/device/enrol", &headers, &sent).await;
    entered.cookie(auth::SESSION_COOKIE).expect("in").0
}

#[tokio::test]
async fn a_wrong_code_a_refusal_and_a_choice_where_one_types_let_nobody_in() {
    let (server, phone, _) = house(PEOPLE).await;
    let home = Home::of(&server, &phone).await;
    let newest = || async {
        let now = home.look().await;
        now["requests"][0]["id"].as_str().unwrap().to_string()
    };
    // The right code, sent as chosen where it must be typed.
    let (waiting, code) = asks(&server, "name=Ana+Lima").await;
    let sent = json!({ "answer": code, "chosen": true });
    let wrong = home.answer(&newest().await, sent).await;
    assert_eq!(
        (wrong.status, &wrong.json()["code"]),
        (StatusCode::CONFLICT, &json!("mismatch"))
    );
    let ended = open(&server, &waiting, "/login/device").await;
    assert!(
        ended.body.contains("The code given does not match."),
        "{}",
        ended.body
    );
    assert_eq!(home.look().await["requests"], json!([]), "one answer each");
}

#[tokio::test]
async fn a_refusal_ends_the_request() {
    let (server, phone, _) = house(PEOPLE).await;
    let home = Home::of(&server, &phone).await;
    let (waiting, _) = asks(&server, "name=Bo").await;
    let id = home.look().await["requests"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let refused = home.answer(&id, json!({ "refuse": true })).await;
    assert_eq!(refused.status, StatusCode::OK, "{}", refused.body);
    let ended = open(&server, &waiting, "/login/device").await;
    assert!(ended.body.contains("Access refused"), "{}", ended.body);
    let again = home.answer(&id, json!({ "refuse": true })).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn nobody_is_offered_to_undo_the_device_they_hold() {
    let (server, phone, _) = house(PEOPLE).await;
    let home = Home::of(&server, &phone).await;
    let (waiting, code) = asks(&server, "name=Eva").await;
    let id = home.look().await["requests"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let given = home.answer(&id, json!({ "answer": code })).await;
    assert_eq!(given.status, StatusCode::OK, "{}", given.body);
    let other = collects(&server, &waiting).await;
    let other = Home::of(&server, &other).await;
    assert_eq!(other.look().await["approvals"], json!([]));
    let here = home.look().await;
    assert_eq!(here["approvals"][0]["id"], json!(id), "{here}");
}

#[tokio::test]
async fn a_notice_of_a_request_is_in_the_readers_words_and_ends_with_it() {
    let (server, phone, _) = house(PEOPLE).await;
    let home = Home::of(&server, &phone).await;
    let (_, code) = asks(&server, "name=Ana+Lima").await;
    let id = home.look().await["requests"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let read = || async {
        let headers = [
            ("cookie", phone.as_str()),
            ("x-csrf-token", home.csrf.as_str()),
            ("accept-language", "pt-BR"),
        ];
        let read = call(&server, "GET", "/api/v1/notifications", &headers, "").await;
        let read = read.json()["notifications"].as_array().unwrap().clone();
        let page = call(&server, "GET", "/notifications", &headers, "").await;
        (read, page.body.matches("Requer ação").count())
    };
    let (told, needs) = read().await;
    assert_eq!(told[0]["event"]["kind"], "device_asking");
    let text = "Firefox · Linux solicita acesso, de 10.0.0.7.";
    assert_eq!(
        (&told[0]["event"]["text"], &told[0]["event"]["over"]),
        (&json!(text), &json!(false))
    );
    assert_eq!(needs, 1);
    let given = home.answer(&id, json!({ "answer": code }));
    assert_eq!(given.await.status, StatusCode::OK);
    let (told, needs) = read().await;
    let asked = told
        .iter()
        .find(|one| one["event"]["kind"] == "device_asking");
    assert_eq!(asked.unwrap()["event"]["over"], true);
    let admitted = told
        .iter()
        .find(|one| one["event"]["kind"] == "device_admitted");
    let text = &admitted.unwrap()["event"]["text"];
    assert_eq!(
        text,
        "Acesso aprovado para Ana Lima, por phone: Firefox · Linux."
    );
    assert_eq!(needs, 0, "answered: it asks for nobody any more");
}

#[tokio::test]
async fn an_approval_is_undone_and_the_device_is_told() {
    let (server, phone, store) = house(PEOPLE).await;
    let home = Home::of(&server, &phone).await;
    let let_in = |collected: bool| {
        let (server, home) = (&server, &home);
        async move {
            let (waiting, code) = asks(server, "name=Ana+Lima").await;
            let id = home.look().await["requests"][0]["id"]
                .as_str()
                .unwrap()
                .to_string();
            let given = home.answer(&id, json!({ "answer": code })).await;
            let line = &given.json()["approved"]["line"];
            assert_eq!(line, "Ana Lima · Member");
            let cookie = if collected {
                collects(server, &waiting).await
            } else {
                waiting
            };
            (id, cookie)
        }
    };
    let undo = |id: &str| format!("/api/v1/device/approvals/{id}/undo");

    // Undone after the device was in: it is out, and its next page says so.
    let (id, ana) = let_in(true).await;
    let listed = home.look().await["approvals"].clone();
    assert_eq!(
        (&listed[0]["id"], &listed[0]["mine"]),
        (&json!(id), &json!(true))
    );
    assert!(is_in(&server, &ana).await);
    let undone = home.ask("POST", &undo(&id), json!({})).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    assert!(!is_in(&server, &ana).await);
    let state = open(&server, &ana, "/login/device/state").await;
    assert_eq!(state.json()["state"], "removed");
    let asked = open(&server, &ana, "/sessions").await;
    let told = open(&server, &ana, asked.location()).await;
    for text in [
        "Access removed",
        "The administrator removed this device.",
        "value=\"Ana Lima\"",
    ] {
        assert!(told.body.contains(text), "{text}: {}", told.body);
    }
    assert_eq!(max_age(&told.cookie(auth::SESSION_COOKIE).unwrap().1), 0);
    // Said once.
    let page = open(&server, &ana, "/login").await;
    assert!(!page.body.contains("Access removed"), "{}", page.body);
    assert_eq!(home.look().await["approvals"], json!([]));
    let again = home.ask("POST", &undo(&id), json!({})).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);

    // Undone before the device came for it.
    let (id, waiting) = let_in(false).await;
    let undone = home.ask("POST", &undo(&id), json!({})).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    let told = open(&server, &waiting, "/login/device").await;
    assert!(told.body.contains("Access removed"), "{}", told.body);
    assert!(told.cookie(auth::SESSION_COOKIE).is_none());

    // What it approved in turn goes with it, and nobody else undoes it.
    let (id, ana) = let_in(true).await;
    let hers = Home::of(&server, &ana).await;
    let (waiting, code) = asks(&server, "name=Ana+Lima").await;
    let second = hers.look().await["requests"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let given = hers.answer(&second, json!({ "answer": code })).await;
    assert_eq!(given.status, StatusCode::OK, "{}", given.body);
    let tablet = collects(&server, &waiting).await;
    let (tv, _) = sign_in(&server, VIEWER, TV, true).await;
    let tv = Home::of(&server, &tv).await;
    let refused = tv.ask("POST", &undo(&id), json!({})).await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND);
    home.ask("POST", &undo(&id), json!({})).await;
    assert!(!is_in(&server, &ana).await && !is_in(&server, &tablet).await);
    let log = store.recent(60).await.unwrap();
    for action in ["device.approve", "device.undo", "session.revoke"] {
        assert!(log.iter().any(|event| event.action == action), "{action}");
    }
}

#[tokio::test]
async fn the_address_of_add_device_gives_nothing_but_whose_it_is() {
    let (server, phone, _) = house(PEOPLE).await;
    let home = Home::of(&server, &phone).await;
    let offered = home.ask("POST", "/api/v1/device/offer", json!({})).await;
    assert_eq!(offered.status, StatusCode::OK, "{}", offered.body);
    let offered = offered.json();
    let url = offered["url"].as_str().unwrap();
    let marker = url.split("/login?add=").nth(1).unwrap();
    assert_eq!(marker.len(), 4, "16 bits: {url}");
    assert!(offered["qr"]["path"].as_str().is_some());

    // The page asks by itself, and says nothing of whose it is.
    let page = open(&server, "", &format!("/login?add={marker}")).await;
    assert!(page.body.contains("data-ask"), "{}", page.body);
    assert!(!page.body.contains("Eva"), "{}", page.body);
    let sent = drawn(&page.body, "/login/device", "", "");
    let (waiting, code) = asks(&server, &sent).await;
    let shown = open(&server, &waiting, "/login/device").await;
    assert!(!shown.body.contains("Eva"), "{}", shown.body);

    // Its owner's sheet knows it; the code is typed, for a member too.
    let now = home.look().await;
    let one = &now["requests"][0];
    assert_eq!(
        (&one["added"], &one["whom"]),
        (&json!(true), &json!("Eva · you"))
    );
    assert_eq!(
        (&one["answer"], &one["choices"]),
        (&json!("type"), &Value::Null)
    );
    let id = one["id"].as_str().unwrap();
    let less = format!("{REQUESTS}/{id}?role=member");
    let less = home.ask("GET", &less, Value::Null).await.json();
    assert_eq!(less["request"]["answer"], "type");

    // A second device with the same address is refused, and its owner told.
    let headers = [FORM, SECURE_PAGE, ("user-agent", PHONE)];
    let peer = "10.0.0.8:4000";
    let second = call_from(&server, peer, "POST", "/login/device", &headers, &sent).await;
    assert_eq!(second.status, StatusCode::CONFLICT);
    assert!(second.body.contains("Another device read this code first."));
    assert!(second.cookie(auth::DEVICE_LOGIN_COOKIE).is_none());
    assert_eq!(home.look().await["offer"]["contested"], true);

    let given = home.answer(id, json!({ "answer": code })).await;
    assert_eq!(given.status, StatusCode::OK, "{}", given.body);
    let laptop = collects(&server, &waiting).await;
    assert_eq!(
        whoami(&server, ("cookie", &laptop)).await.json()["role"],
        "operator"
    );
    assert_eq!(home.look().await["devices"], 2);

    // Closed, or of nobody: the ordinary page, where a name is typed.
    home.ask("DELETE", "/api/v1/device/offer", Value::Null)
        .await;
    for marker in [marker, "ffff", "%3Cb%3E"] {
        let page = open(&server, "", &format!("/login?add={marker}")).await;
        assert!(page.body.contains("name=\"name\""), "{}", page.body);
        assert!(!page.body.contains("data-ask"));
        let sent = format!("add={marker}");
        let refused = call(&server, "POST", "/login/device", &headers, &sent).await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{marker}");
    }
}

#[tokio::test]
async fn an_invitation_lasts_by_its_role_and_only_a_members_is_a_link() {
    let roster = format!("{PEOPLE}\n[people.vic]\nrole = \"viewer\"\n");
    let (server, phone, _) = house(&roster).await;
    let home = Home::of(&server, &phone).await;
    let invite = |name: &'static str| {
        let body = json!({ "name": name, "role": "member" });
        home.ask("POST", "/api/v1/device/invitations", body)
    };
    let member = invite("Ana Lima").await.json();
    assert_eq!(member["expires_in"], 24 * 3600);
    assert_eq!(member["title"], "Invitation for Ana Lima");
    assert_eq!(member["terms"], "Member · valid for 24 hours · single use");
    assert!(member["url"].as_str().unwrap().contains("/device/enrol#"));
    // What somebody is, not what was asked, says how it is given.
    for name in ["vic", "Eva"] {
        let full = invite(name).await.json();
        assert_eq!(full["expires_in"], 600, "{full}");
        assert_eq!(full["url"], Value::Null, "{full}");
        assert!(full["qr"]["path"].as_str().is_some());
    }
    let waits = home.look().await["invitations"].clone();
    assert_eq!(waits.as_array().unwrap().len(), 3);
    // The page in Settings follows the same rule.
    for (name, link) in [("ana", true), ("vic", false)] {
        let sent = format!("csrf={}&person={name}", home.csrf);
        let headers = [("cookie", phone.as_str()), FORM];
        let made = call(&server, "POST", "/device/invite", &headers, &sent).await;
        assert_eq!(made.status, StatusCode::OK, "{}", made.body);
        assert_eq!(made.body.contains("/device/enrol#"), link, "{}", made.body);
    }

    // Taken back, it lets nobody in.
    let ticket = member["url"].as_str().unwrap().split('#').nth(1).unwrap();
    let path = format!(
        "/api/v1/device/invitations/{}",
        member["id"].as_str().unwrap()
    );
    let gone = home.ask("DELETE", &path, Value::Null).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.body);
    let sent = format!("ticket={ticket}");
    let late = call(&server, "POST", "/device/enrol", &[FORM], &sent).await;
    assert_eq!(late.status, StatusCode::GONE);

    // Only an operator invites, takes back or sees them.
    let (tv, _) = sign_in(&server, VIEWER, TV, true).await;
    let tv = Home::of(&server, &tv).await;
    let body = json!({ "name": "Ana Lima", "role": "member" });
    let refused = tv.ask("POST", "/api/v1/device/invitations", body).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(tv.look().await["invitations"], json!([]));
}

#[tokio::test]
async fn the_page_of_an_invitation_learns_a_name_and_nothing_else() {
    let (server, phone, _) = house(PEOPLE).await;
    let home = Home::of(&server, &phone).await;
    let body = json!({ "name": "Ana Lima", "role": "member" });
    let made = home.ask("POST", "/api/v1/device/invitations", body).await;
    let made = made.json();
    let ticket = made["url"].as_str().unwrap().split('#').nth(1).unwrap();
    let name = |ticket: String, more: Vec<(&'static str, &'static str)>| {
        let server = &server;
        async move {
            let mut headers = vec![FORM];
            headers.extend(more);
            let sent = format!("ticket={ticket}");
            call(server, "POST", "/device/enrol/name", &headers, &sent).await
        }
    };
    let told = name(ticket.to_string(), vec![]).await;
    assert_eq!(
        told.json(),
        json!({ "name": "Ana Lima" }),
        "not the role, not who invited"
    );
    for foreign in [
        ("origin", "https://elsewhere.example"),
        ("sec-fetch-site", "cross-site"),
    ] {
        let refused = name(ticket.to_string(), vec![foreign]).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN);
        assert!(!refused.body.contains("Ana"));
    }
    // Asking spent nothing: it signs in.
    let sent = format!("ticket={ticket}");
    let entered = call(&server, "POST", "/device/enrol", &[FORM], &sent).await;
    assert!(
        entered.cookie(auth::SESSION_COOKIE).is_some(),
        "{}",
        entered.body
    );
    // Spent, unknown and no ticket at all are one answer.
    let spent = name(ticket.to_string(), vec![]).await;
    let unknown = name("0".repeat(64), vec![]).await;
    let nothing = name("nothing".into(), vec![]).await;
    for late in [&spent, &unknown, &nothing] {
        assert_eq!(
            (late.status, late.body.as_str()),
            (StatusCode::GONE, spent.body.as_str())
        );
    }
    // The page is the same for every one, and says it is over when told so.
    let page = open(&server, "", "/device/enrol").await.body;
    assert!(
        page.contains("data-enrolment=\"held\"") && !page.contains("Ana"),
        "{page}"
    );
    let over = open(&server, "", "/device/enrol?over=1").await.body;
    for text in [
        "Invitation expired",
        "Request access from the administrator.",
        "name=\"name\"",
    ] {
        assert!(over.contains(text), "{text}: {over}");
    }
}

#[tokio::test]
async fn a_device_let_in_today_neither_makes_administrators_nor_removes_older_devices() {
    let (server, phone, store) = house(PEOPLE).await;
    let home = Home::of(&server, &phone).await;
    let (old, _) = sign_in(&server, VIEWER, TV, true).await;
    // Sessions tell their age in seconds: those are older by one.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    // The administrator's own second device, let in a moment ago.
    let (waiting, code) = asks(&server, "name=Eva").await;
    let id = home.look().await["requests"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    home.answer(&id, json!({ "answer": code })).await;
    let new = collects(&server, &waiting).await;
    let new = Home::of(&server, &new).await;
    let now = new.look().await;
    assert!(now["first_day"].as_str().is_some(), "{now}");

    let says = |answer: &Answer| {
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{}", answer.body);
        assert!(answer.body.contains("added today"), "{}", answer.body);
    };
    // Approve as administrator or viewer.
    let (_, code) = asks(&server, "name=Bo").await;
    let id = new.look().await["requests"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    for role in ["operator", "viewer"] {
        let sent = json!({ "answer": code, "user": "new", "role": role });
        says(&new.answer(&id, sent).await);
    }
    // Add another device of the administrator's, or invite as one.
    says(&new.ask("POST", "/api/v1/device/offer", json!({})).await);
    let body = json!({ "name": "Eva", "role": "operator" });
    says(&new.ask("POST", "/api/v1/device/invitations", body).await);
    // End a session older than itself.
    let sessions = new.ask("GET", "/api/v1/sessions", Value::Null).await.json();
    let sessions = sessions["sessions"]["data"].as_array().unwrap().clone();
    let older = sessions.iter().filter(|one| one["current"] == false);
    for one in older {
        let path = format!("/api/v1/sessions/{}", one["id"].as_str().unwrap());
        says(&new.ask("DELETE", &path, Value::Null).await);
    }
    assert!(is_in(&server, &old).await && is_in(&server, &phone).await);
    // A loop of refusals does not fill the audit log.
    for _ in 0..30 {
        let body = json!({ "name": "Eva", "role": "operator" });
        says(&new.ask("POST", "/api/v1/device/invitations", body).await);
    }
    let rows = store.recent(200).await.unwrap();
    let rows = rows.iter().filter(|event| event.action == "device.admit");
    assert_eq!(rows.count(), 11, "ten, and the limiter's");
    // The older device does all of it, and undoes the new one.
    assert_eq!(home.look().await["first_day"], Value::Null);
    let offered = home.ask("POST", "/api/v1/device/offer", json!({})).await;
    assert_eq!(offered.status, StatusCode::OK);
}

/// Five minutes after who answers proved who they are, a program that may act
/// has the way to the proof in the place of its code, and an answer without it
/// spends nothing.
#[tokio::test]
async fn a_program_that_may_act_shows_the_way_to_the_proof_first() {
    use paapeos_core::ports::SessionStore;
    let roster = format!("{PEOPLE}\n[people.leo]\nrole = \"operator\"\n");
    let (server, phone, store) = house(&roster).await;
    let home = Home::of(&server, &phone).await;
    let asked = "client_id=paapeos&device_name=laptop&name=leo";
    let asked = call(&server, "POST", "/api/v1/device/code", &[FORM], asked).await;
    let code = asked.json()["user_code"].as_str().unwrap().to_string();
    let signed_in = |ago: u64| {
        let store = store.clone();
        async move {
            let mut record = store.sessions().await.unwrap().remove(0);
            record.created_at = paapeos_core::model::time::now_unix() - ago;
            let at = record.version;
            assert!(store.save(&record, Some(at)).await.unwrap());
        }
    };
    let request = || async { home.look().await["requests"][0].clone() };
    let now = request().await;
    assert_eq!(
        (&now["role"], &now["prove"]),
        (&json!("operator"), &Value::Null)
    );
    signed_in(301).await;
    let now = request().await;
    let id = now["id"].as_str().unwrap();
    let way = format!(
        "/login?why=prove&next={}",
        percent_encode(&format!("/device?code={id}&who=person%3Aleo&role=operator"))
    );
    assert_eq!(now["prove"]["url"], way.as_str());
    assert_eq!(now["how"], "Full access: confirm first that it is you.");
    let early = home.answer(id, json!({ "answer": code })).await;
    assert_eq!(early.status, StatusCode::FORBIDDEN, "{}", early.body);
    assert_eq!(early.json()["code"], "proof");
    signed_in(0).await;
    assert_eq!(request().await["prove"], Value::Null);
    let given = home.answer(id, json!({ "answer": code })).await;
    assert_eq!(given.status, StatusCode::OK, "{}", given.body);
}

/// The device an administrator's or a viewer's invitation lets in ends with the
/// session that made it: one redeemed after that session is gone would have
/// nothing left to end with.
#[tokio::test]
async fn an_invitation_that_reads_everything_ends_with_the_session_that_made_it() {
    let roster = format!("{PEOPLE}\n[people.vic]\nrole = \"viewer\"\n");
    let store = Arc::new(MemoryStore::default());
    // Its ticket is only in a QR code on that screen: it is read here instead.
    let mut within = None;
    let keep = |auth: Auth| {
        within = Some(auth.clone());
        auth
    };
    let server = server_of(&store, &both_tokens(), keep, &roster, Providers::default()).await;
    let within = within.unwrap();
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let home = Home::of(&server, &phone).await;
    let (copied, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let session = session_id(&server, &copied).await;
    let eva = Principal {
        name: "phone".into(),
        role: Role::Operator,
    };
    let invites = |name: &'static str| {
        let (within, session, eva) = (&within, &session, &eva);
        async move {
            let made = within.invite_person_with_session(eva, session, name, false);
            format!("ticket={}", made.await.unwrap().0)
        }
    };
    let (kept, viewer, member) = (
        invites("vic").await,
        invites("vic").await,
        invites("ana").await,
    );
    let redeem = |sent: String| {
        let server = &server;
        async move { call(server, "POST", "/device/enrol", &[FORM], &sent).await }
    };
    // While that session lasts it lets them in.
    let vic = redeem(kept).await.cookie(auth::SESSION_COOKIE).expect("in");
    assert!(is_in(&server, &vic.0).await);
    let path = format!("/api/v1/sessions/{session}");
    let ended = home.ask("DELETE", &path, Value::Null).await;
    assert_eq!(ended.status, StatusCode::OK, "{}", ended.body);
    assert!(!is_in(&server, &vic.0).await);

    let late = redeem(viewer).await;
    assert_eq!(late.status, StatusCode::GONE, "{}", late.body);
    assert!(late.cookie(auth::SESSION_COOKIE).is_none());
    // A member's was sent to them, and stays good.
    let ana = redeem(member).await;
    assert!(ana.cookie(auth::SESSION_COOKIE).is_some(), "{}", ana.body);
}

/// Nobody proves again who they are to approve (ADR 86): a copied cookie must
/// leave no administrator nor reader behind once its session is ended.
#[tokio::test]
async fn who_reads_everything_ends_with_the_session_that_let_them_in_and_a_member_stays() {
    let roster = format!("{PEOPLE}\n[people.vic]\nrole = \"viewer\"\n");
    let (server, phone, _) = house(&roster).await;
    let (copied, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let thief = Home::of(&server, &copied).await;
    let mut let_in = Vec::new();
    for name in ["vic", "Ana+Lima"] {
        let (waiting, code) = asks(&server, &format!("name={name}")).await;
        let id = thief.look().await["requests"][0]["id"].clone();
        let answered = thief.answer(id.as_str().unwrap(), json!({ "answer": code }));
        assert_eq!(answered.await.status, StatusCode::OK, "{name}");
        let_in.push(collects(&server, &waiting).await);
    }
    assert!(is_in(&server, &let_in[0]).await && is_in(&server, &let_in[1]).await);
    let home = Home::of(&server, &phone).await;
    let path = format!("/api/v1/sessions/{}", session_id(&server, &copied).await);
    let ended = home.ask("DELETE", &path, Value::Null).await;
    assert_eq!(ended.status, StatusCode::OK, "{}", ended.body);
    assert!(!is_in(&server, &let_in[0]).await, "the viewer");
    assert!(is_in(&server, &let_in[1]).await, "the member");
}

/// Undoing takes out the user an approval made only when nothing else is theirs.
#[tokio::test]
async fn an_account_at_the_provider_or_a_device_about_to_come_in_is_something_of_theirs() {
    let roster = "[people.bo]\nrole = \"member\"\n\n[people.caio]\nrole = \"member\"\naccounts = [\"caio@example.org\"]\n";
    let store = Arc::new(MemoryStore::default());
    let mut within = None;
    let keep = |auth: Auth| {
        within = Some(auth.clone());
        auth
    };
    let server = server_of(&store, &both_tokens(), keep, roster, Providers::default()).await;
    let within = within.unwrap();
    assert!(within.has_nothing_else("bo", Role::Member).await);
    assert!(!within.has_nothing_else("caio", Role::Member).await);
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let home = Home::of(&server, &phone).await;
    let (_, code) = asks(&server, "name=bo").await;
    let id = home.look().await["requests"][0]["id"].clone();
    let given = home.answer(id.as_str().unwrap(), json!({ "answer": code }));
    assert_eq!(given.await.status, StatusCode::OK);
    assert!(!within.has_nothing_else("bo", Role::Member).await);
}

#[tokio::test]
async fn a_device_that_does_not_approve_is_shown_nothing_and_answers_nothing() {
    let (server, phone, _) = house(PEOPLE).await;
    let home = Home::of(&server, &phone).await;
    let (_, code) = asks(&server, "name=Ana+Lima").await;
    let id = home.look().await["requests"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let page = open(&server, &phone, "/sessions").await;
    assert!(page.body.contains("This device does not approve requests"));
    let sent = drawn(&page.body, "/sessions/approves", "", "");
    let headers = [("cookie", phone.as_str()), FORM];
    let without = call(&server, "POST", "/sessions/approves", &headers, "never=on").await;
    assert!(
        !without.location().contains("done"),
        "{}",
        without.location()
    );
    let set = call(&server, "POST", "/sessions/approves", &headers, &sent).await;
    assert_eq!(set.status, StatusCode::SEE_OTHER, "{}", set.body);
    assert_eq!(home.look().await["requests"], json!([]));
    let refused = home.answer(&id, json!({ "answer": code })).await;
    assert_eq!(
        (refused.status, &refused.json()["code"]),
        (StatusCode::FORBIDDEN, &json!("never"))
    );
    // Nor does it show an address whose request it would never show.
    let offered = home.ask("POST", "/api/v1/device/offer", json!({})).await;
    assert_eq!(
        (offered.status, &offered.json()["code"]),
        (StatusCode::FORBIDDEN, &json!("never"))
    );
    // Of this device alone: another one of theirs still answers.
    let (laptop, _) = sign_in(&server, OPERATOR, TV, true).await;
    let laptop = Home::of(&server, &laptop).await;
    assert_eq!(laptop.look().await["requests"].as_array().unwrap().len(), 1);
    // And back.
    let page = open(&server, &phone, "/sessions").await;
    let sent = drawn(&page.body, "/sessions/approves", "", "");
    call(&server, "POST", "/sessions/approves", &headers, &sent).await;
    let given = home.answer(&id, json!({ "answer": code })).await;
    assert_eq!(given.status, StatusCode::OK, "{}", given.body);
}

#[path = "sign_in_rules_tests.rs"]
mod rules;
