use super::*;

const FILE: &str = r#"
[server]
default_lang = "es"

[[services]]
id = "metrics"
adapter = "prometheus"
url = "http://192.0.2.10:9090"

[[services]]
id = "films"
adapter = "plex"
url = "http://192.0.2.20:32400"
token_file = "/etc/paapeos/plex.token"

[network]
names = ["wiki.example.org"]
"#;

fn file() -> toml::Table {
    toml::from_str(FILE).unwrap()
}

fn entry(id: &str, adapter: &str, url: &str) -> ServiceEntry {
    ServiceEntry {
        id: id.into(),
        adapter: adapter.into(),
        url: Some(url.into()),
        ..ServiceEntry::default()
    }
}

#[test]
fn an_empty_overlay_leaves_the_file_as_it_is() {
    assert_eq!(merge(&file(), &Overlay::default()).unwrap(), file());
}

#[test]
fn the_overlay_wins_for_the_keys_it_sets_and_the_file_for_the_rest() {
    let overlay = Overlay {
        default_lang: Some("pt".into()),
        shell: Some(true),
        names: Some(vec!["git.example.org".into()]),
        ..Overlay::default()
    };
    let merged = view(&merge(&file(), &overlay).unwrap());
    assert_eq!(merged["server.default_lang"], "\"pt\"");
    assert_eq!(merged["server.shell"], "true");
    assert_eq!(merged["network.names"], "[\"git.example.org\"]");
    // Untouched: the file's services.
    assert!(merged["services.films"].contains("192.0.2.20"));
    let file = file();
    assert_eq!(overlay.origin(&file, "server.default_lang"), Origin::Here);
    assert_eq!(overlay.origin(&file, "services.films"), Origin::File);
    assert_eq!(overlay.origin(&file, "interface.theme"), Origin::Default);
}

#[test]
fn a_service_is_replaced_whole_added_after_the_file_or_disabled() {
    let mut overlay = Overlay::default();
    overlay.services.insert(
        "metrics".into(),
        ServiceChange {
            entry: Some(entry("metrics", "prometheus", "http://192.0.2.11:9090")),
            disabled: false,
        },
    );
    overlay.services.insert(
        "alerts".into(),
        ServiceChange {
            entry: Some(entry("alerts", "alertmanager", "http://192.0.2.12:9093")),
            disabled: false,
        },
    );
    overlay.services.insert(
        "films".into(),
        ServiceChange {
            entry: None,
            disabled: true,
        },
    );
    let merged = merge(&file(), &overlay).unwrap();
    let ids: Vec<&str> = merged["services"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["metrics", "alerts"]);
    assert_eq!(
        merged["services"][0]["url"].as_str(),
        Some("http://192.0.2.11:9090")
    );
    // The merged table reads as the kernel's configuration.
    let mut kernel = merged.clone();
    kernel.remove("server");
    let config = crate::config::Config::from_table(kernel).unwrap();
    assert_eq!(config.services.len(), 2);
}

#[test]
fn disabling_a_service_nobody_defines_is_refused() {
    let mut overlay = Overlay::default();
    overlay.services.insert(
        "ghost".into(),
        ServiceChange {
            entry: None,
            disabled: true,
        },
    );
    assert!(merge(&file(), &overlay)
        .unwrap_err()
        .contains("services.ghost"));
}

#[test]
fn back_to_the_file_removes_the_key_only() {
    let overlay = Overlay {
        default_lang: Some("pt".into()),
        theme: Some("dark".into()),
        ..Overlay::default()
    };
    let back = overlay.without("server.default_lang");
    assert_eq!(back.default_lang, None);
    assert_eq!(back.theme.as_deref(), Some("dark"));
    assert_eq!(
        view(&merge(&file(), &back).unwrap())["server.default_lang"],
        "\"es\""
    );
    assert!(back.without("interface.theme").is_empty());
}

