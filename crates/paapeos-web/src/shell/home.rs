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

mod apps;
pub(crate) mod menu;
mod names;
mod network;
mod sections;

use super::icons;
use names::{both, called, is_called, short_name, tell_apart, Address};
use names::{words_of, words_of_requests, words_of_titles};
use network::{folded, gather_network, network, tab_item, tab_name};
use paapeos_app::sites::AppSite;
use paapeos_core::api::Attention;
use paapeos_core::apps::{AppState, InstalledApp};
use paapeos_core::model::{App, AppSource, Audience, Health, Module, Principal};
use paapeos_core::sections::SectionCatalog;
use paapeos_core::service::{is_backup_page, says_backup, Capability, ServiceStatus};
use paapeos_core::shell::launcher::{is_folder, of_section, Does, NetworkTab, Shelf};
use paapeos_core::shell::prefs::Arrangement;
use paapeos_core::whereabouts::{short, Found};
use sections::one_icon_each;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) use names::slug;
pub(crate) use network::NETWORK;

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
    /// The person's devices, in a window of the shell.
    Devices,
    /// Approving a device, in a window of the shell.
    Approve,
    /// The first screen of an installed app's own, in a window (ADR 87).
    AppScreen {
        /// The app's id.
        app: String,
        /// Its first place.
        screen: String,
    },
    /// The own site of an installed app, in a new tab (ADR 92). The home
    /// still tells what the app's first screen says, when it has one.
    Site {
        /// Where it answers.
        url: String,
        /// The app's id, and its first place.
        first: Option<(String, String)>,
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
    /// The groups the person made something of, as indices into `groups`:
    /// the home shows these. The others are the shelves of the launcher over
    /// again.
    pub by_hand: BTreeSet<usize>,
    /// The places of every day the dock shows by itself, as indices into
    /// `items`: those the person neither put in it nor took off it.
    pub everyday: Vec<usize>,
    /// The apps the person put in the dock, as indices into `items`.
    pub dock: Vec<usize>,
    /// Apps taken off the home screen (still in "All apps").
    pub hidden: Vec<usize>,
    /// The small dials of the apps whose screen has a figure (ADR 88), by
    /// key, each without its document.
    pub dials: BTreeMap<String, String>,
    /// The first number of the screen of each app that says one, by key.
    pub numbers: BTreeMap<String, Number>,
    /// Where each service and each link is, by key.
    pub located: BTreeMap<String, Located>,
    /// The menu: the places by what a person comes to do, in their order,
    /// with those they turned off (ADR 92).
    pub menu: Vec<menu::Part>,
    /// The programs a person goes to, which stand in the menu and not in the
    /// folder of the tools, by key, with what each does.
    pub gone_to: BTreeMap<String, Does>,
    /// Where each place comes in the menu, by key.
    pub rank: BTreeMap<String, usize>,
    /// Since when each service that is down has been so, by key, in seconds
    /// since 1970, where the history kept says.
    pub stopped: BTreeMap<String, u64>,
    /// Whether the reader is told of machines: to anybody else a sheet says
    /// nothing of them, and not that they are not known.
    pub tells_machines: bool,
}

/// Where a service or a link is, in short.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Located {
    /// The machines it was found on, by name; empty when that is not known.
    pub machines: Vec<String>,
    /// The host a browser opens it at.
    pub address: Option<String>,
}

impl Located {
    fn new(found: &Found, url: Option<&str>) -> Located {
        Located {
            machines: found.machines.clone(),
            address: found.address(url).and_then(short),
        }
    }
}

/// What the screen of an app says first, for its glass on the home.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Number {
    /// The number, as its screen writes it.
    pub value: String,
    /// What it counts; empty when the headline says it.
    pub label: String,
    /// The sentence it is the answer of.
    pub headline: String,
}

/// The most places of every day the dock shows by itself.
const DOCK_OWN: usize = 10;

/// The most things the ring tells apart; past them, a piece is a group.
const RING_MAX: usize = 60;

/// The places of every day, as indices into `items`: each app where its
/// section is, and what is of none last.
fn every_day(items: &[Item], groups: &[Group], rank: &BTreeMap<String, usize>) -> Vec<usize> {
    let all = items.iter().enumerate();
    let on = all.filter(|(_, item)| item.stand == Stand::On(Shelf::Everyday));
    let mut places: Vec<usize> = on.map(|(i, _)| i).collect();
    places.sort_by_key(|i| {
        let of = |id: &String| groups.iter().position(|group| &group.id == id);
        items[*i]
            .section
            .as_ref()
            .and_then(of)
            .unwrap_or(usize::MAX)
    });
    // In the order of the menu, which is the order everywhere; the sort is
    // stable, so before there is a menu the order of the sections stands.
    places.sort_by_key(|i| rank.get(&items[*i].key).copied().unwrap_or(usize::MAX));
    places
}

