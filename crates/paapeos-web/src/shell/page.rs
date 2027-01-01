//! The shell's page, drawn in Rust: the bar, the dock, the groups on their
//! pages, and the contents of every group, of "All apps" and of the health
//! sentence, kept in `<template>` elements until the script opens them.
//! Without script, every app is still a link (to its page in the current
//! interface, or to its own address).

use super::bar::{bar, sheets, theme_name};
use super::dials::{icon, sheet};
use super::dock;
use super::figures::{ring, sign};
use super::glasses::{self, Playing};
use super::home::{Home, Item, Open, Stand, NETWORK, TOOLS};
use super::icons::{self, line, tile, tile_of};
use super::launcher;
use super::state::{ring_states, sentences, state_of};
use crate::routes::page_path;
use maud::{html, Html, DOCTYPE};
use paapeos_core::api::apps::AppRequest;
use paapeos_core::api::{Attention, Overview};
use paapeos_core::exposure::{Certificates, IssuerSource};
use paapeos_core::model::{Health, Module, ScheduledJob};
use paapeos_core::presentation::format;
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::sections::SectionCatalog;
use paapeos_core::service::ServiceStatus;
use paapeos_core::shell::launcher::{CodeTab, NetworkTab};
use paapeos_core::shell::prefs::SERVER_THEME;
use paapeos_core::shell::theme::{self, Base, Motion, Role, Theme, WallpaperName};
use serde_json::json;
use std::collections::BTreeMap;

/// The most apps a group shows before "See all".
const GROUP_SHOWN: usize = 8;

/// The most places of every day on the home of a phone: two rows. The
/// launcher has them all.
const TODAY: usize = 8;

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
    /// Requests of installed apps that wait for the person.
    pub app_requests: &'a [AppRequest],
    /// The overview, for who reads the lab.
    pub overview: Option<&'a Overview>,
    /// The cluster's scheduled jobs, for who reads the lab.
    pub jobs: &'a [ScheduledJob],
    /// What plays now, for who is shown the media.
    pub playing: Option<&'a Playing>,
    /// The theme drawn by day (for the motion and the base).
    pub theme: &'a Theme,
    /// Whether its wallpaper has the moon the ring goes round.
    pub moon: bool,
    /// What the page says of the theme before its stylesheet arrives.
    pub look: super::Look,
    /// Whether the server's default theme follows the device.
    pub server_follows_device: bool,
    /// The session's CSRF token, for writes; `None` without a session.
    pub csrf: Option<&'a str>,
    /// Who is signed in, by name.
    pub person: Option<&'a str>,
    /// Whether a person came with a bearer credential (a program such as
    /// the desktop client), whose writes need no CSRF token. A mark only:
    /// the page never holds the credential.
    pub bearer: bool,
    /// Whether the person's preferences are kept.
    pub kept: bool,
    /// Whether the person has a notification centre: a person
    /// signed in, and events on. Without one the bell is not drawn
    /// and nothing asks for notifications.
    pub centre: bool,
    /// Whether that centre is a device's own: one approved with a code, which
    /// is not told of what its person asked for (ADR 42, 63).
    pub its_own: bool,
    /// Whether the person reads the lab's health and events (ADR 22): a
    /// member does not, and their shell asks for neither.
    pub lab: bool,
    /// Whether the person may read the server's settings (ADR 30): a
    /// viewer or an operator who signed in, on a server that has them.
    /// Without it Settings holds only the shell's own parts.
    pub server_settings: bool,
    /// Whether the machine pool is on (its forms are places to search).
    pub pool: bool,
    /// Whether the outbox is a place to search: communications are on and
    /// the person reads the lab (ADR 32).
    pub outbox: bool,
    /// What the shell does about other devices and people (ADR 86): `None`
    /// where no browser session asks.
    pub devices: Option<Devices>,
    /// Whether they have a password, where they may choose one with all that
    /// this session has (ADR 89): the search and the menu lead to its page,
    /// and to that of the second factor.
    pub password: Option<bool>,
    /// Whether their two-step verification is on, where they may say so (ADR
    /// 90): the control centre shows it, and turns it on.
    pub two_steps: Option<bool>,
    /// The person's preferences, as the API serves them.
    pub prefs: serde_json::Value,
    /// The service registry, with health.
    pub services: &'a [ServiceStatus],
    /// What the certificate sources last said.
    pub certificates: &'a Certificates,
    /// The sections, to name where a service's data shows.
    pub sections: &'a SectionCatalog,
    /// The person's own themes, as `(id, name)`.
    pub own_themes: Vec<(String, String)>,
    /// This server's version.
    pub version: &'a str,
}

/// What the home needs to add devices, invite people and answer requests.
pub(crate) struct Devices {
    /// Whether they invite people.
    pub operator: bool,
    /// The roles a person may be invited with, in words.
    pub roles: Vec<serde_json::Value>,
    /// Whether they were just let in on a phone this server has an
    /// application for.
    pub welcome: bool,
    /// Whether signing out keeps the device, to come back with one button.
    pub remembered: bool,
}

pub(super) struct Tx<'a> {
    i18n: &'a I18n,
    lang: Lang,
}

impl<'a> Tx<'a> {
    pub(super) fn new(i18n: &'a I18n, lang: Lang) -> Tx<'a> {
        Tx { i18n, lang }
    }

    pub(super) fn i18n(&self) -> &'a I18n {
        self.i18n
    }

    pub(super) fn lang(&self) -> Lang {
        self.lang
    }
}

impl Tx<'_> {
    pub(super) fn t(&self, key: &str) -> String {
        self.i18n.t(self.lang, key).to_string()
    }

    pub(super) fn count(&self, key: &str, count: usize) -> String {
        self.i18n.count(self.lang, key, count as u64)
    }
}

pub(super) fn href(open: &Open) -> (String, bool) {
    match open {
        Open::Module(module) => (page_path(*module).to_string(), false),
        Open::Section(id) => (format!("/sections/{id}"), false),
        Open::Url(url) | Open::Site { url, .. } => (url.clone(), true),
        Open::Service(_) | Open::Services => ("/services".to_string(), false),
        Open::Settings => ("/shell#settings".to_string(), false),
        Open::Devices => ("/sessions".to_string(), false),
        Open::Approve => ("/device".to_string(), false),
        Open::AppScreen { app, screen } => (format!("/apps/{app}/screens/{screen}"), false),
        Open::Network(tab) => (
            crate::routes::network_path(*tab)
                .unwrap_or("/network")
                .to_string(),
            false,
        ),
        Open::Folder(id) => (format!("/files/{id}?path="), false),
        Open::Titles => ("/media/titles".to_string(), false),
        Open::Requests => ("/media/requests".to_string(), false),
        Open::Nothing => ("/shell".to_string(), false),
    }
}

/// The places that say what is being read while they are, by the id of their
/// module or section: those with a text `shell.reading.<id>`.
fn reading(i18n: &I18n, lang: Lang) -> BTreeMap<&'static str, String> {
    let own = ["updates", "projects", "study", "packages"];
    let ids = Module::ALL.iter().map(|module| module.slug()).chain(own);
    ids.filter_map(|id| {
        let key = format!("shell.reading.{id}");
        i18n.has(lang, &key)
            .then(|| (id, i18n.t(lang, &key).to_string()))
    })
    .collect()
}

/// What a button at the foot of a screen says on a narrow telephone, by what
/// it says elsewhere: the texts that have a `<key>.short`. Any other button is
/// cut at its first word.
fn short_forms(i18n: &I18n, lang: Lang) -> BTreeMap<&str, &str> {
    i18n.keys(lang)
        .into_iter()
        .filter_map(|short| Some((short.strip_suffix(".short")?, short)))
        .filter(|(whole, _)| i18n.has(lang, whole))
        .map(|(whole, short)| (i18n.t(lang, whole), i18n.t(lang, short)))
        .filter(|(whole, _)| !whole.contains('{'))
        .collect()
}

/// The texts whose keys begin with `under`, by the rest of the key.
fn texts_under<'a>(i18n: &'a I18n, lang: Lang, under: &str) -> BTreeMap<&'a str, &'a str> {
    i18n.keys(lang)
        .into_iter()
        .filter_map(|key| Some((key.strip_prefix(under)?, i18n.t(lang, key))))
        .collect()
}

