//! Settings → Communications (ADR 18, 30): one line per route, a route
//! opened shows its form, and a test of each channel. Channels and their
//! credentials stay in the configuration file, and none is shown here.

use super::{
    asking, button, call, changed_here, header, may_change, open, screen, test_or_save, Basis,
    Texts,
};
use crate::actions::catalog::{COMMS_TEST, SETTINGS_ROUTE, SETTINGS_ROUTE_REMOVE};
use crate::screens::comms::COMMS_HINT;
use paapeos_core::comms::{CommsSettings, MessageKind, Priority, Route};
use paapeos_core::model::Module;
use paapeos_core::presentation::ui::{
    Block, Cell, Choice, Column, Command, Field, FieldKind, Screen, Target, Tone,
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

/// The channels of the file, each with a test for an operator, and the way
/// to the outbox.
fn channels(tx: &Texts<'_>, settings: &CommsSettings) -> Block {
    let tests = tx.caller.is_some_and(|caller| caller.role.may_act());
    let line = |first: Cell, second: Cell| {
        if tests {
            vec![first, second]
        } else {
            vec![first]
        }
    };
    let mut rows: Vec<Vec<Cell>> = settings
        .channels
        .keys()
        .map(|name| {
            line(
                Cell::code(name.clone()),
                button(
                    tx.t("settings.comms.test"),
                    Command::call(COMMS_TEST, json!({ "channel": name })),
                ),
            )
        })
        .collect();
    rows.push(line(
        Cell::Open {
            text: tx.t("outbox.title"),
            target: Target::Outbox { state: None },
        },
        Cell::Empty,
    ));
    let columns = line(
        Cell::text(tx.t("settings.comms.channel")),
        Cell::text(String::new()),
    );
    Block::Table {
        title: tx.t("settings.comms.configured"),
        note: Some(tx.t("settings.comms.file_note")),
        columns: columns
            .into_iter()
            .map(|cell| match cell {
                Cell::Text { text } => Column::text(text),
                _ => Column::text(String::new()),
            })
            .collect(),
        rows,
    }
}

/// The Communications part; `settings` is what runs, `None` when `[comms]`
/// is off.
#[must_use]
pub fn comms(tx: &Texts<'_>, basis: &Basis<'_>, settings: Option<&CommsSettings>) -> Screen {
    let mut blocks = header(tx, basis);
    let Some(settings) = settings else {
        blocks.push(tx.not_configured(tx.t("settings.part.comms"), COMMS_HINT.into()));
        return screen(tx, Module::Overview, Some(SettingsPart::Comms), blocks);
    };
    blocks.push(routes(tx, basis, settings));
    blocks.push(channels(tx, settings));
    if may_change(tx, basis) {
        blocks.push(Block::Form {
            title: tx.t("settings.comms.add"),
            note: None,
            command: call(SETTINGS_ROUTE, basis.current.version, json!({})),
            fields: fields(tx, settings, None),
            submit: tx.t("settings.go"),
            error: None,
        });
    }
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
            submit: tx.t("settings.go"),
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
        serde_json::to_string(&comms(&tx, &basis, settings)).unwrap()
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
        for wanted in [SETTINGS_ROUTE, SETTINGS_ROUTE_REMOVE, COMMS_TEST, "outbox"] {
            assert!(screen.contains(wanted), "{wanted}: {screen}");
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
