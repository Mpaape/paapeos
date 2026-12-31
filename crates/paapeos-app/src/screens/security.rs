//! The Security screens (ADR 33): one sentence, the list, then one
//! service in detail with the correction next to each finding; the house's
//! certificates; and "Trust this house".

use super::Texts;
use crate::actions::catalog::{CERTIFICATES_RENEW, EXPOSURE_APPLY, EXPOSURE_DECLARE};
use crate::apps::{clean, clean_to};
use paapeos_core::exposure::certs::{
    Authority, Constraint, IssuedState, IssuerKind, RenewalStatus, ServedState, System,
};
use paapeos_core::exposure::enforce::ApplyAnswer;
use paapeos_core::exposure::reach::{Finding, Reach, Status, Unknown};
use paapeos_core::exposure::{Certificates, Concern, View};
use paapeos_core::model::{time, Health, Module};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{
    Block, Cell, Choice, Column, Command, Field, FieldKind, LogLine, Screen, Stream, Target, Tone,
};
use paapeos_core::settings::SettingsPart;
use serde_json::json;

mod place;

pub use place::{overview, overview_read};

/// Where the authority is downloaded, as the web serves it.
pub const CERTIFICATE_PATH: &str = "/trust/house.crt";
/// Where the Apple profile is downloaded, as the web serves it.
pub const PROFILE_PATH: &str = "/trust/house.mobileconfig";

fn open_service(text: impl Into<String>, id: &str) -> Cell {
    Cell::Open {
        text: text.into(),
        target: Target::SecurityService {
            service: id.to_string(),
        },
    }
}

impl Texts<'_> {
    /// That what is shown was read `seconds` ago, and is being read again.
    pub(crate) fn read_ago(&self, seconds: u64) -> String {
        self.t("security.read_ago")
            .replace("{time}", &self.lasting(seconds))
    }
}

fn reach_name(tx: &Texts<'_>, reach: Reach) -> String {
    tx.t(&format!("security.reach.{}", reach.slug()))
}

/// What a finding says, in words.
fn finding_text(tx: &Texts<'_>, finding: &Finding) -> String {
    let base = tx.t(&format!("security.finding.{}", finding.slug()));
    match finding {
        Finding::PublishedBeyond { via, name, reach } => base
            .replace("{via}", &tx.t(&format!("security.via.{via}")))
            .replace("{name}", name)
            .replace("{reach}", &reach_name(tx, *reach)),
        Finding::OpenWithoutSignIn { name } => base.replace("{name}", name),
        Finding::AdminWithoutSignIn { url } | Finding::CredentialsOverHttp { url } => {
            base.replace("{url}", url)
        }
        Finding::NoSignInInFront { reach } => base.replace("{reach}", &reach_name(tx, *reach)),
        Finding::Ended { until } => {
            base.replace("{until}", &format::timestamp(&time::rfc3339(*until)))
        }
        _ => base,
    }
}

/// The correction next to a finding.
fn fix_text(tx: &Texts<'_>, finding: &Finding) -> String {
    tx.t(&format!("security.fix.{}", finding.slug()))
}

fn unknown_text(tx: &Texts<'_>, unknown: &Unknown) -> String {
    let base = tx.t(&format!("security.unknown.{}", unknown.slug()));
    match unknown {
        Unknown::RoutesUnreadable { source, error } => {
            base.replace("{source}", source).replace("{error}", error)
        }
        Unknown::RouteReach { name } => base.replace("{name}", name),
        Unknown::NotProbed { error } => base.replace("{error}", error),
        _ => base,
    }
}

fn concern_row(tx: &Texts<'_>, view: &View, concern: &Concern) -> Vec<Cell> {
    let certificates = || Cell::Open {
        text: tx.t("security.certificates"),
        target: Target::Settings {
            part: SettingsPart::Certificates,
            item: None,
        },
    };
    match concern {
        Concern::Reach { service, finding } => {
            let name = view
                .reach
                .service(service)
                .map_or(service.as_str(), |s| s.service.name.as_str());
            vec![
                open_service(name, service),
                Cell::text(finding_text(tx, finding)),
                Cell::text(fix_text(tx, finding)),
            ]
        }
        Concern::SignIn {
            name,
            host,
            asked,
            by_route,
            direct,
            finding,
        } => {
            let Finding::SignInBeside { address } = finding else {
                return vec![Cell::Empty, Cell::Empty, Cell::Empty];
            };
            // "Asks for sign-in at the host" is said only of a route that
            // does.
            let sentence = match (direct, asked) {
                (true, _) => "security.finding.sign_in_direct",
                (false, true) => "security.finding.sign_in_beside",
                (false, false) => "security.finding.sign_in_none",
            };
            let fix = if *by_route || (!asked && !direct) {
                "security.fix.sign_in_route"
            } else {
                "security.fix.sign_in_beside"
            };
            let filled = |key: &str| {
                tx.t(key)
                    .replace("{name}", name)
                    .replace("{host}", host)
                    .replace("{address}", address)
            };
            vec![
                Cell::Open {
                    text: name.clone(),
                    target: Target::Settings {
                        part: SettingsPart::SignIn,
                        item: None,
                    },
                },
                Cell::text(filled(sentence)),
                Cell::text(filled(fix)),
            ]
        }
        Concern::Authority { constraint } => vec![
            certificates(),
            Cell::text(constraint_text(tx, constraint)),
            Cell::text(tx.t("security.fix.constraint")),
        ],
        Concern::Served { address, state } => vec![
            Cell::code(address.clone()),
            Cell::text(tx.t(&format!("security.served.{}", state.slug()))),
            Cell::text(tx.t(&format!("security.served_fix.{}", state.slug()))),
        ],
        Concern::Issued { name, state } => vec![
            certificates(),
            Cell::text(
                tx.t(&format!("security.issued.{}", issued_slug(*state)))
                    .replace("{name}", name),
            ),
            Cell::text(tx.t("security.fix.issued")),
        ],
        Concern::Open { host, service, .. } => vec![
            Cell::text(host.clone()),
            Cell::text(
                tx.t("security.finding.open_address")
                    .replace("{host}", host)
                    .replace("{service}", service),
            ),
            Cell::text(tx.t("security.fix.open_address")),
        ],
        _ => vec![Cell::Empty, Cell::Empty, Cell::Empty],
    }
}

/// The sentence about an address of a cluster's own that lets in without this
/// server's sign-in: `alone` when nothing on the network reaches it.
pub(super) fn in_cluster(tx: &Texts<'_>, address: &str, alone: bool) -> String {
    let key = if alone {
        "security.finding.sign_in_inside"
    } else {
        "security.finding.sign_in_cluster"
    };
    tx.t(key).replace("{address}", address)
}

