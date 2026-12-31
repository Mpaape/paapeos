//! Settings → Communications (ADR 18, 30): what the reader is told of, and
//! for each kind of message a switch for each channel; a route with a
//! priority or a digest opens its form, and each channel has its test.
//! Channels and their credentials stay in the configuration file, and none
//! is shown here.

use super::{
    asking, button, call, changed_here, header, may_change, open, screen, test_or_save, Basis,
    Texts,
};
use crate::actions::catalog::{
    COMMS_TEST, SETTINGS_ROUTE, SETTINGS_ROUTE_REMOVE, SETTINGS_ROUTE_SWITCH,
};
use crate::screens::comms::COMMS_HINT;
use paapeos_core::comms::{carried_from, CommsSettings, MessageKind, Priority, Route};
use paapeos_core::model::Module;
use paapeos_core::presentation::ui::{
    Block, Card, CardCommand, CardStyle, Cell, Choice, Column, Command, Field, FieldKind, Screen,
    Target, Tone,
};
use paapeos_core::settings::SettingsPart;
use serde_json::json;

const KINDS: [MessageKind; 4] = [
    MessageKind::Alert,
    MessageKind::Notice,
    MessageKind::Transactional,
    MessageKind::Digest,
];

const PRIORITIES: [Priority; 4] = [
    Priority::Low,
    Priority::Normal,
    Priority::High,
    Priority::Urgent,
];

fn priority_text(tx: &Texts<'_>, priority: Priority) -> String {
    tx.t(&format!("settings.comms.priority.{}", priority.slug()))
}

fn kind_slugs(kinds: &[MessageKind]) -> Vec<&'static str> {
    kinds.iter().map(|kind| kind.slug()).collect()
}

/// The fields of a route's form, filled with `route`. The channels of the
/// file are the choices: a new route starts with every one of them.
fn fields(tx: &Texts<'_>, settings: &CommsSettings, route: Option<&Route>) -> Vec<Field> {
    let configured: Vec<&str> = settings.channels.keys().map(String::as_str).collect();
    let kinds = route.map(|route| kind_slugs(&route.kinds).join("\n"));
    let channels = route.map_or_else(|| configured.join("\n"), |r| r.channels.join("\n"));
    let every_kind = kind_slugs(&KINDS).join(", ");
    vec![
        Field {
            value: kinds.unwrap_or_default(),
            hint: Some(
                tx.t("settings.comms.kinds_hint")
                    .replace("{kinds}", &every_kind),
            ),
            ..Field::new("kinds", tx.t("settings.comms.kinds"), FieldKind::Lines)
        },
        Field {
            value: route
                .map_or(Priority::Low, |route| route.min_priority)
                .slug()
                .to_string(),
            ..Field::new(
                "min_priority",
                tx.t("settings.comms.min_priority"),
                FieldKind::Choice {
                    options: PRIORITIES
                        .into_iter()
                        .map(|p| Choice::new(p.slug(), priority_text(tx, p)))
                        .collect(),
                },
            )
        },
        Field {
            required: true,
            value: channels,
            hint: Some(
                tx.t("settings.comms.channels_hint")
                    .replace("{channels}", &configured.join(", ")),
            ),
            ..Field::new(
                "channels",
                tx.t("settings.comms.channels"),
                FieldKind::Lines,
            )
        },
        Field {
            value: route.is_some_and(|route| route.digest).to_string(),
            ..Field::new(
                "digest",
                tx.t("settings.comms.digest"),
                FieldKind::Choice {
                    options: vec![
                        Choice::new("false", tx.t("settings.comms.at_once")),
                        Choice::new("true", tx.t("settings.comms.in_digest")),
                    ],
                },
            )
        },
        test_or_save(tx),
    ]
}

fn remove(tx: &Texts<'_>, version: u64, number: usize) -> Cell {
    button(
        tx.t("settings.remove"),
        asking(
            tx,
            "settings.comms.ask_remove",
            &number.to_string(),
            call(SETTINGS_ROUTE_REMOVE, version, json!({ "index": number })),
        ),
    )
}

