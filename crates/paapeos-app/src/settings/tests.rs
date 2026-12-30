use super::*;
use crate::audit::{within, AuditContext};
use paapeos_core::comms::CommsSettings;
use paapeos_core::model::{AuditVia, Role};
use paapeos_store::MemoryStore;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

mod fit;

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
    /// Who signs in alone with what the settings do not say.
    alone: Mutex<Vec<String>>,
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
    fn signs_in_alone(&self, person: &Person) -> bool {
        self.alone.lock().unwrap().contains(&person.name)
    }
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
    /// As a start does, for an adapter this build does not have.
    fn check(&self, merged: &toml::Table) -> Result<(), String> {
        let gone = |id: &str| {
            service_in(merged, id).is_some_and(|service| service.adapter == "gone")
        };
        match ["films", "shared"].into_iter().find(|id| gone(id)) {
            Some(id) => Err(format!("services.{id}: unknown adapter \"gone\"")),
            None => Ok(()),
        }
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
    let keys: Vec<&str> = tried.changes.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(keys, ["access.services.metrics", "services.metrics"]);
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
        accounts: None,
        new: true,
    }
}

fn set_role(name: &str, role: Role) -> Edit {
    Edit::Person {
        name: name.into(),
        display: None,
        role: Some(role),
        sees: None,
        accounts: None,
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

fn accounts(name: &str, listed: &[&str]) -> Edit {
    Edit::Person {
        name: name.into(),
        display: None,
        role: None,
        sees: None,
        accounts: Some(listed.iter().map(|one| (*one).to_string()).collect()),
        new: false,
    }
}

#[tokio::test]
async fn the_accounts_of_a_person_are_theirs_alone_also_when_history_goes_back() {
    let (settings, _store) = house();
    let ops = operator();
    let of = |settings: &Settings| roster(settings).get("ana").unwrap().accounts.clone();
    let save = |version: u64, edit: Edit| settings.save(&ops, version, edit, false);
    save(0, add("ana", Role::Member)).await.unwrap();
    let saved = save(1, accounts("ana", &[" Ana@Example.com "]))
        .await
        .unwrap();
    assert_eq!(saved.changes[0].key, "people.ana");
    assert_eq!(of(&settings), ["ana@example.com"]);
    for wrong in ["ana", "ana@example.com bo@example.com"] {
        match save(2, accounts("ana", &[wrong])).await {
            Err(SettingsError::Refused(refusal)) => assert_eq!(refusal.field, "accounts"),
            other => panic!("{wrong}: {other:?}"),
        }
    }
    // One of another person's is refused, whoever asks.
    match save(2, accounts("ops", &["ANA@example.com"])).await {
        Err(SettingsError::Invalid(why)) => {
            assert!(why.contains("people.ana.accounts"), "{why}");
        }
        other => panic!("{other:?}"),
    }
    // Removed, and somebody else is given the name.
    save(2, Edit::RemovePerson { name: "ana".into() })
        .await
        .unwrap();
    save(3, add("ana", Role::Viewer)).await.unwrap();
    assert!(of(&settings).is_empty());
    save(4, accounts("ana", &["other.ana@example.com"]))
        .await
        .unwrap();
    // Going back to when the first ana had her account does not open the
    // name to her.
    save(5, Edit::Restore { version: 2 }).await.unwrap();
    assert_eq!(of(&settings), ["other.ana@example.com"]);
    save(6, accounts("ana", &[])).await.unwrap();
    assert!(of(&settings).is_empty());
}

#[tokio::test]
async fn a_cookie_alone_lets_no_account_in_however_it_asks() {
    let (settings, _store) = house();
    let ops = operator();
    save_as(&settings, 0, add("ana", Role::Member)).await;
    save_as(&settings, 1, accounts("ana", &["ana@example.com"])).await;
    save_as(&settings, 2, accounts("ana", &[])).await;
    let alone = || AuditContext::new(AuditVia::Web, None).with_cookie_alone(true);
    let mut new = add("bo", Role::Member);
    if let Edit::Person { accounts, .. } = &mut new {
        *accounts = Some(vec!["bo@example.com".into()]);
    }
    for edit in [
        accounts("ana", &["other@example.com"]),
        new,
        Edit::Restore { version: 2 },
    ] {
        for dry_run in [true, false] {
            let asked = settings.save(&ops, 3, edit.clone(), dry_run);
            // Also from inside another context, as MCP makes one.
            let inner = async { within(AuditContext::new(AuditVia::Mcp, None), asked).await };
            let refused = within(alone(), inner).await;
            assert_eq!(refused.unwrap_err(), SettingsError::Unproven, "{edit:?}");
        }
    }
    assert_eq!(settings.current().version, 3);
    // What lets nobody in asks for nothing: a person with no account, and
    // an account taken out or kept.
    let ana = accounts("ana", &["ana@example.com"]);
    save_as(&settings, 3, ana).await;
    let mut renamed = accounts("ana", &["ana@example.com"]);
    if let Edit::Person { display, .. } = &mut renamed {
        *display = Some("Ana".into());
    }
    let allowed = [renamed, add("bo", Role::Member), accounts("ana", &[])];
    for (version, edit) in (4..).zip(allowed) {
        let asked = settings.save(&ops, version, edit.clone(), false);
        let saved = within(alone(), asked).await;
        assert!(saved.is_ok(), "{edit:?}: {saved:?}");
    }
}

fn role(name: &str, role: Role) -> Edit {
    Edit::Person {
        name: name.into(),
        display: None,
        role: Some(role),
        sees: None,
        accounts: None,
        new: false,
    }
}

/// Their password signs them in with the role they are given: a copied cookie
/// must not raise it (ADR 89).
#[tokio::test]
async fn a_role_is_raised_by_no_cookie_alone_when_its_holder_has_a_password() {
    let (settings, _store, fake) = setup_with(HOUSE, Policy::default());
    let ops = operator();
    save_as(&settings, 0, add("ana", Role::Operator)).await;
    save_as(&settings, 1, role("ana", Role::Member)).await;
    save_as(&settings, 2, add("bo", Role::Member)).await;
    fake.alone.lock().unwrap().push("ana".into());
    let alone = || AuditContext::new(AuditVia::Web, None).with_cookie_alone(true);
    for edit in [
        role("ana", Role::Viewer),
        role("ana", Role::Operator),
        Edit::Restore { version: 1 },
    ] {
        for dry_run in [true, false] {
            let asked = settings.save(&ops, 3, edit.clone(), dry_run);
            let refused = within(alone(), asked).await;
            assert_eq!(refused.unwrap_err(), SettingsError::Unproven, "{edit:?}");
        }
    }
    assert_eq!(settings.current().version, 3);
    // Whoever has none is let in by somebody, each time; and one who proved
    // who they are raises anybody.
    let asked = settings.save(&ops, 3, role("bo", Role::Viewer), false);
    within(alone(), asked).await.unwrap();
    save_as(&settings, 4, role("ana", Role::Operator)).await;
    // Less than they had asks for nothing.
    let asked = settings.save(&ops, 5, role("ana", Role::Viewer), false);
    within(alone(), asked).await.unwrap();
}

async fn save_as(settings: &Settings, version: u64, edit: Edit) {
    let saved = settings.save(&operator(), version, edit, false).await;
    saved.unwrap();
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
                accounts: None,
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

fn grants(key: &str, person: Option<&str>, may: Level) -> Edit {
    Edit::Access {
        key: key.into(),
        grant: Some(GrantChange {
            person: person.map(str::to_string),
            may,
            only: None,
        }),
        agents: None,
        audience: Audience::Viewer,
    }
}

fn new_service(id: &str, private_to: Option<&str>) -> Edit {
    Edit::Service(ServiceRequest {
        id: id.into(),
        adapter: Some("web".into()),
        url: Some("https://wiki.example.org".into()),
        private_to: private_to.map(str::to_string),
        ..ServiceRequest::default()
    })
}

/// How far the person `name` gets with the service `id`.
fn level(settings: &Settings, name: &str, id: &str) -> Option<Level> {
    let merged = settings.merged();
    let policy: AccessPolicy = merged
        .get("access")
        .map(|access| access.clone().try_into().unwrap())
        .unwrap_or_default();
    policy.validate().unwrap();
    let person = Principal {
        name: name.into(),
        role: Roster::from_table(&merged).unwrap().role(name)?,
    };
    policy.level(&Subject::person(&person), &Resource::Service(id))
}

#[tokio::test]
async fn access_is_granted_revoked_undone_and_audited() {
    const MAIL: &str = "access.services.mail";
    let (settings, store) = house();
    let ops = operator();
    let save = |version, edit| settings.save(&ops, version, edit, false);
    save(0, add("ana", Role::Member)).await.unwrap();
    save(1, add("bo", Role::Viewer)).await.unwrap();
    assert_eq!(level(&settings, "ana", "mail"), None);

    let give = grants(MAIL, Some("ana"), Level::Read);
    let dry = settings.save(&ops, 2, give.clone(), true).await.unwrap();
    assert_eq!(dry.changes[0].key, MAIL);
    assert_eq!(level(&settings, "ana", "mail"), None, "only tried");
    save(2, give).await.unwrap();
    assert_eq!(level(&settings, "ana", "mail"), Some(Level::Read));
    // The first rule keeps what the roles gave the others.
    assert_eq!(level(&settings, "ops", "mail"), Some(Level::Operate));
    assert_eq!(level(&settings, "bo", "mail"), Some(Level::Read));

    // Taken away, and it stays so when the household is let in.
    save(3, grants(MAIL, Some("bo"), Level::None))
        .await
        .unwrap();
    save(4, grants(MAIL, None, Level::Open)).await.unwrap();
    assert_eq!(level(&settings, "bo", "mail"), None);
    save(5, add("cy", Role::Member)).await.unwrap();
    assert_eq!(level(&settings, "cy", "mail"), Some(Level::Open));

    save(6, Edit::Restore { version: 3 }).await.unwrap();
    assert_eq!(level(&settings, "bo", "mail"), Some(Level::Read));
    save(7, Edit::Reset { key: MAIL.into() }).await.unwrap();
    assert!(rule_in(&settings.merged(), MAIL).is_none());

    let nobody = save(8, grants(MAIL, Some("zoe"), Level::Read)).await;
    assert!(matches!(nobody, Err(SettingsError::NotFound(_))));
    let events = store.recent(100).await.unwrap();
    assert!(events.iter().any(|event| {
        event.outcome == AuditOutcome::Succeeded
            && event
                .target
                .starts_with("access.services.mail: (not set) -> ")
            && event.target.contains("ana")
    }));
}

#[tokio::test]
async fn the_capabilities_of_a_grant_stay_when_only_its_level_changes() {
    let (settings, _) = house();
    let ops = operator();
    let change = |may, only| Edit::Access {
        key: "access.services.mail".into(),
        grant: Some(GrantChange {
            person: Some("ops".into()),
            may,
            only,
        }),
        agents: Some(true),
        audience: Audience::Viewer,
    };
    let grant = || {
        let rule = rule_in(&settings.merged(), "access.services.mail").unwrap();
        assert!(rule.agents);
        rule.people["ops"].clone()
    };
    let only = vec![Capability::Messages];
    settings
        .save(&ops, 0, change(Level::Read, Some(only.clone())), false)
        .await
        .unwrap();
    settings
        .save(&ops, 1, change(Level::Operate, None), false)
        .await
        .unwrap();
    assert_eq!(
        grant(),
        Grant {
            may: Level::Operate,
            only
        }
    );
    settings
        .save(&ops, 2, change(Level::Operate, Some(Vec::new())), false)
        .await
        .unwrap();
    assert_eq!(grant(), Grant::whole(Level::Operate));
}

#[tokio::test]
async fn a_service_added_is_private_to_who_added_it() {
    let (settings, _) = house();
    let ops = operator();
    let save = |version, edit| settings.save(&ops, version, edit, false);
    save(0, add("ana", Role::Operator)).await.unwrap();
    save(1, new_service("wiki", None)).await.unwrap();
    assert_eq!(level(&settings, "ops", "wiki"), Some(Level::Operate));
    assert_eq!(level(&settings, "ana", "wiki"), None);
    assert_eq!(
        settings.current().keys,
        ["access.services.wiki", "services.wiki"],
        "one version holds both"
    );
    // Changing it later leaves the rule alone, and cannot say whose it is.
    let mut renamed = ServiceRequest {
        id: "wiki".into(),
        name: Some("Wiki".into()),
        ..ServiceRequest::default()
    };
    save(2, Edit::Service(renamed.clone())).await.unwrap();
    assert_eq!(level(&settings, "ana", "wiki"), None);
    renamed.private_to = Some("ana".into());
    let refused = save(3, Edit::Service(renamed)).await;
    assert!(matches!(refused, Err(SettingsError::Refused(r)) if r.field == "private_to"));
    // Its rule leaves with it, whichever way it goes.
    save(3, Edit::Remove { id: "wiki".into() }).await.unwrap();
    assert!(settings.current().overlay.access.is_empty());
    save(4, new_service("wiki", Some("ana"))).await.unwrap();
    assert_eq!(level(&settings, "ana", "wiki"), Some(Level::Operate));
    assert_eq!(level(&settings, "ops", "wiki"), None);
    let reset = Edit::Reset {
        key: "services.wiki".into(),
    };
    save(5, reset).await.unwrap();
    assert!(settings.current().overlay.access.is_empty());
}

#[tokio::test]
async fn a_program_says_whose_the_service_it_adds_is() {
    let (mut settings, _) = house();
    settings.policy.agents = vec!["helper".into()];
    let add = |name: &str, kind, version, private_to| {
        let who = Principal {
            name: name.into(),
            role: Role::Operator,
        };
        let context = AuditContext::new(AuditVia::Api, None).with_kind(Some(kind));
        let settings = &settings;
        async move {
            let edit = new_service(&format!("wiki-{version}"), private_to);
            within(context, settings.save(&who, version, edit, false)).await
        }
    };
    let refused = add("helper", ActorKind::Agent, 0, None).await;
    assert!(matches!(refused, Err(SettingsError::Refused(r)) if r.field == "private_to"));
    let unknown = add("helper", ActorKind::Agent, 0, Some("zoe")).await;
    assert!(matches!(unknown, Err(SettingsError::Refused(_))));
    add("helper", ActorKind::Agent, 0, Some("ops"))
        .await
        .unwrap();
    assert_eq!(level(&settings, "ops", "wiki-0"), Some(Level::Operate));
    // A client is the person who approved it.
    add("ops/phone", ActorKind::Client, 1, None).await.unwrap();
    assert_eq!(level(&settings, "ops", "wiki-1"), Some(Level::Operate));
}

#[tokio::test]
async fn a_removed_person_s_grants_are_not_for_who_takes_the_name() {
    const FILE_RULE: &str = "\n[people.ana]\nrole = \"member\"\n\n[access.services.mail]\npeople = { ana = \"operate\" }\n";
    let (mut settings, _) = house();
    settings.file = toml::from_str(&format!("{HOUSE}{FILE_RULE}")).unwrap();
    let ops = operator();
    let save = |version, edit| settings.save(&ops, version, edit, false);
    assert_eq!(level(&settings, "ana", "mail"), Some(Level::Operate));
    save(0, new_service("wiki", None)).await.unwrap();
    let wiki = "access.services.wiki";
    save(1, grants(wiki, Some("ana"), Level::Read))
        .await
        .unwrap();
    save(2, Edit::RemovePerson { name: "ana".into() })
        .await
        .unwrap();
    assert!(!settings.current().overlay.access[wiki]
        .people
        .contains_key("ana"));
    // Somebody else with the name: neither the file's rule nor the one
    // made here is theirs, and what was private stays closed.
    save(3, add("ana", Role::Viewer)).await.unwrap();
    assert_eq!(level(&settings, "ana", "wiki"), None);
    assert_eq!(level(&settings, "ana", "mail"), None);
    assert_eq!(level(&settings, "ops", "mail"), None);
    // Nor does going back to a version of the first ana give them.
    save(4, Edit::Restore { version: 2 }).await.unwrap();
    assert_eq!(level(&settings, "ana", "wiki"), None);
    assert_eq!(level(&settings, "ana", "mail"), None);
    // What is granted to them is theirs.
    save(5, grants("access.services.mail", Some("ana"), Level::Read))
        .await
        .unwrap();
    assert_eq!(level(&settings, "ana", "mail"), Some(Level::Read));
}

#[tokio::test]
async fn an_overlay_that_is_not_applied_keeps_what_was_taken_away() {
    let (settings, _) = house();
    let ops = operator();
    settings
        .save(&ops, 0, add("bo", Role::Viewer), false)
        .await
        .unwrap();
    let close = grants("access.services.mail", Some("bo"), Level::None);
    settings.save(&ops, 1, close, false).await.unwrap();
    settings.live.write().unwrap().ignored = Some("broken".into());
    assert_eq!(level(&settings, "bo", "mail"), None);
}

// ----------------------------------- what is hidden from who changes it

/// Films, declared in the file, is ana's alone, as is a link; the wiki is
/// everybody's.
const HIDING: &str = r#"
[[services]]
id = "wiki"
adapter = "web"
url = "http://192.0.2.21"

[[apps]]
name = "Diary"
url = "http://192.0.2.22"
category = "apps"

[people.ana]
role = "member"

[access.services.films]
people = { ana = "operate" }

[access.links.diary]
people = { ana = "open" }
"#;

/// The service over `settings`, as it runs now.
fn serving(settings: &Arc<Settings>) -> Arc<Service> {
    let merged = settings.merged();
    let links = merged
        .get("apps")
        .cloned()
        .unwrap_or(toml::Value::Array(Vec::new()));
    let rules = merged
        .get("access")
        .cloned()
        .unwrap_or(toml::Value::Table(Default::default()));
    Arc::new(
        Service::new(
            Default::default(),
            links.try_into().unwrap(),
            std::time::Duration::from_secs(1),
        )
        .with_settings(settings.clone())
        .with_access(rules.try_into().unwrap()),
    )
}

/// `name`, an operator that calls as `kind`, runs the action `id`, or tries
/// it: the answer, or the refusal, as JSON.
async fn asked(
    settings: &Arc<Settings>,
    (name, kind): (&str, ActorKind),
    id: &str,
    arguments: &serde_json::Value,
    dry_run: bool,
) -> Result<serde_json::Value, serde_json::Value> {
    use paapeos_core::api::actions::CallRequest;
    use paapeos_core::people::Asker;
    let who = Principal {
        name: name.into(),
        role: Role::Operator,
    };
    let subject = match kind {
        ActorKind::Person => Subject::person(&who),
        _ => Subject::program(&who, kind, Some("ops")),
    };
    let whole = serving(settings);
    let view = Arc::new(whole.viewed(&whole.visible_to(&subject)));
    let asker = Asker::program(who.clone(), kind, None);
    let request = CallRequest {
        arguments: arguments.as_object().unwrap().clone(),
        dry_run,
    };
    let context = AuditContext::new(AuditVia::Api, None).with_kind(Some(kind));
    // Boxed: in a debug build it is large for the stack of a test.
    let call = Box::pin(view.call(&asker, id, request, None, "en"));
    match Box::pin(within(context, call)).await {
        Ok(crate::actions::Called::Ran(ran)) => {
            Ok(ran.operation.result.unwrap_or(serde_json::Value::Null))
        }
        Ok(crate::actions::Called::DryRun(tried)) => Ok(serde_json::to_value(tried).unwrap()),
        Err(error) => Err(serde_json::to_value(error.body).unwrap()),
    }
}

/// The settings of [`FILE`] and [`HIDING`] with `notes`, a service added here that is
/// ana's alone, at version 2. `helper` may change settings.
async fn hiding() -> (Arc<Settings>, Arc<MemoryStore>) {
    with_notes(&format!("{FILE}{HIDING}")).await
}

async fn with_notes(file: &str) -> (Arc<Settings>, Arc<MemoryStore>) {
    let policy = Policy {
        agents: vec!["helper".into()],
        ..Policy::default()
    };
    let (settings, store, _) = setup_with(file, policy);
    let ops = operator();
    settings.save(&ops, 0, lang("pt"), false).await.unwrap();
    let notes = ServiceRequest {
        id: "notes".into(),
        adapter: Some("web".into()),
        url: Some("http://192.0.2.23".into()),
        private_to: Some("ana".into()),
        ..ServiceRequest::default()
    };
    settings
        .save(&ops, 1, Edit::Service(notes), false)
        .await
        .unwrap();
    (Arc::new(settings), store)
}

const HELPER: (&str, ActorKind) = ("helper", ActorKind::Agent);

#[tokio::test]
async fn a_program_cannot_tell_what_is_hidden_from_it_from_what_is_not_there() {
    use serde_json::json;
    let (settings, _) = hiding().await;
    let version = 2;
    let asks = [
        ("settings_service_set", json!({"id": "ID", "name": "Mine"})),
        (
            "settings_service_set",
            json!({"id": "ID", "adapter": "web", "url": "http://192.0.2.9"}),
        ),
        (
            "settings_service_disable",
            json!({"id": "ID", "disabled": true}),
        ),
        (
            "settings_service_disable",
            json!({"id": "ID", "disabled": false}),
        ),
        ("settings_service_remove", json!({"id": "ID"})),
        ("settings_reset", json!({"key": "services.ID"})),
        ("settings_reset", json!({"key": "access.services.ID"})),
        (
            "access_set",
            json!({"kind": "service", "id": "ID", "person": "ops", "may": "operate"}),
        ),
        (
            "access_set",
            json!({"kind": "service", "id": "ID", "agents": true}),
        ),
        (
            "access_set",
            json!({"kind": "link", "id": "ID", "person": "ops", "may": "open"}),
        ),
        (
            "people_link",
            json!({"name": "ana", "service": "ID", "as": "owner"}),
        ),
    ];
    for (action, arguments) in asks {
        for dry_run in [true, false] {
            let ask = |id: &str| {
                let mut arguments: serde_json::Value =
                    serde_json::from_str(&arguments.to_string().replace("ID", id)).unwrap();
                arguments["version"] = json!(version);
                let settings = settings.clone();
                async move { asked(&settings, HELPER, action, &arguments, dry_run).await }
            };
            let absent = ask("absent").await.unwrap_err().to_string();
            let hidden: &[&str] = if arguments["kind"] == "link" {
                &["diary"]
            } else {
                &["films", "notes"]
            };
            for id in hidden {
                let hidden = ask(id).await.unwrap_err().to_string();
                assert_eq!(hidden.replace(id, "absent"), absent, "{action} {arguments}");
            }
        }
    }
    // A whole new one would be added; the name of a hidden one is not free,
    // and nothing says more than that it is not there.
    let new = json!({"id": "films", "adapter": "web", "url": "http://192.0.2.9",
        "private_to": "ana", "version": version});
    let taken = asked(&settings, HELPER, "settings_service_set", &new, false).await;
    let taken = taken.unwrap_err();
    assert_eq!(taken["kind"], "not_found", "{taken}");
    assert_eq!(taken["message"], "no service \"films\"");
    assert_eq!(settings.current().version, version, "nothing was changed");

    // What it sees it changes, and an operator in person changes it all.
    let wiki = json!({"id": "wiki", "disabled": true, "version": version});
    asked(&settings, HELPER, "settings_service_disable", &wiki, true)
        .await
        .unwrap();
    for id in ["films", "notes"] {
        let one = json!({"id": id, "disabled": true, "version": version});
        for kind in [ActorKind::Person, ActorKind::Client] {
            asked(
                &settings,
                ("ops", kind),
                "settings_service_disable",
                &one,
                true,
            )
            .await
            .unwrap();
        }
    }
}

#[tokio::test]
async fn going_back_leaves_what_is_hidden_from_who_asks_as_it_is() {
    use serde_json::json;
    // Also where the rule that went with the service was the only one, so
    // that nothing is hidden from the program now.
    let alone = format!("{FILE}\n[people.ana]\nrole = \"member\"\n");
    let (settings, _) = with_notes(&alone).await;
    let gone = Edit::Remove { id: "notes".into() };
    settings.save(&operator(), 2, gone, false).await.unwrap();
    let back = json!({"to": 2, "version": 3});
    let nothing = asked(&settings, HELPER, "settings_restore", &back, false).await;
    assert_eq!(nothing.unwrap_err()["message"], "this changes nothing");

    let (settings, _) = hiding().await;
    let back = json!({"to": 1, "version": 2});
    // To before `notes` was added: for the program that changes nothing.
    let nothing = asked(&settings, HELPER, "settings_restore", &back, false).await;
    assert_eq!(nothing.unwrap_err()["message"], "this changes nothing");
    // What it sees goes back, and that alone.
    let ops = operator();
    settings.save(&ops, 2, lang("en"), false).await.unwrap();
    let back = json!({"to": 1, "version": 3});
    let restored = asked(&settings, HELPER, "settings_restore", &back, false)
        .await
        .unwrap();
    assert_eq!(restored["changes"][0]["key"], "server.default_lang");
    assert_eq!(restored["changes"].as_array().unwrap().len(), 1);
    let overlay = settings.current().overlay;
    assert!(overlay.services.contains_key("notes"));
    assert!(overlay.access.contains_key("access.services.notes"));

    // One that is gone, and was private, does not come back for it.
    let gone = Edit::Remove { id: "notes".into() };
    settings.save(&ops, 4, gone, false).await.unwrap();
    let back = json!({"to": 4, "version": 5});
    let nothing = asked(&settings, HELPER, "settings_restore", &back, false).await;
    assert_eq!(nothing.unwrap_err()["message"], "this changes nothing");
    // An operator in person puts it all back.
    let person = ("ops", ActorKind::Person);
    asked(&settings, person, "settings_restore", &back, false)
        .await
        .unwrap();
    assert!(settings.current().overlay.services.contains_key("notes"));
}

#[tokio::test]
async fn the_text_of_a_rule_is_told_to_an_operator_person_alone() {
    use paapeos_core::model::AuditFilter;
    use paapeos_core::people::Asker;
    use serde_json::json;
    let (settings, store) = hiding().await;
    let rule = json!({"kind": "service", "id": "wiki", "person": "ana", "may": "read",
        "version": 2});
    // The answer of the change, tried or made.
    let person = ("ops", ActorKind::Person);
    let told = asked(&settings, person, "access_set", &rule, true).await;
    let told = told.unwrap().to_string();
    assert!(told.contains("access.services.wiki"), "{told}");
    assert!(told.contains("ana"), "{told}");
    for (who, dry_run) in [
        (("ops/phone", ActorKind::Client), true),
        (HELPER, true),
        (HELPER, false),
    ] {
        let told = asked(&settings, who, "access_set", &rule, dry_run).await;
        let told = told.unwrap();
        let plan = if dry_run { &told["plan"] } else { &told };
        let change = json!([{"key": "access", "old": null, "new": null}]);
        assert_eq!(plan["changes"], change, "{told}");
        assert!(!told.to_string().contains("wiki"), "{told}");
        assert!(!told.to_string().contains("ana"), "{told}");
    }

    // The same entries of the audit log, and those with the address somebody
    // signed in with (ADR 84).
    for (action, actor, target) in [
        ("sso_account_bound", "ana", "ana@example.com from 192.0.2.7"),
        ("sso_account_unlinked", "ops", "ana@example.com of ana"),
        ("sso.sign_in", "eve@example.net", "https://id.example.com"),
    ] {
        let event = AuditEvent {
            id: String::new(),
            at: time::rfc3339(1),
            actor: actor.into(),
            action: action.into(),
            target: target.into(),
            outcome: AuditOutcome::Succeeded,
            operation: None,
            via: None,
            reason: None,
        };
        store.record(event).await.unwrap();
    }
    let whole = Arc::into_inner(serving(&settings)).unwrap();
    let whole = Arc::new(whole.with_audit(store.clone()));
    let read = |name: &str, role, kind, target: Option<&str>| {
        let who = Principal {
            name: name.into(),
            role,
        };
        let filter = AuditFilter {
            target: target.map(str::to_string),
            ..AuditFilter::default()
        };
        let whole = whole.clone();
        async move {
            let subject = match kind {
                ActorKind::Person => Subject::person(&who),
                _ => Subject::program(&who, kind, Some("ops")),
            };
            let view = Arc::new(whole.viewed(&whole.visible_to(&subject)));
            let asker = Asker::program(who.clone(), kind, None);
            match view.audit_for(&asker, &filter, 100).await {
                paapeos_core::Section::Ready(events) => events,
                other => panic!("{other:?}"),
            }
        }
    };
    let all = read("ops", Role::Operator, ActorKind::Person, None).await;
    assert!(all.iter().any(|event| event.actor == "helper"
        && event.target.starts_with("access.services.wiki: ")
        && event.target.contains("ana")));
    let addresses = format!("{all:?}").matches("@example.").count();
    assert_eq!(addresses, 3, "{all:?}");
    for (name, role, kind) in [
        ("helper", Role::Operator, ActorKind::Agent),
        ("ops/phone", Role::Operator, ActorKind::Client),
        ("ana", Role::Viewer, ActorKind::Person),
    ] {
        let events = read(name, role, kind, None).await;
        let text = format!("{events:?}");
        assert!(!text.contains("access."), "{name}: {text}");
        assert!(!text.contains("operate"), "{name}: {text}");
        assert!(!text.contains('@'), "{name}: {text}");
        // Nor does asking for the key find it.
        let found = read(name, role, kind, Some("access.services")).await;
        assert!(found.is_empty(), "{name}: {found:?}");
        if name != "ana" {
            assert!(events
                .iter()
                .any(|event| event.actor == "helper" && event.target == "access"));
        }
    }
}

#[tokio::test]
async fn the_first_administrator_is_added_where_there_was_none() {
    let server = Principal {
        name: "server".into(),
        role: Role::Operator,
    };
    let (settings, store, _) = setup_with("[auth]\nmode = \"token\"\n", Policy::default());
    // Without a way in for an operator nobody is added from Settings.
    let from_settings = settings
        .admit_person(&server, "Ana Lúcia", Role::Operator, false)
        .await;
    assert!(matches!(from_settings, Err(SettingsError::Refused(_))));
    let name = settings
        .admit_person(&server, "Ana Lúcia", Role::Operator, true)
        .await
        .unwrap();
    assert_eq!(name, "ana-lucia");
    let roster = Roster::from_table(&settings.merged()).unwrap();
    let ana = roster.get(&name).unwrap();
    assert_eq!((ana.shown(), ana.role), ("Ana Lúcia", Role::Operator));
    assert_eq!(ana.generation, 1, "nobody before them held what is theirs");
    let events = store.recent(10).await.unwrap();
    assert!(events
        .iter()
        .any(|e| e.actor == "server" && e.target.contains("people.ana-lucia")));
    // Another of the name, and one whose letters no name may hold.
    // Nobody is recorded as the audit log records the server.
    for (shown, expected) in [
        ("ana lucia", "ana-lucia-2"),
        ("\u{5c71}", "user"),
        ("Server", "server-2"),
        ("anonymous", "anonymous-2"),
    ] {
        let name = settings
            .admit_person(&server, shown, Role::Member, true)
            .await
            .unwrap();
        assert_eq!(name, expected);
    }
}

/// ADR 86: a device let in today could otherwise make, as a person of the
/// roster, the administrator it may not admit, or take the owner out.
#[tokio::test]
async fn a_device_let_in_today_changes_nobodys_authority_and_still_adds_a_member() {
    let (settings, store) = house();
    let person = |name: &str, role: Option<Role>, new: bool| Edit::Person {
        name: name.into(),
        display: None,
        role,
        sees: None,
        accounts: None,
        new,
    };
    for (before, name, role) in [(0, "kim", Role::Operator), (1, "eva", Role::Viewer)] {
        let added = person(name, Some(role), true);
        settings
            .save(&operator(), before, added, false)
            .await
            .unwrap();
    }
    let today = crate::sessions::FirstDay {
        since: time::now_unix(),
    };
    let context = AuditContext::new(AuditVia::Web, None).with_first_day(Some(today));
    let member = person("ana", Some(Role::Member), true);
    let version = within(
        context.clone(),
        settings.save(&operator(), 2, member, false),
    )
    .await
    .unwrap()
    .version;
    for edit in [
        person("bo", Some(Role::Operator), true),
        person("bo", Some(Role::Viewer), true),
        person("ana", Some(Role::Operator), false),
        person("eva", Some(Role::Member), false),
        Edit::RemovePerson { name: "eva".into() },
        Edit::Reset {
            key: "people.eva".into(),
        },
        Edit::Restore { version: 1 },
    ] {
        let told = format!("{edit:?}");
        let refused = within(
            context.clone(),
            settings.save(&operator(), version, edit, false),
        )
        .await;
        assert!(
            matches!(&refused, Err(SettingsError::Forbidden(why)) if why.contains("added today")),
            "{told}: {refused:?}"
        );
    }
    let eva = operator();
    let as_reader = settings.admit_person(&eva, "Bo", Role::Viewer, false);
    let as_reader = within(context, as_reader).await;
    assert!(matches!(as_reader, Err(SettingsError::Forbidden(_))));
    assert_eq!(load(store.as_ref()).await.unwrap().version, version);
    // Another device of theirs does it, and undoing takes out who was added.
    settings.remove_admitted(&operator(), "ana").await.unwrap();
    let roster = Roster::from_table(&settings.merged()).unwrap();
    assert!(roster.get("ana").is_none() && roster.get("eva").is_some());
}