#[test]
fn changes_name_each_key_with_its_old_and_new_value() {
    let mut overlay = Overlay {
        default_lang: Some("pt".into()),
        ..Overlay::default()
    };
    overlay.sections.insert(
        "media".into(),
        SectionLayout {
            order: Some(5),
            hidden: None,
        },
    );
    let before = file();
    let after = merge(&before, &overlay).unwrap();
    let changes = changes(&before, &after);
    assert_eq!(changes.len(), 2, "{changes:?}");
    assert_eq!(changes[0].key, "interface.sections.media");
    assert_eq!(changes[0].old, None);
    assert_eq!(changes[1].key, "server.default_lang");
    assert_eq!(changes[1].old.as_deref(), Some("\"es\""));
    assert_eq!(changes[1].new.as_deref(), Some("\"pt\""));
}

#[test]
fn the_overlay_has_no_field_for_what_stays_in_the_file() {
    for forbidden in [
        r#"{"auth": {"mode": "open"}}"#,
        r#"{"listen": "0.0.0.0:80"}"#,
        r#"{"state": {"path": "/tmp/x"}}"#,
        r#"{"pool": {"enabled": true}}"#,
        r#"{"settings": {"files_dir": "/"}}"#,
    ] {
        assert!(
            serde_json::from_str::<Overlay>(forbidden).is_err(),
            "{forbidden} must not be read"
        );
    }
    assert!(known_key("services.films"));
    assert!(known_key("interface.sections.media"));
    assert!(!known_key("auth.mode"));
    assert!(!known_key("services."));
    assert!(!known_key("services.../etc"));
}

#[test]
fn a_new_service_needs_its_adapter_and_fields_patch_the_current_one() {
    let request = ServiceRequest {
        id: "wiki".into(),
        url: Some("https://wiki.example.org".into()),
        ..ServiceRequest::default()
    };
    assert_eq!(request.entry(None).unwrap_err().field, "adapter");
    let current = entry("metrics", "prometheus", "http://192.0.2.10:9090");
    let renamed = ServiceRequest {
        id: "metrics".into(),
        name: Some("Metrics".into()),
        runs_on: Some(String::new()),
        ..ServiceRequest::default()
    }
    .entry(Some(&current))
    .unwrap();
    assert_eq!(renamed.name.as_deref(), Some("Metrics"));
    assert_eq!(renamed.url, current.url);
    assert_eq!(renamed.runs_on, None);
}

#[test]
fn moving_a_service_with_a_credential_needs_the_credential_given_again() {
    let mut current = entry("films", "plex", "http://192.0.2.20:32400");
    current.token_file = Some("/etc/paapeos/plex.token".into());
    let moved = ServiceRequest {
        id: "films".into(),
        url: Some("http://192.0.2.99:32400".into()),
        ..ServiceRequest::default()
    };
    let refusal = moved.entry(Some(&current)).unwrap_err();
    assert_eq!(refusal.field, "token_file");
    // Given again: it goes along.
    let again = ServiceRequest {
        token_file: Some("/etc/paapeos/plex.token".into()),
        ..moved.clone()
    };
    assert!(again.entry(Some(&current)).unwrap().token_file.is_some());
    // Emptied: no credential goes to the new address.
    let none = ServiceRequest {
        token_file: Some(String::new()),
        ..moved
    };
    assert_eq!(none.entry(Some(&current)).unwrap().token_file, None);
    // Not moving: kept without saying so.
    let renamed = ServiceRequest {
        id: "films".into(),
        name: Some("Films".into()),
        ..ServiceRequest::default()
    };
    assert!(renamed.entry(Some(&current)).unwrap().token_file.is_some());
    // A *_file option counts as a credential too.
    let mut cluster = entry("cluster", "kubernetes", "https://192.0.2.30:6443");
    cluster.token_file = Some("/etc/paapeos/k8s.token".into());
    cluster.options.insert(
        "ca_file".into(),
        toml::Value::String("/etc/paapeos/ca.pem".into()),
    );
    let moved = ServiceRequest {
        id: "cluster".into(),
        url: Some("https://192.0.2.31:6443".into()),
        token_file: Some("/etc/paapeos/k8s.token".into()),
        ..ServiceRequest::default()
    };
    assert_eq!(
        moved.entry(Some(&cluster)).unwrap_err().field,
        "options.ca_file"
    );
}

