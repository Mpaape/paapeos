//! The page shell and the few drawing helpers the renderer shares. Nothing
//! here knows a module's content: screens arrive as blocks (see `render`).
//!
//! The markup carries no inline style and no inline script, so the content
//! security policy can forbid both. Sizes that depend on data (a bar's
//! length, a line's points) are SVG attributes; colours are classes.

use crate::auth::{Auth, Caller, ProviderSession};
use crate::icons::{icon, module as module_icon};
use crate::prefs::{Prefs, Theme};
use crate::shell::icons::{tile_of, Icon};
use crate::shell::Look;
use maud::{html, Html, DOCTYPE};
use paapeos_app::device_login::SERVER;
use paapeos_app::sso::Confirm;
use paapeos_core::model::Module;
use paapeos_core::model::{time, Principal, Role};
use paapeos_core::people::Own;
use paapeos_core::presentation::format;
use paapeos_core::presentation::i18n::{I18n, Lang, TextKey};
use paapeos_core::presentation::ui::Block;
use paapeos_core::sections::SectionCatalog;
use paapeos_core::session::{group_sessions, left_behind, SessionKind, SessionList};
use paapeos_core::shell::launcher::{area_of_section, Area, CodeTab, NetworkTab};
use paapeos_core::shell::menu::{arrange, Entry, Part};
use paapeos_core::shell::prefs::Menu as Kept;
use paapeos_core::Section;
use std::fmt::Write as _;
use std::time::Duration;

/// The modules the phone's tab bar shows; the others are under "More".
const PRIMARY: [Module; 4] = [
    Module::Overview,
    Module::Apps,
    Module::Media,
    Module::Network,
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
    /// The theme of the person, or of the server for whoever is nobody.
    pub(crate) look: Look,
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
    /// The applications that sign people in with paapeOS (ADR 85).
    pub(crate) openid: Option<&'a paapeos_core::openid::OpenIdProvider>,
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
    /// The theme of whoever reads it, set there too.
    pub(crate) static LOOK: Look;
    /// The menu arrangement of whoever reads the page, set there too.
    pub(crate) static MENU: Kept;
}

/// The page being drawn; empty outside a page's request.
pub(crate) fn asked() -> Asked {
    ASKED.try_with(Clone::clone).unwrap_or_default()
}

