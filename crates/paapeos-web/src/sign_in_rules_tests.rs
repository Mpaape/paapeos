//! What stands around an approval (ADR 86), rule by rule: who is told of it,
//! how long it can be undone, what a device let in today may give out, what
//! ends with the session that approved, and whom the server's own command
//! answers.

use super::*;
use paapeos_core::events::EventKind;
use paapeos_core::ports::{NotificationStore, ProviderError, StateStore};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const KEY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const OWN: &str = "192.0.2.10";
const NEAR: &str = "127.0.0.1:5000";
const GOOD: &str = "a long walk home";
const OTHER: &str = "another long walk";
const THIRD: &str = "a third long walk";
/// Two administrators, a viewer and a member.
const MORE: &str = "[people.phone]\nrole = \"operator\"\ndisplay = \"Eva\"\n\n[people.leo]\nrole = \"operator\"\n\n[people.vic]\nrole = \"viewer\"\n\n[people.ana]\nrole = \"member\"\ndisplay = \"Ana Lima\"\n";

struct Lab {
    server: Router,
    store: Arc<MemoryStore>,
}

/// A server that issues credentials, keeps passwords, tells its administrators
/// and answers its own command, listening on [`OWN`] alone.
async fn lab() -> Lab {
    let store = Arc::new(MemoryStore::default());
    lab_over(&store, store.clone(), store.clone()).await
}

/// The same, whose passwords are kept in `notes`, and its sessions in
/// `sessions`.
async fn lab_over(
    store: &Arc<MemoryStore>,
    notes: Arc<dyn StateStore>,
    sessions: Arc<dyn SessionStore>,
) -> Lab {
    let store = store.clone();
    let whole = |auth: Auth| {
        let auth = auth
            .with_sessions(sessions, store.clone(), true)
            .with_credentials(store.clone(), store.clone())
            .with_passwords(notes, store.clone());
        auth.with_command(auth::ServerCommand {
            key: Some(KEY.to_string()),
            own_address: Some(OWN.parse().unwrap()),
            lines: Vec::new(),
        })
    };
    let raw = both_tokens();
    let server = server_of(&store, &raw, whole, MORE, Providers::default()).await;
    Lab { server, store }
}

impl Lab {
    /// Whoever asked last is let in by `home` with what `set` adds; the id of
    /// the approval.
    async fn lets_in(&self, home: &Home<'_>, code: &str, set: Value) -> String {
        let id = home.look().await["requests"][0]["id"].clone();
        let id = id.as_str().unwrap().to_string();
        let mut sent = json!({ "answer": code });
        sent.as_object_mut()
            .unwrap()
            .extend(set.as_object().unwrap().clone());
        let given = home.answer(&id, sent).await;
        assert_eq!(given.status, StatusCode::OK, "{}", given.body);
        id
    }

    /// The approvals `who` was told of, each with what was said.
    async fn told(&self, who: &str) -> Vec<(String, String)> {
        let all = NotificationStore::notifications(self.store.as_ref(), who, false, 100);
        let all = all.await.unwrap().into_iter();
        all.filter_map(|one| match one.event.kind {
            EventKind::DeviceAdmitted { approval, text, .. } => {
                Some((approval.unwrap_or_default(), text))
            }
            _ => None,
        })
        .collect()
    }

    async fn command(&self, route: &str, body: Value) -> Answer {
        let key = format!("Local {KEY}");
        let headers = [("authorization", key.as_str())];
        let path = format!("/local/v1/{route}");
        call_from(
            &self.server,
            NEAR,
            "POST",
            &path,
            &headers,
            &body.to_string(),
        )
        .await
    }

    /// The server's own command lets in, as `who`, the browser that shows
    /// `code`.
    async fn by_the_command(&self, code: &str, who: &str) -> Answer {
        let answered = self.command("answer", json!({ "code": code })).await;
        assert_eq!(answered.status, StatusCode::OK, "{}", answered.body);
        let body = json!({ "id": answered.json()["id"], "user": who });
        self.command("approve", body).await
    }

    /// The sign-in page, sent with a name and a password.
    async fn types(&self, name: &str, password: &str) -> Answer {
        let (name, password) = (percent_encode(name), percent_encode(password));
        let headers = [FORM, SECURE_PAGE, ("user-agent", PHONE)];
        let sent = format!("name={name}&password={password}");
        call_from(&self.server, LOCAL, "POST", "/login", &headers, &sent).await
    }

    /// The browser `cookie` chooses `password` where a user does.
    async fn chooses(&self, cookie: &str, password: &str) -> Answer {
        self.changes(cookie, "", password).await
    }

    /// The same, giving the one they have.
    async fn changes(&self, cookie: &str, current: &str, password: &str) -> Answer {
        let csrf = Home::of(&self.server, cookie).await.csrf;
        let headers = [("cookie", cookie), FORM, SECURE_PAGE];
        let (current, password) = (percent_encode(current), percent_encode(password));
        let sent = format!("csrf={csrf}&current={current}&password={password}");
        call_from(&self.server, LOCAL, "POST", "/password", &headers, &sent).await
    }

    /// `home` lets a device of Ana's in, a member without a password: its
    /// session, and the way to undo it.
    async fn lets_ana_in(&self, home: &Home<'_>) -> (String, String) {
        let (waiting, code) = asks(&self.server, "name=Ana+Lima").await;
        let id = self.lets_in(home, &code, json!({})).await;
        let device = collects(&self.server, &waiting).await;
        (device, format!("/api/v1/device/approvals/{id}/undo"))
    }

    /// What sends the browser that uses an invitation of `home` for Ana.
    async fn invites_ana(&self, home: &Home<'_>) -> String {
        let invite = json!({ "name": "Ana Lima", "role": "member" });
        let path = "/api/v1/device/invitations";
        let made = home.ask("POST", path, invite).await;
        assert_eq!(made.status, StatusCode::OK, "{}", made.body);
        let url = made.json()["url"].as_str().unwrap().to_string();
        format!("ticket={}", url.split('#').nth(1).unwrap())
    }

    /// Whoever uses it: their session, when it lets them in.
    async fn uses(&self, invitation: &str) -> Option<String> {
        let headers = [FORM, ("user-agent", PHONE)];
        let path = "/device/enrol";
        let entered = call(&self.server, "POST", path, &headers, invitation).await;
        Some(entered.cookie(auth::SESSION_COOKIE)?.0)
    }