#[test]
fn an_adapter_with_an_implicit_credential_needs_its_own_with_an_address() {
    let request = ServiceRequest {
        id: "cluster".into(),
        adapter: Some("kubernetes".into()),
        url: Some("https://192.0.2.30:6443".into()),
        ..ServiceRequest::default()
    };
    assert_eq!(request.entry(None).unwrap_err().field, "token_file");
    let in_cluster = ServiceRequest {
        url: None,
        ..request
    };
    assert!(in_cluster.entry(None).is_ok());
}

#[test]
fn a_secret_in_an_option_is_refused() {
    let mut options = toml::Table::new();
    options.insert("password".into(), toml::Value::String("hunter2".into()));
    let request = ServiceRequest {
        id: "torrents".into(),
        adapter: Some("qbittorrent".into()),
        options: Some(options),
        ..ServiceRequest::default()
    };
    assert_eq!(request.entry(None).unwrap_err().field, "options.password");
}

#[test]
fn credential_files_come_from_the_file_or_the_allowed_directory() {
    let absolute = |path: &str| {
        #[cfg(windows)]
        let path = format!("C:{path}");
        PathBuf::from(path)
    };
    let resolve = |path: &Path| -> Option<PathBuf> {
        // A pretend file system: /srv/secrets/link points outside.
        if path == absolute("/srv/secrets") || path == absolute("/srv/secrets/plex.token") {
            Some(path.to_owned())
        } else if path == absolute("/srv/secrets/link")
            || path == absolute("/srv/secrets/../../etc/shadow")
        {
            Some(absolute("/etc/shadow"))
        } else {
            None
        }
    };
    let mut file_entry = entry("films", "plex", "http://192.0.2.20:32400");
    file_entry.token_file = Some(absolute("/etc/paapeos/plex.token"));
    let mut wanted = file_entry.clone();
    let closed = Policy::default();
    // The file's own reference, for the same service: allowed.
    assert!(check_files(&wanted, Some(&file_entry), &closed, &resolve).is_ok());
    // Any other file, without files_dir: refused.
    wanted.token_file = Some(absolute("/srv/secrets/plex.token"));
    assert!(check_files(&wanted, Some(&file_entry), &closed, &resolve).is_err());
    // The file's reference for another service does not count.
    let mut other = wanted.clone();
    other.id = "music".into();
    other.token_file = Some(absolute("/etc/paapeos/plex.token"));
    assert!(check_files(&other, None, &closed, &resolve).is_err());
    let open = Policy {
        files_dir: Some(absolute("/srv/secrets")),
        ..Policy::default()
    };
    assert!(check_files(&wanted, Some(&file_entry), &open, &resolve).is_ok());
    for outside in [
        "/srv/secrets/link",
        "/srv/secrets/../../etc/shadow",
        "/srv/secrets/missing",
        "relative/file",
        "/srv/secrets",
    ] {
        wanted.token_file = Some(if outside.starts_with('/') {
            absolute(outside)
        } else {
            outside.into()
        });
        assert!(
            check_files(&wanted, None, &open, &resolve).is_err(),
            "{outside} must be refused"
        );
    }
}

#[test]
fn the_policy_and_the_interface_are_checked() {
    assert!(Policy::default().enabled);
    assert!(Policy {
        files_dir: Some("relative".into()),
        ..Policy::default()
    }
    .validate()
    .is_err());
    assert!(Policy {
        files_dir: Some("/srv/../etc".into()),
        ..Policy::default()
    }
    .validate()
    .is_err());
    let mut interface = Interface {
        theme: Some("dark".into()),
        ..Interface::default()
    };
    assert!(interface.validate(&[]).is_ok());
    interface.theme = Some("neon-pink".into());
    assert!(interface.validate(&[]).is_err());
    // The default is the approved look; `auto` is a value somebody sets.
    for (set, answered) in [
        (None, "cyberpunk"),
        (Some("auto"), "auto"),
        (Some("tokyo-night"), "tokyo-night"),
    ] {
        interface.theme = set.map(str::to_string);
        assert!(interface.validate(&[]).is_ok(), "{set:?}");
        assert_eq!(interface.default_theme(), answered);
    }
    interface.theme = None;
    interface.sections.insert(
        "nowhere".into(),
        SectionLayout {
            order: Some(1),
            hidden: None,
        },
    );
    assert!(interface.validate(&[]).is_err());
    interface.sections.clear();
    interface.sections.insert(
        "overview".into(),
        SectionLayout {
            order: None,
            hidden: Some(true),
        },
    );
    assert!(interface.validate(&[]).is_err());
    interface.sections.clear();
    interface.sections.insert(
        "media".into(),
        SectionLayout {
            order: Some(5),
            hidden: Some(true),
        },
    );
    assert!(interface.validate(&[]).is_ok());
    assert!(interface.hidden("media"));
    assert_eq!(interface.order("media"), Some(5));
}

