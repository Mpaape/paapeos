//! The pages of whoever is not in yet, and the one that lets them in (ADR
//! 86): signing in, setting up a new server, waiting, and answering a
//! device's request.
//!
//! One skeleton for all of them, whose measures are in `assets/gate.css`: the
//! city, what its moon says (the hour, or the verification code), the
//! wordmark, and a panel with a title, a zone, two places for controls and a
//! last line. The panel's title, first control and last line keep their
//! places from one state to the next. `assets/gate.js` adds what a script can;
//! every page works without it.

pub(crate) mod known;
pub(crate) mod openid;
pub(crate) mod password;
pub(crate) mod second_factor;

use crate::auth::{CommandLine, Door, Installation, ProviderSession, Ways, DEVICE_LOGIN_PATH};
use crate::controllers::device::{ADMINISTRATOR_PATH, APPROVE_PATH};
use crate::icons::icon;
use crate::percent_encode;
use crate::views::Ctx;
use maud::{html, Html, DOCTYPE};
use paapeos_app::device_login::{Asking, Waiting, NAME_MAX, REQUEST_TTL};
use paapeos_app::sso::Confirm;
use paapeos_core::model::{time, Principal, Role};
use paapeos_core::people::Own;
use paapeos_core::roster::ACCOUNT_LEN;
use paapeos_core::session::{SessionKind, PHONE_CLIENT};
use std::time::Duration;

/// What the moon says.
pub(crate) enum Moon<'a> {
    /// The hour of the reader's device, which the script writes.
    Hour,
    /// Nothing: the application for the phone that reads is offered there.
    Application,
    /// The verification code.
    Code(&'a str),
}

/// The height of the panel's zone.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Frame {
    /// Two lines of text, or a field.
    Base,
    /// A sentence, a label and a command.
    Line,
    /// Two fields.
    Fields,
    /// What asks, for whom, and how to answer.
    Asks,
    /// Several commands.
    Tall,
    /// As tall as its choices.
    Form,
    /// The same, with something beside them on a computer; on a telephone it
    /// stays whole above the keyboard.
    Wide,
}

impl Frame {
    fn class(self) -> &'static str {
        match self {
            Frame::Base => "base",
            Frame::Line => "with-line",
            Frame::Fields => "fields",
            Frame::Asks => "asks",
            Frame::Tall => "tall",
            Frame::Form => "form",
            Frame::Wide => "form wide",
        }
    }
}

/// One panel.
pub(crate) struct Panel<'a> {
    pub(crate) title: &'a str,
    /// Where its X goes.
    pub(crate) close: Option<String>,
    pub(crate) frame: Frame,
    pub(crate) zone: Html,
    /// The controls, one below the other.
    pub(crate) acts: Html,
    /// The last line; none leaves the space of a panel's edge.
    pub(crate) last: Option<Html>,
}

/// How far a path of several pages is.
#[derive(Clone, Copy)]
pub(crate) struct Marks {
    /// The steps there are.
    pub(crate) of: usize,
    /// The one of this page, counted from none.
    pub(crate) at: usize,
}

/// The whole page. `refresh` is after how many seconds it loads itself again
/// where no script runs.
pub(crate) fn gate(cx: &Ctx, moon: &Moon, refresh: Option<u64>, panel: &Panel) -> Html {
    gate_at(cx, moon, refresh, None, panel)
}

/// The same, as one step of several.
pub(crate) fn gate_at(
    cx: &Ctx,
    moon: &Moon,
    refresh: Option<u64>,
    marks: Option<Marks>,
    panel: &Panel,
) -> Html {
    let body = html! {
        div class="sky" {
            @match moon {
                Moon::Hour => {
                    p class="day" data-day="" {}
                    p class="moon hour" data-hour="" aria-hidden="true" {}
                },
                // Above the sky: it is a link.
                Moon::Application => {},
                Moon::Code(code) => {
                    p class=(if code.len() > 2 { "moon code long" } else { "moon code" })
                        role="img" aria-label=(cx.t("wait.code").replace("{code}", &spaced(code))) { (spaced(code)) }
                },
            }
        }
        @if matches!(moon, Moon::Application) { (offer(cx)) }
        main id="main" class="gate" {
            div class="column" {
                a class="wordmark" href="/" { "paapeOS" }
                section class="panel" {
                    @if let Some(marks) = marks {
                        ol class="stage" aria-hidden="true" {
                            @for step in 0..marks.of {
                                li class=[match step.cmp(&marks.at) {
                                    std::cmp::Ordering::Less => Some("was"),
                                    std::cmp::Ordering::Equal => Some("on"),
                                    std::cmp::Ordering::Greater => None,
                                }] {}
                            }
                        }
                    }
                    @if let Some(href) = &panel.close {
                        div class="heading" {
                            h1 { (panel.title) }
                            a class="close" href=(href) aria-label=(cx.t("approve.close")) { (icon("close")) }
                        }
                    } @else {
                        h1 { (panel.title) }
                    }
                    div class="zone" { (panel.zone) }
                    div class="acts" { (panel.acts) }
                    @match &panel.last {
                        Some(last) => { div class="last" { (last) } },
                        None => { div class="end" {} },
                    }
                }
            }
        }
    };
    document(cx, panel.title, refresh, panel.frame.class(), &body)
}

/// The application, offered to the phone that reads the page before it has to
/// look for it: one tap starts the download and shows the steps.
fn offer(cx: &Ctx) -> Html {
    let icon = format!("/assets/icon.svg?v={}", cx.version);
    html! {
        a class="offer" href="/get?now=1" {
            img src=(icon) alt="" width="40" height="40";
            span { b { (cx.t("client.app")) } small { (cx.t("offer.phone")) } }
            i { (cx.t("offer.get")) }
        }
    }
}

/// How a page of this `class` lies on the screen: the one that asks for a code
/// on a telephone is what is left of it above the keyboard.
fn viewport(class: &str) -> &'static str {
    if class == Frame::Wide.class() {
        "width=device-width, initial-scale=1, viewport-fit=cover, interactive-widget=resizes-content"
    } else {
        "width=device-width, initial-scale=1, viewport-fit=cover"
    }
}

/// A page of the city, `class` being what its style needs to know of it.
pub(crate) fn document(
    cx: &Ctx,
    title: &str,
    refresh: Option<u64>,
    class: &str,
    body: &Html,
) -> Html {
    let version = cx.version;
    html! {
        (DOCTYPE)
        html lang=(cx.lang.code()) {
            head {
                meta charset="utf-8";
                meta name="viewport" content=(viewport(class));
                (cx.look.marks())
                @if let Some(seconds) = refresh {
                    noscript { meta http-equiv="refresh" content=(seconds); }
                }
                title { (title) " · paapeOS" }
                link rel="stylesheet" href=(format!("/assets/gate.css?v={version}"));
                link rel="stylesheet" href="/theme.css";
                link rel="icon" href=(format!("/assets/icon.svg?v={version}")) type="image/svg+xml";
                link rel="apple-touch-icon" href="/assets/apple-touch-icon.png";
                link rel="manifest" href="/manifest.webmanifest";
                meta name="apple-mobile-web-app-capable" content="yes";
                meta name="mobile-web-app-capable" content="yes";
                meta name="application-name" content="paapeOS";
                script src=(format!("/assets/pwa.js?v={version}")) defer {}
                script src=(format!("/assets/gate.js?v={version}")) defer {}
            }
            body class=(class) { (body) }
        }
    }
}

/// A code as it is read aloud: six digits in two groups.
fn spaced(code: &str) -> String {
    if code.len() == 6 && code.is_ascii() {
        format!("{} {}", &code[..3], &code[3..])
    } else {
        code.to_string()
    }
}

/// Each sentence of `text` on a line of its own.
pub(crate) fn lines(text: &str) -> Html {
    html! {
        @for (at, sentence) in text.split_inclusive(". ").enumerate() {
            @if at > 0 { br; }
            (sentence)
        }
    }
}

/// The sentences of `key` with the verification code in them, set apart.
fn with_code(cx: &Ctx, key: &str, code: &str) -> Html {
    let text = cx.t(key);
    html! {
        p {
            @match text.split_once("{code}") {
                Some((before, after)) => { (lines(before)) b { (spaced(code)) } (lines(after)) },
                None => { (lines(text)) },
            }
        }
    }
}