    /// The same for the browser that waits with the cookie `waiting`.
    async fn comes(&self, waiting: &str) -> Option<String> {
        let answer = open(&self.server, waiting, "/login/device").await;
        Some(answer.cookie(auth::SESSION_COOKIE)?.0)
    }

    /// Whether Ana comes in with `password`: her session then.
    async fn ana_with(&self, password: &str) -> Option<String> {
        let entered = self.types("Ana Lima", password).await;
        Some(entered.cookie(auth::SESSION_COOKIE)?.0)
    }
}

#[tokio::test]
async fn a_device_let_in_today_issues_no_credential_that_reads_everything() {
    let lab = lab().await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let program = approve_a_program(&lab.server, &phone, "operator", "").await;
    let issue = |bearer: String, name: &'static str, role: &'static str| {
        let server = &lab.server;
        async move {
            let headers = [
                ("authorization", bearer.as_str()),
                ("content-type", "application/json"),
            ];
            let body = json!({ "name": name, "kind": "agent", "role": role }).to_string();
            call(server, "POST", "/api/v1/credentials", &headers, &body).await
        }
    };
    for role in ["operator", "viewer"] {
        let refused = issue(program.clone(), "helper", role).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
        assert!(refused.body.contains("added today"), "{}", refused.body);
    }
    let small = issue(program, "helper", "member").await;
    assert_eq!(small.status, StatusCode::CREATED, "{}", small.body);
    // A token has no first day.
    let owner = format!("Bearer {OPERATOR}");
    let whole = issue(owner, "other", "operator").await;
    assert_eq!(whole.status, StatusCode::CREATED, "{}", whole.body);
}

#[tokio::test]
async fn a_device_the_command_let_in_has_no_first_day() {
    let lab = lab().await;
    sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let (waiting, code) = asks(&lab.server, "server=on").await;
    let done = lab.by_the_command(&code, "phone").await;
    assert_eq!(done.status, StatusCode::NO_CONTENT, "{}", done.body);
    let browser = collects(&lab.server, &waiting).await;
    let home = Home::of(&lab.server, &browser).await;
    assert_eq!(home.look().await["first_day"], Value::Null);
    let offered = home.ask("POST", "/api/v1/device/offer", json!({})).await;
    assert_eq!(offered.status, StatusCode::OK, "{}", offered.body);
}

#[tokio::test]
async fn the_command_is_answered_at_the_one_address_the_server_listens_on() {
    let lab = lab().await;
    let key = format!("Local {KEY}");
    let right = ("authorization", key.as_str());
    let path = "/local/v1/requests";
    let own = format!("{OWN}:5000");
    let answer = call_from(&lab.server, &own, "GET", path, &[right], "").await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    let forwarded = [right, ("x-forwarded-for", OWN)];
    let refused = call_from(&lab.server, &own, "GET", path, &forwarded, "").await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND);
    for peer in ["192.0.2.11:5000", LOCAL] {
        let refused = call_from(&lab.server, peer, "GET", path, &[right], "").await;
        assert_eq!(refused.status, StatusCode::NOT_FOUND, "{peer}");
    }
}

/// A store of notes that cannot be read.
struct Unread;

#[paapeos_core::async_trait]
impl StateStore for Unread {
    async fn get(&self, _: &str) -> ProviderResult<Option<Vec<u8>>> {
        Err(ProviderError::Unreachable("disk gone".into()))
    }
    async fn put(&self, _: &str, _: Vec<u8>) -> ProviderResult<()> {
        Err(ProviderError::Unreachable("disk gone".into()))
    }
    async fn delete(&self, _: &str) -> ProviderResult<()> {
        Err(ProviderError::Unreachable("disk gone".into()))
    }
    async fn keys(&self, _: &str) -> ProviderResult<Vec<String>> {
        Err(ProviderError::Unreachable("disk gone".into()))
    }
}

#[tokio::test]
async fn a_note_that_cannot_be_read_makes_no_new_server() {
    let store = Arc::new(MemoryStore::default());
    let settings: auth::AuthSettings = toml::from_str(&both_tokens()).unwrap();
    let auth = Auth::from_settings(&settings)
        .unwrap()
        .with_sessions(store.clone(), store.clone(), true)
        .with_credentials(Arc::new(Unread), store.clone());
    assert!(auth.in_setup(), "nobody has asked the store yet");
    auth.remember_setup().await;
    assert!(!auth.in_setup());
}

/// Notes that cannot be written while the disk is `full`.
struct Notes {
    kept: Arc<MemoryStore>,
    full: AtomicBool,
}

#[paapeos_core::async_trait]
impl StateStore for Notes {
    async fn get(&self, key: &str) -> ProviderResult<Option<Vec<u8>>> {
        self.kept.get(key).await
    }
    async fn put(&self, key: &str, value: Vec<u8>) -> ProviderResult<()> {
        if self.full.load(Ordering::SeqCst) {
            return Err(ProviderError::Unreachable("disk full".into()));
        }
        self.kept.put(key, value).await
    }
    async fn delete(&self, key: &str) -> ProviderResult<()> {
        self.kept.delete(key).await
    }
    async fn keys(&self, prefix: &str) -> ProviderResult<Vec<String>> {
        self.kept.keys(prefix).await
    }
}

/// What could not be undone later is not opened: whoever was let in, by an
/// approval or by an invitation, is told to try again, and comes in once it
/// can be noted.
#[tokio::test]
async fn an_approval_that_cannot_be_noted_lets_nobody_in_until_it_can() {
    let store = Arc::new(MemoryStore::default());
    let notes = Arc::new(Notes {
        kept: store.clone(),
        full: AtomicBool::new(false),
    });
    let mut within = None;
    let whole = |auth: Auth| {
        let auth = auth.with_credentials(notes.clone(), store.clone());
        within = Some(auth.clone());
        auth
    };
    let raw = both_tokens();
    let server = server_of(&store, &raw, whole, MORE, Providers::default()).await;
    let within = within.unwrap();
    let lab = Lab {
        server,
        store: store.clone(),
    };
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let home = Home::of(&lab.server, &phone).await;
    let (waiting, code) = asks(&lab.server, "name=Ana+Lima").await;
    let id = lab.lets_in(&home, &code, json!({})).await;
    let invitation = lab.invites_ana(&home).await;
    let device_code = waiting.split_once('=').unwrap().1;
    let device_code: Vec<&str> = device_code.split('.').take(2).collect();
    let device_code = device_code.join(".");
    let collects = |later: u64| {
        let now = time::now_unix() + later;
        within.collect_device(
            &device_code,
            paapeos_core::session::SessionKind::Browser,
            now,
        )
    };

    notes.full.store(true, Ordering::SeqCst);
    let again = collects(0).await;
    assert!(matches!(again, Ok(auth::Collected::SlowDown { .. })));
    let headers = [FORM, ("user-agent", PHONE)];
    let path = "/device/enrol";
    let refused = call(&lab.server, "POST", path, &headers, &invitation).await;
    assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(refused.body.contains("Try again."), "{}", refused.body);
    let open = SessionStore::sessions(store.as_ref()).await.unwrap();
    assert_eq!(open.len(), 1, "the administrator's: {open:?}");

    notes.full.store(false, Ordering::SeqCst);
    let entered = collects(10).await;
    assert!(matches!(entered, Ok(auth::Collected::Cookie(_))));
    assert!(lab.uses(&invitation).await.is_some(), "it was not spent");
    let undo = format!("/api/v1/device/approvals/{id}/undo");
    let undone = home.ask("POST", &undo, json!({})).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
}

