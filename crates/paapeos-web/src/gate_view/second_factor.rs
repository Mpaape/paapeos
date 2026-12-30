//! The pages of the second factor (ADR 90): the code asked after the
//! password, and the page where a user turns it on and off.

use super::password::{minutes, secret_field};
use super::{gate, lines, link, problem, sentence, Frame, Moon, Panel};
use crate::auth::Via;
use crate::controllers::second_factor::{CODE_PATH, SECOND_FACTOR_PATH};
use crate::icons::icon;
use crate::views::{lately, Ctx};
use maud::{html, Html};
use paapeos_app::second_factor::{Offer, Standing};
use paapeos_core::contract::SECOND_FACTOR_CLIENT;
use paapeos_core::model::time;

/// Below this many recovery codes the page says how to have more.
const FEW_CODES: usize = 4;
/// The name of the file the recovery codes are kept in.
const CODES_FILE: &str = "paapeos-recovery-codes.txt";

/// What is wrong, as a page says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wrong {
    /// The password.
    Password,
    /// The code of the app.
    Code,
    /// The recovery code.
    Recovery,
    /// The password was typed too long ago.
    Late,
    /// Too many attempts: seconds to wait.
    TooMany(u64),
    /// The server cannot now.
    Unavailable,
}

impl Wrong {
    fn said(self, cx: &Ctx) -> String {
        let key = match self {
            Wrong::Password => "second.wrong_password",
            Wrong::Code => "second.wrong",
            Wrong::Recovery => "second.wrong_recovery",
            Wrong::Late => "second.late",
            Wrong::TooMany(_) => "auth.too_many_attempts",
            Wrong::Unavailable => "second.unavailable",
        };
        match self {
            Wrong::TooMany(wait) => cx.t(key).replace("{wait}", &minutes(wait)),
            _ => cx.t(key).to_string(),
        }
    }

    fn of_the_code(self) -> bool {
        matches!(self, Wrong::Code | Wrong::Recovery)
    }
}

/// Which code a field takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Takes {
    /// The app's: six digits.
    App,
    /// A recovery code: letters.
    Recovery,
    /// Either.
    Either,
}

/// The field a code is typed in. The digits of an app raise the keyboard of
/// numbers; `sends` has the script send the form at the sixth of them.
fn code_field(cx: &Ctx, takes: Takes, wrong: bool, sends: bool) -> Html {
    let digits = takes == Takes::App;
    html! {
        div class="field" {
            input id="code" name="code" type="text" required maxlength="32" autocapitalize="none"
                autocomplete=(if takes == Takes::Recovery { "off" } else { "one-time-code" })
                spellcheck="false" autocorrect="off" enterkeyhint="go"
                inputmode=[digits.then_some("numeric")] data-sends=[(digits && sends).then_some("6")]
                aria-invalid=[wrong.then_some("true")];
            label for="code" { (cx.t(match takes {
                Takes::App => "second.code",
                Takes::Recovery => "second.recovery_code",
                Takes::Either => "second.either_code",
            })) }
        }
    }
}

/// The page after the right password: one field, and the way to the other
/// kind of code.
pub(crate) fn asks(cx: &Ctx, recovery: bool, wrong: Option<Wrong>) -> Html {
    let asked = Asked {
        lead: None,
        action: CODE_PATH,
        csrf: None,
        goes_on: "auth.title",
    };
    asks_for(cx, &asked, recovery, wrong)
}

/// What a code is asked for.
pub(super) struct Asked<'a> {
    /// Who asks for it, when it is not paapeOS itself.
    pub(super) lead: Option<String>,
    /// Where it is sent, which is also where the page is.
    pub(super) action: &'a str,
    /// Of whoever is signed in already.
    pub(super) csrf: Option<&'a str>,
    /// What the button says.
    pub(super) goes_on: &'a str,
}

