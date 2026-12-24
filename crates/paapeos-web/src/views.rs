//! The page shell and the few drawing helpers the renderer shares. Nothing
//! here knows a module's content: screens arrive as blocks (see `render`).
//!
//! The markup carries no inline style and no inline script, so the content
//! security policy can forbid both. Sizes that depend on data (a bar's
//! length, a line's points) are SVG attributes; colours are classes.

use crate::auth::{Auth, Caller, ProviderSession};
use crate::icons::{icon, logo, module as module_icon};
use crate::prefs::{Prefs, Theme};
use maud::{html, Html, DOCTYPE};
use paapeos_app::device_login::Waiting as WaitingDevice;
use paapeos_app::sso::Confirm;
use paapeos_core::model::Module;
use paapeos_core::model::{time, Principal, Role};
use paapeos_core::people::Own;
use paapeos_core::presentation::format;
use paapeos_core::presentation::i18n::{I18n, Lang, TextKey};
use paapeos_core::presentation::ui::Block;
use paapeos_core::sections::{SectionCatalog, SectionDeclaration};
use paapeos_core::session::SessionKind;
use paapeos_core::session::SessionList;
use paapeos_core::Section;
use std::fmt::Write as _;
use std::time::Duration;

/// The modules the phone's tab bar shows; the others are under "More".
const PRIMARY: [Module; 4] = [
    Module::Overview,
    Module::Apps,
    Module::Infra,
    Module::Monitoring,
];

/// Seconds before a page that is still loading asks again.
pub(crate) const LOADING_RETRY_SECONDS: u64 = 2;

pub struct Ctx<'a> {
    pub lang: Lang,
    pub i18n: &'a I18n,
    pub title: &'a str,
    pub version: &'a str,
    /// Seconds between refreshes the configuration asks for.
    pub refresh_seconds: u64,
    /// Whether the visual shell is on: the classic pages lead back to it.
    pub shell: bool,
    /// The reader's theme and refresh choices.
    pub(crate) prefs: Prefs,
    /// The module whose page this is, if any.
    pub active: Option<Module>,
    /// Who is looking at the page.
    pub caller: &'a Caller,
    /// The sections of the navigation, in order.
    pub sections: &'a SectionCatalog,
    /// Whether the reader has films and series to open (ADR 64).
    pub titles: bool,
    /// Whether the reader follows requests of films and series.
    pub requests: bool,
    /// The applications behind the reverse proxy (ADR 85).
    pub(crate) forward_auth: Option<&'a paapeos_core::forward_auth::ForwardAuth>,
}

/// What a command left to say on the page it came back to: one of three
/// fixed words in the address, and nothing else. No text of an action
/// travels in an address; the page itself shows what changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Said {
    Done,
    Running,
    Failed,
}

impl Said {
    const ALL: [Said; 3] = [Said::Done, Said::Running, Said::Failed];

    const fn word(self) -> &'static str {
        match self {
            Said::Done => "done",
            Said::Running => "running",
            Said::Failed => "failed",
        }
    }

    const fn key(self) -> &'static str {
        match self {
            Said::Done => "action.said_done",
            Said::Running => "action.said_running",
            Said::Failed => "action.said_failed",
        }
    }

    /// `path`, a page of this site, asked to say this once.
    pub(crate) fn on(self, path: &str) -> String {
        let path = Asked::of(path).path;
        let join = if path.contains('?') { '&' } else { '?' };
        format!("{path}{join}said={}", self.word())
    }
}

/// The page a request asked for: its own path, which a form of the page
/// comes back to, and what the address says a command left to say.
#[derive(Debug, Clone, Default)]
pub(crate) struct Asked {
    /// The path and query, without `said`.
    pub(crate) path: String,
    pub(crate) said: Option<Said>,
}

impl Asked {
    /// An unknown `said` says nothing.
    pub(crate) fn of(path_and_query: &str) -> Self {
        let Some((path, query)) = path_and_query.split_once('?') else {
            return Self {
                path: path_and_query.to_string(),
                said: None,
            };
        };
        let mut said = None;
        let mut kept = Vec::new();
        for pair in query.split('&') {
            match pair.strip_prefix("said=") {
                Some(word) => said = Said::ALL.into_iter().find(|said| said.word() == word),
                None => kept.push(pair),
            }
        }
        let path = if kept.is_empty() {
            path.to_string()
        } else {
            format!("{path}?{}", kept.join("&"))
        };
        Self { path, said }
    }
}

tokio::task_local! {
    /// The page being drawn, set around the handlers of pages.
    pub(crate) static ASKED: Asked;
}

/// The page being drawn; empty outside a page's request.
pub(crate) fn asked() -> Asked {
    ASKED.try_with(Clone::clone).unwrap_or_default()
}

impl Ctx<'_> {
    pub(crate) fn t<'k>(&'k self, key: &'k str) -> &'k str {
        self.i18n.t(self.lang, key)
    }

    /// The session's CSRF token, for forms; `None` without a session.
    pub(crate) fn csrf(&self) -> Option<&str> {
        self.caller.csrf.as_deref()
    }

    /// Seconds between refreshes for this reader; 0 for none.
    fn refresh(&self) -> u64 {
        self.prefs.refresh_seconds(self.refresh_seconds)
    }
}

/// Who is signed in, with a sign-out form; or a link to sign in.
fn account(cx: &Ctx) -> Html {
    html! {
        div class="account" {
            @match (&cx.caller.principal, cx.csrf()) {
                (Some(principal), csrf) => {
                    p class="who" {
                        (icon("user"))
                        span {
                            span class="sr-only" { (cx.t("auth.signed_in_as")) " " }
                            strong { (principal.name) }
                            span class="role" { (cx.t(&format!("role.{}", principal.role.slug()))) }
                        }
                    }
                    a class="chip" href="/sessions" { (icon("devices")) span { (cx.t("sessions.title")) } }
                    a class="chip" href="/notifications" { (icon("bell")) span { (cx.t("shell.notifications")) } }
                    a class="chip" href="/get" { (icon("apps")) span { (cx.t("programs.title")) } }
                    // Members open no Settings: their programs are reached
                    // from here, as everyone's are.
                    a class="chip" href="/credentials" { (icon("key")) span { (cx.t("credentials.title")) } }
                    @if cx.shell {
                        a class="chip" href="/shell" { (icon("arrow")) span { (cx.t("shell.back_home")) } }
                    }
                    @if principal.role.may_read() {
                        a class="chip" href="/outbox" { (icon("inbox")) span { (cx.t("outbox.title")) } }
                    }
                    @if principal.role >= paapeos_core::model::Role::Viewer && principal.role.may_read() {
                        a class="chip" href="/settings" { (icon("services")) span { (cx.t("settings.title")) } }
                    }
                    @if let Some(csrf) = csrf {
                        form method="post" action="/logout" class="inline" {
                            input type="hidden" name="csrf" value=(csrf);
                            button type="submit" class="chip" { (icon("logout")) span { (cx.t("auth.sign_out")) } }
                        }
                    }
                },
                (None, _) => {
                    @if cx.shell && crate::is_open(cx.caller) {
                        a class="chip" href="/shell" { (icon("arrow")) span { (cx.t("shell.back_home")) } }
                    }
                    a class="chip" href="/login" { (icon("key")) span { (cx.t("auth.sign_in")) } }
                },
            }
        }
    }
}

/// One row of choices drawn as a segmented control of links.
fn segmented(label: &str, options: Html) -> Html {
    html! {
        div class="pref" {
            span class="pref-label" { (label) }
            div class="seg" role="group" aria-label=(label) { (options) }
        }
    }
}

/// Theme, language and refresh: links that set a cookie and come back.
fn preferences(cx: &Ctx, with_refresh: bool) -> Html {
    let refresh_on = !cx.prefs.refresh_off;
    // The server comes back to the page the link was on, also on one that
    // tells nobody else where the person was.
    let back = "same-origin";
    html! {
        div class="prefs" {
            (segmented(cx.t("theme.label"), html! {
                @for theme in Theme::ALL {
                    a href=(format!("/theme/{}", theme.slug())) referrerpolicy=(back)
                        aria-current=[(theme == cx.prefs.theme).then_some("true")]
                        title=(cx.t(&format!("theme.{}", theme.slug()))) {
                        (icon(theme.icon()))
                        span class="sr-only" { (cx.t(&format!("theme.{}", theme.slug()))) }
                    }
                }
            }))
            (segmented(cx.t("lang.label"), html! {
                @for lang in Lang::ALL {
                    a href=(format!("/lang/{}", lang.code())) hreflang=(lang.code()) lang=(lang.code()) referrerpolicy=(back)
                        aria-current=[(lang == cx.lang).then_some("true")] {
                        (lang.code().to_uppercase())
                    }
                }
            }))
            @if with_refresh && cx.refresh_seconds > 0 {
                (segmented(cx.t("refresh.label"), html! {
                    a href="/refresh/on" aria-current=[refresh_on.then_some("true")] title=(cx.t("refresh.on")) {
                        (icon("refresh")) span class="sr-only" { (cx.t("refresh.on")) }
                    }
                    a href="/refresh/off" aria-current=[(!refresh_on).then_some("true")] title=(cx.t("refresh.off")) {
                        (icon("pause")) span class="sr-only" { (cx.t("refresh.off")) }
                    }
                }))
            }
        }
    }
}

fn nav_link(cx: &Ctx, module: Module) -> Html {
    html! {
        a class="nav-link" href=(crate::routes::page_path(module))
            aria-current=[(Some(module) == cx.active).then_some("page")] {
            (module_icon(module))
            span { (cx.t(module.text_key())) }
        }
    }
}

/// The link of a section: a built-in module's page, or `/sections/{id}`.
fn section_link(cx: &Ctx, section: &SectionDeclaration) -> Html {
    match section.module {
        Some(module) => nav_link(cx, module),
        None => html! {
            a class="nav-link" href=(format!("/sections/{}", section.id)) {
                (icon(section.icon.as_str()))
                span { (section.names.get(cx.lang.code())) }
            }
        },
    }
}

/// The ways to the requests and to films and series, for whoever browses
/// them: a member, too, who is not shown the media module.
fn titles_link(cx: &Ctx) -> Html {
    html! {
        @if cx.requests {
            li {
                a class="nav-link" href="/media/requests" {
                    (icon("download"))
                    span { (cx.t("requests.title")) }
                }
            }
        }
        @if cx.titles {
            li {
                a class="nav-link" href="/media/titles" {
                    (icon("play"))
                    span { (cx.t("titles.title")) }
                }
            }
        }
    }
}

fn brand(cx: &Ctx) -> Html {
    html! {
        a class="brand" href="/" {
            (logo(cx.version))
            span { (cx.title) }
        }
    }
}

/// `<head>` and `<body>` around any content.
/// The class of a page drawn in the reader's theme of the shell (ADR 87).
const THEMED: &str = "app themed";

