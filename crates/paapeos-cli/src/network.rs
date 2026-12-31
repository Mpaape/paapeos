//! `paapeos net`: the network services of the lab (ADR 28). Reads a DNS
//! filter in detail, reads its query log when the server allows it, and
//! acts on it, asking first.

use crate::apps::{ask, draw, json_of, table};
use crate::args::NetCommand;
use crate::commands::Ctx;
use crate::render::{Line, Role};
use crate::text::clean;
use crate::CliError;
use paapeos_client::Client;
use paapeos_core::model::{time, AuditOutcome};
use paapeos_core::network::access::{KeyExpiry, KeyKind, PeerRoute};
use paapeos_core::network::{ActionRequest, ListKind, NetworkAction, Protection};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{Block, Cell};
use paapeos_core::Section;

fn rows<T>(
    ctx: &Ctx<'_>,
    section: &Section<Vec<T>>,
    row: impl Fn(&T) -> Vec<Cell>,
) -> Vec<Vec<Cell>> {
    match section {
        Section::Ready(items) => items.iter().map(row).collect(),
        Section::NotConfigured => vec![vec![Cell::text(ctx.t("cli.net.none"))]],
        Section::Failed(failure) => vec![vec![Cell::text(clean(&failure.message))]],
    }
}

fn protection(ctx: &Ctx<'_>, protection: Protection) -> String {
    ctx.t(match protection {
        Protection::On => "cli.net.on",
        Protection::Paused => "cli.net.paused",
        Protection::Off => "cli.net.off",
        _ => "cli.net.unknown",
    })
}

/// Runs `paapeos net ...`.
pub(crate) async fn run(
    client: &Client,
    command: &NetCommand,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let action = match command {
        NetCommand::Filter { id } => return filter(client, id, ctx).await,
        NetCommand::Access { id } => return access(client, id, ctx).await,
        NetCommand::Firewall { id } => return firewall(client, id, ctx).await,
        NetCommand::Enrol { source, device, .. } => NetworkAction::EnrolDevice {
            source: source.clone(),
            device: device.clone(),
        },
        NetCommand::Revoke { source, peer, .. } => NetworkAction::RevokePeer {
            source: source.clone(),
            peer: peer.clone(),
        },
        NetCommand::Queries { id, limit } => {
            let queries = client.network_queries(id, *limit).await?;
            if ctx.json {
                return ctx.json_value(&json_of(&queries));
            }
            let rows = queries
                .iter()
                .map(|query| {
                    vec![
                        Cell::text(
                            query
                                .at
                                .map(|at| format::timestamp(&time::rfc3339(at)))
                                .unwrap_or_default(),
                        ),
                        Cell::text(clean(&query.client)),
                        Cell::text(clean(&query.name)),
                        Cell::text(if query.blocked { "✕" } else { "" }),
                    ]
                })
                .collect();
            let block = table(
                ctx,
                "cli.net.queries",
                &[
                    "cli.net.when",
                    "cli.net.client",
                    "cli.net.name",
                    "cli.net.blocked",
                ],
                rows,
            );
            return draw(ctx, vec![block]);
        }
        NetCommand::Pause {
            source, minutes, ..
        } => NetworkAction::PauseFiltering {
            source: source.clone(),
            minutes: *minutes,
        },
        NetCommand::Resume { source, .. } => NetworkAction::ResumeFiltering {
            source: source.clone(),
        },
        NetCommand::AddRecord {
            source,
            name,
            address,
            ..
        } => NetworkAction::AddRecord {
            source: source.clone(),
            name: name.clone(),
            answer: address.clone(),
        },
        NetCommand::RemoveRecord {
            source,
            name,
            address,
            ..
        } => NetworkAction::RemoveRecord {
            source: source.clone(),
            name: name.clone(),
            answer: address.clone(),
        },
        NetCommand::Allow { source, name, .. } => NetworkAction::ListName {
            source: source.clone(),
            name: name.clone(),
            list: ListKind::Allow,
        },
        NetCommand::Block { source, name, .. } => NetworkAction::ListName {
            source: source.clone(),
            name: name.clone(),
            list: ListKind::Block,
        },
        NetCommand::Unlist { source, name, .. } => NetworkAction::UnlistName {
            source: source.clone(),
            name: name.clone(),
        },
    };
    act(client, action, command.yes(), ctx).await
}

