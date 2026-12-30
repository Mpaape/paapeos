//! The pages of the second factor (ADR 90): the code asked after the
//! password, and the page where a user turns it off. The path that turns it
//! on is in [`turning`], and what whoever may not yet is told in [`not_yet`].

pub(crate) mod not_yet;
pub(crate) mod turning;

use super::password::{minutes, secret_field};
use super::{gate, link, problem, sentence, Frame, Moon, Panel};
use crate::controllers::second_factor::{CODE_PATH, SECOND_FACTOR_PATH};
use crate::icons::icon;
use crate::views::{lately, Ctx};
use maud::{html, Html};
use paapeos_app::second_factor::{Offer, Standing};
use paapeos_core::model::time;

/// Below this many recovery codes the page says how to have more.
const FEW_CODES: usize = 4;
/// The form of a step of turning it on or off.
const FORM: &str = "second-factor-form";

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

/// The page where the user of `path` turns off the one that stands so.
pub(crate) fn is_on(
    cx: &Ctx,
    path: &turning::Path,
    standing: Standing,
    wrong: Option<Wrong>,
) -> Html {
    let of_the_code = wrong.is_some_and(Wrong::of_the_code);
    let label = cx.t("auth.password");
    let of_the_password = wrong == Some(Wrong::Password);
    let fields = html! {
        // For the password manager, which knows the password by the name.
        input type="text" name="username" value=(path.name) autocomplete="username" hidden;
        (secret_field(cx, "password", label, false, of_the_password, false))
        (code_field(cx, Takes::Either, of_the_code, false))
    };
    let panel = Panel {
        title: cx.t("second.title"),
        close: None,
        frame: Frame::Fields,
        zone: html! {
            @match wrong {
                Some(wrong) => { (problem(&wrong.said(cx))) },
                None => { (sentence(&stands(cx, standing))) },
            }
            (path.form(Some("off"), None, &fields))
        },
        acts: html! {
            button type="submit" form=(FORM) class="button" { (cx.t("second.turn_off")) }
            (link(path.next, cx.t("auth.back"), false))
        },
        last: None,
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
