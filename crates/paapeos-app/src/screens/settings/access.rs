//! Who may use what (ADR 49), on a person's page and on a service's: what
//! each is granted now, and the buttons and forms that change it.

use super::{button, call, header, may_change, open, screen, test_or_save, Basis, Texts};
use crate::actions::catalog::{ACCESS_SET, SETTINGS_RESET};
use paapeos_core::access::{link_slug, AccessPolicy, Grant, Level, Resource, Rule, Subject};
use paapeos_core::model::{Audience, Module, Principal};
use paapeos_core::presentation::ui::{Block, Cell, Choice, Column, Field, FieldKind, Screen};
use paapeos_core::roster::{Person, Roster};
use paapeos_core::service::{Accounts, Capability};
use paapeos_core::settings::{access_key, rule_in, SettingsPart};
use serde_json::{json, Value};

/// What starts the item of the People part that shows only what a person
/// may use; the rest is their name.
pub const ACCESS_ITEM: &str = "access:";

/// What a rule of paapeOS does not do: keep anybody out of the service.
const HONEST: &str = "settings.access.honest";

/// Something of the house a rule can be about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thing {
    /// `service`, `app` or `link`, as `access_set` takes it.
    pub kind: &'static str,
    /// Its id; for a link, its slug.
    pub id: String,
    /// The name people read.
    pub name: String,
    /// Who uses it by role while it has no rule.
    pub audience: Audience,
}

impl Thing {
    /// A service.
    #[must_use]
    pub fn service(id: &str, name: &str) -> Thing {
        Thing {
            kind: "service",
            id: id.to_string(),
            name: name.to_string(),
            audience: Audience::Viewer,
        }
    }

    /// A link of the configuration.
    #[must_use]
    pub fn link(name: &str) -> Thing {
        Thing {
            kind: "link",
            id: link_slug(name),
            ..Thing::service("", name)
        }
    }

    /// The key of the rule about it.
    #[must_use]
    pub fn key(&self) -> String {
        access_key(&format!("{}s", self.kind), &self.id)
    }

    /// What "Give" gives: a link is only opened.
    fn given(&self) -> Level {
        if self.kind == "link" {
            Level::Open
        } else {
            Level::Read
        }
    }
}

/// What `person` gets of `thing` now, and the words that say it.
fn now(tx: &Texts<'_>, rule: Option<&Rule>, thing: &Thing, person: &Person) -> (bool, String) {
    let (grant, whence) = match rule {
        Some(rule) => {
            let own = rule.people.contains_key(&person.name);
            let household = (!own && rule.household.is_some()).then_some("settings.access.shared");
            (rule.of(&person.name).cloned(), household)
        }
        None => {
            let principal = Principal {
                name: person.name.clone(),
                role: person.role,
            };
            let resource = Resource::App("", thing.audience);
            let grant = AccessPolicy::default().grant(&Subject::person(&principal), &resource);
            (grant, Some("settings.access.by_role"))
        }
    };
    let mut text = grant_text(tx, grant.as_ref());
    if let Some(whence) = whence {
        text = format!("{text} · {}", tx.t(whence));
    }
    (grant.is_some(), text)
}

fn grant_text(tx: &Texts<'_>, grant: Option<&Grant>) -> String {
    let Some(grant) = grant else {
        return tx.t("settings.may.none");
    };
    let level = tx.t(&format!("settings.may.{}", grant.may.slug()));
    if grant.only.is_empty() {
        return level;
    }
    let only: Vec<String> = grant.only.iter().map(|c| tx.capability(*c)).collect();
    format!("{level} ({})", only.join(", "))
}

/// The arguments of `access_set` about `thing`, with `more`.
fn about(thing: &Thing, more: Value) -> Value {
    let mut arguments = json!({ "kind": thing.kind, "id": thing.id });
    if let (Some(all), Value::Object(more)) = (arguments.as_object_mut(), more) {
        all.extend(more);
    }
    arguments
}

