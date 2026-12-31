//! Study's screens (ADR 26, ADR 88): how many cards wait for a review today
//! first, a column a deck with what was done of it, then each deck; one deck's
//! due cards, fronts only, so nothing is given away before it is answered.
//!
//! The buttons (ADR 32) run the catalog's `study_*` actions: a new deck,
//! a card added, one card opened with its front and back to change it (its
//! schedule kept) or remove it (asked first), a deck removed in a menu of
//! its own (asked first), and a review one card at a time: the front in one
//! large card, then the answer in it and the four grades, each with when
//! the card comes back, then the next.

use super::states::{rows, Answer};
use super::Texts;
use paapeos_core::model::{time, Health, Module};
use paapeos_core::presentation::figure::{self, Figure};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{
    self, Action, Block, CardStyle, Cell, Column, Command, Fact, Field, FieldKind, Screen, Target,
    Tone,
};
use paapeos_core::section::{Failure, FailureKind};
use paapeos_core::study::{
    self, Card, DeckSummary, Grade, StudyRefusal, StudyRefusalKind, StudyView,
};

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
    with_decks(tx, &view.decks, view.now)
}

/// How many, as a figure counts them.
fn few(count: u64) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// The place with decks in it: a column each, what is left to review today,
/// the way into the review, and a card for every deck.
fn with_decks(tx: &Texts, decks: &[DeckSummary], now: u64) -> Vec<Block> {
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
                    .replace("{date}", &format::near_day(tx.lang, now, next))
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
    let row = |deck: &DeckSummary| {
        let next = if deck.due > 0 {
            tx.t("study.next_due")
                .replace("{when}", &format::near_day(tx.lang, now, now))
        } else {
            match deck.next_due {
                Some(next) => tx
                    .t("study.next_due")
                    .replace("{when}", &format::near_day(tx.lang, now, next)),
                None => tx.t("study.nothing_due"),
            }
        };
        ui::Card {
            title: deck.deck.name.clone(),
            subtitle: Some(tx.count("study.due", deck.due)),
            value: Some(tx.count("study.count_cards", deck.cards)),
            footer: Some(next),
            target: Some(Target::StudyReview {
                deck: deck.deck.id.0,
                card: None,
            }),
            action: Some(Action {
                label: tx.t("study.manage_deck"),
                url: format!("/study/decks/{}", deck.deck.id.0),
                target: Some(Target::StudyDeckManage {
                    deck: deck.deck.id.0,
                }),
            }),
            ..ui::Card::default()
        }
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
/// card, its cards (fronts only, each opening its card) and the way to the
/// menu that removes the deck.
#[must_use]
pub fn deck(tx: &Texts, summary: &DeckSummary, cards: &[Card]) -> Screen {
    let id = summary.deck.id.0;
    let now = time::now_unix();
    let headline = if summary.due > 0 {
        tx.count("study.due", summary.due)
    } else {
        match summary.next_due {
            Some(next) => tx
                .t("study.nothing_due_until")
                .replace("{date}", &format::near_day(tx.lang, now, next)),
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
                        Cell::Open {
                            text: card.front.clone(),
                            target: Target::StudyCard {
                                deck: id,
                                card: card.id.0,
                            },
                        },
                        Cell::text(format::near_day(tx.lang, now, card.schedule.due)),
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
            Cell::Open {
                text: tx.t("study.manage_deck"),
                target: Target::StudyDeckManage { deck: id },
            },
        ]],
    });
    Screen {
        module: Module::Apps,
        title: summary.deck.name.clone(),
        blocks,
    }
}

/// The menu of one deck (`Target::StudyDeckManage`), apart from its cards:
/// what removing it takes with it, asked first.
#[must_use]
pub fn deck_manage(tx: &Texts, summary: &DeckSummary) -> Screen {
    let id = summary.deck.id.0;
    let blocks = vec![
        Block::Hero {
            eyebrow: summary.deck.name.clone(),
            headline: tx.t("study.manage"),
            health: Health::Up,
            facts: vec![Fact {
                value: summary.cards.to_string(),
                label: tx.t("study.cards"),
            }],
        },
        Block::Table {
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
        },
        back_to_deck(tx, id),
    ];
    Screen {
        module: Module::Apps,
        title: summary.deck.name.clone(),
        blocks,
    }
}

