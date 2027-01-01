use super::*;
use paapeos_core::sections::SectionDeclaration;
use paapeos_core::service::{Capability, ServiceInfo};
use paapeos_core::shell::prefs::{OwnGroup, Prefs};

const NAMES: (&str, [&str; 5]) = (
    "Rede",
    ["Mapa", "Máquinas", "Endereços", "Conexão", "Alertas"],
);

fn service(id: &str, adapter: &str, module: Module, url: Option<&str>) -> ServiceStatus {
    ServiceStatus {
        service: ServiceInfo {
            place: None,
            id: id.into(),
            name: id.into(),
            adapter: adapter.into(),
            capabilities: Vec::new(),
            modules: vec![module],
            url: url.map(Into::into),
            runs_on: None,
            health_url: None,
            url_is_page: true,
        },
        health: Health::Up,
        found: Default::default(),
        checked_at: None,
        on_purpose: false,
    }
}

fn catalog() -> SectionCatalog {
    let finance: SectionDeclaration = toml::from_str(
        "id = \"finance\"\nicon = \"wallet\"\norder = 35\nnames = { en = \"Finance\", es = \"Finanzas\", pt = \"Finanças\" }\n",
    )
    .unwrap();
    SectionCatalog::new(vec![finance]).unwrap()
}

fn home(services: &[ServiceStatus], apps: &[App], arrangement: &Arrangement) -> Home {
    home_with(services, apps, &[], arrangement)
}

fn home_with(
    services: &[ServiceStatus],
    apps: &[App],
    installed: &[InstalledApp],
    arrangement: &Arrangement,
) -> Home {
    home_of(&catalog(), services, apps, installed, arrangement)
}

fn home_of(
    sections: &SectionCatalog,
    services: &[ServiceStatus],
    apps: &[App],
    installed: &[InstalledApp],
    arrangement: &Arrangement,
) -> Home {
    build(
        &Sources {
            lang: "pt",
            sections,
            services,
            apps,
            installed,
            attention: Some(&[]),
            sites: &[],
            network_names: NAMES,
            folders: &["family"],
            titles_name: None,
            requests_name: None,
            own_names: (
                "Serviços",
                "Ajustes",
                "Dispositivos",
                "Aprovar um dispositivo",
            ),
            caller: None,
        },
        arrangement,
    )
}

/// What the overview says needs a person, in `module`, from `source`.
fn attention(module: Module, severity: Health, source: Option<&str>) -> Attention {
    Attention {
        kind: paapeos_core::api::AttentionKind::Alert,
        severity,
        title: "alfa".into(),
        detail: "memory over its limit".into(),
        module,
        suggestion: None,
        source: source.map(Into::into),
        ..Attention::default()
    }
}

/// A home whose services have these states, and what the overview said.
fn watching(states: &[Health], attention: Option<&[Attention]>) -> Home {
    let services: Vec<ServiceStatus> = states
        .iter()
        .enumerate()
        .map(|(i, health)| ServiceStatus {
            health: *health,
            ..service(&format!("alfa-{i:02}"), "http", Module::Infra, None)
        })
        .collect();
    build(
        &Sources {
            lang: "pt",
            sections: &catalog(),
            services: &services,
            apps: &[],
            installed: &[],
            attention,
            sites: &[],
            network_names: NAMES,
            folders: &[],
            titles_name: None,
            requests_name: None,
            own_names: ("Serviços", "Ajustes", "Dispositivos", "Aprovar"),
            caller: None,
        },
        &Arrangement::default(),
    )
}

/// An app installed in the section of the finances, with a screen of its own
/// or only its tile.
fn installed(id: &str, screen: bool) -> InstalledApp {
    let manifest = include_str!("../../../../paapeos-core/src/apps/manifest/fixtures/link.toml")
        .replace("\"wiki\"", &format!("\"{id}\""))
        .replace("section = \"apps\"", "section = \"finance\"");
    let mut manifest = paapeos_core::apps::Manifest::from_toml(&manifest).unwrap();
    if screen {
        manifest.app.places = vec![paapeos_core::apps::LocalId::new("all").unwrap()];
    }
    InstalledApp {
        manifest,
        state: AppState::Enabled,
        grants: paapeos_core::apps::Grants::default(),
        ungranted: Vec::new(),
        endpoint: None,
        service: None,
        installed_by: "owner".into(),
        installed_at: 0,
        updated_at: 0,
        revision: 1,
        health: None,
        events_cursor: None,
        origin: None,
    }
}

/// The home opens a group of one: a section whose screen would only name
/// its one app again does not stand before it.
#[test]
fn a_section_that_only_repeats_its_app_leaves_the_app_alone_in_the_group() {
    let of = |apps: &[InstalledApp]| {
        let built = home_with(&[], &[], apps, &Arrangement::default());
        let group = built.groups.iter().find(|g| g.id == "finance").unwrap();
        let keys = group.items.iter().map(|i| built.items[*i].key.clone());
        keys.collect::<Vec<_>>()
    };
    assert_eq!(of(&[]), ["s:finance"]);
    assert_eq!(of(&[installed("money", false)]), ["app:money"]);
    assert_eq!(of(&[installed("money", true)]), ["app:money"]);
    let two = [installed("money", true), installed("bills", true)];
    assert_eq!(of(&two), ["app:money", "app:bills"]);
}

/// What the one app of a section shows in it does not make the section a place
/// of its own when the app has places; when it has none, the section is where
/// it is seen, under the app's drawing.
#[test]
fn a_section_of_one_app_is_that_app() {
    let manifest = include_str!("../../../../paapeos-core/src/apps/manifest/fixtures/http.toml");
    let manifest = paapeos_core::apps::Manifest::from_toml(manifest).unwrap();
    assert!(manifest
        .widgets
        .iter()
        .any(|widget| widget.placement == paapeos_core::apps::Placement::Section));
    let within = |places: &[&str]| {
        let mut app = installed("money", false);
        app.manifest = manifest.clone();
        let places = places
            .iter()
            .map(|id| paapeos_core::apps::LocalId::new(id).unwrap());
        app.manifest.app.places = places.collect();
        app
    };
    let icons = |app: InstalledApp| {
        let built = home_with(&[], &[], &[app], &Arrangement::default());
        let places = built.items.iter().filter(|item| item.is_place());
        let own = places.filter(|item| item.section.as_deref() == Some("finance"));
        own.map(|item| item.key.clone()).collect::<Vec<_>>()
    };
    assert_eq!(icons(within(&["bills"])), ["app:personal-finance"]);
    assert_eq!(icons(within(&[])), ["s:finance"]);
}

/// A section that names personal data, which keeps it private, is its app all
/// the same while no service gives that data; with one, it is a place.
#[test]
fn a_private_section_no_service_feeds_is_its_app() {
    let mut finance = catalog().get("finance").unwrap().clone();
    finance.audience = paapeos_core::model::Audience::Member;
    finance.shows = Some(Capability::Finance);
    finance.readers = Some(toml::from_str("people = [\"ana\"]").unwrap());
    let sections = SectionCatalog::new(vec![finance]).unwrap();
    let ana = Principal {
        name: "ana".into(),
        role: paapeos_core::model::Role::Member,
    };
    let icons = |services: &[ServiceStatus]| {
        let apps = [installed("money", true)];
        let sources = Sources {
            lang: "pt",
            sections: &sections,
            services,
            apps: &[],
            installed: &apps,
            attention: Some(&[]),
            sites: &[],
            network_names: NAMES,
            folders: &[],
            titles_name: None,
            requests_name: None,
            own_names: ("Serviços", "Ajustes", "Dispositivos", "Aprovar"),
            caller: Some(&ana),
        };
        let built = build(&sources, &Arrangement::default());
        let places = built.items.iter().filter(|item| item.is_place());
        let own = places.filter(|item| item.section.as_deref() == Some("finance"));
        own.map(|item| item.key.clone()).collect::<Vec<_>>()
    };
    assert_eq!(icons(&[]), ["app:money"]);
    let mut ledger = service("ledger", "http", Module::Apps, None);
    ledger.service.capabilities = vec![Capability::Finance];
    assert!(icons(&[ledger]).contains(&"s:finance".to_string()));
}

