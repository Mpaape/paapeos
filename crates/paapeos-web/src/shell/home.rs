//! The home screen of the shell as data: its groups, apps, pages and dock,
//! built from what the API knows (sections, services, web apps, installed
//! apps, the overview) and arranged as the person chose. No I/O here: the
//! page gathers the data and draws what this returns.
//!
//! Groups are the sections the server announces, so a new section appears
//! with no change here. The overview, the apps and the services sections
//! are the shell's own parts (the health indicator, "All apps" and the
//! folder of the tools), not groups, and the sections of the network are one
//! place (ADR 92).
//!
//! What stands in the launcher and on the home screen is a place of the
//! system. A program of the registry or a link is in the folder of the tools,
//! a shared folder inside the files, a part of a place inside that place: the
//! search finds them all. The rule is by kind
//! ([`paapeos_core::shell::launcher`]), and an operator moves a service or a
//! link with `place`. What a person arranged by hand stays where they put it.

use super::icons;
use paapeos_app::sign_in::{Of, SignIn};
use paapeos_core::api::Attention;
use paapeos_core::apps::{AppState, InstalledApp, Placement};
use paapeos_core::model::{App, AppSource, Audience, Health, Module, Principal, SignInMark};
use paapeos_core::sections::{SectionCatalog, SectionDeclaration};
use paapeos_core::service::{ServiceInfo, ServiceStatus};
use paapeos_core::shell::launcher::{is_folder, of_section, NetworkTab, Shelf};
use paapeos_core::shell::prefs::Arrangement;
use std::collections::{BTreeMap, BTreeSet};

/// The sections that are parts of the shell rather than groups.
const OWN_PARTS: [Module; 3] = [Module::Overview, Module::Apps, Module::Services];

/// What an app opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Open {
    /// A module's screen, in a window.
    Module(Module),
    /// A declared section's screen (its apps), in a window.
    Section(String),
    /// A service's own interface, in a new tab.
    Url(String),
    /// The sheet of a service without an address of its own, in Services.
    Service(String),
    /// The folder of the tools.
    Services,
    /// Settings.
    Settings,
    /// A page of this site outside the shell, in this same tab.
    Page(&'static str),
    /// The first screen of an installed app's own, in a window (ADR 87).
    AppScreen {
        /// The app's id.
        app: String,
        /// Its first place.
        screen: String,
    },
    /// The network, in one window with its tabs (ADR 92).
    Network(NetworkTab),
    /// A source of files the caller reads, as a folder of the files.
    Folder(String),
    /// Films and series, in a window.
    Titles,
    /// What was asked for, in a window.
    Requests,
    /// Nothing: a service or a link known by its name and state alone, with
    /// no address to open (ADR 49).
    Nothing,
}

/// One app of the shell.
#[derive(Debug, Clone)]
pub(crate) struct Item {
    /// Its key in an arrangement (`m:media`, `svc:plex`...).
    pub key: String,
    /// Its name, in the reader's language when it has one.
    pub name: String,
    /// Its icon.
    pub icon: icons::Icon,
    /// The group it belongs to by nature (a section's id), if any.
    pub section: Option<String>,
    /// Whether it answers; `None` when nothing says.
    pub health: Option<Health>,
    /// What it opens.
    pub open: Open,
    /// Words that find it besides its name: its kind of service, its
    /// group's name.
    pub words: Vec<String>,
    /// How its sign-in stands, when `[forward_auth.apps]` names it.
    pub sign_in: Option<SignInMark>,
    /// Where it stands in the launcher.
    pub stand: Stand,
}

/// Where an item stands in the launcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stand {
    /// An icon of its own, on that shelf.
    On(Shelf),
    /// Inside another place, whose name this is: the search finds it.
    Within(String),
    /// Another icon is the same thing: only who put it somewhere by hand
    /// still has it.
    Same,
}

impl Item {
    /// Whether it is an icon of the launcher and of the home, by its nature.
    pub(crate) fn is_place(&self) -> bool {
        matches!(self.stand, Stand::On(Shelf::Everyday | Shelf::System))
    }

    /// Whether it is in the folder of the tools.
    pub(crate) fn is_tool(&self) -> bool {
        self.stand == Stand::On(Shelf::Tools) && self.key != TOOLS
    }
}

/// The key of the folder of the tools, from when it was the services.
pub(crate) const TOOLS: &str = "sys:services";
/// The key of the network.
pub(crate) const NETWORK: &str = "sys:network";

