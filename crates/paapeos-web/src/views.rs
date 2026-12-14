//! HTML views. Each public function renders one module from the data its use
//! case returned. Text comes from the translation tables; nothing is hard-coded
//! in a single language.

use maud::{html, Markup, DOCTYPE};
use paapeos_app::{
    Attention, AttentionKind, Code, Infra, MachineLearning, Media, Monitoring, Network, Overview,
    Storage, Vault,
};
use paapeos_core::format;
use paapeos_core::i18n::{I18n, Lang};
use paapeos_core::model::{Agent, App, AppSource, Check, DnsOutcome, Health, Machine, Module};
use paapeos_core::ui::{Block, Card, CardStyle, Cell, Screen, Tone};
use paapeos_core::Section;

pub struct Ctx<'a> {
    pub lang: Lang,
    pub i18n: &'a I18n,
    pub title: &'a str,
    pub version: &'a str,
    pub refresh_seconds: u64,
    pub active: Module,
}

impl Ctx<'_> {
    fn t<'k>(&'k self, key: &'k str) -> &'k str {
        self.i18n.t(self.lang, key)
    }
}

fn module_key(module: Module) -> &'static str {
    module.text_key()
}

fn health_key(health: Health) -> &'static str {
    health.text_key()
}

fn attention_key(kind: AttentionKind) -> &'static str {
    match kind {
        AttentionKind::Alert => "attention.alert",
        AttentionKind::Check => "attention.check",
        AttentionKind::Machine => "attention.machine",
        AttentionKind::App => "attention.app",
        AttentionKind::Agent => "attention.agent",
        AttentionKind::Dns => "attention.dns",
        AttentionKind::Provider => "attention.provider",
    }
}

fn layout(cx: &Ctx, heading: &str, body: Markup) -> Markup {
    html! {
        (DOCTYPE)
        html lang=(cx.lang.code()) {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                meta name="color-scheme" content="dark";
                @if cx.refresh_seconds > 0 {
                    meta http-equiv="refresh" content=(cx.refresh_seconds);
                }
                title { (heading) " · " (cx.title) }
                link rel="stylesheet" href=(format!("/assets/app.css?v={}", cx.version));
            }
            body {
                a class="skip" href="#main" { (cx.t("a11y.skip")) }
                div class="shell" {
                    nav class="rail" aria-label=(cx.t("nav.label")) {
                        a class="brand" href="/" { (cx.title) }
                        ul class="rail-links" {
                            @for module in Module::ALL {
                                li {
                                    a href=(module.path()) aria-current=[(module == cx.active).then_some("page")] {
                                        (cx.t(module_key(module)))
                                    }
                                }
                            }
                        }
                        div class="rail-foot" {
                            ul class="langs" aria-label=(cx.t("lang.label")) {
                                @for lang in Lang::ALL {
                                    li {
                                        a href=(format!("/lang/{}", lang.code())) hreflang=(lang.code()) aria-current=[(lang == cx.lang).then_some("true")] {
                                            (lang.code().to_uppercase())
                                        }
                                    }
                                }
                            }
                            span class="version" { "v" (cx.version) }
                        }
                    }
                    main id="main" { (body) }
                }
            }
        }
    }
}

fn page_head(title: &str) -> Markup {
    html! {
        header class="page-head" { h1 { (title) } }
    }
}

/// Renders a section in the state it really is: data, not configured, or failed.
fn section<T>(
    cx: &Ctx,
    data: &Section<T>,
    config_hint: &str,
    ready: impl FnOnce(&T) -> Markup,
) -> Markup {
    match data {
        Section::Ready(value) => ready(value),
        Section::NotConfigured => html! {
            div class="empty" {
                p class="empty-title" { (cx.t("state.not_configured")) }
                p { (cx.t("state.not_configured_hint")) " " code { (config_hint) } }
            }
        },
        Section::Failed(error) => html! {
            div class="empty failed" role="alert" {
                p class="empty-title" { (cx.t("state.failed")) }
                p { code { (error) } }
            }
        },
    }
}

fn nothing(cx: &Ctx) -> Markup {
    html! {
        div class="empty" { p { (cx.t("common.empty")) } }
    }
}

