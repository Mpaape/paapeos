//! Users made in Settings whom the file names, and saved settings that the
//! file does not fit any more.

use super::*;

/// The change by which Settings makes somebody new called `tv`.
fn made_here() -> PersonChange {
    PersonChange {
        role: Some(crate::model::Role::Member),
        sees: Some(Vec::new()),
        generation: Some(8),
        ..PersonChange::default()
    }
}

#[test]
fn a_name_freed_takes_its_rights_on_files_with_it() {
    let mut file = people_file();
    let options = |table: &mut toml::Table| {
        let shared = &mut table["services"][1]["options"];
        shared["readers"] = toml::Value::Array(vec!["tv".into(), "ops".into()]);
        let rights = toml::toml! { tv = ["all"] ops = ["send"] };
        let options = shared.as_table_mut().unwrap();
        options.insert("writers".into(), rights.clone().into());
        options.insert("agents".into(), rights.into());
    };
    options(&mut file);
    let removed = PersonChange {
        removed: true,
        ..PersonChange::default()
    };
    for change in [removed, made_here()] {
        let mut overlay = Overlay::default();
        overlay.people.insert("tv".into(), change);
        let merged = merge(&file, &overlay).unwrap();
        let shared = merged["services"].as_array().unwrap().last().unwrap();
        for key in ["writers", "agents"] {
            let named: Vec<&String> = shared["options"][key].as_table().unwrap().keys().collect();
            assert_eq!(named, ["ops"], "{key}");
        }
    }
}

/// What the file gives by name to `tv`, in three ways.
fn names_tv() -> toml::Table {
    let mut file = people_file();
    let more = "[access.services.shared]\npeople = { tv = \"operate\", ops = \"read\" }\n\
                [access.links.wiki]\nhousehold = \"open\"\npeople = { tv = \"none\" }\n";
    file.extend(toml::from_str::<toml::Table>(more).unwrap());
    file["sections"][0]["readers"]["people"] = toml::Value::Array(vec!["ops".into(), "tv".into()]);
    let options = file["services"][1]["options"].as_table_mut().unwrap();
    options.insert("writers".into(), toml::toml! { tv = ["all"] }.into());
    file
}

fn with_tv(change: PersonChange) -> Overlay {
    Overlay {
        people: BTreeMap::from([("tv".to_string(), change)]),
        ..Overlay::default()
    }
}

#[test]
fn what_the_file_gives_a_user_made_here_is_told_and_given_when_asked() {
    let file = names_tv();
    let mut overlay = with_tv(made_here());
    let merged = merge(&file, &overlay).unwrap();
    let found = named_in_file(&file, &overlay, &merged);
    let told: Vec<(&str, &str)> = found
        .iter()
        .map(|one| (one.key.as_str(), one.written.as_str()))
        .collect();
    assert_eq!(
        told,
        [
            ("access.services.shared", "people.tv = \"operate\""),
            ("sections.money", "readers.people"),
            ("services.mail", "options.person"),
            (
                "services.shared",
                "options.readers, options.writers = [\"all\"]"
            ),
        ]
    );
    let text = found[0].to_string();
    assert!(text.contains("\"tv\"") && text.contains("made in Settings"));

    for one in &found {
        let merged = merge(&file, &overlay).unwrap();
        give_named(&file, &mut overlay, &merged, one).unwrap();
        let merged = merge(&file, &overlay).unwrap();
        let left = named_in_file(&file, &overlay, &merged);
        assert!(!left.contains(one), "{one:?}");
    }
    let merged = merge(&file, &overlay).unwrap();
    assert!(named_in_file(&file, &overlay, &merged).is_empty());
    let shared = service_named(&merged, "shared");
    let written = &file["services"][1]["options"];
    assert_eq!(shared["options"]["writers"], written["writers"]);
    assert_eq!(
        shared["options"]["readers"].to_string(),
        "[\"ops\", \"tv\"]"
    );
    let mail = service_named(&merged, "mail");
    assert_eq!(mail["options"]["person"].as_str(), Some("tv"));
    let rule = rule_in(&merged, "access.services.shared").unwrap();
    assert_eq!(rule.people.len(), 2, "nobody else lost theirs");
}

fn service_named(table: &toml::Table, id: &str) -> toml::Value {
    let services = table["services"].as_array().unwrap().iter();
    let mut found = services.filter(|one| one["id"].as_str() == Some(id));
    found.next().cloned().expect(id)
}

