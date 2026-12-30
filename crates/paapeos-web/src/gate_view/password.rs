//! The page where a user chooses their password (ADR 89), and the field a
//! password is typed in.

use super::{gate, link, problem, sentence, Frame, Moon, Panel};
use crate::controllers::password::PASSWORD_PATH;
use crate::controllers::second_factor::SECOND_FACTOR_PATH;
use crate::icons::icon;
use crate::views::Ctx;
use maud::{html, Html};
use paapeos_app::passwords::{PasswordError, SHORTEST};

/// What the page asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Choose {
    /// The first password of a user who has none.
    First,
    /// Another one, from whoever signed in a moment ago.
    Another,
    /// Another one, after the one they have.
    Change,
}

/// The field a problem is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    /// The password they have.
    Current,
    /// The new one.
    New,
}

/// A field for a password, with the button that shows what was typed. The
/// button needs the script, which draws it. A new one carries no `minlength`:
/// the page says what is too short in its own words, not the browser in its.
pub(super) fn secret_field(
    cx: &Ctx,
    id: &str,
    label: &str,
    new: bool,
    wrong: bool,
    last: bool,
) -> Html {
    let fills = if new {
        "new-password"
    } else {
        "current-password"
    };
    html! {
        div class="field secret" {
            input id=(id) name=(id) type="password" required autocomplete=(fills)
                enterkeyhint=(if last { "go" } else { "next" })
                aria-invalid=[wrong.then_some("true")];
            label for=(id) { (label) }
            button type="button" class="show" hidden data-show=(id) aria-pressed="false"
                aria-label=(cx.t("auth.password_show")) data-hides=(cx.t("auth.password_hide")) { (icon("eye")) }
        }
    }
}

/// How long to wait, in whole minutes.
pub(super) fn minutes(seconds: u64) -> String {
    format!("{} min", seconds.div_ceil(60).max(1))
}

pub(super) fn said(cx: &Ctx, field: Field, error: &PasswordError) -> String {
    match (field, error) {
        (_, PasswordError::TooMany { wait }) => cx
            .t("auth.too_many_attempts")
            .replace("{wait}", &minutes(*wait)),
        (_, PasswordError::Unavailable(_)) => cx.t("password.unavailable").to_string(),
        (Field::Current, _) => cx.t("password.wrong").to_string(),
        (Field::New, PasswordError::Common) => cx.t("password.common").to_string(),
        (Field::New, PasswordError::Long) => cx.t("password.long").to_string(),
        (Field::New, _) => cx
            .t("password.short")
            .replace("{count}", &SHORTEST.to_string()),
    }
}

/// Whose password the page takes.
pub(crate) struct Whose<'a> {
    /// The name everything records, for the password manager.
    pub(crate) name: &'a str,
    /// The name people read: the one they are told to type.
    pub(crate) shown: &'a str,
}

/// The page. `next` is where somebody who is coming in goes on to: then it
/// may be left for later.
pub(crate) fn choose(
    cx: &Ctx,
    whose: &Whose,
    csrf: &str,
    how: Choose,
    next: Option<&str>,
    wrong: Option<&(Field, PasswordError)>,
) -> Html {
    let form = "password-form";
    let about = |field: Field| wrong.is_some_and(|(of, _)| *of == field);
    let title = match how {
        Choose::First => "password.create",
        Choose::Another | Choose::Change => "password.change",
    };
    // Read before anything is typed: the rule is in the field's own label.
    let new = cx
        .t("password.new_rule")
        .replace("{count}", &SHORTEST.to_string());
    let panel = Panel {
        title: cx.t(title),
        close: None,
        frame: Frame::Fields,
        zone: html! {
            @match wrong {
                Some((field, error)) => { (problem(&said(cx, *field, error))) },
                // Two fields fill the zone: the title says what they are for.
                None if how == Choose::Change => {},
                None => { (sentence(&cx.t("password.lead").replace("{name}", whose.shown))) },
            }
            form id=(form) method="post" action=(PASSWORD_PATH) {
                input type="hidden" name="csrf" value=(csrf);
                @if let Some(next) = next { input type="hidden" name="next" value=(next); }
                // For the password manager, which keeps the two together.
                input type="text" name="username" value=(whose.name) autocomplete="username" hidden;
                @if how == Choose::Change {
                    (secret_field(cx, "current", cx.t("password.current"), false, about(Field::Current), false))
                }
                (secret_field(cx, "password", &new, true, about(Field::New), true))
            }
        },
        acts: html! {
            button type="submit" form=(form) class="button primary" { (cx.t("shell.save")) }
            (link(next.unwrap_or("/"), cx.t(if next.is_some() { "password.later" } else { "auth.back" }), false))
        },
        // Only at the page of somebody who is in: whoever is coming in goes on.
        last: (how != Choose::First && next.is_none())
            .then(|| html! { a href=(SECOND_FACTOR_PATH) { (cx.t("second.title")) } }),
    };
    gate(cx, &Moon::Hour, None, &panel)
}