fn pill(cx: &Ctx, health: Health) -> Markup {
    html! {
        span class=(format!("pill {}", health.slug())) { (cx.t(health_key(health))) }
    }
}

fn load_class(percent: f64) -> &'static str {
    if percent >= 90.0 {
        "high"
    } else if percent >= 75.0 {
        "medium"
    } else {
        "low"
    }
}

fn meter(label: &str, percent: Option<f64>) -> Markup {
    html! {
        div class="meter" {
            div class="meter-head" {
                span { (label) }
                span class="meter-value" {
                    @match percent {
                        Some(value) => { (format::percent(value)) },
                        None => { "–" },
                    }
                }
            }
            @if let Some(value) = percent {
                div class=(format!("meter-track {}", load_class(value))) role="img" aria-label=(format!("{label} {}", format::percent(value))) {
                    div class="meter-fill" style=(format!("width:{:.0}%", value.clamp(0.0, 100.0))) {}
                }
            }
        }
    }
}

/// A meter for a table cell: the column header already names it.
fn usage_bar(label: &str, percent: Option<f64>) -> Markup {
    html! {
        @match percent {
            Some(value) => {
                div class="usage" {
                    div class=(format!("meter-track {}", load_class(value))) role="img" aria-label=(format!("{label} {}", format::percent(value))) {
                        div class="meter-fill" style=(format!("width:{:.0}%", value.clamp(0.0, 100.0))) {}
                    }
                    span class="meter-value" { (format::percent(value)) }
                }
            },
            None => { "–" },
        }
    }
}

fn hue(name: &str) -> u32 {
    name.bytes().fold(7u32, |acc, byte| {
        acc.wrapping_mul(31).wrapping_add(u32::from(byte))
    }) % 360
}

