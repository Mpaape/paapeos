//! A section and its applications (ADR 92): which of them is the icon.

use super::{Item, Open, Sources, Stand};
use crate::shell::icons::Icon;
use paapeos_core::apps::{AppState, InstalledApp, Placement};
use paapeos_core::shell::launcher::module_of_service;
use std::collections::BTreeSet;

/// Whether the screen of `section` shows something besides the apps placed in
/// it: then it is a place of its own, and its one app is inside it. What its
/// one app shows there does not count when that app has places of its own:
/// the first of them is where a person goes.
fn shows_its_own(src: &Sources<'_>, section: &str) -> bool {
    let Some(declared) = src.sections.get(section) else {
        return false;
    };
    let placed = |app: &&InstalledApp| {
        app.state == AppState::Enabled && app.manifest.app.section.as_str() == section
    };
    let widget = |app: &InstalledApp| {
        let mut widgets = app.manifest.widgets.iter();
        widgets.any(|widget| widget.placement == Placement::Section)
    };
    let mut apps = src.installed.iter().filter(placed);
    let apps = match (apps.next(), apps.next()) {
        (Some(only), None) => widget(only) && only.manifest.app.places.is_empty(),
        (first, second) => first.into_iter().chain(second).chain(apps).any(widget),
    };
    // Personal data counts when a service gives it: without one its page
    // would only say how to add it, above the app that is there already.
    let given = |capability| {
        let mut services = src.services.iter();
        services.any(|status| status.service.capabilities.contains(&capability))
    };
    declared.module.is_some()
        || declared.shows.is_some_and(given)
        || paapeos_app::domains::LEADS.contains(&section)
        || section == paapeos_core::studio::SECTION
        || apps
}

/// Whether the files have nothing for who looks: they read no folder, and may
/// add none. The server adds that section by itself, for every member.
fn no_files(src: &Sources<'_>, section: &str) -> bool {
    let acts = src.caller.is_none_or(|caller| caller.role.may_act());
    section == "files" && src.folders.is_empty() && !acts
}

/// A service that is the one place of a module of its own, such as the vault,
/// is that module: the module keeps its name and opens its screen, with the
/// service's mark and state, and is found by the service's names. The service
/// is no second icon.
fn its_service(items: &mut [Item], src: &Sources<'_>) {
    for status in src.services {
        let info = &status.service;
        let Some(module) = module_of_service(&info.capabilities) else {
            continue;
        };
        let key = format!("m:{}", module.slug());
        let Some(at) = items.iter().position(|item| item.key == key) else {
            continue;
        };
        let svc = items
            .iter()
            .position(|item| super::is_service(item, &info.id));
        let Some(svc) = svc else {
            continue;
        };
        if items[svc].stand == Stand::Same {
            continue;
        }
        let (icon, health, words) = {
            let service = &items[svc];
            let words = std::iter::once(service.name.clone())
                .chain(service.words.iter().cloned())
                .collect::<Vec<_>>();
            (service.icon.clone(), service.health, words)
        };
        items[at].icon = icon;
        if let Some(health) = health {
            let old = items[at].health;
            items[at].health =
                Some(super::worst(old.into_iter().chain([health])).unwrap_or(health));
        }
        for word in words {
            if !items[at].words.contains(&word) {
                items[at].words.push(word);
            }
        }
        items[svc].stand = Stand::Same;
    }
}

/// A section and its application are one icon: of a section that would only
/// name its one app, the app's, called as the section is; of one that shows
/// something of its own, the section's. The files are no icon of who has none:
/// the ids of the sections left out are the answer. An app with a site of its
/// own stands where its operator put it, also out of a section that shows more;
/// and a section that would only name an app of `hidden_in`, which is nowhere, is
/// not there either.
pub(super) fn one_icon_each(
    items: &mut [Item],
    src: &Sources<'_>,
    hidden_in: &BTreeSet<&str>,
) -> BTreeSet<String> {
    let mut barren = BTreeSet::new();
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
            [] if no_files(src, &id) || !own && hidden_in.contains(id.as_str()) => {
                items[at].stand = Stand::Same;
                barren.insert(id.clone());
            }
            [] => {}
            [app] if own && matches!(items[*app].open, Open::Site { .. }) => {}
            [app] if own => {
                items[*app].stand = Stand::Within(items[at].name.clone());
                // A section that brought no drawing has the one of its app.
                if matches!(&items[at].icon, Icon::Glyph(name) if name == "apps") {
                    items[at].icon = items[*app].icon.clone();
                }
            }
            [app] => {
                let name = items[at].name.clone();
                let called = std::mem::replace(&mut items[*app].name, name);
                items[*app].words.push(called);
                // One that brought no drawing of its own has the section's.
                if matches!(&items[*app].icon, Icon::Glyph(name) if name == "apps") {
                    items[*app].icon = items[at].icon.clone();
                }
                items[at].stand = Stand::Same;
            }
            // Its screen only names its apps, which are here.
            _ if !own => items[at].stand = Stand::Same,
            _ => {}
        }
        // One without a screen of its own opens its section's.
        for app in apps {
            if own && matches!(items[app].open, Open::Section(_)) {
                items[app].stand = Stand::Within(items[at].name.clone());
            }
        }
    }
    its_service(items, src);
    barren
}
