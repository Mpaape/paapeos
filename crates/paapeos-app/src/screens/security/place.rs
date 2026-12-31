//! The Security place (ADR 33, ADR 88): whether anything answers from further
//! than was declared. The figure has each service in the zone it answers in;
//! the rows are what to look at, what could not be measured, and the rest.

use super::super::states::{rows, Answer};
use super::{concern_row, in_cluster, unknown_text, Texts};
use paapeos_core::exposure::certs::{Constraint, ServedState};
use paapeos_core::exposure::reach::{Finding, OpenRoute, Reach, ServiceReach, Status, Unknown};
use paapeos_core::exposure::{Concern, InsideOnly, View};
use paapeos_core::model::{Health, Module};
use paapeos_core::presentation::figure::{Extent, Figure, Reached};
use paapeos_core::presentation::ui::{self, Block, Card, Cell, Screen, Target, Tone};
use paapeos_core::settings::SettingsPart;

fn extent(reach: Reach) -> Extent {
    match reach {
        Reach::House => Extent::Network,
        Reach::Vpn => Extent::Vpn,
        Reach::Internet => Extent::Outside,
    }
}

/// How far `reach` goes, in one word: the zone of the figure.
fn zone(tx: &Texts<'_>, reach: Reach) -> String {
    tx.t(match reach {
        Reach::House => "figure.zone_network",
        Reach::Vpn => "figure.zone_vpn",
        Reach::Internet => "figure.zone_outside",
    })
}

/// Whether only the machines of a cluster reach the address of `service`:
/// the names a cluster gives to its own services.
fn inside(service: &ServiceReach) -> bool {
    service.observed.is_none()
        && service.service.host().is_some_and(|host| {
            let host = host.trim_end_matches('.');
            host.ends_with(".svc") || host.ends_with(".svc.cluster.local")
        })
}

/// From how far `service` answers, or was declared to when nobody measured.
fn answers(service: &ServiceReach) -> Reach {
    service.observed.unwrap_or(service.declared)
}

fn goes(service: &ServiceReach) -> Target {
    Target::SecurityService {
        service: service.service.id.clone(),
    }
}

fn dot(service: &ServiceReach) -> Reached {
    let reach = answers(service);
    let beyond = !service.findings.is_empty() && reach > service.declared;
    Reached {
        name: service.service.name.clone(),
        reach: if inside(service) {
            Extent::Server
        } else {
            extent(reach)
        },
        within: beyond.then(|| extent(service.declared)),
        declared: service.findings.is_empty(),
        measured: service.status() != Status::NotKnown,
        target: Some(goes(service)),
    }
}

/// A public address that leads to no service of the registry: it answers on
/// the internet, and has a beam when nobody declared it.
fn open_dot(route: &OpenRoute) -> Reached {
    Reached {
        name: route.host.clone(),
        reach: Extent::Outside,
        within: (!route.declared).then_some(Extent::Network),
        declared: route.declared,
        measured: true,
        target: None,
    }
}

/// Why nobody knows it, without the words of the program that failed.
fn in_short(tx: &Texts<'_>, unknown: &Unknown) -> String {
    match unknown {
        Unknown::RoutesUnreadable { .. } => tx.t("security.routes_unread"),
        Unknown::NotProbed { .. } => tx.t("security.page_unread"),
        _ => unknown_text(tx, unknown),
    }
}

/// `answers to the internet`, in a sentence.
fn to(tx: &Texts<'_>, reach: Reach) -> String {
    tx.t(&format!("security.to.{}", reach.slug()))
}