#[tokio::test]
async fn whoever_asks_learns_nothing_of_the_name_they_typed() {
    let lab = lab().await;
    sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let mut seen = Vec::new();
    for (at, name) in ["Ana Lima", "leo", "Zoe Nobody"].into_iter().enumerate() {
        // Each from a place of its own: a place asks a few times a minute.
        let peer = format!("10.0.2.{at}:4000");
        let headers = [FORM, SECURE_PAGE, ("user-agent", TV)];
        let sent = format!("name={}", name.replace(' ', "+"));
        let path = "/login/device";
        let asked = call_from(&lab.server, &peer, "POST", path, &headers, &sent).await;
        let (waiting, set) = asked.cookie(auth::DEVICE_LOGIN_COOKIE).unwrap();
        let shown = open(&lab.server, &waiting, path).await;
        let state = open(&lab.server, &waiting, "/login/device/state").await;
        // The picture of the link differs with its code, as every digit does.
        let text = |body: &str| {
            let (before, rest) = body.split_once("<svg").unwrap_or((body, ""));
            let after = rest.split_once("</svg>").map_or("", |(_, after)| after);
            let whole = format!("{before}{after}").replace(name, "NAME");
            let digits = |letter: char| if letter.is_ascii_digit() { '#' } else { letter };
            whole.chars().map(digits).collect::<String>()
        };
        let set = set.split_once(';').unwrap().1.to_string();
        let location = asked.location().to_string();
        let page = (shown.status, text(&shown.body));
        seen.push((asked.status, location, set, page, text(&state.body)));
    }
    assert_eq!(seen[0], seen[2], "a user and nobody");
    assert_eq!(seen[1], seen[2], "an administrator and nobody");
}

/// Whoever answers reads where a request came from: the connection, whatever
/// the request says of itself.
#[tokio::test]
async fn a_request_is_shown_with_the_address_of_its_connection() {
    let lab = lab().await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let written = ("x-forwarded-for", "198.51.100.7");
    let headers = [FORM, SECURE_PAGE, ("user-agent", TV), written];
    let from = "203.0.113.9:4000";
    let path = "/login/device";
    call_from(&lab.server, from, "POST", path, &headers, "name=Bo").await;
    let shown = Home::of(&lab.server, &phone).await.look().await;
    let shown = shown["requests"][0]["meta"].as_str().unwrap().to_string();
    assert!(
        shown.contains("203.0.113.9") && !shown.contains("198.51.100.7"),
        "{shown}"
    );
}

#[tokio::test]
async fn every_administrator_is_told_who_was_let_in_and_can_undo_it() {
    let lab = lab().await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let home = Home::of(&lab.server, &phone).await;
    // An approval.
    let (waiting, code) = asks(&lab.server, "name=vic").await;
    let id = lab.lets_in(&home, &code, json!({})).await;
    let vic = collects(&lab.server, &waiting).await;
    // An invitation that was used.
    redeemed(&lab.server, &home, "Ana Lima").await;
    // The server's own command, for the other administrator.
    let (waiting, code) = asks(&lab.server, "server=on").await;
    let done = lab.by_the_command(&code, "leo").await;
    assert_eq!(done.status, StatusCode::NO_CONTENT, "{}", done.body);
    let leo = collects(&lab.server, &waiting).await;

    let told = lab.told("leo").await;
    assert_eq!(told.len(), 3, "{told:?}");
    assert_eq!(told, lab.told("phone").await, "the approver too");
    let (approval, said) = &told[2];
    assert_eq!(approval, &id, "what undoes it");
    assert!(said.contains("vic") && said.contains("phone"), "{said}");
    assert!(told[1].1.contains("Ana Lima"), "{told:?}");
    assert!(told[0].1.contains("by server"), "{told:?}");
    // The others read of a device of their own, which they too can undo, and
    // never of another's.
    let own = lab.told("vic").await;
    assert_eq!(own.len(), 1, "{own:?}");
    assert_eq!(&own[0].0, approval);
    let own = lab.told("ana").await;
    assert_eq!(own.len(), 1, "{own:?}");
    assert_eq!(own[0].0, told[1].0, "what her invitation let in");
    // The other administrator undoes what the notice names.
    let leo = Home::of(&lab.server, &leo).await;
    let path = format!("/api/v1/device/approvals/{approval}/undo");
    let undone = leo.ask("POST", &path, json!({})).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    assert!(!is_in(&lab.server, &vic).await);
}

/// Also of one given with a token over the API, as the command line does.
#[tokio::test]
async fn every_administrator_is_told_of_an_approval_with_a_token() {
    let lab = lab().await;
    for whom in [json!({ "role": "viewer" }), json!({ "person": "vic" })] {
        let code = ask_for_a_code(&lab.server, "laptop").await;
        let mut body = json!({ "code": code["user_code"] });
        let more = whom.as_object().unwrap().clone();
        body.as_object_mut().unwrap().extend(more);
        let path = "/api/v1/device/approve";
        let approved = device_post(&lab.server, path, OPERATOR, body).await;
        assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    }
    assert_eq!(lab.told("leo").await.len(), 2);
}

