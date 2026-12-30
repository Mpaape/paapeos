//! Screens: what each module shows, as generic blocks any front end can draw.
//!
//! A screen is built here, in the kernel, already translated. Front ends
//! render blocks and know nothing about the services behind them; the hints
//! shown when something is not configured come from the adapter registry, so
//! this file names no product either.

use crate::sign_in::{Of, SignIn};
use crate::{
    Attention, AttentionKind, Code, Infra, MachineLearning, Media, MediaSource, ModelSource,
    Monitoring, Network, Overview, Storage, Vault,
};
use paapeos_core::exposure::reach::SignInState;
use paapeos_core::media_requests::{Followed, Kind as RequestKind, Progress};
use paapeos_core::model::{
    Agent, App, AppSource, Check, Disk, DnsOutcome, Downloads, Health, Indexers, IngressRoute,
    Jobs, LoadBalancer, Machine, ModelTransfer, ModelTransferState, Module, Pool, Principal,
    Requests, SignInMark, Subtitles, VolumeClaim, Wanted, Workload, WorkloadKind, WorkloadVerb,
};
use paapeos_core::presentation::format;
use paapeos_core::presentation::i18n::{I18n, Lang, TextKey};
use paapeos_core::presentation::ui::{
    Action, Block, Card, CardStyle, Cell, Column, Command, Fact, Meter, Screen, Status, Target,
    Tone,
};
use paapeos_core::section::{Failure, SourceOutcome};
use paapeos_core::service::{AdapterInfo, Capability, ServiceStatus};
use paapeos_core::Section;
use std::collections::HashMap;

pub mod comms;
pub mod files;
pub mod games;
pub mod history;
pub mod home;
pub mod machines;
pub mod messages;
pub mod network;
pub mod networking;
pub mod notifications;
pub mod personal;
pub mod pool;
pub mod programs;
pub mod projects;
pub mod requests;
pub mod security;
pub mod settings;
pub mod studio;
pub mod study;
pub mod titles;
pub mod topology;
pub mod updates;
pub mod workload;

/// Who a screen is written for: the language, and what this installation is.
#[derive(Clone, Copy)]
pub struct Texts<'a> {
    /// The translations.
    pub i18n: &'a I18n,
    /// The reader's language.
    pub lang: Lang,
    /// The name of this installation, shown above the overview headline.
    pub site: &'a str,
    /// The kinds of service that can be registered, for the configuration hints.
    pub adapters: &'a [AdapterInfo],
    /// Who the screen is for, when known. Commands are only put on screens
    /// for a caller who may carry them out.
    pub caller: Option<&'a Principal>,
    /// Who asks, for what belongs to one person (ADR 31): a screen of
    /// messages, photos or study shows what this asker reads, and nothing
    /// for [`paapeos_core::people::NOBODY`].
    pub asker: &'a paapeos_core::people::Asker,
}

/// Requests listed on the media screen, the newest.
const REQUESTS_SHOWN: usize = 20;

const APPS_HINT: &str = "[[services]]\nid = \"wiki\"\nadapter = \"web\"\nurl = \"https://wiki.example.internal\"\ncategory = \"docs\"";
const AGENTS_HINT: &str = "[[agents]]\nname = \"Assistant\"\nworkload = \"namespace/name\"";
const NETWORK_HINT: &str = "[[network.resolvers]]\nname = \"Main DNS\"\naddress = \"192.0.2.53\"";

impl Texts<'_> {
    /// The text of `key` in the reader's language (see [`I18n::t`]).
    pub fn t(&self, key: &str) -> String {
        self.i18n.t(self.lang, key).to_string()
    }

    /// The text for `count` things, singular or plural (see [`I18n::count`]).
    pub fn count(&self, key: &str, count: u64) -> String {
        self.i18n.count(self.lang, key, count)
    }

    /// A code a provider reported (`movie`, `critical`), translated when
    /// `prefix.code` is a known key (see [`I18n::known`]).
    pub fn known(&self, prefix: &str, code: &str) -> String {
        self.i18n.known(self.lang, prefix, code).to_string()
    }

    fn status(&self, health: Health) -> Status {
        Status {
            health,
            label: self.t(health.text_key()),
        }
    }

    fn status_cell(&self, health: Health) -> Cell {
        Cell::Status {
            health,
            label: self.t(health.text_key()),
        }
    }

    fn capability(&self, capability: Capability) -> String {
        self.t(&format!("capability.{}", capability.slug()))
    }

    /// The adapter's description, translated when a translation exists.
    fn adapter_summary(&self, adapter: &AdapterInfo) -> String {
        let key = format!("adapter.{}", adapter.name);
        if self.i18n.has(self.lang, &key) {
            self.t(&key)
        } else {
            adapter.summary.to_string()
        }
    }

    /// What to add to the configuration to get this capability, built from
    /// the adapters this build has.
    fn hint_for(&self, capability: Capability) -> String {
        let names: Vec<&str> = self
            .adapters
            .iter()
            .filter(|adapter| adapter.capabilities.contains(&capability))
            .map(|adapter| adapter.name.as_str())
            .collect();
        let mut hint = format!("[[services]]\nid = \"{}\"\n", capability.slug());
        match names.split_first() {
            Some((first, [])) => hint.push_str(&format!("adapter = \"{first}\"")),
            Some((first, rest)) => hint.push_str(&format!(
                "adapter = \"{first}\"   # or: {}",
                rest.join(", ")
            )),
            None => hint.push_str("adapter = \"...\""),
        }
        hint
    }

    fn not_configured(&self, title: String, hint: String) -> Block {
        Block::Notice {
            title,
            tone: Tone::NotConfigured,
            text: self.t("state.not_configured"),
            detail: Some(self.t("state.not_configured_hint")),
            code: Some(hint),
        }
    }

    fn failed(&self, title: String, error: &Failure) -> Block {
        Block::Notice {
            title,
            tone: Tone::Failed,
            text: self.t("state.failed"),
            detail: None,
            code: Some(error.message.clone()),
        }
    }

    fn note(&self, title: String, tone: Tone, key: &str) -> Block {
        Block::Notice {
            title,
            tone,
            text: self.t(key),
            detail: None,
            code: None,
        }
    }

    fn empty(&self, title: String) -> Block {
        self.note(title, Tone::Empty, "common.empty")
    }

    /// A section in the state it really is: data, not configured, or failed.
    fn section<T>(
        &self,
        title: String,
        data: &Section<T>,
        hint: String,
        ready: impl FnOnce(String, &T) -> Block,
    ) -> Block {
        match data {
            Section::Ready(value) => ready(title, value),
            Section::NotConfigured => self.not_configured(title, hint),
            Section::Failed(error) => self.failed(title, error),
        }
    }

    /// A section that only shows when it has something to say: its data
    /// when there is some, its error when it failed. Nothing when it is empty
    /// or not configured, for details another block of the screen already
    /// carries the hint of (pools under filesystems, claims under the cluster).
    fn extra<T>(
        &self,
        title: String,
        data: &Section<Vec<T>>,
        ready: impl FnOnce(String, &[T]) -> Block,
    ) -> Option<Block> {
        match data {
            Section::Ready(items) if items.is_empty() => None,
            Section::Ready(items) => Some(ready(title, items)),
            Section::NotConfigured => None,
            Section::Failed(error) => Some(self.failed(title, error)),
        }
    }

    fn screen(&self, module: Module, blocks: Vec<Block>) -> Screen {
        Screen {
            module,
            title: self.t(module.text_key()),
            blocks,
        }
    }
}

/// `https://git.example.test/path` becomes `git.example.test`.
fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

/// Discovered apps are named after their host; show its first label as the title.
fn display_name(app: &App) -> &str {
    match app.source {
        AppSource::Discovered => app.name.split('.').next().unwrap_or(app.name.as_str()),
        _ => app.name.as_str(),
    }
}

/// What opens an app: the host in front of it, else its own address, and
/// nothing when only a cluster reaches that.
fn app_address(app: &App) -> Option<&str> {
    let own = Some(app.url.as_str()).filter(|url| !url.is_empty());
    let web = own.is_some_and(paapeos_core::config::is_http_url);
    app.found.address(own).or(own.filter(|_| !web))
}

#[allow(clippy::cast_precision_loss)]
fn used_percent(size: u64, avail: u64) -> Option<f64> {
    if size > 0 {
        Some((size.saturating_sub(avail) as f64 / size as f64 * 100.0).clamp(0.0, 100.0))
    } else {
        None
    }
}

fn grouped(checks: &[Check]) -> Vec<(&str, Vec<&Check>)> {
    let mut groups: Vec<(&str, Vec<&Check>)> = Vec::new();
    for check in checks {
        match groups.last_mut() {
            Some((group, members)) if *group == check.group => members.push(check),
            _ => groups.push((check.group.as_str(), vec![check])),
        }
    }
    groups
}

fn robustness_health(robustness: &str) -> Health {
    match robustness {
        "healthy" => Health::Up,
        "degraded" => Health::Degraded,
        "faulted" => Health::Down,
        _ => Health::Unknown,
    }
}

fn up_or_down(up: bool) -> Health {
    if up {
        Health::Up
    } else {
        Health::Down
    }
}

fn attention_card(tx: &Texts, item: &Attention) -> Card {
    if let Some(suggestion) = &item.suggestion {
        return Card {
            eyebrow: Some(tx.t(item.kind.text_key())),
            title: item.title.clone(),
            lines: vec![
                tx.t(suggestion.reason.text_key()),
                tx.t(suggestion.action.text_key()),
            ],
            status: Some(tx.status(item.severity)),
            url: Some(suggestion.workload.page_path()),
            ..Card::default()
        };
    }
    Card {
        eyebrow: Some(tx.t(item.kind.text_key())),
        title: if item.kind == AttentionKind::Provider {
            tx.t(item.module.text_key())
        } else {
            item.title.clone()
        },
        lines: if item.detail.is_empty() {
            Vec::new()
        } else {
            vec![item.detail.clone()]
        },
        status: Some(tx.status(item.severity)),
        module: Some(item.module),
        ..Card::default()
    }
}

/// A mark in a table: what is open beside stands out, and says where.
fn sign_in_cell(tx: &Texts, mark: &SignInMark) -> Cell {
    let (state, sentence) = crate::sign_in::words(tx.i18n, tx.lang, mark);
    let health = match mark.state {
        SignInState::Required => Health::Up,
        SignInState::Beside => Health::Down,
        _ => Health::Unknown,
    };
    match sentence {
        Some(sentence) => Cell::Warning {
            text: format!("{state}. {sentence}"),
        },
        None => Cell::Status {
            health,
            label: state,
        },
    }
}

fn apps_block(tx: &Texts, title: String, data: &Section<Vec<App>>) -> Block {
    tx.section(title, data, APPS_HINT.to_string(), |title, apps| {
        if apps.is_empty() {
            return tx.empty(title);
        }
        Block::Cards {
            title,
            style: CardStyle::Poster,
            cards: apps
                .iter()
                .map(|app| Card {
                    title: display_name(app).to_string(),
                    eyebrow: (!app.category.is_empty()).then(|| app.category.clone()),
                    // Someone may know an app is there and not where (ADR 49).
                    subtitle: (!app.url.is_empty())
                        .then(|| host_of(app_address(app).unwrap_or(&app.url)).to_string()),
                    status: Some(tx.status(app.health)),
                    lines: {
                        let machines = &app.found.machines;
                        let machines = (!machines.is_empty()).then(|| machines.join(", "));
                        let marked = app.sign_in.as_ref().map(|mark| {
                            let (state, sentence) = crate::sign_in::words(tx.i18n, tx.lang, mark);
                            [Some(state), sentence]
                        });
                        let marked = marked.into_iter().flatten().flatten();
                        marked.chain(machines).collect()
                    },
                    url: app_address(app).map(str::to_string),
                    ..Card::default()
                })
                .collect(),
        }
    })
}

fn machine_card(tx: &Texts, machine: &Machine) -> Card {
    Card {
        title: machine.name.clone(),
        status: Some(tx.status(up_or_down(machine.up))),
        meters: vec![
            Meter {
                label: tx.t("infra.cpu"),
                percent: machine.cpu_percent,
                ..Meter::default()
            },
            Meter {
                label: tx.t("infra.memory"),
                percent: machine.memory_percent,
                ..Meter::default()
            },
        ],
        footer: Some(match (machine.root_avail_bytes, machine.root_size_bytes) {
            (Some(avail), Some(size)) => format!(
                "{} {} {}",
                format::bytes(tx.lang, avail),
                tx.t("storage.free_of"),
                format::bytes(tx.lang, size)
            ),
            _ => tx.t("common.no_data"),
        }),
        ..Card::default()
    }
}

