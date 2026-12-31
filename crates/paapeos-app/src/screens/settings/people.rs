//! Settings → People (ADR 44): one line per person and per program first;
//! a person opened shows what they see, their devices, their accounts and
//! the forms that change them. Every button and form is an action of the
//! catalog; nothing here shows a token.

use super::access::{may_use, Thing};
use super::file::named;
use super::{asking, button, call, header, open, screen, test_or_save, text_field, Basis, Texts};
use crate::actions::catalog::{
    PEOPLE_ADD, PEOPLE_END_SESSION, PEOPLE_LINK, PEOPLE_REMOVE, PEOPLE_REVOKE, PEOPLE_SET,
    PEOPLE_UNLINK_ACCOUNT,
};
use crate::sso::Link;
use paapeos_core::config::ServiceEntry;
use paapeos_core::credentials::{holder, CredentialRecord};
use paapeos_core::model::{time, Health, Module, Role};
use paapeos_core::presentation::format::{self, day};
use paapeos_core::presentation::ui::{
    Block, Cell, Choice, Column, Command, Fact, Field, FieldKind, Screen, Tone,
};
use paapeos_core::roster::{readers_lists, Person, Roster};
use paapeos_core::session::SessionRecord;
use paapeos_core::settings::{person_key, Origin, SettingsPart};
use serde_json::json;

/// What the People part is built from, besides the settings.
pub struct People<'a> {
    /// The people, as the merged configuration gives them.
    pub roster: &'a Roster,
    /// The identity provider's name, when people also sign in with one.
    pub provider: Option<&'a str>,
    /// The accounts there the people signed in with.
    pub links: &'a [Link],
    /// The live sessions the caller may see.
    pub sessions: &'a [SessionRecord],
    /// The credentials of programs, for an operator.
    pub credentials: &'a [CredentialRecord],
}

fn role_text(tx: &Texts<'_>, role: Role) -> String {
    tx.t(&format!("settings.role.{}", role.slug()))
}

fn may_change(tx: &Texts<'_>, basis: &Basis<'_>) -> bool {
    super::may_change(tx, basis)
}

/// Where a person comes from: a token of the file, the file, or here.
fn origin(tx: &Texts<'_>, basis: &Basis<'_>, person: &Person) -> String {
    match basis
        .overlay()
        .origin(basis.file, &person_key(&person.name))
    {
        Origin::Here if person.token => tx.t("settings.origin.here_over_file"),
        Origin::Here => tx.t("settings.origin.here"),
        _ if person.token => tx.t("settings.from_file_token"),
        _ => tx.t("settings.origin.file"),
    }
}

/// The devices of `name`: the sessions and device credentials they hold,
/// and those of the programs they approved.
fn devices_of<'s>(sessions: &'s [SessionRecord], name: &str) -> Vec<&'s SessionRecord> {
    sessions
        .iter()
        .filter(|session| holder(&session.principal.name) == name)
        .collect()
}

fn role_choices(tx: &Texts<'_>) -> Vec<Choice> {
    [Role::Member, Role::Viewer, Role::Operator]
        .into_iter()
        .map(|role| Choice::new(role.slug(), role_text(tx, role)))
        .collect()
}

/// The addresses of somebody's accounts at the identity provider, one per
/// line.
fn accounts_field(tx: &Texts<'_>, provider: &str, theirs: &[String]) -> Field {
    Field {
        value: theirs.join("\n"),
        hint: Some(tx.t("people.accounts_hint")),
        ..Field::new(
            "accounts",
            tx.t("people.accounts").replace("{provider}", provider),
            FieldKind::Lines,
        )
    }
}

