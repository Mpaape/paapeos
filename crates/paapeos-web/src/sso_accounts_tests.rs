//! Signing in with an account of a person of the roster (ADR 84), against a
//! provider that answers as Google documents it: an address and whether it
//! was verified, no group, no user name, and never when somebody
//! authenticated.

use super::*;
use paapeos_core::roster::Roster;

const ANA: &str = "110169484474386276334";
const OTHER: &str = "104527681150022000001";
const PEOPLE: &str = "[people.ana]\nrole = \"operator\"\naccounts = [\"ana@example.com\"]\n";
const ISSUE: &str = "/credentials";
const CONFIRM: &str = "confirm = \"session\"\n";

/// The provider, with the claims it lists.
fn provider() -> Fake {
    let claims =
        "aud email email_verified exp family_name given_name iat iss name picture sub".split(' ');
    Fake {
        claims: Some(claims.map(str::to_string).collect()),
        ..Fake::new()
    }
}

impl Fake {
    fn account(&self, nonce: &str, sub: &str, email: &str, verified: bool) -> String {
        let now = time::now_unix();
        let claims = json!({
            "iss": ISSUER, "azp": "paapeos", "aud": "paapeos", "sub": sub,
            "email": email, "email_verified": verified, "nonce": nonce,
            "name": "Ana Souza", "iat": now, "exp": now + 3600,
        });
        self.sign(&json!({"alg": "EdDSA", "kid": "k1"}), &claims)
    }
}

struct Lab {
    server: Router,
    auth: Auth,
    fake: Arc<Fake>,
    store: Arc<MemoryStore>,
}

/// A server whose people are `people`, with `more` in `[auth.oidc]`.
fn lab(people: &str, more: &str) -> Lab {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(provider());
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
        .with_audit(store.clone());
    let mut state = state_from(&format!("{OIDC}{more}"), &store, &fake, true, service);
    state.auth = state
        .auth
        .with_credentials(store.clone(), store.clone())
        .with_passwords(store.clone(), store.clone());
    let auth = state.auth.clone();
    let lab = Lab {
        server: router(state),
        auth,
        fake,
        store,
    };
    lab.people(people);
    lab
}

impl Lab {
    fn people(&self, raw: &str) {
        // The holder of the file's token is a person too.
        let raw = format!("[[auth.tokens]]\nname = \"owner\"\nrole = \"operator\"\n{raw}");
        let table = toml::from_str(&raw).unwrap();
        self.auth.set_roster(Roster::from_table(&table).unwrap());
    }

    /// Signs in with the account `sub`, showing `email`.
    async fn try_in(&self, sub: &str, email: &str, verified: bool) -> Answer {
        let (url, state) = start(&self.server, "/infra").await;
        let token = self
            .fake
            .account(&param(&url, "nonce"), sub, email, verified);
        come_back(&self.server, &self.fake, &url, &state, token).await
    }

    async fn ana(&self) -> String {
        let back = self.try_in(ANA, "ana@example.com", true).await;
        assert_eq!(back.status, StatusCode::OK, "{}", back.body);
        pair(&back.set_cookie(auth::SESSION_COOKIE).expect("a session"))
    }

    async fn name(&self, cookie: &str) -> Value {
        whoami(&self.server, cookie).await["name"].clone()
    }

    /// Asks for the proof of whoever has `cookie`, coming back to `next`.
    async fn prove(&self, cookie: &str, next: &str) -> Answer {
        let headers = [FORM, ("cookie", cookie), ("user-agent", PHONE)];
        let body = format!("next={}&fresh=on", encode(next));
        call(&self.server, "POST", "/login/sso", &headers, &body).await
    }

    /// The bearer token of a program `cookie`'s holder lets in, as a viewer.
    async fn program(&self, cookie: &str) -> String {
        let (user_code, device_code) = ask_device(&self.server).await;
        let (_, csrf) = approval_page(&self.server, cookie, &user_code).await;
        let body = format!("code={user_code}&typed={user_code}&role=viewer&csrf={csrf}");
        let approved = call(
            &self.server,
            "POST",
            "/device",
            &[("cookie", cookie), FORM],
            &body,
        )
        .await;
        assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
        let collected = call(
            &self.server,
            "POST",
            "/api/v1/device/token",
            &[FORM],
            &format!("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code&device_code={device_code}"),
        )
        .await;
        let token = collected.json()["access_token"].clone();
        format!("Bearer {}", token.as_str().expect(&collected.body))
    }