#[test]
fn an_overlay_is_kept_and_read_back_as_json() {
    let mut overlay = Overlay::default();
    let mut service = entry("films", "plex", "http://192.0.2.20:32400");
    service
        .options
        .insert("library".into(), toml::Value::String("Films".into()));
    overlay.services.insert(
        "films".into(),
        ServiceChange {
            entry: Some(service),
            disabled: false,
        },
    );
    overlay.resolvers = Some(vec![ResolverEntry {
        name: "router".into(),
        address: "192.0.2.1".into(),
    }]);
    let version = Version {
        version: 3,
        at: 1,
        by: "ops".into(),
        keys: vec!["services.films".into()],
        overlay,
    };
    let json = serde_json::to_vec(&version).unwrap();
    let back: Version = serde_json::from_slice(&json).unwrap();
    assert_eq!(back, version);
}

const PEOPLE: &str = r#"
[[auth.tokens]]
name = "ops"
role = "operator"
sha256 = "00"

[[auth.tokens]]
name = "tv"
role = "viewer"
sha256 = "11"

[[services]]
id = "mail"
adapter = "matrix"
url = "https://matrix.example.org"
[services.options]
person = "tv"

[[services]]
id = "shared"
adapter = "folder"
[services.options]
path = "/srv/shared"
readers = ["tv", "ops"]

[[sections]]
id = "money"
[sections.readers]
people = ["ops"]

[[sections]]
id = "open"
"#;

fn people_file() -> toml::Table {
    toml::from_str(PEOPLE).unwrap()
}

#[test]
fn a_person_added_here_is_merged_into_the_roster_and_seen_as_a_key() {
    let mut overlay = Overlay::default();
    overlay.people.insert(
        "ana".into(),
        PersonChange {
            role: Some(crate::model::Role::Member),
            display: Some("Ana".into()),
            sees: Some(vec!["money".into()]),
            accounts: None,
            removed: false,
            generation: Some(4),
            access_generation: None,
        },
    );
    assert!(overlay.sets("people.ana"));
    assert_eq!(overlay.keys(), vec!["people.ana".to_string()]);
    assert!(known_key("people.ana"));
    assert!(!known_key("people.a b"));
    let merged = merge(&people_file(), &overlay).unwrap();
    let roster = crate::roster::Roster::from_table(&merged).unwrap();
    let ana = roster.get("ana").unwrap();
    assert_eq!(ana.role, crate::model::Role::Member);
    assert_eq!(ana.sees, vec!["money".to_string()]);
    let changed = changes(&people_file(), &merged);
    let keys: Vec<&str> = changed.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(keys, vec!["people.ana"]);
    assert_eq!(overlay.origin(&people_file(), "people.ana"), Origin::Here);
    assert_eq!(overlay.origin(&people_file(), "people.ops"), Origin::File);
    assert!(overlay.without("people.ana").is_empty());
}

#[test]
fn a_role_changed_here_wins_over_the_token() {
    let mut overlay = Overlay::default();
    overlay.people.insert(
        "tv".into(),
        PersonChange {
            role: Some(crate::model::Role::Member),
            ..PersonChange::default()
        },
    );
    let merged = merge(&people_file(), &overlay).unwrap();
    let roster = crate::roster::Roster::from_table(&merged).unwrap();
    assert_eq!(roster.role("tv"), Some(crate::model::Role::Member));
    assert!(roster.get("tv").unwrap().token);
}