/// The button that gives or takes away, by whether they `have` it.
fn switch(tx: &Texts<'_>, version: u64, thing: &Thing, who: Value, have: bool) -> Cell {
    let may = if have { Level::None } else { thing.given() };
    let mut more = who;
    more["may"] = json!(may);
    button(
        tx.t(if have {
            "settings.take_away"
        } else {
            "settings.give"
        }),
        call(ACCESS_SET, version, about(thing, more)),
    )
}

/// How far, and for a service with several capabilities which of them; then
/// try or save.
fn how_far(tx: &Texts<'_>, given: Level, capabilities: &[Capability]) -> Vec<Field> {
    let mut fields = vec![Field {
        required: true,
        value: given.slug().to_string(),
        ..Field::new(
            "may",
            tx.t("settings.access.may"),
            FieldKind::Choice {
                options: Level::ALL
                    .into_iter()
                    .map(|level| {
                        let text = tx.t(&format!("settings.may.{}", level.slug()));
                        Choice::new(level.slug(), text)
                    })
                    .collect(),
            },
        )
    }];
    if capabilities.len() > 1 {
        let words: Vec<&str> = capabilities.iter().map(|c| c.slug()).collect();
        fields.push(Field {
            hint: Some(
                tx.t("settings.access.only_hint")
                    .replace("{capabilities}", &words.join(", ")),
            ),
            ..Field::new("only", tx.t("settings.access.only"), FieldKind::Lines)
        });
    }
    fields.push(test_or_save(tx));
    fields
}

/// Who may use `thing`: everyone who lives here, the household and the
/// agents, what each gets, and what changes it; and whether the service
/// itself tells people apart.
#[must_use]
pub fn who_may_use(
    tx: &Texts<'_>,
    basis: &Basis<'_>,
    roster: &Roster,
    thing: &Thing,
    capabilities: &[Capability],
    accounts: Accounts,
) -> Vec<Block> {
    let may = may_change(tx, basis);
    let version = basis.current.version;
    let key = thing.key();
    let rule = rule_in(basis.merged, &key);
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    let mut row = |who: Cell, text: String, act: Cell| {
        rows.push(if may {
            vec![who, Cell::text(text), act]
        } else {
            vec![who, Cell::text(text)]
        });
    };
    for person in roster.people() {
        let (have, text) = now(tx, rule.as_ref(), thing, person);
        row(
            open(person.shown(), SettingsPart::People, Some(&person.name)),
            text,
            switch(tx, version, thing, json!({ "person": person.name }), have),
        );
    }
    if let Some(rule) = &rule {
        // Somebody who signs in with the identity provider.
        for (name, grant) in &rule.people {
            if roster.get(name).is_none() {
                let have = grant.may != Level::None;
                row(
                    Cell::text(name.clone()),
                    grant_text(tx, Some(grant)),
                    switch(tx, version, thing, json!({ "person": name }), have),
                );
            }
        }
    }
    let household = rule.as_ref().and_then(|rule| rule.household.as_ref());
    row(
        Cell::text(tx.t("settings.access.household")),
        grant_text(tx, household),
        switch(
            tx,
            version,
            thing,
            json!({ "household": true }),
            household.is_some(),
        ),
    );
    let agents = rule.as_ref().map(|rule| rule.agents);
    row(
        Cell::text(tx.t("settings.access.agents")),
        tx.t(match agents {
            Some(true) => "settings.access.agents_yes",
            Some(false) => "settings.may.none",
            None => "settings.access.agents_by_role",
        }),
        button(
            tx.t(if agents == Some(true) {
                "settings.take_away"
            } else {
                "settings.give"
            }),
            call(
                ACCESS_SET,
                version,
                about(thing, json!({ "agents": agents != Some(true) })),
            ),
        ),
    );
    if may && basis.overlay().sets(&key) {
        let from_file = rule_in(basis.file, &key).is_some();
        rows.push(vec![
            Cell::text(tx.t("settings.changed_here")),
            Cell::Empty,
            button(
                tx.t(if from_file {
                    "settings.back_to_file"
                } else {
                    "settings.access.no_rule"
                }),
                call(SETTINGS_RESET, version, json!({ "key": key }))
                    .confirmed(tx.t("settings.access.ask_reset")),
            ),
        ]);
    }
    let ruled = if rule.is_some() {
        "settings.access.ruled_note"
    } else {
        "settings.access.unruled_note"
    };
    let door = format!("settings.accounts.{}", accounts.slug());
    let notes = [ruled, HONEST, &door];
    let mut blocks = vec![table(tx, "settings.access.who", &notes, may, rows)];
    if may {
        let mut fields = vec![Field {
            required: true,
            ..Field::new(
                "person",
                tx.t("settings.name"),
                FieldKind::Choice {
                    options: roster
                        .people()
                        .map(|person| Choice::new(person.name.clone(), person.shown()))
                        .collect(),
                },
            )
        }];
        fields.extend(how_far(tx, thing.given(), capabilities));
        for (title, who, fields) in [
            ("settings.access.set_person", json!({}), fields),
            (
                "settings.access.set_household",
                json!({ "household": true }),
                how_far(tx, thing.given(), capabilities),
            ),
        ] {
            blocks.push(Block::Form {
                title: tx.t(title),
                note: None,
                command: call(ACCESS_SET, version, about(thing, who)),
                fields,
                submit: tx.t("settings.go"),
                error: None,
            });
        }
    }
    blocks
}