    /// Where a program's credential is issued: what asks its maker for a proof
    /// of who they are.
    async fn issue_page(&self, cookie: &str) -> Answer {
        let headers = [("cookie", cookie), ("host", "localhost")];
        call(&self.server, "GET", ISSUE, &headers, "").await
    }

    /// Issues it with `token` as the proof.
    async fn issue(&self, cookie: &str, token: &str) -> Answer {
        let (user_code, _) = ask_device(&self.server).await;
        let (_, csrf) = approval_page(&self.server, cookie, &user_code).await;
        let headers = [("cookie", cookie), ("host", "localhost"), FORM];
        let body = format!("name=helper&kind=agent&role=operator&csrf={csrf}&token={token}");
        call(&self.server, "POST", ISSUE, &headers, &body).await
    }

    /// The session of a browser that the server's own command lets in as
    /// `name` (ADR 86).
    async fn by_the_server(&self, name: &str) -> String {
        let headers = [FORM, ("user-agent", PHONE)];
        let asked = call(&self.server, "POST", "/login/device", &headers, "server=on").await;
        let waiting = pair(&asked.set_cookie(auth::DEVICE_LOGIN_COOKIE).unwrap());
        let headers = [("cookie", waiting.as_str())];
        let page = call(&self.server, "GET", "/login/device", &headers, "").await;
        let code = page.body.split("Verification code ").nth(1).unwrap();
        let code = code.split('"').next().unwrap();
        let request = self.auth.answer_locally(None, code).await.unwrap();
        let admitted = self.auth.admit_locally(&request.id, Some(name)).await;
        admitted.unwrap();
        let entered = call(&self.server, "GET", "/login/device", &headers, "").await;
        // Asked too soon it only waits longer.
        let entered = match entered.set_cookie(auth::SESSION_COOKIE) {
            Some(session) => session,
            None => {
                tokio::time::sleep(Duration::from_secs(6)).await;
                let entered = call(&self.server, "GET", "/login/device", &headers, "").await;
                entered.set_cookie(auth::SESSION_COOKIE).expect("a session")
            }
        };
        pair(&entered)
    }

    async fn status_of(&self, bearer: &str) -> StatusCode {
        let headers = [("authorization", bearer)];
        call(&self.server, "GET", "/api/v1/whoami", &headers, "")
            .await
            .status
    }
}

#[tokio::test]
async fn a_verified_address_signs_in_as_the_person_who_has_it() {
    let lab = lab(PEOPLE, "");
    let browser = lab.ana().await;
    let me = whoami(&lab.server, &browser).await;
    assert_eq!(
        (&me["name"], &me["role"]),
        (&json!("ana"), &json!("operator"))
    );
    for (sub, email, verified, says) in [
        (
            OTHER,
            "ana@example.com",
            false,
            "has not verified this account",
        ),
        (
            OTHER,
            "ana@example.com",
            true,
            "linked to another account at Example ID",
        ),
        (
            OTHER,
            "eve@example.net",
            true,
            "not registered on this server",
        ),
    ] {
        let refused = lab.try_in(sub, email, verified).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN);
        assert!(refused.body.contains(says), "{says}: {}", refused.body);
        assert!(!refused.body.contains(email), "never the address");
        assert!(refused.set_cookie(auth::SESSION_COOKIE).is_none());
        // The provider would answer with the same account: another is offered.
        assert!(refused.body.contains("Use another account"));
        assert!(refused.body.contains("name=\"choose\" value=\"on\""));
        assert!(!refused.body.contains("Sign in with Example ID"));
    }
    let pressed = call(
        &lab.server,
        "POST",
        "/login/sso",
        &[FORM],
        "next=/&choose=on",
    )
    .await;
    let url = pressed.header("refresh");
    assert_eq!(param(url, "prompt"), "select_account");
    assert!(!url.contains("max_age"), "{url}");
}

#[tokio::test]
async fn a_person_who_holds_a_token_is_the_same_person_by_their_account() {
    let lab = lab("[people.owner]\naccounts = [\"owner@example.com\"]\n", "");
    let back = lab.try_in(ANA, "owner@example.com", true).await;
    assert_eq!(back.status, StatusCode::OK, "{}", back.body);
    let cookie = pair(&back.set_cookie(auth::SESSION_COOKIE).unwrap());
    let me = whoami(&lab.server, &cookie).await;
    assert_eq!(
        (&me["name"], &me["role"]),
        (&json!("owner"), &json!("operator"))
    );
}