pub(crate) fn sentence(text: &str) -> Html {
    html! { p { (lines(text)) } }
}

/// What stands in the place of a control and explains the one above it.
fn note(text: &str) -> Html {
    html! { p class="note" { (lines(text)) } }
}

pub(crate) fn problem(text: &str) -> Html {
    html! { p class="problem" role="alert" { (icon("alert")) span { (text) } } }
}

/// A link that is one of the two controls.
fn link(href: &str, label: &str, primary: bool) -> Html {
    html! { a class=(if primary { "button primary" } else { "button" }) href=(href) { (label) } }
}

/// `path` of the sign-in page, going on to `next`.
fn onward(path: &str, next: &str) -> String {
    if next == "/" {
        return path.to_string();
    }
    let join = if path.contains('?') { '&' } else { '?' };
    format!("{path}{join}next={}", percent_encode(next))
}

/// The page of the applications, by its name on each size.
pub(crate) fn applications(cx: &Ctx) -> Html {
    html! {
        a class="on-phone" href="/get?now=1" { (cx.t("auth.get_app")) }
        a class="on-computer" href="/get" { (cx.t("auth.applications")) }
    }
}

/// Offered where the configuration has a token, and nowhere else.
fn with_token(cx: &Ctx, ways: Ways, next: &str) -> Html {
    html! {
        @if ways.token { a href=(onward("/login?with=token", next)) { (cx.t("auth.with_token")) } }
    }
}

/// The name and the password, offered to whoever waits for others in vain:
/// they need nobody (ADR 89). `name` is the one typed before.
fn with_name_and_password(cx: &Ctx, name: &str, next: &str) -> Html {
    let path = match name {
        "" => "/login".to_string(),
        name => format!("/login?name={}", percent_encode(name)),
    };
    link(&onward(&path, next), cx.t("auth.with_password"), true)
}

/// The page that asks for the server's own command.
fn server_way(next: &str) -> String {
    onward("/login?with=server", next)
}

/// The applications, once: a phone that is offered its own above the page
/// reads no second link to it.
fn applications_beside(cx: &Ctx, page: &SignIn) -> Html {
    if page.offers_application {
        html! { a class="on-computer" href="/get" { (cx.t("auth.applications")) } }
    } else {
        applications(cx)
    }
}

/// The server's own command, in the last line. A new server shows it already,
/// and the page that says that nobody is there to approve has it as a button.
/// The page of a name and a password leads to it by way of another device.
fn by_server(cx: &Ctx, page: &SignIn) -> Html {
    let shown = match page.door {
        Door::Setup { .. } => true,
        Door::NoApprover => page.with == With::Any,
        Door::Ordinary => page.with == With::Any && page.ways.password,
    };
    html! {
        @if page.ways.server && !shown { a href=(server_way(page.next)) { (cx.t("none.server")) } }
    }
}

/// The other ways: the applications, a token, the server's own command, and
/// the server's certificate where devices do not know it.
fn ways(cx: &Ctx, page: &SignIn) -> Html {
    html! {
        (applications_beside(cx, page))
        (with_token(cx, page.ways, page.next))
        (by_server(cx, page))
        @if page.own_authority { a href="/trust" { (cx.t("auth.certificate")) } }
    }
}

fn back(cx: &Ctx, href: &str) -> Html {
    html! { a href=(href) { (cx.t("auth.back")) } }
}

/// The identity provider's button; after a refused account, the one that has
/// the provider offer the others. `primary` where nothing stands above it.
fn provider_button(cx: &Ctx, provider: &str, page: &SignIn, primary: bool) -> Html {
    let label = match page.other_account {
        true => cx.t("auth.sso_other_account").to_string(),
        false => cx.t("auth.with_provider").replace("{provider}", provider),
    };
    html! {
        form method="post" action="/login/sso" {
            input type="hidden" name="next" value=(page.next);
            @if page.other_account { input type="hidden" name="choose" value="on"; }
            @if page.remembers { input type="hidden" name="remember" value="on"; }
            @match (page.branded, page.other_account) {
                (Some(name), false) => {
                    link rel="stylesheet" href="/login/provider/button.css";
                    button type="submit" class="button branded" {
                        img src="/login/provider/mark.png" alt="" width="24" height="24";
                        span { (cx.t("auth.with_branded").replace("{provider}", name)) }
                    }
                },
                _ => { button type="submit" class=(if primary { "button primary" } else { "button" }) { (label) } },
            }
        }
    }
}

fn name_field(cx: &Ctx, value: &str, wrong: bool) -> Html {
    html! {
        label class="field" {
            input name="name" type="text" required maxlength=(NAME_MAX) autocomplete="name" autocapitalize="words" spellcheck="false" value=(value) aria-invalid=[wrong.then_some("true")];
            span { (cx.t("auth.name")) }
        }
    }
}

/// The form that asks for access: hidden fields around `inside`.
fn ask_form(next: &str, by_server: bool, itself: bool, inside: &Html) -> Html {
    html! {
        form method="post" action=(DEVICE_LOGIN_PATH) data-ask=[itself.then_some("")] {
            input type="hidden" name="next" value=(next);
            @if by_server { input type="hidden" name="server" value="on"; }
            (inside)
        }
    }
}

/// What the sign-in page is made from.
pub(crate) struct SignIn<'a> {
    pub(crate) door: Door,
    /// The page to go to once signed in.
    pub(crate) next: &'a str,
    /// The identity provider's name, when single sign-on is on.
    pub(crate) provider: Option<&'a str>,
    /// The name on the button the provider prescribes, when it does.
    pub(crate) branded: Option<&'a str>,
    /// Whether a device may be remembered: users can be kept too.
    pub(crate) remembers: bool,
    /// Whether a browser may be let in from another device.
    pub(crate) by_device: bool,
    /// The ways in beside the one the page is about.
    pub(crate) ways: Ways,
    /// Seconds to wait, when the problem is too many attempts.
    pub(crate) wait: Option<u64>,
    /// The way the reader chose.
    pub(crate) with: With,
    /// What went wrong, by its text key.
    pub(crate) problem: Option<&'a str>,
    /// What else is said once: that a sign-in ended, for one.
    pub(crate) notice: Option<&'a str>,
    /// Whether the server's certificate is of its own authority (ADR 33).
    pub(crate) own_authority: bool,
    /// The name typed before.
    pub(crate) name: &'a str,
    /// The marker of a live "Add device": the page asks by itself with it.
    pub(crate) add: &'a str,
    /// This server's address, to send to the administrator.
    pub(crate) address: &'a str,
    /// Whether the account at the provider was refused: another is offered.
    pub(crate) other_account: bool,
    /// Whether the reader is the browser of a phone with Android: it is
    /// offered the application. Not the one an application holds itself.
    pub(crate) offers_application: bool,
}

impl SignIn<'_> {
    /// What the moon of the sign-in page says.
    fn moon(&self) -> Moon<'static> {
        if self.offers_application {
            Moon::Application
        } else {
            Moon::Hour
        }
    }

    /// The sentence of the problem `key`.
    fn wrong(&self, cx: &Ctx, key: &str) -> String {
        cx.t(key)
            .replace("{provider}", self.provider.unwrap_or_default())
            .replace("{wait}", &password::minutes(self.wait.unwrap_or_default()))
    }
}

/// The way in a reader chose on the sign-in page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum With {
    /// None yet.
    #[default]
    Any,
    /// Another device approves.
    Device,
    /// The server's own command approves.
    Server,
    /// An API token.
    Token,
}

