//! Study's screens (ADR 26, ADR 88): how many cards wait for a review today
//! first, a column a deck with what was done of it, then each deck; one deck's
//! due cards, fronts only, so nothing is given away before it is answered.
//!
//! The buttons (ADR 32) run the catalog's `study_*` actions: a new deck,
//! a card added, a deck removed (asked first), and a review one card at a
//! time: the front, then the answer and the four grades, then the next.

use super::states::{rows, Answer};
use super::Texts;
use paapeos_core::model::{time, Health, Module};
use paapeos_core::presentation::figure::{self, Figure};
use paapeos_core::presentation::ui::{
    self, Block, Cell, Column, Command, Fact, Field, FieldKind, Screen, Target, Tone,
};
use paapeos_core::section::{Failure, FailureKind};
use paapeos_core::study::{Card, DeckSummary, Grade, StudyRefusal, StudyRefusalKind, StudyView};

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
            let failure = Failure::new(FailureKind::Other, refusal.message.clone());
            let said = (tx.t("study.off"), Some(tx.t("study.off_note")));
            return tx.silent(no_decks(), said, &failure, None);
        }
    };
    if view.decks.is_empty() {
        let answer = Block::Hero {
            eyebrow: tx.t("study.what_a_deck_is"),
            headline: String::new(),
            health: Health::Up,
            facts: vec![Fact {
                value: tx.t("study.no_decks"),
                label: String::new(),
            }],
        };
        let figure = no_decks().block(&tx.t("study.no_decks"));
        return vec![figure, answer, Block::Main, new_deck(tx, true)];
    }
    with_decks(tx, &view.decks)
}

/// How many, as a figure counts them.
fn few(count: u64) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// The place with decks in it: a column each, what is left to review today,
/// the way into the review, and a row for every deck.
fn with_decks(tx: &Texts, decks: &[DeckSummary]) -> Vec<Block> {
    let due: u64 = decks.iter().map(|deck| deck.due).sum();
    let done: u64 = decks.iter().map(|deck| deck.done).sum();
    let figure = Figure::Decks {
        decks: decks
            .iter()
            .map(|deck| figure::Deck {
                name: deck.deck.name.clone(),
                due: few(deck.due.saturating_add(deck.done)),
                done: few(deck.done),
            })
            .collect(),
        ahead: Vec::new(),
    };
    let done_today = (done > 0).then(|| tx.count("study.done_today", done));
    let later = || {
        let next = decks.iter().filter_map(|deck| deck.next_due).min();
        next.map_or_else(
            || tx.t("study.nothing_due"),
            |next| {
                tx.t("study.nothing_due_until")
                    .replace("{date}", &date(next))
            },
        )
    };
    let answer = if due > 0 {
        let waiting = decks.iter().filter(|deck| deck.due > 0).count() as u64;
        Answer {
            number: Some((due.to_string(), tx.t("study.left"))),
            sentence: tx.count("study.due_in", waiting),
            detail: done_today.clone().unwrap_or_default(),
            health: Health::Up,
        }
    } else {
        Answer {
            number: (done > 0).then(|| (done.to_string(), tx.t("study.done_unit"))),
            sentence: later(),
            detail: String::new(),
            health: Health::Up,
        }
    };
    let said = if due > 0 {
        let mut said = vec![tx.count("study.due", due)];
        said.extend(done_today);
        said.join(" · ")
    } else {
        answer.sentence.clone()
    };
    let mut blocks = vec![figure.block(&said), answer.block()];
    // The one thing to do: the deck with the most to review.
    let first = decks.iter().filter(|deck| deck.due > 0);
    if let Some(first) = first.max_by_key(|deck| deck.due) {
        let review = Target::StudyReview {
            deck: first.deck.id.0,
            card: None,
        };
        blocks.extend(tx.goes(tx.t("study.start"), review));
    }
    let row = |deck: &DeckSummary| ui::Card {
        title: deck.deck.name.clone(),
        subtitle: Some(match (deck.due, deck.next_due) {
            (0, Some(next)) => tx
                .t("study.nothing_due_until")
                .replace("{date}", &date(next)),
            (0, None) => tx.t("study.nothing_due"),
            (due, _) => tx.count("study.due", due),
        }),
        value: Some(tx.count("study.count_cards", deck.cards)),
        target: Some(Target::StudyDeck {
            deck: deck.deck.id.0,
        }),
        ..ui::Card::default()
    };
    let title = tx.count("study.count_decks", decks.len() as u64);
    blocks.extend(rows(title, decks.iter().map(row).collect()));
    blocks.push(new_deck(tx, false));
    blocks
}

