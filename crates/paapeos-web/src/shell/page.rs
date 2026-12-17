//! The shell's page, drawn in Rust: the bar, the dock, the groups on their
//! pages, and the contents of every group, of "All apps" and of the health
//! sentence, kept in `<template>` elements until the script opens them.
//! Without script, every app is still a link (to its page in the current
//! interface, or to its own address).

use super::home::{Home, Item, Open};
use super::icons::{self, line, tile};
use crate::routes::page_path;
use maud::{html, Markup, PreEscaped, DOCTYPE};
use paapeos_core::api::Attention;
use paapeos_core::model::Health;
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::sections::SectionCatalog;
use paapeos_core::service::ServiceStatus;
use paapeos_core::shell::theme::{Motion, Theme};
use serde_json::json;

/// The most apps a group shows before "See all".
const GROUP_SHOWN: usize = 8;

/// What the page needs besides the home screen.
pub(crate) struct PageInput<'a> {
    pub lang: Lang,
    pub i18n: &'a I18n,
    pub site: &'a str,
    pub home: &'a Home,
    /// The overall health; `None` when the overview did not answer in time.
    pub health: Option<Health>,
    /// What needs a person, worst first.
    pub attention: &'a [Attention],
    /// The theme drawn by day (for the motion and the base).
    pub theme: &'a Theme,
    /// The session's CSRF token, for writes; `None` without a session.
    pub csrf: Option<&'a str>,
    /// Whether the person's preferences are kept.
    pub kept: bool,
    /// Whether the machine pool is on (its forms are places to search).
    pub pool: bool,
    /// The person's preferences, as the API serves them.
    pub prefs: serde_json::Value,
    /// The service registry, with health.
    pub services: &'a [ServiceStatus],
    /// The sections, to name where a service's data shows.
    pub sections: &'a SectionCatalog,
}

struct Tx<'a> {
    i18n: &'a I18n,
    lang: Lang,
}

impl Tx<'_> {
    fn t(&self, key: &str) -> String {
        self.i18n.t(self.lang, key).to_string()
    }
}

fn href(open: &Open) -> (String, bool) {
    match open {
        Open::Module(module) => (page_path(*module).to_string(), false),
        Open::Section(id) => (format!("/sections/{id}"), false),
        Open::Url(url) => (url.clone(), true),
        Open::Service(_) | Open::Services => ("/services".to_string(), false),
        Open::Settings => ("/shell#settings".to_string(), false),
    }
}

fn opens(open: &Open) -> String {
    match open {
        Open::Module(module) => format!("module:{}", module.slug()),
        Open::Section(id) => format!("section:{id}"),
        Open::Url(_) => "url".to_string(),
        Open::Service(id) => format!("service:{id}"),
        Open::Services => "services".to_string(),
        Open::Settings => "settings".to_string(),
    }
}

fn health_word(health: Option<Health>) -> &'static str {
    match health {
        Some(Health::Degraded) => "degraded",
        Some(Health::Down) => "down",
        Some(Health::Up) => "up",
        _ => "unknown",
    }
}

/// The mark of an app or a group that needs a person: `!` or `×`, shape
/// and colour together; nothing when all is well.
fn badge(mark: Option<Health>) -> Markup {
    match mark {
        Some(Health::Down) => html! { i class="bdg down" aria-hidden="true" { "×" } },
        Some(Health::Degraded) => html! { i class="bdg" aria-hidden="true" { "!" } },
        _ => html! {},
    }
}

fn state_label(tx: &Tx<'_>, mark: Option<Health>) -> String {
    match mark {
        Some(Health::Down) => format!(", {}", tx.t("shell.stopped")),
        Some(Health::Degraded) => format!(", {}", tx.t("shell.attention")),
        _ => String::new(),
    }
}

