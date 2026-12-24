//! The pages of a browser the server knows, or that an invitation brought.

use super::{capital, gate, onward, role_name, Frame, Moon, Panel};
use crate::auth::{Auth, Locked};
use crate::views::Ctx;
use maud::{html, Html};
use paapeos_app::people::Directory;

/// The page of a browser whose holder signed out (ADR 86): who, on which
/// device and as what, and one button that opens the session again.
pub(crate) fn signed_out(cx: &Ctx, auth: &Auth, known: &Locked, next: &str) -> Html {
    let name = auth.shown_name(&known.name);
    let letter: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
    let device = if known.device.is_empty() {
        cx.t("sessions.unknown_device")
    } else {
        known.device.as_str()
    };
    let form = "known";
    let panel = Panel {
        title: cx.t("out.title"),
        frame: Frame::Base,
        zone: html! {
            form id=(form) method="post" action="/login/known" {
                input type="hidden" name="csrf" value=(known.csrf);
                input type="hidden" name="next" value=(next);
            }
            div class="row" {
                i class="who" aria-hidden="true" { (letter) }
                span { (name) small { (device) " · " (capital(role_name(cx, known.role))) } }
            }
        },
        acts: html! {
            button type="submit" form=(form) class="button primary" { (cx.t("auth.title")) }
            a class="button" href=(onward("/login?as=other", next)) { (cx.t("out.other")) }
        },
        last: Some(html! {
            button type="submit" form=(form) name="forget" value="on" { (cx.t("out.forget")) }
        }),
    };
    gate(cx, &Moon::Hour, None, &panel)
}
