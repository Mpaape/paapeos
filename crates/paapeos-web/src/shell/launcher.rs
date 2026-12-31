//! The menu (ADR 92): the places of the system over the whole screen, in few
//! groups by what a person comes to do, with the folder of the tools among the
//! system's own. What is a part of a place is kept beside it for the search.
//! The page holds it as a template, and another for arranging it: `launcher.js`
//! opens it, moves the focus, searches, and sends what a person arranges.

use super::folder;
use super::home::menu::{Part, Slot};
use super::home::{Home, Item, Stand, TOOLS};
use super::icons::{line, tile_of};
use super::page::{app, place, place_that, PageInput, Tx};
use maud::{html, Html};
use paapeos_core::shell::launcher::Area;
use paapeos_core::shell::prefs::ALWAYS_ON;

/// The name of a group of the menu.
fn name_of(tx: &Tx<'_>, area: Area) -> String {
    tx.t(&format!("shell.area.{area}"))
}

/// One place of the menu: the folder of the tools as its button, a program a
/// person goes to with what it does, any other as its icon.
fn slot(tx: &Tx<'_>, home: &Home, slot: &Slot) -> Html {
    match slot.does {
        _ if slot.item.key == TOOLS => folder::icon(tx, home),
        Some(does) => {
            let does = tx.t(&format!("shell.does.{}", does.slug()));
            place_that(tx, home, &slot.item, "gi", &does)
        }
        None => place(tx, home, &slot.item, "gi"),
    }
}

/// One group: its name and its places that are on. One with none is not drawn.
fn part(tx: &Tx<'_>, home: &Home, part: &Part) -> Html {
    let name = name_of(tx, part.area);
    html! {
        @if part.shown().next().is_some() {
            section class="shelf" data-area=(part.area.slug()) aria-label=(name) {
                h3 { (name) }
                div class="grid" {
                    @for one in part.shown() { (slot(tx, home, one)) }
                }
            }
        }
    }
}

/// The search, the way out and the way to arrange the menu, over the groups
/// on a computer; on a phone the first two are under the thumb.
fn head(tx: &Tx<'_>, kept: bool) -> Html {
    let ask = tx.t("shell.search_placeholder");
    html! {
        header class="lp-top" {
            h2 { (tx.t("shell.all_apps")) }
            div class="glass-search" {
                span class="glass-search__icon" aria-hidden="true" { (line("search")) }
                input class="glass-input" type="search" aria-label=(ask) placeholder=(ask) aria-controls="lp-found"
                    autocomplete="off" autocapitalize="off" spellcheck="false" enterkeyhint="go";
            }
            button class="lp-x" type="button" aria-label=(tx.t("shell.close")) { kbd { "Esc" } (line("x")) }
            // Who keeps nothing here arranges nothing.
            @if kept {
                button class="lp-org" type="button" { (line("sliders")) span { (tx.t("shell.organize")) } }
            }
            p class="lp-n" role="status" {}
        }
    }
}

/// One place where the menu is arranged: its group, its order, and whether it
/// is on. The settings have no switch: the way back is there.
fn row(tx: &Tx<'_>, part: &Part, one: &Slot) -> Html {
    let item = &one.item;
    let said = |key: &str| tx.t(key).replace("{name}", &item.name);
    let areas = Area::ALL;
    html! {
        li class="org-row" data-key=(item.key) data-off[!one.on] {
            (tile_of(&item.icon, &item.name))
            b class=[(item.name.chars().count() > 10).then_some("long")] { (item.name) }
            label class="org-to" {
                span aria-hidden="true" { (tx.t("shell.organize.group")) (line("down")) }
                select aria-label=(said("shell.organize.group_of")) {
                    @for area in areas {
                        option value=(area.slug()) selected[area == part.area] { (name_of(tx, area)) }
                    }
                }
            }
            button type="button" data-step="-1" aria-label=(said("shell.organize.up")) { (line("up")) }
            button type="button" data-step="1" aria-label=(said("shell.organize.down")) { (line("down")) }
            @if item.key == ALWAYS_ON { i class="org-sw" aria-hidden="true" {} }
            @else {
                button class="org-sw" type="button" role="switch" aria-checked=(one.on) aria-label=(item.name) { i {} }
            }
        }
    }
}

/// Where the menu is arranged: every group with its places, those turned off
/// among them.
fn organize(tx: &Tx<'_>, home: &Home) -> Html {
    html! {
        template id="organize" {
            div class="org" role="group" aria-label=(tx.t("shell.organize.title")) {
                header class="org-h" {
                    h2 { (tx.t("shell.organize.title")) }
                    p { (tx.t("shell.organize.note")) }
                    button class="org-reset" type="button" { (tx.t("shell.organize.restore")) }
                    button class="org-done" type="button" { (line("check")) span { (tx.t("shell.done")) } }
                }
                p class="org-n" role="status" {}
                div class="org-parts" {
                    @for part in &home.menu {
                        @let name = name_of(tx, part.area);
                        section class="org-part" data-area=(part.area.slug()) aria-label=(name) {
                            h3 {
                                span { (name) }
                                button type="button" data-move="-1" aria-label=(tx.t("shell.organize.up").replace("{name}", &name)) { (line("up")) }
                                button type="button" data-move="1" aria-label=(tx.t("shell.organize.down").replace("{name}", &name)) { (line("down")) }
                            }
                            ul { @for one in &part.slots { (row(tx, part, one)) } }
                        }
                    }
                }
            }
        }
    }
}

/// The templates: what the launcher shows, and what only the search does.
pub(super) fn draw(tx: &Tx<'_>, input: &PageInput<'_>) -> Html {
    let home = input.home;
    let found = |item: &&Item| {
        let shown = item.is_place() || item.is_tool() || home.rank.contains_key(&item.key);
        !shown && item.stand != Stand::Same
    };
    html! {
        template id="launcher" {
            div class="grab" aria-hidden="true" { i {} }
            (head(tx, input.kept))
            div class="lp-scroll" {
                div class="shelves" {
                    @for one in &home.menu { (part(tx, home, one)) }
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
        @if input.kept { (organize(tx, home)) }
        template id="same" {
            @for item in home.items.iter().filter(|i| i.stand == Stand::Same) { (app(tx, home, item, "gi")) }
        }
        template id="found" {
            @for item in home.items.iter().filter(found) { (app(tx, home, item, "gi")) }
        }
    }
}