#[tokio::test]
async fn an_approval_is_undone_by_whoever_it_is_for_and_for_a_day() {
    let lab = lab().await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let home = Home::of(&lab.server, &phone).await;
    let own = redeemed(&lab.server, &home, "Ana Lima").await;
    let ana = Home::of(&lab.server, &own).await;
    let mut let_in = Vec::new();
    for _ in 0..2 {
        let (waiting, code) = asks(&lab.server, "name=Ana+Lima").await;
        let id = lab.lets_in(&home, &code, json!({})).await;
        let_in.push((id, collects(&lab.server, &waiting).await));
    }
    let undo = |id: &str| format!("/api/v1/device/approvals/{id}/undo");
    let (id, device) = &let_in[0];
    let undone = ana.ask("POST", &undo(id), json!({})).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    assert!(!is_in(&lab.server, device).await);
    // The other was let in a day ago.
    let (id, device) = &let_in[1];
    let session = device.split_once('=').unwrap().1.split('.').next().unwrap();
    let sessions = lab.store.as_ref();
    let mut record = sessions.session(session).await.unwrap().unwrap();
    record.created_at -= DAY;
    assert!(sessions.save(&record, Some(record.version)).await.unwrap());
    // What is kept of the approval itself tells its age.
    let key = format!("approvals/{id}");
    let state: &dyn paapeos_core::ports::StateStore = lab.store.as_ref();
    let kept = state.get(&key).await.unwrap().unwrap();
    let mut kept: Value = serde_json::from_slice(&kept).unwrap();
    kept["at"] = record.created_at.into();
    state
        .put(&key, serde_json::to_vec(&kept).unwrap())
        .await
        .unwrap();
    for home in [&home, &ana] {
        let late = home.ask("POST", &undo(id), json!({})).await;
        assert_eq!(late.status, StatusCode::NOT_FOUND, "{}", late.body);
    }
    assert!(is_in(&lab.server, device).await);
}

/// A device let in today ends no session older than itself, nor does it by
/// letting others in until their holder has no room left for one.
#[tokio::test]
async fn a_device_let_in_today_makes_no_room_at_the_cost_of_an_older_one() {
    let lab = lab().await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let (old, _) = sign_in(&lab.server, OPERATOR, TV, true).await;
    // The other one was last used an hour ago.
    let session = old.split_once('=').unwrap().1.split('.').next().unwrap();
    let mut record = lab.store.session(session).await.unwrap().unwrap();
    let mut another = record.clone();
    record.created_at -= 3600;
    record.last_used_at -= 3600;
    let saved = lab.store.save(&record, Some(record.version)).await;
    assert!(saved.unwrap());
    let home = Home::of(&lab.server, &phone).await;
    let (waiting, code) = asks(&lab.server, "name=Eva").await;
    lab.lets_in(&home, &code, json!({})).await;
    let today = collects(&lab.server, &waiting).await;
    let today = Home::of(&lab.server, &today).await;
    // Those three, and others until there is room for no more.
    for at in 3..paapeos_app::sessions::MAX_PER_HOLDER {
        another.id = format!("{at:032x}");
        assert!(lab.store.save(&another, None).await.unwrap());
    }
    let (waiting, code) = asks(&lab.server, "name=Eva").await;
    lab.lets_in(&today, &code, json!({ "role": "member" }))
        .await;
    // Let in or not: what matters is who stays.
    open(&lab.server, &waiting, "/login/device").await;
    let session = lab.store.session(session).await.unwrap();
    assert!(session.is_some(), "it is older than the device");
}

/// A device let in with less than its user's role stays with less: it does not
/// choose the password that opens all of it (ADR 86, 89).
#[tokio::test]
async fn a_device_let_in_with_less_does_not_choose_its_users_password() {
    let lab = lab().await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let home = Home::of(&lab.server, &phone).await;
    let (waiting, code) = asks(&lab.server, "name=Eva").await;
    lab.lets_in(&home, &code, json!({ "role": "member" })).await;
    let less = collects(&lab.server, &waiting).await;
    let me = whoami(&lab.server, ("cookie", &less)).await.json();
    assert_eq!(
        (&me["name"], &me["role"]),
        (&json!("phone"), &json!("member"))
    );
    lab.chooses(&less, GOOD).await;
    let entered = lab.types("Eva", GOOD).await;
    if let Some((session, _)) = entered.cookie(auth::SESSION_COOKIE) {
        panic!("{}", whoami(&lab.server, ("cookie", &session)).await.body);
    }
}

/// An approval that is undone leaves no way in behind it (ADR 86): of an
/// administrator who had a password, and of a member who had none.
#[tokio::test]
async fn a_password_chosen_on_a_device_that_is_undone_opens_nothing() {
    let mut left = Vec::new();
    for (name, own) in [("Eva", Some(GOOD)), ("Ana Lima", None)] {
        let lab = lab().await;
        let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
        if let Some(own) = own {
            let given = json!({ "user": "phone", "password": own });
            let given = lab.command("password", given).await;
            assert_eq!(given.status, StatusCode::NO_CONTENT, "{}", given.body);
        }
        let home = Home::of(&lab.server, &phone).await;
        let sent = format!("name={}", name.replace(' ', "+"));
        let (waiting, code) = asks(&lab.server, &sent).await;
        let id = lab.lets_in(&home, &code, json!({})).await;
        let today = collects(&lab.server, &waiting).await;
        // Let in a moment ago, it is not asked for the one they have.
        lab.chooses(&today, OTHER).await;
        let path = format!("/api/v1/device/approvals/{id}/undo");
        let undone = home.ask("POST", &path, json!({})).await;
        assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
        if lab.types(name, OTHER).await.status != StatusCode::UNAUTHORIZED {
            left.push(name);
        }
    }
    assert!(left.is_empty(), "still open with it: {left:?}");
}

/// Nor does changing it again, from the session that the password opened.
#[tokio::test]
async fn a_password_changed_again_goes_with_the_approval_that_began_it() {
    let lab = lab().await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let home = Home::of(&lab.server, &phone).await;
    let (first, undo) = lab.lets_ana_in(&home).await;
    lab.chooses(&first, OTHER).await;
    let second = lab.ana_with(OTHER).await.expect("ana is in");
    lab.changes(&second, OTHER, THIRD).await;
    let undone = home.ask("POST", &undo, json!({})).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    assert!(!is_in(&lab.server, &first).await && !is_in(&lab.server, &second).await);
    assert_eq!(lab.ana_with(THIRD).await, None);
}