fn machines_block(tx: &Texts, data: &Section<Vec<Machine>>) -> Block {
    tx.section(
        tx.t("infra.machines"),
        data,
        tx.hint_for(Capability::Machines),
        |title, machines| {
            if machines.is_empty() {
                return tx.empty(title);
            }
            Block::Cards {
                title,
                style: CardStyle::Panel,
                cards: machines
                    .iter()
                    .map(|machine| machine_card(tx, machine))
                    .collect(),
            }
        },
    )
}

/// The overview screen: a headline with the overall health, what needs
/// attention, and cards that lead to the other modules.
///
/// # Examples
///
/// ```
/// use paapeos_app::screens::{overview, Texts};
/// use paapeos_app::Overview;
/// use paapeos_core::model::{Health, Module};
/// use paapeos_core::presentation::i18n::{I18n, Lang};
/// use paapeos_core::Section;
///
/// let i18n = I18n::load()?;
/// let tx = Texts { i18n: &i18n, lang: Lang::En, site: "homelab", adapters: &[], caller: None, asker: &paapeos_core::people::NOBODY };
/// let data = Overview {
///     health: Health::Up,
///     attention: Vec::new(),
///     checks: Section::NotConfigured,
///     machines: Section::Ready(Vec::new()),
///     apps: Section::Ready(Vec::new()),
///     sources: Vec::new(),
/// };
/// let screen = overview(&tx, &data);
/// assert_eq!(screen.module, Module::Overview);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn overview(tx: &Texts, data: &Overview) -> Screen {
    let headline = if data.attention.is_empty() {
        tx.t("overview.all_good")
    } else {
        tx.t("overview.needs_you")
    };
    let mut facts = Vec::new();
    if let Some(summary) = data.checks.ready() {
        facts.push(Fact {
            value: format!("{}/{}", summary.healthy, summary.total),
            label: tx.t("overview.checks_ok"),
        });
    }
    if let Some(machines) = data.machines.ready() {
        facts.push(Fact {
            value: format!(
                "{}/{}",
                machines.iter().filter(|machine| machine.up).count(),
                machines.len()
            ),
            label: tx.t("overview.machines_up"),
        });
    }
    facts.push(Fact {
        value: data.attention.len().to_string(),
        label: tx.t("overview.attention_count"),
    });
    let mut blocks = vec![Block::Hero {
        eyebrow: tx.site.to_string(),
        headline,
        health: data.health,
        facts,
    }];
    if !data.attention.is_empty() {
        blocks.push(Block::Cards {
            title: tx.t("overview.attention"),
            style: CardStyle::Alert,
            cards: data
                .attention
                .iter()
                .map(|item| attention_card(tx, item))
                .collect(),
        });
    }
    blocks.push(apps_block(tx, tx.t("nav.apps"), &data.apps));
    blocks.push(machines_block(tx, &data.machines));
    tx.screen(Module::Overview, blocks)
}

/// The apps screen: every app, declared or discovered, with whether it
/// answers.
pub fn apps(tx: &Texts, data: &Section<Vec<App>>) -> Screen {
    tx.screen(Module::Apps, vec![apps_block(tx, String::new(), data)])
}

/// The media screen: one block per media server, download client, media
/// manager and request manager.
pub fn media(tx: &Texts, data: &Media, followed: &[Option<Vec<Followed>>]) -> Screen {
    let mut blocks = Vec::new();
    let nothing = data.servers.is_empty()
        && data.downloads.is_empty()
        && data.wanted.is_empty()
        && data.requests.is_empty()
        && data.indexers.is_empty()
        && data.subtitles.is_empty();
    if nothing {
        blocks.push(tx.not_configured(String::new(), tx.hint_for(Capability::Media)));
    }
    for server in &data.servers {
        blocks.push(tx.section(
            format!("{} · {}", server.name, tx.t("media.playing")),
            &server.playing,
            tx.hint_for(Capability::Media),
            |title, playing| {
                if playing.is_empty() {
                    return tx.note(title, Tone::Empty, "media.nothing_playing");
                }
                Block::Cards {
                    title,
                    style: CardStyle::Panel,
                    cards: playing
                        .iter()
                        .map(|item| Card {
                            title: item.title.clone(),
                            status: item.state.as_ref().map(|state| Status {
                                health: Health::Up,
                                label: tx.known("playback", state),
                            }),
                            footer: Some(format!(
                                "{} · {}",
                                item.user.as_deref().unwrap_or("–"),
                                item.player.as_deref().unwrap_or("–")
                            )),
                            ..Card::default()
                        })
                        .collect(),
                }
            },
        ));
        blocks.push(tx.section(
            format!("{} · {}", server.name, tx.t("media.libraries")),
            &server.libraries,
            tx.hint_for(Capability::Media),
            |title, libraries| {
                if libraries.is_empty() {
                    return tx.empty(title);
                }
                Block::Cards {
                    title,
                    style: CardStyle::Poster,
                    cards: libraries
                        .iter()
                        .map(|library| Card {
                            title: library.title.clone(),
                            eyebrow: Some(tx.known("media.library", &library.kind)),
                            subtitle: Some(match library.items {
                                Some(items) => tx.count("media.items", items),
                                None => tx.t("common.no_data"),
                            }),
                            target: titles::library_target(server, library),
                            ..Card::default()
                        })
                        .collect(),
                }
            },
        ));
    }
    for source in &data.downloads {
        blocks.push(downloads_block(tx, source));
    }
    for source in &data.wanted {
        blocks.push(wanted_block(tx, source));
    }
    for (index, source) in data.requests.iter().enumerate() {
        let followed = followed.get(index).and_then(Option::as_deref);
        blocks.push(requests_block(tx, source, followed));
    }
    for source in &data.indexers {
        blocks.push(indexers_block(tx, source));
    }
    for source in &data.subtitles {
        blocks.push(subtitles_block(tx, source));
    }
    tx.screen(Module::Media, blocks)
}

/// The places inside the media (ADR 92) for a reader who has them: films and
/// series, and what was asked for.
#[must_use]
pub fn media_places(tx: &Texts, titles: bool, requests: bool) -> Option<Block> {
    let place = |key: &str, icon: &str, target: Target| Card {
        title: tx.t(key),
        icon: Some(icon.to_string()),
        target: Some(target),
        ..Card::default()
    };
    let titles = titles.then(|| place("titles.title", "media", Target::MediaHome));
    let requests = requests.then(|| place("requests.title", "requests", Target::MediaRequests));
    let cards: Vec<Card> = titles.into_iter().chain(requests).collect();
    (!cards.is_empty()).then(|| Block::Cards {
        title: String::new(),
        style: CardStyle::Row,
        cards,
    })
}

/// `3725` seconds as `1h 02m`.
fn duration(seconds: u64) -> String {
    let minutes = seconds / 60;
    match (minutes / 60 / 24, minutes / 60 % 24, minutes % 60) {
        (0, 0, 0) => format!("{seconds}s"),
        (0, 0, m) => format!("{m}m"),
        (0, h, m) => format!("{h}h {m:02}m"),
        (d, h, _) => format!("{d}d {h}h"),
    }
}

fn speed(tx: &Texts, bytes_per_second: u64) -> String {
    format!("{}/s", format::bytes(tx.lang, bytes_per_second))
}

fn downloads_block(tx: &Texts, source: &MediaSource<Downloads>) -> Block {
    tx.section(
        format!("{} · {}", source.name, tx.t("media.downloads")),
        &source.data,
        tx.hint_for(Capability::Downloads),
        |title, downloads| {
            let mut note = Vec::new();
            if let Some(transfer) = downloads.transfer {
                note.push(format!(
                    "↓ {} · ↑ {}",
                    speed(tx, transfer.download_bytes_per_second),
                    speed(tx, transfer.upload_bytes_per_second)
                ));
            }
            if downloads.total > downloads.items.len() as u64 {
                note.push(format!(
                    "{} {} {}",
                    downloads.items.len(),
                    tx.t("media.shown_of"),
                    downloads.total
                ));
            }
            if downloads.items.is_empty() {
                return Block::Notice {
                    title,
                    tone: Tone::Good,
                    text: tx.t("media.nothing_downloading"),
                    detail: (!note.is_empty()).then(|| note.join(" · ")),
                    code: None,
                };
            }
            Block::Table {
                title,
                note: (!note.is_empty()).then(|| note.join(" · ")),
                columns: vec![
                    Column::text(tx.t("media.title")),
                    Column::text(tx.t("media.progress")),
                    Column::number(tx.t("storage.size")),
                    Column::number(tx.t("media.speed")),
                    Column::number(tx.t("media.eta")),
                    Column::text(tx.t("infra.state")),
                ],
                rows: downloads
                    .items
                    .iter()
                    .map(|item| {
                        vec![
                            Cell::text(item.title.as_str()),
                            match item.progress_percent {
                                Some(percent) => Cell::Meter {
                                    percent,
                                    label: tx.t("media.progress"),
                                    limit: None,
                                    usual: None,
                                },
                                None => Cell::Empty,
                            },
                            match item.size_bytes {
                                Some(size) => Cell::text(format::bytes(tx.lang, size)),
                                None => Cell::Empty,
                            },
                            match item.download_bytes_per_second {
                                Some(rate) => Cell::text(speed(tx, rate)),
                                None => Cell::Empty,
                            },
                            match item.eta_seconds {
                                Some(eta) => Cell::text(duration(eta)),
                                None => Cell::Empty,
                            },
                            match &item.issue {
                                Some(issue) => Cell::Status {
                                    health: item.health(),
                                    label: issue.clone(),
                                },
                                None => Cell::text(item.state.as_str()),
                            },
                        ]
                    })
                    .collect(),
            }
        },
    )
}

fn wanted_block(tx: &Texts, source: &MediaSource<Wanted>) -> Block {
    tx.section(
        format!("{} · {}", source.name, tx.t("media.missing")),
        &source.data,
        tx.hint_for(Capability::Wanted),
        |title, wanted| {
            if wanted.items.is_empty() {
                return tx.note(title, Tone::Good, "media.nothing_missing");
            }
            Block::Table {
                title,
                note: Some(format!("{} {}", wanted.total, tx.t("media.missing_total"))),
                columns: vec![
                    Column::text(tx.t("media.title")),
                    Column::text(tx.t("media.detail")),
                    Column::text(tx.t("media.released")),
                ],
                rows: wanted
                    .items
                    .iter()
                    .map(|item| {
                        vec![
                            Cell::text(item.title.as_str()),
                            Cell::optional(item.detail.as_deref()),
                            when(item.released.as_ref()),
                        ]
                    })
                    .collect(),
            }
        },
    )
}

/// A request manager's requests. When they are followed (`followed`, the
/// source's own), each says where it is and leads to the requests, or to its
/// title once that opens; else what the manager listed.
fn requests_block(
    tx: &Texts,
    source: &MediaSource<Requests>,
    followed: Option<&[Followed]>,
) -> Block {
    tx.section(
        format!("{} · {}", source.name, tx.t("media.requests")),
        &source.data,
        tx.hint_for(Capability::Requests),
        |title, listed| {
            // Followed are the newest of all the managers together: a manager
            // with none among them still lists what waits.
            let followed = followed.filter(|own| !own.is_empty() || listed.items.is_empty());
            if followed.map_or(listed.items.is_empty(), <[Followed]>::is_empty) {
                return tx.note(title, Tone::Good, "media.no_requests");
            }
            let kind = |kind: &str| match kind {
                "movie" => tx.t("media.kind_movie"),
                "tv" => tx.t("media.kind_tv"),
                other => other.to_string(),
            };
            let mut columns = vec![
                Column::text(tx.t("media.title")),
                Column::text(tx.t("media.kind")),
                Column::text(tx.t("media.requested_by")),
                Column::text(tx.t("media.requested_at")),
            ];
            let rows = match followed {
                Some(followed) => {
                    columns.insert(2, Column::text(tx.t("requests.state_column")));
                    // What waits for approval first: the note counts it.
                    let (waiting, others): (Vec<_>, Vec<_>) = followed
                        .iter()
                        .partition(|item| item.state == Progress::Asked);
                    waiting
                        .into_iter()
                        .chain(others)
                        .take(REQUESTS_SHOWN)
                        .map(|item| {
                            let target = item.open.as_ref().map_or(Target::MediaRequests, |open| {
                                Target::MediaTitle {
                                    source: open.source.clone(),
                                    item: open.item.clone(),
                                }
                            });
                            vec![
                                Cell::Open {
                                    text: item.title.clone(),
                                    target,
                                },
                                Cell::text(match item.kind {
                                    RequestKind::Movie => kind("movie"),
                                    RequestKind::Tv => kind("tv"),
                                }),
                                Cell::text(requests::state_words(tx, item)),
                                Cell::optional(item.asked_by.as_deref()),
                                when(item.asked_at.as_ref()),
                            ]
                        })
                        .collect()
                }
                None => listed
                    .items
                    .iter()
                    .map(|item| {
                        vec![
                            Cell::text(item.title.as_str()),
                            Cell::text(kind(&item.kind)),
                            Cell::optional(item.requested_by.as_deref()),
                            when(item.requested_at.as_ref()),
                        ]
                    })
                    .collect(),
            };
            Block::Table {
                title,
                note: Some(format!(
                    "{} {}",
                    listed.pending,
                    tx.t("media.pending_total")
                )),
                columns,
                rows,
            }
        },
    )
}

