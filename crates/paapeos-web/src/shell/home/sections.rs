//! A section and its applications (ADR 92): which of them is the icon.

use super::{Item, Open, Sources, Stand};
use paapeos_core::apps::{AppState, InstalledApp, Placement};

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
pub(super) fn one_icon_each(items: &mut [Item], src: &Sources<'_>) {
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