fn table(tx: &Texts<'_>, title: &str, notes: &[&str], may: bool, rows: Vec<Vec<Cell>>) -> Block {
    let mut columns = vec![
        Column::text(tx.t("settings.name")),
        Column::text(tx.t("settings.access.may")),
    ];
    if may {
        columns.push(Column::text(String::new()));
    }
    Block::Table {
        title: tx.t(title),
        note: Some(
            notes
                .iter()
                .map(|note| tx.t(note))
                .collect::<Vec<_>>()
                .join(" "),
        ),
        columns,
        rows,
    }
}

/// What `person` may use of the house's `things`, and what changes it.
#[must_use]
pub fn may_use(tx: &Texts<'_>, basis: &Basis<'_>, person: &Person, things: &[Thing]) -> Vec<Block> {
    if things.is_empty() {
        return vec![tx.empty(tx.t("settings.access.what"))];
    }
    let may = may_change(tx, basis);
    let version = basis.current.version;
    let who = json!({ "person": person.name });
    let rows = things
        .iter()
        .map(|thing| {
            let rule = rule_in(basis.merged, &thing.key());
            let (have, text) = now(tx, rule.as_ref(), thing, person);
            let name = if thing.kind == "service" {
                open(thing.name.clone(), SettingsPart::Services, Some(&thing.id))
            } else {
                Cell::text(thing.name.clone())
            };
            let mut row = vec![name, Cell::text(text)];
            if may {
                row.push(switch(tx, version, thing, who.clone(), have));
            }
            row
        })
        .collect();
    let mut blocks = vec![table(
        tx,
        "settings.access.what",
        &["settings.access.what_note", HONEST],
        may,
        rows,
    )];
    if !may {
        return blocks;
    }
    for (kind, title) in [
        ("service", "settings.access.set_service"),
        ("app", "settings.access.set_app"),
        ("link", "settings.access.set_link"),
    ] {
        let of_kind: Vec<&Thing> = things.iter().filter(|thing| thing.kind == kind).collect();
        let Some(first) = of_kind.first() else {
            continue;
        };
        let mut fields = vec![Field {
            required: true,
            ..Field::new(
                "id",
                tx.t("settings.name"),
                FieldKind::Choice {
                    options: of_kind
                        .iter()
                        .map(|thing| Choice::new(thing.id.clone(), thing.name.clone()))
                        .collect(),
                },
            )
        }];
        fields.extend(how_far(tx, first.given(), &[]));
        blocks.push(Block::Form {
            title: tx.t(title),
            note: None,
            command: call(
                ACCESS_SET,
                version,
                json!({ "kind": kind, "person": person.name }),
            ),
            fields,
            submit: tx.t("settings.go"),
            error: None,
        });
    }
    blocks
}