/// The sign-in page, in the state its [`Door`] says.
pub(crate) fn sign_in(cx: &Ctx, page: &SignIn) -> Html {
    let said = |sentence_of: Html| match (page.problem, page.notice) {
        (Some(key), _) => problem(&page.wrong(cx, key)),
        (None, Some(key)) => html! { p role="status" { (lines(cx.t(key))) } },
        (None, None) => sentence_of,
    };
    if page.with == With::Token || !page.by_device {
        return token(cx, page);
    }
    if !page.add.is_empty() && !matches!(page.door, Door::Setup { .. }) {
        let ask = html! {
            input type="hidden" name="add" value=(page.add);
            button type="submit" class="button primary" { (cx.t("wait.ask")) }
        };
        let panel = Panel {
            title: cx.t("shell.add_device"),
            close: None,
            frame: Frame::Base,
            zone: said(sentence(cx.t("auth.device_lead"))),
            acts: ask_form(page.next, false, page.problem.is_none(), &ask),
            last: Some(ways(cx, page)),
        };
        return gate(cx, &page.moon(), None, &panel);
    }
    if page.with == With::Server && !matches!(page.door, Door::Setup { .. }) {
        let ask = html! { button type="submit" class="button primary" { (cx.t("wait.ask")) } };
        let panel = Panel {
            title: cx.t("none.server"),
            close: None,
            frame: Frame::Line,
            zone: said(sentence(cx.t("auth.device_lead"))),
            acts: ask_form(page.next, true, page.problem.is_none(), &ask),
            last: Some(back(cx, &onward("/login", page.next))),
        };
        return gate(cx, &page.moon(), None, &panel);
    }
    if page.ways.password && page.with == With::Any {
        return with_password(cx, page);
    }
    match page.door {
        Door::Setup { registered } => setup(cx, page, registered),
        Door::NoApprover if page.with == With::Any => {
            let tell = html! {
                (send_button(cx, page.address, "none.tell", "share", None))
                p class="note" data-unscripted="" { (page.address) }
            };
            let (title, at) = heading(cx, page.next);
            let panel = Panel {
                title: &title,
                close: None,
                frame: Frame::Base,
                zone: html! { (at.unwrap_or_default()) (said(sentence(cx.t("none.lead")))) },
                acts: html! {
                    @match page.provider {
                        Some(provider) => { (provider_button(cx, provider, page, true)) },
                        None => { (tell) },
                    }
                    (link(&server_way(page.next), cx.t("none.server"), false))
                },
                last: Some(ways(cx, page)),
            };
            gate(cx, &page.moon(), None, &panel)
        }
        Door::NoApprover | Door::Ordinary => ordinary(cx, page, &said),
    }
}

/// The title of signing in to go on to `next`, and where that is: for an
/// application behind the reverse proxy it says which (ADR 85), also when
/// nobody is there to approve.
fn heading(cx: &Ctx, next: &str) -> (String, Option<Html>) {
    let behind = crate::controllers::forward_auth::application_of(cx.forward_auth, next)
        .map(|app| (app.shown().to_string(), app.host.clone()));
    let app = behind.or_else(|| crate::controllers::openid::application_of(cx.openid, next));
    match app {
        Some((app, host)) => (
            cx.t("auth.continue_to").replace("{app}", &app),
            Some(html! { p class="fact" { span { (cx.t("auth.address")) } b { (host) } } }),
        ),
        None => (cx.t("auth.title").to_string(), None),
    }
}

/// A name and a password, and below them the ways of who has none or forgot
/// it (ADR 89).
fn with_password(cx: &Ctx, page: &SignIn) -> Html {
    let (title, at) = heading(cx, page.next);
    let form = "by-password";
    let alone = match page.door {
        Door::Setup { .. } => true,
        Door::NoApprover => page.ways.server,
        Door::Ordinary => false,
    };
    let wrong = page.problem == Some("auth.wrong_password");
    let panel = Panel {
        title: &title,
        close: None,
        frame: Frame::Fields,
        zone: html! {
            (at.unwrap_or_default())
            @match (page.problem, page.notice) {
                (Some(key), _) => { (problem(&page.wrong(cx, key))) },
                (None, Some(key)) => { p role="status" { (lines(cx.t(key))) } },
                (None, None) => {},
            }
            form id=(form) method="post" action="/login" {
                input type="hidden" name="next" value=(page.next);
                @if page.remembers { input type="hidden" name="remember" value="on"; }
                label class="field" {
                    // As long as the address of an account, which signs in too.
                    input name="name" type="text" required maxlength=(ACCOUNT_LEN) autocomplete="username" autocapitalize="none" spellcheck="false" enterkeyhint="next" value=(page.name) aria-invalid=[wrong.then_some("true")];
                    span { (cx.t("auth.name")) }
                }
                (password::secret_field(cx, "password", cx.t("auth.password"), false, wrong, true))
            }
        },
        acts: html! {
            button type="submit" form=(form) class="button primary" { (cx.t("auth.title")) }
            @if let Some(provider) = page.provider { (provider_button(cx, provider, page, false)) }
            @if page.by_device {
                // No administrator is there: only the server lets a device in.
                @if alone {
                    (link(&server_way(page.next), cx.t("none.server"), false))
                } @else {
                    (link(&onward(&other_device(page.name), page.next), cx.t("auth.with_device"), false))
                }
            }
        },
        last: Some(ways(cx, page)),
    };
    gate(cx, &page.moon(), None, &panel)
}

/// The page that asks another device, with the `name` typed before: nobody
/// types it twice.
fn other_device(name: &str) -> String {
    match name {
        "" => "/login?with=device".to_string(),
        name => format!("/login?with=device&name={}", percent_encode(name)),
    }
}

fn ordinary(cx: &Ctx, page: &SignIn, said: &dyn Fn(Html) -> Html) -> Html {
    let (title, at) = heading(cx, page.next);
    let title = title.as_str();
    if let (Some(provider), With::Any) = (page.provider, page.with) {
        let panel = Panel {
            title,
            close: None,
            frame: Frame::Base,
            zone: said(at.unwrap_or_else(|| {
                sentence(
                    &cx.t("auth.with_provider_lead")
                        .replace("{provider}", provider),
                )
            })),
            acts: html! {
                (provider_button(cx, provider, page, true))
                (link(&onward("/login?with=device", page.next), cx.t("auth.with_device"), false))
            },
            last: Some(ways(cx, page)),
        };
        return gate(cx, &page.moon(), None, &panel);
    }
    // The field is in the zone and its button below it: one form holds both.
    let form = "ask";
    let panel = Panel {
        title,
        close: None,
        frame: Frame::Base,
        zone: html! {
            // Read before anything is pressed.
            @if let Some(at) = at { (at) }
            form id=(form) method="post" action=(DEVICE_LOGIN_PATH) {
                input type="hidden" name="next" value=(page.next);
                (name_field(cx, page.name, page.problem.is_some()))
            }
        },
        acts: html! {
            button type="submit" form=(form) class="button primary" { (cx.t("auth.with_device")) }
            @match page.problem {
                Some(key) => { p class="problem" role="alert" { (icon("alert")) span { (cx.t(key)) } } },
                None => { p class="note" role=[page.notice.map(|_| "status")] { (cx.t(page.notice.unwrap_or("auth.device_lead"))) } },
            }
        },
        last: Some(html! {
            @if page.provider.is_some() || page.ways.password {
                (back(cx, &onward("/login", page.next)))
                (by_server(cx, page))
                // One step back, where the line holds no more than two.
                @if !page.ways.server { (with_token(cx, page.ways, page.next)) }
            } @else {
                (ways(cx, page))
            }
        }),
    };
    gate(cx, &page.moon(), None, &panel)
}

/// A new server, before this browser asked: it does by itself.
fn setup(cx: &Ctx, page: &SignIn, registered: bool) -> Html {
    let none = cx.t(if registered {
        "setup.never"
    } else {
        "setup.none"
    });
    let provider = html! {
        @if let Some(provider) = page.provider { (provider_button(cx, provider, page, true)) }
    };
    let panel = if page.remembers {
        let ask = html! {
            button type="submit" class=(if page.provider.is_some() { "button" } else { "button primary" }) { (cx.t("wait.ask")) }
        };
        Panel {
            title: cx.t("setup.title"),
            close: None,
            frame: Frame::Line,
            zone: html! {
                (sentence(none))
                // Its first sentence: there is no administrator to turn to.
                @if let Some(key) = page.problem {
                    (problem(page.wrong(cx, key).split_inclusive(". ").next().unwrap_or_default().trim_end()))
                }
            },
            acts: html! {
                (provider)
                // With a provider the person may choose it instead.
                (ask_form(page.next, false, page.problem.is_none() && page.provider.is_none(), &ask))
            },
            last: Some(ways(cx, page)),
        }
    } else {
        Panel {
            title: cx.t("setup.title"),
            close: None,
            frame: Frame::Line,
            zone: html! {
                (sentence(none))
                p class="label" { (cx.t("setup.no_state")) }
                div class="line" { code { "[state]\npath = \"/var/lib/paapeos/state.redb\"" } }
            },
            acts: html! { (provider) (note(cx.t("setup.no_state_lead"))) },
            last: Some(ways(cx, page)),
        }
    };
    gate(cx, &page.moon(), None, &panel)
}