#[test]
fn a_home_watches_its_apps_and_the_modules_something_feeds() {
    let states = [Health::Up, Health::Down, Health::Unknown];
    // The module comes first in its group, then its services.
    let built = watching(&states, Some(&[]));
    let all = [Health::Up, Health::Up, Health::Down, Health::Unknown];
    assert_eq!(built.watched(), all);
    // Without the overview nobody knows how the module is.
    let built = watching(&states, None);
    assert_eq!(built.watched()[0], Health::Unknown);
    assert_eq!(built.watched().len(), 4);
}

#[test]
fn what_needs_attention_is_on_the_home_once() {
    let of = |attention: &[Attention]| watching(&[Health::Up, Health::Down], Some(attention));
    let state = |built: &Home, key: &str| {
        let item = built.items.iter().find(|item| item.key == key);
        item.unwrap().health
    };
    let infra = |severity, source| attention(Module::Infra, severity, source);
    // In its module, the worst of them.
    let built = of(&[
        infra(Health::Degraded, None),
        infra(Health::Down, Some("alfa-00")),
        infra(Health::Degraded, None),
    ]);
    assert_eq!(state(&built, "sys:network"), Some(Health::Down));
    // The app of the service says it already.
    let built = of(&[infra(Health::Down, Some("alfa-01"))]);
    assert_eq!(state(&built, "sys:network"), Some(Health::Up));
    // One no app shows is said by the services, and never lost.
    let built = of(&[attention(Module::Apps, Health::Degraded, None)]);
    assert_eq!(state(&built, "sys:services"), Some(Health::Degraded));
    assert!(built.watched().contains(&Health::Degraded));
    // A module nothing feeds is watched once something in it needs it.
    let built = of(&[]);
    assert_eq!(state(&built, "m:storage"), None);
    let built = of(&[attention(Module::Storage, Health::Degraded, None)]);
    assert_eq!(state(&built, "m:storage"), Some(Health::Degraded));
}

#[test]
fn past_sixty_things_a_piece_of_the_ring_is_a_group() {
    assert_eq!(watching(&[Health::Up; 59], Some(&[])).watched().len(), 60);
    let mut states = [Health::Up; 60];
    states[7] = Health::Degraded;
    let built = watching(&states, Some(&[]));
    assert_eq!(built.watched(), [Health::Degraded]);
}

#[test]
fn a_tile_shows_the_app_that_needs_somebody() {
    let face = |states: &[Health]| {
        let built = watching(states, Some(&[]));
        let group = built.groups.iter().find(|group| group.id == "network");
        group.unwrap().face(&built.items).unwrap().key.clone()
    };
    assert_eq!(face(&[Health::Up; 3]), "sys:network");
    assert_eq!(
        face(&[Health::Degraded, Health::Down, Health::Down]),
        "svc:alfa-01"
    );
}

fn item<'a>(home: &'a Home, key: &str) -> Option<&'a Item> {
    home.items.iter().find(|item| item.key == key)
}

/// The names of what stands on `shelf`, in order.
fn shelf(home: &Home, shelf: Shelf) -> Vec<&str> {
    let mut places: Vec<&Item> = if shelf == Shelf::Everyday {
        // In the order the dock and a phone's home have them too.
        home.every_day().iter().map(|i| &home.items[*i]).collect()
    } else {
        let on = home.items.iter().filter(|i| i.stand == Stand::On(shelf));
        on.collect()
    };
    if shelf == Shelf::System {
        places.sort_by_key(|item| {
            let module = match item.open {
                Open::Module(module) => Some(module),
                Open::Network(_) => Some(Module::Network),
                _ => None,
            };
            let rank = paapeos_core::shell::launcher::rank(module);
            (item.open == Open::Settings, rank)
        });
    }
    places.into_iter().map(|one| one.name.as_str()).collect()
}

fn group<'a>(home: &'a Home, id: &str) -> Option<&'a Group> {
    home.groups.iter().find(|group| group.id == id)
}

fn keys(home: &Home, group: &Group) -> Vec<String> {
    let keys = group.items.iter().map(|i| home.items[*i].key.clone());
    keys.collect()
}

#[test]
fn the_network_is_one_place_and_its_parts_are_found() {
    let built = home(&[], &[], &Arrangement::default());
    for part in ["infra", "networking", "monitoring"] {
        assert!(group(&built, part).is_none(), "{part}");
    }
    assert_eq!(keys(&built, group(&built, "network").unwrap()), [NETWORK]);
    let place = item(&built, NETWORK).unwrap();
    assert_eq!(
        (place.name.as_str(), &place.open),
        ("Rede", &Open::Network(NetworkTab::Map))
    );
    // Each of the four from before is a tab: in the search, beside its place.
    // It is still found by its old name, which is a word of the search now.
    for (key, name, word) in [
        ("sys:topology", "Mapa", "topologia"),
        ("m:infra", "Máquinas", "infraestrutura"),
        ("m:network", "Endereços", "dns"),
        ("m:networking", "Conexão", "conectividade"),
        ("m:monitoring", "Alertas", "monitoramento"),
    ] {
        let tab = item(&built, key).unwrap();
        assert_eq!(tab.name, name);
        assert_eq!(tab.stand, Stand::Within("Rede".into()), "{key}");
        assert!(tab.words.join(" ").contains(word), "{key}: {word}");
    }
}

#[test]
fn the_launcher_has_places_and_the_programs_are_in_one_folder() {
    let services = [
        service(
            "grafana",
            "web",
            Module::Monitoring,
            Some("https://grafana.example.org"),
        ),
        service("photos", "immich", Module::Media, None),
    ];
    let built = home(&services, &[], &Arrangement::default());
    assert_eq!(
        shelf(&built, Shelf::Everyday),
        ["Mídia", "Finanças", "Código"]
    );
    assert_eq!(
        shelf(&built, Shelf::System),
        [
            "Rede",
            "Armazenamento",
            "Segurança",
            "Cofre",
            "Agentes",
            "Modelos",
            "Tarefas",
            "Ajustes"
        ]
    );
    assert_eq!(
        shelf(&built, Shelf::Tools),
        ["grafana", "photos", "Serviços"]
    );
    // What is of the devices is in the settings.
    let devices = item(&built, "sys:devices").unwrap();
    assert_eq!(devices.stand, Stand::Within("Ajustes".into()));
    // No group holds a program, and what fails there still marks it.
    assert!(built.groups.iter().all(|group| !keys(&built, group)
        .iter()
        .any(|key| key.starts_with("svc:"))));
    // The groups of every day come before the system's.
    let first: Vec<&str> = built.pages[0]
        .iter()
        .map(|g| built.groups[*g].id.as_str())
        .collect();
    assert_eq!(&first[..3], ["media", "finance", "code"]);
}

#[test]
fn an_operator_moves_a_service_or_a_link() {
    let url = Some("https://plex.example.org");
    let of = |place: Option<Shelf>| {
        let mut plex = service("plex", "plex", Module::Media, url);
        plex.service.place = place;
        let link = App {
            place,
            ..link("Wiki", "https://wiki.example.org", AppSource::Declared)
        };
        home(&[plex], &[link], &Arrangement::default())
    };
    let everyday = of(Some(Shelf::Everyday));
    let media = group(&everyday, "media").unwrap();
    assert_eq!(keys(&everyday, media), ["m:media", "svc:plex"]);
    assert!(shelf(&everyday, Shelf::Everyday).contains(&"Wiki"));
    assert_eq!(
        item(&of(Some(Shelf::System)), "web:wiki").unwrap().stand,
        Stand::On(Shelf::System)
    );
    let hidden = of(Some(Shelf::Hidden));
    assert!(item(&hidden, "svc:plex").is_none() && item(&hidden, "web:wiki").is_none());
    assert_eq!(
        item(&of(None), "svc:plex").unwrap().stand,
        Stand::On(Shelf::Tools)
    );
}

fn link(name: &str, url: &str, source: AppSource) -> App {
    App {
        place: None,
        name: name.into(),
        url: url.into(),
        category: "apps".into(),
        source,
        health: Health::Up,
        sign_in: None,
        found: Default::default(),
        checked_at: None,
    }
}

