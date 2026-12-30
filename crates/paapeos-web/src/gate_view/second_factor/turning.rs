//! The path that turns the second factor on (ADR 90): the offer right after
//! signing in, the password where it is asked, the key and its first code,
//! and the recovery codes. It ends where the person was going.

use super::super::password::{said as said_of_password, secret_field, Field};
use super::super::{gate_at, link, problem, sentence, Frame, Marks, Moon, Panel};
use super::{key, qr, Wrong, FORM};
use crate::auth::Via;
use crate::controllers::second_factor::{way, SECOND_FACTOR_PATH};
use crate::icons::icon;
use crate::views::Ctx;
use maud::{html, Html};
use paapeos_app::passwords::{PasswordError, SHORTEST};
use paapeos_app::second_factor::Offer;
use paapeos_core::contract::SECOND_FACTOR_CLIENT;

/// The name of the file the recovery codes are kept in.
const CODES_FILE: &str = "paapeos-recovery-codes.txt";
/// The steps that the marks count: the app and its code, and the recovery
/// codes.
const STEPS: usize = 2;
/// Said to an application whose person comes back from here, which then says
/// that it is on ([`crate::controllers::openid`]).
pub(crate) const TURNED_ON: &str = "turned_on";

/// What every page of the path knows.
pub(crate) struct Path<'a> {
    /// The user, by the name everything records.
    pub(crate) name: &'a str,
    pub(crate) csrf: &'a str,
    /// Where it ends: a page of this server.
    pub(crate) next: &'a str,
    /// The application that waits there, by its name.
    pub(crate) app: Option<&'a str>,
}

impl Path<'_> {
    /// Where "not now" leads: a request of an application would only ask
    /// again.
    fn away(&self) -> &str {
        match self.app {
            Some(_) => "/",
            None => self.next,
        }
    }

    /// The form of a step, with its `fields`.
    pub(super) fn form(&self, step: Option<&str>, class: Option<&str>, fields: &Html) -> Html {
        html! {
            form id=(FORM) class=[class] method="post" action=(SECOND_FACTOR_PATH) data-stays=[(step == Some("on")).then_some("")] {
                input type="hidden" name="csrf" value=(self.csrf);
                @if self.next != "/" { input type="hidden" name="next" value=(self.next); }
                @if let Some(step) = step { input type="hidden" name="step" value=(step); }
                (fields)
            }
        }
    }
}

/// Where the authenticator app is, as far as this device knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum App {
    /// Here, or on the telephone beside the computer.
    Here,
    /// Nothing on this telephone took the key.
    Nowhere,
    /// On another device, which reads the QR code.
    Elsewhere,
}

impl App {
    /// The same as the address of the page says it.
    pub(crate) fn of(said: &str) -> App {
        match said {
            "none" => App::Nowhere,
            "elsewhere" => App::Elsewhere,
            _ => App::Here,
        }
    }

    pub(crate) fn slug(self) -> Option<&'static str> {
        match self {
            App::Here => None,
            App::Nowhere => Some("none"),
            App::Elsewhere => Some("elsewhere"),
        }
    }
}

fn marks(at: usize) -> Option<Marks> {
    Some(Marks { of: STEPS, at })
}

/// The applications of the user that do not know how to ask for a code, when
/// there are any: they are updated first.
fn too_old(cx: &Ctx, older: &[String]) -> Html {
    let version = cx.t("second.clients");
    html! {
        @if !older.is_empty() {
            p class="problem needs" {
                (icon("alert"))
                span {
                    (version.replace("{version}", SECOND_FACTOR_CLIENT)) " "
                    (cx.t("second.old_clients").replace("{devices}", &older.join(", ")))
                }
            }
        }
    }
}

/// The question: whether they turn it on now. Asked once after signing in,
/// and whenever an application asks for a code and they have none.
pub(crate) fn offer(cx: &Ctx, path: &Path, older: &[String]) -> Html {
    let lead = match path.app {
        Some(app) => cx.t("second.offer.app").replace("{app}", app),
        None => cx.t("second.offer.lead").to_string(),
    };
    let choice = |step: &str, key: &str, class: &str| {
        html! { button type="submit" form=(FORM) name="step" value=(step) class=(class) { (cx.t(key)) } }
    };
    let panel = Panel {
        title: cx.t("second.title"),
        close: None,
        frame: Frame::Form,
        zone: html! {
            @if let Some(app) = path.app {
                div class="row" {
                    i class="who" { (app.chars().next().unwrap_or_default().to_uppercase()) }
                    span { (app) small { (cx.t("second.offer.asks")) } }
                }
            }
            div class="pair" aria-hidden="true" {
                div { (icon("key")) (cx.t("auth.password")) }
                i { "+" }
                div { b { "482 913" } (cx.t("second.offer.code")) }
            }
            p { (lead) }
            (too_old(cx, older))
            (path.form(None, None, &html! {}))
        },
        acts: html! {
            (choice("begin", "second.offer.now", "button primary"))
            @match path.app {
                Some(_) => { (link(path.away(), cx.t("password.later"), false)) },
                None => { (choice("later", "second.offer.later", "button")) },
            }
        },
        last: path
            .app
            .is_none()
            .then(|| html! { span { (cx.t("second.offer.where")) } }),
    };
    gate_at(cx, &Moon::Hour, None, None, &panel)
}

