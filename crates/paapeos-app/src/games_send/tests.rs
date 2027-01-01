use super::*;
use crate::actions::{catalog, Called};
use crate::people::{Directory, WaysIn};
use crate::Providers;
use async_trait::async_trait;
use paapeos_core::api::actions::{CallRequest, Operation};
use paapeos_core::credentials::{ActorKind, CredentialRecord};
use paapeos_core::games::{Game, GameLibrary, Library};
use paapeos_core::gaming::{ComputerApp, ComputerState, GamingComputer};
use paapeos_core::model::{AuditEvent, Principal};
use paapeos_core::ports::{ProviderResult, Sourced};
use paapeos_core::session::{SecretDigest, SessionKind, SessionSecrets};
use paapeos_store::MemoryStore;
use serde_json::json;

struct Tower;

#[async_trait]
impl GamingComputer for Tower {
    fn name(&self) -> String {
        "Tower".into()
    }
    fn address(&self) -> String {
        "192.0.2.40:47989".into()
    }
    fn apps(&self) -> Vec<ComputerApp> {
        let app = |name: &str, game: Option<&str>| ComputerApp {
            name: name.into(),
            game: game.map(str::to_string),
        };
        vec![app("Desktop", None), app("Steam", Some("Steam"))]
    }
    fn program(&self) -> String {
        "Client".into()
    }
    fn can_wake(&self) -> bool {
        true
    }
    fn wake_wait(&self) -> Duration {
        Duration::from_secs(180)
    }
    async fn state(&self) -> ProviderResult<ComputerState> {
        Ok(ComputerState::off())
    }
    async fn wake(&self) -> ProviderResult<()> {
        Ok(())
    }
}

struct Shelf;

#[async_trait]
impl GameLibrary for Shelf {
    fn name(&self) -> String {
        "Shelf".into()
    }
    async fn library(&self) -> ProviderResult<Library> {
        Ok(Library::default())
    }
    async fn game(&self, id: u64) -> ProviderResult<Game> {
        if id != 7 {
            return Err(ProviderError::NotFound("no such game".into()));
        }
        Ok(serde_json::from_value(json!({
            "id": 7, "name": "Glass Castle", "platform": "Game Boy", "bytes": 1, "added": null,
            "url": "https://games.example.org/rom/7"
        }))
        .unwrap())
    }
}

/// The televisions of the house, by session, name and who signed in there.
struct House(Mutex<Vec<SessionRecord>>);

#[async_trait]
impl Directory for House {
    fn ways_in(&self) -> WaysIn {
        WaysIn::default()
    }
    fn principals(&self) -> Vec<Principal> {
        Vec::new()
    }
    async fn sessions(&self, _viewer: &Principal) -> Result<Vec<SessionRecord>, String> {
        Ok(self.0.lock().unwrap().clone())
    }
    async fn end_session(&self, _by: &Principal, _id: &str) -> Result<Option<AuditEvent>, String> {
        Ok(None)
    }
    async fn televisions(&self) -> Result<Vec<SessionRecord>, String> {
        let all = self.0.lock().unwrap();
        Ok(all.iter().filter(|one| one.television).cloned().collect())
    }
    async fn mark_television(&self, id: &str) -> Result<(), String> {
        for one in self.0.lock().unwrap().iter_mut() {
            one.television |= one.id == id;
        }
        Ok(())
    }
    fn shown_name(&self, name: &str) -> String {
        if name == "ana" { "Ana" } else { name }.to_string()
    }
    async fn credentials(&self, _by: &Principal) -> Result<Vec<CredentialRecord>, String> {
        Ok(Vec::new())
    }
    async fn revoke_credential(
        &self,
        _by: &Principal,
        _id: &str,
    ) -> Result<Option<AuditEvent>, String> {
        Ok(None)
    }
    async fn unlink_account(
        &self,
        _by: &Principal,
        _name: &str,
        _address: &str,
    ) -> Result<Option<AuditEvent>, String> {
        Ok(None)
    }
}

fn television(id: &str, name: &str, who: &str) -> SessionRecord {
    SessionRecord {
        id: id.into(),
        principal: Principal {
            name: format!("{who}/{name}"),
            role: Role::Viewer,
        },
        origin: "token:0011".into(),
        origin_role: Role::Operator,
        kind: SessionKind::Device,
        device: name.into(),
        approved_from: None,
        approved_by: None,
        reads: Vec::new(),
        owner_generation: None,
        television: false,
        remember: true,
        created_at: 0,
        last_used_at: 0,
        expires_at: u64::MAX,
        locked_at: None,
        reopened_at: None,
        approval: None,
        password_of: None,
        unproven: false,
        undone: false,
        never_approves: false,
        secrets: SessionSecrets::new(SecretDigest([1; 32]), 0),
        version: 0,
    }
}