/// The accounts of `person` at the identity provider: which were signed in
/// with, and the buttons that unlink one or take it away.
fn provider_accounts(
    tx: &Texts<'_>,
    provider: &str,
    links: &[Link],
    person: &Person,
    may: bool,
    version: u64,
) -> Block {
    let rows = person
        .accounts
        .iter()
        .map(|address| {
            let link = links
                .iter()
                .find(|link| link.person == person.name && link.address == *address);
            let state = link.map_or_else(
                || tx.t("people.account_unused"),
                |link| {
                    let at = format::timestamp(&time::rfc3339(link.at));
                    let date = at.get(..10).unwrap_or(&at);
                    tx.t("people.account_linked").replace(
                        "{date}",
                        &day(tx.lang, date).unwrap_or_else(|| date.to_string()),
                    )
                },
            );
            let mut row = vec![Cell::text(address.clone()), Cell::text(state)];
            if may {
                row.push(match link {
                    Some(_) => button(
                        tx.t("people.account_unlink"),
                        asking(
                            tx,
                            "people.ask_unlink",
                            address,
                            Command::call(
                                PEOPLE_UNLINK_ACCOUNT,
                                json!({ "name": person.name, "account": address }),
                            ),
                        ),
                    ),
                    None => Cell::Empty,
                });
                let rest: Vec<&String> = person.accounts.iter().filter(|a| *a != address).collect();
                row.push(button(
                    tx.t("settings.remove"),
                    asking(
                        tx,
                        "people.ask_remove_account",
                        address,
                        call(
                            PEOPLE_SET,
                            version,
                            json!({ "name": person.name, "accounts": rest }),
                        ),
                    ),
                ));
            }
            row
        })
        .collect();
    let mut columns = vec![
        Column::text(tx.t("people.account")),
        Column::text(String::new()),
    ];
    if may {
        columns.extend([Column::text(String::new()), Column::text(String::new())]);
    }
    Block::Table {
        title: tx.t("people.accounts").replace("{provider}", provider),
        note: None,
        columns,
        rows,
    }
}

/// The People part: one line per person, the form to add one, and the
/// programs.
#[must_use]
pub fn people(tx: &Texts<'_>, basis: &Basis<'_>, data: &People<'_>) -> Screen {
    let mut blocks = header(tx, basis);
    blocks.extend(named(tx, basis, None, |_| true));
    let rows: Vec<Vec<Cell>> = data
        .roster
        .people()
        .map(|person| {
            vec![
                open(person.shown(), SettingsPart::People, Some(&person.name)),
                Cell::text(role_text(tx, person.role)),
                Cell::text(devices_of(data.sessions, &person.name).len().to_string()),
                Cell::text(origin(tx, basis, person)),
            ]
        })
        .collect();
    if rows.is_empty() {
        blocks.push(tx.empty(tx.t("settings.people")));
    } else {
        blocks.push(Block::Table {
            title: tx.t("settings.people"),
            note: Some(tx.t("settings.people_note")),
            columns: vec![
                Column::text(tx.t("settings.name")),
                Column::text(tx.t("settings.role")),
                Column::text(tx.t("settings.devices")),
                Column::text(tx.t("settings.origin")),
            ],
            rows,
        });
    }
    if let Some(provider) = data.provider {
        blocks.push(Block::Notice {
            title: tx.t("settings.from_provider"),
            tone: Tone::NotConfigured,
            text: tx
                .t("settings.provider_people")
                .replace("{provider}", provider),
            detail: None,
            code: None,
        });
    }
    let provider_sessions: Vec<_> = data
        .sessions
        .iter()
        .filter(|session| {
            session.origin.starts_with("oidc:")
                // Those of a person of the roster are on their own page.
                && data.roster.get(holder(&session.principal.name)).is_none()
        })
        .collect();
    if !provider_sessions.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("settings.from_provider"),
            note: None,
            columns: vec![
                Column::text(tx.t("settings.name")),
                Column::text(tx.t("settings.device")),
                Column::text(tx.t("settings.role")),
                Column::text(String::new()),
            ],
            rows: provider_sessions
                .iter()
                .map(|session| {
                    vec![
                        Cell::text(session.principal.name.clone()),
                        Cell::text(session.device.clone()),
                        Cell::text(role_text(tx, session.principal.role)),
                        if tx.caller.is_some_and(|c| c.role.may_act()) {
                            button(
                                tx.t("settings.end_session"),
                                asking(
                                    tx,
                                    "settings.ask_end_session",
                                    &session.principal.name,
                                    Command::call(PEOPLE_END_SESSION, json!({"id": session.id})),
                                ),
                            )
                        } else {
                            Cell::Empty
                        },
                    ]
                })
                .collect(),
        });
    }
    if may_change(tx, basis) {
        let accounts = data
            .provider
            .map(|provider| accounts_field(tx, provider, &[]));
        blocks.push(Block::Form {
            title: tx.t("settings.add_person"),
            note: Some(tx.t("settings.add_person_note")),
            command: call(PEOPLE_ADD, basis.current.version, json!({})),
            fields: [
                Field {
                    required: true,
                    hint: Some(tx.t("settings.person_name_hint")),
                    ..Field::new("name", tx.t("settings.name"), FieldKind::Text)
                },
                text_field("display", tx.t("settings.display"), String::new(), None),
                Field {
                    required: true,
                    value: Role::Member.slug().to_string(),
                    ..Field::new(
                        "role",
                        tx.t("settings.role"),
                        FieldKind::Choice {
                            options: role_choices(tx),
                        },
                    )
                },
            ]
            .into_iter()
            .chain(accounts)
            .chain([test_or_save(tx)])
            .collect(),
            submit: tx.t("settings.go"),
            error: None,
        });
    }
    if tx.caller.is_some_and(|caller| caller.role.may_act()) {
        blocks.push(programs(tx, data.credentials));
    }
    screen(tx, Module::Overview, Some(SettingsPart::People), blocks)
}

