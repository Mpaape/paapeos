//! Screens: what each module shows, as generic blocks any front end can draw.
//!
//! A screen is built here, in the kernel, already translated. Front ends
//! render blocks and know nothing about the services behind them; the hints
//! shown when something is not configured come from the adapter registry, so
//! this file names no product either.

use crate::sign_in::{Of, SignIn};
use crate::{Infra, Network, Overview};
use paapeos_core::cron;
use paapeos_core::exposure::reach::SignInState;
use paapeos_core::exposure::{Certificates, IssuerSource};
use paapeos_core::model::{
    service_state, time, App, AppSource, DnsAnswer, DnsOutcome, Health, IngressRoute, Jobs,
    LoadBalancer, Machine, Module, Principal, ServiceFacts, SignInMark, Workload, WorkloadKind,
    WorkloadVerb,
};
use paapeos_core::presentation::format;
use paapeos_core::presentation::i18n::{I18n, Lang, TextKey};
use paapeos_core::presentation::ui::{
    self, Block, Card, CardCommand, CardStyle, Cell, Column, Command, Fact, Meter, Screen, Status,
    Target, Tone,
};
use paapeos_core::section::{Failure, SourceOutcome};
use paapeos_core::service::{AdapterInfo, Capability, ServiceStatus};
use paapeos_core::Section;
use std::collections::HashMap;

pub(crate) use monitoring::say_age;
pub use monitoring::{checks_screen, monitoring, monitoring_with, read_ago};
pub use storage::{storage, storage_with};

