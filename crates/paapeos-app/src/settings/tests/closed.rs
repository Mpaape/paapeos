//! What must stay closed: a service that is left out, whatever else is
//! changed, and what was linked to a name once somebody else has it.

use super::fit::started;
use super::*;

/// A folder that the file shares with bo and ops, and names ana for; an inbox
/// of ana alone.
const FOLDERS: &str = r#"
[[auth.tokens]]
name = "ops"
role = "operator"
sha256 = "00"

[people.bo]
role = "member"

[[services]]
id = "shared"
adapter = "folder"
[services.options]
path = "/srv/shared"
readers = ["ana", "bo", "ops"]
writers = { ana = ["all"], bo = ["all"] }

[[services]]
id = "mail"
adapter = "matrix"
url = "https://matrix.example.org"
[services.options]
person = "ana"
"#;

/// `shared` as saved in Settings, with the adapter `adapter`, for `readers`.
fn shared(adapter: &str, readers: &[&str]) -> ServiceChange {
    let mut options = toml::Table::new();
    options.insert("path".into(), "/srv/shared".into());
    options.insert("readers".into(), readers.to_vec().into());
    ServiceChange {
        entry: Some(ServiceEntry {
            id: "shared".into(),
            adapter: adapter.into(),
            options,
            ..ServiceEntry::default()
        }),
        disabled: false,
    }
}

fn saved(change: ServiceChange) -> Overlay {
    Overlay {
        services: BTreeMap::from([("shared".to_string(), change)]),
        ..Overlay::default()
    }
}

fn link(person: &str, service: &str, how: LinkKind) -> Edit {
    Edit::Link {
        person: person.into(),
        service: service.into(),
        how,
        linked: true,
    }
}

fn edit(id: &str, name: Option<&str>, adapter: Option<&str>) -> Edit {
    Edit::Service(ServiceRequest {
        id: id.into(),
        name: name.map(str::to_string),
        adapter: adapter.map(str::to_string),
        ..ServiceRequest::default()
    })
}

/// The options of the service `id` as saved in Settings, as text.
fn kept(settings: &Settings, id: &str) -> String {
    let overlay = settings.current().overlay;
    let entry = overlay.services[id].entry.clone().unwrap();
    entry.options.to_string()
}

/// Settings took bo out of the folder; the entry saved then does not build
/// any more. Ana was made in Settings.
async fn bo_taken_out() -> Settings {
    let settings = started(FOLDERS, saved(shared("gone", &["ops"])));
    let ana = add("ana", Role::Member);
    settings.save(&operator(), 3, ana, false).await.unwrap();
    assert_eq!(settings.left_out().len(), 1);
    assert_eq!(level(&settings, "ops", "shared"), None);
    settings
}

#[tokio::test]
async fn a_service_left_out_is_not_opened_by_giving_it_to_one_user() {
    let settings = bo_taken_out().await;
    let give = |key: Option<&str>| Edit::FromFile {
        person: "ana".into(),
        key: key.map(str::to_string),
    };
    for one in [
        give(Some("services.shared")),
        link("ana", "shared", LinkKind::Reader),
    ] {
        let refused = settings.save(&operator(), 4, one, false).await.unwrap_err();
        assert!(
            refused.to_string().contains("services.shared is closed"),
            "{refused}"
        );
    }
    // All of it is what can be given now: the inbox, and not the folder.
    settings
        .save(&operator(), 4, give(None), false)
        .await
        .unwrap();
    assert!(kept(&settings, "mail").contains("ana"));
    assert!(!kept(&settings, "shared").contains("ana"));
    assert_eq!(settings.left_out().len(), 1, "still closed");
    assert_eq!(level(&settings, "bo", "shared"), None);
}

#[tokio::test]
async fn a_service_left_out_is_repaired_from_what_was_saved_here() {
    let settings = bo_taken_out().await;
    // A change of its name alone repairs nothing and opens nothing.
    let renamed = edit("shared", Some("Photos"), None);
    let _ = settings.save(&operator(), 4, renamed, false).await;
    assert_eq!(settings.left_out().len(), 1);
    assert_eq!(level(&settings, "bo", "shared"), None);
    let version = settings.current().version;
    let repaired = edit("shared", None, Some("folder"));
    settings
        .save(&operator(), version, repaired, false)
        .await
        .unwrap();
    assert!(settings.left_out().is_empty());
    let options = kept(&settings, "shared");
    assert!(
        options.contains("ops") && !options.contains("bo"),
        "bo stays out: {options}"
    );
}

#[tokio::test]
async fn removing_a_user_does_not_open_a_service_left_out() {
    let settings = started(FOLDERS, saved(shared("gone", &["bo", "ops"])));
    let remove = Edit::RemovePerson { name: "bo".into() };
    settings.save(&operator(), 3, remove, false).await.unwrap();
    assert_eq!(settings.left_out().len(), 1, "still to repair");
    assert_eq!(level(&settings, "ops", "shared"), None);
    assert!(!kept(&settings, "shared").contains("bo"));
}