/// One group of the home screen.
#[derive(Debug, Clone)]
pub(crate) struct Group {
    /// A section's id, or `own:<n>`.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its icon name, from the section (or `group` for one's own).
    pub icon: String,
    /// Its apps, as indices into [`Home::items`], in order.
    pub items: Vec<usize>,
    /// The programs behind them, which are among the tools: what fails there
    /// is said by the group.
    pub behind: Vec<usize>,
}

impl Group {
    /// The worst state among its apps that needs a mark: degraded or down.
    pub(crate) fn mark(&self, items: &[Item]) -> Option<Health> {
        let all = self.items.iter().chain(&self.behind);
        worst(all.filter_map(|i| items[*i].health))
    }

    /// The app that stands for the group on its tile: the first one, or the
    /// first in the worst state when one needs somebody.
    pub(crate) fn face<'a>(&self, items: &'a [Item]) -> Option<&'a Item> {
        let mark = self.mark(items);
        self.items
            .iter()
            .chain(&self.behind)
            .map(|i| &items[*i])
            .find(|item| mark.is_none() || item.health == mark)
    }
}

/// The mark of the entry whose rule is of what `is` recognises.
fn of_entry(entries: &[SignIn], is: impl Fn(&Of) -> bool) -> Option<SignInMark> {
    entries.iter().find(|entry| is(&entry.of)).map(SignIn::mark)
}

/// The worst health that deserves a mark (degraded or down).
pub(crate) fn worst(healths: impl Iterator<Item = Health>) -> Option<Health> {
    let mut out = None;
    for health in healths {
        match health {
            Health::Down => return Some(Health::Down),
            Health::Degraded => out = Some(Health::Degraded),
            _ => {}
        }
    }
    out
}

/// The home screen, arranged.
#[derive(Debug, Clone, Default)]
pub(crate) struct Home {
    /// Every app, in the order of the API.
    pub items: Vec<Item>,
    /// Every group, in the order of the sections, then one's own.
    pub groups: Vec<Group>,
    /// The groups on each page, as indices into `groups`.
    pub pages: Vec<Vec<usize>>,
    /// The apps in the dock, as indices into `items`.
    pub dock: Vec<usize>,
    /// Apps taken off the home screen (still in "All apps").
    pub hidden: Vec<usize>,
    /// The small dials of the apps whose screen has a figure (ADR 88), by
    /// key, each without its document.
    pub dials: BTreeMap<String, String>,
}

/// The most things the ring tells apart; past them, a piece is a group.
const RING_MAX: usize = 60;

impl Home {
    /// The state of everything the home watches, in the order the person
    /// gave it: page by page, group by group, app by app, and last what no
    /// group holds. The order changes only when they move something.
    pub(crate) fn watched(&self) -> Vec<Health> {
        let groups = self.pages.iter().flatten().map(|g| &self.groups[*g]);
        let whole = |group: &Group| [&group.items[..], &group.behind[..]].concat();
        let grouped: Vec<Vec<usize>> = groups.map(whole).collect();
        let rest = (0..self.items.len())
            .filter(|i| !grouped.iter().flatten().any(|one| one == i))
            .collect();
        let states: Vec<Vec<Health>> = grouped
            .into_iter()
            .chain([rest])
            .map(|group| {
                let of = |i: usize| self.items[i].health;
                group.into_iter().filter_map(of).collect()
            })
            .collect();
        if states.iter().map(Vec::len).sum::<usize>() <= RING_MAX {
            return states.concat();
        }
        let whole = |group: Vec<Health>| {
            let read = group.contains(&Health::Up);
            let calm = if read { Health::Up } else { Health::Unknown };
            (!group.is_empty()).then(|| worst(group.into_iter()).unwrap_or(calm))
        };
        states.into_iter().filter_map(whole).collect()
    }
}

/// Everything the home screen is built from.
pub(crate) struct Sources<'a> {
    /// The reader's language code.
    pub lang: &'a str,
    /// The sections.
    pub sections: &'a SectionCatalog,
    /// The services the caller is served, with health: for a member, those a
    /// rule of access grants them (ADR 49).
    pub services: &'a [ServiceStatus],
    /// The web apps, when known, cut the same way.
    pub apps: &'a [App],
    /// The installed apps.
    pub installed: &'a [InstalledApp],
    /// What needs a person; `None` when the overview did not answer.
    pub attention: Option<&'a [Attention]>,
    /// The applications of `[forward_auth.apps]` the caller sees.
    pub sign_ins: &'a [SignIn],
    /// The translated name of the network, and of each of its tabs.
    pub network_names: (&'a str, [&'a str; 5]),
    /// The ids of the sources of files the caller reads.
    pub folders: &'a [&'a str],
    /// The translated name of films and series, for whoever has some to open
    /// (ADR 64).
    pub titles_name: Option<&'a str>,
    /// The name of the requests, for whoever follows them.
    pub requests_name: Option<&'a str>,
    /// The names of the shell's own apps: the tools, Settings, the devices
    /// signed in and approving one.
    pub own_names: (&'a str, &'a str, &'a str, &'a str),
    /// Who looks (ADR 22): sections and installed apps outside their
    /// audience are not drawn, and the topology and the Services explorer
    /// are for viewers and operators.
    pub caller: Option<&'a Principal>,
}

