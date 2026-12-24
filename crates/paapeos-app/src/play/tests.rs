use super::*;
use crate::actions::{catalog, CallError, Called, Follow};
use crate::Providers;
use async_trait::async_trait;
use paapeos_core::api::actions::CallRequest;
use paapeos_core::games::{Game, GameLibrary, GamePage, Library};
use paapeos_core::gaming::GamingComputer;
use paapeos_core::model::{AuditEvent, Role};
use paapeos_core::ports::{AuditLog, ProviderResult, Sourced};
use paapeos_store::MemoryStore;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// A computer that starts when it is woken, and is free once it is told to
/// end what it streams.
struct Machine {
    name: &'static str,
    apps: Vec<ComputerApp>,
    status: Mutex<ComputerStatus>,
    woken: AtomicUsize,
    released: AtomicUsize,
    /// It goes on streaming when it is told to end it.
    stuck: std::sync::atomic::AtomicBool,
}

impl Machine {
    fn new(name: &'static str, games: &[&str], status: ComputerStatus) -> Arc<Machine> {
        let desktop = ComputerApp {
            name: "Desktop".into(),
            game: None,
        };
        let games = games.iter().map(|game| ComputerApp {
            name: (*game).into(),
            game: Some((*game).into()),
        });
        Arc::new(Machine {
            name,
            apps: std::iter::once(desktop).chain(games).collect(),
            status: Mutex::new(status),
            woken: AtomicUsize::new(0),
            released: AtomicUsize::new(0),
            stuck: false.into(),
        })
    }

    fn is(&self, status: ComputerStatus) {
        *self.status.lock().unwrap() = status;
    }

    fn told(&self) -> (usize, usize) {
        let of = |count: &AtomicUsize| count.load(Ordering::SeqCst);
        (of(&self.woken), of(&self.released))
    }
}

#[async_trait]
impl GamingComputer for Machine {
    fn name(&self) -> String {
        self.name.into()
    }
    fn address(&self) -> String {
        "192.0.2.40:47989".into()
    }
    fn apps(&self) -> Vec<ComputerApp> {
        self.apps.clone()
    }
    fn program(&self) -> String {
        "Client".into()
    }
    fn can_wake(&self) -> bool {
        true
    }
    fn wake_wait(&self) -> Duration {
        Duration::from_secs(60)
    }
    async fn state(&self) -> ProviderResult<ComputerState> {
        Ok(ComputerState {
            status: *self.status.lock().unwrap(),
            ..ComputerState::off()
        })
    }
    async fn wake(&self) -> ProviderResult<()> {
        self.woken.fetch_add(1, Ordering::SeqCst);
        self.is(ComputerStatus::Free);
        Ok(())
    }
    fn can_release(&self) -> bool {
        true
    }
    async fn release(&self) -> ProviderResult<()> {
        self.released.fetch_add(1, Ordering::SeqCst);
        if !self.stuck.load(Ordering::SeqCst) {
            self.is(ComputerStatus::Free);
        }
        Ok(())
    }
}

/// A library that counts how often it was searched.
struct Shelf(AtomicUsize);

#[async_trait]
impl GameLibrary for Shelf {
    fn name(&self) -> String {
        "Shelf".into()
    }
    async fn library(&self) -> ProviderResult<Library> {
        Ok(Library::default())
    }
    async fn browse(&self, query: &GameQuery) -> ProviderResult<GamePage> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let game = |id: u64, name: &str| -> Game {
            serde_json::from_value(json!({
                "id": id, "name": name, "platform": "PC", "bytes": 1, "added": null,
                "has_cover": true
            }))
            .unwrap()
        };
        let games = match query.search.as_deref() {
            Some("Rally") => vec![game(3, "Rally 2"), game(4, "RALLY")],
            _ => Vec::new(),
        };
        Ok(GamePage {
            games,
            ..GamePage::default()
        })
    }
}

/// The house with `computers`, in that order, and a memory.
fn house(computers: &[&Arc<Machine>]) -> (Service, Arc<MemoryStore>) {
    let store = Arc::new(MemoryStore::default());
    let gaming = computers
        .iter()
        .map(|one| Sourced::<dyn GamingComputer>::new(one.name.to_lowercase(), (*one).clone()))
        .collect();
    let providers = Providers {
        gaming,
        ..Providers::default()
    };
    let service = Service::new(providers, Vec::new(), Duration::from_secs(2))
        .with_audit(store.clone())
        .with_state(store.clone())
        .with_follow(Follow {
            interval: Duration::from_secs(3),
            deadline: Duration::from_secs(600),
        });
    (service, store)
}