/// A concern about a certificate as one sentence. What the table of the
/// settings says of it names a column ("None: valid for any site"), and is
/// none.
fn said(tx: &Texts<'_>, concern: &Concern) -> Option<String> {
    let key = match concern {
        Concern::Authority { constraint } => match constraint {
            Constraint::Missing => "security.said.authority_missing",
            Constraint::Wider { .. } => "security.said.authority_wider",
            Constraint::NotCritical => "security.said.authority_not_critical",
            _ => return None,
        },
        Concern::Served { state, .. } => match state {
            ServedState::WrongName => "security.said.served_wrong_name",
            ServedState::Expired => "security.said.served_expired",
            ServedState::SelfSignedDefault => "security.said.served_self_signed_default",
            ServedState::SelfSigned => "security.said.served_self_signed",
            ServedState::UnknownAuthority => "security.said.served_unknown_authority",
            ServedState::NoTls => "security.said.served_no_tls",
            ServedState::Unreachable => "security.said.served_unreachable",
            _ => return None,
        },
        _ => return None,
    };
    let sentence = tx.t(key);
    Some(match concern {
        Concern::Served { address, .. } => sentence.replace("{address}", address),
        Concern::Authority {
            constraint: Constraint::Wider { beyond },
        } => sentence.replace("{beyond}", &beyond.join(", ")),
        _ => sentence,
    })
}

/// What a concern says, as a row: the thing, why it is there, and what to do
/// about it one step behind.
fn look(tx: &Texts<'_>, view: &View, concern: &Concern) -> Option<Card> {
    let mut cells = concern_row(tx, view, concern).into_iter();
    let (title, target) = match cells.next()? {
        Cell::Open { text, target } => (text, Some(target)),
        Cell::Text { text } | Cell::Code { text } => (text, None),
        _ => return None,
    };
    let mut texts = cells.filter_map(|cell| match cell {
        Cell::Text { text } => Some(text),
        _ => None,
    });
    let beyond = beyond(view, concern);
    let why = beyond.map(|service| {
        tx.t("security.answers_declared")
            .replace("{to}", &to(tx, answers(service)))
            .replace("{reach}", &zone(tx, service.declared))
    });
    let finding = texts.next()?;
    let mut lines: Vec<String> = texts.collect();
    if why.is_some() {
        lines.insert(0, finding.clone());
    }
    // Of an address its row has the name already: the sentence is for what
    // has none of its own.
    let whole = matches!(concern, Concern::Authority { .. })
        .then(|| said(tx, concern))
        .flatten();
    Some(Card {
        title,
        subtitle: Some(whole.or(why).unwrap_or(finding)),
        status: Some(ui::Status {
            health: Health::Degraded,
            label: tx.t("security.status.look"),
        }),
        lines,
        target,
        ..Card::default()
    })
}

/// The service a concern is about, when it answers from further than was
/// declared.
fn beyond<'a>(view: &'a View, concern: &Concern) -> Option<&'a ServiceReach> {
    let Concern::Reach { service, finding } = concern else {
        return None;
    };
    let service = view.reach.service(service)?;
    let further = matches!(
        finding,
        Finding::PublishedBeyond { .. } | Finding::Ended { .. }
    );
    (further && answers(service) > service.declared).then_some(service)
}

/// What is the matter with a thing, in the few words of a headline: the
/// address and the correction are in its row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Matter {
    /// It answers without a sign-in.
    SignIn,
    /// It asks for a password without https.
    Password,
    /// It is published without a sign-in in front.
    Front,
    /// It is reached from further than declared.
    Beyond,
    /// A public address leads nowhere declared.
    Open,
    /// An address answers with a certificate a browser refuses.
    Served,
    /// A certificate ended, or was not renewed.
    Issued,
}

impl Matter {
    fn of(concern: &Concern) -> Option<Matter> {
        Some(match concern {
            Concern::SignIn { .. } => Matter::SignIn,
            Concern::Served { .. } => Matter::Served,
            Concern::Issued { .. } => Matter::Issued,
            Concern::Reach { finding, .. } => match finding {
                Finding::OpenWithoutSignIn { .. }
                | Finding::AdminWithoutSignIn { .. }
                | Finding::SignInBeside { .. } => Matter::SignIn,
                Finding::CredentialsOverHttp { .. } => Matter::Password,
                Finding::NoSignInInFront { .. } => Matter::Front,
                Finding::PublishedBeyond { .. } | Finding::Ended { .. } => Matter::Beyond,
                _ => return None,
            },
            Concern::Open { .. } => Matter::Open,
            _ => return None,
        })
    }