fn issued_slug(state: IssuedState) -> &'static str {
    match state {
        IssuedState::Fine => "fine",
        IssuedState::EndsSoon => "ends_soon",
        IssuedState::Expired => "expired",
        IssuedState::RenewalLate => "renewal_late",
        IssuedState::NotReady => "not_ready",
        IssuedState::NotKnown => "not_known",
    }
}

fn status_cell(tx: &Texts<'_>, status: Status) -> Cell {
    let (health, key) = match status {
        Status::AsDeclared => (Health::Up, "security.status.as_declared"),
        Status::Look => (Health::Down, "security.status.look"),
        Status::NotKnown => (Health::Unknown, "security.status.not_known"),
    };
    Cell::Status {
        health,
        label: tx.t(key),
    }
}

/// One service: what is declared and observed, each finding with its
/// correction, the routes that lead to it, and, for an operator, the forms
/// that change its reach.
#[must_use]
pub fn service(tx: &Texts<'_>, view: &View, id: &str, may_act: bool) -> Option<Screen> {
    service_by(tx, view, id, may_act, may_act)
}

/// [`service`], for a reader who may declare its reach (`may_declare`), and
/// who acts also on something that can apply one (`may_apply`, ADR 49).
pub(crate) fn service_by(
    tx: &Texts<'_>,
    view: &View,
    id: &str,
    may_declare: bool,
    may_apply: bool,
) -> Option<Screen> {
    let s = view.reach.service(id)?;
    let mut rows = vec![
        vec![
            Cell::text(tx.t("security.declared")),
            Cell::text(reach_name(tx, s.declared)),
        ],
        vec![
            Cell::text(tx.t("security.observed")),
            s.observed
                .map_or(Cell::text(tx.t("security.observed_none")), |r| {
                    Cell::text(reach_name(tx, r))
                }),
        ],
        vec![
            Cell::text(tx.t("security.state")),
            status_cell(tx, s.status()),
        ],
    ];
    if let Some(url) = &s.service.url {
        rows.insert(
            0,
            vec![
                Cell::text(tx.t("security.address")),
                Cell::code(url.clone()),
            ],
        );
    }
    if let Some(declaration) = &s.declaration {
        rows.push(vec![
            Cell::text(tx.t("security.declared_by")),
            Cell::text(format!(
                "{} · {}",
                declaration.by,
                format::timestamp(&time::rfc3339(declaration.at))
            )),
        ]);
        if !declaration.reason.is_empty() {
            rows.push(vec![
                Cell::text(tx.t("security.reason")),
                Cell::text(declaration.reason.clone()),
            ]);
        }
        if let Some(until) = declaration.until {
            rows.push(vec![
                Cell::text(tx.t("security.until")),
                Cell::text(format::timestamp(&time::rfc3339(until))),
            ]);
        }
    }
    let mut blocks = vec![Block::Table {
        title: s.service.name.clone(),
        note: None,
        columns: vec![Column::text(String::new()), Column::text(String::new())],
        rows,
    }];
    if s.findings.is_empty() && s.unknown.is_empty() {
        blocks.push(tx.note(
            tx.t("security.findings"),
            Tone::Good,
            "security.service_clear",
        ));
    }
    if !s.findings.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("security.findings"),
            note: None,
            columns: vec![
                Column::text(tx.t("security.why")),
                Column::text(tx.t("security.correction")),
            ],
            rows: s
                .findings
                .iter()
                .map(|f| vec![Cell::text(finding_text(tx, f)), Cell::text(fix_text(tx, f))])
                .collect(),
        });
    }
    if !s.unknown.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("security.not_known"),
            note: Some(tx.t("security.not_known_note")),
            columns: vec![Column::text(tx.t("security.why"))],
            rows: s
                .unknown
                .iter()
                .map(|u| vec![Cell::text(unknown_text(tx, u))])
                .collect(),
        });
    }
    if !s.routes.is_empty() {
        let known = |value: Option<bool>| match value {
            Some(true) => Cell::text(tx.t("common.yes")),
            Some(false) => Cell::text(tx.t("common.no")),
            None => Cell::text(tx.t("security.unknown_value")),
        };
        blocks.push(Block::Table {
            title: tx.t("security.routes"),
            note: Some(tx.t("security.routes_note")),
            columns: vec![
                Column::text(tx.t("security.route")),
                Column::text(tx.t("security.hosts")),
                Column::text(tx.t("security.sign_in")),
                Column::text(tx.t("security.allow_list")),
                Column::text(tx.t("security.client_address")),
            ],
            rows: s
                .routes
                .iter()
                .map(|r| {
                    vec![
                        Cell::code(r.name.clone()),
                        Cell::Tags {
                            tags: r.hosts.clone(),
                        },
                        known(r.sign_in),
                        if r.allow_list.is_empty() {
                            Cell::Empty
                        } else {
                            Cell::Tags {
                                tags: r.allow_list.iter().map(ToString::to_string).collect(),
                            }
                        },
                        known(r.client_address),
                    ]
                })
                .collect(),
        });
    }
    if may_declare {
        blocks.push(Block::Form {
            title: tx.t("security.declare"),
            note: Some(tx.t("security.declare_note")),
            command: Command::call(EXPOSURE_DECLARE, json!({ "service": id, "confirm": true }))
                .confirmed(
                    tx.t("security.declare_confirm")
                        .replace("{service}", &s.service.name),
                )
                .then(Target::SecurityService {
                    service: id.to_string(),
                }),
            fields: vec![
                Field {
                    value: s.declared.slug().to_string(),
                    required: true,
                    ..Field::new(
                        "reach",
                        tx.t("security.reach"),
                        FieldKind::Choice {
                            options: Reach::ALL
                                .iter()
                                .map(|r| Choice::new(r.slug(), reach_name(tx, *r)))
                                .collect(),
                        },
                    )
                },
                Field {
                    hint: Some(tx.t("security.reason_hint")),
                    ..Field::new("reason", tx.t("security.reason"), FieldKind::Text)
                },
                Field {
                    hint: Some(tx.t("security.days_hint")),
                    ..Field::new(
                        "days",
                        tx.t("security.days"),
                        FieldKind::Number {
                            min: Some(1),
                            max: Some(365),
                        },
                    )
                },
            ],
            submit: tx.t("security.declare_submit"),
            error: None,
        });
        if view.apply && may_apply {
            // Tried, as Settings asks for it: nothing is written.
            blocks.push(Block::Form {
                title: tx.t("security.apply"),
                note: Some(tx.t("security.apply_note")),
                command: Command::call(EXPOSURE_APPLY, json!({ "service": id })),
                fields: vec![Field {
                    value: "true".into(),
                    ..Field::new("dry_run", "", FieldKind::Hidden)
                }],
                submit: tx.t("security.apply_show"),
                error: None,
            });
            blocks.push(Block::Table {
                title: String::new(),
                note: None,
                columns: vec![Column::text(String::new())],
                rows: vec![vec![Cell::Command {
                    label: tx.t("security.apply_write"),
                    command: Command::call(
                        EXPOSURE_APPLY,
                        json!({ "service": id, "confirm": true }),
                    )
                    .confirmed(
                        tx.t("security.apply_confirm")
                            .replace("{service}", &s.service.name),
                    )
                    .then(Target::SecurityService {
                        service: id.to_string(),
                    }),
                }]],
            });
        } else if !view.apply {
            blocks.push(Block::Notice {
                title: tx.t("security.apply"),
                tone: Tone::NotConfigured,
                text: tx.t("security.apply_off"),
                detail: None,
                code: Some("[exposure]\napply = true".into()),
            });
        }
    }
    Some(Screen {
        module: Module::Security,
        title: format!("{} · {}", tx.t("nav.security"), s.service.name),
        blocks,
    })
}