#[test]
fn the_same_program_is_told_once() {
    let services = [
        service("alerts", "alertmanager", Module::Monitoring, None),
        service("board", "web", Module::Apps, Some("http://192.0.2.10:3000")),
    ];
    let found = |name: &str| link(name, &format!("https://{name}/"), AppSource::Discovered);
    let links = [
        // By the name of the service, at its address, and twice in a cluster.
        found("alerts.example.org"),
        link("Kanban", "https://192.0.2.10:3000", AppSource::Declared),
        found("wiki.example.org"),
        found("wiki.other.example.org"),
        // Of the same machine and on another port, it is another one.
        link("Photos", "http://192.0.2.10:2283", AppSource::Declared),
    ];
    let built = home(&services, &links, &Arrangement::default());
    let tools: Vec<&str> = built
        .items
        .iter()
        .filter(|item| item.is_tool())
        .map(|item| item.key.as_str())
        .collect();
    assert_eq!(
        tools,
        [
            "svc:alerts",
            "svc:board",
            "web:wiki-example-org",
            "web:photos"
        ]
    );
    // A service without a page of its own opens the one its link knows.
    assert_eq!(
        item(&built, "svc:alerts").unwrap().open,
        Open::Url("https://alerts.example.org/".into())
    );
}

#[test]
fn the_vault_and_its_service_are_one_place() {
    let mut vault = service(
        "vaultwarden",
        "vaultwarden",
        Module::Vault,
        Some("https://vault.example.org"),
    );
    vault.service.name = "Cofre (Vaultwarden)".into();
    vault.service.capabilities = vec![Capability::Vault];
    let built = home(&[vault], &[], &Arrangement::default());
    let place = item(&built, "m:vault").unwrap();
    assert_eq!(place.name, "Cofre");
    assert_eq!(place.icon, icons::Icon::Logo("vaultwarden"));
    assert_eq!(place.open, Open::Module(Module::Vault));
    assert_eq!(place.health, Some(Health::Up));
    assert!(place.words.join(" ").contains("vaultwarden"));
    // The service is part of the place, not a second icon in the tools or
    // in the search.
    assert_eq!(item(&built, "svc:vaultwarden").unwrap().stand, Stand::Same);
    assert!(!shelf(&built, Shelf::Tools)
        .iter()
        .any(|name| name.to_lowercase().contains("cofre")));
    let visible: Vec<&Item> = built
        .items
        .iter()
        .filter(|item| item.stand != Stand::Same && item.name.to_lowercase().contains("cofre"))
        .collect();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].key, "m:vault");
    let menu = menu_of(&built);
    assert_eq!(
        menu.iter().filter(|line| line.contains("m:vault")).count(),
        1
    );
    assert!(menu.iter().all(|line| !line.contains("svc:vaultwarden")));
}

#[test]
fn a_service_whose_address_is_no_page_opens_its_page_here() {
    let mut api = service(
        "models",
        "openai",
        Module::Ml,
        Some("http://models.example.org/v1"),
    );
    api.service.url_is_page = false;
    let built = home(&[api], &[], &Arrangement::default());
    let item = item(&built, "svc:models").unwrap();
    assert_eq!(item.open, Open::Service("models".into()));
    assert_eq!(
        built.located["svc:models"].address.as_deref(),
        Some("models.example.org")
    );
}

/// A service that only reports certificates stands in Settings, not in the
/// folder of the tools.
#[test]
fn a_service_that_only_reports_certificates_is_no_tool() {
    let mut certificates = service("certificates", "certificate-files", Module::Security, None);
    certificates.service.capabilities = vec![Capability::Certificates];
    let built = home(&[certificates], &[], &Arrangement::default());
    assert!(item(&built, "svc:certificates").is_none());
}

/// What a service answers this server at may be an address of a cluster alone:
/// its icon opens the host in front of it, and never that address.
#[test]
fn an_icon_never_opens_an_address_that_no_browser_reaches() {
    let inside = "http://wiki.media.svc:3000";
    let mut wiki = service("wiki", "web", Module::Apps, Some(inside));
    let of = |one: &ServiceStatus, links: &[App]| {
        let built = home(std::slice::from_ref(one), links, &Arrangement::default());
        let open = item(&built, "svc:wiki").unwrap().open.clone();
        (built, open)
    };
    // Nobody knows its door: its own sheet, or the page of the link that is it.
    assert_eq!(of(&wiki, &[]).1, Open::Service("wiki".into()));
    let page = "https://pages.example.org/wiki";
    let same = [link("Wiki", page, AppSource::Declared)];
    assert_eq!(of(&wiki, &same).1, Open::Url(page.into()));
    // The link at the door is the same program, whatever it is called.
    wiki.found.opens = Some("https://wiki.example.org".into());
    wiki.found.machines = vec!["rack-1".into(), "rack-2".into()];
    let door = "https://wiki.example.org";
    let links = [
        link("Encyclopedia", door, AppSource::Declared),
        link("Notes", "http://notes.media.svc:80", AppSource::Declared),
    ];
    let (built, open) = of(&wiki, &links);
    assert_eq!(open, Open::Url(door.into()));
    assert!(item(&built, "web:encyclopedia").is_none());
    let notes = item(&built, "web:notes").unwrap();
    assert_eq!(notes.open, Open::Module(Module::Apps));
    let at = &built.located["svc:wiki"];
    assert_eq!(at.machines, ["rack-1", "rack-2"]);
    assert_eq!(at.address.as_deref(), Some("wiki.example.org"));
    assert_eq!(built.located["web:notes"], Located::default());
}

#[test]
fn a_shared_folder_is_inside_the_files() {
    let folder = |id: &str| {
        let mut one = service(id, "smb", Module::Apps, Some("smb://192.0.2.20/x"));
        one.service.capabilities = vec![Capability::Files];
        one
    };
    let services = [folder("family"), folder("private")];
    // Without a section of the files nothing holds it but the tools.
    let bare = home(&services, &[], &Arrangement::default());
    assert_eq!(
        item(&bare, "svc:family").unwrap().stand,
        Stand::On(Shelf::Tools)
    );
    let files: SectionDeclaration = toml::from_str(
        "id = \"files\"\nicon = \"files\"\norder = 35\nnames = { en = \"Files\", es = \"Archivos\", pt = \"Arquivos\" }\n",
    )
    .unwrap();
    let sections = SectionCatalog::new(vec![files]).unwrap();
    let built = home_of(&sections, &services, &[], &[], &Arrangement::default());
    let person = |role| Principal {
        name: "kid".into(),
        role,
    };
    // Who may not add one is not told of the folder of somebody else.
    for (role, told) in [
        (paapeos_core::model::Role::Viewer, false),
        (paapeos_core::model::Role::Operator, true),
    ] {
        let seen = build(
            &Sources {
                lang: "pt",
                sections: &sections,
                services: &services,
                apps: &[],
                installed: &[],
                attention: Some(&[]),
                sites: &[],
                network_names: NAMES,
                folders: &["family"],
                titles_name: None,
                requests_name: None,
                own_names: ("Ferramentas", "Ajustes", "Dispositivos", "Aprovar"),
                caller: Some(&person(role)),
            },
            &Arrangement::default(),
        );
        assert!(item(&seen, "svc:family").is_some());
        assert_eq!(item(&seen, "svc:private").is_some(), told);
    }
    for (key, open) in [
        ("svc:family", Open::Folder("family".into())),
        // Not theirs to read: only what the registry says of it.
        ("svc:private", Open::Service("private".into())),
    ] {
        let one = item(&built, key).unwrap();
        assert_eq!(one.stand, Stand::Within("Arquivos".into()));
        assert_eq!(one.open, open);
    }
    assert_eq!(keys(&built, group(&built, "files").unwrap()), ["s:files"]);
}

#[test]
fn a_section_and_its_application_are_one_icon() {
    let one = home_with(
        &[],
        &[],
        &[installed("money", true)],
        &Arrangement::default(),
    );
    let app = item(&one, "app:money").unwrap();
    // Called as the section is, and found by its own name too.
    assert_eq!(
        (app.name.as_str(), &app.stand),
        ("Finanças", &Stand::On(Shelf::Everyday))
    );
    assert!(app
        .words
        .iter()
        .any(|word| word != "money" && word != "Finanças"));
    assert_eq!(item(&one, "s:finance").unwrap().stand, Stand::Same);
    // With two, each has its own.
    let apps = [installed("money", true), installed("bills", true)];
    let two = home_with(&[], &[], &apps, &Arrangement::default());
    let shown = |key: &str| item(&two, key).unwrap().is_place();
    assert!(shown("app:money") && shown("app:bills") && !shown("s:finance"));
}