pub(super) fn opens(open: &Open) -> String {
    match open {
        Open::Module(module) => format!("module:{}", module.slug()),
        Open::Section(id) => format!("section:{id}"),
        Open::Url(_) | Open::Site { .. } => "url".to_string(),
        Open::Service(id) => format!("service:{id}"),
        Open::Services => "services".to_string(),
        Open::Settings => "settings".to_string(),
        Open::Devices => "devices".to_string(),
        Open::Approve => "approve".to_string(),
        Open::AppScreen { app, screen } => format!("app:{app}/{screen}"),
        Open::Network(tab) => format!("network:{}", tab.slug()),
        Open::Folder(id) => format!("folder:{id}"),
        Open::Titles => "place:media_home".to_string(),
        Open::Requests => "place:media_requests".to_string(),
        Open::Nothing => "none".to_string(),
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

/// The mark of an app or a group that needs a person, shape and colour
/// together; nothing when all is well.
pub(super) fn badge(mark: Option<Health>) -> Html {
    html! { @if let Some(mark) = mark { i class="bdg" aria-hidden="true" { (sign(mark)) } } }
}

pub(super) fn state_label(tx: &Tx<'_>, mark: Option<Health>) -> String {
    match mark {
        Some(Health::Down) => format!(", {}", tx.t("shell.stopped")),
        Some(Health::Degraded) => format!(", {}", tx.t("shell.attention")),
        _ => String::new(),
    }
}

/// How one source of certificates stands, in a word.
fn certificate_state(tx: &Tx<'_>, source: Option<&IssuerSource>) -> (Health, String) {
    let Some(source) = source else {
        return (Health::Unknown, tx.t("services.not_known"));
    };
    if let paapeos_core::Section::Ready(view) = &source.view {
        if view
            .issuers
            .iter()
            .any(|issuer| issuer.acme.as_ref().is_some_and(|acme| acme.staging))
        {
            return (Health::Degraded, tx.t("security.staging"));
        }
    }
    match source.health() {
        Health::Up => (Health::Up, tx.t("security.ready")),
        Health::Down => (Health::Down, tx.t("security.not_ready")),
        _ => (Health::Unknown, tx.t("services.not_known")),
    }
}

/// One app as a link: its small dial or its icon, and its name.
pub(super) fn app(tx: &Tx<'_>, home: &Home, item: &Item, class: &str) -> Html {
    link(tx, home, item, class, &icon(home, item), None)
}

/// One place of the launcher as a link: always its icon, and its name.
pub(super) fn place(tx: &Tx<'_>, home: &Home, item: &Item, class: &str) -> Html {
    link(
        tx,
        home,
        item,
        class,
        &tile_of(&item.icon, &item.name),
        None,
    )
}

/// One place of the menu that is a program a person goes to: its icon, its
/// name, and under it what it does for them.
pub(super) fn place_that(tx: &Tx<'_>, home: &Home, item: &Item, class: &str, does: &str) -> Html {
    let icon = tile_of(&item.icon, &item.name);
    link(tx, home, item, class, &icon, Some(does))
}

fn link(
    tx: &Tx<'_>,
    home: &Home,
    item: &Item,
    class: &str,
    icon: &Html,
    does: Option<&str>,
) -> Html {
    let (link, outside) = href(&item.open);
    let mark = super::home::worst(item.health.into_iter());
    // What opens in a tab of its own and is stopped says so first: the value
    // is since when, or empty.
    let stopped = (outside && mark == Some(Health::Down)).then(|| since(home, &item.key));
    let label = format!(
        "{}{}{}{}",
        item.name,
        does.map(|does| format!(", {does}")).unwrap_or_default(),
        state_label(tx, mark),
        if outside {
            format!(", {}", tx.t("shell.opens_outside"))
        } else {
            String::new()
        }
    );
    html! {
        a class=(class) href=(link) data-key=(item.key) data-open=(opens(&item.open))
            data-name=(item.name) data-words=(item.words.join(" ")) data-in=[within(home, item)] data-stopped=[stopped] aria-label=(label)
            target=[outside.then_some("_blank")] rel=[outside.then_some("noopener noreferrer")] {
            (icon) (badge(mark)) i class="rm" aria-hidden="true" {}
            span class={ "nm" @if item.name.chars().count() > 10 { " long" } } { (item.name) }
            @if let Some(does) = does { span class="does" aria-hidden="true" { (does) } }
        }
    }
}

/// Since when `key` is stopped, in seconds since 1970; empty when not known.
fn since(home: &Home, key: &str) -> String {
    home.stopped
        .get(key)
        .map(u64::to_string)
        .unwrap_or_default()
}

/// The place an item is a part of, which the search names beside it.
fn within<'a>(home: &'a Home, item: &'a Item) -> Option<&'a str> {
    match &item.stand {
        Stand::Within(place) => Some(place),
        _ if home.in_folder(item) => {
            let folder = home.items.iter().find(|one| one.key == TOOLS);
            folder.map(|folder| folder.name.as_str())
        }
        _ => None,
    }
}

/// A group's one icon, never a fan of its apps: the small dial of the app
/// that stands for it, or its subject.
fn pile(home: &Home, group: &super::home::Group) -> Html {
    let face = group.face(&home.items);
    let face = face.filter(|item| home.dials.contains_key(&item.key));
    html! {
        span class="pile" {
            @if let Some(item) = face { (icon(home, item)) }
            @else { (tile_of(&icons::Icon::Glyph(group.icon.clone()), &group.name)) }
        }
    }
}

/// From how many letters a word of a group's name is too long for the tile
/// of a phone at its usual size ("Armazenamento", "Infrastructure").
const LONG_WORD: usize = 11;

/// Each section has two destinations. Its name opens the whole group.
/// The adjacent arrow goes straight to the section screen when the user
/// has kept it here. Never choose an arbitrary external app as the shortcut.
fn group_entry(tx: &Tx<'_>, home: &Home, group: &super::home::Group) -> Html {
    let mark = group.mark(&home.items);
    let members = group.items.iter().map(|i| &home.items[*i]);
    let primary = members.clone().find(|app| {
        app.section.as_ref() == Some(&group.id)
            && matches!(
                app.open,
                Open::Module(_) | Open::Section(_) | Open::Network(_)
            )
            && !app.key.starts_with("app:")
    });
    let primary = primary.filter(|_| group.items.len() > 1);
    let preview = members
        .filter(|app| primary.is_none_or(|main| main.key != app.key))
        .filter(|app| app.name != group.name)
        .take(2)
        .map(|app| app.name.as_str())
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
    // A word that does not fit the tile of a phone is set narrower there, and
    // not cut in two.
    let long = group
        .name
        .split_whitespace()
        .any(|word| word.chars().count() >= LONG_WORD);
    html! {
        // A short name leaves room for the arrow on a phone.
        div class={ "group-entry" @if group.name.chars().count() <= 9 { " short" } @if long { " long" } } {
            button class="hi mv" data-group=(group.id) aria-haspopup=[(group.items.len() != 1).then_some("dialog")]
                aria-label=(format!("{}, {}{}", group.name, tx.t("shell.group"), state_label(tx, mark))) {
                (pile(home, group)) (badge(mark)) i class="rm" aria-hidden="true" {}
                span class="group-name" {
                    span class="nm" { (group.name) }
                    @if !preview.is_empty() { small { (preview) } }
                }
            }
            @if let Some(item) = primary {
                @let label = format!("{} {}", tx.t("shell.open"), item.name);
                a class="open-section" href=(href(&item.open).0)
                    data-key=(item.key) data-open=(opens(&item.open)) data-name=(item.name)
                    aria-label=(label) title=(label) {
                    (line("chev"))
                }
            }
        }
    }
}

/// The page.
#[allow(clippy::too_many_lines)]
pub(crate) fn render(input: &PageInput<'_>) -> Html {
    let tx = Tx::new(input.i18n, input.lang);
    let home = input.home;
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
    let mut texts = serde_json::Map::new();
    for (name, key) in [
        ("search", "shell.search"),
        ("nothing_for", "shell.nothing_for"),
        ("all_apps", "shell.all_apps"),
        ("best", "shell.best"),
        ("results_one", "shell.results.one"),
        ("results_other", "shell.results.other"),
        ("kind_place", "shell.kind.place"),
        ("kind_app", "shell.kind.app"),
        ("kind_group", "shell.kind.group"),
        ("kind_action", "shell.kind.action"),
        ("recent", "shell.recent"),
        ("suggested", "shell.suggested"),
        ("no_data_since", "shell.no_data_since"),
        ("lasts_minutes", "figure.minutes"),
        ("lasts_hours", "figure.hours"),
        ("lasts_day", "figure.days.one"),
        ("lasts_days", "figure.days.other"),
        ("restarting", "shell.restarting"),
        ("is_stopped", "shell.is_stopped"),
        ("stopped_when", "shell.stopped_when"),
        ("since_when", "attention.since_when"),
        ("when_unknown", "attention.when_unknown"),
        ("open_anyway", "shell.open_anyway"),
        ("signed_out", "failure.sign_in.title"),
        ("sign_in", "auth.sign_in"),
        ("nothing_new", "shell.nothing_new"),
        ("over", "shell.over"),
        ("show_more", "shell.show_more"),
        ("see_apps", "shell.see_apps"),
        ("kind_machine", "shell.kind.machine"),
        ("kind_pool", "shell.kind.pool"),
        ("kind_job", "shell.kind.job"),
        ("stopped", "shell.stopped"),
        ("needs", "shell.attention"),
        ("cause", "attention.cause"),
        ("show_internal", "networking.show_internal"),
        ("solved", "figure.solved"),
        ("no_centre", "shell.no_centre"),
        ("close", "shell.close"),
        ("copy", "shell.copy"),
        ("copied", "shell.copied"),
        ("minimize", "shell.minimize"),
        ("back", "shell.back"),
        ("open", "shell.open"),
        ("loading", "shell.loading"),
        ("failed", "shell.failed"),
        ("report_web", "reports.client.web"),
        ("report_preview", "reports.preview"),
        ("report_note", "reports.note"),
        ("report_not_sent", "reports.not_sent"),
        ("report_application", "reports.field.application"),
        ("report_version", "reports.field.version"),
        ("report_system", "reports.field.system"),
        ("report_place", "reports.field.place"),
        ("report_code", "reports.field.code"),
        ("report_time", "reports.field.time"),
        ("report_steps", "reports.field.steps"),
        ("not_kept", "shell.not_kept"),
        ("saved_failed", "shell.saved_failed"),
        ("group", "shell.group"),
        ("page", "shell.page"),
        ("health", "shell.health"),
        ("health_up", "shell.health.up"),
        ("health_degraded", "shell.health.degraded"),
        ("health_down", "shell.health.down"),
        ("health_unknown", "shell.health.unknown"),
        ("confirm", "shell.confirm"),
        ("cancel", "action.cancel"),
        ("new_group", "shell.new_group"),
        ("pin", "shell.pin"),
        ("unpin", "shell.unpin"),
        ("move_to", "shell.move_to"),
        ("hide", "shell.hide"),
        ("show", "shell.show"),
        ("rename", "shell.rename"),
        ("delete_group", "shell.delete_group"),
        ("move_left", "shell.move_left"),
        ("move_right", "shell.move_right"),
        ("editing", "shell.editing"),
        ("dock_full", "shell.dock_full"),
        ("page_full", "shell.page_full"),
        ("edit_home", "shell.edit_home"),
        ("done", "shell.done"),
        ("no_session", "shell.no_session"),
        ("services", "shell.tools"),
        ("control", "shell.control"),
        ("half", "shell.window.half"),
        ("full", "shell.window.full"),
        ("unreadable", "shell.unreadable"),
        ("restored", "shell.restored"),
        ("organize_restored", "shell.organize.restored"),
        ("organize_moved", "shell.organize.moved"),
        ("organize_on", "shell.organize.on"),
        ("organize_off", "shell.organize.off"),
        ("edit_themes", "shell.edit_themes"),
        ("text", "shell.pair.text"),
        ("text_secondary", "shell.pair.text_secondary"),
        ("accent_text", "shell.pair.accent_text"),
        ("on_accent", "shell.pair.on_accent"),
        ("text_on_wallpaper", "shell.pair.text_on_wallpaper"),
        ("settings", "shell.settings"),
        ("call_hint", "action.confirm_call_hint"),
        ("call_yes", "action.confirm_call_yes"),
        ("read_at", "shell.read_at"),
        ("places", "apps.places"),
        ("list", "figure.list"),
        ("open_list", "figure.open_list"),
        ("see_all", "figure.see_all"),
        ("choose_measure", "figure.choose_measure"),
        ("details", "figure.details"),
        ("more_options", "shell.more_options"),
        ("installed", "apps.installed"),
        ("read_failed", "shell.read_failed"),
        ("notice", "shell.notice"),
        ("choose_notices", "notices.open"),
        ("notice_clear", "shell.notice_clear"),
        ("notice_clear_group", "shell.notice_clear_group"),
        ("notice_cleared", "shell.notice_cleared"),
        ("notice_count", "shell.notice_count"),
        ("undo_what", "shell.undo_what"),
        ("today", "shell.today"),
        ("yesterday", "shell.yesterday"),
        ("task_finished", "shell.task_finished"),
        ("task_failed", "shell.task_failed"),
        ("task_ended", "shell.task_ended"),
        ("device_moved", "shell.device_moved"),
        ("secret_once", "shell.secret.once"),
        ("secret_once_hint", "shell.secret.once_hint"),
        ("secret_done", "shell.secret.done"),
        ("secret_here", "shell.secret.here"),
        ("secret_copy", "shell.secret.copy"),
        ("secret_show", "shell.secret.show"),
        ("secret_hide", "shell.secret.hide"),
        ("secret_leave", "shell.secret.leave"),
        ("secret_stay", "shell.secret.stay"),
        ("secret_go", "shell.secret.go"),
        ("mark", "number.mark"),
        ("type_value", "form.type_value"),
        ("file_camera", "form.file_camera"),
        ("file_picture", "form.file_picture"),
        ("file_choose", "form.file_choose"),
        ("file_remove", "form.file_remove"),
        ("file_sending", "form.file_sending"),
        ("file_received", "form.file_received"),
        ("file_failed", "form.file_failed"),
        ("file_too_large", "form.file_too_large"),
        ("pic_covered", "picture.covered"),
        ("pic_show", "picture.show"),
        ("pic_cover", "picture.cover"),
        ("pic_failed", "picture.failed"),
        ("mark_todo", "mark.todo"),
        ("mark_done", "mark.done"),
        ("mark_active", "mark.active"),
        ("mark_waiting", "mark.waiting"),
        ("days_done", "days.done"),
        ("days_rest", "days.rest"),
        ("days_none", "days.none"),
        ("countdown_done", "countdown.done"),
        ("countdown_ends", "countdown.ends"),
        ("add_device", "shell.add_device"),
        ("add_open", "add.open"),
        ("add_qr_only", "add.qr_only"),
        ("add_camera", "add.camera"),
        ("add_taken", "add.taken"),
        ("add_server", "add.server"),
        ("ask_title", "approve.title"),
        ("approve", "approve.yes"),
        ("refuse", "approve.no"),
        ("change", "approve.change"),
        ("change_title", "approve.change.title"),
        ("user", "approve.user"),
        ("role", "approve.role"),
        ("term", "approve.term"),
        ("keep", "approve.term.keep"),
        ("today_only", "approve.term.today"),
        ("save", "approve.save"),
        ("wrong_title", "approve.wrong.title"),
        ("more_asks", "approve.more"),
        ("no_asks", "approve.none"),
        ("name", "auth.name"),
        ("invite_user", "shell.invite_user"),
        ("invite_create", "invite.create"),
        ("invite_send", "invite.send"),
        ("invite_copy", "invite.copy"),
        ("invite_cancel", "invite.cancel"),
        ("first_single", "first.single"),
        ("first_another", "first.add_another"),
        ("first_add", "first.add"),
        ("first_download", "first.download"),
        ("approved", "undo.approved"),
        ("undo", "undo.button"),
        ("removed", "undo.removed"),
        ("expired", "notices.expired"),
        ("ended", "notices.ended"),
        ("not_me", "notices.not_me"),
        ("from", "notices.from"),
        ("admitted_detail", "device.admitted_detail"),
        ("admitted_detail_no_from", "device.admitted_detail_no_from"),
        ("sessions_title", "sessions.title"),
        ("sessions_lead", "sessions.lead"),
        ("sessions_who", "sessions.who"),
        ("sessions_last_used", "sessions.last_used"),
        ("sessions_expires", "sessions.expires"),
        ("sessions_revoke", "sessions.revoke"),
        ("sessions_revoke_failed", "sessions.revoke_failed"),
        ("sessions_revoke_idle", "sessions.revoke_idle"),
        (
            "sessions_revoke_idle_question",
            "sessions.revoke_idle_question",
        ),
        ("sessions_revoke_yes", "sessions.revoke_yes"),
        ("sessions_this", "sessions.this_device"),
        ("sessions_unknown", "sessions.unknown_device"),
        ("sessions_none", "sessions.none"),
        ("sessions_no_store", "sessions.no_store"),
        ("sign_out", "shell.sign_out"),
        ("password_create", "password.create"),
        ("password_change", "password.change"),
        ("password_current", "password.current"),
        ("password_created", "password.told.created"),
        ("password_changed", "password.told.changed"),
        ("password_unavailable", "password.unavailable"),
    ] {
        texts.insert(name.to_string(), serde_json::Value::String(tx.t(key)));
    }
    texts.insert(
        "password_new_rule".into(),
        serde_json::Value::String(
            tx.t("password.new_rule")
                .replace("{count}", &paapeos_app::passwords::SHORTEST.to_string()),
        ),
    );
    texts.insert(
        "first_app".into(),
        serde_json::Value::String(
            tx.t("first.app")
                .replace("{app}", &tx.t("client.app"))
                .replace("{device}", &tx.t("programs.platform.android-arm64")),
        ),
    );
    let signs = crate::render::CURRENCIES.map(|code| (code, tx.t(&format!("currency.{code}"))));
    texts.insert("currency".into(), json!(BTreeMap::from(signs)));
    let ask = |q: &str, hint: &str, yes: &str| json!([tx.t(q), tx.t(hint), tx.t(yes)]);
    texts.insert(
        "ask".into(),
        json!({
            "restart_workload": ask("action.confirm", "action.confirm_hint", "action.confirm_yes"),
            "cancel_task": ask("action.confirm_cancel_task", "action.confirm_cancel_task_hint", "action.confirm_cancel_task_yes"),
            "retry_task": ask("action.confirm_retry_task", "action.confirm_retry_task_hint", "action.confirm_retry_task_yes"),
            "drain": ask("action.confirm_drain", "action.confirm_drain_hint", "action.confirm_drain_yes"),
            "resume": ask("action.confirm_resume", "action.confirm_resume_hint", "action.confirm_resume_yes"),
        }),
    );
    // What a network action does, in the words the classic page asks with.
    texts.insert(
        "net".into(),
        json!({
            "pause_filtering": tx.t("network.ask_pause"),
            "resume_filtering": tx.t("network.ask_resume"),
            "remove_record": tx.t("network.ask_remove_record"),
            "unlist_name": tx.t("network.ask_unlist"),
            "revoke_peer": tx.t("network.ask_revoke"),
            "other": tx.t("network.ask_other"),
            "hint": tx.t("network.confirm_hint"),
            "yes": tx.t("network.confirm_yes"),
        }),
    );
    let states: serde_json::Map<_, _> = [
        "queued",
        "reserved",
        "dispatched",
        "running",
        "uncertain",
        "cancelling",
        "attempt_uncertain",
        "succeeded",
        "failed",
        "attempts_exhausted",
        "cancelled",
        "cancel_uncertain",
    ]
    .into_iter()
    .map(|state| {
        let word = tx.t(&format!("cli.task_state.{state}"));
        (state.to_string(), serde_json::Value::String(word))
    })
    .collect();
    texts.insert("task_states".into(), serde_json::Value::Object(states));
    let requests = [
        "asked",
        "partial",
        "stuck",
        "available",
        "declined",
        "failed",
    ]
    .map(|state| {
        let words = tx.t(&format!("event.request.{state}.subject"));
        (state.to_string(), serde_json::Value::String(words))
    });
    texts.insert("requests".into(), requests.into_iter().collect());
    // The group each notice is read and cleared in, by its event's name.
    let grouped =
        |group: &str| json!({ "group": group, "name": tx.t(&format!("notices.group.{group}")) });
    let mut groups: serde_json::Map<String, serde_json::Value> =
        paapeos_core::events::NOTICE_GROUP_OF
            .iter()
            .map(|(kind, group)| ((*kind).to_string(), grouped(group)))
            .collect();
    groups.insert("unknown".into(), grouped("other"));
    texts.insert("notice_groups".into(), serde_json::Value::Object(groups));
    let week = paapeos_core::presentation::days::SHORT_DAYS.map(|key| tx.t(key));
    texts.insert("week".into(), json!(week));
    if input.its_own {
        texts.insert("its_own".into(), tx.t("notices.its_own").into());
    }
    let mut pairs = serde_json::Map::new();
    for pair in [
        "text",
        "text_secondary",
        "accent_text",
        "on_accent",
        "text_on_wallpaper",
    ] {
        pairs.insert(
            pair.into(),
            serde_json::Value::String(tx.t(&format!("shell.pair.{pair}"))),
        );
    }
    texts.insert("pairs".into(), serde_json::Value::Object(pairs));
    let mut actions = vec![
        json!({ "id": "theme-dark", "icon": "moon", "name": tx.t("shell.theme_dark"), "words": "dark night theme" }),
        json!({ "id": "theme-light", "icon": "sun", "name": tx.t("shell.theme_light"), "words": "light day theme" }),
        json!({ "id": "edit", "icon": "pen", "name": tx.t("shell.edit_home"), "words": "edit arrange home" }),
        json!({ "id": "settings", "icon": "sliders", "name": tx.t("shell.settings"), "words": "settings appearance theme" }),
        json!({ "id": "place:programs", "icon": "grid", "name": tx.t("programs.title"), "words": "applications programs android iphone phone desktop download install get" }),
        json!({ "id": "services", "icon": "grid", "name": tx.t("shell.tools"), "words": "services tools programs ferramentas herramientas" }),
        json!({ "id": "classic", "icon": "arrow", "name": tx.t("shell.classic"), "words": "classic" }),
    ];
    if input.kept {
        actions.push(json!({ "id": "organize", "icon": "sliders", "name": tx.t("shell.organize.title"), "words": "organize arrange order menu modules groups organizar ordenar menú módulos grupos" }));
    }
    if let Some(devices) = &input.devices {
        actions.push(json!({ "id": "add-device", "icon": "add-person", "name": tx.t("shell.add_device"), "words": "add device phone computer qr code" }));
        if devices.operator {
            actions.push(json!({ "id": "invite-user", "icon": "add-person", "name": tx.t("shell.invite_user"), "words": "invite user person people member" }));
        }
    }
    if let Some(has) = input.password {
        // An application is not where a password is chosen.
        if !input.bearer {
            actions.push(json!({ "id": "password", "icon": "arrow", "name": tx.t(password_key(has)), "words": "password change create senha alterar criar contraseña cambiar crear" }));
        }
        // It is asked after the password: whoever has none chooses it there.
        if has || input.two_steps.is_some() {
            actions.push(json!({ "id": "second-factor", "icon": "shield", "name": tx.t("second.title"), "words": "two factor step verification authenticator 2fa duas etapas fator autenticação autenticador dos pasos verificación" }));
        }
    }
    if input.csrf.is_some() {
        actions.push(json!({ "id": "sign-out", "icon": "arrow", "name": tx.t("shell.sign_out"), "words": "sign out log out leave" }));
    }
    if input.pool {
        actions.push(json!({ "id": "place:enrolment_form", "icon": "plus", "name": tx.t("shell.enrol"), "words": "enrol enroll machine pool" }));
        actions.push(json!({ "id": "place:task_form", "icon": "server", "name": tx.t("shell.submit_task"), "words": "task submit run pool" }));
    }
    if input.centre || input.person.is_some() {
        actions.push(json!({ "id": "place:notifications", "icon": "bell", "name": tx.t("shell.notifications"), "words": tx.t("shell.search_words.notifications") }));
    }
    if input.outbox {
        actions.push(json!({ "id": "place:outbox", "icon": "bell", "name": tx.t("outbox.title"), "words": tx.t("shell.search_words.outbox") }));
    }
    let jobs: Vec<serde_json::Value> = input.jobs.iter().map(|job| job_entry(&tx, job)).collect();
    let data = json!({
        "lang": input.lang.code(),
        "texts": texts,
        "short": short_forms(input.i18n, input.lang),
        "wide": super::figures::WIDE,
        // Of the programs behind the lab, for who reads it.
        "logos": input.lab.then(super::icons::logos).unwrap_or_default(),
        "reading": reading(input.i18n, input.lang),
        "actions": actions,
        "jobs": jobs,
        "kept": input.kept,
        "centre": input.centre,
        "lab": input.lab,
        // Where a module that is a part of the network opens (ADR 92).
        "network": NetworkTab::ALL.iter().filter_map(|tab| Some((tab.module()?.slug(), tab.slug()))).collect::<BTreeMap<_, _>>(),
        // Where the module whose screen has its own tabs opens.
        "code": BTreeMap::from([(Module::Code.slug(), CodeTab::Projects.slug())]),
        "devices": input.devices.as_ref().map(|devices| json!({
            "operator": devices.operator,
            "roles": devices.roles,
            "welcome": devices.welcome,
        })),
        // Read by the script of the files when they are opened (ADR 93).
        "files": texts_under(input.i18n, input.lang, "explorer."),
        "hidden": home.hidden.iter().map(|i| home.items[*i].key.as_str()).collect::<Vec<_>>(),
        "prefs": input.prefs,
        "password": input.password,
    });
    // Safe inside <script type="application/json">: nothing can close it.
    let data = data
        .to_string()
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026");
    // No group to show on any page of the home.
    let bare = home.pages.iter().all(Vec::is_empty);
    let pages = home.shown();
    let today: Vec<&Item> = home.today().take(TODAY).collect();
    let glasses = glasses::all(&tx, home, input.overview, input.playing);
    let hint = tx.t("shell.first_hint");
    let watched = home.watched();
    let states = ring_states(&watched, input.attention, input.overview.is_some());
    let needs = input.attention.len();
    let needs_text = (needs > 0).then(|| tx.count("figure.state_attention", needs));
    let health_label = match &needs_text {
        Some(text) => format!("{health_label}, {text}"),
        None => health_label,
    };
    html! {
        (DOCTYPE)
        html lang=(input.lang.code()) {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover";
                (input.look.marks())
                meta name="referrer" content="same-origin";
                @if let Some(csrf) = input.csrf { meta name="csrf-token" content=(csrf); }
                @if input.bearer { meta name="paapeos-bearer" content="true"; }
                title { (input.site) }
                link rel="icon" href="/assets/icon.svg" type="image/svg+xml";
                link rel="apple-touch-icon" href="/assets/apple-touch-icon.png";
                link rel="manifest" href="/manifest.webmanifest";
                meta name="apple-mobile-web-app-capable" content="yes";
                meta name="mobile-web-app-capable" content="yes";
                link rel="stylesheet" href=(super::GLASSKIT);
                link rel="stylesheet" href="/shell/assets/shell.css";
                link rel="stylesheet" href="/shell/assets/glass.css";
                link rel="stylesheet" href="/shell/assets/launcher.css";
                link rel="stylesheet" href="/shell/theme.css" id="theme-css";
                script src="/shell/assets/shell.js" defer {}
                script src="/shell/assets/launcher.js" defer {}
                script src="/shell/assets/lens.js" defer {}
                script src="/shell/assets/desk.js" defer {}
            }
            body {
                div id="os" class="desktop" data-motion=(motion) data-health=(health) data-moon[input.moon] data-home=(if pages.is_empty() { "glasses" } else { "groups" }) {
                    div id="wall" aria-hidden="true" {}
                    (bar(&tx, input, health, &health_label, input.playing, needs_text.as_deref()))
                    div id="offline" role="status" hidden {}
                    (Html::from_already_escaped(ring(&states, &state_of(input.i18n, input.lang, &states))))
                    main id="workspace" aria-label=(tx.t("shell.home")) {
                        h1 class="wordmark" { "paape" span { "OS" } }
                        button class="finder v" data-sys="search" data-ask=(tx.t("shell.search_placeholder")) aria-haspopup="dialog" {
                            i class="gl" {} (line("search")) span { (tx.t("shell.search_placeholder")) }
                            kbd { "Ctrl K" }
                        }
                        (glasses::draw(&glasses))
                        @if !input.app_requests.is_empty() {
                            section class="app-requests" id="app-requests" aria-label=(tx.t("apps.requests")) {
                                h2 { (tx.t("apps.requests")) }
                                ul class="app-requests-list" {
                                    @for request in input.app_requests {
                                        li class="app-request" data-app=(request.app.as_str()) {
                                            span class="app-request-app" { (request.name) }
                                            span class="app-request-text" { (request.text) }
                                            @if let Some(url) = &request.url {
                                                a class="app-request-open" href=(url) { (tx.t("apps.requests.open")) }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        // On a phone the places of every day are here; on a
                        // computer they are in the dock.
                        @if !today.is_empty() {
                            div id="everyday" class="grid v" {
                                i class="gl" {}
                                @for item in &today { (place(&tx, home, item, "gi mv")) }
                            }
                        }
                        // Somebody shown nothing at all learns who can give it.
                        @if bare && today.is_empty() { p class="own-none" { (tx.t("shell.nothing_yet")) } }
                        // The groups the person made something of. The others
                        // are the shelves of the launcher, and stand only there.
                        div class="page-heading" hidden[pages.is_empty()] {
                            h2 { (tx.t("shell.kind.group")) }
                            nav id="dots" aria-label=(tx.t("shell.pages")) {}
                        }
                        div id="pages" {
                            @for (p, page) in pages.iter().enumerate() {
                                section class="pg" aria-label=(tx.t("shell.page").replace("{n}", &(p + 1).to_string())) {
                                    @for g in page {
                                        (group_entry(&tx, home, &home.groups[*g]))
                                    }
                                }
                            }
                        }
                        p id="hint" hidden data-phone=(tx.t("shell.first_hint_phone")) { (hint) }
                    }
                    div id="notice" role="status" hidden {}
                    div id="wins" {}
                    (dock::draw(&tx, home))
                    div id="layers" {}
                    div id="toast" role="status" aria-live="polite" {}
                    div id="say" class="vh" role="status" aria-live="assertive" {}
                    @for group in &home.groups {
                        template id=(format!("group-{}", group.id)) {
                            h2 { (group.name) }
                            div class="grid" {
                                @for (n, i) in group.items.iter().enumerate() {
                                    @let class = if n >= GROUP_SHOWN { "gi mv more" } else { "gi mv" };
                                    (app(&tx, home, &home.items[*i], class))
                                }
                            }
                            @if group.items.len() > GROUP_SHOWN {
                                button class="lnk all" { (tx.t("shell.see_all").replace("{count}", &group.items.len().to_string())) }
                            }
                        }
                    }
                    (sheets(&tx, input))
                    (launcher::draw(&tx, input))
                    (services_explorer(&tx, input))
                    (settings(&tx, input))
                    template id="health" { (sentences(input)) }
                    (sheet(home))
                    template id="menu" {
                        @let show_devices = input.person.is_some() || input.devices.is_some();
                        @let show_approve = input.devices.is_some();
                        @let show_password = input.password.is_some() && !input.bearer;
                        @let show_out = input.csrf.is_some();
                        @let client = client_links(input);
                        @let show_client = client.iter().any(|one| one.1 != CLIENT_SIGN_OUT);
                        div role="menu" aria-label=(tx.t("shell.menu")) {
                            div class="mgrp" role="group" aria-labelledby="menu-appearance" {
                                h3 class="mh" id="menu-appearance" { (tx.t("shell.menu_group.appearance")) }
                                button role="menuitem" data-act="settings" { span { (tx.t("shell.settings")) } (line("chev")) }
                                button role="menuitem" data-act="place:programs" data-key="place:programs" data-name=(tx.t("programs.title")) { span { (tx.t("programs.title")) } (line("chev")) }
                            }
                            @if show_devices || show_approve || show_password {
                                div class="mgrp" role="group" aria-labelledby="menu-account" {
                                    h3 class="mh" id="menu-account" { (tx.t("shell.menu_group.account")) }
                                    @if show_devices {
                                        button role="menuitem" data-act="devices" { span { (tx.t("sessions.title")) } (line("chev")) }
                                    }
                                    @if show_approve {
                                        button role="menuitem" data-act="approve" { span { (tx.t("device.approve_title")) } (line("chev")) }
                                    }
                                    @if show_password {
                                        @if let Some(has) = input.password {
                                            button role="menuitem" data-act="password" { span { (tx.t(password_key(has))) } (line("chev")) }
                                        }
                                    }
                                }
                            }
                            @if show_out || show_client {
                                div class="mgrp" role="group" aria-labelledby="menu-exit" {
                                    h3 class="mh" id="menu-exit" { (tx.t("shell.menu_group.exit")) }
                                    @if show_out {
                                        button role="menuitem" data-act="sign-out" { span { (tx.t("shell.sign_out")) } (line("out")) }
                                    }
                                    @for (path, key, icon) in client.into_iter().filter(|one| one.1 != CLIENT_SIGN_OUT) {
                                        a role="menuitem" href=(path) { span { (tx.t(key)) } (line(icon)) }
                                    }
                                }
                            }
                        }
                    }
                    template id="action-icons" {
                        @for name in ACTION_ICONS { i data-l=(name) { (line(name)) } }
                    }
                    script type="application/json" id="shell-data" { (Html::from_already_escaped(data)) }
                }
            }
        }
    }
}

/// What the way to the page of their password is called: they change the one
/// they have, or create the first.
fn password_key(has: bool) -> &'static str {
    if has {
        "password.change"
    } else {
        "password.create"
    }
}

/// The words of signing a client out.
pub(super) const CLIENT_SIGN_OUT: &str = "shell.client.sign_out";

/// The links a client with a credential of its own answers itself, in place of
/// the form that ends a browser's session: signing the device out and using
/// another server. Nothing is served at their paths, which are those of
/// `paapeos_desktop::links`, and a browser never sees them.
pub(super) fn client_links(
    input: &PageInput<'_>,
) -> Vec<(&'static str, &'static str, &'static str)> {
    if !input.bearer {
        return Vec::new();
    }
    vec![
        ("/shell/client/sign-out", CLIENT_SIGN_OUT, "out"),
        ("/shell/client/server", "shell.client.server", "arrow"),
    ]
}

/// The section a module's data shows in, by name: the network for each of its
/// parts.
fn section_name<'a>(input: &PageInput<'a>, module: Module) -> Option<(&'a str, &'a str)> {
    let sections: &'a SectionCatalog = input.sections;
    let of = |module| sections.all().iter().find(|s| s.module == Some(module));
    if let Some(network) = NetworkTab::of(module).and_then(|_| of(Module::Network)) {
        // The section is called by its own tab, and the place by its name.
        let place = input.home.items.iter().find(|item| item.key == NETWORK);
        let name = place.map_or_else(
            || network.names.get(input.lang.code()),
            |place| place.name.as_str(),
        );
        return Some((network.id.as_str(), name));
    }
    of(module).map(|s| (s.id.as_str(), s.names.get(input.lang.code())))
}

/// `section`, with the tab of it that shows `module`, when it has them.
fn tab_of(tx: &Tx<'_>, module: Module, section: &str) -> String {
    match NetworkTab::of(module) {
        Some(tab) => format!(
            "{section} \u{b7} {}",
            tx.t(&format!("map.tab.{}", tab.slug()))
        ),
        None => section.to_string(),
    }
}

/// What parts the names of several machines in an attribute of the page.
const MACHINES: &str = "|";

/// The folder of the tools: the programs behind the places, by function (the
/// sections a service's data shows in) and by where they run, as icons or a
/// list, and one sheet per service with only what the registry knows. A link
/// opens its own address. What an operator put in another place is not here,
/// and its sheet still is.
#[allow(clippy::too_many_lines)]
fn services_explorer(tx: &Tx<'_>, input: &PageInput<'_>) -> Html {
    let mut functions: Vec<(&str, &str, &str)> = Vec::new();
    for section in input
        .sections
        .all()
        .iter()
        .filter(|s| !input.sections.is_hidden(s.id.as_str()))
    {
        let Some(module) = section.module else {
            continue;
        };
        let used = input
            .services
            .iter()
            .any(|s| s.service.modules.contains(&module));
        let Some((id, name)) = section_name(input, module).filter(|_| used) else {
            continue;
        };
        if !functions.iter().any(|f| f.0 == id) {
            let whole = input.sections.get(id).unwrap_or(section);
            functions.push((id, name, whole.icon.as_str()));
        }
    }
    let nowhere = super::home::Located::default();
    let located = |key: &str| input.home.located.get(key).unwrap_or(&nowhere);
    // Those it was found on, else what its operator wrote.
    let runs_on = |key: &str, word: Option<&str>| -> Option<String> {
        let machines = &located(key).machines;
        let found = (!machines.is_empty()).then(|| machines.join(MACHINES));
        found.or_else(|| word.map(str::to_string))
    };
    let state = |health: Health| tx.t(&format!("shell.state.{}", health_word(Some(health))));
    let issuer = |id: &str| {
        input
            .certificates
            .sources
            .iter()
            .find(|source| source.id == id)
    };
    let shown = |status: &ServiceStatus| -> (Health, String) {
        if status.service.is_certificate_only() {
            certificate_state(tx, issuer(&status.service.id))
        } else {
            (status.health, state(status.health))
        }
    };
    let mut sorted: Vec<&ServiceStatus> = input.services.iter().collect();
    sorted.sort_by_key(|s| s.service.name.to_lowercase());
    let tool = |status: &&&'_ ServiceStatus| {
        let mut own = input.home.items.iter().filter(|item| item.is_tool());
        own.find(|item| super::home::is_service(item, &status.service.id))
    };
    let tools: Vec<(&&ServiceStatus, Option<&Item>)> = sorted
        .iter()
        .filter_map(|status| {
            let item = tool(&status);
            (item.is_some() || status.service.is_certificate_only()).then_some((status, item))
        })
        .collect();
    let of_link = |item: &'_ Item| {
        let id = item.section.as_deref().unwrap_or_default();
        let module = input.sections.get(id).and_then(|section| section.module);
        let whole = module.and_then(|module| section_name(input, module));
        whole.map_or(id, |(id, _)| id).to_string()
    };
    let links = || {
        let all = input.home.items.iter();
        all.filter(|item| item.is_tool() && item.key.starts_with("web:"))
    };
    let mut machines: Vec<String> = Vec::new();
    for status in input.services {
        let key = format!("svc:{}", super::home::slug(&status.service.id));
        machines.extend(runs_on(&key, status.service.runs_on.as_deref()));
    }
    machines.extend(links().filter_map(|item| runs_on(&item.key, None)));
    let mut machines: Vec<&str> = machines
        .iter()
        .flat_map(|all| all.split(MACHINES))
        .collect();
    machines.sort_unstable();
    machines.dedup();
    // The machine and the host, in short, under the name of a tool.
    let place = |key: &str| {
        let own = located(key);
        let machines = (!own.machines.is_empty()).then(|| own.machines.join(", "));
        let said: Vec<String> = machines.into_iter().chain(own.address.clone()).collect();
        html! { @if !said.is_empty() { small class="svm" { (said.join(" \u{b7} ")) } } }
    };
    html! {
        template id="services" {
            div class="set svc" {
                nav class="side" aria-label=(tx.t("shell.tools")) {
                    button class="sb" data-filter="all" aria-current="true" {
                        (tile(&icons::Icon::Glyph("services".into()))) span { (tx.t("shell.tools_all")) }
                    }
                    @if !functions.is_empty() {
                        h3 class="sdh" { (tx.t("shell.by_function")) }
                        @for (id, name, icon) in &functions {
                            button class="sb" data-filter=(format!("f:{id}")) aria-current="false" {
                                (tile_of(&icons::Icon::Glyph((*icon).to_string()), name)) span { (name) }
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
                        h2 class="h1" { (tx.t("shell.tools_all")) }
                        div class="seg" role="group" {
                            button aria-pressed="true" data-look="icons" { (tx.t("shell.icons")) }
                            button aria-pressed="false" data-look="list" { (tx.t("shell.list")) }
                        }
                    }
                    @if tools.is_empty() && links().next().is_none() {
                        p class="note" { (tx.t("shell.no_services")) }
                    }
                    div class="svg" {
                        @for (status, item) in &tools {
                            @let info = &status.service;
                            @let item = *item;
                            @let name = item.map_or(info.name.as_str(), |item| item.name.as_str());
                            @let key = item.map_or_else(|| format!("svc:{}", super::home::slug(&info.id)), |item| item.key.clone());
                            @let fs: Vec<&str> = info.modules.iter().filter_map(|m| section_name(input, *m).map(|s| s.0)).collect();
                            @let (mark_health, mark_state) = shown(status);
                            @let mark = super::home::worst(std::iter::once(mark_health));
                            button class="sv" data-svc=(info.id) data-key=(key) data-name=(name) data-f=(fs.join(" ")) data-m=[runs_on(&key, info.runs_on.as_deref())]
                                aria-pressed="false" aria-label=(format!("{}{}", name, state_label(tx, mark))) {
                                (tile_of(&icons::for_service(&info.id, &info.name, &info.adapter, &info.capabilities), name)) (badge(mark))
                                span class="svt" { b { (name) } small { (mark_state) } (place(&key)) }
                            }
                        }
                        @for item in links() {
                            @let health = item.health.unwrap_or(Health::Unknown);
                            @let mark = super::home::worst(std::iter::once(health));
                            @let (link, _) = href(&item.open);
                            @let stopped = (health == Health::Down).then(|| since(input.home, &item.key));
                            a class="sv" href=(link) data-key=(item.key) data-name=(item.name) data-f=(of_link(item)) data-m=[runs_on(&item.key, None)]
                                data-open=[stopped.as_ref().map(|_| "url")] data-stopped=[stopped.as_deref()]
                                target="_blank" rel="noopener noreferrer"
                                aria-label=(format!("{}{}, {}", item.name, state_label(tx, mark), tx.t("shell.opens_outside"))) {
                                (tile_of(&item.icon, &item.name)) (badge(mark))
                                span class="svt" { b { (item.name) } small { (state(health)) } (place(&item.key)) }
                            }
                        }
                    }
                }
                aside class="sfi" hidden {}
            }
        }
        @for status in &sorted {
            @let info = &status.service;
            // As it is called among the others, when two have one name.
            @let item = input.home.items.iter().find(|item| super::home::is_service(item, &info.id));
            @let (mark_health, mark_state) = shown(status);
            template id=(format!("svc-{}", info.id)) {
                div class="fit" {
                    (tile_of(&icons::for_service(&info.id, &info.name, &info.adapter, &info.capabilities), item.map_or(&info.name, |item| &item.name)))
                    div {
                        h3 class="h1" { (item.map_or(&info.name, |item| &item.name)) }
                        p class={ "est est-" (health_word(Some(mark_health))) } { i {} (mark_state) }
                    }
                }
                @let address = status.found.address(info.url.as_deref());
                @if info.is_certificate_only() {
                    div class="acts" {
                        a class="btn acc" href="/settings/certificates" data-open="settings:certificates"
                            data-name=(item.map_or(&info.name, |item| &item.name)) { (tx.t("settings.part.certificates")) }
                    }
                } @else if let Some(url) = address {
                    div class="acts" {
                        @let stopped = (status.health == Health::Down).then(|| item.map_or_else(String::new, |item| since(input.home, &item.key)));
                        a class="btn acc" href=(url) target="_blank" rel="noopener noreferrer"
                            data-open=[stopped.as_ref().map(|_| "url")] data-stopped=[stopped.as_deref()]
                            data-key=[item.map(|item| item.key.as_str())] data-name=(item.map_or(&info.name, |item| &item.name)) { (tx.t("shell.open")) }
                    }
                }
                @let machines = &status.found.machines;
                dl class="facts" {
                    @if input.home.tells_machines {
                        div {
                            dt { (tx.t("shell.machine")) }
                            dd { @if machines.is_empty() { (tx.t("shell.not_known")) } @else { (machines.join(", ")) } }
                        }
                    }
                    @if let Some(address) = address.and_then(paapeos_core::whereabouts::short) {
                        div { dt { (tx.t("shell.address")) } dd { (address) } }
                    } @else if status.found.inside {
                        div { dt { (tx.t("shell.address")) } dd { (tx.t("security.inside")) } }
                    }
                    // What its operator wrote, when it says something else.
                    @if let Some(word) = info.runs_on.as_deref().filter(|word| !machines.iter().any(|one| one.eq_ignore_ascii_case(word))) {
                        div { dt { (tx.t("shell.runs_on")) } dd { (word) } }
                    }
                }
                @let shows: Vec<(Module, String)> = info.modules.iter().filter_map(|m| section_name(input, *m).map(|s| (*m, tab_of(tx, *m, s.1)))).collect();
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

/// The glyph of one of the shell's own sections of Settings. The account
/// shows the person's initial instead.
fn category_glyph(category: &str) -> &'static str {
    match category {
        "appearance" => "palette",
        "home" => "group",
        "about" => "overview",
        _ => "settings",
    }
}

/// One scheduled job as the search shows it, with its state and last run.
fn job_entry(tx: &Tx<'_>, job: &ScheduledJob) -> serde_json::Value {
    let state = if job.suspended {
        tx.t("jobs.suspended")
    } else if job.active > 0 {
        tx.t("jobs.running")
    } else {
        match job.health() {
            Health::Up => tx.t("jobs.state.up"),
            Health::Down => tx.t("jobs.state.down"),
            _ => tx.t("jobs.state.unknown"),
        }
    };
    let last = job
        .last_schedule
        .as_deref()
        .map(format::timestamp)
        .unwrap_or_else(|| tx.t("jobs.never"));
    let where_ = format!("{} · {state} · {last}", job.namespace);
    json!({
        "name": job.name.clone(),
        "namespace": job.namespace.clone(),
        "state": state,
        "where": where_,
        "words": format!(
            "{} {} {} {}",
            tx.t("shell.job_words"),
            job.name,
            job.namespace,
            tx.t("jobs.scheduled")
        ),
    })
}

/// The glyph of one part of the server's settings.
fn part_glyph(part: paapeos_core::settings::SettingsPart) -> &'static str {
    use paapeos_core::settings::SettingsPart;
    match part {
        SettingsPart::Services => "services",
        SettingsPart::Network => "network",
        SettingsPart::Certificates => "security",
        SettingsPart::People => "people",
        SettingsPart::SignIn => "vault",
        SettingsPart::Comms => "messages",
        SettingsPart::Interface => "interface",
        SettingsPart::Reports => "monitoring",
        SettingsPart::History => "history",
        _ => "settings",
    }
}

/// The line icons search draws beside its actions, kept once in the page.
const ACTION_ICONS: [&str; 18] = [
    "shield",
    "moon",
    "sun",
    "pen",
    "sliders",
    "grid",
    "arrow",
    "plus",
    "server",
    "bell",
    "add-person",
    "phone",
    "screen",
    "check",
    "x",
    "alert",
    "share",
    "copy",
];

/// A theme's thumbnail: its wallpaper, a glass window with text and an
/// accent, a dock; coloured by the `th-<id>` class of the theme stylesheet.
fn mini(id: &str) -> Html {
    html! {
        span class={ "mini th-" (id) } aria-hidden="true" {
            i class="mw" {} i class="mg" { b {} b {} em {} } i class="md" { b {} b {} b {} }
        }
    }
}

/// The address of a wallpaper on a theme of `base`.
fn wall(name: WallpaperName, base: Base) -> String {
    match name.picture(base) {
        Some(file) => format!("/shell/wallpapers/{file}"),
        None => format!("/shell/wallpapers/{}-{}.svg", name.slug(), base.slug()),
    }
}

fn theme_button(id: &str, name: &str, extra: Option<&str>) -> Html {
    html! {
        button class="tm" data-theme=(id) aria-pressed="false" {
            span class="mq" { (mini(id)) @if let Some(night) = extra { (mini(night)) } }
            span class="tn" { (name) }
        }
    }
}

/// Settings: Appearance, the home screen and dock, About, and the theme
/// editor. Every choice is sent to the server, which checks it.
#[allow(clippy::too_many_lines)]
fn settings(tx: &Tx<'_>, input: &PageInput<'_>) -> Html {
    let built_in: Vec<(String, String)> = theme::BUILT_IN_IDS
        .iter()
        .filter_map(|id| theme::builtin(id).map(|t| (id, t.name)))
        .map(|(id, own)| ((*id).to_string(), theme_name(tx, id, &own)))
        .collect();
    let all: Vec<(String, String)> = built_in
        .iter()
        .chain(input.own_themes.iter())
        .cloned()
        .collect();
    let range = |id: &str, label: String, min: u16, max: u16| {
        html! {
            div class="fld" {
                label for=(id) { (label) }
                input type="range" id=(id) name=(id) min=(min) max=(max) step="1";
            }
        }
    };
    let motions = [
        ("spring", "shell.motion.spring"),
        ("smooth", "shell.motion.smooth"),
        ("glitch", "shell.motion.glitch"),
        ("none", "shell.motion.none"),
    ];
    let part_button = |part: paapeos_core::settings::SettingsPart| {
        // What a person looks for it by, besides its name.
        let words = match part {
            paapeos_core::settings::SettingsPart::Certificates => {
                "certificate certificates certificado certificados ssl tls cert-manager".to_string()
            }
            paapeos_core::settings::SettingsPart::Comms => tx.t("shell.search_words.comms"),
            _ => String::new(),
        };
        html! {
            button class="sb" data-place=(part.slug()) data-words=[(!words.is_empty()).then_some(words.as_str())] aria-current="false" {
                (tile(&icons::Icon::Glyph(part_glyph(part).into())))
                span { (tx.t(&format!("settings.part.{}", part.slug()))) }
            }
        }
    };
    let account_label = tx.t("shell.account");
    let account = input.person.unwrap_or(&account_label);
    let mut groups: Vec<(&str, Vec<Html>)> = vec![
        (
            "shell.settings_group.personal",
            vec![
                html! {
                    button class="sb" data-cat="account" aria-current="false" { (tile_of(&icons::Icon::Glyph("app".into()), account)) span { (account) } }
                },
                html! {
                    button class="sb" data-cat="appearance" aria-current="true" { (tile(&icons::Icon::Glyph(category_glyph("appearance").into()))) span { (tx.t("shell.appearance")) } }
                },
                html! {
                    button class="sb" data-cat="home" aria-current="false" { (tile(&icons::Icon::Glyph(category_glyph("home").into()))) span { (tx.t("shell.home_dock")) } }
                },
            ],
        ),
        ("shell.settings_group.system", Vec::new()),
        ("shell.settings_group.network", Vec::new()),
    ];
    // The system menu that holds them is not on a phone's bar: both stand in
    // Settings as places of their own, on a phone and on a computer.
    if input.person.is_some() || input.devices.is_some() {
        groups[0].1.push(html! {
            button class="sb" data-act="devices" aria-current="false" { (tile(&icons::Icon::Glyph("interface".into()))) span { (tx.t("sessions.title")) } }
        });
    }
    if input.devices.is_some() {
        groups[0].1.push(html! {
            button class="sb" data-act="approve" aria-current="false" { (tile(&icons::Icon::Glyph("security".into()))) span { (tx.t("device.approve_title")) } }
        });
    }
    if input.server_settings {
        use paapeos_core::settings::SettingsPart;
        for part in SettingsPart::ALL {
            match part {
                SettingsPart::People => groups[0].1.push(part_button(part)),
                SettingsPart::Network | SettingsPart::Certificates | SettingsPart::SignIn => {
                    groups[2].1.push(part_button(part));
                }
                _ => groups[1].1.push(part_button(part)),
            }
        }
    }
    groups[1].1.push(html! {
        button class="sb" data-cat="about" aria-current="false" { (tile(&icons::Icon::Glyph(category_glyph("about").into()))) span { (tx.t("shell.about")) } }
    });
    html! {
        template id="settings" {
            div class="set cfg" {
                nav class="side" aria-label=(tx.t("shell.settings")) {
                    @for (group, items) in &groups {
                        @if !items.is_empty() {
                            div class="sgrp" {
                                h3 class="sdh" { (tx.t(group)) }
                                @for item in items { (item) }
                            }
                        }
                    }
                }
                div class="pane" {
                    // Who is signed in, their devices and the way out: the
                    // system menu that holds them is not on a phone's bar.
                    section data-pane="account" hidden {
                        h2 class="h1" { (input.person.unwrap_or(&tx.t("shell.account"))) }
                        div class="acts" {
                            @if input.person.is_some() || input.devices.is_some() {
                                button class="btn" type="button" data-act="devices" { (tx.t("sessions.title")) }
                            }
                            @if input.password.is_some() && !input.bearer {
                                button class="btn" type="button" data-act="password" { (tx.t(password_key(input.password == Some(true)))) }
                            }
                            // Where the offer after signing in says it is
                            // found later (ADR 90).
                            @if input.two_steps.is_some() {
                                a class="btn" href="/second-factor" { (tx.t("second.title")) }
                            }
                            @if input.devices.is_some() {
                                button class="btn" type="button" data-act="approve" { (tx.t("device.approve_title")) }
                            }
                            @if input.csrf.is_some() {
                                a class="btn" href="/credentials" { (tx.t("credentials.title")) }
                            }
                            @if let Some(csrf) = input.csrf {
                                form method="post" action="/logout" {
                                    input type="hidden" name="csrf" value=(csrf);
                                    button class="btn" type="submit" { (tx.t("shell.sign_out")) }
                                    @if input.devices.as_ref().is_some_and(|devices| devices.remembered) {
                                        " "
                                        button class="btn" type="submit" name="forget" value="on" { (tx.t("out.sign_out_forget")) }
                                    }
                                }
                            }
                            @for (path, key, _) in client_links(input) {
                                a class="btn" href=(path) { (tx.t(key)) }
                            }
                        }
                    }
                    section data-pane="appearance" {
                        h2 class="h1" { (tx.t("shell.appearance")) }
                        p class="ctw" role="status" hidden { span {} button class="lnk" data-act="fix" { (tx.t("shell.fix")) } }
                        div class="fld col" {
                            span { (tx.t("shell.theme")) }
                            div class="tms" role="group" aria-label=(tx.t("shell.theme")) {
                                (theme_button(SERVER_THEME, &tx.t("shell.theme_server"), input.server_follows_device.then_some("default-night")))
                                (theme_button("auto", &tx.t("shell.automatic"), Some("auto-night")))
                                @for (id, name) in &all { (theme_button(id, name, None)) }
                            }
                        }
                        div class="fld" {
                            span { (tx.t("shell.color")) }
                            div class="sws" role="group" aria-label=(tx.t("shell.color")) {
                                button class="thp" data-accent="theme" aria-pressed="false" { (tx.t("shell.from_theme")) }
                                @for (id, colour) in theme::accents() {
                                    button class={ "swt sw-" (id) } data-accent=(colour.to_string()) aria-pressed="false" aria-label=(tx.t(&format!("shell.accent.{id}"))) { i {} }
                                }
                                label class="swt outra" title=(tx.t("shell.other_color")) {
                                    input type="color" data-accent-pick aria-label=(tx.t("shell.other_color"));
                                }
                            }
                        }
                        div class="fld col" {
                            span { (tx.t("shell.wallpaper")) }
                            div class="wls" role="group" aria-label=(tx.t("shell.wallpaper")) {
                                button class="wl theme" data-wall="theme" aria-pressed="false" { (tx.t("shell.from_theme")) }
                                @for wp in WallpaperName::ALL {
                                    button class="wl" data-wall=(wp.slug()) aria-pressed="false" aria-label=(tx.t(&format!("shell.wp.{}", wp.slug()))) {
                                        img src=(wall(wp, Base::Light)) data-light=(wall(wp, Base::Light)) data-dark=(wall(wp, Base::Dark)) alt="" loading="lazy";
                                    }
                                }
                            }
                        }
                        div class="fld" {
                            span { (tx.t("shell.transparency")) }
                            div class="seg trs" role="group" aria-label=(tx.t("shell.transparency")) {
                                button data-tr="theme" aria-pressed="false" { (tx.t("shell.from_theme")) }
                                button data-tr="0" aria-pressed="false" { (tx.t("shell.opaque")) }
                                button data-tr="35" aria-pressed="false" { (tx.t("shell.matte")) }
                                button data-tr="65" aria-pressed="false" { (tx.t("shell.glass")) }
                                button data-tr="95" aria-pressed="false" { (tx.t("shell.crystal")) }
                            }
                        }
                        (range("tr-fine", tx.t("shell.fine"), 0, 100))
                        // Links that set the language's cookie and come back.
                        div class="fld" {
                            span { (tx.t("lang.label")) }
                            div class="acts" role="group" aria-label=(tx.t("lang.label")) {
                                @for lang in Lang::ALL {
                                    a class="lnk" href={ "/lang/" (lang.code()) } hreflang=(lang.code()) lang=(lang.code())
                                        aria-current=[(lang == input.lang).then_some("true")] {
                                        (lang.code().to_uppercase())
                                    }
                                }
                            }
                        }
                        div class="acts" {
                            button class="lnk" data-act="themes" { (tx.t("shell.edit_themes")) " ›" }
                        }
                    }
                    section data-pane="home" hidden {
                        h2 class="h1" { (tx.t("shell.home_dock")) }
                        div class="acts" {
                            button class="btn" data-act="edit" { (tx.t("shell.edit_home")) }
                            // The menu is arranged in the menu: this leads there.
                            @if input.kept { button class="btn" data-act="organize" { (tx.t("shell.organize.title")) } }
                            button class="btn" data-act="restore" { (tx.t("shell.restore")) }
                        }
                    }
                    section data-pane="about" hidden {
                        h2 class="h1" { (tx.t("shell.about")) }
                        dl class="facts" { div { dt { (tx.t("shell.version")) } dd { (input.version) } } }
                        p class="note" { (tx.t("shell.logos")) }
                        div class="acts" {
                            a class="lnk" href="/overview" { (tx.t("shell.classic")) }
                        }
                    }
                    section data-pane="themes" hidden {
                        h2 class="h1" { (tx.t("shell.edit_themes")) }
                        div class="tms big" role="group" aria-label=(tx.t("shell.theme")) {
                            @for (id, name) in &all { (theme_button(id, name, None)) }
                        }
                        div class="acts" {
                            button class="btn" data-act="new" { (tx.t("shell.new_theme")) }
                            button class="btn" data-act="import" { (tx.t("shell.import")) }
                        }
                        div class="imp" hidden {
                            label class="fl" { span { (tx.t("shell.paste_theme")) } textarea id="ed-import" rows="6" spellcheck="false" {} }
                            div class="acts" { button class="btn acc" data-act="import-go" { (tx.t("shell.import")) } }
                        }
                        form class="ted frm" hidden novalidate {
                            div class="pv" aria-hidden="true" { i class="mw" {} i class="mg" { b {} b {} em {} } i class="md" { b {} b {} b {} } }
                            p class="note ro" hidden { (tx.t("shell.built_in")) }
                            div class="fl" { label for="ed-name" { (tx.t("shell.name")) } input id="ed-name" name="name" maxlength="24" required; }
                            div class="fl" {
                                label for="ed-base" { (tx.t("shell.base")) }
                                select id="ed-base" name="base" { option value="light" { (tx.t("shell.light")) } option value="dark" { (tx.t("shell.dark")) } }
                            }
                            fieldset class="cols" {
                                legend { (tx.t("shell.color")) }
                                @for role in Role::ALL {
                                    div class="fl cc" { label for={ "ed-c-" (role.key()) } { (tx.t(&format!("shell.role.{}", role.key()))) } input type="color" id={ "ed-c-" (role.key()) } name={ "c." (role.key()) }; }
                                }
                            }
                            (range("ed-transparency", tx.t("shell.transparency"), 0, 100))
                            (range("ed-corners", tx.t("shell.corners"), 0, 150))
                            (range("ed-glow", tx.t("shell.glow"), 0, 100))
                            div class="fld" {
                                span { (tx.t("shell.glow")) }
                                span class="two" {
                                    input type="color" id="ed-glow1" name="glow.color" aria-label={ (tx.t("shell.glow")) " 1" };
                                    input type="color" id="ed-glow2" name="glow.color2" aria-label={ (tx.t("shell.glow")) " 2" };
                                }
                            }
                            div class="fl" {
                                label for="ed-motion" { (tx.t("shell.motion")) }
                                select id="ed-motion" name="motion" { @for (value, key) in motions { option value=(value) { (tx.t(key)) } } }
                            }
                            div class="fl" {
                                label for="ed-wall" { (tx.t("shell.wallpaper")) }
                                select id="ed-wall" name="wallpaper" {
                                    @for wp in WallpaperName::ALL { option value=(wp.slug()) { (tx.t(&format!("shell.wp.{}", wp.slug()))) } }
                                    option value="gradient" { (tx.t("shell.gradient")) }
                                }
                            }
                            div class="fld grad" hidden {
                                span { (tx.t("shell.gradient")) }
                                span class="two" {
                                    input type="color" name="g.0" aria-label={ (tx.t("shell.gradient")) " 1" };
                                    input type="color" name="g.1" aria-label={ (tx.t("shell.gradient")) " 2" };
                                    input type="color" name="g.2" aria-label={ (tx.t("shell.gradient")) " 3" };
                                }
                            }
                            (range("ed-veil", tx.t("shell.veil"), 0, 80))
                            div class="ctl" role="status" aria-live="polite" {}
                            p class="err" role="alert" hidden {}
                            div class="acts" {
                                button type="submit" class="btn acc" { (tx.t("shell.save")) }
                                button type="button" class="btn" data-act="fixit" { (tx.t("shell.fix")) }
                                button type="button" class="btn" data-act="export" { (tx.t("shell.export")) }
                                button type="button" class="btn" data-act="delete" { (tx.t("shell.delete")) }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::settings::SettingsPart;

    #[test]
    fn every_section_of_settings_has_a_glyph_of_its_own() {
        let mut names = vec![
            category_glyph("appearance"),
            category_glyph("home"),
            category_glyph("about"),
        ];
        names.extend(SettingsPart::ALL.into_iter().map(part_glyph));
        let canonical: Vec<&str> = names.iter().map(|name| icons::glyph(name).0).collect();
        let unique: std::collections::BTreeSet<&str> = canonical.iter().copied().collect();
        assert_eq!(names.len(), 12);
        assert_eq!(unique.len(), names.len(), "{canonical:?}");
        for (name, canonical) in names.iter().zip(&canonical) {
            assert_ne!(*canonical, "neutral", "{name}");
            assert_ne!(*canonical, "app", "{name}");
        }
        // The account is the person's initial, not another glyph.
        let account = tile_of(&icons::Icon::Glyph("app".into()), "operador").into_string();
        assert!(
            account.contains("mono") && account.contains(">O<"),
            "{account}"
        );
    }
}