/// The most lines of one object's text a plan shows, before or after.
const PLAN_LINES: usize = 500;
/// The most bytes of one of those lines: an object may be one line of JSON.
const PLAN_LINE_BYTES: usize = 16 * 1024;

/// Each change of a plan: the object, what it is now and what it would be,
/// then who loses access. What a proxy or a cluster wrote is text of
/// another program: cleaned, and never more than text.
#[must_use]
pub fn plan_blocks(tx: &Texts<'_>, answer: &ApplyAnswer) -> Vec<Block> {
    let line = |stream, text: String| LogLine { stream, text };
    let side = |heading: &str, sign: char, text: Option<&str>, without: &str| {
        let mut lines = vec![line(Stream::System, tx.t(heading))];
        let Some(text) = text else {
            lines.push(line(Stream::System, tx.t(without)));
            return lines;
        };
        lines.extend(text.lines().take(PLAN_LINES).map(|one| {
            line(
                Stream::Output,
                format!("{sign} {}", clean_to(one, PLAN_LINE_BYTES)),
            )
        }));
        if text.lines().count() > PLAN_LINES {
            lines.push(line(Stream::System, "…".into()));
        }
        lines
    };
    let mut blocks: Vec<Block> = answer
        .plan
        .changes
        .iter()
        .map(|change| {
            let (before, after) = (change.before.as_deref(), change.after.as_deref());
            let mut lines = side("security.plan_now", '-', before, "security.plan_absent");
            lines.extend(side(
                "security.plan_then",
                '+',
                after,
                "security.plan_removed",
            ));
            Block::Log {
                title: clean(&change.object),
                note: None,
                lines,
            }
        })
        .collect();
    if !answer.plan.cut_off.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("security.cut_off"),
            note: None,
            columns: vec![Column::text(String::new())],
            rows: answer
                .plan
                .cut_off
                .iter()
                .map(|who| vec![Cell::text(clean(who))])
                .collect(),
        });
    }
    blocks
}

/// A screen that says the service `id` is not known.
#[must_use]
pub fn not_found(tx: &Texts<'_>, id: &str) -> Screen {
    Screen {
        module: Module::Security,
        title: tx.t("nav.security"),
        blocks: vec![Block::Notice {
            title: String::new(),
            tone: Tone::Failed,
            text: tx.t("security.no_such_service"),
            detail: None,
            code: Some(id.to_string()),
        }],
    }
}

fn constraint_text(tx: &Texts<'_>, constraint: &Constraint) -> String {
    let base = tx.t(&format!("security.constraint.{}", constraint.slug()));
    match constraint {
        Constraint::Wider { beyond } => base.replace("{beyond}", &beyond.join(", ")),
        _ => base,
    }
}

fn authority_block(
    tx: &Texts<'_>,
    authority: &Authority,
    constraint: Option<&Constraint>,
) -> Block {
    let mut rows = vec![
        vec![
            Cell::text(tx.t("security.subject")),
            Cell::code(authority.subject.clone()),
        ],
        vec![
            Cell::text(tx.t("security.fingerprint")),
            Cell::code(authority.fingerprint.clone()),
        ],
        vec![
            Cell::text(tx.t("security.ends")),
            authority.not_after.map_or(Cell::Empty, |at| {
                Cell::text(format::timestamp(&time::rfc3339(at)))
            }),
        ],
    ];
    if let Some(constraint) = constraint {
        let health = match constraint {
            Constraint::Limited => Health::Up,
            Constraint::NotKnown => Health::Unknown,
            Constraint::NotCritical => Health::Degraded,
            _ => Health::Down,
        };
        rows.push(vec![
            Cell::text(tx.t("security.constraints")),
            Cell::Status {
                health,
                label: constraint_text(tx, constraint),
            },
        ]);
    }
    Block::Table {
        title: tx.t("security.authority"),
        note: Some(tx.t("security.authority_note")),
        columns: vec![Column::text(String::new()), Column::text(String::new())],
        rows,
    }
}