#[tokio::test]
async fn a_name_freed_leaves_a_service_that_is_disabled() {
    let mut change = shared("folder", &["bo"]);
    change.disabled = true;
    let settings = started(FOLDERS, saved(change));
    let ops = operator();
    let steps = [
        Edit::RemovePerson { name: "bo".into() },
        add("bo", Role::Member),
    ];
    for (version, step) in (3..).zip(steps) {
        settings.save(&ops, version, step, false).await.unwrap();
    }
    assert!(!kept(&settings, "shared").contains("bo"));
}

#[tokio::test]
async fn a_name_freed_by_the_file_or_by_going_back_to_it_is_linked_to_nothing() {
    // The file named bo, and does not any more.
    let file = FOLDERS.replace("[people.bo]\nrole = \"member\"\n", "");
    let settings = started(&file, saved(shared("folder", &["bo", "ops"])));
    let ops = operator();
    let bo = add("bo", Role::Member);
    settings.save(&ops, 3, bo.clone(), false).await.unwrap();
    assert!(!kept(&settings, "shared").contains("bo"));
    // Linked, then forgotten by going back to the file's value.
    let given = link("bo", "shared", LinkKind::Reader);
    settings.save(&ops, 4, given, false).await.unwrap();
    assert!(kept(&settings, "shared").contains("bo"));
    let back = Edit::Reset {
        key: "people.bo".into(),
    };
    settings.save(&ops, 5, back, false).await.unwrap();
    assert!(!kept(&settings, "shared").contains("bo"));
    settings.save(&ops, 6, bo, false).await.unwrap();
    assert!(!kept(&settings, "shared").contains("bo"));
}

#[tokio::test]
async fn a_service_that_opens_an_application_is_not_disabled() {
    let proxy = "[forward_auth.apps.photos]\nhost = \"photos.example.org\"\nservice = \"shared\"\n\
                 [access.services.shared]\npeople = { ops = \"open\" }\n";
    let settings = started(&format!("{FOLDERS}{proxy}"), Overlay::default());
    let disable = Edit::Disable {
        id: "shared".into(),
        disabled: true,
    };
    let refused = settings.save(&operator(), 3, disable, false).await;
    assert!(refused.unwrap_err().to_string().contains("[forward_auth]"));
}

#[tokio::test]
async fn the_history_links_nothing_to_who_took_the_name() {
    let settings = started(FOLDERS, Overlay::default());
    let ops = operator();
    let steps = [
        add("cy", Role::Member),
        link("cy", "shared", LinkKind::Reader),
        Edit::RemovePerson { name: "cy".into() },
        add("cy", Role::Member),
    ];
    for (version, step) in (3..).zip(steps) {
        settings.save(&ops, version, step, false).await.unwrap();
    }
    let linked = Edit::Restore { version: 5 };
    // It may change nothing else: what counts is who reads the folder.
    let _ = settings.save(&ops, 7, linked, false).await;
    let options = service_in(&settings.merged(), "shared").unwrap().options;
    assert!(!options.to_string().contains("cy"), "{options}");
}

#[tokio::test]
async fn changing_a_service_of_the_file_gives_it_to_nobody_made_here() {
    let settings = started(FOLDERS, Overlay::default());
    let ops = operator();
    let ana = add("ana", Role::Member);
    settings.save(&ops, 3, ana, false).await.unwrap();
    assert!(service_in(&settings.merged(), "mail").is_none());
    let renamed = edit("mail", Some("Inbox"), None);
    settings.save(&ops, 4, renamed, false).await.unwrap();
    assert!(!kept(&settings, "mail").contains("ana"));
}

#[tokio::test]
async fn the_file_gives_nothing_of_an_account_that_was_changed_here() {
    let ops = operator();
    let give = Edit::FromFile {
        person: "ana".into(),
        key: Some("services.shared".into()),
    };
    // Another folder under the same id, and the same one as bo's own.
    let mut other = shared("folder", &["ops"]);
    let mut owned = shared("folder", &["ops"]);
    let options = &mut other.entry.as_mut().unwrap().options;
    options.insert("path".into(), "/srv/private".into());
    let options = &mut owned.entry.as_mut().unwrap().options;
    options.remove("readers");
    options.insert("person".into(), "bo".into());
    for change in [other, owned] {
        let settings = started(FOLDERS, saved(change));
        let ana = add("ana", Role::Member);
        settings.save(&ops, 3, ana, false).await.unwrap();
        let told = settings.named_in_file();
        assert!(told.iter().any(|one| one.key == "services.shared"));
        let refused = settings.save(&ops, 4, give.clone(), false).await;
        let refused = refused.unwrap_err().to_string();
        assert!(refused.contains("changed in Settings"), "{refused}");
        assert!(!kept(&settings, "shared").contains("ana"));
    }
}
