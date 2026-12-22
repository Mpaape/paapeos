use super::*;
use crate::audit::{within, AuditContext};
use paapeos_core::comms::CommsSettings;
use paapeos_core::model::{AuditVia, Role};
use paapeos_store::MemoryStore;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const FILE: &str = r#"
[server]
default_lang = "es"

[[services]]
id = "films"
adapter = "plex"
url = "http://192.0.2.20:32400"
token_file = "/etc/paapeos/plex.token"
"#;

/// Builds nothing; refuses a merged table whose `server.title` is
/// `"broken"`, and records what was swapped in.
#[derive(Default)]
struct Fake {
    swapped: Arc<Mutex<Vec<toml::Table>>>,
    prepared: AtomicUsize,
    refuse: Mutex<Option<String>>,
}

struct Ready {
    merged: toml::Table,
    swapped: Arc<Mutex<Vec<toml::Table>>>,
}

#[async_trait]
impl Prepared for Ready {
    fn notes(&self) -> Vec<String> {
        Vec::new()
    }
    async fn swap(self: Box<Self>) {
        self.swapped.lock().unwrap().push(self.merged);
    }
}

#[async_trait]
impl Apply for Fake {
    async fn prepare(&self, merged: &toml::Table) -> Result<Box<dyn Prepared>, String> {
        self.prepared.fetch_add(1, Ordering::SeqCst);
        if let Some(why) = self.refuse.lock().unwrap().clone() {
            return Err(why);
        }
        if let Some(comms) = merged.get("comms") {
            let comms: CommsSettings = comms.clone().try_into().map_err(|e| e.to_string())?;
            comms.validate()?;
        }
        Ok(Box::new(Ready {
            merged: merged.clone(),
            swapped: self.swapped.clone(),
        }))
    }
    async fn probe(&self, merged: &toml::Table, id: &str) -> Result<Probe, String> {
        service_in(merged, id).ok_or("no such service")?;
        Ok(Probe {
            health: Health::Up,
            detail: None,
        })
    }
}

fn operator() -> Principal {
    Principal {
        name: "ops".into(),
        role: Role::Operator,
    }
}

fn setup(policy: Policy) -> (Settings, Arc<MemoryStore>, Arc<Fake>) {
    setup_with(FILE, policy)
}

fn setup_with(file: &str, policy: Policy) -> (Settings, Arc<MemoryStore>, Arc<Fake>) {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::default());
    let settings = Settings::new(
        store.clone(),
        store.clone(),
        toml::from_str(file).unwrap(),
        policy,
        fake.clone(),
        Version::empty(),
        None,
    );
    (settings, store, fake)
}

fn lang(code: &str) -> Edit {
    Edit::Interface {
        default_lang: Some(code.into()),
        theme: None,
        shell: None,
        sections: BTreeMap::new(),
    }
}