/// One app as a link: a square tile and its name.
fn app(tx: &Tx<'_>, item: &Item, class: &str) -> Markup {
    let (link, outside) = href(&item.open);
    let mark = super::home::worst(item.health.into_iter());
    let label = format!(
        "{}{}{}",
        item.name,
        state_label(tx, mark),
        if outside {
            format!(", {}", tx.t("shell.opens_outside"))
        } else {
            String::new()
        }
    );
    html! {
        a class=(class) href=(link) data-key=(item.key) data-open=(opens(&item.open))
            data-name=(item.name) data-words=(item.words.join(" ")) aria-label=(label)
            target=[outside.then_some("_blank")] rel=[outside.then_some("noopener noreferrer")] {
            (tile(&item.icon)) (badge(mark)) i class="rm" aria-hidden="true" {}
            span class="nm" { (item.name) }
        }
    }
}

/// A group's one icon: its subject, never a fan of its apps.
fn pile(icon: &str) -> Markup {
    html! { span class="pile" { (tile(&icons::Icon::Glyph(icon.to_string()))) } }
}

/// The page.
#[allow(clippy::too_many_lines)]
pub(crate) fn render(input: &PageInput<'_>) -> Markup {
    let tx = Tx {
        i18n: input.i18n,
        lang: input.lang,
    };
    let home = input.home;
    let docked: Vec<&str> = home
        .dock
        .iter()
        .map(|i| home.items[*i].key.as_str())
        .collect();
    let health = health_word(input.health);
    let health_label = format!(
        "{}: {}",
        tx.t("shell.health"),
        tx.t(&format!("shell.health.{health}"))
    );
    let motion = match input.theme.motion {
        Motion::Spring => "spring",
        Motion::Smooth => "smooth",
        Motion::Glitch => "glitch",
        Motion::Still => "none",
    };
    let texts = json!({
        "search": tx.t("shell.search"),
        "nothing_for": tx.t("shell.nothing_for"),
        "all_apps": tx.t("shell.all_apps"),
        "kind_app": tx.t("shell.kind.app"),
        "kind_group": tx.t("shell.kind.group"),
        "kind_action": tx.t("shell.kind.action"),
        "recent": tx.t("shell.recent"),
        "suggested": tx.t("shell.suggested"),
        "no_data_since": tx.t("shell.no_data_since"),
        "nothing_new": tx.t("shell.nothing_new"),
        "show_more": tx.t("shell.show_more"),
        "no_centre": tx.t("shell.no_centre"),
        "close": tx.t("shell.close"),
        "minimize": tx.t("shell.minimize"),
        "back": tx.t("shell.back"),
        "open": tx.t("shell.open"),
        "loading": tx.t("shell.loading"),
        "failed": tx.t("shell.failed"),
        "not_kept": tx.t("shell.not_kept"),
        "saved_failed": tx.t("shell.saved_failed"),
        "group": tx.t("shell.group"),
        "page": tx.t("shell.page"),
        "health": tx.t("shell.health"),
        "health_up": tx.t("shell.health.up"),
        "health_degraded": tx.t("shell.health.degraded"),
        "health_down": tx.t("shell.health.down"),
        "health_unknown": tx.t("shell.health.unknown"),
        "confirm": tx.t("shell.confirm"),
        "cancel": tx.t("action.cancel"),
        "done": tx.t("shell.done"),
        "no_session": tx.t("shell.no_session"),
        "services": tx.t("shell.services"),
        "settings": tx.t("shell.settings"),
        "ask": {
            "restart_workload": [tx.t("action.confirm"), tx.t("action.confirm_hint"), tx.t("action.confirm_yes")],
            "cancel_task": [tx.t("action.confirm_cancel_task"), tx.t("action.confirm_cancel_task_hint"), tx.t("action.confirm_cancel_task_yes")],
            "retry_task": [tx.t("action.confirm_retry_task"), tx.t("action.confirm_retry_task_hint"), tx.t("action.confirm_retry_task_yes")],
            "drain": [tx.t("action.confirm_drain"), tx.t("action.confirm_drain_hint"), tx.t("action.confirm_drain_yes")],
            "resume": [tx.t("action.confirm_resume"), tx.t("action.confirm_resume_hint"), tx.t("action.confirm_resume_yes")],
        },
    });
    let mut actions = vec![
        json!({ "id": "theme-dark", "name": tx.t("shell.theme_dark"), "words": "dark night theme" }),
        json!({ "id": "theme-light", "name": tx.t("shell.theme_light"), "words": "light day theme" }),
        json!({ "id": "edit", "name": tx.t("shell.edit_home"), "words": "edit arrange home" }),
        json!({ "id": "settings", "name": tx.t("shell.settings"), "words": "settings appearance theme" }),
        json!({ "id": "services", "name": tx.t("shell.services"), "words": "services" }),
        json!({ "id": "classic", "name": tx.t("shell.classic"), "words": "classic" }),
    ];
    if input.pool {
        actions.push(json!({ "id": "place:enrolment_form", "name": tx.t("shell.enrol"), "words": "enrol enroll machine pool" }));
        actions.push(json!({ "id": "place:task_form", "name": tx.t("shell.submit_task"), "words": "task submit run pool" }));
    }
    let data = json!({
        "lang": input.lang.code(),
        "texts": texts,
        "actions": actions,
        "kept": input.kept,
        "hidden": home.hidden.iter().map(|i| home.items[*i].key.as_str()).collect::<Vec<_>>(),
        "prefs": input.prefs,
    });
    // Safe inside <script type="application/json">: nothing can close it.
    let data = data
        .to_string()
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026");
    let mut by_name: Vec<&Item> = home.items.iter().collect();
    by_name.sort_by_key(|item| item.name.to_lowercase());
    let others: Vec<&Item> = home
        .items
        .iter()
        .filter(|item| {
            item.section.is_none() && !item.key.starts_with("sys:")
                || item
                    .section
                    .as_ref()
                    .is_some_and(|s| !home.groups.iter().any(|g| &g.id == s))
        })
        .collect();
    let system: Vec<&Item> = home
        .items
        .iter()
        .filter(|item| item.key.starts_with("sys:"))
        .collect();
    let hint = tx.t("shell.first_hint");
    html! {
        (DOCTYPE)
        html lang=(input.lang.code()) {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover";
                meta name="color-scheme" content="light dark";
                meta name="referrer" content="same-origin";
                @if let Some(csrf) = input.csrf { meta name="csrf-token" content=(csrf); }
                title { (input.site) }
                link rel="icon" href="/assets/icon.svg" type="image/svg+xml";
                link rel="stylesheet" href="/shell/assets/shell.css";
                link rel="stylesheet" href="/shell/theme.css" id="theme-css";
                script src="/shell/assets/shell.js" defer {}
            }
            body {
                div id="os" class="desktop" data-motion=(motion) data-health=(health) {
                    div id="wall" aria-hidden="true" {}
                    header id="bar" aria-label=(tx.t("shell.bar")) {
                        button class="bb" id="b-brand" aria-label=(tx.t("shell.menu")) aria-haspopup="menu" aria-expanded="false" { (line("mark")) }
                        span id="appname" {}
                        span class="sp" {}
                        button id="b-done" hidden { i { (line("check")) } span { (tx.t("shell.close")) } }
                        button class="bb" id="b-search" aria-label=(tx.t("shell.search")) aria-haspopup="dialog" aria-keyshortcuts="Control+K Meta+K /" { (line("search")) }
                        button class="bb" id="b-health" aria-label=(health_label) aria-haspopup="dialog" { (icons::health(health)) }
                        button class="bb" id="b-bell" aria-label=(tx.t("shell.notifications")) aria-haspopup="dialog" { (line("bell")) i class="dot" hidden {} }
                        time id="clock" {}
                    }
                    div id="offline" role="status" hidden {}
                    main id="pages" aria-label=(tx.t("shell.home")) {
                        @for (p, page) in home.pages.iter().enumerate() {
                            section class="pg" aria-label=(tx.t("shell.page").replace("{n}", &(p + 1).to_string())) {
                                @for g in page {
                                    @let group = &home.groups[*g];
                                    @let mark = group.mark(&home.items);
                                    button class="hi mv" data-group=(group.id) aria-haspopup="dialog"
                                        aria-label=(format!("{}, {}{}", group.name, tx.t("shell.group"), state_label(&tx, mark))) {
                                        (pile(&group.icon)) (badge(mark)) i class="rm" aria-hidden="true" {}
                                        span class="nm" { (group.name) }
                                    }
                                }
                            }
                        }
                    }
                    nav id="dots" aria-label=(tx.t("shell.pages")) {}
                    div id="wins" {}
                    nav id="dock" aria-label=(tx.t("shell.dock")) {
                        button class="di sys" data-sys="search" aria-label=(tx.t("shell.search")) aria-haspopup="dialog" {
                            (tile(&icons::Icon::Glyph("search".into()))) span class="tip" aria-hidden="true" { (tx.t("shell.search")) }
                        }
                        button class="di sys" data-sys="launcher" aria-label=(tx.t("shell.all_apps")) aria-haspopup="dialog" {
                            (tile(&icons::Icon::Glyph("launcher".into()))) span class="tip" aria-hidden="true" { (tx.t("shell.all_apps")) }
                        }
                        @for i in &home.dock {
                            @let item = &home.items[*i];
                            (app(&tx, item, "di mv"))
                        }
                        @if !home.groups.is_empty() { i class="dsep" aria-hidden="true" {} }
                        @for page in &home.pages {
                            @for g in page {
                                @let group = &home.groups[*g];
                                @let mark = super::home::worst(group.items.iter().filter(|i| !docked.contains(&home.items[**i].key.as_str())).filter_map(|i| home.items[*i].health));
                                button class="di mv rail" data-group=(group.id) aria-haspopup="dialog"
                                    aria-label=(format!("{}, {}{}", group.name, tx.t("shell.group"), state_label(&tx, mark))) {
                                    (pile(&group.icon)) (badge(mark)) i class="rm" aria-hidden="true" {}
                                    span class="tip" aria-hidden="true" { (group.name) }
                                }
                            }
                        }
                    }
                    p id="hint" hidden data-phone=(tx.t("shell.first_hint_phone")) { (hint) }
                    div id="layers" {}
                    div id="toast" role="status" aria-live="polite" {}
                    div id="say" class="vh" role="status" aria-live="assertive" {}
                    @for group in &home.groups {
                        template id=(format!("group-{}", group.id)) {
                            h2 { (group.name) }
                            div class="grid" {
                                @for (n, i) in group.items.iter().enumerate() {
                                    @let class = if n >= GROUP_SHOWN - 1 && group.items.len() > GROUP_SHOWN { "gi mv more" } else { "gi mv" };
                                    (app(&tx, &home.items[*i], class))
                                }
                            }
                            @if group.items.len() > GROUP_SHOWN {
                                button class="lnk all" { (tx.t("shell.see_all").replace("{count}", &group.items.len().to_string())) }
                            }
                        }
                    }
                    template id="launcher" {
                        div class="lpc" {
                            div class="grab" aria-hidden="true" { i {} }
                            label class="field" {
                                (line("search"))
                                input type="search" id="lp-q" autocomplete="off" spellcheck="false" placeholder=(tx.t("shell.search")) aria-label=(tx.t("shell.search"));
                            }
                            div class="seg lpm" role="group" {
                                button aria-pressed="true" data-view="function" { (tx.t("shell.by_function")) }
                                button aria-pressed="false" data-view="az" { (tx.t("shell.a_to_z")) }
                            }
                            div class="fgs" data-view="function" {
                                @for group in &home.groups {
                                    @let members: Vec<&Item> = home.items.iter().filter(|item| item.section.as_deref() == Some(group.id.as_str())).collect();
                                    @if !members.is_empty() {
                                        section class="fg" {
                                            h2 { (group.name) }
                                            div class="grid" { @for item in members { (app(&tx, item, "gi")) } }
                                        }
                                    }
                                }
                                @if !others.is_empty() {
                                    section class="fg" {
                                        h2 { (tx.t("shell.other")) }
                                        div class="grid" { @for item in &others { (app(&tx, item, "gi")) } }
                                    }
                                }
                                section class="fg" {
                                    h2 { (tx.t("shell.system")) }
                                    div class="grid" { @for item in &system { (app(&tx, item, "gi")) } }
                                }
                            }
                            div class="fgs az" data-view="az" hidden {
                                div class="grid" { @for item in &by_name { (app(&tx, item, "gi")) } }
                            }
                        }
                    }
                    (services_explorer(&tx, input))
                    template id="health" {
                        @if input.health.is_none() {
                            p class="hl" { (tx.t("shell.no_health")) }
                        } @else if input.attention.is_empty() {
                            p class="hl" { (tx.t("shell.all_good")) }
                        } @else {
                            @for attention in input.attention.iter().take(3) {
                                a class="hl" href=(page_path(attention.module)) data-open=(format!("module:{}", attention.module.slug())) {
                                    (badge(Some(attention.severity)))
                                    span { (attention.title) ": " (attention.detail) }
                                }
                            }
                        }
                    }
                    template id="menu" {
                        div role="menu" {
                            button role="menuitem" data-act="theme-toggle" { span { (tx.t("shell.theme_dark")) } (line("moon")) }
                            button role="menuitem" data-act="edit" { span { (tx.t("shell.edit_home")) } (line("pen")) }
                            button role="menuitem" data-act="settings" { span { (tx.t("shell.settings")) } (line("chev")) }
                            a role="menuitem" href="/" { span { (tx.t("shell.classic")) } (line("arrow")) }
                            @if input.csrf.is_some() {
                                form method="post" action="/logout" {
                                    input type="hidden" name="csrf" value=[input.csrf];
                                    button role="menuitem" type="submit" { span { (tx.t("shell.sign_out")) } (line("out")) }
                                }
                            }
                        }
                    }
                    script type="application/json" id="shell-data" { (PreEscaped(data)) }
                }
            }
        }
    }
}