/// What whoever is signed in may confirm who they are with.
pub(crate) struct Prove<'a> {
    /// The name they are recorded with.
    pub(crate) name: &'a str,
    /// Whether their password confirms it (ADR 89); `None` without one.
    pub(crate) password: Option<bool>,
    /// Their session at the identity provider, with its name.
    pub(crate) provider: Option<&'a (String, ProviderSession)>,
    /// The ways in beside those.
    pub(crate) ways: Ways,
    /// The page to go on to.
    pub(crate) next: &'a str,
    pub(crate) remembers: bool,
}

/// The page that asks whoever is signed in to confirm who they are, going on
/// to `next`.
pub(crate) fn prove_way(next: &str) -> String {
    onward("/login?why=prove", next)
}

/// `/login?why=prove`: whoever is signed in confirms who they are, with their
/// password, at the provider, by a token or from the server itself, and goes
/// on to `next`. Each opens a new session, so a copy of the cookie of before
/// is worth nothing more (ADR 84, 86, 89).
pub(crate) fn prove(cx: &Ctx, page: &Prove) -> Html {
    let next = page.next;
    let confirms = page
        .provider
        .and_then(|(name, session)| Some((name, session, session.proof?)));
    let at_the_provider = |primary: bool| {
        html! {
            @if let Some((name, session, proof)) = confirms {
                form method="post" action="/login/sso" {
                    input type="hidden" name="next" value=(next);
                    input type="hidden" name="fresh" value="on";
                    @if session.remember { input type="hidden" name="remember" value="on"; }
                    button type="submit" class=(if primary { "button primary" } else { "button" }) {
                        (cx.t(match proof {
                            Confirm::Authentication => "device.sso_again",
                            Confirm::Session => "device.sso_confirm",
                        }).replace("{provider}", name))
                    }
                }
            }
        }
    };
    let by_server = |primary: bool| link(&server_way(next), cx.t("none.server"), primary);
    let server = html! { a href=(server_way(next)) { (cx.t("none.server")) } };
    let title = cx.t("auth.prove");
    let lead = match (page.password, page.provider) {
        // Whoever holds this browser may have chosen it.
        (Some(false), _) => cx.t("auth.prove_password").to_string(),
        (None, Some((name, session))) if session.proof.is_none() && page.ways.token => {
            cx.t("auth.prove_no_provider").replace("{provider}", name)
        }
        _ => cx.t("auth.prove_lead").to_string(),
    };
    // A sentence and a field: as high as a sentence and a line.
    let with_a_field = |form: &str, field: Html, second: Html, last: Html| Panel {
        title,
        close: None,
        frame: Frame::Line,
        zone: html! {
            (sentence(&lead))
            form id=(form) method="post" action="/login" {
                input type="hidden" name="next" value=(next);
                @if page.remembers { input type="hidden" name="remember" value="on"; }
                (field)
            }
        },
        acts: html! {
            button type="submit" form=(form) class="button primary" { (cx.t("auth.title")) }
            (second)
        },
        last: Some(html! { (back(cx, next)) (last) }),
    };
    let panel = if page.password == Some(true) {
        let field = html! {
            // For the password manager too, which keeps the two together.
            input type="text" name="name" value=(page.name) autocomplete="username" hidden;
            (password::secret_field(cx, "password", cx.t("auth.password"), false, false, true))
        };
        if confirms.is_some() {
            // The last line holds two on a phone.
            let last = html! {
                @if page.ways.token { (with_token(cx, page.ways, next)) } @else { (server) }
            };
            with_a_field("by-password", field, at_the_provider(false), last)
        } else {
            with_a_field(
                "by-password",
                field,
                by_server(false),
                with_token(cx, page.ways, next),
            )
        }
    } else if confirms.is_some() {
        Panel {
            title,
            close: None,
            frame: Frame::Base,
            zone: sentence(&lead),
            acts: html! {
                (at_the_provider(true))
                @if page.ways.token {
                    (link(&onward("/login?with=token", next), cx.t("auth.with_token"), false))
                } @else {
                    (by_server(false))
                }
            },
            last: Some(html! { (back(cx, next)) @if page.ways.token { (server) } }),
        }
    } else if page.ways.token {
        let field = html! {
            label class="field" {
                input id="token" name="token" type="password" autocomplete="current-password" required;
                span { (cx.t("auth.token_label")) }
            }
        };
        with_a_field("by-token", field, by_server(false), html! {})
    } else {
        Panel {
            title,
            close: None,
            frame: Frame::Base,
            zone: sentence(&lead),
            acts: by_server(true),
            last: Some(back(cx, next)),
        }
    };
    gate(cx, &Moon::Hour, None, &panel)
}

fn token(cx: &Ctx, page: &SignIn) -> Html {
    let form = "by-token";
    let panel = Panel {
        title: cx.t("auth.with_token"),
        close: None,
        frame: Frame::Base,
        zone: html! {
            form id=(form) method="post" action="/login" {
                input type="hidden" name="next" value=(page.next);
                @if page.remembers { input type="hidden" name="remember" value="on"; }
                label class="field" {
                    input id="token" name="token" type="password" autocomplete="current-password" required aria-invalid=[page.problem.map(|_| "true")];
                    span { (cx.t("auth.token_label")) }
                }
            }
            @if let Some(key) = page.problem { (problem(cx.t(key))) }
        },
        acts: html! {
            button type="submit" form=(form) class="button primary" { (cx.t("auth.title")) }
            @if page.by_device { (link(&onward("/login", page.next), cx.t("auth.back"), false)) }
        },
        last: Some(applications_beside(cx, page)),
    };
    gate(cx, &page.moon(), None, &panel)
}

/// The button that hands `text` to another person or another computer: a
/// sheet to share it on a telephone, a copy elsewhere. The script shows it.
fn send_button(cx: &Ctx, text: &str, label: &str, how: &str, size: Option<&str>) -> Html {
    let class = match size {
        Some(size) => format!("button primary {size}"),
        None => "button primary".to_string(),
    };
    html! {
        button type="button" class=(class) hidden data-send=(text) data-how=(how) data-done=(cx.t("copy.done")) data-refused=(cx.t("copy.refused")) {
            (icon(how)) span { (cx.t(label)) }
        }
    }
}

/// How the server is told to approve: its own line, and where to run it.
fn command(cx: &Ctx, line: Option<&CommandLine>, label: fn(Installation) -> &'static str) -> Html {
    html! {
        @if let Some(line) = line {
            p class="label" { (cx.t(label(line.on))) }
            div class="line" { code { (line.line) } }
        }
    }
}

fn run_key(on: Installation) -> &'static str {
    match on {
        Installation::Cluster => "setup.run.cluster",
        Installation::Container => "setup.run.container",
        Installation::Service => "setup.run.service",
    }
}

/// The same after a sentence that says to run it.
fn where_key(on: Installation) -> &'static str {
    match on {
        Installation::Cluster => "none.run.cluster",
        Installation::Container => "none.run.container",
        Installation::Service => "none.run.service",
    }
}

/// Both buttons that take the line elsewhere.
fn take_line(cx: &Ctx, line: Option<&CommandLine>) -> Html {
    html! {
        @if let Some(line) = line {
            (send_button(cx, &line.line, "setup.send", "share", Some("on-phone")))
            (send_button(cx, &line.line, "setup.copy", "copy", Some("on-computer")))
        }
    }
}

/// What the waiting page shows.
pub(crate) struct Wait<'a> {
    pub(crate) asking: &'a Asking,
    /// Set while the server waits for its first administrator: whether one is
    /// registered already.
    pub(crate) setup: Option<bool>,
    /// The lines that approve from the server, this installation's first.
    pub(crate) lines: &'a [CommandLine],
    /// Whether to show every one of them.
    pub(crate) every: bool,
    /// The QR code of the approval link, an SVG image.
    pub(crate) qr: Option<&'a str>,
    /// Seconds before a browser without a script looks again.
    pub(crate) refresh: u64,
    /// The ways in beside this one.
    pub(crate) ways: Ways,
    /// The page to go on to.
    pub(crate) next: &'a str,
}

