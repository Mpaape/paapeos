//! The pages of a connection that is not ready yet, and of the applications
//! a device takes before anybody signed in (ADR 86). They hold nothing of a
//! user and work without a script.

use crate::views::{bare, Ctx};
use maud::{html, Html};

/// The guide that sets up https.
const HTTPS_GUIDE: &str = concat!(
    env!("CARGO_PKG_REPOSITORY"),
    "/blob/main/docs/how-to/trust-the-house.md"
);

/// A server with no https, reached in clear where a cookie would be lost.
/// `name` is the name it was asked for by, `authority` whether it signs its
/// own certificates.
pub(crate) fn no_https(cx: &Ctx, name: &str, authority: bool) -> Html {
    let title = cx.t("connect.no_https.title");
    let lines = format!("[server]\npublic_url = \"https://{name}\"");
    bare(
        cx,
        title,
        html! {
            h1 { (title) }
            p class="lead" { (cx.t("connect.no_https")) }
            p { (cx.t("connect.no_https.where")) }
            pre { code { (lines) } }
            a class="button primary" href="/login" { (cx.t("connect.retry")) }
            a class="button" href=(HTTPS_GUIDE) rel="noopener noreferrer" { (cx.t("connect.no_https.guide")) }
            @if authority { a href="/trust" { (cx.t("programs.certificate")) } }
        },
    )
}

/// The browser did not keep the cookie it was given by `host`.
pub(crate) fn cookies_blocked(cx: &Ctx, host: &str) -> Html {
    let title = cx.t("connect.cookies.title");
    bare(
        cx,
        title,
        html! {
            h1 { (title) }
            p class="lead" {
                (cx.t("connect.cookies")) " "
                (cx.t("connect.cookies.allow").replace("{host}", host))
            }
            a class="button primary" href="/login" { (cx.t("connect.retry")) }
            a class="button" href="/" { (cx.t("connect.back")) }
        },
    )
}