fn person(name: &str, role: Role) -> Asker {
    Asker::person(Principal {
        name: name.into(),
        role,
    })
}

async fn call(
    service: &Service,
    asker: &Asker,
    action: &str,
    arguments: Value,
) -> Result<Operation, Box<CallError>> {
    let request = CallRequest {
        arguments: arguments.as_object().cloned().unwrap(),
        ..CallRequest::default()
    };
    match service.call(asker, action, request, None, "en").await {
        Ok(Called::Ran(answer)) => Ok(answer.operation),
        Ok(other) => panic!("{other:?}"),
        Err(error) => Err(Box::new(error)),
    }
}

/// Plays Rally: the computer and the operation, or the refusal.
async fn rally(
    service: &Service,
    asker: &Asker,
    computer: Option<&str>,
) -> Result<(String, Operation), (ErrorKind, String)> {
    let mut arguments = json!({ "game": " rally " });
    if let Some(computer) = computer {
        arguments["computer"] = computer.into();
    }
    match call(service, asker, catalog::GAMING_PLAY, arguments).await {
        Ok(operation) => {
            let chosen: Chosen = serde_json::from_value(operation.result.clone().unwrap()).unwrap();
            Ok((chosen.computer, operation))
        }
        Err(error) => Err((error.body.kind, error.body.message)),
    }
}

async fn release(
    service: &Service,
    asker: &Asker,
    arguments: Value,
) -> Result<Operation, ErrorKind> {
    call(service, asker, catalog::GAMING_RELEASE, arguments)
        .await
        .map_err(|error| error.body.kind)
}

async fn ended(service: &Service, asker: &Asker, operation: &Operation) -> Operation {
    let who = asker.principal().unwrap();
    for _ in 0..100 {
        let now = service.operation(who, &operation.id.0).unwrap();
        if now.state.is_final() {
            return now;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    panic!("it never ended");
}

fn events<'a>(all: &'a [AuditEvent], action: &str) -> Vec<&'a AuditEvent> {
    all.iter().filter(|event| event.action == action).collect()
}

#[tokio::test(start_paused = true)]
async fn the_sleeping_computer_is_woken_and_the_busy_one_left_alone() {
    let tower = Machine::new("Tower", &["Rally"], ComputerStatus::Busy);
    let attic = Machine::new("Attic", &["RALLY", "Chess"], ComputerStatus::Off);
    let (service, store) = house(&[&tower, &attic]);
    let ana = person("ana", Role::Operator);

    // Looking wakes nothing, says why, and joins the two.
    let view = service.games_to_play_for(&ana, Lang::En).await.unwrap();
    let games: Vec<_> = view
        .games
        .iter()
        .map(|game| (game.name.as_str(), game.text.as_str(), game.computers.len()))
        .collect();
    assert_eq!(
        games,
        [
            ("Chess", "Attic is off: it will be woken", 1),
            ("Rally", "Attic is off: it will be woken", 2),
        ]
    );
    let page = service.play_page(&ana, "rally", None, Lang::En).await;
    let page = page.unwrap();
    assert_eq!(page.tile.computer.as_deref(), Some("attic"));
    assert!(!page.ready && !page.named);
    assert_eq!((tower.told(), attic.told()), ((0, 0), (0, 0)));

    let (computer, operation) = rally(&service, &ana, None).await.unwrap();
    assert_eq!(computer, "attic");
    assert_eq!(operation.state, OperationState::Running);
    // While it is waited for, the page is about it, also when another would
    // be better now.
    tower.is(ComputerStatus::Free);
    attic.is(ComputerStatus::Off);
    let page = service.play_page(&ana, "rally", None, Lang::En).await;
    let page = page.unwrap();
    assert_eq!(page.tile.computer.as_deref(), Some("attic"));
    assert_eq!(page.tile.reason, Reason::Waking);
    assert!(page.may_stop && !page.ready);
    attic.is(ComputerStatus::Free);
    let done = ended(&service, &ana, &operation).await;
    assert_eq!(done.state, OperationState::Succeeded, "{done:?}");
    let page = service.play_page(&ana, "rally", None, Lang::En).await;
    let page = page.unwrap();
    assert!(page.ready && !page.pairing, "{page:?}");
    // Taken by somebody else since, the page is about the best again.
    let attics = &store.keys("gaming/started/").await.unwrap()[0];
    store.delete(attics).await.unwrap();
    attic.is(ComputerStatus::Busy);
    let page = service.play_page(&ana, "rally", None, Lang::En).await;
    let page = page.unwrap();
    assert_eq!(page.tile.computer.as_deref(), Some("tower"));
    assert!(!page.ready);
    attic.is(ComputerStatus::Free);
    let page = service.play_page(&ana, "rally", None, Lang::En).await;
    let page = page.unwrap();
    assert_eq!(
        (page.program.as_str(), page.app.as_str()),
        ("Client", "RALLY")
    );
    assert_eq!((tower.told(), attic.told()), ((0, 0), (1, 0)));

    let all = store.recent(20).await.unwrap();
    assert_eq!(events(&all, "gaming.wake").len(), 2, "{all:?}");
    let played = events(&all, PLAY_AUDIT);
    assert_eq!((played.len(), played[0].target.as_str()), (1, "attic"));
    assert!(!format!("{all:?}").to_lowercase().contains("rally"));
}

