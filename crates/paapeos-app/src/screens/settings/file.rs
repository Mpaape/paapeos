//! What the configuration file and the settings made here say differently:
//! the users made here whom the file names, with the button that gives them
//! what it says, and the settings that do not fit the file any more.

use super::{asking, button, call, may_change, open, Basis, Texts};
use crate::actions::catalog::{PEOPLE_FROM_FILE, SETTINGS_RESET};
use paapeos_core::presentation::ui::{Block, Cell, Column, Command, Tone};
use paapeos_core::settings::{names_people, NamedInFile, SettingsPart};
use serde_json::json;

/// What the file gives by name to users made here and that they do not have,
/// of what `about` lets through; of `person` alone when given. Each with the
/// button that gives it, and one for all of it on a person's own page.
pub(super) fn named(
    tx: &Texts<'_>,
    basis: &Basis<'_>,
    person: Option<&str>,
    about: impl Fn(&NamedInFile) -> bool,
) -> Option<Block> {
    let found: Vec<&NamedInFile> = basis
        .named
        .iter()
        .filter(|one| person.is_none_or(|person| person == one.person) && about(one))
        .collect();
    if found.is_empty() {
        return None;
    }
    let may = may_change(tx, basis);
    let version = basis.current.version;
    let runs = |id: &str| crate::settings::service_in(basis.merged, id).is_some();
    let mut rows: Vec<Vec<Cell>> = found
        .iter()
        .map(|one| {
            let service = one.key.trim_start_matches("access.");
            let place = match service.strip_prefix("services.") {
                Some(id) if runs(id) => open(one.key.clone(), SettingsPart::Services, Some(id)),
                _ => Cell::code(one.key.clone()),
            };
            // The button before what the file says: on a phone the end of a
            // wide row is out of sight.
            let mut row = Vec::new();
            if person.is_none() {
                let user = one.person.clone();
                row.push(open(user, SettingsPart::People, Some(&one.person)));
            }
            row.push(place);
            if may {
                row.push(button(
                    tx.t("settings.named.give"),
                    call(
                        PEOPLE_FROM_FILE,
                        version,
                        json!({ "name": one.person, "key": one.key }),
                    ),
                ));
            }
            row.push(Cell::code(one.written.clone()));
            row
        })
        .collect();
    if let Some(person) = person.filter(|_| may && found.len() > 1) {
        rows.push(vec![
            Cell::Empty,
            button(
                tx.t("settings.named.give_all"),
                call(PEOPLE_FROM_FILE, version, json!({ "name": person })),
            ),
            Cell::Empty,
        ]);
    }
    let mut columns = Vec::new();
    if person.is_none() {
        columns.push(Column::text(tx.t("settings.name")));
    }
    columns.push(Column::text(tx.t("settings.key")));
    if may {
        columns.push(Column::text(String::new()));
    }
    columns.push(Column::text(tx.t("settings.value_file")));
    Some(Block::Table {
        title: tx.t("settings.named.title"),
        note: Some(tx.t("settings.named.note")),
        columns,
        rows,
    })
}

/// That some settings made here do not fit the file, on every part; `each`
/// with its reason where no list of them follows.
pub(super) fn unfit(tx: &Texts<'_>, basis: &Basis<'_>, each: bool) -> Option<Block> {
    if basis.left_out.is_empty() {
        return None;
    }
    let lines: Vec<String> = basis.left_out.iter().map(ToString::to_string).collect();
    Some(Block::Notice {
        title: tx.t("settings.unfit.title"),
        tone: Tone::Failed,
        text: tx.t("settings.unfit.text"),
        detail: each.then(|| lines.join("\n")),
        code: None,
    })
}

/// Going back to the file's value of `key`. It asks first where that lets
/// somebody in again: a rule, and a service that is closed.
pub(super) fn back(tx: &Texts<'_>, basis: &Basis<'_>, key: &str) -> Command {
    let version = basis.current.version;
    let command = call(SETTINGS_RESET, version, json!({ "key": key }));
    match key.strip_prefix("services.") {
        Some(id) if basis.is_left_out(key) => asking(tx, "settings.unfit.ask_back", id, command),
        None if key.starts_with("access.") => command.confirmed(tx.t("settings.access.ask_reset")),
        _ => command,
    }
}