pub mod agents;
pub mod code;
pub mod comms;
pub mod files;
pub mod games;
pub mod history;
pub mod home;
mod inside;
pub mod machines;
pub mod media;
pub mod messages;
pub mod models;
mod monitoring;
pub mod network;
pub mod networking;
pub mod notifications;
pub mod packages;
pub mod personal;
pub mod pool;
pub mod programs;
pub mod projects;
pub mod requests;
pub mod security;
pub mod settings;
mod states;
mod storage;
pub mod studio;
pub mod study;
pub mod titles;
pub mod topology;
pub mod updates;
pub mod vault;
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

    /// A failure with the name of what stopped, its reason in the reader's
    /// language, since when, and the program's own words for Details.
    fn failed_named(&self, name: &str, error: &Failure) -> Block {
        let mut detail = self.why(error);
        if let Some(since) = error.since.as_deref() {
            let said = self.with("failure.since", &[("at", &format::timestamp(since))]);
            if !said.is_empty() {
                detail.push(' ');
                detail.push_str(&said);
            }
        }
        Block::Notice {
            title: name.to_string(),
            tone: Tone::Failed,
            text: self.with("place.off", &[("name", name)]),
            detail: Some(detail),
            code: Some(error.message.clone()),
        }
    }

    fn named_failure(&self, error: &Failure) -> String {
        if let Some(cause) = error.cause.as_deref().filter(|cause| !cause.is_empty()) {
            return cause.to_string();
        }
        if let Some(source) = error.source() {
            if source.eq_ignore_ascii_case("code host") {
                return self.t("code.host");
            }
            return capitalize(source);
        }
        String::new()
    }

    fn failed(&self, title: String, error: &Failure) -> Block {
        let name = self.named_failure(error);
        let name = if !name.is_empty() {
            name
        } else if !title.is_empty() {
            title
        } else {
            self.t("failure.a_service")
        };
        self.failed_named(&name, error)
    }

    /// A failure of the thing called `name`, unless a machine or store is
    /// known to be the cause of it.
    fn failed_source(&self, name: &str, error: &Failure) -> Block {
        let name = error
            .cause
            .as_deref()
            .filter(|cause| !cause.is_empty())
            .unwrap_or(name);
        self.failed_named(name, error)
    }

    /// One explanation for each service that did not answer, with what stops
    /// appearing on this screen and a way to try again. Duplicated notices of
    /// the same source or cause become one; the technical words stay in
    /// Details.
    pub(crate) fn settle_failures(
        &self,
        blocks: Vec<Block>,
        what_key: &str,
        again: Target,
    ) -> Vec<Block> {
        struct Found {
            title: String,
            detail: String,
            code: Vec<String>,
        }
        let is_generated = |block: &Block| match block {
            Block::Notice {
                title,
                tone: Tone::Failed,
                text,
                code: Some(_),
                ..
            } => *text == self.with("place.off", &[("name", title)]),
            _ => false,
        };
        let has_retry = blocks.iter().any(|block| {
            matches!(
                block,
                Block::Form {
                    command: Command::Open { target },
                    ..
                } if **target == again
            )
        });
        let mut found: Vec<Found> = Vec::new();
        let mut first = None;
        let mut rest = Vec::with_capacity(blocks.len());
        for block in blocks {
            if !is_generated(&block) {
                rest.push(block);
                continue;
            }
            let Block::Notice {
                title,
                detail,
                code: Some(code),
                ..
            } = block
            else {
                unreachable!()
            };
            if first.is_none() {
                first = Some(rest.len());
            }
            let key = title.to_lowercase();
            let existing = found.iter_mut().find(|one| one.title.to_lowercase() == key);
            match existing {
                Some(one) => {
                    if !one.code.contains(&code) {
                        one.code.push(code);
                    }
                }
                None => found.push(Found {
                    title,
                    detail: detail.unwrap_or_default(),
                    code: vec![code],
                }),
            }
        }
        let Some(at) = first else {
            return rest;
        };
        let mut explain = Vec::new();
        for one in found {
            let mut affected: Vec<String> = Vec::new();
            for code in &one.code {
                if let Some((source, _)) = code.split_once(": ") {
                    let source = capitalize(source.trim());
                    if !source.is_empty()
                        && !source.eq_ignore_ascii_case(&one.title)
                        && !affected
                            .iter()
                            .any(|name| name.eq_ignore_ascii_case(&source))
                    {
                        affected.push(source);
                    }
                }
            }
            let what = self.with("failure.what", &[("what", &self.t(what_key))]);
            let affects = (!affected.is_empty())
                .then(|| self.with("failure.affects", &[("names", &affected.join(", "))]));
            let mut said = Vec::new();
            if !one.detail.contains(&what) {
                said.push(what);
            }
            if let Some(affects) = affects.filter(|line| !one.detail.contains(line)) {
                said.push(affects);
            }
            if !one.detail.is_empty() {
                said.push(one.detail);
            }
            explain.push(Block::Notice {
                title: one.title.clone(),
                tone: Tone::Failed,
                text: self.with("place.off", &[("name", &one.title)]),
                detail: Some(said.join(" ")),
                code: Some(one.code.join("\n")),
            });
            if !has_retry {
                explain.push(Block::Form {
                    title: String::new(),
                    note: None,
                    command: Command::Open {
                        target: Box::new(again.clone()),
                    },
                    fields: Vec::new(),
                    submit: self.t("place.again"),
                    error: None,
                });
            }
        }
        let mut out = rest;
        out.splice(at..at, explain);
        out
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

/// A source's name with its first letter in capitals.
fn capitalize(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_lowercase() => first.to_uppercase().chain(chars).collect(),
        _ => name.to_string(),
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

fn robustness_health(robustness: &str) -> Health {
    match robustness {
        "healthy" => Health::Up,
        "degraded" => Health::Degraded,
        "faulted" => Health::Down,
        _ => Health::Unknown,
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

fn machine_card(tx: &Texts, known: &machines::Known) -> Card {
    let machine = known.monitor.as_ref();
    let values = known.values();
    let state = known.state();
    let (health, label) = machines::state_words(tx, known);
    let free = machine.filter(|_| state.health == Health::Up && !state.unmeasured);
    Card {
        title: known.name.clone(),
        status: Some(Status { health, label }),
        meters: vec![
            Meter {
                label: tx.t("infra.cpu"),
                percent: values[0],
                limit: Some(ui::PROCESSOR_LIMIT),
                ..Meter::default()
            },
            Meter {
                label: tx.t("infra.memory"),
                percent: values[1],
                limit: Some(ui::MEMORY_LIMIT),
                ..Meter::default()
            },
        ],
        footer: Some(
            match free.map(|machine| (machine.root_avail_bytes, machine.root_size_bytes)) {
                Some((Some(avail), Some(size))) => format!(
                    "{} {} {}",
                    format::bytes(tx.lang, avail),
                    tx.t("storage.free_of"),
                    format::bytes(tx.lang, size)
                ),
                _ => tx.t("common.no_data"),
            },
        ),
        ..Card::default()
    }
}

fn machines_block(tx: &Texts, data: &Section<Vec<Machine>>, known: &[machines::Known]) -> Block {
    let title = tx.t("infra.machines");
    if known.is_empty() && data.ready().is_none() {
        return tx.section(
            title,
            data,
            tx.hint_for(Capability::Machines),
            |_, _| unreachable!(),
        );
    }
    if known.is_empty() {
        return tx.empty(title);
    }
    Block::Cards {
        title,
        style: CardStyle::Panel,
        cards: known.iter().map(|known| machine_card(tx, known)).collect(),
    }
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
///     on_purpose: Vec::new(),
///     read: None,
/// };
/// let screen = overview(&tx, &data);
/// assert_eq!(screen.module, Module::Overview);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn overview(tx: &Texts, data: &Overview) -> Screen {
    let now = time::now_unix();
    let kept = machines::Kept {
        days: HashMap::new(),
        now,
    };
    let known = machines::gather(
        data.machines.ready().map_or(&[], Vec::as_slice),
        &[],
        &[],
        &kept,
    );
    overview_with(tx, data, &known)
}

/// [`overview`], with the machines as the whole server knows them.
pub(crate) fn overview_with(tx: &Texts, data: &Overview, known: &[machines::Known]) -> Screen {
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
    if data.machines.ready().is_some() || !known.is_empty() {
        facts.push(Fact {
            value: format!(
                "{}/{}",
                known
                    .iter()
                    .filter(|known| known.state().health == Health::Up)
                    .count(),
                known.len()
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
                .map(|item| monitoring::attention_card(tx, item))
                .collect(),
        });
    }
    blocks.extend(monitoring::on_purpose(tx, &data.on_purpose));
    blocks.push(machines_block(tx, &data.machines, known));
    tx.screen(Module::Overview, blocks)
}

/// The apps screen: every app, declared or discovered, with whether it
/// answers.
pub fn apps(tx: &Texts, data: &Section<Vec<App>>) -> Screen {
    tx.screen(Module::Apps, vec![apps_block(tx, String::new(), data)])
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

/// Whether every server gave the same existing answer.
fn names_agree(answers: &[DnsAnswer]) -> bool {
    let Some(first) = answers.first() else {
        return false;
    };
    matches!(first.outcome, DnsOutcome::Addresses(_))
        && answers.iter().all(|answer| answer.outcome == first.outcome)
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
                let mut equal = 0_u64;
                let mut rows = Vec::new();
                for name in &dns.names {
                    if names_agree(&name.answers) {
                        equal += 1;
                        continue;
                    }
                    let mut row = vec![Cell::text(name.name.as_str())];
                    row.extend(
                        name.answers
                            .iter()
                            .map(|answer| dns_cell(tx, &answer.outcome)),
                    );
                    row.push(tx.status_cell(name.health));
                    rows.push(row);
                }
                if equal > 0 {
                    let mut row = vec![Cell::text(tx.count("network.names_agree", equal))];
                    row.extend((0..dns.resolvers.len() + 1).map(|_| Cell::Empty));
                    rows.push(row);
                }
                Block::Table {
                    title: tx.t("network.names"),
                    note: Some(tx.t("network.note")),
                    columns,
                    rows,
                }
            };
            vec![resolvers, names]
        }
    };
    let mut blocks = blocks;
    blocks.extend(load_balancers_block(tx, &data.load_balancers));
    blocks.extend(ingresses_block(tx, &data.ingresses));
    blocks.extend(source_failures(tx, &data.sources));
    let again = Target::Network {
        tab: paapeos_core::shell::launcher::NetworkTab::Addresses,
    };
    let blocks = tx.settle_failures(blocks, "network.off_what", again);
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

/// One owner application: the workloads of one scope, kept together.
#[derive(Debug, Clone, PartialEq)]
struct WorkloadApp<'a> {
    name: &'a str,
    health: Health,
    workloads: Vec<&'a Workload>,
}

/// What the workload screen shows, in order: cluster parts that failed,
/// owner applications grouped by name, and the rest of the cluster parts.
#[derive(Debug, Clone, PartialEq)]
struct WorkloadGroups<'a> {
    failed_cluster: Vec<&'a Workload>,
    apps: Vec<WorkloadApp<'a>>,
    cluster: Vec<&'a Workload>,
}

/// Whether a workload belongs to the cluster itself rather than to an app
/// the owner put there: a system scope.
fn is_cluster_part(workload: &Workload) -> bool {
    let scope = workload.scope.as_str();
    scope == "kube-system"
        || scope == "kube-public"
        || scope == "kube-node-lease"
        || scope.starts_with("kube-")
        || scope.ends_with("-system")
}

fn failed(workload: &Workload) -> bool {
    matches!(workload.health(), Health::Down | Health::Degraded)
}

/// `0` for stopped, `1` for partly ready, `2` for unknown, `3` for up.
fn severity(health: Health) -> u8 {
    match health {
        Health::Down => 0,
        Health::Degraded => 1,
        Health::Unknown => 2,
        Health::Up => 3,
    }
}

/// Arranges the workloads: what failed is first, owner apps are grouped by
/// their name with every workload of the app inside, and cluster parts keep
/// their own group.
fn workload_groups(workloads: &[Workload]) -> WorkloadGroups<'_> {
    let mut failed_cluster: Vec<&Workload> = Vec::new();
    let mut apps: Vec<WorkloadApp<'_>> = Vec::new();
    let mut cluster: Vec<&Workload> = Vec::new();
    for workload in workloads {
        if is_cluster_part(workload) {
            if failed(workload) {
                failed_cluster.push(workload);
            } else {
                cluster.push(workload);
            }
            continue;
        }
        let app = match apps
            .iter_mut()
            .find(|app| app.name == workload.scope.as_str())
        {
            Some(app) => app,
            None => {
                apps.push(WorkloadApp {
                    name: workload.scope.as_str(),
                    health: workload.health(),
                    workloads: Vec::new(),
                });
                apps.last_mut().expect("just pushed")
            }
        };
        app.workloads.push(workload);
        app.health = app.health.worst(workload.health());
    }
    failed_cluster.sort_by(|a, b| {
        severity(a.health())
            .cmp(&severity(b.health()))
            .then_with(|| a.scope.cmp(&b.scope))
            .then_with(|| a.name.cmp(&b.name))
    });
    apps.sort_by(|a, b| {
        severity(a.health)
            .cmp(&severity(b.health))
            .then_with(|| a.name.cmp(b.name))
    });
    for app in &mut apps {
        app.workloads.sort_by(|a, b| {
            severity(a.health())
                .cmp(&severity(b.health()))
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.source.cmp(&b.source))
        });
    }
    cluster.sort_by(|a, b| {
        a.scope
            .cmp(&b.scope)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.source.cmp(&b.source))
    });
    WorkloadGroups {
        failed_cluster,
        apps,
        cluster,
    }
}