impl Home {
    /// The places of every day, in the order of their shelf, as indices into
    /// `items`.
    pub(crate) fn every_day(&self) -> Vec<usize> {
        every_day(&self.items, &self.groups, &self.rank)
    }

    /// Whether `item` is in the folder of the tools: a tool that is not one
    /// of the programs a person goes to.
    pub(crate) fn in_folder(&self, item: &Item) -> bool {
        item.is_tool() && !self.gone_to.contains_key(&item.key)
    }

    /// The same, but for those taken off the home screen.
    pub(crate) fn today(&self) -> impl Iterator<Item = &Item> {
        let all = self.every_day().into_iter();
        all.filter(|i| !self.hidden.contains(i))
            .map(|i| &self.items[i])
    }

    /// The groups the home shows, page by page.
    pub(crate) fn shown(&self) -> Vec<Vec<usize>> {
        let of = |page: &Vec<usize>| -> Vec<usize> {
            let own = page.iter().filter(|g| self.by_hand.contains(g));
            own.copied().collect()
        };
        let pages = self.pages.iter().map(of);
        pages.filter(|page| !page.is_empty()).collect()
    }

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
    /// The sites of the installed apps that the caller may open.
    pub sites: &'a [AppSite],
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
            if item.key.starts_with("m:") && item.health.is_none() && src.services.iter().any(feeds)
            {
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

/// Whether the pages of `arrangement` are in an order of the person's own.
/// Any change of theirs keeps the pages as they were drawn, so the order the
/// server gives, in this version or before the places of every day came first,
/// is nobody's.
fn has_own_order(sections: &SectionCatalog, arrangement: &Arrangement) -> bool {
    let named: Vec<&str> = arrangement
        .pages
        .iter()
        .flatten()
        .map(String::as_str)
        .filter(|id| !id.starts_with("own:"))
        .collect();
    let given: Vec<&str> = sections.all().iter().map(|s| s.id.as_str()).collect();
    let mut shelves = given.clone();
    shelves.sort_by_key(|id| {
        let shelf = sections.get(id).and_then(of_section);
        shelf != Some(Shelf::Everyday)
    });
    let follows = |order: &[&str]| {
        let at = named
            .iter()
            .map(|id| order.iter().position(|one| one == id));
        at.flatten().is_sorted()
    };
    !follows(&given) && !follows(&shelves)
}

/// Builds the apps and groups, then arranges them as `arrangement` says.
#[allow(clippy::too_many_lines)]
pub(crate) fn build(src: &Sources<'_>, arrangement: &Arrangement) -> Home {
    let mut items: Vec<Item> = Vec::new();
    let mut groups: Vec<Group> = Vec::new();
    let mut located: BTreeMap<String, Located> = BTreeMap::new();
    // The sections: a group each, holding the section's own screen.
    let lab = Audience::Viewer.admits(src.caller);
    let shown = |id: &str| {
        src.sections
            .get(id)
            .is_some_and(|section| section.shown_to(src.caller))
    };
    let code_name = src
        .sections
        .all()
        .iter()
        .find(|section| {
            section.module == Some(Module::Code)
                && section.shown_to(src.caller)
                && !src.sections.is_hidden(section.id.as_str())
        })
        .map(|section| section.names.get(src.lang).to_string());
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
        if section.id.as_str() == "projects" && code_name.is_some() {
            items.push(Item {
                key: format!("s:{}", section.id.as_str()),
                name,
                icon: icons::Icon::Glyph(section.icon.as_str().to_string()),
                section: Some(section.id.as_str().to_string()),
                health: None,
                open: Open::Section(section.id.as_str().to_string()),
                words: vec![section.id.as_str().to_string()],
                stand: Stand::Within(code_name.clone().unwrap_or_default()),
            });
            continue;
        }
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
    // The installed apps the caller sees, each at its address, and the sites
    // of those that their operator put somewhere: whatever else answers there
    // is the app itself, which stands in that place.
    let theirs = src
        .installed
        .iter()
        .filter(|one| one.state == AppState::Enabled && shown(one.manifest.app.section.as_str()));
    let theirs: Vec<(&InstalledApp, Option<Address>)> = theirs
        .map(|one| (one, one.endpoint.as_deref().and_then(Address::of)))
        .collect();
    let of_theirs = |site: &&AppSite| {
        let mut ids = theirs.iter().map(|(one, _)| one.manifest.app.id.as_str());
        ids.any(|id| id == site.app)
    };
    let placed = src.sites.iter().filter(|site| site.place.is_some());
    let app_sites: Vec<&AppSite> = placed.filter(of_theirs).collect();
    let is_site = |at: Option<&Address>| app_sites.iter().any(|site| apps::is_of(site, at));
    let mut urls: Vec<String> = Vec::new();
    let mut sites: Vec<Address> = Vec::new();
    let of_links = src.apps.iter().map(|app| (app, Address::of(&app.url)));
    let of_links: Vec<(&App, Option<Address>)> = of_links.collect();
    for status in src.services {
        let info = &status.service;
        // The link that is this same program: at its address or by its name.
        let own = info.url.as_deref().and_then(Address::of);
        // The host in front of it is this same program too.
        let front = status.found.opens.as_deref().and_then(Address::of);
        let same: Vec<&App> = of_links
            .iter()
            .filter(|(app, at)| {
                let known = [&own, &front];
                is_called(info, &app.name)
                    || known.iter().any(|one| both(one.as_ref(), at.as_ref()))
            })
            .map(|(app, _)| *app)
            .collect();
        let link = same.first().copied();
        // Only what a browser reaches: the address that the server asks may be
        // one of a cluster alone.
        let url = status.found.address(info.url.as_deref());
        let url = url.or_else(|| link.and_then(|link| link.found.address(Some(&link.url))));
        urls.extend(url.map(|url| url.trim_end_matches('/').to_string()));
        sites.extend(own.into_iter().chain(front));
        // The place of a link that is an app's site is the app's, also when
        // the program behind it is called as the link is.
        let own_site = url.map(Address::of).is_some_and(|at| is_site(at.as_ref()));
        let of_link = |link: &&App| {
            let of_app = !own_site && is_site(Address::of(&link.url).as_ref());
            link.place
                .filter(|place| *place == Shelf::Hidden || !of_app)
        };
        let place = info.place.or_else(|| same.iter().find_map(of_link));
        if place == Some(Shelf::Hidden) || is_backup_page(info) {
            continue;
        }
        // A service that only reports certificates lives in Settings,
        // Certificates; it is no icon of its own in the tools.
        if info.is_certificate_only() {
            continue;
        }
        let folder = is_folder(&info.capabilities);
        // A folder of somebody else is told only to who looks after them.
        let theirs = src.folders.contains(&info.id.as_str());
        if folder && !theirs && !src.caller.is_none_or(|caller| caller.role.may_act()) {
            continue;
        }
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
        let page = url.filter(|_| info.url_is_page);
        let open = match page {
            _ if folder && theirs => Open::Folder(info.id.clone()),
            Some(url) => Open::Url(url.to_string()),
            None if lab => Open::Service(info.id.clone()),
            None => Open::Nothing,
        };
        let in_code = code_name.is_some()
            && info
                .capabilities
                .iter()
                .any(|one| matches!(one, Capability::Code | Capability::Projects));
        let stand = if in_code {
            Stand::Within(code_name.clone().unwrap_or_default())
        } else {
            match (place, &files) {
                _ if own_site => Stand::Same,
                (Some(place), _) => Stand::On(place),
                (None, Some(files)) if folder => Stand::Within(files.clone()),
                (None, _) => Stand::On(by_kind),
            }
        };
        let section = if in_code {
            Some(Module::Code.slug().to_string())
        } else {
            section
        };
        let key = format!("svc:{}", slug(&info.id));
        located.insert(key.clone(), Located::new(&status.found, url));
        items.push(Item {
            key,
            name: info.name.clone(),
            icon: icons::for_service(&info.id, &info.name, &info.adapter, &info.capabilities),
            section,
            // Stopped on purpose, it is no alarm.
            health: (!status.on_purpose || status.health == Health::Up).then_some(status.health),
            open,
            // What its links are called finds it as well.
            words: [info.adapter.clone(), info.id.clone()]
                .into_iter()
                .chain(same.iter().map(|link| link.name.clone()))
                .collect(),
            stand,
        });
    }
    // Web apps the registry does not already show.
    for (app, at) in &of_links {
        let url = app.url.trim_end_matches('/');
        // The same program as one of the registry, or as an installed app:
        // told once.
        let known = called(&app.name);
        let service = src
            .services
            .iter()
            .any(|one| is_called(&one.service, &app.name));
        let installed = theirs
            .iter()
            .any(|(one, own)| apps::is(one, own.as_ref(), app, at.as_ref(), src.sites));
        // Two addresses that a cluster gives of one thing.
        let twice = app.source == AppSource::Discovered
            && items
                .iter()
                .any(|item| item.key.starts_with("web:") && slug(&item.name) == known);
        if service
            || installed
            || twice
            || says_backup(&app.name)
            || says_backup(&app.category)
            || at
                .as_ref()
                .is_some_and(|at| sites.iter().any(|one| one.is(at)))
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
            match app.found.address(Some(&app.url)) {
                Some(url) => Open::Url(url.to_string()),
                // Only a cluster reaches it: its page here, never that address.
                None if lab => Open::Module(Module::Apps),
                None => Open::Nothing,
            }
        };
        let key = format!("web:{}", slug(&app.name));
        if key == "web:" || items.iter().any(|i| i.key == key) {
            continue;
        }
        let section = section_of_category(src.sections, &app.category).filter(reachable);
        // Whoever put the link somewhere by hand still has it, and what is
        // watched there is the app.
        let same = is_site(at.as_ref());
        located.insert(key.clone(), Located::new(&app.found, Some(&app.url)));
        items.push(Item {
            key,
            name: short_name(&app.name).to_string(),
            icon: icons::for_name(short_name(&app.name)),
            section,
            health: (!same).then_some(app.health),
            open,
            words: vec![app.category.clone(), app.name.clone()],
            stand: if same {
                Stand::Same
            } else {
                Stand::On(app.place.unwrap_or(by_kind))
            },
        });
    }
    let hidden_in = apps::stand(&mut items, src, &theirs, &app_sites, &of_links);
    let barren = one_icon_each(&mut items, src, &hidden_in);
    tell_apart(&mut items, src.services);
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
        stand: Stand::On(Shelf::System),
    });
    // On a phone the system menu is not on the bar: whoever approves a new
    // device or takes one off finds them here, whatever their role.
    for (key, name, icon, open, words) in [
        (
            "sys:devices",
            src.own_names.2,
            "interface",
            Open::Devices,
            "devices sessions sign out dispositivos sesiones sessões",
        ),
        (
            "sys:approve",
            src.own_names.3,
            "security",
            Open::Approve,
            "approve code sign in device aprobar aprovar código dispositivo",
        ),
    ] {
        items.push(Item {
            key: key.into(),
            name: name.to_string(),
            icon: icons::Icon::Glyph(icon.into()),
            section: None,
            health: None,
            open,
            words: vec![words.into()],
            stand: Stand::Within(src.own_names.1.to_string()),
        });
    }
    if lab {
        watch(&mut items, src);
        gather_network(&mut items);
    }
    // The menu, and what the person turned off: that is out of everything
    // from here on, with what is a part of it.
    let gone_to = menu::gone_to(&items, src);
    let by_section = every_day(&items, &groups, &BTreeMap::new());
    let (menu, out) = menu::arrange(&items, &by_section, src, &arrangement.menu, &gone_to);
    let rank = menu::ranks(&menu);
    let mut out = out.into_iter();
    items.retain(|_| !out.next().unwrap_or(false));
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
            let own = own.filter(|_| !barren.contains(&groups[g].id));
            members.extend(own.filter(|i| !hidden.contains(i)));
        }
        groups[g].items = members;
        groups[g].behind = std::mem::take(&mut behind[g]);
    }
    // A group of one's own with nothing in it stays.
    let mut pages: Vec<Vec<usize>> = Vec::new();
    // Nor does one stand that has nothing for who looks.
    let empty = |g: &Group| barren.contains(&g.id) && g.items.is_empty();
    let mut seen: Vec<bool> = groups.iter().map(empty).collect();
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
    let ordered = has_own_order(src.sections, arrangement);
    let by_hand: BTreeSet<usize> = groups
        .iter()
        .enumerate()
        .filter(|(g, group)| {
            group.id.starts_with("own:")
                || arrangement.names.contains_key(&group.id)
                || arrangement.order.contains_key(&group.id)
                || arrangement.places.values().any(|id| id == &group.id)
                || ordered && seen[*g]
        })
        .map(|(g, _)| g)
        .collect();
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
    let everyday: Vec<usize> = every_day(&items, &groups, &rank)
        .into_iter()
        .filter(|i| {
            let off = arrangement.undocked.contains(&items[*i].key);
            !off && !hidden.contains(i) && !dock.contains(i)
        })
        .take(DOCK_OWN)
        .collect();
    Home {
        menu,
        gone_to,
        rank,
        stopped: BTreeMap::new(),
        items,
        groups,
        pages,
        by_hand,
        everyday,
        dock,
        hidden,
        dials: BTreeMap::new(),
        numbers: BTreeMap::new(),
        located,
        tells_machines: true,
    }
}

#[cfg(test)]
mod tests;
