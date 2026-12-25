//! The pages of a browser the server knows, or that an invitation brought.

use super::{
    ago, applications, capital, gate, link, name_field, onward, proof_first, role_name, sentence,
    shown_of, with_token, Access, For, Frame, Moon, Panel, Request,
};
use crate::auth::{Auth, Locked, Ways, DEVICE_LOGIN_PATH};
use crate::controllers::device::{home::NAME_PATH, ENROL_APP_PATH, ENROL_PATH};
use crate::icons::icon;
use crate::views::Ctx;
use maud::{html, Html};
use paapeos_app::device_login::Waiting;
use paapeos_app::device_notices::client_of;
use paapeos_app::people::Directory;
use paapeos_core::model::{time, Principal, Role};
use paapeos_core::session::{SessionKind, PHONE_CLIENT};
use serde_json::{json, Value};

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
        close: None,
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

// ------------------------------------------- the words of a request, for the
// shell's sheet as for the page

/// A request in the words its approver reads.
pub(crate) struct Words {
    /// What asks and from where; since when, once a minute has gone by.
    pub(crate) meta: String,
    /// Whom it would be approved for.
    pub(crate) whom: String,
    /// As what.
    pub(crate) role: String,
    /// How it is answered.
    pub(crate) how: String,
    /// Whether what asks is a telephone, for its icon.
    pub(crate) phone: bool,
}

pub(crate) fn words(cx: &Ctx, request: &Request) -> Words {
    let waiting = request.waiting;
    let access = request.access;
    let mut meta = vec![device_kind(cx, &waiting.device)];
    if let Some(from) = origin(cx, &waiting.from) {
        meta.push(from.to_string());
    }
    let place = if waiting.inside {
        "approve.local"
    } else {
        "approve.outside"
    };
    meta.push(cx.t(place).to_string());
    if time::now_unix().saturating_sub(waiting.requested_at) >= 60 {
        meta.push(ago(cx, waiting.requested_at));
    }
    let shown = shown_of(request, &access.whom);
    Words {
        meta: meta.join(" · "),
        whom: match &access.whom {
            For::Me => cx.t("approve.you").replace("{name}", &shown),
            For::New => cx.t("approve.new_user").replace("{name}", &shown),
            For::Person(_) => shown,
        },
        role: access_line(cx, access),
        how: cx
            .t(match (request.choose, waiting.inside) {
                _ if proof_first(cx, request).is_some() => "approve.needs_proof",
                (true, _) => "approve.choose",
                (false, true) => "approve.type",
                (false, false) => "approve.type_outside",
            })
            .to_string(),
        phone: ["Android", "iPhone", "iPad"]
            .iter()
            .any(|name| waiting.device.contains(name)),
    }
}

/// What asks, by its kind: a telephone or a computer, of which system. A
/// name that says neither stays as it is.
pub(crate) fn device_kind(cx: &Ctx, device: &str) -> String {
    let system = device.rsplit(" \u{b7} ").next().unwrap_or_default();
    let key = match system {
        "" => return cx.t("approve.unknown").to_string(),
        PHONE_CLIENT => return cx.t("client.app").to_string(),
        "iPhone" | "iPad" => return system.to_string(),
        "Android" => "approve.phone",
        "Windows" | "macOS" | "Linux" | "ChromeOS" => "approve.computer",
        _ => return device.to_string(),
    };
    cx.t(key).replace("{system}", system)
}

/// Where a request came from: the client alone. Through which proxy it came
/// is in the audit log.
pub(crate) fn origin<'a>(cx: &'a Ctx, from: &'a str) -> Option<&'a str> {
    match client_of(from) {
        Some("") => None,
        Some(client) => Some(client),
        None => Some(cx.t("approve.no_origin")),
    }
}