fn routes(tx: &Texts<'_>, basis: &Basis<'_>, settings: &CommsSettings) -> Block {
    if settings.routes.is_empty() {
        return tx.note(
            tx.t("settings.comms.routes"),
            Tone::Empty,
            "settings.comms.no_routes",
        );
    }
    let may = may_change(tx, basis);
    let rows = settings
        .routes
        .iter()
        .zip(1..)
        .map(|(route, number): (&Route, usize)| {
            let name = number.to_string();
            let mut row = vec![
                if may {
                    open(name.clone(), SettingsPart::Comms, Some(&name))
                } else {
                    Cell::text(name)
                },
                Cell::text(if route.kinds.is_empty() {
                    tx.t("settings.comms.every_kind")
                } else {
                    kind_slugs(&route.kinds).join(", ")
                }),
                Cell::text(priority_text(tx, route.min_priority)),
                Cell::Tags {
                    tags: route.channels.clone(),
                },
                Cell::text(tx.t(if route.digest {
                    "settings.comms.in_digest"
                } else {
                    "settings.comms.at_once"
                })),
            ];
            if may {
                row.push(remove(tx, basis.current.version, number));
            }
            row
        })
        .collect();
    let mut columns = vec![
        Column::text(tx.t("settings.comms.route")),
        Column::text(tx.t("settings.comms.kinds")),
        Column::text(tx.t("settings.comms.min_priority")),
        Column::text(tx.t("settings.comms.channels")),
        Column::text(tx.t("settings.comms.digest")),
    ];
    if may {
        columns.push(Column::text(String::new()));
    }
    Block::Table {
        title: tx.t("settings.comms.routes"),
        note: Some(tx.t("settings.comms.routes_note")),
        columns,
        rows,
    }
}

/// A channel as people call it: what delivers it, and its name in the file
/// when another channel is delivered the same way.
fn channel_name(tx: &Texts<'_>, settings: &CommsSettings, name: &str) -> String {
    let adapter = settings
        .channels
        .get(name)
        .map_or(name, |channel| channel.adapter.as_str());
    let word = tx.known("settings.comms.adapter", adapter);
    let alike = settings
        .channels
        .values()
        .filter(|channel| channel.adapter == adapter)
        .count();
    if alike < 2 || word.eq_ignore_ascii_case(name) || adapter == name {
        word
    } else {
        format!("{word} · {name}")
    }
}

/// The kinds of message a route takes, in words.
fn kinds_text(tx: &Texts<'_>, route: &Route) -> String {
    if route.kinds.is_empty() {
        return tx.t("settings.comms.every_kind");
    }
    let names: Vec<String> = route
        .kinds
        .iter()
        .map(|kind| tx.t(&format!("settings.comms.kind.{}", kind.slug())))
        .collect();
    names.join(", ")
}

/// For one kind of message, a switch for each channel: where it goes.
fn switches(tx: &Texts<'_>, basis: &Basis<'_>, settings: &CommsSettings) -> Vec<Block> {
    let may = may_change(tx, basis);
    let mut blocks = Vec::new();
    for kind in KINDS {
        let title = tx.t(&format!("settings.comms.kind.{}", kind.slug()));
        let about = tx.t(&format!("settings.comms.kind_about.{}", kind.slug()));
        let carried: Vec<(&String, Priority)> = settings
            .channels
            .keys()
            .filter_map(|name| Some((name, carried_from(&settings.routes, kind, name)?)))
            .collect();
        // What only reaches a channel from some priority says so.
        let partly: Vec<String> = carried
            .iter()
            .filter(|(_, from)| *from > Priority::Low)
            .map(|(name, from)| {
                tx.t("settings.comms.from_priority")
                    .replace("{channel}", &channel_name(tx, settings, name))
                    .replace("{priority}", &priority_text(tx, *from))
            })
            .collect();
        if may {
            let on: Vec<&str> = carried.iter().map(|(name, _)| name.as_str()).collect();
            blocks.push(Block::Switches);
            blocks.push(Block::Form {
                title,
                note: Some(about),
                command: call(
                    SETTINGS_ROUTE_SWITCH,
                    basis.current.version,
                    json!({ "kind": kind.slug() }),
                )
                .then(super::place(SettingsPart::Comms, None)),
                fields: vec![Field {
                    value: on.join(","),
                    hint: (!partly.is_empty()).then(|| partly.join(" ")),
                    ..Field::new(
                        "channels",
                        tx.t("settings.comms.where"),
                        FieldKind::Many {
                            options: settings
                                .channels
                                .keys()
                                .map(|name| Choice::new(name, channel_name(tx, settings, name)))
                                .collect(),
                        },
                    )
                }],
                submit: tx.t("shell.save"),
                error: None,
            });
        } else {
            let names: Vec<String> = carried
                .iter()
                .map(|(name, _)| channel_name(tx, settings, name))
                .collect();
            blocks.push(Block::Cards {
                title,
                style: CardStyle::Row,
                cards: vec![Card {
                    title: about,
                    value: Some(if names.is_empty() {
                        tx.t("settings.comms.nowhere")
                    } else {
                        names.join(", ")
                    }),
                    lines: partly,
                    ..Card::default()
                }],
            });
        }
    }
    blocks
}