impl Wait<'_> {
    /// The word the script compares with `/login/device/state`.
    pub(crate) fn state(asking: &Asking) -> &'static str {
        match (asking.undecided, asking.quiet) {
            (false, _) => "answered",
            (true, false) => "waiting",
            (true, true) => "quiet",
        }
    }
}

/// The page of a browser that waits to be let in. It goes on by itself.
pub(crate) fn waiting(cx: &Ctx, wait: &Wait) -> Html {
    let asking = wait.asking;
    let code = asking.verification.as_str();
    let moon = Moon::Code(code);
    let state = Wait::state(asking);
    let refresh = Some(wait.refresh);
    let own = wait.lines.first();
    if wait.every {
        let panel = Panel {
            title: cx.t("setup.by_install"),
            close: None,
            frame: Frame::Tall,
            zone: html! {
                @for line in wait.lines {
                    p class="label" { (cx.t(match line.on {
                        Installation::Cluster => "setup.kind.cluster",
                        Installation::Container => "setup.kind.container",
                        Installation::Service => "setup.kind.service",
                    })) }
                    div class="line" { code { (line.line) } }
                }
            },
            acts: html! { div data-waits=(state) { (link(DEVICE_LOGIN_PATH, cx.t("auth.back"), false)) } },
            last: None,
        };
        return gate(cx, &moon, refresh, &panel);
    }
    let cancel = |class: &str| {
        html! {
            form method="post" action=(DEVICE_LOGIN_PATH) {
                button type="submit" name="cancel" value="on" class=[Some(class).filter(|class| !class.is_empty())] { (cx.t("wait.cancel")) }
            }
        }
    };
    let others = html! {
        @if wait.lines.len() > 1 {
            a href=(format!("{DEVICE_LOGIN_PATH}?every=on")) { (cx.t("setup.other")) }
        }
    };
    if let Some(registered) = wait.setup {
        let panel = Panel {
            title: cx.t("setup.title"),
            close: None,
            frame: Frame::Line,
            zone: html! {
                (sentence(cx.t(if registered { "setup.never" } else { "setup.none" })))
                (command(cx, own, run_key))
            },
            acts: html! {
                (take_line(cx, own))
                p class="note waits" data-waits=(state) { span { i {} (cx.t("setup.waiting").replace("{code}", &spaced(code))) } }
            },
            last: Some(html! {
                (others)
                @if wait.ways.password {
                    a href=(onward("/login", wait.next)) { (cx.t("auth.with_password")) }
                } @else {
                    (applications(cx))
                }
                (with_token(cx, wait.ways, wait.next))
            }),
        };
        return gate(cx, &moon, refresh, &panel);
    }
    if asking.by_server {
        let panel = Panel {
            title: cx.t("none.server"),
            close: None,
            frame: Frame::Line,
            zone: html! { (with_code(cx, "none.server_lead", code)) (command(cx, own, where_key)) },
            acts: html! {
                (take_line(cx, own))
                p class="note waits" data-waits=(state) { span { i {} (cx.t("wait.server")) } }
            },
            last: Some(html! {
                (others)
                form method="post" action=(DEVICE_LOGIN_PATH) {
                    button type="submit" name="cancel" value="on" { (cx.t("auth.back")) }
                }
            }),
        };
        return gate(cx, &moon, refresh, &panel);
    }
    let left = asking.expires_at.saturating_sub(time::now_unix());
    let expires = cx
        .i18n
        .count(cx.lang, "wait.expires", left.div_ceil(60).max(1));
    let again = |class: &str| {
        html! {
            form method="post" action=(DEVICE_LOGIN_PATH) {
                button type="submit" name="again" value="on" class=(class) { (cx.t("wait.again")) }
            }
        }
    };
    // A code a phone may read: on a computer, and of who is inside. A code
    // of six digits is said by phone.
    let qr = wait.qr.filter(|_| asking.inside && !asking.quiet);
    // Nobody answers: whoever has a password, or runs the server, needs
    // nobody to.
    let own_way = asking.quiet && wait.ways.server;
    let by_password = asking.quiet && wait.ways.password;
    let panel = Panel {
        title: cx.t("wait.title"),
        close: None,
        frame: Frame::Base,
        zone: html! {
            div data-waits=(state) role="status" {
                @if asking.quiet {
                    (with_code(cx, "wait.quiet", code))
                } @else if asking.inside {
                    (with_code(cx, "wait.tell", code))
                } @else {
                    (sentence(cx.t("wait.tell_outside")))
                }
            }
            progress class="time" data-left="" max=(REQUEST_TTL) value=(left) aria-label=(expires) {}
        },
        acts: html! {
            @if by_password {
                (with_name_and_password(cx, &asking.name, wait.next))
                (again("button"))
            } @else if asking.quiet {
                (again("button primary"))
                @if own_way {
                    (link(&server_way(wait.next), cx.t("none.server"), false))
                } @else {
                    (cancel("button"))
                }
            } @else {
                @if let Some(qr) = qr {
                    div class="with-code on-computer" {
                        div class="qr" { (Html::from_already_escaped(qr.into())) }
                        div { p { (cx.t("wait.qr")) } p { (lines(&expires)) } }
                    }
                }
                p class=(if qr.is_some() { "note on-phone" } else { "note" }) { (lines(&expires)) }
                (cancel(if qr.is_some() { "button on-phone" } else { "button" }))
            }
        },
        last: Some(html! {
            @if qr.is_some() {
                form method="post" action=(DEVICE_LOGIN_PATH) {
                    button type="submit" name="cancel" value="on" class="on-computer" { (cx.t("wait.cancel")) }
                }
                a class="on-phone" href="/get?now=1" { (cx.t("auth.get_app")) }
            } @else {
                @if by_password && own_way { a href=(server_way(wait.next)) { (cx.t("none.server")) } }
                @if by_password || own_way { (cancel("")) }
                @if !(by_password && own_way) { (applications(cx)) }
            }
        }),
    };
    gate(cx, &moon, refresh, &panel)
}

/// The first administrator, let in by the server's command, gives a name.
pub(crate) fn administrator(cx: &Ctx, name: &str, wrong: Option<&str>) -> Html {
    let form = "administrator";
    let panel = Panel {
        title: cx.t("setup.create"),
        close: None,
        frame: Frame::Base,
        zone: html! {
            form id=(form) method="post" action=(ADMINISTRATOR_PATH) { (name_field(cx, name, wrong.is_some())) }
        },
        acts: html! {
            button type="submit" form=(form) class="button primary" { (cx.t("setup.create")) }
            @match wrong {
                Some(key) => { p class="problem" role="alert" { (icon("alert")) span { (cx.t(key)) } } },
                None => { (note(cx.t("setup.approved"))) },
            }
        },
        last: Some(applications(cx)),
    };
    gate(cx, &Moon::Hour, None, &panel)
}

/// How a request ended without letting its browser in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ended {
    Refused,
    Mismatch,
    Expired,
    /// Asked too often from here.
    TooMany(Duration),
    Unavailable,
    /// The approval was undone.
    Removed,
    /// Another device opened the same "Add device" first.
    Taken,
}

/// A request that let nobody in, for its page.
pub(crate) struct Over<'a> {
    pub(crate) how: Ended,
    /// The name typed, which is kept.
    pub(crate) name: &'a str,
    pub(crate) next: &'a str,
    /// Whether it asked for the server's own command.
    pub(crate) by_server: bool,
    pub(crate) ways: Ways,
}

