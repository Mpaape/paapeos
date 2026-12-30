//! The launcher (ADR 92): the places of the system over the whole screen,
//! what is used every day first and then the system, with the folder of the
//! tools at its end. What is a part of a place is kept beside it for the
//! search. The page holds it as a template; `launcher.js` opens it, moves the
//! focus and searches.

use super::folder;
use super::home::{Home, Item, Open, Stand, TOOLS};
use super::icons::line;
use super::page::{app, place, sign_out, PageInput, Tx};
use maud::{html, Html};
use paapeos_core::model::Module;
use paapeos_core::shell::launcher::{rank, Shelf};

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

/// One shelf: its name, its places, and `last`.
fn shelf(tx: &Tx<'_>, home: &Home, shelf: Shelf, last: &Html) -> Html {
    let places = places(home, shelf);
    let name = tx.t(&format!("shell.{shelf}"));
    html! {
        @if !places.is_empty() {
            section class="shelf" data-shelf=(shelf.slug()) aria-label=(name) {
                h3 { (name) }
                div class="grid" {
                    @for item in places { (place(tx, home, item, "gi")) }
                    (last)
                }
            }
        }
    }
}

/// The search, the way out and the ways to each part, over the shelves on a
/// computer; on a phone the first two are under the thumb.
fn head(tx: &Tx<'_>, home: &Home) -> Html {
    let ask = tx.t("shell.search_placeholder");
    let tools = folder::count(home);
    let shown = |shelf| !places(home, shelf).is_empty();
    html! {
        header class="lp-top" {
            h2 { (tx.t("shell.all_apps")) }
            div class="glass-search" {
                span class="glass-search__icon" aria-hidden="true" { (line("search")) }
                input class="glass-input" type="search" aria-label=(ask) placeholder=(ask) aria-controls="lp-found"
                    autocomplete="off" autocapitalize="off" spellcheck="false" enterkeyhint="go";
            }
            button class="lp-x" type="button" aria-label=(tx.t("shell.close")) { kbd { "Esc" } (line("x")) }
            nav class="glass-segmented" aria-label=(tx.t("shell.go_to")) {
                @for (i, one) in [Shelf::Everyday, Shelf::System].into_iter().filter(|one| shown(*one)).enumerate() {
                    button class="glass-segmented__item" type="button" data-go=(one.slug()) aria-pressed=(i == 0) { (tx.t(&format!("shell.{one}"))) }
                }
                @if tools > 0 {
                    button class="glass-segmented__item" type="button" data-go="tools" aria-pressed="false" {
                        (tx.t("shell.tools")) span class="glass-segmented__badge" { (tools) }
                    }
                }
            }
            p class="lp-n" role="status" {}
        }
    }
}

/// The templates: what the launcher shows, and what only the search does.
pub(super) fn draw(tx: &Tx<'_>, input: &PageInput<'_>) -> Html {
    let home = input.home;
    let found = |item: &&Item| {
        let shown =
            item.is_place() || item.is_tool() || item.key == TOOLS && folder::count(home) > 0;
        !shown && item.stand != Stand::Same
    };
    let last = html! {
        (folder::icon(tx, home))
        // The system's menu has no button on a phone.
        (sign_out(tx, input.csrf))
    };
    html! {
        template id="launcher" {
            div class="grab" aria-hidden="true" { i {} }
            (head(tx, home))
            div class="lp-scroll" {
                div class="shelves" {
                    (shelf(tx, home, Shelf::Everyday, &html! {}))
                    (shelf(tx, home, Shelf::System, &last))
                    (folder::band(tx, input))
                }
                div class="lp-found" id="lp-found" role="group" aria-label=(tx.t("shell.found")) hidden {}
            }
            p class="lp-keys" aria-hidden="true" {
                span { kbd { "\u{2190}" } kbd { "\u{2192}" } kbd { "\u{2191}" } kbd { "\u{2193}" } (tx.t("shell.keys.choose")) }
                span { kbd { "Enter" } (tx.t("shell.keys.open")) }
                span { (tx.t("shell.keys.type")) }
                span { kbd { "Esc" } (tx.t("shell.keys.close")) }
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