#[tokio::test]
async fn when_none_can_be_taken_the_sentence_says_why_and_nothing_is_touched() {
    let tower = Machine::new("Tower", &["Rally"], ComputerStatus::Busy);
    let attic = Machine::new("Attic", &["Rally"], ComputerStatus::Busy);
    let (service, _) = house(&[&tower, &attic]);
    let ana = person("ana", Role::Operator);
    let refused = rally(&service, &ana, None).await.unwrap_err();
    let every = "Every computer that has it is being used by somebody else";
    assert_eq!(refused, (ErrorKind::Conflict, every.to_string()));
    let refused = rally(&service, &ana, Some("attic")).await.unwrap_err();
    let one = "Attic is being used by somebody else";
    assert_eq!(refused, (ErrorKind::Conflict, one.to_string()));

    // Who may not wake reads that, and still plays on what is free.
    attic.is(ComputerStatus::Off);
    tower.is(ComputerStatus::Off);
    let bo = person("bo", Role::Viewer);
    let (kind, why) = rally(&service, &bo, None).await.unwrap_err();
    assert_eq!(kind, ErrorKind::Forbidden);
    assert!(
        why.starts_with("Tower is off, and you may not wake it"),
        "{why}"
    );
    assert_eq!((tower.told(), attic.told()), ((0, 0), (0, 0)));
    attic.is(ComputerStatus::Free);
    let (computer, operation) = rally(&service, &bo, None).await.unwrap();
    assert_eq!(computer, "attic");
    assert_eq!(operation.state, OperationState::Succeeded);

    for (arguments, missing) in [
        (json!({ "game": "Desktop" }), "of that name"),
        (
            json!({ "game": "Rally", "computer": "cellar" }),
            "does not have",
        ),
    ] {
        let error = call(&service, &ana, catalog::GAMING_PLAY, arguments).await;
        let body = error.unwrap_err().body;
        assert_eq!(body.kind, ErrorKind::NotFound);
        assert!(body.message.contains(missing), "{}", body.message);
    }
    // A program let in to read plays nothing.
    let kind = paapeos_core::credentials::ActorKind::Unknown;
    let reads = Asker::program(bo.principal().unwrap().clone(), kind, None);
    let refused = rally(&service, &reads, None).await.unwrap_err();
    assert_eq!(refused.0, ErrorKind::Forbidden);
    // A television signed in as them is them.
    let television = Principal {
        name: "bo/Bedroom".into(),
        role: Role::Viewer,
    };
    let client = paapeos_core::credentials::ActorKind::Client;
    let television = Asker::program(television, client, None);
    assert_eq!(rally(&service, &television, None).await.unwrap().0, "attic");
}