#[test]
fn an_account_of_the_file_is_never_the_next_person_of_that_name() {
    let mut file = people_file();
    file.insert(
        "people".into(),
        toml::toml! {
            [tv]
            accounts = ["tv@example.com"]
        }
        .into(),
    );
    let accounts = |change: PersonChange| {
        let mut overlay = Overlay::default();
        overlay.people.insert("tv".into(), change);
        let merged = merge(&file, &overlay).unwrap();
        let changed: Vec<String> = changes(&file, &merged).into_iter().map(|c| c.key).collect();
        let roster = crate::roster::Roster::from_table(&merged).unwrap();
        (roster.get("tv").unwrap().accounts.clone(), changed)
    };
    let (kept, _) = accounts(PersonChange {
        display: Some("Television".into()),
        ..PersonChange::default()
    });
    assert_eq!(kept, ["tv@example.com"]);
    let (set, changed) = accounts(PersonChange {
        accounts: Some(vec!["other@example.com".into()]),
        ..PersonChange::default()
    });
    assert_eq!(set, ["other@example.com"]);
    assert_eq!(changed, ["people.tv"], "a change of accounts is seen");
    let (taken, _) = accounts(PersonChange {
        accounts: Some(Vec::new()),
        ..PersonChange::default()
    });
    assert!(taken.is_empty());
    // Removed and added again: somebody else, who holds none of them.
    let (another, _) = accounts(PersonChange {
        generation: Some(4),
        ..PersonChange::default()
    });
    assert!(another.is_empty(), "{another:?}");
}

#[test]
fn a_person_removed_here_leaves_their_sections_and_accounts() {
    let mut file = people_file();
    // tv reads money too, in the file.
    let merged_before = {
        let mut overlay = Overlay::default();
        overlay.people.insert(
            "tv".into(),
            PersonChange {
                sees: Some(vec!["money".into()]),
                ..PersonChange::default()
            },
        );
        merge(&file, &overlay).unwrap()
    };
    file = merged_before;
    let mut overlay = Overlay::default();
    overlay.people.insert(
        "tv".into(),
        PersonChange {
            removed: true,
            ..PersonChange::default()
        },
    );
    let merged = merge(&file, &overlay).unwrap();
    let roster = crate::roster::Roster::from_table(&merged).unwrap();
    assert!(roster.get("tv").is_none());
    assert!(roster.removed("tv"));
    let text = toml::to_string(&merged).unwrap();
    assert!(!text.contains("person = \"tv\""), "{text}");
    // The inbox named nobody but tv: it leaves with them.
    assert!(!text.contains("id = \"mail\""), "{text}");
    assert!(text.contains("readers = [\"ops\"]"), "{text}");
    assert_eq!(
        crate::roster::readers_lists(&merged),
        vec![("money".to_string(), vec!["ops".to_string()])]
    );
    let keys: Vec<String> = changes(&file, &merged).into_iter().map(|c| c.key).collect();
    assert!(keys.contains(&"people.tv".to_string()));
    assert!(keys.contains(&"services.mail".to_string()));
    assert!(keys.contains(&"services.shared".to_string()));
}

#[test]
fn a_name_freed_takes_its_grants_with_it() {
    use crate::access::AccessPolicy;
    let mut file = people_file();
    let rules = "[access.services.shared]\npeople = { tv = \"operate\" }\n\
                 [access.links.wiki]\npeople = { tv = \"open\", ops = \"open\" }\n";
    file.extend(toml::from_str::<toml::Table>(rules).unwrap());
    let policy = |change: PersonChange| -> AccessPolicy {
        let mut overlay = Overlay::default();
        overlay.people.insert("tv".into(), change);
        let merged = merge(&file, &overlay).unwrap();
        merged["access"].clone().try_into().unwrap()
    };
    let renamed = policy(PersonChange {
        display: Some("Living room".into()),
        ..PersonChange::default()
    });
    assert!(renamed.services["shared"].of("tv").is_some());
    let removed = PersonChange {
        removed: true,
        ..PersonChange::default()
    };
    let another = PersonChange {
        role: Some(crate::model::Role::Member),
        generation: Some(3),
        ..PersonChange::default()
    };
    for change in [removed, another] {
        let policy = policy(change);
        assert!(policy.services["shared"].people.is_empty(), "still private");
        assert!(policy.links["wiki"].of("tv").is_none());
        assert!(policy.links["wiki"].of("ops").is_some());
    }
}

