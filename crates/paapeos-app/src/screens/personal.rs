//! The blocks of personal sections (ADR 25): one main thing first (a hero
//! with the headline and its few numbers), the details after it.

use super::Texts;
use crate::personal::PersonalRefusal;
use paapeos_core::model::Health;
use paapeos_core::personal::finance::Finance;
use paapeos_core::personal::money::Money;
use paapeos_core::personal::{SectionData, Source};
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::presentation::ui::{Block, Cell, Column, Fact, Tone};
use paapeos_core::service::Capability;

/// An amount as the reader writes it: `1,234.50 EUR`, `1.234,50 EUR`.
#[must_use]
pub fn money(lang: Lang, money: &Money) -> String {
    let (point, group) = match lang {
        Lang::En => ('.', ','),
        Lang::Es | Lang::Pt => (',', '.'),
        _ => ('.', ','),
    };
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
        _ => vec![tx.note(String::new(), Tone::Empty, "common.empty")],
    }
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
        };
        assert_ne!(
            serde_json::to_string(&refused(&tx, PersonalRefusal::Private)).unwrap(),
            text
        );
    }
}