fn person(name: &str, role: Role) -> Asker {
    Asker::person(Principal {
        name: name.into(),
        role,
    })
}

/// Who the television of `ana` in the living room is to the server.
fn living() -> Asker {
    let principal = Principal {
        name: "ana/Living room".into(),
        role: Role::Viewer,
    };
    Asker::program(principal, ActorKind::Client, None)
}

/// A house whose two televisions, both of `ana`, have asked once.
async fn house(rules: &str) -> (Arc<Service>, Arc<MemoryStore>) {
    let store = Arc::new(MemoryStore::default());
    let providers = Providers {
        gaming: vec![Sourced::new("tower", Arc::new(Tower))],
        games: vec![Sourced::new("shelf", Arc::new(Shelf))],
        ..Providers::default()
    };
    let people = House(Mutex::new(vec![
        television("tv-1", "Living room", "ana"),
        television("tv-2", "Bedroom", "ana"),
    ]));
    let service = Service::new(providers, Vec::new(), Duration::from_secs(2))
        .with_audit(store.clone())
        .with_people(Arc::new(people))
        .with_access(toml::from_str(rules).unwrap());
    let service = Arc::new(service);
    for session in ["tv-1", "tv-2"] {
        assert_eq!(waits(&service, session).await, None);
    }
    (service, store)
}

/// What waits on the television whose session it is.
async fn waits(service: &Service, session: &str) -> Option<SentGame> {
    let view = service.sent_to(&living(), session).await.unwrap();
    view.expect("the games are shown there").sent
}

async fn send(
    service: &Service,
    asker: &Asker,
    arguments: serde_json::Value,
) -> Result<Operation, (ErrorKind, String)> {
    let request = CallRequest {
        arguments: arguments.as_object().cloned().unwrap(),
        ..CallRequest::default()
    };
    match service
        .call(asker, catalog::GAMES_SEND, request, None, "en")
        .await
    {
        Ok(Called::Ran(answer)) => Ok(answer.operation),
        Ok(other) => panic!("{other:?}"),
        Err(error) => Err((error.body.kind, error.body.message)),
    }
}

fn steam(television: &str) -> serde_json::Value {
    json!({ "source": "tower", "app": 1, "television": television })
}

fn now(service: &Service, asker: &Asker, operation: &Operation) -> (OperationState, String) {
    let who = asker.principal().unwrap();
    let one = service.operation(who, &operation.id.0).unwrap();
    (one.state, one.detail.unwrap_or_default())
}

#[tokio::test(start_paused = true)]
async fn a_yes_on_the_television_is_read_by_who_sent_it() {
    let (service, store) = house("").await;
    let ana = person("ana", Role::Member);
    // A member needs the section opened to them; an operator does not.
    assert!(service
        .televisions_for(&ana, None)
        .await
        .televisions
        .is_empty());
    let ana = person("ana", Role::Viewer);
    let seen = service.televisions_for(&ana, None).await.televisions;
    let names: Vec<&str> = seen.iter().map(|one| one.name.as_str()).collect();
    assert_eq!(names, ["Living room", "Bedroom"]);
    // A television is offered no television.
    let there = service.televisions_for(&living(), Some("tv-1")).await;
    assert!(there.televisions.is_empty());

    let sent = send(&service, &ana, steam("tv-1")).await.unwrap();
    assert_eq!(sent.state, OperationState::Running);
    assert!(now(&service, &ana, &sent)
        .1
        .starts_with("Waiting for an answer on Living room"));
    // One device alone is asked, and told a name.
    assert_eq!(waits(&service, "tv-2").await, None);
    let asked = waits(&service, "tv-1").await.unwrap();
    assert_eq!(asked.from, "Ana");
    assert_eq!(
        asked.what,
        SentWhat::Computer {
            id: "tower".into(),
            name: "Tower".into(),
            app: Some("Steam".into())
        }
    );
    // Another television answers nothing of it, nor does one that said
    // neither yes nor no say that it opened.
    let answered = |session: &'static str, answer| {
        let (service, id) = (service.clone(), asked.id.clone());
        async move { service.sent_answered(&living(), session, &id, answer).await }
    };
    assert!(!answered("tv-2", SentAnswer::Play).await);
    assert!(!answered("tv-1", SentAnswer::Opened).await);
    assert!(answered("tv-1", SentAnswer::Play).await);
    assert!(!answered("tv-1", SentAnswer::Play).await, "it was taken");
    assert_eq!(waits(&service, "tv-1").await, None);
    assert!(now(&service, &ana, &sent)
        .1
        .contains("Steam is being opened"));
    // A computer takes its time to wake.
    tokio::time::sleep(Duration::from_secs(200)).await;
    assert!(answered("tv-1", SentAnswer::Opened).await);
    let (state, said) = now(&service, &ana, &sent);
    assert_eq!(state, OperationState::Succeeded);
    assert_eq!(said, "Steam was opened on Living room.");
    let page = service.game_send_page(&ana, "tower", None, Some(1)).await;
    assert_eq!(page.unwrap().latest, Some((state, said)));

    let events = store.recent(10).await.unwrap();
    assert_eq!(events[0].action, SENT_AUDIT);
    assert_eq!(events[0].operation.as_deref(), Some(sent.id.0.as_str()));
    assert_eq!(events[0].target, "tower on Living room");
    assert!(events
        .iter()
        .all(|event| !format!("{event:?}").contains("Steam")));
}