    /// Of one thing, after its name; `None` for what has a sentence already.
    fn of_one(self) -> Option<&'static str> {
        Some(match self {
            Matter::SignIn => "security.brief.sign_in",
            Matter::Password => "security.brief.password",
            Matter::Front => "security.brief.front",
            Matter::Beyond => "security.brief.beyond",
            Matter::Open => "security.brief.open",
            Matter::Served | Matter::Issued => return None,
        })
    }

    /// Of several, after how many they are.
    fn of_many(self) -> &'static str {
        match self {
            Matter::SignIn => "security.brief.sign_in_many",
            Matter::Password => "security.brief.password_many",
            Matter::Front => "security.brief.front_many",
            Matter::Beyond => "security.brief.beyond_many",
            Matter::Open => "security.brief.open_many",
            Matter::Served => "security.brief.served_many",
            Matter::Issued => "security.brief.issued_many",
        }
    }
}

/// How many things have the matter `of`: one of two findings is one.
fn how_many(view: &View, of: Matter) -> usize {
    let alike = view
        .concerns
        .iter()
        .filter(|one| Matter::of(one) == Some(of));
    let names = alike.filter_map(|concern| match concern {
        Concern::Reach { service, .. } => Some(
            view.reach
                .service(service)
                .map_or(service.as_str(), |one| one.service.name.as_str()),
        ),
        Concern::SignIn { name, .. } | Concern::Issued { name, .. } => Some(name.as_str()),
        Concern::Served { address, .. } => Some(address.as_str()),
        Concern::Open { host, .. } => Some(host.as_str()),
        _ => None,
    });
    names.collect::<std::collections::BTreeSet<_>>().len()
}

/// The sentence and the detail of the first thing to look at, with how many
/// are like it, and where its correction is.
fn first(tx: &Texts<'_>, view: &View) -> Option<(String, String, Option<Target>)> {
    let concern = view.concerns.first()?;
    let card = look(tx, view, concern)?;
    let matter = Matter::of(concern);
    let count = matter.map_or(1, |matter| how_many(view, matter));
    if let Some(matter) = matter.filter(|_| count > 1) {
        let sentence = tx
            .t(matter.of_many())
            .replace("{count}", &count.to_string());
        // The button opens the correction of the first.
        let detail = match matter.of_one() {
            Some(_) => tx.t("security.brief.first").replace("{name}", &card.title),
            None => card.lines.join(" "),
        };
        return Some((sentence, detail, card.target));
    }
    if let Some(service) = beyond(view, concern) {
        let sentence = tx
            .t("security.answers")
            .replace("{name}", &card.title)
            .replace("{to}", &to(tx, answers(service)));
        let detail = tx.t(&format!("security.meant.{}", service.declared.slug()));
        return Some((sentence, detail, card.target));
    }
    let detail = card.lines.join(" ");
    if let Concern::Authority {
        constraint: Constraint::Wider { .. },
    } = concern
    {
        // What it goes beyond is in its row.
        return Some((tx.t("security.brief.authority_wider"), detail, card.target));
    }
    let sentence = said(tx, concern).unwrap_or_else(|| {
        let why = card.subtitle.unwrap_or_default();
        match (matter, matter.and_then(Matter::of_one)) {
            (_, Some(key)) => tx.t(key).replace("{name}", &card.title),
            // It has the certificate's name.
            (Some(_), None) => why,
            (None, None) => format!("{}: {why}", card.title),
        }
    });
    Some((sentence, detail, card.target))
}

/// The addresses of a cluster's own that let in without this server's
/// sign-in, and of which nobody knows whether the network reaches them.
fn not_judged(view: &View) -> impl Iterator<Item = &InsideOnly> {
    view.inside.iter().filter(|one| !one.alone)
}

/// How many things nobody could measure.
fn not_known(view: &View) -> usize {
    view.reach.not_known() + not_judged(view).count()
}