#[test]
fn what_a_person_arranged_by_hand_stays() {
    let services = [
        service("plex", "plex", Module::Media, None),
        service("sonarr", "sonarr", Module::Media, None),
        service("prom", "prometheus", Module::Monitoring, None),
    ];
    let mut arrangement = Arrangement {
        dock: vec!["m:infra".into(), "svc:prom".into()],
        pages: vec![
            vec!["code".into(), "infra".into(), "media".into()],
            vec!["network".into(), "monitoring".into(), "vault".into()],
        ],
        ..Arrangement::default()
    };
    let page = |home: &Home, at: usize| -> Vec<String> {
        let groups = home.pages[at].iter();
        groups.map(|g| home.groups[*g].id.clone()).collect()
    };
    let built = home(&services, &[], &arrangement);
    // The network is where the first of its parts was, once.
    assert_eq!(page(&built, 0), ["code", "network", "media"]);
    assert_eq!(page(&built, 1)[0], "vault");
    let dock: Vec<&str> = built
        .dock
        .iter()
        .map(|i| built.items[*i].key.as_str())
        .collect();
    assert_eq!(dock, ["m:infra", "svc:prom"]);
    // What they moved, ordered or named is as they left it.
    arrangement
        .places
        .insert("svc:prom".into(), "monitoring".into());
    arrangement
        .order
        .insert("media".into(), vec!["svc:plex".into(), "m:media".into()]);
    let built = home(&services, &[], &arrangement);
    assert_eq!(
        keys(&built, group(&built, "media").unwrap()),
        ["svc:plex", "m:media"]
    );
    assert_eq!(
        keys(&built, group(&built, "monitoring").unwrap()),
        ["svc:prom"]
    );
    assert_eq!(page(&built, 1)[..2], ["monitoring", "vault"]);
}

/// The keys of `at`, which are places of `home`.
fn keys_at(home: &Home, at: &[usize]) -> Vec<String> {
    at.iter().map(|i| home.items[*i].key.clone()).collect()
}

#[test]
fn projects_and_the_code_host_stand_inside_code() {
    let sections = SectionCatalog::default().with_implicit("projects");
    let mut git = service(
        "git",
        "forgejo",
        Module::Code,
        Some("https://git.example.org"),
    );
    git.service.capabilities = vec![Capability::Code, Capability::Projects];
    let built = home_of(&sections, &[git], &[], &[], &Arrangement::default());
    let projects = item(&built, "s:projects").unwrap();
    assert_eq!(projects.stand, Stand::Within("Código".into()));
    assert!(group(&built, "projects").is_none());
    let host = item(&built, "svc:git").unwrap();
    assert_eq!(host.stand, Stand::Within("Código".into()));
    let menu = menu_of(&built);
    assert!(
        menu.iter()
            .all(|line| !line.contains("s:projects") && !line.contains("svc:git")),
        "{menu:?}"
    );
    let shown = menu::view(&built.menu, |area| area.slug().to_string());
    let places: Vec<_> = shown.groups.iter().flat_map(|g| g.places.iter()).collect();
    let code = places.iter().find(|place| place.key == "m:code").unwrap();
    assert_eq!(code.stands_for, ["code", "projects"]);
}

#[test]
fn the_dock_has_the_places_of_every_day_and_what_a_person_puts_there() {
    let built = home(&[], &[], &Arrangement::default());
    let own = ["m:media", "s:finance", "m:code"];
    assert_eq!(keys_at(&built, &built.everyday), own);
    assert!(built.dock.is_empty());
    let today: Vec<&str> = built.today().map(|item| item.key.as_str()).collect();
    assert_eq!(today, own);
    // One they put there stands in their order, once; one they took off does
    // not come back; and one off the home screen is not in the dock either.
    let built = home(
        &[],
        &[],
        &Arrangement {
            dock: vec!["sys:network".into(), "s:finance".into()],
            undocked: vec!["m:media".into()],
            hidden: vec!["m:code".into()],
            ..Arrangement::default()
        },
    );
    assert!(built.everyday.is_empty());
    assert_eq!(keys_at(&built, &built.dock), ["sys:network", "s:finance"]);
    let today: Vec<&str> = built.today().map(|item| item.key.as_str()).collect();
    assert_eq!(today, ["m:media", "s:finance"]);
}

#[test]
fn the_home_shows_only_the_groups_a_person_made_something_of() {
    let of = |arrangement: &Arrangement| -> Vec<String> {
        let built = home(&[], &[], arrangement);
        let shown = built.shown();
        assert!(shown.iter().all(|page| !page.is_empty()));
        let shown = shown.iter().flatten();
        shown.map(|g| built.groups[*g].id.clone()).collect()
    };
    let pages = |ids: &[&str]| Arrangement {
        pages: vec![ids.iter().map(|id| (*id).to_string()).collect()],
        ..Arrangement::default()
    };
    assert!(of(&Arrangement::default()).is_empty());
    // Any change keeps the pages as they were drawn: in the order the server
    // gives now, or gave before, they are nobody's.
    assert!(of(&pages(&["media", "finance", "code", "network"])).is_empty());
    assert!(of(&pages(&["agents", "infra", "storage", "network"])).is_empty());
    // In another one they are the person's, and only those they were.
    assert_eq!(of(&pages(&["code", "media"])), ["code", "media"]);
    // A name, an app put there and an order make a group theirs.
    let mut own = pages(&["media", "finance", "own:1"]);
    own.groups.push(OwnGroup {
        id: "own:1".into(),
        name: "Mine".into(),
    });
    assert_eq!(of(&own), ["own:1"]);
    own.names.insert("finance".into(), "Money".into());
    assert_eq!(of(&own), ["finance", "own:1"]);
    own.places.insert("m:code".into(), "media".into());
    assert_eq!(of(&own), ["media", "finance", "own:1"]);
}

#[test]
fn every_section_is_a_group_but_the_shells_own_parts() {
    let built = home(&[], &[], &Arrangement::default());
    let ids: Vec<&str> = built.groups.iter().map(|g| g.id.as_str()).collect();
    assert!(ids.contains(&"media") && ids.contains(&"finance"));
    assert!(!ids.contains(&"overview") && !ids.contains(&"apps") && !ids.contains(&"services"));
    assert!(ids.contains(&"network") && !ids.contains(&"infra"));
    let finance = built.groups.iter().find(|g| g.id == "finance").unwrap();
    assert_eq!(finance.name, "Finanças");
    assert_eq!(
        built.items[finance.items[0]].open,
        Open::Section("finance".into())
    );
    // Six groups a page at most, every group on a page.
    assert!(built.pages.iter().all(|p| p.len() <= 6));
    assert_eq!(
        built.pages.iter().map(Vec::len).sum::<usize>(),
        built.groups.len()
    );
    assert!(built.dock.is_empty());
}

#[test]
fn services_stand_behind_the_group_of_their_module_with_their_logo() {
    let services = [
        service(
            "plex",
            "plex",
            Module::Media,
            Some("https://plex.example.org"),
        ),
        service("prom", "prometheus", Module::Monitoring, None),
    ];
    let apps = [App {
        place: None,
        name: "Plex".into(),
        url: "https://plex.example.org/".into(),
        category: "media".into(),
        source: AppSource::Declared,
        health: Health::Up,
        sign_in: None,
        found: Default::default(),
        checked_at: None,
    }];
    let built = home(&services, &apps, &Arrangement::default());
    let media = group(&built, "media").unwrap();
    assert_eq!(keys(&built, media), ["m:media"]);
    // The web app at the same address is the service: shown once.
    assert_eq!(media.behind.len(), 1);
    let plex = &built.items[media.behind[0]];
    assert_eq!(plex.icon, icons::Icon::Logo("plex"));
    assert_eq!(plex.open, Open::Url("https://plex.example.org".into()));
    let prom = built.items.iter().find(|i| i.key == "svc:prom").unwrap();
    assert_eq!(prom.open, Open::Service("prom".into()));
}