#[tokio::test(start_paused = true)]
async fn not_now_nobody_and_a_newer_one_each_end_with_their_own_sentence() {
    let (service, _store) = house("").await;
    let ana = person("ana", Role::Viewer);
    let tv = living();
    let title = json!({ "source": "shelf", "game": 7, "television": "tv-1" });

    let first = send(&service, &ana, steam("tv-1")).await.unwrap();
    let second = send(&service, &ana, title).await.unwrap();
    let (state, said) = now(&service, &ana, &first);
    assert_eq!(state, OperationState::Failed);
    assert!(
        said.starts_with("Another game was sent to Living room"),
        "{said}"
    );
    let asked = waits(&service, "tv-1").await.unwrap();
    assert_eq!(asked.id, second.id.0);
    assert_eq!(
        asked.what,
        SentWhat::Title {
            name: "Glass Castle".into(),
            address: Some("https://games.example.org/rom/7".into())
        }
    );
    // The first can no longer be answered.
    let old = service.sent_answered(&tv, "tv-1", &first.id.0, SentAnswer::NotNow);
    assert!(!old.await);
    let no = service.sent_answered(&tv, "tv-1", &asked.id, SentAnswer::NotNow);
    assert!(no.await);
    let (state, said) = now(&service, &ana, &second);
    assert_eq!(state, OperationState::Failed);
    assert_eq!(said, "Declined on Living room.");

    let third = send(&service, &ana, steam("tv-1")).await.unwrap();
    tokio::time::sleep(Duration::from_secs(59)).await;
    assert!(waits(&service, "tv-1").await.is_some());
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(waits(&service, "tv-1").await, None);
    let (state, said) = now(&service, &ana, &third);
    assert_eq!(state, OperationState::Failed);
    assert!(said.contains("check that paapeOS is open on it."), "{said}");

    // Said yes, and never heard of again: not known, and never "opened".
    let fourth = send(&service, &ana, steam("tv-1")).await.unwrap();
    let yes = service.sent_answered(&tv, "tv-1", &fourth.id.0, SentAnswer::Play);
    assert!(yes.await);
    tokio::time::sleep(Duration::from_secs(301)).await;
    assert_eq!(now(&service, &ana, &fourth).0, OperationState::Uncertain);

    // Said yes, and another sent while it opens: it may have opened, so it
    // is not said to have been given up.
    let fifth = send(&service, &ana, steam("tv-1")).await.unwrap();
    let yes = service.sent_answered(&tv, "tv-1", &fifth.id.0, SentAnswer::Play);
    assert!(yes.await);
    let sixth = send(&service, &ana, steam("tv-1")).await.unwrap();
    let (state, said) = now(&service, &ana, &fifth);
    assert_eq!(state, OperationState::Uncertain, "{said}");
    assert!(said.starts_with("Accepted on Living room"), "{said}");
    assert_eq!(waits(&service, "tv-1").await.unwrap().id, sixth.id.0);
}