fn indexers_block(tx: &Texts, source: &MediaSource<Indexers>) -> Block {
    tx.section(
        format!("{} \u{2014} {}", source.name, tx.t("media.indexers")),
        &source.data,
        tx.hint_for(Capability::Indexers),
        |title, indexers| {
            let counts = format!(
                "{} {} {} {}",
                indexers.enabled,
                tx.t("media.of"),
                indexers.total,
                tx.t("media.indexers_enabled")
            );
            let issues = (!indexers.issues.is_empty()).then(|| {
                format!(
                    "{}: {}",
                    tx.t("media.issues"),
                    indexers.issues.join(" \u{2014} ")
                )
            });
            if indexers.failing.is_empty() {
                return match issues {
                    Some(issues) => Block::Notice {
                        title,
                        tone: Tone::Empty,
                        text: tx.t("media.indexers_failing"),
                        detail: Some(format!("{counts} \u{00b7} {issues}")),
                        code: None,
                    },
                    None => Block::Notice {
                        title,
                        tone: Tone::Good,
                        text: tx.t("media.indexers_ok"),
                        detail: Some(counts),
                        code: None,
                    },
                };
            }
            let note = match issues {
                Some(issues) => format!("{counts} \u{00b7} {issues}"),
                None => counts,
            };
            Block::Table {
                title,
                note: Some(note),
                columns: vec![
                    Column::text(tx.t("media.indexer")),
                    Column::text(tx.t("media.disabled_until")),
                    Column::text(tx.t("media.last_failure")),
                ],
                rows: indexers
                    .failing
                    .iter()
                    .map(|failure| {
                        vec![
                            Cell::text(failure.name.as_str()),
                            when(failure.disabled_until.as_ref()),
                            when(failure.last_failure.as_ref()),
                        ]
                    })
                    .collect(),
            }
        },
    )
}

fn subtitles_block(tx: &Texts, source: &MediaSource<Subtitles>) -> Block {
    tx.section(
        format!("{} \u{2014} {}", source.name, tx.t("media.subtitles")),
        &source.data,
        tx.hint_for(Capability::Subtitles),
        |title, subtitles| {
            let mut notes = Vec::new();
            if subtitles.episodes > 0 {
                notes.push(tx.count("media.episodes_missing", subtitles.episodes));
            }
            if subtitles.movies > 0 {
                notes.push(tx.count("media.movies_missing", subtitles.movies));
            }
            if subtitles.provider_issues > 0 {
                notes.push(tx.count("media.subtitle_providers", subtitles.provider_issues));
            }
            let health: Vec<String> = subtitles
                .health
                .iter()
                .filter_map(|issue| match (&issue.object, &issue.issue) {
                    (Some(object), Some(issue)) => Some(format!("{object}: {issue}")),
                    (Some(object), None) => Some(object.clone()),
                    (None, Some(issue)) => Some(issue.clone()),
                    (None, None) => None,
                })
                .collect();
            if !health.is_empty() {
                notes.push(format!(
                    "{}: {}",
                    tx.t("media.issues"),
                    health.join(" \u{2014} ")
                ));
            }
            if subtitles.wanted.is_empty() {
                return if notes.is_empty() {
                    tx.note(title, Tone::Good, "media.subtitles_ok")
                } else {
                    Block::Notice {
                        title,
                        tone: Tone::Empty,
                        text: tx.t("media.subtitles_ok"),
                        detail: Some(notes.join(" \u{00b7} ")),
                        code: None,
                    }
                };
            }
            Block::Table {
                title,
                note: (!notes.is_empty()).then(|| notes.join(" \u{00b7} ")),
                columns: vec![
                    Column::text(tx.t("media.title")),
                    Column::text(tx.t("media.subtitle_episode")),
                    Column::text(tx.t("media.subtitle_languages")),
                ],
                rows: subtitles
                    .wanted
                    .iter()
                    .map(|item| {
                        let languages = item.languages.join(", ");
                        vec![
                            Cell::text(item.title.as_str()),
                            Cell::optional(item.detail.as_deref()),
                            Cell::optional(Some(languages.as_str())),
                        ]
                    })
                    .collect(),
            }
        },
    )
}

/// The code screen: the repositories of every code host.
pub fn code(tx: &Texts, data: &Code) -> Screen {
    let mut blocks = Vec::new();
    if data.hosts.is_empty() {
        blocks.push(tx.not_configured(String::new(), tx.hint_for(Capability::Code)));
    }
    for host in &data.hosts {
        blocks.push(tx.section(
            host.name.clone(),
            &host.repositories,
            tx.hint_for(Capability::Code),
            |title, repositories| {
                if repositories.is_empty() {
                    return tx.empty(title);
                }
                Block::Table {
                    title,
                    note: None,
                    columns: vec![
                        Column::text(tx.t("code.repository")),
                        Column::text(tx.t("code.description")),
                        Column::text(tx.t("code.visibility")),
                        Column::number(tx.t("code.issues")),
                        Column::text(tx.t("code.updated")),
                    ],
                    rows: repositories
                        .iter()
                        .map(|repository| {
                            vec![
                                Cell::link(
                                    repository.full_name.as_str(),
                                    Some(repository.url.as_str()),
                                ),
                                Cell::optional(Some(repository.description.as_str())),
                                Cell::text(if repository.private {
                                    tx.t("code.private")
                                } else {
                                    tx.t("code.public")
                                }),
                                Cell::text(repository.open_issues.to_string()),
                                match &repository.updated_at {
                                    Some(when) => Cell::text(format::timestamp(when)),
                                    None => Cell::Empty,
                                },
                            ]
                        })
                        .collect(),
                }
            },
        ));
    }
    tx.screen(Module::Code, blocks)
}

fn workload_line(tx: &Texts, reference: &str, workload: Option<&Workload>) -> String {
    let state = match workload {
        Some(workload) => format!(
            "{}/{} {}",
            workload.ready,
            workload.desired,
            tx.t("agents.ready")
        ),
        None => tx.t("agents.workload_missing"),
    };
    format!("{} {reference} · {state}", tx.t("agents.workload"))
}

fn agent_card(tx: &Texts, agent: &Agent) -> Card {
    Card {
        title: agent.name.clone(),
        status: Some(tx.status(agent.health)),
        lines: if agent.role.is_empty() {
            Vec::new()
        } else {
            vec![agent.role.clone()]
        },
        footer: agent
            .workload_ref
            .as_deref()
            .map(|reference| workload_line(tx, reference, agent.workload.as_ref())),
        action: agent.url.as_ref().map(|url| Action {
            label: tx.t("agents.open"),
            url: url.clone(),
        }),
        ..Card::default()
    }
}

/// The agents screen: every declared AI agent and whether it answers.
pub fn agents(tx: &Texts, data: &Section<Vec<Agent>>) -> Screen {
    let block = tx.section(
        String::new(),
        data,
        AGENTS_HINT.to_string(),
        |title, agents| {
            if agents.is_empty() {
                return tx.empty(title);
            }
            Block::Cards {
                title,
                style: CardStyle::Panel,
                cards: agents.iter().map(|agent| agent_card(tx, agent)).collect(),
            }
        },
    );
    tx.screen(Module::Agents, vec![block])
}

fn dns_cell(tx: &Texts, outcome: &DnsOutcome) -> Cell {
    match outcome {
        DnsOutcome::Addresses(addresses) => Cell::code(addresses.join(", ")),
        DnsOutcome::NotFound => Cell::Warning {
            text: tx.t("network.not_found"),
        },
        DnsOutcome::Failed(reason) => Cell::Warning {
            text: format!("{} ({reason})", tx.t("network.no_answer")),
        },
    }
}

/// The network screen: what each DNS server answers for each name, load
/// balancer addresses and HTTP routes.
pub fn network(tx: &Texts, data: &Network) -> Screen {
    let blocks = match &data.dns {
        Section::NotConfigured => {
            vec![tx.not_configured(tx.t("network.resolvers"), NETWORK_HINT.to_string())]
        }
        Section::Failed(error) => vec![tx.failed(tx.t("network.resolvers"), error)],
        Section::Ready(dns) => {
            let resolvers = Block::Table {
                title: tx.t("network.resolvers"),
                note: None,
                columns: vec![
                    Column::text(tx.t("infra.name")),
                    Column::text(tx.t("network.address")),
                    Column::text(tx.t("infra.state")),
                ],
                rows: dns
                    .resolvers
                    .iter()
                    .map(|resolver| {
                        vec![
                            Cell::text(resolver.name.as_str()),
                            Cell::code(resolver.address.as_str()),
                            tx.status_cell(resolver.health),
                        ]
                    })
                    .collect(),
            };
            let names = if dns.names.is_empty() {
                tx.empty(tx.t("network.names"))
            } else {
                let mut columns = vec![Column::text(tx.t("infra.name"))];
                columns.extend(
                    dns.resolvers
                        .iter()
                        .map(|resolver| Column::text(resolver.name.as_str())),
                );
                columns.push(Column::text(tx.t("infra.state")));
                Block::Table {
                    title: tx.t("network.names"),
                    note: Some(tx.t("network.note")),
                    columns,
                    rows: dns
                        .names
                        .iter()
                        .map(|name| {
                            let mut row = vec![Cell::text(name.name.as_str())];
                            row.extend(
                                name.answers
                                    .iter()
                                    .map(|answer| dns_cell(tx, &answer.outcome)),
                            );
                            row.push(tx.status_cell(name.health));
                            row
                        })
                        .collect(),
                }
            };
            vec![resolvers, names]
        }
    };
    let mut blocks = blocks;
    blocks.extend(load_balancers_block(tx, &data.load_balancers));
    blocks.extend(ingresses_block(tx, &data.ingresses));
    blocks.extend(source_failures(tx, &data.sources));
    tx.screen(Module::Network, blocks)
}

fn load_balancers_block(tx: &Texts, data: &Section<Vec<LoadBalancer>>) -> Option<Block> {
    tx.extra(tx.t("network.load_balancers"), data, |title, balancers| {
        Block::Table {
            title,
            note: None,
            columns: vec![
                Column::text(tx.t("infra.name")),
                Column::text(tx.t("infra.namespace")),
                Column::text(tx.t("network.address")),
                Column::text(tx.t("network.ports")),
                Column::text(tx.t("infra.state")),
            ],
            rows: balancers
                .iter()
                .map(|balancer| {
                    vec![
                        Cell::text(balancer.name.as_str()),
                        Cell::text(balancer.namespace.as_str()),
                        if balancer.addresses.is_empty() {
                            Cell::Warning {
                                text: tx.t("network.pending_address"),
                            }
                        } else {
                            Cell::code(balancer.addresses.join(", "))
                        },
                        Cell::Tags {
                            tags: balancer.ports.clone(),
                        },
                        tx.status_cell(balancer.health()),
                    ]
                })
                .collect(),
        }
    })
}

fn ingresses_block(tx: &Texts, data: &Section<Vec<IngressRoute>>) -> Option<Block> {
    tx.extra(tx.t("network.ingresses"), data, |title, routes| {
        Block::Table {
            title,
            note: None,
            columns: vec![
                Column::text(tx.t("infra.name")),
                Column::text(tx.t("infra.namespace")),
                Column::text(tx.t("network.hosts")),
                Column::text(tx.t("network.class")),
                Column::text(tx.t("network.tls")),
                Column::text(tx.t("network.address")),
            ],
            rows: routes
                .iter()
                .map(|route| {
                    vec![
                        Cell::text(route.name.as_str()),
                        Cell::text(route.namespace.as_str()),
                        Cell::Tags {
                            tags: route.hosts.clone(),
                        },
                        Cell::optional(route.class.as_deref()),
                        if route.tls {
                            Cell::text(tx.t("common.yes"))
                        } else {
                            Cell::Warning {
                                text: tx.t("common.no"),
                            }
                        },
                        if route.addresses.is_empty() {
                            Cell::Empty
                        } else {
                            Cell::code(route.addresses.join(", "))
                        },
                    ]
                })
                .collect(),
        }
    })
}

