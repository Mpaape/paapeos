//! The outbox as a screen (ADR 18, 32): whether anything needs a person
//! first, then a filter by state, then each delivery: when, on which
//! channel, its state and why it failed. Subjects are shown to operators
//! only, as the use case gives them; a dead or uncertain delivery has a
//! button that sends it again, for an operator, asked first.

use super::Texts;
use paapeos_core::api::comms::{OutboxEntry, OutboxList};
use paapeos_core::comms::{DeliveryState, Outcome};
use paapeos_core::model::{time, Health, Module};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{Block, Cell, Column, Command, Fact, Screen, Target};

/// What to add to the configuration to send anything.
pub const COMMS_HINT: &str = "[comms]\nenabled = true\n\n[comms.channels.centre]\nadapter = \"centre\"\n\n[[comms.routes]]\nchannels = [\"centre\"]";

/// The states a person filters by, in the order the filter shows them.
pub const FILTERS: [DeliveryState; 5] = [
    DeliveryState::Dead,
    DeliveryState::Uncertain,
    DeliveryState::Pending,
    DeliveryState::Batched,
    DeliveryState::Delivered,
];

fn health(state: DeliveryState) -> Health {
    match state {
        DeliveryState::Delivered | DeliveryState::Merged => Health::Up,
        DeliveryState::Dead => Health::Down,
        DeliveryState::Uncertain => Health::Degraded,
        _ => Health::Unknown,
    }
}

fn state_label(tx: &Texts, state: DeliveryState) -> String {
    tx.t(&format!("outbox.state.{}", state.slug()))
}

/// Why it did not go, when it did not: the reason in words, and what the
/// far end said.
fn why(tx: &Texts, entry: &OutboxEntry) -> Cell {
    match &entry.delivery.last {
        Some(outcome @ (Outcome::Deferred { .. } | Outcome::Failed { .. }))
            if entry.delivery.state != DeliveryState::Delivered =>
        {
            let reason = outcome
                .reason()
                .map(|reason| tx.t(&format!("outbox.reason.{}", reason.slug())))
                .unwrap_or_default();
            let detail = outcome.detail();
            Cell::text(if detail.is_empty() {
                reason
            } else {
                format!("{reason}: {detail}")
            })
        }
        _ => Cell::Empty,
    }
}

/// The button that sends `entry` again, for an operator; asked first, and
/// said plainly when it may arrive twice.
fn retry(tx: &Texts, entry: &OutboxEntry) -> Cell {
    let id = entry.delivery.id.0;
    let question = if entry.delivery.state == DeliveryState::Uncertain {
        tx.t("outbox.confirm_uncertain")
    } else {
        tx.t("outbox.confirm_dead")
    };
    Cell::Command {
        label: tx.t("outbox.retry"),
        command: Command::call("comms_retry", serde_json::json!({ "id": id }))
            .confirmed(question.replace("{id}", &id.to_string()))
            .then(Target::Outbox { state: None }),
    }
}