/// The blocks the Certificates part of the settings adds (ADR 33): the
/// state, the authority, what was issued, what each address serves, and
/// "Trust this house".
#[must_use]
pub fn certificate_blocks(tx: &Texts<'_>, certificates: &Certificates, now: u64) -> Vec<Block> {
    let mut blocks = Vec::new();
    let warnings = certificates
        .served
        .iter()
        .filter(|s| s.state.warns())
        .count() as u64;
    let ending = certificates
        .issued()
        .filter(|(_, i)| !matches!(i.state(now), IssuedState::Fine | IssuedState::NotKnown))
        .count() as u64;
    let unsigned = u64::from(certificates.profile.failure().is_some());
    let risky = certificates
        .constraint
        .as_ref()
        .is_some_and(Constraint::is_risk);
    let (tone, text) = if certificates.sources.is_empty() && certificates.served.is_empty() {
        (Tone::NotConfigured, tx.t("security.certs_none"))
    } else if warnings + ending + unsigned > 0 || risky {
        (
            Tone::Failed,
            tx.count(
                "security.look",
                warnings + ending + unsigned + u64::from(risky),
            ),
        )
    } else {
        (Tone::Good, tx.t("security.certs_fine"))
    };
    blocks.push(Block::Notice {
        title: tx.t("security.certs_state"),
        tone,
        text,
        detail: Some(tx.t("security.which_fits")),
        code: if certificates.sources.is_empty() {
            Some(
                "[[services]]\nid = \"certificates\"\nadapter = \"cert-manager\"   # or: certificate-files, acme\n[services.options]\nauthority_file = \"/etc/paapeos/ca.pem\""
                    .into(),
            )
        } else {
            None
        },
    });
    for source in &certificates.sources {
        if let Some(error) = source.view.failure() {
            blocks.push(tx.failed(source.name.clone(), error));
        }
    }
    let issuers: Vec<_> = certificates.issuers().collect();
    if !issuers.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("security.issuers"),
            note: None,
            columns: vec![
                Column::text(tx.t("security.issuer")),
                Column::text(tx.t("security.kind")),
                Column::text(tx.t("security.state")),
            ],
            rows: issuers
                .iter()
                .map(|(_, issuer)| {
                    let kind = match (issuer.kind, &issuer.acme) {
                        (IssuerKind::Acme, Some(acme)) => tx.t("security.kind_acme").replace(
                            "{challenge}",
                            &tx.t(&format!(
                                "security.challenge.{}",
                                challenge_slug(acme.challenge)
                            )),
                        ),
                        (IssuerKind::Internal, _) => tx.t("security.kind_internal"),
                        _ => tx.t("security.unknown_value"),
                    };
                    let state = match (issuer.ready, &issuer.authority_error, &issuer.acme) {
                        (_, Some(error), _) => Cell::Warning {
                            text: error.clone(),
                        },
                        (_, _, Some(acme)) if acme.staging => Cell::Warning {
                            text: tx.t("security.staging"),
                        },
                        (Some(true), _, _) => Cell::Status {
                            health: Health::Up,
                            label: tx.t("security.ready"),
                        },
                        (Some(false), _, _) => Cell::Status {
                            health: Health::Down,
                            label: tx.t("security.not_ready"),
                        },
                        (None, _, _) => Cell::Empty,
                    };
                    vec![Cell::text(issuer.name.clone()), Cell::text(kind), state]
                })
                .collect(),
        });
    }
    if let Some(authority) = &certificates.authority {
        blocks.push(authority_block(
            tx,
            authority,
            certificates.constraint.as_ref(),
        ));
        if certificates
            .constraint
            .as_ref()
            .is_some_and(Constraint::is_risk)
        {
            blocks.push(Block::Notice {
                title: tx.t("security.reissue"),
                tone: Tone::Failed,
                text: tx.t("security.reissue_text"),
                detail: Some(tx.t("security.reissue_detail")),
                code: None,
            });
        }
    }
    let issued: Vec<_> = certificates.issued().collect();
    if !issued.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("security.issued_title"),
            note: None,
            columns: vec![
                Column::text(tx.t("security.certificate")),
                Column::text(tx.t("security.hosts")),
                Column::text(tx.t("security.ends")),
                Column::text(tx.t("security.state")),
            ],
            rows: issued
                .iter()
                .map(|(_, i)| {
                    let state = i.state(now);
                    let health = match state {
                        IssuedState::Fine => Health::Up,
                        IssuedState::NotKnown => Health::Unknown,
                        IssuedState::EndsSoon | IssuedState::RenewalLate => Health::Degraded,
                        IssuedState::Expired | IssuedState::NotReady => Health::Down,
                    };
                    vec![
                        Cell::text(match &i.scope {
                            Some(scope) => format!("{scope}/{}", i.name),
                            None => i.name.clone(),
                        }),
                        Cell::Tags {
                            tags: i.hosts.clone(),
                        },
                        i.not_after.map_or(Cell::Empty, |at| {
                            Cell::text(format::timestamp(&time::rfc3339(at)))
                        }),
                        Cell::Status {
                            health,
                            label: tx
                                .t(&format!("security.issued.{}", issued_slug(state)))
                                .replace("{name}", ""),
                        },
                    ]
                })
                .collect(),
        });
    }
    if !certificates.renewals.is_empty() {
        blocks.push(renewals_block(tx, &certificates.renewals));
    }
    if !certificates.served.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("security.served_title"),
            note: Some(tx.t("security.served_note")),
            columns: vec![
                Column::text(tx.t("security.address")),
                Column::text(tx.t("security.state")),
                Column::text(tx.t("security.correction")),
            ],
            rows: certificates
                .served
                .iter()
                .map(|s| {
                    let health = match s.state {
                        ServedState::Valid => Health::Up,
                        ServedState::Unreachable | ServedState::NotKnown => Health::Unknown,
                        _ => Health::Down,
                    };
                    vec![
                        Cell::code(s.address.clone()),
                        Cell::Status {
                            health,
                            label: tx.t(&format!("security.served.{}", s.state.slug())),
                        },
                        if s.state.warns() {
                            Cell::text(tx.t(&format!("security.served_fix.{}", s.state.slug())))
                        } else {
                            Cell::Empty
                        },
                    ]
                })
                .collect(),
        });
    }
    blocks.extend(profile_block(tx, certificates));
    blocks.push(Block::Table {
        title: tx.t("trust.title"),
        note: Some(tx.t("trust.lead")),
        columns: vec![Column::text(String::new())],
        rows: vec![vec![Cell::Open {
            text: tx.t("trust.open"),
            target: Target::Trust,
        }]],
    });
    blocks
}

/// Who signs the profile for iPhone, iPad and Mac (ADR 55), or why it is
/// served unsigned; nothing when no certificate is configured for it.
fn profile_block(tx: &Texts<'_>, certificates: &Certificates) -> Option<Block> {
    if let Some(error) = certificates.profile.failure() {
        return Some(Block::Notice {
            title: tx.t("security.profile"),
            tone: Tone::Failed,
            text: tx.t("security.profile_failed"),
            detail: Some(error.message.clone()),
            code: None,
        });
    }
    let by = certificates.profile.ready()?;
    let row = |key: &str, value: Cell| vec![Cell::text(tx.t(key)), value];
    Some(Block::Table {
        title: tx.t("security.profile"),
        note: Some(tx.t("security.profile_note")),
        columns: vec![Column::text(String::new()), Column::text(String::new())],
        rows: vec![
            row("security.profile_by", Cell::code(by.subject.clone())),
            row("security.issuer", Cell::code(by.issuer.clone())),
            row(
                "security.ends",
                by.not_after.map_or(Cell::Empty, |at| {
                    Cell::text(format::timestamp(&time::rfc3339(at)))
                }),
            ),
        ],
    })
}