/// The infrastructure screen: the machines against their limits (ADR 88),
/// then the cluster. `kept` is the last day of each machine. `restartable`
/// says which workloads get a restart button; it is false for every workload
/// when the caller may not restart any.
pub fn infra(
    tx: &Texts,
    data: &Infra,
    kept: &machines::Kept,
    restartable: &dyn Fn(&Workload) -> bool,
) -> Screen {
    let nodes = tx.section(
        tx.t("infra.cluster_nodes"),
        &data.nodes,
        tx.hint_for(Capability::Cluster),
        |title, nodes| {
            if nodes.is_empty() {
                return tx.empty(title);
            }
            Block::Table {
                title,
                note: None,
                columns: vec![
                    Column::text(tx.t("infra.name")),
                    Column::text(tx.t("infra.roles")),
                    Column::text(tx.t("infra.version")),
                    Column::text(tx.t("infra.state")),
                ],
                rows: nodes
                    .iter()
                    .map(|node| {
                        vec![
                            Cell::text(node.name.as_str()),
                            Cell::text(node.roles.join(", ")),
                            Cell::text(node.version.as_str()),
                            tx.status_cell(up_or_down(node.ready)),
                        ]
                    })
                    .collect(),
            }
        },
    );
    let workloads = tx.section(
        tx.t("infra.workloads"),
        &data.workloads,
        tx.hint_for(Capability::Cluster),
        |title, workloads| {
            if workloads.is_empty() {
                return tx.empty(title);
            }
            let actions = workloads.iter().any(restartable);
            let several = workloads
                .iter()
                .any(|workload| workload.source != workloads[0].source);
            let mut columns = vec![Column::text(tx.t("infra.name"))];
            if several {
                columns.push(Column::text(tx.t("infra.source")));
            }
            columns.extend([
                Column::text(tx.t("infra.scope")),
                Column::text(tx.t("infra.kind")),
                Column::number(tx.t("infra.ready")),
                Column::text(tx.t("infra.state")),
            ]);
            if actions {
                columns.push(Column::text(tx.t("infra.actions")));
            }
            Block::Table {
                title,
                note: None,
                columns,
                rows: workloads
                    .iter()
                    .map(|workload| {
                        let page = workload
                            .can(WorkloadVerb::Diagnose)
                            .then(|| workload.reference().page_path());
                        let mut row = vec![Cell::link(workload.name.as_str(), page.as_deref())];
                        if several {
                            row.push(Cell::text(workload.source.as_str()));
                        }
                        row.extend([
                            Cell::text(workload.scope.as_str()),
                            Cell::text(tx.t(workload.kind.text_key())),
                            Cell::text(format!("{}/{}", workload.ready, workload.desired)),
                            tx.status_cell(workload.health()),
                        ]);
                        if actions {
                            row.push(restart_cell(tx, workload, restartable));
                        }
                        row
                    })
                    .collect(),
            }
        },
    );
    let map = Block::Cards {
        title: String::new(),
        style: CardStyle::Panel,
        cards: vec![Card {
            title: tx.t("topology.title"),
            subtitle: Some(tx.t("topology.subtitle")),
            target: Some(Target::Topology),
            ..Card::default()
        }],
    };
    let mut blocks = match &data.machines {
        Section::Ready(machines) => machines::overview(tx, machines, kept),
        _ => vec![machines_block(tx, &data.machines)],
    };
    blocks.extend([nodes, workloads]);
    blocks.extend(jobs_blocks(tx, &data.jobs));
    blocks.push(map);
    blocks.extend(source_failures(tx, &data.sources));
    tx.screen(Module::Infra, blocks)
}

fn when(timestamp: Option<&String>) -> Cell {
    match timestamp {
        Some(when) => Cell::text(format::timestamp(when)),
        None => Cell::Empty,
    }
}

/// Scheduled jobs (backups, repairs) and the runs that failed.
fn jobs_blocks(tx: &Texts, data: &Section<Jobs>) -> Vec<Block> {
    let jobs = match data {
        Section::Ready(jobs) => jobs,
        Section::NotConfigured => return Vec::new(),
        Section::Failed(error) => return vec![tx.failed(tx.t("jobs.scheduled"), error)],
    };
    let mut blocks = Vec::new();
    if !jobs.scheduled.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("jobs.scheduled"),
            note: Some(tx.t("jobs.note")),
            columns: vec![
                Column::text(tx.t("infra.name")),
                Column::text(tx.t("infra.namespace")),
                Column::text(tx.t("jobs.schedule")),
                Column::text(tx.t("jobs.last_run")),
                Column::text(tx.t("jobs.last_success")),
                Column::text(tx.t("infra.state")),
            ],
            rows: jobs
                .scheduled
                .iter()
                .map(|job| {
                    let state = if job.suspended {
                        Cell::Status {
                            health: Health::Unknown,
                            label: tx.t("jobs.suspended"),
                        }
                    } else if job.active > 0 {
                        Cell::Status {
                            health: Health::Up,
                            label: tx.t("jobs.running"),
                        }
                    } else {
                        tx.status_cell(job.health())
                    };
                    vec![
                        Cell::text(job.name.as_str()),
                        Cell::text(job.namespace.as_str()),
                        Cell::code(job.schedule.as_str()),
                        when(job.last_schedule.as_ref()),
                        when(job.last_success.as_ref()),
                        state,
                    ]
                })
                .collect(),
        });
    }
    if !jobs.failed.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("jobs.failed"),
            note: None,
            columns: vec![
                Column::text(tx.t("infra.name")),
                Column::text(tx.t("infra.namespace")),
                Column::text(tx.t("jobs.owner")),
                Column::text(tx.t("jobs.failed_at")),
                Column::text(tx.t("jobs.reason")),
            ],
            rows: jobs
                .failed
                .iter()
                .map(|job| {
                    vec![
                        Cell::text(job.name.as_str()),
                        Cell::text(job.namespace.as_str()),
                        Cell::optional(job.owner.as_deref()),
                        when(job.failed_at.as_ref()),
                        match &job.reason {
                            Some(reason) => Cell::Warning {
                                text: reason.clone(),
                            },
                            None => Cell::Empty,
                        },
                    ]
                })
                .collect(),
        });
    }
    blocks
}

fn restart_cell(tx: &Texts, workload: &Workload, restartable: &dyn Fn(&Workload) -> bool) -> Cell {
    if WorkloadKind::ALL.contains(&workload.kind) && restartable(workload) {
        Cell::Command {
            label: tx.t("action.restart"),
            command: Command::restart(workload.kind, &workload.reference()),
        }
    } else {
        Cell::Empty
    }
}

/// A notice for each source that failed while others of the same part
/// answered: what failed altogether is said by the part itself (ADR 24).
fn source_failures(tx: &Texts, sources: &[SourceOutcome]) -> Vec<Block> {
    sources
        .iter()
        .filter_map(|outcome| {
            let failure = outcome.section.failure()?;
            let others = sources
                .iter()
                .any(|other| other.part == outcome.part && other.section.ready().is_some());
            others.then(|| Block::Notice {
                title: format!("{} · {}", outcome.source, outcome.part),
                tone: Tone::Failed,
                text: tx.t("state.failed"),
                detail: None,
                code: Some(failure.message.clone()),
            })
        })
        .collect()
}

/// The storage screen: file systems, pools, disks, claims and volumes.
pub fn storage(tx: &Texts, data: &Storage) -> Screen {
    let filesystems = tx.section(
        tx.t("storage.filesystems"),
        &data.filesystems,
        tx.hint_for(Capability::Machines),
        |title, filesystems| {
            if filesystems.is_empty() {
                return tx.empty(title);
            }
            Block::Table {
                title,
                note: None,
                columns: vec![
                    Column::text(tx.t("storage.machine")),
                    Column::text(tx.t("storage.mountpoint")),
                    Column::text(tx.t("storage.type")),
                    Column::number(tx.t("storage.free")),
                    Column::number(tx.t("storage.size")),
                    Column::text(tx.t("storage.used")),
                ],
                rows: filesystems
                    .iter()
                    .map(|fs| {
                        vec![
                            Cell::text(fs.machine.as_str()),
                            Cell::code(fs.mountpoint.as_str()),
                            Cell::text(fs.fstype.as_str()),
                            Cell::text(format::bytes(tx.lang, fs.avail_bytes)),
                            Cell::text(format::bytes(tx.lang, fs.size_bytes)),
                            match used_percent(fs.size_bytes, fs.avail_bytes) {
                                Some(percent) => Cell::Meter {
                                    percent,
                                    label: tx.t("storage.used"),
                                    limit: None,
                                    usual: None,
                                },
                                None => Cell::Empty,
                            },
                        ]
                    })
                    .collect(),
            }
        },
    );
    let volumes = tx.section(
        tx.t("storage.volumes"),
        &data.volumes,
        tx.hint_for(Capability::Volumes),
        |title, volumes| {
            if volumes.is_empty() {
                return tx.empty(title);
            }
            Block::Table {
                title,
                note: None,
                columns: vec![
                    Column::text(tx.t("storage.volume")),
                    Column::text(tx.t("infra.namespace")),
                    Column::number(tx.t("storage.size")),
                    Column::number(tx.t("storage.replicas")),
                    Column::text(tx.t("infra.state")),
                    Column::text(tx.t("storage.robustness")),
                ],
                rows: volumes
                    .iter()
                    .map(|volume| {
                        vec![
                            Cell::text(volume.claim.as_deref().unwrap_or(&volume.name)),
                            Cell::optional(volume.namespace.as_deref()),
                            match volume.size_bytes {
                                Some(size) => Cell::text(format::bytes(tx.lang, size)),
                                None => Cell::Empty,
                            },
                            match volume.replicas {
                                Some(replicas) => Cell::text(replicas.to_string()),
                                None => Cell::Empty,
                            },
                            Cell::text(volume.state.as_str()),
                            tx.status_cell(robustness_health(&volume.robustness)),
                        ]
                    })
                    .collect(),
            }
        },
    );
    let mut blocks = vec![filesystems];
    blocks.extend(pools_block(tx, &data.pools));
    blocks.extend(disks_block(tx, &data.disks));
    blocks.extend(claims_block(tx, &data.claims));
    blocks.push(volumes);
    blocks.extend(source_failures(tx, &data.sources));
    tx.screen(Module::Storage, blocks)
}

fn optional_bytes(tx: &Texts, value: Option<u64>) -> Cell {
    match value {
        Some(bytes) => Cell::text(format::bytes(tx.lang, bytes)),
        None => Cell::Empty,
    }
}

fn pools_block(tx: &Texts, data: &Section<Vec<Pool>>) -> Option<Block> {
    tx.extra(tx.t("storage.pools"), data, |title, pools| Block::Table {
        title,
        note: None,
        columns: vec![
            Column::text(tx.t("storage.machine")),
            Column::text(tx.t("storage.pool")),
            Column::number(tx.t("storage.free")),
            Column::number(tx.t("storage.size")),
            Column::text(tx.t("infra.state")),
        ],
        rows: pools
            .iter()
            .map(|pool| {
                vec![
                    Cell::text(pool.machine.as_str()),
                    Cell::code(pool.name.as_str()),
                    optional_bytes(tx, pool.free_bytes),
                    optional_bytes(tx, pool.size_bytes),
                    Cell::Status {
                        health: pool.health(),
                        label: pool.state.clone(),
                    },
                ]
            })
            .collect(),
    })
}

fn disks_block(tx: &Texts, data: &Section<Vec<Disk>>) -> Option<Block> {
    tx.extra(tx.t("storage.disks"), data, |title, disks| Block::Table {
        title,
        note: Some(tx.t("storage.disks_note")),
        columns: vec![
            Column::text(tx.t("storage.machine")),
            Column::text(tx.t("storage.device")),
            Column::text(tx.t("storage.model")),
            Column::number(tx.t("storage.size")),
            Column::number(tx.t("storage.temperature")),
            Column::number(tx.t("storage.bad_sectors")),
            Column::number(tx.t("storage.power_on")),
            Column::text(tx.t("storage.smart")),
        ],
        rows: disks
            .iter()
            .map(|disk| {
                let sectors = match (disk.reallocated_sectors, disk.pending_sectors) {
                    (None, None) => Cell::Empty,
                    (reallocated, pending) => {
                        let total = reallocated.unwrap_or(0) + pending.unwrap_or(0);
                        if total > 0 {
                            Cell::Warning {
                                text: total.to_string(),
                            }
                        } else {
                            Cell::text("0")
                        }
                    }
                };
                vec![
                    Cell::text(disk.machine.as_str()),
                    Cell::code(disk.device.as_str()),
                    Cell::optional(disk.model.as_deref()),
                    optional_bytes(tx, disk.capacity_bytes),
                    match disk.temperature_celsius {
                        Some(celsius) => Cell::text(format!("{celsius:.0} °C")),
                        None => Cell::Empty,
                    },
                    sectors,
                    match disk.power_on_hours {
                        Some(hours) => Cell::text(format!("{hours} h")),
                        None => Cell::Empty,
                    },
                    tx.status_cell(disk.health()),
                ]
            })
            .collect(),
    })
}

