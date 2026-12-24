//! Connecting, as a person meets it: only what a page draws is sent, and
//! what is refused says what to do and forgets nothing.

use super::*;

/// The value of `attribute` in one HTML tag.
fn attribute(tag: &str, attribute: &str) -> Option<String> {
    let from = tag.find(&format!(" {attribute}=\""))? + attribute.len() + 3;
    Some(tag[from..].split('"').next()?.replace("&amp;", "&"))
}

/// What a browser sends of the form of `page` that posts to `action`: the
/// fields drawn, in it or elsewhere for it, with `typed` in what is typed, and
/// `more` for what is chosen or pressed.
fn drawn(page: &str, action: &str, typed: &str, more: &str) -> String {
    let form = page
        .split("<form ")
        .skip(1)
        .find(|form| form.contains(&format!("action=\"{action}\"")))
        .unwrap_or_else(|| panic!("no form for {action}: {page}"));
    let id = attribute(&format!(" {}", form.split('>').next().unwrap()), "id");
    let form = form.split("</form>").next().unwrap();
    let elsewhere = page.split("<input").skip(1).filter(|tag| {
        let its = attribute(tag.split('>').next().unwrap(), "form");
        its.is_some() && its == id
    });
    let mut sent = String::new();
    for tag in form.split("<input").skip(1).chain(elsewhere) {
        let tag = tag.split('>').next().unwrap();
        let name = attribute(tag, "name").unwrap();
        match attribute(tag, "type").as_deref() {
            Some("checkbox") => {}
            Some("password") => sent.push_str(&format!("&{name}={typed}")),
            _ if name == "typed" => sent.push_str(&format!("&{name}={typed}")),
            _ => sent.push_str(&format!(
                "&{name}={}",
                percent_encode(&attribute(tag, "value").unwrap_or_default())
            )),
        }
    }
    format!("{}{more}", sent.trim_start_matches('&'))
}

async fn open(server: &Router, cookie: &str, path: &str) -> Answer {
    call(server, "GET", path, &[("cookie", cookie)], "").await
}

async fn house(roster: &str) -> (Router, String, Arc<MemoryStore>) {
    let store = Arc::new(MemoryStore::default());
    let server = server_with_people(&store, roster).await;
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    (server, phone, store)
}

#[tokio::test]
async fn what_the_page_draws_is_enough_to_let_a_persons_device_in() {
    let (server, phone, _) = house("[people.ana]\nrole = \"member\"\n").await;
    let code = ask_for_a_code(&server, "ana-phone").await;
    let user_code = code["user_code"].as_str().unwrap();
    let path = format!("/device?code={user_code}&for=ana");
    let page = open(&server, &phone, &path).await;
    let headers = [("cookie", phone.as_str()), FORM];
    // With nothing typed nothing is answered: the request still waits.
    let sent = drawn(&page.body, "/device", "", "&decision=approve");
    let empty = call(&server, "POST", "/device", &headers, &sent).await;
    assert_eq!(empty.status, StatusCode::BAD_REQUEST);
    let shown = code["verification_code"].as_str().unwrap();
    let sent = drawn(&page.body, "/device", shown, "&decision=approve");
    let approved = call(&server, "POST", "/device", &headers, &sent).await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    let device_code = code["device_code"].as_str().unwrap();
    let credential = poll(&server, device_code).await.json();
    assert_eq!(credential["name"], "ana");
    assert_eq!(credential["role"], "member");
}