/// One sentence, and the button that asks again with the name kept.
pub(crate) fn ended(cx: &Ctx, over: &Over) -> Html {
    let Over {
        how,
        name,
        next,
        by_server,
        ways,
    } = *over;
    let (title, text) = match how {
        Ended::Refused => ("end.refused.title", cx.t("end.refused").to_string()),
        Ended::Mismatch => ("end.refused.title", cx.t("end.mismatch").to_string()),
        Ended::Expired => (
            "end.expired.title",
            cx.t("end.expired")
                .replace("{minutes}", &(REQUEST_TTL / 60).to_string()),
        ),
        Ended::TooMany(wait) => (
            "end.refused.title",
            cx.i18n
                .count(cx.lang, "end.wait", wait.as_secs().div_ceil(60).max(1)),
        ),
        Ended::Unavailable => ("end.refused.title", cx.t("end.unavailable").to_string()),
        Ended::Removed => ("undo.removed", cx.t("end.removed").to_string()),
        Ended::Taken => ("end.refused.title", cx.t("add.taken").to_string()),
    };
    // Pressed before its time it would say the same: the script keeps the
    // button still until then.
    let wait = match how {
        Ended::TooMany(wait) => Some(wait.as_secs().max(1)),
        _ => None,
    };
    // Nobody answered: a name and a password, or the server's own command,
    // need nobody to.
    let by_password = how == Ended::Expired && ways.password;
    let own_way = how == Ended::Expired && ways.server && !by_server;
    let look = if by_password {
        "button"
    } else {
        "button primary"
    };
    let again = html! {
        @if !name.is_empty() { input type="hidden" name="name" value=(name); }
        button type="submit" class=(look) data-after=[wait] { (cx.t("end.again")) }
    };
    // Without a name there is one to give first.
    let again = if name.is_empty() && !by_server {
        link(
            &onward("/login?with=device", next),
            cx.t("end.again"),
            !by_password,
        )
    } else {
        ask_form(next, by_server, false, &again)
    };
    let panel = Panel {
        title: cx.t(title),
        close: None,
        frame: Frame::Base,
        zone: html! { div role="alert" { (sentence(&text)) } },
        acts: html! {
            @if by_password {
                (with_name_and_password(cx, name, next))
                (again)
            } @else {
                (again)
                @if own_way {
                    (link(&server_way(next), cx.t("none.server"), false))
                } @else {
                    (link(&onward("/login", next), cx.t("auth.back"), false))
                }
            }
        },
        last: Some(html! {
            @if by_password && own_way {
                a href=(server_way(next)) { (cx.t("none.server")) }
            } @else {
                (applications(cx))
            }
            (with_token(cx, ways, next))
        }),
    };
    gate(cx, &Moon::Hour, None, &panel)
}

// ------------------------------------------------ the device that approves

/// Whom a request would be approved for, as the page says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum For {
    /// The approver.
    Me,
    /// A person who does not exist yet.
    New,
    /// Another person of the roster, by name.
    Person(String),
}

impl For {
    /// As it travels in a form or an address.
    pub(crate) fn slug(&self) -> String {
        match self {
            For::Me => "me".to_string(),
            For::New => "new".to_string(),
            For::Person(name) => format!("person:{name}"),
        }
    }

    pub(crate) fn read(text: &str) -> Option<For> {
        match text {
            "me" => Some(For::Me),
            "new" => Some(For::New),
            _ => text
                .strip_prefix("person:")
                .filter(|name| !name.is_empty())
                .map(|name| For::Person(name.to_string())),
        }
    }
}

/// What a request would be approved as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Access {
    pub(crate) whom: For,
    pub(crate) role: Role,
    /// Whether it ends today.
    pub(crate) today: bool,
    /// A program's own name (ADR 22).
    pub(crate) program: String,
    /// What a program reads of the approver's own things (ADR 52).
    pub(crate) reads: Vec<Own>,
}

/// One request, for its approver.
pub(crate) struct Request<'a> {
    pub(crate) waiting: &'a Waiting,
    pub(crate) access: &'a Access,
    pub(crate) approver: &'a Principal,
    /// Whether it may be answered by choosing among three codes.
    pub(crate) choose: bool,
    /// The people it may be approved for, by name and by the name shown.
    pub(crate) people: &'a [(String, String)],
    /// How many more wait, and the next one's id.
    pub(crate) more: Option<(usize, &'a str)>,
    /// Whether the caller may answer: a browser session.
    pub(crate) may_answer: bool,
    /// The fingerprint of the server's own certificate authority (ADR 33).
    pub(crate) fingerprint: Option<&'a str>,
}

/// The page of this request: `code` names it.
pub(crate) fn request_path(id: &str) -> String {
    format!("{APPROVE_PATH}?code={}", percent_encode(id))
}

fn role_name<'a>(cx: &'a Ctx, role: Role) -> &'a str {
    cx.t(match role {
        Role::Operator => "role.operator",
        Role::Viewer => "role.viewer",
        _ => "role.member",
    })
}

