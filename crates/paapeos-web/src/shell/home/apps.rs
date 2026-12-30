//! The installed apps on the home: where each stands and what its icon opens.
//! One whose own site its operator declared with a `place` stands there and
//! opens that site (ADR 92); any other stands where its section does and opens
//! its first screen.

use super::names::{both, called, Address};
use super::{Item, Open, Sources, Stand, OWN_PARTS};
use crate::shell::icons;
use paapeos_app::sites::AppSite;
use paapeos_core::apps::InstalledApp;
use paapeos_core::model::{App, Module};
use paapeos_core::shell::launcher::{of_section, NetworkTab, Shelf};
use std::collections::BTreeSet;

/// Whether `link`, at `at`, is the app `one`, whose own address is `own`: it
/// has the name of its id, or its address. The name alone is not enough for a
/// link that its operator put in a place, when the app's site, of `sites`, is
/// known to be at another host: that is another program.
pub(super) fn is(
    one: &InstalledApp,
    own: Option<&Address>,
    link: &App,
    at: Option<&Address>,
    sites: &[AppSite],
) -> bool {
    let id = one.manifest.app.id.as_str();
    let mut known = sites.iter().filter(|site| site.app == id).peekable();
    let elsewhere = link.place.is_some()
        && at.is_some()
        && known.peek().is_some()
        && !known.any(|site| site.is_at(&link.url));
    both(own, at) || (called(&link.name) == id && !elsewhere)
}

/// Whether what answers at `at` is the site `site`, by whichever scheme: its
/// page, or one below it when it has a path of its own.
pub(super) fn is_of(site: &AppSite, at: Option<&Address>) -> bool {
    both(Address::of(&site.url).as_ref(), at)
}

/// What the icon of `one` opens where it has no site of its own: its first
/// place, else its section's screen.
fn screen(one: &InstalledApp, module: Option<Module>) -> Open {
    let info = &one.manifest.app;
    match (info.places.first(), module) {
        (Some(first), _) => Open::AppScreen {
            app: info.id.to_string(),
            screen: first.to_string(),
        },
        (None, Some(module)) => Open::Module(module),
        (None, None) => Open::Section(info.section.as_str().to_string()),
    }
}

/// Puts the apps of `theirs` among `items`, each with its own address. The
/// answer is the sections of those that are hidden. `sites` are those of them
/// that their operator put somewhere.
pub(super) fn stand<'a>(
    items: &mut Vec<Item>,
    src: &Sources<'_>,
    theirs: &[(&'a InstalledApp, Option<Address>)],
    sites: &[&AppSite],
    links: &[(&App, Option<Address>)],
) -> BTreeSet<&'a str> {
    let mut hidden_in = BTreeSet::new();
    for (installed, own) in theirs {
        let info = &installed.manifest.app;
        let site = sites.iter().find(|site| site.app == info.id.as_str());
        let put = site.and_then(|site| site.place);
        if put == Some(Shelf::Hidden) {
            hidden_in.insert(info.section.as_str());
            continue;
        }
        let place = src.sections.get(info.section.as_str());
        let module = place.and_then(|section| section.module);
        let here = screen(installed, module);
        let stand = match (put, place.and_then(of_section), &here, place) {
            // Where its operator put it.
            (Some(put), ..) => Stand::On(put),
            // Without a screen of its own it opens its module's.
            (None, _, Open::Module(module), Some(place)) if !OWN_PARTS.contains(module) => {
                // Its part of the network is no place of its own.
                let whole = NetworkTab::of(*module).map(|_| src.network_names.0);
                Stand::Within(whole.unwrap_or(place.names.get(src.lang)).to_string())
            }
            // It stands where its section does. In a part of the network, or in
            // one of the shell's own, it is still a place: somebody installed it.
            (None, shelf, ..) => Stand::On(shelf.unwrap_or(Shelf::Everyday)),
        };
        let open = match (site, here) {
            (None, here) => here,
            (Some(site), Open::AppScreen { app, screen }) => Open::Site {
                url: site.url.clone(),
                first: Some((app, screen)),
            },
            (Some(site), _) => Open::Site {
                url: site.url.clone(),
                first: None,
            },
        };
        // What its links are called finds it as well.
        let of_it = |(link, at): &&(&App, Option<Address>)| {
            let there = site.is_some_and(|site| is_of(site, at.as_ref()));
            there || is(installed, own.as_ref(), link, at.as_ref(), src.sites)
        };
        let called = links
            .iter()
            .filter(of_it)
            .map(|(link, _)| link.name.clone());
        items.push(Item {
            key: format!("app:{}", info.id.as_str()),
            name: info.names.pick(&info.name, src.lang).to_string(),
            icon: icons::for_installed(info.icon.as_str(), &info.name),
            section: place
                .filter(|section| !section.module.is_some_and(|m| OWN_PARTS.contains(&m)))
                .map(|section| section.id.as_str().to_string()),
            health: installed.health,
            open,
            words: std::iter::once(info.id.as_str().to_string())
                .chain(called)
                .collect(),
            stand,
        });
    }
    hidden_in
}