#[tokio::test]
async fn the_approval_page_never_forgets_whom_the_device_is_for() {
    let (server, phone, _) = house("[people.ana]\nrole = \"member\"\n").await;
    let mistyped = open(&server, &phone, "/device?code=BCDF-GHJK&for=ana").await;
    assert_eq!(mistyped.status, StatusCode::NOT_FOUND);
    assert!(mistyped.body.contains("name=\"for\" value=\"ana\""));
    // A name that is nobody's is said, never taken for the approver.
    let code = ask_for_a_code(&server, "zoe-phone").await;
    let user_code = code["user_code"].as_str().unwrap();
    let nobody = open(
        &server,
        &phone,
        &format!("/device?code={user_code}&for=zoe"),
    )
    .await;
    assert_eq!(nobody.status, StatusCode::NOT_FOUND);
    assert!(nobody.body.contains("No user with this name."));
    assert!(!nobody.body.contains("value=\"approve\""));
    let (tv, _) = sign_in(&server, VIEWER, TV, true).await;
    let viewer = open(&server, &tv, &format!("/device?code={user_code}&for=ana")).await;
    assert_eq!(viewer.status, StatusCode::FORBIDDEN);
    assert!(!viewer.body.contains("value=\"approve\""));
    // Looked up too often: the way on is the same request.
    let mut last = mistyped;
    for _ in 0..12 {
        last = open(&server, &phone, "/device?code=BCDF-GHJK&for=ana").await;
    }
    assert_eq!(last.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(last.body.contains("Too many attempts. <br>Wait "));
}

#[tokio::test]
async fn what_was_changed_is_what_the_answer_sends() {
    let (server, phone, _) = house("").await;
    let code = ask_for_a_code(&server, "laptop").await;
    let user_code = code["user_code"].as_str().unwrap();
    let page = open(
        &server,
        &phone,
        &format!("/device?code={user_code}&change=on"),
    )
    .await;
    let id = page.body.split("name=\"code\" value=\"").nth(1).unwrap();
    let id = id.split('"').next().unwrap();
    // The form of the choices goes back to the request with what was chosen.
    let set = "who=me&role=operator&name=laptop&reads_photos=on";
    let page = open(&server, &phone, &format!("/device?code={id}&{set}")).await;
    let sent = drawn(&page.body, "/device", user_code, "&decision=approve");
    for field in set.split('&') {
        assert!(sent.contains(field), "{field}: {sent}");
    }
    // And the way to change them again starts from them.
    let link = page.body.split("&amp;change=on").nth(1).unwrap();
    assert!(link.starts_with("&amp;who=me&amp;role=operator&amp;name=laptop&amp;reads_photos=on"));
    let headers = [("cookie", phone.as_str()), FORM];
    let approved = call(&server, "POST", "/device", &headers, &sent).await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    let credential = poll(&server, code["device_code"].as_str().unwrap())
        .await
        .json();
    assert_eq!(credential["name"], "phone/laptop");
    assert_eq!(credential["role"], "operator");
}

#[tokio::test]
async fn whoever_is_no_administrator_only_lets_in_a_device_of_their_own() {
    let (server, _, store) = house("[people.ana]\nrole = \"member\"\n").await;
    let cookie = member_cookie(&server, &store).await;
    // A request that names somebody else is not theirs to see.
    let bo = bo_asks(&server, "").await;
    let none = open(&server, &cookie, "/device").await;
    assert!(none.body.contains("No access request."), "{}", none.body);
    let asked = ask(&server, "", "name=ANA").await;
    let waiting = asked.cookie(auth::DEVICE_LOGIN_COOKIE).unwrap().0;
    let page = open(&server, &cookie, "/device").await;
    assert!(page.body.contains("ana \u{b7} you"), "{}", page.body);
    assert!(page.body.contains("name=\"role\" value=\"member\""));
    assert!(!page.body.contains("requests</a>"), "Bo's is not counted");
    // Nor is there anybody, or any other role, to choose.
    let link = page.body.split("href=\"/device?code=").nth(1).unwrap();
    let link = link.split('"').next().unwrap().replace("&amp;", "&");
    let change = open(&server, &cookie, &format!("/device?code={link}")).await;
    assert!(change.body.contains("name=\"who\" value=\"me\""));
    assert!(!change.body.contains("value=\"person:") && !change.body.contains("value=\"new\""));
    assert!(
        !change.body.contains("value=\"viewer\"") && !change.body.contains("value=\"operator\"")
    );
    let codes = codes_of(&server, &waiting).await;
    for who in ["&who=new", "&who=person:phone"] {
        let refused = decide_with(&server, &cookie, &codes, "approve", "member", who).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{who}");
    }
    let done = decide(&server, &cookie, &codes, "approve", "member").await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    drop(bo);
}

/// Ana's browser, let in by its code.
async fn member_cookie(server: &Router, _store: &Arc<MemoryStore>) -> String {
    member_let_in(server).await.0
}

/// The same, with the answer that let it in.
async fn member_let_in(server: &Router) -> (String, Answer) {
    let (phone, _) = sign_in(server, OPERATOR, PHONE, true).await;
    let waiting = bo_asks(server, "").await;
    let codes = codes_of(server, &waiting).await;
    let more = "&who=person:ana";
    let done = decide_with(server, &phone, &codes, "approve", "member", more).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    let entered = open(server, &waiting, "/login/device").await;
    let cookie = entered.cookie(auth::SESSION_COOKIE).expect("a session").0;
    (cookie, entered)
}

/// A house whose certificates come from an authority of its own.
struct OwnAuthority;

#[paapeos_core::async_trait]
impl paapeos_core::exposure::certs::CertificateIssuer for OwnAuthority {
    async fn view(&self) -> ProviderResult<paapeos_core::exposure::certs::IssuerView> {
        use paapeos_core::exposure::certs::{fingerprint, pem, Authority, Issuer, IssuerKind};
        let der = b"the lab's authority".to_vec();
        Ok(paapeos_core::exposure::certs::IssuerView {
            issuers: vec![Issuer {
                name: "lab".into(),
                kind: IssuerKind::Internal,
                ready: Some(true),
                authority: Some(Authority {
                    subject: "CN=Lab".into(),
                    fingerprint: fingerprint(&der),
                    not_after: None,
                    constraints: None,
                    pem: pem(&der),
                }),
                authority_error: None,
                acme: None,
            }],
            ..Default::default()
        })
    }
}

async fn house_with_an_authority() -> Router {
    let providers = Providers {
        issuers: vec![paapeos_core::network::Source {
            id: "lab".into(),
            name: "Lab".into(),
            port: Arc::new(OwnAuthority),
        }],
        ..Providers::default()
    };
    let store = Arc::new(MemoryStore::default());
    server_with_people_and(&store, "[people.ana]\nrole = \"member\"\n", providers).await
}

#[tokio::test]
async fn whoever_was_warned_is_led_to_trust_the_house_and_back_to_sign_in() {
    let server = house_with_an_authority().await;
    for page in ["/login", "/login/device", "/device/enrol"] {
        let page = open(&server, "", page).await;
        assert!(page.body.contains("href=\"/trust\""), "{}", page.body);
    }
    // An address with no invitation in it has a way on too.
    let bare = open(&server, "", "/device/enrol").await.body;
    let missing = bare.split("data-enrol-missing").nth(1).unwrap();
    let missing = missing.split("</div>").next().unwrap();
    assert!(missing.contains("href=\"/login/device\""), "{missing}");
    let agent = [("user-agent", PHONE), ("host", "lab.test")];
    let trust = call(&server, "GET", "/trust", &agent, "").await.body;
    // One button, for this device; the steps; what to compare; what is next.
    assert_eq!(trust.matches("button primary").count(), 1, "{trust}");
    let at = |text: &str| {
        trust
            .find(text)
            .unwrap_or_else(|| panic!("{text}: {trust}"))
    };
    let first = at("class=\"button primary wide\" href=\"/trust/house.crt\"");
    assert!(first < at("Compare before installing"));
    assert!(at("Compare before installing") < at("Another device"));
    assert!(at("Another device") < at("href=\"/login\""));
    assert!(at("Now sign in") > at("Installed?"));
    assert!(trust.contains("paapeos trust install --url http://lab.test"));
    // A house whose certificates every device knows says nothing of it.
    let (server, phone, _) = house("[people.ana]\nrole = \"member\"\n").await;
    assert!(!open(&server, "", "/login").await.body.contains("/trust"));
    let shown = invite_ana(&server, &phone).await;
    assert!(!shown.contains("warns first"));
    let server = house_with_an_authority().await;
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let shown = invite_ana(&server, &phone).await;
    assert!(shown.contains("warns first"), "{shown}");
    assert!(shown.contains("https://lab.test/trust"));
}

/// What the page shows once an operator invited ana's device.
async fn invite_ana(server: &Router, cookie: &str) -> String {
    let headers = [
        ("cookie", cookie),
        ("host", "lab.test"),
        ("x-forwarded-proto", "https"),
        FORM,
    ];
    let page = call(server, "GET", "/device/invite?for=ana", &headers, "").await;
    let sent = drawn(&page.body, "/device/invite", OPERATOR, "");
    let made = call(server, "POST", "/device/invite", &headers, &sent).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    assert!(made.body.contains("good for 10 minutes"));
    made.body
}

#[tokio::test]
async fn the_ways_in_that_need_nothing_come_before_the_token() {
    let (server, ..) = house("").await;
    let page = open(&server, "", "/login?next=/apps").await.body;
    let at = |text: &str| page.find(text).unwrap_or_else(|| panic!("{text}: {page}"));
    assert!(at("Sign in with another device") < at("Download the application"));
    assert!(at("Download the application") < at("Sign in with a token"));
    assert!(page.contains("href=\"/login?with=token&amp;next=/apps\""));
    assert!(!page.contains("type=\"password\""), "a page of its own");
    // A refused token is seen where it was typed.
    let wrong = call(&server, "POST", "/login", &[FORM], "token=nope&next=/apps").await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert!(wrong.body.contains("type=\"password\"") && wrong.body.contains("Invalid token."));
}

#[tokio::test]
async fn a_session_that_ended_is_said_and_what_was_sent_is_not_lost_in_silence() {
    let (server, phone, _) = house("").await;
    let headers = [
        ("cookie", phone.as_str()),
        FORM,
        ("host", "lab.test"),
        ("referer", "https://lab.test/credentials?x=1"),
    ];
    let csrf = csrf_in(&open(&server, &phone, "/sessions").await.body);
    let out = call(
        &server,
        "POST",
        "/logout",
        &headers,
        &format!("csrf={csrf}"),
    )
    .await;
    assert_eq!(out.location(), "/login?why=out");
    let said = open(&server, "", out.location()).await.body;
    assert!(said.contains("Signed out on this device."));
    let asked = open(&server, &phone, "/apps").await;
    assert_eq!(asked.location(), "/login?next=/apps&why=ended");
    let said = open(&server, "", asked.location()).await.body;
    assert!(said.contains("The access ended. Sign in again."));
    let sent = call(&server, "POST", "/credentials", &headers, "name=bea").await;
    let to = "/login?next=/credentials%3Fx%3D1&why=unsaved";
    assert_eq!(sent.location(), to);
    let said = open(&server, "", to).await.body;
    assert!(said.contains("Nothing was saved."), "{said}");
    // Another site's page is never where one goes back to.
    let elsewhere = [
        FORM,
        ("host", "lab.test"),
        ("referer", "https://elsewhere.example.org/settings"),
    ];
    let sent = call(&server, "POST", "/credentials", &elsewhere, "name=bea").await;
    assert_eq!(sent.location(), "/login?next=/&why=unsaved");
    // Somebody who was never here is told nothing of a session.
    assert_eq!(
        open(&server, "", "/apps").await.location(),
        "/login?next=/apps"
    );
}

/// Presses the button that asks for a code; its cookie.
async fn ask(server: &Router, cookie: &str, body: &str) -> Answer {
    let headers = [("cookie", cookie), ("user-agent", TV), FORM];
    call(server, "POST", "/login/device", &headers, body).await
}

#[tokio::test]
async fn a_waiting_browser_keeps_its_code_goes_where_it_was_going_and_can_give_up() {
    let (server, phone, _) = house("").await;
    let asked = ask(&server, "", "name=Bo&next=%2Fapps%3Fa%3D1").await;
    let (waiting, set) = asked.cookie(auth::DEVICE_LOGIN_COOKIE).unwrap();
    assert!(set.contains("Path=/;") && !set.contains("Domain"), "{set}");
    // It outlives its code, so that the page can say that it expired.
    assert!(max_age(&set) > 300, "{set}");
    let page = open(&server, &waiting, "/login/device").await.body;
    let code = codes_of(&server, &waiting).await;
    assert!(page.contains("Expires in 5 minutes."), "{page}");
    // The QR code is for the other device: here it leads nowhere.
    assert!(!page.contains("/device?code="), "{page}");
    // Asking again, more often than a place may hold, shows the same code.
    for _ in 0..4 {
        let again = ask(&server, &waiting, "name=Bo&next=%2F").await;
        assert_eq!(again.location(), "/login/device");
        assert_eq!(codes_of(&server, &waiting).await, code);
        assert!(again.cookie(auth::DEVICE_LOGIN_COOKIE).is_none());
    }
    let done = decide_with(&server, &phone, &code, "approve", "viewer", "&who=me").await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    let entered = open(&server, &waiting, "/login/device").await;
    assert_eq!(entered.location(), "/apps?a=1&sent=1");
    // Given up: the code is nobody's any more.
    let waiting = bo_asks(&server, "").await;
    let code = codes_of(&server, &waiting).await;
    let code = code.split(' ').next().unwrap();
    let given_up = ask(&server, &waiting, "cancel=on").await;
    assert_eq!(given_up.location(), "/login?next=/");
    let cleared = given_up.cookie(auth::DEVICE_LOGIN_COOKIE).unwrap().1;
    assert_eq!(max_age(&cleared), 0);
    let gone = open(&server, &phone, &format!("/device?code={code}")).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
    // With a code that is over, the page says so instead of starting anew.
    let over = open(&server, &waiting, "/login/device").await.body;
    assert!(over.contains("Request expired"), "{over}");
}

#[tokio::test]
async fn an_approval_ends_with_the_session_that_gave_it_before_it_is_collected() {
    let (server, phone, store) = house("").await;
    let approve = |code: Value, cookie: String| {
        let server = server.clone();
        async move {
            let user_code = code["user_code"].as_str().unwrap();
            let done = decide(&server, &cookie, user_code, "approve", "viewer").await;
            assert_eq!(done.status, StatusCode::OK, "{}", done.body);
            code["device_code"].as_str().unwrap().to_string()
        }
    };
    let (copied, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let kept = approve(ask_for_a_code(&server, "kept").await, copied.clone()).await;
    let id = session_id(&server, &copied).await;
    let csrf = csrf_in(&open(&server, &phone, "/sessions").await.body);
    let headers = [("cookie", phone.as_str()), FORM];
    let body = format!("id={id}&csrf={csrf}");
    call(&server, "POST", "/sessions/revoke", &headers, &body).await;
    assert_eq!(refusal(&poll(&server, &kept).await), "access_denied");
    let audit = store.recent(20).await.unwrap();
    assert!(audit
        .iter()
        .any(|event| event.action == "device.approve" && event.outcome.slug() == "refused"));
    // Signing out revokes nothing: what the phone approved goes on.
    let left = approve(ask_for_a_code(&server, "left").await, phone.clone()).await;
    call(
        &server,
        "POST",
        "/logout",
        &headers,
        &format!("csrf={csrf}"),
    )
    .await;
    let collected = poll(&server, &left).await;
    assert_eq!(collected.status, StatusCode::OK, "{}", collected.body);
}

#[tokio::test]
async fn an_approval_is_taken_back_from_the_page_that_gave_it() {
    let (server, phone, _) = house("").await;
    let headers = [("cookie", phone.as_str()), FORM];
    let code = ask_for_a_code(&server, "laptop").await;
    let device_code = code["device_code"].as_str().unwrap();
    let user_code = code["user_code"].as_str().unwrap();
    let done = decide(&server, &phone, user_code, "approve", "viewer").await;
    let sent = drawn(&done.body, "/device", "", "&decision=deny");
    let back = call(&server, "POST", "/device", &headers, &sent).await;
    assert_eq!(back.status, StatusCode::OK, "{}", back.body);
    assert_eq!(refusal(&poll(&server, device_code).await), "access_denied");
    // Too late: it is in, and its row is where it is revoked.
    let code = ask_for_a_code(&server, "laptop").await;
    let user_code = code["user_code"].as_str().unwrap();
    let done = decide(&server, &phone, user_code, "approve", "viewer").await;
    let collected = poll(&server, code["device_code"].as_str().unwrap()).await;
    assert_eq!(collected.status, StatusCode::OK);
    let sent = drawn(&done.body, "/device", "", "&decision=deny");
    let back = call(&server, "POST", "/device", &headers, &sent).await;
    assert_eq!(back.location(), "/sessions");
}

#[tokio::test]
async fn cookies_of_another_host_of_the_domain_are_not_taken() {
    let (server, phone, _) = house("").await;
    let value = phone.split_once('=').unwrap().1;
    // The name of before still signs in, and is replaced at the next change.
    let old = format!("{}={value}", auth::OLD_SESSION_COOKIE);
    let page = open(&server, &old, "/sessions").await;
    assert_eq!(page.status, StatusCode::OK);
    let csrf = csrf_in(&page.body);
    let headers = [("cookie", old.as_str()), FORM];
    let out = call(
        &server,
        "POST",
        "/logout",
        &headers,
        &format!("csrf={csrf}"),
    )
    .await;
    assert_eq!(max_age(&out.cookie(auth::OLD_SESSION_COOKIE).unwrap().1), 0);
    assert_eq!(max_age(&out.cookie(auth::SESSION_COOKIE).unwrap().1), 0);
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let value = phone.split_once('=').unwrap().1;
    let planted = format!("{0}=planted; {0}={value}", auth::OLD_SESSION_COOKIE);
    assert_eq!(
        open(&server, &planted, "/sessions").await.status,
        StatusCode::SEE_OTHER
    );
    // A browser takes neither cookie from another host of the domain.
    for name in [auth::SESSION_COOKIE, auth::DEVICE_LOGIN_COOKIE] {
        assert!(name.starts_with("__Host-"));
    }
}

#[tokio::test]
async fn refused_tokens_are_recorded_with_where_they_came_from_and_never_what_they_were() {
    let (server, _, store) = house("").await;
    let wrong = "paapeos_wrong-token-0123456789abcdef";
    call(
        &server,
        "POST",
        "/login",
        &[FORM],
        &format!("token={wrong}"),
    )
    .await;
    let bearer = format!("Bearer {wrong}");
    for _ in 0..20 {
        let answer = whoami(&server, ("authorization", &bearer)).await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
    }
    let audit = store.recent(100).await.unwrap();
    let refused: Vec<_> = audit
        .iter()
        .filter(|event| event.action == "session.open" && event.outcome.slug() == "refused")
        .collect();
    assert_eq!(refused.len(), 11, "ten, and that no more are recorded");
    assert!(refused[0].target.starts_with("sign-in from "));
    assert!(!format!("{audit:?}").contains("wrong-token"));
}

#[tokio::test]
async fn revoking_asks_first_and_names_the_device() {
    let (server, phone, _) = house("").await;
    sign_in(&server, VIEWER, TV, true).await;
    let page = open(&server, &phone, "/sessions").await.body;
    let row = page.split("<details class=\"confirm\">").nth(1).unwrap();
    let row = row.split("</details>").next().unwrap();
    assert!(row.contains("Sign out Firefox · Linux, of tv?"), "{row}");
    assert!(row.contains("action=\"/sessions/revoke\""));
    assert!(page.contains("Signed in just now"));
    assert!(page.contains("in 30 days") && !page.contains(" UTC"));
    // Letting somebody else in is said as such.
    let (server, phone, _) = house("[people.ana]\nrole = \"member\"\n").await;
    let code = ask_for_a_code(&server, "ana-phone").await;
    let user_code = code["user_code"].as_str().unwrap();
    let path = format!("/device?code={user_code}&for=ana");
    let page = open(&server, &phone, &path).await.body;
    assert!(page.contains("<span>ana<small>Member: "), "{page}");
}

#[tokio::test]
async fn a_member_let_in_by_a_code_lands_on_a_page_they_may_open() {
    let (server, _, _) = house("[people.ana]\nrole = \"member\"\n").await;
    let (cookie, entered) = member_let_in(&server).await;
    let to = entered.location().strip_suffix("?sent=1").unwrap();
    assert_ne!(to, "/", "a member's home is not the overview");
    assert_eq!(open(&server, &cookie, to).await.status, StatusCode::OK);
}

const DESK: &str = "paapeos_second-operator-0123456789abcdef";
const WINDOW: Duration = Duration::from_secs(4);

/// Ana's house with two operators, `phone` and `desk`, who may fail ten
/// proofs in [`WINDOW`].
async fn house_of_two(store: &Arc<MemoryStore>) -> Router {
    let raw = auth_toml(&[
        ("phone", "operator", OPERATOR),
        ("desk", "operator", DESK),
        ("tv", "viewer", VIEWER),
    ]);
    let limit = paapeos_app::ActionLimit {
        burst: 10,
        window: WINDOW,
    };
    let with = |auth: Auth| {
        auth.with_lookup_limit(limit)
            .with_credentials(store.clone(), store.clone())
    };
    let roster = "[people.ana]\nrole = \"member\"\n";
    server_of(store, &raw, with, roster, Providers::default()).await
}

/// An operator's browser.
struct Prover<'a> {
    server: &'a Router,
    cookie: String,
    csrf: String,
}

impl Prover<'_> {
    async fn new<'a>(server: &'a Router, token: &str) -> Prover<'a> {
        let (cookie, _) = sign_in(server, token, PHONE, true).await;
        let csrf = csrf_in(&open(server, &cookie, "/credentials").await.body);
        Prover {
            server,
            cookie,
            csrf,
        }
    }

    /// Asks one of the things that take a proof, with `token` as it.
    async fn ask(&self, path: &str, token: &str) -> Answer {
        let asked = match path {
            "/device/invite" => "person=ana".to_string(),
            _ => "name=helper&kind=agent&role=operator".to_string(),
        };
        let body = format!("{asked}&csrf={}&token={token}", self.csrf);
        let headers = [("cookie", self.cookie.as_str()), FORM];
        call(self.server, "POST", path, &headers, &body).await
    }
}