/// The routes switches do not say whole: those from a priority, and those
/// collected into the digest. Each opens its form.
fn finer(tx: &Texts<'_>, basis: &Basis<'_>, settings: &CommsSettings) -> Option<Block> {
    let may = may_change(tx, basis);
    let cards: Vec<Card> = settings
        .routes
        .iter()
        .zip(1..)
        .filter(|(route, _)| route.min_priority > Priority::Low || route.digest)
        .map(|(route, number): (&Route, usize)| {
            let channels: Vec<String> = route
                .channels
                .iter()
                .map(|name| channel_name(tx, settings, name))
                .collect();
            let mut said = vec![tx
                .t("settings.comms.from")
                .replace("{priority}", &priority_text(tx, route.min_priority))];
            if route.digest {
                said.push(tx.t("settings.comms.in_digest"));
            }
            Card {
                title: kinds_text(tx, route),
                subtitle: Some(said.join(" · ")),
                value: Some(channels.join(", ")),
                target: may.then(|| super::place(SettingsPart::Comms, Some(&number.to_string()))),
                ..Card::default()
            }
        })
        .collect();
    (!cards.is_empty()).then(|| Block::Cards {
        title: tx.t("settings.comms.finer"),
        style: CardStyle::Row,
        cards,
    })
}

/// The channels of the file, each with a test for an operator, and the way
/// to the outbox.
fn channels(tx: &Texts<'_>, settings: &CommsSettings) -> Block {
    let tests = tx.caller.is_some_and(|caller| caller.role.may_act());
    let mut cards: Vec<Card> = settings
        .channels
        .keys()
        .map(|name| Card {
            title: channel_name(tx, settings, name),
            icon: Some("messages".into()),
            command: tests.then(|| CardCommand {
                label: tx.t("settings.comms.test"),
                command: Command::call(COMMS_TEST, json!({ "channel": name })),
            }),
            ..Card::default()
        })
        .collect();
    cards.push(Card {
        title: tx.t("outbox.title"),
        icon: Some("history".into()),
        subtitle: Some(tx.t("settings.comms.outbox_about")),
        target: Some(Target::Outbox { state: None }),
        ..Card::default()
    });
    Block::Cards {
        title: tx.t("settings.comms.configured"),
        style: CardStyle::Row,
        cards,
    }
}

/// The Communications part: `told` is what the reader chooses to be told of
/// ([`crate::screens::notifications::choices`]); `settings` is what runs,
/// `None` when `[comms]` is off.
#[must_use]
pub fn comms(
    tx: &Texts<'_>,
    basis: &Basis<'_>,
    settings: Option<&CommsSettings>,
    told: Vec<Block>,
) -> Screen {
    let mut blocks = header(tx, basis);
    blocks.extend(told);
    let Some(settings) = settings else {
        blocks.push(tx.not_configured(String::new(), COMMS_HINT.into()));
        return screen(tx, Module::Overview, Some(SettingsPart::Comms), blocks);
    };
    if settings.channels.is_empty() {
        blocks.push(tx.note(
            tx.t("settings.comms.configured"),
            Tone::Empty,
            "settings.comms.no_channels",
        ));
    } else {
        blocks.extend(switches(tx, basis, settings));
        blocks.extend(finer(tx, basis, settings));
    }
    blocks.push(channels(tx, settings));
    blocks.extend(changed_here(tx, basis, &["comms."]));
    screen(tx, Module::Overview, Some(SettingsPart::Comms), blocks)
}

