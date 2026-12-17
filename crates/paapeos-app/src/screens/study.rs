//! Study's screens (ADR 26): how many cards wait for a review today first,
//! then each deck; one deck's due cards, fronts only, so nothing is given
//! away before it is answered.
//!
//! The buttons (ADR 32) run the catalog's `study_*` actions: a new deck,
//! a card added, a deck removed (asked first), and a review one card at a
//! time: the front, then the answer and the four grades, then the next.

use super::Texts;
use paapeos_core::model::{time, Health, Module};
use paapeos_core::presentation::ui::{
    Block, Cell, Column, Command, Fact, Field, FieldKind, Screen, Target, Tone,
};
use paapeos_core::study::{Card, DeckSummary, Grade, StudyRefusal, StudyRefusalKind, StudyView};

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
        return vec![
            Block::Notice {
                title,
                tone: Tone::Empty,
                text: tx.t("study.no_decks"),
                detail: Some(tx.t("study.no_decks_hint")),
                code: Some(FIRST_DECK.to_string()),
            },
            new_deck(tx),
        ];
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
                        Cell::Open {
                            text: summary.deck.name.clone(),
                            target: Target::StudyDeck {
                                deck: summary.deck.id.0,
                            },
                        },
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
        new_deck(tx),
    ]
}

/// The form that makes a deck.
fn new_deck(tx: &Texts) -> Block {
    Block::Form {
        title: tx.t("study.new_deck"),
        note: None,
        command: Command::call("study_new_deck", serde_json::json!({})),
        fields: vec![Field {
            required: true,
            ..Field::new("name", tx.t("study.field.name"), FieldKind::Text)
        }],
        submit: tx.t("study.new_deck_submit"),
        error: None,
    }
}

/// One deck (`Target::StudyDeck`): what is due and a way in, adding a
/// card, its cards (fronts only), and removing it, asked first.
#[must_use]
pub fn deck(tx: &Texts, summary: &DeckSummary, cards: &[Card]) -> Screen {
    let id = summary.deck.id.0;
    let headline = if summary.due > 0 {
        tx.count("study.due", summary.due)
    } else {
        match summary.next_due {
            Some(next) => tx
                .t("study.nothing_due_until")
                .replace("{date}", &date(next)),
            None => tx.t("study.nothing_due"),
        }
    };
    let mut blocks = vec![Block::Hero {
        eyebrow: summary.deck.name.clone(),
        headline,
        health: Health::Up,
        facts: vec![
            Fact {
                value: summary.cards.to_string(),
                label: tx.t("study.cards"),
            },
            Fact {
                value: summary.new.to_string(),
                label: tx.t("study.new"),
            },
        ],
    }];
    if summary.due > 0 {
        blocks.push(Block::Table {
            title: String::new(),
            note: None,
            columns: vec![Column::text(tx.t("study.col.review"))],
            rows: vec![vec![Cell::Open {
                text: tx.t("study.start"),
                target: Target::StudyReview {
                    deck: id,
                    card: None,
                },
            }]],
        });
    }
    blocks.push(Block::Form {
        title: tx.t("study.add_card"),
        note: None,
        command: Command::call("study_add", serde_json::json!({ "deck": id }))
            .then(Target::StudyDeck { deck: id }),
        fields: vec![
            Field {
                required: true,
                ..Field::new("front", tx.t("study.col.front"), FieldKind::Text)
            },
            Field {
                required: true,
                ..Field::new("back", tx.t("study.col.back"), FieldKind::Text)
            },
        ],
        submit: tx.t("study.add_card_submit"),
        error: None,
    });
    if !cards.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("study.cards_title"),
            note: None,
            columns: vec![
                Column::text(tx.t("study.col.front")),
                Column::text(tx.t("study.col.next")),
            ],
            rows: cards
                .iter()
                .map(|card| {
                    vec![
                        Cell::text(card.front.clone()),
                        Cell::text(date(card.schedule.due)),
                    ]
                })
                .collect(),
        });
    }
    blocks.push(Block::Table {
        title: tx.t("study.manage"),
        note: None,
        columns: vec![
            Column::text(tx.t("study.col.deck")),
            Column::text(String::new()),
        ],
        rows: vec![vec![
            Cell::text(summary.deck.name.clone()),
            Cell::Command {
                label: tx.t("study.delete_deck"),
                command: Command::call("study_delete_deck", serde_json::json!({ "deck": id }))
                    .confirmed(
                        tx.t("study.confirm_delete")
                            .replace("{deck}", &summary.deck.name)
                            .replace("{count}", &summary.cards.to_string()),
                    ),
            },
        ]],
    });
    Screen {
        module: Module::Apps,
        title: summary.deck.name.clone(),
        blocks,
    }
}

/// One step of a review (`Target::StudyReview`): the front of `card` and
/// a way to its answer, or, with `answer`, the answer and the four grades,
/// each of which goes on to the next card. No card: nothing is due.
#[must_use]
pub fn review(tx: &Texts, deck: &DeckSummary, card: Option<&Card>, answer: bool) -> Screen {
    let id = deck.deck.id.0;
    let Some(card) = card else {
        return Screen {
            module: Module::Apps,
            title: deck.deck.name.clone(),
            blocks: vec![
                Block::Notice {
                    title: deck.deck.name.clone(),
                    tone: Tone::Good,
                    text: tx.t("study.done_for_now"),
                    detail: None,
                    code: None,
                },
                back_to_deck(tx, id),
            ],
        };
    };
    let mut blocks = vec![Block::Hero {
        eyebrow: deck.deck.name.clone(),
        headline: card.front.clone(),
        health: Health::Up,
        facts: vec![Fact {
            value: deck.due.to_string(),
            label: tx.t("study.left"),
        }],
    }];
    if answer {
        let next = Target::StudyReview {
            deck: id,
            card: None,
        };
        let grade = |grade: Grade, key: &str| Cell::Command {
            label: tx.t(key),
            command: Command::call(
                "study_review",
                serde_json::json!({ "card": card.id.0, "grade": grade }),
            )
            .then(next.clone()),
        };
        blocks.push(Block::Table {
            title: tx.t("study.answer"),
            note: Some(tx.t("study.grade_note")),
            columns: vec![
                Column::text(tx.t("study.answer")),
                Column::text(String::new()),
                Column::text(String::new()),
                Column::text(String::new()),
                Column::text(String::new()),
            ],
            rows: vec![vec![
                Cell::text(card.back.clone()),
                grade(Grade::Again, "study.grade.again"),
                grade(Grade::Hard, "study.grade.hard"),
                grade(Grade::Good, "study.grade.good"),
                grade(Grade::Easy, "study.grade.easy"),
            ]],
        });
    } else {
        blocks.push(Block::Table {
            title: String::new(),
            note: Some(tx.t("study.think_first")),
            columns: vec![Column::text(tx.t("study.answer"))],
            rows: vec![vec![Cell::Open {
                text: tx.t("study.show_answer"),
                target: Target::StudyReview {
                    deck: id,
                    card: Some(card.id.0),
                },
            }]],
        });
    }
    Screen {
        module: Module::Apps,
        title: deck.deck.name.clone(),
        blocks,
    }
}

fn back_to_deck(tx: &Texts, deck: u64) -> Block {
    Block::Table {
        title: String::new(),
        note: None,
        columns: vec![Column::text(tx.t("study.col.deck"))],
        rows: vec![vec![Cell::Open {
            text: tx.t("study.back_to_deck"),
            target: Target::StudyDeck { deck },
        }]],
    }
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