impl Ctx<'_> {
    pub(crate) fn t<'k>(&'k self, key: &'k str) -> &'k str {
        self.i18n.t(self.lang, key)
    }

    /// The words of a figure on this page.
    pub(crate) fn words(&self) -> crate::shell::figures::Words<'_> {
        crate::shell::figures::Words {
            i18n: self.i18n,
            lang: self.lang,
        }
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
                        title=(cx.t(theme.text_key())) {
                        (icon(theme.icon()))
                        span class="sr-only" { (cx.t(theme.text_key())) }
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

/// Whether `module` is a tab of the network and not its own entry (ADR 92):
/// the entry of the network stands for all of them.
fn within_network(module: Module) -> bool {
    module != Module::Network && NetworkTab::of(module).is_some()
}

/// The icon of a module's link: its section's, else the module's own drawing.
fn section_icon(cx: &Ctx, module: Module) -> Icon {
    let section = cx
        .sections
        .all()
        .iter()
        .find(|section| section.module == Some(module));
    Icon::Glyph(
        section
            .map(|section| section.icon.as_str().to_string())
            .unwrap_or_else(|| module.slug().to_string()),
    )
}

/// A place of the classic menu, as the core's menu rule arranges it.
struct NavPlace {
    href: String,
    name: String,
    icon: Icon,
    current: bool,
    module: Option<Module>,
}

impl NavPlace {
    fn link(&self) -> Html {
        html! {
            a class="nav-link" href=(self.href)
                aria-current=[self.current.then_some("page")] {
                (tile_of(&self.icon, &self.name))
                span { (self.name) }
            }
        }
    }
}

fn nav_link(cx: &Ctx, module: Module) -> Html {
    let active = cx.active.map(|active| {
        if within_network(active) {
            Module::Network
        } else {
            active
        }
    });
    let path = if module == Module::Network {
        crate::routes::network_path(NetworkTab::Map).unwrap_or("/network")
    } else {
        crate::routes::page_path(module)
    };
    let name = cx.t(module.text_key());
    let icon = section_icon(cx, module);
    html! {
        a class="nav-link" href=(path)
            aria-current=[(Some(module) == active).then_some("page")] {
            (tile_of(&icon, name))
            span { (name) }
        }
    }
}

/// The menu of the classic pages: the same groups and the same order as the
/// shell, from the rule and the person's arrangement in the core.
fn menu_parts(cx: &Ctx) -> Vec<Part<NavPlace>> {
    let shown = cx.sections.shown_to(cx.caller.principal.as_ref());
    let network = shown
        .iter()
        .any(|section| section.module == Some(Module::Network));
    let code = shown
        .iter()
        .any(|section| section.module == Some(Module::Code));
    let active = cx.active.map(|active| {
        if within_network(active) {
            Module::Network
        } else {
            active
        }
    });
    let path = asked().path;
    let path = path.split('?').next().unwrap_or_default();
    let mut entries: Vec<Entry<NavPlace>> = shown
        .iter()
        .filter(|section| !(network && section.module.is_some_and(within_network)))
        .filter(|section| !(code && section.id.as_str() == "projects"))
        .map(|section| {
            let module = section.module;
            let name = match module {
                Some(Module::Network) => cx.t("nav.network").to_string(),
                _ => section.names.get(cx.lang.code()).to_string(),
            };
            let key = match module {
                Some(Module::Network) => "sys:network".to_string(),
                Some(module) => format!("m:{}", module.slug()),
                None => format!("s:{}", section.id),
            };
            let href = match module {
                Some(Module::Network) => crate::routes::network_path(NetworkTab::Map)
                    .unwrap_or("/network")
                    .to_string(),
                Some(module) => crate::routes::page_path(module).to_string(),
                None => format!("/sections/{}", section.id),
            };
            let current = match module {
                Some(Module::Network) => active == Some(Module::Network),
                Some(module) => active == Some(module),
                None => path == format!("/sections/{}", section.id),
            };
            Entry {
                key,
                area: area_of_section(section),
                what: NavPlace {
                    href,
                    name,
                    icon: Icon::Glyph(section.icon.as_str().to_string()),
                    current,
                    module,
                },
            }
        })
        .collect();
    if cx.requests {
        entries.push(Entry {
            key: "sys:requests".to_string(),
            area: Area::Media,
            what: NavPlace {
                href: "/media/requests".to_string(),
                name: cx.t("requests.title").to_string(),
                icon: Icon::Glyph("requests".to_string()),
                current: path.starts_with("/media/requests"),
                module: None,
            },
        });
    }
    if cx.titles {
        entries.push(Entry {
            key: "sys:titles".to_string(),
            area: Area::Media,
            what: NavPlace {
                href: "/media/titles".to_string(),
                name: cx.t("titles.title").to_string(),
                icon: Icon::Glyph("titles".to_string()),
                current: path == "/media/titles" || path.starts_with("/media/titles/"),
                module: None,
            },
        });
    }
    let kept = MENU.try_with(Clone::clone).unwrap_or_default();
    arrange(entries, &kept)
}

/// One group of the classic menu, folded without script. A group whose
/// places are all turned off, or all on the phone's own tab bar, is not drawn.
fn menu_group(cx: &Ctx, part: &Part<NavPlace>, open: bool, skip_primary: bool) -> Html {
    let slots: Vec<_> = part
        .slots
        .iter()
        .filter(|slot| slot.on)
        .filter(|slot| {
            !(skip_primary
                && slot
                    .what
                    .module
                    .is_some_and(|module| PRIMARY.contains(&module)))
        })
        .collect();
    if slots.is_empty() {
        return html! {};
    }
    let key = format!("shell.area.{}", part.area);
    let name = cx.i18n.t(cx.lang, &key);
    let current = slots.iter().any(|slot| slot.what.current);
    html! {
        details class="nav-group" open[open || current] {
            summary { (name) }
            ul class="nav-list" {
                @for slot in slots { li { (slot.what.link()) } }
            }
        }
    }
}

fn brand(cx: &Ctx) -> Html {
    html! {
        a class="brand" href="/" {
            span { (cx.title) }
        }
    }
}

/// `<head>` and `<body>` around any content.
fn document(cx: &Ctx, heading: &str, refresh: u64, body_class: &str, content: &Html) -> Html {
    let asked_base = cx.prefs.theme.base();
    let look = asked_base.map_or(cx.look, Look::plain);
    let theme = match asked_base {
        Some(base) => format!("/theme.css?base={}", base.slug()),
        None => "/theme.css".to_string(),
    };
    html! {
        (DOCTYPE)
        html lang=(cx.lang.code()) {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover";
                (look.marks())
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
                link rel="stylesheet" href=(theme);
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

/// The bar of the network's tabs, over a page of one of them (ADR 92);
/// nothing over any other page.
fn network_bar(cx: &Ctx) -> Html {
    let path = asked().path;
    let path = path.split('?').next().unwrap_or_default();
    let under = |tab: NetworkTab| {
        let own = crate::routes::network_path(tab)?;
        let rest = path.strip_prefix(own)?;
        (rest.is_empty() || rest.starts_with('/')).then_some((own.len(), tab, rest.is_empty()))
    };
    // The longest address is the nearest: the map's is under the machines'.
    let here = NetworkTab::ALL.into_iter().filter_map(under);
    let Some((_, here, exact)) = here.max_by_key(|(length, ..)| *length) else {
        return html! {};
    };
    html! {
        nav class="place-bar network-bar" aria-label=(cx.t("nav.network")) {
            ul {
                @for tab in NetworkTab::ALL {
                    @if let Some(path) = crate::routes::network_path(tab) {
                        li {
                            a href=(path) aria-current=[(tab == here).then_some(if exact { "page" } else { "true" })] {
                                (cx.i18n.t(cx.lang, &format!("map.tab.{}", tab.slug())))
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The bar of the code's tabs, over a page of one of them; nothing over any
/// other page.
fn code_bar(cx: &Ctx) -> Html {
    let path = asked().path;
    let path = path.split('?').next().unwrap_or_default();
    let path = if path == "/projects" { "/code" } else { path };
    let under = |tab: CodeTab| {
        let own = crate::routes::code_path(tab)?;
        let rest = path.strip_prefix(own)?;
        (rest.is_empty() || rest.starts_with('/')).then_some((own.len(), tab, rest.is_empty()))
    };
    let here = CodeTab::ALL.into_iter().filter_map(under);
    let Some((_, here, exact)) = here.max_by_key(|(length, ..)| *length) else {
        return html! {};
    };
    html! {
        nav class="place-bar code-bar" aria-label=(cx.t("nav.code")) {
            ul {
                @for tab in CodeTab::ALL {
                    @if let Some(path) = crate::routes::code_path(tab) {
                        li {
                            a href=(path) aria-current=[(tab == here).then_some(if exact { "page" } else { "true" })] {
                                (cx.i18n.t(cx.lang, &format!("code.tab.{}", tab.slug())))
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The page of a module that must not reload by itself: a form, whose
/// typing a refresh would lose, or the answer to a form.
pub(crate) fn still(cx: &Ctx, heading: &str, body: Html) -> Html {
    layout_with(cx, heading, 0, body)
}

fn layout_with(cx: &Ctx, heading: &str, refresh: u64, body: Html) -> Html {
    let more_active = cx
        .active
        .is_some_and(|active| !PRIMARY.contains(&active) && !within_network(active));
    let menu = menu_parts(cx);
    let content = html! {
        a class="skip" href="#main" { (cx.t("a11y.skip")) }
        header class="topbar" { (brand(cx)) }
        div class="shell" {
            nav class="rail" aria-label=(cx.t("nav.label")) {
                (brand(cx))
                div class="rail-nav" {
                    @for part in &menu { (menu_group(cx, part, false, false)) }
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
                (network_bar(cx))
                (code_bar(cx))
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
                            div class="sheet-nav" {
                                @for part in &menu { (menu_group(cx, part, false, true)) }
                            }
                            (preferences(cx, true))
                            (account(cx))
                        }
                    }
                }
            }
        }
    };
    document(cx, heading, refresh, "app", &content)
}

/// A page with no navigation: a single card in the middle, for trusting the
/// server's certificate and enrolling a phone. The others before the sign-in
/// are in `gate_view`.
pub(crate) fn bare(cx: &Ctx, heading: &str, body: Html) -> Html {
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
    document(cx, heading, 0, "bare-page", &content)
}

pub(crate) fn page_head(title: &str, module: Option<Module>) -> Html {
    page_head_icon(title, module.map(module_icon))
}

/// A page's heading with a drawing of its own, such as the bell of the
/// notifications.
pub(crate) fn page_head_icon(title: &str, icon: Option<Html>) -> Html {
    html! {
        header class="page-head" {
            @if let Some(icon) = icon { span class="page-icon" { (icon) } }
            h1 { (title) }
        }
    }
}

/// What went wrong with a sign-in, if anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoginProblem {
    /// The token is not one of the configured tokens.
    WrongToken,
    /// It is no token, and users have passwords here: it may be theirs, typed
    /// on the wrong page.
    NotAToken,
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
    pub(crate) fn text_key(self) -> Option<&'static str> {
        match self {
            LoginProblem::WrongToken => Some("auth.login_failed"),
            LoginProblem::NotAToken => Some("auth.not_a_token"),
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

    /// Whether it only says how things stand: nothing went wrong.
    pub(crate) fn is_notice(self) -> bool {
        matches!(
            self,
            LoginProblem::Ended | LoginProblem::NotSaved | LoginProblem::SignedOut
        )
    }

    /// Whether the account at the provider was refused: it would answer
    /// with the same one again, so another is offered.
    pub(crate) fn of_the_account(self) -> bool {
        matches!(
            self,
            LoginProblem::SsoNotAllowed
                | LoginProblem::SsoNameTaken
                | LoginProblem::SsoNotVerified
                | LoginProblem::SsoAccountTaken
        )
    }

    /// Whether it is about the token that was typed: its form stays open.
    pub(crate) fn of_the_token(self) -> bool {
        matches!(
            self,
            LoginProblem::WrongToken
                | LoginProblem::NotAToken
                | LoginProblem::TooMany
                | LoginProblem::Unavailable
        )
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

/// The session of the browser that reads the page.
fn this_browser(list: &SessionList) -> Option<&paapeos_core::session::SessionInfo> {
    match &list.sessions {
        Section::Ready(sessions) => sessions
            .iter()
            .find(|session| session.current && session.kind == SessionKind::Browser),
        _ => None,
    }
}

/// The Devices page: the sessions the caller may see, with a button to
/// sign out of this one and to revoke each other one. `two_steps` is whether
/// the reader's two-step verification is on, where they may say so.
pub(crate) fn sessions(cx: &Ctx, auth: &Auth, list: &SessionList, two_steps: Option<bool>) -> Html {
    let title = cx.t("sessions.title");
    let body = html! {
        (page_head(title, None))
        p class="lead" { (cx.t("sessions.lead")) }
        @if auth.has_device_login() {
            p { a class="button" href="/device" { (icon("devices")) span { (cx.t("device.approve_title")) } } }
        }
        // Theirs alone, where they may: not a program that acts for them.
        @if let Some(has) = cx.caller.person_in_session()
            .filter(|(who, _)| auth.may_choose_password(who, cx.caller.first_day))
            .and_then(|(who, _)| auth.has_password(&who.name))
        {
            // An application is not where a password is chosen.
            @if cx.caller.via == crate::Via::Session {
                p { a class="button" href="/password" { (icon("key")) span { (cx.t(if has { "password.change" } else { "password.create" })) } } }
            }
            @if has || two_steps.is_some() {
                p { a class="button" href="/second-factor" { (icon("shield")) span { (cx.t("second.title")) } } }
            }
            @if let Some(on) = two_steps {
                p class="note" { (cx.t(if on { "second.settings.on" } else { "second.settings.off" })) }
            }
        }
        @if let (Some(csrf), Some(here)) = (cx.csrf(), this_browser(list)) {
            form method="post" action="/sessions/approves" {
                input type="hidden" name="csrf" value=(csrf);
                @if !here.never_approves { input type="hidden" name="never" value="on"; }
                button type="submit" class="switch" role="switch" aria-checked=(here.never_approves) {
                    span { (cx.t("devices.no_approve")) }
                }
            }
        }
        @if auth.remembers() {
            p class="note" { (session_terms(cx, auth, "sessions.persistent_terms")) }
        } @else if auth.has_sessions() {
            p class="note" { (session_terms(cx, auth, "sessions.memory_terms")) }
        }
        @match &list.sessions {
            Section::NotConfigured => {
                (state_note("state unset", "plug", cx.t("sessions.no_store"), None))
            },
            Section::Failed(failure) => {
                (state_note("state failed", "alert", cx.t("state.failed"), Some(&failure.message)))
            },
            Section::Ready(sessions) if sessions.is_empty() => {
                (state_note("state empty", "inbox", cx.t("sessions.none"), None))
            },
            Section::Ready(sessions) => {
                @let groups = group_sessions(sessions);
                @let now = time::now_unix();
                @let idle = sessions
                    .iter()
                    .filter(|session| !session.current)
                    .filter(|session| time::unix(&session.last_used_at).is_some_and(|at| left_behind(at, now)))
                    .count();
                @if idle > 0 {
                    @if let Some(csrf) = cx.csrf() {
                        details class="confirm" {
                            summary class="button danger small" { (icon("close")) span { (cx.t("sessions.revoke_idle")) } }
                            div class="confirm-pop" {
                                p class="confirm-title" { (cx.i18n.count(cx.lang, "sessions.revoke_idle_ask", idle as u64)) }
                                p class="hint" { (cx.t("sessions.revoke_idle_hint")) }
                                form method="post" action="/sessions/revoke" {
                                    input type="hidden" name="csrf" value=(csrf);
                                    input type="hidden" name="idle" value="on";
                                    button type="submit" class="button danger wide" { (cx.t("sessions.revoke_yes")) }
                                }
                            }
                        }
                    }
                }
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
                                @for group in &groups {
                                    @let lead = &group.sessions[0];
                                    @let title = group.device_title();
                                    @let shown_device = if title.is_empty() { cx.t("sessions.unknown_device").to_string() } else { title };
                                    @let others: Vec<&str> = group
                                        .sessions
                                        .iter()
                                        .filter(|session| !session.current)
                                        .map(|session| session.id.as_str())
                                        .collect();
                                    tr {
                                        th scope="row" {
                                            (shown_device)
                                            " "
                                            span class="tags" {
                                                @if group.current { span class="tag" { (cx.t("sessions.this_device")) } }
                                                @if group.remembered() { span class="tag" { (cx.t("sessions.remembered")) } }
                                                @if group.signed_out() { span class="tag" { (cx.t("out.title")) } }
                                                @if group.kind() == SessionKind::Device { span class="tag" { (cx.t("sessions.program")) } }
                                            }
                                            @if group.len() > 1 {
                                                span class="sub" { (cx.i18n.count(cx.lang, "sessions.accesses", group.len() as u64)) }
                                            }
                                            span class="sub" { (cx.t("sessions.since").replace("{time}", &lately(cx, &lead.created_at))) }
                                            @if let Some(from) = &lead.approved_from {
                                                span class="sub" { (cx.t("sessions.approved_from").replace("{device}", match from.as_str() {
                                                    "" => cx.t("sessions.unknown_device"),
                                                    SERVER => cx.t("sessions.the_server"),
                                                    from => from,
                                                })) }
                                            }
                                            @if !lead.reads.is_empty() {
                                                span class="sub" { (reads_of(cx, &lead.name, &lead.reads)) }
                                            }
                                        }
                                        td data-label=(cx.t("sessions.who")) {
                                            (group.name()) " · " (cx.t(&format!("role.{}", lead.role.slug())))
                                        }
                                        td data-label=(cx.t("sessions.last_used")) { (lately(cx, &group.last_used_at)) }
                                        td data-label=(cx.t("sessions.expires")) { (shortly(cx, &group.expires_at)) }
                                        td class="act ways" {
                                            @if let Some(csrf) = cx.csrf() {
                                                @if let Some(current) = group.sessions.iter().find(|session| session.current) {
                                                    form method="post" action="/logout" class="inline" {
                                                        input type="hidden" name="csrf" value=(csrf);
                                                        button type="submit" class="button small" { (icon("logout")) span { (cx.t("out.sign_out")) } }
                                                        @if current.remember {
                                                            " "
                                                            button type="submit" name="forget" value="on" class="button small" { (cx.t("out.sign_out_forget")) }
                                                        }
                                                    }
                                                }
                                                @if !others.is_empty() {
                                                    details class="confirm" {
                                                        summary class="button danger small" { (icon("close")) span { (cx.t("sessions.revoke")) } }
                                                        div class="confirm-pop" {
                                                            p class="confirm-title" {
                                                                (cx.t("sessions.revoke_ask")
                                                                    .replace("{name}", group.name())
                                                                    .replace("{device}", &shown_device))
                                                            }
                                                            p class="hint" { (cx.t("sessions.revoke_hint")) }
                                                            form method="post" action="/sessions/revoke" {
                                                                input type="hidden" name="csrf" value=(csrf);
                                                                @if others.len() == 1 {
                                                                    input type="hidden" name="id" value=(others[0]);
                                                                } @else {
                                                                    input type="hidden" name="ids" value=(others.join(","));
                                                                }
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
    proofs: &Proofs<'_>,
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
                                    (proof_field(cx, proofs, "/credentials"))
                                }
                            }
                            button type="submit" class="button" { (icon("plus")) span { (cx.t("credentials.issue")) } }
                        }
                        @if role.may_act() {
                            (sso_again(cx, proofs.provider, "/credentials"))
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

/// How long ago `then` was, for a person to judge whether it is just now.
fn ago(cx: &Ctx, then: u64) -> String {
    match time::now_unix().saturating_sub(then) / 60 {
        0 => cx.t("device.just_now").to_string(),
        minutes => cx.i18n.count(cx.lang, "device.minutes_ago", minutes),
    }
}

/// `at`, an RFC 3339 time gone by, as how long ago it was: nobody has to
/// know how far their clock is from UTC.
pub(crate) fn lately(cx: &Ctx, at: &str) -> String {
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

/// How whoever issues a program that may act proves who they are.
pub(crate) struct Proofs<'a> {
    /// They did just now, in this browser.
    pub(crate) given: bool,
    /// They have a password that confirms it (ADR 89).
    pub(crate) password: bool,
    /// Their session at the provider, with its name.
    pub(crate) provider: Option<&'a (String, ProviderSession)>,
}

/// The issuer's own proof: nothing to type once it was given a moment ago,
/// their password on a page that comes back to `next`, or their token. Where
/// the provider cannot confirm one, that is said.
fn proof_field(cx: &Ctx, proofs: &Proofs<'_>, next: &str) -> Html {
    let token = |hint: Option<&str>| {
        html! {
            label for="token" { (cx.t("device.confirm_token")) }
            input id="token" name="token" type="password" autocomplete="current-password" aria-describedby="token-hint";
            @if let Some(hint) = hint { p id="token-hint" class="hint" { (cx.t(hint)) } }
        }
    };
    html! {
        @if proofs.password && !proofs.given {
            p { a class="button" href=(crate::gate_view::prove_way(next)) { (icon("key")) span { (cx.t("credentials.by_password")) } } }
        }
        @match proofs.provider {
            Some((name, session)) if session.fresh => {
                p class="hint" { (cx.t("device.sso_fresh").replace("{provider}", name)) }
            },
            _ if proofs.given => { p class="hint" { (cx.t("credentials.proved")) } },
            Some((name, session)) if session.proof.is_none() => {
                p id="token-hint" class="hint" { (cx.t("device.sso_no_proof").replace("{provider}", name)) }
                @if session.token { (token(None)) }
            },
            Some(_) => {},
            None => { (token(Some("device.confirm_token_hint"))) },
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
    /// The button that makes it.
    Ask {
        /// Whom the device will sign in as, with their role.
        person: &'a Principal,
        /// Whether the caller can send the form: a browser session.
        may_invite: bool,
    },
    /// The invitation, shown this once: its QR code, and a member's link.
    Made {
        /// Whom the device will sign in as.
        person: &'a Principal,
        /// The link, with the ticket in its fragment.
        link: String,
        /// How long it works, in seconds.
        lifetime: u64,
        /// Where a new device learns to trust the server's certificate, when
        /// the server has an authority of its own: it warns first.
        trust: Option<String>,
    },
    /// Something is wrong: the text key that says what.
    Problem(&'static str),
    /// Something is wrong, already in words.
    Said(String),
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
            InviteView::Ask { person, may_invite } => {
                p class="lead" {
                    (cx.t("device.invite_lead")
                        .replace("{role}", cx.t(&format!("role.{}", person.role.slug())))
                        .replace("{person}", &person.name))
                }
                @if !*may_invite {
                    p class="note" { (cx.t("device.no_session")) }
                } @else if let Some(csrf) = cx.csrf() {
                    form method="post" action=(crate::controllers::device::INVITE_PATH) class="login approve" {
                        input type="hidden" name="csrf" value=(csrf);
                        input type="hidden" name="person" value=(person.name);
                        button type="submit" class="button primary" { (icon("devices")) span { (cx.t("invite.create")) } }
                    }
                }
            },
            InviteView::Made { person, link, lifetime, trust } => {
                @let title = cx.t("invite.for").replace("{name}", &person.name);
                @let terms = crate::gate_view::known::terms(cx, person.role);
                @if person.role == Role::Member {
                    (crate::render::block(cx, &Block::Secret {
                        title,
                        note: terms,
                        text: link.clone(),
                        qr: true,
                    }))
                } @else {
                    // Whoever opens it may read or change everything: it does
                    // not leave this screen (ADR 86).
                    section class="shelf" {
                        h2 { (title) }
                        p class="lead" { (terms) }
                        @if let Some(svg) = crate::qr::svg(link, cx.t("invite.qr_label")) {
                            div class="qr" { (Html::from_already_escaped(svg)) }
                        }
                        p class="hint" { (cx.t("invite.screen_only")) }
                    }
                }
                @if let Some(trust) = trust {
                    p class="note" { (cx.t("trust.warned_invite").replace("{url}", trust)) }
                }
                p class="hint" { (cx.t("time.in").replace("{time}", &roughly(cx, *lifetime))) }
            },
            InviteView::Problem(key) => {
                (state_note("state failed", "alert", cx.t(key), None))
            },
            InviteView::Said(why) => {
                (state_note("state failed", "alert", why, None))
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

/// The page for an address that leads nowhere. Whoever may not read the
/// server gets it without the navigation, which names its sections.
pub(crate) fn not_found(cx: &Ctx) -> Html {
    if !cx.caller.may_read() && !cx.caller.is_member() {
        return crate::gate_view::not_found(cx);
    }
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

/// How full something is against its limit: a meter without one is progress
/// and never asks for attention.
fn load_class(percent: f64, limit: Option<f64>) -> &'static str {
    let Some(limit) = limit.filter(|limit| limit.is_finite()) else {
        return "low";
    };
    if percent >= limit {
        "high"
    } else if percent >= limit * 0.75 {
        "medium"
    } else {
        "low"
    }
}

/// A bar as SVG: its length is an attribute, not a style.
fn bar(percent: f64, limit: Option<f64>) -> Html {
    let width = format!("{:.1}", percent.clamp(0.0, 100.0));
    html! {
        svg class=(format!("bar {}", load_class(percent, limit))) viewBox="0 0 100 8" preserveAspectRatio="none"
            aria-hidden="true" focusable="false" {
            rect class="track" width="100" height="8" {}
            rect class="fill" width=(width) height="8" {}
        }
    }
}

/// The value as text, with the band in words when it is not low, so colour
/// is never the only sign.
fn meter_value(cx: &Ctx, percent: f64, limit: Option<f64>) -> Html {
    let band = load_class(percent, limit);
    html! {
        span class="meter-value" {
            (format::percent(percent))
            @if band != "low" {
                " " span class=(format!("band {band}")) { (cx.t(&format!("meter.{band}"))) }
            }
        }
    }
}

pub(crate) fn meter(cx: &Ctx, label: &str, percent: Option<f64>, limit: Option<f64>) -> Html {
    html! {
        div class="meter" {
            div class="meter-head" {
                span { (label) }
                @match percent {
                    Some(value) => { (meter_value(cx, value, limit)) },
                    None => { span class="meter-value" { "–" } },
                }
            }
            @if let Some(value) = percent { (bar(value, limit)) }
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
pub(crate) fn usage_bar(cx: &Ctx, percent: Option<f64>, limit: Option<f64>) -> Html {
    html! {
        @match percent {
            Some(value) => {
                div class="usage" { (bar(value, limit)) (meter_value(cx, value, limit)) }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hues_are_stable_and_one_of_24() {
        assert_eq!(hue_class("plex"), hue_class("plex"));
        for name in ["a", "anything at all", "zz", ""] {
            let n: u32 = hue_class(name).trim_start_matches("hue-").parse().unwrap();
            assert!(n < 24);
        }
    }

    #[test]
    fn load_is_coloured_by_how_full_it_is_against_its_limit() {
        assert_eq!(load_class(10.0, Some(90.0)), "low");
        assert_eq!(load_class(80.0, Some(90.0)), "medium");
        assert_eq!(load_class(95.0, Some(90.0)), "high");
        // No limit is progress: never a band of alarm, even at the end.
        assert_eq!(load_class(100.0, None), "low");
        assert_eq!(load_class(95.0, None), "low");
    }

    #[test]
    fn a_bar_is_an_svg_with_no_style() {
        let html = bar(54.0, None).into_string();
        assert!(html.contains("width=\"54.0\""));
        assert!(html.contains("aria-hidden=\"true\""));
        assert!(!html.contains("style="));
        assert!(bar(250.0, None).into_string().contains("width=\"100.0\""));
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
