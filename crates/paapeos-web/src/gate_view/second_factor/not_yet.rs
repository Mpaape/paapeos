//! Whoever may not turn the second factor on from where they are is told so,
//! with what they can do now (ADR 90). It says nothing but of their own
//! session: Devices shows them the same.

use super::super::password::secret_field;
use super::super::{gate, link, problem, Frame, Moon, Panel};
use super::turning::Path;
use super::{Wrong, FORM};
use crate::icons::icon;
use crate::views::Ctx;
use maud::{html, Html};
use paapeos_core::model::time;
use paapeos_core::presentation::format;
use paapeos_core::roster::ACCOUNT_LEN;

/// Why not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Why {
    /// Another device let this one in less than a day ago.
    FirstDay {
        /// When, in unix seconds.
        since: u64,
        /// When that day is over.
        until: u64,
    },
    /// The session has less than its user's role.
    Role,
}

/// What helps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Helps {
    /// Their password, typed here: it opens a session that nobody approved.
    Password,
    /// The same in a browser: an application does not sign in again by itself.
    Browser,
    /// Another device, some hours, or whoever has the server.
    Others,
    /// Nothing is needed: it is on.
    IsOn,
}

/// One session that may not.
pub(crate) struct NotYet<'a> {
    pub(crate) why: Why,
    pub(crate) helps: Helps,
    /// The device that let this one in, by its rough name.
    pub(crate) by: Option<&'a str>,
    /// Whether that one is of the same user, who may do it there.
    pub(crate) theirs: bool,
}

/// `at` in the hour of the reader's device, which the script writes: what the
/// server knows is its own clock.
fn clock(cx: &Ctx, at: u64, bare: bool) -> Html {
    let at = time::rfc3339(at);
    let today = if bare {
        "{hour}"
    } else {
        cx.t("time.today_at")
    };
    let tomorrow = if bare {
        "{hour}"
    } else {
        cx.t("time.tomorrow_at")
    };
    html! {
        time datetime=(at) data-clock="" data-today=(today) data-tomorrow=(tomorrow) { (format::timestamp(&at)) }
    }
}

/// `text` with `{device}` and `{time}` in their places.
fn filled(text: &str, device: &str, time: &Html) -> Html {
    html! {
        @for (at, part) in text.split("{device}").enumerate() {
            @if at > 0 { b { (device) } }
            @for (at, part) in part.split("{time}").enumerate() {
                @if at > 0 { (time) }
                (part)
            }
        }
    }
}

/// The page.
pub(crate) fn not_yet(cx: &Ctx, path: &Path, page: &NotYet, wrong: Option<Wrong>) -> Html {
    let whose = page.by.unwrap_or_default();
    let fields = html! {
        @if page.why == Why::Role {
            div class="field" {
                input id="username" name="username" type="text" required maxlength=(ACCOUNT_LEN) autocomplete="username"
                    autocapitalize="none" spellcheck="false" autocorrect="off" enterkeyhint="next" value=(path.name);
                label for="username" { (cx.t("auth.name")) }
            }
        } @else {
            input type="text" name="username" value=(path.name) autocomplete="username" hidden;
        }
        (secret_field(cx, "password", cx.t("auth.password"), false, wrong == Some(Wrong::Password), true))
    };
    let more = match (page.helps, page.why) {
        (Helps::Password, Why::FirstDay { .. }) => html! { " " (cx.t("second.notyet.password")) },
        (Helps::Password, Why::Role) => html! { " " (cx.t("second.notyet.sign_in")) },
        (Helps::Browser, _) => html! { " " (cx.t("second.notyet.browser")) },
        (Helps::Others, Why::FirstDay { until, .. }) => {
            let key = if page.theirs && page.by.is_some() {
                "second.notyet.elsewhere"
            } else {
                "second.notyet.after"
            };
            html! { " " (filled(cx.t(key), whose, &clock(cx, until, false))) }
        }
        (Helps::Others, Why::Role) | (Helps::IsOn, _) => html! {},
    };
    let panel = Panel {
        title: cx.t(if page.helps == Helps::IsOn {
            "second.title"
        } else {
            "second.notyet.title"
        }),
        close: None,
        frame: Frame::Form,
        zone: html! {
            @if page.helps == Helps::IsOn {
                div class="row fine" { (icon("check")) span { (cx.t("second.codes.on")) } }
            } @else if let Why::FirstDay { since, .. } = page.why {
                div class="row" {
                    (icon("devices"))
                    span {
                        (cx.t("second.notyet.today"))
                        small {
                            @if page.by.is_some() {
                                (filled(&cx.t("second.notyet.by").replace("{device}", whose), "", &clock(cx, since, true)))
                            } @else {
                                (clock(cx, since, true))
                            }
                        }
                    }
                }
            }
            @if let Some(wrong) = wrong { (problem(&wrong.said(cx))) }
            @else {
                p {
                    (cx.t(match page.why {
                        Why::FirstDay { .. } => "second.notyet.first_day",
                        Why::Role => "second.notyet.role",
                    }))
                    (more)
                }
            }
            @if page.helps == Helps::Password { (path.form(Some("prove"), None, &fields)) }
            @if page.helps == Helps::Others {
                p class="label" { (cx.t("second.notyet.server")) }
                div class="line" { code { "paaped password --user " (path.name) } }
            }
        },
        acts: html! {
            @if page.helps == Helps::Password {
                button type="submit" form=(FORM) class="button primary" { (cx.t("device.continue")) }
            }
            (link(if path.app.is_some() { "/" } else { path.next }, cx.t("auth.back"), false))
        },
        last: None,
    };
    gate(cx, &Moon::Hour, None, &panel)
}
