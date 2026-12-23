use super::*;
use crate::actions::Called;
use crate::{ActionLimit, Providers};
use async_trait::async_trait;
use paapeos_core::access::Subject;
use paapeos_core::api::actions::CallRequest;
use paapeos_core::model::{Library, Playback, Role};
use paapeos_core::ports::Sourced;
use paapeos_store::MemoryStore;
use serde_json::json;

fn player(id: &str, platform: Option<&str>, controllable: bool) -> Player {
    Player {
        id: id.into(),
        name: format!("The {id}"),
        product: "Test player".into(),
        platform: platform.map(str::to_string),
        controllable,
    }
}

fn tv(id: &str) -> Player {
    player(id, Some("tizen"), true)
}

/// A media server whose players change as the test says, and that remembers
/// what it was told to play.
#[derive(Default)]
struct Cinema {
    players: Mutex<Vec<Player>>,
    /// Players the next look but `usize` finds.
    later: Mutex<Option<(usize, Vec<Player>)>>,
    down: Mutex<bool>,
    played: Mutex<Vec<(String, String, bool)>>,
    refuses: bool,
    /// How long a player takes to answer.
    slow: Duration,
}

#[async_trait]
impl MediaProvider for Cinema {
    fn name(&self) -> String {
        "Films".into()
    }
    async fn libraries(&self) -> ProviderResult<Vec<Library>> {
        Ok(Vec::new())
    }
    async fn playing(&self) -> ProviderResult<Vec<Playback>> {
        Ok(Vec::new())
    }
    async fn players(&self) -> ProviderResult<Vec<Player>> {
        if *self.down.lock().unwrap() {
            return Err(ProviderError::Unreachable("gone".into()));
        }
        let mut later = self.later.lock().unwrap();
        match later.take() {
            Some((0, players)) => *self.players.lock().unwrap() = players,
            Some((looks, players)) => *later = Some((looks - 1, players)),
            None => {}
        }
        Ok(self.players.lock().unwrap().clone())
    }
    async fn play_on(&self, player: &str, item: &str, resume: bool) -> ProviderResult<()> {
        self.played
            .lock()
            .unwrap()
            .push((player.into(), item.into(), resume));
        tokio::time::sleep(self.slow).await;
        if self.refuses {
            return Err(ProviderError::NotFound("the player left".into()));
        }
        Ok(())
    }
    fn player_apps(&self) -> Vec<PlayerApp> {
        vec![PlayerApp {
            platform: "tizen".into(),
            id: "example.app".into(),
        }]
    }
    fn catalog_id(&self) -> Option<&str> {
        Some("films")
    }
}

/// A media server that plays only through paapeOS.
struct Shelf;

#[async_trait]
impl MediaProvider for Shelf {
    fn name(&self) -> String {
        "Shelf".into()
    }
    async fn libraries(&self) -> ProviderResult<Vec<Library>> {
        Ok(Vec::new())
    }
    async fn playing(&self) -> ProviderResult<Vec<Playback>> {
        Ok(Vec::new())
    }
    fn catalog_id(&self) -> Option<&str> {
        Some("shelf")
    }
}

const QUICK: Wait = Wait {
    interval: Duration::from_millis(5),
    settle: Duration::from_millis(40),
    deadline: Duration::from_millis(500),
};

/// For a player that will appear, however slow this computer is.
const PATIENT: Wait = Wait {
    settle: Duration::from_secs(20),
    deadline: Duration::from_secs(20),
    ..QUICK
};

fn service(cinema: Cinema) -> (Service, Arc<Cinema>, Arc<MemoryStore>) {
    let cinema = Arc::new(cinema);
    let store = Arc::new(MemoryStore::default());
    let providers = Providers {
        media: vec![
            Sourced::new("films", cinema.clone()),
            Sourced::new("shelf", Arc::new(Shelf)),
        ],
        ..Providers::default()
    };
    let service = Service::new(providers, Vec::new(), Duration::from_secs(2))
        .with_audit(store.clone())
        .with_watch_wait(QUICK);
    (service, cinema, store)
}

fn with(players: &[Player]) -> Cinema {
    Cinema {
        players: Mutex::new(players.to_vec()),
        ..Cinema::default()
    }
}