#[test]
fn a_member_has_a_tile_for_each_service_they_are_served() {
    let sections = SectionCatalog::new(vec![toml::from_str(
        "id = \"family\"\nicon = \"games\"\norder = 35\naudience = \"member\"\nnames = { en = \"Family\", es = \"Familia\", pt = \"Família\" }\n",
    )
    .unwrap()])
    .unwrap();
    let kid = Principal {
        name: "kid".into(),
        role: paapeos_core::model::Role::Member,
    };
    let services = [
        service(
            "plex",
            "plex",
            Module::Media,
            Some("https://plex.example.org"),
        ),
        service("prom", "prometheus", Module::Monitoring, None),
    ];
    let app = |name: &str, url: &str| App {
        place: None,
        name: name.into(),
        url: url.into(),
        category: "family".into(),
        source: AppSource::Declared,
        health: Health::Up,
        sign_in: None,
        found: Default::default(),
        checked_at: None,
    };
    // The last two are known by name alone; one of them is a service.
    let apps = [
        app("Plex", "https://plex.example.org/"),
        app(&services[1].service.name, ""),
        app("Album", ""),
    ];
    let built = build(
        &Sources {
            lang: "en",
            sections: &sections,
            services: &services,
            apps: &apps,
            installed: &[],
            attention: Some(&[]),
            sites: &[],
            network_names: NAMES,
            folders: &[],
            titles_name: Some("Films and series"),
            requests_name: None,
            own_names: ("Services", "Settings", "Devices", "Approve a device"),
            caller: Some(&kid),
        },
        &Arrangement::default(),
    );
    let keys: Vec<&str> = built.items.iter().map(|item| item.key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "s:family",
            "sys:titles",
            "svc:plex",
            "svc:prom",
            "web:album",
            "sys:settings",
            "sys:devices",
            "sys:approve"
        ]
    );
    // Films and series are theirs to open all the same (ADR 64).
    assert_eq!(built.items[1].open, Open::Titles);
    assert_eq!(built.items[1].section, None);
    // Media is no section of theirs: the tile goes by its category.
    assert_eq!(built.items[2].section.as_deref(), Some("family"));
    assert_eq!(
        built.items[2].open,
        Open::Url("https://plex.example.org".into())
    );
    // No address to open, and the Services explorer is not theirs.
    assert_eq!(built.items[3].open, Open::Nothing);
    assert_eq!(built.items[3].section, None);
    assert_eq!(built.items[4].open, Open::Nothing);
    assert_eq!(built.items[4].health, Some(Health::Up));
}

#[test]
fn a_service_of_no_module_goes_where_its_category_says() {
    let mut backup = service(
        "sync",
        "web",
        Module::Media,
        Some("http://sync.example.org"),
    );
    backup.service.modules.clear();
    let app = |category: &str| App {
        place: None,
        name: "Sync".into(),
        url: "http://sync.example.org/".into(),
        category: category.into(),
        source: AppSource::Declared,
        health: Health::Up,
        sign_in: None,
        found: Default::default(),
        checked_at: None,
    };
    for (category, group) in [
        ("mídia", Some("media")),
        ("FINANZAS", Some("finance")),
        ("other", None),
    ] {
        let built = home(&[backup.clone()], &[app(category)], &Arrangement::default());
        let at = built
            .groups
            .iter()
            .find(|g| g.behind.iter().any(|i| built.items[*i].key == "svc:sync"));
        assert_eq!(at.map(|g| g.id.as_str()), group, "{category}");
    }
}

#[test]
fn films_and_series_are_offered_only_to_who_has_some_to_open() {
    let key = |home: &Home| home.items.iter().any(|item| item.key == "sys:titles");
    assert!(!key(&home(&[], &[], &Arrangement::default())));
    let sections = catalog();
    let built = build(
        &Sources {
            lang: "pt",
            sections: &sections,
            services: &[],
            apps: &[],
            installed: &[],
            attention: Some(&[]),
            sites: &[],
            network_names: NAMES,
            folders: &["family"],
            titles_name: Some("Filmes e séries"),
            requests_name: None,
            own_names: (
                "Serviços",
                "Ajustes",
                "Dispositivos",
                "Aprovar um dispositivo",
            ),
            caller: Some(&Principal {
                name: "vi".into(),
                role: paapeos_core::model::Role::Viewer,
            }),
        },
        &Arrangement::default(),
    );
    assert!(key(&built));
    let media = built.groups.iter().find(|group| group.id == "media");
    assert!(media.is_some_and(|group| group
        .items
        .iter()
        .any(|i| built.items[*i].key == "sys:titles")));
}

#[test]
fn an_app_known_by_its_host_is_called_by_its_first_part() {
    assert_eq!(short_name("grafana.example.org"), "grafana");
    assert_eq!(short_name("My wiki 2.0"), "My wiki 2.0");
    assert_eq!(short_name("Plex"), "Plex");
}

#[test]
fn a_module_is_found_by_what_it_holds() {
    let built = home(&[], &[], &Arrangement::default());
    let network = built.items.iter().find(|i| i.key == "m:network").unwrap();
    assert!(network.words.join(" ").contains("dns"));
}

#[test]
fn the_arrangement_moves_renames_orders_hides_and_docks() {
    let services = [service("plex", "plex", Module::Media, None)];
    let mut arrangement = Arrangement {
        dock: vec!["svc:plex".into(), "svc:gone".into()],
        groups: vec![OwnGroup {
            id: "own:1".into(),
            name: "Mine".into(),
        }],
        pages: vec![vec!["own:1".into(), "media".into(), "nowhere".into()]],
        hidden: vec!["m:code".into()],
        ..Arrangement::default()
    };
    arrangement.places.insert("svc:plex".into(), "own:1".into());
    arrangement.names.insert("media".into(), "Films".into());
    let built = home(&services, &[], &arrangement);
    assert_eq!(built.items[built.dock[0]].key, "svc:plex");
    assert_eq!(built.dock.len(), 1);
    let first: Vec<&str> = built.pages[0]
        .iter()
        .map(|g| built.groups[*g].id.as_str())
        .collect();
    assert_eq!(&first[..2], ["own:1", "media"]);
    let own = built.groups.iter().find(|g| g.id == "own:1").unwrap();
    assert_eq!(built.items[own.items[0]].key, "svc:plex");
    assert!(built.groups.iter().any(|g| g.name == "Films"));
    let code = built.groups.iter().find(|g| g.id == "code").unwrap();
    assert!(code.items.is_empty());
    assert_eq!(built.items[built.hidden[0]].key, "m:code");
    // Still valid as preferences.
    let prefs = Prefs {
        arrangement,
        ..Prefs::default()
    };
    assert!(Prefs::parse(&prefs.to_value().to_string()).is_ok());
}

#[test]
fn a_problem_marks_its_group() {
    let mut down = service("plex", "plex", Module::Media, None);
    down.health = Health::Down;
    let built = home(&[down], &[], &Arrangement::default());
    let media = built.groups.iter().find(|g| g.id == "media").unwrap();
    assert_eq!(media.mark(&built.items), Some(Health::Down));
    let code = built.groups.iter().find(|g| g.id == "code").unwrap();
    assert_eq!(code.mark(&built.items), None);
}

#[test]
fn slugs_are_narrow() {
    assert_eq!(slug("My Wiki (old)"), "my-wiki-old");
    assert_eq!(slug("ÄÖ"), "");
}

/// Behind one name a proxy may keep many programs, each under its path.
#[test]
fn two_programs_of_one_host_are_two() {
    let services = [service(
        "metrics",
        "prometheus",
        Module::Monitoring,
        Some("https://lab.example.org/metrics"),
    )];
    let declared = |name: &str, url: &str| link(name, url, AppSource::Declared);
    let links = [
        declared("Boards", "https://lab.example.org/boards/"),
        declared("Graph", "https://LAB.example.org:443/metrics/graph"),
        declared("Metrics of old", "https://lab.example.org/metrics-old"),
    ];
    let built = home(&services, &links, &Arrangement::default());
    let web = |key: &str| item(&built, key).is_some();
    assert!(web("web:boards") && web("web:metrics-of-old"));
    // A page of the service is the service, which its name finds too.
    assert!(!web("web:graph"));
    let metrics = item(&built, "svc:metrics").unwrap();
    assert!(metrics.words.contains(&"Graph".to_string()));
}