/// The programs: name, kind, role, last use; revoke. Issuing one hands out
/// a token, so it is done on the Programs page, outside the catalog.
fn programs(tx: &Texts<'_>, credentials: &[CredentialRecord]) -> Block {
    let mut rows: Vec<Vec<Cell>> = credentials
        .iter()
        .map(|credential| {
            vec![
                Cell::text(credential.name.clone()),
                Cell::text(credential.kind.slug()),
                Cell::text(role_text(tx, credential.role)),
                Cell::text(credential.last_used_at.map_or_else(
                    || tx.t("settings.never"),
                    |at| format::timestamp(&time::rfc3339(at)),
                )),
                button(
                    tx.t("settings.revoke"),
                    asking(
                        tx,
                        "settings.ask_revoke",
                        &credential.name,
                        Command::call(PEOPLE_REVOKE, json!({ "id": credential.id })),
                    ),
                ),
            ]
        })
        .collect();
    rows.push(vec![
        Cell::Link {
            text: tx.t("settings.new_program"),
            url: "/credentials".into(),
        },
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
    ]);
    Block::Table {
        title: tx.t("settings.programs"),
        note: Some(tx.t("settings.programs_note")),
        columns: vec![
            Column::text(tx.t("settings.name")),
            Column::text(tx.t("settings.kind")),
            Column::text(tx.t("settings.role")),
            Column::text(tx.t("settings.last_used")),
            Column::text(String::new()),
        ],
        rows,
    }
}