/// A key made of a name: lowercase letters, digits and `-`.
pub(crate) fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    out.chars().take(60).collect()
}

/// What a person calls an app known only by its host: `wiki.example.org` is
/// `wiki`. Any other name stays as it is.
fn short_name(name: &str) -> &str {
    let host = name.contains('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
    match name.split('.').next() {
        Some(first) if host && !first.is_empty() => first,
        _ => name,
    }
}

/// What else a person may call a module when they search for it: the things
/// it holds, in the languages of the interface. Never shown.
fn words_of(module: Module) -> Vec<String> {
    let more = match module {
        Module::Media => "film series music video filme pelicula torrent",
        Module::Code => "git repository repositorio",
        Module::Agents => "ai ia assistant assistente asistente",
        Module::Infra => "infrastructure infraestrutura infraestructura server servidor cluster workload node cpu memory memoria",
        Module::Pool => "pool machine maquina task tarefa tarea",
        Module::Storage => "disk disco volume nas backup zfs",
        Module::Networking => {
            "connectivity conectividade conectividad speed velocidade velocidad banda bandwidth port porta puerto ping latencia latency"
        }
        Module::Network => "dns vpn firewall adblock dhcp",
        Module::Security => {
            "security seguridad seguranca https certificate certificado reach tunnel trust"
        }
        Module::Monitoring => "monitoring monitoramento monitoreo alert alerta metric metrica check",
        Module::Ml => "machine learning aprendizaje ai ia model modelo llm",
        Module::Vault => "password senha contrasena secret",
        _ => "",
    };
    vec![module.slug().to_string(), more.to_string()]
}

/// What else a person may call films and series, in the languages of the
/// interface. Never shown.
fn words_of_titles() -> Vec<String> {
    vec!["watch film movie series episode ver pelicula serie episodio assistir filme".into()]
}

/// What else a person may call the requests, in the languages of the
/// interface. Never shown.
fn words_of_requests() -> Vec<String> {
    vec!["request ask wanted film series pedir pedido pelicula serie filme".into()]
}

/// The section a category the owner wrote means: by id, or by its name in
/// any language of the interface, whatever the case.
fn section_of_category(sections: &SectionCatalog, category: &str) -> Option<String> {
    let category = category.trim().to_lowercase();
    sections
        .all()
        .iter()
        .filter(|s| !s.module.is_some_and(|m| OWN_PARTS.contains(&m)))
        .find(|s| {
            s.id.as_str() == category
                || [&s.names.en, &s.names.es, &s.names.pt]
                    .iter()
                    .any(|name| name.to_lowercase() == category)
        })
        .map(|s| s.id.as_str().to_string())
}

fn group_of_module(sections: &SectionCatalog, module: Module) -> Option<String> {
    if OWN_PARTS.contains(&module) {
        return None;
    }
    sections
        .all()
        .iter()
        .find(|s| s.module == Some(module))
        .map(|s| s.id.as_str().to_string())
}

/// The id of the group that stands for `section`: the network's for each of
/// its parts.
fn folded(sections: &SectionCatalog, section: &str) -> String {
    let module = sections.get(section).and_then(|section| section.module);
    match module.and_then(NetworkTab::of) {
        Some(_) => Module::Network.slug().to_string(),
        None => section.to_string(),
    }
}

/// What a link is called, to tell that it is the same as a service.
fn called(name: &str) -> String {
    slug(short_name(name))
}

/// Whether a link of that name is the service itself.
fn is_called(service: &ServiceInfo, link: &str) -> bool {
    let link = called(link);
    !link.is_empty() && (link == slug(&service.name) || link == slug(&service.id))
}

/// The host and the port of an address, whatever its scheme: two programs of
/// one machine differ by the port.
fn site(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("://")?;
    let site = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let bare = [":80", ":443"]
        .iter()
        .find_map(|port| site.strip_suffix(port));
    Some(bare.unwrap_or(site)).filter(|site| !site.is_empty())
}

/// The state of the network is that of its parts, said once: by its place.
fn gather_network(items: &mut [Item]) {
    let Some(at) = items.iter().position(|item| item.key == NETWORK) else {
        return;
    };
    let mut parts = Vec::new();
    for item in items.iter_mut() {
        if matches!(item.open, Open::Module(module) if NetworkTab::of(module).is_some()) {
            parts.extend(item.health.take());
        }
    }
    let calm = if parts.contains(&Health::Up) {
        Some(Health::Up)
    } else {
        parts.first().copied()
    };
    items[at].health = worst(parts.into_iter()).or(calm);
}

/// Whether `item` is the app of the service `id`.
pub(crate) fn is_service(item: &Item, id: &str) -> bool {
    item.key.strip_prefix("svc:") == Some(&slug(id))
}

/// The state of the lab's own modules, for whoever is told of it: that of
/// what needs attention in each. One that no service feeds is not watched
/// until something in it does. What a service's own app says already is said
/// there alone, and what no app of the home shows is said by the services.
fn watch(items: &mut [Item], src: &Sources<'_>) {
    let read = if src.attention.is_some() {
        Health::Up
    } else {
        Health::Unknown
    };
    for item in items.iter_mut() {
        if let Open::Module(module) = item.open {
            let feeds = |one: &ServiceStatus| one.service.modules.contains(&module);
            if item.key.starts_with("m:") && src.services.iter().any(feeds) {
                item.health = Some(read);
            }
        }
    }
    for one in src.attention.unwrap_or_default() {
        let told = |item: &Item| {
            let of = one.source.as_deref().is_some_and(|id| is_service(item, id));
            of && worst(item.health.into_iter()).is_some()
        };
        if items.iter().any(told) {
            continue;
        }
        let module = format!("m:{}", one.module.slug());
        let at = items
            .iter()
            .position(|item| item.key == module)
            .or_else(|| items.iter().position(|item| item.key == "sys:services"));
        if let Some(at) = at {
            let both = items[at].health.into_iter().chain([one.severity]);
            items[at].health = worst(both).or(Some(read));
        }
    }
}

/// Whether the screen of `section` shows something besides the apps placed in
/// it: then it is a place of its own, and its one app is inside it.
fn shows_its_own(src: &Sources<'_>, section: &str) -> bool {
    let Some(declared) = src.sections.get(section) else {
        return false;
    };
    let widget = |app: &InstalledApp| {
        app.state == AppState::Enabled
            && app.manifest.app.section.as_str() == section
            && app
                .manifest
                .widgets
                .iter()
                .any(|widget| widget.placement == Placement::Section)
    };
    declared.module.is_some()
        || declared.shows.is_some()
        || paapeos_app::domains::LEADS.contains(&section)
        || section == paapeos_core::studio::SECTION
        || src.installed.iter().any(widget)
}

/// A section and its application are one icon: of a section that would only
/// name its one app, the app's, called as the section is; of one that shows
/// something of its own, the section's.
fn one_icon_each(items: &mut [Item], src: &Sources<'_>) {
    let sections: Vec<usize> = (0..items.len())
        .filter(|i| matches!(items[*i].open, Open::Section(_)) && items[*i].key.starts_with("s:"))
        .collect();
    for at in sections {
        let Some(id) = items[at].section.clone() else {
            continue;
        };
        let apps: Vec<usize> = (0..items.len())
            .filter(|i| items[*i].key.starts_with("app:"))
            .filter(|i| items[*i].section.as_deref() == Some(id.as_str()))
            .collect();
        let own = shows_its_own(src, &id);
        match apps.as_slice() {
            [] => {}
            [app] if own => items[*app].stand = Stand::Within(items[at].name.clone()),
            [app] => {
                let name = items[at].name.clone();
                let called = std::mem::replace(&mut items[*app].name, name);
                items[*app].words.push(called);
                items[at].stand = Stand::Same;
            }
            // Its screen only names its apps, which are here.
            _ if !own => items[at].stand = Stand::Within(items[at].name.clone()),
            _ => {}
        }
        // One without a screen of its own opens its section's.
        for app in apps {
            if own && matches!(items[app].open, Open::Section(_)) {
                items[app].stand = Stand::Within(items[at].name.clone());
            }
        }
    }
}

/// The name of a tab of the network.
fn tab_name<'a>(src: &Sources<'a>, tab: NetworkTab) -> &'a str {
    let at = NetworkTab::ALL.iter().position(|one| *one == tab);
    at.map_or(src.network_names.0, |at| src.network_names.1[at])
}