#[test]
fn services_of_one_name_say_which_they_are() {
    let of = |id: &str, name: &str, on: Option<&str>| {
        let mut one = service(id, "alertmanager", Module::Monitoring, None);
        one.service.name = name.into();
        one.service.runs_on = on.map(Into::into);
        one
    };
    let names = |services: &[ServiceStatus]| -> Vec<String> {
        let built = home(services, &[], &Arrangement::default());
        let own = built.items.iter().filter(|one| one.key.starts_with("svc:"));
        own.map(|one| one.name.clone()).collect()
    };
    let apart = [
        of("one", "Alerts", Some("alfa")),
        of("two", "Alerts", Some("beta")),
        of("three", "Checks", None),
    ];
    assert_eq!(names(&apart), ["Alerts (alfa)", "Alerts (beta)", "Checks"]);
    let together = [
        of("one", "Alerts", Some("alfa")),
        of("two", "alerts", Some("alfa")),
    ];
    assert_eq!(names(&together), ["Alerts (one)", "alerts (two)"]);
}

#[test]
fn the_app_of_a_section_stands_where_the_section_does() {
    let bank = App {
        place: Some(Shelf::Everyday),
        ..link("Bank", "https://bank.example.org", AppSource::Declared)
    };
    let built = home_with(
        &[],
        &[bank],
        &[installed("money", true)],
        &Arrangement::default(),
    );
    // In the order of the menu: a link that says no more of itself is a
    // person's own, beside the finances and before the work.
    assert_eq!(
        shelf(&built, Shelf::Everyday),
        ["Mídia", "Finanças", "Bank", "Código"]
    );
}

/// A home with the apps of `installed`, whose sites are at `<id>.example.org`
/// where `links` or `services` were declared with a place.
fn home_sited(
    links: &[App],
    services: &[ServiceStatus],
    installed: &[InstalledApp],
    arrangement: &Arrangement,
) -> Home {
    let declared = links
        .iter()
        .filter_map(|link| Some((link.url.as_str(), link.place?)))
        .chain(services.iter().filter_map(|one| {
            let info = &one.service;
            Some((info.url.as_deref()?, info.place?))
        }));
    let declared: Vec<(&str, Shelf)> = declared.collect();
    let sites = installed.iter().map(|one| {
        let id = one.manifest.app.id.as_str();
        let host = format!("{id}.example.org");
        let site = |(url, place): &(&str, Shelf)| AppSite::new(id, &host, url, *place);
        let site = declared.iter().find_map(site);
        site.unwrap_or_else(|| AppSite::unplaced(id, &host))
    });
    let sites: Vec<AppSite> = sites.collect();
    build(
        &Sources {
            lang: "pt",
            sections: &catalog(),
            services,
            apps: links,
            installed,
            attention: Some(&[]),
            sites: &sites,
            network_names: NAMES,
            folders: &[],
            titles_name: None,
            requests_name: None,
            own_names: ("Ferramentas", "Ajustes", "Dispositivos", "Aprovar"),
            caller: None,
        },
        arrangement,
    )
}

/// The place that an operator gave to the site of an app is the app's: it
/// comes out of the section that hid it, and its icon opens the site.
#[test]
fn an_app_stands_where_its_site_was_put_and_opens_it() {
    let mut board = installed("board", false);
    board.manifest.app.section = paapeos_core::sections::SectionId::new("code").unwrap();
    let at = |name: &str, url: &str, place| App {
        place,
        ..link(name, url, AppSource::Declared)
    };
    let inside = |home: &Home| item(home, "app:board").unwrap().stand.clone();
    let site = "http://board.example.org/today";
    let of = |links: &[App]| {
        let board = std::slice::from_ref(&board);
        home_sited(links, &[], board, &Arrangement::default())
    };

    // Without a place, or at another host, the app stays inside its section.
    for links in [
        vec![],
        vec![at("Tarefas da casa", site, None)],
        vec![at(
            "Tarefas",
            "https://other.example.org",
            Some(Shelf::Everyday),
        )],
        vec![at(
            "Tarefas",
            "https://board.example.org:8443",
            Some(Shelf::Everyday),
        )],
    ] {
        let built = of(&links);
        assert_eq!(inside(&built), Stand::Within("Código".into()), "{links:?}");
        let own = Open::Module(Module::Code);
        assert_eq!(item(&built, "app:board").unwrap().open, own);
    }

    for place in [Shelf::Everyday, Shelf::System, Shelf::Tools] {
        let built = of(&[at("Tarefas", site, Some(place))]);
        let app = item(&built, "app:board").unwrap();
        assert_eq!(app.stand, Stand::On(place));
        // Never in clear, at the page that was declared.
        let url = "https://board.example.org/today".to_string();
        assert_eq!(app.open, Open::Site { url, first: None });
        // One icon, that the name of the link finds too.
        assert_eq!(item(&built, "web:tarefas").unwrap().stand, Stand::Same);
        assert!(app.words.contains(&"Tarefas".to_string()));
        // The code is still a place of its own.
        assert!(item(&built, "m:code").unwrap().is_place());
    }

    let hidden = of(&[at("Tarefas", site, Some(Shelf::Hidden))]);
    assert!(item(&hidden, "app:board").is_none());
    assert!(item(&hidden, "web:tarefas").is_none());
    assert!(item(&hidden, "m:code").unwrap().is_place());
}

#[test]
fn a_service_puts_the_app_of_its_address_too_and_the_section_of_one_app_is_it() {
    let mut shop = service(
        "shop-web",
        "web",
        Module::Apps,
        Some("https://money.example.org"),
    );
    let apps = [installed("money", true)];
    let of = |shop: &ServiceStatus| {
        let services = std::slice::from_ref(shop);
        home_sited(&[], services, &apps, &Arrangement::default())
    };
    shop.service.place = Some(Shelf::System);
    let built = of(&shop);
    let app = item(&built, "app:money").unwrap();
    // The one app of a section that would only name it is called as it is.
    assert_eq!(
        (app.name.as_str(), &app.stand),
        ("Finanças", &Stand::On(Shelf::System))
    );
    assert_eq!(item(&built, "s:finance").unwrap().stand, Stand::Same);
    assert_eq!(item(&built, "svc:shop-web").unwrap().stand, Stand::Same);
    // What the home tells of it is still its first screen's.
    let first = Some(("money".to_string(), "all".to_string()));
    let url = "https://money.example.org".to_string();
    assert_eq!(app.open, Open::Site { url, first });
    // Nowhere: nor by the screen of the section that would name it.
    shop.service.place = Some(Shelf::Hidden);
    let built = of(&shop);
    assert!(item(&built, "app:money").is_none() && item(&built, "svc:shop-web").is_none());
    assert_eq!(item(&built, "s:finance").unwrap().stand, Stand::Same);
    assert!(group(&built, "finance").unwrap().items.is_empty());
}

/// The apps of a home with the app `board`, whose site is at
/// `board.example.org`, and `links`: the key, the name and the place of each
/// icon that is one.
fn beside_the_board(links: &[App], services: &[ServiceStatus]) -> Vec<(String, String, Stand)> {
    let mut board = installed("board", false);
    board.manifest.app.section = paapeos_core::sections::SectionId::new("code").unwrap();
    board.manifest.app.name = "Board".into();
    board.manifest.app.names = paapeos_core::apps::Translations::default();
    let built = home_sited(links, services, &[board], &Arrangement::default());
    let icons = built.items.iter().filter(|one| {
        let kinds = ["app:", "web:", "svc:"];
        one.stand != Stand::Same && kinds.iter().any(|kind| one.key.starts_with(kind))
    });
    icons
        .map(|one| (one.key.clone(), one.name.clone(), one.stand.clone()))
        .collect()
}