/// What the access gives, and that it is for today when it is.
pub(crate) fn access_line(cx: &Ctx, access: &Access) -> String {
    let gives = cx.t(match access.role {
        Role::Operator => "approve.role.operator",
        Role::Viewer => "approve.role.viewer",
        _ => "approve.role.member",
    });
    if access.today {
        format!(
            "{gives} \u{b7} {}",
            cx.t("approve.term.today").to_lowercase()
        )
    } else {
        gives.to_string()
    }
}

/// The word for a role, at the start of a line or alone.
pub(crate) fn role_word(cx: &Ctx, role: Role) -> String {
    capital(role_name(cx, role))
}

/// How long an invitation for `role` lasts, and how often it is good.
pub(crate) fn terms(cx: &Ctx, role: Role) -> String {
    let key = if role == Role::Member {
        "invite.terms.day"
    } else {
        "invite.terms.short"
    };
    cx.t(key).replace("{role}", &role_word(cx, role))
}

/// Whom `approver` may approve `waiting` for, to choose from.
pub(crate) fn users(
    cx: &Ctx,
    approver: &Principal,
    waiting: &Waiting,
    people: &[(String, String)],
) -> Vec<Value> {
    let shown = |name: &str| {
        people
            .iter()
            .find(|(known, _)| known == name)
            .map_or_else(|| name.to_string(), |(_, shown)| shown.clone())
    };
    let one = |whom: For, label: String| json!({ "user": whom.slug(), "label": label });
    let operator = approver.role.may_act();
    let mut users = Vec::new();
    if operator && !waiting.name.is_empty() && waiting.kind == SessionKind::Browser {
        let label = cx.t("approve.new").replace("{name}", &waiting.name);
        users.push(one(For::New, label));
    }
    let me = cx
        .t("approve.you")
        .replace("{name}", &shown(&approver.name));
    users.push(one(For::Me, me));
    if operator {
        users.extend(
            people
                .iter()
                .filter(|(name, _)| *name != approver.name)
                .map(|(name, shown)| one(For::Person(name.clone()), shown.clone())),
        );
    }
    users
}

/// The roles up to `most` a person may be given; `full` is what the highest
/// says of itself. On the first day of a device only the lowest is.
pub(crate) fn roles(cx: &Ctx, most: Role, first_day: bool, full: &str) -> Vec<Value> {
    [
        (Role::Member, "approve.member"),
        (Role::Viewer, "approve.viewer"),
        (Role::Operator, full),
    ]
    .into_iter()
    .filter(|(role, _)| *role <= most)
    .map(|(role, does)| {
        json!({
            "role": role.slug(),
            "name": role_word(cx, role),
            "does": cx.t(does),
            "off": first_day && role.may_read(),
        })
    })
    .collect()
}

// ---------------------------------------------------------- an invitation

/// The Android application's package: the only one the page of an invitation
/// hands it to.
const ANDROID_PACKAGE: &str = "org.paapeos.android";

/// What the page an invitation's link opens shows.
pub(crate) enum EnrolView {
    /// The button that redeems the invitation in the link's fragment.
    Offer,
    /// The invitation is unknown, spent or expired.
    Gone,
    /// This browser is signed in already.
    SignedIn,
    /// No application for this ticket: it is not live, or none is kept.
    NoApplication,
    /// Too many tries at the application from this address.
    Busy,
    /// Invitations cannot be read now.
    Unavailable,
}

/// The button that signs this browser in, which spends the invitation.
fn enter(cx: &Ctx) -> Html {
    html! {
        form method="post" action=(ENROL_PATH) autocomplete="off" data-enrol="" {
            input type="hidden" name="ticket" value="";
            button type="submit" class="button primary" disabled { (cx.t("auth.title")) }
        }
    }
}