/// Only what `person` may use: what the command line lists.
#[must_use]
pub fn access(tx: &Texts<'_>, basis: &Basis<'_>, person: &Person, things: &[Thing]) -> Screen {
    let mut blocks = header(tx, basis);
    blocks.extend(may_use(tx, basis, person, things));
    screen(tx, Module::Overview, Some(SettingsPart::People), blocks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::model::Role;
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use paapeos_core::settings::Version;

    const HOUSE: &str = r#"
[people.ops]
role = "operator"
[people.ana]
role = "member"

[access.services.diary]
people = { ana = "operate", sso-1 = "read" }

[access.services.films]
household = { may = "read", only = ["media"] }
"#;

    fn shown(role: Role, run: impl FnOnce(&Texts, &Basis, &Roster) -> Vec<Block>) -> String {
        let i18n = I18n::load().unwrap();
        let caller = Principal {
            name: "ops".into(),
            role,
        };
        let file: toml::Table = toml::from_str(HOUSE).unwrap();
        let current = Version {
            version: 4,
            ..Version::empty()
        };
        let blocks = run(
            &Texts {
                i18n: &i18n,
                lang: Lang::En,
                site: "Lab",
                adapters: &[],
                caller: Some(&caller),
                asker: &paapeos_core::people::NOBODY,
            },
            &Basis {
                file: &file,
                merged: &file,
                current: &current,
                ignored: None,
                enabled: true,
                left_out: &[],
                named: &[],
            },
            &Roster::from_table(&file).unwrap(),
        );
        serde_json::to_string(&blocks).unwrap()
    }

    #[test]
    fn a_person_s_page_says_what_they_may_use_and_changes_it() {
        let things = [
            Thing::service("diary", "Diary"),
            Thing::service("films", "Films"),
            Thing::service("wiki", "Wiki"),
            Thing::link("Family Wiki"),
        ];
        let ana = |tx: &Texts, basis: &Basis, roster: &Roster| {
            may_use(tx, basis, roster.get("ana").unwrap(), &things)
        };
        let text = shown(Role::Operator, ana);
        for wanted in [
            ACCESS_SET,
            "\"version\":4",
            "family-wiki",
            "with all users",
            "by their role",
            "the service itself decides who gets in at its own address",
        ] {
            assert!(text.contains(wanted), "{wanted}: {text}");
        }
        let text = shown(Role::Viewer, ana);
        assert!(!text.contains(ACCESS_SET), "{text}");
    }

    #[test]
    fn a_service_says_who_may_use_it_with_or_without_a_rule() {
        let of = |id: &'static str| {
            shown(Role::Operator, |tx, basis, roster| {
                let both = [Capability::Media, Capability::Requests];
                who_may_use(
                    tx,
                    basis,
                    roster,
                    &Thing::service(id, id),
                    &both,
                    Accounts::Own,
                )
            })
        };
        let diary = of("diary");
        assert!(diary.contains("sso-1"), "{diary}");
        assert!(!diary.contains("by their role"), "{diary}");
        assert!(of("films").contains("(Media)"));
        let wiki = of("wiki");
        assert!(wiki.contains("by their role"), "{wiki}");
        assert!(wiki.contains("media, requests"), "{wiki}");
    }

    #[test]
    fn a_service_says_that_it_decides_who_gets_in_and_whether_it_tells_people_apart() {
        for (accounts, words) in [
            (Accounts::Own, "has accounts of its own"),
            (Accounts::Shared, "does not tell people apart"),
            (Accounts::None, "asks nobody to sign in"),
            (Accounts::Unknown, "does not know whether"),
        ] {
            // Who only looks reads it too.
            for role in [Role::Operator, Role::Viewer] {
                let text = shown(role, |tx, basis, roster| {
                    let films = Thing::service("films", "Films");
                    who_may_use(tx, basis, roster, &films, &[], accounts)
                });
                assert!(text.contains(words), "{words}: {text}");
                assert!(
                    text.contains("the service itself decides who gets in"),
                    "{text}"
                );
                assert!(!text.to_lowercase().contains("protected"), "{text}");
            }
        }
    }
}