#[tokio::test(start_paused = true)]
async fn a_computer_is_given_back_by_who_started_it_and_asks_when_it_was_another() {
    let tower = Machine::new("Tower", &["Rally", "Chess"], ComputerStatus::Free);
    let (service, store) = house(&[&tower]);
    let (ana, bo) = (person("ana", Role::Viewer), person("bo", Role::Viewer));
    let owner = person("owner", Role::Operator);
    let tower_alone = || json!({ "computer": "tower" });

    let nothing = release(&service, &owner, tower_alone()).await;
    assert_eq!(nothing.unwrap_err(), ErrorKind::State);
    rally(&service, &ana, None).await.unwrap();
    tower.is(ComputerStatus::Busy);
    let entry = |view: ComputersView| {
        let one = &view.computers[0];
        (one.may_release, one.yours)
    };
    for (who, expected) in [
        (&ana, (true, true)),
        (&bo, (false, false)),
        (&owner, (true, false)),
    ] {
        let view = service.gaming_computers_for(who).await.unwrap();
        assert_eq!(entry(view), expected, "{who:?}");
    }
    // It is where she goes on, and not where another game begins.
    let (_, again) = rally(&service, &ana, None).await.unwrap();
    assert_eq!(again.detail.as_deref(), Some("On Tower, where you left it"));
    let other = json!({ "game": "chess" });
    let refused = call(&service, &ana, catalog::GAMING_PLAY, other).await;
    let why = refused.unwrap_err().body.message;
    assert!(why.contains("another game of yours"), "{why}");

    let refused = release(
        &service,
        &bo,
        json!({ "computer": "tower", "confirm": true }),
    )
    .await;
    assert_eq!(refused.unwrap_err(), ErrorKind::Forbidden);
    let asked = release(&service, &owner, tower_alone()).await;
    assert_eq!(asked.unwrap_err(), ErrorKind::Invalid);
    assert_eq!(tower.told().1, 0);
    let done = release(&service, &ana, tower_alone()).await.unwrap();
    assert_eq!(done.state, OperationState::Succeeded, "{done:?}");
    assert_eq!(done.detail.as_deref(), Some("Tower is free"));
    assert_eq!(tower.told().1, 1);

    // What somebody starts there afterwards is not hers, and an operator who
    // was asked ends it.
    tower.is(ComputerStatus::Busy);
    let refused = release(&service, &ana, tower_alone()).await;
    assert_eq!(refused.unwrap_err(), ErrorKind::Forbidden);
    let confirmed = json!({ "computer": "tower", "confirm": true });
    let done = release(&service, &owner, confirmed).await.unwrap();
    assert_eq!(done.state, OperationState::Succeeded);
    let all = store.recent(50).await.unwrap();
    let ended = events(&all, RELEASE_AUDIT);
    let succeeded = |event: &&&AuditEvent| event.outcome == AuditOutcome::Succeeded;
    assert_eq!(ended.iter().filter(succeeded).count(), 2, "{ended:?}");
}

#[tokio::test]
async fn who_pressed_play_and_left_does_not_own_what_is_played_there_later() {
    let tower = Machine::new("Tower", &["Rally"], ComputerStatus::Free);
    let (service, store) = house(&[&tower]);
    let ana = person("ana", Role::Viewer);
    rally(&service, &ana, None).await.unwrap();
    let mine = || async {
        let view = service.gaming_computers_for(&ana).await.unwrap();
        (view.computers[0].yours, view.computers[0].may_release)
    };
    // Free, she may still be opening the player.
    assert_eq!(mine().await, (false, false));
    let key = &store.keys(STARTED).await.unwrap()[0];
    let mut session: Session = read(store.as_ref(), key).await;
    session.starts[0].at -= UNUSED_SECS;
    write(store.as_ref(), key, &session).await;
    // Free long after: she never played.
    assert_eq!(mine().await, (false, false));
    tower.is(ComputerStatus::Busy);
    assert_eq!(mine().await, (false, false));
    let ended = release(&service, &ana, json!({ "computer": "tower" })).await;
    assert_eq!(ended.unwrap_err(), ErrorKind::Forbidden);
    assert_eq!(tower.told().1, 0);
}

#[tokio::test]
async fn who_sends_a_game_is_not_told_what_the_other_left_running() {
    let tower = Machine::new("Tower", &["Rally", "Chess"], ComputerStatus::Free);
    let (service, _) = house(&[&tower]);
    let (ana, owner) = (person("ana", Role::Viewer), person("owner", Role::Operator));
    rally(&service, &ana, None).await.unwrap();
    tower.is(ComputerStatus::Busy);
    let who = Principal {
        name: "ana/Bedroom".into(),
        role: Role::Viewer,
    };
    let chess = |asker| service.chosen_for(asker, &who, "chess", None, Lang::En);
    let (_, _, why) = chess(&owner).await.unwrap_err();
    assert_eq!(why, "Tower is being used by somebody else");
    let (_, _, why) = chess(&ana).await.unwrap_err();
    assert!(why.contains("another game of yours"), "{why}");
}