/// Asks first, then carries out `action` and says how it ended.
async fn act(
    client: &Client,
    action: NetworkAction,
    yes: bool,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let what = clean(&format!(
        "{} {}",
        action.audit_name(),
        action.audit_target()
    ));
    ask(
        ctx,
        yes,
        ctx.texts.fill("cli.net.ask", &[("action", &what)]),
    )?;
    let outcome = client
        .network_act(&ActionRequest {
            action,
            confirm: true,
        })
        .await?;
    if ctx.json {
        return ctx.json_value(&json_of(&outcome.answer));
    }
    let event = &outcome.answer.event;
    if let Some(enrolment) = &outcome.answer.enrolment {
        // Printed once, as it came: this is the only copy.
        let mut lines = vec![
            Line::of(ctx.t("cli.net.enrolled"), Role::Warn),
            Line::blank(),
        ];
        lines.extend(
            enrolment
                .config
                .lines()
                .map(|line| Line::of(clean(line), Role::Code)),
        );
        return ctx.lines(&lines);
    }
    let line = match &event.outcome {
        AuditOutcome::Succeeded => Line::of(ctx.t("cli.net.done"), Role::Good),
        AuditOutcome::Refused(reason) => Line::of(
            ctx.texts
                .fill("cli.net.refused", &[("reason", &clean(reason))]),
            Role::Bad,
        ),
        AuditOutcome::Failed(reason) => Line::of(
            ctx.texts
                .fill("cli.net.failed", &[("reason", &clean(reason))]),
            Role::Bad,
        ),
        _ => Line::of(ctx.t("cli.net.done"), Role::Muted),
    };
    ctx.lines(&[line])
}