fn workload_target(workload: &Workload) -> Option<Target> {
    workload
        .can(WorkloadVerb::Diagnose)
        .then(|| workload.reference())
        .map(|reference| Target::Workload {
            source: reference.source,
            scope: reference.scope,
            name: reference.name,
            logs: None,
        })
}

fn workload_row(
    tx: &Texts,
    workload: &Workload,
    several: bool,
    actions: bool,
    restartable: &dyn Fn(&Workload) -> bool,
) -> Vec<Cell> {
    let name = match workload_target(workload) {
        Some(target) => Cell::Open {
            text: workload.name.clone(),
            target,
        },
        None => Cell::text(workload.name.as_str()),
    };
    let mut row = vec![name];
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
}

fn workload_table(
    tx: &Texts,
    title: String,
    workloads: &[&Workload],
    several: bool,
    restartable: &dyn Fn(&Workload) -> bool,
) -> Block {
    let actions = workloads.iter().any(|workload| restartable(workload));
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
            .map(|workload| workload_row(tx, workload, several, actions, restartable))
            .collect(),
    }
}

fn failed_workload_card(
    tx: &Texts,
    workload: &Workload,
    several: bool,
    restartable: &dyn Fn(&Workload) -> bool,
) -> Card {
    let mut lines = vec![format!(
        "{}/{} · {}",
        workload.ready,
        workload.desired,
        tx.t(workload.kind.text_key())
    )];
    if several {
        lines.push(workload.source.clone());
    }
    Card {
        title: workload.name.clone(),
        subtitle: Some(workload.scope.clone()),
        lines,
        status: Some(tx.status(workload.health())),
        target: workload_target(workload),
        command: (WorkloadKind::ALL.contains(&workload.kind) && restartable(workload)).then(|| {
            CardCommand {
                label: tx.t("action.restart"),
                command: Command::restart(workload.kind, &workload.reference()),
            }
        }),
        ..Card::default()
    }
}