#[test]
fn nobody_is_told_of_whom_the_file_itself_made() {
    let file = names_tv();
    let renamed = with_tv(PersonChange {
        display: Some("Television".into()),
        ..PersonChange::default()
    });
    let merged = merge(&file, &renamed).unwrap();
    assert!(named_in_file(&file, &renamed, &merged).is_empty());
    let removed = with_tv(PersonChange {
        removed: true,
        ..PersonChange::default()
    });
    let merged = merge(&file, &removed).unwrap();
    assert!(named_in_file(&file, &removed, &merged).is_empty());
}

#[test]
fn one_given_what_the_file_says_leaves_the_others_told() {
    let mut file = names_tv();
    file["services"][1]["options"]["readers"] = toml::Value::Array(vec!["tv".into(), "bo".into()]);
    let mut overlay = with_tv(made_here());
    overlay.people.insert("bo".into(), made_here());
    let merged = merge(&file, &overlay).unwrap();
    // It named nobody else, so the service itself is not there.
    assert!(!merged["services"].to_string().contains("shared"));
    let found = named_in_file(&file, &overlay, &merged);
    let of = |name: &str, found: &[NamedInFile]| {
        let mut all = found.iter();
        all.find(|one| one.person == name && one.key == "services.shared")
            .cloned()
    };
    give_named(&file, &mut overlay, &merged, &of("tv", &found).unwrap()).unwrap();
    let merged = merge(&file, &overlay).unwrap();
    let readers = service_named(&merged, "shared")["options"]["readers"].to_string();
    assert_eq!(readers, "[\"tv\"]", "bo was not given it with them");
    let found = named_in_file(&file, &overlay, &merged);
    assert!(of("tv", &found).is_none() && of("bo", &found).is_some());
}

#[test]
fn a_refusal_by_name_stays_for_whoever_has_the_name() {
    use crate::access::AccessPolicy;
    let merged = merge(&names_tv(), &with_tv(made_here())).unwrap();
    let policy: AccessPolicy = merged["access"].clone().try_into().unwrap();
    assert!(policy.links["wiki"].of("tv").is_none());
    assert!(policy.links["wiki"].of("ops").is_some());
}

/// Refuses what a start would: an adapter that is not known, a route to a
/// channel the file does not have, an account of two people.
fn checks(merged: &toml::Table) -> Result<(), String> {
    crate::roster::Roster::from_table(merged)?;
    for service in merged["services"].as_array().into_iter().flatten() {
        if service["adapter"].as_str() == Some("gone") {
            return Err(format!("services.{}: unknown adapter", service["id"]));
        }
    }
    if let Some(comms) = merged.get("comms") {
        if comms.to_string().contains("gone") {
            return Err("comms.routes: no channel \"gone\"".into());
        }
    }
    let access: crate::access::AccessPolicy = merged
        .get("access")
        .cloned()
        .unwrap_or(toml::Value::Table(toml::Table::new()))
        .try_into()
        .map_err(|error: toml::de::Error| error.to_string())?;
    access.validate()
}

fn keys_left(settled: &Settled) -> Vec<&str> {
    settled
        .left_out
        .iter()
        .map(|one| one.key.as_str())
        .collect()
}

#[test]
fn settings_that_fit_are_the_ones_in_force() {
    let overlay = with_tv(made_here());
    let settled = settle(&people_file(), &overlay, &checks).unwrap();
    assert_eq!(settled.overlay, overlay);
    assert!(settled.left_out.is_empty());
}