/// In the same browser, signing in ends the session it had, which the approval
/// was of. The approval is undone all the same.
#[tokio::test]
async fn an_approval_is_undone_after_its_browser_signed_in_with_a_password() {
    let lab = lab().await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let home = Home::of(&lab.server, &phone).await;
    let (first, undo) = lab.lets_ana_in(&home).await;
    lab.chooses(&first, OTHER).await;
    let headers = [("cookie", first.as_str()), FORM, SECURE_PAGE];
    let sent = format!("name=ana&password={}", percent_encode(OTHER));
    let entered = call_from(&lab.server, LOCAL, "POST", "/login", &headers, &sent).await;
    let (now, _) = entered.cookie(auth::SESSION_COOKIE).expect("ana is in");
    let undone = home.ask("POST", &undo, json!({})).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    assert!(!is_in(&lab.server, &now).await);
    assert_eq!(lab.ana_with(OTHER).await, None);
}

/// Every session that a password of that device opened ends, also one from
/// before it was changed, and whatever such a session let in.
#[tokio::test]
async fn undoing_an_approval_ends_all_that_its_passwords_opened() {
    let lab = lab().await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let home = Home::of(&lab.server, &phone).await;
    let (first, undo) = lab.lets_ana_in(&home).await;
    lab.chooses(&first, OTHER).await;
    let second = lab.ana_with(OTHER).await.expect("ana is in");
    let hers = Home::of(&lab.server, &second).await;
    let (third, _) = lab.lets_ana_in(&hers).await;
    // Sessions tell their age in seconds: what follows is later by one.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    lab.changes(&first, OTHER, THIRD).await;
    let undone = home.ask("POST", &undo, json!({})).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    let mut stayed = Vec::new();
    for (which, cookie) in [("signed in with it", &second), ("let in by that", &third)] {
        if is_in(&lab.server, cookie).await {
            stayed.push(which);
        }
    }
    assert!(stayed.is_empty(), "{stayed:?}");
}

/// Notes of which one reading or writing of a password waits, once, until it
/// is let go.
struct Held {
    inner: Arc<MemoryStore>,
    /// What waits next.
    next: std::sync::Mutex<Option<&'static str>>,
    reached: tokio::sync::Notify,
    go: tokio::sync::Notify,
}

impl Held {
    async fn wait(&self, what: &str, key: &str) {
        let waits = key.starts_with("password/")
            && self
                .next
                .lock()
                .unwrap()
                .take_if(|next| *next == what)
                .is_some();
        if waits {
            self.reached.notify_one();
            self.go.notified().await;
        }
    }
}

#[paapeos_core::async_trait]
impl StateStore for Held {
    async fn get(&self, key: &str) -> ProviderResult<Option<Vec<u8>>> {
        let read = self.inner.get(key).await;
        self.wait("get", key).await;
        read
    }
    async fn put(&self, key: &str, value: Vec<u8>) -> ProviderResult<()> {
        self.wait("put", key).await;
        self.inner.put(key, value).await
    }
    async fn delete(&self, key: &str) -> ProviderResult<()> {
        self.inner.delete(key).await
    }
    async fn keys(&self, prefix: &str) -> ProviderResult<Vec<String>> {
        self.inner.keys(prefix).await
    }
}

/// A request that was on its way when the approval was undone changes
/// nothing: neither a password being kept nor one being looked at.
#[tokio::test]
async fn a_request_on_its_way_does_not_outlive_the_undoing() {
    let mut left = Vec::new();
    for what in ["put", "get"] {
        let store = Arc::new(MemoryStore::default());
        let held = Arc::new(Held {
            inner: store.clone(),
            next: std::sync::Mutex::default(),
            reached: tokio::sync::Notify::new(),
            go: tokio::sync::Notify::new(),
        });
        let lab = lab_over(&store, held.clone(), store.clone()).await;
        let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
        let home = Home::of(&lab.server, &phone).await;
        let (first, undo) = lab.lets_ana_in(&home).await;
        if what == "get" {
            lab.chooses(&first, OTHER).await;
        }
        *held.next.lock().unwrap() = Some(what);
        let on_its_way = async {
            if what == "put" {
                lab.chooses(&first, OTHER).await;
                None
            } else {
                lab.ana_with(OTHER).await
            }
        };
        let undoing = async {
            held.reached.notified().await;
            let undone = home.ask("POST", &undo, json!({})).await;
            held.go.notify_one();
            undone
        };
        let (session, undone) = tokio::join!(on_its_way, undoing);
        assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
        let in_still = match session {
            Some(session) => is_in(&lab.server, &session).await,
            None => false,
        };
        if in_still || lab.ana_with(OTHER).await.is_some() {
            left.push(what);
        }
    }
    assert!(left.is_empty(), "still in: {left:?}");
}

/// What an undone device gave a program goes with it, and what was given on one
/// that it let in: a credential is no device, and is not listed as one.
#[tokio::test]
async fn a_credential_issued_on_a_device_that_is_undone_ends_with_it() {
    let lab = lab().await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let home = Home::of(&lab.server, &phone).await;
    let (first, undo) = lab.lets_ana_in(&home).await;
    let first = Home::of(&lab.server, &first).await;
    let (second, _) = lab.lets_ana_in(&first).await;
    let second = Home::of(&lab.server, &second).await;
    let mut issued = Vec::new();
    for (by, name) in [(&first, "helper"), (&second, "other"), (&home, "kept")] {
        let helper = json!({ "name": name, "kind": "agent", "role": "member" });
        let made = by.ask("POST", "/api/v1/credentials", helper).await;
        assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
        let token = made.json()["token"].as_str().unwrap().to_string();
        issued.push((name, format!("Bearer {token}")));
    }
    let undone = home.ask("POST", &undo, json!({})).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    let mut left = Vec::new();
    for (name, bearer) in &issued {
        let me = whoami(&lab.server, ("authorization", bearer)).await;
        if me.status == StatusCode::OK {
            left.push(*name);
        }
    }
    assert_eq!(left, ["kept"], "of the device that stays");
}