/// The page of one code.
pub(super) fn asks_for(cx: &Ctx, asked: &Asked<'_>, recovery: bool, wrong: Option<Wrong>) -> Html {
    let form = "by-code";
    let action = asked.action;
    let (takes, other, way) = if recovery {
        (Takes::Recovery, "second.use_app", action.to_string())
    } else {
        let join = if action.contains('?') { '&' } else { '?' };
        let way = format!("{action}{join}with=recovery");
        (Takes::App, "second.use_recovery", way)
    };
    let panel = Panel {
        title: cx.t("second.title"),
        close: None,
        frame: Frame::Base,
        zone: html! {
            @if let Some(wrong) = wrong { (problem(&wrong.said(cx))) }
            @if let Some(lead) = &asked.lead { (sentence(lead)) }
            form id=(form) method="post" action=(action) {
                @if let Some(csrf) = asked.csrf { input type="hidden" name="csrf" value=(csrf); }
                @if recovery { input type="hidden" name="with" value="recovery"; }
                (code_field(cx, takes, wrong.is_some_and(Wrong::of_the_code), true))
            }
        },
        acts: html! {
            button type="submit" form=(form) class="button primary" { (cx.t(asked.goes_on)) }
            (link(&way, cx.t(other), false))
        },
        last: None,
    };
    gate(cx, &Moon::Hour, None, &panel)
}

