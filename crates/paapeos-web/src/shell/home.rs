//! The home screen of the shell as data: its groups, apps, pages and dock,
//! built from what the API knows (sections, services, web apps, installed
//! apps, the overview) and arranged as the person chose. No I/O here: the
//! page gathers the data and draws what this returns.
//!
//! Groups are the sections the server announces, so a new section appears
//! with no change here. The overview, the apps and the services sections
//! are the shell's own parts (the health indicator, "All apps" and the
//! Services explorer), not groups.

use super::icons;
use paapeos_app::sign_in::{Of, SignIn};
use paapeos_core::api::Attention;
use paapeos_core::apps::{AppState, InstalledApp, Placement};
use paapeos_core::model::{App, Audience, Health, Module, Principal, SignInMark};
use paapeos_core::sections::SectionCatalog;
use paapeos_core::service::ServiceStatus;
use paapeos_core::shell::prefs::Arrangement;
use std::collections::BTreeMap;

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
    /// The Services explorer.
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
    /// The lab's topology, in a window.
    Topology,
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
}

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
}

impl Group {
    /// The worst state among its apps that needs a mark: degraded or down.
    pub(crate) fn mark(&self, items: &[Item]) -> Option<Health> {
        worst(self.items.iter().filter_map(|i| items[*i].health))
    }

    /// The app that stands for the group on its tile: the first one, or the
    /// first in the worst state when one needs somebody.
    pub(crate) fn face<'a>(&self, items: &'a [Item]) -> Option<&'a Item> {
        let mark = self.mark(items);
        self.items
            .iter()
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
        let groups = self.pages.iter().flatten().map(|g| &self.groups[*g].items);
        let grouped: Vec<Vec<usize>> = groups.cloned().collect();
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
    /// The translated name of the infrastructure map.
    pub topology_name: &'a str,
    /// The translated name of films and series, for whoever has some to open
    /// (ADR 64).
    pub titles_name: Option<&'a str>,
    /// The name of the requests, for whoever follows them.
    pub requests_name: Option<&'a str>,
    /// The names of the shell's own apps: Services, Settings, the devices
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
        Module::Infra => "server servidor cluster workload node cpu memory memoria",
        Module::Pool => "machine maquina task tarefa tarea",
        Module::Storage => "disk disco volume nas backup zfs",
        Module::Networking => {
            "speed velocidade velocidad banda bandwidth port porta puerto ping latencia latency"
        }
        Module::Network => "dns vpn firewall adblock dhcp",
        Module::Security => {
            "security seguridad seguranca https certificate certificado reach tunnel trust"
        }
        Module::Monitoring => "alert alerta metric metrica check",
        Module::Ml => "ai ia model modelo llm",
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

