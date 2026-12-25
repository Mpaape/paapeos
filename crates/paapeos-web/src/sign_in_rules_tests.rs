//! What stands around an approval (ADR 86), rule by rule: who is told of it,
//! how long it can be undone, what a device let in today may give out, and whom
//! the server's own command answers.

use super::*;
use paapeos_core::events::EventKind;
use paapeos_core::ports::{NotificationStore, ProviderError, StateStore};

const KEY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const OWN: &str = "192.0.2.10";
const NEAR: &str = "127.0.0.1:5000";
/// Two administrators, a viewer and a member.
const MORE: &str = "[people.phone]\nrole = \"operator\"\ndisplay = \"Eva\"\n\n[people.leo]\nrole = \"operator\"\n\n[people.vic]\nrole = \"viewer\"\n\n[people.ana]\nrole = \"member\"\ndisplay = \"Ana Lima\"\n";

struct Lab {
    server: Router,
    store: Arc<MemoryStore>,
}

/// A server that issues credentials, tells its administrators and answers its
/// own command, listening on [`OWN`] alone.
async fn lab() -> Lab {
    let store = Arc::new(MemoryStore::default());
    let whole = |auth: Auth| {
        let auth = auth.with_credentials(store.clone(), store.clone());
        auth.with_command(auth::ServerCommand {
            key: Some(KEY.to_string()),
            own_address: Some(OWN.parse().unwrap()),
            lines: Vec::new(),
        })
    };
    let raw = both_tokens();
    let server = server_that(&store, &raw, whole, MORE, Providers::default(), true).await;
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

    /// The server's own command lets in, as `who`, the browser that shows
    /// `code`.
    async fn by_the_command(&self, code: &str, who: &str) -> Answer {
        let key = format!("Local {KEY}");
        let headers = [("authorization", key.as_str())];
        let code = json!({ "code": code }).to_string();
        let path = "/local/v1/answer";
        let answered = call_from(&self.server, NEAR, "POST", path, &headers, &code).await;
        assert_eq!(answered.status, StatusCode::OK, "{}", answered.body);
        let body = json!({ "id": answered.json()["id"], "user": who }).to_string();
        let path = "/local/v1/approve";
        call_from(&self.server, NEAR, "POST", path, &headers, &body).await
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
    // The server's own command.
    let (waiting, code) = asks(&lab.server, "server=on").await;
    let done = lab.by_the_command(&code, "ana").await;
    assert_eq!(done.status, StatusCode::NO_CONTENT, "{}", done.body);
    collects(&lab.server, &waiting).await;

    let leo = lab.told("leo").await;
    assert_eq!(leo.len(), 3, "{leo:?}");
    assert_eq!(leo, lab.told("phone").await, "the approver too");
    let (approval, said) = &leo[2];
    assert_eq!(approval, &id, "what undoes it");
    assert!(said.contains("vic") && said.contains("phone"), "{said}");
    assert!(leo[1].1.contains("Ana Lima"), "{leo:?}");
    assert!(leo[0].1.contains("by server"), "{leo:?}");
    // The others read of a device of their own, never this.
    for other in ["vic", "ana"] {
        let told = lab.told(other).await;
        assert!(
            told.iter().all(|(id, _)| id.is_empty()),
            "{other}: {told:?}"
        );
    }
    // Any administrator undoes what the notice names.
    let bearer = format!("Bearer {OPERATOR}");
    let path = format!("/api/v1/device/approvals/{approval}/undo");
    let headers = [
        ("authorization", bearer.as_str()),
        ("content-type", "application/json"),
    ];
    let undone = call(&lab.server, "POST", &path, &headers, "{}").await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    assert!(!is_in(&lab.server, &vic).await);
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
    for home in [&home, &ana] {
        let late = home.ask("POST", &undo(id), json!({})).await;
        assert_eq!(late.status, StatusCode::NOT_FOUND, "{}", late.body);
    }
    assert!(is_in(&lab.server, device).await);
}