/// An application at an address of a cluster's own, as a row: where its
/// sign-in is set.
fn in_cluster_row(tx: &Texts<'_>, one: &InsideOnly) -> Card {
    let part = SettingsPart::SignIn;
    Card {
        title: one.name.clone(),
        subtitle: Some(in_cluster(tx, &one.address, one.alone)),
        target: Some(Target::Settings { part, item: None }),
        ..Card::default()
    }
}

/// The figure in words: how many are as declared, and how many are not.
fn in_words(tx: &Texts<'_>, view: &View) -> String {
    let of = |status| {
        view.reach
            .services
            .iter()
            .filter(move |one| one.status() == status)
            .count()
    };
    let open = |declared| {
        view.open
            .iter()
            .filter(move |one| one.declared == declared)
            .count()
    };
    let count = |n: usize, key: &str| (n > 0).then(|| tx.count(key, n as u64));
    let all = [
        count(of(Status::Look) + open(false), "security.count_look"),
        count(
            of(Status::NotKnown) + not_judged(view).count(),
            "security.count_unknown",
        ),
        count(
            of(Status::AsDeclared) + open(true),
            "security.count_declared",
        ),
    ];
    all.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

fn answer(tx: &Texts<'_>, view: &View) -> (Answer, Vec<Block>) {
    let count = view.concerns.len();
    let unknown = not_known(view);
    let module = Module::Security;
    if let Some((sentence, detail, target)) = first(tx, view) {
        let answer = Answer {
            number: Some((count.to_string(), tx.t("security.unit_look"))),
            sentence,
            detail,
            health: Health::Degraded,
        };
        let button = target.map(|target| tx.goes(tx.t("security.see_fix"), target));
        return (answer, button.into_iter().flatten().collect());
    }
    let number = Some((unknown.to_string(), tx.t("security.unit_unknown")));
    let unread = |unknown: &Unknown| matches!(unknown, Unknown::RoutesUnreadable { .. });
    let mut services = view.reach.services.iter();
    if view.reach.not_known() > 0 && services.all(|one| one.unknown.iter().any(unread)) {
        let answer = Answer {
            number,
            sentence: tx.t("security.unread"),
            detail: tx.t("security.unread_note"),
            health: Health::Unknown,
        };
        let again = tx.goes(tx.t("place.again"), Target::Module { module });
        let services = Module::Services;
        let see = tx.goes(tx.t("place.see"), Target::Module { module: services });
        return (answer, again.into_iter().chain(see).collect());
    }
    if unknown > 0 {
        let answer = Answer {
            number,
            sentence: tx.count("security.headline_unknown", unknown as u64),
            detail: tx.t("security.not_known_note"),
            health: Health::Unknown,
        };
        return (answer, Vec::new());
    }
    let count = view.reach.services.len() + view.open.iter().filter(|one| one.declared).count();
    let answer = Answer {
        number: Some((count.to_string(), tx.t("security.fact_as_declared"))),
        sentence: tx.t("security.headline_clear"),
        detail: String::new(),
        health: Health::Up,
    };
    (answer, Vec::new())
}

/// The Security screen: the services by how far each answers, the first
/// thing to look at with its correction, then every service.
#[must_use]
pub fn overview(tx: &Texts<'_>, view: &View) -> Screen {
    overview_read(tx, view, None)
}

/// The same from a reading made `ago` seconds ago, which is said wherever it
/// says how things stand.
#[must_use]
pub fn overview_read(tx: &Texts<'_>, view: &View, ago: Option<u64>) -> Screen {
    let ago = ago.map(|seconds| tx.read_ago(seconds));
    let aged = |words: String| match &ago {
        Some(ago) if words.is_empty() => ago.clone(),
        Some(ago) => format!("{ago} {words}"),
        None => words,
    };
    let services = &view.reach.services;
    let figure = Figure::Reach {
        things: services
            .iter()
            .map(dot)
            .chain(view.open.iter().map(open_dot))
            .collect(),
        refused: Vec::new(),
    };
    let nothing = services.is_empty() && view.concerns.is_empty() && view.open.is_empty();
    let mut blocks = if nothing && not_judged(view).next().is_none() {
        let sentence = tx.t("security.headline_nothing");
        let mut blocks = tx.hollow(figure, sentence, aged(tx.t("security.none_note")));
        blocks.extend(tx.add_service());
        blocks.push(tx.note(
            tx.t("security.services"),
            Tone::Empty,
            "security.no_services",
        ));
        blocks
    } else {
        let (mut answer, buttons) = answer(tx, view);
        answer.detail = aged(answer.detail);
        let mut blocks = vec![figure.block(&aged(in_words(tx, view))), answer.block()];
        blocks.extend(buttons);
        blocks
    };
    let concerns = view.concerns.iter();
    let cards: Vec<Card> = concerns.filter_map(|one| look(tx, view, one)).collect();
    blocks.extend(rows(
        tx.count("security.count_look", cards.len() as u64),
        cards,
    ));
    let of = |status| services.iter().filter(move |one| one.status() == status);
    let unknown = of(Status::NotKnown).map(|one| {
        let mut short: Vec<String> = one.unknown.iter().map(|why| in_short(tx, why)).collect();
        short.dedup();
        let whole = one.unknown.iter().map(|why| unknown_text(tx, why));
        Card {
            title: one.service.name.clone(),
            subtitle: Some(short.join(" ")),
            status: Some(ui::Status {
                health: Health::Unknown,
                label: tx.t("security.status.not_known"),
            }),
            // What the program answered is a step behind.
            lines: whole.filter(|text| !short.contains(text)).collect(),
            target: Some(goes(one)),
            ..Card::default()
        }
    });
    let not_judged = not_judged(view).map(|one| Card {
        status: Some(ui::Status {
            health: Health::Unknown,
            label: tx.t("security.status.not_known"),
        }),
        ..in_cluster_row(tx, one)
    });
    let unknown: Vec<Card> = unknown.chain(not_judged).collect();
    let count = tx.count("security.count_unknown", unknown.len() as u64);
    blocks.extend(rows(count, unknown));
    let declared = of(Status::AsDeclared).map(|one| Card {
        title: one.service.name.clone(),
        value: Some(if inside(one) {
            tx.t("security.cluster_only")
        } else {
            zone(tx, answers(one))
        }),
        target: Some(goes(one)),
        ..Card::default()
    });
    let open_declared = view.open.iter().filter(|one| one.declared).map(|one| Card {
        title: one.host.clone(),
        subtitle: Some(
            tx.t("security.served_by")
                .replace("{service}", &one.service),
        ),
        value: Some(zone(tx, Reach::Internet)),
        ..Card::default()
    });
    let declared: Vec<Card> = declared.chain(open_declared).collect();
    let count = tx.count("security.count_declared", declared.len() as u64);
    blocks.extend(rows(count, declared));
    // Of less weight: nothing on the network reaches these.
    let alone = view.inside.iter().filter(|one| one.alone).map(|one| Card {
        lines: vec![
            tx.t("security.inside_note"),
            tx.t("security.fix.sign_in_inside"),
        ],
        ..in_cluster_row(tx, one)
    });
    blocks.extend(rows(tx.t("security.inside"), alone.collect()));
    if view.house.is_empty() {
        blocks.push(Block::Notice {
            title: tx.t("security.house"),
            tone: Tone::NotConfigured,
            text: tx.t("security.house_missing"),
            detail: None,
            code: Some(
                "[exposure]\nhouse_domains = [\"home.example.org\"]\nhouse_networks = [\"192.0.2.0/24\"]"
                    .into(),
            ),
        });
    }
    let certificates = Target::Settings {
        part: SettingsPart::Certificates,
        item: None,
    };
    let leads = [
        ("security.certificates_open", certificates),
        ("security.trust_open", Target::Trust),
    ];
    let leads = leads.map(|(title, target)| Card {
        title: tx.t(title),
        target: Some(target),
        ..Card::default()
    });
    blocks.extend(rows(tx.t("security.certificates"), leads.into()));
    Screen {
        module: Module::Security,
        title: tx.t("nav.security"),
        blocks,
    }
}