#[tokio::test]
async fn the_roster_decides_at_every_request() {
    let lab = lab(PEOPLE, "");
    let browser = lab.ana().await;
    let program = lab.program(&browser).await;
    assert_eq!(lab.status_of(&program).await, StatusCode::OK);
    // Somebody else with an account signs nobody out.
    lab.people(&format!(
        "{PEOPLE}[people.bo]\nrole = \"member\"\naccounts = [\"bo@example.com\"]\n"
    ));
    lab.auth.reconcile_roster_access("settings").await;
    assert_eq!(lab.name(&browser).await, "ana");
    assert_eq!(lab.status_of(&program).await, StatusCode::OK);
    // Another role is felt at once: it ends the session, as it ends every
    // device of a person, and the next sign-in has the new role.
    lab.people(&PEOPLE.replace("operator", "member"));
    assert!(lab.name(&browser).await.is_null());
    let browser = lab.ana().await;
    assert_eq!(whoami(&lab.server, &browser).await["role"], "member");
}

#[tokio::test]
async fn an_address_taken_out_ends_the_session_and_what_it_let_in() {
    let lab = lab(PEOPLE, "");
    let browser = lab.ana().await;
    let program = lab.program(&browser).await;
    lab.people("[people.ana]\nrole = \"operator\"\n");
    assert!(lab.name(&browser).await.is_null());
    assert_eq!(lab.status_of(&program).await, StatusCode::UNAUTHORIZED);
    // With the settings applied, the link is gone too.
    lab.auth.reconcile_roster_access("settings").await;
    lab.people(PEOPLE);
    assert!(lab.auth.sso().unwrap().links().is_empty());
    assert_eq!(
        lab.try_in(OTHER, "ana@example.com", true).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn an_unlinked_account_s_sessions_end_and_another_may_link() {
    use paapeos_app::people::Directory;
    let lab = lab(PEOPLE, "");
    let browser = lab.ana().await;
    let ops = Principal {
        name: "owner".into(),
        role: Role::Operator,
    };
    let unlinked = lab
        .auth
        .unlink_account(&ops, "ana", "ana@example.com")
        .await;
    assert!(unlinked.unwrap().is_some());
    let kept = paapeos_core::ports::SessionStore::sessions(lab.store.as_ref())
        .await
        .unwrap();
    assert!(kept.is_empty(), "ended, not only refused: {kept:?}");
    assert!(lab.name(&browser).await.is_null());
    let new = lab.try_in(OTHER, "ana@example.com", true).await;
    assert_eq!(new.status, StatusCode::OK);
    let old = lab.try_in(ANA, "ana@example.com", true).await;
    assert_eq!(old.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_person_s_session_outlives_the_time_groups_are_trusted() {
    let lab = lab(PEOPLE, "");
    let ana = lab.ana().await;
    let alex = sign_in(&lab.server, &lab.fake, json!(["family"])).await;
    let of = |cookie: &str| cookie.split_once('=').unwrap().1.to_string();
    let later = time::now_unix() + 169 * 3600;
    assert!(lab.auth.resume(&of(&ana), later).await.is_some());
    assert!(lab.auth.resume(&of(&alex), later).await.is_none());
    // The limits of every session stand: a remembered device unused for
    // longer than `remember_idle_days`.
    let idle = later + 31 * 86_400;
    assert!(lab.auth.resume(&of(&ana), idle).await.is_none());
}

#[tokio::test]
async fn the_sign_in_page_goes_to_the_host_the_provider_comes_back_to() {
    let lab = lab(PEOPLE, "");
    let at = |host: &'static str, path: &'static str| {
        let server = lab.server.clone();
        async move { call(&server, "GET", path, &[("host", host)], "").await }
    };
    let moved = at("paapeos.lan:8080", "/login?next=/device%3Fcode%3DBCDF").await;
    assert_eq!(moved.status, StatusCode::FOUND);
    assert_eq!(
        moved.header("location"),
        "https://paapeos.example.com/login?next=/device%3Fcode%3DBCDF&moved=1"
    );
    let ended = at("192.0.2.10", "/login?why=ended").await;
    assert_eq!(
        ended.header("location"),
        "https://paapeos.example.com/login?next=/&why=ended&moved=1"
    );
    // Behind a proxy that gives it another name, it is not sent in circles.
    let again = at("192.0.2.10", "/login?next=/&moved=1").await;
    assert_eq!(again.status, StatusCode::OK);
    let elsewhere = at("192.0.2.10", "/login?next=//evil.example.net").await;
    assert_eq!(
        elsewhere.header("location"),
        "https://paapeos.example.com/login?next=/&moved=1"
    );
    // On the server itself, or through a tunnel, a token still gets in when
    // that address does not answer.
    for host in [
        "paapeos.example.com",
        "PAAPEOS.example.com:443",
        "localhost:8080",
        "127.0.0.1:8080",
        "[::1]:8080",
        "[::1]",
    ] {
        assert_eq!(at(host, "/login").await.status, StatusCode::OK, "{host}");
    }
    // Only that page: programs answer at every name.
    let version = at("paapeos.lan:8080", "/api/v1/version").await;
    let same = at("paapeos.example.com", "/api/v1/version").await;
    assert_eq!((version.status, &version.body), (same.status, &same.body));
    assert!(version.header("location").is_empty());
    let posted = call(
        &lab.server,
        "POST",
        "/login",
        &[FORM, ("host", "paapeos.lan:8080")],
        &format!("token={OPERATOR}&next=/"),
    )
    .await;
    assert_eq!(posted.status, StatusCode::SEE_OTHER, "{}", posted.body);
}

#[tokio::test]
async fn the_provider_s_button_is_the_first_control_of_the_sign_in_page() {
    let lab = lab(PEOPLE, "");
    let page = call(&lab.server, "GET", "/login", &[], "").await.body;
    let after_form = page.split_once("<form").unwrap().1;
    assert!(
        after_form.starts_with(" method=\"post\" action=\"/login/sso\""),
        "{after_form}"
    );
    let first = |what: &str| page.find(what).unwrap_or(usize::MAX);
    assert!(
        first("<button") < first("href=\"/login?with=device\""),
        "{page}"
    );
    let button = page.split_once("<button").unwrap().1;
    assert!(button.starts_with(" type=\"submit\" class=\"button primary\""));
    assert!(button
        .split_once("</button>")
        .unwrap()
        .0
        .contains("Example ID"));
}

#[tokio::test]
async fn a_provider_that_cannot_confirm_is_not_said_to() {
    let lab = lab(PEOPLE, "");
    let browser = lab.ana().await;
    let sentence = "Example ID does not confirm a new authentication";
    // The page that asks for a proof does not offer what cannot be sent.
    let page = lab.issue_page(&browser).await;
    assert!(page.body.contains(sentence), "{}", page.body);
    assert!(!page.body.contains("Sign in again"));
    assert!(!page.body.contains("name=\"fresh\""));
    assert!(!page.body.contains("name=\"token\""), "ana holds none");
    let refused = lab.issue(&browser, "").await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert!(refused.body.contains(sentence), "{}", refused.body);
    // Written by hand, it is refused before the provider is asked.
    let pressed = lab.prove(&browser, "/device").await;
    assert_eq!(pressed.status, StatusCode::FORBIDDEN);
    assert!(pressed.header("refresh").is_empty());
    assert!(pressed.body.contains(sentence));
    // Letting a program in asks for its code, and for a proof only when it may
    // act (ADR 86, 89).
    let (user_code, _) = ask_device(&lab.server).await;
    let (page, csrf) = approval_page(&lab.server, &browser, &user_code).await;
    assert!(!page.body.contains(sentence), "{}", page.body);
    assert!(page.body.contains("name=\"typed\""));
    let refused = approve_operator(&lab.server, &browser, &user_code, &csrf).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    let asked = format!("code={user_code}&typed={user_code}&role=viewer&csrf={csrf}");
    let headers = [("cookie", browser.as_str()), FORM];
    let approved = call(&lab.server, "POST", "/device", &headers, &asked).await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
}

#[tokio::test]
async fn a_token_of_their_own_proves_a_person_who_signed_in_by_an_account() {
    let owner = "[people.owner]\naccounts = [\"owner@example.com\"]\n";
    let lab = lab(owner, "");
    let back = lab.try_in(ANA, "owner@example.com", true).await;
    let browser = pair(&back.set_cookie(auth::SESSION_COOKIE).unwrap());
    let page = lab.issue_page(&browser).await;
    assert!(page.body.contains("name=\"token\""), "{}", page.body);
    // Another person's token is not their word.
    for (token, status) in [
        (KIOSK, StatusCode::FORBIDDEN),
        ("nonsense", StatusCode::FORBIDDEN),
        (OPERATOR, StatusCode::CREATED),
    ] {
        let answer = lab.issue(&browser, token).await;
        assert_eq!(answer.status, status, "{}", answer.body);
    }
}

#[tokio::test]
async fn choosing_the_same_account_again_confirms_where_the_owner_allows_it() {
    let bo = "[people.bo]\nrole = \"operator\"\naccounts = [\"bo@example.com\"]\n";
    let lab = lab(&format!("{PEOPLE}{bo}"), CONFIRM);
    let browser = lab.ana().await;
    let next = ISSUE.to_string();
    let page = lab.issue_page(&browser).await;
    assert!(
        page.body.contains("Confirm with Example ID"),
        "{}",
        page.body
    );
    assert!(page.body.contains("name=\"fresh\" value=\"on\""));
    let refused = lab.issue(&browser, "").await;
    assert_eq!(
        refused.status,
        StatusCode::FORBIDDEN,
        "a sign-in is no proof"
    );

    let press = || async {
        let pressed = lab.prove(&browser, &next).await;
        let url = pressed.header("refresh").replace("0;url=", "");
        assert_eq!(param(&url, "prompt"), "select_account");
        assert!(!url.contains("max_age"), "{url}");
        let state = pair(&pressed.set_cookie(controllers::sso::SSO_COOKIE).unwrap());
        (url, state)
    };
    // Another account, a person of this server too: the session stays.
    let (url, state) = press().await;
    let token = lab
        .fake
        .account(&param(&url, "nonce"), OTHER, "bo@example.com", true);
    let back = come_back(&lab.server, &lab.fake, &url, &state, token).await;
    assert_eq!(back.status, StatusCode::FORBIDDEN);
    assert!(
        back.body.contains("That is another account"),
        "{}",
        back.body
    );
    assert!(
        back.body.contains(&format!("href=\"{next}\"")),
        "{}",
        back.body
    );
    assert!(back.set_cookie(auth::SESSION_COOKIE).is_none());
    assert_eq!(lab.name(&browser).await, "ana");

    let (url, state) = press().await;
    let token = lab
        .fake
        .account(&param(&url, "nonce"), ANA, "ana@example.com", true);
    let back = come_back(&lab.server, &lab.fake, &url, &state, token).await;
    assert_eq!(back.header("refresh"), format!("0;url={next}?sent=1"));
    let fresh = pair(&back.set_cookie(auth::SESSION_COOKIE).unwrap());
    let id = fresh.split_once('=').unwrap().1.split_once('.').unwrap().0;
    let now = time::now_unix();
    for (at, holds) in [(now + 290, true), (now + 301, false)] {
        let session = lab.auth.provider_session(id, at).await.unwrap();
        assert_eq!(session.fresh, holds, "{}", at - now);
    }
    let made = lab.issue(&fresh, "").await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
}

#[tokio::test]
async fn an_operator_who_signed_in_by_an_account_has_a_way_in() {
    use paapeos_app::people::Directory;
    let lab = lab(PEOPLE, "");
    let roster = lab.auth.roster();
    assert!(
        lab.auth.operators_linked(&roster).is_empty(),
        "not used yet"
    );
    lab.ana().await;
    assert_eq!(lab.auth.operators_linked(&roster), ["ana"]);
    assert_eq!(lab.auth.ways_in().links.len(), 1);
    // What a change would leave: no address, no way in.
    let table = toml::from_str("[people.ana]\nrole = \"operator\"\n").unwrap();
    let without = Roster::from_table(&table).unwrap();
    assert!(lab.auth.operators_linked(&without).is_empty());
}

#[tokio::test]
async fn only_a_proof_just_given_makes_a_cookie_more_than_a_copy() {
    let lab = lab(PEOPLE, CONFIRM);
    let alone = |browser: String, later: u64| {
        let auth = lab.auth.clone();
        async move {
            let cookie = browser.split_once('=').unwrap().1;
            let session = auth.resume(cookie, time::now_unix() + later).await;
            session.expect("a session").cookie_alone
        }
    };
    // A token typed in this browser, for five minutes.
    let typed = call(
        &lab.server,
        "POST",
        "/login",
        &[FORM],
        &format!("token={OPERATOR}&next=/"),
    )
    .await;
    let typed = pair(&typed.set_cookie(auth::SESSION_COOKIE).unwrap());
    assert!(!alone(typed.clone(), 0).await);
    assert!(!alone(typed.clone(), 290).await);
    assert!(alone(typed.clone(), 301).await);

    // The server's own command, for five minutes: whoever it let in may have
    // no token, and nothing at the provider.
    let there = lab.by_the_server("ana").await;
    assert!(!alone(there.clone(), 0).await);
    assert!(!alone(there.clone(), 290).await);
    assert!(alone(there.clone(), 301).await);
    // Their password, for five minutes: the one the server gave them.
    let set = lab
        .auth
        .set_password("server", "ana", "a long walk home", None, None);
    assert!(set.await.unwrap());
    let typed = "name=ana&password=a+long+walk+home&next=/";
    let typed = call(&lab.server, "POST", "/login", &[FORM], typed).await;
    let typed = pair(&typed.set_cookie(auth::SESSION_COOKIE).unwrap());
    assert!(!alone(typed.clone(), 0).await);
    assert!(!alone(typed.clone(), 290).await);
    assert!(alone(typed, 301).await);
    // A browser approved from another one is a cookie and nothing more, also
    // when that one had just proved who it is.
    let headers = [FORM, ("user-agent", PHONE)];
    let asked = call(&lab.server, "POST", "/login/device", &headers, "name=ana").await;
    let waiting = pair(&asked.set_cookie(auth::DEVICE_LOGIN_COOKIE).unwrap());
    let headers = [("cookie", waiting.as_str())];
    let user_code = waiting.split('.').nth(2).unwrap();
    let (page, csrf) = approval_page(&lab.server, &there, user_code).await;
    let id = page.body.split("name=\"code\" value=\"").nth(1).unwrap();
    let id = id.split('"').next().unwrap();
    let shown = call(&lab.server, "GET", "/login/device", &headers, "").await;
    let code = shown.body.split("Verification code ").nth(1).unwrap();
    let code = code.split('"').next().unwrap().replace(' ', "");
    let body = format!("code={id}&who=me&role=operator&typed={code}&csrf={csrf}");
    let headers_of = [("cookie", there.as_str()), FORM];
    let approved = call(&lab.server, "POST", "/device", &headers_of, &body).await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    tokio::time::sleep(Duration::from_secs(6)).await;
    let entered = call(&lab.server, "GET", "/login/device", &headers, "").await;
    let copy = pair(&entered.set_cookie(auth::SESSION_COOKIE).unwrap());
    assert!(alone(copy, 0).await);

    // A sign-in at the provider is none, since a session may be open there;
    // choosing the account again is, where the owner takes it as one.
    let ana = lab.ana().await;
    assert!(alone(ana.clone(), 0).await);
    let next = "/settings/people";
    let headers = [("cookie", ana.as_str())];
    let asked = format!("/login?why=prove&next={next}");
    let page = call(&lab.server, "GET", &asked, &headers, "").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(
        page.body.contains("Confirm that it is you"),
        "{}",
        page.body
    );
    assert!(page.body.contains("name=\"fresh\" value=\"on\""));
    assert!(page
        .body
        .contains(&format!("name=\"next\" value=\"{next}\"")));
    let pressed = lab.prove(&ana, next).await;
    let url = pressed.header("refresh").replace("0;url=", "");
    let state = pair(&pressed.set_cookie(controllers::sso::SSO_COOKIE).unwrap());
    let token = lab
        .fake
        .account(&param(&url, "nonce"), ANA, "ana@example.com", true);
    let back = come_back(&lab.server, &lab.fake, &url, &state, token).await;
    let proved = pair(&back.set_cookie(auth::SESSION_COOKIE).unwrap());
    assert!(!alone(proved.clone(), 0).await);
    assert!(alone(proved, 301).await);
    // Nobody signed in reads the usual page.
    let nobody = call(&lab.server, "GET", &asked, &[], "").await;
    assert!(!nobody.body.contains("Confirm that it is you"));
}

#[path = "authority_tests.rs"]
mod authority;