/// The outbox, newest first, filtered by `state` when given; `operator`
/// puts the buttons that send again on what may be sent again.
#[must_use]
pub fn outbox(
    tx: &Texts,
    list: &OutboxList,
    state: Option<DeliveryState>,
    operator: bool,
) -> Screen {
    let title = tx.t("outbox.title");
    let screen = |blocks| Screen {
        module: Module::Services,
        title: title.clone(),
        blocks,
    };
    if !list.enabled {
        return screen(vec![tx.not_configured(title.clone(), COMMS_HINT.into())]);
    }
    let count = |wanted: &[DeliveryState]| {
        list.entries
            .iter()
            .filter(|entry| wanted.contains(&entry.delivery.state))
            .count() as u64
    };
    let needs = count(&[DeliveryState::Dead, DeliveryState::Uncertain]);
    let waiting = count(&[
        DeliveryState::Pending,
        DeliveryState::Batched,
        DeliveryState::Sending,
    ]);
    let mut blocks = vec![Block::Hero {
        eyebrow: title.clone(),
        headline: if needs > 0 {
            tx.count("outbox.needs_you", needs)
        } else if list.entries.is_empty() {
            tx.t("outbox.empty")
        } else {
            tx.t("outbox.calm")
        },
        health: if needs > 0 {
            Health::Degraded
        } else {
            Health::Up
        },
        facts: vec![
            Fact {
                value: waiting.to_string(),
                label: tx.t("outbox.waiting"),
            },
            Fact {
                value: count(&[DeliveryState::Delivered]).to_string(),
                label: tx.t("outbox.delivered"),
            },
        ],
    }];
    // The filter: every state a person asks about, the current one as text.
    let mut filter = vec![match state {
        None => Cell::text(tx.t("outbox.all")),
        Some(_) => Cell::Open {
            text: tx.t("outbox.all"),
            target: Target::Outbox { state: None },
        },
    }];
    for each in FILTERS {
        let label = state_label(tx, each);
        filter.push(if state == Some(each) {
            Cell::text(label)
        } else {
            Cell::Open {
                text: label,
                target: Target::Outbox {
                    state: Some(each.slug().to_string()),
                },
            }
        });
    }
    blocks.push(Block::Table {
        title: tx.t("outbox.show"),
        note: None,
        columns: std::iter::repeat_n(Column::text(String::new()), filter.len()).collect(),
        rows: vec![filter],
    });
    if list.entries.is_empty() {
        blocks.push(tx.empty(tx.t("outbox.deliveries")));
        return screen(blocks);
    }
    let subjects = list
        .entries
        .iter()
        .any(|entry| entry.summary.as_ref().is_some_and(|s| s.subject.is_some()));
    let mut columns = vec![
        Column::text(tx.t("outbox.col.when")),
        Column::text(tx.t("outbox.col.channel")),
    ];
    if subjects {
        columns.push(Column::text(tx.t("outbox.col.subject")));
    }
    columns.extend([
        Column::text(tx.t("outbox.col.state")),
        Column::text(tx.t("outbox.col.why")),
    ]);
    if operator {
        columns.push(Column::text(String::new()));
    }
    let rows = list
        .entries
        .iter()
        .map(|entry| {
            let delivery = &entry.delivery;
            let mut row = vec![
                Cell::text(format::timestamp(&time::rfc3339(delivery.updated_at))),
                Cell::text(delivery.channel.clone()),
            ];
            if subjects {
                row.push(Cell::optional(
                    entry
                        .summary
                        .as_ref()
                        .and_then(|summary| summary.subject.as_deref()),
                ));
            }
            row.push(Cell::Status {
                health: health(delivery.state),
                label: state_label(tx, delivery.state),
            });
            row.push(why(tx, entry));
            if operator {
                row.push(if delivery.state.may_retry() {
                    retry(tx, entry)
                } else {
                    Cell::Empty
                });
            }
            row
        })
        .collect();
    blocks.push(Block::Table {
        title: tx.t("outbox.deliveries"),
        note: Some(tx.t("outbox.note")),
        columns,
        rows,
    });
    screen(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::api::comms::MessageSummary;
    use paapeos_core::comms::{
        Delivery, DeliveryId, MessageId, MessageKind, Priority, Reason, Recipient,
    };
    use paapeos_core::presentation::i18n::{I18n, Lang};

    fn entry(id: u64, state: DeliveryState, subject: Option<&str>) -> OutboxEntry {
        OutboxEntry {
            delivery: Delivery {
                id: DeliveryId(id),
                message: MessageId(id),
                channel: "mail".into(),
                address: "ana@example.org".into(),
                state,
                attempts: 1,
                due_at: 0,
                created_at: 0,
                updated_at: 0,
                last: (state == DeliveryState::Dead)
                    .then(|| Outcome::failed(Reason::RecipientRejected, "550 no such user")),
                merged_into: None,
                version: 1,
            },
            summary: Some(MessageSummary {
                kind: MessageKind::Alert,
                priority: Priority::High,
                recipient: Recipient::User("ana".into()),
                subject: subject.map(str::to_string),
                source: "operator".into(),
            }),
        }
    }

    fn texts(i18n: &I18n) -> Texts<'_> {
        Texts {
            i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        }
    }

    fn table<'a>(screen: &'a Screen, title: &str) -> &'a Block {
        screen
            .blocks
            .iter()
            .find(|block| matches!(block, Block::Table { title: t, .. } if t == title))
            .unwrap()
    }

    #[test]
    fn what_needs_a_person_comes_first_and_only_an_operator_sends_again() {
        let i18n = I18n::load().unwrap();
        let tx = texts(&i18n);
        let list = OutboxList {
            enabled: true,
            entries: vec![
                entry(3, DeliveryState::Dead, Some("Disk full")),
                entry(2, DeliveryState::Uncertain, Some("Disk full")),
                entry(1, DeliveryState::Delivered, Some("Disk full")),
            ],
            next: None,
        };
        let screen = outbox(&tx, &list, None, true);
        assert!(
            matches!(&screen.blocks[0], Block::Hero { headline, .. } if headline == "2 need action")
        );
        let Block::Table { rows, columns, .. } = table(&screen, "Deliveries") else {
            panic!("a table")
        };
        assert_eq!(columns.len(), 6);
        assert!(matches!(&rows[0][4], Cell::Text { text } if text.contains("550 no such user")));
        let Cell::Command { command, .. } = &rows[1][5] else {
            panic!("a button on the uncertain one")
        };
        let Command::Call {
            action, confirm, ..
        } = command
        else {
            panic!("a call")
        };
        assert_eq!(action, "comms_retry");
        assert!(confirm.as_deref().unwrap().contains("twice"));
        assert!(matches!(rows[2][5], Cell::Empty));

        // A viewer is given no subject by the use case, and no button.
        let viewer = OutboxList {
            entries: list
                .entries
                .iter()
                .map(|e| OutboxEntry {
                    summary: e
                        .summary
                        .clone()
                        .map(|s| MessageSummary { subject: None, ..s }),
                    ..e.clone()
                })
                .collect(),
            ..list.clone()
        };
        let screen = outbox(&tx, &viewer, Some(DeliveryState::Dead), false);
        let Block::Table { columns, rows, .. } = table(&screen, "Deliveries") else {
            panic!("a table")
        };
        assert_eq!(columns.len(), 4);
        assert!(!serde_json::to_string(&screen)
            .unwrap()
            .contains("Disk full"));
        assert!(rows
            .iter()
            .flatten()
            .all(|cell| !matches!(cell, Cell::Command { .. })));
        // The filter shows the current state as text, the others as places.
        let Block::Table { rows, .. } = table(&screen, "Show") else {
            panic!("the filter")
        };
        assert!(matches!(&rows[0][1], Cell::Text { .. }));
        assert!(matches!(&rows[0][0], Cell::Open { .. }));
    }

    #[test]
    fn an_outbox_that_is_off_says_how_to_turn_it_on() {
        let i18n = I18n::load().unwrap();
        let off = OutboxList {
            enabled: false,
            entries: Vec::new(),
            next: None,
        };
        let screen = outbox(&texts(&i18n), &off, None, true);
        assert!(
            matches!(&screen.blocks[0], Block::Notice { code: Some(code), .. } if code.contains("[comms]"))
        );
    }
}