/// The second device chose the password, under an approval of its own, and
/// signed in again with it: it goes with the approval of the first all the same.
#[tokio::test]
async fn what_the_second_device_did_goes_with_the_approval_of_the_first() {
    let lab = lab().await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let home = Home::of(&lab.server, &phone).await;
    let (first, undo) = lab.lets_ana_in(&home).await;
    let first = Home::of(&lab.server, &first).await;
    let (second, _) = lab.lets_ana_in(&first).await;
    lab.chooses(&second, OTHER).await;
    let headers = [("cookie", second.as_str()), FORM, SECURE_PAGE];
    let sent = format!("name=ana&password={}", percent_encode(OTHER));
    let entered = call_from(&lab.server, LOCAL, "POST", "/login", &headers, &sent).await;
    let (now, _) = entered.cookie(auth::SESSION_COOKIE).expect("ana is in");
    let undone = home.ask("POST", &undo, json!({})).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    assert!(!is_in(&lab.server, &now).await);
    assert_eq!(lab.ana_with(OTHER).await, None);
}

/// Whoever an administrator's undone device let in goes too, also when that one
/// has signed out: here a member, who used its invitation and chose a password.
#[tokio::test]
async fn whom_an_undone_administrators_device_let_in_goes_with_it() {
    let lab = lab().await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let home = Home::of(&lab.server, &phone).await;
    let (waiting, code) = asks(&lab.server, "name=Eva").await;
    let id = lab.lets_in(&home, &code, json!({})).await;
    let today = collects(&lab.server, &waiting).await;
    let member = redeemed(
        &lab.server,
        &Home::of(&lab.server, &today).await,
        "Ana Lima",
    )
    .await;
    lab.chooses(&member, OTHER).await;
    let second = lab.ana_with(OTHER).await.expect("ana is in");
    signs_out(&lab.server, &today).await;
    let undo = format!("/api/v1/device/approvals/{id}/undo");
    let undone = home.ask("POST", &undo, json!({})).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    let mut left = Vec::new();
    for (which, cookie) in [("their device", &member), ("signed in since", &second)] {
        if is_in(&lab.server, cookie).await {
            left.push(which);
        }
    }
    if lab.ana_with(OTHER).await.is_some() {
        left.push("their password");
    }
    assert!(left.is_empty(), "{left:?}");
}

/// Nor does what it gave and nobody used yet let anybody in: an invitation
/// that waits, and an approval whose device did not come for it.
#[tokio::test]
async fn what_an_undone_device_gave_and_nobody_used_lets_nobody_in() {
    let lab = lab().await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let home = Home::of(&lab.server, &phone).await;
    let (waiting, code) = asks(&lab.server, "name=Eva").await;
    let id = lab.lets_in(&home, &code, json!({})).await;
    let today = collects(&lab.server, &waiting).await;
    let today = Home::of(&lab.server, &today).await;
    let gone = lab.invites_ana(&today).await;
    let kept = lab.invites_ana(&home).await;
    let (coming, code) = asks(&lab.server, "name=Ana+Lima").await;
    lab.lets_in(&today, &code, json!({})).await;
    let undo = format!("/api/v1/device/approvals/{id}/undo");
    let undone = home.ask("POST", &undo, json!({})).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    let mut left = Vec::new();
    if lab.uses(&gone).await.is_some() {
        left.push("an invitation");
    }
    if lab.comes(&coming).await.is_some() {
        left.push("an approval");
    }
    assert!(left.is_empty(), "{left:?}");
    assert!(lab.uses(&kept).await.is_some(), "of whoever undid it");
}

/// Sessions of which one step stops, once, until it is let go: a look at one
/// of them, by its number, or the opening of the next one. While it `fails`,
/// none can be ended.
#[derive(Default)]
struct Stops {
    inner: Arc<MemoryStore>,
    fails: AtomicBool,
    of: std::sync::Mutex<String>,
    looks: AtomicUsize,
    at_look: AtomicUsize,
    at_opening: AtomicBool,
    reached: tokio::sync::Notify,
    go: tokio::sync::Notify,
}

impl Stops {
    async fn stop(&self) {
        self.reached.notify_one();
        self.go.notified().await;
    }

    /// Does `this` once a step has stopped, and lets that one go when it is
    /// done, or when it turns out to wait for the step.
    async fn meanwhile<T>(&self, this: impl std::future::Future<Output = T>) -> T {
        let reached = tokio::time::timeout(Duration::from_secs(5), self.reached.notified());
        assert!(reached.await.is_ok(), "nothing stopped");
        tokio::pin!(this);
        let done = tokio::time::timeout(Duration::from_millis(300), &mut this).await;
        self.go.notify_one();
        match done {
            Ok(done) => done,
            Err(_) => this.await,
        }
    }
}

#[paapeos_core::async_trait]
impl SessionStore for Stops {
    async fn session(&self, id: &str) -> ProviderResult<Option<SessionRecord>> {
        let read = self.inner.session(id).await;
        let its = *self.of.lock().unwrap() == id;
        if its
            && self.looks.fetch_add(1, Ordering::SeqCst) + 1 == self.at_look.load(Ordering::SeqCst)
        {
            self.stop().await;
        }
        read
    }
    async fn sessions(&self) -> ProviderResult<Vec<SessionRecord>> {
        self.inner.sessions().await
    }
    async fn save(&self, record: &SessionRecord, expected: Option<u64>) -> ProviderResult<bool> {
        if expected.is_none() && self.at_opening.swap(false, Ordering::SeqCst) {
            self.stop().await;
        }
        self.inner.save(record, expected).await
    }
    async fn remove(&self, id: &str) -> ProviderResult<bool> {
        if self.fails.load(Ordering::SeqCst) {
            return Err(ProviderError::Unreachable("disk gone".into()));
        }
        self.inner.remove(id).await
    }
    async fn prune(&self, now: u64) -> ProviderResult<usize> {
        SessionStore::prune(self.inner.as_ref(), now).await
    }
}