fn who(name: &str, role: Role) -> Asker {
    Asker::person(Principal {
        name: name.into(),
        role,
    })
}

/// "Here", from a television that remembers `player`.
fn here(player: Option<&str>) -> WatchRequest {
    WatchRequest {
        item: "812".into(),
        player: player.map(str::to_string),
        own: true,
        platform: Some("tizen".into()),
        resume: true,
    }
}

/// "On that one".
fn there(player: &str) -> WatchRequest {
    WatchRequest {
        own: false,
        platform: None,
        ..here(Some(player))
    }
}

async fn ended(service: &Service, asker: &Asker, watch: &str) -> WatchStatus {
    for _ in 0..600 {
        let status = service
            .media_watch_status(asker, Some("d1"), watch)
            .expect("the watch is kept");
        if status.state != WatchState::Waiting {
            return status;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the watch never ended");
}

/// The outcomes written, oldest first, once there are `count`.
async fn outcomes(store: &MemoryStore, count: usize) -> Vec<(String, AuditOutcome)> {
    for _ in 0..600 {
        let events = store.recent(50).await.unwrap();
        if events.len() >= count {
            assert!(events.iter().all(|event| event.action == WATCH_ACTION));
            return events
                .into_iter()
                .rev()
                .map(|event| (event.target, event.outcome))
                .collect();
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("fewer than {count} events were written");
}

#[test]
fn the_player_is_the_one_asked_for_else_the_one_that_appeared_else_the_only_one() {
    let (a, b) = (tv("a"), tv("b"));
    let phone = player("phone", Some("android"), true);
    let deaf = player("deaf", Some("tizen"), false);
    let unnamed = player("unnamed", None, true);
    let tizen = Some("tizen");
    let all = [a.clone(), b.clone(), phone.clone()];
    // The one asked for, wherever it was before.
    assert_eq!(pick(&all, &all, Some("b"), tizen), Pick::One(b.clone()));
    assert_eq!(
        pick(&[], &all, Some("phone"), None),
        Pick::One(phone.clone())
    );
    // One whose kind is not known may be it; one of another kind is not.
    let odd = [unnamed.clone(), phone.clone()];
    assert_eq!(pick(&[], &odd, Some("unnamed"), tizen), Pick::One(unnamed));
    assert_eq!(pick(&[], &odd, Some("phone"), tizen), Pick::Nobody);
    // Without a platform, nobody stands in for the one asked for.
    assert_eq!(
        pick(&[], std::slice::from_ref(&a), Some("b"), None),
        Pick::Nobody
    );
    assert_eq!(
        pick(&[], std::slice::from_ref(&deaf), Some("deaf"), None),
        Pick::Nobody
    );
    // The one that appeared, of this platform.
    let before = [a.clone(), phone.clone()];
    assert_eq!(pick(&before, &all, None, tizen), Pick::One(b.clone()));
    assert_eq!(
        pick(&before, &all, Some("gone"), tizen),
        Pick::One(b.clone())
    );
    // The only one that takes commands.
    let now = [a.clone(), deaf, phone.clone()];
    assert_eq!(pick(&now, &now, None, tizen), Pick::One(a.clone()));
    // Several, that appeared or that were there.
    let both = Pick::Several(vec![a, b]);
    assert_eq!(pick(&[], &all, None, tizen), both);
    assert_eq!(pick(&all, &all, None, tizen), both);
    assert_eq!(pick(&[], &[phone], None, tizen), Pick::Nobody);
    assert_eq!(pick(&[], &[], None, tizen), Pick::Nobody);
}

#[tokio::test]
async fn the_named_player_plays_at_once() {
    let (service, cinema, store) = service(with(&[tv("a"), tv("b")]));
    let ana = who("ana", Role::Viewer);
    let answer = service
        .media_watch(&ana, Some("d1"), "films", here(Some("b")))
        .await
        .unwrap();
    let json = serde_json::to_value(&answer).unwrap();
    assert!(answer.watch.starts_with("w_"), "{}", answer.watch);
    assert_eq!(
        json,
        json!({ "watch": answer.watch, "state": "playing",
            "app": { "platform": "tizen", "id": "example.app" },
            "player": { "id": "b", "name": "The b" }, "wait_secs": 0 })
    );
    let played = vec![("b".to_string(), "812".to_string(), true)];
    assert_eq!(*cinema.played.lock().unwrap(), played);
    let target = "films 812 -> b".to_string();
    assert_eq!(
        outcomes(&store, 2).await,
        vec![
            (target.clone(), AuditOutcome::Requested),
            (target, AuditOutcome::Succeeded)
        ]
    );
}

#[tokio::test]
async fn a_player_that_appears_is_told_once() {
    let (service, cinema, store) = service(Cinema {
        later: Mutex::new(Some((3, vec![tv("old"), tv("new")]))),
        ..with(&[tv("old")])
    });
    let service = service.with_watch_wait(PATIENT);
    let ana = who("ana", Role::Viewer);
    let context =
        crate::audit::AuditContext::new(paapeos_core::model::AuditVia::Web, Some("film night"));
    let asked = service.media_watch(&ana, Some("d1"), "films", here(None));
    let answer = crate::audit::within(context, asked).await.unwrap();
    let json = serde_json::to_value(&answer).unwrap();
    assert_eq!(json["state"], "waiting");
    assert_eq!(json["player"], json!(null));
    assert_eq!(json["app"]["id"], "example.app");
    let waiting = service.media_watch_status(&ana, Some("d1"), &answer.watch);
    assert_eq!(waiting.unwrap().state, WatchState::Waiting);
    let end = ended(&service, &ana, &answer.watch).await;
    assert_eq!(
        serde_json::to_value(&end).unwrap(),
        json!({ "state": "playing", "player": { "id": "new", "name": "The new" },
            "reason": null, "players": [] })
    );
    let outcomes = outcomes(&store, 2).await;
    assert_eq!(outcomes[1].0, "films 812 -> own");
    assert_eq!(outcomes[1].1, AuditOutcome::Succeeded);
    tokio::time::sleep(QUICK.interval * 4).await;
    assert_eq!(cinema.played.lock().unwrap().len(), 1);
    // Read only by who asked, on the device that asked.
    let bo = who("bo", Role::Operator);
    assert!(service
        .media_watch_status(&bo, Some("d1"), &answer.watch)
        .is_none());
    assert!(service
        .media_watch_status(&ana, Some("d2"), &answer.watch)
        .is_none());
    assert!(service
        .media_watch_status(&ana, None, &answer.watch)
        .is_none());
}

#[tokio::test]
async fn a_player_already_there_is_taken_only_after_a_while() {
    let (service, cinema, _store) = service(with(&[tv("only")]));
    let ana = who("ana", Role::Viewer);
    let started = Instant::now();
    let answer = service
        .media_watch(&ana, Some("d1"), "films", here(None))
        .await
        .unwrap();
    assert_eq!(answer.state, WatchState::Waiting);
    let end = ended(&service, &ana, &answer.watch).await;
    assert_eq!(end.state, WatchState::Playing);
    assert!(started.elapsed() >= QUICK.settle);
    assert_eq!(cinema.played.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn without_one_player_the_person_chooses_in_the_application() {
    let ana = who("ana", Role::Viewer);
    for (players, expected) in [
        (vec![player("phone", Some("android"), true)], json!([])),
        (vec![tv("a"), tv("b")], json!([tv("a"), tv("b")])),
    ] {
        let (service, cinema, store) = service(with(&players));
        let answer = service
            .media_watch(&ana, Some("d1"), "films", here(None))
            .await
            .unwrap();
        let end = ended(&service, &ana, &answer.watch).await;
        let reason = if players.len() == 2 {
            "several"
        } else {
            "no_player"
        };
        assert_eq!(
            serde_json::to_value(&end).unwrap(),
            json!({ "state": "open", "player": null, "reason": reason, "players": expected })
        );
        assert!(cinema.played.lock().unwrap().is_empty());
        assert!(matches!(
            outcomes(&store, 2).await[1].1,
            AuditOutcome::Failed(_)
        ));
    }
}

#[tokio::test]
async fn a_player_that_refuses_and_a_server_that_is_gone_are_told_apart() {
    let ana = who("ana", Role::Viewer);
    let (service, _, store) = service(Cinema {
        refuses: true,
        ..with(&[tv("a")])
    });
    let answer = service
        .media_watch(&ana, Some("d1"), "films", here(Some("a")))
        .await
        .unwrap();
    assert_eq!(answer.state, WatchState::Failed);
    assert_eq!(answer.reason, Some(WatchReason::Refused));
    let failed = AuditOutcome::Failed("the player left".into());
    assert_eq!(outcomes(&store, 2).await[1].1, failed);

    let (service, cinema, _) = self::service(with(&[]));
    let answer = service
        .media_watch(&ana, Some("d1"), "films", here(None))
        .await
        .unwrap();
    *cinema.down.lock().unwrap() = true;
    let end = ended(&service, &ana, &answer.watch).await;
    // A look may have found nobody before the server went.
    assert!(
        matches!(
            (end.state, end.reason),
            (WatchState::Failed, Some(WatchReason::Unreachable))
                | (WatchState::Open, Some(WatchReason::NoPlayer))
        ),
        "{end:?}"
    );
    let gone = service
        .media_watch(&ana, Some("d1"), "films", here(None))
        .await;
    assert!(matches!(gone, Err(WatchError::Upstream(_))));
    let none = service
        .media_watch(&ana, Some("d1"), "shelf", here(None))
        .await;
    assert!(matches!(none, Err(WatchError::Unsupported)));
}

#[tokio::test]
async fn a_newer_title_takes_the_place_of_the_one_still_waiting() {
    let (service, cinema, store) = service(Cinema {
        later: Mutex::new(Some((6, vec![tv("a")]))),
        ..Cinema::default()
    });
    let service = service.with_watch_wait(PATIENT);
    let ana = who("ana", Role::Viewer);
    let ask = |item: &str| {
        let request = WatchRequest {
            item: item.into(),
            ..here(None)
        };
        service.media_watch(&ana, Some("d1"), "films", request)
    };
    let first = ask("1").await.unwrap();
    let second = ask("2").await.unwrap();
    assert!(service
        .media_watch_status(&ana, Some("d1"), &first.watch)
        .is_none());
    let end = ended(&service, &ana, &second.watch).await;
    assert_eq!(end.state, WatchState::Playing);
    let played = vec![("a".to_string(), "2".to_string(), true)];
    assert_eq!(*cinema.played.lock().unwrap(), played);
    let replaced = AuditOutcome::Failed("replaced by a newer request".into());
    assert!(outcomes(&store, 4)
        .await
        .contains(&("films 1 -> own".to_string(), replaced)));
}

#[tokio::test]
async fn a_player_may_take_longer_to_start_than_a_service_to_answer() {
    let (mut service, cinema, _) = service(Cinema {
        slow: Duration::from_millis(600),
        ..with(&[tv("a")])
    });
    service.limit = Duration::from_millis(200);
    let answer = service
        .media_watch(&who("op", Role::Operator), None, "films", there("a"))
        .await
        .unwrap();
    assert_eq!(answer.state, WatchState::Playing, "{answer:?}");
    assert_eq!(cinema.played.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn another_device_takes_the_right_to_act_and_ones_own_a_live_session() {
    let (service, cinema, store) = service(with(&[tv("a")]));
    let ana = who("ana", Role::Viewer);
    let refused = service
        .media_watch(&ana, Some("d1"), "films", there("a"))
        .await;
    assert!(matches!(refused, Err(WatchError::Forbidden)));
    let refused = service.media_watch(&ana, None, "films", here(None)).await;
    assert!(matches!(refused, Err(WatchError::Forbidden)));
    let events = outcomes(&store, 2).await;
    assert!(events
        .iter()
        .all(|(_, outcome)| matches!(outcome, AuditOutcome::Refused(_))));
    assert!(cinema.played.lock().unwrap().is_empty());

    let operator = who("op", Role::Operator);
    let answer = service
        .media_watch(&operator, None, "films", there("a"))
        .await
        .unwrap();
    assert_eq!(answer.state, WatchState::Playing);
    assert_eq!(answer.app, None);
    // Nobody stands in for a player that is not there.
    let answer = service
        .media_watch(&operator, None, "films", there("b"))
        .await
        .unwrap();
    let end = ended(&service, &operator, &answer.watch).await;
    assert_eq!(end.reason, Some(WatchReason::NoPlayer));
    assert_eq!(cinema.played.lock().unwrap().len(), 1);

    for request in [
        WatchRequest {
            item: String::new(),
            ..here(None)
        },
        WatchRequest {
            platform: None,
            ..here(None)
        },
        WatchRequest {
            platform: Some("fridge".into()),
            ..here(None)
        },
        WatchRequest {
            player: None,
            ..there("a")
        },
        there("a\nb"),
    ] {
        let invalid = service
            .media_watch(&operator, Some("d1"), "films", request)
            .await;
        assert!(
            matches!(invalid, Err(WatchError::Invalid(_))),
            "{invalid:?}"
        );
    }
    let missing = service
        .media_watch(&operator, Some("d1"), "nowhere", here(None))
        .await;
    assert!(matches!(missing, Err(WatchError::Missing)));
}

#[tokio::test]
async fn a_member_reaches_only_a_source_in_their_view() {
    let (service, _, _) = service(with(&[tv("a")]));
    let rules = "[services.films]\npeople = { ana = \"read\", bo = \"operate\" }\n";
    let service = Arc::new(service.with_access(toml::from_str(rules).unwrap()));
    for (name, sources, own, other) in [
        ("ana", 1, true, false),
        ("bo", 1, true, true),
        ("cy", 0, false, false),
    ] {
        let asker = who(name, Role::Member);
        let subject = Subject::person(asker.principal().unwrap());
        let view = service.viewed(&service.visible_to(&subject));
        assert_eq!(
            view.media_players(&asker).await.unwrap().sources.len(),
            sources
        );
        let here = view
            .media_watch(&asker, Some("d1"), "films", here(Some("a")))
            .await;
        assert_eq!(here.is_ok(), own, "{name}: {here:?}");
        let there = view.media_watch(&asker, None, "films", there("a")).await;
        assert_eq!(there.is_ok(), other, "{name}: {there:?}");
        if !own {
            assert!(matches!(here, Err(WatchError::Missing)));
        }
    }
    let nobody = who("dee", Role::Member);
    assert!(service.media_players(&nobody).await.is_err());
}

/// The catalogue's action, tried: what a rule grants on one source is that
/// source's alone, and nothing is played.
#[tokio::test]
async fn trying_the_action_asks_the_rule_of_the_source() {
    use crate::actions::catalog::MEDIA_WATCH;
    use crate::actions::Called;
    let (service, cinema, store) = service(with(&[tv("a")]));
    let rules = "[services.films]\npeople = { ana = \"read\", bo = \"operate\", op = \"read\" }\n";
    let service = Arc::new(service.with_access(toml::from_str(rules).unwrap()));
    for (name, role, source, player, answer) in [
        ("bo", Role::Member, "films", "a", Ok("is there now")),
        ("bo", Role::Member, "films", "z", Ok("is not there now")),
        ("bo", Role::Member, "shelf", "a", Err("role operator")),
        ("bo", Role::Member, "nowhere", "a", Err("role operator")),
        ("ana", Role::Member, "films", "a", Err("[access]")),
        ("op", Role::Operator, "films", "a", Err("[access]")),
        ("op", Role::Operator, "nowhere", "a", Err("source")),
        ("di", Role::Operator, "shelf", "a", Err("source")),
    ] {
        let asker = who(name, role);
        let subject = Subject::person(asker.principal().unwrap());
        let view = service.viewed(&service.visible_to(&subject));
        let arguments = json!({ "source": source, "item": "7", "player": player });
        let request = paapeos_core::api::actions::CallRequest {
            arguments: arguments.as_object().unwrap().clone(),
            dry_run: true,
        };
        let tried = view.call(&asker, MEDIA_WATCH, request, None, "en").await;
        match (tried, answer) {
            (Ok(Called::DryRun(tried)), Ok(says)) => {
                assert!(tried.would_run && tried.reason.contains(says), "{tried:?}");
            }
            (Err(refused), Err(needs)) => {
                assert_eq!(
                    refused.body.needs.as_deref(),
                    Some(needs),
                    "{name} {source}"
                );
            }
            (tried, _) => panic!("{name} {source}: {tried:?}"),
        }
    }
    assert!(cinema.played.lock().unwrap().is_empty());
    assert!(store.recent(50).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_players_of_each_source_are_listed() {
    let (service, cinema, _) = service(with(&[tv("a")]));
    let ana = who("ana", Role::Viewer);
    let listed = service.media_players(&ana).await.unwrap();
    assert_eq!(
        serde_json::to_value(&listed).unwrap(),
        json!({ "sources": [
            { "id": "films", "name": "Films", "error": null,
              "players": [{ "id": "a", "name": "The a", "product": "Test player",
                            "platform": "tizen", "controllable": true }],
              "apps": [{ "platform": "tizen", "id": "example.app" }] },
            { "id": "shelf", "name": "Shelf", "error": null, "players": [], "apps": [] },
        ] })
    );
    *cinema.down.lock().unwrap() = true;
    let listed = service.media_players(&ana).await.unwrap();
    assert_eq!(listed.sources[0].error.as_deref(), Some("gone"));
}

#[tokio::test]
async fn attempts_are_limited() {
    let (service, cinema, store) = service(with(&[tv("a")]));
    let service = service.with_action_limit(ActionLimit {
        burst: 1,
        window: Duration::from_secs(60),
    });
    let ana = who("ana", Role::Viewer);
    let ask = || service.media_watch(&ana, Some("d1"), "films", here(Some("a")));
    ask().await.unwrap();
    for _ in 0..2 {
        assert!(matches!(
            ask().await,
            Err(WatchError::Action(ActionError::TooMany { .. }))
        ));
    }
    assert_eq!(cinema.played.lock().unwrap().len(), 1);
    // The first one over is written down, the next ones are not.
    assert_eq!(store.recent(50).await.unwrap().len(), 3);
}

#[test]
fn only_the_newest_watches_are_kept() {
    let watches = Watches::default();
    let ids: Vec<String> = (0..=KEPT_MAX)
        .map(|n| {
            watches
                .add("ana", None, format!("player films {n}"))
                .unwrap()
        })
        .collect();
    assert!(watches.get(&ids[0]).is_none());
    assert!(ids[1..].iter().all(|id| watches.get(id).is_some()));
}

#[tokio::test]
async fn the_catalogue_action_follows_the_watch_to_its_end() {
    let (service, cinema, store) = service(Cinema {
        later: Mutex::new(Some((3, vec![tv("a")]))),
        ..Cinema::default()
    });
    let operator = who("op", Role::Operator);
    let call = |asker: Asker, player: &str| {
        let arguments =
            json!({ "source": "films", "item": "812", "player": player, "resume": false });
        let request = CallRequest {
            arguments: arguments.as_object().unwrap().clone(),
            dry_run: false,
        };
        let service = &service;
        async move {
            service
                .call(
                    &asker,
                    crate::actions::catalog::MEDIA_WATCH,
                    request,
                    None,
                    "en",
                )
                .await
        }
    };
    assert!(service
        .catalog()
        .await
        .iter()
        .any(|spec| spec.id == "media_watch"));
    let refused = call(who("ana", Role::Viewer), "a").await.unwrap_err();
    assert_eq!(
        refused.body.kind,
        paapeos_core::api::actions::ErrorKind::Forbidden
    );
    for (player, end) in [
        ("a", OperationState::Succeeded),
        ("b", OperationState::Failed),
    ] {
        let Called::Ran(answer) = call(operator.clone(), player).await.unwrap() else {
            panic!("it ran");
        };
        assert_eq!(answer.operation.state, OperationState::Running);
        let id = answer.operation.id.0;
        let mut state = OperationState::Running;
        for _ in 0..600 {
            state = service
                .operation(operator.principal().unwrap(), &id)
                .unwrap()
                .state;
            if state != OperationState::Running {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(state, end, "{player}");
        let events = store.recent(2).await.unwrap();
        assert!(events
            .iter()
            .all(|event| event.operation.as_deref() == Some(id.as_str())));
    }
    let played = vec![("a".to_string(), "812".to_string(), false)];
    assert_eq!(*cinema.played.lock().unwrap(), played);
}