#[tokio::test(start_paused = true)]
async fn who_may_send_is_whose_television_it_is_an_operator_or_a_rule() {
    let bed = "[televisions.bedroom]\npeople = { bo = \"operate\", cid = \"read\" }\n";
    let (service, store) = house(bed).await;
    let may = |who: Asker, television: &'static str| {
        let service = service.clone();
        async move {
            let sent = send(&service, &who, steam(television)).await;
            let listed = service.televisions_for(&who, None).await.televisions;
            let shown = listed.iter().any(|one| one.id == television);
            assert_eq!(sent.is_ok(), shown, "{who:?} {television}");
            sent.map(|_| ()).map_err(|(kind, _)| kind)
        }
    };
    let forbidden = Err(ErrorKind::Forbidden);
    // A rule lets bo in, and keeps an operator out.
    assert_eq!(may(person("bo", Role::Viewer), "tv-1").await, forbidden);
    assert_eq!(may(person("bo", Role::Viewer), "tv-2").await, Ok(()));
    assert_eq!(may(person("cid", Role::Viewer), "tv-2").await, forbidden);
    assert_eq!(may(person("ops", Role::Operator), "tv-1").await, Ok(()));
    assert_eq!(may(person("ops", Role::Operator), "tv-2").await, forbidden);
    assert_eq!(may(person("ana", Role::Viewer), "tv-2").await, Ok(()));
    // Her television is a device of hers too.
    assert_eq!(may(living(), "tv-2").await, Ok(()));
    let refused = store.recent(20).await.unwrap();
    assert!(refused
        .iter()
        .any(|event| event.actor == "cid" && matches!(event.outcome, AuditOutcome::Refused(_))));

    // What is not there is said, and nothing waits on the television.
    let ana = person("ana", Role::Viewer);
    for wrong in [
        steam("tv-9"),
        json!({ "source": "tower", "app": 9, "television": "tv-1" }),
        json!({ "source": "shelf", "game": 8, "television": "tv-1" }),
        json!({ "source": "other", "television": "tv-1" }),
    ] {
        let refused = send(&service, &ana, wrong).await.unwrap_err();
        assert_eq!(refused.0, ErrorKind::NotFound, "{refused:?}");
    }
}

/// A program `name` approved from another device, such as their telephone.
fn device(name: &str, role: Role) -> Asker {
    let principal = Principal {
        name: format!("{name}/phone"),
        role,
    };
    Asker::program(principal, ActorKind::Client, None)
}

#[tokio::test(start_paused = true)]
async fn a_persons_own_device_sends_to_their_own_television_whatever_their_role() {
    let members = toml::from_str(
        "id = \"games\"\nicon = \"games\"\norder = 30\naudience = \"member\"\nnames = { en = \"Games\", es = \"Juegos\", pt = \"Jogos\" }\n",
    )
    .unwrap();
    let providers = Providers {
        gaming: vec![Sourced::new("tower", Arc::new(Tower))],
        ..Providers::default()
    };
    let people = House(Mutex::new(vec![
        television("tv-vi", "Attic", "vi"),
        television("tv-mo", "Kitchen", "mo"),
        television("tv-ops", "Office", "ops"),
        television("tv-ana", "Living room", "ana"),
        television("tv-den", "Den", "ana"),
    ]));
    let service = Service::new(providers, Vec::new(), Duration::from_secs(2))
        .with_audit(Arc::new(MemoryStore::default()))
        .with_people(Arc::new(people))
        .with_sections(paapeos_core::sections::SectionCatalog::new(vec![members]).unwrap())
        .with_access(toml::from_str("[televisions.den]\npeople = { vi = \"operate\" }\n").unwrap());
    let service = Arc::new(service);
    for session in ["tv-vi", "tv-mo", "tv-ops", "tv-ana", "tv-den"] {
        assert_eq!(waits(&service, session).await, None);
    }
    let may = |who: Asker, television: &'static str| {
        let service = service.clone();
        async move {
            let sent = send(&service, &who, steam(television)).await;
            let listed = service.televisions_for(&who, None).await.televisions;
            let shown = listed.iter().any(|one| one.id == television);
            assert_eq!(sent.is_ok(), shown, "{who:?} {television}");
            sent.map(|_| ()).map_err(|(kind, _)| kind)
        }
    };
    let forbidden = Err(ErrorKind::Forbidden);
    for (name, role, own) in [
        ("vi", Role::Viewer, "tv-vi"),
        ("mo", Role::Member, "tv-mo"),
        ("ops", Role::Operator, "tv-ops"),
    ] {
        // Another's is for an operator alone, when no rule names it.
        let another = if role.may_act() { Ok(()) } else { forbidden };
        for who in [person(name, role), device(name, role)] {
            assert_eq!(may(who.clone(), own).await, Ok(()), "{who:?}");
            assert_eq!(may(who.clone(), "tv-ana").await, another, "{who:?}");
        }
    }
    // What a rule grants vi, vi does in person and not through a program.
    assert_eq!(may(person("vi", Role::Viewer), "tv-den").await, Ok(()));
    assert_eq!(may(device("vi", Role::Viewer), "tv-den").await, forbidden);
    // Nor is a viewer's program vi for being called so: a credential that was
    // issued is no device of theirs, and neither is an agent.
    for (name, kind) in [("vi", ActorKind::Client), ("vi/bot", ActorKind::Agent)] {
        let principal = Principal {
            name: name.into(),
            role: Role::Viewer,
        };
        let program = Asker::program(principal, kind, None);
        assert_eq!(may(program, "tv-vi").await, forbidden, "{name}");
    }
}