/// The certificates paapeOS renews itself (ADR 55): how that goes, and one
/// to renew now, for an operator.
fn renewals_block(tx: &Texts<'_>, renewals: &[RenewalStatus]) -> Block {
    let operator = tx.caller.is_some_and(|caller| caller.role.may_act());
    let mut columns = vec![
        Column::text(tx.t("security.certificate")),
        Column::text(tx.t("security.state")),
        Column::text(tx.t("security.renewal_detail")),
        Column::text(tx.t("security.renewal_next")),
    ];
    if operator {
        columns.push(Column::text(String::new()));
    }
    let row = |renewal: &RenewalStatus| {
        let (health, state) = if renewal.running {
            (Health::Unknown, "security.renewal_running")
        } else if renewal.failures > 0 {
            (Health::Degraded, "security.renewal_failed")
        } else {
            (Health::Up, "security.renewal_fine")
        };
        // Without a failure the next one is when the certificate is due,
        // which the table above says.
        let next = renewal.next_try.filter(|_| renewal.failures > 0);
        let mut row = vec![
            Cell::text(renewal.name.clone()),
            Cell::Status {
                health,
                label: tx.t(state),
            },
            Cell::optional(renewal.error.as_deref()),
            next.map_or(Cell::Empty, |at| {
                Cell::text(format::timestamp(&time::rfc3339(at)))
            }),
        ];
        if operator {
            row.push(Cell::Command {
                label: tx.t("security.renew"),
                command: Command::call(CERTIFICATES_RENEW, json!({ "service": renewal.id }))
                    .confirmed(
                        tx.t("security.renew_confirm")
                            .replace("{name}", &renewal.name),
                    ),
            });
        }
        row
    };
    Block::Table {
        title: tx.t("security.renewals"),
        note: Some(tx.t("security.renewals_note")),
        columns,
        rows: renewals.iter().map(row).collect(),
    }
}

fn challenge_slug(challenge: paapeos_core::exposure::certs::Challenge) -> &'static str {
    use paapeos_core::exposure::certs::Challenge;
    match challenge {
        Challenge::Dns => "dns",
        Challenge::Http => "http",
        _ => "unknown",
    }
}

/// One thing to do on a device for it to trust the house's authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Download the file at `url`.
    Download {
        /// What to press.
        label: String,
        /// A path of this server.
        url: &'static str,
    },
    /// Do what it says.
    Do(String),
    /// Run this command.
    Run(String),
}

/// What to do on one system.
#[derive(Debug, Clone)]
pub struct Guide {
    /// The system.
    pub system: System,
    /// Its name, for people.
    pub name: String,
    /// The steps, in order.
    pub steps: Vec<Step>,
}

/// The page a device trusts the house from, for a front end to draw.
#[derive(Debug, Clone)]
pub struct TrustGuide {
    /// The SHA-256 fingerprint to compare, or why there is nothing to
    /// install.
    pub fingerprint: Result<String, String>,
    /// Whether the profile of iPhone, iPad and Mac is signed, and by whom.
    pub profile: String,
    /// The reader's system first, when it is known.
    pub guides: Vec<Guide>,
}

/// The steps of `system`; `house` is the address the command line is given.
fn guide(tx: &Texts<'_>, system: System, house: Option<&str>) -> Guide {
    let slug = system.slug();
    let download = match system {
        System::Apple => Step::Download {
            label: tx.t("trust.download_profile"),
            url: PROFILE_PATH,
        },
        _ => Step::Download {
            label: tx.t("trust.download_certificate"),
            url: CERTIFICATE_PATH,
        },
    };
    let at = house.map_or_else(String::new, |house| format!(" --url {house}"));
    let mut steps = Vec::new();
    for n in 1..=4 {
        let key = format!("trust.{slug}.{n}");
        if !tx.i18n.has(tx.lang, &key) {
            break;
        }
        let text = tx.t(&key).replace("{at}", &at);
        steps.push(if text.starts_with("sudo ") {
            Step::Run(text)
        } else {
            Step::Do(text)
        });
    }
    // On Linux the command does it all; the file is for who has not got it.
    if system == System::Linux {
        steps.push(download);
    } else {
        steps.insert(0, download);
    }
    Guide {
        system,
        name: tx.t(&format!("trust.system.{slug}")),
        steps,
    }
}

/// What the page `/trust` holds, for a reader on `system`.
#[must_use]
pub fn trust_guide(
    tx: &Texts<'_>,
    certificates: &Certificates,
    system: Option<System>,
    house: Option<&str>,
) -> TrustGuide {
    TrustGuide {
        fingerprint: match &certificates.authority {
            Some(authority) => Ok(authority.fingerprint.clone()),
            None => Err(tx.t(if from_public(certificates) {
                "trust.public"
            } else {
                "trust.no_authority"
            })),
        },
        profile: profile_signed(tx, certificates),
        guides: in_order(system)
            .map(|system| guide(tx, system, house))
            .collect(),
    }
}

/// Every system, the reader's first.
fn in_order(system: Option<System>) -> impl Iterator<Item = System> {
    system
        .into_iter()
        .chain(System::ALL.into_iter().filter(move |s| Some(*s) != system))
}

/// Whether the certificates come from a public authority.
fn from_public(certificates: &Certificates) -> bool {
    certificates
        .issuers()
        .any(|(_, i)| i.kind == IssuerKind::Acme && i.acme.as_ref().is_some_and(|a| !a.staging))
}

/// Whether the profile is signed. Why it could not be is for who signs in.
fn profile_signed(tx: &Texts<'_>, certificates: &Certificates) -> String {
    match certificates.profile.ready() {
        Some(by) => tx
            .t("trust.profile_signed")
            .replace("{subject}", &by.subject)
            .replace("{issuer}", &by.issuer),
        None => tx.t("trust.profile_unsigned"),
    }
}

fn steps(tx: &Texts<'_>, system: System) -> Block {
    let guide = guide(tx, system, None);
    let rows = guide
        .steps
        .into_iter()
        .enumerate()
        .map(|(at, step)| {
            vec![
                Cell::text((at + 1).to_string()),
                match step {
                    Step::Download { label, url } => Cell::Link {
                        text: label,
                        url: url.to_string(),
                    },
                    Step::Do(text) => Cell::text(text),
                    Step::Run(command) => Cell::code(command),
                },
            ]
        })
        .collect();
    Block::Table {
        title: guide.name,
        note: None,
        columns: vec![Column::text(String::new()), Column::text(String::new())],
        rows,
    }
}