/// A tab of the network: found by the search, and what a person who put the
/// module of before in the dock still has there.
fn tab_item(src: &Sources<'_>, key: String, section: &SectionDeclaration, module: Module) -> Item {
    Item {
        key,
        name: String::new(),
        icon: icons::Icon::Glyph(section.icon.as_str().to_string()),
        section: Some(section.id.as_str().to_string()),
        health: None,
        open: Open::Module(module),
        words: Vec::new(),
        sign_in: None,
        stand: Stand::Within(src.network_names.0.to_string()),
    }
}

/// The network: one icon, one group, and its map among its parts.
fn network(items: &mut Vec<Item>, groups: &mut Vec<Group>, src: &Sources<'_>) {
    let id = Module::Network.slug();
    let glyph = || icons::Icon::Glyph(id.to_string());
    let name = src.network_names.0.to_string();
    items.push(Item {
        key: NETWORK.into(),
        name: name.clone(),
        icon: glyph(),
        section: Some(id.to_string()),
        health: None,
        open: Open::Network(NetworkTab::Map),
        words: vec!["network rede red".into()],
        sign_in: None,
        stand: Stand::On(Shelf::System),
    });
    items.push(Item {
        key: "sys:topology".into(),
        name: tab_name(src, NetworkTab::Map).to_string(),
        icon: glyph(),
        section: None,
        health: None,
        open: Open::Network(NetworkTab::Map),
        words: vec!["topology topologia diagram diagrama network rede red vlan".into()],
        sign_in: None,
        stand: Stand::Within(name.clone()),
    });
    groups.push(Group {
        id: id.to_string(),
        name,
        icon: id.to_string(),
        items: Vec::new(),
        behind: Vec::new(),
    });
}