/// The name of the app at another host is another program: its place counts,
/// and its name says which of the two it is.
#[test]
fn a_link_called_as_an_app_and_at_another_host_is_another_program() {
    let at = |url: &str, place| App {
        place,
        ..link("board", url, AppSource::Declared)
    };
    let elsewhere = at("https://other.example.org/board", Some(Shelf::Everyday));
    let app = (
        "app:board".to_string(),
        "Board".to_string(),
        Stand::Within("Código".into()),
    );
    let other = (
        "web:board".to_string(),
        "board (other.example.org)".to_string(),
        Stand::On(Shelf::Everyday),
    );
    assert_eq!(beside_the_board(&[elsewhere], &[]), [other, app.clone()]);
    // Without a place the name says what it is, as of any other link.
    let plain = at("https://other.example.org/board", None);
    assert_eq!(beside_the_board(&[plain], &[]), [app]);
}

/// Behind the name of the app's site a proxy may keep other pages, each with a
/// place of its own; and what a cluster finds at the site itself is the app.
#[test]
fn another_page_of_the_host_of_an_app_is_no_second_door_of_it() {
    let at = |name: &str, url: &str, place| App {
        place,
        ..link(name, url, AppSource::Declared)
    };
    let front = at(
        "Tarefas",
        "https://board.example.org",
        Some(Shelf::Everyday),
    );
    let admin = at(
        "Ajustes das tarefas",
        "https://board.example.org/admin",
        Some(Shelf::Tools),
    );
    let found = link(
        "board-web.example.org",
        "http://board.example.org/",
        AppSource::Discovered,
    );
    let icons = beside_the_board(&[front, admin, found], &[]);
    let icons: Vec<(&str, &Stand)> = icons.iter().map(|one| (one.0.as_str(), &one.2)).collect();
    assert_eq!(
        icons,
        [
            ("web:ajustes-das-tarefas", &Stand::On(Shelf::Tools)),
            ("app:board", &Stand::On(Shelf::Everyday)),
        ]
    );
}

/// The program behind the app is called as its link is, and answers at an
/// address of its own: it is among the tools, and the app is one icon.
#[test]
fn the_program_behind_an_app_does_not_take_its_place() {
    let mut own = service(
        "kanban",
        "web",
        Module::Apps,
        Some("http://192.0.2.10:3000"),
    );
    let link = |place| App {
        place: Some(place),
        ..link("Kanban", "https://board.example.org", AppSource::Declared)
    };
    let of = |own: &ServiceStatus, place| {
        let icons = beside_the_board(&[link(place)], std::slice::from_ref(own));
        let icons = icons.into_iter().map(|one| (one.0, one.2));
        icons.collect::<Vec<_>>()
    };
    let app = ("app:board".to_string(), Stand::On(Shelf::Everyday));
    let tool = |shelf| ("svc:kanban".to_string(), Stand::On(shelf));
    assert_eq!(of(&own, Shelf::Everyday), [tool(Shelf::Tools), app.clone()]);
    // What is hidden is hidden whole, and its own place is its own.
    assert!(of(&own, Shelf::Hidden).is_empty());
    own.service.place = Some(Shelf::System);
    assert_eq!(of(&own, Shelf::Everyday), [tool(Shelf::System), app]);
}

/// An app that was removed, or that somebody turned off, leaves its link what
/// it was: a link, in the place it was given.
#[test]
fn the_link_of_an_app_that_is_gone_is_a_link_again() {
    let links = [App {
        place: Some(Shelf::Everyday),
        ..link("Tarefas", "https://board.example.org", AppSource::Declared)
    }];
    let sites =
        [AppSite::new("board", "board.example.org", &links[0].url, Shelf::Everyday).unwrap()];
    let mut off = installed("board", true);
    off.state = AppState::Disabled;
    for installed in [&[][..], &[off]] {
        let catalog = catalog();
        let built = build(
            &Sources {
                lang: "pt",
                sections: &catalog,
                services: &[],
                apps: &links,
                installed,
                attention: Some(&[]),
                sites: &sites,
                network_names: NAMES,
                folders: &[],
                titles_name: None,
                requests_name: None,
                own_names: ("Ferramentas", "Ajustes", "Dispositivos", "Aprovar"),
                caller: None,
            },
            &Arrangement::default(),
        );
        assert!(item(&built, "app:board").is_none());
        let link = item(&built, "web:tarefas").unwrap();
        assert_eq!(link.stand, Stand::On(Shelf::Everyday));
        assert_eq!(link.open, Open::Url("https://board.example.org".into()));
        assert_eq!(link.health, Some(Health::Up));
    }
}

/// Whoever put the link in the dock before still has it there.
#[test]
fn a_link_that_became_an_app_stays_where_a_person_put_it() {
    let mut board = installed("board", true);
    board.manifest.app.section = paapeos_core::sections::SectionId::new("code").unwrap();
    let links = [App {
        place: Some(Shelf::Everyday),
        ..link("Tarefas", "https://board.example.org", AppSource::Declared)
    }];
    let arrangement = Arrangement {
        dock: vec!["web:tarefas".into()],
        ..Arrangement::default()
    };
    let built = home_sited(&links, &[], &[board], &arrangement);
    assert_eq!(keys_at(&built, &built.dock), ["web:tarefas"]);
}

/// The home as `caller` sees it, with the folders they read.
fn home_for(role: paapeos_core::model::Role, folders: &[&str], installed: &[InstalledApp]) -> Home {
    let of = |id: &str| -> SectionDeclaration {
        toml::from_str(&format!(
            "id = \"{id}\"\nicon = \"{id}\"\norder = 35\naudience = \"member\"\nnames = {{ en = \"{id}\", es = \"{id}\", pt = \"{id}\" }}\n"
        ))
        .unwrap()
    };
    let sections = SectionCatalog::new(vec![of("finance"), of("files")]).unwrap();
    build(
        &Sources {
            lang: "pt",
            sections: &sections,
            services: &[],
            apps: &[],
            installed,
            attention: Some(&[]),
            sites: &[],
            network_names: NAMES,
            folders,
            titles_name: None,
            requests_name: None,
            own_names: ("Ferramentas", "Ajustes", "Dispositivos", "Aprovar"),
            caller: Some(&Principal {
                name: "kid".into(),
                role,
            }),
        },
        &Arrangement::default(),
    )
}

/// The server adds the files for every member: who reads none has no icon that
/// opens "there is nothing here".
#[test]
fn the_files_are_an_icon_only_of_who_reads_some() {
    use paapeos_core::model::Role;
    let groups = |home: &Home| -> Vec<String> {
        let shown = home.pages.iter().flatten();
        shown.map(|g| home.groups[*g].id.clone()).collect()
    };
    let nothing = home_for(Role::Member, &[], &[]);
    assert_eq!(groups(&nothing), ["finance"]);
    assert_eq!(shelf(&nothing, Shelf::Everyday), ["finance"]);
    let some = home_for(Role::Member, &["family"], &[installed("money", true)]);
    assert_eq!(groups(&some), ["files", "finance"]);
    assert_eq!(shelf(&some, Shelf::Everyday), ["files", "finance"]);
    let operator = home_for(Role::Operator, &[], &[]);
    let own = shelf(&operator, Shelf::Everyday);
    assert!(own.contains(&"files") && own.contains(&"finance"));
}

#[test]
fn an_app_without_a_screen_in_a_part_of_the_network_is_in_the_network() {
    let mut app = installed("racks", false);
    app.manifest.app.section = paapeos_core::sections::SectionId::new("infra").unwrap();
    let built = home_with(&[], &[], &[app], &Arrangement::default());
    let racks = item(&built, "app:racks").unwrap();
    assert_eq!(racks.stand, Stand::Within("Rede".into()));
    assert_eq!(racks.open, Open::Module(Module::Infra));
}

/// Its link is dropped only for who has the app instead.
#[test]
fn the_link_of_an_app_that_is_off_stays() {
    let mut app = installed("money", true);
    let links = [link(
        "Money",
        "https://money.example.org",
        AppSource::Declared,
    )];
    let of = |app: &InstalledApp| {
        home_with(
            &[],
            &links,
            std::slice::from_ref(app),
            &Arrangement::default(),
        )
    };
    let on = of(&app);
    assert!(item(&on, "web:money").is_none());
    assert!(item(&on, "app:money")
        .unwrap()
        .words
        .contains(&"Money".to_string()));
    app.state = AppState::Disabled;
    assert!(item(&of(&app), "web:money").is_some());
}