/// One card (`Target::StudyCard`): its front and back, a form to change
/// them (its schedule kept) and removing it, asked first.
#[must_use]
pub fn card(tx: &Texts, summary: &DeckSummary, card: &Card) -> Screen {
    let deck = summary.deck.id.0;
    let id = card.id.0;
    let now = time::now_unix();
    let next = tx
        .t("study.next_due")
        .replace("{when}", &format::near_day(tx.lang, now, card.schedule.due));
    let blocks = vec![
        Block::Cards {
            title: String::new(),
            style: CardStyle::Feature,
            cards: vec![ui::Card {
                title: card.front.clone(),
                eyebrow: Some(summary.deck.name.clone()),
                subtitle: Some(next),
                lines: vec![card.back.clone()],
                ..ui::Card::default()
            }],
        },
        Block::Form {
            title: tx.t("study.edit_card"),
            note: None,
            command: Command::call("study_update_card", serde_json::json!({ "card": id }))
                .then(Target::StudyCard { deck, card: id }),
            fields: vec![
                Field {
                    required: true,
                    value: card.front.clone(),
                    ..Field::new("front", tx.t("study.col.front"), FieldKind::Text)
                },
                Field {
                    required: true,
                    value: card.back.clone(),
                    ..Field::new("back", tx.t("study.col.back"), FieldKind::Text)
                },
            ],
            submit: tx.t("shell.save"),
            error: None,
        },
        Block::Table {
            title: tx.t("study.manage_card"),
            note: None,
            columns: vec![
                Column::text(tx.t("study.col.front")),
                Column::text(String::new()),
            ],
            rows: vec![vec![
                Cell::text(card.front.clone()),
                Cell::Command {
                    label: tx.t("study.delete_card"),
                    command: Command::call("study_delete_card", serde_json::json!({ "card": id }))
                        .confirmed(tx.t("study.confirm_delete_card"))
                        .then(Target::StudyDeck { deck }),
                },
            ]],
        },
        back_to_deck(tx, deck),
    ];
    Screen {
        module: Module::Apps,
        title: card.front.clone(),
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
    let now = time::now_unix();
    let mut lines = Vec::new();
    if answer {
        lines.push(card.back.clone());
    }
    let mut blocks = vec![Block::Cards {
        title: String::new(),
        style: CardStyle::Feature,
        cards: vec![ui::Card {
            title: card.front.clone(),
            eyebrow: Some(deck.deck.name.clone()),
            subtitle: Some(tx.count("study.due", deck.due)),
            lines,
            ..ui::Card::default()
        }],
    }];
    if answer {
        let next = Target::StudyReview {
            deck: id,
            card: None,
        };
        let grade = |grade: Grade, key: &str| {
            let due = study::review(&card.schedule, grade, now).due;
            let when = format::near_day(tx.lang, now, due);
            Cell::Command {
                label: format!("{} · {when}", tx.t(key)),
                command: Command::call(
                    "study_review",
                    serde_json::json!({ "card": card.id.0, "grade": grade }),
                )
                .then(next.clone()),
            }
        };
        blocks.push(Block::Table {
            title: String::new(),
            note: Some(tx.t("study.grade_note")),
            columns: vec![Column::text(String::new()); 4],
            rows: vec![vec![
                grade(Grade::Again, "study.grade.again"),
                grade(Grade::Hard, "study.grade.hard"),
                grade(Grade::Good, "study.grade.good"),
                grade(Grade::Easy, "study.grade.easy"),
            ]],
        });
    } else {
        blocks.extend(tx.goes(
            tx.t("study.show_answer"),
            Target::StudyReview {
                deck: id,
                card: Some(card.id.0),
            },
        ));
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
            columns: vec![Column::text(tx.t("study.col.front"))],
            rows: cards
                .iter()
                .map(|card| vec![Cell::text(card.front.clone())])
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
        assert_eq!(cards[0].footer.as_deref(), Some("Next review: today"));
        assert_eq!(
            cards[0].target,
            Some(Target::StudyReview {
                deck: 1,
                card: None
            })
        );
        assert_eq!(
            cards[0].action,
            Some(Action {
                label: "Manage deck".into(),
                url: "/study/decks/1".into(),
                target: Some(Target::StudyDeckManage { deck: 1 }),
            })
        );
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
            if headline == "Nothing to review until tomorrow"
                && (facts[0].value.as_str(), facts[0].label.as_str()) == ("3", "done today")));
        let Block::Cards { cards, .. } = &blocks[2] else {
            panic!("{blocks:?}");
        };
        assert_eq!(cards[0].subtitle.as_deref(), Some("0 cards to review"));
        assert_eq!(cards[0].footer.as_deref(), Some("Next review: tomorrow"));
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

    #[test]
    fn a_review_is_one_large_card_then_its_answer_and_four_grades() {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let deck = DeckSummary {
            deck: Deck {
                id: DeckId(1),
                owner: "ana".into(),
                name: "Spanish".into(),
                created: 0,
            },
            cards: 3,
            due: 2,
            new: 1,
            next_due: None,
            done: 0,
        };
        let card = Card {
            id: paapeos_core::study::CardId(7),
            deck: DeckId(1),
            front: "la llave".into(),
            back: "the key".into(),
            schedule: paapeos_core::study::Schedule::new(0),
        };
        let front = review(&tx, &deck, Some(&card), false);
        let Block::Cards {
            style,
            cards,
            title,
        } = &front.blocks[0]
        else {
            panic!("{:?}", front.blocks);
        };
        assert_eq!(
            (style, cards.len(), title.as_str()),
            (&CardStyle::Feature, 1, "")
        );
        let shown = &cards[0];
        assert_eq!(shown.title, "la llave");
        assert_eq!(shown.eyebrow.as_deref(), Some("Spanish"));
        assert_eq!(shown.subtitle.as_deref(), Some("2 cards to review"));
        assert!(shown.lines.is_empty());
        assert_eq!(front.blocks[1], Block::Main);
        let target = Target::StudyReview {
            deck: 1,
            card: Some(7),
        };
        assert!(
            matches!(&front.blocks[2], Block::Form { command: Command::Open { target: got }, submit, .. }
            if **got == target && submit == "Show the answer")
        );
        assert_eq!(front.blocks.len(), 3);

        let answer = review(&tx, &deck, Some(&card), true);
        let Block::Cards { style, cards, .. } = &answer.blocks[0] else {
            panic!("{:?}", answer.blocks);
        };
        assert_eq!(style, &CardStyle::Feature);
        assert_eq!(cards[0].title, "la llave");
        assert_eq!(cards[0].lines, vec!["the key".to_string()]);
        assert_eq!(cards[0].subtitle.as_deref(), Some("2 cards to review"));
        assert!(!answer.blocks.contains(&Block::Main));
        let Block::Table {
            columns,
            rows,
            note,
            ..
        } = &answer.blocks[1]
        else {
            panic!("{:?}", answer.blocks);
        };
        assert_eq!(columns.len(), 4);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].len(), 4);
        assert_eq!(note.as_deref(), Some(tx.t("study.grade_note").as_str()));
        for (cell, (key, grade)) in rows[0].iter().zip([
            ("study.grade.again", Grade::Again),
            ("study.grade.hard", Grade::Hard),
            ("study.grade.good", Grade::Good),
            ("study.grade.easy", Grade::Easy),
        ]) {
            let Cell::Command { label, command } = cell else {
                panic!("{cell:?}");
            };
            assert!(label.starts_with(&tx.t(key)), "{label}");
            assert!(label.contains("tomorrow"), "{label}");
            assert!(
                matches!(command, Command::Call { action, arguments, then, .. }
                if action == "study_review"
                    && arguments["card"] == serde_json::json!(7)
                    && arguments["grade"] == serde_json::json!(grade)
                    && then.as_deref() == Some(&Target::StudyReview { deck: 1, card: None }))
            );
        }
        let done = review(&tx, &deck, None, false);
        assert!(
            matches!(&done.blocks[0], Block::Notice { tone: Tone::Good, text, .. }
            if text == "Nothing left to review now.")
        );
    }

    #[test]
    fn a_card_opens_with_edit_and_remove_and_the_deck_is_removed_apart() {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let summary = DeckSummary {
            deck: Deck {
                id: DeckId(1),
                owner: "ana".into(),
                name: "Spanish".into(),
                created: 0,
            },
            cards: 1,
            due: 1,
            new: 1,
            next_due: None,
            done: 0,
        };
        let card = Card {
            id: paapeos_core::study::CardId(7),
            deck: DeckId(1),
            front: "la llave".into(),
            back: "the key".into(),
            schedule: paapeos_core::study::Schedule::new(0),
        };
        let deck_screen = deck(&tx, &summary, std::slice::from_ref(&card));
        let list = deck_screen
            .blocks
            .iter()
            .find_map(|block| match block {
                Block::Table { title, rows, .. } if title == "Cards" => Some(rows),
                _ => None,
            })
            .expect("the cards table");
        assert_eq!(
            list[0][0],
            Cell::Open {
                text: "la llave".into(),
                target: Target::StudyCard { deck: 1, card: 7 },
            }
        );
        // Removing the deck is in a menu of its own, not on the list.
        let rendered = serde_json::to_string(&deck_screen).unwrap();
        assert!(!rendered.contains("study_delete_deck"), "{rendered}");
        assert!(rendered.contains("\"kind\":\"study_deck_manage\""));

        let manage = deck_manage(&tx, &summary);
        let Block::Table { rows, .. } = &manage.blocks[1] else {
            panic!("{:?}", manage.blocks);
        };
        let Cell::Command { command, .. } = &rows[0][1] else {
            panic!("{:?}", rows);
        };
        assert!(
            matches!(command, Command::Call { action, confirm: Some(_), .. }
                if action == "study_delete_deck")
        );
        assert!(!manage
            .blocks
            .iter()
            .any(|block| matches!(block, Block::Cards { .. })));

        let card_screen = super::card(&tx, &summary, &card);
        let Block::Cards { cards, .. } = &card_screen.blocks[0] else {
            panic!("{:?}", card_screen.blocks);
        };
        assert_eq!(cards[0].title, "la llave");
        assert_eq!(cards[0].lines, vec!["the key".to_string()]);
        let Block::Form {
            command,
            fields,
            submit,
            ..
        } = &card_screen.blocks[1]
        else {
            panic!("{:?}", card_screen.blocks);
        };
        assert_eq!(submit, "Save");
        assert_eq!(
            (fields[0].value.as_str(), fields[1].value.as_str()),
            ("la llave", "the key")
        );
        assert!(
            matches!(command, Command::Call { action, arguments, then, .. }
            if action == "study_update_card"
                && arguments["card"] == serde_json::json!(7)
                && then.as_deref() == Some(&Target::StudyCard { deck: 1, card: 7 }))
        );
        let Block::Table { rows, .. } = &card_screen.blocks[2] else {
            panic!("{:?}", card_screen.blocks);
        };
        let Cell::Command { command, .. } = &rows[0][1] else {
            panic!("{:?}", rows);
        };
        assert!(matches!(
            command,
            Command::Call {
                action,
                confirm: Some(_),
                then: Some(then),
                ..
            } if action == "study_delete_card" && **then == Target::StudyDeck { deck: 1 }
        ));
    }
}