/// Builds the apps and groups, then arranges them as `arrangement` says.
#[allow(clippy::too_many_lines)]
pub(crate) fn build(src: &Sources<'_>, arrangement: &Arrangement) -> Home {
    let mut items: Vec<Item> = Vec::new();
    let mut groups: Vec<Group> = Vec::new();
    // The sections: a group each, holding the section's own screen.
    let lab = Audience::Viewer.admits(src.caller);
    let shown = |id: &str| {
        src.sections
            .get(id)
            .is_some_and(|section| section.shown_to(src.caller))
    };
    for section in src
        .sections
        .all()
        .iter()
        .filter(|s| !src.sections.is_hidden(s.id.as_str()))
    {
        if !section.shown_to(src.caller) {
            continue;
        }
        let name = section.names.get(src.lang).to_string();
        if let Some(module) = section.module {
            if OWN_PARTS.contains(&module) {
                continue;
            }
            if let Some(tab) = NetworkTab::of(module) {
                if !items.iter().any(|item| item.key == NETWORK) {
                    network(&mut items, &mut groups, src);
                }
                items.push(Item {
                    name: tab_name(src, tab).to_string(),
                    words: [words_of(module), vec![name]].concat(),
                    ..tab_item(src, format!("m:{}", module.slug()), section, module)
                });
                continue;
            }
            items.push(Item {
                key: format!("m:{}", module.slug()),
                name: name.clone(),
                icon: icons::Icon::Glyph(section.icon.as_str().to_string()),
                section: Some(section.id.as_str().to_string()),
                health: None,
                open: Open::Module(module),
                words: words_of(module),
                sign_in: None,
                stand: Stand::On(of_section(section).unwrap_or(Shelf::System)),
            });
        } else {
            items.push(Item {
                key: format!("s:{}", section.id.as_str()),
                name: name.clone(),
                icon: icons::Icon::Glyph(section.icon.as_str().to_string()),
                section: Some(section.id.as_str().to_string()),
                health: None,
                open: Open::Section(section.id.as_str().to_string()),
                words: vec![section.id.as_str().to_string()],
                sign_in: None,
                stand: Stand::On(of_section(section).unwrap_or(Shelf::Everyday)),
            });
        }
        groups.push(Group {
            id: section.id.as_str().to_string(),
            name,
            icon: section.icon.as_str().to_string(),
            items: Vec::new(),
            behind: Vec::new(),
        });
    }
    // Inside the media for whoever is shown it, else a place of its own.
    let media = group_of_module(src.sections, Module::Media).filter(|id| shown(id));
    let inside_media = || match media.as_deref().and_then(|id| src.sections.get(id)) {
        Some(media) => Stand::Within(media.names.get(src.lang).to_string()),
        None => Stand::On(Shelf::Everyday),
    };
    if let Some(name) = src.titles_name {
        items.push(Item {
            key: "sys:titles".into(),
            name: name.to_owned(),
            icon: icons::Icon::Glyph("media".into()),
            // A member who is not shown the media section finds it among
            // all apps and in the search.
            section: media.clone(),
            health: None,
            open: Open::Titles,
            words: words_of_titles(),
            sign_in: None,
            stand: inside_media(),
        });
    }
    if let Some(name) = src.requests_name {
        items.push(Item {
            key: "sys:requests".into(),
            name: name.to_owned(),
            icon: icons::Icon::Glyph("requests".into()),
            section: media.clone(),
            health: None,
            open: Open::Requests,
            words: words_of_requests(),
            sign_in: None,
            stand: inside_media(),
        });
    }
    // The services of the registry: the programs behind the places, with their
    // logos. A member's tile joins no group they are not shown.
    let reachable = |id: &String| lab || shown(id);
    // The folder of the tools is of who reads the lab; whoever else is served
    // a program uses it as it is.
    let by_kind = if lab { Shelf::Tools } else { Shelf::Everyday };
    let files = src.sections.get("files").filter(|_| shown("files"));
    let files = files.map(|files| files.names.get(src.lang).to_string());
    let mut urls: Vec<String> = Vec::new();
    let mut sites: BTreeSet<&str> = BTreeSet::new();
    for status in src.services {
        let info = &status.service;
        // The link that is this same program: at its address or by its name.
        let own = info.url.as_deref().and_then(site);
        let link = src
            .apps
            .iter()
            .find(|app| is_called(info, &app.name) || own.is_some() && own == site(&app.url));
        let page = |url: &&str| url.starts_with("http://") || url.starts_with("https://");
        let url = info.url.as_deref().filter(page);
        let url = url.or_else(|| link.map(|link| link.url.as_str()).filter(page));
        urls.extend(url.map(|url| url.trim_end_matches('/').to_string()));
        sites.extend(own);
        let place = info.place.or_else(|| link.and_then(|link| link.place));
        if place == Some(Shelf::Hidden) {
            continue;
        }
        let folder = is_folder(&info.capabilities);
        let section = info
            .modules
            .iter()
            .find_map(|m| group_of_module(src.sections, *m).filter(reachable))
            // One that feeds no module goes where its category says.
            .or_else(|| {
                let url = info.url.as_deref()?.trim_end_matches('/');
                let app = src
                    .apps
                    .iter()
                    .find(|app| app.url.trim_end_matches('/') == url)?;
                section_of_category(src.sections, &app.category).filter(reachable)
            });
        let open = match url {
            _ if folder && src.folders.contains(&info.id.as_str()) => Open::Folder(info.id.clone()),
            Some(url) => Open::Url(url.to_string()),
            None if lab => Open::Service(info.id.clone()),
            None => Open::Nothing,
        };
        let stand = match (place, &files) {
            (Some(place), _) => Stand::On(place),
            (None, Some(files)) if folder => Stand::Within(files.clone()),
            (None, _) => Stand::On(by_kind),
        };
        items.push(Item {
            key: format!("svc:{}", slug(&info.id)),
            name: info.name.clone(),
            icon: icons::for_service(&info.id, &info.name, &info.adapter, &info.capabilities),
            section,
            health: Some(status.health),
            open,
            words: vec![info.adapter.clone(), info.id.clone()],
            // Of its entry, or of the link that leads to the same place.
            sign_in: of_entry(
                src.sign_ins,
                |of| matches!(of, Of::Service(id) if *id == info.id),
            )
            .or_else(|| {
                let url = info.url.as_deref()?.trim_end_matches('/');
                let linked = src
                    .apps
                    .iter()
                    .find(|app| app.url.trim_end_matches('/') == url)?;
                linked.sign_in.clone()
            }),
            stand,
        });
    }
    // Web apps the registry does not already show.
    for app in src.apps {
        let url = app.url.trim_end_matches('/');
        // The same program as one of the registry, or as an installed app:
        // told once.
        let known = called(&app.name);
        let service = src
            .services
            .iter()
            .any(|one| is_called(&one.service, &app.name));
        let installed = src.installed.iter().any(|one| {
            let own = one.endpoint.as_deref().and_then(site);
            own.is_some() && own == site(url) || known == one.manifest.app.id.as_str()
        });
        // Two addresses that a cluster gives of one thing.
        let twice = app.source == AppSource::Discovered
            && items
                .iter()
                .any(|item| item.key.starts_with("web:") && slug(&item.name) == known);
        if service
            || installed
            || twice
            || site(url).is_some_and(|site| sites.contains(site))
            || app.place == Some(Shelf::Hidden)
        {
            continue;
        }
        let open = if url.is_empty() {
            Open::Nothing
        } else if urls.iter().any(|known| known == url)
            || !(app.url.starts_with("http://") || app.url.starts_with("https://"))
        {
            continue;
        } else {
            Open::Url(app.url.clone())
        };
        let key = format!("web:{}", slug(&app.name));
        if key == "web:" || items.iter().any(|i| i.key == key) {
            continue;
        }
        let section = section_of_category(src.sections, &app.category).filter(reachable);
        items.push(Item {
            key,
            name: short_name(&app.name).to_string(),
            icon: icons::for_name(short_name(&app.name)),
            section,
            health: Some(app.health),
            open,
            words: vec![app.category.clone(), app.name.clone()],
            sign_in: app.sign_in.clone(),
            stand: Stand::On(app.place.unwrap_or(by_kind)),
        });
    }
    // Installed apps the caller sees, in the section their manifest names.
    for installed in src.installed {
        let info = &installed.manifest.app;
        if installed.state != AppState::Enabled || !shown(info.section.as_str()) {
            continue;
        }
        let section = src
            .sections
            .get(info.section.as_str())
            .filter(|s| !s.module.is_some_and(|m| OWN_PARTS.contains(&m)))
            .map(|s| s.id.as_str().to_string());
        let module = src
            .sections
            .get(info.section.as_str())
            .and_then(|s| s.module);
        let open = match (info.places.first(), module) {
            (Some(first), _) => Open::AppScreen {
                app: info.id.to_string(),
                screen: first.to_string(),
            },
            (None, Some(module)) => Open::Module(module),
            (None, None) => Open::Section(info.section.as_str().to_string()),
        };
        // It stands where its section does. In a part of the network, or in
        // one of the shell's own, it is still a place: somebody installed it.
        let place = src.sections.get(info.section.as_str());
        let stand = match (place.and_then(of_section), &open, place) {
            // Without a screen of its own it opens its module's.
            (_, Open::Module(module), Some(place)) if !OWN_PARTS.contains(module) => {
                Stand::Within(place.names.get(src.lang).to_string())
            }
            (shelf, ..) => Stand::On(shelf.unwrap_or(Shelf::Everyday)),
        };
        items.push(Item {
            key: format!("app:{}", info.id.as_str()),
            name: info.names.pick(&info.name, src.lang).to_string(),
            icon: icons::for_installed(info.icon.as_str(), &info.name),
            section,
            health: installed.health,
            open,
            words: vec![info.id.as_str().to_string()],
            sign_in: of_entry(
                src.sign_ins,
                |of| matches!(of, Of::App(id) if id == info.id.as_str()),
            ),
            stand,
        });
    }
    one_icon_each(&mut items, src);
    // The shell's own: the folder of the tools shows the lab's machinery.
    if lab {
        items.push(Item {
            key: TOOLS.into(),
            name: src.own_names.0.to_string(),
            icon: icons::Icon::Glyph("services".into()),
            section: None,
            health: None,
            open: Open::Services,
            words: vec!["services servicos servicios programs programas tools".into()],
            sign_in: None,
            stand: Stand::On(Shelf::Tools),
        });
    }
    items.push(Item {
        key: "sys:settings".into(),
        name: src.own_names.1.to_string(),
        icon: icons::Icon::Glyph("settings".into()),
        section: None,
        health: None,
        open: Open::Settings,
        words: vec!["settings".into(), "theme".into()],
        sign_in: None,
        stand: Stand::On(Shelf::System),
    });
    // On a phone the system menu is not on the bar: whoever approves a new
    // device or takes one off finds them here, whatever their role.
    for (key, name, icon, page, words) in [
        (
            "sys:devices",
            src.own_names.2,
            "interface",
            "/sessions",
            "devices sessions sign out dispositivos sesiones sessões",
        ),
        (
            "sys:approve",
            src.own_names.3,
            "security",
            "/device",
            "approve code sign in device aprobar aprovar código dispositivo",
        ),
    ] {
        items.push(Item {
            key: key.into(),
            name: name.to_string(),
            icon: icons::Icon::Glyph(icon.into()),
            section: None,
            health: None,
            open: Open::Page(page),
            words: vec![words.into()],
            sign_in: None,
            stand: Stand::Within(src.own_names.1.to_string()),
        });
    }
    if lab {
        watch(&mut items, src);
        gather_network(&mut items);
    }
    for own in &arrangement.groups {
        groups.push(Group {
            id: own.id.clone(),
            name: own.name.clone(),
            icon: "group".into(),
            items: Vec::new(),
            behind: Vec::new(),
        });
    }
    // A part of the network is a group only of who made something of it.
    for section in src.sections.all() {
        let id = section.id.as_str();
        let part = folded(src.sections, id) != id && shown(id);
        let theirs = arrangement.names.contains_key(id)
            || arrangement.places.values().any(|group| group == id)
            || arrangement.order.contains_key(id);
        if part && theirs {
            groups.push(Group {
                id: id.to_string(),
                name: section.names.get(src.lang).to_string(),
                icon: section.icon.as_str().to_string(),
                items: Vec::new(),
                behind: Vec::new(),
            });
        }
    }
    for group in &mut groups {
        if let Some(name) = arrangement.names.get(&group.id) {
            group.name = name.clone();
        }
    }
    let hidden: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| arrangement.hidden.contains(&item.key))
        .map(|(i, _)| i)
        .collect();
    // Each app into its group: where the person put it, else its section.
    let index: BTreeMap<String, usize> = groups
        .iter()
        .enumerate()
        .map(|(i, g)| (g.id.clone(), i))
        .collect();
    let mut placed: Vec<Vec<usize>> = vec![Vec::new(); groups.len()];
    let mut behind: Vec<Vec<usize>> = vec![Vec::new(); groups.len()];
    for (i, item) in items.iter().enumerate() {
        if hidden.contains(&i) {
            continue;
        }
        let by_hand = arrangement
            .places
            .get(&item.key)
            .and_then(|g| index.get(g.as_str()));
        // Of a group whose icons the person put in an order, the ones they
        // ordered stay.
        let section = item.section.as_deref();
        let ordered = section.filter(|s| {
            let order = arrangement.order.get(*s);
            order.is_some_and(|keys| keys.contains(&item.key))
        });
        let ordered = ordered.and_then(|s| index.get(s));
        let nature = section.and_then(|s| {
            let group = index.get(folded(src.sections, s).as_str());
            group.or_else(|| index.get(s))
        });
        // Inside a group stands what is a place, and what is a part of it.
        let part = match &item.stand {
            Stand::Within(_) => item.key.starts_with("sys:") || item.key.starts_with("app:"),
            _ => item.is_place(),
        };
        if let Some(g) = by_hand.or(ordered) {
            placed[*g].push(i);
        } else if let Some(g) = nature {
            let into = if part { &mut placed } else { &mut behind };
            into[*g].push(i);
        }
    }
    for (g, mut members) in placed.into_iter().enumerate() {
        if let Some(order) = arrangement.order.get(&groups[g].id) {
            members.sort_by_key(|i| {
                order
                    .iter()
                    .position(|k| *k == items[*i].key)
                    .unwrap_or(usize::MAX)
            });
        }
        if members.is_empty() {
            // Its one app was taken elsewhere: the section stands for itself.
            let own = format!("s:{}", groups[g].id);
            let own = items.iter().position(|item| item.key == own);
            members.extend(own.filter(|i| !hidden.contains(i)));
        }
        groups[g].items = members;
        groups[g].behind = std::mem::take(&mut behind[g]);
    }
    // A group of one's own with nothing in it stays.
    let mut pages: Vec<Vec<usize>> = Vec::new();
    let mut seen = vec![false; groups.len()];
    for page in &arrangement.pages {
        // The network takes the first of the places its parts had.
        let of = |id: &String| {
            let own = index.get(id.as_str()).copied();
            own.or_else(|| index.get(folded(src.sections, id).as_str()).copied())
        };
        let ids: Vec<usize> = page
            .iter()
            .filter_map(of)
            .filter(|g| !std::mem::replace(&mut seen[*g], true))
            .collect();
        if !ids.is_empty() {
            pages.push(ids);
        }
    }
    // Groups no page names (a new section, say) go after, six to a page: first
    // what is used every day, then the system.
    let per_page = paapeos_core::shell::prefs::PER_PAGE_MAX;
    let system = |g: &usize| {
        let own = src.sections.get(&groups[*g].id);
        own.is_some_and(|section| of_section(section) != Some(Shelf::Everyday))
    };
    let mut rest: Vec<usize> = (0..groups.len()).filter(|g| !seen[*g]).collect();
    rest.sort_by_key(system);
    for g in rest {
        match pages.last_mut() {
            Some(last) if last.len() < per_page => last.push(g),
            _ => pages.push(vec![g]),
        }
    }
    let dock: Vec<usize> = arrangement
        .dock
        .iter()
        .filter_map(|key| items.iter().position(|i| &i.key == key))
        .collect();
    Home {
        items,
        groups,
        pages,
        dock,
        hidden,
        dials: BTreeMap::new(),
    }
}

#[cfg(test)]
mod tests;