fn workload_app_card(
    tx: &Texts,
    app: &WorkloadApp<'_>,
    several: bool,
    restartable: &dyn Fn(&Workload) -> bool,
) -> Card {
    let lines = app
        .workloads
        .iter()
        .map(|workload| {
            let mut parts = vec![workload.name.clone()];
            if several {
                parts.push(workload.source.clone());
            }
            parts.push(format!("{}/{}", workload.ready, workload.desired));
            parts.push(tx.t(workload.health().text_key()));
            parts.join(" · ")
        })
        .collect();
    let only = (app.workloads.len() == 1).then(|| app.workloads[0]);
    Card {
        title: app.name.to_string(),
        lines,
        status: Some(tx.status(app.health)),
        target: only.and_then(workload_target),
        command: only
            .filter(|workload| WorkloadKind::ALL.contains(&workload.kind) && restartable(workload))
            .map(|workload| CardCommand {
                label: tx.t("action.restart"),
                command: Command::restart(workload.kind, &workload.reference()),
            }),
        ..Card::default()
    }
}

fn workload_blocks(
    tx: &Texts,
    title: &str,
    workloads: &[Workload],
    restartable: &dyn Fn(&Workload) -> bool,
) -> Vec<Block> {
    let groups = workload_groups(workloads);
    let several = workloads
        .iter()
        .any(|workload| workload.source != workloads[0].source);
    let mut blocks = Vec::new();
    if !groups.failed_cluster.is_empty() {
        blocks.push(Block::Cards {
            title: format!("{title} · {}", tx.t("infra.failed")),
            style: CardStyle::Panel,
            cards: groups
                .failed_cluster
                .iter()
                .map(|workload| failed_workload_card(tx, workload, several, restartable))
                .collect(),
        });
    }
    if !groups.apps.is_empty() {
        blocks.push(Block::Cards {
            title: title.to_string(),
            style: CardStyle::Panel,
            cards: groups
                .apps
                .iter()
                .map(|app| workload_app_card(tx, app, several, restartable))
                .collect(),
        });
    }
    if !groups.cluster.is_empty() {
        let title = tx.count("infra.cluster_parts", groups.cluster.len() as u64);
        blocks.push(workload_table(
            tx,
            title,
            &groups.cluster,
            several,
            restartable,
        ));
    }
    blocks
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
    infra_with(tx, data, kept, restartable, &[])
}