fn document(cx: &Ctx, heading: &str, refresh: u64, body_class: &str, content: &Html) -> Html {
    let themed = body_class == THEMED;
    let scheme = match cx.prefs.theme {
        Theme::Auto => "light dark",
        Theme::Light => "light",
        Theme::Dark => "dark",
    };
    html! {
        (DOCTYPE)
        // The reader's theme stands on the light colours, whatever the device
        // says: its own sheet holds the ones for the night.
        html lang=(cx.lang.code()) data-theme=[if themed { Some("light") } else { (cx.prefs.theme != Theme::Auto).then_some(cx.prefs.theme.slug()) }] {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover";
                meta name="color-scheme" content=(scheme);
                @match cx.prefs.theme {
                    Theme::Auto => {
                        meta name="theme-color" media="(prefers-color-scheme: light)" content="#f3f6f6";
                        meta name="theme-color" media="(prefers-color-scheme: dark)" content="#0b1114";
                    },
                    Theme::Light => { meta name="theme-color" content="#f3f6f6"; },
                    Theme::Dark => { meta name="theme-color" content="#0b1114"; },
                }
                @if refresh > 0 {
                    // What a command left to say is said once: the page
                    // loads itself again without it.
                    @let asked = asked();
                    @if asked.said.is_some() {
                        meta http-equiv="refresh" content=(format!("{refresh};url={}", asked.path));
                    } @else {
                        meta http-equiv="refresh" content=(refresh);
                    }
                }
                title { (heading) " · " (cx.title) }
                link rel="stylesheet" href=(format!("/assets/app.css?v={}", cx.version));
                @if themed { link rel="stylesheet" href="/shell/theme.css"; }
                link rel="icon" href=(format!("/assets/icon.svg?v={}", cx.version)) type="image/svg+xml";
                link rel="apple-touch-icon" href="/assets/apple-touch-icon.png";
                link rel="manifest" href="/manifest.webmanifest";
                meta name="apple-mobile-web-app-capable" content="yes";
                meta name="mobile-web-app-capable" content="yes";
                meta name="application-name" content=(cx.title);
                script src=(format!("/assets/pwa.js?v={}", cx.version)) defer {}
            }
            body class=(body_class) { (content) }
        }
    }
}

/// The page of a module: navigation, then the content.
pub(crate) fn layout(cx: &Ctx, heading: &str, body: Html) -> Html {
    layout_with(cx, heading, cx.refresh(), body)
}

/// The page of a module that must not reload by itself: a form, whose
/// typing a refresh would lose, or the answer to a form.
pub(crate) fn still(cx: &Ctx, heading: &str, body: Html) -> Html {
    layout_with(cx, heading, 0, body)
}

/// The page of a screen of an app (ADR 87): in the reader's own theme when the
/// shell, which keeps it, is on and somebody is signed in. It never reloads by
/// itself.
pub(crate) fn place(cx: &Ctx, heading: &str, body: Html) -> Html {
    let themed = cx.shell && cx.caller.principal.is_some();
    let class = if themed { THEMED } else { "app" };
    layout_as(cx, heading, 0, class, body)
}

fn layout_with(cx: &Ctx, heading: &str, refresh: u64, body: Html) -> Html {
    layout_as(cx, heading, refresh, "app", body)
}

fn layout_as(cx: &Ctx, heading: &str, refresh: u64, class: &str, body: Html) -> Html {
    let more_active = cx.active.is_some_and(|active| !PRIMARY.contains(&active));
    let content = html! {
        a class="skip" href="#main" { (cx.t("a11y.skip")) }
        header class="topbar" { (brand(cx)) }
        div class="shell" {
            nav class="rail" aria-label=(cx.t("nav.label")) {
                (brand(cx))
                ul class="nav-list" {
                    @for section in &cx.sections.shown_to(cx.caller.principal.as_ref()) { li { (section_link(cx, section)) } }
                    (titles_link(cx))
                }
                div class="rail-foot" {
                    (preferences(cx, true))
                    (account(cx))
                }
            }
            main id="main" tabindex="-1" {
                @if crate::is_open(cx.caller) {
                    p class="banner warn" role="note" { (icon("alert")) span { (cx.t("auth.open_warning")) } }
                }
                @if let Some(said) = asked().said {
                    p class=(if said == Said::Failed { "banner warn" } else { "banner said" }) role="status" {
                        span { (cx.t(said.key())) }
                    }
                }
                (body)
                footer class="page-foot" {
                    // Pages with a refresh of their own (loading, not found)
                    // say nothing about the reader's setting.
                    @if refresh != cx.refresh() {
                    } @else if refresh > 0 {
                        span { (cx.t("refresh.every").replace("{seconds}", &refresh.to_string())) }
                        " "
                        @if cx.refresh_seconds > 0 && !cx.prefs.reduced_motion {
                            a href="/refresh/off" { (cx.t("refresh.off")) }
                        }
                    } @else if cx.refresh_seconds > 0 {
                        span { (cx.t("refresh.paused")) }
                        " "
                        @if !cx.prefs.reduced_motion {
                            a href="/refresh/on" { (cx.t("refresh.on")) }
                        }
                    }
                    span class="version" { (cx.title) " " (cx.version) }
                }
            }
        }
        nav class="tabbar" aria-label=(cx.t("nav.primary")) {
            ul {
                @for module in PRIMARY { li { (nav_link(cx, module)) } }
                li {
                    details class="more" {
                        summary class=(if more_active { "nav-link current" } else { "nav-link" }) {
                            span class="when-closed" { (icon("more")) span { (cx.t("nav.more")) } }
                            span class="when-open" { (icon("close")) span { (cx.t("nav.close")) } }
                        }
                        div class="sheet" {
                            ul class="sheet-grid" aria-label=(cx.t("nav.label")) {
                                @for section in &cx.sections.shown_to(cx.caller.principal.as_ref()) {
                                    @if !section.module.is_some_and(|module| PRIMARY.contains(&module)) {
                                        li { (section_link(cx, section)) }
                                    }
                                }
                                (titles_link(cx))
                            }
                            (preferences(cx, true))
                            (account(cx))
                        }
                    }
                }
            }
        }
    };
    document(cx, heading, refresh, class, &content)
}

/// A page with no navigation: a single card in the middle, for signing in
/// and for the offline page.
pub(crate) fn bare(cx: &Ctx, heading: &str, body: Html) -> Html {
    bare_with(cx, heading, 0, body)
}

/// [`bare`] that loads itself again every `refresh` seconds (0: never).
fn bare_with(cx: &Ctx, heading: &str, refresh: u64, body: Html) -> Html {
    let content = html! {
        main id="main" class="bare" {
            div class="bare-card" {
                (brand(cx))
                (body)
            }
            footer class="page-foot" {
                (preferences(cx, false))
            }
        }
    };
    document(cx, heading, refresh, "bare-page", &content)
}

pub(crate) fn page_head(title: &str, module: Option<Module>) -> Html {
    html! {
        header class="page-head" {
            @if let Some(module) = module { span class="page-icon" { (module_icon(module)) } }
            h1 { (title) }
        }
    }
}

/// What went wrong with a sign-in, if anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoginProblem {
    /// Nothing: the form as it first appears.
    None,
    /// The token is not one of the configured tokens.
    WrongToken,
    /// Too many sign-ins with this token in a short time.
    TooMany,
    /// No session could be opened (no store, the store failed, or the
    /// sign-in could not be audited).
    Unavailable,
    /// The identity provider cannot be reached, or is not what the
    /// configuration says.
    SsoUnavailable,
    /// The provider's answer belongs to no sign-in this browser started, or
    /// came too late.
    SsoExpired,
    /// Signed in at the provider, in no group allowed here.
    SsoNotAllowed,
    /// The provider said no, or its token failed a check.
    SsoFailed,
    /// The person's name at the provider is an API token's name here.
    SsoNameTaken,
    /// The address is a person's account, and the provider did not verify it.
    SsoNotVerified,
    /// The address is a person's account, linked to another one at the
    /// provider.
    SsoAccountTaken,
    /// The session this browser had is over.
    Ended,
    /// So was the one a form was sent with: nothing of it was saved.
    NotSaved,
    /// They just signed out here: nothing is wrong.
    SignedOut,
}

impl LoginProblem {
    fn text_key(self) -> Option<&'static str> {
        match self {
            LoginProblem::None => None,
            LoginProblem::WrongToken => Some("auth.login_failed"),
            LoginProblem::TooMany => Some("auth.login_too_many"),
            LoginProblem::Unavailable => Some("auth.login_unavailable"),
            LoginProblem::SsoUnavailable => Some("auth.sso_unavailable"),
            LoginProblem::SsoExpired => Some("auth.sso_expired"),
            LoginProblem::SsoNotAllowed => Some("auth.sso_not_allowed"),
            LoginProblem::SsoFailed => Some("auth.sso_failed"),
            LoginProblem::SsoNameTaken => Some("auth.sso_name_taken"),
            LoginProblem::SsoNotVerified => Some("auth.sso_not_verified"),
            LoginProblem::SsoAccountTaken => Some("auth.sso_account_taken"),
            LoginProblem::Ended => Some("auth.session_ended"),
            LoginProblem::NotSaved => Some("auth.not_saved"),
            LoginProblem::SignedOut => Some("auth.signed_out_here"),
        }
    }

    /// Whether the account at the provider was refused: it would answer
    /// with the same one again, so another is offered.
    fn of_the_account(self) -> bool {
        matches!(
            self,
            LoginProblem::SsoNotAllowed
                | LoginProblem::SsoNameTaken
                | LoginProblem::SsoNotVerified
                | LoginProblem::SsoAccountTaken
        )
    }

    /// Whether it is about the token that was typed: its form stays open.
    fn of_the_token(self) -> bool {
        matches!(
            self,
            LoginProblem::WrongToken | LoginProblem::TooMany | LoginProblem::Unavailable
        )
    }
}

/// For whoever got past the browser's warning, in a house with an authority
/// of its own (`own`): where to solve it once and for all (ADR 33).
fn warned(cx: &Ctx, own: bool) -> Html {
    html! {
        @if own {
            p class="hint" { (cx.t("trust.warned")) " " a href="/trust" { (cx.t("trust.warned_link")) } }
        }
    }
}

/// A duration as whole days when it is a number of days, else hours.
fn duration(cx: &Ctx, length: Duration) -> String {
    let seconds = length.as_secs();
    if seconds >= 86_400 && seconds.is_multiple_of(86_400) {
        cx.i18n.count(cx.lang, "duration.days", seconds / 86_400)
    } else {
        cx.i18n
            .count(cx.lang, "duration.hours", seconds.div_ceil(3600))
    }
}

/// The text `key` with this server's session lengths in it: `{hours}`
/// for a session that is not remembered, `{idle}` and `{max}` for a
/// remembered one.
fn session_terms(cx: &Ctx, auth: &Auth, key: &str) -> String {
    let policy = auth.policy();
    cx.t(key)
        .replace("{hours}", &duration(cx, policy.short))
        .replace("{idle}", &duration(cx, policy.idle))
        .replace("{max}", &duration(cx, policy.max))
}

