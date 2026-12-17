//! A person's messages as screens (ADR 26): how much is unread first, then
//! each inbox's conversations; one conversation's newest messages.
//!
//! Built only for the person whose inbox it is: the use case gives nobody
//! else the data.

use super::Texts;
use paapeos_core::messages::{Conversation, Message, MessageKind, MessagesView, Thread};
use paapeos_core::model::{Health, Module};
use paapeos_core::presentation::ui::{
    Block, Cell, Column, Command, Fact, Field, FieldKind, Screen, Target, Tone,
};
use paapeos_core::Section;

/// What to add to the configuration for an inbox; `person` is the name of
/// whoever reads it.
#[must_use]
pub fn messages_hint(person: &str) -> String {
    format!(
        "[[services]]\nid = \"matrix-{slug}\"\nadapter = \"matrix\"\nurl = \"https://matrix.example.org\"\ntoken_file = \"/run/secrets/paapeos/matrix-{slug}\"\n[services.options]\nperson = \"{person}\"",
        slug = person
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase(),
        person = person.escape_default(),
    )
}

/// One line of a message: its text, or what it is when it has none.
fn message_text(tx: &Texts, message: &Message) -> String {
    match (message.kind, &message.text) {
        (MessageKind::Text, Some(text)) => text.clone(),
        (MessageKind::Encrypted, _) => tx.t("messages.encrypted_message"),
        _ => tx.t("messages.other_message"),
    }
}

fn preview(tx: &Texts, conversation: &Conversation) -> Cell {
    if conversation.encrypted {
        return Cell::Warning {
            text: tx.t("messages.encrypted_room"),
        };
    }
    match &conversation.last {
        Some(last) => {
            let text: String = message_text(tx, last).chars().take(80).collect();
            let from = if last.own {
                tx.t("messages.you")
            } else {
                last.sender.clone()
            };
            Cell::text(format!("{from}: {text}"))
        }
        None => Cell::Empty,
    }
}

/// The caller's messages, without the screen around them: for the section
/// they are placed in.
#[must_use]
pub fn messages_blocks(tx: &Texts, view: &MessagesView) -> Vec<Block> {
    let title = tx.t("messages.title");
    let Some(person) = &view.person else {
        return vec![Block::Notice {
            title,
            tone: Tone::NotConfigured,
            text: tx.t("messages.sign_in"),
            detail: None,
            code: None,
        }];
    };
    if view.inboxes.is_empty() {
        // Whoever runs the lab sees what to add; anyone else, that their
        // inbox is not linked yet (ADR 31): never somebody else's.
        if tx.caller.is_none_or(|caller| caller.role.may_act()) {
            return vec![tx.not_configured(title, messages_hint(person))];
        }
        return vec![Block::Notice {
            title,
            tone: Tone::Empty,
            text: tx.t("messages.none_yours"),
            detail: Some(tx.t("messages.none_yours_hint")),
            code: None,
        }];
    }
    let ready: Vec<&Conversation> = view
        .inboxes
        .iter()
        .filter_map(|entry| match &entry.inbox {
            Section::Ready(inbox) => Some(inbox.conversations.iter()),
            _ => None,
        })
        .flatten()
        .collect();
    let unread: u64 = ready.iter().map(|c| c.unread).sum();
    let waiting = ready.iter().filter(|c| c.unread > 0).count();
    let mut blocks = vec![Block::Hero {
        eyebrow: title,
        headline: if unread == 0 {
            tx.t("messages.all_read")
        } else {
            tx.count("messages.unread", unread)
        },
        health: Health::Up,
        facts: vec![
            Fact {
                value: waiting.to_string(),
                label: tx.t("messages.waiting"),
            },
            Fact {
                value: ready.len().to_string(),
                label: tx.t("messages.conversations"),
            },
        ],
    }];
    for entry in &view.inboxes {
        match &entry.inbox {
            Section::Ready(inbox) if inbox.conversations.is_empty() => {
                blocks.push(tx.empty(entry.name.clone()));
            }
            Section::Ready(inbox) => blocks.push(Block::Table {
                title: entry.name.clone(),
                note: Some(tx.t("messages.note").replace("{inbox}", &entry.id)),
                columns: vec![
                    Column::text(tx.t("messages.col.conversation")),
                    Column::number(tx.t("messages.col.unread")),
                    Column::text(tx.t("messages.col.last")),
                    Column::text(tx.t("messages.col.id")),
                ],
                rows: inbox
                    .conversations
                    .iter()
                    .map(|conversation| {
                        vec![
                            Cell::Open {
                                text: conversation.name.clone(),
                                target: Target::Conversation {
                                    inbox: entry.id.clone(),
                                    conversation: conversation.id.clone(),
                                },
                            },
                            Cell::text(conversation.unread.to_string()),
                            preview(tx, conversation),
                            Cell::code(conversation.id.clone()),
                        ]
                    })
                    .collect(),
            }),
            Section::NotConfigured => {}
            Section::Failed(failure) => blocks.push(tx.failed(entry.name.clone(), failure)),
        }
    }
    blocks
}

/// The caller's messages as a screen (`GET /api/v1/messages/ui`).
#[must_use]
pub fn messages(tx: &Texts, view: &MessagesView) -> Screen {
    Screen {
        module: Module::Apps,
        title: tx.t("messages.title"),
        blocks: messages_blocks(tx, view),
    }
}