/// Nobody is let in by a request that was on its way when the approval was
/// undone: the undone device answering or inviting, stopped after the last
/// look at its session, or whoever it let in, stopped before theirs is kept.
#[tokio::test]
async fn nobody_is_let_in_while_an_approval_is_undone() {
    let mut left = Vec::new();
    for what in ["an answer", "an invitation", "a collection", "a redemption"] {
        let stops = Arc::new(Stops::default());
        let lab = lab_over(&stops.inner, stops.inner.clone(), stops.clone()).await;
        let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
        let home = Home::of(&lab.server, &phone).await;
        let (waiting, code) = asks(&lab.server, "name=Eva").await;
        let id = lab.lets_in(&home, &code, json!({})).await;
        let undo = format!("/api/v1/device/approvals/{id}/undo");
        let today = collects(&lab.server, &waiting).await;
        *stops.of.lock().unwrap() = session_id(&lab.server, &today).await;
        let today = Home::of(&lab.server, &today).await;

        // Once whole, to know how many looks such a request takes.
        let newest = || async {
            let now = today.look().await;
            now["requests"][0]["id"].as_str().unwrap().to_string()
        };
        let looks = |stops: &Stops| stops.looks.swap(0, Ordering::SeqCst);
        if what == "an answer" {
            let (_, code) = asks(&lab.server, "name=Ana+Lima").await;
            let request = newest().await;
            looks(&stops);
            today.answer(&request, json!({ "answer": code })).await;
        } else {
            looks(&stops);
            lab.invites_ana(&today).await;
        }
        let last = looks(&stops);
        let (coming, code) = asks(&lab.server, "name=Ana+Lima").await;
        let request = newest().await;
        let ticket = lab.invites_ana(&today).await;
        if what == "a collection" {
            today.answer(&request, json!({ "answer": code })).await;
        }
        looks(&stops);
        if ["an answer", "an invitation"].contains(&what) {
            stops.at_look.store(last, Ordering::SeqCst);
        } else {
            stops.at_opening.store(true, Ordering::SeqCst);
        }

        let on_its_way = async {
            match what {
                "an answer" => {
                    today.answer(&request, json!({ "answer": code })).await;
                    None
                }
                "an invitation" => {
                    let invite = json!({ "name": "Ana Lima", "role": "member" });
                    let path = "/api/v1/device/invitations";
                    let made = today.ask("POST", path, invite).await.json();
                    let url = made["url"].as_str().unwrap_or_default().to_string();
                    url.split('#')
                        .nth(1)
                        .map(|ticket| format!("ticket={ticket}"))
                }
                "a collection" => lab.comes(&coming).await,
                _ => lab.uses(&ticket).await,
            }
        };
        let undoing = stops.meanwhile(home.ask("POST", &undo, json!({})));
        let (got, undone) = tokio::join!(on_its_way, undoing);
        assert_eq!(undone.status, StatusCode::OK, "{what}: {}", undone.body);
        let session = match what {
            "an answer" => lab.comes(&coming).await,
            "an invitation" => match got {
                Some(invitation) => lab.uses(&invitation).await,
                None => None,
            },
            _ => got,
        };
        if let Some(session) = session {
            if is_in(&lab.server, &session).await {
                left.push(what);
            }
        }
    }
    assert!(left.is_empty(), "still let in: {left:?}");
}

/// A store that fails is no undoing: it is told, and the approval is still
/// there to be undone.
#[tokio::test]
async fn an_undoing_that_failed_is_told_and_can_be_done_again() {
    let stops = Arc::new(Stops::default());
    let lab = lab_over(&stops.inner, stops.inner.clone(), stops.clone()).await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let home = Home::of(&lab.server, &phone).await;
    let (first, undo) = lab.lets_ana_in(&home).await;
    lab.chooses(&first, OTHER).await;
    let second = lab.ana_with(OTHER).await.expect("ana is in");
    stops.fails.store(true, Ordering::SeqCst);
    let failed = home.ask("POST", &undo, json!({})).await;
    assert!(failed.status.is_server_error(), "{}", failed.body);
    assert!(is_in(&lab.server, &first).await, "as it was told");
    stops.fails.store(false, Ordering::SeqCst);
    let undone = home.ask("POST", &undo, json!({})).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    for cookie in [&first, &second] {
        assert!(!is_in(&lab.server, cookie).await);
    }
    assert_eq!(lab.ana_with(OTHER).await, None);
}

/// A browser that signed out is kept, and comes back with one button: not once
/// the approval that its password came of was undone.
#[tokio::test]
async fn a_signed_out_browser_does_not_come_back_from_an_undone_approval() {
    let lab = lab().await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let home = Home::of(&lab.server, &phone).await;
    let (first, undo) = lab.lets_ana_in(&home).await;
    lab.chooses(&first, OTHER).await;
    let headers = [FORM, SECURE_PAGE, ("user-agent", PHONE)];
    let sent = format!("name=ana&password={}&remember=on", percent_encode(OTHER));
    let entered = call_from(&lab.server, LOCAL, "POST", "/login", &headers, &sent).await;
    let (second, _) = entered.cookie(auth::SESSION_COOKIE).expect("ana is in");
    let out = signs_out(&lab.server, &second).await;
    let (kept, _) = out.cookie(auth::SESSION_COOKIE).expect("kept");
    let page = open(&lab.server, &kept, "/login").await;
    let back = "/login/known";
    let sent = drawn(&page.body, back, "", "");
    let undone = home.ask("POST", &undo, json!({})).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    let headers = [("cookie", kept.as_str()), FORM];
    let back = call(&lab.server, "POST", back, &headers, &sent).await;
    if let Some((again, _)) = back.cookie(auth::SESSION_COOKIE) {
        assert!(!is_in(&lab.server, &again).await);
    }
}

/// What it did not bring stays: a device from before with the password chosen
/// on it and what it issued and let in, and one that somebody else let in since.
#[tokio::test]
async fn undoing_an_approval_leaves_what_it_did_not_bring() {
    let lab = lab().await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let home = Home::of(&lab.server, &phone).await;
    let (old, _) = lab.lets_ana_in(&home).await;
    lab.chooses(&old, OTHER).await;
    let old_home = Home::of(&lab.server, &old).await;
    // Sessions tell their age in seconds: what follows is later by one.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let (_, undo) = lab.lets_ana_in(&home).await;
    let helper = json!({ "name": "helper", "kind": "agent", "role": "member" });
    let issued = old_home.ask("POST", "/api/v1/credentials", helper).await;
    let bearer = format!("Bearer {}", issued.json()["token"].as_str().unwrap());
    let (by_old, _) = lab.lets_ana_in(&old_home).await;
    let (by_phone, _) = lab.lets_ana_in(&home).await;
    let undone = home.ask("POST", &undo, json!({})).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    for (which, cookie) in [
        ("the device from before", &old),
        ("one it let in", &by_old),
        ("one somebody else let in", &by_phone),
        ("whoever undid it", &phone),
    ] {
        assert!(is_in(&lab.server, cookie).await, "{which}");
    }
    let me = whoami(&lab.server, ("authorization", &bearer)).await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.body);
    assert!(lab.ana_with(OTHER).await.is_some(), "her password");
}