/// One person: who they are, what they see, their devices and their
/// accounts, and what can be changed.
#[must_use]
pub fn person(
    tx: &Texts<'_>,
    basis: &Basis<'_>,
    data: &People<'_>,
    person: &Person,
    services: &[ServiceEntry],
    things: &[Thing],
) -> Screen {
    let may = may_change(tx, basis);
    let version = basis.current.version;
    let devices = devices_of(data.sessions, &person.name);
    let mut blocks = header(tx, basis);
    blocks.push(Block::Hero {
        eyebrow: tx.t("settings.part.people"),
        headline: person.shown().to_string(),
        health: Health::Unknown,
        facts: vec![
            Fact {
                label: tx.t("settings.role"),
                value: role_text(tx, person.role),
            },
            Fact {
                label: tx.t("settings.name"),
                value: person.name.clone(),
            },
            Fact {
                label: tx.t("settings.origin"),
                value: origin(tx, basis, person),
            },
            Fact {
                label: tx.t("settings.devices"),
                value: devices.len().to_string(),
            },
        ],
    });
    blocks.extend(named(tx, basis, Some(&person.name), |_| true));
    blocks.push(sees(tx, basis, person, may));
    blocks.extend(may_use(tx, basis, person, things));
    blocks.push(Block::Table {
        title: tx.t("settings.person_devices"),
        note: Some(tx.t("settings.person_devices_note")),
        columns: vec![
            Column::text(tx.t("settings.device")),
            Column::text(tx.t("settings.role")),
            Column::text(tx.t("settings.last_used")),
            Column::text(String::new()),
        ],
        rows: devices
            .iter()
            .map(|session| {
                let mut device = if session.remember {
                    format!("{} · {}", session.device, tx.t("settings.remembered"))
                } else {
                    session.device.clone()
                };
                // Who let it in, when someone did (ADR 44).
                if let Some(from) = session.approved_from.as_deref().filter(|f| !f.is_empty()) {
                    device.push_str(" · ");
                    device.push_str(&tx.t("sessions.approved_from").replace("{device}", from));
                }
                // What of their own a program of theirs reads (ADR 52).
                if !session.reads.is_empty() {
                    let what: Vec<String> = session
                        .reads
                        .iter()
                        .map(|own| tx.t(&format!("own.{}", own.slug())).to_string())
                        .collect();
                    device.push_str(" · ");
                    device.push_str(
                        &tx.t("sessions.reads")
                            .replace("{person}", &person.name)
                            .replace("{what}", &what.join(", ")),
                    );
                }
                let mut row = vec![
                    Cell::text(device),
                    Cell::text(role_text(tx, session.principal.role)),
                    Cell::text(format::timestamp(&time::rfc3339(session.last_used_at))),
                ];
                row.push(if tx.caller.is_some_and(|c| c.role.may_act()) {
                    button(
                        tx.t("settings.end_session"),
                        asking(
                            tx,
                            "settings.ask_end_session",
                            person.shown(),
                            Command::call(PEOPLE_END_SESSION, json!({ "id": session.id })),
                        ),
                    )
                } else {
                    Cell::Empty
                });
                row
            })
            .collect(),
    });
    if tx.caller.is_some_and(|c| c.role.may_act()) {
        // Letting a device in for someone asks for the approver's own proof
        // again (ADR 44), which only these two pages ask for: a copy of a
        // session's cookie alone never lets a device in as someone else.
        let name = crate::sso::encode(&person.name);
        let way = |key: &str, path: &str| {
            vec![Cell::Link {
                text: tx.t(key),
                url: format!("{path}?for={name}"),
            }]
        };
        blocks.push(Block::Table {
            title: tx.t("settings.invite"),
            note: Some(format!(
                "{} {}",
                tx.t("settings.invite_note"),
                tx.t("settings.invite_app")
            )),
            columns: vec![Column::text(String::new())],
            rows: vec![
                way("settings.invite_qr", "/device/invite"),
                way("settings.invite_code", "/device"),
            ],
        });
    }
    if let Some(provider) = data.provider.filter(|_| !person.accounts.is_empty()) {
        blocks.push(provider_accounts(
            tx, provider, data.links, person, may, version,
        ));
    }
    blocks.push(accounts(tx, person, services, may, version, tx.adapters));
    if may {
        let theirs = data
            .provider
            .map(|provider| accounts_field(tx, provider, &person.accounts));
        blocks.push(Block::Form {
            title: tx.t("settings.edit"),
            note: Some(tx.t("settings.person_edit_note")),
            command: call(PEOPLE_SET, version, json!({ "name": person.name })),
            fields: [
                text_field(
                    "display",
                    tx.t("settings.display"),
                    person.display.clone().unwrap_or_default(),
                    None,
                ),
                Field {
                    value: person.role.slug().to_string(),
                    hint: Some(tx.t("settings.role_hint")),
                    ..Field::new(
                        "role",
                        tx.t("settings.role"),
                        FieldKind::Choice {
                            options: role_choices(tx),
                        },
                    )
                },
            ]
            .into_iter()
            .chain(theirs)
            .chain([test_or_save(tx)])
            .collect(),
            submit: tx.t("settings.go"),
            error: None,
        });
        let remove = button(
            tx.t("settings.remove"),
            asking(
                tx,
                "settings.ask_remove_person",
                person.shown(),
                call(PEOPLE_REMOVE, version, json!({ "name": person.name })),
            ),
        );
        blocks.push(Block::Table {
            title: tx.t("settings.actions"),
            note: Some(tx.t("settings.remove_person_note")),
            columns: vec![Column::text(String::new())],
            rows: vec![vec![remove]],
        });
    }
    screen(tx, Module::Overview, Some(SettingsPart::People), blocks)
}