#[tokio::test(start_paused = true)]
async fn why_a_computer_is_not_given_back_is_said_in_the_readers_language() {
    let tower = Machine::new("Tower", &["Rally"], ComputerStatus::Free);
    let (service, _) = house(&[&tower]);
    let (ana, bo) = (person("ana", Role::Viewer), person("bo", Role::Viewer));
    let give = |asker, confirm| service.release_computer(asker, "tower", confirm, Lang::Pt);
    let refused = |answer: GamingAnswer| match answer.event.outcome {
        AuditOutcome::Refused(why) => why,
        other => panic!("{other:?}"),
    };
    rally(&service, &ana, None).await.unwrap();
    tower.is(ComputerStatus::Busy);
    let why = refused(give(&bo, true).await.unwrap().0);
    assert!(why.starts_with("Só quem iniciou o jogo"), "{why}");
    tower.is(ComputerStatus::Free);
    // Both pressed Play on it: whoever is there is asked first.
    rally(&service, &ana, None).await.unwrap();
    rally(&service, &bo, None).await.unwrap();
    tower.is(ComputerStatus::Busy);
    let why = refused(give(&ana, false).await.unwrap().0);
    assert!(why.starts_with("Outra pessoa pode estar jogando"), "{why}");
    assert_eq!(tower.told().1, 0);
    // It was told, and streams on: that is no success.
    tower.stuck.store(true, Ordering::SeqCst);
    let arguments = json!({ "computer": "tower", "confirm": true });
    let done = release(&service, &ana, arguments).await.unwrap();
    assert_eq!(done.state, OperationState::Failed);
    let said = done.detail.unwrap();
    assert!(
        said.starts_with("Tower could not be given back: "),
        "{said}"
    );
}

#[tokio::test]
async fn a_game_is_played_by_the_id_its_tile_has() {
    let tower = Machine::new("Tower", &["Night Rally™"], ComputerStatus::Free);
    let (service, _) = house(&[&tower]);
    let ana = person("ana", Role::Viewer);
    let view = service.games_to_play_for(&ana, Lang::En).await.unwrap();
    let id = view.games[0].id.as_str();
    let page = service.play_page(&ana, id, None, Lang::En).await;
    assert_eq!(page.unwrap().tile.name, "Night Rally™");
    let played = call(&service, &ana, catalog::GAMING_PLAY, json!({ "game": id })).await;
    assert_eq!(played.unwrap().state, OperationState::Succeeded);
}

#[tokio::test]
async fn among_equals_the_one_played_on_last_is_chosen() {
    let tower = Machine::new("Tower", &["Rally"], ComputerStatus::Free);
    let attic = Machine::new("Attic", &["Rally"], ComputerStatus::Free);
    let (service, _) = house(&[&tower, &attic]);
    let (ana, bo) = (person("ana", Role::Viewer), person("bo", Role::Viewer));
    assert_eq!(rally(&service, &ana, None).await.unwrap().0, "tower");
    let changed = rally(&service, &ana, Some("attic")).await.unwrap();
    assert_eq!(changed.0, "attic");
    assert_eq!(rally(&service, &ana, None).await.unwrap().0, "attic");
    assert_eq!(rally(&service, &bo, None).await.unwrap().0, "tower");
}

#[tokio::test(start_paused = true)]
async fn two_who_press_wait_for_one_wake_up() {
    let tower = Machine::new("Tower", &["Rally"], ComputerStatus::Off);
    let (service, _) = house(&[&tower]);
    let (ana, bo) = (person("ana", Role::Operator), person("bo", Role::Viewer));
    let (_, first) = rally(&service, &ana, None).await.unwrap();
    tower.is(ComputerStatus::Off);
    let (_, second) = rally(&service, &bo, None).await.unwrap();
    assert_eq!(second.state, OperationState::Running);
    tower.is(ComputerStatus::Free);
    for (who, operation) in [(&ana, &first), (&bo, &second)] {
        let done = ended(&service, who, operation).await;
        assert_eq!(done.state, OperationState::Succeeded, "{done:?}");
    }
    assert_eq!(tower.told().0, 1);
}

#[tokio::test]
async fn a_game_has_the_cover_a_library_holds_of_the_same_name() {
    let tower = Machine::new("Tower", &["Rally", "Chess"], ComputerStatus::Free);
    let shelf = Arc::new(Shelf(AtomicUsize::new(0)));
    let providers = Providers {
        gaming: vec![Sourced::new("tower", tower)],
        games: vec![Sourced::new("shelf", shelf.clone())],
        ..Providers::default()
    };
    let service = Service::new(providers, Vec::new(), Duration::from_secs(2));
    for _ in 0..2 {
        let view = service
            .games_to_play_for(&person("ana", Role::Viewer), Lang::En)
            .await
            .unwrap();
        let covers: Vec<_> = view
            .games
            .iter()
            .map(|game| game.cover.as_deref())
            .collect();
        assert_eq!(covers, [None, Some("/api/v1/games/shelf/4/cover")]);
    }
    // Each is looked for once, not at every look.
    assert_eq!(shelf.0.load(Ordering::SeqCst), 2);
}