#[tokio::test]
async fn a_save_is_checked_written_applied_and_audited_with_old_and_new() {
    let (settings, store, fake) = setup(Policy::default());
    let saved = settings
        .save(&operator(), 0, lang("pt"), false)
        .await
        .unwrap();
    assert_eq!(saved.version, 1);
    assert_eq!(saved.changes[0].key, "server.default_lang");
    assert_eq!(fake.swapped.lock().unwrap().len(), 1);
    // Kept: a new instance reads it back.
    let loaded = load(store.as_ref()).await.unwrap();
    assert_eq!(loaded.version, 1);
    assert_eq!(loaded.overlay.default_lang.as_deref(), Some("pt"));
    let events = store.recent(10).await.unwrap();
    let change = events
        .iter()
        .find(|e| e.outcome == AuditOutcome::Succeeded)
        .unwrap();
    assert_eq!(change.action, CHANGE_ACTION);
    assert_eq!(change.target, "server.default_lang: \"es\" -> \"pt\"");
    assert!(events.iter().any(|e| e.outcome == AuditOutcome::Requested));
    assert_eq!(settings.history().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_save_on_an_older_version_is_refused_and_nothing_is_written() {
    let (settings, store, fake) = setup(Policy::default());
    settings
        .save(&operator(), 0, lang("pt"), false)
        .await
        .unwrap();
    let late = settings.save(&operator(), 0, lang("en"), false).await;
    assert_eq!(late, Err(SettingsError::Conflict { current: 1 }));
    assert_eq!(load(store.as_ref()).await.unwrap().version, 1);
    assert_eq!(fake.swapped.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn concurrent_saves_on_one_version_let_one_through() {
    let (settings, _store, _fake) = setup(Policy::default());
    let op = operator();
    let (a, b) = tokio::join!(
        settings.save(&op, 0, lang("pt"), false),
        settings.save(&op, 0, lang("en"), false)
    );
    assert!(a.is_ok() != b.is_ok(), "{a:?} {b:?}");
}

#[tokio::test]
async fn a_dry_run_checks_builds_and_tries_but_writes_nothing() {
    let (settings, store, fake) = setup(Policy::default());
    let request = ServiceRequest {
        id: "metrics".into(),
        adapter: Some("prometheus".into()),
        url: Some("http://192.0.2.10:9090".into()),
        ..ServiceRequest::default()
    };
    let tried = settings
        .save(&operator(), 0, Edit::Service(request), true)
        .await
        .unwrap();
    assert!(tried.dry_run);
    assert_eq!(tried.probe.unwrap().health, Health::Up);
    assert_eq!(tried.changes[0].key, "services.metrics");
    assert_eq!(fake.prepared.load(Ordering::SeqCst), 1);
    assert!(fake.swapped.lock().unwrap().is_empty());
    assert_eq!(load(store.as_ref()).await.unwrap().version, 0);
    assert!(
        store.recent(10).await.unwrap().is_empty(),
        "a dry run is not audited"
    );
}

#[tokio::test]
async fn a_result_that_fails_to_build_changes_nothing() {
    let (settings, store, fake) = setup(Policy::default());
    *fake.refuse.lock().unwrap() = Some("services[1].url: unreachable scheme".into());
    let refused = settings.save(&operator(), 0, lang("pt"), false).await;
    assert!(matches!(refused, Err(SettingsError::Invalid(ref why)) if why.contains("services[1]")));
    assert!(fake.swapped.lock().unwrap().is_empty());
    assert_eq!(load(store.as_ref()).await.unwrap().version, 0);
    assert_eq!(settings.current().version, 0);
}

#[tokio::test]
async fn viewers_programs_and_a_closed_policy_are_refused() {
    let (settings, _store, _fake) = setup(Policy::default());
    let viewer = Principal {
        name: "reader".into(),
        role: Role::Viewer,
    };
    assert!(matches!(
        settings.save(&viewer, 0, lang("pt"), false).await,
        Err(SettingsError::Forbidden(_))
    ));
    let agent = Principal {
        name: "helper".into(),
        role: Role::Operator,
    };
    let as_agent = AuditContext::new(AuditVia::Mcp, None).with_kind(Some(ActorKind::Agent));
    let refused = within(
        as_agent.clone(),
        settings.save(&agent, 0, lang("pt"), false),
    )
    .await;
    assert!(
        matches!(refused, Err(SettingsError::Forbidden(_))),
        "{refused:?}"
    );
    // A client a person approved acts for that person.
    let as_client = AuditContext::new(AuditVia::Api, None).with_kind(Some(ActorKind::Client));
    assert!(
        within(as_client, settings.save(&agent, 0, lang("pt"), false))
            .await
            .is_ok()
    );
    // Granted by name in the file.
    let (granted, _store, _fake) = setup(Policy {
        agents: vec!["helper".into()],
        ..Policy::default()
    });
    assert!(within(as_agent, granted.save(&agent, 0, lang("pt"), false))
        .await
        .is_ok());
    let (closed, _store, _fake) = setup(Policy {
        enabled: false,
        ..Policy::default()
    });
    assert_eq!(
        closed.save(&operator(), 0, lang("pt"), false).await,
        Err(SettingsError::Off)
    );
}

#[tokio::test]
async fn moving_a_service_with_a_credential_needs_it_given_again() {
    let (settings, _store, _fake) = setup(Policy::default());
    let moved = ServiceRequest {
        id: "films".into(),
        url: Some("http://192.0.2.99:32400".into()),
        ..ServiceRequest::default()
    };
    let refused = settings
        .save(&operator(), 0, Edit::Service(moved.clone()), false)
        .await;
    assert!(
        matches!(refused, Err(SettingsError::Refused(ref r)) if r.field == "token_file"),
        "{refused:?}"
    );
    // The file's own reference, given again on purpose: allowed.
    let again = ServiceRequest {
        token_file: Some("/etc/paapeos/plex.token".into()),
        ..moved.clone()
    };
    settings
        .save(&operator(), 0, Edit::Service(again), false)
        .await
        .unwrap();
    // Another file, outside any allowed directory: refused.
    let elsewhere = ServiceRequest {
        token_file: Some("/etc/shadow".into()),
        ..moved
    };
    let refused = settings
        .save(&operator(), 1, Edit::Service(elsewhere), false)
        .await;
    assert!(matches!(refused, Err(SettingsError::Refused(ref r)) if r.field == "token_file"));
}

#[tokio::test]
async fn back_to_the_file_disable_remove_and_restore() {
    let (settings, _store, fake) = setup(Policy::default());
    let op = operator();
    settings.save(&op, 0, lang("pt"), false).await.unwrap();
    settings
        .save(
            &op,
            1,
            Edit::Reset {
                key: "server.default_lang".into(),
            },
            false,
        )
        .await
        .unwrap();
    assert!(settings.current().overlay.is_empty());
    let last = fake.swapped.lock().unwrap().last().cloned().unwrap();
    assert_eq!(last["server"]["default_lang"].as_str(), Some("es"));
    // Disable the file's service, then take it back.
    settings
        .save(
            &op,
            2,
            Edit::Disable {
                id: "films".into(),
                disabled: true,
            },
            false,
        )
        .await
        .unwrap();
    assert!(service_in(&settings.merged(), "films").is_none());
    assert!(matches!(
        settings
            .save(&op, 3, Edit::Remove { id: "films".into() }, false)
            .await,
        Err(SettingsError::Refused(_))
    ));
    settings
        .save(
            &op,
            3,
            Edit::Disable {
                id: "films".into(),
                disabled: false,
            },
            false,
        )
        .await
        .unwrap();
    assert!(settings.current().overlay.services.is_empty());
    // Go back to version 1.
    settings
        .save(&op, 4, Edit::Restore { version: 1 }, false)
        .await
        .unwrap();
    assert_eq!(settings.current().version, 5);
    assert_eq!(
        settings.current().overlay.default_lang.as_deref(),
        Some("pt")
    );
    let history = settings.history().await.unwrap();
    assert_eq!(history.len(), 5);
    assert_eq!(history[0].version, 5);
    // Nothing to change.
    assert!(matches!(
        settings.save(&op, 5, lang("pt"), false).await,
        Err(SettingsError::Invalid(_))
    ));
}

#[tokio::test]
async fn reset_saves_an_empty_overlay_and_keeps_the_history() {
    let (settings, store, _fake) = setup(Policy::default());
    settings
        .save(&operator(), 0, lang("pt"), false)
        .await
        .unwrap();
    assert_eq!(reset(store.as_ref(), "paaped").await.unwrap(), Some(2));
    let current = load(store.as_ref()).await.unwrap();
    assert!(current.overlay.is_empty());
    assert_eq!(reset(store.as_ref(), "paaped").await.unwrap(), None);
    assert_eq!(store.keys(HISTORY_PREFIX).await.unwrap().len(), 2);
    // An unreadable record is replaced too.
    store.put(CURRENT_KEY, b"{not json".to_vec()).await.unwrap();
    assert!(load(store.as_ref()).await.is_err());
    assert_eq!(reset(store.as_ref(), "paaped").await.unwrap(), Some(3));
    assert!(load(store.as_ref()).await.unwrap().overlay.is_empty());
}

const HOUSE: &str = r#"
[[auth.tokens]]
name = "ops"
role = "operator"
sha256 = "0000000000000000000000000000000000000000000000000000000000000000"

[[services]]
id = "mail"
adapter = "matrix"
url = "https://matrix.example.org"

[[sections]]
id = "money"
[sections.readers]
people = ["ops"]
"#;

fn house() -> (Settings, Arc<MemoryStore>) {
    let store = Arc::new(MemoryStore::default());
    let settings = Settings::new(
        store.clone(),
        store.clone(),
        toml::from_str(HOUSE).unwrap(),
        Policy::default(),
        Arc::new(Fake::default()),
        Version::empty(),
        None,
    );
    (settings, store)
}

fn add(name: &str, role: Role) -> Edit {
    Edit::Person {
        name: name.into(),
        display: None,
        role: Some(role),
        sees: None,
        new: true,
    }
}

fn set_role(name: &str, role: Role) -> Edit {
    Edit::Person {
        name: name.into(),
        display: None,
        role: Some(role),
        sees: None,
        new: false,
    }
}

fn roster(settings: &Settings) -> Roster {
    Roster::from_table(&settings.merged()).unwrap()
}

#[tokio::test]
async fn a_name_given_again_or_brought_back_is_never_a_generation_of_before() {
    let (settings, _store) = house();
    let ops = operator();
    let generation = |settings: &Settings| roster(settings).generation("ana");
    settings
        .save(&ops, 0, add("ana", Role::Member), false)
        .await
        .unwrap();
    let first = generation(&settings).unwrap();
    assert_ne!(
        first, 0,
        "a person added here has a generation of their own"
    );
    settings
        .save(&ops, 1, Edit::RemovePerson { name: "ana".into() }, false)
        .await
        .unwrap();
    // Given again, with nothing between: another person.
    settings
        .save(&ops, 2, add("ana", Role::Member), false)
        .await
        .unwrap();
    let second = generation(&settings).unwrap();
    assert_ne!(second, first);
    // Going back to when the first was there keeps the one there now,
    // which then changes nothing.
    let same = settings
        .save(&ops, 3, Edit::Restore { version: 1 }, false)
        .await;
    assert!(matches!(same, Err(SettingsError::Invalid(_))), "{same:?}");
    assert_eq!(generation(&settings), Some(second));
    // Removed, then brought back by the history: a new generation again.
    settings
        .save(&ops, 3, Edit::RemovePerson { name: "ana".into() }, false)
        .await
        .unwrap();
    settings
        .save(&ops, 4, Edit::Restore { version: 1 }, false)
        .await
        .unwrap();
    let third = generation(&settings).unwrap();
    assert!(![0, first, second].contains(&third), "{third}");
}

#[tokio::test]
async fn a_person_is_added_renamed_given_a_role_and_removed_and_each_step_is_audited() {
    let (settings, store) = house();
    let ops = operator();
    let dry = settings
        .save(&ops, 0, add("ana", Role::Member), true)
        .await
        .unwrap();
    assert!(dry.dry_run);
    assert_eq!(dry.changes[0].key, "people.ana");
    assert!(
        roster(&settings).get("ana").is_none(),
        "a dry run adds nobody"
    );
    settings
        .save(&ops, 0, add("ana", Role::Member), false)
        .await
        .unwrap();
    assert_eq!(roster(&settings).role("ana"), Some(Role::Member));
    let taken = settings
        .save(&ops, 1, add("ana", Role::Viewer), false)
        .await;
    assert!(matches!(taken, Err(SettingsError::Refused(_))), "{taken:?}");
    settings
        .save(
            &ops,
            1,
            Edit::Person {
                name: "ana".into(),
                display: Some("Ana Souza".into()),
                role: None,
                sees: Some(vec!["money".into()]),
                new: false,
            },
            false,
        )
        .await
        .unwrap();
    let ana = roster(&settings).get("ana").cloned().unwrap();
    assert_eq!(ana.shown(), "Ana Souza");
    assert_eq!(ana.sees, vec!["money".to_string()]);
    settings
        .save(&ops, 2, set_role("ana", Role::Viewer), false)
        .await
        .unwrap();
    assert_eq!(roster(&settings).role("ana"), Some(Role::Viewer));
    settings
        .save(&ops, 3, Edit::RemovePerson { name: "ana".into() }, false)
        .await
        .unwrap();
    assert!(roster(&settings).get("ana").is_none());
    assert_eq!(
        paapeos_core::roster::readers_lists(&settings.merged()),
        vec![("money".to_string(), vec!["ops".to_string()])]
    );
    let targets: Vec<String> = store
        .recent(100)
        .await
        .unwrap()
        .into_iter()
        .filter(|e| e.outcome == AuditOutcome::Succeeded)
        .map(|e| e.target)
        .collect();
    assert!(targets
        .iter()
        .any(|t| t.starts_with("people.ana: (not set) -> ")));
    assert!(targets
        .iter()
        .any(|t| t.starts_with("people.ana: ") && t.ends_with("-> (not set)")));
    // Undone from the history: the person is back.
    settings
        .save(&ops, 4, Edit::Restore { version: 3 }, false)
        .await
        .unwrap();
    assert_eq!(roster(&settings).role("ana"), Some(Role::Viewer));
}

#[tokio::test]
async fn the_server_is_never_left_without_an_operator() {
    let (settings, audit) = house();
    let ops = operator();
    // The only operator cannot remove themselves, nor give up their role.
    for edit in [
        Edit::RemovePerson { name: "ops".into() },
        set_role("ops", Role::Viewer),
    ] {
        let refused = settings.save(&ops, 0, edit.clone(), false).await;
        match refused {
            Err(SettingsError::Refused(refusal)) => {
                assert!(refusal.message.contains("only operator"), "{refusal:?}")
            }
            other => panic!("{edit:?}: {other:?}"),
        }
        // Not even as a dry run.
        assert!(settings.save(&ops, 0, edit, true).await.is_err());
    }
    assert_eq!(roster(&settings).role("ops"), Some(Role::Operator));
    // A newly declared operator has no way to sign in yet.
    settings
        .save(&ops, 0, add("bea", Role::Operator), false)
        .await
        .unwrap();
    assert!(settings
        .save(&ops, 1, Edit::RemovePerson { name: "ops".into() }, false)
        .await
        .is_err());
    assert!(settings
        .save(&ops, 1, set_role("ops", Role::Member), false)
        .await
        .is_err());
    assert!(audit.recent(100).await.unwrap().iter().any(|event| {
        event.action == CHANGE_ACTION && matches!(event.outcome, AuditOutcome::Refused(_))
    }));
}

#[tokio::test]
async fn an_operator_not_in_the_roster_still_cannot_empty_it_of_operators() {
    let (settings, _) = house();
    let program = Principal {
        name: "sso-1234".into(),
        role: Role::Operator,
    };
    let refused = settings
        .save(
            &program,
            0,
            Edit::RemovePerson { name: "ops".into() },
            false,
        )
        .await;
    match refused {
        Err(SettingsError::Refused(refusal)) => {
            assert!(refusal.message.contains("no operator"), "{refusal:?}")
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_person_is_linked_to_an_account_and_unlinked() {
    let (settings, _) = house();
    let ops = operator();
    settings
        .save(&ops, 0, add("ana", Role::Member), false)
        .await
        .unwrap();
    let link = |linked| Edit::Link {
        person: "ana".into(),
        service: "mail".into(),
        how: LinkKind::Owner,
        linked,
    };
    settings.save(&ops, 1, link(true), false).await.unwrap();
    let mail = service_in(&settings.merged(), "mail").unwrap();
    assert_eq!(
        mail.options.get("person").and_then(toml::Value::as_str),
        Some("ana")
    );
    settings
        .save(
            &ops,
            2,
            Edit::Link {
                person: "ana".into(),
                service: "mail".into(),
                how: LinkKind::Reader,
                linked: true,
            },
            false,
        )
        .await
        .unwrap();
    settings.save(&ops, 3, link(false), false).await.unwrap();
    let mail = service_in(&settings.merged(), "mail").unwrap();
    assert!(mail.options.get("person").is_none());
    assert_eq!(
        mail.options
            .get("readers")
            .and_then(toml::Value::as_array)
            .map(Vec::len),
        Some(1)
    );
    let nobody = settings
        .save(
            &ops,
            4,
            Edit::Link {
                person: "zoe".into(),
                service: "mail".into(),
                how: LinkKind::Owner,
                linked: true,
            },
            false,
        )
        .await;
    assert!(matches!(nobody, Err(SettingsError::NotFound(_))));
    // Removing ana takes her out of the account too; it named nobody
    // else, so it leaves with her.
    settings
        .save(&ops, 4, Edit::RemovePerson { name: "ana".into() }, false)
        .await
        .unwrap();
    assert!(service_in(&settings.merged(), "mail").is_none());
    settings
        .save(&ops, 5, add("ana", Role::Member), false)
        .await
        .unwrap();
    assert!(
        service_in(&settings.merged(), "mail").is_none(),
        "the old account cannot return for a new person"
    );
}

#[tokio::test]
async fn a_recycled_name_loses_file_accounts_and_sections() {
    let (mut settings, _) = house();
    settings.file = toml::from_str(&HOUSE.replace("[sections.readers]\npeople = [\"ops\"]", "[sections.readers]\npeople = [\"ops\", \"ana\"]").replace("[[sections]]", "[services.options]\nperson = \"ana\"\n\n[people.ana]\nrole = \"member\"\n\n[[sections]]")).unwrap();
    assert_eq!(roster(&settings).get("ana").unwrap().sees, vec!["money"]);
    assert!(service_in(&settings.merged(), "mail").is_some());
    settings
        .save(
            &operator(),
            0,
            Edit::RemovePerson { name: "ana".into() },
            false,
        )
        .await
        .unwrap();
    settings
        .save(&operator(), 1, add("ana", Role::Member), false)
        .await
        .unwrap();
    assert!(service_in(&settings.merged(), "mail").is_none());
    assert!(roster(&settings).get("ana").unwrap().sees.is_empty());
    // Even when a broken non-roster overlay is discarded, the file's old link is not revived.
    let people_only = Overlay {
        people: settings.current().overlay.people,
        ..Default::default()
    };
    let fallback = merge(&settings.file, &people_only).unwrap();
    assert!(service_in(&fallback, "mail").is_none());
}

#[tokio::test]
async fn role_changes_and_history_advance_access_without_replacing_identity() {
    let (settings, _) = house();
    settings
        .save(&operator(), 0, add("ana", Role::Operator), false)
        .await
        .unwrap();
    let identity = roster(&settings).generation("ana");
    let first = roster(&settings).access_generation("ana");
    settings
        .save(&operator(), 1, set_role("ana", Role::Viewer), false)
        .await
        .unwrap();
    let downgraded = roster(&settings).access_generation("ana");
    assert_ne!(first, downgraded);
    assert_eq!(roster(&settings).generation("ana"), identity);
    settings
        .save(&operator(), 2, Edit::Restore { version: 1 }, false)
        .await
        .unwrap();
    let restored = roster(&settings).access_generation("ana");
    assert_ne!(restored, first);
    assert_ne!(restored, downgraded);
    assert_eq!(roster(&settings).generation("ana"), identity);
}

#[tokio::test]
async fn a_person_cannot_take_a_reserved_name() {
    let (settings, store) = house();
    for key in ["credential-names/hermes", "sso/names/provider/alex"] {
        store.put(key, b"reserved".to_vec()).await.unwrap();
        let name = key.rsplit('/').next().unwrap();
        assert!(settings
            .save(&operator(), 0, add(name, Role::Member), false)
            .await
            .is_err());
    }
}

#[test]
fn a_route_is_added_replaced_and_removed_by_its_number() {
    let file: toml::Table =
        toml::from_str("[comms]\nenabled = true\n[[comms.routes]]\nchannels = [\"mail\"]\n")
            .unwrap();
    let route = |channel: &str| Route {
        kinds: Vec::new(),
        min_priority: paapeos_core::comms::Priority::Low,
        channels: vec![channel.into()],
        digest: false,
    };
    let channels = |index, change| {
        edited_routes(&file, index, change).map(|routes| {
            routes
                .into_iter()
                .flat_map(|route| route.channels)
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(channels(None, Some(route("b"))).unwrap(), ["mail", "b"]);
    assert_eq!(channels(Some(1), Some(route("b"))).unwrap(), ["b"]);
    assert!(channels(Some(1), None).unwrap().is_empty());
    for index in [0, 2] {
        assert!(matches!(
            channels(Some(index), None),
            Err(SettingsError::NotFound(_))
        ));
    }
    assert!(channels(None, None).is_err());
    let off = toml::from_str("[comms]\n").unwrap();
    assert!(edited_routes(&off, None, Some(route("b"))).is_err());
}

#[tokio::test]
async fn routes_are_added_changed_removed_and_undone() {
    let file = "[comms]\nenabled = true\n[comms.channels.mail]\nadapter = \"email\"\n\
                [comms.channels.inbox]\nadapter = \"centre\"\n\
                [[comms.routes]]\nchannels = [\"mail\"]\n";
    let (settings, _store, fake) = setup_with(file, Policy::default());
    let edit = |index, channel: Option<&str>| Edit::Routes {
        index,
        route: channel.map(|channel| Route {
            kinds: Vec::new(),
            min_priority: paapeos_core::comms::Priority::Low,
            channels: vec![channel.into()],
            digest: false,
        }),
    };
    let channels = || -> Vec<String> {
        let comms: CommsSettings = settings.merged()["comms"].clone().try_into().unwrap();
        comms.routes.into_iter().flat_map(|r| r.channels).collect()
    };
    let owner = operator();
    let save = |version, change| settings.save(&owner, version, change, false);

    let tried = settings
        .save(&owner, 0, edit(None, Some("inbox")), true)
        .await
        .unwrap();
    assert_eq!(tried.changes[0].key, "comms.routes");
    assert!(fake.swapped.lock().unwrap().is_empty());
    assert_eq!(channels(), ["mail"]);

    let unknown = save(0, edit(None, Some("pager"))).await;
    assert!(matches!(unknown, Err(SettingsError::Invalid(why)) if why.contains("pager")));

    save(0, edit(None, Some("inbox"))).await.unwrap();
    assert_eq!(channels(), ["mail", "inbox"]);
    save(1, edit(Some(1), Some("inbox"))).await.unwrap();
    assert_eq!(channels(), ["inbox", "inbox"]);
    save(2, edit(Some(2), None)).await.unwrap();
    assert_eq!(channels(), ["inbox"]);
    save(3, Edit::Restore { version: 1 }).await.unwrap();
    assert_eq!(channels(), ["mail", "inbox"]);
    let reset = Edit::Reset {
        key: "comms.routes".into(),
    };
    save(4, reset).await.unwrap();
    assert_eq!(channels(), ["mail"]);
}