/// One route, counted from 1: its form, and the button that removes it.
#[must_use]
pub fn comms_route(
    tx: &Texts<'_>,
    basis: &Basis<'_>,
    settings: &CommsSettings,
    number: usize,
    route: &Route,
) -> Screen {
    let mut blocks = header(tx, basis);
    let title = tx
        .t("settings.comms.route_number")
        .replace("{number}", &number.to_string());
    if may_change(tx, basis) {
        let version = basis.current.version;
        blocks.push(Block::Form {
            title,
            note: Some(tx.t("settings.comms.change_note")),
            command: call(SETTINGS_ROUTE, version, json!({ "index": number })),
            fields: fields(tx, settings, Some(route)),
            submit: tx.t("shell.save"),
            error: None,
        });
        blocks.push(Block::Table {
            title: tx.t("settings.actions"),
            note: None,
            columns: vec![Column::text(String::new())],
            rows: vec![vec![remove(tx, version, number)]],
        });
    } else {
        // Without a form there is only what the list says.
        blocks.push(routes(tx, basis, settings));
    }
    screen(tx, Module::Overview, Some(SettingsPart::Comms), blocks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::model::{Principal, Role};
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use paapeos_core::settings::Version;

    fn text(role: Role, settings: Option<&CommsSettings>) -> String {
        shown(role, |tx, basis| comms(tx, basis, settings, Vec::new()))
    }

    fn one_route(role: Role, settings: &CommsSettings) -> String {
        shown(role, |tx, basis| {
            comms_route(tx, basis, settings, 1, &settings.routes[0])
        })
    }

    fn shown(role: Role, screen: impl Fn(&Texts<'_>, &Basis<'_>) -> Screen) -> String {
        let i18n = I18n::load().unwrap();
        let caller = Principal {
            name: "someone".into(),
            role,
        };
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "Lab",
            adapters: &[],
            caller: Some(&caller),
            asker: &paapeos_core::people::NOBODY,
        };
        let file = toml::Table::new();
        let current = Version {
            version: 4,
            ..Version::empty()
        };
        let basis = Basis {
            file: &file,
            merged: &file,
            current: &current,
            ignored: None,
            enabled: true,
            left_out: &[],
            named: &[],
        };
        serde_json::to_string(&screen(&tx, &basis)).unwrap()
    }

    fn house() -> CommsSettings {
        toml::from_str(
            "enabled = true\n[channels.mail]\nadapter = \"smtp\"\npassword_file = \"/run/x\"\n[[routes]]\nchannels = [\"mail\"]",
        )
        .unwrap()
    }

    #[test]
    fn an_operator_changes_routes_and_tests_channels() {
        let screen = text(Role::Operator, Some(&house()));
        for wanted in [SETTINGS_ROUTE_SWITCH, COMMS_TEST, "outbox"] {
            assert!(screen.contains(wanted), "{wanted}: {screen}");
        }
        // Each kind has its switches, and the route of the file is on for all.
        assert_eq!(screen.matches("\"type\":\"switches\"").count(), 4);
        assert_eq!(screen.matches("\"name\":\"channels\"").count(), 4);
        assert!(screen.contains("\"label\":\"E-mail\""), "{screen}");
        // Two channels delivered the same way are told apart by their names.
        let mut two = house();
        let mail = two.channels["mail"].clone();
        two.channels.insert("office".into(), mail);
        let both = text(Role::Operator, Some(&two));
        for wanted in ["E-mail · mail", "E-mail · office"] {
            assert!(both.contains(wanted), "{wanted}: {both}");
        }
        // No word of the configuration is among what a person reads.
        for inner in ["Route", "One per line"] {
            assert!(!screen.contains(inner), "{inner}: {screen}");
        }
        // A route opened still has its whole form.
        let route = one_route(Role::Operator, &house());
        for wanted in [SETTINGS_ROUTE, SETTINGS_ROUTE_REMOVE] {
            assert!(route.contains(wanted), "{wanted}: {route}");
        }
        assert!(screen.contains("\"version\":4"), "{screen}");
        assert!(!screen.contains("password_file"), "{screen}");
    }

    #[test]
    fn a_viewer_only_reads_and_off_says_how_to_turn_on() {
        let screen = text(Role::Viewer, Some(&house()));
        assert!(!screen.contains("\"type\":\"command\""), "{screen}");
        assert!(!screen.contains(SETTINGS_ROUTE), "{screen}");
        let off = text(Role::Operator, None);
        assert!(off.contains("[comms]"), "{off}");
    }
}