fn claims_block(tx: &Texts, data: &Section<Vec<VolumeClaim>>) -> Option<Block> {
    tx.extra(tx.t("storage.claims"), data, |title, claims| Block::Table {
        title,
        note: None,
        columns: vec![
            Column::text(tx.t("storage.claim")),
            Column::text(tx.t("infra.namespace")),
            Column::text(tx.t("storage.class")),
            Column::number(tx.t("storage.size")),
            Column::text(tx.t("infra.state")),
        ],
        rows: claims
            .iter()
            .map(|claim| {
                vec![
                    Cell::text(claim.name.as_str()),
                    Cell::text(claim.namespace.as_str()),
                    Cell::optional(claim.storage_class.as_deref()),
                    optional_bytes(tx, claim.capacity_bytes.or(claim.requested_bytes)),
                    Cell::Status {
                        health: claim.health(),
                        label: claim.phase.clone(),
                    },
                ]
            })
            .collect(),
    })
}

/// The monitoring screen: firing alerts and health checks.
pub fn monitoring(tx: &Texts, data: &Monitoring) -> Screen {
    let mut blocks = vec![tx.section(
        tx.t("monitoring.alerts"),
        &data.alerts,
        tx.hint_for(Capability::Alerts),
        |title, alerts| {
            if alerts.is_empty() {
                return tx.note(title, Tone::Good, "monitoring.no_alerts");
            }
            Block::Cards {
                title,
                style: CardStyle::Alert,
                cards: alerts
                    .iter()
                    .map(|alert| {
                        let mut lines = Vec::new();
                        if !alert.summary.is_empty() {
                            lines.push(alert.summary.clone());
                        }
                        lines.push(format!(
                            "{} {}",
                            tx.t("monitoring.since"),
                            format::timestamp(&alert.since)
                        ));
                        Card {
                            eyebrow: Some(tx.known("severity", &alert.severity)),
                            title: alert.name.clone(),
                            lines,
                            status: Some(Status {
                                health: if alert.severity == "critical" {
                                    Health::Down
                                } else {
                                    Health::Degraded
                                },
                                label: tx.known("severity", &alert.severity),
                            }),
                            ..Card::default()
                        }
                    })
                    .collect(),
            }
        },
    )];
    let checks_title = tx.t("monitoring.checks");
    match &data.checks {
        Section::NotConfigured => {
            blocks.push(tx.not_configured(checks_title, tx.hint_for(Capability::Checks)))
        }
        Section::Failed(error) => blocks.push(tx.failed(checks_title, error)),
        Section::Ready(checks) if checks.is_empty() => blocks.push(tx.empty(checks_title)),
        Section::Ready(checks) => {
            for (group, members) in grouped(checks) {
                blocks.push(Block::Table {
                    title: if group.is_empty() {
                        checks_title.clone()
                    } else {
                        format!("{checks_title} · {group}")
                    },
                    note: None,
                    columns: vec![
                        Column::text(tx.t("infra.name")),
                        Column::number(tx.t("monitoring.response")),
                        Column::text(tx.t("infra.state")),
                    ],
                    rows: members
                        .iter()
                        .map(|check| {
                            vec![
                                Cell::text(check.name.as_str()),
                                match check.response_ms {
                                    Some(ms) => Cell::text(format!("{ms} ms")),
                                    None => Cell::Empty,
                                },
                                tx.status_cell(up_or_down(check.healthy)),
                            ]
                        })
                        .collect(),
                });
            }
        }
    }
    blocks.extend(source_failures(tx, &data.sources));
    tx.screen(Module::Monitoring, blocks)
}

/// The models screen: the models of every model server and hub.
pub fn machine_learning(tx: &Texts, data: &MachineLearning) -> Screen {
    let mut blocks = Vec::new();
    if data.sources.is_empty() {
        blocks.push(tx.not_configured(String::new(), tx.hint_for(Capability::Models)));
    }
    for source in &data.sources {
        blocks.push(tx.section(
            source.name.clone(),
            &source.models,
            tx.hint_for(Capability::Models),
            |title, models| {
                if models.is_empty() {
                    return tx.empty(title);
                }
                // A hub that reports what it really stores gets the columns
                // that tell a listed model from a stored one.
                let stores = models.iter().any(|model| model.stored_bytes.is_some());
                let mut columns = vec![
                    Column::text(tx.t("ml.model")),
                    Column::text(tx.t("ml.owner")),
                ];
                if stores {
                    columns.push(Column::number(tx.t("ml.stored")));
                    columns.push(Column::number(tx.t("ml.upstream")));
                    columns.push(Column::text(tx.t("ml.copy")));
                }
                let size = |bytes: Option<u64>| match bytes {
                    Some(bytes) => Cell::text(format::bytes(tx.lang, bytes)),
                    None => Cell::Empty,
                };
                Block::Table {
                    title,
                    note: stores.then(|| tx.t("ml.stored_note")),
                    columns,
                    rows: models
                        .iter()
                        .map(|model| {
                            let mut row = vec![
                                Cell::link(model.id.as_str(), model.url.as_deref()),
                                Cell::optional(model.owner.as_deref()),
                            ];
                            if stores {
                                row.push(size(model.stored_bytes));
                                row.push(size(model.total_bytes));
                                row.push(match (model.stored_bytes, model.copy_state.as_deref()) {
                                    (Some(0), _) => Cell::Warning {
                                        text: tx.t("ml.copy_none"),
                                    },
                                    (_, Some(state)) => Cell::text(state),
                                    (_, None) => Cell::Empty,
                                });
                            }
                            row
                        })
                        .collect(),
                }
            },
        ));
        blocks.extend(transfers_blocks(tx, source));
    }
    tx.screen(Module::Ml, blocks)
}

/// How many running transfers get a bar on the queue's card.
const RUNNING_BARS: usize = 3;

/// What a model source is fetching: a card with the counts and a link to
/// the source, then the transfers worth seeing first. Nothing for a source
/// without a queue; the error alone when the queue failed, so the models
/// above still show.
fn transfers_blocks(tx: &Texts, source: &ModelSource) -> Vec<Block> {
    let title = format!("{} · {}", source.name, tx.t("ml.transfers"));
    let queue = match &source.transfers {
        Section::NotConfigured => return Vec::new(),
        Section::Failed(error) => return vec![tx.failed(title, error)],
        Section::Ready(queue) => queue,
    };
    let mut lines: Vec<String> = [
        ("ml.transfers_queued", queue.queued),
        ("ml.transfers_deferred", queue.deferred),
        ("ml.transfers_failed", queue.failed),
        ("ml.transfers_done", queue.done),
    ]
    .into_iter()
    .filter(|(_, count)| *count > 0)
    .map(|(key, count)| tx.count(key, count))
    .collect();
    if queue.total > queue.items.len() as u64 {
        lines.push(format!(
            "{} {} {}",
            queue.items.len(),
            tx.t("media.shown_of"),
            queue.total
        ));
    }
    let health = if queue.failed > 0 {
        Health::Degraded
    } else {
        Health::Up
    };
    let card = Card {
        title: if queue.total == 0 {
            tx.t("ml.transfers_none")
        } else {
            tx.count("ml.transfers_running", queue.running)
        },
        status: Some(tx.status(health)),
        lines,
        meters: queue
            .items
            .iter()
            .filter(|item| item.state == ModelTransferState::Running)
            .take(RUNNING_BARS)
            .map(|item| Meter {
                label: item.file.clone().unwrap_or_else(|| item.model.clone()),
                percent: item.progress_percent(),
                ..Meter::default()
            })
            .collect(),
        footer: (!queue.complete).then(|| tx.t("ml.transfers_partial")),
        action: source.url.as_ref().map(|url| Action {
            label: tx.t("ml.transfers_open"),
            url: url.clone(),
        }),
        ..Card::default()
    };
    let mut blocks = vec![Block::Cards {
        title,
        style: CardStyle::Panel,
        cards: vec![card],
    }];
    if !queue.items.is_empty() {
        blocks.push(Block::Table {
            title: String::new(),
            note: None,
            columns: vec![
                Column::text(tx.t("ml.model")),
                Column::text(tx.t("ml.file")),
                Column::text(tx.t("infra.state")),
                Column::text(tx.t("media.progress")),
                Column::number(tx.t("storage.size")),
                Column::number(tx.t("media.speed")),
                Column::number(tx.t("media.eta")),
                Column::text(tx.t("ml.detail")),
            ],
            rows: queue
                .items
                .iter()
                .map(|item| transfer_row(tx, item))
                .collect(),
        });
    }
    blocks
}

fn transfer_row(tx: &Texts, item: &ModelTransfer) -> Vec<Cell> {
    let started = item.done_bytes.is_some_and(|done| done > 0);
    let waiting = item.state == ModelTransferState::Queued && !started;
    let size = match (item.done_bytes, item.total_bytes) {
        (Some(done), Some(total)) if started && item.state != ModelTransferState::Done => {
            format!(
                "{} / {}",
                format::bytes(tx.lang, done),
                format::bytes(tx.lang, total)
            )
        }
        (_, Some(total)) => format::bytes(tx.lang, total),
        (Some(done), None) => format::bytes(tx.lang, done),
        (None, None) => String::new(),
    };
    vec![
        Cell::link(item.model.as_str(), item.url.as_deref()),
        match &item.file {
            Some(file) => Cell::code(file.as_str()),
            None => Cell::Empty,
        },
        Cell::Status {
            health: item.state.health(),
            label: tx.t(&format!("ml.transfer.{}", item.state.slug())),
        },
        match item.progress_percent() {
            Some(percent) if !waiting => Cell::Meter {
                percent,
                label: tx.t("media.progress"),
                limit: None,
                usual: None,
            },
            _ => Cell::Empty,
        },
        Cell::optional(Some(size.as_str())),
        match item.bytes_per_second {
            Some(rate) => Cell::text(speed(tx, rate)),
            None => Cell::Empty,
        },
        match item.eta_seconds {
            Some(eta) => Cell::text(duration(eta)),
            None => Cell::Empty,
        },
        match (&item.issue, &item.finished_at) {
            (Some(issue), _) => Cell::Warning {
                text: issue.clone(),
            },
            (None, Some(at)) => Cell::text(format::timestamp(at)),
            (None, None) => Cell::Empty,
        },
    ]
}

/// The vault screen: whether the password vault answers, and its version.
/// Of the `services`, the vault's own says what opens it: this server may ask
/// it at an address that only a cluster reaches.
pub fn vault(tx: &Texts, data: &Vault, services: &[ServiceStatus]) -> Screen {
    let mut own = services.iter().map(|one| (&one.service, &one.found));
    let own = own.find(|(service, _)| service.capabilities.contains(&Capability::Vault));
    let nothing = paapeos_core::whereabouts::Found::default();
    let found = own.map_or(&nothing, |(_, found)| found);
    let block = tx.section(
        String::new(),
        &data.status,
        tx.hint_for(Capability::Vault),
        |title, status| Block::Cards {
            title,
            style: CardStyle::Panel,
            cards: vec![Card {
                title: found
                    .address(Some(&status.url))
                    .unwrap_or(&status.url)
                    .to_string(),
                status: Some(tx.status(Health::Up)),
                lines: status
                    .version
                    .iter()
                    .map(|version| format!("{} {version}", tx.t("vault.version")))
                    .collect(),
                footer: Some(tx.t("vault.note")),
                action: found.address(Some(&status.url)).map(|url| Action {
                    label: tx.t("vault.open"),
                    url: url.to_string(),
                }),
                ..Card::default()
            }],
        },
    );
    tx.screen(Module::Vault, vec![block])
}

const SERVICE_EXAMPLE: &str =
    "[[services]]\nid = \"metrics\"\nadapter = \"prometheus\"\nurl = \"http://prometheus:9090\"";

/// The service map: what is registered, what each service feeds, and the
/// kinds of service that can be added.
/// A service's recent health as a sparkline: up is 1, degraded ½, down 0.
fn trend_cell(tx: &Texts, samples: &[Health]) -> Cell {
    let points: Vec<Option<f64>> = samples
        .iter()
        .map(|health| match health {
            Health::Up => Some(1.0),
            Health::Degraded => Some(0.5),
            Health::Down => Some(0.0),
            _ => None,
        })
        .collect();
    let known: Vec<f64> = points.iter().flatten().copied().collect();
    if known.is_empty() {
        return Cell::Empty;
    }
    let up = known.iter().filter(|value| **value >= 1.0).count();
    // Counts of a few thousand samples at most: exact in an f64.
    #[allow(clippy::cast_precision_loss)]
    let percent = up as f64 * 100.0 / known.len() as f64;
    let label = tx
        .count("services.history_label", known.len() as u64)
        .replace("{percent}", &format::percent(percent));
    Cell::Trend { points, label }
}

