//! Study's screens (ADR 26): how many cards wait for a review today first,
//! then each deck; one deck's due cards, fronts only, so nothing is given
//! away before it is answered.

use super::Texts;
use paapeos_core::model::{time, Health, Module};
use paapeos_core::presentation::ui::{Block, Cell, Column, Fact, Screen, Tone};
use paapeos_core::study::{Card, StudyRefusal, StudyRefusalKind, StudyView};

/// What to type for a first deck.
pub const FIRST_DECK: &str = "paapeos study new \"Spanish\"\npaapeos study add <deck> --front \"hola\" --back \"hello\"\npaapeos study review <deck>";

fn date(unix: u64) -> String {
    time::rfc3339(unix).chars().take(10).collect()
}

/// The caller's decks, without the screen around them.
#[must_use]
pub fn study_blocks(tx: &Texts, view: &Result<StudyView, StudyRefusal>) -> Vec<Block> {
    let title = tx.t("study.title");
    let view = match view {
        Ok(view) => view,
        Err(refusal) if refusal.kind == StudyRefusalKind::Anonymous => {
            return vec![Block::Notice {
                title,
                tone: Tone::NotConfigured,
                text: tx.t("study.sign_in"),
                detail: None,
                code: None,
            }]
        }
        Err(refusal) => {
            return vec![Block::Notice {
                title,
                tone: Tone::Failed,
                text: tx.t("state.failed"),
                detail: None,
                code: Some(refusal.message.clone()),
            }]
        }
    };
    if view.decks.is_empty() {
        return vec![Block::Notice {
            title,
            tone: Tone::Empty,
            text: tx.t("study.no_decks"),
            detail: Some(tx.t("study.no_decks_hint")),
            code: Some(FIRST_DECK.to_string()),
        }];
    }
    let due: u64 = view.decks.iter().map(|d| d.due).sum();
    let cards: u64 = view.decks.iter().map(|d| d.cards).sum();
    let next = view.decks.iter().filter_map(|d| d.next_due).min();
    let headline = if due > 0 {
        tx.count("study.due", due)
    } else {
        match next {
            Some(next) => tx
                .t("study.nothing_due_until")
                .replace("{date}", &date(next)),
            None => tx.t("study.nothing_due"),
        }
    };
    vec![
        Block::Hero {
            eyebrow: title,
            headline,
            health: Health::Up,
            facts: vec![
                Fact {
                    value: view.decks.len().to_string(),
                    label: tx.t("study.decks"),
                },
                Fact {
                    value: cards.to_string(),
                    label: tx.t("study.cards"),
                },
            ],
        },
        Block::Table {
            title: tx.t("study.decks_title"),
            note: Some(tx.t("study.note")),
            columns: vec![
                Column::text(tx.t("study.col.deck")),
                Column::number(tx.t("study.col.due")),
                Column::number(tx.t("study.col.new")),
                Column::number(tx.t("study.col.cards")),
                Column::text(tx.t("study.col.next")),
                Column::text(tx.t("study.col.id")),
            ],
            rows: view
                .decks
                .iter()
                .map(|summary| {
                    vec![
                        Cell::text(summary.deck.name.clone()),
                        Cell::text(summary.due.to_string()),
                        Cell::text(summary.new.to_string()),
                        Cell::text(summary.cards.to_string()),
                        match (summary.due, summary.next_due) {
                            (0, Some(next)) => Cell::text(date(next)),
                            (0, None) => Cell::Empty,
                            _ => Cell::text(tx.t("study.now")),
                        },
                        Cell::code(summary.deck.id.0.to_string()),
                    ]
                })
                .collect(),
        },
    ]
}

/// The caller's decks as a screen (`GET /api/v1/study/ui`).
#[must_use]
pub fn study(tx: &Texts, view: &Result<StudyView, StudyRefusal>) -> Screen {
    Screen {
        module: Module::Apps,
        title: tx.t("study.title"),
        blocks: study_blocks(tx, view),
    }
}

/// One deck's due cards, fronts only.
#[must_use]
pub fn due(tx: &Texts, deck: &str, cards: &[Card]) -> Screen {
    let blocks = if cards.is_empty() {
        vec![Block::Notice {
            title: deck.to_string(),
            tone: Tone::Good,
            text: tx.t("study.nothing_due"),
            detail: None,
            code: None,
        }]
    } else {
        vec![Block::Table {
            title: tx.count("study.due", cards.len() as u64),
            note: Some(tx.t("study.due_note")),
            columns: vec![
                Column::text(tx.t("study.col.front")),
                Column::text(tx.t("study.col.id")),
            ],
            rows: cards
                .iter()
                .map(|card| {
                    vec![
                        Cell::text(card.front.clone()),
                        Cell::code(card.id.0.to_string()),
                    ]
                })
                .collect(),
        }]
    };
    Screen {
        module: Module::Apps,
        title: deck.to_string(),
        blocks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use paapeos_core::study::{Deck, DeckId, DeckSummary};

    #[test]
    fn what_is_due_comes_first() {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let view = StudyView {
            person: Some("ana".into()),
            decks: vec![DeckSummary {
                deck: Deck {
                    id: DeckId(1),
                    owner: "ana".into(),
                    name: "Spanish".into(),
                    created: 0,
                },
                cards: 5,
                due: 2,
                new: 1,
                next_due: None,
            }],
            now: 0,
        };
        let blocks = study_blocks(&tx, &Ok(view));
        assert!(
            matches!(&blocks[0], Block::Hero { headline, .. } if headline == "2 cards to review")
        );
        let empty = study_blocks(
            &tx,
            &Ok(StudyView {
                person: Some("ana".into()),
                decks: Vec::new(),
                now: 0,
            }),
        );
        assert!(matches!(&empty[0], Block::Notice { code: Some(_), .. }));
    }
}