/// A word at the start of a line.
fn capital(word: &str) -> String {
    let mut letters = word.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

/// How long ago `then` was, short enough for one line.
fn ago(cx: &Ctx, then: u64) -> String {
    match time::now_unix().saturating_sub(then) / 60 {
        0 => cx.t("device.just_now").to_string(),
        minutes => cx.i18n.count(cx.lang, "device.minutes_ago", minutes),
    }
}

/// The fields every form of a request carries: what it is and what was set.
fn hidden(cx: &Ctx, request: &Request, whole: bool) -> Html {
    let access = request.access;
    html! {
        input type="hidden" name="code" value=(request.waiting.id);
        @if whole {
            @if let Some(csrf) = cx.csrf() { input type="hidden" name="csrf" value=(csrf); }
            input type="hidden" name="who" value=(access.whom.slug());
            input type="hidden" name="role" value=(access.role.slug());
            @if access.today { input type="hidden" name="term" value="today"; }
            @if !access.program.is_empty() { input type="hidden" name="name" value=(access.program); }
            @for own in &access.reads { input type="hidden" name=(format!("reads_{}", own.slug())) value="on"; }
        }
    }
}

/// What was set for a request, as an address goes on with it.
fn set_of(request: &Request) -> String {
    let access = request.access;
    let mut set = format!(
        "&who={}&role={}",
        percent_encode(&access.whom.slug()),
        access.role.slug()
    );
    if access.today {
        set.push_str("&term=today");
    }
    if !access.program.is_empty() {
        set.push_str(&format!("&name={}", percent_encode(&access.program)));
    }
    for own in &access.reads {
        set.push_str(&format!("&reads_{}=on", own.slug()));
    }
    set
}

/// `path?...` with what was set, for the page that changes it.
fn change_path(request: &Request) -> String {
    let path = request_path(&request.waiting.id);
    format!("{path}&change=on{}", set_of(request))
}

/// Where the approver confirms who they are before `request` is answered, and
/// comes back to it as it was set: a program that may act takes more than the
/// cookie of who reads (ADR 89). `None` when nothing is asked first.
pub(crate) fn proof_first(cx: &Ctx, request: &Request) -> Option<String> {
    let program = request.waiting.kind == SessionKind::Device;
    let asked = program && request.access.role.may_act() && cx.caller.cookie_alone;
    let path = request_path(&request.waiting.id);
    asked.then(|| prove_way(&format!("{path}{}", set_of(request))))
}

/// The name a request is approved for, as people read it.
fn shown_of(request: &Request, whom: &For) -> String {
    match whom {
        For::Me => request
            .people
            .iter()
            .find(|(name, _)| *name == request.approver.name)
            .map_or_else(|| request.approver.name.clone(), |(_, shown)| shown.clone()),
        For::New => request.waiting.name.clone(),
        For::Person(name) => request
            .people
            .iter()
            .find(|(known, _)| known == name)
            .map_or_else(|| name.clone(), |(_, shown)| shown.clone()),
    }
}

/// What asks, from where, for whom and as what; and the answer.
pub(crate) fn request(cx: &Ctx, request: &Request) -> Html {
    let waiting = request.waiting;
    let access = request.access;
    let shown = shown_of(request, &access.whom);
    let whom = match &access.whom {
        For::Me => cx.t("approve.you").replace("{name}", &shown),
        For::New => cx.t("approve.new_user").replace("{name}", &shown),
        For::Person(_) => shown,
    };
    let phone = ["Android", "iPhone", "iPad"]
        .iter()
        .any(|name| waiting.device.contains(name));
    let form = "answer";
    let program = waiting.kind == SessionKind::Device;
    let proof = proof_first(cx, request);
    let panel = Panel {
        title: cx.t("approve.title"),
        close: None,
        frame: Frame::Asks,
        zone: html! {
            p class="meta" {
                (known::device_kind(cx, &waiting.device)) " · "
                @if let Some(from) = known::origin(cx, &waiting.from) { (from) " · " }
                (cx.t(if waiting.inside { "approve.local" } else { "approve.outside" }))
            }
            div class="row" {
                (icon(if phone { "phone" } else { "screen" }))
                span { (whom) small { (known::access_line(cx, access)) } }
                @if request.may_answer { a href=(change_path(request)) { (cx.t("approve.change")) } }
            }
            @if request.may_answer {
                @if proof.is_some() {
                    p class="label" { (cx.t("approve.needs_proof")) }
                } @else if request.choose {
                    p class="label" id="how" { (cx.t(if waiting.device == PHONE_CLIENT { "approve.choose.app" } else { "approve.choose" })) }
                } @else {
                    label class="label" for="typed" { (cx.t(if waiting.inside { "approve.type" } else { "approve.type_outside" })) }
                }
            }
        },
        acts: html! {
            @if !request.may_answer {
                (note(cx.t("device.no_session")))
            } @else {
                form id=(form) method="post" action=(APPROVE_PATH) autocomplete="off" { (hidden(cx, request, true)) }
                @match (&proof, &waiting.choices, request.choose) {
                    (Some(proof), _, _) => { (link(proof, cx.t("auth.prove"), true)) },
                    (None, Some(choices), true) => {
                        div class="asleep" {
                            div class="codes" role="group" aria-labelledby="how" {
                                @for code in choices {
                                    button type="submit" form=(form) name="choice" value=(code) data-wakes=""
                                        aria-label=(code) { (code) }
                                }
                            }
                        }
                    },
                    _ => {
                        input id="typed" class=(if program { "typed letters" } else { "typed" }) form=(form) name="typed" type="text" required
                            inputmode=(if program { "text" } else { "numeric" }) autocomplete="off" spellcheck="false" autocapitalize="characters"
                            maxlength=(if program { 12 } else { waiting.digits + 1 });
                        div class="asleep" {
                            button type="submit" form=(form) name="decision" value="approve" class="button primary" data-wakes="" { (cx.t("approve.yes")) }
                        }
                    },
                }
            }
        },
        last: Some(html! {
            @if request.may_answer {
                button type="submit" form=(form) name="decision" value="deny" formnovalidate { (cx.t("approve.no")) }
            }
            @if let Some((count, next)) = request.more {
                a href=(request_path(next)) { (cx.t("approve.more").replace("{count}", &count.to_string())) }
            }
            span class="since" { (ago(cx, waiting.requested_at)) }
            @if let Some(fingerprint) = request.fingerprint {
                details {
                    summary { (cx.t("device.house_fingerprint")) }
                    p { (cx.t("device.house_compare")) }
                    code { (fingerprint) }
                }
            }
        }),
    };
    gate(cx, &Moon::Hour, None, &panel)
}

/// Whom the device is for, as what and for how long.
pub(crate) fn change(cx: &Ctx, request: &Request) -> Html {
    let access = request.access;
    let program = request.waiting.kind == SessionKind::Device;
    let operator = request.approver.role.may_act();
    let mut people = Vec::new();
    if operator && !program {
        let name = if request.waiting.name.is_empty() {
            None
        } else {
            Some(cx.t("approve.new").replace("{name}", &request.waiting.name))
        };
        people.extend(name.map(|label| (For::New, label)));
    }
    people.push((
        For::Me,
        cx.t("approve.you")
            .replace("{name}", &shown_of(request, &For::Me)),
    ));
    if operator {
        people.extend(
            request
                .people
                .iter()
                .filter(|(name, _)| *name != request.approver.name)
                .map(|(name, shown)| (For::Person(name.clone()), shown.clone())),
        );
    }
    let roles: Vec<(Role, &str)> = [
        (Role::Member, "approve.member"),
        (Role::Viewer, "approve.viewer"),
        (Role::Operator, "approve.typed_hint"),
    ]
    .into_iter()
    .filter(|(role, _)| *role <= request.approver.role)
    .collect();
    let form = "change";
    let panel = Panel {
        title: cx.t("approve.change.title"),
        close: Some(request_path(&request.waiting.id)),
        frame: Frame::Form,
        zone: html! {
            form id=(form) method="get" action=(APPROVE_PATH) {
                (hidden(cx, request, false))
                p class="label" id="whose" { (cx.t("approve.user")) }
                div class="chips" role="radiogroup" aria-labelledby="whose" {
                    @for (whom, label) in &people {
                        label class="chip" {
                            input type="radio" name="who" value=(whom.slug()) checked[*whom == access.whom];
                            (label)
                        }
                    }
                }
                p class="label" id="as" { (cx.t("approve.role")) }
                div class="rows" role="radiogroup" aria-labelledby="as" {
                    @for (role, does) in &roles {
                        label class="row choice" {
                            input type="radio" name="role" value=(role.slug()) checked[*role == access.role];
                            span { (capital(role_name(cx, *role))) small { (cx.t(does)) } }
                        }
                    }
                }
                @if program {
                    label class="field" {
                        input name="name" type="text" maxlength="64" pattern="[A-Za-z0-9._-]{1,64}" autocomplete="off" value=(access.program);
                        span { (cx.t("device.program_name")) }
                    }
                    p class="label" id="reads" { (cx.t("device.reads")) }
                    div class="rows" role="group" aria-labelledby="reads" {
                        @for own in Own::ALL {
                            label class="row choice box" {
                                input type="checkbox" name=(format!("reads_{}", own.slug())) value="on" checked[access.reads.contains(&own)];
                                span {
                                    (cx.t(&match own { Own::Apps => "own.apps_ask".to_string(), own => format!("own.{}", own.slug()) }))
                                    // More than reading: said where it is ticked.
                                    @match own {
                                        Own::Messages => { small { (cx.t("approve.replies")) } },
                                        Own::Study => { small { (cx.t("approve.edits")) } },
                                        _ => {},
                                    }
                                }
                            }
                        }
                    }
                } @else {
                    p class="label" id="term" { (cx.t("approve.term")) }
                    div class="chips" role="radiogroup" aria-labelledby="term" {
                        label class="chip" { input type="radio" name="term" value="keep" checked[!access.today]; (cx.t("approve.term.keep")) }
                        label class="chip" { input type="radio" name="term" value="today" checked[access.today]; (cx.t("approve.term.today")) }
                    }
                }
            }
        },
        acts: html! { button type="submit" form=(form) class="button primary" { (cx.t("approve.save")) } },
        last: None,
    };
    gate(cx, &Moon::Hour, None, &panel)
}

/// Nothing waits for this approver; `missing` when a code was given that
/// names no request. A code may be typed: a program shows one.
pub(crate) fn no_request(cx: &Ctx, missing: bool, whom: Option<&str>) -> Html {
    let form = "find";
    let panel = Panel {
        title: cx.t("approve.title"),
        close: None,
        frame: Frame::Base,
        zone: html! {
            form id=(form) method="get" action=(APPROVE_PATH) {
                @if let Some(name) = whom { input type="hidden" name="for" value=(name); }
                label class="field" {
                    input id="code" name="code" type="text" required maxlength="12" autocomplete="off" autocapitalize="characters" spellcheck="false" placeholder="BCDF-GHJK";
                    span { (cx.t("device.enter_code")) }
                }
            }
        },
        acts: html! {
            button type="submit" form=(form) class="button primary" { (cx.t("device.continue")) }
            @if missing {
                p class="problem" role="alert" { (icon("alert")) span { (cx.t("device.not_found")) } }
            } @else {
                (note(cx.t("approve.none")))
            }
        },
        last: Some(
            html! { a href="/" { (cx.t("approve.close")) } a href="/sessions" { (cx.t("sessions.title")) } },
        ),
    };
    gate(cx, &Moon::Hour, None, &panel)
}

/// How an answer ended.
pub(crate) enum Answered<'a> {
    /// Let in; `code` names a request that may still be taken back.
    Approved {
        whom: String,
        role: Role,
        code: &'a str,
        /// The address that brings back the application which waits on this
        /// very phone.
        application: Option<String>,
    },
    Refused,
    /// An approval was taken back.
    Undone,
    /// The code was another: nothing was granted.
    Wrong,
    /// What went wrong, in the reader's language, and where to go on.
    Problem(String, String),
}