/// The sign-in page: the identity provider's button first, where there is
/// one, then the ways in that need nothing at hand (another device, an
/// invitation), then the API token, folded unless it is the only way or was
/// just refused. `own_authority` says whether the house has a certificate
/// authority of its own.
pub(crate) fn login(
    cx: &Ctx,
    auth: &Auth,
    next: &str,
    problem: LoginProblem,
    own_authority: bool,
) -> Html {
    // Signing in for an application says which, and where it is.
    let application = crate::controllers::forward_auth::application_of(cx.forward_auth, next);
    let title = match application {
        Some(app) => cx.t("auth.continue_to").replace("{app}", app.shown()),
        None => cx.t("auth.sign_in").to_string(),
    };
    let title = title.as_str();
    let failed = problem == LoginProblem::WrongToken;
    let provider = auth.sso_name();
    let other_ways = provider.is_some() || auth.has_device_login();
    let body = html! {
        h1 { (title) }
        @if let Some(app) = application {
            p class="lead" { (app.host) }
        } @else if provider.is_some() {
            p class="lead" { (cx.t("auth.sso_lead")) }
        } @else {
            p class="lead" { (cx.t("auth.login_lead")) }
        }
        @if problem == LoginProblem::SignedOut {
            p class="notice-inline" role="status" { (icon("check")) span { (cx.t("auth.signed_out_here")) } }
        } @else if let Some(key) = problem.text_key() {
            p class="notice-inline failed" role="alert" { (icon("alert")) span { (cx.t(key).replace("{provider}", provider.unwrap_or_default())) } }
        }
        @if let Some(provider) = provider {
            form method="post" action="/login/sso" class="login" {
                input type="hidden" name="next" value=(next);
                @if problem.of_the_account() {
                    input type="hidden" name="choose" value="on";
                    button type="submit" class="button primary wide" {
                        (icon("key")) span { (cx.t("auth.sso_other_account")) }
                    }
                } @else {
                    button type="submit" class="button primary wide" {
                        (icon("key")) span { (cx.t("auth.sso_sign_in").replace("{provider}", provider)) }
                    }
                }
                @if auth.remembers() {
                    div class="remember" {
                        input id="sso-remember" name="remember" type="checkbox" value="on" aria-describedby="sso-remember-hint";
                        label for="sso-remember" { (cx.t("auth.remember")) }
                    }
                    p id="sso-remember-hint" class="hint" { (session_terms(cx, auth, "auth.remember_hint")) }
                }
                p class="hint" { (cx.t("auth.sso_hint").replace("{provider}", provider)) }
            }
        }
        @if auth.has_device_login() {
            @if provider.is_some() {
                p class="or" { span { (cx.t("auth.or")) } }
            }
            (by_another_device(next, cx.t("device.sign_in_other"), provider.is_none()))
            p class="hint" { (cx.t("device.sign_in_other_hint")) }
        }
        @if auth.remembers() {
            p class="hint" { (cx.t("auth.first_time")) }
        }
        @if other_ways {
            details class="fold" open[problem.of_the_token()] {
                summary { (cx.t("auth.have_token")) }
                (token_form(cx, auth, next, failed, false))
            }
        } @else {
            (token_form(cx, auth, next, failed, true))
        }
        (warned(cx, own_authority))
    };
    bare(cx, title, body)
}

/// The button that asks for a code to approve on another device, coming
/// back to `next` once approved.
fn by_another_device(next: &str, label: &str, filled: bool) -> Html {
    html! {
        form method="post" action=(crate::auth::DEVICE_LOGIN_PATH) class="login" {
            input type="hidden" name="next" value=(next);
            button type="submit" class=(if filled { "button primary wide" } else { "button wide" }) {
                (icon("devices")) span { (label) }
            }
        }
    }
}

/// The form for the API token, and the choice to stay signed in on this
/// device when the server can keep it.
fn token_form(cx: &Ctx, auth: &Auth, next: &str, failed: bool, filled: bool) -> Html {
    html! {
        form method="post" action="/login" class="login" {
            label for="token" { (cx.t("auth.token")) }
            input id="token" name="token" type="password" autocomplete="current-password"
                required autofocus[failed] aria-describedby="token-hint"
                aria-invalid=[failed.then_some("true")];
            input type="hidden" name="next" value=(next);
            p id="token-hint" class="hint" { (cx.t("auth.login_hint")) }
            @if !auth.has_sessions() {
                p class="hint" { (cx.t("auth.no_sessions")) }
            } @else if auth.remembers() {
                div class="remember" {
                    input id="remember" name="remember" type="checkbox" value="on" aria-describedby="remember-hint";
                    label for="remember" { (cx.t("auth.remember")) }
                }
                p id="remember-hint" class="hint" { (session_terms(cx, auth, "auth.remember_hint")) }
            } @else {
                // Sessions are in memory: say what really happens.
                p class="hint" { (session_terms(cx, auth, "auth.memory_terms")) }
            }
            button type="submit" class=(if filled { "button primary wide" } else { "button wide" }) {
                (icon("key")) span { (cx.t("auth.sign_in_token")) }
            }
        }
    }
}

/// `/login?why=prove`: whoever is signed in confirms who they are, at the
/// provider or by typing a token, and goes on to `next`. Both open a new
/// session, so a copy of the cookie of before is worth nothing more.
pub(crate) fn prove(
    cx: &Ctx,
    auth: &Auth,
    provider: Option<&(String, ProviderSession)>,
    next: &str,
) -> Html {
    let title = cx.t("auth.prove");
    let there = provider.is_some_and(|(_, session)| session.proof.is_some());
    let body = html! {
        h1 { (title) }
        p class="lead" { (cx.t("auth.prove_lead")) }
        (sso_again(cx, provider, next))
        @if let Some((name, _)) = provider.filter(|_| !there) {
            p class="hint" { (cx.t("auth.prove_no_provider").replace("{provider}", name)) }
        }
        (token_form(cx, auth, next, false, !there))
        p { a class="button wide" href=(next) { (cx.t("form.go_back")) } }
    };
    bare(cx, title, body)
}

/// What a member reads in place of a page that is not open to members:
/// the way to their home and to their devices.
pub(crate) fn not_yours(cx: &Ctx, home: &str) -> Html {
    let title = cx.t("page.not_yours");
    let body = html! {
        h1 { (title) }
        p { a class="button primary wide" href=(home) { (cx.t("page.go_home")) } }
        p { a class="button wide" href="/sessions" { (cx.t("sessions.title")) } }
    };
    bare(cx, title, body)
}

/// A form sent with a token that is no longer good: `back` is the page that
/// holds it, which draws a fresh one.
pub(crate) fn expired(cx: &Ctx, back: &str) -> Html {
    let title = cx.t("form.expired");
    let body = html! {
        h1 { (title) }
        p { a class="button primary wide" href=(back) { (cx.t("form.go_back")) } }
    };
    bare(cx, title, body)
}

/// The page a browser sees once the identity provider signed it in: it
/// moves on to `next` by itself (a new navigation from this site, which
/// carries the `SameSite=Strict` session cookie), with a link for a
/// browser that does not.
pub(crate) fn sso_continue(cx: &Ctx, next: &str) -> Html {
    let title = cx.t("auth.sso_signed_in");
    let body = html! {
        h1 { (title) }
        p { a class="button primary wide" href=(next) { (cx.t("auth.sso_continue")) } }
    };
    bare(cx, title, body)
}

/// On the way to the provider: the page moves on by itself, and this link
/// does the same.
pub(crate) fn sso_leaving(cx: &Ctx, provider: &str, url: &str) -> Html {
    let title = cx.t("auth.sso_going").replace("{provider}", provider);
    let body = html! {
        h1 { (title) }
        p { a class="button primary wide" href=(url) rel="noreferrer" { (cx.t("auth.sso_continue")) } }
    };
    bare(cx, &title, body)
}

/// On the way to an application behind the reverse proxy: the page moves on
/// by itself, and this link does the same.
pub(crate) fn forward_continuing(cx: &Ctx, app: &str, url: &str) -> Html {
    let title = cx.t("forward.continuing").replace("{app}", app);
    let body = html! {
        h1 { (title) }
        span class="spinner" aria-hidden="true" {}
        p { a class="button wide" href=(url) rel="noreferrer" { (cx.t("auth.sso_continue")) } }
    };
    bare(cx, &title, body)
}

/// A confirmation at the provider that was not taken: `why`, and the way
/// back to `next`, the page that asked for it.
pub(crate) fn sso_not_confirmed(cx: &Ctx, provider: &str, why: &str, next: &str) -> Html {
    let title = cx.t("device.sso_confirm").replace("{provider}", provider);
    let body = html! {
        h1 { (title) }
        p class="notice-inline failed" role="alert" { (icon("alert")) span { (cx.t(why).replace("{provider}", provider)) } }
        p { a class="button primary wide" href=(next) { (cx.t("form.go_back")) } }
    };
    bare(cx, &title, body)
}

/// Signed in as `user`, who is not granted the application `app`.
pub(crate) fn forward_denied(cx: &Ctx, app: &str, user: &str, sign_in: &str) -> Html {
    let title = cx.t("forward.denied");
    let who = cx.t("forward.denied_who");
    let body = html! {
        h1 { (title) }
        p class="lead" { (who.replace("{app}", app).replace("{user}", user)) }
        p class="hint" { (cx.t("forward.denied_how")) }
        p { a class="button primary wide" href=(sign_in) { (cx.t("forward.other_user")) } }
        p { a class="button wide" href="/" { (cx.t("forward.open_paapeos")) } }
    };
    bare(cx, title, body)
}

/// Asked to go on to an address that `[forward_auth]` does not name.
pub(crate) fn forward_unknown(cx: &Ctx) -> Html {
    let title = cx.t("forward.unknown");
    let body = html! {
        h1 { (title) }
        p class="lead" { (cx.t("forward.unknown_why")) }
        p { a class="button primary wide" href="/" { (cx.t("forward.open_paapeos")) } }
    };
    bare(cx, title, body)
}

/// The browser came back from paapeOS without the cookie of the
/// application's host.
pub(crate) fn forward_cookie(cx: &Ctx, host: &str, again: &str) -> Html {
    let title = cx.t("forward.cookie");
    let (before, after) = cx
        .t("forward.cookie_how")
        .split_once("{host}")
        .unwrap_or_default();
    let body = html! {
        h1 { (title) }
        p class="lead" { (cx.t("forward.cookie_why")) }
        p class="lead" { (before) strong { (host) } (after) }
        p { a class="button primary wide" href=(again) rel="noreferrer" { (cx.t("forward.try_again")) } }
    };
    bare(cx, title, body)
}

/// Signed out of a session opened with the provider: a link to sign out at
/// the provider too (a link, not a redirect, so it is the person's choice).
pub(crate) fn signed_out_sso(cx: &Ctx, provider: &str, url: &str) -> Html {
    let title = cx.t("auth.signed_out");
    let body = html! {
        h1 { (title) }
        p class="lead" { (cx.t("auth.sso_sign_out_hint").replace("{provider}", provider)) }
        p { a class="button wide" href=(url) rel="noreferrer" { (icon("key")) span { (cx.t("auth.sso_sign_out_too").replace("{provider}", provider)) } } }
        p { a class="button primary wide" href="/login" { (cx.t("auth.sign_in")) } }
    };
    bare(cx, title, body)
}

/// "Reads ana's Messages, Photos": what a program approved from a device
/// was granted (ADR 52).
fn reads_of(cx: &Ctx, name: &str, reads: &[Own]) -> String {
    let what: Vec<String> = reads
        .iter()
        .map(|own| cx.t(&format!("own.{}", own.slug())).to_string())
        .collect();
    cx.t("sessions.reads")
        .replace("{person}", paapeos_core::credentials::holder(name))
        .replace("{what}", &what.join(", "))
}

