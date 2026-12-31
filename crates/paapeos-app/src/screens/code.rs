//! The code (ADR 88): the repositories by when work was last done on them,
//! and how many have it on each of the last thirty days. No clock of the
//! reader is known here: a day is the 24 hours that end now, and those before.

use super::states::rows;
use super::Texts;
use crate::Code;
use paapeos_core::model::{time, Health, Module, Repository};
use paapeos_core::presentation::figure::Figure;
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{Axis, Block, Card, Every, Fact, Named, Screen};
use paapeos_core::service::Capability;

const DAY: u64 = 86_400;
/// How many days have a bar.
const DAYS: usize = 30;
/// The most repositories named over the bars, and how long a name is there.
const NAMES: usize = 3;
const NAME: usize = 16;

/// A repository, the program of its host, and how long ago it changed.
struct Seen<'a> {
    repository: &'a Repository,
    program: Option<&'a str>,
    ago: Option<u64>,
}

/// `owner/name` without its owner.
fn short(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// The code screen: the repositories of every code host, as of `now`.
pub fn code(tx: &Texts, data: &Code, now: u64) -> Screen {
    tx.screen(Module::Code, blocks(tx, data, now))
}

fn bare() -> Figure {
    trace(Vec::new(), None, Vec::new())
}

fn trace(days: Vec<Option<f64>>, axis: Option<Axis>, named: Vec<Named>) -> Figure {
    Figure::Trace {
        points: Vec::new(),
        plan: Vec::new(),
        range: None,
        target: None,
        days,
        whole: None,
        axis,
        named,
        over: None,
    }
}

fn blocks(tx: &Texts, data: &Code, now: u64) -> Vec<Block> {
    if data.hosts.is_empty() {
        let (none, note) = (tx.t("code.none"), tx.t("code.none_note"));
        let mut blocks = tx.nothing(bare(), none, note, true);
        blocks.push(tx.not_configured(String::new(), tx.hint_for(Capability::Code)));
        return blocks;
    }
    let failed = data
        .hosts
        .iter()
        .filter_map(|host| Some((host.name.as_str(), host.repositories.failure()?)));
    let failed: Vec<_> = failed.collect();
    if let (Some((_, failure)), true) = (failed.first(), failed.len() == data.hosts.len()) {
        return tx.silent(
            bare(),
            (tx.t("code.off"), None),
            failure,
            Some(Module::Code),
        );
    }
    let mut seen: Vec<Seen> = data
        .hosts
        .iter()
        .flat_map(|host| {
            let all = host.repositories.ready().map_or(&[][..], Vec::as_slice);
            all.iter().map(move |repository| Seen {
                repository,
                program: host.program.as_deref(),
                ago: repository
                    .updated_at
                    .as_deref()
                    .and_then(time::unix)
                    .map(|at| now.saturating_sub(at)),
            })
        })
        .collect();
    seen.sort_by_key(|one| one.ago.unwrap_or(u64::MAX));
    let silent: Vec<Card> = failed
        .iter()
        .map(|(name, failure)| tx.silent_row(name, failure))
        .collect();
    if seen.is_empty() {
        let mut blocks = tx.nothing(bare(), tx.t("code.empty"), String::new(), false);
        blocks.extend(rows(String::new(), silent));
        return blocks;
    }
    let mut blocks = vec![figure(tx, &seen, now), answer(tx, &seen, data.hosts.len())];
    blocks.extend(rows(String::new(), silent));
    blocks.extend(groups(tx, &seen));
    blocks
}

/// The day of an instant, counted back from the last; `None` before them.
fn day_of(ago: u64) -> Option<usize> {
    let back = usize::try_from(ago / DAY).ok()?;
    (DAYS - 1).checked_sub(back)
}

fn figure(tx: &Texts, seen: &[Seen], now: u64) -> Block {
    let mut days = vec![0.0; DAYS];
    let mut named: Vec<Named> = Vec::new();
    for one in seen {
        let Some(day) = one.ago.and_then(day_of) else {
            continue;
        };
        days[day] += 1.0;
        let at = u16::try_from(day).unwrap_or(u16::MAX);
        // One name a day: the last to change on it.
        if named.len() < NAMES && named.iter().all(|other| other.at != at) {
            named.push(Named {
                at,
                text: format::shortened(short(&one.repository.full_name), NAME),
            });
        }
    }
    let changed: f64 = days.iter().sum();
    let first = time::rfc3339(now.saturating_sub(DAY * (DAYS as u64 - 1)));
    let axis = Axis {
        every: Every::Day,
        first: first.chars().take(10).collect(),
        labels: vec![tx.t("code.days_ago"), tx.t("figure.now")],
    };
    let summary = tx.with("code.summary", &[("n", &format::number(tx.lang, changed))]);
    let days = days.into_iter().map(Some).collect();
    trace(days, Some(axis), named).block(&summary)
}

fn answer(tx: &Texts, seen: &[Seen], hosts: usize) -> Block {
    let open: u64 = seen.iter().map(|one| one.repository.open_issues).sum();
    let last = &seen[0];
    let headline = match last.ago {
        Some(ago) => tx.with(
            "code.changed",
            &[
                ("name", short(&last.repository.full_name)),
                ("time", &tx.lasting(ago)),
            ],
        ),
        None => tx.t("code.undated"),
    };
    let note = tx.with(
        "code.where",
        &[
            (
                "repositories",
                &tx.count("code.repositories", seen.len() as u64),
            ),
            ("hosts", &tx.count("code.hosts", hosts as u64)),
        ],
    );
    Block::Hero {
        eyebrow: note,
        headline,
        health: Health::Up,
        facts: vec![Fact {
            value: open.to_string(),
            label: tx.count("code.open_issues", open),
        }],
    }
}

/// The repositories by when they changed; those of before are one list, with
/// how long ago the last of them did.
fn groups(tx: &Texts, seen: &[Seen]) -> Vec<Block> {
    let within = |from: u64, to: u64| -> Vec<Card> {
        let of = seen.iter().filter(|one| {
            let ago = one.ago.unwrap_or(u64::MAX);
            ago >= from && (ago < to || to == u64::MAX)
        });
        of.map(|one| row(tx, one)).collect()
    };
    let month = DAY * DAYS as u64;
    let before = within(month, u64::MAX);
    let last = seen
        .iter()
        .filter_map(|one| one.ago)
        .find(|ago| *ago >= month);
    let title = match last {
        Some(ago) => tx.with(
            "code.before",
            &[("n", &before.len().to_string()), ("time", &tx.lasting(ago))],
        ),
        None => tx.t("code.undated"),
    };
    [
        rows(tx.t("code.last_day"), within(0, DAY)),
        rows(tx.t("code.last_week"), within(DAY, 7 * DAY)),
        rows(tx.t("code.last_month"), within(7 * DAY, month)),
        rows(title, before),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn row(tx: &Texts, one: &Seen) -> Card {
    let Seen {
        repository, ago, ..
    } = one;
    let said = [
        repository.private.then(|| tx.t("code.private")),
        Some(repository.description.trim().to_string()).filter(|text| !text.is_empty()),
    ];
    let said: Vec<String> = said.into_iter().flatten().collect();
    Card {
        title: repository.full_name.clone(),
        icon: Some(one.program.unwrap_or("code").to_string()),
        eyebrow: (repository.open_issues > 0)
            .then(|| tx.count("code.open", repository.open_issues)),
        subtitle: (!said.is_empty()).then(|| said.join(" · ")),
        value: ago.map(|ago| tx.with("time.ago", &[("time", &tx.lasting(ago))])),
        url: Some(repository.url.clone()).filter(|url| !url.is_empty()),
        ..Card::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CodeHost;
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use paapeos_core::section::{Failure, FailureKind};
    use paapeos_core::Section;

    const NOW: u64 = 1_800_000_000;

    fn repository(name: &str, hours: Option<u64>, open: u64) -> Repository {
        Repository {
            full_name: format!("example/{name}"),
            description: if name == "portal" {
                "The system".into()
            } else {
                String::new()
            },
            url: format!("https://git.example.org/example/{name}"),
            private: name == "lab",
            updated_at: hours.map(|hours| time::rfc3339(NOW - hours * 3600)),
            open_issues: open,
        }
    }

    fn host(name: &str, repositories: Section<Vec<Repository>>) -> CodeHost {
        CodeHost {
            name: name.into(),
            program: Some("forgejo".into()),
            repositories,
        }
    }

    fn drawn(hosts: Vec<CodeHost>) -> Screen {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        code(&tx, &Code { hosts, read: None }, NOW)
    }

    fn some() -> Section<Vec<Repository>> {
        Section::Ready(vec![
            repository("old", Some(24 * 60), 0),
            repository("portal", Some(3), 9),
            repository("lab", Some(48), 0),
            repository("server", Some(6), 4),
            repository("undated", None, 1),
        ])
    }

    fn group<'a>(screen: &'a Screen, starts: &str) -> Vec<&'a str> {
        let found = screen.blocks.iter().find_map(|block| match block {
            Block::Cards { title, cards, .. } if title.starts_with(starts) => Some(cards),
            _ => None,
        });
        let cards = found.unwrap_or_else(|| panic!("{starts}: {:?}", screen.blocks));
        cards.iter().map(|card| card.title.as_str()).collect()
    }

    #[test]
    fn the_repositories_stand_by_when_they_changed() {
        let screen = drawn(vec![host("Git", some())]);
        let Block::Figure {
            figure: Figure::Trace { days, named, .. },
            ..
        } = &screen.blocks[0]
        else {
            panic!("{:?}", screen.blocks)
        };
        assert_eq!(days.len(), DAYS);
        // Two in the last day, one two days before; what is older has no bar.
        assert_eq!(
            (days[29], days[27], days[28]),
            (Some(2.0), Some(1.0), Some(0.0))
        );
        assert_eq!(days.iter().flatten().sum::<f64>(), 3.0);
        // The last one to change on a day has its name over it.
        let named: Vec<_> = named
            .iter()
            .map(|one| (one.at, one.text.as_str()))
            .collect();
        assert_eq!(named, [(29, "portal"), (27, "lab")]);
        assert!(
            matches!(&screen.blocks[1], Block::Hero { headline, facts, eyebrow, .. }
            if headline == "portal changed 3 h ago" && facts[0].value == "14"
                && facts[0].label == "open issues"
                && eyebrow == "5 repositories on 1 code host. Each bar is a day.")
        );
        assert_eq!(
            group(&screen, "Last 24"),
            ["example/portal", "example/server"]
        );
        assert_eq!(group(&screen, "Last 7"), ["example/lab"]);
        assert_eq!(group(&screen, "Before"), ["example/old", "example/undated"]);
    }

    #[test]
    fn a_row_says_only_what_there_is() {
        let screen = drawn(vec![host("Git", some())]);
        let cards: Vec<&Card> = screen
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Cards { cards, .. } => Some(cards),
                _ => None,
            })
            .flatten()
            .collect();
        let of = |name: &str| {
            *cards
                .iter()
                .find(|card| card.title.ends_with(name))
                .unwrap()
        };
        assert_eq!(of("portal").eyebrow.as_deref(), Some("9 open"));
        assert_eq!(of("portal").subtitle.as_deref(), Some("The system"));
        assert_eq!(of("portal").icon.as_deref(), Some("forgejo"));
        assert_eq!(of("lab").subtitle.as_deref(), Some("Private"));
        let old = of("old");
        assert_eq!((&old.eyebrow, &old.subtitle), (&None, &None));
        assert_eq!(old.value.as_deref(), Some("60 days ago"));
        // Its time is not known, and is not made up.
        assert_eq!(of("undated").value, None);
    }

    #[test]
    fn a_host_that_does_not_answer_is_said_once() {
        let failed = || {
            Section::Failed(Failure::new(
                FailureKind::Unauthorized,
                "code host: HTTP 403",
            ))
        };
        let all = drawn(vec![host("A", failed()), host("B", failed())]);
        let json = serde_json::to_string(&all).unwrap();
        assert_eq!(json.matches("HTTP 403").count(), 1, "{json}");
        assert!(json.contains("The code host does not answer"));
        // Beside one that does, it is a row.
        let one = drawn(vec![host("A", some()), host("B", failed())]);
        let json = serde_json::to_string(&one).unwrap();
        assert!(json.contains("B does not answer") && json.contains("portal changed 3 h ago"));
    }
}