/// The figure of a place without a deck.
fn no_decks() -> Figure {
    Figure::Decks {
        decks: Vec::new(),
        ahead: Vec::new(),
    }
}

/// The form that makes a deck; `first`: it is all there is to do here.
fn new_deck(tx: &Texts, first: bool) -> Block {
    Block::Form {
        title: if first {
            String::new()
        } else {
            tx.t("study.new_deck")
        },
        note: None,
        command: Command::call("study_new_deck", serde_json::json!({})),
        fields: vec![Field {
            required: true,
            ..Field::new("name", tx.t("study.field.deck"), FieldKind::Text)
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
                done: 1,
            }],
            now: 0,
        };
        let blocks = study_blocks(&tx, &Ok(view));
        // A column the deck: what is due today, with what was done of it.
        let Block::Figure { figure, summary } = &blocks[0] else {
            panic!("{blocks:?}");
        };
        let column = figure::Deck {
            name: "Spanish".into(),
            due: 3,
            done: 1,
        };
        let drawn = Figure::Decks {
            decks: vec![column],
            ahead: Vec::new(),
        };
        assert_eq!(
            (figure, summary.as_str()),
            (&drawn, "2 cards to review · 1 done today")
        );
        assert!(
            matches!(&blocks[1], Block::Hero { headline, eyebrow, facts, .. }
            if headline == "in 1 deck" && eyebrow == "1 done today"
                && (facts[0].value.as_str(), facts[0].label.as_str()) == ("2", "to review"))
        );
        // One button, into the review; then a row the deck, and no table.
        assert_eq!(blocks[2], Block::Main);
        let review = Target::StudyReview {
            deck: 1,
            card: None,
        };
        assert!(
            matches!(&blocks[3], Block::Form { command: Command::Open { target }, submit, .. }
            if **target == review && submit == "Start reviewing")
        );
        let Block::Cards { title, cards, .. } = &blocks[4] else {
            panic!("{blocks:?}");
        };
        assert_eq!((title.as_str(), cards.len()), ("1 deck", 1));
        let said = (cards[0].subtitle.as_deref(), cards[0].value.as_deref());
        assert_eq!(said, (Some("2 cards to review"), Some("5 cards")));
        assert_eq!(cards[0].target, Some(Target::StudyDeck { deck: 1 }));
        assert!(matches!(&blocks[5], Block::Form { title, .. } if title == "New deck"));
        assert!(!blocks
            .iter()
            .any(|block| matches!(block, Block::Table { .. })));
        // With nothing left, what was done is the number, and nothing is asked.
        let rested = StudyView {
            person: Some("ana".into()),
            decks: vec![DeckSummary {
                deck: Deck {
                    id: DeckId(1),
                    owner: "ana".into(),
                    name: "Spanish".into(),
                    created: 0,
                },
                cards: 5,
                due: 0,
                new: 0,
                next_due: Some(86_400),
                done: 3,
            }],
            now: 0,
        };
        let blocks = study_blocks(&tx, &Ok(rested));
        assert!(matches!(&blocks[1], Block::Hero { headline, facts, .. }
            if headline == "Nothing to review until 1970-01-02"
                && (facts[0].value.as_str(), facts[0].label.as_str()) == ("3", "done today")));
        assert!(!blocks.contains(&Block::Main));
        let empty = study_blocks(
            &tx,
            &Ok(StudyView {
                person: Some("ana".into()),
                decks: Vec::new(),
                now: 0,
            }),
        );
        // The hollow of the place, one sentence, one field and its button: no
        // command of a terminal.
        assert!(matches!(&empty[0], Block::Figure { figure, .. } if figure.is_bare()));
        assert!(matches!(&empty[1], Block::Hero { facts, .. } if facts[0].value == "No deck yet"));
        assert_eq!(empty[2], Block::Main);
        assert!(matches!(&empty[3], Block::Form { fields, .. }
            if fields.len() == 1 && fields[0].required && fields[0].label == "Name of the deck"));
        assert_eq!(empty.len(), 4);
        assert!(!serde_json::to_string(&empty)
            .unwrap()
            .contains("paapeos study"));
        // What failed is said, with what it did not do.
        let broken = StudyRefusal::new(StudyRefusalKind::Unavailable, "store: locked");
        let off = study_blocks(&tx, &Err(broken));
        assert!(
            matches!(&off[1], Block::Hero { headline, eyebrow, health: Health::Down, .. }
            if headline == "Study could not be read" && eyebrow == "Nothing was lost.")
        );
    }
}
