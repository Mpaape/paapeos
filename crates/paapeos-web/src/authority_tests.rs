//! Who may change who signs in (ADR 84, 86), asked over the actions of the
//! catalog on a server that keeps its settings: what a proof stands before,
//! what a device let in today may not do, and what ends with a session that
//! somebody else ended.

use super::*;
use paapeos_app::settings::{Apply, Prepared, Probe, Settings};
use paapeos_core::ports::SessionStore;
use paapeos_core::session::SessionRecord;
use paapeos_core::settings::{Policy, Version};

const DAY: u64 = 86_400;
const VIC: &str = "[people.vic]\nrole = \"viewer\"\n";

/// Puts the people of a saved change in place, as the composition root does.
struct Applies(Auth);

struct Ready {
    auth: Auth,
    people: Roster,
}

#[async_trait]
impl Prepared for Ready {
    fn notes(&self) -> Vec<String> {
        Vec::new()
    }

    async fn swap(self: Box<Self>) {
        self.auth.set_roster(self.people);
        self.auth.reconcile_roster_access("settings").await;
    }
}

#[async_trait]
impl Apply for Applies {
    async fn prepare(&self, merged: &toml::Table) -> Result<Box<dyn Prepared>, String> {
        Ok(Box::new(Ready {
            auth: self.0.clone(),
            people: Roster::from_table(merged)?,
        }))
    }

    async fn probe(&self, _: &toml::Table, id: &str) -> Result<Probe, String> {
        Err(format!("no service \"{id}\""))
    }
}

/// The notes of `MemoryStore`, that let others go on while they are written,
/// as those on a disk do.
struct Written(Arc<MemoryStore>);

#[async_trait]
impl StateStore for Written {
    async fn get(&self, key: &str) -> ProviderResult<Option<Vec<u8>>> {
        tokio::task::yield_now().await;
        self.0.get(key).await
    }
    async fn put(&self, key: &str, value: Vec<u8>) -> ProviderResult<()> {
        tokio::task::yield_now().await;
        self.0.put(key, value).await
    }
    async fn delete(&self, key: &str) -> ProviderResult<()> {
        self.0.delete(key).await
    }
    async fn keys(&self, prefix: &str) -> ProviderResult<Vec<String>> {
        self.0.keys(prefix).await
    }
}

/// [`lab`], whose people are the file's and are changed over the catalog, and
/// whose administrators are told of who is let in.
async fn with_settings(people: &str) -> Lab {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(provider());
    let nothing = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200));
    let mut state = state_from(OIDC, &store, &fake, true, nothing);
    state.auth = state
        .auth
        .with_credentials(store.clone(), store.clone())
        .with_passwords(store.clone(), store.clone());
    let auth = state.auth.clone();
    let file = format!("[[auth.tokens]]\nname = \"owner\"\nrole = \"operator\"\n{people}");
    let file: toml::Table = toml::from_str(&file).unwrap();
    auth.set_roster(Roster::from_table(&file).unwrap());
    let settings = Settings::new(
        Arc::new(Written(store.clone())),
        store.clone(),
        file,
        Policy::default(),
        Arc::new(Applies(auth.clone())),
        Version::empty(),
        None,
    );
    let clock = Arc::new(paapeos_core::ports::SystemClock);
    let bus = Arc::new(Bus::new(store.clone(), clock, 100, 8).await.unwrap());
    let notifier = Notifier::new(bus, store.clone(), None).with_roster(auth.roster_handle());
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
        .with_audit(store.clone())
        .with_notifier(Arc::new(notifier))
        .with_people(Arc::new(auth.clone()))
        .with_settings(Arc::new(settings));
    state.service = Arc::new(service);
    Lab {
        server: router(state),
        auth,
        fake,
        store,
    }
}