/// The Devices page: the sessions the caller may see, with a button to
/// sign out of this one and to revoke each other one.
pub(crate) fn sessions(cx: &Ctx, auth: &Auth, list: &SessionList) -> Html {
    let title = cx.t("sessions.title");
    let body = html! {
        (page_head(title, None))
        p class="lead" { (cx.t("sessions.lead")) }
        @if auth.has_device_login() {
            p { a class="button" href="/device" { (icon("devices")) span { (cx.t("device.approve_title")) } } }
        }
        @if auth.remembers() {
            p class="note" { (session_terms(cx, auth, "sessions.persistent_terms")) }
        } @else if auth.has_sessions() {
            p class="note" { (session_terms(cx, auth, "auth.memory_terms")) }
        }
        @match &list.sessions {
            Section::NotConfigured => {
                (state_note("state unset", "plug", cx.t("auth.no_sessions"), None))
            },
            Section::Failed(failure) => {
                (state_note("state failed", "alert", cx.t("state.failed"), Some(&failure.message)))
            },
            Section::Ready(sessions) if sessions.is_empty() => {
                (state_note("state empty", "inbox", cx.t("sessions.none"), None))
            },
            Section::Ready(sessions) => {
                section class="shelf" {
                    div class="table-wrap" {
                        table class="stack" {
                            thead { tr {
                                th scope="col" { (cx.t("sessions.device")) }
                                th scope="col" { (cx.t("sessions.who")) }
                                th scope="col" { (cx.t("sessions.last_used")) }
                                th scope="col" { (cx.t("sessions.expires")) }
                                th scope="col" { span class="sr-only" { (cx.t("sessions.actions")) } }
                            } }
                            tbody {
                                @for session in sessions {
                                    tr {
                                        th scope="row" {
                                            @if session.device.is_empty() { (cx.t("sessions.unknown_device")) } @else { (session.device) }
                                            " "
                                            span class="tags" {
                                                @if session.current { span class="tag" { (cx.t("sessions.this_device")) } }
                                                @if session.remember { span class="tag" { (cx.t("sessions.remembered")) } }
                                                @if session.kind == SessionKind::Device { span class="tag" { (cx.t("sessions.program")) } }
                                            }
                                            // Two of the same name are told apart by when each came in.
                                            span class="sub" { (cx.t("sessions.since").replace("{time}", &lately(cx, &session.created_at))) }
                                            @if let Some(from) = &session.approved_from {
                                                span class="sub" { (cx.t("sessions.approved_from").replace("{device}", if from.is_empty() { cx.t("sessions.unknown_device") } else { from })) }
                                            }
                                            @if !session.reads.is_empty() {
                                                span class="sub" { (reads_of(cx, &session.name, &session.reads)) }
                                            }
                                        }
                                        td data-label=(cx.t("sessions.who")) {
                                            (session.name) " · " (cx.t(&format!("role.{}", session.role.slug())))
                                        }
                                        td data-label=(cx.t("sessions.last_used")) { (lately(cx, &session.last_used_at)) }
                                        td data-label=(cx.t("sessions.expires")) { (shortly(cx, &session.expires_at)) }
                                        td class="act" {
                                            @if let Some(csrf) = cx.csrf() {
                                                @if session.current {
                                                    form method="post" action="/logout" class="inline" {
                                                        input type="hidden" name="csrf" value=(csrf);
                                                        button type="submit" class="button small" { (icon("logout")) span { (cx.t("sessions.sign_out_here")) } }
                                                    }
                                                } @else {
                                                    details class="confirm" {
                                                        summary class="button danger small" { (icon("close")) span { (cx.t("sessions.revoke")) } }
                                                        div class="confirm-pop" {
                                                            p class="confirm-title" {
                                                                (cx.t("sessions.revoke_ask")
                                                                    .replace("{name}", &session.name)
                                                                    .replace("{device}", if session.device.is_empty() { cx.t("sessions.unknown_device") } else { &session.device }))
                                                            }
                                                            p class="hint" { (cx.t("sessions.revoke_hint")) }
                                                            form method="post" action="/sessions/revoke" {
                                                                input type="hidden" name="csrf" value=(csrf);
                                                                input type="hidden" name="id" value=(session.id);
                                                                button type="submit" class="button danger wide" { (cx.t("sessions.revoke_yes")) }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            },
        }
    };
    layout_with(cx, title, 0, body)
}

/// What of one's own things a program may read, to tick: nothing is by
/// default (ADR 52).
fn reads_boxes(cx: &Ctx, hint: &str, ticked: &[Own]) -> Html {
    // A box to tick says what ticking it does; a list of devices has the
    // shorter name.
    let reads_key = |own: Own| match own {
        Own::Apps => "own.apps_ask".to_string(),
        _ => format!("own.{}", own.slug()),
    };
    html! {
        fieldset aria-describedby="reads-hint" {
            legend { (cx.t("device.reads")) }
            @for own in Own::ALL {
                div class="remember" {
                    input id=(format!("reads-{}", own.slug())) name=(format!("reads_{}", own.slug())) type="checkbox" value="on" checked[ticked.contains(&own)];
                    label for=(format!("reads-{}", own.slug())) { (cx.t(&reads_key(own))) }
                }
            }
            p id="reads-hint" class="hint" { (cx.t(hint)) }
        }
    }
}

/// The Programs page: the credentials of programs, a form to issue one,
/// and the token of the one just issued, shown this once (ADR 22). It
/// offers only the roles and kinds the person may issue, and what of their
/// own they may grant (ADR 52).
pub(crate) fn credentials(
    cx: &Ctx,
    list: &Result<
        Vec<paapeos_core::credentials::CredentialRecord>,
        paapeos_app::credentials::CredentialError,
    >,
    outcome: &crate::controllers::credentials::Outcome<'_>,
    single_sign_on: bool,
    provider: Option<&(String, ProviderSession)>,
) -> Html {
    use crate::controllers::credentials::Outcome;
    use paapeos_core::credentials::ActorKind;
    let title = cx.t("credentials.title");
    let role = cx
        .caller
        .principal
        .as_ref()
        .map_or(Role::Viewer, |p| p.role);
    let kinds: &[ActorKind] = if role.may_act() {
        &ActorKind::PROGRAMS
    } else {
        &paapeos_app::credentials::OWN_KINDS
    };
    let in_person = cx.caller.kind == Some(ActorKind::Person);
    let sent = match outcome {
        Outcome::NeedsProof(form) => Some(*form),
        _ => None,
    };
    let sent_role = sent.map_or(Role::Viewer.slug(), |form| form.role.as_str());
    let body = html! {
        (page_head(title, None))
        p class="lead" { (cx.t("credentials.lead")) }
        @if single_sign_on {
            p class="note" { (cx.t("credentials.sso_limit")) }
        }
        @match outcome {
            Outcome::Issued(issued) => {
                section class="shelf" {
                    h2 { (cx.t("credentials.issued").replace("{name}", &issued.credential.name)) }
                    p class="note" { (cx.t("credentials.once")) }
                    pre class="secret" { code { (issued.token) } }
                }
            },
            Outcome::Problem(problem) => {
                (state_note("state failed", "alert", cx.t("credentials.failed"), Some(problem)))
            },
            Outcome::NeedsProof(_) => {
                (state_note("state failed", "alert", cx.t("credentials.needs_proof"), None))
            },
            Outcome::None => {},
        }
        @match list {
            Err(error) => {
                (state_note("state failed", "alert", cx.t("credentials.unavailable"), Some(&error.to_string())))
            },
            Ok(all) => {
                @if let Some(csrf) = cx.csrf() {
                    section class="shelf" {
                        h2 { (cx.t("credentials.new")) }
                        form method="post" action="/credentials" class="login approve" {
                            input type="hidden" name="csrf" value=(csrf);
                            label { (cx.t("credentials.name")) input type="text" name="name" required maxlength="64" pattern="[A-Za-z0-9._-]{1,64}" autocomplete="off" value=[sent.map(|form| form.name.as_str())]; }
                            label { (cx.t("credentials.kind"))
                                select name="kind" {
                                    @for kind in kinds {
                                        option value=(kind.slug()) selected[sent.is_some_and(|form| form.kind == kind.slug())] { (cx.t(&format!("kind.{}", kind.slug()))) }
                                    }
                                }
                            }
                            label { (cx.t("credentials.role"))
                                select name="role" {
                                    @for offered in [Role::Member, Role::Viewer, Role::Operator].into_iter().filter(|offered| *offered <= role) {
                                        option value=(offered.slug()) selected[offered.slug() == sent_role] { (cx.t(&format!("role.{}", offered.slug()))) }
                                    }
                                }
                            }
                            label { (cx.t("credentials.days")) input type="number" name="expires_in_days" min="1" max="3650" value=[sent.map(|form| form.expires_in_days.as_str())]; }
                            @if in_person {
                                (reads_boxes(cx, "credentials.reads_hint", &sent.map_or_else(Vec::new, |form| form.reads.reads())))
                            }
                            @if role.may_act() {
                                div class="proof-operator" {
                                    (proof_field(cx, provider, "device.confirm_token", "device.confirm_token_hint"))
                                }
                            }
                            button type="submit" class="button" { (icon("plus")) span { (cx.t("credentials.issue")) } }
                        }
                        @if role.may_act() {
                            (sso_again(cx, provider, "/credentials"))
                        }
                    }
                }
                @if all.is_empty() {
                    (state_note("state empty", "inbox", cx.t("credentials.none"), None))
                } @else {
                    section class="shelf" {
                        div class="table-wrap" {
                            table class="stack" {
                                thead { tr {
                                    th scope="col" { (cx.t("credentials.name")) }
                                    th scope="col" { (cx.t("credentials.kind")) }
                                    th scope="col" { (cx.t("credentials.owner")) }
                                    th scope="col" { (cx.t("sessions.expires")) }
                                    th scope="col" { span class="sr-only" { (cx.t("sessions.actions")) } }
                                } }
                                tbody {
                                    @for record in all {
                                        @let info = record.info();
                                        tr {
                                            th scope="row" {
                                                (info.name) " · " (cx.t(&format!("role.{}", info.role.slug()))) span class="sub" { (info.id.get(..8).unwrap_or_default()) }
                                                @if !info.reads.is_empty() {
                                                    span class="sub" { (reads_of(cx, &info.owner, &info.reads)) }
                                                }
                                            }
                                            td data-label=(cx.t("credentials.kind")) { (cx.t(&format!("kind.{}", info.kind.slug()))) }
                                            td data-label=(cx.t("credentials.owner")) { (info.owner) }
                                            td data-label=(cx.t("sessions.expires")) {
                                                @match &info.expires_at { Some(end) => (format::timestamp(end)), None => (cx.t("credentials.never")) }
                                            }
                                            td class="act" {
                                                @if let Some(csrf) = cx.csrf() {
                                                    form method="post" action="/credentials/revoke" class="inline" {
                                                        input type="hidden" name="csrf" value=(csrf);
                                                        input type="hidden" name="id" value=(info.id);
                                                        button type="submit" class="button danger small" { (icon("close")) span { (cx.t("sessions.revoke")) } }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            },
        }
    };
    layout_with(cx, title, 0, body)
}

/// The Devices page when a revocation could not be carried out.
pub(crate) fn sessions_problem(cx: &Ctx, problem: &str) -> Html {
    let title = cx.t("sessions.title");
    let body = html! {
        (page_head(title, None))
        (state_note("state failed", "alert", cx.t("sessions.revoke_failed"), Some(problem)))
        p { a class="button" href="/sessions" { (icon("devices")) span { (title) } } }
    };
    layout_with(cx, title, 0, body)
}

/// Why the page of a browser signing in from another device shows no code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeviceProblem {
    /// Nothing: no request was made yet.
    None,
    /// A person denied the request.
    Denied,
    /// The request expired, or was already used.
    Expired,
    /// Too many requests from here lately.
    TooMany,
    /// Not available on this server now.
    Unavailable,
}

impl DeviceProblem {
    fn text_key(self) -> Option<&'static str> {
        match self {
            DeviceProblem::None => None,
            DeviceProblem::Denied => Some("device.denied"),
            DeviceProblem::Expired => Some("device.expired"),
            DeviceProblem::TooMany => Some("device.too_many"),
            DeviceProblem::Unavailable => Some("device.unavailable"),
        }
    }
}

/// The page of a browser that wants to sign in from another device, before
/// it has a code: what will happen, and the button that asks for one. Once
/// approved it goes to `next`.
pub(crate) fn device_start(
    cx: &Ctx,
    auth: &Auth,
    problem: DeviceProblem,
    next: &str,
    own_authority: bool,
) -> Html {
    let title = cx.t("device.sign_in_other");
    let body = html! {
        h1 { (title) }
        p class="lead" { (cx.t("device.start_lead")) }
        @if let Some(key) = problem.text_key() {
            p class="notice-inline failed" role="alert" { (icon("alert")) span { (cx.t(key)) } }
        }
        @if auth.has_device_login() {
            (by_another_device(next, cx.t("device.get_code"), true))
        } @else {
            p class="hint" { (cx.t("device.unavailable")) }
        }
        p { a href=(format!("/login?next={}", crate::percent_encode(next))) { (cx.t("device.use_token")) } }
        (warned(cx, own_authority))
    };
    bare(cx, title, body)
}

/// What the waiting page shows.
pub(crate) struct Waiting<'a> {
    /// The user code, in two groups of four.
    pub(crate) user_code: &'a str,
    /// The approval page.
    pub(crate) uri: &'a str,
    /// The QR code of the approval page with the code in it, an SVG image.
    pub(crate) qr: Option<&'a str>,
    /// When the code expires, in unix seconds.
    pub(crate) expires_at: u64,
    /// Seconds before the page looks again.
    pub(crate) refresh: u64,
}

/// The page of a browser waiting to be approved: the code, where to enter
/// it and its QR code, which is for the other device to read: here it leads
/// nowhere. It loads itself again until the request is decided.
pub(crate) fn device_waiting(cx: &Ctx, waiting: &Waiting) -> Html {
    let title = cx.t("device.waiting_title");
    let body = html! {
        h1 { (title) }
        p class="lead" { (cx.t("device.waiting_lead").replace("{uri}", waiting.uri)) }
        p class="user-code" aria-label=(cx.t("device.code_label")) { (waiting.user_code) }
        @if let Some(qr) = waiting.qr {
            div class="qr-link" { (Html::from_already_escaped(qr.into())) }
        }
        p class="hint" { (cx.i18n.count(cx.lang, "device.expires", minutes_left(waiting.expires_at))) }
        p { a class="button wide" href=(crate::auth::DEVICE_LOGIN_PATH) { (icon("refresh")) span { (cx.t("device.check_now")) } } }
        form method="post" action=(crate::auth::DEVICE_LOGIN_PATH) class="login" {
            button type="submit" name="cancel" value="on" class="button wide" { (icon("close")) span { (cx.t("device.cancel")) } }
        }
    };
    bare_with(cx, title, waiting.refresh, body)
}

/// Where the page that trusts the house leads once it is done.
pub(crate) enum After<'a> {
    /// To signing in.
    SignIn,
    /// To the reader's home: they are signed in.
    GoOn(&'a str),
}

/// The page a device trusts the house from (ADR 33), public and with no
/// navigation: why, the steps of the reader's system with one button, the
/// fingerprint to compare, the other systems, and what comes next.
pub(crate) fn trust(
    cx: &Ctx,
    guide: &paapeos_app::screens::security::TrustGuide,
    known: bool,
    after: &After<'_>,
) -> Html {
    let title = cx.t("trust.title");
    let (mine, others) = guide.guides.split_at(usize::from(known));
    let (to, next) = match after {
        After::SignIn => ("/login", cx.t("trust.sign_in")),
        After::GoOn(home) => (*home, cx.t("trust.go_on")),
    };
    let body = html! {
        h1 { (title) }
        @match &guide.fingerprint {
            Err(nothing) => {
                p class="lead" { (nothing) }
            },
            Ok(fingerprint) => {
                p class="lead" { (cx.t("trust.why")) }
                @for guide in mine { (trust_steps(cx, guide, true)) }
                details class="fold" {
                    summary { (cx.t("trust.compare_title")) }
                    p { (cx.t("trust.compare")) }
                    p class="hint" { (cx.t("trust.compare_alone")) }
                    (crate::render::copyable(cx, fingerprint))
                    @if let Some(qr) = crate::qr::svg(&format!("SHA-256 {fingerprint}"), cx.t("trust.compare_title")) {
                        p class="hint" { (cx.t("trust.qr_note")) }
                        div class="qr-link" { (Html::from_already_escaped(qr)) }
                    }
                }
                details class="fold" open[!known] {
                    summary { (cx.t(if known { "trust.others" } else { "trust.choose" })) }
                    @for guide in others { (trust_steps(cx, guide, false)) }
                    p class="hint" { (cx.t("trust.profile")) " " (guide.profile) }
                }
            },
        }
        section class="trust-after" {
            @if guide.fingerprint.is_ok() { h2 { (cx.t("trust.after")) } }
            a class="button wide" href=(to) { (icon("key")) span { (next) } }
        }
    };
    bare(cx, title, body)
}

/// The numbered steps of one system; `main` for the reader's own, whose
/// download is the button of the page.
fn trust_steps(cx: &Ctx, guide: &paapeos_app::screens::security::Guide, main: bool) -> Html {
    use paapeos_app::screens::security::Step;
    let steps: Vec<Html> = guide
        .steps
        .iter()
        .map(|step| match step {
            Step::Download { label, url } => html! {
                a class=(if main { "button primary wide" } else { "button wide" }) href=(url) {
                    (icon("download")) span { (label) }
                }
            },
            Step::Do(text) => html! { p { (text) } },
            Step::Run(command) => crate::render::copyable(cx, command),
        })
        .collect();
    html! {
        section class="trust-system" {
            h2 { (guide.name) }
            (enrol_steps(&steps))
        }
    }
}

/// What the page an invitation's link opens shows.
pub(crate) enum EnrolView {
    /// The button that redeems the invitation in the link's fragment.
    Offer,
    /// The invitation is unknown, spent or expired.
    Gone,
    /// This browser is signed in already; `from_browser` on a device that
    /// installs paapeOS from its browser.
    SignedIn {
        /// Whether to show those steps.
        from_browser: bool,
    },
    /// No application for this ticket: it is not live, or none is kept.
    NoApplication,
    /// Too many tries at the application from this address.
    Busy,
    /// Invitations cannot be read now.
    Unavailable,
}

/// The Android application's package: the only one the page of an invitation
/// hands it to.
const ANDROID_PACKAGE: &str = "org.paapeos.android";

/// Hands the invitation to the application: the script shows it on Android,
/// over HTTPS, while it holds the ticket.
fn enrol_in_application(cx: &Ctx, class: &str) -> Html {
    html! {
        div data-enrol-app=(ANDROID_PACKAGE) hidden {
            a class=(class) { (cx.t("device.enrol_app")) }
        }
    }
}

/// One Android file to download with the invitation. A form, because its
/// ticket goes in a body and never in an address.
fn enrol_download(platform: &str, button: &Html) -> Html {
    html! {
        form method="post" action=(crate::controllers::device::ENROL_APP_PATH) autocomplete="off" {
            input type="hidden" name="ticket" value="";
            input type="hidden" name="platform" value=(platform);
            (button)
        }
    }
}

/// The numbered steps of the page.
fn enrol_steps(steps: &[Html]) -> Html {
    html! {
        ol class="steps" {
            @for (at, step) in steps.iter().enumerate() {
                li { span class="step" aria-hidden="true" { (at + 1) } div { (step) } }
            }
        }
    }
}

/// How an iPhone installs paapeOS: from its browser.
fn enrol_apple(cx: &Ctx) -> Html {
    let step = |key: &str| html! { p { (cx.t(key)) } };
    enrol_steps(&[
        step("programs.apple.1"),
        step("programs.apple.2"),
        step("programs.apple.3"),
    ])
}

/// The button that signs this browser in, which spends the invitation. It
/// is the filled one unless the page has another.
fn enrol_browser(cx: &Ctx, filled: bool) -> Html {
    html! {
        form method="post" action=(crate::controllers::device::ENROL_PATH) autocomplete="off" data-enrol="" {
            input type="hidden" name="ticket" value="";
            button type="submit" class=(if filled { "button primary" } else { "button" }) disabled {
                (cx.t("device.enrol_button"))
            }
        }
    }
}

/// What an invitation offers: on Android the application first, to get it
/// and then to open it; on an iPhone its three steps; and the browser. The
/// script shows the part of the device it runs on.
fn enrol_offer(cx: &Ctx) -> Html {
    let get = html! {
        button type="submit" class="button primary" disabled { (icon("download")) span { (cx.t("device.enrol_get")) } }
    };
    let other = html! {
        button type="submit" class="other" disabled { (cx.t("device.enrol_get_other")) }
    };
    html! {
        div data-enrol-live="" {
            h1 data-enrol-phone=(cx.t("device.enrol_title_phone")) { (cx.t("device.enrol_title")) }
            p class="lead" data-enrol-left=(cx.t("device.enrol_left")) data-enrol-left-one=(cx.t("device.enrol_left_one")) {
                (cx.t("device.enrol_lead"))
            }
            div data-enrol-get="" hidden {
                (enrol_download("android-arm64", &get))
                (enrol_steps(&[
                    html! {
                        p { (cx.t("device.enrol_get_step1")) }
                        (enrol_download("android-x86_64", &other))
                    },
                    html! {
                        p { (cx.t("device.enrol_get_step2")) }
                        (enrol_in_application(cx, "button"))
                    },
                ]))
            }
            div data-enrol-apple="" hidden {
                p { (cx.t("programs.apple_note")) }
                (enrol_apple(cx))
            }
            p class="or-line" data-enrol-or="" hidden { (cx.t("device.enrol_or")) }
            (enrol_browser(cx, true))
            div data-enrol-missing="" {
                p class="lead" { (cx.t("device.enrol_missing")) }
                a class="button" href=(crate::auth::DEVICE_LOGIN_PATH) { (cx.t("device.sign_in_other")) }
            }
        }
        div data-enrol-over="" role="status" hidden { (enrol_over(cx)) }
    }
}

/// The invitation is no longer good, and what to do.
fn enrol_over(cx: &Ctx) -> Html {
    html! {
        h1 { (cx.t("device.enrol_over_title")) }
        p class="lead" { (cx.t("device.enrol_over")) }
        // Outside what the script turns on and off with the ticket.
        a class="button" href=(crate::auth::DEVICE_LOGIN_PATH) { (cx.t("device.sign_in_other")) }
    }
}

/// The page of an invitation: it asks before signing this browser in. It
/// is the same for every invitation: the ticket is in the link's fragment,
/// which the server never sees, and the page never says what this house is
/// called or keeps. `pwa.js` copies the ticket into the forms' hidden fields,
/// takes it off the address, keeps it in this tab for the ten minutes it
/// lasts and enables the buttons; without the script, or without a ticket,
/// they stay off and a hint says why. On Android the script also shows the
/// steps that download the application and open it. `picture` says whether
/// the server has the shell's wallpaper to draw on top.
pub(crate) fn device_enrol(cx: &Ctx, view: &EnrolView, picture: bool, own_authority: bool) -> Html {
    // What the script does with the ticket this tab holds: `gone` drops it.
    let state = if matches!(view, EnrolView::Gone) {
        "gone"
    } else {
        "held"
    };
    // Under what went wrong, the browser is still there for a ticket that is
    // good; the script takes it away when the tab holds none.
    let still = html! {
        div data-enrol-again="" {
            p class="or-line" { (cx.t("device.enrol_still")) }
            (enrol_browser(cx, false))
        }
    };
    let body = match view {
        EnrolView::Offer => enrol_offer(cx),
        EnrolView::NoApplication => html! {
            h1 { (cx.t("device.enrol_get_refused_title")) }
            p role="alert" { (cx.t("device.enrol_get_refused")) }
            p class="lead" { (cx.t("device.enrol_over")) }
            a class="button primary" href=(concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest")) target="_blank" rel="noopener noreferrer" {
                (icon("outside")) span { (cx.t("device.enrol_get_releases")) }
            }
            (still)
        },
        EnrolView::Busy => html! {
            h1 { (cx.t("device.enrol_get_refused_title")) }
            p role="alert" { (cx.t("device.enrol_get_busy")) }
            (still)
        },
        EnrolView::Gone => html! {
            div data-enrol-over="" role="alert" { (enrol_over(cx)) }
        },
        EnrolView::SignedIn { from_browser } => html! {
            h1 { (cx.t("device.enrol_signed_in")) }
            (enrol_in_application(cx, "button primary"))
            @if *from_browser {
                p { (cx.t("programs.apple_note")) }
                (enrol_apple(cx))
            }
            a class="button" href="/get" { (cx.t("device.enrol_see_applications")) }
        },
        EnrolView::Unavailable => html! {
            h1 { (cx.t("device.enrol_title")) }
            p role="alert" { (cx.t("device.unavailable")) }
            (still)
        },
    };
    let content = html! {
        main id="main" class="invitation" {
            @if picture { div class="invitation-picture" {} }
            div class="enrolment" data-enrolment=(state) data-enrolment-path=(crate::controllers::device::ENROL_PATH) {
                p class="wordmark" { "paapeOS" }
                (body)
                (warned(cx, own_authority))
            }
        }
    };
    // Whoever opens it is not in the house yet: not even its name is told.
    let cx = &Ctx {
        title: "paapeOS",
        ..*cx
    };
    let heading = cx.t("device.enrol_title");
    document(cx, heading, 0, "invitation-page", &content)
}

/// What stands for the token in the line of the phone's page until its
/// script puts the one of the address there.
pub(crate) const TOKEN_PLACEHOLDER: &str = "<token>";

/// What the page that enrols a phone shows.
pub(crate) struct PhoneView<'a> {
    /// The line for the terminal app, with [`TOKEN_PLACEHOLDER`].
    pub(crate) line: &'a str,
    /// The server has no install script: the agent is unpacked by hand.
    pub(crate) by_hand: bool,
    /// The line reaches the server without TLS.
    pub(crate) plain_http: bool,
}

/// The page a phone's enrolment code opens. It is the same for everyone:
/// the token is in the address's fragment, which the server never sees.
/// `pwa.js` puts it into the line and enables the copy button.
pub(crate) fn pool_phone(cx: &Ctx, view: &PhoneView<'_>) -> Html {
    let title = cx.t("pool.phone_title");
    let apps = [
        ("Termux", "https://f-droid.org/packages/com.termux/"),
        (
            "Termux:Boot",
            "https://f-droid.org/packages/com.termux.boot/",
        ),
        ("Termux:API", "https://f-droid.org/packages/com.termux.api/"),
    ];
    let body = html! {
        h1 { (title) }
        p class="lead" { (cx.t("pool.phone_lead")) }
        p { (cx.t("pool.phone_apps")) }
        ul {
            @for (name, address) in apps {
                // Beside this page: its token is gone from the address, so
                // coming back to it would find none.
                li { a href=(address) target="_blank" rel="noopener noreferrer" { (name) } }
            }
        }
        p { (cx.t("pool.phone_package")) }
        div class="code-box" { pre { code { "pkg install termux-api" } } }
        p { (cx.t(if view.by_hand { "pool.phone_by_hand" } else { "pool.phone_paste" })) }
        div class="code-box" data-phone="" {
            pre { code { (view.line) } }
            button type="button" class="button primary wide copy" data-copy data-done=(cx.t("copy.done")) disabled hidden {
                (icon("copy")) span aria-live="polite" { (cx.t("copy.label")) }
            }
        }
        p class="hint" data-phone-missing="" { (cx.t("pool.phone_missing")) }
        @if view.plain_http {
            p class="notice-inline failed" role="alert" { (icon("alert")) span { (cx.t("pool.install_http")) } }
        }
        p class="hint" { (cx.t("pool.phone_after")) }
    };
    bare(cx, title, body)
}

/// What the approval page shows.
pub(crate) enum ApproveView<'a> {
    /// The field to enter a code, filled with `code`.
    Enter {
        /// What to fill the field with.
        code: &'a str,
        /// The person the device will be let in for (ADR 44), when not
        /// the approver.
        person: Option<&'a str>,
    },
    /// No request waits with `code`.
    NotFound {
        /// The code that was entered.
        code: &'a str,
        /// Whom the device was to be let in for, as in `Enter`.
        person: Option<&'a str>,
    },
    /// What asks, and the form to approve or deny it.
    Confirm {
        /// The request.
        waiting: WaitingDevice,
        /// The house authority's fingerprint, for the new device to compare
        /// with what its Trust page shows (ADR 33).
        house: Option<String>,
        /// Who decides, with the role their session acts with.
        approver: Principal,
        /// The person the device is let in for, with their role, when it
        /// is not the approver (ADR 44).
        person: Option<Principal>,
        /// Whether the caller can send the form: a browser session.
        may_decide: bool,
        /// Whether a browser it approves can be remembered: sessions
        /// survive a restart.
        remembers: bool,
        /// When the approver's session was opened with the provider: its
        /// name, and that session. Granting operator then needs a fresh
        /// sign-in there instead of a token.
        provider: Option<(String, ProviderSession)>,
        /// What was sent and not accepted, to be sent again.
        refused: Option<Box<Refused>>,
    },
    /// The decision was recorded.
    Done {
        /// The code of the request approved, or none for one denied.
        approved: Option<&'a str>,
    },
    /// Something went wrong: what, in the reader's language, and the page
    /// to go on from.
    Problem(String, String),
}

/// An approval that was refused: the form is drawn again with it.
pub(crate) struct Refused {
    /// The text key that says why.
    pub(crate) why: &'static str,
    /// The role that was chosen.
    pub(crate) role: Role,
    /// The name that was typed for the program.
    pub(crate) name: String,
    /// Whether the device was to be remembered.
    pub(crate) remember: bool,
    /// What the program was to read.
    pub(crate) reads: Vec<Own>,
}

/// The whole minutes until `then`, the one under way included.
fn minutes_left(then: u64) -> u64 {
    then.saturating_sub(time::now_unix()).div_ceil(60)
}

/// How long ago `then` was, for a person to judge whether it is just now.
fn ago(cx: &Ctx, then: u64) -> String {
    match time::now_unix().saturating_sub(then) / 60 {
        0 => cx.t("device.just_now").to_string(),
        minutes => cx.i18n.count(cx.lang, "device.minutes_ago", minutes),
    }
}

/// `at`, an RFC 3339 time gone by, as how long ago it was: nobody has to
/// know how far their clock is from UTC.
fn lately(cx: &Ctx, at: &str) -> String {
    let Some(then) = time::unix(at) else {
        return format::timestamp(at);
    };
    match time::now_unix().saturating_sub(then) {
        gone @ 3600.. => cx.t("time.ago").replace("{time}", &roughly(cx, gone)),
        _ => ago(cx, then),
    }
}

/// `at`, an RFC 3339 time to come, as how long is left until then.
fn shortly(cx: &Ctx, at: &str) -> String {
    let Some(then) = time::unix(at) else {
        return format::timestamp(at);
    };
    let left = then.saturating_sub(time::now_unix());
    cx.t("time.in").replace("{time}", &roughly(cx, left))
}

/// `seconds` in hours up to two days, then in days.
fn roughly(cx: &Ctx, seconds: u64) -> String {
    let unit = if seconds < 2 * 86_400 { 3600 } else { 86_400 };
    let units = ((seconds + unit / 2) / unit).max(1);
    duration(cx, Duration::from_secs(units * unit))
}

/// The roles `approver` may grant, the lowest first.
fn grantable(approver: &Principal) -> Vec<Role> {
    [Role::Member, Role::Viewer, Role::Operator]
        .into_iter()
        .filter(|role| *role <= approver.role)
        .collect()
}

fn enter_code(cx: &Ctx, code: &str, person: Option<&str>) -> Html {
    html! {
        form method="get" action="/device" class="login approve" {
            @if let Some(person) = person {
                input type="hidden" name="for" value=(person);
                p class="hint" { (cx.t("device.for_person").replace("{person}", person)) }
            }
            label for="code" { (cx.t("device.enter_code")) }
            input id="code" name="code" type="text" required autocomplete="off" autocapitalize="characters"
                spellcheck="false" inputmode="text" maxlength="12" value=(code) placeholder="BCDF-GHJK";
            button type="submit" class="button primary" { (icon("check")) span { (cx.t("device.continue")) } }
        }
    }
}

/// The page where a signed-in person approves a new device.
pub(crate) fn device_approve(cx: &Ctx, view: &ApproveView) -> Html {
    let title = cx.t("device.approve_title");
    let body = html! {
        (page_head(title, None))
        @match view {
            ApproveView::Enter { code, person } => {
                p class="lead" { (cx.t("device.approve_lead")) }
                (enter_code(cx, code, *person))
            },
            ApproveView::NotFound { code, person } => {
                (state_note("state failed", "alert", cx.t("device.not_found"), None))
                (enter_code(cx, code, *person))
            },
            ApproveView::Problem(why, back) => {
                (state_note("state failed", "alert", why, None))
                p { a class="button" href=(back) { (icon("refresh")) span { (cx.t("device.continue")) } } }
            },
            ApproveView::Done { approved } => {
                @if let Some(code) = approved {
                    (state_note("state good", "check", cx.t("device.approved"), None))
                    @if let Some(csrf) = cx.csrf() {
                        form method="post" action="/device" class="login approve" {
                            input type="hidden" name="csrf" value=(csrf);
                            input type="hidden" name="code" value=(code);
                            input type="hidden" name="undo" value="on";
                            p class="hint" { (cx.t("device.take_back_hint")) }
                            button type="submit" name="decision" value="deny" class="button" { (icon("close")) span { (cx.t("device.take_back")) } }
                        }
                    }
                } @else {
                    (state_note("state empty", "close", cx.t("device.denied_here"), None))
                }
                p { a class="button" href="/sessions" { (icon("devices")) span { (cx.t("sessions.title")) } } }
            },
            ApproveView::Confirm { waiting, house, approver, person, may_decide, remembers, provider, refused } => {
                @let roles = grantable(approver);
                @let chosen = refused.as_ref().map_or(Role::Viewer, |sent| sent.role);
                @if let Some(sent) = refused {
                    (state_note(
                        "state failed",
                        "alert",
                        &cx.t(sent.why)
                            .replace("{person}", person.as_ref().map_or("", |p| p.name.as_str()))
                            .replace("{provider}", provider.as_ref().map_or("", |(name, _)| name.as_str())),
                        None,
                    ))
                }
                p class="lead" {
                    @match person {
                        Some(person) => { (cx.t("device.confirm_lead_person").replace("{person}", &person.name)) },
                        None => { (cx.t("device.confirm_lead")) },
                    }
                }
                section class="shelf" {
                    dl class="approve-facts" {
                        dt { (cx.t("device.code_label")) }
                        dd { span class="user-code small" { (waiting.user_code) } }
                        dt { (cx.t("device.what")) }
                        dd {
                            @if waiting.device.is_empty() { (cx.t("sessions.unknown_device")) } @else { (waiting.device) }
                            " · "
                            (cx.t(match waiting.kind { SessionKind::Device => "device.kind.device", _ => "device.kind.browser" }))
                        }
                        dt { (cx.t("device.from")) }
                        dd { @if waiting.from.is_empty() { "—" } @else { (waiting.from) } }
                        dt { (cx.t("device.requested")) }
                        dd { (ago(cx, waiting.requested_at)) }
                        dt { (cx.t("device.grant")) }
                        dd {
                            @match person {
                                Some(person) => { (person.name) " · " (cx.t(&format!("role.{}", person.role.slug()))) },
                                None => { (approver.name) },
                            }
                        }
                    }
                    @if let Some(house) = house {
                        details class="fold" {
                            summary { (cx.t("device.house_fingerprint")) }
                            p class="hint" { (cx.t("device.house_compare")) }
                            code class="fingerprint" { (house) }
                        }
                    }
                }
                @if *may_decide {
                    @if let Some(csrf) = cx.csrf() {
                        form method="post" action="/device" class="login approve" {
                            input type="hidden" name="csrf" value=(csrf);
                            input type="hidden" name="code" value=(waiting.user_code);
                            @if let Some(person) = person {
                                input type="hidden" name="person" value=(person.name);
                                input type="hidden" name="role" value=(person.role.slug());
                                p class="hint" { (cx.t("device.for_person").replace("{person}", &person.name)) }
                            } @else if let [only] = roles.as_slice() {
                                // Nothing to choose.
                                input type="hidden" name="role" value=(only.slug());
                            } @else {
                                label for="role" { (cx.t("device.role")) }
                                select id="role" name="role" aria-describedby="role-hint" {
                                    @for role in &roles {
                                        option value=(role.slug()) selected[*role == chosen] { (cx.t(&format!("role.{}", role.slug()))) }
                                    }
                                }
                                p id="role-hint" class="hint" {
                                    @for role in &roles { (cx.t(&format!("device.role_hint.{}", role.slug()))) " " }
                                }
                            }
                            @if waiting.kind == SessionKind::Device && person.is_none() {
                                label for="program" { (cx.t("device.program_name")) }
                                input id="program" name="name" type="text" maxlength="64" pattern="[A-Za-z0-9._-]{1,64}" autocomplete="off" aria-describedby="program-hint"
                                    value=[refused.as_ref().map(|sent| sent.name.as_str())];
                                p id="program-hint" class="hint" { (cx.t("device.program_name_hint").replace("{approver}", &approver.name)) }
                                (reads_boxes(cx, "device.reads_hint", refused.as_ref().map_or(&[], |sent| sent.reads.as_slice())))
                            }
                            // Letting somebody else in asks for the proof
                            // whatever their role; for oneself, only operator
                            // does, and the style shows it when it is chosen.
                            @if person.is_some() {
                                (proof_field(cx, provider.as_ref(), "device.invite_token", "device.person_token_hint"))
                            } @else if approver.role.may_act() {
                                div class="proof-operator" {
                                    (proof_field(cx, provider.as_ref(), "device.confirm_token", "device.confirm_token_hint"))
                                }
                            }
                            @if *remembers && waiting.kind == SessionKind::Browser {
                                div class="remember" {
                                    input id="remember" name="remember" type="checkbox" value="on" aria-describedby="remember-hint"
                                        checked[refused.as_ref().is_some_and(|sent| sent.remember)];
                                    label for="remember" { (cx.t("device.remember")) }
                                }
                                p id="remember-hint" class="hint" { (cx.t("device.remember_hint")) }
                            }
                            div class="decide" {
                                button type="submit" name="decision" value="approve" class="button primary" { (icon("check")) span { (cx.t("device.approve")) } }
                                button type="submit" name="decision" value="deny" class="button danger" { (icon("close")) span { (cx.t("device.deny")) } }
                            }
                        }
                        @if approver.role.may_act() {
                            (sso_again(cx, provider.as_ref(), &crate::controllers::device::approve_path(
                                &waiting.user_code,
                                person.as_ref().map(|p| p.name.as_str()),
                            )))
                        }
                    }
                } @else {
                    p class="note" { (cx.t("device.no_session")) }
                }
            },
        }
    };
    layout_with(cx, title, 0, body)
}

/// The approver's own proof: nothing to type after a fresh sign-in at the
/// provider, their token otherwise. Where the provider cannot confirm one,
/// that is said, and only a token of theirs is taken.
fn proof_field(
    cx: &Ctx,
    provider: Option<&(String, ProviderSession)>,
    label: &str,
    hint: &str,
) -> Html {
    html! {
        @match provider {
            Some((name, session)) if session.fresh => {
                p class="hint" { (cx.t("device.sso_fresh").replace("{provider}", name)) }
            },
            Some((name, session)) if session.proof.is_none() => {
                p id="token-hint" class="hint" { (cx.t("device.sso_no_proof").replace("{provider}", name)) }
                @if session.token {
                    label for="token" { (cx.t(label)) }
                    input id="token" name="token" type="password" autocomplete="current-password" aria-describedby="token-hint";
                }
            },
            Some(_) => {},
            None => {
                label for="token" { (cx.t(label)) }
                input id="token" name="token" type="password" autocomplete="current-password" aria-describedby="token-hint";
                p id="token-hint" class="hint" { (cx.t(hint)) }
            },
        }
    }
}

/// For a session of the provider that is not fresh: the button that signs
/// in there again and comes back to `next`. A form of its own (forms do
/// not nest): the provider asks for the password again, or for the account
/// where the owner takes that as the proof. No button where the provider
/// cannot confirm anything.
fn sso_again(cx: &Ctx, provider: Option<&(String, ProviderSession)>, next: &str) -> Html {
    html! {
        @if let Some((name, session, proof)) = provider.and_then(|(name, session)| Some((name, session, session.proof?))) {
            @let (hint, label) = match proof {
                Confirm::Authentication => ("device.sso_again_hint", "device.sso_again"),
                Confirm::Session => ("device.sso_confirm_hint", "device.sso_confirm"),
            };
            @if !session.fresh {
                form method="post" action="/login/sso" class="login" {
                    input type="hidden" name="next" value=(next);
                    input type="hidden" name="fresh" value="on";
                    @if session.remember {
                        input type="hidden" name="remember" value="on";
                    }
                    p class="hint" { (cx.t(hint).replace("{provider}", name)) }
                    button type="submit" class="button" { (icon("key")) span { (cx.t(label).replace("{provider}", name)) } }
                }
            }
        }
    }
}

/// What the page that invites a person's device shows (ADR 44).
pub(crate) enum InviteView<'a> {
    /// The operator's proof and the button.
    Ask {
        /// Whom the device will sign in as, with their role.
        person: &'a Principal,
        /// The approver's provider session, as on the approval page.
        provider: Option<(String, ProviderSession)>,
        /// Whether the caller can send the form: a browser session.
        may_invite: bool,
        /// The proof sent before was not accepted.
        refused: bool,
    },
    /// The invitation, shown this once: its link and QR code.
    Made {
        /// Whom the device will sign in as.
        person: &'a str,
        /// The link, with the ticket in its fragment.
        link: String,
        /// When it stops working, in unix seconds.
        expires_at: u64,
        /// Where a new device learns to trust the house's certificate, when
        /// the house has an authority of its own: it warns first.
        trust: Option<String>,
    },
    /// Something is wrong: the text key that says what.
    Problem(&'static str),
    /// Too many attempts: how long until the next one.
    TooMany(Duration),
}

/// What tells somebody past a limit how long to wait.
pub(crate) fn wait_text(cx: &Ctx, retry_after: Duration) -> String {
    let seconds = retry_after.as_secs().max(1).to_string();
    cx.t("device.lookup_too_many")
        .replace("{seconds}", &seconds)
}

/// The page where an operator invites a person's device by QR code.
pub(crate) fn device_invite(cx: &Ctx, view: &InviteView) -> Html {
    let title = cx.t("device.invite_title");
    let body = html! {
        (page_head(title, None))
        @match view {
            InviteView::Ask { person, provider, may_invite, refused } => {
                p class="lead" {
                    (cx.t("device.invite_lead")
                        .replace("{role}", cx.t(&format!("role.{}", person.role.slug())))
                        .replace("{person}", &person.name))
                }
                @if *refused {
                    (state_note("state failed", "alert", cx.t("device.invite_proof"), None))
                }
                @if !*may_invite {
                    p class="note" { (cx.t("device.no_session")) }
                } @else if let Some(csrf) = cx.csrf() {
                    @if provider.as_ref().is_none_or(|(_, session)| session.fresh || (session.proof.is_none() && session.token)) {
                        form method="post" action=(crate::controllers::device::INVITE_PATH) class="login approve" {
                            input type="hidden" name="csrf" value=(csrf);
                            input type="hidden" name="person" value=(person.name);
                            (proof_field(cx, provider.as_ref(), "device.invite_token", "device.invite_token_hint"))
                            button type="submit" class="button primary" { (icon("devices")) span { (cx.t("device.invite_make")) } }
                        }
                    } @else {
                        (proof_field(cx, provider.as_ref(), "device.invite_token", "device.invite_token_hint"))
                    }
                    (sso_again(cx, provider.as_ref(), &format!(
                        "{}?for={}",
                        crate::controllers::device::INVITE_PATH,
                        person.name
                    )))
                }
            },
            InviteView::Made { person, link, expires_at, trust } => {
                (crate::render::block(cx, &Block::Secret {
                    title: cx.t("device.invite_scan").replace("{person}", person),
                    note: cx.t("device.invite_note")
                        .replace("{person}", person)
                        .replace("{minutes}", &minutes_left(*expires_at).to_string()),
                    text: link.clone(),
                    qr: true,
                }))
                @if let Some(trust) = trust {
                    p class="note" { (cx.t("trust.warned_invite").replace("{url}", trust)) }
                }
            },
            InviteView::Problem(key) => {
                (state_note("state failed", "alert", cx.t(key), None))
            },
            InviteView::TooMany(retry_after) => {
                (state_note("state failed", "alert", &wait_text(cx, *retry_after), None))
            },
        }
    };
    layout_with(cx, title, 0, body)
}

/// A state box with an icon, a line and an optional detail.
fn state_note(class: &str, symbol: &str, text: &str, detail: Option<&str>) -> Html {
    html! {
        section class="shelf" {
            div class=(class) role=[(class == "state failed").then_some("alert")] {
                span class="state-icon" { (icon(symbol)) }
                div class="state-body" {
                    p class="state-title" { (text) }
                    @if let Some(detail) = detail { p { (detail) } }
                }
            }
        }
    }
}

/// What a page shows while its data takes longer than the request's time
/// limit: the load goes on in the background, and the page asks again.
pub(crate) fn loading(cx: &Ctx, heading: &str) -> Html {
    let body = html! {
        (page_head(heading, cx.active))
        section class="shelf" aria-busy="true" {
            div class="state loading" role="status" {
                span class="spinner" aria-hidden="true" {}
                div {
                    p class="state-title" { (cx.t("loading.title")) }
                    p { (cx.t("loading.text")) }
                    p { a class="button" href="" { (icon("refresh")) span { (cx.t("loading.reload")) } } }
                }
            }
            div class="grid skeletons" aria-hidden="true" {
                @for _ in 0..3 { div class="skeleton" {} }
            }
        }
    };
    layout_with(cx, heading, LOADING_RETRY_SECONDS, body)
}

/// The page for an address that leads nowhere.
pub(crate) fn not_found(cx: &Ctx) -> Html {
    let title = cx.t("notfound.title");
    let body = html! {
        section class="shelf" {
            div class="state lost" {
                span class="state-icon" { (icon("compass")) }
                div {
                    p class="eyebrow" { "404" }
                    h1 { (title) }
                    p { (cx.t("notfound.text")) }
                    p { a class="button primary" href="/" { (module_icon(Module::Overview)) span { (cx.t("notfound.home")) } } }
                }
            }
        }
    };
    layout_with(cx, title, 0, body)
}

/// What the service worker shows when the server cannot be reached.
pub(crate) fn offline(cx: &Ctx) -> Html {
    let title = cx.t("offline.title");
    let body = html! {
        div class="state-icon big" { (icon("offline")) }
        h1 { (title) }
        p class="lead" { (cx.t("offline.text")) }
        a class="button primary wide" href="/" { (icon("refresh")) span { (cx.t("offline.retry")) } }
    };
    bare(cx, title, body)
}

/// How full something is, in three bands.
fn load_class(percent: f64) -> &'static str {
    if percent >= 90.0 {
        "high"
    } else if percent >= 75.0 {
        "medium"
    } else {
        "low"
    }
}

/// A bar as SVG: its length is an attribute, not a style.
fn bar(percent: f64) -> Html {
    let width = format!("{:.1}", percent.clamp(0.0, 100.0));
    html! {
        svg class=(format!("bar {}", load_class(percent))) viewBox="0 0 100 8" preserveAspectRatio="none"
            aria-hidden="true" focusable="false" {
            rect class="track" width="100" height="8" {}
            rect class="fill" width=(width) height="8" {}
        }
    }
}

/// The value as text, with the band in words when it is not low, so colour
/// is never the only sign.
fn meter_value(cx: &Ctx, percent: f64) -> Html {
    let band = load_class(percent);
    html! {
        span class="meter-value" {
            (format::percent(percent))
            @if band != "low" {
                " " span class=(format!("band {band}")) { (cx.t(&format!("meter.{band}"))) }
            }
        }
    }
}

pub(crate) fn meter(cx: &Ctx, label: &str, percent: Option<f64>) -> Html {
    html! {
        div class="meter" {
            div class="meter-head" {
                span { (label) }
                @match percent {
                    Some(value) => { (meter_value(cx, value)) },
                    None => { span class="meter-value" { "–" } },
                }
            }
            @if let Some(value) = percent { (bar(value)) }
        }
    }
}

/// How much of something was done, with its label: a bar of one colour,
/// since the end is no alarm.
pub(crate) fn progress(label: &str, percent: Option<f64>) -> Html {
    let width = format!("{:.1}", percent.unwrap_or(0.0).clamp(0.0, 100.0));
    html! {
        div class="meter" {
            div class="meter-head" { span { (label) } }
            svg class="bar" viewBox="0 0 100 8" preserveAspectRatio="none"
                aria-hidden="true" focusable="false" {
                rect class="track" width="100" height="8" {}
                rect class="fill" width=(width) height="8" {}
            }
        }
    }
}

/// A meter for a table cell: the column header already names it, and the
/// bar is hidden from screen readers, which read the value once.
pub(crate) fn usage_bar(cx: &Ctx, percent: Option<f64>) -> Html {
    html! {
        @match percent {
            Some(value) => {
                div class="usage" { (bar(value)) (meter_value(cx, value)) }
            },
            None => { "–" },
        }
    }
}

const SPARK_WIDTH: f64 = 120.0;
const SPARK_HEIGHT: f64 = 28.0;
const SPARK_PAD: f64 = 3.0;

/// The `points` attribute of each unbroken run of known values.
fn spark_runs(points: &[Option<f64>]) -> Vec<String> {
    let step = if points.len() > 1 {
        // A few dozen points: exact in an f64.
        #[allow(clippy::cast_precision_loss)]
        let gaps = (points.len() - 1) as f64;
        SPARK_WIDTH / gaps
    } else {
        0.0
    };
    let mut runs = Vec::new();
    let mut run = String::new();
    for (index, point) in points.iter().enumerate() {
        match point.filter(|value| value.is_finite()) {
            Some(value) => {
                #[allow(clippy::cast_precision_loss)]
                let x = index as f64 * step;
                let y =
                    SPARK_PAD + (1.0 - value.clamp(0.0, 1.0)) * (SPARK_HEIGHT - 2.0 * SPARK_PAD);
                if !run.is_empty() {
                    run.push(' ');
                }
                let _ = write!(run, "{x:.1},{y:.1}");
            }
            None => {
                if !run.is_empty() {
                    runs.push(std::mem::take(&mut run));
                }
            }
        }
    }
    if !run.is_empty() {
        runs.push(run);
    }
    runs
}

/// Values from 0 to 1 over time as a small line, drawn on the server. The
/// label names it for screen readers and shows as a tooltip.
pub(crate) fn sparkline(points: &[Option<f64>], label: &str) -> Html {
    let last = points.iter().rev().flatten().next().copied();
    let class = match last {
        Some(value) if value >= 1.0 => "spark up",
        Some(value) if value > 0.0 => "spark degraded",
        Some(_) => "spark down",
        None => "spark",
    };
    let runs = spark_runs(points);
    html! {
        svg class=(class) role="img" viewBox=(format!("0 0 {SPARK_WIDTH} {SPARK_HEIGHT}"))
            width="120" height="28" preserveAspectRatio="none" focusable="false" {
            title { (label) }
            line class="baseline" x1="0" y1=(SPARK_HEIGHT - SPARK_PAD) x2=(SPARK_WIDTH) y2=(SPARK_HEIGHT - SPARK_PAD) {}
            @for run in &runs {
                @if run.contains(' ') {
                    polyline points=(run) {}
                } @else {
                    // A single point: a dot, since a line needs two.
                    @let (x, y) = run.split_once(',').unwrap_or(("0", "0"));
                    circle cx=(x) cy=(y) r="1.8" {}
                }
            }
        }
    }
}

/// The poster's colour: one of 24 hues, chosen by the name so it never
/// changes. A class, since the policy allows no inline style.
pub(crate) fn hue_class(name: &str) -> String {
    let hue = name.bytes().fold(7u32, |acc, byte| {
        acc.wrapping_mul(31).wrapping_add(u32::from(byte))
    }) % 360;
    format!("hue-{}", hue / 15)
}

pub(crate) fn monogram(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .take(2)
        .enumerate()
        .map(|(index, c)| {
            if index == 0 {
                c.to_uppercase().collect::<String>()
            } else {
                c.to_lowercase().collect::<String>()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monograms_use_the_first_two_letters() {
        assert_eq!(monogram("grafana"), "Gr");
        assert_eq!(monogram("git.example.test"), "Gi");
        assert_eq!(monogram("Q"), "Q");
    }

    #[test]
    fn hues_are_stable_and_one_of_24() {
        assert_eq!(hue_class("plex"), hue_class("plex"));
        for name in ["a", "anything at all", "zz", ""] {
            let n: u32 = hue_class(name).trim_start_matches("hue-").parse().unwrap();
            assert!(n < 24);
        }
    }

    #[test]
    fn load_is_coloured_by_how_full_it_is() {
        assert_eq!(load_class(10.0), "low");
        assert_eq!(load_class(80.0), "medium");
        assert_eq!(load_class(95.0), "high");
    }

    #[test]
    fn a_bar_is_an_svg_with_no_style() {
        let html = bar(54.0).into_string();
        assert!(html.contains("width=\"54.0\""));
        assert!(html.contains("aria-hidden=\"true\""));
        assert!(!html.contains("style="));
        assert!(bar(250.0).into_string().contains("width=\"100.0\""));
    }

    #[test]
    fn a_sparkline_breaks_where_nothing_is_known() {
        let runs = spark_runs(&[Some(1.0), Some(0.0), None, Some(1.0)]);
        assert_eq!(runs, vec!["0.0,3.0 40.0,25.0", "120.0,3.0"]);
        let html = sparkline(&[Some(1.0), None, Some(0.5)], "Up in 50%").into_string();
        assert!(html.contains("<title>Up in 50%</title>"));
        assert!(html.contains("role=\"img\""));
        assert!(html.contains("spark degraded"));
        assert!(html.contains("<circle"));
    }
}

#[cfg(test)]
mod asked_tests {
    use super::{Asked, Said};

    #[test]
    fn the_address_says_one_of_three_words_or_nothing() {
        let asked = Asked::of("/files/nas?path=a&said=running");
        assert_eq!(asked.path, "/files/nas?path=a");
        assert_eq!(asked.said, Some(Said::Running));
        let unknown = Asked::of("/home?said=%3Cb%3E");
        assert_eq!((unknown.path.as_str(), unknown.said), ("/home", None));
        assert_eq!(Said::Done.on("/home?said=failed"), "/home?said=done");
        assert_eq!(Said::Failed.on("/a?b=1"), "/a?b=1&said=failed");
    }
}