/// What takes a proof, and what it answers when the proof holds.
const PROVED: [(&str, StatusCode); 2] = [
    ("/credentials", StatusCode::CREATED),
    ("/device/invite", StatusCode::OK),
];

#[tokio::test]
async fn past_the_limit_the_right_token_is_refused_until_the_window_ends() {
    let store = Arc::new(MemoryStore::default());
    let server = house_of_two(&store).await;
    let phone = Prover::new(&server, OPERATOR).await;
    let desk = Prover::new(&server, DESK).await;
    // Every route counts in the one window.
    for (path, _) in PROVED.iter().cycle().take(10) {
        let refused = phone.ask(path, "guess").await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{path}");
    }
    let eleventh = phone.ask("/device/invite", "guess").await;
    assert_eq!(eleventh.status, StatusCode::TOO_MANY_REQUESTS);
    for (path, _) in PROVED {
        let right = phone.ask(path, OPERATOR).await;
        assert_eq!(right.status, StatusCode::TOO_MANY_REQUESTS, "{path}");
        let says = "Too many attempts. Wait ";
        assert!(right.body.contains(says), "{path}: {}", right.body);
    }
    // The API says when to come back.
    let json = [
        ("cookie", phone.cookie.as_str()),
        ("content-type", "application/json"),
        ("x-csrf-token", phone.csrf.as_str()),
    ];
    let body = r#"{"name":"helper","kind":"agent","role":"operator"}"#;
    let refused = call(&server, "POST", "/api/v1/credentials", &json, body).await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(refused.headers.contains_key("retry-after"));
    // Another person is not held back.
    for (path, taken) in PROVED {
        let right = desk.ask(path, DESK).await;
        assert_eq!(right.status, taken, "{path}: {}", right.body);
        if path == "/credentials" {
            let listed = open(&server, &desk.cookie, path).await.body;
            let id = listed.split("name=\"id\" value=\"").nth(1).unwrap();
            let id = id.split('"').next().unwrap();
            let revoke = format!("id={id}&csrf={}", desk.csrf);
            let headers = [("cookie", desk.cookie.as_str()), FORM];
            call(&server, "POST", "/credentials/revoke", &headers, &revoke).await;
        }
    }
    // Once the window is over the right one is taken.
    let ends = tokio::time::Instant::now() + 3 * WINDOW;
    for (path, taken) in PROVED {
        let answer = loop {
            let answer = phone.ask(path, OPERATOR).await;
            let over = answer.status != StatusCode::TOO_MANY_REQUESTS;
            if over || tokio::time::Instant::now() > ends {
                break answer;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        assert_eq!(answer.status, taken, "{path}: {}", answer.body);
    }
}

/// The refusals of `actor` in the audit log.
async fn refused_rows(store: &MemoryStore, actor: &str) -> usize {
    let refused = |outcome: &paapeos_core::model::AuditOutcome| {
        matches!(outcome, paapeos_core::model::AuditOutcome::Refused(_))
    };
    let log = store.recent(200).await.unwrap();
    log.iter()
        .filter(|event| event.actor == actor && refused(&event.outcome))
        .count()
}

#[tokio::test]
async fn a_loop_of_refusals_does_not_fill_the_audit_log() {
    let store = Arc::new(MemoryStore::default());
    let server = server_with_people(&store, "[people.ana]\nrole = \"member\"\n").await;
    let phone = Prover::new(&server, OPERATOR).await;
    for _ in 0..12 {
        phone.ask("/device/invite", "guess").await;
    }
    assert_eq!(refused_rows(&store, "phone").await, 11, "and the limiter's");
}

#[tokio::test]
async fn refusals_of_a_bearer_token_are_recorded_up_to_a_limit_too() {
    let approve = "/api/v1/device/approve";
    for (path, token, actor) in [
        (INVITE, VIEWER, "tv"),
        (approve, VIEWER, "tv"),
        // A right token refused for what it asks.
        (INVITE, OPERATOR, "phone"),
        (approve, OPERATOR, "phone"),
    ] {
        let store = Arc::new(MemoryStore::default());
        let server = server_with_people(&store, "[people.ana]\nrole = \"member\"\n").await;
        let person = if token == OPERATOR { "zoe" } else { "ana" };
        for _ in 0..12 {
            let body = serde_json::json!({ "person": person, "code": "BCDF-GHJK" });
            let body = match path {
                INVITE => serde_json::json!({ "person": person }),
                _ => body,
            };
            let refused = device_post(&server, path, token, body).await;
            assert_eq!(refused.status, StatusCode::FORBIDDEN, "{path} {actor}");
        }
        assert_eq!(refused_rows(&store, actor).await, 11, "{path} {actor}");
        // It holds back the log, not the token.
        let ana = serde_json::json!({ "person": "ana" });
        let made = device_post(&server, INVITE, OPERATOR, ana).await;
        assert_eq!(made.status, StatusCode::OK, "{path} {actor}");
    }
}

/// A server people reach at `https://lab.example.org`, set up as `more`
/// says, as [`server_with_people_and`] builds one.
async fn server_at(public_url: Option<&str>, providers: Providers) -> Router {
    let settings: auth::AuthSettings = toml::from_str(&both_tokens()).unwrap();
    let store = Arc::new(MemoryStore::default());
    router(AppState {
        service: Arc::new(Service::new(
            providers,
            Vec::new(),
            Duration::from_millis(200),
        )),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings {
            public_url: public_url.map(str::to_string),
            ..ServerSettings::default()
        },
        auth: Auth::from_settings(&settings)
            .unwrap()
            .with_sessions(store.clone(), store, true),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    })
}

const AT: &str = "https://lab.example.org";
/// A browser that opens a page.
const OPENS: (&str, &str) = ("accept", "text/html,application/xhtml+xml");

#[tokio::test]
async fn a_page_opened_over_http_goes_to_https_and_everything_else_is_refused() {
    let server = server_at(Some(AT), Providers::default()).await;
    let from = |method, path, headers| {
        let server = server.clone();
        async move { call_from(&server, DEVICE_AT, method, path, headers, "token=secret").await }
    };
    for path in ["/login", "/login?next=/apps%3Fa%3D1", "/", "/nothing/here"] {
        let page = from("GET", path, &[OPENS]).await;
        assert_eq!(page.status, StatusCode::PERMANENT_REDIRECT, "{path}");
        assert_eq!(page.location(), format!("{AT}{path}"));
        assert!(!page.headers.contains_key("strict-transport-security"));
        assert!(!page.headers.contains_key(header::SET_COOKIE));
        assert_eq!(page.headers["cache-control"], "no-store");
    }
    let bearer = format!("Bearer {OPERATOR}");
    let program = [("authorization", bearer.as_str())];
    for (method, path, headers) in [
        ("POST", "/login", &[OPENS, FORM][..]),
        ("POST", "/login/device", &[OPENS, FORM]),
        ("GET", "/api/v1/whoami", &program),
        ("POST", "/mcp", &program),
        ("GET", "/assets/app.css", &[("accept", "text/css,*/*")]),
    ] {
        let refused = from(method, path, headers).await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{method} {path}");
        assert_eq!(refused.json()["kind"], "https_required");
        assert_eq!(refused.json()["error"], format!("Use HTTPS: {AT}"));
        assert!(refused.location().is_empty());
        assert!(!refused.headers.contains_key(header::SET_COOKIE));
    }
    // What says that the server is alive answers as before.
    assert_eq!(from("GET", "/healthz", &[]).await.status, StatusCode::OK);
    let probe = [("user-agent", "paapeos/0.1"), OPENS];
    let probed = from("GET", "/login", &probe).await;
    assert_eq!(
        (probed.status, probed.body.as_str()),
        (StatusCode::NO_CONTENT, "")
    );
    // Nobody is sent round for ever: https, this computer, and a proxy that
    // does not say.
    for headers in [
        &[OPENS, ("x-forwarded-proto", "https")][..],
        &[OPENS, ("x-forwarded-for", "192.0.2.9")],
        &[OPENS, ("sec-fetch-mode", "navigate")],
    ] {
        assert_eq!(from("GET", "/login", headers).await.status, StatusCode::OK);
    }
    let here = call_from(&server, "127.0.0.1:4000", "GET", "/login", &[OPENS], "").await;
    assert_eq!(here.status, StatusCode::OK);
    // A server whose address is http has nowhere to send anybody.
    let plain = server_at(Some("http://192.0.2.10:8080"), Providers::default()).await;
    let page = call_from(&plain, DEVICE_AT, "GET", "/healthz", &[OPENS], "").await;
    assert_eq!(page.status, StatusCode::OK);
}

#[tokio::test]
async fn what_is_sent_over_http_is_refused_before_it_is_read() {
    let server = server_at(Some(AT), Providers::default()).await;
    let peer: std::net::SocketAddr = DEVICE_AT.parse().unwrap();
    let body = Body::from_stream(futures::stream::poll_fn(
        |_| -> std::task::Poll<Option<Result<axum::body::Bytes, std::io::Error>>> {
            panic!("the body was read")
        },
    ));
    let request = Request::builder()
        .method("POST")
        .uri("/login")
        .header(FORM.0, FORM.1)
        .extension(axum::extract::ConnectInfo(peer))
        .body(body)
        .unwrap();
    let answer = server.oneshot(request).await.unwrap();
    assert_eq!(answer.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_server_with_no_https_says_so_where_a_cookie_would_be_lost() {
    for url in [None, Some("http://192.0.2.10:8080")] {
        let server = server_at(url, Providers::default()).await;
        let host = ("host", "192.0.2.10:8080");
        for path in [
            "/login",
            "/login/device",
            "/login/sso/callback",
            "/device/enrol",
        ] {
            let page = call_from(&server, DEVICE_AT, "GET", path, &[OPENS, host], "").await;
            assert_eq!(page.status, StatusCode::OK, "{path}");
            assert!(page.body.contains("Connection without HTTPS"), "{path}");
            assert!(page
                .body
                .contains("public_url = &quot;https://paapeos.example.org&quot;"));
            assert!(page.body.contains("/docs/how-to/"));
            assert!(!page.body.contains("<form"), "{path}: {}", page.body);
            assert!(!page.headers.contains_key(header::SET_COOKIE));
        }
        for path in ["/login", "/login/device", "/device/enrol"] {
            let headers = [OPENS, FORM, host];
            let sent = format!("token={OPERATOR}&next=%2F");
            let form = call_from(&server, DEVICE_AT, "POST", path, &headers, &sent).await;
            assert_eq!(form.status, StatusCode::BAD_REQUEST, "{path}");
            assert!(!form.headers.contains_key(header::SET_COOKIE), "{path}");
            assert!(form.body.contains("Connection without HTTPS"), "{path}");
        }
        // Reading needs no cookie, and this computer counts as secure.
        let trust = call_from(&server, DEVICE_AT, "GET", "/trust", &[OPENS], "").await;
        assert!(!trust.body.contains("Connection without HTTPS"));
        for headers in [&[OPENS][..], &[OPENS, ("x-forwarded-proto", "https")]] {
            let page = call_from(&server, "127.0.0.1:4000", "GET", "/login", headers, "").await;
            assert!(page.body.contains("<form"), "{}", page.body);
        }
    }
    // The name it was asked for by goes into the line to write.
    let server = server_at(None, Providers::default()).await;
    let headers = [OPENS, ("host", "lab.example.org:8080")];
    let page = call_from(&server, DEVICE_AT, "GET", "/login", &headers, "").await;
    assert!(page.body.contains("&quot;https://lab.example.org&quot;"));
}

#[tokio::test]
async fn a_browser_that_keeps_no_cookie_is_told_and_never_goes_round() {
    let (server, phone, _) = house("").await;
    // Signed in with the token, and with a code.
    let form = format!("token={OPERATOR}&next=%2Fapps%3Fa%3D1");
    let entered = call(&server, "POST", "/login", &[FORM], &form).await;
    assert_eq!(entered.location(), "/apps?a=1&sent=1");
    let asked = ask(&server, "", "").await;
    assert_eq!(asked.location(), "/login/device?sent=1");
    let host = ("host", "lab.example.org:8443");
    for to in [entered.location(), asked.location(), "/shell?sent=1"] {
        let lost = call(&server, "GET", to, &[host], "").await;
        assert_eq!(lost.status, StatusCode::OK, "{to}");
        assert!(lost.body.contains("Cookies blocked"), "{to}");
        assert!(lost.body.contains("Allow cookies for lab.example.org."));
        assert!(lost.body.contains("href=\"/login\""));
        assert!(lost.location().is_empty());
        assert!(!lost.body.contains("<form method=\"post\" action=\"/login"));
    }
    // One cookie is not the other.
    let waiting = asked.cookie(auth::DEVICE_LOGIN_COOKIE).unwrap().0;
    let lost = open(&server, &waiting, "/apps?sent=1").await;
    assert!(lost.body.contains("Cookies blocked"));
    let lost = open(&server, &phone, "/login/device?sent=1").await;
    assert!(lost.body.contains("Cookies blocked"));
    // Kept: the same page, and the mark leaves the address.
    let session = entered.cookie(auth::SESSION_COOKIE).unwrap().0;
    let there = open(&server, &session, entered.location()).await;
    assert_eq!(there.location(), "/apps?a=1");
    let there = open(&server, &waiting, asked.location()).await;
    assert_eq!(there.location(), "/login/device");
    // A session that ended meanwhile is that, and not a lost cookie.
    let ended = format!("{}=0.0", auth::SESSION_COOKIE);
    let there = open(&server, &ended, "/apps?sent=1").await;
    assert_eq!(there.location(), "/apps");
    // The mark is no way out of this site.
    let away = open(&server, &session, "//elsewhere.example.org/x?sent=1").await;
    assert_eq!(away.location(), "/");
    // The API has no such thing.
    let api = open(&server, "", "/api/v1/version?sent=1").await;
    assert_eq!(api.status, StatusCode::OK);
    assert!(!api.body.contains("Cookies blocked"));
}