pub(crate) fn answered(cx: &Ctx, answer: &Answered) -> Html {
    let close = |primary| link("/", cx.t("approve.close"), primary);
    let panel = match answer {
        Answered::Approved {
            whom,
            role,
            code,
            application,
        } => {
            let undo = |class: Option<&str>| {
                html! {
                    @if let Some(csrf) = cx.csrf() {
                        form method="post" action=(APPROVE_PATH) {
                            input type="hidden" name="csrf" value=(csrf);
                            input type="hidden" name="code" value=(code);
                            input type="hidden" name="undo" value="on";
                            button type="submit" class=[class] { (cx.t("undo.button")) }
                        }
                    }
                }
            };
            let devices = html! { a href="/sessions" { (cx.t("sessions.title")) } };
            // With an application to go back to, that is the one thing to do.
            let (acts, last) = match application {
                Some(application) => (
                    link(application, cx.t("client.back_to_app"), true),
                    html! { (undo(None)) (devices) },
                ),
                None => (html! { (close(true)) (undo(Some("button"))) }, devices),
            };
            Panel {
                title: cx.t("approve.done"),
                close: None,
                frame: Frame::Base,
                zone: html! {
                    p role="status" {
                        @if application.is_some() { (cx.t("client.app")) " · " }
                        (cx.t("approve.as").replace("{name}", whom).replace("{role}", &capital(role_name(cx, *role))))
                    }
                },
                acts,
                last: Some(last),
            }
        }
        Answered::Refused => Panel {
            title: cx.t("end.refused.title"),
            close: None,
            frame: Frame::Base,
            zone: html! { p role="status" { (cx.t("approve.refused")) } },
            acts: close(true),
            last: None,
        },
        Answered::Undone => Panel {
            title: cx.t("undo.removed"),
            close: None,
            frame: Frame::Base,
            zone: html! { p role="status" { (cx.t("undo.done")) } },
            acts: close(true),
            last: None,
        },
        Answered::Wrong => Panel {
            title: cx.t("approve.wrong.title"),
            close: None,
            frame: Frame::Base,
            zone: html! { p role="alert" { (lines(cx.t("approve.wrong"))) } },
            acts: close(true),
            last: None,
        },
        Answered::Problem(why, back_to) => Panel {
            title: cx.t("approve.title"),
            close: None,
            frame: Frame::Base,
            zone: html! { p role="alert" { (lines(why)) } },
            acts: link(back_to, cx.t("auth.back"), true),
            last: None,
        },
    };
    gate(cx, &Moon::Hour, None, &panel)
}

// ---- the pages that only say one thing --------------------------------

/// A page with nothing to fill in: what happened, and where to go on.
fn notice(cx: &Ctx, title: &str, zone: Html, acts: Html) -> Html {
    let panel = Panel {
        title,
        close: None,
        frame: Frame::Base,
        zone,
        acts,
        last: None,
    };
    gate(cx, &Moon::Hour, None, &panel)
}

/// What a member reads in place of a page that is not open to members:
/// the way to their home and to their devices.
pub(crate) fn not_yours(cx: &Ctx, home: &str) -> Html {
    let acts = html! {
        (link(home, cx.t("page.go_home"), true))
        (link("/sessions", cx.t("sessions.title"), false))
    };
    notice(cx, cx.t("page.not_yours"), html! {}, acts)
}

/// A form sent with a token that is no longer good: `back` is the page that
/// holds it, which draws a fresh one.
pub(crate) fn expired(cx: &Ctx, back: &str) -> Html {
    let acts = link(back, cx.t("form.go_back"), true);
    notice(cx, cx.t("form.expired"), html! {}, acts)
}

/// The page a browser sees once the identity provider signed it in: it
/// moves on to `next` by itself (a new navigation from this site, which
/// carries the `SameSite=Strict` session cookie), with a link for a
/// browser that does not.
pub(crate) fn sso_continue(cx: &Ctx, next: &str) -> Html {
    let acts = link(next, cx.t("auth.sso_continue"), true);
    notice(cx, cx.t("auth.sso_signed_in"), html! {}, acts)
}

/// On the way to the provider: the page moves on by itself, and this link
/// does the same.
pub(crate) fn sso_leaving(cx: &Ctx, provider: &str, url: &str) -> Html {
    let title = cx.t("auth.sso_going").replace("{provider}", provider);
    let acts = html! {
        a class="button primary" href=(url) rel="noreferrer" { (cx.t("auth.sso_continue")) }
    };
    notice(cx, &title, html! {}, acts)
}

/// A confirmation at the provider that was not taken: `why`, and the way
/// back to `next`, the page that asked for it.
pub(crate) fn sso_not_confirmed(cx: &Ctx, provider: &str, why: &str, next: &str) -> Html {
    let title = cx.t("device.sso_confirm").replace("{provider}", provider);
    let why = cx.t(why).replace("{provider}", provider);
    let acts = link(next, cx.t("form.go_back"), true);
    notice(cx, &title, problem(&why), acts)
}

/// On the way to an application behind the reverse proxy (ADR 85): the page
/// moves on by itself, and this link does the same.
pub(crate) fn forward_continuing(cx: &Ctx, app: &str, url: &str) -> Html {
    continuing_with(cx, app, url, html! {})
}

/// The same, at the end of turning the second factor on for `app`: that it is
/// on, and as whom they go on.
pub(crate) fn continuing_turned_on(cx: &Ctx, app: &str, url: &str, name: &str) -> Html {
    let on = html! {
        div class="row fine" {
            (icon("check"))
            span {
                (cx.t("second.codes.on"))
                small { (cx.t("second.done.as").replace("{name}", name)) }
            }
        }
    };
    continuing_with(cx, app, url, on)
}

fn continuing_with(cx: &Ctx, app: &str, url: &str, zone: Html) -> Html {
    let title = cx.t("forward.continuing").replace("{app}", app);
    let acts = html! {
        a class="button" href=(url) rel="noreferrer" { (cx.t("auth.sso_continue")) }
    };
    notice(cx, &title, zone, acts)
}

/// Signed in as `user`, who is not granted the application `app`.
pub(crate) fn forward_denied(cx: &Ctx, app: &str, user: &str, sign_in: &str) -> Html {
    let who = cx.t("forward.denied_who");
    let who = who.replace("{app}", app).replace("{user}", user);
    let zone = html! {
        (sentence(&who))
        (sentence(cx.t("forward.denied_how")))
    };
    let acts = html! {
        (link(sign_in, cx.t("forward.other_user"), true))
        (link("/", cx.t("forward.open_paapeos"), false))
    };
    notice(cx, cx.t("forward.denied"), zone, acts)
}

/// Asked to go on to an address that `[forward_auth]` does not name.
pub(crate) fn forward_unknown(cx: &Ctx) -> Html {
    let acts = link("/", cx.t("forward.open_paapeos"), true);
    notice(
        cx,
        cx.t("forward.unknown"),
        sentence(cx.t("forward.unknown_why")),
        acts,
    )
}

/// The browser came back from paapeOS without the cookie of the
/// application's host.
pub(crate) fn forward_cookie(cx: &Ctx, host: &str, again: &str) -> Html {
    let (before, after) = cx
        .t("forward.cookie_how")
        .split_once("{host}")
        .unwrap_or_default();
    let zone = html! {
        (sentence(cx.t("forward.cookie_why")))
        p { (before) b { (host) } (after) }
    };
    let acts = html! {
        a class="button primary" href=(again) rel="noreferrer" { (cx.t("forward.try_again")) }
    };
    notice(cx, cx.t("forward.cookie"), zone, acts)
}

/// Signed out of a session opened with the provider: a link to sign out at
/// the provider too (a link, not a redirect, so it is the person's choice).
pub(crate) fn signed_out_sso(cx: &Ctx, provider: &str, url: &str) -> Html {
    let hint = cx
        .t("auth.sso_sign_out_hint")
        .replace("{provider}", provider);
    let there = cx
        .t("auth.sso_sign_out_too")
        .replace("{provider}", provider);
    let acts = html! {
        (link("/login", cx.t("auth.sign_in"), true))
        a class="button" href=(url) rel="noreferrer" { (there) }
    };
    notice(cx, cx.t("auth.signed_out"), sentence(&hint), acts)
}

/// An address that leads nowhere, opened by who may read nothing here: it
/// names no section of the server.
pub(crate) fn not_found(cx: &Ctx) -> Html {
    let acts = link("/login", cx.t("auth.sign_in"), true);
    notice(
        cx,
        cx.t("notfound.title"),
        sentence(cx.t("notfound.text")),
        acts,
    )
}

/// What the service worker shows when the server cannot be reached.
pub(crate) fn offline(cx: &Ctx) -> Html {
    // To the address the page stands at, which is the one that was asked for.
    let acts = link("", cx.t("offline.retry"), true);
    let zone = html! { div data-restarting { (sentence(cx.t("offline.text"))) } };
    notice(cx, cx.t("offline.title"), zone, acts)
}
