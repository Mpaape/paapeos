//! The bar at the top, in two pieces of glass: the system and the window in
//! front at the left, what is going on at the right. And the control centre,
//! which comes down from it: the four themes, less motion, no blur, the two
//! steps of whoever reads it and the ways to let somebody in. A control is
//! here only when it does something in a browser: there is no brightness, no
//! volume and no radio to pretend.

use super::glasses::{island, Playing};
use super::icons::{self, line};
use super::page::{client_links, PageInput, Tx, CLIENT_SIGN_OUT};
use maud::{html, Html};
use paapeos_core::shell::theme::{self, LIGHTS};

/// The name of a built-in theme, in the reader's language when it has one.
pub(super) fn theme_name(tx: &Tx<'_>, id: &str, own: &str) -> String {
    let key = format!("theme.name.{id}");
    let name = tx.t(&key);
    if name == key {
        own.to_string()
    } else {
        name
    }
}

/// The bar. `health` is the word of the state of the system, and `label` what
/// it says to who hears it.
pub(super) fn bar(
    tx: &Tx<'_>,
    input: &PageInput<'_>,
    health: &str,
    label: &str,
    on: Option<&Playing>,
    needs: Option<&str>,
) -> Html {
    html! {
        header id="bar" aria-label=(tx.t("shell.bar")) {
            div class="pil v" id="pil-l" {
                i class="gl" {}
                button class="bb" id="b-brand" aria-label=(tx.t("shell.menu")) aria-haspopup="menu" aria-expanded="false" { (line("mark")) }
                span id="appname" {}
                button class="bw" id="b-window" type="button" aria-haspopup="menu" aria-expanded="false" hidden { (tx.t("shell.window")) }
            }
            span class="sp" {}
            div class="pil v" id="pil-r" {
                i class="gl" {}
                (island(tx, input.home, on))
                button id="b-new" class="bt" hidden { (line("plus")) span { (tx.t("shell.new_group")) } }
                button id="b-done" class="bt" hidden { i { (line("check")) } span { (tx.t("shell.done")) } }
                // The dock has the search at hand: this one is only the sign
                // the script draws with.
                button class="bb" id="b-search" hidden aria-label=(tx.t("shell.search")) aria-keyshortcuts="Control+K Meta+K /" { (line("search")) }
                button id="b-health" class={ "bb" @if needs.is_some() { " with-text" } }
                    aria-label=(label) aria-haspopup="dialog" {
                    (icons::health(health))
                    @if let Some(text) = needs { span class="bh-t" { (text) } }
                }
                button class="bb" id="b-control" aria-label=(tx.t("shell.control")) aria-haspopup="dialog" aria-expanded="false" { (line("sliders")) }
                @if input.centre {
                    button class="bb" id="b-bell" aria-label=(tx.t("shell.notifications")) aria-haspopup="dialog" { (line("bell")) i class="dot" hidden {} }
                }
                time id="clock" {}
            }
        }
    }
}

/// One control that is on or off.
fn switch(id: &str, name: &str) -> Html {
    html! {
        button class="cc-s" type="button" role="switch" aria-checked="false" data-switch=(id) {
            span { (name) } i class="sw" aria-hidden="true" {}
        }
    }
}

fn act(id: &str, icon: &str, name: &str) -> Html {
    html! { button class="cc-t" type="button" data-act=(id) { (line(icon)) span { (name) } } }
}

/// Signing out, in the control centre: it is the person's, and no app. A
/// client with a credential of its own answers its link; nothing where nobody
/// holds a session.
fn way_out(tx: &Tx<'_>, input: &PageInput<'_>) -> Html {
    let remembered = input
        .devices
        .as_ref()
        .is_some_and(|devices| devices.remembered);
    html! {
        @if input.csrf.is_some() {
            form class="cc-out" method="post" action="/logout" {
                input type="hidden" name="csrf" value=[input.csrf];
                button class="cc-s" type="submit" { span { (tx.t("shell.sign_out")) } (line("out")) }
                @if remembered {
                    button class="cc-s" type="submit" name="forget" value="on" { span { (tx.t("out.sign_out_forget")) } (line("out")) }
                }
            }
        }
        @for (path, key, icon) in client_links(input).into_iter().filter(|one| one.1 == CLIENT_SIGN_OUT) {
            a class="cc-s" href=(path) { span { (tx.t(key)) } (line(icon)) }
        }
    }
}

/// The control centre and the menu of a window, kept until they are opened.
pub(super) fn sheets(tx: &Tx<'_>, input: &PageInput<'_>) -> Html {
    let lights = LIGHTS
        .into_iter()
        .filter_map(|id| Some((id, theme_name(tx, id, &theme::builtin(id)?.name))));
    html! {
        template id="control" {
            div class="cc" {
                div class="cc-ts" {
                    button class="cc-t" type="button" data-switch="full" aria-pressed="false" { (line("screen")) span { (tx.t("shell.full_screen")) } }
                    @if let Some(on) = input.two_steps {
                        button class="cc-t" type="button" data-act="second-factor" aria-pressed=[on.then_some("true")] {
                            (line(if on { "shield-on" } else { "shield" }))
                            span { (tx.t(if on { "second.tile.on" } else { "second.tile.off" })) }
                        }
                    }
                    @if let Some(devices) = &input.devices {
                        (act("add-device", "phone", &tx.t("shell.add_device")))
                        @if devices.operator { (act("invite-user", "add-person", &tx.t("shell.invite_user"))) }
                    }
                }
                section class="cc-g" aria-labelledby="cc-theme" {
                    h3 id="cc-theme" { (tx.t("shell.theme")) }
                    div class="cc-l" role="group" aria-labelledby="cc-theme" {
                        @for (id, name) in lights {
                            button class="cc-m" type="button" data-light=(id) aria-pressed="false" {
                                span class={ "lt th-" (id) } aria-hidden="true" { i {} } span { (name) }
                            }
                        }
                    }
                }
                (switch("still", &tx.t("shell.less_motion")))
                (switch("solid", &tx.t("shell.no_blur")))
                (way_out(tx, input))
            }
        }
        template id="window-menu" {
            div role="menu" {
                @for (place, key, keys) in [
                    ("left", "shell.window.left", "Ctrl Alt \u{2190}"),
                    ("right", "shell.window.right", "Ctrl Alt \u{2192}"),
                    ("full", "shell.window.full", "Ctrl Alt \u{2191}"),
                    ("free", "shell.window.free", "Ctrl Alt \u{2193}"),
                ] {
                    button role="menuitem" type="button" data-stand=(place) { span { (tx.t(key)) } kbd { (keys) } }
                }
                button role="menuitem" type="button" data-stand="away" { span { (tx.t("shell.minimize")) } }
                button role="menuitem" type="button" data-stand="shut" { span { (tx.t("shell.close")) } kbd { "Esc" } }
            }
        }
    }
}