/// Trust this house: its authority, its fingerprint to compare through
/// another channel, and the one right step for `system` first.
#[must_use]
pub fn trust(tx: &Texts<'_>, certificates: &Certificates, system: Option<System>) -> Screen {
    let mut blocks = Vec::new();
    let acme = from_public(certificates);
    match &certificates.authority {
        None => {
            blocks.push(Block::Notice {
                title: tx.t("trust.title"),
                tone: if acme {
                    Tone::Good
                } else {
                    Tone::NotConfigured
                },
                text: tx.t(if acme {
                    "trust.public"
                } else {
                    "trust.no_authority"
                }),
                detail: Some(tx.t("security.which_fits")),
                code: None,
            });
        }
        Some(authority) => {
            blocks.push(Block::Notice {
                title: tx.t("security.fingerprint"),
                tone: Tone::Empty,
                text: tx.t("trust.compare"),
                detail: Some(tx.t("trust.compare_detail")),
                code: Some(authority.fingerprint.clone()),
            });
            for (index, each) in in_order(system).enumerate() {
                if index == 1 && system.is_some() {
                    blocks.push(tx.note(tx.t("trust.others"), Tone::Empty, "trust.others_note"));
                }
                blocks.push(steps(tx, each));
                if each == System::Apple {
                    blocks.push(Block::Notice {
                        title: tx.t("trust.profile"),
                        tone: Tone::Empty,
                        text: profile_signed(tx, certificates),
                        detail: Some(tx.t("trust.profile_compare")),
                        code: None,
                    });
                }
            }
        }
    }
    Screen {
        module: Module::Security,
        title: tx.t("trust.title"),
        blocks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::exposure::reach::{Comparison, ServiceReach, Subject};
    use paapeos_core::exposure::{House, Network};
    use paapeos_core::model::{Principal, Role};
    use paapeos_core::presentation::i18n::{I18n, Lang};

    fn with<R>(lang: Lang, caller: Option<&Principal>, run: impl FnOnce(&Texts) -> R) -> R {
        let i18n = I18n::load().unwrap();
        run(&Texts {
            i18n: &i18n,
            lang,
            site: "lab",
            adapters: &[],
            caller,
            asker: &paapeos_core::people::NOBODY,
        })
    }

    fn service(id: &str, findings: Vec<Finding>, unknown: Vec<Unknown>) -> ServiceReach {
        ServiceReach {
            service: Subject {
                id: id.into(),
                name: id.into(),
                url: Some(format!("https://{id}.home.example.org")),
            },
            declared: Reach::House,
            declaration: None,
            observed: Some(Reach::House),
            routes: vec![],
            probe: None,
            findings,
            unknown,
        }
    }

    fn view(services: Vec<ServiceReach>) -> View {
        let reach = Comparison { services };
        let certificates = Certificates::default();
        View {
            house: House {
                domains: vec!["home.example.org".into()],
                networks: vec![Network::parse("192.0.2.0/24").unwrap()],
            },
            apply: false,
            concerns: paapeos_core::exposure::concerns(&reach, &certificates, 0),
            reach,
            certificates,
            inside: Vec::new(),
            open: Vec::new(),
        }
    }

    fn headline(screen: &Screen) -> (String, Health) {
        let hero = screen.blocks.iter().find_map(|block| match block {
            Block::Hero {
                headline, health, ..
            } => Some((headline.clone(), *health)),
            _ => None,
        });
        hero.unwrap()
    }

    /// The first number of the answer, with its unit.
    fn number(screen: &Screen) -> String {
        let hero = screen.blocks.iter().find_map(|block| match block {
            Block::Hero { facts, .. } => facts.first(),
            _ => None,
        });
        hero.map_or_else(String::new, |fact| format!("{} {}", fact.value, fact.label))
    }

    /// The rows under `title`.
    fn under<'a>(screen: &'a Screen, title: &str) -> &'a [paapeos_core::presentation::ui::Card] {
        let cards = screen.blocks.iter().find_map(|block| match block {
            Block::Cards {
                title: own, cards, ..
            } if own == title => Some(cards.as_slice()),
            _ => None,
        });
        cards.unwrap_or_else(|| panic!("nothing under {title}: {screen:?}"))
    }

    /// The things of the figure.
    fn dots(screen: &Screen) -> &[paapeos_core::presentation::figure::Reached] {
        use paapeos_core::presentation::figure::Figure;
        match &screen.blocks[0] {
            Block::Figure {
                figure: Figure::Reach { things, .. },
                ..
            } => things,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn one_sentence_says_how_the_house_stands() {
        with(Lang::En, None, |tx| {
            let clear = overview(tx, &view(vec![service("wiki", vec![], vec![])]));
            assert_eq!(
                headline(&clear),
                ("Every service is reached as declared".into(), Health::Up)
            );
            let two = overview(
                tx,
                &view(vec![service(
                    "router",
                    vec![
                        Finding::AdminWithoutSignIn {
                            url: "http://192.0.2.1/".into(),
                        },
                        Finding::CredentialsOverHttp {
                            url: "http://192.0.2.1/".into(),
                        },
                    ],
                    vec![],
                )]),
            );
            assert_eq!(number(&two), "2 to look at");
            let (text, health) = headline(&two);
            assert!(text.starts_with("router: "), "{text}");
            assert_eq!(health, Health::Degraded);
            // The correction is with the finding, and a press away.
            let rows = under(&two, "2 to look at");
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0].lines, ["Turn on its sign-in now."]);
            assert!(two.blocks.iter().any(|block| matches!(
                block,
                Block::Form { command: Command::Open { target }, .. }
                    if matches!(&**target, Target::SecurityService { service } if service == "router")
            )));
            // Nothing of it goes beyond its network: a dot there that asks for
            // attention, without a beam.
            assert!(!dots(&two)[0].declared && dots(&two)[0].within.is_none());
            let unknown = overview(
                tx,
                &view(vec![service("nas", vec![], vec![Unknown::NoRouteSource])]),
            );
            let (text, health) = headline(&unknown);
            assert_ne!(health, Health::Up, "not known is never drawn as safe");
            assert!(text.contains("not known"), "{text}");
            assert!(!dots(&unknown)[0].measured);
            assert_eq!(number(&unknown), "1 not measured");
        });
    }

    #[test]
    fn the_headline_names_the_thing_and_the_problem_and_the_address_stays_in_the_row() {
        let sign_in = |name: &str| Concern::SignIn {
            name: name.into(),
            host: format!("{name}.home.example.org"),
            asked: false,
            by_route: false,
            direct: false,
            finding: Finding::SignInBeside {
                address: "http://192.0.2.20:6767".into(),
            },
        };
        for (lang, one, many) in [
            (
                Lang::En,
                "Subtitles: answers without a sign-in",
                "3 programs answer without a sign-in",
            ),
            (
                Lang::Es,
                "Subtitles: responde sin inicio de sesión",
                "3 programas responden sin inicio de sesión",
            ),
            (
                Lang::Pt,
                "Subtitles: responde sem login",
                "3 programas respondem sem login",
            ),
        ] {
            with(lang, None, |tx| {
                let mut seen = view(vec![service("wiki", vec![], vec![])]);
                seen.concerns = vec![sign_in("Subtitles")];
                assert_eq!(headline(&overview(tx, &seen)).0, one);
                // Two findings of one program are one program.
                seen.concerns
                    .extend(["Books", "Films", "Films"].map(sign_in));
                let screen = overview(tx, &seen);
                assert_eq!(headline(&screen).0, many);
                let rows = under(&screen, &tx.count("security.count_look", 4));
                let said = rows[0].subtitle.as_deref().unwrap_or_default();
                assert!(said.contains("http://192.0.2.20:6767"), "{said}");
            });
        }
        with(Lang::En, None, |tx| {
            let mut seen = view(vec![]);
            seen.concerns = vec![Concern::Authority {
                constraint: Constraint::Wider {
                    beyond: vec!["::/0".into()],
                },
            }];
            let screen = overview(tx, &seen);
            let said = "The server's authority is valid beyond the local names";
            assert_eq!(headline(&screen).0, said);
            let row = &under(&screen, "1 to look at")[0];
            assert!(row.subtitle.as_deref().unwrap().contains("::/0"));
            // No headline holds an address of what has a name.
            let url = || "http://192.0.2.1/".to_string();
            for finding in [
                Finding::OpenWithoutSignIn {
                    name: "0.0.0.0:80".into(),
                },
                Finding::AdminWithoutSignIn { url: url() },
                Finding::CredentialsOverHttp { url: url() },
                Finding::NoSignInInFront {
                    reach: Reach::Internet,
                },
            ] {
                let screen = overview(tx, &view(vec![service("router", vec![finding], vec![])]));
                let said = headline(&screen).0;
                assert!(said.starts_with("router: ") && said.len() < 60, "{said}");
                assert!(!said.contains("192.0.2.1") && !said.contains("0.0.0.0"));
            }
        });
    }

    #[test]
    fn nothing_is_said_from_an_old_reading_without_its_age() {
        with(Lang::En, None, |tx| {
            let clear = view(vec![service("wiki", vec![], vec![])]);
            let unknown = view(vec![service("nas", vec![], vec![Unknown::NoRouteSource])]);
            let open = Finding::AdminWithoutSignIn {
                url: "http://192.0.2.1/".into(),
            };
            let look = view(vec![service("router", vec![open], vec![])]);
            for seen in [clear, unknown, look, view(vec![])] {
                let screen = overview_read(tx, &seen, Some(720));
                let under = screen.blocks.iter().find_map(|block| match block {
                    Block::Hero { eyebrow, .. } => Some(eyebrow.as_str()),
                    _ => None,
                });
                let age = "Read 12 min ago, and being read again.";
                assert!(under.unwrap().starts_with(age), "{under:?}");
                let shown = serde_json::to_string(&overview(tx, &seen)).unwrap();
                assert!(!shown.contains("being read again"), "{shown}");
            }
        });
    }

    #[test]
    fn a_public_address_without_a_service_is_counted_and_names_who_serves_it() {
        use paapeos_core::exposure::reach::OpenRoute;
        use paapeos_core::presentation::figure::Extent;
        with(Lang::En, None, |tx| {
            let mut seen = view(vec![]);
            let route = OpenRoute {
                host: "site.example.org".into(),
                service: "site".into(),
                route: "edge/site".into(),
                via: "proxy".into(),
                declared: false,
            };
            seen.concerns.push(Concern::Open {
                host: route.host.clone(),
                service: route.service.clone(),
                via: route.via.clone(),
            });
            seen.open.push(route);
            let screen = overview(tx, &seen);
            assert_eq!(number(&screen), "1 to look at");
            let rows = under(&screen, "1 to look at");
            assert_eq!(rows[0].title, "site.example.org");
            let said = rows[0].subtitle.as_deref().unwrap_or_default();
            assert!(said.contains("site"), "{said}");
            let dots = dots(&screen);
            assert_eq!(dots[0].name, "site.example.org");
            assert_eq!(dots[0].reach, Extent::Outside);
            assert!(!dots[0].declared);
        });
    }

    #[test]
    fn what_answers_from_further_than_declared_is_said_with_both_reaches() {
        with(Lang::En, None, |tx| {
            let mut panel = service(
                "panel",
                vec![Finding::PublishedBeyond {
                    via: "proxy".into(),
                    name: "panel".into(),
                    reach: Reach::Internet,
                }],
                vec![],
            );
            panel.observed = Some(Reach::Internet);
            let mut files = service("files", vec![], vec![]);
            (files.declared, files.observed) = (Reach::Vpn, Some(Reach::Vpn));
            let mut index = service("index", vec![], vec![]);
            index.service.url = Some("http://index.search.svc.cluster.local:9200".into());
            index.observed = None;
            let screen = overview(tx, &view(vec![panel, files, index]));
            assert_eq!(number(&screen), "1 to look at");
            assert_eq!(headline(&screen).0, "panel answers to the internet");
            use paapeos_core::presentation::figure::Extent;
            let dots = dots(&screen);
            assert_eq!(dots[0].reach, Extent::Outside);
            assert_eq!(dots[0].within, Some(Extent::Network));
            assert_eq!((dots[1].reach, dots[1].within), (Extent::Vpn, None));
            // An address only the cluster has is no opening on the network.
            assert_eq!(dots[2].reach, Extent::Server);
            let row = &under(&screen, "1 to look at")[0];
            assert_eq!(
                row.subtitle.as_deref(),
                Some("answers to the internet · declared: network")
            );
            let rows = under(&screen, "2 as declared");
            assert_eq!(rows[1].value.as_deref(), Some("cluster only"));
        });
    }

    #[test]
    fn what_to_look_at_names_what_the_authority_permits_beyond_the_house() {
        with(Lang::En, None, |tx| {
            let row = concern_row(
                tx,
                &view(vec![]),
                &Concern::Authority {
                    constraint: Constraint::Wider {
                        beyond: vec!["::/0".into()],
                    },
                },
            );
            assert_eq!(row[1], Cell::text("Wider than the local names: ::/0"));
        });
    }

    #[test]
    fn a_concern_about_a_certificate_is_one_sentence() {
        let address = "192.0.2.7:443";
        for (lang, authority, served) in [
            (
                Lang::En,
                "The server's authority is valid for any site",
                "192.0.2.7:443 answers with a self-signed certificate",
            ),
            (
                Lang::Es,
                "La autoridad del servidor vale para cualquier sitio",
                "192.0.2.7:443 responde con un certificado autofirmado",
            ),
            (
                Lang::Pt,
                "A autoridade do servidor vale para qualquer site",
                "192.0.2.7:443 responde com um certificado autoassinado",
            ),
        ] {
            with(lang, None, |tx| {
                let mut seen = view(vec![service("wiki", vec![], vec![])]);
                seen.concerns = vec![Concern::Authority {
                    constraint: Constraint::Missing,
                }];
                let screen = overview(tx, &seen);
                assert_eq!(headline(&screen), (authority.to_string(), Health::Degraded));
                // Its row says the same, and never the words of a column.
                let shown = serde_json::to_string(&screen).unwrap();
                let column = tx.t("security.constraint.missing");
                assert!(!shown.contains(&column), "{shown}");
                assert_eq!(
                    under(&screen, &tx.count("security.count_look", 1))[0]
                        .subtitle
                        .as_deref(),
                    Some(authority)
                );
                seen.concerns = vec![Concern::Served {
                    address: address.into(),
                    state: ServedState::SelfSigned,
                }];
                assert_eq!(headline(&overview(tx, &seen)).0, served);
            });
        }
    }

    #[test]
    fn an_address_of_a_cluster_alone_has_its_own_rows_and_one_not_judged_is_not_measured() {
        use paapeos_core::exposure::InsideOnly;
        with(Lang::En, None, |tx| {
            let one = |alone| InsideOnly {
                name: "Player".into(),
                address: "http://player.media.svc:3000".into(),
                alone,
            };
            let mut seen = view(vec![service("wiki", vec![], vec![])]);
            seen.inside = vec![one(true)];
            let screen = overview(tx, &seen);
            assert_eq!(headline(&screen).1, Health::Up);
            let [row] = under(&screen, "Only inside the cluster") else {
                panic!("{screen:?}");
            };
            assert_eq!(row.title, "Player");
            assert!(row.status.is_none());
            assert_eq!(
                row.lines[0],
                "Nothing on the network reaches these addresses."
            );
            // Nobody knows whether the network reaches it: it is counted with
            // what was not measured, and the answer is not that all is well.
            seen.inside = vec![one(false)];
            let screen = overview(tx, &seen);
            assert_eq!(number(&screen), "1 not measured");
            assert_eq!(headline(&screen).1, Health::Unknown);
            let [row] = under(&screen, "1 not measured") else {
                panic!("{screen:?}");
            };
            assert_eq!(row.title, "Player");
            // With no service at all it is still said.
            seen.reach.services.clear();
            let screen = overview(tx, &seen);
            assert_eq!(number(&screen), "1 not measured");
        });
    }

    #[test]
    fn only_an_operator_gets_the_forms() {
        let operator = Principal {
            name: "ana".into(),
            role: Role::Operator,
        };
        let v = view(vec![service("wiki", vec![], vec![])]);
        let forms = |screen: &Screen| {
            screen
                .blocks
                .iter()
                .filter(|b| matches!(b, Block::Form { .. }))
                .count()
        };
        with(Lang::En, Some(&operator), |tx| {
            assert_eq!(forms(&super::service(tx, &v, "wiki", true).unwrap()), 1);
            assert_eq!(forms(&super::service(tx, &v, "wiki", false).unwrap()), 0);
            assert!(super::service(tx, &v, "nope", true).is_none());
        });
    }

    #[test]
    fn trust_puts_the_readers_system_first_and_shows_the_fingerprint() {
        let der = b"not really a certificate".to_vec();
        let certificates = Certificates {
            authority: Some(Authority {
                subject: "CN=House".into(),
                fingerprint: paapeos_core::exposure::certs::fingerprint(&der),
                not_after: None,
                constraints: None,
                pem: paapeos_core::exposure::certs::pem(&der),
            }),
            ..Certificates::default()
        };
        with(Lang::Pt, None, |tx| {
            let screen = trust(tx, &certificates, Some(System::Android));
            let Block::Notice { code, .. } = &screen.blocks[0] else {
                panic!("the fingerprint first");
            };
            assert_eq!(
                code.as_deref(),
                Some(
                    certificates
                        .authority
                        .as_ref()
                        .unwrap()
                        .fingerprint
                        .as_str()
                )
            );
            let Block::Table { title, rows, .. } = &screen.blocks[1] else {
                panic!("the reader's steps");
            };
            assert_eq!(*title, tx.t("trust.system.android"));
            assert!(matches!(&rows[0][1], Cell::Link { url, .. } if url == CERTIFICATE_PATH));
        });
        with(Lang::En, None, |tx| {
            let none = trust(tx, &Certificates::default(), None);
            assert_eq!(none.blocks.len(), 1);
        });
    }

    /// Every key this file uses, those built from a prefix included.
    fn keys_in_use() -> Vec<String> {
        let source = include_str!("security.rs");
        let code = &source[..source.find("#[cfg(test)]").unwrap_or(source.len())];
        let mut keys: Vec<String> = code
            .split('"')
            .chain(include_str!("security/place.rs").split('"'))
            .filter(|l| {
                (l.starts_with("security.") || l.starts_with("trust."))
                    && l.chars()
                        .all(|c| c.is_ascii_lowercase() || c == '_' || c == '.')
                    && !l.ends_with('.')
                    && !l.ends_with(".rs")
            })
            .map(str::to_string)
            .collect();
        let each = |prefix: &str, values: &[&str]| -> Vec<String> {
            values.iter().map(|v| format!("{prefix}.{v}")).collect()
        };
        keys.extend(each("security.reach", &["house", "vpn", "internet"]));
        keys.extend(each(
            "security.via",
            &["proxy", "tunnel", "listener", "firewall"],
        ));
        let findings = [
            "published_beyond",
            "open_without_sign_in",
            "admin_without_sign_in",
            "credentials_over_http",
            "no_sign_in_in_front",
            "ended",
        ];
        keys.extend(each("security.finding", &findings));
        keys.extend(each("security.fix", &findings));
        keys.extend(each(
            "security.unknown",
            &[
                "no_route_source",
                "routes_unreadable",
                "route_reach",
                "no_address",
                "not_probed",
                "declarations_unreadable",
            ],
        ));
        let served = [
            "valid",
            "wrong_name",
            "expired",
            "self_signed_default",
            "self_signed",
            "unknown_authority",
            "no_tls",
            "unreachable",
            "not_known",
        ];
        keys.extend(each("security.served", &served));
        keys.extend(each("security.served_fix", &served[1..7]));
        keys.extend(each(
            "security.issued",
            &[
                "fine",
                "ends_soon",
                "expired",
                "renewal_late",
                "not_ready",
                "not_known",
            ],
        ));
        keys.extend(each(
            "security.constraint",
            &["limited", "missing", "wider", "not_critical", "not_known"],
        ));
        keys.extend(each("security.challenge", &["dns", "http", "unknown"]));
        keys.extend(each("security.look", &["one", "other"]));
        keys.extend(each("security.headline_unknown", &["one", "other"]));
        for system in System::ALL {
            keys.push(format!("trust.system.{}", system.slug()));
            keys.push(format!("trust.{}.1", system.slug()));
        }
        let reaches = ["house", "vpn", "internet"];
        keys.extend(each("security.to", &reaches));
        keys.extend(each("security.meant", &reaches));
        let counted = [
            "security.look",
            "security.headline_unknown",
            "security.count_look",
            "security.count_unknown",
            "security.count_declared",
        ];
        for key in &counted[2..] {
            keys.extend(each(key, &["one", "other"]));
        }
        keys.retain(|k| !counted.contains(&k.as_str()));
        keys
    }

    #[test]
    fn every_key_is_translated() {
        let i18n = I18n::load().unwrap();
        for key in keys_in_use() {
            for lang in [Lang::En, Lang::Es, Lang::Pt] {
                assert!(i18n.has(lang, &key), "{key} in {lang:?}");
            }
        }
    }
}