/// [`infra`], with the machines of the pool that report whether an agent
/// hears from them.
pub fn infra_with(
    tx: &Texts,
    data: &Infra,
    kept: &machines::Kept,
    restartable: &dyn Fn(&Workload) -> bool,
    agents: &[machines::AgentState],
) -> Screen {
    let known = machines::gather(
        data.machines.ready().map_or(&[], Vec::as_slice),
        data.nodes.ready().map_or(&[], Vec::as_slice),
        agents,
        kept,
    );
    let title = tx.t("infra.workloads");
    let workloads = match &data.workloads {
        Section::Ready(workloads) if workloads.is_empty() => vec![tx.empty(title)],
        Section::Ready(workloads) => workload_blocks(tx, &title, workloads, restartable),
        Section::NotConfigured => {
            vec![tx.not_configured(title, tx.hint_for(Capability::Cluster))]
        }
        Section::Failed(error) => vec![tx.failed(title, error)],
    };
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
    let mut blocks = if known.is_empty() && data.machines.ready().is_none() {
        if data.machines.failure().is_some() || data.nodes.ready().is_none() {
            machines::unread(tx, &data.machines)
        } else {
            machines::overview_known(tx, &known, kept)
        }
    } else {
        machines::overview_known(tx, &known, kept)
    };
    if data.machines.ready().is_some() || !known.is_empty() {
        if let Some(error) = data.nodes.failure() {
            blocks.push(tx.failed(tx.t("infra.cluster_nodes"), error));
        }
    }
    blocks.extend(workloads);
    blocks.extend(jobs_blocks(tx, &data.jobs));
    blocks.push(map);
    blocks.extend(source_failures(tx, &data.sources));
    let again = Target::Module {
        module: Module::Infra,
    };
    let blocks = tx.settle_failures(blocks, "infra.off_what", again);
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
                        Cell::text(cron::parse(&job.schedule).words(tx.i18n, tx.lang)),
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
            others.then(|| tx.failed(outcome.source.clone(), failure))
        })
        .collect()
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

/// How one service is shown: its one state, or that nothing checks it.
fn service_cell(tx: &Texts, status: &ServiceStatus) -> Cell {
    if status.on_purpose && status.health != Health::Up {
        return Cell::Status {
            health: Health::Unknown,
            label: tx.t("attention.stopped"),
        };
    }
    let state = service_state(ServiceFacts {
        reading: Some(status.health),
        check: None,
        workload: None,
        now: time::now_unix(),
    });
    if state.health != Health::Unknown {
        return tx.status_cell(state.health);
    }
    match status.checked_at.as_deref() {
        Some(at) => match time::unix(at) {
            Some(unix) => Cell::Status {
                health: Health::Unknown,
                label: tx.with(
                    "services.unknown_since",
                    &[("time", &format::clock(&time::rfc3339(unix)))],
                ),
            },
            None => tx.status_cell(Health::Unknown),
        },
        None => Cell::Status {
            health: Health::Unknown,
            label: tx.t("services.no_check"),
        },
    }
}

/// How a service that reports certificates stands, by what its issuer source
/// last said.
fn issuer_cell(tx: &Texts, source: &IssuerSource) -> Cell {
    if let Section::Ready(view) = &source.view {
        if view
            .issuers
            .iter()
            .any(|issuer| issuer.acme.as_ref().is_some_and(|acme| acme.staging))
        {
            return Cell::Warning {
                text: tx.t("security.staging"),
            };
        }
    }
    match source.health() {
        Health::Up => Cell::Status {
            health: Health::Up,
            label: tx.t("security.ready"),
        },
        Health::Down => Cell::Status {
            health: Health::Down,
            label: tx.t("security.not_ready"),
        },
        _ => Cell::Empty,
    }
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
    services_with(tx, services, trends, sign_ins, &Certificates::default())
}