/// The page of an invitation (ADR 40, 86). It is the same for every
/// invitation: the ticket is in the link's fragment, which the server never
/// sees, and this page says neither whom it is for nor who invited.
/// `pwa.js` copies the ticket into the forms, takes it off the address, asks
/// for the name with it and enables the buttons; without the script, or
/// without a ticket, they stay off and a line says why.
pub(crate) fn enrol(cx: &Ctx, view: &EnrolView, own_authority: bool, ways: Ways) -> Html {
    let state = if matches!(view, EnrolView::Gone) {
        "gone"
    } else {
        "held"
    };
    let other_device = html! {
        a href="/login?with=device" { (cx.t("auth.with_device")) }
    };
    // An address only Android understands; the script writes it.
    let in_application = html! {
        a data-enrol-app=(ANDROID_PACKAGE) hidden { (cx.t("invite.in_app")) }
    };
    let trust = html! {
        @if own_authority { a href="/trust" { (cx.t("auth.certificate")) } }
    };
    let missing = html! { p data-enrol-missing="" { (cx.t("invite.missing")) } };
    let wrong = |key: &str| {
        html! { p class="problem" role="alert" { (icon("alert")) span { (cx.t(key)) } } }
    };
    let mut panel = match view {
        EnrolView::Offer => Panel {
            title: cx.t("invite.title"),
            close: None,
            frame: Frame::Base,
            zone: html! {
                (missing)
                // One sentence, one line; the way to trust the server takes
                // the second line where devices warn of its certificate.
                p class="lines" data-enrol-live="" hidden {
                    @if own_authority {
                        span { (cx.t("invite.once")) }
                        (trust)
                    } @else {
                        @for sentence in cx.t("invite.once").split_inclusive(". ") { span { (sentence.trim_end()) } }
                    }
                }
            },
            acts: html! {
                (enter(cx))
                form method="post" action=(ENROL_APP_PATH) autocomplete="off" data-enrol-get="" hidden {
                    input type="hidden" name="ticket" value="";
                    input type="hidden" name="platform" value="android-arm64";
                    button type="submit" class="button" disabled { (icon("download")) span { (cx.t("auth.get_app")) } }
                }
                a class="button" href="/get" data-enrol-apps="" { (icon("download")) span { (cx.t("auth.get_app")) } }
            },
            last: Some(html! { (other_device) (in_application) }),
        },
        EnrolView::Gone => Panel {
            title: cx.t("invite.expired.title"),
            close: None,
            frame: Frame::Base,
            zone: html! {
                form id="ask" method="post" action=(DEVICE_LOGIN_PATH) {
                    input type="hidden" name="next" value="/";
                    (name_field(cx, "", false))
                }
            },
            acts: html! {
                button type="submit" form="ask" class="button primary" { (cx.t("auth.with_device")) }
                p class="note" role="status" { (cx.t("invite.expired")) }
            },
            last: Some(html! { (applications(cx)) (with_token(cx, ways, "/")) }),
        },
        EnrolView::SignedIn => Panel {
            title: cx.t("invite.title"),
            close: None,
            frame: Frame::Base,
            zone: sentence(cx.t("invite.signed_in")),
            acts: html! {
                (link("/", cx.t("device.continue"), true))
                a class="button" data-enrol-app=(ANDROID_PACKAGE) hidden { (cx.t("invite.in_app")) }
            },
            last: Some(applications(cx)),
        },
        EnrolView::NoApplication | EnrolView::Busy | EnrolView::Unavailable => Panel {
            title: cx.t("invite.title"),
            close: None,
            frame: Frame::Base,
            zone: wrong(match view {
                EnrolView::NoApplication => "invite.no_app",
                EnrolView::Busy => "invite.busy",
                _ => "end.unavailable",
            }),
            acts: html! {
                (enter(cx))
                @if matches!(view, EnrolView::NoApplication) {
                    a class="button" href=(concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest")) target="_blank" rel="noopener noreferrer" {
                        (cx.t("invite.releases"))
                    }
                }
            },
            last: Some(html! { (other_device) (in_application) }),
        },
    };
    panel.zone = html! {
        (panel.zone)
        // What the script reads; nothing of the invitation.
        template data-enrolment=(state) data-enrolment-path=(ENROL_PATH) data-enrolment-name=(NAME_PATH)
            data-enrolment-title=(cx.t("invite.for")) {}
    };
    gate(cx, &Moon::Hour, None, &panel)
}