fn monogram(name: &str) -> String {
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

/// `https://git.example.test/path` becomes `git.example.test`.
fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

/// Discovered apps are named after their host; show its first label as the title.
fn display_name(app: &App) -> &str {
    match app.source {
        AppSource::Declared => app.name.as_str(),
        AppSource::Discovered => app.name.split('.').next().unwrap_or(app.name.as_str()),
    }
}

fn poster(cx: &Ctx, app: &App) -> Markup {
    let name = display_name(app);
    html! {
        a class="poster" href=(app.url) rel="noopener noreferrer" style=(format!("--hue:{}", hue(&app.name))) {
            span class="poster-mono" aria-hidden="true" { (monogram(name)) }
            span class="poster-kind" { (app.category) }
            span class="poster-name" { (name) }
            span class="poster-host" { (host_of(&app.url)) }
            (pill(cx, app.health))
        }
    }
}

fn posters(cx: &Ctx, apps: &[App]) -> Markup {
    html! {
        @if apps.is_empty() {
            (nothing(cx))
        } @else {
            div class="posters" {
                @for app in apps { (poster(cx, app)) }
            }
        }
    }
}

fn machine_card(cx: &Ctx, machine: &Machine) -> Markup {
    let health = if machine.up { Health::Up } else { Health::Down };
    html! {
        article class="card" {
            header class="card-head" {
                h3 { (machine.name) }
                (pill(cx, health))
            }
            div class="meters" {
                (meter(cx.t("infra.cpu"), machine.cpu_percent))
                (meter(cx.t("infra.memory"), machine.memory_percent))
            }
            p class="card-foot" {
                @match (machine.root_avail_bytes, machine.root_size_bytes) {
                    (Some(avail), Some(size)) => {
                        (format::bytes(cx.lang, avail)) " " (cx.t("storage.free_of")) " " (format::bytes(cx.lang, size))
                    },
                    _ => { (cx.t("common.no_data")) },
                }
            }
        }
    }
}

fn machine_cards(cx: &Ctx, machines: &[Machine]) -> Markup {
    html! {
        @if machines.is_empty() {
            (nothing(cx))
        } @else {
            div class="grid" {
                @for machine in machines { (machine_card(cx, machine)) }
            }
        }
    }
}

fn attention_card(cx: &Ctx, item: &Attention) -> Markup {
    html! {
        a class=(format!("card attention {}", item.severity.slug())) href=(item.module.path()) {
            span class="attention-kind" { (cx.t(attention_key(item.kind))) }
            strong {
                @if item.kind == AttentionKind::Provider {
                    (cx.t(module_key(item.module)))
                } @else {
                    (item.title)
                }
            }
            @if !item.detail.is_empty() {
                span class="attention-detail" { (item.detail) }
            }
        }
    }
}

pub fn overview(cx: &Ctx, data: &Overview) -> Markup {
    let headline = if data.attention.is_empty() {
        cx.t("overview.all_good")
    } else {
        cx.t("overview.needs_you")
    };
    let body = html! {
        header class=(format!("hero {}", data.health.slug())) {
            p class="eyebrow" { (cx.title) }
            h1 { (headline) }
            ul class="facts" {
                @if let Some(summary) = data.checks.ready() {
                    li { strong { (summary.healthy) "/" (summary.total) } " " (cx.t("overview.checks_ok")) }
                }
                @if let Some(machines) = data.machines.ready() {
                    li { strong { (machines.iter().filter(|m| m.up).count()) "/" (machines.len()) } " " (cx.t("overview.machines_up")) }
                }
                li { strong { (data.attention.len()) } " " (cx.t("overview.attention_count")) }
            }
        }
        @if !data.attention.is_empty() {
            section class="shelf" aria-labelledby="attention-title" {
                h2 id="attention-title" class="attention-title" { (cx.t("overview.attention")) }
                div class="grid" {
                    @for item in &data.attention { (attention_card(cx, item)) }
                }
            }
        }
        section class="shelf" aria-labelledby="apps-title" {
            h2 id="apps-title" { (cx.t("nav.apps")) }
            (section(cx, &data.apps, "[[apps]], [providers.kubernetes]", |apps| posters(cx, apps)))
        }
        section class="shelf" aria-labelledby="machines-title" {
            h2 id="machines-title" { (cx.t("infra.machines")) }
            (section(cx, &data.machines, "[providers.prometheus]", |machines| machine_cards(cx, machines)))
        }
    };
    layout(cx, cx.t("nav.overview"), body)
}

pub fn apps(cx: &Ctx, data: &Section<Vec<App>>) -> Markup {
    let body = html! {
        (page_head(cx.t("nav.apps")))
        section class="shelf" {
            (section(cx, data, "[[apps]], [providers.kubernetes]", |apps| posters(cx, apps)))
        }
    };
    layout(cx, cx.t("nav.apps"), body)
}

pub fn media(cx: &Ctx, data: &Media) -> Markup {
    let body = html! {
        (page_head(cx.t("nav.media")))
        @if data.servers.is_empty() {
            section class="shelf" {
                (section(cx, &Section::<()>::NotConfigured, "[providers.plex]", |_| html! {}))
            }
        }
        @for server in &data.servers {
            section class="shelf" {
                h2 { (server.name) " · " (cx.t("media.playing")) }
                (section(cx, &server.playing, "[providers.plex]", |playing| html! {
                    @if playing.is_empty() {
                        div class="empty" { p { (cx.t("media.nothing_playing")) } }
                    } @else {
                        div class="grid" {
                            @for item in playing {
                                article class="card" {
                                    header class="card-head" {
                                        h3 { (item.title) }
                                        @if let Some(state) = &item.state {
                                            span class="pill up" { (state) }
                                        }
                                    }
                                    p class="card-foot" {
                                        (item.user.as_deref().unwrap_or("–")) " · " (item.player.as_deref().unwrap_or("–"))
                                    }
                                }
                            }
                        }
                    }
                }))
            }
            section class="shelf" {
                h2 { (server.name) " · " (cx.t("media.libraries")) }
                (section(cx, &server.libraries, "[providers.plex]", |libraries| html! {
                    @if libraries.is_empty() { (nothing(cx)) } @else {
                        div class="posters" {
                            @for library in libraries {
                                div class="poster" style=(format!("--hue:{}", hue(&library.title))) {
                                    span class="poster-mono" aria-hidden="true" { (monogram(&library.title)) }
                                    span class="poster-kind" { (library.kind) }
                                    span class="poster-name" { (library.title) }
                                    span class="poster-host" {
                                        @match library.items {
                                            Some(items) => { (items) " " (cx.t("media.items")) },
                                            None => { (cx.t("common.no_data")) },
                                        }
                                    }
                                }
                            }
                        }
                    }
                }))
            }
        }
    };
    layout(cx, cx.t("nav.media"), body)
}

pub fn code(cx: &Ctx, data: &Code) -> Markup {
    let body = html! {
        (page_head(cx.t("nav.code")))
        @if data.hosts.is_empty() {
            section class="shelf" {
                (section(cx, &Section::<()>::NotConfigured, "[providers.forgejo]", |_| html! {}))
            }
        }
        @for host in &data.hosts {
            section class="shelf" {
                h2 { (host.name) }
                (section(cx, &host.repositories, "[providers.forgejo]", |repositories| html! {
                    @if repositories.is_empty() { (nothing(cx)) } @else {
                        div class="table-wrap" {
                            table {
                                thead { tr {
                                    th scope="col" { (cx.t("code.repository")) }
                                    th scope="col" { (cx.t("code.description")) }
                                    th scope="col" { (cx.t("code.visibility")) }
                                    th scope="col" class="num" { (cx.t("code.issues")) }
                                    th scope="col" { (cx.t("code.updated")) }
                                } }
                                tbody {
                                    @for repository in repositories {
                                        tr {
                                            th scope="row" {
                                                a href=(repository.url) rel="noopener noreferrer" { (repository.full_name) }
                                            }
                                            td { (repository.description) }
                                            td {
                                                @if repository.private { (cx.t("code.private")) } @else { (cx.t("code.public")) }
                                            }
                                            td class="num" { (repository.open_issues) }
                                            td {
                                                @match &repository.updated_at {
                                                    Some(when) => { (format::timestamp(when)) },
                                                    None => { "–" },
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }))
            }
        }
    };
    layout(cx, cx.t("nav.code"), body)
}

fn agent_card(cx: &Ctx, agent: &Agent) -> Markup {
    html! {
        article class="card" {
            header class="card-head" {
                h3 { (agent.name) }
                (pill(cx, agent.health))
            }
            @if !agent.role.is_empty() {
                p { (agent.role) }
            }
            @if let Some(reference) = &agent.workload_ref {
                p class="card-foot" {
                    (cx.t("agents.workload")) " " code { (reference) } " "
                    @match &agent.workload {
                        Some(workload) => { (workload.ready) "/" (workload.desired) " " (cx.t("agents.ready")) },
                        None => { (cx.t("agents.workload_missing")) },
                    }
                }
            }
            @if let Some(url) = &agent.url {
                p { a class="button" href=(url) rel="noopener noreferrer" { (cx.t("agents.open")) } }
            }
        }
    }
}

pub fn agents(cx: &Ctx, data: &Section<Vec<Agent>>) -> Markup {
    let body = html! {
        (page_head(cx.t("nav.agents")))
        section class="shelf" {
            (section(cx, data, "[[agents]]", |agents| html! {
                div class="grid" {
                    @for agent in agents { (agent_card(cx, agent)) }
                }
            }))
        }
    };
    layout(cx, cx.t("nav.agents"), body)
}

fn dns_outcome(cx: &Ctx, outcome: &DnsOutcome) -> Markup {
    html! {
        @match outcome {
            DnsOutcome::Addresses(addresses) => { code { (addresses.join(", ")) } },
            DnsOutcome::NotFound => { span class="missing" { (cx.t("network.not_found")) } },
            DnsOutcome::Failed(reason) => { span class="missing" { (cx.t("network.no_answer")) " (" (reason) ")" } },
        }
    }
}

pub fn network(cx: &Ctx, data: &Network) -> Markup {
    let body = html! {
        (page_head(cx.t("nav.network")))
        (section(cx, &data.dns, "[[network.resolvers]]", |dns| html! {
            section class="shelf" aria-labelledby="resolvers-title" {
                h2 id="resolvers-title" { (cx.t("network.resolvers")) }
                div class="table-wrap" {
                    table {
                        thead { tr {
                            th scope="col" { (cx.t("infra.name")) }
                            th scope="col" { (cx.t("network.address")) }
                            th scope="col" { (cx.t("infra.state")) }
                        } }
                        tbody {
                            @for resolver in &dns.resolvers {
                                tr {
                                    th scope="row" { (resolver.name) }
                                    td { code { (resolver.address) } }
                                    td { (pill(cx, resolver.health)) }
                                }
                            }
                        }
                    }
                }
            }
            section class="shelf" aria-labelledby="names-title" {
                h2 id="names-title" { (cx.t("network.names")) }
                p class="card-foot" { (cx.t("network.note")) }
                @if dns.names.is_empty() { (nothing(cx)) } @else {
                    div class="table-wrap" {
                        table {
                            thead { tr {
                                th scope="col" { (cx.t("infra.name")) }
                                @for resolver in &dns.resolvers {
                                    th scope="col" { (resolver.name) }
                                }
                                th scope="col" { (cx.t("infra.state")) }
                            } }
                            tbody {
                                @for name in &dns.names {
                                    tr {
                                        th scope="row" { (name.name) }
                                        @for answer in &name.answers {
                                            td { (dns_outcome(cx, &answer.outcome)) }
                                        }
                                        td { (pill(cx, name.health)) }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }))
    };
    layout(cx, cx.t("nav.network"), body)
}

pub fn infra(cx: &Ctx, data: &Infra) -> Markup {
    let body = html! {
        (page_head(cx.t("nav.infra")))
        section class="shelf" aria-labelledby="machines-title" {
            h2 id="machines-title" { (cx.t("infra.machines")) }
            (section(cx, &data.machines, "[providers.prometheus]", |machines| machine_cards(cx, machines)))
        }
        section class="shelf" aria-labelledby="nodes-title" {
            h2 id="nodes-title" { (cx.t("infra.cluster_nodes")) }
            (section(cx, &data.nodes, "[providers.kubernetes]", |nodes| html! {
                @if nodes.is_empty() { (nothing(cx)) } @else {
                    div class="table-wrap" {
                        table {
                            thead { tr {
                                th scope="col" { (cx.t("infra.name")) }
                                th scope="col" { (cx.t("infra.roles")) }
                                th scope="col" { (cx.t("infra.version")) }
                                th scope="col" { (cx.t("infra.state")) }
                            } }
                            tbody {
                                @for node in nodes {
                                    tr {
                                        th scope="row" { (node.name) }
                                        td { (node.roles.join(", ")) }
                                        td { (node.version) }
                                        td { (pill(cx, if node.ready { Health::Up } else { Health::Down })) }
                                    }
                                }
                            }
                        }
                    }
                }
            }))
        }
        section class="shelf" aria-labelledby="workloads-title" {
            h2 id="workloads-title" { (cx.t("infra.workloads")) }
            (section(cx, &data.workloads, "[providers.kubernetes]", |workloads| html! {
                @if workloads.is_empty() { (nothing(cx)) } @else {
                    div class="table-wrap" {
                        table {
                            thead { tr {
                                th scope="col" { (cx.t("infra.name")) }
                                th scope="col" { (cx.t("infra.namespace")) }
                                th scope="col" { (cx.t("infra.kind")) }
                                th scope="col" { (cx.t("infra.ready")) }
                                th scope="col" { (cx.t("infra.state")) }
                            } }
                            tbody {
                                @for workload in workloads {
                                    tr {
                                        th scope="row" { (workload.name) }
                                        td { (workload.namespace) }
                                        td { (workload.kind) }
                                        td class="num" { (workload.ready) "/" (workload.desired) }
                                        td { (pill(cx, workload.health())) }
                                    }
                                }
                            }
                        }
                    }
                }
            }))
        }
    };
    layout(cx, cx.t("nav.infra"), body)
}

fn robustness_health(robustness: &str) -> Health {
    match robustness {
        "healthy" => Health::Up,
        "degraded" => Health::Degraded,
        "faulted" => Health::Down,
        _ => Health::Unknown,
    }
}

pub fn storage(cx: &Ctx, data: &Storage) -> Markup {
    let body = html! {
        (page_head(cx.t("nav.storage")))
        section class="shelf" aria-labelledby="filesystems-title" {
            h2 id="filesystems-title" { (cx.t("storage.filesystems")) }
            (section(cx, &data.filesystems, "[providers.prometheus]", |filesystems| html! {
                @if filesystems.is_empty() { (nothing(cx)) } @else {
                    div class="table-wrap" {
                        table {
                            thead { tr {
                                th scope="col" { (cx.t("storage.machine")) }
                                th scope="col" { (cx.t("storage.mountpoint")) }
                                th scope="col" { (cx.t("storage.type")) }
                                th scope="col" class="num" { (cx.t("storage.free")) }
                                th scope="col" class="num" { (cx.t("storage.size")) }
                                th scope="col" { (cx.t("storage.used")) }
                            } }
                            tbody {
                                @for fs in filesystems {
                                    tr {
                                        th scope="row" { (fs.machine) }
                                        td { code { (fs.mountpoint) } }
                                        td { (fs.fstype) }
                                        td class="num" { (format::bytes(cx.lang, fs.avail_bytes)) }
                                        td class="num" { (format::bytes(cx.lang, fs.size_bytes)) }
                                        td class="wide" { (usage_bar(cx.t("storage.used"), used_percent(fs.size_bytes, fs.avail_bytes))) }
                                    }
                                }
                            }
                        }
                    }
                }
            }))
        }
        section class="shelf" aria-labelledby="volumes-title" {
            h2 id="volumes-title" { (cx.t("storage.volumes")) }
            (section(cx, &data.volumes, "[providers.kubernetes] longhorn = true", |volumes| html! {
                @if volumes.is_empty() { (nothing(cx)) } @else {
                    div class="table-wrap" {
                        table {
                            thead { tr {
                                th scope="col" { (cx.t("storage.volume")) }
                                th scope="col" { (cx.t("infra.namespace")) }
                                th scope="col" class="num" { (cx.t("storage.size")) }
                                th scope="col" class="num" { (cx.t("storage.replicas")) }
                                th scope="col" { (cx.t("infra.state")) }
                                th scope="col" { (cx.t("storage.robustness")) }
                            } }
                            tbody {
                                @for volume in volumes {
                                    tr {
                                        th scope="row" { (volume.claim.as_deref().unwrap_or(&volume.name)) }
                                        td { (volume.namespace.as_deref().unwrap_or("–")) }
                                        td class="num" {
                                            @match volume.size_bytes {
                                                Some(size) => { (format::bytes(cx.lang, size)) },
                                                None => { "–" },
                                            }
                                        }
                                        td class="num" {
                                            @match volume.replicas {
                                                Some(replicas) => { (replicas) },
                                                None => { "–" },
                                            }
                                        }
                                        td { (volume.state) }
                                        td { (pill(cx, robustness_health(&volume.robustness))) }
                                    }
                                }
                            }
                        }
                    }
                }
            }))
        }
    };
    layout(cx, cx.t("nav.storage"), body)
}

fn used_percent(size: f64, avail: f64) -> Option<f64> {
    if size > 0.0 {
        Some(((size - avail) / size * 100.0).clamp(0.0, 100.0))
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

pub fn monitoring(cx: &Ctx, data: &Monitoring) -> Markup {
    let body = html! {
        (page_head(cx.t("nav.monitoring")))
        section class="shelf" aria-labelledby="alerts-title" {
            h2 id="alerts-title" { (cx.t("monitoring.alerts")) }
            (section(cx, &data.alerts, "[providers.alertmanager]", |alerts| html! {
                @if alerts.is_empty() {
                    div class="empty good" { p { (cx.t("monitoring.no_alerts")) } }
                } @else {
                    div class="grid" {
                        @for alert in alerts {
                            article class=(format!("card attention {}", if alert.severity == "critical" { "down" } else { "degraded" })) {
                                span class="attention-kind" { (alert.severity) }
                                strong { (alert.name) }
                                @if !alert.summary.is_empty() {
                                    span class="attention-detail" { (alert.summary) }
                                }
                                span class="attention-detail" { (cx.t("monitoring.since")) " " (format::timestamp(&alert.since)) }
                            }
                        }
                    }
                }
            }))
        }
        section class="shelf" aria-labelledby="checks-title" {
            h2 id="checks-title" { (cx.t("monitoring.checks")) }
            (section(cx, &data.checks, "[providers.gatus]", |checks| html! {
                @if checks.is_empty() { (nothing(cx)) } @else {
                    @for (group, members) in grouped(checks) {
                        div class="table-wrap" {
                            table {
                                caption { @if group.is_empty() { (cx.t("monitoring.checks")) } @else { (group) } }
                                thead { tr {
                                    th scope="col" { (cx.t("infra.name")) }
                                    th scope="col" class="num" { (cx.t("monitoring.response")) }
                                    th scope="col" { (cx.t("infra.state")) }
                                } }
                                tbody {
                                    @for check in members {
                                        tr {
                                            th scope="row" { (check.name) }
                                            td class="num" {
                                                @match check.response_ms {
                                                    Some(ms) => { (ms) " ms" },
                                                    None => { "–" },
                                                }
                                            }
                                            td { (pill(cx, if check.healthy { Health::Up } else { Health::Down })) }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }))
        }
    };
    layout(cx, cx.t("nav.monitoring"), body)
}

pub fn machine_learning(cx: &Ctx, data: &MachineLearning) -> Markup {
    let body = html! {
        (page_head(cx.t("nav.ml")))
        @if data.sources.is_empty() {
            section class="shelf" {
                (section(cx, &Section::<()>::NotConfigured, "[providers.openai], [providers.huggingface]", |_| html! {}))
            }
        }
        @for source in &data.sources {
            section class="shelf" {
                h2 { (source.name) }
                (section(cx, &source.models, "[providers.openai], [providers.huggingface]", |models| html! {
                    @if models.is_empty() { (nothing(cx)) } @else {
                        div class="table-wrap" {
                            table {
                                thead { tr {
                                    th scope="col" { (cx.t("ml.model")) }
                                    th scope="col" { (cx.t("ml.owner")) }
                                } }
                                tbody {
                                    @for model in models {
                                        tr {
                                            th scope="row" {
                                                @match &model.url {
                                                    Some(url) => { a href=(url) rel="noopener noreferrer" { (model.id) } },
                                                    None => { (model.id) },
                                                }
                                            }
                                            td { (model.owner.as_deref().unwrap_or("–")) }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }))
            }
        }
    };
    layout(cx, cx.t("nav.ml"), body)
}

pub fn vault(cx: &Ctx, data: &Vault) -> Markup {
    let body = html! {
        (page_head(cx.t("nav.vault")))
        section class="shelf" {
            (section(cx, &data.status, "[providers.vaultwarden]", |status| html! {
                article class="card vault" {
                    header class="card-head" {
                        h3 { (status.url) }
                        (pill(cx, Health::Up))
                    }
                    @if let Some(version) = &status.version {
                        p { (cx.t("vault.version")) " " (version) }
                    }
                    p class="card-foot" { (cx.t("vault.note")) }
                    p { a class="button" href=(status.url) rel="noopener noreferrer" { (cx.t("vault.open")) } }
                }
            }))
        }
    };
    layout(cx, cx.t("nav.vault"), body)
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
    fn discovered_apps_show_the_first_label_of_their_host() {
        let app = |name: &str, source: AppSource| App {
            name: name.to_string(),
            url: format!("https://{name}/path?x=1"),
            category: String::new(),
            source,
            health: Health::Unknown,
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
    fn hues_are_stable_and_in_range() {
        assert_eq!(hue("plex"), hue("plex"));
        assert!(hue("anything at all") < 360);
    }

    #[test]
    fn used_space_is_a_percentage_of_size() {
        assert_eq!(used_percent(100.0, 25.0), Some(75.0));
        assert_eq!(used_percent(0.0, 0.0), None);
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
}

// ---- The generic renderer -------------------------------------------------
//
// Everything below draws a `Screen`: blocks built by the kernel, already
// translated. It names no module and no service.

fn status_pill(health: Health, label: &str) -> Markup {
    html! {
        span class=(format!("pill {}", health.slug())) { (label) }
    }
}

fn cell(cell: &Cell) -> Markup {
    match cell {
        Cell::Text { text } => html! { (text) },
        Cell::Link { text, url } => html! {
            a href=(url) rel="noopener noreferrer" { (text) }
        },
        Cell::Status { health, label } => status_pill(*health, label),
        Cell::Meter { percent, label } => usage_bar(label, Some(*percent)),
        Cell::Tags { tags } => html! {
            span class="tags" {
                @for tag in tags { span class="tag" { (tag) } }
            }
        },
        Cell::Empty => html! { "–" },
    }
}

fn card(style: CardStyle, card: &Card) -> Markup {
    let inner = html! {
        @if style == CardStyle::Poster {
            span class="poster-mono" aria-hidden="true" { (monogram(&card.title)) }
            @if let Some(eyebrow) = &card.eyebrow { span class="poster-kind" { (eyebrow) } }
            span class="poster-name" { (card.title) }
            @if let Some(detail) = &card.detail { span class="poster-host" { (detail) } }
            @if let Some(status) = &card.status { (status_pill(status.health, &status.label)) }
        } @else {
            @if let Some(eyebrow) = &card.eyebrow { span class="attention-kind" { (eyebrow) } }
            span class="card-head" {
                strong { (card.title) }
                @if let Some(status) = &card.status { (status_pill(status.health, &status.label)) }
            }
            @if let Some(detail) = &card.detail { span class="attention-detail" { (detail) } }
            @if !card.meters.is_empty() {
                span class="meters" {
                    @for item in &card.meters { (meter(&item.label, item.percent)) }
                }
            }
            @if let Some(footer) = &card.footer { span class="card-foot" { (footer) } }
        }
    };
    let class = match (style, &card.status) {
        (CardStyle::Poster, _) => "poster".to_string(),
        (CardStyle::Alert, Some(status)) => format!("card attention {}", status.health.slug()),
        (CardStyle::Alert, None) => "card attention".to_string(),
        (CardStyle::Panel, _) => "card".to_string(),
    };
    let accent = format!("--hue:{}", hue(&card.title));
    html! {
        @match &card.url {
            Some(url) => { a class=(class) href=(url) rel="noopener noreferrer" style=(accent) { (inner) } },
            None => { div class=(class) style=(accent) { (inner) } },
        }
    }
}

fn block(block: &Block) -> Markup {
    match block {
        Block::Hero {
            eyebrow,
            headline,
            health,
            facts,
        } => html! {
            header class=(format!("hero {}", health.slug())) {
                p class="eyebrow" { (eyebrow) }
                h1 { (headline) }
                @if !facts.is_empty() {
                    ul class="facts" {
                        @for fact in facts { li { strong { (fact.value) } " " (fact.label) } }
                    }
                }
            }
        },
        Block::Table {
            title,
            columns,
            rows,
        } => html! {
            section class="shelf" {
                h2 { (title) }
                div class="table-wrap" {
                    table {
                        thead { tr {
                            @for column in columns {
                                th scope="col" class=[column.numeric.then_some("num")] { (column.label) }
                            }
                        } }
                        tbody {
                            @for row in rows {
                                tr {
                                    @for (index, item) in row.iter().enumerate() {
                                        @if index == 0 {
                                            th scope="row" { (cell(item)) }
                                        } @else {
                                            td class=[columns.get(index).is_some_and(|column| column.numeric).then_some("num")] { (cell(item)) }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        },
        Block::Cards {
            title,
            style,
            cards,
        } => html! {
            section class="shelf" {
                h2 { (title) }
                div class=(if *style == CardStyle::Poster { "posters" } else { "grid" }) {
                    @for item in cards { (card(*style, item)) }
                }
            }
        },
        Block::Notice {
            title,
            tone,
            text,
            code,
        } => html! {
            section class="shelf" {
                h2 { (title) }
                div class=(if *tone == Tone::Failed { "empty failed" } else { "empty" }) role=[(*tone == Tone::Failed).then_some("alert")] {
                    p class="empty-title" { (text) }
                    @if let Some(code) = code { pre { code { (code) } } }
                }
            }
        },
    }
}

/// Draws any screen. A screen that opens with a hero needs no page heading.
pub fn screen(cx: &Ctx, screen: &Screen) -> Markup {
    let has_hero = matches!(screen.blocks.first(), Some(Block::Hero { .. }));
    let body = html! {
        @if !has_hero { (page_head(&screen.title)) }
        @for item in &screen.blocks { (block(item)) }
    };
    layout(cx, &screen.title, body)
}