/// Where turning it on or off stands.
pub(crate) enum Stage<'a> {
    /// It is off, and the password is asked first. The applications of the
    /// user that do not know how to ask for a code are named.
    Password(&'a [String]),
    /// A key waits for its first code.
    Key(&'a Offer),
    /// It is on.
    On(Standing),
}

/// The page where the user `name` turns it on or off.
pub(crate) fn turn(cx: &Ctx, name: &str, csrf: &str, stage: &Stage, wrong: Option<Wrong>) -> Html {
    let form = "second-factor-form";
    let said = html! { @if let Some(wrong) = wrong { (problem(&wrong.said(cx))) } };
    let of_the_code = wrong.is_some_and(Wrong::of_the_code);
    let of_the_password = wrong == Some(Wrong::Password);
    let form_of = |step: &str, fields: Html| {
        html! {
            form id=(form) method="post" action=(SECOND_FACTOR_PATH) {
                input type="hidden" name="csrf" value=(csrf);
                input type="hidden" name="step" value=(step);
                (fields)
            }
        }
    };
    // For the password manager, which knows the password by the name.
    let user =
        html! { input type="text" name="username" value=(name) autocomplete="username" hidden; };
    let password = |last: bool| {
        let label = cx.t("auth.password");
        html! { (user) (secret_field(cx, "password", label, false, of_the_password, last)) }
    };
    let button = |label: &str, class: &str| {
        html! { button type="submit" form=(form) class=(class) { (cx.t(label)) } }
    };
    let back = html! { a href="/" { (cx.t("auth.back")) } };
    let title = cx.t("second.title");
    let panel = match stage {
        Stage::Password(older) => Panel {
            title,
            close: None,
            frame: Frame::Line,
            zone: html! {
                (said)
                @if wrong.is_none() { (sentence(cx.t("second.lead"))) }
                @if older.is_empty() {
                    p class="meta" { (cx.t("second.clients").replace("{version}", SECOND_FACTOR_CLIENT)) }
                } @else {
                    p class="problem needs" {
                        (icon("alert"))
                        span {
                            (cx.t("second.clients").replace("{version}", SECOND_FACTOR_CLIENT)) " "
                            (cx.t("second.old_clients").replace("{devices}", &older.join(", ")))
                        }
                    }
                }
                (form_of("password", password(true)))
            },
            acts: html! {
                (button("device.continue", "button primary"))
                (link("/", cx.t("auth.back"), false))
            },
            last: None,
        },
        Stage::Key(offer) => Panel {
            title,
            close: None,
            frame: Frame::Form,
            zone: html! {
                @if wrong.is_none() { (sentence(cx.t("second.add"))) } @else { (said) }
                // Nobody reads the screen of the telephone they hold: there
                // the same address opens the application.
                a class="button on-phone opens" href=(offer.address) { (cx.t("second.open")) }
                div class="well on-computer" { (qr(cx, offer)) }
                (key(cx, offer))
                (form_of("on", code_field(cx, Takes::App, of_the_code, true)))
            },
            acts: button("second.turn_on", "button primary"),
            last: Some(html! {
                (back)
                details class="on-phone" {
                    summary { (cx.t("second.qr")) }
                    div class="well" { (qr(cx, offer)) }
                }
            }),
        },
        Stage::On(standing) => Panel {
            title,
            close: None,
            frame: Frame::Fields,
            zone: html! {
                (said)
                @if wrong.is_none() { (sentence(&stands(cx, *standing))) }
                (form_of("off", html! {
                    (password(false))
                    (code_field(cx, Takes::Either, of_the_code, false))
                }))
            },
            acts: html! {
                (button("second.turn_off", "button"))
                (link("/", cx.t("auth.back"), false))
            },
            last: None,
        },
    };
    gate(cx, &Moon::Hour, None, &panel)
}

/// The page when nobody can say whether it is on.
pub(crate) fn unavailable(cx: &Ctx) -> Html {
    let said = problem(cx.t("second.unavailable"));
    let acts = link("/", cx.t("auth.back"), true);
    super::notice(cx, cx.t("second.title"), said, acts)
}

/// Since when it is on, and how many recovery codes are left.
fn stands(cx: &Ctx, standing: Standing) -> String {
    let since = lately(cx, &time::rfc3339(standing.since));
    let left = standing.recovery_left;
    let said = cx
        .t("second.on_since")
        .replace("{time}", &since)
        .replace("{left}", &left.to_string());
    match left < FEW_CODES {
        true => format!("{said} {}", cx.t("second.few_codes")),
        false => said,
    }
}

fn qr(cx: &Ctx, offer: &Offer) -> Html {
    html! {
        @if let Some(svg) = crate::qr::svg(&offer.address, cx.t("second.qr")) {
            div class="qr" { (Html::from_already_escaped(svg)) }
        }
    }
}

/// The key as it is typed, and the button that copies it. The groups stand
/// apart without a space, so that what is selected is what is copied.
fn key(cx: &Ctx, offer: &Offer) -> Html {
    let groups: Vec<&str> = offer.key.split(' ').collect();
    html! {
        div class="named-line" {
            p class="label" { (cx.t("second.key")) }
            button type="button" hidden data-send=(groups.concat()) data-how="copy" data-done=(cx.t("copy.done")) data-refused=(cx.t("copy.refused")) {
                (icon("copy")) span { (cx.t("second.copy_key")) }
            }
        }
        div class="line groups" { code { @for group in &groups { span { (group) } wbr; } } }
    }
}

/// The recovery codes, this once. An application saves no file that a page
/// makes: there they are copied.
pub(crate) fn recovery_codes(cx: &Ctx, codes: &[String]) -> Html {
    let text = codes.join("\n");
    let keeps_files = cx.caller.via != Via::Token;
    let panel = Panel {
        title: cx.t("second.codes"),
        close: None,
        frame: Frame::Form,
        zone: html! {
            p { (lines(cx.t("second.codes_lead"))) }
            div class="line recovery" { code { (text) } }
        },
        acts: html! {
            div class="halves" {
                button type="button" class="button" hidden data-send=(text) data-how="copy" data-done=(cx.t("copy.done")) data-refused=(cx.t("copy.refused")) {
                    (icon("copy")) span { (cx.t("shell.copy")) }
                }
                @if keeps_files {
                    button type="button" class="button" hidden data-keep=(text) data-file=(CODES_FILE) {
                        (icon("download")) span { (cx.t("files.download")) }
                    }
                }
            }
            (link("/", cx.t("second.done"), true))
        },
        last: None,
    };
    gate(cx, &Moon::Hour, None, &panel)
}
