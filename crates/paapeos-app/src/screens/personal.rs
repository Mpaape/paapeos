//! The blocks of personal sections (ADR 25): one main thing first (a hero
//! with the headline and its few numbers), the details after it.

use super::Texts;
use crate::personal::PersonalRefusal;
use paapeos_core::model::Health;
use paapeos_core::personal::finance::Finance;
use paapeos_core::personal::fitness::Fitness;
use paapeos_core::personal::money::Decimal;
use paapeos_core::personal::money::Money;
use paapeos_core::personal::news::News;
use paapeos_core::personal::reading::Library;
use paapeos_core::personal::{SectionData, Source};
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::presentation::ui::{Block, Cell, Column, Fact, Tone};
use paapeos_core::service::Capability;

/// An amount as the reader writes it: `1,234.50 EUR`, `1.234,50 EUR`.
#[must_use]
pub fn money(lang: Lang, money: &Money) -> String {
    let (point, group) = separators(lang);
    format!(
        "{} {}",
        money.amount.format(money.places, point, group),
        money.currency.as_str()
    )
}

/// The blocks of a section's data: per source, in the state it is; a
/// "not configured" notice with the configuration to add when no service
/// provides the capability.
#[must_use]
pub fn blocks(tx: &Texts<'_>, data: &SectionData) -> Vec<Block> {
    match data {
        SectionData::Finance { sources } => {
            each(tx, Capability::Finance, sources, |tx, source, finance| {
                finance_blocks(tx, &source.name, finance)
            })
        }
        SectionData::Fitness { sources } => {
            each(tx, Capability::Fitness, sources, |tx, source, fitness| {
                fitness_blocks(tx, &source.name, fitness)
            })
        }
        SectionData::Reading { sources } => {
            each(tx, Capability::Reading, sources, |tx, source, library| {
                reading_blocks(tx, &source.name, library)
            })
        }
        SectionData::News { sources } => each(tx, Capability::News, sources, |tx, source, news| {
            news_blocks(tx, &source.name, news)
        }),
        _ => vec![tx.note(String::new(), Tone::Empty, "common.empty")],
    }
}

/// The point and the group separator the reader writes numbers with.
fn separators(lang: Lang) -> (char, char) {
    match lang {
        Lang::Es | Lang::Pt => (',', '.'),
        _ => ('.', ','),
    }
}

/// A number as recorded, with the reader's separators: `80.1`, `80,1`.
fn number(lang: Lang, value: Decimal) -> String {
    let (point, group) = separators(lang);
    value.format(value.parts().1, point, group)
}

/// What a refused reader sees: that the section is private, nothing more.
#[must_use]
pub fn refused(tx: &Texts<'_>, refusal: PersonalRefusal) -> Block {
    match refusal {
        PersonalRefusal::Private => Block::Notice {
            title: String::new(),
            tone: Tone::Empty,
            text: tx.t("personal.private"),
            detail: Some(tx.t(if tx.caller.is_some() {
                "personal.private_detail"
            } else {
                "personal.sign_in"
            })),
            code: None,
        },
        PersonalRefusal::NothingShown => tx.note(String::new(), Tone::Empty, "common.empty"),
    }
}

