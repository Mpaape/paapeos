//! The pages of a browser the server knows, or that an invitation brought:
//! signed out and kept (ADR 86).

use crate::auth::{Auth, Locked};
use crate::views::{bare, Ctx};
use maud::{html, Html};
use paapeos_app::people::Directory;

/// `text` with its first letter in capitals: a role on its own line.
fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

/// The page of a browser whose holder signed out: who, on which device and
/// as what, and one button that opens the session again.
pub(crate) fn signed_out(cx: &Ctx, auth: &Auth, known: &Locked, next: &str) -> Html {
    let title = cx.t("out.title");
    let name = auth.shown_name(&known.name);
    let role = capital(cx.t(&format!("role.{}", known.role.slug())));
    let body = html! {
        h1 { (title) }
        p { strong { (name) } " " (known.device) " · " (role) }
        form method="post" action="/login/known" {
            input type="hidden" name="csrf" value=(known.csrf);
            input type="hidden" name="next" value=(next);
            button type="submit" class="button primary wide" { (cx.t("auth.sign_in")) }
            button type="submit" name="forget" value="on" class="link" { (cx.t("out.forget")) }
        }
        a class="button wide" href=(format!("/login?as=other&next={}", crate::percent_encode(next))) { (cx.t("out.other")) }
    };
    bare(cx, title, body)
}