/// Who runs an action: a program by its token, or a browser of this site.
enum By<'a> {
    Program(&'a str),
    Browser(&'a str),
}

impl Lab {
    /// What the script of a page of `cookie` sends.
    async fn sends(&self, cookie: &str, path: &str, body: &str) -> Answer {
        let headers = [("cookie", cookie)];
        let page = call(&self.server, "GET", "/sessions", &headers, "").await;
        let csrf = page.body.split("name=\"csrf\" value=\"").nth(1).unwrap();
        let headers = [
            ("cookie", cookie),
            ("x-csrf-token", &csrf[..64]),
            ("content-type", "application/json"),
        ];
        call(&self.server, "POST", path, &headers, body).await
    }

    async fn act(&self, by: By<'_>, action: &str, arguments: Value) -> Answer {
        let path = format!("/api/v1/actions/{action}");
        let body = json!({ "arguments": arguments }).to_string();
        match by {
            By::Browser(cookie) => self.sends(cookie, &path, &body).await,
            By::Program(bearer) => {
                let headers = [
                    ("authorization", bearer),
                    ("content-type", "application/json"),
                ];
                call(&self.server, "POST", &path, &headers, &body).await
            }
        }
    }

    /// The bearer token of a program `cookie`'s holder lets in as an
    /// operator: the code typed is all it asks for.
    async fn operator_program(&self, cookie: &str) -> String {
        let collected = approve_device(&self.server, cookie).await;
        let token = collected.json()["access_token"].clone();
        format!("Bearer {}", token.as_str().expect(&collected.body))
    }

    /// A browser that `cookie`'s holder lets in, for `who` as `role`.
    async fn browser(&self, cookie: &str, who: &str, role: &str) -> String {
        let headers = [FORM, ("user-agent", PHONE)];
        let asked = call(&self.server, "POST", "/login/device", &headers, "name=New").await;
        let waiting = pair(&asked.set_cookie(auth::DEVICE_LOGIN_COOKIE).unwrap());
        let shown = [("cookie", waiting.as_str())];
        let shown = call(&self.server, "GET", "/login/device", &shown, "").await;
        let code = shown.body.split("Verification code ").nth(1).unwrap();
        let code = code.split('"').next().unwrap().replace(' ', "");
        let user_code = waiting.split('.').nth(2).unwrap();
        let (_, csrf) = approval_page(&self.server, cookie, user_code).await;
        let body = format!("code={user_code}&who={who}&role={role}&typed={code}&csrf={csrf}");
        let headers = [("cookie", cookie), FORM];
        let approved = call(&self.server, "POST", "/device", &headers, &body).await;
        assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
        let headers = [("cookie", waiting.as_str())];
        let look = || call(&self.server, "GET", "/login/device", &headers, "");
        let mut entered = look().await;
        if entered.set_cookie(auth::SESSION_COOKIE).is_none() {
            // Asked too soon it only waits longer.
            tokio::time::sleep(Duration::from_secs(6)).await;
            entered = look().await;
        }
        pair(&entered.set_cookie(auth::SESSION_COOKIE).expect("a session"))
    }

    /// A browser that waits for the server's own command, and is let in by it
    /// to name the first administrator.
    async fn founding(&self) -> String {
        let headers = [FORM, ("user-agent", PHONE)];
        let asked = call(&self.server, "POST", "/login/device", &headers, "").await;
        let waiting = pair(&asked.set_cookie(auth::DEVICE_LOGIN_COOKIE).unwrap());
        let shown = [("cookie", waiting.as_str())];
        let shown = call(&self.server, "GET", "/login/device", &shown, "").await;
        let code = shown.body.split("Verification code ").nth(1).unwrap();
        let code = code.split('"').next().unwrap();
        let request = self.auth.answer_locally(None, code).await.unwrap();
        self.auth.admit_locally(&request.id, None).await.unwrap();
        waiting
    }

    async fn sessions(&self) -> Vec<SessionRecord> {
        SessionStore::sessions(self.store.as_ref()).await.unwrap()
    }

    /// Makes every session `seconds` older.
    async fn ages(&self, seconds: u64) {
        for mut record in self.sessions().await {
            record.created_at -= seconds;
            let saved = self.store.save(&record, Some(record.version)).await;
            assert!(saved.unwrap(), "nobody else writes here");
        }
    }
}

/// An account is a way in that nothing done to a device takes back (ADR 84):
/// one that was let in today gives none, to a new member either.
#[tokio::test]
#[ignore = "does not hold yet: a new member is added with an account on the first day"]
async fn a_device_let_in_today_gives_nobody_an_account() {
    let lab = with_settings(PEOPLE).await;
    let browser = lab.ana().await;
    let eve = json!({
        "name": "eve", "role": "member", "accounts": ["eve@example.net"], "version": 0,
    });
    // The cookie that let it in gives none by itself.
    let refused = lab
        .act(By::Browser(&browser), "people_add", eve.clone())
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    assert!(refused.body.contains("why=prove"), "{}", refused.body);
    let program = lab.operator_program(&browser).await;
    let given = lab.act(By::Program(&program), "people_add", eve).await;
    assert_eq!(given.status, StatusCode::FORBIDDEN, "{}", given.body);
}

/// Nor does a program later, when all that ever said whose it is was the
/// cookie of whoever approved it.
#[tokio::test]
#[ignore = "to be decided: a program is not asked for the proof its approver was not asked for"]
async fn a_program_a_cookie_let_in_gives_nobody_an_account() {
    let lab = with_settings(PEOPLE).await;
    let browser = lab.ana().await;
    let program = lab.operator_program(&browser).await;
    lab.ages(DAY + 1).await;
    let more = json!({
        "name": "ana", "accounts": ["ana@example.com", "eve@example.net"], "version": 0,
    });
    let given = lab.act(By::Program(&program), "people_set", more).await;
    assert_eq!(given.status, StatusCode::FORBIDDEN, "{}", given.body);
}

#[tokio::test]
async fn an_agent_unlinks_no_account_unless_the_settings_name_it() {
    let lab = with_settings(PEOPLE).await;
    let browser = lab.ana().await;
    let owner = format!("Bearer {OPERATOR}");
    let headers = [
        ("authorization", owner.as_str()),
        ("content-type", "application/json"),
    ];
    let body = json!({ "name": "helper", "kind": "agent", "role": "operator" }).to_string();
    let made = call(&lab.server, "POST", "/api/v1/credentials", &headers, &body).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
    let helper = format!("Bearer {}", made.json()["token"].as_str().unwrap());
    let account = json!({ "name": "ana", "account": "ana@example.com" });
    let refused = lab
        .act(By::Program(&helper), "people_account_unlink", account)
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    assert!(
        refused.body.contains("[settings] agents"),
        "{}",
        refused.body
    );
    assert_eq!(lab.name(&browser).await, "ana");
}

#[tokio::test]
#[ignore = "does not hold yet: unlinking does not ask about the first day"]
async fn a_device_let_in_today_unlinks_no_account() {
    let lab = with_settings(PEOPLE).await;
    let browser = lab.ana().await;
    lab.ages(DAY).await;
    let today = lab.browser(&browser, "me", "operator").await;
    let account = json!({ "name": "ana", "account": "ana@example.com" });
    let unlinked = lab
        .act(By::Browser(&today), "people_account_unlink", account)
        .await;
    assert!(
        !unlinked.status.is_success(),
        "it would end sessions older than itself: {}",
        unlinked.body
    );
    assert_eq!(lab.name(&browser).await, "ana");
}

/// ADR 17, 84: what ends the session of somebody who signs in by an account
/// ends every device it let in, another viewer's too.
#[tokio::test]
#[ignore = "does not hold yet: the sessions end alone"]
async fn whatever_ends_the_session_of_an_account_ends_whom_it_let_in() {
    let mut stayed = Vec::new();
    for how in ["unlinked", "taken out", "signed out at the provider"] {
        let lab = with_settings(&format!("{PEOPLE}{VIC}")).await;
        let browser = lab.ana().await;
        let vic = lab.browser(&browser, "person:vic", "viewer").await;
        assert_eq!(lab.name(&vic).await, "vic");
        let owner = format!("Bearer {OPERATOR}");
        let ended = match how {
            "unlinked" => {
                let account = json!({ "name": "ana", "account": "ana@example.com" });
                lab.act(By::Program(&owner), "people_account_unlink", account)
                    .await
            }
            "taken out" => {
                let none = json!({ "name": "ana", "version": 0, "accounts": [] });
                lab.act(By::Program(&owner), "people_set", none).await
            }
            _ => {
                let claims = json!({
                    "iss": ISSUER, "aud": "paapeos", "iat": time::now_unix(), "jti": "j1",
                    "sub": ANA, "events": { BACKCHANNEL_EVENT: {} },
                });
                let head = json!({ "alg": "EdDSA", "kid": "k1", "typ": "logout+jwt" });
                let sent = format!("logout_token={}", lab.fake.sign(&head, &claims));
                call(&lab.server, "POST", "/login/sso/logout", &[FORM], &sent).await
            }
        };
        assert_eq!(ended.status, StatusCode::OK, "{how}: {}", ended.body);
        assert!(lab.name(&browser).await.is_null(), "{how}: ana is out");
        if !lab.name(&vic).await.is_null() {
            stayed.push(how);
        }
    }
    assert!(stayed.is_empty(), "vic's device stayed: {stayed:?}");
}

#[tokio::test]
#[ignore = "does not hold yet: undoing an approval does not ask about the first day"]
async fn a_device_let_in_today_takes_out_no_administrator() {
    let lab = with_settings(PEOPLE).await;
    let browser = lab.ana().await;
    lab.ages(DAY).await;
    let today = lab.browser(&browser, "me", "operator").await;
    // The older device lets a second administrator in, whom that creates.
    let second = lab.browser(&browser, "new", "operator").await;
    assert_eq!(lab.name(&second).await, "new");
    let sessions = lab.sessions().await;
    let theirs = sessions.iter().find(|one| one.principal.name == "new");
    let approval = theirs.unwrap().approval.as_ref().unwrap().id.clone();
    let path = format!("/api/v1/device/approvals/{approval}/undo");
    let undone = lab.sends(&today, &path, "{}").await;
    assert_eq!(
        lab.auth.roster().role("new"),
        Some(Role::Operator),
        "{}: {}",
        undone.status,
        undone.body
    );
}

/// Undoing the approval that made a user takes them out, also when their device
/// chose a password and they came in with it somewhere else.
#[tokio::test]
async fn a_user_an_approval_made_goes_with_it_whatever_password_they_chose() {
    const CHOSEN: &str = "a long walk home";
    let lab = with_settings(PEOPLE).await;
    let browser = lab.ana().await;
    let made = lab.browser(&browser, "new", "member").await;
    let page = [("cookie", made.as_str())];
    let page = call(&lab.server, "GET", "/sessions", &page, "").await;
    let csrf = page.body.split("name=\"csrf\" value=\"").nth(1).unwrap()[..64].to_string();
    let headers = [FORM, ("cookie", made.as_str())];
    let sent = format!("csrf={csrf}&password={}", encode(CHOSEN));
    call(&lab.server, "POST", "/password", &headers, &sent).await;
    let typed = format!("name=New&password={}", encode(CHOSEN));
    let elsewhere = [FORM, ("user-agent", PHONE)];
    let entered = call(&lab.server, "POST", "/login", &elsewhere, &typed).await;
    let second = pair(&entered.set_cookie(auth::SESSION_COOKIE).expect("new is in"));
    assert_eq!(lab.name(&second).await, "new");
    let sessions = lab.sessions().await;
    let approval = sessions.iter().find_map(|one| {
        let theirs = one.principal.name == "new";
        one.approval
            .as_ref()
            .filter(|_| theirs)
            .map(|one| one.id.clone())
    });
    let path = format!("/api/v1/device/approvals/{}/undo", approval.unwrap());
    let undone = lab.sends(&browser, &path, "{}").await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    assert!(
        lab.name(&second).await.is_null(),
        "their other device is out"
    );
    assert_eq!(lab.auth.roster().role("new"), None, "and so are they");
}

/// Nor does a credential of theirs keep them.
#[tokio::test]
#[ignore = "holds once undoing an approval calls Credentials::take_back"]
async fn a_user_an_approval_made_goes_with_it_whatever_they_issued() {
    let lab = with_settings(PEOPLE).await;
    let browser = lab.ana().await;
    let made = lab.browser(&browser, "new", "member").await;
    let helper = json!({ "name": "helper", "kind": "agent", "role": "member" }).to_string();
    let issued = lab.sends(&made, "/api/v1/credentials", &helper).await;
    assert_eq!(issued.status, StatusCode::CREATED, "{}", issued.body);
    let sessions = lab.sessions().await;
    let theirs = sessions.iter().find(|one| one.principal.name == "new");
    let approval = theirs.unwrap().approval.as_ref().unwrap().id.clone();
    let path = format!("/api/v1/device/approvals/{approval}/undo");
    let undone = lab.sends(&browser, &path, "{}").await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    assert_eq!(lab.auth.roster().role("new"), None);
}

/// Nor do those stay whom an undone device added: here one that it let in, and
/// one whose invitation nobody used yet. Whoever its user had added stays.
#[tokio::test]
async fn the_users_that_an_undone_device_added_go_with_it() {
    let lab = with_settings(PEOPLE).await;
    let browser = lab.ana().await;
    lab.browser(&browser, "new", "member").await;
    let today = lab.browser(&browser, "me", "operator").await;
    let sessions = lab.sessions().await;
    let its = |one: &&SessionRecord| one.principal.name == "ana" && one.approval.is_some();
    let its = sessions.iter().find(its).unwrap();
    let undo = its.approval.as_ref().unwrap().id.clone();
    let added = lab.browser(&today, "new", "member").await;
    let added = lab.name(&added).await.as_str().unwrap().to_string();
    let invite = json!({ "name": "Bo", "role": "member" }).to_string();
    let invited = lab
        .sends(&today, "/api/v1/device/invitations", &invite)
        .await;
    assert_eq!(invited.status, StatusCode::OK, "{}", invited.body);
    for who in ["new", &added, "bo"] {
        assert_eq!(lab.auth.roster().role(who), Some(Role::Member), "{who}");
    }
    let path = format!("/api/v1/device/approvals/{undo}/undo");
    let undone = lab.sends(&browser, &path, "{}").await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    for who in [added.as_str(), "bo"] {
        assert_eq!(lab.auth.roster().role(who), None, "{who}");
    }
    assert_eq!(lab.auth.roster().role("new"), Some(Role::Member));
}

/// The person who names themselves presses twice: one administrator is made.
#[tokio::test]
#[ignore = "does not hold yet: two requests at once make two, without the script of the page"]
async fn the_first_administrator_is_made_once() {
    let lab = with_settings("").await;
    assert!(lab.auth.in_setup());
    let waiting = lab.founding().await;
    let press = || async {
        let headers = [FORM, ("cookie", waiting.as_str()), ("user-agent", PHONE)];
        call(
            &lab.server,
            "POST",
            "/login/administrator",
            &headers,
            "name=Eva",
        )
        .await
    };
    let (first, second) = tokio::join!(press(), press());
    let made: Vec<String> = lab
        .auth
        .roster()
        .people()
        .filter(|person| person.role == Role::Operator && !person.token)
        .map(|person| person.name.clone())
        .collect();
    assert_eq!(made, ["eva"], "{} {}", first.status, second.status);
    assert!(!lab.auth.in_setup());
}