fn each<T>(
    tx: &Texts<'_>,
    capability: Capability,
    sources: &[Source<T>],
    ready: impl Fn(&Texts<'_>, &Source<T>, &T) -> Vec<Block>,
) -> Vec<Block> {
    if sources.is_empty() {
        return vec![tx.not_configured(tx.capability(capability), tx.hint_for(capability))];
    }
    let mut blocks = Vec::new();
    for source in sources {
        match &source.data {
            paapeos_core::Section::Ready(value) => blocks.extend(ready(tx, source, value)),
            other => blocks.push(tx.section(
                source.name.clone(),
                other,
                tx.hint_for(capability),
                |_, _| Block::Unknown,
            )),
        }
    }
    blocks
}

fn finance_blocks(tx: &Texts<'_>, name: &str, finance: &Finance) -> Vec<Block> {
    if finance.accounts.is_empty() {
        return vec![tx.note(name.to_string(), Tone::Empty, "finance.no_accounts")];
    }
    let totals: Vec<String> = finance.totals.iter().map(|t| money(tx.lang, t)).collect();
    let headline = if totals.is_empty() {
        tx.t("finance.nothing_counted")
    } else {
        tx.t("finance.headline")
            .replace("{amount}", &totals.join(" · "))
    };
    let mut facts: Vec<Fact> = finance
        .totals
        .iter()
        .map(|total| Fact {
            value: money(tx.lang, total),
            label: tx.t("finance.total"),
        })
        .collect();
    facts.push(Fact {
        value: finance.accounts.len().to_string(),
        label: tx
            .count("finance.accounts_count", finance.accounts.len() as u64)
            .trim_start_matches(char::is_numeric)
            .trim()
            .to_string(),
    });
    let below_zero = finance.totals.iter().any(|t| t.amount.is_negative());
    vec![
        Block::Hero {
            eyebrow: name.to_string(),
            headline,
            health: if below_zero {
                Health::Degraded
            } else {
                Health::Up
            },
            facts,
        },
        Block::Table {
            title: tx.t("finance.accounts"),
            note: finance
                .accounts
                .iter()
                .any(|account| !account.counted)
                .then(|| tx.t("finance.not_counted_note")),
            columns: vec![
                Column::text(tx.t("finance.account")),
                Column::text(tx.t("finance.kind")),
                Column::number(tx.t("finance.balance")),
            ],
            rows: finance
                .accounts
                .iter()
                .map(|account| {
                    let kind = tx.known("finance.kind", account.kind.slug());
                    vec![
                        Cell::text(account.name.as_str()),
                        Cell::text(if account.counted {
                            kind
                        } else {
                            format!("{kind} · {}", tx.t("finance.not_counted"))
                        }),
                        Cell::text(money(tx.lang, &account.balance)),
                    ]
                })
                .collect(),
        },
    ]
}

fn fitness_blocks(tx: &Texts<'_>, name: &str, fitness: &Fitness) -> Vec<Block> {
    let unit = fitness.unit.symbol();
    let weight = |value: Decimal| {
        format!("{} {unit}", number(tx.lang, value))
            .trim()
            .to_string()
    };
    let mut facts = Vec::new();
    let headline = match fitness.latest() {
        Some((newest, change)) => {
            facts.push(Fact {
                value: weight(newest.weight),
                label: tx.t("fitness.weight"),
            });
            if let (Some(change), Some(oldest)) = (change, fitness.weighings.last()) {
                let sign = if change.is_negative() || change.is_zero() {
                    ""
                } else {
                    "+"
                };
                facts.push(Fact {
                    value: format!("{sign}{}", weight(change)),
                    label: tx.t("fitness.since").replace("{date}", &oldest.date),
                });
            }
            tx.t("fitness.headline")
                .replace("{weight}", &weight(newest.weight))
                .replace("{date}", &newest.date)
        }
        None => tx.t("fitness.no_weighing"),
    };
    facts.push(Fact {
        value: fitness.workouts.len().to_string(),
        label: tx.t("fitness.workouts_listed"),
    });
    let mut blocks = vec![Block::Hero {
        eyebrow: name.to_string(),
        headline,
        health: Health::Up,
        facts,
    }];
    if !fitness.weighings.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("fitness.weighings"),
            note: None,
            columns: vec![
                Column::text(tx.t("fitness.date")),
                Column::number(tx.t("fitness.weight")),
            ],
            rows: fitness
                .weighings
                .iter()
                .map(|w| vec![Cell::text(w.date.as_str()), Cell::text(weight(w.weight))])
                .collect(),
        });
    }
    blocks.push(if fitness.workouts.is_empty() {
        tx.note(tx.t("fitness.workouts"), Tone::Empty, "fitness.no_workouts")
    } else {
        Block::Table {
            title: tx.t("fitness.workouts"),
            note: None,
            columns: vec![
                Column::text(tx.t("fitness.date")),
                Column::text(tx.t("fitness.impression")),
            ],
            rows: fitness
                .workouts
                .iter()
                .map(|w| {
                    vec![
                        Cell::text(w.date.as_str()),
                        Cell::text(tx.known("fitness.impression", w.impression.slug())),
                    ]
                })
                .collect(),
        }
    });
    blocks
}