/// What opens a service: the host in front of it, else its own address. One
/// that is no page (`smb://`) is still where it answers.
fn service_address(status: &ServiceStatus) -> Option<&str> {
    let own = status.service.url.as_deref();
    let web = own.is_some_and(paapeos_core::config::is_http_url);
    status.found.address(own).or(own.filter(|_| !web))
}

/// The service map: every registered service, its adapter, the modules it
/// feeds, whether it answers and, when a history is kept, its latest health
/// samples (`trends`, by service id, oldest first).
pub fn services(
    tx: &Texts,
    services: &[ServiceStatus],
    trends: &HashMap<String, Vec<Health>>,
    sign_ins: &[SignIn],
) -> Screen {
    let mark_of = |id: &str| {
        sign_ins
            .iter()
            .find(|seen| matches!(&seen.of, Of::Service(of) if of == id))
    };
    // The column is there only when an entry names one of these.
    let marked = services
        .iter()
        .any(|status| mark_of(&status.service.id).is_some());
    let mut blocks = Vec::new();
    if services.is_empty() {
        blocks.push(Block::Notice {
            title: tx.t("services.registered"),
            tone: Tone::NotConfigured,
            text: tx.t("services.none"),
            detail: None,
            code: Some(SERVICE_EXAMPLE.to_string()),
        });
    } else {
        blocks.push(Block::Table {
            title: tx.t("services.registered"),
            note: None,
            columns: vec![
                Column::text(tx.t("services.service")),
                Column::text(tx.t("services.id")),
                Column::text(tx.t("services.adapter")),
                Column::text(tx.t("services.feeds")),
                Column::text(tx.t("services.runs_on")),
                Column::text(tx.t("services.machine")),
                Column::text(tx.t("services.address")),
                Column::text(tx.t("services.state")),
            ]
            .into_iter()
            .chain(marked.then(|| Column::text(tx.t("forward.column.sign_in"))))
            .chain((!trends.is_empty()).then(|| Column::text(tx.t("services.history"))))
            .collect(),
            rows: services
                .iter()
                .map(|status| {
                    let service = &status.service;
                    let feeds: Vec<String> = service
                        .modules
                        .iter()
                        .map(|module| tx.t(module.text_key()))
                        .collect();
                    let mut row = vec![
                        Cell::link(service.name.as_str(), service_address(status)),
                        Cell::code(service.id.as_str()),
                        Cell::code(service.adapter.as_str()),
                        if feeds.is_empty() {
                            Cell::Empty
                        } else {
                            Cell::Tags { tags: feeds }
                        },
                        Cell::optional(service.runs_on.as_deref()),
                        Cell::text(if status.found.machines.is_empty() {
                            tx.t("services.not_known")
                        } else {
                            status.found.machines.join(", ")
                        }),
                        service_address(status)
                            .and_then(paapeos_core::whereabouts::short)
                            .map_or(Cell::Empty, Cell::code),
                        tx.status_cell(status.health),
                    ];
                    if marked {
                        row.push(
                            mark_of(&service.id)
                                .map_or(Cell::Empty, |seen| sign_in_cell(tx, &seen.mark())),
                        );
                    }
                    if !trends.is_empty() {
                        row.push(
                            trends
                                .get(&service.id)
                                .map_or(Cell::Empty, |samples| trend_cell(tx, samples)),
                        );
                    }
                    row
                })
                .collect(),
        });
    }
    if !tx.adapters.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("services.adapters"),
            note: None,
            columns: vec![
                Column::text(tx.t("services.adapter")),
                Column::text(tx.t("services.what")),
                Column::text(tx.t("services.provides")),
                Column::text(tx.t("services.options")),
            ],
            rows: tx
                .adapters
                .iter()
                .map(|adapter| {
                    let provides: Vec<String> = adapter
                        .capabilities
                        .iter()
                        .map(|capability| tx.capability(*capability))
                        .collect();
                    vec![
                        Cell::code(adapter.name.as_str()),
                        Cell::text(tx.adapter_summary(adapter)),
                        if provides.is_empty() {
                            Cell::Empty
                        } else {
                            Cell::Tags { tags: provides }
                        },
                        if adapter.options.is_empty() {
                            Cell::Empty
                        } else {
                            Cell::code(adapter.options.join(", "))
                        },
                    ]
                })
                .collect(),
        });
    }
    tx.screen(Module::Services, blocks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CheckSummary, Dns};
    use paapeos_core::api::Networking;
    use paapeos_core::service::{ServiceInfo, TokenUse};

    fn adapter(name: &'static str, capability: Capability) -> AdapterInfo {
        AdapterInfo {
            name: name.to_string(),
            summary: "Reads things".to_string(),
            capabilities: vec![capability],
            needs_url: true,
            options: Vec::new(),
            token: TokenUse::Optional,
            accounts: Default::default(),
        }
    }

    fn with<R>(lang: Lang, adapters: &[AdapterInfo], run: impl FnOnce(&Texts) -> R) -> R {
        let i18n = I18n::load().unwrap();
        run(&Texts {
            i18n: &i18n,
            lang,
            site: "Home lab",
            adapters,
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        })
    }

    fn status(id: &str, url: Option<&str>) -> ServiceStatus {
        ServiceStatus {
            service: ServiceInfo {
                place: None,
                id: id.to_string(),
                name: id.to_uppercase(),
                adapter: "films".to_string(),
                capabilities: vec![Capability::Media],
                modules: vec![Module::Media],
                url: url.map(str::to_string),
                runs_on: None,
                health_url: None,
            },
            health: Health::Up,
            found: Default::default(),
        }
    }

    fn nothing_configured() -> Vec<Screen> {
        with(Lang::En, &[adapter("films", Capability::Media)], |tx| {
            vec![
                overview(
                    tx,
                    &Overview {
                        health: Health::Up,
                        attention: Vec::new(),
                        checks: Section::<CheckSummary>::NotConfigured,
                        machines: Section::NotConfigured,
                        apps: Section::NotConfigured,
                        sources: Vec::new(),
                    },
                ),
                apps(tx, &Section::NotConfigured),
                media(
                    tx,
                    &Media {
                        servers: Vec::new(),
                        downloads: Vec::new(),
                        wanted: Vec::new(),
                        requests: Vec::new(),
                        indexers: Vec::new(),
                        subtitles: Vec::new(),
                    },
                    &[],
                ),
                code(tx, &Code { hosts: Vec::new() }),
                agents(tx, &Section::NotConfigured),
                network(
                    tx,
                    &Network {
                        dns: Section::<Dns>::NotConfigured,
                        load_balancers: Section::NotConfigured,
                        ingresses: Section::NotConfigured,
                        sources: Vec::new(),
                        filters: Vec::new(),
                        access: Vec::new(),
                        firewalls: Vec::new(),
                    },
                ),
                networking::screen(tx, &Networking::default()),
                infra(
                    tx,
                    &Infra {
                        machines: Section::NotConfigured,
                        nodes: Section::NotConfigured,
                        workloads: Section::NotConfigured,
                        jobs: Section::NotConfigured,
                        sources: Vec::new(),
                    },
                    &machines::Kept::default(),
                    &|_| false,
                ),
                storage(
                    tx,
                    &Storage {
                        filesystems: Section::NotConfigured,
                        pools: Section::NotConfigured,
                        disks: Section::NotConfigured,
                        claims: Section::NotConfigured,
                        volumes: Section::NotConfigured,
                        sources: Vec::new(),
                    },
                ),
                monitoring(
                    tx,
                    &Monitoring {
                        alerts: Section::NotConfigured,
                        checks: Section::NotConfigured,
                        sources: Vec::new(),
                    },
                ),
                machine_learning(
                    tx,
                    &MachineLearning {
                        sources: Vec::new(),
                    },
                ),
                vault(
                    tx,
                    &Vault {
                        status: Section::NotConfigured,
                    },
                    &[],
                ),
                services(tx, &[], &HashMap::new(), &[]),
                pool::overview(tx, &pool::PoolOverview::off(0)),
                security::overview(tx, &paapeos_core::exposure::View::default()),
            ]
        })
    }

    #[test]
    fn every_module_has_a_screen_that_says_what_is_missing() {
        let screens = nothing_configured();
        assert_eq!(screens.len(), Module::ALL.len());
        for module in Module::ALL {
            let screen = screens
                .iter()
                .find(|screen| screen.module == module)
                .unwrap_or_else(|| panic!("no screen for {}", module.slug()));
            assert!(!screen.title.is_empty());
            assert!(!screen.blocks.is_empty(), "{}", module.slug());
        }
        let unconfigured = screens
            .iter()
            .flat_map(|screen| &screen.blocks)
            .filter(|block| {
                matches!(
                    block,
                    Block::Notice {
                        tone: Tone::NotConfigured,
                        code: Some(_),
                        ..
                    }
                )
            })
            .count();
        assert!(unconfigured >= 11, "only {unconfigured} hints");
    }

    #[test]
    fn hints_come_from_the_adapter_registry() {
        let adapters = [
            adapter("films", Capability::Media),
            adapter("shows", Capability::Media),
            adapter("repos", Capability::Code),
        ];
        with(Lang::En, &adapters, |tx| {
            assert!(tx
                .hint_for(Capability::Media)
                .contains("adapter = \"films\"   # or: shows"));
            assert!(tx
                .hint_for(Capability::Code)
                .ends_with("adapter = \"repos\""));
            assert!(tx.hint_for(Capability::Vault).contains("adapter = \"...\""));
        });
    }

    #[test]
    fn the_overview_opens_with_a_headline_in_the_reader_language() {
        let i18n = I18n::load().unwrap();
        for lang in Lang::ALL {
            let screen = with(lang, &[], |tx| {
                overview(
                    tx,
                    &Overview {
                        health: Health::Up,
                        attention: Vec::new(),
                        checks: Section::Ready(CheckSummary {
                            healthy: 3,
                            total: 4,
                        }),
                        machines: Section::NotConfigured,
                        apps: Section::NotConfigured,
                        sources: Vec::new(),
                    },
                )
            });
            let Block::Hero {
                eyebrow,
                headline,
                facts,
                ..
            } = &screen.blocks[0]
            else {
                panic!("the overview opens with a hero");
            };
            assert_eq!(eyebrow, "Home lab");
            assert_eq!(headline, i18n.t(lang, "overview.all_good"));
            assert_eq!(facts[0].value, "3/4");
        }
    }

    #[test]
    fn the_map_names_modules_in_the_reader_language() {
        let i18n = I18n::load().unwrap();
        let screen = with(Lang::Pt, &[], |tx| {
            services(
                tx,
                &[status("films", Some("http://m"))],
                &HashMap::new(),
                &[],
            )
        });
        let Block::Table { rows, .. } = &screen.blocks[0] else {
            panic!("a table of services");
        };
        assert_eq!(
            rows[0][0],
            Cell::Link {
                text: "FILMS".to_string(),
                url: "http://m".to_string()
            }
        );
        assert_eq!(
            rows[0][3],
            Cell::Tags {
                tags: vec![i18n.t(Lang::Pt, "nav.media").to_string()]
            }
        );
    }

    #[test]
    fn an_empty_registry_says_how_to_add_a_service() {
        let screen = with(Lang::En, &[], |tx| services(tx, &[], &HashMap::new(), &[]));
        assert!(matches!(
            &screen.blocks[0],
            Block::Notice { tone: Tone::NotConfigured, code: Some(code), .. } if code.contains("[[services]]")
        ));
    }

    #[test]
    fn every_capability_has_a_name_in_every_language() {
        let i18n = I18n::load().unwrap();
        for lang in Lang::ALL {
            for capability in Capability::ALL {
                let key = format!("capability.{}", capability.slug());
                assert!(i18n.has(lang, &key), "{key} in {}", lang.code());
            }
        }
    }

    #[test]
    fn every_text_key_used_by_the_screens_is_translated() {
        const NAMESPACES: [&str; 17] = [
            "media",
            "code",
            "agents",
            "network",
            "nav",
            "state",
            "overview",
            "infra",
            "storage",
            "monitoring",
            "ml",
            "vault",
            "services",
            "common",
            "attention",
            "health",
            "capability",
        ];
        let i18n = I18n::load().unwrap();
        let source = include_str!("screens.rs");
        let mut found = 0;
        for literal in source.split('"') {
            let Some((namespace, rest)) = literal.split_once('.') else {
                continue;
            };
            let is_key = NAMESPACES.contains(&namespace)
                && !rest.is_empty()
                && rest
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c == '_' || c == '.');
            if is_key {
                found += 1;
                for lang in Lang::ALL {
                    // A key, or the prefix of counted forms and known codes.
                    let prefix = format!("{literal}.");
                    assert!(
                        i18n.has(lang, literal)
                            || i18n.keys(lang).iter().any(|key| key.starts_with(&prefix)),
                        "{literal} missing in {}",
                        lang.code()
                    );
                }
            }
        }
        assert!(found > 60, "the scan found only {found} keys");
    }

    #[test]
    fn discovered_apps_show_the_first_label_of_their_host() {
        let app = |name: &str, source: AppSource| App {
            place: None,
            name: name.to_string(),
            url: format!("https://{name}/path?x=1"),
            category: String::new(),
            source,
            health: Health::Unknown,
            sign_in: None,
            found: Default::default(),
        };
        assert_eq!(
            display_name(&app("git.example.test", AppSource::Discovered)),
            "git"
        );
        assert_eq!(
            display_name(&app("My Wiki", AppSource::Declared)),
            "My Wiki"
        );
        assert_eq!(
            host_of(&app("git.example.test", AppSource::Discovered).url),
            "git.example.test"
        );
    }

    #[test]
    fn used_space_is_a_percentage_of_size() {
        assert_eq!(used_percent(100, 25), Some(75.0));
        assert_eq!(used_percent(0, 0), None);
    }

    #[test]
    fn checks_are_grouped_in_order() {
        let check = |group: &str, name: &str| Check {
            group: group.to_string(),
            name: name.to_string(),
            healthy: true,
            response_ms: None,
            checked_at: None,
        };
        let checks = vec![check("a", "1"), check("a", "2"), check("b", "3")];
        let groups = grouped(&checks);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].1.len(), 2);
        assert_eq!(groups[1].0, "b");
    }

    fn table_titles(screen: &Screen) -> Vec<&str> {
        screen
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Table { title, .. } | Block::Notice { title, .. } => Some(title.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn storage_shows_pools_disks_and_claims_only_when_there_are_some() {
        use paapeos_core::model::{Pool, VolumeClaim};
        let pool = Pool {
            machine: "nas".to_string(),
            name: "tank".to_string(),
            state: "online".to_string(),
            size_bytes: Some(1000),
            free_bytes: Some(400),
        };
        let claim = VolumeClaim {
            namespace: "db".to_string(),
            name: "data".to_string(),
            storage_class: Some("nfs".to_string()),
            capacity_bytes: Some(1024),
            requested_bytes: Some(1024),
            phase: "Bound".to_string(),
            volume: None,
        };
        let screen = with(Lang::En, &[], |tx| {
            storage(
                tx,
                &Storage {
                    filesystems: Section::Ready(Vec::new()),
                    pools: Section::Ready(vec![pool]),
                    disks: Section::Ready(Vec::new()),
                    claims: Section::Ready(vec![claim]),
                    volumes: Section::NotConfigured,
                    sources: Vec::new(),
                },
            )
        });
        let titles = table_titles(&screen);
        assert!(titles.contains(&"Storage pools"), "{titles:?}");
        assert!(titles.contains(&"Storage claims"), "{titles:?}");
        assert!(!titles.contains(&"Disks"), "no SMART metrics, no block");
    }

    #[test]
    fn infra_lists_scheduled_and_failed_jobs() {
        use paapeos_core::model::{FailedJob, ScheduledJob};
        let jobs = Jobs {
            scheduled: vec![ScheduledJob {
                namespace: "db".to_string(),
                name: "backup".to_string(),
                schedule: "0 3 * * *".to_string(),
                suspended: true,
                active: 0,
                last_schedule: Some("2026-01-02T03:00:00Z".to_string()),
                last_success: None,
                last_failure: None,
            }],
            failed: vec![FailedJob {
                namespace: "web".to_string(),
                name: "migrate".to_string(),
                owner: None,
                failed_at: None,
                reason: Some("DeadlineExceeded".to_string()),
            }],
        };
        let screen = with(Lang::Pt, &[], |tx| {
            infra(
                tx,
                &Infra {
                    machines: Section::NotConfigured,
                    nodes: Section::NotConfigured,
                    workloads: Section::NotConfigured,
                    jobs: Section::Ready(jobs),
                    sources: Vec::new(),
                },
                &machines::Kept::default(),
                &|_| false,
            )
        });
        let titles = table_titles(&screen);
        assert!(titles.contains(&"Tarefas agendadas"), "{titles:?}");
        assert!(titles.contains(&"Tarefas com falha"), "{titles:?}");
        let json = serde_json::to_string(&screen).unwrap();
        assert!(json.contains("Suspensa"));
    }

    #[test]
    fn network_lists_load_balancers_and_ingresses() {
        use paapeos_core::model::LoadBalancer;
        let screen = with(Lang::En, &[], |tx| {
            network(
                tx,
                &Network {
                    dns: Section::NotConfigured,
                    load_balancers: Section::Ready(vec![LoadBalancer {
                        namespace: "dns".to_string(),
                        name: "resolver".to_string(),
                        addresses: Vec::new(),
                        ports: vec!["53/UDP".to_string()],
                    }]),
                    ingresses: Section::Failed("kubernetes: HTTP 403".into()),
                    sources: Vec::new(),
                    filters: Vec::new(),
                    access: Vec::new(),
                    firewalls: Vec::new(),
                },
            )
        });
        let titles = table_titles(&screen);
        assert!(titles.contains(&"Load balancer addresses"), "{titles:?}");
        assert!(titles.contains(&"Ingress routes"), "a failure is shown");
        let json = serde_json::to_string(&screen).unwrap();
        assert!(json.contains("waiting for an address"));
    }

    #[test]
    fn media_shows_downloads_missing_items_and_requests() {
        use paapeos_core::model::{Download, MediaRequest, Transfer, WantedItem};
        let data = Media {
            servers: Vec::new(),
            downloads: vec![MediaSource {
                name: "Torrents".to_string(),
                data: Section::Ready(Downloads {
                    transfer: Some(Transfer {
                        download_bytes_per_second: 2_000_000,
                        upload_bytes_per_second: 0,
                    }),
                    items: vec![Download {
                        title: "some.distro.iso".to_string(),
                        progress_percent: Some(50.0),
                        state: "downloading".to_string(),
                        size_bytes: Some(1_000_000_000),
                        eta_seconds: Some(3725),
                        download_bytes_per_second: Some(2_000_000),
                        issue: None,
                    }],
                    total: 1,
                }),
            }],
            wanted: vec![MediaSource {
                name: "Series".to_string(),
                data: Section::Ready(Wanted {
                    items: vec![WantedItem {
                        title: "Some Series".to_string(),
                        detail: Some("S01E02".to_string()),
                        released: None,
                    }],
                    total: 7,
                }),
            }],
            requests: vec![MediaSource {
                name: "Requests".to_string(),
                data: Section::Ready(Requests {
                    items: vec![MediaRequest {
                        title: "A Film".to_string(),
                        kind: "movie".to_string(),
                        requested_by: Some("guest".to_string()),
                        requested_at: None,
                    }],
                    pending: 1,
                }),
            }],
            indexers: Vec::new(),
            subtitles: Vec::new(),
        };
        let screen = with(Lang::En, &[], |tx| media(tx, &data, &[]));
        let titles = table_titles(&screen);
        assert_eq!(
            titles,
            vec![
                "Torrents · Downloads",
                "Series · Missing",
                "Requests · Requests"
            ]
        );
        let json = serde_json::to_string(&screen).unwrap();
        assert!(json.contains("1h 02m"), "{json}");
        assert!(json.contains("7 missing in all"));
        assert!(json.contains("\"Film\""));
        assert!(!screen.blocks.iter().any(|block| matches!(
            block,
            Block::Notice {
                tone: Tone::NotConfigured,
                ..
            }
        )));
    }

    #[test]
    fn the_requests_that_wait_for_approval_are_listed_whatever_else_is_followed() {
        use paapeos_core::model::MediaRequest;
        let data = Media {
            servers: Vec::new(),
            downloads: Vec::new(),
            wanted: Vec::new(),
            requests: vec![MediaSource {
                name: "Requests".to_string(),
                data: Section::Ready(Requests {
                    items: vec![MediaRequest {
                        title: "Waiting".to_string(),
                        kind: "movie".to_string(),
                        requested_by: None,
                        requested_at: None,
                    }],
                    pending: 1,
                }),
            }],
            indexers: Vec::new(),
            subtitles: Vec::new(),
        };
        let one = |title: &str, state| Followed {
            id: format!("asks/{title}"),
            source: "asks".into(),
            kind: RequestKind::Movie,
            title: title.into(),
            year: String::new(),
            state,
            percent: None,
            eta_secs: None,
            reason: None,
            detail: None,
            asked_by: None,
            asked_at: None,
            tmdb: None,
            tvdb: None,
            open: None,
            picture: None,
            seasons: Vec::new(),
            date: None,
            subtitle: None,
            can_cancel: false,
        };
        // Older than a full list of others, it is still there, and first.
        let mut followed: Vec<Followed> = (0..REQUESTS_SHOWN)
            .map(|index| one(&format!("Arrived {index}"), Progress::Available))
            .collect();
        followed.push(one("Waiting", Progress::Asked));
        // With none of its own among the newest, the manager's list is shown.
        for followed in [followed, Vec::new()] {
            let screen = with(Lang::En, &[], |tx| {
                media(tx, &data, &[Some(followed.clone())])
            });
            let Some(Block::Table { rows, .. }) = screen.blocks.first() else {
                panic!("{:?}", screen.blocks);
            };
            assert!(rows.len() <= REQUESTS_SHOWN);
            let first = serde_json::to_string(&rows[0][0]).unwrap();
            assert!(first.contains("\"Waiting\""), "{first}");
        }
    }

    #[test]
    fn media_shows_indexers_and_missing_subtitles() {
        use paapeos_core::model::{IndexerFailure, SubtitleIssue, WantedSubtitle};
        let data = Media {
            servers: Vec::new(),
            downloads: Vec::new(),
            wanted: Vec::new(),
            requests: Vec::new(),
            indexers: vec![MediaSource {
                name: "Prowlarr".to_string(),
                data: Section::Ready(Indexers {
                    enabled: 3,
                    total: 4,
                    failing: vec![IndexerFailure {
                        name: "Alpha Tracker".to_string(),
                        disabled_until: Some("2026-01-02T03:04:05Z".to_string()),
                        last_failure: Some("2026-01-02T02:00:00Z".to_string()),
                    }],
                    issues: vec!["Indexer 'Gamma' is disabled".to_string()],
                }),
            }],
            subtitles: vec![MediaSource {
                name: "Bazarr".to_string(),
                data: Section::Ready(Subtitles {
                    episodes: 4,
                    movies: 1,
                    provider_issues: 1,
                    wanted: vec![WantedSubtitle {
                        title: "Example Show".to_string(),
                        detail: Some("1x2 \u{2014} The Second".to_string()),
                        languages: vec!["Portuguese".to_string(), "English".to_string()],
                    }],
                    health: vec![SubtitleIssue {
                        object: Some("/shows/Example Show".to_string()),
                        issue: Some("Root folder is not accessible".to_string()),
                    }],
                }),
            }],
        };
        let screen = with(Lang::En, &[], |tx| media(tx, &data, &[]));
        let titles = table_titles(&screen);
        assert_eq!(
            titles,
            vec!["Prowlarr \u{2014} Indexers", "Bazarr \u{2014} Subtitles"]
        );
        let json = serde_json::to_string(&screen).unwrap();
        assert!(json.contains("Alpha Tracker"), "{json}");
        assert!(json.contains("3 of 4 enabled"), "{json}");
        assert!(json.contains("4 episodes missing subtitles"), "{json}");
        assert!(json.contains("1 film missing subtitles"), "{json}");
        assert!(json.contains("1 provider with problems"), "{json}");
        assert!(json.contains("Portuguese, English"), "{json}");
        assert!(json.contains("Root folder is not accessible"), "{json}");
    }

    #[test]
    fn libraries_are_counted_and_named_in_the_readers_language() {
        use crate::MediaServer;
        use paapeos_core::model::{Library, Playback};
        let library = |title: &str, kind: &str, items| Library {
            id: None,
            title: title.to_string(),
            kind: kind.to_string(),
            items: Some(items),
        };
        let data = Media {
            servers: vec![MediaServer {
                name: "Films".to_string(),
                libraries: Section::Ready(vec![
                    library("A", "movie", 1),
                    library("B", "show", 12),
                    library("C", "audiobook", 0),
                ]),
                playing: Section::Ready(vec![Playback {
                    title: "Something".to_string(),
                    user: None,
                    player: None,
                    state: Some("paused".to_string()),
                }]),
                catalog: Some(paapeos_core::media_catalog::CatalogSource {
                    id: "films".to_string(),
                    name: "Films".to_string(),
                    libraries: vec![paapeos_core::media_catalog::CatalogLibrary {
                        id: "7".to_string(),
                        title: "B".to_string(),
                        kind: "show".to_string(),
                    }],
                    error: None,
                    plays_here: true,
                }),
            }],
            downloads: Vec::new(),
            wanted: Vec::new(),
            requests: Vec::new(),
            indexers: Vec::new(),
            subtitles: Vec::new(),
        };
        let screen = with(Lang::Pt, &[], |tx| media(tx, &data, &[]));
        let json = serde_json::to_string(&screen).unwrap();
        assert!(json.contains("\"1 título\""), "{json}");
        assert!(json.contains("\"12 títulos\""), "{json}");
        assert!(json.contains("\"0 títulos\""), "{json}");
        assert!(json.contains("\"Filmes\""), "{json}");
        assert!(json.contains("\"Séries\""), "{json}");
        assert!(json.contains("\"audiobook\""), "an unknown kind is kept");
        assert!(json.contains("\"Pausado\""), "{json}");
        // The one whose titles can be listed leads to them.
        let Block::Cards { cards, .. } = &screen.blocks[1] else {
            panic!("the libraries");
        };
        assert_eq!(cards[0].target, None);
        assert_eq!(
            cards[1].target,
            Some(Target::MediaLibrary {
                source: "films".to_string(),
                library: "7".to_string(),
                offset: None,
            })
        );
    }

    #[test]
    fn two_libraries_of_one_name_open_each_its_own() {
        use crate::MediaServer;
        use paapeos_core::media_catalog::{CatalogLibrary, CatalogSource};
        use paapeos_core::model::Library;
        let catalog = CatalogSource {
            id: "films".to_string(),
            name: "Films".to_string(),
            libraries: ["1", "2"]
                .map(|id| CatalogLibrary {
                    id: id.to_string(),
                    title: "Films".to_string(),
                    kind: "movie".to_string(),
                })
                .to_vec(),
            error: None,
            plays_here: true,
        };
        let server = MediaServer {
            name: "Films".to_string(),
            libraries: Section::Ready(Vec::new()),
            playing: Section::Ready(Vec::new()),
            catalog: Some(catalog),
        };
        let opens = |id: Option<&str>| {
            let library = Library {
                id: id.map(str::to_string),
                title: "Films".to_string(),
                kind: "movie".to_string(),
                items: None,
            };
            match titles::library_target(&server, &library)? {
                Target::MediaLibrary { library, .. } => Some(library),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(opens(Some("1")).as_deref(), Some("1"));
        assert_eq!(opens(Some("2")).as_deref(), Some("2"));
        // One the catalogue does not hold is not another of the same name.
        assert_eq!(opens(Some("9")), None);
        assert_eq!(opens(None).as_deref(), Some("1"));
    }

    #[test]
    fn the_service_map_draws_recent_health_as_a_sparkline() {
        let trends = HashMap::from([(
            "films".to_string(),
            vec![Health::Up, Health::Down, Health::Unknown, Health::Up],
        )]);
        let screen = with(Lang::En, &[], |tx| {
            services(tx, &[status("films", None)], &trends, &[])
        });
        let Some(Block::Table { columns, rows, .. }) = screen.blocks.first() else {
            panic!("a table of services");
        };
        assert_eq!(columns.last().unwrap().label, "Last checks");
        assert_eq!(
            rows[0].last(),
            Some(&Cell::Trend {
                points: vec![Some(1.0), Some(0.0), None, Some(1.0)],
                label: "Up in 67% of the last 3 checks".to_string(),
            })
        );
        let screen = with(Lang::En, &[], |tx| {
            services(tx, &[status("films", None)], &HashMap::new(), &[])
        });
        let Some(Block::Table { columns, .. }) = screen.blocks.first() else {
            panic!("a table of services");
        };
        assert_eq!(columns.len(), 8, "no history kept, no column");
    }

    #[test]
    fn the_vault_opens_at_its_front_door_or_not_at_all() {
        let url = "http://vault.home.svc:80";
        let data = Vault {
            status: Section::Ready(paapeos_core::model::VaultStatus {
                url: url.into(),
                version: None,
            }),
        };
        let mut own = status("vault", Some(url));
        own.service.capabilities = vec![Capability::Vault];
        let opens = |one: &ServiceStatus| {
            let all = std::slice::from_ref(one);
            let screen = with(Lang::En, &[], |tx| vault(tx, &data, all));
            let Some(Block::Cards { cards, .. }) = screen.blocks.into_iter().next() else {
                panic!("a card");
            };
            cards[0].action.as_ref().map(|action| action.url.clone())
        };
        assert_eq!(opens(&own), None);
        own.found.opens = Some("https://vault.example.org".into());
        assert_eq!(opens(&own).as_deref(), Some("https://vault.example.org"));
    }

    #[test]
    fn a_service_says_its_machine_and_what_opens_it() {
        let row = |one: ServiceStatus| {
            let screen = with(Lang::En, &[], |tx| {
                services(tx, &[one], &HashMap::new(), &[])
            });
            let Some(Block::Table { rows, .. }) = screen.blocks.into_iter().next() else {
                panic!("a table of services");
            };
            let [name, _, _, _, _, machine, address, _] = <[Cell; 8]>::try_from(rows[0].clone())
                .unwrap_or_else(|row| panic!("{} cells", row.len()));
            (name, machine, address)
        };
        let inside = Some("http://films.media.svc:80");
        let mut films = status("films", inside);
        // The name leads to no address that only a cluster reaches.
        let unknown = (Cell::text("FILMS"), Cell::text("Not known"), Cell::Empty);
        assert_eq!(row(films.clone()), unknown);
        films.found.machines = vec!["rack-1".into(), "rack-2".into()];
        films.found.opens = Some("https://films.example.org".into());
        let found = (
            Cell::link("FILMS", Some("https://films.example.org")),
            Cell::text("rack-1, rack-2"),
            Cell::code("films.example.org"),
        );
        assert_eq!(row(films), found);
    }

    #[test]
    fn durations_are_short() {
        assert_eq!(duration(42), "42s");
        assert_eq!(duration(600), "10m");
        assert_eq!(duration(3725), "1h 02m");
        assert_eq!(duration(90_000), "1d 1h");
    }

    fn transfer(state: ModelTransferState, file: &str, done: u64, total: u64) -> ModelTransfer {
        ModelTransfer {
            model: "example/big-model".to_string(),
            file: Some(file.to_string()),
            state,
            done_bytes: Some(done),
            total_bytes: Some(total),
            bytes_per_second: (state == ModelTransferState::Running).then_some(2_000_000),
            eta_seconds: (state == ModelTransferState::Running).then_some(3725),
            issue: (state == ModelTransferState::Failed).then(|| "lease expired".to_string()),
            finished_at: (state == ModelTransferState::Done)
                .then(|| "2026-12-01T12:30:00.5Z".to_string()),
            url: Some("https://hub.example.org/example/big-model".to_string()),
        }
    }

    fn hub(transfers: Section<paapeos_core::model::ModelTransfers>) -> MachineLearning {
        use paapeos_core::model::Model;
        MachineLearning {
            sources: vec![ModelSource {
                name: "Hub".to_string(),
                url: Some("https://hub.example.org".to_string()),
                models: Section::Ready(vec![Model {
                    id: "example/big-model".to_string(),
                    ..Model::default()
                }]),
                transfers,
            }],
        }
    }

    #[test]
    fn the_model_screen_shows_the_hub_queue_with_a_link_to_the_hub() {
        use paapeos_core::model::ModelTransfers;
        let queue = ModelTransfers {
            items: vec![
                transfer(ModelTransferState::Running, "part-2.gguf", 250, 1000),
                transfer(ModelTransferState::Failed, "part-9.gguf", 10, 1000),
                transfer(ModelTransferState::Done, "part-1.gguf", 1000, 1000),
                transfer(ModelTransferState::Queued, "part-3.gguf", 0, 1000),
                transfer(ModelTransferState::Unknown, "part-4.gguf", 0, 0),
            ],
            running: 1,
            queued: 40,
            deferred: 0,
            failed: 1,
            done: 1,
            total: 44,
            complete: false,
        };
        let screen = with(Lang::Pt, &[], |tx| {
            machine_learning(tx, &hub(Section::Ready(queue)))
        });
        let Some(Block::Cards { title, cards, .. }) = screen.blocks.get(1) else {
            panic!("the queue's card after the models: {:?}", screen.blocks);
        };
        assert_eq!(title, "Hub · Downloads");
        let card = &cards[0];
        assert_eq!(card.title, "1 baixando");
        assert_eq!(
            card.lines,
            vec![
                "40 na fila",
                "1 com falha",
                "1 concluído recentemente",
                "5 mostrados de 44"
            ]
        );
        assert_eq!(
            card.status.as_ref().map(|s| s.health),
            Some(Health::Degraded)
        );
        assert_eq!(card.meters[0].percent, Some(25.0));
        assert_eq!(card.meters[0].label, "part-2.gguf");
        assert!(card.footer.as_deref().unwrap().contains("mínimo"));
        let action = card.action.as_ref().expect("a link to the hub");
        assert_eq!(action.url, "https://hub.example.org");
        assert_eq!(action.label, "Abrir o hub");
        let Some(Block::Table { columns, rows, .. }) = screen.blocks.get(2) else {
            panic!("the transfers");
        };
        assert_eq!(columns.len(), rows[0].len());
        assert_eq!(rows.len(), 5);
        assert_eq!(
            rows[0][0],
            Cell::link(
                "example/big-model",
                Some("https://hub.example.org/example/big-model")
            )
        );
        assert_eq!(rows[0][1], Cell::code("part-2.gguf"));
        assert_eq!(
            rows[0][2],
            Cell::Status {
                health: Health::Up,
                label: "Baixando".to_string()
            }
        );
        assert!(matches!(rows[0][3], Cell::Meter { percent, .. } if percent == 25.0));
        assert_eq!(rows[0][4], Cell::text("250 B / 1000 B"));
        assert_eq!(rows[0][6], Cell::text("1h 02m"));
        assert_eq!(
            rows[1][7],
            Cell::Warning {
                text: "lease expired".to_string()
            }
        );
        assert_eq!(rows[2][4], Cell::text("1000 B"));
        assert_eq!(rows[2][7], Cell::text("2026-12-01 12:30 UTC"));
        // Waiting, nothing fetched: no bar, the size alone.
        assert_eq!(rows[3][3], Cell::Empty);
        assert_eq!(rows[3][4], Cell::text("1000 B"));
        assert_eq!(
            rows[4][2],
            Cell::Status {
                health: Health::Unknown,
                label: "Desconhecido".to_string()
            }
        );
    }

    #[test]
    fn an_empty_queue_says_so_and_still_links_to_the_hub() {
        use paapeos_core::model::ModelTransfers;
        let queue = ModelTransfers {
            items: Vec::new(),
            running: 0,
            queued: 0,
            deferred: 0,
            failed: 0,
            done: 0,
            total: 0,
            complete: true,
        };
        let screen = with(Lang::En, &[], |tx| {
            machine_learning(tx, &hub(Section::Ready(queue)))
        });
        assert_eq!(screen.blocks.len(), 2, "models and the card, no table");
        let Some(Block::Cards { cards, .. }) = screen.blocks.last() else {
            panic!("the queue's card");
        };
        assert_eq!(cards[0].title, "Nothing to download.");
        assert!(cards[0].lines.is_empty() && cards[0].footer.is_none());
        assert_eq!(cards[0].status.as_ref().map(|s| s.health), Some(Health::Up));
        assert!(cards[0].action.is_some());
    }

    #[test]
    fn a_failed_queue_is_said_and_the_models_still_show() {
        use paapeos_core::section::{Failure, FailureKind};
        let failed = Section::Failed(Failure::new(
            FailureKind::NotFound,
            "Hangar: HTTP 404: this Hangar has no job list",
        ));
        let screen = with(Lang::En, &[], |tx| machine_learning(tx, &hub(failed)));
        assert!(matches!(screen.blocks[0], Block::Table { ref rows, .. } if rows.len() == 1));
        assert!(matches!(
            &screen.blocks[1],
            Block::Notice { title, tone: Tone::Failed, code: Some(code), .. }
                if title == "Hub · Downloads" && code.contains("no job list")
        ));
        // A source without a queue adds nothing under its models.
        let screen = with(Lang::En, &[], |tx| {
            machine_learning(tx, &hub(Section::NotConfigured))
        });
        assert_eq!(screen.blocks.len(), 1);
    }
}