/// A section tile is redundant when it repeats the app's destination or
/// when its entire screen would just list that one app.
fn redundant_section(src: &Sources<'_>, id: &str, section: &Item, app: &Item) -> bool {
    if section.key.strip_prefix("s:") != Some(id)
        || !app.key.starts_with("app:")
        || app.section.as_deref() != Some(id)
    {
        return false;
    }
    if section.open == app.open {
        return true;
    }
    if !matches!(app.open, Open::AppScreen { .. })
        || src.sections.get(id).is_none_or(|s| s.shows.is_some())
        || paapeos_app::domains::LEADS.contains(&id)
        || id == paapeos_core::studio::SECTION
    {
        return false;
    }
    let mut installed = src
        .installed
        .iter()
        .filter(|a| a.manifest.app.section.as_str() == id && a.state == AppState::Enabled);
    let Some(only) = installed.next() else {
        return false;
    };
    installed.next().is_none()
        && !only
            .manifest
            .widgets
            .iter()
            .any(|w| w.placement == Placement::Section)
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
            items.push(Item {
                key: format!("m:{}", module.slug()),
                name: name.clone(),
                icon: icons::Icon::Glyph(section.icon.as_str().to_string()),
                section: Some(section.id.as_str().to_string()),
                health: None,
                open: Open::Module(module),
                words: words_of(module),
                sign_in: None,
            });
            if module == Module::Infra && lab {
                items.push(Item {
                    key: "sys:topology".into(),
                    name: src.topology_name.to_owned(),
                    icon: icons::Icon::Glyph("network".into()),
                    section: Some(section.id.as_str().to_string()),
                    health: None,
                    open: Open::Topology,
                    words: vec!["topology topologia diagram diagrama network rede red vlan".into()],
                    sign_in: None,
                });
            }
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
            });
        }
        groups.push(Group {
            id: section.id.as_str().to_string(),
            name,
            icon: section.icon.as_str().to_string(),
            items: Vec::new(),
        });
    }
    if let Some(name) = src.titles_name {
        items.push(Item {
            key: "sys:titles".into(),
            name: name.to_owned(),
            icon: icons::Icon::Glyph("media".into()),
            // A member who is not shown the media section finds it among
            // all apps and in the search.
            section: group_of_module(src.sections, Module::Media).filter(|id| shown(id)),
            health: None,
            open: Open::Titles,
            words: words_of_titles(),
            sign_in: None,
        });
    }
    if let Some(name) = src.requests_name {
        items.push(Item {
            key: "sys:requests".into(),
            name: name.to_owned(),
            icon: icons::Icon::Glyph("requests".into()),
            section: group_of_module(src.sections, Module::Media).filter(|id| shown(id)),
            health: None,
            open: Open::Requests,
            words: words_of_requests(),
            sign_in: None,
        });
    }
    // The services of the registry: the real apps, with their logos. A
    // member's tile joins no group they are not shown.
    let reachable = |id: &String| lab || shown(id);
    let mut urls: Vec<String> = Vec::new();
    for status in src.services {
        let info = &status.service;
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
        let open = match &info.url {
            Some(url) if url.starts_with("http://") || url.starts_with("https://") => {
                urls.push(url.trim_end_matches('/').to_string());
                Open::Url(url.clone())
            }
            _ if lab => Open::Service(info.id.clone()),
            _ => Open::Nothing,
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
        });
    }
    // Web apps the registry does not already show.
    for app in src.apps {
        let url = app.url.trim_end_matches('/');
        let open = if url.is_empty() {
            // A link known by its name alone; a service's tile is there.
            if src.services.iter().any(|one| one.service.name == app.name) {
                continue;
            }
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
        });
    }
    // The shell's own apps; Services shows the lab's machinery.
    if lab {
        items.push(Item {
            key: "sys:services".into(),
            name: src.own_names.0.to_string(),
            icon: icons::Icon::Glyph("services".into()),
            section: None,
            health: None,
            open: Open::Services,
            words: vec!["services".into()],
            sign_in: None,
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
        });
    }
    if lab {
        watch(&mut items, src);
    }
    for own in &arrangement.groups {
        groups.push(Group {
            id: own.id.clone(),
            name: own.name.clone(),
            icon: "group".into(),
            items: Vec::new(),
        });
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
    for (i, item) in items.iter().enumerate() {
        if hidden.contains(&i) {
            continue;
        }
        let target = arrangement
            .places
            .get(&item.key)
            .and_then(|g| index.get(g.as_str()))
            .or_else(|| item.section.as_deref().and_then(|s| index.get(s)));
        if let Some(g) = target {
            placed[*g].push(i);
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
        if let [first, second] = members.as_slice() {
            if redundant_section(src, &groups[g].id, &items[*first], &items[*second]) {
                members.remove(0);
            }
        }
        groups[g].items = members;
    }
    // A group of one's own with nothing in it stays; a section with nothing
    // cannot happen (it holds its own screen).
    let mut pages: Vec<Vec<usize>> = Vec::new();
    let mut seen = vec![false; groups.len()];
    for page in &arrangement.pages {
        let ids: Vec<usize> = page
            .iter()
            .filter_map(|id| index.get(id.as_str()).copied())
            .filter(|g| !std::mem::replace(&mut seen[*g], true))
            .collect();
        if !ids.is_empty() {
            pages.push(ids);
        }
    }
    // Groups no page names (a new section, say) go after, six to a page.
    let per_page = paapeos_core::shell::prefs::PER_PAGE_MAX;
    for (g, _) in seen.iter().enumerate().filter(|(_, placed)| !**placed) {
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
mod tests {
    use super::*;
    use paapeos_core::model::AppSource;
    use paapeos_core::sections::SectionDeclaration;
    use paapeos_core::service::ServiceInfo;
    use paapeos_core::shell::prefs::{OwnGroup, Prefs};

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
            },
            health: Health::Up,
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
        let sections = catalog();
        build(
            &Sources {
                lang: "pt",
                sections: &sections,
                services,
                apps,
                installed,
                attention: Some(&[]),
                sign_ins: &[],
                topology_name: "Topologia do lab",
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
                sign_ins: &[],
                topology_name: "Topologia",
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
        let manifest = include_str!("../../../paapeos-core/src/apps/manifest/fixtures/link.toml")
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
        assert_eq!(of(&two), ["s:finance", "app:money", "app:bills"]);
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
        assert_eq!(state(&built, "m:infra"), Some(Health::Down));
        // The app of the service says it already.
        let built = of(&[infra(Health::Down, Some("alfa-01"))]);
        assert_eq!(state(&built, "m:infra"), Some(Health::Up));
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
            let group = built.groups.iter().find(|group| group.id == "infra");
            group.unwrap().face(&built.items).unwrap().key.clone()
        };
        assert_eq!(face(&[Health::Up; 3]), "m:infra");
        assert_eq!(
            face(&[Health::Degraded, Health::Down, Health::Down]),
            "svc:alfa-01"
        );
    }

    #[test]
    fn topology_is_an_app_in_the_infrastructure_group() {
        let built = home(&[], &[], &Arrangement::default());
        let infra = built.groups.iter().find(|g| g.id == "infra").unwrap();
        let map = infra
            .items
            .iter()
            .map(|i| &built.items[*i])
            .find(|item| item.key == "sys:topology")
            .unwrap();
        assert_eq!(map.name, "Topologia do lab");
        assert_eq!(map.open, Open::Topology);
    }

    #[test]
    fn networking_keeps_network_and_infrastructure_reachable() {
        let built = home(&[], &[], &Arrangement::default());
        for (id, module) in [
            ("networking", Module::Networking),
            ("network", Module::Network),
            ("infra", Module::Infra),
        ] {
            let group_index = built.groups.iter().position(|g| g.id == id).unwrap();
            assert!(
                built.pages.iter().any(|page| page.contains(&group_index)),
                "{id}"
            );
            let group = &built.groups[group_index];
            assert!(
                group
                    .items
                    .iter()
                    .any(|i| built.items[*i].open == Open::Module(module)),
                "{id}"
            );
        }
    }

    #[test]
    fn every_section_is_a_group_but_the_shells_own_parts() {
        let built = home(&[], &[], &Arrangement::default());
        let ids: Vec<&str> = built.groups.iter().map(|g| g.id.as_str()).collect();
        assert!(ids.contains(&"media") && ids.contains(&"finance"));
        assert!(!ids.contains(&"overview") && !ids.contains(&"apps") && !ids.contains(&"services"));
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
    fn services_go_to_the_group_of_their_module_with_their_logo() {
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
        }];
        let built = home(&services, &apps, &Arrangement::default());
        let media = built.groups.iter().find(|g| g.id == "media").unwrap();
        let names: Vec<&str> = media
            .items
            .iter()
            .map(|i| built.items[*i].name.as_str())
            .collect();
        // The web app at the same address is the service: shown once.
        assert_eq!(names, ["Mídia", "plex"]);
        let plex = &built.items[media.items[1]];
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
                sign_ins: &[],
                topology_name: "Topology",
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
                .find(|g| g.items.iter().any(|i| built.items[*i].key == "svc:sync"));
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
                sign_ins: &[],
                topology_name: "Topologia do lab",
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
}