/// The sections that name their readers, and whether this person is one;
/// a button gives or takes each.
fn sees(tx: &Texts<'_>, basis: &Basis<'_>, person: &Person, may: bool) -> Block {
    let lists = readers_lists(basis.merged);
    if lists.is_empty() {
        return Block::Notice {
            title: tx.t("settings.sees"),
            tone: Tone::NotConfigured,
            text: tx.t("settings.sees_by_role"),
            detail: None,
            code: None,
        };
    }
    let rows = lists
        .iter()
        .map(|(id, _)| {
            let reads = person.sees.contains(id);
            let mut row = vec![
                Cell::code(id.clone()),
                Cell::text(tx.t(if reads {
                    "settings.reads"
                } else {
                    "settings.does_not_read"
                })),
            ];
            if may {
                let mut next: Vec<String> = person
                    .sees
                    .iter()
                    .filter(|seen| *seen != id)
                    .cloned()
                    .collect();
                if !reads {
                    next.push(id.clone());
                }
                row.push(button(
                    tx.t(if reads {
                        "settings.take_away"
                    } else {
                        "settings.give"
                    }),
                    call(
                        PEOPLE_SET,
                        basis.current.version,
                        json!({ "name": person.name, "sees": next }),
                    ),
                ));
            }
            row
        })
        .collect();
    let mut columns = vec![
        Column::text(tx.t("settings.sections")),
        Column::text(String::new()),
    ];
    if may {
        columns.push(Column::text(String::new()));
    }
    Block::Table {
        title: tx.t("settings.sees"),
        note: Some(tx.t("settings.sees_note")),
        columns,
        rows,
    }
}