#[test]
fn only_what_does_not_fit_is_left_out_and_who_was_taken_out_stays_out() {
    use crate::access::{Grant, Level, Rule};
    let file = people_file();
    let mut overlay = with_tv(PersonChange {
        role: Some(crate::model::Role::Member),
        ..PersonChange::default()
    });
    overlay.default_lang = Some("pt".into());
    overlay.routes = Some(vec![crate::comms::Route {
        kinds: vec![],
        min_priority: crate::comms::Priority::Low,
        channels: vec!["gone".into()],
        digest: false,
    }]);
    // The folder was taken from tv here, by an entry that no longer builds.
    let change = |adapter: &str| ServiceChange {
        entry: Some(entry("shared", adapter, "http://192.0.2.9")),
        disabled: false,
    };
    overlay.services.insert("shared".into(), change("gone"));
    let mut added = change("gone");
    added.entry.as_mut().unwrap().id = "added".into();
    overlay.services.insert("added".into(), added);
    let mut fine = change("web");
    fine.entry.as_mut().unwrap().id = "wiki".into();
    overlay.services.insert("wiki".into(), fine);
    // A rule with a word that this version does not know.
    let films = access_key("services", "wiki");
    overlay.access.insert(
        films.clone(),
        Rule {
            household: Some(Grant {
                may: Level::Read,
                only: vec![crate::service::Capability::Unknown],
            }),
            ..Rule::default()
        },
    );
    let settled = settle(&file, &overlay, &checks).unwrap();
    assert_eq!(
        keys_left(&settled),
        [
            films.as_str(),
            "comms.routes",
            "services.added",
            "services.shared"
        ]
    );
    assert!(settled.left_out[1].why.contains("no channel"));
    let merged = merge(&file, &settled.overlay).unwrap();
    checks(&merged).unwrap();
    assert_eq!(merged["server"]["default_lang"].as_str(), Some("pt"));
    let roster = crate::roster::Roster::from_table(&merged).unwrap();
    assert_eq!(roster.role("tv"), Some(crate::model::Role::Member));
    // The file's folder still names tv; nobody reaches it.
    assert!(service_named(&merged, "shared").to_string().contains("tv"));
    for key in ["access.services.shared", films.as_str()] {
        assert_eq!(rule_in(&merged, key), Some(Rule::default()), "{key}");
    }
    assert!(!merged["services"].to_string().contains("added"));
}

#[test]
fn a_user_the_file_changed_about_never_keeps_the_server_down() {
    let mut file = people_file();
    file.insert(
        "people".into(),
        toml::toml! { [bo] role = "member" accounts = ["bo@example.org"] }.into(),
    );
    let overlay = Overlay {
        people: BTreeMap::from([
            // Read a section whose readers the file does not name any more.
            (
                "ops".to_string(),
                PersonChange {
                    sees: Some(vec!["money".into(), "open".into()]),
                    ..PersonChange::default()
                },
            ),
            // Had their role from a token that is gone.
            (
                "cy".to_string(),
                PersonChange {
                    display: Some("Cy".into()),
                    ..PersonChange::default()
                },
            ),
            // Has an account that the file now gives to bo.
            (
                "tv".to_string(),
                PersonChange {
                    accounts: Some(vec!["bo@example.org".into()]),
                    role: Some(crate::model::Role::Viewer),
                    ..PersonChange::default()
                },
            ),
        ]),
        ..Overlay::default()
    };
    let settled = settle(&file, &overlay, &checks).unwrap();
    assert_eq!(
        keys_left(&settled),
        ["people.cy", "people.ops", "people.tv"]
    );
    let merged = merge(&file, &settled.overlay).unwrap();
    let roster = crate::roster::Roster::from_table(&merged).unwrap();
    assert_eq!(roster.get("ops").unwrap().sees, ["money"]);
    assert!(roster.get("cy").is_none());
    assert!(roster.get("tv").unwrap().accounts.is_empty());
    assert_eq!(roster.account("bo@example.org").unwrap().name, "bo");
}

#[test]
fn a_file_that_fails_with_the_least_of_the_settings_is_refused() {
    let refuse = |_: &toml::Table| Err("no".to_string());
    let error = settle(&people_file(), &with_tv(made_here()), &refuse).unwrap_err();
    assert_eq!(error, "no");
}

#[test]
fn a_service_disabled_here_that_the_file_dropped_is_left_out() {
    let mut overlay = Overlay {
        theme: Some("dark".into()),
        ..Overlay::default()
    };
    let gone = ServiceChange {
        entry: None,
        disabled: true,
    };
    overlay.services.insert("ghost".into(), gone);
    let settled = settle(&file(), &overlay, &checks).unwrap();
    assert_eq!(keys_left(&settled), ["services.ghost"]);
    assert_eq!(settled.overlay.theme.as_deref(), Some("dark"));
}