#[test]
fn a_person_sees_only_sections_that_name_their_readers() {
    let mut overlay = Overlay::default();
    overlay.people.insert(
        "ops".into(),
        PersonChange {
            sees: Some(vec!["open".into()]),
            ..PersonChange::default()
        },
    );
    let error = merge(&people_file(), &overlay).unwrap_err();
    assert!(error.contains("people.ops.sees"), "{error}");
    // An empty list takes them out of every list.
    overlay.people.get_mut("ops").unwrap().sees = Some(Vec::new());
    let merged = merge(&people_file(), &overlay).unwrap();
    assert_eq!(
        crate::roster::readers_lists(&merged),
        vec![("money".to_string(), Vec::new())]
    );
}

#[test]
fn routes_changed_here_replace_the_files_whole_list_and_can_be_reset() {
    let file: toml::Table = toml::from_str(
        "[comms]\nenabled = true\n[[comms.routes]]\nchannels = [\"mail\"]\n\
         [[comms.routes]]\nchannels = [\"phone\"]\n",
    )
    .unwrap();
    let overlay = Overlay {
        routes: Some(vec![crate::comms::Route {
            kinds: vec![],
            min_priority: crate::comms::Priority::High,
            channels: vec!["phone".into()],
            digest: true,
        }]),
        ..Overlay::default()
    };
    let merged = merge(&file, &overlay).unwrap();
    let routes = merged["comms"]["routes"].as_array().unwrap();
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0]["min_priority"].as_str(), Some("high"));
    assert_eq!(merged["comms"]["enabled"].as_bool(), Some(true));
    assert!(view(&merged)["comms.routes"].contains("phone"));
    assert_eq!(overlay.origin(&file, "comms.routes"), Origin::Here);
    assert_eq!(overlay.keys(), ["comms.routes"]);
    assert!(known_key("comms.routes"));
    let reset = overlay.without("comms.routes");
    assert_eq!(reset.origin(&file, "comms.routes"), Origin::File);
    assert_eq!(merge(&file, &reset).unwrap(), file);
}

#[test]
fn an_access_rule_set_here_replaces_the_file_s_whole() {
    use crate::access::{Grant, Level, Rule};
    let file: toml::Table = toml::from_str(
        "[access.services.films]\nhousehold = \"read\"\npeople = { bo = \"none\" }\n",
    )
    .unwrap();
    let key = access_key("services", "films");
    let overlay = Overlay {
        access: BTreeMap::from([
            (key.clone(), Rule::private("ana")),
            (access_key("links", "câmera"), Rule::default()),
        ]),
        ..Overlay::default()
    };
    let merged = merge(&file, &overlay).unwrap();
    assert_eq!(rule_in(&merged, &key), Some(Rule::private("ana")));
    assert_eq!(overlay.keys(), ["access.links.câmera", key.as_str()]);
    assert_eq!(overlay.origin(&file, &key), Origin::Here);
    assert_eq!(changes(&file, &merged).len(), 2);
    let back = overlay.without(&key).without("access.links.câmera");
    assert!(back.is_empty());
    // The same rule, however it was written, is no change.
    let same = Overlay {
        access: BTreeMap::from([(
            key,
            Rule {
                people: BTreeMap::from([("bo".into(), Grant::whole(Level::None))]),
                household: Some(Grant::whole(Level::Read)),
                agents: false,
            },
        )]),
        ..Overlay::default()
    };
    assert!(changes(&file, &merge(&file, &same).unwrap()).is_empty());
    let kept: Overlay = serde_json::from_str(&serde_json::to_string(&overlay).unwrap()).unwrap();
    assert_eq!(kept, overlay);
}

#[test]
fn only_the_key_of_a_rule_is_a_key_of_access() {
    for key in [
        "access.services.films",
        "access.apps.bookmarks",
        "access.links.family-wiki",
    ] {
        assert!(known_key(key) && names_people(key), "{key}");
    }
    for key in [
        "access",
        "access.services",
        "access.services.",
        "access.services.a.b",
        "access.links.My Wiki",
        "access.people.ana",
    ] {
        assert!(!known_key(key), "{key}");
    }
    assert!(names_people("people.ana") && !names_people("services.films"));
    let broken = Overlay {
        access: BTreeMap::from([("access.x.y".into(), crate::access::Rule::default())]),
        ..Overlay::default()
    };
    assert!(merge(&toml::Table::new(), &broken).is_err());
}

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