/// The menu in words: each group by its slug, with the keys of its places
/// that are on.
fn menu_of(home: &Home) -> Vec<String> {
    let line = |part: &menu::Part| {
        let keys: Vec<&str> = part.shown().map(|slot| slot.item.key.as_str()).collect();
        format!("{}: {}", part.area, keys.join(" "))
    };
    home.menu.iter().map(line).collect()
}

/// A program of the registry that does `does`, at an address of its own.
fn program(id: &str, does: &[Capability], url: Option<&str>) -> ServiceStatus {
    let mut one = service(id, "http", Module::Media, url);
    one.service.capabilities = does.to_vec();
    one
}

#[test]
fn the_menu_has_each_place_once_in_few_groups_by_what_a_person_does() {
    let built = home(&[], &[], &Arrangement::default());
    assert_eq!(
        menu_of(&built),
        [
            "media: m:media",
            "files: m:storage",
            "personal: s:finance",
            "work: m:code m:agents m:ml m:pool",
            "network: sys:network m:security m:vault",
            "system: sys:settings",
        ]
    );
    // Each place of the launcher is there, and once.
    let slots = built.menu.iter().flat_map(|part| part.slots.iter());
    let mut keys: Vec<&str> = slots.map(|slot| slot.item.key.as_str()).collect();
    let places = built.items.iter().filter(|item| item.is_place());
    for place in places {
        assert!(keys.contains(&place.key.as_str()), "{}", place.key);
    }
    let all = keys.len();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), all);
    // The dock and the home of a phone have the places of every day in the
    // order of the menu.
    let today: Vec<&str> = built.today().map(|item| item.key.as_str()).collect();
    assert_eq!(today, ["m:media", "s:finance", "m:code"]);
}

/// What plays the libraries and what obtains what is missing stand beside
/// the media, and not in the folder; what serves them is a tool. Neither
/// the order the registry answers in nor what is stopped moves anything.
#[test]
fn the_programs_a_person_goes_to_stand_beside_the_media() {
    let mut services = vec![
        program(
            "radarr",
            &[Capability::Downloads, Capability::Wanted],
            Some("https://films.example.org"),
        ),
        program(
            "plex",
            &[Capability::Media],
            Some("https://watch.example.org"),
        ),
        program(
            "fetch",
            &[Capability::Downloads],
            Some("https://fetch.example.org"),
        ),
        program(
            "sonarr",
            &[Capability::Wanted],
            Some("https://series.example.org"),
        ),
        // One that no browser opens is not gone to.
        program("library", &[Capability::Media], None),
    ];
    let built = home(&services, &[], &Arrangement::default());
    let menu = menu_of(&built);
    assert_eq!(menu[0], "media: m:media svc:plex svc:radarr svc:sonarr");
    assert_eq!(menu[menu.len() - 1], "system: sys:services sys:settings");
    let does = |key: &str| built.gone_to.get(key).copied();
    assert_eq!(does("svc:plex"), Some(Does::Watch));
    assert_eq!(does("svc:sonarr"), Some(Does::Obtain));
    assert_eq!(does("svc:fetch"), None);
    let in_folder = |key: &str| built.in_folder(item(&built, key).unwrap());
    assert!(in_folder("svc:fetch") && in_folder("svc:library"));
    assert!(!in_folder("svc:plex") && !in_folder("svc:radarr"));
    // They are of nobody's dock by themselves.
    assert_eq!(
        keys_at(&built, &built.everyday),
        ["m:media", "s:finance", "m:code"]
    );
    services.reverse();
    services[1].health = Health::Down;
    let again = home(&services, &[], &Arrangement::default());
    assert_eq!(menu_of(&again), menu);
}

#[test]
fn a_person_orders_the_menu_and_moves_a_place_to_another_group() {
    let order: Vec<String> = vec!["m:pool".into(), "m:gone".into(), "m:code".into()];
    let places = [("m:vault", "personal"), ("m:storage", "nowhere")];
    let kept = paapeos_core::shell::prefs::Menu {
        groups: vec!["work".into(), "of-a-newer-server".into()],
        places: places
            .map(|(key, group)| (key.to_string(), group.to_string()))
            .into(),
        order: [("work".to_string(), order)].into(),
        off: Vec::new(),
    };
    let mut arrangement = Arrangement {
        menu: kept,
        ..Arrangement::default()
    };
    let built = home(&[], &[], &arrangement);
    assert_eq!(
        menu_of(&built),
        [
            "work: m:pool m:code m:agents m:ml",
            "media: m:media",
            "files: m:storage",
            "personal: s:finance m:vault",
            "network: sys:network m:security",
            "system: sys:settings",
        ]
    );
    // One order everywhere: the dock follows the menu.
    assert_eq!(
        keys_at(&built, &built.everyday),
        ["m:code", "m:media", "s:finance"]
    );
    // What they did with the home before is as it was.
    arrangement.dock = vec!["m:vault".into()];
    arrangement.hidden = vec!["m:code".into()];
    let built = home(&[], &[], &arrangement);
    assert_eq!(keys_at(&built, &built.dock), ["m:vault"]);
    assert_eq!(keys_at(&built, &built.everyday), ["m:media", "s:finance"]);
    assert_eq!(menu_of(&built)[0], "work: m:pool m:code m:agents m:ml");
}

/// A module turned off is out of the menu, of the search and of the home,
/// with its parts, and comes back whole when it is turned on.
#[test]
fn a_module_turned_off_is_out_of_everything_until_it_is_on_again() {
    let tools = [
        service(
            "grafana",
            "grafana",
            Module::Monitoring,
            Some("https://graphs.example.org"),
        ),
        program(
            "plex",
            &[Capability::Media],
            Some("https://watch.example.org"),
        ),
    ];
    let mut arrangement = Arrangement {
        dock: vec!["m:ml".into(), "m:vault".into()],
        ..Arrangement::default()
    };
    let on = home(&tools, &[], &arrangement);
    arrangement.menu.off = vec![
        "m:ml".into(),
        "m:media".into(),
        NETWORK.into(),
        "sys:settings".into(),
    ];
    let built = home(&tools, &[], &arrangement);
    let menu = menu_of(&built);
    assert!(
        menu.contains(&"work: m:code m:agents m:pool".to_string()),
        "{menu:?}"
    );
    assert!(menu.contains(&"media: svc:plex".to_string()), "{menu:?}");
    assert!(
        menu.contains(&"network: m:security m:vault".to_string()),
        "{menu:?}"
    );
    // Nothing turns the settings off.
    assert!(
        menu.contains(&"system: sys:services sys:settings".to_string()),
        "{menu:?}"
    );
    // Out of what the search reads, of the dock and of the home; and the
    // parts of the network went with it.
    for key in [
        "m:ml",
        "m:media",
        NETWORK,
        "sys:topology",
        "m:infra",
        "m:monitoring",
    ] {
        assert!(item(&on, key).is_some(), "{key} was there");
        assert!(item(&built, key).is_none(), "{key} is still there");
    }
    assert_eq!(keys_at(&built, &built.dock), ["m:vault"]);
    assert_eq!(keys_at(&built, &built.everyday), ["s:finance", "m:code"]);
    assert!(built.today().all(|item| item.key != "m:media"));
    // Where the menu is arranged it is still listed, as off, in its place.
    let slots = built.menu.iter().flat_map(|part| part.slots.iter());
    let off: Vec<&str> = slots
        .filter(|slot| !slot.on)
        .map(|slot| slot.item.key.as_str())
        .collect();
    assert_eq!(off, ["m:media", "m:ml", NETWORK]);
    // The folder off takes the tools, and not the program a person goes to.
    arrangement.menu.off = vec![TOOLS.into()];
    let built = home(&tools, &[], &arrangement);
    assert!(item(&built, "svc:grafana").is_none() && item(&built, TOOLS).is_none());
    assert!(item(&built, "svc:plex").is_some());
    assert!(menu_of(&built).contains(&"system: sys:settings".to_string()));
    // On again, everything is where it was.
    arrangement.menu.off.clear();
    let back = home(&tools, &[], &arrangement);
    assert_eq!(menu_of(&back), menu_of(&on));
    assert_eq!(back.items.len(), on.items.len());
    assert_eq!(keys_at(&back, &back.dock), ["m:ml", "m:vault"]);
}