#[test]
fn an_application_of_a_service_that_is_nobodys_is_closed() {
    use crate::config::Config;
    use crate::forward_auth::Server;
    let mut file = people_file();
    let proxy = "[apps.mail]\nhost = \"mail.example.org\"\nservice = \"mail\"\n\
                 [apps.films]\nhost = \"films.example.org\"\nservice = \"films\"\n";
    let films = toml::toml! { id = "films" adapter = "web" };
    let services = file["services"].as_array_mut().unwrap();
    services.push(films.into());
    file.insert(
        "forward_auth".into(),
        toml::from_str::<toml::Table>(proxy).unwrap().into(),
    );
    let passes = |merged: &toml::Table| -> Result<(), String> {
        let mut table = merged.clone();
        for key in ["people", "auth", "sections"] {
            table.remove(key);
        }
        let config = Config::from_table(table).map_err(|error| error.to_string())?;
        let server = Server {
            open: false,
            public_url: Some("https://paapeos.example.org"),
            trusts_a_proxy: true,
        };
        config
            .forward_auth
            .as_ref()
            .unwrap()
            .check(&config, &server)
    };
    let mail = access_key("services", "mail");
    passes(&file).unwrap();
    assert_eq!(rule_in(&file, &mail), None);

    // Taken out, taken out with the service written here without them, and
    // somebody new with the name.
    let removed = with_tv(PersonChange {
        removed: true,
        ..PersonChange::default()
    });
    let mut written = removed.clone();
    let nobodys = ServiceChange {
        entry: Some(entry("mail", "matrix", "https://matrix.example.org")),
        disabled: true,
    };
    written.services.insert("mail".into(), nobodys);
    for overlay in [removed, written, with_tv(made_here())] {
        let merged = merge(&file, &overlay).unwrap();
        assert_eq!(rule_in(&merged, &mail), Some(Rule::default()));
        passes(&merged).unwrap();
        let settled = settle(&file, &overlay, &passes).unwrap();
        assert!(settled.left_out.is_empty(), "{:?}", settled.left_out);
    }
    // One disabled on purpose is not closed like this: the file needs it.
    let mut overlay = Overlay::default();
    let disabled = ServiceChange {
        entry: None,
        disabled: true,
    };
    overlay.services.insert("films".into(), disabled);
    let merged = merge(&file, &overlay).unwrap();
    assert!(passes(&merged).unwrap_err().contains("films"));
    let settled = settle(&file, &overlay, &passes).unwrap();
    assert_eq!(keys_left(&settled), ["services.films"]);
}

#[test]
fn what_is_written_of_a_service_changed_here_takes_it_from_nobody() {
    let file = names_tv();
    let named = |key: &str, overlay: &Overlay| {
        let merged = merge(&file, overlay).unwrap();
        let mut found = named_in_file(&file, overlay, &merged).into_iter();
        (found.find(|one| one.key == key).unwrap(), merged)
    };
    let mut overlay = with_tv(made_here());
    let mut mail: ServiceEntry = file["services"][0].clone().try_into().unwrap();
    mail.options.insert("person".into(), "ops".into());
    let change = |entry: ServiceEntry| ServiceChange {
        entry: Some(entry),
        disabled: false,
    };
    overlay.services.insert("mail".into(), change(mail.clone()));
    let (one, merged) = named("services.mail", &overlay);
    let mut given = overlay.clone();
    let refused = give_named(&file, &mut given, &merged, &one).unwrap_err();
    assert!(refused.contains("changed in Settings"), "{refused}");
    assert_eq!(given, overlay, "it stays with ops");

    // Theirs already, but for what they may change there.
    let mut shared: ServiceEntry = file["services"][1].clone().try_into().unwrap();
    for key in ["readers", "writers"] {
        shared.options.remove(key);
    }
    shared.options.insert("person".into(), "tv".into());
    overlay.services.insert("shared".into(), change(shared));
    let (one, merged) = named("services.shared", &overlay);
    give_named(&file, &mut overlay, &merged, &one).unwrap();
    let options = &overlay.services["shared"].entry.as_ref().unwrap().options;
    assert!(options.contains_key("writers"));
    assert!(!options.contains_key("readers"), "one or the other");
}

#[test]
fn a_service_the_file_has_in_the_older_form_is_closed_too() {
    let file: toml::Table =
        toml::from_str("[providers.gatus]\nurl = \"http://192.0.2.9\"\n").unwrap();
    // As the server does: the older blocks are services beside the others.
    let twice = |merged: &toml::Table| {
        let services = merged.get("services").map(ToString::to_string);
        if services.is_some_and(|services| services.contains("gatus")) {
            return Err("services.id \"gatus\" is used more than once".to_string());
        }
        Ok(())
    };
    let changed = ServiceChange {
        entry: Some(entry("gatus", "gatus", "http://192.0.2.9")),
        disabled: false,
    };
    let disabled = ServiceChange {
        entry: None,
        disabled: true,
    };
    for change in [changed, disabled] {
        let mut overlay = Overlay::default();
        overlay.services.insert("gatus".into(), change);
        let settled = settle(&file, &overlay, &twice).unwrap();
        assert_eq!(keys_left(&settled), ["services.gatus"]);
        let merged = merge(&file, &settled.overlay).unwrap();
        let rule = rule_in(&merged, "access.services.gatus");
        assert_eq!(rule, Some(Rule::default()));
    }
}