/// The password, where it was not typed a moment ago in this very session.
pub(crate) fn password(cx: &Ctx, path: &Path, older: &[String], wrong: Option<Wrong>) -> Html {
    let field = html! {
        // For the password manager, which knows the password by the name.
        input type="text" name="username" value=(path.name) autocomplete="username" hidden;
        (secret_field(cx, "password", cx.t("auth.password"), false, wrong == Some(Wrong::Password), true))
    };
    let panel = Panel {
        title: cx.t("second.title"),
        close: None,
        frame: Frame::Line,
        zone: html! {
            @match wrong {
                Some(wrong) => { (problem(&wrong.said(cx))) },
                None => { (sentence(cx.t("second.password.lead"))) },
            }
            (too_old(cx, older))
            (path.form(Some("password"), None, &field))
        },
        acts: html! {
            button type="submit" form=(FORM) class="button primary" { (cx.t("device.continue")) }
            (link(path.next, cx.t("auth.back"), false))
        },
        last: None,
    };
    gate_at(cx, &Moon::Hour, None, marks(0), &panel)
}

/// The first password of a user who has none: a second factor goes with one.
pub(crate) fn create(cx: &Ctx, path: &Path, shown: &str, wrong: Option<&PasswordError>) -> Html {
    let lead = cx.t("second.nopassword.lead").replace("{name}", shown);
    let label = cx.t("password.new_rule");
    let label = label.replace("{count}", &SHORTEST.to_string());
    let field = html! {
        input type="text" name="username" value=(path.name) autocomplete="username" hidden;
        (secret_field(cx, "password", &label, true, wrong.is_some(), true))
    };
    // An application is not where a password is chosen (ADR 89).
    let here = cx.caller.via != Via::Token;
    let panel = Panel {
        title: cx.t("password.create"),
        close: None,
        frame: Frame::Form,
        zone: html! {
            @if let Some(error) = wrong { (problem(&said_of_password(cx, Field::New, error))) }
            @else { p { (lead) } }
            @if here { (path.form(Some("create"), None, &field)) }
            @else { p { (cx.t("second.nopassword.browser")) } }
        },
        acts: html! {
            @if here {
                button type="submit" form=(FORM) class="button primary" { (cx.t("device.continue")) }
                (link(path.away(), cx.t("password.later"), false))
            } @else {
                (link(path.away(), cx.t("auth.back"), false))
            }
        },
        last: None,
    };
    let marks = here.then_some(Marks {
        of: STEPS + 1,
        at: 0,
    });
    gate_at(cx, &Moon::Hour, None, marks, &panel)
}

/// Six places over one field, which the script fills in as the digits are
/// typed or pasted; without it the field is a field like any other.
fn digits(wrong: bool) -> Html {
    html! {
        div class=(if wrong { "field digits bad" } else { "field digits" }) data-digits="" {
            input id="code" name="code" type="text" required maxlength="32" autocapitalize="none"
                autocomplete="one-time-code" spellcheck="false" autocorrect="off" enterkeyhint="go"
                inputmode="numeric" data-sends="6" aria-invalid=[wrong.then_some("true")];
            @for at in 0..6 {
                @if at == 3 { u aria-hidden="true" {} }
                i aria-hidden="true" {}
            }
        }
    }
}

