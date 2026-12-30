//! The launcher (ADR 92): the places of the system, what is used every day
//! first and then the system, and one way into the folder of the tools. What
//! is a part of a place, and every tool, is kept beside it for the search.

use super::home::{worst, Home, Item, Open, Stand, TOOLS};
use super::icons::{line, tile};
use super::page::{app, badge, sign_out, state_label, Tx};
use maud::{html, Html};
use paapeos_core::model::Module;
use paapeos_core::shell::launcher::{rank, Shelf};

/// How many of the tools show their icon on the way into their folder.
const SHOWN: usize = 6;

/// What stands on `shelf`: in the order of the sections, and the system in
/// its own, with the settings last.
pub(super) fn places(home: &Home, shelf: Shelf) -> Vec<&Item> {
    let on = home.items.iter().filter(|i| i.stand == Stand::On(shelf));
    let mut places: Vec<&Item> = on.collect();
    if shelf == Shelf::System {
        places.sort_by_key(|item| {
            let module = match item.open {
                Open::Module(module) => Some(module),
                Open::Network(_) => Some(Module::Network),
                _ => None,
            };
            (item.open == Open::Settings, rank(module))
        });
    }
    if shelf == Shelf::Everyday {
        // An app stands where its section does, and what is of none is last.
        places.sort_by_key(|item| {
            let of = |id: &String| home.groups.iter().position(|group| &group.id == id);
            item.section.as_ref().and_then(of).unwrap_or(usize::MAX)
        });
    }
    places
}

/// One shelf: its name, and its places.
fn shelf(tx: &Tx<'_>, home: &Home, shelf: Shelf, last: &Html) -> Html {
    let places = places(home, shelf);
    let name = tx.t(&format!("shell.{shelf}"));
    html! {
        @if !places.is_empty() {
            section class="shelf" aria-label=(name) {
                h3 { (name) }
                div class="grid" {
                    @for item in &places { (app(tx, home, item, "gi")) }
                    (last)
                }
            }
        }
    }
}

/// The way into the folder: the first of its icons, those that need somebody
/// before the others, and how many there are.
fn tools(tx: &Tx<'_>, home: &Home) -> Html {
    let Some(folder) = home.items.iter().find(|item| item.key == TOOLS) else {
        return html! {};
    };
    let mut all: Vec<&Item> = home.items.iter().filter(|item| item.is_tool()).collect();
    if all.is_empty() {
        return html! {};
    }
    all.sort_by_key(|item| worst(item.health.into_iter()).is_none());
    let mut some: Vec<&Item> = Vec::new();
    for item in &all {
        // Each of its own drawing: three of one say nothing.
        if some.len() < SHOWN && !some.iter().any(|one| one.icon == item.icon) {
            some.push(item);
        }
    }
    let mark = worst(all.iter().filter_map(|item| item.health));
    let count = tx.count("shell.tools_count", all.len());
    html! {
        a class="gi tools" href="/services" data-key=(folder.key) data-open="services" data-name=(folder.name)
            data-words=(folder.words.join(" "))
            aria-label=(format!("{}, {count}{}", folder.name, state_label(tx, mark))) {
            (tile(&folder.icon)) (badge(mark))
            span class="tl" { span class="nm" { (folder.name) } small { (count) } }
            span class="some" aria-hidden="true" { @for item in some { (tile(&item.icon)) } }
            (line("chev"))
        }
    }
}

/// The templates: what the launcher shows, and what only the search does.
pub(super) fn draw(tx: &Tx<'_>, home: &Home, csrf: Option<&str>) -> Html {
    let found = |item: &&Item| {
        let shown = item.is_place() || item.key == TOOLS && home.items.iter().any(Item::is_tool);
        !shown && item.stand != Stand::Same
    };
    // The system's menu has no button on a phone.
    let way_out = sign_out(tx, csrf);
    html! {
        template id="launcher" {
            div class="shelves" {
                (shelf(tx, home, Shelf::Everyday, &html! {}))
                (shelf(tx, home, Shelf::System, &way_out))
                (tools(tx, home))
            }
        }
        // What is the same as an icon of these: what leads to it by its
        // section finds it here.
        template id="same" {
            @for item in home.items.iter().filter(|i| i.stand == Stand::Same) { (app(tx, home, item, "gi")) }
        }
        template id="found" {
            @for item in home.items.iter().filter(found) { (app(tx, home, item, "gi")) }
        }
    }
}
