//! Settings that do not fit the file any more, and what the file gives by
//! name to a user made here.

use super::*;

const SHARED: &str = r#"
[[auth.tokens]]
name = "ops"
role = "operator"
sha256 = "00"

[[services]]
id = "shared"
adapter = "folder"
[services.options]
path = "/srv/shared"
readers = ["ana", "ops"]
writers = { ana = ["all"] }

[[services]]
id = "films"
adapter = "plex"
url = "http://192.0.2.20:32400"

[access.services.films]
people = { ana = "read", ops = "operate" }
"#;

fn change(adapter: &str) -> ServiceChange {
    ServiceChange {
        entry: Some(ServiceEntry {
            id: "films".into(),
            adapter: adapter.into(),
            ..ServiceEntry::default()
        }),
        disabled: false,
    }
}

/// The use cases of a server that starts on `file` with `saved`.
pub(super) fn started(file: &str, saved: Overlay) -> Settings {
    let table: toml::Table = toml::from_str(file).unwrap();
    let fake = Arc::new(Fake::default());
    let settled = settings::settle(&table, &saved, &|merged| fake.check(merged)).unwrap();
    let store = Arc::new(MemoryStore::default());
    let version = Version {
        version: 3,
        overlay: saved,
        ..Version::empty()
    };
    Settings::new(
        store.clone(),
        store,
        table,
        Policy::default(),
        fake,
        version,
        None,
    )
    .with_settled(settled)
}

fn left(settings: &Settings) -> Vec<String> {
    let all = settings.left_out().into_iter();
    all.map(|one| one.key).collect()
}

#[tokio::test]
async fn one_setting_to_repair_keeps_no_other_from_being_changed() {
    let mut saved = Overlay::default();
    saved.services.insert("films".into(), change("gone"));
    let settings = started(SHARED, saved);
    let ops = operator();
    assert_eq!(left(&settings), ["services.films"]);
    assert_eq!(level(&settings, "ops", "films"), None, "closed to all");

    settings.save(&ops, 3, lang("pt"), false).await.unwrap();
    assert_eq!(left(&settings), ["services.films"], "still to repair");
    assert_eq!(level(&settings, "ops", "films"), None);
    let overlay = settings.current().overlay;
    assert_eq!(overlay.services["films"], change("gone"), "kept as saved");
    assert!(overlay.access.is_empty(), "what closes it is not saved");

    // Nobody is let in to what is closed.
    let grant = grants("access.services.films", Some("ops"), Level::Read);
    let refused = settings.save(&ops, 4, grant, false).await.unwrap_err();
    assert!(refused.to_string().contains("services.films is closed"));
    // Nor is another mistake taken.
    let wrong = Edit::Person {
        name: "ops".into(),
        display: None,
        role: None,
        sees: Some(vec!["nowhere".into()]),
        accounts: None,
        new: false,
    };
    let refused = settings.save(&ops, 4, wrong, false).await.unwrap_err();
    assert!(refused.to_string().contains("nowhere"), "{refused}");

    let back = Edit::Reset {
        key: "services.films".into(),
    };
    settings.save(&ops, 4, back, false).await.unwrap();
    assert!(left(&settings).is_empty());
    assert_eq!(level(&settings, "ops", "films"), Some(Level::Operate));
}

#[tokio::test]
async fn what_the_file_dropped_can_be_forgotten_though_it_changes_nothing() {
    let mut saved = Overlay::default();
    for id in ["one", "two"] {
        let ghost = ServiceChange {
            entry: None,
            disabled: true,
        };
        saved.services.insert(id.into(), ghost);
    }
    let settings = started(SHARED, saved);
    for (version, id) in [(3, "one"), (4, "two")] {
        let reset = Edit::Reset {
            key: service_key(id),
        };
        let done = settings.save(&operator(), version, reset, false).await;
        assert_eq!(done.unwrap().changes[0].key, service_key(id));
    }
    assert!(left(&settings).is_empty());
    assert!(settings.current().overlay.is_empty());
}

#[tokio::test]
async fn a_name_of_the_file_gives_a_user_made_here_nothing_until_it_is_said() {
    let settings = started(SHARED, Overlay::default());
    let ops = operator();
    settings
        .save(&ops, 3, add("ana", Role::Member), false)
        .await
        .unwrap();
    let keys = |settings: &Settings| -> Vec<String> {
        let all = settings.named_in_file().into_iter();
        all.map(|one| one.key).collect()
    };
    assert_eq!(
        keys(&settings),
        ["access.services.films", "services.shared"]
    );
    assert_eq!(level(&settings, "ana", "films"), None);

    let give = |key: Option<&str>| Edit::FromFile {
        person: "ana".into(),
        key: key.map(str::to_string),
    };
    let unknown = settings
        .save(&ops, 4, give(Some("services.films")), false)
        .await;
    assert!(matches!(unknown, Err(SettingsError::NotFound(_))));
    settings.save(&ops, 4, give(None), false).await.unwrap();
    assert!(keys(&settings).is_empty());
    assert_eq!(level(&settings, "ana", "films"), Some(Level::Read));
    assert_eq!(level(&settings, "ops", "films"), Some(Level::Operate));
    let options = |settings: &Settings| {
        let merged = settings.merged();
        service_in(&merged, "shared").unwrap().options
    };
    assert!(options(&settings)["writers"].get("ana").is_some());

    // Unlinking takes what they may change with it, and the file is told of
    // again.
    let unlink = Edit::Link {
        person: "ana".into(),
        service: "shared".into(),
        how: LinkKind::Reader,
        linked: false,
    };
    settings.save(&ops, 5, unlink, false).await.unwrap();
    assert!(options(&settings)["writers"].get("ana").is_none());
    assert_eq!(keys(&settings), ["services.shared"]);
}

#[tokio::test]
async fn removing_who_may_write_takes_their_rights_out_of_the_service() {
    let file = SHARED.to_string() + "\n[people.ana]\nrole = \"member\"\n";
    let settings = started(&file, Overlay::default());
    let remove = Edit::RemovePerson { name: "ana".into() };
    settings.save(&operator(), 3, remove, false).await.unwrap();
    let shared = service_in(&settings.merged(), "shared").unwrap();
    assert!(!toml::to_string(&shared).unwrap().contains("ana"));
    assert!(settings.named_in_file().is_empty(), "they are not here");
}