/// The key, and the first code made from it. `store` opens the store of the
/// telephone that reads the page.
pub(crate) fn authenticator(
    cx: &Ctx,
    path: &Path,
    offer: &Offer,
    app: App,
    store: Option<&str>,
    wrong: Option<Wrong>,
) -> Html {
    let of_the_code = wrong.is_some_and(Wrong::of_the_code);
    // On a telephone where no app is, there is no code to type yet.
    let typed = (app == App::Nowhere).then_some("on-computer");
    let fields = html! {
        div class="named-line" {
            label class="label" for="code" { (cx.t("second.digits")) }
            button type="button" class="on-phone" hidden data-paste="code" { span { (cx.t("second.paste")) } }
        }
        (digits(of_the_code))
        button type="submit" class="button primary on-computer" { (cx.t("second.turn_on")) }
    };
    let at = |app: App| way(path.next, app.slug());
    let panel = Panel {
        title: cx.t("second.app.title"),
        close: None,
        frame: Frame::Wide,
        zone: html! {
            // Shown once: a browser that kept this page does not show it again
            // (`gate.js`).
            div class="beside" data-once="" {
                div class="on-computer" { (qr(cx, offer)) }
                div {
                    div data-said="" {
                        @match (wrong, app) {
                            (Some(wrong), _) => { (problem(&wrong.said(cx))) },
                            (None, App::Nowhere) => {},
                            (None, App::Elsewhere) => { p class="on-phone" { (cx.t("second.add")) } },
                            (None, App::Here) => { p class="on-phone" { (cx.t("second.app.lead")) } },
                        }
                        @if wrong.is_none() { p class="on-computer" { (cx.t("second.pc.lead")) } }
                    }
                    // Nobody reads the screen of the telephone they hold: there
                    // the same address opens the application.
                    @match app {
                        App::Here => {
                            a class="button primary on-phone opens" href=(offer.address) data-opens=(at(App::Nowhere)) data-field="code" {
                                // In one piece: where the words take two lines,
                                // the sign stays beside the first of them.
                                span { (icon("outside")) (cx.t("second.open")) }
                            }
                        },
                        App::Nowhere => { (none_here(cx)) },
                        App::Elsewhere => {
                            div class="on-phone" {
                                div class="well" { (qr(cx, offer)) }
                                (key(cx, offer))
                            }
                        },
                    }
                    (path.form(Some("on"), typed, &fields))
                    details class="on-computer" {
                        summary { (cx.t("second.pc.by_hand")) }
                        (key(cx, offer))
                    }
                    details class="on-computer" open[app == App::Nowhere] {
                        summary { (cx.t("second.pc.no_app")) }
                        p { (cx.t("second.none.kind")) }
                    }
                }
            }
        },
        acts: html! {
            @if app == App::Nowhere {
                @if let Some(store) = store {
                    a class="button primary on-phone" href=(store) rel="noreferrer" data-seen=(at(App::Here)) {
                        (icon("outside")) span { (cx.t("second.none.store")) }
                    }
                }
                a class="button on-phone" href=(at(App::Here)) { (cx.t("second.none.installed")) }
            }
        },
        last: Some(html! {
            @match app {
                App::Here => {
                    a class="on-phone" href=(at(App::Nowhere)) { (cx.t("second.app.none")) }
                    a class="on-phone" href=(at(App::Elsewhere)) { (cx.t("second.qr")) }
                },
                App::Nowhere => { a class="on-phone" href=(at(App::Elsewhere)) { (cx.t("second.app.elsewhere")) } },
                App::Elsewhere => { a class="on-phone" href=(at(App::Here)) { (cx.t("auth.back")) } },
            }
            a class="on-computer" href=(path.next) { (cx.t("auth.back")) }
        }),
    };
    gate_at(cx, &Moon::Hour, None, marks(0), &panel)
}

/// Which kind of app is needed, drawn, and in words that name none.
fn none_here(cx: &Ctx) -> Html {
    html! {
        div class="on-phone" {
            p { b { (cx.t("second.none.lead")) } }
            div class="sample" aria-hidden="true" {
                i class="ring" {}
                span { b { "482 913" } small { (cx.t("second.none.sample")) } }
            }
            p { (cx.t("second.none.kind")) }
        }
    }
}

/// The recovery codes, this once, and the way on. On a telephone they go to
/// the place its person chooses; on a computer to a file, and an application,
/// which saves no file that a page makes, copies them.
pub(crate) fn recovery_codes(cx: &Ctx, path: &Path, codes: &[String]) -> Html {
    let text = codes.join("\n");
    let kept = cx.t("second.codes.kept");
    let (copied, refused) = (cx.t("copy.done"), cx.t("copy.refused"));
    let label = |sign: &str, key: &str| {
        html! {
            i class="before" { (icon(sign)) } i class="after" { (icon("done")) }
            span { (cx.t(key)) }
        }
    };
    let on = match (path.app, path.next.contains('?')) {
        (None, _) => path.next.to_string(),
        (Some(_), true) => format!("{}&{TURNED_ON}=1", path.next),
        (Some(_), false) => format!("{}?{TURNED_ON}=1", path.next),
    };
    let done = match path.app {
        Some(app) => cx.t("second.done.to_app").replace("{app}", app),
        None => cx.t("second.done").to_string(),
    };
    let panel = Panel {
        title: cx.t("second.codes"),
        close: None,
        frame: Frame::Form,
        zone: html! {
            div class="row fine" { (icon("check")) span { (cx.t("second.codes.on")) } }
            p data-once="" { (cx.t("second.codes.why")) }
            ul class="kept" { @for code in codes { li { (code) } } }
        },
        acts: html! {
            button type="button" class="button primary on-phone" hidden data-send=(text) data-how="share" data-kept=(kept) data-done=(copied) data-refused=(refused) {
                (label("share", "second.codes.keep"))
            }
            @if cx.caller.via == Via::Token {
                button type="button" class="button primary on-computer" hidden data-send=(text) data-how="copy" data-kept=(kept) data-done=(copied) data-refused=(refused) {
                    (label("copy", "shell.copy"))
                }
            } @else {
                button type="button" class="button primary on-computer" hidden data-keep=(text) data-file=(CODES_FILE) data-kept=(kept) {
                    (label("download", "second.codes.file"))
                }
            }
            a class="button" href=(on) data-ends="" { (done) }
        },
        last: Some(html! {
            button type="button" hidden data-send=(text) data-how="copy" data-done=(copied) data-refused=(refused) {
                (icon("copy")) span { (cx.t("shell.copy")) }
            }
        }),
    };
    gate_at(cx, &Moon::Hour, None, marks(1), &panel)
}