/// The settings that do not fit the file, one by one, and the way back to
/// the file's value. A user who is there is repaired on their own page:
/// going back to the file would remove one made here.
pub(super) fn left_out(tx: &Texts<'_>, basis: &Basis<'_>) -> Option<Block> {
    if basis.left_out.is_empty() {
        return None;
    }
    let may = may_change(tx, basis);
    let roster = paapeos_core::roster::Roster::from_table(basis.merged).unwrap_or_default();
    let rows = basis
        .left_out
        .iter()
        .map(|one| {
            let person = one
                .key
                .strip_prefix("people.")
                .filter(|name| names_people(&one.key) && roster.get(name).is_some());
            let mut row = vec![
                match person {
                    Some(name) => open(one.key.clone(), SettingsPart::People, Some(name)),
                    None => Cell::code(one.key.clone()),
                },
                Cell::text(one.why.clone()),
            ];
            if may {
                row.push(match person {
                    Some(_) => Cell::Empty,
                    None => button(tx.t("settings.back_to_file"), back(tx, basis, &one.key)),
                });
            }
            row
        })
        .collect();
    let mut columns = vec![
        Column::text(tx.t("settings.key")),
        Column::text(tx.t("settings.unfit.why")),
    ];
    if may {
        columns.push(Column::text(String::new()));
    }
    Some(Block::Table {
        title: tx.t("settings.unfit.list"),
        note: None,
        columns,
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::super::{index, people, service, services, People, ServiceRow};
    use super::*;
    use paapeos_core::config::ServiceEntry;
    use paapeos_core::model::{Health, Principal, Role};
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use paapeos_core::roster::Roster;
    use paapeos_core::settings::{LeftOut, Version};

    fn with<R>(role: Role, run: impl FnOnce(&Texts) -> R) -> R {
        let i18n = I18n::load().unwrap();
        let caller = Principal {
            name: "ops".into(),
            role,
        };
        run(&Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "Lab",
            adapters: &[],
            caller: Some(&caller),
            asker: &paapeos_core::people::NOBODY,
        })
    }

    fn named_here(person: &str, key: &str) -> NamedInFile {
        NamedInFile {
            person: person.into(),
            key: key.into(),
            written: "options.readers".into(),
        }
    }

    #[test]
    fn who_the_file_names_is_told_on_people_and_on_the_service_with_a_button_each() {
        let table: toml::Table =
            toml::from_str("[people.ana]\nrole = \"member\"\n[people.bo]\nrole = \"member\"\n")
                .unwrap();
        let current = Version::empty();
        let named = [
            named_here("ana", "services.photos"),
            named_here("ana", "access.services.films"),
            named_here("bo", "sections.money"),
        ];
        let basis = Basis {
            file: &table,
            merged: &table,
            current: &current,
            ignored: None,
            enabled: true,
            left_out: &[],
            named: &named,
        };
        let roster = Roster::from_table(&table).unwrap();
        let data = People {
            roster: &roster,
            provider: None,
            links: &[],
            sessions: &[],
            credentials: &[],
        };
        let buttons = |json: &str| json.matches("people_from_file").count();
        let of = |screen| serde_json::to_string(&screen).unwrap();
        let all = with(Role::Operator, |tx| of(people(tx, &basis, &data)));
        assert_eq!(buttons(&all), 3, "{all}");
        let list = with(Role::Operator, |tx| of(services(tx, &basis, &[], &[])));
        assert_eq!(buttons(&list), 2, "the section is not a service: {list}");
        let films = ServiceRow {
            entry: ServiceEntry {
                id: "films".into(),
                ..ServiceEntry::default()
            },
            health: Some(Health::Up),
            found: Default::default(),
        };
        let one = with(Role::Operator, |tx| {
            of(service(tx, &basis, &films, None, true))
        });
        assert_eq!(buttons(&one), 1, "{one}");
        // On ana's page, one for each and one for all.
        let block = with(Role::Operator, |tx| {
            serde_json::to_string(&super::named(tx, &basis, Some("ana"), |_| true)).unwrap()
        });
        assert_eq!(buttons(&block), 3, "{block}");
        assert!(!block.contains("sections.money"));
        // Who may not change it reads it without the buttons.
        let read = with(Role::Viewer, |tx| of(people(tx, &basis, &data)));
        assert!(read.contains("sections.money") && buttons(&read) == 0);
    }

    #[test]
    fn a_setting_that_does_not_fit_is_told_with_its_reason_and_the_way_back() {
        let table: toml::Table = toml::from_str("[people.ana]\nrole = \"member\"\n").unwrap();
        let current = Version::empty();
        let out = |key: &str, why: &str| LeftOut {
            key: key.into(),
            why: why.into(),
        };
        let left_out = [
            out("services.films", "unknown adapter"),
            out("people.ana", "people.ana.sees: no such section"),
        ];
        let basis = Basis {
            file: &table,
            merged: &table,
            current: &current,
            ignored: None,
            enabled: true,
            left_out: &left_out,
            named: &[],
        };
        let screen = with(Role::Operator, |tx| index(tx, &basis));
        let json = serde_json::to_string(&screen).unwrap();
        assert!(json.contains("unknown adapter"), "{json}");
        assert!(json.contains("not in force"));
        assert_eq!(json.matches("settings_reset").count(), 1, "{json}");
        // It would let in whom the file names, so it asks first.
        assert!(json.contains("Whoever the file names"), "{json}");
    }
}