fn reading_blocks(tx: &Texts<'_>, name: &str, library: &Library) -> Vec<Block> {
    let headline = match library.reading.first() {
        Some(latest) => match latest.percent() {
            Some(percent) => tx
                .t("reading.headline")
                .replace("{name}", &latest.name)
                .replace("{percent}", &percent.to_string()),
            None => tx
                .t("reading.headline_no_pages")
                .replace("{name}", &latest.name),
        },
        None => tx.t("reading.nothing"),
    };
    let mut blocks = vec![Block::Hero {
        eyebrow: name.to_string(),
        headline,
        health: Health::Up,
        facts: vec![
            Fact {
                value: library.reading.len().to_string(),
                label: tx.t("reading.in_progress"),
            },
            Fact {
                value: library.shelves.len().to_string(),
                label: tx.t("reading.libraries"),
            },
        ],
    }];
    if !library.reading.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("reading.in_progress"),
            note: None,
            columns: vec![
                Column::text(tx.t("reading.title")),
                Column::text(tx.t("reading.library")),
                Column::text(tx.t("reading.progress")),
                Column::text(tx.t("reading.last_read")),
            ],
            rows: library
                .reading
                .iter()
                .map(|title| {
                    let progress = match title.percent() {
                        Some(percent) => Cell::Meter {
                            percent: f64::from(percent),
                            label: tx
                                .t("reading.pages")
                                .replace("{read}", &title.pages_read.to_string())
                                .replace("{pages}", &title.pages.to_string()),
                            limit: None,
                            usual: None,
                        },
                        None => Cell::Empty,
                    };
                    vec![
                        Cell::text(title.name.as_str()),
                        Cell::optional(title.library.as_deref()),
                        progress,
                        Cell::optional(title.last_read.as_deref().and_then(|date| date.get(..10))),
                    ]
                })
                .collect(),
        });
    }
    if !library.shelves.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("reading.libraries"),
            note: None,
            columns: vec![
                Column::text(tx.t("reading.library")),
                Column::text(tx.t("reading.holds")),
            ],
            rows: library
                .shelves
                .iter()
                .map(|shelf| {
                    vec![
                        Cell::text(shelf.name.as_str()),
                        Cell::text(tx.known("reading.kind", shelf.kind.slug())),
                    ]
                })
                .collect(),
        });
    }
    blocks
}