/// The services that belong to a person or are shared (an inbox, a photo
/// library, a folder), and how this person is linked to each.
fn accounts(
    tx: &Texts<'_>,
    person: &Person,
    services: &[ServiceEntry],
    may: bool,
    version: u64,
    adapters: &[paapeos_core::service::AdapterInfo],
) -> Block {
    let takes = |entry: &ServiceEntry, option: &str| {
        adapters
            .iter()
            .find(|adapter| adapter.name == entry.adapter)
            .is_some_and(|adapter| adapter.options.iter().any(|o| o == option))
    };
    let rows: Vec<Vec<Cell>> = services
        .iter()
        .filter(|entry| takes(entry, "person") || takes(entry, "readers"))
        .map(|entry| {
            let owner = entry.options.get("person").and_then(toml::Value::as_str);
            let reader = entry
                .options
                .get("readers")
                .and_then(toml::Value::as_array)
                .is_some_and(|readers| {
                    readers
                        .iter()
                        .any(|r| r.as_str() == Some(person.name.as_str()))
                });
            let shared = entry
                .options
                .get("readers")
                .and_then(toml::Value::as_array)
                .is_some_and(|readers| !readers.is_empty());
            let state = if owner == Some(person.name.as_str()) {
                "settings.theirs"
            } else if reader {
                "settings.shared"
            } else {
                "settings.not_linked"
            };
            let link = |how: &str, linked: bool, label: &str| {
                button(
                    tx.t(label),
                    call(
                        PEOPLE_LINK,
                        version,
                        json!({ "name": person.name, "service": entry.id, "as": how, "linked": linked }),
                    ),
                )
            };
            let mut row = vec![
                Cell::text(entry.display_name().to_string()),
                Cell::code(entry.adapter.clone()),
                Cell::text(tx.t(state)),
            ];
            if may {
                row.push(match state {
                    "settings.theirs" => link("owner", false, "settings.unlink"),
                    "settings.shared" => link("reader", false, "settings.unlink"),
                    // A shared service cannot also be one person's: the
                    // adapter refuses the mix, so it is only shared further.
                    _ if takes(entry, "person") && owner.is_none() && !shared => {
                        link("owner", true, "settings.link_owner")
                    }
                    _ if takes(entry, "readers") && owner.is_none() => {
                        link("reader", true, "settings.link_reader")
                    }
                    _ => Cell::Empty,
                });
            }
            row
        })
        .collect();
    if rows.is_empty() {
        return tx.empty(tx.t("settings.accounts"));
    }
    let mut columns = vec![
        Column::text(tx.t("settings.name")),
        Column::text(tx.t("settings.adapter")),
        Column::text(String::new()),
    ];
    if may {
        columns.push(Column::text(String::new()));
    }
    Block::Table {
        title: tx.t("settings.accounts"),
        note: Some(tx.t("settings.accounts_note")),
        columns,
        rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::model::Principal;
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use paapeos_core::service::{AdapterInfo, Capability, TokenUse};
    use paapeos_core::settings::Version;

    const HOUSE: &str = r#"
[[auth.tokens]]
name = "ops"
role = "operator"
sha256 = "00"

[people.ana]
role = "member"
display = "Ana"

[[sections]]
id = "money"
[sections.readers]
people = ["ana"]

[[services]]
id = "ana-files"
adapter = "folder"
[services.options]
path = "/srv/ana"
person = "ana"
"#;

    fn json_of(value: &impl serde::Serialize) -> String {
        serde_json::to_string(value).unwrap()
    }

    fn with<R>(role: Role, run: impl FnOnce(&Texts) -> R) -> R {
        let i18n = I18n::load().unwrap();
        let caller = Principal {
            name: "someone".into(),
            role,
        };
        let adapters = [AdapterInfo {
            name: "folder".into(),
            summary: "Files".into(),
            capabilities: vec![Capability::Files],
            needs_url: false,
            options: vec!["path".into(), "person".into(), "readers".into()],
            token: TokenUse::None,
            accounts: Default::default(),
        }];
        run(&Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "Lab",
            adapters: &adapters,
            caller: Some(&caller),
            asker: &paapeos_core::people::NOBODY,
        })
    }

    fn json(screen: &Screen) -> String {
        serde_json::to_string(screen).unwrap()
    }

    #[test]
    fn the_list_is_short_and_a_person_opened_shows_the_rest() {
        let file: toml::Table = toml::from_str(HOUSE).unwrap();
        let roster = Roster::from_table(&file).unwrap();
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
        let data = People {
            roster: &roster,
            provider: None,
            links: &[],
            sessions: &[],
            credentials: &[],
        };
        let list = with(Role::Operator, |tx| people(tx, &basis, &data));
        let text = json(&list);
        assert!(text.contains("\"Ana\""), "{text}");
        assert!(text.contains(PEOPLE_ADD));
        assert!(!text.contains("ana-files"), "the list says little");
        let services: Vec<ServiceEntry> = vec![toml::from_str::<toml::Table>(HOUSE).unwrap()
            ["services"][0]
            .clone()
            .try_into()
            .unwrap()];
        let ana = roster.get("ana").unwrap();
        let opened = with(Role::Operator, |tx| {
            person(tx, &basis, &data, ana, &services, &[])
        });
        let text = json(&opened);
        for wanted in [
            PEOPLE_SET,
            PEOPLE_REMOVE,
            PEOPLE_LINK,
            "/device/invite?for=ana",
            "/device?for=ana",
            "money",
        ] {
            assert!(text.contains(wanted), "{wanted}: {text}");
        }
        // Every change carries the version the screen was built from.
        assert!(text.contains("\"version\":4"), "{text}");
        assert!(!text.contains("sha256"), "nothing that lets anyone in");
    }

    #[test]
    fn a_person_s_accounts_say_whether_they_were_signed_in_with() {
        let raw = HOUSE.replace(
            "display = \"Ana\"",
            "display = \"Ana\"\naccounts = [\"ana@example.com\", \"ana.work@example.com\"]",
        );
        let file: toml::Table = toml::from_str(&raw).unwrap();
        let roster = Roster::from_table(&file).unwrap();
        let current = Version::empty();
        let basis = Basis {
            file: &file,
            merged: &file,
            current: &current,
            ignored: None,
            enabled: true,
            left_out: &[],
            named: &[],
        };
        let links = [Link {
            person: "ana".into(),
            address: "ana@example.com".into(),
            // 2026-12-23.
            at: 1_798_000_000,
        }];
        let data = |provider| People {
            roster: &roster,
            provider,
            links: &links,
            sessions: &[],
            credentials: &[],
        };
        let ana = roster.get("ana").unwrap();
        let shown = |role, provider| {
            with(role, |tx| {
                person(tx, &basis, &data(provider), ana, &[], &[])
            })
        };
        let screen = shown(Role::Operator, Some("Example ID"));
        let rows = screen
            .blocks
            .iter()
            .find_map(|block| match block {
                Block::Table { title, rows, .. } if title == "Accounts at Example ID" => Some(rows),
                _ => None,
            })
            .expect("the accounts");
        let row = |at: usize| json_of(&rows[at]);
        assert!(row(0).contains("Linked on 23 December 2026"), "{}", row(0));
        assert!(row(0).contains(PEOPLE_UNLINK_ACCOUNT));
        assert!(row(1).contains("Not used yet"), "{}", row(1));
        assert!(!row(1).contains(PEOPLE_UNLINK_ACCOUNT));
        assert!(
            row(1).contains("\"accounts\":[\"ana@example.com\"]"),
            "taking one away keeps the other: {}",
            row(1)
        );
        let text = json(&screen);
        assert!(
            text.contains("ana@example.com\\nana.work@example.com"),
            "{text}"
        );
        assert!(!json(&shown(Role::Viewer, Some("Example ID"))).contains(PEOPLE_UNLINK_ACCOUNT));
        // Without a provider there is nothing to say about them.
        assert!(!json(&shown(Role::Operator, None)).contains("ana@example.com"));
        let list = json(&with(Role::Operator, |tx| {
            people(tx, &basis, &data(Some("Example ID")))
        }));
        assert!(
            list.contains("\"accounts\""),
            "the form that adds one: {list}"
        );
    }

    #[test]
    fn a_viewer_has_no_change_controls_even_when_a_people_screen_is_rendered() {
        // settings_screen refuses this whole place to viewers. The rendering
        // also carries no action controls, rather than relying on hiding a
        // form alone for authorization.
        let file: toml::Table = toml::from_str(HOUSE).unwrap();
        let roster = Roster::from_table(&file).unwrap();
        let current = Version::empty();
        let basis = Basis {
            file: &file,
            merged: &file,
            current: &current,
            ignored: None,
            enabled: true,
            left_out: &[],
            named: &[],
        };
        let data = People {
            roster: &roster,
            provider: Some("Example ID"),
            links: &[],
            sessions: &[],
            credentials: &[],
        };
        let text = json(&with(Role::Viewer, |tx| people(tx, &basis, &data)));
        assert!(!text.contains(PEOPLE_ADD));
        assert!(!text.contains(PEOPLE_REVOKE));
        let ana = roster.get("ana").unwrap();
        let text = json(&with(Role::Viewer, |tx| {
            person(tx, &basis, &data, ana, &[], &[])
        }));
        for refused in [
            PEOPLE_SET,
            PEOPLE_REMOVE,
            PEOPLE_LINK,
            "/device?for=",
            "/device/invite",
        ] {
            assert!(!text.contains(refused), "{refused}");
        }
    }

    #[test]
    fn an_operator_s_device_is_let_in_from_the_approval_page() {
        let file: toml::Table = toml::from_str(HOUSE).unwrap();
        let roster = Roster::from_table(&file).unwrap();
        let current = Version::empty();
        let basis = Basis {
            file: &file,
            merged: &file,
            current: &current,
            ignored: None,
            enabled: true,
            left_out: &[],
            named: &[],
        };
        let data = People {
            roster: &roster,
            provider: None,
            links: &[],
            sessions: &[],
            credentials: &[],
        };
        let ops = roster.get("ops").unwrap();
        let text = json(&with(Role::Operator, |tx| {
            person(tx, &basis, &data, ops, &[], &[])
        }));
        assert!(text.contains("/device?for=ops"), "{text}");
    }
}
