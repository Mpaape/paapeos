//! The dock: a drop for all the apps, a capsule with the places of every day,
//! what the person put there and what is open, and a drop for the search. On
//! a phone the places of every day are on the home, over it, and the capsule
//! holds only what the person put there.

use super::home::Home;
use super::icons::{tile, Icon};
use super::page::{place, Tx};
use maud::{html, Html};

/// One of the two drops.
fn drop(tx: &Tx<'_>, sys: &str, key: &str) -> Html {
    let name = tx.t(key);
    html! {
        button class="di sys drop v" data-sys=(sys) aria-label=(name) aria-haspopup="dialog" {
            i class="gl" {} (tile(&Icon::Glyph(sys.into()))) span class="tip" aria-hidden="true" { (name) }
        }
    }
}

pub(super) fn draw(tx: &Tx<'_>, home: &Home) -> Html {
    html! {
        nav id="dock" aria-label=(tx.t("shell.dock")) {
            (drop(tx, "launcher", "shell.all_apps"))
            div class="caps v" {
                i class="gl" {}
                @for i in &home.everyday { (place(tx, home, &home.items[*i], "di mv day")) }
                @for i in &home.dock { (place(tx, home, &home.items[*i], "di mv")) }
                i class="dsep" aria-hidden="true" {}
            }
            (drop(tx, "search", "shell.search"))
        }
    }
}