fn news_blocks(tx: &Texts<'_>, name: &str, news: &News) -> Vec<Block> {
    if news.unread == 0 {
        return vec![tx.note(name.to_string(), Tone::Good, "news.all_read")];
    }
    let mut facts = vec![
        Fact {
            value: news.unread.to_string(),
            label: tx.t("news.unread"),
        },
        Fact {
            value: news.feeds.len().to_string(),
            label: tx.t("news.feeds_with_unread"),
        },
    ];
    if news.failing > 0 {
        facts.push(Fact {
            value: news.failing.to_string(),
            label: tx.t("news.failing"),
        });
    }
    let mut blocks = vec![Block::Hero {
        eyebrow: name.to_string(),
        headline: tx.count("news.headline", news.unread),
        health: if news.failing > 0 {
            Health::Degraded
        } else {
            Health::Up
        },
        facts,
    }];
    if !news.headlines.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("news.newest"),
            note: None,
            columns: vec![
                Column::text(tx.t("news.title")),
                Column::text(tx.t("news.feed")),
                Column::text(tx.t("news.published")),
            ],
            rows: news
                .headlines
                .iter()
                .map(|headline| {
                    vec![
                        Cell::link(headline.title.as_str(), headline.url.as_deref()),
                        Cell::optional(Some(headline.feed.as_str())),
                        Cell::optional(headline.published.as_deref().and_then(|d| d.get(..10))),
                    ]
                })
                .collect(),
        });
    }
    if !news.feeds.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("news.feeds"),
            note: None,
            columns: vec![
                Column::text(tx.t("news.feed")),
                Column::text(tx.t("news.category")),
                Column::number(tx.t("news.unread")),
            ],
            rows: news
                .feeds
                .iter()
                .map(|feed| {
                    vec![
                        Cell::text(feed.title.as_str()),
                        Cell::optional(feed.category.as_deref()),
                        Cell::text(feed.unread.to_string()),
                    ]
                })
                .collect(),
        });
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::model::{Principal, Role};
    use paapeos_core::personal::finance::{Account, AccountKind};
    use paapeos_core::personal::money::Currency;
    use paapeos_core::presentation::i18n::I18n;
    use paapeos_core::section::{Failure, FailureKind};
    use paapeos_core::Section;

    fn with<R>(lang: Lang, run: impl FnOnce(&Texts) -> R) -> R {
        let i18n = I18n::load().unwrap();
        run(&Texts {
            i18n: &i18n,
            lang,
            site: "Home lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        })
    }

    fn eur(amount: &str) -> Money {
        Money {
            amount: amount.parse().unwrap(),
            currency: Currency::new("EUR").unwrap(),
            places: 2,
        }
    }

    fn finance() -> SectionData {
        SectionData::Finance {
            sources: vec![Source {
                name: "Money".into(),
                data: Section::Ready(
                    Finance::new(vec![
                        Account {
                            name: "Everyday".into(),
                            kind: AccountKind::Checking,
                            balance: eur("1234.5"),
                            counted: true,
                        },
                        Account {
                            name: "Apart".into(),
                            kind: AccountKind::Savings,
                            balance: eur("10"),
                            counted: false,
                        },
                    ])
                    .unwrap(),
                ),
            }],
        }
    }

    #[test]
    fn amounts_are_written_as_the_reader_writes_them() {
        assert_eq!(money(Lang::En, &eur("1234.5")), "1,234.50 EUR");
        assert_eq!(money(Lang::Pt, &eur("-1234.5")), "-1.234,50 EUR");
    }

    #[test]
    fn the_total_comes_first_then_the_accounts() {
        let blocks = with(Lang::En, |tx| blocks(tx, &finance()));
        let Block::Hero {
            eyebrow,
            headline,
            facts,
            ..
        } = &blocks[0]
        else {
            panic!("a hero first: {blocks:?}");
        };
        assert_eq!(eyebrow, "Money");
        assert!(headline.contains("1,234.50 EUR"), "{headline}");
        assert_eq!(facts[0].value, "1,234.50 EUR");
        let Block::Table { rows, note, .. } = &blocks[1] else {
            panic!("then the accounts");
        };
        assert_eq!(rows.len(), 2);
        assert!(note.is_some());
        let json = serde_json::to_value(&rows[1]).unwrap();
        assert!(json.to_string().contains("not counted"), "{json}");
    }

    #[test]
    fn not_configured_and_failed_say_so() {
        let empty = SectionData::Finance { sources: vec![] };
        let blocks = with(Lang::En, |tx| blocks(tx, &empty));
        assert!(matches!(
            &blocks[0],
            Block::Notice {
                tone: Tone::NotConfigured,
                ..
            }
        ));
        let failed = SectionData::Finance {
            sources: vec![Source {
                name: "Money".into(),
                data: Section::Failed(Failure::new(
                    FailureKind::Unauthorized,
                    "firefly-iii: HTTP 401",
                )),
            }],
        };
        let shown = with(Lang::En, |tx| super::blocks(tx, &failed));
        assert!(matches!(
            &shown[0],
            Block::Notice {
                tone: Tone::Failed,
                ..
            }
        ));
    }

    #[test]
    fn the_newest_weight_comes_first_then_the_details() {
        use paapeos_core::personal::fitness::{Impression, Weighing, WeightUnit, Workout};
        let data = SectionData::Fitness {
            sources: vec![Source {
                name: "Body".into(),
                data: Section::Ready(Fitness {
                    unit: WeightUnit::Kg,
                    weighings: vec![
                        Weighing {
                            date: "2026-12-15".into(),
                            weight: "80.1".parse().unwrap(),
                        },
                        Weighing {
                            date: "2026-12-01".into(),
                            weight: "80.3".parse().unwrap(),
                        },
                    ],
                    workouts: vec![Workout {
                        date: "2026-12-16".into(),
                        impression: Impression::Good,
                    }],
                }),
            }],
        };
        let shown = with(Lang::Pt, |tx| blocks(tx, &data));
        let Block::Hero {
            headline, facts, ..
        } = &shown[0]
        else {
            panic!("a hero first: {shown:?}");
        };
        assert!(
            headline.contains("80,1 kg") && headline.contains("2026-12-15"),
            "{headline}"
        );
        assert_eq!(facts[1].value, "-0,2 kg");
        assert_eq!(facts[2].value, "1");
        assert_eq!(shown.len(), 3, "weighings, then workouts");
        let json = serde_json::to_string(&shown[2]).unwrap();
        assert!(json.contains("Bom") || json.contains("Boa"), "{json}");
    }

    #[test]
    fn the_latest_title_comes_first_with_its_progress() {
        use paapeos_core::personal::reading::{Reading, Shelf, ShelfKind};
        let data = SectionData::Reading {
            sources: vec![Source {
                name: "Books".into(),
                data: Section::Ready(Library {
                    reading: vec![Reading {
                        name: "The Example Saga".into(),
                        library: Some("Books".into()),
                        pages_read: 140,
                        pages: 350,
                        last_read: Some("2026-12-16T21:40:00".into()),
                    }],
                    shelves: vec![Shelf {
                        name: "Books".into(),
                        kind: ShelfKind::Books,
                    }],
                }),
            }],
        };
        let shown = with(Lang::En, |tx| blocks(tx, &data));
        let Block::Hero { headline, .. } = &shown[0] else {
            panic!("a hero first: {shown:?}");
        };
        assert!(
            headline.contains("The Example Saga") && headline.contains("40%"),
            "{headline}"
        );
        let Block::Table { rows, .. } = &shown[1] else {
            panic!("then the titles");
        };
        assert!(
            matches!(rows[0][2], Cell::Meter { percent, .. } if (percent - 40.0).abs() < f64::EPSILON)
        );
        assert_eq!(shown.len(), 3);
    }

    #[test]
    fn the_unread_count_comes_first_then_the_newest_and_the_feeds() {
        use paapeos_core::personal::news::{FeedUnread, Headline};
        let news = News {
            unread: 15,
            headlines: vec![Headline {
                title: "Version 2.0 is out".into(),
                url: Some("https://releases.example.org/2.0".into()),
                feed: "Release notes".into(),
                published: Some("2026-12-16T09:00:00Z".into()),
                minutes: Some(3),
            }],
            feeds: vec![FeedUnread {
                title: "Release notes".into(),
                category: Some("Software".into()),
                unread: 12,
            }],
            failing: 1,
        };
        let data = SectionData::News {
            sources: vec![Source {
                name: "News".into(),
                data: Section::Ready(news.clone()),
            }],
        };
        let shown = with(Lang::En, |tx| blocks(tx, &data));
        let Block::Hero {
            headline, health, ..
        } = &shown[0]
        else {
            panic!("a hero first: {shown:?}");
        };
        assert_eq!(headline, "15 unread entries.");
        assert_eq!(*health, Health::Degraded, "a feed fails to refresh");
        let json = serde_json::to_value(&shown[1]).unwrap();
        assert_eq!(json["rows"][0][0]["type"], "link");
        assert_eq!(shown.len(), 3);
        let read = SectionData::News {
            sources: vec![Source {
                name: "News".into(),
                data: Section::Ready(News {
                    unread: 0,
                    headlines: Vec::new(),
                    feeds: Vec::new(),
                    failing: 0,
                }),
            }],
        };
        let shown = with(Lang::En, |tx| blocks(tx, &read));
        assert!(matches!(
            &shown[0],
            Block::Notice {
                tone: Tone::Good,
                ..
            }
        ));
    }

    #[test]
    fn a_refusal_says_private_and_how_to_sign_in() {
        let block = with(Lang::En, |tx| refused(tx, PersonalRefusal::Private));
        let text = serde_json::to_string(&block).unwrap();
        assert!(text.contains("private"), "{text}");
        let i18n = I18n::load().unwrap();
        let alice = Principal {
            name: "alice".into(),
            role: Role::Viewer,
        };
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::Es,
            site: "x",
            adapters: &[],
            caller: Some(&alice),
            asker: &paapeos_core::people::NOBODY,
        };
        assert_ne!(
            serde_json::to_string(&refused(&tx, PersonalRefusal::Private)).unwrap(),
            text
        );
    }
}