/// One conversation of the inbox `inbox` as a place (ADR 32): its newest
/// messages, a button that marks it read when something is unread, and a
/// reply, unless it is encrypted (paapeOS does not write into a room its
/// members expect to be encrypted).
#[must_use]
pub fn conversation(tx: &Texts, inbox: &str, held: &Thread) -> Screen {
    let mut screen = thread(tx, held);
    let id = &held.conversation.id;
    let here = Target::Conversation {
        inbox: inbox.to_string(),
        conversation: id.clone(),
    };
    if held.conversation.unread > 0 {
        screen.blocks.push(Block::Table {
            title: String::new(),
            note: None,
            columns: vec![
                Column::number(tx.t("messages.col.unread")),
                Column::text(String::new()),
            ],
            rows: vec![vec![
                Cell::text(held.conversation.unread.to_string()),
                Cell::Command {
                    label: tx.t("messages.mark_read"),
                    command: Command::call(
                        "messages_read",
                        serde_json::json!({ "inbox": inbox, "conversation": id }),
                    )
                    .then(here.clone()),
                },
            ]],
        });
    }
    if !held.conversation.encrypted {
        screen.blocks.push(Block::Form {
            title: tx.t("messages.reply"),
            note: Some(tx.t("messages.reply_note")),
            command: Command::call(
                "messages_reply",
                serde_json::json!({ "inbox": inbox, "conversation": id }),
            )
            .then(here),
            fields: vec![Field {
                required: true,
                ..Field::new("text", tx.t("messages.field.text"), FieldKind::Lines)
            }],
            submit: tx.t("messages.send"),
            error: None,
        });
    }
    screen
}

/// One conversation as a screen: its newest messages, oldest first, or
/// that it is encrypted.
#[must_use]
pub fn thread(tx: &Texts, thread: &Thread) -> Screen {
    let conversation = &thread.conversation;
    let blocks = if conversation.encrypted {
        vec![Block::Notice {
            title: conversation.name.clone(),
            tone: Tone::NotConfigured,
            text: tx.t("messages.encrypted_room"),
            detail: Some(tx.t("messages.encrypted_detail")),
            code: None,
        }]
    } else if thread.messages.is_empty() {
        vec![tx.empty(conversation.name.clone())]
    } else {
        vec![Block::Table {
            title: conversation.name.clone(),
            note: None,
            columns: vec![
                Column::text(tx.t("messages.col.when")),
                Column::text(tx.t("messages.col.from")),
                Column::text(tx.t("messages.col.text")),
            ],
            rows: thread
                .messages
                .iter()
                .map(|message| {
                    vec![
                        Cell::optional(message.at.as_deref()),
                        Cell::text(if message.own {
                            tx.t("messages.you")
                        } else {
                            message.sender.clone()
                        }),
                        Cell::text(message_text(tx, message)),
                    ]
                })
                .collect(),
        }]
    };
    Screen {
        module: Module::Apps,
        title: conversation.name.clone(),
        blocks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::messages::{Inbox, InboxEntry};
    use paapeos_core::presentation::i18n::{I18n, Lang};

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

    #[test]
    fn anonymous_readers_are_asked_to_sign_in_and_others_get_a_hint() {
        let i18n = I18n::load().unwrap();
        let tx = texts(&i18n);
        let anonymous = messages_blocks(
            &tx,
            &MessagesView {
                person: None,
                inboxes: Vec::new(),
            },
        );
        assert!(matches!(&anonymous[0], Block::Notice { code: None, .. }));
        let unconfigured = messages_blocks(
            &tx,
            &MessagesView {
                person: Some("ana".into()),
                inboxes: Vec::new(),
            },
        );
        assert!(
            matches!(&unconfigured[0], Block::Notice { code: Some(code), .. } if code.contains("person = \"ana\""))
        );
    }

    #[test]
    fn a_member_without_an_inbox_is_told_it_is_not_set_up_never_how() {
        let i18n = I18n::load().unwrap();
        let kid = paapeos_core::model::Principal {
            name: "kid".into(),
            role: paapeos_core::model::Role::Member,
        };
        let tx = Texts {
            caller: Some(&kid),
            ..texts(&i18n)
        };
        let blocks = messages_blocks(
            &tx,
            &MessagesView {
                person: Some("kid".into()),
                inboxes: Vec::new(),
            },
        );
        assert!(
            matches!(&blocks[0], Block::Notice { code: None, tone: Tone::Empty, text, .. } if text.contains("not set up for you")),
            "{blocks:?}"
        );
    }

    #[test]
    fn an_encrypted_conversation_says_so() {
        let i18n = I18n::load().unwrap();
        let tx = texts(&i18n);
        let view = MessagesView {
            person: Some("ana".into()),
            inboxes: vec![InboxEntry {
                id: "m".into(),
                name: "Messages".into(),
                inbox: Section::Ready(Inbox {
                    conversations: vec![Conversation {
                        id: "!s:example.org".into(),
                        name: "Bo".into(),
                        unread: 1,
                        mentions: 0,
                        encrypted: true,
                        last: None,
                    }],
                }),
            }],
        };
        let blocks = messages_blocks(&tx, &view);
        let Block::Table { rows, .. } = &blocks[1] else {
            panic!("{blocks:?}");
        };
        assert!(matches!(&rows[0][2], Cell::Warning { .. }));
    }
}