/// Each issue as its word and its value: `private_address 192.168.77.2`.
fn issues(issues: &[paapeos_core::network::access::ProbeIssue]) -> String {
    issues
        .iter()
        .map(|issue| {
            let value = json_of(issue);
            let words: Vec<String> = value
                .as_object()
                .map(|fields| {
                    let mut words = vec![fields
                        .get("issue")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("unknown")
                        .to_string()];
                    words.extend(
                        fields
                            .iter()
                            .filter(|(key, _)| *key != "issue")
                            .filter_map(|(_, value)| value.as_str().map(str::to_string)),
                    );
                    words
                })
                .unwrap_or_default();
            words.join(" ")
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// `paapeos net firewall ID`: what is open to the outside first.
async fn firewall(client: &Client, id: &str, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let view = client.network_firewall(id).await?;
    if ctx.json {
        return ctx.json_value(&json_of(&view));
    }
    let open = table(
        ctx,
        "cli.net.open",
        &[
            "cli.net.zone",
            "cli.net.protocol",
            "cli.net.port",
            "cli.net.from",
            "cli.net.to",
            "cli.net.description",
        ],
        rows(ctx, &view.exposure, |opening| {
            vec![
                Cell::text(clean(&opening.zone)),
                Cell::text(clean(&opening.protocol)),
                Cell::text(clean(&opening.port)),
                Cell::text(clean(&opening.from)),
                Cell::text(clean(&opening.to)),
                Cell::text(clean(&opening.description)),
            ]
        }),
    );
    let certificates = table(
        ctx,
        "cli.net.certificates",
        &["cli.net.name", "cli.net.subject", "cli.net.expires"],
        rows(ctx, &view.certificates, |certificate| {
            vec![
                Cell::text(clean(&certificate.name)),
                Cell::text(clean(&certificate.subject)),
                Cell::text(format::timestamp(&time::rfc3339(certificate.expires))),
            ]
        }),
    );
    let rules = table(
        ctx,
        "cli.net.firewall_rules",
        &[
            "cli.net.description",
            "cli.net.list",
            "cli.net.zone",
            "cli.net.protocol",
            "cli.net.from",
            "cli.net.to",
            "cli.net.port",
        ],
        rows(ctx, &view.rules, |rule| {
            vec![
                Cell::text(clean(&rule.description)),
                Cell::text(if rule.enabled {
                    format!("{:?}", rule.action).to_lowercase()
                } else {
                    "off".to_string()
                }),
                Cell::text(clean(&rule.zones.join(","))),
                Cell::text(clean(&rule.protocol)),
                Cell::text(clean(&rule.source)),
                Cell::text(clean(&rule.destination)),
                Cell::text(clean(&rule.port)),
            ]
        }),
    );
    ctx.lines(&[
        Line::of(clean(&view.name), Role::Strong),
        Line::of(ctx.t("cli.net.read_only"), Role::Muted),
    ])?;
    draw(ctx, vec![open, certificates, rules])
}

/// `paapeos net access ID`: devices first, then whether it can work.
async fn access(client: &Client, id: &str, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let view = client.network_access(id).await?;
    if ctx.json {
        return ctx.json_value(&json_of(&view));
    }
    let probe = match &view.probe {
        Section::Ready(probe) if probe.works => Line::of(ctx.t("cli.net.works"), Role::Good),
        Section::Ready(probe) => Line::of(
            ctx.texts.fill(
                "cli.net.cannot_work",
                &[("why", &clean(&issues(&probe.issues)))],
            ),
            Role::Bad,
        ),
        Section::NotConfigured => Line::of(ctx.t("cli.net.none"), Role::Muted),
        Section::Failed(failure) => Line::of(clean(&failure.message), Role::Bad),
    };
    // The columns of what a service tells only when one of its devices
    // has it: a service that does not say leaves them out.
    let peers = view.peers.ready().map(Vec::as_slice).unwrap_or_default();
    let expiry = peers.iter().any(|peer| peer.key_expiry.is_some());
    let offers = peers.iter().any(|peer| peer.routes.is_some());
    let mut headings = vec![
        "cli.net.peer",
        "cli.net.name",
        "cli.net.address",
        "cli.net.online",
        "cli.net.last_seen",
    ];
    if expiry {
        headings.push("cli.net.key_ends");
    }
    if offers {
        headings.push("cli.net.offers");
    }
    let block = table(
        ctx,
        "cli.net.devices",
        &headings,
        rows(ctx, &view.peers, |peer| {
            let mut row = vec![
                Cell::code(clean(&peer.id)),
                Cell::text(clean(&peer.name)),
                Cell::code(clean(&peer.addresses.join(" "))),
                Cell::text(match (peer.enabled, peer.online) {
                    (false, _) => "✕",
                    (true, Some(true)) => "●",
                    _ => "○",
                }),
                Cell::text(
                    peer.last_seen
                        .map(|at| format::timestamp(&time::rfc3339(at)))
                        .unwrap_or_default(),
                ),
            ];
            if expiry {
                row.push(Cell::text(key_ends(ctx, peer.key_expiry)));
            }
            if offers {
                row.push(Cell::code(clean(&peer_routes(ctx, peer.routes.as_deref()))));
            }
            row
        }),
    );
    let mut blocks = vec![block];
    if view.keys.is_configured() {
        blocks.push(table(
            ctx,
            "cli.net.keys",
            &[
                "cli.net.key",
                "cli.net.kind",
                "cli.net.description",
                "cli.net.key_ends",
            ],
            rows(ctx, &view.keys, |key| {
                vec![
                    Cell::code(clean(&key.id)),
                    Cell::text(key_kind(ctx, key.kind)),
                    Cell::text(clean(key.description.as_deref().unwrap_or_default())),
                    Cell::text(
                        key.expires
                            .map(|at| format::timestamp(&time::rfc3339(at)))
                            .unwrap_or_default(),
                    ),
                ]
            }),
        ));
    }
    let mut lines = vec![Line::of(clean(&view.name), Role::Strong), probe];
    if view.read_only {
        lines.push(Line::of(ctx.t("network.read_only_access"), Role::Muted));
    }
    ctx.lines(&lines)?;
    draw(ctx, blocks)
}

/// When a device's key ends, empty when the service does not say.
fn key_ends(ctx: &Ctx<'_>, expiry: Option<KeyExpiry>) -> String {
    match expiry {
        Some(KeyExpiry::Never) => ctx.t("cli.net.key_never"),
        Some(KeyExpiry::At { at }) => format::timestamp(&time::rfc3339(at)),
        _ => String::new(),
    }
}

/// What a device offers, each route not approved yet marked so.
fn peer_routes(ctx: &Ctx<'_>, routes: Option<&[PeerRoute]>) -> String {
    let routes = routes.unwrap_or_default();
    let said = |name: String, approved: bool| {
        if approved {
            name
        } else {
            format!("{name} ({})", ctx.t("cli.net.not_approved"))
        }
    };
    // `0.0.0.0/0` and `::/0` together are one exit node.
    let exit: Vec<&PeerRoute> = routes.iter().filter(|route| route.is_exit()).collect();
    let mut all = Vec::new();
    if !exit.is_empty() {
        all.push(said(
            ctx.t("cli.net.exit_node"),
            exit.iter().all(|route| route.approved),
        ));
    }
    all.extend(
        routes
            .iter()
            .filter(|route| !route.is_exit())
            .map(|route| said(route.prefix.clone(), route.approved)),
    );
    all.join(", ")
}

/// What a key is for, in words.
fn key_kind(ctx: &Ctx<'_>, kind: KeyKind) -> String {
    ctx.t(match kind {
        KeyKind::Auth => "network.key_auth",
        KeyKind::Api => "network.key_api",
        KeyKind::Client => "network.key_client",
        KeyKind::Federated => "network.key_federated",
        _ => "cli.net.unknown",
    })
}

/// `paapeos net filter ID`: state first, then the details.
async fn filter(client: &Client, id: &str, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let detail = client.network_filter(id).await?;
    if ctx.json {
        return ctx.json_value(&json_of(&detail));
    }
    let headline = match &detail.status {
        Section::Ready(status) => {
            let mut line = format!(
                "{} · {}: {} · {}: {} ({:.1} %)",
                clean(&detail.name),
                ctx.t("cli.net.status"),
                protection(ctx, status.protection),
                ctx.t("cli.net.queries"),
                status.queries,
                status.blocked_percent()
            );
            if let Some(seconds) = status.resumes_in_seconds {
                line.push_str(&format!(" · {} {} s", ctx.t("cli.net.resumes"), seconds));
            }
            line
        }
        Section::NotConfigured => ctx.t("cli.net.none"),
        Section::Failed(failure) => clean(&failure.message),
    };
    let blocks: Vec<Block> = vec![
        table(
            ctx,
            "cli.net.top_blocked",
            &["cli.net.name", "cli.net.count"],
            rows(ctx, &detail.top_blocked, |item| {
                vec![
                    Cell::text(clean(&item.name)),
                    Cell::text(item.count.to_string()),
                ]
            }),
        ),
        table(
            ctx,
            "cli.net.records",
            &["cli.net.name", "cli.net.address"],
            rows(ctx, &detail.records, |item| {
                vec![
                    Cell::text(clean(&item.name)),
                    Cell::code(clean(&item.answer)),
                ]
            }),
        ),
        table(
            ctx,
            "cli.net.rules",
            &["cli.net.name", "cli.net.list"],
            rows(ctx, &detail.rules, |item| {
                vec![Cell::text(clean(&item.name)), Cell::text(item.list.slug())]
            }),
        ),
        table(
            ctx,
            "cli.net.leases",
            &["cli.net.address", "cli.net.host", "cli.net.expires"],
            rows(ctx, &detail.leases, |item| {
                vec![
                    Cell::code(clean(&item.address)),
                    Cell::text(clean(item.host.as_deref().unwrap_or_default())),
                    Cell::text(
                        item.expires
                            .map(|at| format::timestamp(&time::rfc3339(at)))
                            .unwrap_or_default(),
                    ),
                ]
            }),
        ),
    ];
    ctx.lines(&[Line::of(headline, Role::Strong)])?;
    draw(ctx, blocks)
}