/// The section a module's data shows in, by name.
fn section_name<'a>(
    sections: &'a SectionCatalog,
    module: paapeos_core::model::Module,
    lang: Lang,
) -> Option<(&'a str, &'a str)> {
    sections
        .all()
        .iter()
        .find(|s| s.module == Some(module))
        .map(|s| (s.id.as_str(), s.names.get(lang.code())))
}

/// The Services explorer: filters by function (the sections a service's
/// data shows in) and by where it runs, the services as icons or a list,
/// and one sheet per service with only what the registry knows.
#[allow(clippy::too_many_lines)]
fn services_explorer(tx: &Tx<'_>, input: &PageInput<'_>) -> Markup {
    let lang = input.lang;
    let mut functions: Vec<(&str, &str, &str)> = Vec::new();
    for section in input.sections.all() {
        let Some(module) = section.module else {
            continue;
        };
        if input
            .services
            .iter()
            .any(|s| s.service.modules.contains(&module))
            && !functions.iter().any(|f| f.0 == section.id.as_str())
        {
            functions.push((
                section.id.as_str(),
                section.names.get(lang.code()),
                section.icon.as_str(),
            ));
        }
    }
    let mut machines: Vec<&str> = input
        .services
        .iter()
        .filter_map(|s| s.service.runs_on.as_deref())
        .collect();
    machines.sort_unstable();
    machines.dedup();
    let state = |health: Health| tx.t(&format!("shell.state.{}", health_word(Some(health))));
    let mut sorted: Vec<&ServiceStatus> = input.services.iter().collect();
    sorted.sort_by_key(|s| s.service.name.to_lowercase());
    html! {
        template id="services" {
            div class="set svc" {
                nav class="side" aria-label=(tx.t("shell.services")) {
                    button class="sb" data-filter="all" aria-current="true" {
                        (tile(&icons::Icon::Glyph("services".into()))) span { (tx.t("shell.services_all")) }
                    }
                    @if !functions.is_empty() {
                        h3 class="sdh" { (tx.t("shell.by_function")) }
                        @for (id, name, icon) in &functions {
                            button class="sb" data-filter=(format!("f:{id}")) aria-current="false" {
                                (tile(&icons::Icon::Glyph((*icon).to_string()))) span { (name) }
                            }
                        }
                    }
                    @if !machines.is_empty() {
                        h3 class="sdh" { (tx.t("shell.where_runs")) }
                        @for machine in &machines {
                            button class="sb" data-filter=(format!("m:{machine}")) aria-current="false" {
                                span class="sbi" { (line("server")) } span { (machine) }
                            }
                        }
                    }
                }
                div class="pane" {
                    div class="svh" {
                        h2 class="h1" { (tx.t("shell.services_all")) }
                        div class="seg" role="group" {
                            button aria-pressed="true" data-look="icons" { (tx.t("shell.icons")) }
                            button aria-pressed="false" data-look="list" { (tx.t("shell.list")) }
                        }
                    }
                    @if sorted.is_empty() {
                        p class="note" { (tx.t("shell.no_services")) }
                    }
                    div class="svg" {
                        @for status in &sorted {
                            @let info = &status.service;
                            @let fs: Vec<&str> = info.modules.iter().filter_map(|m| section_name(input.sections, *m, lang).map(|s| s.0)).collect();
                            @let mark = super::home::worst(std::iter::once(status.health));
                            button class="sv" data-svc=(info.id) data-f=(fs.join(" ")) data-m=[info.runs_on.as_deref()]
                                aria-pressed="false" aria-label=(format!("{}{}", info.name, state_label(tx, mark))) {
                                (tile(&icons::for_service(&info.id, &info.name, &info.adapter))) (badge(mark))
                                span class="svt" { b { (info.name) } small { (state(status.health)) } }
                            }
                        }
                    }
                }
                aside class="sfi" hidden {}
            }
        }
        @for status in &sorted {
            @let info = &status.service;
            template id=(format!("svc-{}", info.id)) {
                div class="fit" {
                    (tile(&icons::for_service(&info.id, &info.name, &info.adapter)))
                    div {
                        h3 class="h1" { (info.name) }
                        p class={ "est est-" (health_word(Some(status.health))) } { i {} (state(status.health)) }
                    }
                }
                @if let Some(url) = info.url.as_deref().filter(|u| u.starts_with("http://") || u.starts_with("https://")) {
                    div class="acts" {
                        a class="btn acc" href=(url) target="_blank" rel="noopener noreferrer" { (tx.t("shell.open")) }
                    }
                }
                @if let Some(machine) = info.runs_on.as_deref() {
                    dl class="facts" { div { dt { (tx.t("shell.runs_on")) } dd { (machine) } } }
                }
                @let shows: Vec<(paapeos_core::model::Module, &str)> = info.modules.iter().filter_map(|m| section_name(input.sections, *m, lang).map(|s| (*m, s.1))).collect();
                @if !shows.is_empty() {
                    h4 class="sdh" { (tx.t("shell.shows_in")) }
                    div class="lig" {
                        @for (module, name) in shows {
                            a class="lg" href=(page_path(module)) data-open=(format!("module:{}", module.slug())) data-name=(name) data-key=(format!("m:{}", module.slug())) {
                                (tile(&icons::Icon::Glyph(module.slug().to_string()))) span { (name) }
                            }
                        }
                    }
                }
            }
        }
    }
}