/// [`services`], with the certificate sources that say how the services
/// which report certificates stand.
pub fn services_with(
    tx: &Texts,
    services: &[ServiceStatus],
    trends: &HashMap<String, Vec<Health>>,
    sign_ins: &[SignIn],
    certificates: &Certificates,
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
                        if service.is_certificate_only() {
                            Cell::Open {
                                text: service.name.clone(),
                                target: Target::Settings {
                                    part: paapeos_core::settings::SettingsPart::Certificates,
                                    item: None,
                                },
                            }
                        } else {
                            Cell::link(service.name.as_str(), service_address(status))
                        },
                        Cell::code(service.id.as_str()),
                        Cell::code(service.adapter.as_str()),
                        if feeds.is_empty() {
                            Cell::Empty
                        } else {
                            Cell::Tags { tags: feeds }
                        },
                        // Where it was found, else what its operator wrote.
                        Cell::text(if status.found.machines.is_empty() {
                            let word = service.runs_on.clone();
                            word.unwrap_or_else(|| tx.t("services.not_known"))
                        } else {
                            status.found.machines.join(", ")
                        }),
                        if service.is_certificate_only() {
                            certificates
                                .sources
                                .iter()
                                .find(|source| source.id == service.id)
                                .map_or_else(
                                    || service_cell(tx, status),
                                    |source| issuer_cell(tx, source),
                                )
                        } else {
                            service_cell(tx, status)
                        },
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
    use crate::Monitoring;
    use crate::{CheckSummary, Code, Dns, MachineLearning, Media, Storage, Vault};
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
                url_is_page: true,
            },
            health: Health::Up,
            found: Default::default(),
            checked_at: None,
            on_purpose: false,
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
                        on_purpose: Vec::new(),
                        read: None,
                    },
                ),
                apps(tx, &Section::NotConfigured),
                media::media(
                    tx,
                    &media::Shown {
                        media: &Media {
                            servers: Vec::new(),
                            downloads: Vec::new(),
                            wanted: Vec::new(),
                            requests: Vec::new(),
                            indexers: Vec::new(),
                            subtitles: Vec::new(),
                            read: None,
                        },
                        followed: &[],
                        home: None,
                        titles: false,
                        requests: false,
                    },
                ),
                code::code(
                    tx,
                    &Code {
                        hosts: Vec::new(),
                        read: None,
                    },
                    0,
                ),
                agents::agents(tx, &Section::NotConfigured),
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
                        read: None,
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
                        read: None,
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
                        backups: Section::NotConfigured,
                        sources: Vec::new(),
                        read: None,
                    },
                ),
                monitoring(
                    tx,
                    &Monitoring {
                        attention: Vec::new(),
                        alerts: Section::NotConfigured,
                        checks: Section::NotConfigured,
                        check_history: Vec::new(),
                        sources: Vec::new(),
                        not_known: Vec::new(),
                        on_purpose: Vec::new(),
                        read: None,
                    },
                ),
                models::machine_learning(
                    tx,
                    &MachineLearning {
                        sources: Vec::new(),
                        read: None,
                    },
                ),
                vault::vault(
                    tx,
                    &Vault {
                        status: Section::NotConfigured,
                        read: None,
                    },
                    &vault::Kept::default(),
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
                        on_purpose: Vec::new(),
                        read: None,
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
            checked_at: None,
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
    fn network_names_show_what_differs_first_and_count_the_ones_that_agree() {
        use paapeos_core::model::{DnsAnswer, DnsName, DnsResolver};
        let resolver = |name: &str, address: &str| DnsResolver {
            name: name.to_string(),
            address: address.to_string(),
            health: Health::Up,
        };
        let answer = |resolver: &str, outcome: DnsOutcome| DnsAnswer {
            resolver: resolver.to_string(),
            outcome,
        };
        let address = |address: &str| DnsOutcome::Addresses(vec![address.to_string()]);
        let name = |name: &str, answers: Vec<DnsAnswer>, health| DnsName {
            name: name.to_string(),
            answers,
            health,
        };
        let dns = Dns {
            resolvers: vec![
                resolver("Main", "192.0.2.53"),
                resolver("Backup", "192.0.2.54"),
            ],
            names: vec![
                name(
                    "a.example.org",
                    vec![
                        answer("Main", address("192.0.2.10")),
                        answer("Backup", address("192.0.2.10")),
                    ],
                    Health::Up,
                ),
                name(
                    "b.example.org",
                    vec![
                        answer("Main", address("192.0.2.11")),
                        answer("Backup", DnsOutcome::NotFound),
                    ],
                    Health::Down,
                ),
                name(
                    "c.example.org",
                    vec![
                        answer("Main", address("192.0.2.12")),
                        answer("Backup", address("192.0.2.13")),
                    ],
                    Health::Up,
                ),
                name(
                    "d.example.org",
                    vec![
                        answer("Main", address("192.0.2.14")),
                        answer("Backup", address("192.0.2.14")),
                    ],
                    Health::Up,
                ),
            ],
        };
        with(Lang::En, &[], |tx| {
            let screen = network(
                tx,
                &Network {
                    dns: Section::Ready(dns),
                    load_balancers: Section::NotConfigured,
                    ingresses: Section::NotConfigured,
                    sources: Vec::new(),
                    filters: Vec::new(),
                    access: Vec::new(),
                    firewalls: Vec::new(),
                    read: None,
                },
            );
            let table = screen
                .blocks
                .iter()
                .find_map(|block| match block {
                    Block::Table { title, rows, .. } if title == "Names" => Some(rows),
                    _ => None,
                })
                .expect("the names table");
            assert_eq!(table.len(), 3);
            assert_eq!(table[0][0], Cell::text("b.example.org"));
            assert_eq!(table[1][0], Cell::text("c.example.org"));
            assert_eq!(
                table[2][0],
                Cell::text("2 names answer the same on every DNS server")
            );
            let json = serde_json::to_string(&table).unwrap();
            assert!(!json.contains("a.example.org"), "{json}");
            assert!(!json.contains("d.example.org"), "{json}");
        });
    }

    fn workload(scope: &str, name: &str, ready: u64, desired: u64) -> Workload {
        Workload {
            source: "cluster".to_string(),
            scope: scope.to_string(),
            name: name.to_string(),
            kind: WorkloadKind::Service,
            ready,
            desired,
            verbs: vec![WorkloadVerb::Diagnose],
            rollout: None,
        }
    }

    #[test]
    fn failed_workloads_come_first_and_owner_apps_keep_their_workloads_together() {
        let all = vec![
            workload("web", "web", 1, 1),
            workload("listmonk", "web", 1, 1),
            workload("notes", "web", 1, 1),
            workload("notes", "postgres", 1, 2),
            workload("kube-system", "coredns", 1, 1),
            workload("kube-system", "kube-vip-ds", 0, 1),
            workload("longhorn-system", "longhorn-csi-plugin", 1, 1),
            workload("db", "postgres", 1, 1),
        ];
        let groups = workload_groups(&all);
        assert_eq!(
            groups
                .failed_cluster
                .iter()
                .map(|w| format!("{}/{}", w.scope, w.name))
                .collect::<Vec<_>>(),
            ["kube-system/kube-vip-ds"]
        );
        assert_eq!(
            groups.apps.iter().map(|app| app.name).collect::<Vec<_>>(),
            ["notes", "db", "listmonk", "web"]
        );
        assert_eq!(groups.apps[0].health, Health::Degraded);
        assert_eq!(
            groups.apps[0]
                .workloads
                .iter()
                .map(|w| w.name.as_str())
                .collect::<Vec<_>>(),
            ["postgres", "web"]
        );
        assert_eq!(
            groups
                .cluster
                .iter()
                .map(|w| format!("{}/{}", w.scope, w.name))
                .collect::<Vec<_>>(),
            ["kube-system/coredns", "longhorn-system/longhorn-csi-plugin"]
        );
        let counted: usize = groups.failed_cluster.len()
            + groups
                .apps
                .iter()
                .map(|app| app.workloads.len())
                .sum::<usize>()
            + groups.cluster.len();
        assert_eq!(counted, all.len(), "every workload is shown once");
    }

    #[test]
    fn the_infra_screen_puts_failures_first_groups_apps_and_counts_cluster_parts() {
        let all = vec![
            workload("web", "web", 1, 1),
            workload("notes", "web", 1, 1),
            workload("notes", "postgres", 1, 2),
            workload("kube-system", "coredns", 1, 1),
            workload("kube-system", "kube-vip-ds", 0, 1),
            workload("longhorn-system", "longhorn-csi-plugin", 1, 1),
        ];
        let screen = with(Lang::En, &[], |tx| {
            infra(
                tx,
                &Infra {
                    machines: Section::NotConfigured,
                    nodes: Section::NotConfigured,
                    workloads: Section::Ready(all),
                    jobs: Section::NotConfigured,
                    sources: Vec::new(),
                    read: None,
                },
                &machines::Kept::default(),
                &|_| false,
            )
        });
        let failed = screen
            .blocks
            .iter()
            .position(|block| {
                matches!(block, Block::Cards { title, .. } if title == "Workloads · With problems")
            })
            .expect("failed workloads first");
        let apps = screen
            .blocks
            .iter()
            .position(|block| matches!(block, Block::Cards { title, .. } if title == "Workloads"))
            .expect("owner apps");
        let cluster = screen
            .blocks
            .iter()
            .position(
                |block| matches!(block, Block::Table { title, .. } if title == "2 cluster parts"),
            )
            .expect("cluster parts with their count");
        assert!(failed < apps && apps < cluster);
        let Block::Cards { cards, .. } = &screen.blocks[apps] else {
            panic!("owner apps are cards");
        };
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].title, "notes", "the app with a problem first");
        let lines = cards[0].lines.join(" ");
        assert!(
            lines.contains("postgres") && lines.contains("web"),
            "{lines}"
        );
        assert_eq!(cards[0].status.as_ref().unwrap().health, Health::Degraded);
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
                    backups: Section::NotConfigured,
                    sources: Vec::new(),
                    read: None,
                },
            )
        });
        let titles: Vec<&str> = screen
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Cards { title, .. } => Some(title.as_str()),
                _ => None,
            })
            .collect();
        // The pool, what the cluster keeps, and without SMART no disks.
        assert_eq!(titles, ["1 volume", "Cluster volumes"]);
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
                labels: std::collections::BTreeMap::new(),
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
                    read: None,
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
        assert!(json.contains("Todo dia às 03:00"), "{json}");
        assert!(!json.contains("0 3 * * *"), "{json}");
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
                    read: None,
                },
            )
        });
        let titles = table_titles(&screen);
        assert!(titles.contains(&"Load balancer addresses"), "{titles:?}");
        // What failed is said once, by the name of what stopped, with what is
        // no longer shown, a way to try again and its own words for Details.
        let failures: Vec<_> = screen
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Notice {
                    tone: Tone::Failed,
                    text,
                    detail,
                    code,
                    ..
                } => Some((text.as_str(), detail.as_deref(), code.as_deref())),
                _ => None,
            })
            .collect();
        let [(text, Some(detail), Some("kubernetes: HTTP 403"))] = failures[..] else {
            panic!("{failures:?}");
        };
        assert_eq!(text, "Kubernetes does not answer");
        assert!(detail.contains("No longer shown"), "{detail}");
        let again =
            |block: &Block| matches!(block, Block::Form { submit, .. } if submit == "Try again");
        assert_eq!(screen.blocks.iter().filter(|one| again(one)).count(), 1);
        let json = serde_json::to_string(&screen).unwrap();
        assert!(json.contains("waiting for an address"));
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
    fn a_workload_row_and_card_lead_to_its_place() {
        let one = workload("web", "site", 1, 1);
        with(Lang::En, &[], |tx| {
            let row = workload_row(tx, &one, false, false, &|_| false);
            let target = Target::Workload {
                source: "cluster".into(),
                scope: "web".into(),
                name: "site".into(),
                logs: None,
            };
            assert_eq!(
                row[0],
                Cell::Open {
                    text: "site".into(),
                    target: target.clone(),
                }
            );
            let card = failed_workload_card(tx, &one, false, &|_| false);
            assert_eq!(card.target, Some(target));
            assert_eq!(card.url, None);
        });
    }

    #[test]
    fn a_certificate_service_opens_settings_and_shows_its_issuer_state() {
        let mut service = status("certificates", None);
        service.service.capabilities = vec![Capability::Certificates];
        service.service.modules = vec![Module::Security];
        let source = IssuerSource {
            id: "certificates".into(),
            name: "Certificates".into(),
            view: Section::Ready(paapeos_core::exposure::certs::IssuerView {
                issuers: vec![paapeos_core::exposure::certs::Issuer {
                    name: "house".into(),
                    kind: paapeos_core::exposure::certs::IssuerKind::Internal,
                    ready: Some(true),
                    authority: None,
                    authority_error: None,
                    acme: None,
                }],
                issued: Vec::new(),
            }),
        };
        let issuers = Certificates {
            sources: vec![source],
            ..Certificates::default()
        };
        let screen = with(Lang::En, &[], |tx| {
            services_with(tx, &[service], &HashMap::new(), &[], &issuers)
        });
        let Some(Block::Table { rows, .. }) = screen.blocks.first() else {
            panic!("a table of services");
        };
        assert_eq!(
            rows[0][0],
            Cell::Open {
                text: "CERTIFICATES".into(),
                target: Target::Settings {
                    part: paapeos_core::settings::SettingsPart::Certificates,
                    item: None,
                },
            }
        );
        assert_eq!(
            rows[0][5],
            Cell::Status {
                health: Health::Up,
                label: "ready".into()
            }
        );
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
        assert_eq!(columns.len(), 6, "no history kept, no column");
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
            let [name, _, _, _, on, _] = <[Cell; 6]>::try_from(rows[0].clone())
                .unwrap_or_else(|row| panic!("{} cells", row.len()));
            (name, on)
        };
        let inside = Some("http://films.media.svc:80");
        let mut films = status("films", inside);
        // The name leads to no address that only a cluster reaches.
        films.service.runs_on = None;
        let unknown = (Cell::text("FILMS"), Cell::text("Not known"));
        assert_eq!(row(films.clone()), unknown);
        films.service.runs_on = Some("the shelf".into());
        assert_eq!(row(films.clone()).1, Cell::text("the shelf"));
        films.found.machines = vec!["rack-1".into(), "rack-2".into()];
        films.found.opens = Some("https://films.example.org".into());
        let found = (
            Cell::link("FILMS", Some("https://films.example.org")),
            Cell::text("rack-1, rack-2"),
        );
        assert_eq!(row(films), found);
    }

    #[test]
    fn a_cause_that_explains_several_services_is_one_notice_with_its_affected_list() {
        use paapeos_core::section::FailureKind;
        with(Lang::En, &[], |tx| {
            let one = Failure::new(FailureKind::Timeout, "plex: timed out")
                .since("2026-12-31T10:00:00Z")
                .caused_by("nas");
            let two = Failure::new(FailureKind::Timeout, "sonarr: timed out")
                .since("2026-12-31T10:00:00Z")
                .caused_by("nas");
            let blocks = vec![
                tx.failed_source("Plex", &one),
                tx.failed_source("Sonarr", &two),
            ];
            let blocks = tx.settle_failures(
                blocks,
                "media.off_what",
                Target::Module {
                    module: Module::Media,
                },
            );
            let notices: Vec<_> = blocks
                .iter()
                .filter_map(|block| match block {
                    Block::Notice {
                        title,
                        tone: Tone::Failed,
                        text,
                        detail,
                        code,
                    } => Some((title, text, detail, code)),
                    _ => None,
                })
                .collect();
            assert_eq!(notices.len(), 1, "{blocks:?}");
            let (title, text, detail, code) = notices[0];
            assert_eq!(title, "nas");
            assert_eq!(text, "nas does not answer");
            let detail = detail.as_deref().unwrap();
            assert!(detail.contains("No longer shown: the films, series and downloads."));
            assert!(detail.contains("Affects: Plex, Sonarr."), "{detail}");
            assert!(detail.contains("No answer since"), "{detail}");
            assert!(code.as_deref().unwrap().contains("plex: timed out"));
            assert!(code.as_deref().unwrap().contains("sonarr: timed out"));
            assert!(blocks.iter().any(|block| matches!(
                block,
                Block::Form { submit, .. } if submit == "Try again"
            )));
        });
    }

    #[test]
    fn durations_are_short() {
        assert_eq!(duration(42), "42s");
        assert_eq!(duration(600), "10m");
        assert_eq!(duration(3725), "1h 02m");
        assert_eq!(duration(90_000), "1d 1h");
    }
}
