//! The pages between an application that signs people in with paapeOS and its
//! person (ADR 85).

use super::second_factor::{asks_for, Asked, Wrong};
use super::{link, notice, sentence};
use crate::views::Ctx;
use maud::{html, Html};

/// The page where a code is typed for the application `app`; the form goes to
/// `action`.
pub(crate) fn asks(
    cx: &Ctx,
    app: &str,
    action: &str,
    recovery: bool,
    wrong: Option<Wrong>,
) -> Html {
    let asked = Asked {
        lead: Some(cx.t("openid.code_why").replace("{app}", app)),
        action,
        csrf: cx.caller.csrf.as_deref(),
        goes_on: "auth.sso_continue",
    };
    asks_for(cx, &asked, recovery, wrong)
}

/// Nobody knows whose request it is; with `app`, it is known, and where it
/// asks to go is not.
pub(crate) fn unknown(cx: &Ctx, app: Option<&str>) -> Html {
    let why = match app {
        Some(app) => cx.t("openid.address_why").replace("{app}", app),
        None => cx.t("openid.unknown_why").to_string(),
    };
    let acts = link("/", cx.t("forward.open_paapeos"), true);
    notice(cx, cx.t("forward.unknown"), sentence(&why), acts)
}

/// An application sent its person here to sign out: they say whether they do.
/// The form goes to `action`, and `stay` is where they go if they do not.
pub(crate) fn sign_out(cx: &Ctx, action: &str, stay: &str) -> Html {
    let form = "sign-out";
    let zone = html! {
        (sentence(cx.t("openid.sign_out_why")))
        form id=(form) method="post" action=(action) {
            input type="hidden" name="csrf" value=(cx.caller.csrf.as_deref().unwrap_or_default());
        }
    };
    let acts = html! {
        button type="submit" form=(form) class="button primary" { (cx.t("auth.sign_out")) }
        a class="button" href=(stay) rel="noreferrer" { (cx.t("openid.stay")) }
    };
    notice(cx, cx.t("openid.sign_out"), zone, acts)
}

/// On the way out: the page moves on to `url` by itself.
pub(crate) fn signing_out(cx: &Ctx, url: &str) -> Html {
    let acts = html! {
        a class="button" href=(url) rel="noreferrer" { (cx.t("auth.sso_continue")) }
    };
    notice(cx, cx.t("openid.signing_out"), html! {}, acts)
}