/// Nor does anything go that came since by another word: a sign-in with the
/// password she had, and whatever was done on a device that somebody else let
/// in after the one that is undone.
#[tokio::test]
async fn undoing_an_approval_leaves_what_came_since_by_another_word() {
    let lab = lab().await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let home = Home::of(&lab.server, &phone).await;
    let given = json!({ "user": "ana", "password": GOOD });
    let given = lab.command("password", given).await;
    assert_eq!(given.status, StatusCode::NO_CONTENT, "{}", given.body);
    let (undone, undo) = lab.lets_ana_in(&home).await;
    let own = lab.ana_with(GOOD).await.expect("ana is in");
    let (later, _) = lab.lets_ana_in(&home).await;
    let on_it = Home::of(&lab.server, &later).await;
    let (by_later, _) = lab.lets_ana_in(&on_it).await;
    let helper = json!({ "name": "helper", "kind": "agent", "role": "member" });
    let issued = on_it.ask("POST", "/api/v1/credentials", helper).await;
    let bearer = format!("Bearer {}", issued.json()["token"].as_str().unwrap());
    lab.changes(&later, GOOD, OTHER).await;
    let answer = home.ask("POST", &undo, json!({})).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    assert!(!is_in(&lab.server, &undone).await);
    for (which, cookie) in [
        ("signed in with her own", &own),
        ("let in later by somebody else", &later),
        ("let in by that one", &by_later),
    ] {
        assert!(is_in(&lab.server, cookie).await, "{which}");
    }
    let me = whoami(&lab.server, ("authorization", &bearer)).await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.body);
    assert!(lab.ana_with(OTHER).await.is_some(), "chosen on that one");
}

/// Nor does a password shorten the first day of the device that chose it.
#[tokio::test]
async fn a_password_does_not_end_the_first_day_of_a_device() {
    let lab = lab().await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let home = Home::of(&lab.server, &phone).await;
    let (waiting, code) = asks(&lab.server, "name=Eva").await;
    lab.lets_in(&home, &code, json!({})).await;
    let today = collects(&lab.server, &waiting).await;
    let refused = Home::of(&lab.server, &today).await;
    let offer = "/api/v1/device/offer";
    let refused = refused.ask("POST", offer, json!({})).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    lab.chooses(&today, GOOD).await;
    let entered = lab.types("Eva", GOOD).await;
    if let Some((session, _)) = entered.cookie(auth::SESSION_COOKIE) {
        let again = Home::of(&lab.server, &session).await;
        let again = again.ask("POST", offer, json!({})).await;
        assert_eq!(again.status, StatusCode::FORBIDDEN, "{}", again.body);
    }
}

/// Of a member's neither: with the password that it chose it signs in again,
/// and still ends no device older than itself.
#[tokio::test]
async fn a_password_does_not_let_a_new_device_end_an_older_one() {
    let lab = lab().await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let home = Home::of(&lab.server, &phone).await;
    let (old, _) = lab.lets_ana_in(&home).await;
    let session = session_id(&lab.server, &old).await;
    // Sessions tell their age in seconds: what follows is later by one.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let (today, _) = lab.lets_ana_in(&home).await;
    lab.chooses(&today, OTHER).await;
    let again = lab.ana_with(OTHER).await.expect("ana is in");
    let path = format!("/api/v1/sessions/{session}");
    for cookie in [&today, &again] {
        let on_it = Home::of(&lab.server, cookie).await;
        let refused = on_it.ask("DELETE", &path, Value::Null).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    }
    assert!(is_in(&lab.server, &old).await);
}

/// Signs `cookie` out from its own page, kept as a remembered browser is.
async fn signs_out(server: &Router, cookie: &str) -> Answer {
    let page = open(server, cookie, "/sessions").await;
    let sent = format!("csrf={}", csrf_in(&page.body));
    let headers = [("cookie", cookie), FORM];
    let out = call(server, "POST", "/logout", &headers, &sent).await;
    assert_eq!(out.location(), "/login", "{}", out.body);
    out
}

/// An approver that only signed out is still known, and may still be found
/// copied or be revoked: what it approved ends with it then, whenever the
/// device came for it.
#[tokio::test]
async fn what_a_signed_out_session_approved_ends_when_it_is_revoked() {
    for collected_first in [true, false] {
        let lab = lab().await;
        let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
        let session = session_id(&lab.server, &phone).await;
        let home = Home::of(&lab.server, &phone).await;
        let (waiting, code) = asks(&lab.server, "name=Eva").await;
        lab.lets_in(&home, &code, json!({})).await;
        let device = if collected_first {
            let device = collects(&lab.server, &waiting).await;
            signs_out(&lab.server, &phone).await;
            device
        } else {
            signs_out(&lab.server, &phone).await;
            collects(&lab.server, &waiting).await
        };
        assert!(
            is_in(&lab.server, &device).await,
            "signing out ends nothing"
        );
        let bearer = format!("Bearer {OPERATOR}");
        let path = format!("/api/v1/sessions/{session}");
        let headers = [("authorization", bearer.as_str())];
        let revoked = call(&lab.server, "DELETE", &path, &headers, "").await;
        assert_eq!(revoked.status, StatusCode::OK, "{}", revoked.body);
        assert!(
            !is_in(&lab.server, &device).await,
            "collected before the sign-out: {collected_first}"
        );
    }
}

/// Whoever comes in at the very moment the approver is revoked ends with it.
#[tokio::test]
async fn a_device_collected_while_its_approver_is_revoked_is_not_let_in() {
    let stops = Arc::new(Stops::default());
    let lab = lab_over(&stops.inner, stops.inner.clone(), stops.clone()).await;
    let (phone, _) = sign_in(&lab.server, OPERATOR, PHONE, true).await;
    let session = session_id(&lab.server, &phone).await;
    let home = Home::of(&lab.server, &phone).await;
    let (waiting, code) = asks(&lab.server, "name=Eva").await;
    lab.lets_in(&home, &code, json!({})).await;
    stops.at_opening.store(true, Ordering::SeqCst);
    let path = format!("/api/v1/sessions/{session}");
    let bearer = format!("Bearer {OPERATOR}");
    let headers = [("authorization", bearer.as_str())];
    let revoking = stops.meanwhile(call(&lab.server, "DELETE", &path, &headers, ""));
    let (device, revoked) = tokio::join!(lab.comes(&waiting), revoking);
    assert_eq!(revoked.status, StatusCode::OK, "{}", revoked.body);
    if let Some(device) = device {
        assert!(!is_in(&lab.server, &device).await);
    }
}
